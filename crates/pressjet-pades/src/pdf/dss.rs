//! The Document Security Store (ISO 32000-2, 12.8.4.3; ETSI EN 319 142-1, 5.4.2): certificates,
//! OCSP responses and CRLs kept in the PDF so a signature can be validated after its
//! certificates expire and their responders disappear.

use lopdf::{Dictionary, Document, IncrementalDocument, Object, ObjectId, Stream, dictionary};
use sha1::{Digest as _, Sha1};

use super::load_for_update;
use crate::error::{Error, Result};

/// Validation data, as DER blobs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ValidationData {
    pub certificates: Vec<Vec<u8>>,
    pub ocsps: Vec<Vec<u8>>,
    pub crls: Vec<Vec<u8>>,
}

impl ValidationData {
    pub fn is_empty(&self) -> bool {
        self.certificates.is_empty() && self.ocsps.is_empty() && self.crls.is_empty()
    }

    pub fn extend(&mut self, other: ValidationData) {
        for (target, source) in [
            (&mut self.certificates, other.certificates),
            (&mut self.ocsps, other.ocsps),
            (&mut self.crls, other.crls),
        ] {
            for item in source {
                if !target.contains(&item) {
                    target.push(item);
                }
            }
        }
    }

    /// What `other` holds that this does not.
    fn missing_from(&self, other: &ValidationData) -> ValidationData {
        let missing = |mine: &[Vec<u8>], theirs: &[Vec<u8>]| {
            theirs.iter().filter(|item| !mine.contains(item)).cloned().collect()
        };
        ValidationData {
            certificates: missing(&self.certificates, &other.certificates),
            ocsps: missing(&self.ocsps, &other.ocsps),
            crls: missing(&self.crls, &other.crls),
        }
    }
}

const MAXIMUM_ENTRIES: usize = 10_000;

fn streams(document: &Document, dss: &Dictionary, key: &[u8]) -> Vec<Vec<u8>> {
    let Ok(items) = dss.get_deref(key, document).and_then(Object::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .take(MAXIMUM_ENTRIES)
        .filter_map(|item| {
            let stream = item
                .as_reference()
                .ok()
                .and_then(|id| document.get_object(id).ok())?
                .as_stream()
                .ok()?;
            stream.decompressed_content().ok().or_else(|| Some(stream.content.clone()))
        })
        .collect()
}

fn dss_dictionary(document: &Document) -> Option<(Option<ObjectId>, Dictionary)> {
    let catalog = document.catalog().ok()?;
    match catalog.get(b"DSS").ok()? {
        Object::Reference(id) => {
            document.get_dictionary(*id).ok().map(|found| (Some(*id), found.clone()))
        }
        Object::Dictionary(found) => Some((None, found.clone())),
        _ => None,
    }
}

/// The validation data already in the document's DSS.
pub fn read(document: &Document) -> ValidationData {
    let Some((_, dss)) = dss_dictionary(document) else { return ValidationData::default() };
    ValidationData {
        certificates: streams(document, &dss, b"Certs"),
        ocsps: streams(document, &dss, b"OCSPs"),
        crls: streams(document, &dss, b"CRLs"),
    }
}

/// The VRI key of a signature: the uppercase hex SHA-1 of its `/Contents` string.
pub fn vri_key(contents: &[u8]) -> String {
    Sha1::digest(contents).iter().map(|byte| format!("{byte:02X}")).collect()
}

/// Adds the data not already stored, as an incremental update. `vri` lists, per signature
/// `/Contents`, the data that validates it. Returns the input unchanged when nothing is new.
pub fn add(
    pdf: &[u8],
    data: &ValidationData,
    vri: &[(Vec<u8>, ValidationData)],
) -> Result<Vec<u8>> {
    let document = load_for_update(pdf)?;
    let current = read(&document);
    let new = current.missing_from(data);
    if new.is_empty() && vri.is_empty() {
        return Ok(pdf.to_vec());
    }
    let broken = || Error::Pdf("the DSS could not be written".into());
    let catalog_id =
        document.trailer.get(b"Root").and_then(Object::as_reference).map_err(|_| broken())?;
    let existing = dss_dictionary(&document);
    let version = document.version.clone();
    let mut update = IncrementalDocument::create_from(pdf.to_vec(), document);

    let mut stored: std::collections::HashMap<Vec<u8>, ObjectId> = std::collections::HashMap::new();
    let mut add_streams = |update: &mut IncrementalDocument, items: &[Vec<u8>]| -> Vec<Object> {
        items
            .iter()
            .map(|item| {
                let id = *stored.entry(item.clone()).or_insert_with(|| {
                    let mut stream = Stream::new(Dictionary::new(), item.clone());
                    let _ = stream.compress();
                    update.new_document.add_object(stream)
                });
                Object::Reference(id)
            })
            .collect()
    };

    let mut dss = existing.as_ref().map(|(_, found)| found.clone()).unwrap_or_default();
    dss.set("Type", "DSS");
    for (key, items) in [("Certs", &new.certificates), ("OCSPs", &new.ocsps), ("CRLs", &new.crls)] {
        if items.is_empty() {
            continue;
        }
        let mut array = dss
            .get_deref(key.as_bytes(), update.get_prev_documents())
            .and_then(Object::as_array)
            .cloned()
            .unwrap_or_default();
        array.extend(add_streams(&mut update, items));
        dss.set(key, array);
    }
    if !vri.is_empty() {
        let mut entries = dss
            .get_deref(b"VRI", update.get_prev_documents())
            .and_then(Object::as_dict)
            .cloned()
            .unwrap_or_default();
        for (contents, data) in vri {
            let mut entry = dictionary! {};
            for (key, items) in
                [("Cert", &data.certificates), ("OCSP", &data.ocsps), ("CRL", &data.crls)]
            {
                if !items.is_empty() {
                    entry.set(key, add_streams(&mut update, items));
                }
            }
            entries.set(vri_key(contents).into_bytes(), entry);
        }
        dss.set("VRI", entries);
    }

    let dss_id = match existing {
        Some((Some(id), _)) => {
            update.new_document.set_object(id, dss);
            id
        }
        _ => update.new_document.add_object(dss),
    };
    update.opt_clone_object_to_new_document(catalog_id).map_err(|_| broken())?;
    let catalog = update.new_document.get_dictionary_mut(catalog_id).map_err(|_| broken())?;
    catalog.set("DSS", dss_id);
    if version.as_str() < "2.0" {
        let mut extensions =
            catalog.get(b"Extensions").and_then(Object::as_dict).cloned().unwrap_or_default();
        if !extensions.has(b"ESIC") {
            extensions.set("ESIC", dictionary! { "BaseVersion" => "1.7", "ExtensionLevel" => 5 });
            catalog.set("Extensions", extensions);
        }
    }
    let mut bytes = Vec::with_capacity(pdf.len() + 16 * 1024);
    update.save_to(&mut bytes).map_err(|_| broken())?;
    if !bytes.starts_with(pdf) {
        return Err(broken());
    }
    Ok(bytes)
}
