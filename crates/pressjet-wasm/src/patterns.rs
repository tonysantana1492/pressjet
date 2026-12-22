//! Optional dictionary reactor. One private scratch buffer per WASM instance.
//! Both exports are synchronous. The host writes UTF-8 at the returned offset
//! and reads the same number of break flags after calling `pressjet_breaks`.
use std::cell::RefCell;

thread_local! {
    static WORD: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_word(size: usize) -> *mut u8 {
    WORD.with_borrow_mut(|bytes| {
        bytes.resize(size, 0);
        bytes.as_mut_ptr()
    })
}

#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_breaks(iso: u16, before: usize, after: usize) {
    WORD.with_borrow_mut(|bytes| {
        let mut offsets = Vec::new();
        if let Some(language) = hypher::Lang::from_iso(iso.to_le_bytes())
            && let Ok(word) = std::str::from_utf8(bytes)
        {
            let mut offset = 0;
            for syllable in hypher::hyphenate_bounded(word, language, before, after) {
                if offset > 0 {
                    offsets.push(offset);
                }
                offset += syllable.len();
            }
        }
        bytes.fill(0);
        for i in offsets {
            bytes[i] = 1;
        }
    });
}

/// Used at packaging time to derive the routing table, including ISO aliases.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn pressjet_supports(iso: u16) -> bool {
    hypher::Lang::from_iso(iso.to_le_bytes()).is_some()
}
