//! Line and area charts over categories, and scatter charts over two value axes.

use super::{
    AXIS_COLOR, Align, Chart, Drawing, GAP, Kind, Label, Margins, Rect, Refusal, ValueAxis,
    bottom_categories, bottom_ticks, category_room, grid, left_ticks, refuse, units, value_text,
    vertical_plot,
};

/// Lines over at most this many places mark each point with a dot.
const MARKED: usize = 50;
/// The radius of a line's dots and of a scatter chart's, in points.
const MARK: f64 = 2.0;
const DOT: f64 = 2.5;
const LINE_WIDTH: f64 = 1.5;

/// A path through `points`: a move, then lines, the command written once.
fn polyline(points: impl IntoIterator<Item = (f64, f64)>) -> String {
    let mut path = String::new();

    for (index, (x, y)) in points.into_iter().enumerate() {
        let command = match index {
            0 => "M",
            1 => "L",
            _ => " ",
        };

        path.push_str(&format!("{command}{} {}", units(x), units(y)));
    }

    path
}

/// Round dots of `radius` in `color` at `points`: each a line one hundredth of a point long with
/// round caps, two path segments where a circle takes five.
fn dots(
    points: impl IntoIterator<Item = (f64, f64)>,
    radius: f64,
    color: &str,
    opacity: &str,
) -> String {
    let path: String =
        points.into_iter().map(|(x, y)| format!("M{} {}h1", units(x), units(y))).collect();

    format!(
        "<path fill=\"none\" stroke=\"{color}\" stroke-opacity=\"{opacity}\" stroke-width=\"{}\" stroke-linecap=\"round\" d=\"{path}\"/>",
        2 * units(radius)
    )
}

pub(super) fn draw(chart: &Chart, area: Rect, drawing: &mut Drawing) -> Result<(), Refusal> {
    let count = chart.positions();
    let filled = chart.kind == Kind::Area;
    // The value each series reaches at each place: stacked, on top of the series before it.
    let mut running = vec![0.0; count];
    let mut tops = Vec::with_capacity(chart.series.len());

    for series in &chart.series {
        let row: Vec<f64> = series
            .values
            .iter()
            .zip(&mut running)
            .map(|(value, sum)| {
                if chart.stacked {
                    *sum += value;
                    *sum
                } else {
                    *value
                }
            })
            .collect();

        if row.iter().any(|value| !value.is_finite()) {
            return refuse("/properties/series", "the values are too large to stack");
        }

        tops.push(row);
    }

    let low = tops.iter().flatten().copied().fold(f64::INFINITY, f64::min);
    let high = tops.iter().flatten().copied().fold(f64::NEG_INFINITY, f64::max);
    let axis = ValueAxis::new(chart, low, high, filled)?;
    let ticks = axis.tick_texts();
    let below = category_room(chart, drawing);
    let line = drawing.line_height();
    // Labels of several series would collide where their lines meet: one series only.
    let texts: Vec<Vec<String>> = if chart.value_labels && chart.series.len() == 1 {
        chart
            .series
            .iter()
            .map(|series| series.values.iter().map(|value| value_text(*value)).collect())
            .collect()
    } else {
        Vec::new()
    };
    let plain = vertical_plot(chart, drawing, area, &ticks, below, Margins::default())?;
    let labelled =
        !texts.is_empty() && plain.width / count as f64 >= drawing.widest(texts.iter().flatten());
    let margins = Margins { top: if labelled { line + GAP } else { 0.0 }, ..Margins::default() };
    let plot = vertical_plot(chart, drawing, area, &ticks, below, margins)?;
    let band = plot.width / count as f64;
    let x = |place: usize| plot.x + (place as f64 + 0.5) * band;
    let y = |value: f64| plot.bottom() - axis.position(value) * plot.height;

    grid(chart, drawing, plot, &axis, true);

    if filled && count > 1 {
        let zero = vec![0.0; count];

        for (index, (series, row)) in chart.series.iter().zip(&tops).enumerate() {
            let floor = if chart.stacked && index > 0 { &tops[index - 1] } else { &zero };
            let outline =
                row.iter().enumerate().map(|(place, value)| (x(place), y(*value))).chain(
                    floor.iter().enumerate().rev().map(|(place, value)| (x(place), y(*value))),
                );
            let opacity = if chart.stacked { "0.85" } else { "0.25" };

            drawing.shapes.push_str(&format!(
                "<path fill=\"{}\" fill-opacity=\"{opacity}\" d=\"{}Z\"/>",
                series.color,
                polyline(outline)
            ));
        }
    }

    for (series, row) in chart.series.iter().zip(&tops) {
        let color = &series.color;

        if count > 1 {
            let path = polyline(row.iter().enumerate().map(|(place, value)| (x(place), y(*value))));

            drawing.shapes.push_str(&format!(
                "<path fill=\"none\" stroke=\"{color}\" stroke-width=\"{}\" stroke-linejoin=\"round\" stroke-linecap=\"round\" d=\"{path}\"/>",
                units(LINE_WIDTH)
            ));
        }

        if count <= MARKED {
            let points = row.iter().enumerate().map(|(place, value)| (x(place), y(*value)));

            drawing.shapes.push_str(&dots(points, MARK, color, "1"));
        }
    }

    let base = if filled { y(0.0) } else { plot.bottom() };

    drawing.lines(&[(plot.x, base, plot.right(), base)], AXIS_COLOR, 0.75);
    left_ticks(chart, drawing, area, plot, &axis);
    bottom_categories(chart, drawing, area, plot, plot.bottom());

    if labelled {
        for (row, texts) in tops.iter().zip(&texts) {
            for (place, (value, text)) in row.iter().zip(texts).enumerate() {
                let rect = Rect {
                    x: x(place) - band / 2.0,
                    y: y(*value) - line - GAP,
                    width: band,
                    height: line,
                };

                drawing.label(Label::line(text.clone(), rect, Align::Center));
            }
        }
    }

    Ok(())
}

pub(super) fn scatter(chart: &Chart, area: Rect, drawing: &mut Drawing) -> Result<(), Refusal> {
    let all = || chart.points.iter().flat_map(|series| series.values.iter().copied());
    let (x_low, x_high) = all()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), (x, _)| (low.min(x), high.max(x)));
    let (y_low, y_high) = all()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), (_, y)| (low.min(y), high.max(y)));
    let across = ValueAxis::free(x_low, x_high);
    let axis = ValueAxis::new(chart, y_low, y_high, false)?;
    let ticks = axis.tick_texts();
    let line = drawing.line_height();
    // The last label under the plot is centered on its right edge.
    let overhang = across.tick_texts().last().map_or(0.0, |text| drawing.text_width(text) / 2.0);
    let margins = Margins { right: overhang, ..Margins::default() };
    let plot = vertical_plot(chart, drawing, area, &ticks, line + GAP, margins)?;
    let x = |value: f64| plot.x + across.position(value) * plot.width;
    let y = |value: f64| plot.bottom() - axis.position(value) * plot.height;

    grid(chart, drawing, plot, &axis, true);
    grid(chart, drawing, plot, &across, false);

    for series in &chart.points {
        if series.values.is_empty() {
            continue;
        }

        let points = series.values.iter().map(|(px, py)| (x(*px), y(*py)));

        drawing.shapes.push_str(&dots(points, DOT, &series.color, "0.85"));
    }

    drawing.lines(&[(plot.x, plot.bottom(), plot.right(), plot.bottom())], AXIS_COLOR, 0.75);
    left_ticks(chart, drawing, area, plot, &axis);
    bottom_ticks(drawing, area, plot, &across);

    Ok(())
}
