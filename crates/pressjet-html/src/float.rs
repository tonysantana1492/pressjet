//! CSS floats (CSS 2 §9.5) compiled to the engine's native floats: `float: left | right` on a box
//! in block flow becomes the native `float` style, `clear` the native `clear`, and a box that
//! makes a block formatting context of its own (`display: flow-root`, an `overflow` other than
//! `visible` or `clip`) the native `display: "flow-root"`, which sits beside floats instead of
//! wrapping them and grows to hold its own.
//!
//! Only a document that floats something gets any of these keys: without a float `clear` and a
//! formatting context change nothing, and the compiled document stays as it was.
//!
//! What the compiler does not float, and reports as before: a float in a flex or grid container
//! (CSS does not float an item), in any other box the compiler does not lay out as block flow (a
//! table cell, a list item), and a float written after text in its paragraph. That last one
//! floats in a browser from the line it is in, which needs the paragraph split at that line; the
//! engine does not do that yet, so the box stays inline where it is. A float after images only
//! (a logo, then a floated title) is placed ahead of them, as if they shared its first line.

use std::collections::HashMap;

use crate::build::Computed;
use crate::css::Declared;

/// The side a box floats to: `left` or `right`, or `None` for a box that does not float. An
/// absolutely positioned or fixed box does not float (CSS 2 §9.7), and `float: footnote` is the
/// paged-media note, not a float.
pub fn side(style: &Computed) -> Option<&'static str> {
    if matches!(style.get("position"), Some("absolute" | "fixed"))
        || style.get("display") == Some("none")
    {
        return None;
    }
    match style.get("float")? {
        "left" => Some("left"),
        "right" => Some("right"),
        _ => None,
    }
}

/// The native `clear` of a box: the floats of which sides it goes below.
pub fn clear(style: &Computed) -> Option<&'static str> {
    match style.get("clear")? {
        "left" => Some("left"),
        "right" => Some("right"),
        "both" => Some("both"),
        _ => None,
    }
}

/// Whether a block makes a block formatting context of its own: `display: flow-root`, or an
/// `overflow` on either axis that makes it a scroll container (`hidden`, `auto`, `scroll`).
/// `overflow: clip` does not (CSS Overflow 3 §3.1).
pub fn makes_context(style: &Computed, declared: &HashMap<String, Declared>) -> bool {
    if style.get("display") == Some("flow-root") {
        return true;
    }
    // Each axis's value: the `overflow` shorthand's word for it, unless the longhand wins.
    let axis = |longhand: &str, word: usize| {
        let shorthand = declared.get("overflow").and_then(|value| {
            let mut words = value.value.split_whitespace();
            let first = words.next();
            let word = if word == 0 { first } else { words.next().or(first) };
            word.map(|word| (value.rank, word))
        });
        let longhand = declared.get(longhand).map(|value| (value.rank, value.value.as_str()));
        [shorthand, longhand].into_iter().flatten().max_by_key(|(rank, _)| *rank).map(|(_, v)| v)
    };
    [axis("overflow-x", 0), axis("overflow-y", 1)].into_iter().flatten().any(|value| {
        matches!(value.to_ascii_lowercase().as_str(), "hidden" | "auto" | "scroll" | "overlay")
    })
}

/// Whether any element of the document floats.
pub fn any(computed: &[Computed]) -> bool {
    computed.iter().any(|style| side(style).is_some())
}
