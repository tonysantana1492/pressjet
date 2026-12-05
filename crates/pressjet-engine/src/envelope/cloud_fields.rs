//! Fields typed by the Cloud editor and shared by decision validation and the sealing worker.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::cloud_text;
use super::fields::{SigningField, SigningMark, coordinate, valid_signing_name};
use super::{DecisionContext, DecisionImages, DecisionInput, EnvelopeError};

pub fn valid_cloud_name(text: &str) -> bool {
    valid_signing_name(text) || cloud_text::font(text).is_some()
}

pub(crate) fn fits_signature(field: &SigningField, text: &str) -> bool {
    (field.mark != SigningMark::Initials || text.chars().count() <= 12)
        && cloud_text::fits(text, field.width, field.height)
}

/// Apply the same receipt and consent rules as the stateless signer, with Cloud's font catalog
/// for typed marks. The legacy decision entry point keeps its original single-byte rules.
pub fn check_cloud_decision(
    context: &DecisionContext<'_>,
    input: &DecisionInput,
) -> Result<(), EnvelopeError> {
    super::rules::check_decision_with(context, input, &DecisionImages::default(), fits_signature)
}

/// A bounded signature sketch in a 1000 by 1000 coordinate space.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(transparent)]
pub struct SignatureDrawing(pub Vec<Vec<[u16; 2]>>);

impl SignatureDrawing {
    pub fn valid(&self) -> bool {
        (1..=32).contains(&self.0.len())
            && self.0.iter().map(Vec::len).sum::<usize>() <= 1024
            && self.0.iter().all(|stroke| {
                stroke.len() >= 2
                    && stroke.iter().all(|point| point[0] <= 1000 && point[1] <= 1000)
                    && stroke.windows(2).any(|pair| pair[0] != pair[1])
            })
    }
}

pub fn check_drawn_cloud_decision(
    context: &DecisionContext<'_>,
    input: &DecisionInput,
) -> Result<(), EnvelopeError> {
    super::rules::check_decision_with(context, input, &DecisionImages::default(), |field, text| {
        if field.mark == SigningMark::Signature {
            super::rules::drawn_name_valid(text)
        } else {
            fits_signature(field, text)
        }
    })
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FieldMark {
    #[default]
    Signature,
    Initials,
    SignerName,
    SignedDate,
    Date,
    Text,
    Number,
    Email,
    Checkbox,
    Dropdown,
    Radio,
}

impl FieldMark {
    pub fn signature(self) -> Option<SigningMark> {
        match self {
            Self::Signature => Some(SigningMark::Signature),
            Self::Initials => Some(SigningMark::Initials),
            _ => None,
        }
    }

    pub fn automatic(self) -> bool {
        matches!(self, Self::SignerName | Self::SignedDate)
    }

    fn choice(self) -> bool {
        matches!(self, Self::Dropdown | Self::Radio)
    }
}

fn required() -> bool {
    true
}

fn is_required(value: &bool) -> bool {
    *value
}

fn empty(value: &str) -> bool {
    value.is_empty()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudField {
    pub anchor_id: String,
    pub role: String,
    #[serde(default)]
    pub mark: FieldMark,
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
    #[serde(default = "required", skip_serializing_if = "is_required")]
    pub required: bool,
    #[serde(default, skip_serializing_if = "empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
}

/// A field value is addressed by both PDF position and anchor ID. A packet may reuse the same
/// anchor IDs on separate PDFs.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FieldValue {
    #[serde(deserialize_with = "super::model::whole")]
    pub document: usize,
    pub anchor_id: String,
    pub value: Value,
}

impl CloudField {
    pub fn valid_definition(&self) -> bool {
        let optional = self.mark.signature().is_none() && !self.mark.automatic();
        if self.label.chars().count() > 80
            || self.label.chars().any(char::is_control)
            || (!self.required && !optional)
        {
            return false;
        }
        if matches!(self.mark, FieldMark::Date | FieldMark::SignedDate)
            && !self.fits_text("2026-01-01")
        {
            return false;
        }
        if !self.mark.choice() {
            return self.options.is_empty();
        }
        let mut seen = HashSet::new();
        (2..=20).contains(&self.options.len())
            && self.options.iter().all(|value| self.fits_text(value) && seen.insert(value))
    }

    pub fn geometry(&self, mark: SigningMark) -> SigningField {
        SigningField {
            anchor_id: self.anchor_id.clone(),
            role: self.role.clone(),
            mark,
            page: self.page,
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
        }
    }

    pub fn fits_text(&self, value: &str) -> bool {
        cloud_text::fits(value, self.width, self.height)
    }

    /// Validate a recorded value and return its printable representation. An unchecked optional
    /// checkbox is still recorded as a boolean and produces no mark on the PDF.
    pub fn print_value<'a>(&self, value: &'a Value) -> Result<Option<&'a str>, &'static str> {
        if self.mark == FieldMark::Checkbox {
            return match value.as_bool() {
                Some(true) => Ok(Some("X")),
                Some(false) if !self.required => Ok(None),
                _ => Err("invalid_field_value"),
            };
        }
        let text =
            value.as_str().filter(|text| self.fits_text(text)).ok_or("invalid_field_value")?;
        let valid = match self.mark {
            FieldMark::Date | FieldMark::SignedDate => valid_date(text),
            FieldMark::Number => valid_decimal(text),
            FieldMark::Email => valid_email(text),
            FieldMark::Dropdown | FieldMark::Radio => {
                self.options.iter().any(|option| option == text)
            }
            FieldMark::Text | FieldMark::SignerName => true,
            FieldMark::Checkbox | FieldMark::Signature | FieldMark::Initials => false,
        };
        valid.then_some(Some(text)).ok_or("invalid_field_value")
    }
}

fn valid_date(value: &str) -> bool {
    const FORMAT: &[time::format_description::BorrowedFormatItem<'_>] =
        time::macros::format_description!("[year]-[month]-[day]");
    value.len() == 10 && time::Date::parse(value, &FORMAT).is_ok_and(|date| date.year() > 0)
}

fn valid_decimal(value: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let positive = value.strip_prefix('-').unwrap_or(value);
    value.len() <= 32
        && match positive.split_once('.') {
            Some((integer, fraction)) => digits(integer) && digits(fraction),
            None => digits(positive),
        }
}

fn valid_email(value: &str) -> bool {
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !value.bytes().any(|byte| !byte.is_ascii_graphic() || b"()<>[],;:\"\\ ".contains(&byte))
        && !domain.contains('@')
}
