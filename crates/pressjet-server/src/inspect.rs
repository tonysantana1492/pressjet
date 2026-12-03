//! `pressjet inspect`: how a document was laid out, as text or as the engine's JSON report.
use std::path::{Path, PathBuf};

use pressjet_engine::{HtmlSources, InspectOptions, Inspected, Limits};
use serde_json::Value;

use crate::dev::Input;

/// Renders a request body into its PDF and inspection. The diagnostics the HTML compiler
/// reported join the checker's, as they do in the layout report.
pub(crate) fn inspect_body(
    body: &Value,
    html: Option<HtmlSources>,
    pages: Option<(usize, usize)>,
    limits: &Limits,
) -> Result<Inspected, String> {
    let options = InspectOptions { pages, html };
    let mut inspected =
        pressjet_engine::inspect(body, limits, &options).map_err(|error| error.message)?;
    let compiled = crate::COMPILED.with(|found| found.borrow().clone());

    if let Some(diagnostics) = inspected.inspection["diagnostics"].as_array_mut() {
        diagnostics.splice(0..0, compiled);
    }

    Ok(inspected)
}

/// Reads `3` or `2-4` into the first and last page to list.
fn page_range(text: &str) -> Result<(usize, usize), String> {
    let refusal = || format!("--pages takes a range such as 2-4 or one page, not \"{text}\"");
    let number = |part: &str| part.trim().parse::<usize>().ok().filter(|page| *page > 0);
    let (first, last) = match text.split_once('-') {
        Some((first, last)) => (number(first), number(last)),
        None => (number(text), number(text)),
    };

    match (first, last) {
        (Some(first), Some(last)) if first <= last => Ok((first, last)),
        _ => Err(refusal()),
    }
}

/// Prints the inspection of a file and returns whether it is free of errors.
pub(crate) fn command(arguments: &[&str]) -> Result<bool, String> {
    const WITH_VALUE: [&str; 6] = ["-o", "--output", "--pages", "--data", "--css", "--root"];

    crate::known_flags(arguments, &WITH_VALUE, &["--html", "--json", "--json-report"])?;

    let inputs = crate::positional(arguments, &WITH_VALUE);
    let [input] = inputs.as_slice() else {
        return Err("inspect needs exactly one file; see pressjet --help".into());
    };
    let output = crate::option(arguments, &["-o", "--output"])?;
    let pages = crate::option(arguments, &["--pages"])?.map(page_range).transpose()?;
    let limits = crate::local_limits()?;
    let explicit =
        ["--data", "--css", "--html", "--json"].iter().any(|flag| arguments.contains(flag));
    let (body, html) = if explicit {
        let source = Input::from_arguments(arguments, PathBuf::from(input))?;
        let files = source.files()?;

        source.body(&files, true).map(|(body, html, _)| (body, html))?
    } else {
        if crate::option(arguments, &["--root"])?.is_some() {
            return Err("--root needs --html, --json or --data".into());
        }
        crate::read_request_recording(input, false, true)?
    };
    let inspected = inspect_body(&body, html, pages, &limits)?;
    let inspection = &inspected.inspection;

    if let Some(path) = output {
        std::fs::write(Path::new(path), &inspected.pdf)
            .map_err(|error| format!("cannot write {path}: {error}"))?;
    }

    if arguments.contains(&"--json-report") {
        println!("{inspection}");
    } else {
        println!("{}", text(inspection));
    }

    Ok(!has_errors(inspection))
}

/// Whether the checker found an error, the findings that stop a layout from being sound.
pub(crate) fn has_errors(inspection: &Value) -> bool {
    inspection["diagnostics"]
        .as_array()
        .is_some_and(|found| found.iter().any(|entry| entry["severity"] == "error"))
}

/// A number of points or milliseconds, without a fraction when it has none.
fn number(value: &Value) -> String {
    match value.as_f64() {
        Some(number) if number.fract() == 0.0 => format!("{number:.0}"),
        Some(number) => format!("{number:.1}"),
        None => "?".into(),
    }
}

fn section(lines: &mut Vec<String>, title: &str, entries: Vec<String>) {
    lines.push(title.to_owned());

    if entries.is_empty() {
        lines.push("  none".into());
    }

    lines.extend(entries.into_iter().map(|entry| format!("  {entry}")));
}

/// The inspection as sections of short lines: Pages, Breaks, Timings, Fonts and Diagnostics.
pub(crate) fn text(inspection: &Value) -> String {
    let list = |key: &str| inspection[key].as_array().map_or(&[][..], Vec::as_slice);
    let mut lines = Vec::new();
    let pages = list("pages").iter().map(|page| {
        let repeated = page["repeated"].as_array().map_or(0, Vec::len);

        format!(
            "{}: {} x {} pt, {} pt left, {repeated} repeated",
            page["number"],
            number(&page["width"]),
            number(&page["height"]),
            number(&page["remaining"]),
        )
    });

    section(&mut lines, "Pages", pages.collect());

    let breaks = list("breaks").iter().map(|entry| {
        let text = |key: &str| entry[key].as_str().unwrap_or_default();
        let pointer = match text("pointer") {
            "" => "the document",
            pointer => pointer,
        };
        let line = inspection["sources"][text("pointer")]["line"]
            .as_u64()
            .map_or(String::new(), |line| format!(" (line {line})"));
        let lines = match (entry["keptLines"].as_u64(), entry["movedLines"].as_u64()) {
            (Some(kept), Some(moved)) => format!(", kept {kept} and moved {moved} lines"),
            _ => String::new(),
        };

        format!(
            "page {}: {} ({}) at {pointer}{line}: needed {} pt, {} pt left{lines}",
            entry["page"],
            text("decision"),
            text("reason"),
            number(&entry["needed"]),
            number(&entry["remaining"]),
        )
    });
    let mut breaks: Vec<String> = breaks.collect();

    if let Some(omitted) = inspection["omittedBreaks"].as_u64().filter(|count| *count > 0) {
        breaks.push(format!("{omitted} more breaks are not listed"));
    }

    section(&mut lines, "Breaks", breaks);

    let timings = &inspection["timings"];
    let mut phases: Vec<String> = timings["phases"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|phase| {
            format!("{}: {} ms", phase["name"].as_str().unwrap_or_default(), number(&phase["ms"]))
        })
        .collect();

    phases.push(format!("total: {} ms", number(&timings["totalMs"])));
    section(&mut lines, "Timings", phases);

    let fonts = list("fonts").iter().map(|font| {
        format!(
            "{} {} {}, {}",
            font["family"].as_str().unwrap_or_default(),
            number(&font["weight"]),
            font["style"].as_str().unwrap_or_default(),
            font["source"].as_str().unwrap_or_default(),
        )
    });

    section(&mut lines, "Fonts", fonts.collect());

    let diagnostics = list("diagnostics").iter().map(|entry| {
        let text = |key: &str| entry[key].as_str().unwrap_or_default();
        let pointer = match text("pointer") {
            "" => "the document",
            pointer => pointer,
        };

        format!("{} {} at {pointer}: {}", text("severity"), text("code"), text("message"))
    });

    section(&mut lines, "Diagnostics", diagnostics.collect());

    lines.join("\n")
}
