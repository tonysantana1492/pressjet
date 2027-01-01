//! `pressjet`: the PDF rendering server and its command line.
//!
//! One binary runs in several modes:
//! - `pressjet serve` (the default) is the HTTP server. It authenticates, rate-limits and admits
//!   requests, and hands each job to a worker process.
//! - `pressjet worker` is one of those processes: it renders jobs read from standard input.
//! - `pressjet render` renders a file on this machine without a server and reports what is wrong
//!   with its layout; `pressjet check` reports without rendering.
//! - `pressjet guide` prints the document format guide written for people and AI agents.
//! - `pressjet keys new` makes an API key and the key-file line for it.
//! - `pressjet healthcheck` asks the running server for its health, so an image without a shell
//!   can still be probed.

// Releases ship a glibc build (glibc 2.28 and later, the default Linux binary and the Docker
// image), which keeps the system allocator, and a static musl build, which uses dlmalloc. Both
// were chosen by measurement in bench/perf/ALLOCATOR.md: musl's malloc took 30-89 % more CPU,
// mimalloc used up to 45 % more peak memory and, by default, does not fit the worker's heap limit,
// and the glibc build renders with less CPU than the static one (15 % less on invoice-1650).
#[cfg(target_env = "musl")]
#[global_allocator]
static ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

/// glibc maps blocks of at least 128 KiB on their own and unmaps them when freed, but raises that
/// threshold to the size of each mapped block it frees, so after the first large request every
/// image, base64 string and PDF buffer comes from the heap, and memory freed while a request is
/// handled stays resident. A fixed threshold keeps returning them: the request's text is released
/// as its images are decoded, and each image as it is written into the PDF. Mapping every block
/// of 64 KiB costs a small document about a tenth more CPU, so a worker switches only when its
/// first large job arrives (see `worker::run`); the HTTP process switches when it starts.
#[allow(unsafe_code)]
pub(crate) fn return_large_blocks_when_freed() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: mallopt only changes allocator settings, under the allocator's own lock.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 64 * 1024);
    }
}

mod artifact;
mod config;
mod dev;
mod fonts;
mod html;
mod inspect;
mod keys;
mod limiter;
mod listener;
mod mcp;
mod metrics;
mod pool;
mod programs;
mod protocol;
mod redaction;
mod report;
mod server;
mod signatures;
mod signing;
mod spool;
mod template;
mod template_registry;
mod tenancy;
#[cfg(test)]
mod test_schema;
mod tickets;
mod webhook_transport;
mod worker;

use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use pressjet_engine::{Limits, Operation};
use serde_json::Value;

use crate::config::{Authentication, Config, local_limits};
use crate::keys::{KeyRing, Kind};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The document format guide, every rule and style; `pressjet guide <topic>` prints one section.
const GUIDE: &str = include_str!("guide.md");

/// The short guide the Agent Skill in `skills/pressjet-pdf` carries: the one command, an example
/// and the rules that prevent most mistakes. Every token of it is read again on each turn of an
/// agent's session, so the details stay in `GUIDE`, fetched when needed.
#[cfg(test)]
const SKILL: &str = include_str!("skill.md");

const IMAGE_EXTENSIONS: [&str; 3] = [".png", ".jpg", ".jpeg"];

const HELP: &str = "pressjet: fast PDF rendering

Usage:
  pressjet signing serve|worker|mail  Run the local signing API, PDF worker or mail worker
  pressjet [serve]                  Run the HTTP server (configured by PRESSJET_* variables)
  pressjet render <file> [options]  Render a document on this machine and report layout problems
      -o, --output <file>           Where to write the result (default: standard output)
      --operation <name>            generate (default), preview, draw, merge, overlay, rasterize,
                                    check, encrypt, validate-signatures,
                                    edit-text or read-text
      --png <prefix>                Also write the pages as <prefix>-<page>.png, to look at them
      --scale <number>              Size of those images; 1 is 72 pixels per inch (default 1)
      --pages <list>                The pages to write as images, such as 1,3-5 (default: all)
      --dictionary-hyphens          Use bundled dictionaries for automatic hyphenation in render
      --pagination <mode>           HTML pagination for render, check and inspect (smart or chromium)
      --quiet                       Do not print the layout report and page summary
      --text                        Also print every page's text on standard output (needs -o)
      --embedded-images-only        Read image data from the document only
  pressjet check <file> [--json]    Report layout problems without writing a PDF
  pressjet inspect <file> [options] Explain how a document was laid out: pages, page breaks, timings
      --html [--css <file>]         Read the file as HTML (the default for .html and .htm files)
      --json                        Read the file as JSON (the default for any other file)
      --data <file>                 Read the file as a template and expand it with this data
      --pages <from>-<to>           List only these pages, their boxes (JSON) and breaks
      --json-report                 Print the inspection as JSON
      -o, --output <file>           Also write the PDF
  pressjet template check <template> <data>          Check a v1 template against JSON data
  pressjet template render <template> <data> <pdf>   Write a PDF from a v1 template
  pressjet dev <source> --data <data>               Preview a local template while editing
  pressjet redact plan <input.pdf> <selectors.json> <plan.json> [--plan-key-file <key>]
  pressjet redact preview <input.pdf> <plan.json> <preview.pdf> [--plan-key-file <key>]
  pressjet redact apply <input.pdf> <plan.json> <output.pdf> [--plan-key-file <key>]
  pressjet redact batch <manifest.json> [--plan-key-file <key>]
      --plan-key-file <file>        32 to 1024 secret bytes that issue and check plans
                                    (default: ~/.config/pressjet/redaction-plan.key)
  pressjet redact <input.pdf> <rectangles.json> <output.pdf>
  pressjet form flatten <input.pdf> <output.pdf>  Paint an unsigned form into static page content
  pressjet compile <file.html>      Print the native document an HTML file compiles to
  pressjet mcp [--workspace <dir>]  Run the local MCP server over standard input and output
  pressjet guide [topic]            Print the document format guide, or one section of it
  pressjet keys new [options]       Make an API key and the line for the key file
  pressjet keys verification        Make a key that signs verification codes
  pressjet keys ticket              Make a key that signs render tickets (PRESSJET_TICKET_KEYS)
  pressjet verify <code> [options]  Read a scanned verification code; exit 1 when it does not hold
      --document <file>             The source document, to check it is the one the code names
      --key <public key>            The public key to check the signature with
      --key-scope <16 hex digits>   Accept only codes issued for this API key scope
      --id <name>                   The key's name in logs and limits (default: key)
      --publishable                 A browser key limited to allowed origins
  pressjet signatures validate <file.pdf> [options]  Validate PAdES signatures; exit 1 when one fails
      --trust <anchors.pem>         Trust anchors (repeatable)
      --online <host,...>           Also fetch revocation data from these hosts only
  pressjet signatures extend <file.pdf> --level <B-T|B-LT|B-LTA> --tsa <url> -o <out.pdf>
                                    Time-stamp and archive signatures without a key
  pressjet signatures prepare <file.pdf> --certificate <chain.pem> --algorithm <name> -o <request.json>
                                    Prepare a signature whose key is held elsewhere (HSM, KMS, remote)
  pressjet signatures complete <request.json> --signature <raw> -o <out.pdf>
                                    Embed the signature returned for a prepared request
  pressjet healthcheck              Exit 0 when the local server answers its health check
  pressjet --version                Print the version

A <file> of '-' reads standard input. A .py, .js or .mjs file is run with python3 or node and
must print the document as JSON. A render file is either a document (a node of type
\"document\") or a full request body with \"version\": 1. An image \"src\" may be the path of a PNG
or JPEG file, relative to the document. `check` and `inspect` exit 1 when the report has errors.

Server workers use adaptive stream and font reuse by default. Set
PRESSJET_RENDER_MODE=legacy to disable reuse.

Local render, check, template, dev and redact commands read PRESSJET_MAX_PIXELS
(default 24000000, range 1 to 200000000). Redact commands stop after
PRESSJET_REDACTION_TIMEOUT_MS (default 30000, range 100 to 600000).

Documentation: https://pressjet.dev/docs/ (CLI reference: https://pressjet.dev/docs/cli/)";

const RENDER_MODE: &str = "PRESSJET_RENDER_MODE";
const OLD_REUSE_FLAG: &str = "PRESSJET_EXPERIMENTAL_REUSE";
static REUSE_ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

fn configure_reuse() -> Result<(), String> {
    let enabled = match std::env::var(RENDER_MODE).as_deref() {
        Ok("adaptive") => true,
        Ok("legacy") => false,
        Err(std::env::VarError::NotPresent) => match std::env::var(OLD_REUSE_FLAG).as_deref() {
            Ok("true") | Err(std::env::VarError::NotPresent) => true,
            Ok("false") => false,
            _ => return Err(format!("{OLD_REUSE_FLAG} must be true or false")),
        },
        _ => return Err(format!("{RENDER_MODE} must be adaptive or legacy")),
    };
    REUSE_ENABLED.get_or_init(|| enabled);
    Ok(())
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();

    let server = matches!(words.as_slice(), [] | ["serve"]);
    if (server || matches!(words.as_slice(), ["worker", ..]))
        && let Err(reason) = configure_reuse()
    {
        eprintln!("pressjet: {reason}");
        std::process::exit(2);
    }

    // Every mode that renders, and the server that starts the workers, reads the deployment's fonts.
    let renders = !matches!(
        words.as_slice(),
        ["guide" | "healthcheck" | "--version" | "-V" | "version" | "--help" | "-h" | "help"]
            | ["keys", ..]
    );

    let installed = fonts::install_from_environment()
        .and_then(|_| fonts::install_verification_key_from_environment());

    if renders && let Err(reason) = installed {
        eprintln!("pressjet: {reason}");
        std::process::exit(1);
    }

    if matches!(words.as_slice(), [] | ["serve"]) {
        return_large_blocks_when_freed();
    }

    let code = match words.as_slice() {
        [] | ["serve"] => serve_from_environment(),
        ["worker", value] => match value.parse::<usize>() {
            Ok(heap_mb) if heap_mb > 0 => i32::from(worker::run(Some(heap_mb)).is_err()),
            _ => 2,
        },
        ["worker"] => i32::from(worker::run(None).is_err()),
        ["mcp"] => report(mcp::serve(Path::new("."))),
        ["mcp", "--workspace", dir] => report(mcp::serve(Path::new(dir))),
        ["healthcheck"] => i32::from(!healthy()),
        ["render", rest @ ..] => report(render(rest)),
        ["check", rest @ ..] => match check(rest) {
            Ok(sound) => i32::from(!sound),
            Err(reason) => {
                eprintln!("pressjet: {reason}");
                2
            }
        },
        ["inspect", rest @ ..] => match inspect::command(rest) {
            Ok(sound) => i32::from(!sound),
            Err(reason) => {
                eprintln!("pressjet: {reason}");
                2
            }
        },
        ["signatures", rest @ ..] => signatures::command(rest),
        ["signing", mode @ ("serve" | "worker" | "mail")] => report(signing::command(mode)),
        ["template", args @ ..] => template::command(args),
        ["dev", args @ ..] => report(dev::command(args)),
        [redaction::CHILD] => redaction::child(local_limits()),
        ["redact", arguments @ ..] => {
            report(local_limits().and_then(|limits| redaction::run(arguments, &limits)))
        }
        ["form", "flatten", input, output] => report(local_limits().and_then(|limits| {
            let pdf = redaction::read_pdf(Path::new(input))?;
            let bytes =
                pressjet_engine::flatten_form(&pdf, &limits).map_err(|error| error.to_string())?;
            redaction::publish(Path::new(output), &bytes)
        })),
        ["compile", input] => report(read_request(input, false).map(|body| println!("{body}"))),
        ["guide"] => {
            println!("{}", GUIDE.trim_end());
            0
        }
        ["guide", topic] => match guide_section(topic) {
            Some(section) => {
                println!("{}", section.trim_end());
                0
            }
            None => {
                eprintln!(
                    "pressjet: no guide section \"{topic}\"; the topics are {}",
                    guide_topics().join(", ")
                );
                2
            }
        },
        ["keys", "new", rest @ ..] => report(new_key(rest)),
        ["keys", "verification"] => report(new_verification_key()),
        ["keys", "ticket"] => report(tickets::new_key().map(|key| {
            println!(
                "Ticket key (keep it secret; put it first in PRESSJET_TICKET_KEYS on every replica):\n  {key}"
            );
        })),
        ["verify", rest @ ..] => match verify(rest) {
            Ok(valid) => i32::from(!valid),
            Err(reason) => {
                eprintln!("pressjet: {reason}");
                2
            }
        },
        ["--version" | "-V" | "version"] => {
            println!("pressjet {VERSION}");
            0
        }
        ["--help" | "-h" | "help"] => {
            println!("{HELP}");
            0
        }
        _ => {
            eprintln!("{HELP}");
            2
        }
    };

    std::process::exit(code);
}

fn report(result: Result<(), String>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(reason) => {
            eprintln!("pressjet: {reason}");
            1
        }
    }
}

/// The value after `name` in `arguments`, if `name` is present.
fn option<'a>(arguments: &[&'a str], names: &[&str]) -> Result<Option<&'a str>, String> {
    match arguments.iter().position(|argument| names.contains(argument)) {
        None => Ok(None),
        Some(index) => arguments
            .get(index + 1)
            .copied()
            .map(Some)
            .ok_or_else(|| format!("{} needs a value", names[0])),
    }
}

/// Refuses flags the command does not know, so a typo never changes what it does.
fn known_flags(arguments: &[&str], with_value: &[&str], switches: &[&str]) -> Result<(), String> {
    let mut index = 0;

    while index < arguments.len() {
        let argument = arguments[index];

        if with_value.contains(&argument) {
            // A value may begin with a dash, as a base64url key does; only another option of this
            // command, or nothing, means the value is missing.
            if arguments
                .get(index + 1)
                .is_none_or(|value| with_value.contains(value) || switches.contains(value))
            {
                return Err(format!("{argument} needs a value"));
            }
            index += 2;
        } else if switches.contains(&argument) || argument == "-" || !argument.starts_with('-') {
            index += 1;
        } else {
            return Err(format!("unknown option \"{argument}\"; see pressjet --help"));
        }
    }

    Ok(())
}

/// The arguments that are neither options nor their values.
fn positional<'a>(arguments: &[&'a str], with_value: &[&str]) -> Vec<&'a str> {
    let mut found = Vec::new();
    let mut index = 0;

    while index < arguments.len() {
        if with_value.contains(&arguments[index]) {
            index += 2;
        } else {
            if arguments[index] == "-" || !arguments[index].starts_with('-') {
                found.push(arguments[index]);
            }

            index += 1;
        }
    }

    found
}

/// Replaces every image `src` that names a PNG or JPEG file with the file's bytes, so a document
/// written by hand or by an agent does not have to carry base64. Paths are relative to `base`.
fn attach_images(node: &mut Value, base: &Path) -> Result<(), String> {
    let Some(fields) = node.as_object_mut() else { return Ok(()) };
    let is_image = fields.get("type").and_then(Value::as_str) == Some("image");

    if is_image {
        let source = fields.get_mut("properties").and_then(|properties| properties.get_mut("src"));

        if let Some(source) = source {
            let named = source.as_str().filter(|text| {
                let lowered = text.to_lowercase();

                text.len() < 1024
                    && !lowered.starts_with("data:")
                    && IMAGE_EXTENSIONS.iter().any(|extension| lowered.ends_with(extension))
            });

            if let Some(name) = named {
                let bytes = std::fs::read(base.join(name))
                    .map_err(|error| format!("cannot read the image {name}: {error}"))?;

                *source = Value::String(STANDARD.encode(bytes));
            }
        }
    }

    if let Some(children) = fields.get_mut("children").and_then(Value::as_array_mut) {
        for child in children {
            attach_images(child, base)?;
        }
    }

    Ok(())
}

/// Gives a PDF/A document made on this machine today's date when it states none, since an
/// archival PDF must record when it was made and the engine reads no clock.
fn date_archival_layout(layout: Option<&mut Value>) {
    let Some(properties) =
        layout.and_then(|doc| doc.get_mut("properties")).and_then(Value::as_object_mut)
    else {
        return;
    };
    let archival = match properties.get("conformance") {
        Some(Value::String(name)) => name == "pdf-a-2b",
        Some(Value::Array(names)) => names.iter().any(|name| name == "pdf-a-2b"),
        _ => false,
    };

    if archival && !properties.contains_key("created") {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        let (days, seconds) = (now / 86_400, now % 86_400);
        // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
        let z = days as i64 + 719_468;
        let era = z.div_euclid(146_097);
        let day_of_era = z - era * 146_097;
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let month_index = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * month_index + 2) / 5 + 1;
        let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        let stamp = format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
            seconds / 3600,
            seconds % 3600 / 60,
            seconds % 60
        );

        properties.insert("created".into(), Value::String(stamp));
    }
}

thread_local! {
    /// What the HTML compiler reported for the document being read, for its layout report.
    static COMPILED: std::cell::RefCell<Vec<Value>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Compiles an HTML request into a native one; its diagnostics join the layout report. With
/// `sources` it also returns, for an inspection, the lines of the HTML each node of the body came
/// from, the time compiling took and the diagnostics.
fn compile_html_recording(
    request: Value,
    sources: bool,
) -> Result<(Value, Option<pressjet_engine::HtmlSources>), String> {
    let fields = request.as_object().ok_or("the request must be an object")?;
    let families = pressjet_engine::font_families();
    let checker = pressjet_engine::ImageChecker::new(None, &local_limits()?);
    let mut map = pressjet_html::SourceMap::default();
    let compiled = pressjet_html::compile_for_print(
        fields,
        &families,
        &std::collections::HashMap::new(),
        None,
        None,
        Some(&|source| checker.is_readable(source)),
        sources.then_some(&mut map),
    )
    .map(|compiled| {
        let recorded = sources.then(|| {
            pressjet_engine::HtmlSources::from_compiler(
                map.nodes,
                map.phases,
                compiled.diagnostics.to_json(),
            )
        });

        (compiled, recorded)
    });

    match compiled {
        Ok((compiled, recorded)) => {
            let mut body = compiled.body;

            COMPILED.with(|found| *found.borrow_mut() = compiled.diagnostics.to_json());
            date_archival_layout(body.get_mut("layout"));

            Ok((body, recorded))
        }
        Err(diagnostics) => {
            let report = serde_json::json!({ "ok": false, "pageCount": 0, "pages": [], "diagnostics": diagnostics.to_json() });

            Err(format!("the HTML cannot be rendered\n{}", report::text(&report, "html")))
        }
    }
}

/// The images and font files an HTML file names by a relative path, read from beside it.
fn local_resources(html: &str, base: &Path) -> serde_json::Map<String, Value> {
    let mut found = serde_json::Map::new();

    for marker in ["src=\"", "src='", "url(\"", "url('", "url("] {
        for (start, _) in html.match_indices(marker) {
            let rest = &html[start + marker.len()..];
            let end = rest.find(['"', '\'', ')']).unwrap_or(rest.len());
            let name = rest[..end].trim();
            let lowered = name.to_ascii_lowercase();
            let local = !name.is_empty()
                && !lowered.starts_with("data:")
                && !lowered.contains("://")
                && name.len() < 1024;
            let wanted = IMAGE_EXTENSIONS.iter().any(|extension| lowered.ends_with(extension))
                || lowered.ends_with(".ttf")
                || lowered.ends_with(".otf");

            if local
                && wanted
                && !found.contains_key(name)
                && let Ok(bytes) = std::fs::read(base.join(name))
            {
                found.insert(name.to_owned(), Value::String(STANDARD.encode(bytes)));
            }
        }
    }

    found
}

/// Replaces the `src` of each request font that names a .ttf or .otf file with its bytes.
fn attach_fonts(body: &mut Value, base: &Path) -> Result<(), String> {
    let Some(fonts) = body.get_mut("fonts").and_then(Value::as_array_mut) else { return Ok(()) };

    for source in fonts.iter_mut().filter_map(|font| font.get_mut("src")) {
        let named = source.as_str().filter(|text| {
            let lowered = text.to_lowercase();

            text.len() < 1024 && (lowered.ends_with(".ttf") || lowered.ends_with(".otf"))
        });

        if let Some(name) = named {
            let bytes = std::fs::read(base.join(name))
                .map_err(|error| format!("cannot read the font {name}: {error}"))?;

            *source = Value::String(STANDARD.encode(bytes));
        }
    }

    Ok(())
}

/// Reads a document or request file into a request body, with image and font files attached.
fn read_request(input: &str, embedded_images_only: bool) -> Result<Value, String> {
    read_request_recording(input, embedded_images_only, false, None, None, None)
        .map(|(body, _)| body)
}

/// How a file is read when its name does not say: as HTML or as a JSON document.
#[derive(Clone, Copy)]
enum Format {
    Html,
    Json,
}

/// Reads a request as [`read_request`] does; with `sources`, an HTML file also yields its source map.
fn read_request_recording(
    input: &str,
    embedded_images_only: bool,
    sources: bool,
    format: Option<Format>,
    styles: Option<&str>,
    pagination: Option<&str>,
) -> Result<(Value, Option<pressjet_engine::HtmlSources>), String> {
    let mut text = Vec::new();

    if input == "-" {
        std::io::stdin().read_to_end(&mut text).map_err(|error| error.to_string())?;
    } else if let Some(interpreter) = script_interpreter(input) {
        text = run_script(interpreter, input)?;
    } else {
        text = std::fs::read(input).map_err(|error| format!("cannot read {input}: {error}"))?;
    }

    let base = Path::new(input).parent().unwrap_or(Path::new(""));
    let lowered = input.to_ascii_lowercase();
    let html_file = match format {
        Some(format) => matches!(format, Format::Html),
        None => lowered.ends_with(".html") || lowered.ends_with(".htm"),
    };
    let mut value: Value = if html_file {
        let html = String::from_utf8(text).map_err(|_| format!("{input} is not UTF-8"))?;
        let images = local_resources(&html, base);

        serde_json::json!({ "version": 1, "html": html, "images": images })
    } else {
        serde_json::from_slice(&text).map_err(|error| format!("{input} is not JSON: {error}"))?
    };

    if let Some(path) = styles {
        let css = std::fs::read_to_string(path)
            .map_err(|error| format!("cannot read {path}: {error}"))?;

        match value.as_object_mut().filter(|fields| fields.contains_key("html")) {
            Some(fields) => fields.insert("stylesheets".into(), serde_json::json!([css])),
            None => return Err("--css needs an HTML document".into()),
        };
    }

    if let Some(mode) = pagination {
        if value.get("html").is_none() {
            return Err("--pagination needs an HTML document".into());
        }
        value["pagination"] = Value::from(mode);
    }

    if value.get("html").is_some() {
        return compile_html_recording(value, sources);
    }

    // A bare document becomes the layout of a request body.
    let mut body = if value.get("version").is_some() {
        value
    } else {
        serde_json::json!({ "version": 1, "layout": value })
    };

    if !embedded_images_only && let Some(layout) = body.get_mut("layout") {
        attach_images(layout, base)?;
    }

    if !embedded_images_only {
        attach_fonts(&mut body, base)?;
    }

    date_archival_layout(body.get_mut("layout"));

    Ok((body, None))
}

/// The topic that names each section of the guide in `pressjet guide <topic>`, by its heading.
const GUIDE_TOPICS: [(&str, &str); 8] = [
    ("app", "Documents from app data"),
    ("document", "The document"),
    ("rules", "Rules that prevent most mistakes"),
    ("pagination", "Pagination"),
    ("styles", "Styles"),
    ("structure", "Structure, standards, anchors"),
    ("data", "Documents built from data"),
    ("report", "What the report can say"),
];

fn guide_topics() -> Vec<&'static str> {
    GUIDE_TOPICS.iter().map(|(topic, _)| *topic).collect()
}

/// The section of the guide a topic names, with its heading.
fn guide_section(topic: &str) -> Option<String> {
    let wanted = topic.to_lowercase();
    let (_, heading) = GUIDE_TOPICS.iter().find(|(name, _)| *name == wanted)?;

    GUIDE
        .split("\n## ")
        .skip(1)
        .find(|section| section.lines().next() == Some(heading))
        .map(|section| format!("## {section}"))
}

/// The program that runs a script which prints a document: `python3` for `.py`, `node` for
/// `.js` and `.mjs`.
fn script_interpreter(input: &str) -> Option<&'static str> {
    let lowered = input.to_ascii_lowercase();

    if lowered.ends_with(".py") {
        Some("python3")
    } else if lowered.ends_with(".js") || lowered.ends_with(".mjs") {
        Some("node")
    } else {
        None
    }
}

/// Runs a script that builds a document and returns what it printed: the document as JSON.
/// Writing, running and rendering is then one command, and a failing script is reported with
/// the end of its error output.
fn run_script(interpreter: &str, input: &str) -> Result<Vec<u8>, String> {
    let output = std::process::Command::new(interpreter)
        .arg(input)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| format!("cannot run {interpreter} {input}: {error}"))?;

    if !output.status.success() {
        let errors = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<&str> = errors.trim_end().lines().collect();
        let tail = lines[lines.len().saturating_sub(15)..].join("\n");

        return Err(format!("{interpreter} {input} failed ({}):\n{tail}", output.status));
    }

    if output.stdout.iter().all(u8::is_ascii_whitespace) {
        return Err(format!(
            "{input} printed nothing; it must print the document as JSON on standard output, \
             for example with print(json.dumps(document))"
        ));
    }

    Ok(output.stdout)
}

/// The layout report of a request body.
fn layout_report(body: &Value, limits: &Limits) -> Result<Value, String> {
    let request = serde_json::json!({ "version": 1, "layout": body.get("layout"), "fonts": body.get("fonts") });
    let bytes =
        pressjet_engine::run(Operation::Check, request.to_string().as_bytes(), limits, None)
            .map_err(|error| error.message)?;
    let mut report: Value = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    append_html_diagnostics(&mut report);
    Ok(report)
}

fn append_html_diagnostics(report: &mut Value) {
    let compiled = COMPILED.with(|found| found.borrow().clone());

    if let Some(diagnostics) = report["diagnostics"].as_array_mut() {
        diagnostics.splice(0..0, compiled);
        diagnostics.sort_by_key(|d| match d["severity"].as_str() {
            Some("error") => 0,
            Some("warning") => 1,
            _ => 2,
        });
    }
}

/// Reads a page list such as `1,3-5` into page numbers.
fn page_list(text: &str) -> Result<Vec<usize>, String> {
    let refusal = || format!("--pages takes a list such as 1,3-5, not \"{text}\"");
    let number = |part: &str| part.trim().parse::<usize>().ok().filter(|page| *page > 0);
    let mut pages = Vec::new();

    for part in text.split(',') {
        let (first, last) = match part.split_once('-') {
            Some((first, last)) => (number(first), number(last)),
            None => (number(part), number(part)),
        };

        match (first, last) {
            (Some(first), Some(last)) if first <= last && last - first < 2_000 => {
                pages.extend(first..=last)
            }
            _ => return Err(refusal()),
        }
    }

    Ok(pages)
}

/// Writes the chosen pages of a document as PNG files named `<prefix>-<page>.png`.
fn write_page_images(
    body: &Value,
    prefix: &str,
    scale: f64,
    pages: Option<&[usize]>,
    limits: &Limits,
) -> Result<(), String> {
    let last = pages.and_then(|pages| pages.iter().max().copied());
    let mut options = serde_json::json!({ "scale": scale });

    if let Some(last) = last {
        options["maximumPages"] = serde_json::json!(last);
    }

    let request =
        serde_json::json!({ "version": 1, "layout": body.get("layout"), "options": options });
    let bytes =
        pressjet_engine::run(Operation::Preview, request.to_string().as_bytes(), limits, None)
            .map_err(|error| error.message)?;
    let preview: Value = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;

    for page in preview["pages"].as_array().into_iter().flatten() {
        let number = page["pageNumber"].as_u64().unwrap_or(0) as usize;

        if pages.is_some_and(|pages| !pages.contains(&number)) {
            continue;
        }

        let encoded =
            page["dataUrl"].as_str().and_then(|url| url.split_once(',')).map(|(_, data)| data);
        let png = encoded
            .and_then(|data| STANDARD.decode(data).ok())
            .ok_or("the page image could not be read")?;
        let path = format!("{prefix}-{number}.png");

        std::fs::write(&path, png).map_err(|error| format!("cannot write {path}: {error}"))?;
        eprintln!("{path}: {}x{} pixels", page["width"], page["height"]);
    }

    Ok(())
}

fn render(arguments: &[&str]) -> Result<(), String> {
    const WITH_VALUE: [&str; 7] =
        ["-o", "--output", "--operation", "--png", "--scale", "--pages", "--pagination"];

    known_flags(
        arguments,
        &WITH_VALUE,
        &["--quiet", "--text", "--embedded-images-only", "--dictionary-hyphens"],
    )?;

    let inputs = positional(arguments, &WITH_VALUE);
    let [input] = inputs.as_slice() else {
        return Err("render needs exactly one file; see pressjet --help".into());
    };
    let output = option(arguments, &["-o", "--output"])?;
    let name = option(arguments, &["--operation"])?.unwrap_or("generate");
    let operation = Operation::ALL
        .into_iter()
        .find(|operation| {
            keys::operation_name(*operation) == name
                && !matches!(
                    operation,
                    Operation::Sign
                        | Operation::Html
                        | Operation::TemplateRender
                        | Operation::Signing
                )
        })
        .ok_or_else(|| format!("unknown operation \"{name}\""))?;
    let image_prefix = option(arguments, &["--png"])?;
    let scale = match option(arguments, &["--scale"])? {
        None => 1.0,
        Some(text) => text
            .parse::<f64>()
            .ok()
            .filter(|scale| *scale > 0.0 && *scale <= 4.0)
            .ok_or("--scale takes a number above 0 and up to 4")?,
    };
    let pages = option(arguments, &["--pages"])?.map(page_list).transpose()?;
    let quiet = arguments.contains(&"--quiet");
    let full_text = arguments.contains(&"--text");

    if full_text && output.is_none() {
        return Err(
            "--text prints the pages' text on standard output; give the PDF a file with -o".into(),
        );
    }

    let limits = local_limits()?;
    let (mut body, _) = read_request_recording(
        input,
        arguments.contains(&"--embedded-images-only"),
        false,
        None,
        None,
        option(arguments, &["--pagination"])?,
    )?;
    if arguments.contains(&"--dictionary-hyphens") {
        let properties = body
            .pointer_mut("/layout/properties")
            .and_then(Value::as_object_mut)
            .ok_or("--dictionary-hyphens needs a document with properties")?;
        properties.entry("hyphenationExceptions").or_insert_with(|| serde_json::json!([]));
    }
    let subject = output.unwrap_or(input);
    let rendered = pressjet_engine::run(operation, body.to_string().as_bytes(), &limits, None);

    if operation != Operation::Generate
        || (quiet && !full_text && image_prefix.is_none() && rendered.is_ok())
    {
        let bytes = rendered.map_err(|error| error.message)?;

        return write_result(output, &bytes);
    }

    // A document that cannot be rendered is answered with everything wrong in it, not only the
    // first refusal.
    let report = layout_report(&body, &limits)?;
    let summary = report::text(&report, subject);
    let bytes = rendered.map_err(|error| {
        // A refusal the checker has no finding for, such as a form field outside the page, is said
        // first: the findings alone would not tell why there is no PDF.
        let listed = report["diagnostics"].as_array().into_iter().flatten().any(|finding| {
            finding["message"].as_str().is_some_and(|message| error.message.contains(message))
        });

        if report["ok"] == true {
            error.message
        } else if listed {
            format!("the document cannot be rendered\n{summary}")
        } else {
            format!("the document cannot be rendered: {}\n{summary}", error.message)
        }
    })?;

    write_result(output, &bytes)?;

    if let Some(prefix) = image_prefix {
        write_page_images(&body, prefix, scale, pages.as_deref(), &limits)?;
    }

    let lines = if quiet && !full_text {
        Vec::new()
    } else {
        pressjet_engine::page_lines(body.get("layout"), body.get("fonts"), &limits)
            .unwrap_or_default()
    };

    if !quiet {
        eprintln!("{summary}");

        if report["ok"] == true {
            eprintln!("{}", report::outline(&lines));
        }
    }

    if full_text {
        println!("{}", report::full_text(&lines));
    }

    Ok(())
}

fn write_result(output: Option<&str>, bytes: &[u8]) -> Result<(), String> {
    match output {
        Some(path) => {
            std::fs::write(path, bytes).map_err(|error| format!("cannot write {path}: {error}"))
        }
        None => std::io::stdout().write_all(bytes).map_err(|error| error.to_string()),
    }
}

/// Prints the layout report of a file and returns whether it is free of errors.
fn check(arguments: &[&str]) -> Result<bool, String> {
    known_flags(arguments, &["--pagination"], &["--json"])?;

    let inputs = positional(arguments, &["--pagination"]);
    let [input] = inputs.as_slice() else {
        return Err("check needs exactly one file; see pressjet --help".into());
    };
    let limits = local_limits()?;
    let (body, _) = read_request_recording(
        input,
        false,
        false,
        None,
        None,
        option(arguments, &["--pagination"])?,
    )?;
    let report = layout_report(&body, &limits)?;

    if arguments.contains(&"--json") {
        println!("{report}");
    } else {
        println!("{}", report::text(&report, input));
    }

    Ok(report["ok"] == true)
}

/// Makes a verification key: the seed for PRESSJET_VERIFICATION_KEY and its public half.
fn new_verification_key() -> Result<(), String> {
    let mut seed = [0u8; 32];

    getrandom::fill(&mut seed).map_err(|_| "The system random source failed".to_string())?;

    let encoded = STANDARD.encode(seed);
    let public = pressjet_engine::install_verification_key(&seed)?;

    println!(
        "Verification key (keep it secret; set it as PRESSJET_VERIFICATION_KEY):\n  {encoded}\n"
    );
    println!("Public key (publish it; verifiers check codes with it):\n  {public}");

    Ok(())
}

/// Reads a scanned verification code, with the source document to compare when given.
fn verify(arguments: &[&str]) -> Result<bool, String> {
    known_flags(arguments, &["--document", "--key", "--key-scope"], &[])?;

    let inputs = positional(arguments, &["--document", "--key", "--key-scope"]);
    let [code] = inputs.as_slice() else {
        return Err("verify needs the code's text; see pressjet --help".into());
    };
    let document = option(arguments, &["--document"])?
        .map(|path| read_request(path, false))
        .transpose()?
        .and_then(|body| body.get("layout").cloned());
    let scope = option(arguments, &["--key-scope"])?;

    if scope.is_some_and(|scope| scope.len() != 16 || !scope.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err("--key-scope is the 16 hexadecimal digits of a key scope".into());
    }

    let answer = pressjet_engine::verify_with_key_scope(
        code,
        option(arguments, &["--key"])?,
        document.as_ref(),
        scope,
    );

    println!("{answer}");

    Ok(answer["valid"] == true)
}

fn new_key(arguments: &[&str]) -> Result<(), String> {
    known_flags(arguments, &["--id"], &["--publishable"])?;

    if !positional(arguments, &["--id"]).is_empty() {
        return Err("keys new takes only options; see pressjet --help".into());
    }

    let id = option(arguments, &["--id"])?.unwrap_or("key");
    let kind = if arguments.contains(&"--publishable") { Kind::Publishable } else { Kind::Secret };
    let (secret, entry) = keys::generate(kind, id)?;

    // The entry is checked the way the server will read it before it is shown.
    KeyRing::parse(&format!("{{\"keys\":[{entry}]}}"))?;

    println!("API key (shown once; give it to the client):\n  {secret}\n");
    println!("Key file entry (add it to the \"keys\" list of PRESSJET_API_KEYS_FILE):\n  {entry}");

    if kind == Kind::Publishable {
        println!("\nReplace https://app.example.com with the origins that may use this key.");
    }

    Ok(())
}

/// Asks the server on this machine for its health over plain HTTP.
fn healthy() -> bool {
    use std::net::TcpStream;

    let port = config::port().unwrap_or(config::DEFAULT_PORT);
    // A server listening on every address answers on loopback; one bound to a single address
    // answers only there.
    let host = std::env::var("PRESSJET_HOST")
        .ok()
        .and_then(|host| host.parse::<std::net::IpAddr>().ok())
        .filter(|address| !address.is_unspecified())
        .unwrap_or(std::net::IpAddr::from([127, 0, 0, 1]));
    let timeout = Duration::from_secs(5);

    let Ok(mut stream) = TcpStream::connect_timeout(&(host, port).into(), timeout) else {
        return false;
    };

    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    if stream
        .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return false;
    }

    let mut status = [0u8; 12];

    stream.read_exact(&mut status).is_ok() && status.ends_with(b"200")
}

fn serve_from_environment() -> i32 {
    let config = match config::read() {
        Ok(config) => Arc::new(config),
        Err(reason) => {
            eprintln!("pressjet: {reason}");
            return 1;
        }
    };

    let keys = match &config.authentication {
        Authentication::Single { key, rate_limit } => KeyRing::single(key, *rate_limit),
        Authentication::File(path) => match KeyRing::read(path) {
            Ok(ring) => ring,
            Err(reason) => {
                eprintln!("pressjet: {reason}");
                return 1;
            }
        },
        Authentication::Disabled { .. } | Authentication::Tenancy { .. } => KeyRing::default(),
    };

    // With a single rendering worker, keeping a heap per HTTP thread costs
    // more than sharing one arena. Leave parallel servers unconstrained.
    #[cfg(all(target_os = "linux", target_env = "gnu", target_feature = "crt-static"))]
    if config.workers == 1 && REUSE_ENABLED.get() == Some(&true) {
        // SAFETY: glibc locks allocator configuration. Set it before Tokio starts.
        #[allow(unsafe_code)]
        unsafe {
            libc::mallopt(libc::M_ARENA_MAX, 1);
        }
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("the runtime starts");

    match runtime.block_on(serve(config, keys)) {
        Ok(()) => 0,
        Err(reason) => {
            eprintln!("pressjet stopped: {reason}");
            1
        }
    }
}

async fn stop_signal() {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("the terminate signal can be observed");

    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}

/// Re-reads the key file when it changes, so keys rotate without a restart. A file that no
/// longer parses leaves the previous keys in place.
async fn watch_keys(app: Arc<server::App>, path: std::path::PathBuf) {
    // Refresh on the first tick too: rotation can occur after startup reads the file.
    let mut last = None;
    let mut ticks = tokio::time::interval(Duration::from_secs(5));

    loop {
        ticks.tick().await;

        match KeyRing::changed(&path, &mut last) {
            Ok(None) => continue,
            Ok(Some(ring)) => {
                eprintln!("pressjet: reloaded {} key(s)", ring.len());
                app.keys.replace(ring);
            }
            Err(reason) => eprintln!("pressjet: kept the previous keys: {reason}"),
        }
    }
}

async fn serve(config: Arc<Config>, keys: KeyRing) -> std::io::Result<()> {
    let tenancy = matches!(config.authentication, Authentication::Tenancy { .. });
    let templates = match std::env::var_os("PRESSJET_TEMPLATE_DIR") {
        Some(_) if tenancy => {
            return Err(std::io::Error::other(
                "PRESSJET_TEMPLATE_DIR cannot be combined with PRESSJET_AUTH=postgres: \
                 templates are stored per project through the admin API",
            ));
        }
        Some(directory) => Some(template_registry::load(Path::new(&directory))?),
        None => None,
    };
    let pool = pool::Pool::new(config.clone())?;

    pool.warm().await;
    #[cfg(target_os = "linux")]
    pool.release_when_idle();

    let listener = tokio::net::TcpListener::bind((config.host.as_str(), config.port)).await?;
    let key_count = keys.len();
    let cuts = Arc::new(listener::Cuts::default());
    let tickets = tickets::TicketKeys::from_environment().map_err(std::io::Error::other)?;
    if tickets.is_some() && matches!(config.authentication, Authentication::Disabled { .. }) {
        return Err(std::io::Error::other(format!(
            "{} needs API keys: with PRESSJET_AUTH=disabled every caller may already render",
            tickets::VARIABLE
        )));
    }
    let memory_uses = match std::env::var(tickets::SINGLE_USE_VARIABLE).as_deref() {
        Ok("memory") => true,
        Ok("") | Err(_) => false,
        Ok(_) => {
            return Err(std::io::Error::other(format!(
                "{} is \"memory\" (one replica) or unset",
                tickets::SINGLE_USE_VARIABLE
            )));
        }
    };
    let mut app = server::App::new(config.clone(), pool.clone(), keys, templates, cuts.clone());
    app.set_tickets(tickets, memory_uses);
    let tenancy = if tenancy {
        let url = std::env::var("PRESSJET_TENANCY_DATABASE_URL").unwrap_or_default();
        let opened = tenancy::Tenancy::open(&url).await?;

        app.use_tenancy(opened.clone());
        Some(opened)
    } else {
        None
    };
    app.start_jobs().await?;
    let app = Arc::new(app);

    if let Authentication::File(path) = &config.authentication {
        tokio::spawn(watch_keys(app.clone(), path.clone()));
    }

    let unauthenticated = matches!(config.authentication, Authentication::Disabled { .. });

    if config.unauthenticated_signing() {
        eprintln!(
            "pressjet: authentication is disabled and PRESSJET_ALLOW_UNAUTHENTICATED_SIGNING lets \
             every caller sign with the configured certificate; keep this server off public networks"
        );
    } else if unauthenticated {
        eprintln!("pressjet: authentication is disabled; keep this server off public networks");
    }

    // The key ring alone does not refuse the start, but it opens /v1/signing/* to every caller.
    if unauthenticated && config.signing_keys.is_some() {
        eprintln!(
            "pressjet: authentication is disabled, so every caller may run the envelope signing \
             operations under /v1/signing/* with the configured key ring; keep this server off \
             public networks"
        );
    }

    listener::warn_about_broad_proxy_ranges(&config.proxy_addresses);

    // With port 0 the system picks a free port; this line is how a test harness learns it.
    let keys = if tenancy.is_some() {
        "keys from the tenancy database".to_owned()
    } else {
        format!("{key_count} key(s)")
    };

    eprintln!(
        "pressjet {VERSION} listening on {} with {} worker(s) and {keys}",
        listener.local_addr()?,
        config.workers
    );

    // Clients discover the bound address from the first line of stderr.
    if REUSE_ENABLED.get() == Some(&true) {
        eprintln!("pressjet: adaptive stream and font reuse enabled (64 KiB per worker)");
    } else {
        eprintln!("pressjet: legacy rendering (stream and font reuse disabled)");
    }

    let limits = listener::Limits {
        maximum_connections: config.maximum_connections,
        maximum_per_address: config.maximum_connections_per_address,
        exempt: config.proxy_addresses.clone(),
        first_byte_timeout: config.first_byte_timeout,
        header_timeout: config.header_timeout,
        write_timeout: config.write_timeout,
        response_deadline: config.response_write,
        minimum_write_rate: config.minimum_write_rate,
        cuts,
    };

    let router = server::router(app);
    listener::serve(listener, |_| router.clone(), limits, stop_signal()).await?;
    pool.close();

    // The usage counted in the last second is written before the process ends.
    if let Some(tenancy) = tenancy
        && let Err(error) = tenancy.flush().await
    {
        eprintln!("pressjet: usage not written at exit ({error})");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_option_values_are_refused_before_io() {
        assert!(
            render(&["missing.json", "-o", "--operation", "generate"])
                .unwrap_err()
                .contains("needs a value")
        );
        assert!(new_key(&["--id", "--publishable"]).unwrap_err().contains("needs a value"));
    }

    #[test]
    fn option_values_may_begin_with_a_dash() {
        // One base64url public key in 64 begins with "-".
        let arguments = ["PJV1:a:b:1/1", "--key", "-Ab_9", "--document", "lease.json"];

        assert!(known_flags(&arguments, &["--document", "--key"], &[]).is_ok());
        assert_eq!(option(&arguments, &["--key"]).unwrap(), Some("-Ab_9"));
        assert_eq!(positional(&arguments, &["--document", "--key"]), ["PJV1:a:b:1/1"]);
        assert!(known_flags(&["--key", "--document", "x"], &["--document", "--key"], &[]).is_err());
    }

    #[test]
    fn page_lists_read_single_pages_and_ranges() {
        assert_eq!(page_list("1,3-5").unwrap(), [1, 3, 4, 5]);
        assert!(page_list("0").is_err());
        assert!(page_list("5-3").is_err());
        assert!(page_list("two").is_err());
    }

    #[test]
    fn image_files_are_attached_and_other_sources_are_left_alone() {
        let folder = std::env::temp_dir().join(format!("pressjet-test-{}", std::process::id()));

        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("logo.png"), b"bytes").unwrap();

        let image = |source: &str| serde_json::json!({ "type": "image", "properties": { "src": source }, "children": [] });
        let mut layout = serde_json::json!({ "type": "view", "properties": {}, "children": [
            image("logo.png"), image("data:image/png;base64,AAAA"), image("AAAA")
        ] });

        attach_images(&mut layout, &folder).unwrap();

        let source = |index: usize| layout["children"][index]["properties"]["src"].clone();

        assert_eq!(source(0), "Ynl0ZXM=");
        assert_eq!(source(1), "data:image/png;base64,AAAA");
        assert_eq!(source(2), "AAAA");
        assert!(
            attach_images(&mut image("missing.png"), &folder)
                .unwrap_err()
                .contains("cannot read the image missing.png")
        );

        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// The Agent Skill carries the short guide word for word, after its front matter.
    #[test]
    fn the_agent_skill_carries_the_short_guide() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../skills/pressjet-pdf/SKILL.md");
        let skill = std::fs::read_to_string(path).expect("the skill file");
        let body = skill.splitn(3, "---\n").nth(2).expect("front matter");

        assert_eq!(body.trim_start(), SKILL, "run scripts/sync-skill.sh");

        let plugin_path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../plugins/claude-code/skills/pressjet-pdf/SKILL.md"
        );
        let plugin_skill = std::fs::read_to_string(plugin_path).expect("the plugin skill file");
        assert_eq!(plugin_skill, skill, "run scripts/sync-skill.sh");
    }

    /// Every `pressjet guide <topic>` the skill sends an agent to exists.
    #[test]
    fn the_topics_the_skill_names_exist() {
        let named: Vec<&str> = SKILL
            .split("`pressjet guide ")
            .skip(1)
            .filter_map(|rest| rest.split('`').next())
            .collect();

        assert!(named.len() >= 4, "{named:?}");

        for topic in named {
            assert!(super::guide_section(topic).is_some(), "no guide section {topic}");
        }

        assert!(super::guide_section("nothing-like-this").is_none());

        for topic in super::guide_topics() {
            assert!(super::guide_section(topic).is_some(), "the guide has no section for {topic}");
        }
        assert!(super::guide_section("styles").unwrap().starts_with("## Styles"));
    }
}
