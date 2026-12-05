//! Private worker operations for the native signing workflow.

use base64::{Engine, engine::general_purpose::STANDARD};
use pressjet_pades::{
    AlgorithmPolicy, Appearance, DigestAlgorithm, ExternalSignature, Level, SignatureAlgorithm,
    SignatureCheckpoint, SignatureOptions, SignatureScheme, VisibleSignature,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::envelope::cloud_fields::{
    CloudField, FieldMark, FieldValue, SignatureDrawing, fits_signature,
};
use crate::envelope::{
    MAX_SIGNING_MARKS, MAX_SIGNING_PARTICIPANTS, SigningField, SigningMark, cloud_text,
    valid_signing_name,
};
use crate::error::Error;
use crate::limits::Limits;
use crate::sign::{Signer, read_signature_details, sign_document, sign_evidence};
use crate::stamp::{MAX_STAMP_IMAGES, MAX_STAMP_PDF_BYTES, StampContent, StampMark, StampRequest};

/// The maximum PDF size for an individual document in a Cloud agreement.
pub const MAX_CLOUD_PDF_BYTES: usize = 24 * 1024 * 1024;

fn bundle(metadata: &[u8], pdf: &[u8]) -> Vec<u8> {
    let size = u32::try_from(metadata.len()).expect("bounded signing metadata");
    let mut bytes = Vec::with_capacity(4 + metadata.len() + pdf.len());
    bytes.extend(size.to_be_bytes());
    bytes.extend(metadata);
    bytes.extend(pdf);
    bytes
}

pub(crate) fn prepare(body: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
    if let Ok(request) = serde_json::from_slice::<PersonalPreparation>(body) {
        return prepare_personal(request).map_err(Error::from_reason);
    }
    if let Ok(request) = serde_json::from_slice::<PersonalCompletion>(body) {
        return complete_personal(request).map_err(Error::from_reason);
    }
    if let Ok(request) = serde_json::from_slice::<PagePreview>(body) {
        let pdf = crate::images::decode_base64(Some(&request.pdf)).map_err(Error::from_reason)?;
        let preview =
            crate::raster::preview_pdf_pages(&pdf, request.page, 1, request.scale, limits)
                .map_err(Error::from_reason)?;
        return preview
            .pages
            .into_iter()
            .next()
            .map(|page| page.png)
            .ok_or_else(|| Error::request("The preview page is missing"));
    }
    if let Ok(request) = serde_json::from_slice::<UploadedPdf>(body) {
        let mut pdf =
            crate::images::decode_base64(Some(&request.pdf)).map_err(Error::from_reason)?;
        let mut flattened = false;
        let sizes = match crate::stamp::source::page_sizes(&pdf, limits, MAX_CLOUD_PDF_BYTES) {
            Err(crate::stamp::StampError::FormFields) => {
                pdf = crate::form_flatten::flatten_saved_form(&pdf, limits)
                    .map_err(|error| Error::from_reason(error.to_string()))?;
                flattened = true;
                crate::stamp::source::page_sizes(&pdf, limits, MAX_CLOUD_PDF_BYTES)
            }
            ordinary => ordinary,
        }
        .map_err(|error| Error::from_reason(error.to_string()))?;
        let fields = request.fields;
        if fields.iter().any(|field| !field.valid_definition()) {
            return Err(Error::request("Invalid Cloud field definition"));
        }
        let mut placed: Vec<_> = fields
            .iter()
            .map(|field| {
                (0, field.geometry(field.mark.signature().unwrap_or(SigningMark::Initials)))
            })
            .collect();
        crate::layout::validate_signing_geometry(&mut placed, &sizes)
            .map_err(Error::from_reason)?;
        let pages: Vec<_> = sizes
            .into_iter()
            .map(|(width, height)| json!({"width": width, "height": height}))
            .collect();
        let report = json!({"pages": pages, "fields": fields, "formFlattened":flattened});
        return Ok(bundle(report.to_string().as_bytes(), &pdf));
    }
    let [template, request]: [Value; 2] =
        serde_json::from_slice(body).map_err(|_| Error::request("Invalid preparation request"))?;
    let data = request
        .get("data")
        .filter(|data| data.is_object())
        .ok_or_else(|| Error::request("Expected a data object"))?;
    let layout = crate::expand_template(&template, data).map_err(Error::from_reason)?;
    if layout.pointer("/properties/conformance").is_some() {
        return Err(Error::from_reason(
            "Signing templates must use the standard PDF profile".into(),
        ));
    }
    let (report, pdf) =
        crate::layout::checked_signing_pdf(&layout, limits).map_err(Error::from_reason)?;
    Ok(bundle(report.to_string().as_bytes(), pdf.as_deref().unwrap_or_default()))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct UploadedPdf {
    pdf: Value,
    fields: Vec<CloudField>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PagePreview {
    pdf: Value,
    page: usize,
    scale: f64,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PersonalPreparation {
    personal_pdf: String,
    certificate: String,
    chain: Vec<String>,
    field: String,
    name: String,
    page: usize,
    rect: [f64; 4],
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PersonalCompletion {
    prepared_personal_pdf: String,
    certificate: String,
    chain: Vec<String>,
    checkpoint: SignatureCheckpoint,
    signature: String,
}

fn decode_personal(value: &str) -> Result<Vec<u8>, String> {
    STANDARD.decode(value).map_err(|_| "Invalid base64 in certificate signing request".into())
}

fn prepare_personal(request: PersonalPreparation) -> Result<Vec<u8>, String> {
    let pdf = decode_personal(&request.personal_pdf)?;
    let options = SignatureOptions {
        name: Some(request.name.clone()),
        field: Some(request.field),
        visible: Some(VisibleSignature {
            page: request.page,
            rect: request.rect,
            appearance: Appearance::Text(vec![request.name]),
        }),
        ..SignatureOptions::default()
    };
    let (leaf, chain) = personal_certificates(&request.certificate, &request.chain)?;
    let pending = ExternalSignature::prepare(
        &pdf,
        &options,
        leaf,
        chain,
        personal_algorithm(),
        &AlgorithmPolicy::default(),
    )
    .map_err(|error| error.to_string())?;
    let meta =
        json!({"checkpoint": pending.checkpoint(), "digest": STANDARD.encode(pending.digest())});
    Ok(bundle(meta.to_string().as_bytes(), pending.prepared_pdf()))
}

fn complete_personal(request: PersonalCompletion) -> Result<Vec<u8>, String> {
    let (leaf, chain) = personal_certificates(&request.certificate, &request.chain)?;
    let policy = AlgorithmPolicy::default();
    let pending = ExternalSignature::resume(
        decode_personal(&request.prepared_personal_pdf)?,
        &request.checkpoint,
        leaf,
        chain,
        personal_algorithm(),
        &policy,
    )
    .map_err(|error| error.to_string())?;
    pending.embed(&decode_personal(&request.signature)?, &policy).map_err(|error| error.to_string())
}

fn personal_algorithm() -> SignatureAlgorithm {
    SignatureAlgorithm::new(SignatureScheme::RsaPkcs1v15, DigestAlgorithm::Sha256)
}

fn personal_certificates(
    leaf: &str,
    chain: &[String],
) -> Result<(pressjet_pades::Certificate, Vec<pressjet_pades::Certificate>), String> {
    let certificate = |value: &str| {
        let encoded = decode_personal(value)?;
        let certs = pressjet_pades::provider::read_certificates(&encoded)
            .map_err(|error| error.to_string())?;
        let [certificate] =
            <[_; 1]>::try_from(certs).map_err(|_| "Expected one certificate per entry")?;
        Ok::<_, String>(certificate)
    };
    let leaf = certificate(leaf)?;
    let (start, end) = pressjet_pades::chain::validity(&leaf);
    if !(start..=end).contains(&std::time::SystemTime::now()) {
        return Err("The signing certificate is outside its validity period".into());
    }
    Ok((leaf, chain.iter().map(|value| certificate(value)).collect::<Result<_, _>>()?))
}

pub(crate) fn seal(body: &[u8], signer: &Signer, limits: &Limits) -> Result<Vec<u8>, String> {
    let invalid = || "Invalid signing work item".to_owned();
    let [request, pdf]: [Value; 2] = serde_json::from_slice(body).map_err(|_| invalid())?;
    let mut evidence = request["evidence"].clone();
    if evidence["format"] == "pressjet-cloud-evidence-v1" {
        if request["finishCloudArtifacts"] == true {
            return finish_timestamped_cloud(evidence, &pdf, signer, limits);
        }
        let level = request
            .get("sealLevel")
            .and_then(Value::as_str)
            .and_then(Level::parse)
            .unwrap_or(Level::BB);
        return seal_cloud(
            evidence,
            pdf,
            request.get("personalPdf"),
            request.get("signatureDrawings"),
            level,
            signer,
            limits,
        );
    }
    let pdf = crate::images::decode_base64(Some(&pdf))?;
    if request["evidence"]["originalPdfSha256"] != digest(&pdf) {
        return Err("The prepared PDF hash did not match the evidence".into());
    }
    let fields: Vec<SigningField> =
        serde_json::from_value(request["evidence"]["fields"].clone()).map_err(|_| invalid())?;
    let actors = request["evidence"]["acceptances"].as_array().ok_or_else(invalid)?;
    // `pages` no longer places anything (stamp reads the PDF); it stays required for work-item
    // compatibility.
    request["pages"].as_array().ok_or_else(invalid)?;
    let groups = || fields.chunk_by(|a, b| a.role == b.role);
    if fields.len() > MAX_SIGNING_MARKS
        || !(1..=MAX_SIGNING_PARTICIPANTS).contains(&actors.len())
        || groups().count() != actors.len()
    {
        return Err(invalid());
    }
    let mut marks = Vec::with_capacity(fields.len());
    for (group, actor) in groups().zip(actors) {
        if actor["role"] != group[0].role || actor["action"] != "accept" {
            return Err(invalid());
        }
        for field in group {
            marks.push(mark(field, actor, false)?);
        }
    }
    let pdf = certify(
        &pdf,
        &marks,
        &evidence["sealedAt"],
        Level::BB,
        signer,
        limits,
        MAX_STAMP_PDF_BYTES,
    )?;
    evidence["finalPdfSha256"] = json!(digest(&pdf));
    let signed = sign_evidence(evidence.to_string().as_bytes(), signer)?;
    Ok(bundle(&signed, &pdf))
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn cloud_content(text: &str) -> StampContent {
    if valid_signing_name(text) {
        StampContent::Text(text.to_owned())
    } else {
        StampContent::Unicode(text.to_owned())
    }
}

fn mark(field: &SigningField, actor: &Value, cloud: bool) -> Result<StampMark, String> {
    let key = match field.mark {
        SigningMark::Signature => "name",
        SigningMark::Initials => "initials",
    };
    let fits = if cloud { fits_signature } else { SigningField::fits_text };
    let text = actor[key]
        .as_str()
        .filter(|text| {
            fits(field, text) && field.height >= 20.0 && field.width >= field.mark.minimum_width()
        })
        .ok_or("Invalid signing mark")?;
    Ok(StampMark {
        page: field.page,
        x: field.x,
        y: field.y,
        width: field.width,
        height: field.height,
        content: if cloud { cloud_content(text) } else { StampContent::Text(text.to_owned()) },
    })
}

fn certify(
    pdf: &[u8],
    marks: &[StampMark],
    sealed_at: &Value,
    level: Level,
    signer: &Signer,
    limits: &Limits,
    max_pdf_bytes: usize,
) -> Result<Vec<u8>, String> {
    let request_stamp = StampRequest { images: &[], marks, watermark: None };
    let stamped;
    let pdf = if marks.is_empty() {
        pdf
    } else {
        stamped = crate::stamp::stamp_with(
            pdf,
            &request_stamp,
            limits,
            max_pdf_bytes,
            MAX_STAMP_IMAGES,
            limits.maximum_pixels,
        )
        .map_err(|error| error.to_string())?;
        &stamped
    };
    let mut details = json!({
        "name": "PressJet",
        "reason": "Final document following the recorded acceptances",
        "signingTime": sealed_at,
        "certify": true,
    });
    if level == Level::BB {
        sign_document(pdf, &read_signature_details(Some(&details))?, signer)
    } else {
        details["level"] = json!(level);
        crate::sign::sign_pdf(pdf, Some(&details), signer)
    }
}

fn seal_cloud(
    mut evidence: Value,
    originals: Value,
    personal_pdf: Option<&Value>,
    drawings: Option<&Value>,
    level: Level,
    signer: &Signer,
    limits: &Limits,
) -> Result<Vec<u8>, String> {
    let invalid = || "Invalid Cloud signing work item".to_owned();
    let actors = evidence["acceptances"].as_array().ok_or_else(invalid)?.clone();
    let actors = actors
        .iter()
        .map(|actor| {
            let values: Vec<FieldValue> = serde_json::from_value(
                actor.get("fieldValues").cloned().unwrap_or_else(|| json!([])),
            )
            .map_err(|_| invalid())?;
            Ok((actor, values))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let sealed_at = evidence["sealedAt"].clone();
    let documents = evidence["documents"].as_array_mut().ok_or_else(invalid)?;
    let originals = originals.as_array().ok_or_else(invalid)?;
    if documents.is_empty() || documents.len() != originals.len() {
        return Err(invalid());
    }
    let mut output = Vec::new();
    for (index, (document, original)) in documents.iter_mut().zip(originals).enumerate() {
        let pdf = crate::images::decode_base64(Some(original))?;
        if document["originalPdfSha256"] != digest(&pdf) {
            return Err(invalid());
        }
        if let Some(personal) = personal_pdf {
            // Certificate signatures already carry the visible marks. Rewriting any page
            // before certification would invalidate previous participants' signatures.
            let signed = crate::images::decode_base64(personal.get("pdf").or(Some(personal)))?;
            let revision = match personal.get("signedRevisionBytes") {
                Some(length) => length
                    .as_u64()
                    .and_then(|length| usize::try_from(length).ok())
                    .and_then(|length| signed.get(..length))
                    .ok_or_else(invalid)?,
                None => &signed,
            };
            let sha = digest(revision);
            let updated = actors.iter().max_by_key(|(actor, _)| actor["signingStage"].as_i64());
            if originals.len() != 1
                || actors.is_empty()
                || !signed.starts_with(&pdf)
                || actors.iter().any(|(actor, _)| actor["certificate"]["sha256"].as_str().is_none())
                || updated.is_none_or(|(actor, _)| actor["certificate"]["signedPdfSha256"] != sha)
            {
                return Err(invalid());
            }
            document["finalPdfSha256"] = json!(digest(&signed));
            append_pdf(&mut output, &signed)?;
            continue;
        }
        let fields: Vec<CloudField> =
            serde_json::from_value(document["fields"].clone()).map_err(|_| invalid())?;
        let mut marks = Vec::with_capacity(fields.len());
        for field in &fields {
            let (actor, values) = actors
                .iter()
                .find(|(actor, _)| {
                    actor["role"] == field.role
                        && matches!(actor["kind"].as_str(), Some("signer" | "witness"))
                        && actor["action"] == "accept"
                })
                .ok_or_else(invalid)?;
            if field.mark == FieldMark::Signature
                && let Some(expected) = actor.get("signatureDrawingSha256")
            {
                let wire =
                    drawings.and_then(|drawings| drawings.get(&field.role)).ok_or_else(invalid)?;
                if *expected != digest(wire.to_string().as_bytes()) {
                    return Err(invalid());
                }
                let drawing: SignatureDrawing =
                    serde_json::from_value(wire.clone()).map_err(|_| invalid())?;
                marks.push(StampMark {
                    page: field.page,
                    x: field.x,
                    y: field.y,
                    width: field.width,
                    height: field.height,
                    content: StampContent::Ink(drawing),
                });
            } else if let Some(signature) = field.mark.signature() {
                marks.push(mark(&field.geometry(signature), actor, true)?);
            } else if let Some(text) = filled_text(field, index + 1, actor, values)? {
                marks.push(StampMark {
                    page: field.page,
                    x: field.x,
                    y: field.y,
                    width: field.width,
                    height: field.height,
                    content: cloud_content(text),
                });
            }
        }
        let signed = certify(&pdf, &marks, &sealed_at, level, signer, limits, MAX_CLOUD_PDF_BYTES)?;
        document["finalPdfSha256"] = json!(digest(&signed));
        append_pdf(&mut output, &signed)?;
    }
    if level > Level::BB {
        if personal_pdf.is_some() {
            return Err(invalid());
        }
        return Ok(bundle(evidence.to_string().as_bytes(), &output));
    }
    complete_cloud_evidence(evidence, output, signer, limits)
}

fn finish_timestamped_cloud(
    mut evidence: Value,
    pdfs: &Value,
    signer: &Signer,
    limits: &Limits,
) -> Result<Vec<u8>, String> {
    let invalid = || "Invalid timestamped Cloud signing work item".to_owned();
    let profile = evidence["sealProfile"]
        .as_str()
        .and_then(Level::parse)
        .filter(|level| *level > Level::BB)
        .ok_or_else(invalid)?;
    let documents = evidence["documents"].as_array_mut().ok_or_else(invalid)?;
    let pdfs = pdfs.as_array().ok_or_else(invalid)?;
    if documents.is_empty() || documents.len() != pdfs.len() {
        return Err(invalid());
    }
    let mut output = Vec::new();
    for (document, input) in documents.iter_mut().zip(pdfs) {
        let pdf = crate::images::decode_base64(Some(input))?;
        if !pdf.starts_with(b"%PDF-") {
            return Err(invalid());
        }
        document["finalPdfSha256"] = json!(digest(&pdf));
        document["sealProfile"] = json!(profile);
        append_pdf(&mut output, &pdf)?;
    }
    complete_cloud_evidence(evidence, output, signer, limits)
}

fn complete_cloud_evidence(
    mut evidence: Value,
    mut output: Vec<u8>,
    signer: &Signer,
    limits: &Limits,
) -> Result<Vec<u8>, String> {
    let certificate = completion_certificate(&evidence, signer, limits)?;
    evidence["certificateSha256"] = json!(digest(&certificate));
    append_pdf(&mut output, &certificate)?;
    let signed = sign_evidence(evidence.to_string().as_bytes(), signer)?;
    Ok(bundle(&signed, &output))
}

fn filled_text<'a>(
    field: &CloudField,
    document: usize,
    actor: &Value,
    values: &'a [FieldValue],
) -> Result<Option<&'a str>, &'static str> {
    let mut assigned = values
        .iter()
        .filter(|value| value.document == document && value.anchor_id == field.anchor_id);
    let Some(assigned_value) = assigned.next() else {
        return if field.required { Err("Missing accepted Cloud field value") } else { Ok(None) };
    };
    if assigned.next().is_some() {
        return Err("Duplicate accepted Cloud field value");
    }
    let text = field.print_value(&assigned_value.value)?;
    let expected = match field.mark {
        FieldMark::SignerName => actor["name"].as_str(),
        FieldMark::SignedDate => actor["acceptedAt"].as_str().and_then(|date| date.get(..10)),
        _ => return Ok(text),
    };
    if text.is_none() || text != expected {
        return Err("Inconsistent automatic Cloud field value");
    }
    Ok(text)
}

fn append_pdf(output: &mut Vec<u8>, signed: &[u8]) -> Result<(), String> {
    let length = u32::try_from(signed.len()).map_err(|_| "Closing document exceeds frame limit")?;
    output.extend(length.to_be_bytes());
    output.extend(signed);
    Ok(())
}

fn completion_certificate(
    evidence: &Value,
    signer: &Signer,
    limits: &Limits,
) -> Result<Vec<u8>, String> {
    let heading = |text: &str| json!(["text", {"style": {"fontSize": 14, "fontWeight": "bold", "marginTop": 10}} , text]);
    let line = |text: String| json!(["text", {"style": {"fontSize": 10, "marginBottom": 2}}, text]);
    let member = |key: &str| evidence[key].as_str().unwrap_or("");
    let mut page = vec![
        json!("page"),
        json!({"size": "A4", "style": {"display": "block", "padding": 44}}),
        json!(["text", {"style": {"fontSize": 27, "fontWeight": "bold"}}, "Certificate of completion"]),
        line(format!("Envelope {}", member("envelopeId"))),
        line(format!("Completed {}", member("sealedAt"))),
        line(format!("Review SHA-256 {}", member("reviewSha256"))),
        heading("Certified documents"),
    ];
    let docs = evidence["documents"].as_array().ok_or("Missing certificate documents")?;
    for doc in docs {
        page.push(line(format!(
            "PDF {}  ·  {}",
            doc["position"],
            doc["finalPdfSha256"].as_str().unwrap_or("")
        )));
    }
    page.push(heading("Participants"));
    let people = evidence["acceptances"].as_array().ok_or("Missing certificate receipts")?;
    for person in people {
        let field = |key: &str| person[key].as_str().unwrap_or("");
        let action = match person["kind"].as_str() {
            Some("approver") => "Approved",
            Some("witness") => "Witnessed",
            _ => "Signed",
        };
        let label = if person["regulatedRecords"] == true {
            format!("{action} ({})", field("signatureMeaning"))
        } else {
            action.to_owned()
        };
        let mut entry =
            line(format!("{}  ·  {}  ·  stage {}", field("name"), label, person["signingStage"]));
        if !valid_signing_name(field("name")) {
            entry[1]["style"]["fontFamily"] =
                json!(cloud_text::font(field("name")).ok_or("Unsupported participant name")?);
        }
        page.push(entry);
        page.push(line(format!("{}  ·  receipt {}", field("acceptedAt"), field("receiptId"))));
    }
    let template = json!({"v": 1, "root": ["document", {"title": "Certificate of completion", "lang": "en"}, page]});
    let layout = crate::expand_template(&template, &json!({}))?;
    let pdf = crate::layout::generate(Some(&layout), None, limits)?;
    certify(&pdf, &[], &evidence["sealedAt"], Level::BB, signer, limits, MAX_CLOUD_PDF_BYTES)
}
