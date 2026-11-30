use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, Stream, dictionary};
use serde_json::{Map, Value};

use super::paginate::LaidPage;

#[derive(Clone, Debug)]
pub(super) enum Kind {
    Text(String),
    Checkbox(bool),
}

#[derive(Clone, Debug)]
pub(super) struct Field {
    pub name: String,
    label: String,
    kind: Kind,
    flags: i64,
}

fn name(value: &str) -> Object {
    Object::Name(value.as_bytes().to_vec())
}

impl Field {
    pub(super) fn parse(properties: &Map<String, Value>) -> Result<Self, &'static str> {
        let ascii = |key: &str, length: usize| {
            properties.get(key).and_then(Value::as_str).filter(|value| {
                value.len() <= length && value.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
            })
        };
        let name = ascii("name", 64)
            .filter(|s| {
                !s.is_empty()
                    && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            })
            .ok_or("field name needs 1 to 64 letters, digits, hyphens or underscores")?;
        let label = ascii("label", 150)
            .filter(|s| !s.trim().is_empty())
            .ok_or("field label needs 1 to 150 printable ASCII characters")?;
        let style =
            properties.get("style").and_then(Value::as_object).ok_or("field needs a style")?;
        for side in ["width", "height"] {
            if !style.get(side).and_then(Value::as_f64).is_some_and(|n| (12.0..=750.0).contains(&n))
            {
                return Err("field width and height need 12 to 750 points");
            }
        }
        if style.contains_key("transform") {
            return Err("field widgets require untransformed coordinates");
        }
        let flag = |key| properties.get(key).is_some_and(|value| value == true);
        let initial = properties.get("value");
        let kind = match (properties.get("kind").and_then(Value::as_str), initial) {
            (Some("text"), None) => Kind::Text(String::new()),
            (Some("text"), Some(_)) => Kind::Text(
                ascii("value", 200)
                    .ok_or("field value needs up to 200 printable ASCII characters")?
                    .to_owned(),
            ),
            (Some("checkbox"), None) => Kind::Checkbox(false),
            (Some("checkbox"), Some(Value::Bool(value))) => Kind::Checkbox(*value),
            _ => {
                return Err(
                    "field kind and value must be text or checkbox with the matching value type",
                );
            }
        };
        Ok(Self {
            name: name.to_owned(),
            label: label.to_owned(),
            kind,
            flags: i64::from(flag("readOnly")) | (i64::from(flag("required")) << 1),
        })
    }
}

fn appearance(
    document: &mut Document,
    resources: &Dictionary,
    width: f32,
    height: f32,
    value: &str,
    checked: bool,
) -> Result<Object, String> {
    let border = vec![0.5_f32.into(), 0.5_f32.into(), (width - 1.0).into(), (height - 1.0).into()];
    let mut operations = vec![
        Operation::new("q", vec![]),
        Operation::new("re", border.clone()),
        Operation::new("W", vec![]),
        Operation::new("n", vec![]),
        Operation::new("re", border),
        Operation::new("S", vec![]),
    ];
    if checked {
        let size = width.min(height);
        operations.extend([
            Operation::new("m", vec![(size * 0.2).into(), (size * 0.48).into()]),
            Operation::new("l", vec![(size * 0.42).into(), (size * 0.25).into()]),
            Operation::new("l", vec![(size * 0.82).into(), (size * 0.77).into()]),
            Operation::new("S", vec![]),
        ]);
    } else if !value.is_empty() {
        operations.extend([
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec![name("Helvetica"), 10.into()]),
            Operation::new("Td", vec![3.into(), ((height - 10.0) / 2.0 + 1.0).into()]),
            Operation::new("Tj", vec![Object::string_literal(value)]),
            Operation::new("ET", vec![]),
        ]);
    }
    operations.push(Operation::new("Q", vec![]));
    let contents =
        Content { operations }.encode().map_err(|_| "Unable to write field appearance")?;
    Ok(Object::Reference(document.add_object(Stream::new(
        dictionary! {
            "Type" => name("XObject"), "Subtype" => name("Form"),
            "BBox" => vec![0.into(), 0.into(), width.into(), height.into()],
            "Resources" => resources.clone(),
        },
        contents,
    ))))
}

pub(super) fn add_widgets(pdf: &[u8], pages: &[LaidPage]) -> Result<Vec<u8>, String> {
    let invalid = || "Unable to attach PDF fields".to_owned();
    let mut document = crate::merge::load(pdf)?;
    let catalog =
        document.trailer.get(b"Root").and_then(Object::as_reference).map_err(|_| invalid())?;
    let font = document.add_object(dictionary! {
        "Type" => name("Font"), "Subtype" => name("Type1"), "BaseFont" => name("Helvetica"),
        "Encoding" => name("WinAnsiEncoding")
    });
    let resources = dictionary! { "Font" => dictionary! { "Helvetica" => font } };
    let mut fields = Vec::new();
    for (id, page) in document.get_pages().into_values().zip(pages) {
        let mut placed: Vec<_> =
            page.node.children.iter().filter(|node| node.field.is_some()).collect();
        placed.sort_by_key(|node| node.paint_index);
        if placed.is_empty() {
            continue;
        }
        let annotations = document.get_dictionary(id).map_err(|_| invalid())?.get(b"Annots").ok();
        let mut widgets = match annotations {
            Some(reference @ Object::Reference(_)) => document
                .dereference(reference)
                .and_then(|(_, object)| object.as_array())
                .map_err(|_| invalid())?
                .clone(),
            Some(object) => object.as_array().map_err(|_| invalid())?.clone(),
            None => Vec::new(),
        };
        for node in placed {
            let field = node.field.as_ref().expect("field nodes only");
            let f = &node.frame;
            let x = page.node.frame.left + f.left;
            let top = page.node.frame.top + f.top;
            if x < 0.0
                || top < 0.0
                || f.width <= 1.0
                || f.height <= 1.0
                || x + f.width > page.width + 0.01
                || top + f.height > page.height + 0.01
            {
                return Err("A PDF field falls outside its page".into());
            }
            let y = page.height - top - f.height;
            let mut widget = dictionary! {
                "Type" => name("Annot"), "Subtype" => name("Widget"), "F" => 4, "P" => id,
                "Rect" => vec![x.into(), y.into(), (x+f.width).into(), (y+f.height).into()],
                "Ff" => field.flags, "T" => Object::string_literal(field.name.as_str()),
                "TU" => Object::string_literal(field.label.as_str()),
            };
            let normal = match &field.kind {
                Kind::Text(value) => {
                    widget.set("FT", name("Tx"));
                    widget.set("V", Object::string_literal(value.as_str()));
                    widget.set("DV", Object::string_literal(value.as_str()));
                    widget.set("MaxLen", 200);
                    appearance(&mut document, &resources, f.width, f.height, value, false)?
                }
                Kind::Checkbox(checked) => {
                    let value = name(if *checked { "Yes" } else { "Off" });
                    widget.set("FT", name("Btn"));
                    widget.set("V", value.clone());
                    widget.set("DV", value.clone());
                    widget.set("AS", value);
                    Object::Dictionary(dictionary! {
                        "Yes" => appearance(&mut document, &resources, f.width, f.height, "", true)?,
                        "Off" => appearance(&mut document, &resources, f.width, f.height, "", false)?,
                    })
                }
            };
            widget.set("AP", dictionary! { "N" => normal });
            let reference = Object::Reference(document.add_object(widget));
            widgets.push(reference.clone());
            fields.push(reference);
        }
        document.get_dictionary_mut(id).map_err(|_| invalid())?.set("Annots", widgets);
    }

    let acro = document.add_object(dictionary! {
        "Fields" => fields, "DR" => resources, "DA" => Object::string_literal("/Helvetica 10 Tf 0 g"),
    });
    document.get_dictionary_mut(catalog).map_err(|_| invalid())?.set("AcroForm", acro);
    let mut result = Vec::new();
    document.save_to(&mut result).map_err(|_| invalid())?;
    Ok(result)
}
