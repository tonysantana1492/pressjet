use std::collections::HashMap;
use std::io::{self, Read, Write};

use pressjet_engine::{
    HtmlSources, ImageAssets, InspectOptions, Limits, Output, generate_value_output,
};
use serde_json::Value;

/// The request field naming the pages to inspect; removed before the render.
const INSPECT_PAGES: &str = "inspectPages";

pub fn render(html: bool, inspect: bool) -> Result<(), Box<dyn std::error::Error>> {
    const MAX_REQUEST_BYTES: usize = 4 * 1024 * 1024;
    let mut request = Vec::new();
    io::stdin().take((MAX_REQUEST_BYTES + 1) as u64).read_to_end(&mut request)?;
    if request.len() > MAX_REQUEST_BYTES {
        return Err("Playground request exceeds 4 MiB".into());
    }
    // The 200-page batch renders an itemized invoice on every page.
    let limits = Limits { maximum_nodes: 25_000, ..Limits::default() };
    let mut value: Value = serde_json::from_slice(&request).map_err(|error| {
        if html { error.to_string() } else { "The request body is not valid JSON".to_owned() }
    })?;
    // The parsed values own their strings. Reuse the input allocation during compilation.
    drop(request);
    let pages = if inspect { inspect_pages(&mut value)? } else { None };
    let (body, diagnostics, sources) = if html {
        let fields = value.as_object().ok_or("HTML request must be an object")?;
        let families = pressjet_engine::font_families();
        let refused =
            |errors: pressjet_html::Diagnostics| Value::Array(errors.to_json()).to_string();
        // The parser and the style budget stop at what a document within the node limit holds.
        let (compiled, sources) = if inspect {
            let (compiled, map) = pressjet_html::compile_with_sources(
                fields,
                &families,
                &HashMap::new(),
                Some(limits.maximum_nodes),
            )
            .map_err(refused)?;
            let sources =
                HtmlSources::from_compiler(map.nodes, map.phases, compiled.diagnostics.to_json());
            (compiled, Some(sources))
        } else {
            let compiled = pressjet_html::compile_with_node_limit(
                fields,
                &families,
                &HashMap::new(),
                limits.maximum_nodes,
            )
            .map_err(refused)?;
            (compiled, None)
        };
        drop(value);
        (compiled.body, compiled.diagnostics.to_json(), sources)
    } else {
        (value, Vec::new(), None)
    };
    let pdf = if inspect {
        let options = InspectOptions { pages, html: sources };
        let inspected = pressjet_engine::inspect(&body, &limits, &options)?;
        write_error(&inspection_report(&diagnostics, &inspected.inspection)?)?;
        Output::Bytes(inspected.pdf)
    } else {
        if !diagnostics.is_empty() {
            report(&Value::Array(diagnostics))?;
        }
        // Consume the layout so tables can be rewritten in place and the
        // JSON tree can be freed before pagination. Keep JPEGs segmented.
        generate_value_output(Some(body), ImageAssets::new(), &limits)?
    };
    let mut output = io::stdout().lock();
    pdf.write_to(&mut output)?;
    output.flush()?;
    Ok(())
}

/// `{"diagnostics": [...], "inspection": {...}}` and a newline, the inspection's JSON text spliced
/// in as the engine wrote it.
fn inspection_report(diagnostics: &[Value], inspection: &str) -> serde_json::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(inspection.len() + 64);

    bytes.extend_from_slice(b"{\"diagnostics\":");
    serde_json::to_writer(&mut bytes, diagnostics)?;
    bytes.extend_from_slice(b",\"inspection\":");
    bytes.extend_from_slice(inspection.as_bytes());
    bytes.extend_from_slice(b"}\n");

    Ok(bytes)
}

/// Writes `value` and a newline to stderr in one write. `eprintln!` would write each token on its
/// own, and the browser's WASI shim copies the whole file on every write, which makes a large
/// report quadratic.
fn report(value: &Value) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(value)?;

    bytes.push(b'\n');
    write_error(&bytes)
}

/// Writes `bytes` to stderr in one write.
pub fn write_error(bytes: &[u8]) -> io::Result<()> {
    let mut stderr = io::stderr().lock();

    stderr.write_all(bytes)?;
    stderr.flush()
}

/// Removes `inspectPages` from the request and reads it as the first and last page to inspect.
fn inspect_pages(request: &mut Value) -> Result<Option<(usize, usize)>, String> {
    let Some(pages) = request.as_object_mut().and_then(|fields| fields.remove(INSPECT_PAGES))
    else {
        return Ok(None);
    };
    let page = |key: &str| pages.get(key).and_then(Value::as_u64).filter(|page| *page > 0);
    let known = pages.as_object().is_some_and(|fields| fields.len() == 2);

    match (page("from"), page("to")) {
        (Some(from), Some(to)) if known && from <= to => Ok(Some((from as usize, to as usize))),
        _ => {
            Err(format!("{INSPECT_PAGES} must be {{\"from\": n, \"to\": n}} with 1 <= from <= to"))
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{inspect_pages, inspection_report};

    #[test]
    fn inspect_pages_is_removed_and_read() {
        let mut request = json!({ "version": 1, "inspectPages": { "from": 2, "to": 3 } });

        assert_eq!(inspect_pages(&mut request), Ok(Some((2, 3))));
        assert_eq!(request, json!({ "version": 1 }));
        assert_eq!(inspect_pages(&mut request), Ok(None));
    }

    #[test]
    fn one_write_holds_the_bytes_eprintln_wrote() {
        let value = json!([{ "code": "ignored_css", "message": "a \"quoted\" é", "n": 1.5 }]);
        let mut bytes = serde_json::to_vec(&value).unwrap();

        bytes.push(b'\n');
        assert_eq!(bytes, format!("{value}\n").into_bytes());
    }

    #[test]
    fn the_inspection_is_spliced_whole() {
        let diagnostics = [json!({ "code": "ignored_css", "message": "a \"quoted\" é" })];
        let inspection = r#"{"version":1,"pages":[],"styles":[{"width":40}]}"#;
        let bytes = inspection_report(&diagnostics, inspection).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();

        assert!(text.ends_with("}\n"));
        assert!(text.contains(inspection));
        assert_eq!(parsed["diagnostics"], json!(diagnostics));
        assert_eq!(parsed["inspection"]["styles"][0]["width"], 40);
    }

    #[test]
    fn inspect_pages_refuses_a_bad_range() {
        for pages in [
            json!({ "from": 2, "to": 1 }),
            json!({ "from": 0, "to": 1 }),
            json!({ "from": 1 }),
            json!({ "from": 1, "to": 2, "step": 1 }),
            json!([1, 2]),
        ] {
            let mut request = json!({ "version": 1, "inspectPages": pages });

            assert!(inspect_pages(&mut request).is_err(), "{pages}");
        }
    }
}
