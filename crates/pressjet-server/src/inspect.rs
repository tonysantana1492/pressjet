//! `pressjet inspect`: how a document was laid out, as text or as the engine's JSON report.
use std::path::Path;

use pressjet_engine::{HtmlSources, InspectOptions, Inspected, Limits};
use serde_json::Value;

/// Renders a request body into its PDF and inspection. For HTML, `html` carries the compiler's
/// diagnostics, which the engine lists before the checker's.
pub(crate) fn inspect_body(
    body: &Value,
    html: Option<HtmlSources>,
    pages: Option<(usize, usize)>,
    limits: &Limits,
) -> Result<Inspected, String> {
    let options = InspectOptions { pages, html };

    pressjet_engine::inspect(body, limits, &options).map_err(|error| error.message)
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
    const WITH_VALUE: [&str; 5] = ["-o", "--output", "--pages", "--data", "--css"];

    crate::known_flags(arguments, &WITH_VALUE, &["--html", "--json", "--json-report"])?;

    let inputs = crate::positional(arguments, &WITH_VALUE);
    let [input] = inputs.as_slice() else {
        return Err("inspect needs exactly one file; see pressjet --help".into());
    };
    let output = crate::option(arguments, &["-o", "--output"])?;
    let pages = crate::option(arguments, &["--pages"])?.map(page_range).transpose()?;
    let data = crate::option(arguments, &["--data"])?;
    let styles = crate::option(arguments, &["--css"])?;
    let format = match (arguments.contains(&"--html"), arguments.contains(&"--json")) {
        (true, true) => return Err("Select at most one of --html and --json".into()),
        (true, false) => Some(crate::Format::Html),
        (false, true) => Some(crate::Format::Json),
        (false, false) => None,
    };
    let limits = crate::local_limits()?;
    let (body, html) = match data {
        Some(data) => {
            if format.is_some() || styles.is_some() {
                return Err("--data reads a template; it takes no --html, --json or --css".into());
            }
            // As `pressjet template render` reads a template and its data.
            let mut layout = pressjet_engine::expand_template(
                &crate::template::read_json(input)?,
                &crate::template::read_json(data)?,
            )?;

            crate::date_archival_layout(Some(&mut layout));

            (serde_json::json!({ "version": 1, "layout": layout }), None)
        }
        // As `render` and `check` read a file, with its images and fonts.
        None => crate::read_request_recording(input, false, true, format, styles)?,
    };
    let inspected = inspect_body(&body, html, pages, &limits)?;
    let inspection: Value = serde_json::from_str(&inspected.inspection)
        .map_err(|error| format!("the inspection report is not JSON: {error}"))?;

    if let Some(path) = output {
        std::fs::write(Path::new(path), &inspected.pdf)
            .map_err(|error| format!("cannot write {path}: {error}"))?;
    }

    if arguments.contains(&"--json-report") {
        println!("{}", inspected.inspection);
    } else {
        println!("{}", text(&inspection));
    }

    Ok(!has_errors(&inspection))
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
        // The node table holds the pointer of each node, and for HTML the line of its element.
        let node = &inspection["nodes"][entry["id"].as_u64().unwrap_or(0).to_string()];
        let pointer = match node["pointer"].as_str().unwrap_or_default() {
            "" => "the document",
            pointer => pointer,
        };
        let line = node["line"].as_u64().map_or(String::new(), |line| format!(" (line {line})"));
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
