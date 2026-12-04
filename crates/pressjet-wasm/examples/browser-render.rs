//! Standalone WASI command for a single render. It cannot inspect.
#[path = "../src/render.rs"]
mod browser;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    browser::render(std::env::args().nth(1).as_deref() == Some("html"), false)
}
