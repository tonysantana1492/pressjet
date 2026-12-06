//! Worker mode: reads job frames from standard input and writes result frames to standard output,
//! one job at a time, until the parent closes the stream.

use std::collections::{BTreeMap, HashMap};
use std::io::{self, BufReader};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use pressjet_engine::envelope::{EnvelopeError, KeyRing};
use pressjet_engine::{
    Error, ErrorKind, ImageAssets, Limits, Operation, Signer, generate_with_images_owned,
    run as render,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::protocol::{read_job, write_result};

/// How far a caller's `signingTime` may be from the server's clock. The signature always records
/// the server's clock; a time farther away than this is refused rather than silently replaced.
pub(crate) const SIGNING_TIME_TOLERANCE: Duration = Duration::from_secs(300);

/// Writes the server's clock into a sign request's signature object.
pub(crate) fn stamp_signature(signature: &mut Value) -> Result<(), String> {
    pressjet_engine::stamp_signing_time(signature, SystemTime::now(), SIGNING_TIME_TOLERANCE)
}

/// A v1 sign request with the server's signing time. A body that is not a JSON object, or has no
/// signature object, goes to the engine unchanged so it is refused with the usual reason.
fn stamped_sign_request(body: &[u8]) -> Result<Option<Vec<u8>>, Error> {
    let Ok(mut request) = serde_json::from_slice::<Value>(body) else { return Ok(None) };
    let Some(signature) = request.get_mut("signature").filter(|signature| signature.is_object())
    else {
        return Ok(None);
    };

    stamp_signature(signature).map_err(|reason| refusal(ErrorKind::Request, &reason))?;

    serde_json::to_vec(&request)
        .map(Some)
        .map_err(|_| refusal(ErrorKind::Request, "The request body could not be read"))
}

/// A limit a process sets on itself.
pub(crate) enum Limit {
    /// Memory it may allocate, in megabytes.
    Memory(usize),
    /// Processor time, in seconds; the process is signalled when it is used up and killed a
    /// second later.
    Processor(u64),
}

/// Caps a resource of this process, so a hostile document ends its own process only.
#[allow(unsafe_code)]
pub(crate) fn limit(limit: Limit) -> io::Result<()> {
    let (resource, soft, hard) = match limit {
        Limit::Memory(megabytes) => {
            // macOS counts the address space its allocator reserves at startup against
            // RLIMIT_DATA, so a cap of a few hundred megabytes stops the worker before its first
            // job. There the page, pixel and node limits bound a job's memory instead.
            if cfg!(not(target_os = "linux")) {
                return Ok(());
            }
            let bytes = (megabytes as libc::rlim_t).saturating_mul(1024 * 1024);
            (libc::RLIMIT_DATA, bytes, bytes)
        }
        Limit::Processor(seconds) => {
            let seconds = seconds as libc::rlim_t;
            (libc::RLIMIT_CPU, seconds, seconds.saturating_add(1))
        }
    };
    let value = libc::rlimit { rlim_cur: soft, rlim_max: hard };

    // SAFETY: `setrlimit` only reads the struct it is given; a failure leaves the process as it was.
    if unsafe { libc::setrlimit(resource, &value) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Runs one job. HTML is compiled into a native document first, and a check of HTML reports
/// what the compiler noticed with the layout report.
pub fn run_job(
    operation: Operation,
    body: &[u8],
    limits: &Limits,
    signer: Option<&Signer>,
    images: BTreeMap<String, Vec<u8>>,
) -> Result<Vec<u8>, Error> {
    if operation == Operation::Sign {
        let stamped = stamped_sign_request(body)?;

        return render(operation, stamped.as_deref().unwrap_or(body), limits, signer);
    }

    if !matches!(operation, Operation::Html | Operation::Check) {
        return render(operation, body, limits, signer);
    }

    let mut assets = ImageAssets::with_capacity(images.len());
    // The parsed request is released here, once compiled: rendering starts without it.
    let compiled = {
        let request: Value = match serde_json::from_slice(body) {
            Ok(request) => request,
            Err(_) => return render(operation, body, limits, signer),
        };
        if request.get("html").is_none() {
            return render(operation, body, limits, signer);
        }
        let fields = request
            .as_object()
            .ok_or_else(|| refusal(ErrorKind::Request, "The request body must be an object"))?;

        if fields.get("version").and_then(Value::as_f64) != Some(1.0) {
            return Err(refusal(
                ErrorKind::Request,
                "Unsupported protocol version: send \"version\": 1",
            ));
        }

        let mut references = HashMap::with_capacity(images.len());
        for (name, bytes) in images {
            // The layout needs to commit to the image content, including when it is signed.
            let reference =
                format!("pressjet-image:{}", URL_SAFE_NO_PAD.encode(Sha256::digest(&bytes)));
            references.insert(name, reference.clone());
            assets.entry(reference).or_insert_with(|| Arc::new(bytes));
        }
        // The parser stops at the elements a document within the node budget can hold.
        pressjet_html::compile_with_node_limit(
            fields,
            &pressjet_engine::font_families(),
            &references,
            limits.maximum_nodes,
        )
    };

    match (operation, compiled) {
        (Operation::Check, compiled) => {
            let (body, found) = match compiled {
                Ok(compiled) => (Some(compiled.body), compiled.diagnostics.to_json()),
                Err(diagnostics) => (None, diagnostics.to_json()),
            };
            let mut report: Value = match &body {
                // The compiled document is checked as a value: writing it out and reading it back
                // would refuse nesting that the layout checker reports precisely.
                Some(body) => {
                    pressjet_engine::check_layout(body.get("layout"), body.get("fonts"), limits)
                }
                None => {
                    serde_json::json!({ "ok": false, "pageCount": 0, "pages": [], "diagnostics": [] })
                }
            };

            if found.iter().any(|entry| entry["severity"] == "error") {
                report["ok"] = Value::Bool(false);
            }

            if let Some(diagnostics) = report["diagnostics"].as_array_mut() {
                diagnostics.splice(0..0, found);
            }

            Ok(report.to_string().into_bytes())
        }
        // The compiled layout is handed over and released once its tree is built.
        (_, Ok(compiled)) => {
            let (layout, fonts) = match compiled.body {
                Value::Object(mut body) => (body.remove("layout"), body.remove("fonts")),
                _ => (None, None),
            };

            generate_with_images_owned(layout, fonts, limits, Some(&assets))
                .map_err(Error::from_reason)
        }
        (_, Err(diagnostics)) => {
            // The reason names only diagnostic codes: messages can name the caller's resources.
            let mut codes: Vec<&str> = diagnostics.list.iter().map(|entry| entry.code).collect();

            codes.sort_unstable();
            codes.dedup();

            let kind = if codes.contains(&"invalid_request") {
                ErrorKind::Request
            } else if codes.contains(&"html_too_large") {
                // Refused by the node budget, as the layout of a native document would be.
                ErrorKind::Limit
            } else {
                ErrorKind::Document
            };

            Err(refusal(
                kind,
                &format!(
                    "The HTML cannot be rendered ({}); POST it to /v1/check for the details",
                    codes.join(", ")
                ),
            ))
        }
    }
}

/// Runs one envelope signing job. The answer is always JSON, refusals included; a job without a
/// usable key ring, which the server never sends, answers `signing_keys_not_configured`.
fn run_signing_job(
    body: &[u8],
    limits: &Limits,
    signer: Option<&Signer>,
    keys: Option<&[u8]>,
) -> Vec<u8> {
    match keys.map(KeyRing::from_json) {
        Some(Ok(keys)) => pressjet_engine::run_signing(body, limits, signer, &keys),
        Some(Err(error)) => signing_refusal(&error),
        None => signing_refusal(&EnvelopeError::SigningKeysNotConfigured),
    }
}

fn signing_refusal(error: &EnvelopeError) -> Vec<u8> {
    serde_json::json!({"error": {"code": error.code(), "status": error.http_status()}})
        .to_string()
        .into_bytes()
}

fn refusal(kind: ErrorKind, message: &str) -> Error {
    Error { kind, message: message.to_owned() }
}

/// The page count of a rendered PDF, as a little-endian `u32`.
fn count_pages(pdf: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
    let (pages, _) = pressjet_engine::merge_input_info(pdf, limits)
        .map_err(|reason| refusal(ErrorKind::Document, &reason))?;
    let pages = u32::try_from(pages).map_err(|_| refusal(ErrorKind::Limit, "Too many pages"))?;
    Ok(pages.to_le_bytes().to_vec())
}

pub fn run(heap_mb: Option<usize>) -> io::Result<()> {
    if let Some(megabytes) = heap_mb {
        limit(Limit::Memory(megabytes))?;
    }

    let mut input = BufReader::with_capacity(1 << 16, io::stdin().lock());
    // Unbuffered: a result frame leaves in one vectored write, so a buffer would only copy it.
    let mut output = io::stdout().lock();

    while let Some(job) = read_job(&mut input)? {
        let limit = job.limits.maximum_response_bytes;

        // Verification codes are signed only for the key scope the server sent with the job, and
        // the fonts and images it caches are found again only by jobs of the same key.
        let (cache_scope, verification) = (job.cache_scope, job.verification);
        let render = || {
            if job.page_count {
                count_pages(&job.body, &job.limits)
            } else if job.mcp {
                crate::mcp::remote::run(
                    job.operation,
                    &job.body,
                    &job.limits,
                    job.signer.as_deref(),
                    job.images,
                )
                .map_err(Error::from_reason)
            } else if job.operation == Operation::Signing {
                Ok(run_signing_job(
                    &job.body,
                    &job.limits,
                    job.signer.as_deref(),
                    job.keys.as_deref().map(Vec::as_slice),
                ))
            } else {
                run_job(job.operation, &job.body, &job.limits, job.signer.as_deref(), job.images)
            }
        };
        let result = pressjet_engine::with_cache_scope(cache_scope, || {
            pressjet_engine::with_verification_scope(verification, render)
        })
        .and_then(|bytes| {
            if bytes.len() > limit {
                Err(Error {
                    kind: ErrorKind::Limit,
                    message: "Output byte budget exceeded".to_string(),
                })
            } else {
                Ok(bytes)
            }
        });

        write_result(&mut output, &result)?;
    }

    Ok(())
}
