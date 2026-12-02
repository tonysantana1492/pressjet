//! Painting marks: each one a Form XObject drawn after the page's own content, isolated from
//! whatever graphics state that content leaves behind.

use std::collections::HashSet;
use std::fmt::Write;

use lopdf::content::Content;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use super::StampError;
use super::source::Page;

/// The most operators read from one page's content while looking for saves it leaves open.
pub(super) const MAX_CONTENT_OPERATORS: usize = 1_000_000;
/// The most decoded bytes read from one page's content for the same reason.
const MAX_CONTENT_BYTES: usize = 32 << 20;
/// Appended after the page's content: lopdf's parser stops quietly at a token it cannot read,
/// so the content was read to its end only when this operator comes out last.
const END_OF_CONTENT: &str = "PressjetEndOfContent";

/// A Form XObject with BBox [0 0 width height] and its own Resources, in a y-up space.
pub(super) fn form(
    document: &mut Document,
    width: f32,
    height: f32,
    resources: Dictionary,
    content: Vec<u8>,
) -> ObjectId {
    document.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), width.into(), height.into()],
            "Resources" => resources,
        },
        content,
    ))
}

fn font(base: &str) -> Dictionary {
    dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => base,
        "Encoding" => "WinAnsiEncoding",
    }
}

/// The text as a hexadecimal PDF string of its Latin-1 bytes.
fn hex(text: &str) -> String {
    text.chars().fold(String::from("<"), |out, ch| out + &format!("{:02x}", ch as u8)) + ">"
}

/// How much of a box's width a text of `characters` needs at the smallest size it is drawn.
pub(super) fn text_fits(width: f32, characters: usize) -> bool {
    width - 12.0 >= 6.0 * 1.1 * characters as f32
}

/// A form of the box's size holding `text` as a signing appearance draws a name.
pub(super) fn text_form(document: &mut Document, width: f32, height: f32, text: &str) -> ObjectId {
    let size = ((width - 12.0) / (1.1 * text.chars().count() as f32)).min(12.0);
    let mut content = String::from("q 0 0 ");
    for value in [width, height] {
        push_number(&mut content, value);
    }
    content.push_str("re W n 0.10 0.20 0.32 rg BT /F ");
    push_number(&mut content, size);
    content.push_str("Tf ");
    for value in [6.0, (height - size) / 2.0] {
        push_number(&mut content, value);
    }
    let _ = writeln!(content, "Td {} Tj ET Q", hex(text));
    let resources = dictionary! { "Font" => dictionary! { "F" => font("Helvetica") } };
    form(document, width, height, resources, content.into_bytes())
}

/// A page-sized form with `text` along the page's diagonal, see-through and centred.
pub(super) fn watermark_form(
    document: &mut Document,
    width: f32,
    height: f32,
    text: &str,
) -> ObjectId {
    let characters = text.chars().count() as f32;
    let diagonal = width.hypot(height);
    let size = (0.7 * diagonal / (0.6 * characters)).min(0.25 * width.min(height));
    let angle = height.atan2(width);
    let (sin, cos) = angle.sin_cos();
    let (length, cap) = (0.6 * size * characters, 0.72 * size);
    let origin = (
        width / 2.0 - cos * length / 2.0 + sin * cap / 2.0,
        height / 2.0 - sin * length / 2.0 - cos * cap / 2.0,
    );
    let mut content = String::from("/GS gs 0.80 0.10 0.10 rg BT /F ");
    push_number(&mut content, size);
    content.push_str("Tf ");
    for value in [cos, sin, -sin, cos, origin.0, origin.1] {
        push_number(&mut content, value);
    }
    let _ = writeln!(content, "Tm {} Tj ET", hex(text));
    let resources = dictionary! {
        "Font" => dictionary! { "F" => font("Helvetica-Bold") },
        "ExtGState" => dictionary! { "GS" => dictionary! { "ca" => 0.25 } },
    };
    form(document, width, height, resources, content.into_bytes())
}

/// Appends `forms` to the page, each drawn with its own matrix, after isolating the existing
/// content.
pub(super) fn append(
    document: &mut Document,
    page: ObjectId,
    forms: &[(ObjectId, [f32; 6])],
) -> Result<(), StampError> {
    let (direct, inherited) =
        document.get_page_resources(page).map_err(|_| StampError::InvalidPdf)?;
    let mut resources = match (direct, inherited.first()) {
        (Some(direct), _) => direct.clone(),
        (_, Some(&id)) => document.get_dictionary(id).map_err(|_| StampError::InvalidPdf)?.clone(),
        _ => Dictionary::new(),
    };
    let mut xobjects = match resources.get(b"XObject") {
        Ok(value) => document
            .dereference(value)
            .and_then(|(_, value)| value.as_dict())
            .map_err(|_| StampError::InvalidPdf)?
            .clone(),
        Err(_) => Dictionary::new(),
    };
    let mut names: HashSet<Vec<u8>> = xobjects.iter().map(|(name, _)| name.clone()).collect();
    let mut next_name = 0;
    // Close the saves the content leaves open, then the one opened before it.
    let mut suffix = String::from("\n");
    suffix.push_str(&"Q\n".repeat(open_saves(document, page)? + 1));
    suffix.push_str("/Artifact BMC\n");
    for &(form, matrix) in forms {
        let name = loop {
            next_name += 1;
            let name = format!("PressjetStamp{next_name}");
            if names.insert(name.clone().into_bytes()) {
                break name;
            }
        };
        xobjects.set(name.as_bytes(), form);
        suffix.push_str("q ");
        for value in matrix {
            push_number(&mut suffix, value);
        }
        let _ = writeln!(suffix, "cm /{name} Do Q");
    }
    suffix.push_str("EMC\n");
    resources.set("XObject", xobjects);
    let prefix = document.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    let suffix = document.add_object(Stream::new(Dictionary::new(), suffix.into_bytes()));
    let streams = std::iter::once(prefix)
        .chain(document.get_page_contents(page))
        .chain([suffix])
        .map(Object::Reference)
        .collect::<Vec<_>>();
    let page = document.get_dictionary_mut(page).map_err(|_| StampError::InvalidPdf)?;
    page.set("Resources", resources);
    page.set("Contents", streams);
    Ok(())
}

/// How many `q` the page's content leaves without their `Q`, its streams read joined as a viewer
/// reads them. A `Q` with nothing of the page's to restore is refused: a viewer ignores it on the
/// bare page, but inside the stamp's `q` it would restore that save and the page would draw
/// differently from its preview.
fn open_saves(document: &Document, page: ObjectId) -> Result<usize, StampError> {
    let mut content = Vec::new();
    for id in document.get_page_contents(page) {
        let Ok(stream) = document.get_object(id).and_then(Object::as_stream) else { continue };
        let remaining = MAX_CONTENT_BYTES.saturating_sub(content.len());
        let data = stream
            .decompressed_content_with_limit(remaining)
            .map_err(|_| StampError::UnsupportedPage)?;
        content.extend(data);
        content.push(b'\n');
    }
    content.extend_from_slice(END_OF_CONTENT.as_bytes());
    content.push(b'\n');
    let mut depth = 0usize;
    let mut last = None;
    for (count, operation) in Content::decode_iter(&content).enumerate() {
        if count > MAX_CONTENT_OPERATORS {
            return Err(StampError::UnsupportedPage);
        }
        let operation = operation.map_err(|_| StampError::UnsupportedPage)?;
        match operation.operator.as_str() {
            "q" => depth += 1,
            "Q" => depth = depth.checked_sub(1).ok_or(StampError::UnsupportedPage)?,
            _ => {}
        }
        last = Some(operation.operator);
    }
    if last.as_deref() != Some(END_OF_CONTENT) {
        return Err(StampError::UnsupportedPage);
    }
    Ok(depth)
}

/// local (u, v) y-up inside a box at reader (x, y) of height h → page user space.
pub(super) fn placement(page: &Page, x: f32, y: f32, height: f32) -> [f32; 6] {
    multiply([1.0, 0.0, 0.0, -1.0, x, y + height], page.to_user)
}

/// The affine that applies `first`, then `then`, in PDF's `[a b c d e f]` order.
fn multiply(first: [f32; 6], then: [f32; 6]) -> [f32; 6] {
    let [a, b, c, d, e, f] = first;
    let [p, q, r, s, t, u] = then;
    [
        a * p + b * r,
        a * q + b * s,
        c * p + d * r,
        c * q + d * s,
        e * p + f * r + t,
        e * q + f * s + u,
    ]
}

/// Writes `value` and a space as a content-stream number: plain decimals, at most four places.
pub(super) fn push_number(out: &mut String, value: f32) {
    let rounded = (value * 10_000.0).round() / 10_000.0;
    let text = format!("{rounded:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    out.push_str(if text == "-0" { "0" } else { text });
    out.push(' ');
}
