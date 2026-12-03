//! Links the WebAssembly reactor with a stack sized for the deepest HTML the compiler accepts.
fn main() {
    let family = std::env::var("CARGO_CFG_TARGET_FAMILY").unwrap_or_default();
    if family.split(',').any(|family| family == "wasm") {
        // The default 1 MiB is not enough for HTML nested to the 512 level limit, which needs
        // under 2 MiB in release builds. The stack is part of linear memory, so it stays small
        // enough for an instance to be reused; an overflow still traps rather than corrupting.
        println!("cargo:rustc-link-arg-cdylib=-zstack-size={}", 4 * 1024 * 1024);
    }
}
