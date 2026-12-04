//! Line breaking: where each line of a shaped text ends.
//!
//! A breaker walks the glyphs of a text from the start of a line and reports where the line
//! ends. The greedy breaker fills each line as far as the width allows; the optimal breaker
//! chooses the ends of a whole paragraph together, and balances short texts.

pub(super) mod greedy;
pub(super) mod optimal;

/// A place where a line may end: after glyph `glyph`, always or only when the line is full.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Opportunity {
    pub(crate) glyph: usize,
    pub(crate) mandatory: bool,
    pub(crate) hyphen: bool,
}

/// The end of one line a breaker chose.
#[derive(Clone, Copy, Debug)]
pub(super) struct Chosen {
    /// The glyph index the next line starts at.
    pub(super) end: usize,
    /// The width of the line's inked glyphs.
    pub(super) inked: f32,
    /// The line ends inside a word wider than the line.
    pub(super) broken_word: bool,
    /// The line ends at a soft hyphen, which is drawn.
    pub(super) hyphen: bool,
}
