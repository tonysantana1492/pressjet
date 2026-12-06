//! The `table` node: columns and rows that become views before the document is read. A table
//! needs no helper code: its header row repeats on every page it reaches, a row is never split
//! across pages, and the rows and cells carry their roles for a tagged PDF.

use std::borrow::Cow;

use serde_json::{Map, Value, json};

/// The most columns a table may have.
const MAXIMUM_COLUMNS: usize = 50;

const TABLE_PROPERTIES: [&str; 9] = [
    "columns",
    "rows",
    "style",
    "headerStyle",
    "rowStyle",
    "repeatHeader",
    "keepWithNext",
    "break",
    "id",
];

const COLUMN_KEYS: [&str; 4] = ["header", "width", "align", "style"];

/// The document with every table replaced by its views. A document without a table is the
/// layout itself, not a copy; otherwise only the nodes on the way to a table are copied around
/// the views each table becomes, and each table is read where it is rather than from a copy.
pub(crate) fn rewrite(layout: &Value) -> Result<Cow<'_, Value>, String> {
    rewrite_kind(layout, "table", table)
}

/// Replaces every table of a document the caller owns by its views, copying nothing else.
pub(crate) fn rewrite_in_place(layout: &mut Value) -> Result<(), String> {
    rewrite_kind_in_place(layout, "table", table)
}

/// What a node of a kind that is rewritten becomes, from the node and where it is.
pub(crate) type Replace = fn(&Value, &str) -> Result<Value, String>;

/// The document with every node of type `kind` replaced by what `replace` makes of it, copied
/// as [`rewrite`] copies around tables.
pub(crate) fn rewrite_kind<'v>(
    layout: &'v Value,
    kind: &str,
    replace: Replace,
) -> Result<Cow<'v, Value>, String> {
    if !has_kind(layout, kind) {
        return Ok(Cow::Borrowed(layout));
    }

    Ok(match rewritten(layout, kind, replace, &mut String::new())? {
        Some(copy) => Cow::Owned(copy),
        None => Cow::Borrowed(layout),
    })
}

/// Replaces every node of type `kind` of a document the caller owns by what `replace` makes of
/// it, copying nothing else.
pub(crate) fn rewrite_kind_in_place(
    layout: &mut Value,
    kind: &str,
    replace: Replace,
) -> Result<(), String> {
    if !has_kind(layout, kind) {
        return Ok(());
    }

    replace_kind(layout, kind, replace, &mut String::new())
}

fn has_kind(node: &Value, kind: &str) -> bool {
    node.get("type").and_then(Value::as_str) == Some(kind)
        || node
            .get("children")
            .and_then(Value::as_array)
            .is_some_and(|children| children.iter().any(|child| has_kind(child, kind)))
}

/// `node` with its nodes of type `kind` replaced, or `None` when it holds none. They are visited
/// in the order [`replace_kind`] visits them, so the first refusal is the same.
fn rewritten(
    node: &Value,
    kind: &str,
    replace: Replace,
    pointer: &mut String,
) -> Result<Option<Value>, String> {
    if node.get("type").and_then(Value::as_str) == Some(kind) {
        return replace(node, pointer).map(Some);
    }

    let Some(children) = node.get("children").and_then(Value::as_array) else {
        return Ok(None);
    };
    let mut replaced: Vec<Option<Value>> = Vec::new();

    for (index, child) in children.iter().enumerate() {
        let length = pointer.len();

        pointer.push_str(&format!("/children/{index}"));
        let child = rewritten(child, kind, replace, pointer)?;
        pointer.truncate(length);

        if let Some(child) = child {
            replaced.resize(index, None);
            replaced.push(Some(child));
        }
    }

    if replaced.is_empty() {
        return Ok(None);
    }
    replaced.resize(children.len(), None);

    let mut copy = Map::new();

    for (key, value) in node.as_object().into_iter().flatten() {
        let value = if key == "children" {
            Value::Array(
                children
                    .iter()
                    .zip(&mut replaced)
                    .map(|(child, new)| new.take().unwrap_or_else(|| child.clone()))
                    .collect(),
            )
        } else {
            value.clone()
        };

        copy.insert(key.clone(), value);
    }

    Ok(Some(Value::Object(copy)))
}

fn replace_kind(
    node: &mut Value,
    kind: &str,
    replace: Replace,
    pointer: &mut String,
) -> Result<(), String> {
    if node.get("type").and_then(Value::as_str) == Some(kind) {
        *node = replace(node, pointer)?;

        return Ok(());
    }

    let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) else {
        return Ok(());
    };

    for (index, child) in children.iter_mut().enumerate() {
        let length = pointer.len();

        pointer.push_str(&format!("/children/{index}"));
        replace_kind(child, kind, replace, pointer)?;
        pointer.truncate(length);
    }

    Ok(())
}

fn refusal(message: impl std::fmt::Display, pointer: &str, suffix: &str) -> String {
    format!("{message} at {pointer}{suffix}")
}

/// A style object, or an empty one when absent.
fn style_at(
    properties: &Map<String, Value>,
    name: &str,
    pointer: &str,
) -> Result<Map<String, Value>, String> {
    match properties.get(name) {
        None => Ok(Map::new()),
        Some(Value::Object(style)) => Ok(style.clone()),
        Some(_) => Err(refusal("expected an object", pointer, &format!("/properties/{name}"))),
    }
}

/// `base` with `own` written over it.
fn merged(mut base: Map<String, Value>, own: Map<String, Value>) -> Value {
    base.extend(own);

    Value::Object(base)
}

fn defaults(entries: Value) -> Map<String, Value> {
    match entries {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

struct Column {
    header: String,
    width: Option<Value>,
    align: Option<String>,
    style: Map<String, Value>,
}

fn columns(properties: &Map<String, Value>, pointer: &str) -> Result<Vec<Column>, String> {
    let Some(list) = properties.get("columns").and_then(Value::as_array) else {
        return Err(refusal(
            "a table needs \"columns\": a list such as [{ \"header\": \"SKU\", \"width\": 60 }]",
            pointer,
            "/properties",
        ));
    };

    if list.is_empty() || list.len() > MAXIMUM_COLUMNS {
        return Err(refusal(
            format!("a table has 1 to {MAXIMUM_COLUMNS} columns"),
            pointer,
            "/properties/columns",
        ));
    }

    list.iter()
        .enumerate()
        .map(|(index, column)| {
            let place = format!("/properties/columns/{index}");
            let fields = match column {
                Value::String(header) => {
                    return Ok(Column {
                        header: header.clone(),
                        width: None,
                        align: None,
                        style: Map::new(),
                    });
                }
                Value::Object(fields) => fields,
                _ => {
                    return Err(refusal(
                        "a column is a header string or an object",
                        pointer,
                        &place,
                    ));
                }
            };

            if let Some(key) = fields.keys().find(|key| !COLUMN_KEYS.contains(&key.as_str())) {
                return Err(refusal(
                    format!(
                        "unknown column key \"{}\"; a column has header, width, align and style",
                        shown(key)
                    ),
                    pointer,
                    &place,
                ));
            }

            let header = match fields.get("header") {
                None => String::new(),
                Some(Value::String(text)) => text.clone(),
                Some(_) => {
                    return Err(refusal("expected a string", pointer, &format!("{place}/header")));
                }
            };
            let align = match fields.get("align") {
                None => None,
                Some(Value::String(align))
                    if ["left", "center", "right"].contains(&align.as_str()) =>
                {
                    Some(align.clone())
                }
                Some(_) => {
                    return Err(refusal(
                        "align is left, center or right",
                        pointer,
                        &format!("{place}/align"),
                    ));
                }
            };
            let width = match fields.get("width") {
                None => None,
                Some(width @ (Value::Number(_) | Value::String(_))) => Some(width.clone()),
                Some(_) => {
                    return Err(refusal(
                        "expected a number of points or a length",
                        pointer,
                        &format!("{place}/width"),
                    ));
                }
            };

            Ok(Column {
                header,
                width,
                align,
                style: style_at(fields, "style", &format!("{pointer}{place}"))?,
            })
        })
        .collect()
}

fn shown(key: &str) -> String {
    key.chars().filter(|character| !character.is_control()).take(40).collect()
}

/// The style a cell of `column` starts with: its width (or an equal share) and its alignment.
fn cell_style(column: &Column) -> Map<String, Value> {
    let mut style = Map::new();

    match &column.width {
        Some(width) => style.insert("width".into(), width.clone()),
        None => style.insert("flex".into(), json!(1)),
    };

    if let Some(align) = &column.align {
        style.insert("textAlign".into(), json!(align));
    }

    style.extend(column.style.clone());
    style
}

fn cell(
    content: &Value,
    column: &Column,
    role: &str,
    place: &str,
    pointer: &str,
) -> Result<Value, String> {
    let style = Value::Object(cell_style(column));

    Ok(match content {
        Value::String(text) => {
            json!({ "type": "text", "properties": { "role": role, "style": style }, "children": [text] })
        }
        Value::Number(number) => {
            json!({ "type": "text", "properties": { "role": role, "style": style }, "children": [number.to_string()] })
        }
        Value::Null => {
            json!({ "type": "text", "properties": { "role": role, "style": style }, "children": [] })
        }
        Value::Object(_) => {
            json!({ "type": "view", "properties": { "role": role, "style": style }, "children": [content] })
        }
        _ => return Err(refusal("a cell is a string, a number, null or a node", pointer, place)),
    })
}

/// The views one table node becomes; `pointer` is where it is, for the refusals.
pub(crate) fn table(node: &Value, pointer: &str) -> Result<Value, String> {
    let empty = Map::new();
    let properties = match node.get("properties") {
        None => &empty,
        Some(Value::Object(properties)) => properties,
        Some(_) => return Err(refusal("expected an object", pointer, "/properties")),
    };

    if let Some(key) = properties.keys().find(|key| !TABLE_PROPERTIES.contains(&key.as_str())) {
        return Err(refusal(
            format!(
                "unknown property \"{}\"; a table has only: {}",
                shown(key),
                TABLE_PROPERTIES.join(", ")
            ),
            pointer,
            "/properties",
        ));
    }

    if node.get("children").and_then(Value::as_array).is_some_and(|children| !children.is_empty()) {
        return Err(refusal(
            "a table's content goes in \"rows\"; its children must be empty",
            pointer,
            "/children",
        ));
    }

    let columns = columns(properties, pointer)?;
    let rows = match properties.get("rows") {
        None => &Vec::new(),
        Some(Value::Array(rows)) => rows,
        Some(_) => {
            return Err(refusal(
                "rows is a list of rows, each a list of cells",
                pointer,
                "/properties/rows",
            ));
        }
    };
    let repeat = match properties.get("repeatHeader") {
        None => true,
        Some(Value::Bool(repeat)) => *repeat,
        Some(_) => return Err(refusal("expected a boolean", pointer, "/properties/repeatHeader")),
    };
    let row_style = merged(
        defaults(json!({ "flexDirection": "row", "gap": 8, "paddingVertical": 2,
                         "borderBottomWidth": 0.5, "borderBottomColor": "#dddddd" })),
        style_at(properties, "rowStyle", pointer)?,
    );
    let header_style = merged(
        defaults(
            json!({ "flexDirection": "row", "gap": 8, "paddingVertical": 3, "fontWeight": "bold",
                         "borderBottomWidth": 1, "borderBottomColor": "#999999" }),
        ),
        style_at(properties, "headerStyle", pointer)?,
    );

    let mut children = Vec::with_capacity(rows.len() + 1);

    if columns.iter().any(|column| !column.header.is_empty()) {
        let cells = columns
            .iter()
            .map(|column| cell(&json!(column.header), column, "headerCell", "", pointer))
            .collect::<Result<Vec<_>, _>>()?;

        children.push(json!({ "type": "view",
            "properties": { "fixed": repeat, "role": "row", "style": header_style }, "children": cells }));
    }

    for (index, row) in rows.iter().enumerate() {
        let place = format!("/properties/rows/{index}");
        let Some(values) = row.as_array() else {
            return Err(refusal("a row is a list of cells", pointer, &place));
        };

        if values.len() != columns.len() {
            return Err(refusal(
                format!(
                    "this row has {} cells and the table has {} columns",
                    values.len(),
                    columns.len()
                ),
                pointer,
                &place,
            ));
        }

        let cells = values
            .iter()
            .zip(&columns)
            .enumerate()
            .map(|(column_index, (value, column))| {
                cell(value, column, "cell", &format!("{place}/{column_index}"), pointer)
            })
            .collect::<Result<Vec<_>, _>>()?;

        children.push(json!({ "type": "view",
            "properties": { "wrap": false, "role": "row", "style": row_style }, "children": cells }));
    }

    let mut view = Map::new();

    view.insert("role".into(), json!("table"));
    view.insert("style".into(), Value::Object(style_at(properties, "style", pointer)?));

    for name in ["keepWithNext", "break", "id"] {
        if let Some(value) = properties.get(name) {
            view.insert(name.into(), value.clone());
        }
    }

    Ok(json!({ "type": "view", "properties": view, "children": children }))
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use serde_json::{Value, json};

    use super::{rewrite, rewrite_in_place};

    /// The document as the earlier rewrite made it: the whole layout copied, then every table
    /// replaced in the copy.
    fn cloned_and_rewritten(layout: &Value) -> Result<Value, String> {
        let mut copy = layout.clone();

        rewrite_in_place(&mut copy).map(|()| copy)
    }

    fn expand(layout: &Value) -> Result<Option<Value>, String> {
        rewrite(layout).map(|rewritten| match rewritten {
            Cow::Borrowed(_) => None,
            Cow::Owned(copy) => Some(copy),
        })
    }

    fn document(table: serde_json::Value) -> serde_json::Value {
        json!({ "type": "document", "properties": {}, "children": [
            { "type": "page", "properties": {}, "children": [table] } ] })
    }

    #[test]
    fn a_table_becomes_a_repeating_header_and_whole_rows() {
        let layout = document(json!({ "type": "table", "properties": {
            "columns": [{ "header": "SKU", "width": 60 }, { "header": "Amount", "align": "right" }],
            "rows": [["A-1", 2.5]],
            "rowStyle": { "paddingVertical": 2 }
        }, "children": [] }));
        let expanded = expand(&layout).unwrap().unwrap();
        let view = &expanded["children"][0]["children"][0];

        assert_eq!(view["type"], "view");
        assert_eq!(view["properties"]["role"], "table");

        let header = &view["children"][0];

        assert_eq!(header["properties"]["fixed"], true);
        assert_eq!(header["children"][0]["children"][0], "SKU");
        assert_eq!(header["children"][0]["properties"]["style"]["width"], 60);
        assert_eq!(header["children"][1]["properties"]["style"]["flex"], 1);

        let row = &view["children"][1];

        assert_eq!(row["properties"]["wrap"], false);
        assert_eq!(row["properties"]["style"]["paddingVertical"], 2);
        assert_eq!(row["properties"]["style"]["borderBottomWidth"], 0.5);
        assert_eq!(row["children"][1]["children"][0], "2.5");
        assert_eq!(row["children"][1]["properties"]["style"]["textAlign"], "right");
    }

    #[test]
    fn mistakes_name_their_place() {
        let short_row = document(json!({ "type": "table", "properties": {
            "columns": ["A", "B"], "rows": [["1", "2"], ["3"]] }, "children": [] }));
        let unknown = document(json!({ "type": "table", "properties": {
            "columns": ["A"], "zebra": true }, "children": [] }));

        assert_eq!(
            expand(&short_row),
            Err("this row has 1 cells and the table has 2 columns at /children/0/children/0/properties/rows/1".into())
        );
        assert!(expand(&unknown).unwrap_err().starts_with("unknown property \"zebra\""));
    }

    #[test]
    fn a_document_without_tables_is_not_cloned() {
        let layout = document(json!({ "type": "text", "properties": {}, "children": ["Hi"] }));
        let lease: Value =
            serde_json::from_str(include_str!("../../../../spec/fixtures/lease.document.json"))
                .expect("the lease fixture");

        for layout in [&layout, &lease] {
            match rewrite(layout) {
                Ok(Cow::Borrowed(same)) => assert!(std::ptr::eq(same, layout)),
                other => panic!("expected the layout itself, got {other:?}"),
            }
        }
    }

    #[test]
    fn table_rewrite_equals_the_cloning_implementation() {
        let lease: Value =
            serde_json::from_str(include_str!("../../../../spec/fixtures/lease.document.json"))
                .expect("the lease fixture");
        let spanned = json!({ "type": "view", "properties": { "rowSpan": 2, "style": { "width": 80 } },
                              "children": [{ "type": "text", "properties": {}, "children": ["Both"] }] });
        let table = |rows: Value| {
            json!({ "type": "table", "properties": {
                "columns": [{ "header": "Group", "width": 80 }, "Item", { "header": "Total", "align": "right" }],
                "rows": rows, "headerStyle": { "color": "#333333" }, "id": "lines" }, "children": [] })
        };
        let text =
            |content: &str| json!({ "type": "text", "properties": {}, "children": [content] });
        let mut with_tables = lease.clone();
        let pages = with_tables["children"].as_array_mut().expect("pages");

        pages[0]["children"].as_array_mut().expect("page content").splice(
            1..1,
            [
                table(json!([[spanned, "Freight", 12.5], [null, "Handling", "3.00"]])),
                json!({ "type": "view", "properties": {}, "children": [
                    text("Before"), { "type": "view", "properties": {}, "children": [table(json!([["A", "B", 1]]))] }, text("After")
                ] }),
            ],
        );

        let mut short_row = with_tables.clone();
        short_row["children"][0]["children"][2]["children"][1]["children"][0]["properties"]["rows"] =
            json!([["A", "B"]]);

        for layout in [&lease, &with_tables, &short_row] {
            assert_eq!(
                rewrite(layout).map(Cow::into_owned),
                cloned_and_rewritten(layout),
                "{}",
                layout["children"][0]["children"].as_array().map_or(0, Vec::len)
            );
        }
        assert!(matches!(rewrite(&with_tables), Ok(Cow::Owned(_))));
        assert!(
            rewrite(&short_row)
                .unwrap_err()
                .ends_with("/children/0/children/2/children/1/children/0/properties/rows/0")
        );
    }
}
