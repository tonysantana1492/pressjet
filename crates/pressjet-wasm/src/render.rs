use std::collections::HashMap;
use std::io::{self, Read, Write};

use pressjet_engine::{Limits, generate_request};

pub fn render(html: bool) -> Result<(), Box<dyn std::error::Error>> {
    const MAX_REQUEST_BYTES: usize = 4 * 1024 * 1024;
    let mut request = Vec::new();
    io::stdin().take((MAX_REQUEST_BYTES + 1) as u64).read_to_end(&mut request)?;
    if request.len() > MAX_REQUEST_BYTES {
        return Err("Playground request exceeds 4 MiB".into());
    }
    // The 200-page batch renders an itemized invoice on every page.
    let limits = Limits { maximum_nodes: 25_000, ..Limits::default() };
    let value: serde_json::Value = serde_json::from_slice(&request).map_err(|error| {
        if html { error.to_string() } else { "The request body is not valid JSON".to_owned() }
    })?;
    let body = if html {
        let fields = value.as_object().ok_or("HTML request must be an object")?;
        // The parser and the style budget stop at what a document within the node limit holds.
        let compiled = pressjet_html::compile_with_node_limit(
            fields,
            &pressjet_engine::font_families(),
            &HashMap::new(),
            limits.maximum_nodes,
        )
        .map_err(|errors| serde_json::Value::Array(errors.to_json()).to_string())?;
        if !compiled.diagnostics.list.is_empty() {
            eprintln!("{}", serde_json::Value::Array(compiled.diagnostics.to_json()));
        }
        compiled.body
    } else {
        value
    };
    let pdf = generate_request(&body, &limits)?;
    let mut output = io::stdout().lock();
    output.write_all(&pdf)?;
    output.flush()?;
    Ok(())
}
