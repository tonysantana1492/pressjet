//! The multi-signer signing flow as a pure library over a sealed JSON envelope.
//!
//! The integrator stores the envelope in their own database and calls these operations:
//!
//! - [`prepare_template`] renders a template and seals a revision of the PDF;
//! - [`prepare_pdf`] seals a revision of a PDF the integrator owns, with its signing fields;
//! - [`open`] opens an envelope over a revision and invites the first signer;
//! - [`view`] shows the holder of an invitation token what they are asked to sign;
//! - [`decide`] records a signer's acceptance or decline;
//! - [`revoke`] stops an envelope that is still open;
//! - [`seal`] paints the acceptances, certifies the PDF and signs the evidence;
//! - [`void`] voids a completed agreement;
//! - [`void_copy`] issues a watermarked, certified copy of an agreement that cannot complete;
//! - [`effects`] lists the side effects the integrator owes for an envelope;
//! - [`verify`] checks a stored envelope against its event chain.
//!
//! The module reads no clock, no randomness, no files and no network; the caller supplies every
//! instant and every secret. An operation that records an instant refuses one earlier than any
//! the envelope already records (`clock_behind`).
//!
//! # What PressJet guarantees
//!
//! PressJet rejects a stored envelope or event that was changed without the signing key, and the
//! sealed PDF and evidence fix the final history under the organisation's certificate. In this mode
//! PressJet does not witness the signer: the integrator reports who accepted, from where and when
//! the request arrived. PressJet cannot detect an older, valid copy of an envelope restored before
//! sealing, nor any change by someone who holds both the database and the key. Keep the key in the
//! PressJet server, away from the database.

mod canonical;
mod chain;
pub mod cloud_fields;
pub(crate) mod cloud_text;
mod documents;
mod error;
mod fields;
mod instant;
pub(crate) mod job;
mod keys;
mod model;
mod prepare;
mod rules;

pub use chain::{Effect, EffectKind, Event, EventKind, Transition, effects, verify};
pub use documents::{MAX_SEAL_IMAGES, Sealed, seal, void_copy};
pub use error::EnvelopeError;
pub(crate) use fields::positive_zero;
pub use fields::{
    MAX_SIGNING_MARKS, MAX_SIGNING_PARTICIPANTS, SigningField, SigningMark, valid_signing_name,
};
pub use instant::Instant;
pub use keys::KeyRing;
pub use model::{
    Action, Envelope, Final, PageSize, Participant, Receipt, Revision, RevisionSource,
    SCHEMA_VERSION, Seal, Status, Voided,
};
pub use prepare::{
    FieldInput, MAX_PREPARED_PDF_BYTES, Prepared, TemplateInput, prepare_pdf, prepare_template,
};
pub use rules::{
    CONSENT, CONSENT_VERSION, ClientFacts, DEFAULT_LIFETIME_DAYS, Decided, DecisionContext,
    DecisionImages, DecisionInput, MAX_USER_AGENT_BYTES, MAX_VOID_REASON_CHARS, PriorAcceptance,
    View, check_decision, check_recipients, decide, open, reported_user_agent, revoke, view, void,
};

#[cfg(test)]
mod tests {
    pub(crate) mod support;

    mod chain;
    mod documents;
    mod foundations;
    mod job;
    mod pilot;
    mod prepare;
    mod rules;
    mod scenarios;
    mod seal;
}
