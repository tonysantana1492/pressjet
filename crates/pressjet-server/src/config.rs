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

use crate::keys::RateLimit;

/// How callers prove who they are.
pub enum Authentication {
    /// One secret key from `PRESSJET_API_KEY`, allowed every operation.
    Single { key: String, rate_limit: Option<RateLimit> },
    /// A key file from `PRESSJET_API_KEYS_FILE`, re-read when it changes.
    File(PathBuf),
    /// No keys at all: only for a server that nothing untrusted can reach.
    Disabled { rate_limit: Option<RateLimit> },
}

pub struct Config {
    pub host: String,
    pub port: u16,
    pub authentication: Authentication,
    pub workers: usize,
    pub short_wait: Duration,
    pub maximum_queue: usize,
    /// Requests one key may have admitted at once, unless its key-file entry says otherwise.
    pub maximum_per_key: usize,
    /// Open connections at once.
    pub maximum_connections: usize,
    /// How long request headers may take to arrive.
    pub header_timeout: Duration,
    pub write_timeout: Duration,
    /// How long a request body may take to arrive once admitted.
    pub body_timeout: Duration,
    pub timeout: Duration,
    pub maximum_request_bytes: usize,
    pub limits: Limits,
    pub worker_heap_mb: usize,
    pub cache_bytes: usize,
    pub cache_ttl: Duration,
    /// When true, each refusal's reason is written to standard error too.
    pub log_failures: bool,
    /// When true, one JSON line per request goes to standard output.
    pub access_log: bool,
    /// The bearer token that opens `/metrics`; without one the endpoint does not exist.
    pub metrics_token: Option<String>,
    /// `None` when no certificate is configured: the sign operation then answers 501.
    pub signer: Option<Arc<Signer>>,
    /// The envelope key ring as raw JSON, checked at start; `None` makes `/v1/signing/*` answer
    /// 501. It travels to the worker with each signing job only.
    pub signing_keys: Option<Arc<Vec<u8>>>,
    pub html_socket: Option<PathBuf>,
}

const MIB: usize = 1024 * 1024;
pub const DEFAULT_PORT: u16 = 8080;
pub const MINIMUM_SECRET_LENGTH: usize = 32;

fn invalid(name: &str) -> String {
    format!("Invalid Pressjet configuration: {name}")
}

fn integer(name: &str, fallback: usize, minimum: usize, maximum: usize) -> Result<usize, String> {
    let value = match env::var(name) {
        Ok(text) => text.trim().parse::<usize>().ok(),
        Err(_) => Some(fallback),
    };

    match value {
        Some(value) if value >= minimum && value <= maximum => Ok(value),
        _ => Err(format!("{} (expected {minimum} to {maximum})", invalid(name))),
    }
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

/// The certificate is read once at start, so a wrong file or passphrase fails the boot.
pub(crate) fn signer() -> Result<Option<Arc<Signer>>, String> {
    let encoded: String = env::var("PRESSJET_SIGNING_P12_BASE64")
        .unwrap_or_default()
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();

    if encoded.is_empty() {
        return Ok(None);
    }

    let archive = base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(encoded.trim_end_matches('='))
        .map_err(|_| invalid("PRESSJET_SIGNING_P12_BASE64"))?;

    let passphrase = env::var("PRESSJET_SIGNING_P12_PASSPHRASE").unwrap_or_default();
    let identity = Identity::from_pkcs12(&archive, &passphrase)
        .map_err(|_| invalid("PRESSJET_SIGNING_P12_BASE64 or PRESSJET_SIGNING_P12_PASSPHRASE"))?;

    Ok(Some(Arc::new(Signer {
        identity,
        location: env::var("PRESSJET_SIGNING_LOCATION").unwrap_or_default(),
        contact: env::var("PRESSJET_SIGNING_CONTACT").unwrap_or_default(),
    })))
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

    pressjet_engine::envelope::KeyRing::from_json(&bytes)
        .map_err(|error| format!("{} ({error})", invalid(name)))?;

    Ok(Some(Arc::new(bytes)))
}

pub fn read() -> Result<Config, String> {
    let mut config = read_modes(true, true)?;
    config.signing_keys = signing_keys()?;
    Ok(config)
}

pub fn read_signing(serve: bool, worker: bool) -> Result<Config, String> {
    read_modes(serve, worker)
}

fn read_modes(authenticated: bool, signs: bool) -> Result<Config, String> {
    let processors = std::thread::available_parallelism().map_or(1, usize::from);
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
        maximum_per_key: integer(
            "PRESSJET_MAX_CONCURRENT_PER_KEY",
            ((workers + maximum_queue) / 2).max(1),
            1,
            8192,
        )?,
        maximum_connections: integer("PRESSJET_MAX_CONNECTIONS", 1024, 1, 65_536)?,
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
            maximum_response_bytes: integer(
                "PRESSJET_MAX_RESPONSE_BYTES",
                64 * MIB,
                1024,
                512 * MIB,
            )?,
        },
        worker_heap_mb: integer("PRESSJET_WORKER_HEAP_MB", 512, 64, 16_384)?,
        cache_bytes: integer("PRESSJET_CACHE_BYTES", 64 * MIB, 0, 4096 * MIB)?,
        cache_ttl: Duration::from_millis(
            integer("PRESSJET_CACHE_TTL_MS", 60_000, 0, 3_600_000)? as u64
        ),
        log_failures: flag("PRESSJET_LOG_FAILURES", false)?,
        access_log: flag("PRESSJET_ACCESS_LOG", true)?,
        metrics_token,
        signer: if signs { signer()? } else { None },
        signing_keys: None,
        html_socket: env::var_os("PRESSJET_HTML_SOCKET").map(PathBuf::from),
    })
}
