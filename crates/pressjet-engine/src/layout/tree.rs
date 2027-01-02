//! The layout tree: validation of the request's node tree and its typed form.
//!
//! Validation is closed: fixed sets of node kinds, property keys and style keys, bounded numbers
//! and strings, a depth and node budget, and a document that contains pages and nothing else. A
//! refusal names the failing place as a JSON Pointer into the layout.

use std::borrow::Cow;
use std::cell::{OnceCell, Ref, RefCell};
use std::collections::{HashMap, VecDeque};
use std::hash::BuildHasher;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;

use krilla::configure::Archival;
use krilla::tagging::TableHeaderScope;
use serde_json::{Map, Value};

use crate::barcode::{Format, Spec, Symbol, encode};
use crate::fonts::{Family, fonts};
use crate::images::{ImageAssets, Picture, PixelBudget, decode_base64};
use crate::layout::engine::{ChildScan, IMAGE_SAFETY_HEIGHT, page_padding};
use crate::layout::float::Band;
use crate::layout::gradient::Gradient;
use crate::layout::hyphenate::{Exceptions, Hyphenation};
use crate::layout::shadow::Shadow;
use crate::layout::style::{
    BOTTOM, Color, Container, DEFAULT_FONT_SIZE, Hyphens, LEFT, Length, LineClamp, RIGHT, Style,
    TOP, TextAlign, TextWrap, feature_settings, max_lines,
};
use crate::layout::text::{Line, Shaped, Span};
use crate::limits::Limits;
use crate::properties::{Properties, field};

pub(crate) const STYLE_KEYS: &[&str] = &[
    "display",
    "boxSizing",
    "flex",
    "flexDirection",
    "flexWrap",
    "alignSelf",
    "alignItems",
    "justifyContent",
    "gap",
    "width",
    "height",
    "maxWidth",
    "maxHeight",
    "minWidth",
    "minHeight",
    "padding",
    "paddingVertical",
    "paddingHorizontal",
    "paddingTop",
    "paddingBottom",
    "paddingLeft",
    "paddingRight",
    "margin",
    "marginTop",
    "marginBottom",
    "marginLeft",
    "marginRight",
    "marginVertical",
    "marginHorizontal",
    "fontFamily",
    "fontSize",
    "fontWeight",
    "fontStyle",
    "textDecoration",
    "letterSpacing",
    "tabSize",
    "lineHeight",
    "textAlign",
    "textAlignLast",
    "verticalAlign",
    "textDirection",
    "textWrap",
    "hyphens",
    "fontFeatureSettings",
    "fontVariantNumeric",
    "maxLines",
    "textOverflow",
    "color",
    "backgroundColor",
    "backgroundImage",
    "boxShadow",
    "position",
    "float",
    "clear",
    "top",
    "bottom",
    "left",
    "right",
    "borderRadius",
    "borderTopLeftRadius",
    "borderTopRightRadius",
    "borderBottomRightRadius",
    "borderBottomLeftRadius",
    "borderWidth",
    "borderColor",
    "borderStyle",
    "borderTop",
    "borderRight",
    "borderBottom",
    "borderLeft",
    "borderTopWidth",
    "borderRightWidth",
    "borderBottomWidth",
    "borderLeftWidth",
    "borderTopColor",
    "borderRightColor",
    "borderBottomColor",
    "borderLeftColor",
    "borderTopStyle",
    "borderRightStyle",
    "borderBottomStyle",
    "borderLeftStyle",
    "objectFit",
    "objectPosition",
    "opacity",
    "visibility",
    "overflowWrap",
    "whiteSpace",
    "wordSpacing",
    "baselineShift",
    "wordBreak",
    "textIndent",
    "zIndex",
    "gridTemplateColumns",
    "gridTemplateRows",
    "gridAutoColumns",
    "gridAutoRows",
    "gridAutoFlow",
    "gridColumn",
    "gridRow",
    "aspectRatio",
    "transform",
    "transformOrigin",
    "orphans",
    "widows",
];

const MAXIMUM_DEPTH: usize = 32;
const MAXIMUM_STYLE_TEXT: usize = 160;
/// The longest `backgroundImage`, in UTF-16 code units.
const MAXIMUM_GRADIENT_TEXT: usize = 1024;
/// Why a `backgroundImage` that is not a short enough string is refused.
pub(super) const GRADIENT_TEXT: &str = "backgroundImage is a gradient of at most 1024 characters";
/// The longest `boxShadow`, in UTF-16 code units.
const MAXIMUM_SHADOW_TEXT: usize = 512;
/// Why a `boxShadow` that is not a short enough string is refused.
pub(super) const SHADOW_TEXT: &str = "boxShadow is a list of shadows of at most 512 characters";
const MAXIMUM_NUMBER: f64 = 100_000.0;
const MAXIMUM_TEXT: usize = 100_000;

/// The shortest and longest page side a layout accepts, in points.
pub(crate) const PAGE_SIDE: std::ops::RangeInclusive<f32> = 36.0..=14_400.0;

/// Named page sizes in points.
/// A page size: a name (`LETTER`, `A4`, `LEGAL`, `A5`) optionally followed by `landscape`, or a
/// width and a height in points or with units (`"210mm 297mm"`). `None` when it is neither.
pub(crate) fn page_size(size: Option<&str>) -> Option<(f32, f32)> {
    let Some(size) = size else { return Some((612.0, 792.0)) };
    let parts: Vec<&str> = size.split_whitespace().collect();
    let named = |name: &str| match name {
        "LETTER" => Some((612.0, 792.0)),
        "A4" => Some((595.28, 841.89)),
        "A5" => Some((419.53, 595.28)),
        "LEGAL" => Some((612.0, 1008.0)),
        _ => None,
    };
    let length = |part: &str| match crate::layout::style::length_in_points(part) {
        Some(points) if PAGE_SIDE.contains(&points) => Some(points),
        _ => None,
    };

    match parts.as_slice() {
        [name] => named(name),
        [name, "landscape"] => named(name).map(|(width, height)| (height, width)),
        [name, "portrait"] => named(name),
        [width, height] => Some((length(width)?, length(height)?)),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Page,
    View,
    Text,
    Image,
    Barcode,
}

impl Kind {
    /// The name reports give the kind.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Page => "page",
            Kind::View => "view",
            Kind::Text => "text",
            Kind::Image => "image",
            Kind::Barcode => "barcode",
        }
    }
}

/// A barcode node's symbol, and how to encode it again when its value names the page or carries
/// a verification signature.
#[derive(Clone, Debug)]
pub struct Barcode {
    pub spec: Spec,
    pub symbol: Symbol,
    /// The value the symbol encodes, page numbers and signature filled in.
    pub value: String,
    /// The value with `{pageNumber}`, `{totalPages}` or `{signature}` still to fill in.
    pub template: Option<Rc<str>>,
    /// What `{signature}` signs (version, key scope, id and digest), with the total number of
    /// pages appended. `None` when the code is stamped unsigned.
    pub signed: Option<Rc<str>>,
}

impl Barcode {
    /// The symbol of the value with the page numbers and signature filled in.
    fn resolve(&mut self, page_number: usize, total_pages: usize) -> bool {
        let Some(template) = &self.template else { return false };
        let signature = self
            .signed
            .as_ref()
            .and_then(|signed| crate::verification::sign(&format!("{signed}|{total_pages}")))
            .unwrap_or_default();
        let value = template
            .replace("{pageNumber}", &page_number.to_string())
            .replace("{totalPages}", &total_pages.to_string())
            .replace("{signature}", &signature);

        match encode(&self.spec, &value) {
            Ok(symbol) => {
                self.symbol = symbol;
                self.value = value;
                true
            }
            Err(_) => false,
        }
    }
}

/// What a barcode's measured size depends on.
fn symbol_extent(symbol: &Symbol) -> (u32, u32, u32, u32, bool) {
    (symbol.columns, symbol.rows, symbol.row_height, symbol.quiet, symbol.linear)
}

/// A page-number template with the page and the total filled in.
fn fill_page_numbers(template: &str, page_number: usize, total_pages: usize) -> String {
    template
        .replace("{pageNumber}", &page_number.to_string())
        .replace("{totalPages}", &total_pages.to_string())
}

/// What filling in the final page numbers did to a page.
#[derive(Default)]
pub(super) struct Renumbered {
    /// A page-number text or numbered code was filled in.
    pub filled: bool,
    /// A numbered node may now take a different size, so the page has to be laid out again.
    pub resized: bool,
}

/// Where layout placed a node, relative to its parent's border box.
#[derive(Clone, Copy, Debug, Default)]
pub struct Frame {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub padding: [f32; 4],
    pub border: [f32; 4],
    /// The resolved margins, `[top, right, bottom, left]`.
    pub margin: [f32; 4],
}

impl Frame {
    pub fn margin_bottom(&self) -> f32 {
        self.margin[BOTTOM]
    }
}

/// Lines broken at one width, with the size they take. The lines are shared with every node
/// that shows them; nothing edits them in place.
struct Broken {
    width: u32,
    indent: u32,
    /// The bands of the floats beside the text the lines go around.
    around: Rc<[Band]>,
    align: TextAlign,
    wrap: TextWrap,
    clamp: Option<LineClamp>,
    lines: Rc<[Line]>,
    natural_width: f32,
    natural_height: f32,
}

/// The text of a node: its spans, shaped on first use, and the lines it breaks into at each width
/// asked for. Shared by the copies pagination makes, so a paragraph is shaped once and broken
/// once per width however many times a page is laid out.
pub struct TextBlock {
    /// The spans until the text is shaped; shaping then takes them, and [`TextBlock::spans`]
    /// reads them from there, so they are kept once.
    unshaped: RefCell<Vec<Span>>,
    shaped: OnceCell<Shaped>,
    broken: RefCell<Vec<Broken>>,
    /// The room its `floatExclusion` takes beside the text, as one band, or none.
    bands: Rc<[Band]>,
    /// A `::first-line` style, and the text shaped in it, made the first time it is needed.
    first_line: Option<(Box<Style>, OnceCell<Rc<Shaped>>)>,
}

/// The spans of a text block, wherever the block keeps them. Shaping the block while this is
/// held copies the spans instead of taking them, so they are then kept twice until the block is
/// dropped; read the spans and let go.
pub enum Spans<'a> {
    Unshaped(Ref<'a, Vec<Span>>),
    Shaped(&'a [Span]),
}

impl std::ops::Deref for Spans<'_> {
    type Target = [Span];

    fn deref(&self) -> &[Span] {
        match self {
            Spans::Unshaped(spans) => spans,
            Spans::Shaped(spans) => spans,
        }
    }
}

impl TextBlock {
    pub fn new(spans: Vec<Span>) -> Rc<TextBlock> {
        Rc::new(Self::with_bands(spans, no_bands()))
    }

    fn with_bands(spans: Vec<Span>, bands: Rc<[Band]>) -> Self {
        Self {
            unshaped: RefCell::new(spans),
            shaped: OnceCell::new(),
            broken: RefCell::new(Vec::new()),
            bands,
            first_line: None,
        }
    }

    /// Whether the text goes round its own `floatExclusion`.
    pub(super) fn has_exclusion(&self) -> bool {
        !self.bands.is_empty()
    }

    /// The lines of the text from glyph `from` on, the first at the top of its box, beside the
    /// floats `around`: the part of a text a page break moved on, broken again first fit.
    pub(super) fn lines_from(
        &self,
        width: f32,
        align: TextAlign,
        from: usize,
        around: &[Band],
    ) -> Vec<Line> {
        self.shaped().lines_after(width, align, around, (from, 0.0))
    }

    /// How many lines, up to `most`, the text from glyph `from` on takes at `width` beside no
    /// float, as [`TextBlock::lines_from`] breaks it.
    pub(super) fn count_lines_from(&self, width: f32, from: usize, most: usize) -> usize {
        self.shaped().count_lines_from(width, from, most)
    }

    /// The text with a `::first-line` style for the line it starts with.
    fn with_first_line(spans: Vec<Span>, bands: Rc<[Band]>, style: Style) -> Self {
        Self {
            first_line: Some((Box::new(style), OnceCell::new())),
            ..Self::with_bands(spans, bands)
        }
    }

    /// The text shaped as its first line shows it, for a text with a `::first-line` style.
    fn first_line_shaped(&self) -> Option<&Rc<Shaped>> {
        let (style, shaped) = self.first_line.as_ref()?;
        Some(shaped.get_or_init(|| {
            let spans = self.spans().iter().map(|span| span.on_first_line(style)).collect();
            Rc::new(Shaped::new(spans))
        }))
    }

    /// The narrowest width the text takes without breaking inside a word.
    pub fn min_content_width(&self) -> f32 {
        self.shaped().min_content_width()
    }

    pub fn shaped(&self) -> &Shaped {
        self.shaped.get_or_init(|| {
            let spans = match self.unshaped.try_borrow_mut() {
                Ok(mut spans) => std::mem::take(&mut *spans),
                // A reader still holds the spans: shape a copy and leave theirs in place.
                Err(_) => self.unshaped.borrow().clone(),
            };

            Shaped::new(spans)
        })
    }

    pub fn spans(&self) -> Spans<'_> {
        match self.shaped.get() {
            Some(shaped) => Spans::Shaped(&shaped.spans),
            None => Spans::Unshaped(self.unshaped.borrow()),
        }
    }

    /// Runs `read` on the lines at this width, beside the floats `around` describes (with
    /// the text's own `floatExclusion`), breaking them the first time.
    #[allow(clippy::too_many_arguments)]
    fn with_broken<T>(
        &self,
        width: f32,
        indent: f32,
        align: TextAlign,
        wrap: TextWrap,
        clamp: Option<LineClamp>,
        around: &Rc<[Band]>,
        read: impl FnOnce(&Broken) -> T,
    ) -> T {
        let key = width.to_bits();
        let indent_key = indent.to_bits();
        let mut broken = self.broken.borrow_mut();
        let found = broken.iter().position(|entry| {
            entry.width == key
                && entry.indent == indent_key
                && entry.align == align
                && entry.wrap == wrap
                && entry.clamp == clamp
                && (Rc::ptr_eq(&entry.around, around) || *entry.around == **around)
        });

        let index = found.unwrap_or_else(|| {
            let combined;
            let bands: &[Band] = if around.is_empty() {
                &self.bands
            } else {
                combined = super::float::combine(&self.bands, around);
                &combined
            };
            // A text with its own `floatExclusion` is broken first fit, as it always was; the
            // floats of the layout leave `pretty` free to plan around them.
            let wrap_used = if self.bands.is_empty() { wrap } else { TextWrap::Wrap };
            let inset =
                |index: usize, line: &Line| line.inset + if index == 0 { indent } else { 0.0 };
            let mut lines = match self.first_line_shaped() {
                // The first line is broken in its own style, and the rest of the text after it.
                Some(styled) => {
                    let first = styled.lines_wrapped(width, align, wrap_used, bands, indent);
                    match first.first() {
                        Some(line) => {
                            let shaped = self.shaped();
                            let byte = styled
                                .glyphs
                                .get(line.glyphs.end)
                                .map_or(shaped.text.len(), |glyph| glyph.start as usize);
                            let end = shaped
                                .glyphs
                                .partition_point(|glyph| (glyph.start as usize) < byte);
                            let mut lines = vec![Line::first_of(line, styled, end)];
                            lines.extend(shaped.lines_after(
                                width,
                                align,
                                bands,
                                (end, line.y + line.height),
                            ));
                            lines
                        }
                        None => Vec::new(),
                    }
                }
                None => self.shaped().lines_wrapped(width, align, wrap_used, bands, indent),
            };
            if let Some(LineClamp { max, overflow }) = clamp {
                // The ellipsis fits in the room the last line kept had beside a float.
                let last = usize::from(max).saturating_sub(1);
                let limit = lines.get(last).map_or(width, |line| width - inset(last, line));
                lines = self.shaped().clamp(lines, max, overflow, limit);
            }
            let lines: Rc<[Line]> = lines.into();
            let natural_width = lines
                .iter()
                .enumerate()
                .map(|(index, line)| line.width + inset(index, line))
                .fold(0.0, f32::max);
            let natural_height = lines.last().map_or(0.0, |line| line.y + line.height);

            // A shared paragraph can appear in many columns of different widths.
            if broken.len() == 8 {
                broken.remove(0);
            }
            broken.push(Broken {
                width: key,
                indent: indent_key,
                around: Rc::clone(around),
                align,
                wrap,
                clamp,
                lines,
                natural_width,
                natural_height,
            });
            broken.len() - 1
        });

        read(&broken[index])
    }

    /// The lines at this width beside the floats `around` describes, shared with the other
    /// nodes that show them; with a `clamp`, only the lines it keeps.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lines(
        &self,
        width: f32,
        indent: f32,
        align: TextAlign,
        wrap: TextWrap,
        clamp: Option<LineClamp>,
        around: &Rc<[Band]>,
    ) -> Rc<[Line]> {
        self.with_broken(width, indent, align, wrap, clamp, around, |broken| broken.lines.clone())
    }

    /// The widest line and the total height at this width beside the floats `around`
    /// describes, of the lines a `clamp` keeps.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn natural_size(
        &self,
        width: f32,
        indent: f32,
        align: TextAlign,
        wrap: TextWrap,
        clamp: Option<LineClamp>,
        around: &Rc<[Band]>,
    ) -> (f32, f32) {
        self.with_broken(width, indent, align, wrap, clamp, around, |broken| {
            (broken.natural_width, broken.natural_height)
        })
    }

    /// Whether `other` takes exactly the room this text takes at every width (see
    /// [`Shaped::breaks_like`]).
    fn lays_out_like(&self, other: &TextBlock) -> bool {
        self.bands.is_empty()
            && other.bands.is_empty()
            && self.first_line.is_none()
            && other.first_line.is_none()
            && self.shaped().breaks_like(other.shaped())
    }
}

/// The refusal of a `break` that is none of the values it takes.
pub(super) const INVALID_BREAK: &str = "break is true, false or \"page\"";

/// The properties a node of `kind` may carry, or `None` for a kind the format does not have.
pub(crate) fn properties_of(kind: &str) -> Option<&'static [&'static str]> {
    Some(match kind {
        "document" => &[
            "title",
            "author",
            "lang",
            "hyphenationExceptions",
            "created",
            "conformance",
            "verification",
            "associatedFiles",
            "facturX",
            "shrinkToFit",
            "lineMetrics",
            "splitMinHeight",
            "splitFlexMargins",
            "evenColumnShare",
            "pagination",
        ],
        "page" => &["size", "style", "pageReset", "pageGeometry"],
        "field" => &[
            "kind",
            "name",
            "label",
            "value",
            "defaultValue",
            "placeholder",
            "placeholderColor",
            "readOnly",
            "required",
            "style",
            "option",
            "optionLabel",
            "options",
            "selectedIndices",
            "listRows",
            "multiple",
            "tabIndex",
            "appearance",
            "break",
            "resizeGrip",
            "inlineMiddle",
        ],
        "view" => &[
            "fixed",
            "hideOnFirstPage",
            "wrap",
            "break",
            "breakSide",
            "style",
            "keepTogether",
            "tableColumns",
            "sharedColumns",
            "sharedColumn",
            "columnWidth",
            "columnShare",
            "resizeGrip",
            "autoTableColumns",
            "continueText",
            "repeatAtFoot",
            "columns",
            "pageMargin",
            "keepWithNext",
            "role",
            "lang",
            "headerScope",
            "columnSpan",
            "rowSpan",
            "tableHeaderId",
            "headers",
            "level",
            "alt",
            "id",
            "namedStrings",
            "footnoteArea",
            "endnoteArea",
            "runningName",
            "runningContent",
            "runningAlign",
            "pageMask",
        ],
        "text" => &[
            "fixed",
            "hideOnFirstPage",
            "wrap",
            "break",
            "breakSide",
            "style",
            "sharedColumn",
            "columnWidth",
            "columnShare",
            "firstLine",
            "pageNumberText",
            "namedStrings",
            "marginContent",
            "pageTarget",
            "targetStyle",
            "textTarget",
            "leader",
            "footnoteCall",
            "footnoteBlock",
            "endnoteReference",
            "floatExclusion",
            "keepWithNext",
            "keepTogether",
            "role",
            "lang",
            "headerScope",
            "columnSpan",
            "rowSpan",
            "tableHeaderId",
            "headers",
            "level",
            "alt",
            "id",
            "href",
            "resizeGrip",
            "inlineMiddle",
        ],
        "svg" => &[
            "fixed",
            "hideOnFirstPage",
            "wrap",
            "break",
            "breakSide",
            "style",
            "src",
            "keepWithNext",
            "role",
            "alt",
            "id",
            "href",
            "inlineMiddle",
        ],
        "image" => &[
            "fixed",
            "hideOnFirstPage",
            "wrap",
            "break",
            "breakSide",
            "style",
            "src",
            "keepWithNext",
            "role",
            "alt",
            "id",
            "inlineBaseline",
            "inlineMiddle",
            "pixelSize",
            "href",
        ],
        // Built as the nodes it is lowered to (see `Builder::chart`).
        #[cfg(feature = "charts")]
        "chart" => &super::chart::PROPERTIES,
        "barcode" => &[
            "fixed",
            "hideOnFirstPage",
            "wrap",
            "break",
            "breakSide",
            "style",
            "format",
            "value",
            "errorCorrection",
            "columns",
            "keepWithNext",
            "role",
            "alt",
            "id",
        ],
        _ => return None,
    })
}

/// What a node is in the document's logical structure, for tagged PDF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Heading(u8),
    Paragraph,
    List,
    ListItem,
    Label,
    ListBody,
    Table,
    TableHead,
    TableBody,
    Row,
    HeaderCell,
    Cell,
    Figure,
    Caption,
    Section,
    Quote,
    Note,
    Endnote,
    /// Decoration with no meaning of its own: left out of the structure.
    Artifact,
}

impl Role {
    fn parse(name: &str, level: Option<u8>) -> Option<Role> {
        Some(match name {
            "heading" => Role::Heading(level.unwrap_or(1)),
            "paragraph" => Role::Paragraph,
            "list" => Role::List,
            "listItem" => Role::ListItem,
            "label" => Role::Label,
            "listBody" => Role::ListBody,
            "table" => Role::Table,
            "tableHead" => Role::TableHead,
            "tableBody" => Role::TableBody,
            "row" => Role::Row,
            "headerCell" => Role::HeaderCell,
            "cell" => Role::Cell,
            "figure" => Role::Figure,
            "caption" => Role::Caption,
            "section" => Role::Section,
            "quote" => Role::Quote,
            "note" => Role::Note,
            "endnote" => Role::Endnote,
            "artifact" => Role::Artifact,
            _ => return None,
        })
    }
}

/// The roles a node may name.
pub(crate) const ROLES: [&str; 19] = [
    "heading",
    "paragraph",
    "list",
    "listItem",
    "label",
    "listBody",
    "table",
    "tableHead",
    "tableBody",
    "row",
    "headerCell",
    "cell",
    "figure",
    "caption",
    "section",
    "quote",
    "note",
    "endnote",
    "artifact",
];

/// One node of the logical structure, by node id: what the tag tree is built from after the
/// pages are painted, since pagination divides nodes between pages.
pub struct Structure {
    pub kind: Kind,
    pub role: Option<Role>,
    pub alt: Option<String>,
    pub field: bool,
    pub header_scope: Option<TableHeaderScope>,
    pub column_span: Option<NonZeroU32>,
    pub(super) table_cell: Option<Box<super::table_tags::Cell>>,
    pub lang: Option<String>,
    pub children: Vec<u32>,
}

/// The standards a document is written to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Conformance {
    /// A requested archival profile.
    pub archival: Option<Archival>,
    /// Tagged for assistive technology.
    pub accessible: bool,
    pub ua2: bool,
}

pub(super) struct ImageLink {
    pub href: Rc<str>,
    pub label: String,
}

/// Something measured once for a node and shared by the copies pagination makes of it.
pub(super) type Measured<T> = Rc<std::cell::OnceCell<Rc<[T]>>>;

/// The id of a node that only holds an item's place in the rest of a grid cut across pages
/// (see [`Node::is_place_holder`]). No node built from a request has it.
pub const PLACE_HOLDER: u32 = u32::MAX;

#[derive(Clone)]
pub struct Node {
    /// The node's place in the order the request was read, which names it in a layout report.
    /// The parts a page break divides a node into share it.
    pub id: u32,
    pub kind: Kind,
    pub style: Style,
    /// An omitted property is stored as `None`.
    pub fixed: Option<bool>,
    /// A `fixed` node left off the first page it would repeat on: a header from page 2 on.
    pub hide_on_first_page: bool,
    pub wrap: bool,
    pub keep_together: bool,
    /// No page break may fall between this node and the start of the next one in its column.
    pub keep_with_next: bool,
    /// A view written after its parent's content that repeats under the part of it on every page
    /// (`repeatAtFoot`), as a table's footer group does; it is also `fixed`. Only out-of-flow
    /// nodes and other such views may follow it: the builder refuses any other place.
    pub repeat_at_foot: bool,
    /// The node's place in the logical structure, when its request names one.
    pub role: Option<Role>,
    /// The name the request gave the node: the report and the PDF say where it was placed.
    pub anchor: Option<Rc<str>>,
    pub page_break: bool,
    /// Whether a descendant forces a page break, so a node that fits on a page may still be cut.
    pub breaks_inside: bool,
    /// Set on a node that starts a page because of its `break`: its top margin is kept there, as
    /// CSS keeps the margins after a forced break and drops them after an unforced one.
    pub forced_start: bool,
    pub children: VecDeque<Node>,
    /// The children a pass over the remaining content laid out: the first `window_end`. The rest
    /// of a long column starts more than a page below the cut and waits for a later pass.
    pub window_end: usize,
    /// What window planning needs to know about all the children, kept as pagination moves them.
    pub(super) child_scan: ChildScan,
    /// Whether `frame` was set by a layout of this node as it is now. A part left over by a cut
    /// has not been laid out yet.
    pub measured: bool,
    /// Whether this node or a descendant names the page.
    pub numbered: bool,
    pub text: Option<Rc<TextBlock>>,
    /// Text that names the page: `{pageNumber}` and `{totalPages}` are filled in per page.
    pub page_number_text: Option<Rc<str>>,
    pub(super) paged: Option<Rc<super::paged::PagedNode>>,
    pub(super) paged_flags: u16,
    pub picture: Option<Arc<Picture>>,
    pub(super) vector: Option<Rc<super::vector::Vector>>,
    pub(super) image_link: Option<Rc<ImageLink>>,
    pub barcode: Option<Box<Barcode>>,
    pub(super) field: Option<Box<super::fields::Field>>,
    pub(super) table_grid: Option<Rc<super::table_grid::Grid>>,
    pub(super) has_table_grid: bool,
    /// Set on a CSS grid by its layout: the tracks its items were placed on, which the parts a
    /// page cut divides it into keep.
    pub(super) grid_tracks: Option<Rc<super::grid::LaidTracks>>,
    /// Set on a view whose rows share content-sized columns: the width of each, measured once
    /// for every row and shared by the copies pagination makes.
    pub(super) shared_columns: Option<Measured<f32>>,
    /// The shared column a child of such a row sits in.
    pub(super) shared_column: Option<u8>,
    /// The collapsed bottom edge is shared with a repeated row at a page break.
    pub(super) repeat_bottom_rule: bool,
    /// Direct cell text in an auto table with a repeating header.
    pub(super) repeating_table_text: bool,
    pub(super) rtl_print_column: bool,
    pub(super) resize_grip: bool,
    /// The width a child of such a row asks for its column in automatic table layout (its
    /// `columnWidth`), as an HTML cell's stated width: the column's widest, and never less than
    /// its narrowest content.
    pub(super) column_width: Option<f32>,
    /// The part of the table such a child asks for its column instead (its `columnShare`), as an
    /// HTML cell's percentage width: from 0 to 1.
    pub(super) column_share: Option<f32>,
    /// Set on an image with `pixelSize` whose widest is a part of its container: the box around
    /// it may be as narrow as nothing for it, as in a browser.
    pub(super) shrinks_to_fit: bool,
    /// Set on a text, an image or a field with `inlineMiddle`: half the x-height of its parent's font,
    /// which its middle sits above the parent's baseline by in a row aligned on baselines.
    pub(super) inline_middle: Option<f32>,
    /// Set on an item of the part of a flex column that a page break moved on, in a document
    /// with `splitFlexMargins`: the least top it may have in the column, where it was before the
    /// break, less the room the column used above the break. Chromium never pulls an item up
    /// because the item before it lost margins at the break.
    pub(super) flex_floor: Option<f32>,
    /// What was added to the item's top margin to keep it at its `flex_floor`.
    pub(super) flex_lift: f32,
    /// Set on a view whose rows' cells are sized by automatic table layout (its
    /// `autoTableColumns`): the narrowest and widest content of each column, measured once and
    /// shared by the copies pagination makes.
    pub(super) auto_table: Option<Rc<super::table_auto::AutoTable>>,
    /// Whether this node or a descendant is an automatic table, or an image a share of its box
    /// limits: its narrowest content is then measured, as Taffy would take their full width.
    pub(super) measures_least: bool,
    /// Set on a line of text and boxes whose text goes on from the box before it (its
    /// `continueText`; see [`super::adjust`]).
    pub(super) continues_text: bool,
    /// Whether the layout may lay this node out again for a line in it, or for a box in it as wide
    /// as an image that a share of the box limits.
    pub(super) adjusts: bool,
    /// Whether a descendant is an image limited by a share of its box.
    pub(super) holds_limited: bool,
    /// Set by the layout on a text that starts on the line of the item before it.
    pub(super) follows: Option<super::adjust::Follows>,
    /// How far the alignment of a line moves its first item, when a text of the line follows it.
    pub(super) nudge: f32,
    /// Set by the layout on a box as wide as its content: the room around it, which it is no
    /// wider than.
    pub(super) widest: Option<f32>,
    /// Whether the block formatting context this node's content is in holds a float through it:
    /// a child is a float placed in block flow, or a child taking part in the same context holds
    /// one (see [`super::float`]).
    pub(super) holds_float: bool,
    /// How many floats the block formatting context this node's content is in holds through
    /// its children, at most [`super::float::MAXIMUM_FLOATS`] (counted when the tree is built).
    pub(super) floats_held: u16,
    /// Set on a view that is or holds an automatic table: its narrowest content, which a style
    /// without a `minWidth` keeps it from going below, measured once from all its content and
    /// shared by the copies pagination makes, so that each page does not measure it again.
    pub(super) least_width: Option<Rc<OnceCell<f32>>>,
    /// How many shared columns a cell spans, from its `columnSpan`.
    pub(super) span: u8,
    /// Set on a view that lays its content out in columns (its `columns`).
    pub(super) columns: Option<Rc<super::columns::ColumnsView>>,
    /// Whether this node or a descendant is such a view, but for what repeats on every page.
    pub(super) holds_columns: bool,
    /// A block that takes the whole width of the columns it is in (`columnSpan: "all"`).
    pub(super) spans_columns: bool,
    /// A box in the page's margin, as `@page` margin boxes are: laid out on the page's own
    /// geometry and drawn unscaled when the page's content shrinks to fit.
    pub(crate) page_margin: bool,
    pub frame: Frame,
    /// Shared with the text block that broke them and with copies of the node; a node whose
    /// lines change gets a new slice (see [`no_lines`]).
    pub lines: Rc<[Line]>,
    /// Set on the two halves of a text split across pages: their lines are not laid out again.
    pub lines_kept: bool,
    /// Set on the part of a text that a page break moved on from beside floats: the glyph it
    /// starts at. Its lines are broken again from there with the bands it has on its new page,
    /// none when the floats it went round stayed behind.
    pub(super) resume: Option<usize>,
    /// The bands of the floats beside a text in a block formatting context that holds floats,
    /// from the last layout pass, in the coordinates of its content box: its lines go around
    /// them, and the next pass starts from them (see [`super::float::settle`]).
    pub(super) bands: Rc<[Band]>,
    /// Set on a node that starts a block formatting context whose texts' bands still changed
    /// when the layout passes of its page stopped at their cap.
    pub(super) unsettled: bool,
    /// The node's place among its siblings as written, which is the order they are painted in.
    /// Layout may keep them in another order (see [`out_of_flow_first`]).
    pub paint_index: usize,
}

/// No bands: one empty slice per thread, so texts beside no float allocate nothing for them.
pub(super) fn no_bands() -> Rc<[Band]> {
    thread_local! {
        static NONE: Rc<[Band]> = Rc::default();
    }

    NONE.with(Rc::clone)
}

/// The lines of a node that has none: one empty slice per thread, so nodes allocate nothing for it.
pub(super) fn no_lines() -> Rc<[Line]> {
    thread_local! {
        static NONE: Rc<[Line]> = Rc::default();
    }

    NONE.with(Rc::clone)
}

impl Node {
    /// HTML outside markers have an absolute label one gutter wide, inset by
    /// exactly that width. Grow the label box to fit its shaped text, but only
    /// take space from the body if the label would run off the physical page.
    fn fit_list_markers(&mut self, page_gutter: [f32; 4]) {
        for item in &mut self.children {
            if item.role != Some(Role::ListItem) {
                continue;
            }
            let Some(label) = item.children.front_mut() else { continue };
            if label.role != Some(Role::Label) || !label.style.absolute {
                continue;
            }
            let (Some(text), Some(Length::Points(width))) = (&label.text, label.style.width) else {
                continue;
            };
            let Some(side) = [LEFT, RIGHT]
                .into_iter()
                .find(|&side| label.style.inset[side] == Some(Length::Points(-width)))
            else {
                continue;
            };
            let needed = super::text::line_width(&text.shaped().glyphs, false);
            if needed > width {
                label.style.width = Some(Length::Points(needed));
                label.style.inset[side] = Some(Length::Points(-needed));
            }
            if let Length::Points(padding) = &mut self.style.padding[side] {
                // A flush list in Chromium may place the entire marker outside
                // the print area. Its actual position is known only after layout.
                if self.style.chromium_pagination {
                    continue;
                }
                *padding = padding.max(needed - page_gutter[side]);
            }
        }
    }

    pub fn is_fixed(&self) -> bool {
        self.fixed == Some(true)
    }

    /// Whether the node only holds the place, in the rest of a grid cut across pages, of an
    /// item that stayed whole on the page before: it draws nothing and stands for no source.
    pub fn is_place_holder(&self) -> bool {
        self.id == PLACE_HOLDER
    }

    /// How far the first line moves in at this width: a length, or a share of the width.
    pub fn text_indent(&self, width: f32) -> f32 {
        self.follows.map_or_else(|| self.own_indent(width), |follows| follows.indent)
    }

    /// The same, wherever the text starts on its line.
    pub(super) fn own_indent(&self, width: f32) -> f32 {
        match self.style.text_indent {
            Some(Length::Points(points)) => points,
            Some(Length::Fraction(fraction)) if width.is_finite() => fraction * width,
            _ => 0.0,
        }
    }

    pub fn text_align(&self) -> TextAlign {
        self.style.text_align.unwrap_or(TextAlign::Left)
    }

    pub fn text_wrap(&self) -> TextWrap {
        self.style.text_wrap.unwrap_or_default()
    }

    // A single-line print control clips at its final content box, after
    // flex sizing. A normal nowrap paragraph still permits overflow.
    pub(super) fn clips_line(&self) -> bool {
        self.style.chromium_pagination
            && self.style.no_wrap == Some(true)
            && self.style.max_lines == Some(1)
            && self.style.text_overflow == Some(super::style::TextOverflow::Clip)
    }

    /// Invert horizontal translation and scale, including shrink-to-fit and ancestors.
    /// A rotated or skewed line cannot be clipped by a single horizontal interval.
    pub(super) fn local_edges((l, r): (f32, f32), sx: f32, kx: f32, tx: f32) -> Option<(f32, f32)> {
        if kx != 0. || sx == 0. {
            return None;
        }
        let (a, b) = ((l - tx) / sx, (r - tx) / sx);
        Some((a.min(b), a.max(b)))
    }

    /// Controls clip at their own edges. Ordinary nowrap text may overflow its
    /// box, but a browser print job cuts it at the page after shrink-to-fit.
    pub(super) fn line_clip(&self, x: f32, page: Option<(f32, f32)>) -> Option<(f32, f32)> {
        if self.clips_line() {
            let right = x + super::engine::text_width(self);
            Some(page.map_or((x, right), |(l, r)| (x.max(l), right.min(r))))
        } else if self.style.chromium_pagination
            && ((self.style.pixel_metrics
                && !self.is_fixed()
                && self.page_number_text.is_none()
                && page.is_some_and(|(l, r)| {
                    // Layout units and PDF coordinates round independently.
                    // Avoid cutting the edge of a glyph on a flush line.
                    let unit = super::engine::LAYOUT_UNIT;
                    x < l - unit || x + super::engine::text_width(self) > r + unit
                }))
                || self.style.no_wrap == Some(true)
                || self.text.as_ref().is_some_and(|t| t.spans().iter().any(|span| span.no_wrap)))
            && !self.page_margin
            && !self.clips_rows()
        {
            page
        } else {
            None
        }
    }

    /// A fixed-height, non-fragmenting print control with an explicit clip.
    /// Regular maxLines text retains its usual line clamping semantics.
    pub(super) fn clips_rows(&self) -> bool {
        self.style.chromium_pagination
            && !self.wrap
            && self.style.height.is_some()
            && self.style.max_lines.is_some_and(|n| n > 1)
            && self.style.text_overflow == Some(super::style::TextOverflow::Clip)
    }

    /// The lines the node's text keeps, from `maxLines` and `textOverflow`.
    pub fn line_clamp(&self) -> Option<LineClamp> {
        self.style.line_clamp()
    }

    /// Fills in the page numbers of this node and its descendants, and reports whether any
    /// text changed. With `windowed` set, only the children the current pass lays out are
    /// visited; the others are filled in when a later pass reaches them.
    pub fn resolve_page_numbers(
        &mut self,
        page_number: usize,
        total_pages: usize,
        windowed: bool,
    ) -> bool {
        if !self.numbered {
            return false;
        }

        let mut changed = false;

        if let Some(barcode) = self.barcode.as_mut() {
            changed |= barcode.resolve(page_number, total_pages);
        } else if let Some(template) = self.page_number_text.clone() {
            changed |=
                self.set_page_number_text(&fill_page_numbers(&template, page_number, total_pages));
        }

        let end =
            if windowed { self.window_end.min(self.children.len()) } else { self.children.len() };

        for child in self.children.iter_mut().take(end) {
            changed |= child.resolve_page_numbers(page_number, total_pages, windowed);
        }

        // The content a columns view is laid out from again carries the same numbers.
        if let Some(view) = self.columns.as_mut() {
            let view = Rc::make_mut(view);
            let written = view.flow.iter_mut().filter(|flow| flow.numbered).map(Rc::make_mut);
            for flow in written.chain(view.laid.get_mut().iter_mut().map(|laid| &mut laid.flow)) {
                changed |= flow.resolve_page_numbers(page_number, total_pages, false);
            }
        }

        if changed {
            self.measured = false;
        }

        changed
    }

    /// What automatic hyphenation the node's text follows, kept when page numbers fill it in.
    fn hyphenation(&self) -> Option<Rc<Hyphenation>> {
        self.text.as_ref()?.spans().first()?.hyphenation.clone()
    }

    pub(super) fn resolve_targets(
        &mut self,
        pages: &std::collections::HashMap<Rc<str>, String>,
        texts: &std::collections::HashMap<Rc<str>, String>,
    ) -> Result<bool, String> {
        if self.paged_flags & (super::paged::TARGET | super::paged::TARGET_TEXT) == 0 {
            return Ok(false);
        }
        let mut changed = false;
        if let Some(block) = &self.text {
            let spans = block.spans();
            let mut replacement = None;
            for (index, span) in spans.iter().enumerate() {
                let Some(super::paged::GeneratedSpan::Target(target, text, style)) =
                    span.generated.as_deref()
                else {
                    continue;
                };
                let page = pages.get(target).ok_or_else(|| {
                    format!("Page reference has no rendered destination: {target}")
                })?;
                let formatted;
                let value = if *text {
                    texts.get(target).ok_or_else(|| {
                        format!("Generated reference has no target text: {target}")
                    })?
                } else if let Some(style) = style {
                    let number = page.parse().map_err(|_| "Invalid generated page label")?;
                    formatted = style.format(number);
                    &formatted
                } else {
                    page
                };
                if &span.text != value {
                    let spans = replacement.get_or_insert_with(|| spans.to_vec());
                    spans[index].text.clone_from(value);
                }
            }
            if let Some(new_spans) = replacement {
                let replacement =
                    Rc::new(TextBlock::with_bands(new_spans, Rc::clone(&block.bands)));
                drop(spans);
                self.text = Some(replacement);
                changed = true;
            }
        }
        for child in &mut self.children {
            changed |= child.resolve_targets(pages, texts)?;
        }
        Ok(changed)
    }

    /// Shows `text` as the node's page-number text. Returns false, keeping the text with its
    /// shaping and lines, when the node already shows exactly this text.
    pub fn set_page_number_text(&mut self, text: &str) -> bool {
        let new = span(&self.style, text.to_owned(), None, None, None, self.hyphenation());
        let shown =
            self.text.as_ref().is_some_and(|block| *block.spans() == *std::slice::from_ref(&new));

        // The part of a split text holds only some of its lines: it is always filled in anew.
        if shown && !self.lines_kept {
            return false;
        }

        self.text = Some(TextBlock::new(vec![new]));
        self.lines = no_lines();
        self.lines_kept = false;

        true
    }

    /// Fills in the final page numbers of this node and its descendants on a page already laid
    /// out. A text that keeps its frame (it takes exactly the room its old text took, or it is
    /// out of flow with a set width and keeps its height) is only broken into lines again; any
    /// other change is reported as `resized`.
    pub(super) fn renumber(
        &mut self,
        page_number: usize,
        total_pages: usize,
        renumbered: &mut Renumbered,
    ) {
        if !self.numbered {
            return;
        }

        if let Some(barcode) = self.barcode.as_mut() {
            let extent = symbol_extent(&barcode.symbol);

            if barcode.resolve(page_number, total_pages) {
                renumbered.filled = true;
                renumbered.resized |= symbol_extent(&barcode.symbol) != extent;
            }
        } else if let Some(template) = self.page_number_text.clone() {
            let previous = (!self.lines_kept).then(|| self.text.clone()).flatten();

            renumbered.filled = true;

            if self.set_page_number_text(&fill_page_numbers(&template, page_number, total_pages)) {
                let current = self.text.as_ref().expect("a page-number text was just set");

                // The frame stays when the new text takes the room the old one took at every
                // width, or, for a box whose width is set, the same height at that width.
                let keeps_frame = previous.is_some_and(|previous| {
                    let width = super::engine::text_width(self);
                    let height = |text: &TextBlock| {
                        let (align, wrap, clamp) =
                            (self.text_align(), self.text_wrap(), self.line_clamp());

                        let (indent, around) = (self.text_indent(width), &self.bands);
                        text.natural_size(width, indent, align, wrap, clamp, around).1.to_bits()
                    };

                    previous.lays_out_like(current)
                        || (super::engine::out_of_flow_with_set_width(self)
                            && height(&previous) == height(current))
                });

                if self.kind == Kind::Text && keeps_frame {
                    super::engine::break_lines(self);
                } else {
                    renumbered.resized = true;
                }
            }
        }

        for child in &mut self.children {
            child.renumber(page_number, total_pages, renumbered);
        }
    }
}

#[cfg(test)]
impl Node {
    /// The filling-in that replaced every page-number text, changed or not.
    pub(super) fn resolve_page_numbers_reference(
        &mut self,
        page_number: usize,
        total_pages: usize,
    ) -> bool {
        if !self.numbered {
            return false;
        }

        let mut changed = false;

        if let Some(barcode) = self.barcode.as_mut() {
            changed |= barcode.resolve(page_number, total_pages);
        } else if let Some(template) = self.page_number_text.clone() {
            let text = template
                .replace("{pageNumber}", &page_number.to_string())
                .replace("{totalPages}", &total_pages.to_string());

            let hyphenation = self.hyphenation();
            self.text =
                Some(TextBlock::new(vec![span(&self.style, text, None, None, None, hyphenation)]));
            self.lines = no_lines();
            self.lines_kept = false;
            changed = true;
        }

        for child in &mut self.children {
            changed |= child.resolve_page_numbers_reference(page_number, total_pages);
        }

        if let Some(view) = self.columns.as_mut() {
            let view = Rc::make_mut(view);
            let written = view.flow.iter_mut().filter(|flow| flow.numbered).map(Rc::make_mut);
            for flow in written.chain(view.laid.get_mut().iter_mut().map(|laid| &mut laid.flow)) {
                changed |= flow.resolve_page_numbers_reference(page_number, total_pages);
            }
        }

        if changed {
            self.measured = false;
        }

        changed
    }
}

pub struct Document {
    pub title: Option<String>,
    pub author: Option<String>,
    pub lang: Option<String>,
    /// When the document was made, as the request states it; the engine reads no clock.
    pub created: Option<time::OffsetDateTime>,
    pub conformance: Conformance,
    pub has_fields: bool,
    /// Whether any node has a blurred shadow, the only kind the shadow mask budget leaves out.
    pub blurred_shadows: bool,
    pub(super) attachments: Vec<krilla::embed::EmbeddedFile>,
    pub(super) factur_x: Option<super::factur_x::Profile>,
    pub pages: Vec<PageSource>,
    /// The logical structure by node id, built only for a tagged document.
    pub structure: Vec<Option<Structure>>,
}

#[derive(Clone)]
pub struct PageSource {
    pub width: f32,
    pub height: f32,
    pub node: Node,
    /// The document's `shrinkToFit`: content wider than the page is drawn smaller to fit.
    pub shrink_to_fit: bool,
}

fn utf16_length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Why a style object is refused, or `None` when every entry is accepted.
fn style_problem(style: &Map<String, Value>) -> Option<(String, &'static str)> {
    style.iter().find_map(|(key, value)| {
        if !STYLE_KEYS.contains(&key.as_str()) {
            return Some((key.clone(), "unknown style property"));
        }

        if key == "fontFamily" {
            let known = value.as_str().is_some_and(|name| Family::from_name(name).is_some());

            return (!known).then(|| (key.clone(), "unknown font family"));
        }

        if key == "fontFeatureSettings" {
            return feature_settings(value).err().map(|reason| (key.clone(), reason));
        }

        if key == "maxLines" {
            return max_lines(value).err().map(|reason| (key.clone(), reason));
        }

        if key == "backgroundImage" {
            return value
                .as_str()
                .filter(|text| utf16_length(text) <= MAXIMUM_GRADIENT_TEXT)
                .ok_or(GRADIENT_TEXT)
                .and_then(Gradient::parse)
                .err()
                .map(|reason| (key.clone(), reason));
        }

        if key == "boxShadow" {
            return value
                .as_str()
                .filter(|text| utf16_length(text) <= MAXIMUM_SHADOW_TEXT)
                .ok_or(SHADOW_TEXT)
                .and_then(Shadow::parse_list)
                .err()
                .map(|reason| (key.clone(), reason));
        }

        let valid = match value {
            Value::Number(number) => number
                .as_f64()
                .is_some_and(|number| number.is_finite() && number.abs() <= MAXIMUM_NUMBER),
            Value::String(text) => utf16_length(text) <= MAXIMUM_STYLE_TEXT,
            // A grid's tracks are a list of sizes.
            Value::Array(tracks)
                if matches!(key.as_str(), "gridTemplateColumns" | "gridTemplateRows") =>
            {
                if tracks.len() > super::grid::MAXIMUM_TRACKS {
                    return Some((key.clone(), "a grid has at most 256 tracks on each axis"));
                }
                tracks.iter().all(|track| {
                    track.as_str().is_some_and(|text| utf16_length(text) <= MAXIMUM_STYLE_TEXT)
                })
            }
            _ => false,
        };

        (!valid).then(|| (key.clone(), "invalid style value"))
    })
}

fn record(structure: &mut Vec<Option<Structure>>, id: u32, entry: Structure) {
    let index = id as usize;

    if structure.len() <= index {
        structure.resize_with(index + 1, || None);
    }

    structure[index] = Some(entry);
}

/// The standards a `conformance` value names: one name or a list of names.
fn conformance(value: &Value) -> Option<Conformance> {
    let names: Vec<&str> = match value {
        Value::String(name) => vec![name.as_str()],
        Value::Array(names) => names.iter().map(Value::as_str).collect::<Option<_>>()?,
        _ => return None,
    };
    let mut result = Conformance::default();
    for name in names {
        let archival = match name {
            "pdf-a-2b" => Some(Archival::A2_B),
            "pdf-a-3b" => Some(Archival::A3_B),
            "pdf-a-4" => Some(Archival::A4),
            "pdf-a-4f" => Some(Archival::A4F),
            "pdf-ua-1" | "pdf-ua-2" => {
                let ua2 = name == "pdf-ua-2";
                if result.accessible && result.ua2 != ua2 {
                    return None;
                }
                result.accessible = true;
                result.ua2 = ua2;
                None
            }
            _ => return None,
        };
        if let Some(profile) = archival {
            if result.archival.is_some_and(|other| other != profile) {
                return None;
            }
            result.archival = Some(profile);
        }
    }

    if result.accessible
        && let Some(archival) = result.archival
        && result.ua2 != matches!(archival, Archival::A4 | Archival::A4F)
    {
        return None;
    }
    Some(result)
}

/// A key the caller wrote, shortened so an error message stays small.
fn quoted(key: &str) -> String {
    let short: String = key.chars().take(40).collect();

    format!("\"{short}\"")
}

/// Leaves room under a box with `inlineBaseline` for the part of its parent's line below the
/// baseline, which the box's bottom sits on.
fn hang_below_baseline(node: &mut Node, parent: &Style) {
    if let Length::Points(margin) = node.style.margin[BOTTOM] {
        let font = span(parent, String::new(), None, None, None, None);
        let descent = fonts().face(font.face).inline_descent(font.size, font.line_height);
        node.style.margin[BOTTOM] = Length::Points(margin + descent);
    }
}

/// Gives an image with `pixelSize` and no width the size of its file, a CSS pixel (0.75 pt) for
/// each of its pixels. Limits in points keep its proportions, and so does the height of the page,
/// `room`, which an image is never cut by; a limit in percent is left to the layout.
fn take_pixel_size(node: &mut Node, room: f32) {
    const PIXEL: f32 = 0.75;
    let Some(picture) = &node.picture else { return };
    let style = &mut node.style;
    let points = |side: Option<Length>| match side {
        Some(Length::Points(points)) => Some(points),
        _ => None,
    };
    let height = match style.height {
        None | Some(Length::Auto) => None,
        // The layout knows what a height in percent is of.
        Some(Length::Fraction(_)) => return,
        Some(Length::Points(points)) => Some(points),
    };
    let limited = matches!(style.max_width, Some(Length::Fraction(_)));
    if !matches!(style.width, None | Some(Length::Auto)) {
        node.shrinks_to_fit = limited && points(style.width).is_some();
        return;
    }
    // The stated size of a box holds its padding and border.
    let frame = |sides: [usize; 2]| -> f32 {
        if style.content_box {
            return 0.0;
        }
        let edge = |side: usize| {
            points(Some(style.padding[side])).unwrap_or(0.0) + style.border_width[side]
        };
        sides.into_iter().map(edge).sum()
    };
    let (across, down) = (frame([LEFT, RIGHT]), frame([TOP, BOTTOM]));
    let margins: f32 =
        [TOP, BOTTOM].iter().filter_map(|&side| points(Some(style.margin[side]))).sum();
    if picture.width <= 0.0 || picture.height <= 0.0 {
        return;
    }
    let ratio = style.aspect_ratio.unwrap_or(picture.width / picture.height);
    let narrowest = style.min_width.filter(|least| matches!(least, Length::Points(_)));
    let stated_least = narrowest.is_some();

    let mut width = height.map_or(picture.width * PIXEL, |height| (height - down).max(0.0) * ratio);
    if height.is_none() {
        let limit = |limit: Option<Length>, frame: f32| {
            points(limit).map(|points| (points - frame).max(0.0))
        };
        let tallest = (room - margins - down).max(0.0);
        let most = limit(style.max_width, across)
            .unwrap_or(f32::INFINITY)
            .min(limit(style.max_height, down).unwrap_or(f32::INFINITY).min(tallest) * ratio);
        let least = limit(style.min_width, across)
            .unwrap_or(0.0)
            .max(limit(style.min_height, down).unwrap_or(0.0) * ratio);
        width = width.min(most).max(least);
        // Its width is not settled yet: its height follows from the one it gets.
        let open = stated_least || limited;
        // Counted already: each would part the sides from their proportions again.
        for side in [
            &mut style.max_width,
            &mut style.max_height,
            &mut style.min_width,
            &mut style.min_height,
        ] {
            if matches!(side, Some(Length::Points(_))) {
                *side = None;
            }
        }
        let tall = width / ratio;
        if open {
            style.min_width = narrowest;
        } else if width + across > 0.0 && tall + down > 0.0 {
            style.aspect_ratio = Some((width + across) / (tall + down));
        }
    }
    style.width = Some(Length::Points(width + across));
    // An image in a line or a row is no narrower than itself, unless it says how narrow it may be.
    if !stated_least {
        style.flex_shrink = 0.0;
    }
    node.shrinks_to_fit = limited;
}

/// Half the x-height of the font of `parent`, for a node with `inlineMiddle` (see
/// [`Node::inline_middle`]).
fn inline_middle(set: Option<bool>, parent: &Style, item: &Node) -> Option<f32> {
    (set == Some(true)).then(|| {
        let font = span(parent, String::new(), None, None, None, None);
        let face = fonts().face(font.face);
        let half = face.x_height(font.size) / 2.0;
        // Linux monospace centres a textarea one CSS pixel lower in
        // the parent strut. When the control itself sets the line
        // height, keep its natural baseline and the adjacent text.
        if parent.chromium_pagination
            && parent.pixel_metrics
            && (item.clips_rows() || item.field.is_some())
            && let Some(Length::Points(height)) = item.style.height
            && font.line_height.is_some_and(|line| line >= height + 1.5)
            && fonts().family_name(face.family) == "Courier"
        {
            (half - 0.75).max(0.)
        } else {
            half
        }
    })
}

pub(super) fn span(
    style: &Style,
    text: String,
    background: Option<Color>,
    href: Option<&Rc<str>>,
    lang: Option<&Rc<str>>,
    hyphenation: Option<Rc<Hyphenation>>,
) -> Span {
    let family = style.font_family.unwrap_or(Family::HELVETICA);
    let weight = style.font_weight.unwrap_or(400.0);
    let size = style.font_size.unwrap_or(DEFAULT_FONT_SIZE);
    let (face, slanted) = fonts().resolve(family, weight, style.italic.unwrap_or(false));

    Span {
        text,
        generated: None,
        face,
        slanted,
        requested_weight: weight,
        decoration: style.decoration.unwrap_or_default(),
        size,
        color: style.color.unwrap_or(Color::BLACK),
        opacity: style.opacity,
        hidden: style.hidden.unwrap_or(false),
        break_words: style.break_words.unwrap_or(true),
        no_wrap: style.no_wrap.unwrap_or(false),
        word_spacing: style.word_spacing.unwrap_or(0.0),
        baseline_shift: style.baseline_shift.unwrap_or(0.0),
        vertical_align: style.vertical_align,
        align_last: style.text_align_last.flatten(),
        word_break: style.word_break.unwrap_or_default(),
        tab_size: style.tab_size.unwrap_or_default(),
        paragraph_rtl: style.paragraph_rtl,
        letter_spacing: style.letter_spacing.unwrap_or(0.0),
        line_height: style.line_height.and_then(|height| height.points(size)),
        background,
        href: href.cloned(),
        lang: lang.cloned(),
        // A language tag identifies the text but does not install a dictionary
        // in headless Chromium on Linux. Explicit exceptions still opt in.
        hyphens: if style.pixel_metrics
            && style.chromium_pagination
            && hyphenation.as_ref().is_some_and(|h| !h.exceptions.configured)
        {
            Hyphens::Manual
        } else {
            style.hyphens.unwrap_or_default()
        },
        hyphenation,
        features: style.features(),
        pixel_metrics: style.pixel_metrics,
        print_advances: style.chromium_pagination
            && (style.hyphens.is_some()
                || (style.text_align.is_some_and(|align| align != TextAlign::Left)
                    && fonts().family_name(family) == "Times-Roman"
                    && (size * 64. / 0.75).fract() != 0.)),
    }
}

struct InlineStyle<'a> {
    style: &'a Style,
    background: Option<Color>,
    href: Option<&'a Rc<str>>,
    lang: Option<&'a Rc<str>>,
}

/// The kind, properties and children of a node that passed inspection.
type Inspected<'v> = (&'v str, Properties<'v>, &'v Vec<Value>);

struct Builder<'a> {
    limits: &'a Limits,
    in_footnote: bool,
    /// While the content of a `columns` view is read: columns do not nest.
    in_columns: bool,
    /// The nodes with `break: "page"` in the content of the `columns` view being read.
    page_breaks: Vec<u32>,
    /// How many nodes the breaks of the page in columns copied: they count toward the document's
    /// nodes, but take no id of their own.
    copied: usize,
    /// What cutting content into columns may copy besides, once the document is laid out.
    column_copies: Rc<super::columns::Copies>,
    endnotes: Vec<Node>,
    assets: Option<&'a ImageAssets>,
    budget: PixelBudget,
    pictures: HashMap<String, Arc<Picture>>,
    /// The height an image may have on the page being read, less its own margins.
    image_room: f32,
    /// Outside labels may protrude into the page's unprinted side margins.
    page_gutter: [f32; 4],
    vector_allowance: super::vector::Allowance,
    nodes: usize,
    pages: usize,
    /// The JSON Pointer of the node being read: the index in `children` at each level.
    path: Vec<usize>,
    /// Where every node read so far sits in the layout, by node id, when a report will need it.
    paths: Option<NodePaths>,
    /// The logical structure by node id, collected only for a tagged document.
    structure: Option<Vec<Option<Structure>>>,
    ua2: bool,
    /// What a verification code's `{signature}` signs: version, id and digest.
    pub(crate) signed: Option<Rc<str>>,
    /// The ids named so far, which must be unique.
    anchors: std::collections::HashSet<String>,
    fields: super::fields::Roster,
    /// Single-span texts by [`Builder::paragraph_key`].
    paragraphs: HashMap<u64, Rc<TextBlock>>,
    minimum_shared_text_bytes: usize,
    /// The language of the node being read: its own `lang`, or the nearest ancestor's, or the
    /// document's.
    language: Option<Rc<str>>,
    /// The document's `hyphenationExceptions`.
    exceptions: Rc<Exceptions>,
    /// Whether a node read so far has a blurred shadow.
    blurred_shadows: bool,
    /// While the nodes a chart is lowered to are built: the length of the chart's path. They
    /// are named by the chart's pointer, since the request does not have them.
    chart: Option<usize>,
}

const INVALID: &str = "Invalid visual layout";
/// What ends a refusal of a node a chart was lowered to, which the request does not have.
pub(crate) const IN_CHART: &str = "(in the chart drawn here)";
/// The refusal of a chart without alternative text under PDF/UA-2.
#[cfg(feature = "charts")]
pub(crate) const CHART_ALT: &str = "pdf-ua-2 needs alternative text for every chart";

impl<'a> Builder<'a> {
    fn new(limits: &'a Limits, assets: Option<&'a ImageAssets>, with_pointers: bool) -> Self {
        Builder {
            limits,
            in_footnote: false,
            in_columns: false,
            page_breaks: Vec::new(),
            copied: 0,
            column_copies: Rc::default(),
            endnotes: Vec::new(),
            assets,
            budget: PixelBudget::new(limits.maximum_pixels),
            pictures: HashMap::new(),
            image_room: f32::INFINITY,
            page_gutter: [0.0; 4],
            vector_allowance: super::vector::Allowance::default(),
            nodes: 0,
            pages: 0,
            path: Vec::new(),
            paths: with_pointers.then(NodePaths::default),
            structure: None,
            ua2: false,
            anchors: std::collections::HashSet::new(),
            fields: super::fields::Roster::default(),
            paragraphs: HashMap::new(),
            minimum_shared_text_bytes: 24,
            language: None,
            exceptions: Rc::default(),
            blurred_shadows: false,
            chart: None,
            signed: crate::verification::current_identity(),
        }
    }

    /// The key a shared text is filed under: a hash of it, so the cache keeps no second copy of
    /// the text. Two texts can have one hash; [`Builder::text_block`] compares before it shares.
    fn paragraph_key(&self, text: &str) -> u64 {
        self.paragraphs.hasher().hash_one(text)
    }

    /// What automatic hyphenation follows in text of this style, in `lang` or else the language
    /// of the node being read; nothing when the text's hyphens are manual or no language applies.
    fn hyphenation(&self, style: &Style, lang: Option<&Rc<str>>) -> Option<Rc<Hyphenation>> {
        if style.hyphens != Some(Hyphens::Auto) {
            return None;
        }
        let lang = lang.or(self.language.as_ref())?.clone();

        Some(Rc::new(Hyphenation { lang, exceptions: self.exceptions.clone() }))
    }

    fn text_block(&mut self, spans: Vec<Span>) -> Rc<TextBlock> {
        // Repeated pages reuse short labels as well as paragraphs. Keep the cache bounded
        // and leave rich text and page-number substitutions on their existing paths.
        if let [span] = spans.as_slice()
            && (self.minimum_shared_text_bytes..=4096).contains(&span.text.len())
        {
            let key = self.paragraph_key(&span.text);

            if let Some(block) = self.paragraphs.get(&key) {
                // The key is only a hash, so the spans decide: the text itself, and the face,
                // size, line height, color, links and decoration that also affect the result.
                // A text whose hash collides with another's is laid out on its own.
                if *block.spans() == *spans {
                    return block.clone();
                }
            } else if self.paragraphs.len() < 256 {
                let block = TextBlock::new(spans);
                self.paragraphs.insert(key, block.clone());
                return block;
            }
        }
        TextBlock::new(spans)
    }

    fn load_picture(&mut self, source: Option<&Value>) -> Result<Arc<Picture>, String> {
        let key = source.and_then(Value::as_str).filter(|text| text.len() <= 128 * 1024);
        if let Some(picture) = key.and_then(|text| self.pictures.get(text)) {
            return Ok(picture.clone());
        }
        let attached = self.assets.and_then(|assets| assets.get(source?.as_str()?));
        let picture = match attached {
            Some(bytes) => self.budget.admit_shared(bytes.clone()),
            None => decode_base64(source).and_then(|bytes| self.budget.admit(bytes)),
        }?;
        if let Some(key) = key
            && self.pictures.len() < 16
        {
            self.pictures.insert(key.to_owned(), picture.clone());
        }
        Ok(picture)
    }

    /// The JSON Pointer of the node being read; within a chart, the chart's.
    fn pointer(&self) -> String {
        let path = match self.chart {
            Some(length) => &self.path[..length.min(self.path.len())],
            None => &self.path,
        };

        path.iter().map(|index| format!("/children/{index}")).collect()
    }

    /// A refusal that names where in the layout it happened, as a JSON Pointer. A node a chart
    /// was lowered to is named by the chart, and the refusal says it came from the chart.
    fn at(&self, reason: impl AsRef<str>, suffix: &str) -> String {
        match self.chart {
            Some(length) if self.path.len() > length => {
                format!("{INVALID}: {} {IN_CHART} at {}", reason.as_ref(), self.pointer())
            }
            _ => format!("{INVALID}: {} at {}{suffix}", reason.as_ref(), self.pointer()),
        }
    }

    /// Runs `read` with the path pointing at child `index` of the current node.
    fn within<T>(&mut self, index: usize, read: impl FnOnce(&mut Self) -> T) -> T {
        self.path.push(index);

        let result = read(self);

        self.path.pop();

        result
    }

    /// Checks one node object and returns its kind, properties and children.
    fn inspect<'v>(
        &mut self,
        value: &'v Value,
        parent: Option<&str>,
        depth: usize,
    ) -> Result<Inspected<'v>, String> {
        self.nodes += 1;

        if let Some(paths) = &mut self.paths {
            paths.read(&self.path);
        }

        if self.nodes + self.copied > self.limits.maximum_nodes {
            return Err(self.at("node budget exceeded", ""));
        }

        if depth > MAXIMUM_DEPTH {
            return Err(self.at("nesting is too deep", ""));
        }

        let node = value.as_object().ok_or_else(|| self.at("expected a node object", ""))?;
        let kind = field(node, "type")
            .and_then(Value::as_str)
            .ok_or_else(|| self.at("missing node type", "/type"))?;
        let properties = field(node, "properties")
            .and_then(Value::as_object)
            .map(Properties)
            .ok_or_else(|| self.at("missing properties object", "/properties"))?;
        let children = field(node, "children")
            .and_then(Value::as_array)
            .ok_or_else(|| self.at("missing children array", "/children"))?;

        let properties_for_kind =
            properties_of(kind).ok_or_else(|| self.at("unknown node type", "/type"))?;

        if let Some(key) =
            node.keys().find(|key| !["type", "properties", "children"].contains(&key.as_str()))
        {
            return Err(self.at(format!("unknown node key {}", quoted(key)), ""));
        }

        if let Some(key) =
            properties.0.keys().find(|key| !properties_for_kind.contains(&key.as_str()))
        {
            return Err(self.at(format!("unknown property {}", quoted(key)), "/properties"));
        }

        if let Some(style) = properties.get("style") {
            let fields = style
                .as_object()
                .ok_or_else(|| self.at("style must be an object", "/properties/style"))?;

            if let Some((key, reason)) = style_problem(fields) {
                // The key is the caller's text: shortened, and stripped of control characters.
                let key: String =
                    key.chars().filter(|character| !character.is_control()).take(40).collect();
                let suffix =
                    format!("/properties/style/{}", key.replace('~', "~0").replace('/', "~1"));

                return Err(self.at(reason, &suffix));
            }
        }

        for name in [
            "fixed",
            "hideOnFirstPage",
            "wrap",
            "keepTogether",
            "keepWithNext",
            "inlineBaseline",
            "resizeGrip",
            "inlineMiddle",
            "pixelSize",
            "readOnly",
            "required",
            "footnoteArea",
            "footnoteBlock",
            "endnoteReference",
            "endnoteArea",
        ] {
            if properties.get(name).is_some_and(|value| !value.is_boolean()) {
                return Err(self.at("expected a boolean", &format!("/properties/{name}")));
            }
        }

        for name in ["title", "author", "pageNumberText", "alt", "created"] {
            if properties.get(name).is_some_and(|value| !value.is_string()) {
                return Err(self.at("expected a string", &format!("/properties/{name}")));
            }
        }

        if properties.get("alt").and_then(Value::as_str).is_some_and(|alt| utf16_length(alt) > 2000)
        {
            return Err(self.at("alternative text is at most 2000 characters", "/properties/alt"));
        }

        if let Some(id) = properties.get("id") {
            let valid = id.as_str().is_some_and(|id| {
                (1..=64).contains(&id.len())
                    && id
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
            });

            if !valid {
                return Err(
                    self.at("an id is 1 to 64 letters, digits, _ - . or :", "/properties/id")
                );
            }

            if !self.anchors.insert(id.as_str().unwrap_or_default().to_owned()) {
                return Err(self.at("another node has this id", "/properties/id"));
            }
        }

        if let Some(href) = properties.get("href")
            && !href.as_str().is_some_and(valid_href)
        {
            return Err(self.at("expected an HTTP(S) URL or a #destination", "/properties/href"));
        }

        if let Some(role) = properties.get("role")
            && !role.as_str().is_some_and(|role| ROLES.contains(&role))
        {
            return Err(self.at("unknown role", "/properties/role"));
        }

        if let Some(level) = properties.get("level")
            && !level.as_u64().is_some_and(|level| (1..=6).contains(&level))
        {
            return Err(self.at("a heading level is 1 to 6", "/properties/level"));
        }

        if let Some(lang) = properties.get("lang") {
            let valid = lang.as_str().is_some_and(|lang| {
                (2..=35).contains(&lang.len())
                    && lang.split('-').all(|part| {
                        !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric())
                    })
            });

            if !valid {
                return Err(
                    self.at("lang is a language tag such as en or es-MX", "/properties/lang")
                );
            }
        }

        if properties
            .get("created")
            .and_then(Value::as_str)
            .is_some_and(|text| crate::dates::parse(text).is_none())
        {
            return Err(self.at("created is an ISO 8601 date and time", "/properties/created"));
        }

        if let Some(value) = properties.get("verification")
            && let Some((suffix, reason)) = crate::verification::problem(value)
        {
            return Err(self.at(&reason, &format!("/properties/verification{suffix}")));
        }

        if let Some(value) = properties.get("conformance")
            && conformance(value).is_none()
        {
            return Err(self.at(
                "conformance is pdf-a-2b, pdf-a-3b, pdf-a-4, pdf-a-4f, pdf-ua-1, pdf-ua-2 or a compatible list",
                "/properties/conformance",
            ));
        }

        let known_size = properties
            .get("size")
            .is_none_or(|size| size.as_str().and_then(|size| page_size(Some(size))).is_some());

        if !known_size {
            return Err(self.at("unknown page size", "/properties/size"));
        }

        if self.ua2
            && properties.contains_key("id")
            && !matches!(
                properties.get("role").and_then(Value::as_str),
                Some("heading" | "caption")
            )
        {
            return Err(
                self.at("PDF/UA-2 named destinations need a heading or caption", "/properties/id")
            );
        }

        let hierarchy = match parent {
            None if kind != "document" => Some("the root node must be a document"),
            Some("document") if kind != "page" => Some("a document contains only pages"),
            Some(other) if other != "document" && (kind == "document" || kind == "page") => {
                Some("pages belong directly to the document")
            }
            _ => None,
        };

        if let Some(reason) = hierarchy {
            return Err(self.at(reason, ""));
        }

        if kind == "page" {
            self.pages += 1;

            if self.pages > self.limits.maximum_pages {
                return Err(self.at("page budget exceeded", ""));
            }
        }

        if matches!(kind, "image" | "svg")
            && !(children.is_empty() && properties.get("src").is_some_and(Value::is_string))
        {
            return Err(self.at(
                if kind == "svg" {
                    "an svg needs a src and no children"
                } else {
                    "an image needs a src and no children"
                },
                "",
            ));
        }

        if kind == "barcode"
            && !(children.is_empty()
                && properties.get("value").is_some_and(Value::is_string)
                && properties.get("format").is_some_and(Value::is_string))
        {
            return Err(self.at("a barcode needs a format and a value, and no children", ""));
        }

        Ok((kind, properties, children))
    }

    fn node(
        &mut self,
        value: &Value,
        parent: &str,
        parent_style: &Style,
        container: Container,
        depth: usize,
    ) -> Result<Node, String> {
        #[cfg(feature = "charts")]
        if value.get("type").and_then(Value::as_str) == Some("chart") {
            return self.chart(value, parent, parent_style, container, depth);
        }

        let (kind, properties, children) = self.inspect(value, Some(parent), depth)?;
        let id = (self.nodes - 1) as u32;
        let outer_language = properties
            .get("lang")
            .and_then(Value::as_str)
            .map(|lang| self.language.replace(Rc::from(lang)));
        if properties.contains_key("pageTarget")
            || properties.contains_key("textTarget")
            || properties.contains_key("leader")
            || properties.contains_key("footnoteCall")
        {
            return Err(self.at("generated spans must be inside a text node", "/properties"));
        }
        let field = if kind == "field" {
            if !children.is_empty() {
                return Err(self.at("fields must be empty", ""));
            }
            let field = super::fields::Field::parse(properties.0)
                .map_err(|error| self.at(error, "/properties"))?;
            self.fields.register(&field).map_err(|error| self.at(error, "/properties/name"))?;
            Some(Box::new(field))
        } else {
            None
        };
        let table_grid = properties
            .get("tableColumns")
            .map(|columns| super::table_grid::Grid::read(columns, children).map(Rc::new))
            .transpose()
            .map_err(|reason| self.at(reason, "/properties/tableColumns"))?;
        if table_grid.is_some() && properties.get("wrap") != Some(&Value::Bool(false)) {
            return Err(self.at("a table row grid needs wrap: false", "/properties/wrap"));
        }
        let mut style =
            Style::resolve(properties.get("style").and_then(Value::as_object), container)
                .map_err(|reason| self.at(reason, "/properties/style"))?;

        // A shadow whose mask cannot be made is refused, and `check` reports one left out, at the
        // property.
        if let Some(shadow) = style
            .extras
            .as_mut()
            .and_then(Rc::get_mut)
            .and_then(|extras| extras.box_shadow.as_mut())
        {
            shadow.place = format!("{}/properties/style/boxShadow", self.pointer());
            self.blurred_shadows |= shadow.shadows.iter().any(|shadow| !shadow.is_sharp());
        }

        style.inherit(parent_style);

        // Accumulate justified paragraph margins on the same layout grid
        // as line heights, before rounding a baseline to a device pixel.
        if style.pixel_metrics
            && style.chromium_pagination
            && kind == "text"
            && style.text_align == Some(TextAlign::Justify)
        {
            const UNIT: f32 = 0.75 / 64.;
            for side in [TOP, BOTTOM] {
                if let Length::Points(value) = &mut style.margin[side] {
                    *value = (*value / UNIT).trunc() * UNIT;
                }
            }
        }

        if style.display == super::style::Display::Grid
            && children.len() > super::grid::MAXIMUM_ITEMS
        {
            return Err(self.at("a grid holds at most 4096 items", "/children"));
        }

        let flag = |name: &str| properties.get(name).and_then(Value::as_bool);
        if style.pixel_metrics
            && style.chromium_pagination
            && (flag("keepTogether") == Some(true)
                || (properties.contains_key("sharedColumn")
                    && matches!(style.line_height, Some(super::style::LineHeight::Points(_)))))
        {
            // For unbreakable blocks and cells with a fixed line height,
            // accumulate each padding length at layout-unit precision.
            // Intrinsically sized rows keep their measured font metrics.
            const UNIT: f32 = 0.75 / 64.;
            for side in [TOP, BOTTOM] {
                if let Length::Points(padding) = &mut style.padding[side] {
                    *padding = (*padding / UNIT).floor() * UNIT;
                }
            }
        }
        let level = properties.get("level").and_then(Value::as_u64).map(|level| level as u8);
        let role = properties
            .get("role")
            .and_then(Value::as_str)
            .and_then(|name| Role::parse(name, level));

        let header_scope = match properties.get("headerScope") {
            Some(value) if role == Some(Role::HeaderCell) => Some(match value.as_str() {
                Some("row") => TableHeaderScope::Row,
                Some("column") => TableHeaderScope::Column,
                Some("both") => TableHeaderScope::Both,
                _ => {
                    return Err(self
                        .at("headerScope must be row, column or both", "/properties/headerScope"));
                }
            }),
            Some(_) => {
                return Err(
                    self.at("headerScope requires a headerCell node", "/properties/headerScope")
                );
            }
            None => None,
        };
        let cell = matches!(role, Some(Role::HeaderCell | Role::Cell));
        let spans_columns = !cell && properties.get("columnSpan").is_some_and(|span| span == "all");
        let column_span = match properties.get("columnSpan") {
            Some(value) if cell => Some(
                value
                    .as_u64()
                    .filter(|value| (1..=64).contains(value))
                    .and_then(|value| NonZeroU32::new(value as u32))
                    .ok_or_else(|| {
                        self.at(
                            "columnSpan must be an integer from 1 to 64",
                            "/properties/columnSpan",
                        )
                    })?,
            ),
            Some(Value::Number(_)) => {
                return Err(
                    self.at("columnSpan requires a table cell node", "/properties/columnSpan")
                );
            }
            Some(_) if !spans_columns => {
                return Err(self.at(
                    "columnSpan is all, or a table cell's number of columns",
                    "/properties/columnSpan",
                ));
            }
            _ => None,
        };
        let columns = properties
            .get("columns")
            .filter(|_| kind == "view")
            .map(|columns| {
                super::columns::read(columns)
                    .map(|columns| {
                        Rc::new(super::columns::ColumnsView::new(columns, &self.column_copies))
                    })
                    .map_err(|(reason, place)| {
                        self.at(reason, &format!("/properties/columns{place}"))
                    })
            })
            .transpose()?;
        if columns.is_some() && self.in_columns {
            return Err(self.at(
                "columns do not nest: this view is inside another columns view",
                "/properties/columns",
            ));
        }

        let mut table_cell = super::table_tags::Cell::read(properties, role)
            .map_err(|(reason, suffix)| self.at(reason, &format!("/properties{suffix}")))?;

        let repeat_at_foot = match properties.get("repeatAtFoot") {
            None | Some(Value::Bool(false)) => false,
            Some(Value::Bool(true)) => true,
            Some(_) => {
                return Err(self.at("repeatAtFoot is true or false", "/properties/repeatAtFoot"));
            }
        };
        let continues_text = match properties.get("continueText") {
            None => false,
            Some(Value::Bool(continues)) => *continues,
            Some(_) => {
                return Err(self.at("continueText is true or false", "/properties/continueText"));
            }
        };
        let auto_table = match properties.get("autoTableColumns") {
            None | Some(Value::Bool(false)) => None,
            Some(Value::Bool(true)) => Some(Rc::default()),
            Some(_) => {
                return Err(
                    self.at("autoTableColumns is true or false", "/properties/autoTableColumns")
                );
            }
        };
        // A columns view is a block container: its children are laid out in block flow,
        // whatever its display, so it is never a grid or a table.
        if columns.is_some() {
            if style.display == super::style::Display::Grid {
                return Err(self.at(
                    "columns lay their content out in block flow, not in a grid",
                    "/properties/style/display",
                ));
            }
            if table_grid.is_some() || auto_table.is_some() {
                return Err(self.at(
                    "columns lay their content out in block flow, not on table columns",
                    if table_grid.is_some() {
                        "/properties/tableColumns"
                    } else {
                        "/properties/autoTableColumns"
                    },
                ));
            }
            // A flex view's children are block flow in its columns: its floats float there.
            if style.display == super::style::Display::Flex {
                style.display = super::style::Display::Block;
            }
        }

        // A break of the page: inside columns, it ends their row ([`super::columns::split_rows`]).
        let page_break = match properties.get("break") {
            None => false,
            Some(Value::Bool(page_break)) => *page_break,
            Some(value) if value == "page" => {
                if self.in_columns {
                    self.page_breaks.push(id);
                }
                true
            }
            Some(_) => {
                return Err(self.at(INVALID_BREAK, "/properties/break"));
            }
        };

        let mut node = Node {
            id,
            kind: match kind {
                "page" => Kind::Page,
                "text" => Kind::Text,
                "image" | "svg" => Kind::Image,
                "barcode" => Kind::Barcode,
                _ => Kind::View,
            },
            fixed: if repeat_at_foot { Some(true) } else { flag("fixed") },
            hide_on_first_page: flag("hideOnFirstPage").unwrap_or(false),
            // Artwork, barcodes and form fields never split across pages.
            wrap: !matches!(kind, "image" | "svg" | "barcode" | "field")
                && flag("wrap").unwrap_or(true),
            keep_together: flag("keepTogether").unwrap_or(false),
            keep_with_next: flag("keepWithNext").unwrap_or(false),
            repeat_at_foot,
            role,
            anchor: properties.get("id").and_then(Value::as_str).map(Rc::from),
            page_break,
            breaks_inside: false,
            forced_start: false,
            children: VecDeque::new(),
            window_end: 0,
            child_scan: ChildScan::default(),
            measured: false,
            numbered: false,
            text: None,
            page_number_text: None,
            paged: super::paged::PagedNode::read(properties.0)
                .map_err(|reason| self.at(reason, "/properties"))?,
            paged_flags: if flag("footnoteArea").unwrap_or(false) {
                super::paged::FOOTNOTE_AREA
            } else {
                0
            },
            picture: None,
            vector: None,
            image_link: None,
            barcode: None,
            field,
            has_table_grid: table_grid.is_some(),
            grid_tracks: None,
            table_grid,
            shared_columns: match properties.get("sharedColumns") {
                None | Some(Value::Bool(false)) => None,
                Some(Value::Bool(true)) => Some(Rc::default()),
                Some(_) => {
                    return Err(
                        self.at("sharedColumns is true or false", "/properties/sharedColumns")
                    );
                }
            },
            measures_least: auto_table.is_some(),
            continues_text,
            adjusts: continues_text,
            holds_limited: false,
            follows: None,
            nudge: 0.0,
            widest: None,
            flex_floor: None,
            flex_lift: 0.0,
            inline_middle: None,
            shrinks_to_fit: false,
            holds_float: false,
            floats_held: 0,
            least_width: None,
            auto_table,
            span: column_span.map_or(1, |span| span.get().min(255) as u8),
            holds_columns: columns.is_some(),
            columns,
            spans_columns,
            page_margin: flag("pageMargin").unwrap_or(false),
            column_width: properties
                .get("columnWidth")
                .map(|value| {
                    value
                        .as_f64()
                        .filter(|width| *width > 0.0 && *width <= 100_000.0)
                        .map(|width| width as f32)
                        .ok_or_else(|| {
                            self.at(
                                "columnWidth is a width in points above 0 and at most 100000",
                                "/properties/columnWidth",
                            )
                        })
                })
                .transpose()?,
            column_share: properties
                .get("columnShare")
                .map(|value| {
                    value
                        .as_f64()
                        .filter(|share| *share > 0.0 && *share <= 100.0)
                        .map(|share| (share / 100.0) as f32)
                        .ok_or_else(|| {
                            self.at(
                                "columnShare is a percentage above 0 and at most 100",
                                "/properties/columnShare",
                            )
                        })
                })
                .transpose()?,
            repeat_bottom_rule: false,
            repeating_table_text: false,
            rtl_print_column: false,
            resize_grip: flag("resizeGrip").unwrap_or(false),
            shared_column: properties
                .get("sharedColumn")
                .map(|value| {
                    value.as_u64().and_then(|column| u8::try_from(column).ok()).ok_or_else(|| {
                        self.at(
                            "sharedColumn is a column from 0 to 255",
                            "/properties/sharedColumn",
                        )
                    })
                })
                .transpose()?,
            frame: Frame::default(),
            lines: no_lines(),
            lines_kept: false,
            resume: None,
            bands: no_bands(),
            unsettled: false,
            paint_index: 0,
            style,
        };

        if node.paged_flags & super::paged::FOOTNOTE_AREA != 0
            && !(parent == "page" && node.is_fixed() && node.style.absolute && children.is_empty())
        {
            return Err(self.at(
                "the footnote area must be an empty fixed absolute view on a page",
                "/properties/footnoteArea",
            ));
        }
        if let Some(paged) = &node.paged {
            if kind == "page"
                && !paged.validate_geometry(
                    container.width,
                    &node.style.padding,
                    node.style.chromium_pagination,
                )
            {
                return Err(self.at(
                    "pageGeometry needs positive printable dimensions and a constant width outside Chromium pagination",
                    "/properties/pageGeometry",
                ));
            }
            if paged.page_mask.is_some() {
                if parent != "page" || !node.is_fixed() || !node.style.absolute {
                    return Err(self.at(
                        "pageMask needs a fixed absolute page margin",
                        "/properties/pageMask",
                    ));
                }
                node.paged_flags |= super::paged::PAGE_VARIANT;
            }
            if paged.break_right.is_some() {
                node.page_break = true;
                node.paged_flags |= super::paged::BREAK_SIDE;
            }
        }
        if node.kind == Kind::Page {
            let (top, bottom) = page_padding(&node, container.height);
            self.image_room = container.height - top - bottom - IMAGE_SAFETY_HEIGHT;
            self.page_gutter = node.style.padding.map(|length| match length {
                Length::Points(value) => value,
                Length::Fraction(fraction) => fraction * container.width,
                Length::Auto => 0.0,
            });
        }
        let mut note_ids = Vec::new();
        match node.kind {
            Kind::Barcode => {
                let barcode = self.barcode(properties, &node.style)?;

                node.numbered = barcode.template.is_some();
                node.barcode = Some(Box::new(barcode));
            }
            Kind::Image => {
                if kind == "svg" {
                    let Some(source) = properties.get("src").and_then(Value::as_str) else {
                        return Err(self.at("svg requires a src string", "/properties/src"));
                    };
                    let vector = super::vector::Vector::parse(source, &mut self.vector_allowance)
                        .map_err(|reason| self.at(reason, "/properties/src"))?;
                    node.vector = Some(Rc::new(vector));
                } else {
                    node.picture = Some(
                        self.load_picture(properties.get("src"))
                            .map_err(|reason| self.at(reason, "/properties/src"))?,
                    );
                    if flag("pixelSize") == Some(true) {
                        take_pixel_size(&mut node, self.image_room);
                    }
                }
                node.image_link = properties.get("href").and_then(Value::as_str).map(|href| {
                    Rc::new(ImageLink {
                        href: Rc::from(href),
                        label: properties
                            .get("alt")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                    })
                });
                node.inline_middle = inline_middle(flag("inlineMiddle"), parent_style, &node);
                if flag("inlineBaseline") == Some(true) {
                    hang_below_baseline(&mut node, parent_style);
                }
            }
            Kind::Text => {
                node.inline_middle = inline_middle(flag("inlineMiddle"), parent_style, &node);
                // Most texts are one string, one span each, and the spans are kept for as long as
                // the text: room is reserved for the non-empty strings, each exactly one span. The
                // children's count would over-reserve for empty strings and inline images.
                let strings = children
                    .iter()
                    .filter(|child| child.as_str().is_some_and(|text| !text.is_empty()))
                    .count();
                let mut spans = Vec::with_capacity(strings);

                let href = properties.get("href").and_then(Value::as_str).map(Rc::from);
                let local_language = outer_language.as_ref().and(self.language.clone());
                self.spans(
                    children,
                    &InlineStyle {
                        style: &node.style,
                        background: None,
                        href: href.as_ref(),
                        // Distinguish the text node's language from the
                        // document default when selecting a dictionary.
                        lang: local_language.as_ref(),
                    },
                    depth,
                    &mut spans,
                )?;

                // A change of weight splits a line into separately painted runs.
                // Carry layout-unit advances across those boundaries so that a
                // following run starts at the same offset as it does in print.
                if node.style.chromium_pagination
                    && node.style.pixel_metrics
                    && spans
                        .windows(2)
                        .any(|pair| pair[0].requested_weight != pair[1].requested_weight)
                {
                    for span in &mut spans {
                        span.print_advances = true;
                    }
                }

                let template = properties
                    .get("pageNumberText")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty());

                if node.paged.as_ref().is_some_and(|paged| paged.is_margin()) {
                    if template.is_some() || !children.is_empty() || parent != "view" {
                        return Err(self.at(
                            "marginContent requires an empty margin text node",
                            "/properties/marginContent",
                        ));
                    }
                    node.paged_flags |= super::paged::MARGIN;
                }
                if spans.iter().any(|span| {
                    matches!(
                        span.generated.as_deref(),
                        Some(super::paged::GeneratedSpan::Target(..))
                    )
                }) {
                    if template.is_some() {
                        return Err(self.at(
                            "pageNumberText cannot contain pageTarget",
                            "/properties/pageNumberText",
                        ));
                    }
                    for span in &spans {
                        if let Some(super::paged::GeneratedSpan::Target(_, text, _)) =
                            span.generated.as_deref()
                        {
                            node.paged_flags |= if *text {
                                super::paged::TARGET_TEXT
                            } else {
                                super::paged::TARGET
                            };
                        }
                    }
                }
                note_ids.extend(spans.iter().filter_map(|span| match span.generated.as_deref() {
                    Some(super::paged::GeneratedSpan::Footnote(note, _)) => Some(note.id),
                    _ => None,
                }));
                if spans.iter().any(|span| {
                    matches!(
                        span.generated.as_deref(),
                        Some(super::paged::GeneratedSpan::Endnote(_))
                    )
                }) {
                    if template.is_some() {
                        return Err(self.at(
                            "pageNumberText cannot contain an endnote",
                            "/properties/pageNumberText",
                        ));
                    }
                    node.paged_flags |= super::paged::ENDNOTE;
                }
                if !note_ids.is_empty() {
                    if template.is_some() {
                        return Err(self.at(
                            "pageNumberText cannot contain a footnote",
                            "/properties/pageNumberText",
                        ));
                    }
                    node.paged_flags |= super::paged::FOOTNOTE;
                }
                node.page_number_text = template.map(Rc::from);
                node.numbered = node.page_number_text.is_some();
                let float = properties
                    .get("floatExclusion")
                    .map(|value| {
                        let valid = |number: Option<f64>| {
                            number.filter(|n| *n > 0.0 && *n <= 2_000.0).map(|n| n as f32)
                        };
                        let fields = value.as_object().filter(|fields| fields.len() == 3);
                        fields
                            .and_then(|fields| {
                                let left = match fields.get("side")?.as_str()? {
                                    "left" => true,
                                    "right" => false,
                                    _ => return None,
                                };
                                let width = valid(fields.get("width")?.as_f64())?;
                                let height = valid(fields.get("height")?.as_f64())?;
                                let (left, right) = if left { (width, 0.0) } else { (0.0, width) };
                                Some(Band { top: 0.0, bottom: height, left, right })
                            })
                            .ok_or_else(|| {
                                self.at(
                                    "invalid text float exclusion",
                                    "/properties/floatExclusion",
                                )
                            })
                    })
                    .transpose()?;
                let first_line = properties
                    .get("firstLine")
                    .map(|value| {
                        let container = Container { width: 0.0, height: 0.0 };
                        value
                            .as_object()
                            .ok_or_else(|| "firstLine must be a style object".to_owned())
                            .and_then(|style| Style::resolve(Some(style), container))
                            .map_err(|reason| self.at(reason, "/properties/firstLine"))
                    })
                    .transpose()?;
                // The paragraph base level belongs to the block, even if it starts
                // with an inline box whose own direction differs.
                if let Some(first) = spans.first_mut() {
                    first.paragraph_rtl = node.style.paragraph_rtl;
                }
                node.text = Some(if let Some(float) = float {
                    if node.numbered {
                        return Err(self.at(
                            "a page-number text node cannot wrap around a float",
                            "/properties/floatExclusion",
                        ));
                    }
                    Rc::new(match first_line {
                        Some(style) => TextBlock::with_first_line(spans, Rc::new([float]), style),
                        None => TextBlock::with_bands(spans, Rc::new([float])),
                    })
                } else if let Some(style) = first_line {
                    Rc::new(TextBlock::with_first_line(spans, no_bands(), style))
                } else {
                    self.text_block(spans)
                });
            }
            Kind::Page | Kind::View => {
                if node.field.is_some() {
                    node.inline_middle = inline_middle(flag("inlineMiddle"), parent_style, &node);
                }
                // Each child is one node: room for exactly those, kept as long as the tree.
                node.children.reserve_exact(children.len());
                let mut has_items = false;
                let outer_columns = self.in_columns;
                self.in_columns |= node.columns.is_some();
                // Joined rows are held by a view no table without them has: it is no level of its
                // own, so a table nests as deep with them. Its rows and cells count, which bounds
                // how many such views nest.
                let depth = if node.table_grid.is_some() { depth } else { depth + 1 };
                for (index, child) in children.iter().enumerate() {
                    let style = &node.style;
                    let mut child = self.within(index, |builder| {
                        if child.is_string() {
                            return Err(builder.at("text must be inside a text node", ""));
                        }

                        builder.node(child, kind, style, container, depth)
                    })?;

                    if child.paged.as_ref().is_some_and(|paged| paged.is_margin())
                        && !(node.is_fixed() && node.style.absolute && children.len() == 1)
                    {
                        return Err(self.at(
                            "marginContent must be in a fixed absolute margin box",
                            "/children",
                        ));
                    }
                    node.paged_flags |= child.paged_flags & !super::paged::FOOTNOTE_AREA;
                    node.has_table_grid |= child.has_table_grid;
                    node.holds_columns |= child.holds_columns && !child.is_fixed();
                    node.measures_least |= child.measures_least || child.shrinks_to_fit;
                    node.adjusts |= super::adjust::asks(&child, &node);
                    node.holds_limited |= child.holds_limited || child.shrinks_to_fit;
                    // A float never splits across pages, as a `wrap: false` box does not.
                    if super::float::is_placed(&child.style, node.style.display) {
                        child.wrap = false;
                    }
                    node.holds_float |= super::float::holds(&child, node.style.display);
                    node.floats_held = node
                        .floats_held
                        .saturating_add(super::float::held(&child, node.style.display));
                    has_items |= child.role == Some(Role::ListItem);
                    node.children.push_back(child);
                }
                self.in_columns = outer_columns;
                // With an explicit line height, paint precision is independent of
                // line spacing. Keep normal leading tied to the measured font so
                // PDF readers group adjacent rows consistently.
                if node.style.chromium_pagination
                    && node.style.line_height.is_some()
                    && node.auto_table.is_some()
                    && node.children.front().is_some_and(Node::is_fixed)
                {
                    for row in &mut node.children {
                        for cell in &mut row.children {
                            for child in &mut cell.children {
                                child.repeating_table_text = child.text.is_some();
                            }
                        }
                    }
                }
                // CSS display:list-item does not require a semantic list parent.
                if has_items {
                    node.fit_list_markers(self.page_gutter);
                }
                if usize::from(node.floats_held) > super::float::MAXIMUM_FLOATS {
                    return Err(self.at(
                        format!(
                            "a block formatting context holds at most {} floats",
                            super::float::MAXIMUM_FLOATS
                        ),
                        "/children",
                    ));
                }

                if flag("endnoteArea").unwrap_or(false) {
                    if !children.is_empty() || node.is_fixed() || node.style.absolute {
                        return Err(self.at(
                            "endnoteArea needs an empty in-flow view",
                            "/properties/endnoteArea",
                        ));
                    }
                    node.children.extend(self.endnotes.drain(..));
                    super::float::recount(&mut node);
                    node.paged_flags |= super::paged::ENDNOTE;
                }
                if let Some(paged) = node.paged.as_mut().and_then(Rc::get_mut) {
                    if paged.running_margin.is_some() {
                        if !node.style.absolute
                            || !node.fixed.unwrap_or(false)
                            || !children.is_empty()
                            || paged.running_name.is_some()
                        {
                            return Err(self.at(
                                "runningContent needs an empty fixed absolute margin box",
                                "/properties/runningContent",
                            ));
                        }
                        node.paged_flags |= super::paged::RUNNING;
                    }
                    if paged.running_name.is_some() {
                        let Some(block) = node.children.pop_front() else {
                            return Err(self.at("runningName needs one artwork node", "/children"));
                        };
                        if !node.children.is_empty()
                            || node.style.absolute
                            || node.fixed.unwrap_or(false)
                            || block.paged_flags != 0
                        {
                            return Err(self.at(
                                "runningName needs in-flow placement and ordinary artwork",
                                "/properties/runningName",
                            ));
                        }
                        paged.running_block = Some(Rc::new(block));
                        node.paged_flags |= super::paged::RUNNING;
                    }
                }

                if node.measures_least {
                    node.least_width = Some(Rc::default());
                }
                // Rows that repeat at the foot follow all the content of their parent that
                // flows, as a table's footer follows its body.
                if let Some(first) = node.children.iter().position(|child| child.repeat_at_foot)
                    && node
                        .children
                        .iter()
                        .skip(first)
                        .any(|child| !child.repeat_at_foot && !child.style.absolute)
                {
                    return Err(self.at(
                        "repeatAtFoot must follow its parent's content",
                        &format!("/children/{first}/properties/repeatAtFoot"),
                    ));
                }
                out_of_flow_first(&mut node.children);
                node.child_scan = ChildScan::of(&node.children, &node.style);
                if node.table_grid.is_some()
                    && node.children.iter().any(|row| {
                        row.style.absolute
                            || row.is_fixed()
                            || row
                                .children
                                .iter()
                                .any(|cell| cell.style.absolute || cell.is_fixed())
                    })
                {
                    return Err(self.at("table rows and cells must be in flow", "/children"));
                }
                node.breaks_inside = node.table_grid.is_none()
                    && node.children.iter().any(|child| {
                        (child.page_break && !child.is_fixed()) || child.breaks_inside
                    });

                if let Some(structure) = self.structure.as_mut() {
                    let mut children: Vec<&Node> = node.children.iter().collect();

                    children.sort_by_key(|child| child.paint_index);

                    let entry = Structure {
                        kind: node.kind,
                        role,
                        alt: properties.get("alt").and_then(Value::as_str).map(str::to_owned),
                        field: node.field.is_some(),
                        header_scope,
                        column_span,
                        table_cell: table_cell.take(),
                        lang: properties.get("lang").and_then(Value::as_str).map(str::to_owned),
                        children: children.iter().map(|child| child.id).collect(),
                    };

                    record(structure, id, entry);
                }

                node.numbered = node.children.iter().any(|child| child.numbered);
                node.window_end = node.children.len();
                // A block that spans the columns, or a break of the page, divides them into rows.
                if node.columns.is_some() {
                    let page_breaks = std::mem::take(&mut self.page_breaks);
                    let room = self.limits.maximum_nodes.saturating_sub(self.nodes + self.copied);
                    // The rows a break of the page repeats are nodes as any other.
                    self.copied += super::columns::split_rows(&mut node, &page_breaks, room)
                        .ok_or_else(|| self.at("node budget exceeded", ""))?;
                }
            }
        }

        if node.paged_flags & super::paged::FOOTNOTE != 0
            && (node.is_fixed() || node.style.absolute)
        {
            return Err(self.at("footnotes need in-flow citations", "/properties"));
        }
        if self.ua2
            && role != Some(Role::Artifact)
            && (node.kind == Kind::Image || role == Some(Role::Figure))
            && properties.get("alt").and_then(Value::as_str).is_none_or(|alt| alt.trim().is_empty())
        {
            return Err(self.at(
                "pdf-ua-2 needs alternative text for every image and figure",
                "/properties/alt",
            ));
        }
        if let Some(structure) = self.structure.as_mut()
            && matches!(node.kind, Kind::Text | Kind::Image | Kind::Barcode)
        {
            let entry = Structure {
                kind: node.kind,
                role,
                alt: properties.get("alt").and_then(Value::as_str).map(str::to_owned),
                field: false,
                header_scope,
                column_span,
                table_cell,
                lang: properties.get("lang").and_then(Value::as_str).map(str::to_owned),
                children: note_ids,
            };

            record(structure, id, entry);
        }
        if let Some(outer) = outer_language {
            self.language = outer;
        }

        Ok(node)
    }

    /// A chart node: lowered to a view of an svg plot and text labels, measured in the face its
    /// labels are set in, then built as those nodes. Refusals and pointers inside it name the
    /// chart.
    #[cfg(feature = "charts")]
    fn chart(
        &mut self,
        value: &Value,
        parent: &str,
        parent_style: &Style,
        container: Container,
        depth: usize,
    ) -> Result<Node, String> {
        let refused = |builder: &Self, refusal: super::chart::Refusal| {
            builder.at(refusal.reason, &refusal.suffix)
        };
        let properties =
            super::chart::properties(value).map_err(|refusal| refused(self, refusal))?;
        let mut style =
            Style::resolve(properties.get("style").and_then(Value::as_object), container)
                .map_err(|reason| self.at(reason, "/properties/style"))?;

        style.inherit(parent_style);

        let (face, _) = fonts().resolve(
            style.font_family.unwrap_or(Family::HELVETICA),
            style.font_weight.unwrap_or(400.0),
            style.italic.unwrap_or(false),
        );

        if self.ua2
            && properties.get("alt").and_then(Value::as_str).is_none_or(|alt| alt.trim().is_empty())
        {
            return Err(self.at(CHART_ALT, "/properties/alt"));
        }

        let figure =
            super::chart::lower_in(properties, face).map_err(|refusal| refused(self, refusal))?;
        let first = self.nodes as u32;
        let outer = self.chart.replace(self.path.len());
        let node = self.node(&figure, parent, parent_style, container, depth);

        self.chart = outer;

        let node = node?;
        let last = (self.nodes as u32).saturating_sub(1);
        // The data table is built last, so its nodes end the chart's range.
        let table = node
            .children
            .iter()
            .find(|child| child.role == Some(Role::Table))
            .map_or(last + 1, |table| table.id);

        if let Some(paths) = &mut self.paths {
            paths.charts.push((first, last, table));
        }

        Ok(node)
    }

    /// Reads and encodes a barcode node's properties.
    fn barcode(&self, properties: Properties, style: &Style) -> Result<Barcode, String> {
        let format = properties
            .get("format")
            .and_then(Value::as_str)
            .and_then(Format::from_name)
            .ok_or_else(|| {
            self.at("format is qr, pdf417, datamatrix or code128", "/properties/format")
        })?;
        let value = properties.get("value").and_then(Value::as_str).unwrap_or_default();

        if value.is_empty() || utf16_length(value) > 4000 {
            return Err(self.at("a barcode value is 1 to 4000 characters", "/properties/value"));
        }

        let level = match (format, properties.get("errorCorrection")) {
            (_, None) => None,
            (Format::Qr, Some(level)) => Some(match level.as_str() {
                Some("L") => 0,
                Some("M") => 1,
                Some("Q") => 2,
                Some("H") => 3,
                _ => None.ok_or_else(|| {
                    self.at("QR error correction is L, M, Q or H", "/properties/errorCorrection")
                })?,
            }),
            (Format::Pdf417, Some(level)) => {
                Some(level.as_u64().filter(|level| *level <= 8).ok_or_else(|| {
                    self.at("PDF417 error correction is 0 to 8", "/properties/errorCorrection")
                })? as u8)
            }
            (_, Some(_)) => {
                return Err(self.at(
                    "only QR and PDF417 take an error correction level",
                    "/properties/errorCorrection",
                ));
            }
        };
        let columns = properties
            .get("columns")
            .map(|columns| {
                columns
                    .as_u64()
                    .filter(|columns| (1..=30).contains(columns))
                    .map(|columns| columns as u8)
                    .ok_or_else(|| self.at("PDF417 columns are 1 to 30", "/properties/columns"))
            })
            .transpose()?;
        // A PDF417 symbol takes the shape of its box when both sides are given in points.
        let aspect = match (style.width, style.height) {
            (Some(Length::Points(width)), Some(Length::Points(height))) if height > 0.0 => {
                width / height
            }
            _ => 3.0,
        };
        let spec = Spec { format, level, columns, aspect };
        let numbered =
            ["{pageNumber}", "{totalPages}", "{signature}"].iter().any(|key| value.contains(key));
        // Until the page is known, the widest plausible page numbers stand in.
        let sample = value
            .replace("{pageNumber}", "9999")
            .replace("{totalPages}", "9999")
            .replace("{signature}", &"A".repeat(86));
        let symbol = encode(&spec, if numbered { &sample } else { value })
            .map_err(|reason| self.at(reason, "/properties/value"))?;
        // A `{signature}` signs the document's verification identity, set by the stamp.
        let signed = value.contains("{signature}").then(|| self.signed.clone()).flatten();

        Ok(Barcode {
            spec,
            symbol,
            value: value.to_owned(),
            template: numbered.then(|| Rc::from(value)),
            signed,
        })
    }

    /// Flattens the children of a text node: strings become spans, nested text keeps its own
    /// appearance. Inline images are validated against the pixel budget.
    fn spans(
        &mut self,
        children: &[Value],
        style: &InlineStyle<'_>,
        depth: usize,
        spans: &mut Vec<Span>,
    ) -> Result<(), String> {
        for (index, child) in children.iter().enumerate() {
            self.within(index, |builder| builder.span_child(child, style, depth, spans))?;
        }

        Ok(())
    }

    fn span_child(
        &mut self,
        child: &Value,
        style: &InlineStyle<'_>,
        depth: usize,
        spans: &mut Vec<Span>,
    ) -> Result<(), String> {
        if let Some(text) = child.as_str() {
            if utf16_length(text) > MAXIMUM_TEXT {
                return Err(self.at("text is too long", ""));
            }

            if !text.is_empty() {
                spans.push(span(
                    style.style,
                    text.to_owned(),
                    style.background,
                    style.href,
                    style.lang,
                    self.hyphenation(style.style, style.lang),
                ));
            }

            return Ok(());
        }

        let container = Container { width: 0.0, height: 0.0 };
        let (kind, properties, nested) = self.inspect(child, Some("text"), depth + 1)?;
        // A break does nothing in a line of text, but is read as on a node of its own.
        if properties.get("break").is_some_and(|value| !value.is_boolean() && value != "page") {
            return Err(self.at(INVALID_BREAK, "/properties/break"));
        }
        if properties.contains_key("namedStrings") || properties.contains_key("marginContent") {
            return Err(
                self.at("inline text cannot set named strings or margin content", "/properties")
            );
        }
        let mut nested_style =
            Style::resolve(properties.get("style").and_then(Value::as_object), container)
                .map_err(|reason| self.at(reason, "/properties/style"))?;

        nested_style.inherit(style.style);
        if let Some(around) = style.style.baseline_shift {
            nested_style.baseline_shift = Some(around + nested_style.baseline_shift.unwrap_or(0.0));
        }

        match kind {
            "image" => {
                self.load_picture(properties.get("src"))
                    .map_err(|reason| self.at(reason, "/properties/src"))?;
            }
            "text" => {
                let local_href = properties.get("href").and_then(Value::as_str).map(Rc::from);
                let local_lang = properties.get("lang").and_then(Value::as_str).map(Rc::from);
                if let Some(pattern) = properties.get("leader") {
                    let pattern = pattern
                        .as_str()
                        .filter(|text| {
                            text.len() == 1
                                && text
                                    .bytes()
                                    .all(|byte| byte.is_ascii() && !byte.is_ascii_control())
                        })
                        .ok_or_else(|| {
                            self.at(
                                "a leader needs one printable ASCII character",
                                "/properties/leader",
                            )
                        })?;
                    if !nested.is_empty() {
                        return Err(self.at("leader text must have no children", "/children"));
                    }
                    let mut glyph = span(
                        &nested_style,
                        pattern.to_owned(),
                        nested_style.background.or(style.background),
                        local_href.as_ref().or(style.href),
                        local_lang.as_ref().or(style.lang),
                        self.hyphenation(&nested_style, local_lang.as_ref().or(style.lang)),
                    );
                    glyph.generated = Some(Rc::new(super::paged::GeneratedSpan::Leader));
                    spans.push(glyph);
                    return Ok(());
                }
                if let Some(call) = properties.get("footnoteCall") {
                    let endnote = properties
                        .get("endnoteReference")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let call = call
                        .as_str()
                        .filter(|text| !text.trim().is_empty() && text.len() <= 256)
                        .ok_or_else(|| {
                            self.at("invalid footnote call", "/properties/footnoteCall")
                        })?;
                    let [body] = nested.as_slice() else {
                        return Err(self
                            .at("a footnote call needs exactly one body text node", "/children"));
                    };
                    if body["type"] != "text" || self.in_footnote {
                        return Err(self
                            .at("expected a text footnote without nested footnotes", "/children"));
                    }
                    self.in_footnote = true;
                    let note = self.within(0, |builder| {
                        builder.node(body, "view", &nested_style, container, depth + 2)
                    });
                    self.in_footnote = false;
                    let mut note = note?;
                    if note.paged_flags != 0
                        || note.numbered
                        || note.is_fixed()
                        || note.style.absolute
                    {
                        return Err(self.at("footnote body needs ordinary text", "/children"));
                    }
                    if let Some(text) = &note.text {
                        let mut spans = text.spans().to_vec();
                        if let Some(marker) =
                            spans.iter_mut().find(|span| !span.text.trim().is_empty())
                        {
                            marker.generated = Some(Rc::new(
                                super::paged::GeneratedSpan::FootnoteBack(note.id, endnote),
                            ));
                            note.text = Some(TextBlock::new(spans));
                        }
                    }
                    note.role = Some(if endnote { Role::Endnote } else { Role::Note });
                    if let Some(entry) = self
                        .structure
                        .as_mut()
                        .and_then(|structure| structure.get_mut(note.id as usize))
                        .and_then(Option::as_mut)
                    {
                        entry.role = note.role;
                    }
                    note.paged_flags |=
                        if endnote { super::paged::ENDNOTE } else { super::paged::FOOTNOTE };

                    let mut marker = span(
                        &nested_style,
                        call.to_owned(),
                        nested_style.background.or(style.background),
                        local_href.as_ref().or(style.href),
                        local_lang.as_ref().or(style.lang),
                        self.hyphenation(&nested_style, local_lang.as_ref().or(style.lang)),
                    );
                    let generated = if endnote {
                        let id = note.id;
                        self.endnotes.push(note);
                        super::paged::GeneratedSpan::Endnote(id)
                    } else {
                        super::paged::GeneratedSpan::Footnote(
                            Rc::new(note),
                            properties.get("footnoteBlock") == Some(&Value::Bool(true)),
                        )
                    };
                    marker.generated = Some(Rc::new(generated));
                    spans.push(marker);
                    return Ok(());
                }
                if let Some(target) =
                    properties.get("pageTarget").or_else(|| properties.get("textTarget"))
                {
                    let text = properties.contains_key("textTarget");
                    let target_style = properties
                        .get("targetStyle")
                        .map(|value| {
                            value.as_str().and_then(super::paged::CounterStyle::read).ok_or_else(
                                || self.at("invalid targetStyle", "/properties/targetStyle"),
                            )
                        })
                        .transpose()?;

                    let target = target
                        .as_str()
                        .filter(|id| {
                            (1..=64).contains(&id.len())
                                && id.bytes().all(|byte| {
                                    byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte)
                                })
                        })
                        .ok_or_else(|| self.at("invalid pageTarget", "/properties/pageTarget"))?;
                    if !nested.is_empty() {
                        return Err(self.at("pageTarget text must have no children", "/children"));
                    }
                    let mut reference = span(
                        &nested_style,
                        "1".into(),
                        nested_style.background.or(style.background),
                        local_href.as_ref().or(style.href),
                        local_lang.as_ref().or(style.lang),
                        self.hyphenation(&nested_style, local_lang.as_ref().or(style.lang)),
                    );
                    reference.generated = Some(Rc::new(super::paged::GeneratedSpan::Target(
                        Rc::from(target),
                        text,
                        target_style,
                    )));
                    spans.push(reference);
                    return Ok(());
                }
                self.spans(
                    nested,
                    &InlineStyle {
                        style: &nested_style,
                        background: nested_style.background.or(style.background),
                        href: local_href.as_ref().or(style.href),
                        lang: local_lang.as_ref().or(style.lang),
                    },
                    depth + 1,
                    spans,
                )?;
            }
            _ => return Err(self.at("text contains only strings, text and images", "")),
        }

        Ok(())
    }
}

fn valid_href(href: &str) -> bool {
    if let Some(id) = href.strip_prefix('#') {
        return (1..=64).contains(&id.len())
            && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte));
    }

    href.len() <= 2048
        && href.bytes().all(|byte| byte.is_ascii_graphic())
        && ["https://", "http://"]
            .iter()
            .any(|prefix| href.strip_prefix(prefix).is_some_and(|rest| !rest.is_empty()))
}

/// Moves the children that are both `fixed` and absolutely positioned to the front, keeping each
/// group in its written order, and records the written order for painting.
///
/// Such children take no part in the flow: they repeat on every page and never push or size a
/// sibling, so where they sit in the list changes no layout. Cut planning reads their written
/// place from `paint_index` wherever the order matters to it. At the front they stay out of the
/// way of windowed pagination, which lays out a prefix of the children and must include every
/// repeated one: a page-number footer written last would otherwise pull the whole column into
/// every pass.
fn out_of_flow_first(children: &mut VecDeque<Node>) {
    for (index, child) in children.iter_mut().enumerate() {
        child.paint_index = index;
    }

    children.make_contiguous().sort_by_key(|child| !(child.is_fixed() && child.style.absolute));
}

/// Validates the request's layout and builds the typed tree, one source page per page node.
#[cfg(test)]
pub fn build(
    layout: Option<&Value>,
    limits: &Limits,
    assets: Option<&ImageAssets>,
) -> Result<Document, String> {
    build_with(layout.map(Cow::Borrowed), limits, false, assets).map(|(document, _)| document)
}

/// Builds the tree as [`build`] does and also returns where each node sits in the layout.
pub fn build_with_pointers(
    layout: Option<&Value>,
    limits: &Limits,
) -> Result<(Document, NodePaths), String> {
    build_with(layout.map(Cow::Borrowed), limits, true, None)
}

pub(super) fn build_with(
    layout: Option<Cow<'_, Value>>,
    limits: &Limits,
    with_pointers: bool,
    assets: Option<&ImageAssets>,
) -> Result<(Document, NodePaths), String> {
    let mut builder = Builder::new(limits, assets, with_pointers);
    let root = layout.ok_or_else(|| format!("{INVALID}: the request has no layout"))?;
    // Tables become views first; everything after reads them as the views they are. A layout
    // handed over is rewritten in place; a borrowed one is copied only where it holds a table.
    let root = match root {
        Cow::Borrowed(root) => super::table::rewrite(root),
        Cow::Owned(mut root) => {
            super::table::rewrite_in_place(&mut root).map(|()| Cow::Owned(root))
        }
    }
    .map_err(|reason| format!("{INVALID}: {reason}"))?;
    let root: &Value = &root;
    let (_, properties, children) = builder.inspect(root, None, 0)?;
    if children.len() > 1 {
        builder.minimum_shared_text_bytes = 1;
    }
    let standards = properties.get("conformance").and_then(conformance).unwrap_or_default();

    if standards.accessible {
        builder.structure = Some(Vec::new());
    }
    builder.ua2 = standards.ua2;
    if standards.archival.is_some() {
        builder.budget.disable_interpolation();
    }

    let text = |name: &str| properties.get(name).and_then(Value::as_str).map(str::to_owned);
    builder.language = text("lang").map(Rc::from);
    if let Some(list) = properties.get("hyphenationExceptions") {
        let words = list
            .as_array()
            .and_then(|words| {
                words
                    .iter()
                    .map(|word| word.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
            })
            .ok_or_else(|| "hyphenationExceptions is a list of words".to_owned())
            .and_then(|words| Exceptions::parse(&words))
            .map_err(|reason| builder.at(reason, "/properties/hyphenationExceptions"))?;
        builder.exceptions = Rc::new(words);
    }
    if standards.ua2 {
        for key in ["title", "lang"] {
            if text(key).is_none_or(|value| value.trim().is_empty()) {
                return Err(
                    builder.at(format!("pdf-ua-2 needs {key}"), &format!("/properties/{key}"))
                );
            }
        }
    }
    let created = text("created").as_deref().and_then(crate::dates::parse);
    if standards.archival.is_some() && created.is_none() {
        return Err(
            builder.at("archival PDF needs the document's created date", "/properties/created")
        );
    }
    let invoice = properties
        .get("facturX")
        .map(|xml| {
            if standards.archival != Some(Archival::A3_B) {
                return Err(builder.at("facturX requires pdf-a-3b", "/properties/facturX"));
            }
            let xml = xml.as_str().ok_or_else(|| {
                builder.at("facturX must be a UTF-8 XML string", "/properties/facturX")
            })?;
            let date = created.map(super::attachments::pdf_date).ok_or_else(|| {
                builder.at("facturX requires the document's created date", "/properties/created")
            })?;
            super::factur_x::invoice(xml, date)
                .map_err(|error| builder.at(error, "/properties/facturX"))
        })
        .transpose()?;
    let mut attachments = match (standards.archival, properties.get("associatedFiles"), created) {
        (Some(Archival::A3_B | Archival::A4F), Some(input), Some(date)) => {
            super::attachments::parse(input, super::attachments::pdf_date(date))
                .map_err(|error| builder.at(error, "/properties/associatedFiles"))?
        }
        (Some(Archival::A3_B | Archival::A4F), None, _) if invoice.is_none() => {
            return Err(
                builder.at("this profile needs associated files", "/properties/associatedFiles")
            );
        }
        (_, Some(_), _) => {
            return Err(builder.at(
                "associated files require pdf-a-3b or pdf-a-4f",
                "/properties/associatedFiles",
            ));
        }
        _ => Vec::new(),
    };
    let factur_x = if let Some((profile, xml)) = invoice {
        if attachments.len() >= 8 || attachments.iter().any(|file| file.path == xml.path) {
            return Err(builder.at(
                "facturX reserves one associated file named factur-x.xml",
                "/properties/associatedFiles",
            ));
        }
        let total = attachments.iter().map(|file| file.data.as_ref().len()).sum::<usize>();
        if total + xml.data.as_ref().len() > super::attachments::MAX_BYTES {
            return Err(builder
                .at("associated files exceed the 2 MiB budget", "/properties/associatedFiles"));
        }
        attachments.push(xml);
        Some(profile)
    } else {
        None
    };
    let shrink_to_fit = match properties.get("shrinkToFit") {
        None | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(_) => {
            return Err(builder.at("shrinkToFit is true or false", "/properties/shrinkToFit"));
        }
    };
    // Lines take each font's own metrics unless the document asks for Chromium's whole pixels.
    let root = Style {
        pixel_metrics: match properties.get("lineMetrics") {
            None => false,
            Some(value) if value == "font" => false,
            Some(value) if value == "pixel" => true,
            Some(_) => {
                return Err(builder.at("lineMetrics is font or pixel", "/properties/lineMetrics"));
            }
        },
        split_min_height: match properties.get("splitMinHeight") {
            None | Some(Value::Bool(false)) => false,
            Some(Value::Bool(true)) => true,
            Some(_) => {
                return Err(
                    builder.at("splitMinHeight is true or false", "/properties/splitMinHeight")
                );
            }
        },
        split_flex_margins: match properties.get("splitFlexMargins") {
            None | Some(Value::Bool(false)) => false,
            Some(Value::Bool(true)) => true,
            Some(_) => {
                return Err(
                    builder.at("splitFlexMargins is true or false", "/properties/splitFlexMargins")
                );
            }
        },
        chromium_pagination: match properties.get("pagination") {
            None => false,
            Some(value) if value == "smart" => false,
            Some(value) if value == "chromium" => true,
            Some(_) => {
                return Err(
                    builder.at("pagination must be smart or chromium", "/properties/pagination")
                );
            }
        },
        even_column_share: match properties.get("evenColumnShare") {
            None | Some(Value::Bool(false)) => false,
            Some(Value::Bool(true)) => true,
            Some(_) => {
                return Err(
                    builder.at("evenColumnShare is true or false", "/properties/evenColumnShare")
                );
            }
        },
        ..Style::default()
    };
    let mut pages = Vec::new();

    for (index, child) in children.iter().enumerate() {
        if child.is_string() {
            return Err(
                builder.within(index, |builder| builder.at("a document contains only pages", ""))
            );
        }

        let size = child
            .get("properties")
            .and_then(|properties| properties.get("size"))
            .and_then(Value::as_str);
        let (width, height) = page_size(size).unwrap_or((612.0, 792.0));
        let container = Container { width, height };
        let node = builder
            .within(index, |builder| builder.node(child, "document", &root, container, 1))?;

        pages.push(PageSource { width, height, node, shrink_to_fit });
    }

    if pages.is_empty() {
        return Err(format!("{INVALID}: a document needs at least one page"));
    }
    let written = builder.nodes + builder.copied;
    builder.column_copies.set_limit(limits.maximum_nodes.saturating_sub(written));

    if !builder.fields.is_empty() && standards.archival.is_some() {
        return Err(builder.at(
            "interactive fields cannot be combined with an archival profile",
            "/properties/conformance",
        ));
    }
    if let Some(structure) = builder.structure.as_mut() {
        super::table_tags::resolve(structure, pages.iter().map(|page| page.node.id))?;
    }
    if !builder.endnotes.is_empty() {
        return Err(format!("{INVALID}: rendered endnotes need an endnoteArea"));
    }

    let document = Document {
        title: text("title"),
        author: text("author"),
        lang: text("lang"),
        created,
        attachments,
        factur_x,
        conformance: standards,
        has_fields: !builder.fields.is_empty(),
        blurred_shadows: builder.blurred_shadows,
        pages,
        structure: builder.structure.take().unwrap_or_default(),
    };

    Ok((document, builder.paths.unwrap_or_default()))
}

/// No parent: the document, or a node whose parent was not read as a node.
const NO_PARENT: u32 = u32::MAX;

/// Where each node of a layout sits, by node id: its parent and its index in the parent's
/// `children`. The JSON Pointer of a node is the chain of `/children/{index}` from the document,
/// built only for the nodes that need one.
#[derive(Clone, Debug, Default)]
pub struct NodePaths {
    /// `(parent, index)` by node id; the document has [`NO_PARENT`].
    links: Vec<(u32, u32)>,
    /// The id of the node read at each level of the path being read.
    open: Vec<u32>,
    /// The pointers of nodes whose parent is not a node, which the links cannot spell.
    detached: Vec<(u32, String)>,
    /// The nodes each chart was lowered to, by id: the first (the chart's own place), the last,
    /// and the first of its invisible data table (past the last when it has none). The request
    /// does not have them, so they are named by the chart.
    charts: Vec<(u32, u32, u32)>,
}

impl NodePaths {
    /// Records the next node, read at `path`.
    fn read(&mut self, path: &[usize]) {
        let id = self.links.len() as u32;
        let depth = path.len();

        self.open.truncate(depth);

        let parent = depth.checked_sub(1).and_then(|level| self.open.get(level));
        let link = match (path.last(), parent.filter(|parent| **parent != NO_PARENT)) {
            (None, _) => (NO_PARENT, 0),
            (Some(index), Some(parent)) => (*parent, *index as u32),
            (Some(index), None) => {
                let pointer = path.iter().map(|index| format!("/children/{index}")).collect();

                self.detached.push((id, pointer));
                (NO_PARENT, *index as u32)
            }
        };

        self.open.resize(depth, NO_PARENT);
        self.open.push(id);
        self.links.push(link);
    }

    /// The paths of nodes read at these paths, in this order.
    #[cfg(test)]
    pub(crate) fn reading(paths: &[&[usize]]) -> Self {
        let mut read = Self::default();

        for path in paths {
            read.read(path);
        }

        read
    }

    /// How many nodes were read.
    pub fn count(&self) -> usize {
        self.links.len()
    }

    /// The parent of node `id` and its index in the parent's `children`, or `None` for the
    /// document and for a node whose parent is not a node.
    pub fn parent(&self, id: u32) -> Option<(u32, u32)> {
        self.links.get(id as usize).copied().filter(|(parent, _)| *parent != NO_PARENT)
    }

    /// The pointer of a node whose parent is not a node, which its links cannot spell.
    pub fn detached(&self, id: u32) -> Option<&str> {
        self.detached.iter().find(|(seen, _)| *seen == id).map(|(_, pointer)| pointer.as_str())
    }

    /// The first node of the chart node `id` was lowered to, if it was.
    pub fn chart(&self, id: u32) -> Option<u32> {
        self.charts
            .iter()
            .find(|(first, last, _)| (*first..=*last).contains(&id))
            .map(|range| range.0)
    }

    /// Whether node `id` belongs to a chart's invisible data table, the table or anything in it.
    pub fn hidden(&self, id: u32) -> bool {
        self.charts.iter().any(|(_, last, table)| (*table..=*last).contains(&id))
    }

    /// Whether node `id` is one a chart was lowered to, other than the chart's own view: a
    /// label, the plot or the data table the engine made.
    pub fn generated(&self, id: u32) -> bool {
        self.chart(id).is_some_and(|first| first != id)
    }

    /// The JSON Pointer of node `id`: `""` for the document and for an id never read. A node a
    /// chart was lowered to has the chart's pointer.
    pub fn pointer(&self, id: u32) -> String {
        let mut indices = Vec::new();
        let mut at = self.chart(id).unwrap_or(id);

        while let Some((parent, index)) = self.parent(at) {
            indices.push(index);
            at = parent;
        }

        let mut pointer = self.detached(at).unwrap_or_default().to_owned();

        for index in indices.iter().rev() {
            pointer.push_str("/children/");
            pointer.push_str(&index.to_string());
        }

        pointer
    }
}

#[cfg(test)]
mod node_paths {
    use super::NodePaths;

    #[test]
    fn pointers_follow_the_parents() {
        // The document, a page, its second child, that child's first, and the page's third child.
        let paths = NodePaths::reading(&[&[], &[0], &[0, 1], &[0, 1, 0], &[0, 2]]);

        assert_eq!(paths.count(), 5);
        assert_eq!(paths.parent(0), None);
        assert_eq!(paths.parent(3), Some((2, 0)));
        assert_eq!(paths.parent(4), Some((1, 2)));
        assert_eq!(paths.pointer(0), "");
        assert_eq!(paths.pointer(3), "/children/0/children/1/children/0");
        assert_eq!(paths.pointer(4), "/children/0/children/2");
        assert_eq!(paths.pointer(9), "");
    }

    #[test]
    fn a_node_without_a_parent_node_keeps_its_pointer() {
        let paths = NodePaths::reading(&[&[], &[0, 3], &[0, 3, 1]]);

        assert_eq!(paths.parent(1), None);
        assert_eq!(paths.detached(1), Some("/children/0/children/3"));
        assert_eq!(paths.parent(2), Some((1, 1)));
        assert_eq!(paths.pointer(2), "/children/0/children/3/children/1");
    }

    #[test]
    fn built_pointers_match_the_layout() {
        let layout = serde_json::json!({
            "type": "document", "properties": {}, "children": [{
                "type": "page", "properties": {}, "children": [
                    { "type": "text", "properties": {}, "children": ["a ", {
                        "type": "text", "properties": {}, "children": ["b"] }] },
                    { "type": "view", "properties": {}, "children": [] }
                ]
            }]
        });
        let (_, paths) =
            super::build_with_pointers(Some(&layout), &crate::limits::Limits::default())
                .expect("a document");
        let pointers: Vec<String> = (0..paths.count() as u32).map(|id| paths.pointer(id)).collect();

        assert_eq!(
            pointers,
            [
                "",
                "/children/0",
                "/children/0/children/0",
                "/children/0/children/0/children/1",
                "/children/0/children/1"
            ]
        );
        for pointer in &pointers {
            assert!(layout.pointer(pointer).is_some(), "{pointer}");
        }
    }
}

#[cfg(test)]
mod validation_properties {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_text_reserves_room_only_for_the_spans_it_keeps() {
        let image = json!({"type":"image", "properties":{"src":"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="}, "children":[]});
        let mut children = vec![json!(""); 10_000];
        children.push(json!("kept"));
        children.push(image);
        let page = json!({"type":"page", "properties":{}, "children":[
            {"type":"text", "properties":{}, "children":children}
        ]});
        let layout = json!({"type":"document","properties":{},"children":[page]});
        let doc = build(Some(&layout), &Limits::default(), None).unwrap();
        let block = doc.pages[0].node.children[0].text.as_ref().unwrap();
        let spans = block.unshaped.borrow();

        assert_eq!(spans.len(), 1);
        assert!(spans.capacity() <= spans.len(), "reserved {}", spans.capacity());
    }

    #[test]
    fn a_float_exclusion_breaks_first_fit_whatever_its_text_wrap() {
        use crate::layout::text::tests::{
            COUNTING, FLOAT_EXCLUSION_LINES, float_band, line_bits, shaped,
        };

        // As before bands: a text with its own `floatExclusion` is broken first fit, even when it
        // asks for `pretty` or `balance`.
        let block = |text: &str, band| TextBlock::with_bands(shaped(text).spans, Rc::new([band]));
        let counting = block(COUNTING, float_band(true, 45.0, 26.0));
        for wrap in [TextWrap::Pretty, TextWrap::Balance, TextWrap::Wrap] {
            let lines = counting.lines(105.0, 0.0, TextAlign::Justify, wrap, None, &no_bands());
            assert_eq!(line_bits(&lines), FLOAT_EXCLUSION_LINES[1], "{wrap:?}");
        }
        let paragraph = block(
            "The carrier shall deliver the goods in the condition received, and any claim for \
             loss or damage must be made in writing within nine months of delivery, with the \
             bill of lading and the invoice attached. Charges not paid within thirty days carry \
             interest at the rate stated.",
            float_band(false, 25.0, 30.0),
        );
        for width in 70..=196 {
            let width = width as f32;
            let lines = |wrap| {
                line_bits(&paragraph.lines(width, 0.0, TextAlign::Justify, wrap, None, &no_bands()))
            };
            assert_eq!(lines(TextWrap::Pretty), lines(TextWrap::Wrap), "{width}");
            assert_eq!(lines(TextWrap::Balance), lines(TextWrap::Wrap), "{width}");
        }
    }

    #[test]
    fn repeated_paragraphs_keep_their_appearance_links_and_line_breaks() {
        let content =
            "Repeated words in a paragraph with enough text to wrap across several lines.";
        let text =
            |properties| json!({"type":"text", "properties":properties, "children":[content]});
        let page = json!({"type":"page", "properties":{}, "children":[
            text(json!({})), text(json!({"style":{"width":120}})),
            text(json!({"style":{"color":"red"}})), text(json!({"href":"https://example.com"}))
        ]});
        let layout = json!({"type":"document","properties":{},"children":[page]});
        let doc = build(Some(&layout), &Limits::default(), None).unwrap();
        let blocks = &doc.pages[0].node.children;
        let block = |i: usize| blocks[i].text.as_ref().unwrap();
        assert!(Rc::ptr_eq(block(0), block(1)));
        assert!(!Rc::ptr_eq(block(0), block(2)));
        assert!(!Rc::ptr_eq(block(0), block(3)));

        let (align, wrap) = (TextAlign::Left, TextWrap::Wrap);
        let narrow = block(0).natural_size(72.0, 0.0, align, wrap, None, &no_bands());
        assert!(narrow.1 > block(1).natural_size(250.0, 0.0, align, wrap, None, &no_bands()).1);
        for width in 100..120 {
            block(1).natural_size(width as f32, 0.0, TextAlign::Right, wrap, None, &no_bands());
        }
        assert_eq!(narrow, block(0).natural_size(72.0, 0.0, align, wrap, None, &no_bands()));
    }

    #[test]
    fn a_block_shapes_while_its_unshaped_spans_are_held() {
        let style = Style::default();
        let block = TextBlock::new(vec![span(
            &style,
            "Held while shaped".to_owned(),
            None,
            None,
            None,
            None,
        )]);
        let held = block.spans();
        assert!(matches!(held, Spans::Unshaped(_)));

        let shaped = block.shaped();
        assert_eq!(&shaped.spans[..], &held[..]);
        drop(held);
        assert!(matches!(block.spans(), Spans::Shaped(_)));
        assert_eq!(block.spans()[0].text, "Held while shaped");
    }

    #[test]
    fn a_hash_collision_never_shares_another_text() {
        let limits = Limits::default();
        let mut builder = Builder::new(&limits, None, false);
        let style = Style::default();
        let spans = |text: &str| vec![span(&style, text.to_owned(), None, None, None, None)];
        let wanted = spans("The paragraph this node asks for, long enough to share.");
        let different = spans("A different paragraph that happens to hash the same.");

        // Another text filed under the wanted text's key, as a collision of their hashes leaves it.
        let other = TextBlock::new(different.clone());
        builder.paragraphs.insert(builder.paragraph_key(&wanted[0].text), other.clone());

        let block = builder.text_block(wanted.clone());
        assert!(!Rc::ptr_eq(&block, &other));
        assert!(*block.spans() == *wanted);

        // Texts filed under their own keys are still shared.
        let shared = builder.text_block(different.clone());
        assert!(Rc::ptr_eq(&shared, &builder.text_block(different)));
    }

    #[test]
    fn properties_belong_to_their_schema_node() {
        for (key, value) in
            [("title", json!("label")), ("fixed", json!(false)), ("break", json!(true))]
        {
            let page = json!({"type":"page","properties":{key:value},"children":[]});
            let root = json!({"type":"document","properties":{},"children":[page]});
            assert!(build(Some(&root), &Limits::default(), None).is_err());
        }
    }

    #[test]
    fn repeated_pages_share_short_text_only_with_the_same_style() {
        let make_page = |size| {
            json!({"type":"page","properties":{},"children":[
                {"type":"text","properties":{"style":{"fontSize":size}},"children":["Invoice"]}
            ]})
        };
        let root = json!({"type":"document","properties":{},"children":[
            make_page(12), make_page(12), make_page(18)
        ]});
        let document = build(Some(&root), &Limits::default(), None).unwrap();
        let block = |page: usize| document.pages[page].node.children[0].text.as_ref().unwrap();
        assert!(Rc::ptr_eq(block(0), block(1)));
        assert!(!Rc::ptr_eq(block(0), block(2)));
    }

    #[test]
    fn repeated_images_reuse_the_picture_and_count_once_toward_the_pixel_budget() {
        let image = json!({"type":"image","properties":{
            "src":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z9AAAAOBAYCirZaBAAAAAElFTkSuQmCC"
        },"children":[]});
        let root = json!({"type":"document","properties":{},"children":[
            {"type":"page","properties":{},"children":vec![image; 200]}
        ]});
        let limits = Limits { maximum_pixels: 1, ..Limits::default() };
        let document = build(Some(&root), &limits, None).unwrap();
        let images = &document.pages[0].node.children;
        assert!(images.iter().all(|node| Arc::ptr_eq(
            images[0].picture.as_ref().unwrap(),
            node.picture.as_ref().unwrap()
        )));
    }

    #[test]
    fn nested_block_is_refused_at_every_inline_depth() {
        let mut inline = json!({"type":"view","properties":{},"children":[]});
        for _ in 0..12 {
            inline = json!({"type":"text","properties":{},"children":[inline]});
            let page = json!({"type":"page","properties":{},"children":[inline]});
            let root = json!({"type":"document","properties":{},"children":[page]});
            assert!(build(Some(&root), &Limits::default(), None).is_err());
        }
    }
}
