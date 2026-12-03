//! Write a narrow PDF object graph from sanitized raster pages.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::hayro_syntax::Filter;
use hayro::hayro_interpret::hayro_syntax::object::dict::keys::{
    COLUMNS, DECODE_PARMS, DP, H, HEIGHT, MASK, SMASK, W, WIDTH,
};
use hayro::hayro_interpret::hayro_syntax::object::{
    Array, Dict, Object as SyntaxObject, Stream as SyntaxStream,
};
use hayro::hayro_interpret::kurbo::PathEl;
use hayro::hayro_interpret::kurbo::{Affine, BezPath, Rect, Shape};
use hayro::hayro_interpret::pattern::{Pattern, ShadingPattern};
use hayro::hayro_interpret::shading::{ShadingType, Triangle};
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, Paint, SoftMask, TransformExt, interpret_page,
};
use hayro::vello_cpu::{
    Pixels, Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit,
    color::palette::css::WHITE, peniko::ImageAlphaType,
};
use hayro::{RenderCache, RenderSettings, render_into};
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};

use super::{Deadline, RedactionError, RedactionRegion, Result, Source};
use crate::limits::Limits;

const PREVIEW_BANNER: f64 = 20.0;
/// The drawing work one redaction may rasterize. Each path, clip, image and transparency group
/// costs its elements plus the device pixels its bounding box covers on the page / 1024; each
/// glyph costs 16 and each decoded image pixel 1/64. Every page is measured before any is
/// rasterized. The repository's PDF corpus measures at most about 1.05 million for 17 pages.
pub(super) const MAX_RENDER_WORK: u64 = 20_000_000;
const GLYPH_WORK: u64 = 16;
/// Device pixels per unit of area work.
const AREA_PIXELS: f64 = 1024.0;
/// Function operations per unit of work: a calculator operator takes about 1.3 ns per pixel in a
/// release build, so the work budget allows about 1.3 billion, some 1.6 seconds.
const FUNCTION_OPERATIONS: u64 = 64;
/// Pixels one image, with its masks, may decode to.
pub(super) const MAX_IMAGE_PIXELS: u64 = 64 * 1024 * 1024;
/// Device callbacks between two reads of the clock.
const DEADLINE_STRIDE: u32 = 256;

/// Measures a page's drawing work without rasterizing it, reading the clock as it goes.
struct Work<'d> {
    units: u64,
    deadline: &'d Deadline,
    calls: u32,
    timed_out: bool,
    /// The page in device pixels.
    page: Rect,
    /// The most function operations one device pixel of any shading in the document takes.
    shading_sample: u64,
}

impl Work<'_> {
    /// The area work of a device-space box, clipped to the page.
    fn area(&self, bounds: Rect) -> u64 {
        let covered = bounds.intersect(self.page);
        if covered.is_finite() && covered.width() > 0.0 && covered.height() > 0.0 {
            (covered.area() / AREA_PIXELS).ceil() as u64
        } else if bounds.is_finite() {
            0
        } else {
            (self.page.area() / AREA_PIXELS).ceil() as u64
        }
    }

    /// The work of rasterizing a mesh shading's triangles: one unit for each device pixel of each
    /// triangle's box on the page, which the interpreter visits to sample it; patches count as
    /// the triangles they are split into. A mesh past the triangle limit takes all the budget.
    fn mesh(&self, shading: &ShadingPattern) -> u64 {
        let mut split = Vec::new();
        let given: &[Triangle] = match shading.shading.shading_type.as_ref() {
            ShadingType::TriangleMesh { triangles, .. } => triangles,
            ShadingType::CoonsPatchMesh { patches, .. } => {
                for patch in patches {
                    patch.to_triangles(&mut split);
                }
                &[]
            }
            ShadingType::TensorProductPatchMesh { patches, .. } => {
                for patch in patches {
                    patch.to_triangles(&mut split);
                }
                &[]
            }
            _ => return 0,
        };
        if (given.len() + split.len()) as u64 > super::expansion::MAX_MESH_TRIANGLES {
            return u64::MAX;
        }
        given
            .iter()
            .chain(split.iter())
            .map(|triangle| {
                let covered = shading
                    .matrix
                    .transform_rect_bbox(triangle.bounding_box())
                    .intersect(self.page);
                if covered.is_finite() && covered.width() > 0.0 && covered.height() > 0.0 {
                    covered.area().ceil() as u64
                } else if covered.is_finite() {
                    0
                } else {
                    self.page.area() as u64
                }
            })
            .fold(0u64, u64::saturating_add)
    }

    /// Adds work and reads the clock every [`DEADLINE_STRIDE`] calls; once the deadline has
    /// passed, the rest of the page is not measured.
    fn charge(&mut self, units: u64) {
        if self.timed_out {
            return;
        }
        self.units = self.units.saturating_add(units);
        self.calls = self.calls.wrapping_add(1);
        self.timed_out = self.calls.is_multiple_of(DEADLINE_STRIDE) && self.deadline.passed();
    }
}

impl<'a> Device<'a> for Work<'_> {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        let [a, b, c, d, _, _] = props.transform.as_coeffs();
        let half = match mode {
            DrawMode::Stroke(stroke) | DrawMode::FillAndStroke(_, stroke) => {
                f64::from(stroke.line_width.abs()) / 2.0 * a.hypot(c).max(b.hypot(d))
            }
            _ => 0.0,
        };
        let bounds = props.transform.transform_rect_bbox(path.bounding_box()).inflate(half, half);
        let area = self.area(bounds);
        // Each dash of a dashed stroke is a separate piece, along the whole path whatever is
        // clipped: the path's length over the pattern's period, both in user space.
        let dashes = match mode {
            DrawMode::Stroke(stroke) | DrawMode::FillAndStroke(_, stroke)
                if !stroke.dash_array.is_empty() =>
            {
                let sum: f64 = stroke.dash_array.iter().map(|length| f64::from(length.abs())).sum();
                let period = if stroke.dash_array.len() % 2 == 1 { sum * 2.0 } else { sum };
                let pieces = (polygon_length(path) / period).ceil();
                match period > 0.0 {
                    false => 0,
                    true if pieces.is_finite() => pieces as u64,
                    true => u64::MAX,
                }
            }
            _ => 0,
        };
        // A shading is sampled at every device pixel it covers, each sample evaluating its
        // functions; `sh` arrives here as a fill of the clip.
        let shading = match &props.paint {
            Paint::Pattern(pattern) => match &**pattern {
                Pattern::Shading(shading) => {
                    let sampled =
                        area.saturating_mul(AREA_PIXELS as u64).saturating_mul(self.shading_sample)
                            / FUNCTION_OPERATIONS;
                    sampled.saturating_add(self.mesh(shading))
                }
                Pattern::Tiling(_) => 0,
            },
            Paint::Color(_) => 0,
        };
        let elements = path.elements().len() as u64 + 1;
        self.charge(elements.saturating_add(area).saturating_add(shading).saturating_add(dashes));
    }
    fn push_clip_path(&mut self, clip: &ClipPath) {
        let area = self.area(clip.path.bounding_box());
        self.charge((clip.path.elements().len() as u64 + 1).saturating_add(area));
    }
    fn push_clip_rect(&mut self, rect: &Rect) {
        let area = self.area(*rect);
        self.charge(area.saturating_add(5));
    }
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, _: DrawProps<'a>, _: &DrawMode) {
        self.charge(run.glyphs().len() as u64 * GLYPH_WORK + 1);
    }
    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let local = Rect::new(0.0, 0.0, f64::from(image.width()), f64::from(image.height()));
        let area = self.area(props.transform.transform_rect_bbox(local));
        // An image over the decoding limit, or of a size that cannot be told, is refused.
        let decoded = match image_pixels(&image) {
            Some(pixels) if pixels <= MAX_IMAGE_PIXELS => pixels / 64 + 1,
            _ => u64::MAX,
        };
        self.charge(decoded.saturating_add(area));
    }
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {
        // A group composites a layer the size of the page.
        let area = self.area(self.page);
        self.charge(area.saturating_add(1));
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// The length of a path's control polygon, at least the length of the path.
fn polygon_length(path: &BezPath) -> f64 {
    let (mut length, mut start, mut current) = (0.0f64, (0.0, 0.0), (0.0, 0.0));
    let mut to = |point: (f64, f64), current: &mut (f64, f64)| {
        length += (point.0 - current.0).hypot(point.1 - current.1);
        *current = point;
    };
    for element in path.elements() {
        match *element {
            PathEl::MoveTo(point) => {
                start = (point.x, point.y);
                current = start;
            }
            PathEl::LineTo(point) => to((point.x, point.y), &mut current),
            PathEl::QuadTo(a, b) => {
                to((a.x, a.y), &mut current);
                to((b.x, b.y), &mut current);
            }
            PathEl::CurveTo(a, b, c) => {
                to((a.x, a.y), &mut current);
                to((b.x, b.y), &mut current);
                to((c.x, c.y), &mut current);
            }
            PathEl::ClosePath => to(start, &mut current),
        }
    }
    length
}

/// The pixels an image and its masks decode to.
fn image_pixels(image: &Image<'_, '_>) -> Option<u64> {
    let stream = match image {
        Image::Stencil(stencil) => stencil.stream(),
        Image::Raster(raster) => raster.stream(),
    };
    let mut total = stream_pixels(stream, u64::from(image.width()), u64::from(image.height()))?;
    for key in [SMASK, MASK] {
        if let Some(mask) = stream.dict().get::<SyntaxStream<'_>>(key) {
            let dict = mask.dict();
            let side = |long: &[u8], short: &[u8]| {
                dict.get::<u32>(long).or_else(|| dict.get::<u32>(short)).map_or(0, u64::from)
            };
            let pixels = stream_pixels(&mask, side(WIDTH, W), side(HEIGHT, H))?;
            total = total.saturating_add(pixels);
        }
    }
    Some(total)
}

/// How the last filters of an image stream code its pixels.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Coding {
    Jpx,
    Jbig2,
    Ccitt,
    Other,
}

/// The pixels image data decodes to: its declared size, or more where the decoder takes the size
/// from the data. JPEG data is decoded at the declared size; CCITT data is decoded `Columns`
/// wide; JPEG 2000 and JBIG2 data at the size in their own headers, which is read here without
/// decoding. Those two are measured only as the stream's single filter; behind another filter
/// their size is unknown, and `None` is returned. `codings` excludes a `Crypt` filter.
pub(super) fn decoded_pixels(
    width: u64,
    height: u64,
    codings: &[Coding],
    columns: Option<u32>,
    data: &[u8],
) -> Option<u64> {
    let declared = width.saturating_mul(height);
    let header = |size: Option<(u32, u32)>| {
        let (width, height) = size.unwrap_or_default();
        declared.max(u64::from(width) * u64::from(height))
    };
    match codings.last() {
        Some(Coding::Jpx | Coding::Jbig2) if codings.len() > 1 => None,
        Some(Coding::Jpx) => {
            let settings = hayro_jpeg2000::DecodeSettings {
                resolve_palette_indices: false,
                strict: false,
                target_resolution: None,
            };
            let image = hayro_jpeg2000::Image::new(data, &settings).ok();
            Some(header(image.map(|image| (image.width(), image.height()))))
        }
        Some(Coding::Jbig2) => {
            let settings = hayro_jbig2::DecodeSettings { strict: false };
            let page = hayro_jbig2::Page::new_embedded(data, None, &settings).ok();
            Some(header(page.map(|page| (page.width(), page.height()))))
        }
        Some(Coding::Ccitt) => {
            Some(declared.max(u64::from(columns.unwrap_or(1728)).saturating_mul(height)))
        }
        _ => Some(declared),
    }
}

/// The pixels an inline image decodes to, by the rule for stored images.
pub(super) fn inline_image_pixels(image: &SyntaxStream<'_>) -> Option<u64> {
    let dict = image.dict();
    let side = |long: &[u8], short: &[u8]| {
        dict.get::<u32>(long).or_else(|| dict.get::<u32>(short)).map_or(0, u64::from)
    };
    stream_pixels(image, side(WIDTH, W), side(HEIGHT, H))
}

/// The pixels a hayro image stream decodes to.
fn stream_pixels(stream: &SyntaxStream<'_>, width: u64, height: u64) -> Option<u64> {
    let codings: Vec<Coding> = stream
        .filters()
        .into_iter()
        .filter(|filter| *filter != Filter::Crypt)
        .map(|filter| match filter {
            Filter::JpxDecode => Coding::Jpx,
            Filter::Jbig2Decode => Coding::Jbig2,
            Filter::CcittFaxDecode => Coding::Ccitt,
            _ => Coding::Other,
        })
        .collect();
    let dict = stream.dict();
    let columns = [DECODE_PARMS, DP]
        .into_iter()
        .flat_map(|key| {
            let single = dict.get::<Dict<'_>>(key);
            let listed = dict.get::<Array<'_>>(key).into_iter().flat_map(|items| {
                items.iter::<SyntaxObject<'_>>().filter_map(|item| match item {
                    SyntaxObject::Dict(parameters) => Some(parameters),
                    _ => None,
                })
            });
            single.into_iter().chain(listed).collect::<Vec<_>>()
        })
        .filter_map(|parameters| parameters.get::<u32>(COLUMNS))
        .max();
    let data = match codings.last() {
        Some(Coding::Jpx | Coding::Jbig2) => stream.raw_data(),
        _ => std::borrow::Cow::Borrowed(&[][..]),
    };
    decoded_pixels(width, height, &codings, columns, &data)
}

/// The work of rasterizing every page, refusing a document over the work budget.
pub(super) fn measure(source: &Source, deadline: &Deadline) -> Result<u64> {
    let cache = InterpreterCache::new();
    let mut work = Work {
        units: 0,
        deadline,
        calls: 0,
        timed_out: false,
        page: Rect::ZERO,
        shading_sample: source.shading_sample,
    };
    for (page, size) in source.pdf.pages().iter().zip(&source.sizes) {
        deadline.check()?;
        let transform =
            Affine::scale(super::SCALE * size.unit) * page.initial_transform(true).to_kurbo();
        let bounds = Rect::new(0.0, 0.0, f64::from(size.columns), f64::from(size.rows));
        work.page = bounds;
        let mut context =
            Context::new(transform, bounds, &cache, page.xref(), InterpreterSettings::default());
        interpret_page(page, &mut context, &mut work);
        if work.timed_out {
            return Err(RedactionError::TimeLimitExceeded);
        }
        if work.units > MAX_RENDER_WORK {
            return Err(RedactionError::LimitExceeded);
        }
    }
    Ok(work.units)
}

pub(super) fn write(
    source: &Source,
    regions: &[RedactionRegion],
    limits: &Limits,
    preview: bool,
    deadline: &Deadline,
) -> Result<Vec<u8>> {
    measure(source, deadline)?;
    let cache = RenderCache::new();
    let warning = Arc::new(AtomicBool::new(false));
    let signal = warning.clone();
    let interpreter = InterpreterSettings {
        warning_sink: Arc::new(move |_| signal.store(true, Ordering::Relaxed)),
        ..InterpreterSettings::default()
    };
    let settings = RenderSettings::default();
    let mut output = Document::with_version("1.7");
    let parent = output.new_object_id();
    let preview_font = preview.then(|| {
        output.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica-Bold"
        })
    });
    let mut children = Vec::new();
    let mut remaining = limits.maximum_response_bytes;
    for (index, (page, size)) in source.pdf.pages().iter().zip(&source.sizes).enumerate() {
        let columns = u32::from(size.columns);
        let rows = u32::from(size.rows);
        let sx = f64::from(columns) / size.width;
        let sy = f64::from(rows) / size.height;
        let transform = Affine::scale_non_uniform(sx * size.unit, sy * size.unit)
            * page.initial_transform(true).to_kurbo();
        deadline.check()?;
        let mut context = RenderContext::new(size.columns, size.rows);
        render_into(page, &cache, &interpreter, &settings, &mut context, transform);
        context.flush();
        let mut pixmap = Pixmap::new(size.columns, size.rows);
        context.render_with(
            &mut pixmap,
            &mut Resources::default(),
            RasterizerSettings { target_init: TargetInit::Clear(WHITE), ..Default::default() },
        );
        if warning.load(Ordering::Relaxed) {
            return Err(RedactionError::IncompleteRender);
        }
        deadline.check()?;
        let mut rgb = match pixmap.try_take_rgb8(ImageAlphaType::Alpha) {
            Pixels::Rgb8(bytes) => bytes,
            Pixels::Rgba8(bytes) => {
                bytes.as_chunks::<4>().0.iter().flat_map(|&[r, g, b, _]| [r, g, b]).collect()
            }
        };

        let masks: Vec<_> = regions
            .iter()
            .filter(|region| region.page == index + 1)
            .map(|area| {
                let left = (area.x * sx).floor() as usize;
                let top = (area.y * sy).floor() as usize;
                let right = (((area.x + area.width) * sx).ceil() as usize).min(columns as usize);
                let bottom = (((area.y + area.height) * sy).ceil() as usize).min(rows as usize);
                (left, top, right, bottom)
            })
            .collect();
        mask_rows(&mut rgb, columns as usize, &masks);

        let mut bitmap = Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image",
                "Width" => i64::from(columns), "Height" => i64::from(rows),
                "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8
            },
            rgb,
        );
        bitmap.compress().map_err(|_| RedactionError::OutputError)?;
        remaining =
            remaining.checked_sub(bitmap.content.len()).ok_or(RedactionError::LimitExceeded)?;
        let picture = output.add_object(bitmap);
        let mut operations = vec![
            Operation::new("q", vec![]),
            Operation::new(
                "cm",
                vec![
                    (size.width as f32).into(),
                    0.into(),
                    0.into(),
                    (size.height as f32).into(),
                    0.into(),
                    0.into(),
                ],
            ),
            Operation::new("Do", vec![Object::Name(b"PageImage".to_vec())]),
            Operation::new("Q", vec![]),
        ];
        let (mut width, mut height) = (size.width, size.height);
        let mut resources = dictionary! { "XObject" => dictionary! { "PageImage" => picture } };
        if let Some(font) = preview_font {
            width = width.max(155.0);
            height += PREVIEW_BANNER;
            resources.set("Font", dictionary! { "PreviewFont" => font });
            operations.extend([
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec![Object::Name(b"PreviewFont".to_vec()), 10.into()]),
                Operation::new("Td", vec![6.into(), ((size.height + 6.0) as f32).into()]),
                Operation::new("Tj", vec![Object::string_literal("REDACTION PREVIEW")]),
                Operation::new("ET", vec![]),
            ]);
        }
        let operations =
            Content { operations }.encode().map_err(|_| RedactionError::OutputError)?;
        let stream = output.add_object(Stream::new(dictionary! {}, operations));
        let id = output.add_object(dictionary! {
            "Type" => "Page", "Parent" => parent,
            "MediaBox" => vec![0.into(), 0.into(), (width as f32).into(), (height as f32).into()],
            "Contents" => stream, "Resources" => resources
        });
        children.push(Object::Reference(id));
    }

    output.objects.insert(
        parent,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Count" => children.len() as i64, "Kids" => children
        }),
    );
    let catalog = output.add_object(dictionary! { "Type" => "Catalog", "Pages" => parent });
    output.trailer.set("Root", catalog);
    let mut redacted = Vec::new();
    output.save_to(&mut redacted).map_err(|_| RedactionError::OutputError)?;
    if redacted.len() > limits.maximum_response_bytes {
        return Err(RedactionError::LimitExceeded);
    }
    Ok(redacted)
}

fn mask_rows(rgb: &mut [u8], width: usize, masks: &[(usize, usize, usize, usize)]) {
    if masks.is_empty() {
        return;
    }
    let mut spans = Vec::new();
    for (y, row) in rgb.chunks_exact_mut(3 * width).enumerate() {
        spans.clear();
        spans.extend(
            masks
                .iter()
                .filter(|&&(_, top, _, bottom)| (top..bottom).contains(&y))
                .map(|&(left, _, right, _)| (left, right)),
        );
        spans.sort_unstable();
        let mut covered = 0;
        for &(left, right) in &spans {
            let start = left.max(covered);
            if start < right {
                row[start * 3..right * 3].fill(0);
                covered = right;
            }
        }
    }
}
