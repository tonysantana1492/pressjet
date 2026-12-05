//! Paint Cloud's Unicode text with the native renderer and copy its subset fonts into the PDF.

use lopdf::{Document, ObjectId};
use serde_json::json;

use super::{StampContent, StampError, StampMark};
use crate::envelope::cloud_text::{SIDE_PADDING, fitted_style};
use crate::layout::tree::PAGE_SIDE;
use crate::limits::Limits;

pub(super) fn forms(
    target: &mut Document,
    marks: &[StampMark],
    limits: &Limits,
) -> Result<Vec<ObjectId>, StampError> {
    let mut pages = Vec::new();
    let mut bounds = Vec::new();
    for mark in marks {
        let StampContent::Unicode(text) = &mark.content else { continue };
        let (family, size) =
            fitted_style(text, mark.width, mark.height).ok_or(StampError::InvalidMark)?;
        let width = mark.width;
        let height = mark.height;
        let sheet = height.max(*PAGE_SIDE.start());
        bounds.push([0.0, f64::from(sheet - height), f64::from(width), f64::from(sheet)]);
        pages.push(json!({
            "type": "page",
            "properties": {"size": format!("{width}pt {sheet}pt"), "style": {"padding": 0}},
            "children": [{
                "type": "view", "properties": {"style": {
                    "width": width, "height": height, "paddingHorizontal": SIDE_PADDING,
                    "justifyContent": "center",
                }},
                "children": [{
                    "type": "text", "children": [text],
                    "properties": {"style": {"fontFamily": family, "fontSize": size, "color": "#1a3352"}},
                }],
            }],
        }));
    }
    if pages.is_empty() {
        return Ok(Vec::new());
    }
    // The source PDF has already passed its own page budget. These intermediate pages become form
    // objects on those same source pages, with one intermediate page per bounded stamp mark.
    let layout_limits = Limits { maximum_pages: limits.maximum_pages.max(pages.len()), ..*limits };
    let layout = json!({"type": "document", "properties": {}, "children": pages});
    let rendered = crate::layout::generate(Some(&layout), None, &layout_limits)
        .map_err(|_| StampError::WriteFailed)?;
    let forms = crate::overlay::carry_forms(target, &rendered, bounds.iter().copied())
        .map_err(|_| StampError::WriteFailed)?;
    for (id, bound) in forms.iter().copied().zip(bounds) {
        let stream = target
            .get_object_mut(id)
            .and_then(|object| object.as_stream_mut())
            .map_err(|_| StampError::WriteFailed)?;
        // The shared importer retains the top-of-page origin. Normalize it to the stamp box
        // before using the same page placement transform as every other signing mark.
        stream.dict.set(
            "Matrix",
            vec![1.into(), 0.into(), 0.into(), 1.into(), 0.into(), (-(bound[1] as f32)).into()],
        );
    }
    Ok(forms)
}
