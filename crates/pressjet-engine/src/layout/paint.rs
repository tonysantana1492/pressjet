//! Painting: writing laid-out pages into a PDF with Krilla.
//!
//! Clip the background to the rounded box, paint each border, then paint the node's content
//! and its children. Each paint uses its own opacity.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU16;
use std::rc::Rc;

use krilla::Document as PdfDocument;
use krilla::SerializeSettings;
use krilla::action::LinkAction;
use krilla::annotation::{Annotation, LinkAnnotation, Target};
use krilla::color::rgb;
use krilla::configure::{Accessibility, Configuration, ConfigurationBuilder};
use krilla::destination::{NamedDestination, XyzDestination};
use krilla::error::KrillaError;
use krilla::geom::{Path, PathBuilder, Point, Rect, Size, Transform};
use krilla::mask::{Mask, MaskType};
use krilla::metadata::Metadata;
use krilla::num::NormalizedF32;
use krilla::outline::{Outline, OutlineNode};
use krilla::page::PageSettings;
use krilla::paint::{Fill, FillRule, LineCap, LineJoin, Stroke, StrokeDash};
use krilla::surface::Surface;
use krilla::tagging::{
    Artifact, ArtifactType, BBox, ContentTag, Identifier, ListNumbering, Node as TagNode, SpanTag,
    TableHeaderScope, Tag, TagGroup, TagKind, TagTree,
};
use krilla::text::{GlyphId, KrillaGlyph};

use super::paged::{FootnoteTarget, GeneratedSpan, footnote_positions};
use crate::fonts::fonts;
use crate::layout::anchors;
use crate::layout::paginate::LaidPage;
use crate::layout::shadow::{BUDGET, BoxShadow, Shadow, ShadowBudget, ShadowCache};
use crate::layout::style::{
    BOTTOM, BOTTOM_LEFT, BOTTOM_RIGHT, BorderStyle, Color, LEFT, Length, ObjectFit, RIGHT, Style,
    TOP, TOP_LEFT, TOP_RIGHT,
};
use crate::layout::tree::{Conformance, Kind, Node, Role, Structure};

/// The control point distance that makes a cubic curve a quarter circle.
/// The slant of synthesized italics: tan(14°), the oblique angle CSS uses by default.
pub(super) const SYNTHETIC_SLANT: f32 = 0.25;
const KAPPA: f32 = 4.0 * ((std::f32::consts::SQRT_2 - 1.0) / 3.0);

#[derive(Clone, Copy)]
struct Bounds {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

fn fill(color: Color, opacity: f32) -> Fill {
    Fill {
        paint: rgb::Color::new(color.red, color.green, color.blue).into(),
        opacity: NormalizedF32::new(opacity.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE),
        rule: FillRule::NonZero,
    }
}

/// The opacity of a paint: the lower of the color's alpha and the node's opacity.
fn paint_opacity(color: Color, node: &Node) -> f32 {
    color.alpha.min(node.style.opacity.unwrap_or(1.0))
}

fn corner_radii(node: &Node, bounds: Bounds) -> [f32; 4] {
    let limit = 0.5 * bounds.width.min(bounds.height);

    node.style.radius.map(|radius| {
        let points = match radius {
            Length::Points(points) => points,
            Length::Fraction(fraction) => fraction * bounds.width.min(bounds.height),
            Length::Auto => 0.0,
        };

        points.clamp(0.0, limit.max(0.0))
    })
}

/// Appends a closed box whose corners are elliptical arcs of the given radii.
fn add_rounded(builder: &mut PathBuilder, bounds: Bounds, radii: [(f32, f32); 4]) {
    let Bounds { x, y, width, height } = bounds;
    let (right, bottom) = (x + width, y + height);
    let [(tl_x, tl_y), (tr_x, tr_y), (br_x, br_y), (bl_x, bl_y)] = radii;
    let rest = 1.0 - KAPPA;

    builder.move_to(x + tl_x, y);
    builder.line_to(right - tr_x, y);
    builder.cubic_to(right - tr_x * rest, y, right, y + tr_y * rest, right, y + tr_y);
    builder.line_to(right, bottom - br_y);
    builder.cubic_to(
        right,
        bottom - br_y * rest,
        right - br_x * rest,
        bottom,
        right - br_x,
        bottom,
    );
    builder.line_to(x + bl_x, bottom);
    builder.cubic_to(x + bl_x * rest, bottom, x, bottom - bl_y * rest, x, bottom - bl_y);
    builder.line_to(x, y + tl_y);
    builder.cubic_to(x, y + tl_y * rest, x + tl_x * rest, y, x + tl_x, y);
    builder.close();
}

fn rounded_path(bounds: Bounds, radii: [f32; 4]) -> Option<Path> {
    let mut builder = PathBuilder::new();

    add_rounded(&mut builder, bounds, radii.map(|radius| (radius, radius)));

    builder.finish()
}

fn polygon(points: &[(f32, f32)]) -> Option<Path> {
    let mut builder = PathBuilder::new();
    let (first, rest) = points.split_first()?;

    builder.move_to(first.0, first.1);

    for point in rest {
        builder.line_to(point.0, point.1);
    }

    builder.close();
    builder.finish()
}

/// Paints the background color, then the gradient over it, both filling the rounded box.
fn paint_background(surface: &mut Surface, node: &Node, bounds: Bounds) {
    let gradient = node.style.extras.as_deref().and_then(|extras| extras.background_image.as_ref());
    let color = node.style.background;

    if color.is_none() && gradient.is_none() {
        return;
    }

    let Some(path) = rounded_path(bounds, corner_radii(node, bounds)) else { return };

    surface.set_stroke(None);

    if let Some(color) = color {
        surface.set_fill(Some(fill(color, paint_opacity(color, node))));
        surface.draw_path(&path);
    }

    if let Some(gradient) = gradient {
        // Each stop carries its color's alpha; the node's opacity applies to the whole paint.
        let opacity = node.style.opacity.unwrap_or(1.0).clamp(0.0, 1.0);

        surface.set_fill(Some(Fill {
            paint: gradient.paint(bounds.x, bounds.y, bounds.width, bounds.height),
            opacity: NormalizedF32::new(opacity).unwrap_or(NormalizedF32::ONE),
            rule: FillRule::NonZero,
        }));
        surface.draw_path(&path);
    }
}

/// A node's shadows in the order they are painted, the last first, each with the rounded box it
/// fills or blurs (the node's box moved and grown by the spread), that box's corner radii and the
/// shadow's opacity. Shadows that paint nothing are left out.
fn shadow_shapes<'a>(
    node: &'a Node,
    bounds: Bounds,
    box_shadow: &'a BoxShadow,
) -> impl Iterator<Item = (&'a Shadow, Bounds, [f32; 4], f32)> + 'a {
    let radii = corner_radii(node, bounds);
    let opacity = node.style.opacity.unwrap_or(1.0).clamp(0.0, 1.0);

    box_shadow.shadows.iter().rev().filter_map(move |shadow| {
        let spread = shadow.spread;
        let shape = Bounds {
            x: bounds.x + shadow.x - spread,
            y: bounds.y + shadow.y - spread,
            width: bounds.width + 2.0 * spread,
            height: bounds.height + 2.0 * spread,
        };
        let alpha = shadow.color.alpha * opacity;

        if shape.width <= 0.0 || shape.height <= 0.0 || alpha <= 0.0 {
            return None;
        }

        // A rounded corner grows and shrinks with the spread; a square one stays square.
        let limit = 0.5 * shape.width.min(shape.height);
        let shape_radii = radii
            .map(|radius| if radius > 0.0 { (radius + spread).clamp(0.0, limit) } else { 0.0 });

        Some((shadow, shape, shape_radii, alpha))
    })
}

/// The nodes of a page some of whose blurred shadows the painter leaves out, because their new
/// masks would pass the document's mask budget even at their lowest resolution, in the order
/// [`paint_node`] paints them, each with how many of its shadows are left out.
/// `budget` holds the masks of the pages before, as the painter's cache does.
pub(super) fn shadows_left_out<'a>(
    node: &'a Node,
    parent: (f32, f32),
    budget: &mut ShadowBudget,
    left_out: &mut Vec<(&'a Node, usize)>,
) {
    shadows_in(node, parent, budget, left_out, false);
}

/// [`shadows_left_out`] for `node`, whose own shadows were met already when `decorated`, as
/// [`paint_node`] paints them.
fn shadows_in<'a>(
    node: &'a Node,
    parent: (f32, f32),
    budget: &mut ShadowBudget,
    left_out: &mut Vec<(&'a Node, usize)>,
    decorated: bool,
) {
    let bounds = Bounds {
        x: parent.0 + node.frame.left,
        y: parent.1 + node.frame.top,
        width: node.frame.width,
        height: node.frame.height,
    };

    if !decorated {
        own_shadows_left_out(node, bounds, budget, left_out);
    }

    if matches!(node.kind, Kind::Page | Kind::View) {
        let origin = (bounds.x, bounds.y);
        let takes_part = |child: &Node| {
            (decorated || node.holds_float) && super::float::takes_part(child, node.style.display)
        };

        if node.holds_float && !decorated {
            // The decorations of the BFC's blocks come before its floats, after the layer below
            // the flow, as [`paint_node`] paints them.
            let mut children: Vec<&Node> = node.children.iter().collect();
            let mut hoisted = false;

            children.sort_by_key(|child| paint_key(child));
            for child in children {
                if !hoisted && paint_key(child).0 > 0 {
                    hoist_shadows(node, bounds, budget, left_out);
                    hoisted = true;
                }
                shadows_in(child, origin, budget, left_out, takes_part(child));
            }
            if !hoisted {
                hoist_shadows(node, bounds, budget, left_out);
            }
        } else if node.children.iter().is_sorted_by_key(|child| child.paint_index) {
            // Children are painted in the order they were written; most are already in it.
            for child in &node.children {
                shadows_in(child, origin, budget, left_out, takes_part(child));
            }
        } else {
            let mut children: Vec<&Node> = node.children.iter().collect();

            children.sort_by_key(|child| child.paint_index);
            for child in children {
                shadows_in(child, origin, budget, left_out, takes_part(child));
            }
        }
    }
}

/// The shadows of `node` alone, at `bounds`, that the painter leaves out.
fn own_shadows_left_out<'a>(
    node: &'a Node,
    bounds: Bounds,
    budget: &mut ShadowBudget,
    left_out: &mut Vec<(&'a Node, usize)>,
) {
    if bounds.width > 0.0
        && bounds.height > 0.0
        && let Some(box_shadow) =
            node.style.extras.as_deref().and_then(|extras| extras.box_shadow.as_ref())
    {
        let mut missing = 0;

        for (shadow, shape, radii, _) in shadow_shapes(node, bounds, box_shadow) {
            missing += usize::from(
                !shadow.is_sharp() && !budget.admits(shape.width, shape.height, radii, shadow.blur),
            );
        }
        if missing > 0 {
            left_out.push((node, missing));
        }
    }
}

/// The shadows [`hoist`] paints for `node`, in its order.
fn hoist_shadows<'a>(
    node: &'a Node,
    bounds: Bounds,
    budget: &mut ShadowBudget,
    left_out: &mut Vec<(&'a Node, usize)>,
) {
    let mut children: Vec<&Node> = node
        .children
        .iter()
        .filter(|child| super::float::takes_part(child, node.style.display))
        .collect();

    children.sort_by_key(|child| child.paint_index);
    for child in children {
        let bounds = Bounds {
            x: bounds.x + child.frame.left,
            y: bounds.y + child.frame.top,
            width: child.frame.width,
            height: child.frame.height,
        };

        own_shadows_left_out(child, bounds, budget, left_out);
        hoist_shadows(child, bounds, budget, left_out);
    }
}

/// Paints the node's shadows outside its box, the first on top, as CSS outer shadows: each is the
/// rounded box moved, grown by its spread and blurred, and none is painted under the box itself.
/// A blurred shadow is its color drawn through a mask image the document shares with every
/// shadow of the same size; a new mask that would pass the document's budget is made coarser,
/// and a shadow whose mask passes it even then is left out.
/// Kept out of line: few nodes have shadows.
#[cold]
#[inline(never)]
fn paint_shadows(
    surface: &mut Surface,
    node: &Node,
    bounds: Bounds,
    box_shadow: &BoxShadow,
    tags: &mut Tags,
) {
    let radii = corner_radii(node, bounds);

    for (shadow, shape, shape_radii, alpha) in shadow_shapes(node, bounds, box_shadow) {
        let painted = if shadow.is_sharp() {
            None
        } else {
            match tags.shadows.image(shape.width, shape.height, shape_radii, shadow.blur) {
                Ok(painted) => Some(painted),
                // Past the document's mask budget the shadow is left out; `check` reports it.
                Err(BUDGET) => continue,
                Err(reason) => {
                    tags.refusal.get_or_insert_with(|| format!("{reason} at {}", box_shadow.place));
                    return;
                }
            }
        };
        let (center_x, center_y) = (shape.x + shape.width / 2.0, shape.y + shape.height / 2.0);
        let area = match &painted {
            Some(painted) => Rect::from_xywh(
                center_x - painted.center.0,
                center_y - painted.center.1,
                painted.size.0,
                painted.size.1,
            ),
            None => Rect::from_xywh(shape.x, shape.y, shape.width, shape.height),
        };
        let Some(area) = area else { continue };
        // The area the shadow covers, less the box: the two shapes filled even-odd.
        let mut builder = PathBuilder::new();

        builder.push_rect(area);
        add_rounded(&mut builder, bounds, radii.map(|radius| (radius, radius)));

        let Some(clip) = builder.finish() else { continue };

        surface.push_clip_path(&clip, &FillRule::EvenOdd);

        surface.set_stroke(None);
        surface.set_fill(Some(fill(shadow.color, alpha)));

        if let Some(painted) = painted {
            // The color fills the image's area through the mask. Both are drawn at the area's
            // origin, so every use of one mask writes the same mask group.
            let size = Size::from_wh(painted.size.0, painted.size.1);
            let local = Rect::from_xywh(0.0, 0.0, painted.size.0, painted.size.1);

            if let Some((size, local)) = size.zip(local) {
                let mask = {
                    let mut builder = surface.stream_builder();
                    let mut inner = builder.surface();

                    inner.draw_image(painted.image, size);
                    inner.finish();
                    builder.finish()
                };

                surface.push_transform(&Transform::from_translate(area.left(), area.top()));
                surface.push_mask(Mask::new(mask, MaskType::Alpha));
                let mut builder = PathBuilder::new();
                builder.push_rect(local);
                if let Some(path) = builder.finish() {
                    surface.draw_path(&path);
                }
                surface.pop();
                surface.pop();
            }
        } else if let Some(path) = rounded_path(shape, shape_radii) {
            surface.draw_path(&path);
        }

        surface.pop();
    }
}

/// The band between the outer edge of the box and the inner edge of its borders.
fn border_ring(bounds: Bounds, radii: [f32; 4], widths: [f32; 4]) -> Option<Path> {
    let mut builder = PathBuilder::new();

    add_rounded(&mut builder, bounds, radii.map(|radius| (radius, radius)));

    let inner = Bounds {
        x: bounds.x + widths[LEFT],
        y: bounds.y + widths[TOP],
        width: bounds.width - widths[LEFT] - widths[RIGHT],
        height: bounds.height - widths[TOP] - widths[BOTTOM],
    };

    if inner.width > 0.0 && inner.height > 0.0 {
        let shrink = |radius: f32, horizontal: usize, vertical: usize| {
            ((radius - widths[horizontal]).max(0.0), (radius - widths[vertical]).max(0.0))
        };

        add_rounded(
            &mut builder,
            inner,
            [
                shrink(radii[TOP_LEFT], LEFT, TOP),
                shrink(radii[TOP_RIGHT], RIGHT, TOP),
                shrink(radii[BOTTOM_RIGHT], RIGHT, BOTTOM),
                shrink(radii[BOTTOM_LEFT], LEFT, BOTTOM),
            ],
        );
    }

    builder.finish()
}

/// The part of a rounded border between `from` and `to` of its widths, 0 being its outer edge
/// and 1 its inner one, for a style painted in bands; filled with the even-odd rule.
fn border_band(
    bounds: Bounds,
    radii: [f32; 4],
    widths: [f32; 4],
    from: f32,
    to: f32,
) -> Option<Path> {
    let at = |fraction: f32| {
        let inset = Bounds {
            x: bounds.x + widths[LEFT] * fraction,
            y: bounds.y + widths[TOP] * fraction,
            width: bounds.width - (widths[LEFT] + widths[RIGHT]) * fraction,
            height: bounds.height - (widths[TOP] + widths[BOTTOM]) * fraction,
        };
        let shrink = |radius: f32, horizontal: usize, vertical: usize| {
            (
                (radius - widths[horizontal] * fraction).max(0.0),
                (radius - widths[vertical] * fraction).max(0.0),
            )
        };
        let radii = [
            shrink(radii[TOP_LEFT], LEFT, TOP),
            shrink(radii[TOP_RIGHT], RIGHT, TOP),
            shrink(radii[BOTTOM_RIGHT], RIGHT, BOTTOM),
            shrink(radii[BOTTOM_LEFT], LEFT, BOTTOM),
        ];
        (inset.width > 0.0 && inset.height > 0.0).then_some((inset, radii))
    };
    let mut builder = PathBuilder::new();
    let (outer, outer_radii) = at(from)?;
    add_rounded(&mut builder, outer, outer_radii);
    if let Some((inner, inner_radii)) = at(to) {
        add_rounded(&mut builder, inner, inner_radii);
    }

    builder.finish()
}

/// The outer edge of one side, from the middle of one corner to the middle of the next.
fn side_edge(side: usize, bounds: Bounds, radii: [f32; 4]) -> Option<Path> {
    let Bounds { x, y, width, height } = bounds;
    let (right, bottom) = (x + width, y + height);
    let rest = 1.0 - KAPPA;
    let [tl, tr, br, bl] = radii;
    let mut builder = PathBuilder::new();

    match side {
        TOP => {
            builder.move_to(x, y + tl);
            builder.cubic_to(x, y + tl * rest, x + tl * rest, y, x + tl, y);
            builder.line_to(right - tr, y);
            builder.cubic_to(right - tr * rest, y, right, y + tr * rest, right, y + tr);
        }
        RIGHT => {
            builder.move_to(right - tr, y);
            builder.cubic_to(right - tr * rest, y, right, y + tr * rest, right, y + tr);
            builder.line_to(right, bottom - br);
            builder.cubic_to(
                right,
                bottom - br * rest,
                right - br * rest,
                bottom,
                right - br,
                bottom,
            );
        }
        BOTTOM => {
            builder.move_to(right, bottom - br);
            builder.cubic_to(
                right,
                bottom - br * rest,
                right - br * rest,
                bottom,
                right - br,
                bottom,
            );
            builder.line_to(x + bl, bottom);
            builder.cubic_to(x + bl * rest, bottom, x, bottom - bl * rest, x, bottom - bl);
        }
        _ => {
            builder.move_to(x + bl, bottom);
            builder.cubic_to(x + bl * rest, bottom, x, bottom - bl * rest, x, bottom - bl);
            builder.line_to(x, y + tl);
            builder.cubic_to(x, y + tl * rest, x + tl * rest, y, x + tl, y);
        }
    }

    builder.finish()
}

/// The part of the box one side's border may paint: bounded by the side itself and by the
/// diagonals that divide each corner between its two borders.
fn side_wedge(side: usize, bounds: Bounds, widths: [f32; 4]) -> Option<Path> {
    let Bounds { x, y, width, height } = bounds;
    let (right, bottom) = (x + width, y + height);
    let [top_width, right_width, bottom_width, left_width] = widths;

    // The two outer corners of the side, clockwise, each with the direction of its diagonal.
    let (start, end, from_start, from_end) = match side {
        TOP => ((x, y), (right, y), (left_width, top_width), (-right_width, top_width)),
        RIGHT => {
            ((right, y), (right, bottom), (-right_width, top_width), (-right_width, -bottom_width))
        }
        BOTTOM => (
            (right, bottom),
            (x, bottom),
            (-right_width, -bottom_width),
            (left_width, -bottom_width),
        ),
        _ => ((x, bottom), (x, y), (left_width, -bottom_width), (left_width, top_width)),
    };

    let determinant = from_end.0 * from_start.1 - from_start.0 * from_end.1;

    if determinant.abs() > 1e-6 {
        // The diagonals meet: the side owns the triangle up to that point.
        let (dx, dy) = (end.0 - start.0, end.1 - start.1);
        let along = (from_end.0 * dy - from_end.1 * dx) / determinant;

        return polygon(&[
            start,
            end,
            (start.0 + from_start.0 * along, start.1 + from_start.1 * along),
        ]);
    }

    // Parallel diagonals, as when the neighbouring sides have no border: a band across the box.
    let reach = (width + height) / from_start.0.hypot(from_start.1).max(1e-6);

    polygon(&[
        start,
        end,
        (end.0 + from_end.0 * reach, end.1 + from_end.1 * reach),
        (start.0 + from_start.0 * reach, start.1 + from_start.1 * reach),
    ])
}

/// The share of the box on one side's edge, so a border never paints over the opposite one:
/// the box is divided between facing sides in proportion to their border widths.
fn side_share(side: usize, bounds: Bounds, widths: [f32; 4]) -> Option<Path> {
    let Bounds { x, y, width, height } = bounds;
    let facing = widths[(side + 2) % 4];
    let fraction = widths[side] / (widths[side] + facing);

    let (left, top, right, bottom) = match side {
        TOP => (x, y, x + width, y + height * fraction),
        RIGHT => (x + width * (1.0 - fraction), y, x + width, y + height),
        BOTTOM => (x, y + height * (1.0 - fraction), x + width, y + height),
        _ => (x, y, x + width * fraction, y + height),
    };

    polygon(&[(left, top), (right, top), (right, bottom), (left, bottom)])
}

/// Borders on a box with square corners. Facing borders wider than the box share it in
/// proportion to their widths, as the rounded painting does.
fn paint_square_borders(surface: &mut Surface, node: &Node, bounds: Bounds, widths: [f32; 4]) {
    let Bounds { x, y, width, height } = bounds;
    let (right, bottom) = (x + width, y + height);
    let fit = |near: f32, far: f32, room: f32| {
        if near + far > room && near + far > 0.0 {
            (near * room / (near + far), far * room / (near + far))
        } else {
            (near, far)
        }
    };
    let (top, below) = fit(widths[TOP], widths[BOTTOM], height);
    let (left, side) = fit(widths[LEFT], widths[RIGHT], width);
    let inner = (x + left, y + top, right - side, bottom - below);

    for edge in [TOP, RIGHT, BOTTOM, LEFT] {
        if widths[edge] <= 0.0 {
            continue;
        }

        let style = node.style.border_style[edge];
        let color = node.style.border_color[edge];
        let paint = fill(color, paint_opacity(color, node));
        let band_width = [top, side, below, left][edge];

        // Double, grooved, ridged, inset and outset sides are bands across the side, each
        // between two boxes on the same mitred diagonals as the side's corners.
        if let Some(bands) = style.bands(edge, color, band_width) {
            let at = |fraction: f32| {
                (
                    x + left * fraction,
                    y + top * fraction,
                    right - side * fraction,
                    bottom - below * fraction,
                )
            };
            for (from, to, tone) in bands {
                let (outer, inner) = (at(from), at(to));
                let corners = match edge {
                    TOP => [
                        (outer.0, outer.1),
                        (outer.2, outer.1),
                        (inner.2, inner.1),
                        (inner.0, inner.1),
                    ],
                    RIGHT => [
                        (outer.2, outer.1),
                        (outer.2, outer.3),
                        (inner.2, inner.3),
                        (inner.2, inner.1),
                    ],
                    BOTTOM => [
                        (outer.2, outer.3),
                        (outer.0, outer.3),
                        (inner.0, inner.3),
                        (inner.2, inner.3),
                    ],
                    _ => [
                        (outer.0, outer.3),
                        (outer.0, outer.1),
                        (inner.0, inner.1),
                        (inner.0, inner.3),
                    ],
                };
                if let Some(path) = polygon(&corners) {
                    surface.set_fill(Some(fill(tone, paint_opacity(tone, node))));
                    surface.draw_path(&path);
                }
            }
            continue;
        }

        if style == BorderStyle::Solid {
            // Chromium paints opaque collapsed rules as rectangles. A
            // mitre leaves a diagonal antialiased seam between equal fills.
            let square = node.shared_column.is_some()
                && node.style.pixel_metrics
                && node.style.chromium_pagination
                && color.alpha == 1.
                && node.style.opacity.unwrap_or(1.) == 1.
                && (0..4).all(|other| {
                    widths[other] == 0.
                        || (node.style.border_style[other] == BorderStyle::Solid
                            && node.style.border_color[other] == color)
                });
            let corners = if square {
                match edge {
                    TOP => [(x, y), (right, y), (right, inner.1), (x, inner.1)],
                    RIGHT => [(right, y), (right, bottom), (inner.2, bottom), (inner.2, y)],
                    BOTTOM => [(right, bottom), (x, bottom), (x, inner.3), (right, inner.3)],
                    _ => [(x, bottom), (x, y), (inner.0, y), (inner.0, bottom)],
                }
            } else {
                match edge {
                    TOP => [(x, y), (right, y), (inner.2, inner.1), (inner.0, inner.1)],
                    RIGHT => [(right, y), (right, bottom), (inner.2, inner.3), (inner.2, inner.1)],
                    BOTTOM => {
                        [(right, bottom), (x, bottom), (inner.0, inner.3), (inner.2, inner.3)]
                    }
                    _ => [(x, bottom), (x, y), (inner.0, inner.1), (inner.0, inner.3)],
                }
            };

            if let Some(path) = polygon(&corners) {
                surface.set_fill(Some(paint));
                surface.draw_path(&path);
                if square && edge == BOTTOM && node.repeat_bottom_rule {
                    surface.draw_path(&path);
                }
            }

            continue;
        }

        // Dashes and dots run along the middle of the side, from corner to corner.
        let band = [top, side, below, left][edge];
        let (start, end) = match edge {
            TOP => ((x, y + band / 2.0), (right, y + band / 2.0)),
            RIGHT => ((right - band / 2.0, y), (right - band / 2.0, bottom)),
            BOTTOM => ((right, bottom - band / 2.0), (x, bottom - band / 2.0)),
            _ => ((x + band / 2.0, bottom), (x + band / 2.0, y)),
        };
        let mut builder = PathBuilder::new();

        builder.move_to(start.0, start.1);
        builder.line_to(end.0, end.1);

        let Some(path) = builder.finish() else { continue };
        let dash = if style == BorderStyle::Dashed { band * 2.0 } else { band };
        let cap = if style == BorderStyle::Dotted { LineCap::Round } else { LineCap::Butt };
        let gap = if style == BorderStyle::Dotted { band * 2.0 } else { band * 1.2 };

        surface.set_fill(None);
        surface.set_stroke(Some(Stroke {
            paint: paint.paint,
            width: band,
            miter_limit: 10.0,
            line_cap: cap,
            line_join: LineJoin::Miter,
            opacity: paint.opacity,
            dash: Some(StrokeDash {
                array: if style == BorderStyle::Dotted { vec![0.0, gap] } else { vec![dash, gap] },
                offset: if style == BorderStyle::Dotted { -band / 2.0 } else { 0.0 },
            }),
        }));
        surface.draw_path(&path);
        surface.set_stroke(None);
    }
}

/// Paints the rules of a columns view (its border box at `bounds`) over its background and
/// under its content, as one layout artifact when marking: down the middle of each gap between
/// two columns that hold content, as tall as the columns, in the rule's width, style and color.
#[cfg_attr(target_family = "wasm", inline(never))]
fn paint_column_rules(
    surface: &mut Surface,
    node: &Node,
    rule: super::style::Border,
    bounds: Bounds,
    marking: bool,
) {
    let frame = &node.frame;
    let top = bounds.y + frame.padding[TOP] + frame.border[TOP];
    let height = frame.height
        - frame.padding[TOP]
        - frame.border[TOP]
        - frame.padding[BOTTOM]
        - frame.border[BOTTOM];
    let mut rules = super::columns::rules(node).peekable();

    if rule.width <= 0.0 || height <= 0.0 || rules.peek().is_none() {
        return;
    }
    if marking {
        surface.start_tagged(ContentTag::Artifact(Artifact::with_kind(ArtifactType::Layout)));
    }

    let band = rule.width;
    for middle in rules {
        let x = bounds.x + middle;
        let paint = fill(rule.color, paint_opacity(rule.color, node));

        if !matches!(rule.style, BorderStyle::Dashed | BorderStyle::Dotted) {
            let (mut left, mut right) = (x - band / 2.0, x + band / 2.0);
            let mut bottom = top + height;
            let mut top = top;
            // A fractional gap needs its own paint rounding. Preserve
            // whole-pixel gutters and their position relative to the page.
            if node.style.chromium_pagination
                && node.style.pixel_metrics
                && band >= 0.75
                && node
                    .columns
                    .as_ref()
                    .and_then(|c| c.gap)
                    .is_some_and(|g| (g / 0.75).fract() != 0.)
            {
                let snap = |v: f32| (v / 0.75).round() * 0.75;
                // On an exact half pixel the rule belongs on the
                // preceding side in the column progression direction.
                let horizontal = |x: f32| {
                    if node.style.paragraph_rtl == Some(true) {
                        (x / 0.75 - 0.5).ceil() * 0.75
                    } else {
                        snap(x)
                    }
                };
                left = horizontal(left);
                right = horizontal(right);
                top = snap(top);
                bottom = snap(bottom);
            }
            if let Some(path) =
                polygon(&[(left, top), (right, top), (right, bottom), (left, bottom)])
            {
                surface.set_fill(Some(paint));
                surface.draw_path(&path);
            }
            continue;
        }

        // Dashes and dots run down the middle of the gap, as a border's run along its side.
        let mut builder = PathBuilder::new();
        builder.move_to(x, top);
        builder.line_to(x, top + height);
        let Some(path) = builder.finish() else { continue };
        let dotted = rule.style == BorderStyle::Dotted;

        surface.set_fill(None);
        surface.set_stroke(Some(Stroke {
            paint: paint.paint,
            width: band,
            miter_limit: 10.0,
            line_cap: if dotted { LineCap::Round } else { LineCap::Butt },
            line_join: LineJoin::Miter,
            opacity: paint.opacity,
            dash: Some(StrokeDash {
                array: if dotted { vec![0.0, band * 2.0] } else { vec![band * 2.0, band * 1.2] },
                offset: if dotted { -band / 2.0 } else { 0.0 },
            }),
        }));
        surface.draw_path(&path);
        surface.set_stroke(None);
    }

    if marking {
        surface.end_tagged();
    }
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn paint_borders(surface: &mut Surface, node: &Node, bounds: Bounds, content_top: f32) {
    let widths = node.frame.border;

    let style = &node.style;
    // Shared column edges are painted on the CSS pixel grid. Snap
    // endpoints independently so neighbouring cells share the seam.
    let snap = |v: f32| (v / 0.75).round() * 0.75;
    let bounds = if node.clips_rows()
        && style.pixel_metrics
        && corner_radii(node, bounds) == [0.; 4]
        && bounds.width > widths[LEFT] + widths[RIGHT] + 0.75
        && bounds.height > widths[TOP] + widths[BOTTOM] + 0.75
    {
        // Snap the far edges independently. Text still wraps at the CSS layout width.
        let x = snap(bounds.x + 0.75 / 64.);
        let y = snap(bounds.y);
        let width = snap(bounds.x + bounds.width) - x;
        let height = snap(bounds.y + bounds.height) - y;
        Bounds { x, y, width, height }
    } else if (node.clips_rows() || (node.clips_line() && corner_radii(node, bounds) != [0.; 4]))
        && style.align_self == Some(super::style::Align::Baseline)
    {
        Bounds { x: snap(bounds.x + 0.75 / 64.), y: snap(bounds.y), ..bounds }
    } else if style.pixel_metrics
        && style.chromium_pagination
        && (node.shared_column.is_some()
            || (style.is_row() && node.role.is_none() && node.kind == Kind::View))
        && (widths[LEFT] > 0. || widths[RIGHT] > 0.)
    {
        let x = snap(bounds.x);
        // Align adjoining rows on the same grid when the two halves
        // form a full CSS pixel. Preserve subpixel hairlines.
        let aligned = widths[TOP].max(widths[BOTTOM]) >= 0.375;
        let vertical = |v: f32| content_top + snap(v - content_top);
        let y = if aligned { vertical(bounds.y) } else { bounds.y };
        let height = if aligned { vertical(bounds.y + bounds.height) - y } else { bounds.height };
        Bounds { x, y, width: snap(bounds.x + bounds.width) - x, height }
    } else {
        bounds
    };
    let radii = corner_radii(node, bounds);

    surface.set_stroke(None);

    // Square corners: each side is its own trapezoid, mitred where it meets a neighbouring border,
    // so nothing is clipped and a side without a border paints nothing at all.
    // The browser uses a single stroke for solid flex and textarea outlines.
    let uniform = radii == [0.; 4]
        && style.pixel_metrics
        && style.chromium_pagination
        && widths[TOP] > 0.
        && widths == [widths[TOP]; 4]
        && style.border_style == [BorderStyle::Solid; 4]
        && style.border_color == [style.border_color[TOP]; 4]
        && bounds.width > widths[TOP]
        && bounds.height > widths[TOP];
    // An editable textarea draws this stroke in the widget appearance. Painting
    // another copy behind it darkens the edges and exposes the unsnapped box.
    if uniform
        && let Some(field) = &node.field
        && field.paints_area_border(widths[TOP], style.border_color[TOP])
    {
        return;
    }
    let single_outline = uniform
        && (node.clips_rows()
            || (style.is_row() && node.role.is_none() && node.kind == Kind::View));
    if radii == [0.0; 4] && !single_outline {
        paint_square_borders(surface, node, bounds, widths);

        return;
    }

    let Some(ring) = border_ring(bounds, radii, widths) else { return };
    let drawn: Vec<usize> =
        [TOP, RIGHT, BOTTOM, LEFT].into_iter().filter(|side| widths[*side] > 0.0).collect();
    let one_paint = drawn.iter().all(|side| {
        style.border_style[*side] == BorderStyle::Solid
            && style.border_color[*side] == style.border_color[drawn[0]]
    });

    if one_paint {
        // The ring is exactly the border area, whatever the widths: fill it without a clip.
        let color = style.border_color[drawn[0]];
        // Native rounded controls use a centered stroke, just like a
        // widget appearance. Two filled contours rasterize differently.
        let width = widths[TOP];
        let half = width / 2.;
        if (single_outline || node.clips_rows() || node.clips_line())
            && width > 0.
            && widths == [width; 4]
            && (single_outline || radii.iter().all(|r| *r >= half))
            && bounds.width > width
            && bounds.height > width
            && let Some(path) = rounded_path(
                Bounds {
                    x: bounds.x + half,
                    y: bounds.y + half,
                    width: bounds.width - width,
                    height: bounds.height - width,
                },
                radii.map(|v| (v - half).max(0.)),
            )
        {
            let paint = fill(color, paint_opacity(color, node));
            surface.set_fill(None);
            surface.set_stroke(Some(Stroke {
                paint: paint.paint,
                width,
                miter_limit: 10.,
                line_cap: LineCap::Butt,
                line_join: LineJoin::Miter,
                opacity: paint.opacity,
                dash: None,
            }));
            surface.draw_path(&path);
            surface.set_stroke(None);
            // Blink paints the scrolling textarea canvas inside a rectangular
            // clip after the border. Cover the stroke's inner antialiasing only.
            if node.clips_rows()
                && single_outline
                && bounds.width > 2. * width
                && bounds.height > 2. * width
                && style.background.is_some_and(|color| paint_opacity(color, node) == 1.)
            {
                let inner = Bounds {
                    x: bounds.x + width,
                    y: bounds.y + width,
                    width: bounds.width - 2. * width,
                    height: bounds.height - 2. * width,
                };
                if let Some(clip) = rounded_path(inner, [0.; 4]) {
                    surface.push_clip_path(&clip, &FillRule::NonZero);
                    paint_background(surface, node, bounds);
                    surface.pop();
                }
            }
            return;
        }
        let mut ring_fill = fill(color, paint_opacity(color, node));

        ring_fill.rule = FillRule::EvenOdd;
        surface.set_fill(Some(ring_fill));
        surface.draw_path(&ring);

        return;
    }

    for side in [TOP, RIGHT, BOTTOM, LEFT] {
        if widths[side] <= 0.0 {
            continue;
        }

        let Some(wedge) = side_wedge(side, bounds, widths) else { continue };
        let Some(share) = side_share(side, bounds, widths) else { continue };
        let color = style.border_color[side];
        let opacity = paint_opacity(color, node);

        surface.push_clip_path(&ring, &FillRule::EvenOdd);
        surface.push_clip_path(&share, &FillRule::NonZero);
        surface.push_clip_path(&wedge, &FillRule::NonZero);

        let bands = style.border_style[side].bands(side, color, widths[side]);
        match style.border_style[side] {
            BorderStyle::Solid => {
                surface.set_fill(Some(fill(color, opacity)));
                surface.draw_path(&wedge);
            }
            _ if bands.is_some() => {
                for (from, to, tone) in bands.into_iter().flatten() {
                    let Some(band) = border_band(bounds, radii, widths, from, to) else { continue };
                    surface.push_clip_path(&band, &FillRule::EvenOdd);
                    surface.set_fill(Some(fill(tone, paint_opacity(tone, node))));
                    surface.draw_path(&wedge);
                    surface.pop();
                }
            }
            dashed => {
                let dash =
                    if dashed == BorderStyle::Dashed { widths[side] * 2.0 } else { widths[side] };

                if let Some(edge) = side_edge(side, bounds, radii) {
                    let paint = fill(color, opacity);

                    surface.set_fill(None);
                    surface.set_stroke(Some(Stroke {
                        paint: paint.paint,
                        width: widths[side] * 2.0,
                        miter_limit: 10.0,
                        line_cap: LineCap::Butt,
                        line_join: LineJoin::Miter,
                        opacity: paint.opacity,
                        dash: Some(StrokeDash {
                            array: vec![dash, widths[side] * 1.2],
                            offset: 0.0,
                        }),
                    }));
                    surface.draw_path(&edge);
                    surface.set_stroke(None);
                }
            }
        }

        surface.pop();
        surface.pop();
        surface.pop();
    }
}

/// The two diagonal ridges on a resizable textarea are decoration, not text.
fn paint_grip(surface: &mut Surface, node: &Node, bounds: Bounds, marking: bool) {
    // The default widget border belongs to its appearance, not the CSS box.
    let border = node.field.as_ref().map_or(0., |field| field.border_width());
    let [top, right, bottom, left] = node.frame.border.map(|edge| edge.max(border));
    if bounds.width - left - right < 9. || bounds.height - top - bottom < 9. {
        return;
    }
    let snap = |v: f32| (v / 0.75).round() * 0.75;
    let (x, direction) = if node.style.paragraph_rtl == Some(true) {
        (snap(bounds.x + left) + 1.5, -1.)
    } else {
        (snap(bounds.x + bounds.width - right + 0.75 / 64.) - 1.5, 1.)
    };
    // Blink's print transform puts device hairlines just inside the
    // snapped edge. Use the preceding float at a pixel boundary.
    let x = x.next_down();
    let y = (snap(bounds.y + bounds.height - bottom) - 1.5).next_down();
    if marking {
        surface.start_tagged(ContentTag::Artifact(Artifact::with_kind(ArtifactType::Layout)));
    }
    surface.set_fill(None);
    for (shade, offset) in [(0, 0.), (255, 0.75)] {
        let mut builder = PathBuilder::new();
        for length in [5.25, 2.25] {
            let side = length - offset;
            builder.move_to(x, y - side);
            builder.line_to(x - direction * side, y);
        }
        if let Some(path) = builder.finish() {
            surface.set_stroke(Some(Stroke {
                paint: rgb::Color::new(shade, shade, shade).into(),
                width: 0.,
                miter_limit: 10.,
                line_cap: LineCap::Butt,
                line_join: LineJoin::Miter,
                opacity: NormalizedF32::new(0.45).unwrap_or(NormalizedF32::ONE),
                dash: None,
            }));
            surface.draw_path(&path);
        }
    }
    surface.set_stroke(None);
    if marking {
        surface.end_tagged();
    }
}

fn paint_text(surface: &mut Surface, node: &Node, bounds: Bounds, tags: &mut Tags, marking: bool) {
    let Some(text) = node.text.as_ref() else { return };

    if node.lines.is_empty() {
        return;
    }

    let shaped = text.shaped();
    let fonts = fonts();
    let frame = &node.frame;
    let origin_x = bounds.x + frame.padding[LEFT] + frame.border[LEFT];
    let origin_y = bounds.y + frame.padding[TOP] + frame.border[TOP];
    let (start_edge, end_edge) = tags.content_edges;
    let clip_marker = node.style.chromium_pagination
        && node.role == Some(Role::Label)
        && node.style.absolute
        && (bounds.x < start_edge || bounds.x + bounds.width > end_edge);
    let matrix = surface.cur_transform();
    let edges = tags
        .cuts
        .then_some(tags.print_edges)
        .and_then(|edges| Node::local_edges(edges, matrix.sx(), matrix.kx(), matrix.tx()));
    let limits = node.line_clip(origin_x, edges).map(|(start, end)| {
        if node.clips_line() && end < edges.map_or(f32::INFINITY, |(_, r)| r) {
            if matrix.sx() == 1. {
                (start, (end / 0.75).round() * 0.75)
            } else {
                (start, start + ((end - start) / 0.75).round() * 0.75)
            }
        } else {
            (start, end)
        }
    });
    let clip_line = limits.is_some_and(|(start, end)| {
        node.lines.iter().any(|line| {
            let left = origin_x + line.x;
            left < start || left + line.width > end
        })
    });
    let (start_edge, end_edge) = limits.unwrap_or(tags.content_edges);
    let clip_rows = node.clips_rows();
    let bottom = if clip_rows {
        // Snap the border to the same CSS pixel grid as the text baseline.
        let edge = bounds.y + bounds.height - frame.border[BOTTOM];
        tags.content_top + ((edge - tags.content_top) / 0.75).round() * 0.75
    } else {
        tags.page_height
    };
    let clip = if clip_rows {
        let left = bounds.x + frame.border[LEFT];
        let right = bounds.x + bounds.width - frame.border[RIGHT];
        let top = bounds.y + frame.border[TOP];
        polygon(&[(left, top), (right, top), (right, bottom), (left, bottom)])
    } else if clip_marker || clip_line {
        polygon(&[
            (start_edge, 0.),
            (end_edge, 0.),
            (end_edge, tags.page_height.max(tags.content_bottom)),
            (start_edge, tags.page_height.max(tags.content_bottom)),
        ])
    } else {
        None
    };
    if let Some(path) = &clip {
        surface.push_clip_path(path, &FillRule::NonZero);
    }

    surface.set_stroke(None);

    let tagged_runs_needed = marking
        && shaped.spans.iter().any(|span| {
            span.href.is_some()
                || span.lang.is_some()
                || span.generated.as_deref().and_then(GeneratedSpan::footnote_target).is_some()
        });
    let mut first_run = 0;
    // One buffer for every run of the document: cleared, never shrunk.
    let mut drawn = std::mem::take(&mut tags.glyphs);
    // As Chromium draws it, a text laid out with pixel line metrics sits on a whole CSS pixel
    // from the corner of the page's content box: the exact baseline, rounded, half a pixel
    // downwards (with a little allowance for float arithmetic). Its lines keep their exact layout.
    let pixel_baselines = shaped.spans.iter().any(|span| span.pixel_metrics);
    // A line holding raised or lowered text has its baseline a fraction of a pixel below its
    // top: Chromium puts the top of such a line on the pixel at or above it and the baseline
    // that far below, unrounded.
    let shifted = pixel_baselines && shaped.spans.iter().any(|span| span.baseline_shift != 0.0);
    for line in node.lines.iter() {
        let mut baseline = origin_y + line.y + line.ascent;
        if pixel_baselines {
            const PIXEL: f32 = 0.75;
            let top = tags.content_top;
            baseline = if shifted {
                let line_top = origin_y + line.y;
                top + ((line_top - top) / PIXEL + 0.001).floor() * PIXEL + line.ascent
            } else if let Some((reference, origin, offset)) = tags.middle_baseline
                && (baseline - reference).abs() < 0.01
                && !clip_rows
            {
                let unit = PIXEL / 64.;
                let snapped = top + ((origin - top) / PIXEL).round() * PIXEL;
                snapped + (offset / unit).round() * unit
            } else {
                top + ((baseline - top) / PIXEL + 0.501).floor() * PIXEL
            };
        }
        let line_start = origin_x + line.x;
        let mut pen = line_start;
        let (glyphs, runs, range) = line.content(shaped);
        let glyph_range = &glyphs[range.clone()];
        let order = shaped.reorder_runs(glyphs, runs, &range);
        // The last line kept of a text cut short stands for the rest of the text as well, so
        // extraction and assistive technology read the text whole.
        let ellipsis = line.ellipsis_text();
        let actual_text = if clip_line || (clip_rows && baseline >= bottom) {
            None
        } else if line.clamped {
            shaped.glyphs.get(line.glyphs.start).map(|first| &shaped.text[first.start as usize..])
        } else {
            order.as_ref().and_then(|_| {
                Some(
                    &shaped.text
                        [glyph_range.first()?.start as usize..glyph_range.last()?.end as usize],
                )
            })
        };
        let marked = (marking && !tagged_runs_needed).then(|| {
            surface.start_tagged(ContentTag::Span(SpanTag::empty().with_actual_text(actual_text)))
        });
        let selected_hyphen =
            line.hyphen.then(|| glyph_range.last().expect("a hyphen ends the line").start);

        let visual_runs = order.as_deref();
        // The logically last run of the line, whose glyphs may be the paragraph's.
        let last_slot = runs.partition_point(|run| run.glyphs.start < range.end).checked_sub(1);
        // Lines are in logical order. Advance past each completed run once.
        while shaped.runs.get(first_run).is_some_and(|run| run.glyphs.end <= line.glyphs.start) {
            first_run += 1;
        }
        let first = if std::ptr::eq(runs, shaped.runs.as_slice()) { first_run } else { 0 };
        let slots = visual_runs.map_or(first..runs.len(), |runs| 0..runs.len());
        let mut tagged_runs = Vec::new();
        for slot in slots {
            let logical_slot = visual_runs.map_or(slot, |order| order[slot]);
            let run = &runs[logical_slot];
            if visual_runs.is_none() && run.glyphs.start >= range.end {
                break;
            }
            let start = run.glyphs.start.max(range.start);
            let end = run.glyphs.end.min(range.end);

            if start >= end {
                continue;
            }

            let span = &line.spans(shaped)[run.span];
            let face = fonts.face(run.face);
            let baseline = baseline - span.baseline_offset(&face, line);
            let mono = (clip_line || clip_rows)
                && matches!(fonts.family_name(face.family), "Courier" | "DejaVu Sans Mono");
            let precise_size = (node.repeating_table_text
                || (clip_rows && mono && corner_radii(node, bounds) == [0.; 4]))
                && span.pixel_metrics
                && !span.layout_unit_advances()
                && span.size >= 0.75 / 64.;
            let mut run_start = pen;
            // At a weight change Blink starts a new fragment on the next layout
            // unit. Keep the exact pen so rounding cannot accumulate along a line.
            if span.print_advances
                && span.pixel_metrics
                && node.style.chromium_pagination
                && visual_runs.is_none()
                && start > range.start
                && logical_slot > 0
                && line.spans(shaped)[runs[logical_slot - 1].span].requested_weight
                    != span.requested_weight
            {
                let unit = 0.75 / 64.;
                run_start = line_start + ((pen - line_start) / unit).ceil() * unit;
            }
            // A hanging separator at a soft wrap returns to the paragraph
            // direction (UAX #9 L1). Reversing it with the preceding RTL
            // word adds a leading space to the visual line.
            let mut slice = &glyphs[start..end];
            if span.pixel_metrics
                && run.level.is_rtl()
                && end == range.end
                && end < glyphs.len()
                && span.paragraph_rtl != Some(true)
            {
                while slice.last().is_some_and(|glyph| glyph.hangs()) {
                    slice = &slice[..slice.len() - 1];
                }
                if slice.is_empty() {
                    continue;
                }
            }
            // A selected author break is both the source soft hyphen and
            // the visible mark in Chromium's printed text layer.
            let hyphen = if slice[0].automatic_hyphen {
                Some("‐")
            } else if slice[0].discretionary && node.style.chromium_pagination && span.pixel_metrics
            {
                Some("\u{ad}‐")
            } else {
                None
            };
            // The last run of the last line kept stands for the text left out as well. When it
            // is the ellipsis, its glyphs index the ellipsis text and it stands for that alone.
            let last_kept = line.clamped && Some(logical_slot) == last_slot;
            let ellipsis = ellipsis.filter(|_| last_kept);
            drawn.clear();

            let mut gap = 0.;
            // For exact-size text, keep native advances inside each
            // word and settle the PDF cursor at the expansion space.
            let mut word_error = 0.;
            let mut add = |glyph: &super::text::Glyph| {
                if glyph.discretionary && Some(glyph.start) != selected_hyphen {
                    return;
                }
                let stretch = if glyph.whitespace { line.space_stretch } else { 0.0 };
                let advance = glyph.advance_at(pen - (origin_x + line.x)) + stretch;
                pen += advance;
                // Ink entirely in the print margin must not survive as
                // selectable text. Keep the partially intersecting glyphs.
                // A zero-size span can still carry spacing. Advance the pen above,
                // but never normalize glyph coordinates by a zero em size.
                let mut offset = glyph.x_offset;
                if span.size <= 0.0
                    || ((clip_marker || clip_line)
                        && (pen <= start_edge || pen - advance >= end_edge))
                    || (clip_line
                        && pen > end_edge
                        && !glyph.whitespace
                        && face.ink_bounds(glyph.id, span.size).is_some_and(|[left, _, _, _]| {
                            // Align the ink of a partially visible substitute
                            // glyph with the original monospace bearing.
                            if mono
                                && node.clips_line()
                                && let Some(ch) = shaped
                                    .text
                                    .get(glyph.start as usize..)
                                    .and_then(|s| s.chars().next())
                                && let Some(bearing) =
                                    super::form_appearance::mono_left(ch, span.size)
                            {
                                offset += bearing - left;
                            }
                            // Allow half a subpixel at the transformed print
                            // boundary for the quantization of glyph origins.
                            let tolerance =
                                if pixel_baselines && !node.clips_line() && matrix.sx() != 1. {
                                    0.75 / 16.
                                } else {
                                    0.
                                };
                            pen - advance + offset + left >= end_edge + tolerance
                        }))
                {
                    if drawn.is_empty() {
                        run_start = pen;
                    }
                    return;
                }

                // Preserve the position of each visible glyph, but never
                // emit hidden letters from a partially clipped last line.
                if clip_rows
                    && baseline >= bottom
                    && (glyph.control
                        || glyph.whitespace
                        || face.ink_bounds(glyph.id, span.size).is_none_or(|[_, top, _, _]| {
                            if mono
                                && let Some(inset) = shaped
                                    .text
                                    .get(glyph.start as usize..)
                                    .and_then(|t| t.chars().next())
                                    .and_then(|ch| {
                                        super::form_appearance::row_ink(ch, span.size, line.height)
                                    })
                            {
                                let start = origin_y + line.y;
                                return ((start - tags.content_top) / 0.75).round() * 0.75
                                    + tags.content_top
                                    + inset
                                    >= bottom;
                            }
                            baseline - glyph.y_offset + top >= bottom
                        }))
                {
                    if drawn.is_empty() {
                        run_start = pen;
                    } else {
                        gap += advance;
                    }
                    return;
                }
                let skipped = std::mem::take(&mut gap);
                // A line break has no shape of its own; drawing it would show the missing-glyph box.
                let id = if glyph.control { face.space_glyph() } else { u32::from(glyph.id) };

                let residual = if precise_size && !glyph.control {
                    // Match the layout-unit advance at the serialized font size.
                    let size = (span.size / 0.75 * 100.).floor() * 0.0075;
                    let layout = (span.size / 0.75 * 64.).floor() * (0.75 / 64.);
                    face.pdf_advance_residual(glyph.id) + advance / span.size * (layout / size - 1.)
                } else if span.correct_pdf_advances() && !glyph.control {
                    face.pdf_advance_residual(glyph.id)
                } else if node.rtl_print_column && !glyph.control && !run.level.is_rtl() {
                    // Chrome starts a new text offset at a kerned pair. Carry
                    // the PDF font's width rounding up to that same boundary.
                    let width = face.nominal_advance(glyph.id);
                    word_error += width - (width * 1000.).round() / 1000.;
                    if (advance / span.size - width).abs() > 0.00001 {
                        std::mem::take(&mut word_error)
                    } else {
                        0.
                    }
                } else if line.space_stretch > 0. && span.layout_unit_advances() && !glyph.control {
                    word_error += face.pdf_advance_residual(glyph.id);
                    if glyph.whitespace { std::mem::take(&mut word_error) } else { 0. }
                } else {
                    0.
                };
                drawn.push(KrillaGlyph::new(
                    GlyphId::new(id),
                    (advance + skipped) / span.size + residual,
                    if glyph.control { 0. } else { (offset + skipped) / span.size },
                    glyph.y_offset / span.size,
                    0.0,
                    if let Some(mark) = hyphen {
                        0..mark.len()
                    } else {
                        // An unused author soft hyphen has no ink. Preserve
                        // its source character in the previous cluster.
                        let to = glyph.end as usize;
                        let extra = if node.style.chromium_pagination
                            && span.pixel_metrics
                            && shaped.text.get(to..).is_some_and(|t| t.starts_with('\u{ad}'))
                            && glyphs
                                .get(end)
                                .is_some_and(|g| g.discretionary && !g.automatic_hyphen)
                            && end + 1 < range.end
                        {
                            '\u{ad}'.len_utf8()
                        } else {
                            0
                        };
                        glyph.start as usize..to + extra
                    },
                    None,
                ));
            };
            if run.level.is_rtl() {
                for cluster in slice.chunk_by(|a, b| a.start == b.start).rev() {
                    cluster.iter().for_each(&mut add);
                }
            } else {
                slice.iter().for_each(add);
            }

            if line.leader_fill > 0.0
                && span.size > 0.0
                && span.is_leader()
                && let [glyph] = slice
                && glyph.advance > 0.0
            {
                let count = ((line.leader_fill / glyph.advance).floor() as usize).min(4096);
                let spare = line.leader_fill - glyph.advance * count as f32;
                for index in 0..=count {
                    let advance = glyph.advance + if index == count { spare } else { 0.0 };
                    if index == 0 {
                        drawn.clear();
                    } else {
                        pen += glyph.advance;
                    }
                    drawn.push(KrillaGlyph::new(
                        GlyphId::new(u32::from(glyph.id)),
                        advance / span.size,
                        if glyph.control { 0. } else { glyph.x_offset / span.size },
                        glyph.y_offset / span.size,
                        0.0,
                        glyph.start as usize..glyph.end as usize,
                        None,
                    ));
                }
                pen += spare;
            }

            // Hidden text is not written at all: Chromium leaves it out of the page, and it must
            // not be found by copying or search.
            if drawn.is_empty() || span.hidden {
                continue;
            }
            let tagged_run = tagged_runs_needed.then(|| {
                let shown = if ellipsis.is_some() {
                    let cut = shaped
                        .glyphs
                        .get(line.glyphs.end)
                        .map_or(shaped.text.len(), |glyph| glyph.start as usize);

                    cut..shaped.text.len()
                } else if clip_line {
                    // Link labels and ActualText must exclude the clipped tail.
                    // A right-to-left run emits its clusters in reverse order.
                    let a = &drawn[0].text_range;
                    let b = &drawn[drawn.len() - 1].text_range;
                    a.start.min(b.start)..a.end.max(b.end)
                } else {
                    slice[0].start as usize..slice[slice.len() - 1].end as usize
                };
                let read = if last_kept && !clip_line {
                    shown.start..shaped.text.len()
                } else {
                    shown.clone()
                };
                let actual = (order.is_some() || last_kept).then(|| &shaped.text[read]);
                let identifier = surface
                    .start_tagged(ContentTag::Span(SpanTag::empty().with_actual_text(actual)));
                (identifier, &shaped.text[shown])
            });
            if let Some(background) = span.background
                && let Some(path) = polygon(&[
                    (run_start, origin_y + line.y),
                    (pen, origin_y + line.y),
                    (pen, origin_y + line.y + line.height),
                    (run_start, origin_y + line.y + line.height),
                ])
            {
                surface.set_fill(Some(fill(background, background.alpha)));
                surface.draw_path(&path);
            }

            let ink = fill(span.color, span.opacity.unwrap_or(span.color.alpha));

            surface.set_fill(Some(ink.clone()));

            if span.slanted {
                // A family without an italic face is slanted about the baseline, as CSS
                // synthesizes an oblique face.
                surface.push_transform(&Transform::from_row(
                    1.0,
                    0.0,
                    -SYNTHETIC_SLANT,
                    1.0,
                    SYNTHETIC_SLANT * baseline,
                    0.0,
                ));
            }

            // Chromium serializes the print font size in hundredths of a CSS
            // pixel. Round only the painted face, never the layout or baseline.
            let paint_size =
                if precise_size { (span.size / 0.75 * 100.).floor() * 0.0075 } else { span.size };
            surface.draw_glyphs(
                Point::from_xy(run_start, baseline),
                &drawn,
                face.font.clone(),
                hyphen.or(ellipsis).unwrap_or(&shaped.text),
                paint_size,
                false,
            );

            if span.slanted {
                surface.pop();
            }

            let (link_start, link_end) = if clip_line {
                (run_start.max(start_edge), pen.min(end_edge))
            } else {
                (run_start, pen)
            };
            let link = if (tags.links_enabled || tagged_runs_needed)
                && let Some(target) = span
                    .generated
                    .as_deref()
                    .and_then(GeneratedSpan::footnote_target)
                    .filter(|target| tags.footnote_positions.contains_key(target))
                    .map(LinkTarget::Footnote)
                    .or_else(|| span.href.as_ref().map(|href| LinkTarget::Href(href.clone())))
                && let Some(rect) = Rect::from_xywh(
                    link_start,
                    origin_y + line.y,
                    link_end - link_start,
                    line.height,
                )
                .and_then(|rect| rect.transform(surface.cur_transform()))
            {
                Some((rect, target))
            } else {
                None
            };

            let decorations = [
                (span.decoration.underline, face.underline),
                (span.decoration.line_through, face.strikeout),
            ];

            for (drawn, (position, thickness)) in decorations {
                let top = baseline - (position + thickness / 2.0) * span.size;

                if drawn
                    && let Some(path) = polygon(&[
                        (run_start, top),
                        (pen, top),
                        (pen, top + thickness * span.size),
                        (run_start, top + thickness * span.size),
                    ])
                {
                    surface.set_fill(Some(ink.clone()));
                    surface.draw_path(&path);
                }
            }
            if let Some((identifier, run_text)) = tagged_run {
                surface.end_tagged();
                tagged_runs.push((
                    logical_slot,
                    identifier,
                    span.lang.as_deref(),
                    link.map(|(rect, target)| (rect, target, run_text.trim().to_owned())),
                ));
            } else if let Some((rect, target)) = link {
                tags.links.push(Link { rect, target, marked: None });
            }
        }

        tagged_runs.sort_unstable_by_key(|run| run.0);
        for (_, identifier, lang, link) in tagged_runs {
            if let Some((rect, target, label)) = link {
                let content = tags.content.entry(node.id).or_default();
                let index = content.len();
                let mut tag = Tag::Link.with_lang(lang.map(str::to_owned));
                let label = if let LinkTarget::Footnote(note) = &target {
                    if !note.citation {
                        let citation = FootnoteTarget { citation: true, ..*note };
                        if tags.tagged_footnote_calls.insert(citation) {
                            tag = tag.with_id(Some(citation.tag_id()));
                        }
                    }
                    if note.citation {
                        "Back to citation".to_owned()
                    } else {
                        format!(
                            "Go to {} {label}",
                            if note.endnote { "endnote" } else { "footnote" }
                        )
                    }
                } else {
                    label
                };
                content.push(group(tag, vec![identifier.into()]).into());
                tags.links.push(Link { rect, target, marked: Some((node.id, index, label)) });
            } else if let Some(lang) = lang {
                tags.content.entry(node.id).or_default().push(
                    group(Tag::Span.with_lang(Some(lang.to_owned())), vec![identifier.into()])
                        .into(),
                );
            } else {
                tags.add(node.id, identifier);
            }
        }
        if let Some(identifier) = marked {
            surface.end_tagged();

            tags.add(node.id, identifier);
        }
    }
    if clip.is_some() {
        surface.pop();
    }
    tags.glyphs = drawn;
}

/// Sizes and positions an image inside its content box.
fn object_fit(node: &Node, container: (f32, f32), image: (f32, f32)) -> (f32, f32, f32, f32) {
    let (cw, ch) = container;
    let (iw, ih) = image;
    let [px, py] = node.style.object_position;

    let fraction = |position: Option<Length>| match position {
        Some(Length::Fraction(fraction)) => fraction,
        _ => 0.5,
    };

    let points = |position: Option<Length>| match position {
        Some(Length::Points(points)) => Some(points),
        _ => None,
    };

    let contain = || {
        if cw / ch > iw / ih {
            let width = ch * iw / ih;

            (
                width,
                ch,
                points(px).unwrap_or((cw - width) * fraction(px)),
                points(py).unwrap_or(0.0),
            )
        } else {
            let height = cw * ih / iw;

            (
                cw,
                height,
                points(px).unwrap_or(0.0),
                points(py).unwrap_or((ch - height) * fraction(py)),
            )
        }
    };

    let none = || {
        (
            iw,
            ih,
            points(px).unwrap_or((cw - iw) * fraction(px)),
            points(py).unwrap_or((ch - ih) * fraction(py)),
        )
    };

    match node.style.object_fit {
        ObjectFit::Contain => contain(),
        ObjectFit::Cover => {
            if cw / ch > iw / ih {
                let height = cw * ih / iw;

                (
                    cw,
                    height,
                    points(px).unwrap_or(0.0),
                    points(py).unwrap_or((ch - height) * fraction(py)),
                )
            } else {
                let width = ch * iw / ih;

                (
                    width,
                    ch,
                    points(px).unwrap_or((cw - width) * fraction(px)),
                    points(py).unwrap_or(0.0),
                )
            }
        }
        ObjectFit::None => none(),
        ObjectFit::ScaleDown => {
            let (contained, natural) = (contain(), none());

            if contained.0 < natural.0 { contained } else { natural }
        }
        ObjectFit::Fill => (cw, ch, points(px).unwrap_or(0.0), points(py).unwrap_or(0.0)),
    }
}

/// A barcode as filled rectangles, one per run of dark modules, in the node's color.
#[cfg_attr(target_family = "wasm", inline(never))]
fn paint_barcode(surface: &mut Surface, node: &Node, bounds: Bounds) {
    let Some(barcode) = node.barcode.as_ref() else { return };
    let frame = &node.frame;
    let x = bounds.x + frame.padding[LEFT] + frame.border[LEFT];
    let y = bounds.y + frame.padding[TOP] + frame.border[TOP];
    let width = bounds.width
        - frame.padding[LEFT]
        - frame.padding[RIGHT]
        - frame.border[LEFT]
        - frame.border[RIGHT];
    let height = bounds.height
        - frame.padding[TOP]
        - frame.padding[BOTTOM]
        - frame.border[TOP]
        - frame.border[BOTTOM];

    if width <= 0.0 || height <= 0.0 {
        return;
    }

    let symbol = &barcode.symbol;
    let (module_width, module_height, left, top) = symbol.fit(width, height);
    let mut builder = PathBuilder::new();

    for (row, column, length) in symbol.runs() {
        let x0 = x + left + column as f32 * module_width;
        let y0 = y + top + row as f32 * module_height;
        let x1 = x0 + length as f32 * module_width;
        let y1 = y0 + module_height;

        builder.move_to(x0, y0);
        builder.line_to(x1, y0);
        builder.line_to(x1, y1);
        builder.line_to(x0, y1);
        builder.close();
    }

    let Some(path) = builder.finish() else { return };
    let color = node.style.color.unwrap_or(Color::BLACK);

    surface.set_stroke(None);
    surface.set_fill(Some(fill(color, paint_opacity(color, node))));
    surface.draw_path(&path);
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn paint_image(
    surface: &mut Surface,
    node: &Node,
    bounds: Bounds,
    collect_bounds: bool,
) -> Option<Rect> {
    // Hidden replaced elements participate in layout but contribute neither
    // a PDF image stream nor a clickable rectangle.
    if node.style.hidden == Some(true) {
        return None;
    }
    let picture = node.picture.as_deref();
    let vector = node.vector.as_deref();
    let size = picture
        .map(|picture| (picture.width, picture.height))
        .or_else(|| vector.map(super::vector::Vector::size))?;
    let frame = &node.frame;
    let x = bounds.x + frame.padding[LEFT] + frame.border[LEFT];
    let y = bounds.y + frame.padding[TOP] + frame.border[TOP];
    let container_width = bounds.width
        - frame.padding[LEFT]
        - frame.padding[RIGHT]
        - frame.border[LEFT]
        - frame.border[RIGHT];
    let container_height = bounds.height
        - frame.padding[TOP]
        - frame.padding[BOTTOM]
        - frame.border[TOP]
        - frame.border[BOTTOM];

    if container_width <= 0.0 || container_height <= 0.0 {
        return None;
    }

    let (width, height, x_offset, y_offset) =
        object_fit(node, (container_width, container_height), size);
    let (left, top) = (x + x_offset, y + y_offset);
    let clip = rounded_path(bounds, corner_radii(node, bounds))?;
    let opacity = node.style.opacity.unwrap_or(1.0).clamp(0.0, 1.0);

    if let Some(picture) = picture {
        let (transform, size) = picture.placement(left, top, width, height)?;
        surface.push_clip_path(&clip, &FillRule::NonZero);
        surface.push_transform(&transform);
        if opacity < 1.0 {
            surface.push_opacity(NormalizedF32::new(opacity).unwrap_or(NormalizedF32::ONE));
            surface.draw_image(picture.image.clone(), size);
            surface.pop();
        } else {
            surface.draw_image(picture.image.clone(), size);
        }
        surface.pop();
        surface.pop();
    } else if let Some(vector) = vector {
        surface.push_clip_path(&clip, &FillRule::NonZero);
        if opacity < 1.0 {
            surface.push_opacity(NormalizedF32::new(opacity).unwrap_or(NormalizedF32::ONE));
            surface.push_isolated();
        }
        vector.paint(surface, left, top, width, height);
        if opacity < 1.0 {
            surface.pop();
            surface.pop();
        }
        surface.pop();
    }

    if !collect_bounds {
        return None;
    }
    Rect::from_ltrb(
        left.max(bounds.x),
        top.max(bounds.y),
        (left + width).min(bounds.x + bounds.width),
        (top + height).min(bounds.y + bounds.height),
    )
    .and_then(|rect| rect.transform(surface.cur_transform()))
}

/// The node's `transform` as a PDF transform, about its origin.
fn transform_matrix(style: &Style, bounds: Bounds) -> Option<Transform> {
    let [a, b, c, d, e, f] =
        style.transform_matrix(bounds.x, bounds.y, bounds.width, bounds.height)?;

    Some(Transform::from_row(a, b, c, d, e, f))
}

/// The marked content of a tagged document, by node id, and what the painting has met so far.
/// Headings are collected for the bookmarks whether or not the document is tagged. It also
/// carries the painting's reusable glyph buffer.
pub struct Tags {
    content: HashMap<u32, Vec<TagNode>>,
    /// Repeated nodes already painted once: their later copies are pagination artifacts.
    seen: HashSet<u32>,
    /// Where each heading first appears, by node id: its level, text, page index and top.
    headings: HashMap<u32, Heading>,
    /// Graphic bounds for images with a single placement.
    figures: HashMap<u32, Option<BBox>>,
    page_index: usize,
    page_height: f32,
    links_enabled: bool,
    ua2: bool,
    links: Vec<Link>,
    tagged_footnote_calls: HashSet<FootnoteTarget>,
    footnote_positions: HashMap<FootnoteTarget, (usize, f32, f32)>,
    /// The scale the content of the page being painted is drawn at, taken by its page node.
    page_content: Option<Transform>,
    /// The top of the content box of the page being painted, which whole-pixel baselines are
    /// counted from.
    content_top: f32,
    // Layout baseline, control origin and paint offset for neighbouring
    // text on the baseline defined by a middle-aligned control.
    middle_baseline: Option<(f32, f32, f32)>,
    content_edges: (f32, f32),
    print_edges: (f32, f32),
    cuts: bool,
    content_bottom: f32,
    /// The glyphs of the text run being painted, kept to reuse its allocation.
    glyphs: Vec<KrillaGlyph>,
    /// The shadow masks drawn so far, shared by every page.
    shadows: ShadowCache,
    /// Why painting cannot finish: the first shadow whose mask the image library refused.
    refusal: Option<String>,
}

enum LinkTarget {
    Href(Rc<str>),
    Footnote(FootnoteTarget),
}

struct Link {
    rect: Rect,
    target: LinkTarget,
    marked: Option<(u32, usize, String)>,
}

type Heading = (u8, String, usize, f32);

impl Tags {
    fn add(&mut self, id: u32, identifier: Identifier) {
        self.content.entry(id).or_default().push(identifier.into());
    }

    fn heading(&mut self, node: &Node, top: f32) {
        let Some(Role::Heading(level)) = node.role else { return };

        if self.headings.contains_key(&node.id) {
            return;
        }

        let text: String = node.text.as_ref().map_or_else(String::new, |text| {
            text.spans().iter().map(|span| span.text.as_str()).collect::<String>()
        });
        let words: Vec<&str> = text.split_whitespace().collect();
        let text: String = words.join(" ").chars().take(200).collect();

        self.headings.insert(node.id, (level, text, self.page_index, top));
    }
}

/// What kind of artifact a node is in a tagged document, or `None` when it is content.
fn artifact_kind(node: &Node, tags: &mut Tags, bounds: Bounds) -> Option<ArtifactType> {
    if node.role == Some(Role::Artifact) {
        return Some(ArtifactType::Other);
    }

    if !node.is_fixed() {
        return None;
    }

    if node.page_number_text.is_some() {
        return Some(ArtifactType::PageNumber);
    }

    if node.style.absolute {
        // A repeated overlay is page furniture: a header, a footer or a watermark.
        return Some(
            if !node.style.transform.is_empty()
                || node.style.opacity.is_some_and(|opacity| opacity < 1.0)
            {
                ArtifactType::Watermark
            } else if bounds.y + bounds.height / 2.0 < tags.page_height / 2.0 {
                ArtifactType::Header
            } else {
                ArtifactType::Footer
            },
        );
    }

    // A repeated row, such as a table header, is content where it first appears.
    (!tags.seen.insert(node.id)).then_some(ArtifactType::PaginationOther)
}

/// Where a child is painted among its siblings: in CSS's order of layers (boxes with a negative
/// z-index under the flow, then the flow, then positioned boxes, then those with a positive
/// z-index), and in each in the order the children were written.
pub(super) fn paint_key(child: &Node) -> (u8, i32, usize) {
    let positioned = child.style.absolute || child.style.z_index.is_some();
    let z = child.style.z_index.unwrap_or(0);
    let layer = match (positioned, z) {
        (_, z) if z < 0 => 0,
        (false, _) => 1,
        (true, 0) => 2,
        (true, _) => 3,
    };
    (layer, z, child.paint_index)
}

/// Paints the node's shadows, background and borders, as one layout artifact when marking.
fn paint_decorations(
    surface: &mut Surface,
    node: &Node,
    bounds: Bounds,
    tags: &mut Tags,
    marking: bool,
) {
    let decorated = node.style.background.is_some()
        || node.style.extras.is_some()
        || node.frame.border.iter().any(|width| *width > 0.0);

    if bounds.width > 0.0 && bounds.height > 0.0 && decorated {
        if marking {
            surface.start_tagged(ContentTag::Artifact(Artifact::with_kind(ArtifactType::Layout)));
        }

        if let Some(box_shadow) =
            node.style.extras.as_deref().and_then(|extras| extras.box_shadow.as_ref())
        {
            paint_shadows(surface, node, bounds, box_shadow, tags);
        }
        // Snap the painted top and bottom of an atomic inline box
        // independently, without moving the following line.
        let mut background = bounds;
        if node.style.pixel_metrics
            && node.style.chromium_pagination
            && node.frame.border.iter().all(|v| *v == 0.)
            && node.style.align_self.is_some()
            && node.style.flex_basis.is_some()
            && corner_radii(node, bounds) == [0.; 4]
            && node.style.background.is_some()
        {
            let snap = |v: f32| (v / 0.75).round() * 0.75;
            background.y = snap(bounds.y);
            background.height = snap(bounds.y + bounds.height) - background.y;
        }
        // Reflow can leave the border beyond the physical print
        // rectangle. Clip its ink without changing the flex tracks.
        let (left, right) = tags.content_edges;
        let clip = if tags.cuts
            && node.style.chromium_pagination
            && node.style.pixel_metrics
            && node.style.is_row()
            && node.role.is_none()
            && node.kind == Kind::View
            && bounds.x + bounds.width > right
        {
            let top = tags.content_top;
            let bottom = tags.content_bottom;
            polygon(&[(left, top), (right, top), (right, bottom), (left, bottom)])
        } else {
            None
        };
        if let Some(path) = &clip {
            surface.push_clip_path(path, &FillRule::NonZero);
        }
        paint_background(surface, node, background);
        if !node.frame.border.iter().all(|width| *width <= 0.0) {
            paint_borders(surface, node, bounds, tags.content_top);
        }
        if clip.is_some() {
            surface.pop();
        }

        if marking {
            surface.end_tagged();
        }
    }
}

/// Paints, for `node`, the node that starts a BFC holding a float, the decorations of every
/// child and descendant taking part in that BFC ([`super::float::takes_part`]), in the order
/// they are written: the step of CSS 2 Appendix E that comes before the floats. A page draws them
/// at the scale of its content.
fn hoist_all(
    surface: &mut Surface,
    node: &Node,
    bounds: Bounds,
    content: Option<&Transform>,
    tags: &mut Tags,
    marking: bool,
) {
    if let Some(content) = content {
        surface.push_transform(content);
    }
    hoist(surface, node, bounds, tags, marking);
    if content.is_some() {
        surface.pop();
    }
}

/// Paints the decorations of the children of `node` (its border box at `bounds`) that take
/// part in its BFC, each before those of its own children.
fn hoist(surface: &mut Surface, node: &Node, bounds: Bounds, tags: &mut Tags, marking: bool) {
    let mut children: Vec<&Node> = node
        .children
        .iter()
        .filter(|child| super::float::takes_part(child, node.style.display))
        .collect();

    children.sort_by_key(|child| child.paint_index);
    for child in children {
        let bounds = Bounds {
            x: bounds.x + child.frame.left,
            y: bounds.y + child.frame.top,
            width: child.frame.width,
            height: child.frame.height,
        };

        paint_decorations(surface, child, bounds, tags, marking);
        hoist(surface, child, bounds, tags, marking);
    }
}

/// CSS 2 Appendix E, step 4. Row groups, rows and cells are layers of
/// the same table. Nested tables start their own painting pass.
pub(super) fn table_part(parent: &Node, child: &Node) -> bool {
    matches!(parent.role, Some(Role::Table | Role::TableHead | Role::TableBody | Role::Row))
        && matches!(
            child.role,
            Some(Role::TableHead | Role::TableBody | Role::Row | Role::Cell | Role::HeaderCell)
        )
        && child.style.transform.is_empty()
        && paint_key(child).0 == 1
}

fn table_layer(
    surface: &mut Surface,
    node: &Node,
    bounds: Bounds,
    tags: &mut Tags,
    marking: bool,
    layer: u8,
) {
    for child in node.children.iter().filter(|c| table_part(node, c)) {
        let rect = Bounds {
            x: bounds.x + child.frame.left,
            y: bounds.y + child.frame.top,
            width: child.frame.width,
            height: child.frame.height,
        };
        let depth = match child.role {
            Some(Role::TableHead | Role::TableBody) => 0,
            Some(Role::Row) => 1,
            _ => 2,
        };
        if depth == layer {
            paint_decorations(surface, child, rect, tags, marking);
        } else if depth < layer {
            table_layer(surface, child, rect, tags, marking, layer);
        }
    }
}

/// Paints `node` and its children. With `decorated` set, its shadows, background and borders
/// were painted already, ahead of the floats of its BFC ([`hoist`]), and are left out here.
fn paint_node(
    surface: &mut Surface,
    node: &Node,
    parent_x: f32,
    parent_y: f32,
    tags: &mut Tags,
    marking: bool,
    decorated: bool,
) {
    let bounds = Bounds {
        x: parent_x + node.frame.left,
        y: parent_y + node.frame.top,
        width: node.frame.width,
        height: node.frame.height,
    };

    if marking && let Some(kind) = artifact_kind(node, tags, bounds) {
        // Everything the node paints is one artifact, outside the structure.
        surface.start_tagged(ContentTag::Artifact(Artifact::with_kind(kind)));
        paint_node(surface, node, parent_x, parent_y, tags, false, decorated);
        surface.end_tagged();

        return;
    }

    tags.heading(node, bounds.y);

    // Both portions of a fixed box crossing the page boundary are selectable.
    // Only the ink inside each page's content box should be visible.
    let fragment_clip = if node.style.chromium_pagination
        && node.is_fixed()
        && node.style.absolute
        && matches!(node.style.inset[TOP], Some(Length::Points(offset)) if offset < 0.0)
        && (bounds.y < tags.content_top || bounds.y + bounds.height > tags.content_bottom)
    {
        let (left, right) = tags.content_edges;
        let (top, bottom) = (tags.content_top, tags.content_bottom);
        polygon(&[(left, top), (right, top), (right, bottom), (left, bottom)])
    } else {
        None
    };
    if let Some(clip) = &fragment_clip {
        surface.push_clip_path(clip, &FillRule::NonZero);
    }

    let transform = transform_matrix(&node.style, bounds);

    if let Some(transform) = &transform {
        surface.push_transform(transform);
    }

    if !decorated {
        paint_decorations(surface, node, bounds, tags, marking);
    }

    match node.kind {
        Kind::Text => paint_text(surface, node, bounds, tags, marking),
        Kind::Image | Kind::Barcode => {
            let marked = marking.then(|| surface.start_tagged(ContentTag::Other));

            let image_link = node.image_link.as_deref().filter(|_| marking || tags.links_enabled);
            let figure = if node.kind == Kind::Image {
                paint_image(surface, node, bounds, (tags.ua2 && marking) || image_link.is_some())
            } else {
                paint_barcode(surface, node, bounds);
                None
            };

            let link = figure.zip(image_link);
            if let Some(identifier) = marked {
                surface.end_tagged();
                if let Some((rect, link)) = link {
                    let content = tags.content.entry(node.id).or_default();
                    let slot = content.len();
                    content.push(group(Tag::Link, vec![identifier.into()]).into());
                    tags.links.push(Link {
                        rect,
                        target: LinkTarget::Href(Rc::clone(&link.href)),
                        marked: Some((node.id, slot, link.label.clone())),
                    });
                } else {
                    tags.add(node.id, identifier);
                }
                if tags.ua2
                    && let Some(rect) = figure
                {
                    tags.figures
                        .entry(node.id)
                        .and_modify(|bounds| *bounds = None)
                        .or_insert(Some(BBox::new(tags.page_index, rect)));
                }
            } else if let Some((rect, link)) = link {
                tags.links.push(Link {
                    rect,
                    target: LinkTarget::Href(link.href.clone()),
                    marked: None,
                });
            }
        }
        Kind::Page | Kind::View => {
            if let Some(rule) = node.columns.as_deref().and_then(|columns| columns.rule) {
                paint_column_rules(surface, node, rule, bounds, marking);
            }

            let mut children: Vec<&Node> = node.children.iter().collect();

            // Children are painted in the order they were written, whatever order layout used,
            // and in CSS's order of layers: boxes with a negative z-index under the flow, then
            // the flow, then positioned boxes, then those with a positive z-index.
            children.sort_by_key(|child| paint_key(child));

            // A shrunk page draws its content smaller about the corner of its content box, and
            // its margin boxes at their own size.
            let content = if node.kind == Kind::Page { tags.page_content.take() } else { None };
            // In a BFC that holds a float, the backgrounds and borders of the blocks and texts
            // taking part in it are painted first, under the floats, as CSS 2 Appendix E paints
            // them (step 4 before step 5): by the node that starts the BFC, after the layer
            // below the flow. Their text and images keep their place.
            let table = node.role == Some(Role::Table);
            let table_decorated = decorated
                && matches!(
                    node.role,
                    Some(
                        Role::TableHead
                            | Role::TableBody
                            | Role::Row
                            | Role::Cell
                            | Role::HeaderCell
                    )
                );
            if table {
                for layer in 0..=2 {
                    table_layer(surface, node, bounds, tags, marking, layer);
                }
            }
            let hoisting = node.holds_float && (!decorated || table_decorated);
            let carried = (decorated && !table_decorated) || node.holds_float;
            let mut hoisted = !hoisting;
            let old_middle = tags.middle_baseline.take();
            if node.style.chromium_pagination && node.style.pixel_metrics {
                tags.middle_baseline = children.iter().find_map(|child| {
                    let half = child.inline_middle?;
                    if !child.clips_rows() && child.field.is_none() {
                        return None;
                    }
                    // Even a single row can establish the baseline when the
                    // control fills the line and exceeds the parent strut.
                    let strut = node
                        .style
                        .line_height
                        .and_then(|h| h.points(node.style.font_size.unwrap_or(10.)))
                        .unwrap_or(0.);
                    if child.frame.height < node.frame.height || child.frame.height <= strut {
                        return None;
                    }
                    let offset = child.frame.height * 0.5 + half;
                    let reference = bounds.y + child.frame.top + offset;
                    // The browser monospace face lacks a declared x-height.
                    // Its painted x occupies a whole number of CSS pixels.
                    let fonts = fonts();
                    let family = node.style.font_family.map(|family| fonts.family_name(family));
                    let painted = if family == Some("DejaVu Sans Mono") {
                        child.frame.height * 0.5 + (half / 0.375).ceil() * 0.375
                    } else {
                        offset
                    };
                    Some((reference, bounds.y + child.frame.top, painted))
                });
            }
            for child in children {
                if !hoisted && paint_key(child).0 > 0 {
                    hoist_all(surface, node, bounds, content.as_ref(), tags, marking);
                    hoisted = true;
                }
                let scaled = content.as_ref().filter(|_| !child.page_margin);
                if let Some(content) = scaled {
                    surface.push_transform(content);
                }
                let decorated = ((table || table_decorated) && table_part(node, child))
                    || (carried && super::float::takes_part(child, node.style.display));
                paint_node(surface, child, bounds.x, bounds.y, tags, marking, decorated);
                if scaled.is_some() {
                    surface.pop();
                }
            }
            tags.middle_baseline = old_middle;
            if !hoisted {
                hoist_all(surface, node, bounds, content.as_ref(), tags, marking);
            }
        }
    }

    if node.resize_grip {
        paint_grip(surface, node, bounds, marking);
    }
    if transform.is_some() {
        surface.pop();
    }
    if fragment_clip.is_some() {
        surface.pop();
    }
}

/// The tag groups a node contributes to its parent's: its own group, or, for a view without a
/// role, its children's groups in its place.
fn tag_nodes(id: u32, structure: &[Option<Structure>], tags: &mut Tags) -> Vec<TagNode> {
    let Some(Some(entry)) = structure.get(id as usize) else { return Vec::new() };

    if entry.role == Some(Role::Artifact) {
        return Vec::new();
    }
    if entry.field {
        return vec![TagGroup::new(super::fields::form_tag(id)).into()];
    }

    let mut children = tags.content.remove(&id).unwrap_or_default();

    for child in &entry.children {
        children.extend(tag_nodes(*child, structure, tags));
    }

    if children.is_empty() && entry.table_cell.is_none() {
        return Vec::new();
    }

    let alt = || {
        entry.alt.clone().or_else(|| match entry.kind {
            Kind::Image => Some(String::new()),
            Kind::Barcode => Some("Barcode".to_owned()),
            _ => None,
        })
    };
    let mut kind: TagKind = match (entry.role, entry.kind) {
        (Some(Role::Heading(level)), _) => {
            let title = tags.headings.get(&id).map(|heading| {
                if tags.ua2 { super::ua2::heading_token(id) } else { heading.1.clone() }
            });

            Tag::Hn(NonZeroU16::new(u16::from(level.max(1))).unwrap_or(NonZeroU16::MIN), title)
                .into()
        }
        (Some(Role::Figure), _) | (None, Kind::Image | Kind::Barcode) => {
            Tag::Figure(alt()).with_bbox(tags.figures.remove(&id).flatten()).into()
        }
        (Some(Role::Paragraph), _) | (None, Kind::Text) => Tag::P.into(),
        (Some(Role::List), _) => Tag::L(ListNumbering::None).into(),
        (Some(Role::ListItem), _) => Tag::LI.into(),
        (Some(Role::Label), _) => Tag::Lbl.into(),
        (Some(Role::ListBody), _) => Tag::LBody.into(),
        (Some(Role::Table), _) => Tag::Table.into(),
        (Some(Role::TableHead), _) => Tag::THead.into(),
        (Some(Role::TableBody), _) => Tag::TBody.into(),
        (Some(Role::Row), _) => Tag::TR.into(),
        (Some(Role::HeaderCell), _) => {
            let mut tag = Tag::TH(entry.header_scope.unwrap_or(TableHeaderScope::Column))
                .with_col_span(entry.column_span);
            if let Some(cell) = &entry.table_cell {
                tag = tag.with_row_span(cell.row_span).with_headers(cell.references());
                if cell.name.is_some() {
                    tag = tag.with_id(Some(super::table_tags::tag_id(id)));
                }
            }
            tag.into()
        }
        (Some(Role::Cell), _) => {
            let mut tag = Tag::TD.with_col_span(entry.column_span);
            if let Some(cell) = &entry.table_cell {
                tag = tag.with_row_span(cell.row_span).with_headers(cell.references());
            }
            tag.into()
        }
        (Some(Role::Caption), _) if tags.ua2 => {
            Tag::Caption.with_id(Some(super::ua2::caption_tag_id(id))).into()
        }
        (Some(Role::Caption), _) => Tag::Caption.into(),
        (Some(Role::Section), _) => Tag::Section.into(),
        (Some(Role::Quote), _) => Tag::BlockQuote.into(),
        (Some(Role::Note | Role::Endnote), _) => Tag::Note
            .with_id(Some(
                FootnoteTarget { id, citation: false, endnote: entry.role == Some(Role::Endnote) }
                    .tag_id(),
            ))
            .into(),
        (None, _) if entry.lang.is_some() => Tag::Div.into(),
        (None, _) | (Some(Role::Artifact), _) => return children,
    };
    kind.as_any_mut().set_lang(entry.lang.clone());

    vec![group(kind, children).into()]
}

/// A tag group whose children follow the list rules of `list_structure`.
fn group(tag: impl Into<TagKind>, children: Vec<TagNode>) -> TagGroup {
    let tag = tag.into();
    let children = list_structure(Some(&tag), children);

    TagGroup::with_children(tag, children)
}

/// The children of a group of the given kind (None for the document), arranged as PDF/UA-1's list
/// rules require: an LI holds only Lbl and LBody (veraPDF 7.2-20), an L only L, LI and Caption
/// (7.2-19), and LI, Lbl and LBody sit in a list (7.2-17, 7.2-18). Each run of children that
/// breaks a rule is wrapped in an LBody, an LI or an L, whose own children follow the rules.
fn list_structure(parent: Option<&TagKind>, children: Vec<TagNode>) -> Vec<TagNode> {
    fn kind(node: &TagNode) -> Option<&TagKind> {
        match node {
            TagNode::Group(group) => Some(&group.tag),
            TagNode::Leaf(_) => None,
        }
    }

    match parent {
        Some(TagKind::LI(_)) => wrap_runs(
            children,
            |node| !matches!(kind(node), Some(TagKind::Lbl(_) | TagKind::LBody(_))),
            |run| group(Tag::LBody, run),
        ),
        Some(TagKind::L(_)) => wrap_runs(
            children,
            |node| {
                !matches!(kind(node), Some(TagKind::L(_) | TagKind::LI(_) | TagKind::Caption(_)))
            },
            |run| group(Tag::LI, run),
        ),
        _ => wrap_runs(
            children,
            |node| matches!(kind(node), Some(TagKind::LI(_) | TagKind::Lbl(_) | TagKind::LBody(_))),
            |run| group(Tag::L(ListNumbering::None), run),
        ),
    }
}

/// The children with each run of consecutive ones that `misplaced` picks replaced by `wrap`'s
/// group.
fn wrap_runs(
    children: Vec<TagNode>,
    misplaced: impl Fn(&TagNode) -> bool,
    wrap: impl Fn(Vec<TagNode>) -> TagGroup,
) -> Vec<TagNode> {
    let mut result = Vec::new();
    let mut run = Vec::new();

    for child in children {
        if misplaced(&child) {
            run.push(child);
            continue;
        }

        if !run.is_empty() {
            result.push(wrap(std::mem::take(&mut run)).into());
        }

        result.push(child);
    }

    if !run.is_empty() {
        result.push(wrap(run).into());
    }

    result
}

/// Bookmarks from the headings, nested by level, in the order they appear.
#[cfg_attr(target_family = "wasm", inline(never))]
fn outline(headings: &HashMap<u32, Heading>, ua2: bool) -> Outline {
    let mut ordered: Vec<_> = headings.iter().collect();

    ordered.sort_by(|(a_id, a), (b_id, b)| {
        a.2.cmp(&b.2)
            .then(a.3.total_cmp(&b.3))
            .then_with(|| if ua2 { a_id.cmp(b_id) } else { std::cmp::Ordering::Equal })
    });

    // The open bookmarks with their levels; a heading closes those at its level or deeper.
    let mut open: Vec<(u8, OutlineNode)> = Vec::new();
    let mut outline = Outline::new();
    let close = |open: &mut Vec<(u8, OutlineNode)>, outline: &mut Outline| {
        if let Some((_, node)) = open.pop() {
            match open.last_mut() {
                Some((_, parent)) => parent.push_child(node),
                None => outline.push_child(node),
            }
        }
    };

    for (&id, (level, text, page, top)) in ordered {
        while open.last().is_some_and(|(open_level, _)| open_level >= level) {
            close(&mut open, &mut outline);
        }

        let destination = XyzDestination::new(*page, Point::from_xy(0.0, *top));

        let title = if ua2 { super::ua2::heading_token(id) } else { text.clone() };
        open.push((*level, OutlineNode::new(title, destination)));
    }

    while !open.is_empty() {
        close(&mut open, &mut outline);
    }

    outline
}

/// What the PDF says about the document as a whole.
pub struct Info {
    pub title: Option<String>,
    pub author: Option<String>,
    pub lang: Option<String>,
    pub created: Option<time::OffsetDateTime>,
    pub conformance: Conformance,
    pub(super) attachments: Vec<krilla::embed::EmbeddedFile>,
    pub(super) factur_x: Option<super::factur_x::Profile>,
    pub(super) has_fields: bool,
}

fn configuration(conformance: Conformance) -> Result<Configuration, String> {
    let mut builder = ConfigurationBuilder::new();

    if let Some(archival) = conformance.archival {
        builder = builder.with_archival_validator(archival);
    }

    if conformance.accessible && !(conformance.ua2 && conformance.archival.is_some()) {
        builder = builder.with_accessibility_validator(Accessibility::UA1);
    }

    builder.finish().map_err(|_| "These conformance levels cannot be combined".to_string())
}

/// Why krilla refused to write a document to the standards it asked for, in the caller's terms.
fn refusal(error: KrillaError) -> String {
    let problems = match error {
        KrillaError::Validation(problems) => problems,
        // The image header was read when the layout was built; its pixel data only when the PDF
        // is written.
        KrillaError::Image(..) => {
            return "An embedded image is damaged and its pixels cannot be decoded: export it \
                    again as PNG or JPEG"
                .to_string();
        }
        _ => return "The PDF could not be written".to_string(),
    };
    let mut reasons: Vec<String> = problems
        .iter()
        .map(|(problem, _)| {
            let name = format!("{problem:?}");
            let name = name.split(['(', ' ', '{']).next().unwrap_or_default().to_owned();

            match name.as_str() {
                "MissingDocumentTitle" | "NoDocumentTitle" => {
                    "a title (the document's title property)".to_owned()
                }
                "NoDocumentLanguage" | "MissingDocumentLanguage" => {
                    "a language (the document's lang property)".to_owned()
                }
                "MissingAltText" => "alternative text for every image and figure (alt)".to_owned(),
                "ContainsNotDefGlyph" | "NoCodepointMapping" | "InvalidCodepointMapping" => {
                    "a glyph for every character (see missing_glyph in the layout report)"
                        .to_owned()
                }
                other => other.to_owned(),
            }
        })
        .collect();

    reasons.sort();
    reasons.dedup();

    format!("The document does not meet its conformance level: it needs {}", reasons.join(", "))
}

pub fn write(
    info: Info,
    structure: &[Option<Structure>],
    pages: &[LaidPage],
) -> Result<Vec<u8>, String> {
    let tagged = info.conformance.accessible;
    let settings = SerializeSettings {
        configuration: configuration(info.conformance)?,
        enable_tagging: tagged,
        ..SerializeSettings::default()
    };
    let mut document = PdfDocument::new_with(settings);
    for file in info.attachments {
        document.embed_file(file).ok_or("Could not embed associated file")?;
    }
    let mut tags = Tags {
        content: HashMap::new(),
        seen: HashSet::new(),
        headings: HashMap::new(),
        figures: HashMap::new(),
        page_index: 0,
        page_height: 0.0,
        links_enabled: !tagged,
        ua2: info.conformance.ua2,
        links: Vec::new(),
        tagged_footnote_calls: HashSet::new(),
        footnote_positions: footnote_positions(pages),
        page_content: None,
        content_top: 0.0,
        middle_baseline: None,
        content_edges: (0., 0.),
        print_edges: (0., 0.),
        cuts: false,
        content_bottom: 0.,
        glyphs: Vec::new(),
        shadows: ShadowCache::default(),
        refusal: None,
    };
    let destinations = anchors(pages);
    let by_name: HashMap<_, _> =
        destinations.iter().map(|anchor| (anchor.name.as_ref(), anchor)).collect();

    let mut tagged_annotations = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        let (width, height) = page.media_size();
        let settings = PageSettings::from_wh(width, height).ok_or("Invalid page size")?;
        let mut pdf_page = document.start_page_with(settings);
        let mut surface = pdf_page.surface();

        tags.page_index = index;
        tags.page_height = page.height;
        tags.content_top = page.content_origin().1;
        tags.content_edges = page.content_edges();
        tags.print_edges = page.print_edges();
        tags.cuts = page.cuts;
        let bottom = page.height - page.node.frame.padding[BOTTOM] - page.node.frame.border[BOTTOM];
        tags.content_bottom = tags.content_top + (bottom - tags.content_top) / page.scale;
        tags.page_content =
            page.content_matrix().map(|[a, b, c, d, e, f]| Transform::from_row(a, b, c, d, e, f));
        paint_node(&mut surface, &page.node, 0.0, 0.0, &mut tags, tagged, false);
        surface.finish();
        if let Some(refusal) = tags.refusal.take() {
            return Err(refusal);
        }
        for (annotation, link) in tags.links.drain(..).enumerate() {
            let mut structure_target = None;
            let target = match &link.target {
                LinkTarget::Href(href) => {
                    if let Some(name) = href.strip_prefix('#') {
                        let Some(anchor) = by_name.get(name) else {
                            if tags.ua2 {
                                return Err(format!(
                                    "PDF/UA-2 link has no rendered destination: {name}"
                                ));
                            }
                            continue;
                        };
                        structure_target =
                            Some(super::ua2::StructureTarget::Heading(anchor.node_id));
                        let destination = XyzDestination::new(
                            anchor.page,
                            Point::from_xy(anchor.left, anchor.top),
                        );
                        Target::Destination(destination.into())
                    } else {
                        Target::Action(LinkAction::new(href.to_string()).into())
                    }
                }
                LinkTarget::Footnote(note) => {
                    let Some(&(page, x, y)) = tags.footnote_positions.get(note) else { continue };
                    structure_target = Some(super::ua2::StructureTarget::Footnote(*note));
                    Target::Destination(XyzDestination::new(page, Point::from_xy(x, y)).into())
                }
            };
            let link_annotation = LinkAnnotation::new(link.rect, target);
            if let Some((node, slot, mut label)) = link.marked {
                if label.is_empty()
                    && let LinkTarget::Href(href) = &link.target
                {
                    label = href.to_string();
                }
                let identifier = pdf_page
                    .add_tagged_annotation(Annotation::new_link(link_annotation, Some(label)));
                let Some(TagNode::Group(link)) =
                    tags.content.get_mut(&node).and_then(|groups| groups.get_mut(slot))
                else {
                    return Err("Could not associate a PDF/UA annotation with its content".into());
                };
                link.push(identifier);
                tagged_annotations.push(super::ua2::LinkAnnotation {
                    page: index,
                    index: annotation,
                    target: structure_target,
                });
            } else {
                pdf_page.add_annotation(link_annotation.into());
            }
        }
        pdf_page.finish();
    }

    if !tags.headings.is_empty() {
        document.set_outline(outline(&tags.headings, tags.ua2));
    }

    // Every named node is a named destination, so a PDF reader finds where it was placed.
    if !tags.ua2 {
        for anchor in &destinations {
            let destination =
                XyzDestination::new(anchor.page, Point::from_xy(anchor.left, anchor.top));
            let named = NamedDestination::new(anchor.name.to_string(), destination);
            document.register_named_destination(named).ok_or("Two nodes have the same id")?;
        }
    }

    if tagged {
        let mut tree = TagTree::new().with_lang(info.lang.clone());
        let mut roots: Vec<u32> = pages.iter().map(|page| page.node.id).collect();

        roots.dedup();

        let mut nodes = Vec::new();

        for root in roots {
            nodes.extend(tag_nodes(root, structure, &mut tags));
        }

        for node in list_structure(None, nodes) {
            tree.push(node);
        }

        document.set_tag_tree(tree);
    }

    let mut metadata = Metadata::new().producer(format!("Pressjet {}", env!("CARGO_PKG_VERSION")));

    if let Some(title) = info.title {
        metadata = metadata.title(title);
    }

    if let Some(author) = info.author {
        metadata = metadata.authors(vec![author]);
    }

    if let Some(lang) = info.lang {
        metadata = metadata.language(lang);
    }

    if let Some(moment) = info.created {
        metadata = metadata.creation_date(super::attachments::pdf_date(moment));
    }

    document.set_metadata(metadata);
    let bytes = document.finish().map_err(refusal)?;
    if let Some(profile) = info.factur_x
        && !tags.ua2
    {
        return super::factur_x::finish(&bytes, profile);
    }
    if !tags.ua2 && !info.has_fields {
        return Ok(bytes);
    }

    // Each post-processing feature can share this parsed object graph and final serialization.
    let mut pdf = crate::merge::load(&bytes)?;
    if tags.ua2 {
        let headings =
            tags.headings.into_iter().map(|(id, (_, title, _, _))| (id, title)).collect();
        super::ua2::finish(&mut pdf, &headings, &destinations, &tagged_annotations)?;
    }
    if info.has_fields {
        super::fields::add_widgets(&mut pdf, pages, tagged)?;
    }
    let mut result = Vec::new();
    pdf.save_to(&mut result).map_err(|_| "Could not save the PDF structure")?;
    Ok(result)
}
