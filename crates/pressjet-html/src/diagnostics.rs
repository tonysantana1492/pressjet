//! What the compiler noticed: CSS it ignored, resources it could not find, fonts it replaced.
//! The entries have the shape of the layout report's diagnostics, without a JSON Pointer.

use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub code: &'static str,
    pub severity: Severity,
    pub message: String,
    pub fix: String,
}

#[derive(Default, Debug)]
pub struct Diagnostics {
    pub list: Vec<Diagnostic>,
}

/// At most this many entries of each severity, so a long document with one repeated problem stays
/// readable; warnings never crowd out an error.
const MAXIMUM: usize = 100;

/// Errors kept past [`MAXIMUM`]: they decide how a refusal is answered (a limit rather than an
/// invalid document).
const ALWAYS_KEPT: [&str; 1] = ["html_too_large"];

impl Diagnostics {
    fn add(&mut self, code: &'static str, severity: Severity, message: String, fix: &str) {
        let full = self.list.iter().filter(|entry| entry.severity == severity).count() >= MAXIMUM;
        let kept = severity == Severity::Error && ALWAYS_KEPT.contains(&code);

        if (full && !kept)
            || self.list.iter().any(|entry| entry.code == code && entry.message == message)
        {
            return;
        }

        self.list.push(Diagnostic { code, severity, message, fix: fix.to_owned() });
    }

    pub fn warn(&mut self, code: &'static str, message: String, fix: &str) {
        self.add(code, Severity::Warning, message, fix);
    }

    pub fn error(&mut self, code: &'static str, message: String, fix: &str) {
        self.add(code, Severity::Error, message, fix);
    }

    pub fn has_errors(&self) -> bool {
        self.list.iter().any(|entry| entry.severity == Severity::Error)
    }

    /// The entries as layout report diagnostics.
    pub fn to_json(&self) -> Vec<Value> {
        self.list
            .iter()
            .map(|entry| {
                let severity = if entry.severity == Severity::Error { "error" } else { "warning" };
                let mut value = Map::new();

                value.insert("code".into(), Value::from(entry.code));
                value.insert("severity".into(), Value::from(severity));
                value.insert("pointer".into(), Value::from(""));
                value.insert("message".into(), Value::String(entry.message.clone()));
                value.insert("fix".into(), Value::String(entry.fix.clone()));
                Value::Object(value)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Diagnostics, MAXIMUM};

    #[test]
    fn a_size_refusal_is_kept_past_any_number_of_other_entries() {
        let mut diagnostics = Diagnostics::default();

        for number in 0..2 * MAXIMUM {
            diagnostics.warn("ignored_css", format!("warning {number}"), "");
            diagnostics.error("missing_resource", format!("error {number}"), "");
        }
        diagnostics.error("html_too_large", "too large".into(), "");

        let count = |code: &str| diagnostics.list.iter().filter(|entry| entry.code == code).count();

        assert_eq!((count("ignored_css"), count("missing_resource")), (MAXIMUM, MAXIMUM));
        assert_eq!(count("html_too_large"), 1);
    }
}
