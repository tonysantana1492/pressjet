//! Multi-column layout, as CSS Multi-column Layout Level 1 lays it out: the `columns` view
//! property, the `columnSpan: "all"` block property and the columns' geometry (§3).

use serde_json::Value;

use super::style::Border;

/// The most columns a view has, whether its `count` names them or its `width` fits them.
pub(super) const MAXIMUM_COLUMNS: usize = 32;

/// A view's `columns`, as the request states them: at least one of `count` and `width`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Columns {
    pub count: Option<u8>,
    /// The narrowest a column may be, in points.
    pub width: Option<f32>,
    /// The space between two columns, in points; one em of the view's font when not given.
    pub gap: Option<f32>,
    /// The line drawn in the middle of each gap between two columns that hold content.
    pub rule: Option<Border>,
    pub fill: Fill,
}

/// How the content is shared between the columns (CSS `column-fill`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Fill {
    /// Columns of as equal a height as the content allows.
    #[default]
    Balance,
    /// Each column filled before the next, as pages are.
    Auto,
}

const KEYS: &str = "columns has only count, width, gap, rule and fill";
/// The longest `rule` read, as the schema allows.
const MAXIMUM_RULE: usize = 160;

/// Reads a view's `columns`. A refusal gives its reason and where in `columns` it is.
pub(super) fn read(value: &Value) -> Result<Columns, (&'static str, &'static str)> {
    let fields = value.as_object().ok_or(("columns is an object with a count or a width", ""))?;

    if fields.keys().any(|key| !matches!(key.as_str(), "count" | "width" | "gap" | "rule" | "fill"))
    {
        return Err((KEYS, ""));
    }

    // Checked as the f32 it is kept as: a width too small for one is 0, and no width.
    let number = |key: &str, place: &'static str, valid: fn(f32) -> bool, reason: &'static str| {
        fields
            .get(key)
            .map(|value| {
                value
                    .as_f64()
                    .filter(|number| *number <= 100_000.0)
                    .map(|number| number as f32)
                    .filter(|number| valid(*number))
                    .ok_or((reason, place))
            })
            .transpose()
    };
    let count = fields
        .get("count")
        .map(|count| {
            count
                .as_u64()
                .filter(|count| (1..=MAXIMUM_COLUMNS as u64).contains(count))
                .map(|count| count as u8)
                .ok_or(("columns count is an integer from 1 to 32", "/count"))
        })
        .transpose()?;
    let width = number(
        "width",
        "/width",
        |width| width > 0.0,
        "columns width is a number of points above 0",
    )?;
    let gap = number("gap", "/gap", |gap| gap >= 0.0, "columns gap is a number of points from 0")?;
    let rule = fields
        .get("rule")
        .map(|rule| {
            rule.as_str().filter(|rule| rule.len() <= MAXIMUM_RULE).and_then(Border::parse).ok_or((
                "columns rule is a width, a style (solid, dashed, dotted or none) and a color",
                "/rule",
            ))
        })
        .transpose()?;
    let fill = match fields.get("fill").map(Value::as_str) {
        None | Some(Some("balance")) => Fill::Balance,
        Some(Some("auto")) => Fill::Auto,
        Some(_) => return Err(("columns fill is balance or auto", "/fill")),
    };

    if count.is_none() && width.is_none() {
        return Err(("columns needs a count or a width", ""));
    }

    Ok(Columns { count, width, gap, rule, fill })
}

/// The used number of columns, their width and the gap between them in a content box
/// `content_width` wide, as CSS Multi-column §3.4 finds them, with `em` the view's font size
/// for a gap the request does not give. Never more than [`MAXIMUM_COLUMNS`], and never a
/// column narrower than nothing.
#[cfg_attr(not(test), expect(dead_code, reason = "the columns are laid out by phase 4 task 2"))]
pub(super) fn used(columns: &Columns, content_width: f32, em: f32) -> (usize, f32, f32) {
    let gap = columns.gap.unwrap_or(em);
    let fitting = columns.width.map(|width| {
        let fitting = ((content_width + gap) / (width + gap)).floor();

        // A width so narrow that no number of columns holds it fills the cap.
        if fitting.is_finite() {
            fitting.clamp(1.0, MAXIMUM_COLUMNS as f32) as usize
        } else {
            MAXIMUM_COLUMNS
        }
    });
    let count = match (columns.count.map(usize::from), fitting) {
        (Some(count), Some(fitting)) => count.min(fitting),
        (Some(count), None) => count,
        (None, Some(fitting)) => fitting,
        (None, None) => 1,
    };
    let width = ((content_width - (count - 1) as f32 * gap) / count as f32).max(0.0);

    (count, width, gap)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{Columns, Fill, used};
    use crate::layout::tree::build;
    use crate::limits::Limits;

    const LIMITS: Limits = Limits {
        maximum_pages: 4,
        maximum_pixels: 1_000_000,
        maximum_nodes: 1_000,
        maximum_response_bytes: 1 << 24,
    };

    fn columns(count: Option<u8>, width: Option<f32>, gap: Option<f32>) -> Columns {
        Columns { count, width, gap, rule: None, fill: Fill::Balance }
    }

    fn document(view: Value) -> Value {
        let page = json!({ "type": "page", "properties": {}, "children": [view] });

        json!({ "type": "document", "properties": {}, "children": [page] })
    }

    fn view(properties: Value, children: Vec<Value>) -> Value {
        json!({ "type": "view", "properties": properties, "children": children })
    }

    fn refusal(properties: Value) -> String {
        build(Some(&document(view(properties, vec![]))), &LIMITS, None).err().expect("a refusal")
    }

    #[test]
    fn count_alone_divides_the_width() {
        assert_eq!(used(&columns(Some(3), None, Some(25.0)), 500.0, 12.0), (3, 150.0, 25.0));
    }

    #[test]
    fn width_alone_fits_as_many_as_it_can() {
        let columns = columns(None, Some(150.0), Some(25.0));

        assert_eq!(used(&columns, 500.0, 12.0), (3, 150.0, 25.0));
        assert_eq!(used(&columns, 300.0, 12.0), (1, 300.0, 25.0));
    }

    #[test]
    fn both_take_the_smaller_count() {
        let (count, width, gap) = used(&columns(Some(5), Some(150.0), Some(25.0)), 500.0, 12.0);

        assert_eq!((count, width, gap), (3, 150.0, 25.0));
        // A count smaller than what fits wins as well.
        assert_eq!(used(&columns(Some(2), Some(150.0), Some(25.0)), 500.0, 12.0).0, 2);
    }

    #[test]
    fn the_default_gap_is_one_em() {
        assert_eq!(used(&columns(Some(2), None, None), 500.0, 12.0), (2, 244.0, 12.0));
        // A width fits as many columns as the em-wide gaps leave room for.
        assert_eq!(used(&columns(None, Some(100.0), None), 500.0, 20.0).0, 4);
    }

    #[test]
    fn a_narrow_width_never_makes_more_than_32_columns_or_a_negative_one() {
        assert_eq!(used(&columns(None, Some(0.5), Some(0.0)), 500.0, 12.0).0, 32);
        let (count, width, _) = used(&columns(Some(4), None, Some(400.0)), 500.0, 12.0);
        assert_eq!((count, width), (4, 0.0));
        // The smallest width a float holds, with no gap, in no room or in some: never NaN.
        let tiny = columns(None, Some(f32::MIN_POSITIVE * f32::EPSILON), Some(0.0));
        assert_eq!(used(&tiny, 0.0, 12.0), (1, 0.0, 0.0));
        assert_eq!(used(&tiny, 320.0, 12.0), (32, 10.0, 0.0));
    }

    #[test]
    fn columns_on_a_grid_or_a_table_are_refused() {
        let columns = json!({ "count": 2 });
        let row = json!({ "type": "view", "properties": { "role": "row" }, "children": [
            { "type": "text", "properties": { "role": "cell" }, "children": ["x"] }
        ] });

        for (properties, children, reason, place) in [
            (
                json!({ "columns": columns, "style": { "display": "grid" } }),
                vec![],
                "columns lay their content out in block flow, not in a grid",
                "/properties/style/display",
            ),
            (
                json!({ "columns": columns, "tableColumns": [1], "wrap": false }),
                vec![row],
                "columns lay their content out in block flow, not on table columns",
                "/properties/tableColumns",
            ),
            (
                json!({ "columns": columns, "autoTableColumns": true }),
                vec![],
                "columns lay their content out in block flow, not on table columns",
                "/properties/autoTableColumns",
            ),
        ] {
            let refusal = build(Some(&document(view(properties, children))), &LIMITS, None)
                .err()
                .expect("a refusal");

            assert!(
                refusal.contains(&format!("{reason} at /children/0/children/0{place}")),
                "{refusal}"
            );
        }

        // A flex view (the default), a block view and a fixed absolute view may hold columns.
        for style in [json!({}), json!({ "display": "block" }), json!({ "position": "absolute" })] {
            let view = view(json!({ "columns": columns, "style": style, "fixed": true }), vec![]);
            assert!(build(Some(&document(view)), &LIMITS, None).is_ok(), "{style}");
        }
    }

    #[test]
    fn columns_past_32_or_without_count_and_width_are_refused() {
        for (columns, reason, place) in [
            (json!({ "count": 33 }), "columns count is an integer from 1 to 32", "/count"),
            (json!({ "count": 0 }), "columns count is an integer from 1 to 32", "/count"),
            (json!({ "count": 2.5 }), "columns count is an integer from 1 to 32", "/count"),
            (json!({ "gap": 10 }), "columns needs a count or a width", ""),
            (json!({}), "columns needs a count or a width", ""),
            (json!({ "width": 0 }), "columns width is a number of points above 0", "/width"),
            (json!({ "count": 2, "gap": -1 }), "columns gap is a number of points from 0", "/gap"),
            (json!({ "count": 2, "fill": "first" }), "columns fill is balance or auto", "/fill"),
            (
                json!({ "count": 2, "rule": "1pt wavy red" }),
                "columns rule is a width, a style (solid, dashed, dotted or none) and a color",
                "/rule",
            ),
            (
                json!({ "count": 2, "span": 2 }),
                "columns has only count, width, gap, rule and fill",
                "",
            ),
            (json!(3), "columns is an object with a count or a width", ""),
            (json!([3]), "columns is an object with a count or a width", ""),
            // A width too small for a 32-bit float is no width.
            (json!({ "width": 1e-50 }), "columns width is a number of points above 0", "/width"),
            (
                json!({ "count": 2, "rule": format!("1pt solid {}", "#".repeat(160)) }),
                "columns rule is a width, a style (solid, dashed, dotted or none) and a color",
                "/rule",
            ),
        ] {
            let refusal = refusal(json!({ "columns": columns }));

            assert!(
                refusal.contains(&format!(
                    "{reason} at /children/0/children/0/properties/columns{place}"
                )),
                "{refusal}"
            );
        }
    }

    #[test]
    fn nested_columns_are_refused() {
        let inner = view(json!({ "columns": { "count": 2 } }), vec![]);
        let between = view(json!({}), vec![inner]);
        let outer = view(json!({ "columns": { "count": 3 } }), vec![between]);
        let refusal = build(Some(&document(outer)), &LIMITS, None).err().expect("a refusal");

        assert!(
            refusal.contains(
                "columns do not nest: this view is inside another columns view at /children/0/children/0/children/0/children/0/properties/columns"
            ),
            "{refusal}"
        );

        // Side by side, two columns views are not nested.
        let first = view(json!({ "columns": { "count": 2 } }), vec![]);
        let second = view(json!({ "columns": { "count": 2 } }), vec![]);
        assert!(
            build(Some(&document(view(json!({}), vec![first, second]))), &LIMITS, None).is_ok()
        );
    }

    #[test]
    fn a_columns_view_keeps_every_key_it_names() {
        let columns = json!({ "count": 3, "width": 120, "gap": 18, "rule": "1.5pt dashed #ff0000", "fill": "auto" });
        let spanner =
            json!({ "type": "text", "properties": { "columnSpan": "all" }, "children": ["Title"] });
        let document = build(
            Some(&document(view(json!({ "columns": columns }), vec![spanner]))),
            &LIMITS,
            None,
        )
        .expect("a valid layout");
        let view = &document.pages[0].node.children[0];
        let columns = view.columns.as_deref().expect("columns");

        assert_eq!((columns.count, columns.width, columns.gap), (Some(3), Some(120.0), Some(18.0)));
        assert_eq!(columns.fill, Fill::Auto);
        let rule = columns.rule.expect("a rule");
        assert_eq!(rule.width, 1.5);
        assert_eq!(rule.style, crate::layout::style::BorderStyle::Dashed);
        assert_eq!((rule.color.red, rule.color.green, rule.color.blue), (255, 0, 0));
        assert!(view.children[0].spans_columns);
        assert!(!view.spans_columns);
    }

    #[test]
    fn a_rule_of_style_none_draws_nothing_and_fill_defaults_to_balance() {
        let document = build(
            Some(&document(view(
                json!({ "columns": { "count": 2, "rule": "2pt none black" } }),
                vec![],
            ))),
            &LIMITS,
            None,
        )
        .expect("a valid layout");
        let columns = document.pages[0].node.children[0].columns.clone().expect("columns");

        assert_eq!(columns.rule.expect("a rule").width, 0.0);
        assert_eq!(columns.fill, Fill::Balance);
    }

    #[test]
    fn column_span_is_all_on_a_block_and_a_number_on_a_table_cell() {
        let text = |properties: Value| json!({ "type": "text", "properties": properties, "children": ["x"] });

        for (properties, reason) in [
            (
                json!({ "columnSpan": "some" }),
                "columnSpan is all, or a table cell's number of columns",
            ),
            (json!({ "columnSpan": 2 }), "columnSpan requires a table cell node"),
            (
                json!({ "role": "cell", "columnSpan": "all" }),
                "columnSpan must be an integer from 1 to 64",
            ),
        ] {
            let refusal =
                build(Some(&document(text(properties))), &LIMITS, None).err().expect("a refusal");

            assert!(
                refusal
                    .contains(&format!("{reason} at /children/0/children/0/properties/columnSpan")),
                "{refusal}"
            );
        }
    }
}
