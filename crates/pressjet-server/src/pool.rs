//! The job pool: bounded admission, one job per worker process, hard deadlines, and a result
//! cache with in-flight deduplication.
//!
//! Each job runs outside the HTTP process, in this binary’s `worker` mode. A job that
//! passes its deadline has its process killed and replaced, so a document that loops or exhausts
//! memory cannot take the HTTP process down. Workers start without the service's environment;
//! only a sign job receives the signing identity.
//!
//! Cached results are kept per API key: one caller can never learn, from a fast answer, that
//! another caller rendered the same document.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{Notify, Semaphore, watch};
use tokio::time::{Instant, sleep_until, timeout_at};

use pressjet_engine::Operation;

use crate::config::Config;
use crate::protocol::{
    STATUS_DOCUMENT, STATUS_DONE, STATUS_LIMIT, STATUS_REQUEST, encode_job_header,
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
    Rendered,
    Shared,
    Cache,
}

impl Served {
    pub fn name(self) -> &'static str {
        match self {
            Served::Rendered => "rendered",
            Served::Shared => "shared",
            Served::Cache => "cache",
        }
    }
}

/// A finished job: the output bytes, or why there are none.
pub type Outcome = Result<Bytes, Failure>;

pub struct Payload {
    pub body: Bytes,
    pub images: BTreeMap<String, Bytes>,
    pub multipart: bool,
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
    expirations: BTreeSet<(Instant, Key)>,
    size: usize,
    clock: u64,
}

impl Cache {
    fn remove(&mut self, key: &Key) {
        if let Some(entry) = self.entries.remove(key) {
            self.recency.remove(&entry.order);
            self.expirations.remove(&(entry.expires_at, *key));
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

    fn purge_expired(&mut self, now: Instant) -> Option<Instant> {
        while let Some(&(expires_at, key)) = self.expirations.first() {
            if expires_at > now {
                return Some(expires_at);
            }
            self.remove(&key);
        }
        None
    }

    fn store(&mut self, key: Key, bytes: Bytes, now: Instant, config: &Config) -> bool {
        if config.cache_bytes == 0 || config.cache_ttl.is_zero() || bytes.len() > config.cache_bytes
        {
            return false;
        }

        self.purge_expired(now);
        self.remove(&key);

        while self.size + bytes.len() > config.cache_bytes {
            let Some((_, &oldest)) = self.recency.first_key_value() else { break };
            self.remove(&oldest);
        }

        self.clock += 1;
        self.size += bytes.len();
        let expires_at = now + config.cache_ttl;
        self.recency.insert(self.clock, key);
        self.expirations.insert((expires_at, key));
        self.entries.insert(key, CacheEntry { bytes, expires_at, order: self.clock });
        true
    }
}

#[derive(Default)]
struct State {
    cache: Cache,
    pending: HashMap<Key, watch::Receiver<Option<Outcome>>>,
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
        STATUS_DOCUMENT | STATUS_REQUEST | STATUS_LIMIT => 16 * 1024,
        _ => return Err(std::io::ErrorKind::InvalidData.into()),
    };
    if length > limit {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

impl Worker {
    fn start(
        executable: &PathBuf,
        heap_mb: usize,
        sign_verification_codes: bool,
    ) -> std::io::Result<Worker> {
        let mut command = Command::new(executable);

        command.arg("worker").arg(heap_mb.to_string()).env_clear();

        if let Some(directory) = std::env::var_os(crate::fonts::VARIABLE) {
            command.env(crate::fonts::VARIABLE, directory);
        }
        if let Some(key) = pressjet_engine::verification_public_key() {
            command.env(crate::fonts::VERIFICATION_PUBLIC_KEY, key);
        }
        if sign_verification_codes {
            let seed = std::env::var_os(crate::fonts::VERIFICATION_KEY)
                .ok_or_else(|| std::io::Error::other("missing verification signing key"))?;
            command.env(crate::fonts::VERIFICATION_KEY, seed);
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
        self.input.write_all(header).await?;
        self.input.write_all(body).await?;
        self.input.write_u32_le(images.len() as u32).await?;
        for (name, bytes) in images {
            self.input.write_u32_le(name.len() as u32).await?;
            self.input.write_all(name.as_bytes()).await?;
            self.input.write_u32_le(bytes.len() as u32).await?;
            self.input.write_all(bytes).await?;
        }
        self.input.write_all(trailer).await?;

        self.input.flush().await?;

        let status = self.output.read_u8().await?;
        let length = self.output.read_u32_le().await? as usize;
        check_result_frame(status, length, maximum)?;
        let mut payload = vec![0u8; length];

        self.output.read_exact(&mut payload).await?;

        Ok(if status == STATUS_DONE { Ok(payload) } else { Err((status, payload)) })
    }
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
    idle: Mutex<Vec<Worker>>,
    state: Mutex<State>,
    cache_changed: Notify,
    queued: AtomicUsize,
    active: AtomicUsize,
    completed: AtomicU64,
    cache_hits: AtomicU64,
}

#[derive(Clone)]
pub struct Pool {
    shared: Arc<Shared>,
}

impl Pool {
    pub fn new(config: Arc<Config>) -> std::io::Result<Pool> {
        let executable = std::env::current_exe()?;

        Ok(Pool {
            shared: Arc::new(Shared {
                slots: Semaphore::new(config.workers),
                config,
                executable,
                idle: Mutex::new(Vec::new()),
                state: Mutex::new(State::default()),
                cache_changed: Notify::new(),
                queued: AtomicUsize::new(0),
                active: AtomicUsize::new(0),
                completed: AtomicU64::new(0),
                cache_hits: AtomicU64::new(0),
            }),
        })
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

    /// Evicts results at their deadline even when no requests are arriving.
    pub async fn expire_cache(self) {
        loop {
            let deadline = {
                let mut state = self.shared.state.lock().expect("pool state");
                if state.closed {
                    return;
                }
                state.cache.purge_expired(Instant::now())
            };
            if let Some(deadline) = deadline {
                tokio::select! {
                    _ = sleep_until(deadline) => {},
                    _ = self.shared.cache_changed.notified() => {},
                }
            } else {
                self.shared.cache_changed.notified().await;
            }
        }
    }

    /// Starts the workers ahead of the first request, so no caller pays for a process start.
    pub fn warm(&self) {
        let shared = &self.shared;
        let mut idle = shared.idle.lock().expect("idle workers");

        while idle.len() < shared.config.workers {
            match Worker::start(&shared.executable, shared.config.worker_heap_mb, false) {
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
        self.shared.cache_changed.notify_one();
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
        let payload = Payload { body, images: BTreeMap::new(), multipart: false };
        self.submit_served(operation, scope, false, payload, admission)
            .await
            .map(|(bytes, _)| bytes)
    }

    /// Runs a job as [`Pool::submit`] does and says how its answer was produced.
    pub async fn submit_served(
        &self,
        operation: Operation,
        scope: &[u8; 32],
        sign_verification_codes: bool,
        payload: Payload,
        admission: impl Send + 'static,
    ) -> Result<(Bytes, Served), Failure> {
        let shared = &self.shared;
        let sign_verification_codes = sign_verification_codes
            && operation == Operation::Generate
            && pressjet_engine::verification_public_key().is_some();
        let cacheable =
            !sign_verification_codes && !matches!(operation, Operation::Sign | Operation::Verify);
        let mut digest = Sha256::new()
            .chain_update(scope)
            .chain_update(operation.path())
            .chain_update([u8::from(payload.multipart), u8::from(sign_verification_codes)])
            .chain_update((payload.body.len() as u64).to_le_bytes())
            .chain_update(&payload.body);
        for (name, bytes) in &payload.images {
            digest.update((name.len() as u64).to_le_bytes());
            digest.update(name);
            digest.update((bytes.len() as u64).to_le_bytes());
            digest.update(bytes);
        }
        let key: Key = digest.finalize().into();

        let mut served = Served::Rendered;
        let mut receiver = {
            let mut state = shared.state.lock().expect("pool state");

            if state.closed {
                return Err(SHUTTING_DOWN);
            }

            if let Some(bytes) = state.cache.get(&key, Instant::now()) {
                shared.cache_hits.fetch_add(1, Ordering::Relaxed);

                return Ok((bytes, Served::Cache));
            }

            // An identical job already in flight answers this request too.
            if let Some(receiver) = state.pending.get(&key) {
                served = Served::Shared;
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

                tokio::spawn(async move {
                    let _admission = admission;
                    let outcome = pool.run(operation, payload, sign_verification_codes).await;
                    let mut state = pool.shared.state.lock().expect("pool state");

                    state.pending.remove(&key);

                    if cacheable
                        && !state.closed
                        && let Ok(bytes) = &outcome
                        && state.cache.store(
                            key,
                            bytes.clone(),
                            Instant::now(),
                            &pool.shared.config,
                        )
                    {
                        pool.shared.cache_changed.notify_one();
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

        outcome.unwrap_or(Err(LOST)).map(|bytes| (bytes, served))
    }

    /// Waits for a worker and runs the job; the deadline covers the wait in the queue too.
    async fn run(
        &self,
        operation: Operation,
        payload: Payload,
        sign_verification_codes: bool,
    ) -> Outcome {
        let shared = &self.shared;
        let config = &shared.config;
        let deadline = tokio::time::Instant::now() + config.timeout;
        let slot = timeout_at(deadline, shared.slots.acquire()).await;

        shared.queued.fetch_sub(1, Ordering::Relaxed);

        let Ok(Ok(_slot)) = slot else { return Err(TIMEOUT) };

        shared.active.fetch_add(1, Ordering::Relaxed);

        let outcome = if operation == Operation::Html
            && !payload.multipart
            && reference_engine(&payload.body)
        {
            match crate::html::layout(config, &payload.body, deadline).await {
                Ok(crate::html::Output::Layout(layout)) => {
                    self.run_on_worker(
                        Operation::Generate,
                        &layout,
                        &BTreeMap::new(),
                        deadline,
                        false,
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
                deadline,
                sign_verification_codes,
            )
            .await
        };

        shared.active.fetch_sub(1, Ordering::Relaxed);

        if outcome.is_ok() {
            shared.completed.fetch_add(1, Ordering::Relaxed);
        }

        outcome
    }

    async fn run_on_worker(
        &self,
        operation: Operation,
        body: &Bytes,
        images: &BTreeMap<String, Bytes>,
        deadline: Instant,
        sign_verification_codes: bool,
    ) -> Outcome {
        let shared = &self.shared;
        let config = &shared.config;
        let carries_private_key = sign_verification_codes || operation == Operation::Sign;
        let idle = if carries_private_key {
            None
        } else {
            shared.idle.lock().expect("idle workers").pop()
        };

        let mut worker = match idle {
            Some(worker) => worker,
            None => {
                Worker::start(&shared.executable, config.worker_heap_mb, sign_verification_codes)
                    .map_err(|_| WORKER_FAILED)?
            }
        };

        let signer = match operation {
            Operation::Sign => config.signer.as_deref(),
            _ => None,
        };

        let header = encode_job_header(operation, &config.limits, body.len());
        let trailer = encode_job_trailer(signer);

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

        if !carries_private_key
            && !config.isolate_jobs
            && !shared.state.lock().expect("pool state").closed
        {
            shared.idle.lock().expect("idle workers").push(worker);
        }

        match result {
            Ok(bytes) => Ok(Bytes::from(bytes)),
            Err((status, reason)) => {
                let reason: Arc<str> = String::from_utf8_lossy(&reason).into();

                let (status, code) = match status {
                    STATUS_REQUEST => (400, "invalid_request"),
                    STATUS_LIMIT => (422, "limit_exceeded"),
                    _ => (422, "invalid_document"),
                };

                if config.log_failures {
                    eprintln!("pressjet: {} refused: {code}", operation.path());
                }

                Err(Failure { status, code, detail: Some(reason) })
            }
        }
    }
}

#[cfg(test)]
mod frame_tests {
    use super::*;

    #[tokio::test]
    async fn detached_work_keeps_its_reservation_and_counts_toward_capacity() {
        let timeout = std::time::Duration::from_secs(5);
        let pool = Pool::new(Arc::new(Config {
            host: "127.0.0.1".into(),
            port: 0,
            authentication: crate::config::Authentication::Disabled { rate_limit: None },
            workers: 1,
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
            isolate_jobs: false,
            cache_bytes: 0,
            cache_ttl: timeout,
            log_failures: false,
            access_log: false,
            metrics_token: None,
            signer: None,
            html_socket: None,
        }))
        .unwrap();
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
