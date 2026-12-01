//! Detect signature evidence before operations that rewrite PDF bytes.

use lopdf::{Dictionary, Document, Object};

/// Examines the parsed objects, including inline values and objects in compressed streams.
/// Empty signature widgets have no signature value and can still be edited.
pub(crate) fn has_signature(document: &Document) -> bool {
    let mut pending = Vec::new();
    for object in document.objects.values() {
        pending.push(object);
        while let Some(object) = pending.pop() {
            let dictionary = match object {
                Object::Dictionary(dictionary) => dictionary,
                Object::Stream(stream) => &stream.dict,
                Object::Array(items) => {
                    pending.extend(items);
                    continue;
                }
                _ => continue,
            };
            if signature_evidence(dictionary) {
                return true;
            }
            // Indirect objects are already visited by the outer loop.
            pending.extend(dictionary.iter().map(|(_, value)| value));
        }
    }
    false
}

fn signature_evidence(dictionary: &Dictionary) -> bool {
    dictionary.has(b"ByteRange")
        || dictionary
            .get(b"Type")
            .and_then(Object::as_name)
            .is_ok_and(|name| matches!(name, b"Sig" | b"DocTimeStamp"))
        || (dictionary.get(b"FT").and_then(Object::as_name).is_ok_and(|name| name == b"Sig")
            && dictionary.get(b"V").is_ok_and(|value| !matches!(value, Object::Null)))
}

pub(crate) fn protected_by_signature(document: &Document) -> bool {
    document.catalog().ok().is_some_and(|catalog| catalog.has(b"Perms")) || has_signature(document)
}

#[cfg(test)]
mod tests {
    use lopdf::{Document, Object, dictionary};

    use super::protected_by_signature;

    #[test]
    fn distinguishes_empty_widgets_from_inline_signatures_and_permissions() {
        let mut document = Document::new();
        let catalog = document.add_object(dictionary! {
            "Type" => "Catalog",
            "AcroForm" => dictionary! {
                "Fields" => vec![Object::Dictionary(dictionary! { "FT" => "Sig", "V" => Object::Null })]
            },
        });
        document.trailer.set("Root", catalog);
        assert!(!protected_by_signature(&document));

        let timestamp = document.add_object(dictionary! { "Type" => "DocTimeStamp" });
        assert!(protected_by_signature(&document));
        document.objects.remove(&timestamp);

        let entry = document.get_dictionary_mut(catalog).unwrap();
        entry.set("Perms", dictionary! {});
        assert!(protected_by_signature(&document));
        document.get_dictionary_mut(catalog).unwrap().remove(b"Perms");

        let field = dictionary! {
            "FT" => "Sig", "V" => dictionary! { "Contents" => Object::string_literal("CMS") }
        };
        document.add_object(vec![Object::Dictionary(field)]);
        assert!(protected_by_signature(&document));
    }
}
