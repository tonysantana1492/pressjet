//! Sealing: the final PDF with the acceptances painted, certified, and the signed evidence.
//! The caller supplies the PDF, the drawn images, the signer, the instant and the keys; nothing
//! here reads a file or the clock.

use std::collections::HashMap;

use lopdf::{Dictionary, Document, Object};
use serde_json::{Value, json};

use super::canonical::{check_envelope, sha256_hex};
use super::chain::advance;
use super::model::{Action, Final, Receipt, Status};
use super::rules::check_clock;
use super::{
    Envelope, EnvelopeError, EventKind, Instant, KeyRing, SigningMark, Transition, effects,
};
use crate::limits::Limits;
use crate::merge::load;
use crate::pdf_signature::protected_by_signature;
use crate::sign::{SUB_FILTER, Signer, read_signature_details, sign_document, sign_evidence};
use crate::stamp::{
    MAX_STAMP_IMAGE_PIXELS, MAX_STAMP_PDF_BYTES, StampContent, StampError, StampMark, StampRequest,
    stamp_with,
};

/// Up to 32 signers, each with a drawn signature and drawn initials.
pub const MAX_SEAL_IMAGES: usize = 64;

const DEFAULT_VOID_LABEL: &str = "VOIDED";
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
    check_clock(envelope, now)?;
    if envelope.status != Status::Finalizing {
        return Err(EnvelopeError::EnvelopeClosed);
    }
    if sha256_hex(pdf) != envelope.revision.pdf_sha256 {
        return Err(EnvelopeError::RevisionHashMismatch);
    }
    let receipts = receipts(envelope)?;
    let (marks, used) = marks_and_images(envelope, &receipts, images)?;
    let request = StampRequest { images: &used, marks: &marks, watermark: None };
    let stamped = stamp_with(
        pdf,
        &request,
        limits,
        MAX_STAMP_PDF_BYTES,
        MAX_SEAL_IMAGES,
        MAX_SEAL_IMAGES as u64 * MAX_STAMP_IMAGE_PIXELS,
    )
    .map_err(EnvelopeError::Document)?;

    let write_failed = |_: String| EnvelopeError::Document(StampError::WriteFailed);
    let details = read_signature_details(Some(&json!({
        "name": CERTIFICATE_NAME,
        "reason": CERTIFICATE_REASON,
        "signingTime": now.to_string(),
        "certify": true,
    })))
    .map_err(write_failed)?;
    let signing_failed = |_: String| EnvelopeError::SigningFailed;
    let certified = sign_document(&stamped, &details, signer).map_err(signing_failed)?;
    let pdf_sha256 = sha256_hex(&certified);

    let mut evidence = evidence_v2(envelope, now);
    evidence["finalPdfSha256"] = json!(pdf_sha256);
    let evidence =
        sign_evidence(evidence.to_string().as_bytes(), signer).map_err(signing_failed)?;

    let mut next = envelope.clone();
    next.status = Status::Available;
    let final_ = Final { pdf_sha256, evidence_sha256: sha256_hex(&evidence), sealed_at: now };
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
    // Through the envelope's own text, not `json!`: that widens each f32 to an f64
    // (`72.0999984741211`), and the evidence must name the coordinates the envelope names.
    let fields: Value = serde_json::to_vec(&revision.fields)
        .and_then(|text| serde_json::from_slice(&text))
        .expect("signing fields always serialise");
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
        "fields": fields,
        "acceptances": acceptances,
    })
}

/// Issues a copy of the agreement's own PDF with the watermark on every page, certified with
/// the organisation's certificate. Allowed once the agreement can no longer complete: declined,
/// revoked, voided, or open past its expiry. The envelope is not changed.
pub fn void_copy(
    envelope: &Envelope,
    pdf: &[u8],
    label: Option<&str>,
    signer: &Signer,
    now: Instant,
    keys: &KeyRing,
    limits: &Limits,
) -> Result<Vec<u8>, EnvelopeError> {
    check_envelope(envelope, keys)?;
    let allowed = match envelope.status {
        Status::Declined | Status::Revoked | Status::Voided => true,
        Status::Open => now >= envelope.expires_at,
        _ => false,
    };
    if !allowed {
        return Err(EnvelopeError::EnvelopeClosed);
    }
    let expected = match (&envelope.status, &envelope.final_) {
        (Status::Voided, Some(final_)) => &final_.pdf_sha256,
        (Status::Voided, None) => return Err(EnvelopeError::EnvelopeClosed),
        _ => &envelope.revision.pdf_sha256,
    };
    if sha256_hex(pdf) != *expected {
        return Err(EnvelopeError::RevisionHashMismatch);
    }
    let source = if envelope.status == Status::Voided {
        strip_pressjet_certification(pdf)?
    } else {
        pdf.to_vec()
    };
    let request = StampRequest {
        images: &[],
        marks: &[],
        watermark: Some(label.unwrap_or(DEFAULT_VOID_LABEL)),
    };
    let stamped = stamp_with(
        &source,
        &request,
        limits,
        MAX_STAMP_PDF_BYTES,
        MAX_SEAL_IMAGES,
        MAX_SEAL_IMAGES as u64 * MAX_STAMP_IMAGE_PIXELS,
    )
    .map_err(EnvelopeError::Document)?;

    let write_failed = |_: String| EnvelopeError::Document(StampError::WriteFailed);
    let details = read_signature_details(Some(&json!({
        "name": CERTIFICATE_NAME,
        "reason": format!(
            "Voided copy of envelope {} made from PDF {}",
            envelope.envelope_id,
            sha256_hex(pdf)
        ),
        "signingTime": now.to_string(),
        "certify": true,
    })))
    .map_err(write_failed)?;
    sign_document(&stamped, &details, signer).map_err(|_| EnvelopeError::SigningFailed)
}

fn signed() -> EnvelopeError {
    EnvelopeError::Document(StampError::SignedPdf)
}

fn is_name(object: Option<&Object>, expected: &[u8]) -> bool {
    object.and_then(|object| object.as_name().ok()) == Some(expected)
}

fn is_text(object: Option<&Object>, expected: &str) -> bool {
    object.and_then(|object| object.as_str().ok()) == Some(expected.as_bytes())
}

/// The dictionary behind `object`, whether it is written inline or as a reference.
fn dict_of<'a>(document: &'a Document, object: &'a Object) -> Option<&'a Dictionary> {
    document.dereference(object).ok()?.1.as_dict().ok()
}

fn array_of<'a>(document: &'a Document, object: &'a Object) -> Option<&'a Vec<Object>> {
    document.dereference(object).ok()?.1.as_array().ok()
}

fn has_exactly(dictionary: &Dictionary, keys: &[&[u8]]) -> bool {
    dictionary.len() == keys.len() && keys.iter().all(|key| dictionary.has(key))
}

/// Removes the certification `sign.rs` writes and nothing else, so the PDF can be stamped
/// again. Anything that is not exactly that shape is refused as already signed.
pub(crate) fn strip_pressjet_certification(pdf: &[u8]) -> Result<Vec<u8>, EnvelopeError> {
    let mut document = load(pdf).map_err(|_| EnvelopeError::Document(StampError::InvalidPdf))?;
    let first_page = document.get_pages().into_values().next().ok_or_else(signed)?;
    let catalog_id =
        document.trailer.get(b"Root").and_then(Object::as_reference).map_err(|_| signed())?;
    let catalog = document.get_dictionary(catalog_id).map_err(|_| signed())?;

    // Catalog: /Perms << /DocMDP sig >> and the form.
    let permissions = catalog.get(b"Perms").ok().ok_or_else(signed)?;
    let permissions_dict = dict_of(&document, permissions).ok_or_else(signed)?;
    if !has_exactly(permissions_dict, &[b"DocMDP"]) {
        return Err(signed());
    }
    let sig_id =
        permissions_dict.get(b"DocMDP").and_then(Object::as_reference).map_err(|_| signed())?;
    let form = catalog.get(b"AcroForm").ok().ok_or_else(signed)?;
    let form_dict = dict_of(&document, form).ok_or_else(signed)?;
    let fields =
        form_dict.get(b"Fields").ok().and_then(|f| array_of(&document, f)).ok_or_else(signed)?;
    let [Object::Reference(widget_id)] = fields.as_slice() else { return Err(signed()) };
    let widget_id = *widget_id;
    if !matches!(form_dict.get(b"SigFlags"), Ok(Object::Integer(3))) {
        return Err(signed());
    }

    // The signature.
    let signature = document.get_dictionary(sig_id).map_err(|_| signed())?;
    let reference_ok =
        signature.get(b"Reference").ok().and_then(|r| array_of(&document, r)).is_some_and(
            |items| {
                matches!(items.as_slice(), [one] if dict_of(&document, one).is_some_and(|r| {
                    is_name(r.get(b"Type").ok(), b"SigRef")
                        && is_name(r.get(b"TransformMethod").ok(), b"DocMDP")
                }))
            },
        );
    if !(is_name(signature.get(b"Type").ok(), b"Sig")
        && is_name(signature.get(b"Filter").ok(), b"Adobe.PPKLite")
        && is_name(signature.get(b"SubFilter").ok(), SUB_FILTER.as_bytes())
        && is_text(signature.get(b"Name").ok(), CERTIFICATE_NAME)
        && signature.has(b"ByteRange")
        && signature.has(b"Contents")
        && reference_ok)
    {
        return Err(signed());
    }

    // The widget.
    let widget = document.get_dictionary(widget_id).map_err(|_| signed())?;
    let zero_rect = widget
        .get(b"Rect")
        .and_then(Object::as_array)
        .is_ok_and(|rect| rect.len() == 4 && rect.iter().all(|n| matches!(n, Object::Integer(0))));
    if !(has_exactly(widget, &[b"Type", b"Subtype", b"FT", b"Rect", b"V", b"T", b"F", b"P"])
        && is_name(widget.get(b"Type").ok(), b"Annot")
        && is_name(widget.get(b"Subtype").ok(), b"Widget")
        && is_name(widget.get(b"FT").ok(), b"Sig")
        && zero_rect
        && widget.get(b"V").and_then(Object::as_reference).ok() == Some(sig_id)
        && is_text(widget.get(b"T").ok(), "Signature1")
        && matches!(widget.get(b"F"), Ok(Object::Integer(4)))
        && widget.get(b"P").and_then(Object::as_reference).ok() == Some(first_page))
    {
        return Err(signed());
    }

    // Nothing else anywhere may be a signature or a signature field, and the widget must hang
    // from the first page.
    let mut signatures = 0;
    let mut sig_fields = 0;
    let mut widgets = 0;
    let mut pending: Vec<&Object> = document.objects.values().collect();
    while let Some(object) = pending.pop() {
        let dictionary = match object {
            Object::Dictionary(dictionary) => dictionary,
            Object::Stream(stream) => &stream.dict,
            Object::Array(items) => {
                pending.extend(items);
                continue;
            }
            _ => continue,
        };
        signatures += usize::from(
            dictionary.has(b"ByteRange") || is_name(dictionary.get(b"Type").ok(), b"Sig"),
        );
        sig_fields += usize::from(is_name(dictionary.get(b"FT").ok(), b"Sig"));
        widgets += usize::from(is_name(dictionary.get(b"Subtype").ok(), b"Widget"));
        pending.extend(dictionary.iter().map(|(_, value)| value));
    }
    if (signatures, sig_fields, widgets) != (1, 1, 1) {
        return Err(signed());
    }
    let page = document.get_dictionary(first_page).map_err(|_| signed())?;
    let annots = page.get(b"Annots").ok().ok_or_else(signed)?;
    let listed = array_of(&document, annots)
        .is_some_and(|items| items.contains(&Object::Reference(widget_id)));
    if !listed {
        return Err(signed());
    }

    // Remove: the annotation entry, the form, the permissions and both objects.
    let remaining: Vec<Object> = array_of(&document, annots)
        .map(|items| {
            items.iter().filter(|o| **o != Object::Reference(widget_id)).cloned().collect()
        })
        .unwrap_or_default();
    let annots_ref = annots.as_reference().ok();
    let form_ref = form.as_reference().ok();
    let permissions_ref = permissions.as_reference().ok();
    let page = document.get_dictionary_mut(first_page).map_err(|_| signed())?;
    if remaining.is_empty() {
        page.remove(b"Annots");
    } else if annots_ref.is_none() {
        page.set("Annots", remaining.clone());
    }
    if let Some(id) = annots_ref {
        if remaining.is_empty() {
            document.objects.remove(&id);
        } else {
            document.objects.insert(id, Object::Array(remaining));
        }
    }
    let catalog = document.get_dictionary_mut(catalog_id).map_err(|_| signed())?;
    catalog.remove(b"Perms");
    catalog.remove(b"AcroForm");
    for id in [form_ref, permissions_ref, Some(sig_id), Some(widget_id)].into_iter().flatten() {
        document.objects.remove(&id);
    }

    let mut out = Vec::new();
    document.save_to(&mut out).map_err(|_| EnvelopeError::Document(StampError::WriteFailed))?;
    let reloaded = load(&out).map_err(|_| EnvelopeError::Document(StampError::WriteFailed))?;
    if protected_by_signature(&reloaded) {
        return Err(signed());
    }
    Ok(out)
}
