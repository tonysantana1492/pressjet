//! Every operation that rewrites a PDF refuses an encrypted one, empty user password included.

use serde_json::json;

use crate::sign::{Identity, Signer};
use crate::{
    ApprovalChain, Limits, export_form_values, flatten_form, import_form_values, merge_documents,
    merge_pdf_slices, plan_redaction, sign_pdf,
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

#[test]
fn merge_refuses_an_encrypted_input() {
    let limits = Limits::default();
    assert!(merge_documents(&[PLAIN.to_vec(), PLAIN.to_vec()], &limits).is_ok());
    assert_eq!(
        merge_documents(&[PLAIN.to_vec(), ENCRYPTED.to_vec()], &limits),
        Err("Invalid PDF".to_string())
    );
    assert_eq!(merge_pdf_slices(&[ENCRYPTED, PLAIN], &limits), Err("Invalid PDF".to_string()));
}

#[test]
fn sign_refuses_an_encrypted_input() {
    let details =
        json!({ "name": "Ada", "reason": "Approval", "signingTime": "2026-12-02T11:00:00Z" });
    let signed = sign_pdf(PLAIN, Some(&details), &signer());
    assert!(signed.is_ok(), "{:?}", signed.err());
    assert_eq!(sign_pdf(ENCRYPTED, Some(&details), &signer()), Err("Invalid PDF".to_string()));
    assert!(ApprovalChain::new(PLAIN.to_vec(), Limits::default()).is_ok());
    assert_eq!(
        ApprovalChain::new(ENCRYPTED.to_vec(), Limits::default()).err(),
        Some("Invalid PDF".to_string())
    );
}

#[test]
fn forms_refuse_an_encrypted_input() {
    let limits = Limits::default();
    let values = json!({ "version": 1, "values": {} });
    assert!(export_form_values(PLAIN, &limits).is_ok());
    assert!(export_form_values(ENCRYPTED, &limits).is_err());
    assert!(import_form_values(ENCRYPTED, &values, &limits).is_err());
    assert!(flatten_form(ENCRYPTED, &limits).is_err());
}

#[test]
fn redaction_refuses_an_encrypted_input() {
    let limits = Limits::default();
    let request = json!({ "version": 1, "selectors": [], "scrubMetadata": true });
    assert!(plan_redaction(PLAIN, &request, &limits).is_ok());
    assert!(plan_redaction(ENCRYPTED, &request, &limits).is_err());
}
