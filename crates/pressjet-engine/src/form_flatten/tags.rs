//! Replace widget object references with page marked-content references in place.

use std::collections::{BTreeMap, HashMap, HashSet};

use lopdf::{Dictionary, Document, Object, ObjectId, dictionary};

use crate::acroform::{FormError, Result, optional};

use super::Paint;

const INVALID: FormError = FormError::InvalidForm;
const UNSUPPORTED: FormError = FormError::UnsupportedForm;

pub(super) struct Tree {
    root: ObjectId,
    entries: BTreeMap<i64, Object>,
    page_keys: HashMap<ObjectId, i64>,
    next_key: i64,
}

pub(super) struct Mark {
    tag: ObjectId,
    pub mcid: i64,
    attributes: Dictionary,
}

impl Tree {
    pub(super) fn read(document: &Document, remaining: &mut usize) -> Result<Option<Self>> {
        let catalog = document.catalog().map_err(|_| FormError::InvalidPdf)?;
        let Ok(root) = catalog.get(b"StructTreeRoot") else { return Ok(None) };
        let root = root.as_reference().map_err(|_| UNSUPPORTED)?;
        let dictionary = document.get_dictionary(root).map_err(|_| INVALID)?;
        let mut entries = BTreeMap::new();
        let mut visited = HashSet::new();
        if let Ok(tree) = dictionary.get(b"ParentTree") {
            read_entries(document, tree, &mut entries, &mut visited, remaining, 0)?;
        }
        let next = entries.last_key_value().map_or(0, |(key, _)| key + 1);
        let declared = optional(document, dictionary, b"ParentTreeNextKey")?
            .map(Object::as_i64)
            .transpose()
            .map_err(|_| INVALID)?
            .unwrap_or(0);
        if !(0..=i64::from(i32::MAX)).contains(&declared) {
            return Err(INVALID);
        }
        Ok(Some(Self { root, entries, page_keys: HashMap::new(), next_key: next.max(declared) }))
    }

    pub(super) fn prepare(
        &mut self,
        document: &Document,
        page: ObjectId,
        id: ObjectId,
        widget: &Dictionary,
    ) -> Result<Mark> {
        let key = widget.get(b"StructParent").and_then(Object::as_i64).map_err(|_| UNSUPPORTED)?;
        let tag = self.entries.remove(&key).ok_or(INVALID)?.as_reference().map_err(|_| INVALID)?;
        let structure = document.get_dictionary(tag).map_err(|_| INVALID)?;
        if structure.get(b"S").and_then(Object::as_name).ok() != Some(b"Form") {
            return Err(UNSUPPORTED);
        }
        let item = optional(document, structure, b"K")?.ok_or(INVALID)?;
        let item = match item {
            Object::Array(items) => {
                let [item] = items.as_slice() else { return Err(UNSUPPORTED) };
                document.dereference(item).map_err(|_| INVALID)?.1
            }
            item => item,
        };
        let item = item.as_dict().map_err(|_| UNSUPPORTED)?;
        if item.get(b"Type").and_then(Object::as_name).ok() != Some(b"OBJR")
            || item.get(b"Obj").and_then(Object::as_reference).ok() != Some(id)
        {
            return Err(INVALID);
        }
        for (dictionary, key) in [(item, b"Pg".as_slice()), (structure, b"Pg"), (widget, b"P")] {
            if let Ok(reference) = dictionary.get(key)
                && reference.as_reference().ok() != Some(page)
            {
                return Err(INVALID);
            }
        }
        let attributes = print_field(document, widget)?;
        let page_key = self.page_key(document, page)?;
        let parents = self
            .entries
            .get_mut(&page_key)
            .and_then(|value| value.as_array_mut().ok())
            .ok_or(INVALID)?;
        let mcid = i64::try_from(parents.len()).map_err(|_| FormError::LimitExceeded)?;
        parents.push(Object::Reference(tag));
        Ok(Mark { tag, mcid, attributes })
    }

    fn page_key(&mut self, document: &Document, page: ObjectId) -> Result<i64> {
        if let Some(&key) = self.page_keys.get(&page) {
            return Ok(key);
        }
        let dictionary = document.get_dictionary(page).map_err(|_| FormError::InvalidPdf)?;
        let key = if let Some(key) = optional(document, dictionary, b"StructParents")? {
            let key = key.as_i64().map_err(|_| INVALID)?;
            if self.page_keys.values().any(|previous| *previous == key) {
                return Err(INVALID);
            }
            let entry = self.entries.get_mut(&key).ok_or(INVALID)?;
            if let Object::Reference(_) = entry {
                *entry = document.dereference(entry).map_err(|_| INVALID)?.1.clone();
            }
            entry.as_array().map_err(|_| INVALID)?;
            key
        } else {
            let key = self.next_key;
            if key >= i64::from(i32::MAX) {
                return Err(FormError::LimitExceeded);
            }
            self.next_key += 1;
            self.entries.insert(key, Object::Array(Vec::new()));
            key
        };
        self.page_keys.insert(page, key);
        Ok(key)
    }

    pub(super) fn apply(
        &self,
        document: &mut Document,
        page: ObjectId,
        paints: &[Paint],
    ) -> Result<()> {
        if let Some(&key) = self.page_keys.get(&page) {
            document
                .get_dictionary_mut(page)
                .map_err(|_| FormError::InvalidPdf)?
                .set("StructParents", key);
        }
        for mark in paints.iter().filter_map(|paint| paint.mark.as_ref()) {
            let existing = document.get_dictionary(mark.tag).map_err(|_| INVALID)?;
            let mut attributes = match optional(document, existing, b"A")? {
                None => Vec::new(),
                Some(Object::Dictionary(_)) => {
                    vec![existing.get(b"A").map_err(|_| INVALID)?.clone()]
                }
                Some(Object::Array(entries)) => entries.clone(),
                _ => return Err(INVALID),
            };
            attributes.push(mark.attributes.clone().into());
            let tag = document.get_dictionary_mut(mark.tag).map_err(|_| INVALID)?;
            tag.set(
                "A",
                if attributes.len() == 1 {
                    attributes.pop().unwrap()
                } else {
                    Object::Array(attributes)
                },
            );
            tag.set("K", dictionary! {"Type" => "MCR", "Pg" => page, "MCID" => mark.mcid});
            tag.remove(b"Alt");
        }
        Ok(())
    }

    pub(super) fn write(self, document: &mut Document) -> Result<()> {
        if self.page_keys.is_empty() {
            return Ok(());
        }
        let nums: Vec<Object> =
            self.entries.into_iter().flat_map(|(key, value)| [key.into(), value]).collect();
        let root = document.get_dictionary_mut(self.root).map_err(|_| INVALID)?;
        root.set("ParentTree", dictionary! {"Nums" => nums});
        root.set("ParentTreeNextKey", self.next_key);
        Ok(())
    }
}

fn read_entries(
    document: &Document,
    source: &Object,
    output: &mut BTreeMap<i64, Object>,
    visited: &mut HashSet<ObjectId>,
    remaining: &mut usize,
    depth: usize,
) -> Result<()> {
    let (id, value) = document.dereference(source).map_err(|_| INVALID)?;
    if depth >= 32 || id.is_some_and(|id| !visited.insert(id)) {
        return Err(INVALID);
    }
    *remaining = remaining.checked_sub(1).ok_or(FormError::LimitExceeded)?;
    let dictionary = value.as_dict().map_err(|_| INVALID)?;
    match (optional(document, dictionary, b"Nums")?, optional(document, dictionary, b"Kids")?) {
        (Some(nums), None) => {
            let nums = nums.as_array().map_err(|_| INVALID)?;
            let (pairs, []) = nums.as_chunks::<2>() else { return Err(INVALID) };
            *remaining = remaining.checked_sub(pairs.len()).ok_or(FormError::LimitExceeded)?;
            for [key, value] in pairs {
                let key = key.as_i64().map_err(|_| INVALID)?;
                if !(0..i64::from(i32::MAX)).contains(&key) || output.contains_key(&key) {
                    return Err(INVALID);
                }
                output.insert(key, value.clone());
            }
        }
        (None, Some(kids)) => {
            for child in kids.as_array().map_err(|_| INVALID)? {
                read_entries(document, child, output, visited, remaining, depth + 1)?;
            }
        }
        _ => return Err(INVALID),
    }
    Ok(())
}

fn print_field(document: &Document, widget: &Dictionary) -> Result<Dictionary> {
    let mut field = widget;
    let (mut kind, mut flags, mut tooltip, mut name) = (None, None, None, None);
    let mut seen = HashSet::new();
    loop {
        kind = kind.or(optional(document, field, b"FT")?);
        flags = flags.or(optional(document, field, b"Ff")?);
        tooltip = tooltip.or(optional(document, field, b"TU")?);
        name = name.or(optional(document, field, b"T")?);
        let Ok(parent) = field.get(b"Parent") else { break };
        let id = parent.as_reference().map_err(|_| INVALID)?;
        if seen.len() >= 64 || !seen.insert(id) {
            return Err(INVALID);
        }
        field = document.get_dictionary(id).map_err(|_| INVALID)?;
    }
    let flags = flags.map(Object::as_i64).transpose().map_err(|_| INVALID)?.unwrap_or(0);
    let pdf2 = document.version == "2.0"
        || document
            .catalog()
            .and_then(|catalog| catalog.get(b"Version"))
            .and_then(Object::as_name)
            .ok()
            == Some(b"2.0");
    let role = match kind.and_then(|kind| kind.as_name().ok()) {
        Some(b"Btn") if flags & (1 << 16) != 0 => "pb",
        Some(b"Btn") if flags & (1 << 15) != 0 => "rb",
        Some(b"Btn") => "cb",
        Some(b"Ch") if pdf2 && flags & (1 << 17) == 0 => "lb",
        Some(b"Tx" | b"Ch" | b"Sig") => "tv",
        _ => return Err(UNSUPPORTED),
    };
    let desc = optional(document, widget, b"Contents")?.or(tooltip).or(name).ok_or(UNSUPPORTED)?;
    let mut attributes = dictionary! {"O" => "PrintField", "Role" => role, "Desc" => desc.clone()};
    if matches!(role, "cb" | "rb") {
        let on = widget.get(b"AS").and_then(Object::as_name).map_err(|_| INVALID)? != b"Off";
        attributes.set(if pdf2 { "Checked" } else { "checked" }, if on { "on" } else { "off" });
    }
    Ok(attributes)
}
