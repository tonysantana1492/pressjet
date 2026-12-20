//! Compare compact tables with the locked crates' Rust literals before linking.
mod glyphs {
    include!("hayro-font-0.6.0/src/generated/glyph_names.rs");
}
mod metrics {
    include!("hayro-font-0.6.0/src/generated/metrics.rs");
}
mod original {
    include!("web_atoms-0.3.0/entities.rs");
}
include!("web_atoms-0.3.0/compact.rs");

macro_rules! pairs {
    ($($k:literal => $v:literal,)+) => { &[$(($k,$v)),+] };
}

fn main() {
    include!("checks.rs");
    let mut entities = std::collections::BTreeMap::new();
    for (name, a, b) in original::NAMED_ENTITIES {
        let key = name.strip_prefix('&').unwrap();
        for n in 0..key.len() {
            entities.entry(&key[..n]).or_insert((0, 0));
        }
        entities.insert(key, (a, b));
    }
    for (key, value) in &entities {
        assert_eq!(NAMED_ENTITIES.get(key), Some(value));
    }
    assert_eq!(NAMED_ENTITIES.get("not-a-valid-name;"), None);
    assert_eq!(glyphs::get("no such glyph"), None);
    assert_eq!(glyphs::get_reverse(char::MAX), None);
    println!("Verified glyph names, reverse names, 14 metric tables and {} HTML entries", entities.len());
}
