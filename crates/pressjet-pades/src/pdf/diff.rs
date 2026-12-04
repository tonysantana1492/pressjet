//! What changed after a signature: every object of the final file is compared with the revision
//! the signature covers, and each change is classified by what it is allowed to be.
//!
//! This is the defence against incremental saving and shadow attacks (Mladenov et al., 2019;
//! Mainka et al., 2021): a later revision that redefines page content, resources, the catalog or
//! a locked field is reported as [`ModificationLevel::Other`], whatever the signature's
//! cryptography says.

use std::collections::{HashMap, HashSet};

use lopdf::{Dictionary, Document, Object, ObjectId};

use super::fields::{Field, acro_form, fields};
use super::prepare::FieldLock;
use crate::error::{Error, Result};

/// How far the changes after a signature go, from harmless to arbitrary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ModificationLevel {
    None,
    /// Validation data (DSS) and document time-stamps.
    ValidationData,
    /// New signatures in signature fields, with their appearances.
    Signatures,
    /// Values of existing form fields.
    FormFilling,
    /// Annotations other than form widgets.
    Annotations,
    /// Anything else: page content, resources, structure, locked fields.
    Other,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Modifications {
    pub level: ModificationLevel,
    pub details: Vec<String>,
}

const MAXIMUM_REACHABLE: usize = 200_000;

fn is_bookkeeping(object: &Object) -> bool {
    let kind = match object {
        Object::Stream(stream) => stream.dict.get(b"Type").and_then(Object::as_name).ok(),
        _ => None,
    };
    matches!(kind, Some(b"XRef" | b"ObjStm"))
}

fn dictionary_of(object: &Object) -> Option<&Dictionary> {
    match object {
        Object::Dictionary(found) => Some(found),
        Object::Stream(stream) => Some(&stream.dict),
        _ => None,
    }
}

/// Every object reachable from `roots`, following references.
fn reachable(
    document: &Document,
    roots: impl IntoIterator<Item = Object>,
    skip_keys: &[&[u8]],
) -> HashSet<ObjectId> {
    let mut seen = HashSet::new();
    let mut pending: Vec<Object> = roots.into_iter().collect();
    while let Some(object) = pending.pop() {
        if seen.len() >= MAXIMUM_REACHABLE {
            break;
        }
        match object {
            Object::Reference(id) => {
                if seen.insert(id)
                    && let Ok(found) = document.get_object(id)
                {
                    pending.push(found.clone());
                }
            }
            Object::Array(items) => pending.extend(items),
            Object::Dictionary(entries) => pending.extend(
                entries
                    .iter()
                    .filter(|(key, _)| !skip_keys.contains(&key.as_slice()))
                    .map(|(_, value)| value.clone()),
            ),
            Object::Stream(stream) => pending.extend(
                stream
                    .dict
                    .iter()
                    .filter(|(key, _)| !skip_keys.contains(&key.as_slice()))
                    .map(|(_, value)| value.clone()),
            ),
            _ => {}
        }
    }
    seen
}

/// Keys whose values differ between two dictionaries, including added and removed ones.
fn changed_keys(old: &Dictionary, new: &Dictionary) -> Vec<Vec<u8>> {
    let mut keys: Vec<Vec<u8>> = new
        .iter()
        .filter(|(key, value)| old.get(key).ok() != Some(*value))
        .map(|(key, _)| key.clone())
        .collect();
    keys.extend(old.iter().filter(|(key, _)| !new.has(key)).map(|(key, _)| key.clone()));
    keys
}

fn references(object: Option<&Object>, document: &Document) -> Vec<ObjectId> {
    let items = match object {
        Some(Object::Array(items)) => items.clone(),
        Some(Object::Reference(id)) => document
            .get_object(*id)
            .ok()
            .and_then(|found| found.as_array().ok().cloned())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    items.iter().filter_map(|item| item.as_reference().ok()).collect()
}

struct Recorder {
    level: ModificationLevel,
    details: Vec<String>,
}

impl Recorder {
    fn note(&mut self, level: ModificationLevel, detail: String) {
        self.level = self.level.max(level);
        if self.details.len() < 50 {
            self.details.push(detail);
        }
    }
}

/// Classifies the changes made to `bytes` after the revision ending at `signed_end`. `locks` are
/// the FieldMDP locks of that signature and of the ones before it.
pub fn analyse(bytes: &[u8], signed_end: usize, locks: &[FieldLock]) -> Result<Modifications> {
    let mut recorder = Recorder { level: ModificationLevel::None, details: Vec::new() };
    if signed_end >= bytes.len() {
        return Ok(Modifications { level: recorder.level, details: recorder.details });
    }
    let unreadable = || Error::Pdf("a revision could not be parsed".into());
    let signed = Document::load_mem(&bytes[..signed_end]).map_err(|_| unreadable())?;
    let full = Document::load_mem(bytes).map_err(|_| unreadable())?;

    let root =
        |document: &Document| document.trailer.get(b"Root").and_then(Object::as_reference).ok();
    let catalog_id = root(&full);
    if root(&signed) != catalog_id || catalog_id.is_none() {
        recorder.note(ModificationLevel::Other, "the document catalog was replaced".into());
        return Ok(Modifications { level: recorder.level, details: recorder.details });
    }
    let catalog_id = catalog_id.expect("checked above");
    if full.trailer.has(b"Encrypt") != signed.trailer.has(b"Encrypt") {
        recorder.note(ModificationLevel::Other, "encryption was added or removed".into());
    }
    let info_id = full.trailer.get(b"Info").and_then(Object::as_reference).ok();

    // Roles of objects in the final file.
    let final_fields = fields(&full);
    let signed_fields: HashMap<ObjectId, Field> =
        fields(&signed).into_iter().map(|field| (field.id, field)).collect();
    let mut field_of: HashMap<ObjectId, &Field> = HashMap::new();
    for field in &final_fields {
        field_of.insert(field.id, field);
        for widget in &field.widgets {
            field_of.insert(*widget, field);
        }
    }
    let locked = |field: &Field| locks.iter().any(|lock| lock.locks(&field.name));
    // A field holding a document time-stamp is validation data, not a signature.
    let timestamp_field = |field: &Field| {
        field.signature(&full).and_then(|id| full.get_dictionary(id).ok()).is_some_and(|value| {
            value.get(b"Type").and_then(Object::as_name).is_ok_and(|kind| kind == b"DocTimeStamp")
        })
    };
    let added_field_level = |field: &Field| {
        if timestamp_field(field) {
            ModificationLevel::ValidationData
        } else {
            ModificationLevel::Signatures
        }
    };
    let form_id = acro_form(&full).and_then(|(id, _)| id);
    let dss = full
        .catalog()
        .ok()
        .and_then(|catalog| catalog.get(b"DSS").ok().cloned())
        .map(|dss| reachable(&full, [dss], &[]))
        .unwrap_or_default();
    let appearance_of = |ids: &mut dyn Iterator<Item = ObjectId>| -> HashSet<ObjectId> {
        let roots: Vec<Object> = ids
            .filter_map(|id| full.get_dictionary(id).ok())
            .filter_map(|annotation| annotation.get(b"AP").ok().cloned())
            .collect();
        reachable(&full, roots, &[b"Parent", b"P"])
    };
    let signature_widgets: Vec<ObjectId> = final_fields
        .iter()
        .filter(|field| field.is_signature())
        .flat_map(|field| field.widgets.clone())
        .collect();
    let form_widgets: Vec<ObjectId> = final_fields
        .iter()
        .filter(|field| !field.is_signature())
        .flat_map(|field| field.widgets.clone())
        .collect();
    let signature_appearances = appearance_of(&mut signature_widgets.iter().copied());
    let form_appearances = appearance_of(&mut form_widgets.iter().copied());
    let pages: HashSet<ObjectId> = full.get_pages().into_values().collect();
    let page_annotations: HashSet<ObjectId> = pages
        .iter()
        .filter_map(|page| full.get_dictionary(*page).ok())
        .flat_map(|page| references(page.get(b"Annots").ok(), &full))
        .collect();
    let annotation_appearances = appearance_of(
        &mut page_annotations.iter().copied().filter(|id| !field_of.contains_key(id)),
    );
    let annots_arrays: HashSet<ObjectId> = pages
        .iter()
        .filter_map(|page| full.get_dictionary(*page).ok())
        .filter_map(|page| page.get(b"Annots").and_then(Object::as_reference).ok())
        .collect();
    let live = reachable(
        &full,
        [Object::Reference(catalog_id)].into_iter().chain(info_id.map(Object::Reference)),
        &[],
    );

    // An array of annotation references changed from `old` to `new`.
    let annotation_list = |recorder: &mut Recorder, old: Vec<ObjectId>, new: Vec<ObjectId>| {
        for added in new.iter().filter(|id| !old.contains(id)) {
            match field_of.get(added) {
                Some(field) if field.is_signature() => recorder.note(
                    added_field_level(field),
                    format!("signature field {} was added", field.name),
                ),
                Some(field) => recorder
                    .note(ModificationLevel::Other, format!("form field {} was added", field.name)),
                None => recorder.note(
                    ModificationLevel::Annotations,
                    format!("annotation {} {} was added", added.0, added.1),
                ),
            }
        }
        for removed in old.iter().filter(|id| !new.contains(id)) {
            let level = if signed_fields.values().any(|field| field.widgets.contains(removed)) {
                ModificationLevel::Other
            } else {
                ModificationLevel::Annotations
            };
            recorder.note(level, format!("annotation {} {} was removed", removed.0, removed.1));
        }
    };

    for (&id, new) in &full.objects {
        if is_bookkeeping(new) {
            continue;
        }
        let old = signed.objects.get(&id);
        if old == Some(new) {
            continue;
        }
        let new_dictionary = dictionary_of(new);
        let kind =
            new_dictionary.and_then(|entries| entries.get(b"Type").and_then(Object::as_name).ok());
        let describe = |what: &str| format!("{what} ({} {})", id.0, id.1);

        if dss.contains(&id) {
            recorder.note(ModificationLevel::ValidationData, describe("validation data"));
        } else if matches!(kind, Some(b"DocTimeStamp")) && old.is_none() {
            recorder.note(ModificationLevel::ValidationData, describe("a document time-stamp"));
        } else if (matches!(kind, Some(b"Sig"))
            || new_dictionary.is_some_and(|entries| entries.has(b"ByteRange")))
            && old.is_none()
        {
            recorder.note(ModificationLevel::Signatures, describe("a signature"));
        } else if new_dictionary.is_some_and(|entries| entries.has(b"ByteRange")) {
            recorder.note(
                ModificationLevel::Other,
                describe("an existing signature dictionary changed"),
            );
        } else if id == catalog_id {
            let old = old.and_then(dictionary_of).cloned().unwrap_or_default();
            for key in
                changed_keys(&old, new_dictionary.cloned().as_ref().unwrap_or(&Dictionary::new()))
            {
                match key.as_slice() {
                    b"DSS" | b"Extensions" => recorder.note(
                        ModificationLevel::ValidationData,
                        "the catalog gained validation data".into(),
                    ),
                    b"AcroForm" => recorder
                        .note(ModificationLevel::Signatures, "the catalog gained a form".into()),
                    b"Metadata" => recorder.note(
                        ModificationLevel::Signatures,
                        "the document metadata changed".into(),
                    ),
                    other => recorder.note(
                        ModificationLevel::Other,
                        format!("the catalog's /{} changed", String::from_utf8_lossy(other)),
                    ),
                }
            }
        } else if Some(id) == form_id {
            let old_form = old.and_then(dictionary_of).cloned().unwrap_or_default();
            let new_form = new_dictionary.cloned().unwrap_or_default();
            for key in changed_keys(&old_form, &new_form) {
                match key.as_slice() {
                    b"Fields" => {
                        let before = references(old_form.get(b"Fields").ok(), &signed);
                        let after = references(new_form.get(b"Fields").ok(), &full);
                        for added in after.iter().filter(|id| !before.contains(id)) {
                            match field_of.get(added) {
                                Some(field) if field.is_signature() => recorder.note(
                                    added_field_level(field),
                                    format!("signature field {} was added", field.name),
                                ),
                                _ => recorder.note(
                                    ModificationLevel::Other,
                                    "a form field was added".into(),
                                ),
                            }
                        }
                        if before.iter().any(|id| !after.contains(id)) {
                            recorder
                                .note(ModificationLevel::Other, "a form field was removed".into());
                        }
                    }
                    b"SigFlags" => recorder.note(
                        ModificationLevel::ValidationData,
                        "the form's signature flags changed".into(),
                    ),
                    b"DR" | b"DA" | b"NeedAppearances" => recorder.note(
                        ModificationLevel::FormFilling,
                        "the form's appearance defaults changed".into(),
                    ),
                    other => recorder.note(
                        ModificationLevel::Other,
                        format!("the form's /{} changed", String::from_utf8_lossy(other)),
                    ),
                }
            }
        } else if pages.contains(&id) {
            let old_page = old.and_then(dictionary_of).cloned().unwrap_or_default();
            let new_page = new_dictionary.cloned().unwrap_or_default();
            for key in changed_keys(&old_page, &new_page) {
                if key == b"Annots" {
                    let before = references(old_page.get(b"Annots").ok(), &signed);
                    let after = references(new_page.get(b"Annots").ok(), &full);
                    annotation_list(&mut recorder, before, after);
                } else {
                    recorder.note(
                        ModificationLevel::Other,
                        format!(
                            "page object {} {} changed its /{}",
                            id.0,
                            id.1,
                            String::from_utf8_lossy(&key)
                        ),
                    );
                }
            }
        } else if annots_arrays.contains(&id) {
            let before = old
                .and_then(|old| old.as_array().ok())
                .map(|items| items.iter().filter_map(|item| item.as_reference().ok()).collect())
                .unwrap_or_default();
            let after = new
                .as_array()
                .map(|items| items.iter().filter_map(|item| item.as_reference().ok()).collect())
                .unwrap_or_default();
            annotation_list(&mut recorder, before, after);
        } else if let Some(field) = field_of.get(&id) {
            let is_field = field.id == id;
            let Some(old_entries) = old.and_then(dictionary_of) else {
                if field.is_signature() {
                    recorder.note(
                        added_field_level(field),
                        format!("signature field {} was added", field.name),
                    );
                } else {
                    recorder.note(
                        ModificationLevel::Other,
                        format!("form field {} was added", field.name),
                    );
                }
                continue;
            };
            let new_entries = new_dictionary.cloned().unwrap_or_default();
            for key in changed_keys(old_entries, &new_entries) {
                let appearance = matches!(key.as_slice(), b"AP" | b"AS" | b"MK");
                let value = is_field && key == b"V";
                let level = match (field.is_signature(), value || appearance) {
                    (_, false) => ModificationLevel::Other,
                    (true, true) if value && old_entries.has(b"V") => ModificationLevel::Other,
                    (true, true) => added_field_level(field),
                    (false, true) => ModificationLevel::FormFilling,
                };
                let level = if level != ModificationLevel::Other && locked(field) {
                    recorder.note(
                        ModificationLevel::Other,
                        format!("locked field {} changed", field.name),
                    );
                    continue;
                } else {
                    level
                };
                recorder.note(
                    level,
                    format!("field {} changed its /{}", field.name, String::from_utf8_lossy(&key)),
                );
            }
        } else if page_annotations.contains(&id) {
            recorder.note(ModificationLevel::Annotations, describe("an annotation changed"));
        } else if signature_appearances.contains(&id) && old.is_none() {
            recorder.note(ModificationLevel::Signatures, describe("a signature appearance"));
        } else if form_appearances.contains(&id) {
            recorder.note(ModificationLevel::FormFilling, describe("a form field appearance"));
        } else if annotation_appearances.contains(&id) {
            recorder.note(ModificationLevel::Annotations, describe("an annotation appearance"));
        } else if Some(id) == info_id {
            recorder.note(ModificationLevel::Signatures, "the document information changed".into());
        } else if old.is_none() && !live.contains(&id) {
            // An unreferenced new object changes nothing a reader shows.
        } else if old.is_none()
            && full
                .catalog()
                .ok()
                .and_then(|catalog| catalog.get(b"Metadata").and_then(Object::as_reference).ok())
                == Some(id)
        {
            recorder.note(ModificationLevel::Signatures, "the document metadata changed".into());
        } else {
            let what = if old.is_some() {
                "an existing object was redefined"
            } else {
                "an object was added"
            };
            recorder.note(ModificationLevel::Other, describe(what));
        }
    }
    for (&id, old) in &signed.objects {
        if !full.objects.contains_key(&id) && !is_bookkeeping(old) {
            recorder
                .note(ModificationLevel::Other, format!("object {} {} was deleted", id.0, id.1));
        }
    }
    Ok(Modifications { level: recorder.level, details: recorder.details })
}
