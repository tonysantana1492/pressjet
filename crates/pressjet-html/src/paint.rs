//! CSS gradients and box shadows, written as the native style takes them.
//!
//! The native style reads `backgroundImage` and `boxShadow` with closed parsers and refuses a
//! document that holds a value they do not take. So the compiler writes only values inside that
//! grammar: angles in degrees, stops at percentages, lengths in points, colors the same color
//! parser reads, and the same bounds. A value outside it is `None`, and the caller reports the
//! declaration as ignored.

use crate::css::{self, Length};

/// The most color stops of a native gradient.
const MAXIMUM_STOPS: usize = 16;
/// The longest native `backgroundImage`, in UTF-16 code units.
const MAXIMUM_IMAGE_TEXT: usize = 1024;
/// The most shadows of a native `boxShadow`.
const MAXIMUM_SHADOWS: usize = 4;
/// The largest native blur, in points.
const MAXIMUM_BLUR: f32 = 64.0;
/// The farthest a native shadow may be offset or spread, in points.
const MAXIMUM_OFFSET: f32 = 1_000.0;
/// The longest native `boxShadow`, in UTF-16 code units.
const MAXIMUM_SHADOW_TEXT: usize = 512;

/// Whether a part of a `background` shorthand is an image: a gradient, `url()` or another image
/// function, maybe followed by the comma that ends its layer.
pub fn is_image(part: &str) -> bool {
    let Some((name, _)) = part.split_once('(') else { return false };
    let name = name.trim().to_ascii_lowercase();

    name == "url"
        || name.ends_with("gradient")
        || name.ends_with("image-set")
        || matches!(name.as_str(), "image" | "cross-fade" | "element" | "paint")
}

/// Whether a part of a `background` shorthand is a gradient.
pub fn is_gradient(part: &str) -> bool {
    part.split_once('(')
        .is_some_and(|(name, _)| name.trim().to_ascii_lowercase().ends_with("gradient"))
}

/// The keywords of a background layer's repeat, attachment and boxes: none of them changes a
/// gradient that fills its box.
const REPEAT_KEYWORDS: [&str; 13] = [
    "repeat",
    "repeat-x",
    "repeat-y",
    "no-repeat",
    "space",
    "round",
    "scroll",
    "fixed",
    "local",
    "border-box",
    "padding-box",
    "content-box",
    "text",
];
/// The keywords of a background layer's position and size.
const PLACE_KEYWORDS: [&str; 8] =
    ["left", "right", "top", "bottom", "center", "auto", "cover", "contain"];

/// Whether a part of a `background` shorthand is a repeat, attachment or box keyword.
pub fn is_repeat_keyword(part: &str) -> bool {
    REPEAT_KEYWORDS.iter().any(|keyword| part.trim_end_matches(',').eq_ignore_ascii_case(keyword))
}

/// Whether a part of a `background` shorthand is a keyword of the layer, never its color.
pub fn is_layer_keyword(part: &str) -> bool {
    is_repeat_keyword(part)
        || PLACE_KEYWORDS
            .iter()
            .any(|keyword| part.trim_end_matches(',').eq_ignore_ascii_case(keyword))
}

/// Whether a `background-size` lets a gradient fill its box, as the native style paints it: a
/// gradient has no size of its own, so `auto`, `100%`, `cover` and `contain` all do.
pub fn fills_the_box(size: &str) -> bool {
    let words = css::tokens(size);
    let full = |word: &String| word.eq_ignore_ascii_case("auto") || word == "100%";

    match words.as_slice() {
        [one] => {
            full(one) || one.eq_ignore_ascii_case("cover") || one.eq_ignore_ascii_case("contain")
        }
        [width, height] => full(width) && full(height),
        _ => false,
    }
}

/// Whether a `background-position` leaves a gradient that fills its box where it is: keywords,
/// percentages and zero lengths do, in any of the one- to four-value forms; another length moves
/// it, and the native style cannot.
pub fn stays_in_place(position: &str) -> bool {
    let words = css::tokens(position);
    let still = |word: &String| {
        ["left", "right", "top", "bottom", "center"]
            .iter()
            .any(|keyword| word.eq_ignore_ascii_case(keyword))
            || word.strip_suffix('%').is_some_and(|number| number.parse::<f32>().is_ok())
            || css::length(word, 12.0, 12.0) == Some(Length::Points(0.0))
    };

    (1..=4).contains(&words.len()) && words.iter().all(still)
}

/// A `background-image` value as a native `backgroundImage`: one linear or radial gradient.
/// `color` is the element's color, which `currentcolor` names.
pub fn gradient(value: &str, color: &str) -> Option<String> {
    let value = value.trim();
    let (name, body) = value.split_once('(')?;
    let body = body.strip_suffix(')')?;
    let linear = name.eq_ignore_ascii_case("linear-gradient");

    if !linear && !name.eq_ignore_ascii_case("radial-gradient") {
        return None;
    }

    // Balanced, so a second image after the first one's `)` is refused here.
    let arguments = split(body, b',')?;
    let first = css::tokens(arguments[0]);
    let lead = if linear { direction(&first)? } else { shape(&first)? };
    let stops = &arguments[usize::from(lead.is_some())..];

    if !(2..=MAXIMUM_STOPS).contains(&stops.len()) {
        return None;
    }

    let mut written: Vec<String> = lead.into_iter().collect();

    for stop in stops {
        written.push(color_stop(stop, color)?);
    }

    let text = format!("{}({})", name.to_ascii_lowercase(), written.join(","));

    (text.encode_utf16().count() <= MAXIMUM_IMAGE_TEXT).then_some(text)
}

/// A `box-shadow` value as a native `boxShadow`: up to four outer shadows with their lengths in
/// points. A shadow without a color takes `color`, the element's color, as browsers draw it.
pub fn box_shadow(value: &str, font_size: f32, root_size: f32, color: &str) -> Option<String> {
    let shadows = split(value.trim(), b',')?;

    if shadows.len() > MAXIMUM_SHADOWS {
        return None;
    }

    let mut written = Vec::with_capacity(shadows.len());

    for shadow in shadows {
        let mut lengths: Vec<f32> = Vec::with_capacity(4);
        let mut last_length: Option<usize> = None;
        let mut paint: Option<&str> = None;
        let tokens = css::tokens(shadow);

        for (index, token) in tokens.iter().enumerate() {
            match css::length(token, font_size, root_size) {
                // The lengths stand together, before or after the color.
                Some(Length::Points(length)) => {
                    if lengths.len() == 4 || last_length.is_some_and(|last| last + 1 != index) {
                        return None;
                    }
                    lengths.push(round(length));
                    last_length = Some(index);
                }
                // At most one color; `inset` is none, so an inset shadow is refused.
                None if paint.is_none() && !is_numeric(token) => paint = Some(token),
                _ => return None,
            }
        }

        let [x, y, rest @ ..] = lengths.as_slice() else { return None };
        let blur = rest.first().copied().unwrap_or(0.0);
        let spread = rest.get(1).copied().unwrap_or(0.0);

        if !(0.0..=MAXIMUM_BLUR).contains(&blur)
            || [*x, *y, spread].iter().any(|length| length.abs() > MAXIMUM_OFFSET)
        {
            return None;
        }

        let paint = match paint {
            Some(paint) if !paint.eq_ignore_ascii_case("currentcolor") => {
                Some(is_color(paint).then_some(paint)?)
            }
            // A color the native style cannot read leaves the shadow its default black.
            _ => Some(color).filter(|color| is_color(color)),
        };
        let mut text: Vec<String> = lengths.iter().map(|length| points(*length)).collect();

        text.extend(paint.map(str::to_owned));
        written.push(text.join(" "));
    }

    let text = written.join(", ");

    (!written.is_empty() && text.encode_utf16().count() <= MAXIMUM_SHADOW_TEXT).then_some(text)
}

/// A length in points as the native style reads it: `0`, or a number and `pt`.
fn points(length: f32) -> String {
    if length == 0.0 { "0".to_owned() } else { format!("{length}pt") }
}

/// A length rounded to thousandths of a point, as the compiler writes every length.
fn round(length: f32) -> f32 {
    (length * 1000.0).round() / 1000.0
}

/// Whether a token starts as a number does, so it is a length (or nothing) and never a color.
fn is_numeric(token: &str) -> bool {
    token.starts_with(|character: char| {
        character.is_ascii_digit() || matches!(character, '.' | '-' | '+')
    })
}

/// Whether the native style reads `text` as a color: it uses the same parser.
pub fn is_color(text: &str) -> bool {
    csscolorparser::parse(text.trim()).is_ok()
}

/// `text` split at each `separator` outside parentheses, each piece trimmed; `None` when the
/// parentheses are unbalanced or a piece is empty.
fn split(text: &str, separator: u8) -> Option<Vec<&str>> {
    let mut pieces = Vec::new();
    let mut depth = 0_u32;
    let mut start = 0;

    for (index, byte) in text.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => depth = depth.checked_sub(1)?,
            _ if byte == separator && depth == 0 => {
                pieces.push(text[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }

    pieces.push(text[start..].trim());

    (depth == 0 && pieces.iter().all(|piece| !piece.is_empty())).then_some(pieces)
}

/// The direction of a linear gradient, from its first argument: `Some(None)` when that argument
/// is a stop, and `None` when it is a direction the native style does not take. An angle in
/// `deg`, `grad`, `rad` or `turn` is written in degrees; `to` a side or a corner as written.
fn direction(words: &[String]) -> Option<Option<String>> {
    let Some(first) = words.first() else { return Some(None) };

    if first.eq_ignore_ascii_case("to") {
        let side = |word: &String| match word.to_ascii_lowercase().as_str() {
            "top" | "bottom" => Some(false),
            "left" | "right" => Some(true),
            _ => None,
        };
        let sides: Option<Vec<bool>> = words[1..].iter().map(side).collect();

        return match sides?.as_slice() {
            [_] => Some(Some(words.join(" "))),
            [one, other] if one != other => Some(Some(words.join(" "))),
            _ => None,
        };
    }

    let [word] = words else { return Some(None) };
    let word = word.to_ascii_lowercase();
    let number = |unit: &str| word.strip_suffix(unit).map(str::parse::<f64>);
    // `grad` before `rad`, which it ends with.
    let degrees = if let Some(number) = number("deg") {
        number.ok()?
    } else if let Some(number) = number("grad") {
        number.ok()? * 0.9
    } else if let Some(number) = number("rad") {
        number.ok()?.to_degrees()
    } else if let Some(number) = number("turn") {
        number.ok()? * 360.0
    } else {
        return Some(None);
    };
    let degrees = (degrees.rem_euclid(360.0) * 1000.0).round() / 1000.0;
    let degrees = if degrees >= 360.0 { 0.0 } else { degrees };

    degrees.is_finite().then(|| Some(format!("{degrees}deg")))
}

/// The shape of a radial gradient, from its first argument: `Some(None)` when that argument is a
/// stop, and `None` when it is a shape the native style does not take: `circle`, `ellipse` and
/// `farthest-corner`, then `at` and one or two percentages or keywords, are written as they are.
fn shape(words: &[String]) -> Option<Option<String>> {
    let is_shape = |word: &String| {
        ["circle", "ellipse", "farthest-corner", "at"]
            .iter()
            .any(|keyword| word.eq_ignore_ascii_case(keyword))
    };

    if !words.first().is_some_and(is_shape) {
        return Some(None);
    }

    let at = words.iter().position(|word| word.eq_ignore_ascii_case("at"));
    let (kind, position) = match at {
        Some(index) => (&words[..index], &words[index + 1..]),
        None => (words, &[][..]),
    };
    let count =
        |keyword: &str| kind.iter().filter(|word| word.eq_ignore_ascii_case(keyword)).count();
    let (circle, ellipse, size) = (count("circle"), count("ellipse"), count("farthest-corner"));

    if circle + ellipse > 1 || size > 1 || circle + ellipse + size != kind.len() {
        return None;
    }
    if at.is_some() && !is_center(position) {
        return None;
    }

    Some(Some(words.join(" ")))
}

/// Whether a radial gradient's position is one the native style takes: one or two values, each
/// a percentage from 0% to 100% or a keyword, keywords on different axes.
fn is_center(words: &[String]) -> bool {
    // Whether a keyword sets the horizontal axis, the vertical one, or (center) either.
    let keyword = |word: &String| match word.to_ascii_lowercase().as_str() {
        "left" | "right" => Some((true, false)),
        "top" | "bottom" => Some((false, true)),
        "center" => Some((true, true)),
        _ => None,
    };
    let percent = |word: &String| percentage(word).is_some();

    match words {
        [one] => keyword(one).is_some() || percent(one),
        [first, second] => match (keyword(first), keyword(second)) {
            (Some(first), Some(second)) => (first.0 && second.1) || (second.0 && first.1),
            (Some((horizontal, _)), None) => horizontal && percent(second),
            (None, Some((_, vertical))) => vertical && percent(first),
            (None, None) => percent(first) && percent(second),
        },
        _ => false,
    }
}

/// A percentage from 0% to 100%.
fn percentage(word: &str) -> Option<f32> {
    word.strip_suffix('%')?.parse::<f32>().ok().filter(|percent| (0.0..=100.0).contains(percent))
}

/// A color stop: a color, maybe followed by an offset in percent (a bare `0` is `0%`).
/// `currentcolor` is written as the element's color.
fn color_stop(stop: &str, current: &str) -> Option<String> {
    let words = css::tokens(stop);
    let (paint, offset) = match words.as_slice() {
        [paint] => (paint, None),
        [paint, offset] if offset == "0" => (paint, Some("0%")),
        [paint, offset] => (paint, percentage(offset).map(|_| offset.as_str())),
        _ => return None,
    };

    if words.len() == 2 && offset.is_none() {
        return None;
    }

    let paint = if paint.eq_ignore_ascii_case("currentcolor") { current } else { paint };

    if !is_color(paint) {
        return None;
    }

    Some(match offset {
        Some(offset) => format!("{paint} {offset}"),
        None => paint.to_owned(),
    })
}
