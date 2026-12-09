//! Shared normal appearance streams for new and updated AcroForm widgets.

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Encoding, Object, ObjectId, Stream, dictionary};
use serde_json::{Map, Value};

const WIN_ANSI: Encoding<'static> = Encoding::SimpleEncoding(b"WinAnsiEncoding");

fn name(value: &str) -> Object {
    Object::Name(value.as_bytes().to_vec())
}

#[derive(Clone, Debug)]
pub(crate) struct ChoiceOption {
    pub value: String,
    pub label: String,
}

#[derive(Clone, Debug)]
pub(super) struct Appearance {
    font_size: f32,
    pub(super) border_width: f32,
    pub(super) background: Option<[f32; 3]>,
    pub(super) border: [f32; 3],
    text: [f32; 3],
}

pub(super) fn display_text(value: &str, multiline: bool) -> bool {
    value.split('\n').all(|line| {
        line.chars().all(|ch| !ch.is_control())
            && WIN_ANSI
                .bytes_to_string(&WIN_ANSI.string_to_bytes(line))
                .is_ok_and(|text| text == line)
    }) && (multiline || !value.contains('\n'))
}

impl Appearance {
    pub(super) fn parse(value: Option<&Value>) -> Result<Self, &'static str> {
        let empty = Map::new();
        let properties = match value {
            Some(value) => value.as_object().ok_or("field appearance must be an object")?,
            None => &empty,
        };
        if properties.keys().any(|key| {
            !["fontSize", "borderWidth", "backgroundColor", "borderColor", "textColor"]
                .contains(&key.as_str())
        }) {
            return Err("unknown field appearance property");
        }
        let number = |key, min, max, fallback| {
            properties.get(key).map_or(Ok(fallback), |value| {
                value
                    .as_f64()
                    .filter(|n| *n >= min && *n <= max)
                    .map(|n| n as f32)
                    .ok_or("field appearance number is out of range")
            })
        };
        let rgb = |key| -> Result<Option<[f32; 3]>, &'static str> {
            let Some(value) = properties.get(key) else { return Ok(None) };
            let invalid = "field appearance color needs three numbers between 0 and 1";
            let values = value.as_array().filter(|values| values.len() == 3).ok_or(invalid)?;
            let mut color = [0.0; 3];
            for (component, value) in color.iter_mut().zip(values) {
                *component =
                    value.as_f64().filter(|n| (0.0..=1.0).contains(n)).ok_or(invalid)? as f32;
            }
            Ok(Some(color))
        };
        Ok(Self {
            font_size: number("fontSize", 4.0, 42.0, 10.0)?,
            border_width: number("borderWidth", 0.0, 5.0, 1.0)?,
            background: rgb("backgroundColor")?,
            border: rgb("borderColor")?.unwrap_or([0.0; 3]),
            text: rgb("textColor")?.unwrap_or([0.0; 3]),
        })
    }

    /// The appearance of a widget drawn at `scale`, as the page around it is.
    pub(super) fn scaled(&self, scale: f32) -> Self {
        Self {
            font_size: self.font_size * scale,
            border_width: self.border_width * scale,
            ..self.clone()
        }
    }

    pub(super) fn default_appearance(&self) -> Object {
        let [r, g, b] = self.text;
        Object::string_literal(format!("/Helvetica {} Tf {r} {g} {b} rg", self.font_size))
    }
}

pub(super) struct BoxSize {
    pub(super) width: f32,
    pub(super) height: f32,
}

pub(super) enum Marks<'a> {
    Lines(Vec<&'a str>, bool),
    /// An empty field's placeholder, in its own colour, at the top when the field is multiline.
    Placeholder(&'a str, [f32; 3], bool),
    Check,
    Radio,
    Options(&'a [ChoiceOption], &'a [usize]),
    Empty,
}

pub(super) fn color(rgb: [f32; 3]) -> Vec<Object> {
    rgb.into_iter().map(Object::Real).collect()
}

pub(super) fn appearance(
    document: &mut Document,
    resources: &Dictionary,
    size: &BoxSize,
    style: &Appearance,
    marks: Marks<'_>,
) -> Result<Object, String> {
    let BoxSize { width, height } = *size;
    let mut operations = vec![
        Operation::new("q", vec![]),
        Operation::new("re", vec![0.into(), 0.into(), width.into(), height.into()]),
        Operation::new("W", vec![]),
        Operation::new("n", vec![]),
    ];
    if let Some(background) = style.background {
        operations.extend([
            Operation::new("rg", color(background)),
            Operation::new("re", vec![0.into(), 0.into(), width.into(), height.into()]),
            Operation::new("f", vec![]),
        ]);
    }
    if style.border_width > 0.0 {
        let inset = style.border_width / 2.0;
        operations.extend([
            Operation::new("RG", color(style.border)),
            Operation::new("w", vec![style.border_width.into()]),
            Operation::new(
                "re",
                vec![
                    inset.into(),
                    inset.into(),
                    (width - style.border_width).into(),
                    (height - style.border_width).into(),
                ],
            ),
            Operation::new("S", vec![]),
        ]);
    }
    operations.push(Operation::new("BMC", vec![name("Tx")]));
    match marks {
        Marks::Check => {
            let size = width.min(height);
            operations.extend([
                Operation::new("RG", color(style.text)),
                Operation::new("w", vec![1.into()]),
                Operation::new("m", vec![(size * 0.2).into(), (size * 0.48).into()]),
                Operation::new("l", vec![(size * 0.42).into(), (size * 0.25).into()]),
                Operation::new("l", vec![(size * 0.82).into(), (size * 0.77).into()]),
                Operation::new("S", vec![]),
            ]);
        }
        Marks::Radio => {
            let (x, y, r) = (width / 2.0, height / 2.0, width.min(height) * 0.23);
            let c = r * 0.552_284_8;
            operations.extend([
                Operation::new("rg", color(style.text)),
                Operation::new("m", vec![(x + r).into(), y.into()]),
                Operation::new(
                    "c",
                    vec![
                        (x + r).into(),
                        (y + c).into(),
                        (x + c).into(),
                        (y + r).into(),
                        x.into(),
                        (y + r).into(),
                    ],
                ),
                Operation::new(
                    "c",
                    vec![
                        (x - c).into(),
                        (y + r).into(),
                        (x - r).into(),
                        (y + c).into(),
                        (x - r).into(),
                        y.into(),
                    ],
                ),
                Operation::new(
                    "c",
                    vec![
                        (x - r).into(),
                        (y - c).into(),
                        (x - c).into(),
                        (y - r).into(),
                        x.into(),
                        (y - r).into(),
                    ],
                ),
                Operation::new(
                    "c",
                    vec![
                        (x + c).into(),
                        (y - r).into(),
                        (x + r).into(),
                        (y - c).into(),
                        (x + r).into(),
                        y.into(),
                    ],
                ),
                Operation::new("f", vec![]),
            ]);
        }
        Marks::Lines(lines, top) => {
            let start = if top {
                height - style.font_size - 2.0
            } else {
                (height - style.font_size) / 2.0 + 1.0
            };
            for (i, line) in lines.into_iter().enumerate() {
                let y = start - i as f32 * (style.font_size + 2.0);
                if y + style.font_size < 0.0 {
                    break;
                }
                draw_text(&mut operations, line, y, style);
            }
        }
        Marks::Placeholder(text, color, top) => {
            let y = if top {
                height - style.font_size - 2.0
            } else {
                (height - style.font_size) / 2.0 + 1.0
            };
            draw_text(&mut operations, text, y, &Appearance { text: color, ..style.clone() });
        }
        Marks::Options(options, selected) => {
            let row = style.font_size + 3.0;
            for (index, option) in options.iter().enumerate() {
                let y = height - (index + 1) as f32 * row;
                if y < 0.0 {
                    break;
                }
                if selected.contains(&index) {
                    operations.extend([
                        Operation::new("rg", color([0.82, 0.90, 1.0])),
                        Operation::new(
                            "re",
                            vec![1.into(), y.into(), (width - 2.0).into(), row.into()],
                        ),
                        Operation::new("f", vec![]),
                    ]);
                }
                draw_text(&mut operations, &option.label, y + 2.0, style);
            }
        }
        Marks::Empty => {}
    }
    operations.extend([Operation::new("EMC", vec![]), Operation::new("Q", vec![])]);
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

fn draw_text(operations: &mut Vec<Operation>, value: &str, y: f32, style: &Appearance) {
    operations.extend([
        Operation::new("rg", color(style.text)),
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec![name("Helvetica"), style.font_size.into()]),
        Operation::new("Td", vec![3.into(), y.into()]),
        Operation::new("Tj", vec![Object::string_literal(WIN_ANSI.string_to_bytes(value))]),
        Operation::new("ET", vec![]),
    ]);
}

pub(crate) enum VariableValue<'a> {
    Text(&'a str, bool),
    Choice(&'a [ChoiceOption], &'a [usize], bool),
}

/// Rebuilds a variable-text appearance using the same renderer as new widgets. Older
/// Pressjet PDFs also use the form-level Helvetica resource and default appearance.
pub(crate) fn refresh_appearance(
    document: &mut Document,
    id: ObjectId,
    widget: &Dictionary,
    resources: &Dictionary,
    da: Option<&Object>,
    value: &VariableValue<'_>,
) -> crate::acroform::Result<()> {
    use crate::acroform::{FormError, optional};

    let unsupported = FormError::UnsupportedForm;
    let fonts = resources
        .get_deref(b"Font", document)
        .and_then(Object::as_dict)
        .map_err(|_| unsupported)?;
    let font = fonts
        .get_deref(b"Helvetica", document)
        .and_then(Object::as_dict)
        .map_err(|_| unsupported)?;
    if !font
        .get(b"BaseFont")
        .and_then(Object::as_name)
        .is_ok_and(|name| matches!(name, b"Helvetica" | b"LiberationSans"))
        || !font
            .get(b"Encoding")
            .and_then(Object::as_name)
            .is_ok_and(|name| name == b"WinAnsiEncoding")
    {
        return Err(unsupported);
    }
    let da = da
        .and_then(|da| da.as_str().ok())
        .and_then(|da| std::str::from_utf8(da).ok())
        .ok_or(unsupported)?;
    let mut tokens = da.split_ascii_whitespace();
    let num =
        |number: &str| number.parse::<f32>().ok().filter(|n| n.is_finite()).ok_or(unsupported);
    let (Some("/Helvetica"), Some(size), Some("Tf")) =
        (tokens.next(), tokens.next(), tokens.next())
    else {
        return Err(unsupported);
    };
    let font_size = num(size)?;
    if !(4.0..=42.0).contains(&font_size) {
        return Err(unsupported);
    }
    let text = match tokens.collect::<Vec<_>>().as_slice() {
        [g, "g"] => [num(g)?; 3],
        [r, g, b, "rg"] => [num(r)?, num(g)?, num(b)?],
        _ => return Err(unsupported),
    };
    let rect = optional(document, widget, b"Rect")?
        .and_then(|value| value.as_array().ok())
        .filter(|rect| rect.len() == 4)
        .ok_or(unsupported)?;
    let coord = |i: usize| rect[i].as_float().map_err(|_| unsupported);
    let width = coord(2)? - coord(0)?;
    let height = coord(3)? - coord(1)?;
    if !(1.0..=750.0).contains(&width) || !(1.0..=750.0).contains(&height) {
        return Err(unsupported);
    }
    let mk = optional(document, widget, b"MK")?.and_then(|value| value.as_dict().ok());
    if mk.and_then(|mk| mk.get(b"R").ok()).is_some_and(|r| r.as_i64().ok() != Some(0)) {
        return Err(unsupported);
    }
    let rgb = |key: &[u8]| -> crate::acroform::Result<Option<[f32; 3]>> {
        let Some(value) = mk.and_then(|mk| mk.get(key).ok()) else { return Ok(None) };
        let array = value.as_array().map_err(|_| unsupported)?;
        let component = |i: usize| array[i].as_float().map_err(|_| unsupported);
        match array.len() {
            0 => Ok(None),
            1 => Ok(Some([component(0)?; 3])),
            3 => Ok(Some([component(0)?, component(1)?, component(2)?])),
            _ => Err(unsupported),
        }
    };
    let bs = optional(document, widget, b"BS")?.and_then(|value| value.as_dict().ok());
    if bs.and_then(|bs| bs.get(b"S").ok()).is_some_and(|s| !s.as_name().is_ok_and(|s| s == b"S")) {
        return Err(unsupported);
    }
    let border_width = bs
        .and_then(|bs| bs.get(b"W").ok())
        .map(Object::as_float)
        .transpose()
        .map_err(|_| unsupported)?
        .unwrap_or(1.0);
    if !(0.0..=5.0).contains(&border_width) {
        return Err(unsupported);
    }
    let style = Appearance {
        font_size,
        border_width,
        text,
        border: rgb(b"BC")?.unwrap_or([0.0; 3]),
        background: rgb(b"BG")?,
    };
    let marks = match value {
        VariableValue::Text(text, multiline) => {
            if !display_text(text, *multiline) {
                return Err(FormError::InvalidValues);
            }
            Marks::Lines(text.split('\n').collect(), *multiline)
        }
        VariableValue::Choice(options, indices, combo) => {
            if options.iter().any(|option| !display_text(&option.label, false)) {
                return Err(unsupported);
            }
            if *combo {
                Marks::Lines(
                    indices.first().map(|&i| options[i].label.as_str()).into_iter().collect(),
                    false,
                )
            } else {
                Marks::Options(options, indices)
            }
        }
    };
    let appearance = appearance(document, resources, &BoxSize { width, height }, &style, marks)
        .map_err(|_| FormError::WriteFailed)?;
    document
        .get_dictionary_mut(id)
        .map_err(|_| FormError::InvalidForm)?
        .set("AP", dictionary! { "N" => appearance });
    Ok(())
}
