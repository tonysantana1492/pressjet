//! Reading and updating AcroForm values in memory.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use lopdf::{Dictionary, Document, Object, ObjectId, decode_text_string, text_string};
use serde_json::{Value, json};

use crate::Limits;
use crate::layout::form_appearance::{ChoiceOption, VariableValue};
use crate::pdf_signature::protected_by_signature;

/// Why a form operation could not be performed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormError {
    InvalidPdf,
    ProtectedPdf,
    InvalidForm,
    UnsupportedForm,
    InvalidValues,
    UnknownField,
    ReadOnlyField,
    LimitExceeded,
    WriteFailed,
}

impl fmt::Display for FormError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidPdf => "Invalid PDF",
            Self::ProtectedPdf => "Form updates require an unsigned PDF",
            Self::InvalidForm => "Invalid AcroForm structure",
            Self::UnsupportedForm => "Unsupported AcroForm structure or appearance",
            Self::InvalidValues => "Invalid form values",
            Self::UnknownField => "Unknown form field",
            Self::ReadOnlyField => "A form field is read-only",
            Self::LimitExceeded => "Form budget exceeded",
            Self::WriteFailed => "Unable to write the PDF form",
        })
    }
}

impl std::error::Error for FormError {}

pub(super) type Result<T> = std::result::Result<T, FormError>;

const READ_ONLY: i64 = 1;
const MULTILINE: i64 = 1 << 12;
const RADIO: i64 = 1 << 15;
const PUSH: i64 = 1 << 16;
const COMBO: i64 = 1 << 17;
const EDIT: i64 = 1 << 18;
const MULTI_SELECT: i64 = 1 << 21;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Checkbox,
    Radio,
    Choice,
    Signature,
    Push,
}

struct Field {
    id: Option<ObjectId>,
    widgets: Vec<ObjectId>,
    direct_widget: bool,
    kind: Kind,
    flags: i64,
    value: Value,
    da: Option<Object>,
}

pub(super) fn load(bytes: &[u8], limits: &Limits, rewrite: bool) -> Result<Document> {
    let document = crate::merge::load(bytes).map_err(|_| FormError::InvalidPdf)?;
    if rewrite && protected_by_signature(&document) {
        return Err(FormError::ProtectedPdf);
    }
    if document.get_pages().len() > limits.maximum_pages {
        return Err(FormError::LimitExceeded);
    }
    Ok(document)
}

pub(super) fn save(mut document: Document, limits: &Limits) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    document.save_to(&mut bytes).map_err(|_| FormError::WriteFailed)?;
    if bytes.len() > limits.maximum_response_bytes {
        return Err(FormError::LimitExceeded);
    }
    Ok(bytes)
}

pub(super) fn form(document: &Document) -> Result<Option<&Dictionary>> {
    let catalog = document.catalog().map_err(|_| FormError::InvalidPdf)?;
    let Ok(form) = catalog.get(b"AcroForm") else { return Ok(None) };
    let form = document
        .dereference(form)
        .and_then(|(_, value)| value.as_dict())
        .map_err(|_| FormError::InvalidForm)?;
    if form.has(b"XFA") {
        return Err(FormError::UnsupportedForm);
    }
    Ok(Some(form))
}

pub(super) fn optional<'a>(
    document: &'a Document,
    dict: &'a Dictionary,
    key: &[u8],
) -> Result<Option<&'a Object>> {
    dict.get(key)
        .ok()
        .map(|value| {
            document.dereference(value).map(|(_, value)| value).map_err(|_| FormError::InvalidForm)
        })
        .transpose()
}

fn string(value: &Object) -> Result<String> {
    decode_text_string(value).map_err(|_| FormError::InvalidForm)
}

pub(super) fn widget(dictionary: &Dictionary) -> bool {
    dictionary.get(b"Subtype").and_then(Object::as_name).is_ok_and(|name| name == b"Widget")
}

struct Inherited<'a> {
    kind: Option<&'a Object>,
    flags: Option<&'a Object>,
    value: Option<&'a Object>,
    da: Option<&'a Object>,
}

struct Tree<'a> {
    document: &'a Document,
    visited: HashSet<ObjectId>,
    fields: BTreeMap<String, Field>,
    remaining: usize,
}

impl<'a> Tree<'a> {
    fn next(&mut self, id: Option<ObjectId>) -> Result<()> {
        self.remaining = self.remaining.checked_sub(1).ok_or(FormError::LimitExceeded)?;
        if id.is_some_and(|id| !self.visited.insert(id)) {
            return Err(FormError::InvalidForm);
        }
        Ok(())
    }

    fn visit(
        &mut self,
        value: &'a Object,
        parent: &str,
        inherited: &Inherited<'a>,
        depth: usize,
    ) -> Result<()> {
        if depth >= 64 {
            return Err(FormError::LimitExceeded);
        }
        let doc = self.document;
        let (id, object) = doc.dereference(value).map_err(|_| FormError::InvalidForm)?;
        self.next(id)?;
        let dict = object.as_dict().map_err(|_| FormError::InvalidForm)?;
        let part = optional(doc, dict, b"T")?.map(string).transpose()?;
        if part.as_ref().is_some_and(|part| part.is_empty() || part.contains('.')) {
            return Err(FormError::InvalidForm);
        }
        let name = match part {
            Some(part) if !parent.is_empty() => format!("{parent}.{part}"),
            Some(part) => part,
            None => parent.to_owned(),
        };
        let inherited = Inherited {
            kind: optional(doc, dict, b"FT")?.or(inherited.kind),
            flags: optional(doc, dict, b"Ff")?.or(inherited.flags),
            value: optional(doc, dict, b"V")?.or(inherited.value),
            da: optional(doc, dict, b"DA")?.or(inherited.da),
        };
        let mut widgets = if widget(dict) { id.into_iter().collect() } else { Vec::new() };
        let mut direct_widget = widget(dict) && id.is_none();
        let mut branch = false;
        if let Some(kids) = optional(doc, dict, b"Kids")? {
            for kid in kids.as_array().map_err(|_| FormError::InvalidForm)? {
                let (id, child) = doc.dereference(kid).map_err(|_| FormError::InvalidForm)?;
                let child = child.as_dict().map_err(|_| FormError::InvalidForm)?;
                if widget(child) && !child.has(b"T") {
                    self.next(id)?;
                    widgets.extend(id);
                    direct_widget |= id.is_none();
                } else {
                    branch = true;
                    self.visit(kid, &name, &inherited, depth + 1)?;
                }
            }
        }
        if branch {
            if !widgets.is_empty() || direct_widget {
                return Err(FormError::InvalidForm);
            }
            return Ok(());
        }
        if name.is_empty() {
            return Err(FormError::InvalidForm);
        }
        let flags = inherited
            .flags
            .map(Object::as_i64)
            .transpose()
            .map_err(|_| FormError::InvalidForm)?
            .unwrap_or(0);
        let kind = match inherited.kind.and_then(|value| value.as_name().ok()) {
            Some(b"Tx") => Kind::Text,
            Some(b"Btn") if flags & PUSH != 0 => Kind::Push,
            Some(b"Btn") if flags & RADIO != 0 => Kind::Radio,
            Some(b"Btn") => Kind::Checkbox,
            Some(b"Ch") => Kind::Choice,
            Some(b"Sig") => Kind::Signature,
            _ => return Err(FormError::UnsupportedForm),
        };
        let value = read_value(doc, kind, flags, inherited.value)?;
        let field =
            Field { id, widgets, direct_widget, kind, flags, value, da: inherited.da.cloned() };
        if self.fields.insert(name, field).is_some() {
            return Err(FormError::InvalidForm);
        }
        Ok(())
    }
}

fn fields(
    document: &Document,
    form: &Dictionary,
    limits: &Limits,
) -> Result<BTreeMap<String, Field>> {
    let roots = optional(document, form, b"Fields")?
        .ok_or(FormError::InvalidForm)?
        .as_array()
        .map_err(|_| FormError::InvalidForm)?;
    let inherited =
        Inherited { kind: None, flags: None, value: None, da: optional(document, form, b"DA")? };
    let mut tree = Tree {
        document,
        visited: HashSet::new(),
        fields: BTreeMap::new(),
        remaining: limits.maximum_nodes,
    };
    for field in roots {
        tree.visit(field, "", &inherited, 0)?;
    }
    Ok(tree.fields)
}

fn read_value(
    document: &Document,
    kind: Kind,
    flags: i64,
    value: Option<&Object>,
) -> Result<Value> {
    let value = value.filter(|value| !matches!(value, Object::Null));
    let name = |value: &Object| -> Result<Value> {
        let bytes = value.as_name().map_err(|_| FormError::InvalidForm)?;
        if bytes == b"Off" {
            Ok(Value::Null)
        } else {
            Ok(json!(std::str::from_utf8(bytes).map_err(|_| FormError::UnsupportedForm)?))
        }
    };
    match kind {
        Kind::Signature | Kind::Push => Ok(Value::Null),
        Kind::Checkbox => {
            Ok(json!(value.map(name).transpose()?.is_some_and(|value| !value.is_null())))
        }
        Kind::Radio => Ok(value.map(name).transpose()?.unwrap_or(Value::Null)),
        Kind::Text => Ok(json!(value.map(string).transpose()?.unwrap_or_default())),
        Kind::Choice if flags & MULTI_SELECT != 0 => {
            let items = match value {
                Some(Object::Array(values)) => values.as_slice(),
                Some(value) => std::slice::from_ref(value),
                None => &[],
            };
            items
                .iter()
                .map(|value| {
                    let (_, value) =
                        document.dereference(value).map_err(|_| FormError::InvalidForm)?;
                    Ok(json!(string(value)?))
                })
                .collect()
        }
        Kind::Choice => {
            Ok(value.map(string).transpose()?.map(Value::String).unwrap_or(Value::Null))
        }
    }
}

/// Reads hierarchical field values as `{"version":1,"values":{...}}`. Signature and
/// push-button fields have no transferable value and are excluded.
pub fn export_form_values(pdf: &[u8], limits: &Limits) -> Result<Value> {
    let document = load(pdf, limits, false)?;
    let fields = form(&document)?
        .map(|form| fields(&document, form, limits))
        .transpose()?
        .unwrap_or_default();
    let values: BTreeMap<_, _> = fields
        .into_iter()
        .filter(|(_, field)| !matches!(field.kind, Kind::Signature | Kind::Push))
        .map(|(name, field)| (name, field.value))
        .collect();
    Ok(json!({ "version": 1, "values": values }))
}

/// Applies a partial version-1 value map. Every requested change must be valid before any
/// bytes can be returned. Current and reset values are independent.
pub fn import_form_values(pdf: &[u8], values: &Value, limits: &Limits) -> Result<Vec<u8>> {
    import_values(pdf, values, limits, false)
}

/// Fill and flatten in the same document, without an intermediate PDF round trip.
pub fn fill_and_flatten_form(pdf: &[u8], values: &Value, limits: &Limits) -> Result<Vec<u8>> {
    import_values(pdf, values, limits, true)
}

fn import_values(pdf: &[u8], values: &Value, limits: &Limits, flatten: bool) -> Result<Vec<u8>> {
    let values = values
        .as_object()
        .filter(|body| body.len() == 2 && body.get("version") == Some(&json!(1)))
        .and_then(|body| body.get("values"))
        .and_then(Value::as_object)
        .ok_or(FormError::InvalidValues)?;
    let mut document = load(pdf, limits, true)?;
    let form = form(&document)?.ok_or(FormError::InvalidForm)?.clone();
    let fields = fields(&document, &form, limits)?;
    let mut changed = false;
    for (name, value) in values {
        let field = fields.get(name).ok_or(FormError::UnknownField)?;
        if matches!(field.kind, Kind::Signature | Kind::Push) {
            return Err(FormError::UnsupportedForm);
        }
        if field.value == *value {
            continue;
        }
        if field.flags & READ_ONLY != 0 {
            return Err(FormError::ReadOnlyField);
        }
        let id = field.id.ok_or(FormError::UnsupportedForm)?;
        if field.direct_widget {
            return Err(FormError::UnsupportedForm);
        }
        match field.kind {
            Kind::Checkbox | Kind::Radio => fill_button(&mut document, field, id, value)?,
            _ => fill_variable(&mut document, field, id, value, &form)?,
        }
        changed = true;
    }
    if flatten {
        return crate::form_flatten::flatten_loaded(document, pdf, limits, false);
    }
    if !changed {
        return if pdf.len() <= limits.maximum_response_bytes {
            Ok(pdf.to_vec())
        } else {
            Err(FormError::LimitExceeded)
        };
    }
    document.prune_objects();
    save(document, limits)
}

fn normal<'a>(doc: &'a Document, widget: &'a Dictionary) -> Result<&'a Object> {
    let ap = optional(doc, widget, b"AP")?
        .and_then(|value| value.as_dict().ok())
        .ok_or(FormError::UnsupportedForm)?;
    optional(doc, ap, b"N")?.ok_or(FormError::UnsupportedForm)
}

fn fill_button(document: &mut Document, field: &Field, id: ObjectId, value: &Value) -> Result<()> {
    let request = if field.kind == Kind::Checkbox {
        value.as_bool().ok_or(FormError::InvalidValues)?.then_some(&b""[..])
    } else if value.is_null() {
        None
    } else {
        let option = value
            .as_str()
            .filter(|option| !option.is_empty() && *option != "Off")
            .ok_or(FormError::InvalidValues)?;
        Some(option.as_bytes())
    };
    let mut target = None;
    for &widget in &field.widgets {
        let dict = document.get_dictionary(widget).map_err(|_| FormError::InvalidForm)?;
        let states = normal(document, dict)?.as_dict().map_err(|_| FormError::UnsupportedForm)?;
        if !states.has(b"Off") {
            return Err(FormError::InvalidForm);
        }
        let mut available =
            states.iter().map(|(key, _)| key.as_slice()).filter(|key| *key != b"Off");
        let on = available.next().ok_or(FormError::UnsupportedForm)?;
        if available.next().is_some() {
            return Err(FormError::UnsupportedForm);
        }
        let selected = request.is_some_and(|option| {
            if field.kind == Kind::Checkbox {
                target.as_deref().is_none_or(|previous| previous == on)
            } else {
                option == on
            }
        });
        let state = if selected {
            target = Some(on.to_vec());
            on.to_vec()
        } else {
            b"Off".to_vec()
        };
        document
            .get_dictionary_mut(widget)
            .map_err(|_| FormError::InvalidForm)?
            .set("AS", Object::Name(state));
    }
    if request.is_some() && target.is_none() {
        return Err(FormError::InvalidValues);
    }
    document
        .get_dictionary_mut(id)
        .map_err(|_| FormError::InvalidForm)?
        .set("V", Object::Name(target.unwrap_or_else(|| b"Off".to_vec())));
    Ok(())
}

fn fill_variable(
    document: &mut Document,
    field: &Field,
    id: ObjectId,
    value: &Value,
    form: &Dictionary,
) -> Result<()> {
    let dictionary = document.get_dictionary(id).map_err(|_| FormError::InvalidForm)?;
    let mut options = Vec::new();
    let mut indices = Vec::new();
    let combo = field.flags & COMBO != 0;
    let multiple = field.flags & MULTI_SELECT != 0;
    let multiline = field.flags & MULTILINE != 0;
    let variable = if field.kind == Kind::Text {
        let max = optional(document, dictionary, b"MaxLen")?
            .and_then(|value| value.as_i64().ok())
            .unwrap_or(200)
            .clamp(0, 4096) as usize;
        let text = value
            .as_str()
            .filter(|value| value.chars().count() <= max)
            .ok_or(FormError::InvalidValues)?;
        VariableValue::Text(text, multiline)
    } else {
        if field.flags & EDIT != 0 {
            return Err(FormError::UnsupportedForm);
        }
        let entries = optional(document, dictionary, b"Opt")?
            .and_then(|value| value.as_array().ok())
            .ok_or(FormError::InvalidForm)?;
        if entries.len() > 100 {
            return Err(FormError::UnsupportedForm);
        }
        for entry in entries {
            let (_, entry) = document.dereference(entry).map_err(|_| FormError::InvalidForm)?;
            let (value, label) = match entry {
                Object::Array(pair) if pair.len() == 2 => (string(&pair[0])?, string(&pair[1])?),
                _ => {
                    let text = string(entry)?;
                    (text.clone(), text)
                }
            };
            options.push(ChoiceOption { value, label, skip_rows: 0, group_label: None });
        }
        let selections = if multiple {
            value
                .as_array()
                .filter(|values| values.len() <= options.len())
                .ok_or(FormError::InvalidValues)?
                .as_slice()
        } else if value.is_null() {
            &[]
        } else {
            std::slice::from_ref(value)
        };
        for selection in selections {
            let selection = selection.as_str().ok_or(FormError::InvalidValues)?;
            let index = options
                .iter()
                .position(|option| option.value == selection)
                .ok_or(FormError::InvalidValues)?;
            if indices.contains(&index) {
                return Err(FormError::InvalidValues);
            }
            indices.push(index);
        }
        indices.sort_unstable();
        VariableValue::Choice(&options, &indices, combo)
    };
    for &id in &field.widgets {
        let widget = document.get_dictionary(id).map_err(|_| FormError::InvalidForm)?.clone();
        // Some writers store the font only on the widget's existing normal
        // appearance. Never substitute a font for a broken explicit DR.
        let resources = match optional(document, form, b"DR")? {
            Some(resources) => resources.as_dict().map_err(|_| FormError::InvalidForm)?,
            None => {
                let appearance = normal(document, &widget)?
                    .as_stream()
                    .map_err(|_| FormError::UnsupportedForm)?;
                optional(document, &appearance.dict, b"Resources")?
                    .and_then(|value| value.as_dict().ok())
                    .ok_or(FormError::UnsupportedForm)?
            }
        }
        .clone();
        crate::layout::form_appearance::refresh_appearance(
            document,
            id,
            &widget,
            &resources,
            field.da.as_ref(),
            &variable,
        )?;
    }
    let dictionary = document.get_dictionary_mut(id).map_err(|_| FormError::InvalidForm)?;
    if let VariableValue::Text(text, _) = variable {
        dictionary.set("V", text_string(text));
    } else if multiple {
        dictionary
            .set("V", indices.iter().map(|&i| text_string(&options[i].value)).collect::<Vec<_>>());
        dictionary.set("I", indices.iter().map(|&i| Object::Integer(i as i64)).collect::<Vec<_>>());
    } else if let Some(&index) = indices.first() {
        dictionary.set("V", text_string(&options[index].value));
        dictionary.remove(b"I");
    } else {
        dictionary.set("V", Object::Null);
        dictionary.remove(b"I");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use lopdf::{Object, dictionary};

    use super::*;

    fn input(properties: Value) -> Vec<u8> {
        let mut field = json!({
            "kind": "text", "name": "child", "label": "Child",
            "value": "Current", "defaultValue": "Original", "style": {"width": 162, "height": 28}
        });
        field.as_object_mut().unwrap().extend(properties.as_object().unwrap().clone());
        let layout = json!({ "type": "document", "properties": {}, "children": [{
            "type": "page", "properties": {}, "children": [
                {"type": "field", "properties": field, "children": []}
            ]
        }] });
        crate::generate(Some(&layout), None, &Limits::default()).unwrap()
    }

    #[test]
    fn print_mono_survives_refill_and_flattening() {
        let limits = Limits::default();
        let pdf = input(
            json!({"kind":"multiline","appearance":{"fontFamily":"Courier","lineHeight":11.25,"baseline":9},
            "style":{"width":162,"height":30,"fontFamily":"DejaVu Sans Mono"}}),
        );
        let update = json!({"version":1,"values":{"child":"Línea nueva\nDos"}});
        let edited = import_form_values(&pdf, &update, &limits).unwrap();
        assert_eq!(export_form_values(&edited, &limits).unwrap(), update);
        let doc = load(&edited, &limits, true).unwrap();
        assert_eq!(
            doc.objects
                .values()
                .filter_map(|o| o.as_dict().ok())
                .filter(|d| d
                    .get(b"BaseFont")
                    .and_then(Object::as_name)
                    .is_ok_and(|name| name == b"DejaVuSansMono"))
                .count(),
            1
        );
        let flat = fill_and_flatten_form(&pdf, &update, &limits).unwrap();
        assert!(super::form(&load(&flat, &limits, false).unwrap()).unwrap().is_none());
    }

    #[test]
    fn fills_using_widget_resources_and_a_color_before_the_font() {
        let limits = Limits::default();
        let mut doc = load(&input(json!({})), &limits, true).unwrap();
        let form = doc.catalog().unwrap().get(b"AcroForm").unwrap().as_reference().unwrap();
        let form = doc.get_dictionary_mut(form).unwrap();
        form.remove(b"DR");
        let id = form.get(b"Fields").unwrap().as_array().unwrap()[0].as_reference().unwrap();
        doc.get_dictionary_mut(id)
            .unwrap()
            .set("DA", Object::string_literal("0 0 0 rg\n/Helvetica 12 Tf"));
        let pdf = save(doc, &limits).unwrap();
        let update = json!({"version":1,"values":{"child":"Revisado"}});
        let edited = import_form_values(&pdf, &update, &limits).unwrap();
        assert_eq!(export_form_values(&edited, &limits).unwrap(), update);
        let flat = fill_and_flatten_form(&pdf, &update, &limits).unwrap();
        assert!(super::form(&load(&flat, &limits, false).unwrap()).unwrap().is_none());
    }

    #[test]
    fn reads_hierarchical_fields_and_keeps_their_defaults() {
        let limits = Limits::default();
        let mut document = load(&input(json!({})), &limits, true).unwrap();
        let form_id = document.catalog().unwrap().get(b"AcroForm").unwrap().as_reference().unwrap();
        let group = document.get_dictionary(form_id).unwrap().get(b"Fields").unwrap().clone();
        let child = group.as_array().unwrap()[0].as_reference().unwrap();
        let parent = document.add_object(dictionary! {
            "FT" => "Tx", "T" => text_string("parent"), "Kids" => group
        });
        let field = document.get_dictionary_mut(child).unwrap();
        field.set("Parent", parent);
        field.remove(b"FT");
        document
            .get_dictionary_mut(form_id)
            .unwrap()
            .set("Fields", vec![Object::Reference(parent)]);
        let pdf = save(document, &limits).unwrap();

        let values = json!({"version": 1, "values": {"parent.child": "À jour"}});
        let filled = import_form_values(&pdf, &values, &limits).unwrap();
        assert_eq!(export_form_values(&filled, &limits).unwrap(), values);

        let filled = load(&filled, &limits, true).unwrap();
        let field = filled.get_dictionary(child).unwrap();
        assert_eq!(string(field.get(b"DV").unwrap()).unwrap(), "Original");
    }

    #[test]
    fn a_filled_field_sets_its_text_as_when_it_was_made() {
        let limits = Limits::default();
        let look = json!({ "appearance": {
            "lineHeight": 11.25, "baseline": 9, "paddingLeft": 3, "paddingTop": 2.25 } });
        // The drawing of the field's text in a PDF: its normal appearance's content.
        let drawn = |pdf: &[u8]| {
            let document = load(pdf, &limits, true).unwrap();
            let form =
                document.catalog().unwrap().get(b"AcroForm").unwrap().as_reference().unwrap();
            let fields = document.get_dictionary(form).unwrap().get(b"Fields").unwrap().clone();
            let widget = document
                .get_dictionary(fields.as_array().unwrap()[0].as_reference().unwrap())
                .unwrap();
            let normal = widget
                .get(b"AP")
                .and_then(Object::as_dict)
                .and_then(|ap| ap.get(b"N"))
                .and_then(Object::as_reference)
                .unwrap();
            let stream = document.get_object(normal).unwrap().as_stream().unwrap();
            stream.decompressed_content().unwrap_or_else(|_| stream.content.clone())
        };
        let mut changed = look.clone();
        changed["value"] = json!("Changed");
        let made = drawn(&input(changed));

        let values = json!({"version": 1, "values": {"child": "Changed"}});
        let filled = import_form_values(&input(look), &values, &limits).unwrap();
        assert_eq!(drawn(&filled), made);
    }

    #[test]
    fn rejects_invalid_imports_and_keeps_unchanged_values_byte_for_byte() {
        let pdf = input(json!({"readOnly": true}));
        let limits = Limits::default();
        let apply =
            |values| import_form_values(&pdf, &json!({"version": 1, "values": values}), &limits);
        assert_eq!(apply(json!({"child": "Changed"})), Err(FormError::ReadOnlyField));
        assert_eq!(apply(json!({"unknown": "Changed"})), Err(FormError::UnknownField));
        assert_eq!(apply(json!({"child": "Current"})).unwrap(), pdf);
    }
}
