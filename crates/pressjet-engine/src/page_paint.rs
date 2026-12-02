//! Painting form XObjects on top of a page's existing content.
//!
//! The page's own streams are wrapped in `q` … `Q`, so a coordinate change or colour they leave
//! set does not reach what is painted after them, and each XObject is drawn with its own matrix.
//! Content that restores more graphics states than it saved is not protected.

use std::collections::HashSet;

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

/// One XObject to draw: the form itself (a reference or an inline stream), the matrix that maps
/// its space onto the page, and the marked-content operator that opens it, if any. An opened
/// sequence is closed with `EMC` after the XObject.
pub(crate) struct Placement {
    pub appearance: Object,
    pub matrix: [f32; 6],
    pub marked: Option<Operation>,
}

/// Why a page could not be painted.
#[derive(Debug)]
pub(crate) enum PaintError {
    /// The page or its resources could not be read.
    Page,
    /// The page's XObject resources point at an object that does not exist.
    Reference,
    /// The new content could not be written.
    Write,
}

/// Draws `placements` in order over the content of `page`. The XObjects are named `prefix`
/// followed by a number that the page's resources do not use yet.
pub(crate) fn paint_page(
    document: &mut Document,
    page: ObjectId,
    prefix: &str,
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
    let mut operations = vec![Operation::new("Q", vec![])];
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
            Operation::new("cm", placement.matrix.into_iter().map(Object::Real).collect()),
            Operation::new("Do", vec![Object::Name(name)]),
            Operation::new("Q", vec![]),
        ]);
        if marked {
            operations.push(Operation::new("EMC", vec![]));
        }
    }
    resources.set("XObject", xobjects);
    let prefix = document.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    let contents = Content { operations }.encode().map_err(|_| PaintError::Write)?;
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

        paint_page(&mut document, page, "Mark", vec![placement]).unwrap();

        let resources =
            document.get_dictionary(page).unwrap().get(b"Resources").unwrap().as_dict().unwrap();
        let xobjects = resources.get(b"XObject").unwrap().as_dict().unwrap();

        assert_eq!(xobjects.get(b"Im0").unwrap(), &Object::Reference(image));
        assert!(xobjects.has(b"Mark1"));
    }
}
