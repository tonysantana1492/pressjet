//! Preparing a revision: from a template PressJet renders, or from a PDF the integrator owns.

use serde::Deserialize;
use serde_json::Value;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::canonical::{seal_revision, sha256_hex};
use super::{
    EnvelopeError, KeyRing, MAX_SIGNING_MARKS, MAX_SIGNING_PARTICIPANTS, PageSize, Revision,
    RevisionSource, Seal, SigningField, SigningMark,
};
use crate::layout::validate_signing_fields;
use crate::limits::Limits;
use crate::stamp::MAX_STAMP_PDF_BYTES;

/// The largest prepared PDF, in bytes; a larger one is refused with `prepared_pdf_too_large`.
pub const MAX_PREPARED_PDF_BYTES: usize = MAX_STAMP_PDF_BYTES;
use crate::stamp::source::page_sizes;

pub struct TemplateInput<'a> {
    pub template_id: &'a str,
    pub template: &'a [u8],
    pub expected_sha256: Option<&'a str>,
    pub data: &'a Value,
    pub revision_id: [u8; 24],
}

#[derive(Clone, Debug)]
pub struct Prepared {
    pub revision: Revision,
    pub pdf: Vec<u8>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FieldInput {
    pub role: String,
    pub mark: SigningMark,
    pub page: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Renders `input.template` with its data and seals a revision of the result.
pub fn prepare_template(
    input: &TemplateInput<'_>,
    keys: &KeyRing,
    limits: &Limits,
) -> Result<Prepared, EnvelopeError> {
    let template_sha256 = sha256_hex(input.template);
    if let Some(expected) = input.expected_sha256 {
        if expected.len() != 64 || !expected.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(EnvelopeError::InvalidTemplateSha256);
        }
        if expected != template_sha256 {
            return Err(EnvelopeError::TemplateChanged);
        }
    }
    let incompatible = EnvelopeError::IncompatibleTemplate;
    let template: Value = serde_json::from_slice(input.template)
        .map_err(|_| incompatible("The template is not valid JSON".into()))?;
    let layout = crate::expand_template(&template, input.data).map_err(incompatible)?;
    if layout.pointer("/properties/conformance").is_some() {
        return Err(incompatible("Signing templates must use the standard PDF profile".into()));
    }
    let (report, pdf) =
        crate::layout::checked_signing_pdf(&layout, limits).map_err(incompatible)?;
    let Some(pdf) = pdf else {
        // Always a list, so the problem document carries it as `diagnostics` and nothing else.
        let diagnostics = match report.get("diagnostics") {
            Some(list @ Value::Array(_)) => list.clone(),
            _ => Value::Array(Vec::new()),
        };
        return Err(EnvelopeError::LayoutInvalid(diagnostics));
    };
    if pdf.len() > MAX_PREPARED_PDF_BYTES {
        return Err(EnvelopeError::PreparedPdfTooLarge);
    }
    let fields: Vec<SigningField> =
        serde_json::from_value(report["fields"].clone()).map_err(|_| {
            EnvelopeError::IncompatibleTemplate("The rendered signing boxes are unreadable".into())
        })?;
    let pages = pages(&pdf, limits)?;
    let mut revision = Revision {
        id: URL_SAFE_NO_PAD.encode(input.revision_id),
        source: RevisionSource::Template,
        template_id: Some(input.template_id.to_owned()),
        template_sha256: Some(template_sha256),
        pdf_sha256: sha256_hex(&pdf),
        pages,
        fields,
        seal: Seal { kid: String::new(), mac: String::new() },
    };
    seal_revision(&mut revision, keys)?;
    Ok(Prepared { revision, pdf })
}

/// Seals a revision of a PDF the integrator owns. The PDF is read, never rewritten.
pub fn prepare_pdf(
    pdf: &[u8],
    fields: &[FieldInput],
    revision_id: [u8; 24],
    keys: &KeyRing,
    limits: &Limits,
) -> Result<Revision, EnvelopeError> {
    let pages = pages(pdf, limits)?;
    let invalid = EnvelopeError::SigningFieldInvalid;
    let mut placed = Vec::with_capacity(fields.len().min(MAX_SIGNING_MARKS + 1));
    for (index, input) in fields.iter().enumerate() {
        let (slot, name) = slot_of(&input.role)
            .ok_or_else(|| invalid(format!("Unknown signing role {}", input.role)))?;
        let mark = match input.mark {
            SigningMark::Signature => "signature",
            SigningMark::Initials => "initials",
        };
        placed.push((
            slot,
            SigningField {
                anchor_id: format!("sig:{name}:{mark}:f{}", index + 1),
                role: input.role.clone(),
                mark: input.mark,
                page: input.page,
                x: input.x,
                y: input.y,
                width: input.width,
                height: input.height,
            },
        ));
    }
    let sizes: Vec<(f32, f32)> = pages.iter().map(|page| (page.width, page.height)).collect();
    let fields = validate_signing_fields(placed, &sizes).map_err(invalid)?;
    let mut revision = Revision {
        id: URL_SAFE_NO_PAD.encode(revision_id),
        source: RevisionSource::Pdf,
        template_id: None,
        template_sha256: None,
        pdf_sha256: sha256_hex(pdf),
        pages,
        fields,
        seal: Seal { kid: String::new(), mac: String::new() },
    };
    seal_revision(&mut revision, keys)?;
    Ok(revision)
}

/// The signer number and the anchor spelling of a role: `cliente`, `empresa` or `signer-N`.
fn slot_of(role: &str) -> Option<(usize, String)> {
    match role {
        "cliente" => Some((1, role.to_owned())),
        "empresa" => Some((2, role.to_owned())),
        _ => {
            let number: usize = role.strip_prefix("signer-")?.parse().ok()?;
            let canonical = (1..=MAX_SIGNING_PARTICIPANTS).contains(&number)
                && number.to_string() == role["signer-".len()..];
            canonical.then(|| (number, number.to_string()))
        }
    }
}

fn pages(pdf: &[u8], limits: &Limits) -> Result<Vec<PageSize>, EnvelopeError> {
    Ok(page_sizes(pdf, limits, MAX_PREPARED_PDF_BYTES)
        .map_err(EnvelopeError::Document)?
        .into_iter()
        .map(|(width, height)| PageSize { width, height })
        .collect())
}
