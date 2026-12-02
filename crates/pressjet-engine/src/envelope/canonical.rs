//! Canonical bytes and seals. The canonical form is produced from the typed values alone, in
//! declaration order and without whitespace, so the seal depends on values, not on the text a
//! database returned. It never goes through `serde_json::Value`, so the `preserve_order`
//! feature of the workspace cannot change it.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Serialize;
use serde::ser::{SerializeStruct, Serializer};
use sha2::{Digest, Sha256};

use super::keys::Purpose;
use super::model::{Envelope, Revision, Seal};
use super::{EnvelopeError, KeyRing};

const ENVELOPE_DOMAIN: &[u8] = b"pressjet-signing-envelope-v1\0";
// Revisions are sealed by `open` and read back by `decide`, in later tasks.
#[allow(dead_code)]
const REVISION_DOMAIN: &[u8] = b"pressjet-signing-revision-v1\0";

/// A revision without its seal.
#[allow(dead_code)]
struct UnsealedRevision<'a>(&'a Revision);

impl Serialize for UnsealedRevision<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let r = self.0;
        let mut out = serializer.serialize_struct("Revision", 7)?;
        out.serialize_field("id", &r.id)?;
        out.serialize_field("source", &r.source)?;
        optional(&mut out, "templateId", &r.template_id)?;
        optional(&mut out, "templateSha256", &r.template_sha256)?;
        out.serialize_field("pdfSha256", &r.pdf_sha256)?;
        out.serialize_field("pages", &r.pages)?;
        out.serialize_field("fields", &r.fields)?;
        out.end()
    }
}

/// An envelope without its seal. The revision keeps its own.
struct UnsealedEnvelope<'a>(&'a Envelope);

impl Serialize for UnsealedEnvelope<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let e = self.0;
        let mut out = serializer.serialize_struct("Envelope", 12)?;
        out.serialize_field("schemaVersion", &e.schema_version)?;
        out.serialize_field("envelopeId", &e.envelope_id)?;
        out.serialize_field("version", &e.version)?;
        out.serialize_field("status", &e.status)?;
        out.serialize_field("createdAt", &e.created_at)?;
        out.serialize_field("expiresAt", &e.expires_at)?;
        out.serialize_field("tokenKid", &e.token_kid)?;
        out.serialize_field("revision", &e.revision)?;
        out.serialize_field("participants", &e.participants)?;
        optional(&mut out, "final", &e.final_)?;
        optional(&mut out, "voided", &e.voided)?;
        out.serialize_field("headHash", &e.head_hash)?;
        out.end()
    }
}

fn optional<S: SerializeStruct, T: Serialize>(
    out: &mut S,
    key: &'static str,
    value: &Option<T>,
) -> Result<(), S::Error> {
    match value {
        Some(value) => out.serialize_field(key, value),
        None => out.skip_field(key),
    }
}

fn canonical<T: Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).expect("typed values always serialise")
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sign(keys: &KeyRing, domain: &[u8], canonical: &[u8]) -> Result<Seal, EnvelopeError> {
    let kid = keys.current();
    let mac = keys
        .mac(kid, Purpose::State, &[domain, canonical])
        .ok_or(EnvelopeError::SigningKeysNotConfigured)?;
    Ok(Seal { kid: kid.to_owned(), mac: URL_SAFE_NO_PAD.encode(mac) })
}

fn check(
    keys: &KeyRing,
    seal: &Seal,
    domain: &[u8],
    canonical: &[u8],
) -> Result<(), EnvelopeError> {
    let mac = URL_SAFE_NO_PAD.decode(&seal.mac).map_err(|_| EnvelopeError::EnvelopeSealInvalid)?;
    if keys.verify(&seal.kid, Purpose::State, &[domain, canonical], &mac) {
        Ok(())
    } else {
        Err(EnvelopeError::EnvelopeSealInvalid)
    }
}

pub(crate) fn envelope_canonical(envelope: &Envelope) -> Vec<u8> {
    canonical(&UnsealedEnvelope(envelope))
}

pub(crate) fn seal_envelope(envelope: &mut Envelope, keys: &KeyRing) -> Result<(), EnvelopeError> {
    envelope.seal = sign(keys, ENVELOPE_DOMAIN, &envelope_canonical(envelope))?;
    Ok(())
}

pub(crate) fn check_envelope(envelope: &Envelope, keys: &KeyRing) -> Result<(), EnvelopeError> {
    check(keys, &envelope.seal, ENVELOPE_DOMAIN, &envelope_canonical(envelope))
}

#[allow(dead_code)]
pub(crate) fn revision_canonical(revision: &Revision) -> Vec<u8> {
    canonical(&UnsealedRevision(revision))
}

#[allow(dead_code)]
pub(crate) fn seal_revision(revision: &mut Revision, keys: &KeyRing) -> Result<(), EnvelopeError> {
    revision.seal = sign(keys, REVISION_DOMAIN, &canonical(&UnsealedRevision(revision)))?;
    Ok(())
}

#[allow(dead_code)]
pub(crate) fn check_revision(revision: &Revision, keys: &KeyRing) -> Result<(), EnvelopeError> {
    check(keys, &revision.seal, REVISION_DOMAIN, &canonical(&UnsealedRevision(revision)))
}
