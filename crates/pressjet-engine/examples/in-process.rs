//! Render HTML from a Rust application against the public engine API.
use pressjet_engine::{Limits, Operation};
use serde_json::json;

fn main() -> Result<(), String> {
    let request = json!({"version": 1, "html": "<h1>Invoice 42</h1><p>Total: $24</p>"});
    let request = request.as_object().expect("the request is an object");
    let limits = Limits::default();
    // Compile within the renderer's node limit, so oversized markup is refused while it is read.
    let compiled = pressjet_html::compile_with_node_limit(
        request,
        &pressjet_engine::font_families(),
        &Default::default(),
        limits.maximum_nodes,
    )
    .map_err(|diagnostics| serde_json::Value::Array(diagnostics.to_json()).to_string())?;
    let pdf = pressjet_engine::run(
        Operation::Generate,
        compiled.body.to_string().as_bytes(),
        &limits,
        None,
    )
    .map_err(|error| error.message)?;
    std::fs::write("invoice.pdf", pdf).map_err(|error| error.to_string())
}
