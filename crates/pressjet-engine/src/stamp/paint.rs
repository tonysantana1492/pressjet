//! Painting marks: each one a Form XObject drawn after the page's own content, isolated from
//! whatever graphics state that content leaves behind.

use std::fmt::Write;

use lopdf::{Dictionary, Document, ObjectId, Stream, dictionary};

use super::StampError;
use super::source::Page;
use crate::page_paint::{PaintError, Placement, open_saves, paint_page};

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

/// Paint a signature as vector strokes inside the assigned box.
pub(super) fn ink_form(
    document: &mut Document,
    width: f32,
    height: f32,
    drawing: &crate::envelope::cloud_fields::SignatureDrawing,
) -> ObjectId {
    let mut content = String::from("q 0.10 0.20 0.32 RG 1.2 w 1 J 1 j\n");
    let fitted_width = (width - 6.0).min((height - 6.0) * 3.0);
    let fitted_height = fitted_width / 3.0;
    let left = (width - fitted_width) / 2.0;
    let bottom = (height - fitted_height) / 2.0;
    for stroke in &drawing.0 {
        for (index, [x, y]) in stroke.iter().copied().enumerate() {
            push_number(&mut content, left + fitted_width * f32::from(x) / 1000.0);
            push_number(&mut content, bottom + fitted_height * f32::from(1000 - y) / 1000.0);
            content.push_str(if index == 0 { "m " } else { "l " });
        }
        content.push_str("S\n");
    }
    content.push_str("Q\n");
    form(document, width, height, Dictionary::new(), content.into_bytes())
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
    let saves = open_saves(document, page).map_err(|_| StampError::UnsupportedPage)?;
    let placements =
        forms.iter().map(|&(form, matrix)| Placement::artifact(form, matrix)).collect();
    paint_page(document, page, "PressjetStamp", saves, placements).map_err(|error| match error {
        PaintError::Page | PaintError::Reference => StampError::InvalidPdf,
        PaintError::Content => StampError::UnsupportedPage,
        PaintError::Write => StampError::WriteFailed,
    })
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
