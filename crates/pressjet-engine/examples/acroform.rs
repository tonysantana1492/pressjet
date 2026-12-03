//! Render, fill and flatten a form in memory.
use std::{env, error::Error, fs, path::PathBuf};

use pressjet_engine::{Limits, export_form_values, flatten_form, generate, import_form_values};
use serde_json::json;

fn main() -> Result<(), Box<dyn Error>> {
    let out = PathBuf::from(env::args_os().nth(1).ok_or("Pass an output directory")?);
    fs::create_dir_all(&out)?;
    let limits = Limits::default();
    let mut layout = json!({
        "type": "document", "properties": { "title": "Intake" }, "children": [{
            "type": "page", "properties": { "style": { "padding": 24, "gap": 10 } }, "children": [
                { "type": "text", "properties": { "role": "heading", "level": 1 }, "children": ["Intake"] },
                { "type": "field", "properties": {
                    "kind": "multiline", "name": "notes", "label": "Initial notes",
                    "defaultValue": "No notes", "style": {"width": 200, "height": 36},
                    "appearance": { "backgroundColor": [0.94, 0.97, 1.0] }
                }, "children": [] },
                { "type": "field", "properties": {
                    "kind": "checkbox", "name": "consent", "label": "Consent",
                    "style": {"width": 18, "height": 18}
                }, "children": [] }
            ]
        }]
    });
    if let Some(profile) = env::args().nth(2) {
        layout["properties"]["conformance"] = json!(profile);
        layout["properties"]["lang"] = json!("en");
    }
    let input = generate(Some(&layout), None, &limits)?;
    fs::write(out.join("intake.pdf"), &input)?;
    let edits =
        json!({ "version": 1, "values": { "notes": "José García\nCompleted", "consent": true } });
    let filled = import_form_values(&input, &edits, &limits)?;
    fs::write(
        out.join("values.json"),
        serde_json::to_vec_pretty(&export_form_values(&filled, &limits)?)?,
    )?;
    fs::write(out.join("filled.pdf"), &filled)?;
    fs::write(out.join("flattened.pdf"), flatten_form(&filled, &limits)?)?;
    Ok(())
}
