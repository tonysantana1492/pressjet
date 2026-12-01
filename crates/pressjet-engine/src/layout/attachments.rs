use std::collections::HashSet;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use krilla::embed::{AssociationKind, EmbeddedFile, MimeType};
use krilla::metadata::DateTime;
use serde_json::Value;

pub(super) const MAX_BYTES: usize = 2 * 1024 * 1024;

pub(super) fn parse(input: &Value, date: DateTime) -> Result<Vec<EmbeddedFile>, &'static str> {
    let files = input
        .as_array()
        .filter(|files| (1..=8).contains(&files.len()))
        .ok_or("send one to eight associated files")?;
    let mut names = HashSet::new();
    let mut remaining = MAX_BYTES;
    let mut result = Vec::with_capacity(files.len());
    for file in files {
        let fields = file.as_object().filter(|fields| fields.len() == 5).ok_or(
            "each associated file needs name, mediaType, description, relationship and base64",
        )?;
        let text = |key| fields.get(key).and_then(Value::as_str).ok_or("invalid associated file");
        let name = text("name")?;
        if name.is_empty()
            || name.len() > 128
            || name.starts_with('.')
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
            || !names.insert(name)
        {
            return Err("associated file names must be unique plain filenames");
        }
        let mime_type =
            MimeType::new(text("mediaType")?).ok_or("invalid associated file media type")?;
        let description = text("description")?;
        if description.len() > 256 || description.trim().is_empty() {
            return Err("associated files need a short description");
        }
        let association_kind = match text("relationship")? {
            "source" => AssociationKind::Source,
            "data" => AssociationKind::Data,
            "supplement" => AssociationKind::Supplement,
            _ => return Err("associated file relationship is source, data or supplement"),
        };
        let encoded = text("base64")?;
        if encoded.len() > remaining.div_ceil(3) * 4 {
            return Err("associated files exceed the 2 MiB budget");
        }
        let bytes = STANDARD.decode(encoded).map_err(|_| "invalid associated file base64")?;
        if bytes.is_empty() {
            return Err("associated files must contain data");
        }
        remaining =
            remaining.checked_sub(bytes.len()).ok_or("associated files exceed the 2 MiB budget")?;
        result.push(EmbeddedFile {
            path: name.to_owned(),
            mime_type: Some(mime_type),
            description: Some(description.to_owned()),
            association_kind,
            data: bytes.into(),
            modification_date: Some(date),
            compress: None,
            location: None,
        });
    }
    Ok(result)
}

pub(super) fn pdf_date(moment: time::OffsetDateTime) -> DateTime {
    let moment = moment.to_offset(time::UtcOffset::UTC);
    DateTime::new(moment.year().clamp(0, 9999) as u16)
        .month(u8::from(moment.month()))
        .day(moment.day())
        .hour(moment.hour())
        .minute(moment.minute())
        .second(moment.second())
        .utc_offset_hour(0)
        .utc_offset_minute(0)
}
