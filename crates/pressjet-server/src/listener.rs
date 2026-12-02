//! Accepting connections: HTTP/1.1 with a deadline for the first byte and for request headers, a
//! cap on open connections overall and from any one address, so a caller that opens connections
//! and sends nothing cannot hold them for long, take every slot, or exhaust the server's file
//! descriptors.

mod write_timeout;

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// How long in-flight requests may take to finish once the server is told to stop.
const DRAIN: Duration = Duration::from_secs(30);

/// Connections beyond the overall cap kept for the machine's own loopback address, so a local
/// health check still gets an answer while every other slot is taken.
const LOCAL_RESERVE: usize = 16;

pub struct Limits {
    /// Connections open at once; further ones are closed as soon as they are accepted.
    pub maximum_connections: usize,
    /// Connections open at once from one address (an IPv6 /64 counts as one); zero for no cap.
    pub maximum_per_address: usize,
    /// One more address, besides 127.0.0.1 and ::1, that is not counted per address.
    pub exempt_address: Option<IpAddr>,
    /// How long a new connection may stay silent before its first byte arrives.
    pub first_byte_timeout: Duration,
    /// How long a request's headers may take to arrive, which also bounds an idle keep-alive.
    pub header_timeout: Duration,
    /// How long a pending write may wait for the peer without progress.
    pub write_timeout: Duration,
    /// How long an answer may take to reach a client when no minimum rate is set.
    pub response_deadline: Duration,
    /// Bytes per second a client must take, on average, after the first ten seconds of an answer.
    pub minimum_write_rate: u64,
}

/// An IPv4-mapped IPv6 address as its IPv4 address; any other address as it is.
fn canonical(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(address, IpAddr::V4),
        IpAddr::V4(_) => address,
    }
}

/// The address a connection counts against: an IPv4 address, or the /64 of an IPv6 address, as
/// one host usually holds a whole /64.
pub fn address_group(address: IpAddr) -> IpAddr {
    match canonical(address) {
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from_bits(v6.to_bits() & !u128::from(u64::MAX))),
        v4 => v4,
    }
}

/// Whether the address is the machine's own loopback address, 127.0.0.1 or ::1.
pub fn is_local(address: IpAddr) -> bool {
    matches!(canonical(address), IpAddr::V4(Ipv4Addr::LOCALHOST) | IpAddr::V6(Ipv6Addr::LOCALHOST))
}

/// Open connections per address group.
pub struct PeerLimits {
    maximum: usize,
    exempt: Option<IpAddr>,
    open: Mutex<HashMap<IpAddr, usize>>,
}

/// One admitted connection's place in its address's count, given back when dropped.
pub struct PeerSlot {
    limits: Arc<PeerLimits>,
    group: Option<IpAddr>,
}

impl PeerLimits {
    pub fn new(maximum: usize, exempt: Option<IpAddr>) -> Arc<PeerLimits> {
        Arc::new(PeerLimits { maximum, exempt, open: Mutex::default() })
    }

    /// Whether connections from this address are not counted.
    fn exempt(&self, address: IpAddr) -> bool {
        self.maximum == 0
            || is_local(address)
            || self.exempt.is_some_and(|exempt| canonical(exempt) == canonical(address))
    }

    /// Counts a connection from `address`, or `None` when that address already has the most.
    pub fn admit(self: &Arc<Self>, address: IpAddr) -> Option<PeerSlot> {
        if self.exempt(address) {
            return Some(PeerSlot { limits: self.clone(), group: None });
        }

        let group = address_group(address);
        let mut open = self.open.lock().expect("connections per address");
        let count = open.entry(group).or_insert(0);

        if *count >= self.maximum {
            return None;
        }

        *count += 1;

        Some(PeerSlot { limits: self.clone(), group: Some(group) })
    }
}

impl Drop for PeerSlot {
    fn drop(&mut self) {
        let Some(group) = self.group else { return };
        let mut open = self.limits.open.lock().expect("connections per address");

        if let Some(count) = open.get_mut(&group) {
            *count -= 1;

            if *count == 0 {
                open.remove(&group);
            }
        }
    }
}

/// The places a connection holds while it is open.
struct Admission {
    _overall: OwnedSemaphorePermit,
    _address: PeerSlot,
}

/// Builds a router for each peer and lets open requests drain for up to 30 seconds after `stop`.
pub async fn serve(
    listener: TcpListener,
    router: impl Fn(SocketAddr) -> Router,
    limits: Limits,
    stop: impl std::future::Future<Output = ()>,
) -> std::io::Result<()> {
    let slots = Arc::new(Semaphore::new(limits.maximum_connections));
    let reserve = Arc::new(Semaphore::new(LOCAL_RESERVE));
    let peers = PeerLimits::new(limits.maximum_per_address, limits.exempt_address);
    let first_byte = limits.first_byte_timeout;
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

        // A connection over a cap is closed at once, so it holds no descriptor or task.
        let Some(address) = peers.admit(peer.ip()) else { continue };
        let overall = match slots.clone().try_acquire_owned() {
            Ok(slot) => slot,
            Err(_) if is_local(peer.ip()) => match reserve.clone().try_acquire_owned() {
                Ok(slot) => slot,
                Err(_) => continue,
            },
            Err(_) => continue,
        };
        let admission = Admission { _overall: overall, _address: address };

        let _ = stream.set_nodelay(true);

        let service = TowerToHyperService::new(router(peer));
        let builder = builder.clone();
        let watcher = graceful.watcher();

        tokio::spawn(async move {
            // Until its first byte a connection gets a short deadline; after it, the header
            // deadline applies.
            match tokio::time::timeout(first_byte, stream.peek(&mut [0u8; 1])).await {
                Ok(Ok(read)) if read > 0 => {}
                _ => return,
            }

            let stream = write_timeout::WriteTimeout::new(stream, pacing);
            let connection = builder.serve_connection(TokioIo::new(stream), service);
            let _ = watcher.watch(connection).await;

            drop(admission);
        });
    }

    drop(listener);

    let _ = tokio::time::timeout(DRAIN, graceful.shutdown()).await;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().expect("an address")
    }

    #[test]
    fn counts_connections_per_address_and_gives_them_back() {
        let peers = PeerLimits::new(2, None);
        let first = peers.admit(ip("203.0.113.5")).expect("a first connection");
        let _second = peers.admit(ip("203.0.113.5")).expect("a second connection");

        assert!(peers.admit(ip("203.0.113.5")).is_none(), "a third is over the cap");
        assert!(peers.admit(ip("203.0.113.6")).is_some(), "another address has its own count");

        drop(first);

        assert!(peers.admit(ip("203.0.113.5")).is_some(), "a closed connection frees its place");
    }

    #[test]
    fn groups_ipv6_by_64_and_mapped_ipv4_as_ipv4() {
        let peers = PeerLimits::new(1, None);
        let _held = peers.admit(ip("2001:db8:1:2::1")).expect("a connection");

        assert!(peers.admit(ip("2001:db8:1:2:ffff::9")).is_none(), "the same /64");
        assert!(peers.admit(ip("2001:db8:1:3::1")).is_some(), "another /64");

        let _v4 = peers.admit(ip("198.51.100.7")).expect("a connection");

        assert!(peers.admit(ip("::ffff:198.51.100.7")).is_none(), "the same IPv4 address");
    }

    #[test]
    fn the_local_address_and_the_exempt_address_are_not_counted() {
        let peers = PeerLimits::new(1, Some(ip("127.0.0.9")));
        let held: Vec<_> = ["127.0.0.1", "::1", "::ffff:127.0.0.1", "127.0.0.9"]
            .into_iter()
            .flat_map(|address| [peers.admit(ip(address)), peers.admit(ip(address))])
            .collect();

        assert!(held.iter().all(Option::is_some));

        let _other = peers.admit(ip("127.0.0.2")).expect("a connection");

        assert!(peers.admit(ip("127.0.0.2")).is_none(), "other loopback addresses are counted");
        assert!(PeerLimits::new(0, None).admit(ip("203.0.113.5")).is_some(), "zero turns it off");
    }
}
