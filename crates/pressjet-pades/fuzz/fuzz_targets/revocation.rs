//! OCSP responses and CRLs from untrusted bytes, checked against a fixed test certificate.
#![no_main]

use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use pressjet_pades::AlgorithmPolicy;
use pressjet_pades::revocation::{check_crl, check_ocsp};
use pressjet_pades::testkit::TestPki;

fuzz_target!(|data: &[u8]| {
    static PKI: OnceLock<TestPki> = OnceLock::new();
    let pki = PKI.get_or_init(TestPki::new);
    let policy = AlgorithmPolicy::default();
    let _ = check_ocsp(data, &pki.tsa.certificate, &pki.issuing.certificate, &policy);
    let _ = check_crl(data, &pki.tsa.certificate, &pki.issuing.certificate, &policy);
});
