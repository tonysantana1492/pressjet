//! Serialization helpers shared by validation reports.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serializer;

/// RFC 3339 UTC with second precision.
pub fn format_time(time: SystemTime) -> String {
    let seconds =
        time.duration_since(UNIX_EPOCH).map(|duration| duration.as_secs()).unwrap_or_default();
    match der::DateTime::from_unix_duration(std::time::Duration::from_secs(seconds)) {
        Ok(date) => format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            date.year(),
            date.month(),
            date.day(),
            date.hour(),
            date.minutes(),
            date.seconds()
        ),
        Err(_) => "invalid".into(),
    }
}

pub fn serialize_time<S: Serializer>(time: &SystemTime, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&format_time(*time))
}

pub fn serialize_optional_time<S: Serializer>(
    time: &Option<SystemTime>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match time {
        Some(time) => serializer.serialize_str(&format_time(*time)),
        None => serializer.serialize_none(),
    }
}
