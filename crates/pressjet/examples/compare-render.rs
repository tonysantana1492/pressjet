//! Compare the native layout call with the in-process SDK using the same input.
use std::{env, error::Error, fs, time::Instant};

use pressjet::{Limits, Renderer};

fn main() -> Result<(), Box<dyn Error>> {
    let path = env::args_os().nth(1).ok_or("Pass a native layout request JSON file")?;
    let input: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
    let layout = input.get("layout").unwrap_or(&input);
    let limits = Limits { maximum_nodes: 25_000, ..Limits::default() };
    let renderer = Renderer::new(limits);
    let baseline = pressjet_engine::generate(Some(layout), None, &limits)?;
    let mut engine = Vec::new();
    let mut sdk = Vec::new();

    for index in 0..24 {
        // Alternate command order and keep 21 measured runs after warm-up.
        for use_sdk in [index % 2 == 0, index % 2 != 0] {
            let start = Instant::now();
            let pdf = if use_sdk {
                renderer.render_document(layout)?
            } else {
                pressjet_engine::generate(Some(layout), None, &limits)?
            };
            let elapsed = start.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(pdf, baseline, "the SDK and native entry point rendered different bytes");
            if index >= 3 {
                (if use_sdk { &mut sdk } else { &mut engine }).push(elapsed);
            }
        }
    }
    engine.sort_by(f64::total_cmp);
    sdk.sort_by(f64::total_cmp);
    println!(
        "21 warm runs: engine {:.2} ms, SDK {:.2} ms, identical {} bytes",
        engine[engine.len() / 2],
        sdk[sdk.len() / 2],
        baseline.len()
    );
    Ok(())
}
