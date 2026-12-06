//! Pie and donut charts: one series, a slice per category, clockwise from twelve o'clock.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::{
    Align, Chart, Drawing, GAP, INSIDE_COLOR, Kind, Label, PALETTE, Rect, Refusal, fits, refuse,
    units, value_text,
};

/// A donut's hole, as a share of its radius.
const HOLE: f64 = 0.6;
/// Where a pie's value labels sit, as a share of its radius.
const LABEL_RADIUS: f64 = 0.62;

pub(super) fn draw(chart: &Chart, area: Rect, drawing: &mut Drawing) -> Result<(), Refusal> {
    let name = chart.kind.name();
    let values = &chart.series[0].values;

    if values.iter().any(|value| *value < 0.0) {
        return refuse("", format!("a {name} cannot show a negative value"));
    }

    let total: f64 = values.iter().sum();

    if !total.is_finite() {
        return refuse("/properties/series/0/values", "the values are too large to add up");
    }
    if total <= 0.0 {
        return refuse("", format!("a {name} needs a positive total"));
    }

    let radius = area.width.min(area.height) / 2.0 - GAP;
    let (cx, cy) = (area.x + area.width / 2.0, area.y + area.height / 2.0);

    fits(Rect { x: cx - radius, y: cy - radius, width: 2.0 * radius, height: 2.0 * radius })?;

    let hole = if chart.kind == Kind::Donut { radius * HOLE } else { 0.0 };
    let point = |radius: f64, angle: f64| {
        format!("{} {}", units(cx + radius * angle.cos()), units(cy + radius * angle.sin()))
    };
    let (r, h) = (units(radius), units(hole));
    let line = drawing.line_height();
    let mut before = 0.0;

    for (index, value) in values.iter().copied().enumerate() {
        if value <= 0.0 {
            continue;
        }

        let color = PALETTE[index % PALETTE.len()];
        let share = value / total;
        // Angles grow clockwise on the page, whose y axis points down.
        let start = TAU * before / total - FRAC_PI_2;
        let end = TAU * (before + value) / total - FRAC_PI_2;

        before += value;

        if share >= 1.0 {
            // The one slice is the whole: a circle, or a ring drawn as a wide stroke.
            drawing.shapes.push_str(&if hole > 0.0 {
                format!(
                    "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{}\"/>",
                    units(cx),
                    units(cy),
                    units((radius + hole) / 2.0),
                    r - h
                )
            } else {
                format!("<circle cx=\"{}\" cy=\"{}\" r=\"{r}\" fill=\"{color}\"/>", units(cx), units(cy))
            });
        } else {
            // Each arc is drawn as two halves, so a slice just short of the whole, whose ends
            // round to the same hundredth, still has an arc to draw.
            let half = (start + end) / 2.0;
            let outer = format!(
                "{}A{r} {r} 0 0 1 {}A{r} {r} 0 0 1 {}",
                point(radius, start),
                point(radius, half),
                point(radius, end)
            );
            let path = if hole > 0.0 {
                format!(
                    "M{outer}L{}A{h} {h} 0 0 0 {}A{h} {h} 0 0 0 {}Z",
                    point(hole, end),
                    point(hole, half),
                    point(hole, start)
                )
            } else {
                format!("M{} {}L{outer}Z", units(cx), units(cy))
            };

            drawing.shapes.push_str(&format!(
                "<path fill=\"{color}\" stroke=\"#ffffff\" stroke-width=\"75\" stroke-linejoin=\"round\" d=\"{path}\"/>"
            ));
        }

        if chart.value_labels {
            let text = value_text(value);
            let width = drawing.text_width(&text);
            let along = if hole > 0.0 { (radius + hole) / 2.0 } else { radius * LABEL_RADIUS };
            let sweep = end - start;
            // The chord at the label's distance from the center must hold it, and a ring a line.
            let room = if sweep >= PI { 2.0 * along } else { 2.0 * along * (sweep / 2.0).sin() };

            if room >= width && radius - hole >= line {
                let middle = (start + end) / 2.0;
                let (x, y) = (cx + along * middle.cos(), cy + along * middle.sin());

                drawing.label(Label {
                    text,
                    rect: Rect { x: x - width / 2.0, y: y - line / 2.0, width, height: line },
                    align: Align::Center,
                    lines: 1,
                    middle: false,
                    color: Some(INSIDE_COLOR),
                });
            }
        }
    }

    Ok(())
}
