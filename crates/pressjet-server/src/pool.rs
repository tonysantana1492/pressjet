//! The job pool: bounded admission, one job per worker process, hard deadlines, and a result
//! cache with in-flight deduplication.
//!
//! Each job runs in a separate process started from this same binary in `worker` mode. A job that
//! passes its deadline has its process killed and replaced, so a document that loops or exhausts
//! memory cannot take the HTTP process down. Workers start without the service's environment:
//! only the jobs that certify a PDF (`/v1/sign`, the pilot's seal and the envelope's seal and void
//! copy) receive the signing identity, and their worker is replaced after the job. Every envelope
//! job receives the key ring; a worker that received the key ring and nothing more serves only
//! later envelope jobs that also receive the key ring and nothing more. On Linux, a worker whose
//! resident memory grew past `PRESSJET_WORKER_RECYCLE_RSS_MIB` is replaced after its job too, so
//! the memory its allocator keeps after a large document goes back to the system.
//!
//! Cached results are kept per API key: one caller can never learn, from a fast answer, that
//! another caller rendered the same document. Envelope signing results are never cached nor
//! shared: they carry invitation tokens and the clock of their own request.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::io::{self, IoSlice};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{AcquireError, Semaphore, SemaphorePermit, watch};
use tokio::time::timeout_at;

use pressjet_engine::{Operation, Signer};

use crate::config::Config;
use crate::protocol::{
    STATUS_DOCUMENT, STATUS_DONE, STATUS_LAYOUT_ERROR, STATUS_LIMIT, STATUS_REQUEST,
    encode_job_header, encode_job_trailer, encode_merge_header, encode_page_count_header,
};

/// Why a job did not produce output: the HTTP status, a stable code and, when the engine refused
/// the request, its reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub status: u16,
    pub code: &'static str,
    pub detail: Option<Arc<str>>,
    /// The month's limit, what was used and when it resets, for a `quota_exceeded` refusal.
    pub quota: Option<Arc<crate::tenancy::quota::Refusal>>,
}

impl Failure {
    pub const fn new(status: u16, code: &'static str) -> Failure {
        Failure { status, code, detail: None, quota: None }
    }
}

/// Whether the answer to `operation` may be kept in the result cache. A signed PDF records the
/// moment it was signed, so a later request always gets a new signature.
fn cacheable(operation: Operation) -> bool {
    !matches!(
        operation,
        Operation::Sign | Operation::SealSigning | Operation::Signing | Operation::Encrypt
    )
}

/// The layout engine an HTML request names in its `engine` field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineKind {
    /// The native compiler, which every worker runs.
    Native,
    /// The reference layout service.
    Reference,
}

#[cfg(test)]
thread_local! {
    static PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A value read and dropped. It goes through `deserialize_any` like a parsed tree does, so it
/// meets the parser's recursion limit at the same depth and fails on the same input; skipping
/// with `IgnoredAny` has no limit.
struct Skip;

/// The value of the `engine` key, as the string it holds or nothing.
struct EngineValue<'a>(Option<Cow<'a, str>>);

/// Accepts any JSON value; `string` says what a string leaves behind.
macro_rules! any_value {
    ($visitor:ident, $value:ty, $nothing:expr, $string:ident) => {
        struct $visitor;

        impl<'de> serde::de::Visitor<'de> for $visitor {
            type Value = $value;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("any JSON value")
            }

            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok($nothing)
            }

            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok($nothing)
            }

            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok($nothing)
            }

            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok($nothing)
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok($nothing)
            }

            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok($nothing)
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                while seq.next_element::<Skip>()?.is_some() {}
                Ok($nothing)
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                while map.next_entry::<serde::de::IgnoredAny, Skip>()?.is_some() {}
                Ok($nothing)
            }

            $string!();
        }
    };
}

macro_rules! skip_strings {
    () => {
        fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
            Ok(Skip)
        }
    };
}

macro_rules! keep_strings {
    () => {
        fn visit_borrowed_str<E>(self, value: &'de str) -> Result<Self::Value, E> {
            Ok(EngineValue(Some(Cow::Borrowed(value))))
        }

        fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
            Ok(EngineValue(Some(Cow::Owned(value.to_owned()))))
        }
    };
}

any_value!(SkipVisit, Skip, Skip, skip_strings);
any_value!(EngineVisit, EngineValue<'de>, EngineValue(None), keep_strings);

impl<'de> serde::Deserialize<'de> for Skip {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(SkipVisit)
    }
}

impl<'de> serde::Deserialize<'de> for EngineValue<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(EngineVisit)
    }
}

/// An object key, reduced to whether it is `engine`.
struct IsEngine(bool);

impl<'de> serde::Deserialize<'de> for IsEngine {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visit;

        impl serde::de::Visitor<'_> for Visit {
            type Value = IsEngine;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a string key")
            }

            fn visit_str<E>(self, key: &str) -> Result<IsEngine, E> {
                Ok(IsEngine(key == "engine"))
            }
        }

        deserializer.deserialize_str(Visit)
    }
}

/// The top-level object of a request, reduced to its last `engine` key: a later duplicate wins,
/// as in a parsed tree, and every other member is skipped without being built.
struct Probe<'a>(Option<EngineValue<'a>>);

impl<'de> serde::Deserialize<'de> for Probe<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visit;

        impl<'de> serde::de::Visitor<'de> for Visit {
            type Value = Probe<'de>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a JSON object")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut engine = None;
                while let Some(IsEngine(is_engine)) = map.next_key()? {
                    if is_engine {
                        engine = Some(map.next_value::<EngineValue>()?);
                    } else {
                        map.next_value::<Skip>()?;
                    }
                }
                Ok(Probe(engine))
            }
        }

        deserializer.deserialize_any(Visit)
    }
}

/// The engine a JSON request body names: `None` when the body is not a JSON object, has no
/// `engine` or holds a non-string there. The body is read once, without building a tree.
pub fn requested_engine(body: &[u8]) -> Option<EngineKind> {
    #[cfg(test)]
    PROBES.with(|probes| probes.set(probes.get() + 1));

    let probe = serde_json::from_slice::<Probe>(body).ok()?;
    let name = probe.0?.0?;
    Some(if name == "reference" { EngineKind::Reference } else { EngineKind::Native })
}

/// Only an estimate for the opt-in short lane. RawValue skips the attachments
/// without allocating another copy of every font or parsing the markup.
fn short_body(operation: Operation, body: &[u8]) -> bool {
    if body.len() <= 16 * 1024 {
        return true;
    }
    if operation != Operation::Html || body.len() > 1024 * 1024 {
        return false;
    }
    #[derive(serde::Deserialize)]
    struct Estimate<'a> {
        #[serde(borrow)]
        html: &'a serde_json::value::RawValue,
    }
    serde_json::from_slice::<Estimate<'_>>(body).is_ok_and(|job| {
        let html = job.html.get();
        html.starts_with('"')
            && html.len() <= 32 * 1024 + 2
            && html.bytes().filter(|c| *c == b'<').take(513).count() <= 512
    })
}

const SHUTTING_DOWN: Failure = Failure::new(503, "shutting_down");
const BUSY: Failure = Failure::new(503, "server_busy");
const TIMEOUT: Failure = Failure::new(504, "render_timeout");
const WORKER_FAILED: Failure = Failure::new(502, "render_failed");
const LOST: Failure = Failure::new(500, "internal_error");

/// How an answer was produced: rendered for this request, shared with an identical request
/// that was rendering at the same time, or taken from the result cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Served {
    Rendered(JobTiming),
    Shared,
    Cache,
}

impl Served {
    pub fn name(self) -> &'static str {
        match self {
            Served::Rendered(_) => "rendered",
            Served::Shared => "shared",
            Served::Cache => "cache",
        }
    }
}

/// A finished job: the output bytes, or why there are none.
#[cfg(test)]
pub type Outcome = Result<Bytes, Failure>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Json,
    Multipart,
    Mcp,
    /// The body is a rendered PDF; the answer is its page count as a little-endian `u32`.
    PageCount,
    /// The body lists PDFs and their bookmark titles; the answer is the merged PDF. Never cached.
    BatchMerge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JobTiming {
    pub queue: Duration,
    pub render: Duration,
}

type TimedOutcome = Result<(Answer, JobTiming), Failure>;

/// Keep the page check with the PDF across cache hits and shared renders.
#[derive(Clone)]
pub struct Answer {
    pub bytes: Bytes,
    pub layout_error: bool,
}

/// The key a job runs for, and how many of that key's jobs may be on workers at once.
pub struct Tenant {
    key: Arc<str>,
    running: usize,
}

impl Tenant {
    pub fn new(key: &str, running: usize) -> Tenant {
        Tenant { key: key.into(), running: running.max(1) }
    }

    /// A job that counts toward its key's running jobs but never waits for them, for callers
    /// that already run one job at a time.
    pub fn counted(key: &str) -> Tenant {
        Tenant { key: key.into(), running: usize::MAX }
    }
}

/// Jobs on workers, and jobs waiting for one, per key. A key at its share waits here, outside the
/// queue for workers, so other keys' jobs reach a free worker first. The share applies only while
/// another key has a job waiting that is not itself held at that key's share: otherwise, a key may
/// take any idle worker.
#[derive(Default)]
struct Lanes {
    state: Mutex<LaneState>,
    /// Woken when a job ends or stops waiting, so held jobs look again.
    freed: tokio::sync::Notify,
}

#[derive(Default)]
struct LaneState {
    running: HashMap<Arc<str>, usize>,
    waiting: HashMap<Arc<str>, usize>,
    waiting_in_all: usize,
    /// Waiting jobs held in [`Lanes::enter`] because their key was at its running share.
    held: HashMap<Arc<str>, HeldJobs>,
}

/// A key's jobs held at its share, and that share.
struct HeldJobs {
    jobs: usize,
    share: usize,
}

impl LaneState {
    /// Waiting jobs of keys other than `key` that are held at their share and still at it: they
    /// cannot take a worker, so they do not keep `key` from an idle one. The held jobs of a key
    /// back below its share count as waiting until they wake and take their turn.
    fn others_held(&self, key: &Arc<str>) -> usize {
        self.held
            .iter()
            .filter(|(other, held)| {
                *other != key && self.running.get(*other).copied().unwrap_or(0) >= held.share
            })
            .map(|(_, held)| held.jobs)
            .sum()
    }
}

fn give_back(counts: &mut HashMap<Arc<str>, usize>, key: &Arc<str>) {
    if let Some(count) = counts.get_mut(key) {
        *count -= 1;

        if *count == 0 {
            counts.remove(key);
        }
    }
}

/// One of a key's running jobs, given back when the job ends.
struct Lane<'a> {
    lanes: &'a Lanes,
    key: Arc<str>,
}

/// A job waiting for a worker, counted until it has one or gives up.
struct Waiting<'a> {
    lanes: &'a Lanes,
    key: Arc<str>,
}

/// A waiting job held at its key's share, counted until it wakes or gives up.
struct Held<'a> {
    lanes: &'a Lanes,
    key: Arc<str>,
}

impl Lanes {
    /// Counts a job of `tenant`'s key as waiting for a worker.
    fn wait(&self, tenant: &Tenant) -> Waiting<'_> {
        let mut state = self.state.lock().expect("jobs per key");

        *state.waiting.entry(tenant.key.clone()).or_default() += 1;
        state.waiting_in_all += 1;

        Waiting { lanes: self, key: tenant.key.clone() }
    }

    /// Waits for the key's turn: below its running share, or, when no other key has a job
    /// waiting other than ones held at their own share, as soon as `idle_worker` hands over a
    /// free worker, which is then returned too.
    async fn enter<W>(
        &self,
        tenant: &Tenant,
        idle_worker: impl Fn() -> Option<W>,
    ) -> (Lane<'_>, Option<W>) {
        loop {
            let freed = self.freed.notified();
            let mut freed = std::pin::pin!(freed);

            // Registered before looking, so a job that ends between the look and the wait is seen.
            freed.as_mut().enable();

            let _held = {
                let mut state = self.state.lock().expect("jobs per key");
                let own_waiting = state.waiting.get(&tenant.key).copied().unwrap_or(0);
                let others_held = state.others_held(&tenant.key);
                let others = state.waiting_in_all - own_waiting;

                debug_assert!(others_held <= others, "every held job is counted as waiting");
                let others_waiting = others - others_held > 0;
                let count = state.running.entry(tenant.key.clone()).or_default();

                let worker = if *count < tenant.running {
                    Some(None)
                } else if others_waiting {
                    None
                } else {
                    idle_worker().map(Some)
                };

                if let Some(worker) = worker {
                    *count += 1;

                    return (Lane { lanes: self, key: tenant.key.clone() }, worker);
                }

                // The key is at its share. Counted as held under the same lock as the look, so of
                // two keys that each wait only for the other, the second to look sees the first
                // held and takes the idle worker.
                let held = state
                    .held
                    .entry(tenant.key.clone())
                    .or_insert(HeldJobs { jobs: 0, share: tenant.running });

                held.jobs += 1;
                held.share = tenant.running;

                Held { lanes: self, key: tenant.key.clone() }
            };

            freed.await;
        }
    }
}

impl Drop for Lane<'_> {
    fn drop(&mut self) {
        give_back(&mut self.lanes.state.lock().expect("jobs per key").running, &self.key);
        self.lanes.freed.notify_waiters();
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut state = self.lanes.state.lock().expect("jobs per key");

        if let Some(held) = state.held.get_mut(&self.key) {
            held.jobs -= 1;

            if held.jobs == 0 {
                state.held.remove(&self.key);
            }
        }
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let mut state = self.lanes.state.lock().expect("jobs per key");

        give_back(&mut state.waiting, &self.key);
        state.waiting_in_all -= 1;
        drop(state);
        self.lanes.freed.notify_waiters();
    }
}

/// What one exchange with a worker sends: [`Payload`] without what routes it.
struct Job {
    body: Bytes,
    images: BTreeMap<String, Bytes>,
    format: Format,
    certify: bool,
    spool: Option<Arc<crate::spool::Spooled>>,
    strip_storage: bool,
}

pub struct Payload {
    pub body: Bytes,
    pub images: BTreeMap<String, Bytes>,
    pub format: Format,
    /// Whether an envelope job certifies a PDF and so needs the signing certificate.
    pub certify: bool,
    /// The engine the HTML body names, read once by the handler (`None` for other operations).
    /// A JSON HTML caller must set it from the body it submits (after any rewrite), because the
    /// pool routes by this field and never reads the body.
    pub engine: Option<EngineKind>,
    /// A `/v1/generate` body written to a file as it arrived; `body` is then empty.
    pub spool: Option<Arc<crate::spool::Spooled>>,
    /// The spooled body's top-level `store` and `metadata` are the server's: the worker drops
    /// them before rendering, as `take_storage` drops them from a body held in memory.
    pub strip_storage: bool,
}

/// The signing certificate and key ring a job receives. Only the whole-document signing
/// operations get the certificate; envelope jobs get it only when they certify a PDF.
fn job_secrets(
    operation: Operation,
    certify: bool,
    config: &Config,
) -> (Option<&Signer>, Option<&[u8]>) {
    let signer = config.signer.as_deref();
    match operation {
        Operation::Sign | Operation::SealSigning => (signer, None),
        Operation::Signing => {
            (if certify { signer } else { None }, config.signing_keys.as_deref().map(Vec::as_slice))
        }
        _ => (None, None),
    }
}

type Key = [u8; 32];

/// How long a worker may take to render [`WARM_UP`] before it is dropped. The document is one
/// line of text, so this is fixed rather than the configured job timeout.
const WARM_UP_DEADLINE: Duration = Duration::from_secs(5);

/// The document each worker renders when the pool warms up: one line of text in the default face.
const WARM_UP: &[u8] = br#"{"version":1,"layout":{"type":"document","properties":{},"children":[{"type":"page","properties":{},"children":[{"type":"text","properties":{},"children":["Pressjet"]}]}]}}"#;

/// The scopes a job runs under: the worker's cache scope, sent for every caller, and the
/// verification scope, sent only for callers that may sign verification codes.
type Scopes = ([u8; 8], Option<[u8; 8]>);

/// The worker cache scope of a caller: the first 8 bytes of its scope digest (the key's credential
/// digest for requests, the digest of the key id for durable and signing jobs). Without
/// authentication every request is the anonymous key's, whose digest is fixed.
fn cache_scope(scope: &[u8; 32]) -> [u8; 8] {
    let mut prefix = [0; 8];

    prefix.copy_from_slice(&scope[..8]);
    prefix
}

struct CacheEntry {
    answer: Answer,
    expires_at: Instant,
    order: u64,
}

/// Results kept by recency, bounded by total bytes, each with a time to live.
#[derive(Default)]
struct Cache {
    entries: HashMap<Key, CacheEntry>,
    recency: BTreeMap<u64, Key>,
    size: usize,
    clock: u64,
    /// When expired entries were last swept; sweeping at most once a second keeps `store` from
    /// scanning every entry on every insert. `get` still treats an expired entry as a miss, and
    /// `store` still evicts down to the byte cap, so the sweep only returns memory sooner. For up
    /// to a second an expired entry can survive while eviction drops an older live one (a
    /// hit-rate trade-off; an expired entry is never served).
    swept: Option<Instant>,
}

const SWEEP_INTERVAL: Duration = Duration::from_secs(1);

impl Cache {
    fn remove(&mut self, key: &Key) {
        if let Some(entry) = self.entries.remove(key) {
            self.recency.remove(&entry.order);
            self.size -= entry.answer.bytes.len();
        }
    }

    /// A live entry becomes the most recent one; an expired entry is dropped.
    fn get(&mut self, key: &Key, now: Instant) -> Option<Answer> {
        let entry = self.entries.get_mut(key)?;

        if entry.expires_at <= now {
            self.remove(key);

            return None;
        }

        self.clock += 1;
        self.recency.remove(&entry.order);
        entry.order = self.clock;
        self.recency.insert(entry.order, *key);

        Some(entry.answer.clone())
    }

    fn store(&mut self, key: Key, answer: Answer, now: Instant, config: &Config) {
        let bytes = &answer.bytes;
        if bytes.len() > config.cache_bytes {
            return;
        }

        if self.swept.is_none_or(|last| now.saturating_duration_since(last) >= SWEEP_INTERVAL) {
            self.swept = Some(now);

            let expired: Vec<Key> = self
                .entries
                .iter()
                .filter(|(_, entry)| entry.expires_at <= now)
                .map(|(key, _)| *key)
                .collect();

            for key in &expired {
                self.remove(key);
            }
        }

        self.remove(&key);

        while self.size + bytes.len() > config.cache_bytes {
            let Some((_, oldest)) = self.recency.pop_first() else { break };

            if let Some(entry) = self.entries.remove(&oldest) {
                self.size -= entry.answer.bytes.len();
            }
        }

        self.clock += 1;
        self.size += bytes.len();
        self.recency.insert(self.clock, key);
        self.entries.insert(
            key,
            CacheEntry { answer, expires_at: now + config.cache_ttl, order: self.clock },
        );
    }
}

#[derive(Default)]
struct State {
    cache: Cache,
    pending: HashMap<Key, watch::Receiver<Option<TimedOutcome>>>,
    closed: bool,
}

struct Worker {
    // Dropping the child kills it: `kill_on_drop` is set when it starts.
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
    #[cfg(test)]
    executable: PathBuf,
}

/// Held for reading while a worker starts and for writing while a test writes a stand-in worker,
/// so no process forked to start a worker still holds a script open for writing when another
/// test starts that script ("text file busy").
#[cfg(test)]
static SCRIPTS: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// The live and the largest number of workers by executable, so a test can count its own pool's.
#[cfg(test)]
static LIVE_WORKERS: Mutex<BTreeMap<PathBuf, (usize, usize)>> = Mutex::new(BTreeMap::new());

#[cfg(test)]
impl Drop for Worker {
    fn drop(&mut self) {
        if let Some((live, _)) =
            LIVE_WORKERS.lock().expect("live workers").get_mut(&self.executable)
        {
            *live -= 1;
        }
    }
}

/// Validate the worker's frame header before reserving memory in the server process.
fn check_result_frame(status: u8, length: usize, maximum: usize) -> std::io::Result<()> {
    let limit = match status {
        STATUS_DONE | STATUS_LAYOUT_ERROR => maximum,
        STATUS_DOCUMENT | STATUS_REQUEST | STATUS_LIMIT => 16 * 1024,
        _ => return Err(std::io::ErrorKind::InvalidData.into()),
    };
    if length > limit {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

/// The resident memory of process `pid` in bytes, from `/proc/<pid>/statm`, or `None` when it
/// cannot be read.
#[cfg(target_os = "linux")]
fn resident_bytes(pid: u32) -> Option<u64> {
    let statm = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;

    Some(pages.saturating_mul(page_size()))
}

/// Other systems have no `/proc/<pid>/statm`: no worker is ever found to have grown.
#[cfg(not(target_os = "linux"))]
fn resident_bytes(_pid: u32) -> Option<u64> {
    None
}

/// The size of a memory page, from the auxiliary vector the kernel gave this process
/// (`AT_PAGESZ`). Workers run this same binary on the same system.
#[cfg(target_os = "linux")]
fn page_size() -> u64 {
    const AT_PAGESZ: usize = 6;
    const WORD: usize = size_of::<usize>();
    static PAGE_SIZE: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

    *PAGE_SIZE.get_or_init(|| {
        let word = |bytes: &[u8]| bytes.try_into().map_or(0, usize::from_ne_bytes);
        let auxv = std::fs::read("/proc/self/auxv").unwrap_or_default();
        let (entries, _) = auxv.as_chunks::<{ 2 * WORD }>();

        entries
            .iter()
            .find(|entry| word(&entry[..WORD]) == AT_PAGESZ)
            .map_or(4096, |entry| word(&entry[WORD..]) as u64)
    })
}

impl Worker {
    fn start(
        executable: &PathBuf,
        heap_mb: usize,
        programs: Option<&crate::spool::Spool>,
    ) -> std::io::Result<Worker> {
        let mut command = Command::new(executable);

        command.arg("worker").arg(heap_mb.to_string()).env_clear();
        // The child starts with an empty environment. Forward the resolved mode
        // explicitly so a restarted legacy worker cannot revert to the default.
        let mode = if crate::REUSE_ENABLED.get() == Some(&false) { "legacy" } else { "adaptive" };
        command.env(crate::RENDER_MODE, mode);
        if let Some(dir) = programs {
            command.env(crate::programs::DIRECTORY, dir.directory());
        }
        // Keep free chunks available for coalescing in the single-job worker.
        // The HTTP process keeps its own allocator settings.
        #[cfg(all(target_os = "linux", target_env = "gnu", target_feature = "crt-static"))]
        command.env("GLIBC_TUNABLES", "glibc.malloc.tcache_count=0");

        for variable in [crate::fonts::VARIABLE, crate::fonts::VERIFICATION_KEY] {
            if let Some(value) = std::env::var_os(variable) {
                command.env(variable, value);
            }
        }

        #[cfg(test)]
        let _starting = SCRIPTS.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;

        let input = child.stdin.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
        let output = child.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?;

        #[cfg(test)]
        {
            let mut counts = LIVE_WORKERS.lock().expect("live workers");
            let (live, most) = counts.entry(executable.clone()).or_default();

            *live += 1;
            *most = (*most).max(*live);
        }

        Ok(Worker {
            child,
            input,
            output,
            #[cfg(test)]
            executable: executable.clone(),
        })
    }

    /// Whether the process holds more than `limit` bytes of resident memory. Never when `limit`
    /// is zero or the memory cannot be read.
    fn grew(&self, limit: u64) -> bool {
        limit > 0 && self.child.id().and_then(resident_bytes).is_some_and(|bytes| bytes > limit)
    }

    /// Sends one job and reads its result: `Ok(Ok(bytes))` done, `Ok(Err((status, reason)))`
    /// refused.
    /// Sends one job and reads its result. The body and images are taken over and released once
    /// written, so the server does not hold a large request while the worker renders it.
    async fn exchange(
        &mut self,
        header: &[u8],
        body: Bytes,
        images: BTreeMap<String, Bytes>,
        trailer: &[u8],
        maximum: usize,
        spool: Option<&crate::spool::Spool>,
    ) -> std::io::Result<Result<Answer, (u8, Vec<u8>)>> {
        let image_count = (images.len() as u32).to_le_bytes();
        if images.is_empty() {
            write_parts(
                &mut self.input,
                &mut [
                    IoSlice::new(header),
                    IoSlice::new(&body),
                    IoSlice::new(&image_count),
                    IoSlice::new(trailer),
                ],
            )
            .await?;
        } else {
            write_parts(
                &mut self.input,
                &mut [IoSlice::new(header), IoSlice::new(&body), IoSlice::new(&image_count)],
            )
            .await?;
            for (name, bytes) in &images {
                let name_length = (name.len() as u32).to_le_bytes();
                let image_length = (bytes.len() as u32).to_le_bytes();
                write_parts(
                    &mut self.input,
                    &mut [
                        IoSlice::new(&name_length),
                        IoSlice::new(name.as_bytes()),
                        IoSlice::new(&image_length),
                        IoSlice::new(bytes),
                    ],
                )
                .await?;
            }
            self.input.write_all(trailer).await?;
        }
        self.input.flush().await?;
        drop(body);
        drop(images);

        read_answer(&mut self.output, maximum, spool).await
    }
}

/// Reads one result frame: `Ok(Ok(bytes))` done, `Ok(Err((status, reason)))` refused. The length
/// is checked against its limit before the payload's buffer is reserved, and the payload is read
/// into that buffer without filling it with zeros first; a stream that ends sooner is an error,
/// never a shorter PDF.
/// Reads a result frame as [`read_result`] does. A large PDF is read into a file of `spool` and
/// answered mapped, so this process holds file pages instead of a copy of it.
async fn read_answer(
    source: &mut (impl AsyncRead + Unpin),
    maximum: usize,
    spool: Option<&crate::spool::Spool>,
) -> io::Result<Result<Answer, (u8, Vec<u8>)>> {
    let mut frame = [0u8; 5];
    source.read_exact(&mut frame).await?;
    let [status, length @ ..] = frame;
    let length = u32::from_le_bytes(length) as usize;
    check_result_frame(status, length, maximum)?;

    let done = matches!(status, STATUS_DONE | STATUS_LAYOUT_ERROR);
    let answer = |bytes| Answer { bytes, layout_error: status == STATUS_LAYOUT_ERROR };
    if done && let Some(spool) = spool.filter(|spool| length >= spool.threshold) {
        return Ok(Ok(answer(spool.read_mapped(source, length).await?)));
    }

    let mut payload = Vec::with_capacity(length);
    source.take(length as u64).read_to_end(&mut payload).await?;
    if payload.len() != length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }

    Ok(if done { Ok(answer(Bytes::from(payload))) } else { Err((status, payload)) })
}

#[cfg(test)]
async fn read_result(
    source: &mut (impl AsyncRead + Unpin),
    maximum: usize,
) -> io::Result<Result<Vec<u8>, (u8, Vec<u8>)>> {
    let mut frame = [0u8; 5];
    source.read_exact(&mut frame).await?;
    let [status, length @ ..] = frame;
    let length = u32::from_le_bytes(length) as usize;
    check_result_frame(status, length, maximum)?;
    let mut payload = Vec::with_capacity(length);

    source.take(length as u64).read_to_end(&mut payload).await?;

    if payload.len() != length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }

    Ok(if status == STATUS_DONE { Ok(payload) } else { Err((status, payload)) })
}

// Keep the wire format and avoid copying the body to join the frame fields.
async fn write_parts(target: &mut ChildStdin, mut parts: &mut [IoSlice<'_>]) -> io::Result<()> {
    IoSlice::advance_slices(&mut parts, 0);
    while !parts.is_empty() {
        let written = target.write_vectored(parts).await?;
        if written == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        IoSlice::advance_slices(&mut parts, written);
    }
    Ok(())
}

pub struct Status {
    pub workers: usize,
    pub active: usize,
    pub queued: usize,
    pub completed: u64,
    pub cache_hits: u64,
    pub cache_bytes: usize,
}

struct Shared {
    config: Arc<Config>,
    executable: PathBuf,
    slots: Semaphore,
    short_slot: Option<Semaphore>,
    lanes: Lanes,
    idle: Mutex<Idle>,
    state: Mutex<State>,
    queued: AtomicUsize,
    active: AtomicUsize,
    completed: AtomicU64,
    cache_hits: AtomicU64,
    /// Where large answers are read into files instead of memory (see `read_answer`).
    answers: Option<crate::spool::Spool>,
    programs: Option<crate::spool::Spool>,
    /// Makes the in-flight key of every uncached job unique.
    uncached: AtomicU64,
    /// Resident bytes above which a worker is replaced after its job; zero keeps every worker.
    recycle_rss_bytes: u64,
}

#[derive(Clone)]
pub struct Pool {
    shared: Arc<Shared>,
}

/// The workers waiting for a job. Together with the busy ones they never exceed the configured
/// count.
#[derive(Default)]
struct Idle {
    /// Workers that never received a signing secret, for any job.
    workers: Vec<Worker>,
    /// At most one worker that received only the envelope key ring. Only an envelope job that
    /// receives the key ring and nothing more takes it.
    key_ring: Option<Worker>,
}

/// What becomes of a worker after a job that finished in time.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterJob {
    /// It goes back among the idle workers for the next job.
    Keep,
    /// It received only the envelope key ring: it waits apart for the next envelope job that
    /// receives the key ring and nothing more, or is replaced when another such worker waits.
    KeepForKeyRing,
    /// Its process is ended and a fresh one takes its place, for a worker that should not serve
    /// another job, such as one that held the signing key. A worker whose memory grew past the
    /// recycling threshold is replaced too, whatever its job.
    Replace,
}

impl Shared {
    /// Hands a worker back after its job. A worker whose resident memory grew past the threshold
    /// is replaced, whatever its job. A worker that held only the key ring waits apart when no
    /// other such worker does. A worker to be replaced is ended first; its fresh successor, which
    /// never held a secret, waits among the idle workers, so queued jobs do not wait for a process
    /// start. If the successor cannot start, the next job starts one as it would after a crash.
    /// The caller still holds the job's slot, so the number of workers never exceeds the
    /// configured count.
    fn release(&self, worker: Worker, after: AfterJob) {
        let closed = || self.state.lock().expect("pool state").closed;
        let after = if after != AfterJob::Replace && worker.grew(self.recycle_rss_bytes) {
            AfterJob::Replace
        } else {
            after
        };
        let worker = match after {
            AfterJob::Keep => worker,
            AfterJob::KeepForKeyRing | AfterJob::Replace => {
                if after == AfterJob::KeepForKeyRing && !closed() {
                    let mut idle = self.idle.lock().expect("idle workers");

                    if idle.key_ring.is_none() {
                        idle.key_ring = Some(worker);
                        return;
                    }
                }

                // Dropping the child kills it: `kill_on_drop` is set when it starts.
                drop(worker);

                if closed() {
                    return;
                }

                match Worker::start(
                    &self.executable,
                    self.config.worker_heap_mb,
                    self.programs.as_ref(),
                ) {
                    Ok(fresh) => fresh,
                    Err(_) => return,
                }
            }
        };

        // Checked again, so a worker started while the pool closes is not kept either.
        if !closed() {
            self.idle.lock().expect("idle workers").workers.push(worker);
        }
    }

    /// Takes an idle worker for a job, or starts one. Only a job that receives the key ring and
    /// nothing more takes the worker kept for such jobs. Any other job that finds no other idle
    /// worker ends that one before starting its own, so the count stays within the configured one.
    fn take_worker(&self, key_ring_only: bool) -> std::io::Result<Worker> {
        let mut idle = self.idle.lock().expect("idle workers");
        let kept = if key_ring_only { idle.key_ring.take() } else { None };

        if let Some(worker) = kept.or_else(|| idle.workers.pop()) {
            return Ok(worker);
        }

        let ended = idle.key_ring.take();

        drop(idle);
        drop(ended);
        Worker::start(&self.executable, self.config.worker_heap_mb, self.programs.as_ref())
    }

    /// Renders [`WARM_UP`] on a fresh worker and hands the worker back as after any job. The job
    /// carries no caller's fonts, images or secrets, so it leaves nothing a later job could find.
    /// A worker that fails or takes longer than [`WARM_UP_DEADLINE`] is dropped, which ends its
    /// process; the next job starts another.
    async fn warm_up(&self, mut worker: Worker) {
        let limits = &self.config.limits;
        let header =
            encode_job_header(Operation::Generate, limits, None, [0; 8], WARM_UP.len(), false);
        let trailer = encode_job_trailer(None, None);
        let deadline = tokio::time::Instant::now() + WARM_UP_DEADLINE;
        let exchange = worker.exchange(
            &header,
            Bytes::from_static(WARM_UP),
            BTreeMap::new(),
            &trailer,
            limits.maximum_response_bytes,
            None,
        );

        if let Ok(Ok(_)) = timeout_at(deadline, exchange).await {
            self.release(worker, AfterJob::Keep);
        } else {
            drop(worker);
        }
    }

    async fn acquire_slot(
        &self,
        small: bool,
        queued_at: Instant,
    ) -> Result<SemaphorePermit<'_>, AcquireError> {
        if small && let Some(spare) = &self.short_slot {
            // Stay in the regular FIFO while waiting for the extra slot to become eligible.
            tokio::select! {
                biased;
                permit = self.slots.acquire() => permit,
                permit = async {
                    tokio::time::sleep_until((queued_at + self.config.short_wait).into()).await;
                    spare.acquire().await
                } => permit,
            }
        } else {
            self.slots.acquire().await
        }
    }
}

#[cfg(target_os = "linux")]
impl Shared {
    fn release_idle(&self) -> bool {
        let mut idle = self.idle.lock().expect("idle workers");
        if self.active.load(Ordering::Relaxed) != 0
            || self.queued.load(Ordering::Relaxed) != 0
            || (idle.workers.is_empty() && idle.key_ring.is_none())
        {
            return false;
        }
        *idle = Idle::default();
        true
    }
}

impl Pool {
    /// The most bytes a job's answer may have.
    pub fn maximum_response_bytes(&self) -> usize {
        self.shared.config.limits.maximum_response_bytes
    }

    /// The most pages a document may have.
    pub fn maximum_pages(&self) -> usize {
        self.shared.config.limits.maximum_pages
    }

    pub fn new(config: Arc<Config>) -> std::io::Result<Pool> {
        Ok(Pool::with_executable(config, std::env::current_exe()?))
    }

    /// A pool whose workers run `executable worker <heap>`: this binary, or a stand-in in tests.
    fn with_executable(config: Arc<Config>, executable: PathBuf) -> Pool {
        let answers = config
            .spool_dir
            .as_deref()
            .and_then(|directory| crate::spool::Spool::create(directory, config.spool_bytes).ok());

        Pool {
            shared: Arc::new(Shared {
                programs: crate::programs::directory(config.workers, config.spool_dir.is_some()),
                recycle_rss_bytes: config.worker_recycle_rss_mib as u64 * 1024 * 1024,
                slots: Semaphore::new(config.workers - usize::from(!config.short_wait.is_zero())),
                short_slot: (!config.short_wait.is_zero()).then(|| Semaphore::new(1)),
                config,
                executable,
                lanes: Lanes::default(),
                idle: Mutex::new(Idle::default()),
                state: Mutex::new(State::default()),
                queued: AtomicUsize::new(0),
                active: AtomicUsize::new(0),
                completed: AtomicU64::new(0),
                cache_hits: AtomicU64::new(0),
                uncached: AtomicU64::new(0),
                answers,
            }),
        }
    }

    pub fn status(&self) -> Status {
        let shared = &self.shared;

        Status {
            workers: shared.config.workers,
            active: shared.active.load(Ordering::Relaxed),
            queued: shared.queued.load(Ordering::Relaxed),
            completed: shared.completed.load(Ordering::Relaxed),
            cache_hits: shared.cache_hits.load(Ordering::Relaxed),
            cache_bytes: shared.state.lock().expect("pool state").cache.size,
        }
    }

    /// Starts the workers ahead of the first request and has each render a built-in document, so
    /// no caller pays for a process start or for the first use of the renderer's code and its
    /// default face. The warm-up loads that face only; the other built-in faces load when a
    /// document first uses them. Called before the pool takes jobs. A worker that cannot render
    /// the document in time is dropped; the next job starts one.
    pub async fn warm(&self) {
        let shared = &self.shared;
        let missing = shared
            .config
            .workers
            .saturating_sub(shared.idle.lock().expect("idle workers").workers.len());
        let mut warming = tokio::task::JoinSet::new();

        for _ in 0..missing {
            let Ok(worker) = Worker::start(
                &shared.executable,
                shared.config.worker_heap_mb,
                shared.programs.as_ref(),
            ) else {
                break;
            };
            let shared = shared.clone();

            warming.spawn(async move { shared.warm_up(worker).await });
        }

        while warming.join_next().await.is_some() {}
    }

    /// A quiet interval releases the private allocator and font state of
    /// idle workers. The next miss starts a worker through the normal path.
    #[cfg(target_os = "linux")]
    pub fn release_when_idle(&self) {
        let pool = Arc::downgrade(&self.shared);
        tokio::spawn(async move {
            let mut previous = 0;
            loop {
                tokio::time::sleep(Duration::from_secs(12)).await;
                let Some(shared) = pool.upgrade() else { break };
                let completed = shared.completed.load(Ordering::Relaxed);
                if completed == previous && completed != 0 && shared.release_idle() {
                    #[cfg(target_env = "gnu")]
                    // SAFETY: glibc synchronizes its own free lists.
                    #[allow(unsafe_code)]
                    unsafe {
                        libc::malloc_trim(0);
                    }
                }
                previous = completed;
            }
        });
    }

    /// Refuses new work and stops every worker.
    pub fn close(&self) {
        let mut state = self.shared.state.lock().expect("pool state");

        state.closed = true;
        state.cache = Cache::default();
        *self.shared.idle.lock().expect("idle workers") = Idle::default();
    }

    /// Runs `body` as `operation` for the caller `scope` (its credential digest), or answers from the cache.
    #[cfg(test)]
    pub async fn submit(
        &self,
        operation: Operation,
        scope: &[u8; 32],
        body: Bytes,
        admission: impl Send + 'static,
    ) -> Outcome {
        let payload = Payload {
            body,
            images: BTreeMap::new(),
            format: Format::Json,
            certify: false,
            engine: None,
            spool: None,
            strip_storage: false,
        };
        let tenant = Tenant::counted("test");
        self.submit_served(operation, scope, None, tenant, payload, admission)
            .await
            .map(|(bytes, _)| bytes)
    }

    /// Runs a job as [`Pool::submit`] does, for `tenant`, and says how its answer was produced.
    /// Verification codes the job stamps are signed for `verification` (a key scope), or left
    /// unsigned when it is `None`. The worker caches the job's fonts and images under the first
    /// 8 bytes of `scope`, so no other caller's job finds them.
    pub async fn submit_served(
        &self,
        operation: Operation,
        scope: &[u8; 32],
        verification: Option<[u8; 8]>,
        tenant: Tenant,
        payload: Payload,
        admission: impl Send + 'static,
    ) -> Result<(Bytes, Served), Failure> {
        self.submit_checked(operation, scope, verification, tenant, payload, admission)
            .await
            .map(|(answer, served)| (answer.bytes, served))
    }

    pub async fn submit_checked(
        &self,
        operation: Operation,
        scope: &[u8; 32],
        verification: Option<[u8; 8]>,
        tenant: Tenant,
        payload: Payload,
        admission: impl Send + 'static,
    ) -> Result<(Answer, Served), Failure> {
        let shared = &self.shared;
        let mut digest = Sha256::new()
            .chain_update(scope)
            .chain_update(verification.map_or([0; 9], |scope| {
                let mut tagged = [1; 9];

                tagged[1..].copy_from_slice(&scope);
                tagged
            }))
            .chain_update(operation.path())
            .chain_update([payload.format as u8])
            .chain_update((payload.body.len() as u64).to_le_bytes())
            .chain_update(&payload.body);
        // A spooled body is known by the digest taken as it arrived.
        if let Some(spooled) = &payload.spool {
            digest.update([u8::from(payload.strip_storage)]);
            digest.update((spooled.length as u64).to_le_bytes());
            digest.update(spooled.sha256);
        }
        for (name, bytes) in &payload.images {
            digest.update((name.len() as u64).to_le_bytes());
            digest.update(name);
            digest.update((bytes.len() as u64).to_le_bytes());
            digest.update(bytes);
        }
        // Signed answers are never read from or stored in the cache, nor shared in flight.
        let cached = cacheable(operation) && payload.format != Format::BatchMerge;
        if !cached {
            digest.update(shared.uncached.fetch_add(1, Ordering::Relaxed).to_le_bytes());
        }
        let key: Key = digest.finalize().into();

        let mut shared_job = false;
        let mut receiver = {
            let mut state = shared.state.lock().expect("pool state");

            if state.closed {
                return Err(SHUTTING_DOWN);
            }

            if cached && let Some(bytes) = state.cache.get(&key, Instant::now()) {
                shared.cache_hits.fetch_add(1, Ordering::Relaxed);

                return Ok((bytes, Served::Cache));
            }

            // An identical job already in flight answers this request too.
            if let Some(receiver) = state.pending.get(&key).filter(|_| cached) {
                shared_job = true;
                receiver.clone()
            } else {
                if state.pending.len() >= shared.config.maximum_queue + shared.config.workers {
                    return Err(BUSY);
                }

                let (sender, receiver) = watch::channel(None);

                state.pending.insert(key, receiver.clone());
                shared.queued.fetch_add(1, Ordering::Relaxed);

                // The job runs detached: a caller that disconnects cannot leave a worker half read.
                let pool = self.clone();

                let queued_at = Instant::now();
                let scopes = (cache_scope(scope), verification);
                tokio::spawn(async move {
                    // Held until the job ends even if the caller leaves. A caller that shares its
                    // admission with the answer keeps it until the client has the answer.
                    let _admission = admission;
                    let outcome = pool.run(operation, scopes, tenant, payload, queued_at).await;
                    let mut state = pool.shared.state.lock().expect("pool state");

                    state.pending.remove(&key);

                    if let (Ok((bytes, _)), false, true) = (&outcome, state.closed, cached) {
                        state.cache.store(key, bytes.clone(), Instant::now(), &pool.shared.config);
                    }

                    drop(state);

                    let _ = sender.send(Some(outcome));
                });

                receiver
            }
        };

        let outcome = match receiver.wait_for(Option::is_some).await {
            Ok(outcome) => outcome.clone(),
            Err(_) => None,
        };

        let (bytes, timing) = outcome.unwrap_or(Err(LOST))?;
        Ok((bytes, if shared_job { Served::Shared } else { Served::Rendered(timing) }))
    }

    /// Waits for the key's turn and a worker, and runs the job; the deadline covers both waits.
    async fn run(
        &self,
        operation: Operation,
        scopes: Scopes,
        tenant: Tenant,
        payload: Payload,
        queued_at: Instant,
    ) -> TimedOutcome {
        let shared = &self.shared;
        let config = &shared.config;
        let deadline = tokio::time::Instant::from_std(queued_at) + config.timeout;
        let small = shared.short_slot.is_some()
            && matches!(operation, Operation::Html | Operation::Generate)
            && payload.format == Format::Json
            && payload.images.is_empty()
            && short_body(operation, &payload.body)
            && payload.spool.is_none()
            && (operation != Operation::Html || payload.engine != Some(EngineKind::Reference));
        let waiting = shared.lanes.wait(&tenant);
        let waited = timeout_at(deadline, async {
            // Beyond its share, a key takes a worker only if one is free at that moment.
            let idle_worker = || shared.slots.try_acquire().ok();
            let (lane, worker) = shared.lanes.enter(&tenant, idle_worker).await;
            let slot = match worker {
                Some(worker) => Ok(worker),
                None => shared.acquire_slot(small, queued_at).await,
            };

            (lane, slot)
        })
        .await;

        drop(waiting);
        shared.queued.fetch_sub(1, Ordering::Relaxed);

        let Ok((lane, Ok(slot))) = waited else { return Err(TIMEOUT) };

        let started = Instant::now();
        shared.active.fetch_add(1, Ordering::Relaxed);

        let outcome = if operation == Operation::Html
            && payload.format == Format::Json
            && payload.engine == Some(EngineKind::Reference)
        {
            match crate::html::layout(config, &payload.body, deadline).await {
                Ok(crate::html::Output::Layout(layout)) => {
                    let job = Job {
                        body: layout,
                        images: BTreeMap::new(),
                        format: Format::Json,
                        certify: false,
                        spool: None,
                        strip_storage: false,
                    };

                    self.run_on_worker(Operation::Generate, scopes, job, deadline).await
                }
                Ok(crate::html::Output::Pdf(pdf)) => Ok(Answer { bytes: pdf, layout_error: false }),
                Err(error) => Err(error),
            }
        } else {
            // The request is handed over, so its body is released once the worker has it.
            let Payload { body, images, format, certify, spool, strip_storage, .. } = payload;
            let job = Job { body, images, format, certify, spool, strip_storage };

            self.run_on_worker(operation, scopes, job, deadline).await
        };

        shared.active.fetch_sub(1, Ordering::Relaxed);

        // The worker first, so jobs held at their share see it free when the lane wakes them.
        drop(slot);
        drop(lane);

        if outcome.is_ok() {
            shared.completed.fetch_add(1, Ordering::Relaxed);
        }

        outcome.map(|bytes| {
            (bytes, JobTiming { queue: started - queued_at, render: started.elapsed() })
        })
    }

    async fn run_on_worker(
        &self,
        operation: Operation,
        (cache_scope, verification): Scopes,
        job: Job,
        deadline: tokio::time::Instant,
    ) -> Result<Answer, Failure> {
        let Job { body, images, format, certify, spool, strip_storage } = job;
        let shared = &self.shared;
        let config = &shared.config;
        let (signer, keys) = job_secrets(operation, certify, config);
        // A worker that received the signing key serves no other job; one that received only the
        // key ring serves only envelope jobs that receive the key ring and nothing more.
        let after = match (signer, keys) {
            (Some(_), _) => AfterJob::Replace,
            (None, Some(_)) => AfterJob::KeepForKeyRing,
            (None, None) => AfterJob::Keep,
        };
        let mut worker =
            shared.take_worker(after == AfterJob::KeepForKeyRing).map_err(|_| WORKER_FAILED)?;

        // The spooled file stays until the worker has answered: `spool` is dropped after the job.
        let (header, body) = match &spool {
            Some(spooled) => {
                let (header, body) = crate::protocol::encode_spooled_job(
                    &config.limits,
                    verification,
                    cache_scope,
                    spooled.path(),
                    strip_storage,
                );
                (header, Bytes::from(body))
            }
            None => (Vec::new(), body),
        };
        let header = if spool.is_some() {
            header
        } else if format == Format::PageCount {
            encode_page_count_header(&config.limits, body.len())
        } else if format == Format::BatchMerge {
            encode_merge_header(&config.limits, body.len())
        } else {
            encode_job_header(
                operation,
                &config.limits,
                verification,
                cache_scope,
                body.len(),
                format == Format::Mcp,
            )
        };
        let trailer = encode_job_trailer(signer, keys);

        // An expired or broken worker is dropped, which kills its process; the next job starts one.
        let result = match timeout_at(
            deadline,
            worker.exchange(
                &header,
                body,
                images,
                &trailer,
                config.limits.maximum_response_bytes,
                shared.answers.as_ref(),
            ),
        )
        .await
        {
            Err(_) => return Err(TIMEOUT),
            Ok(Err(_)) => return Err(WORKER_FAILED),
            Ok(Ok(result)) => result,
        };

        drop(trailer);
        shared.release(worker, after);

        match result {
            Ok(bytes) => Ok(bytes),
            Err((status, reason)) => {
                let reason: Arc<str> = String::from_utf8_lossy(&reason).into();

                if config.log_failures {
                    eprintln!("pressjet: {} refused: {reason:?}", operation.path());
                }

                let (status, code, reason) = match status {
                    STATUS_REQUEST => (400, "invalid_request", reason),
                    STATUS_LIMIT => (422, "limit_exceeded", reason),
                    _ => (422, "invalid_document", reason),
                };

                Err(Failure { status, code, detail: Some(reason), quota: None })
            }
        }
    }
}

#[cfg(test)]
mod frame_tests {
    use super::*;

    fn test_pool(workers: usize, short_wait: Duration) -> Pool {
        let mut config = test_config(workers, 1);

        config.short_wait = short_wait;
        config.maximum_per_key = Some(1);
        Pool::new(Arc::new(config)).unwrap()
    }

    fn test_config(workers: usize, maximum_queue: usize) -> Config {
        let timeout = Duration::from_secs(5);
        Config {
            host: "127.0.0.1".into(),
            port: 0,
            authentication: crate::config::Authentication::Disabled { rate_limit: None },
            workers,
            short_wait: Duration::ZERO,
            maximum_queue,
            maximum_per_key: None,
            maximum_running_per_key: None,
            maximum_connections: 1,
            maximum_connections_per_address: 1,
            first_byte_timeout: Duration::from_secs(1),
            proxy_addresses: Vec::new(),
            header_timeout: timeout,
            write_timeout: timeout,
            response_write: timeout,
            minimum_write_rate: 0,
            maximum_inflight_response_bytes: 1 << 20,
            maximum_inflight_response_bytes_per_key: None,
            body_timeout: timeout,
            timeout,
            maximum_request_bytes: 1024,
            limits: Default::default(),
            worker_heap_mb: 64,
            worker_recycle_rss_mib: 0,
            cache_bytes: 0,
            cache_ttl: timeout,
            log_failures: false,
            access_log: false,
            server_timing: false,
            metrics_token: None,
            role: crate::config::Role::All,
            signer: None,
            signing_keys: None,
            signatures: Default::default(),
            artifacts: Default::default(),
            html_socket: None,
            spool_dir: None,
            spool_bytes: 0,
        }
    }

    #[test]
    fn the_cache_hides_expired_entries_between_sweeps_and_keeps_its_byte_cap() {
        let mut config = test_config(1, 1);
        config.cache_bytes = 12;
        config.cache_ttl = Duration::from_secs(10);
        let t0 = Instant::now();
        let mut cache = Cache::default();
        let (a, b, c, d) = ([1; 32], [2; 32], [3; 32], [4; 32]);

        let answer = |data| Answer { bytes: Bytes::from_static(data), layout_error: false };
        cache.store(a, answer(b"aaaa"), t0, &config);
        // A is still live, so this sweep keeps it.
        let t1 = t0 + Duration::from_millis(9500);
        cache.store(b, answer(b"bbbb"), t1, &config);
        assert_eq!(cache.swept, Some(t1));

        // 0.7 s after the last sweep: no sweep, so A (expired at t0 + 10 s) is still stored,
        // but a lookup treats it as a miss.
        let t2 = t0 + Duration::from_millis(10200);
        cache.store(c, answer(b"cccc"), t2, &config);
        assert_eq!(cache.swept, Some(t1));
        assert!(cache.entries.contains_key(&a));
        assert!(cache.get(&a, t2).is_none());
        assert!(!cache.entries.contains_key(&a));

        // Inside the window the byte cap is still enforced: the oldest live entry makes room.
        cache.store(d, answer(b"dddddddd"), t2, &config);
        assert_eq!(cache.swept, Some(t1));
        assert!(cache.size <= config.cache_bytes);
        assert!(!cache.entries.contains_key(&b));
        assert!(cache.entries.contains_key(&d));
    }

    #[test]
    fn each_key_may_queue_at_least_one_request_beside_its_running_share() {
        // Several keys: the running share plus a quarter of the queue, and at least one.
        assert_eq!(test_config(2, 2).admission_share(2), 2);
        assert_eq!(test_config(2, 8).admission_share(2), 3);
        assert_eq!(test_config(8, 32).admission_share(3), 15);

        // One key, or none: half of workers and queue, as before.
        assert_eq!(test_config(2, 2).admission_share(1), 2);
        assert_eq!(test_config(8, 32).admission_share(0), 20);
    }

    /// Writes an executable stand-in worker while no worker is starting.
    fn write_script(path: &std::path::Path, text: impl AsRef<[u8]>) {
        use std::os::unix::fs::PermissionsExt;

        let _writing = SCRIPTS.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A pool with a result cache whose worker is a shell script answering every job with `{}`,
    /// so the cache and the in-flight sharing can be observed without the real engine.
    fn answering_pool(name: &str) -> (Pool, PathBuf) {
        answering_pool_with(name, |_| {})
    }

    /// [`answering_pool`] with its configuration changed by `configure`.
    fn answering_pool_with(name: &str, configure: impl FnOnce(&mut Config)) -> (Pool, PathBuf) {
        let directory =
            std::env::temp_dir().join(format!("pressjet-pool-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let script = directory.join("worker");
        // Result frames ahead of the jobs: status 0, length 2, `{}`. The pipe paces them.
        write_script(
            &script,
            "#!/bin/sh\nwhile printf '\\000\\002\\000\\000\\000{}'; do :; done\n",
        );
        let mut config = test_config(1, 1);
        config.cache_bytes = 1024 * 1024;
        configure(&mut config);
        (Pool::with_executable(Arc::new(config), script), directory)
    }

    async fn served(pool: &Pool, operation: Operation) -> Served {
        served_body(pool, operation, b"{\"same\":true}").await
    }

    async fn served_body(pool: &Pool, operation: Operation, body: &'static [u8]) -> Served {
        served_job(pool, operation, body, false).await
    }

    /// Runs one job; `certify` marks an envelope job that certifies a PDF.
    async fn served_job(
        pool: &Pool,
        operation: Operation,
        body: &'static [u8],
        certify: bool,
    ) -> Served {
        let payload = Payload {
            body: Bytes::from_static(body),
            images: BTreeMap::new(),
            format: Format::Json,
            certify,
            engine: None,
            spool: None,
            strip_storage: false,
        };
        let (bytes, served) = pool
            .submit_served(operation, &[7; 32], None, Tenant::counted("test"), payload, ())
            .await
            .unwrap();
        assert_eq!(&bytes[..], b"{}");
        served
    }

    /// Runs one job for `key` on a stand-in worker that keeps the job frame it reads, and returns
    /// the job as the worker reads it.
    async fn frame_sent_for(name: &str, key: &crate::keys::Key) -> crate::protocol::Job {
        let directory =
            std::env::temp_dir().join(format!("pressjet-pool-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let script = directory.join("worker");
        let frame = directory.join("frame");
        // A header of 54 bytes, the 2-byte body, no attachments (4 bytes) and the trailer byte.
        write_script(
            &script,
            format!(
                "#!/bin/sh\nhead -c 61 > '{}'\nprintf '\\000\\002\\000\\000\\000{{}}'\nexec cat > /dev/null\n",
                frame.display()
            ),
        );
        let pool = Pool::with_executable(Arc::new(test_config(1, 1)), script);
        let payload = Payload {
            body: Bytes::from_static(b"{}"),
            images: BTreeMap::new(),
            format: Format::Json,
            certify: false,
            engine: None,
            spool: None,
            strip_storage: false,
        };
        let tenant = Tenant::counted("test");
        let scope = &key.cache_scope;
        let (bytes, _) = pool
            .submit_served(
                Operation::Generate,
                scope,
                key.verification_scope(),
                tenant,
                payload,
                (),
            )
            .await
            .unwrap();
        assert_eq!(&bytes[..], b"{}");
        pool.close();

        let job = crate::protocol::read_job(&mut std::fs::read(&frame).unwrap().as_slice());
        std::fs::remove_dir_all(&directory).unwrap();
        job.unwrap().expect("a job frame")
    }

    #[tokio::test]
    async fn every_key_sends_its_cache_scope_and_only_signing_keys_a_verification_scope() {
        let mut key = crate::keys::Key {
            cache_scope: *b"cache-scope-of-one-api-key-here!",
            id: "unsigned".into(),
            kind: crate::keys::Kind::Secret,
            operations: Operation::ALL.to_vec(),
            allowed_origins: Vec::new(),
            rate_limit: None,
            maximum_concurrent: None,
            sign_verification_codes: false,
            rate_scope: None,
            tenant: None,
        };

        let unsigned = frame_sent_for("scope-unsigned", &key).await;
        assert_eq!(unsigned.cache_scope, *b"cache-sc");
        assert_eq!(unsigned.verification, None);

        key.sign_verification_codes = true;
        let signed = frame_sent_for("scope-signed", &key).await;
        assert_eq!(signed.cache_scope, *b"cache-sc");
        assert_eq!(signed.verification, Some(*b"cache-sc"));
    }

    #[tokio::test]
    async fn signing_results_skip_the_cache_and_in_flight_sharing() {
        let (pool, directory) = answering_pool("signing");
        let rendered = |served: Served| matches!(served, Served::Rendered(_));

        // The stand-in worker does let other operations be cached and shared.
        assert!(rendered(served(&pool, Operation::Generate).await));
        assert_eq!(served(&pool, Operation::Generate).await, Served::Cache);
        let cached = pool.status().cache_bytes;
        assert!(cached > 0);

        for operation in [Operation::Sign, Operation::SealSigning, Operation::Signing] {
            // Identical signing jobs, one after the other, both render and are never stored.
            assert!(rendered(served(&pool, operation).await), "{operation:?}");
            assert!(rendered(served(&pool, operation).await), "{operation:?}");
            assert_eq!(pool.status().cache_bytes, cached, "{operation:?}");

            // Identical signing jobs at the same time both render too.
            let (first, second) = tokio::join!(served(&pool, operation), served(&pool, operation));
            assert!(rendered(first) && rendered(second), "{operation:?}: {first:?} {second:?}");
            assert_eq!(pool.status().cache_bytes, cached, "{operation:?}");
        }

        pool.close();
        let _ = std::fs::remove_dir_all(directory);
    }

    /// A stand-in signing certificate: the stand-in worker never reads it.
    fn test_signer() -> Arc<Signer> {
        Arc::new(Signer {
            identity: pressjet_engine::Identity {
                key: Vec::new(),
                certificates: Vec::new(),
                signer: 0,
            },
            location: String::new(),
            contact: String::new(),
        })
    }

    #[test]
    fn job_secrets_follow_the_operation() {
        let mut config = test_config(1, 1);
        config.signer = Some(test_signer());
        config.signing_keys = Some(Arc::new(b"{\"keys\":[]}".to_vec()));
        let held =
            |secrets: (Option<&Signer>, Option<&[u8]>)| (secrets.0.is_some(), secrets.1.is_some());

        assert_eq!(held(job_secrets(Operation::Sign, false, &config)), (true, false));
        assert_eq!(held(job_secrets(Operation::SealSigning, false, &config)), (true, false));
        assert_eq!(held(job_secrets(Operation::Signing, true, &config)), (true, true));
        assert_eq!(held(job_secrets(Operation::Signing, false, &config)), (false, true));
        assert_eq!(held(job_secrets(Operation::Generate, true, &config)), (false, false));
    }

    /// The process ids of the idle workers, and of the one kept for envelope jobs.
    fn idle_workers(pool: &Pool) -> (Vec<Option<u32>>, Option<Option<u32>>) {
        let idle = pool.shared.idle.lock().expect("idle workers");
        let workers = idle.workers.iter().map(|worker| worker.child.id()).collect();

        (workers, idle.key_ring.as_ref().map(|worker| worker.child.id()))
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_quiet_pool_restarts_on_demand() {
        let (pool, directory) = answering_pool_with("quiet", |_| {});
        pool.warm().await;
        assert!(pool.shared.release_idle());
        assert_eq!(idle_workers(&pool), (Vec::new(), None));
        served_body(&pool, Operation::Generate, b"{}").await;
        assert!(!idle_workers(&pool).0.is_empty());
        pool.close();
        let _ = std::fs::remove_dir_all(directory);
    }

    /// The live and the largest number of workers the pool has run so far.
    fn worker_counts(pool: &Pool) -> (usize, usize) {
        let counts = LIVE_WORKERS.lock().expect("live workers");

        counts.get(&pool.shared.executable).copied().unwrap_or_default()
    }

    #[tokio::test]
    async fn a_worker_that_received_the_key_ring_serves_only_envelope_jobs_without_a_certificate() {
        let (pool, directory) = answering_pool_with("key-ring", |config| {
            config.signing_keys = Some(Arc::new(b"{\"keys\":[]}".to_vec()));
        });
        assert!(pool.shared.config.signer.is_none());

        // An ordinary job leaves its worker idle for the next one.
        served_body(&pool, Operation::Generate, b"{\"first\":true}").await;
        let (first, kept) = idle_workers(&pool);
        assert_eq!((first.len(), kept), (1, None));
        served_body(&pool, Operation::Generate, b"{\"second\":true}").await;
        assert_eq!(idle_workers(&pool), (first.clone(), None));

        // An envelope job hands the worker the key ring, so it waits apart from the others, for
        // the next envelope job only.
        served(&pool, Operation::Signing).await;
        assert_eq!(idle_workers(&pool), (Vec::new(), Some(first[0])));
        served(&pool, Operation::Signing).await;
        assert_eq!(idle_workers(&pool), (Vec::new(), Some(first[0])));

        // Any other job ends it and runs on a fresh process.
        served_body(&pool, Operation::Generate, b"{\"third\":true}").await;
        let (after, kept) = idle_workers(&pool);
        assert_eq!((after.len(), kept), (1, None));
        assert_ne!(after, first, "the worker that held the key ring ran another job");
        assert!(worker_counts(&pool).1 <= 1);

        pool.close();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[tokio::test]
    async fn generate_never_runs_on_a_worker_that_held_the_key_ring() {
        let (pool, directory) = answering_pool_with("key-ring-generate", |config| {
            config.workers = 2;
            config.cache_bytes = 0;
            config.signing_keys = Some(Arc::new(b"{\"keys\":[]}".to_vec()));
        });
        pool.warm().await;

        for _ in 0..4 {
            served(&pool, Operation::Signing).await;
            let (ordinary, kept) = idle_workers(&pool);
            let kept = kept.expect("the worker that held the key ring waits apart");
            assert!(!ordinary.contains(&kept));

            // Generate takes the other idle worker, which goes back among the ordinary ones.
            served(&pool, Operation::Generate).await;
            assert_eq!(idle_workers(&pool), (ordinary.clone(), Some(kept)));

            // With only the kept worker idle, Generate ends it and runs on a fresh process.
            let busy = pool.shared.idle.lock().expect("idle workers").workers.pop();
            served(&pool, Operation::Generate).await;
            let (fresh, none) = idle_workers(&pool);
            assert_eq!((fresh.len(), none), (1, None));
            assert!(!fresh.contains(&kept), "Generate ran on the worker that held the key ring");
            pool.shared.idle.lock().expect("idle workers").workers.extend(busy);
        }
        assert_eq!(worker_counts(&pool), (2, 2));

        pool.close();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[tokio::test]
    async fn a_job_that_receives_the_certificate_always_replaces_its_worker() {
        let (pool, directory) = answering_pool_with("certificate", |config| {
            config.signer = Some(test_signer());
            config.signing_keys = Some(Arc::new(b"{\"keys\":[]}".to_vec()));
        });

        // A worker kept for envelope jobs is not given the certificate: a certifying job ends it.
        served(&pool, Operation::Signing).await;
        let (_, kept) = idle_workers(&pool);
        let kept = kept.expect("the worker that held the key ring waits apart");
        let mut seen = vec![kept];

        for (operation, certify) in
            [(Operation::Signing, true), (Operation::Sign, false), (Operation::SealSigning, false)]
        {
            for _ in 0..2 {
                served_job(&pool, operation, b"{\"same\":true}", certify).await;
                let (fresh, none) = idle_workers(&pool);
                assert_eq!((fresh.len(), none), (1, None), "{operation:?}");
                assert!(!seen.contains(&fresh[0]), "{operation:?} kept its worker");
                seen.push(fresh[0]);
            }
        }
        assert!(worker_counts(&pool).1 <= 1);

        pool.close();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[tokio::test]
    async fn a_worker_that_grew_is_replaced_and_never_kept_for_the_key_ring() {
        let (mut pool, directory) = answering_pool_with("grew", |config| {
            config.signing_keys = Some(Arc::new(b"{\"keys\":[]}".to_vec()));
        });
        // Every process holds more than one resident byte.
        Arc::get_mut(&mut pool.shared).expect("one handle").recycle_rss_bytes = 1;

        // The worker that rendered the warm-up document is replaced too.
        pool.warm().await;
        let (mut seen, kept) = idle_workers(&pool);
        assert_eq!((seen.len(), kept), (1, None));

        for (operation, body) in [
            (Operation::Generate, &b"{\"first\":true}"[..]),
            (Operation::Signing, b"{}"),
            (Operation::Signing, b"{}"),
            (Operation::Generate, b"{\"second\":true}"),
        ] {
            served_body(&pool, operation, body).await;
            let (fresh, kept) = idle_workers(&pool);
            assert_eq!((fresh.len(), kept), (1, None), "{operation:?} kept its worker apart");
            assert!(!seen.contains(&fresh[0]), "{operation:?} kept its worker");
            seen.push(fresh[0]);
        }
        assert!(worker_counts(&pool).1 <= 1);

        pool.close();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[tokio::test]
    async fn warming_renders_the_built_in_document_without_a_callers_scope_or_secrets() {
        let directory =
            std::env::temp_dir().join(format!("pressjet-pool-warm-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let script = directory.join("worker");
        let frame = directory.join("frame");
        // The 54-byte header, the body, no attachments (4 bytes) and the trailer byte.
        write_script(
            &script,
            format!(
                "#!/bin/sh\nhead -c {} > '{}'\nprintf '\\000\\002\\000\\000\\000{{}}'\nexec cat > /dev/null\n",
                54 + WARM_UP.len() + 5,
                frame.display()
            ),
        );
        let mut config = test_config(1, 1);
        config.signer = Some(test_signer());
        config.signing_keys = Some(Arc::new(b"{\"keys\":[]}".to_vec()));
        let pool = Pool::with_executable(Arc::new(config), script);

        pool.warm().await;
        assert_eq!(idle_workers(&pool).0.len(), 1, "the warmed worker waits for a job");
        pool.close();

        let job = crate::protocol::read_job(&mut std::fs::read(&frame).unwrap().as_slice());
        std::fs::remove_dir_all(&directory).unwrap();
        let job = job.unwrap().expect("a job frame");
        assert_eq!(job.operation, Operation::Generate);
        assert_eq!(job.body, WARM_UP);
        assert_eq!((job.cache_scope, job.verification), ([0; 8], None));
        assert!(job.signer.is_none() && job.keys.is_none() && job.images.is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn resident_memory_is_read_in_bytes() {
        let page = page_size();
        let resident = resident_bytes(std::process::id()).expect("this process's memory");
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let reported = status
            .lines()
            .find_map(|line| line.strip_prefix("VmRSS:"))
            .and_then(|kib| kib.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
            .expect("VmRSS")
            * 1024;

        assert!(page.is_power_of_two() && page >= 4096, "page size {page}");
        // Both are read a moment apart, while other tests allocate: within a quarter of each
        // other, which a unit slip (pages, KiB) would be far outside.
        assert!(resident.abs_diff(reported) <= reported / 4, "{resident} against {reported}");
        assert_eq!(resident_bytes(u32::MAX), None);
    }

    #[test]
    fn the_warm_up_document_renders() {
        let limits = test_config(1, 1).limits;
        let pdf = crate::worker::run_job(
            Operation::Generate,
            WARM_UP.to_vec(),
            &limits,
            None,
            BTreeMap::new(),
            &mut false,
        )
        .expect("the warm-up document renders")
        .into_bytes()
        .unwrap();

        assert!(pdf.starts_with(b"%PDF-"));
    }

    #[tokio::test]
    async fn mixed_jobs_never_run_more_workers_than_configured() {
        let (pool, directory) = answering_pool_with("worker-count", |config| {
            config.workers = 3;
            config.maximum_queue = 64;
            config.cache_bytes = 0;
            config.signer = Some(test_signer());
            config.signing_keys = Some(Arc::new(b"{\"keys\":[]}".to_vec()));
        });
        pool.warm().await;

        for _ in 0..8 {
            let mut jobs = tokio::task::JoinSet::new();

            for job in 0..24 {
                let pool = pool.clone();
                let (operation, certify) = match job % 4 {
                    0 => (Operation::Generate, false),
                    1 | 2 => (Operation::Signing, false),
                    _ => (Operation::Signing, true),
                };
                jobs.spawn(async move { served_job(&pool, operation, b"{}", certify).await });
            }
            while let Some(job) = jobs.join_next().await {
                job.expect("a job");
            }
            let (ordinary, kept) = idle_workers(&pool);
            assert!(ordinary.len() + usize::from(kept.is_some()) <= 3);
        }
        let (live, most) = worker_counts(&pool);
        assert!(most <= 3, "{most} workers ran at once");
        assert!(live <= 3);

        pool.close();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn short_html_with_large_attachments_can_use_the_reserved_worker() {
        let body = |html: &str| {
            serde_json::to_vec(
                &serde_json::json!({"html":html,"stylesheets":[" ".repeat(475*1024)]}),
            )
            .unwrap()
        };
        let invoice = body(&"a".repeat(25 * 1024));
        assert!(super::short_body(Operation::Html, &invoice));
        assert!(!super::short_body(Operation::Generate, &invoice));
        assert!(!super::short_body(Operation::Html, &body(&"<p>row</p>".repeat(600))));
        assert!(!super::short_body(Operation::Html, &body(&"a".repeat(40 * 1024))));
    }

    #[tokio::test]
    async fn spare_slot_preserves_the_regular_queue_and_worker_limit() {
        let delay = Duration::from_secs(5);
        let pool = test_pool(2, delay);
        let shared = &pool.shared;
        let now = Instant::now();
        let primary = shared.acquire_slot(false, now).await.unwrap();
        let mut new_short = Box::pin(shared.acquire_slot(true, now));
        let mut old_large = Box::pin(shared.acquire_slot(false, now - delay));
        tokio::select! {
            biased;
            _ = &mut new_short => panic!("a fresh request must wait"),
            _ = &mut old_large => panic!("a large request must wait in the regular queue"),
            _ = std::future::ready(()) => {}
        }
        let spare = shared.acquire_slot(true, now - delay).await.unwrap();
        let mut late = Box::pin(shared.acquire_slot(true, now - delay));
        tokio::select! {
            biased;
            _ = &mut late => panic!("both slots are occupied"),
            _ = std::future::ready(()) => {}
        }
        drop(primary);
        let regular = new_short.await.unwrap();
        drop(regular);
        let _large = old_large.await.unwrap();
        drop(spare);
        let _late = late.await.unwrap();
    }

    #[tokio::test]
    async fn detached_work_keeps_its_reservation_and_counts_toward_capacity() {
        let timeout = Duration::from_secs(5);
        let pool = test_pool(1, Duration::ZERO);
        let _held = pool.shared.slots.acquire().await.unwrap();
        let reservation = Arc::new(());
        let observed = Arc::downgrade(&reservation);
        let mut first =
            Box::pin(pool.submit(Operation::Generate, &[1; 32], Bytes::new(), reservation));
        let mut second = Box::pin(pool.submit(Operation::Generate, &[2; 32], Bytes::new(), ()));
        tokio::select! {
            biased;
            _ = &mut first => panic!("first job must wait for a worker"),
            _ = &mut second => panic!("second job must wait for a worker"),
            _ = std::future::ready(()) => {}
        }
        drop(first);
        assert!(observed.upgrade().is_some());
        let failure =
            pool.submit(Operation::Generate, &[3; 32], Bytes::new(), ()).await.unwrap_err();
        assert_eq!(failure.code, BUSY.code);
        pool.shared.slots.close();
        assert!(second.await.is_err());
        tokio::time::timeout(timeout, async {
            while observed.upgrade().is_some() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }

    /// Jobs held at their key's share, across every key.
    fn held(lanes: &Lanes) -> usize {
        lanes.state.lock().unwrap().held.values().map(|held| held.jobs).sum()
    }

    #[tokio::test]
    async fn a_key_at_its_running_share_waits_while_another_key_runs() {
        let lanes = Lanes::default();
        let tenant = Tenant::new("first", 1);
        let first = lanes.enter(&tenant, || None::<()>).await;
        let _waiting = lanes.wait(&tenant);
        let mut waiting = Box::pin(lanes.enter(&tenant, || None::<()>));
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("the key has its one running job"),
            _ = std::future::ready(()) => {}
        }

        // Another key is not held up, and a counted job never waits but takes a turn.
        let _other = lanes.enter(&Tenant::new("second", 1), || None::<()>).await;
        let counted = lanes.enter(&Tenant::counted("first"), || None::<()>).await;

        drop(first);
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("the counted job is still running"),
            _ = std::future::ready(()) => {}
        }

        drop(counted);
        let _next = tokio::time::timeout(Duration::from_secs(5), waiting).await.unwrap();
        assert_eq!(held(&lanes), 0);
    }

    #[tokio::test]
    async fn a_key_beyond_its_share_takes_an_idle_worker_only_while_nobody_else_waits() {
        let lanes = Lanes::default();
        let busy = Tenant::new("busy", 1);
        let _first = lanes.enter(&busy, || Some(())).await;

        // Nobody else is waiting and a worker is idle: the key may take it.
        let _beyond = tokio::time::timeout(Duration::from_secs(1), lanes.enter(&busy, || Some(())))
            .await
            .expect("an idle worker with nobody else waiting");

        // Once another key has a job waiting, the key is held to its share.
        let other = lanes.wait(&Tenant::new("other", 1));
        let _waiting = lanes.wait(&busy);
        let mut beyond = Box::pin(lanes.enter(&busy, || Some(())));
        tokio::select! {
            biased;
            _ = &mut beyond => panic!("another key is waiting"),
            _ = std::future::ready(()) => {}
        }
        assert_eq!(held(&lanes), 1);

        // When the other key stops waiting, the held job goes.
        drop(other);
        let _next = tokio::time::timeout(Duration::from_secs(5), beyond).await.unwrap();
        assert_eq!(held(&lanes), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn keys_held_at_their_share_do_not_keep_each_other_from_an_idle_worker() {
        let lanes = Lanes::default();
        let first = Tenant::new("first", 1);
        let second = Tenant::new("second", 1);
        let _first_running = lanes.enter(&first, || None::<()>).await;
        let _second_running = lanes.enter(&second, || None::<()>).await;

        // Each key queues a second job, as `run` does, and one worker is idle.
        let idle = std::sync::atomic::AtomicBool::new(true);
        let idle_worker = || idle.swap(false, Ordering::SeqCst).then_some(());
        let _first_waiting = lanes.wait(&first);
        let _second_waiting = lanes.wait(&second);
        let first_next = lanes.enter(&first, &idle_worker);
        let second_next = lanes.enter(&second, &idle_worker);

        // Each waits only for the other, which is itself held at its share: one takes the worker.
        let (_lane, worker) = tokio::time::timeout(Duration::from_millis(100), async {
            tokio::select! {
                entered = first_next => entered,
                entered = second_next => entered,
            }
        })
        .await
        .expect("a held job takes the idle worker");

        assert_eq!(worker, Some(()));
        assert!(!idle.load(Ordering::SeqCst));
        // The job still held was given up with the other branch.
        assert_eq!(held(&lanes), 0);
    }

    #[test]
    fn a_worker_freed_by_a_key_goes_to_that_key_below_its_share() {
        use std::future::Future;
        use std::task::{Context, Poll, Waker};

        let mut context = Context::from_waker(Waker::noop());
        let lanes = Lanes::default();
        let first: &'static Tenant = Box::leak(Box::new(Tenant::new("first", 1)));
        let second: &'static Tenant = Box::leak(Box::new(Tenant::new("second", 1)));
        let idle = std::sync::atomic::AtomicBool::new(false);
        let idle_worker = || idle.swap(false, Ordering::SeqCst).then_some(());
        let entering = |tenant: &'static Tenant| Box::pin(lanes.enter(tenant, &idle_worker));
        let Poll::Ready(first_running) = entering(first).as_mut().poll(&mut context) else {
            panic!("the first key is below its share")
        };
        let Poll::Ready(_second_running) = entering(second).as_mut().poll(&mut context) else {
            panic!("the second key is below its share")
        };

        // Each key has a second job held at its share, with no worker idle.
        let _first_waiting = lanes.wait(first);
        let mut first_next = entering(first);
        assert!(first_next.as_mut().poll(&mut context).is_pending());
        let _second_waiting = lanes.wait(second);
        let mut second_next = entering(second);
        assert!(second_next.as_mut().poll(&mut context).is_pending());

        // The first key's job ends and frees its worker. The second key, still at its share,
        // looks first but leaves the worker to the first key, now below its share.
        idle.store(true, Ordering::SeqCst);
        drop(first_running);
        assert!(second_next.as_mut().poll(&mut context).is_pending(), "the second key is held");

        let Poll::Ready((_lane, worker)) = first_next.as_mut().poll(&mut context) else {
            panic!("the first key is below its share")
        };
        assert_eq!(worker, None, "a job below its share queues for workers in turn");
        assert!(idle.load(Ordering::SeqCst), "the freed worker is left for the queue");
        assert_eq!(held(&lanes), 1);

        drop(second_next);
        assert_eq!(held(&lanes), 0);
    }

    #[test]
    fn response_headers_bound_allocation_before_reading() {
        assert!(check_result_frame(STATUS_DONE, 8, 8).is_ok());
        assert!(check_result_frame(STATUS_DONE, 9, 8).is_err());
        assert!(check_result_frame(STATUS_DOCUMENT, 16 * 1024 + 1, usize::MAX).is_err());
        assert!(check_result_frame(255, 0, 8).is_err());
    }

    /// A pipe that takes at most `limit` bytes per write, is interrupted once first, and records
    /// every write it accepted: whether it was vectored and how many bytes it took.
    struct Pipe {
        bytes: Vec<u8>,
        limit: usize,
        interrupted: bool,
        writes: Vec<(bool, usize)>,
    }

    impl Pipe {
        fn new(limit: usize) -> Pipe {
            Pipe { bytes: Vec::new(), limit, interrupted: false, writes: Vec::new() }
        }

        fn accept(&mut self, vectored: bool, parts: &[&[u8]]) -> io::Result<usize> {
            if !self.interrupted {
                self.interrupted = true;
                return Err(io::ErrorKind::Interrupted.into());
            }
            let mut taken = 0;
            for part in parts {
                let take = part.len().min(self.limit - taken);
                self.bytes.extend_from_slice(&part[..take]);
                taken += take;
            }
            self.writes.push((vectored, taken));
            Ok(taken)
        }
    }

    impl std::io::Write for Pipe {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.accept(false, &[bytes])
        }

        fn write_vectored(&mut self, parts: &[IoSlice<'_>]) -> io::Result<usize> {
            let parts: Vec<&[u8]> = parts.iter().map(|part| &**part).collect();
            self.accept(true, &parts)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_large_result_round_trips() {
        use crate::protocol::write_result;

        let pdf: Vec<u8> =
            (0..8u32 << 20).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();

        // One write carries the status, the length and the whole payload.
        let mut whole = Pipe::new(usize::MAX);
        write_result(&mut whole, &Ok(pdf.clone())).unwrap();
        assert_eq!(whole.writes, [(true, 5 + pdf.len())]);

        // A pipe that takes part of a write is given the rest, never a byte twice or out of order.
        let mut pipe = Pipe::new(4093);
        write_result(&mut pipe, &Ok(pdf.clone())).unwrap();
        assert!(pipe.bytes == whole.bytes, "the frame arrives whole");
        assert!(pipe.writes.iter().all(|&(vectored, taken)| vectored && taken > 0));

        let read = read_result(&mut pipe.bytes.as_slice(), pdf.len()).await.unwrap();
        assert!(read == Ok(pdf), "the payload reads back byte for byte");

        let mut pipe = Pipe::new(3);
        let refused = Err(pressjet_engine::Error {
            kind: pressjet_engine::ErrorKind::Document,
            message: "The document has no pages".into(),
        });
        write_result(&mut pipe, &refused).unwrap();
        assert_eq!(
            read_result(&mut pipe.bytes.as_slice(), 0).await.unwrap(),
            Err((STATUS_DOCUMENT, b"The document has no pages".to_vec()))
        );
    }

    #[tokio::test]
    async fn a_short_read_is_an_error_not_a_truncated_pdf() {
        let pdf = b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n%%EOF\n".to_vec();
        let mut frame = Vec::new();
        crate::protocol::write_result(&mut frame, &Ok(pdf.clone())).unwrap();

        assert!(read_result(&mut frame.as_slice(), pdf.len()).await.unwrap() == Ok(pdf));
        // The header cut short, the payload missing, the payload one byte short.
        for cut in [3, 5, frame.len() - 1] {
            let error = read_result(&mut &frame[..cut], 1 << 20).await.unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof, "cut at {cut}");
        }

        // The worker reads job frames the same way: a body cut short is an error, not a shorter
        // body.
        let mut job =
            encode_job_header(Operation::Generate, &Default::default(), None, [0; 8], 10, false);
        job.extend_from_slice(b"{\"a\":");
        let error = crate::protocol::read_job(&mut job.as_slice()).err().expect("a cut frame");
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[tokio::test]
    async fn an_oversized_length_is_refused_before_allocating() {
        for (status, length, maximum) in [
            (STATUS_DONE, 1025, 1024),
            (STATUS_DONE, u32::MAX, 64 << 20),
            (STATUS_DOCUMENT, 16 * 1024 + 1, usize::MAX),
            (STATUS_LIMIT, u32::MAX, usize::MAX),
            (9, 0, usize::MAX),
        ] {
            let mut frame = vec![status];
            frame.extend_from_slice(&u32::to_le_bytes(length));
            frame.extend_from_slice(b"the rest of the stream");
            let mut source = frame.as_slice();

            let error = read_result(&mut source, maximum).await.unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "status {status} length {length}");
            // Refused on the header alone: nothing after it was read, nothing sized for it.
            assert_eq!(source, b"the rest of the stream");
        }
    }

    /// What the request path did before the probe: parse a tree and look at `engine`.
    fn tree_parse_says_reference(body: &[u8]) -> bool {
        serde_json::from_slice::<serde_json::Value>(body).is_ok_and(|request| {
            request.get("engine").and_then(serde_json::Value::as_str) == Some("reference")
        })
    }

    #[test]
    fn the_probe_agrees_with_the_tree_parse() {
        let deep = |depth: usize| format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        let large = format!("{{\"pad\":\"{}\",\"engine\":\"reference\"}}", "x".repeat(2 << 20));
        let cases: Vec<String> = vec![
            r#"{"engine":"reference","html":"x"}"#.into(),
            r#"{"html":"x","engine":"reference"}"#.into(),
            r#"{"html":"x"}"#.into(),
            r#"{"engine":"native","html":"x"}"#.into(),
            r#"{"engine":"other"}"#.into(),
            r#"{"engine":7}"#.into(),
            r#"{"engine":null}"#.into(),
            r#"{"engine":["reference"]}"#.into(),
            r#"{"engine":{"engine":"reference"}}"#.into(),
            r#"{"engine":"reference","engine":"native"}"#.into(),
            r#"{"engine":"native","engine":"reference"}"#.into(),
            r#"{"engine":"reference","engine":7}"#.into(),
            r#"{"engine":7,"engine":"reference"}"#.into(),
            r#"{"engine":"refer\u0065nce"}"#.into(),
            r#"{"engine":"\u0072eference"}"#.into(),
            r#"{"engine":"re\/ference"}"#.into(),
            r#"{"engine":"ref\nerence"}"#.into(),
            r#"{"\u0065ngine":"reference"}"#.into(),
            r#"{"engin\u0065":"reference","engine":"native"}"#.into(),
            r#"{"engine":"native","engin\u0065":"reference"}"#.into(),
            r#"{"engine":"reference","engin\u0065":"native"}"#.into(),
            r#"{"engin\u0065":"native","engine":"reference"}"#.into(),
            r#"{"html":"a \"quoted\" \\ value","engine":"reference"}"#.into(),
            r#"{"engine":"reference"} x"#.into(),
            r#"{"engine":"reference"}{}"#.into(),
            r#"{"engine":"reference""#.into(),
            r#"{"engine":"reference",}"#.into(),
            r#"["engine","reference"]"#.into(),
            r#""reference""#.into(),
            "null".into(),
            "7".into(),
            String::new(),
            "not json".into(),
            "\u{feff}{\"engine\":\"reference\"}".into(),
            format!("{{\"engine\":\"reference\",\"deep\":{}}}", deep(127)),
            format!("{{\"engine\":\"reference\",\"deep\":{}}}", deep(128)),
            format!("{{\"engine\":\"reference\",\"deep\":{}}}", deep(129)),
            format!("{{\"deep\":{},\"engine\":\"reference\"}}", deep(200)),
            format!("{{\"engine\":{}}}", deep(200)),
            format!("{{\"deep\":{}}}", "[".repeat(100_000)),
            large,
        ];

        for case in &cases {
            let probed = requested_engine(case.as_bytes()) == Some(EngineKind::Reference);
            let label: String = case.chars().take(60).collect();
            assert_eq!(
                probed,
                tree_parse_says_reference(case.as_bytes()),
                "{label} len {}",
                case.len()
            );
        }
        for escaped in [
            r#"{"engine":"refer\u0065nce"}"#,
            r#"{"\u0065ngine":"reference"}"#,
            r#"{"engin\u0065":"native","engine":"reference"}"#,
        ] {
            assert_eq!(
                requested_engine(escaped.as_bytes()),
                Some(EngineKind::Reference),
                "{escaped}"
            );
        }
        assert_eq!(requested_engine(br#"{"engine":"native"}"#), Some(EngineKind::Native));
        assert_eq!(requested_engine(br#"{"engine":3}"#), None);
        assert_eq!(requested_engine(b"{"), None);
    }

    #[test]
    fn a_body_is_probed_once_per_request() {
        let before = PROBES.with(std::cell::Cell::get);
        requested_engine(br#"{"version":1,"html":"<p>x</p>","engine":"reference"}"#);
        assert_eq!(PROBES.with(std::cell::Cell::get) - before, 1);
    }

    #[tokio::test]
    async fn the_pool_routes_by_the_engine_the_handler_carried() {
        let (pool, directory) = answering_pool("routes-by-field");
        let probes = || PROBES.with(std::cell::Cell::get);
        let before = probes();

        // The body names the reference engine but the payload says nothing, so the job takes the
        // native path (the answering worker) instead of the reference service, which has no
        // socket here; and the pool does not read the body to decide.
        let served = served_body(
            &pool,
            Operation::Html,
            br#"{"version":1,"html":"<p>x</p>","engine":"reference"}"#,
        )
        .await;

        assert!(matches!(served, Served::Rendered(_)));
        assert_eq!(probes(), before);
        let _ = std::fs::remove_dir_all(directory);
    }
}
