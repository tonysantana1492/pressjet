use std::io::{self, Read, Write};

use pressjet_engine::Limits;
#[cfg(feature = "document-rendering")]
use pressjet_engine::{PacketPage, assemble_pdf_pages, merge_input_info, merge_pdf_slices};
#[cfg(feature = "visual-redaction")]
use pressjet_engine::{RedactionRegion, visual_redaction_pdf};
#[cfg(any(feature = "document-rendering", feature = "editor"))]
use serde_json::json;

const MAX_PDF_BYTES: usize = 16 * 1024 * 1024;
const LENGTH_BYTES: usize = size_of::<u32>();

fn input(maximum: usize) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    io::stdin().take((maximum + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > maximum {
        return Err("PDF input exceeds 16 MiB".into());
    }
    Ok(bytes)
}

fn output(bytes: &[u8]) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(bytes)?;
    stdout.flush()
}

#[cfg(feature = "document-rendering")]
pub fn preflight() -> Result<(), Box<dyn std::error::Error>> {
    let (pages, has_form) = merge_input_info(&input(MAX_PDF_BYTES)?, &Limits::default())?;
    output(&serde_json::to_vec(&json!({"pages": pages, "hasForm": has_form}))?)?;
    Ok(())
}

#[cfg(feature = "document-rendering")]
pub fn merge() -> Result<(), Box<dyn std::error::Error>> {
    let limits = Limits::default();
    let bytes = input(MAX_PDF_BYTES + limits.maximum_pages * LENGTH_BYTES)?;
    let sources = pdf_slices(&bytes, limits.maximum_pages)?;
    let pdf = merge_pdf_slices(&sources, &limits)?;
    if pdf.len() > limits.maximum_response_bytes {
        return Err("Merged PDF exceeds the output size limit".into());
    }
    output(&pdf)?;
    Ok(())
}

#[cfg(feature = "document-rendering")]
pub fn assemble() -> Result<(), Box<dyn std::error::Error>> {
    let limits = Limits::default();
    let bytes = input(MAX_PDF_BYTES + LENGTH_BYTES * (1 + 4 * limits.maximum_pages))?;
    let (operations, documents) = page_packet(&bytes, limits.maximum_pages)?;
    let sources = pdf_slices(documents, limits.maximum_pages)?;
    output(&assemble_pdf_pages(&sources, &operations, &limits)?)?;
    Ok(())
}

/// One length-prefixed JSON value (null or rectangles), then the unmodified source PDF.
#[cfg(feature = "visual-redaction")]
pub fn visual_redaction() -> Result<(), Box<dyn std::error::Error>> {
    const MAX_SELECTION_BYTES: usize = 64 * 1024;
    let bytes = input(MAX_PDF_BYTES + LENGTH_BYTES + MAX_SELECTION_BYTES)?;
    let (size, data) =
        bytes.split_first_chunk::<LENGTH_BYTES>().ok_or("Invalid redaction input")?;
    let length = u32::from_le_bytes(*size) as usize;
    let (rectangles, pdf) = data.split_at_checked(length).ok_or("Incomplete redaction input")?;
    if length > MAX_SELECTION_BYTES || pdf.len() > MAX_PDF_BYTES {
        return Err("Redaction input exceeds the size limit".into());
    }
    let rectangles: Option<Vec<RedactionRegion>> = serde_json::from_slice(rectangles)?;
    let limits = Limits { maximum_pixels: 12_000_000, ..Limits::default() };
    output(&visual_redaction_pdf(pdf, rectangles.as_deref(), &limits)?)?;
    Ok(())
}

/// Count and triples of little-endian integers precede the usual merge framing.
#[cfg(feature = "document-rendering")]
fn page_packet(bytes: &[u8], maximum: usize) -> Result<(Vec<PacketPage>, &[u8]), &'static str> {
    let (count, bytes) = bytes.split_first_chunk::<LENGTH_BYTES>().ok_or("Invalid page packet")?;
    let count = u32::from_le_bytes(*count) as usize;
    if count == 0 || count > maximum {
        return Err("Invalid page selection count");
    }
    let (selection, sources) =
        bytes.split_at_checked(3 * LENGTH_BYTES * count).ok_or("Incomplete page packet")?;
    let parse = |field: &[u8]| u32::from_le_bytes(field.try_into().expect("fixed packet word"));
    let (entries, _) = selection.as_chunks::<{ 3 * LENGTH_BYTES }>();
    let operations = entries
        .iter()
        .map(|entry| {
            Ok(PacketPage {
                document: parse(&entry[..LENGTH_BYTES]) as usize,
                page: parse(&entry[LENGTH_BYTES..2 * LENGTH_BYTES]) as usize,
                turns: u8::try_from(parse(&entry[2 * LENGTH_BYTES..]))
                    .map_err(|_| "Invalid rotation")?,
            })
        })
        .collect::<Result<Vec<_>, &'static str>>()?;
    Ok((operations, sources))
}

/// Each input is a little-endian byte count followed by the original PDF bytes.
#[cfg(feature = "document-rendering")]
fn pdf_slices(mut bytes: &[u8], maximum_count: usize) -> Result<Vec<&[u8]>, &'static str> {
    let mut sources = Vec::new();
    let mut total = 0;
    while !bytes.is_empty() {
        let (header, rest) =
            bytes.split_first_chunk::<LENGTH_BYTES>().ok_or("Invalid PDF packet")?;
        let len = u32::from_le_bytes(*header) as usize;
        if len == 0 || sources.len() == maximum_count {
            return Err("Invalid PDF document count or size");
        }
        let (pdf, remaining) = rest.split_at_checked(len).ok_or("Invalid PDF packet")?;
        total += len;
        if total > MAX_PDF_BYTES {
            return Err("PDF input exceeds 16 MiB");
        }
        sources.push(pdf);
        bytes = remaining;
    }
    Ok(sources)
}

#[cfg(any(feature = "editor", feature = "document-rendering"))]
fn editor_limits() -> Limits {
    // Existing pages do not run through the HTML layout engine.
    Limits { maximum_pages: 1000, ..Limits::default() }
}

#[cfg(any(feature = "editor", feature = "document-rendering"))]
pub fn read_form() -> Result<(), Box<dyn std::error::Error>> {
    let limits = editor_limits();
    let values = pressjet_engine::export_form_values(&input(MAX_PDF_BYTES)?, &limits)?;
    let encoded = serde_json::to_vec(&values["values"])?;
    if encoded.len() > limits.maximum_response_bytes {
        return Err("Form values exceed the output size limit".into());
    }
    output(&encoded)?;
    Ok(())
}

#[cfg(any(feature = "editor", feature = "document-rendering"))]
const MAX_EDITS: usize = 4 * 1024 * 1024;

#[cfg(any(feature = "editor", feature = "document-rendering"))]
fn split_request(bytes: &[u8]) -> Result<(&[u8], &[u8]), Box<dyn std::error::Error>> {
    let (word, rest) = bytes.split_first_chunk::<LENGTH_BYTES>().ok_or("Missing edit length")?;
    let size = u32::from_le_bytes(*word) as usize;
    let (request, pdf) = rest.split_at_checked(size).ok_or("Incomplete edit packet")?;
    if size > MAX_EDITS || pdf.is_empty() || pdf.len() > MAX_PDF_BYTES {
        return Err("Invalid edit or PDF input size".into());
    }
    Ok((request, pdf))
}

#[cfg(any(feature = "editor", feature = "document-rendering"))]
pub fn query(kind: u32) -> Result<(), Box<dyn std::error::Error>> {
    use pressjet_engine::{edits, overlay_layout};
    let limits = editor_limits();
    let bytes = input(MAX_PDF_BYTES + MAX_EDITS + LENGTH_BYTES)?;
    let (req, pdf) = split_request(&bytes)?;
    let result = match kind {
        0 => serde_json::to_vec(&edits::inspect_pdf(pdf, &limits)?)?,
        1 => edits::extract_attachment(pdf, &serde_json::from_slice::<String>(req)?, &limits)?,
        2 => {
            serde_json::to_vec(&overlay_layout(pdf, Some(&serde_json::from_slice(req)?), &limits)?)?
        }
        _ => return Err("Unknown PDF query".into()),
    };
    if result.len() > limits.maximum_response_bytes {
        return Err("Query exceeds output limit".into());
    }
    output(&result)?;
    Ok(())
}

/// JSON byte length, JSON, original PDF and optional rendered mark pages.
#[cfg(any(feature = "editor", feature = "document-rendering"))]
pub fn edit(stamp_len: usize) -> Result<(), Box<dyn std::error::Error>> {
    use pressjet_engine::{fill_and_flatten_form, flatten_form, import_form_values, overlay_pdf};
    use serde_json::Value;
    use std::borrow::Cow;
    let limits = editor_limits();
    if stamp_len > limits.maximum_response_bytes {
        return Err("Oversize mark PDF".into());
    }
    let bytes = input(MAX_PDF_BYTES + MAX_EDITS + LENGTH_BYTES + stamp_len)?;
    let (packet, _stamp) = bytes
        .split_at_checked(bytes.len().checked_sub(stamp_len).ok_or("Missing stamp")?)
        .ok_or("Missing stamp")?;
    let (request, pdf) = split_request(packet)?;
    let mut options: serde_json::Map<String, Value> = serde_json::from_slice(request)?;
    let values = options.remove("values");
    let marks = options.remove("marks");
    let fonts = options.remove("fonts");
    let flatten = match options.remove("flatten") {
        None => false,
        Some(Value::Bool(value)) => value,
        _ => return Err("flatten must be a boolean".into()),
    };
    if fonts.is_some() && marks.is_none() {
        return Err("Unknown edit option or fonts without marks".into());
    }
    if values.is_none() && !flatten && marks.is_none() && options.is_empty() {
        return Err("Provide values, flatten or marks".into());
    }

    let mut result = Cow::Borrowed(pdf);
    if let Some(values) = values {
        let fields = json!({"version": 1, "values": values});
        let apply = if flatten { fill_and_flatten_form } else { import_form_values };
        result = Cow::Owned(apply(&result, &fields, &limits)?);
    } else if flatten {
        result = Cow::Owned(flatten_form(&result, &limits)?);
    }
    if let Some(marks) = marks {
        result = Cow::Owned(overlay_pdf(&result, Some(&marks), &limits, |layout| {
            #[cfg(feature = "document-rendering")]
            {
                pressjet_engine::generate(Some(layout), fonts.as_ref(), &limits)
            }
            #[cfg(not(feature = "document-rendering"))]
            {
                let _ = layout;
                Ok(_stamp.to_vec())
            }
        })?);
    }
    if !options.is_empty() {
        result = Cow::Owned(pressjet_engine::edits::edit_objects(
            pdf,
            &result,
            Value::Object(options),
            &limits,
        )?);
    }
    output(&result)?;
    Ok(())
}

#[cfg(all(test, feature = "document-rendering"))]
mod tests {
    use super::pdf_slices;

    #[test]
    fn framing_keeps_input_order_and_rejects_truncated_or_excess_documents() {
        let packet = b"\x03\0\0\0one\x03\0\0\0two";
        assert_eq!(pdf_slices(packet, 2).unwrap(), vec![b"one".as_slice(), b"two".as_slice()]);
        assert!(pdf_slices(packet, 1).is_err());
        assert!(pdf_slices(&packet[..packet.len() - 1], 2).is_err());
        assert!(pdf_slices(b"\0\0\0\0", 1).is_err());
    }
}
