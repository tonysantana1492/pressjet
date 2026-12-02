//! Every refusal of the envelope module, with the stable code and HTTP status an integrator's
//! backend answers with.

use std::fmt;

use serde_json::{Value, json};

use super::MAX_SIGNING_PARTICIPANTS;
use crate::stamp::{MAX_STAMP_PDF_BYTES, StampError};

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum EnvelopeError {
    SignerCountInvalid,
    DistinctRecipientsRequired,
    RecipientCountMismatch {
        expected: usize,
    },
    RevisionHashMismatch,
    EnvelopeClosed,
    EnvelopeExpired,
    DecisionAlreadyRecorded,
    WaitingForPreviousSigner,
    PriorAcceptanceChanged,
    SignatureNameInvalid,
    SignatureInitialsInvalid,
    ConsentRequired,
    DeclineHasSignatureValues,
    TemplateChanged,
    IncompatibleTemplate(String),
    LayoutInvalid(Value),
    PreparedPdfTooLarge,
    InvalidTemplateSha256,
    EnvelopeSealInvalid,
    EnvelopeVersionUnsupported,
    InvitationInvalid,
    SigningKeysNotConfigured,
    SigningNotConfigured,
    SigningFieldInvalid(String),
    SignatureImageInvalid,
    SignatureImageMissing,
    ExpiryInvalid,
    VoidReasonInvalid,
    EventChainBroken {
        seq: u64,
    },
    /// `now` is earlier than an instant the envelope already records.
    ClockBehind,
    /// Certifying the PDF or signing the evidence failed.
    SigningFailed,
    /// A PDF refusal from the stamping engine.
    Document(StampError),
}

impl EnvelopeError {
    /// The stable machine-readable code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::SignerCountInvalid => "signer_count_invalid",
            Self::DistinctRecipientsRequired => "distinct_recipients_required",
            Self::RecipientCountMismatch { .. } => "recipient_count_mismatch",
            Self::RevisionHashMismatch => "revision_hash_mismatch",
            Self::EnvelopeClosed => "envelope_closed",
            Self::EnvelopeExpired => "envelope_expired",
            Self::DecisionAlreadyRecorded => "decision_already_recorded",
            Self::WaitingForPreviousSigner => "waiting_for_previous_signer",
            Self::PriorAcceptanceChanged => "prior_acceptance_changed",
            Self::SignatureNameInvalid => "signature_name_invalid",
            Self::SignatureInitialsInvalid => "signature_initials_invalid",
            Self::ConsentRequired => "consent_required",
            Self::DeclineHasSignatureValues => "decline_has_signature_values",
            Self::TemplateChanged => "template_changed",
            Self::IncompatibleTemplate(_) => "incompatible_template",
            Self::LayoutInvalid(_) => "layout_invalid",
            Self::PreparedPdfTooLarge => "prepared_pdf_too_large",
            Self::InvalidTemplateSha256 => "invalid_template_sha256",
            Self::EnvelopeSealInvalid => "envelope_seal_invalid",
            Self::EnvelopeVersionUnsupported => "envelope_version_unsupported",
            Self::InvitationInvalid => "invitation_invalid",
            Self::SigningKeysNotConfigured => "signing_keys_not_configured",
            Self::SigningNotConfigured => "signing_not_configured",
            Self::SigningFieldInvalid(_) => "signing_field_invalid",
            Self::SignatureImageInvalid => "signature_image_invalid",
            Self::SignatureImageMissing => "signature_image_missing",
            Self::ExpiryInvalid => "expiry_invalid",
            Self::VoidReasonInvalid => "void_reason_invalid",
            Self::EventChainBroken { .. } => "event_chain_broken",
            Self::ClockBehind => "clock_behind",
            Self::SigningFailed => "signing_failed",
            Self::Document(StampError::SignedPdf) => "pdf_already_signed",
            Self::Document(StampError::FormFields) => "pdf_has_form_fields",
            Self::Document(StampError::LimitExceeded) => "limit_exceeded",
            Self::Document(_) => "invalid_document",
        }
    }

    /// The HTTP status the pilot answers the same code with.
    pub fn http_status(&self) -> u16 {
        match self {
            Self::DistinctRecipientsRequired
            | Self::DeclineHasSignatureValues
            | Self::InvalidTemplateSha256 => 400,
            Self::RevisionHashMismatch
            | Self::EnvelopeClosed
            | Self::EnvelopeExpired
            | Self::DecisionAlreadyRecorded
            | Self::WaitingForPreviousSigner
            | Self::PriorAcceptanceChanged
            | Self::TemplateChanged
            | Self::ClockBehind => 409,
            Self::InvitationInvalid => 404,
            Self::SigningKeysNotConfigured | Self::SigningNotConfigured => 501,
            Self::SigningFailed => 500,
            _ => 422,
        }
    }

    /// The extension members of the problem document, when the code has any.
    pub fn details(&self) -> Option<Value> {
        match self {
            Self::SignerCountInvalid => Some(json!({"max": MAX_SIGNING_PARTICIPANTS})),
            Self::RecipientCountMismatch { expected } => Some(json!({"expected": expected})),
            Self::PreparedPdfTooLarge => Some(json!({"maxBytes": MAX_STAMP_PDF_BYTES})),
            Self::IncompatibleTemplate(detail) | Self::SigningFieldInvalid(detail) => {
                Some(json!(detail))
            }
            Self::LayoutInvalid(diagnostics) => Some(diagnostics.clone()),
            Self::EventChainBroken { seq } => Some(json!({"seq": seq})),
            // The texts of a stamp refusal are fixed and quote no input.
            Self::Document(error) => Some(json!(error.to_string())),
            _ => None,
        }
    }
}

impl fmt::Display for EnvelopeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::Document(error) = self {
            return fmt::Display::fmt(error, formatter);
        }
        formatter.write_str(match self {
            Self::SignerCountInvalid => "An envelope needs 1 to 32 signers",
            Self::DistinctRecipientsRequired => "Every signer needs a distinct recipient",
            Self::RecipientCountMismatch { .. } => "The recipients do not match the signing roles",
            Self::RevisionHashMismatch => "The PDF is not the one of this envelope",
            Self::EnvelopeClosed => "The envelope is no longer open",
            Self::EnvelopeExpired => "The envelope has expired",
            Self::DecisionAlreadyRecorded => "This signer already decided",
            Self::WaitingForPreviousSigner => "An earlier signer has not decided yet",
            Self::PriorAcceptanceChanged => "An earlier acceptance no longer matches",
            Self::SignatureNameInvalid => "The signature name is not valid",
            Self::SignatureInitialsInvalid => "The initials are not valid",
            Self::ConsentRequired => "Consent to sign electronically is required",
            Self::DeclineHasSignatureValues => "A declined decision carries no signature values",
            Self::TemplateChanged => "The template changed since it was read",
            Self::IncompatibleTemplate(_) => "The template cannot be used for signing",
            Self::LayoutInvalid(_) => "The template has layout errors",
            Self::PreparedPdfTooLarge => "The prepared PDF is too large",
            Self::InvalidTemplateSha256 => "The template hash is not valid",
            Self::EnvelopeSealInvalid => "The envelope seal does not verify",
            Self::EnvelopeVersionUnsupported => "The envelope version is not supported",
            Self::InvitationInvalid => "The invitation is not valid",
            Self::SigningKeysNotConfigured => "The signing keys are missing or invalid",
            Self::SigningNotConfigured => "No signing certificate is configured",
            Self::SigningFieldInvalid(_) => "A signing field is not valid",
            Self::SignatureImageInvalid => "The signature image is not a PNG within the limits",
            Self::SignatureImageMissing => "A drawn signature image is missing",
            Self::ExpiryInvalid => "The expiry is not within the allowed range",
            Self::VoidReasonInvalid => "The void reason is not valid",
            Self::EventChainBroken { .. } => "The event chain does not verify",
            Self::ClockBehind => "The instant is earlier than one the envelope already records",
            Self::SigningFailed => "Certifying the PDF or signing the evidence failed",
            Self::Document(_) => unreachable!("handled above"),
        })
    }
}

impl std::error::Error for EnvelopeError {}
