//! Private worker operations for the native signing workflow.

use lopdf::content::{Content, Operation as Draw};
use lopdf::{Object, Stream, StringFormat, dictionary};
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

fn appearance(field: &Value, name: &str, page_height: f32) -> Result<Vec<u8>, String> {
    let invalid = || "Invalid prepared signing box or name".to_owned();
    let coordinate = |key: &str| field[key].as_f64().map(|n| n as f32).ok_or_else(invalid);
    let x = coordinate("x")?;
    let width = coordinate("width")?;
    let height = coordinate("height")?;
    let y = page_height - coordinate("y")? - height;
    if !valid_signing_name(name) || height < 20.0 || width < 100.0 || y < -0.01 {
        return Err(invalid());
    }
    let size = ((width - 12.0) / (1.1 * name.chars().count() as f32)).min(12.0);
    if size < 6.0 {
        return Err("The signer name does not fit the prepared box".into());
    }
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
    let fields = request["evidence"]["fields"].as_array().ok_or_else(invalid)?;
    let actors = request["evidence"]["acceptances"].as_array().ok_or_else(invalid)?;
    let sizes = request["pages"].as_array().ok_or_else(invalid)?;
    if fields.len() != 2 || actors.len() != 2 {
        return Err(invalid());
    }
    let mut document = crate::merge::load(&pdf)?;
    let pages = document.get_pages();
    let font = dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    };
    for (index, (field, actor)) in fields.iter().zip(actors).enumerate() {
        if field["role"] != actor["role"] {
            return Err(invalid());
        }
        let number = field["page"]
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(invalid)?;
        let page = *pages.get(&number).ok_or_else(invalid)?;
        let size = sizes.get(number as usize - 1).ok_or_else(invalid)?;
        let page_width = size["width"].as_f64().ok_or_else(invalid)? as f32;
        let page_height = size["height"].as_f64().ok_or_else(invalid)? as f32;
        let name = actor["name"].as_str().ok_or_else(invalid)?;
        let stamp = document.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form", "FormType" => 1,
                "BBox" => vec![0.into(), 0.into(), page_width.into(), page_height.into()],
                "Resources" => dictionary! { "Font" => dictionary! { "PressJetSignFont" => font.clone() } },
            },
            appearance(field, name, page_height)?,
        ));
        let label = format!("PressJetAcceptance{index}");
        document.add_xobject(page, label.as_bytes(), stamp).map_err(|_| invalid())?;
        document
            .add_page_contents(page, format!("q /{label} Do Q\n").into_bytes())
            .map_err(|_| invalid())?;
    }
    let details = read_signature_details(Some(&json!({
        "name": "PressJet",
        "reason": "Final document following two recorded acceptances",
        "signingTime": request["evidence"]["sealedAt"],
        "certify": true,
    })))?;
    let pdf = sign_loaded(document, pdf.len(), &details, signer)?;
    let mut evidence = request["evidence"].clone();
    evidence["finalPdfSha256"] = json!(digest(&pdf));
    let signed = sign_evidence(evidence.to_string().as_bytes(), signer)?;
    Ok(bundle(&signed, &pdf))
}
