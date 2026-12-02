//! Painting marks: each one a Form XObject drawn after the page's own content, isolated from
//! whatever graphics state that content leaves behind.

use std::collections::HashSet;
use std::fmt::Write;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use super::StampError;
use super::source::Page;

/// A Form XObject with BBox [0 0 width height] and its own Resources, in a y-up space.
pub(super) fn form(
    document: &mut Document,
    width: f32,
    height: f32,
    resources: Dictionary,
    content: Vec<u8>,
) -> ObjectId {
    document.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), width.into(), height.into()],
            "Resources" => resources,
        },
        content,
    ))
}

/// Appends `forms` to the page, each drawn with its own matrix, after isolating the existing
/// content.
pub(super) fn append(
    document: &mut Document,
    page: ObjectId,
    forms: &[(ObjectId, [f32; 6])],
) -> Result<(), StampError> {
    let (direct, inherited) =
        document.get_page_resources(page).map_err(|_| StampError::InvalidPdf)?;
    let mut resources = match (direct, inherited.first()) {
        (Some(direct), _) => direct.clone(),
        (_, Some(&id)) => document.get_dictionary(id).map_err(|_| StampError::InvalidPdf)?.clone(),
        _ => Dictionary::new(),
    };
    let mut xobjects = match resources.get(b"XObject") {
        Ok(value) => document
            .dereference(value)
            .and_then(|(_, value)| value.as_dict())
            .map_err(|_| StampError::InvalidPdf)?
            .clone(),
        Err(_) => Dictionary::new(),
    };
    let mut names: HashSet<Vec<u8>> = xobjects.iter().map(|(name, _)| name.clone()).collect();
    let mut next_name = 0;
    let mut suffix = String::from("\nQ\n/Artifact BMC\n");
    for &(form, matrix) in forms {
        let name = loop {
            next_name += 1;
            let name = format!("PressjetStamp{next_name}");
            if names.insert(name.clone().into_bytes()) {
                break name;
            }
        };
        xobjects.set(name.as_bytes(), form);
        suffix.push_str("q ");
        for value in matrix {
            push_number(&mut suffix, value);
        }
        let _ = writeln!(suffix, "cm /{name} Do Q");
    }
    suffix.push_str("EMC\n");
    resources.set("XObject", xobjects);
    let prefix = document.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    let suffix = document.add_object(Stream::new(Dictionary::new(), suffix.into_bytes()));
    let streams = std::iter::once(prefix)
        .chain(document.get_page_contents(page))
        .chain([suffix])
        .map(Object::Reference)
        .collect::<Vec<_>>();
    let page = document.get_dictionary_mut(page).map_err(|_| StampError::InvalidPdf)?;
    page.set("Resources", resources);
    page.set("Contents", streams);
    Ok(())
}

/// local (u, v) y-up inside a box at reader (x, y) of height h → page user space.
pub(super) fn placement(page: &Page, x: f32, y: f32, height: f32) -> [f32; 6] {
    multiply([1.0, 0.0, 0.0, -1.0, x, y + height], page.to_user)
}

/// The affine that applies `first`, then `then`, in PDF's `[a b c d e f]` order.
fn multiply(first: [f32; 6], then: [f32; 6]) -> [f32; 6] {
    let [a, b, c, d, e, f] = first;
    let [p, q, r, s, t, u] = then;
    [
        a * p + b * r,
        a * q + b * s,
        c * p + d * r,
        c * q + d * s,
        e * p + f * r + t,
        e * q + f * s + u,
    ]
}

/// Writes `value` and a space as a content-stream number: plain decimals, at most four places.
pub(super) fn push_number(out: &mut String, value: f32) {
    let rounded = (value * 10_000.0).round() / 10_000.0;
    let text = format!("{rounded:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    out.push_str(if text == "-0" { "0" } else { text });
    out.push(' ');
}
