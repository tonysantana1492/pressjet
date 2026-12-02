//! The multi-signer signing flow as a pure library over a sealed JSON envelope.
//!
//! The integrator stores the envelope in their own database and calls [`prepare_template`] or
//! [`prepare_pdf`], [`open`], [`decide`], [`seal`], [`void`] and [`void_copy`]. The module reads no
//! clock, no randomness, no files and no network; the caller supplies every instant and every
//! secret.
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
mod documents;
mod error;
mod fields;
mod instant;
mod keys;
mod model;
mod prepare;
mod rules;

pub use chain::{Effect, EffectKind, Event, EventKind, Transition, effects, verify};
pub use documents::{MAX_SEAL_IMAGES, Sealed, seal, void_copy};
pub use error::EnvelopeError;
pub use fields::{
    MAX_SIGNING_MARKS, MAX_SIGNING_PARTICIPANTS, SigningField, SigningMark, valid_signing_name,
};
pub use instant::Instant;
pub use keys::KeyRing;
pub use model::{
    Action, Envelope, Final, PageSize, Participant, Receipt, Revision, RevisionSource,
    SCHEMA_VERSION, Seal, Status, Voided,
};
pub use prepare::{FieldInput, Prepared, TemplateInput, prepare_pdf, prepare_template};
pub use rules::{
    CONSENT, CONSENT_VERSION, ClientFacts, DEFAULT_LIFETIME_DAYS, Decided, DecisionImages,
    DecisionInput, MAX_VOID_REASON_CHARS, PriorAcceptance, View, decide, open, revoke, view, void,
};

#[cfg(test)]
mod tests {
    pub(crate) mod support;

    mod chain;
    mod documents;
    mod foundations;
    mod pilot;
    mod prepare;
    mod rules;
    mod scenarios;
    mod seal;
}
