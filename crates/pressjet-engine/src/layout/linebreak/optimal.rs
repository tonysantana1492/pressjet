//! Total-fit breaking: the line ends of a whole paragraph are chosen together, as Knuth and
//! Plass break paragraphs in TeX, so no line is left much looser than the others. Balanced
//! breaking narrows the measure first fit breaks at until the lines are as even as it can make
//! them.

use std::vec;

use super::{Chosen, Opportunity, greedy};
use crate::layout::text::{Glyph, line_width};

/// The most break opportunities one segment (the text between two mandatory breaks) may hold
/// for total fit; a text with a longer one is broken first fit, so breaking stays linear in its
/// length.
pub(in crate::layout) const MAXIMUM_OPPORTUNITIES: usize = 2_000;

/// How far a justified line's spaces may stretch, as a fraction of their advance (TeX's
/// default for a word space).
const SPACE_STRETCH: f64 = 1.0 / 2.0;
/// The loosest a justified line may be, in multiples of its stretch.
const MAXIMUM_RATIO: f64 = 4.0;
const HYPHEN_PENALTY: f64 = 50.0;
/// Added to the hyphen penalty when the line before also ends hyphenated.
const CONSECUTIVE_HYPHEN_PENALTY: f64 = 3_000.0;

/// The most lines first fit may give for balancing to even them out.
const MAXIMUM_BALANCED_LINES: usize = 10;
/// The halvings of the measure balancing tries: the narrowest one is found to 1/4096 of it.
const BALANCE_STEPS: usize = 12;

/// A place a line of one segment may end, with the best way found to reach it.
struct Node {
    glyph: usize,
    hyphen: bool,
    /// The glyph after the last one the line ending here inks: the trailing whitespace and soft
    /// hyphens are left out, unless the line ends at that soft hyphen.
    inked_end: usize,
    demerits: f64,
    previous: usize,
}

/// Chooses the line ends of the segment (the text up to the next mandatory break, or to the
/// end) that starts at glyph `start`, each line no wider than `limit`, so that the sum of the
/// lines' demerits is least. Spaces only stretch: painting never narrows them, so a line wider
/// than `limit` is never chosen.
///
/// Returns `None` when the segment cannot be broken that way (a word is wider than the line) or
/// holds more than [`MAXIMUM_OPPORTUNITIES`] opportunities; the caller then breaks that segment
/// first fit.
pub(in crate::layout) fn breaks(
    glyphs: &[Glyph],
    breaks: &[Opportunity],
    start: usize,
    limit: f32,
    justified: bool,
) -> Option<Vec<Chosen>> {
    if start >= glyphs.len() {
        return Some(Vec::new());
    }

    let (end, inner) = segment_at(glyphs, breaks, start);
    if inner.len() > MAXIMUM_OPPORTUNITIES {
        return None;
    }

    segment(glyphs, inner, start..end, limit, justified)
}

/// Where the segment starting at glyph `start` ends (the glyph after its mandatory break, or the
/// end of the text) and the opportunities inside it.
fn segment_at<'a>(
    glyphs: &[Glyph],
    breaks: &'a [Opportunity],
    start: usize,
) -> (usize, &'a [Opportunity]) {
    let first = breaks.partition_point(|opportunity| opportunity.glyph <= start);
    let rest = &breaks[first..];

    match rest.iter().position(|opportunity| opportunity.mandatory) {
        Some(mandatory) => (rest[mandatory].glyph, &rest[..mandatory]),
        None => (glyphs.len(), rest),
    }
}

/// Breaks the glyphs of `range`, whose only mandatory break is the one that may end it.
fn segment(
    glyphs: &[Glyph],
    inner: &[Opportunity],
    range: std::ops::Range<usize>,
    limit: f32,
    justified: bool,
) -> Option<Vec<Chosen>> {
    // The advance and the whitespace advance of the glyphs before each glyph of the range.
    let mut advance = Vec::with_capacity(range.len() + 1);
    let mut spaces = Vec::with_capacity(range.len() + 1);
    let (mut total, mut whitespace) = (0.0f64, 0.0f64);
    for glyph in &glyphs[range.clone()] {
        advance.push(total);
        spaces.push(whitespace);
        if !glyph.discretionary {
            total += f64::from(glyph.advance);
        }
        if glyph.whitespace {
            whitespace += f64::from(glyph.advance);
        }
    }
    advance.push(total);
    spaces.push(whitespace);

    let node = |glyph: usize, hyphen: bool| {
        let inked_end = if hyphen {
            glyph
        } else {
            (range.start..glyph)
                .rev()
                .find(|&index| !glyphs[index].hangs() && !glyphs[index].discretionary)
                .map_or(range.start, |last| last + 1)
        };
        Node { glyph, hyphen, inked_end, demerits: f64::INFINITY, previous: 0 }
    };
    let mut nodes = Vec::with_capacity(inner.len() + 2);
    nodes.push(Node { demerits: 0.0, ..node(range.start, false) });
    for opportunity in inner {
        // Opportunities inside one cluster land on the same glyph; keep the first.
        if opportunity.glyph > nodes[nodes.len() - 1].glyph && opportunity.glyph < range.end {
            nodes.push(node(opportunity.glyph, opportunity.hyphen));
        }
    }
    nodes.push(node(range.end, false));

    let limit = f64::from(limit);
    let at = |glyph: usize| glyph - range.start;
    let last = nodes.len() - 1;
    for end in 1..nodes.len() {
        let (line_end, hyphen, inked_end) =
            (nodes[end].glyph, nodes[end].hyphen, nodes[end].inked_end);
        for begin in (0..end).rev() {
            let line_start = nodes[begin].glyph;
            let (natural, stretch) = if inked_end > line_start {
                let hyphen_advance =
                    if hyphen { f64::from(glyphs[line_end - 1].advance) } else { 0.0 };
                (
                    advance[at(inked_end)] - advance[at(line_start)] + hyphen_advance,
                    (spaces[at(inked_end)] - spaces[at(line_start)]) * SPACE_STRETCH,
                )
            } else {
                (0.0, 0.0)
            };
            // An earlier start only widens the line.
            if natural > limit {
                break;
            }
            if !nodes[begin].demerits.is_finite() || hyphen && natural <= 0.0 {
                continue;
            }

            let slack = limit - natural;
            let badness = if end == last {
                0.0
            } else if justified {
                // A line with no space to stretch cannot be justified unless it is full.
                let ratio = if stretch > 0.0 {
                    slack / stretch
                } else if slack > 0.0 {
                    f64::INFINITY
                } else {
                    0.0
                };
                if ratio > MAXIMUM_RATIO {
                    continue;
                }
                100.0 * ratio.powi(3)
            } else {
                100.0 * (slack / limit).powi(2)
            };
            let penalty = match (hyphen, nodes[begin].hyphen) {
                (false, _) => 0.0,
                (true, false) => HYPHEN_PENALTY,
                (true, true) => HYPHEN_PENALTY + CONSECUTIVE_HYPHEN_PENALTY,
            };
            let demerits = nodes[begin].demerits + (1.0 + badness + penalty).powi(2);
            if demerits < nodes[end].demerits {
                nodes[end].demerits = demerits;
                nodes[end].previous = begin;
            }
        }
    }

    if !nodes[last].demerits.is_finite() {
        return None;
    }

    let mut chosen = Vec::new();
    let mut end = last;
    while end > 0 {
        let begin = nodes[end].previous;
        let (line_start, line_end, hyphen) =
            (nodes[begin].glyph, nodes[end].glyph, nodes[end].hyphen);
        chosen.push(Chosen {
            end: line_end,
            inked: line_width(&glyphs[line_start..line_end], hyphen),
            broken_word: false,
            hyphen,
        });
        end = begin;
    }
    chosen.reverse();

    Some(chosen)
}

/// Hands out the lines of total-fit plans one at a time, planning one segment at a time. When
/// the caller starts a line somewhere the plan did not end one (it shortened a line that grew
/// when shaped again), or asks for a line of another width (floats beside the text start or
/// end), it plans the rest of that segment again from there at that width; a segment that
/// cannot be planned is broken first fit.
pub(in crate::layout) struct Planner {
    justified: bool,
    lines: vec::IntoIter<Chosen>,
    /// Where the next planned line starts.
    planned_start: Option<usize>,
    /// The width the plan was made for.
    planned_limit: f32,
    /// The end of the segment being broken first fit, before which nothing is planned.
    first_fit_until: usize,
}

impl Planner {
    pub(in crate::layout) fn new(justified: bool) -> Planner {
        Planner {
            justified,
            lines: Vec::new().into_iter(),
            planned_start: None,
            planned_limit: f32::NAN,
            first_fit_until: 0,
        }
    }

    /// The line starting at glyph `start`, keeping `next_break` as [`greedy::next`] does.
    pub(in crate::layout) fn next(
        &mut self,
        glyphs: &[Glyph],
        opportunities: &[Opportunity],
        start: usize,
        limit: f32,
        next_break: &mut usize,
    ) -> Chosen {
        let planning = start >= self.first_fit_until;
        if planning
            && (self.planned_start != Some(start)
                || self.lines.len() == 0
                || limit.to_bits() != self.planned_limit.to_bits())
        {
            self.planned_limit = limit;
            match breaks(glyphs, opportunities, start, limit, self.justified) {
                Some(lines) => self.lines = lines.into_iter(),
                None => {
                    self.lines = Vec::new().into_iter();
                    self.first_fit_until = segment_at(glyphs, opportunities, start).0;
                }
            }
        }
        if start >= self.first_fit_until
            && let Some(line) = self.lines.next()
        {
            self.planned_start = Some(line.end);
            *next_break =
                opportunities.partition_point(|opportunity| opportunity.glyph <= line.end);
            return line;
        }

        greedy::next(glyphs, opportunities, start, limit, next_break)
    }
}

/// The narrowest limit, no wider than `limit`, at which first fit breaks the text into as many
/// lines as at `limit` without breaking inside a word; `limit` itself when that is one line,
/// more than [`MAXIMUM_BALANCED_LINES`], or first fit already breaks inside a word.
pub(in crate::layout) fn balanced(glyphs: &[Glyph], breaks: &[Opportunity], limit: f32) -> f32 {
    let lines = first_fit_lines(glyphs, breaks, limit, MAXIMUM_BALANCED_LINES);
    if !(2..=MAXIMUM_BALANCED_LINES).contains(&lines) {
        return limit;
    }

    let (mut narrow, mut wide) = (0.0, limit);
    for _ in 0..BALANCE_STEPS {
        let middle = (narrow + wide) / 2.0;
        if first_fit_lines(glyphs, breaks, middle, lines) <= lines {
            wide = middle;
        } else {
            narrow = middle;
        }
    }

    wide
}

/// The lines first fit breaks the text into at `limit`, counted up to one more than `most`.
/// Breaking inside a word counts as more than `most`: below the width of its widest word, first
/// fit can split a word without adding a line, so the count alone would settle there.
fn first_fit_lines(glyphs: &[Glyph], breaks: &[Opportunity], limit: f32, most: usize) -> usize {
    let (mut lines, mut start, mut next_break) = (0, 0, 0);
    while start < glyphs.len() && lines <= most {
        let line = greedy::next(glyphs, breaks, start, limit, &mut next_break);
        if line.broken_word {
            return most + 1;
        }
        start = line.end;
        lines += 1;
    }

    lines
}

#[cfg(test)]
mod tests {
    use crate::layout::style::{TextAlign, TextWrap};
    use crate::layout::text::tests::shaped;
    use crate::layout::text::{Line, Shaped};

    fn widths(paragraph: &Shaped, wrap: TextWrap, width: f32) -> Vec<f32> {
        paragraph
            .lines_wrapped(width, TextAlign::Left, wrap, &[], 0.0)
            .iter()
            .map(|line| line.width)
            .collect()
    }

    #[test]
    fn pretty_avoids_the_loose_line_first_fit_leaves() {
        // First fit puts "a" alone at the end of line one and leaves line two short.
        let paragraph = shaped("at a day out a to load at freight");
        let greedy = paragraph.lines(60.0, TextAlign::Justify);
        let pretty = paragraph.lines_wrapped(60.0, TextAlign::Justify, TextWrap::Pretty, &[], 0.0);
        let worst = |lines: &[Line]| {
            lines[..lines.len() - 1].iter().map(|line| line.space_stretch).fold(0.0, f32::max)
        };
        assert!(worst(&pretty) < worst(&greedy));
        assert!(pretty.iter().all(|line| line.width <= 60.01));
    }

    #[test]
    fn pretty_matches_first_fit_when_first_fit_is_already_optimal() {
        let paragraph = shaped("one two three");
        assert_eq!(
            widths(&paragraph, TextWrap::Pretty, 500.0),
            widths(&paragraph, TextWrap::Wrap, 500.0)
        );
    }

    #[test]
    fn a_word_wider_than_the_line_is_still_split() {
        let lines = shaped("Pneumonoultramicroscopic").lines_wrapped(
            30.0,
            TextAlign::Left,
            TextWrap::Pretty,
            &[],
            0.0,
        );
        assert!(lines.len() > 1 && lines[0].broken_word);
    }

    #[test]
    fn a_huge_paragraph_falls_back_to_first_fit() {
        let text = "word ".repeat(12_000);
        let paragraph = shaped(&text);
        assert_eq!(
            widths(&paragraph, TextWrap::Pretty, 200.0),
            widths(&paragraph, TextWrap::Wrap, 200.0)
        );
    }

    #[test]
    fn pretty_avoids_hyphenating_two_lines_in_a_row() {
        let paragraph = shaped(
            "con\u{ad}sign\u{ad}ment de\u{ad}liv\u{ad}ery in\u{ad}voice car\u{ad}ri\u{ad}er \
             pal\u{ad}let ship\u{ad}ment con\u{ad}tain\u{ad}er",
        );
        let consecutive = |lines: &[Line]| {
            lines.windows(2).filter(|pair| pair[0].hyphen && pair[1].hyphen).count()
        };
        let pretty = paragraph.lines_wrapped(82.0, TextAlign::Left, TextWrap::Pretty, &[], 0.0);
        assert!(consecutive(&paragraph.lines(82.0, TextAlign::Left)) > 0);
        assert_eq!(consecutive(&pretty), 0);
        assert!(pretty.iter().all(|line| line.width <= 82.01));
    }

    #[test]
    fn an_unplannable_paragraph_leaves_the_others_pretty() {
        let first = "at a day out a to load at freight";
        let alone =
            shaped(first).lines_wrapped(60.0, TextAlign::Justify, TextWrap::Pretty, &[], 0.0);
        let both = shaped(&format!("{first}\nPneumonoultramicroscopic")).lines_wrapped(
            60.0,
            TextAlign::Justify,
            TextWrap::Pretty,
            &[],
            0.0,
        );
        let greedy = shaped(first).lines(60.0, TextAlign::Justify);
        let shape = |lines: &[Line]| {
            lines.iter().map(|line| (line.width, line.space_stretch)).collect::<Vec<_>>()
        };
        assert_ne!(shape(&alone), shape(&greedy));
        assert_eq!(shape(&both[..alone.len()]), shape(&alone));
        assert!(both[alone.len()].broken_word);
    }

    #[test]
    fn balance_never_breaks_inside_a_word_that_fits() {
        let word =
            shaped("Pneumonoultramicroscopic").lines(f32::INFINITY, TextAlign::Left)[0].width;
        let paragraph = shaped("Pneumonoultramicroscopic is");
        let width = word + 2.0;
        assert!(paragraph.lines(width, TextAlign::Left).iter().all(|line| !line.broken_word));
        let balanced = paragraph.lines_wrapped(width, TextAlign::Left, TextWrap::Balance, &[], 0.0);
        assert!(balanced.iter().all(|line| !line.broken_word));
    }

    #[test]
    fn balance_evens_a_two_line_heading() {
        let lines = shaped("Statement of account for the fourth quarter of the year")
            .lines_wrapped(200.0, TextAlign::Left, TextWrap::Balance, &[], 0.0);
        assert!((lines[0].width - lines[1].width).abs() < 0.25 * 200.0);
    }
}
