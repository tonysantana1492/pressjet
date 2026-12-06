//! Merging PDFs by copying pages: every object a page reaches is carried over as it is, so the
//! content streams of the result are byte for byte those of the sources.

use std::collections::{BTreeMap, HashSet};

use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat};
use serde_json::Value;

use crate::images::decode_base64;
use crate::limits::Limits;

mod pages;
mod tags;

pub use pages::{PacketPage, assemble_pdf_pages};

const PDF_MAGIC: &[u8] = b"%PDF-";
/// The refusal of a damaged or unreadable PDF.
pub(crate) const INVALID_PDF: &str = "Invalid PDF";
/// The refusal of an encrypted PDF, whatever its passwords: rewriting it would drop the owner's
/// restrictions, so it must be decrypted first.
pub(crate) const ENCRYPTED_PDF: &str = "Encrypted PDFs are not supported; decrypt the file first";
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
        return Err(INVALID_PDF.into());
    }

    let document = Document::load_mem(bytes).map_err(|_| INVALID_PDF)?;

    // lopdf decrypts a file whose user password is empty and drops `Encrypt` from the trailer,
    // so the state it keeps is the only trace; rewriting would store the plaintext.
    if document.is_encrypted()
        || document.encryption_state.is_some()
        || document.trailer.has(b"Encrypt")
    {
        return Err(ENCRYPTED_PDF.into());
    }

    Ok(document)
}

/// The value of an inheritable attribute, looked up through the page's ancestors.
pub(crate) fn inherited(document: &Document, page: ObjectId, key: &[u8]) -> Option<Object> {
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

pub(crate) fn references(object: &Object, found: &mut Vec<ObjectId>) {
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
fn copy_pages(
    target: &mut Document,
    mut source: Document,
    parent: ObjectId,
    tags: &mut tags::Tags,
) -> Result<Vec<ObjectId>, String> {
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
    // Reserve all renumbered IDs before importing the structure root.
    target.max_id = target.max_id.max(source.max_id);
    let parent_keys = tags.add(&mut source, target, &mut pending)?;
    let mut copied: HashSet<ObjectId> = HashSet::new();
    let mut objects: BTreeMap<ObjectId, Object> = std::mem::take(&mut source.objects);

    while let Some(id) = pending.pop() {
        if !copied.insert(id) {
            continue;
        }

        let Some(mut object) = objects.remove(&id) else { continue };
        parent_keys.remap(&mut object)?;

        references(&object, &mut pending);
        target.objects.insert(id, object);
    }

    for id in &page_ids {
        if let Ok(page) = target.get_dictionary_mut(*id) {
            page.set("Parent", parent);
        }
    }

    Ok(page_ids)
}

/// Copies pages into a fresh PDF. Inputs with signature evidence or document permissions
/// are refused because rewriting them would change the signed byte ranges.
pub fn merge_documents(documents: &[Vec<u8>], limits: &Limits) -> Result<Vec<u8>, String> {
    merge_inputs(documents, None, limits)
}

/// Merges borrowed in-memory PDFs using the same signature and resource checks.
pub fn merge_pdf_slices(documents: &[&[u8]], limits: &Limits) -> Result<Vec<u8>, String> {
    merge_inputs(documents, None, limits)
}

/// Merges borrowed in-memory PDFs as [`merge_pdf_slices`] does and adds one bookmark per input,
/// titled `titles[n]` and leading to the first page of input `n`.
pub fn merge_pdf_slices_with_bookmarks(
    documents: &[&[u8]],
    titles: &[String],
    limits: &Limits,
) -> Result<Vec<u8>, String> {
    if titles.len() != documents.len() {
        return Err("One bookmark title for each PDF".into());
    }

    merge_inputs(documents, Some(titles), limits)
}

/// Adds the outline of `entries`, each a title and the page it opens, and returns its root.
fn add_outline(merged: &mut Document, entries: &[(&str, ObjectId)]) -> ObjectId {
    let root = merged.new_object_id();
    let items: Vec<ObjectId> = entries.iter().map(|_| merged.new_object_id()).collect();

    for (position, ((title, page), id)) in entries.iter().zip(&items).enumerate() {
        // A text string: UTF-16BE with a byte order mark.
        let mut text = vec![0xFE, 0xFF];
        text.extend(title.encode_utf16().flat_map(u16::to_be_bytes));

        let mut item = Dictionary::new();

        item.set("Title", Object::String(text, StringFormat::Hexadecimal));
        item.set("Parent", root);
        item.set("Dest", vec![Object::Reference(*page), Object::Name(b"Fit".to_vec())]);

        if let Some(previous) = position.checked_sub(1) {
            item.set("Prev", items[previous]);
        }

        if let Some(next) = items.get(position + 1) {
            item.set("Next", *next);
        }

        merged.objects.insert(*id, Object::Dictionary(item));
    }

    let mut outlines = Dictionary::new();

    outlines.set("Type", Object::Name(b"Outlines".to_vec()));
    outlines.set("Count", items.len() as i64);

    if let (Some(first), Some(last)) = (items.first(), items.last()) {
        outlines.set("First", *first);
        outlines.set("Last", *last);
    }

    merged.objects.insert(root, Object::Dictionary(outlines));

    root
}

/// Check the same input constraints as merging and report page count and form presence.
pub fn merge_input_info(bytes: &[u8], limits: &Limits) -> Result<(usize, bool), String> {
    let (source, pages) = load_merge_source(bytes, limits.maximum_pages)?;
    let has_form = source.catalog().is_ok_and(|catalog| catalog.has(b"AcroForm"));
    Ok((pages, has_form))
}

fn load_merge_source(bytes: &[u8], page_budget: usize) -> Result<(Document, usize), String> {
    let source = load(bytes)?;
    if crate::pdf_signature::protected_by_signature(&source) {
        return Err("Merging requires unsigned PDFs".into());
    }
    let count = source.get_pages().len();
    if count == 0 || count > page_budget {
        return Err("Merged PDF page budget exceeded".into());
    }
    Ok((source, count))
}

fn merge_inputs(
    documents: &[impl AsRef<[u8]>],
    titles: Option<&[String]>,
    limits: &Limits,
) -> Result<Vec<u8>, String> {
    if documents.is_empty() || documents.len() > limits.maximum_pages {
        return Err("Invalid PDF document count".into());
    }

    let mut merged = Document::with_version("1.7");
    let pages_id = merged.new_object_id();
    let mut kids: Vec<Object> = Vec::new();
    let mut first_pages: Vec<ObjectId> = Vec::new();
    let mut tags = tags::Tags::default();

    for bytes in documents {
        let (source, _) = load_merge_source(bytes.as_ref(), limits.maximum_pages - kids.len())?;

        if source.version == "2.0"
            || source
                .catalog()
                .and_then(|catalog| catalog.get(b"Version"))
                .and_then(Object::as_name)
                .ok()
                == Some(b"2.0")
        {
            merged.version = "2.0".into();
        }
        let copied = copy_pages(&mut merged, source, pages_id, &mut tags)?;

        first_pages.extend(copied.first().copied());
        kids.extend(copied.into_iter().map(Object::Reference));
    }

    let mut pages = Dictionary::new();

    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Count", kids.len() as i64);
    pages.set("Kids", kids);
    merged.objects.insert(pages_id, Object::Dictionary(pages));

    let mut catalog = Dictionary::new();

    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", pages_id);

    if let Some(titles) = titles {
        let entries: Vec<(&str, ObjectId)> =
            titles.iter().map(String::as_str).zip(first_pages.iter().copied()).collect();

        let outline = add_outline(&mut merged, &entries);

        catalog.set("Outlines", outline);
        catalog.set("PageMode", Object::Name(b"UseOutlines".to_vec()));
    }

    tags.finish(&mut merged, &mut catalog, documents.len())?;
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
    fn bookmarks_open_the_first_page_of_each_input_in_order() {
        let inputs = [drawn("First", 2), drawn("Second", 1), drawn("Third", 3)];
        let slices: Vec<&[u8]> = inputs.iter().map(Vec::as_slice).collect();
        let titles: Vec<String> =
            ["Record 1", "Récord 2 \u{2713}", "Record 3"].into_iter().map(str::to_owned).collect();
        let merged = super::merge_pdf_slices_with_bookmarks(&slices, &titles, &LIMITS)
            .expect("a merged PDF with bookmarks");
        let merged = Document::load_mem(&merged).expect("a readable PDF");
        let toc = merged.get_toc().expect("an outline");

        assert_eq!(merged.get_pages().len(), 6);
        assert_eq!(toc.toc.len(), 3);
        let found: Vec<(&str, usize)> =
            toc.toc.iter().map(|entry| (entry.title.as_str(), entry.page)).collect();
        assert_eq!(found, [("Record 1", 1), ("Récord 2 \u{2713}", 3), ("Record 3", 4)]);
        assert!(super::merge_pdf_slices_with_bookmarks(&slices, &titles[..2], &LIMITS).is_err());
        // Without titles the merge is what it always was: no outline.
        let plain = super::merge_pdf_slices(&slices, &LIMITS).expect("a merged PDF");
        assert!(Document::load_mem(&plain).expect("a readable PDF").get_toc().is_err());
    }

    #[test]
    fn combines_nested_parent_trees_and_source_local_structure_names() {
        use lopdf::{Dictionary, dictionary};

        let make_source = |mapped_role: &'static str| {
            let mut document = Document::load_mem(&drawn("Marked", 1)).unwrap();
            let page = document.get_pages()[&1];
            document.get_dictionary_mut(page).unwrap().set("StructParents", 7);
            let root = document.new_object_id();
            let tag = document.add_object(dictionary! {
                "Type" => "StructElem", "S" => "Custom", "Pg" => page, "P" => root,
                "C" => "Summary", "ID" => Object::string_literal("heading"), "K" => 0,
            });
            let parents = document.add_object(dictionary! {
                "Nums" => vec![Object::Integer(7), Object::Array(vec![tag.into()])],
                "Limits" => vec![Object::Integer(7), Object::Integer(7)],
            });
            let roles = dictionary! { "Custom" => mapped_role };
            let attributes = dictionary! {
                "O" => "Table", "Headers" => vec![Object::string_literal("heading")],
            };
            document.objects.insert(
                root,
                Object::Dictionary(dictionary! {
                    "Type" => "StructTreeRoot", "K" => tag, "RoleMap" => roles,
                    "ClassMap" => dictionary! { "Summary" => attributes },
                    "ParentTree" => dictionary! { "Kids" => vec![Object::Reference(parents)] },
                }),
            );
            let catalog = document.catalog_mut().unwrap();
            catalog.set("StructTreeRoot", root);
            catalog.set("MarkInfo", dictionary! { "Marked" => true });
            let mut bytes = Vec::new();
            document.save_to(&mut bytes).unwrap();
            bytes
        };
        let output = merge_documents(&[make_source("H1"), make_source("H2")], &LIMITS).unwrap();
        let output = Document::load_mem(&output).unwrap();
        let root = output
            .catalog()
            .unwrap()
            .get_deref(b"StructTreeRoot", &output)
            .unwrap()
            .as_dict()
            .unwrap();
        let read_map = |key| -> &Dictionary { root.get(key).unwrap().as_dict().unwrap() };
        let parents = root
            .get_deref(b"ParentTree", &output)
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"Nums")
            .unwrap()
            .as_array()
            .unwrap();
        let ids = root
            .get_deref(b"IDTree", &output)
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"Names")
            .unwrap()
            .as_array()
            .unwrap();
        let children = root
            .get_deref(b"K", &output)
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"K")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!((parents.len(), ids.len(), children.len()), (4, 4, 2));
        assert_ne!(ids[0], ids[2]);
        for (index, child) in children.iter().enumerate() {
            let tag = output.get_dictionary(child.as_reference().unwrap()).unwrap();
            let role = tag.get(b"S").unwrap().as_name().unwrap();
            let expected: &[u8] = if index == 0 { b"H1" } else { b"H2" };
            assert_eq!(read_map(b"RoleMap").get(role).unwrap().as_name().unwrap(), expected);
            let class = tag.get(b"C").unwrap().as_name().unwrap();
            let attributes = read_map(b"ClassMap").get(class).unwrap().as_dict().unwrap();
            let headers = attributes.get(b"Headers").unwrap().as_array().unwrap();
            assert_eq!(headers, &[tag.get(b"ID").unwrap().clone()]);
            assert_eq!(parents[index * 2], Object::Integer(index as i64));
            assert_eq!(parents[index * 2 + 1].as_array().unwrap(), std::slice::from_ref(child));
        }
    }

    #[test]
    fn refuses_empty_lists_other_formats_and_too_many_pages() {
        assert!(merge_documents(&[], &LIMITS).is_err());
        assert!(merge_documents(&[b"invalid PDF".to_vec()], &LIMITS).is_err());
        assert!(merge_documents(&[drawn("Five", 5), drawn("Four", 4)], &LIMITS).is_err());
    }
}
