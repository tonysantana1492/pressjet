//! The pilot's worker seal (`Operation::SealSigning`) paints through the stamp code.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::documents::dark_pixels;
use crate::envelope::SigningField;
use crate::limits::Limits;
use crate::operation::Operation;
use crate::sign::{Identity, Signer};
use crate::stamp::tests::shown;

const TEMPLATE: &[u8] = include_bytes!("../../../../../examples/signing/servicio.template.json");
const SIGNER_P12: &[u8] = include_bytes!("../../../../../spec/fixtures/test-signer.p12");

fn signer() -> Signer {
    Signer {
        identity: Identity::from_pkcs12(SIGNER_P12, "pressjet-test").unwrap(),
        location: String::new(),
        contact: String::new(),
    }
}

fn unbundle(bytes: &[u8]) -> (&[u8], &[u8]) {
    let size = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
    (&bytes[4..4 + size], &bytes[4 + size..])
}

fn evidence_json(cms: &[u8]) -> Value {
    (0..cms.len())
        .filter(|&at| cms[at] == b'{')
        .find_map(|at| {
            serde_json::Deserializer::from_slice(&cms[at..])
                .into_iter::<Value>()
                .next()?
                .ok()
                .filter(|value| value.get("format").is_some())
        })
        .unwrap()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|window| window == needle)
}

#[test]
fn the_pilot_seal_still_places_names_in_their_boxes() {
    let template: Value = serde_json::from_slice(TEMPLATE).unwrap();
    let body =
        serde_json::to_vec(&json!([template, {"data": {"clausulas": "Clause one."}}])).unwrap();
    let limits = Limits::default();
    let bundle = crate::signing_flow::prepare(&body, &limits).unwrap();
    let (report, pdf) = unbundle(&bundle);
    let report: Value = serde_json::from_slice(report).unwrap();
    let fields: Vec<SigningField> = serde_json::from_value(report["fields"].clone()).unwrap();
    assert_eq!(fields.len(), 2);
    let digest = |bytes: &[u8]| {
        Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect::<String>()
    };
    let evidence = json!({
        "format": "pressjet-signing-evidence-v1",
        "project": "proj_test",
        "envelopeId": "env_1",
        "revisionId": "rev_1",
        "templateId": "servicio",
        "templateSha256": digest(TEMPLATE),
        "originalPdfSha256": digest(pdf),
        "sealedAt": "2026-12-02T11:00:00.750Z",
        "fields": fields,
        "acceptances": [
            {"role": "cliente", "action": "accept", "name": "Ada Client", "initials": "AC"},
            {"role": "empresa", "action": "accept", "name": "Bob Company", "initials": "BC"},
        ],
    });
    let request = json!([
        {"evidence": evidence, "pages": [{"width": 595.0, "height": 842.0}]},
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, pdf),
    ]);
    let sealed = crate::run(
        Operation::SealSigning,
        &serde_json::to_vec(&request).unwrap(),
        &limits,
        Some(&signer()),
    )
    .unwrap();
    let (signed_evidence, final_pdf) = unbundle(&sealed);

    let sealed_evidence = evidence_json(signed_evidence);
    assert_eq!(sealed_evidence["format"], "pressjet-signing-evidence-v1");
    let mut expected: Vec<&str> =
        evidence.as_object().unwrap().keys().map(String::as_str).collect();
    expected.push("finalPdfSha256");
    expected.sort_unstable();
    let mut got: Vec<&str> =
        sealed_evidence.as_object().unwrap().keys().map(String::as_str).collect();
    got.sort_unstable();
    assert_eq!(got, expected);
    assert_eq!(sealed_evidence["project"], "proj_test");
    assert!(final_pdf.starts_with(b"%PDF-"));

    let before = shown(pdf, 1.0);
    let after = shown(final_pdf, 1.0);
    for field in &fields {
        assert!(
            dark_pixels(&after, field) > dark_pixels(&before, field) + 20,
            "no name inside {}",
            field.anchor_id
        );
    }
    assert!(!contains(final_pdf, b"PressJetAcceptance"));
}

#[test]
fn the_pilot_seal_refuses_fields_and_names_it_always_refused() {
    let template: Value = serde_json::from_slice(TEMPLATE).unwrap();
    let body =
        serde_json::to_vec(&json!([template, {"data": {"clausulas": "Clause one."}}])).unwrap();
    let limits = Limits::default();
    let bundle = crate::signing_flow::prepare(&body, &limits).unwrap();
    let (report, pdf) = unbundle(&bundle);
    let report: Value = serde_json::from_slice(report).unwrap();
    let digest = Sha256::digest(pdf).iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let seal = |fields: Value, acceptances: Value| {
        let request = json!([
            {"evidence": {
                "format": "pressjet-signing-evidence-v1", "project": "proj_test",
                "originalPdfSha256": digest, "sealedAt": "2026-12-02T11:00:00.750Z",
                "fields": fields, "acceptances": acceptances,
            }, "pages": [{"width": 595.0, "height": 842.0}]},
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, pdf),
        ]);
        crate::run(
            Operation::SealSigning,
            &serde_json::to_vec(&request).unwrap(),
            &limits,
            Some(&signer()),
        )
    };
    let people = |initials: &str| {
        json!([
            {"role": "cliente", "action": "accept", "name": "Ada Client", "initials": initials},
            {"role": "empresa", "action": "accept", "name": "Bob Company", "initials": "BC"},
        ])
    };
    let fields = report["fields"].clone();
    assert!(seal(fields.clone(), people("AC")).is_ok());

    // Initials are only for initials boxes; add one to the first role to check the 12 cap.
    let mut with_initials = fields.as_array().unwrap().clone();
    let mut box_ = with_initials[0].clone();
    box_["mark"] = json!("initials");
    box_["anchorId"] = json!("sig:cliente:initials:f9");
    box_["width"] = json!(120.0);
    with_initials.insert(1, box_);
    let with_initials = Value::Array(with_initials);
    assert!(seal(with_initials.clone(), people("ABCDEFGHIJKL")).is_ok());
    assert!(seal(with_initials, people("ABCDEFGHIJKLM")).is_err());

    let mut narrow = fields.as_array().unwrap().clone();
    narrow[0]["width"] = json!(90.0);
    assert!(seal(Value::Array(narrow), people("AC")).is_err());
}
