//! CMS, time-stamp tokens and certificates from untrusted bytes.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pressjet_pades::AlgorithmPolicy;
use pressjet_pades::DigestAlgorithm;
use pressjet_pades::cms::{CertificateBinding, ParsedCms};

fuzz_target!(|data: &[u8]| {
    let policy = AlgorithmPolicy::default();
    if let Ok(parsed) = ParsedCms::parse(data) {
        let _ = parsed.verify(Some(&[0u8; 32]), &[], CertificateBinding::V2, &policy);
        let _ = parsed.verify(None, &[], CertificateBinding::V1OrV2, &policy);
    }
    let _ = pressjet_pades::tsp::verify_token(data, DigestAlgorithm::Sha256, &[0u8; 32], &policy);
    let _ = pressjet_pades::provider::read_certificates(data);
});
