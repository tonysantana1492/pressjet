//! Pressjet's rendering engine: documents described as a tree of pages, views, text and images,
//! laid out with flexbox, paginated and written as PDF. It also draws flowing text, rasterizes,
//! merges, overlays and signs PDFs.
//!
//! The engine is pure computation: it reads no files, opens no connections and starts no
//! threads. Fonts are compiled in. Every input is validated against closed sets and bounded by
//! [`Limits`], so it can run documents from untrusted callers.
//!
//! ```
//! use pressjet_engine::{run, Limits, Operation};
//!
//! let body = br#"{"version":1,"layout":{"type":"document","properties":{},"children":[
//!   {"type":"page","properties":{"size":"A4"},"children":[
//!     {"type":"text","properties":{},"children":["Hello"]}]}]}}"#;
//!
//! let pdf = run(Operation::Generate, body, &Limits::default(), None).unwrap();
//!
//! assert!(pdf.starts_with(b"%PDF-"));
//! ```

mod acroform;
mod barcode;
mod cache_scope;
mod dates;
pub mod edits;
mod encrypt;
#[cfg(test)]
mod encrypted_input;
pub mod envelope;
mod error;
mod flow;
mod fonts;
mod form_flatten;
mod image_data;
mod images;
mod in_place;
mod inspect;
mod job;
mod layout;
mod limits;
mod merge;
mod operation;
mod overlay;
mod page_paint;
pub(crate) mod passthrough;
mod pdf_signature;
mod properties;
mod raster;
mod redact;
mod sign;
mod signing_flow;
mod stamp;
mod template;
mod text_edit;
mod verification;

pub use acroform::{FormError, export_form_values, fill_and_flatten_form, import_form_values};
pub use encrypt::encrypt_pdf;
pub use envelope::job::run_job as run_signing;
pub use envelope::valid_signing_name;
#[doc(hidden)]
pub use envelope::{MAX_SIGNING_PARTICIPANTS, SigningField, SigningMark};
pub use error::{Error, ErrorKind};
pub use form_flatten::flatten_form;
pub use image_data::{Base64Text, SharedText};
pub use images::{ImageAssets, ImageChecker, ImageData};
pub use in_place::parse_request_in_place;
pub use inspect::{FontSource, FontUse, HtmlNode, HtmlSources, InspectOptions, Inspected};
pub use job::{
    check_and_generate, generate_request, generate_value_output, inspect, render_parsed_template,
    run, run_owned, run_value, run_value_with_images,
};
pub use layout::{
    PrintSettings, check_layout, check_print_layout, check_print_layout_with_images, generate,
    generate_checked_html, generate_checked_html_output, generate_owned_output,
    generate_with_images, generate_with_images_owned, generate_with_resources,
};
pub use limits::Limits;
pub use merge::{
    PacketPage, assemble_pdf_pages, merge_documents, merge_input_info, merge_pdf_slices,
    merge_pdf_slices_with_bookmarks,
};
pub use operation::Operation;
pub use overlay::{overlay_layout, overlay_pdf};
pub use passthrough::{Output, Splice};
pub use raster::{PageImage, Preview, preview_pdf_pages};
pub use redact::{
    RedactionError, RedactionOptions, RedactionPageReview, RedactionPlan, RedactionPlanKey,
    RedactionRegion, RedactionReviewReason, apply_redaction, apply_redaction_with, plan_redaction,
    plan_redaction_with, preview_redaction, preview_redaction_with, redact_flattened,
    redact_flattened_with, visual_redaction_pdf,
};
pub use sign::{ApprovalChain, Identity, Signer, requested_level, sign_pdf, stamp_signing_time};
pub use signing_flow::MAX_CLOUD_PDF_BYTES;
pub use stamp::StampError;
pub use template::{expand_template, template_text_fields, validate_template};
pub use text_edit::{edit_text, edit_text_with_fonts, read_text};

/// Checks a small uploaded PNG before it can be served as signing artwork.
pub fn validate_signing_png(bytes: &[u8]) -> Result<(), StampError> {
    stamp::image::check_png(bytes)
}

/// The version of the request body format this engine reads (the `version` field).
pub const PROTOCOL_VERSION: u32 = 1;

/// Keeps the process-wide caches of one caller apart from those of another.
pub use cache_scope::with_cache_scope;
/// The font families every document may name in `fontFamily`: the embedded ones, then those
/// installed with [`install_fonts`]. A request may add its own with `fonts`.
pub use fonts::{
    FontCatalog, WebFontProgram, WebFontStore, font_families, install_fonts, install_web_font_store,
};
/// Verification codes: the installed key and reading a scanned code.
pub use verification::{
    ANONYMOUS_KEY_SCOPE, digest, install_verification_key, verification_public_key, verify,
    verify_with_key_scope, with_verification_scope,
};

/// The text of each page of a layout, line by line, the cells of one line joined with " | ".
/// The command line prints it after a render so the result can be checked without a PDF reader.
pub fn page_lines(
    layout: Option<&serde_json::Value>,
    fonts: Option<&serde_json::Value>,
    limits: &Limits,
) -> Result<Vec<Vec<String>>, String> {
    layout::page_lines(layout, fonts, limits)
}

/// The page sizes a page may name in `size`. Without one a page is `LETTER`.
pub const PAGE_SIZES: [&str; 4] = ["LETTER", "A4", "LEGAL", "A5"];
