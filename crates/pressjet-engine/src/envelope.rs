//! The sealed signing envelope: pure, deterministic types and rules. This module reads no clock,
//! no randomness, no files and no network; the caller supplies every instant and every secret.

mod error;
mod fields;
mod instant;
mod keys;

pub use error::EnvelopeError;
pub use fields::{
    MAX_SIGNING_MARKS, MAX_SIGNING_PARTICIPANTS, SigningField, SigningMark, valid_signing_name,
};
pub use instant::Instant;
pub use keys::KeyRing;

#[cfg(test)]
mod tests {
    pub(crate) mod support;

    mod foundations;
}
