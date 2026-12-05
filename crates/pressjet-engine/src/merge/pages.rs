use std::collections::HashSet;

use lopdf::{Dictionary, Document, Object, ObjectId, dictionary};

use super::{INHERITED, inherited, load_merge_source, references};
use crate::Limits;

/// One occurrence of a source page. Document and page numbers start at one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketPage {
    pub document: usize,
    pub page: usize,
    /// Clockwise turns of 90 degrees, from 0 to 3, added to the page's existing rotation.
    pub turns: u8,
}

struct Source {
    document: Document,
    pages: Vec<ObjectId>,
}

impl Source {
    fn load(bytes: &[u8], limit: usize) -> Result<Self, String> {
        let (document, _) = load_merge_source(bytes, limit)?;
        let catalog = document.catalog().map_err(|_| "The PDF catalog is unreadable")?;
        for (key, feature) in [
            (b"StructTreeRoot".as_slice(), "accessibility tags"),
            (b"AcroForm".as_slice(), "interactive forms"),
            (b"OCProperties".as_slice(), "optional content layers"),
            (b"AF".as_slice(), "associated files"),
            (b"OutputIntents".as_slice(), "declared output intents"),
        ] {
            if catalog.has(key) {
                return Err(format!("Page editing is unavailable for PDFs with {feature}"));
            }
        }
        if catalog
            .get_deref(b"Names", &document)
            .ok()
            .and_then(|names| names.as_dict().ok())
            .is_some_and(|names| names.has(b"EmbeddedFiles"))
        {
            return Err("Page editing is unavailable for PDFs with embedded files".into());
        }
        Ok(Self { pages: document.get_pages().into_values().collect(), document })
    }

    fn renumber(&mut self, next: u32) {
        self.document.renumber_objects_with(next);
        self.pages = self.document.get_pages().into_values().collect();
    }

    fn page(&self, number: usize, turns: u8) -> Result<Dictionary, String> {
        let id = *number
            .checked_sub(1)
            .and_then(|index| self.pages.get(index))
            .ok_or("Page selection is outside its source PDF")?;
        let mut page = self
            .document
            .get_dictionary(id)
            .map_err(|_| "The selected page is unreadable")?
            .clone();
        if page.has(b"Annots") || page.has(b"StructParents") || page.has(b"AF") {
            return Err(
                "Page editing is unavailable for pages with annotations, tags or associated files"
                    .into(),
            );
        }
        for key in INHERITED {
            if let Some(value) = inherited(&self.document, id, key) {
                page.set(key, value);
            }
        }
        let angle = page
            .get_deref(b"Rotate", &self.document)
            .ok()
            .and_then(|value| value.as_i64().ok())
            .unwrap_or(0)
            .rem_euclid(360);
        page.set("Rotate", (angle + i64::from(turns) * 90).rem_euclid(360));
        page.remove(b"Parent");
        Ok(page)
    }
}

/// Assemble page occurrences in the supplied order, including duplicate or rotated pages.
///
/// Output is a new document. Content streams and inherited page geometry are copied.
/// Document-level bookmarks, labels and metadata are omitted. Inputs whose interactive,
/// accessibility or display properties depend on the original catalog are refused.
pub fn assemble_pdf_pages(
    documents: &[&[u8]],
    selection: &[PacketPage],
    limits: &Limits,
) -> Result<Vec<u8>, String> {
    if selection.is_empty()
        || selection.len() > limits.maximum_pages
        || documents.is_empty()
        || documents.len() > limits.maximum_pages
    {
        return Err("Invalid page or document count".into());
    }
    let mut used = vec![false; documents.len()];
    for page in selection {
        let entry = page
            .document
            .checked_sub(1)
            .and_then(|index| used.get_mut(index))
            .ok_or("Invalid source PDF index")?;
        if page.turns > 3 {
            return Err("Rotation must be between zero and three quarter turns".into());
        }
        *entry = true;
    }
    let mut result = Document::with_version("1.7");
    let parent = result.new_object_id();
    let mut sources = Vec::with_capacity(documents.len());
    for (index, bytes) in documents.iter().enumerate() {
        if !used[index] {
            sources.push(None);
            continue;
        }
        let mut source = Source::load(bytes, limits.maximum_pages)?;
        let next = result.max_id.checked_add(1).ok_or("PDF object IDs exceed the merge limit")?;
        let count = u32::try_from(source.document.objects.len())
            .map_err(|_| "PDF exceeds the object count limit")?;
        next.checked_add(count).ok_or("PDF object IDs exceed the merge limit")?;
        source.renumber(next);
        result.max_id = result.max_id.max(source.document.max_id);
        if source.document.version == "2.0"
            || source
                .document
                .catalog()
                .and_then(|catalog| catalog.get(b"Version"))
                .and_then(Object::as_name)
                .ok()
                == Some(b"2.0")
        {
            result.version = "2.0".into();
        }
        sources.push(Some(source));
    }
    let mut kids = Vec::with_capacity(selection.len());
    let mut seen = HashSet::new();
    let mut pending = Vec::new();
    for selected in selection {
        let source = sources[selected.document - 1].as_ref().expect("selected source was loaded");
        let mut page = source.page(selected.page, selected.turns)?;
        page.set("Parent", parent);
        for (key, value) in page.iter() {
            if key != b"Parent" {
                references(value, &mut pending);
            }
        }
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            let object =
                source.document.objects.get(&id).ok_or("A selected page has a missing resource")?;
            if object.type_name().is_ok_and(|kind| matches!(kind, b"Page" | b"Pages")) {
                return Err("A selected page resource refers to the original page tree".into());
            }
            references(object, &mut pending);
            result.objects.insert(id, object.clone());
        }
        result.max_id.checked_add(1).ok_or("PDF object IDs exceed the merge limit")?;
        kids.push(Object::Reference(result.add_object(Object::Dictionary(page))));
    }
    let count = kids.len() as i64;
    result.objects.insert(
        parent,
        Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => kids, "Count" => count}),
    );
    result.max_id.checked_add(1).ok_or("PDF object IDs exceed the merge limit")?;
    let root = result.add_object(dictionary! {"Type" => "Catalog", "Pages" => parent});
    result.trailer.set("Root", root);
    let mut bytes = Vec::new();
    result.save_to(&mut bytes).map_err(|_| "The PDF could not be written")?;
    if bytes.len() > limits.maximum_response_bytes {
        return Err("Assembled PDF exceeds the output size limit".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use lopdf::Stream;

    use super::*;

    fn source(mark_catalog: Option<&str>, annotate: bool) -> Vec<u8> {
        let mut pdf = Document::with_version("1.7");
        let parent = pdf.new_object_id();
        let contents = pdf.add_object(Stream::new(Dictionary::new(), b"0 0 m 20 20 l S".to_vec()));
        let mut page = dictionary! {"Type" => "Page", "Parent" => parent, "Contents" => contents};
        if annotate {
            page.set("Annots", Vec::<Object>::new());
        }
        let leaf = pdf.add_object(page);
        let resources = pdf.add_object(Dictionary::new());
        pdf.objects.insert(
            parent,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(leaf)],
                "Count" => 1,
                "Resources" => resources,
                "MediaBox" => vec![0.into(), 0.into(), 640.into(), 800.into()],
                "CropBox" => vec![25.into(), 50.into(), 600.into(), 750.into()],
                "Rotate" => 90,
            }),
        );
        let mut catalog = dictionary! {"Type" => "Catalog", "Pages" => parent};
        if let Some(key) = mark_catalog {
            catalog.set(key, Dictionary::new());
        }
        let root = pdf.add_object(catalog);
        pdf.trailer.set("Root", root);
        let mut bytes = Vec::new();
        pdf.save_to(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn copies_inherited_geometry_and_contents_when_duplicating_and_rotating() {
        let bytes = source(None, false);
        let selection = [
            PacketPage { document: 1, page: 1, turns: 1 },
            PacketPage { document: 1, page: 1, turns: 0 },
        ];
        let result = assemble_pdf_pages(&[&bytes], &selection, &Limits::default()).unwrap();
        let pdf = Document::load_mem(&result).unwrap();
        let pages: Vec<ObjectId> = pdf.get_pages().into_values().collect();
        assert_eq!(pages.len(), 2);
        assert_ne!(pages[0], pages[1]);
        for (id, rotation) in pages.into_iter().zip([180, 90]) {
            let page = pdf.get_dictionary(id).unwrap();
            let content = page.get_deref(b"Contents", &pdf).unwrap().as_stream().unwrap();
            assert_eq!(content.content, b"0 0 m 20 20 l S");
            assert_eq!(page.get(b"Rotate").unwrap().as_i64().unwrap(), rotation);
            assert_eq!(page.get(b"CropBox").unwrap().as_array().unwrap()[0].as_i64().unwrap(), 25);
            assert_eq!(
                page.get(b"MediaBox").unwrap().as_array().unwrap()[2].as_i64().unwrap(),
                640
            );
            assert!(page.get_deref(b"Resources", &pdf).unwrap().as_dict().is_ok());
        }
    }

    #[test]
    fn refuses_features_that_depend_on_the_original_document() {
        let selection = [PacketPage { document: 1, page: 1, turns: 0 }];
        for (key, feature) in [
            ("StructTreeRoot", "accessibility tags"),
            ("AcroForm", "interactive forms"),
            ("OCProperties", "optional content layers"),
            ("AF", "associated files"),
            ("OutputIntents", "declared output intents"),
        ] {
            let bytes = source(Some(key), false);
            assert!(
                assemble_pdf_pages(&[&bytes], &selection, &Limits::default())
                    .unwrap_err()
                    .contains(feature)
            );
        }
        let bytes = source(None, true);
        assert!(
            assemble_pdf_pages(&[&bytes], &selection, &Limits::default())
                .unwrap_err()
                .contains("annotations")
        );
    }
}
