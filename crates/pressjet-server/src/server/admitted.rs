//! Answers that keep their request admitted, and their bytes counted, until the connection has
//! taken them.
//!
//! A response body is dropped once the connection has buffered its last bytes. Handing an answer
//! over one slice at a time means the connection asks for the next slice only as the client takes
//! the previous ones, so the guards an [`Admitted`] body carries last as long as the transfer.

use std::convert::Infallible;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use axum::body::Bytes;
use hyper::body::{Body as HttpBody, Frame, SizeHint};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

use super::{Admission, KeyAdmission};
use crate::pool::Failure;

/// The slots a request takes when it is admitted.
pub(super) type Slots = (Admission, KeyAdmission);

/// The size of each slice of an answer handed to the connection.
const SLICE: usize = 64 * 1024;

/// Bytes of answers held in memory for their clients, across all requests.
pub(super) struct ByteBudget {
    bytes: Arc<Semaphore>,
    capacity: usize,
}

/// An answer's share of the [`ByteBudget`], returned when the answer is dropped.
pub(super) struct ByteBudgetGuard {
    _bytes: Option<OwnedSemaphorePermit>,
}

impl ByteBudget {
    pub(super) fn new(capacity: usize) -> ByteBudget {
        let capacity = capacity.min(u32::MAX as usize);

        ByteBudget { bytes: Arc::new(Semaphore::new(capacity)), capacity }
    }

    /// Waits until `size` bytes fit, in arrival order, and refuses with `503 server_busy` when
    /// they do not by `deadline`.
    pub(super) async fn reserve(
        &self,
        size: usize,
        deadline: Instant,
    ) -> Result<ByteBudgetGuard, Failure> {
        let bytes = u32::try_from(size.min(self.capacity)).unwrap_or(u32::MAX);
        let reserved =
            tokio::time::timeout_at(deadline, self.bytes.clone().acquire_many_owned(bytes));

        match reserved.await {
            Ok(Ok(permit)) => Ok(ByteBudgetGuard { _bytes: Some(permit) }),
            _ => Err(Failure::new(503, "server_busy")),
        }
    }
}

impl ByteBudgetGuard {
    /// For answers whose bytes are held elsewhere already, such as stored artifacts.
    pub(super) fn none() -> ByteBudgetGuard {
        ByteBudgetGuard { _bytes: None }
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
        let held = budget.reserve(80, Instant::now()).await.ok();
        let deadline = Instant::now() + Duration::from_secs(5);
        let refused = budget.reserve(30, deadline).await.err().map(|failure| failure.code);

        assert_eq!(refused, Some("server_busy"));
        assert_eq!(Instant::now(), deadline);

        drop(held);
        assert!(budget.reserve(100, Instant::now()).await.is_ok());
    }
}
