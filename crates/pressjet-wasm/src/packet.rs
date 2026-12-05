use std::io::{self, Read, Write};

use pressjet_engine::{Limits, merge_input_info, merge_pdf_slices};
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

pub fn preflight() -> Result<(), Box<dyn std::error::Error>> {
    let (pages, has_form) = merge_input_info(&input(MAX_PDF_BYTES)?, &Limits::default())?;
    output(&serde_json::to_vec(&json!({"pages": pages, "hasForm": has_form}))?)?;
    Ok(())
}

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

/// Each input is a little-endian byte count followed by the original PDF bytes.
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

#[cfg(test)]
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
