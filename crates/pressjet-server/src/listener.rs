//! Accepting connections: HTTP/1.1 with a deadline for request headers and a cap on open
//! connections, so a caller that opens connections and sends nothing cannot hold them forever or
//! exhaust the server's file descriptors.

mod write_timeout;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use tokio::net::TcpListener;
use tokio::sync::Semaphore;

/// How long in-flight requests may take to finish once the server is told to stop.
const DRAIN: Duration = Duration::from_secs(30);

pub struct Limits {
    /// Connections open at once; further ones wait in the kernel's accept queue.
    pub maximum_connections: usize,
    /// How long a request's headers may take to arrive, which also bounds an idle keep-alive.
    pub header_timeout: Duration,
    /// How long a pending write may wait for the peer without progress.
    pub write_timeout: Duration,
    /// How long an answer may take to reach a client when no minimum rate is set.
    pub response_deadline: Duration,
    /// Bytes per second a client must take, on average, after the first ten seconds of an answer.
    pub minimum_write_rate: u64,
}

/// Builds a router for each peer and lets open requests drain for up to 30 seconds after `stop`.
pub async fn serve(
    listener: TcpListener,
    router: impl Fn(SocketAddr) -> Router,
    limits: Limits,
    stop: impl std::future::Future<Output = ()>,
) -> std::io::Result<()> {
    let slots = Arc::new(Semaphore::new(limits.maximum_connections));
    let pacing = write_timeout::Pacing {
        stall: limits.write_timeout,
        deadline: limits.response_deadline,
        minimum_rate: limits.minimum_write_rate,
        window: write_timeout::WINDOW,
    };
    let graceful = GracefulShutdown::new();
    let mut builder = http1::Builder::new();

    builder.timer(TokioTimer::new()).header_read_timeout(limits.header_timeout).keep_alive(true);

    tokio::pin!(stop);

    loop {
        let slot = tokio::select! {
            _ = &mut stop => break,
            slot = slots.clone().acquire_owned() => slot.expect("the connection limit stays open"),
        };

        let (stream, peer) = tokio::select! {
            _ = &mut stop => break,
            accepted = listener.accept() => match accepted {
                Ok(connection) => connection,
                // Running out of descriptors or a reset before accept: try again shortly.
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
        };

        let _ = stream.set_nodelay(true);

        let service = TowerToHyperService::new(router(peer));
        let stream = write_timeout::WriteTimeout::new(stream, pacing);
        let connection = builder.serve_connection(TokioIo::new(stream), service);
        let watched = graceful.watch(connection);

        tokio::spawn(async move {
            let _ = watched.await;

            drop(slot);
        });
    }

    drop(listener);

    let _ = tokio::time::timeout(DRAIN, graceful.shutdown()).await;

    Ok(())
}
