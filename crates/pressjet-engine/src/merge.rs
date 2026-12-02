//! Merging PDFs by copying pages: every object a page reaches is carried over as it is, so the
//! content streams of the result are byte for byte those of the sources.

use std::collections::{BTreeMap, HashSet};

use lopdf::{Dictionary, Document, Object, ObjectId};
use serde_json::Value;

use crate::images::decode_base64;
use crate::limits::Limits;

const PDF_MAGIC: &[u8] = b"%PDF-";
/// The attributes a page may inherit from its ancestors in the page tree.
const INHERITED: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

pub fn read_pdf_list(value: Option<&Value>, limits: &Limits) -> Result<Vec<Vec<u8>>, String> {
    let list = value
        .and_then(Value::as_array)
        .filter(|list| list.len() <= limits.maximum_pages)
        .ok_or("Invalid appended documents")?;

    list.iter().map(|item| decode_base64(Some(item))).collect()
}

pub fn load(bytes: &[u8]) -> Result<Document, String> {
    if !bytes.starts_with(PDF_MAGIC) {
        return Err("Invalid PDF".into());
    }

    let document = Document::load_mem(bytes).map_err(|_| "Invalid PDF")?;

    if document.is_encrypted() {
        return Err("Invalid PDF".into());
    }

    Ok(document)
}

/// The value of an inheritable attribute, looked up through the page's ancestors.
fn inherited(document: &Document, page: ObjectId, key: &[u8]) -> Option<Object> {
    let mut current = page;
    let mut visited = HashSet::new();

    while visited.insert(current) {
        let node = document.get_dictionary(current).ok()?;

        if let Ok(value) = node.get(key) {
            return Some(value.clone());
        }

        current = node.get(b"Parent").ok()?.as_reference().ok()?;
    }

    None
}

fn references(object: &Object, found: &mut Vec<ObjectId>) {
    match object {
        Object::Reference(id) => found.push(*id),
        Object::Array(items) => items.iter().for_each(|item| references(item, found)),
        Object::Dictionary(dictionary) => {
            dictionary.iter().for_each(|(_, value)| references(value, found))
        }
        Object::Stream(stream) => {
            stream.dict.iter().for_each(|(_, value)| references(value, found))
        }
        _ => {}
    }
}

/// Moves the pages of `source` into `target` and returns their new ids, in order.
fn copy_pages(target: &mut Document, mut source: Document, parent: ObjectId) -> Vec<ObjectId> {
    let page_ids: Vec<ObjectId> = source.get_pages().into_values().collect();

    // A page keeps what it inherited once it no longer has its ancestors.
    for id in &page_ids {
        let attributes: Vec<(&[u8], Object)> = INHERITED
            .iter()
            .filter_map(|key| inherited(&source, *id, key).map(|value| (*key, value)))
            .collect();

        if let Ok(page) = source.get_dictionary_mut(*id) {
            for (key, value) in attributes {
                page.set(key, value);
            }

            page.remove(b"Parent");
        }
    }

    source.renumber_objects_with(target.max_id + 1);

    let page_ids: Vec<ObjectId> = source.get_pages().into_values().collect();
    let mut pending: Vec<ObjectId> = page_ids.clone();
    let mut copied: HashSet<ObjectId> = HashSet::new();
    let mut objects: BTreeMap<ObjectId, Object> = std::mem::take(&mut source.objects);

    while let Some(id) = pending.pop() {
        if !copied.insert(id) {
            continue;
        }

        let Some(object) = objects.remove(&id) else { continue };

        references(&object, &mut pending);
        target.objects.insert(id, object);
    }

    for id in &page_ids {
        if let Ok(page) = target.get_dictionary_mut(*id) {
            page.set("Parent", parent);
        }
    }

    target.max_id = target.max_id.max(source.max_id);

    page_ids
}

/// Copies pages into a fresh PDF. Inputs with signature evidence or document permissions
/// are refused because rewriting them would change the signed byte ranges.
pub fn merge_documents(documents: &[Vec<u8>], limits: &Limits) -> Result<Vec<u8>, String> {
    merge_inputs(documents, limits)
}

/// Merges borrowed in-memory PDFs using the same signature and resource checks.
pub fn merge_pdf_slices(documents: &[&[u8]], limits: &Limits) -> Result<Vec<u8>, String> {
    merge_inputs(documents, limits)
}

fn merge_inputs(documents: &[impl AsRef<[u8]>], limits: &Limits) -> Result<Vec<u8>, String> {
    if documents.is_empty() || documents.len() > limits.maximum_pages {
        return Err("Invalid PDF document count".into());
    }

    let mut merged = Document::with_version("1.7");
    let pages_id = merged.new_object_id();
    let mut kids: Vec<Object> = Vec::new();

    for bytes in documents {
        let source = load(bytes.as_ref())?;
        if crate::pdf_signature::protected_by_signature(&source) {
            return Err("Merging requires unsigned PDFs".into());
        }
        let count = source.get_pages().len();

        if count == 0 || kids.len() + count > limits.maximum_pages {
            return Err("Merged PDF page budget exceeded".into());
        }

        kids.extend(copy_pages(&mut merged, source, pages_id).into_iter().map(Object::Reference));
    }

    let mut pages = Dictionary::new();

    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Count", kids.len() as i64);
    pages.set("Kids", kids);
    merged.objects.insert(pages_id, Object::Dictionary(pages));

    let mut catalog = Dictionary::new();

    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", pages_id);

    let catalog_id = merged.add_object(catalog);

    merged.trailer.set("Root", catalog_id);

    let mut output = Vec::new();

    merged.save_to(&mut output).map_err(|_| "The PDF could not be written")?;

    Ok(output)
}

#[cfg(test)]
mod tests {
    use lopdf::{Document, Object};
    use serde_json::json;

    use super::merge_documents;
    use crate::flow::draw_flow;
    use crate::limits::Limits;

    const LIMITS: Limits = Limits {
        maximum_pages: 8,
        maximum_pixels: 2_000_000,
        maximum_nodes: 1_000,
        maximum_response_bytes: 1 << 24,
        maximum_redaction_millis: 30_000,
    };

    fn drawn(text: &str, pages: usize) -> Vec<u8> {
        let mut commands = vec![json!({ "type": "text", "text": text })];

        commands.extend((1..pages).map(|_| json!({ "type": "page" })));

        let flow = json!({ "page": { "width": 200, "height": 300, "margin": 20 }, "defaults": { "size": 12, "gap": 18 }, "commands": commands });

        draw_flow(Some(&flow), None, &LIMITS).expect("a drawn PDF")
    }

    /// The raw bytes of every content stream of a page, as they are stored in the file.
    fn content_streams(document: &Document, page: lopdf::ObjectId) -> Vec<Vec<u8>> {
        document
            .get_page_contents(page)
            .into_iter()
            .filter_map(|id| match document.get_object(id) {
                Ok(Object::Stream(stream)) => Some(stream.content.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn copies_pages_in_order_without_touching_their_content() {
        let (first, second) = (drawn("First", 2), drawn("Second", 1));
        let merged = merge_documents(&[first, second.clone()], &LIMITS).expect("a merged PDF");
        let merged = Document::load_mem(&merged).expect("a readable PDF");
        let source = Document::load_mem(&second).expect("a readable PDF");
        let pages = merged.get_pages();

        assert_eq!(pages.len(), 3);
        assert_eq!(
            content_streams(&merged, pages[&3]),
            content_streams(&source, source.get_pages()[&1])
        );
        assert!(!content_streams(&merged, pages[&3]).is_empty());
    }

    #[test]
    fn refuses_empty_lists_other_formats_and_too_many_pages() {
        assert!(merge_documents(&[], &LIMITS).is_err());
        assert!(merge_documents(&[b"invalid PDF".to_vec()], &LIMITS).is_err());
        assert!(merge_documents(&[drawn("Five", 5), drawn("Four", 4)], &LIMITS).is_err());
    }
}
