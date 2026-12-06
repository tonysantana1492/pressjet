//! Monthly quotas and usage counters, kept in memory and written to the database in batches.
//!
//! The render path does one in-memory addition under a mutex: it reserves an operation before the
//! render, and commits it (or gives it back) after. A background task writes the unwritten usage
//! every second. An organization's counter for the month is read from the database whenever one of
//! its keys is loaded (at most every five seconds), plus what this process has counted since, so
//! replicas see one another's usage within a few seconds; across replicas the limit may therefore
//! be exceeded by about a refresh interval of traffic. The month resets at 00:00 UTC on the 1st.

use std::collections::HashMap;
use std::sync::Mutex;

use time::{Date, Month, OffsetDateTime};

/// A calendar day as `YYYY-MM-DD`.
pub fn show(day: Date) -> String {
    format!("{:04}-{:02}-{:02}", day.year(), u8::from(day.month()), day.day())
}

/// A day written `YYYY-MM-DD`.
pub fn parse_day(text: &str) -> Option<Date> {
    let bytes = text.as_bytes();

    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }

    let number = |range: std::ops::Range<usize>| -> Option<u32> {
        let digits = &text[range];
        digits.bytes().all(|byte| byte.is_ascii_digit()).then(|| digits.parse().ok())?
    };
    let month = Month::try_from(u8::try_from(number(5..7)?).ok()?).ok()?;

    Date::from_calendar_date(
        i32::try_from(number(0..4)?).ok()?,
        month,
        u8::try_from(number(8..10)?).ok()?,
    )
    .ok()
}

pub fn today() -> Date {
    OffsetDateTime::now_utc().date()
}

/// The month of a day as `YYYYMM`.
pub fn month_of(day: Date) -> u32 {
    (day.year() as u32) * 100 + u32::from(u8::from(day.month()))
}

pub fn first_of_month(day: Date) -> Date {
    Date::from_calendar_date(day.year(), day.month(), 1).expect("the first of a month exists")
}

fn first_of_next_month(day: Date) -> Date {
    let (year, month) = match day.month() {
        Month::December => (day.year() + 1, Month::January),
        month => (day.year(), month.next()),
    };

    Date::from_calendar_date(year, month, 1).unwrap_or(Date::MAX)
}

/// When the month of `day` ends, as an RFC 3339 instant.
pub fn resets_at(day: Date) -> String {
    format!("{}T00:00:00Z", show(first_of_next_month(day)))
}

/// Why an operation is refused: the month's limit is used up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub limit: u64,
    pub used: u64,
    pub resets_at: String,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Counts {
    pub operations: u64,
    pub pages: u64,
    pub bytes: u64,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Slot {
    pub project: String,
    pub day: Date,
    pub operation: &'static str,
}

/// An organization's counter for one month.
#[derive(Default)]
struct Counter {
    /// The monthly operations of its plan; `None` for no limit.
    limit: Option<u64>,
    month: u32,
    /// What the database held when the counter was loaded.
    base: u64,
    /// What this process counted since, whether written yet or not.
    added: u64,
    /// The part of `added` not yet written.
    unwritten: u64,
    /// Operations reserved by requests still rendering.
    reserved: u64,
}

impl Counter {
    /// Starts a new month when the clock has moved into one.
    fn roll(&mut self, month: u32) {
        if self.month != month {
            *self = Counter { limit: self.limit, month, ..Counter::default() };
        }
    }

    fn used(&self) -> u64 {
        self.base.saturating_add(self.added)
    }
}

#[derive(Default)]
struct Inner {
    pending: HashMap<Slot, Counts>,
    orgs: HashMap<String, Counter>,
    /// The organization of each project seen, so a finished job is counted against it.
    org_of: HashMap<String, String>,
    /// Operations that could not be kept for the usage report because too many were waiting to
    /// be written (they still counted against the quota).
    unrecorded: u64,
}

/// The most (project, day, operation) counters waiting to be written.
const MAXIMUM_PENDING: usize = 1_000_000;
/// The most projects whose organization is remembered.
const MAXIMUM_PROJECTS: usize = 100_000;

pub struct Ledger {
    inner: Mutex<Inner>,
    maximum_pending: usize,
}

impl Default for Ledger {
    fn default() -> Ledger {
        Ledger { inner: Mutex::default(), maximum_pending: MAXIMUM_PENDING }
    }
}

impl Ledger {
    /// Records the limit of an organization's plan and what the database says it has used this
    /// month, when one of its keys is loaded.
    pub fn load(&self, org: &str, project: &str, limit: Option<u64>, month: u32, used: u64) {
        let mut guard = self.inner.lock().expect("usage ledger");
        let inner = &mut *guard;
        let state = inner.orgs.entry(org.to_owned()).or_default();

        state.roll(month);
        state.limit = limit;
        state.base = used;
        state.added = state.unwritten;

        if inner.org_of.len() < MAXIMUM_PROJECTS || inner.org_of.contains_key(project) {
            inner.org_of.insert(project.to_owned(), org.to_owned());
        }
    }

    fn refusal(state: &Counter, day: Date) -> Option<Refusal> {
        let limit = state.limit?;

        (state.used().saturating_add(state.reserved) >= limit).then(|| Refusal {
            limit,
            used: state.used(),
            resets_at: resets_at(day),
        })
    }

    /// Takes one operation of the month for a request about to render.
    pub fn reserve(&self, org: &str, day: Date) -> Result<(), Refusal> {
        let mut guard = self.inner.lock().expect("usage ledger");
        let inner = &mut *guard;
        let Some(state) = inner.orgs.get_mut(org) else { return Ok(()) };

        state.roll(month_of(day));

        if let Some(refusal) = Self::refusal(state, day) {
            return Err(refusal);
        }

        state.reserved += 1;

        Ok(())
    }

    /// Whether `records` more operations fit in the month, for a batch about to be queued.
    pub fn has_room(&self, org: &str, day: Date, records: u64) -> Result<(), Refusal> {
        let mut guard = self.inner.lock().expect("usage ledger");
        let inner = &mut *guard;
        let Some(state) = inner.orgs.get_mut(org) else { return Ok(()) };

        state.roll(month_of(day));

        match state.limit {
            Some(limit)
                if state.used().saturating_add(state.reserved).saturating_add(records) > limit =>
            {
                Err(Refusal { limit, used: state.used(), resets_at: resets_at(day) })
            }
            _ => Ok(()),
        }
    }

    /// Gives back a reservation whose render did not succeed.
    pub fn release(&self, org: &str, month: u32) {
        let mut guard = self.inner.lock().expect("usage ledger");
        let inner = &mut *guard;

        if let Some(state) = inner.orgs.get_mut(org)
            && state.month == month
        {
            state.reserved = state.reserved.saturating_sub(1);
        }
    }

    /// Counts one succeeded operation for a project, turning a reservation into usage when it
    /// holds one.
    pub fn commit(
        &self,
        project: &str,
        org: Option<&str>,
        reserved_month: Option<u32>,
        operation: &'static str,
        pages: u64,
        bytes: u64,
    ) {
        let day = today();
        let mut guard = self.inner.lock().expect("usage ledger");
        let inner = &mut *guard;
        let org = org.map(str::to_owned).or_else(|| inner.org_of.get(project).cloned());

        if let Some(state) = org.as_deref().and_then(|org| inner.orgs.get_mut(org)) {
            if reserved_month == Some(state.month) {
                state.reserved = state.reserved.saturating_sub(1);
            }

            state.roll(month_of(day));
            state.added += 1;
            state.unwritten += 1;
        }

        let slot = Slot { project: project.to_owned(), day, operation };

        if inner.pending.len() < self.maximum_pending || inner.pending.contains_key(&slot) {
            let counts = inner.pending.entry(slot).or_default();

            counts.operations += 1;
            counts.pages += pages;
            counts.bytes += bytes;
        } else {
            inner.unrecorded += 1;

            if inner.unrecorded.is_power_of_two() {
                eprintln!(
                    "PressJet usage: {} operations not recorded in the usage report, too much \
                     is waiting to be written",
                    inner.unrecorded
                );
            }
        }
    }

    /// Operations counted against a quota but left out of the usage report since the start.
    #[cfg(test)]
    pub fn unrecorded(&self) -> u64 {
        self.inner.lock().expect("usage ledger").unrecorded
    }

    /// Adds pages to an operation already counted, when they were counted afterwards.
    pub fn add_pages(&self, project: &str, operation: &'static str, pages: u64) {
        let slot = Slot { project: project.to_owned(), day: today(), operation };
        let mut inner = self.inner.lock().expect("usage ledger");

        // A slot already written and removed is made again with no operation: the report adds.
        if inner.pending.len() < self.maximum_pending || inner.pending.contains_key(&slot) {
            inner.pending.entry(slot).or_default().pages += pages;
        }
    }

    /// What is waiting to be written, without taking it away.
    pub fn snapshot(&self) -> Vec<(Slot, Counts)> {
        let inner = self.inner.lock().expect("usage ledger");

        inner.pending.iter().map(|(slot, counts)| (slot.clone(), *counts)).collect()
    }

    /// Removes what a successful write recorded.
    pub fn written(&self, written: &[(Slot, Counts)]) {
        let mut guard = self.inner.lock().expect("usage ledger");
        let inner = &mut *guard;

        for (slot, counts) in written {
            if let Some(waiting) = inner.pending.get_mut(slot) {
                waiting.operations = waiting.operations.saturating_sub(counts.operations);
                waiting.pages = waiting.pages.saturating_sub(counts.pages);
                waiting.bytes = waiting.bytes.saturating_sub(counts.bytes);

                if *waiting == Counts::default() {
                    inner.pending.remove(slot);
                }
            }

            if let Some(org) = inner.org_of.get(&slot.project).cloned()
                && let Some(state) = inner.orgs.get_mut(&org)
                && state.month == month_of(slot.day)
            {
                state.unwritten = state.unwritten.saturating_sub(counts.operations);
            }
        }
    }

    /// The operations of a project waiting to be written, by day and operation (for a usage report
    /// that must include them).
    #[cfg(test)]
    pub fn waiting(&self) -> usize {
        self.inner.lock().expect("usage ledger").pending.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Date {
        parse_day(text).expect("a day")
    }

    #[test]
    fn days_round_trip_and_bad_ones_are_refused() {
        assert_eq!(show(day("2026-12-06")), "2026-12-06");
        assert!(parse_day("2026-13-01").is_none());
        assert!(parse_day("2026-02-30").is_none());
        assert!(parse_day("2026-1-01").is_none());
        assert!(parse_day("26-12-0612").is_none());
        assert!(parse_day("+026-12-06").is_none());
    }

    #[test]
    fn a_month_resets_at_midnight_on_the_first() {
        assert_eq!(resets_at(day("2026-12-31")), "2027-01-01T00:00:00Z");
        assert_eq!(resets_at(day("2026-02-10")), "2026-03-01T00:00:00Z");
        assert_eq!(month_of(day("2026-12-31")), 202612);
    }

    #[test]
    fn the_sixth_operation_of_five_is_refused_and_a_failure_is_not_counted() {
        let ledger = Ledger::default();
        let today = today();
        let month = month_of(today);

        ledger.load("org", "project", Some(5), month, 0);

        for _ in 0..5 {
            ledger.reserve("org", today).expect("room");
            ledger.commit("project", Some("org"), Some(month), "generate", 2, 100);
        }

        let refusal = ledger.reserve("org", today).expect_err("the limit");

        assert_eq!((refusal.limit, refusal.used), (5, 5));

        // A reservation given back leaves room.
        let ledger = Ledger::default();

        ledger.load("org", "project", Some(1), month, 0);
        ledger.reserve("org", today).expect("room");
        assert!(ledger.reserve("org", today).is_err());
        ledger.release("org", month);
        assert!(ledger.reserve("org", today).is_ok());
    }

    #[test]
    fn written_usage_stays_counted_and_a_reload_adds_what_is_unwritten() {
        let ledger = Ledger::default();
        let today = today();
        let month = month_of(today);

        ledger.load("org", "project", Some(10), month, 3);
        ledger.commit("project", Some("org"), None, "generate", 1, 10);
        ledger.commit("project", Some("org"), None, "generate", 1, 10);

        let batch = ledger.snapshot();

        assert_eq!(batch[0].1, Counts { operations: 2, pages: 2, bytes: 20 });

        ledger.written(&batch);
        assert_eq!(ledger.waiting(), 0);
        // Written operations are in the database now: the reload reads them there.
        ledger.load("org", "project", Some(10), month, 5);
        ledger.commit("project", Some("org"), None, "generate", 1, 10);
        assert!(ledger.has_room("org", today, 4).is_ok());
        assert!(ledger.has_room("org", today, 5).is_err());
    }

    #[test]
    fn usage_beyond_what_can_wait_is_counted_for_the_quota_and_in_a_tally() {
        let ledger = Ledger { maximum_pending: 2, ..Ledger::default() };
        let today = today();
        let month = month_of(today);

        ledger.load("org", "project", Some(10), month, 0);

        for operation in ["generate", "html", "check", "preview"] {
            ledger.commit("project", Some("org"), None, operation, 1, 10);
        }

        // Two operations have no row waiting, but all four count against the month.
        assert_eq!((ledger.waiting(), ledger.unrecorded()), (2, 2));
        assert!(ledger.has_room("org", today, 6).is_ok());
        assert!(ledger.has_room("org", today, 7).is_err());
    }

    #[test]
    fn pages_counted_afterwards_join_the_operation() {
        let ledger = Ledger::default();

        ledger.load("org", "project", Some(10), month_of(today()), 0);
        ledger.commit("project", Some("org"), None, "generate", 0, 10);
        ledger.add_pages("project", "generate", 3);

        let batch = ledger.snapshot();

        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].1, Counts { operations: 1, pages: 3, bytes: 10 });
    }

    #[test]
    fn an_organization_without_a_limit_is_never_refused() {
        let ledger = Ledger::default();

        ledger.load("org", "project", None, month_of(today()), 1_000_000);
        assert!(ledger.reserve("org", today()).is_ok());
        assert!(ledger.has_room("org", today(), u64::MAX / 2).is_ok());
    }
}
