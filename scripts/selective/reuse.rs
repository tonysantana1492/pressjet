//! Private integration for sequential PressJet workers. Disabled unless a worker opts in.
use std::cell::RefCell;
use std::mem::size_of;
use subsetter::GlyphRemapper;

use crate::geom::Rect;
use crate::text::{Font, FontIdentity};

// Reserve the entire entry table even when only one slot is occupied.
const BUDGET: usize = 64 * 1024 - size_of::<Cache>() - MAX_ENTRIES * size_of::<Entry>();
const MAX_ENTRY: usize = 16 * 1024;
const MAX_ENTRIES: usize = 24;

enum Key {
    Stream(Box<[u8]>),
    Font(FontIdentity, Box<[u16]>, u32, Rect),
}

struct Entry {
    key: Key,
    encoded: Box<[u8]>,
    charge: usize,
}

#[derive(Default)]
struct Cache {
    scope: Option<[u8; 8]>,
    active: bool,
    bytes: usize,
    // Most recently used last. Capacity and payload are bounded separately.
    entries: Vec<Entry>,
}

impl Cache {
    fn insert(&mut self, key_bytes: usize, key: impl FnOnce() -> Key, encoded: &[u8]) {
        let charge = key_bytes + encoded.len();
        if charge > MAX_ENTRY {
            return;
        }
        while self.bytes + charge > BUDGET || self.entries.len() == MAX_ENTRIES {
            self.bytes -= self.entries.remove(0).charge;
        }
        if self.entries.capacity() == 0 {
            self.entries.reserve_exact(MAX_ENTRIES);
        }
        self.entries.push(Entry { key: key(), encoded: encoded.into(), charge });
        self.bytes += charge;
    }

    fn hit(&mut self, index: usize) -> &Entry {
        self.entries[index..].rotate_left(1);
        self.entries.last().unwrap()
    }
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// Called before reading the body. Ineligible requests also drop the previous working set.
pub fn prepare(scope: Option<[u8; 8]>) {
    CACHE.with_borrow_mut(|cache| {
        if cache.scope != scope {
            *cache = Cache { scope, ..Cache::default() };
        }
    });
}

/// Enable reuse only for the duration of this worker's render.
pub fn render<T>(render: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            CACHE.with_borrow_mut(|cache| cache.active = false);
        }
    }
    let _reset = Reset;
    CACHE.with_borrow_mut(|cache| cache.active = cache.scope.is_some());
    render()
}

pub(crate) fn compressed(input: &[u8], encode: impl FnOnce() -> Vec<u8>) -> Vec<u8> {
    if input.len() > MAX_ENTRY {
        return encode();
    }
    CACHE.with_borrow_mut(|cache| {
        if !cache.active {
            return encode();
        }
        let index = cache
            .entries
            .iter()
            .rposition(|entry| matches!(&entry.key, Key::Stream(data) if data.as_ref() == input));
        if let Some(index) = index {
            return cache.hit(index).encoded.to_vec();
        }
        let output = encode();
        cache.insert(input.len(), || Key::Stream(input.into()), &output);
        output
    })
}

pub(crate) fn font(font: &Font, map: &GlyphRemapper) -> Option<(u32, Rect, Vec<u8>)> {
    CACHE.with_borrow_mut(|cache| {
        if !cache.active {
            return None;
        }
        let index = cache.entries.iter().rposition(|entry| {
            matches!(&entry.key, Key::Font(id, glyphs, _, _) if id.matches(font)
                && glyphs.len() == map.num_gids() as usize
                && glyphs.iter().copied().eq(map.remapped_gids()))
        })?;
        let entry = cache.hit(index);
        let Key::Font(_, _, count, bbox) = entry.key else { unreachable!() };
        Some((count, bbox, entry.encoded.to_vec()))
    })
}

pub(crate) fn remember(font: &Font, map: &GlyphRemapper, count: u32, bbox: Rect, data: &[u8]) {
    CACHE.with_borrow_mut(|cache| {
        if cache.active {
            let bytes = FontIdentity::CHARGE + map.num_gids() as usize * size_of::<u16>();
            cache.insert(
                bytes,
                || Key::Font(FontIdentity::new(font), map.remapped_gids().collect(), count, bbox),
                data,
            );
        }
    });
}
