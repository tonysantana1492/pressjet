#![cfg(all(target_family = "wasm", target_os = "unknown"))]

use std::time::UNIX_EPOCH;

use pressjet_pades::testkit::{KeySpec, TestPki, sample_pdf};
use pressjet_pades::{
    AlgorithmPolicy, Level, Services, SignatureOptions, TrustStore, ValidationPolicy, sign,
    validate,
};
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen_test]
fn signs_and_validates_with_the_browser_clock() {
    let start = js_sys::Date::now() as u128;
    let pki = TestPki::new();
    let key = pki.signer(KeySpec::P256);
    let trust = TrustStore::new(vec![pki.root.certificate.clone()]);
    let services = Services { timestamps: Some(&pki), revocation: Some(&pki), trust: Some(&trust) };
    let signed = sign(
        &sample_pdf(1),
        &SignatureOptions::default(),
        Level::BLTA,
        &key,
        services,
        &AlgorithmPolicy::default(),
    )
    .expect("sign with the browser clock");
    let report = validate(&signed, &ValidationPolicy::new(trust), None)
        .expect("validate with the browser clock");

    assert!(report.valid, "{report:#?}");
    assert_eq!(report.signatures.len(), 2);
    assert_eq!(report.signatures[0].level, Some(Level::BLTA));
    let validated_at = report.validation_time.duration_since(UNIX_EPOCH).unwrap().as_millis();
    assert!((start..=js_sys::Date::now() as u128).contains(&validated_at));
}
