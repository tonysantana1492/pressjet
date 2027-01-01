//! Document generation from a layout tree: validate, lay out, paginate, paint.

mod adjust;
mod attachments;
#[cfg(feature = "charts")]
mod chart;
mod check;
mod columns;
mod engine;
mod factur_x;
mod fields;
mod float;
pub(crate) mod form_appearance;
mod gradient;
pub mod grid;
mod hyphenate;
mod linebreak;
mod paged;
mod paginate;
use paged::lay_out;
mod paint;
mod shadow;
pub mod style;
mod table;
mod table_auto;
mod table_grid;
pub(crate) use table_grid::column_units as table_column_units;
mod table_tags;
pub(crate) use table_tags::header_name as table_header_name;
pub mod text;
pub(crate) mod tree;
mod ua2;
mod vector;

use std::borrow::Cow;
use std::collections::HashSet;
use std::rc::Rc;

use serde_json::Value;

use crate::envelope::{
    MAX_SIGNING_MARKS, MAX_SIGNING_PARTICIPANTS, SigningField, SigningMark, positive_zero,
};
use crate::images::ImageAssets;
use crate::inspect::Phase;
pub(crate) use crate::layout::paginate::LaidPage;
use crate::layout::tree::{Node, PageSource};
use crate::limits::Limits;

pub use check::{
    check, check_layout, check_print_layout, check_print_layout_with_images, page_lines,
};
pub(crate) use check::{checked_pdf, checked_signing_pdf};

/// The laid-out pages of a document and, for each, which page node of the request it came from.
struct Laid {
    pages: Vec<LaidPage>,
    labels: Vec<usize>,
    sources: Vec<usize>,
}

impl Laid {
    fn page_label(&self, page: usize) -> usize {
        self.labels.get(page).copied().unwrap_or(page + 1)
    }
}

/// Where a named node was placed: the page it first appears on (from 0) and its box there, in
/// points from the page's top left corner.
pub(crate) struct Anchor {
    pub node_id: u32,
    pub name: Rc<str>,
    pub page: usize,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// The named nodes of the laid-out pages, each where it first appears, in page order.
pub(crate) fn anchors(pages: &[LaidPage]) -> Vec<Anchor> {
    fn visit(
        node: &Node,
        x: f32,
        y: f32,
        page: usize,
        seen: &mut HashSet<Rc<str>>,
        found: &mut Vec<Anchor>,
    ) {
        let (left, top) = (x + node.frame.left, y + node.frame.top);

        if let Some(name) = &node.anchor
            && seen.insert(name.clone())
        {
            found.push(Anchor {
                node_id: node.id,
                name: name.clone(),
                page,
                left,
                top,
                width: node.frame.width,
                height: node.frame.height,
            });
        }

        for child in &node.children {
            visit(child, left, top, page, seen, found);
        }
    }

    let mut seen = HashSet::new();
    let mut found = Vec::new();

    for (page, laid) in pages.iter().enumerate() {
        let node = &laid.node;
        let (left, top) = (node.frame.left, node.frame.top);
        if let Some(name) = &node.anchor
            && seen.insert(name.clone())
        {
            found.push(Anchor {
                node_id: node.id,
                name: name.clone(),
                page,
                left,
                top,
                width: node.frame.width,
                height: node.frame.height,
            });
        }
        for child in &node.children {
            let start = found.len();
            visit(child, left, top, page, &mut seen, &mut found);
            // On a shrunk page, an anchor is where its node is drawn; margin boxes keep their
            // size.
            if child.page_margin {
                continue;
            }
            for anchor in &mut found[start..] {
                (anchor.left, anchor.top) = laid.map(anchor.left, anchor.top);
                anchor.width *= laid.scale;
                anchor.height *= laid.scale;
            }
        }
    }

    found
}

fn signing_anchor(anchor: &str) -> Option<(usize, String, SigningMark)> {
    let mut parts = anchor.strip_prefix("sig:")?.split(':');
    let slot = parts.next()?;
    let (number, role) = match slot {
        "cliente" => (1, slot.to_owned()),
        "empresa" => (2, slot.to_owned()),
        slot => {
            let number: usize = slot.parse().ok()?;
            if !(1..=MAX_SIGNING_PARTICIPANTS).contains(&number) || number.to_string() != slot {
                return None;
            }
            (number, format!("signer-{number}"))
        }
    };
    let mark = if let Some(mark) = parts.next() {
        let id = parts.next()?;
        if parts.next().is_some()
            || id.is_empty()
            || id.len() > 32
            || !id.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
        {
            return None;
        }
        match mark {
            "signature" => SigningMark::Signature,
            "initials" => SigningMark::Initials,
            _ => return None,
        }
    } else {
        SigningMark::Signature
    };
    Some((number, role, mark))
}

/// Signing boxes must occur once and stay whole, visible and untransformed.
fn signing_boxes(pages: &[LaidPage]) -> Result<Vec<SigningField>, String> {
    fn visit(
        node: &Node,
        (x, y): (f32, f32),
        number: usize,
        restricted: bool,
        fields: &mut Vec<(usize, SigningField)>,
    ) -> Result<(), String> {
        let x = x + node.frame.left;
        let y = y + node.frame.top;
        let restricted = restricted
            || node.is_fixed()
            || !node.style.transform.is_empty()
            || node.style.opacity.is_some_and(|opacity| opacity < 1.0);
        if let Some(anchor) = &node.anchor
            && anchor.starts_with("sig:")
        {
            let (slot, role, mark) =
                signing_anchor(anchor).ok_or_else(|| format!("Invalid signing anchor {anchor}"))?;
            let width = node.frame.width;
            let height = node.frame.height;
            if fields.len() >= MAX_SIGNING_MARKS || restricted {
                return Err(format!("Incompatible signing box {anchor}"));
            }
            fields.push((
                slot,
                SigningField {
                    anchor_id: anchor.to_string(),
                    role,
                    mark,
                    page: number,
                    x,
                    y,
                    width,
                    height,
                },
            ));
        }
        for child in &node.children {
            visit(child, (x, y), number, restricted, fields)?;
        }
        Ok(())
    }

    let mut fields = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        let start = fields.len();
        visit(&page.node, (0.0, 0.0), index + 1, false, &mut fields)?;
        // On a shrunk page, a signing box is where its node is drawn.
        for (_, field) in &mut fields[start..] {
            (field.x, field.y) = page.map(field.x, field.y);
            field.width *= page.scale;
            field.height *= page.scale;
        }
    }
    let sizes: Vec<(f32, f32)> = pages.iter().map(|page| (page.width, page.height)).collect();
    validate_signing_fields(fields, &sizes)
}

/// The rules every set of signing boxes meets, whether a template placed them or an integrator
/// sent them with its own PDF. `pages` holds the width and height of each page, and a field's
/// `page` is one-based. Each field comes with the number of its signer.
pub(crate) fn validate_signing_geometry(
    fields: &mut [(usize, SigningField)],
    pages: &[(f32, f32)],
) -> Result<(), String> {
    if fields.len() > MAX_SIGNING_MARKS {
        return Err("Too many signing boxes".into());
    }
    for (_, field) in fields.iter_mut() {
        // Stores read `-0` back as `0`; keep the sealed value the one they return.
        for value in [&mut field.x, &mut field.y, &mut field.width, &mut field.height] {
            *value = positive_zero(*value);
        }
        let SigningField { x, y, width, height, .. } = *field;
        let Some(&(page_width, page_height)) = field.page.checked_sub(1).and_then(|i| pages.get(i))
        else {
            return Err(format!("Incompatible signing box {}", field.anchor_id));
        };
        if ![x, y, width, height].iter().all(|value| value.is_finite())
            || !(width >= field.mark.minimum_width()
                && height >= 20.0
                && x >= 0.0
                && y >= 0.0
                && x + width <= page_width
                && y + height <= page_height)
        {
            return Err(format!("Incompatible signing box {}", field.anchor_id));
        }
    }
    let mut seen = HashSet::new();
    for (index, (_, field)) in fields.iter().enumerate() {
        if !seen.insert(&field.anchor_id) {
            return Err(format!("Duplicate signing box {}", field.anchor_id));
        }
        for (_, other) in &fields[..index] {
            if field.page == other.page
                && field.x < other.x + other.width
                && other.x < field.x + field.width
                && field.y < other.y + other.height
                && other.y < field.y + field.height
            {
                return Err(format!(
                    "Signing boxes {} and {} overlap",
                    other.anchor_id, field.anchor_id
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn validate_signing_fields(
    mut fields: Vec<(usize, SigningField)>,
    pages: &[(f32, f32)],
) -> Result<Vec<SigningField>, String> {
    validate_signing_geometry(&mut fields, pages)?;
    if fields.is_empty() {
        return Err("The template has no signing boxes".into());
    }
    fields.sort_by_key(|(slot, _)| *slot);
    if fields[0].1.role == "cliente" && fields.last().is_some_and(|(slot, _)| *slot == 1) {
        return Err("Missing signing box sig:empresa".into());
    }
    for (index, group) in fields.chunk_by(|(a, _), (b, _)| a == b).enumerate() {
        let (slot, first) = &group[0];
        if *slot != index + 1 {
            return Err(format!("Missing signing boxes for signer {}", index + 1));
        }
        if group.iter().any(|(_, field)| field.role != first.role) {
            return Err(format!("Conflicting signing roles for signer {slot}"));
        }
        if !group.iter().any(|(_, field)| field.mark == SigningMark::Signature) {
            return Err(format!("Missing full signature box for signer {slot}"));
        }
    }
    Ok(fields.into_iter().map(|(_, field)| field).collect())
}

/// Lays out and paginates every page node, then fills in the page numbers.
fn lay_out_once(sources: Vec<PageSource>, limits: &Limits) -> Result<Laid, String> {
    let mut laid = Laid { pages: Vec::new(), labels: Vec::new(), sources: Vec::new() };
    let reset_numbering = sources
        .iter()
        .any(|src| src.node.paged.as_ref().is_some_and(|page| page.page_reset.is_some()));
    let mut number = 1;

    for (index, source) in sources.into_iter().enumerate() {
        if let Some(reset) = source.node.paged.as_ref().and_then(|page| page.page_reset) {
            number = reset;
        }
        let remaining = limits.maximum_pages.saturating_sub(laid.pages.len());
        let pages = paginate::paginate(source, laid.pages.len() + 1, remaining)?;

        if reset_numbering {
            laid.labels.extend(number..number + pages.len());
            number += pages.len();
        }
        laid.sources.extend(std::iter::repeat_n(index, pages.len()));
        laid.pages.extend(pages);
    }

    let mut seen = HashSet::new();

    for (index, page) in laid.pages.iter_mut().enumerate() {
        paged::select_page_margins(page, index + 1);
        drop_first_copies(&mut page.node, &mut seen);
    }

    paginate::number_pages_with_labels(&mut laid.pages, &laid.labels)?;

    Ok(laid)
}

/// Removes each `hideOnFirstPage` node from the first page it repeats on. The copies of a fixed
/// node share its id, so the first copy met in page order is the one to leave out. A node that
/// lost a descendant is no longer measured, and the result says whether anything was removed.
fn drop_first_copies(node: &mut Node, seen: &mut HashSet<u32>) -> bool {
    let count = node.children.len();

    node.children
        .retain(|child| !(child.hide_on_first_page && child.is_fixed() && seen.insert(child.id)));

    let mut dropped = node.children.len() != count;

    for child in &mut node.children {
        dropped |= drop_first_copies(child, seen);
    }

    if dropped {
        node.measured = false;
    }

    dropped
}

/// Renders the layout tree of a request into a PDF.
pub fn generate(
    layout: Option<&Value>,
    fonts: Option<&Value>,
    limits: &Limits,
) -> Result<Vec<u8>, String> {
    generate_with_images(layout, fonts, limits, None)
}

/// Writes a native layout with optional out-of-band compressed image resources.
pub fn generate_with_images(
    layout: Option<&Value>,
    fonts: Option<&Value>,
    limits: &Limits,
    assets: Option<&ImageAssets>,
) -> Result<Vec<u8>, String> {
    crate::fonts::with_request_fonts(fonts, || {
        generate_with_fonts(layout.map(Cow::Borrowed), limits, assets)
    })
}

/// Writes a native layout as [`generate_with_images`] does from a layout and fonts the caller hands
/// over. Their JSON is released once it is read: the fonts before layout starts and the layout
/// once its tree is built, so a large document is not held twice while its pages are laid out
/// and painted.
pub fn generate_with_images_owned(
    layout: Option<Value>,
    fonts: Option<Value>,
    limits: &Limits,
    assets: Option<&ImageAssets>,
) -> Result<Vec<u8>, String> {
    crate::fonts::with_owned_request_fonts(fonts, move || {
        generate_with_fonts(layout.map(Cow::Owned), limits, assets)
    })
}

/// Physical printing options applied after compiling HTML.
pub struct PrintSettings {
    pub scale: f32,
    /// Inclusive, one-based page numbers. Empty selects every page.
    pub ranges: Vec<(usize, usize)>,
}

impl Default for PrintSettings {
    fn default() -> Self {
        Self { scale: 1.0, ranges: Vec::new() }
    }
}

/// Writes a PDF and reports whether its laid-out pages contain errors.
pub fn generate_checked_html(
    layout: Option<Value>,
    fonts: Option<Value>,
    limits: &Limits,
    assets: &ImageAssets,
    settings: &PrintSettings,
) -> Result<(Vec<u8>, bool), String> {
    let (pdf, errors) = generate_checked_html_output(layout, fonts, limits, assets, settings)?;
    Ok((pdf.into_bytes()?, errors))
}

/// Preserve deferred image segments for workers that can write the PDF directly.
pub fn generate_checked_html_output(
    layout: Option<Value>,
    fonts: Option<Value>,
    limits: &Limits,
    assets: &ImageAssets,
    settings: &PrintSettings,
) -> Result<(crate::Output, bool), String> {
    crate::fonts::with_owned_request_fonts(fonts, move || {
        let mut errors = false;
        let pdf = generate_output(
            layout.map(Cow::Owned),
            limits,
            Some(assets),
            Some((settings, &mut errors)),
        )?;
        Ok((pdf, errors))
    })
}

/// Renders with caller-owned compressed images and font data alongside inline request fonts.
pub fn generate_with_resources(
    layout: &Value,
    fonts: &crate::FontCatalog,
    inline_fonts: Option<&Value>,
    limits: &Limits,
    assets: &ImageAssets,
) -> Result<Vec<u8>, String> {
    crate::fonts::with_font_catalog(Some(fonts), inline_fonts, || {
        generate_with_fonts(Some(Cow::Borrowed(layout)), limits, Some(assets))
    })
}

/// A render with what its inspection report needs: the laid-out pages, where each node sits in the
/// layout by id, the checker's findings and the font catalog the render used.
pub(crate) struct Rendered {
    pub pdf: Vec<u8>,
    pub pages: Vec<LaidPage>,
    pub paths: tree::NodePaths,
    pub diagnostics: Vec<Value>,
    /// The findings the checker's cap left out of `diagnostics`.
    pub omitted_diagnostics: usize,
    pub fonts: Rc<crate::fonts::Fonts>,
}

/// Renders as [`generate`] does, with the same PDF and the same refusals, and keeps what the
/// inspection report reads. The checker's findings never withhold the PDF here.
pub(crate) fn generate_inspected(
    layout: Option<&Value>,
    fonts: Option<&Value>,
    limits: &Limits,
) -> Result<Rendered, String> {
    crate::fonts::with_request_fonts(fonts, || {
        let stamped = crate::verification::stamp(layout);
        let layout = stamped.as_ref().or(layout);
        let (mut document, paths) =
            crate::inspect::span(Phase::Build, || tree::build_with_pointers(layout, limits))?;
        let laid = lay_out(std::mem::take(&mut document.pages), limits)?;
        let (diagnostics, omitted_diagnostics) = crate::inspect::span(Phase::Check, || {
            check::diagnostics(layout, &laid, &paths, document.blurred_shadows)
        });
        let pdf = paint_document(document, &laid, limits)?;

        Ok(Rendered {
            pdf,
            pages: laid.pages,
            paths,
            diagnostics,
            omitted_diagnostics,
            fonts: crate::fonts::fonts(),
        })
    })
}

fn generate_with_fonts(
    layout: Option<Cow<'_, Value>>,
    limits: &Limits,
    assets: Option<&ImageAssets>,
) -> Result<Vec<u8>, String> {
    generate_output(layout, limits, assets, None)?.into_bytes()
}

/// Writes a native layout the caller hands over, as [`generate_with_images_owned`] does, into a
/// PDF that can be written straight to an output (see [`crate::Output`]): the JPEGs in it are
/// not copied into one buffer first.
pub fn generate_owned_output(
    layout: Option<Value>,
    fonts: Option<Value>,
    limits: &Limits,
    assets: Option<&ImageAssets>,
) -> Result<crate::Output, String> {
    crate::fonts::with_owned_request_fonts(fonts, move || {
        generate_output(layout.map(Cow::Owned), limits, assets, None)
    })
}

fn generate_output(
    layout: Option<Cow<'_, Value>>,
    limits: &Limits,
    assets: Option<&ImageAssets>,
    print: Option<(&PrintSettings, &mut bool)>,
) -> Result<crate::Output, String> {
    let stamped = crate::verification::stamp(layout.as_deref());
    // A stamped copy takes the layout's place; a layout handed over is released here.
    let mut layout = stamped.map(Cow::Owned).or(layout);
    // In a layout handed over, inline images are decoded and their text released one by one,
    // after the verification digest has read the source. Attached images already arrive decoded.
    // Images handed over with the layout are used as they are; the rest are decoded here.
    let inline = match (&mut layout, assets) {
        (Some(Cow::Owned(root)), None) => Some(crate::images::take_inline_images(root)),
        (Some(Cow::Owned(root)), Some(given)) => {
            let mut all = crate::images::take_inline_images(root);
            all.extend(given.iter().map(|(name, data)| (name.clone(), data.clone())));
            Some(all)
        }
        _ => None,
    };
    // JPEGs are written into the PDF once it is finished (see `passthrough`), so the decoded
    // images are held once, by the placeholders' registry, and released as they are written.
    let pdf = crate::passthrough::scope(|| {
        let (mut document, pointers) = crate::inspect::span(Phase::Build, || {
            tree::build_with(layout, limits, print.is_some(), inline.as_ref().or(assets))
        })?;
        // The tree and the registry hold what they use; the rest of the attachments goes now.
        drop(inline);
        let pages = std::mem::take(&mut document.pages);
        let laid = if let Some((settings, errors)) = print {
            let laid = paged::print_pages(pages, limits, settings)?;
            *errors = check::has_errors(&laid, &pointers);
            laid
        } else {
            lay_out(pages, limits)?
        };
        drop(pointers);
        let mut laid = laid;
        // The print backend converts whole point paper dimensions to
        // units of 1/300 inch after fitting content. Keep the CSS layout
        // area unchanged, including any fractional margins.
        for page in &mut laid.pages {
            if page.node.style.chromium_pagination && page.node.style.pixel_metrics {
                for length in [&mut page.width, &mut page.height] {
                    if length.fract() == 0. {
                        *length = ((*length * 25. / 6. - 0.5).ceil() * 6.) / 25.;
                    }
                }
            }
        }
        paint_document(document, &laid, limits)
    })?;

    if pdf.len() > limits.maximum_response_bytes {
        return Err("PDF byte budget exceeded".into());
    }

    Ok(pdf)
}

fn paint_document(
    document: tree::Document,
    laid: &Laid,
    limits: &Limits,
) -> Result<Vec<u8>, String> {
    let tree::Document {
        title,
        author,
        lang,
        created,
        conformance,
        structure,
        has_fields,
        attachments,
        factur_x,
        ..
    } = document;
    let info = paint::Info {
        title,
        author,
        lang,
        created,
        conformance,
        attachments,
        factur_x,
        has_fields,
    };
    let pdf = crate::inspect::span(Phase::Paint, || paint::write(info, &structure, &laid.pages))?;

    if pdf.len() > limits.maximum_response_bytes {
        return Err("PDF byte budget exceeded".into());
    }

    Ok(pdf)
}

#[cfg(test)]
mod tests {

    #[test]
    fn signing_anchors_keep_legacy_roles_and_bound_numbered_marks() {
        assert_eq!(
            super::signing_anchor("sig:cliente"),
            Some((1, "cliente".into(), super::SigningMark::Signature))
        );
        assert_eq!(
            super::signing_anchor("sig:32:initials:page-4"),
            Some((32, "signer-32".into(), super::SigningMark::Initials))
        );
        for anchor in
            ["sig:0", "sig:01", "sig:33", "sig:1:initials", "sig:1:signature:", "sig:1:other:p1"]
        {
            assert!(super::signing_anchor(anchor).is_none(), "{anchor}");
        }
    }
    use serde_json::{Value, json};

    use super::generate;
    use crate::limits::Limits;

    const LIMITS: Limits = Limits {
        maximum_pages: 8,
        maximum_pixels: 2_000_000,
        maximum_nodes: 1_000,
        maximum_response_bytes: 1 << 24,
    };

    fn node(kind: &str, properties: Value, children: Vec<Value>) -> Value {
        json!({ "type": kind, "properties": properties, "children": children })
    }

    fn document(children: Vec<Value>) -> Value {
        let page = node(
            "page",
            json!({ "size": "LETTER", "style": { "fontFamily": "Archivo", "padding": 32 } }),
            children,
        );

        node("document", json!({ "title": "Fixture" }), vec![page])
    }

    #[test]
    fn a_shrunk_page_cuts_the_fields_past_its_edge() {
        let form = |kind: &str, shrink: bool, profile: Option<&str>| {
            let wide = node("view", json!({"style": {"width": 1200, "height": 20}}), vec![]);
            let mut field = json!({
                "name": "Accept", "label": "Accept", "kind": kind,
                "style": {"width": 40, "height": 20}
            });
            if kind == "checkbox" {
                field["value"] = json!(true);
            }
            let row = node(
                "view",
                json!({"style": {"flexDirection": "row", "width": 1240}}),
                vec![wide, node("field", field, vec![])],
            );
            let heading =
                node("text", json!({"role": "heading", "level": 1}), vec![json!("Intake")]);
            let mut layout = document(vec![heading, row]);
            layout["properties"]["shrinkToFit"] = json!(shrink);
            if let Some(profile) = profile {
                layout["properties"]["lang"] = json!("en");
                layout["properties"]["conformance"] = json!(profile);
            }
            generate(Some(&layout), None, &LIMITS)
        };

        for profile in [None, Some("pdf-ua-1"), Some("pdf-ua-2")] {
            let pdf = form("checkbox", true, profile).unwrap();
            let values = crate::export_form_values(&pdf, &LIMITS).unwrap();
            assert_eq!(values["values"]["Accept"], json!(true), "{values}");
            crate::flatten_form(&pdf, &LIMITS).unwrap();
        }
        let refused = "A PDF field falls outside its page";
        assert_eq!(form("signature", true, None).unwrap_err(), refused);
        assert_eq!(form("checkbox", false, None).unwrap_err(), refused);
    }

    #[test]
    fn a_page_printed_as_a_browser_prints_it_cuts_its_fields_at_every_edge() {
        let form = |kind: &str, place: Value, shrink: bool| {
            let mut style = json!({"position": "absolute", "width": 40, "height": 20});
            style.as_object_mut().unwrap().extend(place.as_object().unwrap().clone());
            let field = node(
                "field",
                json!({"name": "Accept", "label": "Accept", "kind": kind, "style": style}),
                vec![],
            );
            let mut layout = document(vec![node("text", json!({}), vec![json!("a")]), field]);
            layout["properties"]["shrinkToFit"] = json!(shrink);
            generate(Some(&layout), None, &LIMITS)
        };
        for place in [
            json!({"left": -20, "top": 50}),
            json!({"left": 50, "top": -10}),
            json!({"left": 50, "bottom": -10}),
            json!({"left": -500, "top": 50}),
        ] {
            let pdf = form("checkbox", place.clone(), true).unwrap();
            assert!(crate::export_form_values(&pdf, &LIMITS).is_ok(), "{place}");
            crate::flatten_form(&pdf, &LIMITS).unwrap();
            let refused = "A PDF field falls outside its page";
            assert_eq!(form("signature", place.clone(), true).unwrap_err(), refused);
            assert_eq!(form("checkbox", place, false).unwrap_err(), refused);
        }
    }

    #[test]
    fn accessible_forms_keep_their_tags_and_values_after_editing() {
        use lopdf::Object;

        let control = |name: &str, order: u8| {
            node(
                "field",
                json!({
                    "name": name, "label": name, "kind": "text", "value": "José",
                    "tabIndex": order, "style": {"width": 120, "height": 24}
                }),
                vec![],
            )
        };
        for profile in ["pdf-ua-1", "pdf-ua-2"] {
            let heading =
                node("text", json!({"role": "heading", "level": 1}), vec![json!("Intake")]);
            let mut layout = document(vec![heading, control("Applicant", 1), control("City", 2)]);
            layout["properties"]["lang"] = json!("es");
            layout["properties"]["conformance"] = json!(profile);
            let pdf = generate(Some(&layout), None, &LIMITS).unwrap();
            let edited = crate::import_form_values(
                &pdf,
                &json!({
                    "version": 1, "values": {"Applicant": "Ana García"}
                }),
                &LIMITS,
            )
            .unwrap();
            assert_eq!(
                crate::export_form_values(&edited, &LIMITS).unwrap()["values"]["Applicant"],
                "Ana García"
            );

            let output = lopdf::Document::load_mem(&edited).unwrap();
            assert_eq!(output.version, if profile == "pdf-ua-1" { "1.7" } else { "2.0" });
            let page_id = output.get_pages()[&1];
            let page = output.get_dictionary(page_id).unwrap();
            assert_eq!(page.get(b"Tabs").unwrap().as_name().unwrap(), b"S");
            let structure = output
                .catalog()
                .unwrap()
                .get_deref(b"StructTreeRoot", &output)
                .unwrap()
                .as_dict()
                .unwrap();
            let number_tree = structure.get(b"ParentTree").unwrap().as_dict().unwrap();
            let entries = number_tree.get(b"Nums").unwrap().as_array().unwrap();
            let annotations = page.get(b"Annots").unwrap().as_array().unwrap();
            for reference in annotations {
                let widget = output.get_dictionary(reference.as_reference().unwrap()).unwrap();
                let key = widget.get(b"StructParent").unwrap().as_i64().unwrap();
                let tag = entries
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .find(|pair| pair[0] == Object::Integer(key))
                    .unwrap();
                let tag = output.get_dictionary(tag[1].as_reference().unwrap()).unwrap();
                assert_eq!(tag.get(b"S").unwrap().as_name().unwrap(), b"Form");
                let object = tag.get(b"K").unwrap().as_dict().unwrap();
                assert_eq!(object.get(b"Obj").unwrap(), reference);
                assert_eq!(object.get(b"Pg").unwrap(), &Object::Reference(page_id));
            }
            let flat = crate::flatten_form(&edited, &LIMITS).unwrap();
            let flat = lopdf::Document::load_mem(&flat).unwrap();
            assert!(!flat.catalog().unwrap().has(b"AcroForm"));
            let flat_page = flat.get_dictionary(page_id).unwrap();
            assert!(!flat_page.has(b"Annots"));
            let page_key = flat_page.get(b"StructParents").unwrap();
            let structure = flat
                .catalog()
                .unwrap()
                .get_deref(b"StructTreeRoot", &flat)
                .unwrap()
                .as_dict()
                .unwrap();
            let tree = structure.get_deref(b"ParentTree", &flat).unwrap().as_dict().unwrap();
            let entries = tree.get(b"Nums").unwrap().as_array().unwrap();
            assert_eq!(entries.len(), 2);
            assert_eq!(&entries[0], page_key);
            let parents = entries[1].as_array().unwrap();
            for (mcid, reference) in parents.iter().enumerate().rev().take(2) {
                let tag = flat.get_dictionary(reference.as_reference().unwrap()).unwrap();
                assert_eq!(tag.get(b"S").unwrap(), &Object::from("Form"));
                let reference = tag.get(b"K").unwrap().as_dict().unwrap();
                assert_eq!(reference.get(b"Type").unwrap(), &Object::from("MCR"));
                assert_eq!(reference.get(b"MCID").unwrap(), &Object::Integer(mcid as i64));
            }

            layout["children"][0]["children"][1]["properties"]["tabIndex"] = json!(3);
            assert!(
                generate(Some(&layout), None, &LIMITS)
                    .unwrap_err()
                    .contains("document reading order")
            );
        }
    }

    fn page_count(pdf: &[u8]) -> usize {
        lopdf::Document::load_mem(pdf).expect("a readable PDF").get_pages().len()
    }

    #[test]
    fn renders_a_readable_document() {
        let pdf = generate(
            Some(&document(vec![node("text", json!({}), vec![json!("Readable envío 123")])])),
            None,
            &LIMITS,
        )
        .expect("a PDF");

        assert!(pdf.starts_with(b"%PDF-"));
        assert_eq!(page_count(&pdf), 1);
    }

    #[test]
    fn text_wrap_changes_only_the_documents_that_ask_for_it() {
        let limits = Limits { maximum_pages: 40, maximum_nodes: 5_000, ..LIMITS };
        let lease: Value =
            serde_json::from_str(include_str!("../../../../spec/fixtures/lease.document.json"))
                .expect("the lease fixture");
        let render = |wrap: Option<&str>| {
            let mut layout = lease.clone();

            if let Some(wrap) = wrap {
                for page in layout["children"].as_array_mut().expect("pages") {
                    page["properties"]["style"]["textWrap"] = json!(wrap);
                }
            }

            generate(Some(&layout), None, &limits).expect("a PDF")
        };
        let plain = render(None);

        assert!(plain == render(Some("wrap")), "the default wrap changed the PDF");
        for wrap in ["pretty", "balance"] {
            let wrapped = render(Some(wrap));

            assert!(page_count(&wrapped) > 0);
            assert!(wrapped != plain, "textWrap {wrap} left every line where it was");
        }
    }

    /// The x of every glyph's left edge, in points from the left of the page, for each line of
    /// each text node laid out in the first page.
    fn glyph_columns(layout: &Value) -> Vec<Vec<f32>> {
        fn visit(node: &crate::layout::tree::Node, x: f32, columns: &mut Vec<Vec<f32>>) {
            let left = x + node.frame.left;

            if let Some(text) = &node.text {
                for line in node.lines.iter() {
                    let (glyphs, _, range) = line.content(text.shaped());
                    let mut pen = left + line.x;

                    columns.push(
                        glyphs[range]
                            .iter()
                            .map(|glyph| {
                                let at = pen + glyph.x_offset;
                                pen += glyph.advance;
                                at
                            })
                            .collect(),
                    );
                }
            }
            for child in &node.children {
                visit(child, left, columns);
            }
        }

        let built = super::tree::build(Some(layout), &LIMITS, None).expect("a valid layout");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        let mut columns = Vec::new();

        visit(&pages[0].node, 0.0, &mut columns);

        columns
    }

    #[test]
    fn tabular_figures_line_up_a_column_of_right_aligned_amounts() {
        let column = |style: Value| {
            let amount = |text: &str| {
                let mut style = style.clone();
                style["width"] = json!(200);
                style["textAlign"] = json!("right");

                node("text", json!({ "style": style }), vec![json!(text)])
            };

            document(vec![amount("1,111.11"), amount("8,888.88"), amount("1,181.81")])
        };

        let tabular = glyph_columns(&column(json!({ "fontVariantNumeric": "tabular-nums" })));
        assert_eq!(tabular.len(), 3);
        assert_eq!(tabular[0], tabular[1]);
        assert_eq!(tabular[0], tabular[2]);

        // The same column as inherited from the page, and as an explicit feature.
        let mut inherited = column(json!({}));
        inherited["children"][0]["properties"]["style"]["fontVariantNumeric"] =
            json!("tabular-nums");
        assert_eq!(glyph_columns(&inherited), tabular);
        assert_eq!(
            glyph_columns(&column(json!({ "fontFeatureSettings": { "tnum": 1 } }))),
            tabular
        );

        // Proportional digits leave the columns ragged.
        let proportional = glyph_columns(&column(json!({})));
        assert_ne!(proportional[0], proportional[1]);
    }

    #[test]
    fn a_feature_setting_wins_over_the_numeric_variant_for_its_tag() {
        let amounts = |style: Value| {
            let text = |text: &str| {
                let mut style = style.clone();
                style["width"] = json!(200);
                style["textAlign"] = json!("right");

                node("text", json!({ "style": style }), vec![json!(text)])
            };

            glyph_columns(&document(vec![text("1,111.11"), text("8,888.88")]))
        };
        let tabular = amounts(json!({ "fontVariantNumeric": "tabular-nums" }));
        let overridden = amounts(
            json!({ "fontVariantNumeric": "tabular-nums", "fontFeatureSettings": { "tnum": 0 } }),
        );

        assert_eq!(tabular[0], tabular[1]);
        assert_ne!(overridden[0], overridden[1]);
        assert_eq!(overridden, amounts(json!({})));
    }

    /// The `ActualText` of every marked-content sequence on the first page, in content order.
    fn actual_texts(pdf: &[u8]) -> Vec<String> {
        let pdf = lopdf::Document::load_mem(pdf).expect("a readable PDF");
        let content = pdf.get_page_content(pdf.get_pages()[&1]);
        let content = lopdf::content::Content::decode(&content).expect("a content stream");

        content
            .operations
            .iter()
            .filter(|operation| operation.operator == "BDC")
            .filter_map(|operation| {
                let properties = operation.operands.get(1)?.as_dict().ok()?;
                let bytes = properties.get(b"ActualText").ok()?.as_str().ok()?;

                Some(match bytes.strip_prefix(&[0xfe, 0xff]) {
                    Some(utf16) => String::from_utf16(
                        &utf16
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|pair| u16::from_be_bytes(*pair))
                            .collect::<Vec<_>>(),
                    )
                    .expect("UTF-16 text"),
                    None => bytes.iter().map(|byte| char::from(*byte)).collect(),
                })
            })
            .collect()
    }

    #[test]
    fn a_clamped_paragraph_is_read_whole_in_tagged_output() {
        let sentence = "A long description that needs several lines at this width, cut short.";
        let clamped = |max: u16, overflow: &str, children: Vec<Value>| {
            let mut style = json!({ "width": 90, "maxLines": max });
            if !overflow.is_empty() {
                style["textOverflow"] = json!(overflow);
            }

            node("text", json!({ "style": style }), children)
        };
        let tagged = |paragraph: Value, profile: &str| {
            let heading =
                node("text", json!({ "role": "heading", "level": 1 }), vec![json!("Notes")]);
            let mut layout = document(vec![heading, paragraph]);
            layout["properties"] =
                json!({ "title": "Fixture", "lang": "en", "conformance": profile });

            generate(Some(&layout), None, &LIMITS).unwrap_or_else(|error| panic!("{error}"))
        };
        let shown = |paragraph: &Value| {
            let mut layout = document(vec![paragraph.clone()]);
            layout["properties"] = json!({ "title": "Fixture", "lang": "en" });

            super::page_lines(Some(&layout), None, &LIMITS).expect("the page lines")[0].clone()
        };
        // "A " and "long": the line holds the start of both runs.
        let (head, tail) = sentence.split_at(2);
        let french = node("text", json!({ "lang": "fr" }), vec![json!(head)]);

        for profile in ["pdf-ua-1", "pdf-ua-2"] {
            for overflow in ["ellipsis", "clip", ""] {
                let case = format!("{profile} {overflow:?}");

                // The one line kept stands for the whole sentence.
                let pdf = tagged(clamped(1, overflow, vec![json!(sentence)]), profile);
                assert!(actual_texts(&pdf).iter().any(|text| text == sentence), "{case}");

                // The last of two lines kept stands for the rest of the sentence.
                let paragraph = clamped(2, overflow, vec![json!(sentence)]);
                let first = shown(&paragraph)[0].clone();
                let rest = actual_texts(&tagged(paragraph, profile));
                assert!(
                    rest.iter().any(|text| format!("{first} {text}") == sentence),
                    "{case}: {first:?} and {rest:?}"
                );

                // Runs tagged one by one (here for their language): the last run kept stands
                // for its own text and the text left out, the ellipsis for the text left out
                // alone.
                let paragraph = clamped(1, overflow, vec![french.clone(), json!(tail)]);
                let line = shown(&paragraph)[0].clone();
                let kept = match overflow {
                    "ellipsis" => line.strip_suffix('\u{2026}').expect("an ellipsis ends the line"),
                    _ => head,
                };
                let read = actual_texts(&tagged(paragraph, profile));
                assert!(
                    read.iter().any(|text| format!("{kept}{text}") == sentence),
                    "{case}: {kept:?} and {read:?}"
                );
            }
        }
    }

    #[test]
    fn text_that_fits_its_max_lines_renders_as_without_them() {
        let render = |style: Value| {
            let paragraph = node("text", json!({ "style": style }), vec![json!("Short")]);

            generate(Some(&document(vec![paragraph])), None, &LIMITS).expect("a PDF")
        };
        let plain = render(json!({ "width": 200 }));

        assert_eq!(
            render(json!({ "width": 200, "maxLines": 1, "textOverflow": "ellipsis" })),
            plain
        );
        assert_eq!(render(json!({ "width": 200, "textOverflow": "ellipsis" })), plain);
        assert_ne!(render(json!({ "width": 20, "maxLines": 1, "textOverflow": "ellipsis" })), {
            render(json!({ "width": 20, "maxLines": 1 }))
        });
    }

    #[test]
    fn hyphens_change_only_the_documents_that_ask_for_them() {
        let limits = Limits { maximum_pages: 40, maximum_nodes: 5_000, ..LIMITS };
        let lease: Value =
            serde_json::from_str(include_str!("../../../../spec/fixtures/lease.document.json"))
                .expect("the lease fixture");
        let render = |hyphens: Option<&str>, exceptions: Option<Value>| {
            let mut layout = lease.clone();

            if let Some(hyphens) = hyphens {
                for page in layout["children"].as_array_mut().expect("pages") {
                    page["properties"]["style"]["hyphens"] = json!(hyphens);
                }
            }
            if let Some(exceptions) = exceptions {
                layout["properties"]["hyphenationExceptions"] = exceptions;
            }

            generate(Some(&layout), None, &limits).expect("a PDF")
        };
        let plain = render(None, None);

        assert!(plain == render(Some("manual"), None), "manual hyphens changed the PDF");
        assert!(
            plain == render(None, Some(json!(["ten-ant"]))),
            "unused exceptions changed the PDF"
        );

        let hyphenated = render(Some("auto"), None);
        assert!(page_count(&hyphenated) > 0);
        // Without the patterns, automatic hyphens validate and break nothing.
        let hyphenation = cfg!(feature = "hyphenation");
        assert!((hyphenated != plain) == hyphenation, "hyphens auto changed the wrong lines");
        // Exceptions that keep every word of the lease whole leave its lines where they were.
        let mut words = std::collections::BTreeSet::new();
        let mut pending = vec![&lease];
        while let Some(value) = pending.pop() {
            match value {
                Value::String(text) => words.extend(
                    text.split(|character: char| !character.is_alphabetic())
                        .filter(|word| word.chars().count() >= 5)
                        .map(str::to_lowercase),
                ),
                Value::Array(items) => pending.extend(items),
                Value::Object(fields) => pending.extend(fields.values()),
                _ => {}
            }
        }
        assert!(plain == render(Some("auto"), Some(json!(words))), "whole words were hyphenated");
    }

    #[test]
    fn numbering_in_place_writes_the_pdf_that_laying_out_again_writes() {
        use crate::layout::paginate::NUMBER_WITH_REFERENCE;

        let limits = Limits { maximum_pages: 40, maximum_nodes: 5_000, ..LIMITS };
        let render = |body: &[u8], reference: bool| {
            NUMBER_WITH_REFERENCE.set(reference);
            let pdf = crate::run(crate::Operation::Generate, body, &limits, None);
            NUMBER_WITH_REFERENCE.set(false);
            pdf.map_err(|error| error.message).expect("a PDF")
        };
        let same = |body: &[u8], pages: usize| {
            let pdf = render(body, false);

            assert_eq!(page_count(&pdf), pages);
            assert!(pdf == render(body, true), "numbering in place changed the PDF");
        };

        // A tagged document whose footers count pages, in both directions of text.
        let paragraph = |index: usize| {
            node(
                "text",
                json!({ "style": { "marginBottom": 8, "textAlign": "justify" } }),
                vec![json!(format!("Clause {index}. The Tenant shall pay the Rent on the first day of each month. ").repeat(4))],
            )
        };
        let footer = |template: &str, style: Value, lang: &str| {
            node(
                "text",
                json!({ "fixed": true, "lang": lang, "pageNumberText": template, "style": style }),
                vec![],
            )
        };

        for clauses in [3, 40, 48, 60] {
            let mut children = vec![
                footer(
                    "Page {pageNumber} of {totalPages}",
                    json!({ "position": "absolute", "bottom": 10, "left": 32, "fontSize": 8 }),
                    "en",
                ),
                footer(
                    "\u{5e2}\u{5de}\u{5d5}\u{5d3} {pageNumber} \u{5de}\u{5ea}\u{5d5}\u{5da} {totalPages}",
                    json!({ "position": "absolute", "bottom": 10, "right": 32, "fontSize": 8 }),
                    "he",
                ),
                footer(
                    "\u{5e2}\u{5de}\u{5d5}\u{5d3} {pageNumber} \u{5de}\u{5ea}\u{5d5}\u{5da} {totalPages}",
                    json!({ "position": "absolute", "top": 10, "left": 32, "right": 32, "textAlign": "center", "fontSize": 8 }),
                    "he",
                ),
                footer(
                    "Page {pageNumber} of {totalPages} of the lease between the parties",
                    json!({ "position": "absolute", "top": 24, "left": 32, "width": 70, "textAlign": "justify", "fontSize": 8 }),
                    "en",
                ),
                footer(
                    "{pageNumber}/{totalPages}",
                    json!({ "alignSelf": "flex-end", "fontSize": 8 }),
                    "en",
                ),
                node("text", json!({ "role": "heading", "level": 1 }), vec![json!("Lease")]),
            ];

            children.extend((0..clauses).map(paragraph));

            let mut layout = document(children);

            layout["properties"] = json!({ "title": "Lease", "lang": "en", "created": "2026-11-01", "conformance": ["pdf-ua-1"] });

            let body = json!({ "version": 1, "layout": layout }).to_string();
            let pages = page_count(&render(body.as_bytes(), false));

            assert!(pages >= 1);
            same(body.as_bytes(), pages);
        }

        // HTML: a margin box and a running footer that count pages.
        let html = format!(
            "<style>
               @page {{ size: A4; margin: 20mm;
                 @bottom-right {{ content: 'Page ' counter(page) ' of ' counter(pages) }}
                 @top-left {{ content: element(head) }} }}
               .head {{ position: running(head) }}
               .pages::after {{ content: 'Page ' counter(page) ' of ' counter(pages) }}
             </style>
             <div class='head'>Report <span class='pages'></span></div>
             {}",
            (0..400).map(|index| format!("<p>Paragraph {index} of the report, long enough to fill a line or two of the page.</p>")).collect::<String>()
        );
        let request = json!({ "version": 1, "html": html });
        let compiled = pressjet_html::compile(
            request.as_object().expect("an object"),
            &crate::font_families(),
        )
        .expect("compiled");
        let body = compiled.body.to_string();
        let pages = page_count(&render(body.as_bytes(), false));

        assert!(pages >= 10, "{pages} pages");
        same(body.as_bytes(), pages);
    }

    #[test]
    fn footnote_links_navigate_in_both_directions_in_standard_and_tagged_pdfs() {
        let html = r#"<html lang="en"><title>Accessible notes</title>
            <style>@page { size: 300pt 250pt; margin: 25pt }
            aside { display: inline; float: footnote; }</style>
            <h1>Reference</h1><p>A statement.<aside>Its supporting note.</aside></p></html>"#;
        for profile in ["standard", "pdf-ua-1", "pdf-ua-2"] {
            let request = json!({ "version": 1, "html": html, "profile": profile });
            let compiled = pressjet_html::compile(
                request.as_object().expect("request"),
                &crate::font_families(),
            )
            .expect("compiled");
            let bytes = generate(compiled.body.get("layout"), compiled.body.get("fonts"), &LIMITS)
                .expect("footnotes and links");
            let pdf = lopdf::Document::load_mem(&bytes).expect("PDF");
            let page_id = *pdf.get_pages().values().next().expect("page");
            let page = pdf.get_dictionary(page_id).expect("page dictionary");
            let (_, annotations) = pdf
                .dereference(page.get(b"Annots").expect("annotations"))
                .expect("annotation array");
            let annotations = annotations.as_array().expect("links");
            assert_eq!(annotations.len(), 2, "{profile}");
            let mut heights = Vec::new();
            for annotation in annotations {
                let (_, annotation) = pdf.dereference(annotation).expect("annotation");
                let annotation = annotation.as_dict().expect("link");
                let destination = if profile == "pdf-ua-2" {
                    let action =
                        annotation.get(b"A").and_then(lopdf::Object::as_dict).expect("GoTo action");
                    assert!(action.has(b"SD"));
                    action.get(b"D").expect("visual destination")
                } else {
                    annotation.get(b"Dest").expect("destination")
                };
                let (_, destination) = pdf.dereference(destination).expect("destination array");
                let destination = destination.as_array().expect("array");
                heights.push(destination[3].as_float().expect("destination height"));
            }
            assert!((heights[1] - heights[0]).abs() > 70.0, "{profile}: {heights:?}");
        }
    }

    /// Like a browser's automatic table layout, a column is never narrower than its longest
    /// word, however long the text in the next column is.
    #[test]
    fn table_backgrounds_are_below_overflowing_text() {
        let source = include_str!("../../../../bench/fidelity/browser/table-visible-overflow.html");
        let request = json!({"version":1,"html":source});
        let compiled =
            pressjet_html::compile(request.as_object().unwrap(), &crate::font_families()).unwrap();
        let layout = &compiled.body["layout"];
        let pdf = generate(Some(layout), None, &LIMITS).unwrap();
        let preview = crate::preview_pdf_pages(&pdf, 1, 1, 1.0, &LIMITS).unwrap();
        let image = image::load_from_memory(&preview.pages[0].png).unwrap().to_rgb8();
        assert!(
            (80..120).any(|x| (16..44).any(|y| image.get_pixel(x, y).0[0] < 100)),
            "ink in adjacent cell"
        );
        let report = super::check::check_layout(Some(layout), None, &LIMITS);
        assert!(report["ok"] == true, "{report}");
    }

    #[test]
    fn opaque_fill_over_text_is_a_layout_error() {
        for (opacity, ok) in [(1., false), (0.4, true)] {
            let layout = document(vec![
                node("text", json!({}), vec![json!("Covered")]),
                node(
                    "view",
                    json!({"style":{"position":"absolute","left":0,"top":0,"width":200,"height":90,"backgroundColor":"white","opacity":opacity}}),
                    vec![],
                ),
            ]);
            let report = super::check::check_layout(Some(&layout), None, &LIMITS);
            assert_eq!(report["ok"], ok, "{report}");
            assert_eq!(
                report["diagnostics"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|d| d["code"] == "covered_glyph"),
                !ok,
                "{report}"
            );
        }
    }

    #[test]
    fn html_table_columns_keep_their_longest_word_whole() {
        let long = "Consulting services for the migration of the billing platform, including \
                    data review and the final acceptance tests agreed with the customer";
        let html = format!(
            "<style>@page {{ size: A4; margin: 20mm }} body {{ font: 11pt Helvetica }}
               table {{ width: 100% }} th, td {{ padding: 6px }}</style>
             <table><thead><tr><th>Item</th><th>Amount</th></tr></thead>
             <tbody><tr><td>{long}</td><td>$1,010.00</td></tr>
             <tr><td>{long}</td><td style='white-space: nowrap'>1 010,00 EUR</td></tr></tbody></table>"
        );
        let request = json!({ "version": 1, "html": html });
        let compiled =
            pressjet_html::compile(request.as_object().unwrap(), &crate::font_families())
                .expect("compiled HTML");
        let pdf = generate(Some(&compiled.body["layout"]), None, &LIMITS).expect("a PDF");
        // `nowrap` text is set with no-break spaces.
        let text = page_text(&pdf).replace('\u{a0}', " ");

        assert!(text.contains("Amount"), "{text}");
        assert!(text.contains("$1,010.00"), "{text}");
        assert!(text.contains("1 010,00 EUR"), "{text}");
    }

    #[test]
    fn html_whose_first_element_breaks_before_has_no_blank_first_page() {
        let pages = |html: &str| {
            let request = json!({ "version": 1, "html": html });
            let compiled =
                pressjet_html::compile(request.as_object().unwrap(), &crate::font_families())
                    .expect("compiled HTML");

            page_count(&generate(Some(&compiled.body["layout"]), None, &LIMITS).expect("a PDF"))
        };

        assert_eq!(pages("<p style='break-before: page'>Invoice</p><p>Total</p>"), 1);
        assert_eq!(
            pages("<div style='page-break-before: always'><h1>Invoice</h1><p>Total</p></div>"),
            1
        );
        assert_eq!(pages("<p>Cover</p><p style='break-before: page'>Invoice</p>"), 2);
    }

    #[test]
    fn the_same_layout_gives_the_same_bytes() {
        let layout = document(vec![node("text", json!({}), vec![json!("Stable output")])]);

        assert_eq!(
            generate(Some(&layout), None, &LIMITS).expect("a PDF"),
            generate(Some(&layout), None, &LIMITS).expect("a PDF")
        );
    }

    #[test]
    fn refuses_what_the_contract_does_not_name() {
        let refused = |layout: Value| generate(Some(&layout), None, &LIMITS).is_err();
        let mut executable = document(vec![]);

        executable["children"][0]["properties"]["render"] = json!("arbitrary code");

        assert!(refused(executable));
        assert!(refused(document(vec![node(
            "image",
            json!({ "src": "http://127.0.0.1/private" }),
            vec![]
        )])));
        assert!(refused(document(vec![node(
            "view",
            json!({ "style": { "display": "none" } }),
            vec![]
        )])));
        assert!(refused(document(vec![node(
            "view",
            json!({ "style": { "fontFamily": "Comic Sans" } }),
            vec![]
        )])));
        assert!(refused(document(vec![node(
            "view",
            json!({ "style": { "width": 100001 } }),
            vec![]
        )])));
        assert!(refused(document(vec![node("view", json!({}), vec![json!("loose text")])])));
        assert!(refused(document(vec![node("page", json!({}), vec![])])));
        assert!(refused(node("document", json!({}), vec![])));
        assert!(refused(node("page", json!({}), vec![])));
        assert!(generate(None, None, &LIMITS).is_err());
    }

    #[test]
    fn enforces_the_node_and_page_budgets() {
        let many_nodes =
            document((0..LIMITS.maximum_nodes).map(|_| node("view", json!({}), vec![])).collect());
        let many_pages = document(
            (0..12).map(|_| node("view", json!({ "style": { "height": 700 } }), vec![])).collect(),
        );

        assert!(generate(Some(&many_nodes), None, &LIMITS).is_err());
        assert!(generate(Some(&many_pages), None, &LIMITS).is_err());
    }

    #[test]
    fn straight_signature_rule_paints_only_its_ink_band() {
        let rule = node(
            "view",
            json!({ "style": { "width": 220, "height": 54, "borderBottomWidth": 0.75 } }),
            vec![],
        );
        let pdf = generate(Some(&document(vec![rule])), None, &LIMITS).expect("a PDF");
        let doc = lopdf::Document::load_mem(&pdf).expect("a readable PDF");
        let content = doc.get_and_decode_page_content(doc.get_pages()[&1]).expect("page content");
        // A full-area clip with coincident edges can leave hairlines in PDF readers.
        assert!(!content.operations.iter().any(|op| matches!(op.operator.as_str(), "W" | "W*")));
        let ys: Vec<_> = content
            .operations
            .iter()
            .filter(|op| matches!(op.operator.as_str(), "m" | "l"))
            .map(|op| op.operands[1].as_float().expect("coordinate"))
            .collect();
        assert!(ys.contains(&85.25) && ys.contains(&86.0));
        assert!(ys.iter().all(|&y| (85.25..=86.0).contains(&y)));
    }

    #[test]
    fn a_border_on_one_side_paints_inside_that_side_only() {
        // The view sits at (32, 32), 200 by 100 points.
        for (side, key) in
            [(0, "borderTop"), (1, "borderRight"), (2, "borderBottom"), (3, "borderLeft")]
        {
            let rule = node(
                "view",
                json!({ "style": { "width": 200, "height": 100, key: "2 solid #333333" } }),
                vec![],
            );
            let pdf = generate(Some(&document(vec![rule])), None, &LIMITS).expect("a PDF");
            let doc = lopdf::Document::load_mem(&pdf).expect("a readable PDF");
            let content = doc.get_and_decode_page_content(doc.get_pages()[&1]).expect("content");
            let points: Vec<(f32, f32)> = content
                .operations
                .iter()
                .filter(|op| matches!(op.operator.as_str(), "m" | "l"))
                .map(|op| {
                    let coordinate =
                        |index: usize| op.operands[index].as_float().expect("a number");
                    (coordinate(0), coordinate(1))
                })
                .collect();
            let inside = |(x, y): (f32, f32)| match side {
                0 => (32.0..=34.0).contains(&y),
                1 => (230.0..=232.0).contains(&x),
                2 => (130.0..=132.0).contains(&y),
                _ => (32.0..=34.0).contains(&x),
            };

            assert!(
                !content.operations.iter().any(|op| matches!(op.operator.as_str(), "W" | "W*"))
            );
            assert!(!points.is_empty() && points.into_iter().all(inside), "{key}");
        }
    }

    #[test]
    fn full_font_embedding_keeps_program_and_maps_original_glyphs() {
        use base64::Engine;
        let mut bytes = include_bytes!("../../fonts/Archivo_400Regular.ttf").to_vec();
        let record = bytes[12..].as_chunks::<16>().0.iter().find(|r| &r[..4] == b"OS/2").unwrap();
        let at = u32::from_be_bytes(record[8..12].try_into().unwrap()) as usize;
        bytes[at + 8..at + 10].copy_from_slice(&0x104u16.to_be_bytes());
        let fonts = json!([{"family":"Brand","src":base64::engine::general_purpose::STANDARD.encode(&bytes)}]);
        let layout = document(vec![node(
            "text",
            json!({"style":{"fontFamily":"Brand"}}),
            vec![json!("Zebra")],
        )]);
        let report = super::check::check_layout(Some(&layout), Some(&fonts), &LIMITS);
        assert_eq!(report["diagnostics"][0]["code"], "full_font_embedding", "{report}");
        let pdf = generate(Some(&layout), Some(&fonts), &LIMITS).unwrap();
        let doc = lopdf::Document::load_mem(&pdf).unwrap();
        assert!(
            doc.objects.values().filter_map(|o| o.as_stream().ok()).any(|s| s
                .decompressed_content()
                .ok()
                .as_ref()
                == Some(&bytes))
        );
        assert!(
            doc.objects
                .values()
                .filter_map(|o| o.as_dict().ok())
                .any(|d| d.get(b"CIDToGIDMap").is_ok_and(|m| m.as_reference().is_ok()))
        );
        assert!(doc.extract_text(&[1]).unwrap().contains("Zebra"));
    }

    #[test]
    fn a_request_font_is_matched_by_family_weight_and_style() {
        use base64::Engine;

        let bold = base64::engine::general_purpose::STANDARD
            .encode(include_bytes!("../../fonts/Archivo_700Bold.ttf"));
        let fonts = json!([{ "family": "Brand", "src": bold }]);
        let text = |style: Value| node("text", json!({ "style": style }), vec![json!("Brand")]);
        let layout = document(vec![
            text(json!({ "fontFamily": "Brand", "fontWeight": "bold" })),
            text(
                json!({ "fontFamily": "Missing, Brand", "fontWeight": 300, "fontStyle": "italic" }),
            ),
        ]);
        let pdf = generate(Some(&layout), Some(&fonts), &LIMITS).expect("a PDF");

        assert!(pdf.windows(12).any(|window| window == b"Archivo-Bold"));
        assert!(generate(Some(&layout), None, &LIMITS).is_err());
        assert!(
            generate(Some(&layout), Some(&json!([{ "family": "Brand", "src": "AAAA" }])), &LIMITS)
                .is_err()
        );
        assert!(
            generate(Some(&layout), Some(&json!([{ "src": bold, "url": "x" }])), &LIMITS).is_err()
        );
    }

    #[test]
    fn text_links_emit_url_and_destination_annotations() {
        let link = |href: &str, text: &str| {
            node(
                "text",
                json!({ "href": href }),
                vec![node("text", json!({ "style": { "fontWeight": "bold" } }), vec![json!(text)])],
            )
        };
        let layout = document(vec![
            node(
                "text",
                json!({}),
                vec![
                    link("https://example.org/manual", "Manual"),
                    json!(" "),
                    link("#chapter", "Chapter"),
                    link("#missing", "Missing"),
                ],
            ),
            node("text", json!({ "id": "chapter", "break": true }), vec![json!("Chapter title")]),
        ]);
        let pdf = generate(Some(&layout), None, &LIMITS).expect("a PDF");
        let pdf = lopdf::Document::load_mem(&pdf).expect("readable PDF");
        let links = pdf.get_page_annotations(pdf.get_pages()[&1]).expect("link annotations");
        assert_eq!(links.len(), 2);
        let url = links[0].get(b"A").unwrap().as_dict().unwrap().get(b"URI").unwrap();
        assert_eq!(url.as_str().unwrap(), b"https://example.org/manual");
        assert!(links[1].has(b"Dest"));
        assert!(
            generate(Some(&document(vec![link("javascript:alert(1)", "Unsafe")])), None, &LIMITS,)
                .is_err()
        );
    }

    /// A digest of everything a render draws: the PDF as lopdf saves it again, with the producer
    /// version, the metadata stream and the file identifier left out, since a release changes
    /// them and nothing else.
    fn rendering_digest(pdf: &[u8]) -> String {
        use lopdf::Object;
        use sha2::{Digest, Sha256};

        let producer = format!("Pressjet {}", env!("CARGO_PKG_VERSION"));
        let mut document = lopdf::Document::load_mem(pdf).expect("a readable PDF");
        document.trailer.remove(b"ID");
        for object in document.objects.values_mut() {
            if let Object::Stream(stream) = object
                && stream
                    .dict
                    .get(b"Type")
                    .and_then(Object::as_name)
                    .is_ok_and(|name| name == b"Metadata")
            {
                stream.set_plain_content(Vec::new());
            } else if let Ok(dictionary) = object.as_dict_mut()
                && dictionary
                    .get(b"Producer")
                    .and_then(Object::as_str)
                    .is_ok_and(|value| value == producer.as_bytes())
            {
                dictionary.set("Producer", Object::string_literal("Pressjet"));
            }
        }
        let mut bytes = Vec::new();
        document.save_to(&mut bytes).expect("a saved PDF");

        Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn many_translucent_svg_shapes_render_the_bytes_they_did_before() {
        let circles: String = (0..1_100)
            .map(|i| {
                format!(
                    "<circle cx='{}' cy='{}' r='4' opacity='0.7' fill='#2563eb'/>",
                    i * 37 % 400,
                    i * 53 % 300
                )
            })
            .collect();
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='400' height='300'>{circles}</svg>"
        );
        let graphic = node("svg", json!({ "src": svg }), vec![]);
        let pdf = generate(Some(&document(vec![graphic])), None, &LIMITS).expect("a PDF");

        // What main renders for this document.
        assert_eq!(
            rendering_digest(&pdf),
            "c7e3762542cde98e23737e492f2413a5e3df01fa714f433b0c67c728706bc559"
        );
    }

    #[test]
    fn namespaced_attributes_in_a_first_profile_svg_render_as_before() {
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' xml:base='https://example.org/' width='40' height='40'><g xml:id='mark' xlink:title='Logo'><rect width='30' height='20' fill='#0ea5e9'/><circle cx='30' cy='30' r='8' fill='#be123c' xlink:title='Dot'/></g></svg>";
        let graphic = node("svg", json!({ "src": svg }), vec![]);
        let pdf = generate(Some(&document(vec![graphic])), None, &LIMITS).expect("a PDF");

        // What main renders for this document.
        assert_eq!(
            rendering_digest(&pdf),
            "67e52de9d2ddd1811cc008269f6316e7f376e21b4f30de6732a318e81cd301d9"
        );
    }

    #[test]
    fn svg_references_outside_the_svg_draw_as_before() {
        // Accepted before the wider profile: usvg reads nothing outside the SVG, and the rectangle
        // falls back to black. The expected content is the page main renders for this document.
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='40'><rect width='40' height='40' fill='url(https://example.org/p.svg#g)'/><path href='https://example.org/' d='M0 0 L9 9' stroke='red'/></svg>";
        let graphic = node("svg", json!({ "src": svg }), vec![]);
        let pdf = generate(Some(&document(vec![graphic])), None, &LIMITS).expect("a PDF");
        let pdf = lopdf::Document::load_mem(&pdf).unwrap();
        let content = pdf.get_page_content(pdf.get_pages()[&1]);

        assert_eq!(
            String::from_utf8(content).unwrap(),
            "q 32 760 m 580 760 l 580 760 580 760 580 760 c 580 212 l 580 212 580 212 580 212 c 32 212 l 32 212 32 212 32 212 c 32 760 l 32 760 32 760 32 760 c\nh\nW\nn\nq 32 760 m 580 760 l 580 212 l 32 212 l\nh\nW\nn\nq 13.7 0 0 -13.7 32 760 cm 0 0 0 rg 0 0 m 40 0 l 40 40 l 0 40 l\nh\nf\nQ\nq 13.7 0 0 -13.7 32 760 cm 1 0 0 RG 4 M 0 0 m 9 9 l\nS\nQ\nQ\nQ\n"
        );
    }

    #[test]
    fn an_editor_style_sheet_over_many_paths_renders() {
        use std::collections::HashSet;

        // What drawing editors write: a class per color with a fill, a stroke and its width, and
        // 1,400 paths that each name one of the 60 classes.
        let classes: String = (0..60)
            .map(|class| {
                format!(
                    ".cls-{class}{{fill:#{:06x};stroke:#1f2937;stroke-width:0.5}}",
                    class * 0x040404
                )
            })
            .collect();
        let paths: String = (0..1_400)
            .map(|path| {
                let (left, top) = (path % 40 * 8, path / 40 * 8);
                format!("<path class='cls-{}' d='M{left} {top}h6v6h-6z'/>", path % 60)
            })
            .collect();
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 320 280'><style>{classes}</style>{paths}</svg>"
        );
        let graphic = node("svg", json!({ "src": svg }), vec![]);
        let pdf = generate(Some(&document(vec![graphic])), None, &LIMITS).expect("a PDF");
        let pdf = lopdf::Document::load_mem(&pdf).unwrap();
        let content = pdf.get_page_content(pdf.get_pages()[&1]);
        let operations = lopdf::content::Content::decode(&content).unwrap().operations;

        // Each path is filled and stroked with the colors of its class.
        let painted = operations.iter().filter(|op| op.operator == "B").count();
        assert_eq!(painted, 1_400);
        let fills: HashSet<String> = operations
            .iter()
            .filter(|op| op.operator == "rg")
            .map(|op| format!("{:?}", op.operands))
            .collect();
        assert_eq!(fills.len(), 60);
    }

    #[test]
    fn svg_nodes_paint_vectors_and_refuse_embedded_images() {
        let graphic = |source: &str| node("svg", json!({ "src": source }), vec![]);
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='96' height='40'>
            <g transform='translate(4 3)'><path fill='red' d='M 0 0 C 10 0 20 10 20 20 Z'/></g>
            </svg>";
        let pdf = generate(Some(&document(vec![graphic(svg)])), None, &LIMITS).unwrap();
        let pdf = lopdf::Document::load_mem(&pdf).unwrap();
        let content = pdf.get_page_content(pdf.get_pages()[&1]);
        let parsed = lopdf::content::Content::decode(&content).unwrap();
        assert!(parsed.operations.iter().any(|op| op.operator == "c"));
        assert!(parsed.operations.iter().any(|op| op.operator == "f"));
        assert!(!pdf.objects.values().any(|object| {
            object.as_stream().ok().is_some_and(|stream| {
                stream.dict.get(b"Subtype").ok().and_then(|value| value.as_name().ok())
                    == Some(b"Image")
            })
        }));

        let external = "<svg xmlns='http://www.w3.org/2000/svg'><image href='https://example.org/img.png'/></svg>";
        assert!(generate(Some(&document(vec![graphic(external)])), None, &LIMITS).is_err());
    }

    /// Page 1 of a document whose only child is an svg node with `src`, `width` by `height` points
    /// at (32, 32), at 72 pixels per inch.
    fn painted_svg(source: &str, width: f32, height: f32) -> image::RgbImage {
        let svg = node(
            "svg",
            json!({ "src": source, "style": { "width": width, "height": height } }),
            vec![],
        );
        let pdf = generate(Some(&document(vec![svg])), None, &LIMITS).expect("a PDF");
        let preview = crate::preview_pdf_pages(&pdf, 1, 1, 1.0, &LIMITS).expect("a preview");

        image::load_from_memory(&preview.pages[0].png).expect("a PNG").to_rgb8()
    }

    #[test]
    fn svg_gradients_fill_through_clip_paths_and_styles() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40">
      <defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient>
      <clipPath id="c"><circle cx="20" cy="20" r="18"/></clipPath><rect id="r" width="40" height="40"/></defs>
      <style>.a{fill:url(#g)}</style><use href="#r" class="a" clip-path="url(#c)"/></svg>"##;
        // Three points to the unit: the circle is centered at (92, 92) with a radius of 54.
        let image = painted_svg(svg, 120.0, 120.0);
        let pixel = |x: u32, y: u32| image.get_pixel(x, y).0;

        // Outside the circle, in the square's corners, the page stays white.
        assert_eq!(pixel(36, 36), [255, 255, 255]);
        assert_eq!(pixel(148, 148), [255, 255, 255]);
        let [red, green, blue] = pixel(52, 92);
        assert!(red > 190 && green < 40 && blue < 80, "{:?}", pixel(52, 92));
        let [red, green, blue] = pixel(132, 92);
        assert!(blue > 190 && green < 40 && red < 80, "{:?}", pixel(132, 92));
        let [red, green, blue] = pixel(92, 92);
        assert!((100..=160).contains(&red) && green < 40 && (100..=160).contains(&blue));

        // A radial gradient in user space, under a group transform.
        let radial = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40">
      <radialGradient id="r" gradientUnits="userSpaceOnUse" cx="10" cy="10" r="10">
      <stop offset="0.5" stop-color="#0f0"/><stop offset="0.5" stop-color="#000" stop-opacity="0"/></radialGradient>
      <g transform="translate(10 10)"><rect width="20" height="20" fill="url(#r)"/></g></svg>"##;
        let image = painted_svg(radial, 120.0, 120.0);
        assert_eq!(image.get_pixel(92, 92).0, [0, 255, 0]);
        assert_eq!(image.get_pixel(92 + 24, 92).0, [255, 255, 255]);
    }

    /// The text lopdf extracts from page 1.
    fn page_text(pdf: &[u8]) -> String {
        lopdf::Document::load_mem(pdf).expect("a readable PDF").extract_text(&[1]).expect("text")
    }

    #[test]
    fn to_unicode_distinguishes_same_outline_different_source() {
        let source = "BASC™-3 TM © office fi ﬁ é e\u{301} é";
        let layout = document(vec![node("text", json!({}), vec![json!(source)])]);
        let pdf = generate(Some(&layout), None, &LIMITS).unwrap();
        assert_eq!(page_text(&pdf).trim(), source);
    }

    #[test]
    fn svg_text_is_set_by_the_engine_and_stays_text() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="40"><text x="10" y="20">Total 42</text></svg>"#;
        let graphic = node("svg", json!({ "src": svg, "alt": "Total 42" }), vec![]);
        let pdf = generate(Some(&document(vec![graphic.clone()])), None, &LIMITS).unwrap();

        assert!(page_text(&pdf).contains("Total 42"), "{}", page_text(&pdf));
        let parsed = lopdf::Document::load_mem(&pdf).unwrap();
        let content = parsed.get_page_content(parsed.get_pages()[&1]);
        let content = lopdf::content::Content::decode(&content).unwrap();
        assert!(content.operations.iter().any(|op| op.operator == "TJ" || op.operator == "Tj"));

        let heading = node("text", json!({ "role": "heading", "level": 1 }), vec![json!("Totals")]);
        let mut layout = document(vec![heading, graphic]);
        layout["properties"] =
            json!({ "title": "Fixture", "lang": "en", "conformance": "pdf-ua-1" });
        let pdf = generate(Some(&layout), None, &LIMITS).expect("an accessible PDF");
        assert!(page_text(&pdf).contains("Total 42"));
    }

    #[test]
    fn html_gradients_shadows_and_inline_svg_text_render_through_the_engine() {
        let chart = "<svg width='120' height='40'><style>.v { font-weight: bold }</style>\
            <rect width='120' height='40' fill='#eef'/>\
            <text x='4' y='24' font-size='12' class='v'>Total 42</text></svg>";
        let html = format!(
            "<div style='background: linear-gradient(to right, #0ea5e9 0, #6366f1 100%) #fff;\
             box-shadow: 0 4px 12px rgba(0,0,0,.25), 0 1px 2px; padding: 8px'>{chart}</div>\
             <p style='background-image: radial-gradient(circle at 25% 75%, #fff, currentcolor)'>\
             Sales {chart} this year</p>"
        );
        let request = json!({ "version": 1, "html": html });
        let compiled =
            pressjet_html::compile(request.as_object().unwrap(), &crate::font_families())
                .expect("compiled HTML");
        let body = compiled.body.to_string();

        assert!(compiled.diagnostics.list.is_empty(), "{:?}", compiled.diagnostics.list);
        assert_eq!(body.matches("\"type\":\"svg\"").count(), 2, "{body}");
        let pdf = generate(Some(&compiled.body["layout"]), None, &LIMITS).expect("a PDF");

        assert_eq!(page_text(&pdf).matches("Total 42").count(), 2, "{}", page_text(&pdf));
    }

    /// Whatever paint values the HTML compiler writes, the native style takes: a value it cannot
    /// write is reported as ignored, and the document still renders.
    #[test]
    fn html_paint_values_at_the_edges_never_stop_a_document() {
        let declarations = [
            "background-image: linear-gradient(-90deg, red, blue)",
            "background-image: linear-gradient(1e3deg, red, blue)",
            "background-image: linear-gradient(1e39deg, red, blue)",
            "background-image: linear-gradient(-0.75turn, red, blue)",
            "background-image: linear-gradient(TO LEFT TOP, red, blue)",
            "background-image: linear-gradient(to left left, red, blue)",
            "background-image: radial-gradient(ellipse farthest-corner at right 30%, red, blue)",
            "background-image: radial-gradient(at center top, red 0, blue)",
            "background-image: radial-gradient(at 30% left, red, blue)",
            "background-image: linear-gradient(rgb(0 0 0 / 50%), hsl(120 50% 50%) 100%)",
            "background-image: linear-gradient(red +50%, blue 1e1%)",
            "background-image: linear-gradient(red 0%, blue 100.5%)",
            "background-image: linear-gradient(red , , blue)",
            "background-image: linear-gradient(red, blue",
            "background-image: linear-gradient(red, blue))",
            "color: notacolor; background-image: linear-gradient(currentcolor, blue)",
            "box-shadow: 0 0 64pt red",
            "box-shadow: 1000pt -1000pt",
            "box-shadow: 0 0 0 0 transparent",
            "box-shadow: currentcolor 1px 1px",
            "box-shadow: 1px 1px 1em",
            "box-shadow: -.5px +.5px 0.5rem 1px rgb(0 0 0 / 50%)",
            "box-shadow: 1px 1px 1px 1px 1px",
            "box-shadow: 1px red 1px",
            "box-shadow: 1px 1px auto",
            "color: notacolor; box-shadow: 1px 1px",
        ];

        for declaration in declarations {
            let html = format!("<div style='height: 20pt; {declaration}'>x</div>");
            let request = json!({ "version": 1, "html": html });
            let compiled =
                pressjet_html::compile(request.as_object().unwrap(), &crate::font_families())
                    .expect("compiled HTML");

            generate(Some(&compiled.body["layout"]), None, &LIMITS)
                .unwrap_or_else(|error| panic!("{declaration}: {error:?}"));
        }
    }

    #[test]
    fn svg_text_follows_anchors_transforms_and_spans() {
        // Red text centered on x = 50 inside a 100-unit-wide svg drawn 200 points wide.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50">
          <g transform="translate(0 10)"><text x="50" y="20" font-size="16" text-anchor="middle" fill="#f00">MMM<tspan fill="#00f">MMM</tspan></text></g></svg>"##;
        let image = painted_svg(svg, 200.0, 100.0);
        let columns = |wanted: fn([u8; 3]) -> bool| {
            let mut columns = (u32::MAX, 0);
            for (x, y, pixel) in image.enumerate_pixels() {
                if (32..132).contains(&y) && wanted(pixel.0) {
                    columns = (columns.0.min(x), columns.1.max(x));
                    assert!((32 + 20..32 + 62).contains(&y), "ink at ({x}, {y})");
                }
            }
            columns
        };
        let red = columns(|[red, green, blue]| red > 200 && green < 80 && blue < 80);
        let blue = columns(|[red, green, blue]| blue > 200 && green < 80 && red < 80);
        assert!(red.1 < blue.0, "{red:?} {blue:?}");
        // The two spans together are centered on the anchor, at 32 + 100 points.
        let middle = (red.0 + blue.1) / 2;
        assert!((128..=136).contains(&middle), "{red:?} {blue:?}");
    }

    #[test]
    fn svg_text_fonts_resolve_like_text_node_fonts() {
        use base64::Engine;

        let svg = |family: &str, weight: &str| {
            let source = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="40"><text x="1" y="20" font-family="{family}" font-weight="{weight}">Mark</text></svg>"#
            );
            node("svg", json!({ "src": source }), vec![])
        };
        let fonts_of = |layout: &Value, fonts: Option<&Value>| {
            let pdf = generate(Some(layout), fonts, &LIMITS).expect("a PDF");
            let document = lopdf::Document::load_mem(&pdf).unwrap();
            let mut names: Vec<String> = document
                .objects
                .values()
                .filter_map(|object| {
                    let dictionary = object.as_dict().ok()?;
                    (dictionary.get(b"Type").ok()?.as_name().ok()? == b"FontDescriptor").then(
                        || {
                            let name = dictionary.get(b"FontName").unwrap().as_name().unwrap();
                            let name = String::from_utf8_lossy(name);
                            // Drop the subset tag.
                            name.split_once('+').map_or(&*name, |(_, name)| name).to_owned()
                        },
                    )
                })
                .collect();
            names.sort();
            names
        };

        let layout = document(vec![
            svg("'Courier New', monospace", "normal"),
            svg("Georgia, serif", "bold"),
            svg("Nowhere", "400"),
        ]);
        assert_eq!(
            fonts_of(&layout, None),
            ["LiberationMono", "LiberationSans", "LiberationSerif-Bold"]
        );

        // A request font is found by its family, and a face a text node also uses is embedded once.
        let bold = base64::engine::general_purpose::STANDARD
            .encode(include_bytes!("../../fonts/Archivo_700Bold.ttf"));
        let fonts = json!([{ "family": "Brand", "src": bold }]);
        let text =
            node("text", json!({ "style": { "fontFamily": "Helvetica" } }), vec![json!("Mark")]);
        let layout = document(vec![svg("Brand", "bold"), svg("Arial, sans-serif", "400"), text]);
        let names = fonts_of(&layout, Some(&fonts));
        assert_eq!(names, ["Archivo-Bold", "LiberationSans"]);
    }

    #[test]
    fn image_links_include_annotation_labels_in_accessible_pdfs() {
        use base64::{Engine, engine::general_purpose::STANDARD};

        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(10, 10, image::Rgb([0, 0, 0]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let logo = node(
            "image",
            json!({
                "src": STANDARD.encode(bytes.into_inner()),
                "alt": "PressJet documentation",
                "href": "https://pressjet.dev/",
                "style": { "width": 32, "height": 32 }
            }),
            vec![],
        );
        for profile in ["standard", "pdf-ua-1", "pdf-ua-2"] {
            let mut layout = document(vec![
                node(
                    "text",
                    json!({ "role": "heading", "level": 1 }),
                    vec![json!("Linked artwork")],
                ),
                logo.clone(),
                node(
                    "text",
                    json!({ "href": "https://pressjet.dev/" }),
                    vec![json!("Open the guide")],
                ),
            ]);
            layout["properties"] = json!({ "title": "Fixture", "lang": "en" });
            if profile != "standard" {
                layout["properties"]["conformance"] = json!(profile);
            }
            let pdf = generate(Some(&layout), None, &LIMITS)
                .unwrap_or_else(|error| panic!("{profile}: {error}"));
            let pdf = lopdf::Document::load_mem(&pdf).unwrap();
            let links = pdf.get_page_annotations(pdf.get_pages()[&1]).unwrap();
            assert_eq!(links.len(), 2, "{profile}");
            for link in &links {
                let action = link.get(b"A").unwrap().as_dict().unwrap();
                assert_eq!(action.get(b"URI").unwrap().as_str().unwrap(), b"https://pressjet.dev/");
                assert_eq!(link.has(b"StructParent"), profile != "standard");
            }
            if profile != "standard" {
                assert_eq!(
                    links[0].get(b"Contents").unwrap().as_str().unwrap(),
                    b"PressJet documentation"
                );
            }
        }
    }

    #[test]
    fn a_transform_turns_the_painting_about_the_origin_and_leaves_layout_alone() {
        let stamp = |transform: &str| {
            node(
                "text",
                json!({ "style": { "width": 100, "height": 20, "transform": transform } }),
                vec![json!("DRAFT")],
            )
        };
        let turned =
            generate(Some(&document(vec![stamp("rotate(90deg)"), stamp("none")])), None, &LIMITS)
                .expect("a PDF");
        let doc = lopdf::Document::load_mem(&turned).expect("a readable PDF");
        let content = doc.get_and_decode_page_content(doc.get_pages()[&1]).expect("content");
        let quarter_turn = content.operations.iter().any(|op| {
            op.operator == "cm"
                && op
                    .operands
                    .iter()
                    .take(4)
                    .map(|operand| operand.as_float().unwrap_or(9.0).round())
                    .eq([0.0, -1.0, -1.0, 0.0])
        });

        // A quarter turn clockwise on the page, combined with the page's flip of the y axis.
        assert!(quarter_turn);
        assert!(generate(Some(&document(vec![stamp("spin(3)")])), None, &LIMITS).is_err());
        assert!(generate(Some(&document(vec![stamp("rotate(10px)")])), None, &LIMITS).is_err());
    }

    #[test]
    fn conformance_writes_archival_and_tagged_pdfs_and_says_what_is_missing() {
        let heading = node("text", json!({ "role": "heading", "level": 1 }), vec![json!("Lease")]);
        let body = node("text", json!({}), vec![json!("The Tenant shall pay the Rent.")]);
        let footer = node(
            "text",
            json!({ "fixed": true, "pageNumberText": "Page {pageNumber}", "style": { "position": "absolute", "bottom": 10 } }),
            vec![],
        );
        let mut layout = document(vec![footer, heading, body]);

        layout["properties"] = json!({ "title": "Lease", "lang": "en", "created": "2026-11-01", "conformance": ["pdf-a-2b", "pdf-ua-1"] });

        let pdf = generate(Some(&layout), None, &LIMITS).expect("a PDF");
        let has = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);

        assert!(has(b"StructTreeRoot") && has(b"Outlines") && has(b"pdfaid") && has(b"pdfuaid"));

        layout["properties"]["title"] = json!(null);
        layout["properties"].as_object_mut().expect("properties").remove("title");
        let refusal = generate(Some(&layout), None, &LIMITS).expect_err("no title");

        assert!(refusal.contains("conformance"), "{refusal}");

        layout["properties"] = json!({ "conformance": "pdf-a-2b" });
        assert!(generate(Some(&layout), None, &LIMITS).expect_err("no date").contains("created"));
        layout["properties"] = json!({ "conformance": "pdf-x" });
        assert!(generate(Some(&layout), None, &LIMITS).is_err());
    }

    #[test]
    fn headings_become_bookmarks_without_tagging() {
        let heading = |level: u8, text: &str| {
            node("text", json!({ "role": "heading", "level": level }), vec![json!(text)])
        };
        let layout =
            document(vec![heading(1, "Lease"), heading(2, "1. Parties"), heading(2, "2. Rent")]);
        let pdf = generate(Some(&layout), None, &LIMITS).expect("a PDF");
        let doc = lopdf::Document::load_mem(&pdf).expect("a readable PDF");
        let catalog = doc.catalog().expect("a catalog");

        assert!(catalog.get(b"Outlines").is_ok());
        assert!(catalog.get(b"StructTreeRoot").is_err());
    }

    #[test]
    fn barcodes_draw_as_vectors_and_refuse_what_they_cannot_hold() {
        let code = |format: &str, value: &str| {
            node(
                "barcode",
                json!({ "format": format, "value": value, "style": { "width": 90 } }),
                vec![],
            )
        };
        let codes = ["qr", "pdf417", "datamatrix", "code128"]
            .map(|format| code(format, "OH-2026-0417"))
            .to_vec();
        let pdf = generate(Some(&document(codes)), None, &LIMITS).expect("a PDF");
        let doc = lopdf::Document::load_mem(&pdf).expect("a readable PDF");

        assert!(
            doc.get_and_decode_page_content(doc.get_pages()[&1])
                .expect("content")
                .operations
                .iter()
                .any(|op| op.operator == "f")
        );
        assert!(generate(Some(&document(vec![code("ean", "1")])), None, &LIMITS).is_err());
        assert!(generate(Some(&document(vec![code("code128", "café")])), None, &LIMITS).is_err());
        assert!(
            generate(
                Some(&document(vec![node("barcode", json!({ "format": "qr" }), vec![])])),
                None,
                &LIMITS
            )
            .is_err()
        );
    }

    #[test]
    fn a_code_signed_for_one_key_scope_does_not_verify_for_another() {
        use crate::verification::{verify, verify_with_key_scope, with_verification_scope};

        let _ = crate::verification::install_verification_key(&[7; 32]);
        let mut layout =
            document(vec![node("view", json!({ "style": { "height": 100 } }), vec![])]);

        layout["properties"] = json!({ "verification": { "id": "OH-2026-0417" } });

        let code = |scope: Option<[u8; 8]>| {
            with_verification_scope(scope, || {
                let stamped =
                    crate::verification::stamp(Some(&layout)).expect("a stamped document");
                let built =
                    super::tree::build(Some(&stamped), &LIMITS, None).expect("a valid layout");
                let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;

                fn find(node: &crate::layout::tree::Node) -> Option<String> {
                    node.barcode
                        .as_ref()
                        .map(|barcode| barcode.value.clone())
                        .or_else(|| node.children.iter().find_map(find))
                }

                find(&pages[0].node).expect("a verification code")
            })
        };
        let first = code(Some(*b"tenant-a"));
        let (first_scope, second_scope) = ("74656e616e742d61", "74656e616e742d62");
        let answer = verify(&first, None, Some(&layout));

        assert!(first.contains(&format!(":1/1:{first_scope}:")), "{first}");
        assert_eq!(
            (answer["valid"].clone(), answer["signature"].clone(), answer["keyScope"].clone()),
            (json!(true), json!("valid"), json!(first_scope))
        );
        assert_eq!(answer.get("legacy"), None);
        assert_eq!(
            verify_with_key_scope(&first, None, None, Some(first_scope))["valid"],
            json!(true)
        );

        // Asked for another key's codes, the verifier refuses this one.
        let other = verify_with_key_scope(&first, None, None, Some(second_scope));

        assert_eq!(
            (other["valid"].clone(), other["reason"].clone()),
            (json!(false), json!("scope"))
        );

        // Naming another scope breaks the signature.
        let moved = verify(&first.replace(first_scope, second_scope), None, None);

        assert_eq!(
            (moved["valid"].clone(), moved["signature"].clone()),
            (json!(false), json!("invalid"))
        );
        assert_ne!(code(Some(*b"tenant-b")), first);

        // A caller without signed codes gets the code unsigned, which the installed key refuses.
        let unsigned = code(None);
        let refused = verify(&unsigned, None, Some(&layout));

        assert_eq!(unsigned.matches(':').count(), 3, "{unsigned}");
        assert_eq!(
            (refused["valid"].clone(), refused["reason"].clone()),
            (json!(false), json!("unsigned"))
        );
    }

    #[test]
    fn a_verification_code_on_every_page_signs_and_matches_its_source() {
        let _ = crate::verification::install_verification_key(&[7; 32]);
        let filler = node("view", json!({ "style": { "height": 500 } }), vec![]);
        let mut layout = document(vec![filler.clone(), filler]);

        layout["properties"] = json!({ "verification": { "id": "OH-2026-0417", "url": "https://verify.example/v/{id}" } });

        let stamped = crate::verification::stamp(Some(&layout)).expect("a stamped document");
        let built = super::tree::build(Some(&stamped), &LIMITS, None).expect("a valid layout");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        let value = |page: &super::paginate::LaidPage| {
            fn find(node: &crate::layout::tree::Node) -> Option<String> {
                node.barcode
                    .as_ref()
                    .map(|barcode| barcode.value.clone())
                    .or_else(|| node.children.iter().find_map(find))
            }

            find(&page.node).expect("a verification code")
        };

        assert_eq!(pages.len(), 2);
        assert!(value(&pages[1]).contains("p=2/2"));

        let answer = crate::verification::verify(&value(&pages[1]), None, Some(&layout));

        assert_eq!(
            (answer["valid"].clone(), answer["signature"].clone()),
            (json!(true), json!("valid"))
        );

        let forged = value(&pages[1]).replace("p=2/2", "p=2/3");

        assert_eq!(crate::verification::verify(&forged, None, None)["signature"], json!("invalid"));
        assert!(generate(Some(&layout), None, &LIMITS).is_ok());

        layout["properties"]["verification"]["position"] = json!("middle");
        assert!(generate(Some(&layout), None, &LIMITS).is_err());
    }

    #[test]
    fn draws_every_border_style_and_image_fit() {
        let mut bytes = Vec::new();

        image::RgbImage::from_pixel(20, 10, image::Rgb([30, 120, 200]))
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .expect("a PNG");

        let png = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes);

        let circle = |style: &str| {
            node(
                "view",
                json!({ "style": { "width": 16, "height": 16, "borderRadius": 8, "borderWidth": 0.8, "borderStyle": style, "borderColor": "#101923", "backgroundColor": "#FFFFFF" } }),
                vec![],
            )
        };

        let picture = |fit: &str| {
            node(
                "image",
                json!({ "src": png.as_str(), "style": { "width": 40, "height": 40, "objectFit": fit, "objectPosition": "left" } }),
                vec![],
            )
        };

        let layout = document(vec![
            node(
                "view",
                json!({ "style": { "flexDirection": "row", "gap": 8 } }),
                vec![circle("solid"), circle("dashed"), circle("dotted")],
            ),
            node(
                "view",
                json!({ "style": { "borderTopWidth": 2, "borderBottomWidth": 1, "borderTopColor": "red", "height": 10 } }),
                vec![],
            ),
            node(
                "view",
                json!({ "style": { "flexDirection": "row" } }),
                ["fill", "contain", "cover", "none", "scale-down"].map(picture).to_vec(),
            ),
        ]);

        assert_eq!(page_count(&generate(Some(&layout), None, &LIMITS).expect("a PDF")), 1);
    }

    /// Page 1 of a document whose only child is a 200 by 100 view at (32, 32) with `style`, at
    /// 72 pixels per inch.
    fn painted_view(style: Value) -> image::RgbImage {
        let mut style = style;
        style["width"] = json!(200);
        style["height"] = json!(100);
        let pdf = generate(
            Some(&document(vec![node("view", json!({ "style": style }), vec![])])),
            None,
            &LIMITS,
        )
        .expect("a PDF");
        let preview = crate::preview_pdf_pages(&pdf, 1, 1, 1.0, &LIMITS).expect("a preview");

        image::load_from_memory(&preview.pages[0].png).expect("a PNG").to_rgb8()
    }

    #[test]
    fn a_linear_gradient_paints_the_background_from_its_first_color_to_its_last() {
        let image =
            painted_view(json!({ "backgroundImage": "linear-gradient(90deg, #ff0000, #0000ff)" }));
        let pixel = |x: u32| image.get_pixel(32 + x, 32 + 50).0;
        let [red, _, blue] = pixel(10);
        assert!(red > 200 && blue < 60, "{:?}", pixel(10));
        let [red, _, blue] = pixel(190);
        assert!(blue > 200 && red < 60, "{:?}", pixel(190));
        let [red, _, blue] = pixel(100);
        assert!((100..=160).contains(&red) && (100..=160).contains(&blue), "{:?}", pixel(100));
    }

    #[test]
    fn a_gradient_keeps_hard_edges_and_the_rounded_box_and_paints_over_the_background_color() {
        let image = painted_view(json!({
            "backgroundColor": "#00ff00",
            "backgroundImage": "linear-gradient(to right, #ff0000 50%, rgba(0, 0, 255, 0) 50%)",
            "borderRadius": 30,
        }));
        let pixel = |x: u32, y: u32| image.get_pixel(32 + x, 32 + y).0;

        assert_eq!(pixel(96, 50), [255, 0, 0]);
        // Past the edge the gradient is transparent, so the background color shows.
        assert_eq!(pixel(104, 50), [0, 255, 0]);
        // Outside the rounded corner the page stays white.
        assert_eq!(pixel(2, 2), [255, 255, 255]);

        let image = painted_view(
            json!({ "backgroundImage": "radial-gradient(circle at 25% 50%, #0000ff 20%, #ffffff 20%)" }),
        );
        assert_eq!(image.get_pixel(32 + 50, 32 + 50).0, [0, 0, 255]);
        assert_eq!(image.get_pixel(32 + 150, 32 + 50).0, [255, 255, 255]);
    }

    #[test]
    fn an_invalid_gradient_is_refused_with_its_reason_and_place() {
        let view = node(
            "view",
            json!({ "style": { "backgroundImage": "conic-gradient(red, blue)" } }),
            vec![],
        );
        let refusal = generate(Some(&document(vec![view])), None, &LIMITS).unwrap_err();

        assert!(
            refusal.contains("Use linear-gradient or radial-gradient at /children/0/children/0/properties/style/backgroundImage"),
            "{refusal}"
        );
    }

    #[test]
    fn a_fade_to_transparent_keeps_its_color_as_browsers_do() {
        let image = painted_view(
            json!({ "backgroundImage": "linear-gradient(90deg, #ff0000, transparent)" }),
        );
        let [red, green, blue] = image.get_pixel(32 + 100, 32 + 50).0;

        // Half of red over the white page, not half of a red that darkens towards black.
        assert!(
            red > 240 && (115..=140).contains(&green) && (115..=140).contains(&blue),
            "{red} {green} {blue}"
        );
    }

    #[test]
    fn a_blurred_shadow_darkens_the_page_around_the_box_and_not_under_it() {
        let image =
            painted_view(json!({ "backgroundColor": "#ffffff", "boxShadow": "0 0 8pt #000000" }));
        // 4 points below the bottom edge, half a blur out: darker than the page, lighter than black.
        let [red, green, blue] = image.get_pixel(32 + 100, 32 + 100 + 4).0;

        assert!((100..250).contains(&red) && red == green && green == blue, "{red} {green} {blue}");
        assert_eq!(image.get_pixel(32 + 100, 32 + 100 + 12).0, [255, 255, 255]);

        // Without a background the box shows the page: the shadow is not painted under it.
        let image = painted_view(json!({ "boxShadow": "0 0 8pt #000000, 10pt 10pt #ff0000" }));
        assert_eq!(image.get_pixel(32 + 100, 32 + 50).0, [255, 255, 255]);
        // The sharp shadow is the box moved by its offsets, under the blurred one written first.
        assert_eq!(image.get_pixel(32 + 209, 32 + 50).0, [255, 0, 0]);
        assert_eq!(image.get_pixel(32 + 100, 32 + 109).0, [255, 0, 0]);
        let [red, green, blue] = image.get_pixel(32 + 204, 32 + 50).0;
        assert!(red < 255 && red > 150 && green == 0 && blue == 0, "{red} {green} {blue}");
    }

    /// The image XObjects of `pdf` that have a soft mask.
    fn masked_images(pdf: &[u8]) -> usize {
        let pdf = lopdf::Document::load_mem(pdf).expect("a readable PDF");

        pdf.objects
            .values()
            .filter_map(|object| object.as_stream().ok())
            .filter(|stream| {
                stream.dict.get(b"Subtype").and_then(|subtype| subtype.as_name()).ok()
                    == Some(b"Image".as_slice())
                    && stream.dict.has(b"SMask")
            })
            .count()
    }

    #[test]
    fn the_same_shadow_on_500_rows_is_one_mask_image() {
        let row = node(
            "view",
            json!({ "style": { "height": 6, "backgroundColor": "#ffffff", "borderRadius": 2,
                               "boxShadow": "0 1pt 3pt rgba(15, 23, 42, 0.25)" } }),
            vec![],
        );
        let page = node(
            "page",
            json!({ "size": "LETTER", "style": { "padding": 32, "gap": 6 } }),
            vec![row; 500],
        );
        let layout = node("document", json!({ "title": "Rows" }), vec![page]);
        let limits = Limits { maximum_pages: 40, ..LIMITS };
        let pdf = generate(Some(&layout), None, &limits).unwrap_or_else(|error| panic!("{error}"));

        assert!(page_count(&pdf) > 1);
        assert_eq!(masked_images(&pdf), 1);
    }

    #[test]
    fn shadows_of_one_size_in_any_color_or_opacity_share_one_mask() {
        let card = |shadow: &str, opacity: f64| {
            node(
                "view",
                json!({ "style": { "height": 40, "backgroundColor": "#ffffff", "opacity": opacity,
                                   "boxShadow": shadow } }),
                vec![],
            )
        };
        let cards = vec![
            card("0 0 8pt #ff0000", 1.0),
            card("0 0 8pt rgba(0, 0, 255, 0.5)", 1.0),
            card("0 0 8pt #00ff00", 0.5),
        ];
        let pdf = generate(Some(&document(cards)), None, &LIMITS)
            .unwrap_or_else(|error| panic!("{error}"));

        assert_eq!(masked_images(&pdf), 1);

        // Each shadow keeps its own color through the shared mask.
        let image =
            painted_view(json!({ "backgroundColor": "#ffffff", "boxShadow": "0 0 8pt #ff0000" }));
        let [red, green, blue] = image.get_pixel(32 + 100, 32 + 100 + 4).0;
        assert!(red == 255 && green < 250 && green == blue, "{red} {green} {blue}");
        let image = painted_view(json!({ "backgroundColor": "#ffffff", "opacity": 0.5,
                                         "boxShadow": "0 0 8pt #0000ff" }));
        let [red, green, blue] = image.get_pixel(32 + 100, 32 + 100 + 4).0;
        assert!(blue == 255 && red < 250 && red == green, "{red} {green} {blue}");
    }

    #[test]
    fn each_part_of_a_shadowed_box_split_over_two_pages_paints_its_own_shadow() {
        let block = node("view", json!({ "style": { "height": 500 } }), vec![]);
        let card = node(
            "view",
            json!({ "style": { "backgroundColor": "#ffffff", "borderRadius": 8,
                               "boxShadow": "0 2pt 6pt rgba(0, 0, 0, 0.3)" } }),
            vec![block.clone(), block],
        );
        let pdf = generate(Some(&document(vec![card])), None, &LIMITS)
            .unwrap_or_else(|error| panic!("{error}"));
        let parsed = lopdf::Document::load_mem(&pdf).expect("a readable PDF");

        assert_eq!(page_count(&pdf), 2);
        for (number, page) in parsed.get_pages() {
            let content = parsed.get_page_content(page);

            assert!(content.windows(3).any(|operator| operator == b" Do"), "page {number}");
        }
    }

    /// The pointer, severity and count of each `shadow_budget` finding `check` reports for
    /// `layout`.
    fn shadows_left_out(layout: &Value) -> Vec<(String, String, u64)> {
        let limits = Limits { maximum_pages: 40, ..LIMITS };
        let report = super::check::check_layout(Some(layout), None, &limits);

        assert_eq!(report["ok"], json!(true), "{report}");
        report["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .filter(|finding| finding["code"] == "shadow_budget")
            .map(|finding| {
                (
                    finding["pointer"].as_str().unwrap().to_owned(),
                    finding["severity"].as_str().unwrap().to_owned(),
                    finding["count"].as_u64().unwrap(),
                )
            })
            .collect()
    }

    /// The pixels of the PDF's masked images: the shadow masks it holds.
    fn mask_pixels(pdf: &[u8]) -> i64 {
        let pdf = lopdf::Document::load_mem(pdf).expect("a readable PDF");

        pdf.objects
            .values()
            .filter_map(|object| object.as_stream().ok())
            .filter(|stream| stream.dict.has(b"SMask"))
            .map(|stream| {
                let side = |name: &[u8]| stream.dict.get(name).and_then(|side| side.as_i64());

                side(b"Width").unwrap() * side(b"Height").unwrap()
            })
            .sum()
    }

    #[test]
    fn shadows_past_the_documents_pixel_budget_are_left_out_and_reported() {
        // 1pt blurs on boxes of 40 sizes: masks of up to 504 by 504 pixels, made coarser once the
        // budget is tight and left out once even the coarsest passes it.
        let views: Vec<Value> = (0..40)
            .map(|index| {
                node(
                    "view",
                    json!({ "style": { "position": "absolute", "width": 250 + index, "height": 250,
                                       "boxShadow": "0 0 1pt #000000" } }),
                    vec![],
                )
            })
            .collect();
        let layout = document(views);
        let pdf = generate(Some(&layout), None, &LIMITS).expect("a PDF past the shadow budget");
        let kept = masked_images(&pdf);
        let left_out = shadows_left_out(&layout);

        // The first shadows keep their masks; those left out are one warning, at the first.
        assert!(kept > 15 && kept < 40, "{kept}");
        assert!(mask_pixels(&pdf) <= super::shadow::MAXIMUM_SHADOW_PIXELS as i64);
        assert_eq!(
            left_out,
            [(
                format!("/children/0/children/{kept}/properties/style/boxShadow"),
                "warning".to_owned(),
                40 - kept as u64
            )]
        );

        // Within the budget nothing is reported.
        assert_eq!(shadows_left_out(&document(Vec::new())), Vec::new());
    }

    #[test]
    fn only_a_document_with_a_blurred_shadow_is_searched_for_shadows_left_out() {
        let blurred = |style: Value| {
            let card = node("view", json!({ "style": style }), vec![]);
            let nested = node("view", json!({}), vec![card]);

            super::tree::build(Some(&document(vec![nested])), &LIMITS, None)
                .expect("a valid layout")
                .blurred_shadows
        };

        assert!(!blurred(json!({ "height": 20 })));
        assert!(!blurred(json!({ "height": 20, "boxShadow": "none" })));
        assert!(!blurred(json!({ "height": 20, "boxShadow": "2pt 2pt #000, 0 1pt 0 1pt red" })));
        assert!(blurred(json!({ "height": 20, "boxShadow": "2pt 2pt #000, 0 1pt 3pt red" })));
    }

    #[test]
    fn every_card_of_an_80_card_grid_keeps_its_two_layer_shadow() {
        // Two columns of cards whose text, and so whose height, varies, with a common two-layer
        // shadow: masks scaled to their blurs fit them all. The cards keep their own heights
        // (`align-items: start`) rather than stretching to their row's, so that most need masks
        // of their own, as each did when an HTML grid was compiled to rows of flex boxes.
        let cards: String = (0..80)
            .map(|index| {
                let text = "lorem ipsum dolor ".repeat(1 + index * 7 % 25);

                format!("<div class=\"card\"><h3>Item {index}</h3><p>{text}</p></div>")
            })
            .collect();
        let style = ".grid{display:grid;grid-template-columns:1fr 1fr;gap:16px;align-items:start}\
            .card{background:#fff;border-radius:12px;padding:16px;\
            box-shadow:0 10px 15px -3px rgba(0,0,0,.1), 0 4px 6px -4px rgba(0,0,0,.1)}";
        let html = format!(
            "<!doctype html><html lang=en><head><title>Cards</title><style>{style}</style></head>\
             <body><div class=\"grid\">{cards}</div></body></html>"
        );
        let request = json!({ "version": 1, "html": html });
        let compiled =
            pressjet_html::compile(request.as_object().unwrap(), &crate::font_families())
                .expect("compiled HTML");
        let layout = &compiled.body["layout"];
        let limits = Limits { maximum_pages: 40, ..LIMITS };
        let pdf = generate(Some(layout), None, &limits).expect("a PDF");
        let parsed = lopdf::Document::load_mem(&pdf).expect("a readable PDF");

        assert_eq!(shadows_left_out(layout), Vec::new());
        // A pair of masks for each of the ten heights the cards' text gives them.
        assert!(masked_images(&pdf) >= 20, "{}", masked_images(&pdf));
        assert!(page_count(&pdf) > 4);
        for (number, page) in parsed.get_pages() {
            let content = parsed.get_page_content(page);
            let draws = content.windows(3).filter(|operator| *operator == b" Do").count();

            // Every card on the page draws both of its shadows through a mask.
            assert!(draws >= 2, "page {number}: {draws}");
        }
        assert!(page_text(&pdf).contains("Item 0"));
    }

    #[test]
    fn an_invalid_shadow_is_refused_with_its_reason_and_place() {
        let view = node("view", json!({ "style": { "boxShadow": "inset 0 0 4pt #000" } }), vec![]);
        let refusal = generate(Some(&document(vec![view])), None, &LIMITS).unwrap_err();

        assert!(
            refusal.contains(
                "Inset shadows are not available at /children/0/children/0/properties/style/boxShadow"
            ),
            "{refusal}"
        );
    }

    /// The text page 1 shows outside artifacts, one string per text operator, joined by spaces:
    /// what assistive technology reads from the tagged content.
    #[cfg(feature = "charts")]
    fn tagged_text(pdf: &[u8]) -> String {
        tagged_runs(pdf).join(" ")
    }

    /// The strings page 1 shows outside artifacts, one per text operator, in content order.
    #[cfg(feature = "charts")]
    fn tagged_runs(pdf: &[u8]) -> Vec<String> {
        use std::collections::BTreeMap;

        use lopdf::{Document, Object};

        fn collect(text: &mut String, encoding: &lopdf::Encoding, operands: &[Object]) {
            for operand in operands {
                match operand {
                    Object::String(bytes, _) => {
                        text.push_str(&Document::decode_text(encoding, bytes).expect("text"));
                    }
                    Object::Array(items) => collect(text, encoding, items),
                    _ => {}
                }
            }
        }

        let document = Document::load_mem(pdf).expect("a readable PDF");
        let page = document.get_pages()[&1];
        let encodings: BTreeMap<Vec<u8>, lopdf::Encoding> = document
            .get_page_fonts(page)
            .expect("the page's fonts")
            .into_iter()
            .map(|(name, font)| (name, font.get_font_encoding(&document).expect("an encoding")))
            .collect();
        let content = document.get_page_content(page);
        let content = lopdf::content::Content::decode(&content).expect("a content stream");
        let mut artifacts: Vec<bool> = Vec::new();
        let mut font: Option<Vec<u8>> = None;
        let mut runs = Vec::new();

        for operation in &content.operations {
            match operation.operator.as_str() {
                "BDC" | "BMC" => artifacts.push(
                    operation.operands.first().and_then(|tag| tag.as_name().ok())
                        == Some(b"Artifact".as_slice()),
                ),
                "EMC" => {
                    artifacts.pop();
                }
                "Tf" => {
                    font = operation
                        .operands
                        .first()
                        .and_then(|name| name.as_name().ok())
                        .map(<[u8]>::to_vec);
                }
                "Tj" | "TJ" if !artifacts.contains(&true) => {
                    let encoding = &encodings[font.as_ref().expect("a font")];
                    let mut text = String::new();

                    collect(&mut text, encoding, &operation.operands);
                    runs.push(text);
                }
                _ => {}
            }
        }

        runs
    }

    #[cfg(feature = "charts")]
    #[test]
    fn a_chart_reads_as_one_figure_with_its_numbers_in_a_table() {
        let chart = |alt: Option<&str>| {
            let mut properties = json!({ "kind": "bar", "categories": ["Jan", "Feb"],
                "series": [{ "name": "Revenue", "values": [120, 87] }], "dataTable": true });

            if let Some(alt) = alt {
                properties["alt"] = json!(alt);
            }

            node("chart", properties, vec![])
        };
        let layout = |alt: Option<&str>, profile: &str| {
            let heading =
                node("text", json!({ "role": "heading", "level": 1 }), vec![json!("Sales")]);
            let mut layout = document(vec![heading, chart(alt)]);

            layout["properties"] =
                json!({ "title": "Fixture", "lang": "en", "conformance": profile });
            layout
        };

        for profile in ["pdf-ua-1", "pdf-ua-2"] {
            // The engine's own PDF/UA checks pass, and the labels are artifacts: only the table's
            // cells are read, row by row.
            let pdf = generate(Some(&layout(Some("Revenue by month"), profile)), None, &LIMITS)
                .unwrap_or_else(|error| panic!("{profile}: {error}"));
            let tagged = tagged_text(&pdf);

            assert_eq!(tagged, "Sales Jan Feb Revenue 120 87", "{profile}");

            // One figure, described once, and the table beside it rather than under it.
            let elements = structure(&pdf);
            let figures: Vec<_> = elements.iter().filter(|element| element.0 == "Figure").collect();
            let tables: Vec<_> = elements.iter().filter(|element| element.0 == "Table").collect();

            assert_eq!(figures.len(), 1, "{profile}: {elements:?}");
            assert_eq!(figures[0].2.as_deref(), Some("Revenue by month"), "{profile}");
            assert_eq!(tables.len(), 1, "{profile}: {elements:?}");
            assert_eq!(tables[0].1, figures[0].1, "{profile}: siblings, {elements:?}");
            assert!(elements.iter().all(|element| element.0 == "Figure" || element.2.is_none()));

            // Without alt, the chart is refused as any figure without alternative text.
            let refusal = generate(Some(&layout(None, profile)), None, &LIMITS)
                .expect_err("a chart without alt");

            assert!(refusal.contains("alternative text"), "{profile}: {refusal}");
        }
    }

    /// Every structure element of a tagged PDF: its type, the object number of its parent
    /// element (0 for the structure root) and its alternative text.
    #[cfg(feature = "charts")]
    fn structure(pdf: &[u8]) -> Vec<(String, u32, Option<String>)> {
        use lopdf::{Dictionary, Document, Object};

        fn visit(
            document: &Document,
            kids: &Object,
            parent: u32,
            found: &mut Vec<(String, u32, Option<String>)>,
        ) {
            let (id, object) = match kids {
                Object::Reference(id) => (id.0, document.get_object(*id).expect("an element")),
                other => (0, other),
            };

            match object {
                Object::Array(items) => {
                    for item in items {
                        visit(document, item, parent, found);
                    }
                }
                Object::Dictionary(element) => element_of(document, element, id, parent, found),
                _ => {}
            }
        }

        fn element_of(
            document: &Document,
            element: &Dictionary,
            id: u32,
            parent: u32,
            found: &mut Vec<(String, u32, Option<String>)>,
        ) {
            let Ok(kind) = element.get(b"S").and_then(Object::as_name) else { return };
            let alt =
                element.get(b"Alt").ok().and_then(|alt| alt.as_str().ok()).map(|bytes| match bytes
                    .strip_prefix(&[0xfe, 0xff])
                {
                    Some(utf16) => String::from_utf16_lossy(
                        &utf16
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|pair| u16::from_be_bytes(*pair))
                            .collect::<Vec<_>>(),
                    ),
                    None => bytes.iter().map(|byte| char::from(*byte)).collect(),
                });

            found.push((String::from_utf8_lossy(kind).into_owned(), parent, alt));

            if let Ok(kids) = element.get(b"K") {
                visit(document, kids, id, found);
            }
        }

        let document = Document::load_mem(pdf).expect("a readable PDF");
        let root = document
            .catalog()
            .and_then(|catalog| catalog.get(b"StructTreeRoot"))
            .and_then(|root| document.dereference(root))
            .and_then(|(_, root)| root.as_dict())
            .expect("a structure tree")
            .clone();
        let mut found = Vec::new();

        if let Ok(kids) = root.get(b"K") {
            visit(&document, kids, 0, &mut found);
        }

        found
    }

    #[cfg(feature = "charts")]
    #[test]
    fn a_data_table_stays_in_its_chart_at_the_bottom_of_a_page() {
        use crate::layout::tree::{Node, Role};

        /// The bottom of every text in node's data tables, and of the charts' boxes (plain views
        /// without a role holding the svg plot), from the page's top.
        fn reach(node: &Node, y: f32, inside: bool, tables: &mut f32, boxes: &mut f32) {
            let top = y + node.frame.top;
            let inside = inside || node.role == Some(Role::Table);

            if inside && node.text.is_some() {
                *tables = tables.max(top + node.frame.height);
            }
            if node.children.iter().any(|child| child.vector.is_some()) {
                *boxes = boxes.max(top + node.frame.height);
            }
            for child in &node.children {
                reach(child, top, inside, tables, boxes);
            }
        }

        let values: Vec<f64> = (0..2_000).map(|index| 955.25 + f64::from(index) * 1.5).collect();
        let filler = node("view", json!({ "style": { "height": 640 } }), vec![]);
        let chart = node(
            "chart",
            json!({ "kind": "line", "alt": "Load", "dataTable": true,
            "series": [{ "name": "Load", "values": values }], "style": { "width": 360, "height": 60 } }),
            vec![],
        );
        let layout = document(vec![filler, chart]);
        let limits = Limits { maximum_nodes: 5_000, ..LIMITS };
        let built = super::tree::build(Some(&layout), &limits, None).expect("a valid layout");
        let pages = super::lay_out(built.pages, &limits).expect("pages").pages;
        let (mut tables, mut boxes) = (0.0_f32, 0.0_f32);

        assert_eq!(pages.len(), 1);
        reach(&pages[0].node, 0.0, false, &mut tables, &mut boxes);
        // The table's text ends inside the chart's box, so the page's crop keeps every value.
        assert!(tables > 0.0 && tables <= boxes + 0.01, "table to {tables}, chart box to {boxes}");

        let report: Value =
            serde_json::from_slice(&super::check::check(Some(&layout), None, &limits))
                .expect("a report");

        assert_eq!(report["diagnostics"], json!([]), "{report}");

        let pdf = generate(Some(&layout), None, &limits).expect("a PDF");
        let text =
            lopdf::Document::load_mem(&pdf).expect("a PDF").extract_text(&[1]).expect("text");

        for value in &values {
            assert!(text.contains(&super::chart::value_text(*value)), "{value} missing");
        }
    }

    #[cfg(feature = "charts")]
    #[test]
    fn a_data_table_holds_every_value_of_the_largest_chart() {
        let values: Vec<f64> = (0..2_000).map(|index| f64::from((index % 61) - 30) * 1.5).collect();
        let chart = node(
            "chart",
            json!({ "kind": "line", "alt": "A long series", "dataTable": true,
            "series": [{ "name": "Load", "values": values }] }),
            vec![],
        );
        let heading = node("text", json!({ "role": "heading", "level": 1 }), vec![json!("Load")]);
        let mut layout = document(vec![heading, chart]);

        layout["properties"] =
            json!({ "title": "Fixture", "lang": "en", "conformance": "pdf-ua-1" });

        let limits = Limits { maximum_nodes: 5_000, ..LIMITS };
        let pdf = generate(Some(&layout), None, &limits).unwrap_or_else(|error| panic!("{error}"));
        let runs = tagged_runs(&pdf);
        let expected: Vec<String> =
            values.iter().map(|value| super::chart::value_text(*value)).collect();
        let cells = &runs[runs.iter().position(|run| run == "Load").expect("the heading") + 2..];

        // The heading, the series' name heading its row, then every value whole, in order.
        assert_eq!(runs[1], "Load");
        assert_eq!(cells, expected.as_slice());
    }

    #[cfg(feature = "charts")]
    #[test]
    fn charts_of_each_kind_render_on_one_page_in_the_palette() {
        let size = json!({ "width": 360, "height": 150 });
        let bar = json!({ "kind": "bar", "alt": "Revenue", "categories": ["Jan", "Feb", "Mar"],
            "series": [{ "name": "Revenue", "values": [120, 87, 140] }], "style": size });
        let charts = vec![
            node("chart", bar.clone(), vec![]),
            node(
                "chart",
                json!({ "kind": "area", "stacked": true, "alt": "Visits",
                "categories": ["Mon", "Tue", "Wed", "Thu"], "style": size,
                "series": [{ "name": "Web", "values": [3, 5, 4, 6] }, { "name": "App", "values": [2, 2, 3, 4] }] }),
                vec![],
            ),
            node(
                "chart",
                json!({ "kind": "donut", "alt": "Share", "categories": ["A", "B", "C"],
                "series": [{ "name": "Share", "values": [5, 3, 2] }], "style": size }),
                vec![],
            ),
            node(
                "chart",
                json!({ "kind": "scatter", "alt": "Spread", "style": size,
                "points": [{ "name": "North", "values": [[1.5, 20], [2, 31], [3.25, 12]] }] }),
                vec![],
            ),
        ];
        let pdf = generate(Some(&document(charts)), None, &LIMITS).expect("a PDF");

        assert_eq!(page_count(&pdf), 1);

        // The first bar, from the chart's own lowering; the page's padding puts the chart at
        // (32, 32), and at 72 pixels per inch a pixel is a point.
        let lowered =
            super::chart::lower(bar.as_object().expect("properties"), "").expect("a chart");
        let source =
            lowered["children"][0]["children"][0]["properties"]["src"].as_str().expect("the plot");
        let rect = &source[source.find("<rect").expect("a bar")..];
        let attribute = |name: &str| {
            let start = rect.find(&format!(" {name}=\"")).expect(name) + name.len() + 3;

            rect[start..start + rect[start..].find('"').expect("a quote")]
                .parse::<f64>()
                .expect("units")
                / 100.0
        };
        let x = 32.0 + attribute("x") + attribute("width") / 2.0;
        let y = 32.0 + attribute("y") + attribute("height") / 2.0;
        let preview = crate::preview_pdf_pages(&pdf, 1, 1, 1.0, &LIMITS).expect("a preview");
        let image = image::load_from_memory(&preview.pages[0].png).expect("a PNG").to_rgb8();

        assert_eq!(image.get_pixel(x as u32, y as u32).0, [0x25, 0x63, 0xeb]);
    }
}

/// HTML that Chromium lays out one way and the compiler and engine once did another.
#[cfg(test)]
mod chromium_parity {
    use lopdf::{Document, Object};
    use serde_json::json;

    use crate::limits::Limits;

    const LIMITS: Limits = Limits {
        maximum_pages: 40,
        maximum_pixels: 4_000_000,
        maximum_nodes: 20_000,
        maximum_response_bytes: 1 << 26,
    };

    fn compiled(html: &str) -> pressjet_html::Compiled {
        let request = json!({ "version": 1, "html": html, "pagination": "chromium" });
        pressjet_html::compile(request.as_object().expect("an object"), &crate::font_families())
            .expect("compiled")
    }

    fn pdf(html: &str) -> Result<Vec<u8>, String> {
        let compiled = compiled(html);
        super::generate(compiled.body.get("layout"), compiled.body.get("fonts"), &LIMITS)
    }

    /// The width of each widget annotation on the first page.
    fn widget_widths(pdf: &[u8]) -> Vec<f32> {
        let document = Document::load_mem(pdf).expect("a PDF");
        let page = *document.get_pages().values().next().expect("a page");
        let page = document.get_dictionary(page).expect("page dictionary");
        let (_, annotations) =
            document.dereference(page.get(b"Annots").expect("annotations")).expect("array");
        annotations
            .as_array()
            .expect("annotations")
            .iter()
            .map(|annotation| {
                let (_, annotation) = document.dereference(annotation).expect("annotation");
                let rect = annotation.as_dict().expect("widget").get(b"Rect").expect("rect");
                let rect: Vec<f32> = rect
                    .as_array()
                    .expect("rect")
                    .iter()
                    .map(|n| match n {
                        Object::Real(n) => *n as f32,
                        Object::Integer(n) => *n as f32,
                        _ => panic!("rect number"),
                    })
                    .collect();
                rect[2] - rect[0]
            })
            .collect()
    }

    #[test]
    fn a_percentage_field_width_is_a_share_of_its_container() {
        let pdf = pdf("<style>@page { size: A5; margin: 30pt } .box { width: 200pt }
                 input, select { width: 100%; display: block; box-sizing: border-box }</style>
             <div class='box'><input name='customer'><select name='plan'>
               <option>A</option><option>B</option></select></div>")
        .expect("a PDF");
        let widths = widget_widths(&pdf);

        assert_eq!(widths.len(), 2, "{widths:?}");
        for width in widths {
            assert!((width - 200.0).abs() < 0.5, "{width}");
        }
    }

    /// The text of each page, line by line.
    fn pages(html: &str) -> Vec<Vec<String>> {
        let compiled = compiled(html);
        super::page_lines(compiled.body.get("layout"), compiled.body.get("fonts"), &LIMITS)
            .expect("pages")
    }

    #[test]
    fn forced_break_before_an_empty_block_still_begins_a_page() {
        let start = "<!doctype html><div style='break-after:page'>First</div>";
        assert_eq!(pages(&format!("{start}<div></div>")).len(), 2);
        assert_eq!(pages(&format!("{start}<div hidden></div>")).len(), 1);
    }

    #[test]
    fn oversized_kept_column_boxes_start_fresh_without_a_trailing_page() {
        let html = include_str!(
            "../../../../bench/fidelity/browser/break-inside-avoid-multicol-001-print.html"
        );
        assert_eq!(pages(html).len(), 2);
    }

    /// The codes `check` reports for the HTML.
    fn findings(html: &str) -> Vec<String> {
        let compiled = compiled(html);
        let report =
            super::check_layout(compiled.body.get("layout"), compiled.body.get("fonts"), &LIMITS);
        let list = report.get("findings").or_else(|| report.get("diagnostics"));
        list.and_then(serde_json::Value::as_array)
            .expect("a list of findings")
            .iter()
            .map(|finding| format!("{}: {}", finding["code"], finding["message"]))
            .collect()
    }

    #[test]
    fn a_table_keeps_its_header_with_a_row_and_repeats_its_footer_on_every_page() {
        let rows: String = (1..=30).map(|index| format!("<tr><td>Row {index}</td></tr>")).collect();
        // 40 points remain under the gap: the heading, the header and the footer fit, but not
        // with a row as well.
        let html = format!(
            "<style>@page {{ size: 300pt 300pt; margin: 30pt }}
             body {{ font: 10pt/12pt Archivo; margin: 0 }} th, td {{ padding: 0 }}
             h2 {{ font-size: 10pt; margin: 0; break-after: avoid }}</style>
             <div style='height: 200pt'></div><h2>Stops</h2>
             <table><thead><tr><th>Head</th></tr></thead>
             <tfoot><tr><td>Total</td></tr></tfoot><tbody>{rows}</tbody></table>"
        );
        let pages = pages(&html);

        assert!(pages[0].iter().all(|line| !line.contains("Stops")), "{pages:#?}");
        assert!(pages[1][0].contains("Stops"), "{pages:#?}");
        assert!(pages[1][1].contains("Head") && pages[1][2].contains("Row 1"), "{pages:#?}");
        for page in &pages[1..] {
            assert!(page.last().is_some_and(|line| line.contains("Total")), "{pages:#?}");
        }
    }

    #[test]
    fn a_chapter_that_breaks_to_a_right_page_continues_on_the_next_page() {
        let paragraphs: String = (0..14)
            .map(|index| format!("<p>Paragraph {index} of the chapter, long enough to take a line or two of the page.</p>"))
            .collect();
        let html = format!(
            "<style>@page {{ size: 300pt 300pt; margin: 30pt }}
             @page :blank {{ @top-center {{ content: 'Blank' }} }}
             body {{ font: 10pt/1.5 Archivo }} .chapter {{ break-before: right }}</style>
             <p>Front matter.</p><section class='chapter'><h1>Chapter</h1>{paragraphs}</section>"
        );
        let browser = pages(&html);
        assert!(browser.len() >= 3, "{browser:#?}");
        assert!(browser[1].iter().any(|line| line.contains("Chapter")), "{browser:#?}");
        assert!(browser.iter().all(|page| !page.is_empty()), "{browser:#?}");
        assert!(!browser.iter().flatten().any(|line| line.contains("Blank")), "{browser:#?}");

        // Smart pagination keeps the facing page and styles it with :blank.
        let request = json!({ "version": 1, "html": html, "pagination": "smart" });
        let compiled =
            pressjet_html::compile(request.as_object().unwrap(), &crate::font_families())
                .expect("compiled");
        let smart =
            super::page_lines(compiled.body.get("layout"), compiled.body.get("fonts"), &LIMITS)
                .expect("pages");
        assert!(smart.len() >= 4, "{smart:#?}");
        assert!(smart[1].iter().any(|line| line.contains("Blank")), "{smart:#?}");
        assert!(smart[2].iter().any(|line| line.contains("Chapter")), "{smart:#?}");
        for page in &smart[2..] {
            assert!(!page.iter().any(|line| line.contains("Blank")), "{smart:#?}");
        }
    }

    #[test]
    fn a_table_whose_last_row_ends_at_the_page_bottom_adds_no_page() {
        let rows: String = (0..19)
            .map(|index| {
                format!("<tr><td>E-{index}</td><td>Fault {index}</td><td>Check the cable and restart the sensor.</td></tr>")
            })
            .collect();
        // Moves the table down a little at a time, so that for some spacers its last row ends
        // at the bottom of the page with only the cells' bottom borders past it.
        for half_points in 0..=12_u8 {
            let spacer = f32::from(half_points) / 2.0;
            let html = format!(
                "<style>@page {{ size: A5; margin: 50pt 40pt; @bottom-center {{ content: counter(page) }} }}
                 body {{ margin: 0; font: 9.5pt/1.55 Archivo }}
                 h2 {{ font-size: 11.5pt; line-height: 1.2; margin: 14pt 0 5pt; break-after: avoid }}
                 p {{ margin: 0 0 8pt }}
                 table {{ width: 100%; border-collapse: collapse }}
                 th {{ text-align: left; font-size: 7pt; border-bottom: 1pt solid black; padding: 0 5pt 3pt }}
                 td {{ padding: 3.5pt 5pt; border-bottom: 0.5pt solid #e5e5e5; vertical-align: top }}</style>
                 <section><div style='height: {spacer}pt'></div>
                 <p>Inspect the sensor every twelve months, or every six months on equipment that is washed down.</p>
                 <h2>Fault codes</h2>
                 <table><thead><tr><th>Code</th><th>Fault</th><th>Action</th></tr></thead>
                 <tbody>{rows}</tbody></table></section>"
            );
            let pages = pages(&html);

            // Every page holds rows: none is left with only the repeated header.
            for page in &pages {
                assert!(
                    page.iter().any(|line| line.starts_with("E-")),
                    "spacer {spacer}: {pages:#?}"
                );
            }
        }
    }

    #[test]
    fn generated_text_and_footnotes_take_the_document_language_for_hyphens() {
        let html = "<html lang='en'><style>@page { size: A5; margin: 40pt }
               body { hyphens: auto; font: 10pt/1.5 Archivo }
               .note { float: footnote }
               a.see::after { content: ' (page ' target-counter(attr(href), page) ')' }
               a.toc::before { content: target-text(attr(href)) }
               a.toc::after { content: leader(dotted) target-counter(attr(href), page) }</style>
             <p><a class='toc' href='#intro'></a></p>
             <h1 id='intro'>Introduction</h1>
             <p>Installation instructions follow.<span class='note'>A supporting footnote with
               considerably elaborate vocabulary.</span> See <a class='see' href='#intro'>the
               introduction</a>.</p></html>";
        let findings = findings(html);

        assert!(
            !findings.iter().any(|finding| finding.contains("hyphens_without_language")),
            "{findings:#?}"
        );
    }

    #[test]
    fn a_padded_table_cell_that_wraps_fits_in_its_row() {
        // A doctype keeps the table in the body's font: without one, Chromium resets it. On an
        // A6 page Chromium wraps the second and third columns (on A5 every cell fits one line).
        let html = "<!doctype html><style>@page { size: 105mm 148mm }
               body { margin: 0; font: 9.5pt/1.55 Archivo, sans-serif }
               table { width: 100%; border-collapse: collapse }
               td { padding: 3.5pt 5pt; border-bottom: 0.5pt solid #e5e5e5; vertical-align: top }</style>
             <table><tbody>
               <tr><td>E-302</td><td>No bus termination</td>
                 <td>Enable DIP switch 4 on the last sensor, then restart.</td></tr>
               <tr><td>E-401</td><td>Battery fault</td><td>Replace the battery pack.</td></tr>
             </tbody></table>";
        let findings = findings(html);

        assert!(
            !findings.iter().any(|finding| finding.contains("overflows_parent")),
            "{findings:#?}"
        );
        // The cells wrap, "E-302" after its hyphen as in Chromium, so their row is two lines
        // tall and the next row starts below both.
        let pages = pages(html);
        assert!(pages[0][1].starts_with("302 | termination |"), "{pages:#?}");
        assert!(pages[0][2].starts_with("E- | Battery fault"), "{pages:#?}");
        assert!(pages[0][3].starts_with("401"), "{pages:#?}");
    }

    #[test]
    fn a_damaged_image_is_named_when_the_pdf_cannot_be_written() {
        // A PNG whose header reads but whose pixel data does not inflate.
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR42mP8z8DwnwEEGBlh9BgPAAZsCf/8a1zRAAAAAElFTkSuQmCC";
        let error =
            pdf(&format!("<img alt='x' style='width:50pt' src='data:image/png;base64,{png}'>"))
                .expect_err("a damaged image");

        assert!(error.contains("image is damaged"), "{error}");
    }

    #[test]
    fn common_font_names_resolve_to_the_standard_families() {
        use crate::fonts::Family;

        assert_eq!(Family::from_name("Arial"), Family::from_name("Helvetica"));
        assert_eq!(Family::from_name("'Courier New'"), Family::from_name("Courier"));
        assert_eq!(Family::from_name("Times New Roman"), Family::from_name("Times-Roman"));
        let pdf =
            pdf("<p style=\"font-family: Times\">Serif</p><p style='font-family: Arial'>Sans</p>");
        assert!(pdf.is_ok(), "{pdf:?}");
    }

    #[test]
    fn a_padded_text_keeps_its_last_line_inside_the_page() {
        let html = "<style>@page { size: 200pt 120pt; margin: 10pt }
               body { margin: 0; font: 10pt/12pt Archivo }
               p { margin: 0; padding: 30pt 4pt 4pt; border-top: 2pt solid black }</style>
             <p>{}</p>"
            .replace("{}", &"One line after another in a narrow page. ".repeat(12));
        let findings = findings(&html);

        assert!(!findings.iter().any(|finding| finding.contains("outside_page")), "{findings:#?}");
    }

    #[test]
    fn a_tall_box_with_little_content_continues_on_the_next_page() {
        let html = "<style>@page { size: 300pt 300pt; margin: 20pt } body { margin: 0 }
               .box { height: 240pt; border: 1pt solid black }</style>
             <div class='box'>One</div><div class='box'>Two</div><div class='box'>Three</div>";

        assert_eq!(pages(html).len(), 3, "{:#?}", pages(html));
        let findings = findings(html);
        assert!(!findings.iter().any(|finding| finding.contains("outside_page")), "{findings:#?}");
    }

    #[test]
    fn a_spanned_table_column_is_never_narrower_than_its_longest_word() {
        let html = "<style>@page { size: A4; margin: 20mm } body { font: 10pt Archivo }
               table { width: 100%; border-collapse: collapse } th, td { border: 1pt solid; padding: 5pt }</style>
             <table><thead><tr><th rowspan='2'>Day</th><th colspan='2'>Morning</th></tr>
               <tr><th>Room</th><th>Topic</th></tr></thead>
             <tbody><tr><td rowspan='2'>Monday</td><td>A</td><td>Opening remarks and a long topic title that takes the room</td></tr>
               <tr><td>B</td><td>Break</td></tr></tbody></table>";
        let pages = pages(html);

        assert!(pages[0].iter().any(|line| line.contains("Room")), "{pages:#?}");
        assert!(pages[0].iter().any(|line| line.contains("Monday")), "{pages:#?}");
    }

    #[test]
    fn hidden_text_is_left_out_of_the_text_layer() {
        let pdf = pdf("<p style='visibility:hidden'>Secretword</p>
             <div style='visibility:hidden'><p>Innerword</p>
               <p style='visibility:visible'>Visibleword</p></div>
             <p>Shownword</p>")
        .expect("a PDF");
        let text = Document::load_mem(&pdf).expect("a PDF").extract_text(&[1]).expect("text");

        assert!(text.contains("Shownword"), "{text}");
        assert!(text.contains("Visibleword"), "{text}");
        for hidden in ["Secretword", "Innerword"] {
            assert!(!text.contains(hidden), "{hidden} in {text}");
        }
    }

    #[test]
    fn cells_that_span_rows_and_columns_are_not_reported_as_overflowing() {
        let findings = findings(
            "<style>@page { size: A5; margin: 30pt } td, th { border: 1px solid #999; padding: 4pt }
             </style><table><tr><th>Room</th><th>Monday</th><th>Tuesday</th></tr>
             <tr><td rowspan='3'>Hall A with a long name</td><td>Talk</td><td>Panel</td></tr>
             <tr><td>Lunch</td><td rowspan='2'>Workshop all afternoon</td></tr>
             <tr><td>Demo</td></tr><tr><td colspan='3'>Closing words for everyone</td></tr></table>",
        );

        assert!(
            findings.iter().all(|finding| !finding.contains("overflows_parent")),
            "{findings:#?}"
        );
    }

    const ROWSPAN_STYLE: &str = "<style>@page { size: A4; margin: 15mm } body { margin: 0; \
         font: 9pt/12pt Archivo } table { border-collapse: collapse; width: 100% } \
         td, th { border: 1px solid #666; padding: 3pt; text-align: left }</style>";

    /// The left edges of the texts that start with `word`, each once, in tenths of a point.
    fn lefts_of(texts: &[(usize, String, f32)], word: &str) -> Vec<i32> {
        let mut lefts: Vec<i32> = texts
            .iter()
            .filter(|(_, text, _)| text.starts_with(word))
            .map(|(_, _, left)| (left * 10.0).round() as i32)
            .collect();
        lefts.sort_unstable();
        lefts.dedup();
        lefts
    }

    #[test]
    fn the_columns_of_a_table_with_row_spans_line_up_in_every_row() {
        let long = "A note about the service that takes several lines in its cell. ".repeat(4);
        let head = "<thead><tr><th>Code</th><th>Col description</th><th>Amount</th></tr></thead>";
        let span = "<tr><td rowspan='2'>Group one</td><td>Col a</td><td>1</td></tr>\
                    <tr><td>Col b</td><td>1</td></tr>";
        let plain = format!("<tr><td>Art 5</td><td>Col {long}</td><td>1</td></tr>");
        let foot = "<tfoot><tr><td colspan='2'>Total</td><td>9</td></tr></tfoot>";

        for (name, attributes, table) in [
            ("long cell", "", format!("{head}<tbody>{span}{plain}</tbody>")),
            ("no header", "", format!("<tbody>{plain}{span}</tbody>")),
            ("footer", "", format!("{head}<tbody>{span}{plain}</tbody>{foot}")),
            (
                "pages",
                "",
                format!("{head}<tbody>{}</tbody>{foot}", [span, &plain].concat().repeat(40)),
            ),
            (
                "spaced",
                "style='border-collapse: separate'",
                format!("{head}<tbody>{span}{plain}</tbody>"),
            ),
            ("own width", "style='width: auto'", format!("{head}<tbody>{span}{plain}</tbody>")),
            (
                "fixed layout",
                "style='table-layout: fixed'",
                format!("{head}<tbody>{span}{plain}</tbody>"),
            ),
            (
                "one stated width",
                "",
                format!(
                    "{}<tbody>{span}{plain}</tbody>",
                    head.replace("<th>Amount", "<th width='80'>Amount")
                ),
            ),
        ] {
            let texts =
                placed_texts(&format!("{ROWSPAN_STYLE}<table {attributes}>{table}</table>"));

            assert_eq!(lefts_of(&texts, "Col").len(), 1, "{name}: {texts:#?}");
        }
    }

    #[test]
    fn a_row_span_leaves_the_columns_where_the_table_has_them_without_it() {
        let long = "A note about the service that takes several lines in its cell. ".repeat(4);
        let table = |first: &str, second: &str| {
            format!(
                "{ROWSPAN_STYLE}<table><tr><th>Code</th><th>Col description</th><th>End</th></tr>\
                 <tr><td {first}>Group one</td><td>Col a</td><td>End</td></tr>\
                 <tr>{second}<td>Col b</td><td>End</td></tr>\
                 <tr><td>Art 5</td><td>Col {long}</td><td>End</td></tr></table>"
            )
        };
        let spanned = placed_texts(&table("rowspan='2'", ""));
        let plain = placed_texts(&table("", "<td></td>"));

        for word in ["Col", "End"] {
            let (spanned, plain) = (lefts_of(&spanned, word), lefts_of(&plain, word));

            assert_eq!((spanned.len(), plain.len()), (1, 1), "{word}: {spanned:?} {plain:?}");
            // Flexible rows leave the cells' edges out of what each column gives up, so they are
            // a little off what joined rows, and Chromium, make of the same content.
            assert!((spanned[0] - plain[0]).abs() < 25, "{word}: {spanned:?} {plain:?}");
        }
    }

    #[test]
    fn a_table_with_row_spans_and_no_width_is_as_wide_as_its_content() {
        let html = format!(
            "{ROWSPAN_STYLE}<table style='width: auto'><tr><td rowspan='2'>One</td><td>Col a</td>\
             <td>End</td></tr><tr><td>Col b</td><td>End</td></tr></table>"
        );
        let texts = placed_texts(&html);

        assert!(lefts_of(&texts, "End")[0] < 1_500, "{texts:#?}");
    }

    #[test]
    fn a_table_that_states_an_automatic_width_stops_at_its_room() {
        let long = "A note about the service that takes several lines in its cell. ".repeat(4);

        for (name, first, second) in [("plain", "", "<td></td>"), ("joined", "rowspan='2'", "")] {
            for layout in ["auto", "fixed"] {
                let html = format!(
                    "{ROWSPAN_STYLE}<table style='width: auto; table-layout: {layout}; \
                     margin: 5pt 30pt'><tr><td {first}>One</td><td>Col {long}</td><td>End</td></tr>\
                     <tr>{second}<td>Col b</td><td>End</td></tr></table>"
                );
                let findings = findings(&html);

                assert!(
                    findings.iter().all(|finding| !finding.contains("outside_page")),
                    "{name} {layout}: {findings:#?}"
                );
                // A table without row spans still passes its room by the margins at its sides.
                assert!(
                    name == "plain"
                        || findings.iter().all(|finding| !finding.contains("overflows_parent")),
                    "{name} {layout}: {findings:#?}"
                );
            }
        }
    }

    #[test]
    fn a_cell_over_two_columns_widens_the_columns_of_a_table_with_row_spans() {
        let html = format!(
            "{ROWSPAN_STYLE}<table style='width: auto'><tr><td rowspan='2'>One</td><td>a</td>\
             <td>b</td><td>End</td></tr><tr><td colspan='2'>Extraordinarily</td><td>End</td></tr>\
             </table>"
        );
        let texts = placed_texts(&html);
        let word = texts.iter().find(|(_, text, _)| text == "Extraordinarily").expect("the word");
        let end = lefts_of(&texts, "End");

        assert_eq!(end.len(), 1, "{texts:#?}");
        // The word and the padding after it end before the next column's text starts.
        assert!(end[0] as f32 / 10.0 > word.2 + 55.0, "{texts:#?}");
        assert!(findings(&html).iter().all(|finding| !finding.contains("overflows_parent")));
    }

    /// A table with joined rows whose second column has far more text than its room, and a
    /// column of a stated width when `stated`.
    fn joined_rows(attributes: &str, stated: bool, groups: usize) -> String {
        let long = "A note about the service that takes several lines in its cell. ".repeat(4);
        let width = if stated { "width='80'" } else { "" };
        let rows = format!(
            "<tr><td rowspan='2'>Group one</td><td>Col a</td><td>End</td></tr>\
             <tr><td>Col b</td><td>End</td></tr>\
             <tr><td>Art 5</td><td>Col {long}</td><td>End</td></tr>"
        )
        .repeat(groups);

        format!(
            "<table {attributes}><thead><tr><th>Code</th><th>Col description</th>\
             <th {width}>End</th></tr></thead><tbody>{rows}</tbody></table>"
        )
    }

    #[test]
    fn a_table_with_row_spans_beside_other_content_keeps_its_share_of_the_room() {
        // Where Chromium 156 starts the last column and the note, in tenths of a point.
        let note = "Note text beside the table that goes on for a few words more ".repeat(3);
        let held = format!("<div>{}</div>", joined_rows("style='width: 100%'", false, 1));

        for (name, table) in [
            ("in a box", held),
            ("stated width", joined_rows("style='width: auto'", true, 1)),
            ("fixed layout", joined_rows("style='width: auto; table-layout: fixed'", false, 1)),
        ] {
            let texts = placed_texts(&format!(
                "{ROWSPAN_STYLE}<div style='display: flex'>{table}<div>{note}</div></div>"
            ));
            let (columns, end) = (lefts_of(&texts, "Col"), lefts_of(&texts, "End"));
            let note = lefts_of(&texts, "Note");

            assert_eq!((columns.len(), end.len()), (1, 1), "{name}: {texts:#?}");
            assert!(end[0] > 2_500, "{name}: the columns gave up their room: {texts:#?}");
            assert!(note[0] > end[0] + 150, "{name}: the note is over the table: {texts:#?}");
        }
    }

    #[test]
    fn a_table_with_row_spans_beside_other_content_keeps_its_room_over_pages() {
        let note = "Note text beside the table that goes on for a few words more ".repeat(3);
        let table = joined_rows("style='width: 100%'", false, 30);
        let texts = placed_texts(&format!(
            "{ROWSPAN_STYLE}<div style='display: flex'><div>{table}</div><div>{note}</div></div>"
        ));
        let pages = texts.iter().map(|(page, ..)| page + 1).max().unwrap_or_default();

        assert!((2..=4).contains(&pages), "{pages} pages: {texts:#?}");
        for page in 0..pages {
            let on_page: Vec<_> = texts.iter().filter(|text| text.0 == page).cloned().collect();
            for word in ["Col", "End"] {
                assert_eq!(lefts_of(&on_page, word).len(), 1, "{word} on {page}: {on_page:#?}");
            }
        }
    }

    #[test]
    fn a_table_with_row_spans_keeps_its_auto_margins() {
        for (margin, left) in [("0 auto", 1_500), ("0 0 0 auto", 2_550), ("0 30pt", 740)] {
            for (layout, stated) in [("auto", true), ("fixed", false)] {
                let style = format!(
                    "style='width: auto; max-width: 300pt; margin: {margin}; \
                     table-layout: {layout}'"
                );
                let texts =
                    placed_texts(&format!("{ROWSPAN_STYLE}{}", joined_rows(&style, stated, 1)));
                let code = lefts_of(&texts, "Code");

                assert!((code[0] - left).abs() < 40, "{margin} {layout}: {code:?}, not {left}");
            }
        }
    }

    #[test]
    fn a_table_with_row_spans_is_placed_by_the_box_around_it() {
        let column = "display: flex; flex-direction: column";
        let row = "display: flex";

        // The least and the most of where Chromium starts the first column, in tenths of a
        // point, for a table of some 150 to 200 points in a room of 510.
        for (name, parent, own, least, most) in [
            ("float", "", "float: right", 3_200, 4_300),
            ("centered item", &*format!("{column}; align-items: center"), "", 1_800, 2_400),
            ("item at the end", &*format!("{column}; align-items: flex-end"), "", 3_200, 4_300),
            ("automatic margin", row, "margin-left: auto", 3_000, 4_000),
            ("automatic margins", column, "margin: 0 auto", 1_800, 2_400),
        ] {
            for (layout, width) in [("auto", ""), ("auto", "width='60'"), ("fixed", "")] {
                let texts = placed_texts(&format!(
                    "{ROWSPAN_STYLE}<div style='{parent}'>\
                     <table style='width: auto; table-layout: {layout}; {own}'>\
                     <tr><td rowspan='2'>Code one</td><td>Column a</td><td {width}>End</td></tr>\
                     <tr><td>Column b</td><td>End</td></tr></table><div>Note</div></div>"
                ));
                let code = lefts_of(&texts, "Code");

                assert!(
                    (least..=most).contains(&code[0]),
                    "{name}, {layout} {width}: {code:?}, not {least} to {most}"
                );
            }
        }
    }

    #[test]
    fn a_wide_float_with_row_spans_keeps_to_its_room() {
        for own in [
            "margin-left: 60pt",
            "margin: 0 20pt",
            "border: 6pt solid; padding: 8pt; border-collapse: separate",
        ] {
            for (layout, stated) in [("auto", false), ("auto", true), ("fixed", false)] {
                for side in ["left", "right"] {
                    let style = format!(
                        "style='width: auto; table-layout: {layout}; float: {side}; {own}'"
                    );
                    let findings =
                        findings(&format!("{ROWSPAN_STYLE}{}", joined_rows(&style, stated, 1)));

                    // The body does not grow with a float, so only the sides count.
                    assert!(
                        findings.iter().all(|finding| {
                            !finding.contains("outside_page")
                                && !finding.contains("right edge")
                                && !finding.contains("left edge")
                        }),
                        "{side}, {own}, {layout} {stated}: {findings:#?}"
                    );
                }
            }
        }
    }

    /// The widths of the fields under `node`, in whole points.
    fn field_widths(node: &crate::layout::tree::Node, widths: &mut Vec<i32>) {
        if node.field.is_some() {
            widths.push(node.frame.width.round() as i32);
        }
        node.children.iter().for_each(|child| field_widths(child, widths));
    }

    #[test]
    fn a_control_as_wide_as_its_cell_gives_its_column_a_width() {
        for (span, next) in [("rowspan='2'", ""), ("", "<td></td>")] {
            for (table, share, widths) in [
                ("", 100, 175..185),
                ("", 50, 85..95),
                ("style='width: 100%'", 100, 300..500),
                // Short of room the words come first, as in a browser.
                ("style='width: 60pt'", 100, 1..40),
            ] {
                let control = |name| format!("<input name='{name}' style='width: {share}%'>");
                let html = format!(
                    "<!doctype html>{ROWSPAN_STYLE}<style>table {{ width: auto }}</style>\
                     <table {table}><tr><td {span}>One</td><td>Name</td><td>{}</td></tr>\
                     <tr>{next}<td>Family name</td><td>{}</td></tr></table>",
                    control("a"),
                    control("b"),
                );
                let compiled = compiled(&html);
                let built = super::tree::build(compiled.body.get("layout"), &LIMITS, None);
                let pages = super::lay_out(built.expect("a tree").pages, &LIMITS);
                let pages = pages.expect("pages").pages;
                let mut found = Vec::new();
                for page in &pages {
                    field_widths(&page.node, &mut found);
                }

                assert_eq!(found.len(), 2);
                assert!(
                    found.iter().all(|width| widths.contains(width)),
                    "{table} {share} {span}: {found:?}"
                );
            }
        }
    }

    #[test]
    fn a_table_with_row_spans_lines_up_its_columns_in_a_multi_column_box() {
        let table = "<table><tr><td rowspan='2'>One</td><td>Mid</td><td>End</td></tr>\
                     <tr><td>Mid with rather more words</td><td>End</td></tr>\
                     <tr><td>Two</td><td>Mid</td><td>End</td></tr>\
                     <tr><td rowspan='2'>Three long</td><td>Mid</td><td>End</td></tr>\
                     <tr><td>Mid</td><td>End</td></tr></table>";
        let html = format!("{ROWSPAN_STYLE}<div style='columns: 2'>{table}</div>");
        let texts = placed_texts(&html);

        for word in ["Mid", "End"] {
            let lefts = lefts_of(&texts, word);
            let (first, second): (Vec<i32>, Vec<i32>) =
                lefts.into_iter().partition(|left| *left < 2_900);

            assert!(!first.is_empty() && !second.is_empty(), "{word}: {texts:#?}");
            for column in [first, second] {
                assert!(column.windows(2).all(|pair| pair[0].abs_diff(pair[1]) <= 1), "{texts:#?}");
            }
        }
    }

    #[test]
    fn controls_with_small_shares_side_by_side_stay_on_the_page() {
        for (kind, share, count) in [("text", 10, 8), ("text", 5, 12), ("checkbox", 5, 8)] {
            let cells = |row: usize| -> String {
                (0..count)
                    .map(|cell| {
                        format!(
                            "<td><input type='{kind}' name='f{row}-{cell}' \
                             style='width: {share}%'></td>"
                        )
                    })
                    .collect()
            };
            let findings = findings(&format!(
                "<table><tr><td rowspan='2'>One</td>{}</tr><tr>{}</tr></table>",
                cells(1),
                cells(2)
            ));

            assert!(
                findings.iter().all(|finding| !finding.contains("outside_page")),
                "{kind} {share}: {findings:#?}"
            );
        }
    }

    #[test]
    fn a_float_with_row_spans_keeps_to_a_share_of_the_box_around_it() {
        // Chromium 156 starts the last column at 276pt, and at 248pt for the short table.
        let wide = joined_rows("style='width: auto; float: left; max-width: 50%'", false, 1);
        let short = "<table style='width: auto; float: left; min-width: 50%'>\
                     <tr><td rowspan='2'>One</td><td>Col a</td><td>End</td></tr>\
                     <tr><td>Col b</td><td>End</td></tr></table>";

        for (name, table) in [("most", wide.as_str()), ("least", short)] {
            let texts = placed_texts(&format!("{ROWSPAN_STYLE}{table}<p>Beside</p>"));
            let end = lefts_of(&texts, "End")[0];

            assert!((2_000..3_000).contains(&end), "{name}: {end} in {texts:#?}");
        }
    }

    #[test]
    fn a_flex_column_stretches_a_table_with_row_spans() {
        for (layout, width) in [("auto", ""), ("auto", "width='60'"), ("fixed", "")] {
            let texts = placed_texts(&format!(
                "{ROWSPAN_STYLE}<div style='display: flex; flex-direction: column'>\
                 <table style='width: auto; table-layout: {layout}'>\
                 <tr><td rowspan='2'>Code one</td><td>Column a</td><td {width}>End</td></tr>\
                 <tr><td>Column b</td><td>End</td></tr></table></div>"
            ));

            assert!(lefts_of(&texts, "End")[0] > 4_000, "{layout} {width}: {texts:#?}");
        }
    }

    #[test]
    fn the_widest_cell_of_a_column_stays_on_one_line_beside_row_spans() {
        for size in 80..120 {
            let html = format!(
                "<style>@page {{ size: A4; margin: 15mm }} body {{ margin: 0; \
                 font: {}pt Archivo }} table {{ border-collapse: collapse }} \
                 td {{ border: 1px solid; padding: 6px }}</style>\
                 <table><tr><td rowspan='2'>Entrega parcial</td><td>Precio unitario</td>\
                 <td>Pago a 30</td></tr><tr><td>Producto A</td><td>12.450,00 EUR</td></tr></table>",
                size as f32 / 10.0
            );
            let compiled = compiled(&html);
            let built =
                super::tree::build(compiled.body.get("layout"), &LIMITS, None).expect("a tree");
            let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;

            assert_eq!(most_lines(&pages[0].node), 1, "at {size} tenths of a point");
        }
    }

    /// The most lines a text in `node` takes.
    fn most_lines(node: &crate::layout::tree::Node) -> usize {
        let own = node.lines.len();

        node.children.iter().map(most_lines).fold(own, usize::max)
    }

    #[test]
    fn tables_with_row_spans_nest_as_deep_as_tables_without() {
        for attributes in ["", "style='width: auto; table-layout: fixed'"] {
            let mut html = "Innermost".to_owned();
            for _ in 0..7 {
                html = format!(
                    "<table {attributes}><tr><td rowspan='2'>Col</td><td>{html}</td></tr>\
                     <tr><td>End</td></tr></table>"
                );
            }
            let texts = placed_texts(&html);

            assert!(texts.iter().any(|(_, text, _)| text == "Innermost"), "{texts:#?}");
        }
    }

    #[test]
    fn the_columns_of_nested_tables_with_row_spans_line_up() {
        let inner = joined_rows("", true, 1).replace("Col", "Inner").replace("End", "Last");
        let texts = placed_texts(&format!(
            "{ROWSPAN_STYLE}{}",
            joined_rows("", true, 1).replacen("Col a", &inner, 1)
        ));

        for word in ["Col", "End", "Inner", "Last"] {
            assert_eq!(lefts_of(&texts, word).len(), 1, "{word}: {texts:#?}");
        }
    }

    #[test]
    fn a_cell_over_a_column_of_a_stated_width_widens_the_others() {
        let long = "A note about the service that takes several lines in its cell. ".repeat(4);
        let html = format!(
            "{ROWSPAN_STYLE}<div style='width: 260pt'><table><tr><td rowspan='2'>One</td>\
             <td width='40'>a</td><td>b</td><td>End {long}</td></tr><tr>\
             <td colspan='2'>Extraordinarily_long_joined_word</td><td>End</td></tr></table></div>"
        );
        let findings = findings(&html);

        assert!(
            findings.iter().all(|finding| !finding.contains("overflows_parent")),
            "{findings:#?}"
        );
    }

    /// Each text leaf of the laid-out pages, with its left edge on its page and its page.
    fn placed_texts(html: &str) -> Vec<(usize, String, f32)> {
        use crate::layout::tree::Node;

        fn walk(node: &Node, x: f32, page: usize, out: &mut Vec<(usize, String, f32)>) {
            let left = x + node.frame.left;
            if let Some(text) = &node.text {
                let words: String = text.spans().iter().map(|span| span.text.as_str()).collect();
                out.push((page, words.trim().to_owned(), left));
            }
            for child in &node.children {
                walk(child, left, page, out);
            }
        }

        let compiled = compiled(html);
        let built = super::tree::build(compiled.body.get("layout"), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        let mut out = Vec::new();
        for (index, page) in pages.iter().enumerate() {
            walk(&page.node, 0.0, index, &mut out);
        }
        out
    }

    #[test]
    fn an_auto_grid_column_lines_up_across_rows_and_pages() {
        let rows: String = (0..60)
            .map(|index| {
                let value = if index == 3 { "A much longer amount" } else { "12" };
                format!("<div>Item {index}</div><div>{value}</div>")
            })
            .collect();
        let texts = placed_texts(&format!(
            "<style>@page {{ size: A5; margin: 30pt }} .g {{ display: grid; \
             grid-template-columns: 1fr auto; column-gap: 10pt }}</style><div class='g'>{rows}</div>"
        ));
        let lefts: Vec<(usize, f32)> = texts
            .iter()
            .filter(|(_, text, _)| text == "12" || text.starts_with("A much"))
            .map(|(page, _, left)| (*page, *left))
            .collect();

        assert_eq!(lefts.len(), 60, "{texts:?}");
        assert!(lefts.iter().any(|(page, _)| *page > 0), "the grid spans pages: {lefts:?}");
        // Every value starts where the widest one does, on every page, as Chromium sizes the
        // track once for the whole grid.
        let first = lefts[0].1;
        assert!(lefts.iter().all(|(_, left)| (left - first).abs() < 0.01), "{lefts:?}");
    }

    #[test]
    fn a_word_wider_than_its_box_overflows_as_in_chromium_unless_css_lets_it_break() {
        let text = |html: &str| {
            let pdf = pdf(html).expect("a PDF");
            Document::load_mem(&pdf).expect("a PDF").extract_text(&[1]).expect("text")
        };
        let long = "Pneumonoultramicroscopicsilicovolcanoconiosis";
        let style = "<style>@page { size: A5; margin: 30pt } div { width: 90pt }</style>";

        // overflow-wrap: normal, the default, keeps the word whole on its own line.
        let whole = text(&format!("{style}<div><p>Lung {long} disease</p></div>"));
        assert!(whole.contains(long), "{whole}");
        // The check names the word that passes its box instead of a broken word.
        let found = findings(&format!("{style}<div><p>Lung {long} disease</p></div>"));
        assert!(found.iter().any(|finding| finding.contains("overflows_parent")), "{found:?}");
        assert!(found.iter().all(|finding| !finding.contains("word_broken")), "{found:?}");

        // white-space: nowrap keeps the whole text on one line.
        let one_line = text(&format!(
            "{style}<div><p style='white-space: nowrap'>one two three four five six seven</p></div>"
        ));
        assert!(
            one_line.lines().any(|line| line.contains("one two three four five six seven")),
            "{one_line}"
        );
        // Copied, it reads with the spaces Chromium writes, not no-break spaces.
        assert!(!one_line.contains('\u{a0}'), "{one_line:?}");

        // overflow-wrap: break-word breaks the word to fit, as before.
        let broken =
            text(&format!("{style}<div style='overflow-wrap: break-word'><p>{long}</p></div>"));
        assert!(!broken.contains(long), "{broken}");
    }

    #[test]
    fn a_slash_before_a_letter_is_no_place_to_break_a_line_as_in_chromium() {
        let pdf = pdf("<style>@page { size: A5; margin: 30pt } div { width: 40pt }</style>
             <div>alpha/beta/gamma</div><div>see http://x.org/alpha/beta now</div>
             <div>alpha-beta-gamma</div>")
        .expect("a PDF");
        let text = Document::load_mem(&pdf).expect("a PDF").extract_text(&[1]).expect("text");
        let lines: Vec<&str> = text.lines().map(str::trim).collect();

        assert!(lines.contains(&"alpha/beta/gamma"), "{lines:?}");
        assert!(lines.contains(&"http://x.org/alpha/beta"), "{lines:?}");
        // A hyphen is still a place to break.
        assert!(lines.contains(&"alpha-"), "{lines:?}");
    }

    #[test]
    fn content_wider_than_the_page_shrinks_the_whole_document_to_fit_as_in_chromium() {
        let html = "<style>@page { size: A5; margin: 30pt } body { margin: 0 }</style>
             <p>Mark</p><div style='width: 500pt; height: 20pt'>Wide</div>
             <input name='code' style='width: 100pt; height: 20pt'>";
        let tree = compiled(html);
        let built = super::tree::build(tree.body.get("layout"), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        let content = pages[0].width - 60.0;

        // The page keeps its size and margins; its content is drawn at the scale that fits the
        // widest box, as Chromium prints it.
        assert!((pages[0].width - 419.53).abs() < 0.1, "{}", pages[0].width);
        assert!((pages[0].scale - content / 500.0).abs() < 0.002, "{}", pages[0].scale);

        // The form field is placed where its box is drawn, at the same scale.
        let pdf = pdf(html).expect("a PDF");
        let widths = widget_widths(&pdf);
        assert!((widths[0] - 100.0 * pages[0].scale).abs() < 0.1, "{widths:?}");

        // Chromium shrinks no further than two thirds.
        let html =
            "<style>@page { size: A5; margin: 30pt }</style><div style='width: 1000pt'>x</div>";
        let tree = compiled(html);
        let built = super::tree::build(tree.body.get("layout"), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        assert!((pages[0].scale - 2.0 / 3.0).abs() < 0.001, "{}", pages[0].scale);

        // Content that fits is not scaled.
        let tree = compiled("<p>Narrow</p>");
        let built = super::tree::build(tree.body.get("layout"), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        assert_eq!(pages[0].scale, 1.0);
    }

    #[test]
    fn margin_boxes_keep_their_size_and_place_on_a_shrunk_page_as_in_chromium() {
        use crate::layout::tree::Node;

        /// The left edge and width of the text leaf holding `word`, laid out on the page.
        fn find(node: &Node, x: f32, word: &str) -> Option<(f32, f32)> {
            let left = x + node.frame.left;
            if let Some(text) = &node.text
                && text.spans().iter().any(|span| span.text.contains(word))
            {
                return Some((left, node.frame.width));
            }
            node.children.iter().find_map(|child| find(child, left, word))
        }

        let html = "<style>@page { size: A5; margin: 40pt; @top-center { content: 'Header' }
                 @bottom-right { content: 'Page ' counter(page) } } body { margin: 0 }</style>
             <p>Mark</p><div style='width: 500pt; height: 10pt'></div>";
        let tree = compiled(html);
        let built = super::tree::build(tree.body.get("layout"), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        let page = &pages[0];

        assert!(page.scale < 0.7, "{}", page.scale);
        // The header is centred on the page's own width, and drawn unscaled.
        let (left, width) = find(&page.node, 0.0, "Header").expect("the header");
        assert!((left + width / 2.0 - page.width / 2.0).abs() < 0.5, "{left} {width}");
        let pdf = pdf(html).expect("a PDF");
        let text = Document::load_mem(&pdf).expect("a PDF").extract_text(&[1]).expect("text");
        assert!(text.contains("Header") && text.contains("Page 1"), "{text}");
    }

    #[test]
    fn an_empty_field_draws_its_placeholder_but_holds_no_value() {
        let pdf = pdf("<input name='when' type='date'><input name='who' placeholder='Your name'>")
            .expect("a PDF");
        let document = Document::load_mem(&pdf).expect("a PDF");
        let text = document.extract_text(&[1]).unwrap_or_default();
        let raw = String::from_utf8_lossy(&pdf);

        // The masks are drawn in the widgets' appearances, which text extraction does not read,
        // so they are looked for in the file; the fields' values stay empty.
        assert!(raw.contains("mm/dd/yyyy") && raw.contains("Your name"), "{text}");
        assert!(!raw.contains("/V (mm/dd/yyyy)") && !raw.contains("/V (Your name)"));
    }

    /// The lines of each text leaf on the first page, with their text.
    fn text_lines(html: &str) -> Vec<(String, Vec<(f32, f32)>)> {
        use crate::layout::tree::Node;

        fn walk(node: &Node, out: &mut Vec<(String, Vec<(f32, f32)>)>) {
            if let Some(text) = &node.text {
                let words: String = text.spans().iter().map(|span| span.text.as_str()).collect();
                let lines = node.lines.iter().map(|line| (line.x, line.width)).collect();
                out.push((words.trim().to_owned(), lines));
            }
            for child in &node.children {
                walk(child, out);
            }
        }

        let tree = compiled(html);
        let built = super::tree::build(tree.body.get("layout"), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        let mut out = Vec::new();
        walk(&pages[0].node, &mut out);
        out
    }

    #[test]
    fn text_indent_takes_lengths_percentages_and_hanging_values() {
        let lines = text_lines(
            "<!doctype html><style>body { margin: 0; font: 10pt Archivo } div { width: 200pt }
             p { margin: 0 }</style>
             <div><p style='text-indent: 10%'>Words that wrap onto a second line in this narrow box of text</p>
             <p style='text-indent: -15pt; padding-left: 15pt'>Hanging words that wrap onto a second line in this box</p></div>",
        );

        // A percentage is of the box's width; a negative indent hangs the first line out.
        assert!((lines[0].1[0].0 - 20.0).abs() < 0.01, "{lines:?}");
        assert_eq!(lines[0].1[1].0, 0.0, "{lines:?}");
        assert!((lines[1].1[0].0 + 15.0).abs() < 0.01, "{lines:?}");
        assert_eq!(lines[1].1[1].0, 0.0, "{lines:?}");
    }

    #[test]
    fn word_spacing_widens_each_space_and_word_break_sets_where_lines_break() {
        let lines = text_lines(
            "<!doctype html><style>body { margin: 0; font: 10pt Archivo } div { width: 60pt }
             p { margin: 0 }</style>
             <p>a b c</p><p style='word-spacing: 10pt'>a b c</p>
             <div><p style='word-break: break-all'>Supercalifragilistic</p>
             <p lang='ja' style='word-break: keep-all'>日本語のテキストです 次</p></div>",
        );

        // Two spaces, each 10pt wider.
        assert!((lines[1].1[0].1 - lines[0].1[0].1 - 20.0).abs() < 0.01, "{lines:?}");
        // break-all breaks between any two letters, filling each line.
        assert!(lines[2].1.len() > 1 && lines[2].1[0].1 > 50.0, "{lines:?}");
        // keep-all keeps the CJK word whole: it breaks only at the space.
        assert_eq!(lines[3].1.len(), 2, "{lines:?}");
    }

    #[test]
    fn positioned_boxes_paint_by_z_index_over_and_under_the_flow() {
        let pdf = pdf("<!doctype html><style>body { margin: 0; font: 10pt Archivo }</style>
             <div style='position: absolute; top: 0; z-index: 2'>Top</div>
             <div style='position: absolute; top: 0'>Over</div>
             <div style='position: absolute; top: 0; z-index: -1'>Under</div><p>Flow</p>")
        .expect("a PDF");
        let text = Document::load_mem(&pdf).expect("a PDF").extract_text(&[1]).expect("text");
        let order: Vec<&str> = ["Under", "Flow", "Over", "Top"]
            .into_iter()
            .filter(|word| text.contains(word))
            .collect();
        let at = |word: &str| text.find(word).unwrap_or(usize::MAX);

        // Painted in CSS order: negative z-index, the flow, positioned boxes, positive z-index.
        assert_eq!(order.len(), 4, "{text}");
        assert!(
            at("Under") < at("Flow") && at("Flow") < at("Over") && at("Over") < at("Top"),
            "{text}"
        );
    }

    #[test]
    fn first_line_sets_the_first_line_in_its_own_style_and_breaks_it_there() {
        let html =
            "<!doctype html><style>body { margin: 0; font: 10pt Archivo } div { width: 150pt }
             p { margin: 0 } p.lead::first-line { font-size: 15pt; color: #ff0000 }</style>
             <div><p class='lead'>Words that wrap onto several lines in this narrow box</p>
             <p>Words that wrap onto several lines in this narrow box</p></div>";
        // As Chromium sets them: the larger first line holds one word fewer, and the rest of the
        // text follows at its own size.
        assert_eq!(
            pages(html)[0],
            [
                "Words that wrap onto",
                "several lines in this narrow box",
                "Words that wrap onto several",
                "lines in this narrow box",
            ]
        );
    }

    /// A native document holding one paragraph that wraps, with `lineMetrics` as given.
    fn line_metrics_document(line_metrics: Option<&str>) -> serde_json::Value {
        let text = json!({
            "type": "text",
            "properties": { "style": { "fontFamily": "Helvetica", "fontSize": 11, "width": 120 } },
            "children": ["Words that wrap onto several lines in this narrow box"],
        });
        let page = json!({ "type": "page", "properties": { "size": "A5" }, "children": [text] });
        let mut properties = serde_json::Map::new();
        if let Some(value) = line_metrics {
            properties.insert("lineMetrics".into(), json!(value));
        }
        json!({ "type": "document", "properties": properties, "children": [page] })
    }

    /// The top of each line of the first text, from the page's top.
    fn line_tops(layout: &serde_json::Value) -> Vec<f32> {
        use crate::layout::tree::Node;

        fn first_text(node: &Node, y: f32) -> Option<Vec<f32>> {
            let top = y + node.frame.top;
            if node.text.is_some() {
                return Some(node.lines.iter().map(|line| top + line.y).collect());
            }
            node.children.iter().find_map(|child| first_text(child, top))
        }

        let built = super::tree::build(Some(layout), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        first_text(&pages[0].node, 0.0).expect("a text")
    }

    #[test]
    fn pixel_line_metrics_round_each_metric_to_a_whole_pixel() {
        use crate::fonts::{Family, fonts};

        let fonts = fonts();
        let (face, _) = fonts.resolve(Family::HELVETICA, 400.0, false);
        let face = fonts.face(face);
        // 10.5 CSS pixels.
        let (ascent, descent, gap) = super::text::pixel_metrics(&face, 7.875);

        for value in [ascent, descent, gap] {
            assert_eq!((value / 0.75).fract(), 0.0, "{ascent} {descent} {gap}");
        }
        assert!(ascent > 0.0 && descent > 0.0, "{ascent} {descent}");
    }

    #[test]
    fn a_document_without_line_metrics_keeps_the_font_s_own() {
        let render = |layout: &serde_json::Value| {
            super::generate(Some(layout), None, &LIMITS).expect("a PDF")
        };
        let font = line_metrics_document(Some("font"));
        let unset = line_metrics_document(None);
        let pixel = line_metrics_document(Some("pixel"));

        assert_eq!(render(&font), render(&unset));
        let (own, rounded) = (line_tops(&unset), line_tops(&pixel));
        assert!(own.len() > 1 && rounded.len() > 1, "{own:?} {rounded:?}");
        assert_ne!(own[1], rounded[1], "{own:?} {rounded:?}");
    }

    #[test]
    fn line_metrics_other_than_font_or_pixel_are_refused() {
        let error = super::generate(Some(&line_metrics_document(Some("browser"))), None, &LIMITS)
            .expect_err("refused");
        assert!(error.contains("/properties/lineMetrics"), "{error}");
    }

    #[test]
    fn pixel_line_metrics_never_collapse_a_line() {
        use crate::fonts::{Family, fonts};

        let fonts = fonts();
        let (face, _) = fonts.resolve(Family::HELVETICA, 400.0, false);
        let (ascent, descent, gap) = super::text::pixel_metrics(&fonts.face(face), 1.0);

        assert!(ascent + descent > 0.0, "{ascent} {descent}");
        assert!(gap >= 0.0, "{gap}");
    }

    /// The pixel line height (rounded ascent + descent + gap) of a family's regular face at
    /// `pixels` CSS pixels, in CSS pixels.
    fn pixel_line_height(family: &str, pixels: f32) -> f32 {
        use crate::fonts::{Family, fonts};

        let fonts = fonts();
        let family = Family::from_name(family).expect("a family");
        let (face, _) = fonts.resolve(family, 400.0, false);
        let (ascent, descent, gap) = super::text::pixel_metrics(&fonts.face(face), pixels * 0.75);
        (ascent + descent + gap) / 0.75
    }

    /// Chromium on Linux (Skia over FreeType) rounds the font file's own metrics: hhea, or the
    /// OS/2 typographic ones when USE_TYPO_METRICS is set. Not the standard-14 substitutes.
    #[test]
    fn pixel_line_metrics_round_the_font_file_s_own_metrics() {
        // hhea ascender, descender, line gap and units per em of each regular face. Archivo
        // sets USE_TYPO_METRICS, with typographic metrics equal to its hhea ones.
        let faces = [
            ("Helvetica", 1854.0, -434.0, 67.0, 2048.0),
            ("Times-Roman", 1825.0, -443.0, 87.0, 2048.0),
            ("Courier", 1705.0, -615.0, 0.0, 2048.0),
            ("Archivo", 878.0, -210.0, 0.0, 1000.0),
        ];
        for (family, ascender, descender, gap, units) in faces {
            for tenths in (60..=360).step_by(5) {
                let pixels = tenths as f32 / 10.0;
                let round = |value: f32| (value / units * pixels).round();
                let expected = round(ascender) + round(-descender) + round(gap);
                let height = pixel_line_height(family, pixels);
                assert!((height - expected).abs() < 1e-3, "{family} {pixels}px: {height}");
            }
        }

        // The cases the fidelity fixture measured against Chromium (Liberation Sans).
        assert_eq!(pixel_line_height("Helvetica", 10.5), 12.0);
        assert_eq!(pixel_line_height("Helvetica", 12.0), 14.0);
        assert_eq!(pixel_line_height("Times-Roman", 12.0), 15.0);
    }

    /// DejaVu Sans, the last fallback, rounds its own hhea metrics too: 1901 / -483 / 0.
    #[test]
    fn pixel_line_metrics_of_the_symbols_face_are_its_own() {
        use crate::fonts::{Family, fonts};

        let fonts = fonts();
        let (sans, _) = fonts.resolve(Family::HELVETICA, 400.0, false);
        let symbols = fonts.face_for(sans, '\u{2603}').expect("a face for a snowman");
        assert_ne!(symbols, sans);
        let (ascent, descent, gap) = super::text::pixel_metrics(&fonts.face(symbols), 10.5 * 0.75);

        assert_eq!((ascent / 0.75, descent / 0.75, gap / 0.75), (10.0, 2.0, 0.0));
    }

    /// The baseline of each text object on the first page, from the page's top, in points.
    fn drawn_baselines(pdf: &[u8]) -> Vec<f32> {
        let document = Document::load_mem(pdf).expect("a PDF");
        let page = *document.get_pages().values().next().expect("a page");
        let content = document.get_page_content(page);
        let content = lopdf::content::Content::decode(&content).expect("operations");
        content
            .operations
            .iter()
            .filter(|operation| operation.operator == "Tm")
            .map(|operation| match &operation.operands[5] {
                Object::Real(y) => *y as f32,
                Object::Integer(y) => *y as f32,
                other => panic!("a number, not {other:?}"),
            })
            .collect()
    }

    /// Chromium 156 puts half the leading, rounded down to a whole CSS pixel, above the glyphs and
    /// draws every baseline on the nearest pixel from the corner of the page's content box. Lines
    /// of Archivo at 14px/1.45 (20.3 px apart) fall 20, 20, 21 pixels apart. A 15 mm margin puts
    /// that corner 57 px down the page, the pixel nearest to 56.69.
    #[test]
    fn pixel_line_metrics_draw_baselines_on_whole_pixels() {
        let html = "<style>@page { size: A5; margin: 15mm } body { margin: 0 }</style>
             <p style='margin: 0; width: 120px; font: 14px/1.45 Archivo, sans-serif'>Words that
             wrap onto several lines in this narrow box, and then a few lines more</p>
             <p style='margin: 0; font: 16px \"Liberation Serif\", serif'>One line</p>";
        let baselines = drawn_baselines(&pdf(html).expect("a PDF"));
        assert!(baselines.len() > 4, "{baselines:?}");

        // 12 px of ascent and 2.65 of half leading, rounded down, in each 20.3 px line, then 14 px
        // of ascent and 0.5 of half leading, rounded down as well, in an 18 px line.
        let top = 57.0;
        // 20.3 px in 64ths of a pixel, rounded down, as Chromium keeps it.
        const LINE: f32 = 1299.0 / 64.0;
        let lines = baselines.len() - 1;
        let mut expected: Vec<f32> =
            (0..lines).map(|line| top + (line as f32 * LINE + 14.0).round()).collect();
        expected.push(top + (lines as f32 * LINE + 14.0).round());
        let pixels: Vec<f32> = baselines.iter().map(|y| y / 0.75).collect();
        for (pixel, expected) in pixels.iter().zip(&expected) {
            assert!((pixel - expected).abs() < 0.01, "{pixels:?} against {expected:?}");
        }
    }

    /// A table cell: a text in `column` of an automatic table, 4 pt of padding.
    fn auto_cell(id: &str, column: u8, text: &str) -> serde_json::Value {
        json!({
            "type": "text",
            "properties": {
                "id": id, "role": "cell", "sharedColumn": column,
                "style": { "fontFamily": "Helvetica", "fontSize": 10, "padding": 4 },
            },
            "children": [text],
        })
    }

    fn auto_row(cells: Vec<serde_json::Value>) -> serde_json::Value {
        json!({
            "type": "view",
            "properties": { "role": "row", "style": { "flexDirection": "row" } },
            "children": cells,
        })
    }

    /// An automatic table with `rows`, as wide as its content up to its room, styled as the
    /// HTML compiler styles one.
    fn auto_table(id: &str, rows: Vec<serde_json::Value>) -> serde_json::Value {
        json!({
            "type": "view",
            "properties": {
                "id": id, "role": "table", "autoTableColumns": true,
                "style": { "alignSelf": "flex-start", "maxWidth": "100%" },
            },
            "children": rows,
        })
    }

    /// `table` in a box `width` points wide, on an A4 page.
    fn auto_document(width: f32, table: serde_json::Value) -> serde_json::Value {
        let room = json!({ "type": "view", "properties": { "style": { "width": width } },
            "children": [table] });
        let page = json!({ "type": "page", "properties": { "size": "A4" }, "children": [room] });
        json!({ "type": "document", "properties": {}, "children": [page] })
    }

    /// Each named node's width and the widths of its lines.
    fn named_frames(
        layout: &serde_json::Value,
    ) -> std::collections::HashMap<String, (f32, Vec<f32>)> {
        use crate::layout::tree::Node;

        fn walk(node: &Node, found: &mut std::collections::HashMap<String, (f32, Vec<f32>)>) {
            if let Some(id) = &node.anchor {
                let lines = node.lines.iter().map(|line| line.width).collect();
                found.insert(id.to_string(), (node.frame.width, lines));
            }
            for child in &node.children {
                walk(child, found);
            }
        }

        let built = super::tree::build(Some(layout), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        let mut found = std::collections::HashMap::new();
        walk(&pages[0].node, &mut found);
        found
    }

    const LONG_CELL: &str = "a much longer cell than this narrow box has room for";

    #[test]
    fn an_auto_table_is_as_wide_as_its_columns_widest_content_together() {
        // The widest cell of each column is in a different row: a browser's table is as wide as
        // both together, so neither wraps.
        let table = auto_table(
            "table",
            vec![
                auto_row(vec![
                    auto_cell("a", 0, "A wide first cell of text"),
                    auto_cell("b", 1, "b"),
                ]),
                auto_row(vec![
                    auto_cell("c", 0, "c"),
                    auto_cell("d", 1, "Another wide second cell of text"),
                ]),
            ],
        );
        let frames = named_frames(&auto_document(500.0, table));
        let (a, a_lines) = &frames["a"];
        let (d, d_lines) = &frames["d"];
        assert_eq!((a_lines.len(), d_lines.len()), (1, 1), "{frames:?}");
        assert!((frames["table"].0 - (a + d)).abs() < 0.01, "{frames:?}");
        assert!((frames["c"].0 - a).abs() < 0.01 && (frames["b"].0 - d).abs() < 0.01, "{frames:?}");
    }

    #[test]
    fn a_cell_over_two_columns_widens_them_and_every_row_lines_up() {
        let mut spanning =
            auto_cell("span", 0, "Spanning two unequal columns with its own longer content");
        spanning["properties"]["columnSpan"] = json!(2);
        let table = auto_table(
            "table",
            vec![
                auto_row(vec![
                    auto_cell("a", 0, "Narrow"),
                    auto_cell("b", 1, "A wider column of text"),
                    auto_cell("c", 2, "Mid column"),
                ]),
                auto_row(vec![spanning, auto_cell("right", 2, "Right")]),
            ],
        );
        let frames = named_frames(&auto_document(500.0, table));
        let (span, lines) = &frames["span"];
        assert_eq!(lines.len(), 1, "{frames:?}");
        assert!((frames["a"].0 + frames["b"].0 - span).abs() < 0.01, "{frames:?}");
        assert!((frames["c"].0 - frames["right"].0).abs() < 0.01, "{frames:?}");
        assert_eq!(frames["c"].1.len(), 1, "{frames:?}");
    }

    #[test]
    fn a_shifted_span_moves_off_the_baseline_and_the_line_grows_to_hold_it() {
        use crate::layout::tree::Node;

        let text = |id: &str, shift: Option<f32>| {
            let mut span =
                json!({ "type": "text", "properties": { "style": {} }, "children": ["2"] });
            if let Some(shift) = shift {
                span["properties"]["style"]["baselineShift"] = json!(shift);
            }
            json!({ "type": "text", "properties": { "id": id,
                "style": { "fontFamily": "Helvetica", "fontSize": 10 } },
                "children": ["H", span, "O"] })
        };
        let page = json!({ "type": "page", "properties": { "size": "A4" },
            "children": [text("plain", None), text("up", Some(4.0)), text("down", Some(-5.0))] });
        let document = json!({ "type": "document", "properties": {}, "children": [page] });
        let built = super::tree::build(Some(&document), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        fn walk(node: &Node, found: &mut std::collections::HashMap<String, (f32, f32)>) {
            if let (Some(id), Some(line)) = (&node.anchor, node.lines.first()) {
                found.insert(id.to_string(), (line.height, line.ascent));
            }
            for child in &node.children {
                walk(child, found);
            }
        }
        let mut lines = std::collections::HashMap::new();
        walk(&pages[0].node, &mut lines);
        let (height, ascent) = lines["plain"];
        let (up_height, up_ascent) = lines["up"];
        let (down_height, down_ascent) = lines["down"];
        assert!((up_ascent - (ascent + 4.0)).abs() < 0.001, "{lines:?}");
        assert!((up_height - (height + 4.0)).abs() < 0.001, "{lines:?}");
        assert!((down_ascent - ascent).abs() < 0.001, "{lines:?}");
        assert!((down_height - (height + 5.0)).abs() < 0.001, "{lines:?}");
    }

    #[test]
    fn baseline_shift_must_be_a_length() {
        let span = json!({ "type": "text", "properties": { "style": { "baselineShift": "up" } },
            "children": ["2"] });
        let text = json!({ "type": "text", "properties": {}, "children": ["H", span] });
        let page = json!({ "type": "page", "properties": {}, "children": [text] });
        let document = json!({ "type": "document", "properties": {}, "children": [page] });
        let error = super::tree::build(Some(&document), &LIMITS, None).err().expect("refused");
        assert!(error.to_string().contains("baselineShift"), "{error}");
    }

    /// A grid `minHeight` points tall of `rows` rows of 20-point boxes, on A4 pages, with
    /// `splitMinHeight` as given: the height of each row on each page.
    fn grid_rows(rows: usize, min_height: f32, split: Option<bool>) -> Vec<Vec<f32>> {
        use crate::layout::tree::Node;

        let rows: Vec<serde_json::Value> = (0..rows)
            .map(|row| {
                json!({ "type": "view", "children": [], "properties": {
                    "id": format!("row{row}"), "style": { "minHeight": 20 } } })
            })
            .collect();
        let grid = json!({ "type": "view", "properties": { "style": {
            "display": "grid", "minHeight": min_height } }, "children": rows });
        let page = json!({ "type": "page", "properties": { "size": "A4" }, "children": [grid] });
        let mut properties = serde_json::Map::new();
        if let Some(split) = split {
            properties.insert("splitMinHeight".into(), json!(split));
        }
        let document = json!({ "type": "document", "properties": properties, "children": [page] });

        fn walk(node: &Node, found: &mut Vec<f32>) {
            if node.anchor.as_deref().is_some_and(|id| id.starts_with("row")) {
                found.push(node.frame.height);
            }
            for child in &node.children {
                walk(child, found);
            }
        }
        let built = super::tree::build(Some(&document), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        pages
            .iter()
            .map(|page| {
                let mut found = Vec::new();
                walk(&page.node, &mut found);
                found
            })
            .collect()
    }

    /// The tops and heights of the texts on each page of a flex column with 15 points of top
    /// padding and 60 texts with 10.5-point margins, `min_height` as their `minHeight` and
    /// `split` as the document's `splitFlexMargins`.
    fn flex_rows(min_height: Option<&str>, split: bool) -> Vec<Vec<(f32, f32)>> {
        use crate::layout::tree::Node;

        let rows: Vec<serde_json::Value> = (0..60)
            .map(|row| {
                let mut style = json!({ "fontSize": 10.5, "lineHeight": 1.4,
                    "marginTop": 10.5, "marginBottom": 10.5 });
                if let Some(least) = min_height {
                    style["minHeight"] = json!(least);
                }
                json!({ "type": "text", "children": [format!("Row {row}")],
                    "properties": { "id": format!("row{row}"), "style": style } })
            })
            .collect();
        let column = json!({ "type": "view", "properties": { "style": {
            "flexDirection": "column", "paddingTop": 15 } }, "children": rows });
        let page = json!({ "type": "page", "properties": { "size": "A4" }, "children": [column] });
        let document = json!({ "type": "document", "properties": { "splitFlexMargins": split },
            "children": [page] });

        fn walk(node: &Node, found: &mut Vec<(f32, f32)>) {
            if node.anchor.as_deref().is_some_and(|id| id.starts_with("row")) {
                found.push((node.frame.top, node.frame.height));
            }
            for child in &node.children {
                walk(child, found);
            }
        }
        let built = super::tree::build(Some(&document), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        pages
            .iter()
            .map(|page| {
                let mut found = Vec::new();
                walk(&page.node, &mut found);
                found
            })
            .collect()
    }

    #[test]
    fn a_content_least_height_keeps_a_flex_item_as_tall_as_its_lines() {
        // Without a least height the part of the column cut to a page shrinks its texts to fit;
        // `minHeight: "auto"` keeps each one as tall as its line.
        let shrunk = flex_rows(None, false);
        assert!(shrunk[1].iter().any(|(_, height)| *height < 14.69), "{shrunk:?}");
        let kept = flex_rows(Some("auto"), false);
        for page in &kept {
            assert!(page.iter().all(|(_, height)| (height - 14.7).abs() < 0.01), "{kept:?}");
        }
    }

    #[test]
    fn a_split_flex_margin_goes_on_to_the_next_page() {
        // 23 rows, 35.7 points apart, fill the first page; the margin above the 24th crosses
        // its foot, 4.71 points of it below. Dropped, the row starts the next page; split, it
        // starts that far down.
        let dropped = flex_rows(Some("auto"), false);
        let split = flex_rows(Some("auto"), true);
        assert_eq!((dropped[0].len(), split[0].len()), (23, 23));
        assert!(dropped[1][0].0.abs() < 0.01, "{dropped:?}");
        assert!((split[1][0].0 - 4.71).abs() < 0.01, "{:?}", split[1][0]);
        // On the second page the last row's own margin crosses the foot: what is left of it goes
        // on with the next row's, as in Chromium.
        let (last_top, last_height) = split[1][split[1].len() - 1];
        let left = last_top + last_height + 21.0 - 841.89;
        assert!(left > 10.5 && left < 21.0, "{left}");
        assert!((split[2][0].0 - left).abs() < 0.01, "{:?} {left}", split[2][0]);
    }

    #[test]
    fn split_flex_margins_is_true_or_false() {
        let page = json!({ "type": "page", "properties": {}, "children": [] });
        let document = json!({ "type": "document", "properties": { "splitFlexMargins": 1 },
            "children": [page] });
        let error = super::generate(Some(&document), None, &LIMITS).expect_err("refused");
        assert!(error.contains("/properties/splitFlexMargins"), "{error}");
    }

    /// The top of the text after a text with `style`, 800 points down an A4 page with a
    /// document's `properties`, on the second page.
    fn after_a_divided_text(style: serde_json::Value, properties: serde_json::Value) -> f32 {
        use crate::layout::tree::Node;

        let spacer = json!({ "type": "view", "properties": { "style": { "height": 800 } },
            "children": [] });
        let divided = json!({ "type": "text", "properties": { "style": style },
            "children": ["One line"] });
        let after = json!({ "type": "text", "properties": { "id": "after" },
            "children": ["After"] });
        let page = json!({ "type": "page", "properties": { "size": "A4" },
            "children": [spacer, divided, after] });
        let document = json!({ "type": "document", "properties": properties,
            "children": [page] });

        fn find(node: &Node) -> Option<f32> {
            if node.anchor.as_deref() == Some("after") {
                return Some(node.frame.top);
            }
            node.children.iter().find_map(find)
        }
        let built = super::tree::build(Some(&document), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        assert_eq!(pages.len(), 2);
        find(&pages[1].node).expect("the text after on the second page")
    }

    #[test]
    fn a_set_height_of_a_divided_text_is_used_up_by_the_room_on_its_page() {
        // The 100-point text starts 800 points down: its first piece takes the 41.89 points to
        // the foot of the page, as a view's does, and 58.11 go on.
        let after = after_a_divided_text(json!({ "height": 100 }), json!({}));
        assert!((after - 58.11).abs() < 0.01, "{after}");
        // Its padding is in the room the first piece takes; a content-box height is of the box
        // inside it.
        let after = after_a_divided_text(
            json!({ "height": 100, "paddingTop": 10, "boxSizing": "content-box" }),
            json!({}),
        );
        assert!((after - 68.11).abs() < 0.01, "{after}");
    }

    #[test]
    fn a_least_height_of_a_divided_text_is_used_up_with_split_min_height() {
        let split =
            after_a_divided_text(json!({ "minHeight": 100 }), json!({ "splitMinHeight": true }));
        assert!((split - 58.11).abs() < 0.01, "{split}");
        // Without it, the rest keeps the whole least height, as a view's rest does.
        let whole = after_a_divided_text(json!({ "minHeight": 100 }), json!({}));
        assert!((whole - 100.0).abs() < 0.01, "{whole}");
    }

    /// The top of the footer of a flex column on the second page, under a 100-point header and
    /// a block of eight 75-point boxes with 45-point top margins, with `split` as the document's
    /// `splitFlexMargins`.
    fn footer_top_after_a_break(split: bool) -> f32 {
        use crate::layout::tree::Node;

        let boxes: Vec<serde_json::Value> = (0..8)
            .map(|_| {
                json!({ "type": "view", "properties": { "style": {
                "height": 75, "marginTop": 45 } }, "children": [] })
            })
            .collect();
        let main = json!({ "type": "view", "properties": { "style": { "display": "block" } },
            "children": boxes });
        let header = json!({ "type": "view", "properties": { "style": { "height": 100 } },
            "children": [] });
        let footer = json!({ "type": "text", "properties": { "id": "foot" },
            "children": ["Foot"] });
        let column = json!({ "type": "view", "properties": { "style": {
            "flexDirection": "column" } }, "children": [header, main, footer] });
        let page = json!({ "type": "page", "properties": { "size": "A4" }, "children": [column] });
        let document = json!({ "type": "document", "properties": { "splitFlexMargins": split },
            "children": [page] });

        fn find(node: &Node) -> Option<f32> {
            if node.anchor.as_deref() == Some("foot") {
                return Some(node.frame.top);
            }
            node.children.iter().find_map(find)
        }
        let built = super::tree::build(Some(&document), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        assert_eq!(pages.len(), 2);
        find(&pages[1].node).expect("the footer on the second page")
    }

    #[test]
    fn an_item_after_a_break_is_never_pulled_up_by_the_margins_lost_there() {
        // The sixth box ends 820 points down; the margin of the seventh crosses the foot of the
        // page and is lost. Stacked, the footer would come 195 points down the next page;
        // Chromium keeps it where it was, less the page: 100 + 8 × 120 − 841.89.
        let stacked = footer_top_after_a_break(false);
        assert!((stacked - 195.0).abs() < 0.01, "{stacked}");
        let kept = footer_top_after_a_break(true);
        assert!((kept - 218.11).abs() < 0.01, "{kept}");
    }

    /// The frames of the nodes with an `id` on each page of a laid-out `document`, by id.
    fn frames_by_id(
        document: &serde_json::Value,
    ) -> Vec<std::collections::HashMap<String, crate::layout::tree::Frame>> {
        use crate::layout::tree::Node;

        fn walk(
            node: &Node,
            found: &mut std::collections::HashMap<String, crate::layout::tree::Frame>,
        ) {
            if let Some(id) = node.anchor.as_deref() {
                found.entry(id.to_owned()).or_insert_with(|| node.frame);
            }
            if let Some(field) = &node.field {
                found.insert(format!("field:{}", field.name), node.frame);
            }
            for child in &node.children {
                walk(child, found);
            }
        }
        let built = super::tree::build(Some(document), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        pages
            .iter()
            .map(|page| {
                let mut found = std::collections::HashMap::new();
                walk(&page.node, &mut found);
                found
            })
            .collect()
    }

    /// Where a line of text in `face` at `size` has its baseline, with the font's own metrics:
    /// half its line gap above the ascent.
    fn first_baseline(face: &crate::fonts::Face, size: f32) -> f32 {
        (face.line_gap / 2.0 + face.ascent) * size
    }

    fn one_page(properties: serde_json::Value, children: serde_json::Value) -> serde_json::Value {
        let page = json!({ "type": "page", "properties": { "size": "A4" }, "children": children });
        json!({ "type": "document", "properties": properties, "children": [page] })
    }

    #[test]
    fn texts_on_the_baseline_line_up_their_first_lines() {
        use crate::fonts::{Family, fonts};

        let catalog = fonts();
        let (face, _) = catalog.resolve(Family::HELVETICA, 400.0, false);
        let baseline = |size: f32| first_baseline(&catalog.face(face), size);
        for align in ["baseline", "flex-end"] {
            let text = |id: &str, size: f32| {
                json!({ "type": "text", "children": ["Text"], "properties": { "id": id,
                    "style": { "fontSize": size, "alignSelf": align } } })
            };
            let row = json!({ "type": "view", "properties": { "style": {
                "flexDirection": "row" } }, "children": [text("big", 24.0), text("small", 10.0)] });
            let pages = frames_by_id(&one_page(json!({}), json!([row])));
            let (big, small) = (&pages[0]["big"], &pages[0]["small"]);
            if align == "baseline" {
                let (a, b) = (big.top + baseline(24.0), small.top + baseline(10.0));
                assert!((a - b).abs() < 0.01, "{a} {b}");
            } else {
                let (a, b) = (big.top + big.height, small.top + small.height);
                assert!((a - b).abs() < 0.01, "{a} {b}");
            }
        }
    }

    #[test]
    fn a_box_with_inline_middle_centres_on_half_the_x_height_above_the_baseline() {
        use crate::fonts::{Family, fonts};

        let catalog = fonts();
        let (face, _) = catalog.resolve(Family::HELVETICA, 400.0, false);
        let face = catalog.face(face);
        let square = "<svg xmlns='http://www.w3.org/2000/svg' width='30' height='30'/>";
        let row = json!({ "type": "view", "properties": { "style": { "flexDirection": "row",
            "alignItems": "baseline", "fontSize": 12 } }, "children": [
            { "type": "text", "children": ["Pay"], "properties": { "id": "text",
                "style": { "alignSelf": "baseline" } } },
            { "type": "svg", "children": [], "properties": { "id": "box", "src": square,
                "inlineMiddle": true,
                "style": { "width": 30, "height": 30, "alignSelf": "baseline" } } },
        ] });
        let pages = frames_by_id(&one_page(json!({}), json!([row])));
        let (text, square) = (&pages[0]["text"], &pages[0]["box"]);
        let baseline = text.top + first_baseline(&face, 12.0);
        let middle = square.top + 15.0;
        let expected = baseline - face.x_height(12.0) / 2.0;
        assert!((middle - expected).abs() < 0.01, "{middle} {expected}");
    }

    #[test]
    fn fields_on_the_baseline_sit_where_chromium_puts_their_controls() {
        use crate::fonts::{Family, fonts};

        let catalog = fonts();
        let (face, _) = catalog.resolve(Family::HELVETICA, 400.0, false);
        let ascent = first_baseline(&catalog.face(face), 12.0);
        let field = |name: &str, kind: &str, style: serde_json::Value| {
            let mut field = json!({ "type": "field", "children": [], "properties": {
                "kind": kind, "label": name, "name": name, "style": style } });
            if kind == "text" {
                field["properties"]["appearance"] = json!({ "lineHeight": 11.25, "baseline": 9 });
            }
            field
        };
        let base = |mut style: serde_json::Value| {
            style["alignSelf"] = json!("baseline");
            style
        };
        let row = json!({ "type": "view", "properties": { "style": { "fontSize": 12,
            "flexDirection": "row", "alignItems": "baseline" } }, "children": [
            { "type": "text", "properties": { "id": "words",
                "style": { "alignSelf": "baseline", "fontFamily": "Helvetica" } },
              "children": ["Name"] },
            field("input", "text", base(json!({ "width": 120, "height": 15.75 }))),
            field("box", "checkbox",
                base(json!({ "width": 9.75, "height": 9.75, "marginBottom": 2.25 }))),
            field("notes", "multiline", base(json!({ "width": 120, "height": 27 }))),
        ] });
        let pages = frames_by_id(&one_page(json!({}), json!([row])));
        let baseline = pages[0]["words"].top + ascent;
        // A one-line field's text is on the line's baseline; a checkbox's bottom and a text
        // area's are on it.
        for (id, below_top) in [("field:input", 11.25), ("field:box", 9.75), ("field:notes", 27.0)]
        {
            let top = pages[0][id].top;
            assert!((top + below_top - baseline).abs() < 0.01, "{id}: {top} {baseline}");
        }
    }

    #[test]
    fn balanced_columns_take_an_even_share_with_even_column_share() {
        // Four lines 20 points tall with 10-point margins: 130 points with the margins at the
        // ends, which two columns share out as 65 each; the first column holds two lines, 60
        // points of them.
        for (even, expected) in [(false, 60.0), (true, 65.0)] {
            let texts: Vec<serde_json::Value> = (0..4)
                .map(|line| {
                    json!({ "type": "text", "children": [format!("Line {line}")],
                        "properties": { "style": { "fontSize": 10, "lineHeight": 2,
                            "marginTop": 10, "marginBottom": 10 } } })
                })
                .collect();
            let view = json!({ "type": "view", "properties": { "id": "columns",
                "columns": { "count": 2 } }, "children": texts });
            let pages = frames_by_id(&one_page(json!({ "evenColumnShare": even }), json!([view])));
            let height = pages[0]["columns"].height;
            assert!((height - expected).abs() < 0.1, "{even} {height}");
        }
    }

    #[test]
    fn a_wrapping_flex_line_pushed_to_the_next_page_keeps_what_its_margin_had_left() {
        // Lines of two items 32.7 points apart, after 20 points: the margin of the line that
        // the page cuts starts 4.6 points above its foot. Chromium starts its items as far below
        // the top of the next page as they were below the foot, and the lines after it that much
        // further down again; the margin is otherwise dropped.
        let tops = |split: bool| {
            let items: Vec<serde_json::Value> = (0..80)
                .map(|item| {
                    json!({ "type": "text", "children": [format!("Item {item}")],
                        "properties": { "id": format!("item{item}"), "style": { "width": "45%",
                            "fontSize": 10.5, "lineHeight": 1.4,
                            "marginTop": 9, "marginBottom": 9 } } })
                })
                .collect();
            let spacer = json!({ "type": "view", "children": [],
                "properties": { "style": { "height": 20 } } });
            let row = json!({ "type": "view", "properties": { "style": { "flexDirection": "row",
                "flexWrap": "wrap" } }, "children": items });
            let pages =
                frames_by_id(&one_page(json!({ "splitFlexMargins": split }), json!([spacer, row])));
            let first = (0..80).find(|item| pages[1].contains_key(&format!("item{item}")));
            let first = first.expect("an item on the second page");
            let item = &pages[1][&format!("item{first}")];
            (item.top, pages[1][&format!("item{}", first + 2)].top, item.height)
        };
        let (top, _, _) = tops(false);
        assert!(top.abs() < 0.01, "{top}");
        let (top, next, height) = tops(true);
        assert!((top - 4.61).abs() < 0.01, "{top}");
        // The next line's items: below the first's, its margins and the 4.61 points again.
        let expected = top + height + 9.0 + 9.0 + top;
        assert!((next - expected).abs() < 0.01, "{next} {expected}");
    }

    /// The top of the first child that flows on the second page, inside a view of 60 children
    /// 20 points tall with 10-point margins, laid out with `display`.
    fn first_top_on_the_next_page(display: &str) -> f32 {
        use crate::layout::tree::Node;

        let rows: Vec<serde_json::Value> = (0..60)
            .map(|row| {
                json!({ "type": "view", "children": [], "properties": { "id": format!("row{row}"),
                    "style": { "height": 20, "marginTop": 10, "marginBottom": 10 } } })
            })
            .collect();
        let view = json!({ "type": "view", "properties": { "style": { "display": display } },
            "children": rows });
        let page = json!({ "type": "page", "properties": { "size": "A4" }, "children": [view] });
        let document = json!({ "type": "document", "properties": {}, "children": [page] });

        fn first(node: &Node) -> Option<&Node> {
            if node.anchor.as_deref().is_some_and(|id| id.starts_with("row")) {
                return Some(node);
            }
            node.children.iter().find_map(first)
        }
        let built = super::tree::build(Some(&document), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        first(&pages[1].node).expect("a row on the second page").frame.top
    }

    #[test]
    fn a_grid_item_keeps_its_margin_at_the_top_of_a_page() {
        // In a grid the margin is in the item's row, as in Chromium; in block flow it is
        // dropped at an unforced break.
        assert!((first_top_on_the_next_page("grid") - 10.0).abs() < 0.01);
        assert!(first_top_on_the_next_page("block").abs() < 0.01);
    }

    #[test]
    fn a_split_min_height_is_used_up_over_the_pages() {
        // 60 rows of 20 points run onto a second page; the least height is the first page's.
        let split = grid_rows(60, 800.0, Some(true));
        assert_eq!(split.len(), 2, "{split:?}");
        for page in &split {
            assert!(page.iter().all(|height| (height - 20.0).abs() < 0.01), "{split:?}");
        }
        // Without it, the rest keeps the whole least height and stretches its rows.
        let kept = grid_rows(60, 800.0, None);
        assert!(kept[1].iter().all(|height| *height > 20.5), "{kept:?}");
        assert_eq!(grid_rows(60, 800.0, Some(false)), kept);
        // A least height the content does not reach still stretches the rows on one page.
        let short = grid_rows(2, 100.0, Some(true));
        assert!(short[0].iter().all(|height| (height - 50.0).abs() < 0.01), "{short:?}");
    }

    #[test]
    fn split_min_height_is_true_or_false() {
        let page = json!({ "type": "page", "properties": {}, "children": [] });
        let document = json!({ "type": "document", "properties": { "splitMinHeight": "yes" },
            "children": [page] });
        let error = super::generate(Some(&document), None, &LIMITS).expect_err("refused");
        assert!(error.contains("/properties/splitMinHeight"), "{error}");
    }

    /// `auto_cell` with a stated `columnWidth`.
    fn stated_cell(id: &str, column: u8, text: &str, width: f32) -> serde_json::Value {
        let mut cell = auto_cell(id, column, text);
        cell["properties"]["columnWidth"] = json!(width);
        cell
    }

    #[test]
    fn a_stated_column_keeps_its_width_and_the_others_take_the_room() {
        // With room, the stated column is its width and does not grow; the other takes the rest.
        let mut table = auto_table(
            "table",
            vec![auto_row(vec![stated_cell("stated", 0, "a", 100.0), auto_cell("free", 1, "b")])],
        );
        table["properties"]["style"] = json!({ "width": 400 });
        let frames = named_frames(&auto_document(500.0, table));
        assert!((frames["stated"].0 - 100.0).abs() < 0.01, "{:?}", frames["stated"]);
        assert!((frames["free"].0 - 300.0).abs() < 0.01, "{:?}", frames["free"]);

        // Short of room, the other column gives way first.
        let table = auto_table(
            "table",
            vec![auto_row(vec![
                stated_cell("stated", 0, "a", 100.0),
                auto_cell("free", 1, LONG_CELL),
            ])],
        );
        let frames = named_frames(&auto_document(200.0, table));
        assert!((frames["stated"].0 - 100.0).abs() < 0.01, "{:?}", frames["stated"]);
        assert!(frames["free"].1.len() > 1, "{:?}", frames["free"]);

        // Without a width the table is as wide as its stated column, not as its text.
        let table = auto_table(
            "table",
            vec![auto_row(vec![stated_cell("stated", 0, "a", 100.0), auto_cell("free", 1, "b")])],
        );
        let frames = named_frames(&auto_document(500.0, table));
        let free = frames["free"].0;
        assert!((frames["table"].0 - (100.0 + free)).abs() < 0.01, "{:?} {free}", frames["table"]);
    }

    #[test]
    fn stated_columns_alone_share_room_in_proportion_to_their_widths() {
        // A wider table grows them in proportion.
        let mut table = auto_table(
            "table",
            vec![auto_row(vec![
                stated_cell("wide", 0, "a", 100.0),
                stated_cell("narrow", 1, "b", 50.0),
            ])],
        );
        table["properties"]["style"] = json!({ "width": 300 });
        let frames = named_frames(&auto_document(500.0, table));
        assert!((frames["wide"].0 - 200.0).abs() < 0.01, "{:?}", frames["wide"]);
        assert!((frames["narrow"].0 - 100.0).abs() < 0.01, "{:?}", frames["narrow"]);

        // A narrower room shrinks them in proportion, never below their words.
        let table = auto_table(
            "table",
            vec![auto_row(vec![
                stated_cell("wide", 0, "a", 200.0),
                stated_cell("narrow", 1, "b", 100.0),
            ])],
        );
        let frames = named_frames(&auto_document(150.0, table));
        let (wide, narrow) = (frames["wide"].0, frames["narrow"].0);
        assert!((wide + narrow - 150.0).abs() < 0.01, "{wide} {narrow}");
        assert!((1.8..2.2).contains(&(wide / narrow)), "{wide} {narrow}");
        let table = auto_table(
            "table",
            vec![auto_row(vec![
                stated_cell("wide", 0, "Wideword", 200.0),
                stated_cell("narrow", 1, "b", 100.0),
            ])],
        );
        let frames = named_frames(&auto_document(20.0, table));
        let (wide, lines) = &frames["wide"];
        assert!(*wide >= lines[0] + 8.0 - 0.01, "{wide} {lines:?}");
    }

    /// Compiles `html` on an A4 page with 10 mm margins, 12 px Helvetica, and gives the width of
    /// each cell of its first table, row by row, in CSS pixels, and the page's scale.
    fn cell_pixels(css: &str, html: &str) -> (Vec<Vec<f32>>, f32) {
        use crate::layout::tree::Node;

        fn walk(node: &Node, found: &mut Vec<Vec<f32>>) {
            for child in &node.children {
                if child.role == Some(crate::layout::tree::Role::Row) {
                    let widths = child.children.iter().map(|cell| cell.frame.width / 0.75);
                    found.push(widths.collect());
                } else {
                    walk(child, found);
                }
            }
        }

        let compiled = compiled(&format!(
            "<!doctype html><style>@page{{size:A4;margin:10mm}}body{{margin:0;font:12px Arial}}\
             table{{border-collapse:collapse}}td,th{{border:1px solid;text-align:left}}{css}</style>\
             {html}"
        ));
        let built = super::tree::build(compiled.body.get("layout"), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        let mut found = Vec::new();
        walk(&pages[0].node, &mut found);
        (found, pages[0].scale)
    }

    #[track_caller]
    fn assert_widths(found: &[f32], chromium: &[f32]) {
        assert_eq!(found.len(), chromium.len(), "{found:?}");
        for (ours, theirs) in found.iter().zip(chromium) {
            // The page's content is a pixel wider than the 718 px Chrome measured these in.
            assert!((ours - theirs).abs() < 2.0, "{found:?} against {chromium:?}");
        }
    }

    // The widths in the next tests are the ones Chrome 159 lays the same markup out with.

    #[test]
    fn percentage_columns_do_not_stretch_a_table_without_a_width() {
        let row = "<tr><td>First<td>Second column<td>Third<td>Fourth";
        let quarters = "<table><colgroup><col width='25%'><col width='25%'><col width='25%'>\
                        <col width='25%'></colgroup>";
        let (cells, _) = cell_pixels("td{padding:5px}", &format!("{quarters}{row}</table>"));
        assert_widths(&cells[0], &[93.72, 93.72, 93.72, 93.72]);

        // On the cells, whatever box the width is of, and in one row for the whole table.
        for css in ["td{padding:5px;width:25%}", "td{padding:5px;width:25%;box-sizing:border-box}"]
        {
            let (cells, _) = cell_pixels(css, &format!("<table>{row}</table>"));
            assert_widths(&cells[0], &[93.72, 93.72, 93.72, 93.72]);
        }
        let first = "<tr><td style='width:30%'>First<td>Second column<td>Third<td>Fourth";
        let (cells, _) = cell_pixels("td{padding:5px}", &format!("<table>{first}{row}</table>"));
        for row in &cells {
            assert_widths(row, &[76.17, 93.72, 38.34, 45.69]);
        }
    }

    #[test]
    fn percentage_columns_share_the_room_with_the_other_columns() {
        let table = |cols: [&str; 4], cells: &str| {
            let cols: String = cols.iter().map(|width| format!("<col width='{width}'>")).collect();
            let html = format!("<table><colgroup>{cols}</colgroup><tr>{cells}</table>");
            cell_pixels("", &html).0.remove(0)
        };
        let row = "<td>First<td>Second column<td>Third<td>Fourth";

        // Beside a column in points and two with none.
        assert_widths(&table(["20%", "100", "", ""], row), &[42.0, 100.0, 30.34, 37.69]);
        // Past 100% in all, the later ones get what is left.
        // Chromium takes the room the other two need from the shares by what each has over its
        // content, which is 3 px from taking it in proportion to them.
        let past = table(["60%", "60%", "10%", ""], row);
        assert_widths(&past[2..], &[30.36, 37.69]);
        assert!((past[0] - 387.72).abs() < 3.0 && (past[1] - 261.23).abs() < 3.0, "{past:?}");
        // Text that fills the page wraps beside the share, and the share holds.
        let long = format!("<td>a<td>{}<td>cc<td>dd", "word ".repeat(40));
        assert_widths(&table(["20%", "", "", ""], &long), &[143.39, 542.25, 15.0, 16.36]);
    }

    #[test]
    fn a_title_over_percentage_columns_makes_the_table_no_wider_than_it_needs() {
        let title = "Quarterly report of all the regional sales and returns";
        for (widths, span, chromium) in [
            (["30%", "50%", "20%"], 3, [89.92, 149.88, 59.97]),
            (["30%", "50%", "20%"], 2, [112.41, 187.36, 74.95]),
            (["30%", "", ""], 3, [89.92, 79.17, 130.66]),
            (["20%", "20%", "20%"], 3, [166.56, 166.56, 166.56]),
        ] {
            let cells: String = widths
                .iter()
                .zip(["Alpha", "Beta", "Gamma"])
                .map(|(width, text)| format!("<td style='width:{width}'>{text}"))
                .collect();
            let html = format!("<table><tr>{cells}<tr><th colspan={span}>{title}</table>");
            assert_widths(&cell_pixels("", &html).0[0], &chromium);
        }
        // A least width is shared out, not added to what the shares need.
        let cells = "<tr><td width='30%'>Alpha<td width='50%'>Beta<td width='20%'>Gamma";
        let html = format!("<table style='min-width:400px'>{cells}</table>");
        assert_widths(&cell_pixels("", &html).0[0], &[120.0, 200.0, 80.0]);
    }

    #[test]
    fn percentage_columns_hold_their_content() {
        // The column that asks for the most room keeps its text on one line.
        let html = "<table><tr><td width='10%'>1<td width='60%'>Description of thing\
                    <td width='30%'>12.00<tr><td colspan=2>Total<td>12.00</table>";
        let compiled = compiled(&format!(
            "<!doctype html><style>@page{{size:A4;margin:15mm}}body{{font:14px Arial}}</style>{html}"
        ));
        let built = super::tree::build(compiled.body.get("layout"), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        fn most_lines(node: &crate::layout::tree::Node) -> usize {
            node.children.iter().map(most_lines).max().unwrap_or(0).max(node.lines.len())
        }
        assert_eq!(most_lines(&pages[0].node), 1);
        // No width gives a column its content once those before it take the whole table.
        let html = "<table><tr><td width='60%'>aa<td width='60%'>bb<td width='30%'>cc</table>";
        assert!(cell_pixels("", html).0[0].iter().sum::<f32>() > 700.0);
    }

    #[test]
    fn percentage_columns_are_of_the_table_less_its_spacing() {
        let css = "table{border-collapse:separate;border-spacing:8px}";
        for (html, chromium) in [
            ("<table><tr><td width=20%>a<td>some longer text</table>", vec![vec![23.17, 92.72]]),
            (
                "<table><tr><td width=20%>a<td colspan=2>two of them here<tr><td>a<td>b<td>c</table>",
                vec![vec![21.34, 93.39], vec![21.34, 44.11, 41.28]],
            ),
            (
                "<table><tr><td width=20%>a<td width=30%>b<td>some longer text\
                 <tr><td colspan=2>over the shares<td>c</table>",
                vec![vec![37.08, 55.63, 92.73], vec![100.7, 92.73]],
            ),
            (
                "<table width=100%><tr><td width=20%>a<td>some longer text</table>",
                vec![vec![138.8, 555.2]],
            ),
        ] {
            let (cells, _) = cell_pixels(css, html);
            assert_eq!(cells.len(), chromium.len(), "{html}");
            for (row, chromium) in cells.iter().zip(&chromium) {
                assert_widths(row, chromium);
            }
        }
    }

    #[test]
    fn a_table_with_percentage_columns_keeps_to_the_room_around_it() {
        let css = "table{border-collapse:separate;border-spacing:8px}";
        let whole = "<table><tr><td width=100%>aa<td>bb</table>";
        let part = "<table><tr><td width=30%>aa<td>bb cc</table>";
        for (html, chromium) in [
            // A float or a positioned box shrinks to the room it has.
            (format!("<div style='float:right'>{whole}</div>"), [676.64, 17.36]),
            (format!("<div style='position:absolute;left:20px'>{part}</div>"), [17.36, 40.5]),
            // An item is sized by the content of the table, which widens in the room that gives.
            (format!("<div style='display:flex'><div>{whole}</div><p>end</div>"), [17.36, 17.36]),
            (
                format!(
                    "<div style='display:flex'><div style='flex:1'>{whole}</div>\
                     <div style='flex:1'>end</div></div>"
                ),
                [317.64, 17.36],
            ),
            (
                format!(
                    "<div style='display:grid;grid-template-columns:auto auto'>\
                     <div>{whole}</div><p>end</div>"
                ),
                [336.98, 17.36],
            ),
        ] {
            let (cells, scale) = cell_pixels(css, &html);
            assert_eq!(scale, 1.0, "{html}");
            assert_widths(&cells[0], &chromium);
        }
    }

    #[test]
    fn an_image_limited_by_its_grid_column_does_not_widen_it() {
        use crate::layout::tree::{Kind, Node};
        use base64::Engine;
        fn images(node: &Node, found: &mut Vec<f32>) {
            if node.kind == Kind::Image {
                found.push(node.frame.width / 0.75);
            }
            node.children.iter().for_each(|child| images(child, found));
        }
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(1200, 30).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let png = base64::engine::general_purpose::STANDARD.encode(png.get_ref());
        for (style, image) in [
            ("max-width:100%", "<div>IMG</div>"),
            ("max-width:100%;display:block", "<div>IMG</div>"),
            ("max-width:100%;width:900px", "<div>IMG</div>"),
            ("max-width:100%", "<figure style='margin:0'><p>IMG</p></figure>"),
            ("max-width:100%", "IMG"),
        ] {
            let image = image.replace(
                "IMG",
                &format!("<img style='{style}' src='data:image/png;base64,{png}'>"),
            );
            let compiled = compiled(&format!(
                "<!doctype html><style>@page{{size:800px 600px;margin:0}}body{{margin:0;\
                 font:12px Arial}}</style><div style='display:grid;gap:20px;\
                 grid-template-columns:1fr 1fr'>{image}{image}</div>"
            ));
            let built =
                super::tree::build(compiled.body.get("layout"), &LIMITS, None).expect("a tree");
            let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
            let mut found = Vec::new();
            images(&pages[0].node, &mut found);
            assert_eq!(pages[0].scale, 1.0, "{image}");
            assert!(found.len() == 2 && found.iter().all(|w| (w - 390.0).abs() < 1.0), "{found:?}");
        }
    }

    #[test]
    fn a_column_share_must_be_a_percentage_of_the_table() {
        for share in [json!(0), json!(-5), json!(100.5), json!("25%")] {
            let mut cell = auto_cell("cell", 0, "a");
            cell["properties"]["columnShare"] = share.clone();
            let table = auto_table("table", vec![auto_row(vec![cell])]);
            let error = super::tree::build(Some(&auto_document(100.0, table)), &LIMITS, None)
                .err()
                .expect("refused");
            assert!(format!("{error:?}").contains("columnShare"), "{share}: {error:?}");
        }
    }

    #[test]
    fn a_line_of_a_label_and_a_control_fits_the_cell_it_sizes() {
        let compiled = compiled(
            "<!doctype html><style>@page{size:A4;margin:10mm}body{margin:0;font:12px Arial}\
             table{border-collapse:collapse}td{border:1px solid}</style><table><tr>\
             <td><label>Label:</label><input value='some value'></td><td>x</td></tr></table>",
        );
        let built = super::tree::build(compiled.body.get("layout"), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;

        fn line(node: &crate::layout::tree::Node) -> Option<Vec<f32>> {
            let label = node.children.iter().any(|child| {
                child.lines.first().is_some_and(|_| child.kind == crate::layout::tree::Kind::Text)
            });
            if label && node.children.len() == 2 && node.role.is_none() {
                return Some(node.children.iter().map(|child| child.frame.top).collect());
            }
            node.children.iter().find_map(line)
        }
        let tops = line(&pages[0].node).expect("the line");
        assert!((tops[0] - tops[1]).abs() < 8.0, "on one line: {tops:?}");
    }

    #[test]
    fn stated_columns_line_up_whatever_their_cells_padding() {
        // The header has padding and the body none: the header's padding is added to its width
        // once, and every row has the same columns.
        let (cells, _) = cell_pixels(
            "th{padding:5px;width:70px}td{padding:0 2px}",
            "<table><tr><th>First<th>Second<tr><td>a<td>b</table>",
        );
        assert_widths(&cells[0], &cells[1]);
        // A `col` states the whole column.
        let (cells, _) = cell_pixels(
            "td,th{padding:4pt}",
            "<table><colgroup><col width=100><col width=60></colgroup>\
             <tr><th>First<th>Second<tr><td>a<td>b</table>",
        );
        assert_widths(&cells[0], &[100.0, 60.0]);
        assert_widths(&cells[1], &[100.0, 60.0]);
    }

    #[test]
    fn a_body_wider_than_its_page_shrinks_to_fit() {
        let scale = |css: &str| cell_pixels(css, "<table><tr><td>a</table>").1;

        assert_eq!(scale(""), 1.0);
        assert_eq!(scale("body{width:300px}"), 1.0);
        let shrunk = scale("body{width:800px}");
        assert!((shrunk - 718.1 / 800.0).abs() < 0.002, "{shrunk}");
        assert!((scale("div{width:800px}") - 1.0).abs() < 0.001);
        assert_eq!(scale("body{width:800px;max-width:100%}"), 1.0);
    }

    #[test]
    fn a_column_width_must_be_a_width_above_zero() {
        let table = auto_table("table", vec![auto_row(vec![stated_cell("cell", 0, "a", 0.0)])]);
        let error = super::tree::build(Some(&auto_document(100.0, table)), &LIMITS, None)
            .err()
            .expect("refused");
        assert!(format!("{error:?}").contains("columnWidth"), "{error:?}");
    }

    #[test]
    fn an_automatic_table_gives_each_column_its_widest_content_when_it_fits() {
        let table = auto_table(
            "table",
            vec![auto_row(vec![auto_cell("short", 0, "a"), auto_cell("long", 1, LONG_CELL)])],
        );
        let frames = named_frames(&auto_document(500.0, table));
        let (short, short_lines) = &frames["short"];
        let (long, long_lines) = &frames["long"];

        assert_eq!(short_lines.len(), 1, "{short_lines:?}");
        assert_eq!(long_lines.len(), 1, "{long_lines:?}");
        assert!((short - (short_lines[0] + 8.0)).abs() < 0.01, "{short} {short_lines:?}");
        assert!((long - (long_lines[0] + 8.0)).abs() < 0.01, "{long} {long_lines:?}");
        let width = frames["table"].0;
        assert!((width - (short + long)).abs() < 0.01, "{width} {short} {long}");
        assert!(width < 400.0, "{width}");
    }

    #[test]
    fn an_automatic_table_short_of_room_shrinks_columns_by_their_slack() {
        let table = auto_table(
            "table",
            vec![auto_row(vec![auto_cell("short", 0, "a"), auto_cell("long", 1, LONG_CELL)])],
        );
        let frames = named_frames(&auto_document(120.0, table));
        let (short, short_lines) = &frames["short"];
        let (long, long_lines) = &frames["long"];

        // The first column has no slack: it keeps its content, all of it on one line.
        assert_eq!(short_lines.len(), 1, "{short_lines:?}");
        assert!((short - (short_lines[0] + 8.0)).abs() < 0.01, "{short} {short_lines:?}");
        assert!((frames["table"].0 - 120.0).abs() < 0.01, "{}", frames["table"].0);
        assert!((short + long - 120.0).abs() < 0.01, "{short} {long}");
        assert!(long_lines.len() > 1, "{long_lines:?}");
        // No line is cut inside a word: every one fits the cell.
        for line in long_lines {
            assert!(*line <= long - 8.0 + 0.01, "{line} in {long}");
        }
    }

    #[test]
    fn an_automatic_table_with_a_width_and_empty_columns_shares_it_equally() {
        // With no content in any column, Chromium gives each column an equal share of the
        // table's width.
        let empty = |id: &str, column: u8| {
            json!({
                "type": "view",
                "properties": { "id": id, "role": "cell", "sharedColumn": column },
                "children": [],
            })
        };
        let mut table = auto_table(
            "table",
            vec![auto_row(vec![empty("first", 0), empty("second", 1), empty("third", 2)])],
        );
        table["properties"]["style"]["width"] = json!(300);
        let frames = named_frames(&auto_document(500.0, table));

        for id in ["first", "second", "third"] {
            assert!((frames[id].0 - 100.0).abs() < 0.01, "{id}: {}", frames[id].0);
        }
    }

    #[test]
    fn a_spanning_cell_shares_the_columns_it_spans() {
        let mut spanning = auto_cell("both", 0, "a cell over two columns");
        spanning["properties"]["columnSpan"] = json!(2);
        let table = auto_table(
            "table",
            vec![
                auto_row(vec![auto_cell("first", 0, "a"), auto_cell("second", 1, "b b b")]),
                auto_row(vec![spanning]),
            ],
        );
        let frames = named_frames(&auto_document(500.0, table));
        let (first, second, both) = (frames["first"].0, frames["second"].0, frames["both"].0);

        assert!((both - (first + second)).abs() < 0.01, "{both} {first} {second}");
        assert!((frames["table"].0 - both).abs() < 0.01, "{} {both}", frames["table"].0);
    }

    #[test]
    fn a_nested_automatic_table_measures_only_its_own_cells() {
        let inner = auto_table(
            "inner",
            vec![auto_row(vec![
                auto_cell("x", 0, "x"),
                auto_cell("wide", 1, "an inner cell with a lot of text"),
            ])],
        );
        let holder = json!({
            "type": "view",
            "properties": { "id": "holder", "role": "cell", "sharedColumn": 0,
                "style": { "padding": 4 } },
            "children": [inner],
        });
        let outer = auto_table("outer", vec![auto_row(vec![holder, auto_cell("y", 1, "y")])]);
        let frames = named_frames(&auto_document(500.0, outer));
        let (y, y_lines) = &frames["y"];
        let (x, x_lines) = &frames["x"];
        let (wide, wide_lines) = &frames["wide"];

        // The outer second column holds only "y", whatever the inner second column holds.
        assert!((y - (y_lines[0] + 8.0)).abs() < 0.01, "{y} {y_lines:?}");
        // The inner table sizes its own columns from its own cells.
        assert!((x - (x_lines[0] + 8.0)).abs() < 0.01, "{x} {x_lines:?}");
        assert_eq!(wide_lines.len(), 1, "{wide_lines:?}");
        assert!((wide - (wide_lines[0] + 8.0)).abs() < 0.01, "{wide} {wide_lines:?}");
        assert!((frames["holder"].0 - (frames["inner"].0 + 8.0)).abs() < 0.01);
        assert!((frames["outer"].0 - (frames["holder"].0 + y)).abs() < 0.01);
    }

    #[test]
    fn a_nested_automatic_table_short_of_room_wraps_instead_of_overflowing() {
        let inner = auto_table(
            "inner",
            vec![auto_row(vec![
                auto_cell("x", 0, "inner a"),
                auto_cell("wide", 1, "this inner cell holds a long sentence that must wrap"),
            ])],
        );
        let holder = json!({
            "type": "view",
            "properties": { "id": "holder", "role": "cell", "sharedColumn": 1,
                "style": { "padding": 4 } },
            "children": [inner],
        });
        let outer = auto_table("outer", vec![auto_row(vec![auto_cell("y", 0, "outer"), holder])]);
        let frames = named_frames(&auto_document(180.0, outer));
        let (wide, wide_lines) = &frames["wide"];

        // The outer column is no wider than its room allows: the inner table's narrowest content
        // is its columns' narrowest, not its widest.
        assert!((frames["outer"].0 - 180.0).abs() < 0.01, "{}", frames["outer"].0);
        assert!(
            (frames["y"].0 + frames["holder"].0 - 180.0).abs() < 0.01,
            "{} {}",
            frames["y"].0,
            frames["holder"].0
        );
        assert!(frames["inner"].0 <= frames["holder"].0 - 8.0 + 0.01, "{}", frames["inner"].0);
        assert!(wide_lines.len() > 1, "{wide_lines:?}");
        for line in wide_lines {
            assert!(*line <= wide - 8.0 + 0.01, "{line} in {wide}");
        }
    }

    #[test]
    fn an_automatic_table_in_a_box_no_narrower_than_its_content_reports_its_narrowest() {
        // A flex item with `minWidth: "auto"` is no narrower than its content's min-content:
        // the table's narrowest content, not its widest, so the item still shrinks to its room.
        let inner = auto_table(
            "inner",
            vec![auto_row(vec![
                auto_cell("x", 0, "inner a"),
                auto_cell("wide", 1, "this inner cell holds a long sentence that must wrap"),
            ])],
        );
        let item = json!({ "type": "view", "properties": { "id": "item",
            "style": { "minWidth": "auto" } }, "children": [inner] });
        let side = json!({ "type": "view", "properties": { "id": "side",
            "style": { "width": 40, "minWidth": 40 } }, "children": [] });
        let row = json!({ "type": "view", "properties": { "id": "row",
            "style": { "flexDirection": "row" } }, "children": [side, item] });
        let frames = named_frames(&auto_document(180.0, row));
        let (wide, wide_lines) = &frames["wide"];

        assert!((frames["item"].0 - 140.0).abs() < 0.01, "{}", frames["item"].0);
        assert!(frames["inner"].0 <= 140.01, "{}", frames["inner"].0);
        assert!(wide_lines.len() > 1, "{wide_lines:?}");
        for line in wide_lines {
            assert!(*line <= wide - 8.0 + 0.01, "{line} in {wide}");
        }
    }

    #[test]
    fn a_nested_html_table_on_a_narrow_page_wraps_inside_the_page() {
        let html = "<!doctype html><style>@page { size: 200pt 400pt; margin: 10pt }
               body { margin: 0; font: 10pt Helvetica }</style>
             <table><tr><td>outer</td><td><table><tr><td>inner a</td>
               <td>this inner cell holds a long sentence that must wrap in a narrow page</td>
             </tr></table></td></tr></table>";
        let findings = findings(html);

        assert!(!findings.iter().any(|finding| finding.contains("outside_page")), "{findings:#?}");
        assert!(pages(html)[0].len() > 2, "{:#?}", pages(html));
    }

    #[test]
    fn an_unbreakable_word_wider_than_the_table_overflows_it() {
        // Helvetica's M is 0.833 em: 24 of them at 20 pt are 399.84 pt, one word.
        let word = "M".repeat(24);
        let cell = json!({
            "type": "text",
            "properties": { "id": "cell", "role": "cell", "sharedColumn": 0,
                "style": { "fontFamily": "Helvetica", "fontSize": 20 } },
            "children": [word],
        });
        let mut table = auto_table("table", vec![auto_row(vec![cell])]);
        table["properties"]["style"]["width"] = json!(300);
        let frames = named_frames(&auto_document(500.0, table));
        let (cell, lines) = &frames["cell"];

        assert!((frames["table"].0 - 300.0).abs() < 0.01, "{}", frames["table"].0);
        assert_eq!(lines.len(), 1, "the word is not cut: {lines:?}");
        assert!((cell - 399.84).abs() < 0.5, "{cell}");
        assert!((cell - lines[0]).abs() < 0.01, "{cell} {lines:?}");
    }

    #[test]
    fn a_long_automatic_table_sizes_its_columns_from_every_cell_once() {
        use crate::layout::tree::Node;

        fn named<'a>(node: &'a Node, id: &str) -> Option<&'a Node> {
            if node.anchor.as_deref() == Some(id) {
                return Some(node);
            }
            node.children.iter().find_map(|child| named(child, id))
        }

        // 2 000 short cells, then, past them, the one cell whose word is wide.
        let mut rows: Vec<_> = (0..1000)
            .map(|row| {
                auto_row(vec![
                    auto_cell(&format!("a{row}"), 0, "a"),
                    auto_cell(&format!("b{row}"), 1, "b"),
                ])
            })
            .collect();
        rows.push(auto_row(vec![
            auto_cell("late", 0, "Supercalifragilistic"),
            auto_cell("late-b", 1, "b"),
        ]));
        let layout = auto_document(500.0, auto_table("table", rows));
        let built = super::tree::build(Some(&layout), &LIMITS, None).expect("a tree");
        let table = named(&built.pages[0].node, "table").expect("the table");
        let columns = super::table_auto::columns(table);
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        assert!(pages.len() > 1, "{}", pages.len());

        // The late word widens its column on the first page as on the last, and stays whole.
        let first = named(&pages[0].node, "a0").expect("the first row");
        let last = &pages.last().expect("a page").node;
        let late = named(last, "late").expect("the late row");
        assert_eq!(late.lines.len(), 1, "the word is not cut");
        assert!((late.frame.width - (late.lines[0].width + 8.0)).abs() < 0.01);
        assert!((first.frame.width - late.frame.width).abs() < 0.01);
        assert!((columns[0].1 - late.frame.width).abs() < 0.01, "{columns:?}");

        // The columns are measured once, for the table and every part a page break makes.
        let measured = |page: &super::LaidPage| {
            let part = named(&page.node, "table").expect("a part of the table");
            let table = part.auto_table.as_ref().expect("an automatic table");
            table.columns.get().expect("measured").clone()
        };
        let once = measured(&pages[0]);
        assert_eq!(once.to_vec(), columns.to_vec());
        for page in &pages {
            assert!(std::rc::Rc::ptr_eq(&measured(page), &once));
        }
    }

    #[test]
    fn auto_table_columns_other_than_true_or_false_are_refused() {
        let mut table = auto_table("table", vec![auto_row(vec![auto_cell("a", 0, "a")])]);
        table["properties"]["autoTableColumns"] = json!("yes");
        let error = super::generate(Some(&auto_document(500.0, table)), None, &LIMITS)
            .expect_err("refused");
        assert!(error.contains("/properties/autoTableColumns"), "{error}");
    }

    /// A text named `id`, 10 pt Helvetica, with `style` added.
    fn grid_text(id: &str, style: serde_json::Value, text: &str) -> serde_json::Value {
        let mut properties = json!({
            "id": id, "style": { "fontFamily": "Helvetica", "fontSize": 10 },
        });
        for (key, value) in style.as_object().expect("a style") {
            properties["style"][key] = value.clone();
        }
        json!({ "type": "text", "properties": properties, "children": [text] })
    }

    /// A grid named `grid` with `style`, `display: "grid"` added, holding `items`.
    fn grid(style: serde_json::Value, items: Vec<serde_json::Value>) -> serde_json::Value {
        let mut style = style;
        style["display"] = json!("grid");
        json!({ "type": "view", "properties": { "id": "grid", "style": style },
            "children": items })
    }

    /// Each named node's left, top, width and height on the first page, and its line widths.
    fn grid_boxes(
        layout: &serde_json::Value,
    ) -> std::collections::HashMap<String, ([f32; 4], Vec<f32>)> {
        use crate::layout::tree::Node;

        type Found = std::collections::HashMap<String, ([f32; 4], Vec<f32>)>;
        fn walk(node: &Node, x: f32, y: f32, found: &mut Found) {
            let (left, top) = (x + node.frame.left, y + node.frame.top);
            if let Some(id) = &node.anchor {
                let lines = node.lines.iter().map(|line| line.width).collect();
                found.insert(
                    id.to_string(),
                    ([left, top, node.frame.width, node.frame.height], lines),
                );
            }
            for child in &node.children {
                walk(child, left, top, found);
            }
        }

        let built = super::tree::build(Some(layout), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        let mut found = Found::new();
        walk(&pages[0].node, 0.0, 0.0, &mut found);
        found
    }

    /// The boxes of `grid` laid out in a box `width` points wide, on an A4 page.
    fn grid_layout(
        width: f32,
        grid: serde_json::Value,
    ) -> std::collections::HashMap<String, ([f32; 4], Vec<f32>)> {
        grid_boxes(&auto_document(width, grid))
    }

    fn near(actual: f32, expected: f32) -> bool {
        (actual - expected).abs() < 0.01
    }

    #[test]
    fn grid_tracks_of_points_fr_and_auto_share_the_width() {
        let boxes = grid_layout(
            500.0,
            grid(
                json!({ "gridTemplateColumns": ["120pt", "1fr", "auto"] }),
                vec![
                    grid_text("a", json!({}), "a"),
                    grid_text("b", json!({}), "b"),
                    grid_text("c", json!({}), "auto sized"),
                ],
            ),
        );
        let (a, b, (c, c_lines)) = (boxes["a"].0, boxes["b"].0, &boxes["c"]);

        assert!(near(a[0], 0.0) && near(a[2], 120.0), "{a:?}");
        assert_eq!(c_lines.len(), 1, "{c_lines:?}");
        assert!(near(c[2], c_lines[0]), "the auto track is its max-content: {c:?} {c_lines:?}");
        assert!(near(b[0], 120.0) && near(b[2], 380.0 - c[2]), "{b:?} {c:?}");
        assert!(near(c[0], 500.0 - c[2]), "{c:?}");
        assert!(near(a[1], b[1]) && near(b[1], c[1]));
    }

    /// A word wider than half of the 100 pt grids below; `overflowWrap: "normal"` keeps it
    /// whole, as HTML text is.
    const LONG_WORD: &str = "Supercalifragilisticexpialidocious";

    #[test]
    fn a_one_fr_track_is_never_narrower_than_its_longest_word() {
        let boxes = grid_layout(
            100.0,
            grid(
                json!({ "gridTemplateColumns": ["1fr", "1fr"] }),
                vec![
                    grid_text("long", json!({ "overflowWrap": "normal" }), LONG_WORD),
                    grid_text("x", json!({}), "x"),
                ],
            ),
        );
        let (long, lines) = &boxes["long"];

        assert_eq!(lines.len(), 1, "the word is not cut: {lines:?}");
        assert!(long[2] >= lines[0] - 0.01, "{long:?} {lines:?}");
        assert!(long[2] > 50.0, "{long:?}");
        assert!(near(boxes["x"].0[0], long[2]), "{:?} {long:?}", boxes["x"].0);
    }

    #[test]
    fn minmax_zero_lets_the_track_shrink() {
        let boxes = grid_layout(
            100.0,
            grid(
                json!({ "gridTemplateColumns": ["minmax(0, 1fr)", "minmax(0pt, 1fr)"] }),
                vec![
                    grid_text("long", json!({ "overflowWrap": "normal" }), LONG_WORD),
                    grid_text("x", json!({}), "x"),
                ],
            ),
        );

        assert!(near(boxes["long"].0[2], 50.0), "{:?}", boxes["long"]);
        assert!(near(boxes["x"].0[0], 50.0) && near(boxes["x"].0[2], 50.0), "{:?}", boxes["x"]);
    }

    #[test]
    fn a_grid_item_spans_the_lines_it_names() {
        let boxes = grid_layout(
            400.0,
            grid(
                json!({ "gridTemplateColumns": ["100pt", "100pt", "100pt", "100pt"],
                    "gridTemplateRows": ["20pt", "20pt"] }),
                vec![
                    grid_text("wide", json!({ "gridColumn": "2 / 4", "gridRow": "span 2" }), "w"),
                    grid_text("first", json!({}), "f"),
                    grid_text("last", json!({ "gridColumn": "-2", "gridRow": "2" }), "l"),
                ],
            ),
        );
        let (wide, first, last) = (boxes["wide"].0, boxes["first"].0, boxes["last"].0);

        assert!(near(wide[0], 100.0) && near(wide[2], 200.0), "{wide:?}");
        assert!(near(wide[3], 40.0), "{wide:?}");
        // Sparse auto-placement moves on from the item before: past the wide item, as in CSS.
        assert!(near(first[0], 300.0) && near(first[1], wide[1]), "{first:?}");
        assert!(near(last[0], 300.0) && near(last[1], wide[1] + 20.0), "{last:?}");
    }

    #[test]
    fn items_past_the_explicit_tracks_get_auto_rows() {
        let items = (0..5).map(|n| grid_text(&format!("i{n}"), json!({}), "x")).collect();
        let boxes = grid_layout(
            200.0,
            grid(
                json!({ "gridTemplateColumns": ["100pt", "100pt"], "gridTemplateRows": ["20pt"],
                    "gridAutoRows": "30pt" }),
                items,
            ),
        );
        let top = boxes["i0"].0[1];

        assert!(near(boxes["i1"].0[1], top) && near(boxes["i0"].0[3], 20.0));
        assert!(near(boxes["i2"].0[1], top + 20.0) && near(boxes["i2"].0[3], 30.0));
        assert!(near(boxes["i3"].0[0], 100.0) && near(boxes["i3"].0[1], top + 20.0));
        assert!(near(boxes["i4"].0[1], top + 50.0) && near(boxes["i4"].0[3], 30.0));
        assert!(near(boxes["grid"].0[3], 80.0), "{:?}", boxes["grid"]);
    }

    #[test]
    fn dense_flow_fills_earlier_holes() {
        let boxes = |flow: &str| {
            grid_layout(
                300.0,
                grid(
                    json!({ "gridTemplateColumns": ["100pt", "100pt", "100pt"],
                        "gridAutoRows": "20pt", "gridAutoFlow": flow }),
                    vec![
                        grid_text("a", json!({}), "a"),
                        grid_text("b", json!({ "gridColumn": "span 3" }), "b"),
                        grid_text("c", json!({}), "c"),
                    ],
                ),
            )
        };
        let (sparse, dense) = (boxes("row"), boxes("row dense"));
        let top = dense["a"].0[1];

        assert!(near(sparse["c"].0[1], top + 40.0), "{:?}", sparse["c"]);
        assert!(near(dense["c"].0[1], top) && near(dense["c"].0[0], 100.0), "{:?}", dense["c"]);
        assert!(near(dense["b"].0[1], top + 20.0), "{:?}", dense["b"]);
    }

    #[test]
    fn grids_place_items_by_lines_and_column_flow() {
        let placed = grid(
            json!({ "gridTemplateColumns": ["100pt", "1fr"], "gap": 4 }),
            vec![
                grid_text("head", json!({ "gridColumn": "2", "gridRow": "1" }), "Head"),
                grid_text("main", json!({ "gridColumn": "2", "gridRow": "2" }), "Main"),
                grid_text("side", json!({ "gridColumn": "1", "gridRow": "1 / 3" }), "Side"),
            ],
        );
        let boxes = grid_layout(300.0, placed);
        let (head, main, side) = (boxes["head"].0, boxes["main"].0, boxes["side"].0);

        // The side spans both rows beside the head and the main part.
        assert!(near(head[0] - side[0], 104.0) && near(main[0] - side[0], 104.0));
        assert!(near(side[1], head[1]) && main[1] > head[1]);
        assert!(near(side[3], main[1] + main[3] - head[1]), "{side:?} {head:?} {main:?}");

        // Column flow fills each column's rows before the next column.
        let flowing = grid(
            json!({ "gridAutoFlow": "column", "gridTemplateRows": ["20pt", "20pt"],
                "gridTemplateColumns": ["60pt", "60pt"] }),
            ["A", "B", "C", "D"].iter().map(|id| grid_text(id, json!({}), id)).collect(),
        );
        let boxes = grid_layout(300.0, flowing);
        let at = |id: &str| boxes[id].0;
        assert!(near(at("A")[0], at("B")[0]) && near(at("B")[1] - at("A")[1], 20.0));
        assert!(near(at("C")[0] - at("A")[0], 60.0) && near(at("C")[1], at("A")[1]));
    }

    #[test]
    fn a_grid_item_that_is_a_table_or_a_grid_takes_its_track_width() {
        let inner = json!({ "type": "view", "properties": { "id": "inner",
                "style": { "display": "grid", "gridTemplateColumns": ["1fr", "1fr"] } },
            "children": [grid_text("left", json!({}), "l"), grid_text("right", json!({}), "r")] });
        let table = auto_table(
            "table",
            vec![auto_row(vec![auto_cell("cell", 0, LONG_CELL), auto_cell("other", 1, "b")])],
        );
        let boxes = grid_layout(
            400.0,
            grid(json!({ "gridTemplateColumns": ["200pt", "150pt"] }), vec![inner, table]),
        );

        assert!(near(boxes["inner"].0[2], 200.0), "{:?}", boxes["inner"]);
        assert!(near(boxes["left"].0[2], 100.0) && near(boxes["right"].0[0], 100.0));
        assert!(boxes["table"].0[2] <= 150.01, "{:?}", boxes["table"]);
        assert!(boxes["cell"].1.len() > 1, "the long cell wraps: {:?}", boxes["cell"]);
    }

    #[test]
    fn an_automatic_table_in_a_flexible_track_wraps_to_it() {
        let boxes = |columns: serde_json::Value| {
            let table = auto_table(
                "table",
                vec![auto_row(vec![auto_cell("cell", 0, LONG_CELL), auto_cell("other", 1, "b")])],
            );
            grid_layout(
                200.0,
                grid(
                    json!({ "gridTemplateColumns": columns }),
                    vec![table, grid_text("x", json!({}), "x")],
                ),
            )
        };

        // Two equal shares: the table takes its half and wraps, as in Chromium.
        let halves = boxes(json!(["1fr", "1fr"]));
        assert!(near(halves["table"].0[2], 100.0), "{:?}", halves["table"]);
        assert!(halves["cell"].1.len() > 1, "{:?}", halves["cell"]);
        assert!(near(halves["x"].0[0], 100.0), "{:?}", halves["x"]);

        // An auto track grows into the free space only, never past the grid.
        let auto = boxes(json!(["auto", "1fr"]));
        let (table, x) = (auto["table"].0, auto["x"].0);
        assert!(table[2] > 150.0 && table[2] < 200.0, "{table:?}");
        assert!(auto["cell"].1.len() > 1, "{:?}", auto["cell"]);
        assert!(near(x[0], table[2]) && near(x[0] + x[2], 200.0), "{table:?} {x:?}");
    }

    #[test]
    fn an_automatic_table_in_a_track_keeps_its_own_min_width() {
        let boxes = |min_width: f32| {
            let mut table = auto_table(
                "table",
                vec![auto_row(vec![auto_cell("cell", 0, LONG_CELL), auto_cell("other", 1, "b")])],
            );
            table["properties"]["style"]["minWidth"] = json!(min_width);
            table["properties"]["style"]["padding"] = json!(10);
            table["properties"]["style"]["borderWidth"] = json!(5);
            grid_layout(
                200.0,
                grid(
                    json!({ "gridTemplateColumns": ["1fr", "1fr"] }),
                    vec![table, grid_text("x", json!({}), "x")],
                ),
            )
        };

        // A minimum wider than its narrowest content holds, as CSS's min-width does; one narrower
        // leaves the table at its narrowest content.
        let wide = boxes(150.0);
        assert!(near(wide["table"].0[2], 150.0), "{:?}", wide["table"]);
        let narrow = boxes(1.0);
        assert!(near(narrow["table"].0[2], 100.0), "{:?}", narrow["table"]);
    }

    #[test]
    fn an_explicit_flex_start_keeps_auto_tracks_at_their_content() {
        let boxes = |style: serde_json::Value| {
            grid_layout(
                300.0,
                grid(style, vec![grid_text("a", json!({}), "a"), grid_text("b", json!({}), "b")]),
            )
        };

        // By default, as CSS's normal, auto tracks stretch to fill the grid.
        let normal = boxes(json!({ "gridTemplateColumns": ["auto", "auto"] }));
        assert!(near(normal["a"].0[2], 150.0) && near(normal["b"].0[0], 150.0), "{normal:?}");

        // flex-start packs them at the start, as CSS's start.
        let start = boxes(
            json!({ "gridTemplateColumns": ["auto", "auto"], "justifyContent": "flex-start" }),
        );
        let (a, lines) = &start["a"];
        assert!(near(a[2], lines[0]) && near(start["b"].0[0], a[2]), "{start:?}");
    }

    #[test]
    fn aspect_ratio_gives_the_missing_side() {
        let view = json!({ "type": "view", "properties": { "id": "box",
            "style": { "width": 160, "aspectRatio": 16.0 / 9.0 } }, "children": [] });
        let boxes = grid_boxes(&auto_document(500.0, view));

        assert!(near(boxes["box"].0[2], 160.0), "{:?}", boxes["box"]);
        assert!((boxes["box"].0[3] - 90.0).abs() < 0.001, "{:?}", boxes["box"]);
    }

    #[test]
    fn aspect_ratio_sizes_a_box_from_a_width_in_percent() {
        let view = json!({ "type": "view", "properties": { "id": "box",
            "style": { "width": "50%", "aspectRatio": 2 } }, "children": [] });
        let boxes = grid_boxes(&auto_document(300.0, view));

        assert!(near(boxes["box"].0[2], 150.0) && near(boxes["box"].0[3], 75.0), "{:?}", boxes);
    }

    #[test]
    fn a_pixel_sized_image_takes_the_size_of_its_file_in_css_pixels() {
        use base64::Engine;

        let mut png = Vec::new();
        image::RgbImage::new(80, 40)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let source = base64::engine::general_purpose::STANDARD.encode(png);
        let image = |style: serde_json::Value| {
            json!({ "type": "image", "properties": { "id": "box", "src": source,
                "pixelSize": true, "style": style }, "children": [] })
        };
        let size = |pixel: bool, style: serde_json::Value| {
            let image = json!({ "type": "image", "properties": { "id": "box", "src": source,
                "pixelSize": pixel, "style": style }, "children": [] });
            let frame = grid_boxes(&auto_document(300.0, image))["box"].0;
            [frame[2], frame[3]]
        };
        let near_size = |found: [f32; 2], width: f32, height: f32| {
            assert!(near(found[0], width) && near(found[1], height), "{found:?}");
        };

        near_size(size(true, json!({})), 60.0, 30.0);
        // A limit keeps the proportions, and the frame goes around the image.
        near_size(size(true, json!({ "maxWidth": "10%" })), 30.0, 15.0);
        near_size(size(true, json!({ "maxHeight": 15 })), 30.0, 15.0);
        near_size(size(true, json!({ "maxWidth": 40, "maxHeight": 40 })), 40.0, 20.0);
        near_size(size(true, json!({ "maxWidth": "50%", "maxHeight": 10 })), 20.0, 10.0);
        near_size(size(true, json!({ "minWidth": 90 })), 90.0, 45.0);
        near_size(size(true, json!({ "aspectRatio": 1 })), 60.0, 60.0);
        near_size(size(true, json!({ "padding": 5, "borderWidth": 1 })), 72.0, 42.0);
        // A stated side counts, and an image without the property fills its room as before.
        near_size(size(true, json!({ "width": 40 })), 40.0, 20.0);
        near_size(size(true, json!({ "height": 40 })), 80.0, 40.0);
        near_size(size(false, json!({})), 300.0, 150.0);

        // Beside text that does not wrap it keeps its size, and its proportions if it may shrink.
        let beside = |style: serde_json::Value| {
            let text = json!({ "type": "view", "properties": {
                "style": { "width": 80, "minWidth": 80 } }, "children": [] });
            let row = json!({ "type": "view", "properties": { "style": {
                "flexDirection": "row", "alignItems": "flex-start", "width": 100 } },
                "children": [image(style), text] });
            let frame = grid_boxes(&auto_document(300.0, row))["box"].0;
            [frame[2], frame[3]]
        };
        near_size(beside(json!({ "maxWidth": "100%" })), 60.0, 30.0);
        near_size(beside(json!({ "minWidth": 0 })), 20.0, 10.0);
        // Limited by its track, it makes the row no taller than it is drawn.
        let boxes = grid_layout(
            300.0,
            grid(
                json!({ "gridTemplateColumns": ["30pt"] }),
                vec![image(json!({ "maxWidth": "100%" })), grid_text("next", json!({}), "a")],
            ),
        );
        assert!(near(boxes["box"].0[3], 15.0) && near(boxes["next"].0[1], 15.0), "{boxes:?}");
        // A cell may be narrower than an image limited to a part of it.
        let mut cells = vec![auto_cell("a", 0, ""), auto_cell("b", 1, "text")];
        cells[0]["type"] = json!("view");
        cells[0]["children"] = json!([image(json!({ "maxWidth": "100%" }))]);
        let mut table = auto_table("table", vec![auto_row(cells)]);
        table["properties"]["style"] = json!({ "width": 50 });
        let boxes = grid_boxes(&auto_document(300.0, table));
        assert!(near(boxes["a"].0[2] + boxes["b"].0[2], 50.0), "{boxes:?}");
        assert!(near(boxes["box"].0[2], boxes["a"].0[2] - 8.0), "{boxes:?}");

        // One taller than the page is shrunk to fit on it, in its proportions.
        let [width, height] = size(
            true,
            json!({ "width": "auto", "minHeight": 0,
            "aspectRatio": 0.05 }),
        );
        assert!(height < 842.0 && near(width, height * 0.05), "{width} x {height}");
    }

    #[test]
    fn a_limited_image_does_not_widen_a_box_past_the_room_around_it() {
        use base64::Engine;

        let mut png = Vec::new();
        image::RgbImage::new(800, 200)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let source = base64::engine::general_purpose::STANDARD.encode(png);
        // The image is 600 points wide, in a page of 300.
        let boxes = |style: serde_json::Value, limit: serde_json::Value| {
            let image = json!({ "type": "image", "properties": { "id": "image", "src": source,
                "pixelSize": true, "style": limit }, "children": [] });
            let view = json!({ "type": "view", "properties": { "id": "box", "style": style },
                "children": [image] });
            grid_boxes(&auto_document(300.0, view))
        };
        let limit = || json!({ "maxWidth": "100%" });

        for style in [
            json!({ "float": "left" }),
            json!({ "float": "right" }),
            json!({ "position": "absolute", "left": 0 }),
            json!({ "position": "absolute", "right": 0 }),
        ] {
            let boxes = boxes(style.clone(), limit());
            assert!(near(boxes["box"].0[0], 0.0) && near(boxes["box"].0[2], 300.0), "{style}");
            assert!(near(boxes["image"].0[2], 300.0) && near(boxes["image"].0[3], 75.0));
        }
        // Its margins and an offset leave less room, and its padding less for the image.
        let padded = boxes(json!({ "float": "left", "padding": 10, "marginLeft": 20 }), limit());
        assert!(near(padded["box"].0[2], 280.0), "{padded:?}");
        assert!(near(padded["image"].0[2], 260.0), "{padded:?}");
        let moved = boxes(json!({ "position": "absolute", "left": 50 }), limit());
        assert!(near(moved["box"].0[2], 250.0), "{moved:?}");
        // One with a width, or an image without a limit, is as it was.
        let set = boxes(json!({ "float": "left", "width": 120 }), limit());
        assert!(near(set["box"].0[2], 120.0) && near(set["image"].0[2], 120.0), "{set:?}");
        let free = boxes(json!({ "float": "left" }), json!({}));
        assert!(near(free["image"].0[2], 600.0), "{free:?}");
    }

    #[test]
    fn a_text_goes_on_from_the_box_before_it_on_its_line() {
        let words = "several words that take more than the one line they start on";
        let line = |continues: bool, style: serde_json::Value, width: f32, content: &str| {
            let tag = json!({ "type": "view", "properties": { "id": "tag",
                "style": { "width": width, "height": 8, "marginRight": 4 } }, "children": [] });
            let mut row = json!({ "type": "view", "properties": { "id": "row", "style": {
                "flexDirection": "row", "flexWrap": "wrap" } },
                "children": [tag, grid_text("text", json!({}), content)] });
            for (key, value) in style.as_object().expect("a style") {
                row["properties"]["style"][key] = value.clone();
            }
            if continues {
                row["properties"]["continueText"] = json!(true);
            }
            grid_boxes(&auto_document(120.0, row))
        };

        // Without the property the text moves below the box whole.
        let below = line(false, json!({}), 20.0, words);
        assert!(below["text"].0[1] >= 8.0, "{below:?}");
        // With it the text starts beside the box, its box as wide as the row.
        let beside = line(true, json!({}), 20.0, words);
        assert!(near(beside["text"].0[1], 0.0), "{beside:?}");
        assert!(near(beside["text"].0[0], 0.0), "{beside:?}");
        assert!((beside["text"].0[2] - 120.0).abs() < 0.1, "{beside:?}");
        assert!(beside["row"].0[3] < below["row"].0[3], "{beside:?} {below:?}");
        // One that fits stays as it was, and one whose first word does not starts below.
        assert_eq!(line(true, json!({}), 20.0, "a"), line(false, json!({}), 20.0, "a"));
        assert_eq!(line(true, json!({}), 110.0, words), line(false, json!({}), 110.0, words));

        // A centred line moves the box with the first line of the text.
        let centred =
            line(true, json!({ "justifyContent": "center", "textAlign": "center" }), 20.0, words);
        assert!(centred["tag"].0[0] > 0.0, "{centred:?}");
        assert!(near(centred["text"].0[1], 0.0), "{centred:?}");
    }

    #[test]
    fn continue_text_is_true_or_false() {
        let row =
            json!({ "type": "view", "properties": { "continueText": "yes" }, "children": [] });
        let error = super::generate(Some(&auto_document(100.0, row)), None, &LIMITS);
        assert!(error.expect_err("refused").contains("continueText"));
    }

    #[test]
    fn aspect_ratio_other_than_a_positive_number_is_refused() {
        for ratio in [json!(0), json!(-1), json!("16/9")] {
            let view = json!({ "type": "view",
                "properties": { "style": { "aspectRatio": ratio } }, "children": [] });
            let error =
                super::generate(Some(&auto_document(500.0, view)), None, &LIMITS).expect_err("no");
            assert!(error.contains("aspectRatio"), "{error}");
        }
    }

    #[test]
    fn deeply_nested_track_functions_are_refused_without_overflowing() {
        // Neither bound of minmax() nor the size of fit-content() nests: a track that does is
        // refused, however deep, and parsing it does not recurse.
        let deep =
            |open: &str, depth: usize| format!("{}1pt{}", open.repeat(depth), ")".repeat(depth));
        for track in [deep("fit-content(", 50_000), deep("minmax(1pt, ", 50_000)] {
            for (key, value) in [
                ("gridTemplateColumns", json!([track.clone()])),
                ("gridAutoRows", json!(track.clone())),
            ] {
                let layout = auto_document(500.0, grid(json!({ key: value }), Vec::new()));
                let error = super::generate(Some(&layout), None, &LIMITS).expect_err("refused");
                assert!(error.contains(key), "{key}: {error}");
            }
            // Reading the track in a thread with a small stack shows the nesting is not followed.
            let reader = std::thread::Builder::new()
                .stack_size(128 * 1024)
                .spawn(move || super::grid::Track::parse(&track).is_none())
                .expect("a thread");
            assert!(reader.join().expect("no overflow"));
        }
    }

    #[test]
    fn a_grid_past_its_limits_is_refused() {
        let tracks = vec![json!("10pt"); 257];
        for key in ["gridTemplateColumns", "gridTemplateRows"] {
            let layout = auto_document(500.0, grid(json!({ key: tracks }), Vec::new()));
            let error = super::generate(Some(&layout), None, &LIMITS).expect_err("refused");
            assert!(error.contains(key) && error.contains("256"), "{error}");
        }
        let fits = auto_document(
            500.0,
            grid(json!({ "gridTemplateColumns": vec![json!("1pt"); 256] }), Vec::new()),
        );
        super::generate(Some(&fits), None, &LIMITS).expect("256 tracks fit");

        let items = (0..4097)
            .map(|_| json!({ "type": "view", "properties": {}, "children": [] }))
            .collect();
        let layout = auto_document(500.0, grid(json!({ "gridAutoRows": "1pt" }), items));
        let error = super::generate(Some(&layout), None, &LIMITS).expect_err("refused");
        assert!(error.contains("4096"), "{error}");
        let items = (0..4096)
            .map(|_| json!({ "type": "view", "properties": {}, "children": [] }))
            .collect();
        let layout = auto_document(
            500.0,
            grid(json!({ "gridTemplateColumns": vec![json!("1pt"); 64] }), items),
        );
        super::generate(Some(&layout), None, &LIMITS).expect("4096 items fit");

        for (key, value) in [
            ("gridTemplateColumns", json!(["1fr", "1 fr"])),
            ("gridTemplateColumns", json!("1fr 1fr")),
            ("gridAutoRows", json!("minmax(1fr, 2fr)")),
            ("gridAutoFlow", json!("diagonal")),
            ("gridAutoFlow", json!("dense")),
            ("gridColumn", json!("0")),
            ("gridRow", json!("span 0")),
        ] {
            let layout = auto_document(500.0, grid(json!({ key: value }), Vec::new()));
            let error = super::generate(Some(&layout), None, &LIMITS).expect_err("refused");
            assert!(error.contains(key), "{key}: {error}");
        }
    }

    #[test]
    fn an_empty_grid_lays_out() {
        let boxes = grid_layout(200.0, grid(json!({}), Vec::new()));
        assert!(near(boxes["grid"].0[2], 200.0) && near(boxes["grid"].0[3], 0.0));

        let boxes =
            grid_layout(200.0, grid(json!({ "gridTemplateColumns": ["1fr", "1fr"] }), Vec::new()));
        assert!(near(boxes["grid"].0[3], 0.0), "{:?}", boxes["grid"]);

        // Lines past the explicit tracks make implicit ones.
        let boxes = grid_layout(
            200.0,
            grid(
                json!({ "gridTemplateColumns": ["50pt", "50pt"], "gridAutoColumns": "20pt" }),
                vec![grid_text("far", json!({ "gridColumn": "5 / 7", "gridRow": "-4" }), "f")],
            ),
        );
        assert!(near(boxes["far"].0[0], 140.0) && near(boxes["far"].0[2], 40.0), "{boxes:?}");
    }

    /// A view named `id` with `style`.
    fn floated(id: &str, style: serde_json::Value) -> serde_json::Value {
        json!({ "type": "view", "properties": { "id": id, "style": style }, "children": [] })
    }

    /// A view named `id` with `style`, holding `children`.
    fn holding(
        id: &str,
        style: serde_json::Value,
        children: Vec<serde_json::Value>,
    ) -> serde_json::Value {
        json!({ "type": "view", "properties": { "id": id, "style": style }, "children": children })
    }

    /// `children` in a 500-point block view named `room`, on an A4 page.
    fn in_block_room(children: Vec<serde_json::Value>) -> serde_json::Value {
        let room = holding("room", json!({ "display": "block", "width": 500 }), children);
        let page = json!({ "type": "page", "properties": { "size": "A4" }, "children": [room] });
        json!({ "type": "document", "properties": {}, "children": [page] })
    }

    /// Each named node's box from the top left corner of the node named `room`.
    fn room_boxes(
        layout: &serde_json::Value,
    ) -> std::collections::HashMap<String, ([f32; 4], Vec<f32>)> {
        let mut boxes = grid_boxes(layout);
        let [x, y, ..] = boxes["room"].0;
        for (frame, _) in boxes.values_mut() {
            frame[0] -= x;
            frame[1] -= y;
        }
        boxes
    }

    const PARAGRAPH: &str = "A paragraph long enough to take several lines of the box it is \
        laid out in, so that it reaches well past the bottom of the float beside it.";

    #[test]
    fn floats_stack_from_their_side() {
        let float = |side: &str| json!({ "float": side, "width": 100, "height": 20 });
        let layout = in_block_room(vec![
            floated("a", float("left")),
            floated("b", float("left")),
            floated("c", float("right")),
        ]);
        let boxes = room_boxes(&layout);

        assert!(near(boxes["a"].0[0], 0.0) && near(boxes["a"].0[1], 0.0), "{boxes:?}");
        assert!(near(boxes["b"].0[0], 100.0) && near(boxes["b"].0[1], 0.0), "{boxes:?}");
        assert!(near(boxes["c"].0[0], 400.0) && near(boxes["c"].0[1], 0.0), "{boxes:?}");

        // Read back, the floats are the room's BFC's, in the order written.
        let built = super::tree::build(Some(&layout), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        let contexts = super::float::contexts(&pages[0].node);
        let rect = |side, left: f32| super::float::Floated {
            side,
            rect: super::float::Rect { left, top: 0.0, width: 100.0, height: 20.0 },
        };
        use super::style::Float;
        assert_eq!(
            contexts,
            vec![super::float::Context {
                root: "/children/0".into(),
                floats: vec![
                    rect(Float::Left, 0.0),
                    rect(Float::Left, 100.0),
                    rect(Float::Right, 400.0)
                ],
            }]
        );
    }

    #[test]
    fn a_float_that_does_not_fit_drops_below() {
        let float = |height: f32| json!({ "float": "left", "width": 200, "height": height });
        let boxes = room_boxes(&in_block_room(vec![
            floated("a", float(30.0)),
            floated("b", float(50.0)),
            floated("c", float(20.0)),
        ]));

        assert!(near(boxes["b"].0[0], 200.0) && near(boxes["b"].0[1], 0.0), "{boxes:?}");
        // Not beside `b` at 30, where `a` ends: a later left float stays right of an earlier
        // one or goes below it.
        assert!(near(boxes["c"].0[0], 0.0) && near(boxes["c"].0[1], 50.0), "{boxes:?}");
    }

    #[test]
    fn clear_moves_a_block_below_the_floats_of_that_side() {
        let boxes = room_boxes(&in_block_room(vec![
            floated("left", json!({ "float": "left", "width": 100, "height": 40 })),
            floated("right", json!({ "float": "right", "width": 100, "height": 80 })),
            floated("past-left", json!({ "display": "block", "clear": "left", "height": 10 })),
            floated("past-both", json!({ "display": "block", "clear": "both", "height": 10 })),
            floated("past-none", json!({ "display": "block", "clear": "none", "height": 10 })),
        ]));

        assert!(near(boxes["past-left"].0[1], 40.0), "{boxes:?}");
        assert!(near(boxes["past-both"].0[1], 80.0), "{boxes:?}");
        assert!(near(boxes["past-none"].0[1], 90.0), "{boxes:?}");
        // Blocks in the float's BFC keep the full width; only their lines go around floats.
        assert!(near(boxes["past-left"].0[0], 0.0) && near(boxes["past-left"].0[2], 500.0));
    }

    #[test]
    fn a_float_without_a_width_shrinks_to_its_content() {
        let boxes = room_boxes(&in_block_room(vec![
            grid_text("text", json!({ "float": "left" }), "Short words"),
            holding(
                "view",
                json!({ "float": "right", "padding": 5 }),
                vec![grid_text("inner", json!({}), "Other words")],
            ),
            grid_text("long", json!({ "float": "left", "clear": "both" }), PARAGRAPH),
        ]));
        let (text, text_lines) = &boxes["text"];
        let (view, inner_lines) = (boxes["view"].0, &boxes["inner"].1);

        assert_eq!(text_lines.len(), 1, "{text_lines:?}");
        assert!(near(text[2], text_lines[0]) && text[2] < 100.0, "{text:?} {text_lines:?}");
        assert!(near(view[2], inner_lines[0] + 10.0), "{view:?} {inner_lines:?}");
        assert!(near(view[0], 500.0 - view[2]), "{view:?}");
        // At most the container's width: a long float takes the width and wraps.
        let (long, long_lines) = &boxes["long"];
        assert!(near(long[2], 500.0) || long[2] < 500.0, "{long:?}");
        assert!(long_lines.len() > 1, "{long_lines:?}");
    }

    #[test]
    fn a_flow_root_box_sits_beside_a_float_and_does_not_wrap_it() {
        let boxes = room_boxes(&in_block_room(vec![
            floated("float", json!({ "float": "left", "width": 100, "height": 15 })),
            holding(
                "root",
                json!({ "display": "flow-root" }),
                vec![grid_text("text", json!({}), PARAGRAPH)],
            ),
        ]));
        let (root, (text, lines)) = (boxes["root"].0, &boxes["text"]);

        assert!(near(root[0], 100.0) && near(root[1], 0.0) && near(root[2], 400.0), "{root:?}");
        assert!(root[3] > 15.0, "the paragraph reaches past the float: {root:?}");
        // A rectangle beside the float: every line starts at its left edge, 400 points wide at
        // most, even below the float.
        assert!(near(text[0], 100.0) && near(text[2], 400.0), "{text:?}");
        assert!(lines.len() > 1 && lines.iter().all(|width| *width <= 400.0), "{lines:?}");
    }

    #[test]
    fn a_padded_block_beside_a_float_lays_its_text_out_at_its_full_width() {
        // A text in the float's BFC is as wide as its block, beside the float as below it: only
        // its lines go around the float.
        let boxes = room_boxes(&in_block_room(vec![
            floated("float", json!({ "float": "left", "width": 100, "height": 30 })),
            holding(
                "outer",
                json!({ "display": "block", "padding": 10 }),
                vec![holding(
                    "inner",
                    json!({ "display": "block" }),
                    vec![grid_text("text", json!({}), PARAGRAPH)],
                )],
            ),
        ]));

        assert!(near(boxes["outer"].0[0], 0.0) && near(boxes["outer"].0[2], 500.0), "{boxes:?}");
        let text = boxes["text"].0;
        assert!(near(text[0], 10.0) && near(text[1], 10.0) && near(text[2], 480.0), "{text:?}");
    }

    #[test]
    fn the_container_grows_to_hold_its_floats_only_when_it_is_a_flow_root() {
        let float = || json!({ "float": "left", "width": 100, "height": 60 });
        let page = json!({ "type": "page",
            "properties": { "size": "A4", "style": { "display": "block" } },
            "children": [
                holding("plain", json!({ "display": "block" }), vec![floated("f1", float())]),
                holding("root", json!({ "display": "flow-root" }), vec![floated("f2", float())]),
            ] });
        let layout = json!({ "type": "document", "properties": {}, "children": [page] });
        let boxes = grid_boxes(&layout);

        assert!(near(boxes["plain"].0[3], 0.0), "{boxes:?}");
        assert!(near(boxes["root"].0[3], 60.0), "{boxes:?}");
        // The flow-root sits beside the float that hangs out of the block above it.
        assert!(near(boxes["root"].0[0] - boxes["plain"].0[0], 100.0), "{boxes:?}");
    }

    #[test]
    fn a_float_in_a_flex_container_is_ignored_and_reported() {
        let document = |float: Option<&str>| {
            let mut style = json!({ "width": 100, "height": 20 });
            if let Some(side) = float {
                style["float"] = json!(side);
            }
            let room = holding(
                "room",
                json!({ "width": 500 }),
                vec![floated("a", style), floated("b", json!({ "height": 20 }))],
            );
            let page =
                json!({ "type": "page", "properties": { "size": "A4" }, "children": [room] });
            json!({ "type": "document", "properties": {}, "children": [page] })
        };
        let floated_layout = document(Some("right"));
        let plain = grid_boxes(&document(None));
        let floated_boxes = grid_boxes(&floated_layout);

        for id in ["room", "a", "b"] {
            assert_eq!(plain[id].0, floated_boxes[id].0, "{id}");
        }
        let report = super::check_layout(Some(&floated_layout), None, &LIMITS);
        let findings = report
            .get("findings")
            .or_else(|| report.get("diagnostics"))
            .and_then(serde_json::Value::as_array)
            .expect("diagnostics");
        assert!(
            findings.iter().any(|finding| finding["code"] == "ignored_value"
                && finding["pointer"]
                    == "/children/0/children/0/children/0/properties/style/float"),
            "{findings:#?}"
        );
    }

    #[test]
    fn an_absolutely_positioned_float_floats_nothing() {
        // A float that is absolutely positioned is not a float, as in CSS: nothing in its
        // parent's flow changes, not even how the margins of the blocks beside it collapse.
        let document = |float: bool| {
            let mut style = json!({ "position": "absolute", "width": 100, "height": 40 });
            if float {
                style["float"] = json!("left");
            }
            in_block_room(vec![
                floated("absolute", style),
                holding(
                    "outer",
                    json!({ "display": "block", "marginTop": 10 }),
                    vec![floated(
                        "inner",
                        json!({ "display": "block", "marginTop": 20,
                        "height": 10 }),
                    )],
                ),
            ])
        };
        let (floated_layout, plain) = (document(true), room_boxes(&document(false)));
        let floated_boxes = room_boxes(&floated_layout);

        for id in ["absolute", "outer", "inner"] {
            assert_eq!(plain[id].0, floated_boxes[id].0, "{id}");
        }
        let built = super::tree::build(Some(&floated_layout), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        assert_eq!(super::float::contexts(&pages[0].node), Vec::new());
        let report = super::check_layout(Some(&floated_layout), None, &LIMITS);
        let findings = report
            .get("findings")
            .or_else(|| report.get("diagnostics"))
            .and_then(serde_json::Value::as_array)
            .expect("diagnostics");
        assert!(
            findings.iter().any(|finding| finding["code"] == "ignored_value"
                && finding["pointer"]
                    == "/children/0/children/0/children/0/properties/style/float"),
            "{findings:#?}"
        );
    }

    #[test]
    fn bands_take_stacked_floats_on_their_own_side() {
        use super::float::{Band, Floated, Rect, bands};
        use super::style::Float;

        let at = |side, left, width| Floated {
            side,
            rect: Rect { left, top: 0.0, width, height: 20.0 },
        };
        let text = Rect { left: 0.0, top: 0.0, width: 500.0, height: 100.0 };
        let band = |left, right| Band { top: 0.0, bottom: 20.0, left, right };

        // The second left float reaches past the middle of the text: still on the left.
        let lefts = [at(Float::Left, 0.0, 200.0), at(Float::Left, 200.0, 200.0)];
        assert_eq!(bands(&lefts, text), vec![band(400.0, 0.0)]);
        let rights = [at(Float::Right, 300.0, 200.0), at(Float::Right, 100.0, 200.0)];
        assert_eq!(bands(&rights, text), vec![band(0.0, 400.0)]);
    }

    /// A float that ends where the text starts, but for the rounding of the layout's sums (a
    /// box cleared below a float, then a paragraph), takes nothing from its first line.
    #[test]
    fn a_float_that_ends_where_the_text_starts_gives_no_band() {
        use super::float::{Floated, Rect, bands};
        use super::style::Float;

        let float = Floated {
            side: Float::Left,
            rect: Rect { left: 0.0, top: 62.69, width: 180.5, height: 97.1 },
        };
        let top = 62.69_f32 + 97.1 - 0.00001;
        let text = Rect { left: 0.0, top, width: 480.0, height: f32::INFINITY };
        assert!(float.rect.top + float.rect.height > text.top);
        assert_eq!(bands(&[float], text), vec![]);
        // The same float a little higher than the text still narrows its first line.
        let text = Rect { top: top - 1.0, ..text };
        assert_eq!(bands(&[float], text).len(), 1);
    }

    #[test]
    fn bands_merge_floats_of_both_sides() {
        use super::float::{Band, Floated, Rect, bands};
        use super::style::Float;

        let left = Floated {
            side: Float::Left,
            rect: Rect { left: 0.0, top: 0.0, width: 100.0, height: 60.0 },
        };
        let right = Floated {
            side: Float::Right,
            rect: Rect { left: 420.0, top: 30.0, width: 80.0, height: 60.0 },
        };
        let text = Rect { left: 0.0, top: 0.0, width: 500.0, height: f32::INFINITY };
        let band = |top, bottom, left, right| Band { top, bottom, left, right };

        assert_eq!(
            bands(&[left, right], text),
            vec![
                band(0.0, 30.0, 100.0, 0.0),
                band(30.0, 60.0, 100.0, 80.0),
                band(60.0, 90.0, 0.0, 80.0)
            ]
        );
        // In the text's coordinates, and merged where two floats of a side leave the same inset.
        let lower = Floated {
            side: Float::Left,
            rect: Rect { left: 0.0, top: 60.0, width: 100.0, height: 20.0 },
        };
        let text = Rect { left: 0.0, top: 10.0, width: 500.0, height: 200.0 };
        assert_eq!(bands(&[left, lower], text), vec![band(0.0, 70.0, 100.0, 0.0)]);
        assert_eq!(bands(&[left], Rect { top: 60.0, ..text }), Vec::new());
    }

    /// Each named text's lines, as left, top and width from the top left corner of the node
    /// named `room`, on the first page.
    fn room_lines(layout: &serde_json::Value) -> std::collections::HashMap<String, Vec<[f32; 3]>> {
        use crate::layout::tree::Node;

        type Found = std::collections::HashMap<String, Vec<[f32; 3]>>;
        fn walk(node: &Node, x: f32, y: f32, found: &mut Found) {
            let (left, top) = (x + node.frame.left, y + node.frame.top);
            if let Some(id) = &node.anchor {
                let (inner_left, inner_top) = (
                    left + node.frame.border[3] + node.frame.padding[3],
                    top + node.frame.border[0] + node.frame.padding[0],
                );
                let lines = node
                    .lines
                    .iter()
                    .map(|line| [inner_left + line.x, inner_top + line.y, line.width])
                    .collect();
                found.insert(id.to_string(), lines);
            }
            for child in &node.children {
                walk(child, left, top, found);
            }
        }

        let room = grid_boxes(layout)["room"].0;
        let built = super::tree::build(Some(layout), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        let mut found = Found::new();
        walk(&pages[0].node, -room[0], -room[1], &mut found);
        found
    }

    /// A left float 100 points wide and 40 tall and a right one 80 wide and 60 tall, then
    /// `text` wrapped in `wrap`.
    fn beside_two_floats(
        text: serde_json::Value,
        wrap: impl Fn(serde_json::Value) -> serde_json::Value,
    ) -> serde_json::Value {
        in_block_room(vec![
            floated("left", json!({ "float": "left", "width": 100, "height": 40 })),
            floated("right", json!({ "float": "right", "width": 80, "height": 60 })),
            wrap(text),
        ])
    }

    fn long_paragraph() -> String {
        [PARAGRAPH; 6].join(" ")
    }

    #[test]
    fn text_wraps_a_float_of_its_container() {
        let layout =
            beside_two_floats(grid_text("text", json!({}), &long_paragraph()), |text| text);
        super::engine::FLOAT_PASSES.set(0);
        let lines = &room_lines(&layout)["text"];
        // Pass 1 at full width, pass 2 beside the floats, which nothing moved.
        assert_eq!(super::engine::FLOAT_PASSES.get(), 2);

        let beside_both: Vec<_> = lines.iter().filter(|line| line[1] < 40.0).collect();
        let beside_right: Vec<_> =
            lines.iter().filter(|line| line[1] >= 40.0 && line[1] < 60.0).collect();
        let below: Vec<_> = lines.iter().filter(|line| line[1] >= 60.0).collect();
        assert!(
            beside_both.len() >= 2 && !beside_right.is_empty() && !below.is_empty(),
            "{lines:?}"
        );
        assert!(
            beside_both.iter().all(|line| near(line[0], 100.0) && line[2] <= 320.01),
            "{lines:?}"
        );
        assert!(
            beside_right.iter().all(|line| near(line[0], 0.0) && line[2] <= 420.01),
            "{lines:?}"
        );
        assert!(below.iter().all(|line| near(line[0], 0.0)), "{lines:?}");
        assert!(below.iter().any(|line| line[2] > 420.01), "{lines:?}");

        // Laid out again as it is, the page settles in one pass: its texts keep their bands.
        let built = super::tree::build(Some(&layout), &LIMITS, None).expect("a tree");
        let mut pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        let page = &mut pages[0];
        super::engine::FLOAT_PASSES.set(0);
        super::engine::layout_page(&mut page.node, page.width, page.height, Some(page.height))
            .expect("layout");
        assert_eq!(super::engine::FLOAT_PASSES.get(), 1);
    }

    #[test]
    fn text_two_blocks_deep_wraps_the_same() {
        let direct =
            beside_two_floats(grid_text("text", json!({}), &long_paragraph()), |text| text);
        let nested = beside_two_floats(grid_text("text", json!({}), &long_paragraph()), |text| {
            holding(
                "outer",
                json!({ "display": "block" }),
                vec![holding("inner", json!({ "display": "block" }), vec![text])],
            )
        });

        let lines = room_lines(&direct)["text"].clone();
        assert!(lines.iter().any(|line| near(line[0], 100.0)), "{lines:?}");
        assert_eq!(room_lines(&nested)["text"], lines);
    }

    #[test]
    fn the_paragraph_after_wraps_what_is_left_of_a_tall_float() {
        let layout = in_block_room(vec![
            floated("float", json!({ "float": "left", "width": 100, "height": 120 })),
            grid_text("first", json!({}), PARAGRAPH),
            grid_text("second", json!({}), &[PARAGRAPH; 12].join(" ")),
        ]);
        let boxes = room_boxes(&layout);
        let all = room_lines(&layout);
        let (first, second) = (&all["first"], &all["second"]);

        assert!(first.iter().all(|line| near(line[0], 100.0)), "{first:?}");
        // The first paragraph ends beside the float; the second starts there too.
        assert!(boxes["first"].0[3] < 120.0 && near(boxes["second"].0[1], boxes["first"].0[3]));
        let beside: Vec<_> = second.iter().filter(|line| line[1] < 120.0).collect();
        let below: Vec<_> = second.iter().filter(|line| line[1] >= 120.0).collect();
        assert!(!beside.is_empty() && !below.is_empty(), "{second:?}");
        assert!(beside.iter().all(|line| near(line[0], 100.0) && line[2] <= 400.01), "{second:?}");
        assert!(below.iter().all(|line| near(line[0], 0.0)), "{second:?}");
        assert!(below.iter().any(|line| line[2] > 400.01), "{second:?}");
    }

    /// Staggered floats (a wide short one, and a narrow tall one below it), then a flow-root
    /// holding a right float and a paragraph that wraps it.
    fn flow_root_beside_staggered_floats() -> serde_json::Value {
        in_block_room(vec![
            floated("wide", json!({ "float": "left", "width": 150, "height": 30 })),
            floated(
                "tall",
                json!({ "float": "left", "clear": "left", "width": 50, "height": 100 }),
            ),
            holding(
                "root",
                json!({ "display": "flow-root" }),
                vec![
                    floated("inner", json!({ "float": "right", "width": 80, "height": 40 })),
                    grid_text("text", json!({}), &long_paragraph()),
                ],
            ),
        ])
    }

    #[test]
    fn a_flow_root_beside_staggered_floats_settles_below_the_cap() {
        let layout = flow_root_beside_staggered_floats();
        super::engine::FLOAT_PASSES.set(0);
        let boxes = room_boxes(&layout);
        let passes = super::engine::FLOAT_PASSES.get();
        let lines = &room_lines(&layout)["text"];
        let root = boxes["root"].0;

        assert!((2..super::engine::MAXIMUM_FLOAT_PASSES).contains(&passes), "{passes} passes");
        // The flow-root sits beside both floats, as narrow as the room beside the wider one.
        assert!(near(root[0], 150.0) && near(root[2], 350.0) && root[3] > 100.0, "{root:?}");
        // Its paragraph wraps its own right float, not the floats outside it.
        let beside: Vec<_> = lines.iter().filter(|line| line[1] < 40.0).collect();
        assert!(!beside.is_empty(), "{lines:?}");
        assert!(beside.iter().all(|line| near(line[0], 150.0) && line[2] <= 270.01), "{lines:?}");
        assert!(lines.iter().any(|line| line[1] >= 40.0 && line[2] > 270.01), "{lines:?}");

        let report = super::check_layout(Some(&layout), None, &LIMITS);
        let codes: Vec<_> = report["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .map(|finding| finding["code"].clone())
            .collect();
        assert!(!codes.contains(&json!("unsettled_floats")), "{report}");
    }

    #[test]
    fn a_page_whose_floats_do_not_settle_keeps_its_last_pass_and_says_so() {
        // No document found yet keeps moving for eight passes, so the cap is lowered to one: the
        // first pass, at full width, is the last.
        let layout = flow_root_beside_staggered_floats();
        super::engine::FLOAT_PASS_CAP.set(Some(1));
        let report = super::check_layout(Some(&layout), None, &LIMITS);
        let lines = room_lines(&layout);
        let first = super::generate(Some(&layout), None, &LIMITS).expect("a PDF");
        let second = super::generate(Some(&layout), None, &LIMITS).expect("a PDF");
        super::engine::FLOAT_PASS_CAP.set(None);

        assert!(first == second, "the same input renders the same bytes");
        // The text was measured at full width and left that way.
        assert!(lines["text"].iter().all(|line| near(line[0], 150.0)), "{lines:?}");
        let unsettled: Vec<_> = report["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .filter(|finding| finding["code"] == "unsettled_floats")
            .collect();
        assert_eq!(unsettled.len(), 1, "{report}");
        // The flow-root's BFC did not settle; the room's, outside it, holds no text.
        let root = "/children/0/children/0/children/2";
        assert_eq!(unsettled[0]["pointer"], json!(root));
        let message = unsettled[0]["message"].as_str().expect("a message");
        assert!(message.ends_with(&format!(": {root}")), "{message}");
        assert_eq!(unsettled[0]["page"], json!(1));
        assert_eq!(unsettled[0]["severity"], json!("warning"));
    }

    /// The HTML of the three float special cases the compiler had before native floats (the
    /// tests they were deleted with): the same pages and the same text, row by row, as those cases
    /// gave (rendered with the phase 2 binary).
    #[test]
    fn the_old_float_cases_give_the_same_pages() {
        const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z9AAAAOBAYCirZaBAAAAAElFTkSuQmCC";
        // A right float beside an image in a fixed print box.
        let row = format!(
            "<style>header {{ position: fixed; top: 10pt; width: 100% }}
                aside {{ float: right }} img {{ height: 20pt }}</style>
             <header><img src='data:image/png;base64,{PNG}' alt='Logo' width='40'>
             <aside><h3>Order details</h3>Acme</aside></header>"
        );
        // Two opposing floats in a container that clears them.
        let pair = "<style>
                header::after { content: ''; display: table; clear: both; }
                .logo { margin-bottom: 30px; }
                .left { float: left; width: 55%; margin-right: 5%; }
                .right { float: right; width: 40%; text-align: right; }
             </style>
             <header><div class='logo'></div>
             <div class='left'>Customer</div> <div class='right'>Seller</div></header>";
        // A sized float followed by a paragraph.
        let paragraph = |side| {
            format!(
                "<div><div style='float:{side}; width:48pt; height:31pt; background:red'></div>
                 <p style='margin:0'>The first lines share space with the float.</p></div>"
            )
        };
        let paragraph = [paragraph("left"), paragraph("right")];
        assert_eq!(pages(&row), [["Order details", "Acme"]]);
        assert_eq!(pages(pair), [["Customer | Seller"]]);
        for html in &paragraph {
            assert_eq!(pages(html), [["The first lines share space with the float."]]);
        }
        // Each is laid out with native floats now.
        for html in [row.as_str(), pair, &paragraph[0], &paragraph[1]] {
            let body = compiled(html).body.to_string();
            assert!(!body.contains("floatExclusion"), "{body}");
            assert!(body.contains("\"float\""), "{body}");
        }
    }

    /// The corpus fixtures that hold a float once the compiler maps CSS floats (all kept in the
    /// repository, so a plain `cargo test` meets each of them).
    const FLOATING: [&str; 4] = ["justify-hyphenate", "floats", "float-wrap", "float-clear"];

    /// Lays out every fixture of `bench/fidelity/corpus.json` that holds no float and requires
    /// that each node got the Taffy style phase 2 gave it, field for field. The fixtures the
    /// corpus builds (`@build/`) are read from `PRESSJET_CORPUS_BUILD`, the output directory of
    /// `bench/fidelity/build_corpus.py`, when it is set. Without it, as in CI's plain
    /// `cargo test`, only the fixtures kept in the repository are checked (every `json`,
    /// `template` and `html` fixture whose path does not start with `@build/`), and the test
    /// requires exactly those; run it with the variable set for all of them, as each phase's
    /// gate does.
    #[test]
    fn taffy_styles_without_floats_are_phase_two_s_field_for_field() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let corpus: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("bench/fidelity/corpus.json")).expect("the corpus"),
        )
        .expect("JSON");
        let built = std::env::var_os("PRESSJET_CORPUS_BUILD").map(std::path::PathBuf::from);
        let limits = Limits {
            maximum_pages: 100_000,
            maximum_pixels: u64::MAX,
            maximum_nodes: usize::MAX,
            maximum_response_bytes: usize::MAX,
        };
        let read = |path: &str| match path.strip_prefix("@build/") {
            Some(name) => built.as_ref().map(|dir| dir.join(name)),
            None => Some(root.join(path)),
        };
        let mut checked = 0;
        let mut floating = 0;

        for fixture in corpus["fixtures"].as_array().expect("fixtures") {
            let id = fixture["id"].as_str().expect("an id");
            let Some(path) = read(fixture["path"].as_str().expect("a path")) else { continue };
            let text = std::fs::read_to_string(&path).expect("a fixture");
            let (layout, fonts) = match fixture["kind"].as_str() {
                Some("json") => {
                    // A document, or a request holding one as its `layout`.
                    let value: serde_json::Value = serde_json::from_str(&text).expect("JSON");
                    match value.get("layout") {
                        Some(layout) => (layout.clone(), value.get("fonts").cloned()),
                        None => (value, None),
                    }
                }
                Some("template") => {
                    let data = read(fixture["data"].as_str().expect("data")).expect("data");
                    let data = std::fs::read_to_string(data).expect("data");
                    let template = serde_json::from_str(&text).expect("JSON");
                    let data = serde_json::from_str(&data).expect("JSON");
                    (crate::template::expand_template(&template, &data).expect("expanded"), None)
                }
                _ => {
                    let compiled = compiled(&text);
                    (compiled.body["layout"].clone(), compiled.body.get("fonts").cloned())
                }
            };
            // The fixtures written to test floats, and one whose columns are floats, are the only
            // ones that hold one; the gate is for all the others.
            let floats = layout.to_string().contains("\"float\"");
            assert_eq!(floats, FLOATING.contains(&id), "{id} holds a float: {floats}");
            if floats {
                floating += 1;
                continue;
            }

            super::float::APPLIED.set(Some(Default::default()));
            let pdf = super::generate(Some(&layout), fonts.as_ref(), &limits);
            let applied = super::float::APPLIED.take().expect("recorded");

            pdf.unwrap_or_else(|error| panic!("{id}: {error}"));
            assert!(applied.calls > 0, "{id}");
            assert!(applied.changed.is_empty(), "{id}: nodes {:?}", applied.changed);
            checked += 1;
        }

        let fixtures = corpus["fixtures"].as_array().expect("fixtures");
        let all = fixtures.len();
        let in_repo = fixtures
            .iter()
            .filter(|fixture| {
                !fixture["path"].as_str().is_some_and(|path| path.starts_with("@build/"))
            })
            .count();
        let expected = if built.is_some() { all } else { in_repo };
        assert_eq!(floating, FLOATING.len(), "the fixtures with floats");
        assert_eq!(checked + floating, expected, "{checked} of {all} fixtures");
        eprintln!("taffy styles checked for {checked} of {all} fixtures ({floating} with floats)");
    }

    /// Floats of staggered heights side by side, and texts beside them: the bands of each text
    /// are found in one sweep over the floats, so twice the floats take about twice the work,
    /// not four times.
    #[test]
    fn the_bands_of_many_floats_take_work_in_proportion_to_them() {
        let work = |count: usize| {
            let floats = (0..count).map(|index| {
                let height = 20.0 + (index % 97) as f64 * 0.5 + index as f64 * 0.01;
                json!({ "type": "view", "properties": { "style": {
                    "float": "left", "width": 0.2, "height": height } }, "children": [] })
            });
            let texts = (0..10).map(|_| {
                json!({ "type": "text", "properties": {}, "children": ["Short words beside."] })
            });
            let layout = in_block_room(floats.chain(texts).collect());
            let before = super::float::BAND_STEPS.get();
            super::generate(Some(&layout), None, &LIMITS).expect("a PDF");
            super::float::BAND_STEPS.get() - before
        };
        let (single, double) = (work(500), work(1000));

        eprintln!("band steps: {single} for 500 floats, {double} for 1000");
        assert!(double * 10 < single * 25, "{single} steps for 500 floats, {double} for 1000");
    }

    /// The sweep finds the same bands, bit for bit, as looking at every float for each stretch
    /// between two edges did; and reading them from the first band that reaches a line, the same
    /// insets and edges as reading them all.
    #[test]
    fn bands_found_in_a_sweep_equal_those_found_stretch_by_stretch() {
        use super::float::{Band, Floated, Rect, bands, combine, insets, next_edge};
        use super::style::Float;

        fn stretch_by_stretch(floats: &[Floated], text: Rect) -> Vec<Band> {
            let bottom = if text.height.is_finite() { text.height } else { f32::INFINITY };
            let over: Vec<(Float, Rect)> = floats
                .iter()
                .map(|float| (float.side, Rect { top: float.rect.top - text.top, ..float.rect }))
                .filter(|(side, float)| {
                    *side != Float::None
                        && float.top + float.height > 0.01
                        && float.top < bottom - 0.01
                        && float.width > 0.0
                })
                .collect();
            let mut edges: Vec<f32> = over
                .iter()
                .flat_map(|(_, float)| [float.top.max(0.0), (float.top + float.height).min(bottom)])
                .collect();
            edges.sort_by(f32::total_cmp);
            edges.dedup();
            let mut found: Vec<Band> = Vec::new();
            for pair in edges.windows(2) {
                let (top, end) = (pair[0], pair[1]);
                let (mut left, mut right) = (0.0_f32, 0.0_f32);
                for (side, float) in over
                    .iter()
                    .filter(|(_, float)| float.top <= top && float.top + float.height >= end)
                {
                    if *side == Float::Left {
                        left = left.max(float.left + float.width - text.left);
                    } else {
                        right = right.max(text.left + text.width - float.left);
                    }
                }
                if left <= 0.0 && right <= 0.0 {
                    continue;
                }
                match found.last_mut() {
                    Some(last)
                        if last.bottom == top && last.left == left && last.right == right =>
                    {
                        last.bottom = end;
                    }
                    _ => found.push(Band { top, bottom: end, left, right }),
                }
            }
            found
        }

        let mut seed = 0x2545_f491_u32;
        let mut next = |range: f32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed % 10_000) as f32 / 10_000.0 * range
        };
        for round in 0..300 {
            let count = 1 + round % 40;
            let floats: Vec<Floated> = (0..count)
                .map(|_| Floated {
                    side: [Float::Left, Float::Right, Float::None][(next(3.0) as usize).min(2)],
                    rect: Rect {
                        left: next(400.0) - 50.0,
                        top: (next(60.0) as i32 * 5) as f32 - 40.0,
                        width: next(200.0),
                        height: (next(30.0) as i32 * 5) as f32,
                    },
                })
                .collect();
            let height = if round % 3 == 0 { f32::INFINITY } else { next(300.0) };
            let text = Rect { left: next(50.0), top: next(40.0), width: 300.0, height };
            let found = bands(&floats, text);
            assert_eq!(found, stretch_by_stretch(&floats, text), "round {round}");

            for _ in 0..20 {
                let (top, line) = (next(320.0) - 10.0, next(40.0));
                let expected = found
                    .iter()
                    .take_while(|band| band.top < top + line || band.top <= top)
                    .filter(|band| band.bottom > top)
                    .fold((0.0_f32, 0.0_f32), |(l, r), band| (l.max(band.left), r.max(band.right)));
                assert_eq!(insets(&found, top, line), expected, "round {round} at {top}");
                let edge = found
                    .iter()
                    .flat_map(|band| [band.top, band.bottom])
                    .filter(|edge| *edge > top)
                    .reduce(f32::min);
                assert_eq!(next_edge(&found, top), edge, "round {round} at {top}");
            }

            let other = bands(&floats[..count / 2], Rect { top: text.top + 7.0, ..text });
            let together = combine(&found, &other);
            let mut edges: Vec<f32> =
                found.iter().chain(&other).flat_map(|band| [band.top, band.bottom]).collect();
            edges.sort_by(f32::total_cmp);
            edges.dedup();
            let mut expected: Vec<Band> = Vec::new();
            for pair in edges.windows(2) {
                let (top, end) = (pair[0], pair[1]);
                let (left, right) = found
                    .iter()
                    .chain(&other)
                    .filter(|band| band.top <= top && band.bottom >= end)
                    .fold((0.0_f32, 0.0_f32), |(l, r), band| (l.max(band.left), r.max(band.right)));
                if left <= 0.0 && right <= 0.0 {
                    continue;
                }
                match expected.last_mut() {
                    Some(last)
                        if last.bottom == top && last.left == left && last.right == right =>
                    {
                        last.bottom = end;
                    }
                    _ => expected.push(Band { top, bottom: end, left, right }),
                }
            }
            assert_eq!(together, expected, "round {round}");
        }
    }

    /// A formatting context holds at most 1000 floats, counted through the plain blocks in it;
    /// one with more is refused where it is built, as a grid with too many items is. Floats in
    /// formatting contexts of their own count apart.
    #[test]
    fn a_formatting_context_holds_at_most_a_thousand_floats() {
        let float = || {
            json!({ "type": "view", "properties": { "style": {
                "float": "left", "width": 0.1, "height": 1 } }, "children": [] })
        };
        let floats = |count: usize| (0..count).map(|_| float()).collect::<Vec<_>>();
        let block = |id: &str, display: &str, count: usize| {
            holding(id, json!({ "display": display }), floats(count))
        };

        let layout = in_block_room(vec![block("a", "block", 600), block("b", "block", 401)]);
        let error = super::generate(Some(&layout), None, &LIMITS).expect_err("refused");
        assert!(error.contains("at most 1000 floats"), "{error}");
        let report = super::check_layout(Some(&layout), None, &LIMITS);
        let findings = report
            .get("findings")
            .or_else(|| report.get("diagnostics"))
            .and_then(serde_json::Value::as_array)
            .expect("diagnostics");
        assert!(
            findings.iter().any(|finding| finding["code"] == "invalid_document"
                && finding["message"].as_str().is_some_and(|m| m.contains("1000 floats"))),
            "{findings:#?}"
        );

        let layout = in_block_room(vec![block("a", "block", 600), block("b", "block", 400)]);
        super::generate(Some(&layout), None, &LIMITS).expect("1000 floats fit");
        // Three thousand floats, a thousand in each flow-root.
        let layout = in_block_room(vec![
            block("a", "flow-root", 1000),
            block("b", "flow-root", 1000),
            block("c", "flow-root", 1000),
        ]);
        super::generate(Some(&layout), None, &LIMITS).expect("a thousand in each context");
    }

    /// The fills (`rg`, as hex) and text objects (`BT`, as `text`) of `pdf`'s first page, in the
    /// order they are drawn, a run of text objects as one.
    fn paint_order(pdf: &[u8]) -> Vec<String> {
        let document = Document::load_mem(pdf).expect("a PDF");
        let content = document.get_page_content(document.get_pages()[&1]);
        let content = lopdf::content::Content::decode(&content).expect("operations");
        let mut order: Vec<String> = Vec::new();
        for operation in &content.operations {
            let entry = match operation.operator.as_str() {
                "rg" => operation
                    .operands
                    .iter()
                    .map(|operand| {
                        format!("{:02x}", (operand.as_float().unwrap_or(0.0) * 255.0).round() as u8)
                    })
                    .collect(),
                "BT" => "text".to_owned(),
                _ => continue,
            };
            if order.last() != Some(&entry) {
                order.push(entry);
            }
        }
        order
    }

    /// CSS 2 Appendix E: the backgrounds of the in-flow blocks of a formatting context are
    /// painted before its floats (step 4 before step 5), however deep the blocks are and wherever
    /// they are written; text keeps the order it was written in, in the content and in the tags.
    #[test]
    fn a_float_paints_over_the_backgrounds_of_the_blocks_beside_it() {
        let html = "<html lang='en'><title>Paint order</title><style>
                @page { size: 400pt 400pt; margin: 20pt } body { margin: 0 } p, h1 { margin: 0 }
             </style><h1>Paint order</h1>
             <div style='float:left; width:100pt; height:150pt; background:#ff0000'>Float words</div>
             <p style='background:#00ff00'>First paragraph beside the float.</p>
             <div style='background:#0000ff; padding:4pt'>
             <p style='background:#ffff00'>Nested paragraph.</p></div></html>";
        let colors = ["ff0000", "00ff00", "0000ff", "ffff00", "text"];

        for profile in ["standard", "pdf-ua-1"] {
            let request =
                json!({ "version": 1, "html": html, "pagination": "chromium", "profile": profile });
            let compiled = pressjet_html::compile(
                request.as_object().expect("request"),
                &crate::font_families(),
            )
            .expect("compiled");
            let pdf =
                super::generate(compiled.body.get("layout"), compiled.body.get("fonts"), &LIMITS)
                    .expect("a PDF");
            let mut order = paint_order(&pdf);
            order.retain(|entry| colors.contains(&entry.as_str()));
            order.dedup();
            // The blocks' backgrounds, in the order written, before the heading's text; then the
            // float, and the text of the float and of both paragraphs.
            assert_eq!(
                order,
                ["00ff00", "0000ff", "ffff00", "text", "ff0000", "text"],
                "{profile}"
            );

            let text = Document::load_mem(&pdf).expect("a PDF").extract_text(&[1]).expect("text");
            let at = |words: &str| text.find(words).unwrap_or_else(|| panic!("{words}: {text}"));
            assert!(
                at("Float words") < at("First paragraph") && at("First paragraph") < at("Nested"),
                "{profile}: {text}"
            );
        }
    }

    /// A blank page added to start a fragment on its side holds only the page's fixed children:
    /// whether it holds a float is counted from them, not from the page it was copied from.
    #[test]
    fn a_blank_page_holds_no_float_of_the_page_it_was_copied_from() {
        let layout = |side: &str| {
            let float = || {
                json!({ "type": "view", "properties": { "style": {
                "float": side, "width": 50, "height": 20 } }, "children": [] })
            };
            let header = holding(
                "head",
                json!({ "display": "block" }),
                vec![floated("mark", json!({ "display": "block", "marginTop": 20, "height": 10 }))],
            );
            let mut header = header;
            header["properties"]["fixed"] = json!(true);
            let chapter = json!({ "type": "view",
                "properties": { "break": true, "breakSide": "right", "style": { "display": "block" } },
                "children": [grid_text("three", json!({}), "Page three."), float()] });
            let page = json!({ "type": "page",
                "properties": { "size": "A4", "style": { "display": "block" } },
                "children": [header, float(), grid_text("one", json!({}), "Page one."), chapter] });
            json!({ "type": "document", "properties": {}, "children": [page] })
        };
        let boxes = |layout: &serde_json::Value| {
            let built = super::tree::build(Some(layout), &LIMITS, None).expect("a tree");
            let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
            assert_eq!(pages.len(), 3);
            let blank = &pages[1].node;
            let head = blank
                .children
                .iter()
                .find(|child| child.anchor.as_deref() == Some("head"))
                .expect("the header on the blank page");
            (head.frame.top, head.children[0].frame.top)
        };

        assert_eq!(boxes(&layout("left")), boxes(&layout("none")));
    }

    /// A running element that holds a float is copied into its margin box on every page: the
    /// margin box's formatting context holds that float, and the text beside it wraps it.
    #[test]
    fn a_running_element_s_float_is_wrapped_in_its_margin_box() {
        let margin = json!({ "type": "view",
            "properties": { "fixed": true, "runningContent": ["head", "first"],
                "style": { "position": "absolute", "top": 10, "left": 20, "width": 300,
                           "display": "block" } },
            "children": [] });
        let artwork = holding(
            "artwork",
            json!({ "display": "block" }),
            vec![
                floated("logo", json!({ "float": "left", "width": 50, "height": 20 })),
                grid_text("head", json!({}), &format!("{PARAGRAPH} {PARAGRAPH}")),
            ],
        );
        let running = json!({ "type": "view", "properties": { "runningName": "head" }, "children": [artwork] });
        let page = json!({ "type": "page",
            "properties": { "size": "A4", "style": { "display": "block" } },
            "children": [margin, running, grid_text("body", json!({}), "Body.")] });
        let layout = json!({ "type": "document", "properties": {}, "children": [page] });

        let built = super::tree::build(Some(&layout), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        fn widths(node: &super::tree::Node, found: &mut Vec<(f32, f32)>) {
            if node.anchor.as_deref() == Some("head") {
                found.extend(node.lines.iter().map(|line| (line.inset, line.width)));
            }
            for child in &node.children {
                widths(child, found);
            }
        }
        let mut found = Vec::new();
        widths(&pages[0].node, &mut found);

        // The lines beside the float go round it (as an inset from the text box's edge), and
        // those below it take the margin box's full width.
        assert!(found.first().is_some_and(|line| line.0 >= 50.0), "{found:?}");
        assert!(found.iter().any(|line| line.0 == 0.0 && line.1 > 255.0), "{found:?}");
    }

    /// A float's margins never collapse (CSS 2 §8.3.1): a float first in a block with a top
    /// margin, in a formatting context that holds floats, keeps its own margin inside the
    /// block's.
    #[test]
    fn a_float_s_margins_never_collapse() {
        let layout = in_block_room(vec![holding(
            "outer",
            json!({ "display": "block", "marginTop": 10 }),
            vec![
                floated(
                    "float",
                    json!({ "float": "left", "marginTop": 10, "width": 50, "height": 20 }),
                ),
                grid_text("text", json!({}), "Text beside the float."),
            ],
        )]);
        let boxes = room_boxes(&layout);

        assert!(near(boxes["outer"].0[1], 10.0), "{boxes:?}");
        assert!(near(boxes["float"].0[1], 20.0), "{boxes:?}");
        assert!(near(boxes["text"].0[1], 10.0), "{boxes:?}");
    }

    /// The compiler writes each element's own margins, and the engine collapses those of a block
    /// and its first child once beside a float, as Chromium does: not twice.
    #[test]
    fn compiled_margins_beside_a_float_collapse_once() {
        let html = "<style>@page { size: 400pt 400pt; margin: 0 } body { margin: 0 }</style>
             <div style='float:right; width:50pt; height:10pt'></div>
             <div style='margin-top:20pt'><p id='p' style='margin:20pt 0 0'>Text</p></div>
             <p id='after' style='margin:0'>After.</p>";
        let compiled = compiled(html);
        let boxes = grid_boxes(&compiled.body["layout"]);

        assert!(near(boxes["p"].0[1], 20.0), "{boxes:?}");
        assert!(boxes["after"].0[1] < 50.0, "{boxes:?}");
    }

    /// `children` in a view named `cols` with `columns` and `style` added, 500 points wide unless
    /// `style` sets a width, on an A4 page with 40 points of padding.
    fn in_columns(
        columns: serde_json::Value,
        style: serde_json::Value,
        children: Vec<serde_json::Value>,
    ) -> serde_json::Value {
        let mut style = style;
        if style.get("width").is_none() {
            style["width"] = json!(500);
        }
        let view = json!({ "type": "view",
            "properties": { "id": "cols", "columns": columns, "style": style },
            "children": children });
        let page = json!({ "type": "page",
            "properties": { "size": "A4", "style": { "padding": 40 } }, "children": [view] });
        json!({ "type": "document", "properties": {}, "children": [page] })
    }

    /// One part of a named node that a columns layout placed: its box from the top left of the
    /// columns' content box, and its number of lines.
    #[derive(Debug, Clone, Copy)]
    struct Part {
        left: f32,
        top: f32,
        height: f32,
        lines: usize,
    }

    /// What a columns layout placed on the first page.
    #[derive(Debug)]
    struct Placed {
        /// The height of the content box of the view named `cols`.
        height: f32,
        /// How many children the view holds after layout: one per column used.
        pieces: usize,
        /// Every part of each named node, in the order painted, by name.
        parts: Vec<(String, Part)>,
    }

    impl Placed {
        fn of(&self, id: &str) -> Vec<Part> {
            self.parts.iter().filter(|(name, _)| name == id).map(|(_, part)| *part).collect()
        }

        /// The column a part starts in, from its left edge, with columns `step` points apart.
        fn column(part: Part, step: f32) -> usize {
            (part.left / step).round() as usize
        }
    }

    fn placed(layout: &serde_json::Value) -> Placed {
        use crate::layout::tree::Node;

        fn walk(node: &Node, x: f32, y: f32, origin: &mut Option<(f32, f32)>, placed: &mut Placed) {
            let (left, top) = (x + node.frame.left, y + node.frame.top);
            let frame = &node.frame;
            if node.anchor.as_deref() == Some("cols") {
                let inset = |side: usize| frame.padding[side] + frame.border[side];
                *origin = Some((left + inset(3), top + inset(0)));
                placed.height = frame.height - inset(0) - inset(2);
                placed.pieces = node.children.len();
            } else if let (Some(id), Some((x, y))) = (&node.anchor, *origin) {
                let part = Part {
                    left: left - x,
                    top: top - y,
                    height: frame.height,
                    lines: node.lines.len(),
                };
                placed.parts.push((id.to_string(), part));
            }
            for child in &node.children {
                walk(child, left, top, origin, placed);
            }
        }

        let built = super::tree::build(Some(layout), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        let mut placed = Placed { height: 0.0, pieces: 0, parts: Vec::new() };
        walk(&pages[0].node, 0.0, 0.0, &mut None, &mut placed);
        placed
    }

    /// The height of one line of 10-point Helvetica, as the columns' texts are set.
    fn line_height() -> f32 {
        let placed = placed(&in_columns(
            json!({ "count": 1 }),
            json!({}),
            vec![grid_text("a", json!({}), "Line")],
        ));
        placed.of("a")[0].height
    }

    fn line(id: &str) -> serde_json::Value {
        grid_text(id, json!({}), &format!("Text {id}"))
    }

    /// The columns of the parts of each of `ids`, with three columns of 500 points 20 apart.
    fn columns_of(placed: &Placed, ids: &[&str], step: f32) -> Vec<Vec<usize>> {
        ids.iter()
            .map(|id| placed.of(id).into_iter().map(|part| Placed::column(part, step)).collect())
            .collect()
    }

    #[test]
    fn six_equal_paragraphs_in_three_columns_put_two_in_each() {
        let ids = ["a", "b", "c", "d", "e", "f"];
        let paragraphs = ids
            .iter()
            .map(|id| grid_text(id, json!({ "marginBottom": 6 }), &format!("Paragraph {id}")))
            .collect();
        let placed = placed(&in_columns(json!({ "count": 3, "gap": 20 }), json!({}), paragraphs));
        let step = (500.0 - 40.0) / 3.0 + 20.0;

        assert_eq!(
            columns_of(&placed, &ids, step),
            vec![vec![0], vec![0], vec![1], vec![1], vec![2], vec![2]],
            "{placed:?}"
        );
        assert_eq!(placed.pieces, 3, "{placed:?}");
        // Each column starts its first paragraph at its top.
        for id in ["a", "c", "e"] {
            assert!(near(placed.of(id)[0].top, 0.0), "{placed:?}");
        }
        // Two lines and the margin between them: the columns are no taller than that.
        assert!(near(placed.height, 2.0 * line_height() + 6.0), "{placed:?}");
    }

    #[test]
    fn balanced_columns_differ_by_less_than_a_line() {
        let text = format!("{PARAGRAPH} {PARAGRAPH} {PARAGRAPH} {PARAGRAPH}");
        let placed = placed(&in_columns(
            json!({ "count": 3, "gap": 20 }),
            json!({}),
            vec![grid_text("long", json!({}), &text)],
        ));
        let parts = placed.of("long");
        let line = line_height();

        assert_eq!(parts.len(), 3, "{placed:?}");
        let heights: Vec<f32> = parts.iter().map(|part| part.lines as f32 * line).collect();
        let tallest = heights.iter().copied().fold(0.0, f32::max);
        let share = heights.iter().sum::<f32>() / 3.0;
        // The columns are as tall as their tallest, which is less than a line above an even share
        // of the lines: no lower height holds them in three columns. The columns before the last
        // are filled to that height, so they differ by less than a line.
        assert!((placed.height - tallest).abs() < 0.5, "{placed:?} {heights:?}");
        assert!(tallest < share + line, "{heights:?}");
        assert!((heights[0] - heights[1]).abs() < line, "{heights:?}");
    }

    #[test]
    fn two_lines_in_three_columns_use_two() {
        let placed = placed(&in_columns(
            json!({ "count": 3, "gap": 20 }),
            json!({}),
            vec![line("a"), line("b")],
        ));
        let step = (500.0 - 40.0) / 3.0 + 20.0;

        assert_eq!(columns_of(&placed, &["a", "b"], step), vec![vec![0], vec![1]], "{placed:?}");
        assert_eq!(placed.pieces, 2, "{placed:?}");
        assert!(near(placed.height, line_height()), "{placed:?}");
    }

    #[test]
    fn an_unbreakable_block_sets_the_height_of_the_columns() {
        for keep in [json!({ "keepTogether": true }), json!({ "wrap": false })] {
            let mut block = json!({ "type": "view",
                "properties": { "id": "block", "style": { "height": 100 } }, "children": [] });
            for (key, value) in keep.as_object().expect("properties") {
                block["properties"][key] = value.clone();
            }
            let placed = placed(&in_columns(
                json!({ "count": 2, "gap": 20 }),
                json!({}),
                vec![block, line("a"), line("b"), line("c")],
            ));
            let step = (500.0 - 20.0) / 2.0 + 20.0;
            let parts = placed.of("block");

            assert_eq!(parts.len(), 1, "{keep} {placed:?}");
            assert!(near(parts[0].height, 100.0), "{keep} {placed:?}");
            assert!(near(placed.height, 100.0), "{keep} {placed:?}");
            assert_eq!(
                columns_of(&placed, &["a", "b", "c"], step),
                vec![vec![1], vec![1], vec![1]],
                "{keep} {placed:?}"
            );
        }
    }

    #[test]
    fn a_heading_with_keep_with_next_never_ends_a_column() {
        let heading = || {
            let mut heading = grid_text("heading", json!({}), "Heading");
            heading["properties"]["keepWithNext"] = json!(true);
            heading
        };
        let step = (500.0 - 20.0) / 2.0 + 20.0;
        let height = line_height();

        // Balanced: two lines a column would leave the heading at the foot of the first.
        let placed_balanced = placed(&in_columns(
            json!({ "count": 2, "gap": 20 }),
            json!({}),
            vec![line("a"), heading(), line("b"), line("c")],
        ));
        let columns = columns_of(&placed_balanced, &["a", "heading", "b", "c"], step);
        assert_eq!(columns[1], columns[2], "{placed_balanced:?}");

        // Filled: the first column has room for three lines, the heading would be the third.
        let filled = placed(&in_columns(
            json!({ "count": 2, "gap": 20, "fill": "auto" }),
            json!({ "height": 3.0 * height + 1.0 }),
            vec![line("a"), line("b"), heading(), line("c"), line("d")],
        ));
        assert_eq!(
            columns_of(&filled, &["a", "b", "heading", "c", "d"], step),
            vec![vec![0], vec![0], vec![1], vec![1], vec![1]],
            "{filled:?}"
        );
    }

    #[test]
    fn orphans_and_widows_hold_between_columns() {
        let text = format!("{PARAGRAPH} {PARAGRAPH} {PARAGRAPH}");
        let paragraph = grid_text("p", json!({ "orphans": 3, "widows": 3 }), &text);
        // The paragraph's lines at the width of one of two columns.
        let whole = placed(&in_columns(
            json!({ "count": 1 }),
            json!({ "width": 240 }),
            vec![grid_text("p", json!({}), &text)],
        ))
        .of("p")[0]
            .lines;
        let placed = placed(&in_columns(
            json!({ "count": 2, "gap": 20 }),
            json!({}),
            vec![line("a"), line("b"), line("c"), paragraph],
        ));
        let parts = placed.of("p");

        assert!(whole >= 6, "a paragraph of {whole} lines");
        assert_eq!(parts.len(), 2, "{placed:?}");
        assert!(parts[0].lines >= 3 && parts[1].lines >= 3, "{placed:?}");
        assert_eq!(parts[0].lines + parts[1].lines, whole, "{placed:?}");
    }

    #[test]
    fn fill_auto_fills_the_first_column_first() {
        let ids = ["a", "b", "c", "d"];
        let filled = placed(&in_columns(
            json!({ "count": 3, "gap": 20, "fill": "auto" }),
            json!({ "height": 100 }),
            ids.iter().map(|id| line(id)).collect(),
        ));
        let step = (500.0 - 40.0) / 3.0 + 20.0;

        assert_eq!(columns_of(&filled, &ids, step), vec![vec![0]; 4], "{filled:?}");
        assert_eq!(filled.pieces, 1, "{filled:?}");
        assert!(near(filled.height, 100.0), "{filled:?}");

        // Balanced in the same height, the lines share the columns.
        let balanced = placed(&in_columns(
            json!({ "count": 3, "gap": 20 }),
            json!({ "height": 100 }),
            ids.iter().map(|id| line(id)).collect(),
        ));
        assert_eq!(balanced.pieces, 2, "{balanced:?}");
    }

    #[test]
    fn columns_with_nothing_in_them_or_too_little_room_still_lay_out() {
        let empty = placed(&in_columns(json!({ "count": 3 }), json!({}), vec![]));
        assert_eq!((empty.pieces, empty.height), (0, 0.0), "{empty:?}");

        // Columns lower than a line: each takes a line and overflows, and no line is lost.
        let ids = ["a", "b", "c"];
        let low = placed(&in_columns(
            json!({ "count": 2, "gap": 20, "fill": "auto" }),
            json!({ "height": 5 }),
            ids.iter().map(|id| line(id)).collect(),
        ));
        let step = (500.0 - 20.0) / 2.0 + 20.0;
        assert_eq!(columns_of(&low, &ids, step), vec![vec![0], vec![1], vec![2]], "{low:?}");
        for id in ids {
            assert_eq!(low.of(id)[0].lines, 1, "{low:?}");
        }
    }

    /// A table: a header row repeated on every page (`fixed`), `rows` rows and a footer row
    /// repeated at its foot (`repeatAtFoot`).
    fn table_in_columns(rows: usize) -> Vec<serde_json::Value> {
        let row = |id: String, properties: serde_json::Value| {
            let mut properties = properties;
            properties["style"] = json!({ "flexDirection": "row" });
            json!({ "type": "view", "properties": properties,
                "children": [grid_text(&id, json!({}), &format!("Cell {id}"))] })
        };
        let mut children = vec![row("head".into(), json!({ "fixed": true }))];
        children.extend((0..rows).map(|index| row(format!("r{index}"), json!({}))));
        children.push(row("foot".into(), json!({ "repeatAtFoot": true })));
        vec![json!({ "type": "view", "properties": {}, "children": children })]
    }

    #[test]
    fn a_table_cut_between_columns_repeats_its_header_and_footer_in_each() {
        let rows = 12;
        let placed = placed(&in_columns(
            json!({ "count": 2, "gap": 20 }),
            json!({}),
            table_in_columns(rows),
        ));
        let step = (500.0 - 20.0) / 2.0 + 20.0;
        let head = placed.of("head");
        let foot = placed.of("foot");

        assert_eq!(placed.pieces, 2, "{placed:?}");
        assert_eq!((head.len(), foot.len()), (2, 2), "{placed:?}");
        for column in 0..2 {
            let in_column = |part: &Part| Placed::column(*part, step) == column;
            let head = head.iter().find(|part| in_column(part)).expect("a header in each column");
            let foot = foot.iter().find(|part| in_column(part)).expect("a footer in each column");
            let rows: Vec<Part> = (0..rows)
                .flat_map(|index| placed.of(&format!("r{index}")))
                .filter(|part| in_column(part))
                .collect();
            let last = rows.iter().map(|part| part.top + part.height).fold(0.0, f32::max);

            // The header starts the column, the rows come under it, and the footer under the
            // last of them, inside the columns.
            assert!(near(head.top, 0.0), "column {column}: {placed:?}");
            assert!(!rows.is_empty(), "column {column}: {placed:?}");
            assert!(rows.iter().all(|row| row.top >= head.top + head.height - 0.01), "{placed:?}");
            assert!(near(foot.top, last), "column {column}: {placed:?}");
            assert!(foot.top + foot.height <= placed.height + 0.01, "column {column}: {placed:?}");
        }
    }

    #[test]
    fn what_follows_a_table_cut_between_columns_comes_under_its_last_row() {
        let step = (500.0 - 20.0) / 2.0 + 20.0;
        let rows = 12;
        // The table alone in the flow, and one level deeper, inside a wrapper.
        for wrapped in [false, true] {
            let mut flow = table_in_columns(rows);
            if wrapped {
                flow = vec![json!({ "type": "view", "properties": {}, "children": flow })];
            }
            flow.push(line("after"));
            let placed = placed(&in_columns(json!({ "count": 2, "gap": 20 }), json!({}), flow));
            let after = placed.of("after");
            let column = Placed::column(after[0], step);
            let bottom = (0..rows)
                .flat_map(|index| placed.of(&format!("r{index}")))
                .chain(placed.of("foot"))
                .filter(|part| Placed::column(*part, step) == column)
                .map(|part| part.top + part.height)
                .fold(0.0, f32::max);

            assert_eq!(after.len(), 1, "wrapped {wrapped}: {placed:?}");
            assert!(after[0].top >= bottom - 0.01, "wrapped {wrapped}: {placed:?}");
            assert!(
                after[0].top + after[0].height <= placed.height + 0.01,
                "wrapped {wrapped}: {placed:?}"
            );
        }
    }

    #[test]
    fn a_grid_row_torn_between_columns_keeps_its_items_in_place() {
        let text = format!("{PARAGRAPH} {PARAGRAPH} {PARAGRAPH}");
        // A short item stretched to its row is cut after its line; one at the row's start
        // stays whole, and a place holder keeps its place in the rest of the grid.
        for short in [json!({}), json!({ "alignSelf": "flex-start" })] {
            let grid = json!({ "type": "view",
                "properties": { "style": { "display": "grid", "gridTemplateColumns": ["60pt", "1fr"] } },
                "children": [grid_text("short", short.clone(), "Short"), grid_text("tall", json!({ "paddingTop": 5 }), &text)] });
            let placed = placed(&in_columns(
                json!({ "count": 2, "gap": 20 }),
                json!({}),
                vec![grid, line("after")],
            ));
            let step = (500.0 - 20.0) / 2.0 + 20.0;
            let tall = placed.of("tall");
            let after = placed.of("after");

            assert_eq!(tall.len(), 2, "{short} {placed:?}");
            assert_eq!(Placed::column(tall[1], step), 1, "{short} {placed:?}");
            // The rest of the tall item starts at the top of the second column, and what
            // follows the grid comes under it.
            assert!(near(tall[1].top, 0.0), "{short} {placed:?}");
            // It holds its lines only: its top padding stayed in the first column.
            let lines = tall[1].lines as f32 * line_height();
            assert!(near(tall[1].height, lines), "{short} {placed:?}");
            assert_eq!(Placed::column(after[0], step), 1, "{short} {placed:?}");
            assert!(after[0].top >= tall[1].top + tall[1].height - 0.01, "{short} {placed:?}");
        }
    }

    #[test]
    fn a_nested_unbreakable_block_sets_the_height_of_the_columns() {
        for keep in [json!({ "keepTogether": true }), json!({ "wrap": false })] {
            let mut block = json!({ "type": "view",
                "properties": { "id": "block", "style": { "height": 100 } }, "children": [] });
            for (key, value) in keep.as_object().expect("properties") {
                block["properties"][key] = value.clone();
            }
            let wrapper = json!({ "type": "view", "properties": {},
                "children": [line("a"), block, line("b")] });
            let placed = placed(&in_columns(
                json!({ "count": 2, "gap": 20 }),
                json!({}),
                vec![wrapper, line("c"), line("d")],
            ));
            let parts = placed.of("block");

            assert_eq!(parts.len(), 1, "{keep} {placed:?}");
            // The block is whole, and inside the columns.
            assert!(near(parts[0].height, 100.0), "{keep} {placed:?}");
            assert!(parts[0].top + 100.0 <= placed.height + 0.01, "{keep} {placed:?}");
        }
    }

    #[test]
    fn a_float_in_columns_never_overlaps_the_lines_after_a_column_cut() {
        use crate::layout::tree::Node;

        /// The boxes of the floats and of every line, from the top left of the columns.
        fn walk(
            node: &Node,
            x: f32,
            y: f32,
            inside: bool,
            boxes: &mut (Vec<[f32; 4]>, Vec<[f32; 4]>),
        ) {
            let (left, top) = (x + node.frame.left, y + node.frame.top);
            let inside = inside || node.anchor.as_deref() == Some("cols");
            if inside && node.anchor.as_deref() == Some("float") {
                boxes.0.push([left, top, node.frame.width, node.frame.height]);
            }
            if inside {
                let frame = &node.frame;
                let (inner_left, inner_top) = (
                    left + frame.padding[3] + frame.border[3],
                    top + frame.padding[0] + frame.border[0],
                );
                for line in node.lines.iter() {
                    boxes.1.push([
                        inner_left + line.x,
                        inner_top + line.y,
                        line.width,
                        line.height,
                    ]);
                }
            }
            for child in &node.children {
                walk(child, left, top, inside, boxes);
            }
        }

        let float = json!({ "type": "view", "properties": { "id": "float",
            "style": { "float": "left", "width": 80, "height": 60 } }, "children": [] });
        let text = format!("{PARAGRAPH} {PARAGRAPH} {PARAGRAPH} {PARAGRAPH}");
        let layout = in_columns(
            json!({ "count": 2, "gap": 20 }),
            json!({}),
            vec![line("a"), line("b"), float, grid_text("text", json!({}), &text)],
        );
        let built = super::tree::build(Some(&layout), &LIMITS, None).expect("a tree");
        let pages = super::lay_out(built.pages, &LIMITS).expect("pages").pages;
        let mut boxes = (Vec::new(), Vec::new());
        walk(&pages[0].node, 0.0, 0.0, false, &mut boxes);
        let (floats, lines) = boxes;
        let overlaps = |a: &[f32; 4], b: &[f32; 4]| {
            a[0] < b[0] + b[2] - 0.01
                && b[0] < a[0] + a[2] - 0.01
                && a[1] < b[1] + b[3] - 0.01
                && b[1] < a[1] + a[3] - 0.01
        };

        assert_eq!(floats.len(), 1, "{floats:?}");
        assert!(lines.len() > 6, "{lines:?}");
        for line in &lines {
            assert!(!overlaps(&floats[0], line), "a line {line:?} over the float {floats:?}");
        }
    }

    #[test]
    fn the_structure_of_columns_reads_down_then_across() {
        use lopdf::Dictionary;

        /// The marked-content ids of every element, depth first, in structure order, and the
        /// number of ids of each paragraph.
        fn visit(
            document: &Document,
            object: &Object,
            ids: &mut Vec<i64>,
            paragraphs: &mut Vec<usize>,
        ) {
            let object = match object {
                Object::Reference(id) => document.get_object(*id).expect("an element"),
                other => other,
            };
            match object {
                Object::Integer(id) => ids.push(*id),
                Object::Array(items) => {
                    for item in items {
                        visit(document, item, ids, paragraphs);
                    }
                }
                Object::Dictionary(element) => element_of(document, element, ids, paragraphs),
                _ => {}
            }
        }

        fn element_of(
            document: &Document,
            element: &Dictionary,
            ids: &mut Vec<i64>,
            paragraphs: &mut Vec<usize>,
        ) {
            if let Ok(id) = element.get(b"MCID").and_then(Object::as_i64) {
                ids.push(id);
                return;
            }
            let before = ids.len();
            if let Ok(kids) = element.get(b"K") {
                visit(document, kids, ids, paragraphs);
            }
            if element.get(b"S").and_then(Object::as_name).ok() == Some(b"P".as_slice()) {
                paragraphs.push(ids.len() - before);
            }
        }

        let words = ["Alpha", "Bravo", "Charlie", "Delta", "Echo"];
        let mut children: Vec<serde_json::Value> =
            words.iter().map(|word| grid_text(word, json!({}), word)).collect();
        children.insert(
            2,
            grid_text("long", json!({}), &format!("{PARAGRAPH} {PARAGRAPH} {PARAGRAPH}")),
        );
        let mut layout = in_columns(json!({ "count": 3, "gap": 20 }), json!({}), children);
        layout["properties"] =
            json!({ "title": "Columns", "lang": "en", "conformance": "pdf-ua-1" });
        let heading = json!({ "type": "text", "properties": { "role": "heading", "level": 1 },
            "children": ["Columns"] });
        layout["children"][0]["children"].as_array_mut().expect("a page").insert(0, heading);
        let placed = placed(&layout);
        assert!(placed.of("long").len() >= 2, "the paragraph is cut between columns: {placed:?}");

        let pdf = super::generate(Some(&layout), None, &LIMITS).expect("a PDF");
        let document = Document::load_mem(&pdf).expect("a PDF");
        let root = document
            .catalog()
            .and_then(|catalog| catalog.get_deref(b"StructTreeRoot", &document))
            .and_then(Object::as_dict)
            .expect("a structure tree")
            .clone();
        let (mut ids, mut paragraphs) = (Vec::new(), Vec::new());
        visit(&document, root.get(b"K").expect("kids"), &mut ids, &mut paragraphs);

        // Every paragraph is one element, the cut one holding a part in each of its columns,
        // and the structure follows the content: down each column, then across.
        assert_eq!(paragraphs.len(), 6, "{paragraphs:?}");
        assert!(paragraphs[2] >= 2, "{paragraphs:?}");
        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]), "{ids:?}");
        let text = document.extract_text(&[1]).expect("text");
        let at: Vec<usize> =
            words.iter().map(|word| text.find(word).expect("every word")).collect();
        assert!(at.windows(2).all(|pair| pair[0] < pair[1]), "{text}");
    }

    /// The number of paths filled on the first page of `pdf`.
    fn filled_paths(pdf: &[u8]) -> usize {
        let pdf = Document::load_mem(pdf).expect("a PDF");
        let content = pdf.get_page_content(pdf.get_pages()[&1]);
        let operations = lopdf::content::Content::decode(&content).expect("content").operations;
        operations
            .iter()
            .filter(|op| matches!(op.operator.as_str(), "f" | "f*" | "B" | "S"))
            .count()
    }

    #[test]
    fn a_rule_is_drawn_between_columns_that_hold_content() {
        let rules = |count: usize, rule: &str| {
            let ids = ["a", "b", "c"];
            let layout = in_columns(
                json!({ "count": 3, "gap": 20, "rule": rule }),
                json!({}),
                ids.iter().take(count).map(|id| line(id)).collect(),
            );
            filled_paths(&super::generate(Some(&layout), None, &LIMITS).expect("a PDF"))
        };

        // Two lines use two of the three columns: one rule between them, none after the second.
        assert_eq!(rules(2, "2pt solid #ff0000"), 1);
        assert_eq!(rules(3, "2pt solid #ff0000"), 2);
        assert_eq!(rules(3, "2pt dashed #ff0000"), 2);
        assert_eq!(rules(1, "2pt solid #ff0000"), 0);
        assert_eq!(rules(3, "2pt none #ff0000"), 0);
    }

    #[test]
    fn the_text_of_columns_reads_down_then_across() {
        let words = ["Alpha", "Bravo", "Charlie", "Delta", "Echo", "Foxtrot"];
        let layout = in_columns(
            json!({ "count": 3, "gap": 20 }),
            json!({}),
            words.iter().map(|word| grid_text(word, json!({}), word)).collect(),
        );
        let pdf = super::generate(Some(&layout), None, &LIMITS).expect("a PDF");
        let text = Document::load_mem(&pdf).expect("a PDF").extract_text(&[1]).expect("text");
        let at: Vec<usize> =
            words.iter().map(|word| text.find(word).expect("every word")).collect();

        assert!(at.windows(2).all(|pair| pair[0] < pair[1]), "{text}");
        // And the columns are really side by side.
        let placed = placed(&layout);
        assert_eq!(placed.pieces, 3, "{placed:?}");
    }
}
