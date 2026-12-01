//! Private worker operations for the native signing workflow.

use lopdf::content::{Content, Operation as Draw};
use lopdf::{Object, Stream, StringFormat, dictionary};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::error::Error;
use crate::limits::Limits;
use crate::sign::{Signer, read_signature_details, sign_evidence, sign_loaded};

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

/// The pilot's visible stamp uses a standard single-byte PDF font.
pub fn valid_signing_name(name: &str) -> bool {
    name == name.trim()
        && !name.is_empty()
        && name.chars().count() <= 64
        && name.chars().all(|ch| matches!(ch, ' '..='~' | '\u{a1}'..='\u{ff}') && ch != '\u{ad}')
}

/// The maximum number of signers accepted by one envelope.
pub const MAX_SIGNING_PARTICIPANTS: usize = 32;
pub(crate) const MAX_SIGNING_MARKS: usize = 256;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SigningMark {
    #[default]
    Signature,
    Initials,
}

impl SigningMark {
    pub(crate) fn minimum_width(self) -> f32 {
        match self {
            Self::Signature => 100.0,
            Self::Initials => 44.0,
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SigningField {
    pub anchor_id: String,
    pub role: String,
    #[serde(default)]
    pub mark: SigningMark,
    pub page: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl SigningField {
    pub fn fits_text(&self, text: &str) -> bool {
        let count = text.chars().count();
        valid_signing_name(text)
            && (self.mark != SigningMark::Initials || count <= 12)
            && (self.width - 12.0) >= 6.0 * 1.1 * count as f32
    }
}

fn appearance(field: &SigningField, name: &str, page_height: f32) -> Result<Vec<u8>, String> {
    let invalid = || "Invalid prepared signing box or name".to_owned();
    let SigningField { x, y, width, height, .. } = *field;
    let y = page_height - y - height;
    if !field.fits_text(name) || height < 20.0 || width < field.mark.minimum_width() || y < -0.01 {
        return Err(invalid());
    }
    let size = ((width - 12.0) / (1.1 * name.chars().count() as f32)).min(12.0);
    let text = name.chars().map(|ch| ch as u8).collect();
    Content {
        operations: vec![
            Draw::new("q", vec![]),
            Draw::new("re", vec![x.into(), y.into(), width.into(), height.into()]),
            Draw::new("W", vec![]),
            Draw::new("n", vec![]),
            Draw::new("rg", vec![0.10.into(), 0.20.into(), 0.32.into()]),
            Draw::new("BT", vec![]),
            Draw::new("Tf", vec![Object::Name(b"PressJetSignFont".to_vec()), size.into()]),
            Draw::new("Td", vec![(x + 6.0).into(), (y + (height - size) / 2.0).into()]),
            Draw::new("Tj", vec![Object::String(text, StringFormat::Hexadecimal)]),
            Draw::new("ET", vec![]),
            Draw::new("Q", vec![]),
        ],
    }
    .encode()
    .map_err(|_| invalid())
}

pub(crate) fn seal(body: &[u8], signer: &Signer) -> Result<Vec<u8>, String> {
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
    let sizes = request["pages"].as_array().ok_or_else(invalid)?;
    let groups = || fields.chunk_by(|a, b| a.role == b.role);
    if fields.len() > MAX_SIGNING_MARKS
        || !(1..=MAX_SIGNING_PARTICIPANTS).contains(&actors.len())
        || groups().count() != actors.len()
    {
        return Err(invalid());
    }
    let mut document = crate::merge::load(&pdf)?;
    let pages = document.get_pages();
    let font = document.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    });
    let mut index = 0;
    for (group, actor) in groups().zip(actors) {
        if actor["role"] != group[0].role || actor["action"] != "accept" {
            return Err(invalid());
        }
        for field in group {
            let number = u32::try_from(field.page).map_err(|_| invalid())?;
            let page = *pages.get(&number).ok_or_else(invalid)?;
            let size = sizes.get(field.page - 1).ok_or_else(invalid)?;
            let page_width = size["width"].as_f64().ok_or_else(invalid)? as f32;
            let page_height = size["height"].as_f64().ok_or_else(invalid)? as f32;
            let key = match field.mark {
                SigningMark::Signature => "name",
                SigningMark::Initials => "initials",
            };
            let name = actor[key].as_str().ok_or_else(invalid)?;
            let stamp = document.add_object(Stream::new(
                dictionary! {
                    "Type" => "XObject", "Subtype" => "Form", "FormType" => 1,
                    "BBox" => vec![0.into(), 0.into(), page_width.into(), page_height.into()],
                    "Resources" => dictionary! { "Font" => dictionary! { "PressJetSignFont" => font } },
                },
                appearance(field, name, page_height)?,
            ));
            let label = format!("PressJetAcceptance{index}");
            document.add_xobject(page, label.as_bytes(), stamp).map_err(|_| invalid())?;
            document
                .add_page_contents(page, format!("q /{label} Do Q\n").into_bytes())
                .map_err(|_| invalid())?;
            index += 1;
        }
    }
    let details = read_signature_details(Some(&json!({
        "name": "PressJet",
        "reason": "Final document following the recorded acceptances",
        "signingTime": request["evidence"]["sealedAt"],
        "certify": true,
    })))?;
    let pdf = sign_loaded(document, pdf.len(), &details, signer)?;
    let mut evidence = request["evidence"].clone();
    evidence["finalPdfSha256"] = json!(digest(&pdf));
    let signed = sign_evidence(evidence.to_string().as_bytes(), signer)?;
    Ok(bundle(&signed, &pdf))
}
