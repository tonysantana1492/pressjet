use lopdf::{Dictionary, Document, Object, Stream, dictionary};
use serde_json::json;

use super::*;

fn fixture(commands: &[u8], rotation: i32, unit: f64) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let parent = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica"
    });
    let image = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => 2, "Height" => 2,
            "BitsPerComponent" => 8, "ColorSpace" => "DeviceRGB"
        },
        [25, 125, 250].repeat(4),
    ));
    let contents = doc.add_object(Stream::new(dictionary! {}, commands.to_vec()));
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => parent, "Contents" => contents,
        "MediaBox" => vec![0.into(), 0.into(), 260.into(), 200.into()],
        "CropBox" => vec![10.into(), 12.into(), 250.25.into(), 191.25.into()],
        "Rotate" => rotation, "UserUnit" => unit,
        "Resources" => dictionary! {
            "Font" => dictionary! { "F1" => font },
            "XObject" => dictionary! { "Im" => image }
        }
    });
    doc.set_object(
        parent,
        dictionary! { "Type" => "Pages", "Kids" => vec![Object::Reference(page)], "Count" => 1 },
    );
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => parent });
    let metadata =
        doc.add_object(dictionary! { "Title" => Object::string_literal("ORIGINAL-INFO") });
    doc.trailer.set("Root", root);
    doc.trailer.set("Info", metadata);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

fn request(selectors: Value) -> Value {
    json!({ "version": 1, "selectors": selectors })
}

struct Frame {
    width: usize,
    data: Vec<u8>,
}

impl Frame {
    fn open(bytes: &[u8]) -> Self {
        let pdf = Document::load_mem(bytes).unwrap();
        let stream = pdf
            .objects
            .values()
            .find_map(|object| {
                let stream = object.as_stream().ok()?;
                (stream.dict.get(b"Subtype").ok()?.as_name().ok()? == b"Image").then_some(stream)
            })
            .unwrap();
        let width = stream.dict.get(b"Width").unwrap().as_i64().unwrap() as usize;
        Self { width, data: stream.get_plain_content().unwrap() }
    }

    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        self.data[(y * self.width + x) * 3..][..3].try_into().unwrap()
    }

    fn contains_nonwhite(&self, area: RedactionRegion) -> bool {
        let left = (area.x * SCALE).floor() as usize;
        let right = ((area.x + area.width) * SCALE).ceil() as usize;
        let top = (area.y * SCALE).floor() as usize;
        let bottom = ((area.y + area.height) * SCALE).ceil() as usize;
        (top..bottom).any(|y| (left..right).any(|x| self.at(x, y) != [255; 3]))
    }
}

#[test]
fn text_and_regex_follow_actual_ink_over_show_operations_and_rotations() {
    let commands = b"BT /F1 18 Tf 35 150 Td (ID-) Tj [(834) 0 (5)] TJ 0 -22 Td (Alpha) Tj 0 -22 Td (Beta) Tj 0 -22 Td (Keep) Tj ET";
    let limits = Limits::default();
    for rotation in [0, 90, 180, 270] {
        let original = fixture(commands, rotation, 1.25);
        let selectors = request(json!([
            {"type":"regex", "pattern":r"ID-[0-9]{4}"},
            {"type":"text", "text":"Alpha Beta"}
        ]));
        let plan = plan_redaction(&original, &selectors, &limits).unwrap();
        assert!(plan.review().is_empty(), "{rotation}: {:?}", plan.review());
        assert!(
            plan.unmatched_selectors().is_empty(),
            "{rotation}: {:?}",
            plan.unmatched_selectors()
        );
        assert_eq!(plan.regions().len(), 3, "rotation {rotation}");
        let metadata = json!({"version":1, "selectors":[], "scrubMetadata":true});
        let unmasked = plan_redaction(&original, &metadata, &limits).unwrap();
        let unmasked = Frame::open(&apply_redaction(&original, &unmasked, &limits).unwrap());
        let masked = apply_redaction(&original, &plan, &limits).unwrap();
        let masked_frame = Frame::open(&masked);
        for region in plan.regions() {
            assert!(unmasked.contains_nonwhite(*region), "{rotation}: {region:?}");
            let x = ((region.x + region.width / 2.0) * SCALE).floor() as usize;
            let y = ((region.y + region.height / 2.0) * SCALE).floor() as usize;
            assert_eq!(masked_frame.at(x, y), [0; 3]);
        }
        let decoded = Document::load_mem(&masked).unwrap();
        assert!(!decoded.trailer.has(b"Info"));
        assert!(!decoded.trailer.has(b"Prev"));
        assert!(!masked.windows(b"ID-8345".len()).any(|bytes| bytes == b"ID-8345"));
    }
}

#[test]
fn reused_image_is_removed_only_at_the_selected_occurrence() {
    let commands = b"q 40 0 0 30 35 110 cm /Im Do Q q 40 0 0 30 145 110 cm /Im Do Q BT /F1 18 Tf 35 75 Td (Secret) Tj ET";
    let pdf = fixture(commands, 0, 1.0);
    let limits = Limits::default();
    let selected = request(json!([{"type":"image","page":1,"occurrence":2}]));
    let plan = plan_redaction(&pdf, &selected, &limits).unwrap();
    assert_eq!(plan.regions().len(), 1);
    let output = Frame::open(&apply_redaction(&pdf, &plan, &limits).unwrap());
    assert_eq!(output.at(80, 130), [25, 125, 250]);
    assert_eq!(output.at(300, 130), [0; 3]);
    let text = request(json!([{"type":"text","text":"Secret"}]));
    let plan = plan_redaction(&pdf, &text, &limits).unwrap();
    assert!(
        plan.review().iter().any(|entry| entry.reason == RedactionReviewReason::RasterTextPossible)
    );
    assert!(preview_redaction(&pdf, &plan, &limits).is_ok());
    assert_eq!(apply_redaction(&pdf, &plan, &limits), Err(RedactionError::ReviewRequired));
    let mut text = text;
    text["reviewedPages"] = json!([1]);
    let plan = plan_redaction(&pdf, &text, &limits).unwrap();
    assert!(apply_redaction(&pdf, &plan, &limits).is_ok());
}

#[test]
fn preview_and_application_require_the_original_and_a_valid_plan() {
    let pdf = fixture(b"BT /F1 18 Tf 35 150 Td (Secret) Tj ET", 0, 1.0);
    let limits = Limits::default();
    let selectors = request(
        json!([{"type":"rectangle","page":1,"x":20.125,"y":25.7250325547,"width":105.125,"height":30.2}]),
    );
    let plan = plan_redaction(&pdf, &selectors, &limits).unwrap();
    let json = serde_json::to_value(&plan).unwrap();
    let valid: RedactionPlan = serde_json::from_value(json.clone()).unwrap();
    let preview = preview_redaction(&pdf, &valid, &limits).unwrap();
    let output = apply_redaction(&pdf, &valid, &limits).unwrap();
    let decoded = Document::load_mem(&preview).unwrap();
    assert_eq!(decoded.extract_text(&[1]).unwrap().trim(), "REDACTION PREVIEW");
    assert_eq!(Frame::open(&preview).data, Frame::open(&output).data);
    let mut altered = pdf.clone();
    altered.push(b' ');
    assert_eq!(preview_redaction(&altered, &valid, &limits), Err(RedactionError::SourceChanged));
    assert_eq!(apply_redaction(&altered, &valid, &limits), Err(RedactionError::SourceChanged));
    let mut tampered = json;
    tampered["details"]["regions"][0]["width"] = json!(1);
    let invalid = serde_json::from_value(tampered).unwrap();
    assert_eq!(apply_redaction(&pdf, &invalid, &limits), Err(RedactionError::InvalidPlan));
    let missing = request(json!([{"type":"text","text":"does not exist"}]));
    let missing = plan_redaction(&pdf, &missing, &limits).unwrap();
    assert_eq!(missing.unmatched_selectors(), &[1]);
    assert_eq!(apply_redaction(&pdf, &missing, &limits), Err(RedactionError::NoMatches));
    for pattern in ["a*", "(", r"(a)\1", r"\b"] {
        let invalid = request(json!([{"type":"regex","pattern":pattern}]));
        assert!(matches!(
            plan_redaction(&pdf, &invalid, &limits),
            Err(RedactionError::InvalidPattern)
        ));
    }
}

#[test]
fn whole_page_covers_fractional_crop_and_is_subject_to_the_pixel_limit() {
    let pdf = fixture(b"0.1 0.2 0.3 rg 0 0 260 200 re f", 90, 1.25);
    let mut limits = Limits::default();
    let selected = request(json!([{"type":"page","page":1}]));
    let plan = plan_redaction(&pdf, &selected, &limits).unwrap();
    let output = Frame::open(&apply_redaction(&pdf, &plan, &limits).unwrap());
    assert!(output.data.iter().all(|byte| *byte == 0));
    limits.maximum_pixels = 50;
    assert!(matches!(plan_redaction(&pdf, &selected, &limits), Err(RedactionError::LimitExceeded)));
    assert_eq!(apply_redaction(&pdf, &plan, &limits), Err(RedactionError::LimitExceeded));
}

#[test]
fn signature_in_a_former_revision_is_still_protected() {
    let bytes = fixture(b"", 0, 1.0);
    let mut signed = Document::load_mem(&bytes).unwrap();
    let signature = signed.add_object(dictionary! {
        "Type" => "Sig", "ByteRange" => vec![0.into(), 10.into(), 20.into(), 30.into()]
    });
    let catalog = signed.trailer.get(b"Root").unwrap().as_reference().unwrap();
    signed.get_dictionary_mut(catalog).unwrap().set("Perms", dictionary! {"DocMDP" => signature});
    let mut bytes = Vec::new();
    signed.save_to(&mut bytes).unwrap();
    let limits = Limits::default();
    let selectors = request(json!([{"type":"page","page":1}]));
    assert!(matches!(
        plan_redaction(&bytes, &selectors, &limits),
        Err(RedactionError::ProtectedPdf)
    ));

    let signed = Document::load_mem(&bytes).unwrap();
    let mut incremental = lopdf::IncrementalDocument::create_from(bytes, signed);
    let mut updated_catalog =
        incremental.get_prev_documents().get_dictionary(catalog).unwrap().clone();
    updated_catalog.remove(b"Perms");
    incremental.new_document.set_object(catalog, updated_catalog);
    incremental.new_document.set_object(signature, dictionary! {});
    let mut changed = Vec::new();
    incremental.save_to(&mut changed).unwrap();
    let newest = Document::load_mem(&changed).unwrap();
    assert_eq!(newest.revision_count(), 2);
    assert!(!crate::pdf_signature::protected_by_signature(&newest));
    assert!(matches!(
        plan_redaction(&changed, &selectors, &limits),
        Err(RedactionError::ProtectedPdf)
    ));
}

/// A PDF whose pages share the Helvetica and image resources of `fixture`.
fn document(pages: &[&[u8]]) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let parent = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica"
    });
    let kids = pages
        .iter()
        .map(|commands| {
            let contents = doc.add_object(Stream::new(dictionary! {}, commands.to_vec()));
            Object::Reference(doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => parent, "Contents" => contents,
                "MediaBox" => vec![0.into(), 0.into(), 300.into(), 220.into()],
                "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } }
            }))
        })
        .collect::<Vec<_>>();
    let count = kids.len() as i64;
    doc.set_object(parent, dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count });
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => parent });
    doc.trailer.set("Root", root);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

/// Draws text as filled glyph outlines, one path per glyph, the way text converted to curves is.
fn outlined(text: &str, size: f32, x: f32, y: f32) -> Vec<u8> {
    use skrifa::instance::{LocationRef, Size};
    use skrifa::outline::{DrawSettings, OutlinePen};
    use skrifa::{FontRef, MetadataProvider};

    struct Pen<'a>(&'a mut String, f32, f32);
    impl OutlinePen for Pen<'_> {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0.push_str(&format!("{} {} m ", x + self.1, y + self.2));
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.push_str(&format!("{} {} l ", x + self.1, y + self.2));
        }
        fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
            self.0.push_str(&format!(
                "{} {} {} {} {} {} c ",
                cx + self.1,
                cy + self.2,
                cx + self.1,
                cy + self.2,
                x + self.1,
                y + self.2
            ));
        }
        fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
            let (dx, dy) = (self.1, self.2);
            self.0.push_str(&format!(
                "{} {} {} {} {} {} c ",
                ax + dx,
                ay + dy,
                bx + dx,
                by + dy,
                x + dx,
                y + dy
            ));
        }
        fn close(&mut self) {
            self.0.push_str("h ");
        }
    }

    let font = FontRef::new(include_bytes!("../../fonts/LiberationSans-Regular.ttf")).unwrap();
    let (scale, location) = (Size::new(size), LocationRef::default());
    let (glyphs, metrics) = (font.outline_glyphs(), font.glyph_metrics(scale, location));
    let mut commands = String::from("0 0 0 rg ");
    let mut pen = x;
    for character in text.chars() {
        let id = font.charmap().map(character).unwrap();
        glyphs
            .get(id)
            .unwrap()
            .draw(DrawSettings::unhinted(scale, location), &mut Pen(&mut commands, pen, y))
            .unwrap();
        commands.push_str("f\n");
        pen += metrics.advance_width(id).unwrap();
    }
    commands.into_bytes()
}

/// A paragraph of outlined text, about 330 glyphs in nine lines.
fn outlined_paragraph() -> Vec<u8> {
    let line = "Account holder agrees to the terms";
    (0..9).flat_map(|row| outlined(line, 8.0, 20.0, 190.0 - 11.0 * row as f32)).collect()
}

fn reasons(plan: &RedactionPlan, page: usize) -> Vec<RedactionReviewReason> {
    plan.review().iter().filter(|entry| entry.page == page).map(|entry| entry.reason).collect()
}

#[test]
fn outlined_text_on_an_unmatched_page_requires_review() {
    let searchable: &[u8] = b"BT /F1 12 Tf 30 180 Td (SECRET-8492) Tj ET";
    let short = [
        b"BT /F1 12 Tf 30 30 Td (Reference copy) Tj ET\n".as_slice(),
        &outlined("SECRET-8492", 12.0, 30.0, 180.0),
    ]
    .concat();
    let paragraph =
        [b"BT /F1 12 Tf 30 30 Td (Keep) Tj ET\n".as_slice(), &outlined_paragraph()].concat();
    let pdf = document(&[searchable, short.as_slice(), paragraph.as_slice()]);
    let limits = Limits::default();

    // Search finds the string on page 1 only; the outlined copies need a person to look.
    let everywhere = request(json!([{"type":"text","text":"SECRET-8492"}]));
    let plan = plan_redaction(&pdf, &everywhere, &limits).unwrap();
    assert!(plan.unmatched_selectors().is_empty());
    assert_eq!(plan.regions().len(), 1);
    assert!(reasons(&plan, 1).is_empty(), "{:?}", plan.review());
    assert_eq!(reasons(&plan, 2), [RedactionReviewReason::VectorTextPossible]);
    assert_eq!(reasons(&plan, 3), [RedactionReviewReason::VectorTextPossible]);
    assert_eq!(apply_redaction(&pdf, &plan, &limits), Err(RedactionError::ReviewRequired));
    let mut reviewed = everywhere.clone();
    reviewed["reviewedPages"] = json!([2, 3]);
    let plan = plan_redaction(&pdf, &reviewed, &limits).unwrap();
    assert!(apply_redaction(&pdf, &plan, &limits).is_ok());

    // A page of outlined text is flagged even where its own selector matched.
    let matched = request(json!([{"type":"text","text":"Keep","page":3}]));
    let plan = plan_redaction(&pdf, &matched, &limits).unwrap();
    assert_eq!(reasons(&plan, 3), [RedactionReviewReason::VectorTextPossible]);
}

/// An invoice page with a table, a bar chart, a barcode, a 2D code and a logo with a word mark.
fn ordinary_artwork() -> Vec<u8> {
    let mut page = String::from("BT /F1 10 Tf 20 200 Td (Invoice INV-2041) Tj ET\n");
    // Table: row fills, cell borders and rules.
    for row in 0..12 {
        let y = 40 + row * 12;
        if row % 2 == 0 {
            page.push_str(&format!("0.9 g 20 {y} 260 12 re f 0 g\n"));
        }
        for column in 0..5 {
            page.push_str(&format!("0.5 w {} {y} 52 12 re S\n", 20 + column * 52));
        }
    }
    // A bar chart, a barcode and a 2D code.
    for bar in 0..20 {
        page.push_str(&format!("{} 190 6 {} re f\n", 150 + bar * 7, 5 + bar % 9));
    }
    for bar in 0..90 {
        page.push_str(&format!(
            "{} 20 {} 14 re f\n",
            20.0 + bar as f32 * 1.5,
            0.5 + (bar % 3) as f32 * 0.3
        ));
    }
    for module in 0..625 {
        if (module * 7) % 3 != 0 {
            page.push_str(&format!(
                "{} {} 2 2 re f\n",
                240 + (module % 25) * 2,
                150 + (module / 25) * 2
            ));
        }
    }
    // A logo: a circle and an outlined four-letter word mark.
    page.push_str("0.2 0.3 0.8 rg 40 175 m 40 186 31 195 20 195 c 9 195 0 186 0 175 c 0 164 9 155 20 155 c 31 155 40 164 40 175 c f\n");
    let mut page = page.into_bytes();
    page.extend(outlined("ACME", 12.0, 45.0, 170.0));
    page
}

#[test]
fn ordinary_vector_artwork_does_not_require_review() {
    let page = ordinary_artwork();
    let pdf = document(&[page.as_slice(), b"BT /F1 10 Tf 20 200 Td (Page two) Tj ET"]);
    let limits = Limits::default();
    let plan = plan_redaction(
        &pdf,
        &request(json!([{"type":"text","text":"INV-2041","page":1}])),
        &limits,
    )
    .unwrap();
    assert!(plan.review().is_empty(), "{:?}", plan.review());
    // A text-only page holds no vector shape that could hide the term.
    let plan = plan_redaction(&pdf, &request(json!([{"type":"text","text":"INV-2041"}])), &limits)
        .unwrap();
    assert!(plan.review().is_empty(), "{:?}", plan.review());
}

#[test]
fn an_edited_plan_is_rejected() {
    let commands = b"q 40 0 0 30 35 110 cm /Im Do Q BT /F1 18 Tf 35 75 Td (Secret) Tj ET";
    let pdf = fixture(commands, 0, 1.0);
    let limits = Limits::default();
    let plan =
        plan_redaction(&pdf, &request(json!([{"type":"text","text":"Secret"}])), &limits).unwrap();
    assert_eq!(apply_redaction(&pdf, &plan, &limits), Err(RedactionError::ReviewRequired));

    // Mark the flagged page as reviewed and recompute an unkeyed digest as the plan ID.
    let mut edited = serde_json::to_value(&plan).unwrap();
    edited["details"]["reviewedPages"] = json!([1]);
    let details = serde_json::to_vec(&edited["details"]).unwrap();
    edited["planId"] = json!(hash(&details));
    let edited: RedactionPlan = serde_json::from_value(edited).unwrap();
    assert_eq!(apply_redaction(&pdf, &edited, &limits), Err(RedactionError::InvalidPlan));
    assert_eq!(preview_redaction(&pdf, &edited, &limits), Err(RedactionError::InvalidPlan));
}

#[test]
fn plans_are_bound_to_the_key_that_issued_them() {
    let pdf = fixture(b"BT /F1 18 Tf 35 150 Td (Secret) Tj ET", 0, 1.0);
    let limits = Limits::default();
    let selectors = request(json!([{"type":"text","text":"Secret"}]));

    // Without a key, plans are issued and accepted under this process's key.
    let local = plan_redaction(&pdf, &selectors, &limits).unwrap();
    let defaults = RedactionOptions::default();
    assert!(apply_redaction_with(&pdf, &local, &limits, &defaults).is_ok());
    assert!(apply_redaction(&pdf, &local, &limits).is_ok());

    // A supplied key works across separately built options, and only there.
    let secret = [7u8; 32];
    let issuer = RedactionOptions::default().with_plan_key(RedactionPlanKey::new(&secret).unwrap());
    let checker =
        RedactionOptions::default().with_plan_key(RedactionPlanKey::new(&secret).unwrap());
    let other =
        RedactionOptions::default().with_plan_key(RedactionPlanKey::new(&[8u8; 32]).unwrap());
    let shared = plan_redaction_with(&pdf, &selectors, &limits, &issuer).unwrap();
    assert!(preview_redaction_with(&pdf, &shared, &limits, &checker).is_ok());
    assert!(apply_redaction_with(&pdf, &shared, &limits, &checker).is_ok());
    for (plan, options) in [(&shared, &other), (&shared, &defaults), (&local, &checker)] {
        assert_eq!(
            apply_redaction_with(&pdf, plan, &limits, options),
            Err(RedactionError::InvalidPlan)
        );
    }
    // A plan survives a JSON round trip.
    let copy: RedactionPlan =
        serde_json::from_slice(&serde_json::to_vec(&shared).unwrap()).unwrap();
    assert!(apply_redaction_with(&pdf, &copy, &limits, &checker).is_ok());

    assert_eq!(RedactionPlanKey::new(&[1; 31]).err(), Some(RedactionError::InvalidPlanKey));
    assert_eq!(RedactionPlanKey::new(&[1; 1025]).err(), Some(RedactionError::InvalidPlanKey));
    assert_eq!(format!("{:?}", RedactionPlanKey::new(&secret).unwrap()), "RedactionPlanKey(..)");
}

#[test]
fn plan_ids_are_compared_as_macs() {
    let pdf = fixture(b"", 0, 1.0);
    let limits = Limits::default();
    let plan = plan_redaction(&pdf, &request(json!([{"type":"page","page":1}])), &limits).unwrap();
    let key = RedactionPlanKey::process().unwrap();
    let id = plan.id().to_owned();
    assert_eq!(id, key.sign(&plan.details).unwrap());
    assert!(key.verify(&plan.details, &id).unwrap());
    let mut flipped = id.clone().into_bytes();
    flipped[63] = if flipped[63] == b'0' { b'1' } else { b'0' };
    let flipped = String::from_utf8(flipped).unwrap();
    for wrong in [flipped.as_str(), &id[..62], &id.to_uppercase(), "", &format!("{id}00")] {
        assert!(!key.verify(&plan.details, wrong).unwrap(), "{wrong}");
    }
    // The ID is not the unkeyed digest of the details.
    assert_ne!(id, hash(&serde_json::to_vec(&plan.details).unwrap()));
}

#[test]
fn redaction_stops_at_its_deadline() {
    let page: &[u8] = b"BT /F1 12 Tf 30 180 Td (Secret) Tj ET";
    let pdf = document(&[page; 3]);
    let limits = Limits::default();
    let selectors = request(json!([{"type":"text","text":"Secret"}]));
    let plan = plan_redaction(&pdf, &selectors, &limits).unwrap();
    assert!(apply_redaction(&pdf, &plan, &limits).is_ok());
    // `u64::MAX` sets no deadline.
    let unbounded = RedactionOptions::default().with_maximum_millis(u64::MAX);
    assert!(apply_redaction_with(&pdf, &plan, &limits, &unbounded).is_ok());

    let expired = RedactionOptions::default().with_maximum_millis(0);
    assert!(matches!(
        plan_redaction_with(&pdf, &selectors, &limits, &expired),
        Err(RedactionError::TimeLimitExceeded)
    ));
    let late = |options| apply_redaction_with(&pdf, &plan, &limits, options);
    assert_eq!(late(&expired), Err(RedactionError::TimeLimitExceeded));
    assert_eq!(
        preview_redaction_with(&pdf, &plan, &limits, &expired),
        Err(RedactionError::TimeLimitExceeded)
    );
    let rectangles = json!([{"page":1,"x":1,"y":1,"width":5,"height":5}]);
    assert_eq!(
        redact_flattened_with(&pdf, &rectangles, &limits, &expired),
        Err(RedactionError::TimeLimitExceeded.to_string())
    );
}

/// Page-sized fills: each costs its elements plus 40 000 device pixels / 1024.
const FILLS: usize = 25_000;

#[test]
fn rasterizing_work_is_bounded() {
    // Many fills in one shared, compressed content stream: within the operator bound, cheap to
    // read and to plan, and measured before any page is rasterized.
    let mut doc = Document::with_version("1.7");
    let parent = doc.new_object_id();
    let mut fills = Stream::new(dictionary! {}, "0 0 100 100 re f\n".repeat(FILLS).into_bytes());
    fills.compress().unwrap();
    let contents = doc.add_object(fills);
    let kids = (0..20)
        .map(|_| {
            Object::Reference(doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => parent, "Contents" => contents,
                "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()]
            }))
        })
        .collect::<Vec<_>>();
    doc.set_object(parent, dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => 20 });
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => parent });
    doc.trailer.set("Root", root);
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf).unwrap();
    let limits = Limits::default();
    let plan = plan_redaction(&pdf, &request(json!([{"type":"page","page":1}])), &limits).unwrap();
    assert_eq!(apply_redaction(&pdf, &plan, &limits), Err(RedactionError::LimitExceeded));
}

/// A one-page PDF with the given content, resources and page size.
fn single(commands: &[u8], resources: Dictionary, size: i64) -> (Document, Vec<u8>) {
    let mut doc = Document::with_version("1.7");
    let parent = doc.new_object_id();
    let mut contents = Stream::new(dictionary! {}, commands.to_vec());
    contents.compress().unwrap();
    let contents = doc.add_object(contents);
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => parent, "Contents" => contents, "Resources" => resources,
        "MediaBox" => vec![0.into(), 0.into(), size.into(), size.into()]
    });
    doc.set_object(
        parent,
        dictionary! { "Type" => "Pages", "Kids" => vec![Object::Reference(page)], "Count" => 1 },
    );
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => parent });
    doc.trailer.set("Root", root);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    (doc, bytes)
}

#[test]
fn translucent_page_fills_are_charged_by_area() {
    // 3 000 fills of a 2 000 pt page at 50% opacity: few elements, 16 million pixels each.
    let mut doc = Document::with_version("1.7");
    let state = doc.add_object(dictionary! { "Type" => "ExtGState", "ca" => 0.5 });
    let resources = dictionary! { "ExtGState" => dictionary! { "Half" => state } };
    let fills = |count: usize| {
        let commands =
            "/Half gs 0.2 0.4 0.6 rg\n".to_owned() + &"0 0 2000 2000 re f\n".repeat(count);
        single(commands.as_bytes(), resources.clone(), 2000).1
    };
    let limits = Limits::default();
    let unbounded = Deadline::after_reads(None);
    // One fill is charged for the pixels it covers, not for its five path elements.
    let one = Source::open(&fills(1), &limits, &unbounded).unwrap();
    let area = (4000.0 * 4000.0 / 1024.0) as u64;
    assert!(pixels::measure(&one, &unbounded).unwrap() >= area);
    // Three thousand are refused by the measuring pass, which runs before any page is rasterized.
    let pdf = fills(3_000);
    let many = Source::open(&pdf, &limits, &unbounded).unwrap();
    assert_eq!(pixels::measure(&many, &unbounded), Err(RedactionError::LimitExceeded));
    let plan = plan_redaction(&pdf, &request(json!([{"type":"page","page":1}])), &limits).unwrap();
    assert_eq!(apply_redaction(&pdf, &plan, &limits), Err(RedactionError::LimitExceeded));
}

/// Forms nested `depth` levels, each drawing the next `calls` times.
fn nested_forms(depth: usize, calls: usize, cycle: bool) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let ids: Vec<_> = (0..=depth).map(|_| doc.new_object_id()).collect();
    for level in 0..=depth {
        let (content, resources) = if level == depth && !cycle {
            (b"0 0 1 1 re f".to_vec(), dictionary! {})
        } else {
            let next = if level == depth { ids[0] } else { ids[level + 1] };
            (
                "/Next Do\n".repeat(calls).into_bytes(),
                dictionary! { "XObject" => dictionary! { "Next" => next } },
            )
        };
        doc.set_object(
            ids[level],
            Stream::new(
                dictionary! {
                    "Type" => "XObject", "Subtype" => "Form", "Resources" => resources,
                    "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()]
                },
                content,
            ),
        );
    }
    let resources = dictionary! { "XObject" => dictionary! { "Top" => ids[0] } };
    let page = b"BT /F1 12 Tf 20 20 Td (Keep) Tj ET\n"
        .iter()
        .copied()
        .chain("/Top Do\n".repeat(calls).into_bytes())
        .collect::<Vec<u8>>();
    let mut resources = resources;
    resources.set("Font", dictionary! { "F1" => doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" }) });
    let parent = doc.new_object_id();
    let contents = doc.add_object(Stream::new(dictionary! {}, page));
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => parent, "Contents" => contents, "Resources" => resources,
        "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()]
    });
    doc.set_object(
        parent,
        dictionary! { "Type" => "Pages", "Kids" => vec![Object::Reference(page)], "Count" => 1 },
    );
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => parent });
    doc.trailer.set("Root", root);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn nested_forms_are_bounded_before_interpretation() {
    let limits = Limits::default();
    let keep = request(json!([{"type":"text","text":"Keep"}]));
    let unbounded = Deadline::after_reads(None);
    // Three levels of ten expand to about a thousand operators and are accepted.
    let shallow = nested_forms(3, 10, false);
    let plan = plan_redaction(&shallow, &keep, &limits).unwrap();
    assert!(apply_redaction(&shallow, &plan, &limits).is_ok());

    // Seven levels of ten pass the operator cap. The document is refused while it is opened,
    // before any page is interpreted.
    let deep = nested_forms(7, 10, false);
    assert!(deep.len() < 4096, "{}", deep.len());
    assert!(matches!(Source::open(&deep, &limits, &unbounded), Err(RedactionError::LimitExceeded)));
    assert!(matches!(plan_redaction(&deep, &keep, &limits), Err(RedactionError::LimitExceeded)));
    let rectangles = json!([{"page":1,"x":1,"y":1,"width":5,"height":5}]);
    assert_eq!(
        redact_flattened(&deep, &rectangles, &limits),
        Err(RedactionError::LimitExceeded.to_string())
    );

    // A form that draws itself is refused.
    let cycle = nested_forms(2, 2, true);
    assert!(matches!(plan_redaction(&cycle, &keep, &limits), Err(RedactionError::LimitExceeded)));
}

#[test]
fn outlines_used_as_a_clip_require_review() {
    // The outlines clip a solid fill, which shows the text without drawing a glyph shape.
    let clipped = |text: &[u8]| -> Vec<u8> {
        let fill = String::from_utf8_lossy(text).replace(" f\n", " ");
        [
            b"BT /F1 12 Tf 30 30 Td (Keep) Tj ET\nq ".as_slice(),
            fill.as_bytes(),
            b" W n 0 0 300 220 re f Q",
        ]
        .concat()
    };
    let paragraph = clipped(&outlined_paragraph());
    let short = clipped(&outlined("SECRET-8492", 12.0, 30.0, 180.0));
    let searchable: &[u8] = b"BT /F1 12 Tf 30 180 Td (SECRET-8492) Tj ET";
    let pdf = document(&[searchable, paragraph.as_slice(), short.as_slice()]);
    let limits = Limits::default();
    let plan =
        plan_redaction(&pdf, &request(json!([{"type":"text","text":"Keep","page":2}])), &limits)
            .unwrap();
    assert_eq!(reasons(&plan, 2), [RedactionReviewReason::VectorTextPossible]);
    let plan =
        plan_redaction(&pdf, &request(json!([{"type":"text","text":"SECRET-8492"}])), &limits)
            .unwrap();
    assert_eq!(reasons(&plan, 3), [RedactionReviewReason::VectorTextPossible]);
}

/// `count` circles of 6 pt in four rows, filled column by column, with searchable text above.
fn circles(count: usize, stroke: bool) -> Vec<u8> {
    let mut page = String::from("BT /F1 10 Tf 20 205 Td (Keep) Tj ET\n");
    for n in 0..count {
        let (x, y) = (10.0 + (n / 4) as f64 * 8.0, 20.0 + (n % 4) as f64 * 16.0);
        let (r, k) = (3.0, 3.0 * 0.5523);
        page.push_str(&format!(
            "{} {} m {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c {}\n",
            x + r, y,
            x + r, y + k, x + k, y + r, x, y + r,
            x - k, y + r, x - r, y + k, x - r, y,
            x - r, y - k, x - k, y - r, x, y - r,
            x + k, y - r, x + r, y - k, x + r, y,
            if stroke { "0.6 w S" } else { "f" }
        ));
    }
    page.into_bytes()
}

#[test]
fn rule_a_flags_pages_past_its_threshold() {
    let limits = Limits::default();
    let keep = request(json!([{"type":"text","text":"Keep"}]));
    for stroke in [false, true] {
        for (count, flagged) in
            [(index::OUTLINED_TEXT_SHAPES, false), (index::OUTLINED_TEXT_SHAPES + 1, true)]
        {
            let page = circles(count, stroke);
            let pdf = document(&[page.as_slice()]);
            let plan = plan_redaction(&pdf, &keep, &limits).unwrap();
            assert_eq!(
                plan.review()
                    .iter()
                    .any(|entry| entry.reason == RedactionReviewReason::VectorTextPossible),
                flagged,
                "{count} stroked {stroke}: {:?}",
                plan.review()
            );
        }
    }
}

/// A page that takes far longer than a millisecond to read: many small fills.
fn slow_page() -> Vec<u8> {
    let (_, pdf) = single("0 0 1 1 re f\n".repeat(150_000).as_bytes(), dictionary! {}, 200);
    pdf
}

#[test]
fn the_deadline_stops_a_page_being_read_and_measured() {
    // The clock is read every 256 callbacks; a deadline that passes on its eleventh read stops
    // the reading and the measuring of a 150 000-fill page about 2 800 callbacks in.
    let pdf = slow_page();
    let limits = Limits::default();
    let source = Source::open(&pdf, &limits, &Deadline::after_reads(None)).unwrap();
    let page = &source.pdf.pages()[0];
    let cache = hayro::hayro_interpret::InterpreterCache::new();
    let mut glyphs = usize::MAX;
    let scan = |deadline: &Deadline, glyphs: &mut usize| {
        index::scan(page, source.sizes[0], &cache, true, false, glyphs, deadline)
    };

    let unbounded = Deadline::after_reads(None);
    assert!(scan(&unbounded, &mut glyphs).is_ok());
    let early = Deadline::after_reads(Some(10));
    assert!(matches!(scan(&early, &mut glyphs), Err(RedactionError::TimeLimitExceeded)));
    // The page has about 586 strides; the scan stopped reading after the eleventh.
    assert!(unbounded.reads() > 500, "{}", unbounded.reads());
    assert!((1..=16).contains(&early.reads()), "{}", early.reads());

    let unbounded = Deadline::after_reads(None);
    assert!(pixels::measure(&source, &unbounded).is_ok());
    let early = Deadline::after_reads(Some(10));
    assert_eq!(pixels::measure(&source, &early), Err(RedactionError::TimeLimitExceeded));
    assert!(unbounded.reads() > 500, "{}", unbounded.reads());
    assert!((1..=16).contains(&early.reads()), "{}", early.reads());
    // The same deadline stops a whole application without output.
    let early = Deadline::after_reads(Some(10));
    assert_eq!(
        pixels::write(&source, &[], &limits, false, &early),
        Err(RedactionError::TimeLimitExceeded)
    );
}

#[test]
fn a_missing_random_source_has_its_own_error() {
    assert_ne!(
        RedactionError::PlanKeyUnavailable.to_string(),
        RedactionError::InvalidPlanKey.to_string()
    );
    assert!(RedactionError::PlanKeyUnavailable.to_string().contains("random"));
}

#[test]
fn rectangles_drawn_with_straight_curves_are_not_glyphs() {
    // Squares whose sides are curves with their control points on the side, in rows.
    let mut page = String::from("BT /F1 10 Tf 20 205 Td (Keep) Tj ET\n");
    for n in 0..(index::OUTLINED_TEXT_SHAPES + 20) {
        let (x, y) = (10.0 + (n % 10) as f64 * 14.0, 20.0 + (n / 10) as f64 * 14.0);
        let (r, t) = (x + 10.0, y + 10.0);
        page.push_str(&format!(
            "{x} {y} m {r} {y} {r} {y} {r} {y} c {r} {t} {r} {t} {r} {t} c \
             {x} {t} {x} {t} {x} {t} c {x} {y} {x} {y} {x} {y} c f\n"
        ));
    }
    let pdf = document(&[page.as_bytes()]);
    let limits = Limits::default();
    let plan =
        plan_redaction(&pdf, &request(json!([{"type":"text","text":"Absent"}])), &limits).unwrap();
    assert!(plan.review().is_empty(), "{:?}", plan.review());
}

/// Forms nested `depth` levels below the returned one, each with its own resources and each
/// drawing the next ten times.
fn form_chain(doc: &mut Document, depth: usize) -> lopdf::ObjectId {
    let mut next = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()]
        },
        b"0 0 1 1 re f".to_vec(),
    ));
    for _ in 0..depth {
        next = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()],
                "Resources" => dictionary! { "XObject" => dictionary! { "Next" => next } }
            },
            "/Next Do\n".repeat(10).into_bytes(),
        ));
    }
    next
}

/// A one-page document that shows "Keep", with `extra` added to its page dictionary.
fn page_with(
    doc: &mut Document,
    commands: &[u8],
    resources: Dictionary,
    extra: Dictionary,
) -> Vec<u8> {
    let mut resources = resources;
    let helvetica = doc.add_object(
        dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" },
    );
    let mut fonts = resources.get(b"Font").and_then(Object::as_dict).cloned().unwrap_or_default();
    fonts.set("F1", helvetica);
    resources.set("Font", fonts);
    let contents = [b"BT /F1 12 Tf 20 20 Td (Keep) Tj ET\n".as_slice(), commands].concat();
    let contents = doc.add_object(Stream::new(dictionary! {}, contents));
    let parent = doc.new_object_id();
    let mut page = dictionary! {
        "Type" => "Page", "Parent" => parent, "Contents" => contents, "Resources" => resources,
        "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()]
    };
    for (key, value) in extra {
        page.set(key, value);
    }
    let page = doc.add_object(page);
    doc.set_object(
        parent,
        dictionary! { "Type" => "Pages", "Kids" => vec![Object::Reference(page)], "Count" => 1 },
    );
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => parent });
    doc.trailer.set("Root", root);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

/// Asserts that a document is refused while it is opened, before any page is interpreted.
fn refused_when_opened(pdf: &[u8]) {
    let limits = Limits::default();
    let opened = Source::open(pdf, &limits, &Deadline::after_reads(None));
    assert!(matches!(opened, Err(RedactionError::LimitExceeded)));
    let keep = request(json!([{"type":"text","text":"Keep"}]));
    assert!(matches!(plan_redaction(pdf, &keep, &limits), Err(RedactionError::LimitExceeded)));
}

#[test]
fn annotation_appearances_are_costed_with_their_own_resources() {
    let annotation = |doc: &mut Document, normal: Object, state: Option<&str>| {
        let mut annotation = dictionary! {
            "Type" => "Annot", "Subtype" => "Widget",
            "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()],
            "AP" => dictionary! { "N" => normal }
        };
        if let Some(state) = state {
            annotation.set("AS", Object::Name(state.as_bytes().to_vec()));
        }
        let annotation = doc.add_object(annotation);
        dictionary! { "Annots" => vec![Object::Reference(annotation)] }
    };

    // An appearance stream that draws a deep chain through its own resources.
    let mut doc = Document::with_version("1.7");
    let deep = form_chain(&mut doc, 7);
    let extra = annotation(&mut doc, Object::Reference(deep), None);
    refused_when_opened(&page_with(&mut doc, b"", dictionary! {}, extra));

    // The same through an indirect state dictionary: the state /AS names, else /Off.
    for (state, flagged) in [(Some("On"), true), (Some("Missing"), false), (None, false)] {
        let mut doc = Document::with_version("1.7");
        let deep = form_chain(&mut doc, 7);
        let small = form_chain(&mut doc, 1);
        let states = doc.add_object(dictionary! { "On" => deep, "Off" => small });
        let extra = annotation(&mut doc, Object::Reference(states), state);
        let pdf = page_with(&mut doc, b"", dictionary! {}, extra);
        if flagged {
            refused_when_opened(&pdf);
        } else {
            let limits = Limits::default();
            assert!(Source::open(&pdf, &limits, &Deadline::after_reads(None)).is_ok(), "{state:?}");
        }
    }
}

/// A tiling pattern whose cell interprets 20 000 operators.
fn heavy_pattern(doc: &mut Document) -> lopdf::ObjectId {
    let mut cell = Stream::new(
        dictionary! {
            "Type" => "Pattern", "PatternType" => 1, "PaintType" => 1, "TilingType" => 1,
            "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()],
            "XStep" => 10, "YStep" => 10, "Resources" => dictionary! {}
        },
        "0 0 1 1 re f\n".repeat(10_000).into_bytes(),
    );
    cell.compress().unwrap();
    doc.add_object(cell)
}

#[test]
fn a_pattern_selected_before_a_form_is_charged_for_the_form_paints() {
    let mut doc = Document::with_version("1.7");
    let pattern = heavy_pattern(&mut doc);
    let mut form = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "Resources" => dictionary! {},
            "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()]
        },
        "0 0 1 1 re f\n".repeat(5_000).into_bytes(),
    );
    form.compress().unwrap();
    let form = doc.add_object(form);
    let resources = dictionary! {
        "Pattern" => dictionary! { "P0" => pattern },
        "XObject" => dictionary! { "Fm0" => form }
    };
    let pdf = page_with(&mut doc, b"/Pattern cs /P0 scn /Fm0 Do\n", resources, dictionary! {});
    refused_when_opened(&pdf);

    // Selected after the form, the pattern paints nothing and the page is accepted.
    let mut doc = Document::with_version("1.7");
    let pattern = heavy_pattern(&mut doc);
    let resources = dictionary! { "Pattern" => dictionary! { "P0" => pattern } };
    let pdf = page_with(&mut doc, b"/Pattern cs /P0 scn\n", resources, dictionary! {});
    assert!(Source::open(&pdf, &Limits::default(), &Deadline::after_reads(None)).is_ok());
}

#[test]
fn a_type3_font_selected_before_a_form_is_charged_for_the_form_text() {
    let mut doc = Document::with_version("1.7");
    let mut glyph = Stream::new(
        dictionary! {},
        b"0 0 d0\n".iter().copied().chain("0 0 1 1 re f\n".repeat(10_000).into_bytes()).collect(),
    );
    glyph.compress().unwrap();
    let glyph = doc.add_object(glyph);
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type3",
        "FontBBox" => vec![0.into(), 0.into(), 1.into(), 1.into()],
        "FontMatrix" => vec![0.001.into(), 0.into(), 0.into(), 0.001.into(), 0.into(), 0.into()],
        "CharProcs" => dictionary! { "g" => glyph },
        "Encoding" => dictionary! { "Type" => "Encoding", "Differences" => vec![0.into(), Object::Name(b"g".to_vec())] },
        "FirstChar" => 0, "LastChar" => 0, "Widths" => vec![1000.into()]
    });
    // The form has resources of its own, without the font, and shows 5 000 bytes in it.
    let text = [b"BT (".as_slice(), &[0u8; 5_000], b") Tj ET"].concat();
    let mut form = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "Resources" => dictionary! {},
            "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()]
        },
        text,
    );
    form.compress().unwrap();
    let form = doc.add_object(form);
    let resources = dictionary! {
        "Font" => dictionary! { "F3" => font },
        "XObject" => dictionary! { "Fm0" => form }
    };
    let mut doc_resources = resources;
    // page_with replaces "Font"; keep F3 next to F1.
    let pdf = {
        let helvetica = doc.add_object(
            dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" },
        );
        doc_resources.set("Font", dictionary! { "F1" => helvetica, "F3" => font });
        let contents = b"BT /F1 12 Tf 20 20 Td (Keep) Tj /F3 12 Tf ET /Fm0 Do\n".to_vec();
        let contents = doc.add_object(Stream::new(dictionary! {}, contents));
        let parent = doc.new_object_id();
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => parent, "Contents" => contents,
            "Resources" => doc_resources,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()]
        });
        doc.set_object(
            parent,
            dictionary! { "Type" => "Pages", "Kids" => vec![Object::Reference(page)], "Count" => 1 },
        );
        let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => parent });
        doc.trailer.set("Root", root);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        bytes
    };
    refused_when_opened(&pdf);
}

/// A page drawing one image XObject on a 1 pt square.
fn one_image(image: Stream) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let image = doc.add_object(image);
    let resources = dictionary! { "XObject" => dictionary! { "Im0" => image } };
    page_with(&mut doc, b"q 1 0 0 1 50 50 cm /Im0 Do Q\n", resources, dictionary! {})
}

#[test]
fn images_that_decode_past_the_pixel_limit_are_refused() {
    let limits = Limits::default();
    let unbounded = Deadline::after_reads(None);
    // Opening the document measures every drawn image; the measuring pass measures again.
    let measured = |pdf: &[u8]| {
        let source = Source::open(pdf, &limits, &unbounded)?;
        pixels::measure(&source, &unbounded)
    };
    let gray = |width: i64, height: i64, data: Vec<u8>| {
        let mut image = Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "Width" => width, "Height" => height,
                "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8
            },
            data,
        );
        image.compress().unwrap();
        image
    };
    // A 30 000 x 30 000 gray image on a 1 pt square is over the decoded pixel cap.
    let large = one_image(gray(30_000, 30_000, vec![0; 30_000]));
    assert_eq!(measured(&large), Err(RedactionError::LimitExceeded));
    let planned = plan_redaction(&large, &request(json!([{"type":"page","page":1}])), &limits);
    assert!(matches!(planned, Err(RedactionError::LimitExceeded)));
    // A small one is measured as usual.
    assert!(measured(&one_image(gray(100, 100, vec![0; 10_000]))).is_ok());

    // A JBIG2 image declared 1 x 1 whose page information says 60 000 x 60 000.
    let mut jbig2 = Vec::new();
    jbig2.extend_from_slice(&0u32.to_be_bytes()); // segment number
    jbig2.extend_from_slice(&[48, 0, 1]); // page information, no referred segments, page 1
    jbig2.extend_from_slice(&19u32.to_be_bytes());
    jbig2.extend_from_slice(&60_000u32.to_be_bytes());
    jbig2.extend_from_slice(&60_000u32.to_be_bytes());
    jbig2.extend_from_slice(&[0; 8]); // resolution
    jbig2.extend_from_slice(&[0, 0, 0]); // flags, striping
    let image = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => 1, "Height" => 1,
            "ColorSpace" => "DeviceGray", "BitsPerComponent" => 1, "Filter" => "JBIG2Decode"
        },
        jbig2,
    );
    assert_eq!(measured(&one_image(image)), Err(RedactionError::LimitExceeded));

    // CCITT data is decoded `Columns` wide, whatever the image's width.
    let image = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => 1, "Height" => 30_000,
            "ColorSpace" => "DeviceGray", "BitsPerComponent" => 1, "Filter" => "CCITTFaxDecode",
            "DecodeParms" => dictionary! { "K" => -1, "Columns" => 30_000 }
        },
        vec![0; 16],
    );
    assert_eq!(measured(&one_image(image)), Err(RedactionError::LimitExceeded));
}

/// A Type 3 font whose one glyph, code 0, runs `procedure`.
fn type3(
    doc: &mut Document,
    procedure: &[u8],
    procedure_resources: Option<Dictionary>,
    font_resources: Option<Dictionary>,
) -> lopdf::ObjectId {
    let mut glyph = Stream::new(dictionary! {}, procedure.to_vec());
    if let Some(resources) = procedure_resources {
        glyph.dict.set("Resources", resources);
    }
    glyph.compress().unwrap();
    let glyph = doc.add_object(glyph);
    let mut font = dictionary! {
        "Type" => "Font", "Subtype" => "Type3",
        "FontBBox" => vec![0.into(), 0.into(), 1.into(), 1.into()],
        "FontMatrix" => vec![0.001.into(), 0.into(), 0.into(), 0.001.into(), 0.into(), 0.into()],
        "CharProcs" => dictionary! { "g" => glyph },
        "Encoding" => dictionary! {
            "Type" => "Encoding", "Differences" => vec![0.into(), Object::Name(b"g".to_vec())]
        },
        "FirstChar" => 0, "LastChar" => 0, "Widths" => vec![1000.into()]
    };
    if let Some(resources) = font_resources {
        font.set("Resources", resources);
    }
    doc.add_object(font)
}

/// A form with resources of its own that shows `bytes` bytes in the current font.
fn text_form(doc: &mut Document, bytes: usize, resources: Dictionary) -> lopdf::ObjectId {
    let text = [b"BT (".as_slice(), &vec![0u8; bytes], b") Tj ET"].concat();
    let mut form = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "Resources" => resources,
            "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()]
        },
        text,
    );
    form.compress().unwrap();
    doc.add_object(form)
}

fn fills(count: usize) -> Vec<u8> {
    b"0 0 d0\n".iter().copied().chain("0 0 1 1 re f\n".repeat(count).into_bytes()).collect()
}

#[test]
fn a_type3_font_selected_by_a_graphics_state_is_charged() {
    let mut doc = Document::with_version("1.7");
    let font = type3(&mut doc, &fills(10_000), None, None);
    let state = doc.add_object(dictionary! {
        "Type" => "ExtGState", "Font" => vec![Object::Reference(font), 12.into()]
    });
    let form = text_form(&mut doc, 5_000, dictionary! {});
    let resources = dictionary! {
        "ExtGState" => dictionary! { "GS0" => state },
        "XObject" => dictionary! { "Fm0" => form }
    };
    refused_when_opened(&page_with(&mut doc, b"/GS0 gs /Fm0 Do\n", resources, dictionary! {}));
}

#[test]
fn a_type3_glyph_that_needs_the_showing_streams_resources_is_refused() {
    // Neither the glyph nor its font has resources, so the glyph's /X would be looked up in the
    // resources of the form that shows the text.
    let mut doc = Document::with_version("1.7");
    let font = type3(&mut doc, b"0 0 d0 /X Do", None, None);
    let deep = form_chain(&mut doc, 7);
    let form = text_form(&mut doc, 4, dictionary! { "XObject" => dictionary! { "X" => deep } });
    let resources = dictionary! {
        "Font" => dictionary! { "F3" => font },
        "XObject" => dictionary! { "Fm0" => form }
    };
    let pdf = page_with(&mut doc, b"BT /F3 12 Tf ET /Fm0 Do\n", resources, dictionary! {});
    let limits = Limits::default();
    let opened = Source::open(&pdf, &limits, &Deadline::after_reads(None));
    assert!(matches!(opened, Err(RedactionError::UnsupportedContent)));
    let keep = request(json!([{"type":"text","text":"Keep"}]));
    assert!(matches!(
        plan_redaction(&pdf, &keep, &limits),
        Err(RedactionError::UnsupportedContent)
    ));

    // With resources on the font, the glyph's names are its own and the font is costed.
    let mut doc = Document::with_version("1.7");
    let small = form_chain(&mut doc, 1);
    let font = type3(
        &mut doc,
        b"0 0 d0 /X Do",
        None,
        Some(dictionary! { "XObject" => dictionary! { "X" => small } }),
    );
    let resources = dictionary! { "Font" => dictionary! { "F3" => font } };
    let pdf = page_with(&mut doc, b"BT /F3 12 Tf (\x00) Tj ET\n", resources, dictionary! {});
    assert!(Source::open(&pdf, &limits, &Deadline::after_reads(None)).is_ok());
}

#[test]
fn glyph_paints_are_charged_to_a_pattern_selected_after_the_font() {
    // Tf, then scn, then Tj: every fill of each glyph is painted with the pattern.
    let mut doc = Document::with_version("1.7");
    let font = type3(&mut doc, &fills(1_000), None, None);
    let pattern = heavy_pattern(&mut doc);
    let resources = dictionary! {
        "Font" => dictionary! { "F3" => font },
        "Pattern" => dictionary! { "P0" => pattern }
    };
    let text =
        [b"BT /F3 12 Tf /Pattern cs /P0 scn (".as_slice(), &[0u8; 100], b") Tj ET\n"].concat();
    refused_when_opened(&page_with(&mut doc, &text, resources, dictionary! {}));
}

fn gray_image(doc: &mut Document, side: i64) -> lopdf::ObjectId {
    let mut image = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => side, "Height" => side,
            "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8
        },
        vec![0; side as usize],
    );
    image.compress().unwrap();
    doc.add_object(image)
}

/// Resources that name a 30 000 x 30 000 gray image /Im0.
fn huge_image(doc: &mut Document) -> Dictionary {
    let image = gray_image(doc, 30_000);
    dictionary! { "XObject" => dictionary! { "Im0" => image } }
}

/// A tiling pattern /P0 with the given cell.
fn cell_pattern(doc: &mut Document, cell: &[u8], resources: Dictionary) -> Dictionary {
    let pattern = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "Pattern", "PatternType" => 1, "PaintType" => 1, "TilingType" => 1,
            "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()],
            "XStep" => 10, "YStep" => 10, "Resources" => resources
        },
        cell.to_vec(),
    ));
    dictionary! { "Pattern" => dictionary! { "P0" => pattern } }
}

const PATTERN_FILL: &[u8] = b"/Pattern cs /P0 scn 0 0 10 10 re f\n";

#[test]
fn an_image_in_a_pattern_cell_is_measured() {
    let mut doc = Document::with_version("1.7");
    let cell = huge_image(&mut doc);
    let resources = cell_pattern(&mut doc, b"/Im0 Do", cell);
    refused_when_opened(&page_with(&mut doc, PATTERN_FILL, resources, dictionary! {}));
}

#[test]
fn an_inline_image_in_a_pattern_cell_is_measured() {
    let mut doc = Document::with_version("1.7");
    let inline = b"BI /W 30000 /H 30000 /CS /G /BPC 8 /F /AHx ID 00> EI";
    let resources = cell_pattern(&mut doc, inline, dictionary! {});
    refused_when_opened(&page_with(&mut doc, PATTERN_FILL, resources, dictionary! {}));
}

#[test]
fn an_image_in_a_soft_mask_group_is_measured() {
    let mut doc = Document::with_version("1.7");
    let group_resources = huge_image(&mut doc);
    let group = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "Resources" => group_resources,
            "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()],
            "Group" => dictionary! { "S" => "Transparency", "CS" => "DeviceGray" }
        },
        b"/Im0 Do".to_vec(),
    ));
    let state = doc.add_object(dictionary! {
        "Type" => "ExtGState",
        "SMask" => dictionary! { "Type" => "Mask", "S" => "Luminosity", "G" => group }
    });
    let resources = dictionary! { "ExtGState" => dictionary! { "GS0" => state } };
    let page = page_with(&mut doc, b"/GS0 gs 0 0 10 10 re f\n", resources, dictionary! {});
    refused_when_opened(&page);
}

#[test]
fn an_image_in_a_type3_glyph_is_measured() {
    let mut doc = Document::with_version("1.7");
    let glyph_resources = huge_image(&mut doc);
    let font = type3(&mut doc, b"0 0 d0 /Im0 Do", None, Some(glyph_resources));
    let resources = dictionary! { "Font" => dictionary! { "F3" => font } };
    let page = page_with(&mut doc, b"BT /F3 12 Tf (\x00) Tj ET\n", resources, dictionary! {});
    refused_when_opened(&page);
}

#[test]
fn image_drawings_are_bounded_together() {
    // Each image is under the per-image limit; twenty drawings of it are not.
    let mut doc = Document::with_version("1.7");
    let image = gray_image(&mut doc, 4_096);
    let resources = dictionary! { "XObject" => dictionary! { "Im0" => image } };
    let draws = "q 1 0 0 1 50 50 cm /Im0 Do Q\n".repeat(20);
    refused_when_opened(&page_with(&mut doc, draws.as_bytes(), resources.clone(), dictionary! {}));
    let mut doc = Document::with_version("1.7");
    let image = gray_image(&mut doc, 4_096);
    let resources = dictionary! { "XObject" => dictionary! { "Im0" => image } };
    let once = page_with(&mut doc, b"q 1 0 0 1 50 50 cm /Im0 Do Q\n", resources, dictionary! {});
    assert!(Source::open(&once, &Limits::default(), &Deadline::after_reads(None)).is_ok());
}

#[test]
fn glyphs_that_show_text_in_another_type3_font_count_its_paints() {
    // F1's glyph shows 300 bytes in F2, whose glyph makes 100 fills, all under a pattern.
    let mut doc = Document::with_version("1.7");
    let inner = type3(&mut doc, &fills(100), None, None);
    let text = [b"0 0 d0 BT /F2 12 Tf (".as_slice(), &[0u8; 300], b") Tj ET"].concat();
    let outer =
        type3(&mut doc, &text, None, Some(dictionary! { "Font" => dictionary! { "F2" => inner } }));
    let mut cell = Stream::new(
        dictionary! {
            "Type" => "Pattern", "PatternType" => 1, "PaintType" => 1, "TilingType" => 1,
            "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()],
            "XStep" => 10, "YStep" => 10, "Resources" => dictionary! {}
        },
        "0 0 1 1 re f\n".repeat(200).into_bytes(),
    );
    cell.compress().unwrap();
    let pattern = doc.add_object(cell);
    let resources = dictionary! {
        "Font" => dictionary! { "F1" => outer },
        "Pattern" => dictionary! { "P0" => pattern }
    };
    let page = b"/Pattern cs /P0 scn BT /F1 12 Tf (\x00) Tj ET\n";
    refused_when_opened(&page_with(&mut doc, page, resources, dictionary! {}));

    // A font whose glyph shows text in itself is refused.
    let mut doc = Document::with_version("1.7");
    let font = doc.new_object_id();
    let glyph =
        doc.add_object(Stream::new(dictionary! {}, b"0 0 d0 BT /F1 12 Tf (\x00) Tj ET".to_vec()));
    doc.set_object(
        font,
        dictionary! {
            "Type" => "Font", "Subtype" => "Type3",
            "FontBBox" => vec![0.into(), 0.into(), 1.into(), 1.into()],
            "FontMatrix" => vec![0.001.into(), 0.into(), 0.into(), 0.001.into(), 0.into(), 0.into()],
            "CharProcs" => dictionary! { "g" => glyph },
            "Encoding" => dictionary! {
                "Type" => "Encoding", "Differences" => vec![0.into(), Object::Name(b"g".to_vec())]
            },
            "FirstChar" => 0, "LastChar" => 0, "Widths" => vec![1000.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } }
        },
    );
    let resources = dictionary! { "Font" => dictionary! { "F3" => font } };
    refused_when_opened(&page_with(
        &mut doc,
        b"BT /F3 12 Tf (\x00) Tj ET\n",
        resources,
        dictionary! {},
    ));
}

/// A page dictionary entry making the page 2 000 pt square.
fn large_page() -> Dictionary {
    dictionary! { "MediaBox" => vec![0.into(), 0.into(), 2000.into(), 2000.into()] }
}

/// A PostScript calculator function of one input and `outputs` outputs.
fn calculator(doc: &mut Document, program: &str, outputs: usize) -> lopdf::ObjectId {
    let range: Vec<Object> = (0..outputs).flat_map(|_| [0.into(), 1.into()]).collect();
    doc.add_object(Stream::new(
        dictionary! { "FunctionType" => 4, "Domain" => vec![0.into(), 1.into()], "Range" => range },
        program.as_bytes().to_vec(),
    ))
}

/// A one-input, one-output calculator function that runs `operators` operators.
fn long_calculator(doc: &mut Document, operators: usize) -> lopdf::ObjectId {
    let program = format!("{{ {}}}", "dup pop ".repeat(operators / 2));
    calculator(doc, &program, 1)
}

/// An axial gray shading across a 2 000 pt page, with `function`.
fn axial(doc: &mut Document, function: lopdf::ObjectId) -> lopdf::ObjectId {
    doc.add_object(dictionary! {
        "ShadingType" => 2, "ColorSpace" => "DeviceGray",
        "Coords" => vec![0.into(), 0.into(), 2000.into(), 0.into()],
        "Function" => function, "Extend" => vec![true.into(), true.into()]
    })
}

#[test]
fn calculator_functions_are_charged_for_every_pixel_they_shade() {
    let limits = Limits::default();
    let unbounded = Deadline::after_reads(None);

    // Over the operator limit, a calculator function is refused wherever it is.
    let mut doc = Document::with_version("1.7");
    long_calculator(&mut doc, 2_000);
    let pdf = page_with(&mut doc, b"", dictionary! {}, dictionary! {});
    refused_when_opened(&pdf);

    // A 500-operator function shading a whole 2 000 pt page: the measuring pass refuses it.
    let mut doc = Document::with_version("1.7");
    let function = long_calculator(&mut doc, 500);
    let shading = axial(&mut doc, function);
    let resources = dictionary! { "Shading" => dictionary! { "Sh0" => shading } };
    let pdf = page_with(&mut doc, b"/Sh0 sh", resources, large_page());
    let source = Source::open(&pdf, &limits, &unbounded).unwrap();
    assert_eq!(pixels::measure(&source, &unbounded), Err(RedactionError::LimitExceeded));
    let plan = plan_redaction(&pdf, &request(json!([{"type":"page","page":1}])), &limits).unwrap();
    assert_eq!(apply_redaction(&pdf, &plan, &limits), Err(RedactionError::LimitExceeded));

    // The same in a pattern cell, which only the rasterizer interprets, is refused when opened.
    let mut doc = Document::with_version("1.7");
    let function = long_calculator(&mut doc, 500);
    let shading = axial(&mut doc, function);
    let cell = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "Pattern", "PatternType" => 1, "PaintType" => 1, "TilingType" => 1,
            "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()],
            "XStep" => 10, "YStep" => 10,
            "Resources" => dictionary! { "Shading" => dictionary! { "Sh0" => shading } }
        },
        b"/Sh0 sh".to_vec(),
    ));
    let resources = dictionary! { "Pattern" => dictionary! { "P0" => cell } };
    refused_when_opened(&page_with(
        &mut doc,
        b"/Pattern cs /P0 scn 0 0 10 10 re f\n",
        resources,
        dictionary! {},
    ));

    // A sampled function interpolating between too many corners is refused.
    let mut doc = Document::with_version("1.7");
    let inputs = 24;
    let domain: Vec<Object> = (0..inputs).flat_map(|_| [0.into(), 1.into()]).collect();
    let size: Vec<Object> = (0..inputs).map(|_| 2.into()).collect();
    doc.add_object(Stream::new(
        dictionary! {
            "FunctionType" => 0, "Domain" => domain, "Range" => vec![0.into(), 1.into()],
            "Size" => size, "BitsPerSample" => 8
        },
        vec![0; 16],
    ));
    refused_when_opened(&page_with(&mut doc, b"", dictionary! {}, dictionary! {}));
}

#[test]
fn spot_colour_images_and_gradients_like_the_corpus_are_accepted() {
    let limits = Limits::default();
    let unbounded = Deadline::after_reads(None);
    // A 1 000 x 1 000 image in a spot colour, with the 14-operator tint transform a layout
    // program writes, and a page-wide two-stop gradient.
    let mut doc = Document::with_version("1.7");
    let tint =
        calculator(&mut doc, "{dup 0 mul exch dup 0.91 mul exch dup 0.76 mul exch 0 mul}", 4);
    let mut image = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => 1_000, "Height" => 1_000,
            "ColorSpace" => vec![
                Object::Name(b"Separation".to_vec()), Object::Name(b"PANTONE_185_C".to_vec()),
                Object::Name(b"DeviceCMYK".to_vec()), Object::Reference(tint)
            ],
            "BitsPerComponent" => 8
        },
        vec![128; 1_000_000],
    );
    image.compress().unwrap();
    let image = doc.add_object(image);
    let gradient = doc.add_object(dictionary! {
        "FunctionType" => 2, "Domain" => vec![0.into(), 1.into()],
        "C0" => vec![0.into()], "C1" => vec![1.into()], "N" => 1
    });
    let shading = doc.add_object(dictionary! {
        "ShadingType" => 2, "ColorSpace" => "DeviceGray",
        "Coords" => vec![0.into(), 0.into(), 612.into(), 0.into()], "Function" => gradient
    });
    let resources = dictionary! {
        "XObject" => dictionary! { "Im0" => image },
        "Shading" => dictionary! { "Sh0" => shading }
    };
    let pdf = page_with(
        &mut doc,
        b"q /Sh0 sh Q q 100 0 0 100 50 50 cm /Im0 Do Q\n",
        resources,
        dictionary! {},
    );
    let source = Source::open(&pdf, &limits, &unbounded).unwrap();
    assert!(pixels::measure(&source, &unbounded).is_ok());
    let plan = plan_redaction(&pdf, &request(json!([{"type":"page","page":1}])), &limits).unwrap();
    assert!(apply_redaction(&pdf, &plan, &limits).is_ok());
}

#[test]
fn a_stream_of_too_many_operators_is_refused_while_it_is_read() {
    // Over two million `n` operators, a few kilobytes compressed.
    let mut doc = Document::with_version("1.7");
    let mut form = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "Resources" => dictionary! {},
            "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()]
        },
        "n\n".repeat(2_100_000).into_bytes(),
    );
    form.compress().unwrap();
    let form = doc.add_object(form);
    let resources = dictionary! { "XObject" => dictionary! { "Fm0" => form } };
    let pdf = page_with(&mut doc, b"/Fm0 Do\n", resources, dictionary! {});
    assert!(pdf.len() < 64 * 1024, "{}", pdf.len());
    refused_when_opened(&pdf);
}

#[test]
fn the_walk_visits_a_bounded_number_of_events() {
    // Three thousand inline Type 3 fonts, each with resources of its own, share one glyph of
    // 4 000 fills: every font is costed through the glyph again.
    let mut doc = Document::with_version("1.7");
    let mut glyph = Stream::new(dictionary! {}, fills(4_000));
    glyph.compress().unwrap();
    let glyph = doc.add_object(glyph);
    let mut fonts = Dictionary::new();
    for n in 0..3_000 {
        fonts.set(
            format!("T{n}").into_bytes(),
            dictionary! {
                "Type" => "Font", "Subtype" => "Type3",
                "FontBBox" => vec![0.into(), 0.into(), 1.into(), 1.into()],
                "FontMatrix" => vec![0.001.into(), 0.into(), 0.into(), 0.001.into(), 0.into(), 0.into()],
                "CharProcs" => dictionary! { "g" => glyph },
                "Encoding" => dictionary! {
                    "Type" => "Encoding", "Differences" => vec![0.into(), Object::Name(b"g".to_vec())]
                },
                "FirstChar" => 0, "LastChar" => 0, "Widths" => vec![1000.into()],
                "Resources" => dictionary! {}
            },
        );
    }
    let resources = dictionary! { "Font" => fonts };
    refused_when_opened(&page_with(&mut doc, b"", resources, dictionary! {}));
}

#[test]
fn dashes_are_charged_along_the_whole_stroke() {
    // A dash period of 0.02 pt along a line of a million points: fifty million dashes.
    let line = b"[0.01 0.01] 0 d 0 0 m 1000000 0 l S\n";
    let mut doc = Document::with_version("1.7");
    refused_when_opened(&page_with(&mut doc, line, dictionary! {}, dictionary! {}));

    // The same in a pattern cell, which only the rasterizer interprets.
    let mut doc = Document::with_version("1.7");
    let resources = cell_pattern(&mut doc, line, dictionary! {});
    refused_when_opened(&page_with(&mut doc, PATTERN_FILL, resources, dictionary! {}));

    // A dash pattern set on the page applies to the strokes of the forms drawn after it.
    let mut doc = Document::with_version("1.7");
    let form = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "Resources" => dictionary! {},
            "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()]
        },
        b"0 0 m 1000000 0 l S".to_vec(),
    ));
    let resources = dictionary! { "XObject" => dictionary! { "Fm0" => form } };
    let page = b"[0.01 0.01] 0 d /Fm0 Do\n";
    refused_when_opened(&page_with(&mut doc, page, resources, dictionary! {}));

    // Ordinary dashed borders are accepted.
    let mut doc = Document::with_version("1.7");
    let borders = "[3 3] 0 d 10 10 180 180 re S\n".repeat(20);
    let pdf = page_with(&mut doc, borders.as_bytes(), dictionary! {}, dictionary! {});
    assert!(Source::open(&pdf, &Limits::default(), &Deadline::after_reads(None)).is_ok());
}

/// A free-form triangle mesh with 8-bit flags, coordinates and gray, over `data`.
fn triangle_mesh(doc: &mut Document, data: Vec<u8>) -> lopdf::ObjectId {
    let mut mesh = Stream::new(
        dictionary! {
            "ShadingType" => 4, "ColorSpace" => "DeviceGray",
            "BitsPerCoordinate" => 8, "BitsPerComponent" => 8, "BitsPerFlag" => 8,
            "Decode" => vec![0.into(), 200.into(), 0.into(), 200.into(), 0.into(), 1.into()]
        },
        data,
    );
    mesh.compress().unwrap();
    doc.add_object(mesh)
}

#[test]
fn mesh_shadings_are_bounded_and_charged_for_their_triangles() {
    // Two megabytes of vertices are more triangles than the mesh cap.
    let mut doc = Document::with_version("1.7");
    let mesh = triangle_mesh(&mut doc, vec![0; 2 * 1024 * 1024]);
    let resources = dictionary! { "Shading" => dictionary! { "Sh0" => mesh } };
    refused_when_opened(&page_with(&mut doc, b"/Sh0 sh\n", resources, dictionary! {}));

    // One triangle across the page is accepted and charged for the pixels of its box.
    let mut doc = Document::with_version("1.7");
    let mesh = triangle_mesh(&mut doc, vec![0, 0, 0, 0, 0, 255, 0, 255, 0, 0, 255, 128]);
    let resources = dictionary! { "Shading" => dictionary! { "Sh0" => mesh } };
    let pdf = page_with(&mut doc, b"/Sh0 sh\n", resources, dictionary! {});
    let unbounded = Deadline::after_reads(None);
    let source = Source::open(&pdf, &Limits::default(), &unbounded).unwrap();
    // 200 pt square at two pixels per point.
    assert!(pixels::measure(&source, &unbounded).unwrap() >= 400 * 400);
}

/// A mesh without flags other than 0, with 16-bit coordinates between -32768 and 32767 and 8-bit
/// colour components: `shapes` holds the points of each triangle (type 4) or patch (type 7).
fn mesh_of(doc: &mut Document, kind: i64, space: &str, shapes: &[Vec<(i32, i32)>]) -> Object {
    let components = if space == "DeviceCMYK" { 4 } else { 1 };
    let mut decode: Vec<Object> = [-32768, 32767, -32768, 32767].map(Object::from).to_vec();
    decode.extend((0..components).flat_map(|_| [Object::from(0), Object::from(1)]));
    let mut data = Vec::new();
    for shape in shapes {
        let point = |&(x, y): &(i32, i32)| {
            [x, y].into_iter().flat_map(|v| ((v + 32768) as u16).to_be_bytes()).collect::<Vec<_>>()
        };
        if kind == 4 {
            for (index, vertex) in shape.iter().enumerate() {
                data.push(0);
                data.extend(point(vertex));
                data.extend(vec![index as u8 * 100; components]);
            }
        } else {
            data.push(0);
            data.extend(shape.iter().flat_map(point));
            data.extend((0..4u8).flat_map(|corner| vec![corner * 60; components]));
        }
    }
    let mesh = dictionary! {
        "ShadingType" => kind, "ColorSpace" => space, "BitsPerCoordinate" => 16,
        "BitsPerComponent" => 8, "BitsPerFlag" => 8, "Decode" => decode
    };
    doc.add_object(Stream::new(mesh, data)).into()
}

/// A patch's control points in the order of its data, from their columns and rows.
fn patch_of(at: impl Fn(i32, i32) -> (i32, i32)) -> Vec<(i32, i32)> {
    let mut order = vec![(0, 0), (0, 1), (0, 2), (0, 3), (1, 3), (2, 3), (3, 3), (3, 2), (3, 1)];
    order.extend([(3, 0), (2, 0), (1, 0), (1, 1), (1, 2), (2, 2), (2, 1)]);
    order.into_iter().map(|(column, row)| at(column, row)).collect()
}

/// The work of a page painting one mesh, or why it is refused.
fn mesh_work(kind: i64, space: &str, shapes: &[Vec<(i32, i32)>]) -> Result<u64> {
    let mut doc = Document::with_version("1.7");
    let mesh = mesh_of(&mut doc, kind, space, shapes);
    let resources = dictionary! { "Shading" => dictionary! { "Sh0" => mesh } };
    let pdf = page_with(&mut doc, b"/Sh0 sh\n", resources, dictionary! {});
    let unbounded = Deadline::after_reads(None);
    pixels::measure(&Source::open(&pdf, &Limits::default(), &unbounded)?, &unbounded)
}

#[test]
fn mesh_shadings_are_charged_for_the_pieces_they_are_halved_into() {
    // A patch over the 400 pixel page has 64 by 64 pieces of some 6 pixels, and is accepted.
    let page = mesh_work(7, "DeviceCMYK", &[patch_of(|i, j| (i * 67, j * 67))]).unwrap();
    assert!((4_096 * pixels::PIECE_WORK..1_000_000).contains(&page), "{page}");

    // One control point far away asks for the most pieces, almost all of the box being off the
    // page but a good part of the pieces on it. Ten such patches take seconds to paint.
    let far =
        || patch_of(|i, j| if (i, j) == (3, 3) { (30_000, 30_000) } else { (i * 40, j * 40) });
    let one = mesh_work(7, "DeviceCMYK", &[far()]).unwrap();
    assert!(one > 200_000 * pixels::PIECE_WORK, "{one}");
    let many: Vec<_> = (0..10).map(|_| far()).collect();
    assert!(matches!(mesh_work(7, "DeviceCMYK", &many), Err(RedactionError::LimitExceeded)));

    // So do long thin triangles whose boxes lie mostly off the page.
    let thin = || vec![(0, 0), (30_000, 30_000), (1, 0)];
    let one = mesh_work(4, "DeviceCMYK", &[thin()]).unwrap();
    assert!(one > 10_000 * pixels::PIECE_WORK, "{one}");
    let many: Vec<_> = (0..200).map(|_| thin()).collect();
    assert!(matches!(mesh_work(4, "DeviceCMYK", &many), Err(RedactionError::LimitExceeded)));
}

#[test]
fn meshes_only_the_rasterizer_sees_are_charged_for_their_pieces() {
    let opened = |space: &str, transfer: bool| {
        let mut doc = Document::with_version("1.7");
        let mesh = mesh_of(&mut doc, 4, space, &[vec![(0, 0), (200, 0), (0, 200)]]);
        let cell = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "Pattern", "PatternType" => 1, "PaintType" => 1, "TilingType" => 1,
                "BBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
                "XStep" => 200, "YStep" => 200,
                "Resources" => dictionary! { "Shading" => dictionary! { "Sh0" => mesh } }
            },
            b"/Sh0 sh\n".to_vec(),
        ));
        let mut resources = dictionary! { "Pattern" => dictionary! { "P0" => cell } };
        if transfer {
            let state = dictionary! { "TR" => "Identity" };
            resources.set("ExtGState", dictionary! { "G0" => state });
        }
        let content = b"/Pattern cs /P0 scn 0 0 200 200 re f\n";
        let pdf = page_with(&mut doc, content, resources, dictionary! {});
        Source::open(&pdf, &Limits::default(), &Deadline::after_reads(None)).is_ok()
    };
    // A gray triangle is blended whole, unless a transfer function may apply; a CMYK one is halved.
    assert!(opened("DeviceGray", false));
    assert!(!opened("DeviceGray", true));
    assert!(!opened("DeviceCMYK", false));
}

#[test]
fn deeply_nested_operands_do_not_exhaust_a_small_stack() {
    for content in ["[".repeat(1_000_000), "<<".repeat(500_000)] {
        let mut doc = Document::with_version("1.7");
        let mut contents = Stream::new(dictionary! {}, content.into_bytes());
        contents.compress().unwrap();
        let contents = doc.add_object(contents);
        let pdf = page_with(
            &mut doc,
            b"",
            dictionary! {},
            dictionary! { "Contents" => vec![
                Object::Reference(contents)
            ] },
        );
        // Opening, planning and measuring run in a thread with a 512 KiB stack; reaching the
        // end of the thread, with any answer, shows the nesting was bounded.
        let worker = std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(move || {
                let limits = Limits::default();
                let unbounded = Deadline::after_reads(None);
                let opened = Source::open(&pdf, &limits, &unbounded)
                    .map(|source| pixels::measure(&source, &unbounded).is_ok());
                let planned =
                    plan_redaction(&pdf, &request(json!([{"type":"page","page":1}])), &limits)
                        .is_ok();
                (opened.is_ok(), planned)
            })
            .unwrap();
        assert!(worker.join().is_ok());
    }
}

#[test]
fn inline_images_end_where_the_renderer_ends_them() {
    // The first image's data is `a` and ends at `EI` with no white space before it, as the
    // renderer reads it; a chain of forms follows, then another image.
    let mut doc = Document::with_version("1.7");
    let deep = form_chain(&mut doc, 7);
    let resources = dictionary! { "XObject" => dictionary! { "Fm0" => deep } };
    let content =
        b"BI /W 1 /H 1 /CS /G /BPC 8 ID aEI\n/Fm0 Do\nBI /W 1 /H 1 /CS /G /BPC 8 ID a EI\n";
    refused_when_opened(&page_with(&mut doc, content, resources, dictionary! {}));
}
