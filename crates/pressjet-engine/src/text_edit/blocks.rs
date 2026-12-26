//! Finds the lines and paragraphs of a page. A PDF stores neither: they are worked out from where
//! the glyphs stand.

use std::collections::HashMap;
use std::ops::Range;

use super::scene::{Glyph, Scene};

/// Glyphs further apart than this many font sizes belong to different cells or columns.
const CELL_GAP: f64 = 1.0;
/// A gap this wide between two glyphs reads as a space.
pub(super) const WORD_GAP: f64 = 0.18;
/// In a column narrower than this many font sizes, short lines look like wrapped ones.
const NARROW: f64 = 16.0;
/// How many lines before or after one are compared with it.
const NEAR: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Align {
    Left,
    Right,
    Center,
    Justify,
}

impl Align {
    pub fn name(self) -> &'static str {
        match self {
            Align::Left => "left",
            Align::Right => "right",
            Align::Center => "center",
            Align::Justify => "justify",
        }
    }
}

/// A piece of a line that no wide gap interrupts.
#[derive(Clone, Debug)]
pub(super) struct Line {
    /// In reading order.
    pub glyphs: Vec<usize>,
    /// Where its ink starts and ends, and its baseline.
    pub x0: f64,
    pub x1: f64,
    pub y: f64,
    pub size: f64,
    pub font: usize,
    /// The nearest text on the same baseline.
    pub before: Option<f64>,
    pub after: Option<f64>,
}

/// What a part of a block's text comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    Glyph(usize),
    /// A space the reader sees but the PDF does not store.
    Gap,
    /// The end of a line inside a paragraph.
    Break,
}

#[derive(Clone, Debug)]
pub(super) struct Unit {
    pub source: Source,
    pub line: usize,
    /// Its bytes in the block's text.
    pub text: Range<usize>,
}

#[derive(Clone, Debug)]
pub(super) struct Block {
    pub lines: Vec<Line>,
    pub align: Align,
    pub angle: i32,
    pub text: String,
    pub units: Vec<Unit>,
}

pub(super) struct Page {
    pub blocks: Vec<Block>,
    /// Glyphs drawn again over others to look bolder or to cast a shadow.
    pub twins: HashMap<usize, Vec<usize>>,
}

struct Run {
    glyphs: Vec<usize>,
    x0: f64,
    x1: f64,
    y: f64,
    size: f64,
    font: usize,
    stream: usize,
    angle: i32,
}

pub(super) fn is_blank(glyph: &Glyph) -> bool {
    glyph.text.as_deref().is_some_and(|text| text.chars().all(char::is_whitespace))
}

/// The text of a glyph as it is searched: ligatures spelled out and every space the same.
pub(super) fn plain_text(text: Option<&str>) -> String {
    let mut plain = String::new();
    for character in text.unwrap_or("\u{fffd}").chars() {
        match character {
            '\u{fb00}' => plain.push_str("ff"),
            '\u{fb01}' => plain.push_str("fi"),
            '\u{fb02}' => plain.push_str("fl"),
            '\u{fb03}' => plain.push_str("ffi"),
            '\u{fb04}' => plain.push_str("ffl"),
            '\u{fb05}' | '\u{fb06}' => plain.push_str("st"),
            '\u{ad}' => plain.push('-'),
            _ if character.is_whitespace() => plain.push(' '),
            _ => plain.push(character),
        }
    }
    plain
}

/// Whether the character belongs to a script written without spaces, whose lines break anywhere.
pub(super) fn is_unspaced(character: char) -> bool {
    matches!(character, '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ff00}'..='\u{ff60}')
}

fn runs(scene: &Scene) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for show in scene.shows.iter().filter(|show| show.regular) {
        let size = show.height();
        let angle = (show.along.1.atan2(show.along.0).to_degrees() * 10.0).round() as i32;
        for index in show.glyphs.clone() {
            let glyph = &scene.glyphs[index];
            let end = glyph.x + glyph.advance;
            if let Some(run) = runs.last_mut()
                && run.stream == show.stream
                && run.angle == angle
                && run.font == show.font
                && (run.size - size).abs() <= 0.02 * size
                && (run.y - glyph.y).abs() <= 0.02 * size
                && (-0.5 * size..CELL_GAP * size).contains(&(glyph.x - run.x1))
            {
                run.glyphs.push(index);
                run.x1 = end;
            } else {
                runs.push(Run {
                    glyphs: vec![index],
                    x0: glyph.x,
                    x1: end,
                    y: glyph.y,
                    size,
                    font: show.font,
                    stream: show.stream,
                    angle,
                });
            }
        }
    }
    // Blanks at either end do not take part in where the text stands.
    runs.retain_mut(|run| {
        let mut ink = run.glyphs.iter().map(|index| &scene.glyphs[*index]).filter(|g| !is_blank(g));
        let Some(first) = ink.next() else { return false };
        let last = ink.next_back().unwrap_or(first);
        (run.x0, run.x1) = (first.x, last.x + last.advance);
        true
    });
    runs
}

/// Takes out the runs that repeat an earlier one almost in the same place.
fn take_twins(scene: &Scene, runs: &mut Vec<Run>) -> HashMap<usize, Vec<usize>> {
    let mut twins: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut known: HashMap<Vec<u32>, Vec<usize>> = HashMap::new();
    let mut repeated = vec![false; runs.len()];
    for (index, run) in runs.iter().enumerate() {
        let codes: Vec<u32> = run.glyphs.iter().map(|glyph| scene.glyphs[*glyph].code).collect();
        let earlier = known.entry(codes).or_default();
        let near = 0.12 * run.size;
        let original = earlier.iter().rev().take(64).map(|earlier| &runs[*earlier]).find(|first| {
            first.stream == run.stream
                && first.font == run.font
                && first.angle == run.angle
                && (first.x0 - run.x0).abs() <= near
                && (first.y - run.y).abs() <= near
                && (first.size - run.size).abs() <= 0.05 * run.size
        });
        if let Some(original) = original {
            for (first, again) in original.glyphs.iter().zip(&run.glyphs) {
                twins.entry(*first).or_default().push(*again);
            }
            repeated[index] = true;
        } else {
            earlier.push(index);
        }
    }
    let mut repeated = repeated.into_iter();
    runs.retain(|_| !repeated.next().unwrap_or(false));
    twins
}

/// The lines of one direction of text in one stream, from the top.
fn lines(scene: &Scene, mut runs: Vec<Run>) -> Vec<Line> {
    struct Row {
        y: f64,
        size: f64,
        runs: Vec<Run>,
    }

    runs.sort_by(|a, b| b.y.total_cmp(&a.y).then(a.x0.total_cmp(&b.x0)));
    let mut rows: Vec<Row> = Vec::new();
    for run in runs {
        let near = |row: &Row| {
            let (small, large) = (row.size.min(run.size), row.size.max(run.size));
            // A superscript or subscript belongs to the line it leans on.
            let reach = if small < 0.85 * large { 0.45 * large } else { 0.2 * small };
            // Text over other text is not on its line, however close they are.
            let over = |other: &Run| {
                other.x1.min(run.x1) - other.x0.max(run.x0) > 0.5 * other.size.min(run.size)
            };
            (row.y - run.y).abs() <= reach && !row.runs.iter().rev().take(NEAR).any(over)
        };
        if let Some(row) = rows.iter_mut().rev().take(6).find(|row| near(row)) {
            if run.size > row.size {
                (row.y, row.size) = (run.y, run.size);
            }
            row.runs.push(run);
        } else {
            rows.push(Row { y: run.y, size: run.size, runs: vec![run] });
        }
    }

    let mut lines = Vec::new();
    for mut row in rows {
        row.runs.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let mut cells: Vec<Vec<Run>> = Vec::new();
        let mut end = f64::NEG_INFINITY;
        for run in row.runs {
            match cells.last_mut() {
                Some(cell) if run.x0 - end <= CELL_GAP * run.size.max(cell[0].size) => {
                    end = end.max(run.x1);
                    cell.push(run);
                }
                _ => {
                    end = run.x1;
                    cells.push(vec![run]);
                }
            }
        }
        let first = lines.len();
        for cell in cells {
            let main = cell
                .iter()
                .max_by(|a, b| (a.x1 - a.x0).total_cmp(&(b.x1 - b.x0)))
                .expect("a cell holds a run");
            let (y, size, font) = (main.y, main.size, main.font);
            let x0 = cell.iter().map(|run| run.x0).fold(f64::INFINITY, f64::min);
            let x1 = cell.iter().map(|run| run.x1).fold(f64::NEG_INFINITY, f64::max);
            let mut glyphs: Vec<usize> = cell.into_iter().flat_map(|run| run.glyphs).collect();
            glyphs.sort_by(|a, b| scene.glyphs[*a].x.total_cmp(&scene.glyphs[*b].x));
            lines.push(Line { glyphs, x0, x1, y, size, font, before: None, after: None });
        }
        for index in first..lines.len() {
            lines[index].before = (index > first).then(|| lines[index - 1].x1);
            lines[index].after = lines.get(index + 1).map(|next| next.x0);
        }
    }
    lines
}

/// The width of a line's first word.
fn first_word(scene: &Scene, line: &Line) -> f64 {
    let mut end = line.x0;
    for glyph in line.glyphs.iter().map(|index| &scene.glyphs[*index]) {
        if glyph.x < line.x0 {
            continue;
        }
        if is_blank(glyph) || glyph.x - end > WORD_GAP * line.size {
            break;
        }
        end = glyph.x + glyph.advance;
    }
    end - line.x0
}

/// Whether the line starts an item of a list.
fn starts_item(scene: &Scene, line: &Line) -> bool {
    let start: String = line
        .glyphs
        .iter()
        .take(6)
        .map(|index| plain_text(scene.glyphs[*index].text.as_deref()))
        .collect();
    let start = start.trim_start();
    let mut characters = start.chars();
    match characters.next() {
        Some('•' | '◦' | '▪' | '‣' | '·' | '–' | '—' | '*') => true,
        Some('-') => characters.next() == Some(' '),
        Some(first) if first.is_ascii_digit() => {
            let rest = start.trim_start_matches(|c: char| c.is_ascii_digit());
            rest.starts_with(". ") || rest.starts_with(") ") || rest == "." || rest == ")"
        }
        _ => false,
    }
}

/// Whether `next` could go on where `previous`, both set to `right` at most, had no more room.
fn wraps(scene: &Scene, previous: &Line, next: &Line, right: f64) -> bool {
    let word = first_word(scene, next) + 0.2 * previous.size;
    previous.x1 + word > right - 0.02 * previous.size
}

/// Whether `next` reads as a line of its own, as in an address or a list of facts.
fn starts_anew(scene: &Scene, previous: &Line, next: &Line) -> bool {
    let text = |glyph: &usize| plain_text(scene.glyphs[*glyph].text.as_deref());
    let first = next.glyphs.iter().map(text).find(|text| !text.trim().is_empty());
    let last = previous.glyphs.iter().rev().map(text).find(|text| !text.trim().is_empty());
    first.is_some_and(|text| text.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit()))
        && !last.is_some_and(|text| text.ends_with([',', '-', '&', '(']))
}

fn joined(scene: &Scene, lines: &[Line], next: &Line) -> bool {
    let last = &lines[lines.len() - 1];
    let size = last.size;
    let leading = last.y - next.y;
    let uses = |line: &Line, font: usize| {
        line.font == font
            || line.glyphs.iter().any(|glyph| scene.shows[scene.glyphs[*glyph].show].font == font)
    };
    if (next.size - size).abs() > 0.05 * size
        || !(0.9 * size..=2.1 * size).contains(&leading)
        || starts_item(scene, next)
        // A line of a table never goes on in the next row.
        || (last.before.is_some() || last.after.is_some())
            && (next.before.is_some() || next.after.is_some())
            && lines.len() == 1
        // A sentence may be mostly bold on one line and not on the next.
        || !uses(last, next.font) && !uses(next, last.font)
    {
        return false;
    }
    if let [.., above, _] = lines
        && (above.y - last.y - leading).abs() > 0.05 * leading
    {
        return false;
    }
    let near = 0.1 * size;
    let left = if lines.len() == 1 {
        // The first line may be indented, or the others under a hanging one.
        (-4.0 * size..=4.0 * size).contains(&(next.x0 - last.x0))
    } else {
        (next.x0 - last.x0).abs() <= near
    };
    let center = ((next.x0 + next.x1) - (last.x0 + last.x1)).abs() <= 2.0 * near;
    let right = (next.x1 - last.x1).abs() <= near;
    if !(left || center || right) {
        return false;
    }
    let edge = lines.iter().map(|line| line.x1).fold(next.x1, f64::max);
    let start = lines.iter().map(|line| line.x0).fold(next.x0, f64::min);
    if edge - start < NARROW * size && starts_anew(scene, last, next) {
        return false;
    }
    if left {
        wraps(scene, last, next, edge)
    } else {
        // Centred and right-aligned lines are full when the next word passes the widest line.
        last.x1 - last.x0 + first_word(scene, next) + 0.2 * size > edge - start
    }
}

fn alignment(lines: &[Line]) -> Align {
    let near = |values: &mut dyn Iterator<Item = f64>| {
        let (low, high) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| {
            (low.min(value), high.max(value))
        });
        high - low <= 0.08 * lines[0].size
    };
    let left = near(&mut lines[1..].iter().map(|line| line.x0));
    let full = &lines[..lines.len() - 1];
    if left && full.len() >= 2 && near(&mut full.iter().map(|line| line.x1)) {
        return Align::Justify;
    }
    if near(&mut lines.iter().map(|line| line.x0)) || lines.len() > 2 && left {
        Align::Left
    } else if near(&mut lines.iter().map(|line| line.x1)) {
        Align::Right
    } else if near(&mut lines.iter().map(|line| (line.x0 + line.x1) / 2.0)) {
        Align::Center
    } else {
        Align::Left
    }
}

/// How a line on its own is aligned: as the lines above and below it are, or as its place on the
/// page says. `margin` is where the text of the page starts.
fn alone(line: &Line, others: &[Line], width: Option<(f64, f64)>, margin: f64) -> Align {
    let near = 0.06 * line.size;
    let (mut left, mut right, mut center) = (0, 0, 0);
    for other in others {
        let apart = (other.y - line.y).abs();
        if apart < 0.5 * line.size
            || apart > 8.0 * line.size
            || other.x1 < line.x0
            || other.x0 > line.x1
            || ((other.x1 - other.x0) - (line.x1 - line.x0)).abs() < 2.0 * near
        {
            continue;
        }
        left += usize::from((other.x0 - line.x0).abs() <= near);
        right += usize::from((other.x1 - line.x1).abs() <= near);
        center += usize::from(((other.x0 + other.x1) - (line.x0 + line.x1)).abs() <= 2.0 * near);
    }
    if right > left && right >= center {
        return Align::Right;
    }
    if center > left {
        return Align::Center;
    }
    let alone = left == 0 && line.before.is_none() && line.after.is_none();
    match width {
        // A title in the middle of the page.
        Some((start, end))
            if alone
                && ((line.x0 + line.x1) - (start + end)).abs() <= 0.4 * line.size
                && line.x0 - start > 0.15 * (end - start) =>
        {
            Align::Center
        }
        // A page number that ends where the right margin is.
        Some((start, end))
            if left == 0
                && line.after.is_none()
                && line.x0 > (start + end) / 2.0
                && ((end - line.x1) - (margin - start)).abs() <= 2.0 * near =>
        {
            Align::Right
        }
        _ => Align::Left,
    }
}

fn read_text(scene: &Scene, lines: &[Line]) -> (String, Vec<Unit>) {
    let mut text = String::new();
    let mut units = Vec::new();
    for (number, line) in lines.iter().enumerate() {
        let mut end: Option<f64> = None;
        for index in &line.glyphs {
            let glyph = &scene.glyphs[*index];
            let mut plain = plain_text(glyph.text.as_deref());
            let blank = is_blank(glyph);
            if !blank
                && !text.ends_with(' ')
                && end.is_some_and(|end| glyph.x - end > WORD_GAP * line.size)
            {
                units.push(Unit {
                    source: Source::Gap,
                    line: number,
                    text: text.len()..text.len() + 1,
                });
                text.push(' ');
            }
            // Spaces that follow another, or start the text, are not searched.
            if blank && (text.is_empty() || text.ends_with(' ')) {
                plain.clear();
            } else if blank {
                plain.truncate(1);
            }
            units.push(Unit {
                source: Source::Glyph(*index),
                line: number,
                text: text.len()..text.len() + plain.len(),
            });
            text.push_str(&plain);
            end = Some(glyph.x + glyph.advance);
        }
        if number + 1 < lines.len() {
            let start = text.len();
            let mut last = text.chars().rev();
            let hyphenated =
                last.next() == Some('-') && last.next().is_some_and(char::is_alphabetic);
            let unspaced = text.chars().next_back().is_some_and(is_unspaced);
            if !hyphenated && !unspaced && !text.ends_with(' ') {
                text.push(' ');
            }
            units.push(Unit { source: Source::Break, line: number, text: start..text.len() });
        }
    }
    (text, units)
}

/// The blocks of the page, from the top. `width` is where the page starts and ends.
pub(super) fn find(scene: &Scene, width: (f64, f64)) -> Page {
    let mut runs = runs(scene);
    let twins = take_twins(scene, &mut runs);
    let mut groups: Vec<((usize, i32), Vec<Run>)> = Vec::new();
    let mut places: HashMap<(usize, i32), usize> = HashMap::new();
    for run in runs {
        let key = (run.stream, run.angle);
        let place = *places.entry(key).or_insert_with(|| {
            groups.push((key, Vec::new()));
            groups.len() - 1
        });
        groups[place].1.push(run);
    }

    let mut blocks = Vec::new();
    for ((_, angle), runs) in groups {
        let first = blocks.len();
        let lines = lines(scene, runs);
        let mut open: Vec<Vec<Line>> = Vec::new();
        for line in &lines {
            // The nearest paragraph above that the line continues.
            let place = open
                .iter()
                .enumerate()
                .rev()
                .take(NEAR)
                .find_map(|(place, block)| joined(scene, block, line).then_some(place));
            match place {
                Some(place) => open[place].push(line.clone()),
                None => open.push(vec![line.clone()]),
            }
        }
        for mut block in open {
            // A later, wider line may show that an earlier one ended before it was full.
            while block.len() > 1 {
                let edge = block.iter().map(|line| line.x1).fold(f64::NEG_INFINITY, f64::max);
                let left = (block[0].x0 - block[1].x0).abs() <= 4.0 * block[0].size
                    && !matches!(alignment(&block), Align::Right | Align::Center);
                let short = left
                    .then(|| {
                        block.windows(2).position(|pair| !wraps(scene, &pair[0], &pair[1], edge))
                    })
                    .flatten();
                let Some(short) = short else { break };
                let rest = block.split_off(short + 1);
                blocks.push((block, angle, None));
                block = rest;
            }
            blocks.push((block, angle, None));
        }
        let margin = lines.iter().map(|line| line.x0).fold(f64::INFINITY, f64::min);
        let width = (angle == 0).then_some(width);
        for (block, _, align) in &mut blocks[first..] {
            *align = Some(match block.as_slice() {
                [line] => {
                    let at = lines.partition_point(|other| other.y > line.y);
                    let near = at.saturating_sub(NEAR)..(at + NEAR).min(lines.len());
                    alone(line, &lines[near], width, margin)
                }
                block => alignment(block),
            });
        }
    }
    let mut blocks: Vec<Block> = blocks
        .into_iter()
        .map(|(lines, angle, align)| {
            let (text, units) = read_text(scene, &lines);
            Block { lines, align: align.unwrap_or(Align::Left), angle, text, units }
        })
        .collect();
    blocks.sort_by(|a, b| {
        let (first, second) = (&a.lines[0], &b.lines[0]);
        a.angle
            .cmp(&b.angle)
            .then(second.y.total_cmp(&first.y))
            .then(first.x0.total_cmp(&second.x0))
    });
    Page { blocks, twins }
}
