//! Object-level editing for unsigned PDFs. Page-local replacements install
//! new resources so sharing a stream never changes a sibling page.
use crate::{Limits, acroform, merge::inherited};
use base64::{Engine, engine::general_purpose::STANDARD};
use lopdf::{
    Dictionary, Document, IncrementalDocument, Object, ObjectId, Stream, content::Content,
    decode_text_string, dictionary, text_string,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Cursor;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MIB: usize = 1024 * 1024;
const INFO: [(&str, &[u8]); 5] = [
    ("title", b"Title"),
    ("author", b"Author"),
    ("subject", b"Subject"),
    ("keywords", b"Keywords"),
    ("creator", b"Creator"),
];

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct Edits {
    draw_text: Vec<Label>,
    replace_text: Vec<Replacement>,
    replace_images: Vec<Picture>,
    metadata: BTreeMap<String, Option<String>>,
    annotations: Vec<Annotation>,
    attachments: Vec<Attachment>,
    incremental: bool,
    optimize: bool,
    bookmarks: Option<Vec<Bookmark>>,
    xmp: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Replacement {
    page: u32,
    find: String,
    replace: String,
    #[serde(default)]
    unique: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Picture {
    page: u32,
    name: String,
    #[serde(default)]
    forms: Vec<String>,
    data: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Annotation {
    page: u32,
    index: Option<usize>,
    #[serde(rename = "type")]
    kind: String,
    rect: Option<[f32; 4]>,
    url: Option<String>,
    text: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Attachment {
    name: String,
    data: Value,
}

fn load(pdf: &[u8], limits: &Limits, write: bool) -> Result<Document> {
    let doc = acroform::load(pdf, limits, write)?;
    if doc.xref_recovery.is_some() || doc.max_id > 10_000_000 {
        return Err("Unreliable PDF cross-reference table".into());
    }
    Ok(doc)
}
fn dict(doc: &Document, parent: &Dictionary, key: &[u8]) -> Result<Dictionary> {
    if !parent.has(key) {
        return Ok(Dictionary::new());
    }
    Ok(parent.get_deref(key, doc)?.as_dict()?.clone())
}
fn resources(doc: &Document, page: ObjectId) -> Result<Dictionary> {
    let Some(obj) = inherited(doc, page, b"Resources") else { return Ok(Dictionary::new()) };
    Ok(doc.dereference(&obj)?.1.as_dict()?.clone())
}
fn set_stream(doc: &mut Document, page: ObjectId, bytes: Vec<u8>) -> Result<()> {
    let mut stream = Stream::new(Dictionary::new(), bytes);
    stream.compress()?;
    let id = doc.add_object(stream);
    doc.get_dictionary_mut(page)?.set("Contents", id);
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Label {
    page: u32,
    x: f32,
    y: f32,
    size: f32,
    text: String,
}

// Standard PDF Helvetica is explicit. Never substitute it for a layout font.
fn draw_labels(doc: &mut Document, page: ObjectId, labels: Vec<Label>) -> Result<()> {
    use lopdf::content::Operation;
    const ANSI: lopdf::Encoding<'static> = lopdf::Encoding::SimpleEncoding(b"WinAnsiEncoding");
    let mut res = resources(doc, page)?;
    let mut fonts = dict(doc, &res, b"Font")?;
    let helvetica = dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"};
    let mut existing = None;
    for (name, entry) in fonts.iter() {
        if doc.dereference(entry)?.1.as_dict()? == &helvetica {
            existing = Some(name.clone());
            break;
        }
    }
    let name = if let Some(existing) = existing {
        existing
    } else {
        let mut i = 0;
        while fonts.has(format!("PJ{i}").as_bytes()) {
            i += 1;
        }
        let name = format!("PJ{i}").into_bytes();
        fonts.set(name.clone(), doc.add_object(helvetica));
        res.set("Font", fonts);
        doc.get_dictionary_mut(page)?.set("Resources", res);
        name
    };
    let (content, depth) = crate::page_paint::checked_content(doc, page, 8 * MIB)
        .map_err(|_| "Invalid page content")?;
    let mut ops = vec![Operation::new("Q", vec![]); depth + 1];
    ops.push(Operation::new("BMC", vec!["Artifact".into()]));
    for label in labels {
        let bytes = ANSI.string_to_bytes(&label.text);
        if !(0.0 < label.size && label.size <= 14400.)
            || !label.x.is_finite()
            || !label.y.is_finite()
            || label.text.is_empty()
            || label.text.chars().any(char::is_control)
            || ANSI.bytes_to_string(&bytes)? != label.text
        {
            return Err("Use printable WinAnsi text and valid coordinates and size".into());
        }
        ops.extend([
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec![Object::Name(name.clone()), label.size.into()]),
            Operation::new("Td", vec![label.x.into(), label.y.into()]),
            Operation::new("Tj", vec![Object::string_literal(bytes)]),
            Operation::new("ET", vec![]),
        ]);
    }
    ops.push(Operation::new("EMC", vec![]));
    let mut data = Vec::with_capacity(content.len() + 128);
    data.extend_from_slice(b"q\n");
    data.extend(content);
    data.push(b'\n');
    data.extend(Content { operations: ops }.encode()?);
    set_stream(doc, page, data)
}

// A visual line can have one Tj per glyph, or a TJ array interleaved with
// kerning. Preserve the positioning operators and change only string bytes.
fn replace_run(
    parts: &mut Vec<&mut Vec<u8>>,
    encoding: &lopdf::Encoding<'_>,
    edit: &Replacement,
    budget: &mut usize,
) -> Result<usize> {
    let mut line = String::new();
    let mut ranges = Vec::with_capacity(parts.len());
    for bytes in parts.iter() {
        let start = line.len();
        line.push_str(&Document::decode_text(encoding, bytes)?);
        if line.len() > 8 * MIB {
            return Err("Decoded line too long".into());
        }
        ranges.push(start..line.len());
    }
    let mut matches = line.match_indices(&edit.find).peekable();
    let mut hits = 0;
    let mut carry = None;
    let mut equal_length = None;
    for (bytes, range) in parts.drain(..).zip(ranges) {
        let mut changed = String::new();
        let mut cursor = range.start;
        while cursor < range.end {
            let (end, rest) = if let Some(previous) = carry.take() {
                previous
            } else {
                let Some(&(at, found)) = matches.peek() else { break };
                if at >= range.end {
                    break;
                }
                matches.next();
                hits += 1;
                changed.push_str(&line[cursor..at]);
                cursor = at;
                (at + found.len(), edit.replace.as_str())
            };
            if end <= range.end {
                changed.push_str(rest);
                cursor = end;
            } else {
                // Explicit glyph positions cannot be reflowed. Keep the
                // original number of character slots across fragments.
                if rest.is_empty() {
                    carry = Some((end, rest));
                    cursor = range.end;
                    continue;
                }
                if !*equal_length.get_or_insert_with(|| {
                    edit.find.chars().count() == edit.replace.chars().count()
                }) {
                    return Err("Use equal-length text across positioned fragments".into());
                }
                let chars = line[cursor..range.end].chars().count();
                let split = rest.char_indices().nth(chars).ok_or("Invalid text boundaries")?.0;
                changed.push_str(&rest[..split]);
                carry = Some((end, &rest[split..]));
                cursor = range.end;
            }
            if changed.len() > *budget {
                return Err("Text replacement too large".into());
            }
        }
        if cursor == range.start {
            continue;
        }
        changed.push_str(&line[cursor..range.end]);
        *budget = budget.checked_sub(changed.len()).ok_or("Text replacement too large")?;
        let encoded = Document::encode_text(encoding, &changed);
        if Document::decode_text(encoding, &encoded)? != changed {
            return Err("Replacement requires glyphs missing from the original font".into());
        }
        *bytes = encoded;
    }
    Ok(hits)
}

fn replace_text(
    doc: &mut Document,
    page: ObjectId,
    edit: &Replacement,
    budget: &mut usize,
) -> Result<()> {
    if edit.find.is_empty() || edit.replace.chars().any(char::is_control) {
        return Err("Invalid text replacement".into());
    }
    let data = doc.get_page_content_with_limit(page, 8 * MIB)?;
    if data.len() > 8 * MIB {
        return Err("Page text stream too large".into());
    }
    let mut content = Content::decode(&data)?;
    let fonts = doc.get_page_fonts(page)?;
    let mut encodings = BTreeMap::new();
    let mut font = None;
    let mut stack = Vec::new();
    let mut hits = 0;
    let mut parts = Vec::new();
    for op in &mut content.operations {
        let horizontal =
            op.operator == "Td" && op.operands.get(1).and_then(|y| y.as_float().ok()) == Some(0.);
        if !parts.is_empty() && !horizontal && !matches!(op.operator.as_str(), "Tj" | "TJ") {
            hits +=
                replace_run(&mut parts, &encodings[&font.ok_or("Missing font")?], edit, budget)?;
        }
        match op.operator.as_str() {
            "q" => stack.push(font),
            "Q" => font = stack.pop().ok_or("Unbalanced PDF graphics state")?,
            "Tf" => {
                let name = op.operands.first().ok_or("Missing font")?.as_name()?;
                let face = *fonts.get(name).ok_or("Unknown font resource")?;
                // Multiple aliases can refer to the very same dictionary.
                let key = std::ptr::from_ref(face);
                if !encodings.contains_key(&key) {
                    if encodings.len() >= 64 {
                        return Err("Too many fonts in page".into());
                    }
                    encodings.insert(key, face.get_font_encoding_with_limit(doc, MIB)?);
                }
                font = Some(key);
            }
            "BI" | "ID" | "EI" => return Err("Inline image in text stream".into()),
            "Tj" | "TJ" | "'" | "\"" => {
                let last = op.operands.last_mut().ok_or("Invalid text operator")?;
                let strings = match last {
                    Object::Array(items) => items.as_mut_slice(),
                    v => std::slice::from_mut(v),
                };
                for item in strings {
                    if let Object::String(bytes, _) = item {
                        parts.push(bytes)
                    }
                }
            }
            _ => {}
        }
    }
    if !parts.is_empty() {
        hits += replace_run(&mut parts, &encodings[&font.ok_or("Missing font")?], edit, budget)?;
    }
    drop(parts);
    if hits == 0 {
        return Err("Text not found in a supported page text run".into());
    }
    if edit.unique && hits != 1 {
        return Err("Expected one matching text run".into());
    }
    set_stream(doc, page, content.encode()?)
}

fn image_stream(
    doc: &mut Document,
    w: u32,
    h: u32,
    gray: bool,
    data: Vec<u8>,
    mask: Option<ObjectId>,
) -> Result<ObjectId> {
    let mut stream = Stream::new(
        dictionary! {
            "Type"=>"XObject","Subtype"=>"Image","Width"=>w,"Height"=>h,
            "ColorSpace"=>if gray {"DeviceGray"}else{"DeviceRGB"},"BitsPerComponent"=>8
        },
        data,
    );
    if let Some(mask) = mask {
        stream.dict.set("SMask", mask);
    }
    stream.compress()?;
    Ok(doc.add_object(stream))
}

fn replace_image(
    doc: &mut Document,
    page: ObjectId,
    edit: &Picture,
    pixels: &mut u64,
    budget: &mut usize,
) -> Result<()> {
    let mut res = resources(doc, page)?;
    let bytes = STANDARD.decode(&edit.data)?;
    let reader = || image::ImageReader::new(Cursor::new(&bytes)).with_guessed_format();
    let (w, h) = reader()?.into_dimensions()?;
    *pixels =
        pixels.checked_sub(u64::from(w) * u64::from(h)).ok_or("Image pixel budget exceeded")?;
    let mut decoder = reader()?;
    let mut limit = image::Limits::default();
    limit.max_alloc = Some(128 * MIB as u64);
    decoder.limits(limit);
    let img = decoder.decode()?;
    let mask = if img.color().has_alpha() {
        let alpha = img.to_rgba8().pixels().map(|p| p[3]).collect();
        Some(image_stream(doc, w, h, true, alpha, None)?)
    } else {
        None
    };
    let id = image_stream(doc, w, h, false, img.into_rgb8().into_raw(), mask)?;
    install_image(doc, &mut res, &edit.forms, &edit.name, id, budget)?;
    doc.get_dictionary_mut(page)?.set("Resources", res);
    Ok(())
}

fn annotations(doc: &Document, page: ObjectId) -> Result<&[Object]> {
    let page = doc.get_dictionary(page)?;
    if !page.has(b"Annots") {
        return Ok(&[]);
    }
    Ok(page.get_deref(b"Annots", doc)?.as_array()?)
}

fn annotate(doc: &mut Document, page: ObjectId, edit: &Annotation) -> Result<()> {
    let mut items = annotations(doc, page)?.to_vec();
    if items.len() >= 10_000 {
        return Err("Annotation limit exceeded".into());
    }
    if let Some(i) = edit.index {
        let current = doc.dereference(items.get(i).ok_or("Unknown annotation")?)?.1.as_dict()?;
        if !matches!(
            current.get(b"Subtype")?.as_name()?,
            b"Link" | b"Text" | b"Highlight" | b"Underline" | b"StrikeOut" | b"Square"
        ) || current.has(b"Popup")
            || current.has(b"StructParent")
        {
            return Err("Only standalone links and text notes can be edited".into());
        }
    }
    if edit.kind == "remove" {
        items.remove(edit.index.ok_or("Specify the annotation index to remove")?);
    } else {
        let [x, y, x2, y2] = edit.rect.ok_or("Expected a PDF rectangle")?;
        if !(x < x2 && y < y2) || [x, y, x2, y2].iter().any(|n| !n.is_finite() || n.abs() > 1e6) {
            return Err("Invalid rectangle".into());
        }
        let mut obj = dictionary! {"Type"=>"Annot","P"=>page,"Rect"=>vec![Object::from(x),y.into(),x2.into(),y2.into()]};
        match edit.kind.as_str() {
            "link" => {
                let url = edit
                    .url
                    .as_deref()
                    .filter(|s| {
                        s.is_ascii()
                            && !s.bytes().any(|b| b <= 32 || b == 127 || b == 92)
                            && (s.starts_with("https://") || s.starts_with("http://"))
                    })
                    .ok_or("Expected an HTTP(S) link")?;
                obj.set("Subtype", "Link");
                obj.set("Border", vec![Object::Integer(0); 3]);
                obj.set("A", dictionary! {"S"=>"URI","URI"=>Object::string_literal(url)});
            }
            "note" => {
                obj.set("Subtype", "Text");
                obj.set("Contents", text_string(edit.text.as_deref().ok_or("Missing note text")?));
            }
            "highlight" | "underline" | "strikeout" | "square" => {
                let (subtype, color) = match edit.kind.as_str() {
                    "highlight" => ("Highlight", vec![1, 1, 0]),
                    "underline" => ("Underline", vec![0, 0, 1]),
                    "square" => ("Square", vec![1, 0, 0]),
                    _ => ("StrikeOut", vec![1, 0, 0]),
                };
                obj.set("Subtype", subtype);
                obj.set("C", color.into_iter().map(Object::from).collect::<Vec<_>>());
                if subtype != "Square" {
                    obj.set(
                        "QuadPoints",
                        [x, y2, x2, y2, x, y, x2, y]
                            .into_iter()
                            .map(Object::from)
                            .collect::<Vec<_>>(),
                    );
                }
                if let Some(text) = &edit.text {
                    obj.set("Contents", text_string(text));
                }
            }
            _ => return Err("Unknown annotation type".into()),
        }
        let item = Object::Reference(doc.add_object(obj));
        if let Some(i) = edit.index { items[i] = item } else { items.push(item) }
    }
    doc.get_dictionary_mut(page)?.set("Annots", items);
    Ok(())
}

fn attachments(doc: &Document) -> Result<BTreeMap<String, Object>> {
    fn walk(
        doc: &Document,
        node: &Dictionary,
        out: &mut BTreeMap<String, Object>,
        depth: u8,
        budget: &mut usize,
    ) -> Result<()> {
        if depth > 32 || *budget == 0 {
            return Err("Invalid embedded-file name tree".into());
        }
        *budget -= 1;
        if node.has(b"Kids") {
            for kid in node.get_deref(b"Kids", doc)?.as_array()? {
                walk(doc, doc.dereference(kid)?.1.as_dict()?, out, depth + 1, budget)?;
            }
        }
        if node.has(b"Names") {
            let list = node.get_deref(b"Names", doc)?.as_array()?;
            if list.len() % 2 != 0 || list.len() / 2 > *budget {
                return Err("Invalid attachment list".into());
            }
            *budget -= list.len() / 2;
            for [name, file] in list.as_chunks::<2>().0 {
                let key = decode_text_string(doc.dereference(name)?.1)?;
                if out.insert(key, file.clone()).is_some() {
                    return Err("Duplicate attachment key".into());
                }
            }
        }
        Ok(())
    }
    let names = dict(doc, doc.catalog()?, b"Names")?;
    let mut out = BTreeMap::new();
    if names.has(b"EmbeddedFiles") {
        let mut remaining = 4096;
        walk(doc, names.get_deref(b"EmbeddedFiles", doc)?.as_dict()?, &mut out, 0, &mut remaining)?;
    }
    Ok(out)
}

/// Return untrusted bytes. The name is never interpreted as a file path.
pub fn extract_attachment(pdf: &[u8], name: &str, limits: &Limits) -> Result<Vec<u8>> {
    let doc = load(pdf, limits, false)?;
    let files = attachments(&doc)?;
    let spec = doc.dereference(files.get(name).ok_or("Attachment not found")?)?.1.as_dict()?;
    let files = spec.get_deref(b"EF", &doc)?.as_dict()?;
    let key = if files.has(b"UF") { b"UF".as_slice() } else { b"F".as_slice() };
    let file = files.get_deref(key, &doc)?.as_stream()?;
    Ok(file.decompressed_content_with_limit(limits.maximum_response_bytes)?)
}

fn attach(doc: &mut Document, updates: Vec<Attachment>) -> Result<()> {
    let mut files = attachments(doc)?;
    let mut names = dict(doc, doc.catalog()?, b"Names")?;
    for edit in updates {
        if edit.name.is_empty()
            || edit.name.len() > 255
            || edit.name.contains(['/', '\\'])
            || edit.name.chars().any(char::is_control)
            || matches!(edit.name.as_str(), "." | "..")
        {
            return Err("Expected a plain attachment name".into());
        }
        if let Some(previous) = files.get(&edit.name)
            && doc.catalog()?.has(b"AF")
            && doc.catalog()?.get_deref(b"AF", doc)?.as_array()?.contains(previous)
        {
            return Err("Cannot replace an associated file".into());
        }
        if edit.data.is_null() {
            files.remove(&edit.name).ok_or("Unknown attachment")?;
        } else {
            let bytes = STANDARD.decode(edit.data.as_str().ok_or("Missing attachment data")?)?;
            let mut stream = Stream::new(
                dictionary! {"Type"=>"EmbeddedFile","Params"=>dictionary!{"Size"=>bytes.len() as i64}},
                bytes,
            );
            stream.compress()?;
            let ef = doc.add_object(stream);
            let file=doc.add_object(dictionary!{"Type"=>"Filespec","F"=>text_string(&edit.name),"UF"=>text_string(&edit.name),"EF"=>dictionary!{"F"=>ef,"UF"=>ef}});
            files.insert(edit.name, Object::Reference(file));
        }
    }
    // PDF name tree keys sort by the encoded string bytes.
    let mut pairs = files.into_iter().map(|(k, v)| (text_string(&k), v)).collect::<Vec<_>>();
    pairs.sort_by(|a, b| a.0.as_str().unwrap_or_default().cmp(b.0.as_str().unwrap_or_default()));
    let list = pairs.into_iter().flat_map(|(key, value)| [key, value]).collect::<Vec<_>>();
    names.set("EmbeddedFiles", dictionary! {"Names"=>list});
    doc.catalog_mut()?.set("Names", names);
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bookmark {
    title: String,
    page: u32,
    #[serde(default)]
    children: Vec<Bookmark>,
}

fn outline(
    doc: &mut Document,
    pages: &BTreeMap<u32, ObjectId>,
    parent: ObjectId,
    entries: Vec<Bookmark>,
    depth: u8,
    budget: &mut usize,
) -> Result<i64> {
    if entries.is_empty() {
        return Ok(0);
    }
    if depth > 16 || entries.len() > *budget {
        return Err("Outline limit exceeded".into());
    }
    *budget -= entries.len();
    let ids: Vec<_> = entries.iter().map(|_| doc.new_object_id()).collect();
    let mut total = 0;
    for (i, item) in entries.into_iter().enumerate() {
        if item.title.trim().is_empty() {
            return Err("Empty bookmark title".into());
        }
        let target = *pages.get(&item.page).ok_or("Unknown bookmark page")?;
        let mut entry = dictionary! {"Parent"=>parent,"Title"=>text_string(&item.title),"Dest"=>vec![Object::Reference(target),"Fit".into()]};
        if i > 0 {
            entry.set("Prev", ids[i - 1]);
        }
        if let Some(next) = ids.get(i + 1) {
            entry.set("Next", *next);
        }
        doc.set_object(ids[i], entry);
        total += 1 + outline(doc, pages, ids[i], item.children, depth + 1, budget)?;
    }
    if let (Some(first), Some(last)) = (ids.first(), ids.last()) {
        let node = doc.get_dictionary_mut(parent)?;
        node.set("First", *first);
        node.set("Last", *last);
        node.set("Count", total);
    }
    Ok(total)
}

fn read_outline(
    doc: &Document,
    parent: &Dictionary,
    pages: &BTreeMap<ObjectId, u32>,
    depth: u8,
    budget: &mut usize,
) -> Result<Vec<Value>> {
    if !parent.has(b"First") {
        return Ok(Vec::new());
    }
    if depth > 16 {
        return Err("Outline nesting limit exceeded".into());
    }
    let mut link = parent.get(b"First").ok();
    let mut out = Vec::new();
    while let Some(item) = link {
        *budget = budget.checked_sub(1).ok_or("Outline limit exceeded")?;
        let node = doc.dereference(item)?.1.as_dict()?;
        let dest = node
            .get_deref(b"Dest", doc)
            .or_else(|_| node.get_deref(b"A", doc)?.as_dict()?.get_deref(b"D", doc));
        let page = dest
            .ok()
            .and_then(|d| d.as_array().ok())
            .and_then(|a| a.first())
            .and_then(|o| o.as_reference().ok())
            .and_then(|id| pages.get(&id));
        let title = decode_text_string(node.get_deref(b"Title", doc)?)?;
        let children = read_outline(doc, node, pages, depth + 1, budget)?;
        out.push(json!({"title":title,"page":page,"children":children}));
        link = node.get(b"Next").ok();
    }
    Ok(out)
}

fn list_images(
    doc: &Document,
    res: &Dictionary,
    path: &mut Vec<String>,
    images: &mut Vec<Value>,
    budget: &mut usize,
) -> Result<()> {
    if path.len() > 16 {
        return Err("Image nesting limit exceeded".into());
    }
    let Ok(value) = res.get_deref(b"XObject", doc) else { return Ok(()) };
    for (key, obj) in value.as_dict()?.iter() {
        *budget = budget.checked_sub(1).ok_or("Inspection budget exceeded")?;
        let stream = doc.dereference(obj)?.1.as_stream()?;
        match stream.dict.get(b"Subtype")?.as_name()? {
            b"Image" => {
                let mut image = json!({"name":std::str::from_utf8(key)?,"width":stream.dict.get_deref(b"Width",doc)?.as_i64()?,"height":stream.dict.get_deref(b"Height",doc)?.as_i64()?});
                if !path.is_empty() {
                    image["forms"] = json!(path);
                }
                images.push(image);
            }
            b"Form" => {
                if let Ok(child) = stream.dict.get_deref(b"Resources", doc) {
                    path.push(std::str::from_utf8(key)?.to_owned());
                    list_images(doc, child.as_dict()?, path, images, budget)?;
                    path.pop();
                }
            }
            _ => {}
        }
    }
    Ok(())
}

// Copy only the chosen chain of forms. Other uses of the original
// form or its resource dictionary remain untouched.
fn install_image(
    doc: &mut Document,
    res: &mut Dictionary,
    path: &[String],
    name: &str,
    id: ObjectId,
    budget: &mut usize,
) -> Result<()> {
    let mut objects = dict(doc, res, b"XObject")?;
    if let Some((key, rest)) = path.split_first() {
        let src = objects.get_deref(key.as_bytes(), doc)?.as_stream()?;
        if path.len() > 16 || src.dict.get(b"Subtype")?.as_name()? != b"Form" {
            return Err("Invalid form path".into());
        }
        *budget = budget.checked_sub(src.content.len()).ok_or("Form copy limit exceeded")?;
        let mut form = src.clone();
        let mut child = dict(doc, &form.dict, b"Resources")?;
        install_image(doc, &mut child, rest, name, id, budget)?;
        form.dict.set("Resources", child);
        objects.set(key.as_bytes(), doc.add_object(form));
    } else {
        if objects.get_deref(name.as_bytes(), doc)?.as_stream()?.dict.get(b"Subtype")?.as_name()?
            != b"Image"
        {
            return Err("Expected image resource".into());
        }
        objects.set(name.as_bytes(), id);
    }
    res.set("XObject", objects);
    Ok(())
}

fn optimize(doc: &mut Document) -> Result<()> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let programs: std::collections::BTreeSet<_> = doc
        .objects
        .values()
        .filter_map(|o| o.as_dict().ok())
        .filter(|d| d.get(b"Type").and_then(Object::as_name).ok() == Some(b"FontDescriptor"))
        .flat_map(|d| {
            [b"FontFile".as_slice(), b"FontFile2", b"FontFile3"]
                .into_iter()
                .filter_map(move |key| d.get(key).and_then(Object::as_reference).ok())
        })
        .collect();
    let mut seen = BTreeMap::new();
    let mut aliases = BTreeMap::new();
    for (&id, obj) in &mut doc.objects {
        let Object::Stream(s) = obj else { continue };
        if !s.dict.has(b"DecodeParms")
            && !s.dict.has(b"F")
            && s.allows_compression
            && !matches!(
                s.dict.get(b"Type").and_then(Object::as_name).ok(),
                Some(b"Metadata" | b"XRef" | b"ObjStm")
            )
        {
            s.compress()?;
        }
        if s.dict.has(b"StructParent") || s.dict.has(b"StructParents") || s.dict.has(b"OC") {
            continue;
        }
        if s.dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Image")
            && !programs.contains(&id)
        {
            continue;
        }
        let mut hash = DefaultHasher::new();
        s.content.hash(&mut hash);
        if let Some(&prev) = seen.get(&hash.finish()) {
            aliases.insert(id, prev);
        } else {
            seen.insert(hash.finish(), id);
        }
    }
    // Fingerprints narrow the candidates. Require byte and dictionary equality.
    aliases.retain(|id, prev| {
        // A parsed stream also records its original file offset. That offset
        // differs for duplicate resources and is not part of their content.
        matches!((&doc.objects[id], &doc.objects[prev]),
            (Object::Stream(a),Object::Stream(b)) if a.dict == b.dict && a.content == b.content)
    });
    if !aliases.is_empty() {
        doc.traverse_objects(|obj| {
            if let Object::Reference(id) = obj
                && let Some(prev) = aliases.get(id)
            {
                *id = *prev;
            }
        });
    }
    Ok(())
}

/// Describe resources by their page-local names and annotation indices.
pub fn inspect_pdf(pdf: &[u8], limits: &Limits) -> Result<Value> {
    let doc = load(pdf, limits, false)?;
    let mut metadata = json!({});
    let info = dict(&doc, &doc.trailer, b"Info")?;
    for (key, name) in INFO {
        if let Ok(v) = info.get_deref(name, &doc).and_then(decode_text_string) {
            metadata[key] = v.into()
        }
    }
    let mut pages = Vec::new();
    let mut text_budget = limits.maximum_response_bytes;
    let mut budget = limits.maximum_nodes;
    for page in doc.get_pages().into_values() {
        let mut images = Vec::new();
        let mut notes = Vec::new();
        list_images(&doc, &resources(&doc, page)?, &mut vec![], &mut images, &mut budget)?;
        for (index, obj) in annotations(&doc, page)?.iter().enumerate() {
            budget = budget.checked_sub(1).ok_or("Inspection budget exceeded")?;
            let a = doc.dereference(obj)?.1.as_dict()?;
            let subtype = a.get(b"Subtype")?.as_name()?;
            let rect = a.get_deref(b"Rect", &doc).and_then(Object::as_array).ok().and_then(|r| {
                r.iter().take(4).map(|v| v.as_float().ok()).collect::<Option<Vec<_>>>()
            });
            let url = a
                .get_deref(b"A", &doc)
                .and_then(Object::as_dict)
                .and_then(|a| a.get_deref(b"URI", &doc))
                .and_then(decode_text_string)
                .ok();
            let text = a.get_deref(b"Contents", &doc).and_then(decode_text_string).ok();
            let len = url.as_ref().map_or(0, String::len) + text.as_ref().map_or(0, String::len);
            text_budget = text_budget.checked_sub(len).ok_or("Inspection text budget exceeded")?;
            notes.push(json!({"index":index,"type":String::from_utf8_lossy(subtype),"rect":rect,"url":url,"text":text}));
        }
        pages.push(json!({"images":images,"annotations":notes}));
    }
    let catalog = doc.catalog()?;
    let bookmarks = if let Ok(root) = catalog.get_deref(b"Outlines", &doc) {
        let index = doc.get_pages().into_iter().map(|(k, v)| (v, k)).collect();
        read_outline(&doc, root.as_dict()?, &index, 0, &mut 1024)?
    } else {
        vec![]
    };
    let xmp = catalog
        .get_deref(b"Metadata", &doc)
        .ok()
        .and_then(|v| v.as_stream().ok())
        .and_then(|s| s.decompressed_content_with_limit(MIB).ok())
        .and_then(|v| String::from_utf8(v).ok());
    Ok(
        json!({"metadata":metadata,"pages":pages,"attachments":attachments(&doc)?.into_keys().collect::<Vec<_>>(),"bookmarks":bookmarks,"xmp":xmp}),
    )
}

/// Apply structural changes after any field and overlay operations. Incremental
/// output retains all original bytes, including previous versions of content.
pub fn edit_objects(
    original: &[u8],
    current: &[u8],
    changes: Value,
    limits: &Limits,
) -> Result<Vec<u8>> {
    let edits: Edits = serde_json::from_value(changes)?;
    let count = usize::from(edits.bookmarks.is_some())
        + usize::from(edits.xmp.is_some())
        + usize::from(edits.optimize)
        + edits.draw_text.len()
        + edits.replace_text.len()
        + edits.replace_images.len()
        + edits.annotations.len()
        + edits.attachments.len()
        + edits.metadata.len();
    if count > 256 || (count == 0 && original == current) {
        return Err("Expected 1 to 256 edits".into());
    }
    let mut doc = load(current, limits, true)?;
    let pages = doc.get_pages();
    let page = |n: u32| pages.get(&n).copied().ok_or("Unknown page");
    let mut budget = 8 * MIB;
    for edit in edits.replace_text {
        replace_text(&mut doc, page(edit.page)?, &edit, &mut budget)?;
    }
    let drawing = !edits.draw_text.is_empty();
    if drawing {
        if crate::overlay::archival_part(&doc).is_some() {
            return Err("Use embedded marks for PDF/A".into());
        }
        let mut groups = BTreeMap::<ObjectId, Vec<Label>>::new();
        for label in edits.draw_text {
            groups.entry(page(label.page)?).or_default().push(label);
        }
        for (id, labels) in groups {
            draw_labels(&mut doc, id, labels)?;
        }
    }
    let mut pixels = limits.maximum_pixels;
    let mut copies = 16 * MIB;
    for edit in edits.replace_images {
        replace_image(&mut doc, page(edit.page)?, &edit, &mut pixels, &mut copies)?;
    }
    for edit in edits.annotations {
        annotate(&mut doc, page(edit.page)?, &edit)?;
    }
    if !edits.attachments.is_empty() {
        attach(&mut doc, edits.attachments)?;
    }
    if !edits.metadata.is_empty() {
        let mut info = dict(&doc, &doc.trailer, b"Info")?;
        for (key, value) in edits.metadata {
            let (_, name) =
                INFO.iter().find(|(k, _)| *k == key).ok_or("Unsupported metadata key")?;
            if let Some(v) = value {
                info.set(*name, text_string(&v));
            } else {
                info.remove(name);
            }
        }
        let id = doc.add_object(info);
        doc.trailer.set("Info", id);
    }
    if let Some(items) = edits.bookmarks {
        if items.is_empty() {
            doc.catalog_mut()?.remove(b"Outlines");
        } else {
            let root = doc.add_object(dictionary! {"Type"=>"Outlines"});
            outline(&mut doc, &pages, root, items, 0, &mut 1024)?;
            doc.catalog_mut()?.set("Outlines", root);
        }
    }
    if let Some(xml) = edits.xmp {
        if crate::overlay::archival_part(&doc).is_some() || xml.len() > MIB {
            return Err("XMP requires non-archival PDF and at most 1 MiB".into());
        }
        if xml.is_empty() {
            doc.catalog_mut()?.remove(b"Metadata");
        } else {
            let parsed = roxmltree::Document::parse_with_options(
                &xml,
                roxmltree::ParsingOptions { nodes_limit: 50000, ..Default::default() },
            )?;
            if !parsed
                .descendants()
                .any(|n| n.has_tag_name(("http://www.w3.org/1999/02/22-rdf-syntax-ns#", "RDF")))
            {
                return Err("Expected XMP RDF".into());
            }
            let id = doc.add_object(Stream::new(
                dictionary! {"Type"=>"Metadata","Subtype"=>"XML"},
                xml.into_bytes(),
            ));
            doc.catalog_mut()?.set("Metadata", id);
        }
    }
    if edits.optimize {
        if edits.incremental || crate::overlay::archival_part(&doc).is_some() {
            return Err("Optimization requires a non-archival rewrite".into());
        }
        optimize(&mut doc)?;
    }
    if !edits.incremental {
        doc.prune_objects();
        if drawing || edits.optimize {
            let mut bytes = Vec::new();
            // drawText targets modern readers. PDF/A inputs are refused above.
            doc.save_modern(&mut bytes)?;
            if bytes.len() > limits.maximum_response_bytes {
                return Err("Output too large".into());
            }
            if edits.optimize && count == 1 && current.len() <= bytes.len() {
                return Ok(current.to_vec());
            }
            return Ok(bytes);
        }
        return Ok(acroform::save(doc, limits)?);
    }
    let prev = load(original, limits, true)?;
    if prev.xref_start == 0 {
        return Err("Incremental updates require a valid xref".into());
    }
    let mut revision = IncrementalDocument::create_from(original.to_vec(), prev);
    for (id, obj) in doc.objects {
        if revision.get_prev_documents().objects.get(&id) != Some(&obj) {
            revision.new_document.set_object(id, obj);
        }
    }
    revision.new_document.max_id = revision.new_document.max_id.max(doc.max_id);
    for name in [b"Info", b"Root"] {
        if let Ok(value) = doc.trailer.get(name) {
            revision.new_document.trailer.set(name.as_slice(), value.clone());
        }
    }
    let mut out = Vec::new();
    revision.save_to(&mut out)?;
    if out.len() > limits.maximum_response_bytes {
        return Err("Revision exceeds output limit".into());
    }
    Ok(out)
}
