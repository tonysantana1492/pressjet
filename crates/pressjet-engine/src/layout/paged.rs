use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use serde_json::{Map, Value};

use super::anchors;
use super::engine::layout_page;
use super::paginate::LaidPage;
use super::style::{BOTTOM, LEFT, Length, RIGHT, TOP, TextAlign};
use super::tree::{Kind, Node, PageSource, Role};
use super::{Laid, lay_out_once};
use crate::limits::Limits;

pub(super) const MARGIN: u16 = 1;
pub(super) const TARGET: u16 = 2;
pub(super) const FOOTNOTE: u16 = 4;
pub(super) const TARGET_TEXT: u16 = 8;
pub(super) const RUNNING: u16 = 16;
pub(super) const PAGE_VARIANT: u16 = 32;
pub(super) const BLANK_PAGE: u16 = 64;
pub(super) const BREAK_SIDE: u16 = 128;
pub(super) const ENDNOTE: u16 = 256;
/// This flag identifies the template itself, so parents must not inherit it.
pub(super) const FOOTNOTE_AREA: u16 = 512;

pub(crate) enum GeneratedSpan {
    Target(Rc<str>, bool, Option<CounterStyle>),
    Footnote(Rc<Node>, bool),
    FootnoteBack(u32, bool),
    Endnote(u32),
    Leader,
}

impl std::fmt::Debug for GeneratedSpan {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Target(name, ..) => formatter.debug_tuple("Target").field(name).finish(),
            Self::Leader => formatter.write_str("Leader"),
            Self::FootnoteBack(note, _) => {
                formatter.debug_tuple("FootnoteBack").field(note).finish()
            }
            Self::Endnote(note) => formatter.debug_tuple("Endnote").field(note).finish(),
            Self::Footnote(note, _) => formatter.debug_tuple("Footnote").field(&note.id).finish(),
        }
    }
}

impl PartialEq for GeneratedSpan {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Target(left, a, style), Self::Target(right, b, other_style)) => {
                left == right && a == b && style == other_style
            }
            (Self::Leader, Self::Leader) => true,
            (Self::FootnoteBack(left, a), Self::FootnoteBack(right, b)) => left == right && a == b,
            (Self::Endnote(left), Self::Endnote(right)) => left == right,
            (Self::Footnote(left, a), Self::Footnote(right, b)) => {
                Rc::ptr_eq(left, right) && a == b
            }
            _ => false,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct FootnoteTarget {
    pub(super) id: u32,
    pub(super) citation: bool,
    pub(super) endnote: bool,
}

impl FootnoteTarget {
    pub(super) fn tag_id(self) -> krilla::tagging::TagId {
        krilla::tagging::TagId::from(
            format!("pj-note-{}-{}-{}", self.id, u8::from(self.citation), u8::from(self.endnote))
                .bytes(),
        )
    }

    pub(super) fn from_tag_id(value: &[u8]) -> Option<Self> {
        let mut parts = std::str::from_utf8(value).ok()?.strip_prefix("Upj-note-")?.split('-');
        let id = parts.next()?.parse().ok()?;
        let binary = |part| match part {
            "0" => Some(false),
            "1" => Some(true),
            _ => None,
        };
        let citation = binary(parts.next()?)?;
        let endnote = binary(parts.next()?)?;
        parts.next().is_none().then_some(Self { id, citation, endnote })
    }
}

impl GeneratedSpan {
    pub(super) fn footnote_target(&self) -> Option<FootnoteTarget> {
        match self {
            Self::Footnote(body, _) => {
                Some(FootnoteTarget { id: body.id, citation: false, endnote: false })
            }
            Self::FootnoteBack(id, endnote) => {
                Some(FootnoteTarget { id: *id, citation: true, endnote: *endnote })
            }
            Self::Endnote(id) => Some(FootnoteTarget { id: *id, citation: false, endnote: true }),
            _ => None,
        }
    }
}

pub(super) fn footnote_positions(pages: &[LaidPage]) -> HashMap<FootnoteTarget, (usize, f32, f32)> {
    use super::style::{LEFT, TOP};

    fn visit(
        node: &Node,
        origin: (f32, f32),
        page: usize,
        positions: &mut HashMap<FootnoteTarget, (usize, f32, f32)>,
    ) {
        if node.paged_flags & (FOOTNOTE | ENDNOTE) == 0 {
            return;
        }
        let (left, top) = (origin.0 + node.frame.left, origin.1 + node.frame.top);
        if let Some(text) = node.text.as_ref().filter(|_| !node.lines.is_empty()) {
            let shaped = text.shaped();
            let left = left + node.frame.padding[LEFT] + node.frame.border[LEFT];
            let top = top + node.frame.padding[TOP] + node.frame.border[TOP];
            for line in node.lines.iter() {
                let (_, runs, glyphs) = line.content(shaped);
                let first = runs.partition_point(|run| run.glyphs.end <= glyphs.start);
                for run in runs[first..].iter().take_while(|run| run.glyphs.start < glyphs.end) {
                    if let Some(mut target) = shaped.spans[run.span]
                        .generated
                        .as_deref()
                        .and_then(GeneratedSpan::footnote_target)
                    {
                        target.citation = !target.citation;
                        positions.entry(target).or_insert((page, left + line.x, top + line.y));
                    }
                }
            }
        }
        for child in &node.children {
            visit(child, (left, top), page, positions);
        }
    }

    let mut positions = HashMap::new();
    for (page, layout) in pages.iter().enumerate() {
        let mut found = HashMap::new();
        visit(&layout.node, (0.0, 0.0), page, &mut found);
        // On a shrunk page, a note is where its line is drawn.
        for (target, (page, x, y)) in found {
            let (x, y) = layout.map(x, y);
            positions.entry(target).or_insert((page, x, y));
        }
    }
    positions
}

const MAX_PASSES: usize = 8;

pub(super) enum MarginPart {
    Text(Rc<str>),
    Page(CounterStyle),
    Pages(CounterStyle),
    String(Rc<str>, Selection),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CounterStyle {
    Decimal,
    Padded,
    Roman(bool),
    Alpha(bool),
}

impl CounterStyle {
    pub(super) fn read(value: &str) -> Option<Self> {
        match value {
            "decimal" => Some(Self::Decimal),
            "decimal-leading-zero" => Some(Self::Padded),
            "lower-roman" => Some(Self::Roman(false)),
            "upper-roman" => Some(Self::Roman(true)),
            "lower-alpha" | "lower-latin" => Some(Self::Alpha(false)),
            "upper-alpha" | "upper-latin" => Some(Self::Alpha(true)),
            _ => None,
        }
    }

    pub(super) fn format(self, mut value: usize) -> String {
        match self {
            Self::Padded => format!("{value:02}"),
            Self::Roman(upper) if (1..=3999).contains(&value) => {
                let mut text = String::new();
                for (number, letter) in [
                    (1000, "M"),
                    (900, "CM"),
                    (500, "D"),
                    (400, "CD"),
                    (100, "C"),
                    (90, "XC"),
                    (50, "L"),
                    (40, "XL"),
                    (10, "X"),
                    (9, "IX"),
                    (5, "V"),
                    (4, "IV"),
                    (1, "I"),
                ] {
                    while value >= number {
                        text.push_str(letter);
                        value -= number;
                    }
                }
                if upper { text } else { text.to_ascii_lowercase() }
            }
            Self::Alpha(upper) if value > 0 => {
                let base = if upper { b'A' } else { b'a' };
                let mut letters = Vec::new();
                while value > 0 {
                    value -= 1;
                    letters.push(char::from(base + (value % 26) as u8));
                    value /= 26;
                }
                letters.into_iter().rev().collect()
            }
            _ => value.to_string(),
        }
    }
}

pub(super) enum Selection {
    First,
    Start,
    Last,
    FirstExcept,
}

impl Selection {
    fn read(value: &str) -> Option<Self> {
        match value {
            "first" => Some(Self::First),
            "start" => Some(Self::Start),
            "last" => Some(Self::Last),
            "first-except" => Some(Self::FirstExcept),
            _ => None,
        }
    }
}

pub(super) struct RunningMargin {
    name: Rc<str>,
    mode: Selection,
    alignment: TextAlign,
}

struct PageGeometry {
    mask: u64,
    width: f32,
    height: f32,
    padding: [Length; 4],
}

impl PageGeometry {
    fn read(value: &Value) -> Option<Self> {
        let mask = value["mask"].as_u64().filter(|mask| (1..=32767).contains(mask))?;
        let positive = |value: &Value| {
            value.as_f64().filter(|value| (1.0..=14400.0).contains(value)).map(|value| value as f32)
        };
        let width = positive(&value["width"])?;
        let height = positive(&value["height"])?;
        let sides = value["padding"].as_array()?;
        let [top, right, bottom, left] = <&[Value; 4]>::try_from(sides.as_slice()).ok()?;
        let [top, right, bottom, left] = [top, right, bottom, left].map(|side| {
            side.as_f64()
                .filter(|points| (0.0..=14400.0).contains(points))
                .map(|points| Length::Points(points as f32))
        });
        Some(Self { mask, width, height, padding: [top?, right?, bottom?, left?] })
    }
}

#[derive(Default)]
pub(super) struct PagedNode {
    strings: Vec<(Rc<str>, Rc<str>)>,
    margin: Vec<MarginPart>,
    pub(super) running_margin: Option<RunningMargin>,
    pub(super) running_name: Option<Rc<str>>,
    pub(super) running_block: Option<Rc<Node>>,
    pub(super) page_mask: Option<u64>,
    pub(super) break_right: Option<bool>,
    pub(super) page_reset: Option<usize>,
    geometries: Vec<PageGeometry>,
}

impl PagedNode {
    pub(super) fn read(properties: &Map<String, Value>) -> Result<Option<Rc<Self>>, &'static str> {
        if !properties.keys().any(|key| {
            matches!(
                key.as_str(),
                "namedStrings"
                    | "marginContent"
                    | "runningContent"
                    | "runningName"
                    | "pageMask"
                    | "breakSide"
                    | "pageReset"
                    | "pageGeometry"
            )
        }) {
            return Ok(None);
        }
        let strings = properties.get("namedStrings");
        let margin = properties.get("marginContent");
        let running_margin = properties.get("runningContent");
        let running_name = properties.get("runningName");
        let page_mask = properties.get("pageMask");
        let break_side = properties.get("breakSide");
        let page_reset = properties.get("pageReset");
        let page_geometry = properties.get("pageGeometry");
        let mut result = Self::default();
        if let Some(strings) = strings {
            let strings = strings
                .as_array()
                .filter(|items| items.len() <= 16)
                .ok_or("namedStrings must be an array of at most 16 name and text pairs")?;
            for item in strings {
                let pair =
                    item.as_array().and_then(|pair| <&[Value; 2]>::try_from(pair.as_slice()).ok());
                let Some([name, text]) = pair else {
                    return Err("a named string must contain a name and text");
                };
                let name = name
                    .as_str()
                    .filter(|name| !name.is_empty() && name.len() <= 256)
                    .ok_or("invalid named string name")?;
                let text = text
                    .as_str()
                    .filter(|text| text.len() <= 4096)
                    .ok_or("invalid named string text")?;
                result.strings.push((Rc::from(name), Rc::from(text)));
            }
        }
        if let Some(margin) = margin {
            let margin = margin
                .as_array()
                .filter(|items| (1..=32).contains(&items.len()))
                .ok_or("marginContent must be an array of 1 to 32 content parts")?;
            for part in margin {
                let part = if let Some(text) = part.as_str().filter(|text| text.len() <= 4096) {
                    MarginPart::Text(Rc::from(text))
                } else if let Some(name) =
                    part["string"].as_str().filter(|name| !name.is_empty() && name.len() <= 256)
                {
                    let selection = part["select"]
                        .as_str()
                        .and_then(Selection::read)
                        .ok_or("invalid marginContent string selection")?;
                    MarginPart::String(Rc::from(name), selection)
                } else {
                    let style = match part.get("style") {
                        None => CounterStyle::Decimal,
                        Some(value) => value
                            .as_str()
                            .and_then(CounterStyle::read)
                            .ok_or("unsupported marginContent counter style")?,
                    };
                    match part["counter"].as_str() {
                        Some("page") => MarginPart::Page(style),
                        Some("pages") => MarginPart::Pages(style),
                        _ => return Err("invalid marginContent part"),
                    }
                };
                result.margin.push(part);
            }
        }
        let valid_name = |value: &Value| {
            value.as_str().filter(|text| !text.is_empty() && text.len() <= 256).map(Rc::from)
        };
        if let Some(name) = running_name {
            result.running_name = Some(valid_name(name).ok_or("invalid runningName")?);
        }
        if let Some(running) = running_margin {
            let Some([name, mode]) =
                running.as_array().and_then(|parts| <&[Value; 2]>::try_from(parts.as_slice()).ok())
            else {
                return Err("runningContent needs a name and a selection");
            };
            let name = valid_name(name).ok_or("invalid runningContent name")?;
            let mode = mode
                .as_str()
                .and_then(Selection::read)
                .ok_or("invalid runningContent selection")?;
            let alignment = match properties.get("runningAlign").and_then(Value::as_str) {
                None | Some("center") => TextAlign::Center,
                Some("left") => TextAlign::Left,
                Some("right") => TextAlign::Right,
                Some("justify") => TextAlign::Justify,
                _ => return Err("invalid runningAlign"),
            };
            result.running_margin = Some(RunningMargin { name, mode, alignment });
        }
        if let Some(mask) = page_mask {
            result.page_mask = Some(
                mask.as_u64()
                    .filter(|mask| (1..=32767).contains(mask))
                    .ok_or("invalid pageMask")?,
            );
        }
        if let Some(side) = break_side {
            result.break_right = Some(match side.as_str() {
                Some("right") => true,
                Some("left") => false,
                _ => return Err("breakSide needs left or right"),
            });
        }
        if let Some(reset) = page_reset {
            result.page_reset = Some(
                reset
                    .as_u64()
                    .filter(|value| *value <= 1_000_000)
                    .ok_or("pageReset must be an integer from 0 to 1000000")?
                    as usize,
            );
        }
        if let Some(geometry) = page_geometry {
            result.geometries = geometry
                .as_array()
                .filter(|items| items.len() <= 8)
                .and_then(|items| items.iter().map(PageGeometry::read).collect())
                .ok_or("invalid pageGeometry")?;
        }
        Ok(Some(Rc::new(result)))
    }

    pub(super) fn validate_geometry(
        &self,
        width: f32,
        padding: &[Length; 4],
        chromium: bool,
    ) -> bool {
        use super::style::{BOTTOM, LEFT, RIGHT, TOP};
        let points = |length: Length| match length {
            Length::Points(points) => Some(points),
            _ => None,
        };
        self.geometries.iter().all(|geometry| {
            let Some(base_width) = points(padding[LEFT])
                .zip(points(padding[RIGHT]))
                .map(|(left, right)| width - left - right)
            else {
                return false;
            };
            let Some(content_width) = points(geometry.padding[LEFT])
                .zip(points(geometry.padding[RIGHT]))
                .map(|(left, right)| geometry.width - left - right)
            else {
                return false;
            };
            let Some(content_height) = points(geometry.padding[TOP])
                .zip(points(geometry.padding[BOTTOM]))
                .map(|(top, bottom)| geometry.height - top - bottom)
            else {
                return false;
            };
            content_width > 0.0
                && content_height > 0.0
                && (chromium || (content_width - base_width).abs() <= 0.05)
        })
    }

    pub(super) fn is_margin(&self) -> bool {
        !self.margin.is_empty()
    }
}

pub(super) fn is_right(page_number: usize) -> bool {
    !page_number.is_multiple_of(2)
}

// State bits: :first (4), either side (1 or 2), optionally :blank (8).
fn page_state(page_number: usize, blank: bool) -> u8 {
    let side = if is_right(page_number) { 1 } else { 2 };
    side | if page_number == 1 { 4 } else { 0 } | if blank { 8 } else { 0 }
}

pub(super) fn apply_geometry(
    page: &mut Node,
    number: usize,
    base: (f32, f32, [Length; 4]),
) -> (f32, f32) {
    let state = page_state(number, page.paged_flags & BLANK_PAGE != 0);
    let geometry = page.paged.as_ref().and_then(|paged| {
        paged.geometries.iter().find(|geometry| geometry.mask & (1 << state) != 0)
    });
    let (width, height, padding) =
        geometry.map_or(base, |geometry| (geometry.width, geometry.height, geometry.padding));
    page.style.padding = padding;
    (width, height)
}

/// Discards the margin boxes for other :first, :left, :right and :blank variants.
pub(super) fn select_page_margins(page: &mut LaidPage, page_number: usize) {
    if page.node.paged_flags & PAGE_VARIANT == 0 {
        return;
    }
    let state = page_state(page_number, page.node.paged_flags & BLANK_PAGE != 0);
    page.node.children.retain(|node| {
        node.paged
            .as_ref()
            .and_then(|paged| paged.page_mask)
            .is_none_or(|mask| mask & (1 << state) != 0)
    });
    page.node.window_end = page.node.children.len();
    page.node.child_scan = super::engine::ChildScan::of(&page.node.children, &page.node.style);
}

fn target_names(node: &Node, names: &mut HashSet<Rc<str>>) {
    if node.paged_flags & TARGET_TEXT == 0 {
        return;
    }
    if let Some(block) = &node.text {
        for span in block.spans().iter() {
            if let Some(GeneratedSpan::Target(name, true, _)) = span.generated.as_deref() {
                names.insert(name.clone());
            }
        }
    }
    for child in &node.children {
        target_names(child, names);
    }
}

fn target_text(
    node: &Node,
    names: &HashSet<Rc<str>>,
    texts: &mut HashMap<Rc<str>, String>,
) -> Result<(), String> {
    fn collect(node: &Node, text: &mut String) -> Result<(), String> {
        if let Some(block) = &node.text {
            for span in block.spans().iter() {
                if span.generated.is_none() {
                    text.push_str(&span.text);
                    if text.len() > 4096 {
                        return Err("Generated target text is longer than 4096 bytes".into());
                    }
                }
            }
        }
        for child in &node.children {
            collect(child, text)?;
            text.push(' ');
        }
        Ok(())
    }
    if let Some(name) = &node.anchor
        && names.contains(name)
    {
        let mut value = String::new();
        collect(node, &mut value)?;
        texts.insert(name.clone(), value.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    for child in &node.children {
        target_text(child, names, texts)?;
    }
    Ok(())
}

/// Browser print scale changes the area available for layout. Keep the
/// physical sheet and its margin boxes at their original size.
pub(super) fn print_pages(
    mut sources: Vec<PageSource>,
    limits: &Limits,
    settings: &super::PrintSettings,
) -> Result<Laid, String> {
    let scale = settings.scale;
    if !(0.1..=2.0).contains(&scale) {
        return Err("Print scale must be between 0.1 and 2".into());
    }
    let mut sizes = Vec::new();
    if scale != 1.0 {
        for source in &mut sources {
            sizes.push((source.width, source.height));
            let [top, right, bottom, left] = page_margins(&source.node);
            source.width = left + right + (source.width - left - right) / scale;
            source.height = top + bottom + (source.height - top - bottom) / scale;
        }
    }
    let mut laid = lay_out(sources, limits)?;
    if scale != 1.0 {
        for (page, source) in laid.pages.iter_mut().zip(&laid.sources) {
            (page.width, page.height) = sizes[*source];
            page.scale *= scale;
            place_page_margins(page)?;
        }
    }
    // Filter after pagination and counters, including the full page budget.
    if !settings.ranges.is_empty() {
        let mut selected = vec![false; laid.pages.len()];
        for &(first, last) in &settings.ranges {
            if first == 0 || last < first {
                return Err("Invalid print page range".into());
            }
            if first <= selected.len() {
                let end = last.min(selected.len());
                selected[first - 1..end].fill(true);
            }
        }
        if !selected.contains(&true) {
            return Err("Print page range selects no pages".into());
        }
        let mut keep = selected.iter();
        laid.pages.retain(|_| keep.next() == Some(&true));
        let mut keep = selected.iter();
        laid.sources.retain(|_| keep.next() == Some(&true));
        let mut keep = selected.iter();
        laid.labels.retain(|_| keep.next() == Some(&true));
    }
    Ok(laid)
}

/// Chromium prints content no smaller than this share of its size to fit a page.
const LEAST_SHRINK: f32 = 2.0 / 3.0;

/// Lays the pages out. A document that shrinks to fit, as a browser prints, is laid out once to
/// find its widest content; when that passes the page, it is laid out again on pages whose
/// content box is wider by the scale that brings it back, and its content is drawn at that
/// scale. Margin boxes keep the page's own geometry and size, as in Chromium.
pub(super) fn lay_out(sources: Vec<PageSource>, limits: &Limits) -> Result<Laid, String> {
    if !sources.iter().any(|source| source.shrink_to_fit) {
        return lay_out_unscaled(sources, limits);
    }

    let mut first = lay_out_unscaled(sources.clone(), limits)?;
    let mut widest = 1.0_f32;
    let mut viewport = 1.0_f32;
    let mut border_overflow = false;
    for page in &first.pages {
        let (physical, layout, overflow) = widest_content(page);
        widest = widest.max(physical);
        viewport = viewport.max(layout);
        border_overflow |= overflow;
    }
    let scale = (1.0 / widest).clamp(LEAST_SHRINK, 1.0);
    let layout_scale = (1.0 / viewport).clamp(LEAST_SHRINK, 1.0);
    // Even a fraction of a CSS pixel of overflow on a flex border
    // can add a whole pixel to the second layout pass.
    if scale > 0.999 && !border_overflow {
        for (page, source) in first.pages.iter_mut().zip(&first.sources) {
            page.cuts = sources[*source].shrink_to_fit;
        }
        return Ok(first);
    }
    drop(first);

    let sizes: Vec<(f32, f32)> =
        sources.iter().map(|source| (source.width, source.height)).collect();
    let widened = sources
        .into_iter()
        .map(|mut source| {
            let [top, right, bottom, left] = page_margins(&source.node);
            // Blink quantizes scaled paper and both margins separately
            // in 1/64 CSS px. Rounding their difference only once loses
            // the last unit, which changes the viewport's pixel ceiling.
            let widened =
                if source.node.style.chromium_pagination && source.node.style.pixel_metrics {
                    let units = |v: f32| (v / 0.75 / layout_scale * 64.).floor();
                    (units(source.width) - units(left) - units(right)) * 0.75 / 64.
                } else {
                    (source.width - left - right) / scale
                };
            source.width = left + right + widened;
            source.height = top + bottom + (source.height - top - bottom) / scale;
            source
        })
        .collect();
    let mut laid = lay_out_unscaled(widened, limits)?;
    for (page, source) in laid.pages.iter_mut().zip(&laid.sources) {
        (page.width, page.height) = sizes[*source];
        page.scale = scale;
        page.cuts = true;
        place_page_margins(page)?;
    }
    Ok(laid)
}

/// Nodes with their places among a page's children.
type Numbered = Vec<(usize, Node)>;

/// Lays a shrunk page's margin boxes out again on the page's own size. They are absolutely
/// placed, so the content, laid out on the wider page, keeps its frames.
fn place_page_margins(page: &mut LaidPage) -> Result<(), String> {
    if !page.node.children.iter().any(|child| child.page_margin) {
        return Ok(());
    }
    let children = std::mem::take(&mut page.node.children);
    let (margins, content): (Numbered, Numbered) =
        children.into_iter().enumerate().partition(|(_, child)| child.page_margin);
    let (places, boxes): (Vec<usize>, VecDeque<Node>) = margins.into_iter().unzip();
    page.node.children = boxes;
    super::float::recount(&mut page.node);
    page.node.window_end = page.node.children.len();
    page.node.child_scan = super::engine::ChildScan::of(&page.node.children, &page.node.style);
    layout_page(&mut page.node, page.width, page.height, Some(page.height))?;

    let mut boxes = std::mem::take(&mut page.node.children).into_iter();
    let mut content = content.into_iter().peekable();
    let mut places = places.into_iter().peekable();
    let mut children = VecDeque::new();
    while places.peek().is_some() || content.peek().is_some() {
        if places.peek().is_some_and(|place| content.peek().is_none_or(|(at, _)| place < at)) {
            places.next();
            children.extend(boxes.next());
        } else if let Some((_, child)) = content.next() {
            children.push_back(child);
        }
    }
    page.node.children = children;
    super::float::recount(&mut page.node);
    page.node.window_end = page.node.children.len();
    page.node.child_scan = super::engine::ChildScan::of(&page.node.children, &page.node.style);
    Ok(())
}

/// The page's margins in points, top, right, bottom and left, as its style sets them.
fn page_margins(page: &Node) -> [f32; 4] {
    let points = |length: Length| match length {
        Length::Points(points) => points,
        _ => 0.0,
    };
    [TOP, RIGHT, BOTTOM, LEFT].map(|side| points(page.style.padding[side]))
}

/// How many times wider than its content box the widest content of a page reaches, measured
/// from the box's left edge: 1 or less when everything fits.
/// Return the physical ratio, the CSS viewport ratio and whether a
/// painted row or column crosses the printable edge.
fn widest_content(page: &LaidPage) -> (f32, f32, bool) {
    fn reach(node: &Node, x: f32, right: &mut f32, border: &mut f32, physical: &mut f32) {
        if node.style.chromium_pagination && node.role == Some(Role::Label) && node.style.absolute {
            return;
        }
        let left = x + node.frame.left;
        let mut edge = left + node.frame.width;
        if node.style.chromium_pagination
            && node.style.pixel_metrics
            && node.style.is_row()
            && node.frame.border[RIGHT] > 0.
            && node.kind == Kind::View
        {
            // Layout resolves each inset to 1/64 px before addition.
            // Keep the actual painted extent for the physical scale.
            *physical = physical.max(edge);
            for inset in
                [node.frame.margin[LEFT], node.frame.padding[LEFT], node.frame.padding[RIGHT]]
            {
                edge += (inset * 64. / 0.75).trunc() * 0.75 / 64. - inset;
            }
            *border = border.max(edge);
        }
        if let Some((right, _)) = node.style.collapsed_extent(node.frame.width, node.frame.height) {
            edge = edge.max(left + right);
        }
        if node.kind == Kind::Text && !node.clips_line() {
            let inner = left + node.frame.padding[LEFT] + node.frame.border[LEFT];
            for line in node.lines.iter() {
                edge = edge.max(inner + line.x + line.width);
            }
        }
        for child in &node.children {
            reach(child, left, &mut edge, border, physical);
        }
        if node.style.chromium_pagination
            && node.style.pixel_metrics
            && node.columns.as_ref().and_then(|c| c.gap).is_some_and(|g| (g / 0.75).fract() != 0.)
        {
            // The final column may extend one layout unit beyond the
            // container. Chromium then lays out on a wider viewport.
            *border = border.max(edge);
        }
        // CSS transforms can extend the scrollable overflow used by
        // shrink-to-fit. Scaling down does not reduce the layout bounds.
        if node.style.chromium_pagination
            && let Some([sx, 0., 0., _, tx, _]) =
                node.style.transform_matrix(left, 0., node.frame.width, node.frame.height)
            && sx > 0.
        {
            edge = edge.max(edge * sx + tx);
        }
        *right = right.max(edge);
    }

    let frame = &page.node.frame;
    let start = frame.padding[LEFT] + frame.border[LEFT];
    let content = page.width - start - frame.padding[RIGHT] - frame.border[RIGHT];
    let mut right = start;
    let mut physical = start;
    let mut border = start;
    for child in &page.node.children {
        reach(child, 0.0, &mut right, &mut border, &mut physical);
    }
    if content <= 0.0 {
        (1., 1., false)
    } else {
        (
            (right.max(physical) - start) / content,
            (right - start) / content,
            border > start + content + 0.75 / 128.,
        )
    }
}

/// Discard an outside label entirely outside the printable area.
/// Clipping only at paint time would leave invisible ordinals in extracted
/// text. A nested or indented list can still have room for its label.
fn clip_list_labels(node: &mut Node, parent_left: f32, width: f32) {
    let left = parent_left + node.frame.left;
    if node.role == Some(Role::ListItem)
        && let Some(label) = node.children.front()
        && label.role == Some(Role::Label)
        && label.style.absolute
        && ((matches!(label.style.inset[LEFT], Some(Length::Points(inset)) if inset < 0.0)
            && left + label.frame.left + label.frame.width <= 0.001)
            || (matches!(label.style.inset[RIGHT], Some(Length::Points(inset)) if inset < 0.0)
                && left + label.frame.left >= width - 0.001))
    {
        node.children.pop_front();
    }
    for child in &mut node.children {
        clip_list_labels(child, left, width);
    }
}

// A fixed box starting above the print area of a continuation can
// intersect the preceding fragment. Keep a copy only on pages it intersects.
fn fragment_fixed(node: &mut Node, origin: f32, height: f32, continues: bool) {
    let top = origin + node.frame.top;
    let mut copies = Vec::new();
    node.children.retain_mut(|child| {
        if child.is_fixed()
            && child.style.absolute
            && matches!(child.style.inset[TOP], Some(Length::Points(offset)) if offset < 0.0)
        {
            let y = top + child.frame.top;
            if y < 0. {
                let overlaps = y + child.frame.height > 0.;
                if continues && y + height >= 0. {
                    if !overlaps {
                        child.frame.top += height;
                        return true;
                    }
                    let mut copy = child.clone();
                    copy.frame.top += height;
                    copies.push(copy);
                }
                return overlaps;
            }
        } else {
            fragment_fixed(child, top, height, continues);
        }
        true
    });
    node.children.extend(copies);
}

fn lay_out_unscaled(sources: Vec<PageSource>, limits: &Limits) -> Result<Laid, String> {
    let flags = sources.iter().fold(0, |flags, source| flags | source.node.paged_flags);
    let mut laid = if flags & (TARGET | TARGET_TEXT) == 0 {
        lay_out_once(sources, limits)?
    } else {
        lay_out_targets(sources, limits, flags & TARGET_TEXT != 0)?
    };

    if flags & (MARGIN | RUNNING) != 0 {
        fill_margins(&mut laid.pages, &laid.labels)?;
    }
    for (i, page) in laid.pages.iter_mut().enumerate() {
        if page.node.style.chromium_pagination {
            let (start, top) = page.content_origin();
            let width =
                page.width - start - page.node.frame.padding[RIGHT] - page.node.frame.border[RIGHT];
            let height = page.height
                - top
                - page.node.frame.padding[BOTTOM]
                - page.node.frame.border[BOTTOM];
            clip_list_labels(&mut page.node, -start, width);
            let continues = laid.sources.get(i + 1) == laid.sources.get(i);
            fragment_fixed(&mut page.node, -top, height, continues);
        }
    }

    Ok(laid)
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn lay_out_targets(
    mut sources: Vec<PageSource>,
    limits: &Limits,
    needs_text: bool,
) -> Result<Laid, String> {
    let mut texts = HashMap::new();
    if needs_text {
        let mut names = HashSet::new();
        for source in &sources {
            target_names(&source.node, &mut names);
        }
        for source in &sources {
            target_text(&source.node, &names, &mut texts)?;
        }
    }
    let mut result = None;
    let mut layouts = HashSet::new();
    for _ in 0..MAX_PASSES {
        let laid = lay_out_once(sources.clone(), limits)?;
        let mut fingerprint = DefaultHasher::new();
        let targets = anchors(&laid.pages)
            .into_iter()
            .map(|anchor| {
                let label = laid.page_label(anchor.page);
                (&anchor.name, label).hash(&mut fingerprint);
                (anchor.name, label.to_string())
            })
            .collect();
        let mut changed = false;
        for source in &mut sources {
            changed |= source.node.resolve_targets(&targets, &texts)?;
        }
        if !changed {
            result = Some(laid);
            break;
        }
        if !layouts.insert(fingerprint.finish()) {
            return Err("Generated page references caused a pagination cycle".into());
        }
    }
    result.ok_or_else(|| {
        "Generated page references did not stabilize within eight layout passes".into()
    })
}

struct Assignments<T> {
    first: T,
    starts_page: bool,
    last: T,
}

impl<T: Clone> Assignments<T> {
    fn assign(values: &mut HashMap<Rc<str>, Self>, name: &Rc<str>, value: &T, starts_page: bool) {
        values
            .entry(name.clone())
            .and_modify(|entry| entry.last = value.clone())
            .or_insert_with(|| Self { first: value.clone(), starts_page, last: value.clone() });
    }

    fn select<'a>(
        values: &'a HashMap<Rc<str>, Self>,
        carried: &'a HashMap<Rc<str>, T>,
        name: &str,
        selection: &Selection,
    ) -> Option<&'a T> {
        match (selection, values.get(name)) {
            (Selection::First, Some(value)) => Some(&value.first),
            (Selection::Start, Some(value)) if value.starts_page => Some(&value.first),
            (Selection::Last, Some(value)) => Some(&value.last),
            (Selection::FirstExcept, Some(_)) => None,
            _ => carried.get(name),
        }
    }
}

#[derive(Default)]
struct Margins {
    seen: HashSet<u32>,
    strings: HashMap<Rc<str>, Assignments<Rc<str>>>,
    running: HashMap<Rc<str>, Assignments<Rc<Node>>>,
    carried_strings: HashMap<Rc<str>, Rc<str>>,
    carried_running: HashMap<Rc<str>, Rc<Node>>,
}

impl Margins {
    /// Continuations share an id with their first fragment.
    fn collect(&mut self, node: &Node, at_start: &mut bool) {
        if node.style.absolute || node.is_fixed() {
            return;
        }
        if let Some(paged) = &node.paged
            && (!paged.strings.is_empty() || paged.running_name.is_some())
            && self.seen.insert(node.id)
        {
            for (name, text) in &paged.strings {
                Assignments::assign(&mut self.strings, name, text, *at_start);
            }
            if let (Some(name), Some(block)) = (&paged.running_name, &paged.running_block) {
                Assignments::assign(&mut self.running, name, block, *at_start);
            }
        }
        for child in &node.children {
            self.collect(child, at_start);
        }
        if node.frame.height > 0.0 {
            *at_start = false;
        }
    }

    fn advance(&mut self) {
        self.carried_strings
            .extend(self.strings.drain().map(|(name, assignment)| (name, assignment.last)));
        self.carried_running
            .extend(self.running.drain().map(|(name, assignment)| (name, assignment.last)));
    }
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn fill_margins(pages: &mut [LaidPage], labels: &[usize]) -> Result<(), String> {
    let mut margins = Margins::default();
    let total = pages.len();
    for (index, page) in pages.iter_mut().enumerate() {
        margins.collect(&page.node, &mut true);
        let number = labels.get(index).copied().unwrap_or(index + 1);
        if fill_margin_nodes(&mut page.node, &margins, number, total) {
            if page.scale < 1.0 {
                place_page_margins(page)?;
            } else {
                layout_page(&mut page.node, page.width, page.height, Some(page.height))?;
            }
        }
        margins.advance();
    }
    Ok(())
}

fn fill_margin_nodes(node: &mut Node, margins: &Margins, page: usize, total: usize) -> bool {
    if node.paged_flags & (MARGIN | RUNNING) == 0 {
        return false;
    }
    let mut changed = false;
    if let Some(paged) = node.paged.clone()
        && paged.is_margin()
    {
        let mut text = String::new();
        for part in &paged.margin {
            match part {
                MarginPart::Text(value) => text.push_str(value),
                MarginPart::Page(style) => text.push_str(&style.format(page)),
                MarginPart::Pages(style) => text.push_str(&style.format(total)),
                MarginPart::String(name, mode) => {
                    if let Some(value) =
                        Assignments::select(&margins.strings, &margins.carried_strings, name, mode)
                    {
                        text.push_str(value);
                    }
                }
            }
        }
        changed = node.set_page_number_text(&text);
    }
    if let Some(running) = node.paged.as_ref().and_then(|paged| paged.running_margin.as_ref())
        && let Some(block) = Assignments::select(
            &margins.running,
            &margins.carried_running,
            &running.name,
            &running.mode,
        )
    {
        let mut block = (**block).clone();
        block.style.text_align.get_or_insert(running.alignment);
        block.resolve_page_numbers(page, total, false);
        node.children.push_back(block);
        // The margin box's formatting context holds the floats of what it now holds.
        super::float::recount(node);
        node.window_end = node.children.len();
        node.child_scan = super::engine::ChildScan::of(&node.children, &node.style);
        changed = true;
    }
    for child in &mut node.children {
        changed |= fill_margin_nodes(child, margins, page, total);
    }
    if changed {
        node.measured = false;
    }
    changed
}
