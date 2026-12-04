//! Visible signature appearances: form XObjects drawn in the signature widget's rectangle.
//!
//! Two sources: a few lines of text in Helvetica inside a thin frame, built here, or the first
//! page of a caller-supplied PDF, which lets the layout engine draw any design with embedded
//! fonts (required for PDF/A, and for scripts WinAnsi cannot encode).

use std::collections::HashMap;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use crate::error::{Error, Result};

/// What a visible signature shows.
#[derive(Clone, Debug)]
pub enum Appearance {
    /// Lines of text, sized to fit the rectangle. Characters outside WinAnsi show as `?`.
    Text(Vec<String>),
    /// A PDF whose first page is drawn in the rectangle, its media box stretched to fit.
    Pdf(Vec<u8>),
}

/// Where and how a signature is shown.
#[derive(Clone, Debug)]
pub struct VisibleSignature {
    /// The page, counted from 1.
    pub page: usize,
    /// `[left, bottom, right, top]` in the page's default user space, in points.
    pub rect: [f64; 4],
    pub appearance: Appearance,
}

impl VisibleSignature {
    pub(crate) fn size(&self) -> Result<(f64, f64)> {
        let [left, bottom, right, top] = self.rect;
        let (width, height) = (right - left, top - bottom);
        if !(self.rect.iter().all(|value| value.is_finite()) && width >= 1.0 && height >= 1.0)
            || width > 14_400.0
            || height > 14_400.0
        {
            return Err(Error::Pdf("the signature rectangle is invalid".into()));
        }
        Ok((width, height))
    }
}

/// Helvetica advance widths for ASCII 32-126, in thousandths of an em (Adobe AFM).
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

/// WinAnsi bytes for `text`: ASCII and Latin-1 map to themselves, anything else to `?`.
fn win_ansi(text: &str) -> Vec<u8> {
    text.chars()
        .map(|character| match u32::from(character) {
            code @ (0x20..=0x7e | 0xa0..=0xff) => code as u8,
            _ => b'?',
        })
        .collect()
}

fn text_width(bytes: &[u8]) -> f64 {
    bytes
        .iter()
        .map(|byte| match byte {
            0x20..=0x7e => f64::from(HELVETICA[usize::from(byte - 0x20)]),
            _ => 556.0,
        })
        .sum::<f64>()
        / 1000.0
}

fn literal(bytes: &[u8]) -> Vec<u8> {
    let mut escaped = Vec::with_capacity(bytes.len() + 2);
    escaped.push(b'(');
    for byte in bytes {
        if matches!(byte, b'(' | b')' | b'\\') {
            escaped.push(b'\\');
        }
        escaped.push(*byte);
    }
    escaped.push(b')');
    escaped
}

fn text_stream(lines: &[String], width: f64, height: f64) -> Stream {
    let padding = (height.min(width) * 0.08).clamp(1.0, 6.0);
    let encoded: Vec<Vec<u8>> = lines.iter().map(|line| win_ansi(line)).collect();
    let count = encoded.len().max(1) as f64;
    let widest = encoded.iter().map(|line| text_width(line)).fold(0.0, f64::max);
    let by_height = (height - 2.0 * padding) / (count * 1.2);
    let by_width = if widest > 0.0 { (width - 2.0 * padding) / widest } else { by_height };
    let size = by_height.min(by_width).clamp(1.0, 24.0);

    let mut content = format!(
        "q 0.35 0.35 0.35 RG 0.75 w 0.375 0.375 {:.3} {:.3} re S Q\nq BT 0.1 0.1 0.1 rg /PJHelv {size:.3} Tf\n",
        width - 0.75,
        height - 0.75
    )
    .into_bytes();
    // The block of lines sits in the middle of the box; a line's ink is about 0.8 of its size.
    let block = (count - 1.0) * size * 1.2 + size * 0.8;
    let top = (height + block) / 2.0 - size * 0.8;
    for (index, line) in encoded.iter().enumerate() {
        let y = top - index as f64 * size * 1.2;
        content.extend_from_slice(format!("1 0 0 1 {padding:.3} {y:.3} Tm ").as_bytes());
        content.extend_from_slice(&literal(line));
        content.extend_from_slice(b" Tj\n");
    }
    content.extend_from_slice(b"ET Q\n");

    let font = dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    };
    let mut stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), Object::Real(width as f32), Object::Real(height as f32)],
            "Resources" => dictionary! { "Font" => dictionary! { "PJHelv" => font } },
        },
        content,
    );
    let _ = stream.compress();
    stream
}

/// Adds the appearance as a form XObject to `target` and returns its id.
pub(crate) fn build(target: &mut Document, visible: &VisibleSignature) -> Result<ObjectId> {
    let (width, height) = visible.size()?;
    match &visible.appearance {
        Appearance::Text(lines) => {
            if lines.len() > 12 || lines.iter().any(|line| line.chars().count() > 200) {
                return Err(Error::Pdf("the signature text is too long".into()));
            }
            Ok(target.add_object(text_stream(lines, width, height)))
        }
        Appearance::Pdf(bytes) => import_first_page(target, bytes),
    }
}

/// The largest number of objects an imported appearance may bring.
const MAXIMUM_IMPORTED_OBJECTS: usize = 4_096;

fn import_first_page(target: &mut Document, bytes: &[u8]) -> Result<ObjectId> {
    let invalid = || Error::Pdf("the appearance PDF could not be read".into());
    let source = Document::load_mem(bytes).map_err(|_| invalid())?;
    if source.is_encrypted() {
        return Err(invalid());
    }
    let page_id = *source.get_pages().get(&1).ok_or_else(invalid)?;
    let content = source.get_page_content(page_id);
    if content.is_empty() {
        return Err(invalid());
    }
    let inherited = |key: &[u8]| -> Option<Object> {
        let mut current = page_id;
        for _ in 0..32 {
            let node = source.get_dictionary(current).ok()?;
            if let Ok(value) = node.get(key) {
                return Some(value.clone());
            }
            current = node.get(b"Parent").and_then(Object::as_reference).ok()?;
        }
        None
    };
    let media_box = inherited(b"MediaBox")
        .and_then(|value| match value {
            Object::Reference(id) => source.get_object(id).ok().cloned(),
            other => Some(other),
        })
        .ok_or_else(invalid)?;
    let resources = inherited(b"Resources").unwrap_or(Object::Dictionary(Dictionary::new()));

    let mut copied = HashMap::new();
    let resources = copy(&source, &resources, target, &mut copied)?;
    let mut stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "BBox" => media_box,
            "Resources" => resources,
        },
        content,
    );
    let _ = stream.compress();
    Ok(target.add_object(stream))
}

/// Copies `object` and everything it references into `target`, giving each indirect object a new
/// id. Page-tree back references are not followed.
fn copy(
    source: &Document,
    object: &Object,
    target: &mut Document,
    copied: &mut HashMap<ObjectId, ObjectId>,
) -> Result<Object> {
    Ok(match object {
        Object::Reference(id) => {
            if let Some(new) = copied.get(id) {
                return Ok(Object::Reference(*new));
            }
            if copied.len() >= MAXIMUM_IMPORTED_OBJECTS {
                return Err(Error::Pdf("the appearance PDF references too many objects".into()));
            }
            let new = target.new_object_id();
            copied.insert(*id, new);
            let original = source
                .get_object(*id)
                .map_err(|_| Error::Pdf("the appearance PDF has a dangling reference".into()))?;
            let value = copy(source, original, target, copied)?;
            target.objects.insert(new, value);
            Object::Reference(new)
        }
        Object::Array(items) => Object::Array(
            items.iter().map(|item| copy(source, item, target, copied)).collect::<Result<_>>()?,
        ),
        Object::Dictionary(entries) => {
            Object::Dictionary(copy_dictionary(source, entries, target, copied)?)
        }
        Object::Stream(stream) => {
            let mut new = stream.clone();
            new.dict = copy_dictionary(source, &stream.dict, target, copied)?;
            Object::Stream(new)
        }
        other => other.clone(),
    })
}

fn copy_dictionary(
    source: &Document,
    entries: &Dictionary,
    target: &mut Document,
    copied: &mut HashMap<ObjectId, ObjectId>,
) -> Result<Dictionary> {
    let mut new = Dictionary::new();
    for (key, value) in entries.iter() {
        if matches!(key.as_slice(), b"Parent" | b"P" | b"StructParent" | b"StructParents") {
            continue;
        }
        new.set(key.clone(), copy(source, value, target, copied)?);
    }
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_encoded_as_win_ansi_and_escaped() {
        assert_eq!(win_ansi("José (QA) \\ 中"), b"Jos\xe9 (QA) \\ ?".to_vec());
        assert_eq!(literal(b"a(b)c\\"), b"(a\\(b\\)c\\\\)".to_vec());
        assert!((text_width(b"MM") - 1.666).abs() < 1e-9);
    }
}
