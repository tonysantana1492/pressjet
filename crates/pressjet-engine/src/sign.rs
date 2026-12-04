//! Signing for the engine's operations, built on `pressjet-pades`.
//!
//! - [`sign_pdf`], the `/v1/sign` operation: a PAdES signature in an incremental revision, so a
//!   PDF can carry any number of signatures. It may be visible, certify the document (DocMDP),
//!   lock fields (FieldMDP), and reserve room for the time-stamp that raises it to B-T and above
//!   (added afterwards, without the key, by the server).
//! - [`sign_document`]: the envelope's final certification, whose exact structure
//!   `strip_pressjet_certification` recognises when an agreement is voided. Only its CMS comes
//!   from `pressjet-pades`.
//! - [`ApprovalChain`]: approvals into signature fields declared before the first signature.
//!
//! Every CMS is SignedData with signing-certificate-v2 and CMSAlgorithmProtection, built with the
//! RustCrypto ASN.1 crates, and every signature is verified against its certificate before it is
//! embedded.

use std::time::{Duration, SystemTime};

use lopdf::{Dictionary, Object, ObjectId, StringFormat};
use p12_keystore::{KeyStore, KeyStoreEntry, Pkcs12ImportPolicy};
use pressjet_pades::algorithm::{
    AlgorithmPolicy, DigestAlgorithm, SignatureAlgorithm, SignatureScheme,
};
use pressjet_pades::cms::{sign_attached, sign_detached};
use pressjet_pades::key::PublicKey;
use pressjet_pades::{
    Appearance, DocMdpPermission, FieldLock, Level, SignatureOptions, SigningProvider, SoftwareKey,
    VisibleSignature, prepare_signature,
};
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use x509_cert::Certificate;
use x509_cert::der::Decode;

use crate::dates;
use crate::{Limits, merge::load};

pub(crate) const SUB_FILTER: &str = "ETSI.CAdES.detached";
/// Bytes reserved for the envelope's CMS: a 4096-bit key with a three-certificate chain fits.
const RESERVED_BYTES: usize = 16_384;
const MAXIMUM_TEXT_LENGTH: usize = 300;
/// A byte range entry is written this wide, then overwritten with the real offset.
const RANGE_PLACEHOLDER: i64 = 9_999_999_999;

/// The signing key and the certificates that travel in the signature, all as DER.
///
/// `key` is secret: a caller that holds an `Identity` should overwrite `key` (for example with
/// `zeroize`) once it no longer signs. The type has no `Drop` because its fields are public.
pub struct Identity {
    /// The private key as PKCS#8 (RSA, or ECDSA on P-256, P-384 or P-521).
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

impl Identity {
    /// Reads the key and its certificate; the rest of the chain travels in the signature. Keys
    /// the default algorithm policy refuses, such as RSA below 2048 bits, are refused here.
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
        let key = key.ok_or("The signing certificate needs an RSA or EC private key.")?;
        let mut identity = Identity { key, certificates, signer: 0 };
        identity.signer = (0..identity.certificates.len())
            .find(|index| {
                identity.signer = *index;
                identity.provider().is_ok()
            })
            .ok_or("No certificate in the file matches its private key.")?;
        let provider = identity.provider()?;
        let kind = PublicKey::from_spki(
            provider.certificate().tbs_certificate().subject_public_key_info(),
        )
        .map_err(|error| error.to_string())?
        .kind();
        AlgorithmPolicy::default()
            .check(provider.algorithm(), kind)
            .map_err(|error| format!("The signing certificate is refused: {error}"))?;
        Ok(identity)
    }

    /// A signing provider over this identity.
    pub fn provider(&self) -> Result<SoftwareKey, String> {
        let unreadable = || "The signing certificate could not be read.".to_string();
        let certificates = self
            .certificates
            .iter()
            .map(|der| Certificate::from_der(der).map_err(|_| unreadable()))
            .collect::<Result<Vec<_>, _>>()?;
        let certificate = certificates.get(self.signer).cloned().ok_or_else(unreadable)?;
        let chain = certificates
            .into_iter()
            .enumerate()
            .filter(|(index, _)| *index != self.signer)
            .map(|(_, certificate)| certificate)
            .collect();
        SoftwareKey::from_pkcs8(&self.key, certificate, chain)
            .map_err(|_| "No certificate in the file matches its private key.".to_string())
    }
}

pub struct SignatureDetails {
    pub name: String,
    pub reason: String,
    pub signing_time: OffsetDateTime,
    certify: bool,
}

fn text(fields: &serde_json::Map<String, Value>, name: &str) -> Result<String, String> {
    fields
        .get(name)
        .and_then(Value::as_str)
        .filter(|text| {
            !text.trim().is_empty() && text.encode_utf16().count() <= MAXIMUM_TEXT_LENGTH
        })
        .map(str::to_owned)
        .ok_or_else(|| "Invalid signature details".to_string())
}

/// The envelope's certification details: a name, a reason, a time and `certify`.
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
    Ok(SignatureDetails {
        certify,
        name: text(fields, "name")?,
        reason: text(fields, "reason")?,
        signing_time: fields
            .get("signingTime")
            .and_then(Value::as_str)
            .and_then(dates::parse)
            .ok_or_else(invalid)?,
    })
}

/// What `/v1/sign` was asked for, beyond the descriptive details.
pub struct SignRequest {
    pub options: SignatureOptions,
    /// The PAdES level the caller wants. The engine signs at B-B with room for a time-stamp;
    /// the server, which may reach the time-stamp authority, raises it.
    pub level: Level,
    pub digest: Option<DigestAlgorithm>,
    pub rsa_pss: bool,
}

const SIGN_KEYS: [&str; 11] = [
    "name",
    "reason",
    "signingTime",
    "certify",
    "level",
    "field",
    "visible",
    "lock",
    "digest",
    "rsaPadding",
    "location",
];

fn read_visible(
    visible: &Value,
    fields: &serde_json::Map<String, Value>,
    signing_time: OffsetDateTime,
) -> Result<VisibleSignature, String> {
    let invalid = |what: &str| format!("Invalid signature details: {what}");
    let visible = visible.as_object().ok_or_else(|| invalid("visible"))?;
    if let Some(unknown) =
        visible.keys().find(|key| !matches!(key.as_str(), "page" | "rect" | "lines"))
    {
        return Err(invalid(&format!("unknown field visible.{unknown}")));
    }
    let page = visible
        .get("page")
        .and_then(Value::as_u64)
        .filter(|page| *page >= 1)
        .ok_or_else(|| invalid("visible.page"))?;
    let rect: Vec<f64> = visible
        .get("rect")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_f64).collect())
        .filter(|items: &Vec<f64>| items.len() == 4)
        .ok_or_else(|| invalid("visible.rect must be [left, bottom, right, top]"))?;
    let lines = match visible.get("lines") {
        None => vec![
            format!("Digitally signed by {}", text(fields, "name")?),
            format!("Date: {}", signing_time.format(&Rfc3339).unwrap_or_default()),
        ],
        Some(lines) => lines
            .as_array()
            .filter(|lines| lines.len() <= 12)
            .and_then(|lines| {
                lines
                    .iter()
                    .map(|line| line.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
            })
            .filter(|lines| lines.iter().all(|line| line.chars().count() <= 200))
            .ok_or_else(|| invalid("visible.lines"))?,
    };
    Ok(VisibleSignature {
        page: usize::try_from(page).unwrap_or(usize::MAX),
        rect: [rect[0], rect[1], rect[2], rect[3]],
        appearance: Appearance::Text(lines),
    })
}

fn read_lock(lock: &Value) -> Result<FieldLock, String> {
    let invalid = |what: &str| format!("Invalid signature details: {what}");
    let action =
        lock.get("action").and_then(Value::as_str).ok_or_else(|| invalid("lock.action"))?;
    let names = || -> Result<Vec<String>, String> {
        lock.get("fields")
            .and_then(Value::as_array)
            .filter(|names| names.len() <= 256)
            .and_then(|names| names.iter().map(|name| name.as_str().map(str::to_owned)).collect())
            .ok_or_else(|| invalid("lock.fields"))
    };
    match action {
        "all" => Ok(FieldLock::All),
        "include" => Ok(FieldLock::Include(names()?)),
        "exclude" => Ok(FieldLock::Exclude(names()?)),
        _ => Err(invalid("lock.action must be all, include or exclude")),
    }
}

/// Reads the `signature` object of a `/v1/sign` request.
pub fn read_sign_request(value: Option<&Value>) -> Result<SignRequest, String> {
    let invalid = |what: &str| format!("Invalid signature details: {what}");
    let fields = value.and_then(Value::as_object).ok_or_else(|| invalid("expected an object"))?;
    if let Some(unknown) = fields.keys().find(|key| !SIGN_KEYS.contains(&key.as_str())) {
        return Err(invalid(&format!("unknown field {unknown}")));
    }
    let signing_time = fields
        .get("signingTime")
        .and_then(Value::as_str)
        .and_then(dates::parse)
        .ok_or_else(|| invalid("signingTime"))?;
    let certify = match fields.get("certify") {
        None | Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) => Some(DocMdpPermission::NoChanges),
        Some(value) => Some(
            value
                .as_i64()
                .and_then(DocMdpPermission::from_level)
                .ok_or_else(|| invalid("certify must be true, 1, 2 or 3"))?,
        ),
    };
    let level = match fields.get("level") {
        None => Level::BB,
        Some(value) => value
            .as_str()
            .and_then(Level::parse)
            .ok_or_else(|| invalid("level must be B-B, B-T, B-LT or B-LTA"))?,
    };
    let visible = fields
        .get("visible")
        .map(|visible| read_visible(visible, fields, signing_time))
        .transpose()?;
    let lock = fields.get("lock").map(read_lock).transpose()?;
    let digest = match fields.get("digest") {
        None => None,
        Some(value) => Some(match value.as_str() {
            Some("SHA-256") => DigestAlgorithm::Sha256,
            Some("SHA-384") => DigestAlgorithm::Sha384,
            Some("SHA-512") => DigestAlgorithm::Sha512,
            _ => return Err(invalid("digest must be SHA-256, SHA-384 or SHA-512")),
        }),
    };
    let rsa_pss = match fields.get("rsaPadding") {
        None => false,
        Some(value) => match value.as_str() {
            Some("pkcs1") => false,
            Some("pss") => true,
            _ => return Err(invalid("rsaPadding must be pkcs1 or pss")),
        },
    };
    let field = fields
        .get("field")
        .map(|name| name.as_str().map(str::to_owned).ok_or_else(|| invalid("field")))
        .transpose()?;
    let location = fields.get("location").map(|_| text(fields, "location")).transpose()?;
    Ok(SignRequest {
        options: SignatureOptions {
            field,
            name: Some(text(fields, "name")?),
            reason: Some(text(fields, "reason")?),
            location,
            contact_info: None,
            signing_time: Some(SystemTime::from(signing_time)),
            visible,
            certify,
            lock,
        },
        level,
        digest,
        rsa_pss,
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

fn provider_for(
    signer: &Signer,
    digest: Option<DigestAlgorithm>,
    rsa_pss: bool,
) -> Result<SoftwareKey, String> {
    let key = signer.identity.provider()?;
    let current = key.algorithm();
    if digest.is_none() && !rsa_pss {
        return Ok(key);
    }
    let scheme = match (current.scheme, rsa_pss) {
        (SignatureScheme::Ecdsa, true) => return Err("rsaPadding applies to RSA keys only".into()),
        (SignatureScheme::Ecdsa, false) => SignatureScheme::Ecdsa,
        (_, true) => SignatureScheme::RsaPss,
        (scheme, false) => scheme,
    };
    key.with_algorithm(SignatureAlgorithm::new(scheme, digest.unwrap_or(current.digest)))
        .map_err(|error| error.to_string())
}

/// Signs a PDF for `/v1/sign`. The result is a B-B signature in an incremental revision; for
/// B-T and above it has room for the signature time-stamp the caller adds with
/// `pressjet_pades::extend`.
pub fn sign_pdf(bytes: &[u8], details: Option<&Value>, signer: &Signer) -> Result<Vec<u8>, String> {
    let request = read_sign_request(details)?;
    let document = load(bytes)?;
    let mut options = request.options;
    if options.location.is_none() && !signer.location.is_empty() {
        options.location = Some(signer.location.clone());
    }
    if !signer.contact.is_empty() {
        options.contact_info = Some(signer.contact.clone());
    }
    // A damaged but unsigned file is rewritten first, so the revision is appended to a file every
    // reader parses the same way. A signed file is never rewritten.
    let normalized;
    let input = if document.xref_recovery.is_some()
        && !crate::pdf_signature::protected_by_signature(&document)
    {
        let mut document = document;
        let mut rewritten = Vec::with_capacity(bytes.len());
        document
            .save_to(&mut rewritten)
            .map_err(|_| "The PDF could not be prepared for signing")?;
        normalized = rewritten;
        &normalized
    } else {
        bytes
    };
    let provider = provider_for(signer, request.digest, request.rsa_pss)?;
    let tokens = usize::from(request.level >= Level::BT);
    pressjet_pades::sign::sign_reserving(
        input,
        &options,
        &provider,
        tokens,
        &AlgorithmPolicy::default(),
    )
    .map_err(|error| error.to_string())
}

/// The level a `/v1/sign` request asks for, for the server to finish after the worker signed.
pub fn requested_level(details: Option<&Value>) -> Level {
    details
        .and_then(|details| details.get("level"))
        .and_then(Value::as_str)
        .and_then(Level::parse)
        .unwrap_or(Level::BB)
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

/// Signs `bytes` as an attached CMS, as the agreement evidence uses.
pub(crate) fn sign_evidence(bytes: &[u8], signer: &Signer) -> Result<Vec<u8>, String> {
    let provider = signer.identity.provider()?;
    sign_attached(bytes, &provider, &AlgorithmPolicy::default())
        .map_err(|_| "The evidence could not be signed".into())
}

/// The serialized placeholders must identify exactly one location in the document.
fn unique_offset(bytes: &[u8], marker: &[u8]) -> Option<usize> {
    let start = find(bytes, marker, 0)?;
    find(bytes, marker, start + 1).is_none().then_some(start)
}

/// The envelope's certification: a single-revision PDF with one invisible certification
/// signature, in the shape `strip_pressjet_certification` removes.
pub fn sign_document(
    pdf: &[u8],
    details: &SignatureDetails,
    signing: &Signer,
) -> Result<Vec<u8>, String> {
    let failed = || "The document could not be signed".to_string();
    let mut document = load(pdf)?;
    add_placeholder(&mut document, details, signing)?;
    let mut bytes = Vec::with_capacity(pdf.len() + RESERVED_BYTES * 2 + 4096);
    document.save_to(&mut bytes).map_err(|_| failed())?;

    let mut placeholder = vec![b'0'; RESERVED_BYTES * 2 + 2];
    placeholder[0] = b'<';
    placeholder[RESERVED_BYTES * 2 + 1] = b'>';
    let contents_start = unique_offset(&bytes, &placeholder).ok_or_else(failed)?;
    let contents_end = contents_start + placeholder.len();
    let range_marker = format!("{RANGE_PLACEHOLDER} {RANGE_PLACEHOLDER} {RANGE_PLACEHOLDER}");
    let range_start = unique_offset(&bytes, range_marker.as_bytes()).ok_or_else(failed)?;
    let range = format!("{} {} {}", contents_start, contents_end, bytes.len() - contents_end);
    if range.len() > range_marker.len() {
        return Err(failed());
    }
    let padded = format!("{range:<width$}", width = range_marker.len());
    bytes[range_start..range_start + range_marker.len()].copy_from_slice(padded.as_bytes());

    let provider = signing.identity.provider()?;
    let digest = {
        let mut hasher = provider.algorithm().digest.hasher();
        hasher.update(&bytes[..contents_start]);
        hasher.update(&bytes[contents_end..]);
        hasher.finish()
    };
    let signature =
        sign_detached(&digest, &provider, &AlgorithmPolicy::default()).map_err(|_| failed())?;
    if signature.len() > RESERVED_BYTES {
        return Err("The signature does not fit its reserved space".into());
    }
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (index, byte) in signature.iter().enumerate() {
        let position = contents_start + 1 + index * 2;
        bytes[position] = HEX[usize::from(byte >> 4)];
        bytes[position + 1] = HEX[usize::from(byte & 0x0f)];
    }
    Ok(bytes)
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
        approval_widget(&document, field)?;
        let options = SignatureOptions {
            field: Some(field.to_owned()),
            name: Some(details.name),
            reason: Some(details.reason),
            location: Some(signer.location.clone()).filter(|location| !location.is_empty()),
            contact_info: Some(signer.contact.clone()).filter(|contact| !contact.is_empty()),
            signing_time: Some(SystemTime::from(details.signing_time)),
            ..Default::default()
        };
        let provider = signer.identity.provider()?;
        let policy = AlgorithmPolicy::default();
        let reserve = pressjet_pades::sign::estimate(&provider, 0, &policy)
            .map_err(|error| error.to_string())?;
        let prepared =
            prepare_signature(&self.bytes, &options, reserve).map_err(|error| error.to_string())?;
        let digest = prepared.digest(provider.algorithm().digest);
        let cms = sign_detached(&digest, &provider, &policy).map_err(|error| error.to_string())?;
        let next = prepared.embed(&cms).map_err(|error| error.to_string())?;
        if next.len() > self.limits.maximum_response_bytes.min(32 * 1024 * 1024) {
            return Err("Approval PDF byte budget exceeded".into());
        }
        if !next.starts_with(&self.bytes) {
            return Err("Could not preserve previous PDF revisions".into());
        }
        self.bytes = next;
        self.count += 1;
        Ok(())
    }
}

/// The approval field must be a unique, unlocked, empty signature widget on its page.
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
    use pressjet_pades::testkit::{KeySpec, Profile, TestPki};
    use pressjet_pades::{Indication, TrustStore, ValidationPolicy, validate};
    use serde_json::json;
    use x509_cert::der::Encode;

    use super::{Identity, Signer, read_signature_details, sign_document, sign_pdf};
    use crate::flow::draw_flow;
    use crate::limits::Limits;

    const LIMITS: Limits = Limits {
        maximum_pages: 8,
        maximum_pixels: 2_000_000,
        maximum_nodes: 1_000,
        maximum_response_bytes: 1 << 24,
    };

    fn signer(pki: &TestPki, key: KeySpec) -> Signer {
        let issued = pki.issue_signer(&Profile::signer("Engine Signer", key, pki.now));
        let mut certificates = vec![issued.certificate.to_der().unwrap()];
        certificates.extend(pki.chain().iter().map(|certificate| certificate.to_der().unwrap()));
        Signer {
            identity: Identity { key: issued.key.pkcs8(), certificates, signer: 0 },
            location: "Houston, TX".into(),
            contact: "qa@example.invalid".into(),
        }
    }

    fn document() -> Vec<u8> {
        let flow = json!({ "page": { "width": 200, "height": 300, "margin": 20 }, "defaults": { "size": 12, "gap": 18 }, "commands": [{ "type": "text", "text": "Signed" }] });
        draw_flow(Some(&flow), None, &LIMITS).expect("a drawn PDF")
    }

    fn policy(pki: &TestPki) -> ValidationPolicy {
        ValidationPolicy::new(TrustStore::new(vec![pki.root.certificate.clone()]))
    }

    #[test]
    fn sign_pdf_adds_independent_signatures_in_incremental_revisions() {
        let pki = TestPki::new();
        let first = signer(&pki, KeySpec::Rsa(2048));
        let second = signer(&pki, KeySpec::P256);
        let details = json!({ "name": "José García", "reason": "Delivery confirmed", "signingTime": "2026-11-03T12:00:00.000Z" });
        let unsigned = document();
        let once = sign_pdf(&unsigned, Some(&details), &first).unwrap();
        assert!(once.starts_with(&unsigned));
        let countersign = json!({ "name": "Ana", "reason": "Countersigned", "signingTime": "2026-11-03T12:05:00Z", "digest": "SHA-384" });
        let twice = sign_pdf(&once, Some(&countersign), &second).unwrap();
        assert!(twice.starts_with(&once));
        let report = validate(&twice, &policy(&pki), Some(&pki)).unwrap();
        assert_eq!(report.signatures.len(), 2);
        assert!(
            report.signatures.iter().all(|signature| signature.indication == Indication::Passed),
            "{report:#?}"
        );
        assert_eq!(report.signatures[1].algorithm.as_deref(), Some("ECDSA with SHA-384"));
        let limits = crate::Limits { maximum_pages: 8, ..crate::Limits::default() };
        for inputs in [&[twice.clone()][..], &[twice.clone(), unsigned.clone()]] {
            assert_eq!(
                crate::merge::merge_documents(inputs, &limits).unwrap_err(),
                "Merging requires unsigned PDFs"
            );
        }
    }

    #[test]
    fn sign_pdf_reads_levels_certification_visibility_locks_and_padding() {
        let pki = TestPki::new();
        let rsa = signer(&pki, KeySpec::Rsa(2048));
        let request = json!({
            "name": "Ada", "reason": "Approval", "signingTime": "2026-11-03T12:00:00Z",
            "level": "B-T", "certify": 2, "rsaPadding": "pss", "digest": "SHA-512",
            "visible": { "page": 1, "rect": [20, 20, 180, 60] },
            "lock": { "action": "include", "fields": ["Total"] }
        });
        let signed = sign_pdf(&document(), Some(&request), &rsa).unwrap();
        assert_eq!(super::requested_level(Some(&request)), pressjet_pades::Level::BT);
        let stamped = pressjet_pades::extend(
            &signed,
            pressjet_pades::Level::BT,
            pressjet_pades::Services { timestamps: Some(&pki), revocation: None, trust: None },
            &pressjet_pades::AlgorithmPolicy::default(),
        )
        .unwrap();
        assert_eq!(stamped.len(), signed.len(), "the time-stamp fits the reserved space");
        let report = validate(&stamped, &policy(&pki), Some(&pki)).unwrap();
        let signature = &report.signatures[0];
        assert_eq!(signature.indication, Indication::Passed, "{report:#?}");
        assert_eq!(signature.level, Some(pressjet_pades::Level::BT));
        assert_eq!(signature.algorithm.as_deref(), Some("RSA-PSS with SHA-512"));
        assert_eq!(signature.certification, Some(pressjet_pades::DocMdpPermission::FormFilling));

        let base = || json!({ "name": "A", "reason": "B", "signingTime": "2026-11-03T12:00:00Z" });
        let with = |key: &str, value: serde_json::Value| {
            let mut request = base();
            request[key] = value;
            request
        };
        for bad in [
            with("extra", json!(1)),
            with("level", json!("B-X")),
            with("certify", json!(4)),
            with("digest", json!("SHA-1")),
            with("visible", json!({ "page": 0, "rect": [0, 0, 1, 1] })),
            with("lock", json!({ "action": "some" })),
            with("name", json!(" ")),
        ] {
            assert!(sign_pdf(&document(), Some(&bad), &rsa).is_err(), "{bad}");
        }
        let ec = signer(&pki, KeySpec::P256);
        assert!(sign_pdf(&document(), Some(&with("rsaPadding", json!("pss"))), &ec).is_err());
    }

    #[test]
    fn the_envelope_certification_keeps_its_single_revision_shape() {
        let pki = TestPki::new();
        let signer = signer(&pki, KeySpec::Rsa(2048));
        let details = read_signature_details(Some(&json!({
            "name": "PressJet", "reason": "Final", "signingTime": "2026-11-03T12:00:00Z", "certify": true
        })))
        .unwrap();
        let certified = sign_document(&document(), &details, &signer).unwrap();
        let parsed = lopdf::Document::load_mem(&certified).unwrap();
        assert_eq!(parsed.revision_count(), 1);
        let permissions = parsed.catalog().unwrap().get(b"Perms").unwrap().as_dict().unwrap();
        assert!(permissions.has(b"DocMDP"));
        assert!(sign_document(&certified, &details, &signer).is_err());
        let report = validate(&certified, &policy(&pki), Some(&pki)).unwrap();
        assert!(report.valid, "{report:#?}");
    }

    #[test]
    fn weak_keys_are_refused_when_the_archive_is_read() {
        let pki = TestPki::new();
        let weak = pki.issue_signer(&Profile::signer("Weak", KeySpec::Rsa(1024), pki.now));
        let mut store = p12_keystore::KeyStore::new();
        let chain = p12_keystore::PrivateKeyChain::new(
            p12_keystore::LocalKeyId(vec![1]),
            p12_keystore::PrivateKey::from_der(&weak.key.pkcs8()).unwrap(),
            [p12_keystore::Certificate::from_der(&weak.certificate.to_der().unwrap()).unwrap()],
        );
        store.add_entry("weak", p12_keystore::KeyStoreEntry::PrivateKeyChain(chain));
        let archive = store.writer("pass").write().unwrap();
        let refused = Identity::from_pkcs12(&archive, "pass").err().unwrap();
        assert!(refused.contains("refused"), "{refused}");
        assert!(Identity::from_pkcs12(&archive, "wrong").is_err());
        assert!(Identity::from_pkcs12(b"not an archive", "pass").is_err());
    }

    #[test]
    fn two_approval_revisions_keep_both_signed_byte_ranges() {
        let pki = TestPki::new();
        let signing = signer(&pki, KeySpec::P256);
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
        let report = validate(&output, &policy(&pki), Some(&pki)).unwrap();
        assert!(report.valid, "{report:#?}");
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
        for signature in [
            json!({ "name": "A", "reason": "B" }),
            json!({ "name": "A", "reason": "B", "signingTime": "2026-12-01T11:55:00Z" }),
            json!({ "name": "A", "reason": "B", "signingTime": "2026-12-01T13:05:00+01:00" }),
        ] {
            assert_eq!(
                moment(&stamp(signature).expect("stamped")),
                time::OffsetDateTime::from(now)
            );
        }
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
