//! Render large paged-media fixtures in-process with explicit resource budgets.
use pressjet::{Html, Limits, Renderer};
use std::{env, fs};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let [input, output, pages, nodes] = env::args()
        .skip(1)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "Usage: paged_media_bench INPUT.html OUTPUT.pdf MAX_PAGES MAX_NODES")?;
    let limits = Limits {
        maximum_pages: pages.parse()?,
        maximum_nodes: nodes.parse()?,
        maximum_response_bytes: 128 * 1024 * 1024,
        ..Limits::default()
    };
    let renderer = Renderer::new(limits).with_maximum_input_bytes(128 * 1024 * 1024);
    let html = fs::read_to_string(input)?;
    let result = renderer.render_html(Html { html: &html, ..Html::default() })?;
    if !result.diagnostics.is_empty() {
        for finding in result.diagnostics {
            eprintln!("{finding:?}");
        }
        return Err("The stress fixture produced HTML diagnostics".into());
    }
    fs::write(output, result.pdf)?;
    Ok(())
}
