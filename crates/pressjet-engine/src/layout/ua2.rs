//! Convert the engine's validated tagged PDF to its PDF 2.0 accessibility profile.
//! Keep the content streams and the parent tree produced by the original writer.

use std::collections::{HashMap, HashSet};

use lopdf::{Dictionary, Document, Object, ObjectId, dictionary, text_string};

use super::paged::FootnoteTarget;

const HEADING: &str = "pressjet-ua2-heading-";
const CAPTION: &str = "pj-caption-";
const NAMESPACE_17: &str = "http://iso.org/pdf/ssn";
const NAMESPACE_20: &str = "http://iso.org/pdf2/ssn";
const INVALID: &str = "Could not build the PDF/UA-2 structure";

pub(super) struct LinkAnnotation {
    pub page: usize,
    pub index: usize,
    pub target: Option<StructureTarget>,
}

#[derive(Clone, Copy)]
pub(super) enum StructureTarget {
    Heading(u32),
    Footnote(FootnoteTarget),
}

pub(super) fn caption_tag_id(id: u32) -> krilla::tagging::TagId {
    krilla::tagging::TagId::from(format!("{CAPTION}{id}").bytes())
}

pub(super) fn heading_token(id: u32) -> String {
    format!("{HEADING}{id}")
}

fn heading_id(entry: &Dictionary, key: &[u8]) -> Option<u32> {
    let value = entry.get(key).ok()?.as_str().ok()?;
    std::str::from_utf8(value).ok()?.strip_prefix(HEADING)?.parse().ok()
}

fn namespace(pdf: &mut Document, uri: &str) -> ObjectId {
    pdf.add_object(dictionary! {
        "Type" => Object::Name(b"Namespace".to_vec()),
        "NS" => Object::string_literal(uri),
    })
}

pub(super) fn finish(
    pdf: &mut Document,
    headings: &HashMap<u32, String>,
    anchors: &[super::Anchor],
    links: &[LinkAnnotation],
) -> Result<(), String> {
    pdf.version = "2.0".into();

    let catalog = pdf.catalog().map_err(|_| INVALID)?;
    let root =
        catalog.get(b"StructTreeRoot").and_then(Object::as_reference).map_err(|_| INVALID)?;
    let metadata = catalog.get(b"Metadata").and_then(Object::as_reference).map_err(|_| INVALID)?;
    let outline = catalog.get(b"Outlines").and_then(Object::as_reference).ok();

    let catalog = pdf.catalog_mut().map_err(|_| INVALID)?;
    if !catalog.has(b"ViewerPreferences") {
        catalog.set("ViewerPreferences", Dictionary::new());
    }
    catalog
        .get_mut(b"ViewerPreferences")
        .and_then(Object::as_dict_mut)
        .map_err(|_| INVALID)?
        .set("DisplayDocTitle", true);

    let standard = namespace(pdf, NAMESPACE_20);
    let legacy = namespace(pdf, NAMESPACE_17);
    let mut uses_legacy = false;
    let mut targets = HashMap::new();
    let mut footnotes = HashMap::new();

    for (&id, object) in &mut pdf.objects {
        let Ok(tag) = object.as_dict_mut() else { continue };
        if !tag.get(b"Type").and_then(Object::as_name).is_ok_and(|kind| kind == b"StructElem") {
            continue;
        }
        let role = tag.get(b"S").and_then(Object::as_name).map_err(|_| INVALID)?;
        let assigned = match role {
            // These roles are emitted by the tagged painter and are standard in PDF 2.0.
            b"Document" | b"Part" | b"Sect" | b"Div" | b"P" | b"Span" | b"Figure" | b"L"
            | b"LI" | b"Lbl" | b"LBody" | b"Table" | b"THead" | b"TBody" | b"TR" | b"TH"
            | b"TD" | b"Caption" | b"H" | b"H1" | b"H2" | b"H3" | b"H4" | b"H5" | b"H6"
            | b"Link" | b"Form" => standard,
            // Krilla writes the PDF 1.7 Note role. The PDF 2.0 namespace uses FENote.
            b"Note" => {
                let endnote = tag
                    .get(b"ID")
                    .ok()
                    .and_then(|value| value.as_str().ok())
                    .and_then(FootnoteTarget::from_tag_id)
                    .is_some_and(|note| note.endnote);
                tag.set("S", Object::Name(b"FENote".to_vec()));
                tag.set(
                    "A",
                    dictionary! {
                        "O" => Object::Name(b"FENote".to_vec()),
                        "NoteType" => Object::Name(if endnote { b"Endnote".to_vec() } else { b"Footnote".to_vec() }),
                    },
                );
                standard
            }
            b"BlockQuote" => {
                uses_legacy = true;
                legacy
            }
            _ => {
                return Err(format!(
                    "{INVALID}: unsupported structure role {}",
                    String::from_utf8_lossy(role)
                ));
            }
        };
        tag.set("NS", assigned);
        if let Some(note) = tag
            .get(b"ID")
            .ok()
            .and_then(|value| value.as_str().ok())
            .and_then(FootnoteTarget::from_tag_id)
        {
            footnotes.insert(note, id);
        }
        if let Some(caption) = tag
            .get(b"ID")
            .ok()
            .and_then(|value| value.as_str().ok())
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .and_then(|value| value.strip_prefix('U')?.strip_prefix(CAPTION)?.parse().ok())
        {
            targets.insert(caption, id);
        }
        if let Some(node_id) = heading_id(tag, b"T") {
            let title = headings.get(&node_id).ok_or(INVALID)?;
            if targets.insert(node_id, id).is_some() {
                return Err(INVALID.into());
            }
            tag.set("T", text_string(title));
        }
    }

    let root = pdf.get_dictionary_mut(root).map_err(|_| INVALID)?;
    let mut namespaces = vec![Object::Reference(standard)];
    if uses_legacy {
        namespaces.push(Object::Reference(legacy));
    }
    root.set("Namespaces", namespaces);
    root.remove(b"RoleMap");

    if let Some(outline) = outline {
        structure_bookmarks(pdf, outline, headings, &targets)?;
    }
    structure_links(pdf, anchors, links, &targets, &footnotes)?;

    let stream =
        pdf.get_object_mut(metadata).and_then(Object::as_stream_mut).map_err(|_| INVALID)?;
    let data = stream.get_plain_content_with_limit(1 << 20).map_err(|_| INVALID)?;
    let xmp = String::from_utf8(data).map_err(|_| INVALID)?;
    const IDENTIFICATION: &str = "<pdfuaid:part>2</pdfuaid:part><pdfuaid:rev>2024</pdfuaid:rev>";
    let xmp = if xmp.contains("<pdfuaid:part>1</pdfuaid:part>")
        && xmp.contains("<pdf:PDFVersion>1.7</pdf:PDFVersion>")
    {
        xmp.replace("<pdfuaid:part>1</pdfuaid:part>", IDENTIFICATION)
            .replace("<pdf:PDFVersion>1.7</pdf:PDFVersion>", "<pdf:PDFVersion>2.0</pdf:PDFVersion>")
    } else if xmp.contains("<pdfaid:part>4</pdfaid:part>")
        && xmp.contains("<pdf:PDFVersion>2.0</pdf:PDFVersion>")
        && xmp.contains("</rdf:RDF>")
    {
        xmp.replacen(
            "</rdf:RDF>",
            &format!("<rdf:Description rdf:about=\"\" xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\">{IDENTIFICATION}</rdf:Description></rdf:RDF>"),
            1,
        )
    } else {
        return Err(INVALID.into());
    };
    stream.set_plain_content(xmp.into_bytes());
    Ok(())
}

fn structure_bookmarks(
    pdf: &mut Document,
    root: ObjectId,
    headings: &HashMap<u32, String>,
    targets: &HashMap<u32, ObjectId>,
) -> Result<(), String> {
    let mut pending = vec![
        pdf.get_dictionary(root)
            .and_then(|entry| entry.get(b"First").and_then(Object::as_reference))
            .map_err(|_| INVALID)?,
    ];
    let mut visited = HashSet::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id) {
            return Err(INVALID.into());
        }
        let entry = pdf.get_dictionary(id).map_err(|_| INVALID)?;
        for key in [b"Next".as_slice(), b"First".as_slice()] {
            if let Ok(child) = entry.get(key).and_then(Object::as_reference) {
                pending.push(child);
            }
        }
        let node = heading_id(entry, b"Title").ok_or(INVALID)?;
        let target = *targets.get(&node).ok_or(INVALID)?;
        let title = headings.get(&node).ok_or(INVALID)?;
        structure_action(pdf, id, target)?;
        pdf.get_dictionary_mut(id).map_err(|_| INVALID)?.set("Title", text_string(title));
    }
    Ok(())
}

fn structure_action(pdf: &mut Document, id: ObjectId, target: ObjectId) -> Result<(), String> {
    let page_destination = pdf
        .get_dictionary(id)
        .and_then(|entry| entry.get(b"Dest"))
        .and_then(|object| pdf.dereference(object))
        .and_then(|(_, object)| object.as_array())
        .map_err(|_| INVALID)?
        .clone();
    let mut structure_destination = page_destination.clone();
    *structure_destination.first_mut().ok_or(INVALID)? = Object::Reference(target);

    let entry = pdf.get_dictionary_mut(id).map_err(|_| INVALID)?;
    entry.remove(b"Dest");
    // GoTo carries both the logical target and the exact position for older viewers.
    entry.set(
        "A",
        dictionary! {
            "S" => Object::Name(b"GoTo".to_vec()),
            "D" => page_destination,
            "SD" => structure_destination,
        },
    );
    Ok(())
}

fn destination(heading: u32, targets: &HashMap<u32, ObjectId>) -> Result<Object, String> {
    let target = *targets
        .get(&heading)
        .ok_or("A PDF/UA-2 destination needs a visible tagged heading or caption")?;
    Ok(Object::Array(vec![Object::Reference(target), Object::Name(b"Fit".to_vec())]))
}

fn structure_links(
    pdf: &mut Document,
    anchors: &[super::Anchor],
    links: &[LinkAnnotation],
    targets: &HashMap<u32, ObjectId>,
    footnotes: &HashMap<FootnoteTarget, ObjectId>,
) -> Result<(), String> {
    if !anchors.is_empty() {
        let mut ordered: Vec<_> = anchors.iter().collect();
        ordered.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        let mut names = Vec::with_capacity(ordered.len() * 2);
        for anchor in ordered {
            names.push(Object::string_literal(anchor.name.as_ref()));
            names.push(destination(anchor.node_id, targets)?);
        }
        let catalog = pdf.catalog_mut().map_err(|_| INVALID)?;
        if !catalog.has(b"Names") {
            catalog.set("Names", Dictionary::new());
        }
        catalog
            .get_mut(b"Names")
            .and_then(Object::as_dict_mut)
            .map_err(|_| INVALID)?
            .set("Dests", dictionary! { "Names" => names });
    }

    if !links.is_empty() {
        let pages: Vec<_> = pdf.get_pages().into_values().collect();
        for link in links {
            let page = *pages.get(link.page).ok_or(INVALID)?;
            let annotation = pdf
                .get_dictionary(page)
                .and_then(|page| page.get(b"Annots"))
                .and_then(|object| pdf.dereference(object))
                .and_then(|(_, object)| object.as_array())
                .map_err(|_| INVALID)?;
            let annotation =
                annotation.get(link.index).ok_or(INVALID)?.as_reference().map_err(|_| INVALID)?;
            if let Some(destination) = link.target {
                let target = match destination {
                    StructureTarget::Heading(heading) => targets.get(&heading).ok_or(
                        "A PDF/UA-2 destination needs a visible tagged heading or caption",
                    )?,
                    StructureTarget::Footnote(note) => footnotes
                        .get(&note)
                        .ok_or("A PDF/UA-2 footnote destination needs visible tagged content")?,
                };
                structure_action(pdf, annotation, *target)?;
            }
            pdf.get_dictionary_mut(page)
                .map_err(|_| INVALID)?
                .set("Tabs", Object::Name(b"S".to_vec()));
        }
    }
    Ok(())
}
