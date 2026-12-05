//! CSS box shadows: a closed parser, the blurred mask of a rounded rectangle, and a cache that
//! makes each distinct mask once per document.
//!
//! The grammar is a bounded subset of CSS `box-shadow`: up to [`MAXIMUM_SHADOWS`] outer shadows,
//! each an x and a y offset, an optional blur and spread, all in points, and a CSS color written
//! before or after the lengths. `none` is no shadow; `inset` and other units are refused.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use krilla::image::{BitsPerComponent, CustomImage, Image, ImageColorspace};

use crate::layout::style::Color;

/// The most shadows one node may have.
pub const MAXIMUM_SHADOWS: usize = 4;
/// The largest blur, in points.
pub const MAXIMUM_BLUR: f32 = 64.0;
/// The mask pixels a document may make, counting each distinct mask once.
pub const MAXIMUM_SHADOW_PIXELS: u64 = 4_000_000;
/// Why a blurred shadow whose new mask would pass [`MAXIMUM_SHADOW_PIXELS`] even at its lowest
/// resolution is left out. The document still renders: the shadow is not painted, and `check`
/// reports `shadow_budget`.
pub const BUDGET: &str = "Shadow budget exceeded";
/// Why a mask the image library cannot take is refused; it takes every mask this module makes.
const MASK: &str = "A shadow mask could not be made";

/// The farthest a shadow may be offset or spread, in points.
const MAXIMUM_OFFSET: f32 = 1_000.0;
/// Mask pixels per point times the blur in points: a mask has 4 pixels per deviation of its
/// Gaussian (the deviation is half the blur), enough for a smooth edge, so a wide blur needs far
/// fewer pixels per point than a narrow one.
const SCALE_TIMES_BLUR: f32 = 8.0;
/// The most and the fewest mask pixels per point. The most keeps the shape's edge sharp under a
/// small blur; the fewest, 4 points a pixel, bounds how coarse a wide blur or a smaller mask gets.
const MAXIMUM_MASK_SCALE: f32 = 2.0;
const MINIMUM_MASK_SCALE: f32 = 0.25;
/// The mask's longer side in pixels at most; a long box's mask has fewer pixels per point.
const MAXIMUM_MASK_SIDE: f32 = 512.0;
/// How many times a new mask that passes the budget is tried again at half its resolution, at
/// most down to [`MINIMUM_MASK_SCALE`], before its shadow is left out.
const SMALLER_MASKS: usize = 2;
/// Cache keys round sizes to quarter points.
const STEPS_PER_POINT: f32 = 4.0;
/// Samples per pixel along each axis when the rounded rectangle is rasterized.
const SAMPLES: usize = 4;

/// Why a shadow that is not lengths and a color is refused.
const SHADOW: &str = "A shadow is an x and a y offset, an optional blur and spread in points, and a CSS color, such as 0 4pt 12pt rgba(0, 0, 0, 0.25)";
const INSET: &str = "Inset shadows are not available";
const COUNT: &str = "A node has at most 4 shadows";
const BLUR: &str = "A shadow's blur is from 0 to 64pt";
const OFFSET: &str = "A shadow's offsets and spread are within 1000pt";
/// Every refusal of a shadow's value, as `check` maps them to their fix.
#[cfg(test)]
pub(super) const REFUSALS: [&str; 5] = [SHADOW, INSET, COUNT, BLUR, OFFSET];

/// One outer shadow, in points: the box's shape moved by `x` and `y`, grown by `spread` on every
/// side and blurred by `blur`, as CSS draws it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
}

/// A node's `boxShadow`: its shadows, the first on top, and the JSON Pointer of the property, which
/// names it when the document's masks pass their budget.
#[derive(Clone, Debug, PartialEq)]
pub struct BoxShadow {
    pub shadows: Vec<Shadow>,
    pub place: String,
}

impl Shadow {
    pub fn parse_list(text: &str) -> Result<Vec<Shadow>, &'static str> {
        let text = text.trim();

        if text.eq_ignore_ascii_case("none") {
            return Ok(Vec::new());
        }

        let mut shadows = Vec::new();

        for item in pieces(text, |byte| byte == b',')? {
            if item.is_empty() {
                return Err(SHADOW);
            }
            if shadows.len() == MAXIMUM_SHADOWS {
                return Err(COUNT);
            }
            shadows.push(Shadow::parse(item)?);
        }

        Ok(shadows)
    }

    /// One shadow: two to four lengths side by side, and at most one color before or after them.
    fn parse(text: &str) -> Result<Shadow, &'static str> {
        let mut lengths = Vec::with_capacity(4);
        let mut color = None;
        let mut last_length = None;

        let words = pieces(text, |byte| byte.is_ascii_whitespace())?;

        for (index, word) in words.into_iter().filter(|word| !word.is_empty()).enumerate() {
            if word.eq_ignore_ascii_case("inset") {
                return Err(INSET);
            }

            if let Some(length) = points(word) {
                let apart = last_length.is_some_and(|last| last + 1 != index);

                if apart || lengths.len() == 4 {
                    return Err(SHADOW);
                }
                lengths.push(length);
                last_length = Some(index);
            } else if color.is_none() {
                color = Some(Color::parse(word).ok_or(SHADOW)?);
            } else {
                return Err(SHADOW);
            }
        }

        let [x, y, rest @ ..] = lengths.as_slice() else { return Err(SHADOW) };
        let blur = rest.first().copied().unwrap_or(0.0);
        let spread = rest.get(1).copied().unwrap_or(0.0);

        if !(0.0..=MAXIMUM_BLUR).contains(&blur) {
            return Err(BLUR);
        }

        if [*x, *y, spread].iter().any(|length| length.abs() > MAXIMUM_OFFSET) {
            return Err(OFFSET);
        }

        Ok(Shadow { x: *x, y: *y, blur, spread, color: color.unwrap_or(Color::BLACK) })
    }

    /// Whether the shadow has no blur once rounded to the cache's quarter points: it is the shape
    /// filled with the color, and needs no mask.
    pub fn is_sharp(&self) -> bool {
        steps(self.blur) == 0
    }
}

/// A length in points: a number, or a number followed by `pt`.
fn points(word: &str) -> Option<f32> {
    let number = match word.len().checked_sub(2) {
        Some(end) if word.is_char_boundary(end) && word[end..].eq_ignore_ascii_case("pt") => {
            &word[..end]
        }
        _ => word,
    };

    number.parse::<f32>().ok().filter(|number| number.is_finite())
}

/// `text` split at each byte `separate` accepts outside parentheses, each piece trimmed.
fn pieces(text: &str, separate: impl Fn(u8) -> bool) -> Result<Vec<&str>, &'static str> {
    let mut pieces = Vec::new();
    let mut depth = 0_u32;
    let mut start = 0;

    for (index, byte) in text.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => depth = depth.checked_sub(1).ok_or(SHADOW)?,
            _ if depth == 0 && separate(byte) => {
                pieces.push(text[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }

    if depth != 0 {
        return Err(SHADOW);
    }
    pieces.push(text[start..].trim());

    Ok(pieces)
}

/// A length in the cache's quarter points.
fn steps(points: f32) -> u32 {
    (points.max(0.0) * STEPS_PER_POINT).round() as u32
}

/// An 8-bit alpha mask, row by row from the top left.
pub struct Mask {
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

/// The pixel size of the mask of a `width` by `height` shape blurred by `blur`: it reaches `blur`
/// points beyond the shape on every side.
fn mask_size(width: f32, height: f32, blur: f32, scale: f32) -> (u32, u32) {
    let side = |length: f32| ((length + 2.0 * blur) * scale).ceil().max(1.0) as u32;

    (side(width), side(height))
}

/// An 8-bit alpha mask of a rounded rectangle blurred by `blur`, at `scale` pixels per point.
///
/// The rectangle is sampled 4 by 4 times per pixel, then blurred by three box blurs along each
/// axis, the W3C approximation of a Gaussian of deviation `blur / 2`. The arithmetic is plain IEEE
/// operations and integers, so every platform makes the same mask.
pub fn mask(width: f32, height: f32, radius: [f32; 4], blur: f32, scale: f32) -> Mask {
    let (mask_width, mask_height) = mask_size(width, height, blur, scale);
    let (columns, rows) = (mask_width as usize, mask_height as usize);
    let mut alpha = vec![0_u8; columns * rows];
    let margin = blur * scale;
    let shape = [margin, margin, margin + width * scale, margin + height * scale];

    rasterize(&mut alpha, columns, shape, radius.map(|radius| radius * scale));

    let deviation = blur / 2.0 * scale;
    let size = (12.0 * deviation * deviation / 3.0 + 1.0).sqrt().round() as usize;

    if size > 1 {
        let passes = box_passes(size);
        let mut line = vec![0_u8; columns.max(rows)];
        let mut scratch = line.clone();

        for row in alpha.chunks_exact_mut(columns) {
            for (before, after) in passes {
                box_blur(row, &mut scratch[..columns], before, after);
            }
        }

        for column in 0..columns {
            let line = &mut line[..rows];

            for (row, value) in line.iter_mut().enumerate() {
                *value = alpha[row * columns + column];
            }
            for (before, after) in passes {
                box_blur(line, &mut scratch[..rows], before, after);
            }
            for (row, value) in line.iter().enumerate() {
                alpha[row * columns + column] = *value;
            }
        }
    }

    Mask { width: mask_width, height: mask_height, alpha }
}

/// Fills `alpha` with the coverage of the rounded rectangle `shape` (left, top, right, bottom, in
/// pixels) whose corner radii run clockwise from the top left.
fn rasterize(alpha: &mut [u8], columns: usize, shape: [f32; 4], radii: [f32; 4]) {
    let samples = SAMPLES as f32;
    let full = (SAMPLES * SAMPLES) as u32;
    let mut coverage = vec![0_u32; columns];

    for (row, pixels) in alpha.chunks_exact_mut(columns).enumerate() {
        coverage.fill(0);

        for sample in 0..SAMPLES {
            let y = row as f32 + (sample as f32 + 0.5) / samples;
            let Some((left, right)) = span(shape, radii, y) else { continue };
            // Sample `s` of the row sits at (s + 0.5) / SAMPLES.
            let first = (left * samples - 0.5).ceil().max(0.0) as usize;
            let end = ((right * samples - 0.5).floor() + 1.0).max(0.0) as usize;

            for index in first..end.min(columns * SAMPLES) {
                coverage[index / SAMPLES] += 1;
            }
        }

        for (pixel, count) in pixels.iter_mut().zip(&coverage) {
            *pixel = ((count * 255 + full / 2) / full) as u8;
        }
    }
}

/// Where the rounded rectangle crosses the row at height `y`, from its left edge to its right.
fn span(shape: [f32; 4], radii: [f32; 4], y: f32) -> Option<(f32, f32)> {
    let [left, top, right, bottom] = shape;
    let [top_left, top_right, bottom_right, bottom_left] = radii;

    if y < top || y > bottom {
        return None;
    }

    // How far a corner of `radius` pulls the edge in, `depth` from the side it rounds.
    let inset = |radius: f32, depth: f32| {
        if depth >= radius {
            return 0.0;
        }
        let rise = radius - depth;

        radius - (radius * radius - rise * rise).max(0.0).sqrt()
    };
    let (from_top, from_bottom) = (y - top, bottom - y);
    let side = |upper: f32, lower: f32| {
        if from_top < upper {
            inset(upper, from_top)
        } else if from_bottom < lower {
            inset(lower, from_bottom)
        } else {
            0.0
        }
    };

    Some((left + side(top_left, bottom_left), right - side(top_right, bottom_right)))
}

/// The three box blurs that approximate a Gaussian with boxes of `size` pixels, as pixels before
/// and after the output pixel. An even size cannot be centered: the first box leans left, the
/// second right and the third is one pixel wider, as the W3C filter effects do.
fn box_passes(size: usize) -> [(usize, usize); 3] {
    let half = size / 2;

    if size % 2 == 1 {
        [(half, half); 3]
    } else {
        [(half, half - 1), (half - 1, half), (half, half)]
    }
}

/// Replaces each value of `line` with the rounded mean of the box from `before` values before it
/// to `after` values after it; values past either end count as zero.
fn box_blur(line: &mut [u8], scratch: &mut [u8], before: usize, after: usize) {
    let size = (before + after + 1) as u32;
    let mut sum: u32 = line.iter().take(after + 1).map(|value| u32::from(*value)).sum();

    for (index, mean) in scratch.iter_mut().enumerate() {
        *mean = ((sum + size / 2) / size) as u8;

        if let Some(value) = line.get(index + after + 1) {
            sum += u32::from(*value);
        }
        if let Some(start) = index.checked_sub(before) {
            sum -= u32::from(line[start]);
        }
    }

    line.copy_from_slice(scratch);
}

/// A mask as an image: its alpha is the mask and its gray is unused, so the image is drawn as an
/// alpha mask whatever the shadow's color.
#[derive(Clone, Hash)]
struct AlphaImage {
    gray: Arc<[u8]>,
    alpha: Arc<[u8]>,
    size: (u32, u32),
}

impl CustomImage for AlphaImage {
    fn color_channel(&self) -> &[u8] {
        &self.gray
    }

    fn alpha_channel(&self) -> Option<&[u8]> {
        Some(&self.alpha)
    }

    fn bits_per_component(&self) -> BitsPerComponent {
        BitsPerComponent::Eight
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn icc_profile(&self) -> Option<&[u8]> {
        None
    }

    fn color_space(&self) -> ImageColorspace {
        ImageColorspace::Luma
    }
}

/// A mask image and where it goes. The shadow's color is filled through it.
#[derive(Clone)]
pub struct Painted {
    pub image: Image,
    /// The image's size in points.
    pub size: (f32, f32),
    /// The center of the shape in the image, in points from its top left corner.
    pub center: (f32, f32),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    width: u32,
    height: u32,
    radius: [u32; 4],
    blur: u32,
}

impl Key {
    /// The key of a `width` by `height` shape with corner `radius`, blurred by `blur`: its sizes
    /// rounded to quarter points.
    fn new(width: f32, height: f32, radius: [f32; 4], blur: f32) -> Key {
        Key {
            width: steps(width),
            height: steps(height),
            radius: radius.map(steps),
            blur: steps(blur),
        }
    }

    /// The shape's width and height and the blur in points, as the mask is made from them. The
    /// mask is made from the rounded sizes, so the first shadow of a key does not decide how the
    /// others look.
    fn points(self) -> (f32, f32, f32) {
        let points = |steps: u32| steps as f32 / STEPS_PER_POINT;

        (points(self.width), points(self.height), points(self.blur))
    }

    /// The mask's pixels per point, from the finest to the coarsest a tight budget may take: the
    /// first follows the blur within [`MINIMUM_MASK_SCALE`] and [`MAXIMUM_MASK_SCALE`], lowered
    /// so the longer side stays within [`MAXIMUM_MASK_SIDE`]; each next one is half the one
    /// before, down to [`MINIMUM_MASK_SCALE`].
    fn scales(self) -> impl Iterator<Item = f32> {
        let (width, height, blur) = self.points();
        let finest = (SCALE_TIMES_BLUR / blur)
            .clamp(MINIMUM_MASK_SCALE, MAXIMUM_MASK_SCALE)
            .min(MAXIMUM_MASK_SIDE / (width.max(height) + 2.0 * blur));

        let half = |scale: &f32| Some(scale / 2.0).filter(|half| *half >= MINIMUM_MASK_SCALE);

        std::iter::successors(Some(finest), half).take(SMALLER_MASKS + 1)
    }

    /// The finest pixels per point at which the key's mask still fits a document that has made
    /// `pixels` so far, counted in: the shadow is drawn coarser rather than left out. A mask that
    /// fits at none of its [`Key::scales`] is [`BUDGET`], and the count is left as it was, so a
    /// smaller mask may still fit.
    fn charge(self, pixels: &mut u64) -> Result<f32, &'static str> {
        let (width, height, blur) = self.points();

        for scale in self.scales() {
            let (columns, rows) = mask_size(width, height, blur, scale);
            let total = pixels.saturating_add(u64::from(columns) * u64::from(rows));

            if total <= MAXIMUM_SHADOW_PIXELS {
                *pixels = total;

                return Ok(scale);
            }
        }

        Err(BUDGET)
    }
}

/// The masks a document has drawn, by their shape and blur rounded to quarter points: the same
/// shadow on 500 rows, in any color or opacity, is one image. Each distinct mask counts against
/// [`MAXIMUM_SHADOW_PIXELS`] at the resolution it was made, which is that of its first use;
/// drawing it again is free.
#[derive(Default)]
pub struct ShadowCache {
    images: HashMap<Key, Painted>,
    pixels: u64,
}

impl ShadowCache {
    /// The mask of a `width` by `height` shape with corner `radius`, blurred by `blur`, made once
    /// per document. A new mask that would pass the budget is made coarser; one that passes it
    /// even at its coarsest is [`BUDGET`]: its shadow is left out.
    pub fn image(
        &mut self,
        width: f32,
        height: f32,
        radius: [f32; 4],
        blur: f32,
    ) -> Result<Painted, &'static str> {
        let key = Key::new(width, height, radius, blur);

        if let Some(painted) = self.images.get(&key) {
            return Ok(painted.clone());
        }

        let scale = key.charge(&mut self.pixels)?;
        let (width, height, blur) = key.points();

        let mask = mask(
            width,
            height,
            key.radius.map(|steps| steps as f32 / STEPS_PER_POINT),
            blur,
            scale,
        );
        let size = (mask.width, mask.height);
        let gray = vec![0; mask.alpha.len()].into();
        let image = AlphaImage { gray, alpha: mask.alpha.into(), size };
        let painted = Painted {
            image: Image::from_custom(image, false).map_err(|_| MASK)?,
            size: (mask.width as f32 / scale, mask.height as f32 / scale),
            center: (blur + width / 2.0, blur + height / 2.0),
        };

        self.images.insert(key, painted.clone());

        Ok(painted)
    }
}

/// The masks a document would make, counted as [`ShadowCache`] counts them but without making
/// them: `check` follows the shadows the painter will leave out.
#[derive(Default)]
pub struct ShadowBudget {
    keys: HashSet<Key>,
    pixels: u64,
}

impl ShadowBudget {
    /// Whether [`ShadowCache::image`] makes or finds the mask of this shape and blur, at this
    /// point of the document: it is counted as the cache counts it.
    pub fn admits(&mut self, width: f32, height: f32, radius: [f32; 4], blur: f32) -> bool {
        let key = Key::new(width, height, radius, blur);

        if self.keys.contains(&key) {
            return true;
        }
        if key.charge(&mut self.pixels).is_err() {
            return false;
        }
        self.keys.insert(key);

        true
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BUDGET, Color, Key, MAXIMUM_SHADOW_PIXELS, MINIMUM_MASK_SCALE, Shadow, ShadowBudget,
        ShadowCache, mask,
    };

    #[test]
    fn parses_css_shadows_and_refuses_inset() {
        let shadows =
            Shadow::parse_list("0 4pt 12pt rgba(0,0,0,0.25), 0 1pt 2pt 1pt #0003").unwrap();
        assert_eq!((shadows[0].y, shadows[0].blur, shadows[0].spread), (4.0, 12.0, 0.0));
        assert_eq!(shadows[1].spread, 1.0);
        assert_eq!(
            Shadow::parse_list("inset 0 0 4pt #000"),
            Err("Inset shadows are not available")
        );
        assert!(Shadow::parse_list("0 0 65pt #000").is_err());
    }

    #[test]
    fn the_mask_is_opaque_inside_and_fades_to_nothing_within_the_blur() {
        let mask = mask(100.0, 40.0, [0.0; 4], 8.0, 1.0);
        let at = |x: u32, y: u32| mask.alpha[(y * mask.width + x) as usize];
        assert_eq!(at(mask.width / 2, mask.height / 2), 255);
        assert_eq!(at(0, 0), 0);
        let edge = at(8, mask.height / 2); // on the rectangle's left edge
        assert!((110..=145).contains(&edge));
    }

    #[test]
    fn a_zero_blur_shadow_needs_no_mask() {
        assert!(Shadow::parse_list("2pt 2pt #000").unwrap()[0].is_sharp());
    }

    #[test]
    fn colors_go_before_or_after_the_lengths_and_default_to_black() {
        let [first, second, third] =
            Shadow::parse_list("#ff0000 1 2, 3pt -4PT 5pt -1pt rgba(0, 0, 255, 0.5), 0 0").unwrap()
                [..]
        else {
            panic!()
        };

        assert_eq!(
            first,
            Shadow {
                x: 1.0,
                y: 2.0,
                blur: 0.0,
                spread: 0.0,
                color: Color { red: 255, green: 0, blue: 0, alpha: 1.0 },
            }
        );
        assert_eq!((second.x, second.y, second.spread, second.color.blue), (3.0, -4.0, -1.0, 255));
        assert_eq!(third.color, Color::BLACK);
        assert_eq!(Shadow::parse_list(" none "), Ok(Vec::new()));
    }

    #[test]
    fn refuses_what_it_does_not_draw() {
        for wrong in [
            "",
            "0",
            "1 2 3 4 5 #000",
            "1 #000 2",
            "1 2 #000 #fff",
            "1px 2px #000",
            "1 2 -3 #000",
            "1 2 nonsense",
            "1 2 rgba(0, 0, 0",
            "1 2 #000,",
            "1 2 #000,,1 2 #000",
            "1 2 inf #000",
            "1001 0 #000",
            "0 0 0 -1001 #000",
        ] {
            assert!(Shadow::parse_list(wrong).is_err(), "{wrong}");
        }

        let five = ["0 1pt #000"; 5].join(", ");
        assert_eq!(Shadow::parse_list(&five), Err("A node has at most 4 shadows"));
        assert_eq!(Shadow::parse_list(&five[..five.len() - 12]).map(|list| list.len()), Ok(4));
        assert!(Shadow::parse_list("0 0 64pt #000").is_ok());
        assert!(!Shadow::parse_list("0 0 0.2pt #000").unwrap()[0].is_sharp());
        assert!(Shadow::parse_list("0 0 0.1pt #000").unwrap()[0].is_sharp());
    }

    #[test]
    fn the_mask_is_symmetric_and_leaves_rounded_corners_out() {
        let mask = mask(60.0, 40.0, [20.0, 0.0, 0.0, 0.0], 4.0, 2.0);
        let at = |x: u32, y: u32| mask.alpha[(y * mask.width + x) as usize];
        let (width, height) = (mask.width, mask.height);

        assert_eq!((width, height), (136, 96));
        // Mirror images across the vertical axis, away from the rounded corner.
        for x in 0..width {
            assert_eq!(at(x, height - 20), at(width - 1 - x, height - 20), "{x}");
        }
        // The square corner is covered; the rounded one is not.
        assert!(at(width - 12, 12) > 100, "{}", at(width - 12, 12));
        assert!(at(12, 12) < 3, "{}", at(12, 12));
        assert_eq!(at(width / 2, height / 2), 255);
    }

    #[test]
    fn the_cache_makes_each_mask_once_and_counts_it_against_the_budget() {
        let mut cache = ShadowCache::default();
        let first = cache.image(100.0, 40.0, [4.0; 4], 8.0).unwrap();
        // Within an eighth of a point the key is the same.
        let again = cache.image(100.1, 39.9, [4.05; 4], 8.0).unwrap();

        assert_eq!(first.image, again.image);
        // An 8pt blur is a Gaussian of deviation 4pt: one pixel a point gives it 4 pixels.
        assert_eq!(cache.pixels, 116 * 56);
        assert_eq!(first.size, (116.0, 56.0));
        assert_eq!(first.center, (58.0, 28.0));

        let wider = cache.image(101.0, 40.0, [4.0; 4], 8.0).unwrap();
        assert_ne!(first.image, wider.image);
        assert_eq!(cache.pixels, 116 * 56 + 117 * 56);

        // A long box keeps its mask within 512 pixels.
        let long = cache.image(2000.0, 20.0, [0.0; 4], 24.0).unwrap();
        assert_eq!(long.image.size().0, 512);

        let mut cache = ShadowCache::default();
        let mut refusal = Ok(());

        for width in 1..=400 {
            if let Err(reason) = cache.image(400.0 + width as f32, 400.0, [0.0; 4], 8.0) {
                refusal = Err(reason);
                break;
            }
        }
        assert_eq!(refusal, Err(BUDGET));
        assert!(cache.pixels <= MAXIMUM_SHADOW_PIXELS);
    }

    #[test]
    fn a_wide_blur_needs_fewer_pixels_per_point_than_a_narrow_one() {
        let scale = |blur: f32| Key::new(200.0, 120.0, [9.0; 4], blur).scales().next().unwrap();

        assert_eq!(scale(1.0), 2.0);
        assert_eq!(scale(4.0), 2.0);
        assert_eq!(scale(11.25), 8.0 / 11.25);
        assert_eq!(scale(32.0), MINIMUM_MASK_SCALE);
        assert_eq!(scale(64.0), MINIMUM_MASK_SCALE);
        // A wide blur on a small box: still the coarsest scale, a mask of 34 by 34 pixels.
        let small = ShadowCache::default().image(8.0, 8.0, [0.0; 4], 64.0).unwrap();
        assert_eq!(small.image.size(), (34, 34));
    }

    #[test]
    fn past_the_budget_a_new_mask_is_made_coarser_before_its_shadow_is_left_out() {
        let mut cache = ShadowCache::default();
        let mut sizes = Vec::new();

        // A 1pt blur on a 250pt box: 504 pixels a side at 2 pixels a point, 126 at the coarsest.
        for width in 0..40 {
            match cache.image(250.0 + width as f32 / 4.0, 250.0, [0.0; 4], 1.0) {
                Ok(painted) => sizes.push(painted.image.size().1),
                Err(reason) => {
                    assert_eq!(reason, BUDGET);
                    break;
                }
            }
        }

        let (fine, coarser) = (sizes[0], *sizes.last().unwrap());
        assert_eq!((fine, coarser), (504, 126), "{sizes:?}");
        assert!(sizes.contains(&252), "{sizes:?}");
        assert!(sizes.len() > 15 && sizes.len() < 40, "{sizes:?}");
        assert!(cache.pixels <= MAXIMUM_SHADOW_PIXELS);
        // Every use of a shape shares its first mask, coarse or not.
        let again = cache.image(250.0, 250.0, [0.0; 4], 1.0).unwrap();
        assert_eq!(again.image.size().1, 504);
    }

    #[test]
    fn the_budget_leaves_out_the_shadows_the_cache_refuses() {
        let mut cache = ShadowCache::default();
        let mut budget = ShadowBudget::default();
        let mut refused = 0;

        // Growing shapes until the budget is past, then a repeat and a small new one that fit.
        for width in (1..=60).chain([1, 0]) {
            let (width, height) =
                if width == 0 { (10.0, 10.0) } else { (300.0 + width as f32, 500.0) };
            let made = cache.image(width, height, [2.0; 4], 2.0).is_ok();

            assert_eq!(budget.admits(width, height, [2.0; 4], 2.0), made, "{width}");
            refused += usize::from(!made);
        }
        assert!(refused > 0);
        assert_eq!(budget.pixels, cache.pixels);
        assert!(cache.image(301.0, 500.0, [2.0; 4], 2.0).is_ok(), "a mask made is kept");
        assert!(cache.image(10.0, 10.0, [2.0; 4], 2.0).is_ok(), "a small new mask still fits");
    }
}
