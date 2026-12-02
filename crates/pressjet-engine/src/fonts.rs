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

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use harfrust::{
    Direction, FontRef, GlyphBuffer, ShapeOptions, ShapePlan, Shaper, ShaperData, UnicodeBuffer,
    script,
};
use krilla::text::{Font, GlyphId, KrillaGlyph};

use serde_json::Value;
use sha2::{Digest, Sha256};
use skrifa::{MetadataProvider, charmap::Charmap, raw::TableProvider, string::StringId};

self_cell::self_cell!(
    /// A shaping face over font bytes it owns.
    struct FontFaces {
        owner: Arc<[u8]>,

        #[covariant]
        dependent: ShapingFace,
    }
);

struct ShapingFace<'a> {
    metrics: skrifa::FontRef<'a>,
    charmap: Charmap<'a>,
    font: FontRef<'a>,
    shaper: ShaperData,
}

/// A font family of the catalog a document renders with: an index into its family names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Family(u16);

impl Family {
    pub const HELVETICA: Family = Family(0);
    const SYMBOLS: Family = Family(4);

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
                other => other,
            };

            fonts
                .families
                .iter()
                .position(|family| *family == key)
                .filter(|index| *index != usize::from(Family::SYMBOLS.0))
                .map(|index| Family(index as u16))
        })
    }
}

pub struct Face {
    faces: FontFaces,
    // Immutable OpenType plans for our two most frequent left-to-right segments.
    latin_plan: OnceLock<ShapePlan>,
    neutral_plan: OnceLock<ShapePlan>,
    pub font: Font,
    pub units_per_em: f32,
    inline_metrics: (f32, f32),
    /// Distances from the baseline as fractions of the font size; the descent is negative.
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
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

impl Face {
    fn shaper(&self) -> Shaper<'_> {
        let face = self.faces.borrow_dependent();
        face.shaper.shaper(&face.font).build()
    }

    fn charmap(&self) -> &Charmap<'_> {
        &self.faces.borrow_dependent().charmap
    }

    pub fn space_glyph(&self) -> u32 {
        self.charmap().map(' ').map_or(0, |id| id.to_u32())
    }

    pub fn flow_glyphs(&self, text: &str) -> Vec<KrillaGlyph> {
        let mut buffer = UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        let rtl = buffer.direction() == Direction::RightToLeft;
        let shaped = self.shaper().shape(buffer, ShapeOptions::new());
        let positions = shaped.glyph_positions();
        let mut groups = shaped.glyph_infos().chunk_by(|a, b| a.cluster == b.cluster).peekable();
        let mut glyphs = Vec::with_capacity(positions.len());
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
        glyphs
    }

    /// The part of a CSS line box below its baseline, in points. Use the face's
    /// own metrics rather than the standard-PDF metrics used to shape native text.
    pub fn inline_descent(&self, size: f32, line_height: Option<f32>) -> f32 {
        const CSS_PIXEL: f32 = 0.75;
        let (ascent, descent) = self.inline_metrics;
        let scale = size / (self.units_per_em * CSS_PIXEL);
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

    /// Whether the face has a glyph for the character.
    pub fn covers(&self, character: char) -> bool {
        match self.ascii.get(character as usize) {
            Some(covered) => *covered,
            None => self.charmap().map(character).is_some_and(|id| id.to_u32() != 0),
        }
    }

    fn load(
        data: Arc<[u8]>,
        family: Family,
        weight: f32,
        italic: bool,
        standard_metrics: Option<(f32, f32)>,
    ) -> Option<Face> {
        let faces = FontFaces::try_new(data.clone(), |data| {
            let metrics = skrifa::FontRef::new(data).map_err(|_| ())?;
            let charmap = metrics.charmap();
            let font = FontRef::new(data).map_err(|_| ())?;
            let shaper = ShaperData::new(&font);
            Ok::<_, ()>(ShapingFace { metrics, charmap, font, shaper })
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
        let bytes: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(data);
        let font = Font::new(bytes.into(), 0)?;

        Some(Face {
            faces,
            latin_plan: OnceLock::new(),
            neutral_plan: OnceLock::new(),
            font,
            units_per_em,
            inline_metrics: (ascender, descender),
            ascent,
            descent,
            line_gap,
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
    data: &'static [u8],
    /// Standard font ascent and descent, in thousandths of an em.
    standard_metrics: Option<(f32, f32)>,
}

/// The embedded family names, in the order of [`Family`] indices.
const BUILT_IN_FAMILIES: [&str; 5] = ["helvetica", "times-roman", "courier", "archivo", "symbols"];
const TIMES: Family = Family(1);
const COURIER: Family = Family(2);
const ARCHIVO: Family = Family(3);

macro_rules! source {
    ($family:expr, $weight:expr, $italic:expr, $file:literal, $metrics:expr) => {
        Source {
            family: $family,
            weight: $weight,
            italic: $italic,
            data: include_bytes!(concat!("../fonts/", $file)),
            standard_metrics: $metrics,
        }
    };
}

const SANS: Option<(f32, f32)> = Some((900.0, -200.0));
const MONO: Option<(f32, f32)> = Some((900.0, -230.0));
const SERIF: Option<(f32, f32)> = Some((900.0, -220.0));

const SOURCES: [Source; 19] = [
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
];

/// An index into the faces of a document's catalog.
pub type FaceId = usize;

/// The regular and bold faces the flow drawing uses.
pub const ARCHIVO_REGULAR: FaceId = 0;
pub const ARCHIVO_SEMIBOLD: FaceId = 1;
/// DejaVu Sans, the last face tried for a character.
const SYMBOLS_FACE: FaceId = 8;

/// The faces one document renders with.
pub struct Fonts {
    faces: Vec<Arc<Face>>,
    families: Vec<String>,
}

fn built_in() -> &'static [Arc<Face>] {
    static FACES: OnceLock<Vec<Arc<Face>>> = OnceLock::new();

    FACES.get_or_init(|| {
        SOURCES
            .iter()
            .map(|source| {
                let data: Arc<[u8]> = Arc::from(source.data);
                let face = Face::load(
                    data,
                    source.family,
                    source.weight,
                    source.italic,
                    source.standard_metrics,
                );

                Arc::new(face.expect("embedded fonts load"))
            })
            .collect()
    })
}

/// A face read from font bytes that are not embedded, before it joins a catalog.
#[derive(Clone)]
struct Added {
    family: String,
    weight: f32,
    italic: bool,
    data: Arc<[u8]>,
}

/// Faces the deployment installed, with their family names. Set once, before any rendering.
static INSTALLED: OnceLock<Vec<Added>> = OnceLock::new();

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
        let family = face.family.clone();
        self.faces.push(face);
        self.bytes = size;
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

pub(crate) fn with_font_catalog<T>(
    catalog: Option<&FontCatalog>,
    extra: Option<&Value>,
    render: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let mut added = read_request_fonts(extra)?;
    if let Some(catalog) = catalog {
        if added.len() + catalog.faces.len() > MAXIMUM_REQUEST_FACES {
            return Err(format!("at most {MAXIMUM_REQUEST_FACES} fonts per request"));
        }
        if catalog.bytes + added.iter().map(|face| face.data.len()).sum::<usize>()
            > MAXIMUM_REQUEST_FONT_BYTES
        {
            return Err("fonts exceed 24 MiB".into());
        }
        added.extend(catalog.faces.iter().cloned());
    }
    let catalog = Rc::new(Fonts::new(&added)?);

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
        let mut families: Vec<String> =
            BUILT_IN_FAMILIES.iter().map(|name| (*name).to_owned()).collect();
        let mut faces: Vec<Arc<Face>> = built_in().to_vec();
        let installed = INSTALLED.get().map_or(&[][..], Vec::as_slice);

        for added in installed.iter().chain(request) {
            let key = added.family.to_ascii_lowercase();
            let index = families.iter().position(|family| *family == key).unwrap_or_else(|| {
                families.push(key);
                families.len() - 1
            });
            let family = Family(u16::try_from(index).map_err(|_| "too many font families")?);

            faces.push(cached_face(&added.data, family, added.weight, added.italic)?);
        }

        Ok(Fonts { faces, families })
    }

    pub fn face(&self, id: FaceId) -> Arc<Face> {
        self.faces[id].clone()
    }

    /// The face that draws `character` for text set in `face`: that face when it has the glyph,
    /// or else Helvetica's face of the same weight and style, then the symbol face. `None` when
    /// no face can draw it.
    pub fn face_for(&self, face: FaceId, character: char) -> Option<FaceId> {
        let wanted = &self.faces[face];

        if wanted.covers(character) {
            return Some(face);
        }

        let (sans, _) = self.resolve(Family::HELVETICA, wanted.weight, wanted.italic);

        [sans, SYMBOLS_FACE].into_iter().find(|candidate| self.faces[*candidate].covers(character))
    }

    /// The weight the face was registered with.
    pub fn weight(&self, id: FaceId) -> f32 {
        self.faces[id].weight
    }

    /// Shapes left-to-right text in one face.
    pub fn shape(&self, face_id: FaceId, text: &str) -> GlyphBuffer {
        self.shape_run(face_id, text, false, None)
    }

    pub fn shape_run(
        &self,
        face_id: FaceId,
        text: &str,
        rtl: bool,
        context: Option<(&str, &str)>,
    ) -> GlyphBuffer {
        let mut buffer = UnicodeBuffer::new();
        buffer.push_str(text);
        if let Some((before, after)) = context {
            buffer.set_pre_context(before);
            buffer.set_post_context(after);
        }
        buffer.set_direction(if rtl { Direction::RightToLeft } else { Direction::LeftToRight });
        buffer.guess_segment_properties();

        let face = &self.faces[face_id];
        let shaper = face.shaper();
        if rtl {
            return shaper.shape(buffer, ShapeOptions::new());
        }
        let (slot, script) = match buffer.script() {
            script::LATIN => (&face.latin_plan, Some(script::LATIN)),
            script::UNKNOWN => (&face.neutral_plan, None),
            _ => return shaper.shape(buffer, ShapeOptions::new()),
        };
        let plan =
            slot.get_or_init(|| ShapePlan::new(&shaper, Direction::LeftToRight, script, None, &[]));
        shaper.shape(buffer, ShapeOptions::new().plan(Some(plan)))
    }

    /// Selects a face as CSS font matching does: the style first (an italic face, else an
    /// upright one to slant), then the weight by the CSS fallback rules. Also says whether the
    /// face must be slanted because the family has no italic.
    pub fn resolve(&self, family: Family, weight: f32, italic: bool) -> (FaceId, bool) {
        let of_family = || self.faces.iter().enumerate().filter(|(_, face)| face.family == family);
        let has_italic = of_family().any(|(_, face)| face.italic);
        let style = italic && has_italic;
        let mut candidates: Vec<(FaceId, f32)> = of_family()
            .filter(|(_, face)| face.italic == style)
            .map(|(id, face)| (id, face.weight))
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
const CACHED_FACES: usize = 64;
/// The most memory the request-font cache keeps, in charged bytes (see [`face_cost`]).
const CACHED_FACE_BYTES: usize = 48 << 20;

/// A face by the digest of its bytes and the family, weight and style it is registered under.
type FaceKey = ([u8; 32], u16, u32, bool);

/// What a cached face holds for as long as it stays cached: the font file once (the parsed face
/// and the PDF font borrow it rather than copy it) plus the structures built from it, which
/// grow with the file. The second allowance is the same size as the file, so a face is charged
/// twice its length.
fn face_cost(data: &[u8]) -> usize {
    data.len().saturating_mul(2)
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

/// Parsed faces by the digest of their bytes, so a font sent with every request is read once.
fn cached_face(
    data: &Arc<[u8]>,
    family: Family,
    weight: f32,
    italic: bool,
) -> Result<Arc<Face>, String> {
    let digest: [u8; 32] = Sha256::digest(data.as_ref()).into();
    let key = (digest, family.0, weight.to_bits(), italic);
    let mut cache = CACHE.lock().map_err(|_| "font cache unavailable")?;

    if let Some(found) = cache.get(&key) {
        return Ok(found);
    }

    let face = Arc::new(
        Face::load(data.clone(), family, weight, italic, None).ok_or("a font could not be read")?,
    );

    cache.insert(key, face_cost(data), face.clone());

    Ok(face)
}

/// What a font file says about itself: its family name, weight and whether it is italic. Fonts
/// whose license forbids embedding them in a document are refused.
fn describe(data: &[u8]) -> Result<(String, f32, bool), String> {
    let face = skrifa::FontRef::new(data).map_err(|_| "a font could not be read")?;
    let os2 = face.os2().ok();
    if os2.as_ref().is_some_and(|table| {
        let flags = table.fs_type() & 0xF;
        if table.version() <= 2 { flags != 0 && flags & 0xC == 0 } else { flags == 2 }
    }) {
        return Err("a font's license does not allow embedding it".into());
    }

    let name = |id| face.localized_strings(id).next().map(|value| value.to_string());
    let family = name(StringId::TYPOGRAPHIC_FAMILY_NAME)
        .or_else(|| name(StringId::FAMILY_NAME))
        .ok_or("a font has no family name")?;
    let weight = os2.as_ref().map_or(400, |table| table.us_weight_class());
    let italic = os2.is_some_and(|table| {
        table.fs_selection().contains(skrifa::raw::tables::os2::SelectionFlags::ITALIC)
    }) || face.post().is_ok_and(|post| post.italic_angle().to_bits() != 0);
    Ok((family, f32::from(weight), italic))
}

fn read_added(
    data: Vec<u8>,
    family: Option<&str>,
    weight: Option<f32>,
    italic: Option<bool>,
) -> Result<Added, String> {
    if data.len() > MAXIMUM_FACE_BYTES {
        return Err("a font exceeds 8 MiB".into());
    }

    let (own_family, own_weight, own_italic) = describe(&data)?;
    let family = family.map_or(own_family, str::to_owned);

    if family.is_empty()
        || family.len() > 64
        || family.contains(',')
        || family.chars().any(char::is_control)
    {
        return Err("a font family name must be 1 to 64 characters without commas".into());
    }

    Ok(Added {
        family,
        weight: weight.unwrap_or(own_weight),
        italic: italic.unwrap_or(own_italic),
        data: Arc::from(data),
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

            total += data.len();

            if total > MAXIMUM_REQUEST_FONT_BYTES {
                return Err("fonts exceed 24 MiB".into());
            }

            read_added(data, text("family")?, weight.map(|weight| weight as f32), italic)
        })
        .collect()
}

/// Installs fonts for every later render in this process, typically read from the deployment's
/// fonts directory at startup. Returns the family names, as the files name them. Only the first
/// call installs; a later one is refused.
pub fn install_fonts(files: Vec<Vec<u8>>) -> Result<Vec<String>, String> {
    let added = files
        .into_iter()
        .map(|data| read_added(data, None, None, None))
        .collect::<Result<Vec<_>, _>>()?;
    let mut names: Vec<String> = added.iter().map(|added| added.family.clone()).collect();

    // Every face must also load for shaping and PDF writing.
    for added in &added {
        Face::load(added.data.clone(), Family(0), added.weight, added.italic, None)
            .ok_or("a font could not be read")?;
    }

    INSTALLED.set(added).map_err(|_| "fonts are already installed")?;
    names.sort();
    names.dedup();

    Ok(names)
}

/// The families every document can name: the embedded ones and those installed.
pub fn font_families() -> Vec<String> {
    let mut names: Vec<String> =
        ["Helvetica", "Times-Roman", "Courier", "Archivo"].map(str::to_owned).to_vec();

    for added in INSTALLED.get().map_or(&[][..], Vec::as_slice) {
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
        CACHE, CACHED_FACE_BYTES, FaceKey, Family, cached_face, choose_weight, face_cost, fonts,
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

    fn cache_bytes() -> usize {
        CACHE.lock().unwrap().bytes
    }

    fn is_cached(data: &[u8], family: Family) -> bool {
        let key: FaceKey = (sha2::Sha256::digest(data).into(), family.0, 400.0f32.to_bits(), false);
        CACHE.lock().unwrap().get(&key).is_some()
    }

    #[test]
    fn the_font_cache_never_exceeds_its_byte_cap() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let family = Family(7);
        let mut held = Vec::new();

        for seed in 0..20 {
            let data = padded_font(seed, 4 << 20);
            held.push(cached_face(&data, family, 400.0, false).unwrap());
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
        let length = CACHED_FACE_BYTES / 8 + 1024;
        assert!(face_cost(&vec![0; length]) > CACHED_FACE_BYTES / 4);
        let data = padded_font(1000, length);
        let before = cache_bytes();
        let face = cached_face(&data, Family(7), 400.0, false).unwrap();

        assert!(!is_cached(&data, Family(7)));
        assert_eq!(cache_bytes(), before);
        assert_ne!(face.space_glyph(), u32::MAX);
    }

    #[test]
    fn a_cached_font_still_shapes_identically() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let data = padded_font(2000, 1 << 20);
        let first = cached_face(&data, Family(7), 400.0, false).unwrap();
        let second = cached_face(&data, Family(7), 400.0, false).unwrap();
        assert!(Arc::ptr_eq(&first, &second));

        let glyphs = |face: &super::Face| {
            face.flow_glyphs("Office naïve 1.234")
                .iter()
                .map(|glyph| format!("{glyph:?}"))
                .collect::<Vec<_>>()
        };
        let fresh = super::Face::load(data.clone(), Family(7), 400.0, false, None).unwrap();
        assert_eq!(glyphs(&second), glyphs(&fresh));
    }

    #[test]
    fn repeated_shapes_match_fresh_plans_across_faces_and_scripts() {
        let catalog = fonts();
        for family in [Family::HELVETICA, Family::from_name("Archivo").unwrap()] {
            let (id, _) = catalog.resolve(family, 400.0, false);
            for text in ["Page 12", "€ 1.234", "Ελλάδα", "office naïve", "", "42"] {
                let mut buffer = harfrust::UnicodeBuffer::new();
                buffer.push_str(text);
                buffer.set_direction(harfrust::Direction::LeftToRight);
                buffer.guess_segment_properties();
                let expected =
                    catalog.face(id).shaper().shape(buffer, harfrust::ShapeOptions::new());
                let actual = catalog.shape(id, text);
                let glyphs = |b: &harfrust::GlyphBuffer| {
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
