//! The compiler's hash maps and sets. They look up style properties, selectors and element
//! indices many times per element, so they use foldhash: several times faster than the standard
//! library's SipHash on short keys, and still seeded per process, so a document cannot choose
//! keys that collide.

pub(crate) use foldhash::{HashMapExt, HashSetExt};

pub(crate) type HashMap<K, V> = std::collections::HashMap<K, V, foldhash::fast::RandomState>;
pub(crate) type HashSet<T> = std::collections::HashSet<T, foldhash::fast::RandomState>;
