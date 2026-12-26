//! Places the text of an edited block: what follows the new text moves along its line, and a
//! paragraph takes its words to other lines when they no longer fit.

use std::ops::Range;

use super::blocks::{Align, Block, Line, Source, is_blank, is_unspaced, plain_text};
use super::scene::{Bounds, Glyph, Scene, Show};
use super::substitute::Substitutes;

/// Lines fit when they pass the edge by no more than this many font sizes, which only rounding
/// explains.
const SLACK: f64 = 0.02;
/// The room kept between text and what stands next to it, in font sizes.
const APART: f64 = 0.2;
/// The width of a space the font does not have, in font sizes.
const SPACE: f64 = 0.25;

/// What is drawn at one place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Mark {
    Glyph(usize),
    /// A character of the new text, drawn as part of the operator that showed `host`.
    New {
        host: usize,
        code: u32,
        /// A font the edit adds, if not the host's own.
        substitute: Option<usize>,
        advance: f64,
    },
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Placed {
    pub mark: Mark,
    pub x: f64,
    pub y: f64,
}

/// How an edited block changes the page.
#[derive(Default)]
pub(super) struct Change {
    /// Glyphs that are no longer drawn, unless `placed` puts them somewhere.
    pub touched: Vec<usize>,
    /// In reading order.
    pub placed: Vec<Placed>,
}

/// What is around the block, along and above the page's origin in the direction of its text.
pub(super) struct Surroundings {
    pub page: Bounds,
    /// Where text may start and end on the page.
    pub margins: (f64, f64),
    /// Filled or stroked shapes and images.
    pub boxes: Vec<Bounds>,
    /// The page's other text.
    pub text: Vec<Bounds>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    Old(usize),
    /// `None` is a space no glyph draws.
    New(Option<(u32, Option<usize>)>),
    Break {
        hyphenated: bool,
    },
}

#[derive(Clone, Debug)]
struct Item {
    what: What,
    host: usize,
    /// The line of the PDF it came from.
    line: usize,
    /// The space before it that belongs to no glyph.
    lead: f64,
    width: f64,
    /// Above the line's own baseline.
    raised: f64,
    blank: bool,
    unspaced: bool,
    /// It is new, or what was before it has changed.
    dirty: bool,
}

pub(super) struct Flow<'a, 'd> {
    pub scene: &'a Scene<'d>,
    pub block: &'a Block,
    pub around: &'a Surroundings,
    pub substitutes: &'a mut Substitutes,
    /// Substitute a font when the PDF's own lacks a character, instead of failing.
    pub substitute: bool,
    pub align: Align,
}

/// Scripts whose letters change shape or place next to others, which plain codes cannot draw.
fn needs_shaping(character: char) -> bool {
    matches!(
        u32::from(character),
        0x0300..=0x036f
            | 0x0590..=0x08ff
            | 0x0900..=0x0dff
            | 0x0e00..=0x0eff
            | 0x0f00..=0x109f
            | 0x1780..=0x18af
            | 0x1a00..=0x1aff
            | 0x200d..=0x200f
            | 0x202a..=0x202e
            | 0x20d0..=0x20ff
            | 0xfb1d..=0xfdff
            | 0xfe00..=0xfe0f
            | 0xfe70..=0xfefe
            | 0x1f1e6..=0x1f1ff
            | 0x1f3fb..=0x1f3ff
    )
}

fn points(value: f64) -> f64 {
    (value * 10.0).ceil() / 10.0
}

impl Flow<'_, '_> {
    fn glyph(&self, index: usize) -> &Glyph {
        &self.scene.glyphs[index]
    }

    fn show(&self, glyph: usize) -> &Show {
        &self.scene.shows[self.glyph(glyph).show]
    }

    /// Replaces parts of the block's text, given in order as byte ranges of it.
    pub fn replace(&mut self, changes: &[(Range<usize>, String)]) -> Result<Change, String> {
        let mut touched = Vec::new();
        let items = self.items(changes, &mut touched)?;
        if !items.iter().any(|item| item.dirty) && touched.is_empty() {
            return Ok(Change::default());
        }
        let placed = self.place(&items, &touched)?;
        touched.extend(placed.iter().filter_map(|placed| match placed.mark {
            Mark::Glyph(glyph) => Some(glyph),
            Mark::New { .. } => None,
        }));
        Ok(Change { touched, placed })
    }

    /// The block's text with the changes made, before it is laid out.
    fn items(
        &mut self,
        changes: &[(Range<usize>, String)],
        touched: &mut Vec<usize>,
    ) -> Result<Vec<Item>, String> {
        let block = self.block;
        let units = &block.units;
        let mut old = Vec::with_capacity(units.len());
        let mut end: Option<f64> = None;
        for (index, unit) in units.iter().enumerate() {
            let line = &block.lines[unit.line];
            let mut item = Item {
                what: What::New(None),
                host: 0,
                line: unit.line,
                lead: 0.0,
                width: 0.0,
                raised: 0.0,
                blank: true,
                unspaced: false,
                dirty: false,
            };
            match unit.source {
                Source::Glyph(glyph) => {
                    let found = self.glyph(glyph);
                    item.what = What::Old(glyph);
                    item.host = glyph;
                    item.lead = end.map_or(0.0, |end| found.x - end);
                    item.width = found.advance;
                    item.raised = found.y - line.y;
                    item.blank = is_blank(found);
                    item.unspaced = found
                        .text
                        .as_deref()
                        .and_then(|text| text.chars().next())
                        .is_some_and(is_unspaced);
                    end = Some(found.x + found.advance);
                }
                Source::Gap => {
                    if let Some(Source::Glyph(next)) = units.get(index + 1).map(|unit| unit.source)
                    {
                        let next = self.glyph(next).x;
                        item.width = next - end.unwrap_or(next);
                        end = Some(next);
                    }
                }
                Source::Break => {
                    let hyphenated =
                        unit.text.is_empty() && block.text[..unit.text.start].ends_with('-');
                    item.what = What::Break { hyphenated };
                    end = None;
                }
            }
            old.push(item);
        }

        // Matches inside one ligature are one change.
        let span = |range: &Range<usize>| {
            units.partition_point(|unit| unit.text.end <= range.start)
                ..units.partition_point(|unit| unit.text.start < range.end)
        };
        let mut merged: Vec<(Range<usize>, String)> = Vec::new();
        for (range, replacement) in changes {
            match merged.last_mut() {
                Some((before, text)) if span(range).start < span(before).end => {
                    text.push_str(&block.text[before.end..range.start]);
                    text.push_str(replacement);
                    before.end = range.end;
                }
                _ => merged.push((range.clone(), replacement.clone())),
            }
        }

        let mut items = Vec::with_capacity(old.len());
        let mut done = 0;
        for (index, (range, replacement)) in merged.iter().enumerate() {
            let Range { start: mut first, end: mut last } = span(range);
            let next = merged.get(index + 1).map_or(units.len(), |(range, _)| span(range).start);
            // Whatever of a ligature or a space is outside the range is written again.
            let mut text = String::new();
            text.push_str(&block.text[units[first].text.start.min(range.start)..range.start]);
            text.push_str(replacement);
            text.push_str(&block.text[range.end..units[last - 1].text.end.max(range.end)]);
            let whole = (first, last, text.clone());

            let of = |index: usize| &block.text[units[index].text.clone()];
            while first < last && text.starts_with(of(first)) {
                text.drain(..of(first).len());
                first += 1;
            }
            while first < last && text.ends_with(of(last - 1)) {
                text.truncate(text.len() - of(last - 1).len());
                last -= 1;
            }
            if first == last && text.is_empty() {
                continue;
            }

            let mut host = self.host(first, last);
            let mut new = self.characters(&text, host, false)?;
            if new.is_none() {
                // One word in two fonts reads badly, so the whole word changes font.
                (first, last, text) = whole;
                let is_word = |index: usize| {
                    matches!(units[index].source, Source::Glyph(glyph)
                        if !is_blank(self.glyph(glyph)))
                };
                while first > done && is_word(first - 1) && !text.starts_with(' ') {
                    first -= 1;
                    text.insert_str(0, of(first));
                }
                while last < next && is_word(last) && !text.ends_with(' ') {
                    text.push_str(of(last));
                    last += 1;
                }
                host = self.host(first, last);
                new = self.characters(&text, host, true)?;
            }
            let mut new = new.unwrap_or_default();

            items.extend(old[done..first].iter().cloned());
            if let (Some(item), true) = (new.first_mut(), first < last) {
                item.lead = old[first].lead;
            }
            let line = units[first.min(units.len() - 1)].line;
            let raised = units
                .iter()
                .find(|unit| unit.source == Source::Glyph(host))
                .map_or(0.0, |unit| self.glyph(host).y - block.lines[unit.line].y);
            items.extend(new.into_iter().map(|item| Item { line, raised, ..item }));
            touched.extend(units[first..last].iter().filter_map(|unit| match unit.source {
                Source::Glyph(glyph) => Some(glyph),
                _ => None,
            }));
            if let Some(next) = old.get_mut(last) {
                next.dirty = true;
            }
            done = last;
        }
        items.extend(old[done..].iter().cloned());
        Ok(items)
    }

    /// The glyph whose style and place in the page new text at these units takes: the first it
    /// replaces, or the one before it.
    fn host(&self, first: usize, last: usize) -> usize {
        let units = &self.block.units;
        let glyph = |index: &usize| match units[*index].source {
            Source::Glyph(glyph) => Some(glyph),
            _ => None,
        };
        let ink = |glyph: &usize| !is_blank(self.glyph(*glyph));
        let replaced = || (first..last).filter_map(|index| glyph(&index));
        let after_break = first > 0 && matches!(units[first - 1].source, Source::Break);
        replaced()
            .find(ink)
            .or_else(|| replaced().next())
            .or_else(|| (!after_break).then(|| (0..first).rev().find_map(|index| glyph(&index)))?)
            .or_else(|| (first..units.len()).find_map(|index| glyph(&index)))
            .unwrap_or(self.block.lines[0].glyphs[0])
    }

    /// The new characters, or `None` when the font lacks one and `whole` words are wanted first.
    fn characters(
        &mut self,
        text: &str,
        host: usize,
        whole: bool,
    ) -> Result<Option<Vec<Item>>, String> {
        let scene = self.scene;
        let show = &scene.shows[scene.glyphs[host].show];
        let font = &scene.fonts[show.font];
        if let Some(character) = text.chars().find(|c| needs_shaping(*c)) {
            return Err(format!(
                "Text edits cannot write \"{character}\" (U+{:04X}): its script needs shaping",
                u32::from(character)
            ));
        }
        let item = |character: char, what: What, width: f64| Item {
            what,
            host,
            line: 0,
            lead: 0.0,
            width,
            raised: 0.0,
            blank: character == ' ',
            unspaced: is_unspaced(character),
            dirty: true,
        };
        let mut items = Vec::new();
        for (index, word) in text.split(' ').enumerate() {
            if index > 0 {
                items.push(match font.code_for(' ') {
                    Some(code) => {
                        let width = show.advance(font.width(code), !font.wide && code == 32);
                        item(' ', What::New(Some((code, None))), width)
                    }
                    None => item(' ', What::New(None), SPACE * show.height()),
                });
            }
            let missing = word.chars().find(|character| font.code_for(*character).is_none());
            let Some(missing) = missing else {
                items.extend(word.chars().filter_map(|character| {
                    let code = font.code_for(character)?;
                    let width = show.advance(font.width(code), !font.wide && code == 32);
                    Some(item(character, What::New(Some((code, None))), width))
                }));
                continue;
            };
            if !self.substitute {
                return Err(format!(
                    "The PDF's font has no \"{missing}\" (U+{:04X}); send \
                     \"onMissingGlyph\": \"substitute\" to use a similar font",
                    u32::from(missing)
                ));
            }
            if show.font_name.is_none() {
                return Err("This text's font cannot be substituted".into());
            }
            if !whole {
                return Ok(None);
            }
            let substitute = self
                .substitutes
                .find(font, word)
                .ok_or("No font has every character of the new text; send one in \"fonts\"")?;
            for character in word.chars() {
                let (code, width) = self.substitutes.code(substitute, character);
                let width = show.advance(width, false);
                items.push(item(character, What::New(Some((code, Some(substitute)))), width));
            }
        }
        Ok(Some(items))
    }

    fn place(&self, items: &[Item], touched: &[usize]) -> Result<Vec<Placed>, String> {
        let lines = &self.block.lines;
        let breaks = items.iter().filter(|item| matches!(item.what, What::Break { .. })).count();
        if lines.len() > 2 || self.align == Align::Justify || breaks + 1 != lines.len() {
            return self.wrap(items);
        }
        let mut placed = Vec::new();
        for (line, part) in items.split(|item| matches!(item.what, What::Break { .. })).enumerate()
        {
            if !part.iter().any(|item| item.dirty)
                && !lines[line].glyphs.iter().any(|glyph| touched.contains(glyph))
            {
                continue;
            }
            match self.along(line, part) {
                Ok(part) => placed.extend(part),
                // Only text that starts at the left goes on in another line.
                Err(problem) if self.align == Align::Right => return Err(problem),
                Err(_) => return self.wrap(items),
            }
        }
        Ok(placed)
    }

    fn mark(&self, item: &Item) -> Option<Mark> {
        match item.what {
            What::Old(glyph) => Some(Mark::Glyph(glyph)),
            What::New(Some((code, substitute))) => {
                Some(Mark::New { host: item.host, code, substitute, advance: item.width })
            }
            What::New(None) | What::Break { .. } => None,
        }
    }

    /// Where text on this line may start and end.
    fn room(&self, line: &Line) -> (f64, f64) {
        let size = line.size;
        let apart = APART * size;
        let clip = &self.show(line.glyphs[0]).clip;
        let (start, end) = self.around.margins;
        let show = self.show(line.glyphs[0]);
        let clip = project(&clip.within(&unproject(&self.around.page, show)), show);
        let mut start = start.max(clip.x0);
        let mut end = end.min(clip.x1);
        let (bottom, top) = (line.y - 0.1 * size, line.y + 0.6 * size);
        for (shape, is_text) in self
            .around
            .boxes
            .iter()
            .map(|shape| (shape, false))
            .chain(self.around.text.iter().map(|text| (text, true)))
        {
            if shape.y1 <= bottom || shape.y0 >= top {
                continue;
            }
            // Lines under or through the text do not bound it.
            if !is_text && shape.y1 - shape.y0 < 0.15 * size {
                continue;
            }
            let apart = if is_text { 1.5 * apart } else { apart };
            let around = shape.x0 <= line.x0 && shape.x1 >= line.x1;
            if around && !is_text {
                start = start.max(shape.x0 + apart);
                end = end.min(shape.x1 - apart);
            } else if shape.x0 >= line.x1 - 0.1 * size {
                end = end.min(shape.x0 - apart);
            } else if shape.x1 <= line.x0 + 0.1 * size {
                start = start.max(shape.x1 + apart);
            }
        }
        // Text that already passes them stays where it is.
        (start.min(line.x0), end.max(line.x1))
    }

    /// The items of one line one after another from `x`, with the width their ink takes.
    fn row(&self, items: &[&Item], mut x: f64, y: f64) -> (Vec<Placed>, f64, f64) {
        let mut placed = Vec::new();
        let (mut start, mut end) = (f64::INFINITY, x);
        for (index, item) in items.iter().enumerate() {
            if index > 0 {
                x += item.lead;
            }
            if let Some(mark) = self.mark(item) {
                placed.push(Placed { mark, x, y: y + item.raised });
            }
            if !item.blank {
                start = start.min(x);
                end = x + item.width;
            }
            x += item.width;
        }
        (placed, start, end)
    }

    /// Puts a line's changed text on the same line, or says why it does not fit.
    fn along(&self, number: usize, items: &[Item]) -> Result<Vec<Placed>, String> {
        let line = &self.block.lines[number];
        let items: Vec<&Item> = items.iter().collect();
        let first = self.glyph(line.glyphs[0]).x;
        let (mut placed, start, end) = self.row(&items, first, line.y);
        if start > end {
            return Ok(placed);
        }
        let shift = match self.align {
            Align::Left | Align::Justify => {
                // Text that lost its first blank or letter still starts where it did.
                if self.glyph(line.glyphs[0]).x >= line.x0 { line.x0 - start } else { 0.0 }
            }
            Align::Right => line.x1 - end,
            Align::Center => (line.x0 + line.x1 - start - end) / 2.0,
        };
        let (start, end) = (start + shift, end + shift);
        let (from, to) = self.room(line);
        let slack = SLACK * line.size;
        if start < from - slack || end > to + slack {
            let has = match self.align {
                Align::Left | Align::Justify => to - line.x0,
                Align::Right => line.x1 - from,
                Align::Center => {
                    let middle = (line.x0 + line.x1) / 2.0;
                    2.0 * (middle - from).min(to - middle)
                }
            };
            return Err(no_room(end - start, has));
        }
        placed.iter_mut().for_each(|placed| placed.x += shift);
        Ok(placed)
    }

    /// Breaks the paragraph into lines again from the first one that changes.
    fn wrap(&self, items: &[Item]) -> Result<Vec<Placed>, String> {
        let lines = &self.block.lines;
        let size = lines[0].size;
        let pull = lines.len() > 2 || self.align == Align::Justify;
        let (mut from, mut to) =
            lines.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(from, to), line| {
                (from.min(line.x0), to.max(line.x1))
            });
        if !pull {
            // Two lines do not show how wide their column is.
            let (start, end) = lines
                .iter()
                .map(|line| self.room(line))
                .fold((f64::NEG_INFINITY, f64::INFINITY), |(start, end), room| {
                    (start.max(room.0), end.min(room.1))
                });
            match self.align {
                Align::Left | Align::Justify => to = end.max(to),
                Align::Right => from = start.min(from),
                Align::Center => {
                    let middle = (from + to) / 2.0;
                    let half = (middle - start).min(end - middle).max((to - from) / 2.0);
                    (from, to) = (middle - half, middle + half);
                }
            }
        }
        let left = |line: usize| match self.align {
            Align::Left | Align::Justify if line > 0 && lines.len() > 1 => lines[1].x0,
            Align::Left | Align::Justify => lines[0].x0,
            _ => from,
        };
        let leading = if lines.len() > 1 { lines[0].y - lines[1].y } else { 1.2 * size };
        let baseline = |line: usize| match lines.get(line) {
            Some(line) => line.y,
            None => {
                let last = lines.len() - 1;
                lines[last].y - leading * (line - last) as f64
            }
        };

        // Words, and the line the PDF started with each.
        let mut words: Vec<Word> = vec![Word::default()];
        for item in items {
            let last = words.len() - 1;
            let word = &mut words[last];
            match item.what {
                What::Break { hyphenated } => {
                    word.after.push(item);
                    word.breaks = Some((item.line + 1, hyphenated));
                }
                _ if item.blank => word.after.push(item),
                _ => {
                    let ends = !word.after.is_empty()
                        || item.unspaced && !word.items.is_empty()
                        || word.items.last().is_some_and(|last: &&Item| last.unspaced);
                    if ends {
                        words.push(Word::default());
                    }
                    let last = words.len() - 1;
                    words[last].items.push(item);
                }
            }
        }
        words.retain(|word| !word.items.is_empty() || !word.after.is_empty());
        let starts: Vec<Option<(usize, bool)>> = std::iter::once(Some((0, false)))
            .chain(words.iter().map(|word| word.breaks))
            .take(words.len())
            .collect();
        let dirty: Vec<bool> = words
            .iter()
            .map(|word| word.items.iter().chain(&word.after).any(|item| item.dirty))
            .collect();
        let Some(first_dirty) = dirty.iter().position(|dirty| *dirty) else {
            // Only the end of the block went away.
            return self.shortened(items);
        };
        let last_dirty = dirty.iter().rposition(|dirty| *dirty).unwrap_or(first_dirty);

        // The line before may now have room for the first word of the changed one.
        let start_of = |word: usize| (0..=word).rev().find(|word| starts[*word].is_some());
        let mut start = start_of(first_dirty).unwrap_or(0);
        if pull && start == first_dirty && start > 0 && !starts[start].is_some_and(|(_, h)| h) {
            start = start_of(start - 1).unwrap_or(0);
        }
        let mut number = starts[start].map_or(0, |(line, _)| line);

        let space = {
            let host = lines[0].glyphs[0];
            let show = self.show(host);
            let font = &self.scene.fonts[show.font];
            font.code_for(' ').map_or(SPACE * size, |code| {
                // Word spacing may be what justifies the line, so it is no part of a plain space.
                let spaced = self.align != Align::Justify && !font.wide && code == 32;
                show.advance(font.width(code), spaced)
            })
        };
        let separation = |word: &Word| -> f64 {
            let blanks: Vec<&&Item> =
                word.after.iter().filter(|item| !matches!(item.what, What::Break { .. })).collect();
            if blanks.is_empty() {
                let unspaced = word.items.last().is_some_and(|item| item.unspaced);
                if word.breaks.is_some() && !unspaced { space } else { 0.0 }
            } else if self.align == Align::Justify {
                space * blanks.len() as f64
            } else {
                blanks.iter().map(|item| item.lead + item.width).sum()
            }
        };

        let mut rows: Vec<(usize, Range<usize>)> = Vec::new();
        let mut row = start;
        let mut width = 0.0;
        let mut stopped = false;
        for index in start..words.len() {
            let word = &words[index];
            let wide = word.width();
            let room = to - left(number);
            if wide > room + SLACK * size {
                return Err(no_room(wide, room));
            }
            if index > row {
                let gap = separation(&words[index - 1]);
                let begins = starts[index];
                let forced = begins
                    .is_some_and(|(line, hyphenated)| hyphenated || !pull && line == number + 1);
                if forced || width + gap + wide > room + SLACK * size {
                    rows.push((number, row..index));
                    number += 1;
                    row = index;
                    width = 0.0;
                    // From here on the lines are as they were.
                    if index > last_dirty && begins.is_some_and(|(line, _)| line == number) {
                        stopped = true;
                        break;
                    }
                } else {
                    width += gap;
                }
            }
            width += wide;
        }
        if !stopped {
            rows.push((number, row..words.len()));
        }

        let last = rows.last().map_or(0, |(number, _)| *number);
        if last >= lines.len() {
            self.room_below(last, baseline(last), from, to)?;
        }

        let mut placed = Vec::new();
        for (number, range) in rows {
            let row = &words[range.clone()];
            let ends_block = range.end == words.len();
            let same = !dirty[range.clone()].contains(&true)
                && starts[range.start].is_some_and(|(line, _)| line == number)
                && (ends_block && number + 1 == lines.len()
                    || !ends_block && starts[range.end].is_some_and(|(l, _)| l == number + 1))
                && row[..row.len() - 1].iter().all(|word| word.breaks.is_none());
            if same {
                continue;
            }
            let gaps = row.len() - 1;
            let natural: f64 = row.iter().map(Word::width).sum::<f64>()
                + row[..gaps].iter().map(separation).sum::<f64>();
            let room = to - left(number);
            let spaced = row[..gaps].iter().filter(|word| separation(word) > 0.0).count();
            let mut extra = 0.0;
            if self.align == Align::Justify && !ends_block && spaced > 0 {
                extra = (room - natural) / spaced as f64;
                // Wider gaps would read as columns.
                if space + extra > 0.9 * size {
                    extra = 0.0;
                }
            }
            let mut x = match self.align {
                Align::Left | Align::Justify => left(number),
                Align::Right => to - natural,
                Align::Center => (from + to - natural) / 2.0,
            };
            let y = baseline(number);
            for (index, word) in row.iter().enumerate() {
                let (part, _, _) = self.row(&word.items, x, y);
                placed.extend(part);
                x += word.width();
                let gap = separation(word);
                // Blanks the PDF stores stay, at the end of the line too.
                let mut at = x;
                for blank in &word.after {
                    let keep = index < gaps || matches!(blank.what, What::Old(_));
                    if let Some(mark) = self.mark(blank).filter(|_| keep) {
                        placed.push(Placed { mark, x: at, y: y + blank.raised });
                        at += blank.width;
                    }
                }
                x += gap + if gap > 0.0 { extra } else { 0.0 };
            }
        }
        Ok(placed)
    }

    /// The block after its last words went away: what is left of their line.
    fn shortened(&self, items: &[Item]) -> Result<Vec<Placed>, String> {
        let Some(line) = items.iter().rev().find(|item| !item.blank).map(|item| item.line) else {
            return Ok(Vec::new());
        };
        if self.align == Align::Left || self.align == Align::Justify {
            return Ok(Vec::new());
        }
        let rest: Vec<Item> = items
            .iter()
            .filter(|item| item.line == line && !matches!(item.what, What::Break { .. }))
            .cloned()
            .collect();
        self.along(line, &rest)
    }

    /// Whether the page is empty where lines are added under the block.
    fn room_below(&self, number: usize, y: f64, from: f64, to: f64) -> Result<(), String> {
        let lines = &self.block.lines;
        let last = &lines[lines.len() - 1];
        let size = last.size;
        let new = Bounds {
            x0: from + 0.05 * size,
            y0: y - 0.25 * size,
            x1: to - 0.05 * size,
            y1: last.y - 0.3 * size,
        };
        let show = self.show(last.glyphs[0]);
        let clip = project(&show.clip.within(&unproject(&self.around.page, show)), show);
        let inside = |outer: &Bounds| {
            outer.x0 <= new.x0 && outer.x1 >= new.x1 && outer.y0 <= new.y0 && outer.y1 >= new.y1
        };
        let apart = |other: &Bounds| {
            other.x1 <= new.x0 || other.x0 >= new.x1 || other.y1 <= new.y0 || other.y0 >= new.y1
        };
        let free = inside(&clip)
            && y - self.around.page.y0 > size
            && self.around.boxes.iter().all(|shape| inside(shape) || apart(shape))
            && self.around.text.iter().all(apart);
        if free {
            return Ok(());
        }
        let count = number + 1 - lines.len();
        Err(format!(
            "The new text needs {count} more line{} and there is no room below it",
            if count == 1 { "" } else { "s" }
        ))
    }
}

#[derive(Default)]
struct Word<'i> {
    items: Vec<&'i Item>,
    /// The blanks and the end of line that follow it.
    after: Vec<&'i Item>,
    breaks: Option<(usize, bool)>,
}

impl Word<'_> {
    fn width(&self) -> f64 {
        let leads: f64 = self.items.iter().skip(1).map(|item| item.lead).sum();
        leads + self.items.iter().map(|item| item.width).sum::<f64>()
    }
}

fn no_room(needs: f64, has: f64) -> String {
    format!(
        "The new text does not fit: it needs {} points and has {}",
        points(needs),
        points(has.max(0.0) - 0.1).max(0.0)
    )
}

/// A box of the page along and above its origin, in the direction of a show's text.
pub(super) fn project(bounds: &Bounds, show: &Show) -> Bounds {
    turn(bounds, show.along, show.up)
}

fn unproject(bounds: &Bounds, show: &Show) -> Bounds {
    turn(bounds, (show.along.0, show.up.0), (show.along.1, show.up.1))
}

fn turn(bounds: &Bounds, along: (f64, f64), up: (f64, f64)) -> Bounds {
    let corners = [
        (bounds.x0, bounds.y0),
        (bounds.x1, bounds.y0),
        (bounds.x0, bounds.y1),
        (bounds.x1, bounds.y1),
    ]
    .map(|(x, y)| (x * along.0 + y * along.1, x * up.0 + y * up.1));
    let of = |pick: fn(f64, f64) -> f64, start: f64, second: bool| {
        corners.iter().map(|corner| if second { corner.1 } else { corner.0 }).fold(start, pick)
    };
    Bounds {
        x0: of(f64::min, f64::INFINITY, false),
        y0: of(f64::min, f64::INFINITY, true),
        x1: of(f64::max, f64::NEG_INFINITY, false),
        y1: of(f64::max, f64::NEG_INFINITY, true),
    }
}

/// The box of a line of text.
pub(super) fn line_bounds(line: &Line) -> Bounds {
    Bounds { x0: line.x0, y0: line.y - 0.2 * line.size, x1: line.x1, y1: line.y + 0.7 * line.size }
}

/// The searched text as the page's is read: one kind of space, and no more than one together.
pub(super) fn searched(text: &str) -> String {
    let mut plain = plain_text(Some(text));
    while plain.contains("  ") {
        plain = plain.replace("  ", " ");
    }
    plain
}
