//! Sealing: the final PDF with the acceptances painted, certified, and the signed evidence.
//! The caller supplies the PDF, the drawn images, the signer, the instant and the keys; nothing
//! here reads a file or the clock.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::canonical::{check_envelope, sha256_hex};
use super::chain::advance;
use super::model::{Action, Final, Receipt, Status};
use super::{
    Envelope, EnvelopeError, EventKind, Instant, KeyRing, SigningMark, Transition, effects,
};
use crate::limits::Limits;
use crate::sign::{Signer, read_signature_details, sign_document, sign_evidence};
use crate::stamp::{StampContent, StampError, StampMark, StampRequest, stamp_with};

/// Up to 32 signers, each with a drawn signature and drawn initials.
pub const MAX_SEAL_IMAGES: usize = 64;

const CERTIFICATE_NAME: &str = "PressJet";
const CERTIFICATE_REASON: &str = "Final document following the recorded acceptances";

/// What sealing produces: the transition to store, the certified PDF and the signed evidence.
#[derive(Clone, Debug)]
pub struct Sealed {
    pub transition: Transition,
    pub pdf: Vec<u8>,
    pub evidence: Vec<u8>,
}

/// The receipts of an envelope in position order.
fn receipts(envelope: &Envelope) -> Result<Vec<&Receipt>, EnvelopeError> {
    let mut ordered: Vec<_> = envelope.participants.iter().collect();
    ordered.sort_by_key(|participant| participant.position);
    ordered
        .into_iter()
        .map(|participant| match &participant.decision {
            Some(receipt) if receipt.action == Action::Accept => Ok(receipt),
            _ => Err(EnvelopeError::EnvelopeClosed),
        })
        .collect()
}

/// The marks of every acceptance, and the images they use (each distinct image once).
fn marks_and_images<'a>(
    envelope: &Envelope,
    receipts: &[&Receipt],
    images: &[&'a [u8]],
) -> Result<(Vec<StampMark>, Vec<&'a [u8]>), EnvelopeError> {
    let available: HashMap<String, &'a [u8]> =
        images.iter().map(|image| (sha256_hex(image), *image)).collect();
    let mut used: Vec<&'a [u8]> = Vec::new();
    let mut index_of: HashMap<&str, usize> = HashMap::new();
    let mut marks = Vec::new();
    for receipt in receipts {
        let mut content = |mark: SigningMark| -> Result<StampContent, EnvelopeError> {
            let (hash, text) = match mark {
                SigningMark::Signature => (&receipt.signature_image_sha256, &receipt.name),
                SigningMark::Initials => (&receipt.initials_image_sha256, &receipt.initials),
            };
            if let Some(hash) = hash {
                let image = available.get(hash).ok_or(EnvelopeError::SignatureImageMissing)?;
                let next = used.len();
                let index = *index_of.entry(hash.as_str()).or_insert(next);
                if index == next {
                    used.push(image);
                }
                return Ok(StampContent::Image(index));
            }
            match text {
                Some(text) => Ok(StampContent::Text(text.clone())),
                None => Err(match mark {
                    SigningMark::Signature => EnvelopeError::SignatureNameInvalid,
                    SigningMark::Initials => EnvelopeError::SignatureInitialsInvalid,
                }),
            }
        };
        for field in envelope.revision.fields.iter().filter(|field| field.role == receipt.role) {
            marks.push(StampMark {
                page: field.page,
                x: field.x,
                y: field.y,
                width: field.width,
                height: field.height,
                content: content(field.mark)?,
            });
        }
    }
    if used.len() > MAX_SEAL_IMAGES {
        return Err(EnvelopeError::Document(StampError::LimitExceeded));
    }
    Ok((marks, used))
}

/// Seals a finalizing envelope: paints the acceptances on `pdf`, certifies the result, signs
/// the evidence and moves the envelope to `available`. The envelope is not changed, so a lost
/// result is recovered by calling again.
pub fn seal(
    envelope: &Envelope,
    pdf: &[u8],
    images: &[&[u8]],
    signer: &Signer,
    now: Instant,
    keys: &KeyRing,
    limits: &Limits,
) -> Result<Sealed, EnvelopeError> {
    check_envelope(envelope, keys)?;
    if envelope.status != Status::Finalizing {
        return Err(EnvelopeError::EnvelopeClosed);
    }
    if sha256_hex(pdf) != envelope.revision.pdf_sha256 {
        return Err(EnvelopeError::RevisionHashMismatch);
    }
    let receipts = receipts(envelope)?;
    let (marks, used) = marks_and_images(envelope, &receipts, images)?;
    let request = StampRequest { images: &used, marks: &marks, watermark: None };
    let stamped =
        stamp_with(pdf, &request, limits, MAX_SEAL_IMAGES).map_err(EnvelopeError::Document)?;

    let write_failed = |_: String| EnvelopeError::Document(StampError::WriteFailed);
    let details = read_signature_details(Some(&json!({
        "name": CERTIFICATE_NAME,
        "reason": CERTIFICATE_REASON,
        "signingTime": now.to_string(),
        "certify": true,
    })))
    .map_err(write_failed)?;
    let certified = sign_document(&stamped, &details, signer).map_err(write_failed)?;

    let mut evidence = evidence_v2(envelope, now);
    evidence["finalPdfSha256"] = json!(sha256_hex(&certified));
    let evidence = sign_evidence(evidence.to_string().as_bytes(), signer).map_err(write_failed)?;

    let mut next = envelope.clone();
    next.status = Status::Available;
    let final_ = Final {
        pdf_sha256: sha256_hex(&certified),
        evidence_sha256: sha256_hex(&evidence),
        sealed_at: now,
    };
    let kind = EventKind::Sealed {
        pdf_sha256: final_.pdf_sha256.clone(),
        evidence_sha256: final_.evidence_sha256.clone(),
    };
    next.final_ = Some(final_);
    let event = advance(&mut next, kind, now, keys)?;
    let effects = effects(&next, now, keys)?;
    Ok(Sealed {
        transition: Transition { envelope: next, events: vec![event], effects },
        pdf: certified,
        evidence,
    })
}

/// The evidence before the final PDF's hash is known: what was agreed, by whom and when.
pub(crate) fn evidence_v2(envelope: &Envelope, sealed_at: Instant) -> Value {
    let revision = &envelope.revision;
    let mut participants: Vec<_> = envelope.participants.iter().collect();
    participants.sort_by_key(|participant| participant.position);
    let acceptances: Vec<&Receipt> =
        participants.into_iter().filter_map(|participant| participant.decision.as_ref()).collect();
    json!({
        "format": "pressjet-signing-evidence-v2",
        "custody": "integrator",
        "envelopeId": envelope.envelope_id,
        "revisionId": revision.id,
        "source": revision.source,
        "templateId": revision.template_id,
        "templateSha256": revision.template_sha256,
        "originalPdfSha256": revision.pdf_sha256,
        "sealedAt": sealed_at.to_string(),
        "chainHead": envelope.head_hash,
        "fields": revision.fields,
        "acceptances": acceptances,
    })
}
