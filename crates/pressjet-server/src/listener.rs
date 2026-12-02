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
    /// Addresses, besides the machine's own, that are not counted per address: proxies that
    /// carry many clients' connections.
    pub exempt: Vec<Network>,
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

/// Debian and Ubuntu map the machine's own hostname to this address.
const HOSTNAME_LOOPBACK: Ipv4Addr = Ipv4Addr::new(127, 0, 1, 1);

/// Whether the address is the machine's own: 127.0.0.1, ::1, or 127.0.1.1, where some systems
/// put the hostname. Other loopback addresses count like any client's.
pub fn is_local(address: IpAddr) -> bool {
    match canonical(address) {
        IpAddr::V4(v4) => v4 == Ipv4Addr::LOCALHOST || v4 == HOSTNAME_LOOPBACK,
        IpAddr::V6(v6) => v6 == Ipv6Addr::LOCALHOST,
    }
}

/// An address or a range of addresses, written `192.0.2.10` or `10.0.0.0/8`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Network {
    address: IpAddr,
    prefix: u8,
}

impl Network {
    pub fn single(address: IpAddr) -> Network {
        let address = canonical(address);
        let prefix = if address.is_ipv4() { 32 } else { 128 };

        Network { address, prefix }
    }

    pub fn contains(&self, address: IpAddr) -> bool {
        fn masked(bits: u128, width: u32, prefix: u8) -> u128 {
            bits.checked_shr(width - u32::from(prefix)).unwrap_or(0)
        }

        match (self.address, canonical(address)) {
            (IpAddr::V4(range), IpAddr::V4(address)) => {
                masked(range.to_bits().into(), 32, self.prefix)
                    == masked(address.to_bits().into(), 32, self.prefix)
            }
            (IpAddr::V6(range), IpAddr::V6(address)) => {
                masked(range.to_bits(), 128, self.prefix)
                    == masked(address.to_bits(), 128, self.prefix)
            }
            _ => false,
        }
    }
}

impl std::str::FromStr for Network {
    type Err = ();

    fn from_str(text: &str) -> Result<Network, ()> {
        let (address, prefix) = match text.trim().split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text.trim(), None),
        };
        let network = Network::single(address.parse().map_err(|_| ())?);
        let width = network.prefix;
        let prefix = match prefix {
            None => width,
            // A mapped IPv4 range is written with its IPv6 prefix length.
            Some(prefix) => {
                let prefix: u8 = prefix.parse().map_err(|_| ())?;
                let mapped = address.parse::<Ipv6Addr>().is_ok() && network.address.is_ipv4();
                let prefix = if mapped { prefix.checked_sub(96).ok_or(())? } else { prefix };

                if prefix > width {
                    return Err(());
                }

                prefix
            }
        };

        Ok(Network { prefix, ..network })
    }
}

/// Open connections per address group.
pub struct PeerLimits {
    maximum: usize,
    exempt: Vec<Network>,
    open: Mutex<HashMap<IpAddr, usize>>,
}

/// One admitted connection's place in its address's count, given back when dropped.
pub struct PeerSlot {
    limits: Arc<PeerLimits>,
    group: Option<IpAddr>,
}

impl PeerLimits {
    pub fn new(maximum: usize, exempt: Vec<Network>) -> Arc<PeerLimits> {
        Arc::new(PeerLimits { maximum, exempt, open: Mutex::default() })
    }

    /// Whether connections from this address are not counted.
    fn exempt(&self, address: IpAddr) -> bool {
        self.maximum == 0
            || is_local(address)
            || self.exempt.iter().any(|network| network.contains(address))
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
    let peers = PeerLimits::new(limits.maximum_per_address, limits.exempt);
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
        let peers = PeerLimits::new(2, Vec::new());
        let first = peers.admit(ip("203.0.113.5")).expect("a first connection");
        let _second = peers.admit(ip("203.0.113.5")).expect("a second connection");

        assert!(peers.admit(ip("203.0.113.5")).is_none(), "a third is over the cap");
        assert!(peers.admit(ip("203.0.113.6")).is_some(), "another address has its own count");

        drop(first);

        assert!(peers.admit(ip("203.0.113.5")).is_some(), "a closed connection frees its place");
    }

    #[test]
    fn groups_ipv6_by_64_and_mapped_ipv4_as_ipv4() {
        let peers = PeerLimits::new(1, Vec::new());
        let _held = peers.admit(ip("2001:db8:1:2::1")).expect("a connection");

        assert!(peers.admit(ip("2001:db8:1:2:ffff::9")).is_none(), "the same /64");
        assert!(peers.admit(ip("2001:db8:1:3::1")).is_some(), "another /64");

        let _v4 = peers.admit(ip("198.51.100.7")).expect("a connection");

        assert!(peers.admit(ip("::ffff:198.51.100.7")).is_none(), "the same IPv4 address");
    }

    #[test]
    fn the_local_address_and_the_exempt_address_are_not_counted() {
        let peers = PeerLimits::new(1, vec![Network::single(ip("127.0.0.9"))]);
        let held: Vec<_> = ["127.0.0.1", "::1", "::ffff:127.0.0.1", "127.0.0.9"]
            .into_iter()
            .flat_map(|address| [peers.admit(ip(address)), peers.admit(ip(address))])
            .collect();

        assert!(held.iter().all(Option::is_some));

        let _other = peers.admit(ip("127.0.0.2")).expect("a connection");

        assert!(peers.admit(ip("127.0.0.2")).is_none(), "other loopback addresses are counted");
        assert!(
            PeerLimits::new(0, Vec::new()).admit(ip("203.0.113.5")).is_some(),
            "zero turns it off"
        );
    }

    #[test]
    fn the_hostname_loopback_address_is_local() {
        // Debian and Ubuntu map the machine's own hostname to 127.0.1.1.
        assert!(is_local(ip("127.0.1.1")));
        assert!(is_local(ip("::ffff:127.0.1.1")));
        assert!(!is_local(ip("127.0.0.2")));
    }

    #[test]
    fn reads_addresses_and_ranges() {
        let network = |text: &str| text.parse::<Network>();
        let range = network("10.1.0.0/16").expect("a range");

        assert!(range.contains(ip("10.1.200.3")) && range.contains(ip("::ffff:10.1.0.1")));
        assert!(!range.contains(ip("10.2.0.1")) && !range.contains(ip("2001:db8::1")));
        assert!(network("0.0.0.0/0").expect("everything").contains(ip("203.0.113.5")));
        assert!(network(" 192.0.2.10 ").expect("one address").contains(ip("192.0.2.10")));
        assert!(!network("192.0.2.10").expect("one address").contains(ip("192.0.2.11")));

        let v6 = network("2001:db8:1::/48").expect("an IPv6 range");

        assert!(v6.contains(ip("2001:db8:1:ffff::1")) && !v6.contains(ip("2001:db8:2::1")));
        assert!(network("::ffff:10.0.0.0/104").expect("a mapped range").contains(ip("10.9.9.9")));
        assert!(network("::/0").expect("all IPv6").contains(ip("2001:db8::1")));

        for wrong in
            ["", "10.0.0.0/33", "2001:db8::/129", "10.0.0.0/x", "proxy", "::ffff:1.2.3.4/90"]
        {
            assert!(network(wrong).is_err(), "{wrong}");
        }
    }
}
