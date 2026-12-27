//! Changes text a PDF already shows. A PDF holds drawn glyphs, not words, so the lines and
//! paragraphs are worked out first; the new text then takes the place, the font and the color of
//! the old, and what follows it on the line or in the paragraph moves to make room.

mod apply;
mod blocks;
mod flow;
mod lexer;
mod pdf_font;
mod scene;
mod substitute;

use std::collections::BTreeMap;
use std::ops::Range;

use lopdf::{Document, ObjectId};
use serde_json::{Map, Value, json};

use crate::Limits;
use crate::fonts::{FontCatalog, with_font_catalog};
use crate::merge::load;
use crate::overlay::{Shown, save_overlay, shown};
use crate::pdf_signature::protected_by_signature;

use blocks::{Align, Block, Page, Source};
use flow::{Flow, Surroundings, line_bounds, project, searched};
use scene::{Bounds, Scene, read_page};
use substitute::Substitutes;

const MAX_EDITS: usize = 256;
const MAX_FIND: usize = 2_000;
const MAX_REPLACE: usize = 10_000;
/// Limit cumulative expanded replacement text before allocating copies or glyphs.
const MAX_EDIT_EXPANSION_BYTES: usize = 1 << 20;
/// The widest margin a page is taken to have, in points, where its text does not show one.
const MARGIN: f64 = 36.0;

const EDIT_KEYS: [&str; 7] = ["page", "find", "replace", "occurrence", "all", "block", "align"];

struct Edit {
    page: u32,
    find: String,
    replace: String,
    occurrence: Option<usize>,
    all: bool,
    block: Option<usize>,
    align: Option<Align>,
}

fn read_edits(value: Option<&Value>) -> Result<Vec<Edit>, String> {
    let list = value
        .and_then(Value::as_array)
        .filter(|list| !list.is_empty() && list.len() <= MAX_EDITS)
        .ok_or_else(|| {
            format!("Invalid edits: send a list of 1 to {MAX_EDITS} edits as \"edits\"")
        })?;
    list.iter()
        .enumerate()
        .map(|(index, edit)| {
            read_edit(edit)
                .map_err(|(reason, at)| format!("Invalid edit: {reason} at /edits/{index}{at}"))
        })
        .collect()
}

fn read_edit(value: &Value) -> Result<Edit, (String, String)> {
    let fields = value.as_object().ok_or(("an edit is an object".to_string(), String::new()))?;
    if let Some(key) = fields.keys().find(|key| !EDIT_KEYS.contains(&key.as_str())) {
        let short: String = key.chars().take(40).collect();
        return Err((format!("unknown field \"{short}\""), String::new()));
    }
    let wrong = |key: &str, rule: &str| (format!("\"{key}\" must be {rule}"), format!("/{key}"));
    let whole = |key: &str, least: u64| {
        fields
            .get(key)
            .map(|value| {
                value
                    .as_u64()
                    .filter(|number| (least..=1_000_000).contains(number))
                    .ok_or_else(|| wrong(key, &format!("a whole number from {least}")))
            })
            .transpose()
    };
    let text = |key: &str, most: usize| {
        fields
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| text.len() <= most && !text.chars().any(char::is_control))
            .ok_or_else(|| wrong(key, &format!("text of at most {most} bytes without line breaks")))
    };
    let page = whole("page", 1)?.ok_or_else(|| wrong("page", "a whole number from 1"))?;
    let find = searched(text("find", MAX_FIND)?);
    if find.trim().is_empty() {
        return Err(wrong("find", "text with at least one visible character"));
    }
    let all = match fields.get("all") {
        None => false,
        Some(all) => all.as_bool().ok_or_else(|| wrong("all", "true or false"))?,
    };
    let occurrence = whole("occurrence", 1)?.map(|number| number as usize);
    if all && occurrence.is_some() {
        return Err(("send \"occurrence\" or \"all\", not both".into(), String::new()));
    }
    let align = match fields.get("align").map(Value::as_str) {
        None | Some(Some("auto")) => None,
        Some(Some("left")) => Some(Align::Left),
        Some(Some("right")) => Some(Align::Right),
        Some(Some("center")) => Some(Align::Center),
        Some(_) => return Err(wrong("align", "\"auto\", \"left\", \"right\" or \"center\"")),
    };
    Ok(Edit {
        page: page as u32,
        find,
        replace: searched(text("replace", MAX_REPLACE)?),
        occurrence,
        all,
        block: whole("block", 0)?.map(|number| number as usize),
        align,
    })
}

fn open(pdf: &[u8], limits: &Limits) -> Result<(Document, BTreeMap<u32, ObjectId>), String> {
    let document = load(pdf)?;
    if document.xref_recovery.is_some() {
        return Err("Invalid PDF".into());
    }
    let pages = document.get_pages();
    if pages.is_empty() {
        return Err("Invalid PDF".into());
    }
    if pages.len() > limits.maximum_pages {
        return Err("PDF page budget exceeded".into());
    }
    Ok((document, pages))
}

/// Why a block's text cannot be edited.
fn hidden(scene: &Scene, geometry: &Shown, block: &Block) -> Option<&'static str> {
    let page = page_bounds(geometry);
    let mut glyphs = block.lines.iter().flat_map(|line| &line.glyphs);
    if glyphs.clone().all(|glyph| scene.shows[scene.glyphs[*glyph].show].invisible) {
        return Some("hidden");
    }
    let outside = glyphs.all(|glyph| {
        let glyph = &scene.glyphs[*glyph];
        let show = &scene.shows[glyph.show];
        let clip = project(&show.clip.within(&page), show);
        clip.is_empty()
            || glyph.x + glyph.advance <= clip.x0
            || glyph.x >= clip.x1
            || glyph.y + 0.7 * show.height() <= clip.y0
            || glyph.y >= clip.y1
    });
    if outside {
        return Some("clipped");
    }
    let lost = block
        .lines
        .iter()
        .flat_map(|line| &line.glyphs)
        .any(|glyph| scene.objects[scene.shows[scene.glyphs[*glyph].show].object].lost);
    lost.then_some("font")
}

/// Whether some text uses a font that does not say how to read or measure it.
fn unreadable(scene: &Scene) -> bool {
    scene.shows.iter().any(|show| scene.fonts[show.font].problem.is_some())
        || scene.glyphs.iter().any(|glyph| glyph.text.is_none())
}

fn page_bounds(geometry: &Shown) -> Bounds {
    Bounds { x0: geometry.left, y0: geometry.bottom, x1: geometry.right, y1: geometry.top }
}

/// What surrounds `block`, in the direction of its text.
fn surroundings(scene: &Scene, page: &Page, geometry: &Shown, number: usize) -> Surroundings {
    let block = &page.blocks[number];
    let show = |block: &Block| &scene.shows[scene.glyphs[block.lines[0].glyphs[0]].show];
    let own = show(block);
    let around = project(&page_bounds(geometry), own);
    let straight = block.angle % 900 == 0;
    let text: Vec<Bounds> = page
        .blocks
        .iter()
        .enumerate()
        .filter(|(index, other)| {
            *index != number && other.angle == block.angle && !show(other).invisible
        })
        .flat_map(|(_, other)| other.lines.iter().map(line_bounds))
        .collect();
    let (start, end) = text
        .iter()
        .copied()
        .chain(block.lines.iter().map(line_bounds))
        .filter(|line| line.x0 >= around.x0 && line.x1 <= around.x1)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(start, end), line| {
            (start.min(line.x0), end.max(line.x1))
        });
    // Pages usually have the same margin on both sides.
    let margin = start - around.x0;
    let margin = if margin <= 0.2 * (around.x1 - around.x0) { margin } else { MARGIN };
    Surroundings {
        page: around,
        margins: (start.min(around.x0 + MARGIN), end.max(around.x1 - margin)),
        boxes: if straight {
            scene.boxes.iter().map(|shape| project(shape, own)).collect()
        } else {
            Vec::new()
        },
        text,
    }
}

/// The places on the page the edit asks for, by block.
fn matches(
    scene: &Scene,
    page: &Page,
    geometry: &Shown,
    edit: &Edit,
) -> Result<BTreeMap<usize, Vec<Range<usize>>>, String> {
    if let Some(block) = edit.block.filter(|block| *block >= page.blocks.len()) {
        return Err(format!("Page {} has no text block {block}", edit.page));
    }
    let mut found = Vec::new();
    let mut refused = None;
    for (index, block) in page.blocks.iter().enumerate() {
        if edit.block.is_some_and(|wanted| wanted != index) || !block.text.contains(&edit.find) {
            continue;
        }
        if let Some(reason) = hidden(scene, geometry, block) {
            refused = Some(reason);
            continue;
        }
        found.extend(
            block.text.match_indices(&edit.find).map(|(at, text)| (index, at..at + text.len())),
        );
    }
    let page_number = edit.page;
    let count = found.len();
    if count == 0 {
        return Err(match refused {
            Some("hidden") => format!(
                "The text is on page {page_number} only as invisible text over an image, as in \
                 a scan; changing it would not change what the page shows"
            ),
            Some("clipped") => format!("The text is on page {page_number} but it is not visible"),
            Some(_) => "This text is mixed with text in a font that cannot be measured".into(),
            None if unreadable(scene) => {
                format!(
                    "The text was not found on page {page_number}, which has text in a font \
                     that cannot be read"
                )
            }
            None => format!("The text was not found on page {page_number}"),
        });
    }
    let chosen = match edit.occurrence {
        Some(number) if number > count => {
            return Err(format!("The text is on page {page_number} {count} times"));
        }
        Some(number) => vec![found.swap_remove(number - 1)],
        None if edit.all || count == 1 => found,
        None => {
            return Err(format!(
                "The text is on page {page_number} {count} times: send \"occurrence\", \"all\" \
                 or a longer \"find\""
            ));
        }
    };
    let mut blocks: BTreeMap<usize, Vec<Range<usize>>> = BTreeMap::new();
    for (block, range) in chosen {
        blocks.entry(block).or_default().push(range);
    }
    Ok(blocks)
}

fn change_page(
    document: &mut Document,
    page: ObjectId,
    edit: &Edit,
    substitute: bool,
    substitutes: &mut Substitutes,
    remaining: &mut usize,
) -> Result<(), String> {
    let geometry = shown(document, page);
    let (stored, stale) = {
        let scene = read_page(document, page)?;
        let found = blocks::find(&scene, (geometry.left, geometry.right));
        let mut changes = Vec::new();
        let matching = matches(&scene, &found, &geometry, edit)?;
        let count = matching.values().map(Vec::len).sum::<usize>();
        let bytes =
            count.checked_mul(edit.replace.len()).ok_or("Text edit expansion budget exceeded")?;
        *remaining = remaining.checked_sub(bytes).ok_or("Text edit expansion budget exceeded")?;
        for (number, ranges) in matching {
            let block = &found.blocks[number];
            let around = surroundings(&scene, &found, &geometry, number);
            let mut flow = Flow {
                scene: &scene,
                block,
                around: &around,
                substitutes,
                substitute,
                align: edit.align.unwrap_or(block.align),
            };
            let ranges: Vec<_> =
                ranges.into_iter().map(|range| (range, edit.replace.clone())).collect();
            changes.push(flow.replace(&ranges)?);
        }
        if changes.iter().all(|change| change.touched.is_empty() && change.placed.is_empty()) {
            return Ok(());
        }
        let rewritten = apply::rewrite(document, &scene, substitutes, &found.twins, &changes)?;
        let stale = apply::stale_elements(document, &scene, page, &rewritten.stale);
        (rewritten.store(document, &scene, &mut || substitutes.new_id())?, stale)
    };
    substitutes.sync(document);
    stored.write(document, page)?;
    for element in stale {
        if let Ok(element) = document.get_dictionary_mut(element) {
            element.remove(b"ActualText");
        }
    }
    substitutes.sync(document);
    substitutes.write(document)
}

/// Replaces text of the unsigned `pdf` where it stands and returns the new PDF. The old text is
/// no longer in the file, but this is not a redaction: pictures, notes, bookmarks and metadata
/// that repeat it stay.
///
/// `edits` is a list of `{ page, find, replace }`, applied in order. `missing` says what to do
/// when the PDF's own font lacks a character: fail (`"error"`) or use a similar font
/// (`"substitute"`).
pub fn edit_text(
    pdf: &[u8],
    edits: Option<&Value>,
    missing: Option<&Value>,
    limits: &Limits,
) -> Result<Vec<u8>, String> {
    let edits = read_edits(edits)?;
    let substitute = match missing.map(Value::as_str) {
        None | Some(Some("error")) => false,
        Some(Some("substitute")) => true,
        Some(_) => {
            return Err("Invalid \"onMissingGlyph\": send \"error\" or \"substitute\"".into());
        }
    };
    let (mut document, pages) = open(pdf, limits)?;
    if protected_by_signature(&document) {
        return Err("Text edits require unsigned PDFs".into());
    }
    let mut substitutes = Substitutes::new(&document);
    let mut remaining = MAX_EDIT_EXPANSION_BYTES.min(limits.maximum_response_bytes);
    for (index, edit) in edits.iter().enumerate() {
        let page = pages.get(&edit.page).ok_or_else(|| {
            format!("Invalid edit: the PDF has no page {} at /edits/{index}/page", edit.page)
        })?;
        change_page(&mut document, *page, edit, substitute, &mut substitutes, &mut remaining)
            .map_err(|reason| format!("{reason} at /edits/{index}"))?;
    }

    let mut output = Vec::new();
    document.prune_objects();
    save_overlay(&mut document, &mut output).map_err(|_| "The PDF could not be written")?;
    if output.len() > limits.maximum_response_bytes {
        return Err("Text edit response budget exceeded".into());
    }
    Ok(output)
}

/// [`edit_text`] with the fonts of `catalog` to substitute from.
pub fn edit_text_with_fonts(
    pdf: &[u8],
    edits: &Value,
    substitute: bool,
    catalog: &FontCatalog,
    limits: &Limits,
) -> Result<Vec<u8>, String> {
    let missing = json!(if substitute { "substitute" } else { "error" });
    with_font_catalog(Some(catalog), None, || edit_text(pdf, Some(edits), Some(&missing), limits))
}

/// A box of the page as a reader shows it: points from the top left corner.
fn displayed(geometry: &Shown, corners: [(f64, f64); 2]) -> [f64; 4] {
    let Shown { left, bottom, right, top, turns } = *geometry;
    let [(ax, ay), (bx, by)] = corners.map(|(x, y)| match turns {
        1 => (y - bottom, x - left),
        2 => (right - x, y - bottom),
        3 => (top - y, right - x),
        _ => (x - left, top - y),
    });
    let round = |value: f64| (value * 100.0).round() / 100.0;
    [round(ax.min(bx)), round(ay.min(by)), round((ax - bx).abs()), round((ay - by).abs())]
}

fn boxed(mut fields: Map<String, Value>, [x, y, width, height]: [f64; 4]) -> Value {
    for (key, value) in [("x", x), ("y", y), ("width", width), ("height", height)] {
        fields.insert(key.into(), json!(value));
    }
    Value::Object(fields)
}

fn describe(scene: &Scene, geometry: &Shown, index: usize, block: &Block) -> Value {
    let mut corners = [(f64::INFINITY, f64::INFINITY), (f64::NEG_INFINITY, f64::NEG_INFINITY)];
    let mut lines = Vec::new();
    for (number, line) in block.lines.iter().enumerate() {
        let show = &scene.shows[scene.glyphs[line.glyphs[0]].show];
        let font = &scene.fonts[line.font];
        let page =
            |x: f64, y: f64| (show.along.0 * x + show.up.0 * y, show.along.1 * x + show.up.1 * y);
        let (low, high) = (line.y + font.descent * line.size, line.y + font.ascent * line.size);
        let around =
            [page(line.x0, low), page(line.x1, low), page(line.x0, high), page(line.x1, high)]
                .into_iter()
                .fold(
                    [(f64::INFINITY, f64::INFINITY), (f64::NEG_INFINITY, f64::NEG_INFINITY)],
                    |[low, high], (x, y)| {
                        [(low.0.min(x), low.1.min(y)), (high.0.max(x), high.1.max(y))]
                    },
                );
        corners = [
            (corners[0].0.min(around[0].0), corners[0].1.min(around[0].1)),
            (corners[1].0.max(around[1].0), corners[1].1.max(around[1].1)),
        ];
        let text: String = block
            .units
            .iter()
            .filter(|unit| unit.line == number && unit.source != Source::Break)
            .map(|unit| &block.text[unit.text.clone()])
            .collect();
        let fields = Map::from_iter([("text".to_string(), json!(text.trim()))]);
        lines.push(boxed(fields, displayed(geometry, around)));
    }

    // The font of most of the block's text.
    let main = block
        .lines
        .iter()
        .max_by(|a, b| (a.x1 - a.x0).total_cmp(&(b.x1 - b.x0)))
        .unwrap_or(&block.lines[0]);
    let font = &scene.fonts[main.font];
    // Keep edit selection range-specific. A block with a protected span cannot be
    // advertised as freely editable, but a separate unprotected match may still be edited.
    let reason = hidden(scene, geometry, block).or_else(|| {
        let shared = block.lines.iter().flat_map(|line| &line.glyphs).any(|glyph| {
            let show = &scene.shows[scene.glyphs[*glyph].show];
            show.mark.is_some_and(|index| scene.marks[index].shared_actual_text)
        });
        shared.then_some("shared-actual-text")
    });
    let mut fields = Map::from_iter([
        ("index".to_string(), json!(index)),
        ("text".to_string(), json!(block.text.trim())),
        ("align".to_string(), json!(block.align.name())),
        ("editable".to_string(), json!(reason.is_none())),
        (
            "font".to_string(),
            json!({
                "name": font.name,
                "size": (main.size * 100.0).round() / 100.0,
                "bold": font.bold,
                "italic": font.italic,
            }),
        ),
        ("lines".to_string(), Value::Array(lines)),
    ]);
    if let Some(reason) = reason {
        fields.insert("reason".into(), json!(reason));
    }
    boxed(fields, displayed(geometry, corners))
}

/// The text blocks of each page with their place and font, as [`edit_text`] finds them. Boxes
/// are in points from the top left corner of the page as it is shown.
pub fn read_text(pdf: &[u8], options: Option<&Value>, limits: &Limits) -> Result<Value, String> {
    const RULE: &str = "Invalid options: send {\"pages\": [1, 2]} or nothing";
    let wanted = match options {
        None => None,
        Some(options) => {
            let fields = options.as_object().ok_or(RULE)?;
            if fields.keys().any(|key| key != "pages") {
                return Err(RULE.into());
            }
            fields
                .get("pages")
                .map(|list| {
                    list.as_array()
                        .filter(|list| !list.is_empty() && list.len() <= limits.maximum_pages)?
                        .iter()
                        .map(|page| page.as_u64().and_then(|page| u32::try_from(page).ok()))
                        .collect::<Option<Vec<u32>>>()
                })
                .map(|list| list.ok_or(RULE))
                .transpose()?
        }
    };
    let (document, pages) = open(pdf, limits)?;
    let numbers = wanted.unwrap_or_else(|| pages.keys().copied().collect());
    let mut list = Vec::new();
    let mut size = 0;
    for number in numbers {
        let page = *pages.get(&number).ok_or_else(|| format!("The PDF has no page {number}"))?;
        let geometry = shown(&document, page);
        let scene = read_page(&document, page)?;
        let found = blocks::find(&scene, (geometry.left, geometry.right));
        let blocks: Vec<Value> = found
            .blocks
            .iter()
            .enumerate()
            .map(|(index, block)| describe(&scene, &geometry, index, block))
            .collect();
        let [_, _, width, height] = displayed(
            &geometry,
            [(geometry.left, geometry.bottom), (geometry.right, geometry.top)],
        );
        let page = json!({
            "page": number,
            "width": width,
            "height": height,
            "unreadableText": unreadable(&scene),
            "blocks": blocks,
        });
        size += page.to_string().len();
        if size > limits.maximum_response_bytes {
            return Err("Text response budget exceeded: ask for fewer \"pages\"".into());
        }
        list.push(page);
    }
    Ok(json!({ "version": 1, "pages": list }))
}

#[cfg(test)]
mod tests;
