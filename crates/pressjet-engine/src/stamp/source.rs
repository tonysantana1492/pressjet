//! Opening a PDF for stamping: the refusals and the geometry of every page.

use std::sync::Arc;

use hayro::hayro_interpret::TransformExt;
use hayro::hayro_syntax::Pdf;
use lopdf::{Document, Object, ObjectId};

use super::{MAX_STAMP_PDF_BYTES, StampError};
use crate::limits::Limits;

const MIN_PAGE_SIDE: f64 = 1.0;
const MAX_PAGE_SIDE: f64 = 14_400.0;

/// One page as `rasterize` shows it.
pub(super) struct Page {
    pub id: ObjectId,
    /// The displayed width and height in points.
    pub width: f32,
    pub height: f32,
    /// Maps displayed space (points from the top-left) back to the page's user space, as the
    /// affine `[a, b, c, d, e, f]`. `UserUnit` is not applied, because `rasterize` ignores it.
    pub to_user: [f32; 6],
}

pub(super) struct Source {
    pub document: Document,
    pub pages: Vec<Page>,
}

pub(super) fn load(pdf: &[u8], limits: &Limits) -> Result<Source, StampError> {
    if pdf.len() > MAX_STAMP_PDF_BYTES {
        return Err(StampError::LimitExceeded);
    }
    let document = crate::merge::load(pdf).map_err(|_| StampError::InvalidPdf)?;
    // lopdf decrypts a file whose user password is empty and drops `Encrypt` from the trailer,
    // so the state it keeps is the only trace; rewriting would store the plaintext.
    if document.encryption_state.is_some() || document.trailer.has(b"Encrypt") {
        return Err(StampError::InvalidPdf);
    }
    if document.xref_recovery.is_some() {
        return Err(StampError::InvalidPdf);
    }
    if crate::pdf_signature::protected_by_signature(&document) {
        return Err(StampError::SignedPdf);
    }
    if has_form(&document)? {
        return Err(StampError::FormFields);
    }
    let ids: Vec<ObjectId> = document.get_pages().into_values().collect();
    if ids.is_empty() {
        return Err(StampError::InvalidPdf);
    }
    if ids.len() > limits.maximum_pages {
        return Err(StampError::LimitExceeded);
    }
    let hayro = Pdf::new(Arc::new(pdf.to_vec())).map_err(|_| StampError::InvalidPdf)?;
    if hayro.pages().len() != ids.len() {
        return Err(StampError::InvalidPdf);
    }
    let pages = hayro
        .pages()
        .iter()
        .zip(ids)
        .map(|(page, id)| {
            if !page.raw().obj_id().is_some_and(|object| {
                (object.obj_number, object.gen_number) == (id.0, i32::from(id.1))
            }) {
                return Err(StampError::InvalidPdf);
            }
            let (width, height) = page.render_dimensions();
            let (width, height) = (f64::from(width), f64::from(height));
            if !(MIN_PAGE_SIDE..=MAX_PAGE_SIDE).contains(&width)
                || !(MIN_PAGE_SIDE..=MAX_PAGE_SIDE).contains(&height)
            {
                return Err(StampError::UnsupportedPage);
            }
            let forward = page.initial_transform(true).to_kurbo();
            let determinant = forward.determinant();
            if !forward.as_coeffs().iter().all(|value| value.is_finite())
                || !determinant.is_finite()
                || determinant.abs() < 1e-9
            {
                return Err(StampError::UnsupportedPage);
            }
            let inverse = forward.inverse().as_coeffs();
            if !inverse.iter().all(|value| value.is_finite()) {
                return Err(StampError::UnsupportedPage);
            }
            Ok(Page {
                id,
                width: width as f32,
                height: height as f32,
                to_user: inverse.map(|value| value as f32),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Source { document, pages })
}

/// Whether the catalog holds an interactive form that stamping would leave inconsistent.
fn has_form(document: &Document) -> Result<bool, StampError> {
    let catalog = document.catalog().map_err(|_| StampError::InvalidPdf)?;
    let Ok(form) = catalog.get(b"AcroForm") else { return Ok(false) };
    let form = document
        .dereference(form)
        .and_then(|(_, value)| value.as_dict())
        .map_err(|_| StampError::InvalidPdf)?;
    if form.has(b"XFA") {
        return Ok(true);
    }
    let Ok(fields) = form.get(b"Fields") else { return Ok(false) };
    let fields = document.dereference(fields).map(|(_, value)| value);
    Ok(!matches!(fields, Ok(Object::Array(items)) if items.is_empty()))
}

/// The width and height of every page in points, as `rasterize` shows it. The same refusals as
/// `load` apply.
pub(crate) fn page_sizes(pdf: &[u8], limits: &Limits) -> Result<Vec<(f32, f32)>, StampError> {
    Ok(load(pdf, limits)?.pages.iter().map(|page| (page.width, page.height)).collect())
}
