//! Records what an inspected render did: how long each phase took, and later the box tree,
//! fonts and page breaks. The recorder is thread-local and off unless [`record`] is running, so
//! an ordinary render pays one flag check per span and its output does not change.

use std::cell::{Cell, RefCell};
use std::time::Instant;

#[cfg(test)]
mod tests;

/// A stage of a render, in the order a render runs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Phase {
    HtmlParse,
    Css,
    HtmlBuild,
    Fonts,
    Images,
    Build,
    Layout,
    Pagination,
    Paint,
}

impl Phase {
    /// The name the report gives the phase.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Phase::HtmlParse => "htmlParse",
            Phase::Css => "css",
            Phase::HtmlBuild => "htmlBuild",
            Phase::Fonts => "fonts",
            Phase::Images => "images",
            Phase::Build => "build",
            Phase::Layout => "layout",
            Phase::Pagination => "pagination",
            Phase::Paint => "paint",
        }
    }
}

/// A font face the render used. Task 2 adds its fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FontUse {}

/// One page break and the reason for it. Task 3 adds its fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct BreakEntry {}

/// Everything an inspected render recorded.
#[derive(Clone, Debug, Default)]
pub(crate) struct Recording {
    /// Exclusive milliseconds per phase, in render order. Phases that never ran are absent.
    pub phases: Vec<(Phase, f64)>,
    /// Wall-clock milliseconds of the whole recorded call.
    pub total_ms: f64,
    pub fonts: Vec<FontUse>,
    pub breaks: Vec<BreakEntry>,
    /// Repeated nodes as (page, node id).
    pub repeated: Vec<(usize, u32)>,
}

struct Frame {
    phase: Phase,
    start: Instant,
    /// Milliseconds spent in spans nested inside this one.
    children_ms: f64,
}

#[derive(Default)]
struct State {
    stack: Vec<Frame>,
    totals: Vec<(Phase, f64)>,
    fonts: Vec<FontUse>,
    breaks: Vec<BreakEntry>,
    repeated: Vec<(usize, u32)>,
}

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Whether an inspected render is running on this thread.
pub(crate) fn is_on() -> bool {
    ON.with(Cell::get)
}

/// Runs `work` and charges its time to `phase`, less the time of spans nested inside it. When the
/// recorder is off it just calls `work`: no clock read, no allocation.
pub(crate) fn span<T>(phase: Phase, work: impl FnOnce() -> T) -> T {
    if !is_on() {
        return work();
    }

    STATE.with_borrow_mut(|state| {
        state.stack.push(Frame { phase, start: Instant::now(), children_ms: 0.0 });
    });
    let result = work();
    let ended = Instant::now();

    STATE.with_borrow_mut(|state| {
        let Some(frame) = state.stack.pop() else { return };
        let elapsed = ended.duration_since(frame.start).as_secs_f64() * 1000.0;
        let own = (elapsed - frame.children_ms).max(0.0);

        if let Some(parent) = state.stack.last_mut() {
            parent.children_ms += elapsed;
        }
        match state.totals.iter_mut().find(|(seen, _)| *seen == frame.phase) {
            Some((_, total)) => *total += own,
            None => state.totals.push((frame.phase, own)),
        }
    });

    result
}

/// Switches the recorder on for `work` and off again when it returns or unwinds. A nested call is
/// a programming error; in release builds it records into the outer recording.
pub(crate) fn record<T>(work: impl FnOnce() -> T) -> (T, Recording) {
    debug_assert!(!is_on(), "inspect::record does not nest");
    if is_on() {
        return (work(), Recording::default());
    }

    struct Off;
    impl Drop for Off {
        fn drop(&mut self) {
            ON.with(|on| on.set(false));
        }
    }

    STATE.with_borrow_mut(|state| *state = State::default());
    let _off = Off;
    ON.with(|on| on.set(true));
    let started = Instant::now();
    let result = work();
    let total_ms = started.elapsed().as_secs_f64() * 1000.0;
    drop(_off);

    let state = STATE.with_borrow_mut(std::mem::take);
    let mut phases = state.totals;
    phases.sort_by_key(|(phase, _)| *phase);

    let recording = Recording {
        phases,
        total_ms,
        fonts: state.fonts,
        breaks: state.breaks,
        repeated: state.repeated,
    };

    (result, recording)
}
