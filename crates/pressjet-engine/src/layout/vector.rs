//! Bounded vector artwork for native document nodes.
use krilla::color::rgb;
use krilla::geom::{PathBuilder, Transform};
use krilla::num::NormalizedF32;
use krilla::paint::{Fill, FillRule, LineCap, LineJoin, Paint, Stroke, StrokeDash};
use krilla::surface::Surface;
use usvg::tiny_skia_path::PathSegment;

const MAXIMUM_BYTES: usize = 128 * 1024;
const MAXIMUM_ELEMENTS: usize = 2_000;
const MAXIMUM_DEPTH: usize = 32;
pub(super) const MAXIMUM_SEGMENTS: usize = 20_000;

pub(super) struct Vector(usvg::Tree);

impl Vector {
    pub fn parse(source: &str, remaining: &mut usize) -> Result<Self, &'static str> {
        if source.len() > MAXIMUM_BYTES {
            return Err("SVG byte budget exceeded");
        }

        let xml = roxmltree::Document::parse(source).map_err(|_| "Invalid SVG XML")?;
        for (index, element) in xml.descendants().filter(roxmltree::Node::is_element).enumerate() {
            if index >= MAXIMUM_ELEMENTS
                || element.ancestors().take(MAXIMUM_DEPTH + 1).count() > MAXIMUM_DEPTH
            {
                return Err("SVG element budget exceeded");
            }
            if element.tag_name().namespace() != Some("http://www.w3.org/2000/svg")
                || !matches!(
                    element.tag_name().name(),
                    "svg"
                        | "g"
                        | "defs"
                        | "path"
                        | "rect"
                        | "circle"
                        | "ellipse"
                        | "line"
                        | "polyline"
                        | "polygon"
                        | "title"
                        | "desc"
                )
            {
                return Err("Unsupported SVG element; use basic shapes and outlined paths");
            }
        }

        let options = usvg::Options {
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _| None),
                resolve_string: Box::new(|_, _| None),
            },
            ..Default::default()
        };
        let tree = usvg::Tree::from_str(source, &options).map_err(|_| "Invalid SVG artwork")?;
        validate(tree.root(), remaining)?;
        Ok(Self(tree))
    }

    pub fn size(&self) -> (f32, f32) {
        (self.0.size().width() * 0.75, self.0.size().height() * 0.75)
    }

    pub fn paint(&self, surface: &mut Surface, left: f32, top: f32, width: f32, height: f32) {
        let size = self.0.size();
        let mut viewport = PathBuilder::new();
        viewport.move_to(0.0, 0.0);
        viewport.line_to(size.width(), 0.0);
        viewport.line_to(size.width(), size.height());
        viewport.line_to(0.0, size.height());
        viewport.close();
        let Some(clip) = viewport.finish() else { return };
        let fill = surface.get_fill().cloned();
        let stroke = surface.get_stroke().cloned();
        surface.push_transform(&Transform::from_row(
            width / size.width(),
            0.0,
            0.0,
            height / size.height(),
            left,
            top,
        ));
        surface.push_clip_path(&clip, &FillRule::NonZero);
        paint_group(surface, self.0.root());
        surface.pop();
        surface.pop();
        surface.set_fill(fill);
        surface.set_stroke(stroke);
    }
}

fn validate(group: &usvg::Group, remaining: &mut usize) -> Result<(), &'static str> {
    if group.clip_path().is_some()
        || group.mask().is_some()
        || !group.filters().is_empty()
        || group.blend_mode() != usvg::BlendMode::Normal
    {
        return Err("SVG masks, clipping, filters and blend modes are unsupported");
    }
    for child in group.children() {
        match child {
            usvg::Node::Group(child) => validate(child, remaining)?,
            usvg::Node::Path(path) => {
                for paint in path
                    .fill()
                    .map(usvg::Fill::paint)
                    .into_iter()
                    .chain(path.stroke().map(usvg::Stroke::paint))
                {
                    if solid(paint).is_none() {
                        return Err("Use solid fills and strokes for native SVG");
                    }
                }
                *remaining = remaining
                    .checked_sub(path.data().segments().count())
                    .ok_or("SVG path budget exceeded")?;
            }
            _ => return Err("Use outlined SVG shapes without text or raster images"),
        }
    }
    Ok(())
}

fn solid(color: &usvg::Paint) -> Option<Paint> {
    let usvg::Paint::Color(color) = color else { return None };
    Some(rgb::Color::new(color.red, color.green, color.blue).into())
}

fn paint_group(surface: &mut Surface, group: &usvg::Group) {
    let t = group.transform();
    surface.push_transform(&Transform::from_row(t.sx, t.ky, t.kx, t.sy, t.tx, t.ty));
    let opacity = group.opacity().get();
    if opacity < 1.0 {
        surface.push_opacity(NormalizedF32::new(opacity).unwrap_or(NormalizedF32::ONE));
        surface.push_isolated();
    }
    for child in group.children() {
        match child {
            usvg::Node::Group(child) => paint_group(surface, child),
            usvg::Node::Path(path) if path.is_visible() => paint_path(surface, path),
            _ => {}
        }
    }
    if opacity < 1.0 {
        surface.pop();
        surface.pop();
    }
    surface.pop();
}

fn paint_path(surface: &mut Surface, path: &usvg::Path) {
    let mut builder = PathBuilder::new();
    for segment in path.data().segments() {
        match segment {
            PathSegment::MoveTo(p) => builder.move_to(p.x, p.y),
            PathSegment::LineTo(p) => builder.line_to(p.x, p.y),
            PathSegment::QuadTo(a, b) => builder.quad_to(a.x, a.y, b.x, b.y),
            PathSegment::CubicTo(a, b, c) => builder.cubic_to(a.x, a.y, b.x, b.y, c.x, c.y),
            PathSegment::Close => builder.close(),
        }
    }
    let Some(outline) = builder.finish() else { return };
    let fill = path.fill().and_then(|f| {
        Some(Fill {
            paint: solid(f.paint())?,
            opacity: NormalizedF32::new(f.opacity().get())?,
            rule: match f.rule() {
                usvg::FillRule::NonZero => FillRule::NonZero,
                usvg::FillRule::EvenOdd => FillRule::EvenOdd,
            },
        })
    });
    let stroke = path.stroke().and_then(|s| {
        Some(Stroke {
            paint: solid(s.paint())?,
            width: s.width().get(),
            miter_limit: s.miterlimit().get(),
            line_cap: match s.linecap() {
                usvg::LineCap::Butt => LineCap::Butt,
                usvg::LineCap::Round => LineCap::Round,
                usvg::LineCap::Square => LineCap::Square,
            },
            line_join: match s.linejoin() {
                usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => LineJoin::Miter,
                usvg::LineJoin::Round => LineJoin::Round,
                usvg::LineJoin::Bevel => LineJoin::Bevel,
            },
            opacity: NormalizedF32::new(s.opacity().get())?,
            dash: s
                .dasharray()
                .map(|array| StrokeDash { array: array.to_vec(), offset: s.dashoffset() }),
        })
    });
    if path.paint_order() == usvg::PaintOrder::StrokeAndFill && stroke.is_some() {
        surface.set_fill(None);
        surface.set_stroke(stroke);
        surface.draw_path(&outline);
        surface.set_stroke(None);
        if fill.is_some() {
            surface.set_fill(fill);
            surface.draw_path(&outline);
        }
    } else if fill.is_some() || stroke.is_some() {
        surface.set_fill(fill);
        surface.set_stroke(stroke);
        surface.draw_path(&outline);
    }
}
