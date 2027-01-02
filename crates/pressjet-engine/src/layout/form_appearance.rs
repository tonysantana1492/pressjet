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
    pub skip_rows: usize,
    // A group title is part of the initial appearance, never a PDF choice.
    pub group_label: Option<String>,
}

/// Visible list rows can include non-selectable headings and hidden slots.
/// The option indices, rather than row numbers, are used by /Opt and /I.
#[derive(Clone, Debug)]
pub(super) enum ListRow {
    Option(usize),
    Header(String),
    Blank(usize),
}

impl ListRow {
    // Keep long runs of legacy skipRows compact, even when the layout
    // engine clones a field while measuring a fragmented table.
    pub(super) fn expand(rows: &[Self]) -> impl Iterator<Item = &Self> {
        rows.iter().flat_map(|row| {
            std::iter::repeat_n(
                row,
                match row {
                    Self::Blank(n) => *n,
                    _ => 1,
                },
            )
        })
    }

    pub(super) fn parse(
        options: &[ChoiceOption],
        rows: Option<&Value>,
    ) -> Result<Vec<Self>, &'static str> {
        let invalid = "listRows must contain each option index once in order, with optional headings or blank rows";
        let mut result = Vec::new();
        if let Some(rows) = rows {
            let mut next = 0;
            for row in rows.as_array().filter(|a| a.len() <= 1000).ok_or(invalid)? {
                if row.is_null() {
                    result.push(Self::Blank(1));
                } else if row.as_u64() == Some(next as u64) {
                    result.push(Self::Option(next));
                    next += 1;
                } else if let Some(title) =
                    row.as_str().filter(|s| s.chars().count() <= 200 && display_text(s, false))
                {
                    result.push(Self::Header(title.to_owned()));
                } else {
                    return Err(invalid);
                }
            }
            if next != options.len() {
                return Err(invalid);
            }
        } else {
            for (index, option) in options.iter().enumerate() {
                if option.skip_rows > 0 {
                    result.push(Self::Blank(option.skip_rows));
                }
                if let Some(title) = option.group_label.as_ref().filter(|s| !s.is_empty()) {
                    result.push(Self::Header(title.clone()));
                }
                result.push(Self::Option(index));
            }
        }
        Ok(result)
    }
}

/// The face a field uses for both the initial appearance and later edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldFont {
    Helvetica,
    Bold,
    Courier,
    PrintMono,
    PrintSerif,
}

impl FieldFont {
    fn mono(self) -> bool {
        matches!(self, Self::Courier | Self::PrintMono)
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Helvetica => "Helvetica",
            Self::Bold => "Helvetica-Bold",
            Self::Courier => "Courier",
            Self::PrintMono => "DejaVuSansMono",
            Self::PrintSerif => "LiberationSerif",
        }
    }
}

/// Lines of text set as CSS lines: each `height` tall, its baseline `baseline` below its top.
#[derive(Clone, Copy, Debug)]
pub(super) struct TextLine {
    pub(super) height: f32,
    pub(super) baseline: f32,
}

#[derive(Clone, Debug)]
pub(super) struct Appearance {
    font_size: f32,
    pub(super) font: FieldFont,
    pub(super) line: Option<TextLine>,
    /// From the left edge to the text; `None` keeps the first appearances' 3 points, at any scale.
    pub(super) padding_left: Option<f32>,
    padding_top: f32,
    /// Offset of an unscaled browser textarea within the page's CSS pixel grid.
    pub(super) pixel_phase: Option<f32>,
    pub(super) white_canvas: bool,
    /// Width for wrapping before a square textarea's right edge was snapped.
    pub(super) layout_width: Option<f32>,
    padding_right: Option<f32>,
    wrap_text: bool,
    tracking: f32,
    date_gap: f32,
    transparent_text: bool,
    case: Option<LetterCase>,
    pub(super) border_width: f32,
    pub(super) background: Option<[f32; 3]>,
    pub(super) border: [f32; 3],
    text: [f32; 3],
    /// The corners' radius; half the box or more draws a circle.
    pub(super) radius: f32,
    /// A checked box or button drawn as Chromium draws it: box, ring and dot in this color and
    /// the check mark white.
    accent: Option<[f32; 3]>,
}

pub(super) fn display_text(value: &str, multiline: bool) -> bool {
    value.replace('\u{a0}', " ").split('\n').all(|line| {
        line.chars().all(|ch| !ch.is_control())
            && WIN_ANSI
                .bytes_to_string(&WIN_ANSI.string_to_bytes(line))
                .is_ok_and(|text| text == line)
    }) && (multiline || !value.contains('\n'))
}

#[derive(Clone, Copy, Debug)]
enum LetterCase {
    Upper,
    Lower,
}

impl Appearance {
    fn display<'a>(&self, text: &'a str) -> std::borrow::Cow<'a, str> {
        match self.case {
            Some(LetterCase::Upper) => text.to_uppercase().into(),
            Some(LetterCase::Lower) => text.to_lowercase().into(),
            None => text.into(),
        }
    }

    pub(super) fn first_visible(&self, rows: &[ListRow], selected: &[usize], height: f32) -> usize {
        let Some(&first) = selected.first() else { return 0 };
        let (step, padding) =
            self.line.map_or((self.font_size + 3., 0.), |line| (line.height, self.padding_top));
        let capacity = ((height - padding) / step).floor().max(1.) as usize;
        ListRow::expand(rows)
            .position(|r| matches!(r, ListRow::Option(i) if *i == first))
            .map_or(0, |i| (i + 1).saturating_sub(capacity))
    }

    pub(super) fn parse(value: Option<&Value>) -> Result<Self, &'static str> {
        let empty = Map::new();
        let properties = match value {
            Some(value) => value.as_object().ok_or("field appearance must be an object")?,
            None => &empty,
        };
        if properties.keys().any(|key| {
            ![
                "fontSize",
                "borderWidth",
                "backgroundColor",
                "borderColor",
                "textColor",
                "fontFamily",
                "lineHeight",
                "baseline",
                "paddingLeft",
                "paddingTop",
                "paddingRight",
                "wrapText",
                "textTransform",
                "transparentText",
                "letterSpacing",
                "dateSegmentPadding",
                "borderRadius",
                "accentColor",
            ]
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
        let font = match properties.get("fontFamily") {
            None => FieldFont::Helvetica,
            Some(value) => match value.as_str() {
                Some("Helvetica") => FieldFont::Helvetica,
                Some("Courier") => FieldFont::Courier,
                _ => return Err("field appearance fontFamily is Helvetica or Courier"),
            },
        };
        let line = match (properties.get("lineHeight"), properties.get("baseline")) {
            (None, None) => None,
            (Some(_), Some(_)) => {
                let height = number("lineHeight", 4.0, 100.0, 0.0)?;
                let baseline = number("baseline", 0.0, 100.0, 0.0)?;
                if baseline > height {
                    return Err("field appearance baseline is within its lineHeight");
                }
                Some(TextLine { height, baseline })
            }
            _ => return Err("field appearance lineHeight and baseline go together"),
        };
        Ok(Self {
            font_size: number("fontSize", 4.0, 42.0, 10.0)?,
            font,
            line,
            padding_left: properties
                .contains_key("paddingLeft")
                .then(|| number("paddingLeft", 0.0, 50.0, 3.0))
                .transpose()?,
            pixel_phase: None,
            white_canvas: false,
            layout_width: None,
            padding_top: number("paddingTop", 0.0, 50.0, 2.0)?,
            padding_right: properties
                .contains_key("paddingRight")
                .then(|| number("paddingRight", 0., 50., 0.))
                .transpose()?,
            tracking: number("letterSpacing", -100., 100., 0.)?,
            date_gap: number("dateSegmentPadding", 0., 50., 0.)?,
            transparent_text: properties
                .get("transparentText")
                .map_or(Ok(false), |v| v.as_bool().ok_or("transparentText must be boolean"))?,
            case: match properties.get("textTransform") {
                None => None,
                Some(v) if v == "uppercase" => Some(LetterCase::Upper),
                Some(v) if v == "lowercase" => Some(LetterCase::Lower),
                _ => return Err("field appearance textTransform is uppercase or lowercase"),
            },
            wrap_text: properties
                .get("wrapText")
                .map_or(Ok(false), |v| v.as_bool().ok_or("wrapText must be boolean"))?,
            border_width: number("borderWidth", 0.0, 5.0, 1.0)?,
            background: rgb("backgroundColor")?,
            border: rgb("borderColor")?.unwrap_or([0.0; 3]),
            text: rgb("textColor")?.unwrap_or([0.0; 3]),
            radius: number("borderRadius", 0.0, 100.0, 0.0)?,
            accent: rgb("accentColor")?,
        })
    }

    /// The appearance of a widget drawn at `scale`, as the page around it is.
    pub(super) fn scaled(&self, scale: f32) -> Self {
        Self {
            font_size: self.font_size * scale,
            tracking: self.tracking * scale,
            date_gap: self.date_gap * scale,
            border_width: self.border_width * scale,
            line: self.line.map(|line| TextLine {
                height: line.height * scale,
                baseline: line.baseline * scale,
            }),
            padding_left: self.padding_left.map(|padding| padding * scale),
            padding_top: self.padding_top * scale,
            padding_right: self.padding_right.map(|n| n * scale),
            radius: self.radius * scale,
            ..self.clone()
        }
    }

    pub(super) fn default_appearance(&self) -> Object {
        let [r, g, b] = self.text;
        Object::string_literal(format!(
            "/{} {} Tf {r} {g} {b} rg",
            self.font.name(),
            self.font_size
        ))
    }

    /// How the field sets its text where that differs from the first appearances (lines of a
    /// set height, a set left or top padding), as the widget keeps it under [`TEXT_LAYOUT`], so
    /// an appearance made again when the form is filled sets its text the same way. `None` for
    /// a field that sets its text as the first appearances did, whose widget is unchanged.
    pub(super) fn text_layout(&self) -> Option<Dictionary> {
        if self.line.is_none()
            && self.padding_left.is_none()
            && self.padding_top == 2.0
            && self.padding_right.is_none()
            && !self.white_canvas
            && !self.wrap_text
            && self.tracking == 0.
            && self.date_gap == 0.
            && !self.transparent_text
            && self.case.is_none()
        {
            return None;
        }
        let mut layout = dictionary! { "PaddingTop" => self.padding_top };
        if let Some(line) = self.line {
            layout.set("LineHeight", line.height);
            layout.set("Baseline", line.baseline);
        }
        if let Some(padding) = self.padding_left {
            layout.set("PaddingLeft", padding);
        }
        if self.white_canvas {
            layout.set("WhiteCanvas", true);
        }
        if let Some(phase) = self.pixel_phase {
            layout.set("PixelPhase", phase);
        }
        if let Some(width) = self.layout_width {
            layout.set("LayoutWidth", width);
        }
        if self.wrap_text {
            layout.set("WrapText", true);
        }
        if let Some(right) = self.padding_right {
            layout.set("PaddingRight", right);
        }
        if self.tracking != 0. {
            layout.set("Tracking", self.tracking);
        }
        if self.date_gap != 0. {
            layout.set("DateGap", self.date_gap);
        }
        if self.transparent_text {
            layout.set("TransparentText", true);
        }
        if let Some(case) = self.case {
            layout.set("Uppercase", matches!(case, LetterCase::Upper));
        }
        Some(layout)
    }

    /// How far below the top of a one-line field its text's baseline is.
    pub(super) fn single_baseline(&self, height: f32) -> f32 {
        match self.line {
            Some(line) => (height - line.height) / 2.0 + line.baseline,
            None => height - ((height - self.font_size) / 2.0 + 1.0),
        }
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
    Options(&'a [ChoiceOption], &'a [usize], &'a [ListRow]),
    Empty,
}

/// A rectangle with corners of radius `radius`, at most half its shorter side, as a path.
fn rounded(x: f32, y: f32, width: f32, height: f32, radius: f32) -> Vec<Operation> {
    let r = radius.min(width / 2.0).min(height / 2.0);
    if r <= 0.0 {
        return vec![Operation::new("re", vec![x.into(), y.into(), width.into(), height.into()])];
    }
    // The distance of a quarter circle's control points from its ends.
    let k = r * (1.0 - 0.552_284_8);
    let (right, top) = (x + width, y + height);
    let point = |px: f32, py: f32| vec![px.into(), py.into()];
    let curve = |points: [f32; 6]| {
        Operation::new("c", points.into_iter().map(Object::from).collect::<Vec<_>>())
    };
    vec![
        Operation::new("m", point(x + r, y)),
        Operation::new("l", point(right - r, y)),
        curve([right - k, y, right, y + k, right, y + r]),
        Operation::new("l", point(right, top - r)),
        curve([right, top - k, right - k, top, right - r, top]),
        Operation::new("l", point(x + r, top)),
        curve([x + k, top, x, top - k, x, top - r]),
        Operation::new("l", point(x, y + r)),
        curve([x, y + k, x + k, y, x + r, y]),
        Operation::new("h", vec![]),
    ]
}

pub(super) fn color(rgb: [f32; 3]) -> Vec<Object> {
    rgb.into_iter().map(Object::from).collect()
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
    // A checked box or button with an accent is drawn in it, its box filled when it is a box.
    let accent = style.accent.filter(|_| matches!(marks, Marks::Check | Marks::Radio));
    let fill = match marks {
        Marks::Check => accent.or(style.background),
        _ => style.background,
    };
    if let Some(background) = fill {
        operations.push(Operation::new("rg", color(background)));
        operations.extend(rounded(0.0, 0.0, width, height, style.radius));
        operations.push(Operation::new("f", vec![]));
    }
    if style.border_width > 0.0 {
        let inset = style.border_width / 2.0;
        operations.extend([
            Operation::new("RG", color(accent.unwrap_or(style.border))),
            Operation::new("w", vec![style.border_width.into()]),
        ]);
        operations.extend(rounded(
            inset,
            inset,
            width - style.border_width,
            height - style.border_width,
            (style.radius - inset).max(0.0),
        ));
        operations.push(Operation::new("S", vec![]));
    }
    // The page already carries the canvas and resize grip. Repaint just the
    // inside edge of the stroke so the transparent widget leaves the grip visible.
    let edge = style.border_width;
    if style.white_canvas && fill.is_none() && edge > 0. && width.min(height) > 2. * edge {
        let w = width - 2. * edge;
        let h = height - 2. * edge;
        let inner = || {
            Operation::new("re", vec![edge.into(), edge.into(), w.into(), h.into()])
        };
        operations.extend([
            Operation::new("q", vec![]),
            inner(),
            Operation::new("W", vec![]),
            Operation::new("n", vec![]),
            Operation::new("RG", color([1.; 3])),
            Operation::new("w", vec![edge.min(1.5).into()]),
            inner(),
            Operation::new("S", vec![]),
            Operation::new("Q", vec![]),
        ]);
    }
    operations.push(Operation::new("BMC", vec![name("Tx")]));
    // Keep an unstyled placeholder as one text-show operation. It is
    // a hint in the appearance, separate from the editable value.
    let input_value = matches!(marks, Marks::Lines(..));
    let placeholder_style;
    let (marks, style) = if let Marks::Placeholder(text, color, top) = marks {
        placeholder_style = Appearance { text: color, ..style.clone() };
        (Marks::Lines(text.split('\n').collect(), top), &placeholder_style)
    } else {
        (marks, style)
    };
    match marks {
        Marks::Check => {
            let size = width.min(height);
            operations.extend([
                Operation::new("RG", color(if accent.is_some() { [1.0; 3] } else { style.text })),
                // Chromium's white check is two pixels wide on a 13-pixel box.
                Operation::new("w", vec![if accent.is_some() { size * 0.18 } else { 1.0 }.into()]),
                Operation::new("m", vec![(size * 0.2).into(), (size * 0.48).into()]),
                Operation::new("l", vec![(size * 0.42).into(), (size * 0.25).into()]),
                Operation::new("l", vec![(size * 0.82).into(), (size * 0.77).into()]),
                Operation::new("S", vec![]),
            ]);
        }
        Marks::Radio => {
            // Chromium's checked button holds a dot of 3.7 pixels' radius in its 13 pixels.
            let share = if accent.is_some() { 0.285 } else { 0.23 };
            let (x, y, r) = (width / 2.0, height / 2.0, width.min(height) * share);
            let c = r * 0.552_284_8;
            operations.extend([
                Operation::new("rg", color(accent.unwrap_or(style.text))),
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
            let (start, step) = first_line(style, height, top);
            // Chromium snaps a control's viewport to CSS pixels.
            let right = style
                .padding_right
                .map_or(width, |padding| (width / 0.75).round() * 0.75 - padding);
            // Wrapping uses the layout width before the paint clip snaps.
            let measure = if top && style.wrap_text {
                style.layout_width.unwrap_or(width) - style.padding_right.unwrap_or(0.)
            } else {
                right
            };
            let available = (measure - style.padding_left.unwrap_or(3.)).max(0.);
            if style.padding_right.is_some() {
                operations.extend([
                    Operation::new(
                        "re",
                        vec![0.into(), 0.into(), right.max(0.).into(), height.into()],
                    ),
                    Operation::new("W", vec![]),
                    Operation::new("n", vec![]),
                ]);
            }
            let lines = lines
                .into_iter()
                .flat_map(|line| visual_lines(&style.display(line), style, available, top));
            for (i, line) in lines.enumerate() {
                let line = line.as_str();
                let y = start - i as f32 * step;
                if y + style.font_size < 0.0 {
                    break;
                }
                if top && style.line.is_some() && y < style.border_width {
                    if style.font.mono() {
                        let standard = resources
                            .get_deref(b"Font", document)
                            .and_then(Object::as_dict)
                            .and_then(|fonts| {
                                fonts.get_deref(style.font.name().as_bytes(), document)
                            })
                            .and_then(Object::as_dict)
                            .and_then(|font| font.get(b"BaseFont"))
                            .and_then(Object::as_name)
                            .is_ok_and(|name| name == b"Courier");
                        draw_partial_row(&mut operations, line, y, size, style, standard);
                    }
                    continue;
                }
                // Keep clipping in layout coordinates. For full rows, paint each
                // baseline on the page grid, including after a form refill.
                let y = if let Some(phase) = style.pixel_phase {
                    let step_px = (step / 0.75 * 64.).round() / 64.;
                    let first = mono_baseline(style.font_size, step_px * 0.75);
                    let top_px = (phase + style.padding_top + first) / 0.75;
                    height + phase - (top_px + i as f32 * step_px + 0.501).floor() * 0.75
                } else {
                    y
                };
                draw_line(&mut operations, line, y, style, input_value);
            }
        }
        Marks::Placeholder(..) => unreachable!("placeholder uses the same lines as a value"),
        Marks::Options(options, selected, rows) => {
            // Rows of a set line height start below the top padding, their text on its baseline.
            let (row, first, text_at) = match style.line {
                Some(line) => (line.height, style.padding_top, line.height - line.baseline),
                None => (style.font_size + 3.0, 0.0, 2.0),
            };
            let start = style.first_visible(rows, selected, height);
            for (n, entry) in ListRow::expand(rows).skip(start).enumerate() {
                let y = height - first - (n + 1) as f32 * row;
                if y < 0. {
                    break;
                }
                let index = match entry {
                    ListRow::Blank(_) => continue,
                    ListRow::Header(title) => {
                        draw_text(&mut operations, &style.display(title), y + text_at, style);
                        continue;
                    }
                    ListRow::Option(i) => *i,
                };
                let option = &options[index];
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
                if option.group_label.is_some() {
                    let mut indented = style.clone();
                    indented.padding_left = Some(style.padding_left.unwrap_or(3.) + 13.5);
                    draw_text(
                        &mut operations,
                        &style.display(&option.label),
                        y + text_at,
                        &indented,
                    );
                } else {
                    draw_text(&mut operations, &style.display(&option.label), y + text_at, style);
                }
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

/// The baseline of a field's first line of text, up from its bottom, and the step to the next.
fn first_line(style: &Appearance, height: f32, top: bool) -> (f32, f32) {
    match style.line {
        Some(line) if top => (height - style.padding_top - line.baseline, line.height),
        Some(line) => (height - style.single_baseline(height), line.height),
        None if top => (height - style.font_size - 2.0, style.font_size + 2.0),
        None => ((height - style.font_size) / 2.0 + 1.0, style.font_size + 2.0),
    }
}

/// Liberation Mono Regular, indexed by WinAnsi byte. Each entry gives
/// xMin, yMax and xMax in 2048 units per em. Keep only these metrics
/// in the editor so a form refill never links the rendering font catalog.
/// The test below derives every entry from the shipped font.
#[rustfmt::skip]
const MONO_INK: [[i16; 3]; 256] = [
    [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0],
    [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0],
    [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0],
    [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0],
    [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0],
    [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0],
    [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0],
    [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0],
    [0, 0, 0], [515, 1348, 713], [277, 1484, 950], [54, 1349, 1163],
    [66, 1476, 1150], [0, 1361, 1230], [43, 1357, 1185], [502, 1484, 726],
    [342, 1484, 891], [336, 1484, 885], [248, 1483, 980], [116, 1182, 1111],
    [259, 299, 693], [334, 624, 894], [496, 299, 731], [114, 1484, 1113],
    [124, 1370, 1103], [148, 1349, 1130], [144, 1370, 1084], [128, 1370, 1099],
    [103, 1349, 1125], [128, 1349, 1099], [151, 1370, 1096], [158, 1349, 1069],
    [133, 1370, 1094], [141, 1370, 1087], [496, 1082, 731], [352, 1082, 786],
    [116, 1194, 1111], [116, 1004, 1111], [116, 1194, 1111], [94, 1370, 1073],
    [44, 1484, 1189], [0, 1349, 1228], [162, 1349, 1152], [113, 1370, 1142],
    [162, 1349, 1125], [162, 1349, 1122], [194, 1349, 1085], [113, 1370, 1103],
    [162, 1349, 1066], [202, 1349, 1025], [176, 1349, 986], [162, 1349, 1227],
    [237, 1349, 1100], [129, 1349, 1099], [162, 1349, 1066], [102, 1370, 1126],
    [162, 1349, 1119], [102, 1370, 1137], [162, 1349, 1177], [79, 1370, 1128],
    [76, 1349, 1152], [142, 1349, 1085], [10, 1349, 1218], [0, 1349, 1228],
    [36, 1349, 1193], [36, 1349, 1192], [73, 1349, 1155], [410, 1484, 957],
    [115, 1484, 1114], [270, 1484, 817], [133, 1349, 1094], [-5, -124, 1233],
    [402, 1460, 826], [128, 1102, 1160], [179, 1484, 1090], [130, 1102, 1080],
    [138, 1484, 1049], [133, 1102, 1094], [138, 1484, 1099], [143, 1099, 1054],
    [185, 1484, 1049], [143, 1484, 1125], [117, 1484, 836], [236, 1484, 1125],
    [267, 1484, 1116], [99, 1102, 1124], [179, 1102, 1049], [130, 1102, 1097],
    [179, 1104, 1090], [138, 1098, 1050], [242, 1102, 1045], [167, 1099, 1060],
    [190, 1364, 1017], [185, 1082, 1055], [69, 1082, 1159], [21, 1082, 1208],
    [94, 1082, 1133], [66, 1082, 1161], [147, 1082, 1068], [227, 1484, 1061],
    [531, 1484, 697], [167, 1484, 1001], [108, 807, 1120], [336, 956, 891],
    [91, 1370, 1123], [336, 956, 891], [349, 259, 783], [234, 1369, 1069],
    [178, 258, 1051], [117, 219, 1112], [182, 1483, 1046], [182, 1483, 1046],
    [283, 1460, 945], [0, 1411, 1228], [79, 1704, 1128], [346, 940, 861],
    [20, 1355, 1221], [336, 956, 891], [73, 1704, 1155], [336, 956, 891],
    [336, 956, 891], [397, 1484, 831], [399, 1484, 833], [177, 1484, 1050],
    [178, 1484, 1051], [336, 956, 891], [170, 588, 1058], [-10, 588, 1238],
    [255, 1449, 972], [4, 1483, 1224], [167, 1460, 1060], [366, 940, 881],
    [28, 1102, 1204], [336, 956, 891], [147, 1460, 1068], [36, 1629, 1192],
    [0, 0, 0], [515, 1082, 713], [-52, 1475, 1094], [56, 1370, 1171],
    [158, 1139, 1071], [52, 1349, 1176], [531, 1454, 697], [159, 1484, 1068],
    [335, 1403, 892], [31, 1484, 1197], [206, 1432, 1021], [127, 940, 1120],
    [116, 754, 1111], [334, 624, 894], [31, 1484, 1197], [-5, 1618, 1233],
    [327, 1370, 901], [116, 1219, 1111], [312, 1421, 916], [306, 1421, 921],
    [402, 1460, 826], [144, 1082, 1084], [127, 1349, 1080], [496, 719, 731],
    [119, 0, 483], [285, 1410, 923], [226, 1432, 1002], [107, 940, 1100],
    [27, 1349, 1229], [17, 1349, 1200], [11, 1361, 1229], [153, 1081, 1132],
    [0, 1703, 1228], [0, 1704, 1228], [0, 1704, 1228], [0, 1693, 1228],
    [0, 1629, 1228], [0, 1632, 1228], [1, 1349, 1195], [113, 1370, 1142],
    [162, 1704, 1122], [162, 1704, 1122], [162, 1704, 1122], [162, 1629, 1122],
    [202, 1704, 1025], [202, 1704, 1025], [202, 1704, 1025], [202, 1629, 1025],
    [27, 1349, 1125], [162, 1694, 1066], [102, 1704, 1126], [102, 1704, 1126],
    [102, 1704, 1126], [102, 1693, 1126], [102, 1629, 1126], [157, 1139, 1070],
    [56, 1392, 1170], [142, 1704, 1085], [142, 1704, 1085], [142, 1704, 1085],
    [142, 1629, 1085], [36, 1704, 1192], [162, 1349, 1119], [142, 1484, 1167],
    [128, 1460, 1160], [128, 1460, 1160], [128, 1460, 1160], [128, 1449, 1160],
    [128, 1403, 1160], [128, 1547, 1160], [20, 1102, 1208], [130, 1102, 1080],
    [133, 1460, 1094], [133, 1460, 1094], [133, 1460, 1094], [133, 1403, 1094],
    [143, 1460, 1125], [143, 1460, 1125], [143, 1460, 1125], [143, 1403, 1125],
    [125, 1496, 1102], [179, 1449, 1049], [130, 1460, 1097], [130, 1460, 1097],
    [130, 1460, 1097], [130, 1449, 1097], [130, 1403, 1097], [116, 1141, 1111],
    [110, 1102, 1117], [185, 1460, 1055], [185, 1460, 1055], [185, 1460, 1055],
    [185, 1403, 1055], [66, 1460, 1161], [185, 1484, 1090], [66, 1403, 1161],
];

// Control clip metrics for printable ASCII, in 2048 units/em. Chromium
// on Linux uses DejaVu Sans Mono for the default textarea. We draw with
// Liberation Mono (or Standard Courier on refill) but need the original
// ink extents to decide which characters intersect the viewport.
const MONO_TOP: [i16; 95] = [
    0, 1493, 1493, 1470, 1556, 1432, 1520, 1493, 1554, 1554, 1520, 1171, 303, 643, 305, 1493, 1520,
    1493, 1520, 1520, 1493, 1493, 1520, 1493, 1520, 1520, 1063, 1063, 1143, 930, 1143, 1520, 1395,
    1493, 1493, 1520, 1493, 1493, 1493, 1520, 1493, 1493, 1493, 1493, 1493, 1493, 1493, 1520, 1493,
    1520, 1493, 1520, 1493, 1493, 1493, 1493, 1493, 1493, 1493, 1556, 1493, 1556, 1493, -403, 1638,
    1147, 1556, 1147, 1556, 1147, 1556, 1147, 1556, 1556, 1556, 1556, 1567, 1147, 1147, 1147, 1147,
    1143, 1147, 1147, 1438, 1118, 1120, 1120, 1120, 1120, 1122, 1556, 1565, 1556, 780,
];
const MONO_LEFT: [i16; 95] = [
    0, 516, 338, 2, 190, 33, 57, 528, 426, 348, 166, 88, 403, 356, 489, 102, 133, 246, 152, 137,
    102, 143, 133, 139, 131, 127, 489, 403, 88, 88, 88, 244, 27, 37, 166, 139, 137, 197, 233, 102,
    137, 201, 109, 137, 215, 86, 139, 117, 197, 117, 143, 139, 47, 147, 57, 0, 18, 37, 156, 463,
    102, 346, 72, 0, 279, 133, 193, 195, 123, 123, 195, 123, 195, 178, 186, 236, 160, 109, 195,
    137, 190, 137, 362, 213, 131, 195, 100, 0, 76, 104, 203, 221, 530, 221, 88,
];
const BOLD_LEFT: [i16; 95] = [
    0, 193, 135, 35, 27, 51, 90, 109, 102, 2, 6, 86, 139, 80, 139, 20, 81, 129, 71, 47, 31, 63, 75,
    88, 65, 71, 197, 195, 86, 85, 86, 94, 117, 51, 137, 84, 137, 137, 137, 84, 137, 137, 31, 137,
    137, 137, 137, 84, 137, 84, 137, 59, 23, 123, 14, 2, 18, 35, 61, 115, 21, 25, 45, -20, 66, 60,
    135, 80, 84, 80, 35, 84, 143, 143, -32, 143, 143, 135, 135, 80, 135, 84, 135, 72, 25, 127, 8,
    -6, 14, 16, 82, 33, 156, 43, 81,
];
const SERIF_ADVANCE: [u16; 256] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    512, 682, 836, 1024, 1024, 1706, 1593, 369, 682, 682, 1024, 1155, 512, 682, 512, 569, 1024,
    1024, 1024, 1024, 1024, 1024, 1024, 1024, 1024, 1024, 569, 569, 1155, 1155, 1155, 909, 1886,
    1479, 1366, 1366, 1479, 1251, 1139, 1479, 1479, 682, 797, 1479, 1251, 1821, 1479, 1479, 1139,
    1479, 1366, 1139, 1251, 1479, 1479, 1933, 1479, 1479, 1251, 682, 569, 682, 961, 1024, 682, 909,
    1024, 909, 1024, 909, 682, 1024, 1024, 569, 569, 1024, 569, 1593, 1024, 1024, 1024, 1024, 682,
    797, 569, 1024, 1024, 1479, 1024, 1024, 909, 983, 410, 983, 1108, 717, 1024, 717, 682, 1024,
    909, 2048, 1024, 1024, 682, 2048, 1139, 682, 1821, 717, 1251, 717, 717, 682, 682, 909, 909,
    717, 1024, 2048, 682, 2007, 797, 682, 1479, 717, 909, 1479, 512, 682, 1024, 1024, 1024, 1024,
    410, 1024, 682, 1556, 565, 1024, 1155, 682, 1556, 1024, 819, 1124, 614, 614, 682, 1180, 928,
    682, 682, 614, 635, 1024, 1536, 1536, 1536, 909, 1479, 1479, 1479, 1479, 1479, 1479, 1821,
    1366, 1251, 1251, 1251, 1251, 682, 682, 682, 682, 1479, 1479, 1479, 1479, 1479, 1479, 1479,
    1155, 1479, 1479, 1479, 1479, 1479, 1479, 1139, 1024, 909, 909, 909, 909, 909, 909, 1366, 909,
    909, 909, 909, 909, 569, 569, 569, 569, 1024, 1024, 1024, 1024, 1024, 1024, 1024, 1124, 1024,
    1024, 1024, 1024, 1024, 1024, 1024, 1024,
];
const SERIF_LEFT: [i16; 95] = [
    0, 219, 127, 37, 88, 70, 78, 86, 90, 66, 100, 102, 78, 76, 135, 0, 78, 180, 90, 98, 40, 119,
    88, 135, 78, 66, 162, 106, 102, 102, 104, 106, 109, 20, 59, 84, 59, 59, 59, 84, 59, 74, 43, 59,
    59, 59, 59, 84, 59, 84, 59, 137, 37, 43, 23, 2, 45, 23, 98, 152, 0, 74, 29, -16, 119, 72, 0,
    78, 74, 80, 63, 88, 20, 43, -59, 39, 41, 43, 47, 78, 33, 74, 41, 84, 20, 27, 0, 2, 18, 25, 55,
    186, 154, 186, 57,
];
const SANS_LEFT: [i16; 95] = [
    0, 185, 87, 9, 22, 73, 72, 104, 127, 12, 33, 100, 184, 91, 187, 0, 80, 156, 103, 78, 47, 82,
    104, 105, 89, 96, 187, 184, 101, 100, 101, 84, 161, 4, 168, 104, 168, 168, 168, 103, 168, 189,
    32, 168, 168, 168, 168, 97, 168, 97, 168, 93, 46, 158, 9, 9, 46, 45, 65, 146, 0, 16, 10, -31,
    106, 87, 132, 87, 86, 87, 29, 86, 142, 137, -50, 138, 138, 136, 136, 86, 132, 86, 136, 57, 31,
    133, 7, -3, 23, 5, 83, 34, 183, 34, 92,
];

fn ascii_metric(metrics: &[i16; 95], ch: char, size: f32) -> Option<f32> {
    let index = (ch as usize).checked_sub(32)?;
    Some(f32::from(*metrics.get(index)?) * size / 2048.)
}

pub(super) fn mono_left(ch: char, size: f32) -> Option<f32> {
    ascii_metric(&MONO_LEFT, ch, size)
}

fn mono_baseline(size: f32, height: f32) -> f32 {
    let ascent = (size * 0.93 / 0.75).round();
    let descent = (size * 0.236 / 0.75).round();
    ((height / 0.75 + ascent - descent) / 2.).floor() * 0.75
}

pub(super) fn row_ink(ch: char, size: f32, height: f32) -> Option<f32> {
    let baseline = mono_baseline(size, height);
    Some(baseline - ascii_metric(&MONO_TOP, ch, size)?)
}

/// Intersect a monospace row with the widget's inner box, including on
/// refill. Keep the complete value in /V, never in hidden appearance text.
fn draw_partial_row(
    operations: &mut Vec<Operation>,
    line: &str,
    y: f32,
    size: &BoxSize,
    style: &Appearance,
    standard: bool,
) {
    let BoxSize { width, height } = *size;
    // Measure the part above the border from the CSS line box, using
    // the same font and pixel metrics as a static textarea. Full rows
    // keep their configured baseline when the value changes.
    let Some(metrics) = style.line else { return };
    let row_top = y + metrics.baseline;
    let y = y + metrics.baseline - metrics.height
        + crate::fonts::inline_descent_for_metrics(
            (1705., -615.),
            2048.,
            style.font_size,
            Some(metrics.height),
        );
    // Align the ink at the clip edge. Standard Courier's ascenders
    // reach 629/1000 em, versus 1484/2048 in embedded Liberation Mono.
    let baseline = if standard { y + (1484. / 2048. - 0.629) * style.font_size } else { y };
    let edge = style.border_width;
    let mut x = style.padding_left.unwrap_or(3.);
    let mut clipped = false;
    for (ch, byte) in line.chars().zip(WIN_ANSI.string_to_bytes(line)) {
        if x >= width - edge {
            break;
        }
        let [left, ascent, right] =
            MONO_INK[usize::from(byte)].map(|units| f32::from(units) * style.font_size / 2048.);
        let ink_top = row_ink(ch, style.font_size, metrics.height)
            .map_or(y + ascent, |inset| row_top - inset);
        if ink_top > edge && x + left < width - edge && x + right > edge {
            if !clipped {
                operations.extend([
                    Operation::new(
                        "re",
                        vec![
                            edge.into(),
                            edge.into(),
                            (width - 2. * edge).into(),
                            (height - 2. * edge).into(),
                        ],
                    ),
                    Operation::new("W", vec![]),
                    Operation::new("n", vec![]),
                ]);
                clipped = true;
            }
            draw_text(
                operations,
                ch.encode_utf8(&mut [0; 4]),
                baseline,
                &Appearance { padding_left: Some(x), ..style.clone() },
            );
        }
        x += style.font_size * 0.602 + style.tracking;
    }
}

// Liberation Sans Regular advances in 2048 units per em, indexed by
// WinAnsi byte. Resolving the font catalog here would embed every
// printer font in the standalone form editor. The test below checks
// these advances against the same face used by static printing.
const BOLD_ADVANCE: [u16; 256] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    569, 682, 971, 1139, 1139, 1821, 1479, 487, 682, 682, 797, 1196, 569, 682, 569, 569, 1139,
    1139, 1139, 1139, 1139, 1139, 1139, 1139, 1139, 1139, 682, 682, 1196, 1196, 1196, 1251, 1997,
    1479, 1479, 1479, 1479, 1366, 1251, 1593, 1479, 569, 1139, 1479, 1251, 1706, 1479, 1593, 1366,
    1593, 1479, 1366, 1251, 1479, 1366, 1933, 1366, 1366, 1251, 682, 569, 682, 1196, 1139, 682,
    1139, 1251, 1139, 1251, 1139, 682, 1251, 1251, 569, 569, 1139, 569, 1821, 1251, 1251, 1251,
    1251, 797, 1139, 682, 1251, 1139, 1593, 1139, 1139, 1024, 797, 573, 797, 1196, 717, 1139, 717,
    569, 1139, 1024, 2048, 1139, 1139, 682, 2048, 1366, 682, 2048, 717, 1251, 717, 717, 569, 569,
    1024, 1024, 717, 1139, 2048, 682, 2048, 1139, 682, 1933, 717, 1024, 1366, 569, 682, 1139, 1139,
    1139, 1139, 573, 1139, 682, 1509, 758, 1139, 1196, 682, 1509, 1131, 819, 1124, 682, 682, 682,
    1180, 1139, 682, 682, 682, 748, 1139, 1708, 1708, 1708, 1251, 1479, 1479, 1479, 1479, 1479,
    1479, 2048, 1479, 1366, 1366, 1366, 1366, 569, 569, 569, 569, 1479, 1479, 1593, 1593, 1593,
    1593, 1593, 1196, 1593, 1479, 1479, 1479, 1479, 1366, 1366, 1251, 1139, 1139, 1139, 1139, 1139,
    1139, 1821, 1139, 1139, 1139, 1139, 1139, 569, 569, 569, 569, 1251, 1251, 1251, 1251, 1251,
    1251, 1251, 1124, 1251, 1251, 1251, 1251, 1251, 1139, 1251, 1139,
];
const SANS_ADVANCE: [u16; 256] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    569, 569, 727, 1139, 1139, 1821, 1366, 391, 682, 682, 797, 1196, 569, 682, 569, 569, 1139,
    1139, 1139, 1139, 1139, 1139, 1139, 1139, 1139, 1139, 569, 569, 1196, 1196, 1196, 1139, 2079,
    1366, 1366, 1479, 1479, 1366, 1251, 1593, 1479, 569, 1024, 1366, 1139, 1706, 1479, 1593, 1366,
    1593, 1479, 1366, 1251, 1479, 1366, 1933, 1366, 1366, 1251, 569, 569, 569, 961, 1139, 682,
    1139, 1139, 1024, 1139, 1139, 569, 1139, 1139, 455, 455, 1024, 455, 1706, 1139, 1139, 1139,
    1139, 682, 1024, 569, 1139, 1024, 1479, 1024, 1024, 1024, 684, 532, 684, 1196, 717, 1139, 717,
    455, 1139, 682, 2048, 1139, 1139, 682, 2048, 1366, 682, 2048, 717, 1251, 717, 717, 455, 455,
    682, 682, 717, 1139, 2048, 682, 2048, 1024, 682, 1933, 717, 1024, 1366, 569, 682, 1139, 1139,
    1139, 1139, 532, 1139, 682, 1509, 758, 1139, 1196, 682, 1509, 1131, 819, 1124, 682, 682, 682,
    1180, 1100, 682, 682, 682, 748, 1139, 1708, 1708, 1708, 1251, 1366, 1366, 1366, 1366, 1366,
    1366, 2048, 1479, 1366, 1366, 1366, 1366, 569, 569, 569, 569, 1479, 1479, 1593, 1593, 1593,
    1593, 1593, 1196, 1593, 1479, 1479, 1479, 1479, 1366, 1366, 1251, 1139, 1139, 1139, 1139, 1139,
    1139, 1821, 1024, 1139, 1139, 1139, 1139, 569, 569, 569, 569, 1139, 1139, 1139, 1139, 1139,
    1139, 1139, 1124, 1251, 1139, 1139, 1139, 1139, 1024, 1139, 1024,
];

// WinAnsi pairs from the same regular face. Keep the editor independent
// of the printer font catalog, including when refreshing tracked fields.
fn sans_kerning(first: u8, next: u8) -> i16 {
    match (first, next) {
        (b' ', b'A') => -113,
        (b' ', b'T' | b'Y') => -37,
        (b'1', b'1') => -152,
        (b'A', b'T' | b'V' | b'Y' | 0x92) => -152,
        (b'A', b' ') => -113,
        (b'A', b'W') => -76,
        (b'A', b'v' | b'w' | b'y') => -37,
        (b'F', b',' | b'.') => -227,
        (b'F', b'A') => -113,
        (b'L', b'T' | b'V' | b'W' | b'Y') => -152,
        (b'L', 0x92) => -113,
        (b'L', b' ' | b'y') => -76,
        (b'P', b',' | b'.') => -264,
        (b'P', b'A') => -152,
        (b'P', b' ') => -37,
        (b'R', b'T' | b'V' | b'W' | b'Y') => -37,
        (b'T', b',' | b'.' | b':' | b';' | b'a' | b'c' | b'e' | b'o' | b's') => -227,
        (b'T', b'A') => -152,
        (b'T', b'-' | b'w' | b'y') => -113,
        (b'T', b'i' | b'r' | b'u') => -76,
        (b'T', b' ' | b'O') => -37,
        (b'V', b',' | b'.') => -188,
        (b'V', b'A' | b'a') => -152,
        (b'V', b'-' | b'e' | b'o') => -113,
        (b'V', b':' | b';' | b'r' | b'u' | b'y') => -76,
        (b'V', b'i') => -37,
        (b'W', b',' | b'.') => -113,
        (b'W', b'A' | b'a') => -76,
        (b'W', b'-' | b':' | b';' | b'e' | b'o' | b'r' | b'u') => -37,
        (b'W', b'y') => -18,
        (b'Y', b',' | b'.') => -264,
        (b'Y', b'-' | b'e' | b'o' | b'q') => -188,
        (b'Y', b'A' | b'a' | b'p') => -152,
        (b'Y', b';') => -133,
        (b'Y', b':' | b'u' | b'v') => -113,
        (b'Y', b'i') => -76,
        (b'Y', b' ') => -37,
        (b'f', b'f') => -37,
        (b'f', 0x92) => 37,
        (b'r', b',' | b'.') => -113,
        (b'r', 0x92) => 76,
        (b'v', b',' | b'.') => -152,
        (b'w', b',' | b'.') => -113,
        (b'y', b',' | b'.') => -152,
        (0x91, 0x91) => -37,
        (0x92, b' ') => -76,
        (0x92, b's' | 0x92) => -37,
        _ => 0,
    }
}

// Keep the logical field value intact. Tab stops, soft breaks and the
// viewport affect only the appearance, including after filling the PDF.
fn visual_lines(line: &str, style: &Appearance, width: f32, top: bool) -> Vec<String> {
    let mut expanded = String::with_capacity(line.len());
    let mut column = 0;
    for ch in line.chars() {
        if ch == '\t' {
            let spaces = 8 - column % 8;
            expanded.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else {
            expanded.push(ch);
            column += 1;
        }
    }
    if top && style.wrap_text && !style.font.mono() {
        return wrap_proportional(&expanded, style, width);
    }
    if !top || !style.wrap_text {
        if style.padding_right.is_some() {
            let bytes = WIN_ANSI.string_to_bytes(&expanded.replace('\u{a0}', " "));
            let mut x = 0.;
            for ((pos, ch), (i, &byte)) in expanded.char_indices().zip(bytes.iter().enumerate()) {
                let left = if style.font.mono() {
                    mono_left(ch, style.font_size)
                } else if style.font == FieldFont::PrintSerif {
                    ascii_metric(&SERIF_LEFT, ch, style.font_size)
                } else if style.font == FieldFont::Bold {
                    ascii_metric(&BOLD_LEFT, ch, style.font_size)
                } else {
                    ascii_metric(&SANS_LEFT, ch, style.font_size)
                };
                if x + left.unwrap_or(0.) >= width {
                    expanded.truncate(pos);
                    break;
                }
                x += if style.font.mono() {
                    style.font_size * 0.602 + style.tracking + digit_gap(style, &bytes, i)
                } else {
                    proportional_step(style, &bytes, i, byte)
                };
            }
        }
        return vec![expanded];
    }
    // Browser monospace at the default size is just over six points.
    let limit =
        (width / (style.font_size * 0.602 + style.tracking).max(0.01)).floor().max(1.) as usize;
    let mut lines = Vec::new();
    let mut rest = expanded.as_str();
    while let Some((end, _)) = rest.char_indices().nth(limit) {
        let cut = if rest[end..].starts_with(' ') {
            end
        } else {
            rest[..end].rfind(' ').filter(|&at| at > 0).unwrap_or(end)
        };
        lines.push(rest[..cut].trim_end_matches(' ').to_owned());
        rest = rest[cut..].trim_start_matches(' ');
        if rest.is_empty() {
            return lines;
        }
    }
    lines.push(rest.to_owned());
    lines
}

// Keep rendering and re-filling on the same proportional line breaks.
// Field text has already passed WinAnsi validation. Always take one glyph
// when even the first one exceeds the available measure.
fn wrap_proportional(line: &str, style: &Appearance, width: f32) -> Vec<String> {
    let bytes = WIN_ANSI.string_to_bytes(&line.replace('\u{a0}', " "));
    let mut lines = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        let mut x = 0.;
        let mut end = start;
        let mut last = None;
        while end < bytes.len() {
            if bytes[end] == b' ' && end > start {
                last = Some(end);
            }
            x += proportional_step(style, &bytes, end, bytes[end]);
            if x > width + 0.001 && end > start {
                end = last.unwrap_or(end);
                break;
            }
            end += 1;
        }
        lines.push(WIN_ANSI.bytes_to_string(&bytes[start..end]).unwrap_or_default());
        start = end;
        while bytes.get(start) == Some(&b' ') {
            start += 1;
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

// Clip and draw at the same origins, including kerning before the last visible glyph.
fn digit_gap(style: &Appearance, bytes: &[u8], i: usize) -> f32 {
    if bytes[i] == b'/' || bytes.get(i + 1) == Some(&b'/') { style.date_gap } else { 0. }
}

fn proportional_step(style: &Appearance, bytes: &[u8], i: usize, byte: u8) -> f32 {
    let extra = style.tracking + digit_gap(style, bytes, i);
    let size = (style.font_size * 64. / 0.75).floor() * 0.75 / 64.;
    if style.font == FieldFont::PrintSerif {
        // Liberation Serif kern table, in 2048 units per em.
        let pair = if byte == b'1' && bytes.get(i + 1) == Some(&b'1') { -76. } else { 0. };
        return (f32::from(SERIF_ADVANCE[usize::from(byte)]) + pair) * size / 2048. + extra;
    }
    let kern = bytes.get(i + 1).map_or(0, |next| sans_kerning(byte, *next));
    let advances = if style.font == FieldFont::Bold { &BOLD_ADVANCE } else { &SANS_ADVANCE };
    let units = f32::from(advances[usize::from(byte)]) + f32::from(kern);
    units * size / 2048. + extra
}

fn draw_text(operations: &mut Vec<Operation>, value: &str, y: f32, style: &Appearance) {
    draw_line(operations, value, y, style, false);
}

fn draw_line(
    operations: &mut Vec<Operation>,
    value: &str,
    y: f32,
    style: &Appearance,
    text_input: bool,
) {
    // In printed multiline controls the PDF face size and layout advance have
    // different precision. Correct the rounded width in the embedded font with
    // character spacing, preserving the original value and wrapping.
    let mut size = style.font_size;
    let mut tracking = style.tracking;
    if style.pixel_phase.is_some()
        && style.font == FieldFont::PrintMono
        && style.radius == 0.
        && tracking == 0.
    {
        let layout = (size / 0.75 * 64.).floor() * (0.75 / 64.);
        size = (size / 0.75 * 100.).floor() * 0.0075;
        // DejaVu Sans Mono uses 1233 of 2048 units. PDF records 602 per thousand.
        tracking = layout * (1233. / 2048.) - size * 0.602;
    }
    operations.extend([
        Operation::new("rg", color(style.text)),
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec![name(style.font.name()), size.into()]),
    ]);
    if style.transparent_text {
        operations.push(Operation::new("Tr", vec![3.into()]));
    }
    operations.push(Operation::new(
        "Td",
        vec![style.padding_left.map_or(3.into(), Object::from), y.into()],
    ));
    let bytes = WIN_ANSI.string_to_bytes(&value.replace('\u{a0}', " "));
    // Auto-width HTML inputs have a CSS line box even when no right
    // padding is specified. PDF text-show operators do not kern pairs.
    let kerned = text_input
        && style.line.is_some()
        && style.font == FieldFont::Helvetica
        && bytes.windows(2).any(|pair| sans_kerning(pair[0], pair[1]) != 0);
    if (style.tracking != 0. || style.padding_right.is_some() || kerned)
        && (!style.font.mono() || style.date_gap > 0.)
        && !bytes.is_empty()
    {
        // Explicit origins keep kerning and fractional tracking identical
        // across viewers with different standard Helvetica substitutes.
        let mut offset = 0.0_f32;
        for (i, &byte) in bytes.iter().enumerate() {
            if i > 0 {
                operations.push(Operation::new("Td", vec![offset.into(), 0.into()]));
            }
            operations.push(Operation::new("Tj", vec![Object::string_literal(vec![byte])]));
            offset = if style.font.mono() {
                style.font_size * 0.602 + style.tracking + digit_gap(style, &bytes, i)
            } else {
                proportional_step(style, &bytes, i, byte)
            };
        }
    } else {
        if tracking != 0. {
            operations.push(Operation::new("Tc", vec![tracking.into()]));
        }
        operations.push(Operation::new("Tj", vec![Object::string_literal(bytes)]));
    }
    operations.push(Operation::new("ET", vec![]));
}

pub(crate) enum VariableValue<'a> {
    Text(&'a str, bool),
    Choice(&'a [ChoiceOption], &'a [usize], bool),
}

/// The widget key under which a field keeps how it sets its text (see
/// [`Appearance::text_layout`]): Pressjet's own, which other readers pass over.
pub(super) const TEXT_LAYOUT: &str = "PressjetTextLayout";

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
    let da = da
        .and_then(|da| da.as_str().ok())
        .and_then(|da| std::str::from_utf8(da).ok())
        .ok_or(unsupported)?;
    // Tf and the non-stroking color are independent graphics state settings.
    // Accept either order and reject any extra operators.
    let tokens = da.split_ascii_whitespace().take(8).collect::<Vec<_>>();
    let (name, size, color) = match tokens.as_slice() {
        [name, size, "Tf", color @ ..] | [color @ .., name, size, "Tf"] => (*name, *size, color),
        _ => return Err(unsupported),
    };
    let field_font = match name {
        "/Helvetica" => FieldFont::Helvetica,
        "/Helvetica-Bold" => FieldFont::Bold,
        "/Courier" => FieldFont::Courier,
        "/DejaVuSansMono" => FieldFont::PrintMono,
        "/LiberationSerif" => FieldFont::PrintSerif,
        _ => return Err(unsupported),
    };
    let font = fonts
        .get_deref(field_font.name().as_bytes(), document)
        .and_then(Object::as_dict)
        .map_err(|_| unsupported)?;
    let faces: &[&[u8]] = match field_font {
        FieldFont::Helvetica => &[b"Helvetica", b"LiberationSans"],
        FieldFont::Bold => &[b"Helvetica-Bold", b"LiberationSans-Bold"],
        FieldFont::Courier => &[b"Courier", b"LiberationMono"],
        FieldFont::PrintMono => &[b"DejaVuSansMono"],
        FieldFont::PrintSerif => &[b"LiberationSerif"],
    };
    if !font.get(b"BaseFont").and_then(Object::as_name).is_ok_and(|name| faces.contains(&name))
        || !font
            .get(b"Encoding")
            .and_then(Object::as_name)
            .is_ok_and(|name| name == b"WinAnsiEncoding")
    {
        return Err(unsupported);
    }
    let num =
        |number: &str| number.parse::<f32>().ok().filter(|n| n.is_finite()).ok_or(unsupported);
    let font_size = num(size)?;
    if !(4.0..=42.0).contains(&font_size) {
        return Err(unsupported);
    }
    let text = match color {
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
    // How the field set its text when it was made, where it kept that.
    let layout = optional(document, widget, TEXT_LAYOUT.as_bytes())?
        .map(|value| value.as_dict().map_err(|_| unsupported))
        .transpose()?;
    let measure = |key: &[u8]| -> crate::acroform::Result<Option<f32>> {
        let Some(value) = layout.and_then(|layout| layout.get(key).ok()) else { return Ok(None) };
        value
            .as_float()
            .ok()
            .filter(|number| (0.0..=750.0).contains(number))
            .map(Some)
            .ok_or(unsupported)
    };
    let line = match (measure(b"LineHeight")?, measure(b"Baseline")?) {
        (Some(height), Some(baseline)) => Some(TextLine { height, baseline }),
        (None, None) => None,
        _ => return Err(unsupported),
    };
    let style = Appearance {
        font_size,
        font: field_font,
        line,
        padding_left: measure(b"PaddingLeft")?,
        pixel_phase: measure(b"PixelPhase")?.filter(|v| *v < 0.75),
        white_canvas: layout
            .and_then(|d| d.get(b"WhiteCanvas").ok())
            .and_then(|v| v.as_bool().ok())
            .unwrap_or(false),
        layout_width: layout
            .and_then(|layout| layout.get(b"LayoutWidth").ok())
            .and_then(|value| value.as_float().ok())
            .filter(|v| (*v - width).abs() <= 0.376),
        padding_top: measure(b"PaddingTop")?.unwrap_or(2.0),
        padding_right: measure(b"PaddingRight")?,
        case: layout
            .and_then(|d| d.get(b"Uppercase").ok())
            .and_then(|v| v.as_bool().ok())
            .map(|upper| if upper { LetterCase::Upper } else { LetterCase::Lower }),
        transparent_text: layout
            .and_then(|d| d.get(b"TransparentText").ok())
            .and_then(|v| v.as_bool().ok())
            .unwrap_or(false),
        date_gap: measure(b"DateGap")?.unwrap_or_default(),
        tracking: layout
            .and_then(|d| d.get(b"Tracking").ok())
            .and_then(|v| v.as_float().ok())
            .filter(|v| v.abs() <= 750.)
            .unwrap_or_default(),
        wrap_text: layout
            .and_then(|d| d.get(b"WrapText").ok())
            .and_then(|v| v.as_bool().ok())
            .unwrap_or(false),
        border_width,
        text,
        border: rgb(b"BC")?.unwrap_or([0.0; 3]),
        background: rgb(b"BG")?,
        radius: 0.0,
        accent: None,
    };
    let rows;
    let marks = match value {
        VariableValue::Text(text, multiline) => {
            if !display_text(&text.replace('\t', " "), *multiline) {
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
                rows = ListRow::parse(options, None).map_err(|_| unsupported)?;
                Marks::Options(options, indices, &rows)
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn list_slots_are_ordered_and_only_options_are_selectable() {
        let option = ChoiceOption {
            value: "x".into(),
            label: "X".into(),
            skip_rows: 1000,
            group_label: None,
        };
        let options = [option.clone(), option];
        let legacy = ListRow::parse(&options, None).unwrap();
        assert_eq!(legacy.len(), 4);
        assert_eq!(ListRow::expand(&legacy).count(), 2002);
        for bad in
            [json!([0]), json!([1, 0]), json!([0, 0, 1]), json!([0, 1, 2]), json!([false, 0, 1])]
        {
            assert!(ListRow::parse(&options, Some(&bad)).is_err());
        }
        let rows = ListRow::parse(&options, Some(&json!(["A", null, 0, "B", 1]))).unwrap();
        let style = Appearance::parse(None).unwrap();
        assert_eq!(style.first_visible(&rows, &[1], 26.), 3);
    }

    #[test]
    fn soft_wrap_keeps_empty_lines_and_only_expands_tabs_for_display() {
        let style =
            Appearance::parse(Some(&json!({"fontFamily":"Courier","wrapText":true}))).unwrap();
        assert_eq!(visual_lines("", &style, 60., true), [""]);
        assert_eq!(visual_lines("abc\tde", &style, 60., true), ["abc", "de"]);
        assert_eq!(visual_lines("abcdefghijk", &style, 60., true), ["abcdefghi", "jk"]);
        assert_eq!(visual_lines("one two three", &style, 60., true), ["one two", "three"]);
    }

    #[test]
    fn proportional_clip_metrics_match_the_bundled_faces() {
        use crate::fonts::{Family, fonts};
        let fonts = fonts();
        for (family, weight, widths, left) in [
            (Family::HELVETICA, 400., SANS_ADVANCE, SANS_LEFT),
            (Family::HELVETICA, 700., BOLD_ADVANCE, BOLD_LEFT),
            (Family::from_name("serif").unwrap(), 400., SERIF_ADVANCE, SERIF_LEFT),
        ] {
            let face = fonts.face(fonts.resolve(family, weight, false).0);
            let advances: [u16; 256] = std::array::from_fn(|byte| {
                WIN_ANSI
                    .bytes_to_string(&[byte as u8])
                    .ok()
                    .and_then(|text| text.chars().next())
                    .map_or(0, |ch| face.character_width(ch, 2048.) as u16)
            });
            assert_eq!(advances, widths);
            assert_eq!(
                left,
                std::array::from_fn(|index| {
                    face.glyph((index as u8 + 32) as char)
                        .and_then(|id| face.ink_bounds(id, 2048.))
                        .map_or(0, |b| b[0] as i16)
                })
            );
        }
    }

    #[test]
    fn courier_clip_metrics_match_the_bundled_face() {
        use crate::fonts::{Family, fonts};
        let fonts = fonts();
        let face = fonts.face(fonts.resolve(Family::from_name("Courier").unwrap(), 400., false).0);
        let bounds: [[i16; 3]; 256] = std::array::from_fn(|byte| {
            WIN_ANSI
                .bytes_to_string(&[byte as u8])
                .ok()
                .and_then(|text| text.chars().next())
                .and_then(|ch| face.glyph(ch))
                .and_then(|id| face.ink_bounds(id, 2048.))
                .map_or([0; 3], |[left, top, right, _]| [left as i16, -top as i16, right as i16])
        });
        assert_eq!(bounds, MONO_INK);
        for size in [8., 10., 12., 15.] {
            let height = Some(1.125 * size);
            assert_eq!(
                face.inline_descent(size, height),
                crate::fonts::inline_descent_for_metrics((1705., -615.), 2048., size, height)
            );
        }
    }

    /// The content an appearance draws, as text.
    fn drawn(look: Value, marks: Marks<'_>) -> String {
        let mut document = Document::with_version("1.7");
        let style = Appearance::parse(Some(&look)).unwrap();
        let size = BoxSize { width: 9.75, height: 9.75 };
        let object = appearance(&mut document, &Dictionary::new(), &size, &style, marks).unwrap();
        let stream = document.get_object(object.as_reference().unwrap()).unwrap();
        String::from_utf8(stream.as_stream().unwrap().content.clone()).unwrap()
    }

    #[test]
    fn field_text_styles_apply_to_the_appearance_and_survive_scaling() {
        let look = json!({"textTransform": "uppercase", "transparentText": true});
        let content = drawn(look, Marks::Lines(vec!["Ab"], false));
        assert!(content.contains("3 Tr") && content.contains("(AB) Tj"), "{content}");
        let style = Appearance::parse(Some(&json!({
            "textTransform":"lowercase", "transparentText":true, "letterSpacing":1.5
        })))
        .unwrap()
        .scaled(0.5);
        let layout = style.text_layout().unwrap();
        assert_eq!(layout.get(b"Tracking").unwrap().as_float().unwrap(), 0.75);
        assert!(layout.get(b"TransparentText").unwrap().as_bool().unwrap());
        assert!(!layout.get(b"Uppercase").unwrap().as_bool().unwrap());
        for value in [
            json!({"textTransform":"invalid"}),
            json!({"transparentText":1}),
            json!({"letterSpacing":101}),
        ] {
            assert!(Appearance::parse(Some(&value)).is_err());
        }
    }

    #[test]
    fn a_round_field_is_drawn_with_curves_and_a_square_one_as_before() {
        let square = drawn(json!({"borderWidth": 0.75}), Marks::Empty);
        assert!(!square.lines().any(|line| line.ends_with(" c")), "{square}");
        let round = drawn(json!({"borderWidth": 0.75, "borderRadius": 4.875}), Marks::Empty);
        assert_eq!(round.lines().filter(|line| line.ends_with(" c")).count(), 4, "{round}");
        assert!(round.lines().any(|line| line == "h"), "{round}");
    }

    #[test]
    fn a_checked_box_takes_the_accent_and_a_white_mark() {
        let look = json!({"borderWidth": 0.75, "borderColor": [0.463, 0.463, 0.463],
            "accentColor": [0, 0.459, 1]});
        let checked = drawn(look.clone(), Marks::Check);
        assert!(checked.contains("0.0 0.459 1.0 rg"), "{checked}");
        assert!(checked.contains("0.0 0.459 1.0 RG"), "{checked}");
        assert!(checked.contains("1.0 1.0 1.0 RG"), "{checked}");
        // Unchecked, the box keeps its own border and no fill.
        let empty = drawn(look.clone(), Marks::Empty);
        assert!(empty.contains("0.463 0.463 0.463 RG") && !empty.contains(" rg"), "{empty}");
        let radio = drawn(look, Marks::Radio);
        assert!(
            radio.contains("0.0 0.459 1.0 RG") && radio.contains("0.0 0.459 1.0 rg"),
            "{radio}"
        );
        // Without an accent a checked box is drawn as before, in the text color.
        let plain = drawn(json!({}), Marks::Check);
        assert!(plain.contains("0.0 0.0 0.0 RG") && !plain.contains(" rg"), "{plain}");
    }
}
