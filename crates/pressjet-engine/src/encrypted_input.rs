//! Every operation that rewrites a PDF refuses an encrypted one, empty user password included.

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::{Value, json};

use crate::envelope::{EnvelopeError, FieldInput, KeyRing, prepare_pdf};
use crate::flow::draw_flow;
use crate::merge::ENCRYPTED_PDF;
use crate::sign::{Identity, Signer};
use crate::{
    ApprovalChain, FormError, Limits, RedactionError, SigningMark, StampError, export_form_values,
    flatten_form, import_form_values, merge_documents, merge_pdf_slices, plan_redaction, sign_pdf,
};

// Encrypted with an empty user password and a well-formed cross-reference table, so lopdf opens
// it by decrypting.
const ENCRYPTED: &[u8] = include_bytes!("../../../spec/fixtures/stamp/empty-password.pdf");
const PLAIN: &[u8] = include_bytes!("../../../spec/fixtures/stamp/reportlab.pdf");
const SIGNER_P12: &[u8] = include_bytes!("../../../spec/fixtures/test-signer.p12");

fn signer() -> Signer {
    Signer {
        identity: Identity::from_pkcs12(SIGNER_P12, "pressjet-test").unwrap(),
        location: String::new(),
        contact: String::new(),
    }
}

/// An unsigned PDF with one filled text field, which the form operations accept.
fn plain_form() -> Vec<u8> {
    let field = json!({
        "kind": "text", "name": "applicant", "label": "Applicant", "value": "Ana",
        "style": {"width": 162, "height": 28}
    });
    let layout = json!({ "type": "document", "properties": {}, "children": [{
        "type": "page", "properties": {}, "children": [
            {"type": "field", "properties": field, "children": []}
        ]
    }] });
    crate::generate(Some(&layout), None, &Limits::default()).unwrap()
}

fn keys() -> KeyRing {
    let key = URL_SAFE_NO_PAD.encode([1u8; 32]);
    KeyRing::from_json(format!(r#"{{"current":"a","keys":{{"a":"{key}"}}}}"#).as_bytes()).unwrap()
}

fn encrypted() -> Result<Vec<u8>, String> {
    Err(ENCRYPTED_PDF.to_string())
}

#[test]
fn merge_refuses_an_encrypted_input() {
    let limits = Limits::default();
    assert!(merge_documents(&[PLAIN.to_vec(), PLAIN.to_vec()], &limits).is_ok());
    assert_eq!(merge_documents(&[PLAIN.to_vec(), ENCRYPTED.to_vec()], &limits), encrypted());
    assert_eq!(merge_pdf_slices(&[ENCRYPTED, PLAIN], &limits), encrypted());
    // A damaged input keeps the plain refusal.
    assert_eq!(merge_pdf_slices(&[b"%PDF-1.7 damaged", PLAIN], &limits), Err("Invalid PDF".into()));
}

#[test]
fn draw_refuses_an_encrypted_appended_pdf() {
    let limits = Limits::default();
    let flow = json!({
        "page": { "width": 200, "height": 300, "margin": 20 },
        "defaults": { "size": 12, "gap": 18 },
        "commands": [{ "type": "page" }]
    });
    let appended = |pdf: &[u8]| -> Value { json!([STANDARD.encode(pdf)]) };
    assert!(draw_flow(Some(&flow), Some(&appended(PLAIN)), &limits).is_ok());
    assert_eq!(draw_flow(Some(&flow), Some(&appended(ENCRYPTED)), &limits), encrypted());
}

#[test]
fn sign_refuses_an_encrypted_input() {
    let details =
        json!({ "name": "Ada", "reason": "Approval", "signingTime": "2026-12-02T11:00:00Z" });
    let signed = sign_pdf(PLAIN, Some(&details), &signer());
    assert!(signed.is_ok(), "{:?}", signed.err());
    assert_eq!(sign_pdf(ENCRYPTED, Some(&details), &signer()), encrypted());
    assert!(ApprovalChain::new(PLAIN.to_vec(), Limits::default()).is_ok());
    assert_eq!(
        ApprovalChain::new(ENCRYPTED.to_vec(), Limits::default()).err(),
        Some(ENCRYPTED_PDF.to_string())
    );
}

#[test]
fn envelope_prepare_refuses_an_encrypted_input() {
    let signature = |role: &str, y: f32| FieldInput {
        role: role.into(),
        mark: SigningMark::Signature,
        page: 1,
        x: 40.0,
        y,
        width: 200.0,
        height: 30.0,
    };
    let fields = [signature("cliente", 40.0), signature("empresa", 100.0)];
    let limits = Limits::default();
    let plain = prepare_pdf(PLAIN, &fields, [9; 24], &keys(), &limits);
    assert!(plain.is_ok(), "{:?}", plain.err());
    assert_eq!(
        prepare_pdf(ENCRYPTED, &fields, [9; 24], &keys(), &limits).err(),
        Some(EnvelopeError::Document(StampError::InvalidPdf))
    );
}

#[test]
fn forms_refuse_an_encrypted_input() {
    let limits = Limits::default();
    let form = plain_form();
    let values = json!({ "version": 1, "values": { "applicant": "Luis" } });
    assert!(export_form_values(&form, &limits).is_ok());
    assert!(import_form_values(&form, &values, &limits).is_ok());
    assert!(flatten_form(&form, &limits).is_ok());
    assert_eq!(export_form_values(ENCRYPTED, &limits), Err(FormError::InvalidPdf));
    assert_eq!(import_form_values(ENCRYPTED, &values, &limits), Err(FormError::InvalidPdf));
    assert_eq!(flatten_form(ENCRYPTED, &limits), Err(FormError::InvalidPdf));
}

#[test]
fn redaction_refuses_an_encrypted_input() {
    let limits = Limits::default();
    let request = json!({ "version": 1, "selectors": [], "scrubMetadata": true });
    assert!(plan_redaction(PLAIN, &request, &limits).is_ok());
    assert_eq!(
        plan_redaction(ENCRYPTED, &request, &limits).err(),
        Some(RedactionError::InvalidPdf)
    );
}

#[test]
fn overlay_refuses_an_encrypted_input() {
    let limits = Limits::default();
    let text = json!({ "type": "text", "properties": {}, "children": ["VOIDED"] });
    let marks = json!([{ "pages": "all", "width": 200, "height": 60, "content": text }]);
    let overlay = |pdf: &[u8]| {
        crate::overlay_pdf(pdf, Some(&marks), &limits, |layout| {
            crate::generate(Some(layout), None, &limits)
        })
    };
    assert!(overlay(PLAIN).is_ok());
    assert_eq!(overlay(ENCRYPTED), encrypted());
}
