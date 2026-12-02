use lopdf::{Document, Object, Stream, dictionary};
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
fn single(commands: &[u8], resources: lopdf::Dictionary, size: i64) -> (Document, Vec<u8>) {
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

fn timed<T>(work: impl FnOnce() -> T) -> (T, std::time::Duration) {
    let start = std::time::Instant::now();
    let result = work();
    (result, start.elapsed())
}

#[test]
fn translucent_page_fills_are_charged_by_area() {
    // 3 000 fills of a 2 000 pt page at 50% opacity: few elements, 16 million pixels each.
    let mut doc = Document::with_version("1.7");
    let state = doc.add_object(dictionary! { "Type" => "ExtGState", "ca" => 0.5 });
    let resources = dictionary! { "ExtGState" => dictionary! { "Half" => state } };
    let commands = "/Half gs 0.2 0.4 0.6 rg\n".to_owned() + &"0 0 2000 2000 re f\n".repeat(3_000);
    let (_, pdf) = single(commands.as_bytes(), resources, 2000);
    let limits = Limits::default();
    let plan = plan_redaction(&pdf, &request(json!([{"type":"page","page":1}])), &limits).unwrap();
    let (applied, elapsed) = timed(|| apply_redaction(&pdf, &plan, &limits));
    assert_eq!(applied, Err(RedactionError::LimitExceeded));
    assert!(elapsed < std::time::Duration::from_secs(3), "{elapsed:?}");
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
    // Three levels of ten expand to about a thousand operators and are accepted.
    let shallow = nested_forms(3, 10, false);
    let plan = plan_redaction(&shallow, &keep, &limits).unwrap();
    assert!(apply_redaction(&shallow, &plan, &limits).is_ok());

    // Seven levels of ten would interpret hundreds of millions of operators from under 4 KB.
    let deep = nested_forms(7, 10, false);
    assert!(deep.len() < 4096, "{}", deep.len());
    let (planned, elapsed) = timed(|| plan_redaction(&deep, &keep, &limits));
    assert!(matches!(planned, Err(RedactionError::LimitExceeded)));
    assert!(elapsed < std::time::Duration::from_secs(1), "{elapsed:?}");
    let rectangles = json!([{"page":1,"x":1,"y":1,"width":5,"height":5}]);
    let (flattened, elapsed) = timed(|| redact_flattened(&deep, &rectangles, &limits));
    assert_eq!(flattened, Err(RedactionError::LimitExceeded.to_string()));
    assert!(elapsed < std::time::Duration::from_secs(1), "{elapsed:?}");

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
    let pdf = slow_page();
    let unbounded = Deadline::start(&RedactionOptions::default().with_maximum_millis(u64::MAX));
    let source = Source::open(&pdf, &Limits::default(), &unbounded).unwrap();
    let page = &source.pdf.pages()[0];
    let cache = hayro::hayro_interpret::InterpreterCache::new();
    let mut glyphs = usize::MAX;
    assert!(
        index::scan(page, source.sizes[0], &cache, true, false, &mut glyphs, &unbounded).is_ok()
    );

    let soon = || Deadline::start(&RedactionOptions::default().with_maximum_millis(2));
    let deadline = soon();
    let scanned = index::scan(page, source.sizes[0], &cache, true, false, &mut glyphs, &deadline);
    assert!(matches!(scanned, Err(RedactionError::TimeLimitExceeded)));
    let deadline = soon();
    assert_eq!(
        pixels::write(&source, &[], &Limits::default(), false, &deadline),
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
