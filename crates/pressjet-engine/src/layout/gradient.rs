//! CSS linear and radial gradients: a closed parser and their krilla paints.
//!
//! The grammar is a bounded subset of CSS Images: `linear-gradient` with an angle in `deg`,
//! `to <side>` or `to <corner>`, and `radial-gradient` with a `circle` or `ellipse` of the
//! farthest-corner size at a position in percentages or keywords. Stops are CSS colors with an
//! optional offset in percent. Anything else is refused with a reason.

use krilla::color::rgb;
use krilla::geom::Transform;
use krilla::num::NormalizedF32;
use krilla::paint::{self, LinearGradient, Paint, RadialGradient, SpreadMethod};

use crate::layout::style::Color;

/// The most color stops a gradient may have.
pub const MAXIMUM_STOPS: usize = 16;

/// Why a value that is not one of the two gradients is refused.
const KIND: &str = "Use linear-gradient or radial-gradient";
/// Why a gradient's stops are refused.
const STOPS: &str =
    "A gradient has 2 to 16 color stops, each a CSS color with an optional offset from 0% to 100%";
/// Why a linear gradient's direction is refused.
const DIRECTION: &str = "A linear gradient's direction is an angle in deg, to a side or to a corner, such as to bottom right";
/// Why a radial gradient's shape is refused.
const SHAPE: &str = "A radial gradient is a circle or an ellipse at a position from 0% to 100% or keywords, such as circle at 25% 75%";
/// Every refusal of a gradient, as `check` maps them to their fix.
#[cfg(test)]
pub(super) const REFUSALS: [&str; 4] = [KIND, STOPS, DIRECTION, SHAPE];

/// The corner a `to <corner>` gradient runs to. Its angle depends on the box's proportions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    TopRight,
    BottomRight,
    BottomLeft,
    TopLeft,
}

impl Corner {
    /// The angle in a square box, in CSS degrees.
    fn square_angle(self) -> f32 {
        match self {
            Corner::TopRight => 45.0,
            Corner::BottomRight => 135.0,
            Corner::BottomLeft => 225.0,
            Corner::TopLeft => 315.0,
        }
    }

    /// The angle in a box of this size, by CSS's "magic corners": the middle of the gradient
    /// line runs through the two other corners, which makes it `atan2(height, width)` from the
    /// vertical for the top right corner.
    pub fn angle(self, width: f32, height: f32) -> f32 {
        if width <= 0.0 || height <= 0.0 {
            return self.square_angle();
        }

        let slant = height.atan2(width).to_degrees();

        match self {
            Corner::TopRight => slant,
            Corner::BottomRight => 180.0 - slant,
            Corner::BottomLeft => 180.0 + slant,
            Corner::TopLeft => 360.0 - slant,
        }
    }
}

/// A color stop: the color at a fraction of the gradient's length.
#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    /// From 0.0 to 1.0, and never below the offset of the stop before it.
    pub offset: f32,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Gradient {
    /// `angle` is in CSS degrees from 0 to 360: 0 points up, 90 right and 180 down. A
    /// `to <corner>` gradient also names its `corner`, which sets the angle for each box; its
    /// `angle` is then the one it has in a square box.
    Linear { angle: f32, corner: Option<Corner>, stops: Vec<Stop> },
    /// `center` is a fraction of the box's width and height. The ending shape reaches the corner
    /// farthest from the center: a circle, or an ellipse with the proportions of the distances
    /// to the farthest sides.
    Radial { center: [f32; 2], circle: bool, stops: Vec<Stop> },
}

impl Gradient {
    pub fn parse(text: &str) -> Result<Gradient, &'static str> {
        let text = text.trim();
        let (name, body) = text.split_once('(').ok_or(KIND)?;
        let body = body.strip_suffix(')').ok_or(KIND)?;
        let linear = name.trim_end().eq_ignore_ascii_case("linear-gradient");

        if !linear && !name.trim_end().eq_ignore_ascii_case("radial-gradient") {
            return Err(KIND);
        }

        let arguments = arguments(body)?;
        let first = words(arguments[0]);

        if linear {
            let direction = match first.first() {
                Some(word) if word.eq_ignore_ascii_case("to") => Some(side_or_corner(&first[1..])?),
                Some(word) if first.len() == 1 && ends_with_ignoring_case(word, "deg") => {
                    Some((angle(word)?, None))
                }
                _ => None,
            };
            let stops = stops(&arguments[usize::from(direction.is_some())..])?;
            let (angle, corner) = direction.unwrap_or((180.0, None));

            Ok(Gradient::Linear { angle, corner, stops })
        } else {
            let shape = first.first().is_some_and(|word| {
                ["circle", "ellipse", "farthest-corner", "at"]
                    .iter()
                    .any(|keyword| word.eq_ignore_ascii_case(keyword))
            });
            let (center, circle) =
                if shape { shape_and_center(&first)? } else { ([0.5; 2], false) };
            let stops = stops(&arguments[usize::from(shape)..])?;

            Ok(Gradient::Radial { center, circle, stops })
        }
    }

    /// Start and end points for a linear gradient inside a box, as CSS computes them: the line
    /// runs through the center at the angle, long enough that the corners it points away from
    /// and towards take the first and last colors. A `to <corner>` gradient passes the angle
    /// [`Corner::angle`] gives for the box.
    pub fn line(angle: f32, width: f32, height: f32) -> ([f32; 2], [f32; 2]) {
        let (sin, cos) = sin_cos(angle);
        let half = (width * sin.abs() + height * cos.abs()) / 2.0;
        let (reach_x, reach_y) = (sin * half, -cos * half);
        let (middle_x, middle_y) = (width / 2.0, height / 2.0);

        ([middle_x - reach_x, middle_y - reach_y], [middle_x + reach_x, middle_y + reach_y])
    }

    /// The paint of the gradient over a box at (`x`, `y`) of the given size, in the user space
    /// the box is drawn in. The width and height are positive.
    pub(super) fn paint(&self, x: f32, y: f32, width: f32, height: f32) -> Paint {
        match self {
            Gradient::Linear { angle, corner, stops } => {
                let angle = corner.map_or(*angle, |corner| corner.angle(width, height));
                let (start, end) = Gradient::line(angle, width, height);

                LinearGradient {
                    x1: start[0],
                    y1: start[1],
                    x2: end[0],
                    y2: end[1],
                    transform: Transform::from_translate(x, y),
                    spread_method: SpreadMethod::Pad,
                    stops: krilla_stops(stops),
                    anti_alias: false,
                }
                .into()
            }
            Gradient::Radial { center, circle, stops } => {
                let (center_x, center_y) = (center[0] * width, center[1] * height);
                let far_x = center_x.max(width - center_x);
                let far_y = center_y.max(height - center_y);
                let (radius_x, radius_y) = if *circle {
                    let radius = far_x.hypot(far_y);

                    (radius, radius)
                } else {
                    (far_x * std::f32::consts::SQRT_2, far_y * std::f32::consts::SQRT_2)
                };

                // A circle about the origin, stretched to the ellipse and moved to the center.
                RadialGradient {
                    fx: 0.0,
                    fy: 0.0,
                    fr: 0.0,
                    cx: 0.0,
                    cy: 0.0,
                    cr: radius_x,
                    transform: Transform::from_row(
                        1.0,
                        0.0,
                        0.0,
                        radius_y / radius_x,
                        x + center_x,
                        y + center_y,
                    ),
                    spread_method: SpreadMethod::Pad,
                    stops: krilla_stops(stops),
                    anti_alias: false,
                }
                .into()
            }
        }
    }
}

/// Krilla's stops for a gradient's stops: RGB colors, with the color's alpha as the stop's
/// opacity.
///
/// A PDF blends a stop's color and its opacity apart, where CSS blends premultiplied colors, so
/// a fade to `transparent` (black with no alpha) would darken on the way. A stop with no alpha
/// therefore takes the color of the nearest visible stop on each side; when the two differ it
/// becomes two stops at its offset, one with each color, so both halves fade to their own color.
pub(super) fn krilla_stops(stops: &[Stop]) -> Vec<paint::Stop> {
    let visible = |stop: &&Stop| stop.color.alpha > 0.0;
    let mut converted = Vec::with_capacity(stops.len());

    for (index, stop) in stops.iter().enumerate() {
        if visible(&stop) {
            converted.push(krilla_stop(stop.offset, stop.color));

            continue;
        }

        let before = stops[..index].iter().rev().find(visible).map(|stop| stop.color);
        let after = stops[index + 1..].iter().find(visible).map(|stop| stop.color);
        let clear = |color: Color| Color { alpha: 0.0, ..color };

        match (before, after) {
            (Some(before), Some(after)) if !same_rgb(before, after) => {
                converted.push(krilla_stop(stop.offset, clear(before)));
                converted.push(krilla_stop(stop.offset, clear(after)));
            }
            (Some(color), _) | (None, Some(color)) => {
                converted.push(krilla_stop(stop.offset, clear(color)));
            }
            (None, None) => converted.push(krilla_stop(stop.offset, stop.color)),
        }
    }

    converted
}

fn same_rgb(one: Color, other: Color) -> bool {
    (one.red, one.green, one.blue) == (other.red, other.green, other.blue)
}

fn krilla_stop(offset: f32, color: Color) -> paint::Stop {
    paint::Stop {
        offset: NormalizedF32::new(offset.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ZERO),
        color: rgb::Color::new(color.red, color.green, color.blue).into(),
        opacity: NormalizedF32::new(color.alpha.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE),
    }
}

/// The sine and cosine of an angle in degrees, exact at the quarter turns.
fn sin_cos(degrees: f32) -> (f32, f32) {
    match degrees {
        0.0 => (0.0, 1.0),
        90.0 => (1.0, 0.0),
        180.0 => (0.0, -1.0),
        270.0 => (-1.0, 0.0),
        _ => degrees.to_radians().sin_cos(),
    }
}

/// The comma-separated arguments of a gradient, split outside parentheses: at least the two
/// stops, and no more than a direction or shape and [`MAXIMUM_STOPS`] stops.
fn arguments(body: &str) -> Result<Vec<&str>, &'static str> {
    let mut arguments = Vec::new();
    let mut depth = 0_u32;
    let mut start = 0;

    for (index, byte) in body.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => depth = depth.checked_sub(1).ok_or(STOPS)?,
            b',' if depth == 0 => {
                if arguments.len() == MAXIMUM_STOPS {
                    return Err(STOPS);
                }
                arguments.push(body[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }

    if depth != 0 {
        return Err(STOPS);
    }
    arguments.push(body[start..].trim());

    if arguments.len() < 2 || arguments.iter().any(|argument| argument.is_empty()) {
        return Err(STOPS);
    }

    Ok(arguments)
}

fn words(argument: &str) -> Vec<&str> {
    argument.split_ascii_whitespace().collect()
}

fn ends_with_ignoring_case(word: &str, suffix: &str) -> bool {
    word.len() >= suffix.len()
        && word.is_char_boundary(word.len() - suffix.len())
        && word[word.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// An angle such as `90deg`, as degrees from 0 to 360.
fn angle(word: &str) -> Result<f32, &'static str> {
    Ok(word[..word.len() - 3]
        .parse::<f32>()
        .ok()
        .filter(|degrees| degrees.is_finite())
        .ok_or(DIRECTION)?
        .rem_euclid(360.0))
}

/// The angle of `to <side>`, or the square-box angle and the corner of `to <corner>`, in either
/// order of its words.
fn side_or_corner(words: &[&str]) -> Result<(f32, Option<Corner>), &'static str> {
    let side = |word: &str| match word.to_ascii_lowercase().as_str() {
        "top" => Some((0, 1)),
        "right" => Some((1, 0)),
        "bottom" => Some((0, -1)),
        "left" => Some((-1, 0)),
        _ => None,
    };

    let (horizontal, vertical) = match words {
        [one] => side(one).ok_or(DIRECTION)?,
        [first, second] => {
            let (first, second) = (side(first).ok_or(DIRECTION)?, side(second).ok_or(DIRECTION)?);
            let horizontal = if first.0 != 0 { first.0 } else { second.0 };
            let vertical = if first.1 != 0 { first.1 } else { second.1 };

            if horizontal == 0 || vertical == 0 {
                return Err(DIRECTION);
            }

            (horizontal, vertical)
        }
        _ => return Err(DIRECTION),
    };

    let corner = match (horizontal, vertical) {
        (0, 1) => return Ok((0.0, None)),
        (1, 0) => return Ok((90.0, None)),
        (0, _) => return Ok((180.0, None)),
        (_, 0) => return Ok((270.0, None)),
        (1, 1) => Corner::TopRight,
        (1, _) => Corner::BottomRight,
        (_, -1) => Corner::BottomLeft,
        _ => Corner::TopLeft,
    };

    Ok((corner.square_angle(), Some(corner)))
}

/// A percentage from 0% to 100%, as a fraction.
fn percentage(word: &str) -> Option<f32> {
    word.strip_suffix('%')?
        .parse::<f32>()
        .ok()
        .filter(|percent| (0.0..=100.0).contains(percent))
        .map(|percent| percent / 100.0)
}

/// The center and whether the shape is a circle, from the first argument of a radial gradient:
/// `circle`, `ellipse` or `farthest-corner` in any order, then `at` and a position.
fn shape_and_center(words: &[&str]) -> Result<([f32; 2], bool), &'static str> {
    let at = words.iter().position(|word| word.eq_ignore_ascii_case("at"));
    let (shape, position) = match at {
        Some(index) => (&words[..index], &words[index + 1..]),
        None => (words, &[][..]),
    };
    let has =
        |keyword: &str| shape.iter().filter(|word| word.eq_ignore_ascii_case(keyword)).count();
    let (circle, ellipse, size) = (has("circle"), has("ellipse"), has("farthest-corner"));

    if circle + ellipse > 1 || size > 1 || circle + ellipse + size != shape.len() {
        return Err(SHAPE);
    }

    let center = match at {
        Some(_) => center(position).ok_or(SHAPE)?,
        None => [0.5; 2],
    };

    Ok((center, circle == 1))
}

/// A position of one or two values, each a percentage or a keyword, as fractions of the box.
fn center(words: &[&str]) -> Option<[f32; 2]> {
    let keyword = |word: &str| match word.to_ascii_lowercase().as_str() {
        "left" => Some((Some(0.0), None)),
        "right" => Some((Some(1.0), None)),
        "top" => Some((None, Some(0.0))),
        "bottom" => Some((None, Some(1.0))),
        "center" => Some((Some(0.5), Some(0.5))),
        _ => None,
    };

    match words {
        [one] => match keyword(one) {
            Some((horizontal, vertical)) => {
                Some([horizontal.unwrap_or(0.5), vertical.unwrap_or(0.5)])
            }
            None => Some([percentage(one)?, 0.5]),
        },
        [first, second] => match (keyword(first), keyword(second)) {
            // Two keywords in either order, such as `top left`.
            (Some(first), Some(second)) => {
                let (horizontal, vertical) = if first.0.is_some() && second.1.is_some() {
                    (first.0, second.1)
                } else {
                    (second.0, first.1)
                };

                Some([horizontal?, vertical?])
            }
            (Some((Some(horizontal), _)), None) => Some([horizontal, percentage(second)?]),
            (None, Some((_, Some(vertical)))) => Some([percentage(first)?, vertical]),
            (None, None) => Some([percentage(first)?, percentage(second)?]),
            _ => None,
        },
        _ => None,
    }
}

/// The stops of a gradient, with the offsets CSS gives the ones written without: the first at
/// 0%, the last at 100%, each never before the one ahead of it, and the rest spread evenly
/// between their neighbours.
fn stops(arguments: &[&str]) -> Result<Vec<Stop>, &'static str> {
    if !(2..=MAXIMUM_STOPS).contains(&arguments.len()) {
        return Err(STOPS);
    }

    let mut written = Vec::with_capacity(arguments.len());

    for argument in arguments {
        let (color, offset) =
            match argument.rsplit_once(|character: char| character.is_ascii_whitespace()) {
                Some((color, offset)) if offset.ends_with('%') => {
                    (color, Some(percentage(offset).ok_or(STOPS)?))
                }
                _ => (*argument, None),
            };

        written.push((Color::parse(color).ok_or(STOPS)?, offset));
    }

    let last = written.len() - 1;
    let mut offsets: Vec<Option<f32>> = written.iter().map(|(_, offset)| *offset).collect();

    offsets[0] = offsets[0].or(Some(0.0));
    offsets[last] = offsets[last].or(Some(1.0));

    let mut highest = 0.0_f32;

    for offset in offsets.iter_mut().flatten() {
        highest = highest.max(*offset);
        *offset = highest;
    }

    let mut before = 0;

    for index in 1..=last {
        if let Some(end) = offsets[index] {
            let start = offsets[before].unwrap_or(0.0);
            let steps = (index - before) as f32;

            for (step, missing) in offsets[before + 1..index].iter_mut().enumerate() {
                *missing = Some(start + (end - start) * (step + 1) as f32 / steps);
            }

            before = index;
        }
    }

    Ok(written
        .into_iter()
        .zip(offsets)
        .map(|((color, _), offset)| Stop { offset: offset.unwrap_or(1.0), color })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::{Color, Corner, Gradient, Stop, krilla_stops};

    #[test]
    fn parses_css_linear_and_radial_gradients() {
        let linear = Gradient::parse("linear-gradient(90deg, #0ea5e9 0%, #6366f1 100%)").unwrap();
        assert!(
            matches!(&linear, Gradient::Linear { angle, stops, .. } if *angle == 90.0 && stops.len() == 2)
        );
        assert!(matches!(
            Gradient::parse("linear-gradient(to bottom right, red, blue)").unwrap(),
            Gradient::Linear { .. }
        ));
        assert!(
            matches!(Gradient::parse("radial-gradient(circle at 25% 75%, #fff, #000)").unwrap(),
            Gradient::Radial { center, .. } if center == [0.25, 0.75])
        );
    }

    #[test]
    fn missing_offsets_are_spread_evenly_and_never_decrease() {
        let Gradient::Linear { stops, .. } =
            Gradient::parse("linear-gradient(red, lime, blue)").unwrap()
        else {
            panic!()
        };
        assert_eq!(stops.iter().map(|stop| stop.offset).collect::<Vec<_>>(), vec![0.0, 0.5, 1.0]);
        let Gradient::Linear { stops, .. } =
            Gradient::parse("linear-gradient(red 60%, blue 20%)").unwrap()
        else {
            panic!()
        };
        assert_eq!(stops[1].offset, 0.6);
    }

    #[test]
    fn refuses_what_it_does_not_paint() {
        assert_eq!(
            Gradient::parse("conic-gradient(red, blue)"),
            Err("Use linear-gradient or radial-gradient")
        );
        assert!(
            Gradient::parse(&format!("linear-gradient({})", vec!["red"; 17].join(","))).is_err()
        );
        assert!(Gradient::parse("linear-gradient(red)").is_err());
    }

    #[test]
    fn the_gradient_line_follows_css_corner_rules() {
        let (start, end) = Gradient::line(90.0, 200.0, 100.0);
        assert_eq!((start, end), ([0.0, 50.0], [200.0, 50.0]));
    }

    #[test]
    fn a_corner_direction_follows_the_proportions_of_the_box() {
        let Gradient::Linear { angle, corner: Some(corner), .. } =
            Gradient::parse("linear-gradient(to right top, red, blue)").unwrap()
        else {
            panic!()
        };
        assert_eq!((angle, corner), (45.0, Corner::TopRight));
        let (start, end) = Gradient::line(corner.angle(200.0, 100.0), 200.0, 100.0);
        let close = |point: [f32; 2], expected: [f32; 2]| {
            (point[0] - expected[0]).abs() < 1e-3 && (point[1] - expected[1]).abs() < 1e-3
        };

        // The middle of the line runs through the top left and bottom right corners.
        assert!(close(start, [60.0, 130.0]) && close(end, [140.0, -30.0]), "{start:?} {end:?}");
        assert_eq!(Gradient::line(180.0, 200.0, 100.0), ([100.0, 0.0], [100.0, 100.0]));
        assert_eq!(
            Gradient::parse("linear-gradient(red, blue)"),
            Gradient::parse("linear-gradient(to bottom, red 0%, blue 100%)")
        );
        assert_eq!(
            Gradient::parse("linear-gradient(-90deg, red, blue)"),
            Gradient::parse("linear-gradient(to left, red, blue)")
        );
    }

    #[test]
    fn radial_positions_take_keywords_in_either_order_and_the_shape_defaults_to_an_ellipse() {
        let center = |text: &str| match Gradient::parse(text) {
            Ok(Gradient::Radial { center, circle, .. }) => Some((center, circle)),
            _ => None,
        };

        assert_eq!(center("radial-gradient(red, blue)"), Some(([0.5, 0.5], false)));
        assert_eq!(center("radial-gradient(at top left, red, blue)"), Some(([0.0, 0.0], false)));
        assert_eq!(
            center("radial-gradient(circle at left top, red, blue)"),
            Some(([0.0, 0.0], true))
        );
        assert_eq!(
            center("radial-gradient(ellipse at right 20%, red, blue)"),
            Some(([1.0, 0.2], false))
        );
        assert_eq!(
            center("radial-gradient(circle farthest-corner at bottom, red, blue)"),
            Some(([0.5, 1.0], true))
        );
        for wrong in [
            "radial-gradient(circle 10px, red, blue)",
            "radial-gradient(closest-side, red, blue)",
            "radial-gradient(circle ellipse, red, blue)",
            "radial-gradient(at 120% 50%, red, blue)",
            "radial-gradient(at top 30%, red, blue)",
            "radial-gradient(at left right, red, blue)",
        ] {
            assert!(center(wrong).is_none(), "{wrong}");
        }
    }

    #[test]
    fn stops_are_colors_with_percentages_and_hard_edges_keep_their_place() {
        let Gradient::Linear { stops, .. } = Gradient::parse(
            "LINEAR-GRADIENT(to right, rgba(0, 0, 0, 0.5) 50%, hsl(120 100% 50%) 50%, red)",
        )
        .unwrap() else {
            panic!()
        };

        assert_eq!(stops.iter().map(|stop| stop.offset).collect::<Vec<_>>(), vec![0.5, 0.5, 1.0]);
        assert_eq!(stops[0].color.alpha, 128.0 / 255.0);
        assert_eq!((stops[1].color.green, stops[1].color.red), (255, 0));

        for wrong in [
            "linear-gradient(red 10px, blue)",
            "linear-gradient(red 120%, blue)",
            "linear-gradient(red 10% 20%, blue)",
            "linear-gradient(red, 50%, blue)",
            "linear-gradient(nocolor, blue)",
            "linear-gradient(1rad, red, blue)",
            "linear-gradient(to middle, red, blue)",
            "linear-gradient(to top bottom, red, blue)",
            "linear-gradient(red, blue",
            "linear-gradient(red, rgb(0, 0, 0)), blue)",
            "repeating-linear-gradient(red, blue)",
            "url(image.png)",
            "",
        ] {
            assert!(Gradient::parse(wrong).is_err(), "{wrong}");
        }
        assert!(
            Gradient::parse(&format!("linear-gradient({})", vec!["red"; 16].join(","))).is_ok()
        );
    }

    #[test]
    fn a_transparent_stop_fades_to_the_colors_beside_it() {
        let stop = |offset: f32, text: &str| Stop { offset, color: Color::parse(text).unwrap() };
        let colors = |stops: &[Stop]| {
            krilla_stops(stops)
                .into_iter()
                .map(|stop| (stop.offset.get(), stop.color, stop.opacity.get()))
                .collect::<Vec<_>>()
        };
        let rgb = |red, green, blue| krilla::color::rgb::Color::new(red, green, blue).into();

        assert_eq!(
            colors(&[stop(0.0, "red"), stop(1.0, "transparent")]),
            [(0.0, rgb(255, 0, 0), 1.0), (1.0, rgb(255, 0, 0), 0.0)]
        );
        assert_eq!(
            colors(&[
                stop(0.0, "red"),
                stop(0.5, "transparent"),
                stop(0.5, "transparent"),
                stop(1.0, "blue")
            ]),
            [
                (0.0, rgb(255, 0, 0), 1.0),
                (0.5, rgb(255, 0, 0), 0.0),
                (0.5, rgb(0, 0, 255), 0.0),
                (0.5, rgb(255, 0, 0), 0.0),
                (0.5, rgb(0, 0, 255), 0.0),
                (1.0, rgb(0, 0, 255), 1.0)
            ]
        );
        assert_eq!(
            colors(&[stop(0.0, "transparent"), stop(1.0, "rgba(0, 0, 0, 0)")]),
            [(0.0, rgb(0, 0, 0), 0.0), (1.0, rgb(0, 0, 0), 0.0)]
        );
    }
}
