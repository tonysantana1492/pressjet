//! Signature preparation: an incremental revision with a signature dictionary whose `/Contents`
//! is a reserved hole, and the embedding of a CMS or time-stamp token into that hole.
//!
//! Every signature is an incremental update, so the bytes of earlier revisions, and the
//! signatures over them, are left untouched. The byte range covers the whole file except the hole.

use std::time::SystemTime;

use lopdf::{
    Dictionary, Document, IncrementalDocument, Object, ObjectId, StringFormat, dictionary,
};

use super::appearance::{VisibleSignature, build as build_appearance};
use super::fields::{Field, acro_form, fields};
use super::{
    MAXIMUM_CONTENTS, RANGE_PLACEHOLDER, find, hex_encode_into, load_for_update, name, pdf_date,
    text_string, unique_offset,
};
use crate::algorithm::DigestAlgorithm;
use crate::clock;
use crate::error::{Error, Result};

/// What a certification signature allows afterwards (ISO 32000-2, 12.8.2.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub enum DocMdpPermission {
    /// No changes; only validation data and document time-stamps may be added.
    NoChanges = 1,
    /// Filling in forms, instantiating page templates and signing.
    FormFilling = 2,
    /// Form filling and signing, plus annotation creation, deletion and modification.
    Annotations = 3,
}

impl DocMdpPermission {
    pub fn from_level(level: i64) -> Option<Self> {
        match level {
            1 => Some(Self::NoChanges),
            2 => Some(Self::FormFilling),
            3 => Some(Self::Annotations),
            _ => None,
        }
    }
}

/// Which form fields a signature locks (FieldMDP, ISO 32000-2, 12.8.2.4).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "action", content = "fields")]
pub enum FieldLock {
    All,
    Include(Vec<String>),
    Exclude(Vec<String>),
}

impl FieldLock {
    pub fn locks(&self, field: &str) -> bool {
        match self {
            Self::All => true,
            Self::Include(names) => names.iter().any(|name| name == field),
            Self::Exclude(names) => !names.iter().any(|name| name == field),
        }
    }

    fn dictionary(&self, kind: &str) -> Dictionary {
        let (action, names) = match self {
            Self::All => ("All", None),
            Self::Include(names) => ("Include", Some(names)),
            Self::Exclude(names) => ("Exclude", Some(names)),
        };
        let mut entries = dictionary! { "Type" => kind, "Action" => action };
        if let Some(names) = names {
            entries.set("Fields", names.iter().map(|name| text_string(name)).collect::<Vec<_>>());
        }
        entries
    }
}

/// The signature dictionary's descriptive entries and the PDF-level policy of a signature.
#[derive(Clone, Debug, Default)]
pub struct SignatureOptions {
    /// Signs this existing empty signature field, or creates a field with this name. A new
    /// field is named `Signature1`, `Signature2` and so on when absent.
    pub field: Option<String>,
    pub name: Option<String>,
    pub reason: Option<String>,
    pub location: Option<String>,
    pub contact_info: Option<String>,
    /// The claimed signing time written as `/M`; the current time when absent.
    pub signing_time: Option<SystemTime>,
    /// Shows the signature on a page; the signature is invisible when absent.
    pub visible: Option<VisibleSignature>,
    /// Makes this a certification signature with this permission. It must be the first one.
    pub certify: Option<DocMdpPermission>,
    /// Locks form fields once this signature is applied.
    pub lock: Option<FieldLock>,
}

/// The existing signatures' restrictions on a new revision.
#[derive(Clone, Debug, Default)]
pub struct Restrictions {
    pub certification: Option<DocMdpPermission>,
    pub signed: usize,
    /// Fields locked by signatures already applied.
    pub locks: Vec<FieldLock>,
}

pub(crate) fn transform_params<'a>(
    document: &'a Document,
    signature: &'a Dictionary,
    method: &[u8],
) -> Option<&'a Dictionary> {
    let references = signature.get_deref(b"Reference", document).ok()?.as_array().ok()?;
    references.iter().find_map(|reference| {
        let reference = match reference {
            Object::Reference(id) => document.get_dictionary(*id).ok()?,
            Object::Dictionary(found) => found,
            _ => return None,
        };
        let matches = reference
            .get(b"TransformMethod")
            .and_then(Object::as_name)
            .is_ok_and(|found| found == method);
        matches.then(|| reference.get_deref(b"TransformParams", document).ok()?.as_dict().ok())?
    })
}

pub(crate) fn field_lock(params: &Dictionary) -> Option<FieldLock> {
    let names = || {
        params
            .get(b"Fields")
            .and_then(Object::as_array)
            .map(|names| {
                names.iter().filter_map(|name| lopdf::decode_text_string(name).ok()).collect()
            })
            .unwrap_or_default()
    };
    match params.get(b"Action").and_then(Object::as_name).ok()? {
        b"All" => Some(FieldLock::All),
        b"Include" => Some(FieldLock::Include(names())),
        b"Exclude" => Some(FieldLock::Exclude(names())),
        _ => None,
    }
}

/// The certification level and locks the document's signatures impose.
pub fn restrictions(document: &Document) -> Restrictions {
    let mut found = Restrictions::default();
    let certification = document
        .catalog()
        .ok()
        .and_then(|catalog| catalog.get_deref(b"Perms", document).ok())
        .and_then(|perms| perms.as_dict().ok())
        .and_then(|perms| perms.get(b"DocMDP").ok())
        .and_then(|reference| reference.as_reference().ok())
        .and_then(|id| document.get_dictionary(id).ok());
    if let Some(signature) = certification {
        let level = transform_params(document, signature, b"DocMDP")
            .and_then(|params| params.get(b"P").and_then(Object::as_i64).ok())
            .unwrap_or(2);
        // An unknown level is treated as the strictest.
        found.certification =
            Some(DocMdpPermission::from_level(level).unwrap_or(DocMdpPermission::NoChanges));
    }
    for field in fields(document).iter().filter(|field| field.is_signature()) {
        let Some(signature) = field.signature(document) else { continue };
        let Ok(signature) = document.get_dictionary(signature) else { continue };
        if signature
            .get(b"Type")
            .and_then(Object::as_name)
            .is_ok_and(|kind| kind == b"DocTimeStamp")
        {
            continue;
        }
        found.signed += 1;
        if let Some(lock) = transform_params(document, signature, b"FieldMDP").and_then(field_lock)
        {
            found.locks.push(lock);
        }
    }
    found
}

/// A PDF with a signature or time-stamp placeholder, waiting for its CMS.
#[derive(Clone, Debug)]
pub struct PreparedPdf {
    bytes: Vec<u8>,
    /// The offset of `<` and the offset just after `>` of the `/Contents` hole.
    hole: (usize, usize),
}

impl PreparedPdf {
    /// Restores a saved unsigned preparation without letting a provider change its covered bytes.
    pub fn resume_unsigned(bytes: Vec<u8>, range: [usize; 4]) -> Result<Self> {
        let [start, left, right, tail] = range;
        if start != 0
            || right.checked_add(tail) != Some(bytes.len())
            || left >= right
            || right - left < 4
            || (right - left - 2) % 2 != 0
            || bytes.get(left) != Some(&b'<')
            || bytes.get(right - 1) != Some(&b'>')
            || !bytes[left + 1..right - 1].iter().all(|byte| *byte == b'0')
        {
            return Err(Error::Pdf("invalid unsigned signature checkpoint".into()));
        }
        Ok(Self { bytes, hole: (left, right) })
    }
    /// `[0, start of hole, end of hole, rest]`, as written in `/ByteRange`.
    pub fn byte_range(&self) -> [usize; 4] {
        [0, self.hole.0, self.hole.1, self.bytes.len() - self.hole.1]
    }

    /// The bytes available for the DER signature.
    pub fn reserved(&self) -> usize {
        (self.hole.1 - self.hole.0 - 2) / 2
    }

    /// The digest of every byte outside the hole.
    pub fn digest(&self, algorithm: DigestAlgorithm) -> Vec<u8> {
        let mut hasher = algorithm.hasher();
        hasher.update(&self.bytes[..self.hole.0]);
        hasher.update(&self.bytes[self.hole.1..]);
        hasher.finish()
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Writes `der` into the hole. Unused space stays as zero padding, which DER readers skip.
    pub fn embed(mut self, der: &[u8]) -> Result<Vec<u8>> {
        if der.len() > self.reserved() {
            return Err(Error::Space { needed: der.len(), reserved: self.reserved() });
        }
        hex_encode_into(&mut self.bytes[self.hole.0 + 1..], der);
        Ok(self.bytes)
    }
}

fn placeholder_dictionary(reserve: usize) -> Dictionary {
    let range = Object::Integer(RANGE_PLACEHOLDER);
    dictionary! {
        "Filter" => "Adobe.PPKLite",
        "ByteRange" => vec![Object::Integer(0), range.clone(), range.clone(), range],
        "Contents" => Object::String(vec![0u8; reserve], StringFormat::Hexadecimal),
    }
}

fn next_field_name(existing: &[Field], prefix: &str) -> String {
    (1..)
        .map(|index| format!("{prefix}{index}"))
        .find(|candidate| !existing.iter().any(|field| &field.name == candidate))
        .expect("an unused name")
}

/// Adds `/Extensions /ESIC` (the PAdES extension of PDF 1.7) unless present or the file is 2.0.
fn mark_pades_extension(document: &Document, version: &str, catalog: &mut Dictionary) {
    if version >= "2.0" {
        return;
    }
    let mut extensions = match catalog.get(b"Extensions") {
        Ok(Object::Dictionary(found)) => found.clone(),
        Ok(Object::Reference(id)) => document.get_dictionary(*id).cloned().unwrap_or_default(),
        _ => Dictionary::new(),
    };
    if !extensions.has(b"ESIC") {
        extensions.set("ESIC", dictionary! { "BaseVersion" => "1.7", "ExtensionLevel" => 5 });
        catalog.set("Extensions", extensions);
    }
}

/// The ids of the catalog and of the AcroForm, cloned into the new revision, with the AcroForm
/// made indirect.
fn editable_form(update: &mut IncrementalDocument) -> Result<(ObjectId, ObjectId)> {
    let broken = || Error::Pdf("the PDF's catalog could not be read".into());
    let catalog_id = update
        .get_prev_documents()
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(|_| broken())?;
    update.opt_clone_object_to_new_document(catalog_id).map_err(|_| broken())?;
    let existing = acro_form(update.get_prev_documents()).map(|(id, form)| (id, form.clone()));
    let form_id = match existing {
        Some((Some(id), _)) => {
            update.opt_clone_object_to_new_document(id).map_err(|_| broken())?;
            id
        }
        Some((None, inline)) => update.new_document.add_object(inline),
        None => update.new_document.add_object(dictionary! { "Fields" => Vec::<Object>::new() }),
    };
    update
        .new_document
        .get_dictionary_mut(catalog_id)
        .map_err(|_| broken())?
        .set("AcroForm", form_id);
    Ok((catalog_id, form_id))
}

/// Appends `item` to the array under `key` in `owner`, whether the array is inline, indirect or
/// absent.
fn append_reference(
    update: &mut IncrementalDocument,
    owner: ObjectId,
    key: &[u8],
    item: ObjectId,
) -> Result<()> {
    let broken = || Error::Pdf("the PDF's form or page structure could not be updated".into());
    update.opt_clone_object_to_new_document(owner).map_err(|_| broken())?;
    let existing =
        update.new_document.get_dictionary(owner).map_err(|_| broken())?.get(key).ok().cloned();
    match existing {
        Some(Object::Reference(array)) => {
            update.opt_clone_object_to_new_document(array).map_err(|_| broken())?;
            update
                .new_document
                .get_object_mut(array)
                .and_then(Object::as_array_mut)
                .map_err(|_| broken())?
                .push(Object::Reference(item));
        }
        Some(Object::Array(mut items)) => {
            items.push(Object::Reference(item));
            update.new_document.get_dictionary_mut(owner).map_err(|_| broken())?.set(key, items);
        }
        _ => {
            update
                .new_document
                .get_dictionary_mut(owner)
                .map_err(|_| broken())?
                .set(key, vec![Object::Reference(item)]);
        }
    }
    Ok(())
}

/// What the new revision's signature dictionary is.
pub(crate) enum Placeholder<'a> {
    Signature(&'a SignatureOptions),
    DocumentTimestamp,
}

/// Adds a signature (or document time-stamp) revision with `reserve` bytes for its DER.
pub(crate) fn prepare(pdf: &[u8], placeholder: Placeholder, reserve: usize) -> Result<PreparedPdf> {
    if reserve == 0 || reserve > MAXIMUM_CONTENTS {
        return Err(Error::Pdf("the reserved signature size is out of bounds".into()));
    }
    let document = load_for_update(pdf)?;
    let existing = fields(&document);
    let current = restrictions(&document);

    let mut signature = placeholder_dictionary(reserve);
    let options = match placeholder {
        Placeholder::Signature(options) => {
            if current.certification == Some(DocMdpPermission::NoChanges) {
                return Err(Error::Pdf("the document is certified with no changes allowed".into()));
            }
            if options.certify.is_some() && (current.certification.is_some() || current.signed > 0)
            {
                return Err(Error::Pdf(
                    "a certification signature must be the first signature".into(),
                ));
            }
            signature.set("Type", name("Sig"));
            signature.set("SubFilter", name("ETSI.CAdES.detached"));
            signature.set("M", pdf_date(options.signing_time.unwrap_or_else(clock::now)));
            for (key, value) in [
                ("Name", &options.name),
                ("Reason", &options.reason),
                ("Location", &options.location),
                ("ContactInfo", &options.contact_info),
            ] {
                if let Some(value) = value {
                    if value.encode_utf16().count() > 1_000 {
                        return Err(Error::Pdf(format!("/{key} is too long")));
                    }
                    signature.set(key, text_string(value));
                }
            }
            signature.set("Prop_Build", dictionary! {
                "App" => dictionary! { "Name" => "Pressjet", "REx" => text_string(env!("CARGO_PKG_VERSION")) },
            });
            let mut references = Vec::new();
            if let Some(permission) = options.certify {
                references.push(Object::Dictionary(dictionary! {
                    "Type" => "SigRef",
                    "TransformMethod" => "DocMDP",
                    "TransformParams" => dictionary! {
                        "Type" => "TransformParams", "P" => permission as i64, "V" => "1.2",
                    },
                }));
            }
            if let Some(lock) = &options.lock {
                let mut params = lock.dictionary("TransformParams");
                params.set("V", name("1.2"));
                references.push(Object::Dictionary(dictionary! {
                    "Type" => "SigRef", "TransformMethod" => "FieldMDP", "TransformParams" => params,
                }));
            }
            if !references.is_empty() {
                signature.set("Reference", references);
            }
            Some(options)
        }
        Placeholder::DocumentTimestamp => {
            signature.set("Type", name("DocTimeStamp"));
            signature.set("SubFilter", name("ETSI.RFC3161"));
            None
        }
    };

    let target = match options.and_then(|options| options.field.as_deref()) {
        Some(requested) => existing.iter().find(|field| field.name == requested),
        None => None,
    };
    if let Some(field) = target {
        if !field.is_signature() {
            return Err(Error::Pdf(format!("the field {} is not a signature field", field.name)));
        }
        if field.value.is_some() {
            return Err(Error::Pdf(format!("the field {} is already signed", field.name)));
        }
        if current.locks.iter().any(|lock| lock.locks(&field.name)) {
            return Err(Error::Pdf(format!(
                "the field {} is locked by an earlier signature",
                field.name
            )));
        }
        if field.widgets.is_empty() {
            return Err(Error::Pdf(format!("the field {} has no widget", field.name)));
        }
    }

    let pages = document.get_pages();
    let version = document.version.clone();
    let mut update = IncrementalDocument::create_from(pdf.to_vec(), document);
    let signature_id = update.new_document.add_object(signature);
    let (catalog_id, form_id) = editable_form(&mut update)?;

    let visible = options.and_then(|options| options.visible.as_ref());
    let page_id = match visible {
        Some(visible) => Some(
            *pages
                .get(&u32::try_from(visible.page).unwrap_or(u32::MAX))
                .ok_or_else(|| Error::Pdf("the signature page does not exist".into()))?,
        ),
        None => None,
    };
    let appearance = match visible {
        Some(visible) => Some(build_appearance(&mut update.new_document, visible)?),
        None => None,
    };

    match target {
        Some(field) => {
            let widget = field.widgets[0];
            update
                .opt_clone_object_to_new_document(field.id)
                .map_err(|_| Error::Pdf("the field could not be updated".into()))?;
            let field_dict = update
                .new_document
                .get_dictionary_mut(field.id)
                .map_err(|_| Error::Pdf("the field could not be updated".into()))?;
            field_dict.set("V", signature_id);
            if let Some(lock) = options.and_then(|options| options.lock.as_ref()) {
                field_dict.set("Lock", lock.dictionary("SigFieldLock"));
            }
            if let (Some(visible), Some(appearance)) = (visible, appearance) {
                update
                    .opt_clone_object_to_new_document(widget)
                    .map_err(|_| Error::Pdf("the widget could not be updated".into()))?;
                let widget_dict = update
                    .new_document
                    .get_dictionary_mut(widget)
                    .map_err(|_| Error::Pdf("the widget could not be updated".into()))?;
                widget_dict.set(
                    "Rect",
                    visible
                        .rect
                        .iter()
                        .map(|value| Object::Real(*value as f32))
                        .collect::<Vec<_>>(),
                );
                widget_dict.set("AP", dictionary! { "N" => appearance });
            }
        }
        None => {
            let prefix = if options.is_some() { "Signature" } else { "Timestamp" };
            let field_name = options
                .and_then(|options| options.field.clone())
                .unwrap_or_else(|| next_field_name(&existing, prefix));
            if field_name.is_empty() || field_name.contains('.') || field_name.len() > 255 {
                return Err(Error::Pdf(
                    "a signature field name must be 1-255 characters without periods".into(),
                ));
            }
            let page = match page_id {
                Some(page) => page,
                None => *pages.get(&1).ok_or_else(|| Error::Pdf("the PDF has no pages".into()))?,
            };
            let rect = visible.map_or(vec![Object::Integer(0); 4], |visible| {
                visible.rect.iter().map(|value| Object::Real(*value as f32)).collect()
            });
            let mut widget = dictionary! {
                "Type" => "Annot",
                "Subtype" => "Widget",
                "FT" => "Sig",
                "T" => text_string(&field_name),
                "V" => signature_id,
                "F" => 132,
                "P" => page,
                "Rect" => rect,
            };
            if let Some(appearance) = appearance {
                widget.set("AP", dictionary! { "N" => appearance });
            }
            if let Some(lock) = options.and_then(|options| options.lock.as_ref()) {
                widget.set("Lock", lock.dictionary("SigFieldLock"));
            }
            let widget_id = update.new_document.add_object(widget);
            append_reference(&mut update, page, b"Annots", widget_id)?;
            append_reference(&mut update, form_id, b"Fields", widget_id)?;
        }
    }

    let form = update
        .new_document
        .get_dictionary_mut(form_id)
        .map_err(|_| Error::Pdf("the form could not be updated".into()))?;
    let flags = form.get(b"SigFlags").and_then(Object::as_i64).unwrap_or(0);
    form.set("SigFlags", flags | 3);
    let catalog = update
        .new_document
        .get_dictionary_mut(catalog_id)
        .map_err(|_| Error::Pdf("the catalog could not be updated".into()))?;
    if options.is_some_and(|options| options.certify.is_some()) {
        catalog.set("Perms", dictionary! { "DocMDP" => signature_id });
    }
    let mut catalog_copy = catalog.clone();
    mark_pades_extension(update.get_prev_documents(), &version, &mut catalog_copy);
    *update
        .new_document
        .get_dictionary_mut(catalog_id)
        .map_err(|_| Error::Pdf("the catalog could not be updated".into()))? = catalog_copy;

    let mut bytes = Vec::with_capacity(pdf.len() + reserve * 2 + 8192);
    update
        .save_to(&mut bytes)
        .map_err(|_| Error::Pdf("the signature revision could not be written".into()))?;
    if !bytes.starts_with(pdf) {
        return Err(Error::Pdf("the earlier revisions could not be preserved".into()));
    }
    locate_hole(bytes, pdf.len(), reserve)
}

/// Finds this revision's placeholders after `start` and writes the real byte range.
fn locate_hole(mut bytes: Vec<u8>, start: usize, reserve: usize) -> Result<PreparedPdf> {
    let missing = || Error::Pdf("the signature placeholders could not be located".into());
    let mut hole = vec![b'0'; reserve * 2 + 2];
    hole[0] = b'<';
    hole[reserve * 2 + 1] = b'>';
    let hole_start = start + unique_offset(&bytes[start..], &hole).ok_or_else(missing)?;
    let hole_end = hole_start + hole.len();
    let marker = format!("{RANGE_PLACEHOLDER} {RANGE_PLACEHOLDER} {RANGE_PLACEHOLDER}");
    let range_start =
        start + unique_offset(&bytes[start..], marker.as_bytes()).ok_or_else(missing)?;
    // The range must precede the hole's object end and follow `/ByteRange[0 `.
    if find(&bytes[..range_start], b"ByteRange", start).is_none() {
        return Err(missing());
    }
    let range = format!("{hole_start} {hole_end} {}", bytes.len() - hole_end);
    if range.len() > marker.len() {
        return Err(missing());
    }
    let padded = format!("{range:<width$}", width = marker.len());
    bytes[range_start..range_start + marker.len()].copy_from_slice(padded.as_bytes());
    Ok(PreparedPdf { bytes, hole: (hole_start, hole_end) })
}

/// Signature preparation for an external signer: the returned PDF's
/// [`PreparedPdf::digest`] is what a CMS must sign, and [`PreparedPdf::embed`] completes it.
pub fn prepare_signature(
    pdf: &[u8],
    options: &SignatureOptions,
    reserve: usize,
) -> Result<PreparedPdf> {
    prepare(pdf, Placeholder::Signature(options), reserve)
}

/// Re-opens a signed PDF's hole, to write a different CMS of the same signature (for example
/// with an added time-stamp) without changing a single covered byte.
pub(crate) fn reopen(bytes: Vec<u8>, hole: (usize, usize)) -> Result<PreparedPdf> {
    let valid = bytes.get(hole.0) == Some(&b'<')
        && hole.1 >= hole.0 + 2
        && bytes.get(hole.1 - 1) == Some(&b'>');
    if !valid {
        return Err(Error::Pdf("the signature's /Contents could not be located".into()));
    }
    let mut prepared = PreparedPdf { bytes, hole };
    // Clear the old value so a shorter one leaves no trailing bytes.
    let length = prepared.hole.1 - prepared.hole.0 - 2;
    prepared.bytes[prepared.hole.0 + 1..prepared.hole.0 + 1 + length].fill(b'0');
    Ok(prepared)
}
