//! The interactive form's field tree as signing and validation need it: fully qualified names,
//! inherited field types, values and the widgets of each terminal field.

use std::collections::HashSet;

use lopdf::{Dictionary, Document, Object, ObjectId};

/// Fields nested deeper than this are ignored; real forms stay far below it.
const MAXIMUM_DEPTH: usize = 32;
/// The form walk stops after this many fields, so a hostile tree cannot make it quadratic.
const MAXIMUM_FIELDS: usize = 20_000;

#[derive(Clone, Debug)]
pub struct Field {
    pub id: ObjectId,
    /// The fully qualified name: partial names joined by periods.
    pub name: String,
    /// `/FT`, inherited from ancestors.
    pub kind: Option<Vec<u8>>,
    /// `/V`, inherited from ancestors.
    pub value: Option<Object>,
    /// Widget annotations: the field itself when merged, or its widget kids.
    pub widgets: Vec<ObjectId>,
}

impl Field {
    pub fn is_signature(&self) -> bool {
        self.kind.as_deref() == Some(b"Sig")
    }

    /// The signature dictionary this field's value points to, if it is signed.
    pub fn signature(&self, document: &Document) -> Option<ObjectId> {
        match self.value.as_ref()? {
            Object::Reference(id) => document.get_dictionary(*id).ok().map(|_| *id),
            _ => None,
        }
    }
}

fn dictionary<'a>(
    document: &'a Document,
    object: &'a Object,
) -> Option<(Option<ObjectId>, &'a Dictionary)> {
    match object {
        Object::Reference(id) => document.get_dictionary(*id).ok().map(|found| (Some(*id), found)),
        Object::Dictionary(found) => Some((None, found)),
        _ => None,
    }
}

/// The interactive form dictionary and its id when it is an indirect object.
pub fn acro_form(document: &Document) -> Option<(Option<ObjectId>, &Dictionary)> {
    let catalog = document.catalog().ok()?;
    dictionary(document, catalog.get(b"AcroForm").ok()?)
}

/// Every terminal field of the form, in tree order.
pub fn fields(document: &Document) -> Vec<Field> {
    let mut found = Vec::new();
    let Some((_, form)) = acro_form(document) else { return found };
    let Ok(roots) = form.get_deref(b"Fields", document).and_then(Object::as_array) else {
        return found;
    };
    let mut seen = HashSet::new();
    for root in roots {
        walk(document, root, "", None, None, 0, &mut seen, &mut found);
    }
    found
}

#[allow(clippy::too_many_arguments)]
fn walk(
    document: &Document,
    node: &Object,
    parent_name: &str,
    inherited_kind: Option<&[u8]>,
    inherited_value: Option<&Object>,
    depth: usize,
    seen: &mut HashSet<ObjectId>,
    found: &mut Vec<Field>,
) {
    if depth > MAXIMUM_DEPTH || found.len() >= MAXIMUM_FIELDS {
        return;
    }
    let Object::Reference(id) = node else { return };
    if !seen.insert(*id) {
        return;
    }
    let Ok(field) = document.get_dictionary(*id) else { return };
    let partial = field.get(b"T").ok().and_then(|title| lopdf::decode_text_string(title).ok());
    let name = match (&partial, parent_name.is_empty()) {
        (Some(partial), true) => partial.clone(),
        (Some(partial), false) => format!("{parent_name}.{partial}"),
        (None, _) => parent_name.to_owned(),
    };
    let kind = field.get(b"FT").and_then(Object::as_name).ok().or(inherited_kind);
    let value =
        field.get(b"V").ok().filter(|value| !matches!(value, Object::Null)).or(inherited_value);

    let kids: Vec<&Object> = field
        .get_deref(b"Kids", document)
        .and_then(Object::as_array)
        .map(|kids| kids.iter().collect())
        .unwrap_or_default();
    // Kids with a partial name are fields; kids without one are this field's widgets.
    let (child_fields, widget_kids): (Vec<&Object>, Vec<&Object>) =
        kids.into_iter().partition(|kid| {
            kid.as_reference()
                .ok()
                .and_then(|kid| document.get_dictionary(kid).ok())
                .is_some_and(|kid| kid.has(b"T"))
        });

    if child_fields.is_empty() {
        let mut widgets: Vec<ObjectId> =
            widget_kids.iter().filter_map(|kid| kid.as_reference().ok()).collect();
        let merged =
            field.get(b"Subtype").and_then(Object::as_name).is_ok_and(|kind| kind == b"Widget");
        if merged {
            widgets.insert(0, *id);
        }
        found.push(Field {
            id: *id,
            name,
            kind: kind.map(<[u8]>::to_vec),
            value: value.cloned(),
            widgets,
        });
    } else {
        for child in child_fields {
            walk(document, child, &name, kind, value, depth + 1, seen, found);
        }
    }
}
