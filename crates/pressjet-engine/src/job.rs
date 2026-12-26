//! One request: reading its body and running its operation.

use std::borrow::Cow;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

use crate::error::Error;
use crate::flow::draw_flow;
use crate::fonts::with_request_fonts;
use crate::images::ImageAssets;
use crate::images::decode_base64;
use crate::inspect::{InspectOptions, Inspected};
use crate::layout::{check, generate, generate_with_images_owned};
use crate::limits::Limits;
use crate::merge::{merge_documents, read_pdf_list};
use crate::operation::Operation;
use crate::overlay::overlay_pdf;
use crate::raster::rasterize;
use crate::sign::{Signer, sign_pdf};
use crate::text_edit::{edit_text, read_text};

const REQUEST_KEYS: [&str; 20] = [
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
    "edits",
    "onMissingGlyph",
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
    run_body(operation, Cow::Borrowed(body), limits, signer)
}

/// Runs one request body as [`run`] does, taking the body over: it is released as soon as it is
/// parsed, so a large request is not held while its document is laid out and written.
pub fn run_owned(
    operation: Operation,
    body: Vec<u8>,
    limits: &Limits,
    signer: Option<&Signer>,
) -> Result<Vec<u8>, Error> {
    run_body(operation, Cow::Owned(body), limits, signer)
}

fn run_body(
    operation: Operation,
    body: Cow<'_, [u8]>,
    limits: &Limits,
    signer: Option<&Signer>,
) -> Result<Vec<u8>, Error> {
    match operation {
        Operation::TemplateRender => return render_template(&body, limits),
        Operation::PrepareSigning => return crate::signing_flow::prepare(&body, limits),
        Operation::SealSigning => {
            let signer = signer.ok_or_else(|| Error::request("No signing certificate"))?;
            return crate::signing_flow::seal(&body, signer, limits).map_err(Error::from_reason);
        }
        Operation::Signing => return Err(Error::request("Signing jobs need a key ring")),
        _ => {}
    }

    let request: Option<Value> = serde_json::from_slice(&body).ok();
    // An owned body is released here: the parsed request holds everything rendering needs.
    drop(body);
    run_value(operation, request, limits, signer)
}

/// Runs a request that was parsed as it was read, as [`run`] runs its body; `None` is a body that
/// is not JSON. For the operations that read their body as JSON (not templates or signing flows).
pub fn run_value(
    operation: Operation,
    request: Option<Value>,
    limits: &Limits,
    signer: Option<&Signer>,
) -> Result<Vec<u8>, Error> {
    run_value_with_images(operation, request, ImageAssets::new(), limits, signer)
}

/// Generates the PDF of a parsed `/v1/generate` request, with the images
/// [`crate::parse_request_in_place`] left in its text, as a PDF that is written straight to an
/// output (see [`crate::Output`]). Refuses what [`run_value`] refuses for the same request.
pub fn generate_value_output(
    request: Option<Value>,
    images: ImageAssets,
    limits: &Limits,
) -> Result<crate::Output, Error> {
    let request = request.ok_or_else(|| Error::request("The request body is not valid JSON"))?;
    request_fields(&request)?;
    let Value::Object(fields) = request else {
        unreachable!("request_fields accepts only an object")
    };
    let (layout, fonts) = layout_and_fonts(fields);
    let images = (!images.is_empty()).then_some(&images);

    crate::layout::generate_owned_output(layout, fonts, limits, images).map_err(Error::from_reason)
}

/// Runs a parsed request as [`run_value`] does, with the images [`crate::parse_request_in_place`]
/// left in its text. Only `/v1/generate` reads them; they are released with the request.
pub fn run_value_with_images(
    operation: Operation,
    request: Option<Value>,
    images: ImageAssets,
    limits: &Limits,
    signer: Option<&Signer>,
) -> Result<Vec<u8>, Error> {
    if matches!(
        operation,
        Operation::TemplateRender
            | Operation::PrepareSigning
            | Operation::SealSigning
            | Operation::Signing
    ) {
        return Err(Error::request("This operation reads its body as sent"));
    }

    let request = request.ok_or_else(|| Error::request("The request body is not valid JSON"))?;
    request_fields(&request)?;
    let Value::Object(mut fields) = request else {
        unreachable!("request_fields accepts only an object")
    };

    match operation {
        // The layout and fonts are handed over: the request is released once its tree is built.
        Operation::Generate => {
            let (layout, fonts) = layout_and_fonts(fields);
            let images = (!images.is_empty()).then_some(&images);

            generate_with_images_owned(layout, fonts, limits, images)
        }
        Operation::Preview => {
            let options = fields.remove("options");
            let (layout, fonts) = layout_and_fonts(fields);

            generate_with_images_owned(layout, fonts, limits, None).and_then(|pdf| {
                let preview = rasterize(&pdf, options.as_ref(), limits)?;

                Ok(preview.finish(Some(&STANDARD.encode(&pdf))))
            })
        }
        _ => render(operation, &fields, limits, signer),
    }
    .map_err(Error::from_reason)
}

/// The layout and fonts of a request, which is released with every other field it holds.
fn layout_and_fonts(mut fields: serde_json::Map<String, Value>) -> (Option<Value>, Option<Value>) {
    (fields.remove("layout"), fields.remove("fonts"))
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
        Operation::Generate | Operation::Preview => {
            unreachable!("rendered from the request run hands over")
        }
        Operation::Draw => draw_flow(fields.get("flow"), fields.get("appendPdfs"), limits),
        Operation::Merge => merge_documents(&read_pdf_list(fields.get("pdfs"), limits)?, limits),
        Operation::Overlay => {
            let pdf = decode_base64(fields.get("pdf"))?;
            overlay_pdf(&pdf, fields.get("marks"), limits, |layout| {
                generate(Some(layout), fields.get("fonts"), limits)
            })
        }
        Operation::EditText => {
            let pdf = decode_base64(fields.get("pdf"))?;
            with_request_fonts(fields.get("fonts"), || {
                edit_text(&pdf, fields.get("edits"), fields.get("onMissingGlyph"), limits)
            })
        }
        Operation::ReadText => {
            let pdf = decode_base64(fields.get("pdf"))?;
            let text = read_text(&pdf, fields.get("options"), limits)?;
            Ok(text.to_string().into_bytes())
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
    }
}

fn render_template(body: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
    let [template, request]: [Value; 2] = serde_json::from_slice(body)
        .map_err(|_| Error::request("The request body is not valid JSON"))?;
    let layout = bind_template(&template, &request)?;

    // The template and its data are released before the expanded layout is laid out.
    drop((template, request));
    generate_with_images_owned(Some(layout), None, limits, None).map_err(Error::from_reason)
}

/// Renders a template that is already parsed, as a template job of `[template, request]` does: the
/// caller keeps the template for the next record of the same template, and `request` is released
/// before the layout is laid out.
pub fn render_parsed_template(
    template: &Value,
    request: Value,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let layout = bind_template(template, &request)?;

    drop(request);
    generate_with_images_owned(Some(layout), None, limits, None).map_err(Error::from_reason)
}

/// The layout a template makes of the data of a `{"version":1,"data":{...}}` request.
fn bind_template(template: &Value, request: &Value) -> Result<Value, Error> {
    let data = request
        .as_object()
        .filter(|fields| {
            fields.len() == 2 && fields.get("version").and_then(Value::as_f64) == Some(1.0)
        })
        .and_then(|fields| fields.get("data"))
        .filter(|data| data.is_object())
        .ok_or_else(|| Error::request("Expected exactly version 1 and an object named data"))?;

    crate::expand_template(template, data).map_err(Error::from_reason)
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

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;

    use super::{generate_request, run};
    use crate::limits::Limits;
    use crate::operation::Operation;

    const LIMITS: Limits = Limits {
        maximum_pages: 8,
        maximum_pixels: 2_000_000,
        maximum_nodes: 1_000,
        maximum_response_bytes: 1 << 24,
    };

    fn request(layout: Value) -> Value {
        json!({ "version": 1, "layout": layout, "options": { "dpi": 36 } })
    }

    #[test]
    fn a_request_released_before_layout_renders_what_a_borrowed_one_does() {
        let table = json!({ "type": "table", "properties": {
            "columns": ["Item", { "header": "Total", "align": "right" }],
            "rows": [["Freight", 12.5], ["Handling", "3.00"]] }, "children": [] });
        let page = json!({ "type": "page", "properties": { "size": "A5" }, "children": [table] });
        let stamped = json!({ "type": "document",
            "properties": { "title": "Owned", "verification": { "id": "INV-7" } },
            "children": [page] });
        let plain = json!({ "type": "document", "properties": {}, "children": [page] });

        for layout in [stamped, plain] {
            let request = request(layout);
            let body = request.to_string();
            let borrowed = generate_request(&request, &LIMITS).expect("a PDF");

            assert_eq!(run(Operation::Generate, body.as_bytes(), &LIMITS, None), Ok(borrowed));
        }

        let missing = json!({ "version": 1 }).to_string();

        assert_eq!(
            run(Operation::Generate, missing.as_bytes(), &LIMITS, None).map_err(|e| e.to_string()),
            generate_request(&json!({ "version": 1 }), &LIMITS).map_err(|e| e.to_string())
        );
    }

    fn invoice() -> Value {
        let table = json!({ "type": "table", "properties": {
            "columns": ["Item", { "header": "Total", "align": "right" }],
            "rows": [["Freight", 12.5], ["Handling", "3.00"]] }, "children": [] });
        let page = json!({ "type": "page", "properties": { "size": "A5" }, "children": [table] });

        json!({ "type": "document", "properties": { "title": "Owned" }, "children": [page] })
    }

    #[test]
    fn an_owned_preview_matches_one_rendered_from_a_borrowed_request() {
        let request = request(invoice());
        let pdf = generate_request(&request, &LIMITS).expect("a PDF");
        let borrowed = crate::raster::rasterize(&pdf, request.get("options"), &LIMITS)
            .expect("a preview")
            .finish(Some(&STANDARD.encode(&pdf)));

        assert_eq!(
            run(Operation::Preview, request.to_string().as_bytes(), &LIMITS, None),
            Ok(borrowed)
        );
    }

    #[test]
    fn an_owned_template_render_matches_the_borrowed_expansion() {
        let template = json!({ "v": 1, "root": ["document", ["page", ["each", "rows",
            ["text", "Invoice ", ["field", "number"], " for ", ["field", "customer"]]]]] });
        let data = json!({ "rows": [
            { "number": "INV-7", "customer": "Acme" },
            { "number": "INV-8", "customer": "Globex" }
        ] });
        let layout = crate::expand_template(&template, &data).expect("an expanded layout");
        let borrowed = crate::layout::generate(Some(&layout), None, &LIMITS).expect("a PDF");
        let body = json!([template, { "version": 1, "data": data }]).to_string();

        assert_eq!(run(Operation::TemplateRender, body.as_bytes(), &LIMITS, None), Ok(borrowed));
    }

    #[test]
    fn an_owned_request_with_fonts_matches_a_borrowed_one() {
        let font = STANDARD.encode(include_bytes!("../fonts/Archivo_700Bold.ttf"));
        let text = json!({ "type": "text", "properties": { "style": { "fontFamily": "Brand" } },
            "children": ["Set in the request's own face"] });
        let page = json!({ "type": "page", "properties": {}, "children": [text] });
        let mut request =
            request(json!({ "type": "document", "properties": {}, "children": [page] }));
        request["fonts"] = json!([{ "family": "Brand", "weight": 400, "src": font }]);
        let borrowed = generate_request(&request, &LIMITS).expect("a PDF");

        assert_eq!(
            run(Operation::Generate, request.to_string().as_bytes(), &LIMITS, None),
            Ok(borrowed)
        );
    }
}
