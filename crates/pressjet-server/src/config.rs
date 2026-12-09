//! Server configuration, read once from the environment at start.
//!
//! Every variable starts with `PRESSJET_`. A wrong value stops the start with a message that names
//! the variable, so a misconfigured server never runs with defaults it did not ask for.

use std::env;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use pressjet_engine::{Identity, Limits, Signer};
use zeroize::Zeroizing;

use crate::artifact;
use crate::keys::RateLimit;
use crate::listener::Network;

/// How callers prove who they are.
pub enum Authentication {
    /// One secret key from `PRESSJET_API_KEY`, allowed every operation.
    Single { key: String, rate_limit: Option<RateLimit> },
    /// A key file from `PRESSJET_API_KEYS_FILE`, re-read when it changes.
    File(PathBuf),
    /// No keys at all: only for a server that nothing untrusted can reach.
    Disabled { rate_limit: Option<RateLimit> },
    /// Organizations, projects, keys, plans and templates in PostgreSQL
    /// (`PRESSJET_AUTH=postgres`). The admin API needs the token from
    /// `PRESSJET_ADMIN_TOKEN_FILE`; a `worker` process, which serves no requests, needs none.
    Tenancy { admin_token: Option<Arc<Zeroizing<String>>> },
}

/// What this process does: `all` serves requests and claims durable jobs, `api` serves requests
/// and queues jobs for others to claim, `worker` claims jobs and answers only `/health` and
/// `/metrics`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Role {
    #[default]
    All,
    Api,
    Worker,
}

impl Role {
    pub fn claims(self) -> bool {
        self != Role::Api
    }

    fn read() -> Result<Self, String> {
        match env::var("PRESSJET_ROLE").as_deref() {
            Ok("all") | Ok("") | Err(env::VarError::NotPresent) => Ok(Role::All),
            Ok("api") => Ok(Role::Api),
            Ok("worker") => Ok(Role::Worker),
            _ => Err("PRESSJET_ROLE is \"all\", \"api\" or \"worker\"".to_owned()),
        }
    }
}

pub struct Config {
    pub role: Role,
    pub host: String,
    pub port: u16,
    pub authentication: Authentication,
    pub workers: usize,
    pub short_wait: Duration,
    pub maximum_queue: usize,
    /// Requests one key may have admitted at once when the operator sets it, unless its key-file
    /// entry says otherwise; see [`Config::admission_share`].
    pub maximum_per_key: Option<usize>,
    /// Jobs one key may have on workers at once when the operator sets it; see
    /// [`Config::running_share`].
    pub maximum_running_per_key: Option<usize>,
    /// Open connections at once.
    pub maximum_connections: usize,
    /// Open connections at once from one address (an IPv6 /64 counts as one); zero for no cap.
    pub maximum_connections_per_address: usize,
    /// How long a new connection may stay silent before its first byte.
    pub first_byte_timeout: Duration,
    /// Proxies whose connections are not counted per address.
    pub proxy_addresses: Vec<Network>,
    /// How long request headers may take to arrive.
    pub header_timeout: Duration,
    /// How long a pending response write may wait for the client without progress.
    pub write_timeout: Duration,
    /// How long an answer may take to reach its client when no minimum rate is set.
    pub response_write: Duration,
    /// Bytes per second a client must take, on average, after the first ten seconds of an
    /// answer; zero turns the check off.
    pub minimum_write_rate: u64,
    /// Bytes of rendered answers held for their clients at once, across all requests.
    pub maximum_inflight_response_bytes: usize,
    /// The part of those bytes one key may hold, when the operator sets it; see
    /// [`Config::response_byte_share`].
    pub maximum_inflight_response_bytes_per_key: Option<usize>,
    /// How long a request body may take to arrive once admitted.
    pub body_timeout: Duration,
    pub timeout: Duration,
    pub maximum_request_bytes: usize,
    pub limits: Limits,
    pub worker_heap_mb: usize,
    /// Resident memory, in MiB, above which a worker is replaced after its job, so the memory its
    /// allocator keeps after a large document goes back to the system; zero keeps every worker.
    /// Read from `/proc`, so it applies on Linux only.
    pub worker_recycle_rss_mib: usize,
    pub cache_bytes: usize,
    pub cache_ttl: Duration,
    /// When true, each refusal's reason is written to standard error too.
    pub log_failures: bool,
    /// When true, one JSON line per request goes to standard output.
    pub access_log: bool,
    /// When true, fresh renders carry a `Server-Timing` header with queue and render durations.
    pub server_timing: bool,
    /// The bearer token that opens `/metrics`; without one the endpoint does not exist.
    pub metrics_token: Option<String>,
    /// `None` when no certificate is configured: the sign operation then answers 501.
    pub signer: Option<Arc<Signer>>,
    /// The envelope key ring as raw JSON, checked at start; `None` makes `/v1/signing/*` answer
    /// 501. It travels to the worker with each signing job only.
    pub signing_keys: Option<Arc<Vec<u8>>>,
    pub html_socket: Option<PathBuf>,
    /// Where `/v1/generate` bodies of at least `spool_bytes` are written while they arrive
    /// (see `spool`); `None` keeps every body in memory.
    pub spool_dir: Option<PathBuf>,
    pub spool_bytes: usize,
    pub signatures: SignatureServices,
    /// Where durable jobs keep their PDFs, and for how long.
    pub artifacts: artifact::Settings,
}

/// What signatures above PAdES B-B and signature validation need from the deployment.
#[derive(Clone, Default)]
pub struct SignatureServices {
    /// The RFC 3161 time-stamp authority for B-T, B-LT and B-LTA (`PRESSJET_TSA_URL`).
    pub timestamp_url: Option<String>,
    /// An `Authorization` header value for a commercial authority (`PRESSJET_TSA_AUTHORIZATION`).
    pub timestamp_authorization: Option<Arc<Zeroizing<String>>>,
    /// Hosts the server may contact for OCSP and CRLs while it embeds validation data
    /// (`PRESSJET_REVOCATION_HOSTS`, comma-separated); `None` allows the hosts the signer's and
    /// the authority's own certificates name.
    pub revocation_hosts: Option<Vec<String>>,
    /// PEM anchors for B-LT and B-LTA signing and for `/v1/validate-signatures` requests
    /// that bring none (`PRESSJET_TRUST_ANCHORS`, a file path).
    pub trust_anchors: Option<Arc<String>>,
}

fn signature_services() -> Result<SignatureServices, String> {
    let text = |name: &str| {
        env::var(name).ok().map(|value| value.trim().to_owned()).filter(|value| !value.is_empty())
    };
    let timestamp_url = text("PRESSJET_TSA_URL");
    if let Some(url) = &timestamp_url
        && pressjet_pades::transport::url_host(url).is_none()
    {
        return Err(invalid("PRESSJET_TSA_URL (expected an http or https URL)"));
    }
    let trust_anchors = match text("PRESSJET_TRUST_ANCHORS") {
        Some(path) => {
            let pem = std::fs::read_to_string(&path)
                .map_err(|_| invalid("PRESSJET_TRUST_ANCHORS (unreadable file)"))?;
            let anchors = pressjet_pades::provider::read_certificates(pem.as_bytes())
                .map_err(|_| invalid("PRESSJET_TRUST_ANCHORS (expected PEM certificates)"))?;
            if anchors.is_empty() {
                return Err(invalid("PRESSJET_TRUST_ANCHORS (no certificate in the file)"));
            }
            Some(Arc::new(pem))
        }
        None => None,
    };
    Ok(SignatureServices {
        timestamp_url,
        timestamp_authorization: env::var("PRESSJET_TSA_AUTHORIZATION")
            .ok()
            .filter(|value| !value.is_empty())
            .map(|value| Arc::new(Zeroizing::new(value))),
        revocation_hosts: text("PRESSJET_REVOCATION_HOSTS").map(|hosts| {
            hosts
                .split(',')
                .map(|host| host.trim().to_ascii_lowercase())
                .filter(|host| !host.is_empty())
                .collect()
        }),
        trust_anchors,
    })
}

const MIB: usize = 1024 * 1024;
pub const DEFAULT_PORT: u16 = 8080;
pub const MINIMUM_SECRET_LENGTH: usize = 32;

fn invalid(name: &str) -> String {
    format!("Invalid Pressjet configuration: {name}")
}

pub(crate) fn integer(
    name: &str,
    fallback: usize,
    minimum: usize,
    maximum: usize,
) -> Result<usize, String> {
    let value = match env::var(name) {
        Ok(text) => text.trim().parse::<usize>().ok(),
        Err(_) => Some(fallback),
    };

    match value {
        Some(value) if value >= minimum && value <= maximum => Ok(value),
        _ => Err(format!("{} (expected {minimum} to {maximum})", invalid(name))),
    }
}

/// A number the operator may leave unset, so the server chooses one from the other settings.
fn optional(name: &str, minimum: usize, maximum: usize) -> Result<Option<usize>, String> {
    env::var_os(name).map(|_| integer(name, 0, minimum, maximum)).transpose()
}

/// Addresses and ranges separated by commas, such as `10.0.0.0/8, 192.0.2.10`.
fn networks(name: &str) -> Result<Vec<Network>, String> {
    let text = env::var(name).unwrap_or_default();

    text.split(',')
        .filter(|part| !part.trim().is_empty())
        .map(|part| part.parse())
        .collect::<Result<_, ()>>()
        .map_err(|_| {
            format!("{} (expected addresses or ranges separated by commas)", invalid(name))
        })
}

fn maximum_pixels() -> Result<u64, String> {
    integer("PRESSJET_MAX_PIXELS", 24_000_000, 1, 200_000_000).map(|pixels| pixels as u64)
}

/// The budgets of a render on this machine, where the caller is the owner of the machine.
pub(crate) fn local_limits() -> Result<Limits, String> {
    Ok(Limits {
        maximum_pages: 2_000,
        maximum_pixels: maximum_pixels()?,
        maximum_nodes: 500_000,
        maximum_response_bytes: 256 * MIB,
    })
}

fn flag(name: &str, fallback: bool) -> Result<bool, String> {
    match env::var(name).as_deref() {
        Err(_) => Ok(fallback),
        Ok("1" | "true") => Ok(true),
        Ok("0" | "false") => Ok(false),
        Ok(_) => Err(format!("{} (expected true or false)", invalid(name))),
    }
}

/// The listening port. Zero asks the system for any free port, which tests use to run several
/// servers side by side; the server prints the port it got.
pub fn port() -> Result<u16, String> {
    match env::var("PRESSJET_PORT") {
        Err(_) => Ok(DEFAULT_PORT),
        Ok(text) => text.trim().parse::<u16>().map_err(|_| invalid("PRESSJET_PORT")),
    }
}

/// The rate limit for the single key or for an open server; zero or unset means unlimited.
fn rate_limit() -> Result<Option<RateLimit>, String> {
    let per_minute = integer("PRESSJET_RATE_LIMIT_PER_MINUTE", 0, 0, 1_000_000)?;

    if per_minute == 0 {
        return Ok(None);
    }

    let burst = integer("PRESSJET_RATE_LIMIT_BURST", per_minute.div_ceil(6), 1, 1_000_000)?;

    Ok(Some(RateLimit { per_minute: per_minute as u32, burst: burst as u32 }))
}

fn authentication() -> Result<Authentication, String> {
    let key = env::var("PRESSJET_API_KEY").ok().filter(|key| !key.is_empty());
    let file = env::var("PRESSJET_API_KEYS_FILE").ok().filter(|path| !path.is_empty());
    let disabled = env::var("PRESSJET_AUTH").is_ok_and(|value| value == "disabled");

    if env::var("PRESSJET_AUTH").is_ok_and(|value| value == "postgres") {
        if key.is_some() || file.is_some() {
            return Err("PRESSJET_AUTH=postgres keeps its keys in the database: remove \
                        PRESSJET_API_KEY and PRESSJET_API_KEYS_FILE"
                .into());
        }

        return tenancy();
    }

    match (key, file, disabled) {
        (Some(_), Some(_), _) => {
            Err("Set either PRESSJET_API_KEY or PRESSJET_API_KEYS_FILE, not both".into())
        }
        (Some(key), None, false) if key.starts_with(crate::keys::PUBLISHABLE_PREFIX) => {
            Err("PRESSJET_API_KEY must be a server secret; configure browser keys in the key file"
                .into())
        }
        (Some(key), None, false) if key.trim() != key => {
            Err("PRESSJET_API_KEY has spaces or a line break around it; remove them".into())
        }
        (Some(key), None, false) if key.len() >= MINIMUM_SECRET_LENGTH => {
            Ok(Authentication::Single { key, rate_limit: rate_limit()? })
        }
        (Some(_), None, false) => Err(format!(
            "PRESSJET_API_KEY must contain at least {MINIMUM_SECRET_LENGTH} characters; \
             `pressjet keys new` makes one"
        )),
        (None, Some(path), false) => Ok(Authentication::File(PathBuf::from(path))),
        (None, None, true) => Ok(Authentication::Disabled { rate_limit: rate_limit()? }),
        (_, _, true) => Err("PRESSJET_AUTH=disabled cannot be combined with API keys".into()),
        (None, None, false) => Err("Pressjet needs API keys: set PRESSJET_API_KEY or \
             PRESSJET_API_KEYS_FILE (or PRESSJET_AUTH=disabled for a private network only)"
            .into()),
    }
}

/// `PRESSJET_AUTH=postgres`: the tenancy database and the admin token file, both checked at start.
fn tenancy() -> Result<Authentication, String> {
    let url = env::var("PRESSJET_TENANCY_DATABASE_URL").ok().filter(|url| !url.is_empty());
    let Some(url) = url else {
        return Err("PRESSJET_AUTH=postgres needs PRESSJET_TENANCY_DATABASE_URL".into());
    };

    crate::tenancy::database_config(&url)?;

    // A worker only claims jobs and counts their usage; it has no admin API to protect.
    let admin_token = match Role::read()? {
        Role::Worker => None,
        _ => Some(Arc::new(admin_token()?)),
    };

    Ok(Authentication::Tenancy { admin_token })
}

/// The admin token, read from the file named by `PRESSJET_ADMIN_TOKEN_FILE` so it is never in the
/// environment; no message names it.
fn admin_token() -> Result<Zeroizing<String>, String> {
    if env::var_os("PRESSJET_ADMIN_TOKEN").is_some_and(|value| !value.is_empty()) {
        return Err(
            "Put the admin token in a file and set PRESSJET_ADMIN_TOKEN_FILE to its path, \
                    not PRESSJET_ADMIN_TOKEN"
                .into(),
        );
    }

    let path = env::var("PRESSJET_ADMIN_TOKEN_FILE")
        .ok()
        .filter(|path| !path.is_empty())
        .ok_or("PRESSJET_AUTH=postgres needs PRESSJET_ADMIN_TOKEN_FILE")?;
    // At most one byte more than a valid token and its line ending, so a wrong path such as a
    // device or a large file is not read whole.
    let mut bytes = Zeroizing::new(Vec::new());

    std::fs::File::open(&path)
        .and_then(|file| {
            std::io::Read::read_to_end(&mut std::io::Read::take(file, 1027), &mut bytes)
        })
        .map_err(|error| format!("{} ({})", invalid("PRESSJET_ADMIN_TOKEN_FILE"), error.kind()))?;

    std::str::from_utf8(&bytes)
        .ok()
        .map(|text| text.trim_end_matches(['\n', '\r']))
        .filter(|text| {
            (MINIMUM_SECRET_LENGTH..=1024).contains(&text.len())
                && text.bytes().all(|c| c.is_ascii_graphic())
        })
        .map(|text| Zeroizing::new(text.to_owned()))
        .ok_or_else(|| {
            format!(
                "{} (expected one line of {MINIMUM_SECRET_LENGTH} to 1024 visible ASCII \
                 characters)",
                invalid("PRESSJET_ADMIN_TOKEN_FILE")
            )
        })
}

/// The certificate is read once at start, so a wrong file or passphrase fails the boot. The
/// copies made while reading it are wiped once the identity is built.
pub(crate) fn signer() -> Result<Option<Arc<Signer>>, String> {
    let raw = Zeroizing::new(env::var("PRESSJET_SIGNING_P12_BASE64").unwrap_or_default());
    // Sized up front, so no partial copy is left behind by a reallocation.
    let mut encoded = Zeroizing::new(String::with_capacity(raw.len()));

    encoded.extend(raw.chars().filter(|character| !character.is_whitespace()));

    if encoded.is_empty() {
        return Ok(None);
    }

    let archive = Zeroizing::new(
        base64::engine::general_purpose::STANDARD_NO_PAD
            .decode(encoded.trim_end_matches('='))
            .map_err(|_| invalid("PRESSJET_SIGNING_P12_BASE64"))?,
    );

    let passphrase =
        Zeroizing::new(env::var("PRESSJET_SIGNING_P12_PASSPHRASE").unwrap_or_default());
    let identity = Identity::from_pkcs12(&archive, &passphrase)
        .map_err(|_| invalid("PRESSJET_SIGNING_P12_BASE64 or PRESSJET_SIGNING_P12_PASSPHRASE"))?;

    Ok(Some(Arc::new(Signer {
        identity,
        location: env::var("PRESSJET_SIGNING_LOCATION").unwrap_or_default(),
        contact: env::var("PRESSJET_SIGNING_CONTACT").unwrap_or_default(),
    })))
}

impl Config {
    /// Whether every caller may sign: authentication is off and a certificate is configured.
    pub fn unauthenticated_signing(&self) -> bool {
        matches!(self.authentication, Authentication::Disabled { .. }) && self.signer.is_some()
    }

    /// The jobs one key may have on workers at once, while another key's job is waiting for one,
    /// when `keys` keys are configured. With one key, or none, that key may use every worker; with
    /// more, each may use all but one, so another key's job finds a worker within one job's time.
    /// A key may go beyond it onto an idle worker when no other key is waiting. A value set by the
    /// operator always applies.
    pub fn running_share(&self, keys: usize) -> usize {
        self.maximum_running_per_key.unwrap_or(if keys > 1 {
            self.workers.saturating_sub(1).max(1)
        } else {
            self.workers
        })
    }

    /// The requests one key may have admitted at once while `keys` keys are configured, from
    /// arrival until its client has the answer. With more than one key, that is its running
    /// share plus a quarter of the queue, and at least one more; with one key, or none, half of
    /// the workers and queue. A value set by the operator always applies.
    pub fn admission_share(&self, keys: usize) -> usize {
        self.maximum_per_key.unwrap_or(if keys > 1 {
            self.running_share(keys) + (self.maximum_queue / 4).max(1)
        } else {
            ((self.workers + self.maximum_queue) / 2).max(1)
        })
    }

    /// The bytes of answers one key may hold while `keys` keys are configured. With one key, or
    /// none, there is no other tenant to share with, so that key may use the whole budget; with
    /// more, each gets a quarter of it, or one largest answer if that is more. A share set by the
    /// operator always applies.
    pub fn response_byte_share(&self, keys: usize) -> usize {
        let budget = self.maximum_inflight_response_bytes;

        self.maximum_inflight_response_bytes_per_key.unwrap_or(if keys > 1 {
            (budget / 4).max(self.limits.maximum_response_bytes)
        } else {
            budget
        })
    }
}

/// The envelope key ring from `PRESSJET_SIGNING_KEYS` or the file `PRESSJET_SIGNING_KEYS_FILE`,
/// read and checked once at start so a wrong ring fails the boot.
pub(crate) fn signing_keys() -> Result<Option<Arc<Vec<u8>>>, String> {
    // Unset or empty means no ring; text that is blank or not Unicode is a mistake.
    let read = |name: &str| match env::var_os(name) {
        None => Ok(None),
        Some(value) if value.is_empty() => Ok(None),
        Some(value) => match value.into_string() {
            Ok(text) if !text.trim().is_empty() => Ok(Some(text)),
            _ => Err(format!("{} (expected non-blank Unicode text)", invalid(name))),
        },
    };
    let inline = read("PRESSJET_SIGNING_KEYS")?;
    let file = read("PRESSJET_SIGNING_KEYS_FILE")?;

    let (name, bytes) = match (inline, file) {
        (Some(_), Some(_)) => {
            return Err(
                "Set either PRESSJET_SIGNING_KEYS or PRESSJET_SIGNING_KEYS_FILE, not both".into()
            );
        }
        (None, None) => return Ok(None),
        (Some(text), None) => ("PRESSJET_SIGNING_KEYS", text.into_bytes()),
        (None, Some(path)) => (
            "PRESSJET_SIGNING_KEYS_FILE",
            std::fs::read(&path)
                .map_err(|error| format!("{} ({error})", invalid("PRESSJET_SIGNING_KEYS_FILE")))?,
        ),
    };

    if bytes.len() > crate::protocol::MAX_KEY_RING_BYTES {
        return Err(format!(
            "{} (larger than {} bytes)",
            invalid(name),
            crate::protocol::MAX_KEY_RING_BYTES
        ));
    }

    pressjet_engine::envelope::KeyRing::defect(&bytes)
        .map_err(|reason| format!("{} ({reason})", invalid(name)))?;

    Ok(Some(Arc::new(bytes)))
}

/// The HTTP server's configuration. Without keys, a signing certificate is refused unless the
/// operator allows signing for every caller.
pub fn read() -> Result<Config, String> {
    let mut config = read_modes(true, true)?;
    config.signing_keys = signing_keys()?;
    config.artifacts = artifacts()?;
    let allowed = flag("PRESSJET_ALLOW_UNAUTHENTICATED_SIGNING", false)?;

    if config.unauthenticated_signing() && !allowed {
        return Err("PRESSJET_AUTH=disabled with a signing certificate would let anyone who \
                    reaches the server sign with it; configure API keys, remove \
                    PRESSJET_SIGNING_P12_BASE64, or set PRESSJET_ALLOW_UNAUTHENTICATED_SIGNING=1 \
                    on a private network"
            .into());
    }

    Ok(config)
}

pub fn read_signing(serve: bool, worker: bool) -> Result<Config, String> {
    read_modes(serve, worker)
}

fn read_modes(authenticated: bool, signs: bool) -> Result<Config, String> {
    let processors = std::thread::available_parallelism().map_or(1, usize::from);
    let role = Role::read()?;
    let metrics_token = env::var("PRESSJET_METRICS_TOKEN").ok().filter(|token| !token.is_empty());

    if metrics_token.as_ref().is_some_and(|token| token.len() < MINIMUM_SECRET_LENGTH) {
        return Err(format!(
            "PRESSJET_METRICS_TOKEN must contain at least {MINIMUM_SECRET_LENGTH} characters"
        ));
    }

    let workers = integer("PRESSJET_WORKERS", processors, 1, 64)?;
    let short_wait = integer("PRESSJET_SHORT_JOB_WAIT_MS", 0, 0, 60_000)?;
    if short_wait > 0 && workers < 2 {
        return Err("PRESSJET_SHORT_JOB_WAIT_MS needs at least two PRESSJET_WORKERS".into());
    }
    let maximum_queue = integer("PRESSJET_MAX_QUEUE", 32, 1, 4096)?;
    let maximum_response_bytes = integer("PRESSJET_MAX_RESPONSE_BYTES", 64 * MIB, 1024, 512 * MIB)?;
    // The floors let the largest answer fit, in the whole budget and in one key's share.
    let inflight_ceiling = u32::MAX as usize;
    let inflight = integer(
        "PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES",
        (4 * maximum_response_bytes).min(inflight_ceiling),
        maximum_response_bytes,
        inflight_ceiling,
    )?;

    Ok(Config {
        host: env::var("PRESSJET_HOST").unwrap_or_else(|_| "0.0.0.0".into()),
        port: port()?,
        authentication: if authenticated {
            authentication()?
        } else {
            Authentication::Disabled { rate_limit: None }
        },
        workers,
        short_wait: Duration::from_millis(short_wait as u64),
        maximum_queue,
        maximum_per_key: optional("PRESSJET_MAX_CONCURRENT_PER_KEY", 1, 8192)?,
        maximum_running_per_key: optional("PRESSJET_MAX_RUNNING_PER_KEY", 1, 64)?,
        maximum_connections: integer("PRESSJET_MAX_CONNECTIONS", 1024, 1, 65_536)?,
        maximum_connections_per_address: integer(
            "PRESSJET_MAX_CONNECTIONS_PER_ADDRESS",
            64,
            0,
            65_536,
        )?,
        first_byte_timeout: Duration::from_secs(
            integer("PRESSJET_FIRST_BYTE_SECONDS", 2, 1, 120)? as u64
        ),
        proxy_addresses: networks("PRESSJET_PROXY_ADDRESSES")?,
        header_timeout: Duration::from_millis(integer(
            "PRESSJET_HEADER_TIMEOUT_MS",
            10_000,
            100,
            120_000,
        )? as u64),
        write_timeout: Duration::from_millis(integer(
            "PRESSJET_WRITE_TIMEOUT_MS",
            30_000,
            100,
            300_000,
        )? as u64),
        response_write: Duration::from_secs(integer(
            "PRESSJET_RESPONSE_WRITE_SECONDS",
            120,
            1,
            86_400,
        )? as u64),
        minimum_write_rate: integer("PRESSJET_MIN_WRITE_BYTES_PER_SECOND", 16_384, 0, 1 << 30)?
            as u64,
        maximum_inflight_response_bytes: inflight,
        maximum_inflight_response_bytes_per_key: env::var_os(
            "PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES_PER_KEY",
        )
        .map(|_| {
            integer(
                "PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES_PER_KEY",
                0,
                maximum_response_bytes,
                inflight,
            )
        })
        .transpose()?,
        body_timeout: Duration::from_millis(integer(
            "PRESSJET_BODY_TIMEOUT_MS",
            10_000,
            100,
            300_000,
        )? as u64),
        timeout: Duration::from_millis(integer("PRESSJET_TIMEOUT_MS", 30_000, 100, 300_000)? as u64),
        maximum_request_bytes: integer("PRESSJET_MAX_REQUEST_BYTES", 20 * MIB, 1024, 256 * MIB)?,
        limits: Limits {
            maximum_pages: integer("PRESSJET_MAX_PAGES", 200, 1, 2_000)?,
            maximum_pixels: maximum_pixels()?,
            maximum_nodes: integer("PRESSJET_MAX_NODES", 20_000, 1, 500_000)?,
            maximum_response_bytes,
        },
        worker_heap_mb: integer("PRESSJET_WORKER_HEAP_MB", 512, 64, 16_384)?,
        worker_recycle_rss_mib: integer("PRESSJET_WORKER_RECYCLE_RSS_MIB", 96, 0, 16_384)?,
        cache_bytes: integer("PRESSJET_CACHE_BYTES", 64 * MIB, 0, 4096 * MIB)?,
        cache_ttl: Duration::from_millis(
            integer("PRESSJET_CACHE_TTL_MS", 60_000, 0, 3_600_000)? as u64
        ),
        log_failures: flag("PRESSJET_LOG_FAILURES", false)?,
        access_log: flag("PRESSJET_ACCESS_LOG", true)?,
        server_timing: flag("PRESSJET_SERVER_TIMING", false)?,
        metrics_token,
        role,
        signer: if signs { signer()? } else { None },
        signing_keys: None,
        html_socket: env::var_os("PRESSJET_HTML_SOCKET").map(PathBuf::from),
        spool_dir: match integer("PRESSJET_SPOOL_BYTES", MIB, 0, 4096 * MIB)? {
            0 => None,
            _ => Some(
                env::var_os("PRESSJET_SPOOL_DIR")
                    .filter(|path| !path.is_empty())
                    .map_or_else(env::temp_dir, PathBuf::from),
            ),
        },
        spool_bytes: integer("PRESSJET_SPOOL_BYTES", MIB, 0, 4096 * MIB)?,
        signatures: signature_services()?,
        artifacts: artifact::Settings::default(),
    })
}

/// The durable jobs' artifact store: `PRESSJET_ARTIFACT_STORE` (`postgres`, `file` with
/// `PRESSJET_ARTIFACT_DIR`, or `s3` with the `PRESSJET_S3_` variables),
/// `PRESSJET_ARTIFACT_RETENTION_DAYS` and `PRESSJET_ARTIFACT_REDIRECT`.
fn artifacts() -> Result<artifact::Settings, String> {
    let directory = env::var_os("PRESSJET_ARTIFACT_DIR").filter(|path| !path.is_empty());
    let store = env::var("PRESSJET_ARTIFACT_STORE");
    if directory.is_some() && store.as_deref() != Ok("file") {
        return Err("PRESSJET_ARTIFACT_DIR needs PRESSJET_ARTIFACT_STORE=file".into());
    }
    if store.as_deref() != Ok("s3")
        && let Some(name) = S3_VARIABLES
            .iter()
            .find(|name| env::var_os(name).is_some_and(|value| !value.is_empty()))
    {
        return Err(format!("{name} needs PRESSJET_ARTIFACT_STORE=s3"));
    }
    let backend = match store.as_deref() {
        Err(_) | Ok("postgres") => artifact::Backend::Postgres,
        Ok("file") => artifact::Backend::File(PathBuf::from(
            directory.ok_or("PRESSJET_ARTIFACT_STORE=file needs PRESSJET_ARTIFACT_DIR")?,
        )),
        Ok("s3") => artifact::Backend::S3(s3()?),
        Ok(_) => {
            return Err(format!(
                "{} (expected postgres, file or s3)",
                invalid("PRESSJET_ARTIFACT_STORE")
            ));
        }
    };
    let retention_days = integer(
        "PRESSJET_ARTIFACT_RETENTION_DAYS",
        artifact::DEFAULT_RETENTION_DAYS as usize,
        0,
        36_500,
    )? as u32;
    let redirect = flag("PRESSJET_ARTIFACT_REDIRECT", false)?;
    if redirect && !matches!(backend, artifact::Backend::S3(_)) {
        return Err("PRESSJET_ARTIFACT_REDIRECT needs PRESSJET_ARTIFACT_STORE=s3".into());
    }

    Ok(artifact::Settings { backend, retention_days, redirect })
}

/// Every variable of the `s3` store, so one set for another store stops the start.
const S3_VARIABLES: [&str; 7] = [
    "PRESSJET_S3_ENDPOINT",
    "PRESSJET_S3_BUCKET",
    "PRESSJET_S3_REGION",
    "PRESSJET_S3_ACCESS_KEY_ID",
    "PRESSJET_S3_SECRET_ACCESS_KEY",
    "PRESSJET_S3_SECRET_ACCESS_KEY_FILE",
    "PRESSJET_S3_PATH_STYLE",
];

/// The bucket of the `s3` store. The secret key is read from the file named by
/// `PRESSJET_S3_SECRET_ACCESS_KEY_FILE`, so it is never in the environment; no message names it.
fn s3() -> Result<artifact::S3Settings, String> {
    let required = |name: &str| {
        env::var(name)
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("PRESSJET_ARTIFACT_STORE=s3 needs {name}"))
    };

    let endpoint = required("PRESSJET_S3_ENDPOINT")?;
    let endpoint = url::Url::parse(&endpoint)
        .ok()
        .filter(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.path() == "/"
                && url.query().is_none()
                && url.fragment().is_none()
        })
        .ok_or_else(|| {
            format!(
                "{} (expected an http or https URL with no path, such as \
                 https://s3.eu-west-1.amazonaws.com)",
                invalid("PRESSJET_S3_ENDPOINT")
            )
        })?;

    // The bucket names S3 allows: 3 to 63 lowercase letters, digits, '.' and '-', starting and
    // ending with a letter or digit.
    let bucket = required("PRESSJET_S3_BUCKET")?;
    let edges = [bucket.as_bytes()[0], bucket.as_bytes()[bucket.len() - 1]];
    if !(3..=63).contains(&bucket.len())
        || !bucket
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b".-".contains(&c))
        || !edges.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    {
        return Err(format!(
            "{} (expected 3 to 63 lowercase letters, digits, '.' or '-')",
            invalid("PRESSJET_S3_BUCKET")
        ));
    }

    let region = env::var("PRESSJET_S3_REGION")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "us-east-1".to_owned());
    if region.len() > 32
        || !region.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return Err(format!(
            "{} (expected lowercase letters, digits and '-', such as eu-west-1)",
            invalid("PRESSJET_S3_REGION")
        ));
    }

    let access_key_id = required("PRESSJET_S3_ACCESS_KEY_ID")?;
    if access_key_id.len() > 128 || !access_key_id.bytes().all(|c| c.is_ascii_graphic()) {
        return Err(format!(
            "{} (expected up to 128 visible ASCII characters)",
            invalid("PRESSJET_S3_ACCESS_KEY_ID")
        ));
    }

    if env::var_os("PRESSJET_S3_SECRET_ACCESS_KEY").is_some_and(|value| !value.is_empty()) {
        return Err("Put the S3 secret access key in a file and set \
                    PRESSJET_S3_SECRET_ACCESS_KEY_FILE to its path, not \
                    PRESSJET_S3_SECRET_ACCESS_KEY"
            .into());
    }
    let path = required("PRESSJET_S3_SECRET_ACCESS_KEY_FILE")?;
    // At most one byte more than a valid secret and its line ending, so a wrong path such as a
    // device or a large file is not read whole.
    let mut bytes = Zeroizing::new(Vec::new());
    std::fs::File::open(&path)
        .and_then(|file| {
            std::io::Read::read_to_end(&mut std::io::Read::take(file, 1027), &mut bytes)
        })
        .map_err(|error| {
            format!("{} ({})", invalid("PRESSJET_S3_SECRET_ACCESS_KEY_FILE"), error.kind())
        })?;
    let secret = std::str::from_utf8(&bytes)
        .ok()
        .map(|text| text.trim_end_matches(['\n', '\r']))
        .filter(|text| {
            !text.is_empty() && text.len() <= 1024 && text.bytes().all(|c| c.is_ascii_graphic())
        })
        .ok_or_else(|| {
            format!(
                "{} (expected one line of up to 1024 visible ASCII characters)",
                invalid("PRESSJET_S3_SECRET_ACCESS_KEY_FILE")
            )
        })?;

    Ok(artifact::S3Settings {
        endpoint,
        bucket,
        region,
        path_style: flag("PRESSJET_S3_PATH_STYLE", true)?,
        credentials: artifact::Credentials {
            access_key_id,
            secret_access_key: Zeroizing::new(secret.to_owned()),
        },
    })
}
