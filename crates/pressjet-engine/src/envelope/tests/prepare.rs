use serde_json::json;

use super::support;
use crate::envelope::canonical::{check_revision, sha256_hex};
use crate::envelope::{
    EnvelopeError, FieldInput, RevisionSource, SigningMark, TemplateInput, prepare_pdf,
    prepare_template,
};
use crate::limits::Limits;
use crate::stamp::tests::{build, form_fixture, signed_fixture};

const TEMPLATE: &[u8] = include_bytes!("../../../../../examples/signing/servicio.template.json");
const CHROME: &[u8] = include_bytes!("../../../../../spec/fixtures/stamp/chrome.pdf");
const EMPTY_PASSWORD: &[u8] =
    include_bytes!("../../../../../spec/fixtures/stamp/empty-password.pdf");
const REVISION_ID: [u8; 24] = [7; 24];

fn field(role: &str, mark: SigningMark, page: usize, x: f32, y: f32, w: f32, h: f32) -> FieldInput {
    FieldInput { role: role.into(), mark, page, x, y, width: w, height: h }
}

fn signature(role: &str, y: f32) -> FieldInput {
    field(role, SigningMark::Signature, 1, 50.0, y, 200.0, 30.0)
}

fn code(result: Result<impl std::fmt::Debug, EnvelopeError>) -> &'static str {
    result.unwrap_err().code()
}

fn own(fields: &[FieldInput], pdf: &[u8]) -> Result<crate::envelope::Revision, EnvelopeError> {
    prepare_pdf(pdf, fields, REVISION_ID, &support::keys(), &Limits::default())
}

/// A 612x792 page that carries `/Rotate 90`, so it is shown as 792x612.
fn rotated() -> Vec<u8> {
    build(90, 1.0, |doc, _| {
        let id = *doc.get_pages().values().next().unwrap();
        let page = doc.get_dictionary_mut(id).unwrap();
        page.set("MediaBox", vec![0.into(), 0.into(), 612.into(), 792.into()]);
        page.remove(b"CropBox");
    })
}

fn letter() -> Vec<u8> {
    build(0, 1.0, |doc, _| {
        let id = *doc.get_pages().values().next().unwrap();
        let page = doc.get_dictionary_mut(id).unwrap();
        page.set("MediaBox", vec![0.into(), 0.into(), 612.into(), 792.into()]);
        page.remove(b"CropBox");
    })
}

#[test]
fn a_template_revision_matches_the_pilot_fields() {
    let data = json!({"clausulas": "Pay on time."});
    let input = TemplateInput {
        template_id: "servicio",
        template: TEMPLATE,
        expected_sha256: None,
        data: &data,
        revision_id: REVISION_ID,
    };
    let keys = support::keys();
    let prepared = prepare_template(&input, &keys, &Limits::default()).unwrap();
    let revision = &prepared.revision;
    let roles: Vec<_> = revision.fields.iter().map(|f| f.role.as_str()).collect();
    assert_eq!(roles, ["cliente", "empresa"]);
    assert_eq!(revision.source, RevisionSource::Template);
    assert_eq!(revision.template_id.as_deref(), Some("servicio"));
    assert_eq!(revision.template_sha256.as_deref(), Some(sha256_hex(TEMPLATE).as_str()));
    assert_eq!(revision.pdf_sha256, sha256_hex(&prepared.pdf));
    assert_eq!(revision.id.len(), 32);
    assert_eq!(revision.pages.len(), 1);
    assert!((revision.pages[0].width - 595.28).abs() < 0.01);
    check_revision(revision, &keys).unwrap();
}

#[test]
fn template_hash_mismatch_and_bad_hash_are_named() {
    let data = json!({"clausulas": "x"});
    let run = |expected: &str| {
        let input = TemplateInput {
            template_id: "servicio",
            template: TEMPLATE,
            expected_sha256: Some(expected),
            data: &data,
            revision_id: REVISION_ID,
        };
        prepare_template(&input, &support::keys(), &Limits::default())
    };
    assert_eq!(code(run(&"0".repeat(64))), "template_changed");
    assert_eq!(code(run("ABC")), "invalid_template_sha256");
    assert_eq!(code(run(&"A".repeat(64))), "invalid_template_sha256");
    assert!(run(&sha256_hex(TEMPLATE)).is_ok());
}

#[test]
fn template_failures_are_named() {
    let data = json!({"clausulas": "x"});
    let run = |template: &[u8]| {
        let input = TemplateInput {
            template_id: "t",
            template,
            expected_sha256: None,
            data: &data,
            revision_id: REVISION_ID,
        };
        prepare_template(&input, &support::keys(), &Limits::default())
    };
    assert_eq!(code(run(b"not json")), "incompatible_template");
    let conformance = std::str::from_utf8(TEMPLATE).unwrap().replacen(
        r#""title": "Service agreement""#,
        r#""title": "S", "conformance": "pdf-a-2b""#,
        1,
    );
    assert_eq!(code(run(conformance.as_bytes())), "incompatible_template");
    let no_boxes = std::str::from_utf8(TEMPLATE).unwrap().replace("sig:", "x:");
    assert_eq!(code(run(no_boxes.as_bytes())), "incompatible_template");
}

#[test]
fn an_own_pdf_is_hashed_as_received() {
    let fields = [signature("cliente", 100.0), signature("empresa", 200.0)];
    let revision = own(&fields, CHROME).unwrap();
    assert_eq!(revision.pdf_sha256, sha256_hex(CHROME));
    assert_eq!(revision.source, RevisionSource::Pdf);
    assert!(revision.template_id.is_none() && revision.template_sha256.is_none());
    let anchors: Vec<_> = revision.fields.iter().map(|f| f.anchor_id.as_str()).collect();
    assert_eq!(anchors, ["sig:cliente:signature:f1", "sig:empresa:signature:f2"]);
    assert_eq!(revision.id.len(), 32);
    check_revision(&revision, &support::keys()).unwrap();
}

#[test]
fn negative_zero_coordinates_survive_storage() {
    // A field at the page corner sent as `-0.0`, which PostgreSQL `jsonb` and JavaScript read
    // back as `0`.
    let fields = [
        field("cliente", SigningMark::Signature, 1, -0.0, -0.0, 200.0, 30.0),
        signature("empresa", 200.0),
    ];
    let revision = own(&fields, CHROME).unwrap();
    let corner = &revision.fields[0];
    assert!(corner.x.is_sign_positive() && corner.y.is_sign_positive());
    let text = String::from_utf8(revision.to_json()).unwrap();
    assert!(!text.contains(":-0"), "{text}");
    // A store that answers `0` for every zero, and one that kept a `-0`, both read back sealed.
    let envelope = support::opened_from(&revision, 2);
    let stored = String::from_utf8(envelope.to_json()).unwrap();
    assert!(stored.contains(r#""x":0.0,"y":0.0,"#), "{stored}");
    for spelling in ["0", "-0", "-0.0", "0e0"] {
        let respelled =
            stored.replace(r#""x":0.0,"y":0.0,"#, &format!(r#""x":{spelling},"y":{spelling},"#));
        let back = crate::envelope::Envelope::parse(respelled.as_bytes()).unwrap();
        crate::envelope::canonical::check_envelope(&back, &support::keys()).unwrap();
        check_revision(&back.revision, &support::keys()).unwrap();
        assert_eq!(back, envelope, "{spelling}");
    }
}

#[test]
fn own_pdf_fields_follow_the_displayed_page() {
    let pdf = rotated();
    let wide = |x, w| {
        [
            field("cliente", SigningMark::Signature, 1, x, 100.0, w, 30.0),
            signature("empresa", 300.0),
        ]
    };
    let revision = own(&wide(600.0, 150.0), &pdf).unwrap();
    assert_eq!((revision.pages[0].width, revision.pages[0].height), (792.0, 612.0));
    assert_eq!(code(own(&wide(700.0, 150.0), &pdf)), "signing_field_invalid");
}

#[test]
fn own_pdf_fields_get_the_template_rules() {
    let pdf = letter();
    let two = || vec![signature("cliente", 100.0), signature("empresa", 200.0)];
    assert!(own(&two(), &pdf).is_ok());
    let bad = |mutate: &dyn Fn(&mut Vec<FieldInput>)| {
        let mut fields = two();
        mutate(&mut fields);
        let error = own(&fields, &pdf).unwrap_err();
        assert_eq!(error.code(), "signing_field_invalid", "{error:?}");
    };
    bad(&|f| f[1].role = "boss".into());
    bad(&|f| f[1].role = "signer-01".into());
    bad(&|f| f[1].role = "signer-33".into());
    bad(&|f| drop(f.pop()));
    bad(&|f| {
        f[0].role = "signer-1".into();
        f[1].role = "signer-3".into();
    });
    bad(&|f| f[1].mark = SigningMark::Initials);
    bad(&|f| f[1].y = 110.0);
    bad(&|f| f[0].width = 99.0);
    bad(&|f| {
        f.push(field("empresa", SigningMark::Initials, 1, 300.0, 100.0, 43.0, 20.0));
    });
    bad(&|f| f[0].height = 19.0);
    bad(&|f| f[0].page = 0);
    bad(&|f| f[0].page = 2);
    bad(&|f| f[0].x = f32::NAN);
    bad(&|f| f[0].width = f32::INFINITY);
    bad(&|f| f[0].x = 500.0);
    bad(&|f| {
        f.clear();
        f.push(signature("signer-1", 0.0));
        for index in 0..256 {
            let (row, column) = (index / 13, index % 13);
            f.push(field(
                "signer-1",
                SigningMark::Initials,
                1,
                column as f32 * 46.0,
                40.0 + row as f32 * 20.0,
                44.0,
                20.0,
            ));
        }
    });
    let mut small = vec![field("signer-1", SigningMark::Signature, 1, 0.0, 0.0, 100.0, 20.0)];
    small.push(field("signer-1", SigningMark::Initials, 1, 110.0, 0.0, 44.0, 20.0));
    assert!(own(&small, &pdf).is_ok());
}

#[test]
fn own_pdfs_that_cannot_be_stamped_are_refused() {
    let fields = [signature("cliente", 100.0), signature("empresa", 200.0)];
    assert_eq!(code(own(&fields, &signed_fixture())), "pdf_already_signed");
    assert_eq!(code(own(&fields, &form_fixture())), "pdf_has_form_fields");
    assert_eq!(code(own(&fields, EMPTY_PASSWORD)), "invalid_document");
}

#[test]
fn field_input_reads_camel_case_and_refuses_unknown_members() {
    let ok: FieldInput = serde_json::from_value(
        json!({"role":"cliente","mark":"signature","page":1,"x":1,"y":2,"width":100,"height":20}),
    )
    .unwrap();
    assert_eq!(ok.role, "cliente");
    assert!(
        serde_json::from_value::<FieldInput>(json!({"role":"cliente","mark":"signature","page":1,"x":1,"y":2,"width":100,"height":20,"z":1})).is_err()
    );
}
