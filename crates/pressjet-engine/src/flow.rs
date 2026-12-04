//! Flow drawing: a list of text, space, image and page commands laid top to bottom on fixed
//! pages, for long plain documents such as terms or reports that need no layout tree.
//!
//! Positions are PDF positions: `y` counts up from the bottom edge and text sits on its baseline.

use std::sync::Arc;

use krilla::Document as PdfDocument;
use krilla::color::rgb;
use krilla::geom::Point;
use krilla::metadata::{DateTime, Metadata};
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::{Fill, FillRule};
use serde_json::{Map, Value};
use time::OffsetDateTime;

use crate::dates;
use crate::fonts::{ARCHIVO_REGULAR, ARCHIVO_SEMIBOLD, FaceId, fonts};
use crate::images::{Picture, PixelBudget, decode_base64};
use crate::layout::text::measure;
use crate::limits::Limits;
use crate::merge::{merge_documents, read_pdf_list};

const MAXIMUM_OFFSET: f64 = 10_000.0;
const MAXIMUM_PAGE_SIDE: f64 = 2_000.0;
const MAXIMUM_FONT_SIZE: f64 = 100.0;
const MAXIMUM_GAP: f64 = 200.0;
const MAXIMUM_TEXT: usize = 100_000;
const MAXIMUM_SHORT_TEXT: usize = 1_000;

type Rgb = [f32; 3];

enum Command {
    Text { text: String, bold: bool, size: Option<f32>, gap: Option<f32> },
    Space(f32),
    Reserve(f32),
    Page,
    Image { picture: Arc<Picture>, maximum_height: f32, gap_before: f32, gap_after: f32 },
}

struct Footer {
    text: String,
    x: f32,
    y: f32,
    size: f32,
    color: Rgb,
}

struct Flow {
    width: f32,
    height: f32,
    margin: f32,
    size: f32,
    gap: f32,
    color: Rgb,
    keep_together: bool,
    commands: Vec<Command>,
    title: Option<String>,
    creation_date: Option<OffsetDateTime>,
    footer: Option<Footer>,
}

fn positive(value: Option<&Value>, maximum: f64) -> Option<f32> {
    value
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite() && *number > 0.0 && *number <= maximum)
        .map(|number| number as f32)
}

fn offset(value: Option<&Value>) -> Option<f32> {
    value
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite() && *number >= 0.0 && *number <= MAXIMUM_OFFSET)
        .map(|number| number as f32)
}

fn color(value: Option<&Value>) -> Option<Rgb> {
    let parts = value?.as_array().filter(|parts| parts.len() == 3)?;
    let mut channels = [0f32; 3];

    for (channel, part) in channels.iter_mut().zip(parts) {
        *channel = part.as_f64().filter(|number| (0.0..=1.0).contains(number))? as f32;
    }

    Some(channels)
}

fn only_keys(value: &Map<String, Value>, keys: &[&str]) -> bool {
    value.keys().all(|key| keys.contains(&key.as_str()))
}

fn utf16_length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// An optional field that must pass `read` when it is present.
fn optional<T>(
    value: Option<&Value>,
    read: impl Fn(Option<&Value>) -> Option<T>,
) -> Result<Option<T>, ()> {
    match value {
        None => Ok(None),
        Some(_) => read(value).map(Some).ok_or(()),
    }
}

fn command(value: &Value, budget: &mut PixelBudget) -> Result<Command, String> {
    let invalid = || "Invalid visual flow command".to_string();
    let fields = value.as_object().ok_or_else(invalid)?;

    match fields.get("type").and_then(Value::as_str) {
        Some("text") => {
            let text = fields
                .get("text")
                .and_then(Value::as_str)
                .filter(|text| utf16_length(text) <= MAXIMUM_TEXT);

            let bold = match fields.get("font") {
                None => Some(false),
                Some(font) => match font.as_str() {
                    Some("regular") => Some(false),
                    Some("bold") => Some(true),
                    _ => None,
                },
            };

            let size = optional(fields.get("size"), |value| positive(value, MAXIMUM_FONT_SIZE));
            let gap = optional(fields.get("gap"), |value| positive(value, MAXIMUM_GAP));

            match (
                text,
                bold,
                size,
                gap,
                only_keys(fields, &["type", "text", "font", "size", "gap"]),
            ) {
                (Some(text), Some(bold), Ok(size), Ok(gap), true) => {
                    Ok(Command::Text { text: text.to_owned(), bold, size, gap })
                }
                _ => Err(invalid()),
            }
        }
        Some(kind @ ("space" | "reserve")) => {
            let amount = offset(fields.get("amount"))
                .filter(|_| only_keys(fields, &["type", "amount"]))
                .ok_or_else(invalid)?;

            Ok(if kind == "space" { Command::Space(amount) } else { Command::Reserve(amount) })
        }
        Some("page") if only_keys(fields, &["type"]) => Ok(Command::Page),
        Some("image") => {
            let bytes = decode_base64(fields.get("src"))?;
            let maximum_height = positive(fields.get("maximumHeight"), MAXIMUM_OFFSET);
            let gap_before = offset(fields.get("gapBefore"));
            let gap_after = offset(fields.get("gapAfter"));
            let known =
                only_keys(fields, &["type", "src", "maximumHeight", "gapBefore", "gapAfter"]);

            match (maximum_height, gap_before, gap_after, known) {
                (Some(maximum_height), Some(gap_before), Some(gap_after), true) => {
                    Ok(Command::Image {
                        picture: budget.admit(bytes)?,
                        maximum_height,
                        gap_before,
                        gap_after,
                    })
                }
                _ => Err(invalid()),
            }
        }
        _ => Err(invalid()),
    }
}

fn validate(value: Option<&Value>, limits: &Limits) -> Result<Flow, String> {
    let flow = value.and_then(Value::as_object).ok_or("Invalid visual flow")?;

    let (Some(page), Some(defaults)) = (
        flow.get("page").and_then(Value::as_object),
        flow.get("defaults").and_then(Value::as_object),
    ) else {
        return Err("Invalid visual flow dimensions".into());
    };

    let invalid_style = || "Invalid visual flow style".to_string();
    let width = positive(page.get("width"), MAXIMUM_PAGE_SIDE).ok_or_else(invalid_style)?;
    let height = positive(page.get("height"), MAXIMUM_PAGE_SIDE).ok_or_else(invalid_style)?;
    let margin = positive(page.get("margin"), MAXIMUM_OFFSET).ok_or_else(invalid_style)?;
    let size = positive(defaults.get("size"), MAXIMUM_FONT_SIZE).ok_or_else(invalid_style)?;
    let gap = positive(defaults.get("gap"), MAXIMUM_GAP).ok_or_else(invalid_style)?;
    let default_color = optional(defaults.get("color"), color).map_err(|()| invalid_style())?;
    let keep_together =
        optional(defaults.get("keepTogether"), |value| value.and_then(Value::as_bool))
            .map_err(|()| invalid_style())?;

    let valid = margin * 2.0 < width
        && margin * 2.0 < height
        && only_keys(page, &["width", "height", "margin"])
        && only_keys(defaults, &["size", "gap", "color", "keepTogether"]);

    if !valid {
        return Err(invalid_style());
    }

    let list = flow
        .get("commands")
        .and_then(Value::as_array)
        .filter(|list| list.len() <= limits.maximum_nodes)
        .ok_or("Flow command budget exceeded")?;
    let mut budget = PixelBudget::new(limits.maximum_pixels);
    let mut commands = Vec::with_capacity(list.len());

    for item in list {
        commands.push(command(item, &mut budget)?);
    }

    let title = optional(flow.get("title"), |value| {
        value
            .and_then(Value::as_str)
            .filter(|title| utf16_length(title) <= MAXIMUM_SHORT_TEXT)
            .map(str::to_owned)
    })
    .map_err(|()| "Invalid document title")?;

    let creation_date = optional(flow.get("creationDate"), |value| {
        value.and_then(Value::as_str).and_then(dates::parse)
    })
    .map_err(|()| "Invalid document timestamp")?;

    let footer = optional(flow.get("footer"), |value| {
        let footer = value.and_then(Value::as_object)?;
        let text = footer
            .get("text")
            .and_then(Value::as_str)
            .filter(|text| utf16_length(text) <= MAXIMUM_SHORT_TEXT)?;

        if !only_keys(footer, &["text", "x", "y", "size", "color"]) {
            return None;
        }

        Some(Footer {
            text: text.to_owned(),
            x: offset(footer.get("x"))?,
            y: offset(footer.get("y"))?,
            size: positive(footer.get("size"), MAXIMUM_FONT_SIZE)?,
            color: color(footer.get("color"))?,
        })
    })
    .map_err(|()| "Invalid document footer")?;

    if !only_keys(flow, &["page", "defaults", "commands", "title", "creationDate", "footer"]) {
        return Err("Unknown flow property".into());
    }

    Ok(Flow {
        width,
        height,
        margin,
        size,
        gap,
        color: default_color.unwrap_or([0.0; 3]),
        keep_together: keep_together.unwrap_or(true),
        commands,
        title,
        creation_date,
        footer,
    })
}

/// The characters JavaScript's `\s` matches, which is what the flow splits words on.
fn is_space(character: char) -> bool {
    matches!(
        character,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// Greedy wrapping by measured width; a word wider than the line keeps a line of its own.
fn wrap(text: &str, face: FaceId, size: f32, maximum_width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();

    for word in text.split(is_space).filter(|word| !word.is_empty()) {
        let candidate =
            if current.is_empty() { word.to_owned() } else { format!("{current} {word}") };

        if measure(&candidate, face, size) <= maximum_width {
            current = candidate;
        } else {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }

            current = word.to_owned();
        }
    }

    if !current.is_empty() {
        lines.push(current);
    }

    lines
}

enum Mark {
    Text { text: String, face: FaceId, size: f32, x: f32, y: f32, color: Rgb },
    Image { picture: Arc<Picture>, x: f32, y: f32, width: f32, height: f32 },
}

fn ink(color: Rgb) -> Fill {
    let channel = |value: f32| (value * 255.0).round() as u8;

    Fill {
        paint: rgb::Color::new(channel(color[0]), channel(color[1]), channel(color[2])).into(),
        opacity: NormalizedF32::ONE,
        rule: FillRule::NonZero,
    }
}

pub fn draw_flow(
    flow: Option<&Value>,
    append_pdfs: Option<&Value>,
    limits: &Limits,
) -> Result<Vec<u8>, String> {
    let flow = validate(flow, limits)?;

    let appended = match append_pdfs {
        None | Some(Value::Null) => Vec::new(),
        Some(_) => read_pdf_list(append_pdfs, limits)?,
    };

    let Flow { width, height, margin, .. } = flow;
    let maximum_width = width - margin * 2.0;
    let maximum_height = height - margin * 2.0;
    let mut pages: Vec<Vec<Mark>> = vec![Vec::new()];
    let mut y = height - margin;

    let next_page = |pages: &mut Vec<Vec<Mark>>, y: &mut f32| {
        if pages.len() >= limits.maximum_pages {
            return Err("Drawn PDF page budget exceeded".to_string());
        }

        pages.push(Vec::new());
        *y = height - margin;

        Ok(())
    };

    for command in &flow.commands {
        match command {
            Command::Page => next_page(&mut pages, &mut y)?,
            Command::Space(amount) => y -= amount,
            Command::Reserve(amount) => {
                if *amount > maximum_height {
                    return Err("Unrenderable reserved space".into());
                }

                if y - amount < margin {
                    next_page(&mut pages, &mut y)?;
                }
            }
            Command::Text { text, bold, size, gap } => {
                let face = if *bold { ARCHIVO_SEMIBOLD } else { ARCHIVO_REGULAR };
                let size = size.unwrap_or(flow.size);
                let gap = gap.unwrap_or(flow.gap);
                let lines = wrap(text, face, size, maximum_width);
                let block = lines.len() as f32 * gap;

                if flow.keep_together && block <= maximum_height && y - block < margin {
                    next_page(&mut pages, &mut y)?;
                }

                for line in lines {
                    if y < margin {
                        next_page(&mut pages, &mut y)?;
                    }

                    let page = pages.last_mut().expect("a flow always has a page");

                    page.push(Mark::Text {
                        text: line,
                        face,
                        size,
                        x: margin,
                        y,
                        color: flow.color,
                    });
                    y -= gap;
                }
            }
            Command::Image { picture, maximum_height: tallest, gap_before, gap_after } => {
                let scale = (maximum_width / picture.width).min(tallest / picture.height);
                let (image_width, image_height) = (picture.width * scale, picture.height * scale);
                let required = image_height + gap_before;

                if required > maximum_height {
                    return Err("Unrenderable image dimensions".into());
                }

                if y - required < margin {
                    next_page(&mut pages, &mut y)?;
                }

                y -= required;

                let page = pages.last_mut().expect("a flow always has a page");

                page.push(Mark::Image {
                    picture: picture.clone(),
                    x: margin,
                    y,
                    width: image_width,
                    height: image_height,
                });
                y -= gap_after;
            }
        }
    }

    let total_pages = pages.len();

    if let Some(footer) = &flow.footer {
        for (index, page) in pages.iter_mut().enumerate() {
            let text = footer
                .text
                .replace("{pageNumber}", &(index + 1).to_string())
                .replace("{totalPages}", &total_pages.to_string());

            page.push(Mark::Text {
                text,
                face: ARCHIVO_REGULAR,
                size: footer.size,
                x: footer.x,
                y: footer.y,
                color: footer.color,
            });
        }
    }

    let bytes = write(&flow, &pages)?;

    if appended.is_empty() {
        return Ok(bytes);
    }

    let mut documents = Vec::with_capacity(appended.len() + 1);

    documents.push(bytes);
    documents.extend(appended);

    merge_documents(&documents, limits)
}

fn write(flow: &Flow, pages: &[Vec<Mark>]) -> Result<Vec<u8>, String> {
    let fonts = fonts();
    let mut document = PdfDocument::new();
    let mut glyphs = Vec::new();

    for marks in pages {
        let settings = PageSettings::from_wh(flow.width, flow.height).ok_or("Invalid page size")?;
        let mut page = document.start_page_with(settings);
        let mut surface = page.surface();

        for mark in marks {
            // Krilla counts down from the top edge; the flow counts up from the bottom one.
            match mark {
                Mark::Text { text, face, size, x, y, color } => {
                    surface.set_fill(Some(ink(*color)));
                    let face = fonts.face(*face);
                    face.flow_glyphs(text, &mut glyphs);
                    surface.draw_glyphs(
                        Point::from_xy(*x, flow.height - y),
                        &glyphs,
                        face.font.clone(),
                        text,
                        *size,
                        false,
                    );
                }
                Mark::Image { picture, x, y, width, height } => {
                    let Some((transform, size)) =
                        picture.placement(*x, flow.height - y - height, *width, *height)
                    else {
                        continue;
                    };

                    surface.push_transform(&transform);
                    surface.draw_image(picture.image.clone(), size);
                    surface.pop();
                }
            }
        }

        surface.finish();
        page.finish();
    }

    let mut metadata = Metadata::new().producer(format!("Pressjet {}", env!("CARGO_PKG_VERSION")));

    if let Some(title) = &flow.title {
        metadata = metadata.title(title.clone());
    }

    if let Some(moment) = flow.creation_date {
        let date = DateTime::new(moment.year() as u16)
            .month(u8::from(moment.month()))
            .day(moment.day())
            .hour(moment.hour())
            .minute(moment.minute())
            .second(moment.second())
            .utc_offset_hour(0)
            .utc_offset_minute(0);

        metadata = metadata.creation_date(date);
    }

    document.set_metadata(metadata);
    document.finish().map_err(|_| "The PDF could not be written".to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{draw_flow, wrap};
    use crate::fonts::ARCHIVO_REGULAR;
    use crate::layout::text::measure;
    use crate::limits::Limits;

    const LIMITS: Limits = Limits {
        maximum_pages: 8,
        maximum_pixels: 2_000_000,
        maximum_nodes: 1_000,
        maximum_response_bytes: 1 << 24,
    };

    fn flow(commands: Value) -> Value {
        json!({ "page": { "width": 200, "height": 300, "margin": 20 }, "defaults": { "size": 12, "gap": 18 }, "commands": commands })
    }

    fn page_count(pdf: &[u8]) -> usize {
        lopdf::Document::load_mem(pdf).expect("a readable PDF").get_pages().len()
    }

    #[test]
    fn wraps_by_measured_width_on_any_whitespace() {
        let lines = wrap("Confirmación  de\tentrega José\nGarcía", ARCHIVO_REGULAR, 12.0, 100.0);

        assert!(lines.len() > 1);
        assert_eq!(lines.join(" "), "Confirmación de entrega José García");
        assert!(lines.iter().all(|line| measure(line, ARCHIVO_REGULAR, 12.0) <= 100.0));
        assert!(wrap("   ", ARCHIVO_REGULAR, 12.0, 100.0).is_empty());
    }

    #[test]
    fn flows_text_over_pages_and_numbers_them() {
        let mut document = flow(
            json!([{ "type": "text", "font": "bold", "text": "Confirmación de entrega José García ".repeat(20) }]),
        );

        document["footer"] = json!({ "text": "Page {pageNumber} of {totalPages}", "x": 20, "y": 8, "size": 8, "color": [0, 0, 0] });
        document["title"] = json!("Flow");
        document["creationDate"] = json!("2026-11-03T12:00:00.000Z");

        let pdf = draw_flow(Some(&document), None, &LIMITS).expect("a drawn PDF");

        assert!(page_count(&pdf) > 1);
    }

    #[test]
    fn appends_documents_after_the_drawn_pages() {
        let appendix =
            draw_flow(Some(&flow(json!([{ "type": "text", "text": "Appendix" }]))), None, &LIMITS)
                .expect("a drawn PDF");
        let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &appendix);
        let pdf =
            draw_flow(Some(&flow(json!([{ "type": "page" }]))), Some(&json!([encoded])), &LIMITS)
                .expect("a drawn PDF");

        assert_eq!(page_count(&pdf), 3);
    }

    #[test]
    fn refuses_what_it_cannot_draw() {
        let refused = |document: Value| draw_flow(Some(&document), None, &LIMITS).is_err();
        let image = |src: &str| json!([{ "type": "image", "src": src, "maximumHeight": 100, "gapBefore": 0, "gapAfter": 0 }]);
        let mut unknown = flow(json!([]));

        unknown["script"] = json!("x");

        assert!(refused(flow(json!(
            (0..LIMITS.maximum_pages).map(|_| json!({ "type": "page" })).collect::<Vec<_>>()
        ))));
        assert!(refused(flow(image("http://127.0.0.1/private"))));
        assert!(refused(flow(json!([{ "type": "reserve", "amount": 261 }]))));
        assert!(refused(flow(json!([{ "type": "text", "text": "x", "color": "red" }]))));
        assert!(refused(flow(json!([{ "type": "text", "text": "x", "size": 0 }]))));
        assert!(refused(
            json!({ "page": { "width": 200, "height": 300, "margin": 100 }, "defaults": { "size": 12, "gap": 18 }, "commands": [] })
        ));
        assert!(refused(unknown));
        assert!(!refused(flow(json!([]))));
    }
}
