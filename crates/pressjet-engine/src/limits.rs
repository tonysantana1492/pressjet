//! The budgets a single request must stay within.

/// Every bound the engine enforces on one request. The server sets them from its configuration;
/// an embedding application chooses its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub maximum_pages: usize,
    pub maximum_pixels: u64,
    pub maximum_nodes: usize,
    pub maximum_response_bytes: usize,
    /// How long planning, previewing or applying one redaction may take, in milliseconds. It is
    /// checked between pages and while a page is read, and a redaction that passes it is refused
    /// without output.
    pub maximum_redaction_millis: u64,
}

impl Default for Limits {
    /// The server's defaults: enough for a long invoice or report, small enough for one worker.
    fn default() -> Self {
        Limits {
            maximum_pages: 200,
            maximum_pixels: 24_000_000,
            maximum_nodes: 10_000,
            maximum_response_bytes: 32 * 1024 * 1024,
            maximum_redaction_millis: 30_000,
        }
    }
}
