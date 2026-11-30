//! WASI reactor. The host installs fresh stdin, stdout and stderr for each call.
#[path = "browser/render.rs"]
mod browser;

// A stable symbol is required by the JavaScript SDK. The ABI takes no pointers.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_render(html: u32) -> u32 {
    match browser::render(html != 0) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}
