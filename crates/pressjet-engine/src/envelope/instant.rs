//! Instants with millisecond precision, written one way and read in any RFC 3339 spelling.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

const MILLIS_PER_DAY: i64 = 86_400_000;
/// 9999-12-31T23:59:59.999Z
const LAST_MILLIS: i64 = 253_402_300_799_999;

/// A point in time as unix milliseconds, from 1970-01-01 to 9999-12-31 inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Instant(i64);

impl Instant {
    pub fn from_unix_millis(ms: i64) -> Option<Instant> {
        (0..=LAST_MILLIS).contains(&ms).then_some(Instant(ms))
    }

    pub fn unix_millis(self) -> i64 {
        self.0
    }

    /// Reads any RFC 3339 spelling. A fraction finer than a millisecond that is not zero is
    /// refused, so that every accepted text names exactly one instant.
    pub fn parse(text: &str) -> Option<Instant> {
        let parsed = OffsetDateTime::parse(text, &Rfc3339).ok()?;
        let nanos = parsed.unix_timestamp_nanos();
        if nanos % 1_000_000 != 0 {
            return None;
        }
        Instant::from_unix_millis(i64::try_from(nanos / 1_000_000).ok()?)
    }

    pub fn plus_days(self, days: i64) -> Option<Instant> {
        Instant::from_unix_millis(self.0.checked_add(days.checked_mul(MILLIS_PER_DAY)?)?)
    }
}

impl fmt::Display for Instant {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let moment = OffsetDateTime::from_unix_timestamp_nanos(i128::from(self.0) * 1_000_000)
            .map_err(|_| fmt::Error)?;
        write!(
            formatter,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            moment.year(),
            u8::from(moment.month()),
            moment.day(),
            moment.hour(),
            moment.minute(),
            moment.second(),
            moment.millisecond(),
        )
    }
}

impl Serialize for Instant {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Instant {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Instant, D::Error> {
        let text = String::deserialize(deserializer)?;
        Instant::parse(&text).ok_or_else(|| serde::de::Error::custom("invalid instant"))
    }
}
