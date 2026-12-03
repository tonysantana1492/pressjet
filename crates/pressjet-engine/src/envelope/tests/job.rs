//! The ten operations as worker jobs, driven with JSON built by hand.

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::{Value, json};

use super::support::{self, keys};
use crate::envelope::job::run_job;
use crate::limits::Limits;
use crate::sign::{Identity, Signer};
use crate::stamp::tests::png;

const TEMPLATE: &str = include_str!("../../../../../examples/signing/servicio.template.json");
const SIGNER_P12: &[u8] = include_bytes!("../../../../../spec/fixtures/test-signer.p12");

fn signer() -> Signer {
    Signer {
        identity: Identity::from_pkcs12(SIGNER_P12, "pressjet-test").unwrap(),
        location: String::new(),
        contact: String::new(),
    }
}

fn revision_id() -> String {
    URL_SAFE_NO_PAD.encode([7u8; 24])
}

fn call(body: &Value, signer: Option<&Signer>) -> Value {
    let bytes = run_job(&serde_json::to_vec(body).unwrap(), &Limits::default(), signer, &keys());
    serde_json::from_slice(&bytes).unwrap()
}

fn job(operation: &str, now: &str, input: Value) -> Value {
    json!({"operation": operation, "now": now, "input": input})
}

fn ok(result: Value) -> Value {
    assert!(result.get("error").is_none(), "unexpected error: {result}");
    result["ok"].clone()
}

fn refused(result: &Value) -> (&str, u64) {
    let error = &result["error"];
    (
        error["code"].as_str().unwrap_or_else(|| panic!("no error: {result}")),
        error["status"].as_u64().unwrap(),
    )
}

fn pdf_text(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

fn two_signature_fields() -> Value {
    json!([
        {"role": "cliente", "mark": "signature", "page": 1, "x": 50, "y": 20, "width": 200, "height": 20},
        {"role": "empresa", "mark": "signature", "page": 1, "x": 50, "y": 44, "width": 200, "height": 20},
    ])
}

fn prepared_revision() -> Value {
    let mut body = job(
        "prepare",
        "2026-12-02T09:59:00.000Z",
        json!({"pdf": pdf_text(&support::letter()), "fields": two_signature_fields()}),
    );
    body["revisionId"] = json!(revision_id());
    ok(call(&body, None))["revision"].clone()
}

fn invite_token(transition: &Value, email: &str) -> String {
    transition["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|effect| effect["kind"] == "invite" && effect["email"] == email)
        .unwrap_or_else(|| panic!("no invitation for {email}"))["token"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn decision_for(view: &Value, name: &str, prior: Option<&str>) -> Value {
    json!({
        "action": "accept",
        "name": name,
        "revisionId": view["revisionId"],
        "pdfSha256": view["pdfSha256"],
        "priorAcceptanceId": prior,
        "consentVersion": view["consentVersion"],
        "consent": true,
    })
}

#[test]
fn a_whole_flow_runs_through_jobs() {
    let signer = signer();
    let mut events: Vec<Value> = Vec::new();
    let revision = prepared_revision();

    let opened = ok(call(
        &job(
            "open",
            "2026-12-02T10:00:00.000Z",
            json!({"revision": revision, "recipients": ["a@example.test", "b@example.test"]}),
        ),
        None,
    ));
    events.extend(opened["events"].as_array().unwrap().clone());
    let mut envelope = opened["envelope"].clone();
    let first_token = invite_token(&opened, "a@example.test");

    let view = ok(call(
        &job(
            "view",
            "2026-12-02T10:01:00.000Z",
            json!({"envelope": envelope, "token": first_token}),
        ),
        None,
    ));
    assert_eq!(view["role"], "cliente");
    assert_eq!(view["status"], "open");

    let decided = ok(call(
        &job(
            "decide",
            "2026-12-02T10:02:00.000Z",
            json!({
                "envelope": envelope,
                "token": first_token,
                "decision": decision_for(&view, "Ana Ruiz", None),
                "client": {"ipAddress": "203.0.113.9", "userAgent": "Mozilla/5.0"},
            }),
        ),
        None,
    ));
    let receipt_id = decided["receipt"]["receiptId"].as_str().unwrap().to_owned();
    let transition = &decided["transition"];
    events.extend(transition["events"].as_array().unwrap().clone());
    envelope = transition["envelope"].clone();
    let second_token = invite_token(transition, "b@example.test");

    let view = ok(call(
        &job(
            "view",
            "2026-12-02T10:03:00.000Z",
            json!({"envelope": envelope, "token": second_token}),
        ),
        None,
    ));
    assert_eq!(view["priorAcceptance"]["receiptId"], receipt_id);
    let drawn = png(40, 20, [255, 0, 0, 255]);
    let decided = ok(call(
        &job(
            "decide",
            "2026-12-02T10:04:00.000Z",
            json!({
                "envelope": envelope,
                "token": second_token,
                "decision": decision_for(&view, "Luis Prado", Some(&receipt_id)),
                "signatureImage": pdf_text(&drawn),
            }),
        ),
        None,
    ));
    let transition = &decided["transition"];
    events.extend(transition["events"].as_array().unwrap().clone());
    envelope = transition["envelope"].clone();
    assert_eq!(envelope["status"], "finalizing");

    let sealed = ok(call(
        &job(
            "seal",
            "2026-12-02T11:00:00.000Z",
            json!({
                "envelope": envelope,
                "pdf": pdf_text(&support::letter()),
                "images": [pdf_text(&drawn)],
            }),
        ),
        Some(&signer),
    ));
    let pdf = STANDARD.decode(sealed["pdf"].as_str().unwrap()).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(!STANDARD.decode(sealed["evidence"].as_str().unwrap()).unwrap().is_empty());
    events.extend(sealed["transition"]["events"].as_array().unwrap().clone());
    envelope = sealed["transition"]["envelope"].clone();
    assert_eq!(envelope["status"], "available");

    let voided = ok(call(
        &job(
            "void",
            "2026-12-03T09:00:00.000Z",
            json!({"envelope": envelope, "reason": "Signed by mistake"}),
        ),
        None,
    ));
    events.extend(voided["events"].as_array().unwrap().clone());
    envelope = voided["envelope"].clone();
    assert_eq!(envelope["status"], "voided");

    let copy = ok(call(
        &job(
            "void-copy",
            "2026-12-03T09:01:00.000Z",
            json!({"envelope": envelope, "pdf": sealed["pdf"], "label": "VOID"}),
        ),
        Some(&signer),
    ));
    assert!(STANDARD.decode(copy["pdf"].as_str().unwrap()).unwrap().starts_with(b"%PDF-"));

    let owed =
        ok(call(&job("effects", "2026-12-03T09:02:00.000Z", json!({"envelope": envelope})), None));
    assert!(owed["effects"].is_array());

    let verified = ok(call(
        &job("verify", "2026-12-03T09:02:00.000Z", json!({"envelope": envelope, "events": events})),
        None,
    ));
    assert_eq!(verified, json!({"valid": true}));
}

#[test]
fn a_template_is_prepared_from_the_job() {
    let sha = crate::envelope::canonical::sha256_hex(TEMPLATE.as_bytes());
    let mut body = job(
        "prepare",
        "2026-12-02T09:59:00.000Z",
        json!({"templateId": "servicio", "templateSha256": sha, "data": {"clausulas": "Pay."}}),
    );
    body["revisionId"] = json!(revision_id());
    body["template"] = json!({"id": "servicio", "bytes": TEMPLATE});
    let prepared = ok(call(&body, None));
    assert_eq!(prepared["revision"]["templateSha256"], sha);
    let pdf = STANDARD.decode(prepared["pdf"].as_str().unwrap()).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));

    body["input"]["templateSha256"] = json!("0".repeat(64));
    let result = call(&body, None);
    assert_eq!(refused(&result), ("template_changed", 409));
}

#[test]
fn signing_errors_keep_their_codes_and_details() {
    let revision = prepared_revision();
    let recipients: Vec<String> = (0..33).map(|n| format!("s{n}@example.test")).collect();
    let result = call(
        &job(
            "open",
            "2026-12-02T10:00:00.000Z",
            json!({"revision": revision, "recipients": recipients}),
        ),
        None,
    );
    assert_eq!(refused(&result), ("signer_count_invalid", 422));
    assert_eq!(result["error"]["details"]["max"], 32);

    let mut tampered: Value = serde_json::from_slice(&support::fresh_envelope().to_json()).unwrap();
    tampered["status"] = json!("revoked");
    let result =
        call(&job("effects", "2026-12-02T10:00:00.000Z", json!({"envelope": tampered})), None);
    assert_eq!(refused(&result), ("envelope_seal_invalid", 422));
    assert!(result["error"].get("details").is_none());

    let (envelope, mut events) = support::four_events();
    events.remove(1);
    let events: Vec<Value> =
        events.iter().map(|event| serde_json::from_slice(&event.to_json()).unwrap()).collect();
    let envelope: Value = serde_json::from_slice(&envelope.to_json()).unwrap();
    let result = call(
        &job("verify", "2026-12-02T10:00:00.000Z", json!({"envelope": envelope, "events": events})),
        None,
    );
    assert_eq!(refused(&result), ("event_chain_broken", 422));
    assert_eq!(result["error"]["details"]["seq"], 2);

    let result = call(
        &job(
            "seal",
            "2026-12-02T10:00:00.000Z",
            json!({"envelope": envelope, "pdf": pdf_text(&support::letter())}),
        ),
        None,
    );
    assert_eq!(refused(&result), ("signing_not_configured", 501));
}

#[test]
fn bad_input_is_an_invalid_request() {
    let envelope: Value = serde_json::from_slice(&support::fresh_envelope().to_json()).unwrap();
    let now = "2026-12-02T10:00:00.000Z";
    let mut prepare_both = job(
        "prepare",
        now,
        json!({"templateId": "servicio", "pdf": pdf_text(&support::letter()), "fields": []}),
    );
    prepare_both["revisionId"] = json!(revision_id());
    let mut short_id =
        job("prepare", now, json!({"pdf": pdf_text(&support::letter()), "fields": []}));
    short_id["revisionId"] = json!(URL_SAFE_NO_PAD.encode([1u8; 12]));
    let bodies = [
        job("effects", now, json!({"envelope": envelope, "extra": 1})),
        job("seal", now, json!({"envelope": envelope, "pdf": "***not base64***"})),
        prepare_both,
        short_id,
        job("sign-everything", now, json!({})),
        job("effects", "yesterday", json!({"envelope": envelope})),
    ];
    for body in bodies {
        let result = call(&body, Some(&signer()));
        assert_eq!(refused(&result), ("invalid_request", 400), "{body}");
        assert!(result["error"]["details"].is_string());
    }
    let garbage = run_job(b"not json", &Limits::default(), None, &keys());
    let garbage: Value = serde_json::from_slice(&garbage).unwrap();
    assert_eq!(refused(&garbage), ("invalid_request", 400));
}

#[test]
fn a_refused_input_never_echoes_what_the_client_sent() {
    let now = "2026-12-02T10:00:00.000Z";
    let revision = prepared_revision();
    // The recipients are a string where a list belongs: serde would quote the address.
    let result = call(
        &job("open", now, json!({"revision": revision, "recipients": "ana@example.test"})),
        None,
    );
    assert_eq!(refused(&result), ("invalid_request", 400));
    let details = result["error"]["details"].as_str().unwrap();
    assert!(!details.contains("ana@example.test"), "{details}");
    assert_eq!(details, "The open input has a member of the wrong type or value");

    // A member name is kept, capped, because it names no value.
    let result = call(&job("effects", now, json!({})), None);
    assert_eq!(result["error"]["details"], "missing field `envelope`");
    let result = call(&job("effects", now, json!({"extra": "secret@example.test"})), None);
    assert_eq!(result["error"]["details"], "unknown field `extra`");
    let long = "x".repeat(200);
    let result = call(&job("effects", now, json!({long.clone(): 1})), None);
    let details = result["error"]["details"].as_str().unwrap();
    assert!(details.starts_with("unknown field `xxxx") && !details.contains(&long), "{details}");
    assert!(details.len() < 100);
}

#[test]
fn the_view_has_exactly_these_members_in_this_order() {
    let opened = ok(call(
        &job(
            "open",
            "2026-12-02T10:00:00.000Z",
            json!({"revision": prepared_revision(), "recipients": ["a@example.test", "b@example.test"]}),
        ),
        None,
    ));
    let token = invite_token(&opened, "a@example.test");
    let view = ok(call(
        &job(
            "view",
            "2026-12-02T10:01:00.000Z",
            json!({"envelope": opened["envelope"], "token": token}),
        ),
        None,
    ));
    let names: Vec<&str> = view.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "status",
            "revisionId",
            "pdfSha256",
            "fields",
            "pages",
            "role",
            "decision",
            "priorAcceptance",
            "consentVersion",
            "consent",
        ]
    );
}
