//! Worker-side MCP inputs are inline JSON and explicitly attached PDF bytes.
use super::tools;
use pressjet_engine::{Limits, Operation, Signer};
use serde_json::Value;
use std::collections::BTreeMap;

pub(crate) fn operation(name: &str) -> Option<Operation> {
    match name {
        "check_document" => Some(Operation::Check),
        "render_document" => Some(Operation::Generate),
        "preview_pages" => Some(Operation::Preview),
        "merge_pdfs" => Some(Operation::Merge),
        "sign_pdf" => Some(Operation::Sign),
        _ => None,
    }
}

pub(crate) fn run(
    operation: Operation,
    body: &[u8],
    limits: &Limits,
    signer: Option<&Signer>,
    files: BTreeMap<String, Vec<u8>>,
) -> Result<Vec<u8>, String> {
    let mut args: Value = serde_json::from_slice(body).map_err(|_| "Invalid tool arguments")?;
    match operation {
        Operation::Check | Operation::Generate => {
            if args.as_object().is_none_or(|a| {
                a.keys().any(|k| !matches!(k.as_str(), "document" | "template" | "data"))
            }) {
                return Err("Unknown document argument".into());
            }
            let (layout, fonts) = tools::document(&mut args, |key, value| {
                if value.is_object() {
                    Ok(value)
                } else {
                    Err(format!("Expected an inline JSON object for {key}"))
                }
            })?;
            if operation == Operation::Check {
                let report = pressjet_engine::check_layout(Some(&layout), fonts.as_ref(), limits);
                return Ok(crate::template::summary(&report)?.to_string().into_bytes());
            }
            pressjet_engine::generate(Some(&layout), fonts.as_ref(), limits)
        }
        // Attachment names are zero-padded ordinals assigned by the HTTP server.
        Operation::Merge => {
            pressjet_engine::merge_documents(&files.into_values().collect::<Vec<_>>(), limits)
        }
        Operation::Sign => {
            if let Some(signature) =
                args.get_mut("signature").filter(|signature| signature.is_object())
            {
                crate::worker::stamp_signature(signature)?;
            }
            pressjet_engine::sign_pdf(
                files.get("00").ok_or("Missing PDF")?,
                args.get("signature"),
                signer.ok_or("No signing certificate")?,
            )
        }
        Operation::Preview => {
            let (first, count, scale) = tools::preview_options(&args)?;
            let preview = pressjet_engine::preview_pdf_pages(
                files.get("00").ok_or("Missing PDF")?,
                first,
                count,
                scale,
                limits,
            )?;
            // Little-endian page count, then (page, width, height, length, PNG) for each page.
            let mut frame = Vec::new();
            frame.extend_from_slice(&(preview.total_pages as u32).to_le_bytes());
            for page in preview.pages {
                for field in
                    [page.page_number as u32, page.width, page.height, page.png.len() as u32]
                {
                    frame.extend_from_slice(&field.to_le_bytes());
                }
                frame.extend_from_slice(&page.png);
            }
            Ok(frame)
        }
        _ => Err("Unsupported MCP operation".into()),
    }
}
