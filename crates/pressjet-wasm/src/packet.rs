use std::io::{self, Read, Write};

use pressjet_engine::Limits;
#[cfg(feature = "document-rendering")]
use pressjet_engine::{PacketPage, assemble_pdf_pages, merge_input_info, merge_pdf_slices};
#[cfg(feature = "visual-redaction")]
use pressjet_engine::{RedactionRegion, visual_redaction_pdf};
#[cfg(feature = "document-rendering")]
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
