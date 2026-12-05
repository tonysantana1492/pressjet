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
/// Decimal exponents of a step stay inside this range, so a power of ten is always finite and
/// non-zero.
const EXPONENT_LIMIT: i32 = 300;
/// How far a quotient may be from a whole number and still count as one (binary noise).
const NOISE: f64 = 1e-9;
/// The mantissas of a step, smallest first: `m * 10^n`.
const MANTISSAS: [f64; 3] = [1.0, 2.0, 5.0];

/// A value axis: `minimum` and `maximum` are multiples of `step`.
pub(crate) struct Scale {
    pub minimum: f64,
    pub maximum: f64,
    pub step: f64,
}

impl Scale {
    /// A scale that contains `[low, high]` and zero when `include_zero`, with at most 8 intervals
    /// of `1`, `2` or `5` times a power of ten.
    ///
    /// The step is the smallest such number whose rounded-out bounds are at most 8 intervals
    /// apart. Flat data (`low == high`) is widened by half of its magnitude on each side, or to
    /// `[0, 1]` when it is zero. The bounds contain the data to within a billionth of a step (a
    /// quotient that close to a whole number counts as one, so `0.3` starts a `0.1` scale at
    /// `0.30000000000000004`, not at `0.2`). Non-finite input is the caller's to refuse. Bounds that would
    /// pass `f64::MAX` stop there.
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
                low -= pad;
                high += pad;
            }
        }
        let span = high - low;
        let exponent = (span / MAX_INTERVALS).log10().floor() as i32;
        let mut step = span;
        'search: for exponent in exponent - 1..=exponent + 3 {
            for mantissa in MANTISSAS {
                let candidate = mantissa * power_of_ten(exponent);
                let first = floor_multiple(low / candidate);
                let last = ceil_multiple(high / candidate);
                if last - first <= MAX_INTERVALS {
                    step = candidate;
                    break 'search;
                }
            }
        }
        let minimum = (floor_multiple(low / step) * step).max(-f64::MAX);
        let maximum = (ceil_multiple(high / step) * step).min(f64::MAX);
        // `+ 0.0` turns a negative zero into a positive one.
        Scale { minimum: minimum + 0.0, maximum: maximum + 0.0, step }
    }

    /// The tick values from `minimum` to `maximum`, each a whole number of steps from `minimum`.
    pub(crate) fn ticks(&self) -> Vec<f64> {
        let intervals = (self.maximum - self.minimum) / self.step;
        if intervals.is_nan() || intervals < 1.0 {
            return vec![self.minimum];
        }
        let count = (intervals.round() as usize).saturating_add(1).min(MAX_TICKS);
        (0..count).map(|index| self.minimum + index as f64 * self.step).collect()
    }

    /// `0.0` at `minimum` and `1.0` at `maximum`; a value outside the scale lands outside that
    /// range.
    pub(crate) fn position(&self, value: f64) -> f32 {
        let span = self.maximum - self.minimum;
        if span.is_nan() || span <= 0.0 {
            return 0.0;
        }
        ((value - self.minimum) / span) as f32
    }
}

/// Ten to the power `exponent`, with the exponent kept in `[-300, 300]`.
fn power_of_ten(exponent: i32) -> f64 {
    10f64.powi(exponent.clamp(-EXPONENT_LIMIT, EXPONENT_LIMIT))
}

/// The whole number at or below `quotient`, counting one within binary noise of it as itself
/// (`0.3 / 0.1` is `2.9999999999999996` and means 3).
fn floor_multiple(quotient: f64) -> f64 {
    let nearest = quotient.round();
    if (quotient - nearest).abs() <= NOISE * nearest.abs().max(1.0) {
        nearest
    } else {
        quotient.floor()
    }
}

/// The whole number at or above `quotient`, with the same noise rule.
fn ceil_multiple(quotient: f64) -> f64 {
    let nearest = quotient.round();
    if (quotient - nearest).abs() <= NOISE * nearest.abs().max(1.0) {
        nearest
    } else {
        quotient.ceil()
    }
}

/// The decimals a label shows: the fewest that represent `step` (0.1 gives 1, 0.25 gives 2, 20
/// gives 0), at most 15.
fn decimals(step: f64) -> i32 {
    let step = step.abs();
    (0..=MAX_DECIMALS)
        .find(|&places| {
            let scaled = step * 10f64.powi(places);
            (scaled - scaled.round()).abs() <= NOISE * scaled.abs().max(1.0)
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
    let mut places = decimals(step);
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
            let scale = Scale::nice(low, high, false);
            assert!(scale.step > 0.0 && scale.step.is_finite());
            let slack = scale.step * 1e-9;
            assert!(scale.minimum <= low + slack && scale.maximum >= high - slack);
            assert!(scale.ticks().len() <= 1001);
            let _ = label(high, scale.step);
            let _ = scale.position(high);
        }
    }
}
