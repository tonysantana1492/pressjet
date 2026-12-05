//! `pressjet signatures`: validate a signed PDF, or raise its signatures to a higher PAdES level
//! (B-T, B-LT, B-LTA, or a B-LTA renewal) without any signing key.

use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use pressjet_pades::revocation::{OnlineSource, RevocationSource};
use pressjet_pades::transport::{Destinations, HttpTransport, url_host};
use pressjet_pades::tsp::HttpTimestampAuthority;
use pressjet_pades::validate::RevocationMode;
use pressjet_pades::{
    AlgorithmPolicy, DigestAlgorithm, ExternalSignature, Indication, Level, Services,
    SignatureAlgorithm, SignatureCheckpoint, SignatureOptions, SignatureScheme, TrustStore,
    ValidationPolicy,
};

const USAGE: &str = "\
usage:
  pressjet signatures validate FILE.pdf [--trust ANCHORS.pem]... [--online HOST[,HOST...]]
                               [--time RFC3339] [--revocation require|bestEffort|off] [--json]
  pressjet signatures extend FILE.pdf --level B-T|B-LT|B-LTA --tsa URL -o OUT.pdf
                               [--trust ANCHORS.pem]... [--online HOST[,HOST...]]
  pressjet signatures prepare FILE.pdf --certificate LEAF-AND-CHAIN.pem --algorithm ALGORITHM -o REQUEST.json
                               [--field NAME] [--name SIGNER]
  pressjet signatures complete REQUEST.json --signature RAW-SIGNATURE -o OUT.pdf

validate exits 0 when every signature and time-stamp passed, 1 when one did not, 2 on errors.
Revocation data is read from the PDF; --online also asks the listed OCSP and CRL hosts, and no
others, because a PDF's certificates choose those URLs.";

const TIMEOUT: Duration = Duration::from_secs(30);

fn values<'a>(arguments: &[&'a str], flag: &str) -> Vec<&'a str> {
    arguments.windows(2).filter(|pair| pair[0] == flag).map(|pair| pair[1]).collect()
}

fn single<'a>(arguments: &[&'a str], flag: &str) -> Result<Option<&'a str>, String> {
    match values(arguments, flag).as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(one)),
        _ => Err(format!("{flag} is given more than once")),
    }
}

fn trust(arguments: &[&str]) -> Result<TrustStore, String> {
    let mut store = TrustStore::default();
    for path in values(arguments, "--trust") {
        let bytes = std::fs::read(path).map_err(|error| format!("cannot read {path}: {error}"))?;
        for certificate in pressjet_pades::provider::read_certificates(&bytes)
            .map_err(|error| format!("{path}: {error}"))?
        {
            store.add(certificate);
        }
    }
    Ok(store)
}

fn online(arguments: &[&str]) -> Result<Option<OnlineSource<HttpTransport>>, String> {
    Ok(single(arguments, "--online")?.map(|hosts| OnlineSource {
        transport: HttpTransport::new(
            Destinations {
                allowed_hosts: Some(
                    hosts.split(',').map(|host| host.trim().to_ascii_lowercase()).collect(),
                ),
                https_only: false,
            },
            TIMEOUT,
        ),
    }))
}

fn validate(arguments: &[&str]) -> Result<bool, String> {
    let [file, ..] = arguments else { return Err(USAGE.into()) };
    let bytes = std::fs::read(file).map_err(|error| format!("cannot read {file}: {error}"))?;
    let mut policy = ValidationPolicy::new(trust(arguments)?);
    if let Some(time) = single(arguments, "--time")? {
        let parsed =
            time::OffsetDateTime::parse(time, &time::format_description::well_known::Rfc3339)
                .map_err(|_| "--time takes an RFC 3339 time")?;
        policy.time = Some(parsed.into());
    }
    policy.revocation = match single(arguments, "--revocation")? {
        None | Some("require") => RevocationMode::Require,
        Some("bestEffort") => RevocationMode::BestEffort,
        Some("off") => RevocationMode::Off,
        Some(_) => return Err("--revocation is require, bestEffort or off".into()),
    };
    let source = online(arguments)?;
    let report = pressjet_pades::validate(
        &bytes,
        &policy,
        source.as_ref().map(|source| source as &dyn RevocationSource),
    )
    .map_err(|error| error.to_string())?;
    if arguments.contains(&"--json") {
        println!("{}", serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?);
        return Ok(report.valid);
    }
    if report.signatures.is_empty() {
        println!("{file}: no signatures");
    }
    for signature in &report.signatures {
        let level = signature.level.map(Level::name).unwrap_or("-");
        let indication = match signature.indication {
            Indication::Passed => "PASSED",
            Indication::Failed => "FAILED",
            Indication::Indeterminate => "INDETERMINATE",
        };
        let signer =
            signature.signer.as_ref().map_or("unknown signer", |signer| signer.subject.as_str());
        println!("{}: {indication} {level} {signer}", signature.field);
        for error in &signature.errors {
            println!("  error: {error}");
        }
        for warning in &signature.warnings {
            println!("  warning: {warning}");
        }
    }
    Ok(report.valid)
}

fn extend(arguments: &[&str]) -> Result<(), String> {
    let [file, ..] = arguments else { return Err(USAGE.into()) };
    let level = single(arguments, "--level")?
        .and_then(Level::parse)
        .filter(|level| *level > Level::BB)
        .ok_or("--level is B-T, B-LT or B-LTA")?;
    let url = single(arguments, "--tsa")?.ok_or("--tsa names the time-stamp authority")?;
    let output = single(arguments, "-o")?
        .or(single(arguments, "--output")?)
        .ok_or("-o names the output file")?;
    let (_, host) = url_host(url).ok_or("--tsa takes an http or https URL")?;
    let authority = HttpTimestampAuthority::new(
        url,
        HttpTransport::new(
            Destinations { allowed_hosts: Some(vec![host]), https_only: false },
            TIMEOUT,
        ),
    );
    let trust = trust(arguments)?;
    let source = online(arguments)?;
    if level >= Level::BLT && source.is_none() {
        return Err(
            "B-LT and B-LTA fetch revocation data: list the responders' hosts with --online".into(),
        );
    }
    let bytes = std::fs::read(file).map_err(|error| format!("cannot read {file}: {error}"))?;
    let services = Services {
        timestamps: Some(&authority),
        revocation: source.as_ref().map(|source| source as &dyn RevocationSource),
        trust: (!trust.is_empty()).then_some(&trust),
    };
    let extended = pressjet_pades::extend(&bytes, level, services, &AlgorithmPolicy::default())
        .map_err(|error| error.to_string())?;
    std::fs::write(output, extended).map_err(|error| format!("cannot write {output}: {error}"))
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExternalRequest {
    format: String,
    algorithm: String,
    certificates: String,
    signing_digest: String,
    prepared_pdf: String,
    checkpoint: SignatureCheckpoint,
}

const EXTERNAL_FORMAT: &str = "pressjet-pades-external-v1";

fn external_algorithm(value: &str) -> Result<SignatureAlgorithm, String> {
    let scheme = match value {
        "rsa-pkcs1-sha256" => SignatureScheme::RsaPkcs1v15,
        "rsa-pss-sha256" => SignatureScheme::RsaPss,
        "ecdsa-sha256" => SignatureScheme::Ecdsa,
        _ => return Err("--algorithm is rsa-pkcs1-sha256, rsa-pss-sha256 or ecdsa-sha256".into()),
    };
    Ok(SignatureAlgorithm::new(scheme, DigestAlgorithm::Sha256))
}

fn read_file(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| format!("cannot read {path}: {error}"))
}

fn write_new(path: &str, body: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(path)
        .and_then(|mut file| file.write_all(body))
        .map_err(|error| format!("cannot write {path}: {error}"))
}

fn external_prepare(arguments: &[&str]) -> Result<(), String> {
    let [file, ..] = arguments else { return Err(USAGE.into()) };
    let output = single(arguments, "-o")?.ok_or("-o names the signing request file")?;
    let algorithm = single(arguments, "--algorithm")?.ok_or("--algorithm is required")?;
    let path =
        single(arguments, "--certificate")?.ok_or("--certificate names the certificate bundle")?;
    let certificates = read_file(path)?;
    let mut chain = pressjet_pades::provider::read_certificates(&certificates)
        .map_err(|error| error.to_string())?
        .into_iter();
    let leaf = chain.next().ok_or("the certificate bundle is empty")?;
    let options = SignatureOptions {
        name: single(arguments, "--name")?.map(str::to_owned),
        field: single(arguments, "--field")?.map(str::to_owned),
        ..SignatureOptions::default()
    };
    let request = ExternalSignature::prepare(
        &read_file(file)?,
        &options,
        leaf,
        chain.collect(),
        external_algorithm(algorithm)?,
        &AlgorithmPolicy::default(),
    )
    .map_err(|error| error.to_string())?;
    let stored = ExternalRequest {
        format: EXTERNAL_FORMAT.into(),
        algorithm: algorithm.into(),
        certificates: STANDARD.encode(certificates),
        signing_digest: STANDARD.encode(request.digest()),
        prepared_pdf: STANDARD.encode(request.prepared_pdf()),
        checkpoint: request.checkpoint(),
    };
    let json = serde_json::to_vec(&stored).map_err(|error| error.to_string())?;
    write_new(output, &json)
}

fn external_complete(arguments: &[&str]) -> Result<(), String> {
    let [file, ..] = arguments else { return Err(USAGE.into()) };
    let output = single(arguments, "-o")?.ok_or("-o names the signed PDF file")?;
    let signature = read_file(
        single(arguments, "--signature")?.ok_or("--signature names the raw signature file")?,
    )?;
    let stored: ExternalRequest =
        serde_json::from_slice(&read_file(file)?).map_err(|error| error.to_string())?;
    if stored.format != EXTERNAL_FORMAT {
        return Err("unsupported external signing request".into());
    }
    let decode = |value: &str| STANDARD.decode(value).map_err(|error| error.to_string());
    let certificates = decode(&stored.certificates)?;
    let mut chain = pressjet_pades::provider::read_certificates(&certificates)
        .map_err(|error| error.to_string())?
        .into_iter();
    let leaf = chain.next().ok_or("the certificate bundle is empty")?;
    let policy = AlgorithmPolicy::default();
    let pending = ExternalSignature::resume(
        decode(&stored.prepared_pdf)?,
        &stored.checkpoint,
        leaf,
        chain.collect(),
        external_algorithm(&stored.algorithm)?,
        &policy,
    )
    .map_err(|error| error.to_string())?;
    if pending.digest() != decode(&stored.signing_digest)? {
        return Err("the signing digest does not match the prepared request".into());
    }
    write_new(output, &pending.embed(&signature, &policy).map_err(|error| error.to_string())?)
}

pub fn command(arguments: &[&str]) -> i32 {
    let result = match arguments {
        ["validate", rest @ ..] => validate(rest).map(|valid| i32::from(!valid)),
        ["extend", rest @ ..] => extend(rest).map(|()| 0),
        ["prepare", rest @ ..] => external_prepare(rest).map(|()| 0),
        ["complete", rest @ ..] => external_complete(rest).map(|()| 0),
        _ => Err(USAGE.into()),
    };
    result.unwrap_or_else(|reason| {
        eprintln!("pressjet: {reason}");
        2
    })
}
