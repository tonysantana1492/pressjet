//! Fonts: the embedded faces, faces installed by the deployment and faces sent with a request,
//! and how a family list, a weight and a style resolve to one face.
//!
//! The engine embeds Archivo (400, 600 and 700, upright and italic). Helvetica, Courier and
//! Times-Roman use embedded Liberation faces, regular, bold, italic and bold italic, with line
//! metrics fixed for each standard font. DejaVu Sans is embedded for the characters those lack:
//! arrows, mathematical and technical symbols, check marks, box drawing.
//!
//! A document renders with one catalog: the embedded faces, then the installed ones, then its
//! own. Faces are matched as CSS matches them: the family list in order, then the style, then the
//! weight. A style or weight the family lacks is reported by the layout report; a missing italic
//! is slanted.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ops::Deref;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use harfrust::{Buffer, Direction, Language, Script, ShapeOptions, ShapePlan, ShaperFont, Tag};
use krilla::text::{Font, GlyphId, KrillaGlyph};

use serde_json::Value;
use sha2::{Digest, Sha256};
use skrifa::{MetadataProvider, charmap::Charmap, raw::TableProvider, string::StringId};

/// A font file: embedded in the program, or read from a request, a catalog or the deployment and
/// shared by the faces and PDF fonts made from it. Neither kind is copied when a face loads.
#[derive(Clone)]
enum FontBytes {
    #[cfg(not(all(target_arch = "wasm32", feature = "wasm-font-assets")))]
    Static(&'static [u8]),
    Shared(Arc<[u8]>),
    Program(WebFontProgram),
}

impl AsRef<[u8]> for FontBytes {
    fn as_ref(&self) -> &[u8] {
        match self {
            #[cfg(not(all(target_arch = "wasm32", feature = "wasm-font-assets")))]
            FontBytes::Static(data) => data,
            FontBytes::Shared(data) => data,
            FontBytes::Program(data) => data.as_ref().as_ref(),
        }
    }
}

impl std::ops::Deref for FontBytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        self.as_ref()
    }
}
impl From<Vec<u8>> for FontBytes {
    fn from(data: Vec<u8>) -> Self {
        Self::Program(Arc::new(data))
    }
}
impl From<Arc<[u8]>> for FontBytes {
    fn from(data: Arc<[u8]>) -> Self {
        Self::Shared(data)
    }
}

/// Immutable SFNT storage retained by the shaping and PDF faces.
pub type WebFontProgram = Arc<dyn AsRef<[u8]> + Send + Sync>;
/// Process host hook. Keys include the tenant scope and the entire compressed file.
/// Programs are still checked for licensing, layout limits and document budgets.
pub trait WebFontStore: Sync + Send {
    fn load(
        &self,
        key: [u8; 32],
        decode: &mut dyn FnMut() -> Result<Vec<u8>, String>,
    ) -> Result<WebFontProgram, String>;
}
static STORE: OnceLock<Box<dyn WebFontStore>> = OnceLock::new();
/// Install once at worker startup, before accepting jobs.
pub fn install_web_font_store(store: Box<dyn WebFontStore>) {
    let _ = STORE.set(store);
}

self_cell::self_cell!(
    /// The tables of a face, read from font bytes it owns.
    struct FontFaces {
        owner: FontBytes,

        #[covariant]
        dependent: ShapingFace,
    }
);

struct ShapingFace<'a> {
    metrics: skrifa::FontRef<'a>,
    charmap: Charmap<'a>,
}

/// The most shape plans a face keeps besides its Latin and neutral ones: for other scripts, for
/// right-to-left text and for languages. [`layout_bound`] charges them to the face.
const CACHED_PLANS: usize = 8;

/// An OpenType feature switched on, or to a value, for a whole run: `tnum` 1 is tabular figures,
/// `liga` 0 turns ligatures off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Feature {
    pub tag: [u8; 4],
    pub value: u16,
}

/// What a plan is made for. Plans hold only what the font's tables and the features give these
/// four, never text. Runs without features have an empty list, which allocates nothing.
type PlanKey = (Direction, Option<Script>, Option<Language>, Vec<Feature>);

/// The plans a face keeps for the scripts, directions and languages it shaped most recently,
/// oldest first.
#[derive(Default)]
struct Plans(Mutex<VecDeque<(PlanKey, Arc<ShapePlan>)>>);

impl Plans {
    fn get(&self, key: PlanKey, build: impl FnOnce() -> ShapePlan) -> Arc<ShapePlan> {
        let find = |plans: &VecDeque<(PlanKey, Arc<ShapePlan>)>| {
            plans.iter().find(|(kept, _)| *kept == key).map(|(_, plan)| plan.clone())
        };
        let lock = || self.0.lock().unwrap_or_else(PoisonError::into_inner);

        if let Some(plan) = find(&lock()) {
            return plan;
        }

        // Built without the lock, so other runs of the face are not held up.
        let plan = Arc::new(build());
        let mut plans = lock();

        if let Some(kept) = find(&plans) {
            return kept;
        }
        if plans.len() >= CACHED_PLANS {
            plans.pop_front();
        }
        plans.push_back((key, plan.clone()));

        plan
    }
}

/// Runs of at most this many bytes are shaped in the buffer each thread keeps; longer runs get a
/// buffer of their own, freed with them.
const REUSED_BUFFER_TEXT: usize = 256;
/// A run that comes out with more glyphs than this frees its buffer instead of keeping it, so a
/// thread normally keeps a few dozen KiB. HarfRust lets a short run grow to 65 536 glyphs while it
/// is shaped (256 per character, at least 65 536), and its capacity is not visible: a font that
/// multiplies glyphs and joins them again can leave the kept buffer with up to 131 071 slots of
/// 40 bytes (5 MiB, the vectors grow by doubling), once per thread.
const KEPT_BUFFER_GLYPHS: usize = 1024;

thread_local! {
    /// The empty buffer the next short run on this thread is shaped in.
    static SPARE_BUFFER: Cell<Option<Buffer>> = const { Cell::new(None) };
}

/// A shaped run. Dropping it, however the caller leaves, empties its buffer and gives it back to
/// the thread for the next run when the run was short and shaped to few glyphs.
pub struct ShapedRun {
    glyphs: Option<Buffer>,
    direction: Direction,
    reuse: bool,
}

impl Deref for ShapedRun {
    type Target = Buffer;

    fn deref(&self) -> &Buffer {
        self.glyphs.as_ref().expect("a shaped run holds its glyphs until it is dropped")
    }
}

impl Drop for ShapedRun {
    fn drop(&mut self) {
        let kept = |glyphs: &Buffer| self.reuse && glyphs.len() <= KEPT_BUFFER_GLYPHS;
        if let Some(mut buffer) = self.glyphs.take().filter(kept) {
            buffer.clear();
            let _ = SPARE_BUFFER.try_with(|spare| spare.set(Some(buffer)));
        }
    }
}

/// A font family of the catalog a document renders with: an index into its family names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Family(u16);

impl Family {
    pub const HELVETICA: Family = Family(0);
    const SYMBOLS: Family = Family(4);
    const TRANSPORT: Family = Family(5);

    /// The first family of a CSS-style list (`"Brand, Archivo, sans-serif"`) the catalog of the
    /// current document has, matched without regard to case.
    pub fn from_name(list: &str) -> Option<Family> {
        let fonts = fonts();

        list.split(',').map(|name| name.trim().trim_matches(['"', '\''])).find_map(|name| {
            let key = name.to_ascii_lowercase();
            let key = match key.as_str() {
                "sans-serif" | "system-ui" => "helvetica",
                "serif" => "times-roman",
                "monospace" => "courier",
                "times" | "times new roman" => "times-roman",
                // Metric-compatible stand-ins, as browsers substitute them.
                "arial" => "helvetica",
                "courier new" => "courier",
                other => other,
            };

            fonts
                .families
                .iter()
                .position(|family| family.eq_ignore_ascii_case(key))
                .filter(|index| *index != usize::from(Family::SYMBOLS.0))
                .map(|index| Family(index as u16))
                // The DejaVu Sans the engine embeds for symbols, by its own name, where no font
                // of that name is installed or added: its glyphs, and, with pixel line metrics,
                // its own ascent and descent, as a browser with the same file draws it.
                .or_else(|| (key == "dejavu sans").then_some(Family::SYMBOLS))
        })
    }
}

pub struct Face {
    faces: FontFaces,
    /// The face as HarfRust reads it. It owns a handle to the same bytes and keeps the shaping
    /// data HarfRust builds for them, filled lazily as runs need it.
    shaping: harfrust::Font,
    // Immutable OpenType plans for our two most frequent left-to-right segments.
    latin_plan: OnceLock<ShapePlan>,
    neutral_plan: OnceLock<ShapePlan>,
    /// Plans for the other runs, a few per face.
    plans: Plans,
    pub font: Font,
    pub units_per_em: f32,
    inline_metrics: (f32, f32),
    /// The height of its lowercase letters, a fraction of the em: the OS/2 table's, or half the
    /// em in a face without one.
    x_height: f32,
    /// Distances from the baseline as fractions of the font size; the descent is negative.
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
    /// The ascent, descent (negative) and line gap of the font file itself, as fractions of the
    /// font size, as Chromium reads them on Linux: the typographic metrics of the OS/2 table
    /// when it sets USE_TYPO_METRICS, else hhea's. The standard-14 faces' `ascent` and
    /// `descent` are substitutes; these are what browsers round to whole pixels.
    pub file_metrics: (f32, f32, f32),
    /// The underline's offset from the baseline (negative is below) and thickness, as
    /// fractions of the font size; and the same for a line through the text.
    pub underline: (f32, f32),
    pub strikeout: (f32, f32),
    pub family: Family,
    pub weight: f32,
    pub italic: bool,
    /// Which ASCII characters the face has a glyph for, looked up once when it loads.
    ascii: [bool; 128],
}

/// CSS line metrics without a font lookup, also used by the standalone form editor.
pub(crate) fn inline_descent_for_metrics(
    metrics: (f32, f32),
    units_per_em: f32,
    size: f32,
    line_height: Option<f32>,
) -> f32 {
    const CSS_PIXEL: f32 = 0.75;
    let (ascent, descent) = metrics;
    let scale = size / (units_per_em * CSS_PIXEL);
    let ascent = (ascent * scale).ceil();
    let descent = (-descent * scale).ceil();

    let below = match line_height {
        Some(height) => {
            let pixels = height / CSS_PIXEL;
            let baseline = ((pixels + ascent - descent) / 2.0).floor();
            pixels - baseline
        }
        None => descent,
    };

    below.max(0.0) * CSS_PIXEL
}

impl Face {
    /// A shaper over the face. Making one only borrows what the face already holds.
    fn shaper(&self) -> ShaperFont<'_, 'static> {
        ShaperFont::new(&self.shaping)
    }

    fn charmap(&self) -> &Charmap<'_> {
        &self.faces.borrow_dependent().charmap
    }

    /// The font file the face was read from.
    pub(crate) fn file(&self) -> &[u8] {
        self.faces.borrow_owner().as_ref()
    }

    /// The glyph of a character, if the face has one.
    pub(crate) fn glyph(&self, character: char) -> Option<u16> {
        self.charmap()
            .map(character)
            .and_then(|id| u16::try_from(id.to_u32()).ok())
            .filter(|id| *id != 0)
    }

    pub(crate) fn ink_bounds(&self, id: u16, size: f32) -> Option<[f32; 4]> {
        use skrifa::prelude::{LocationRef, Size};
        let b = self
            .faces
            .borrow_dependent()
            .metrics
            .glyph_metrics(Size::new(size), LocationRef::default())
            .bounds(skrifa::GlyphId::new(id.into()))?;
        Some([b.x_min, -b.y_max, b.x_max, -b.y_min])
    }

    // A PDF font width is in thousandths of an em. TJ positioning is
    // relative to that rounded width, while the writer uses the font units.
    pub(crate) fn nominal_advance(&self, id: u16) -> f32 {
        use skrifa::prelude::{LocationRef, Size};
        self.faces
            .borrow_dependent()
            .metrics
            .glyph_metrics(Size::unscaled(), LocationRef::default())
            .advance_width(skrifa::GlyphId::new(id.into()))
            .unwrap_or_default()
            / self.units_per_em
    }

    pub(crate) fn pdf_advance_residual(&self, id: u16) -> f32 {
        let width = self.nominal_advance(id);
        width - (width * 1000.).round() / 1000.
    }

    pub(crate) fn character_width(&self, character: char, size: f32) -> f32 {
        use skrifa::prelude::{LocationRef, Size};
        let metrics = self.faces.borrow_dependent();
        metrics
            .charmap
            .map(character)
            .and_then(|id| {
                metrics
                    .metrics
                    .glyph_metrics(Size::new(size), LocationRef::default())
                    .advance_width(id)
            })
            .unwrap_or(size * 0.5)
    }

    pub fn space_glyph(&self) -> u32 {
        self.charmap().map(' ').map_or(0, |id| id.to_u32())
    }

    /// Shapes `text` in the given direction, or the one its script runs in, with the text on
    /// either side of it as context.
    fn shape_text(
        &self,
        text: &str,
        direction: Option<Direction>,
        context: Option<(&str, &str)>,
    ) -> ShapedRun {
        self.shape_text_with(text, direction, context, &[])
    }

    /// As [`Face::shape_text`], with the OpenType `features` switched on for the whole text. Only
    /// a run with features builds (and keeps, a few per face) a plan of its own; one without
    /// takes the shared plans.
    fn shape_text_with(
        &self,
        text: &str,
        direction: Option<Direction>,
        context: Option<(&str, &str)>,
        features: &[Feature],
    ) -> ShapedRun {
        let reuse = text.len() <= REUSED_BUFFER_TEXT;
        let spare = if reuse { SPARE_BUFFER.try_with(Cell::take).ok().flatten() } else { None };
        let mut buffer = spare.unwrap_or_default();
        buffer.push_str(text);
        if let Some((before, after)) = context {
            buffer.set_pre_context(before);
            buffer.set_post_context(after);
        }
        if let Some(direction) = direction {
            buffer.set_direction(direction);
        }
        buffer.guess_segment_properties();

        let direction = buffer.direction();
        let script = buffer.script();
        let language = buffer.language().cloned();
        // Plans are made as HarfRust makes them when it is given none.
        let build = || {
            let user: Vec<harfrust::Feature> = features
                .iter()
                .map(|feature| {
                    harfrust::Feature::new(Tag::new(&feature.tag), u32::from(feature.value), ..)
                })
                .collect();
            ShapePlan::new(&self.shaping, direction, script, language.as_ref(), &user)
        };
        let plan;
        let plan = match (direction, script, &language) {
            (Direction::LeftToRight, Some(Script::LATIN), None) if features.is_empty() => {
                self.latin_plan.get_or_init(build)
            }
            (Direction::LeftToRight, None, None) if features.is_empty() => {
                self.neutral_plan.get_or_init(build)
            }
            _ => {
                let key = (direction, script, language.clone(), features.to_vec());
                plan = self.plans.get(key, build);
                &*plan
            }
        };
        let shaper = self.shaper();
        // The plan was made for this buffer's direction, script and language, so HarfRust takes
        // it. Without one it makes the same plan again.
        if harfrust::shape(&shaper, &mut buffer, ShapeOptions::new().plan(Some(plan))).is_err() {
            debug_assert!(false, "a plan made for the run's own properties was refused");
            let _ = harfrust::shape(&shaper, &mut buffer, ShapeOptions::new());
        }

        ShapedRun { glyphs: Some(buffer), direction, reuse }
    }

    /// Replaces the contents of `glyphs` with the shaped `text`.
    pub fn flow_glyphs(&self, text: &str, glyphs: &mut Vec<KrillaGlyph>) {
        let shaped = self.shape_text(text, None, None);
        let rtl = shaped.direction == Direction::RightToLeft;
        let positions = shaped.glyph_positions();
        let mut groups = shaped.glyph_infos().chunk_by(|a, b| a.cluster == b.cluster).peekable();
        glyphs.clear();
        glyphs.reserve(positions.len());
        let mut previous = text.len();
        while let Some(group) = groups.next() {
            let start = group[0].cluster as usize;
            let end = if rtl {
                std::mem::replace(&mut previous, start)
            } else {
                groups.peek().map_or(text.len(), |next| next[0].cluster as usize)
            };
            let offset = glyphs.len();
            let units = self.units_per_em;
            glyphs.extend(group.iter().zip(&positions[offset..]).map(|(info, pos)| {
                KrillaGlyph::new(
                    GlyphId::new(info.glyph_id),
                    pos.x_advance as f32 / units,
                    pos.x_offset as f32 / units,
                    pos.y_offset as f32 / units,
                    pos.y_advance as f32 / units,
                    start..end,
                    None,
                )
            }));
        }
    }

    /// The part of a CSS line box below its baseline, in points. Use the face's
    /// own metrics rather than the standard-PDF metrics used to shape native text.
    pub fn inline_descent(&self, size: f32, line_height: Option<f32>) -> f32 {
        inline_descent_for_metrics(self.inline_metrics, self.units_per_em, size, line_height)
    }

    /// The height of the face's lowercase letters at `size`, in points.
    pub fn x_height(&self, size: f32) -> f32 {
        self.x_height * size
    }

    /// Whether the face has a glyph for the character.
    pub fn covers(&self, character: char) -> bool {
        match self.ascii.get(character as usize) {
            Some(covered) => *covered,
            None => self.charmap().map(character).is_some_and(|id| id.to_u32() != 0),
        }
    }

    fn load(
        data: FontBytes,
        family: Family,
        weight: f32,
        italic: bool,
        standard_metrics: Option<(f32, f32)>,
    ) -> Option<Face> {
        let faces = FontFaces::try_new(data.clone(), |bytes| {
            let metrics = skrifa::FontRef::new(bytes.as_ref()).map_err(|_| ())?;
            let charmap = metrics.charmap();
            Ok::<_, ()>(ShapingFace { metrics, charmap })
        })
        .ok()?;
        let face = faces.borrow_dependent();
        let font = &face.metrics;
        let units_per_em = f32::from(font.head().ok()?.units_per_em());
        if units_per_em == 0.0 {
            return None;
        }
        let hhea = font.hhea().ok()?;
        let ascender = f32::from(hhea.ascender().to_i16());
        let descender = f32::from(hhea.descender().to_i16());

        // As Skia over FreeType: hhea unless OS/2 asks for its typographic metrics. FreeType
        // itself falls back to the typographic metrics when hhea's are both zero.
        let os2 = font.os2().ok();
        let x_height = os2
            .as_ref()
            .and_then(|os2| os2.sx_height())
            .filter(|height| *height > 0)
            // DejaVu Sans Mono lacks OS/2.sxHeight. Use its x outline
            // for vertical-align:middle, including fractional line boxes.
            .map_or(if family == PRINT_MONO { 1120. / 2048. } else { 0.5 }, |height| {
                f32::from(height) / units_per_em
            });
        let typographic = os2.as_ref().map(|os2| {
            (
                f32::from(os2.s_typo_ascender()),
                f32::from(os2.s_typo_descender()),
                f32::from(os2.s_typo_line_gap()),
            )
        });
        let use_typo = os2.as_ref().is_some_and(|os2| {
            os2.fs_selection().contains(skrifa::raw::tables::os2::SelectionFlags::USE_TYPO_METRICS)
        });
        let hhea_metrics = (ascender, descender, f32::from(hhea.line_gap().to_i16()));
        let file_metrics = match typographic {
            Some(typographic) if use_typo || (ascender == 0.0 && descender == 0.0) => typographic,
            _ => hhea_metrics,
        };
        let file_metrics = (
            file_metrics.0 / units_per_em,
            file_metrics.1 / units_per_em,
            file_metrics.2 / units_per_em,
        );

        let (ascent, descent, line_gap) = match standard_metrics {
            Some((ascent, descent)) => (ascent / 1000.0, descent / 1000.0, 0.0),
            None => (
                ascender / units_per_em,
                descender / units_per_em,
                f32::from(hhea.line_gap().to_i16()) / units_per_em,
            ),
        };

        let metrics = |position: i16, thickness: i16| {
            (f32::from(position) / units_per_em, f32::from(thickness).max(1.0) / units_per_em)
        };
        let underline = font.post().ok().map_or((-0.1, 0.05), |post| {
            metrics(post.underline_position().to_i16(), post.underline_thickness().to_i16())
        });
        let strikeout = font
            .os2()
            .ok()
            .map_or((0.3, 0.05), |os2| metrics(os2.y_strikeout_position(), os2.y_strikeout_size()));
        let ascii = std::array::from_fn(|code| {
            face.charmap.map(code as u32).is_some_and(|id| id.to_u32() != 0)
        });
        // The shaper and the PDF font read the same bytes.
        let bytes: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(data);
        let shaping = harfrust::Font::new(bytes.clone(), 0)?;
        let font = Font::new(bytes.into(), 0)?;

        Some(Face {
            faces,
            shaping,
            latin_plan: OnceLock::new(),
            neutral_plan: OnceLock::new(),
            plans: Plans::default(),
            font,
            units_per_em,
            inline_metrics: (ascender, descender),
            x_height,
            ascent,
            descent,
            line_gap,
            file_metrics,
            underline,
            strikeout,
            family,
            weight,
            italic,
            ascii,
        })
    }
}

struct Source {
    family: Family,
    weight: f32,
    italic: bool,
    #[cfg(not(all(target_arch = "wasm32", feature = "wasm-font-assets")))]
    data: &'static [u8],
    #[cfg(all(target_arch = "wasm32", feature = "wasm-font-assets"))]
    asset: (&'static str, usize),
    /// Standard font ascent and descent, in thousandths of an em.
    standard_metrics: Option<(f32, f32)>,
}

/// The embedded family names, in the order of [`Family`] indices. Names match without regard
/// to case.
const BUILT_IN_FAMILIES: [&str; 8] = [
    "Helvetica",
    "Times-Roman",
    "Courier",
    "Archivo",
    "Symbols",
    "PressJet Transport",
    "DejaVu Sans Mono",
    "Noto Sans Arabic",
];
const TIMES: Family = Family(1);
const COURIER: Family = Family(2);
const ARCHIVO: Family = Family(3);

macro_rules! source {
    ($family:expr, $weight:expr, $italic:expr, $file:literal, $metrics:expr $(, $prefix:literal)?) => {
        Source {
            family: $family,
            weight: $weight,
            italic: $italic,
            #[cfg(not(all(target_arch = "wasm32", feature = "wasm-font-assets")))]
            data: include_bytes!(concat!("../fonts/", $($prefix,)? $file)),
            #[cfg(all(target_arch = "wasm32", feature = "wasm-font-assets"))]
            asset: ($file, include_bytes!(concat!("../fonts/", $($prefix,)? $file)).len()),
            standard_metrics: $metrics,
        }
    };
}

const SANS: Option<(f32, f32)> = Some((900.0, -200.0));
const MONO: Option<(f32, f32)> = Some((900.0, -230.0));
const SERIF: Option<(f32, f32)> = Some((900.0, -220.0));

const BUILT_IN_FACES: usize = 22;

/// A static, not a constant, so every face reads the one copy of each file in the program.
static SOURCES: [Source; BUILT_IN_FACES] = [
    source!(ARCHIVO, 400.0, false, "Archivo_400Regular.ttf", None),
    source!(ARCHIVO, 600.0, false, "Archivo_600SemiBold.ttf", None),
    source!(Family::HELVETICA, 400.0, false, "LiberationSans-Regular.ttf", SANS),
    source!(Family::HELVETICA, 700.0, false, "LiberationSans-Bold.ttf", SANS),
    source!(COURIER, 400.0, false, "LiberationMono-Regular.ttf", MONO),
    source!(COURIER, 700.0, false, "LiberationMono-Bold.ttf", MONO),
    source!(TIMES, 400.0, false, "LiberationSerif-Regular.ttf", SERIF),
    source!(TIMES, 700.0, false, "LiberationSerif-Bold.ttf", SERIF),
    // Given the line metrics of Helvetica, so a symbol never makes its line taller.
    source!(Family::SYMBOLS, 400.0, false, "DejaVuSans.ttf", SANS),
    source!(ARCHIVO, 700.0, false, "Archivo_700Bold.ttf", None),
    source!(ARCHIVO, 400.0, true, "Archivo_400Regular_Italic.ttf", None),
    source!(ARCHIVO, 600.0, true, "Archivo_600SemiBold_Italic.ttf", None),
    source!(ARCHIVO, 700.0, true, "Archivo_700Bold_Italic.ttf", None),
    source!(Family::HELVETICA, 400.0, true, "LiberationSans-Italic.ttf", SANS),
    source!(Family::HELVETICA, 700.0, true, "LiberationSans-BoldItalic.ttf", SANS),
    source!(COURIER, 400.0, true, "LiberationMono-Italic.ttf", MONO),
    source!(COURIER, 700.0, true, "LiberationMono-BoldItalic.ttf", MONO),
    source!(TIMES, 400.0, true, "LiberationSerif-Italic.ttf", SERIF),
    source!(TIMES, 700.0, true, "LiberationSerif-BoldItalic.ttf", SERIF),
    source!(Family::TRANSPORT, 400.0, false, "Transport.ttf", SANS),
    source!(PRINT_MONO, 400.0, false, "DejaVuSansMono.ttf", MONO, "browser/"),
    source!(Family(7), 400.0, false, "NotoSansArabic-Regular.ttf", SANS, "browser/"),
];

/// An index into the faces of a document's catalog.
pub type FaceId = usize;

/// The regular and bold faces the flow drawing uses.
pub const ARCHIVO_REGULAR: FaceId = 0;
pub const ARCHIVO_SEMIBOLD: FaceId = 1;
/// DejaVu Sans, followed by the color face for Transport and Map Symbols.
const SYMBOLS_FACE: FaceId = 8;
const PRINT_SERIF_FACE: FaceId = 6;
const TRANSPORT_FACE: FaceId = 19;
const PRINT_MONO: Family = Family(6);
const PRINT_MONO_FACE: FaceId = 20;
const ARABIC_FACE: FaceId = 21;

/// Reuse the lazily loaded browser asset for editable form dictionaries.
pub(crate) fn print_serif_bytes() -> &'static [u8] {
    BUILT_IN.face(PRINT_SERIF_FACE).faces.borrow_owner().as_ref()
}

pub(crate) fn print_mono_bytes() -> &'static [u8] {
    BUILT_IN.face(PRINT_MONO_FACE).faces.borrow_owner().as_ref()
}

/// The faces one document renders with: the embedded ones, by their index in [`SOURCES`], then
/// the installed faces and the document's own.
pub struct Fonts {
    built_in: &'static BuiltIn,
    added: Vec<Arc<Face>>,
    /// Family names as first written: the embedded names, then installed and request ones.
    families: Vec<String>,
}

/// The embedded faces of this process, each read from its file the first time a document uses
/// it, so a document set in one face does not pay for the other files' shaping data.
struct BuiltIn([OnceLock<Arc<Face>>; BUILT_IN_FACES]);

/// The SDK checks the file against its packaged digest before copying it.
/// A missing asset interrupts the call. Never substitute a different face.
#[cfg(all(target_arch = "wasm32", feature = "wasm-font-assets"))]
#[allow(unsafe_code)]
fn load_asset((name, size): (&str, usize)) -> FontBytes {
    #[link(wasm_import_module = "pressjet")]
    unsafe extern "C" {
        fn font(name: *const u8, len: usize, dst: *mut u8, size: usize);
    }
    let mut bytes = vec![0; size];
    // SAFETY: the import reads the static name and fills exactly this owned
    // slice before returning. Neither pointer escapes the call.
    unsafe { font(name.as_ptr(), name.len(), bytes.as_mut_ptr(), size) };
    bytes.into()
}

impl BuiltIn {
    const fn new() -> BuiltIn {
        BuiltIn([const { OnceLock::new() }; BUILT_IN_FACES])
    }

    fn face(&self, index: usize) -> &Arc<Face> {
        self.0[index].get_or_init(|| {
            let source = &SOURCES[index];
            #[cfg(not(all(target_arch = "wasm32", feature = "wasm-font-assets")))]
            let bytes = FontBytes::Static(source.data);
            #[cfg(all(target_arch = "wasm32", feature = "wasm-font-assets"))]
            let bytes = load_asset(source.asset);
            let face = Face::load(
                bytes,
                source.family,
                source.weight,
                source.italic,
                source.standard_metrics,
            );

            Arc::new(face.expect("embedded fonts load"))
        })
    }
}

static BUILT_IN: BuiltIn = BuiltIn::new();

/// A face read from font bytes that are not embedded, before it joins a catalog.
#[derive(Clone)]
struct Added {
    /// The bound on the shaping data its layout tables build, read once when it is accepted.
    layout_bytes: usize,
    family: String,
    weight: f32,
    italic: bool,
    data: FontBytes,
}

/// Faces the deployment installed. Set once, before any rendering, and read once: like the
/// embedded faces they are deployment data shared by every render in the process, whatever its
/// cache scope, and never enter the request-font cache.
static INSTALLED: OnceLock<Installed> = OnceLock::new();

/// The installed faces, with the family list every catalog starts from.
struct Installed {
    added: Vec<Added>,
    /// The embedded family names, then those the installed faces add, as a catalog lists them.
    families: Vec<String>,
    /// The family each face of `added` is registered under, an index into `families`.
    family_of: Vec<Family>,
    /// The faces of `added`, in order, read when the first catalog needs them, so a process that
    /// installs fonts without rendering (the server) does not keep their shaping data.
    faces: OnceLock<Vec<Arc<Face>>>,
}

impl Installed {
    fn load(added: Vec<Added>) -> Result<Installed, String> {
        let mut families: Vec<String> =
            BUILT_IN_FAMILIES.iter().map(|name| (*name).to_owned()).collect();
        let mut family_of = Vec::with_capacity(added.len());

        for face in &added {
            let family = family_index(&mut families, &face.family)?;

            // Every face must also load for shaping and PDF writing.
            face.load(family).ok_or("a font could not be read")?;
            family_of.push(family);
        }

        Ok(Installed { added, families, family_of, faces: OnceLock::new() })
    }

    fn faces(&self) -> &[Arc<Face>] {
        self.faces.get_or_init(|| {
            let faces = self.added.iter().zip(&self.family_of);

            faces
                .map(|(face, family)| Arc::new(face.load(*family).expect("installed fonts load")))
                .collect()
        })
    }
}

impl Added {
    fn load(&self, family: Family) -> Option<Face> {
        Face::load(self.data.clone(), family, self.weight, self.italic, None)
    }
}

/// The family `name` is registered under in a catalog listing `families`, matched without regard
/// to case, and added at the end as first written when it is new.
fn family_index(families: &mut Vec<String>, name: &str) -> Result<Family, String> {
    let index =
        families.iter().position(|family| family.eq_ignore_ascii_case(name)).unwrap_or_else(|| {
            families.push(name.to_owned());
            families.len() - 1
        });

    Ok(Family(u16::try_from(index).map_err(|_| "too many font families")?))
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<Fonts>>> = const { RefCell::new(None) };
}

/// The catalog of the document being rendered on this thread, or of the embedded and installed
/// faces outside a render.
pub fn fonts() -> Rc<Fonts> {
    CURRENT.with(|current| {
        current
            .borrow_mut()
            .get_or_insert_with(|| Rc::new(Fonts::new(&[]).expect("embedded fonts")))
            .clone()
    })
}

/// Immutable, caller-owned font data that can be reused across requests.
#[derive(Default)]
pub struct FontCatalog {
    faces: Vec<Added>,
    bytes: usize,
    /// The shaping data its faces may build together (see [`MAXIMUM_REQUEST_LAYOUT_BYTES`]).
    layout_bytes: usize,
}

impl FontCatalog {
    /// Validates and stores one face, returning its effective family name.
    pub fn add(
        &mut self,
        bytes: Vec<u8>,
        family: Option<&str>,
        weight: Option<f32>,
        italic: Option<bool>,
    ) -> Result<String, String> {
        let size = self
            .bytes
            .checked_add(bytes.len())
            .filter(|total| *total <= MAXIMUM_REQUEST_FONT_BYTES)
            .ok_or("fonts exceed 24 MiB")?;
        if self.faces.len() >= MAXIMUM_REQUEST_FACES {
            return Err(format!("at most {MAXIMUM_REQUEST_FACES} fonts per request"));
        }
        if weight.is_some_and(|weight| !(1.0..=1000.0).contains(&weight)) {
            return Err("font weight is a number from 1 to 1000".into());
        }
        let face = read_added(bytes, family, weight, italic)?;
        let layout_bytes = self.layout_bytes + face.layout_bytes;
        if layout_bytes > MAXIMUM_REQUEST_LAYOUT_BYTES {
            return Err("fonts need more than 64 MiB of shaping data".into());
        }
        let family = face.family.clone();
        self.faces.push(face);
        self.bytes = size;
        self.layout_bytes = layout_bytes;
        Ok(family)
    }

    /// Returns the total size of the registered font programs.
    pub fn byte_len(&self) -> usize {
        self.bytes
    }

    /// Returns the family names of the faces added to this catalog.
    pub fn families(&self) -> impl Iterator<Item = &str> {
        self.faces.iter().map(|face| face.family.as_str())
    }
}

/// Runs `render` with the request font catalog and restores the previous context.
pub fn with_request_fonts<T>(
    extra: Option<&Value>,
    render: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    with_font_catalog(None, extra, render)
}

/// Runs `render` as [`with_request_fonts`] does with fonts the caller hands over: their JSON is
/// released once the faces are read, before `render` starts.
pub(crate) fn with_owned_request_fonts<T>(
    extra: Option<Value>,
    render: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let added =
        crate::inspect::span(crate::inspect::Phase::Fonts, || read_request_fonts(extra.as_ref()))?;

    drop(extra);
    with_added_fonts(None, added, render)
}

pub(crate) fn with_font_catalog<T>(
    catalog: Option<&FontCatalog>,
    extra: Option<&Value>,
    render: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let added = crate::inspect::span(crate::inspect::Phase::Fonts, || read_request_fonts(extra))?;

    with_added_fonts(catalog, added, render)
}

fn with_added_fonts<T>(
    catalog: Option<&FontCatalog>,
    mut added: Vec<Added>,
    render: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let catalog = crate::inspect::span(crate::inspect::Phase::Fonts, || {
        if let Some(catalog) = catalog {
            if added.len() + catalog.faces.len() > MAXIMUM_REQUEST_FACES {
                return Err(format!("at most {MAXIMUM_REQUEST_FACES} fonts per request"));
            }
            if catalog.bytes + added.iter().map(|face| face.data.len()).sum::<usize>()
                > MAXIMUM_REQUEST_FONT_BYTES
            {
                return Err("fonts exceed 24 MiB".into());
            }
            if catalog.layout_bytes + added.iter().map(|face| face.layout_bytes).sum::<usize>()
                > MAXIMUM_REQUEST_LAYOUT_BYTES
            {
                return Err("fonts need more than 64 MiB of shaping data".into());
            }
            added.extend(catalog.faces.iter().cloned());
        }
        Fonts::new(&added).map(Rc::new)
    })?;

    // Restore the caller's catalog on errors, nested calls, and unwinding in an embedding app.
    struct Restore(Option<Rc<Fonts>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.with(|current| current.replace(self.0.take()));
        }
    }
    let _restore = Restore(CURRENT.with(|current| current.replace(Some(catalog))));
    render()
}

impl Fonts {
    fn new(request: &[Added]) -> Result<Fonts, String> {
        Fonts::with_built_in(&BUILT_IN, INSTALLED.get(), request)
    }

    /// A catalog of the embedded faces, the installed ones (shared, never re-read) and the
    /// request's own (read through the request-font cache of the current cache scope).
    fn with_built_in(
        built_in: &'static BuiltIn,
        installed: Option<&Installed>,
        request: &[Added],
    ) -> Result<Fonts, String> {
        let (mut families, mut added_faces) = match installed {
            Some(installed) => (installed.families.clone(), installed.faces().to_vec()),
            None => (BUILT_IN_FAMILIES.iter().map(|name| (*name).to_owned()).collect(), Vec::new()),
        };

        for added in request {
            let family = family_index(&mut families, &added.family)?;

            added_faces.push(cached_face(
                &added.data,
                added.layout_bytes,
                family,
                added.weight,
                added.italic,
            )?);
        }

        Ok(Fonts { built_in, added: added_faces, families })
    }

    /// The face, read from its file first if it is an embedded face no document has used yet.
    fn loaded(&self, id: FaceId) -> &Arc<Face> {
        match id.checked_sub(BUILT_IN_FACES) {
            None => self.built_in.face(id),
            Some(added) => &self.added[added],
        }
    }

    /// The family, weight and style a face is registered under, without reading it.
    /// The family, weight and italic a face was registered with.
    pub fn face_style(&self, id: FaceId) -> (Family, f32, bool) {
        self.style(id)
    }

    fn style(&self, id: FaceId) -> (Family, f32, bool) {
        match id.checked_sub(BUILT_IN_FACES) {
            None => (SOURCES[id].family, SOURCES[id].weight, SOURCES[id].italic),
            Some(added) => {
                let face = &self.added[added];
                (face.family, face.weight, face.italic)
            }
        }
    }

    pub fn face(&self, id: FaceId) -> Arc<Face> {
        self.loaded(id).clone()
    }

    /// The name of a family as first written: the embedded name, or that of the first installed
    /// or request face of the family.
    pub fn family_name(&self, family: Family) -> &str {
        self.families.get(usize::from(family.0)).map_or("", String::as_str)
    }

    /// Records that shaping set text in `id`, when an inspected render is running. Callers check
    /// [`crate::inspect::is_on`] first, so an ordinary render does no work here.
    pub(crate) fn note_use(&self, id: FaceId) {
        if crate::inspect::is_on() {
            crate::inspect::note_face(id);
        }
    }

    /// How the inspection report names a face: its family, weight, style and where it came from.
    pub(crate) fn face_use(&self, id: FaceId) -> crate::inspect::FontUse {
        let (family, weight, italic) = self.style(id);
        let installed = INSTALLED.get().map_or(0, |installed| installed.added.len());
        let source = if id < BUILT_IN_FACES {
            crate::inspect::FontSource::BuiltIn
        } else if id < BUILT_IN_FACES + installed {
            crate::inspect::FontSource::Installed
        } else {
            crate::inspect::FontSource::Request
        };

        crate::inspect::FontUse {
            family: self.family_name(family).to_owned(),
            weight,
            italic,
            source,
        }
    }

    /// The face that draws `character` for text set in `face`: that face when it has the glyph,
    /// or else Helvetica's face of the same weight and style, then the symbol faces. `None` when
    /// no face can draw it.
    pub fn face_for(&self, face: FaceId, character: char) -> Option<FaceId> {
        if self.loaded(face).covers(character) {
            return Some(face);
        }

        let (_, weight, italic) = self.style(face);
        let (sans, _) = self.resolve(Family::HELVETICA, weight, italic);

        [sans, SYMBOLS_FACE]
            .into_iter()
            .find(|candidate| self.loaded(*candidate).covers(character))
            .or_else(|| {
                // Avoid loading another font for unrelated missing characters.
                (matches!(character, '\u{1f680}'..='\u{1f6ff}')
                    && self.loaded(TRANSPORT_FACE).covers(character))
                .then_some(TRANSPORT_FACE)
            })
    }

    /// Linux sans-serif print uses Noto Sans Arabic for missing Arabic
    /// glyphs. Respect an author-supplied face whenever it covers the text.
    pub(crate) fn print_face_for(&self, face: FaceId, character: char) -> Option<FaceId> {
        if matches!(character, '\u{0600}'..='\u{06ff}' | '\u{0750}'..='\u{077f}' | '\u{08a0}'..='\u{08ff}')
            && !self.loaded(face).covers(character)
            && self.loaded(ARABIC_FACE).covers(character)
        {
            Some(ARABIC_FACE)
        } else {
            self.face_for(face, character)
        }
    }

    /// The weight the face was registered with.
    pub fn weight(&self, id: FaceId) -> f32 {
        self.style(id).1
    }

    /// Shapes left-to-right text in one face.
    pub fn shape(&self, face_id: FaceId, text: &str) -> ShapedRun {
        self.shape_with(face_id, text, &[])
    }

    /// Shapes left-to-right text in one face with OpenType `features` switched on.
    pub fn shape_with(&self, face_id: FaceId, text: &str, features: &[Feature]) -> ShapedRun {
        self.shape_run(face_id, text, false, None, features)
    }

    pub fn shape_run(
        &self,
        face_id: FaceId,
        text: &str,
        rtl: bool,
        context: Option<(&str, &str)>,
        features: &[Feature],
    ) -> ShapedRun {
        let direction = if rtl { Direction::RightToLeft } else { Direction::LeftToRight };
        self.loaded(face_id).shape_text_with(text, Some(direction), context, features)
    }

    /// Selects a face as CSS font matching does: the style first (an italic face, else an
    /// upright one to slant), then the weight by the CSS fallback rules. Also says whether the
    /// face must be slanted because the family has no italic.
    pub fn resolve(&self, family: Family, weight: f32, italic: bool) -> (FaceId, bool) {
        let of_family = || {
            (0..BUILT_IN_FACES + self.added.len())
                .map(|id| (id, self.style(id)))
                .filter(|(_, (of, _, _))| *of == family)
        };
        let has_italic = of_family().any(|(_, (_, _, italic))| italic);
        let style = italic && has_italic;
        let mut candidates: Vec<(FaceId, f32)> = of_family()
            .filter(|(_, (_, _, italic))| *italic == style)
            .map(|(id, (_, weight, _))| (id, weight))
            .collect();

        // Later faces of the same weight (installed or sent with the request) win.
        candidates.reverse();
        candidates.sort_by(|a, b| a.1.total_cmp(&b.1));
        candidates.dedup_by(|later, earlier| later.1 == earlier.1);

        let chosen = choose_weight(&candidates, weight).unwrap_or(2);

        (chosen, italic && !has_italic)
    }
}

/// The CSS weight-matching rule over faces sorted by weight.
fn choose_weight(candidates: &[(FaceId, f32)], weight: f32) -> Option<FaceId> {
    if let Some((id, _)) = candidates.iter().find(|(_, candidate)| *candidate == weight) {
        return Some(*id);
    }

    let lighter = candidates.iter().rfind(|(_, candidate)| *candidate < weight);
    let heavier = candidates.iter().find(|(_, candidate)| *candidate > weight);

    let chosen = if (400.0..=500.0).contains(&weight) {
        candidates
            .iter()
            .find(|(_, candidate)| *candidate >= weight && *candidate <= 500.0)
            .or(lighter)
            .or_else(|| candidates.iter().find(|(_, candidate)| *candidate > 500.0))
    } else if weight < 400.0 {
        lighter.or(heavier)
    } else {
        heavier.or(lighter)
    };

    chosen.or(candidates.first()).map(|(id, _)| *id)
}

const MAXIMUM_REQUEST_FACES: usize = 32;
const MAXIMUM_FACE_BYTES: usize = 8 * 1024 * 1024;
const MAXIMUM_REQUEST_FONT_BYTES: usize = 24 * 1024 * 1024;
/// The most shaping data one render's own faces may build together, summing each face's
/// [`layout_bound`]: the request's faces and those of a [`FontCatalog`] it renders with. Installed
/// faces do not count. The largest real faces measured, Noto Serif Tibetan, need under 2 MiB each
/// (1.63 MiB); of the 302 faces of the Noto families measured (CJK collections included), the 108
/// largest fit together, so any 32 of them, the most a request may send, do.
const MAXIMUM_REQUEST_LAYOUT_BYTES: usize = 64 << 20;
const CACHED_FACES: usize = 64;
/// The most memory the request-font cache keeps, in charged bytes (see [`face_cost`]).
const CACHED_FACE_BYTES: usize = 48 << 20;

/// A request face by the cache scope of the render that loaded it (see
/// [`crate::with_cache_scope`]), the digest of its bytes, and the family, weight and style it is
/// registered under. Embedded and installed faces are not keyed: every render shares them.
type FaceKey = ([u8; 8], [u8; 32], u16, u32, bool);

/// What a cached face holds for as long as it stays cached: the font file once (the parsed face
/// and the PDF font borrow it rather than copy it) plus the most shaping data the shaper can
/// build from the file's layout tables (see [`layout_bound`]), which is not proportional to the
/// file's length.
fn face_cost(data: &[u8], layout_bytes: usize) -> usize {
    data.len().saturating_add(layout_bytes)
}

// What HarfRust 0.16.2 builds for a face and keeps for the face's life, from the sizes of its
// types (`size_of` on 64-bit targets) and from how it builds them. It builds the data as runs need
// it; the bound assumes all of it is built. Every allocation is also charged `ALLOCATION_BYTES`,
// the most a glibc or dlmalloc chunk adds to a request (an 8-byte header, 16-byte alignment and a
// 32-byte minimum). The sizes are tied to that version: `layout_bound_covers_what_the_shaper_builds`
// measures the real allocations and fails when an upgrade makes them too small.
const ALLOCATION_BYTES: usize = 32;
// What any face keeps for shaping whatever its tables: HarfRust's view of the font (2 280 bytes),
// its layout cache (2 056 bytes, with its character map and glyph class caches), the allocation
// budget it shares between GSUB, GPOS and GDEF, and the boxed caches of the four AAT tables with
// their four vectors each. Measured at 4.6 to 5.3 KiB before lookups, charged at 8 KiB.
const FACE_LAYOUT_BYTES: usize = 8 << 10;
// GSUB and GPOS keep a 16-byte slot for every lookup of their lookup lists and, for each lookup
// built, its 120-byte parsed form and a vector of 224 bytes per subtable its header counts.
const LOOKUP_SLOT_BYTES: usize = 16;
const LOOKUP_BYTES: usize = 120;
const SUBTABLE_BYTES: usize = 224;
// Pair class, mark attachment and class context subtables box their data, of 144 bytes at most.
const BOXED_SUBTABLE_BYTES: usize = 144;
// The first `CACHED_SUBTABLES` subtables of a lookup get a 512-byte glyph cache for their
// coverage, and pair class and class context subtables two more for glyph classes.
const CACHED_SUBTABLES: usize = 8;
const GLYPH_CACHE_BYTES: usize = 512;
// Per entry of the arrays a subtable keeps: a 24-byte digest per pair set, an 8-byte digest per
// class rule set and a 24-byte coverage per position of a context up to `CACHED_CONTEXT` long
// (longer ones are read in place).
const PAIR_SET_BYTES: usize = 24;
const RULE_SET_BYTES: usize = 8;
const CONTEXT_COVERAGE_BYTES: usize = 24;
const CACHED_CONTEXT: usize = 64;
// The most allocations one subtable makes: a class context boxes its data and allocates its rule
// set digests, its class caches and a coverage cache, and a coverage context allocates three
// arrays of coverages and a coverage cache. Past the first `CACHED_SUBTABLES`, one fewer.
const SUBTABLE_ALLOCATIONS: usize = 4;
// GDEF keeps 96 bytes per mark glyph set.
const MARK_SET_BYTES: usize = 96;
// HarfRust charges the GSUB, GPOS and GDEF data it builds to a budget of 256 bytes per byte of
// those tables, at least 4 MiB and at most 128 MiB, and builds no lookup past it.
const LAYOUT_BUDGET_PER_BYTE: usize = 256;
const MINIMUM_LAYOUT_BUDGET: usize = 4 << 20;
const MAXIMUM_LAYOUT_BUDGET: usize = 128 << 20;
// `kern`, `kerx`, `morx` and `mort` keep per subtable its cache (808 bytes at most, a `morx` one)
// and a 12-byte descriptor in vectors that may hold twice as many, a boxed 512-byte class cache, a
// boxed 512-byte pair filter, and two glyph sets. The glyph ids a set holds reach 131 070 (a first
// glyph plus an index, both 16-bit), which takes at most 256 pages of 72 bytes and 256 page index
// entries of 8 bytes (see `safe_to_break_bytes` for the rest).
const AAT_SUBTABLE_BYTES: usize =
    2 * (808 + 12) + 2 * (512 + ALLOCATION_BYTES) + 2 * (256 * (72 + 8) + 2 * ALLOCATION_BYTES);
// A shape plan keeps one entry (12 bytes, up to twice that while its vector grows) for every
// lookup index its features list, and the required feature of a language system is added again
// when the feature tags found it too, so an index may be kept twice. It keeps a list of flags for
// each `morx` or `mort` chain (24 bytes in a vector that may hold twice as many, and ranges of
// 12 bytes allocated for four), an entry for each feature its script's shaper asks for and the
// font has (a few dozen of 48 bytes at most), its stages and its shaper's data, which for Arabic
// text in a font without Arabic features holds the fallback lookups HarfRust makes up. Measured
// at 5.4 KiB for those (DejaVu Sans without its GSUB) and at most 3.2 KiB otherwise (the Noto
// families, 26 scripts in both directions), charged at 16 KiB with the entries counted apart. A
// face keeps two plans and up to `CACHED_PLANS` more.
const PLAN_ENTRY_BYTES: usize = 2 * 2 * 12;
const PLAN_CHAIN_BYTES: usize = 2 * 24 + 4 * 12 + ALLOCATION_BYTES;
const PLAN_BYTES: usize = 16 << 10;
const FACE_PLANS: usize = 2 + CACHED_PLANS;

/// The most subtables (and chains) of `kern`, `kerx`, `morx` and `mort` a font may have.
const MAXIMUM_AAT_SUBTABLES: usize = 256;
/// The most lookup indices all the features of a font may list together, which also bounds the
/// work of building a shape plan. Every feature record, variation record, substitution and lookup
/// condition counts for at least one, so walking them is bounded too.
const MAXIMUM_FEATURE_LOOKUPS: usize = 16_384;
/// The most feature variation records, or lookup variation records, one of GSUB and GPOS may have.
const MAXIMUM_FEATURE_VARIATIONS: usize = 4_096;

/// The safe-to-break data of a state machine subtable, which its table keeps in two vectors that
/// may hold twice as much: 4 bytes per class and a bit per state past the 64th.
fn safe_to_break_bytes(classes: usize, states: usize) -> usize {
    2 * (4 * classes + 8 * states.min(1 << 16).saturating_sub(64).div_ceil(64))
}

/// What a font's layout tables ask the shaper to build besides its lookups.
struct LayoutCounts {
    /// The subtables and chains of the AAT tables.
    aat: usize,
    /// The bytes their caches may take.
    aat_bytes: usize,
    /// The chains of `morx` and `mort`, each with flags in every plan.
    chains: usize,
    /// The lookup indices listed by all GSUB and GPOS features, shared feature tables, feature
    /// variations and lookup variations included.
    entries: usize,
}

/// Counts what a font's layout tables ask the shaper to build besides its lookups. Counting stops
/// at the first limit passed, so the work is bounded however the tables point at each other.
fn layout_counts(font: &skrifa::FontRef) -> Result<LayoutCounts, String> {
    use skrifa::raw::{FontData, Offset, TableProvider};

    let mut counts = LayoutCounts { aat: 0, aat_bytes: 0, chains: 0, entries: 0 };
    let subtable = |counts: &mut LayoutCounts, table: &str, bytes: usize| {
        counts.aat += 1;
        counts.aat_bytes = counts.aat_bytes.saturating_add(bytes);

        if counts.aat > MAXIMUM_AAT_SUBTABLES {
            Err(format!("the font's {table} table has more than {MAXIMUM_AAT_SUBTABLES} subtables"))
        } else {
            Ok(())
        }
    };

    // A legacy state machine has at most 256 classes; how many states the cells of a `kern` one
    // hold is not bounded by its subtable, so it is charged the most.
    let legacy = AAT_SUBTABLE_BYTES + safe_to_break_bytes(256, 1 << 16);

    if let Ok(kern) = font.kern() {
        for _ in kern.subtables() {
            subtable(&mut counts, "kern", legacy)?;
        }
    }

    // An extended state machine has at most a class and a state per two bytes of its subtable.
    let extended =
        |len: usize| AAT_SUBTABLE_BYTES + safe_to_break_bytes((len / 2).clamp(2, 1 << 16), len / 2);

    if let Ok(kerx) = font.kerx() {
        for table in kerx.subtables().iter() {
            let len = table.map_or(0, |table| table.offset_data().len());
            subtable(&mut counts, "kerx", extended(len))?;
        }
    }

    if let Ok(morx) = font.morx() {
        for chain in morx.chains().iter() {
            subtable(&mut counts, "morx", 0)?;
            counts.chains += 1;

            let Ok(chain) = chain else { continue };

            for table in chain.subtables().iter() {
                let len = table.map_or(0, |table| table.offset_data().len());
                subtable(&mut counts, "morx", extended(len))?;
            }
        }
    }

    if let Ok(mort) = font.mort() {
        for chain in mort.chains().iter() {
            subtable(&mut counts, "mort", 0)?;
            counts.chains += 1;

            let Ok(chain) = chain else { continue };

            for table in chain.subtables().iter() {
                // A legacy state machine whose cells are bytes of its subtable.
                let len = table.map_or(0, |table| table.offset_data().len());
                subtable(&mut counts, "mort", AAT_SUBTABLE_BYTES + safe_to_break_bytes(256, len))?;
            }
        }
    }

    // The number of lookup indices of the Feature table `offset` bytes into `data`, and one for
    // the entry that names it.
    let indices = |data: FontData, offset: usize| {
        1 + data
            .split_off(offset)
            .and_then(|feature| feature.read_at::<u16>(2).ok())
            .map_or(0, usize::from)
    };

    macro_rules! features {
        ($table:expr, $name:literal) => {
            if let Ok(table) = $table {
                let too_many = || {
                    format!(
                        "the font's {} features list more than {MAXIMUM_FEATURE_LOOKUPS} lookup \
                         indices",
                        $name
                    )
                };
                let too_many_variations = || {
                    format!(
                        "the font's {} FeatureVariations table has more than \
                         {MAXIMUM_FEATURE_VARIATIONS} records",
                        $name
                    )
                };

                if let Ok(list) = table.feature_list() {
                    for record in list.feature_records() {
                        counts.entries +=
                            indices(list.offset_data(), record.feature_offset().to_usize());

                        if counts.entries > MAXIMUM_FEATURE_LOOKUPS {
                            return Err(too_many());
                        }
                    }
                }

                if let Some(Ok(variations)) = table.feature_variations() {
                    if variations.feature_variation_record_count() as usize
                        > MAXIMUM_FEATURE_VARIATIONS
                    {
                        return Err(too_many_variations());
                    }

                    for record in variations.feature_variation_records() {
                        counts.entries += 1;

                        let Some(Ok(substitution)) =
                            record.feature_table_substitution(variations.offset_data())
                        else {
                            continue;
                        };

                        for alternate in substitution.substitutions() {
                            counts.entries += indices(
                                substitution.offset_data(),
                                alternate.alternate_feature_offset().to_usize(),
                            );

                            if counts.entries > MAXIMUM_FEATURE_LOOKUPS {
                                return Err(too_many());
                            }
                        }

                        if counts.entries > MAXIMUM_FEATURE_LOOKUPS {
                            return Err(too_many());
                        }
                    }

                    // Lookup variations add the lookups of their condition records to a
                    // feature's.
                    let records = variations.lookup_variation_records().unwrap_or_default();

                    if records.len() > MAXIMUM_FEATURE_VARIATIONS {
                        return Err(too_many_variations());
                    }

                    for record in records {
                        counts.entries += 1;

                        let Ok(lookups) = record.feature_lookups(variations.offset_data()) else {
                            continue;
                        };

                        for condition in lookups.lookup_condition_records() {
                            counts.entries += 1 + condition
                                .lookup_index_list(lookups.offset_data())
                                .map_or(0, |list| usize::from(list.lookup_index_count()));

                            if counts.entries > MAXIMUM_FEATURE_LOOKUPS {
                                return Err(too_many());
                            }
                        }

                        if counts.entries > MAXIMUM_FEATURE_LOOKUPS {
                            return Err(too_many());
                        }
                    }
                }
            }
        };
    }

    features!(font.gsub(), "GSUB");
    features!(font.gpos(), "GPOS");

    Ok(counts)
}

/// The largest layout tables whose shaping data a font may make the shaper build, in bytes. Real
/// fonts use under a ninth of it: of 302 Noto faces (CJK collections included), the largest bounds
/// are Noto Serif Tibetan 1.63 MiB, Noto Sans and Serif CJK 1.31 MiB, Noto Sans Syriac 1.16 MiB
/// and Noto Serif Devanagari 1.09 MiB, with the plans of `FACE_PLANS` charged
/// (`layout_bounds_of_real_fonts` measures them).
const MAXIMUM_LAYOUT_BYTES: usize = 16 << 20;

const LAYOUT_TOO_LARGE: &str = "the font's layout tables are too large";

/// What HarfRust allocates for a face's GSUB, GPOS and GDEF data: the bytes it charges to its
/// budget, and how many allocations hold them.
#[derive(Default)]
struct LayoutHeap {
    bytes: usize,
    allocations: usize,
    /// HarfRust's budget for the face.
    budget: usize,
}

impl LayoutHeap {
    fn alloc(&mut self, bytes: usize) {
        if bytes > 0 {
            self.bytes = self.bytes.saturating_add(bytes);
            self.allocations = self.allocations.saturating_add(1);
        }
    }

    /// At most what the allocations take: no more bytes than the budget lets HarfRust build, and
    /// what the allocator adds to each.
    fn total(&self) -> usize {
        self.bytes
            .min(self.budget)
            .saturating_add(self.allocations.saturating_mul(ALLOCATION_BYTES))
    }

    fn check(&self) -> Result<(), String> {
        if self.total() > MAXIMUM_LAYOUT_BYTES { Err(LAYOUT_TOO_LARGE.into()) } else { Ok(()) }
    }

    /// Adds what HarfRust builds for every lookup of a GSUB (`is_subst`) or GPOS lookup list, each
    /// as often as the list names it.
    fn lookups<'a, T: skrifa::raw::FontRead<'a, Args = ()> + 'a>(
        &mut self,
        list: &skrifa::raw::tables::layout::SelectedLookupList<'a, T>,
        is_subst: bool,
    ) -> Result<(), String> {
        use skrifa::raw::tables::layout::SelectedLookupList;

        let data = list.offset_data();
        self.alloc(usize::from(list.lookup_count()) * LOOKUP_SLOT_BYTES);

        match list {
            SelectedLookupList::Original(list) => {
                for offset in list.lookup_offsets() {
                    self.lookup(data, offset.get().to_u32() as usize, is_subst)?;
                }
            }
            SelectedLookupList::Extended(list) => {
                for offset in list.lookup_offsets() {
                    self.lookup(data, offset.get().to_u32() as usize, is_subst)?;
                }
            }
        }

        self.check()
    }

    /// Adds what HarfRust builds for the lookup `offset` bytes into `data`, read as it reads it:
    /// with a subtable slot for every offset of its header, whatever its type.
    fn lookup(
        &mut self,
        data: skrifa::raw::FontData,
        offset: usize,
        is_subst: bool,
    ) -> Result<(), String> {
        use skrifa::raw::FontRead;
        use skrifa::raw::tables::layout::Lookup;

        let Some(Ok(lookup)) = data.split_off(offset).map(Lookup::<()>::read) else {
            return Ok(());
        };
        let count = usize::from(lookup.sub_table_count());
        self.alloc(LOOKUP_BYTES);
        self.alloc(count * SUBTABLE_BYTES);

        // Past the budget only the allocations add to the bound, so the subtables need not be
        // read: the most a subtable of the lookup's type makes.
        if self.bytes >= self.budget {
            let (first, rest) = match (is_subst, lookup.lookup_type()) {
                (true, 1..=3) | (false, 1 | 3) => (0, 0),
                (true, 4) => (1, 0),
                (true, 8) | (false, 4..=6) => (2, 2),
                (false, 2) => (3, 1),
                (true, 5..=7) | (false, 7..=9) => (SUBTABLE_ALLOCATIONS, SUBTABLE_ALLOCATIONS - 1),
                _ => (0, 0),
            };
            let cached = count.min(CACHED_SUBTABLES);
            let allocations = cached * first + (count - cached) * rest;
            self.allocations = self.allocations.saturating_add(allocations);
            return self.check();
        }

        for (index, subtable) in lookup.subtable_offsets().iter().enumerate() {
            let Some(at) = offset.checked_add(subtable.get().to_u32() as usize) else {
                continue;
            };
            self.subtable(data, at, is_subst, lookup.lookup_type(), index < CACHED_SUBTABLES, true);
            self.check()?;
        }

        Ok(())
    }

    /// Adds what HarfRust builds for a subtable of a lookup of `kind`, `at` bytes into `data`,
    /// following an extension once. `cached` subtables get glyph caches.
    fn subtable(
        &mut self,
        data: skrifa::raw::FontData,
        at: usize,
        is_subst: bool,
        kind: u16,
        cached: bool,
        extension: bool,
    ) {
        use skrifa::raw::FontRead;
        use skrifa::raw::tables::gpos::PairPos;
        use skrifa::raw::tables::gsub::ReverseChainSingleSubst;
        use skrifa::raw::tables::layout::{ChainedSequenceContext, SequenceContext};

        let Some(table) = data.split_off(at) else { return };
        let caches = |heap: &mut Self, bytes: usize| {
            if cached {
                heap.alloc(bytes);
            }
        };
        // A coverage per context position, kept for contexts up to `CACHED_CONTEXT` long.
        let contexts = |heap: &mut Self, lengths: &[u16]| {
            for &length in lengths {
                heap.alloc(usize::from(length).min(CACHED_CONTEXT) * CONTEXT_COVERAGE_BYTES);
            }
        };
        // Its data, a digest per rule set, two class caches and a coverage cache.
        let classes = |heap: &mut Self, sets: usize| {
            heap.alloc(BOXED_SUBTABLE_BYTES);
            heap.alloc(sets.saturating_mul(RULE_SET_BYTES));
            caches(heap, 2 * GLYPH_CACHE_BYTES);
            caches(heap, GLYPH_CACHE_BYTES);
        };

        match (is_subst, kind) {
            (true, 7) | (false, 9) if extension => {
                let (Ok(kind), Ok(offset)) = (table.read_at::<u16>(2), table.read_at::<u32>(4))
                else {
                    return;
                };
                if let Some(at) = at.checked_add(offset as usize) {
                    self.subtable(data, at, is_subst, kind, cached, false);
                }
            }
            (true, 4) => caches(self, GLYPH_CACHE_BYTES),
            (true, 8) => match ReverseChainSingleSubst::read(table) {
                Ok(ReverseChainSingleSubst::Format1(table)) => {
                    contexts(self, &[table.backtrack_glyph_count(), table.lookahead_glyph_count()]);
                }
                Ok(ReverseChainSingleSubst::Format2(table)) => {
                    contexts(self, &[table.backtrack_glyph_count(), table.lookahead_glyph_count()]);
                }
                Err(_) => {}
            },
            (false, 2) => match PairPos::read(table) {
                Ok(PairPos::Format1(table)) => {
                    self.alloc(usize::from(table.pair_set_count()) * PAIR_SET_BYTES);
                    caches(self, GLYPH_CACHE_BYTES);
                }
                Ok(PairPos::Format3(table)) => {
                    self.alloc((table.pair_set_count().to_u32() as usize) * PAIR_SET_BYTES);
                    caches(self, GLYPH_CACHE_BYTES);
                }
                Ok(PairPos::Format2(_) | PairPos::Format4(_)) => {
                    self.alloc(BOXED_SUBTABLE_BYTES);
                    caches(self, 2 * GLYPH_CACHE_BYTES);
                    caches(self, GLYPH_CACHE_BYTES);
                }
                Err(_) => {}
            },
            (false, 4..=6) => self.alloc(BOXED_SUBTABLE_BYTES),
            (true, 5) | (false, 7) => match SequenceContext::read(table) {
                Ok(SequenceContext::Format2(table)) => {
                    classes(self, usize::from(table.class_seq_rule_set_count()));
                }
                Ok(SequenceContext::Format5(table)) => {
                    classes(self, table.class_seq_rule_set_count().to_u32() as usize);
                }
                Ok(SequenceContext::Format3(table)) => contexts(self, &[table.glyph_count()]),
                Ok(SequenceContext::Format6(table)) => contexts(self, &[table.glyph_count()]),
                _ => {}
            },
            (true, 6) | (false, 8) => match ChainedSequenceContext::read(table) {
                Ok(ChainedSequenceContext::Format2(table)) => {
                    classes(self, usize::from(table.chained_class_seq_rule_set_count()));
                }
                Ok(ChainedSequenceContext::Format5(table)) => {
                    classes(self, usize::from(table.chained_class_seq_rule_set_count()));
                }
                Ok(ChainedSequenceContext::Format3(table)) => {
                    contexts(
                        self,
                        &[
                            table.backtrack_glyph_count(),
                            table.input_glyph_count(),
                            table.lookahead_glyph_count(),
                        ],
                    );
                    caches(self, GLYPH_CACHE_BYTES);
                }
                _ => {}
            },
            _ => {}
        }
    }
}

/// An upper bound on the heap the shaper builds for a font's layout tables: its GSUB and GPOS
/// lookups, GDEF mark sets, AAT subtables and shape plans. Lookups are built lazily, one for
/// every entry of a lookup list however many bytes the lookup takes, so the bound walks the
/// entries and the subtables each points at rather than the bytes. Refuses a font that passes a
/// limit, naming what to fix.
fn layout_bound(font: &skrifa::FontRef) -> Result<usize, String> {
    use skrifa::raw::TableProvider;
    use skrifa::raw::types::Tag;

    // HarfRust also reads a table that starts at the font's first byte, which `font` ignores.
    const LAYOUT_TABLES: [&[u8; 4]; 7] =
        [b"GSUB", b"GPOS", b"GDEF", b"kern", b"kerx", b"morx", b"mort"];
    let tables = font.table_directory.table_records();
    if tables
        .iter()
        .any(|record| record.offset() == 0 && LAYOUT_TABLES.contains(&&record.tag().to_be_bytes()))
    {
        return Err("a font could not be read".into());
    }

    let counts = layout_counts(font)?;
    let table_bytes: usize = [b"GSUB", b"GPOS", b"GDEF"]
        .into_iter()
        .map(|tag| font.table_data(Tag::new(tag)).map_or(0, |data| data.len()))
        .sum();
    let mut heap = LayoutHeap {
        budget: table_bytes
            .saturating_mul(LAYOUT_BUDGET_PER_BYTE)
            .clamp(MINIMUM_LAYOUT_BUDGET, MAXIMUM_LAYOUT_BUDGET),
        ..LayoutHeap::default()
    };

    if let Some(Ok(sets)) = font.gdef().ok().and_then(|table| table.mark_glyph_sets_def()) {
        heap.alloc(usize::from(sets.mark_glyph_set_count()) * MARK_SET_BYTES);
    }

    if let Some(list) = font.gsub().ok().and_then(|table| table.lookup_list().ok()) {
        heap.lookups(&list, true)?;
    }

    if let Some(list) = font.gpos().ok().and_then(|table| table.lookup_list().ok()) {
        heap.lookups(&list, false)?;
    }

    let plan = PLAN_BYTES
        .saturating_add(counts.entries.saturating_mul(PLAN_ENTRY_BYTES))
        .saturating_add(counts.chains.saturating_mul(PLAN_CHAIN_BYTES));
    let total = FACE_LAYOUT_BYTES
        .saturating_add(heap.total())
        .saturating_add(counts.aat_bytes)
        .saturating_add(plan.saturating_mul(FACE_PLANS));

    if total > MAXIMUM_LAYOUT_BYTES {
        return Err(LAYOUT_TOO_LARGE.into());
    }

    Ok(total)
}

/// Recently used faces, oldest first, evicted by count and by the bytes they are charged.
struct FaceCache {
    entries: VecDeque<(FaceKey, usize, Arc<Face>)>,
    bytes: usize,
}

impl FaceCache {
    const fn new() -> FaceCache {
        FaceCache { entries: VecDeque::new(), bytes: 0 }
    }

    fn get(&self, key: &FaceKey) -> Option<Arc<Face>> {
        self.entries.iter().find(|(found, ..)| found == key).map(|(.., face)| face.clone())
    }

    /// Keeps `face` unless it alone would take more than a quarter of the byte budget. Dropping
    /// an entry only releases the cache's reference: a render still using the face keeps it.
    fn insert(&mut self, key: FaceKey, cost: usize, face: Arc<Face>) {
        if cost > CACHED_FACE_BYTES / 4 {
            return;
        }

        while self.entries.len() >= CACHED_FACES || self.bytes + cost > CACHED_FACE_BYTES {
            let Some((_, evicted, _)) = self.entries.pop_front() else { break };
            self.bytes -= evicted;
        }

        self.bytes += cost;
        self.entries.push_back((key, cost, face));
    }
}

static CACHE: Mutex<FaceCache> = Mutex::new(FaceCache::new());

/// Parsed request faces (sent with a request or held in a [`FontCatalog`]) by the digest of their
/// bytes, so a font sent with every request is read once. Entries are kept apart per cache scope:
/// a caller never finds a face another caller loaded. Installed faces do not pass through here.
fn cached_face(
    data: &(impl AsRef<[u8]> + Clone + Into<FontBytes>),
    layout_bytes: usize,
    family: Family,
    weight: f32,
    italic: bool,
) -> Result<Arc<Face>, String> {
    let digest: [u8; 32] = Sha256::digest(data.as_ref()).into();
    let key = (crate::cache_scope::current(), digest, family.0, weight.to_bits(), italic);
    let mut cache = CACHE.lock().map_err(|_| "font cache unavailable")?;

    if let Some(found) = cache.get(&key) {
        return Ok(found);
    }

    let face = Arc::new(
        Face::load(data.clone().into(), family, weight, italic, None)
            .ok_or("a font could not be read")?,
    );

    cache.insert(key, face_cost(data.as_ref(), layout_bytes), face.clone());

    Ok(face)
}

// Registry builds may use upstream krilla without the workspace patch.
// Fail closed when the writer cannot preserve the complete program.
#[allow(dead_code)]
trait WriterCapabilities {
    const FULL_TRUETYPE: bool = false;
    fn full_program(&self) -> Option<Arc<[u8]>> {
        None
    }
}
impl WriterCapabilities for Font {}

impl Face {
    pub(crate) fn full_embedding(&self) -> Option<(String, usize)> {
        let bytes = self.font.full_program()?;
        let face = &self.faces.borrow_dependent().metrics;
        let name = face.localized_strings(StringId::FULL_NAME).next()?.to_string();
        Some((name.chars().filter(|c| !c.is_control()).take(128).collect(), bytes.len()))
    }
}

/// What a font file says about itself: its family name, weight, whether it is italic, and the
/// bound on its layout data. Fonts whose license forbids embedding them in a document, or whose
/// layout tables ask too much of the shaper, are refused.
fn describe(data: &[u8]) -> Result<(String, f32, bool, usize), String> {
    let face = skrifa::FontRef::new(data).map_err(|_| "a font could not be read")?;
    let layout_bytes = layout_bound(&face)?;
    let os2 = face.os2().ok();
    let name = |id| face.localized_strings(id).next().map(|value| value.to_string());
    if let Some(table) = &os2 {
        // OpenType OS/2 fsType: bit zero is reserved. Use the least restrictive
        // declared permission for legacy combinations. Independent restrictions apply from v2.
        let flags = table.fs_type();
        let reason = if flags & 0x000e == 0x0002 {
            Some("restricted license does not allow embedding")
        } else if table.version() >= 2 && flags & 0x0200 != 0 {
            Some("only bitmap embedding is permitted")
        } else if table.version() >= 2
            && flags & 0x0100 != 0
            && (!Font::FULL_TRUETYPE
                || face.glyf().is_err()
                || face.fvar().is_ok()
                || face.cff().is_ok()
                || face.cff2().is_ok())
        {
            Some("font requires full embedding with a static TrueType writer")
        } else {
            None
        };
        if let Some(reason) = reason {
            let label: String = name(StringId::FULL_NAME)
                .or_else(|| name(StringId::FAMILY_NAME))
                .unwrap_or_else(|| "unnamed face".into())
                .chars()
                .filter(|c| !c.is_control())
                .take(128)
                .collect();
            return Err(format!("font {label} (OS/2 fsType {flags:#06x}): {reason}"));
        }
    }
    let family = name(StringId::TYPOGRAPHIC_FAMILY_NAME)
        .or_else(|| name(StringId::FAMILY_NAME))
        .ok_or("a font has no family name")?;
    let weight = os2.as_ref().map_or(400, |table| table.us_weight_class());
    let italic = os2.is_some_and(|table| {
        table.fs_selection().contains(skrifa::raw::tables::os2::SelectionFlags::ITALIC)
    }) || face.post().is_ok_and(|post| post.italic_angle().to_bits() != 0);
    Ok((family, f32::from(weight), italic, layout_bytes))
}

/// Share decoded programs with the face cache. Capacity is independent of the
/// caller's document budget, which still counts every decoded byte.
fn web_program(data: Vec<u8>) -> Result<FontBytes, String> {
    if !data.starts_with(b"wOFF") && !data.starts_with(b"wOF2") {
        return Ok(data.into());
    }
    type Programs = std::collections::VecDeque<([u8; 32], FontBytes)>;
    static PROGRAMS: std::sync::Mutex<Programs> = std::sync::Mutex::new(Programs::new());
    let digest = Sha256::new()
        .chain_update(crate::cache_scope::current())
        .chain_update(&data)
        .finalize()
        .into();
    let mut cache = PROGRAMS.lock().map_err(|_| "font cache unavailable")?;
    if let Some(i) = cache.iter().position(|(key, _)| *key == digest) {
        let entry = cache.remove(i).unwrap();
        let data = entry.1.clone();
        cache.push_back(entry);
        return Ok(data);
    }
    let decoded: FontBytes =
        if let Some(store) = STORE.get() {
            let mut source = Some(data);
            FontBytes::Program(store.load(digest, &mut || {
                decode_web_font(source.take().ok_or("font already decoded")?)
            })?)
        } else {
            decode_web_font(data)?.into()
        };
    if decoded.len() > MAXIMUM_FACE_BYTES {
        return Err("a font exceeds 8 MiB".into());
    }
    let mut total = decoded.len() + cache.iter().map(|(_, d)| d.len()).sum::<usize>();
    while total > MAXIMUM_FACE_BYTES || cache.len() >= 32 {
        total -= cache.pop_front().unwrap().1.len();
    }
    cache.push_back((digest, decoded.clone()));
    Ok(decoded)
}

fn decode_web_font(data: Vec<u8>) -> Result<Vec<u8>, String> {
    if !data.starts_with(b"wOFF") && !data.starts_with(b"wOF2") {
        return Ok(data);
    }
    let invalid = "Unreadable web font";
    if data.len() < 44 || data.len() > MAXIMUM_FACE_BYTES {
        return Err(invalid.into());
    }
    let size = u32::from_be_bytes(data[16..20].try_into().unwrap()) as usize;
    if size > MAXIMUM_FACE_BYTES {
        return Err("a font exceeds 8 MiB".into());
    }
    let decoded = if data.starts_with(b"wOFF") {
        // Bound individual allocations as well as the advertised total.
        let tables = u16::from_be_bytes([data[12], data[13]]) as usize;
        let entries = data.get(44..44 + 20 * tables).ok_or(invalid)?;
        let mut total = 12 + 16 * tables;
        for entry in entries.as_chunks::<20>().0 {
            let raw = u32::from_be_bytes(entry[12..16].try_into().unwrap()) as usize;
            if raw > MAXIMUM_FACE_BYTES || total + raw > MAXIMUM_FACE_BYTES {
                return Err(invalid.into());
            }
            total += raw.next_multiple_of(4);
        }
        if total != size {
            return Err(invalid.into());
        }
        wuff::decompress_woff1(&data)
    } else {
        wuff::decompress_woff2(&data)
    }
    .map_err(|_| invalid)?;
    if decoded.len() > MAXIMUM_FACE_BYTES {
        return Err("a font exceeds 8 MiB".into());
    }
    Ok(decoded)
}

fn read_added(
    data: impl Into<FontBytes>,
    family: Option<&str>,
    weight: Option<f32>,
    italic: Option<bool>,
) -> Result<Added, String> {
    let data = data.into();
    if data.len() > MAXIMUM_FACE_BYTES {
        return Err("a font exceeds 8 MiB".into());
    }

    let (own_family, own_weight, own_italic, layout_bytes) = describe(&data)?;
    let family = family.map_or(own_family, str::to_owned);

    if family.is_empty()
        || family.len() > 64
        || family.contains(',')
        || family.chars().any(char::is_control)
    {
        return Err("a font family name must be 1 to 64 characters without commas".into());
    }

    Ok(Added {
        layout_bytes,
        family,
        weight: weight.unwrap_or(own_weight),
        italic: italic.unwrap_or(own_italic),
        data,
    })
}

/// Reads a request's `fonts`: `[{ "family", "weight", "style", "src" }]`, where `src` is the
/// font file in base64 and the other keys default to what the file says.
fn read_request_fonts(value: Option<&Value>) -> Result<Vec<Added>, String> {
    let Some(value) = value.filter(|value| !value.is_null()) else { return Ok(Vec::new()) };
    let entries = value.as_array().ok_or("fonts must be a list")?;

    if entries.len() > MAXIMUM_REQUEST_FACES {
        return Err(format!("at most {MAXIMUM_REQUEST_FACES} fonts per request"));
    }

    let mut total = 0;
    let mut layout_bytes = 0;

    entries
        .iter()
        .map(|entry| {
            let fields = entry.as_object().ok_or("each font is an object")?;

            if let Some(key) = fields
                .keys()
                .find(|key| !["family", "weight", "style", "src"].contains(&key.as_str()))
            {
                let short: String = key.chars().take(40).collect();

                return Err(format!("unknown font field \"{short}\""));
            }

            let text = |key: &str| {
                fields
                    .get(key)
                    .map(|value| value.as_str().ok_or(format!("font {key} must be a string")))
                    .transpose()
            };
            let source = text("src")?.ok_or("each font needs a src")?;
            let source = source.split_once("base64,").map_or(source, |(_, data)| data);
            let data = STANDARD.decode(source.trim()).map_err(|_| "a font src is not base64")?;
            let weight = fields
                .get("weight")
                .map(|value| {
                    value
                        .as_f64()
                        .filter(|weight| (1.0..=1000.0).contains(weight))
                        .ok_or("font weight is a number from 1 to 1000")
                })
                .transpose()?;
            let italic = match text("style")? {
                None => None,
                Some("normal") => Some(false),
                Some("italic" | "oblique") => Some(true),
                Some(_) => return Err("font style is normal or italic".into()),
            };

            let data = web_program(data)?;
            total += data.len();

            if total > MAXIMUM_REQUEST_FONT_BYTES {
                return Err("fonts exceed 24 MiB".into());
            }

            let added =
                read_added(data, text("family")?, weight.map(|weight| weight as f32), italic)?;

            layout_bytes += added.layout_bytes;

            if layout_bytes > MAXIMUM_REQUEST_LAYOUT_BYTES {
                return Err("fonts need more than 64 MiB of shaping data".into());
            }

            Ok(added)
        })
        .collect()
}

/// Installs fonts for every later render in this process, typically read from the deployment's
/// fonts directory at startup. Returns the family names, as the files name them. Only the first
/// call installs; a later one is refused.
pub fn install_fonts(files: Vec<Vec<u8>>) -> Result<Vec<String>, String> {
    let added = files
        .into_iter()
        .map(|data| read_added(web_program(data)?, None, None, None))
        .collect::<Result<Vec<_>, _>>()?;
    let mut names: Vec<String> = added.iter().map(|added| added.family.clone()).collect();

    INSTALLED.set(Installed::load(added)?).map_err(|_| "fonts are already installed")?;
    names.sort();
    names.dedup();

    Ok(names)
}

/// The families every document can name: the embedded ones and those installed.
pub fn font_families() -> Vec<String> {
    let mut names: Vec<String> =
        ["Helvetica", "Times-Roman", "Courier", "Archivo"].map(str::to_owned).to_vec();

    for added in INSTALLED.get().map_or(&[][..], |installed| installed.added.as_slice()) {
        if !names.iter().any(|name| name.eq_ignore_ascii_case(&added.family)) {
            names.push(added.family.clone());
        }
    }

    names
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use sha2::Digest;

    use super::{
        ARCHIVO_REGULAR, CACHE, CACHED_FACE_BYTES, FaceKey, Family, Feature, cached_face,
        choose_weight, face_cost, fonts,
    };

    /// Serialises the tests that share the process-wide font cache.
    static CACHE_TESTS: Mutex<()> = Mutex::new(());

    /// A valid font made distinct by trailing padding, so its digest differs.
    fn padded_font(seed: u32, length: usize) -> Arc<[u8]> {
        let mut bytes = include_bytes!("../fonts/Archivo_400Regular.ttf").to_vec();
        bytes.resize(length, 0);
        let end = bytes.len();
        bytes[end - 4..].copy_from_slice(&seed.to_le_bytes());
        Arc::from(bytes)
    }

    /// What accepting a font records as the bound on its layout data.
    fn charged(data: &[u8]) -> usize {
        super::layout_bound(&skrifa::FontRef::new(data).unwrap()).unwrap()
    }

    fn cache_bytes() -> usize {
        CACHE.lock().unwrap().bytes
    }

    fn is_cached(data: &[u8], family: Family) -> bool {
        let scope = crate::cache_scope::current();
        let digest = sha2::Sha256::digest(data).into();
        let key: FaceKey = (scope, digest, family.0, 400.0f32.to_bits(), false);
        CACHE.lock().unwrap().get(&key).is_some()
    }

    #[test]
    fn the_font_cache_never_exceeds_its_byte_cap() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let family = Family(7);
        let mut held = Vec::new();

        for seed in 0..20 {
            let data = padded_font(seed, 4 << 20);
            held.push(cached_face(&data, charged(&data), family, 400.0, false).unwrap());
            assert!(cache_bytes() <= CACHED_FACE_BYTES, "after font {seed}");
        }

        // The newest font is kept, and faces evicted while held still shape text.
        assert!(is_cached(&padded_font(19, 4 << 20), family));
        assert!(!is_cached(&padded_font(0, 4 << 20), family));
        assert_ne!(held[0].space_glyph(), u32::MAX);
    }

    #[test]
    fn a_face_over_a_quarter_of_the_cap_is_used_but_not_cached() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let length = CACHED_FACE_BYTES / 4 + 1024;
        let data = padded_font(1000, length);
        assert!(face_cost(&data, charged(&data)) > CACHED_FACE_BYTES / 4);
        let face = cached_face(&data, charged(&data), Family(7), 400.0, false).unwrap();

        // Only this font's own entry is checked: other tests may share the cache.
        assert!(!is_cached(&data, Family(7)));
        assert_ne!(face.space_glyph(), u32::MAX);
    }

    /// Archivo (400) has `tnum`: its digits are proportional until the feature asks for tabular ones.
    #[test]
    fn tabular_figures_share_one_advance() {
        let tnum = [Feature { tag: *b"tnum", value: 1 }];
        let advance =
            |text| fonts().shape_with(ARCHIVO_REGULAR, text, &tnum).glyph_positions()[0].x_advance;
        assert_eq!(advance("1"), advance("8"));
        let proportional =
            |text| fonts().shape(ARCHIVO_REGULAR, text).glyph_positions()[0].x_advance;
        assert_ne!(proportional("1"), proportional("8"));
    }

    #[test]
    fn features_take_a_plan_of_their_own_and_an_empty_list_takes_none() {
        // A face of its own, so that no other test adds plans to the one counted.
        let face = super::Face::load(
            super::FontBytes::Shared(Arc::from(
                &include_bytes!("../fonts/Archivo_400Regular.ttf")[..],
            )),
            Family(7),
            400.0,
            false,
            None,
        )
        .unwrap();
        let advances = |features: &[Feature]| {
            let shaped = face.shape_text_with("11:08", None, None, features);
            shaped.glyph_positions().iter().map(|position| position.x_advance).collect::<Vec<_>>()
        };
        let kept = || face.plans.0.lock().unwrap().len();
        let none = advances(&[]);

        assert_eq!(kept(), 0, "an empty list built a plan");

        let tnum = [Feature { tag: *b"tnum", value: 1 }];
        let tabular = advances(&tnum);

        assert_ne!(tabular, none);
        assert_eq!(advances(&tnum), tabular);
        assert_eq!(kept(), 1, "the same features share one plan");

        let zero = [Feature { tag: *b"zero", value: 1 }];

        assert_eq!(advances(&zero).len(), none.len());
        assert_eq!(kept(), 2);
        assert_eq!(advances(&[]), none);
        assert_eq!(kept(), 2);
    }

    /// Identity of the output rests on the golden gate; this checks that a cache hit hands back
    /// the same face and that the face shapes like one loaded afresh.
    #[test]
    fn a_cached_font_still_shapes_identically() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let data = padded_font(2000, 1 << 20);
        let first = cached_face(&data, charged(&data), Family(7), 400.0, false).unwrap();
        let second = cached_face(&data, charged(&data), Family(7), 400.0, false).unwrap();
        assert!(Arc::ptr_eq(&first, &second));

        let glyphs = |face: &super::Face| {
            let mut shaped = Vec::new();
            face.flow_glyphs("Office naïve 1.234", &mut shaped);
            shaped.iter().map(|glyph| format!("{glyph:?}")).collect::<Vec<_>>()
        };
        let fresh = super::Face::load(
            super::FontBytes::Shared(data.clone()),
            Family(7),
            400.0,
            false,
            None,
        )
        .unwrap();
        assert_eq!(glyphs(&second), glyphs(&fresh));
    }

    #[test]
    fn a_face_cached_in_one_scope_is_loaded_again_in_another() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let data = padded_font(3000, 1 << 20);
        let load = || cached_face(&data, charged(&data), Family(7), 400.0, false).unwrap();
        let first = crate::with_cache_scope(*b"tenant-a", load);
        let again = crate::with_cache_scope(*b"tenant-a", load);
        assert!(Arc::ptr_eq(&first, &again), "the same scope finds its face");

        assert!(!crate::with_cache_scope(*b"tenant-b", || is_cached(&data, Family(7))));
        let other = crate::with_cache_scope(*b"tenant-b", load);
        assert!(!Arc::ptr_eq(&first, &other), "another scope loads its own face");
        assert!(crate::with_cache_scope(*b"tenant-b", || is_cached(&data, Family(7))));
    }

    #[test]
    fn installed_faces_are_shared_by_every_cache_scope() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let data = padded_font(3000, 1 << 20);
        let added = super::read_added(data.to_vec(), Some("Installed Brand"), None, None).unwrap();
        let installed = super::Installed::load(vec![added]).unwrap();
        assert!(installed.faces.get().is_none(), "installing reads no face for rendering");
        let cells: &'static super::BuiltIn = Box::leak(Box::new(super::BuiltIn::new()));
        let catalog = || super::Fonts::with_built_in(cells, Some(&installed), &[]).unwrap();

        let first = crate::with_cache_scope(*b"instal-a", catalog);
        let second = crate::with_cache_scope(*b"instal-b", catalog);
        assert!(Arc::ptr_eq(&first.added[0], &second.added[0]));
        assert!(Arc::ptr_eq(&first.added[0], &installed.faces()[0]));

        // The installed face never takes a place in the request-font cache of either scope.
        let family = first.added[0].family;
        assert!(!crate::with_cache_scope(*b"instal-a", || is_cached(&data, family)));
        assert!(!crate::with_cache_scope(*b"instal-b", || is_cached(&data, family)));
    }

    fn with_gpos(font: &[u8], gpos: &[u8]) -> Vec<u8> {
        with_table(font, *b"GPOS", gpos)
    }

    /// Replaces or adds a font's table, rebuilding the table directory.
    fn with_table(font: &[u8], replaced: [u8; 4], table: &[u8]) -> Vec<u8> {
        with_tables(font, &[replaced], &[(replaced, table)])
    }

    /// Removes the `removed` tables of a font and adds `added`, rebuilding the table directory.
    fn with_tables(font: &[u8], removed: &[[u8; 4]], added: &[([u8; 4], &[u8])]) -> Vec<u8> {
        let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
        let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..count)
            .map(|i| {
                let record = &font[12 + 16 * i..28 + 16 * i];
                let offset = u32::from_be_bytes(record[8..12].try_into().unwrap()) as usize;
                let length = u32::from_be_bytes(record[12..16].try_into().unwrap()) as usize;
                (record[..4].try_into().unwrap(), font[offset..offset + length].to_vec())
            })
            .filter(|(tag, _)| !removed.contains(tag))
            .collect();
        tables.extend(added.iter().map(|(tag, table)| (*tag, table.to_vec())));
        tables.sort_by_key(|(tag, _)| *tag);

        let mut out = font[..4].to_vec();
        out.extend((tables.len() as u16).to_be_bytes());
        out.extend([0; 6]);
        let mut offset = 12 + 16 * tables.len();
        for (tag, data) in &tables {
            out.extend(tag);
            out.extend(0u32.to_be_bytes());
            out.extend((offset as u32).to_be_bytes());
            out.extend((data.len() as u32).to_be_bytes());
            offset += data.len().next_multiple_of(4);
        }
        for (_, data) in &tables {
            out.extend(data);
            out.resize(out.len().next_multiple_of(4), 0);
        }
        out
    }

    /// A GPOS table whose `kern` feature lists `lookups` lookups that all point at one lookup of
    /// `lookup_type` whose `subtables` subtables all point at `subtable`: a few bytes of file for
    /// each lookup, and a lot of shaping data.
    fn aliased_gpos(
        lookups: usize,
        lookup_type: u16,
        subtables: usize,
        subtable: &[u8],
    ) -> Vec<u8> {
        let n = lookups as u16;
        let script = [be(&[1]), b"DFLT".to_vec(), be(&[8, 4, 0, 0, 0xFFFF, 1, 0])].concat();
        let mut feature = [be(&[1]), b"kern".to_vec(), be(&[8, 0, n])].concat();
        feature.extend((0..n).flat_map(u16::to_be_bytes));
        let list_at = 10 + script.len() + feature.len();
        let mut list = be(&[n]);
        list.extend((0..n).flat_map(|_| (2 + 2 * n).to_be_bytes()));
        list.extend(be(&[lookup_type, 0, subtables as u16]));
        list.extend((0..subtables).flat_map(|_| (6 + 2 * subtables as u16).to_be_bytes()));
        list.extend(subtable);
        [be(&[1, 0, 10, (10 + script.len()) as u16, list_at as u16]), script, feature, list]
            .concat()
    }

    /// `aliased_gpos` with lookups of eight subtables that all point at one class pair table.
    fn repeated_lookups(lookups: usize) -> Vec<u8> {
        aliased_gpos(lookups, 2, 8, &be(&[2, 18, 4, 0, 24, 24, 1, 1, 0, 1, 1, 36, 2, 0]))
    }

    /// `table` followed by `padding` bytes, which raise the budget HarfRust gives the font's
    /// layout data (256 bytes per byte of GSUB, GPOS and GDEF) without changing what it builds.
    fn padded(mut table: Vec<u8>, padding: usize) -> Vec<u8> {
        table.resize(table.len() + padding, 0);
        table
    }

    /// A kerning pair table of `sets` pair sets that all point at one set of one pair.
    fn pair_sets(sets: usize) -> Vec<u8> {
        let (count, set) = (sets as u16, 10 + 2 * sets as u16);
        let mut table = be(&[1, set + 6, 4, 0, count]);
        table.extend((0..count).flat_map(|_| set.to_be_bytes()));
        [table, be(&[1, 37, 0, 1, 1, 36])].concat()
    }

    /// A chained class context of `sets` empty rule sets.
    fn class_rule_sets(sets: usize) -> Vec<u8> {
        let count = sets as u16;
        let mut table = be(&[2, 12 + 2 * count, 0, 0, 0, count]);
        table.extend((0..count).flat_map(|_| 0u16.to_be_bytes()));
        [table, be(&[1, 1, 36])].concat()
    }

    /// A chained coverage context of `length` backtrack and lookahead positions and one input,
    /// all with one coverage.
    fn coverage_context(length: usize) -> Vec<u8> {
        let (n, at) = (length as u16, 12 + 4 * length as u16);
        let mut table = be(&[3, n]);
        table.extend((0..n).flat_map(|_| at.to_be_bytes()));
        table.extend(be(&[1, at, n]));
        table.extend((0..n).flat_map(|_| at.to_be_bytes()));
        [table, be(&[0, 1, 1, 36])].concat()
    }

    /// A GDEF 1.2 table of `sets` mark glyph sets that all point at one coverage.
    fn mark_sets(sets: usize) -> Vec<u8> {
        let coverage = 4 + 4 * sets as u32;
        let mut table = be(&[1, 2, 0, 0, 0, 0, 14, 1, sets as u16]);
        table.extend((0..sets).flat_map(|_| coverage.to_be_bytes()));
        [table, be(&[1, 1, 36])].concat()
    }

    fn be(values: &[u16]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    fn be32(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    /// An OpenType `kern` table of `n` six-byte subtables.
    fn kern_v0(n: usize) -> Vec<u8> {
        [be(&[0, n as u16]), (0..n).flat_map(|_| be(&[0, 6, 1])).collect()].concat()
    }

    /// An Apple `kern` table of `n` eight-byte subtables.
    fn kern_apple(n: usize) -> Vec<u8> {
        [be32(&[0x0001_0000, n as u32]), (0..n).flat_map(|_| be32(&[8, 0])).collect()].concat()
    }

    /// A `kerx` table of `n` header-only subtables.
    fn kerx(n: usize) -> Vec<u8> {
        [be(&[2, 0]), be32(&[n as u32]), (0..n).flat_map(|_| be32(&[12, 0, 0])).collect()].concat()
    }

    /// A `morx` table of one chain of `n` header-only subtables.
    fn morx(n: usize) -> Vec<u8> {
        [
            be(&[2, 0]),
            be32(&[1, 1, 16 + 12 * n as u32, 0, n as u32]),
            (0..n).flat_map(|_| be32(&[12, 0, 1])).collect(),
        ]
        .concat()
    }

    /// A `mort` table of one chain of `n` header-only subtables.
    fn mort(n: usize) -> Vec<u8> {
        [
            be(&[1, 0]),
            be32(&[1, 1, 12 + 8 * n as u32]),
            be(&[0, n as u16]),
            (0..n).flat_map(|_| [be(&[8, 0]), be32(&[1])].concat()).collect(),
        ]
        .concat()
    }

    /// A `morx` table of one chain of a rearrangement subtable whose state machine has `classes`
    /// classes and one state, all going nowhere.
    fn morx_classes(classes: usize) -> Vec<u8> {
        let cells = 2 * classes as u32;
        let data = [
            be32(&[classes as u32, 16, 28, 28 + cells]),
            be(&[2, 6, 0, 0, 0, 0]),
            vec![0; cells as usize],
            be(&[0, 0]),
        ]
        .concat();
        [
            be(&[2, 0]),
            be32(&[1, 1, 16 + 12 + data.len() as u32, 0, 1]),
            be32(&[12 + data.len() as u32, 0x2000_0000, 1]),
            data,
        ]
        .concat()
    }

    /// A GPOS table of seven features that share one feature table listing lookup 0 `listed`
    /// times, each of them used by the default language system.
    fn shared_features(listed: usize) -> Vec<u8> {
        let tags = ["kern", "mark", "mkmk", "curs", "dist", "abvm", "blwm"];
        let script =
            [be(&[1]), b"DFLT".to_vec(), be(&[8, 4, 0, 0, 0xFFFF, 7, 0, 1, 2, 3, 4, 5, 6])]
                .concat();
        let mut features = be(&[7]);
        for tag in tags {
            features.extend(tag.as_bytes());
            features.extend(be(&[44]));
        }
        features.extend(be(&[0, listed as u16]));
        features.extend((0..listed).flat_map(|_| 0u16.to_be_bytes()));
        let mut list = be(&[1, 4, 2, 0, 8]);
        list.extend((0..8).flat_map(|_| 22u16.to_be_bytes()));
        list.extend(be(&[2, 18, 4, 0, 24, 24, 1, 1, 0, 1, 1, 36, 2, 0]));
        let list_at = 10 + script.len() + features.len();

        [be(&[1, 0, 10, (10 + script.len()) as u16, list_at as u16]), script, features, list]
            .concat()
    }

    /// A GSUB 1.1 table with `records` feature variation records, all sharing one substitution
    /// table of `substitutions` substitutions that all name one feature table without lookups.
    fn shared_substitutions(records: usize, substitutions: usize) -> Vec<u8> {
        let at = 20 + 8 + 8 * records;
        let mut table = [be(&[1, 1, 14, 16, 18]), be32(&[20]), be(&[0, 0, 0])].concat();
        table.extend(be(&[1, 0]));
        table.extend(be32(&[records as u32]));
        table.extend((0..records).flat_map(|_| be32(&[0, (at - 20) as u32])));
        table.extend(be(&[1, 0, substitutions as u16]));
        let feature = 6 + 6 * substitutions;
        table.extend((0..substitutions).flat_map(|_| [be(&[0]), be32(&[feature as u32])].concat()));
        table.extend(be(&[0, 0]));
        table
    }

    fn refusal(font: Vec<u8>) -> Option<String> {
        super::read_added(font, None, None, None).err()
    }

    #[test]
    fn woff_roundtrip_preserves_embedding_permissions() {
        let font = include_bytes!("../fonts/Archivo_400Regular.ttf");
        let n = u16::from_be_bytes([font[4], font[5]]) as usize;
        let mut bytes = vec![0u8; 44 + 20 * n];
        bytes[..4].copy_from_slice(b"wOFF");
        bytes[4..8].copy_from_slice(&font[..4]);
        bytes[12..14].copy_from_slice(&font[4..6]);
        let mut os2 = 0;
        for (i, record) in font[12..].as_chunks::<16>().0.iter().take(n).enumerate() {
            let offset = u32::from_be_bytes(record[8..12].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(record[12..].try_into().unwrap()) as usize;
            let start = bytes.len();
            if &record[..4] == b"OS/2" {
                os2 = start
            }
            let at = 44 + 20 * i;
            bytes[at..at + 4].copy_from_slice(&record[..4]);
            bytes[at + 4..at + 8].copy_from_slice(&(start as u32).to_be_bytes());
            bytes[at + 8..at + 12].copy_from_slice(&record[12..]);
            bytes[at + 12..at + 16].copy_from_slice(&record[12..]);
            bytes[at + 16..at + 20].copy_from_slice(&record[4..8]);
            bytes.extend_from_slice(&font[offset..offset + len]);
            bytes.resize(bytes.len().next_multiple_of(4), 0);
        }
        let len = bytes.len() as u32;
        bytes[8..12].copy_from_slice(&len.to_be_bytes());
        bytes[16..20].copy_from_slice(&(len - 32 - 4 * n as u32).to_be_bytes());
        let a = super::web_program(bytes.clone()).unwrap();
        let b = super::web_program(bytes.clone()).unwrap();
        assert_eq!(a.as_ptr(), b.as_ptr());
        let c =
            crate::with_cache_scope(*b"tenant-b", || super::web_program(bytes.clone()).unwrap());
        assert_ne!(a.as_ptr(), c.as_ptr());
        assert_eq!(refusal(super::decode_web_font(bytes.clone()).unwrap()), None);
        bytes[os2 + 8..os2 + 10].copy_from_slice(&2_u16.to_be_bytes());
        assert!(refusal(super::decode_web_font(bytes).unwrap()).unwrap().contains("0x0002"));
    }

    fn embedding_refusal(version: u16, flags: u16) -> Option<String> {
        let mut font = include_bytes!("../fonts/Archivo_400Regular.ttf").to_vec();
        let record = font[12..].as_chunks::<16>().0.iter().find(|r| &r[..4] == b"OS/2").unwrap();
        let start = u32::from_be_bytes(record[8..12].try_into().unwrap()) as usize;
        font[start..start + 2].copy_from_slice(&version.to_be_bytes());
        font[start + 8..start + 10].copy_from_slice(&flags.to_be_bytes());
        refusal(font)
    }

    #[test]
    fn embedding_ignores_reserved_bits_and_honours_print_permissions() {
        for version in [0, 1, 2, 3, 4] {
            for flags in [1, 0, 4, 6, 8, 10, 12, 14, 15, 0x8001] {
                assert_eq!(embedding_refusal(version, flags), None, "{version} {flags}");
            }
        }
    }

    #[test]
    fn embedding_restrictions_name_the_face() {
        for version in [0, 1, 2, 3, 4] {
            for flags in [2, 3, 0x8002] {
                let reason = embedding_refusal(version, flags).expect("restricted");
                assert!(reason.contains("Archivo") && reason.contains("Regular"), "{reason}");
            }
            for flags in [0x0100, 0x0104, 0x0108] {
                assert_eq!(embedding_refusal(version, flags), None);
            }
            for flags in [0x0200, 0x0208, 0x0304] {
                assert_eq!(embedding_refusal(version, flags).is_some(), version >= 2);
            }
        }
    }

    #[test]
    fn fonts_with_too_many_kerning_subtables_or_feature_lookups_are_refused() {
        let archivo = include_bytes!("../fonts/Archivo_400Regular.ttf");

        for (table, font) in [
            ("kern", with_table(archivo, *b"kern", &kern_v0(300))),
            ("kern", with_table(archivo, *b"kern", &kern_apple(300))),
            ("kerx", with_table(archivo, *b"kerx", &kerx(300))),
            ("morx", with_table(archivo, *b"morx", &morx(300))),
            ("mort", with_table(archivo, *b"mort", &mort(300))),
        ] {
            assert_eq!(
                refusal(font),
                Some(format!("the font's {table} table has more than 256 subtables"))
            );
        }

        assert_eq!(
            refusal(with_gpos(archivo, &shared_features(3_000))),
            Some("the font's GPOS features list more than 16384 lookup indices".into())
        );

        // Moderate numbers of them are read.
        for font in [
            with_table(archivo, *b"kern", &kern_v0(200)),
            with_table(archivo, *b"kern", &kern_apple(200)),
            with_table(archivo, *b"kerx", &kerx(200)),
            with_table(archivo, *b"morx", &morx(200)),
            with_table(archivo, *b"mort", &mort(200)),
            with_gpos(archivo, &shared_features(1_000)),
            with_table(archivo, *b"GSUB", &shared_substitutions(1, 1)),
        ] {
            assert!(refusal(font).is_none());
        }
    }

    /// HarfRust reads a table that starts at a font's first byte, which the bound would not see.
    #[test]
    fn a_layout_table_at_the_start_of_the_font_is_refused() {
        let mut font = include_bytes!("../fonts/Archivo_400Regular.ttf").to_vec();
        let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
        let record = (0..count).map(|i| 12 + 16 * i).find(|&at| &font[at..at + 4] == b"GPOS");
        let at = record.unwrap() + 8;
        font[at..at + 4].copy_from_slice(&[0; 4]);

        assert_eq!(refusal(font).as_deref(), Some("a font could not be read"));
    }

    /// Each feature variation record and substitution counts toward the limits by itself, so the
    /// walk stops at the limits.
    #[test]
    fn feature_variations_sharing_one_substitution_table_are_refused_early() {
        let archivo = include_bytes!("../fonts/Archivo_400Regular.ttf");

        // Many records are refused from their count, before any is walked.
        assert_eq!(
            refusal(with_table(archivo, *b"GSUB", &shared_substitutions(100_000, 1))),
            Some("the font's GSUB FeatureVariations table has more than 4096 records".into())
        );

        // Few records with many substitutions each stop at the lookup index limit.
        assert_eq!(
            refusal(with_table(archivo, *b"GSUB", &shared_substitutions(4_000, 60_000))),
            Some("the font's GSUB features list more than 16384 lookup indices".into())
        );
    }

    #[test]
    fn a_font_whose_lookups_would_build_oversized_shaping_data_is_refused() {
        let archivo = include_bytes!("../fonts/Archivo_400Regular.ttf");
        let crafted = with_gpos(archivo, &padded(repeated_lookups(2_000), 128 << 10));

        assert!(crafted.len() < 400_000);
        assert_eq!(refusal(crafted).as_deref(), Some("the font's layout tables are too large"));
        assert!(super::read_added(archivo.to_vec(), None, None, None).is_ok());

        // HarfRust builds no more of a font's lookups than its budget for the size of the font's
        // layout tables lets it (4 MiB for small tables), so the same lookups in a small table
        // are read.
        assert!(refusal(with_gpos(archivo, &repeated_lookups(2_000))).is_none());
    }

    const SHAPING_CAP: usize = 64 << 20;
    const TOO_MUCH_SHAPING_DATA: &str = "fonts need more than 64 MiB of shaping data";

    /// A font whose lookups HarfRust may build in full: its GPOS table is large enough for the
    /// budget not to stop it.
    fn crafted(lookups: usize) -> Vec<u8> {
        let gpos = padded(repeated_lookups(lookups), 64 << 10);
        with_gpos(include_bytes!("../fonts/Archivo_400Regular.ttf"), &gpos)
    }

    /// Five faces whose shaping data come to just over the per-request cap when `over`, and just
    /// under it otherwise: four large faces and a smaller one, one lookup longer when `over`.
    fn faces_totalling(over: bool) -> Vec<Vec<u8>> {
        let large = crafted(900);
        let four = 4 * charged(&large);
        let fits = |lookups| four + charged(&crafted(lookups)) <= SHAPING_CAP;
        let (mut low, mut high) = (0, 900);

        while high - low > 1 {
            let middle = (low + high) / 2;
            if fits(middle) { low = middle } else { high = middle }
        }

        let last = crafted(if over { high } else { low });
        let total = four + charged(&last);

        // Within one lookup's shaping data (under 32 KiB) of the cap.
        if over {
            assert!(total > SHAPING_CAP && total <= SHAPING_CAP + (32 << 10), "{total}");
        } else {
            assert!(total <= SHAPING_CAP && total > SHAPING_CAP - (32 << 10), "{total}");
        }

        vec![large.clone(), large.clone(), large.clone(), large, last]
    }

    fn request(faces: &[Vec<u8>]) -> serde_json::Value {
        use base64::Engine as _;

        faces
            .iter()
            .map(|face| serde_json::json!({ "src": super::STANDARD.encode(face) }))
            .collect()
    }

    #[test]
    fn request_fonts_together_need_at_most_64_mib_of_shaping_data() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());

        for (over, expected) in [(false, None), (true, Some(TOO_MUCH_SHAPING_DATA))] {
            let fonts = request(&faces_totalling(over));
            let rendered = super::with_request_fonts(Some(&fonts), || Ok(()));

            assert_eq!(rendered.err().as_deref(), expected, "over: {over}");
        }

        // Refused like the other font limits: the document cannot be rendered.
        assert_eq!(
            crate::Error::from_reason(TOO_MUCH_SHAPING_DATA.into()).kind,
            crate::ErrorKind::Document
        );
    }

    #[test]
    fn a_font_catalog_holds_at_most_64_mib_of_shaping_data() {
        for over in [false, true] {
            let mut faces = faces_totalling(over);
            let last = faces.pop().unwrap();
            let mut catalog = super::FontCatalog::default();

            for face in faces {
                catalog.add(face, None, None, None).unwrap();
            }

            let before = (catalog.families().count(), catalog.byte_len());
            let added = catalog.add(last, None, None, None);

            if over {
                assert_eq!(added.err().as_deref(), Some(TOO_MUCH_SHAPING_DATA));
                // A refused face leaves the catalog as it was.
                assert_eq!((catalog.families().count(), catalog.byte_len()), before);
            } else {
                assert!(added.is_ok());
            }
        }
    }

    #[test]
    fn a_catalog_and_request_fonts_together_need_at_most_64_mib_of_shaping_data() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());

        for (over, expected) in [(false, None), (true, Some(TOO_MUCH_SHAPING_DATA))] {
            let mut faces = faces_totalling(over);
            let last = faces.pop().unwrap();
            let mut catalog = super::FontCatalog::default();

            for face in faces {
                catalog.add(face, None, None, None).unwrap();
            }

            let fonts = request(&[last]);
            let rendered = super::with_font_catalog(Some(&catalog), Some(&fonts), || Ok(()));

            assert_eq!(rendered.err().as_deref(), expected, "over: {over}");
        }
    }

    #[test]
    fn the_bundled_fonts_use_a_small_part_of_the_layout_limit() {
        for data in [
            &include_bytes!("../fonts/Archivo_400Regular.ttf")[..],
            include_bytes!("../fonts/DejaVuSans.ttf"),
            include_bytes!("../fonts/LiberationSerif-Regular.ttf"),
        ] {
            let bound = charged(data);
            assert!(bound * 4 < super::MAXIMUM_LAYOUT_BYTES, "{bound}");
            assert!(super::read_added(data.to_vec(), None, None, None).is_ok());
        }
    }

    thread_local! {
        static LIVE: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    }

    /// Counts the bytes the current thread holds, to compare with the bound.
    struct Counting;

    // SAFETY: every call is forwarded to the system allocator unchanged.
    #[allow(unsafe_code)]
    unsafe impl std::alloc::GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
            let _ = LIVE.try_with(|live| live.set(live.get() + layout.size() as isize));
            unsafe { std::alloc::System.alloc(layout) }
        }
        unsafe fn dealloc(&self, pointer: *mut u8, layout: std::alloc::Layout) {
            let _ = LIVE.try_with(|live| live.set(live.get() - layout.size() as isize));
            unsafe { std::alloc::System.dealloc(pointer, layout) }
        }
        unsafe fn realloc(
            &self,
            pointer: *mut u8,
            layout: std::alloc::Layout,
            new: usize,
        ) -> *mut u8 {
            let _ =
                LIVE.try_with(|live| live.set(live.get() + new as isize - layout.size() as isize));
            unsafe { std::alloc::System.realloc(pointer, layout, new) }
        }
    }

    #[global_allocator]
    static COUNTING: Counting = Counting;

    /// The heap a face holds after shaping a word and runs of more scripts and directions than
    /// it keeps plans for, beyond its font file.
    fn retained_after_shaping(data: &Arc<[u8]>) -> usize {
        use harfrust::Direction::{LeftToRight, RightToLeft};

        // The buffer this thread keeps is not the face's.
        let spare = || drop(super::SPARE_BUFFER.with(std::cell::Cell::take));
        spare();
        let before = LIVE.get();
        let face = super::Face::load(
            super::FontBytes::Shared(data.clone()),
            Family(7),
            400.0,
            false,
            None,
        )
        .unwrap();
        let mut glyphs = Vec::new();
        face.flow_glyphs("Hello", &mut glyphs);
        assert!(!glyphs.is_empty());
        drop(glyphs);

        let runs = ["42", "Ελλάδα", "Москва", "مرحبا", "שלום", "हिन्दी", "ক্ষমা", "தமிழ்", "ไทย"];
        for text in runs {
            for direction in [LeftToRight, RightToLeft] {
                drop(face.shape_text(text, Some(direction), None));
            }
        }
        assert_eq!(face.plans.0.lock().unwrap().len(), super::CACHED_PLANS);
        assert!(face.latin_plan.get().is_some() && face.neutral_plan.get().is_some());

        spare();
        let held = (LIVE.get() - before) as usize;
        drop(face);

        held
    }

    /// The constants of `layout_bound` are those of HarfRust 0.16: when an upgrade makes the
    /// shaper retain more than the bound says, this fails and they must be revised.
    #[test]
    fn layout_bound_covers_what_the_shaper_builds() {
        let archivo = include_bytes!("../fonts/Archivo_400Regular.ttf");

        // Lookups HarfRust builds in full, and lookups its budget stops at 4 MiB. The bound is not
        // wildly above what is held in either case, which would refuse fonts for nothing.
        for gpos in [padded(repeated_lookups(300), 64 << 10), repeated_lookups(1_000)] {
            let font: Arc<[u8]> = Arc::from(with_gpos(archivo, &gpos));
            let bound = charged(&font);
            let held = retained_after_shaping(&font);

            assert!(held <= bound, "{held} > {bound}");
            assert!(held * 2 >= bound, "{held} * 2 < {bound}");
        }

        // The other data HarfRust builds: digests of pair sets and class rule sets, the
        // coverages of contexts, subtables of a lookup type it does not know, mark glyph sets,
        // legacy kerning subtables, AAT subtables and their state machines, and shape plans built
        // from shared feature tables.
        for font in [
            with_gpos(archivo, &aliased_gpos(200, 2, 8, &pair_sets(2_000))),
            with_gpos(archivo, &aliased_gpos(200, 8, 8, &class_rule_sets(2_000))),
            with_gpos(archivo, &aliased_gpos(200, 8, 8, &coverage_context(64))),
            with_gpos(archivo, &aliased_gpos(200, 10, 2_000, &[])),
            with_table(archivo, *b"GDEF", &mark_sets(5_000)),
            with_table(archivo, *b"kern", &kern_v0(200)),
            with_table(archivo, *b"kern", &kern_apple(200)),
            with_table(archivo, *b"kerx", &kerx(200)),
            with_table(archivo, *b"morx", &morx(200)),
            with_table(archivo, *b"mort", &mort(200)),
            with_table(archivo, *b"morx", &morx_classes(1 << 16)),
            with_gpos(archivo, &shared_features(2_000)),
        ] {
            let font: Arc<[u8]> = Arc::from(font);
            let bound = charged(&font);
            let held = retained_after_shaping(&font);

            assert!(held <= bound, "{held} > {bound}");
        }

        for data in [
            &include_bytes!("../fonts/Archivo_400Regular.ttf")[..],
            include_bytes!("../fonts/DejaVuSans.ttf"),
            include_bytes!("../fonts/LiberationSerif-Regular.ttf"),
        ] {
            let data: Arc<[u8]> = Arc::from(data);
            let bound = charged(&data);

            assert!(retained_after_shaping(&data) <= bound + data.len());
        }
    }

    /// The bounds of real fonts, to check the limits against: set `PRESSJET_LAYOUT_FONTS` to
    /// font files or folders of them (collections are read face by face) and run with
    /// `--ignored --nocapture`.
    #[test]
    #[ignore = "set PRESSJET_LAYOUT_FONTS to font files or folders"]
    fn layout_bounds_of_real_fonts() {
        fn collect(path: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
            if path.is_dir() {
                for entry in std::fs::read_dir(path).unwrap() {
                    collect(&entry.unwrap().path(), files);
                }
            } else if path.extension().is_some_and(|extension| {
                ["ttf", "otf", "ttc", "otc"].contains(&&*extension.to_string_lossy())
            }) {
                files.push(path.to_owned());
            }
        }

        let paths = std::env::var_os("PRESSJET_LAYOUT_FONTS").expect("PRESSJET_LAYOUT_FONTS");
        let mut files = Vec::new();
        for path in std::env::split_paths(&paths) {
            collect(&path, &mut files);
        }
        files.sort();

        let mut bounds = Vec::new();
        for path in files {
            let data = std::fs::read(&path).unwrap();
            let file = skrifa::raw::FileRef::new(&data).unwrap();
            for (index, font) in file.fonts().enumerate() {
                let name = format!("{} #{index}", path.file_name().unwrap().to_string_lossy());
                match super::layout_bound(&font.unwrap()) {
                    Ok(bound) => bounds.push((bound, name)),
                    Err(error) => panic!("{name}: {error}"),
                }
            }
        }

        bounds.sort_by(|a, b| b.cmp(a));
        let mib = |bytes: usize| bytes as f64 / f64::from(1 << 20);
        for (bound, name) in bounds.iter().take(16) {
            println!("{:.3} MiB  {name}", mib(*bound));
        }
        let mut total = 0;
        let fit = bounds.iter().take_while(|(bound, _)| {
            total += bound;
            total <= super::MAXIMUM_REQUEST_LAYOUT_BYTES
        });
        println!("{} faces; the {} largest fit in the per-render total", bounds.len(), fit.count());
        let sixteen: usize = bounds.iter().take(16).map(|(bound, _)| bound).sum();
        println!("16 largest together: {:.2} MiB", mib(sixteen));
    }

    #[test]
    fn repeated_shapes_match_fresh_plans_across_faces_and_scripts() {
        let catalog = fonts();
        for family in [Family::HELVETICA, Family::from_name("Archivo").unwrap()] {
            let (id, _) = catalog.resolve(family, 400.0, false);
            for text in ["Page 12", "€ 1.234", "Ελλάδα", "office naïve", "", "42"] {
                let mut expected = harfrust::Buffer::new();
                expected.push_str(text);
                expected.set_direction(harfrust::Direction::LeftToRight);
                expected.guess_segment_properties();
                let face = catalog.face(id);
                let shaper = face.shaper();
                harfrust::shape(&shaper, &mut expected, harfrust::ShapeOptions::new()).unwrap();
                let actual = catalog.shape(id, text);
                let glyphs = |b: &harfrust::Buffer| {
                    b.glyph_infos()
                        .iter()
                        .zip(b.glyph_positions())
                        .map(|(g, p)| {
                            (
                                g.glyph_id,
                                g.cluster,
                                p.x_advance,
                                p.y_advance,
                                p.x_offset,
                                p.y_offset,
                            )
                        })
                        .collect::<Vec<_>>()
                };
                assert_eq!(glyphs(&actual), glyphs(&expected), "{text}");
            }
        }
    }

    /// Every field of a shaped run: glyph ids, clusters, glyph flags, advances and offsets.
    type ShapedFields = Vec<(u32, u32, [bool; 3], [i32; 4])>;

    fn shaped_fields(glyphs: &harfrust::Buffer) -> ShapedFields {
        glyphs
            .glyph_infos()
            .iter()
            .zip(glyphs.glyph_positions())
            .map(|(info, position)| {
                (
                    info.glyph_id,
                    info.cluster,
                    [
                        info.unsafe_to_break(),
                        info.unsafe_to_concat(),
                        info.safe_to_insert_tatweel(),
                    ],
                    [position.x_advance, position.y_advance, position.x_offset, position.y_offset],
                )
            })
            .collect()
    }

    type MixedText = (String, Option<harfrust::Direction>, Option<(String, String)>);

    /// Mixed-script runs: right-to-left scripts, combining marks, emoji, CJK, Indic and other
    /// complex scripts, invisible controls, runs with surrounding context, and runs long enough
    /// to be shaped in a buffer of their own.
    fn mixed_texts(count: usize) -> Vec<MixedText> {
        use harfrust::Direction::{LeftToRight, RightToLeft};

        const PIECES: [&str; 34] = [
            "Invoice 42",
            "office naïve",
            "€ 1.234,56",
            "Ελλάδα",
            "Москва",
            "שָׁלוֹם עולם",
            "مرحبا بالعالم",
            "١٢٣٫٤",
            "لا",
            "e\u{301}",
            "a\u{308}\u{323}\u{20dd}",
            "👍🏽",
            "👨\u{200d}👩\u{200d}👧",
            "🇪🇸",
            "漢字かなカナ",
            "한국어",
            "हिन्दी",
            "क्षत्रिय",
            "ক্ষমা",
            "தமிழ்",
            "ไทย",
            "ក្សត្រ",
            "မြန်မာ",
            "ffi fl",
            " ",
            "\u{200f}",
            "\u{202e}",
            "(",
            ")",
            "-",
            "\u{ad}",
            "\t",
            "→ ✓ ┼",
            "",
        ];

        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };

        (0..count)
            .map(|_| {
                let pieces = 1 + next(4);
                let separator = if next(2) == 0 { " " } else { "" };
                let mut text = (0..pieces)
                    .map(|_| PIECES[next(PIECES.len())])
                    .collect::<Vec<_>>()
                    .join(separator);
                if next(25) == 0 {
                    text = text.repeat(40);
                }
                let direction = [None, Some(LeftToRight), Some(RightToLeft)][next(3)];
                let context = (next(3) == 0).then(|| {
                    (PIECES[next(PIECES.len())].to_owned(), PIECES[next(PIECES.len())].to_owned())
                });

                (text, direction, context)
            })
            .collect()
    }

    /// Runs shaped through the buffer, shaper and plans a thread and a face keep come out as
    /// with a new buffer, shaper data, shaper and plan for each, field by field.
    #[test]
    fn reused_buffers_match_fresh_buffers() {
        let archivo = include_bytes!("../fonts/Archivo_400Regular.ttf");
        let catalog = fonts();
        let mut faces: Vec<Arc<super::Face>> =
            (0..super::BUILT_IN_FACES).map(|id| catalog.face(id)).collect();

        for font in [
            with_gpos(archivo, &repeated_lookups(40)),
            with_gpos(archivo, &shared_features(200)),
            with_table(archivo, *b"kern", &kern_v0(20)),
            with_table(archivo, *b"kern", &kern_apple(20)),
            with_table(archivo, *b"kerx", &kerx(20)),
            with_table(archivo, *b"morx", &morx(20)),
        ] {
            let data = super::FontBytes::Shared(Arc::from(font));
            faces.push(Arc::new(super::Face::load(data, Family(7), 400.0, false, None).unwrap()));
        }

        let texts = mixed_texts(1_000);
        assert!(texts.iter().any(|(text, ..)| text.len() > super::REUSED_BUFFER_TEXT));
        let mut compared = 0;

        for face in &faces {
            let bytes: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(bytes_of(face).to_vec());
            let font = harfrust::Font::new(bytes, 0).unwrap();
            let shaper = harfrust::ShaperFont::new(&font);

            for (text, direction, context) in &texts {
                let context = context.as_ref().map(|(before, after)| (&before[..], &after[..]));
                let mut expected = harfrust::Buffer::new();
                expected.push_str(text);
                if let Some((before, after)) = context {
                    expected.set_pre_context(before);
                    expected.set_post_context(after);
                }
                if let Some(direction) = direction {
                    expected.set_direction(*direction);
                }
                expected.guess_segment_properties();
                harfrust::shape(&shaper, &mut expected, harfrust::ShapeOptions::new()).unwrap();
                let actual = face.shape_text(text, *direction, context);

                assert_eq!(
                    shaped_fields(&actual),
                    shaped_fields(&expected),
                    "{text:?} {direction:?} {context:?}"
                );
                compared += 1;
            }
        }

        assert!(compared >= 1_000 * faces.len());
    }

    /// A short run's buffer is kept for the next run on the thread; a long run's is freed.
    #[test]
    fn only_short_runs_leave_their_buffer_to_the_thread() {
        let face = fonts().face(super::ARCHIVO_REGULAR);
        let kept = || {
            super::SPARE_BUFFER.with(|spare| {
                let buffer = spare.take();
                let kept = buffer.is_some();
                spare.set(buffer);
                kept
            })
        };
        let clear = || drop(super::SPARE_BUFFER.with(std::cell::Cell::take));

        clear();
        drop(face.shape_text("Invoice 42", None, None));
        assert!(kept());

        clear();
        let long = "Invoice 42 ".repeat(30);
        assert!(long.len() > super::REUSED_BUFFER_TEXT);
        let shaped = face.shape_text(&long, None, None);
        assert_eq!(shaped.len(), long.chars().count());
        drop(shaped);
        assert!(!kept());

        // A kept buffer serves the next short run and is given back after it.
        drop(face.shape_text("Invoice 42", None, None));
        assert!(kept());
        drop(face.shape_text("Total", None, None));
        assert!(kept());
    }

    /// A GSUB table whose `ccmp` feature replaces `glyph` by `copies` copies of itself (a
    /// multiple substitution), so a short run shapes to many glyphs.
    fn multiplying_gsub(glyph: u16, copies: u16) -> Vec<u8> {
        let script = [be(&[1]), b"DFLT".to_vec(), be(&[8, 4, 0, 0, 0xFFFF, 1, 0])].concat();
        let feature = [be(&[1]), b"ccmp".to_vec(), be(&[8, 0, 1, 0])].concat();
        let sequence =
            [be(&[copies]), (0..copies).flat_map(|_| glyph.to_be_bytes()).collect()].concat();
        let coverage = be(&[1, 1, glyph]);
        let subtable = [be(&[1, (8 + sequence.len()) as u16, 1, 8]), sequence, coverage].concat();
        let lookups = [be(&[1, 4, 2, 0, 1, 8]), subtable].concat();
        let feature_at = 10 + script.len();
        let lookups_at = feature_at + feature.len();

        [be(&[1, 0, 10, feature_at as u16, lookups_at as u16]), script, feature, lookups].concat()
    }

    /// A run of at most 256 bytes that shapes to more than 1 024 glyphs frees its buffer like a
    /// long run does.
    #[test]
    fn a_short_run_shaped_to_many_glyphs_frees_its_buffer() {
        use skrifa::MetadataProvider;

        let font = include_bytes!("../fonts/Archivo_400Regular.ttf");
        let glyph = skrifa::FontRef::new(font).unwrap().charmap().map('A').unwrap().to_u32();
        let data: Arc<[u8]> =
            Arc::from(with_table(font, *b"GSUB", &multiplying_gsub(glyph as u16, 8)));
        let face = super::Face::load(super::FontBytes::Shared(data), Family(7), 400.0, false, None)
            .expect("a face");
        let kept = || {
            super::SPARE_BUFFER.with(|spare| {
                let buffer = spare.take();
                let kept = buffer.is_some();
                spare.set(buffer);
                kept
            })
        };
        let clear = || drop(super::SPARE_BUFFER.with(std::cell::Cell::take));

        clear();
        drop(face.shape_text("A", None, None));
        assert!(kept(), "eight glyphs leave the buffer to the thread");

        clear();
        let text = "A".repeat(200);
        assert!(text.len() <= super::REUSED_BUFFER_TEXT);
        let shaped = face.shape_text(&text, None, None);
        assert_eq!(shaped.len(), 1_600);
        assert!(shaped.len() > super::KEPT_BUFFER_GLYPHS);
        drop(shaped);
        assert!(!kept(), "a run that grew past the kept size frees its buffer");
    }

    /// The font file a face reads.
    fn bytes_of(face: &super::Face) -> &[u8] {
        face.faces.borrow_owner().as_ref()
    }

    #[test]
    fn built_in_faces_load_one_at_a_time() {
        let cells: &'static super::BuiltIn = Box::leak(Box::new(super::BuiltIn::new()));
        let catalog = super::Fonts::with_built_in(cells, None, &[]).unwrap();
        let loaded = || cells.0.iter().filter(|cell| cell.get().is_some()).count();

        let (id, slanted) = catalog.resolve(super::ARCHIVO, 400.0, false);
        assert_eq!((id, slanted), (super::ARCHIVO_REGULAR, false));
        assert_eq!(loaded(), 0, "resolving reads no face");

        assert_eq!(catalog.face_for(id, 'I'), Some(id));
        assert!(!catalog.shape(id, "Invoice 42").glyph_infos().is_empty());
        assert_eq!(catalog.face(id).weight, 400.0);
        assert_eq!(loaded(), 1);
        assert!(cells.0[super::ARCHIVO_REGULAR].get().is_some());
    }

    #[test]
    fn built_in_bytes_are_not_copied() {
        let catalog = fonts();

        for id in [super::ARCHIVO_REGULAR, super::ARCHIVO_SEMIBOLD, super::SYMBOLS_FACE] {
            let face = catalog.face(id);

            assert_eq!(bytes_of(&face).as_ptr(), super::SOURCES[id].data.as_ptr(), "{id}");
        }
    }

    #[test]
    fn a_request_font_with_the_bytes_of_a_built_in_face_resolves_to_the_request_copy() {
        use base64::Engine as _;

        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let archivo = super::SOURCES[super::ARCHIVO_REGULAR].data;
        let request = serde_json::json!([
            { "family": "Archivo", "weight": 400, "style": "normal", "src": super::STANDARD.encode(archivo) }
        ]);

        super::with_request_fonts(Some(&request), || {
            let catalog = fonts();
            let family = Family::from_name("Archivo").unwrap();
            let (id, slanted) = catalog.resolve(family, 400.0, false);

            assert!(id >= super::SOURCES.len(), "the request's face, not the built-in one: {id}");
            assert!(!slanted);
            assert_eq!(catalog.face_for(id, 'A'), Some(id));

            let face = catalog.face(id);
            assert_eq!(bytes_of(&face), archivo);
            assert_ne!(bytes_of(&face).as_ptr(), archivo.as_ptr());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn weights_and_styles_resolve_as_in_css() {
        let fonts = fonts();
        let archivo = Family::from_name("Archivo").expect("Archivo");
        let weight = |weight: f32, italic: bool| {
            let (id, slanted) = fonts.resolve(archivo, weight, italic);
            (fonts.face(id).weight, fonts.face(id).italic, slanted)
        };

        assert_eq!(weight(700.0, false), (700.0, false, false));
        assert_eq!(weight(500.0, false), (400.0, false, false));
        assert_eq!(weight(800.0, true), (700.0, true, false));
        assert_eq!(weight(300.0, true), (400.0, true, false));
        assert_eq!(choose_weight(&[(1, 300.0), (2, 600.0)], 450.0), Some(1));
    }

    #[test]
    fn a_family_list_takes_the_first_known_name_and_generic_names() {
        assert_eq!(Family::from_name("Brand, 'archivo', serif"), Family::from_name("Archivo"));
        assert_eq!(Family::from_name("Unknown, sans-serif"), Some(Family::HELVETICA));
        assert_eq!(Family::from_name("Comic Sans"), None);
        assert_eq!(Family::from_name("symbols"), None);
    }

    #[test]
    fn inline_descent_follows_the_face_size_and_line_height() {
        let catalog = fonts();
        let (face, _) = catalog.resolve(Family::HELVETICA, 400.0, false);
        let face = catalog.face(face);
        assert_eq!(face.inline_descent(9.6, None), 2.25);
        assert_eq!(face.inline_descent(15.0, None), 3.75);
        assert_eq!(face.inline_descent(9.6, Some(18.0)), 6.0);
        assert_eq!(face.inline_descent(9.6, Some(6.0)), 0.0);
    }
}
