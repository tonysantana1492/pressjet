//! Write a narrow PDF object graph from sanitized raster pages.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hayro::hayro_interpret::kurbo::Affine;
use hayro::hayro_interpret::{InterpreterSettings, TransformExt};
use hayro::vello_cpu::{
    Pixels, Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit,
    color::palette::css::WHITE, peniko::ImageAlphaType,
};
use hayro::{RenderCache, RenderSettings, render_into};
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};

use super::{RedactionError, RedactionRegion, Result, Source};
use crate::limits::Limits;

const PREVIEW_BANNER: f64 = 20.0;

pub(super) fn write(
    source: &Source,
    regions: &[RedactionRegion],
    limits: &Limits,
    preview: bool,
) -> Result<Vec<u8>> {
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
        let mut context = RenderContext::new(size.columns, size.rows);
        let transform = Affine::scale_non_uniform(sx * size.unit, sy * size.unit)
            * page.initial_transform(true).to_kurbo();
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
