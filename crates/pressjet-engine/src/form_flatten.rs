//! Paint the selected widget appearances onto their pages and remove the form.

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::HashSet;

use crate::Limits;
use crate::acroform::{self, FormError, Result, optional, widget};

mod tags;

/// Flattens an unsigned AcroForm using the saved widget appearances.
/// Hidden widgets and widgets with neither a screen nor a print appearance are removed. Fails when a visible
/// widget has no usable normal appearance.
pub fn flatten_form(pdf: &[u8], limits: &Limits) -> Result<Vec<u8>> {
    let mut document = acroform::load(pdf, limits, true)?;
    if acroform::form(&document)?.is_none() {
        return if pdf.len() <= limits.maximum_response_bytes {
            Ok(pdf.to_vec())
        } else {
            Err(FormError::LimitExceeded)
        };
    }
    let root = document
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(|_| FormError::InvalidPdf)?;
    let mut remaining = limits.maximum_nodes;
    let mut tags = tags::Tree::read(&document, &mut remaining)?;
    for page in document.get_pages().into_values() {
        flatten_page(&mut document, page, &mut remaining, tags.as_mut())?;
    }
    if let Some(tags) = tags {
        tags.write(&mut document)?;
    }
    document.get_dictionary_mut(root).map_err(|_| FormError::InvalidPdf)?.remove(b"AcroForm");
    document.prune_objects();
    acroform::save(document, limits)
}

fn flatten_page(
    document: &mut Document,
    page: ObjectId,
    remaining: &mut usize,
    mut tags: Option<&mut tags::Tree>,
) -> Result<()> {
    let dictionary = document.get_dictionary(page).map_err(|_| FormError::InvalidPdf)?;
    let Some(annotations) = optional(document, dictionary, b"Annots")? else { return Ok(()) };
    let annotations = annotations.as_array().map_err(|_| FormError::InvalidForm)?;
    *remaining = remaining.checked_sub(annotations.len()).ok_or(FormError::LimitExceeded)?;
    let mut kept = Vec::new();
    let mut appearances = Vec::new();
    for annotation in annotations {
        let (id, object) = document.dereference(annotation).map_err(|_| FormError::InvalidForm)?;
        let dictionary = object.as_dict().map_err(|_| FormError::InvalidForm)?;
        if widget(dictionary) {
            if let Some(mut appearance) = paint_widget(document, dictionary)? {
                if let Some(tree) = tags.as_deref_mut() {
                    let id = id.ok_or(FormError::UnsupportedForm)?;
                    appearance.mark = Some(tree.prepare(document, page, id, dictionary)?);
                }
                appearances.push(appearance);
            } else if tags.is_some() && dictionary.has(b"StructParent") {
                return Err(FormError::UnsupportedForm);
            }
        } else {
            kept.push(annotation.clone());
        }
    }
    if annotations.len() == kept.len() {
        return Ok(());
    }
    if let Some(tree) = tags {
        tree.apply(document, page, &appearances)?;
    }
    if !appearances.is_empty() {
        paint_page(document, page, appearances)?;
    }
    let dictionary = document.get_dictionary_mut(page).map_err(|_| FormError::InvalidPdf)?;
    if kept.is_empty() {
        dictionary.remove(b"Annots");
    } else {
        dictionary.set("Annots", kept);
    }
    Ok(())
}

struct Paint {
    appearance: Object,
    matrix: [f32; 6],
    mark: Option<tags::Mark>,
}

fn numbers<const N: usize>(value: Option<&Object>) -> Result<[f32; N]> {
    let array = value
        .and_then(|value| value.as_array().ok())
        .filter(|array| array.len() == N)
        .ok_or(FormError::UnsupportedForm)?;
    let mut numbers = [0.0; N];
    for (number, value) in numbers.iter_mut().zip(array) {
        *number = value
            .as_float()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or(FormError::UnsupportedForm)?;
    }
    Ok(numbers)
}

fn paint_widget(document: &Document, widget: &Dictionary) -> Result<Option<Paint>> {
    let flags =
        optional(document, widget, b"F")?.and_then(|value| value.as_i64().ok()).unwrap_or(0);
    if flags & (1 | 2) != 0 || (flags & 32 != 0 && flags & 4 == 0) {
        return Ok(None);
    }
    // Fixed-size and fixed-rotation annotations cannot be represented by static page content.
    if flags & (8 | 16) != 0 {
        return Err(FormError::UnsupportedForm);
    }
    let [left, bottom, right, top] = numbers(optional(document, widget, b"Rect")?)?;
    if right == left || top == bottom {
        return Ok(None);
    }
    let ap = optional(document, widget, b"AP")?
        .and_then(|value| value.as_dict().ok())
        .ok_or(FormError::UnsupportedForm)?;
    let normal = ap.get(b"N").map_err(|_| FormError::UnsupportedForm)?;
    let normal = match document.dereference(normal).map_err(|_| FormError::InvalidForm)?.1 {
        Object::Dictionary(states) => {
            let state = optional(document, widget, b"AS")?
                .and_then(|value| value.as_name().ok())
                .ok_or(FormError::UnsupportedForm)?;
            states.get(state).map_err(|_| FormError::UnsupportedForm)?
        }
        Object::Stream(_) => normal,
        _ => return Err(FormError::UnsupportedForm),
    };
    let (id, appearance) = document.dereference(normal).map_err(|_| FormError::InvalidForm)?;
    let appearance = appearance.as_stream().map_err(|_| FormError::UnsupportedForm)?;
    let [x0, y0, x1, y1] = numbers(optional(document, &appearance.dict, b"BBox")?)?;
    let [a, b, c, d, e, f] = match optional(document, &appearance.dict, b"Matrix")? {
        Some(value) => numbers(Some(value))?,
        None => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    };
    let [mut min_x, mut min_y, mut max_x, mut max_y] =
        [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    for (x, y) in [(x0, y0), (x0, y1), (x1, y0), (x1, y1)] {
        let (x, y) = (a * x + c * y + e, b * x + d * y + f);
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    let sx = (right - left).abs() / (max_x - min_x);
    let sy = (top - bottom).abs() / (max_y - min_y);
    let matrix = [sx, 0.0, 0.0, sy, left.min(right) - min_x * sx, bottom.min(top) - min_y * sy];
    if !matrix.into_iter().all(f32::is_finite) || sx <= 0.0 || sy <= 0.0 {
        return Err(FormError::UnsupportedForm);
    }
    let appearance =
        id.map(Object::Reference).unwrap_or_else(|| Object::Stream(appearance.clone()));
    Ok(Some(Paint { appearance, matrix, mark: None }))
}

fn paint_page(document: &mut Document, page: ObjectId, appearances: Vec<Paint>) -> Result<()> {
    let (direct, indirect) =
        document.get_page_resources(page).map_err(|_| FormError::InvalidPdf)?;
    let mut resources = match (direct, indirect.first()) {
        (Some(direct), _) => direct.clone(),
        (_, Some(&id)) => document.get_dictionary(id).map_err(|_| FormError::InvalidPdf)?.clone(),
        _ => Dictionary::new(),
    };
    let mut xobjects = optional(document, &resources, b"XObject")?
        .map(|object| object.as_dict().cloned())
        .transpose()
        .map_err(|_| FormError::InvalidPdf)?
        .unwrap_or_default();
    let mut operations = vec![Operation::new("Q", vec![])];
    let mut names: HashSet<Vec<u8>> = xobjects.iter().map(|(name, _)| name.clone()).collect();
    let mut next_name = 0;
    for paint in appearances {
        let name = loop {
            next_name += 1;
            let name = format!("PressjetWidget{next_name}").into_bytes();
            if names.insert(name.clone()) {
                break name;
            }
        };
        let appearance = match paint.appearance {
            Object::Reference(id) => id,
            stream => document.add_object(stream),
        };
        xobjects.set(name.clone(), appearance);
        if let Some(mark) = &paint.mark {
            let properties = lopdf::dictionary! {"MCID" => mark.mcid};
            operations.push(Operation::new(
                "BDC",
                vec![Object::Name(b"Form".to_vec()), Object::Dictionary(properties)],
            ));
        }
        operations.extend([
            Operation::new("q", vec![]),
            Operation::new("cm", paint.matrix.into_iter().map(Object::Real).collect()),
            Operation::new("Do", vec![Object::Name(name)]),
            Operation::new("Q", vec![]),
        ]);
        if paint.mark.is_some() {
            operations.push(Operation::new("EMC", vec![]));
        }
    }
    resources.set("XObject", xobjects);
    let prefix = document.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    let contents = Content { operations }.encode().map_err(|_| FormError::WriteFailed)?;
    let suffix = document.add_object(Stream::new(Dictionary::new(), contents));
    let streams = std::iter::once(prefix)
        .chain(document.get_page_contents(page))
        .chain([suffix])
        .map(Object::Reference)
        .collect::<Vec<_>>();
    let page = document.get_dictionary_mut(page).map_err(|_| FormError::InvalidPdf)?;
    page.set("Resources", resources);
    page.set("Contents", streams);
    Ok(())
}
