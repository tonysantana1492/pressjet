//! Private worker operations for the native signing workflow.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::envelope::{MAX_SIGNING_MARKS, MAX_SIGNING_PARTICIPANTS, SigningField, SigningMark};
use crate::error::Error;
use crate::limits::Limits;
use crate::sign::{Signer, read_signature_details, sign_document, sign_evidence};
use crate::stamp::{MAX_STAMP_IMAGES, StampContent, StampMark, StampRequest};

fn bundle(metadata: &[u8], pdf: &[u8]) -> Vec<u8> {
    let size = u32::try_from(metadata.len()).expect("bounded signing metadata");
    let mut bytes = Vec::with_capacity(4 + metadata.len() + pdf.len());
    bytes.extend(size.to_be_bytes());
    bytes.extend(metadata);
    bytes.extend(pdf);
    bytes
}

pub(crate) fn prepare(body: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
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

pub(crate) fn seal(body: &[u8], signer: &Signer, limits: &Limits) -> Result<Vec<u8>, String> {
    let invalid = || "Invalid signing work item".to_owned();
    let [request, pdf]: [Value; 2] = serde_json::from_slice(body).map_err(|_| invalid())?;
    let pdf = crate::images::decode_base64(Some(&pdf))?;
    let digest = |bytes: &[u8]| {
        Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect::<String>()
    };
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
            let key = match field.mark {
                SigningMark::Signature => "name",
                SigningMark::Initials => "initials",
            };
            let text = actor[key].as_str().ok_or_else(invalid)?;
            if !field.fits_text(text)
                || field.height < 20.0
                || field.width < field.mark.minimum_width()
            {
                return Err(invalid());
            }
            marks.push(StampMark {
                page: field.page,
                x: field.x,
                y: field.y,
                width: field.width,
                height: field.height,
                content: StampContent::Text(text.to_owned()),
            });
        }
    }
    // The stamp refusals cannot fire on a PDF the pilot prepared: `prepare` refuses prepared PDFs
    // over 16 MiB (`MAX_STAMP_PDF_BYTES`), layout page sides are 36-14,400 pt (inside stamp's
    // 1-14,400), and both paths use the same `Limits`.
    let request_stamp = StampRequest { images: &[], marks: &marks, watermark: None };
    let stamped = crate::stamp::stamp_with(
        &pdf,
        &request_stamp,
        limits,
        MAX_STAMP_IMAGES,
        limits.maximum_pixels,
    )
    .map_err(|error| error.to_string())?;
    let details = read_signature_details(Some(&json!({
        "name": "PressJet",
        "reason": "Final document following the recorded acceptances",
        "signingTime": request["evidence"]["sealedAt"],
        "certify": true,
    })))?;
    let pdf = sign_document(&stamped, &details, signer)?;
    let mut evidence = request["evidence"].clone();
    evidence["finalPdfSha256"] = json!(digest(&pdf));
    let signed = sign_evidence(evidence.to_string().as_bytes(), signer)?;
    Ok(bundle(&signed, &pdf))
}
