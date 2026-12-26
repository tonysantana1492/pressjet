//! Painting marks over the pages of an existing PDF: a signature image in its box, a stamp, a
//! watermark. Each mark is a layout node that the engine renders into a box of its own. The box
//! becomes a form XObject drawn over the content of its pages, with the original drawing
//! commands preserved. Small single-use text marks can share the page stream.

use std::collections::{BTreeMap, HashSet};

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use serde_json::{Value, json};

use crate::layout::tree::PAGE_SIDE;
use crate::limits::Limits;
use crate::merge::{inherited, load, references};
use crate::page_paint::{PaintError, Placement, checked_content, paint_page};

const MARK_KEYS: [&str; 6] = ["pages", "x", "y", "width", "height", "content"];
/// A layout page measures at least this many points on each side.
const SMALLEST_PAGE: f64 = *PAGE_SIDE.start() as f64;
/// No box side or coordinate goes beyond the largest page a layout accepts, in points.
const LARGEST: f64 = *PAGE_SIDE.end() as f64;
/// Properties a mark cannot hold. Links and anchors live in annotations and the catalog, which a
/// mark does not carry over; page numbers, page breaks and fixed content would count the pages of
/// the layout the marks are rendered in, not those of the PDF.
const REFUSED_PROPERTIES: [&str; 6] =
    ["href", "id", "pageNumberText", "fixed", "hideOnFirstPage", "break"];
/// PDF readers treat a page without a media box as US Letter.
const LETTER: [f64; 4] = [0.0, 0.0, 612.0, 792.0];

struct Mark<'a> {
    /// Page numbers from 1, or `None` for every page.
    pages: Option<Vec<u32>>,
    /// The box's top left corner, from the top left corner of the page as it is shown, or `None`
    /// to center the box on each page.
    corner: Option<(f64, f64)>,
    width: f64,
    height: f64,
    content: &'a Value,
}

impl Mark<'_> {
    /// The layout page the mark is rendered on. Its box takes the top left corner.
    fn sheet(&self) -> (f64, f64) {
        (self.width.max(SMALLEST_PAGE), self.height.max(SMALLEST_PAGE))
    }
}

/// A page as a reader shows it: its visible box in default user space and how many quarter
/// turns clockwise it is rotated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shown {
    pub left: f64,
    pub bottom: f64,
    pub right: f64,
    pub top: f64,
    pub turns: i64,
}

/// Prepare the same mark layout for a separately loaded print reactor.
pub fn overlay_layout(pdf: &[u8], marks: Option<&Value>, limits: &Limits) -> Result<Value, String> {
    let marks = read_marks(marks, limits)?;
    let document = load(pdf)?;
    if crate::pdf_signature::protected_by_signature(&document) {
        return Err("Overlays require unsigned PDFs".into());
    }
    Ok(stamp_layout(&marks, archival_part(&document).is_some()))
}

/// Paints `marks` over the pages of the unsigned `pdf`, in order, and returns the new PDF.
/// `render` turns the native layout that holds the marks, one page each, into a PDF, with the
/// caller's fonts and images.
pub fn overlay_pdf(
    pdf: &[u8],
    marks: Option<&Value>,
    limits: &Limits,
    render: impl FnOnce(&Value) -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    let marks = read_marks(marks, limits)?;
    let mut document = load(pdf)?;
    if document.encryption_state.is_some() || document.xref_recovery.is_some() {
        return Err("Invalid PDF".into());
    }
    if crate::pdf_signature::protected_by_signature(&document) {
        return Err("Overlays require unsigned PDFs".into());
    }
    let pages = document.get_pages();
    if pages.is_empty() {
        return Err("Invalid PDF".into());
    }
    if pages.len() > limits.maximum_pages {
        return Err("Overlay PDF page budget exceeded".into());
    }
    let mut placed = 0usize;

    for (index, mark) in marks.iter().enumerate() {
        if let Some(missing) =
            mark.pages.iter().flatten().find(|number| !pages.contains_key(*number))
        {
            return Err(format!(
                "Invalid mark: the PDF has no page {missing} at /marks/{index}/pages"
            ));
        }

        placed += mark.pages.as_ref().map_or(pages.len(), Vec::len);
    }

    // Every placement adds drawing operators to a page, so they share the node budget.
    if placed > limits.maximum_nodes {
        return Err("Overlay placement budget exceeded".into());
    }

    let archival = archival_part(&document);

    if archival.is_some_and(|part| part < 2 || !rgb_output_intent(&document)) {
        return Err(
            "Overlays keep PDF/A conformance only from PDF/A-2 on, with an RGB output intent"
                .into(),
        );
    }

    let stamps = render(&stamp_layout(&marks, archival.is_some())).map_err(point_at_marks)?;
    let bounds = marks.iter().map(|mark| {
        let (_, height) = mark.sheet();
        [0.0, height - mark.height, mark.width, height]
    });
    let forms = carry_forms(&mut document, &stamps, bounds)?;
    let mut placements: BTreeMap<u32, (Shown, Vec<Placement>)> = BTreeMap::new();

    for (mark, form) in marks.iter().zip(forms) {
        let all = if mark.pages.is_none() { pages.len() } else { 0 };
        let numbers = mark.pages.iter().flatten().chain(pages.keys().take(all));

        for &number in numbers {
            let (geometry, list) = placements
                .entry(number)
                .or_insert_with(|| (shown(&document, pages[&number]), Vec::new()));
            let matrix = placement(geometry, mark);
            list.push(Placement::artifact(form, matrix));
        }
    }

    for (number, (geometry, list)) in placements {
        let page = pages[&number];
        let (original, saves) =
            checked_content(&document, page, 32 << 20).map_err(|_| "Invalid PDF page content")?;
        if placed == 1
            && archival.is_none()
            && geometry.turns == 0
            && saves == 0
            && inline_text(&mut document, page, &list[0], &original).is_some()
        {
            continue;
        }
        drop(original);
        paint_page(&mut document, page, "PressjetMark", saves, list).map_err(
            |error| match error {
                PaintError::Write => "The PDF could not be written",
                PaintError::Page | PaintError::Reference | PaintError::Content => "Invalid PDF",
            },
        )?;
    }

    let mut output = Vec::new();

    document.prune_objects();
    save_overlay(&mut document, &mut output).map_err(|_| "The PDF could not be written")?;

    if output.len() > limits.maximum_response_bytes {
        return Err("Overlay response budget exceeded".into());
    }

    Ok(output)
}

// Preserve older reader compatibility and never change a PDF/A version.
pub(crate) fn save_overlay(document: &mut Document, output: &mut Vec<u8>) -> std::io::Result<()> {
    if document.version.as_str() >= "1.5" && document.objects.len() >= 12 {
        document.save_modern(output)
    } else {
        document.save_to(output)
    }
}

// A single-use, font-only form can share the page's stream. Keep complex
// graphics in their own resource scope and never duplicate a reused form.
fn inline_text(
    doc: &mut Document,
    page: ObjectId,
    item: &Placement,
    original: &[u8],
) -> Option<()> {
    if original.len() > 4096 || doc.get_page_contents(page).len() != 1 {
        return None;
    }
    let form = doc.get_object(item.appearance.as_reference().ok()?).ok()?.as_stream().ok()?;
    if form.dict.has(b"Group") || form.content.len() > 4096 {
        return None;
    }
    let resources = form.dict.get_deref(b"Resources", doc).ok()?.as_dict().ok()?;
    if resources.iter().any(|(key, _)| !matches!(key.as_slice(), b"Font" | b"ProcSet")) {
        return None;
    }
    let extra = resources.get_deref(b"Font", doc).ok()?.as_dict().ok()?;
    let inherited = inherited(doc, page, b"Resources")?;
    let mut res = doc.dereference(&inherited).ok()?.1.as_dict().ok()?.clone();
    let mut fonts = if res.has(b"Font") {
        res.get_deref(b"Font", doc).ok()?.as_dict().ok()?.clone()
    } else {
        Dictionary::new()
    };
    for (key, value) in extra.iter() {
        if fonts.has(key) {
            return None;
        }
        fonts.set(key.clone(), value.clone());
    }
    res.set("Font", fonts);
    let bbox = form.dict.get(b"BBox").ok()?.as_array().ok()?;
    let [l, b, r, t] = bbox.as_slice() else { return None };
    let (l, b, r, t) =
        (l.as_float().ok()?, b.as_float().ok()?, r.as_float().ok()?, t.as_float().ok()?);
    let [a, shear, c, d, x, y] = item.matrix;
    let stamp = form.decompressed_content_with_limit(16384).ok()?;
    let mut data = b"q\n".to_vec();
    data.extend_from_slice(original);
    data.extend_from_slice(
        format!(
            "Q\n/Artifact BMC q {a} {shear} {c} {d} {x} {y} cm {l} {b} {} {} re W n\n",
            r - l,
            t - b
        )
        .as_bytes(),
    );
    data.extend(stamp);
    data.extend_from_slice(b"\nQ EMC\n");
    let mut stream = Stream::new(Dictionary::new(), data);
    stream.compress().ok()?;
    let id = doc.add_object(stream);
    let page = doc.get_dictionary_mut(page).ok()?;
    page.set("Resources", res);
    page.set("Contents", id);
    Some(())
}

// Repack small generated streams only. Keep every byte of the font,
// including hint programs, copyright and embedding metadata.
fn compact_resource(obj: &mut Object) {
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;
    let Object::Stream(stream) = obj else { return };
    if !(300..=32768).contains(&stream.content.len())
        || stream.dict.get(b"Filter").and_then(Object::as_name).ok() != Some(b"FlateDecode")
        || stream.dict.has(b"DecodeParms")
    {
        return;
    }
    let cmap = stream.dict.get(b"Type").and_then(Object::as_name).ok() == Some(b"CMap");
    if !cmap && stream.dict.len() != 2 {
        return;
    }
    let Ok(mut bytes) = stream.decompressed_content_with_limit(65536) else { return };
    if cmap {
        // Strip only outer DSC comments. Keep the actual character map verbatim.
        if !bytes.starts_with(b"%!PS-Adobe-") {
            return;
        }
        let mut body = bytes.as_slice();
        while body.starts_with(b"%") {
            let Some(end) = body.iter().position(|&byte| byte == b'\n') else { return };
            body = &body[end + 1..];
        }
        if !body.starts_with(b"/CIDInit ") {
            return;
        }
        let body = body.strip_suffix(b"%%EndResource\n%%EOF").unwrap_or(body);
        bytes = body.to_vec();
    } else if !bytes.starts_with(b"\0\x01\0\0") {
        return;
    }
    let mut z = ZlibEncoder::new(Vec::new(), Compression::best());
    if z.write_all(&bytes).is_ok()
        && let Ok(packed) = z.finish()
        && packed.len() < stream.content.len()
    {
        stream.set_content(packed);
    }
}

fn read_marks<'a>(value: Option<&'a Value>, limits: &Limits) -> Result<Vec<Mark<'a>>, String> {
    let list = value
        .and_then(Value::as_array)
        .filter(|list| !list.is_empty() && list.len() <= limits.maximum_pages)
        .ok_or_else(|| {
            format!(
                "Invalid marks: send a list of 1 to {} marks as \"marks\"",
                limits.maximum_pages
            )
        })?;

    list.iter()
        .enumerate()
        .map(|(index, mark)| {
            read_mark(mark, limits).map_err(|(reason, suffix)| {
                format!("Invalid mark: {reason} at /marks/{index}{suffix}")
            })
        })
        .collect()
}

fn read_mark<'a>(value: &'a Value, limits: &Limits) -> Result<Mark<'a>, (String, String)> {
    let fields = value.as_object().ok_or(("a mark is an object".to_string(), String::new()))?;

    if let Some(key) = fields.keys().find(|key| !MARK_KEYS.contains(&key.as_str())) {
        let short: String = key.chars().take(40).collect();

        return Err((format!("unknown field \"{short}\""), String::new()));
    }

    let number = |key: &str, accept: &dyn Fn(f64) -> bool, rule: &str| {
        fields
            .get(key)
            .map(|value| {
                value
                    .as_f64()
                    .filter(|number| accept(*number))
                    .ok_or_else(|| (format!("\"{key}\" must be {rule}"), format!("/{key}")))
            })
            .transpose()
    };
    let side_rule = format!("a length in points above 0 and up to {LARGEST}");
    let coordinate_rule = format!("a number of points from -{LARGEST} to {LARGEST}");
    let side = |key: &str| {
        number(key, &|side| side > 0.0 && side <= LARGEST, &side_rule)?
            .ok_or_else(|| (format!("\"{key}\" is required"), String::new()))
    };
    let coordinate =
        |key: &str| number(key, &|coordinate| coordinate.abs() <= LARGEST, &coordinate_rule);
    let width = side("width")?;
    let height = side("height")?;
    let corner = match (coordinate("x")?, coordinate("y")?) {
        (Some(x), Some(y)) => Some((x, y)),
        (None, None) => None,
        _ => {
            return Err((
                "give both \"x\" and \"y\", or neither to center the box".into(),
                String::new(),
            ));
        }
    };
    let pages = match fields.get("pages") {
        Some(Value::String(all)) if all == "all" => None,
        Some(Value::Array(numbers))
            if !numbers.is_empty() && numbers.len() <= limits.maximum_pages =>
        {
            let mut seen = HashSet::new();
            let numbers: Option<Vec<u32>> = numbers
                .iter()
                .map(|number| {
                    number
                        .as_u64()
                        .and_then(|number| u32::try_from(number).ok())
                        .filter(|number| *number >= 1 && seen.insert(*number))
                })
                .collect();

            Some(numbers.ok_or((
                "\"pages\" must list distinct page numbers from 1".to_string(),
                "/pages".to_string(),
            ))?)
        }
        _ => {
            return Err((
                "\"pages\" must be \"all\" or a list of page numbers".into(),
                "/pages".into(),
            ));
        }
    };
    let content = fields
        .get("content")
        .filter(|content| content.is_object())
        .ok_or(("\"content\" must be a layout node".to_string(), "/content".to_string()))?;

    if let Some((pointer, what)) = refused(content, String::new()) {
        return Err((format!("a mark cannot hold {what}"), format!("/content{pointer}")));
    }

    Ok(Mark { pages, corner, width, height, content })
}

/// The pointer and name of the first thing in `value` a mark cannot hold: a field, or one of the
/// refused properties on any node, table cells included.
fn refused(value: &Value, pointer: String) -> Option<(String, String)> {
    match value {
        Value::Object(fields) => {
            if fields.get("type").and_then(Value::as_str) == Some("field") {
                return Some((pointer, "a field".into()));
            }

            let properties = fields.get("properties").and_then(Value::as_object);
            let set = |key: &&str| {
                properties
                    .and_then(|map| map.get(*key))
                    .is_some_and(|value| !matches!(value, Value::Null | Value::Bool(false)))
            };

            if let Some(key) = REFUSED_PROPERTIES.into_iter().find(set) {
                return Some((format!("{pointer}/properties/{key}"), format!("\"{key}\"")));
            }

            fields.iter().find_map(|(key, value)| {
                refused(value, format!("{pointer}/{}", key.replace('~', "~0").replace('/', "~1")))
            })
        }
        Value::Array(items) => items
            .iter()
            .enumerate()
            .find_map(|(index, item)| refused(item, format!("{pointer}/{index}"))),
        _ => None,
    }
}

/// One layout page per mark, each holding a box of the mark's size with its content centered. For
/// a PDF/A file the marks are rendered as PDF/A-2b, so they follow its rules, such as images
/// without interpolation.
fn stamp_layout(marks: &[Mark], archival: bool) -> Value {
    let pages: Vec<Value> = marks
        .iter()
        .map(|mark| {
            let (width, height) = mark.sheet();

            json!({
                "type": "page",
                "properties": { "size": format!("{width}pt {height}pt"), "style": { "padding": 0 } },
                "children": [{
                    "type": "view",
                    "properties": { "style": {
                        "width": mark.width,
                        "height": mark.height,
                        "justifyContent": "center",
                        "alignItems": "center",
                    } },
                    "children": [mark.content],
                }],
            })
        })
        .collect();

    // The stamp's own metadata is never carried over; a fixed date keeps the output reproducible.
    let properties = if archival {
        json!({ "conformance": "pdf-a-2b", "created": "2000-01-01T00:00:00Z" })
    } else {
        json!({})
    };

    json!({ "type": "document", "properties": properties, "children": pages })
}

/// Layout refusals end with the pointer of the node at fault. Mark `i` is page `/children/i` of
/// the stamp layout and its content `/children/i/children/0/children/0`; the caller wrote them at
/// `/marks/i` and `/marks/i/content`.
fn point_at_marks(reason: String) -> String {
    let rewritten = reason.rsplit_once(" at /children/").and_then(|(message, pointer)| {
        let (index, rest) = pointer.split_once('/').unwrap_or((pointer, ""));
        let index: usize = index.parse().ok()?;
        let content = rest
            .strip_prefix("children/0/children/0")
            .filter(|inner| inner.is_empty() || inner.starts_with('/'))
            .map(|inner| format!("/content{inner}"))
            .unwrap_or_default();

        Some(format!("{message} at /marks/{index}{content}"))
    });

    rewritten.unwrap_or(reason)
}

/// The PDF/A part a file claims in its XMP metadata, under whatever prefix it gives the PDF/A
/// identification namespace. PDF/A keeps that metadata stream unfiltered.
pub(crate) fn archival_part(document: &Document) -> Option<u32> {
    const NAMESPACE: &str = "http://www.aiim.org/pdfa/ns/id/";

    let metadata = document.catalog().ok()?.get(b"Metadata").ok()?;
    let metadata = document.dereference(metadata).ok()?.1.as_stream().ok()?;
    let xmp = metadata.decompressed_content().unwrap_or_else(|_| metadata.content.clone());
    let xmp = String::from_utf8_lossy(&xmp);
    let (before, _) = xmp.split_once(NAMESPACE)?;
    let prefix = before.rsplit_once("xmlns:")?.1.split('=').next()?.trim();
    let property = format!("{prefix}:part");

    xmp.match_indices(&property).find_map(|(at, _)| {
        let rest = xmp[at + property.len()..].trim_start();
        // An element, possibly with attributes, or an attribute; never a closing tag.
        let value = if xmp[..at].ends_with('<') {
            rest.split_once('>')?.1.trim_start()
        } else {
            rest.strip_prefix('=')?.trim_start().strip_prefix(['"', '\''])?
        };

        value.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()
    })
}

/// Whether one of the file's output intents has an RGB profile, which the marks' colors need.
fn rgb_output_intent(document: &Document) -> bool {
    let Ok(catalog) = document.catalog() else { return false };

    catalog
        .get(b"OutputIntents")
        .and_then(|intents| document.dereference(intents))
        .and_then(|(_, intents)| intents.as_array())
        .into_iter()
        .flatten()
        .filter_map(|intent| document.dereference(intent).ok()?.1.as_dict().ok())
        .filter_map(|intent| document.dereference(intent.get(b"DestOutputProfile").ok()?).ok())
        .filter_map(|(_, profile)| profile.as_stream().ok()?.dict.get(b"N").ok()?.as_i64().ok())
        .any(|components| components == 3)
}

/// Moves each page of the rendered `stamps` into `document` as a form XObject that shows its
/// mark's box, and returns the forms in mark order.
pub(crate) fn carry_forms(
    document: &mut Document,
    stamps: &[u8],
    bounds: impl ExactSizeIterator<Item = [f64; 4]>,
) -> Result<Vec<ObjectId>, String> {
    let mut stamps = load(stamps)?;

    stamps.renumber_objects_with(document.max_id + 1);

    let pages: Vec<ObjectId> = stamps.get_pages().into_values().collect();

    if pages.len() != bounds.len() {
        return Err("Invalid mark: each mark's content must fit on one page".into());
    }

    let mut forms = Vec::with_capacity(pages.len());

    for (page, bounds) in pages.into_iter().zip(bounds) {
        let resources =
            inherited(&stamps, page, b"Resources").unwrap_or(Object::Dictionary(Dictionary::new()));
        let mut form = dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "BBox" => bounds.into_iter().map(|bound| Object::from(bound as f32)).collect::<Vec<_>>(),
            "Resources" => resources,
        };

        if let Ok(group) = stamps.get_dictionary(page).and_then(|page| page.get(b"Group")) {
            form.set("Group", group.clone());
        }

        let mut stream = Stream::new(form, stamps.get_page_content(page));

        stream.compress().map_err(|_| "The PDF could not be written")?;
        forms.push(stamps.add_object(stream));
    }

    let mut pending = forms.clone();
    let mut copied = HashSet::new();
    let mut objects = std::mem::take(&mut stamps.objects);

    while let Some(id) = pending.pop() {
        if !copied.insert(id) {
            continue;
        }

        let Some(mut object) = objects.remove(&id) else { continue };

        compact_resource(&mut object);
        references(&object, &mut pending);
        document.objects.insert(id, object);
    }

    document.max_id = document.max_id.max(stamps.max_id);

    // The marks may use what their own PDF version allows, such as transparency.
    let version = |text: &str| text.parse::<f64>().unwrap_or(0.0);

    if version(&stamps.version) > version(&document.version) {
        document.version = stamps.version.clone();
    }

    Ok(forms)
}

/// The visible box of a page (its crop box within its media box) and its rotation.
pub(crate) fn shown(document: &Document, page: ObjectId) -> Shown {
    let rectangle = |key: &[u8]| -> Option<[f64; 4]> {
        let value = inherited(document, page, key)?;
        let array = document.dereference(&value).ok()?.1.as_array().ok()?;

        if array.len() != 4 {
            return None;
        }

        let mut numbers = [0.0; 4];

        for (number, value) in numbers.iter_mut().zip(array) {
            let value = document.dereference(value).ok()?.1.as_float().ok()?;

            *number = f64::from(value);
        }

        if !numbers.iter().all(|number| number.is_finite()) {
            return None;
        }

        let [x0, y0, x1, y1] = numbers;

        Some([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)])
    };
    // As PDF readers do: a missing media box is US Letter, and a crop box is clipped to the media
    // box, which takes its place when they do not overlap.
    let media =
        rectangle(b"MediaBox").filter(|[x0, y0, x1, y1]| x0 < x1 && y0 < y1).unwrap_or(LETTER);
    let crop = rectangle(b"CropBox").map(|crop| {
        [crop[0].max(media[0]), crop[1].max(media[1]), crop[2].min(media[2]), crop[3].min(media[3])]
    });
    let [left, bottom, right, top] =
        crop.filter(|[x0, y0, x1, y1]| x0 < x1 && y0 < y1).unwrap_or(media);
    // A rotation that is not a multiple of 90 degrees is ignored, as readers ignore it.
    let rotation = inherited(document, page, b"Rotate")
        .and_then(|value| document.dereference(&value).ok()?.1.as_float().ok())
        .filter(|rotation| rotation.fract() == 0.0 && (*rotation as i64) % 90 == 0)
        .map_or(0, |rotation| rotation as i64);

    Shown { left, bottom, right, top, turns: rotation.rem_euclid(360) / 90 }
}

/// The matrix that draws a mark's form, whose box is the top left `width` × `height` of its
/// layout page, upright at the mark's place on the page as it is shown.
fn placement(page: &Shown, mark: &Mark) -> [f32; 6] {
    let (width, height) = (page.right - page.left, page.top - page.bottom);
    let (shown_width, shown_height) =
        if page.turns % 2 == 1 { (height, width) } else { (width, height) };
    let (x, y) = mark
        .corner
        .unwrap_or(((shown_width - mark.width) / 2.0, (shown_height - mark.height) / 2.0));
    // How far below the top of the page as shown the bottom of the box lies.
    let below = y + mark.height;
    let [a, b, c, d, e, f] = match page.turns {
        1 => [0.0, 1.0, -1.0, 0.0, page.left + below, page.bottom + x],
        2 => [-1.0, 0.0, 0.0, -1.0, page.right - x, page.bottom + below],
        3 => [0.0, -1.0, 1.0, 0.0, page.right - below, page.top - x],
        _ => [1.0, 0.0, 0.0, 1.0, page.left + x, page.top - below],
    };
    // The box starts above the bottom of its layout page when the page is taller than the box.
    let offset = mark.sheet().1 - mark.height;

    [a, b, c, d, e - c * offset, f - d * offset].map(|number| number as f32)
}

#[cfg(test)]
mod tests {
    use lopdf::content::Content;
    use lopdf::{Dictionary, Document, Object, Stream, dictionary};
    use serde_json::{Value, json};

    use super::{
        Mark, Shown, archival_part, overlay_pdf, placement, point_at_marks, rgb_output_intent,
        shown,
    };
    use crate::limits::Limits;

    const LIMITS: Limits = Limits {
        maximum_pages: 8,
        maximum_pixels: 2_000_000,
        maximum_nodes: 1_000,
        maximum_response_bytes: 1 << 24,
    };

    fn text(words: &str) -> Value {
        json!({ "type": "text", "properties": {}, "children": [words] })
    }

    fn mark<'a>(
        content: &'a Value,
        corner: Option<(f64, f64)>,
        width: f64,
        height: f64,
    ) -> Mark<'a> {
        Mark { pages: None, corner, width, height, content }
    }

    /// Where a point of the mark's box (from its top left, y down) lands in user space.
    fn lands(matrix: [f32; 6], mark: &Mark, (u, v): (f64, f64)) -> (f32, f32) {
        let [a, b, c, d, e, f] = matrix;
        let (x, y) = (u as f32, (mark.sheet().1 - v) as f32);

        (a * x + c * y + e, b * x + d * y + f)
    }

    fn page(turns: i64) -> Shown {
        Shown { left: 10.0, bottom: 20.0, right: 210.0, top: 320.0, turns }
    }

    #[test]
    fn places_the_box_from_the_top_left_corner_of_the_page_as_shown() {
        let content = text("Signed");
        let mark = mark(&content, Some((30.0, 40.0)), 50.0, 20.0);
        let corners = |turns| {
            let matrix = placement(&page(turns), &mark);

            (lands(matrix, &mark, (0.0, 0.0)), lands(matrix, &mark, (50.0, 20.0)))
        };

        // Upright: 30 right of the left edge, 40 below the top.
        assert_eq!(corners(0), ((40.0, 280.0), (90.0, 260.0)));
        // A quarter turn clockwise shows the page's lower left corner at the top left.
        assert_eq!(corners(1), ((50.0, 50.0), (70.0, 100.0)));
        assert_eq!(corners(2), ((180.0, 60.0), (130.0, 80.0)));
        assert_eq!(corners(3), ((170.0, 290.0), (150.0, 240.0)));
    }

    #[test]
    fn centers_a_box_without_a_corner_on_the_page_as_shown() {
        let content = text("VOID");
        let mark = mark(&content, None, 100.0, 40.0);
        let center = |turns| {
            let matrix = placement(&page(turns), &mark);
            let ((x0, y0), (x1, y1)) =
                (lands(matrix, &mark, (0.0, 0.0)), lands(matrix, &mark, (100.0, 40.0)));

            ((x0 + x1) / 2.0, (y0 + y1) / 2.0)
        };

        for turns in 0..4 {
            assert_eq!(center(turns), (110.0, 170.0));
        }
    }

    #[test]
    fn points_layout_refusals_at_the_mark_content() {
        assert_eq!(
            point_at_marks("Invalid visual layout: unknown style at /children/3/children/0/children/0/properties/style".into()),
            "Invalid visual layout: unknown style at /marks/3/content/properties/style"
        );
        assert_eq!(
            point_at_marks("Image pixel budget exceeded".into()),
            "Image pixel budget exceeded"
        );
        assert_eq!(
            point_at_marks("Invalid visual layout: node budget exceeded at /children/1".into()),
            "Invalid visual layout: node budget exceeded at /marks/1"
        );
        assert_eq!(
            point_at_marks(
                "Invalid visual layout: too deep at /children/2/children/0/properties/style".into()
            ),
            "Invalid visual layout: too deep at /marks/2"
        );
    }

    fn overlay(pdf: &[u8], marks: &Value) -> Result<Vec<u8>, String> {
        overlay_pdf(pdf, Some(marks), &LIMITS, |layout| {
            crate::layout::generate(Some(layout), None, &LIMITS)
        })
    }

    fn sample(pages: usize) -> Vec<u8> {
        let page = |number: usize| json!({ "type": "page", "properties": { "size": "A5" }, "children": [text(&format!("Page {number}"))] });
        let layout = json!({ "type": "document", "properties": {}, "children": (1..=pages).map(page).collect::<Vec<_>>() });

        crate::layout::generate(Some(&layout), None, &LIMITS).expect("a sample PDF")
    }

    fn streams(document: &Document, page: lopdf::ObjectId) -> Vec<Vec<u8>> {
        document
            .get_page_contents(page)
            .into_iter()
            .map(|id| {
                document
                    .get_object(id)
                    .and_then(Object::as_stream)
                    .expect("a stream")
                    .content
                    .clone()
            })
            .collect()
    }

    #[test]
    fn draws_each_mark_over_its_pages_and_keeps_their_content() {
        let source = sample(3);
        let marks = json!([
            { "pages": [2], "x": 20, "y": 30, "width": 120, "height": 40, "content": text("Signed") },
            { "pages": "all", "width": 200, "height": 60, "content": text("VOIDED") },
        ]);
        let output = overlay(&source, &marks).expect("an overlaid PDF");
        let (before, after) =
            (Document::load_mem(&source).unwrap(), Document::load_mem(&output).unwrap());

        for (number, painted) in [(1, 1), (2, 2), (3, 1)] {
            let (old, new) = (before.get_pages()[&number], after.get_pages()[&number]);
            let new_streams = streams(&after, new);

            // q, the page's own streams unchanged, then the marks.
            assert_eq!(new_streams[1..new_streams.len() - 1], streams(&before, old)[..]);
            assert_eq!(new_streams[0], b"q\n");

            let marks = Content::decode(new_streams.last().unwrap()).unwrap();
            let drawn =
                marks.operations.iter().filter(|operation| operation.operator == "Do").count();
            let artifacts =
                marks.operations.iter().filter(|operation| operation.operator == "BMC").count();

            assert_eq!((drawn, artifacts), (painted, painted));
        }
    }

    #[test]
    fn single_text_stamp_shares_the_stream_without_overwriting_page_fonts() {
        let mut doc = Document::load_mem(&sample(1)).unwrap();
        let page = doc.get_pages()[&1];
        let content = doc.add_object(Stream::new(Dictionary::new(), b"0 0 20 20 re f\n".to_vec()));
        doc.get_dictionary_mut(page).unwrap().set("Contents", content);
        let marks = json!([{"pages":[1],"width":140,"height":24,"content":text("Approved")}]);
        // The original page already uses the same resource name. Leave it in its own scope.
        let mut input = Vec::new();
        doc.save_to(&mut input).unwrap();
        let fallback = Document::load_mem(&overlay(&input, &marks).unwrap()).unwrap();
        assert_eq!(fallback.get_page_contents(fallback.get_pages()[&1]).len(), 3);
        doc.get_dictionary_mut(page).unwrap().set("Resources", Dictionary::new());
        input.clear();
        doc.save_to(&mut input).unwrap();
        let output = Document::load_mem(&overlay(&input, &marks).unwrap()).unwrap();
        let page = output.get_pages()[&1];
        assert_eq!(output.get_page_contents(page).len(), 1);
        let data = output.get_page_content(page);
        assert!(data.starts_with(b"q\n0 0 20 20 re f\n"));
        let ops = Content::decode(&data).unwrap().operations;
        for expected in ["BMC", "cm", "W", "Tf", "EMC"] {
            assert!(ops.iter().any(|op| op.operator == expected), "{expected}");
        }
    }

    #[test]
    fn refuses_signed_pdfs_missing_pages_and_unknown_fields() {
        let source = sample(1);
        let refused = |marks: Value| overlay(&source, &marks).unwrap_err();
        let mark = |extra: Value| {
            let mut mark = json!({ "pages": [1], "width": 50, "height": 20, "content": text("A") });

            mark.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            json!([mark])
        };

        assert_eq!(
            refused(mark(json!({ "pages": [2] }))),
            "Invalid mark: the PDF has no page 2 at /marks/0/pages"
        );
        assert!(refused(mark(json!({ "x": 10 }))).contains("both \"x\" and \"y\""));
        assert!(
            refused(mark(json!({ "rotate": 45 }))).contains("unknown field \"rotate\" at /marks/0")
        );
        assert!(refused(mark(json!({ "width": 0 }))).ends_with("at /marks/0/width"));
        assert!(refused(mark(json!({ "pages": [1, 1] }))).ends_with("at /marks/0/pages"));
        assert!(refused(json!([])).starts_with("Invalid marks"));
        assert!(
            refused(mark(json!({ "content": { "type": "text", "properties": { "colour": "red" }, "children": ["A"] } })))
                .contains("at /marks/0/content")
        );
        let linked = json!({ "type": "view", "properties": {}, "children": [
            { "type": "text", "properties": { "href": "https://example.test" }, "children": ["A"] }
        ] });
        assert!(
            refused(mark(json!({ "content": linked })))
                .ends_with("at /marks/0/content/children/0/properties/href")
        );
        let cell = json!({ "type": "table", "properties": { "columns": ["A"], "rows": [[
            { "type": "text", "properties": { "href": "https://example.test" }, "children": ["A"] }
        ]] }, "children": [] });
        assert!(
            refused(mark(json!({ "content": cell })))
                .ends_with("at /marks/0/content/properties/rows/0/0/properties/href")
        );
        let numbered = json!({ "type": "text", "properties": { "pageNumberText": "{pageNumber}" }, "children": [] });
        assert!(
            refused(mark(json!({ "content": numbered })))
                .contains("a mark cannot hold \"pageNumberText\"")
        );
        let unfixed =
            json!({ "type": "text", "properties": { "fixed": false }, "children": ["A"] });
        assert!(overlay(&source, &mark(json!({ "content": unfixed }))).is_ok());

        let mut signed = Document::load_mem(&source).unwrap();
        let signature = signed.add_object(dictionary! { "Type" => "Sig", "ByteRange" => vec![0.into(), 1.into(), 2.into(), 3.into()] });
        let catalog = signed.catalog_mut().unwrap();

        catalog.set("Signature", signature);

        let mut bytes = Vec::new();

        signed.save_to(&mut bytes).unwrap();
        assert_eq!(
            overlay(&bytes, &mark(json!({}))).unwrap_err(),
            "Overlays require unsigned PDFs"
        );
    }

    #[test]
    fn restores_the_graphics_state_before_painting_marks() {
        let mut document = Document::load_mem(&sample(1)).unwrap();
        let page = document.get_pages()[&1];
        let saves =
            document.add_object(Stream::new(Dictionary::new(), b"q q 1 0 0 1 20 20 cm\n".to_vec()));
        let contents: Vec<Object> = std::iter::once(saves)
            .chain(document.get_page_contents(page))
            .map(Object::Reference)
            .collect();
        document.get_dictionary_mut(page).unwrap().set("Contents", contents);
        let mut input = Vec::new();
        document.save_to(&mut input).unwrap();
        let marks =
            json!([{ "pages": "all", "width": 80, "height": 40, "content": text("Draft") }]);
        let output = Document::load_mem(&overlay(&input, &marks).unwrap()).unwrap();
        let streams = output.get_page_contents(output.get_pages()[&1]);
        let suffix = output.get_object(*streams.last().unwrap()).unwrap().as_stream().unwrap();
        let operations = Content::decode(&suffix.content).unwrap().operations;
        assert_eq!(operations.iter().take_while(|op| op.operator == "Q").count(), 3);
    }

    #[test]
    fn keeps_the_box_upright_on_rotated_pages() {
        let source = sample(1);
        let mut document = Document::load_mem(&source).unwrap();
        let page = document.get_pages()[&1];

        document.get_dictionary_mut(page).unwrap().set("Rotate", 90);

        let mut rotated = Vec::new();

        document.save_to(&mut rotated).unwrap();

        let marks = json!([{ "pages": [1], "x": 0, "y": 0, "width": 100, "height": 50, "content": text("A") }]);
        let output = overlay(&rotated, &marks).unwrap();
        let output = Document::load_mem(&output).unwrap();
        let page = output.get_pages()[&1];
        let last = *output.get_page_contents(page).last().unwrap();
        let content =
            Content::decode(&output.get_object(last).unwrap().as_stream().unwrap().content)
                .unwrap();
        let matrix =
            content.operations.iter().find(|operation| operation.operator == "cm").unwrap();
        let numbers: Vec<f32> =
            matrix.operands.iter().map(|number| number.as_float().unwrap()).collect();

        // A quarter turn: the box's lower left corner as shown, 50 below the top left, is the
        // media box's point (50, 0).
        assert_eq!(numbers, [0.0, 1.0, -1.0, 0.0, 50.0, 0.0]);
    }

    fn one_page(pages: lopdf::Dictionary, page: lopdf::Dictionary) -> (Document, lopdf::ObjectId) {
        let mut document = Document::with_version("1.7");
        let pages_id = document.new_object_id();
        let mut page = page;

        page.set("Type", "Page");
        page.set("Parent", pages_id);

        let page_id = document.add_object(page);
        let mut pages = pages;

        pages.set("Type", "Pages");
        pages.set("Kids", vec![page_id.into()]);
        pages.set("Count", 1);
        document.objects.insert(pages_id, Object::Dictionary(pages));

        (document, page_id)
    }

    fn numbers(values: [f32; 4]) -> Object {
        Object::Array(values.into_iter().map(Object::from).collect())
    }

    #[test]
    fn reads_the_visible_box_and_rotation_as_readers_do() {
        let read = |pages, page| {
            let (document, id) = one_page(pages, page);

            shown(&document, id)
        };
        let shown_box = |left, bottom, right, top, turns| Shown { left, bottom, right, top, turns };

        // Inherited media box and rotation; a crop box larger than the media box is clipped.
        assert_eq!(
            read(
                dictionary! { "MediaBox" => numbers([100.0, 50.0, 712.0, 842.0]), "Rotate" => -90 },
                dictionary! { "CropBox" => numbers([0.0, 0.0, 2000.0, 2000.0]) },
            ),
            shown_box(100.0, 50.0, 712.0, 842.0, 3)
        );
        // A crop box outside the media box gives way to it; no media box is US Letter.
        assert_eq!(
            read(
                dictionary! {},
                dictionary! { "CropBox" => numbers([700.0, 800.0, 900.0, 1000.0]) }
            ),
            shown_box(0.0, 0.0, 612.0, 792.0, 0)
        );
        assert_eq!(
            read(dictionary! {}, dictionary! { "Rotate" => Object::Real(90.0) }),
            shown_box(0.0, 0.0, 612.0, 792.0, 1)
        );
        // Readers ignore a rotation that is not a right angle.
        assert_eq!(
            read(dictionary! {}, dictionary! { "Rotate" => 45 }),
            shown_box(0.0, 0.0, 612.0, 792.0, 0)
        );
    }

    #[test]
    fn reads_the_pdf_a_claim_and_the_output_intent() {
        let file = |description: &str, components: Option<i64>| {
            let (mut document, _) = one_page(dictionary! {}, dictionary! {});
            let xmp =
                format!("<x:xmpmeta><rdf:RDF><rdf:Description {description}</rdf:RDF></x:xmpmeta>");
            let metadata = document.add_object(lopdf::Stream::new(
                dictionary! { "Type" => "Metadata" },
                xmp.into_bytes(),
            ));
            let mut catalog = dictionary! { "Type" => "Catalog", "Metadata" => metadata };

            if let Some(components) = components {
                let profile = document
                    .add_object(lopdf::Stream::new(dictionary! { "N" => components }, Vec::new()));

                catalog.set(
                    "OutputIntents",
                    vec![Object::Dictionary(
                        dictionary! { "S" => "GTS_PDFA1", "DestOutputProfile" => profile },
                    )],
                );
            }

            let catalog = document.add_object(catalog);

            document.trailer.set("Root", catalog);
            (archival_part(&document), rgb_output_intent(&document))
        };
        let namespace = "http://www.aiim.org/pdfa/ns/id/";

        assert_eq!(
            file(&format!("xmlns:pdfaid=\"{namespace}\" pdfaid:part=\"2\"/>"), Some(3)),
            (Some(2), true)
        );
        assert_eq!(
            file(&format!("xmlns:pdfa='{namespace}' pdfa:part = '1'/>"), Some(3)),
            (Some(1), true)
        );
        assert_eq!(
            file(
                &format!("xmlns:id=\"{namespace}\"><id:part>3</id:part></rdf:Description>"),
                Some(4)
            ),
            (Some(3), false)
        );
        assert_eq!(
            file(
                &format!(
                    "xmlns:pdfaid=\"{namespace}\"><pdfaid:part rdf:datatype=\"x\">1</pdfaid:part></rdf:Description>"
                ),
                Some(3)
            ),
            (Some(1), true)
        );
        assert_eq!(file("xmlns:dc=\"http://purl.org/dc/elements/1.1/\"/>", None), (None, false));
    }

    #[test]
    fn marks_on_a_pdf_a_file_follow_pdf_a() {
        let layout = json!({ "type": "document",
            "properties": { "conformance": "pdf-a-2b", "created": "2026-01-01T00:00:00Z" },
            "children": [{ "type": "page", "properties": {}, "children": [text("Lease")] }] });
        let archival = crate::layout::generate(Some(&layout), None, &LIMITS).expect("a PDF/A file");
        let signature = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
        let marks = json!([{ "pages": [1], "x": 72, "y": 72, "width": 160, "height": 40,
            "content": { "type": "image", "properties": { "src": signature, "style": { "width": 160, "height": 40 } }, "children": [] } }]);
        let marked =
            Document::load_mem(&overlay(&archival, &marks).expect("an overlaid PDF/A file"))
                .unwrap();
        let images: Vec<_> = marked
            .objects
            .values()
            .filter_map(|object| object.as_stream().ok())
            .filter(|stream| {
                stream
                    .dict
                    .get(b"Subtype")
                    .and_then(Object::as_name)
                    .is_ok_and(|name| name == b"Image")
            })
            .collect();

        // PDF/A forbids interpolated images (ISO 19005-2, 6.2.8).
        assert!(!images.is_empty());
        assert!(
            images
                .iter()
                .all(|image| !matches!(image.dict.get(b"Interpolate"), Ok(Object::Boolean(true))))
        );
    }
}
