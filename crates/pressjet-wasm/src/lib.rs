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
//! diagnostics being the HTML compiler's; `inspection.diagnostics` combines them with
//! layout findings, errors first. On failure the call returns 1 and stderr carries the error. Earlier
//! hosts pass 0 or 1, which keep their meaning.
//!
//! `pressjet_abi_version()` returns 4 for the renderer and 5 for the visual redaction reactor. Modules built before the inspect flag lack the
//! export and read any non-zero flags as HTML, so a host asks for an inspection only when it is
//! there.
#[cfg(any(
    all(feature = "document-rendering", not(feature = "compact")),
    feature = "visual-redaction",
    feature = "editor"
))]
mod packet;
#[cfg(any(feature = "patterns", feature = "patterns-common", feature = "patterns-other"))]
mod patterns;
#[cfg(feature = "document-rendering")]
mod render;

/// The request is an HTML request.
#[cfg(feature = "document-rendering")]
const HTML: u32 = 1;
/// Inspect the render and report it on stderr.
#[cfg(feature = "document-rendering")]
const INSPECT: u32 = 2;

// A stable symbol is required by the JavaScript SDK. The ABI takes no pointers.
#[cfg(feature = "document-rendering")]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_render(flags: u32) -> u32 {
    let result = if cfg!(feature = "compact") && flags & INSPECT != 0 {
        Err("Inspection requires the full engine".into())
    } else if flags & !(HTML | INSPECT) == 0 {
        render::render(flags & HTML != 0, !cfg!(feature = "compact") && flags & INSPECT != 0)
    } else {
        Err(format!("Unknown render flags {flags:#x}").into())
    };

    response_status(result)
}

#[cfg(any(feature = "document-rendering", feature = "visual-redaction", feature = "editor"))]
fn response_status(result: Result<(), Box<dyn std::error::Error>>) -> u32 {
    match result {
        Ok(()) => 0,
        Err(error) => {
            use std::io::Write;
            let _ = writeln!(std::io::stderr().lock(), "{error}");
            1
        }
    }
}

/// Preflight the PDF from stdin. Writes page count and form presence as JSON.
#[cfg(all(feature = "document-rendering", not(feature = "compact")))]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_merge_preflight() -> u32 {
    response_status(packet::preflight())
}

/// Merge length-prefixed PDFs from stdin and write the merged PDF to stdout.
#[cfg(all(feature = "document-rendering", not(feature = "compact")))]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_merge() -> u32 {
    response_status(packet::merge())
}

/// Assemble individual page occurrences from a length-prefixed packet.
#[cfg(all(feature = "document-rendering", not(feature = "compact")))]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_assemble_pages() -> u32 {
    response_status(packet::assemble())
}

/// Render a bounded visual redaction reference or masked copy.
#[cfg(feature = "visual-redaction")]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_visual_redaction() -> u32 {
    response_status(packet::visual_redaction())
}

/// ABI 4 exposes render and packet functions. ABI 5 also identifies a redaction reactor.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_abi_version() -> u32 {
    if cfg!(feature = "visual-redaction") { 5 } else { 4 }
}

/// Return the transferable fields of an existing AcroForm as a JSON object.
#[cfg(any(feature = "editor", all(feature = "document-rendering", not(feature = "compact"))))]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_read_form() -> u32 {
    response_status(packet::read_form())
}

/// Apply a batch of edits to an existing PDF.
#[cfg(any(feature = "editor", all(feature = "document-rendering", not(feature = "compact"))))]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_edit_pdf(stamp_len: u32) -> u32 {
    response_status(packet::edit(stamp_len as usize))
}

/// Read page resources, fetch an attachment or prepare a mark layout.
#[cfg(any(feature = "editor", all(feature = "document-rendering", not(feature = "compact"))))]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_pdf_query(kind: u32) -> u32 {
    response_status(packet::query(kind))
}
