//! The HTML service has no network interface. One private Unix connection owns one job.
//! The same absolute deadline covers admission, translation and native PDF writing.
use std::collections::BTreeMap;

use axum::body::{Body, Bytes};
use http_body_util::BodyExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::time::{Instant, timeout_at};

use crate::{
    config::Config,
    pool::{Failure, Payload},
};

const REFERENCE_MAX_REQUEST_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_ATTACHMENTS: usize = 64;

fn form_error(error: multer::Error) -> Failure {
    match error {
        multer::Error::FieldSizeExceeded { .. } | multer::Error::StreamSizeExceeded { .. } => {
            Failure::new(413, "payload_too_large")
        }
        _ => Failure::new(400, "invalid_request"),
    }
}

/// Reads the JSON manifest and named image parts without converting the compressed bytes.
pub async fn binary_request(
    body: &mut Body,
    content_type: &str,
    maximum_bytes: usize,
) -> Result<Payload, Failure> {
    let boundary = multer::parse_boundary(content_type).map_err(form_error)?;
    let constraints = multer::Constraints::new().size_limit(
        multer::SizeLimit::new()
            .whole_stream(maximum_bytes as u64)
            .for_field("request", maximum_bytes as u64),
    );
    let mut form =
        multer::Multipart::with_constraints(BodyExt::into_data_stream(body), boundary, constraints);
    let invalid = Failure::new(400, "invalid_request");
    let mut manifest = None;
    let mut images = BTreeMap::new();

    while let Some(field) = form.next_field().await.map_err(form_error)? {
        let name = field.name().ok_or_else(|| invalid.clone())?;
        if name == "request" {
            if manifest.is_some() || field.file_name().is_some() {
                return Err(invalid);
            }
            manifest = Some(field.bytes().await.map_err(form_error)?);
        } else {
            if images.len() >= MAX_ATTACHMENTS {
                return Err(Failure::new(422, "limit_exceeded"));
            }
            if !image_name(name) || field.file_name().is_none() || images.contains_key(name) {
                return Err(invalid);
            }
            let name = name.to_owned();
            let image = field.bytes().await.map_err(form_error)?;
            if image.is_empty() {
                return Err(invalid);
            }
            images.insert(name, image);
        }
    }

    let body = manifest.ok_or_else(|| invalid.clone())?;
    let fields: serde_json::Map<String, serde_json::Value> =
        serde_json::from_slice(&body).map_err(|_| invalid.clone())?;
    if !fields.get("html").is_some_and(serde_json::Value::is_string)
        || fields.get("engine").and_then(serde_json::Value::as_str) == Some("reference")
        || fields
            .get("images")
            .and_then(serde_json::Value::as_object)
            .is_some_and(|inline| inline.keys().any(|name| images.contains_key(name)))
    {
        return Err(invalid);
    }

    Ok(Payload {
        body,
        images,
        format: crate::pool::Format::Multipart,
        certify: false,
        engine: None,
        spool: None,
        strip_storage: false,
    })
}

fn image_name(name: &str) -> bool {
    name.len() <= 256
        && name.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        })
}

pub enum Output {
    Layout(Bytes),
    Pdf(Bytes),
}

pub async fn layout(config: &Config, body: &[u8], deadline: Instant) -> Result<Output, Failure> {
    let failed = Failure::new(502, "render_failed");
    let path = config.html_socket.as_ref().ok_or(Failure::new(501, "html_not_configured"))?;
    if body.len() > REFERENCE_MAX_REQUEST_BYTES {
        let mut failure = Failure::new(413, "payload_too_large");
        failure.detail = Some(format!("Reference renderer envelope: measured {} bytes, fixed limit {} bytes (no configuration variable)", body.len(), REFERENCE_MAX_REQUEST_BYTES).into());
        return Err(failure);
    }
    let exchange = async {
        let mut socket = UnixStream::connect(path).await.map_err(|_| failed.clone())?;
        if socket.read_u8().await.map_err(|_| failed.clone())? != 2 {
            return Err(failed);
        }
        for value in [
            deadline.saturating_duration_since(Instant::now()).as_millis() as u32 + 1,
            config.limits.maximum_pages as u32,
            config.limits.maximum_pixels as u32,
            config.limits.maximum_nodes as u32,
            config.limits.maximum_response_bytes as u32,
            config.worker_heap_mb as u32,
            body.len() as u32,
        ] {
            socket.write_u32(value).await.map_err(|_| failed.clone())?;
        }
        socket.write_all(body).await.map_err(|_| failed.clone())?;
        let status = socket.read_u8().await.map_err(|_| failed.clone())?;
        let refusal = match status {
            0 | 4 => None,
            1 => return Err(Failure::new(400, "invalid_request")),
            2 => Some(Failure::new(422, "invalid_document")),
            3 => Some(Failure::new(422, "limit_exceeded")),
            5 => return Err(Failure::new(504, "render_timeout")),
            _ => return Err(failed),
        };
        if let Some(mut refusal) = refusal {
            // The service says why: every element, property and font it refused, at once.
            let length = socket.read_u32().await.unwrap_or(0) as usize;
            if (1..=4096).contains(&length) {
                let mut reason = vec![0; length];
                if socket.read_exact(&mut reason).await.is_ok() {
                    refusal.detail = Some(String::from_utf8_lossy(&reason).into());
                }
            }
            return Err(refusal);
        }
        let length = socket.read_u32().await.map_err(|_| failed.clone())? as usize;
        let max = if status == 0 { 8 * 1024 * 1024 } else { config.limits.maximum_response_bytes };
        if length == 0 || length > max {
            return Err(Failure::new(422, "limit_exceeded"));
        }
        let mut data = vec![0; length];
        socket.read_exact(&mut data).await.map_err(|_| failed.clone())?;
        if status == 4 && !data.starts_with(b"%PDF-") {
            return Err(failed);
        }
        Ok(if status == 0 { Output::Layout(data.into()) } else { Output::Pdf(data.into()) })
    };
    timeout_at(deadline, exchange).await.map_err(|_| Failure::new(504, "render_timeout"))?
}
