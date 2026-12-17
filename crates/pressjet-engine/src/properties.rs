//! Looks fields up in the small JSON objects a document is made of.

use serde_json::{Map, Value};

/// The most fields an object is searched through one by one. A node has three fields and few
/// properties, and comparing that many names costs less than hashing the one looked for.
const SCANNED: usize = 12;

/// The value of `name` in `object`.
pub(crate) fn field<'v>(object: &'v Map<String, Value>, name: &str) -> Option<&'v Value> {
    if object.len() > SCANNED {
        return object.get(name);
    }

    object.iter().find(|(key, _)| key.as_str() == name).map(|(_, value)| value)
}

/// The properties of a node. Building a node asks for dozens of them, most of them absent.
#[derive(Clone, Copy)]
pub(crate) struct Properties<'v>(pub(crate) &'v Map<String, Value>);

impl<'v> Properties<'v> {
    pub(crate) fn get(self, name: &str) -> Option<&'v Value> {
        field(self.0, name)
    }

    pub(crate) fn contains_key(self, name: &str) -> bool {
        self.get(name).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_is_found_in_small_and_large_objects() {
        for count in [0, 1, 3, SCANNED, SCANNED + 1, 60] {
            let object: Map<String, Value> =
                (0..count).map(|index| (format!("name{index}"), Value::from(index))).collect();
            let properties = Properties(&object);

            for index in 0..count {
                assert_eq!(properties.get(&format!("name{index}")), Some(&Value::from(index)));
            }
            assert_eq!(properties.get("name"), None);
            assert!(!properties.contains_key("absent"));
        }
    }
}
