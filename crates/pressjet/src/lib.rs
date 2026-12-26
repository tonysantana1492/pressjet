//! In-process access to Pressjet's native rendering and PDF operations.
//!
//! A renderer owns its limits and resources. Document operations accept borrowed bytes
//! and require no filesystem, network, JavaScript runtime, or HTTP service.

use std::{collections::HashMap, fmt, sync::Arc};

pub use pressjet_engine::{
    ApprovalChain, ErrorKind, FormError, Identity, Limits, RedactionError, RedactionOptions,
    RedactionPageReview, RedactionPlan, RedactionPlanKey, RedactionRegion, RedactionReviewReason,
    Signer, StampError,
};
use pressjet_engine::{FontCatalog, ImageAssets};
pub use pressjet_html::{Diagnostic, Severity};

/// The signing flow over an envelope you store yourself.
///
/// The pure operations (`open`, `view`, `decide`, `revoke`, `void`, `effects`, `verify`) are
/// called from here directly. The four that render a template or read a PDF need limits and are
/// methods on [`Renderer`]: `prepare_signing_template`, `prepare_signing_pdf`, `seal_envelope` and
/// `void_copy`. Use those methods rather than the engine functions this module re-exports for the
/// same steps, `signing::{prepare_pdf, prepare_template, seal, void_copy}`: those bypass the
/// renderer's input budget.
pub mod signing {
    pub use pressjet_engine::envelope::*;
}
use serde_json::{Map, Value, json};

/// The stage that refused a document.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
#[non_exhaustive]
pub enum Operation {
    Render,
    Template,
    Merge,
    Overlay,
    Text,
    Sign,
    Font,
}

/// An in-process document, resource, or request error.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    InputBudgetExceeded,
    InvalidResourceName,
    DuplicateResource,
    Html(Vec<Diagnostic>),
    Engine { operation: Operation, error: pressjet_engine::Error },
    Form(FormError),
    Redaction(RedactionError),
    Signing(signing::EnvelopeError),
}

impl Error {
    fn engine(operation: Operation, reason: String) -> Self {
        Self::Engine { operation, error: pressjet_engine::Error::from_reason(reason) }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputBudgetExceeded => f.write_str("Pressjet input byte budget exceeded"),
            Self::InvalidResourceName => f.write_str("Invalid Pressjet resource name"),
            Self::DuplicateResource => f.write_str("A Pressjet resource already uses this name"),
            Self::Html(_) => f.write_str("Pressjet could not compile the HTML"),
            Self::Engine { error, .. } => error.fmt(f),
            Self::Form(error) => error.fmt(f),
            Self::Redaction(error) => error.fmt(f),
            Self::Signing(error) => error.fmt(f),
        }
    }
}

impl From<signing::EnvelopeError> for Error {
    fn from(error: signing::EnvelopeError) -> Self {
        Self::Signing(error)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Engine { error, .. } => Some(error),
            Self::Form(error) => Some(error),
            Self::Redaction(error) => Some(error),
            Self::Signing(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Default)]
pub enum Accessibility {
    #[default]
    Standard,
    PdfUa1,
    PdfUa2,
}

/// A borrowed print request with an explicit accessibility profile.
#[derive(Debug, Default)]
pub struct Html<'a> {
    pub html: &'a str,
    pub stylesheets: &'a [&'a str],
    pub accessibility: Accessibility,
}

pub struct HtmlOutput {
    pub pdf: Vec<u8>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Signature properties. The signing time must be an ISO 8601 timestamp.
pub struct Signature<'a> {
    pub name: &'a str,
    pub reason: &'a str,
    pub signing_time: &'a str,
    pub certify: bool,
}

/// An in-process renderer with per-instance resources.
pub struct Renderer {
    limits: Limits,
    maximum_input_bytes: usize,
    images: ImageAssets,
    references: HashMap<String, String>,
    image_bytes: usize,
    fonts: FontCatalog,
    redaction: RedactionOptions,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new(Limits::default())
    }
}

impl Renderer {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            maximum_input_bytes: 32 * 1024 * 1024,
            images: ImageAssets::new(),
            references: HashMap::new(),
            image_bytes: 0,
            fonts: FontCatalog::default(),
            redaction: RedactionOptions::default(),
        }
    }

    /// Sets the total input byte bound for one operation, including registered image bytes.
    pub fn with_maximum_input_bytes(mut self, bytes: usize) -> Self {
        self.maximum_input_bytes = bytes;
        self
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Sets how redaction plans are issued and checked. By default a plan is valid only in the
    /// process that issued it; give a plan key to preview or apply plans from other processes.
    pub fn with_redaction_options(mut self, options: RedactionOptions) -> Self {
        self.redaction = options;
        self
    }

    /// Registers one PNG or JPEG. Use the returned reference in a native layout and the
    /// original name in HTML. The engine validates the image and pixel budget when it is used.
    pub fn add_image(&mut self, name: &str, bytes: Vec<u8>) -> Result<String, Error> {
        if name.is_empty() || name.len() > 512 || name.chars().any(char::is_control) {
            return Err(Error::InvalidResourceName);
        }
        if self.references.contains_key(name) {
            return Err(Error::DuplicateResource);
        }
        let total = self.image_bytes.checked_add(bytes.len()).ok_or(Error::InputBudgetExceeded)?;
        self.check_bytes([total, self.fonts.byte_len()])?;
        let reference = format!("pressjet-resource:{}", self.images.len());
        self.references.insert(name.to_owned(), reference.clone());
        self.images.insert(reference.clone(), Arc::new(bytes).into());
        self.image_bytes = total;
        Ok(reference)
    }

    /// Registers font bytes for this renderer. Optional values override the font's metadata.
    pub fn add_font(
        &mut self,
        bytes: Vec<u8>,
        family: Option<&str>,
        weight: Option<f32>,
        italic: Option<bool>,
    ) -> Result<String, Error> {
        self.check_bytes([self.image_bytes, self.fonts.byte_len(), bytes.len()])?;
        self.fonts
            .add(bytes, family, weight, italic)
            .map_err(|reason| Error::engine(Operation::Font, reason))
    }

    /// Renders a native document including interactive fields and its declared PDF profile.
    pub fn render_document(&self, layout: &Value) -> Result<Vec<u8>, Error> {
        self.render_layout(layout, None)
    }

    /// Compiles print HTML with registered assets, then renders the native document.
    pub fn render_html(&self, request: Html<'_>) -> Result<HtmlOutput, Error> {
        self.check_bytes(
            std::iter::once(self.image_bytes)
                .chain([self.fonts.byte_len(), request.html.len()])
                .chain(request.stylesheets.iter().map(|css| css.len())),
        )?;
        let mut map = Map::new();
        map.insert("version".into(), json!(1));
        map.insert("html".into(), json!(request.html));
        if !request.stylesheets.is_empty() {
            map.insert("stylesheets".into(), json!(request.stylesheets));
        }
        let profile = match request.accessibility {
            Accessibility::Standard => None,
            Accessibility::PdfUa1 => Some("pdf-ua-1"),
            Accessibility::PdfUa2 => Some("pdf-ua-2"),
        };
        if let Some(profile) = profile {
            map.insert("profile".into(), json!(profile));
        }
        let mut families = pressjet_engine::font_families();
        families.extend(self.fonts.families().map(str::to_owned));
        let native = pressjet_html::compile_with_node_limit(
            &map,
            &families,
            &self.references,
            self.limits.maximum_nodes,
        )
        .map_err(|errors| Error::Html(errors.list))?;
        let layout = native.body.get("layout").ok_or_else(|| {
            Error::engine(Operation::Render, "HTML produced no native layout".into())
        })?;
        let pdf = self.render_layout(layout, native.body.get("fonts"))?;
        Ok(HtmlOutput { pdf, diagnostics: native.diagnostics.list })
    }

    pub fn render_template(&self, template: &Value, data: &Value) -> Result<Vec<u8>, Error> {
        self.check_values([template, data], self.resource_bytes()?)?;
        let layout = pressjet_engine::expand_template(template, data)
            .map_err(|reason| Error::engine(Operation::Template, reason))?;
        self.render_document(&layout)
    }

    pub fn merge(&self, inputs: &[&[u8]]) -> Result<Vec<u8>, Error> {
        self.check_bytes(inputs.iter().map(|pdf| pdf.len()))?;
        pressjet_engine::merge_pdf_slices(inputs, &self.limits)
            .map_err(|reason| Error::engine(Operation::Merge, reason))
    }

    /// Paints marks over the pages of an unsigned PDF. Each mark is a native layout node in a
    /// box; it may use this renderer's fonts and image references.
    pub fn overlay(&self, pdf: &[u8], marks: &Value) -> Result<Vec<u8>, Error> {
        let used =
            self.resource_bytes()?.checked_add(pdf.len()).ok_or(Error::InputBudgetExceeded)?;
        self.check_values([marks], used)?;
        pressjet_engine::overlay_pdf(pdf, Some(marks), &self.limits, |layout| {
            pressjet_engine::generate_with_resources(
                layout,
                &self.fonts,
                None,
                &self.limits,
                &self.images,
            )
        })
        .map_err(|reason| Error::engine(Operation::Overlay, reason))
    }

    /// Replaces text an unsigned PDF already shows. `edits` is a list of `{ page, find, replace }`
    /// applied in order. With `substitute`, characters the PDF's own font lacks come from this
    /// renderer's fonts or a similar built-in one; without it they are an error.
    pub fn edit_text(&self, pdf: &[u8], edits: &Value, substitute: bool) -> Result<Vec<u8>, Error> {
        let used =
            self.resource_bytes()?.checked_add(pdf.len()).ok_or(Error::InputBudgetExceeded)?;
        self.check_values([edits], used)?;
        pressjet_engine::edit_text_with_fonts(pdf, edits, substitute, &self.fonts, &self.limits)
            .map_err(|reason| Error::engine(Operation::Text, reason))
    }

    /// The text blocks of each page of a PDF, with their place and font. `pages` are numbers
    /// from 1; none reads every page.
    pub fn read_text(&self, pdf: &[u8], pages: &[u32]) -> Result<Value, Error> {
        self.check_bytes([pdf.len()])?;
        let options = (!pages.is_empty()).then(|| serde_json::json!({ "pages": pages }));
        pressjet_engine::read_text(pdf, options.as_ref(), &self.limits)
            .map_err(|reason| Error::engine(Operation::Text, reason))
    }

    pub fn form_values(&self, pdf: &[u8]) -> Result<Value, Error> {
        self.check_bytes([pdf.len()])?;
        pressjet_engine::export_form_values(pdf, &self.limits).map_err(Error::Form)
    }

    pub fn fill_form(&self, pdf: &[u8], values: &Value) -> Result<Vec<u8>, Error> {
        self.check_values([values], pdf.len())?;
        pressjet_engine::import_form_values(pdf, values, &self.limits).map_err(Error::Form)
    }

    pub fn flatten_form(&self, pdf: &[u8]) -> Result<Vec<u8>, Error> {
        self.check_bytes([pdf.len()])?;
        pressjet_engine::flatten_form(pdf, &self.limits).map_err(Error::Form)
    }

    /// Renders a template and seals a revision of the PDF. The caller supplies the revision id.
    pub fn prepare_signing_template(
        &self,
        input: &signing::TemplateInput<'_>,
        keys: &signing::KeyRing,
    ) -> Result<signing::Prepared, Error> {
        self.check_values([input.data], input.template.len())?;
        Ok(signing::prepare_template(input, keys, &self.limits)?)
    }

    /// Seals a revision of a PDF you own, with its signing fields.
    pub fn prepare_signing_pdf(
        &self,
        pdf: &[u8],
        fields: &[signing::FieldInput],
        revision_id: [u8; 24],
        keys: &signing::KeyRing,
    ) -> Result<signing::Revision, Error> {
        self.check_bytes([pdf.len()])?;
        Ok(signing::prepare_pdf(pdf, fields, revision_id, keys, &self.limits)?)
    }

    /// Paints the acceptances, certifies the PDF and signs the evidence.
    pub fn seal_envelope(
        &self,
        envelope: &signing::Envelope,
        pdf: &[u8],
        images: &[&[u8]],
        signer: &Signer,
        now: signing::Instant,
        keys: &signing::KeyRing,
    ) -> Result<signing::Sealed, Error> {
        self.check_bytes(std::iter::once(pdf.len()).chain(images.iter().map(|image| image.len())))?;
        Ok(signing::seal(envelope, pdf, images, signer, now, keys, &self.limits)?)
    }

    /// Issues a watermarked, certified copy of an agreement that cannot complete.
    pub fn void_copy(
        &self,
        envelope: &signing::Envelope,
        pdf: &[u8],
        label: Option<&str>,
        signer: &Signer,
        now: signing::Instant,
        keys: &signing::KeyRing,
    ) -> Result<Vec<u8>, Error> {
        self.check_bytes(std::iter::once(pdf.len()))?;
        Ok(signing::void_copy(envelope, pdf, label, signer, now, keys, &self.limits)?)
    }

    pub fn plan_redaction(&self, pdf: &[u8], selectors: &Value) -> Result<RedactionPlan, Error> {
        self.check_values([selectors], pdf.len())?;
        pressjet_engine::plan_redaction_with(pdf, selectors, &self.limits, &self.redaction)
            .map_err(Error::Redaction)
    }

    pub fn preview_redaction(&self, pdf: &[u8], plan: &RedactionPlan) -> Result<Vec<u8>, Error> {
        self.check_bytes([pdf.len()])?;
        pressjet_engine::preview_redaction_with(pdf, plan, &self.limits, &self.redaction)
            .map_err(Error::Redaction)
    }

    pub fn apply_redaction(&self, pdf: &[u8], plan: &RedactionPlan) -> Result<Vec<u8>, Error> {
        self.check_bytes([pdf.len()])?;
        pressjet_engine::apply_redaction_with(pdf, plan, &self.limits, &self.redaction)
            .map_err(Error::Redaction)
    }

    /// Starts an in-memory sequence over predeclared empty signature fields.
    pub fn start_approvals(&self, pdf: Vec<u8>) -> Result<ApprovalChain, Error> {
        self.check_bytes([pdf.len()])?;
        ApprovalChain::new(pdf, self.limits)
            .map_err(|reason| Error::engine(Operation::Sign, reason))
    }

    /// Adds an approval revision to a sequence while preserving all earlier signatures.
    pub fn approve(
        &self,
        chain: &mut ApprovalChain,
        field: &str,
        signature: Signature<'_>,
        signer: &Signer,
    ) -> Result<(), Error> {
        self.check_bytes([
            chain.as_bytes().len(),
            field.len(),
            signature.name.len(),
            signature.reason.len(),
            signature.signing_time.len(),
        ])?;
        let details = signature_details(signature);
        chain
            .approve(field, &details, signer)
            .map_err(|reason| Error::engine(Operation::Sign, reason))
    }

    /// Signs the input with the provided identity. Signing is subject to the certificate and
    /// revision checks of the engine.
    pub fn sign(
        &self,
        pdf: &[u8],
        signature: Signature<'_>,
        signer: &Signer,
    ) -> Result<Vec<u8>, Error> {
        self.check_bytes([
            pdf.len(),
            signature.name.len(),
            signature.reason.len(),
            signature.signing_time.len(),
        ])?;
        let details = signature_details(signature);
        let signed = pressjet_engine::sign_pdf(pdf, Some(&details), signer)
            .map_err(|reason| Error::engine(Operation::Sign, reason))?;
        if signed.len() > self.limits.maximum_response_bytes {
            return Err(Error::engine(Operation::Sign, "Signed PDF byte budget exceeded".into()));
        }
        Ok(signed)
    }

    fn render_layout(
        &self,
        layout: &Value,
        inline_fonts: Option<&Value>,
    ) -> Result<Vec<u8>, Error> {
        self.check_values(std::iter::once(layout).chain(inline_fonts), self.resource_bytes()?)?;
        pressjet_engine::generate_with_resources(
            layout,
            &self.fonts,
            inline_fonts,
            &self.limits,
            &self.images,
        )
        .map_err(|reason| Error::engine(Operation::Render, reason))
    }

    fn resource_bytes(&self) -> Result<usize, Error> {
        self.image_bytes.checked_add(self.fonts.byte_len()).ok_or(Error::InputBudgetExceeded)
    }

    fn check_bytes(&self, sizes: impl IntoIterator<Item = usize>) -> Result<(), Error> {
        let mut left = self.maximum_input_bytes;
        for size in sizes {
            left = left.checked_sub(size).ok_or(Error::InputBudgetExceeded)?;
        }
        Ok(())
    }

    fn check_values<'a>(
        &self,
        values: impl IntoIterator<Item = &'a Value>,
        used: usize,
    ) -> Result<(), Error> {
        let left = self.maximum_input_bytes.checked_sub(used).ok_or(Error::InputBudgetExceeded)?;
        let mut budget = Budget(left);
        for value in values {
            serde_json::to_writer(&mut budget, value).map_err(|_| Error::InputBudgetExceeded)?;
        }
        Ok(())
    }
}

// Count bytes without manufacturing a copy of the request. Serialization short-circuits at the bound.
struct Budget(usize);

impl std::io::Write for Budget {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 =
            self.0.checked_sub(bytes.len()).ok_or_else(|| std::io::Error::other("input budget"))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn signature_details(signature: Signature<'_>) -> Value {
    json!({
        "name": signature.name, "reason": signature.reason,
        "signingTime": signature.signing_time, "certify": signature.certify,
    })
}
