//! A CSS grid compiled to the engine's own grid: the container's tracks, flow, gaps and
//! alignment, and each item's lines, numbered as the native grid takes them. What the native grid
//! does not read (`subgrid`, `masonry`, named lines, `repeat(auto-fill | auto-fit, …)`, more
//! tracks or items than it holds) is an `Err` with the reason, and the caller keeps the
//! emulation for that grid.

use crate::hash::{HashMap, HashMapExt};

use serde_json::{Map, Value, json};

use crate::build::Computed;
use crate::css::{self, Length};

/// The most explicit tracks on each axis, and the most items, the engine's grid holds.
pub(crate) const MAXIMUM_TRACKS: usize = 256;
pub(crate) const MAXIMUM_ITEMS: usize = 4096;

/// The largest track size or `fr` share the engine reads, in points or shares.
const MAXIMUM_SIZE: f32 = 100_000.0;

/// A line one past the last explicit track, counted from either side: the furthest line the
/// engine places an item on.
const MAXIMUM_LINE: i32 = MAXIMUM_TRACKS as i32 + 1;

/// One named area of `grid-template-areas`: its first and last row and column, from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Area {
    rows: (usize, usize),
    columns: (usize, usize),
}

/// The named areas of a grid, and how many rows and columns its `grid-template-areas` makes.
#[derive(Clone, Debug, Default)]
pub(crate) struct Areas {
    names: HashMap<String, Area>,
    rows: usize,
    columns: usize,
}

/// The style keys of a grid container, for the engine's grid; `Err` says why the grid is left to
/// the emulation.
pub(crate) fn native(
    computed: &Computed,
    font_size: f32,
    root_size: f32,
) -> Result<Map<String, Value>, String> {
    let areas = areas(computed)?;
    let auto = |name: &str| -> Result<Option<String>, String> {
        let Some(value) = computed.get(name) else { return Ok(None) };
        match tracks(name, value, font_size, root_size)?.as_slice() {
            [] => Ok(None),
            [track] => Ok(Some(track.clone())),
            _ => Err(format!("{name} repeats a pattern of tracks")),
        }
    };
    let (auto_rows, auto_columns) = (auto("grid-auto-rows")?, auto("grid-auto-columns")?);
    // The tracks of a template, with those the areas add past it sized as implicit tracks are.
    let template = |name: &str, count: usize, implicit: &Option<String>| {
        let mut list = match computed.get(name).filter(|value| *value != "none") {
            Some(value) => tracks(name, value, font_size, root_size)?,
            None => Vec::new(),
        };
        let filler = implicit.clone().unwrap_or_else(|| "auto".to_owned());
        while list.len() < count {
            list.push(filler.clone());
        }
        Ok::<_, String>(list)
    };
    let columns = template("grid-template-columns", areas.columns, &auto_columns)?;
    let rows = template("grid-template-rows", areas.rows, &auto_rows)?;

    let mut style = Map::new();
    style.insert("display".into(), json!("grid"));
    if !columns.is_empty() {
        style.insert("gridTemplateColumns".into(), json!(columns));
    }
    if !rows.is_empty() {
        style.insert("gridTemplateRows".into(), json!(rows));
    }
    if let Some(track) = auto_columns {
        style.insert("gridAutoColumns".into(), json!(track));
    }
    if let Some(track) = auto_rows {
        style.insert("gridAutoRows".into(), json!(track));
    }
    if let Some(flow) = computed.get("grid-auto-flow").and_then(flow)
        && flow != "row"
    {
        style.insert("gridAutoFlow".into(), json!(flow));
    }

    // A gap in points, or a percentage of the grid's size, which the engine resolves as CSS does.
    let gap = |name: &str| match computed
        .get(name)
        .and_then(|value| css::length(value, font_size, root_size))
    {
        Some(Length::Points(points)) if points > 0.0 => Some(round(points).to_string()),
        Some(Length::Percent(percent)) if percent > 0.0 && percent <= MAXIMUM_SIZE => {
            Some(format!("{percent}%"))
        }
        _ => None,
    };
    let (row_gap, column_gap) = (gap("row-gap"), gap("column-gap"));
    if row_gap.is_some() || column_gap.is_some() {
        let side = |gap: Option<String>| gap.unwrap_or_else(|| "0".to_owned());
        style
            .insert("gap".into(), Value::String(format!("{} {}", side(row_gap), side(column_gap))));
    }

    // On a grid, an unset `justifyContent` is CSS `normal`: auto tracks stretch.
    if let Some(value) = computed.get("justify-content").and_then(justify_content) {
        style.insert("justifyContent".into(), json!(value));
    }
    if let Some(value) = computed.get("align-items").and_then(align) {
        style.insert("alignItems".into(), json!(value));
    }

    Ok(style)
}

/// An item's `gridRow` and `gridColumn` on a grid with `areas`, from its four line longhands;
/// `Err` when it names a line the native grid does not read.
pub(crate) fn place(item: &Computed, areas: &Areas) -> Result<Map<String, Value>, String> {
    let mut style = Map::new();

    for (axis, key, of) in [
        ("grid-row", "gridRow", (|area: &Area| area.rows) as fn(&Area) -> (usize, usize)),
        ("grid-column", "gridColumn", |area: &Area| area.columns),
    ] {
        let side = |edge: &str| item.get(&format!("{axis}-{edge}")).unwrap_or("auto");
        let start = line(side("start"), true, areas, of)?;
        let end = line(side("end"), false, areas, of)?;

        if start != "auto" || end != "auto" {
            style.insert(key.into(), Value::String(format!("{start} / {end}")));
        }
    }

    Ok(style)
}

/// The named areas of a grid's `grid-template-areas`; `Err` when they are not rectangles in rows
/// of equal length, which CSS does not lay out.
pub(crate) fn areas(computed: &Computed) -> Result<Areas, String> {
    let Some(value) = computed.get("grid-template-areas").filter(|value| *value != "none") else {
        return Ok(Areas::default());
    };
    let invalid =
        || "grid-template-areas does not make rectangles in rows of equal length".to_owned();
    let mut areas = Areas::default();
    let mut cells: HashMap<String, usize> = HashMap::new();
    let strings = value.split(['"', '\'']).enumerate().filter(|(index, _)| index % 2 == 1);

    for (row, (_, text)) in strings.enumerate() {
        let names: Vec<&str> = text.split_whitespace().collect();
        crate::work::add(names.len());
        if row == 0 {
            areas.columns = names.len();
        } else if names.len() != areas.columns {
            return Err(invalid());
        }
        areas.rows = row + 1;
        for (column, name) in names.into_iter().enumerate() {
            if name.chars().all(|c| c == '.') {
                continue;
            }
            let (row, column) = (row + 1, column + 1);
            *cells.entry(name.to_owned()).or_default() += 1;
            areas
                .names
                .entry(name.to_owned())
                .and_modify(|area| {
                    area.rows = (area.rows.0.min(row), area.rows.1.max(row));
                    area.columns = (area.columns.0.min(column), area.columns.1.max(column));
                })
                .or_insert(Area { rows: (row, row), columns: (column, column) });
        }
    }

    if areas.rows > MAXIMUM_TRACKS || areas.columns > MAXIMUM_TRACKS {
        return Err(format!("grid-template-areas makes more than {MAXIMUM_TRACKS} tracks"));
    }
    // An area is a rectangle when every cell of its bounds bears its name.
    for (name, area) in &areas.names {
        let size = (area.rows.1 - area.rows.0 + 1) * (area.columns.1 - area.columns.0 + 1);
        if cells[name] != size {
            return Err(invalid());
        }
    }

    Ok(areas)
}

/// The tracks of a template or an implicit track size, `repeat()` expanded.
fn tracks(name: &str, value: &str, font_size: f32, root_size: f32) -> Result<Vec<String>, String> {
    tracks_in(name, value, false, font_size, root_size)
}

/// The tracks of `value`, `repeat()` expanded; `nested` inside a `repeat()` pattern, where CSS
/// allows no other `repeat()`, so the expansion recurses only once.
fn tracks_in(
    name: &str,
    value: &str,
    nested: bool,
    font_size: f32,
    root_size: f32,
) -> Result<Vec<String>, String> {
    let mut list = Vec::new();

    for token in css::tokens(value) {
        if token.contains('[') || token.contains(']') {
            return Err(format!("{name} has a named line"));
        }
        if token == "subgrid" || token == "masonry" {
            return Err(format!("{name}: {token}"));
        }
        if let Some(inner) = token.strip_prefix("repeat(").and_then(|inner| inner.strip_suffix(')'))
        {
            if nested {
                return Err(format!("{name} has a repeat() inside a repeat()"));
            }
            let (count, pattern) = inner.split_once(',').unwrap_or((inner, ""));
            let count = count.trim();
            if count == "auto-fill" || count == "auto-fit" {
                return Err(format!("{name} has repeat({count}, …)"));
            }
            let count: usize =
                count.parse().ok().filter(|count| *count > 0).ok_or_else(|| {
                    format!("{name} has a repeat() the native grid does not read")
                })?;
            let pattern = tracks_in(name, pattern, true, font_size, root_size)?;
            if pattern.is_empty() {
                return Err(format!("{name} has a repeat() the native grid does not read"));
            }
            if count.saturating_mul(pattern.len()).saturating_add(list.len()) > MAXIMUM_TRACKS {
                return Err(too_many(name));
            }
            for _ in 0..count {
                list.extend(pattern.iter().cloned());
            }
            continue;
        }
        let track = track(&token, font_size, root_size)
            .ok_or_else(|| format!("{name} has a track the native grid does not read"))?;
        list.push(track.text);
        if list.len() > MAXIMUM_TRACKS {
            return Err(too_many(name));
        }
    }

    Ok(list)
}

fn too_many(name: &str) -> String {
    format!("{name} has more than {MAXIMUM_TRACKS} tracks")
}

/// A track as the native grid writes it, and what kind of size it is.
struct Track {
    text: String,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Points,
    Percent,
    Share,
    Content,
    Function,
}

/// One track size, in the engine's grammar: points, a percentage, a share (`fr`), a content
/// keyword, `minmax()` of two of those whose minimum is not a share, or `fit-content()` of
/// points. Neither function nests, as in CSS, so reading one never recurses.
fn track(token: &str, font_size: f32, root_size: f32) -> Option<Track> {
    let token = token.trim();

    if let Some(inner) = token.strip_prefix("minmax(").and_then(|inner| inner.strip_suffix(')')) {
        let (low, high) = inner.split_once(',')?;
        let (low, high) = (size(low, font_size, root_size)?, size(high, font_size, root_size)?);
        if low.kind == Kind::Share {
            return None;
        }
        return Some(Track {
            text: format!("minmax({}, {})", low.text, high.text),
            kind: Kind::Function,
        });
    }
    if let Some(inner) =
        token.strip_prefix("fit-content(").and_then(|inner| inner.strip_suffix(')'))
    {
        let inner = size(inner, font_size, root_size)?;
        return (inner.kind == Kind::Points)
            .then(|| Track { text: format!("fit-content({})", inner.text), kind: Kind::Function });
    }
    size(token, font_size, root_size)
}

/// A track size that is not a function: points, a percentage, a share or a content keyword.
fn size(token: &str, font_size: f32, root_size: f32) -> Option<Track> {
    let token = token.trim();
    let make = |text: String, kind: Kind| Some(Track { text, kind });

    if matches!(token, "auto" | "min-content" | "max-content") {
        return make(token.to_owned(), Kind::Content);
    }
    let within = |number: f32| (0.0..=MAXIMUM_SIZE).contains(&number);
    if let Some(share) = token.strip_suffix("fr") {
        let share: f32 = share.parse().ok().filter(|share| within(*share))?;
        return make(format!("{share}fr"), Kind::Share);
    }
    match css::length(token, font_size, root_size)? {
        Length::Points(points) if within(points) => {
            make(format!("{}pt", round(points)), Kind::Points)
        }
        Length::Percent(percent) if within(percent) => make(format!("{percent}%"), Kind::Percent),
        Length::Auto => make("auto".into(), Kind::Content),
        _ => None,
    }
}

/// One line of an item's placement: `auto`, `span N`, a line number, or a line an area names
/// (`name`, `name-start`, `name-end`), numbered.
fn line(
    text: &str,
    start: bool,
    areas: &Areas,
    of: fn(&Area) -> (usize, usize),
) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() || text == "auto" {
        return Ok("auto".into());
    }
    if let Some(count) = text.strip_prefix("span")
        && let Ok(count) = count.trim().parse::<usize>()
    {
        return if (1..=MAXIMUM_TRACKS).contains(&count) {
            Ok(format!("span {count}"))
        } else {
            Err(format!("a span of {count} tracks, past the {MAXIMUM_TRACKS} the grid holds"))
        };
    }
    if let Ok(number) = text.parse::<i32>() {
        return if number != 0 && (-MAXIMUM_LINE..=MAXIMUM_LINE).contains(&number) {
            Ok(number.to_string())
        } else {
            Err(format!("line {number}, past the {MAXIMUM_TRACKS} tracks the grid holds"))
        };
    }
    // The lines of an area: its own name stands for its start line at the start and its end line
    // at the end, as CSS names them `name-start` and `name-end`.
    let (name, at_start) = match (text.strip_suffix("-start"), text.strip_suffix("-end")) {
        (Some(name), _) if areas.names.contains_key(name) => (name, true),
        (_, Some(name)) if areas.names.contains_key(name) => (name, false),
        _ => (text, start),
    };
    match areas.names.get(name) {
        Some(area) => {
            let (first, last) = of(area);
            Ok(if at_start { first } else { last + 1 }.to_string())
        }
        None => {
            let shown: String = text.chars().take(40).collect();
            Err(format!("an item is placed on the named line {shown}"))
        }
    }
}

/// `grid-auto-flow` as the engine writes it.
fn flow(value: &str) -> Option<&'static str> {
    let words: Vec<&str> = value.split_whitespace().collect();
    let column = words.contains(&"column");
    let dense = words.contains(&"dense");
    if words.is_empty()
        || words.len() > 2
        || words.iter().any(|word| !matches!(*word, "row" | "column" | "dense"))
        || (column && words.contains(&"row"))
    {
        return None;
    }
    Some(match (column, dense) {
        (true, true) => "column dense",
        (true, false) => "column",
        (false, true) => "row dense",
        (false, false) => "row",
    })
}

/// A grid's `justify-content`; `normal` and `stretch` are left unset, so auto tracks stretch.
fn justify_content(value: &str) -> Option<&'static str> {
    Some(match value.trim() {
        "start" | "flex-start" | "left" => "flex-start",
        "end" | "flex-end" | "right" => "flex-end",
        "center" => "center",
        "space-between" => "space-between",
        "space-around" => "space-around",
        "space-evenly" => "space-evenly",
        _ => return None,
    })
}

/// A grid's `align-items` or an item's `align-self`; `normal`, `stretch` and `auto` are left
/// unset, so items stretch over their rows.
pub(crate) fn align(value: &str) -> Option<&'static str> {
    Some(match value.trim() {
        "start" | "flex-start" | "self-start" => "flex-start",
        "end" | "flex-end" | "self-end" => "flex-end",
        "center" => "center",
        "baseline" | "first baseline" => "baseline",
        _ => return None,
    })
}

fn round(value: f32) -> f32 {
    (value * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::{Areas, flow, line, track};

    #[test]
    fn tracks_follow_the_engine_s_grammar() {
        let text = |token: &str| track(token, 12.0, 12.0).map(|track| track.text);

        assert_eq!(text("80px").as_deref(), Some("60pt"));
        assert_eq!(text("25%").as_deref(), Some("25%"));
        assert_eq!(text("1.5fr").as_deref(), Some("1.5fr"));
        assert_eq!(text("minmax(0, 1fr)").as_deref(), Some("minmax(0pt, 1fr)"));
        assert_eq!(text("fit-content(10pt)").as_deref(), Some("fit-content(10pt)"));
        // A share is no minimum, nothing nests, and fit-content() takes points.
        for refused in [
            "minmax(1fr, 2fr)",
            "minmax(minmax(0, 1fr), 1fr)",
            "fit-content(50%)",
            "-1px",
            "1e9fr",
            "calc(1px)",
        ] {
            assert!(text(refused).is_none(), "{refused}");
        }
    }

    #[test]
    fn lines_are_numbers_spans_or_area_names() {
        let areas = Areas::default();
        let rows = |area: &super::Area| area.rows;

        assert_eq!(line("span 3", true, &areas, rows), Ok("span 3".into()));
        assert_eq!(line("-1", false, &areas, rows), Ok("-1".into()));
        assert!(line("0", true, &areas, rows).is_err());
        assert!(line("258", true, &areas, rows).is_err());
        assert!(line("span 257", true, &areas, rows).is_err());
        assert!(line("span nav", true, &areas, rows).is_err());
        assert!(line("2 nav", true, &areas, rows).is_err());
    }

    #[test]
    fn flows_are_read_in_either_order() {
        assert_eq!(flow("dense column"), Some("column dense"));
        assert_eq!(flow("dense"), Some("row dense"));
        assert_eq!(flow("row column"), None);
    }
}
