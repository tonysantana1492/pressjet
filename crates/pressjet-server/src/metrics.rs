//! Request counters and durations in the Prometheus text format, served at `/metrics` when a
//! metrics token is configured.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use pressjet_engine::Operation;

use crate::keys::operation_name;
use crate::listener::Cuts;
use crate::pool::Status;

#[derive(Default)]
struct Totals {
    /// Requests by operation and status code.
    requests: BTreeMap<(&'static str, u16), u64>,
    /// Seconds spent on successful requests, and how many, by operation.
    seconds: BTreeMap<&'static str, (f64, u64)>,
}

/// What the durable-job queue holds, read from the jobs database every few seconds by the
/// process that claims jobs, and how many claims that process made. Project class is the only
/// label on claims: `large` for a project with many jobs waiting, never a project id.
#[derive(Default)]
pub struct Queue {
    /// Set once the queue is being read; until then nothing about it is printed.
    watched: AtomicBool,
    state: Mutex<QueueState>,
    small: AtomicU64,
    large: AtomicU64,
    /// Reads of the queue that failed.
    failures: AtomicU64,
}

#[derive(Default)]
struct QueueState {
    /// Jobs ready to be claimed, by operation.
    depth: BTreeMap<String, i64>,
    /// Seconds the oldest ready job has waited.
    oldest: f64,
}

impl Queue {
    pub fn watch(&self) {
        self.watched.store(true, Ordering::Relaxed);
    }

    pub fn set(&self, depth: BTreeMap<String, i64>, oldest: f64) {
        *self.state.lock().expect("queue") = QueueState { depth, oldest };
    }

    /// A read of the queue failed: what was read before no longer describes it.
    pub fn failed(&self) {
        self.failures.fetch_add(1, Ordering::Relaxed);
        *self.state.lock().expect("queue") = QueueState::default();
    }

    pub fn claimed(&self, large: bool) {
        let counter = if large { &self.large } else { &self.small };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    fn render(&self, text: &mut String) {
        if !self.watched.load(Ordering::Relaxed) {
            return;
        }
        let state = self.state.lock().expect("queue");

        let _ = writeln!(
            text,
            "# HELP pressjet_queue_depth Durable jobs ready to be claimed, by operation.\n\
             # TYPE pressjet_queue_depth gauge"
        );
        for operation in ["html", "template", "merge", "generate"] {
            let depth = state.depth.get(operation).copied().unwrap_or(0);
            let _ = writeln!(text, "pressjet_queue_depth{{operation=\"{operation}\"}} {depth}");
        }
        let _ = writeln!(
            text,
            "# HELP pressjet_queue_oldest_seconds Seconds the oldest ready durable job has \
             waited.\n# TYPE pressjet_queue_oldest_seconds gauge\npressjet_queue_oldest_seconds {}",
            state.oldest
        );
        let _ = writeln!(
            text,
            "# HELP pressjet_queue_read_failures_total Reads of the queue's size that failed; \
             the gauges are zero after one.\n# TYPE pressjet_queue_read_failures_total counter\n\
             pressjet_queue_read_failures_total {}",
            self.failures.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            text,
            "# HELP pressjet_queue_claims_total Durable jobs claimed, by the size of their \
             project's queue.\n# TYPE pressjet_queue_claims_total counter"
        );
        for (class, counter) in [("small", &self.small), ("large", &self.large)] {
            let _ = writeln!(
                text,
                "pressjet_queue_claims_total{{project_class=\"{class}\"}} {}",
                counter.load(Ordering::Relaxed)
            );
        }
    }
}

#[derive(Default)]
pub struct Metrics {
    totals: Mutex<Totals>,
    pub queue: Arc<Queue>,
}

impl Metrics {
    pub fn record(&self, operation: Operation, status: u16, elapsed: Duration) {
        let name = operation_name(operation);
        let mut totals = self.totals.lock().expect("metrics");

        *totals.requests.entry((name, status)).or_default() += 1;

        if status == 200 {
            let entry = totals.seconds.entry(name).or_default();

            entry.0 += elapsed.as_secs_f64();
            entry.1 += 1;
        }
    }

    pub fn render(&self, pool: &Status, admitted: usize, cuts: &Cuts) -> String {
        let totals = self.totals.lock().expect("metrics");
        let mut text = String::new();

        let _ = writeln!(text, "# HELP pressjet_requests_total Requests by operation and status.");
        let _ = writeln!(text, "# TYPE pressjet_requests_total counter");

        for ((operation, status), count) in &totals.requests {
            let _ = writeln!(
                text,
                "pressjet_requests_total{{operation=\"{operation}\",status=\"{status}\"}} {count}"
            );
        }

        let _ =
            writeln!(text, "# HELP pressjet_request_seconds Time spent on successful requests.");
        let _ = writeln!(text, "# TYPE pressjet_request_seconds summary");

        for (operation, (seconds, count)) in &totals.seconds {
            let _ = writeln!(
                text,
                "pressjet_request_seconds_sum{{operation=\"{operation}\"}} {seconds}"
            );
            let _ = writeln!(
                text,
                "pressjet_request_seconds_count{{operation=\"{operation}\"}} {count}"
            );
        }

        let gauges = [
            ("pressjet_workers", "Worker processes.", pool.workers as f64),
            ("pressjet_jobs_active", "Jobs running on a worker.", pool.active as f64),
            ("pressjet_jobs_queued", "Jobs waiting for a worker.", pool.queued as f64),
            ("pressjet_requests_admitted", "Requests admitted and not finished.", admitted as f64),
            ("pressjet_cache_bytes", "Bytes held by the result cache.", pool.cache_bytes as f64),
        ];

        for (name, help, value) in gauges {
            let _ = writeln!(text, "# HELP {name} {help}\n# TYPE {name} gauge\n{name} {value}");
        }

        let counters = [
            ("pressjet_jobs_completed_total", "Jobs finished by a worker.", pool.completed),
            ("pressjet_cache_hits_total", "Requests answered from the cache.", pool.cache_hits),
        ];

        for (name, help, value) in counters {
            let _ = writeln!(text, "# HELP {name} {help}\n# TYPE {name} counter\n{name} {value}");
        }

        let _ = writeln!(
            text,
            "# HELP pressjet_responses_cut_total Answers closed because the client took them too \
             slowly.\n# TYPE pressjet_responses_cut_total counter"
        );

        for (reason, count) in cuts.by_reason() {
            let _ = writeln!(text, "pressjet_responses_cut_total{{reason=\"{reason}\"}} {count}");
        }

        self.queue.render(&mut text);

        text
    }
}
