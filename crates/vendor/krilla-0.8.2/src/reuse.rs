//! Private integration for sequential PressJet workers. Active only for eligible worker renders.
use rustc_hash::FxHasher;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::mem::size_of;
use subsetter::GlyphRemapper;

use crate::geom::Rect;
use crate::text::{Font, FontIdentity};

// Reserve the entire entry table even when only one slot is occupied.
const BUDGET: usize = 64 * 1024 - size_of::<Cache>() - MAX_ENTRIES * size_of::<Entry>();
const MAX_ENTRY: usize = 16 * 1024;
const MAX_ENTRIES: usize = 24;

// A first miss records only a fingerprint. Keep independent histories so a
// stream of unique content cannot displace all the font observations.
const HISTORY: usize = 32;
const MAX_AGE: u64 = 32;

#[derive(Default)]
struct History {
    recent: [(u64, u64); HISTORY],
    next: usize,
}

impl History {
    // Fingerprints guide admission only. A collision can cause an extra
    // insertion, but returning bytes always requires the complete key.
    fn repeated(&mut self, fingerprint: u64, now: u64) -> bool {
        let repeated = self.recent.iter().any(|&(key, seen)| {
            key == fingerprint && seen != 0 && seen != now && now - seen <= MAX_AGE
        });
        self.recent[self.next] = (fingerprint, now);
        self.next = (self.next + 1) % HISTORY;
        repeated
    }
}

enum Key {
    Stream(Box<[u8]>),
    Font(FontIdentity, Box<[u16]>, u32, Rect),
}

struct Entry {
    key: Key,
    encoded: Box<[u8]>,
    charge: usize,
    last_used: u64,
}

#[derive(Default)]
struct Cache {
    scope: Option<[u8; 8]>,
    active: bool,
    generation: u64,
    streams: History,
    fonts: History,
    bytes: usize,
    // Most recently used last. Capacity and payload are bounded separately.
    entries: Vec<Entry>,
}

impl Cache {
    fn begin(&mut self) {
        self.active = self.scope.is_some();
        if !self.active {
            return;
        }
        self.generation += 1;
        // Hits and admissions move entries to the end in generation order.
        while self.entries.first().is_some_and(|e| self.generation - e.last_used > MAX_AGE) {
            self.bytes -= self.entries.remove(0).charge;
        }
    }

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
        self.entries.push(Entry {
            key: key(),
            encoded: encoded.into(),
            charge,
            last_used: self.generation,
        });
        self.bytes += charge;
    }

    fn hit(&mut self, index: usize) -> &Entry {
        self.entries[index].last_used = self.generation;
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
    CACHE.with_borrow_mut(Cache::begin);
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
        if input.len() + output.len() <= MAX_ENTRY {
            let mut hash = FxHasher::default();
            input.hash(&mut hash);
            let now = cache.generation;
            if cache.streams.repeated(hash.finish(), now) {
                cache.insert(input.len(), || Key::Stream(input.into()), &output);
            }
        }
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
            if bytes + data.len() > MAX_ENTRY {
                return;
            }
            let mut hash = FxHasher::default();
            font.hash(&mut hash);
            for glyph in map.remapped_gids() {
                glyph.hash(&mut hash);
            }
            let now = cache.generation;
            if !cache.fonts.repeated(hash.finish(), now) {
                return;
            }
            cache.insert(
                bytes,
                || Key::Font(FontIdentity::new(font), map.remapped_gids().collect(), count, bbox),
                data,
            );
        }
    });
}

#[cfg(test)]
mod tests;
