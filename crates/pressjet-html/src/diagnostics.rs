//! What the compiler noticed: CSS it ignored, resources it could not find, fonts it replaced.
//! The entries have the shape of the layout report's diagnostics, without a JSON Pointer.

use serde_json::{Value, json};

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

impl Diagnostics {
    fn add(&mut self, code: &'static str, severity: Severity, message: String, fix: &str) {
        if self.list.iter().filter(|entry| entry.severity == severity).count() >= MAXIMUM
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
                json!({
                    "code": entry.code,
                    "severity": if entry.severity == Severity::Error { "error" } else { "warning" },
                    "pointer": "",
                    "message": entry.message,
                    "fix": entry.fix,
                })
            })
            .collect()
    }
}
