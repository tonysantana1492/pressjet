mod accessibility;

use std::collections::{HashMap, HashSet};

use krilla::tagging::{Tag, TagKind};
use lopdf::{Dictionary, Document, Object, ObjectId, dictionary, text_string};
use serde_json::{Map, Value};

use super::form_appearance::{
    Appearance, BoxSize, ChoiceOption, FieldFont, ListRow, Marks, appearance, color, display_text,
};
use super::paginate::LaidPage;
use super::tree::Node;

const MULTILINE: i64 = 1 << 12;
/// The grey Chromium prints placeholders in, #757575.
const PLACEHOLDER_GREY: [f32; 3] = [117.0 / 255.0; 3];

/// A colour as three numbers from 0 to 1, as field appearances write them.
fn rgb(value: &Value) -> Option<[f32; 3]> {
    let values = value.as_array().filter(|values| values.len() == 3)?;
    let mut color = [0.0; 3];
    for (component, value) in color.iter_mut().zip(values) {
        *component = value.as_f64().filter(|n| (0.0..=1.0).contains(n))? as f32;
    }
    Some(color)
}
const RADIO: i64 = 1 << 15;
const NO_TOGGLE_TO_OFF: i64 = 1 << 14;
const COMBO: i64 = 1 << 17;
const MULTI_SELECT: i64 = 1 << 21;

#[derive(Clone, Debug)]
enum Kind {
    Text {
        multiline: bool,
        value: String,
        default: String,
        /// Drawn while the field is empty, as a browser prints a placeholder or a date mask;
        /// never the field's value.
        placeholder: Option<(String, [f32; 3])>,
    },
    Checkbox {
        value: bool,
        default: bool,
    },
    Radio {
        option: String,
        option_label: Option<String>,
        value: bool,
        default: bool,
    },
    Choice {
        combo: bool,
        multiple: bool,
        options: Vec<ChoiceOption>,
        rows: Vec<ListRow>,
        value: Vec<usize>,
        default: Vec<usize>,
    },
    Signature,
}

#[derive(Clone, Debug)]
pub(super) struct Field {
    pub(super) name: String,
    label: String,
    kind: Kind,
    flags: i64,
    tab_index: Option<u16>,
    appearance: Appearance,
}

fn name(value: &str) -> Object {
    Object::Name(value.as_bytes().to_vec())
}

fn identifier(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn field_label(value: &Value) -> Option<&str> {
    value.as_str().filter(|label| {
        !label.trim().is_empty()
            && label.chars().count() <= 150
            && !label.chars().any(char::is_control)
    })
}

impl Field {
    pub(super) fn border_width(&self) -> f32 {
        self.appearance.border_width
    }

    /// A square textarea widget already paints its own matching CSS border.
    pub(super) fn paints_area_border(&self, width: f32, color: super::style::Color) -> bool {
        matches!(self.kind, Kind::Text { multiline: true, .. })
            && self.appearance.radius == 0.
            && self.appearance.border_width == width
            && color.alpha == 1.
            && self.appearance.border.map(|v| (v * 255.).round() as u8)
                == [color.red, color.green, color.blue]
    }

    /// A field's baseline on a line aligned on baselines, down from its top, as Chromium places
    /// its control: a one-line field's is its text's, a text area's its bottom, a list's
    /// 3 CSS pixels above its bottom, and a checkbox's or radio button's its bottom, its bottom
    /// margin below the baseline.
    pub(super) fn baseline(&self, height: f32) -> Option<f32> {
        match &self.kind {
            Kind::Text { multiline: false, .. } | Kind::Choice { combo: true, .. } => {
                Some(self.appearance.single_baseline(height))
            }
            Kind::Text { multiline: true, .. } => Some(height),
            Kind::Choice { .. } => Some(height - 2.25),
            Kind::Checkbox { .. } | Kind::Radio { .. } => Some(height),
            Kind::Signature => None,
        }
    }

    /// The narrowest or widest content of a field whose width is a `share` of its table cell.
    /// The share says nothing while the columns are measured, so the field asks for the width
    /// the HTML compiler gives a control without one. Short of room its column gives way, as in
    /// a browser, down to where the share is still more than the point a widget needs.
    pub(super) fn content_width(&self, share: f32, least: bool) -> f32 {
        const DRAWN: f32 = 1.2;
        let own = match self.kind {
            Kind::Checkbox { .. } | Kind::Radio { .. } => 18.0,
            _ => 180.0,
        };
        let narrowest = DRAWN / share.max(f32::EPSILON);

        if least { narrowest } else { narrowest.max(own) }
    }

    pub(super) fn parse(properties: &Map<String, Value>) -> Result<Self, &'static str> {
        let name = properties
            .get("name")
            .and_then(Value::as_str)
            .filter(|value| identifier(value))
            .ok_or("field name needs 1 to 64 letters, digits, hyphens or underscores")?;
        let label = properties
            .get("label")
            .and_then(field_label)
            .ok_or("field label needs 1 to 150 printable characters")?;
        let style =
            properties.get("style").and_then(Value::as_object).ok_or("field needs a style")?;
        // A percentage is a share of the containing box, resolved by layout as for any box; a
        // widget that ends up degenerate is refused when it is placed.
        let percentage = |value: &str| {
            value
                .strip_suffix('%')
                .and_then(|number| number.trim().parse::<f64>().ok())
                .is_some_and(|percent| percent > 0.0 && percent <= 100.0)
        };
        for side in ["width", "height"] {
            let valid = match style.get(side) {
                Some(Value::String(value)) => percentage(value),
                Some(value) => value.as_f64().is_some_and(|n| (8.0..=750.0).contains(&n)),
                None => false,
            };
            if !valid {
                return Err("field width and height need 8 to 750 points or a percentage");
            }
        }
        if style.contains_key("transform") {
            return Err("field widgets require untransformed coordinates");
        }
        let kind = properties.get("kind").and_then(Value::as_str).ok_or("field needs a kind")?;
        for (property, applicable) in [
            ("placeholder", matches!(kind, "text" | "multiline")),
            ("placeholderColor", matches!(kind, "text" | "multiline")),
            ("option", kind == "radio"),
            ("optionLabel", kind == "radio"),
            ("options", matches!(kind, "dropdown" | "listbox")),
            ("multiple", kind == "listbox"),
            ("selectedIndices", matches!(kind, "dropdown" | "listbox")),
            ("listRows", kind == "listbox"),
        ] {
            if properties.contains_key(property) && !applicable {
                return Err("a field property does not apply to its kind");
            }
        }
        let flag = |key| {
            properties
                .get(key)
                .map_or(Ok(false), |value| value.as_bool().ok_or("field flag needs a boolean"))
        };
        let initial = properties.get("value");
        let default = properties.get("defaultValue").or(initial);
        let initial = initial.or(default);
        let kind = match kind {
            "text" | "multiline" => {
                let multiline = kind == "multiline";
                let text = |value: Option<&Value>| {
                    value.map_or(Ok(String::new()), |value| {
                        let value = value.as_str().ok_or("field value needs text")?;
                        let value = value.replace("\r\n", "\n").replace('\r', "\n");
                        if value.chars().count() > 200 || !display_text(&value.replace('\t'," "), multiline) {
                            return Err("field value needs up to 200 WinAnsi characters, with newlines only in multiline fields");
                        }
                        Ok(value)
                    })
                };
                let placeholder = properties
                    .get("placeholder")
                    .map(|value| {
                        let text = value.as_str().filter(|text| {
                            !text.is_empty()
                                && text.chars().count() <= 200
                                && display_text(&text.replace('\t'," "), multiline)
                        });
                        let text = text.ok_or(
                            "field placeholder needs up to 200 WinAnsi characters, with newlines only in multiline fields",
                        )?;
                        let color = match properties.get("placeholderColor") {
                            None => PLACEHOLDER_GREY,
                            Some(value) => rgb(value).ok_or(
                                "field placeholderColor needs three numbers between 0 and 1",
                            )?,
                        };
                        Ok::<_, &'static str>((text.to_owned(), color))
                    })
                    .transpose()?;
                if placeholder.is_none() && properties.contains_key("placeholderColor") {
                    return Err("field placeholderColor needs a placeholder");
                }
                Kind::Text {
                    multiline,
                    value: text(initial)?,
                    default: text(default)?,
                    placeholder,
                }
            }
            "checkbox" | "radio" => {
                let checked = |value: Option<&Value>| {
                    value.map_or(Ok(false), |value| {
                        value.as_bool().ok_or("field value needs a boolean")
                    })
                };
                let (value, default) = (checked(initial)?, checked(default)?);
                if kind == "radio" {
                    let option = properties
                        .get("option")
                        .and_then(Value::as_str)
                        .filter(|option| *option != "Off" && identifier(option))
                        .ok_or("radio widgets need an option identifier other than Off")?
                        .to_owned();
                    let option_label = properties
                        .get("optionLabel")
                        .map(|value| {
                            field_label(value)
                                .map(str::to_owned)
                                .ok_or("radio option label needs 1 to 150 printable characters")
                        })
                        .transpose()?;
                    Kind::Radio { option, option_label, value, default }
                } else {
                    Kind::Checkbox { value, default }
                }
            }
            "dropdown" | "listbox" => {
                let indices = properties.get("selectedIndices");
                let options = parse_options(properties.get("options"), indices.is_some())?;
                let multiple = flag("multiple")?;
                let value = select(&options, multiple, initial, indices)?;
                let default = if default == initial {
                    value.clone()
                } else {
                    select(&options, multiple, default, None)?
                };
                let rows = ListRow::parse(&options, properties.get("listRows"))?;
                Kind::Choice { combo: kind == "dropdown", multiple, value, default, rows, options }
            }
            "signature" if initial.is_none() => Kind::Signature,
            "signature" => return Err("a signature field starts empty"),
            _ => return Err("unknown field kind"),
        };
        let tab_index = properties
            .get("tabIndex")
            .map(|value| {
                value
                    .as_u64()
                    .and_then(|value| u16::try_from(value).ok())
                    .filter(|value| *value > 0)
                    .ok_or("field tabIndex needs an integer from 1 to 65535")
            })
            .transpose()?;
        Ok(Self {
            name: name.to_owned(),
            label: label.to_owned(),
            kind,
            flags: i64::from(flag("readOnly")?) | (i64::from(flag("required")?) << 1),
            tab_index,
            appearance: {
                let mut look = Appearance::parse(properties.get("appearance"))?;
                if look.font == FieldFont::Courier
                    && style.get("fontFamily").and_then(Value::as_str) == Some("DejaVu Sans Mono")
                {
                    look.font = FieldFont::PrintMono;
                }
                if look.font == FieldFont::Helvetica
                    && look.line.is_some()
                    && style.get("fontFamily").and_then(Value::as_str) == Some("serif")
                {
                    look.font = FieldFont::PrintSerif;
                }
                if look.font == FieldFont::Helvetica
                    && properties
                        .get("style")
                        .and_then(|v| v.get("fontWeight"))
                        .and_then(Value::as_f64)
                        .is_some_and(|n| n >= 600.)
                {
                    look.font = FieldFont::Bold;
                }
                look
            },
        })
    }
}

fn parse_options(value: Option<&Value>, indexed: bool) -> Result<Vec<ChoiceOption>, &'static str> {
    let invalid = "choice fields need 1 to 100 options with printable WinAnsi labels and selectedIndices for repeated values";
    let items = value
        .and_then(Value::as_array)
        .filter(|items| (1..=100).contains(&items.len()))
        .ok_or(invalid)?;
    let mut values = HashSet::new();
    items
        .iter()
        .map(|item| {
            let group_label = item
                .get("groupLabel")
                .map(|v| {
                    v.as_str()
                        .filter(|s| {
                            s.chars().count() <= 200 && (s.is_empty() || display_text(s, false))
                        })
                        .ok_or(invalid)
                })
                .transpose()?;
            let skip_rows = item
                .get("skipRows")
                .map(|n| n.as_u64().filter(|&n| n <= 1000).ok_or(invalid))
                .transpose()?;
            let (value, label) = if let Some(text) = item.as_str() {
                (text, text)
            } else {
                let item = item
                    .as_object()
                    .filter(|item| {
                        item.len()
                            == 2 + usize::from(skip_rows.is_some())
                                + usize::from(group_label.is_some())
                    })
                    .ok_or(invalid)?;
                (
                    item.get("value").and_then(Value::as_str).ok_or(invalid)?,
                    item.get("label").and_then(Value::as_str).ok_or(invalid)?,
                )
            };
            if value.chars().count() > 200
                || value.chars().any(char::is_control)
                || (!indexed && !values.insert(value))
                || label.is_empty()
                || label.chars().count() > 200
                || !display_text(label, false)
            {
                return Err(invalid);
            }
            Ok(ChoiceOption {
                value: value.to_owned(),
                label: label.to_owned(),
                skip_rows: skip_rows.unwrap_or(0) as usize,
                group_label: group_label.map(str::to_owned),
            })
        })
        .collect()
}

fn select(
    options: &[ChoiceOption],
    multiple: bool,
    value: Option<&Value>,
    indices: Option<&Value>,
) -> Result<Vec<usize>, &'static str> {
    let invalid = "choice selection must name distinct configured options";
    let indices = indices.map(|v| v.as_array().ok_or(invalid)).transpose()?;
    let Some(value) = value else {
        return if indices.is_none_or(Vec::is_empty) { Ok(Vec::new()) } else { Err(invalid) };
    };
    let values = if multiple {
        value.as_array().filter(|values| values.len() <= options.len()).ok_or(invalid)?.as_slice()
    } else {
        std::slice::from_ref(value)
    };
    let mut selected = Vec::new();
    if indices.is_some_and(|a| a.len() != values.len()) {
        return Err(invalid);
    }
    for (at, value) in values.iter().enumerate() {
        let value = value.as_str().ok_or(invalid)?;
        let index = if let Some(indices) = indices {
            indices[at]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|&i| options.get(i).is_some_and(|o| o.value == value))
                .ok_or(invalid)?
        } else {
            options.iter().position(|option| option.value == value).ok_or(invalid)?
        };
        if selected.contains(&index) {
            return Err(invalid);
        }
        selected.push(index);
    }
    selected.sort_unstable();
    Ok(selected)
}

#[derive(Default)]
pub(super) struct Roster(HashMap<String, Registration>);

struct Registration {
    label: String,
    flags: i64,
    radio: Option<RadioRegistration>,
}

#[derive(Default)]
struct RadioRegistration {
    options: HashSet<String>,
    selected: bool,
    default: bool,
}

impl Roster {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn register(&mut self, field: &Field) -> Result<(), &'static str> {
        let radio = match &field.kind {
            Kind::Radio { option, value, default, .. } => Some((option, *value, *default)),
            _ => None,
        };
        use std::collections::hash_map::Entry;
        let registration = match self.0.entry(field.name.clone()) {
            Entry::Vacant(entry) => entry.insert(Registration {
                flags: field.flags,
                label: field.label.clone(),
                radio: radio.map(|_| RadioRegistration::default()),
            }),
            Entry::Occupied(entry) if radio.is_some() && entry.get().radio.is_some() => {
                entry.into_mut()
            }
            Entry::Occupied(_) => return Err("another field has this name"),
        };
        if let Some((option, selected, default)) = radio {
            let group = registration.radio.as_mut().expect("radio registration");
            if registration.label != field.label || registration.flags != field.flags {
                return Err("radio widgets sharing a name need the same label and flags");
            }
            if !group.options.insert(option.clone())
                || (selected && group.selected)
                || (default && group.default)
            {
                return Err(
                    "radio options must be unique with at most one selected and one default",
                );
            }
            group.selected |= selected;
            group.default |= default;
        }
        Ok(())
    }
}

fn with_identity(field: &Field, dictionary: &mut Dictionary) {
    dictionary.set("T", text_string(&field.name));
    dictionary.set("TU", text_string(&field.label));
    dictionary.set("Ff", field.flags);
}

fn set_selection(
    dictionary: &mut Dictionary,
    key: &str,
    options: &[ChoiceOption],
    indices: &[usize],
    multiple: bool,
) {
    if !indices.is_empty() {
        let mut values = indices.iter().map(|&i| text_string(&options[i].value));
        dictionary.set(
            key,
            if multiple { Object::Array(values.collect()) } else { values.next().unwrap() },
        );
    }
}

struct Placed<'a> {
    id: u32,
    field: &'a Field,
    inline_area: bool,
    white_canvas: bool,
    x: f32,
    top: f32,
    size: BoxSize,
}

fn placed<'a>(
    node: &'a Node,
    x: f32,
    top: f32,
    restricted: bool,
    output: &mut Vec<Placed<'a>>,
) -> Result<(), String> {
    let x = x + node.frame.left;
    let top = top + node.frame.top;
    let restricted = restricted || !node.style.transform.is_empty() || node.is_fixed();
    if let Some(field) = &node.field {
        if restricted {
            return Err("PDF fields require untransformed, non-repeating containers".into());
        }
        // In a baseline-aligned inline textarea Chromium paints the
        // control on a whole CSS pixel, including its first text baseline.
        // Preserve the fractional line box for neighbouring runs.
        let inline_area = node.style.pixel_metrics
            && node.style.chromium_pagination
            && node.style.align_self == Some(super::style::Align::Baseline)
            && matches!(field.kind, Kind::Text { multiline: true, .. });
        let top = if inline_area { (top / 0.75).round() * 0.75 } else { top };
        output.push(Placed {
            id: node.id,
            field,
            white_canvas: node.style.chromium_pagination
                && matches!(field.kind, Kind::Text { multiline: true, .. })
                && node.style.background.is_some_and(|color| {
                    [color.red, color.green, color.blue] == [255; 3] && color.alpha == 1.
                })
                && node.style.opacity.unwrap_or(1.) == 1.
                && node.style.extras.as_deref().is_none_or(|e| e.background_image.is_none()),
            inline_area: inline_area
                || (node.style.chromium_pagination
                    && node.style.align_self == Some(super::style::Align::Baseline)
                    && matches!(field.kind, Kind::Text { multiline: false, .. })
                    && field.appearance.radius > 0.),
            x,
            top,
            size: BoxSize { width: node.frame.width, height: node.frame.height },
        });
    }
    for child in &node.children {
        placed(child, x, top, restricted, output)?;
    }
    Ok(())
}

fn annotations(document: &Document, page: ObjectId) -> Result<Vec<Object>, String> {
    let invalid = || "Unable to attach PDF fields".to_owned();
    let dictionary = document.get_dictionary(page).map_err(|_| invalid())?;
    match dictionary.get(b"Annots") {
        Ok(value) => document
            .dereference(value)
            .and_then(|(_, value)| value.as_array())
            .cloned()
            .map_err(|_| invalid()),
        Err(_) => Ok(Vec::new()),
    }
}

pub(super) fn form_tag(node: u32) -> TagKind {
    let id = format!("{}{node}", accessibility::FORM_ID);
    Tag::Form.with_id(Some(id.bytes().into())).into()
}

pub(super) fn add_widgets(
    document: &mut Document,
    pages: &[LaidPage],
    tagged: bool,
) -> Result<(), String> {
    let invalid = || "Unable to attach PDF fields".to_owned();
    let mut tags = tagged.then(|| accessibility::WidgetTags::new(document)).transpose()?;
    let catalog =
        document.trailer.get(b"Root").and_then(Object::as_reference).map_err(|_| invalid())?;
    // Embed a face only once and only for text-bearing controls.
    // Standard 14 substitutes have reader-dependent ascents and descents.
    let mut faces = Dictionary::new();
    let mut used = Vec::new();
    let mut print_sans = false;
    for page in pages {
        let mut widgets = Vec::new();
        placed(&page.node, 0.0, 0.0, false, &mut widgets)?;
        for placed in widgets {
            let face = placed.field.appearance.font;
            if !used.contains(&face) {
                used.push(face);
            }
            print_sans |= page.node.style.chromium_pagination
                && face == FieldFont::Helvetica
                && placed.field.appearance.line.is_some();
        }
    }
    // Keep resource order stable. Helvetica is the AcroForm default.
    for face in [
        FieldFont::Helvetica,
        FieldFont::Bold,
        FieldFont::Courier,
        FieldFont::PrintMono,
        FieldFont::PrintSerif,
    ] {
        if face != FieldFont::Helvetica && !used.contains(&face) {
            continue;
        }
        let font = if tagged
            || (face == FieldFont::Helvetica && print_sans)
            || matches!(face, FieldFont::PrintMono | FieldFont::PrintSerif)
        {
            accessibility::embed_font(document, face)?
        } else {
            document.add_object(dictionary! {
                "Type" => name("Font"), "Subtype" => name("Type1"), "BaseFont" => name(face.name()),
                "Encoding" => name("WinAnsiEncoding")
            })
        };
        faces.set(face.name(), font);
    }
    let resources = dictionary! { "Font" => faces };
    let mut fields = Vec::new();
    let mut radio_parents = HashMap::new();
    let mut signature_fields = false;
    let mut seen = HashSet::new();
    let page_ids = document.get_pages();
    if page_ids.len() != pages.len() {
        return Err(invalid());
    }
    for (id, page) in page_ids.into_values().zip(pages) {
        let mut widgets = Vec::new();
        placed(&page.node, 0.0, 0.0, false, &mut widgets)?;
        if widgets.is_empty() {
            continue;
        }
        widgets.sort_by_key(|placed| {
            (
                placed.field.tab_index.unwrap_or(u16::MAX),
                placed.field.tab_index.is_none(),
                placed.id,
            )
        });
        let custom_order = widgets.iter().any(|placed| placed.field.tab_index.is_some());
        if tagged && !widgets.is_sorted_by_key(|widget| widget.id) {
            return Err("PDF/UA field tabIndex must follow the document reading order".into());
        }
        let mut annotations = annotations(document, id)?;
        for Placed { id: node, field, inline_area, white_canvas, x, top, size } in widgets {
            let phase = top.rem_euclid(0.75);
            // On a shrunk page, the widget is where its box is drawn, at the same scale.
            let (mut x, mut top) = page.map(x, top);
            let mut size =
                BoxSize { width: size.width * page.scale, height: size.height * page.scale };
            let mut look_style = field.appearance.scaled(page.scale);
            look_style.white_canvas = white_canvas && look_style.radius == 0.;
            if page.scale == 1.
                && page.node.style.chromium_pagination
                && look_style.font == FieldFont::PrintMono
                && look_style.line.is_some()
                && matches!(field.kind, Kind::Text { multiline: true, .. })
            {
                look_style.pixel_phase = Some(phase);
            }
            // Snap the final control text after placement. The adjusted
            // baseline travels with the widget for subsequent refills.
            if page.scale == 1.
                && page.node.style.chromium_pagination
                && look_style.font == FieldFont::PrintSerif
                && matches!(
                    field.kind,
                    Kind::Text { multiline: false, .. } | Kind::Choice { combo: true, .. }
                )
                && let Some(line) = &mut look_style.line
            {
                let y = phase + (size.height - line.height) / 2. + line.baseline;
                let shift = (y / 0.75 + 0.501).floor() * 0.75 - y;
                line.baseline = (line.baseline + shift).clamp(0., line.height);
            }
            // Snap the frame, keeping the actual text at its layout origin.
            if inline_area && page.scale == 1. {
                let edge = ((x / 0.75) + 1. / 64.).round() * 0.75;
                look_style.padding_left =
                    look_style.padding_left.map(|pad| (pad + x - edge).max(0.));
                x = edge;
            }
            // Square textarea borders end on CSS pixels. Keep the unsnapped wrap
            // width for text and subsequent refills, including after a PDF save.
            if page.scale == 1.
                && page.node.style.chromium_pagination
                && look_style.line.is_some()
                && look_style.radius == 0.
                && look_style.border_width > 0.
                && matches!(field.kind, Kind::Text { multiline: true, .. })
                && size.width.min(size.height) > 2. * look_style.border_width + 0.75
            {
                let snap = |v: f32| (v / 0.75).round() * 0.75;
                let width = snap(x + size.width) - x;
                let height = snap(top + size.height) - top;
                if x + width <= page.width && top + height <= page.height {
                    if width != size.width {
                        look_style.layout_width = Some(size.width);
                    }
                    size = BoxSize { width, height };
                }
            }
            // Match the centered, aspect-preserving static glyph. Use the
            // final widget bounds for both states, including an empty radio.
            if matches!(field.kind, Kind::Checkbox { .. } | Kind::Radio { .. }) {
                let side = size.width.min(size.height);
                x += (size.width - side) * 0.5;
                top += (size.height - side) * 0.5;
                size = BoxSize { width: side, height: side };
                if matches!(field.kind, Kind::Radio { .. }) {
                    look_style.radius = side * 0.5;
                }
            }
            let BoxSize { width, height } = size;
            if !seen.insert(node) {
                return Err("A PDF field appears on more than one page".into());
            }
            // A page printed as a browser prints it cuts what passes its edges, its fields with
            // the rest. A signature is never put where nobody sees it.
            let cut = page.cuts && !matches!(field.kind, Kind::Signature);
            if !cut
                && (x < 0.0
                    || top < 0.0
                    || width <= 1.0
                    || height <= 1.0
                    || x + width > page.width + 0.01
                    || top + height > page.height + 0.01)
            {
                return Err("A PDF field falls outside its page".into());
            }
            let size = BoxSize { width: width.max(1.0), height: height.max(1.0) };
            let BoxSize { width, height } = size;
            let y = page.media_size().1 - top - height;
            let appearance = |document: &mut Document, marks| {
                appearance(document, &resources, &size, &look_style, marks)
            };
            let mut widget = dictionary! {
                "Type" => name("Annot"), "Subtype" => name("Widget"), "F" => 4, "P" => id,
                "Rect" => vec![x.into(), y.into(), (x+width).into(), (y+height).into()],
            };
            let option_label = match &field.kind {
                Kind::Radio { option_label, .. } => option_label.as_deref(),
                _ => None,
            };
            let widget_label = option_label.unwrap_or(&field.label);
            if tagged || option_label.is_some() {
                widget.set("Contents", text_string(widget_label));
            }
            let mut look = Dictionary::new();
            if let Some(background) = look_style.background {
                look.set("BG", color(background));
            }
            look.set("BC", color(look_style.border));
            widget.set("MK", look);
            widget.set("BS", dictionary! { "W" => look_style.border_width, "S" => name("S") });
            if let Some(layout) = look_style.text_layout() {
                widget.set(super::form_appearance::TEXT_LAYOUT, layout);
            }
            let mut parent = None;
            if !matches!(field.kind, Kind::Radio { .. }) {
                with_identity(field, &mut widget);
            }
            let normal = match &field.kind {
                Kind::Text { multiline, value, default, placeholder } => {
                    widget.set("FT", name("Tx"));
                    widget.set("DA", look_style.default_appearance());
                    widget.set("V", text_string(value));
                    widget.set("DV", text_string(default));
                    widget.set("MaxLen", 200);
                    if *multiline {
                        widget.set("Ff", field.flags | MULTILINE);
                    }
                    match placeholder.as_ref().filter(|_| value.is_empty()) {
                        Some((text, color)) => {
                            appearance(document, Marks::Placeholder(text, *color, *multiline))?
                        }
                        None => appearance(
                            document,
                            Marks::Lines(value.split('\n').collect(), *multiline),
                        )?,
                    }
                }
                Kind::Checkbox { value, default } => {
                    let state = |checked| name(if checked { "Yes" } else { "Off" });
                    widget.set("FT", name("Btn"));
                    widget.set("V", state(*value));
                    widget.set("DV", state(*default));
                    widget.set("AS", state(*value));
                    Object::Dictionary(dictionary! {
                        "Yes" => appearance(document, Marks::Check)?,
                        "Off" => appearance(document, Marks::Empty)?,
                    })
                }
                Kind::Radio { option, value, default, .. } => {
                    let parent_id =
                        *radio_parents.entry(field.name.as_str()).or_insert_with(|| {
                            let mut parent = dictionary! { "FT" => name("Btn"), "V" => name("Off"),
                            "DV" => name("Off"), "Kids" => Vec::<Object>::new() };
                            with_identity(field, &mut parent);
                            parent.set("Ff", field.flags | RADIO | NO_TOGGLE_TO_OFF);
                            let parent = document.add_object(parent);
                            fields.push(Object::Reference(parent));
                            parent
                        });
                    let group = document.get_dictionary_mut(parent_id).map_err(|_| invalid())?;
                    if *value {
                        group.set("V", name(option));
                    }
                    if *default {
                        group.set("DV", name(option));
                    }
                    widget.set("AS", name(if *value { option } else { "Off" }));
                    widget.set("Parent", parent_id);
                    parent = Some(parent_id);
                    let mut states = dictionary! { "Off" => appearance(document, Marks::Empty)? };
                    states.set(option.as_str(), appearance(document, Marks::Radio)?);
                    Object::Dictionary(states)
                }
                Kind::Choice { combo, multiple, options, value, default, rows } => {
                    widget.set("FT", name("Ch"));
                    widget.set("DA", look_style.default_appearance());
                    widget.set(
                        "Ff",
                        field.flags
                            | if *combo {
                                COMBO
                            } else if *multiple {
                                MULTI_SELECT
                            } else {
                                0
                            },
                    );
                    widget.set(
                        "Opt",
                        options
                            .iter()
                            .map(|item| {
                                Object::Array(vec![
                                    text_string(&item.value),
                                    text_string(&item.label),
                                ])
                            })
                            .collect::<Vec<_>>(),
                    );
                    set_selection(&mut widget, "V", options, value, *multiple);
                    set_selection(&mut widget, "DV", options, default, *multiple);
                    if !value.is_empty()
                        && (*multiple
                            || options
                                .iter()
                                .filter(|o| o.value == options[value[0]].value)
                                .count()
                                > 1)
                    {
                        widget.set(
                            "I",
                            value
                                .iter()
                                .map(|&index| Object::Integer(index as i64))
                                .collect::<Vec<_>>(),
                        );
                    }
                    let marks = if *combo {
                        Marks::Lines(
                            value
                                .first()
                                .map(|&index| options[index].label.as_str())
                                .into_iter()
                                .collect(),
                            false,
                        )
                    } else {
                        let top = look_style.first_visible(rows, value, height);
                        if top > 0 {
                            let first = ListRow::expand(rows)
                                .take(top)
                                .filter(|r| matches!(r, ListRow::Option(_)))
                                .count();
                            widget.set("TI", first as i64);
                        }
                        Marks::Options(options, value, rows)
                    };
                    appearance(document, marks)?
                }
                Kind::Signature => {
                    signature_fields = true;
                    widget.set("FT", name("Sig"));
                    appearance(document, Marks::Empty)?
                }
            };
            widget.set("AP", dictionary! { "N" => normal });
            let widget = document.add_object(widget);
            if let Some(tags) = &mut tags {
                tags.attach(document, node, id, widget, widget_label)?;
            }
            let reference = Object::Reference(widget);
            annotations.push(reference.clone());
            if let Some(parent) = parent {
                document
                    .get_dictionary_mut(parent)
                    .and_then(|parent| parent.get_mut(b"Kids"))
                    .and_then(Object::as_array_mut)
                    .map_err(|_| invalid())?
                    .push(reference);
            } else {
                fields.push(reference);
            }
        }
        if custom_order && !tagged {
            document.version = "2.0".into();
        }
        let page = document.get_dictionary_mut(id).map_err(|_| invalid())?;
        if tagged {
            page.set("Tabs", name("S"));
        } else if custom_order {
            page.set("Tabs", name("A"));
        }
        page.set("Annots", annotations);
    }
    let mut acro = dictionary! {
        "Fields" => fields, "DR" => resources, "DA" => Object::string_literal("/Helvetica 10 Tf 0 g"),
    };
    if signature_fields {
        acro.set("SigFlags", 1);
    }
    let acro = document.add_object(acro);
    document.get_dictionary_mut(catalog).map_err(|_| invalid())?.set("AcroForm", acro);
    if let Some(tags) = tags {
        tags.finish(document)?;
    }
    Ok(())
}

#[cfg(test)]
mod choice_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn repeated_export_values_require_matching_indices() {
        let entries = json!([{"label":"A","value":"x"},{"label":"B","value":"x"},"z"]);
        assert!(parse_options(Some(&entries), false).is_err());
        let options = parse_options(Some(&entries), true).unwrap();
        let value = json!(["x", "x"]);
        for indices in [json!([0]), json!([0, 0]), json!([0, 2]), json!([1, 3]), json!([1, -1])] {
            assert!(select(&options, true, Some(&value), Some(&indices)).is_err());
        }
        assert_eq!(select(&options, true, Some(&value), Some(&json!([0, 1]))).unwrap(), [0, 1]);
    }
}
