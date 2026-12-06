//! Writes signed PDFs at every level and the test root to a directory, for independent
//! validators (pyHanko, pdfsig, Acrobat): `cargo run --example interop --features testkit -- out/`.

use std::fs;
use std::path::PathBuf;

use pressjet_pades::algorithm::{DigestAlgorithm, SignatureAlgorithm, SignatureScheme};
use pressjet_pades::testkit::{KeySpec, TestPki, sample_pdf};
use pressjet_pades::{
    AlgorithmPolicy, Appearance, DocMdpPermission, Level, Services, SignatureOptions,
    VisibleSignature, sign,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let directory = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "interop".into()));
    fs::create_dir_all(&directory)?;
    let pki = TestPki::new();
    let policy = AlgorithmPolicy::default();
    let services = Services { timestamps: Some(&pki), revocation: Some(&pki), trust: None };
    let pem = |der: Vec<u8>| {
        use base64::Engine;
        let body = base64::engine::general_purpose::STANDARD.encode(der);
        let lines: Vec<&str> =
            body.as_bytes().chunks(64).map(|line| std::str::from_utf8(line).unwrap()).collect();
        format!("-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n", lines.join("\n"))
    };
    use der::Encode;
    let root_der = pki.root.certificate.to_der()?;
    fs::write(directory.join("root.cer"), &root_der)?;
    fs::write(directory.join("root.pem"), pem(root_der))?;
    fs::write(directory.join("issuing.pem"), pem(pki.issuing.certificate.to_der()?))?;

    let options = |name: &str| SignatureOptions {
        name: Some(name.into()),
        reason: Some("Interoperability check".into()),
        location: Some("Pressjet CI".into()),
        ..Default::default()
    };
    let rsa = pki.signer(KeySpec::Rsa(2048));
    let rsa_sha384 = pki.signer(KeySpec::Rsa(2048)).with_algorithm(SignatureAlgorithm::new(
        SignatureScheme::RsaPkcs1v15,
        DigestAlgorithm::Sha384,
    ))?;
    let pss = pki.signer(KeySpec::Rsa(3072)).with_algorithm(SignatureAlgorithm::new(
        SignatureScheme::RsaPss,
        DigestAlgorithm::Sha256,
    ))?;
    let p256 = pki.signer(KeySpec::P256);
    let p384 = pki.signer(KeySpec::P384);
    {
        use pressjet_pades::SigningProvider;
        fs::write(directory.join("signer.pem"), pem(p256.certificate().to_der()?))?;
    }

    let write = |name: &str, bytes: &[u8]| fs::write(directory.join(name), bytes);
    // NSS (pdfsig) fetches revocation data from the URLs in the certificate and does not read the
    // DSS; this signer names none, so NSS can finish its trust check offline.
    let mut offline =
        pressjet_pades::testkit::Profile::signer("Pressjet Offline Signer", KeySpec::P256, pki.now);
    offline.ocsp_url = None;
    offline.crl_url = None;
    let offline = pki.issue_signer(&offline).software_key(pki.chain());
    write(
        "nss-trust.pdf",
        &sign(
            &sample_pdf(1),
            &options("No URLs"),
            Level::BB,
            &offline,
            Services::default(),
            &policy,
        )?,
    )?;
    write(
        "b-b-rsa.pdf",
        &sign(&sample_pdf(1), &options("RSA"), Level::BB, &rsa, Services::default(), &policy)?,
    )?;
    write(
        "b-b-rsa-pss.pdf",
        &sign(&sample_pdf(1), &options("PSS"), Level::BB, &pss, Services::default(), &policy)?,
    )?;
    write(
        "b-b-p384.pdf",
        &sign(&sample_pdf(1), &options("P-384"), Level::BB, &p384, Services::default(), &policy)?,
    )?;
    write(
        "b-t-sha384.pdf",
        &sign(
            &sample_pdf(1),
            &options("RSA SHA-384 B-T"),
            Level::BT,
            &rsa_sha384,
            services,
            &policy,
        )?,
    )?;
    write("b-t.pdf", &sign(&sample_pdf(1), &options("B-T"), Level::BT, &p256, services, &policy)?)?;
    write(
        "b-lt.pdf",
        &sign(&sample_pdf(1), &options("B-LT"), Level::BLT, &p256, services, &policy)?,
    )?;
    write(
        "b-lta.pdf",
        &sign(&sample_pdf(1), &options("B-LTA"), Level::BLTA, &rsa, services, &policy)?,
    )?;

    let first = sign(&sample_pdf(2), &options("First"), Level::BT, &rsa, services, &policy)?;
    let second = sign(
        &first,
        &SignatureOptions { field: Some("Second".into()), ..options("Second") },
        Level::BLT,
        &p256,
        services,
        &policy,
    )?;
    write("two-signers.pdf", &second)?;

    let certify =
        SignatureOptions { certify: Some(DocMdpPermission::FormFilling), ..options("Certifier") };
    write("certified.pdf", &sign(&sample_pdf(1), &certify, Level::BT, &p256, services, &policy)?)?;

    let visible = SignatureOptions {
        visible: Some(VisibleSignature {
            page: 1,
            rect: [72.0, 600.0, 312.0, 660.0],
            appearance: Appearance::Text(vec![
                "Digitally signed by Ada Lovelace".into(),
                "Reason: Interoperability check".into(),
            ]),
        }),
        ..options("Visible")
    };
    write("visible.pdf", &sign(&sample_pdf(1), &visible, Level::BT, &rsa, services, &policy)?)?;
    // A completion certificate, for `openssl cms -verify`.
    let mut trail = pressjet_pades::evidence::AuditTrail::default();
    trail.append(
        std::time::SystemTime::now(),
        "signed",
        Some("ada@example.test"),
        serde_json::json!({}),
    );
    let certificate = pressjet_pades::evidence::CompletionCertificate::new(
        "visible.pdf",
        &sample_pdf(1),
        &fs::read(directory.join("visible.pdf"))?,
        Vec::new(),
        &trail,
        std::time::SystemTime::now(),
    );
    write("completion.p7m", &certificate.seal(&p256, Some(&pki), &policy)?)?;
    println!("{}", directory.display());
    Ok(())
}
