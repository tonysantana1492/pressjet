//! Writes changed text back into the content streams it came from. Only the text objects that
//! change are rewritten; every other byte of the page stays as it was.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use super::flow::{Change, Mark, Placed};
use super::scene::{Matrix, Scene, Show, ShowKind, apply, decimal, invert};
use super::substitute::Substitutes;

const FAILED: &str = "The edited page could not be written";
/// A wider jump than this, in thousandths of the font size, starts a new text position.
const LONGEST_JUMP: f64 = 5000.0;

/// What takes the place of one glyph.
struct Drawn {
    x: f64,
    y: f64,
    code: u32,
    substitute: Option<usize>,
    advance: f64,
}

/// One page's edited streams, ready to be stored.
pub(super) struct Rewritten {
    streams: BTreeMap<usize, Vec<u8>>,
    /// For each stream, the resources to add: kind, name and object.
    resources: BTreeMap<usize, Vec<(&'static str, String, ObjectId)>>,
    /// Changed forms from the innermost: their stream, object and the stream that draws them.
    forms: Vec<(usize, ObjectId, usize)>,
    /// The marked content whose stated text no longer holds, by the stream it is in.
    pub stale: BTreeSet<(usize, i64)>,
}

fn hexadecimal(bytes: &[u8]) -> String {
    let digits: String = bytes.iter().map(|byte| format!("{byte:02X}")).collect();
    format!("<{digits}>")
}

fn position(matrix: &Matrix) -> Result<String, String> {
    if !matrix.iter().all(|value| value.is_finite()) {
        return Err(FAILED.into());
    }
    let numbers: Vec<String> = matrix.iter().map(|value| decimal(*value)).collect();
    Ok(format!("{} Tm", numbers.join(" ")))
}

/// A resource name the stream does not use yet.
fn free_name(
    document: &Document,
    scene: &Scene,
    stream: usize,
    kind: &str,
    prefix: &str,
    number: usize,
) -> String {
    let list = scene.streams[stream]
        .resources
        .and_then(|resources| resources.get_deref(kind.as_bytes(), document).ok())
        .and_then(|list| list.as_dict().ok());
    let mut name = format!("{prefix}{number}");
    while list.is_some_and(|list| list.has(name.as_bytes())) {
        name.push('x');
    }
    name
}

struct Writer<'a, 'd> {
    document: &'d Document,
    scene: &'a Scene<'d>,
}

impl Writer<'_, '_> {
    /// The text matrix that puts a glyph's origin at a place of the page.
    fn matrix(&self, show: &Show, x: f64, y: f64) -> Result<Matrix, String> {
        let page = invert(&show.page).ok_or(FAILED)?;
        let point = (show.along.0 * x + show.up.0 * y, show.along.1 * x + show.up.1 * y);
        let (x, y) = apply(&page, point.0, point.1);
        let [a, b, c, d, _, _] = show.start;
        Ok([a, b, c, d, x - show.rise * c, y - show.rise * d])
    }

    /// The operators that show the text of a changed show.
    fn text(&self, show: &Show, drawn: &[Drawn]) -> Result<String, String> {
        let font = &self.scene.fonts[show.font];
        let mut text = String::new();
        let mut current: Option<usize> = None;
        let mut pen: Option<(f64, f64)> = None;
        let mut open = false;
        let unit = show.size * show.stretch * show.scale.0 / 1000.0;

        for glyph in drawn {
            let jump = pen
                .filter(|(_, y)| (y - glyph.y).abs() < 1e-3 * show.height())
                .map(|(x, _)| (x - glyph.x) / unit)
                .filter(|jump| jump.abs() < LONGEST_JUMP);
            if glyph.substitute != current || jump.is_none() || !open {
                if open {
                    text.push_str("]TJ\n");
                }
                if glyph.substitute != current {
                    self.select(show, glyph.substitute, &mut text)?;
                    current = glyph.substitute;
                }
                text.push_str(&position(&self.matrix(show, glyph.x, glyph.y)?)?);
                text.push_str("\n[");
                open = true;
            } else if let Some(jump) = jump.filter(|jump| jump.abs() >= 0.05) {
                text.push_str(&format!("{jump:.2}"));
            }
            let bytes = match glyph.substitute {
                Some(_) => (glyph.code as u16).to_be_bytes().to_vec(),
                None => font.bytes(glyph.code),
            };
            // One string for glyphs that follow each other.
            let written = hexadecimal(&bytes);
            if text.ends_with('>') {
                text.pop();
                text.push_str(&written[1..]);
            } else {
                text.push_str(&written);
            }
            pen = Some((glyph.x + glyph.advance, glyph.y));
        }
        if open {
            text.push_str("]TJ\n");
        }
        if current.is_some() {
            self.select(show, None, &mut text)?;
        }
        Ok(text)
    }

    fn select(
        &self,
        show: &Show,
        substitute: Option<usize>,
        text: &mut String,
    ) -> Result<(), String> {
        let name = match substitute {
            Some(number) => {
                free_name(self.document, self.scene, show.stream, "Font", "PJText", number)
            }
            None => escaped(show.font_name.as_deref().ok_or(FAILED)?),
        };
        text.push_str(&format!("/{name} {} Tf\n", decimal(show.size)));
        Ok(())
    }
}

/// A name as a content stream writes it.
fn escaped(name: &[u8]) -> String {
    let mut text = String::new();
    for byte in name {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b'+' | b'*') {
            text.push(char::from(*byte));
        } else {
            text.push_str(&format!("#{byte:02X}"));
        }
    }
    text
}

/// Works out the new content of every stream the changes touch.
pub(super) fn rewrite(
    document: &Document,
    scene: &Scene,
    substitutes: &Substitutes,
    twins: &HashMap<usize, Vec<usize>>,
    changes: &[Change],
) -> Result<Rewritten, String> {
    let writer = Writer { document, scene };
    let mut slots: HashMap<usize, Vec<Drawn>> = HashMap::new();
    for change in changes {
        for glyph in &change.touched {
            slots.entry(*glyph).or_default();
            for twin in twins.get(glyph).into_iter().flatten() {
                slots.entry(*twin).or_default();
            }
        }
        for Placed { mark, x, y } in &change.placed {
            let host = match mark {
                Mark::Glyph(glyph) | Mark::New { host: glyph, .. } => *glyph,
            };
            let first = &scene.glyphs[host];
            for index in std::iter::once(&host).chain(twins.get(&host).into_iter().flatten()) {
                let glyph = &scene.glyphs[*index];
                let (code, substitute, advance) = match mark {
                    Mark::Glyph(_) => (glyph.code, None, glyph.advance),
                    Mark::New { code, substitute, advance, .. } => (*code, *substitute, *advance),
                };
                slots.entry(*index).or_insert_with(|| {
                    vec![Drawn {
                        x: glyph.x,
                        y: glyph.y,
                        code: glyph.code,
                        substitute: None,
                        advance: glyph.advance,
                    }]
                });
                slots.entry(*index).or_default().push(Drawn {
                    x: x + glyph.x - first.x,
                    y: y + glyph.y - first.y,
                    code,
                    substitute,
                    advance,
                });
            }
        }
    }

    let shows: BTreeSet<usize> = slots.keys().map(|glyph| scene.glyphs[*glyph].show).collect();
    let objects: BTreeSet<usize> = shows.iter().map(|show| scene.shows[*show].object).collect();
    let mut edits: BTreeMap<usize, Vec<(Range<usize>, String)>> = BTreeMap::new();
    let mut resources: BTreeMap<usize, Vec<(&'static str, String, ObjectId)>> = BTreeMap::new();
    let mut marks = BTreeSet::new();

    for object in objects {
        let object = &scene.objects[object];
        if object.lost {
            return Err("This text is mixed with text in a font that cannot be measured".into());
        }
        let Some(first) = object.shows.first() else { continue };
        let list = edits.entry(scene.shows[*first].stream).or_default();
        list.extend(object.moves.iter().cloned());
        for index in &object.shows {
            let show = &scene.shows[*index];
            let mut text = String::new();
            if show.kind == ShowKind::Spaced {
                text.push_str(&format!(
                    "{} Tw {} Tc ",
                    decimal(show.word_space),
                    decimal(show.char_space)
                ));
            }
            if !shows.contains(index) {
                text.push_str(&position(&show.start)?);
                if show.kind == ShowKind::Plain {
                    // Its own operator follows untouched.
                    list.push((show.range.start..show.range.start, text));
                } else {
                    text.push_str(&format!(" {} Tj", hexadecimal(&show.plain)));
                    list.push((show.range.clone(), text));
                }
                continue;
            }
            let mut drawn = Vec::new();
            for glyph in show.glyphs.clone() {
                match slots.remove(&glyph) {
                    Some(list) => drawn.extend(list),
                    None => {
                        let glyph = &scene.glyphs[glyph];
                        drawn.push(Drawn {
                            x: glyph.x,
                            y: glyph.y,
                            code: glyph.code,
                            substitute: None,
                            advance: glyph.advance,
                        });
                    }
                }
            }
            text.push_str(&writer.text(show, &drawn)?);
            for number in drawn.iter().filter_map(|glyph| glyph.substitute) {
                let name = free_name(document, scene, show.stream, "Font", "PJText", number);
                let object = substitutes.list[number].object;
                let added = resources.entry(show.stream).or_default();
                if !added.iter().any(|(_, known, _)| *known == name) {
                    added.push(("Font", name, object));
                }
            }
            list.push((show.range.clone(), text));

            let mut mark = show.mark;
            while let Some(index) = mark {
                marks.insert(index);
                mark = scene.marks[index].parent;
            }
        }
    }

    // What a tagged PDF says this text reads is no longer true.
    let mut stale = BTreeSet::new();
    for mark in marks.into_iter().map(|index| &scene.marks[index]) {
        if let Some(id) = mark.id {
            stale.insert((mark.stream, id));
        }
        if mark.replaces_text {
            let tag = escaped(&mark.tag);
            let text = match mark.id {
                Some(id) => format!("/{tag} <</MCID {id}>> BDC"),
                None => format!("/{tag} BMC"),
            };
            edits.entry(mark.stream).or_default().push((mark.range.clone(), text));
        }
    }

    // A changed form is stored again under a new name, so whatever else draws it does not change:
    // the stream that draws it changes too, up to the page.
    let mut forms = Vec::new();
    let mut streams = BTreeMap::new();
    while let Some((index, mut list)) = edits.pop_last() {
        let stream = &scene.streams[index];
        list.sort_by_key(|(range, _)| (range.start, range.end));
        let mut content = Vec::with_capacity(stream.content.len() + 256);
        let mut at = 0;
        for (range, text) in list {
            content.extend_from_slice(stream.content.get(at..range.start).ok_or(FAILED)?);
            if !text.is_empty() {
                content.push(b'\n');
                content.extend_from_slice(text.as_bytes());
                content.push(b'\n');
            }
            at = range.end;
        }
        content.extend_from_slice(&stream.content[at..]);
        streams.insert(index, content);
        if let Some(form) = &stream.form {
            forms.push((index, form.id, form.parent));
            let name = free_name(document, scene, form.parent, "XObject", "PJForm", index);
            edits.entry(form.parent).or_default().push((form.call.clone(), format!("/{name} Do")));
        }
    }
    Ok(Rewritten { streams, resources, forms, stale })
}

fn with_resources(
    document: &Document,
    resources: Option<&Dictionary>,
    added: &[(&'static str, String, ObjectId)],
) -> Dictionary {
    let mut all = resources.cloned().unwrap_or_default();
    for (kind, name, object) in added {
        let mut list = all
            .get_deref(kind.as_bytes(), document)
            .ok()
            .and_then(|list| list.as_dict().ok())
            .cloned()
            .unwrap_or_default();
        list.set(name.as_str(), *object);
        all.set(*kind, list);
    }
    all
}

/// The parts of a rewritten page that no longer borrow the document it came from.
pub(super) struct Stored {
    page: Option<(Vec<u8>, Dictionary)>,
    forms: Vec<(ObjectId, Stream)>,
}

impl Rewritten {
    /// Prepares the new streams; `next` numbers their objects.
    pub fn store(
        mut self,
        document: &Document,
        scene: &Scene,
        next: &mut dyn FnMut() -> ObjectId,
    ) -> Result<Stored, String> {
        let mut forms = Vec::new();
        for (index, old, parent) in std::mem::take(&mut self.forms) {
            let content = self.streams.remove(&index).ok_or(FAILED)?;
            let stream = &scene.streams[index];
            let mut dictionary = document
                .get_object(old)
                .and_then(Object::as_stream)
                .map_err(|_| FAILED)?
                .dict
                .clone();
            for key in ["Filter", "DecodeParms", "Length", "DL", "PieceInfo", "LastModified"] {
                dictionary.remove(key.as_bytes());
            }
            let added = self.resources.remove(&index).unwrap_or_default();
            dictionary.set("Resources", with_resources(document, stream.resources, &added));
            let mut form = Stream::new(dictionary, content);
            form.compress().map_err(|_| FAILED)?;
            let id = next();
            forms.push((id, form));
            let name = free_name(document, scene, parent, "XObject", "PJForm", index);
            self.resources.entry(parent).or_default().push(("XObject", name, id));
        }
        let page = self.streams.remove(&0).map(|content| {
            let added = self.resources.remove(&0).unwrap_or_default();
            (content, with_resources(document, scene.streams[0].resources, &added))
        });
        Ok(Stored { page, forms })
    }
}

impl Stored {
    pub fn write(self, document: &mut Document, page: ObjectId) -> Result<(), String> {
        for (id, form) in self.forms {
            document.set_object(id, form);
        }
        if let Some((content, resources)) = self.page {
            let mut stream = Stream::new(Dictionary::new(), content);
            stream.compress().map_err(|_| FAILED)?;
            let content = document.add_object(stream);
            let page = document.get_dictionary_mut(page).map_err(|_| FAILED)?;
            page.set("Contents", content);
            page.set("Resources", resources);
            // Both may still show the text that was replaced.
            page.remove(b"Thumb");
            page.remove(b"PieceInfo");
        }
        Ok(())
    }
}

/// The value of `key` in a number tree.
fn number_tree<'d>(
    document: &'d Document,
    node: &'d Dictionary,
    key: i64,
    depth: usize,
) -> Option<&'d Object> {
    if depth > 32 {
        return None;
    }
    if let Ok(list) = node.get_deref(b"Nums", document).and_then(Object::as_array) {
        return list
            .as_chunks::<2>()
            .0
            .iter()
            .find(|pair| pair[0].as_i64().ok() == Some(key))
            .and_then(|pair| Some(document.dereference(&pair[1]).ok()?.1));
    }
    let kids = node.get_deref(b"Kids", document).ok()?.as_array().ok()?;
    kids.iter().find_map(|kid| {
        let kid = document.dereference(kid).ok()?.1.as_dict().ok()?;
        if let Ok([low, high]) =
            kid.get_deref(b"Limits", document).and_then(Object::as_array).map(Vec::as_slice)
            && !(low.as_i64().ok()?..=high.as_i64().ok()?).contains(&key)
        {
            return None;
        }
        number_tree(document, kid, key, depth + 1)
    })
}

/// The structure elements over changed marked content that state its text in other words.
pub(super) fn stale_elements(
    document: &Document,
    scene: &Scene,
    page: ObjectId,
    stale: &BTreeSet<(usize, i64)>,
) -> BTreeSet<ObjectId> {
    let mut found = BTreeSet::new();
    let tree = document
        .catalog()
        .and_then(|catalog| catalog.get_deref(b"StructTreeRoot", document))
        .and_then(Object::as_dict)
        .and_then(|root| root.get_deref(b"ParentTree", document))
        .and_then(Object::as_dict);
    let Ok(tree) = tree else { return found };
    for (stream, id) in stale {
        let own = scene.streams[*stream]
            .form
            .as_ref()
            .and_then(|form| document.get_object(form.id).ok()?.as_stream().ok())
            .map(|form| &form.dict)
            .filter(|form| form.has(b"StructParents"))
            .or_else(|| document.get_dictionary(page).ok());
        let mut element = own
            .and_then(|own| own.get(b"StructParents").ok()?.as_i64().ok())
            .and_then(|key| number_tree(document, tree, key, 0)?.as_array().ok())
            .and_then(|parents| parents.get(usize::try_from(*id).ok()?)?.as_reference().ok());
        for _ in 0..64 {
            let Some(current) = element else { break };
            let Ok(dictionary) = document.get_dictionary(current) else { break };
            if dictionary.has(b"ActualText") {
                found.insert(current);
            }
            element = dictionary.get(b"P").and_then(Object::as_reference).ok();
        }
    }
    found
}
