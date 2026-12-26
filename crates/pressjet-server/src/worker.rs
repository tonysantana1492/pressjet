//! Worker mode: reads job frames from standard input and writes result frames to standard output,
//! one job at a time, until the parent closes the stream.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{self, BufReader};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use pressjet_engine::envelope::{EnvelopeError, KeyRing};
use pressjet_engine::{
    Error, ErrorKind, ImageAssets, Limits, Operation, Output, Signer, generate_checked_html_output,
    run as render,
};
use serde_json::Value;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

use crate::protocol::{decode_merge_body, read_job, write_output};

/// Parsed templates a worker keeps, keyed by the SHA-256 of their text; the one used least
/// recently is dropped to make room. A batch renders one template for every record, and the
/// template is parsed once instead of once for each.
pub(crate) const MAXIMUM_COMPILED_TEMPLATES: usize = 64;
/// What the cache holds is parsed JSON, which lives on the worker's heap, under the same
/// `RLIMIT_DATA` cap as every job. A parsed value takes several times its text (a `Value` node,
/// its key and its allocations per token), so each entry is weighed at this many bytes for each
/// byte of its text, a conservative estimate.
const PARSED_BYTES_PER_TEXT_BYTE: usize = 10;
/// The most estimated heap the cached templates may take in all (about 1.6 MiB of template text),
/// so 64 large templates cannot take a worker's memory; a template weighing more than this is
/// parsed for its job and not kept.
const MAXIMUM_TEMPLATE_CACHE_BYTES: usize = 16 * 1024 * 1024;

/// The estimated heap of the parsed form of a template with this much text.
fn parsed_weight(text_bytes: usize) -> usize {
    text_bytes.saturating_mul(PARSED_BYTES_PER_TEXT_BYTE)
}

struct CachedTemplate {
    digest: [u8; 32],
    bytes: usize,
    template: Arc<Value>,
}

/// The cache's entries, the one used least recently first.
#[derive(Default)]
struct TemplateCache {
    entries: VecDeque<CachedTemplate>,
    bytes: usize,
}

impl TemplateCache {
    /// The template with this digest, now the most recently used.
    fn get(&mut self, digest: &[u8; 32]) -> Option<Arc<Value>> {
        let position = self.entries.iter().position(|entry| entry.digest == *digest)?;
        let entry = self.entries.remove(position)?;
        let template = entry.template.clone();

        self.entries.push_back(entry);

        Some(template)
    }

    /// Keeps a template parsed from `text_bytes` of text, weighed by [`parsed_weight`].
    fn insert(&mut self, digest: [u8; 32], text_bytes: usize, template: Arc<Value>) {
        let bytes = parsed_weight(text_bytes);
        if bytes > MAXIMUM_TEMPLATE_CACHE_BYTES {
            return;
        }

        self.bytes += bytes;
        self.entries.push_back(CachedTemplate { digest, bytes, template });

        while self.entries.len() > MAXIMUM_COMPILED_TEMPLATES
            || self.bytes > MAXIMUM_TEMPLATE_CACHE_BYTES
        {
            let Some(oldest) = self.entries.pop_front() else { break };

            self.bytes -= oldest.bytes;
        }
    }
}

thread_local! {
    static TEMPLATES: RefCell<TemplateCache> = RefCell::default();
}

/// Renders a template job, whose body is `[template, request]`, parsing the template only when
/// this worker has not seen it. Everything the answer depends on is the same as when the job is
/// run without the cache: an invalid body is refused with the same reason.
fn render_template_job(body: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
    let invalid = |_| refusal(ErrorKind::Request, "The request body is not valid JSON");
    let [template, request]: [&RawValue; 2] = serde_json::from_slice(body).map_err(invalid)?;
    let digest: [u8; 32] = Sha256::digest(template.get().as_bytes()).into();
    let cached = TEMPLATES.with(|cache| cache.borrow_mut().get(&digest));
    let template = match cached {
        Some(template) => template,
        None => {
            let parsed = Arc::new(serde_json::from_str::<Value>(template.get()).map_err(invalid)?);

            TEMPLATES.with(|cache| {
                cache.borrow_mut().insert(digest, template.get().len(), parsed.clone())
            });

            parsed
        }
    };
    let request: Value = serde_json::from_str(request.get()).map_err(invalid)?;

    pressjet_engine::render_parsed_template(&template, request, limits)
}

/// Merges the PDFs of a batch in order, with a bookmark for each.
fn merge_batch(body: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
    let parts = decode_merge_body(body)
        .ok_or_else(|| refusal(ErrorKind::Request, "The batch merge body is not valid"))?;
    let (titles, pdfs): (Vec<String>, Vec<&[u8]>) = parts.into_iter().unzip();

    pressjet_engine::merge_pdf_slices_with_bookmarks(&pdfs, &titles, limits).map_err(|reason| {
        let kind =
            if reason.contains("budget exceeded") { ErrorKind::Limit } else { ErrorKind::Document };

        refusal(kind, &reason)
    })
}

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

/// Predictions from the native checker. Never imply that a browser ran here.
fn compatibility(report: &Value) -> Value {
    let mut differences = Vec::new();
    for (i, d) in report["diagnostics"].as_array().into_iter().flatten().enumerate() {
        if d["severity"] == "info" {
            continue;
        }
        let code = d["code"].as_str().unwrap_or_default();
        let message = d["message"].as_str().unwrap_or_default();
        let (reason, fix) = match code {
            "ignored_html" if message.contains("scripts") => (
                "Chromium can execute JavaScript before printing. PressJet prints the supplied DOM.",
                "Snapshot the DOM after the application finishes rendering and send that HTML.",
            ),
            "ignored_css" => (
                "Chromium may apply this declaration or rule. PressJet ignores it.",
                d["fix"].as_str().unwrap_or_default(),
            ),
            "font_substituted" | "missing_glyph" => (
                "Different font coverage or metrics can change line breaks and pagination.",
                d["fix"].as_str().unwrap_or_default(),
            ),
            "missing_resource" => (
                "A browser can load this resource from the page origin. PressJet needs an attachment or an approved URL.",
                d["fix"].as_str().unwrap_or_default(),
            ),
            "ignored_html" | "unsupported_svg" | "unsupported_generated_content" => (
                "The native print profile omits or simplifies this content.",
                d["fix"].as_str().unwrap_or_default(),
            ),
            _ if d["severity"] == "error" => (
                "The native check found content that may be missing or clipped.",
                d["fix"].as_str().unwrap_or_default(),
            ),
            _ => continue,
        };
        differences.push(serde_json::json!({"diagnostic":i,"reason":reason,"fix":fix}));
    }
    serde_json::json!({"reference":"Chromium","method":"static","differences":differences})
}

pub(crate) fn font_attachment(data: &[u8]) -> bool {
    matches!(data.get(..4), Some(b"wOFF" | b"wOF2" | b"OTTO" | b"\0\x01\0\0"))
}

/// Runs one job. HTML is compiled into a native document first, and a check of HTML reports
/// what the compiler noticed with the layout report.
pub fn run_job(
    operation: Operation,
    body: Vec<u8>,
    limits: &Limits,
    signer: Option<&Signer>,
    images: BTreeMap<String, Vec<u8>>,
    layout_error: &mut bool,
) -> Result<Output, Error> {
    if operation == Operation::Sign {
        let stamped = stamped_sign_request(&body)?;

        return render(operation, stamped.as_deref().unwrap_or(&body), limits, signer)
            .map(Output::Bytes);
    }

    if operation == Operation::TemplateRender {
        return render_template_job(&body, limits).map(Output::Bytes);
    }

    if !matches!(operation, Operation::Html | Operation::Check) {
        return render(operation, &body, limits, signer).map(Output::Bytes);
    }

    let mut assets = ImageAssets::with_capacity(images.len());
    // The parsed request is released here, once compiled: rendering starts without it.
    let mut sources = pressjet_html::SourceMap::default();
    let compat;
    let mut settings = pressjet_engine::PrintSettings::default();
    let compiled = {
        let mut request: Value = match serde_json::from_slice(&body) {
            Ok(request) => request,
            Err(_) => return render(operation, &body, limits, signer).map(Output::Bytes),
        };
        if request.get("html").is_none() {
            return render(operation, &body, limits, signer).map(Output::Bytes);
        }
        drop(body);
        let fields = request
            .as_object_mut()
            .ok_or_else(|| refusal(ErrorKind::Request, "The request body must be an object"))?;
        compat = match fields.remove("compat") {
            None => false,
            Some(Value::Bool(enabled)) if operation == Operation::Check => enabled,
            _ => {
                return Err(refusal(
                    ErrorKind::Request,
                    "compat is a boolean for HTML checks only",
                ));
            }
        };
        // HTTP prints controls by default. Keep the CLI's interactive form workflow.
        fields.entry("forms").or_insert_with(|| Value::from("static"));

        if fields.contains_key("options") {
            fields.entry("version").or_insert(Value::from(1));
        }
        let date = time::OffsetDateTime::now_utc().date();
        let print = pressjet_html::print::Options::take(
            fields,
            format!("{}/{}/{}", date.month() as u8, date.day(), date.year()),
        )
        .map_err(|message| refusal(ErrorKind::Request, message))?;
        if let Some(options) = &print {
            settings.scale = options.scale;
            settings.ranges = options.ranges.clone();
        }
        if fields.get("version").and_then(Value::as_f64) != Some(1.0) {
            return Err(refusal(
                ErrorKind::Request,
                "Unsupported protocol version: send \"version\": 1",
            ));
        }

        let mut references = HashMap::with_capacity(images.len());
        let mut programs = HashMap::new();
        for (name, bytes) in images {
            // Only the faces selected by the cascade need a base64 string.
            // References are local to this frame and never resolved as paths.
            if font_attachment(&bytes) {
                let key =
                    format!("pressjet-font:{}", URL_SAFE_NO_PAD.encode(Sha256::digest(&bytes)));
                let map = fields
                    .entry("images")
                    .or_insert_with(|| serde_json::json!({}))
                    .as_object_mut()
                    .ok_or_else(|| refusal(ErrorKind::Request, "images must be an object"))?;
                map.insert(name, Value::String(key.clone()));
                programs.insert(key, bytes);
                continue;
            }
            // SVG markup uses the HTML compiler's self-contained SVG profile.
            if bytes.len() <= 180_000
                && bytes.windows(4).any(|w| w == b"<svg")
                && std::str::from_utf8(&bytes).is_ok()
            {
                let map = fields
                    .entry("images")
                    .or_insert_with(|| serde_json::json!({}))
                    .as_object_mut()
                    .ok_or_else(|| refusal(ErrorKind::Request, "images must be an object"))?;
                map.insert(
                    name,
                    Value::String(base64::engine::general_purpose::STANDARD.encode(bytes)),
                );
                continue;
            }
            // The layout needs to commit to the image content, including when it is signed.
            let reference =
                format!("pressjet-image:{}", URL_SAFE_NO_PAD.encode(Sha256::digest(&bytes)));
            references.insert(name, reference.clone());
            assets.entry(reference).or_insert_with(|| bytes.into());
        }
        // The parser stops at the elements a document within the node budget can hold.
        let checker = pressjet_engine::ImageChecker::new(Some(&assets), limits);
        let mut compiled = pressjet_html::compile_for_print(
            fields,
            &pressjet_engine::font_families(),
            &references,
            Some(limits.maximum_nodes),
            print.as_ref(),
            Some(&|source| checker.is_readable(source)),
            (operation == Operation::Check).then_some(&mut sources),
        );
        if !programs.is_empty()
            && let Ok(result) = &mut compiled
            && let Some(fonts) = result.body.get_mut("fonts").and_then(Value::as_array_mut)
        {
            for font in fonts {
                if let Some(bytes) =
                    font.get("src").and_then(Value::as_str).and_then(|id| programs.get(id))
                {
                    font["src"] =
                        Value::String(base64::engine::general_purpose::STANDARD.encode(bytes));
                }
            }
        }
        compiled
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
                Some(body) => pressjet_engine::check_print_layout_with_images(
                    body.get("layout"),
                    body.get("fonts"),
                    limits,
                    &settings,
                    Some(&assets),
                ),
                None => {
                    serde_json::json!({ "ok": false, "pageCount": 0, "pages": [], "diagnostics": [] })
                }
            };

            if found.iter().any(|entry| entry["severity"] == "error") {
                report["ok"] = Value::Bool(false);
            }

            if let Some(diagnostics) = report["diagnostics"].as_array_mut() {
                if !diagnostics.is_empty() {
                    let mut by_pointer = HashMap::new();
                    for (i, node) in sources.nodes.iter().enumerate() {
                        if let (Some((line, _)), Some(path)) = (&node.element, &node.path) {
                            by_pointer.insert(sources.pointer(i), (line, path));
                        }
                    }
                    for d in diagnostics.iter_mut() {
                        let mut pointer = d["pointer"].as_str().unwrap_or_default();
                        while !pointer.is_empty() {
                            if let Some((line, path)) = by_pointer.get(pointer) {
                                d["source"] = "html".into();
                                d["line"] = (**line).into();
                                d["element"] = Value::String((*path).clone());
                                break;
                            }
                            pointer = pointer.rsplit_once('/').map_or("", |v| v.0);
                        }
                    }
                }
                diagnostics.splice(0..0, found);
                diagnostics.sort_by_key(|d| match d["severity"].as_str() {
                    Some("error") => 0,
                    Some("warning") => 1,
                    _ => 2,
                });
            }

            if compat {
                report["compatibility"] = compatibility(&report);
            }
            Ok(Output::Bytes(report.to_string().into_bytes()))
        }
        // The compiled layout is handed over and released once its tree is built.
        (_, Ok(compiled)) => {
            let (layout, fonts) = match compiled.body {
                Value::Object(mut body) => (body.remove("layout"), body.remove("fonts")),
                _ => (None, None),
            };

            let (pdf, errors) =
                generate_checked_html_output(layout, fonts, limits, &assets, &settings)
                    .map_err(Error::from_reason)?;
            *layout_error = errors;
            Ok(pdf)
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

/// The request in a spooled job's file, parsed where it lies, with the images left in the file:
/// `None` when it is not JSON or the file cannot be read. The mapping lives as long as the images
/// read from it, until the job ends.
fn read_spooled(spool: &crate::protocol::Spooled) -> Option<(Value, ImageAssets)> {
    let map = crate::spool::map(&spool.path).ok()?;
    let (mut request, images) = pressjet_engine::parse_request_in_place(Arc::new(map))?;

    if spool.strip_storage
        && let Some(fields) = request.as_object_mut()
    {
        fields.remove("store");
        fields.remove("metadata");
    }

    Some((request, images))
}

/// Whether [`run_job`] would pass the body straight to the engine: every operation it does not
/// rewrite first (signing stamps the request) or compile (HTML and checks).
fn hands_body_over(operation: Operation) -> bool {
    !matches!(
        operation,
        Operation::Sign | Operation::TemplateRender | Operation::Html | Operation::Check
    )
}

/// After a burst, return free pages to glibc without repeatedly faulting them
/// back in between jobs. The reply has already been sent. A new frame wakes
/// poll immediately and the pending trim follows the last job in the burst.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn worker_idle() -> bool {
    let mut fd = libc::pollfd { fd: libc::STDIN_FILENO, events: libc::POLLIN, revents: 0 };
    // SAFETY: fd is one writable poll descriptor valid throughout the call.
    // On error, trim now and let read_job handle the pipe as usual.
    #[allow(unsafe_code)]
    unsafe {
        libc::poll(&mut fd, 1, 100) <= 0
    }
}

/// Release a large high-water mark even when the next job is already waiting.
/// Workers are single threaded. Use the main arena counter available on older
/// glibc too. A wrapped counter only defers trimming until the next idle period.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn excess_free_heap() -> bool {
    // SAFETY: glibc takes the arena lock and returns a snapshot by value.
    #[allow(unsafe_code, deprecated)]
    unsafe {
        libc::mallinfo().fordblks >= 4 * 1024 * 1024
    }
}

pub fn run(heap_mb: Option<usize>) -> io::Result<()> {
    if let Some(megabytes) = heap_mb {
        limit(Limit::Memory(megabytes))?;
    }

    crate::programs::install();
    let mut input = BufReader::with_capacity(1 << 16, io::stdin().lock());
    // Unbuffered: a result frame leaves in one vectored write, so a buffer would only copy it.
    let mut output = io::stdout().lock();

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    let mut trim = false;
    while let Some(job) = read_job(&mut input)? {
        // Skip trimming for small jobs. Streamed and spooled jobs have an empty body.
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        {
            trim |= crate::protocol::trim_job(
                job.body.len(),
                job.request.is_some() || job.spool.is_some(),
            );
        }
        let limit = job.limits.maximum_response_bytes;

        // Verification codes are signed only for the key scope the server sent with the job, and
        // the fonts and images it caches are found again only by jobs of the same key.
        let (cache_scope, verification) = (job.cache_scope, job.verification);
        let mut layout_error = false;
        let render = || -> Result<Output, Error> {
            // A spooled request's PDF is written straight to the output, JPEGs and all.
            if let Some(spool) = &job.spool {
                let (request, images) = read_spooled(spool).unzip();
                return pressjet_engine::generate_value_output(
                    request,
                    images.unwrap_or_default(),
                    &job.limits,
                );
            }

            if job.page_count {
                count_pages(&job.body, &job.limits)
            } else if job.batch_merge {
                merge_batch(&job.body, &job.limits)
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
            } else if let Some(request) = job.request {
                // Parsed as it was read: the body was never held.
                pressjet_engine::run_value(
                    job.operation,
                    request,
                    &job.limits,
                    job.signer.as_deref(),
                )
            } else if hands_body_over(job.operation) {
                // The body is released once parsed, before the document is laid out and written.
                pressjet_engine::run_owned(
                    job.operation,
                    job.body,
                    &job.limits,
                    job.signer.as_deref(),
                )
            } else {
                return run_job(
                    job.operation,
                    job.body,
                    &job.limits,
                    job.signer.as_deref(),
                    job.images,
                    &mut layout_error,
                );
            }
            .map(Output::Bytes)
        };
        let render = || krilla::reuse::render(render);
        let result = pressjet_engine::with_cache_scope(cache_scope, || {
            pressjet_html::with_stylesheet_cache(cache_scope, || {
                pressjet_engine::with_verification_scope(verification, render)
            })
        })
        .and_then(|pdf| {
            if pdf.len() > limit {
                Err(Error {
                    kind: ErrorKind::Limit,
                    message: "Output byte budget exceeded".to_string(),
                })
            } else {
                Ok(pdf)
            }
        });

        write_output(&mut output, result, layout_error)?;
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        if trim
            && (cfg!(target_feature = "crt-static")
                || excess_free_heap()
                || (input.buffer().is_empty() && worker_idle()))
        {
            trim = false;
            // Give the next small job room to reuse the heap without frequent mappings.
            // SAFETY: glibc manages its own free pages and locks allocator setting changes.
            #[allow(unsafe_code)]
            unsafe {
                libc::malloc_trim(0);
                #[cfg(target_feature = "crt-static")]
                {
                    libc::mallopt(libc::M_TOP_PAD, 128 * 1024);
                    libc::mallopt(libc::M_MMAP_THRESHOLD, 1024 * 1024);
                }
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_and_inline_faces_produce_the_same_document() {
        let bytes = include_bytes!("../../pressjet-engine/fonts/Archivo_400Regular.ttf");
        let render = |src: String, images| {
            let body = serde_json::json!({"version":1,"html":"<style>@font-face{font-family:Report;src:url(text.ttf)}p{font-family:Report}</style><p>Heading</p>", "images":{"text.ttf":src}});
            run_job(
                Operation::Html,
                serde_json::to_vec(&body).unwrap(),
                &Limits::default(),
                None,
                images,
                &mut false,
            )
            .unwrap()
            .into_bytes()
            .unwrap()
        };
        let inline =
            render(base64::engine::general_purpose::STANDARD.encode(bytes), BTreeMap::new());
        let binary =
            render(String::new(), BTreeMap::from([("text.ttf".to_string(), bytes.to_vec())]));
        assert!(inline.starts_with(b"%PDF"));
        assert!(inline == binary);
    }

    fn template(text: &str) -> Value {
        serde_json::json!({"v": 1, "root": ["document", ["page", ["text", text]]]})
    }

    fn digest(number: usize) -> [u8; 32] {
        Sha256::digest(number.to_le_bytes()).into()
    }

    #[test]
    fn the_cache_keeps_the_most_recently_used_templates_and_drops_the_oldest() {
        let mut cache = TemplateCache::default();

        for number in 0..MAXIMUM_COMPILED_TEMPLATES {
            cache.insert(digest(number), 100, Arc::new(template("t")));
        }
        // Using the oldest makes it the newest, so the next to go is the one after it.
        assert!(cache.get(&digest(0)).is_some());
        cache.insert(digest(MAXIMUM_COMPILED_TEMPLATES), 100, Arc::new(template("t")));

        assert_eq!(cache.entries.len(), MAXIMUM_COMPILED_TEMPLATES);
        assert!(cache.get(&digest(0)).is_some());
        assert!(cache.get(&digest(1)).is_none(), "the least recently used was dropped");
        assert!(cache.get(&digest(MAXIMUM_COMPILED_TEMPLATES)).is_some());
    }

    #[test]
    fn the_cache_is_bounded_in_bytes_and_keeps_no_template_larger_than_its_budget() {
        let mut cache = TemplateCache::default();
        // Text that weighs a little over a third of the budget once parsed.
        let third = MAXIMUM_TEMPLATE_CACHE_BYTES / 3 / PARSED_BYTES_PER_TEXT_BYTE + 1;

        for number in 0..3 {
            cache.insert(digest(number), third, Arc::new(template("t")));
        }
        assert_eq!(cache.entries.len(), 2, "the third pushed the first out");
        assert!(cache.bytes <= MAXIMUM_TEMPLATE_CACHE_BYTES);
        // Text under the budget as text, but over it once parsed, is not kept either.
        let heavy = MAXIMUM_TEMPLATE_CACHE_BYTES / PARSED_BYTES_PER_TEXT_BYTE + 1;
        assert!(heavy < MAXIMUM_TEMPLATE_CACHE_BYTES);
        cache.insert(digest(9), heavy, Arc::new(template("t")));
        assert!(cache.get(&digest(9)).is_none());
        assert_eq!(cache.entries.len(), 2);
    }

    #[test]
    fn an_entry_is_weighed_by_its_parsed_size_not_its_text() {
        let mut cache = TemplateCache::default();

        cache.insert(digest(1), 1000, Arc::new(template("t")));

        assert_eq!(cache.bytes, 1000 * PARSED_BYTES_PER_TEXT_BYTE);
        assert_eq!(parsed_weight(usize::MAX), usize::MAX);
    }

    #[test]
    fn a_template_job_answers_the_same_with_the_cache_as_without_it() {
        let limits = Limits::default();
        let body = serde_json::to_vec(&serde_json::json!([
            template("Cached"), {"version": 1, "data": {}}
        ]))
        .expect("body");
        let direct = render(Operation::TemplateRender, &body, &limits, None).expect("a PDF");

        // The first job parses the template, the second finds it.
        let first = render_template_job(&body, &limits).expect("a PDF");
        let cached = TEMPLATES.with(|cache| cache.borrow().entries.len());
        let second = render_template_job(&body, &limits).expect("a PDF");

        assert_eq!(cached, 1);
        assert_eq!(TEMPLATES.with(|cache| cache.borrow().entries.len()), 1);
        assert_eq!((&first, &second), (&direct, &direct));
        // The request is still refused as before, and a refusal caches nothing.
        let invalid =
            render_template_job(br#"[{"v":2,"root":1},{"version":1,"data":{}}]"#, &limits);
        assert!(invalid.is_err());
        let wrong = render_template_job(b"[1]", &limits).expect_err("refused");
        assert_eq!(wrong.message, "The request body is not valid JSON");
    }
}
