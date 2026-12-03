//! Request counters and durations in the Prometheus text format, served at `/metrics` when a
//! metrics token is configured.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Mutex;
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

#[derive(Default)]
pub struct Metrics {
    totals: Mutex<Totals>,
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

        text
    }
}
