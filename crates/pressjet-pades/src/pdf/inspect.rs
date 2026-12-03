//! Reading the signatures of a PDF back, with the structural checks that stop signature
//! wrapping: the byte range must start the file, its hole must be exactly this dictionary's
//! `/Contents` hex string, it must end a revision, and the dictionary in that signed revision
//! must be the one the final file shows.

use lopdf::{Document, Object, ObjectId};

use super::fields::fields;
use super::prepare::{DocMdpPermission, FieldLock, field_lock, transform_params};
use super::{MAXIMUM_CONTENTS, der_prefix, find};
use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EntryKind {
    Signature,
    DocumentTimestamp,
}

/// A signature or document time-stamp as the PDF stores it.
#[derive(Clone, Debug)]
pub struct SignatureEntry {
    pub field: String,
    pub kind: EntryKind,
    pub dictionary: ObjectId,
    pub sub_filter: Option<String>,
    pub byte_range: [usize; 4],
    /// The DER in `/Contents`, without the zero padding.
    pub contents: Vec<u8>,
    /// Offsets of `<` and just after `>` of `/Contents`.
    pub hole: (usize, usize),
    /// The end of the revision the signature covers.
    pub revision_end: usize,
    pub claimed_time: Option<String>,
    pub name: Option<String>,
    pub reason: Option<String>,
    pub location: Option<String>,
    pub certification: Option<DocMdpPermission>,
    pub lock: Option<FieldLock>,
    /// Structural defects; a signature with any is invalid whatever its cryptography says.
    pub problems: Vec<String>,
}

impl SignatureEntry {
    pub fn covers_whole_file(&self, length: usize) -> bool {
        self.revision_end == length
    }
}

fn text(dictionary: &lopdf::Dictionary, key: &[u8]) -> Option<String> {
    dictionary.get(key).ok().and_then(|value| lopdf::decode_text_string(value).ok())
}

fn byte_range(value: &Object, length: usize) -> std::result::Result<[usize; 4], String> {
    let items = value.as_array().map_err(|_| "/ByteRange is not an array".to_string())?;
    if items.len() != 4 {
        return Err("/ByteRange must have exactly four numbers (one hole)".into());
    }
    let mut numbers = [0usize; 4];
    for (slot, item) in numbers.iter_mut().zip(items) {
        let number = item.as_i64().map_err(|_| "/ByteRange holds a non-integer".to_string())?;
        *slot = usize::try_from(number)
            .map_err(|_| "/ByteRange holds a negative number".to_string())?;
    }
    let [start, first, second, rest] = numbers;
    let end = second.checked_add(rest).ok_or("/ByteRange overflows")?;
    if start != 0 || first == 0 || second <= first + 1 || end > length {
        return Err("/ByteRange does not describe one hole inside the file".into());
    }
    Ok(numbers)
}

/// Whether `bytes` ends a revision: `%%EOF` followed only by end-of-line characters.
fn ends_revision(bytes: &[u8]) -> bool {
    let trimmed = bytes.iter().rposition(|byte| !matches!(byte, b'\r' | b'\n' | b' ' | b'\t' | 0));
    trimmed.is_some_and(|last| bytes[..=last].ends_with(b"%%EOF"))
}

fn decode_hex(hex: &[u8]) -> Vec<u8> {
    hex.chunks(2)
        .map(|pair| {
            let digit = |byte: u8| (byte as char).to_digit(16).unwrap_or(0) as u8;
            digit(pair[0]) << 4 | digit(pair[1])
        })
        .collect()
}

/// The signatures and document time-stamps of `bytes`, in the order their revisions were written.
pub fn signatures(bytes: &[u8]) -> Result<Vec<SignatureEntry>> {
    let document =
        Document::load_mem(bytes).map_err(|_| Error::Pdf("the PDF could not be parsed".into()))?;
    let mut found = Vec::new();
    for field in fields(&document).into_iter().filter(|field| field.is_signature()) {
        let Some(id) = field.signature(&document) else { continue };
        let Ok(dictionary) = document.get_dictionary(id) else { continue };
        let kind = match dictionary.get(b"Type").and_then(Object::as_name) {
            Ok(b"DocTimeStamp") => EntryKind::DocumentTimestamp,
            _ => EntryKind::Signature,
        };
        let mut problems = Vec::new();
        let range = dictionary
            .get(b"ByteRange")
            .map_err(|_| "/ByteRange is missing".to_string())
            .and_then(|value| byte_range(value, bytes.len()));
        let range = range.unwrap_or_else(|problem| {
            problems.push(problem);
            [0, 0, 0, 0]
        });
        let (hole, revision_end) = ((range[1], range[2]), range[2] + range[3]);
        let mut contents = Vec::new();
        if problems.is_empty() {
            let gap = &bytes[hole.0..hole.1];
            let hex = &gap[1..gap.len() - 1];
            if gap.first() != Some(&b'<')
                || gap.last() != Some(&b'>')
                || !hex.iter().all(u8::is_ascii_hexdigit)
                || !hex.len().is_multiple_of(2)
            {
                problems.push("the /ByteRange hole is not exactly a hex string".into());
            } else if hex.len() / 2 > MAXIMUM_CONTENTS {
                problems.push("/Contents is larger than any signature this validator reads".into());
            } else {
                let decoded = decode_hex(hex);
                let stored =
                    dictionary.get(b"Contents").and_then(Object::as_str).unwrap_or_default();
                if stored != decoded.as_slice() {
                    problems.push("the /ByteRange hole is not this signature's /Contents".into());
                }
                match der_prefix(&decoded) {
                    Some(der) => contents = der.to_vec(),
                    None => problems.push("/Contents is not DER".into()),
                }
            }
            if !ends_revision(&bytes[..revision_end]) {
                problems.push("the signed bytes do not end a revision".into());
            } else {
                match Document::load_mem(&bytes[..revision_end]) {
                    Ok(signed) => {
                        let same = signed.get_dictionary(id).ok().is_some_and(|in_revision| {
                            in_revision.get(b"ByteRange").ok() == dictionary.get(b"ByteRange").ok()
                                && in_revision.get(b"Contents").ok()
                                    == dictionary.get(b"Contents").ok()
                        });
                        if !same {
                            problems.push(
                                "the signed revision holds a different signature dictionary".into(),
                            );
                        }
                    }
                    Err(_) => {
                        problems.push("the signed revision cannot be parsed on its own".into())
                    }
                }
            }
        }
        if dictionary.has(b"Cert") {
            problems.push("/Cert is not allowed with PAdES sub-filters".into());
        }
        let sub_filter = dictionary
            .get(b"SubFilter")
            .and_then(Object::as_name)
            .ok()
            .map(|name| String::from_utf8_lossy(name).into_owned());
        let certification = transform_params(&document, dictionary, b"DocMDP").map(|params| {
            let level = params.get(b"P").and_then(Object::as_i64).unwrap_or(2);
            DocMdpPermission::from_level(level).unwrap_or(DocMdpPermission::NoChanges)
        });
        found.push(SignatureEntry {
            field: field.name.clone(),
            kind,
            dictionary: id,
            sub_filter,
            byte_range: range,
            contents,
            hole,
            revision_end,
            claimed_time: dictionary
                .get(b"M")
                .ok()
                .and_then(|value| value.as_str().ok())
                .map(|value| String::from_utf8_lossy(value).into_owned()),
            name: text(dictionary, b"Name"),
            reason: text(dictionary, b"Reason"),
            location: text(dictionary, b"Location"),
            certification,
            lock: transform_params(&document, dictionary, b"FieldMDP").and_then(field_lock),
            problems,
        });
    }
    found.sort_by_key(|entry| entry.revision_end);
    for index in 1..found.len() {
        if found[index].hole == found[index - 1].hole && found[index].hole != (0, 0) {
            found[index].problems.push("another signature uses the same bytes".into());
        }
    }
    Ok(found)
}

/// The offsets where each revision ends (after `%%EOF` and its end of line).
pub fn revision_ends(bytes: &[u8]) -> Vec<usize> {
    let mut ends = Vec::new();
    let mut from = 0;
    while let Some(position) = find(bytes, b"%%EOF", from) {
        let mut end = position + 5;
        while end < bytes.len() && matches!(bytes[end], b'\r' | b'\n') {
            end += 1;
        }
        ends.push(end);
        from = position + 5;
    }
    ends
}
