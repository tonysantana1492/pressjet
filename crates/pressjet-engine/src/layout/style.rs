//! Resolves document styles into typed values for layout and painting.

use std::rc::Rc;

use serde_json::{Map, Value};

use crate::fonts::{Family, Feature};
use crate::layout::gradient::Gradient;
use crate::layout::grid::GridStyle;
use crate::layout::shadow::{BoxShadow, Shadow};
use crate::layout::text::Decoration;

/// Default font size in points.
pub const DEFAULT_FONT_SIZE: f32 = 18.0;

const POINTS_PER_INCH: f32 = 72.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: f32,
}

impl Color {
    pub const BLACK: Color = Color { red: 0, green: 0, blue: 0, alpha: 1.0 };

    /// The darker shade Chromium paints the shaded sides of an `inset`, `outset`, `groove` or
    /// `ridge` border in: each channel scaled down so the brightest loses a third of full
    /// brightness. Black is shaded as the grey `#545454`.
    pub(crate) fn darker(self) -> Color {
        self.shaded(|brightest| (brightest - 0.33).max(0.0) / brightest, 0x54)
    }

    /// The lighter shade: each channel scaled up so the brightest gains a third of full
    /// brightness, up to white. Black is lightened to the grey `#a8a8a8`.
    pub(crate) fn lighter(self) -> Color {
        self.shaded(|brightest| (brightest + 0.33).min(1.0) / brightest, 0xa8)
    }

    fn shaded(self, multiplier: impl Fn(f32) -> f32, black: u8) -> Color {
        let brightest = f32::from(self.red.max(self.green).max(self.blue)) / 255.0;
        if brightest == 0.0 {
            return Color { red: black, green: black, blue: black, alpha: self.alpha };
        }
        let multiplier = multiplier(brightest);
        // Chromium scales by just under 256, so full brightness stays 255.
        let channel =
            |value: u8| (f32::from(value) / 255.0 * multiplier * 255.99).clamp(0.0, 255.0) as u8;
        Color {
            red: channel(self.red),
            green: channel(self.green),
            blue: channel(self.blue),
            alpha: self.alpha,
        }
    }

    pub fn parse(text: &str) -> Option<Color> {
        let [red, green, blue, alpha] = csscolorparser::parse(text.trim()).ok()?.to_rgba8();

        Some(Color { red, green, blue, alpha: f32::from(alpha) / 255.0 })
    }
}

/// A length that may still depend on its container.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Auto,
    Points(f32),
    /// A fraction of the container: `0.5` is 50%.
    Fraction(f32),
}

impl Length {
    pub const ZERO: Length = Length::Points(0.0);
}

/// One function of a CSS `transform` list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TransformStep {
    /// Radians, clockwise on the page.
    Rotate(f32),
    Scale(f32, f32),
    Translate(Length, Length),
    /// Radians along each axis.
    Skew(f32, f32),
    /// CSS matrix with translation in CSS pixels.
    Matrix([f32; 6]),
}

/// How a view lays out its children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    /// A flex container, column by default: the format's own model.
    Flex,
    /// CSS block flow: children stack and fill the width, and adjoining vertical margins
    /// collapse into the larger one.
    Block,
    /// A CSS grid: children are placed on its tracks (see [`super::grid`]). It breaks across
    /// pages between its rows.
    Grid,
    /// CSS block flow that starts its own block formatting context (`display: flow-root`): it
    /// holds its floats, grows to their bottom, and sits beside the floats around it instead of
    /// under them. Block flow in every other respect.
    FlowRoot,
}

impl Display {
    /// Whether children stack as CSS block flow: `block` or `flow-root`.
    pub fn is_block(self) -> bool {
        matches!(self, Display::Block | Display::FlowRoot)
    }
}

/// Which side a box floats to, as CSS `float` (see [`super::float`]). A float is placed only in
/// block flow: a child of a flex or grid container ignores it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Float {
    #[default]
    None,
    Left,
    Right,
}

/// Which earlier floats a box moves below, as CSS `clear`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Clear {
    #[default]
    None,
    Left,
    Right,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Column,
    ColumnReverse,
    Row,
    RowReverse,
}

/// Whether the children of a container stay on one line or flow onto more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrap {
    Single,
    Multiple,
    Reversed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
    Baseline,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
    Justify,
}

/// Whether a text span aligns with the containing line or the text baseline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VerticalAlign {
    #[default]
    Baseline,
    Top,
    Bottom,
}

/// How text breaks into lines, as CSS `text-wrap`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextWrap {
    /// First fit: each line takes as many words as fit.
    #[default]
    Wrap,
    /// The breaks of a whole paragraph are chosen together, so no line is left much looser
    /// than the others.
    Pretty,
    /// The lines of a short text come out of nearly even length, as headings want.
    Balance,
}

/// Where lines may break inside words, as CSS `word-break`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WordBreak {
    #[default]
    Normal,
    /// Between any two letters, as CJK text breaks.
    BreakAll,
    /// Only between words, CJK text included.
    KeepAll,
}

/// Where words may break, as CSS `hyphens`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hyphens {
    /// Only at the soft hyphens (U+00AD) the text holds.
    #[default]
    Manual,
    /// Also at the syllables of the text's language.
    Auto,
}

/// What marks the end of text cut short by `maxLines`, as CSS `text-overflow`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextOverflow {
    /// The lines past the last are left out with no mark.
    #[default]
    Clip,
    /// The last line kept ends with an ellipsis (U+2026).
    Ellipsis,
}

/// The most lines `maxLines` may keep.
pub const MAXIMUM_LINES: u16 = 1000;

/// Why `maxLines` is refused.
const MAX_LINES: &str = "maxLines is a whole number of lines from 1 to 1000";

/// Reads `maxLines`: a whole number from 1 to [`MAXIMUM_LINES`].
pub fn max_lines(value: &Value) -> Result<u16, &'static str> {
    value
        .as_f64()
        .filter(|count| count.fract() == 0.0 && (1.0..=f64::from(MAXIMUM_LINES)).contains(count))
        .map(|count| count as u16)
        .ok_or(MAX_LINES)
}

/// How many lines a text shows and what marks the cut, from `maxLines` and `textOverflow`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineClamp {
    pub max: u16,
    pub overflow: TextOverflow,
}

/// How digits are drawn, as CSS `font-variant-numeric`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontVariantNumeric {
    /// The font's default digits; resets what an ancestor asked for.
    #[default]
    Normal,
    /// Every digit as wide as the others, so columns of figures line up (`tnum`).
    TabularNums,
    /// Digits that sit on and below the baseline like lowercase letters (`onum`).
    OldstyleNums,
    /// A zero with a slash through it (`zero`).
    SlashedZero,
}

impl FontVariantNumeric {
    /// The OpenType feature this variant switches on.
    fn tag(self) -> Option<[u8; 4]> {
        match self {
            FontVariantNumeric::Normal => None,
            FontVariantNumeric::TabularNums => Some(*b"tnum"),
            FontVariantNumeric::OldstyleNums => Some(*b"onum"),
            FontVariantNumeric::SlashedZero => Some(*b"zero"),
        }
    }
}

/// The most features `fontFeatureSettings` may name.
pub const MAXIMUM_FEATURES: usize = 16;
/// The largest value of a feature in `fontFeatureSettings`.
pub const MAXIMUM_FEATURE_VALUE: u64 = 99;
/// Why `fontFeatureSettings` is refused.
const FEATURE_SETTINGS: &str = "fontFeatureSettings is an object of at most 16 four-character lowercase tags with integer values 0 to 99";

/// Reads the `fontFeatureSettings` object: OpenType feature tags (four lowercase letters or
/// digits) with integer values from 0 to 99, in tag order so equal settings compare equal.
pub fn feature_settings(value: &Value) -> Result<Rc<[Feature]>, &'static str> {
    let settings = value.as_object().filter(|settings| settings.len() <= MAXIMUM_FEATURES);
    let mut features = Vec::new();

    for (tag, value) in settings.ok_or(FEATURE_SETTINGS)? {
        let tag: [u8; 4] = tag.as_bytes().try_into().map_err(|_| FEATURE_SETTINGS)?;
        let value = value
            .as_u64()
            .filter(|value| *value <= MAXIMUM_FEATURE_VALUE)
            .ok_or(FEATURE_SETTINGS)?;

        if !tag.iter().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit()) {
            return Err(FEATURE_SETTINGS);
        }
        features.push(Feature { tag, value: value as u16 });
    }
    features.sort_by_key(|feature| feature.tag);

    Ok(features.into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderStyle {
    Solid,
    Dashed,
    Dotted,
    /// Two lines, each a third of the width, with the third between them left unpainted; solid
    /// when narrower than three CSS pixels, as in Chromium.
    Double,
    /// The outer half of a side as `inset` paints it and the inner half as `outset` does: a
    /// line cut into the page.
    Groove,
    /// The outer half as `outset` paints it and the inner half as `inset` does.
    Ridge,
    /// The top and left sides darker than the color and the bottom and right lighter, as
    /// Chromium shades them: the box looks sunk into the page.
    Inset,
    /// The top and left sides lighter and the bottom and right darker: the box looks raised.
    Outset,
}

impl BorderStyle {
    /// The parts of a side `width` points wide that this style paints, each from and to a
    /// fraction of the width (0 the outer edge, 1 the inner) and in its color, for the styles
    /// painted as bands; `None` for solid, dashed and dotted.
    pub(crate) fn bands(
        self,
        side: usize,
        color: Color,
        width: f32,
    ) -> Option<Vec<(f32, f32, Color)>> {
        // Whether the side is darkened for an inset box: the top and left are.
        let sunk = side == TOP || side == LEFT;
        let shade = |darker: bool| if darker { color.darker() } else { color.lighter() };
        Some(match self {
            BorderStyle::Solid | BorderStyle::Dashed | BorderStyle::Dotted => return None,
            // Three CSS pixels.
            BorderStyle::Double if width < 2.25 => vec![(0.0, 1.0, color)],
            BorderStyle::Double => vec![(0.0, 1.0 / 3.0, color), (2.0 / 3.0, 1.0, color)],
            BorderStyle::Inset => vec![(0.0, 1.0, shade(sunk))],
            BorderStyle::Outset => vec![(0.0, 1.0, shade(!sunk))],
            BorderStyle::Groove => vec![(0.0, 0.5, shade(sunk)), (0.5, 1.0, shade(!sunk))],
            BorderStyle::Ridge => vec![(0.0, 0.5, shade(!sunk)), (0.5, 1.0, shade(sunk))],
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectFit {
    Fill,
    Contain,
    Cover,
    None,
    ScaleDown,
}

/// Indices into the four-sided arrays of a style.
pub const TOP: usize = 0;
pub const RIGHT: usize = 1;
pub const BOTTOM: usize = 2;
pub const LEFT: usize = 3;

/// Indices into the corner array of a style.
pub const TOP_LEFT: usize = 0;
pub const TOP_RIGHT: usize = 1;
pub const BOTTOM_RIGHT: usize = 2;
pub const BOTTOM_LEFT: usize = 3;

/// Interval between preserved tab stops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TabSize {
    Spaces(f32),
    Points(f32),
}

impl Default for TabSize {
    fn default() -> Self {
        Self::Spaces(8.)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
/// The height of a line of text.
pub enum LineHeight {
    /// Reset an inherited height to the natural metrics of the chosen face.
    Normal,
    /// A multiple of the font size of the text it applies to.
    Multiple(f32),
    Points(f32),
}

impl LineHeight {
    /// The height in points for text of `font_size`, if explicitly specified.
    pub fn points(self, font_size: f32) -> Option<f32> {
        match self {
            LineHeight::Normal => None,
            LineHeight::Multiple(multiple) => Some(multiple * font_size),
            LineHeight::Points(points) => Some(points),
        }
    }
}

/// Paints few styles have, kept apart from [`Style`] so the many that lack them stay small.
#[derive(Clone, Debug, Default)]
pub struct PaintExtras {
    /// A gradient painted over `background`, inside the same rounded box.
    pub background_image: Option<Gradient>,
    /// Outer shadows painted under the box.
    pub box_shadow: Option<BoxShadow>,
}

#[derive(Clone, Debug)]
pub struct Style {
    pub display: Display,
    /// Whether width and height include padding and border (the default) or only the content,
    /// as CSS `content-box`.
    pub content_box: bool,
    pub direction: Direction,
    pub wrap: Wrap,
    pub align_items: Align,
    pub align_self: Option<Align>,
    pub justify_content: Align,
    /// Whether the style sets `justifyContent`: a grid tells CSS's `normal` from `start` by it.
    pub justify_content_set: bool,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Option<Length>,
    pub row_gap: Length,
    pub column_gap: Length,
    pub width: Option<Length>,
    pub height: Option<Length>,
    pub min_width: Option<Length>,
    pub min_height: Option<Length>,
    /// Whether the box is no shorter than its content (`minHeight: "auto"`), as a CSS flex
    /// item's `min-height: auto` is: it never shrinks below it. `min_height` is then `None`.
    pub content_min_height: bool,
    pub max_width: Option<Length>,
    pub max_height: Option<Length>,
    pub padding: [Length; 4],
    pub margin: [Length; 4],
    pub inset: [Option<Length>; 4],
    pub absolute: bool,
    /// Not inherited.
    pub float: Float,
    /// Not inherited.
    pub clear: Clear,
    pub border_width: [f32; 4],
    pub border_color: [Color; 4],
    pub border_style: [BorderStyle; 4],
    pub radius: [Length; 4],
    pub background: Option<Color>,
    /// The rarer paints, read only when painting: a gradient and shadows. Behind one pointer so a
    /// style without them stays small. Not inherited.
    pub extras: Option<Rc<PaintExtras>>,
    pub object_fit: ObjectFit,
    /// Applied when painting, about `transform_origin`; layout ignores it, as CSS does. A boxed
    /// slice, not a `Vec`: it is never grown, and the word saved keeps every node smaller.
    pub transform: Box<[TransformStep]>,
    pub transform_origin: [Length; 2],
    pub object_position: [Option<Length>; 2],
    // Inherited by descendants when they do not set their own.
    pub color: Option<Color>,
    pub font_family: Option<Family>,
    pub font_size: Option<f32>,
    pub font_weight: Option<f32>,
    /// Whether text is italic; inherited.
    pub italic: Option<bool>,
    /// Lines drawn with the text; carried to nested text, as CSS draws a parent's decoration
    /// across its inline children.
    pub decoration: Option<Decoration>,
    pub letter_spacing: Option<f32>,
    pub tab_size: Option<TabSize>,
    /// A multiple of the font size or a height in points. A multiple is inherited as a multiple,
    /// as in CSS, so each text resolves it against its own font size.
    pub line_height: Option<LineHeight>,
    pub text_align: Option<TextAlign>,
    /// Outer None inherits, inner None explicitly restores auto.
    pub text_align_last: Option<Option<TextAlign>>,
    pub vertical_align: VerticalAlign,
    pub paragraph_rtl: Option<bool>,
    pub text_wrap: Option<TextWrap>,
    pub hyphens: Option<Hyphens>,
    /// OpenType features switched on for text, by tag; inherited.
    pub font_feature_settings: Option<Rc<[Feature]>>,
    /// How digits are drawn; inherited. See [`Style::features`] for how it combines with
    /// `font_feature_settings`.
    pub font_variant_numeric: Option<FontVariantNumeric>,
    /// The most lines a text shows; the rest are left out. Not inherited.
    pub max_lines: Option<u16>,
    /// What marks text cut short by `max_lines`. Not inherited.
    pub text_overflow: Option<TextOverflow>,
    pub opacity: Option<f32>,
    /// Whether text is left out of the page, from `visibility`; inherited. Unlike an opacity of
    /// 0, which keeps invisible text readable, hidden text is not written at all.
    pub hidden: Option<bool>,
    /// Whether a word wider than its line is broken to fit, from `overflowWrap`; inherited, and
    /// broken when no ancestor sets it. `normal` lets the word overflow its box, as CSS does.
    pub break_words: Option<bool>,
    /// Whether the spaces of the text are no place to break a line, from `whiteSpace: nowrap`;
    /// inherited.
    pub no_wrap: Option<bool>,
    /// Extra advance of each word separator, in points; inherited.
    pub word_spacing: Option<f32>,
    /// How far text is raised above the baseline of its line, in points; negative lowers it:
    /// `baselineShift`. Not inherited: a span inside a shifted span moves with it, by its own
    /// shift as well.
    pub baseline_shift: Option<f32>,
    /// Where lines may break inside words; inherited.
    pub word_break: Option<WordBreak>,
    /// How far the first line of a text moves in, in points or as a share of its width;
    /// negative hangs it out. Inherited.
    pub text_indent: Option<Length>,
    /// The paint order of a positioned box among its siblings. Not inherited.
    pub z_index: Option<i32>,
    /// A grid's tracks and flow, and an item's place on its parent's grid. Not inherited.
    pub grid: Option<Rc<GridStyle>>,
    /// The width over the height the box keeps when only one of them is set. Not inherited.
    pub aspect_ratio: Option<f32>,
    /// The fewest lines of a paragraph left at the bottom of a page and carried to the top of
    /// the next; inherited, 2 when no ancestor sets them.
    pub orphans: Option<u16>,
    pub widows: Option<u16>,
    /// Whether lines take their fonts' ascent, descent and gap rounded to whole CSS pixels, as
    /// Chromium does; from the document's `lineMetrics: "pixel"`, set on the root and inherited.
    pub pixel_metrics: bool,
    /// Whether a view's `minHeight` counts once over the pages it spans, as in CSS: the part
    /// after a cut keeps only what the parts before it left of it. From the document's
    /// `splitMinHeight`, set on the root and inherited.
    pub split_min_height: bool,
    /// Whether the margin of a flex item at a page break is split, as Chromium splits it: the
    /// part above the break stays on the page and the rest starts the next one, where it is
    /// otherwise dropped as in block flow. From the document's `splitFlexMargins`, set on the
    /// root and inherited.
    pub split_flex_margins: bool,
    /// Whether balanced columns are as tall as an even share of their content whenever it fits
    /// them, as Chromium makes them, instead of as tall as the tallest column the share leaves.
    /// From the document's `evenColumnShare`, set on the root and inherited.
    pub even_column_share: bool,
    /// Disable editorial break preferences for Chromium compatibility.
    pub chromium_pagination: bool,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            display: Display::Flex,
            content_box: false,
            direction: Direction::Column,
            wrap: Wrap::Single,
            align_items: Align::Stretch,
            align_self: None,
            justify_content: Align::Start,
            justify_content_set: false,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: None,
            row_gap: Length::ZERO,
            column_gap: Length::ZERO,
            width: None,
            height: None,
            min_width: None,
            min_height: None,
            content_min_height: false,
            max_width: None,
            max_height: None,
            padding: [Length::ZERO; 4],
            margin: [Length::ZERO; 4],
            inset: [None; 4],
            absolute: false,
            float: Float::None,
            clear: Clear::None,
            border_width: [0.0; 4],
            border_color: [Color::BLACK; 4],
            border_style: [BorderStyle::Solid; 4],
            radius: [Length::ZERO; 4],
            background: None,
            extras: None,
            object_fit: ObjectFit::Fill,
            transform: Box::default(),
            transform_origin: [Length::Fraction(0.5); 2],
            object_position: [None; 2],
            color: None,
            font_family: None,
            font_size: None,
            font_weight: None,
            italic: None,
            decoration: None,
            letter_spacing: None,
            tab_size: None,
            line_height: None,
            text_align: None,
            text_align_last: None,
            vertical_align: VerticalAlign::Baseline,
            paragraph_rtl: None,
            text_wrap: None,
            hyphens: None,
            font_feature_settings: None,
            font_variant_numeric: None,
            max_lines: None,
            text_overflow: None,
            opacity: None,
            hidden: None,
            break_words: None,
            no_wrap: None,
            word_spacing: None,
            baseline_shift: None,
            word_break: None,
            text_indent: None,
            z_index: None,
            grid: None,
            aspect_ratio: None,
            orphans: None,
            widows: None,
            pixel_metrics: false,
            split_min_height: false,
            split_flex_margins: false,
            even_column_share: false,
            chromium_pagination: false,
        }
    }
}

/// The page a style resolves against: viewport units are fractions of it.
#[derive(Clone, Copy)]
pub struct Container {
    pub width: f32,
    pub height: f32,
}

pub(super) fn number_prefix(text: &str) -> Option<(f32, &str)> {
    let bytes = text.as_bytes();
    let mut end = 0;

    if bytes.first() == Some(&b'-') {
        end = 1;
    }

    let digits_start = end;

    while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
        end += 1;
    }

    if end == digits_start {
        return None;
    }

    text[..end]
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
        .map(|value| (value, &text[end..]))
}

/// A number, a number with a unit, a percentage or `auto`, as `transformUnit` reads them.
fn length(value: &Value, container: Container) -> Option<Length> {
    match value {
        Value::Number(number) => number.as_f64().map(|number| Length::Points(number as f32)),
        Value::String(text) => length_text(text.trim(), container),
        _ => None,
    }
}

fn length_text(text: &str, container: Container) -> Option<Length> {
    if text == "auto" {
        return Some(Length::Auto);
    }

    let (number, unit) = number_prefix(text)?;

    let points = match unit {
        "" | "pt" => number,
        "%" => return Some(Length::Fraction(number / 100.0)),
        "in" => number * POINTS_PER_INCH,
        "mm" => number * POINTS_PER_INCH / 25.4,
        "cm" => number * POINTS_PER_INCH / 2.54,
        "vh" => number * container.height / 100.0,
        "vw" => number * container.width / 100.0,
        "px" => number.round(),
        "rem" => number * DEFAULT_FONT_SIZE,
        _ => return None,
    };

    Some(Length::Points(points))
}

fn points(value: &Value, container: Container) -> Option<f32> {
    match length(value, container)? {
        Length::Points(points) => Some(points),
        _ => None,
    }
}

fn number(value: &Value) -> Option<f32> {
    match value {
        Value::Number(number) => number.as_f64().map(|number| number as f32),
        Value::String(text) => number_prefix(text.trim()).map(|(number, _)| number),
        _ => None,
    }
}

fn parts(value: &Value) -> Vec<String> {
    match value {
        Value::Number(number) => vec![number.to_string()],
        Value::String(text) => text.split_whitespace().map(str::to_owned).collect(),
        _ => Vec::new(),
    }
}

/// One to four values, expanded the CSS way: top, right, bottom, left.
fn box_sides(
    value: &Value,
    container: Container,
    auto: bool,
    maximum: usize,
) -> Option<Vec<Length>> {
    let parts = parts(value);

    if parts.is_empty() || parts.len() > maximum {
        return None;
    }

    parts
        .iter()
        .map(|part| length_text(part, container).filter(|length| auto || *length != Length::Auto))
        .collect()
}

fn align(value: &Value) -> Option<Align> {
    Some(match value.as_str()? {
        "flex-start" => Align::Start,
        "center" => Align::Center,
        "flex-end" => Align::End,
        "stretch" => Align::Stretch,
        "baseline" => Align::Baseline,
        "space-between" => Align::SpaceBetween,
        "space-around" => Align::SpaceAround,
        "space-evenly" => Align::SpaceEvenly,
        _ => return None,
    })
}

fn font_weight(value: &Value) -> Option<f32> {
    let text = match value {
        Value::Number(number) => return number.as_f64().map(|number| number as f32),
        Value::String(text) => text.trim().to_ascii_lowercase(),
        _ => return None,
    };

    Some(match text.as_str() {
        "thin" | "hairline" => 100.0,
        "ultralight" | "extralight" => 200.0,
        "light" => 300.0,
        "normal" => 400.0,
        "medium" => 500.0,
        "semibold" | "demibold" => 600.0,
        "bold" => 700.0,
        "ultrabold" | "extrabold" => 800.0,
        "heavy" | "black" => 900.0,
        other => other.parse::<i32>().ok()? as f32,
    })
}

fn position_keyword(text: &str) -> Option<Length> {
    Some(match text {
        "top" | "left" => Length::Fraction(0.0),
        "center" => Length::Fraction(0.5),
        "right" | "bottom" => Length::Fraction(1.0),
        _ => return None,
    })
}

impl Style {
    /// Resolves the style object of one node. Keys apply in the order they were written, so a
    /// longhand after a shorthand overrides it.
    pub fn resolve(
        source: Option<&Map<String, Value>>,
        container: Container,
    ) -> Result<Style, String> {
        let mut style = Style::default();
        let Some(source) = source else { return Ok(style) };

        for (key, value) in source {
            style.apply(key, value, container)?;
        }

        Ok(style)
    }

    fn apply(&mut self, key: &str, value: &Value, container: Container) -> Result<(), String> {
        let text = value.as_str().map(str::trim);

        match key {
            "flex" => self.apply_flex(value, container),
            "boxSizing" => {
                self.content_box = match text {
                    Some("border-box") => false,
                    Some("content-box") => true,
                    _ => return Err("boxSizing is border-box or content-box".into()),
                }
            }
            "display" => {
                self.display = match text {
                    Some("flex") => Display::Flex,
                    Some("block") => Display::Block,
                    Some("grid") => Display::Grid,
                    Some("flow-root") => Display::FlowRoot,
                    _ => return Err("display is flex, block, grid or flow-root".into()),
                }
            }
            "float" => {
                self.float = match text {
                    Some("none") => Float::None,
                    Some("left") => Float::Left,
                    Some("right") => Float::Right,
                    _ => return Err("float is none, left or right".into()),
                }
            }
            "clear" => {
                self.clear = match text {
                    Some("none") => Clear::None,
                    Some("left") => Clear::Left,
                    Some("right") => Clear::Right,
                    Some("both") => Clear::Both,
                    _ => return Err("clear is none, left, right or both".into()),
                }
            }
            "flexDirection" => {
                self.direction = match text {
                    Some("row") => Direction::Row,
                    Some("row-reverse") => Direction::RowReverse,
                    Some("column-reverse") => Direction::ColumnReverse,
                    _ => Direction::Column,
                }
            }
            "flexWrap" => {
                self.wrap = match text {
                    Some("wrap") => Wrap::Multiple,
                    Some("wrap-reverse") => Wrap::Reversed,
                    _ => Wrap::Single,
                }
            }
            "alignSelf" => self.align_self = align(value),
            "alignItems" => self.align_items = align(value).unwrap_or(Align::Stretch),
            "justifyContent" => {
                self.justify_content = align(value).unwrap_or(Align::Start);
                self.justify_content_set = true;
            }
            "gap" => {
                let parts = parts(value);
                let row = parts.first().and_then(|part| length_text(part, container));
                let column = parts.get(1).and_then(|part| length_text(part, container)).or(row);

                self.row_gap = row.unwrap_or(Length::ZERO);
                self.column_gap = column.unwrap_or(Length::ZERO);
            }
            "width" => self.width = length(value, container),
            "height" => self.height = length(value, container),
            "maxWidth" => self.max_width = length(value, container),
            "maxHeight" => self.max_height = length(value, container),
            "minWidth" => self.min_width = length(value, container),
            "minHeight" => {
                let least = length(value, container);
                self.content_min_height = matches!(least, Some(Length::Auto));
                self.min_height = least.filter(|least| !matches!(least, Length::Auto));
            }
            "padding" => {
                if let Some(sides) = box_sides(value, container, false, 4) {
                    self.padding = expand(&sides);
                }
            }
            "paddingVertical" => {
                if let Some(sides) = box_sides(value, container, false, 2) {
                    self.padding[TOP] = sides[0];
                    self.padding[BOTTOM] = *sides.get(1).unwrap_or(&sides[0]);
                }
            }
            "paddingHorizontal" => {
                if let Some(sides) = box_sides(value, container, false, 2) {
                    self.padding[RIGHT] = sides[0];
                    self.padding[LEFT] = *sides.get(1).unwrap_or(&sides[0]);
                }
            }
            "paddingTop" | "paddingRight" | "paddingBottom" | "paddingLeft" => {
                if let Some(sides) = box_sides(value, container, false, 1) {
                    self.padding[side_of(key)] = sides[0];
                }
            }
            "margin" => {
                if let Some(sides) = box_sides(value, container, true, 4) {
                    self.margin = expand(&sides);
                }
            }
            "marginVertical" => {
                if let Some(sides) = box_sides(value, container, true, 2) {
                    self.margin[TOP] = sides[0];
                    self.margin[BOTTOM] = *sides.get(1).unwrap_or(&sides[0]);
                }
            }
            "marginHorizontal" => {
                if let Some(sides) = box_sides(value, container, true, 2) {
                    self.margin[RIGHT] = sides[0];
                    self.margin[LEFT] = *sides.get(1).unwrap_or(&sides[0]);
                }
            }
            "orphans" | "widows" => {
                let count = value
                    .as_f64()
                    .filter(|count| count.fract() == 0.0 && (1.0..=1000.0).contains(count))
                    .ok_or("orphans and widows are whole numbers from 1 to 1000")?;

                if key == "orphans" {
                    self.orphans = Some(count as u16);
                } else {
                    self.widows = Some(count as u16);
                }
            }
            "maxLines" => self.max_lines = Some(max_lines(value)?),
            "marginTop" | "marginRight" | "marginBottom" | "marginLeft" => {
                if let Some(sides) = box_sides(value, container, true, 1) {
                    self.margin[side_of(key)] = sides[0];
                }
            }
            "fontFamily" => self.font_family = text.and_then(Family::from_name),
            "fontSize" => self.font_size = points(value, container),
            "fontWeight" => {
                self.font_weight = Some(font_weight(value).ok_or("Unsupported font weight")?);
            }
            "fontStyle" => {
                self.italic = match text {
                    Some("normal") => Some(false),
                    Some("italic" | "oblique") => Some(true),
                    _ => return Err("fontStyle is normal or italic".into()),
                }
            }
            "textDecoration" | "textDecorationLine" => {
                let mut lines = Decoration::default();

                for word in text.unwrap_or_default().split_whitespace() {
                    match word {
                        "underline" => lines.underline = true,
                        "line-through" => lines.line_through = true,
                        "none" => {}
                        _ => return Err("textDecoration is none, underline or line-through".into()),
                    }
                }

                self.decoration = Some(lines);
            }
            "tabSize" => {
                self.tab_size = if value.is_number() {
                    number(value).filter(|v| (0.0..=100000.).contains(v)).map(TabSize::Spaces)
                } else {
                    points(value, container).filter(|v| *v >= 0.).map(TabSize::Points)
                }
            }
            "letterSpacing" => self.letter_spacing = points(value, container),
            "lineHeight" => self.line_height = line_height(value, container),
            "textDirection" => {
                self.paragraph_rtl = match text {
                    Some("rtl") => Some(true),
                    Some("ltr") => Some(false),
                    _ => None,
                }
            }
            "verticalAlign" => {
                self.vertical_align = match text {
                    Some("top") => VerticalAlign::Top,
                    Some("bottom") => VerticalAlign::Bottom,
                    Some("baseline") => VerticalAlign::Baseline,
                    _ => return Err("verticalAlign must be baseline, top or bottom".into()),
                }
            }
            "textAlign" | "textAlignLast" => {
                let alignment = match text {
                    Some("left") => Some(TextAlign::Left),
                    Some("center") => Some(TextAlign::Center),
                    Some("right") => Some(TextAlign::Right),
                    Some("justify") => Some(TextAlign::Justify),
                    Some("auto") if key == "textAlignLast" => None,
                    _ if key == "textAlignLast" => return Err("invalid textAlignLast".into()),
                    _ => None,
                };
                if key == "textAlignLast" {
                    self.text_align_last = Some(alignment);
                } else {
                    self.text_align = alignment;
                }
            }
            "textWrap" => {
                self.text_wrap = match text {
                    Some("wrap") => Some(TextWrap::Wrap),
                    Some("pretty") => Some(TextWrap::Pretty),
                    Some("balance") => Some(TextWrap::Balance),
                    _ => None,
                }
            }
            "hyphens" => {
                self.hyphens = match text {
                    Some("manual") => Some(Hyphens::Manual),
                    Some("auto") => Some(Hyphens::Auto),
                    _ => None,
                }
            }
            "textOverflow" => {
                self.text_overflow = match text {
                    Some("clip") => Some(TextOverflow::Clip),
                    Some("ellipsis") => Some(TextOverflow::Ellipsis),
                    _ => None,
                }
            }
            "fontFeatureSettings" => self.font_feature_settings = Some(feature_settings(value)?),
            "fontVariantNumeric" => {
                self.font_variant_numeric = match text {
                    Some("normal") => Some(FontVariantNumeric::Normal),
                    Some("tabular-nums") => Some(FontVariantNumeric::TabularNums),
                    Some("oldstyle-nums") => Some(FontVariantNumeric::OldstyleNums),
                    Some("slashed-zero") => Some(FontVariantNumeric::SlashedZero),
                    _ => None,
                }
            }
            "color" => self.color = text.and_then(Color::parse),
            "backgroundColor" => self.background = text.and_then(Color::parse),
            "backgroundImage" => {
                let gradient = Gradient::parse(text.unwrap_or_default())?;

                self.set_extras(|extras| extras.background_image = Some(gradient));
            }
            "boxShadow" => {
                let shadows = Shadow::parse_list(text.unwrap_or_default())?;
                let shadow =
                    (!shadows.is_empty()).then(|| BoxShadow { shadows, place: String::new() });

                self.set_extras(|extras| extras.box_shadow = shadow);
            }
            "position" => self.absolute = text == Some("absolute"),
            "top" | "right" | "bottom" | "left" => {
                self.inset[side_of(key)] = length(value, container)
            }
            "borderRadius" => {
                if let Some(radius) =
                    length(value, container).filter(|radius| *radius != Length::Auto)
                {
                    self.radius = [radius; 4];
                }
            }
            "borderTopLeftRadius"
            | "borderTopRightRadius"
            | "borderBottomRightRadius"
            | "borderBottomLeftRadius" => {
                if let Some(radius) =
                    length(value, container).filter(|radius| *radius != Length::Auto)
                {
                    let corner = match key {
                        "borderTopLeftRadius" => TOP_LEFT,
                        "borderTopRightRadius" => TOP_RIGHT,
                        "borderBottomRightRadius" => BOTTOM_RIGHT,
                        _ => BOTTOM_LEFT,
                    };
                    self.radius[corner] = radius;
                }
            }
            "borderWidth" | "borderColor" | "borderStyle" => {
                self.apply_border(key, value, container, &[TOP, RIGHT, BOTTOM, LEFT])
            }
            "borderTop" | "borderRight" | "borderBottom" | "borderLeft" => {
                self.apply_border(key, value, container, &[side_of(key)])
            }
            "borderTopWidth" | "borderRightWidth" | "borderBottomWidth" | "borderLeftWidth" => {
                self.border_width[side_of(key.trim_end_matches("Width"))] =
                    points(value, container).unwrap_or(0.0)
            }
            "borderTopColor" | "borderRightColor" | "borderBottomColor" | "borderLeftColor" => {
                self.border_color[side_of(key.trim_end_matches("Color"))] =
                    text.and_then(Color::parse).unwrap_or(Color::BLACK)
            }
            "borderTopStyle" | "borderRightStyle" | "borderBottomStyle" | "borderLeftStyle" => {
                let side = side_of(key.trim_end_matches("Style"));

                match border_style(text.unwrap_or_default()) {
                    Some(style) => self.border_style[side] = style,
                    None => self.border_width[side] = 0.0,
                }
            }
            "objectFit" => {
                self.object_fit = match text {
                    Some("contain") => ObjectFit::Contain,
                    Some("cover") => ObjectFit::Cover,
                    Some("none") => ObjectFit::None,
                    Some("scale-down") => ObjectFit::ScaleDown,
                    _ => ObjectFit::Fill,
                }
            }
            "objectPosition" => self.apply_object_position(value, container),
            "transform" => self.transform = transform(text.unwrap_or_default(), container)
                .ok_or(
                    "transform is a list of rotate, scale, translate, skew and matrix functions",
                )?
                .into_boxed_slice(),
            "transformOrigin" => {
                let parts = parts(value);
                let resolve =
                    |part: &String| position_keyword(part).or_else(|| length_text(part, container));
                let horizontal = parts
                    .first()
                    .and_then(resolve)
                    .ok_or("transformOrigin is one or two positions")?;
                let vertical = parts
                    .get(1)
                    .map_or(Some(Length::Fraction(0.5)), resolve)
                    .ok_or("transformOrigin is one or two positions")?;

                self.transform_origin = [horizontal, vertical];
            }
            "opacity" => self.opacity = number(value),
            "wordSpacing" => self.word_spacing = points(value, container),
            "baselineShift" => {
                self.baseline_shift = Some(
                    points(value, container)
                        .filter(|shift| shift.is_finite())
                        .ok_or("baselineShift must be a length")?,
                );
            }
            "wordBreak" => {
                self.word_break = match value.as_str() {
                    Some("normal") => Some(WordBreak::Normal),
                    Some("break-all") => Some(WordBreak::BreakAll),
                    Some("keep-all") => Some(WordBreak::KeepAll),
                    _ => return Err("wordBreak must be normal, break-all or keep-all".into()),
                }
            }
            "textIndent" => {
                self.text_indent = match length(value, container) {
                    Some(length @ (Length::Points(_) | Length::Fraction(_))) => Some(length),
                    _ => return Err("textIndent must be a length or a percentage".into()),
                }
            }
            "gridTemplateColumns"
            | "gridTemplateRows"
            | "gridAutoColumns"
            | "gridAutoRows"
            | "gridAutoFlow"
            | "gridColumn"
            | "gridRow" => {
                Rc::make_mut(self.grid.get_or_insert_with(Rc::default)).read(key, value)?;
            }
            "aspectRatio" => {
                self.aspect_ratio = Some(
                    value
                        .as_f64()
                        .map(|ratio| ratio as f32)
                        .filter(|ratio| ratio.is_finite() && *ratio > 0.0)
                        .ok_or("aspectRatio is a positive number")?,
                );
            }
            "zIndex" => {
                self.z_index = value
                    .as_i64()
                    .and_then(|index| i32::try_from(index).ok())
                    .map(Some)
                    .ok_or("zIndex must be an integer")?
            }
            "whiteSpace" => {
                self.no_wrap = match value.as_str() {
                    Some("nowrap") => Some(true),
                    Some("normal") => Some(false),
                    _ => return Err("whiteSpace must be normal or nowrap".into()),
                }
            }
            "overflowWrap" => {
                self.break_words = match value.as_str() {
                    Some("normal") => Some(false),
                    Some("break-word" | "anywhere") => Some(true),
                    _ => return Err("overflowWrap must be normal, break-word or anywhere".into()),
                }
            }
            "visibility" => {
                self.hidden = match value.as_str() {
                    Some("hidden") => Some(true),
                    Some("visible") => Some(false),
                    _ => return Err("visibility must be visible or hidden".into()),
                }
            }
            _ => {}
        }

        Ok(())
    }

    /// `flex: n` is grow n, shrink 1, basis 0; the keywords and the three-part form follow CSS.
    fn apply_flex(&mut self, value: &Value, container: Container) {
        let text = value.as_str().map(str::trim);

        let (grow, shrink, basis) = match text {
            Some("auto") => (1.0, 1.0, Length::Auto),
            Some("none") => (0.0, 0.0, Length::Auto),
            Some("initial") => (0.0, 1.0, Length::Auto),
            _ => {
                let parts = parts(value);
                let part = |index: usize| {
                    parts.get(index).and_then(|part| number_prefix(part)).map(|(number, _)| number)
                };
                let basis = parts.get(2).and_then(|part| length_text(part, container));

                (part(0).unwrap_or(1.0), part(1).unwrap_or(1.0), basis.unwrap_or(Length::ZERO))
            }
        };

        self.flex_grow = grow;
        // An explicit zero uses the default shrink factor of one.
        self.flex_shrink = if shrink == 0.0 { 1.0 } else { shrink };
        self.flex_basis = Some(basis);
    }

    /// `borderWidth`, `borderColor` and `borderStyle` take one value, or the whole
    /// `<width> <style> <color>` shorthand, which `borderTop` and the other sides also take.
    fn apply_border(&mut self, key: &str, value: &Value, container: Container, sides: &[usize]) {
        let all = parts(value);

        let (width, style, color) = if all.len() >= 3 && length_text(&all[0], container).is_some() {
            (Some(all[0].clone()), Some(all[1].clone()), Some(all[2..].join(" ")))
        } else {
            let single = match value {
                Value::Number(number) => number.to_string(),
                Value::String(text) => text.trim().to_owned(),
                _ => return,
            };

            match key {
                "borderColor" => (None, None, Some(single)),
                "borderStyle" => (None, Some(single), None),
                _ => (Some(single), None, None),
            }
        };

        for &side in sides {
            if let Some(Length::Points(width)) =
                width.as_ref().and_then(|width| length_text(width, container))
            {
                self.border_width[side] = width;
            }

            match style.as_deref().map(border_style) {
                Some(Some(style)) => self.border_style[side] = style,
                Some(None) => self.border_width[side] = 0.0,
                None => {}
            }

            if let Some(color) = color.as_deref().and_then(Color::parse) {
                self.border_color[side] = color;
            }
        }
    }

    fn apply_object_position(&mut self, value: &Value, container: Container) {
        let parts = parts(value);

        let (horizontal, vertical) = match parts.as_slice() {
            [single] if single == "top" || single == "bottom" => ("center", single.as_str()),
            [single] => (single.as_str(), "center"),
            [horizontal, vertical, ..] => (horizontal.as_str(), vertical.as_str()),
            [] => return,
        };

        let resolve = |part: &str| position_keyword(part).or_else(|| length_text(part, container));

        self.object_position = [resolve(horizontal), resolve(vertical)];
    }

    /// Changes the style's rarer paints, and drops them when none is left.
    fn set_extras(&mut self, change: impl FnOnce(&mut PaintExtras)) {
        let mut extras = self.extras.take().map(Rc::unwrap_or_clone).unwrap_or_default();

        change(&mut extras);

        if extras.background_image.is_some() || extras.box_shadow.is_some() {
            self.extras = Some(Rc::new(extras));
        }
    }

    /// Fills the inheritable properties this style left unset from its parent.
    pub fn inherit(&mut self, parent: &Style) {
        self.color = self.color.or(parent.color);
        self.font_family = self.font_family.or(parent.font_family);
        self.font_size = self.font_size.or(parent.font_size);
        self.font_weight = self.font_weight.or(parent.font_weight);
        self.italic = self.italic.or(parent.italic);
        self.decoration = self.decoration.or(parent.decoration);
        self.tab_size = self.tab_size.or(parent.tab_size);
        self.letter_spacing = self.letter_spacing.or(parent.letter_spacing);
        self.line_height = self.line_height.or(parent.line_height);
        self.text_align = self.text_align.or(parent.text_align);
        self.text_align_last = self.text_align_last.or(parent.text_align_last);
        self.paragraph_rtl = self.paragraph_rtl.or(parent.paragraph_rtl);
        self.text_wrap = self.text_wrap.or(parent.text_wrap);
        self.hyphens = self.hyphens.or(parent.hyphens);
        self.font_feature_settings =
            self.font_feature_settings.take().or_else(|| parent.font_feature_settings.clone());
        self.font_variant_numeric = self.font_variant_numeric.or(parent.font_variant_numeric);
        self.opacity = self.opacity.or(parent.opacity);
        self.hidden = self.hidden.or(parent.hidden);
        self.break_words = self.break_words.or(parent.break_words);
        self.no_wrap = self.no_wrap.or(parent.no_wrap);
        self.word_spacing = self.word_spacing.or(parent.word_spacing);
        self.word_break = self.word_break.or(parent.word_break);
        self.text_indent = self.text_indent.or(parent.text_indent);
        self.orphans = self.orphans.or(parent.orphans);
        self.widows = self.widows.or(parent.widows);
        self.pixel_metrics |= parent.pixel_metrics;
        self.split_min_height |= parent.split_min_height;
        self.split_flex_margins |= parent.split_flex_margins;
        self.even_column_share |= parent.even_column_share;
        self.chromium_pagination |= parent.chromium_pagination;
        if self.pixel_metrics && self.chromium_pagination {
            // Blink resolves an explicit computed line height to the nearest
            // layout unit before accumulating lines in a block.
            const UNIT: f32 = 0.75 / 64.;
            if let Some(LineHeight::Points(height)) = &mut self.line_height {
                *height = (*height / UNIT).round() * UNIT;
            }
        }
    }

    /// The lines a text in this style keeps; `None` when `maxLines` is not set, whatever
    /// `textOverflow` says.
    pub fn line_clamp(&self) -> Option<LineClamp> {
        self.max_lines
            .map(|max| LineClamp { max, overflow: self.text_overflow.unwrap_or_default() })
    }

    /// The OpenType features text in this style is shaped with: `fontVariantNumeric` lowered to
    /// `tnum`, `onum` or `zero`, and `fontFeatureSettings` on top of it, so that when both name a
    /// tag the settings win, as in CSS. Sorted by tag; `None` when the text has none, so that
    /// spans without features hold, count and allocate nothing for them.
    pub fn features(&self) -> Option<Rc<[Feature]>> {
        let numeric = self.font_variant_numeric.and_then(FontVariantNumeric::tag);

        match (&self.font_feature_settings, numeric) {
            (None, None) => None,
            (Some(settings), None) => (!settings.is_empty()).then(|| settings.clone()),
            (settings, Some(tag)) => {
                let settings = settings.as_deref().unwrap_or_default();
                let mut features = settings.to_vec();

                if !settings.iter().any(|feature| feature.tag == tag) {
                    features.push(Feature { tag, value: 1 });
                    features.sort_by_key(|feature| feature.tag);
                }

                Some(features.into())
            }
        }
    }

    /// The `transform` as one matrix `[a, b, c, d, e, f]` (x' = a·x + c·y + e,
    /// y' = b·x + d·y + f) on the page, about the origin of the box at `x`, `y` sized `width` by
    /// `height`; `None` without a transform. Painting and the layout report share it.
    pub fn transform_matrix(&self, x: f32, y: f32, width: f32, height: f32) -> Option<[f32; 6]> {
        // A singular matrix is not a valid PDF graphics transformation.
        if self.collapsed_matrix() {
            return None;
        }
        self.composed_matrix(x, y, width, height)
    }

    fn collapsed_matrix(&self) -> bool {
        matches!(self.transform.as_ref(), [TransformStep::Matrix([a,b,c,d,_,_])] if a*d == b*c)
    }

    /// Non-invertible CSS transforms suppress paint but the transformed
    /// border box still contributes to both axes of print overflow.
    pub(super) fn collapsed_extent(&self, width: f32, height: f32) -> Option<(f32, f32)> {
        if !self.chromium_pagination || !self.collapsed_matrix() {
            return None;
        }
        let [a, b, c, d, e, f] = self.composed_matrix(0., 0., width, height)?;
        Some((
            a.max(0.) * width + c.max(0.) * height + e,
            b.max(0.) * width + d.max(0.) * height + f,
        ))
    }

    fn composed_matrix(&self, x: f32, y: f32, width: f32, height: f32) -> Option<[f32; 6]> {
        if self.transform.is_empty() {
            return None;
        }

        let resolve = |length: Length, size: f32| match length {
            Length::Points(points) => points,
            Length::Fraction(fraction) => fraction * size,
            Length::Auto => size / 2.0,
        };
        let multiply = |m: [f32; 6], n: [f32; 6]| {
            [
                m[0] * n[0] + m[2] * n[1],
                m[1] * n[0] + m[3] * n[1],
                m[0] * n[2] + m[2] * n[3],
                m[1] * n[2] + m[3] * n[3],
                m[0] * n[4] + m[2] * n[5] + m[4],
                m[1] * n[4] + m[3] * n[5] + m[5],
            ]
        };
        let origin_x = x + resolve(self.transform_origin[0], width);
        let origin_y = y + resolve(self.transform_origin[1], height);
        let mut matrix = [1.0, 0.0, 0.0, 1.0, origin_x, origin_y];

        for step in &self.transform {
            let next = match *step {
                TransformStep::Matrix([a, b, c, d, e, f]) => [a, b, c, d, e * 0.75, f * 0.75],
                TransformStep::Rotate(angle) => {
                    let (sin, cos) = angle.sin_cos();
                    [cos, sin, -sin, cos, 0.0, 0.0]
                }
                TransformStep::Scale(x, y) => [x, 0.0, 0.0, y, 0.0, 0.0],
                TransformStep::Translate(x, y) => {
                    [1.0, 0.0, 0.0, 1.0, resolve(x, width), resolve(y, height)]
                }
                TransformStep::Skew(x, y) => [1.0, y.tan(), x.tan(), 1.0, 0.0, 0.0],
            };

            matrix = multiply(matrix, next);
        }

        matrix = multiply(matrix, [1.0, 0.0, 0.0, 1.0, -origin_x, -origin_y]);
        // A scaled print layer starts at a pixel-snapped box origin. An
        // ordinary translation retains the fractional offset of its text.
        if self.chromium_pagination && matrix[0] != 1. && matrix[1] == 0. && matrix[2] == 0. {
            matrix[4] += (x / 0.75).round() * 0.75 - x;
        }

        Some(matrix)
    }

    pub fn is_row(&self) -> bool {
        self.display == Display::Flex
            && matches!(self.direction, Direction::Row | Direction::RowReverse)
    }

    /// Whether the children stack top to bottom in the order written.
    pub fn stacks(&self) -> bool {
        match self.display {
            Display::Block | Display::FlowRoot => true,
            Display::Flex => self.direction == Direction::Column,
            Display::Grid => false,
        }
    }
}

fn expand(sides: &[Length]) -> [Length; 4] {
    let first = sides[0];
    let second = *sides.get(1).unwrap_or(&first);
    let third = *sides.get(2).unwrap_or(&first);
    let fourth = *sides.get(3).unwrap_or(&second);

    [first, second, third, fourth]
}

/// A border style keyword, or `None` for `none` and `hidden`, which remove the border.
/// An angle in degrees, radians or turns, as radians.
fn angle(text: &str) -> Option<f32> {
    let (number, unit) = number_prefix(text.trim())?;

    Some(match unit.trim() {
        "deg" => number.to_radians(),
        "rad" => number,
        "turn" => number * std::f32::consts::TAU,
        "" if number == 0.0 => 0.0,
        _ => return None,
    })
}

/// A CSS transform list such as `rotate(-30deg) scale(1.2)`, or `none`.
fn transform(text: &str, container: Container) -> Option<Vec<TransformStep>> {
    let mut steps = Vec::new();
    let mut rest = text.trim();

    if rest == "none" {
        return Some(steps);
    }

    while !rest.is_empty() {
        let open = rest.find('(')?;
        let close = rest.find(')')?;
        let name = rest[..open].trim();
        let arguments: Vec<&str> = rest[open + 1..close].split(',').map(str::trim).collect();
        let number = |index: usize| {
            arguments
                .get(index)
                .and_then(|part| part.parse::<f32>().ok())
                .filter(|value| value.is_finite())
        };
        let distance =
            |index: usize| arguments.get(index).and_then(|part| length_text(part, container));

        steps.push(match (name, arguments.len()) {
            ("matrix", 6) => TransformStep::Matrix([
                number(0)?,
                number(1)?,
                number(2)?,
                number(3)?,
                number(4)?,
                number(5)?,
            ]),
            ("rotate", 1) => TransformStep::Rotate(angle(arguments[0])?),
            ("scale", 1) => TransformStep::Scale(number(0)?, number(0)?),
            ("scale", 2) => TransformStep::Scale(number(0)?, number(1)?),
            ("scaleX", 1) => TransformStep::Scale(number(0)?, 1.0),
            ("scaleY", 1) => TransformStep::Scale(1.0, number(0)?),
            ("translate", 1) => TransformStep::Translate(distance(0)?, Length::ZERO),
            ("translate", 2) => TransformStep::Translate(distance(0)?, distance(1)?),
            ("translateX", 1) => TransformStep::Translate(distance(0)?, Length::ZERO),
            ("translateY", 1) => TransformStep::Translate(Length::ZERO, distance(0)?),
            ("skew", 1) => TransformStep::Skew(angle(arguments[0])?, 0.0),
            ("skew", 2) => TransformStep::Skew(angle(arguments[0])?, angle(arguments[1])?),
            ("skewX", 1) => TransformStep::Skew(angle(arguments[0])?, 0.0),
            ("skewY", 1) => TransformStep::Skew(0.0, angle(arguments[0])?),
            _ => return None,
        });

        if steps.len() > 8 {
            return None;
        }

        rest = rest[close + 1..].trim_start();
    }

    Some(steps)
}

/// A length with a unit (pt, px, in, cm, mm) or a bare number of points, in points.
pub(crate) fn length_in_points(text: &str) -> Option<f32> {
    let (number, unit) = number_prefix(text.trim())?;

    Some(match unit {
        "" | "pt" => number,
        "px" => number * 0.75,
        "in" => number * 72.0,
        "cm" => number * 72.0 / 2.54,
        "mm" => number * 72.0 / 25.4,
        _ => return None,
    })
}

/// One line, written as the `<width> <style> <color>` shorthand `border` takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    /// In points; 0 for a style of `none` or `hidden`, which draws no line.
    pub width: f32,
    pub style: BorderStyle,
    pub color: Color,
}

impl Border {
    /// Reads the whole `<width> <style> <color>` shorthand with the pieces `border` reads it
    /// with, naming only the styles the engine draws (`solid`, `dashed`, `dotted`) or none
    /// (`none`, `hidden`): `None` when it is anything else.
    pub fn parse(text: &str) -> Option<Border> {
        let mut words = text.split_whitespace();
        let width = words.next()?;
        let style = words.next()?;
        let color = Color::parse(&words.collect::<Vec<_>>().join(" "))?;
        let Some(Length::Points(width)) = length_text(width, Container { width: 0.0, height: 0.0 })
        else {
            return None;
        };

        if !(width >= 0.0 && width.is_finite()) {
            return None;
        }

        match style {
            "solid" | "dashed" | "dotted" | "none" | "hidden" => Some(match border_style(style) {
                Some(style) => Border { width, style, color },
                None => Border { width: 0.0, style: BorderStyle::Solid, color },
            }),
            _ => None,
        }
    }
}

fn border_style(name: &str) -> Option<BorderStyle> {
    match name {
        "dashed" => Some(BorderStyle::Dashed),
        "dotted" => Some(BorderStyle::Dotted),
        "double" => Some(BorderStyle::Double),
        "groove" => Some(BorderStyle::Groove),
        "ridge" => Some(BorderStyle::Ridge),
        "inset" => Some(BorderStyle::Inset),
        "outset" => Some(BorderStyle::Outset),
        "none" | "hidden" => None,
        _ => Some(BorderStyle::Solid),
    }
}

fn side_of(key: &str) -> usize {
    if key.ends_with("Top") || key == "top" {
        TOP
    } else if key.ends_with("Right") || key == "right" {
        RIGHT
    } else if key.ends_with("Bottom") || key == "bottom" {
        BOTTOM
    } else {
        LEFT
    }
}

/// A bare number or a percentage is a multiple of the font size of the text it reaches; a value
/// with a unit is an absolute height.
fn line_height(value: &Value, container: Container) -> Option<LineHeight> {
    let height = match value {
        Value::Number(number) => number.as_f64().map(|number| LineHeight::Multiple(number as f32)),
        Value::String(text) => {
            let text = text.trim();

            if text == "normal" {
                return Some(LineHeight::Normal);
            }

            if let Ok(multiple) = text.parse::<f32>() {
                return (multiple > 0.0).then_some(LineHeight::Multiple(multiple));
            }

            match length_text(text, container)? {
                Length::Points(points) => Some(LineHeight::Points(points)),
                Length::Fraction(fraction) => Some(LineHeight::Multiple(fraction)),
                Length::Auto => None,
            }
        }
        _ => None,
    };

    height.filter(|height| height.points(1.0).is_some_and(|points| points > 0.0))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        BOTTOM, BorderStyle, Color, Container, LEFT, Length, LineHeight, RIGHT, Style, TOP,
    };

    #[test]
    fn shaded_borders_take_chromiums_darker_and_lighter_colors() {
        let shades = |text: &str| {
            let color = Color::parse(text).unwrap();
            let rgb = |color: Color| (color.red, color.green, color.blue);
            (rgb(color.darker()), rgb(color.lighter()))
        };
        assert_eq!(shades("#c5c5c5"), ((0x71, 0x71, 0x71), (0xff, 0xff, 0xff)));
        assert_eq!(shades("#808080"), ((0x2c, 0x2c, 0x2c), (0xd4, 0xd4, 0xd4)));
        assert_eq!(shades("black"), ((0x54, 0x54, 0x54), (0xa8, 0xa8, 0xa8)));
        assert_eq!(shades("white").0, (0xab, 0xab, 0xab));
        assert_eq!(shades("#3366cc"), ((0x1e, 0x3c, 0x78), (0x3f, 0x7f, 0xff)));
    }

    #[test]
    fn a_groove_is_dark_outside_and_light_inside_on_the_top_and_left() {
        let color = Color::parse("#c5c5c5").unwrap();
        let bands = BorderStyle::Groove.bands(TOP, color, 2.0).unwrap();
        assert_eq!(bands.len(), 2);
        assert_eq!((bands[0].2.red, bands[1].2.red), (0x71, 0xff));
        let bands = BorderStyle::Groove.bands(BOTTOM, color, 2.0).unwrap();
        assert_eq!((bands[0].2.red, bands[1].2.red), (0xff, 0x71));
        assert_eq!(BorderStyle::Double.bands(TOP, color, 2.0).unwrap().len(), 1);
        assert_eq!(BorderStyle::Double.bands(TOP, color, 3.0).unwrap().len(), 2);
        assert!(BorderStyle::Solid.bands(TOP, color, 3.0).is_none());
    }

    fn resolve(style: serde_json::Value) -> Style {
        Style::resolve(style.as_object(), Container { width: 600.0, height: 800.0 })
            .expect("a valid style")
    }

    #[test]
    fn css_matrix_keeps_overflow_separate_from_paint() {
        let mut style = resolve(json!({"transform":"matrix(1,2,2,4,4,8)"}));
        assert_eq!(style.collapsed_extent(100., 20.), None);
        style.chromium_pagination = true;
        assert_eq!(style.collapsed_extent(100., 20.), Some((123., 156.)));
        assert_eq!(style.transform_matrix(5., 0., 100., 20.), None);
        let translated = resolve(json!({"transform":"matrix(1,0,0,1,4,8)"}));
        assert_eq!(translated.transform_matrix(5., 0., 100., 20.), Some([1., 0., 0., 1., 3., 6.]));
    }

    #[test]
    fn resolves_css_color_space_syntax() {
        let red = Color::parse("#ff0000").unwrap();
        assert_eq!(Color::parse("color(srgb 1 0 0)"), Some(red));
    }

    #[test]
    fn max_lines_and_text_overflow_clamp_only_the_text_that_sets_them() {
        use super::{LineClamp, TextOverflow};

        let clamp = |max, overflow| Some(LineClamp { max, overflow });

        assert_eq!(resolve(json!({ "maxLines": 2 })).line_clamp(), clamp(2, TextOverflow::Clip));
        assert_eq!(
            resolve(json!({ "maxLines": 1000.0, "textOverflow": "ellipsis" })).line_clamp(),
            clamp(1000, TextOverflow::Ellipsis)
        );
        assert_eq!(resolve(json!({ "textOverflow": "ellipsis" })).line_clamp(), None);
        assert_eq!(resolve(json!({ "maxLines": 1, "textOverflow": "fade" })).line_clamp(), {
            clamp(1, TextOverflow::Clip)
        });

        let mut child = resolve(json!({}));
        child.inherit(&resolve(json!({ "maxLines": 1, "textOverflow": "ellipsis" })));
        assert_eq!(child.line_clamp(), None);
        assert_eq!(child.text_overflow, None);

        for wrong in [json!(0), json!(1001), json!(1.5), json!("2")] {
            let refused = Style::resolve(
                json!({ "maxLines": wrong }).as_object(),
                Container { width: 600.0, height: 800.0 },
            );

            assert!(refused.is_err());
        }
    }

    #[test]
    fn features_inherit_and_the_settings_win_over_the_numeric_variant() {
        use crate::fonts::Feature;

        let feature = |tag: &[u8; 4], value| Feature { tag: *tag, value };
        let none = resolve(json!({}));

        assert!(none.features().is_none());
        assert_eq!(
            resolve(json!({ "fontVariantNumeric": "tabular-nums" })).features().as_deref(),
            Some(&[feature(b"tnum", 1)][..])
        );
        assert!(resolve(json!({ "fontVariantNumeric": "normal" })).features().is_none());
        assert!(resolve(json!({ "fontFeatureSettings": {} })).features().is_none());
        assert_eq!(
            resolve(json!({ "fontFeatureSettings": { "liga": 0, "ccmp": 1 } }))
                .features()
                .as_deref(),
            Some(&[feature(b"ccmp", 1), feature(b"liga", 0)][..])
        );

        let both = resolve(json!({
            "fontVariantNumeric": "slashed-zero",
            "fontFeatureSettings": { "zero": 0, "liga": 0 },
        }));
        assert_eq!(
            both.features().as_deref(),
            Some(&[feature(b"liga", 0), feature(b"zero", 0)][..])
        );

        let mut child = resolve(json!({ "fontVariantNumeric": "oldstyle-nums" }));
        let mut parent = resolve(json!({ "fontFeatureSettings": { "liga": 0 } }));
        parent.font_variant_numeric = Some(super::FontVariantNumeric::TabularNums);
        child.inherit(&parent);
        assert_eq!(
            child.features().as_deref(),
            Some(&[feature(b"liga", 0), feature(b"onum", 1)][..])
        );

        let mut reset =
            resolve(json!({ "fontVariantNumeric": "normal", "fontFeatureSettings": {} }));
        reset.inherit(&parent);
        assert!(reset.features().is_none());
    }

    #[test]
    fn expands_shorthands_in_written_order() {
        let style = resolve(
            json!({ "padding": "4 8", "paddingTop": 1, "margin": "1 2 3 4", "paddingHorizontal": 9 }),
        );

        assert_eq!(style.padding[TOP], Length::Points(1.0));
        assert_eq!(style.padding[BOTTOM], Length::Points(4.0));
        assert_eq!(
            (style.padding[LEFT], style.padding[RIGHT]),
            (Length::Points(9.0), Length::Points(9.0))
        );
        assert_eq!(style.margin, [1.0, 2.0, 3.0, 4.0].map(Length::Points));
    }

    #[test]
    fn reads_units_percentages_and_viewport_lengths() {
        let style = resolve(
            json!({ "width": "50%", "height": "1in", "minWidth": "10vw", "maxHeight": "25.4mm", "top": "auto" }),
        );

        assert_eq!(style.width, Some(Length::Fraction(0.5)));
        assert_eq!(style.height, Some(Length::Points(72.0)));
        assert_eq!(style.min_width, Some(Length::Points(60.0)));
        assert_eq!(style.max_height, Some(Length::Points(72.0)));
        assert_eq!(style.inset[TOP], Some(Length::Auto));
    }

    #[test]
    fn flex_number_grows_from_a_zero_basis_and_shrink_is_never_zero() {
        let grown = resolve(json!({ "flex": 2 }));
        let none = resolve(json!({ "flex": "none" }));

        assert_eq!(
            (grown.flex_grow, grown.flex_shrink, grown.flex_basis),
            (2.0, 1.0, Some(Length::ZERO))
        );
        assert_eq!(
            (none.flex_grow, none.flex_shrink, none.flex_basis),
            (0.0, 1.0, Some(Length::Auto))
        );
    }

    #[test]
    fn line_height_is_a_multiple_of_the_text_it_reaches_or_a_height_in_points() {
        let height = |style: serde_json::Value| resolve(style).line_height;

        assert_eq!(
            height(json!({ "fontSize": 10, "lineHeight": 1.5 })),
            Some(LineHeight::Multiple(1.5))
        );
        assert_eq!(height(json!({ "lineHeight": "150%" })), Some(LineHeight::Multiple(1.5)));
        assert_eq!(height(json!({ "lineHeight": "20pt" })), Some(LineHeight::Points(20.0)));
        assert_eq!(height(json!({ "lineHeight": 0 })), None);
        assert_eq!(LineHeight::Multiple(1.5).points(22.0), Some(33.0));
        assert_eq!(LineHeight::Points(20.0).points(22.0), Some(20.0));
        assert_eq!(height(json!({ "lineHeight": "normal" })), Some(LineHeight::Normal));
        assert_eq!(LineHeight::Normal.points(22.0), None);
    }

    #[test]
    fn normal_line_height_blocks_an_inherited_height_and_itself_inherits() {
        let parent = resolve(json!({ "lineHeight": 3 }));
        let mut child = resolve(json!({ "lineHeight": "normal" }));
        child.inherit(&parent);
        let mut grandchild = Style::default();
        grandchild.inherit(&child);
        assert_eq!(child.line_height, Some(LineHeight::Normal));
        assert_eq!(grandchild.line_height, Some(LineHeight::Normal));
    }

    #[test]
    fn reads_colors_weights_and_borders() {
        let style = resolve(
            json!({ "color": "rgba(255, 0, 0, 0.5)", "fontWeight": "semibold", "borderWidth": "2 dashed #00f" }),
        );

        assert_eq!(style.color.map(|color| (color.red, color.alpha)), Some((255, 128.0 / 255.0)));
        assert_eq!(style.font_weight, Some(600.0));
        assert_eq!(style.border_width, [2.0; 4]);
        assert_eq!(style.border_color[TOP], Color { red: 0, green: 0, blue: 255, alpha: 1.0 });
        assert!(
            Style::resolve(
                json!({ "fontWeight": "heaviest" }).as_object(),
                Container { width: 1.0, height: 1.0 }
            )
            .is_err()
        );
    }
}
