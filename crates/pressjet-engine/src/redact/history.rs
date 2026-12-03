//! Check signature evidence both in the current objects and earlier incremental revisions.
use std::sync::LazyLock;

use lopdf::Document;
use regex::bytes::Regex;

use super::{RedactionError, Result};

const MAX_PREVIOUS_REVISIONS: usize = 8;

static FOOTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u:(?:\A|[\r\n])startxref[ \t\r\n]+([0-9]{1,10})[ \t\r\n]+%%EOF(?:[\r\n]|\z))")
        .expect("PDF footer pattern")
});

pub(super) fn require_unsigned(bytes: &[u8], current: &Document) -> Result<()> {
    if crate::pdf_signature::protected_by_signature(current) {
        return Err(RedactionError::ProtectedPdf);
    }
    if current.xref_recovery.is_some() {
        return Err(RedactionError::InvalidPdf);
    }
    let before_current = bytes.get(..current.xref_start).ok_or(RedactionError::InvalidPdf)?;
    let mut revisions = 0;
    for footer in FOOTER.captures_iter(before_current) {
        let offset = std::str::from_utf8(&footer[1])
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|&offset| offset > 0 && offset < footer.get(0).unwrap().start());
        let Some(offset) = offset else { continue };
        revisions += 1;
        if revisions > MAX_PREVIOUS_REVISIONS {
            return Err(RedactionError::LimitExceeded);
        }
        let prefix = &bytes[..footer.get(0).unwrap().end()];
        let previous = crate::merge::load(prefix).map_err(|_| RedactionError::InvalidPdf)?;
        if previous.xref_recovery.is_some() || previous.xref_start != offset {
            return Err(RedactionError::InvalidPdf);
        }
        if crate::pdf_signature::protected_by_signature(&previous) {
            return Err(RedactionError::ProtectedPdf);
        }
    }
    if revisions < current.revision_count().saturating_sub(1) {
        return Err(RedactionError::InvalidPdf);
    }
    Ok(())
}
