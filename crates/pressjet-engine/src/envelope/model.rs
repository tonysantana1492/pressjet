//! The typed, readable envelope and its revision. Optional members that are absent are omitted
//! when written and read either missing or `null`.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use super::{EnvelopeError, Instant, SigningField};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Open,
    Declined,
    Revoked,
    Finalizing,
    Available,
    Voided,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RevisionSource {
    Template,
    Pdf,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Seal {
    pub kid: String,
    pub mac: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Revision {
    pub id: String,
    pub source: RevisionSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_sha256: Option<String>,
    pub pdf_sha256: String,
    pub pages: Vec<PageSize>,
    pub fields: Vec<SigningField>,
    pub seal: Seal,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Accept,
    Decline,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Receipt {
    pub receipt_id: String,
    pub role: String,
    pub action: Action,
    pub envelope_id: String,
    pub revision_id: String,
    pub pdf_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub email: String,
    pub participant_id: String,
    /// Always `invitation-link`.
    pub access_method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior_acceptance_id: Option<String>,
    pub accepted_at: Instant,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initials: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip_address: Option<IpAddr>,
    /// `integrator` when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip_address_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_image_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initials_image_sha256: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Participant {
    pub id: String,
    pub position: u32,
    pub role: String,
    pub email: String,
    pub token_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Receipt>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Final {
    pub pdf_sha256: String,
    pub evidence_sha256: String,
    pub sealed_at: Instant,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Voided {
    pub at: Instant,
    pub reason: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Envelope {
    pub schema_version: u32,
    pub envelope_id: String,
    pub version: u64,
    pub status: Status,
    pub created_at: Instant,
    pub expires_at: Instant,
    pub token_kid: String,
    pub revision: Revision,
    pub participants: Vec<Participant>,
    #[serde(rename = "final", default, skip_serializing_if = "Option::is_none")]
    pub final_: Option<Final>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voided: Option<Voided>,
    pub head_hash: String,
    pub seal: Seal,
}

impl Envelope {
    /// Reads a stored envelope. Any shape defect is `envelope_seal_invalid`, except a version
    /// other than 1, which is `envelope_version_unsupported`. The seal is not checked here.
    pub fn parse(json: &[u8]) -> Result<Envelope, EnvelopeError> {
        let invalid = |_| EnvelopeError::EnvelopeSealInvalid;
        let value: serde_json::Value = serde_json::from_slice(json).map_err(invalid)?;
        match value.get("schemaVersion").and_then(serde_json::Value::as_u64) {
            Some(1) => {}
            Some(_) => return Err(EnvelopeError::EnvelopeVersionUnsupported),
            None => return Err(EnvelopeError::EnvelopeSealInvalid),
        }
        serde_json::from_value(value).map_err(invalid)
    }

    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("an envelope always serialises")
    }
}

impl Revision {
    pub fn parse(json: &[u8]) -> Result<Revision, EnvelopeError> {
        serde_json::from_slice(json).map_err(|_| EnvelopeError::EnvelopeSealInvalid)
    }

    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("a revision always serialises")
    }
}
