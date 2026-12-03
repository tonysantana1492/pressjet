//! The PDF side of signing: incremental revisions that carry signatures, document time-stamps
//! and validation data, and the reading of those revisions back for validation.

pub mod appearance;
pub mod diff;
pub mod dss;
pub mod fields;
pub mod inspect;
pub mod prepare;

use lopdf::{Document, Object, StringFormat};

use crate::error::{Error, Result};

/// Bytes kept free in `/Contents` beyond a measured CMS, for encoding variation.
pub(crate) const CONTENTS_MARGIN: usize = 1024;
/// A byte range entry is written this wide, then overwritten with the real offset.
pub(crate) const RANGE_PLACEHOLDER: i64 = 9_999_999_999;
/// The largest `/Contents` the crate reserves or reads, in bytes of DER.
pub const MAXIMUM_CONTENTS: usize = 512 * 1024;

/// Loads a PDF for an incremental update. Encrypted PDFs are refused: an incremental revision
/// would encrypt the new `/Contents`, which ISO 32000 leaves in clear. A file whose
/// cross-reference table had to be rebuilt is refused too, because readers may resolve it
/// differently from this crate and show content the signature does not cover as intended.
pub(crate) fn load_for_update(bytes: &[u8]) -> Result<Document> {
    if !bytes.starts_with(b"%PDF-") {
        return Err(Error::Pdf("the input is not a PDF".into()));
    }
    let document =
        Document::load_mem(bytes).map_err(|_| Error::Pdf("the PDF could not be parsed".into()))?;
    // lopdf decrypts a file whose user password is empty and drops `/Encrypt` from the trailer;
    // the kept encryption state is the only trace of it.
    if document.is_encrypted()
        || document.encryption_state.is_some()
        || document.trailer.has(b"Encrypt")
    {
        return Err(Error::Pdf("encrypted PDFs cannot be signed; sign before encrypting".into()));
    }
    if document.xref_recovery.is_some() {
        return Err(Error::Pdf(
            "the PDF's cross-reference table is damaged; repair it before signing".into(),
        ));
    }
    Ok(document)
}

pub(crate) fn name(value: &str) -> Object {
    Object::Name(value.as_bytes().to_vec())
}

/// A PDF text string: literal when ASCII, UTF-16BE with a byte order mark otherwise.
pub(crate) fn text_string(text: &str) -> Object {
    if text.is_ascii() {
        return Object::String(text.as_bytes().to_vec(), StringFormat::Literal);
    }
    let mut bytes = vec![0xfe, 0xff];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    Object::String(bytes, StringFormat::Hexadecimal)
}

/// A PDF date string for `/M`.
pub(crate) fn pdf_date(time: std::time::SystemTime) -> Object {
    let seconds = time
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default();
    let date = der::DateTime::from_unix_duration(std::time::Duration::from_secs(seconds))
        .unwrap_or(der::DateTime::INFINITY);
    Object::String(
        format!(
            "D:{:04}{:02}{:02}{:02}{:02}{:02}Z",
            date.year(),
            date.month(),
            date.day(),
            date.hour(),
            date.minutes(),
            date.seconds()
        )
        .into_bytes(),
        StringFormat::Literal,
    )
}

pub(crate) fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|position| position + from)
}

/// The single position of `marker` in `bytes`, or `None` if it is absent or repeated.
pub(crate) fn unique_offset(bytes: &[u8], marker: &[u8]) -> Option<usize> {
    let start = find(bytes, marker, 0)?;
    find(bytes, marker, start + 1).is_none().then_some(start)
}

pub(crate) fn hex_encode_into(target: &mut [u8], bytes: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (index, byte) in bytes.iter().enumerate() {
        target[index * 2] = HEX[usize::from(byte >> 4)];
        target[index * 2 + 1] = HEX[usize::from(byte & 0x0f)];
    }
}

/// The DER length of the value that starts `bytes`, so trailing zero padding of `/Contents` can
/// be dropped.
pub(crate) fn der_prefix(bytes: &[u8]) -> Option<&[u8]> {
    let reader = der::SliceReader::new(bytes).ok()?;
    let header = <der::Header as der::Decode>::decode(&mut reader.clone()).ok()?;
    let header_len = usize::try_from(der::Encode::encoded_len(&header).ok()?).ok()?;
    let total = header_len.checked_add(usize::try_from(header.length()).ok()?)?;
    bytes.get(..total)
}
