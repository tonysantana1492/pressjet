//! Signing and augmenting PDFs at the four PAdES baseline levels (ETSI EN 319 142-1):
//!
//! - **B-B**: a CAdES detached signature with signing-certificate-v2, in an incremental revision.
//! - **B-T**: plus an RFC 3161 time-stamp over the signature value, as an unsigned attribute.
//! - **B-LT**: plus the certificates and revocation data of every signature and time-stamp in a
//!   DSS revision.
//! - **B-LTA**: plus a document time-stamp over everything, renewable before it expires.
//!
//! Only B-B needs the private key. The other levels are added afterwards, without it, so a
//! signing worker can stay offline while a separate process reaches the TSA and responders.

use x509_cert::Certificate;

use crate::algorithm::{AlgorithmPolicy, DigestAlgorithm, SignatureAlgorithm, oid};
use crate::chain::{TrustStore, build_path};
use crate::cms::{ParsedCms, PendingCms, sign_detached};
use crate::error::{Error, Result};
use crate::key::PublicKey;
use crate::pdf::dss::{self, ValidationData};
use crate::pdf::inspect::{EntryKind, signatures};
use crate::pdf::prepare::{Placeholder, SignatureOptions, prepare, reopen};
use crate::pdf::{CONTENTS_MARGIN, MAXIMUM_CONTENTS};
use crate::provider::SigningProvider;
use crate::revocation::{RevocationSource, check_crl, check_ocsp, has_no_check};
use crate::tsp::{TOKEN_ALLOWANCE, TimestampAuthority, attribute_value, timestamp};

/// PAdES baseline levels.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Level {
    #[serde(rename = "B-B")]
    BB,
    #[serde(rename = "B-T")]
    BT,
    #[serde(rename = "B-LT")]
    BLT,
    #[serde(rename = "B-LTA")]
    BLTA,
}

impl Level {
    pub fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_uppercase().as_str() {
            "B-B" | "BB" => Some(Self::BB),
            "B-T" | "BT" => Some(Self::BT),
            "B-LT" | "BLT" => Some(Self::BLT),
            "B-LTA" | "BLTA" => Some(Self::BLTA),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::BB => "B-B",
            Self::BT => "B-T",
            Self::BLT => "B-LT",
            Self::BLTA => "B-LTA",
        }
    }
}

/// The services a level above B-B needs. Missing ones make those levels fail early.
#[derive(Clone, Copy, Default)]
pub struct Services<'a> {
    pub timestamps: Option<&'a dyn TimestampAuthority>,
    pub revocation: Option<&'a dyn RevocationSource>,
    /// Anchors for the paths whose validation data B-LT embeds. When absent, self-signed
    /// certificates found in the signatures are used as anchors.
    pub trust: Option<&'a TrustStore>,
}

/// The largest DER signature `certificate`'s key produces.
fn maximum_signature(certificate: &Certificate) -> Result<usize> {
    Ok(match PublicKey::from_spki(certificate.tbs_certificate().subject_public_key_info())? {
        PublicKey::Rsa(key) => rsa::traits::PublicKeyParts::size(&key),
        PublicKey::P256(_) => 72,
        PublicKey::P384(_) => 104,
        PublicKey::P521(_) => 139,
    })
}

/// How many bytes a CMS from `provider` takes, measured by building one with a dummy signature.
pub fn estimate(
    provider: &dyn SigningProvider,
    timestamps: usize,
    policy: &AlgorithmPolicy,
) -> Result<usize> {
    reservation(provider.certificate(), provider.chain(), provider.algorithm(), timestamps, policy)
}

fn reservation(
    certificate: &Certificate,
    chain: &[Certificate],
    algorithm: SignatureAlgorithm,
    timestamps: usize,
    policy: &AlgorithmPolicy,
) -> Result<usize> {
    let pending = PendingCms::new(
        &vec![0u8; algorithm.digest.output_len()],
        certificate.clone(),
        chain.to_vec(),
        algorithm,
        None,
        policy,
    )?;
    let size = pending.assemble(&vec![0xff; maximum_signature(certificate)?])?.len();
    Ok((size + CONTENTS_MARGIN + timestamps * TOKEN_ALLOWANCE).min(MAXIMUM_CONTENTS))
}

/// Trusted state for resuming an outstanding signing request after a restart.
/// Keep this record and the prepared PDF under the application's control.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignatureCheckpoint {
    byte_range: [usize; 4],
    prepared_sha256: Vec<u8>,
    signing_digest: Vec<u8>,
}

/// A PAdES B-B revision awaiting a raw signature from the holder of the certificate.
/// Applying it appends an incremental revision and preserves earlier PDF signatures.
pub struct ExternalSignature {
    prepared: crate::pdf::prepare::PreparedPdf,
    pending: PendingCms,
}

impl ExternalSignature {
    pub fn prepare(
        pdf: &[u8],
        options: &SignatureOptions,
        certificate: Certificate,
        chain: Vec<Certificate>,
        algorithm: SignatureAlgorithm,
        policy: &AlgorithmPolicy,
    ) -> Result<Self> {
        let size = reservation(&certificate, &chain, algorithm, 0, policy)?;
        let prepared = prepare(pdf, Placeholder::Signature(options), size)?;
        Self::from_prepared(prepared, certificate, chain, algorithm, policy)
    }

    fn from_prepared(
        prepared: crate::pdf::prepare::PreparedPdf,
        certificate: Certificate,
        chain: Vec<Certificate>,
        algorithm: SignatureAlgorithm,
        policy: &AlgorithmPolicy,
    ) -> Result<Self> {
        let pending = PendingCms::new(
            &prepared.digest(algorithm.digest),
            certificate,
            chain,
            algorithm,
            None,
            policy,
        )?;
        Ok(Self { prepared, pending })
    }

    pub fn prepared_pdf(&self) -> &[u8] {
        self.prepared.as_bytes()
    }

    /// The digest of the CMS signed attributes to pass to a certificate holder or provider.
    pub fn digest(&self) -> &[u8] {
        self.pending.digest()
    }

    pub fn checkpoint(&self) -> SignatureCheckpoint {
        SignatureCheckpoint {
            byte_range: self.prepared.byte_range(),
            prepared_sha256: DigestAlgorithm::Sha256.digest(self.prepared_pdf()),
            signing_digest: self.digest().to_vec(),
        }
    }

    /// Restores a request from the original prepared PDF and trusted application state.
    pub fn resume(
        pdf: Vec<u8>,
        checkpoint: &SignatureCheckpoint,
        certificate: Certificate,
        chain: Vec<Certificate>,
        algorithm: SignatureAlgorithm,
        policy: &AlgorithmPolicy,
    ) -> Result<Self> {
        let invalid =
            || Error::Pdf("the prepared PDF does not match the signing checkpoint".into());
        let [start, left, right, tail] = checkpoint.byte_range;
        if start != 0
            || left == 0
            || right.checked_sub(left).is_none_or(|len| {
                len < 4 || !len.is_multiple_of(2) || (len - 2) / 2 > MAXIMUM_CONTENTS
            })
            || right.checked_add(tail) != Some(pdf.len())
            || DigestAlgorithm::Sha256.digest(&pdf) != checkpoint.prepared_sha256
        {
            return Err(invalid());
        }
        let prepared = reopen(pdf, (left, right))?;
        let resumed = Self::from_prepared(prepared, certificate, chain, algorithm, policy)?;
        if resumed.digest() != checkpoint.signing_digest {
            return Err(invalid());
        }
        Ok(resumed)
    }

    /// Verifies the signature against the certificate before inserting it into the PDF.
    pub fn embed(self, signature: &[u8], policy: &AlgorithmPolicy) -> Result<Vec<u8>> {
        self.prepared.embed(&self.pending.finish(signature, policy)?)
    }
}

/// Adds an RFC 3161 signature time-stamp to a CMS (B-T).
pub fn add_signature_timestamp(
    cms: &[u8],
    authority: &dyn TimestampAuthority,
    policy: &AlgorithmPolicy,
) -> Result<Vec<u8>> {
    let parsed = ParsedCms::parse(cms)?;
    let digest = crate::algorithm::DigestAlgorithm::from_oid(&parsed.signer.digest_alg.oid)?;
    let imprint = digest.digest(parsed.signature_value());
    let (token, _) = timestamp(authority, digest, &imprint, policy)?;
    parsed.with_unsigned(oid::SIGNATURE_TIME_STAMP, attribute_value(&token)?)
}

/// Signs `pdf` at `level`. The signature is an incremental revision, so earlier signatures stay
/// valid; levels above B-B are then added with [`extend`].
pub fn sign(
    pdf: &[u8],
    options: &SignatureOptions,
    level: Level,
    provider: &dyn SigningProvider,
    services: Services,
    policy: &AlgorithmPolicy,
) -> Result<Vec<u8>> {
    if level >= Level::BT && services.timestamps.is_none() {
        return Err(Error::Timestamp(format!("{} needs a time-stamp authority", level.name())));
    }
    if level >= Level::BLT && services.revocation.is_none() {
        return Err(Error::Revocation(format!("{} needs a revocation source", level.name())));
    }
    let tokens = usize::from(level >= Level::BT);
    if level == Level::BB {
        return sign_reserving(pdf, options, provider, 0, policy);
    }
    let mut reserve = estimate(provider, tokens, policy)?;
    // One retry: a time-stamp token larger than the allowance is measured, then reserved.
    for _ in 0..2 {
        let prepared = prepare(pdf, Placeholder::Signature(options), reserve)?;
        let digest = prepared.digest(provider.algorithm().digest);
        let mut cms = sign_detached(&digest, provider, policy)?;
        if level >= Level::BT {
            cms =
                add_signature_timestamp(&cms, services.timestamps.expect("checked above"), policy)?;
        }
        match prepared.embed(&cms) {
            // The new signature is already time-stamped; others keep their level.
            Ok(signed) if level >= Level::BLT => {
                return add_long_term(signed, level, services, policy);
            }
            Ok(signed) => return Ok(signed),
            Err(Error::Space { needed, .. }) if needed <= MAXIMUM_CONTENTS => {
                reserve = needed + CONTENTS_MARGIN;
            }
            Err(error) => return Err(error),
        }
    }
    Err(Error::Pdf("the signature did not fit its reservation".into()))
}

/// Signs at B-B, leaving room in `/Contents` for `tokens` signature time-stamps that
/// [`extend`] can add later, without the key, by rewriting `/Contents` in place.
pub fn sign_reserving(
    pdf: &[u8],
    options: &SignatureOptions,
    provider: &dyn SigningProvider,
    tokens: usize,
    policy: &AlgorithmPolicy,
) -> Result<Vec<u8>> {
    let prepared =
        prepare(pdf, Placeholder::Signature(options), estimate(provider, tokens, policy)?)?;
    let digest = prepared.digest(provider.algorithm().digest);
    prepared.embed(&sign_detached(&digest, provider, policy)?)
}

/// Raises every signature of `pdf` to at least `level` without any signing key: time-stamps the
/// signatures that lack one, embeds validation data, and adds a document time-stamp for B-LTA.
/// Calling it again on a B-LTA document renews the archival time-stamp chain.
pub fn extend(
    pdf: &[u8],
    level: Level,
    services: Services,
    policy: &AlgorithmPolicy,
) -> Result<Vec<u8>> {
    let mut bytes = pdf.to_vec();
    if level >= Level::BT {
        let (stamped, unstamped) = timestamp_signatures(bytes, services, policy)?;
        bytes = stamped;
        // A signature without room for a token gets its proof of existence from a document
        // time-stamp instead, which PAdES B-T allows. B-LTA adds one below anyway.
        if unstamped && level < Level::BLTA {
            let authority = services.timestamps.expect("checked by timestamp_signatures");
            if level >= Level::BLT {
                let (data, vri) = collect_validation_data(&bytes, services, policy)?;
                bytes = dss::add(&bytes, &data, &vri)?;
            }
            bytes = add_document_timestamp(&bytes, authority, policy)?;
        }
    }
    add_long_term(bytes, level, services, policy)
}

/// Completes the newest signature of `pdf` to `level`, without the key: its signature
/// time-stamp goes into the room [`sign_reserving`] left (or, without room, a document
/// time-stamp provides the proof of existence), then validation data and the archival
/// time-stamp cover the whole document. Earlier signatures are not time-stamped.
pub fn finish(
    pdf: &[u8],
    level: Level,
    services: Services,
    policy: &AlgorithmPolicy,
) -> Result<Vec<u8>> {
    if level == Level::BB {
        return Ok(pdf.to_vec());
    }
    let authority = services.timestamps.ok_or_else(|| {
        Error::Timestamp(format!("{} needs a time-stamp authority", level.name()))
    })?;
    let newest = signatures(pdf)?
        .into_iter()
        .filter(|entry| entry.kind == EntryKind::Signature && entry.problems.is_empty())
        .max_by_key(|entry| entry.revision_end)
        .ok_or_else(|| Error::Pdf("the PDF has no signature to finish".into()))?;
    let mut bytes = pdf.to_vec();
    let parsed = ParsedCms::parse(&newest.contents)?;
    if parsed.unsigned_values(oid::SIGNATURE_TIME_STAMP).is_empty() {
        let stamped = add_signature_timestamp(&newest.contents, authority, policy)?;
        if stamped.len() * 2 + 2 <= newest.hole.1 - newest.hole.0 {
            bytes = reopen(bytes, newest.hole)?.embed(&stamped)?;
        } else if level < Level::BLTA {
            if level >= Level::BLT {
                let (data, vri) = collect_for(&bytes, Some(&newest.field), services, policy)?;
                bytes = dss::add(&bytes, &data, &vri)?;
            }
            return add_document_timestamp(&bytes, authority, policy);
        }
    }
    if level >= Level::BLT {
        let (data, vri) = collect_for(&bytes, Some(&newest.field), services, policy)?;
        bytes = dss::add(&bytes, &data, &vri)?;
    }
    if level >= Level::BLTA {
        bytes = add_document_timestamp(&bytes, authority, policy)?;
    }
    Ok(bytes)
}

/// Archives an already signed PDF using incremental updates only. A document timestamp
/// proves existence for all prior signatures without altering any signer's revision.
pub fn archive_signed(
    pdf: &[u8],
    level: Level,
    services: Services,
    policy: &AlgorithmPolicy,
) -> Result<Vec<u8>> {
    if level == Level::BB {
        return Ok(pdf.to_vec());
    }
    let entries = signatures(pdf)?;
    if !entries.iter().any(|entry| entry.kind == EntryKind::Signature)
        || entries.iter().any(|entry| !entry.problems.is_empty())
    {
        return Err(Error::Pdf("An archive requires well-formed signatures".into()));
    }
    let authority = services
        .timestamps
        .ok_or_else(|| Error::Timestamp("Archive needs a time-stamp authority".into()))?;
    let timestamped = add_document_timestamp(pdf, authority, policy)?;
    add_long_term(timestamped, level, services, policy)
}

fn add_long_term(
    mut bytes: Vec<u8>,
    level: Level,
    services: Services,
    policy: &AlgorithmPolicy,
) -> Result<Vec<u8>> {
    if level >= Level::BLT {
        let (data, vri) = collect_validation_data(&bytes, services, policy)?;
        bytes = dss::add(&bytes, &data, &vri)?;
    }
    if level >= Level::BLTA {
        let authority = services
            .timestamps
            .ok_or_else(|| Error::Timestamp("B-LTA needs a time-stamp authority".into()))?;
        bytes = add_document_timestamp(&bytes, authority, policy)?;
    }
    Ok(bytes)
}

/// Adds a signature time-stamp to each signature that has none, rewriting its `/Contents` in
/// place: unsigned attributes are outside both the CMS signature and the byte range. Returns
/// whether a signature had no room for its token.
fn timestamp_signatures(
    mut bytes: Vec<u8>,
    services: Services,
    policy: &AlgorithmPolicy,
) -> Result<(Vec<u8>, bool)> {
    let mut unstamped = false;
    for entry in signatures(&bytes)? {
        if entry.kind != EntryKind::Signature || !entry.problems.is_empty() {
            continue;
        }
        let parsed = ParsedCms::parse(&entry.contents)?;
        if !parsed.unsigned_values(oid::SIGNATURE_TIME_STAMP).is_empty() {
            continue;
        }
        let authority = services
            .timestamps
            .ok_or_else(|| Error::Timestamp("B-T needs a time-stamp authority".into()))?;
        let stamped = add_signature_timestamp(&entry.contents, authority, policy)?;
        if stamped.len() * 2 + 2 > entry.hole.1 - entry.hole.0 {
            unstamped = true;
            continue;
        }
        bytes = reopen(bytes, entry.hole)?.embed(&stamped)?;
    }
    Ok((bytes, unstamped))
}

/// Adds a document time-stamp revision (ETSI.RFC3161) over the whole file.
pub fn add_document_timestamp(
    pdf: &[u8],
    authority: &dyn TimestampAuthority,
    policy: &AlgorithmPolicy,
) -> Result<Vec<u8>> {
    let digest = policy
        .digests
        .first()
        .copied()
        .ok_or_else(|| Error::Policy("the policy allows no digest".into()))?;
    let mut reserve = TOKEN_ALLOWANCE;
    for _ in 0..2 {
        let prepared = prepare(pdf, Placeholder::DocumentTimestamp, reserve)?;
        let imprint = prepared.digest(digest);
        let (token, _) = timestamp(authority, digest, &imprint, policy)?;
        match prepared.embed(&token) {
            Ok(stamped) => return Ok(stamped),
            Err(Error::Space { needed, .. }) if needed <= MAXIMUM_CONTENTS => {
                reserve = needed + CONTENTS_MARGIN
            }
            Err(error) => return Err(error),
        }
    }
    Err(Error::Pdf("the document time-stamp did not fit its reservation".into()))
}

/// The certificates of a CMS (signature or time-stamp token) and the signer certificate.
fn cms_certificates(der: &[u8]) -> Result<(Certificate, Vec<Certificate>)> {
    let parsed = ParsedCms::parse(der)?;
    let signer = parsed.signer_certificate(&[])?;
    Ok((signer, parsed.certificates))
}

/// Revocation evidence for each certificate of `path` except its anchor, added to `data`.
fn path_evidence(
    path: &[Certificate],
    source: &dyn RevocationSource,
    policy: &AlgorithmPolicy,
    data: &mut ValidationData,
) -> Result<()> {
    use der::Encode;
    for certificate in path {
        let der = certificate.to_der()?;
        if !data.certificates.contains(&der) {
            data.certificates.push(der);
        }
    }
    for pair in path.windows(2) {
        let (certificate, issuer) = (&pair[0], &pair[1]);
        let ocsp = source.ocsp(certificate, issuer).and_then(|response| {
            let evidence = check_ocsp(&response, certificate, issuer, policy)?;
            Ok((response, evidence))
        });
        match ocsp {
            Ok((response, evidence)) => {
                if !data.ocsps.contains(&response) {
                    data.ocsps.push(response);
                }
                let responder = evidence.signer.to_der()?;
                if !data.certificates.contains(&responder) {
                    data.certificates.push(responder);
                }
                if evidence.signer != *issuer && !has_no_check(&evidence.signer) {
                    // A delegated responder without id-pkix-ocsp-nocheck needs its own evidence.
                    let crl = source.crl(&evidence.signer)?;
                    check_crl(&crl, &evidence.signer, issuer, policy)?;
                    if !data.crls.contains(&crl) {
                        data.crls.push(crl);
                    }
                }
            }
            Err(ocsp_error) => {
                let crl = source.crl(certificate).map_err(|_| ocsp_error.clone())?;
                check_crl(&crl, certificate, issuer, policy)?;
                if !data.crls.contains(&crl) {
                    data.crls.push(crl);
                }
            }
        }
    }
    Ok(())
}

/// Validation data for the whole document, and per signature `/Contents` for its VRI entry.
pub type Collected = (ValidationData, Vec<(Vec<u8>, ValidationData)>);

/// Collects certificates and revocation data for every signature, signature time-stamp and
/// document time-stamp in `pdf`. Returns the data and a VRI entry per signature.
pub fn collect_validation_data(
    pdf: &[u8],
    services: Services,
    policy: &AlgorithmPolicy,
) -> Result<Collected> {
    collect_for(pdf, None, services, policy)
}

/// Like [`collect_validation_data`], for one signature field only when `only` names it. A
/// server finishing its own signature passes its field, so the certificates of other signatures
/// in an uploaded PDF, which choose their own OCSP and CRL URLs, never make it fetch anything.
fn collect_for(
    pdf: &[u8],
    only: Option<&str>,
    services: Services,
    policy: &AlgorithmPolicy,
) -> Result<Collected> {
    let source = services
        .revocation
        .ok_or_else(|| Error::Revocation("B-LT needs a revocation source".into()))?;
    let document = lopdf::Document::load_mem(pdf)
        .map_err(|_| Error::Pdf("the PDF could not be parsed".into()))?;
    let stored = dss::read(&document);
    let stored_certificates: Vec<Certificate> = stored
        .certificates
        .iter()
        .filter_map(|der| <Certificate as der::Decode>::from_der(der).ok())
        .collect();
    let entries: Vec<_> = signatures(pdf)?
        .into_iter()
        .filter(|entry| only.is_none_or(|field| entry.field == field))
        .collect();
    let mut per_entry = Vec::new();
    // Every certificate any signature or token carries, so one CMS's chain can complete another's.
    let mut pool = stored_certificates;
    for entry in &entries {
        if !entry.problems.is_empty() {
            return Err(Error::Pdf(format!(
                "signature {} is malformed: {}",
                entry.field,
                entry.problems.join("; ")
            )));
        }
        let mut tokens = vec![entry.contents.clone()];
        if entry.kind == EntryKind::Signature {
            let parsed = ParsedCms::parse(&entry.contents)?;
            for token in parsed.unsigned_values(oid::SIGNATURE_TIME_STAMP) {
                tokens.push(der::Encode::to_der(&token)?);
            }
        }
        let mut signers = Vec::new();
        for token in tokens {
            let (signer, embedded) = cms_certificates(&token)?;
            for certificate in embedded {
                if !pool.contains(&certificate) {
                    pool.push(certificate);
                }
            }
            signers.push(signer);
        }
        per_entry.push(signers);
    }
    let derived = TrustStore::new(
        pool.iter()
            .filter(|certificate| {
                certificate.tbs_certificate().subject() == certificate.tbs_certificate().issuer()
            })
            .cloned()
            .collect(),
    );
    let trust = services.trust.unwrap_or(&derived);
    let mut all = ValidationData::default();
    let mut vri = Vec::new();
    for (entry, signers) in entries.into_iter().zip(per_entry) {
        let mut data = ValidationData::default();
        for signer in signers {
            let path = build_path(&signer, &pool, trust, policy)?;
            path_evidence(&path, source, policy, &mut data)?;
        }
        let contents = lopdf::Document::load_mem(pdf)
            .ok()
            .and_then(|document| {
                document.get_dictionary(entry.dictionary).ok().and_then(|dictionary| {
                    dictionary.get(b"Contents").ok()?.as_str().ok().map(<[u8]>::to_vec)
                })
            })
            .unwrap_or_default();
        all.extend(data.clone());
        if entry.kind == EntryKind::Signature {
            vri.push((contents, data));
        }
    }
    Ok((all, vri))
}
