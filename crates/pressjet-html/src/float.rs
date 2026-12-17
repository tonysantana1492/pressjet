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

use serde_json::Value;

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

/// The most floats the engine holds in one block formatting context; it refuses a document with
/// more.
pub const MAXIMUM_FLOATS: usize = 1000;

/// Keeps every block formatting context of the compiled pages (`pages`, the document's
/// children) within [`MAXIMUM_FLOATS`]: past it, a box's `float` is taken away and the box stays
/// in the flow, as the compiler keeps a grid the native grid cannot hold. Returns how many
/// boxes it took the key from.
///
/// The contexts are the engine's, read from the native document: a page starts one, and so does
/// every node but a view with `display: "block"` that neither floats nor is absolutely
/// positioned in a block-flow parent (`float.rs` in the engine). A float counts where its parent
/// is block flow.
pub fn limit(pages: &mut [Value]) -> usize {
    let mut dropped = 0;
    for page in pages {
        visit(page, &mut 0, &mut dropped);
    }
    dropped
}

/// Counts the floats of `node`'s children into `count`, those of the context its content is in,
/// taking the key from those past the limit.
fn visit(node: &mut Value, count: &mut usize, dropped: &mut usize) {
    let block = matches!(style(node, "display"), Some("block" | "flow-root"));
    let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) else { return };

    for child in children.iter_mut().filter(|child| child.is_object()) {
        let absolute = style(child, "position") == Some("absolute");
        if block && !absolute && matches!(style(child, "float"), Some("left" | "right")) {
            if *count < MAXIMUM_FLOATS {
                *count += 1;
            } else if let Some(style) =
                child.pointer_mut("/properties/style").and_then(Value::as_object_mut)
            {
                style.shift_remove("float");
                *dropped += 1;
            }
        }
        let kind = child.get("type").and_then(Value::as_str);
        let takes_part = block
            && !matches!(kind, Some("page" | "text" | "image" | "svg" | "barcode"))
            && style(child, "display") == Some("block")
            && style(child, "float").is_none_or(|side| side == "none")
            && !absolute;
        if takes_part {
            visit(child, count, dropped);
        } else {
            visit(child, &mut 0, dropped);
        }
    }
}

/// The string value of a node's style key.
fn style<'a>(node: &'a Value, key: &str) -> Option<&'a str> {
    node.get("properties")?.get("style")?.get(key)?.as_str()
}
