//! Signing and validation latency, throughput and memory, against the in-memory test PKI (so the
//! numbers exclude network time to a real TSA or responder):
//! `cargo run --release -p pressjet-pades --features testkit --example bench [iterations]`.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use pressjet_pades::algorithm::{DigestAlgorithm, SignatureAlgorithm, SignatureScheme};
use pressjet_pades::testkit::{KeySpec, TestPki, sample_pdf};
use pressjet_pades::{
    AlgorithmPolicy, Level, Services, SignatureOptions, SigningProvider, SoftwareKey, TrustStore,
    ValidationPolicy, sign, validate,
};

fn peak_resident_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .and_then(|value| value.trim().trim_end_matches(" kB").parse().ok())
}

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort();
    samples[samples.len() / 2]
}

fn main() {
    let iterations: usize =
        std::env::args().nth(1).and_then(|value| value.parse().ok()).unwrap_or(50);
    let pki = Arc::new(TestPki::new());
    let policy = AlgorithmPolicy::default();
    let pdf = sample_pdf(10);
    let options = SignatureOptions {
        name: Some("Benchmark".into()),
        reason: Some("Measure".into()),
        ..Default::default()
    };
    let validation = ValidationPolicy::new(TrustStore::new(vec![pki.root.certificate.clone()]));

    let keys: Vec<(&str, SoftwareKey)> = vec![
        ("RSA-2048 PKCS#1 v1.5 SHA-256", pki.signer(KeySpec::Rsa(2048))),
        (
            "RSA-3072 PSS SHA-256",
            pki.signer(KeySpec::Rsa(3072))
                .with_algorithm(SignatureAlgorithm::new(
                    SignatureScheme::RsaPss,
                    DigestAlgorithm::Sha256,
                ))
                .unwrap(),
        ),
        (
            "RSA-4096 PKCS#1 v1.5 SHA-512",
            pki.signer(KeySpec::Rsa(4096))
                .with_algorithm(SignatureAlgorithm::new(
                    SignatureScheme::RsaPkcs1v15,
                    DigestAlgorithm::Sha512,
                ))
                .unwrap(),
        ),
        ("ECDSA P-256 SHA-256", pki.signer(KeySpec::P256)),
        ("ECDSA P-384 SHA-384", pki.signer(KeySpec::P384)),
    ];
    println!("input: {} pages, {} bytes; {iterations} iterations; median latency", 10, pdf.len());
    println!("| Operation | Key | Median | Output bytes |");
    println!("| --- | --- | ---: | ---: |");
    for (name, key) in &keys {
        let mut samples = Vec::new();
        let mut size = 0;
        for _ in 0..iterations {
            let start = Instant::now();
            let signed =
                sign(&pdf, &options, Level::BB, key, Services::default(), &policy).unwrap();
            samples.push(start.elapsed());
            size = signed.len();
        }
        println!(
            "| sign B-B | {name} | {:.2} ms | {size} |",
            median(samples).as_secs_f64() * 1000.0
        );
    }

    // Signing parses the document once and hashes all of it, so large inputs cost more.
    let large = sample_pdf(2_000);
    let mut samples = Vec::new();
    let mut size = 0;
    for _ in 0..iterations.min(10) {
        let start = Instant::now();
        size = sign(&large, &options, Level::BB, &keys[3].1, Services::default(), &policy)
            .unwrap()
            .len();
        samples.push(start.elapsed());
    }
    println!(
        "| sign B-B, 2,000 pages ({} KiB) | {} | {:.2} ms | {size} |",
        large.len() / 1024,
        keys[3].0,
        median(samples).as_secs_f64() * 1000.0
    );

    let key = &keys[3].1;
    let services =
        Services { timestamps: Some(pki.as_ref()), revocation: Some(pki.as_ref()), trust: None };
    let mut signed_lta = Vec::new();
    for level in [Level::BT, Level::BLT, Level::BLTA] {
        let mut samples = Vec::new();
        for _ in 0..iterations {
            let start = Instant::now();
            signed_lta = sign(&pdf, &options, level, key, services, &policy).unwrap();
            samples.push(start.elapsed());
        }
        println!(
            "| sign {} (in-memory TSA and OCSP) | {} | {:.2} ms | {} |",
            level.name(),
            keys[3].0,
            median(samples).as_secs_f64() * 1000.0,
            signed_lta.len()
        );
    }

    let signed_bb = sign(&pdf, &options, Level::BB, key, Services::default(), &policy).unwrap();
    for (label, bytes, online) in [
        ("validate B-B (online OCSP, in memory)", &signed_bb, true),
        ("validate B-LTA (offline, DSS)", &signed_lta, false),
    ] {
        let mut samples = Vec::new();
        for _ in 0..iterations {
            let start = Instant::now();
            let source =
                online.then_some(pki.as_ref() as &dyn pressjet_pades::revocation::RevocationSource);
            let report = validate(bytes, &validation, source).unwrap();
            samples.push(start.elapsed());
            assert!(report.valid);
        }
        println!(
            "| {label} | {} | {:.2} ms | — |",
            keys[3].0,
            median(samples).as_secs_f64() * 1000.0
        );
    }

    // Throughput: independent B-B signatures on every core.
    let threads = thread::available_parallelism().map(usize::from).unwrap_or(4);
    let per_thread = iterations.max(20);
    for (index, (name, _)) in keys.iter().enumerate().filter(|(index, _)| [0, 3].contains(index)) {
        let start = Instant::now();
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                let pki = Arc::clone(&pki);
                let pdf = pdf.clone();
                let options = options.clone();
                thread::spawn(move || {
                    let key = if index == 0 {
                        pki.signer(KeySpec::Rsa(2048))
                    } else {
                        pki.signer(KeySpec::P256)
                    };
                    let ready = Instant::now();
                    for _ in 0..per_thread {
                        sign(
                            &pdf,
                            &options,
                            Level::BB,
                            &key,
                            Services::default(),
                            &AlgorithmPolicy::default(),
                        )
                        .unwrap();
                    }
                    ready.elapsed()
                })
            })
            .collect();
        let busy: Duration =
            handles.into_iter().map(|handle| handle.join().unwrap()).max().unwrap();
        let _ = start;
        let total = threads * per_thread;
        println!(
            "| throughput, {threads} threads | {name} | {:.0} signatures/s | — |",
            total as f64 / busy.as_secs_f64()
        );
    }
    let _ = keys[0].1.certificate();
    if let Some(peak) = peak_resident_kib() {
        println!("\npeak resident memory: {:.1} MiB", peak as f64 / 1024.0);
    }
}
