//! PAdES baseline (B-B) signatures with a certificate held as PKCS#12.
//!
//! The signature covers every byte of the file except its own placeholder, so any later edit
//! shows as an invalid signature in a PDF reader. The CMS is
//! SignedData version 1, SHA-256, RSA PKCS#1 v1.5, with the content type, message digest and ESS
//! signing-certificate-v2 attributes. The signing time lives in the PDF's `/M` entry, as PAdES
//! asks.

use std::time::{Duration, SystemTime};

use lopdf::{Dictionary, IncrementalDocument, Object, ObjectId, StringFormat};
use p12_keystore::{KeyStore, KeyStoreEntry, Pkcs12ImportPolicy};
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey};
use rsa::{Pkcs1v15Sign, PrivateKey, PublicKey};
use serde_json::Value;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::dates;
use crate::der;
use crate::{Limits, merge::load};

pub(crate) const SUB_FILTER: &str = "ETSI.CAdES.detached";
/// Bytes reserved for the CMS: a 4096-bit key with a three-certificate chain fits with room.
const RESERVED_BYTES: usize = 16_384;
const MAXIMUM_TEXT_LENGTH: usize = 300;
/// A byte range entry is written this wide, then overwritten with the real offset.
const RANGE_PLACEHOLDER: i64 = 9_999_999_999;

const OID_DATA: &str = "1.2.840.113549.1.7.1";
const OID_SIGNED_DATA: &str = "1.2.840.113549.1.7.2";
const OID_CONTENT_TYPE: &str = "1.2.840.113549.1.9.3";
const OID_MESSAGE_DIGEST: &str = "1.2.840.113549.1.9.4";
const OID_SIGNING_CERTIFICATE_V2: &str = "1.2.840.113549.1.9.16.2.47";
const OID_SHA256: &str = "2.16.840.1.101.3.4.2.1";
const OID_RSA_ENCRYPTION: &str = "1.2.840.113549.1.1.1";

/// The signing key and the certificates that travel in the signature, all as DER.
///
/// `key` is secret: a caller that holds an `Identity` should overwrite `key` (for example with
/// `zeroize`) once it no longer signs. The type has no `Drop` because its fields are public.
pub struct Identity {
    /// The RSA private key as PKCS#8.
    pub key: Vec<u8>,
    pub certificates: Vec<Vec<u8>>,
    /// The index of the certificate that belongs to the key.
    pub signer: usize,
}

/// Who signs: the identity and how PDF readers show the signature's location and contact.
pub struct Signer {
    pub identity: Identity,
    pub location: String,
    pub contact: String,
}

/// The parts of an X.509 certificate the signature refers to.
struct CertificateParts<'a> {
    serial: &'a [u8],
    issuer: &'a [u8],
    public_key: &'a [u8],
}

fn certificate_parts(certificate: &[u8]) -> Option<CertificateParts<'_>> {
    let (outer, _) = der::read(certificate)?;
    let (body, _) = der::read(outer.content)?;
    let (mut field, mut rest) = der::read(body.content)?;

    // The version is optional and explicitly tagged.
    if field.tag == der::CONTEXT_0 {
        (field, rest) = der::read(rest)?;
    }

    let serial = field.content;
    let (_signature_algorithm, rest) = der::read(rest)?;
    let (issuer, rest) = der::read(rest)?;
    let (_validity, rest) = der::read(rest)?;
    let (_subject, rest) = der::read(rest)?;
    let (public_key, _) = der::read(rest)?;

    Some(CertificateParts { serial, issuer: issuer.whole, public_key: public_key.whole })
}

impl Identity {
    /// Reads the key and its certificate; the rest of the chain travels in the signature.
    pub fn from_pkcs12(archive: &[u8], passphrase: &str) -> Result<Identity, String> {
        let store = KeyStore::from_pkcs12(archive, passphrase, Pkcs12ImportPolicy::Relaxed)
            .map_err(|_| "The signing certificate could not be read.")?;
        let mut key = None;
        let mut certificates: Vec<Vec<u8>> = Vec::new();

        let add = |certificate: &[u8], certificates: &mut Vec<Vec<u8>>| {
            if !certificates.iter().any(|known| known == certificate) {
                certificates.push(certificate.to_vec());
            }
        };

        for (_, entry) in store.entries() {
            match entry {
                KeyStoreEntry::PrivateKeyChain(chain) => {
                    key.get_or_insert_with(|| chain.key().as_der().to_vec());

                    for certificate in chain.certs() {
                        add(certificate.as_der(), &mut certificates);
                    }
                }
                KeyStoreEntry::Certificate(certificate) => {
                    add(certificate.as_der(), &mut certificates)
                }
                KeyStoreEntry::Secret(_) => {}
            }
        }

        let key = key.ok_or("The signing certificate needs an RSA private key.")?;
        let private_key = PrivateKey::from_pkcs8_der(&key)
            .map_err(|_| "The signing certificate needs an RSA private key.")?;
        let public_key = private_key.to_public_key();

        let signer = certificates
            .iter()
            .position(|certificate| {
                certificate_parts(certificate)
                    .and_then(|parts| PublicKey::from_public_key_der(parts.public_key).ok())
                    .is_some_and(|candidate| candidate == public_key)
            })
            .ok_or("No certificate in the file matches its private key.")?;

        Ok(Identity { key, certificates, signer })
    }
}

pub struct SignatureDetails {
    pub name: String,
    pub reason: String,
    pub signing_time: OffsetDateTime,
    certify: bool,
}

/// Certification is an opt-in policy of the same signing operation.
pub fn read_signature_details(value: Option<&Value>) -> Result<SignatureDetails, String> {
    let invalid = || "Invalid signature details".to_string();
    let fields = value
        .and_then(Value::as_object)
        .filter(|fields| {
            fields
                .keys()
                .all(|key| matches!(key.as_str(), "name" | "reason" | "signingTime" | "certify"))
        })
        .ok_or_else(invalid)?;
    let certify = match fields.get("certify") {
        None => false,
        Some(value) => value.as_bool().ok_or_else(invalid)?,
    };

    let text = |name: &str| {
        fields
            .get(name)
            .and_then(Value::as_str)
            .filter(|text| {
                !text.trim().is_empty() && text.encode_utf16().count() <= MAXIMUM_TEXT_LENGTH
            })
            .map(str::to_owned)
            .ok_or_else(invalid)
    };

    Ok(SignatureDetails {
        certify,
        name: text("name")?,
        reason: text("reason")?,
        signing_time: fields
            .get("signingTime")
            .and_then(Value::as_str)
            .and_then(dates::parse)
            .ok_or_else(invalid)?,
    })
}

/// Writes `now` as the `signingTime` of a v1 signature object, so the signature records the
/// signer's own clock. A time already in the object must be within `tolerance` of `now`.
pub fn stamp_signing_time(
    signature: &mut Value,
    now: SystemTime,
    tolerance: Duration,
) -> Result<(), String> {
    let fields = signature.as_object_mut().ok_or("Invalid signature details")?;
    let now = OffsetDateTime::from(now);

    if let Some(given) = fields.get("signingTime") {
        let given = given.as_str().and_then(dates::parse).ok_or("Invalid signature details")?;

        if (given - now).unsigned_abs() > tolerance {
            return Err(format!(
                "signingTime must be within {} seconds of the server's clock; omit it to sign \
                 with the server's time",
                tolerance.as_secs()
            ));
        }
    }

    let stamp = now.format(&Rfc3339).map_err(|_| "The signing time could not be written")?;

    fields.insert("signingTime".into(), Value::String(stamp));

    Ok(())
}

/// Signs a PDF using the same signature details as a v1 sign request.
pub fn sign_pdf(bytes: &[u8], details: Option<&Value>, signer: &Signer) -> Result<Vec<u8>, String> {
    sign_document(bytes, &read_signature_details(details)?, signer)
}

/// A PDF text string: plain when ASCII, UTF-16 with a byte order mark otherwise.
fn text_string(text: &str) -> Object {
    if text.is_ascii() {
        return Object::String(text.as_bytes().to_vec(), StringFormat::Literal);
    }

    let mut bytes = vec![0xfe, 0xff];

    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }

    Object::String(bytes, StringFormat::Hexadecimal)
}

fn name(value: &str) -> Object {
    Object::Name(value.as_bytes().to_vec())
}

/// Adds the signature dictionary with its placeholders, its invisible widget and the form entry.
fn add_placeholder(
    document: &mut lopdf::Document,
    details: &SignatureDetails,
    signing: &Signer,
) -> Result<(), String> {
    let broken = || "The PDF could not be prepared for signing".to_string();
    let first_page = document.get_pages().into_values().next().ok_or("Empty PDF")?;
    let catalog_id =
        document.trailer.get(b"Root").and_then(Object::as_reference).map_err(|_| broken())?;
    let catalog = document.get_dictionary(catalog_id).map_err(|_| broken())?;
    if catalog.has(b"Perms") && details.certify {
        return Err(
            "Certification needs a document without an existing permissions dictionary".into()
        );
    }
    if details.certify && crate::pdf_signature::has_signature(document) {
        return Err("Certification must be the first signature".into());
    }
    if let Ok(permissions) = catalog.get(b"Perms")
        && document
            .dereference(permissions)
            .ok()
            .and_then(|(_, value)| value.as_dict().ok())
            .is_some_and(|policy| policy.has(b"DocMDP"))
    {
        return Err("The document already carries a certification signature".into());
    }
    if crate::pdf_signature::protected_by_signature(document) {
        return Err("Signing would invalidate an existing signature".into());
    }
    let signature = signature_placeholder(details, signing);
    let signature_id = document.add_object(signature);
    if details.certify {
        let mut permissions = Dictionary::new();
        permissions.set("DocMDP", signature_id);
        document.get_dictionary_mut(catalog_id).map_err(|_| broken())?.set("Perms", permissions);
    }
    let mut widget = Dictionary::new();

    widget.set("Type", name("Annot"));
    widget.set("Subtype", name("Widget"));
    widget.set("FT", name("Sig"));
    widget.set("Rect", vec![Object::Integer(0); 4]);
    widget.set("V", signature_id);
    widget.set("T", text_string("Signature1"));
    widget.set("F", 4);
    widget.set("P", first_page);

    let widget_id = document.add_object(widget);

    // The page's annotations and the form's fields may be written inline or as separate objects.
    let append =
        |document: &mut lopdf::Document, owner: ObjectId, key: &[u8]| -> Result<(), String> {
            let existing =
                document.get_dictionary(owner).map_err(|_| broken())?.get(key).ok().cloned();

            let mut items = match existing {
                Some(Object::Reference(id)) => document
                    .get_object(id)
                    .ok()
                    .and_then(|object| object.as_array().ok())
                    .cloned()
                    .unwrap_or_default(),
                Some(Object::Array(items)) => items,
                _ => Vec::new(),
            };

            items.push(Object::Reference(widget_id));
            document.get_dictionary_mut(owner).map_err(|_| broken())?.set(key, items);

            Ok(())
        };

    append(document, first_page, b"Annots")?;

    let form =
        document.get_dictionary(catalog_id).map_err(|_| broken())?.get(b"AcroForm").ok().cloned();

    let form_id = match form {
        Some(Object::Reference(id)) => id,
        Some(Object::Dictionary(form)) => document.add_object(form),
        _ => document.add_object(Dictionary::new()),
    };

    document.get_dictionary_mut(catalog_id).map_err(|_| broken())?.set("AcroForm", form_id);
    append(document, form_id, b"Fields")?;
    document.get_dictionary_mut(form_id).map_err(|_| broken())?.set("SigFlags", 3);

    Ok(())
}

fn signature_placeholder(details: &SignatureDetails, signing: &Signer) -> Dictionary {
    let range = Object::Integer(RANGE_PLACEHOLDER);
    let mut signature = Dictionary::new();

    signature.set("Type", name("Sig"));
    signature.set("Filter", name("Adobe.PPKLite"));
    signature.set("SubFilter", name(SUB_FILTER));
    signature.set("ByteRange", vec![Object::Integer(0), range.clone(), range.clone(), range]);
    signature.set("Contents", Object::String(vec![0u8; RESERVED_BYTES], StringFormat::Hexadecimal));
    signature.set("Reason", text_string(&details.reason));
    signature.set(
        "M",
        Object::String(dates::pdf_date(details.signing_time).into_bytes(), StringFormat::Literal),
    );
    signature.set("ContactInfo", text_string(&signing.contact));
    signature.set("Name", text_string(&details.name));
    signature.set("Location", text_string(&signing.location));

    if details.certify {
        let mut parameters = Dictionary::new();
        parameters.set("Type", name("TransformParams"));
        parameters.set("P", 1);
        parameters.set("V", name("1.2"));
        let mut reference = Dictionary::new();
        reference.set("Type", name("SigRef"));
        reference.set("TransformMethod", name("DocMDP"));
        reference.set("TransformParams", parameters);
        signature.set("Reference", vec![Object::Dictionary(reference)]);
    }
    signature
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|position| position + from)
}

fn algorithm(identifier: &str) -> Vec<u8> {
    der::sequence(&[&der::oid(identifier), &der::item(der::NULL, &[])])
}

fn attribute(kind: &str, value: &[u8]) -> Vec<u8> {
    der::sequence(&[&der::oid(kind), &der::item(der::SET, value)])
}

/// DER orders the members of a SET OF by their complete encodings.
fn certificate_set(certificates: &[Vec<u8>]) -> Vec<u8> {
    let mut members: Vec<_> = certificates.iter().map(Vec::as_slice).collect();
    members.sort_unstable();
    der::item(der::CONTEXT_0, &members.concat())
}

/// CMS SignedData over a hash, with attached content for the agreement evidence.
fn cms_signature(
    content_digest: &[u8],
    identity: &Identity,
    content: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    let failed = || "The document could not be signed".to_string();
    let certificate = identity.certificates.get(identity.signer).ok_or_else(failed)?;
    let parts = certificate_parts(certificate).ok_or_else(failed)?;
    let certificate_digest = Sha256::digest(certificate);
    let certificate_hash = der::item(der::OCTET_STRING, &certificate_digest);

    let mut attributes = [
        attribute(OID_CONTENT_TYPE, &der::oid(OID_DATA)),
        attribute(OID_MESSAGE_DIGEST, &der::item(der::OCTET_STRING, content_digest)),
        attribute(
            OID_SIGNING_CERTIFICATE_V2,
            &der::sequence(&[&der::sequence(&[&der::sequence(&[&certificate_hash])])]),
        ),
    ];

    // DER orders the members of a SET by their encoding.
    attributes.sort();

    let attributes = attributes.concat();

    // The signature covers the attributes encoded as a SET, not as the [0] they are stored under.
    let signed_digest = Sha256::digest(der::item(der::SET, &attributes));
    let key = PrivateKey::from_pkcs8_der(&identity.key).map_err(|_| failed())?;
    let signature =
        key.sign(Pkcs1v15Sign::new::<Sha256>(), &signed_digest).map_err(|_| failed())?;
    let version = der::item(der::INTEGER, &[1]);

    let signer_info = der::sequence(&[
        &version,
        &der::sequence(&[parts.issuer, &der::item(der::INTEGER, parts.serial)]),
        &algorithm(OID_SHA256),
        &der::item(der::CONTEXT_0, &attributes),
        &algorithm(OID_RSA_ENCRYPTION),
        &der::item(der::OCTET_STRING, &signature),
    ]);

    let data = der::oid(OID_DATA);
    let encapsulated = match content {
        Some(bytes) => der::sequence(&[
            &data,
            &der::item(der::CONTEXT_0, &der::item(der::OCTET_STRING, bytes)),
        ]),
        None => der::sequence(&[&data]),
    };
    let signed_data = der::sequence(&[
        &version,
        &der::item(der::SET, &algorithm(OID_SHA256)),
        &encapsulated,
        &certificate_set(&identity.certificates),
        &der::item(der::SET, &signer_info),
    ]);

    Ok(der::sequence(&[&der::oid(OID_SIGNED_DATA), &der::item(der::CONTEXT_0, &signed_data)]))
}

pub(crate) fn sign_evidence(bytes: &[u8], signer: &Signer) -> Result<Vec<u8>, String> {
    cms_signature(&Sha256::digest(bytes), &signer.identity, Some(bytes))
}

/// The serialized placeholders must identify exactly one location in the document.
fn unique_offset(bytes: &[u8], marker: &[u8]) -> Option<usize> {
    let start = find(bytes, marker, 0)?;
    find(bytes, marker, start + 1).is_none().then_some(start)
}

/// Adds the signature dictionary, then signs the bytes around its placeholder.
pub fn sign_document(
    pdf: &[u8],
    details: &SignatureDetails,
    signing: &Signer,
) -> Result<Vec<u8>, String> {
    sign_loaded(load(pdf)?, pdf.len(), details, signing)
}

pub(crate) fn sign_loaded(
    mut document: lopdf::Document,
    input_size: usize,
    details: &SignatureDetails,
    signing: &Signer,
) -> Result<Vec<u8>, String> {
    let failed = || "The document could not be signed".to_string();
    add_placeholder(&mut document, details, signing)?;

    let mut bytes = Vec::with_capacity(input_size + RESERVED_BYTES * 2 + 4096);

    document.save_to(&mut bytes).map_err(|_| failed())?;
    seal_revision(&mut bytes, 0, signing)?;
    Ok(bytes)
}

fn seal_revision(bytes: &mut [u8], start: usize, signing: &Signer) -> Result<(), String> {
    let failed = || "The document could not be signed".to_string();
    // Only this revision's serialized placeholders can match.
    let mut placeholder = vec![b'0'; RESERVED_BYTES * 2 + 2];

    placeholder[0] = b'<';
    placeholder[RESERVED_BYTES * 2 + 1] = b'>';

    let contents_start = start + unique_offset(&bytes[start..], &placeholder).ok_or_else(failed)?;
    let contents_end = contents_start + placeholder.len();
    let range_marker = format!("{RANGE_PLACEHOLDER} {RANGE_PLACEHOLDER} {RANGE_PLACEHOLDER}");
    let range_start =
        start + unique_offset(&bytes[start..], range_marker.as_bytes()).ok_or_else(failed)?;
    let range = format!("{} {} {}", contents_start, contents_end, bytes.len() - contents_end);

    if range.len() > range_marker.len() {
        return Err(failed());
    }

    // The real offsets take the place of the placeholder numbers, padded to the same width.
    let padded = format!("{range:<width$}", width = range_marker.len());

    bytes[range_start..range_start + range_marker.len()].copy_from_slice(padded.as_bytes());

    let digest = Sha256::new()
        .chain_update(&bytes[..contents_start])
        .chain_update(&bytes[contents_end..])
        .finalize();
    let signature = cms_signature(&digest, &signing.identity, None)?;

    if signature.len() > RESERVED_BYTES {
        return Err("The signature does not fit its reserved space".into());
    }

    const HEX: &[u8; 16] = b"0123456789abcdef";

    for (index, byte) in signature.iter().enumerate() {
        let position = contents_start + 1 + index * 2;

        bytes[position] = HEX[usize::from(byte >> 4)];
        bytes[position + 1] = HEX[usize::from(byte & 0x0f)];
    }

    Ok(())
}

/// In-memory sequence of approvals over fields declared before the first signature.
///
/// Every approval is an incremental revision. This type owns the unsigned source and
/// exposes only immutable bytes, so an external revision cannot enter the sequence.
pub struct ApprovalChain {
    bytes: Vec<u8>,
    limits: Limits,
    count: u8,
}

impl ApprovalChain {
    /// Starts a sequence from one unsigned, unrecovered revision.
    pub fn new(pdf: Vec<u8>, limits: Limits) -> Result<Self, String> {
        if pdf.len() > limits.maximum_response_bytes.min(32 * 1024 * 1024) {
            return Err("Approval PDF byte budget exceeded".into());
        }
        let document = load(&pdf)?;
        if document.xref_recovery.is_some()
            || document.revision_count() != 1
            || crate::pdf_signature::protected_by_signature(&document)
        {
            return Err("Sequential approval needs an unsigned PDF with one revision".into());
        }
        if document.get_pages().len() > limits.maximum_pages {
            return Err("Approval PDF page budget exceeded".into());
        }
        Ok(Self { bytes: pdf, limits, count: 0 })
    }

    /// The current revision, including all earlier bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Consumes the sequence and returns the complete PDF with every revision.
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Fills an existing unsigned approval widget. A refusal leaves the current revision intact.
    pub fn approve(&mut self, field: &str, details: &Value, signer: &Signer) -> Result<(), String> {
        if self.count == 8 {
            return Err("Approval signature budget exceeded".into());
        }
        let details = read_signature_details(Some(details))?;
        if details.certify {
            return Err("Sequential approvals do not certify the document".into());
        }
        let document = load(&self.bytes)?;
        let (form, field, mut widget) = approval_widget(&document, field)?;
        let update_form = if self.count == 0 {
            let mut updated =
                document.get_dictionary(form).map_err(|_| "Invalid approval form")?.clone();
            let flags = updated.get(b"SigFlags").and_then(Object::as_i64).unwrap_or(0);
            updated.set("SigFlags", flags | 3);
            Some(updated)
        } else {
            None
        };
        let start = self.bytes.len();
        let mut incremental = IncrementalDocument::create_from(self.bytes.clone(), document);
        let signature =
            incremental.new_document.add_object(signature_placeholder(&details, signer));
        widget.set("V", signature);
        incremental.new_document.set_object(field, widget);
        if let Some(updated) = update_form {
            incremental.new_document.set_object(form, updated);
        }
        let mut next = Vec::with_capacity(start + RESERVED_BYTES * 2 + 4096);
        incremental.save_to(&mut next).map_err(|_| "Could not write the approval revision")?;
        if next.len() > self.limits.maximum_response_bytes.min(32 * 1024 * 1024) {
            return Err("Approval PDF byte budget exceeded".into());
        }
        if !next.starts_with(&self.bytes) {
            return Err("Could not preserve previous PDF revisions".into());
        }
        seal_revision(&mut next, start, signer)?;
        self.bytes = next;
        self.count += 1;
        Ok(())
    }
}

fn approval_widget(
    document: &lopdf::Document,
    name: &str,
) -> Result<(ObjectId, ObjectId, Dictionary), String> {
    const INVALID: &str = "An approval needs a unique, unlocked, empty signature field";
    let form_id = document
        .catalog()
        .and_then(|catalog| catalog.get(b"AcroForm"))
        .and_then(Object::as_reference)
        .map_err(|_| INVALID)?;
    let form = document.get_dictionary(form_id).map_err(|_| INVALID)?;
    if form.has(b"XFA") {
        return Err(INVALID.into());
    }
    let fields =
        form.get_deref(b"Fields", document).and_then(Object::as_array).map_err(|_| INVALID)?;
    let mut found = None;
    for field in fields {
        let id = field.as_reference().map_err(|_| INVALID)?;
        let field = document.get_dictionary(id).map_err(|_| INVALID)?;
        let Ok(label) = field.get(b"T").and_then(lopdf::decode_text_string) else { continue };
        if label != name {
            continue;
        }
        if found.is_some()
            || !field.get(b"FT").and_then(Object::as_name).is_ok_and(|kind| kind == b"Sig")
            || !field.get(b"Subtype").and_then(Object::as_name).is_ok_and(|kind| kind == b"Widget")
            || field.get(b"V").is_ok_and(|value| !matches!(value, Object::Null))
            || field.get(b"Ff").and_then(Object::as_i64).is_ok_and(|flags| flags & 1 != 0)
            || [b"Lock".as_slice(), b"SV", b"Kids", b"Parent", b"AA", b"A"]
                .iter()
                .any(|key| field.has(key))
        {
            return Err(INVALID.into());
        }
        let page = field.get(b"P").and_then(Object::as_reference).map_err(|_| INVALID)?;
        if !document.get_pages().into_values().any(|id| id == page) {
            return Err(INVALID.into());
        }
        let annotations = document
            .get_dictionary(page)
            .and_then(|page| page.get_deref(b"Annots", document))
            .and_then(Object::as_array)
            .map_err(|_| INVALID)?;
        if !annotations.contains(&Object::Reference(id)) {
            return Err(INVALID.into());
        }
        found = Some((form_id, id, field.clone()));
    }
    found.ok_or_else(|| INVALID.to_owned())
}

#[cfg(test)]
mod tests {
    use p12_keystore::{
        Certificate, KeyStore, KeyStoreEntry, LocalKeyId, PrivateKey as StoredKey, PrivateKeyChain,
    };
    use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey};
    use rsa::{Pkcs1v15Sign, PrivateKey};
    use serde_json::json;
    use sha2::{Digest, Sha256};

    use super::Signer;
    use super::{Identity, RESERVED_BYTES, find, read_signature_details, sign_document};
    use crate::der;
    use crate::flow::draw_flow;
    use crate::limits::Limits;

    const LIMITS: Limits = Limits {
        maximum_pages: 8,
        maximum_pixels: 2_000_000,
        maximum_nodes: 1_000,
        maximum_response_bytes: 1 << 24,
    };
    const PASSPHRASE: &str = "test-passphrase";

    /// A throwaway key with a self-signed certificate, packed as PKCS#12.
    fn archive() -> (PrivateKey, Vec<u8>) {
        let key = PrivateKey::new(&mut getrandom::SysRng, 2048).expect("a key");
        let name = der::sequence(&[&der::item(
            der::SET,
            &der::sequence(&[&der::oid("2.5.4.3"), &der::item(0x0c, b"Pressjet Test Signer")]),
        )]);
        let algorithm =
            der::sequence(&[&der::oid("1.2.840.113549.1.1.11"), &der::item(der::NULL, &[])]);
        let validity = der::sequence(&[
            &der::item(0x17, b"250101000000Z"),
            &der::item(0x17, b"450101000000Z"),
        ]);
        let public_key = key.to_public_key().to_public_key_der().expect("a public key");

        let body = der::sequence(&[
            &der::item(der::CONTEXT_0, &der::item(der::INTEGER, &[2])),
            &der::item(der::INTEGER, &[0x01, 0x23, 0x45]),
            &algorithm,
            &name,
            &validity,
            &name,
            public_key.as_bytes(),
        ]);

        let signature =
            key.sign(Pkcs1v15Sign::new::<Sha256>(), &Sha256::digest(&body)).expect("a signature");
        let certificate = der::sequence(&[
            &body,
            &algorithm,
            &der::item(0x03, &[&[0u8][..], &signature].concat()),
        ]);
        let stored_key = StoredKey::from_der(key.to_pkcs8_der().expect("a private key").as_bytes())
            .expect("a stored key");
        let chain = PrivateKeyChain::new(
            LocalKeyId(vec![1]),
            stored_key,
            [Certificate::from_der(&certificate).expect("a certificate")],
        );
        let mut store = KeyStore::new();

        store.add_entry("signer", KeyStoreEntry::PrivateKeyChain(chain));

        (key, store.writer(PASSPHRASE).write().expect("an archive"))
    }

    fn document() -> Vec<u8> {
        let flow = json!({ "page": { "width": 200, "height": 300, "margin": 20 }, "defaults": { "size": 12, "gap": 18 }, "commands": [{ "type": "text", "text": "Signed" }] });

        draw_flow(Some(&flow), None, &LIMITS).expect("a drawn PDF")
    }

    fn numbers_after(bytes: &[u8], marker: &[u8]) -> Vec<usize> {
        let start = find(bytes, marker, 0).expect("the marker") + marker.len();
        let end = find(bytes, b"]", start).expect("the end of the array");

        String::from_utf8_lossy(&bytes[start..end])
            .split_whitespace()
            .filter_map(|number| number.parse().ok())
            .collect()
    }

    /// The items of a DER sequence or set.
    fn items(mut content: &[u8]) -> Vec<der::Item<'_>> {
        let mut found = Vec::new();

        while let Some((item, rest)) = der::read(content) {
            found.push(item);
            content = rest;
        }

        found
    }

    #[test]
    fn signs_every_byte_outside_the_placeholder_with_a_verifiable_signature() {
        let (key, archive) = archive();
        let identity = Identity::from_pkcs12(&archive, PASSPHRASE).expect("an identity");

        assert!(Identity::from_pkcs12(&archive, "wrong").is_err());
        assert!(Identity::from_pkcs12(b"not an archive", PASSPHRASE).is_err());

        let signing = Signer {
            identity,
            location: "Houston, TX".into(),
            contact: "qa@example.invalid".into(),
        };
        let details = read_signature_details(Some(&json!({ "name": "José García", "reason": "Delivery confirmed", "signingTime": "2026-11-03T12:00:00.000Z" }))).expect("details");
        let signed = sign_document(&document(), &details, &signing).expect("a signed PDF");
        assert_eq!(
            sign_document(&signed, &details, &signing).unwrap_err(),
            "Signing would invalidate an existing signature"
        );
        let unsigned = document();
        for inputs in [
            &[signed.clone()][..],
            &[signed.clone(), unsigned.clone()],
            &[unsigned, signed.clone()],
        ] {
            assert_eq!(
                crate::merge::merge_documents(
                    inputs,
                    &crate::Limits { maximum_pages: 8, ..crate::Limits::default() }
                )
                .unwrap_err(),
                "Merging requires unsigned PDFs"
            );
        }
        let range = numbers_after(&signed, b"/ByteRange[");

        assert_eq!(range.len(), 4);
        assert_eq!((range[0], range[2] + range[3]), (0, signed.len()));
        assert_eq!(range[2] - range[1], RESERVED_BYTES * 2 + 2);
        assert_eq!((signed[range[1]], signed[range[2] - 1]), (b'<', b'>'));
        assert!(find(&signed, b"/SubFilter/ETSI.CAdES.detached", 0).is_some());
        assert!(find(&signed, b"D:20261103120000Z", 0).is_some());
        assert!(lopdf::Document::load_mem(&signed).is_ok());

        let hex = &signed[range[1] + 1..range[2] - 1];
        let cms: Vec<u8> = hex
            .chunks(2)
            .map(|pair| {
                u8::from_str_radix(std::str::from_utf8(pair).expect("hex"), 16).expect("hex")
            })
            .collect();
        let (content_info, _) = der::read(&cms).expect("content info");
        let wrapper = &items(content_info.content)[1];
        let signed_data = items(items(wrapper.content)[0].content);
        let signer_info = items(items(signed_data[4].content)[0].content);
        let attributes = &signer_info[3];
        let digest = Sha256::new()
            .chain_update(&signed[..range[1]])
            .chain_update(&signed[range[2]..])
            .finalize();

        // The message digest attribute is the digest of the signed bytes.
        assert!(find(attributes.content, &digest, 0).is_some());
        assert_eq!(items(attributes.content).len(), 3);
        assert_eq!(items(signed_data[3].content).len(), 1);

        let signed_attributes = Sha256::digest(der::item(der::SET, attributes.content));
        let verified = key.to_public_key().verify(
            Pkcs1v15Sign::new::<Sha256>(),
            &signed_attributes,
            signer_info[5].content,
        );

        assert!(verified.is_ok());
    }

    #[test]
    fn two_approval_revisions_keep_both_signed_byte_ranges() {
        let (_, archive) = archive();
        let signing = Signer {
            identity: Identity::from_pkcs12(&archive, PASSPHRASE).unwrap(),
            location: String::new(),
            contact: String::new(),
        };
        let widget = |name: &str| {
            json!({
                "type":"field","properties":{"kind":"signature","name":name,"label":name,
                "style":{"width":100,"height":24}},"children":[]
            })
        };
        let layout = json!({"type":"document","properties":{},"children":[
            {"type":"page","properties":{},"children":[widget("One"), widget("Two")]}
        ]});
        let unsigned = crate::generate(Some(&layout), None, &LIMITS).unwrap();
        let mut chain = super::ApprovalChain::new(unsigned.clone(), LIMITS).unwrap();
        let details = json!({"name":"Approval","reason":"Approve fixture","signingTime":"2026-11-03T12:00:00Z"});
        chain.approve("One", &details, &signing).unwrap();
        let first = chain.as_bytes().to_vec();
        assert!(first.starts_with(&unsigned));
        assert!(chain.approve("One", &details, &signing).is_err());
        assert_eq!(chain.as_bytes(), first);
        chain.approve("Two", &details, &signing).unwrap();
        assert!(chain.as_bytes().starts_with(&first));
        let output = chain.into_bytes();
        assert_eq!(lopdf::Document::load_mem(&output).unwrap().revision_count(), 3);
        assert!(super::ApprovalChain::new(output.clone(), LIMITS).is_err());
        assert!(crate::merge::merge_pdf_slices(&[&output], &LIMITS).is_err());
    }

    #[test]
    fn certificate_set_is_independent_of_chain_order() {
        let a = vec![0x30, 0x01, 0x01];
        let b = vec![0x30, 0x01, 0x02];
        assert_eq!(super::certificate_set(&[b, a]), [0xa0, 6, 0x30, 1, 1, 0x30, 1, 2]);
    }

    #[test]
    fn placeholder_offsets_must_be_unambiguous() {
        assert_eq!(super::unique_offset(b"before marker after", b"marker"), Some(7));
        assert_eq!(super::unique_offset(b"twice twice", b"twice"), None);
        assert_eq!(super::unique_offset(b"absent", b"marker"), None);
    }

    #[test]
    fn certification_marks_the_catalog_and_rejects_an_existing_signature() {
        let (_, archive) = archive();
        let signer = super::Signer {
            identity: Identity::from_pkcs12(&archive, PASSPHRASE).expect("identity"),
            location: String::new(),
            contact: String::new(),
        };
        let details = read_signature_details(Some(&json!({
            "name": "Test signer", "reason": "Final", "signingTime": "2026-11-03T12:00:00Z",
            "certify": true
        })))
        .unwrap();
        let certified = sign_document(&document(), &details, &signer).unwrap();
        let parsed = lopdf::Document::load_mem(&certified).unwrap();
        let permissions = parsed.catalog().unwrap().get(b"Perms").unwrap().as_dict().unwrap();
        let reference = permissions.get(b"DocMDP").unwrap().as_reference().unwrap();
        let signed = parsed.get_dictionary(reference).unwrap();
        let entry = signed.get(b"Reference").unwrap().as_array().unwrap()[0].as_dict().unwrap();
        assert_eq!(entry.get(b"TransformMethod").unwrap().as_name().unwrap(), b"DocMDP");
        assert_eq!(
            entry
                .get(b"TransformParams")
                .unwrap()
                .as_dict()
                .unwrap()
                .get(b"P")
                .unwrap()
                .as_i64()
                .unwrap(),
            1
        );
        assert!(sign_document(&certified, &details, &signer).is_err());
    }

    #[test]
    fn accepts_only_a_name_a_reason_and_a_time() {
        let read = |value: serde_json::Value| read_signature_details(Some(&value)).is_ok();

        assert!(read(json!({ "name": "A", "reason": "B", "signingTime": "2026-11-03T12:00:00Z" })));
        assert!(!read(
            json!({ "name": "A", "reason": "B", "signingTime": "2026-11-03T12:00:00Z", "extra": 1 })
        ));
        assert!(!read(
            json!({ "name": " ", "reason": "B", "signingTime": "2026-11-03T12:00:00Z" })
        ));
        assert!(!read(
            json!({ "name": "A".repeat(301), "reason": "B", "signingTime": "2026-11-03T12:00:00Z" })
        ));
        assert!(!read(json!({ "name": "A", "reason": "B", "signingTime": "yesterday" })));
        assert!(!read(json!({ "name": "A", "reason": "B" })));
    }

    #[test]
    fn a_stamped_signature_carries_the_given_clock() {
        use std::time::{Duration, SystemTime};

        // 2026-12-01T12:00:00Z
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_796_126_400);
        let tolerance = Duration::from_secs(300);
        let stamp = |mut signature: serde_json::Value| {
            super::stamp_signing_time(&mut signature, now, tolerance).map(|()| signature)
        };
        let moment = |signature: &serde_json::Value| {
            read_signature_details(Some(signature)).expect("details").signing_time
        };

        // Absent or near: the given clock is written.
        for signature in [
            json!({ "name": "A", "reason": "B" }),
            json!({ "name": "A", "reason": "B", "signingTime": "2026-12-01T11:55:00Z" }),
            json!({ "name": "A", "reason": "B", "signingTime": "2026-12-01T13:05:00+01:00" }),
        ] {
            let stamped = stamp(signature).expect("stamped");

            assert_eq!(moment(&stamped), time::OffsetDateTime::from(now));
        }

        // Farther than the tolerance, or not a time at all: refused.
        for signature in [
            json!({ "name": "A", "reason": "B", "signingTime": "2026-12-01T11:54:59Z" }),
            json!({ "name": "A", "reason": "B", "signingTime": "2026-12-01T12:05:01Z" }),
            json!({ "name": "A", "reason": "B", "signingTime": "2020-01-01" }),
            json!({ "name": "A", "reason": "B", "signingTime": "yesterday" }),
            json!({ "name": "A", "reason": "B", "signingTime": 1 }),
            json!("not an object"),
        ] {
            assert!(stamp(signature).is_err());
        }
    }
}
