//! Bounds how long and how slowly the peer may take what the server writes.
//!
//! A transfer is one answer: it runs from the answer's first write until the connection is
//! flushed after the answer's body has ended (marked through [`AnswerEnd`]), so the bounds apply
//! to the whole answer however many parts it is written in. Time between a flush and the next
//! write, when the server had nothing to send, is not counted against the peer. Three bounds
//! apply:
//!
//! - a pending write may wait `stall` for the peer without any progress;
//! - at the end of every window after the first, the peer must have taken `minimum_rate` bytes
//!   per second since the transfer began, not counting the first window. The average is
//!   cumulative, so a client that keeps up passes however the kernel's buffers batch its bytes;
//! - when the minimum rate is zero, a transfer may run for `deadline` at most. A client that keeps
//!   up a minimum rate may take longer, so that a large answer still reaches a slow link.
//!
//! A transfer that breaks a bound fails with `TimedOut` and the connection closes before the
//! answer is complete, which a client sees as fewer bytes than the declared length. Each such
//! transfer is counted once in `Cuts`, under the bound it broke first.

use std::future::Future;
use std::io::{self, IoSlice};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::{Instant, Sleep, sleep_until};

use super::{Cut, Cuts};

/// How often a transfer's rate is checked, and the grace before the first check.
pub(super) const WINDOW: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub(super) struct Pacing {
    /// How long one write may wait for the peer without progress.
    pub stall: Duration,
    /// How long a transfer may take when no minimum rate is set.
    pub deadline: Duration,
    /// Bytes per second a transfer must average after its first window; zero turns this off.
    pub minimum_rate: u64,
    pub window: Duration,
    /// Where transfers that break a bound are counted.
    pub cuts: Arc<Cuts>,
}

/// Set when a connection's current answer has handed over its last bytes, so the flush that
/// follows ends the transfer.
#[derive(Default)]
pub(super) struct AnswerEnd(AtomicBool);

impl AnswerEnd {
    pub(super) fn mark(&self) {
        self.0.store(true, Ordering::Release);
    }

    fn take(&self) -> bool {
        self.0.swap(false, Ordering::AcqRel)
    }
}

struct Transfer {
    started: Instant,
    written: u64,
    /// Whether this transfer has been counted as cut.
    counted: bool,
}

impl Transfer {
    fn new(started: Instant) -> Transfer {
        Transfer { started, written: 0, counted: false }
    }
}

impl Pacing {
    /// When the transfer breaks its bound unless it writes more; `None` when that is never.
    fn cut(&self, transfer: &Transfer) -> Option<Instant> {
        if self.minimum_rate == 0 {
            return transfer.started.checked_add(self.deadline);
        }

        // Bytes owed per window. At the end of window `k` (counting from 1) the transfer must
        // have written `k - 1` quotas, so with `written` bytes it fails at the end of window
        // `written / quota + 2`.
        let quota = (u128::from(self.minimum_rate) * self.window.as_millis() / 1000).max(1);
        let windows = u32::try_from(u128::from(transfer.written) / quota + 2).ok()?;

        transfer.started.checked_add(self.window.checked_mul(windows)?)
    }
}

pub(super) struct WriteTimeout<T> {
    stream: T,
    pacing: Pacing,
    transfer: Option<Transfer>,
    stalled_since: Option<Instant>,
    timer: Option<Pin<Box<Sleep>>>,
    /// Marked when the answer being written has ended.
    end: Arc<AnswerEnd>,
    /// When the connection was last flushed in the middle of an answer.
    flushed_at: Option<Instant>,
}

impl<T> WriteTimeout<T> {
    pub(super) fn new(stream: T, pacing: Pacing, end: Arc<AnswerEnd>) -> Self {
        Self {
            stream,
            pacing,
            transfer: None,
            stalled_since: None,
            timer: None,
            end,
            flushed_at: None,
        }
    }

    /// When the current transfer breaks a bound unless the peer takes more, and which bound that
    /// is; the stall bound when both fall at the same moment.
    fn wake(&mut self, now: Instant) -> Option<(Instant, Cut)> {
        let transfer = self.transfer.get_or_insert_with(|| Transfer::new(now));
        let stall = self.stalled_since.map(|since| (since + self.pacing.stall, Cut::Stall));
        let paced = if self.pacing.minimum_rate == 0 { Cut::Deadline } else { Cut::Rate };
        let pace = self.pacing.cut(transfer).map(|wake| (wake, paced));

        // `min_by_key` keeps the first of equal elements, so a tie goes to the stall bound.
        [stall, pace].into_iter().flatten().min_by_key(|(wake, _)| *wake)
    }

    /// Ends the transfer for breaking `cut`, counting it the first time.
    fn cut(&mut self, cut: Cut) -> Poll<io::Result<usize>> {
        if let Some(transfer) = &mut self.transfer
            && !transfer.counted
        {
            transfer.counted = true;
            self.pacing.cuts.record(cut);
        }

        Poll::Ready(Err(io::ErrorKind::TimedOut.into()))
    }

    /// Writes through `write` unless the transfer is already past a bound, in which case
    /// nothing more is sent.
    fn write(
        &mut self,
        cx: &mut Context<'_>,
        write: impl FnOnce(Pin<&mut T>, &mut Context<'_>) -> Poll<io::Result<usize>>,
    ) -> Poll<io::Result<usize>>
    where
        T: Unpin,
    {
        let now = Instant::now();

        // The server had nothing to send between the last flush and this write.
        if let Some(flushed) = self.flushed_at.take()
            && let Some(transfer) = &mut self.transfer
        {
            transfer.started += now - flushed;
        }

        if let Some((wake, cut)) = self.wake(now)
            && wake <= now
        {
            return self.cut(cut);
        }

        let result = write(Pin::new(&mut self.stream), cx);

        self.check(cx, result)
    }

    fn check(
        &mut self,
        cx: &mut Context<'_>,
        result: Poll<io::Result<usize>>,
    ) -> Poll<io::Result<usize>> {
        let now = Instant::now();

        match result {
            // A write that went through is reported as such; a bound it crossed stops the next.
            Poll::Ready(Ok(written)) => {
                let transfer = self.transfer.get_or_insert_with(|| Transfer::new(now));

                transfer.written = transfer.written.saturating_add(written as u64);
                self.stalled_since = None;

                return Poll::Ready(Ok(written));
            }
            Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
            Poll::Pending => {
                self.stalled_since.get_or_insert(now);
            }
        }

        let Some((wake, cut)) = self.wake(now) else { return Poll::Pending };

        if wake <= now {
            return self.cut(cut);
        }

        let timer = self.timer.get_or_insert_with(|| Box::pin(sleep_until(wake)));

        if timer.deadline() != wake {
            timer.as_mut().reset(wake);
        }

        if timer.as_mut().poll(cx).is_ready() {
            return self.cut(cut);
        }

        Poll::Pending
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for WriteTimeout<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for WriteTimeout<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.write(cx, |stream, cx| stream.poll_write(cx, bytes))
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffers: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        self.write(cx, |stream, cx| stream.poll_write_vectored(cx, buffers))
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    /// The connection flushes each time it has handed the peer everything it buffered. A flush
    /// after the answer's body has ended ends the transfer; any other leaves it running, paused
    /// until the next write.
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let result = Pin::new(&mut self.stream).poll_flush(cx);

        if matches!(result, Poll::Ready(Ok(()))) {
            self.stalled_since = None;

            if self.end.take() {
                self.transfer = None;
                self.flushed_at = None;
            } else if self.transfer.is_some() {
                // A later flush with nothing written in between does not move the start of the pause.
                self.flushed_at.get_or_insert_with(Instant::now);
            }
        }

        result
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};
    use tokio::time::sleep;

    const HOUR: Duration = Duration::from_secs(3600);

    fn pacing(minimum_rate: u64, deadline: Duration) -> Pacing {
        Pacing {
            stall: Duration::from_secs(30),
            deadline,
            minimum_rate,
            window: WINDOW,
            cuts: Arc::default(),
        }
    }

    /// The transfers counted as cut, as `[rate, deadline, stall]`.
    fn counted(pacing: &Pacing) -> [u64; 3] {
        pacing.cuts.by_reason().map(|(_, count)| count)
    }

    type Outcome = Result<(), (io::ErrorKind, Duration)>;

    type Connection = WriteTimeout<DuplexStream>;

    fn connection(stream: DuplexStream, pacing: Pacing) -> (Connection, Arc<AnswerEnd>) {
        let end = Arc::new(AnswerEnd::default());

        (WriteTimeout::new(stream, pacing, end.clone()), end)
    }

    /// Writes `total` bytes as the server writes an answer: 64 KiB at a time, each part flushed,
    /// with the end marked before the last flush.
    async fn write_answer(
        stream: &mut Connection,
        end: &AnswerEnd,
        total: usize,
    ) -> io::Result<()> {
        let part = vec![b'x'; 64 * 1024];
        let mut sent = 0;

        while sent < total {
            let size = part.len().min(total - sent);

            stream.write_all(&part[..size]).await?;
            sent += size;

            if sent == total {
                end.mark();
            }

            stream.flush().await?;
        }

        Ok(())
    }

    /// Writes one answer of `total` bytes on a connection of its own; says when it failed, if it
    /// did.
    fn answer(
        stream: DuplexStream,
        pacing: Pacing,
        total: usize,
    ) -> tokio::task::JoinHandle<Outcome> {
        tokio::spawn(async move {
            let started = Instant::now();
            let (mut stream, end) = connection(stream, pacing);

            write_answer(&mut stream, &end, total)
                .await
                .map_err(|error| (error.kind(), started.elapsed()))
        })
    }

    /// Reads `rate` bytes a second until the writer goes away; returns what arrived.
    async fn read_at(mut peer: DuplexStream, rate: usize) -> usize {
        let mut buffer = vec![0; rate];
        let mut received = 0;

        loop {
            match peer.read(&mut buffer).await {
                Ok(0) | Err(_) => return received,
                Ok(read) => received += read,
            }

            sleep(Duration::from_secs(1)).await;
        }
    }

    #[tokio::test]
    async fn blocked_writes_expire_and_idle_time_before_a_write_is_free() {
        let (stream, mut peer) = duplex(1);
        let pacing = Pacing { stall: Duration::from_millis(10), ..pacing(0, HOUR) };
        let (mut stream, _) = connection(stream, pacing);
        stream.write_all(b"a").await.unwrap();
        sleep(Duration::from_millis(20)).await;
        assert_eq!(peer.read_u8().await.unwrap(), b'a');
        stream.write_all(b"b").await.unwrap();
        let error = tokio::time::timeout(Duration::from_secs(2), stream.write_all(b"c"))
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    #[tokio::test(start_paused = true)]
    async fn a_reader_below_the_minimum_rate_is_cut_after_the_first_window() {
        let (stream, peer) = duplex(64 * 1024);
        let pacing = pacing(16 * 1024, Duration::from_secs(120));
        let writer = answer(stream, pacing.clone(), 4 << 20);
        let received = read_at(peer, 1024).await;

        // Every read lets the writer progress, so only the rate can end this transfer.
        assert_eq!(writer.await.unwrap(), Err((io::ErrorKind::TimedOut, 2 * WINDOW)));
        assert!(received < 4 << 20);
        assert_eq!(counted(&pacing), [1, 0, 0]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_reader_at_half_the_minimum_rate_is_cut_though_each_part_is_flushed() {
        let (stream, peer) = duplex(64 * 1024);
        let pacing = pacing(16 * 1024, Duration::from_secs(120));
        let writer = answer(stream, pacing.clone(), 4 << 20);
        let received = read_at(peer, 8 * 1024).await;

        assert_eq!(writer.await.unwrap().map_err(|(kind, _)| kind), Err(io::ErrorKind::TimedOut));
        assert!(received < 4 << 20);
        assert_eq!(counted(&pacing), [1, 0, 0]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_reader_at_the_minimum_rate_may_take_longer_than_the_deadline() {
        // Six MiB at 20 KiB a second take five minutes, more than twice the deadline.
        let (stream, peer) = duplex(256 * 1024);
        let pacing = pacing(16 * 1024, Duration::from_secs(120));
        let writer = answer(stream, pacing.clone(), 6 << 20);
        let received = read_at(peer, 20 * 1024).await;

        assert_eq!(writer.await.unwrap(), Ok(()));
        assert_eq!(received, 6 << 20);
        assert_eq!(counted(&pacing), [0, 0, 0], "a completed transfer is not counted");
    }

    #[tokio::test(start_paused = true)]
    async fn without_a_minimum_rate_the_deadline_ends_a_transfer() {
        let (stream, peer) = duplex(64 * 1024);
        let pacing = pacing(0, Duration::from_secs(120));
        let writer = answer(stream, pacing.clone(), 4 << 20);
        let _ = read_at(peer, 16 * 1024).await;

        assert_eq!(writer.await.unwrap(), Err((io::ErrorKind::TimedOut, Duration::from_secs(120))));
        assert_eq!(counted(&pacing), [0, 1, 0]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stalled_transfer_is_counted_once_however_often_it_is_written_to() {
        let (stream, _peer) = duplex(1);
        let pacing = Pacing { stall: Duration::from_secs(5), ..pacing(16 * 1024, HOUR) };
        let (mut stream, _) = connection(stream, pacing.clone());

        stream.write_all(b"a").await.unwrap();

        // The peer takes nothing, so the stall bound comes long before the first rate check.
        let started = Instant::now();
        let error = stream.write_all(b"b").await.unwrap_err();

        assert_eq!((error.kind(), started.elapsed()), (io::ErrorKind::TimedOut, pacing.stall));

        let again = stream.write_all(b"c").await.unwrap_err();

        assert_eq!(again.kind(), io::ErrorKind::TimedOut);
        assert_eq!(counted(&pacing), [0, 0, 1]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_write_past_the_bound_sends_nothing() {
        let (stream, mut peer) = duplex(1 << 20);
        let (mut stream, _) = connection(stream, pacing(0, Duration::from_secs(1)));

        stream.write_all(b"a").await.unwrap();
        sleep(Duration::from_secs(2)).await;

        let error = stream.write_all(b"b").await.unwrap_err();

        drop(stream);

        let mut received = Vec::new();

        peer.read_to_end(&mut received).await.unwrap();
        assert_eq!((error.kind(), received.as_slice()), (io::ErrorKind::TimedOut, &b"a"[..]));
    }

    #[tokio::test(start_paused = true)]
    async fn idle_time_between_answers_on_one_connection_is_not_charged() {
        let (stream, peer) = duplex(64 * 1024);
        let pacing = pacing(16 * 1024, Duration::from_secs(1));
        let (mut stream, end) = connection(stream, pacing.clone());
        let reader = tokio::spawn(read_at(peer, 20 * 1024));

        // A small answer, a minute with nothing to send, then a large one read at 20 KiB a second.
        write_answer(&mut stream, &end, 1000).await.unwrap();
        sleep(Duration::from_secs(60)).await;
        write_answer(&mut stream, &end, 1 << 20).await.unwrap();
        drop(stream);

        assert_eq!(reader.await.unwrap(), 1000 + (1 << 20));
        assert_eq!(counted(&pacing), [0, 0, 0]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_pause_with_nothing_to_send_is_not_charged() {
        let (stream, peer) = duplex(64 * 1024);
        let pacing = pacing(16 * 1024, Duration::from_secs(1));
        let (mut stream, end) = connection(stream, pacing.clone());
        let reader = tokio::spawn(read_at(peer, 20 * 1024));

        // The first part of an answer, a minute before the server has the rest, then the rest
        // read at 20 KiB a second.
        stream.write_all(&[b'x'; 1000]).await.unwrap();
        stream.flush().await.unwrap();
        sleep(Duration::from_secs(60)).await;
        write_answer(&mut stream, &end, 1 << 20).await.unwrap();
        drop(stream);

        assert_eq!(reader.await.unwrap(), 1000 + (1 << 20));
        assert_eq!(counted(&pacing), [0, 0, 0]);
    }
}
