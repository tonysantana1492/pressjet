//! Signing field types shared by the template pass, the pilot and the envelope.

use serde::{Deserialize, Serialize, Serializer};

/// The pilot's visible stamp uses a standard single-byte PDF font.
pub fn valid_signing_name(name: &str) -> bool {
    name == name.trim()
        && !name.is_empty()
        && name.chars().count() <= 64
        && name.chars().all(|ch| matches!(ch, ' '..='~' | '\u{a1}'..='\u{ff}') && ch != '\u{ad}')
}

/// `-0.0` as `+0.0`, every other value unchanged. Stores such as PostgreSQL `jsonb` and
/// JavaScript read `-0` back as `0`, so a sealed coordinate must never be written as `-0.0`.
pub(crate) fn positive_zero(value: f32) -> f32 {
    if value == 0.0 { 0.0 } else { value }
}

/// `serialize_with` for coordinates: writes `-0.0` as `0.0`, so the canonical bytes of a value
/// a store returned as `-0` match the bytes it was sealed with.
pub(crate) fn coordinate<S: Serializer>(value: &f32, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_f32(positive_zero(*value))
}

/// The maximum number of signers accepted by one envelope.
pub const MAX_SIGNING_PARTICIPANTS: usize = 32;
pub const MAX_SIGNING_MARKS: usize = 256;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SigningMark {
    #[default]
    Signature,
    Initials,
}

impl SigningMark {
    pub(crate) fn minimum_width(self) -> f32 {
        match self {
            Self::Signature => 100.0,
            Self::Initials => 44.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SigningField {
    pub anchor_id: String,
    pub role: String,
    #[serde(default)]
    pub mark: SigningMark,
    #[serde(deserialize_with = "super::model::whole")]
    pub page: usize,
    #[serde(serialize_with = "coordinate")]
    pub x: f32,
    #[serde(serialize_with = "coordinate")]
    pub y: f32,
    #[serde(serialize_with = "coordinate")]
    pub width: f32,
    #[serde(serialize_with = "coordinate")]
    pub height: f32,
}

impl SigningField {
    pub fn fits_text(&self, text: &str) -> bool {
        let count = text.chars().count();
        valid_signing_name(text)
            && (self.mark != SigningMark::Initials || count <= 12)
            && (self.width - 12.0) >= 6.0 * 1.1 * count as f32
    }
}
