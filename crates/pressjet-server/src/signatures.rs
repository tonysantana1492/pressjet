//! `pressjet signatures`: validate a signed PDF, or raise its signatures to a higher PAdES level
//! (B-T, B-LT, B-LTA, or a B-LTA renewal) without any signing key.

use std::time::Duration;

use pressjet_pades::revocation::{OnlineSource, RevocationSource};
use pressjet_pades::transport::{Destinations, HttpTransport, url_host};
use pressjet_pades::tsp::HttpTimestampAuthority;
use pressjet_pades::validate::RevocationMode;
use pressjet_pades::{AlgorithmPolicy, Indication, Level, Services, TrustStore, ValidationPolicy};

const USAGE: &str = "\
usage:
  pressjet signatures validate FILE.pdf [--trust ANCHORS.pem]... [--online HOST[,HOST...]]
                               [--time RFC3339] [--revocation require|bestEffort|off] [--json]
  pressjet signatures extend FILE.pdf --level B-T|B-LT|B-LTA --tsa URL -o OUT.pdf
                               [--trust ANCHORS.pem]... [--online HOST[,HOST...]]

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

pub fn command(arguments: &[&str]) -> i32 {
    let result = match arguments {
        ["validate", rest @ ..] => validate(rest).map(|valid| i32::from(!valid)),
        ["extend", rest @ ..] => extend(rest).map(|()| 0),
        _ => Err(USAGE.into()),
    };
    result.unwrap_or_else(|reason| {
        eprintln!("pressjet: {reason}");
        2
    })
}
