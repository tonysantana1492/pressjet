//! One request: reading its body and running its operation.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

use crate::error::Error;
use crate::flow::draw_flow;
use crate::images::decode_base64;
use crate::inspect::{InspectOptions, Inspected};
use crate::layout::{check, generate};
use crate::limits::Limits;
use crate::merge::{merge_documents, read_pdf_list};
use crate::operation::Operation;
use crate::overlay::overlay_pdf;
use crate::raster::rasterize;
use crate::sign::{Signer, sign_pdf};

const REQUEST_KEYS: [&str; 18] = [
    "version",
    "layout",
    "fonts",
    "bytes",
    "options",
    "flow",
    "appendPdfs",
    "pdfs",
    "pdf",
    "marks",
    "signature",
    "code",
    "publicKey",
    "keyScope",
    "encryption",
    "trustAnchors",
    "validationTime",
    "revocation",
];

const PROTOCOL_VERSION: f64 = 1.0;

/// Runs one request body of `operation` within `limits`. `signer` is needed only to sign.
///
/// The error is a short reason meant for the caller: it never contains document content other
/// than the names of the keys the caller wrote.
pub fn run(
    operation: Operation,
    body: &[u8],
    limits: &Limits,
    signer: Option<&Signer>,
) -> Result<Vec<u8>, Error> {
    match operation {
        Operation::TemplateRender => return render_template(body, limits),
        Operation::PrepareSigning => return crate::signing_flow::prepare(body, limits),
        Operation::SealSigning => {
            let signer = signer.ok_or_else(|| Error::request("No signing certificate"))?;
            return crate::signing_flow::seal(body, signer, limits).map_err(Error::from_reason);
        }
        Operation::Signing => return Err(Error::request("Signing jobs need a key ring")),
        _ => {}
    }

    let request: Value = serde_json::from_slice(body)
        .map_err(|_| Error::request("The request body is not valid JSON"))?;
    render(operation, request_fields(&request)?, limits, signer).map_err(Error::from_reason)
}

/// Checks and paints the same paginated layout using one font catalog.
/// An invalid layout returns the diagnostic report without PDF bytes. Set
/// `trace` to add source fragment boxes to the report for a local preview.
pub fn check_and_generate(
    request: &Value,
    limits: &Limits,
    trace: bool,
) -> Result<(Value, Option<Vec<u8>>), Error> {
    let fields = request_fields(request)?;
    crate::layout::checked_pdf(fields.get("layout"), fields.get("fonts"), limits, trace)
        .map_err(Error::from_reason)
}

/// Generates a PDF from a parsed versioned request. Generation-only clients can omit
/// the sign, rasterize and merge implementations from their linked module.
pub fn generate_request(request: &Value, limits: &Limits) -> Result<Vec<u8>, Error> {
    let fields = request_fields(request)?;
    generate(fields.get("layout"), fields.get("fonts"), limits).map_err(Error::from_reason)
}

/// Generates a PDF from a parsed versioned request, as [`generate_request`] does, and reports how
/// the render went: its box tree, fonts, the checker's findings and phase timings. It refuses
/// exactly what [`generate_request`] refuses and otherwise returns the same PDF bytes, even when
/// the checker finds errors.
pub fn inspect(
    request: &Value,
    limits: &Limits,
    options: &InspectOptions,
) -> Result<Inspected, Error> {
    let (rendered, recording) = crate::inspect::record(|| {
        let fields = request_fields(request)?;
        crate::layout::generate_inspected(fields.get("layout"), fields.get("fonts"), limits)
            .map_err(Error::from_reason)
    });

    Ok(crate::inspect::assemble(rendered?, recording, options))
}

fn request_fields(request: &Value) -> Result<&serde_json::Map<String, Value>, Error> {
    let fields =
        request.as_object().ok_or_else(|| Error::request("The request body must be an object"))?;

    if fields.get("version").and_then(Value::as_f64) != Some(PROTOCOL_VERSION) {
        return Err(Error::request("Unsupported protocol version: send \"version\": 1"));
    }

    if let Some(key) = fields.keys().find(|key| !REQUEST_KEYS.contains(&key.as_str())) {
        let short: String = key.chars().take(40).collect();

        return Err(Error::request(format!("Unknown request field \"{short}\"")));
    }

    Ok(fields)
}

fn render(
    operation: Operation,
    fields: &serde_json::Map<String, Value>,
    limits: &Limits,
    signer: Option<&Signer>,
) -> Result<Vec<u8>, String> {
    match operation {
        Operation::TemplateRender
        | Operation::PrepareSigning
        | Operation::SealSigning
        | Operation::Signing => {
            unreachable!("handled before reading the native request")
        }
        Operation::Draw => draw_flow(fields.get("flow"), fields.get("appendPdfs"), limits),
        Operation::Merge => merge_documents(&read_pdf_list(fields.get("pdfs"), limits)?, limits),
        Operation::Overlay => {
            let pdf = decode_base64(fields.get("pdf"))?;
            overlay_pdf(&pdf, fields.get("marks"), limits, |layout| {
                generate(Some(layout), fields.get("fonts"), limits)
            })
        }
        Operation::Sign => {
            let signing = signer.ok_or("No signing certificate")?;
            let pdf = decode_base64(fields.get("pdf"))?;
            sign_pdf(&pdf, fields.get("signature"), signing)
        }
        Operation::Rasterize => {
            let bytes = decode_base64(fields.get("bytes"))?;

            Ok(rasterize(&bytes, fields.get("options"), limits)?.finish(None))
        }
        Operation::Html => Err("HTML requires a configured layout service".into()),
        Operation::Generate => generate(fields.get("layout"), fields.get("fonts"), limits),
        Operation::Check => Ok(check(fields.get("layout"), fields.get("fonts"), limits)),
        Operation::Verify => {
            let code = fields
                .get("code")
                .and_then(Value::as_str)
                .ok_or("Send the scanned code as \"code\"")?;
            let key = fields.get("publicKey").and_then(Value::as_str);
            let scope = match fields.get("keyScope") {
                None => None,
                Some(scope) => Some(
                    scope
                        .as_str()
                        .filter(|scope| {
                            scope.len() == 16 && scope.bytes().all(|byte| byte.is_ascii_hexdigit())
                        })
                        .ok_or("keyScope is the 16 hexadecimal digits of a key scope")?,
                ),
            };

            Ok(crate::verification::verify_with_key_scope(code, key, fields.get("layout"), scope)
                .to_string()
                .into_bytes())
        }
        Operation::Encrypt => {
            let pdf = decode_base64(fields.get("pdf"))?;
            crate::encrypt::encrypt_pdf(&pdf, fields.get("encryption"))
        }
        Operation::ValidateSignatures => validate_signatures(fields),
        Operation::Preview => {
            let pdf = generate(fields.get("layout"), fields.get("fonts"), limits)?;
            let preview = rasterize(&pdf, fields.get("options"), limits)?;

            Ok(preview.finish(Some(&STANDARD.encode(&pdf))))
        }
    }
}

fn render_template(body: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
    let [template, request]: [Value; 2] = serde_json::from_slice(body)
        .map_err(|_| Error::request("The request body is not valid JSON"))?;
    let data = request
        .as_object()
        .filter(|fields| {
            fields.len() == 2 && fields.get("version").and_then(Value::as_f64) == Some(1.0)
        })
        .and_then(|fields| fields.get("data"))
        .filter(|data| data.is_object())
        .ok_or_else(|| Error::request("Expected exactly version 1 and an object named data"))?;
    let layout = crate::expand_template(&template, data).map_err(Error::from_reason)?;
    generate(Some(&layout), None, limits).map_err(Error::from_reason)
}

/// Validates every signature of `pdf` offline: against the PDF's own DSS and the trust anchors
/// in the request (PEM text, one string or a list). The answer is the JSON validation report.
fn validate_signatures(fields: &serde_json::Map<String, Value>) -> Result<Vec<u8>, String> {
    use pressjet_pades::validate::RevocationMode;
    use pressjet_pades::{TrustStore, ValidationPolicy, validate};

    let pdf = decode_base64(fields.get("pdf"))?;
    let anchors: Vec<&str> = match fields.get("trustAnchors") {
        Some(Value::String(pem)) => vec![pem.as_str()],
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().ok_or("trustAnchors holds PEM certificates as text"))
            .collect::<Result<_, _>>()?,
        Some(_) => return Err("trustAnchors holds PEM certificates as text".into()),
        None => Vec::new(),
    };
    if anchors.len() > 64 {
        return Err("At most 64 trust anchors".into());
    }
    let mut trust = TrustStore::default();
    for pem in anchors {
        for certificate in pressjet_pades::provider::read_certificates(pem.as_bytes())
            .map_err(|_| "A trust anchor is not a PEM certificate")?
        {
            trust.add(certificate);
        }
    }
    let mut policy = ValidationPolicy::new(trust);
    if let Some(time) = fields.get("validationTime") {
        let time = time
            .as_str()
            .and_then(crate::dates::parse)
            .ok_or("validationTime is an RFC 3339 time")?;
        policy.time = Some(std::time::SystemTime::from(time));
    }
    policy.revocation = match fields.get("revocation").map(|mode| mode.as_str()) {
        None | Some(Some("require")) => RevocationMode::Require,
        Some(Some("bestEffort")) => RevocationMode::BestEffort,
        Some(Some("off")) => RevocationMode::Off,
        Some(_) => return Err("revocation is require, bestEffort or off".into()),
    };
    let report = validate(&pdf, &policy, None).map_err(|error| error.to_string())?;
    serde_json::to_vec(&report).map_err(|_| "The report could not be written".into())
}
