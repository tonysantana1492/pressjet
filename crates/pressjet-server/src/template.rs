//! File interface for v1 templates. Both inputs are data, regardless of their extensions.
use std::fs::File;
use std::io::Read;

use serde_json::{Value, json};

use crate::{LOCAL_LIMITS, date_archival_layout, write_result};

pub const HELP: &str = "pressjet template check TEMPLATE.json DATA.json
pressjet template render TEMPLATE.json DATA.json OUTPUT.pdf

Use '-' for one JSON input or for PDF output on stdout.
Check prints JSON with pageCount and up to three diagnostics. Layout errors exit 1.";

const MAX_INPUT_BYTES: u64 = 32 * 1024 * 1024;

fn read_json(path: &str) -> Result<Value, String> {
    let reader: Box<dyn Read> = if path == "-" {
        Box::new(std::io::stdin().lock())
    } else {
        Box::new(File::open(path).map_err(|err| format!("cannot open {path}: {err}"))?)
    };
    let mut bytes = Vec::new();
    reader
        .take(MAX_INPUT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| format!("cannot read {path}: {err}"))?;
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err(format!("{path} exceeds the 32 MiB input limit"));
    }
    serde_json::from_slice(&bytes).map_err(|err| format!("invalid JSON in {path}: {err}"))
}

pub(crate) fn summary(report: &Value) -> Result<Value, String> {
    let diagnostics = report["diagnostics"].as_array().ok_or("invalid engine report")?;
    let first: Vec<_> = ["error", "warning"]
        .into_iter()
        .flat_map(|severity| diagnostics.iter().filter(move |entry| entry["severity"] == severity))
        .take(3)
        .collect();
    let omitted =
        diagnostics.len() - first.len() + report["dropped"].as_u64().unwrap_or(0) as usize;
    Ok(
        json!({"ok":report["ok"],"pageCount":report["pageCount"],"diagnostics":first,"omitted":omitted}),
    )
}

fn check(layout: &Value) -> Result<bool, String> {
    let report = pressjet_engine::check_layout(Some(layout), None, &LOCAL_LIMITS);
    println!("{}", summary(&report)?);
    Ok(report["ok"] == true)
}

fn execute(template: &str, data: &str, output: Option<&str>) -> Result<bool, String> {
    if template == "-" && data == "-" {
        return Err("only one template input can use standard input".into());
    }
    let mut layout = pressjet_engine::expand_template(&read_json(template)?, &read_json(data)?)?;
    date_archival_layout(Some(&mut layout));
    if let Some(output) = output {
        let pdf = pressjet_engine::generate(Some(&layout), None, &LOCAL_LIMITS)?;
        write_result((output != "-").then_some(output), &pdf)?;
        Ok(true)
    } else {
        check(&layout)
    }
}

pub fn command(args: &[&str]) -> i32 {
    let result = match args {
        ["check", template, data] => execute(template, data, None),
        ["render", template, data, output] => execute(template, data, Some(output)),
        ["--help" | "-h"] => {
            println!("{HELP}");
            return 0;
        }
        _ => {
            eprintln!("{HELP}");
            return 2;
        }
    };
    match result {
        Ok(valid) => i32::from(!valid),
        Err(reason) => {
            eprintln!("pressjet: {reason}");
            1
        }
    }
}
