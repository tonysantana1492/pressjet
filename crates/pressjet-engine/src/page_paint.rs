//! Painting form XObjects on top of a page's existing content.
//!
//! The page's own streams are wrapped in `q` … `Q`, so a coordinate change or colour they leave
//! set does not reach what is painted after them, and each XObject is drawn with its own matrix.
//! Callers can check for unmatched restores and close any saves left open by the page.

use std::collections::HashSet;

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

/// The most operators read from one page's content while looking for saves it leaves open.
pub(crate) const MAX_CONTENT_OPERATORS: usize = 1_000_000;
/// The most decoded bytes read from one page's content for the same reason.
const MAX_CONTENT_BYTES: usize = 32 << 20;
/// Appended after the page's content: lopdf's parser stops quietly at a token it cannot read,
/// so the content was read to its end only when this operator comes out last.
const END_OF_CONTENT: &str = "PressjetEndOfContent";

/// How many `q` the page's content leaves without their `Q`, its streams read joined as a viewer
/// reads them. A `Q` with nothing of the page's to restore is refused: a viewer ignores it on the
/// bare page, but inside the wrapper's `q` it would restore that save and the page would draw
/// differently from its preview.
pub(crate) fn open_saves(document: &Document, page: ObjectId) -> Result<usize, PaintError> {
    checked_content(document, page, MAX_CONTENT_BYTES).map(|(_, depth)| depth)
}

/// Collect the bytes once when the caller will also rewrite the content stream.
pub(crate) fn checked_content(
    document: &Document,
    page: ObjectId,
    limit: usize,
) -> Result<(Vec<u8>, usize), PaintError> {
    let mut content = Vec::new();
    for id in document.get_page_contents(page) {
        let Ok(stream) = document.get_object(id).and_then(Object::as_stream) else { continue };
        let remaining = limit.checked_sub(content.len()).ok_or(PaintError::Content)?;
        let data =
            stream.decompressed_content_with_limit(remaining).map_err(|_| PaintError::Content)?;
        content.extend(data);
        content.push(b'\n');
    }
    let end = content.len();
    content.extend_from_slice(END_OF_CONTENT.as_bytes());
    content.push(b'\n');
    let mut depth = 0usize;
    let mut last = None;
    for (count, operation) in Content::decode_iter(&content).enumerate() {
        if count > MAX_CONTENT_OPERATORS {
            return Err(PaintError::Content);
        }
        let operation = operation.map_err(|_| PaintError::Content)?;
        match operation.operator.as_str() {
            "q" => depth += 1,
            "Q" => depth = depth.checked_sub(1).ok_or(PaintError::Content)?,
            _ => {}
        }
        last = Some(operation.operator);
    }
    if last.as_deref() != Some(END_OF_CONTENT) {
        return Err(PaintError::Content);
    }
    content.truncate(end);
    Ok((content, depth))
}

/// One XObject to draw: the form itself (a reference or an inline stream), the matrix that maps
/// its space onto the page, and the marked-content operator that opens it, if any. An opened
/// sequence is closed with `EMC` after the XObject.
pub(crate) struct Placement {
    pub appearance: Object,
    pub matrix: [f32; 6],
    pub marked: Option<Operation>,
}

impl Placement {
    pub(crate) fn artifact(form: ObjectId, matrix: [f32; 6]) -> Self {
        Self {
            appearance: Object::Reference(form),
            matrix,
            marked: Some(Operation::new("BMC", vec![Object::Name(b"Artifact".to_vec())])),
        }
    }
}

/// Why a page could not be painted.
#[derive(Debug)]
pub(crate) enum PaintError {
    /// The page or its resources could not be read.
    Page,
    /// The page's XObject resources point at an object that does not exist.
    Reference,
    /// The source content cannot be wrapped safely.
    Content,
    /// The new content could not be written.
    Write,
}

/// Draws `placements` in order over the content of `page`. The XObjects are named `prefix`
/// followed by a number that the page's resources do not use yet.
pub(crate) fn paint_page(
    document: &mut Document,
    page: ObjectId,
    prefix: &str,
    open_saves: usize,
    placements: Vec<Placement>,
) -> Result<(), PaintError> {
    let (direct, indirect) = document.get_page_resources(page).map_err(|_| PaintError::Page)?;
    let mut resources = match (direct, indirect.first()) {
        (Some(direct), _) => direct.clone(),
        (_, Some(&id)) => document.get_dictionary(id).map_err(|_| PaintError::Page)?.clone(),
        _ => Dictionary::new(),
    };
    let mut xobjects = match resources.get(b"XObject") {
        Ok(value) => document
            .dereference(value)
            .map_err(|_| PaintError::Reference)?
            .1
            .as_dict()
            .map_err(|_| PaintError::Page)?
            .clone(),
        Err(_) => Dictionary::new(),
    };
    let mut operations = vec![Operation::new("Q", vec![]); open_saves + 1];
    let mut names: HashSet<Vec<u8>> = xobjects.iter().map(|(name, _)| name.clone()).collect();
    let mut next_name = 0;
    for placement in placements {
        let name = loop {
            next_name += 1;
            let name = format!("{prefix}{next_name}").into_bytes();
            if names.insert(name.clone()) {
                break name;
            }
        };
        let appearance = match placement.appearance {
            Object::Reference(id) => id,
            stream => document.add_object(stream),
        };
        xobjects.set(name.clone(), appearance);
        let marked = placement.marked.is_some();
        operations.extend(placement.marked);
        operations.extend([
            Operation::new("q", vec![]),
            Operation::new("cm", placement.matrix.into_iter().map(Object::from).collect()),
            Operation::new("Do", vec![Object::Name(name)]),
            Operation::new("Q", vec![]),
        ]);
        if marked {
            operations.push(Operation::new("EMC", vec![]));
        }
    }
    resources.set("XObject", xobjects);
    let prefix = document.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    let operations = Content { operations }.encode().map_err(|_| PaintError::Write)?;
    // Separate the operators from the preceding stream even if it ends without whitespace.
    let mut contents = Vec::with_capacity(operations.len() + 2);
    contents.push(b'\n');
    contents.extend(operations);
    contents.push(b'\n');
    let suffix = document.add_object(Stream::new(Dictionary::new(), contents));
    let streams = std::iter::once(prefix)
        .chain(document.get_page_contents(page))
        .chain([suffix])
        .map(Object::Reference)
        .collect::<Vec<_>>();
    let page = document.get_dictionary_mut(page).map_err(|_| PaintError::Page)?;
    page.set("Resources", resources);
    page.set("Contents", streams);
    Ok(())
}

#[cfg(test)]
mod tests {
    use lopdf::{Document, Object, Stream, dictionary};

    use super::{Placement, paint_page};

    #[test]
    fn keeps_the_resources_a_page_inherits_inline() {
        let mut document = Document::with_version("1.7");
        let pages = document.new_object_id();
        let image = document.add_object(Stream::new(dictionary! {}, Vec::new()));
        let contents = document.add_object(Stream::new(dictionary! {}, b"/Im0 Do".to_vec()));
        let page = document.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages, "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
            "Contents" => contents,
        });
        document.objects.insert(
            pages,
            Object::Dictionary(dictionary! {
                "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1,
                "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => image } },
            }),
        );
        let form = Object::Stream(Stream::new(
            dictionary! { "Type" => "XObject", "Subtype" => "Form" },
            Vec::new(),
        ));
        let placement =
            Placement { appearance: form, matrix: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], marked: None };

        paint_page(&mut document, page, "Mark", 0, vec![placement]).unwrap();

        let resources =
            document.get_dictionary(page).unwrap().get(b"Resources").unwrap().as_dict().unwrap();
        let xobjects = resources.get(b"XObject").unwrap().as_dict().unwrap();

        assert_eq!(xobjects.get(b"Im0").unwrap(), &Object::Reference(image));
        assert!(xobjects.has(b"Mark1"));
    }
}
