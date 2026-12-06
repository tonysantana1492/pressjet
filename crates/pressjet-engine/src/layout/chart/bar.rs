//! Bar charts: vertical or horizontal, side by side or stacked, from a drawn zero line.

use super::{
    AXIS_COLOR, Align, Chart, Drawing, GAP, INSIDE_COLOR, Label, Margins, Rect, Refusal, ValueAxis,
    bottom_categories, bottom_ticks, category_room, fits, grid, left_categories, left_ticks,
    refuse, title_room, units, value_text, vertical_plot,
};

/// Up to this many bars are drawn as one `rect` each; more as one `path` per series, so the
/// largest chart (2,000 bars) stays within the SVG element budget.
const MAXIMUM_RECTANGLES: usize = 1_000;
/// The share of its band a category's bars fill side by side, and a stacked bar.
const FILL: f64 = 0.8;
const STACKED_FILL: f64 = 0.6;

/// One bar, or one segment of a stacked bar: from one value to another at a place.
struct Bar {
    series: usize,
    position: usize,
    from: f64,
    to: f64,
    value: f64,
}

/// The bars in series order. Stacked, positive values rise from the top of those before them
/// and negative ones hang from the bottom.
fn bars(chart: &Chart) -> Result<Vec<Bar>, Refusal> {
    let count = chart.positions();
    let mut above = vec![0.0; count];
    let mut below = vec![0.0; count];
    let mut bars = Vec::with_capacity(count * chart.series.len());

    for (series, entry) in chart.series.iter().enumerate() {
        for (position, value) in entry.values.iter().copied().enumerate() {
            let stack = if value >= 0.0 { &mut above[position] } else { &mut below[position] };
            let from = if chart.stacked { *stack } else { 0.0 };
            let to = from + value;

            if !to.is_finite() {
                return refuse("/properties/series", "the values are too large to stack");
            }

            if chart.stacked {
                *stack = to;
            }

            bars.push(Bar { series, position, from, to, value });
        }
    }

    Ok(bars)
}

/// Where a bar sits across its band: its offset from the band's start and its thickness.
fn slot(chart: &Chart, bar: &Bar, band: f64) -> (f64, f64) {
    let start = bar.position as f64 * band;

    if chart.stacked {
        let thickness = band * STACKED_FILL;

        (start + (band - thickness) / 2.0, thickness)
    } else {
        let thickness = band * FILL / chart.series.len() as f64;

        (start + band * (1.0 - FILL) / 2.0 + bar.series as f64 * thickness, thickness)
    }
}

pub(super) fn draw(chart: &Chart, area: Rect, drawing: &mut Drawing) -> Result<(), Refusal> {
    let bars = bars(chart)?;
    let low = bars.iter().map(|bar| bar.from.min(bar.to)).fold(0.0, f64::min);
    let high = bars.iter().map(|bar| bar.from.max(bar.to)).fold(0.0, f64::max);
    let axis = ValueAxis::new(chart, low, high, true)?;
    let texts: Vec<String> = if chart.value_labels {
        bars.iter().map(|bar| value_text(bar.value)).collect()
    } else {
        Vec::new()
    };

    if chart.horizontal {
        horizontal(chart, area, drawing, &bars, &axis, &texts, (low, high))
    } else {
        vertical(chart, area, drawing, &bars, &axis, &texts, (low, high))
    }
}

fn vertical(
    chart: &Chart,
    area: Rect,
    drawing: &mut Drawing,
    bars: &[Bar],
    axis: &ValueAxis,
    texts: &[String],
    (low, high): (f64, f64),
) -> Result<(), Refusal> {
    let ticks = axis.tick_texts();
    let below = category_room(chart, drawing);
    let line = drawing.line_height();
    let count = chart.positions() as f64;
    let plain = vertical_plot(chart, drawing, area, &ticks, below, Margins::default())?;
    // Labels past the bars' ends get the width of a bar's share of the band.
    let share = plain.width / count / chart.series.len() as f64;
    let outside = !chart.stacked && !texts.is_empty() && share >= drawing.widest(texts);
    let margins = Margins {
        top: if outside && high > 0.0 { line } else { 0.0 },
        bottom: if outside && low < 0.0 { line } else { 0.0 },
        ..Margins::default()
    };
    let plot = vertical_plot(chart, drawing, area, &ticks, below, margins)?;
    let band = plot.width / count;
    let y = |value: f64| plot.bottom() - axis.position(value) * plot.height;
    let rects: Vec<Rect> = bars
        .iter()
        .map(|bar| {
            let (offset, thickness) = slot(chart, bar, band);
            let (from, to) = (y(bar.from), y(bar.to));

            Rect {
                x: plot.x + offset,
                y: from.min(to),
                width: thickness,
                height: (from - to).abs(),
            }
        })
        .collect();

    grid(chart, drawing, plot, axis, true);
    shapes(chart, drawing, bars, &rects);

    let zero = y(0.0);

    drawing.lines(&[(plot.x, zero, plot.right(), zero)], AXIS_COLOR, 0.75);
    left_ticks(chart, drawing, area, plot, axis);
    bottom_categories(chart, drawing, area, plot, plot.bottom() + margins.bottom);

    for ((bar, rect), text) in bars.iter().zip(&rects).zip(texts) {
        if outside {
            let width = band / chart.series.len() as f64;
            let x = rect.x + rect.width / 2.0 - width / 2.0;
            let top = if bar.value >= 0.0 { rect.y - line } else { rect.bottom() };
            let rect = Rect { x, y: top, width, height: line };

            drawing.label(Label::line(text.clone(), rect, Align::Center));
        } else if chart.stacked && rect.height >= line && rect.width >= drawing.text_width(text) {
            inside(drawing, text, *rect);
        }
    }

    Ok(())
}

fn horizontal(
    chart: &Chart,
    area: Rect,
    drawing: &mut Drawing,
    bars: &[Bar],
    axis: &ValueAxis,
    texts: &[String],
    (low, high): (f64, f64),
) -> Result<(), Refusal> {
    let ticks = axis.tick_texts();
    let line = drawing.line_height();
    let count = chart.positions() as f64;
    let column = match &chart.categories {
        Some(categories) if !categories.is_empty() => {
            (drawing.widest(categories) + GAP).clamp(3.0 * drawing.font_size, area.width * 0.35)
        }
        _ => 0.0,
    };
    // The last tick label is centered on the plot's right edge.
    let overhang = ticks.last().map_or(0.0, |text| drawing.text_width(text) / 2.0);
    let below = line + GAP + title_room(chart, drawing);
    let plot = |margins: Margins| {
        let left = area.x + column + margins.left;
        let top = area.y + GAP;

        fits(Rect {
            x: left,
            y: top,
            width: area.right() - overhang - margins.right - left,
            height: area.bottom() - below - top,
        })
    };
    let plain = plot(Margins::default())?;
    let share = plain.height / count / chart.series.len() as f64;
    let widest = drawing.widest(texts);
    let outside = !chart.stacked && !texts.is_empty() && share >= line;
    let margins = Margins {
        right: if outside && high > 0.0 { widest + GAP } else { 0.0 },
        left: if outside && low < 0.0 { widest + GAP } else { 0.0 },
        ..Margins::default()
    };
    let plot = plot(margins)?;
    let band = plot.height / count;
    let x = |value: f64| plot.x + axis.position(value) * plot.width;
    let rects: Vec<Rect> = bars
        .iter()
        .map(|bar| {
            let (offset, thickness) = slot(chart, bar, band);
            let (from, to) = (x(bar.from), x(bar.to));

            Rect {
                x: from.min(to),
                y: plot.y + offset,
                width: (from - to).abs(),
                height: thickness,
            }
        })
        .collect();

    grid(chart, drawing, plot, axis, false);
    shapes(chart, drawing, bars, &rects);

    let zero = x(0.0);

    drawing.lines(&[(zero, plot.y, zero, plot.bottom())], AXIS_COLOR, 0.75);
    bottom_ticks(drawing, area, plot, axis);

    if let Some(title) = &chart.axis.title {
        let rect = Rect {
            x: plot.x,
            y: plot.bottom() + GAP + line + GAP,
            width: plot.width,
            height: line,
        };

        drawing.label(Label::line(title.clone(), rect, Align::Center));
    }

    left_categories(chart, drawing, area, plot, column);

    for ((bar, rect), text) in bars.iter().zip(&rects).zip(texts) {
        if outside {
            let height = band / chart.series.len() as f64;
            let y = rect.y + rect.height / 2.0 - height / 2.0;
            let (x, align) = if bar.value >= 0.0 {
                (rect.right() + GAP, Align::Left)
            } else {
                (rect.x - GAP - widest, Align::Right)
            };
            let rect = Rect { x, y, width: widest, height };

            drawing.label(Label { middle: true, ..Label::line(text.clone(), rect, align) });
        } else if chart.stacked && rect.height >= line && rect.width >= drawing.text_width(text) {
            inside(drawing, text, *rect);
        }
    }

    Ok(())
}

/// A value label centered on its bar segment, in white.
fn inside(drawing: &mut Drawing, text: &str, rect: Rect) {
    drawing.label(Label {
        text: text.to_owned(),
        rect,
        align: Align::Center,
        lines: 1,
        middle: true,
        color: Some(INSIDE_COLOR),
    });
}

/// The bars, one group or path per series in its color: `rect` elements up to
/// [`MAXIMUM_RECTANGLES`], else each bar a subpath of four lines. A bar with no length draws
/// nothing.
fn shapes(chart: &Chart, drawing: &mut Drawing, bars: &[Bar], rects: &[Rect]) {
    let paths = bars.len() > MAXIMUM_RECTANGLES;

    for (series, entry) in chart.series.iter().enumerate() {
        let mut body = String::new();

        for (_, rect) in bars.iter().zip(rects).filter(|(bar, _)| bar.series == series) {
            let (left, top) = (units(rect.x), units(rect.y));
            let (right, bottom) = (units(rect.right()), units(rect.bottom()));

            if right <= left || bottom <= top {
                continue;
            }

            if paths {
                body.push_str(&format!("M{left} {top}H{right}V{bottom}H{left}"));
            } else {
                body.push_str(&format!(
                    "<rect x=\"{left}\" y=\"{top}\" width=\"{}\" height=\"{}\"/>",
                    right - left,
                    bottom - top
                ));
            }
        }

        if body.is_empty() {
            continue;
        }

        let color = &entry.color;

        drawing.shapes.push_str(&if paths {
            format!("<path fill=\"{color}\" d=\"{body}\"/>")
        } else {
            format!("<g fill=\"{color}\">{body}</g>")
        });
    }
}
