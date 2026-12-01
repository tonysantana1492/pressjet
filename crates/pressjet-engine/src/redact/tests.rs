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
