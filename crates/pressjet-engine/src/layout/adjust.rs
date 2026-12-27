//! What one Taffy pass cannot say, and the pass after it is told from the frames the first gave.
//!
//! - **A text that goes on from a box beside it.** Taffy has no inline layout: a line of text and
//!   boxes is a wrapping row, whose text moves below the box whole when it does not fit beside
//!   it. In a row with `continueText` such a text starts in the room beside the item before it,
//!   and its other lines at the row's edge, as in a browser: its box reaches back under what is
//!   before it on the line ([`Follows`]), and its first line is indented by as much.
//! - **An image limited by a share of a box as wide as its content.** A float or a positioned box
//!   without a width is as wide as its widest content, but no wider than the room around it. For
//!   Taffy that content is the image before its limit, whatever the room is, so the box is
//!   given its room as its widest.

use std::rc::Rc;

use super::float::Band;
use super::style::{Length, TextAlign};
use super::tree::{Kind, Node, no_bands};

const RIGHT: usize = 1;
const BOTTOM: usize = 2;
const LEFT: usize = 3;

/// The rounding of the layout's sums, in points.
const ROUNDING: f32 = 0.01;

/// Farther than any text is wide, in points: a band that leaves a line no room.
const EVERYTHING: f32 = 1.0e6;

/// How a text goes on from the items before it on its line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Follows {
    /// How far those items reach from the start of the line: the indent of the text's first
    /// line.
    pub indent: f32,
    /// How far the line's alignment moves them, and the first line of the text with them.
    pub shift: f32,
}

/// Whether a box is as wide as its content, for want of a width of its own: a float, or a
/// positioned box that no insets stretch.
fn shrinks(node: &Node, floated: bool) -> bool {
    let style = &node.style;
    let set = |side: usize| !matches!(style.inset[side], None | Some(Length::Auto));

    matches!(style.width, None | Some(Length::Auto))
        && matches!(style.max_width, None | Some(Length::Auto))
        && (floated || style.absolute && !(set(LEFT) && set(RIGHT)))
}

/// Whether the frames of `child`, in `parent`, or of what it holds may ask for another pass.
pub(super) fn asks(child: &Node, parent: &Node) -> bool {
    child.adjusts
        || child.holds_limited
            && shrinks(child, super::float::is_placed(&child.style, parent.style.display))
}

/// After a layout pass, reads from the frames of `node` what the next is told. Returns whether
/// that changed, so the page must be laid out again.
pub(super) fn settle(node: &mut Node, windowed: bool) -> bool {
    if !node.adjusts || node.columns.is_some() {
        return false;
    }
    let mut changed = false;
    if node.continues_text {
        changed |= settle_line(node);
    }

    let (end, foot) = super::engine::laid_range(node, windowed);
    let frame = node.frame;
    let display = node.style.display;
    let page = node.kind == Kind::Page;
    let mut each = |child: &mut Node| {
        let floated = super::float::is_placed(&child.style, display);
        if child.holds_limited && shrinks(child, floated) {
            let around = &child.frame;
            let room = if floated {
                let edges = [LEFT, RIGHT].map(|side| frame.padding[side] + frame.border[side]);
                frame.width - edges[0] - edges[1] - around.margin[LEFT] - around.margin[RIGHT]
            } else {
                // The page's margins are its padding, and hold no content.
                let edge = frame.border[RIGHT] + if page { frame.padding[RIGHT] } else { 0.0 };
                let right = match child.style.inset[RIGHT] {
                    Some(Length::Points(points)) => Some(points),
                    Some(Length::Fraction(share)) => Some(share * frame.width),
                    _ => None,
                };
                match right {
                    Some(right) => {
                        frame.width
                            - frame.border[LEFT]
                            - frame.border[RIGHT]
                            - right
                            - around.margin[LEFT]
                            - around.margin[RIGHT]
                    }
                    None => frame.width - edge - around.left - around.margin[RIGHT],
                }
            }
            .max(0.0);
            let known = child.widest;
            if known.is_some_and(|known| (known - room).abs() > ROUNDING)
                || known.is_none() && around.width > room + ROUNDING
            {
                child.widest = Some(room);
                changed = true;
            }
        }
        changed |= settle(child, windowed);
    };
    node.children.range_mut(..end).for_each(&mut each);
    node.children.range_mut(foot..).for_each(&mut each);

    changed
}

/// Whether a text of a line is only that: one with a box of its own (an inline block) wraps in it.
fn is_plain(text: &Node) -> bool {
    let style = &text.style;
    let none = |length: Length| matches!(length, Length::Points(points) if points == 0.0);

    text.kind == Kind::Text
        && !style.absolute
        && matches!(style.width, None | Some(Length::Auto))
        && matches!(style.margin[LEFT], Length::Points(_))
        && matches!(style.margin[RIGHT], Length::Points(_))
        && style.padding.iter().all(|side| none(*side))
        && style.border_width.iter().all(|width| *width == 0.0)
}

/// Settles which texts of a line of text and boxes go on from the item before them, and where.
fn settle_line(row: &mut Node) -> bool {
    let edge = |side: usize| row.frame.padding[side] + row.frame.border[side];
    let room = row.frame.width - edge(LEFT) - edge(RIGHT);
    let mut changed = false;

    for index in 0..row.children.len() {
        let text = &row.children[index];
        // The lines of a text cut by a page stay as they are.
        if !is_plain(text) || text.lines_kept {
            continue;
        }
        // With what it went on from on the page before, a text starts its line.
        if index == 0 || row.children[index - 1].style.absolute {
            if text.follows.is_some() {
                let text = &mut row.children[index];
                text.follows = None;
                text.bands = no_bands();
                changed = true;
            }
            continue;
        }
        let start = line_start(row, index - 1);
        let first = &row.children[start].frame;
        let last = &row.children[index - 1].frame;
        let begins = first.left - first.margin[LEFT];
        let indent = last.left + last.width + last.margin[RIGHT] - begins;
        let frame = &text.frame;
        let beside = frame.top < last.top + last.height && last.top < frame.top + frame.height;
        // One that fits beside the item needs nothing.
        let fits = text.follows.is_none() && beside && text.lines.len() <= 1;
        // One whose first word does not starts below it, as it does by itself.
        let word = text.text.as_ref().map_or(0.0, |text| text.shaped().first_word_width());
        let follows = (!fits && indent + word <= room + ROUNDING).then(|| {
            let kept = text.follows.filter(|known| (known.indent - indent).abs() <= ROUNDING);
            let shift = match (kept, text.lines.first()) {
                (Some(_), Some(line)) if text.text_align() != TextAlign::Justify => {
                    (line.x - indent).max(0.0)
                }
                _ => 0.0,
            };
            Follows { indent, shift }
        });
        // What hangs below the first line keeps the next one below it.
        let hangs = match (follows, text.follows, text.lines.first()) {
            (Some(_), Some(_), Some(line)) if text.lines.len() > 1 => {
                let below = frame.top + line.y + line.height;
                (start..index)
                    .map(|index| &row.children[index].frame)
                    .map(|frame| frame.top + frame.height + frame.margin[BOTTOM] - below)
                    .fold(0.0, f32::max)
            }
            _ => 0.0,
        };
        let bands: Rc<[Band]> = match text.lines.first() {
            Some(line) if hangs > ROUNDING => {
                let top = line.y + line.height;
                [Band { top, bottom: top + hangs, left: EVERYTHING, right: 0.0 }].into()
            }
            _ => no_bands(),
        };

        let same = match (follows, text.follows) {
            (Some(new), Some(old)) => {
                (new.indent - old.indent).abs() <= ROUNDING
                    && (new.shift - old.shift).abs() <= ROUNDING
            }
            (new, old) => new.is_none() && old.is_none(),
        };
        let same_bands = bands.len() == text.bands.len()
            && bands.iter().zip(text.bands.iter()).all(|(new, old)| {
                (new.top - old.top).abs() <= ROUNDING && (new.bottom - old.bottom).abs() <= ROUNDING
            });
        if same && same_bands {
            continue;
        }
        changed = true;
        row.children[start].nudge = follows.map_or(0.0, |follows| follows.shift);
        let text = &mut row.children[index];
        text.follows = follows;
        text.bands = bands;
    }

    changed
}

/// The first item on the line of a wrapping row that item `index` is on.
pub(super) fn line_start(row: &Node, index: usize) -> usize {
    let mut start = index;
    while start > 0 {
        let (before, here) = (&row.children[start - 1], &row.children[start]);
        if before.style.absolute
            || before.frame.left >= here.frame.left
            || before.frame.top >= here.frame.top + here.frame.height
            || before.frame.top + before.frame.height <= here.frame.top
        {
            break;
        }
        start -= 1;
    }
    start
}
