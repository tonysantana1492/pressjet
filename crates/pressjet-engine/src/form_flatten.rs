//! Paint the selected widget appearances onto their pages and remove the form.

use lopdf::content::Operation;
use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::Limits;
use crate::acroform::{self, FormError, Result, optional, widget};
use crate::page_paint::{self, PaintError, Placement};

mod tags;

/// Flattens an unsigned AcroForm using the saved widget appearances.
/// Hidden widgets and widgets with neither a screen nor a print appearance are removed. Fails when a visible
/// widget has no usable normal appearance.
pub fn flatten_form(pdf: &[u8], limits: &Limits) -> Result<Vec<u8>> {
    flatten(pdf, limits, false)
}

pub(super) fn flatten_saved_form(pdf: &[u8], limits: &Limits) -> Result<Vec<u8>> {
    flatten(pdf, limits, true)
}

fn flatten(pdf: &[u8], limits: &Limits, require_saved_appearance: bool) -> Result<Vec<u8>> {
    let mut document = acroform::load(pdf, limits, true)?;
    let Some(form) = acroform::form(&document)? else {
        return if pdf.len() <= limits.maximum_response_bytes {
            Ok(pdf.to_vec())
        } else {
            Err(FormError::LimitExceeded)
        };
    };
    if require_saved_appearance
        && optional(&document, form, b"NeedAppearances")?
            .is_some_and(|flag| flag != &Object::Boolean(false))
    {
        return Err(FormError::UnsupportedForm);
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
    let placements = appearances
        .into_iter()
        .map(|paint| Placement {
            appearance: paint.appearance,
            matrix: paint.matrix,
            marked: paint.mark.map(|mark| {
                let properties = lopdf::dictionary! {"MCID" => mark.mcid};
                Operation::new(
                    "BDC",
                    vec![Object::Name(b"Form".to_vec()), Object::Dictionary(properties)],
                )
            }),
        })
        .collect();
    page_paint::paint_page(document, page, "PressjetWidget", 0, placements).map_err(|error| {
        match error {
            PaintError::Page | PaintError::Content => FormError::InvalidPdf,
            PaintError::Reference => FormError::InvalidForm,
            PaintError::Write => FormError::WriteFailed,
        }
    })
}
