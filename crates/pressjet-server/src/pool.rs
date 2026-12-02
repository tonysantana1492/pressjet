//! The job pool: bounded admission, one job per worker process, hard deadlines, and a result
//! cache with in-flight deduplication.
//!
//! Each job runs in a separate process started from this same binary in `worker` mode. A job that
//! passes its deadline has its process killed and replaced, so a document that loops or exhausts
//! memory cannot take the HTTP process down. Workers start without the service's environment:
//! only the jobs that sign (`/v1/sign`, the pilot's seal and envelope signing) receive the signing
//! identity, and only envelope signing jobs receive the key ring.
//!
//! Cached results are kept per API key: one caller can never learn, from a fast answer, that
//! another caller rendered the same document. Envelope signing results are never cached nor
//! shared: they carry invitation tokens and the clock of their own request.

use std::collections::{BTreeMap, HashMap};
use std::io::{self, IoSlice};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{AcquireError, Semaphore, SemaphorePermit, watch};
use tokio::time::timeout_at;

use pressjet_engine::Operation;

use crate::config::Config;
use crate::protocol::{
    STATUS_CODED, STATUS_DOCUMENT, STATUS_DONE, STATUS_LIMIT, STATUS_REQUEST, encode_job_header,
    encode_job_trailer,
};

/// Why a job did not produce output: the HTTP status, a stable code and, when the engine refused
/// the request, its reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub status: u16,
    pub code: &'static str,
    pub detail: Option<Arc<str>>,
}

impl Failure {
    pub const fn new(status: u16, code: &'static str) -> Failure {
        Failure { status, code, detail: None }
    }
}

/// Whether an HTML request asks for the reference layout service instead of the native
/// compiler, which every worker runs.
pub fn reference_engine(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body).is_ok_and(|request| {
        request.get("engine").and_then(serde_json::Value::as_str) == Some("reference")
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
pub type Outcome = Result<Bytes, Failure>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Json,
    Multipart,
    Mcp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JobTiming {
    pub queue: Duration,
    pub render: Duration,
}

type TimedOutcome = Result<(Bytes, JobTiming), Failure>;

pub struct Payload {
    pub body: Bytes,
    pub images: BTreeMap<String, Bytes>,
    pub format: Format,
}

type Key = [u8; 32];

struct CacheEntry {
    bytes: Bytes,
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
}

impl Cache {
    fn remove(&mut self, key: &Key) {
        if let Some(entry) = self.entries.remove(key) {
            self.recency.remove(&entry.order);
            self.size -= entry.bytes.len();
        }
    }

    /// A live entry becomes the most recent one; an expired entry is dropped.
    fn get(&mut self, key: &Key, now: Instant) -> Option<Bytes> {
        let entry = self.entries.get_mut(key)?;

        if entry.expires_at <= now {
            self.remove(key);

            return None;
        }

        self.clock += 1;
        self.recency.remove(&entry.order);
        entry.order = self.clock;
        self.recency.insert(entry.order, *key);

        Some(entry.bytes.clone())
    }

    fn store(&mut self, key: Key, bytes: Bytes, now: Instant, config: &Config) {
        if bytes.len() > config.cache_bytes {
            return;
        }

        let expired: Vec<Key> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.expires_at <= now)
            .map(|(key, _)| *key)
            .collect();

        for key in &expired {
            self.remove(key);
        }

        self.remove(&key);

        while self.size + bytes.len() > config.cache_bytes {
            let Some((_, oldest)) = self.recency.pop_first() else { break };

            if let Some(entry) = self.entries.remove(&oldest) {
                self.size -= entry.bytes.len();
            }
        }

        self.clock += 1;
        self.size += bytes.len();
        self.recency.insert(self.clock, key);
        self.entries.insert(
            key,
            CacheEntry { bytes, expires_at: now + config.cache_ttl, order: self.clock },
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
    _child: Child,
    input: ChildStdin,
    output: ChildStdout,
}

/// Validate the worker's frame header before reserving memory in the server process.
fn check_result_frame(status: u8, length: usize, maximum: usize) -> std::io::Result<()> {
    let limit = match status {
        STATUS_DONE => maximum,
        STATUS_DOCUMENT | STATUS_REQUEST | STATUS_LIMIT | STATUS_CODED => 16 * 1024,
        _ => return Err(std::io::ErrorKind::InvalidData.into()),
    };
    if length > limit {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

impl Worker {
    fn start(executable: &PathBuf, heap_mb: usize) -> std::io::Result<Worker> {
        let mut command = Command::new(executable);

        command.arg("worker").arg(heap_mb.to_string()).env_clear();

        for variable in [crate::fonts::VARIABLE, crate::fonts::VERIFICATION_KEY] {
            if let Some(value) = std::env::var_os(variable) {
                command.env(variable, value);
            }
        }

        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;

        let input = child.stdin.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
        let output = child.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?;

        Ok(Worker { _child: child, input, output })
    }

    /// Sends one job and reads its result: `Ok(Ok(bytes))` done, `Ok(Err((status, reason)))`
    /// refused.
    async fn exchange(
        &mut self,
        header: &[u8],
        body: &[u8],
        images: &BTreeMap<String, Bytes>,
        trailer: &[u8],
        maximum: usize,
    ) -> std::io::Result<Result<Vec<u8>, (u8, Vec<u8>)>> {
        let image_count = (images.len() as u32).to_le_bytes();
        if images.is_empty() {
            write_parts(
                &mut self.input,
                &mut [
                    IoSlice::new(header),
                    IoSlice::new(body),
                    IoSlice::new(&image_count),
                    IoSlice::new(trailer),
                ],
            )
            .await?;
        } else {
            write_parts(
                &mut self.input,
                &mut [IoSlice::new(header), IoSlice::new(body), IoSlice::new(&image_count)],
            )
            .await?;
            for (name, bytes) in images {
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

        let mut frame = [0u8; 5];
        self.output.read_exact(&mut frame).await?;
        let [status, length @ ..] = frame;
        let length = u32::from_le_bytes(length) as usize;
        check_result_frame(status, length, maximum)?;
        let mut payload = vec![0u8; length];

        self.output.read_exact(&mut payload).await?;

        Ok(if status == STATUS_DONE { Ok(payload) } else { Err((status, payload)) })
    }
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
    idle: Mutex<Vec<Worker>>,
    state: Mutex<State>,
    queued: AtomicUsize,
    active: AtomicUsize,
    completed: AtomicU64,
    cache_hits: AtomicU64,
    /// Makes the in-flight key of every uncached job unique.
    uncached: AtomicU64,
}

#[derive(Clone)]
pub struct Pool {
    shared: Arc<Shared>,
}

impl Shared {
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

impl Pool {
    pub fn new(config: Arc<Config>) -> std::io::Result<Pool> {
        Ok(Pool::with_executable(config, std::env::current_exe()?))
    }

    /// A pool whose workers run `executable worker <heap>`: this binary, or a stand-in in tests.
    fn with_executable(config: Arc<Config>, executable: PathBuf) -> Pool {
        Pool {
            shared: Arc::new(Shared {
                slots: Semaphore::new(config.workers - usize::from(!config.short_wait.is_zero())),
                short_slot: (!config.short_wait.is_zero()).then(|| Semaphore::new(1)),
                config,
                executable,
                idle: Mutex::new(Vec::new()),
                state: Mutex::new(State::default()),
                queued: AtomicUsize::new(0),
                active: AtomicUsize::new(0),
                completed: AtomicU64::new(0),
                cache_hits: AtomicU64::new(0),
                uncached: AtomicU64::new(0),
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

    /// Starts the workers ahead of the first request, so no caller pays for a process start.
    pub fn warm(&self) {
        let shared = &self.shared;
        let mut idle = shared.idle.lock().expect("idle workers");

        while idle.len() < shared.config.workers {
            match Worker::start(&shared.executable, shared.config.worker_heap_mb) {
                Ok(worker) => idle.push(worker),
                Err(_) => break,
            }
        }
    }

    /// Refuses new work and stops every worker.
    pub fn close(&self) {
        let mut state = self.shared.state.lock().expect("pool state");

        state.closed = true;
        state.cache = Cache::default();
        self.shared.idle.lock().expect("idle workers").clear();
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
        let payload = Payload { body, images: BTreeMap::new(), format: Format::Json };
        self.submit_served(operation, scope, payload, admission).await.map(|(bytes, _)| bytes)
    }

    /// Runs a job as [`Pool::submit`] does and says how its answer was produced.
    pub async fn submit_served(
        &self,
        operation: Operation,
        scope: &[u8; 32],
        payload: Payload,
        admission: impl Send + 'static,
    ) -> Result<(Bytes, Served), Failure> {
        let shared = &self.shared;
        let mut digest = Sha256::new()
            .chain_update(scope)
            .chain_update(operation.path())
            .chain_update([payload.format as u8])
            .chain_update((payload.body.len() as u64).to_le_bytes())
            .chain_update(&payload.body);
        for (name, bytes) in &payload.images {
            digest.update((name.len() as u64).to_le_bytes());
            digest.update(name);
            digest.update((bytes.len() as u64).to_le_bytes());
            digest.update(bytes);
        }
        // Signing answers are never read from or stored in the cache, nor shared in flight.
        let cached = operation != Operation::Signing;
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
                tokio::spawn(async move {
                    let _admission = admission;
                    let outcome = pool.run(operation, payload, queued_at).await;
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

    /// Waits for a worker and runs the job; the deadline covers the wait in the queue too.
    async fn run(
        &self,
        operation: Operation,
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
            && payload.body.len() <= 16 * 1024
            && (operation != Operation::Html || !reference_engine(&payload.body));
        let slot = timeout_at(deadline, shared.acquire_slot(small, queued_at)).await;

        shared.queued.fetch_sub(1, Ordering::Relaxed);

        let Ok(Ok(_slot)) = slot else { return Err(TIMEOUT) };

        let started = Instant::now();
        shared.active.fetch_add(1, Ordering::Relaxed);

        let outcome = if operation == Operation::Html
            && payload.format == Format::Json
            && reference_engine(&payload.body)
        {
            match crate::html::layout(config, &payload.body, deadline).await {
                Ok(crate::html::Output::Layout(layout)) => {
                    self.run_on_worker(
                        Operation::Generate,
                        &layout,
                        &BTreeMap::new(),
                        false,
                        deadline,
                    )
                    .await
                }
                Ok(crate::html::Output::Pdf(pdf)) => Ok(pdf),
                Err(error) => Err(error),
            }
        } else {
            self.run_on_worker(
                operation,
                &payload.body,
                &payload.images,
                payload.format == Format::Mcp,
                deadline,
            )
            .await
        };

        shared.active.fetch_sub(1, Ordering::Relaxed);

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
        body: &Bytes,
        images: &BTreeMap<String, Bytes>,
        mcp: bool,
        deadline: tokio::time::Instant,
    ) -> Outcome {
        let shared = &self.shared;
        let config = &shared.config;
        let idle = shared.idle.lock().expect("idle workers").pop();

        let mut worker = match idle {
            Some(worker) => worker,
            None => Worker::start(&shared.executable, config.worker_heap_mb)
                .map_err(|_| WORKER_FAILED)?,
        };

        let signer = match operation {
            Operation::Sign | Operation::SealSigning | Operation::Signing => {
                config.signer.as_deref()
            }
            _ => None,
        };
        let keys = match operation {
            Operation::Signing => config.signing_keys.as_deref().map(Vec::as_slice),
            _ => None,
        };

        let header = encode_job_header(operation, &config.limits, body.len(), mcp);
        let trailer = encode_job_trailer(signer, keys);

        // An expired or broken worker is dropped, which kills its process; the next job starts one.
        let result = match timeout_at(
            deadline,
            worker.exchange(&header, body, images, &trailer, config.limits.maximum_response_bytes),
        )
        .await
        {
            Err(_) => return Err(TIMEOUT),
            Ok(Err(_)) => return Err(WORKER_FAILED),
            Ok(Ok(result)) => result,
        };

        if !shared.state.lock().expect("pool state").closed {
            shared.idle.lock().expect("idle workers").push(worker);
        }

        match result {
            Ok(bytes) => Ok(Bytes::from(bytes)),
            Err((status, reason)) => {
                let reason: Arc<str> = String::from_utf8_lossy(&reason).into();

                if config.log_failures {
                    eprintln!("pressjet: {} refused: {reason:?}", operation.path());
                }

                let (status, code, reason) = match status {
                    STATUS_REQUEST => (400, "invalid_request", reason),
                    STATUS_LIMIT => (422, "limit_exceeded", reason),
                    STATUS_CODED => match reason.split_once('\n') {
                        Some((code, message)) => {
                            match CODED_FAILURES.iter().find(|c| **c == code) {
                                Some(code) => (422, *code, Arc::from(message)),
                                None => (422, "invalid_document", Arc::from(message)),
                            }
                        }
                        None => (422, "invalid_document", reason),
                    },
                    _ => (422, "invalid_document", reason),
                };

                Err(Failure { status, code, detail: Some(reason) })
            }
        }
    }
}

/// The refusal codes a worker may name; any other code answers `invalid_document`.
const CODED_FAILURES: [&str; 2] = ["pdf_already_signed", "pdf_has_form_fields"];

#[cfg(test)]
mod frame_tests {
    use super::*;

    fn test_pool(workers: usize, short_wait: Duration) -> Pool {
        Pool::new(Arc::new(test_config(workers, short_wait))).unwrap()
    }

    fn test_config(workers: usize, short_wait: Duration) -> Config {
        let timeout = Duration::from_secs(5);
        Config {
            host: "127.0.0.1".into(),
            port: 0,
            authentication: crate::config::Authentication::Disabled { rate_limit: None },
            workers,
            short_wait,
            maximum_queue: 1,
            maximum_per_key: 1,
            maximum_connections: 1,
            header_timeout: timeout,
            write_timeout: timeout,
            body_timeout: timeout,
            timeout,
            maximum_request_bytes: 1024,
            limits: Default::default(),
            worker_heap_mb: 64,
            cache_bytes: 0,
            cache_ttl: timeout,
            log_failures: false,
            access_log: false,
            metrics_token: None,
            signer: None,
            signing_keys: None,
            html_socket: None,
        }
    }

    /// A pool with a result cache whose worker is a shell script answering every job with `{}`,
    /// so the cache and the in-flight sharing can be observed without the real engine.
    fn answering_pool(name: &str) -> (Pool, PathBuf) {
        use std::os::unix::fs::PermissionsExt;

        let directory =
            std::env::temp_dir().join(format!("pressjet-pool-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let script = directory.join("worker");
        // Result frames ahead of the jobs: status 0, length 2, `{}`. The pipe paces them.
        std::fs::write(
            &script,
            "#!/bin/sh\nwhile printf '\\000\\002\\000\\000\\000{}'; do :; done\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut config = test_config(1, Duration::ZERO);
        config.cache_bytes = 1024 * 1024;
        (Pool::with_executable(Arc::new(config), script), directory)
    }

    async fn served(pool: &Pool, operation: Operation) -> Served {
        let payload = Payload {
            body: Bytes::from_static(b"{\"same\":true}"),
            images: BTreeMap::new(),
            format: Format::Json,
        };
        let (bytes, served) = pool.submit_served(operation, &[7; 32], payload, ()).await.unwrap();
        assert_eq!(&bytes[..], b"{}");
        served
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

        // Identical signing jobs, one after the other, both render and are never stored.
        assert!(rendered(served(&pool, Operation::Signing).await));
        assert!(rendered(served(&pool, Operation::Signing).await));
        assert_eq!(pool.status().cache_bytes, cached);

        // Identical signing jobs at the same time both render too.
        let (first, second) =
            tokio::join!(served(&pool, Operation::Signing), served(&pool, Operation::Signing));
        assert!(rendered(first) && rendered(second), "{first:?} {second:?}");
        assert_eq!(pool.status().cache_bytes, cached);

        pool.close();
        let _ = std::fs::remove_dir_all(directory);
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

    #[test]
    fn response_headers_bound_allocation_before_reading() {
        assert!(check_result_frame(STATUS_DONE, 8, 8).is_ok());
        assert!(check_result_frame(STATUS_DONE, 9, 8).is_err());
        assert!(check_result_frame(STATUS_DOCUMENT, 16 * 1024 + 1, usize::MAX).is_err());
        assert!(check_result_frame(255, 0, 8).is_err());
    }
}
