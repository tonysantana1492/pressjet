//! Deterministic value scales and tick labels for charts.
//!
//! Nothing here reads a platform float formatter. Scales use only IEEE basic operations plus
//! `powi`, `log10` and `floor`; labels are built from integer digits, so the same data gives the
//! same text on every platform.

/// The most intervals a scale has between its first and last tick.
const MAX_INTERVALS: f64 = 8.0;
/// The most ticks `Scale::ticks` returns, whatever a hand-built scale holds.
const MAX_TICKS: usize = 1001;
/// The most decimals a label shows.
const MAX_DECIMALS: i32 = 15;
/// The decimal exponents of a step stay in this range, so a power of ten is finite and non-zero
/// and `5 * 10^307` still fits a float.
const EXPONENT_RANGE: (i32, i32) = (-300, 307);
/// The narrowest span a scale covers. Data closer together than this (down to a single
/// subnormal) is shown on a span of this size, so a step of `1`, `2` or `5` times a power of ten
/// stays representable.
const MINIMUM_SPAN: f64 = 1e-290;
/// The narrowest span a scale covers relative to its largest bound. Data closer together than
/// this, far from zero, is shown on a span of this size: below it a step would be finer than the
/// floats around the data, and its multiples could not be told apart.
const MINIMUM_RELATIVE_SPAN: f64 = 1e-13;
/// How far a quotient of a label's decimals may be from a whole number and still count as one
/// (binary noise).
const NOISE: f64 = 1e-9;
/// The mantissas of a step, smallest first: `m * 10^n`.
const MANTISSAS: [f64; 3] = [1.0, 2.0, 5.0];

/// A value axis. `minimum` and `maximum` are multiples of `step`, except that a bound is the data
/// itself where the multiple lies a few ULPs past it (data on a tick) or cannot be resolved
/// (far from zero), and a bound stops at `f64::MAX`.
pub(crate) struct Scale {
    pub minimum: f64,
    pub maximum: f64,
    pub step: f64,
}

impl Scale {
    /// A scale that contains `[low, high]` and zero when `include_zero`, with 4 to 9 ticks (at most
    /// 8 intervals) at `1`, `2` or `5` times a power of ten, for every finite input.
    ///
    /// The step is the smallest such number whose rounded-out bounds are at most 8 intervals
    /// apart; `minimum <= low` and `maximum >= high` always hold. A bound is the nearest multiple
    /// of the step outside the data, and data a few ULPs off a multiple counts as on it (`0.3` on a
    /// `0.1` step starts the axis at `0.3`, though `3 * 0.1` is a hair above it): the bound is then
    /// the data itself. Where the data sits so far from zero that a multiple of the step cannot be
    /// told from its neighbours, the bound is the data too.
    ///
    /// Flat data (`low == high`) is widened by half of its magnitude on each side, or to `[0, 1]`
    /// when it is zero, and a span under `1e-290`, or under `1e-13` of the largest bound, is
    /// widened to that size. Bounds stop at `f64::MAX`. Non-finite input is the caller's to refuse.
    pub(crate) fn nice(low: f64, high: f64, include_zero: bool) -> Scale {
        let (mut low, mut high) = if low <= high { (low, high) } else { (high, low) };
        if include_zero {
            low = low.min(0.0);
            high = high.max(0.0);
        }
        if low == high {
            if low == 0.0 {
                high = 1.0;
            } else {
                let pad = low.abs() * 0.5;
                low = (low - pad).max(-f64::MAX);
                high = (high + pad).min(f64::MAX);
            }
        }
        let narrowest = MINIMUM_SPAN.max(MINIMUM_RELATIVE_SPAN * low.abs().max(high.abs()));
        if high - low < narrowest {
            if low + narrowest <= f64::MAX {
                high = low + narrowest;
            } else {
                low = high - narrowest;
            }
        }
        // Half the span, which cannot overflow where the span itself can.
        let half_span = high * 0.5 - low * 0.5;
        let (lowest, highest) = EXPONENT_RANGE;
        let exponent =
            (half_span / 4.0).log10().floor().clamp(f64::from(lowest), f64::from(highest)) as i32;
        let mut step = (half_span * 2.0).min(f64::MAX);
        'search: for exponent in exponent - 1..=exponent + 3 {
            for mantissa in MANTISSAS {
                let candidate = mantissa * power_of_ten(exponent);
                if ceil_index(high, candidate) - floor_index(low, candidate) <= MAX_INTERVALS {
                    step = candidate;
                    break 'search;
                }
            }
        }
        let mut minimum = (floor_index(low, step) * step).max(-f64::MAX);
        let mut maximum = (ceil_index(high, step) * step).min(f64::MAX);
        if minimum > low {
            minimum = low;
        }
        if maximum < high {
            maximum = high;
        }
        // `+ 0.0` turns a negative zero into a positive one.
        Scale { minimum: minimum + 0.0, maximum: maximum + 0.0, step }
    }

    /// The tick values from `minimum` to `maximum`, each a whole number of steps from the first
    /// and strictly increasing, even where the span is larger than `f64::MAX`: the arithmetic runs
    /// on halves.
    pub(crate) fn ticks(&self) -> Vec<f64> {
        let half_step = self.step * 0.5;
        let intervals = (self.maximum * 0.5 - self.minimum * 0.5) / half_step;
        if intervals.is_nan() || intervals + NOISE < 1.0 {
            return vec![self.minimum];
        }
        let count = ((intervals + NOISE).floor() as usize).saturating_add(1).min(MAX_TICKS);
        (0..count)
            .map(|index| {
                let tick = (self.minimum * 0.5 + index as f64 * half_step) * 2.0;
                tick.clamp(self.minimum, self.maximum)
            })
            .collect()
    }

    /// `0.0` at `minimum` and `1.0` at `maximum`; a value outside the scale lands outside that
    /// range. Never `NaN`, even with bounds at `f64::MAX`.
    pub(crate) fn position(&self, value: f64) -> f32 {
        // Halves cannot overflow where the differences can.
        let span = self.maximum * 0.5 - self.minimum * 0.5;
        if span.is_nan() || span <= 0.0 {
            return 0.0;
        }
        let position = (value * 0.5 - self.minimum * 0.5) / span;
        if position.is_nan() { 0.0 } else { position as f32 }
    }
}

/// Ten to the power `exponent`, with the exponent kept in `EXPONENT_RANGE`.
fn power_of_ten(exponent: i32) -> f64 {
    10f64.powi(exponent.clamp(EXPONENT_RANGE.0, EXPONENT_RANGE.1))
}

/// How far past a value, in units of its magnitude, a multiple of the step may be and still count
/// as at it: a few ULPs, the noise of `3 * 0.1` against `0.3`.
const SLACK: f64 = 4.0 * f64::EPSILON;

/// The index of the greatest multiple of `step` that is not above `value`, or only a few ULPs
/// above it. A quotient is not trusted: it is checked against the product (`0.3 / 0.1` is
/// `2.9999999999999996`, `3 * 0.1` is `0.30000000000000004`, and both mean index 3 for `0.3`).
fn floor_index(value: f64, step: f64) -> f64 {
    let reach = value + value.abs() * SLACK;
    let mut index = (value / step).floor();
    for _ in 0..2 {
        if index * step > reach {
            index -= 1.0;
        } else if (index + 1.0) * step <= reach {
            index += 1.0;
        }
    }
    index
}

/// The index of the least multiple of `step` that is not below `value`, or only a few ULPs below
/// it, checked like `floor_index`.
fn ceil_index(value: f64, step: f64) -> f64 {
    let reach = value - value.abs() * SLACK;
    let mut index = (value / step).ceil();
    for _ in 0..2 {
        if index * step < reach {
            index += 1.0;
        } else if (index - 1.0) * step >= reach {
            index -= 1.0;
        }
    }
    index
}

/// The decimals a label shows: the fewest that represent `step` (0.1 gives 1, 0.25 gives 2, 20
/// gives 0), at most 15.
fn decimals(step: f64) -> i32 {
    let step = step.abs();
    (0..=MAX_DECIMALS)
        .find(|&places| {
            let scaled = step * 10f64.powi(places);
            // Relative to the scaled step, so a step under the noise never counts as a whole one.
            (scaled - scaled.round()).abs() <= NOISE * scaled
        })
        .unwrap_or(MAX_DECIMALS)
}

/// The text of a tick: `value` rounded half away from zero to the decimals of `step`, thousands
/// grouped with commas (`1250000` is "1,250,000", `0.25` with step `0.05` is "0.25"), and `-0`
/// shown as "0".
///
/// The rounded value is scaled to an integer and written as digits, never through a decimal float
/// formatter, so noise such as `0.30000000000000004` never shows. A value too large to scale (`inf` after the
/// multiplication) is shown without decimals.
pub(crate) fn label(value: f64, step: f64) -> String {
    places_label(value, decimals(step))
}

/// [`label`] with the decimals given rather than read from a step: `places` from 0 to 15.
pub(crate) fn places_label(value: f64, places: i32) -> String {
    let mut places = places.clamp(0, MAX_DECIMALS);
    let mut scaled = value.abs() * 10f64.powi(places);
    if !scaled.is_finite() {
        places = 0;
        scaled = value.abs();
    }
    // `round` is half away from zero, and a float this large is already a whole number.
    let rounded = scaled.round();
    let mut digits = integer_digits(rounded);
    let places = places as usize;
    if digits.len() <= places {
        digits.insert_str(0, &"0".repeat(places + 1 - digits.len()));
    }
    let (whole, fraction) = digits.split_at(digits.len() - places);
    let negative = value < 0.0 && rounded != 0.0;
    let mut text = String::with_capacity(digits.len() + digits.len() / 3 + 2);
    if negative {
        text.push('-');
    }
    for (index, digit) in whole.char_indices() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            text.push(',');
        }
        text.push(digit);
    }
    if places > 0 {
        text.push('.');
        text.push_str(fraction);
    }
    text
}

/// The decimal digits of a non-negative whole float. Below 2^53 the integer conversion is exact;
/// above it `{:.0}` writes the float's exact integer value, which does not depend on the platform.
fn integer_digits(whole: f64) -> String {
    if whole < 9.0e15 {
        return (whole as u64).to_string();
    }
    format!("{whole:.0}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_scales_use_round_steps() {
        let scale = Scale::nice(0.0, 87.0, true);
        assert_eq!((scale.minimum, scale.maximum, scale.step), (0.0, 100.0, 20.0));
        let scale = Scale::nice(-12.0, 31.0, true);
        assert_eq!((scale.minimum, scale.maximum, scale.step), (-20.0, 40.0, 10.0));
        assert_eq!(Scale::nice(0.0, 87.0, true).ticks(), vec![0.0, 20.0, 40.0, 60.0, 80.0, 100.0]);
    }

    #[test]
    fn flat_data_still_has_a_span() {
        let scale = Scale::nice(5.0, 5.0, false);
        assert!(scale.maximum > scale.minimum);
        let zero = Scale::nice(0.0, 0.0, true);
        assert_eq!((zero.minimum, zero.maximum), (0.0, 1.0));
    }

    #[test]
    fn labels_are_grouped_and_never_show_float_noise() {
        assert_eq!(label(1_250_000.0, 250_000.0), "1,250,000");
        assert_eq!(label(0.30000000000000004, 0.1), "0.3");
        assert_eq!(label(-20.0, 10.0), "-20");
    }

    #[test]
    fn extreme_magnitudes_terminate_with_a_usable_scale() {
        for (low, high) in [(0.0, 1e300), (-1e300, 1e300), (0.0, 1e-300), (1e-300, 2e-300)] {
            assert_usable(low, high, false);
        }
    }

    #[test]
    fn the_limits_of_the_float_range_give_a_scale() {
        let tiny = 5e-324;
        for (low, high) in [
            (-1e308, 1e308),
            (f64::MAX, f64::MAX),
            (-f64::MAX, f64::MAX),
            (tiny, tiny),
            (0.0, tiny),
            (-f64::MAX, -f64::MAX),
            (-tiny, tiny),
        ] {
            assert_usable(low, high, false);
            assert_usable(low, high, true);
        }
    }

    #[test]
    fn huge_spans_keep_four_to_nine_ticks() {
        for high in [1e301, 1e302, 1e305, 1e307, 1e308, f64::MAX] {
            assert_usable(0.0, high, true);
            assert_usable(-high, high, false);
        }
    }

    #[test]
    fn the_scale_contains_data_far_from_zero() {
        for (low, high) in [
            (999_999_999.6, 1_000_000_007.0),
            (1e12 + 0.4, 1e12 + 7.4),
            (1e15 + 0.5, 1e15 + 8.0),
            (0.3, 0.9),
        ] {
            let scale = assert_usable(low, high, false);
            assert!(scale.position(low) >= 0.0 && scale.position(high) <= 1.0);
        }
    }

    #[test]
    fn random_inputs_are_contained_and_have_four_to_nine_ticks() {
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        for round in 0..20_000 {
            let offset = [0.0, 1e3, 1e9, 1e12, 1e15][round % 5] * (random() * 2.0 - 1.0);
            let width = 10f64.powf(random() * 30.0 - 12.0);
            let low = offset + width * random();
            let high = low + width * random();
            assert_usable(low, high, round % 2 == 0);
        }
    }

    #[test]
    fn data_on_a_tick_gets_no_extra_step() {
        // Decimal literals in hundredths: the data is `cents / 100`, parsed as source code would.
        for (low, high) in [(30, 90), (30, 110), (70, 90), (270, 540)] {
            assert_no_extra_step(low, high);
        }
        for unit in [1, 10] {
            for start in 0..400 {
                for width in 3..60 {
                    assert_no_extra_step(start * unit, (start + width) * unit);
                }
            }
        }
    }

    #[test]
    fn ticks_stay_ordered_when_the_span_passes_the_float_range() {
        let scale = Scale::nice(-f64::MAX, f64::MAX, false);
        let ticks = scale.ticks();
        assert!(ticks.windows(2).all(|pair| pair[0] < pair[1]), "{ticks:?}");
        assert!((4..=9).contains(&ticks.len()), "{ticks:?}");
    }

    #[test]
    fn random_huge_inputs_keep_the_contract() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        for round in 0..20_000 {
            let scale = 10f64.powf(300.0 + random() * 8.25).min(f64::MAX);
            let low = scale * (random() * 2.0 - 1.0);
            let high = (low + scale * random()).min(f64::MAX);
            assert_usable(low, high, round % 2 == 0);
        }
    }

    /// Hundredths as the decimal literal a document would hold.
    fn decimal(hundredths: i64) -> f64 {
        format!("{}.{:02}", hundredths / 100, hundredths % 100).parse().expect("a decimal literal")
    }

    /// Where the data sits on a multiple of the step, the axis starts or ends there.
    fn assert_no_extra_step(low_hundredths: i64, high_hundredths: i64) {
        let (low, high) = (decimal(low_hundredths), decimal(high_hundredths));
        let scale = assert_usable(low, high, false);
        let step_hundredths = scale.step * 100.0;
        if (step_hundredths - step_hundredths.round()).abs() > 1e-6 {
            return;
        }
        let step_hundredths = step_hundredths.round() as i64;
        let context =
            format!("nice({low}, {high}) = {}..{} by {}", scale.minimum, scale.maximum, scale.step);
        if low_hundredths % step_hundredths == 0 {
            assert!(low - scale.minimum < scale.step * 1e-6, "{context}");
        }
        if high_hundredths % step_hundredths == 0 {
            assert!(scale.maximum - high < scale.step * 1e-6, "{context}");
        }
    }

    /// Checks the scale contract for finite input and returns the scale.
    fn assert_usable(low: f64, high: f64, include_zero: bool) -> Scale {
        let scale = Scale::nice(low, high, include_zero);
        let context = format!(
            "nice({low:e}, {high:e}, {include_zero}) = {:e}..{:e} by {:e}",
            scale.minimum, scale.maximum, scale.step
        );
        assert!(scale.step > 0.0 && scale.step.is_finite(), "{context}");
        assert!(scale.minimum.is_finite() && scale.maximum.is_finite(), "{context}");
        assert!(scale.minimum <= low && scale.maximum >= high, "{context}");
        let ticks = scale.ticks();
        assert!((4..=9).contains(&ticks.len()), "{context}: {} ticks", ticks.len());
        assert!(ticks.iter().all(|tick| tick.is_finite()), "{context}");
        assert!(ticks.windows(2).all(|pair| pair[0] < pair[1]), "{context}: ticks {ticks:?}");
        let _ = label(high, scale.step);
        for value in [low, high] {
            let position = scale.position(value);
            assert!((0.0..=1.0).contains(&position), "{context}: position {position}");
        }
        scale
    }
}
