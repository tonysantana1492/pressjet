//! Records what an inspected render did: how long each phase took, which fonts it used, and why
//! each page broke where it did; `report` turns that and the laid-out pages into the report. The
//! recorder is thread-local and off unless [`record`] is running, so an ordinary render pays one
//! flag check per span and its output does not change.

use std::cell::{Cell, RefCell};
use std::time::Instant;

mod report;
#[cfg(test)]
mod tests;

pub(crate) use report::assemble;
pub use report::{HtmlSources, InspectOptions, Inspected};

/// A stage of a render, in the order a render runs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Phase {
    // The HTML compiler measures these itself and hands them over in `HtmlSources`.
    #[allow(dead_code)]
    HtmlParse,
    #[allow(dead_code)]
    Css,
    #[allow(dead_code)]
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

/// Where a font face the render used came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontSource {
    /// Compiled into the engine.
    BuiltIn,
    /// Installed by the deployment with `install_fonts`.
    Installed,
    /// Sent with the request, or from the caller's font catalog.
    Request,
}

/// A font face the render set text in.
#[derive(Clone, Debug, PartialEq)]
pub struct FontUse {
    pub family: String,
    pub weight: f32,
    pub italic: bool,
    pub source: FontSource,
}

/// What pagination did with a node at a page break.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    /// The node moved on to the next page whole.
    Moved,
    /// Part of the node stays and the rest moves on.
    Split,
    /// The node stays although it does not fit.
    Overflowed,
    /// A rule left no cut point, so pagination set it aside for this page.
    Relaxed,
}

impl Decision {
    /// The name the report gives the decision.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Decision::Moved => "moved",
            Decision::Split => "split",
            Decision::Overflowed => "overflowed",
            Decision::Relaxed => "relaxed",
        }
    }
}

/// Why pagination decided what it did at a page break. Each reason belongs to one decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    /// The node has `break: true`.
    ForcedBreak,
    /// The node has `wrap: false` and does not fit.
    Unsplittable,
    /// The node has `keepTogether` and fits an empty page.
    KeepTogether,
    /// A `keepWithNext` chain moved on with the node it keeps with.
    KeepWithNext,
    /// Cutting the row would leave a cell's content on each page.
    RowKeptWhole,
    /// The cut keeps nothing of the node on this page.
    NothingLeftHere,
    /// Some lines of the text stay.
    TextLines,
    /// Some children of the view stay.
    ViewChildren,
    /// A child of the node starts a new page with `break: true`.
    BreakInside,
    /// The node has `wrap: false` and is taller than the content area.
    TallerThanPage,
    /// Nothing of the node fits, and nothing else flows on the page to make room.
    NoRoomToMove,
    /// A `keepWithNext` chain is taller than the content area or starts the page.
    KeepWithNextChainTooTall,
    /// `orphans` or `widows` left no cut point on an otherwise empty page.
    OrphansWidows,
}

impl Reason {
    /// The name the report gives the reason.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Reason::ForcedBreak => "forced_break",
            Reason::Unsplittable => "unsplittable",
            Reason::KeepTogether => "keep_together",
            Reason::KeepWithNext => "keep_with_next",
            Reason::RowKeptWhole => "row_kept_whole",
            Reason::NothingLeftHere => "nothing_left_here",
            Reason::TextLines => "text_lines",
            Reason::ViewChildren => "view_children",
            Reason::BreakInside => "break_inside",
            Reason::TallerThanPage => "taller_than_page",
            Reason::NoRoomToMove => "no_room_to_move",
            Reason::KeepWithNextChainTooTall => "keep_with_next_chain_too_tall",
            Reason::OrphansWidows => "orphans_widows",
        }
    }

    pub(crate) fn decision(self) -> Decision {
        match self {
            Reason::ForcedBreak
            | Reason::Unsplittable
            | Reason::KeepTogether
            | Reason::KeepWithNext
            | Reason::RowKeptWhole
            | Reason::NothingLeftHere => Decision::Moved,
            Reason::TextLines | Reason::ViewChildren | Reason::BreakInside => Decision::Split,
            Reason::TallerThanPage | Reason::NoRoomToMove => Decision::Overflowed,
            Reason::KeepWithNextChainTooTall | Reason::OrphansWidows => Decision::Relaxed,
        }
    }
}

/// One decision pagination made at a page break.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BreakEntry {
    /// The page the break ends, numbered from 1.
    pub page: usize,
    pub id: u32,
    pub decision: Decision,
    pub reason: Reason,
    /// Points from the top of the node to the cut.
    pub remaining: f32,
    /// The height of the node, or of the `keepWithNext` chain.
    pub needed: f32,
    /// For text: the lines that stay, the lines that move on, and the rules in effect.
    pub kept_lines: Option<usize>,
    pub moved_lines: Option<usize>,
    pub orphans: Option<usize>,
    pub widows: Option<usize>,
}

/// Everything an inspected render recorded.
#[derive(Clone, Debug, Default)]
pub(crate) struct Recording {
    /// Exclusive milliseconds per phase, in render order. Phases that never ran are absent.
    pub phases: Vec<(Phase, f64)>,
    /// Wall-clock milliseconds of the whole recorded call.
    pub total_ms: f64,
    /// Each face shaping chose, once, in the order first used.
    pub fonts: Vec<FontUse>,
    /// Each page break decision, in the order pagination made them.
    pub breaks: Vec<BreakEntry>,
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
    /// The page pagination is deciding the end of.
    page: usize,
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

/// Records that text was set in a face, once per face. Callers check [`is_on`] first.
pub(crate) fn note_font(family: &str, weight: f32, italic: bool, source: FontSource) {
    STATE.with_borrow_mut(|state| {
        let known = state.fonts.iter().any(|font| {
            font.family == family
                && font.weight == weight
                && font.italic == italic
                && font.source == source
        });

        if !known {
            state.fonts.push(FontUse { family: family.to_owned(), weight, italic, source });
        }
    });
}

/// Sets the page whose end the next break decisions belong to. Callers check [`is_on`] first.
pub(crate) fn set_page(page: usize) {
    STATE.with_borrow_mut(|state| state.page = page);
}

/// Records a break decision on the current page. Callers check [`is_on`] first.
pub(crate) fn note_break(mut entry: BreakEntry) {
    STATE.with_borrow_mut(|state| {
        entry.page = state.page;
        state.breaks.push(entry);
    });
}

/// Switches the recorder on for `work` and off again when it returns or unwinds. A nested call is
/// a programming error: in release builds it runs `work` and returns an empty `Recording`, while
/// the outer call keeps recording. A panic caught inside `work` leaves the span accounting
/// undefined.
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

    let recording = Recording { phases, total_ms, fonts: state.fonts, breaks: state.breaks };

    (result, recording)
}
