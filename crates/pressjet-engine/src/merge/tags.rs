//! Carry the logical structure alongside the page graph. PDF object references have already
//! been renumbered here, but parent-tree keys live in a separate, document-wide namespace.

use std::collections::{BTreeMap, HashSet};

use lopdf::{Dictionary, Document, Object, ObjectId, dictionary};

const INVALID: &str = "Invalid PDF structure tree";

#[derive(Default)]
pub(super) struct Tags {
    root: Option<ObjectId>,
    children: Vec<Object>,
    parents: Vec<Object>,
    roles: Dictionary,
    classes: Dictionary,
    ids: BTreeMap<Vec<u8>, Object>,
    namespaces: Vec<Object>,
    lexicons: Vec<Object>,
    files: Vec<Object>,
    language: Option<Object>,
    marked_inputs: usize,
}

#[derive(Default)]
pub(super) struct ParentKeys(BTreeMap<i64, i64>);

impl ParentKeys {
    pub(super) fn remap(&self, object: &mut Object) -> Result<(), &'static str> {
        // Keys may live on pages, annotations or content streams, including inline dictionaries.
        match object {
            Object::Stream(stream) => self.remap_dict(&mut stream.dict),
            Object::Dictionary(dictionary) => self.remap_dict(dictionary),
            Object::Array(items) => items.iter_mut().try_for_each(|item| self.remap(item)),
            _ => Ok(()),
        }
    }

    fn remap_dict(&self, dictionary: &mut Dictionary) -> Result<(), &'static str> {
        if !self.0.is_empty() {
            for key in [b"StructParent".as_slice(), b"StructParents"] {
                if let Ok(value) = dictionary.get_mut(key) {
                    let old = value.as_i64().map_err(|_| INVALID)?;
                    *value = Object::Integer(*self.0.get(&old).ok_or(INVALID)?);
                }
            }
            for (_, value) in dictionary.iter_mut() {
                self.remap(value)?;
            }
        }
        Ok(())
    }
}

impl Tags {
    /// Collect references to copy from this source and remap its page and object parent keys.
    pub(super) fn add(
        &mut self,
        source: &mut Document,
        target: &mut Document,
        pending: &mut Vec<ObjectId>,
    ) -> Result<ParentKeys, &'static str> {
        let catalog = source.catalog().map_err(|_| INVALID)?;
        let Some(tree) = optional(source, catalog, b"StructTreeRoot")? else {
            return Ok(ParentKeys::default());
        };
        let tree = tree.as_dict().map_err(|_| INVALID)?.clone();
        let marked = optional(source, catalog, b"MarkInfo")?
            .and_then(|info| info.as_dict().ok())
            .and_then(|info| info.get(b"Marked").and_then(Object::as_bool).ok())
            == Some(true);
        self.marked_inputs += usize::from(marked);
        let language = optional(source, catalog, b"Lang")?.cloned();
        if self.language.is_none() {
            self.language = language.clone();
        }

        let root = *self.root.get_or_insert_with(|| target.new_object_id());
        let parent_tree = number_tree(source, &tree)?;
        let mut keys = BTreeMap::new();
        for (old, value) in parent_tree {
            let new = i64::try_from(self.parents.len() / 2).map_err(|_| INVALID)?;
            keys.insert(old, new);
            super::references(&value, pending);
            self.parents.extend([new.into(), value]);
        }

        let roles = import_map(source, &tree, b"RoleMap", &mut self.roles, true, pending)?;
        let classes = import_map(source, &tree, b"ClassMap", &mut self.classes, false, pending)?;
        for (key, output) in [
            (b"Namespaces".as_slice(), &mut self.namespaces),
            (b"PronunciationLexicon", &mut self.lexicons),
            (b"AF", &mut self.files),
        ] {
            if let Some(value) = optional(source, &tree, key)? {
                let items = value.as_array().map_err(|_| INVALID)?;
                super::references(value, pending);
                output.extend_from_slice(items);
            }
        }

        let children = match optional(source, &tree, b"K")? {
            None => Vec::new(),
            Some(Object::Array(children)) => children.clone(),
            Some(_) => vec![tree.get(b"K").map_err(|_| INVALID)?.clone()],
        };
        let mut tags = Vec::new();
        for child in children {
            let id = child.as_reference().map_err(|_| INVALID)?;
            let tag = source.get_dictionary_mut(id).map_err(|_| INVALID)?;
            tag.set("P", root);
            if let Some(value) = &language
                && !tag.has(b"Lang")
            {
                tag.set("Lang", value.clone());
            }
            pending.push(id);
            tags.push(id);
            self.children.push(child);
        }

        // Structure element IDs are looked up by name. Duplicate IDs in otherwise unrelated
        // documents need distinct names in the combined ID tree.
        let mut seen = HashSet::new();
        let mut input_ids = BTreeMap::new();
        while let Some(id) = tags.pop() {
            if !seen.insert(id) {
                return Err(INVALID);
            }
            let tag = source.get_dictionary(id).map_err(|_| INVALID)?;
            if let Some(kids) = optional(source, tag, b"K")? {
                let items = match kids {
                    Object::Array(items) => items.as_slice(),
                    _ => std::slice::from_ref(tag.get(b"K").map_err(|_| INVALID)?),
                };
                for item in items.iter().rev() {
                    let (reference, item) = source.dereference(item).map_err(|_| INVALID)?;
                    if item.as_dict().is_ok_and(|dictionary| dictionary.has(b"S")) {
                        tags.push(reference.ok_or(INVALID)?);
                    }
                }
            }
            let tag = source.get_dictionary_mut(id).map_err(|_| INVALID)?;
            if !tag.has(b"NS") {
                rewrite_name(tag, b"S", &roles);
            }
            if let Ok(class) = tag.get_mut(b"C") {
                match class {
                    Object::Array(items) => {
                        items.iter_mut().for_each(|item| rename(item, &classes))
                    }
                    item => rename(item, &classes),
                }
            }
            if let Ok(Object::String(name, _)) = tag.get(b"ID")
                && input_ids.insert(name.clone(), id).is_some()
            {
                return Err(INVALID);
            }
        }
        let mut renamed_ids = BTreeMap::new();
        for (name, &id) in &input_ids {
            let imported = if self.ids.contains_key(name) {
                let replacement = unused(name, id.0, |key| {
                    self.ids.contains_key(key) || input_ids.contains_key(key)
                });
                let tag = source.get_dictionary_mut(id).map_err(|_| INVALID)?;
                let Object::String(name_in_tag, _) = tag.get_mut(b"ID").map_err(|_| INVALID)?
                else {
                    return Err(INVALID);
                };
                *name_in_tag = replacement.clone();
                renamed_ids.insert(name.clone(), replacement.clone());
                replacement
            } else {
                name.clone()
            };
            self.ids.insert(imported, Object::Reference(id));
        }
        if !renamed_ids.is_empty() {
            // Table header associations refer to structure IDs by string. Attribute dictionaries
            // can be direct or indirect, including attributes shared through the class map.
            for value in source.objects.values_mut() {
                remap_headers(value, &renamed_ids);
            }
            for name in classes.values() {
                if let Ok(value) = self.classes.get_mut(name) {
                    remap_headers(value, &renamed_ids);
                }
            }
        }
        Ok(ParentKeys(keys))
    }

    pub(super) fn finish(
        mut self,
        document: &mut Document,
        catalog: &mut Dictionary,
        inputs: usize,
    ) -> Result<(), &'static str> {
        let Some(root) = self.root else { return Ok(()) };
        let children = std::mem::take(&mut self.children);
        let mut tree = dictionary! { "Type" => "StructTreeRoot" };
        if !children.is_empty() {
            tree.set("K", self.document_root(document, root, children)?);
        }
        if !self.parents.is_empty() {
            tree.set("ParentTreeNextKey", (self.parents.len() / 2) as i64);
            let parents = document.add_object(dictionary! { "Nums" => self.parents });
            tree.set("ParentTree", parents);
        }
        for (key, map) in [("RoleMap", self.roles), ("ClassMap", self.classes)] {
            if !map.is_empty() {
                tree.set(key, map);
            }
        }
        if !self.ids.is_empty() {
            let names: Vec<Object> = self
                .ids
                .into_iter()
                .flat_map(|(name, tag)| [Object::string_literal(name), tag])
                .collect();
            let ids = document.add_object(dictionary! { "Names" => names });
            tree.set("IDTree", ids);
        }
        for (key, array) in [
            ("Namespaces", self.namespaces),
            ("PronunciationLexicon", self.lexicons),
            ("AF", self.files),
        ] {
            if !array.is_empty() {
                tree.set(key, array);
            }
        }
        document.objects.insert(root, Object::Dictionary(tree));
        catalog.set("StructTreeRoot", root);
        catalog.set("MarkInfo", dictionary! { "Marked" => self.marked_inputs == inputs });
        if let Some(language) = self.language {
            catalog.set("Lang", language);
        }
        Ok(())
    }

    /// Readers expect one Document element at the root. Keep each input's subtree together,
    /// using Part for former Document elements in the legacy tag set.
    fn document_root(
        &mut self,
        document: &mut Document,
        root: ObjectId,
        children: Vec<Object>,
    ) -> Result<Object, &'static str> {
        if let [child] = children.as_slice() {
            let tag = document
                .get_dictionary(child.as_reference().map_err(|_| INVALID)?)
                .map_err(|_| INVALID)?;
            if self.is_document(tag) {
                return Ok(child.clone());
            }
        }

        let id = document.new_object_id();
        for child in &children {
            let tag = document
                .get_dictionary_mut(child.as_reference().map_err(|_| INVALID)?)
                .map_err(|_| INVALID)?;
            tag.set("P", id);
            if !tag.has(b"NS") && self.is_document(tag) {
                tag.set("S", "Part");
            }
        }
        let mut tag = dictionary! {
            "Type" => "StructElem",
            "S" => "Document",
            "P" => root,
            "K" => children,
        };
        if document.version == "2.0" {
            const STANDARD: &str = "http://iso.org/pdf2/ssn";
            let standard = self
                .namespaces
                .iter()
                .find(|namespace| {
                    document
                        .dereference(namespace)
                        .ok()
                        .and_then(|(_, value)| value.as_dict().ok())
                        .and_then(|value| value.get_deref(b"NS", document).ok())
                        .and_then(|uri| uri.as_str().ok())
                        == Some(STANDARD.as_bytes())
                })
                .cloned()
                .unwrap_or_else(|| {
                    let namespace = Object::Reference(document.add_object(dictionary! {
                        "Type" => "Namespace", "NS" => Object::string_literal(STANDARD),
                    }));
                    self.namespaces.push(namespace.clone());
                    namespace
                });
            tag.set("NS", standard);
        }
        document.objects.insert(id, Object::Dictionary(tag));
        Ok(Object::Reference(id))
    }

    fn is_document(&self, tag: &Dictionary) -> bool {
        let Ok(mut role) = tag.get(b"S").and_then(Object::as_name) else { return false };
        if !tag.has(b"NS") {
            // Custom roles in the implicit namespace may map through other custom roles.
            for _ in 0..self.roles.len() {
                let Ok(mapped) = self.roles.get(role).and_then(Object::as_name) else { break };
                role = mapped;
            }
        }
        role == b"Document"
    }
}

fn optional<'a>(
    document: &'a Document,
    dictionary: &'a Dictionary,
    key: &[u8],
) -> Result<Option<&'a Object>, &'static str> {
    dictionary
        .get(key)
        .ok()
        .map(|value| document.dereference(value).map(|(_, value)| value).map_err(|_| INVALID))
        .transpose()
}

fn number_tree(
    document: &Document,
    root: &Dictionary,
) -> Result<BTreeMap<i64, Object>, &'static str> {
    let mut entries = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut pending: Vec<_> = root.get(b"ParentTree").into_iter().collect();
    while let Some(node) = pending.pop() {
        let (id, node) = document.dereference(node).map_err(|_| INVALID)?;
        if id.is_some_and(|id| !seen.insert(id)) {
            return Err(INVALID);
        }
        let node = node.as_dict().map_err(|_| INVALID)?;
        match (optional(document, node, b"Nums")?, optional(document, node, b"Kids")?) {
            (Some(nums), None) => {
                let (pairs, []) = nums.as_array().map_err(|_| INVALID)?.as_chunks::<2>() else {
                    return Err(INVALID);
                };
                for [key, value] in pairs {
                    let key = key.as_i64().map_err(|_| INVALID)?;
                    if key < 0 || entries.insert(key, value.clone()).is_some() {
                        return Err(INVALID);
                    }
                }
            }
            (None, Some(kids)) => pending.extend(kids.as_array().map_err(|_| INVALID)?),
            _ => return Err(INVALID),
        }
    }
    Ok(entries)
}

fn import_map(
    source: &Document,
    tree: &Dictionary,
    key: &[u8],
    output: &mut Dictionary,
    role_map: bool,
    pending: &mut Vec<ObjectId>,
) -> Result<BTreeMap<Vec<u8>, Vec<u8>>, &'static str> {
    let Some(map) = optional(source, tree, key)? else { return Ok(BTreeMap::new()) };
    let map = map.as_dict().map_err(|_| INVALID)?;
    let mut names = BTreeMap::new();
    let mut reserved = HashSet::new();
    for (name, _) in map.iter() {
        let imported = if output.has(name) {
            unused(name, source.max_id, |key| {
                output.has(key) || map.has(key) || reserved.contains(key)
            })
        } else {
            name.clone()
        };
        reserved.insert(imported.clone());
        names.insert(name.clone(), imported);
    }
    for (name, value) in map.iter() {
        let mut value = value.clone();
        if role_map {
            // A custom role may resolve through another custom role in the source map.
            let (_, resolved) = source.dereference(&value).map_err(|_| INVALID)?;
            value = resolved.clone();
            rename(&mut value, &names);
        }
        super::references(&value, pending);
        output.set(names[name].clone(), value);
    }
    Ok(names)
}

fn unused(name: &[u8], source_id: u32, taken: impl Fn(&[u8]) -> bool) -> Vec<u8> {
    (1..)
        .map(|number| [name, format!("-merge-{source_id}-{number}").as_bytes()].concat())
        .find(|candidate| !taken(candidate))
        .expect("finite set of names")
}

fn rename(value: &mut Object, names: &BTreeMap<Vec<u8>, Vec<u8>>) {
    if let Object::Name(name) = value
        && let Some(replacement) = names.get(name)
    {
        *name = replacement.clone();
    }
}

fn rewrite_name(dictionary: &mut Dictionary, key: &[u8], names: &BTreeMap<Vec<u8>, Vec<u8>>) {
    if let Ok(value) = dictionary.get_mut(key) {
        rename(value, names);
    }
}

fn remap_headers(value: &mut Object, names: &BTreeMap<Vec<u8>, Vec<u8>>) {
    match value {
        Object::Dictionary(dictionary) => {
            if dictionary.get(b"O").and_then(Object::as_name).ok() == Some(b"Table")
                && let Ok(Object::Array(headers)) = dictionary.get_mut(b"Headers")
            {
                for header in headers {
                    if let Object::String(name, _) = header
                        && let Some(replacement) = names.get(name)
                    {
                        *name = replacement.clone();
                    }
                }
            }
            for (_, value) in dictionary.iter_mut() {
                remap_headers(value, names);
            }
        }
        Object::Array(items) => items.iter_mut().for_each(|item| remap_headers(item, names)),
        _ => {}
    }
}
