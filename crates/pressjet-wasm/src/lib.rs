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
//! diagnostics being the HTML compiler's; `inspection.diagnostics` lists them too, before the
//! layout checker's findings. On failure the call returns 1 and stderr carries the error. Earlier
//! hosts pass 0 or 1, which keep their meaning.
//!
//! `pressjet_abi_version()` returns 4 for this ABI. Modules built before the inspect flag lack the
//! export and read any non-zero flags as HTML, so a host asks for an inspection only when it is
//! there.
mod packet;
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

    response_status(result)
}

fn response_status(result: Result<(), Box<dyn std::error::Error>>) -> u32 {
    match result {
        Ok(()) => 0,
        Err(error) => {
            let _ = render::write_error(format!("{error}\n").as_bytes());
            1
        }
    }
}

/// Preflight the PDF from stdin. Writes page count and form presence as JSON.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_merge_preflight() -> u32 {
    response_status(packet::preflight())
}

/// Merge length-prefixed PDFs from stdin and write the merged PDF to stdout.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_merge() -> u32 {
    response_status(packet::merge())
}

/// Assemble individual page occurrences from a length-prefixed packet.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_assemble_pages() -> u32 {
    response_status(packet::assemble())
}

/// ABI 4 adds page assembly, retaining earlier render and merge exports.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_abi_version() -> u32 {
    4
}
