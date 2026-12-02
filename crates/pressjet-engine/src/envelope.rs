//! The sealed signing envelope: pure, deterministic types and rules. This module reads no clock,
//! no randomness, no files and no network; the caller supplies every instant and every secret.

// Reached only from tests until the operations of the next tasks call it; Task 3 removes this.
#[allow(dead_code)]
mod canonical;
mod error;
mod fields;
mod instant;
mod keys;
mod model;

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

#[cfg(test)]
mod tests {
    pub(crate) mod support;

    mod foundations;
    mod seal;
}
