//! A stable-toolchain companion to the cargo-fuzz targets in `fuzz/`: deterministic mutations of
//! signed PDFs and of their CMS must never panic, and a mutation inside the signed bytes must
//! never validate.

use std::sync::OnceLock;

use pressjet_pades::cms::{CertificateBinding, ParsedCms};
use pressjet_pades::pdf::inspect::signatures;
use pressjet_pades::testkit::{KeySpec, TestPki, sample_pdf};
use pressjet_pades::{
    AlgorithmPolicy, Indication, Level, Services, SignatureOptions, TrustStore, ValidationPolicy,
    sign, validate,
};

fn pki() -> &'static TestPki {
    static PKI: OnceLock<TestPki> = OnceLock::new();
    PKI.get_or_init(TestPki::new)
}

/// xorshift64*, so every run mutates the same way.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }
}

fn signed(level: Level) -> Vec<u8> {
    let pki = pki();
    let services = Services { timestamps: Some(pki), revocation: Some(pki), trust: None };
    let options = SignatureOptions { name: Some("Fuzz".into()), ..Default::default() };
    sign(
        &sample_pdf(1),
        &options,
        level,
        &pki.signer(KeySpec::P256),
        services,
        &AlgorithmPolicy::default(),
    )
    .unwrap()
}

#[test]
fn mutated_pdfs_never_panic_and_never_pass_when_signed_bytes_change() {
    let pki = pki();
    let policy = ValidationPolicy::new(TrustStore::new(vec![pki.root.certificate.clone()]));
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    for level in [Level::BB, Level::BLTA] {
        let original = signed(level);
        let first = signatures(&original).unwrap()[0].clone();
        for round in 0..150 {
            let mut bytes = original.clone();
            let position = random.below(bytes.len());
            match round % 4 {
                0 => bytes[position] ^= 1 << random.below(8),
                1 => bytes.truncate(position.max(1)),
                2 => bytes.insert(position, (random.next() & 0xff) as u8),
                _ => {
                    let end = (position + 1 + random.below(64)).min(bytes.len());
                    bytes.drain(position..end);
                }
            }
            let report = validate(&bytes, &policy, Some(pki));
            let in_hole = (first.hole.0..first.hole.1).contains(&position);
            if round % 4 == 0 && !in_hole && position < first.revision_end {
                // A flipped bit in the bytes the first signature covers.
                if let Ok(report) = report {
                    let first_report =
                        report.signatures.iter().find(|entry| entry.field == first.field);
                    assert!(
                        first_report.is_none_or(|entry| entry.indication != Indication::Passed),
                        "round {round}: a flipped bit at {position} still validated"
                    );
                }
            }
        }
    }
}

#[test]
fn mutated_cms_never_panics_and_never_verifies() {
    let original = signed(Level::BT);
    let entry = signatures(&original).unwrap().remove(0);
    let policy = AlgorithmPolicy::default();
    let mut random = Random(0x0123_4567_89ab_cdef);
    let mut verified = 0;
    for round in 0..400 {
        let mut der = entry.contents.clone();
        let position = random.below(der.len());
        match round % 3 {
            0 => der[position] ^= 1 << random.below(8),
            1 => der.truncate(position.max(1)),
            _ => der.insert(position, (random.next() & 0xff) as u8),
        }
        if let Ok(parsed) = ParsedCms::parse(&der) {
            // The digest is wrong on purpose: nothing may verify against it.
            if parsed.verify(Some(&[0u8; 32]), &[], CertificateBinding::V2, &policy).is_ok() {
                verified += 1;
            }
        }
        let _ = pressjet_pades::tsp::verify_token(
            &der,
            pressjet_pades::DigestAlgorithm::Sha256,
            &[0; 32],
            &policy,
        );
    }
    assert_eq!(verified, 0);
}
