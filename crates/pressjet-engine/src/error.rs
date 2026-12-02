//! Why the engine refused a request.

use std::fmt;

/// What kind of problem a refusal describes, so a server can answer with the right status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// The request itself is malformed: not JSON, a wrong version or an unknown field.
    Request,
    /// The request is well formed but its document, PDF or options cannot be rendered.
    Document,
    /// The request is valid but exceeds a configured budget, such as pages or pixels.
    Limit,
}

/// A refusal with a short reason meant for the caller. The reason never contains document
/// content other than key names the caller wrote, shortened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
    /// A stable machine-readable reason for refusals a caller can act on, when there is one.
    pub code: Option<&'static str>,
}

impl Error {
    pub(crate) fn request(message: impl Into<String>) -> Error {
        Error { kind: ErrorKind::Request, message: message.into(), code: None }
    }

    /// Classifies a reason produced while rendering: every budget refusal says so.
    pub fn from_reason(message: String) -> Error {
        let kind = if message.contains("budget exceeded") {
            ErrorKind::Limit
        } else {
            ErrorKind::Document
        };

        Error { kind, message, code: None }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for Error {}
