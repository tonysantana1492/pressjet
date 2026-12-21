//! What the compiler noticed: CSS it ignored, resources it could not find, fonts it replaced.
//! The entries have the shape of the layout report's diagnostics, without a JSON Pointer.

use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub code: &'static str,
    pub severity: Severity,
    pub message: String,
    pub fix: String,
    pub source: String,
    pub line: u32,
    pub element: String,
    pub count: usize,
}

#[derive(Default, Debug)]
pub struct Diagnostics {
    pub list: Vec<Diagnostic>,
    pub(crate) source: Box<str>,
    pub(crate) line: u32,
    pub(crate) element: Box<str>,
    warnings: usize,
    pub(crate) strict_resources: bool,
    seen: std::collections::HashSet<(&'static str, String, String, u32, String)>,
}

/// Limit advisory warnings only.
const MAXIMUM: usize = 100;

impl Diagnostics {
    pub(crate) fn location(&mut self, source: &str, line: u32, element: &str) {
        self.source = source.chars().take(256).collect::<String>().into_boxed_str();
        self.line = line;
        self.element = element.chars().take(512).collect::<String>().into_boxed_str();
    }
    pub(crate) fn inactive(&mut self, kind: &str, offset: u32) {
        let message = format!("{kind} does not apply to static print");
        if let Some(d) = self.list.iter_mut().rev().find(|d| {
            d.severity == Severity::Info && d.message == message && d.source == self.source.as_ref()
        }) {
            d.count += 1;
            return;
        }
        self.line += offset;
        self.add("ignored_css", Severity::Info, message, "No change needed for print.");
        self.line -= offset;
    }
    fn add(&mut self, code: &'static str, severity: Severity, message: String, fix: &str) {
        if severity == Severity::Warning && self.warnings >= MAXIMUM {
            return;
        }
        if !self.seen.insert((
            code,
            message.clone(),
            self.source.to_string(),
            self.line,
            self.element.to_string(),
        )) {
            return;
        }
        if severity == Severity::Warning {
            self.warnings += 1
        }
        self.list.push(Diagnostic {
            code,
            severity,
            message,
            fix: fix.into(),
            source: self.source.to_string(),
            line: self.line,
            element: self.element.to_string(),
            count: 1,
        });
    }

    pub fn warn(&mut self, code: &'static str, message: String, fix: &str) {
        self.add(
            code,
            if self.strict_resources && code == "missing_resource" {
                Severity::Error
            } else {
                Severity::Warning
            },
            message,
            fix,
        );
    }

    pub fn error(&mut self, code: &'static str, message: String, fix: &str) {
        self.add(code, Severity::Error, message, fix);
    }

    pub fn has_errors(&self) -> bool {
        self.list.iter().any(|entry| entry.severity == Severity::Error)
    }

    /// The entries as layout report diagnostics.
    pub fn to_json(&self) -> Vec<Value> {
        let mut entries = self.list.iter().collect::<Vec<_>>();
        entries.sort_by_key(|d| d.severity as u8);
        entries
            .into_iter()
            .map(|entry| {
                let severity = match entry.severity {
                    Severity::Error => "error",
                    Severity::Warning => "warning",
                    Severity::Info => "info",
                };
                let mut value = Map::new();

                if entry.line > 0 {
                    value.insert("line".into(), entry.line.into());
                }
                if !entry.source.is_empty() {
                    value.insert("source".into(), entry.source.clone().into());
                }
                if !entry.element.is_empty() {
                    value.insert("element".into(), entry.element.clone().into());
                }
                if entry.severity == Severity::Info {
                    value.insert("count".into(), entry.count.into());
                }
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

        assert_eq!((count("ignored_css"), count("missing_resource")), (MAXIMUM, 2 * MAXIMUM));
        assert_eq!(count("html_too_large"), 1);
    }
}
