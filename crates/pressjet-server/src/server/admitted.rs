//! Answers that keep their request admitted, and their bytes counted, until the connection has
//! taken them.
//!
//! A response body is dropped once the connection has buffered its last bytes. Handing an answer
//! over one slice at a time means the connection asks for the next slice only as the client takes
//! the previous ones, so the guards an [`Admitted`] body carries last as long as the transfer.

use std::collections::HashMap;
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use axum::body::Bytes;
use hyper::body::{Body as HttpBody, Frame, SizeHint};
use tokio::sync::Notify;
use tokio::time::Instant;

use super::{Admission, KeyAdmission};
use crate::pool::Failure;

/// The slots a request takes when it is admitted.
pub(super) type Slots = (Admission, KeyAdmission);

/// The size of each slice of an answer handed to the connection.
const SLICE: usize = 64 * 1024;

/// Bytes of answers held in memory for their clients, across all requests and per key.
///
/// An answer that fits takes its room at once, whatever larger answers are waiting, so small
/// answers never queue behind a large one. A key that already holds its share is refused rather
/// than queued, so one key cannot keep the others waiting.
pub(super) struct ByteBudget {
    shared: Arc<Shared>,
}

struct Shared {
    capacity: usize,
    state: Mutex<State>,
    released: Notify,
}

#[derive(Default)]
struct State {
    used: usize,
    keys: HashMap<String, usize>,
}

/// An answer's share of the [`ByteBudget`], returned when the answer is dropped.
pub(super) struct ByteBudgetGuard {
    _held: Option<Held>,
}

struct Held {
    shared: Arc<Shared>,
    key: String,
    size: usize,
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock().expect("response bytes");

        state.used -= self.size;

        if let Some(held) = state.keys.get_mut(&self.key) {
            *held -= self.size;

            if *held == 0 {
                state.keys.remove(&self.key);
            }
        }

        drop(state);
        self.shared.released.notify_waiters();
    }
}

impl ByteBudget {
    /// A budget of `capacity` bytes.
    pub(super) fn new(capacity: usize) -> ByteBudget {
        let state = Mutex::default();

        ByteBudget { shared: Arc::new(Shared { capacity, state, released: Notify::new() }) }
    }

    /// Takes room for `size` bytes of `key`'s answer, where the key may hold `share` bytes in
    /// all. A key over its share is refused with `429 rate_limited`; otherwise the answer waits
    /// until it fits, and is refused with `503 server_busy` if it does not by `deadline`.
    pub(super) async fn reserve(
        &self,
        key: &str,
        share: usize,
        size: usize,
        deadline: Instant,
    ) -> Result<ByteBudgetGuard, Failure> {
        // A key's share holds the largest answer, so one answer alone always fits.
        let share = share.min(self.shared.capacity);
        let size = size.min(share);

        loop {
            let released = self.shared.released.notified();
            let mut released = std::pin::pin!(released);

            // Registered before looking, so a release between the look and the wait is seen.
            released.as_mut().enable();

            if let Some(guard) = self.try_reserve(key, share, size)? {
                return Ok(guard);
            }

            if tokio::time::timeout_at(deadline, released).await.is_err() {
                return Err(Failure::new(503, "server_busy"));
            }
        }
    }

    fn try_reserve(
        &self,
        key: &str,
        share: usize,
        size: usize,
    ) -> Result<Option<ByteBudgetGuard>, Failure> {
        let shared = &self.shared;
        let mut state = shared.state.lock().expect("response bytes");
        let held = state.keys.get(key).copied().unwrap_or(0);

        if held + size > share {
            let detail =
                format!("This API key already has {held} bytes of answers waiting for its clients");

            return Err(Failure {
                detail: Some(detail.into()),
                ..Failure::new(429, "rate_limited")
            });
        }

        if state.used + size > shared.capacity {
            return Ok(None);
        }

        state.used += size;
        *state.keys.entry(key.to_owned()).or_default() += size;

        let held = Held { shared: shared.clone(), key: key.to_owned(), size };

        Ok(Some(ByteBudgetGuard { _held: Some(held) }))
    }
}

impl ByteBudgetGuard {
    /// For answers whose bytes are held elsewhere already, such as stored artifacts.
    pub(super) fn none() -> ByteBudgetGuard {
        ByteBudgetGuard { _held: None }
    }
}

/// An answer already in memory, handed over [`SLICE`] bytes at a time.
pub(super) struct Slices(Bytes);

impl Slices {
    pub(super) fn new(bytes: Bytes) -> Slices {
        Slices(bytes)
    }
}

impl HttpBody for Slices {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        if self.0.is_empty() {
            return Poll::Ready(None);
        }

        let size = self.0.len().min(SLICE);

        Poll::Ready(Some(Ok(Frame::data(self.0.split_to(size)))))
    }

    fn is_end_stream(&self) -> bool {
        self.0.is_empty()
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.0.len() as u64)
    }
}

/// A body that holds its request's admission and its share of the byte budget until the
/// connection has taken the last of it, or the client has gone.
pub(super) struct Admitted<B> {
    body: B,
    _admission: Arc<Slots>,
    _bytes: ByteBudgetGuard,
}

impl<B> Admitted<B> {
    pub(super) fn new(body: B, admission: Arc<Slots>, bytes: ByteBudgetGuard) -> Admitted<B> {
        Admitted { body, _admission: admission, _bytes: bytes }
    }
}

impl<B: HttpBody + Unpin> HttpBody for Admitted<B> {
    type Data = B::Data;
    type Error = B::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<B::Data>, B::Error>>> {
        Pin::new(&mut self.body).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn slices_keep_every_byte_and_the_exact_length() {
        let bytes = Bytes::from((0..200_000u32).map(|n| n as u8).collect::<Vec<_>>());
        let body = axum::body::Body::new(Slices::new(bytes.clone()));

        assert_eq!(body.size_hint().exact(), Some(200_000));
        assert_eq!(axum::body::to_bytes(body, usize::MAX).await.unwrap(), bytes);
    }

    #[tokio::test(start_paused = true)]
    async fn the_budget_waits_for_room_then_refuses() {
        let budget = ByteBudget::new(100);
        let held = budget.reserve("a", 100, 80, Instant::now()).await.ok();
        let deadline = Instant::now() + Duration::from_secs(5);
        let refused =
            budget.reserve("b", 100, 30, deadline).await.err().map(|failure| failure.code);

        assert_eq!(refused, Some("server_busy"));
        assert_eq!(Instant::now(), deadline);

        drop(held);
        assert!(budget.reserve("b", 100, 100, Instant::now()).await.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn a_key_over_its_share_is_refused_at_once_and_others_still_fit() {
        let budget = ByteBudget::new(100);
        let later = Instant::now() + Duration::from_secs(5);
        let _held = budget.reserve("a", 40, 40, later).await.unwrap();
        let refused = budget.reserve("a", 40, 1, later).await.err().map(|failure| failure.status);

        assert_eq!(refused, Some(429));
        assert!(budget.reserve("b", 40, 40, Instant::now()).await.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_that_fits_does_not_wait_behind_a_larger_one() {
        let budget = Arc::new(ByteBudget::new(100));
        let held = budget.reserve("a", 100, 60, Instant::now()).await.unwrap();
        let waiting = budget.clone();
        let large = tokio::spawn(async move {
            waiting.reserve("b", 100, 60, Instant::now() + Duration::from_secs(5)).await.is_ok()
        });

        tokio::task::yield_now().await;
        assert!(budget.reserve("c", 100, 40, Instant::now()).await.is_ok());

        // Released room goes to the waiter.
        drop(held);
        assert!(large.await.unwrap());
    }
}
