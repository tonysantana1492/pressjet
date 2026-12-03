//! WASI reactor. The host installs fresh stdin, stdout and stderr for each call.
//!
//! `pressjet_render(flags)` reads one JSON request from stdin and writes the PDF to stdout. The
//! flags are bits:
//!
//! - bit 0 (`1`): the request is an HTML request (`{"version": 1, "html": ...}`), not a native
//!   one (`{"version": 1, "layout": ...}`).
//! - bit 1 (`2`): inspect the render. The request may then carry
//!   `"inspectPages": {"from": n, "to": n}`, which the guest removes before it compiles or renders
//!   the request, to list the boxes and breaks of those pages only.
//!
//! Without bit 1, stderr carries the HTML compiler's diagnostics as a JSON array, or nothing.
//! With it, stderr carries one JSON object, `{"diagnostics": [...], "inspection": {...}}`, the
//! diagnostics being the HTML compiler's. On failure the call returns 1 and stderr carries the
//! error. Earlier hosts pass 0 or 1, which keep their meaning.
mod render;

/// The request is an HTML request.
const HTML: u32 = 1;
/// Inspect the render and report it on stderr.
const INSPECT: u32 = 2;

// A stable symbol is required by the JavaScript SDK. The ABI takes no pointers.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_render(flags: u32) -> u32 {
    let result = if flags & !(HTML | INSPECT) == 0 {
        render::render(flags & HTML != 0, flags & INSPECT != 0)
    } else {
        Err(format!("Unknown render flags {flags:#x}").into())
    };

    match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}
