//! The sealed signing envelope: pure, deterministic types and rules. This module reads no clock,
//! no randomness, no files and no network; the caller supplies every instant and every secret.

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
    mod prepare;
    mod rules;
    mod scenarios;
    mod seal;
}
