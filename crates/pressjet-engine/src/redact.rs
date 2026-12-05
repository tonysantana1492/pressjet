//! Plan and apply redactions to bounded PDFs. Redaction output is built from fresh page pixels.

mod expansion;
mod history;
mod index;
mod pixels;

use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, OnceLock};

use hayro::hayro_interpret::kurbo::Rect;
use hayro::hayro_syntax::Pdf;
use hmac::{Hmac, KeyInit, Mac};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use crate::limits::Limits;

const SCALE: f64 = 2.0;
const PLAN_VERSION: u8 = 1;
const POLICY: &str = "fresh-image-only-pdf-144dpi-v1";
const MAX_PAGES: usize = 20;
const MAX_RECTS: usize = 256;
const MAX_SELECTORS: usize = 32;
const MAX_INPUT: usize = 32 * 1024 * 1024;
/// Separates plan MACs from any other use of the same key.
const PLAN_CONTEXT: &[u8] = b"pressjet redaction plan v1\0";

/// A refusal to plan, preview or apply a redaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RedactionError {
    InvalidPdf,
    ProtectedPdf,
    InvalidRequest,
    InvalidPattern,
    InvalidPlan,
    SourceChanged,
    ReviewRequired,
    NoMatches,
    InvalidRegion,
    LimitExceeded,
    IncompleteRender,
    OutputError,
    /// The redaction took longer than `RedactionOptions::maximum_millis`.
    TimeLimitExceeded,
    /// A plan key is shorter than 32 or longer than 1024 bytes.
    InvalidPlanKey,
    /// The operating system's random number generator could not make this process's plan key.
    PlanKeyUnavailable,
    /// The PDF draws content whose cost cannot be bounded before it is interpreted.
    UnsupportedContent,
}

impl fmt::Display for RedactionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidPdf => "Invalid or unsupported PDF",
            Self::ProtectedPdf => "Redaction requires an unsigned PDF",
            Self::InvalidRequest => "Invalid redaction selectors or reviewed pages",
            Self::InvalidPattern => "Unsupported or empty-matching redaction pattern",
            Self::InvalidPlan => {
                "Invalid redaction plan or policy version, or a plan issued under another plan key; \
                 build a new plan"
            }
            Self::SourceChanged => "The PDF does not match the reviewed redaction plan",
            Self::ReviewRequired => "Review the flagged pages and rebuild the redaction plan",
            Self::NoMatches => {
                "A redaction selector has no match; replace it with a reviewed region"
            }
            Self::InvalidRegion => {
                "A redaction rectangle falls outside its page or has invalid dimensions"
            }
            Self::LimitExceeded => "Redaction budget exceeded",
            Self::IncompleteRender => "The PDF could not be rendered completely",
            Self::OutputError => "Unable to encode the redacted PDF",
            Self::TimeLimitExceeded => "Redaction time budget exceeded",
            Self::InvalidPlanKey => "A redaction plan key needs 32 to 1024 bytes",
            Self::PlanKeyUnavailable => {
                "The system random number generator could not make a redaction plan key"
            }
            Self::UnsupportedContent => {
                "The PDF has content redaction cannot bound before rendering, such as a Type 3 \
                 glyph that uses resources its font does not define"
            }
        })
    }
}

impl std::error::Error for RedactionError {}

type Result<T> = std::result::Result<T, RedactionError>;

/// One-based page and displayed top-left coordinates in PDF points.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RedactionRegion {
    pub page: usize,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl RedactionRegion {
    fn from_bounds(page: usize, bounds: Rect) -> Self {
        Self { page, x: bounds.x0, y: bounds.y0, width: bounds.width(), height: bounds.height() }
    }
}

/// The reason a page requires manual verification before a plan can be applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum RedactionReviewReason {
    NoSearchableText,
    RasterTextPossible,
    UnmappedText,
    AmbiguousTextOrder,
    IncompleteInterpretation,
    AlternateText,
    /// The page may show text drawn as vector shapes, which search cannot see: many glyph-like
    /// shapes in rows without searchable text under them, or, for a text selector that searches
    /// every page and found nothing on this one, any glyph-sized shape without text under it.
    VectorTextPossible,
}

/// The secret that authenticates redaction plans. Only a holder of the key that issued a plan
/// can preview or apply it, and an edited plan is refused.
#[derive(Clone)]
pub struct RedactionPlanKey(Arc<[u8]>);

impl RedactionPlanKey {
    /// Accepts 32 to 1024 secret bytes, such as the contents of a key file made with
    /// `head -c 32 /dev/urandom`.
    pub fn new(secret: &[u8]) -> Result<Self> {
        if !(32..=1024).contains(&secret.len()) {
            return Err(RedactionError::InvalidPlanKey);
        }
        Ok(Self(secret.into()))
    }

    /// A random key generated once per process. Plans it issues are valid in this process only.
    fn process() -> Result<Self> {
        static KEY: OnceLock<Option<RedactionPlanKey>> = OnceLock::new();
        KEY.get_or_init(|| {
            let mut secret = [0; 32];
            getrandom::fill(&mut secret).ok().map(|()| Self(secret.as_slice().into()))
        })
        .clone()
        .ok_or(RedactionError::PlanKeyUnavailable)
    }

    fn mac(&self, details: &PlanDetails) -> Result<Hmac<Sha256>> {
        let details = serde_json::to_vec(details).map_err(|_| RedactionError::InvalidPlan)?;
        let mut mac =
            Hmac::<Sha256>::new_from_slice(&self.0).map_err(|_| RedactionError::InvalidPlanKey)?;
        mac.update(PLAN_CONTEXT);
        mac.update(&details);
        Ok(mac)
    }

    fn sign(&self, details: &PlanDetails) -> Result<String> {
        Ok(hex(&self.mac(details)?.finalize().into_bytes()))
    }

    /// Compares in constant time.
    fn verify(&self, details: &PlanDetails, plan_id: &str) -> Result<bool> {
        let Some(tag) = unhex(plan_id) else { return Ok(false) };
        Ok(self.mac(details)?.verify_slice(&tag).is_ok())
    }
}

impl fmt::Debug for RedactionPlanKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RedactionPlanKey(..)")
    }
}

/// How plans are issued and checked, and how long one operation may take.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct RedactionOptions {
    /// The key that authenticates plans. Without one, a random key generated once per process is
    /// used, so a plan can be previewed and applied only by the process that issued it. Supply a
    /// key, and keep it secret, when plans must work across processes or restarts.
    pub plan_key: Option<RedactionPlanKey>,
    /// How long planning, previewing or applying one redaction may take, in milliseconds
    /// (default 30 000; `u64::MAX` sets no deadline). The clock is read between pages and while
    /// a page is read; one page's rasterization is bounded by the work budget instead, so the
    /// deadline can be passed by up to one page's rendering. A redaction that passes it is
    /// refused without output.
    pub maximum_millis: u64,
}

impl Default for RedactionOptions {
    fn default() -> Self {
        Self { plan_key: None, maximum_millis: 30_000 }
    }
}

impl RedactionOptions {
    pub fn with_plan_key(mut self, key: RedactionPlanKey) -> Self {
        self.plan_key = Some(key);
        self
    }

    pub fn with_maximum_millis(mut self, milliseconds: u64) -> Self {
        self.maximum_millis = milliseconds;
        self
    }

    fn key(&self) -> Result<RedactionPlanKey> {
        self.plan_key.clone().map_or_else(RedactionPlanKey::process, Ok)
    }
}

/// The end of a redaction's time budget.
struct Deadline {
    #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
    end: Option<std::time::Instant>,
    /// Clock reads so far, and the read after which a test deadline has passed.
    #[cfg(test)]
    reads: std::sync::atomic::AtomicU32,
    #[cfg(test)]
    passes_after: Option<u32>,
}

impl Deadline {
    fn start(options: &RedactionOptions) -> Self {
        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        let _ = options;
        Self {
            #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
            end: std::time::Instant::now()
                .checked_add(std::time::Duration::from_millis(options.maximum_millis)),
            #[cfg(test)]
            reads: std::sync::atomic::AtomicU32::new(0),
            #[cfg(test)]
            passes_after: None,
        }
    }

    /// A deadline without a clock that passes after `reads` reads, or never.
    #[cfg(test)]
    fn after_reads(reads: Option<u32>) -> Self {
        Self {
            #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
            end: None,
            reads: std::sync::atomic::AtomicU32::new(0),
            passes_after: reads,
        }
    }

    #[cfg(test)]
    fn reads(&self) -> u32 {
        self.reads.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The target has no clock, so only the operation budgets apply.
    #[cfg(all(target_family = "wasm", target_os = "unknown"))]
    fn passed(&self) -> bool {
        false
    }

    #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
    fn passed(&self) -> bool {
        #[cfg(test)]
        {
            let read = self.reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            if self.passes_after.is_some_and(|limit| read > limit) {
                return true;
            }
        }
        self.end.is_some_and(|end| std::time::Instant::now() >= end)
    }

    fn check(&self) -> Result<()> {
        if self.passed() { Err(RedactionError::TimeLimitExceeded) } else { Ok(()) }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RedactionPageReview {
    pub page: usize,
    pub reason: RedactionReviewReason,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    version: u8,
    selectors: Vec<Selector>,
    #[serde(default)]
    reviewed_pages: Vec<usize>,
    #[serde(default)]
    scrub_metadata: bool,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum Selector {
    Rectangle {
        page: usize,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
    Page {
        page: usize,
    },
    /// Without an occurrence, selects every image encountered on the page.
    Image {
        page: usize,
        occurrence: Option<usize>,
    },
    Text {
        text: String,
        page: Option<usize>,
    },
    Regex {
        pattern: String,
        page: Option<usize>,
    },
}

impl Selector {
    fn page(&self) -> Option<usize> {
        match self {
            Self::Rectangle { page, .. } | Self::Page { page } | Self::Image { page, .. } => {
                Some(*page)
            }
            Self::Text { page, .. } | Self::Regex { page, .. } => *page,
        }
    }

    fn text(&self) -> bool {
        matches!(self, Self::Text { .. } | Self::Regex { .. })
    }
}

/// A serializable redaction plan. It contains coordinates and review status, without search terms
/// or extracted text. The plan ID is an HMAC-SHA256 under the plan key: it binds the policy and
/// original PDF digest, detects edits, and is accepted only with the key that issued it.
/// Keep the plan in the same trust boundary as the original and the reviewed preview.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RedactionPlan {
    plan_id: String,
    details: PlanDetails,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanDetails {
    version: u8,
    policy: String,
    source_sha256: String,
    total_pages: usize,
    regions: Vec<RedactionRegion>,
    review: Vec<RedactionPageReview>,
    reviewed_pages: BTreeSet<usize>,
    unmatched_selectors: Vec<usize>,
    scrub_metadata: bool,
}

impl RedactionPlan {
    pub fn id(&self) -> &str {
        &self.plan_id
    }
    pub fn regions(&self) -> &[RedactionRegion] {
        &self.details.regions
    }
    pub fn review(&self) -> &[RedactionPageReview] {
        &self.details.review
    }
    /// One-based indexes into the request's selector array.
    pub fn unmatched_selectors(&self) -> &[usize] {
        &self.details.unmatched_selectors
    }

    fn validate(&self, bytes: &[u8], options: &RedactionOptions) -> Result<()> {
        if self.details.version != PLAN_VERSION
            || self.details.policy != POLICY
            || !options.key()?.verify(&self.details, &self.plan_id)?
        {
            return Err(RedactionError::InvalidPlan);
        }
        if bytes.len() > MAX_INPUT {
            return Err(RedactionError::LimitExceeded);
        }
        if hash(bytes) != self.details.source_sha256 {
            return Err(RedactionError::SourceChanged);
        }
        Ok(())
    }
}

fn hash(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    let digits = text.as_bytes();
    if digits.len() != 64 {
        return None;
    }
    let nibble = |digit: u8| match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    };
    let mut bytes = [0; 32];
    for (byte, &[high, low]) in bytes.iter_mut().zip(digits.as_chunks::<2>().0) {
        *byte = (nibble(high)? << 4) | nibble(low)?;
    }
    Some(bytes)
}

#[derive(Clone, Copy)]
struct PageSize {
    width: f64,
    height: f64,
    unit: f64,
    columns: u16,
    rows: u16,
}

impl PageSize {
    fn bounds(self) -> Rect {
        Rect::new(0.0, 0.0, self.width, self.height)
    }
}

struct Source {
    pdf: Pdf,
    sizes: Vec<PageSize>,
    /// The most function operations one device pixel of any shading in the document takes.
    shading_sample: u64,
}

impl Source {
    fn open(bytes: &[u8], limits: &Limits, deadline: &Deadline) -> Result<Self> {
        if bytes.len() > MAX_INPUT {
            return Err(RedactionError::LimitExceeded);
        }
        let document = crate::merge::load(bytes).map_err(|_| RedactionError::InvalidPdf)?;
        history::require_unsigned(bytes, &document)?;
        let ids = document.get_pages();
        if ids.is_empty() {
            return Err(RedactionError::InvalidPdf);
        }
        if ids.len() > limits.maximum_pages.min(MAX_PAGES) {
            return Err(RedactionError::LimitExceeded);
        }
        let units = ids
            .into_values()
            .map(|id| {
                let page = document.get_dictionary(id).map_err(|_| RedactionError::InvalidPdf)?;
                let Ok(value) = page.get(b"UserUnit") else { return Ok((id, 1.0)) };
                document
                    .dereference(value)
                    .and_then(|(_, value)| value.as_float())
                    .ok()
                    .filter(|unit| *unit > 0.0 && *unit <= 75_000.0)
                    .map(|unit| (id, f64::from(unit)))
                    .ok_or(RedactionError::InvalidPdf)
            })
            .collect::<Result<Vec<_>>>()?;
        let shading_sample = expansion::check(&document, deadline)?.shading_sample;
        drop(document);
        let pdf = Pdf::new(Arc::new(bytes.to_vec())).map_err(|_| RedactionError::InvalidPdf)?;
        if pdf.pages().len() != units.len() {
            return Err(RedactionError::InvalidPdf);
        }
        let mut pixels = limits.maximum_pixels.min(35_000_000);
        let sizes = pdf
            .pages()
            .iter()
            .zip(units)
            .map(|(page, (id, unit))| {
                if !page.raw().obj_id().is_some_and(|object| {
                    (object.obj_number, object.gen_number) == (id.0, i32::from(id.1))
                }) {
                    return Err(RedactionError::InvalidPdf);
                }
                let (width, height) = page.render_dimensions();
                let (width, height) = (f64::from(width) * unit, f64::from(height) * unit);
                if !(1.0..=2000.0).contains(&width) || !(1.0..=2000.0).contains(&height) {
                    return Err(RedactionError::LimitExceeded);
                }
                let (columns, rows) =
                    ((width * SCALE).ceil() as u16, (height * SCALE).ceil() as u16);
                pixels = pixels
                    .checked_sub(u64::from(columns) * u64::from(rows))
                    .ok_or(RedactionError::LimitExceeded)?;
                Ok(PageSize { width, height, unit, columns, rows })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self { pdf, sizes, shading_sample })
    }

    fn validate_regions(&self, regions: &[RedactionRegion]) -> Result<()> {
        if regions.len() > MAX_RECTS {
            return Err(RedactionError::LimitExceeded);
        }
        for region in regions {
            let size =
                self.sizes.get(region.page.wrapping_sub(1)).ok_or(RedactionError::InvalidRegion)?;
            if !(region.x >= 0.0
                && region.y >= 0.0
                && region.width > 0.0
                && region.height > 0.0
                && region.width <= size.width
                && region.height <= size.height
                && region.x + region.width <= size.width + 1e-8
                && region.y + region.height <= size.height + 1e-8)
            {
                return Err(RedactionError::InvalidRegion);
            }
        }
        Ok(())
    }
}

fn pattern(selector: &Selector) -> Result<Option<Regex>> {
    let input = match selector {
        Selector::Text { text, .. } => {
            if text.len() > 512 {
                return Err(RedactionError::LimitExceeded);
            }
            let normalized = text.nfkc().collect::<String>();
            normalized.split_whitespace().map(regex::escape).collect::<Vec<_>>().join(r"\s+")
        }
        Selector::Regex { pattern, .. } => {
            if pattern.len() > 512 {
                return Err(RedactionError::LimitExceeded);
            }
            pattern.clone()
        }
        _ => return Ok(None),
    };
    let pattern = RegexBuilder::new(&input)
        .size_limit(512 * 1024)
        .dfa_size_limit(256 * 1024)
        .nest_limit(32)
        .build()
        .map_err(|_| RedactionError::InvalidPattern)?;
    if pattern.is_match("") {
        return Err(RedactionError::InvalidPattern);
    }
    Ok(Some(pattern))
}

/// Resolves a version-1 selector request against the supplied PDF. Inspect its preview before
/// applying the plan. Regions are always clipped to the displayed crop box. The plan is issued
/// under this process's plan key; see [`plan_redaction_with`].
pub fn plan_redaction(bytes: &[u8], request: &Value, limits: &Limits) -> Result<RedactionPlan> {
    plan_redaction_with(bytes, request, limits, &RedactionOptions::default())
}

/// Resolves a version-1 selector request and issues the plan under the options' plan key.
pub fn plan_redaction_with(
    bytes: &[u8],
    request: &Value,
    limits: &Limits,
    options: &RedactionOptions,
) -> Result<RedactionPlan> {
    let key = options.key()?;
    let deadline = Deadline::start(options);
    let request: Request =
        Request::deserialize(request).map_err(|_| RedactionError::InvalidRequest)?;
    if request.version != PLAN_VERSION
        || (request.selectors.is_empty() && !request.scrub_metadata)
        || request.selectors.len() > MAX_SELECTORS
        || request.reviewed_pages.len() > MAX_PAGES
    {
        return Err(RedactionError::InvalidRequest);
    }
    let patterns = request.selectors.iter().map(pattern).collect::<Result<Vec<_>>>()?;
    let source = Source::open(bytes, limits, &deadline)?;
    deadline.check()?;
    let total_pages = source.sizes.len();
    if request
        .selectors
        .iter()
        .filter_map(Selector::page)
        .chain(request.reviewed_pages.iter().copied())
        .any(|page| !(1..=total_pages).contains(&page))
    {
        return Err(RedactionError::InvalidRegion);
    }

    let mut regions = Vec::new();
    let mut review = Vec::new();
    let mut matched = vec![false; request.selectors.len()];
    let cache = hayro::hayro_interpret::InterpreterCache::new();
    let mut glyph_budget = limits.maximum_nodes.saturating_mul(32).min(250_000);
    for (i, (page, size)) in source.pdf.pages().iter().zip(&source.sizes).enumerate() {
        let page_number = i + 1;
        deadline.check()?;
        let selected = request
            .selectors
            .iter()
            .enumerate()
            .filter(|(_, selector)| selector.page().is_none_or(|page| page == page_number));
        let text = selected.clone().any(|(_, selector)| selector.text());
        let images =
            selected.clone().any(|(_, selector)| matches!(selector, Selector::Image { .. }));
        let entire_page =
            selected.clone().any(|(_, selector)| matches!(selector, Selector::Page { .. }));
        let index = (text || images)
            .then(|| index::scan(page, *size, &cache, text, images, &mut glyph_budget, &deadline))
            .transpose()?;
        // A text selector that searches every page and finds nothing here.
        let mut missed = false;
        for (selector_index, selector) in selected {
            let before = regions.len();
            match selector {
                Selector::Page { .. } => {
                    regions.push(RedactionRegion::from_bounds(page_number, size.bounds()))
                }
                Selector::Rectangle { x, y, width, height, .. } => {
                    regions.push(RedactionRegion {
                        page: page_number,
                        x: *x,
                        y: *y,
                        width: *width,
                        height: *height,
                    });
                }
                Selector::Image { occurrence, .. } => {
                    if *occurrence == Some(0) {
                        return Err(RedactionError::InvalidRequest);
                    }
                    let index = index.as_ref().ok_or(RedactionError::InvalidPlan)?;
                    for (n, bounds) in index.images.iter().enumerate() {
                        if occurrence.is_none_or(|occurrence| occurrence == n + 1) {
                            regions.push(RedactionRegion::from_bounds(page_number, *bounds));
                        }
                    }
                }
                Selector::Text { .. } | Selector::Regex { .. } => {
                    let index = index.as_ref().ok_or(RedactionError::InvalidPlan)?;
                    let pattern =
                        patterns[selector_index].as_ref().ok_or(RedactionError::InvalidPlan)?;
                    index.select(pattern, page_number, &mut regions)?;
                }
            }
            if regions.len() > MAX_RECTS {
                return Err(RedactionError::LimitExceeded);
            }
            matched[selector_index] |= regions.len() != before;
            missed |= selector.text() && selector.page().is_none() && regions.len() == before;
        }
        if let Some(mut index) = index
            && !entire_page
        {
            if missed && index.loose_shapes > 0 {
                index.review.insert(RedactionReviewReason::VectorTextPossible);
            }
            review.extend(
                index
                    .review
                    .into_iter()
                    .map(|reason| RedactionPageReview { page: page_number, reason }),
            );
        }
    }
    source.validate_regions(&regions)?;
    deadline.check()?;
    let details = PlanDetails {
        version: PLAN_VERSION,
        policy: POLICY.to_owned(),
        source_sha256: hash(bytes),
        total_pages,
        regions,
        review,
        reviewed_pages: request.reviewed_pages.into_iter().collect(),
        unmatched_selectors: matched
            .iter()
            .enumerate()
            .filter_map(|(i, matched)| (!matched).then_some(i + 1))
            .collect(),
        scrub_metadata: request.scrub_metadata,
    };
    Ok(RedactionPlan { plan_id: key.sign(&details)?, details })
}

/// Renders all pages using the proposed masks and adds a preview banner. This preview can still
/// contain unselected sensitive material and is intended for local inspection. The plan must have
/// been issued by this process; see [`preview_redaction_with`].
pub fn preview_redaction(bytes: &[u8], plan: &RedactionPlan, limits: &Limits) -> Result<Vec<u8>> {
    preview_redaction_with(bytes, plan, limits, &RedactionOptions::default())
}

/// Renders a preview of a plan issued under the options' plan key.
pub fn preview_redaction_with(
    bytes: &[u8],
    plan: &RedactionPlan,
    limits: &Limits,
    options: &RedactionOptions,
) -> Result<Vec<u8>> {
    plan.validate(bytes, options)?;
    render_plan(bytes, plan, limits, options, true)
}

/// Applies a reviewed plan to its original PDF. Untouched pages are also rebuilt as raster images.
/// The plan must have been issued by this process; see [`apply_redaction_with`].
pub fn apply_redaction(bytes: &[u8], plan: &RedactionPlan, limits: &Limits) -> Result<Vec<u8>> {
    apply_redaction_with(bytes, plan, limits, &RedactionOptions::default())
}

/// Applies a reviewed plan issued under the options' plan key.
pub fn apply_redaction_with(
    bytes: &[u8],
    plan: &RedactionPlan,
    limits: &Limits,
    options: &RedactionOptions,
) -> Result<Vec<u8>> {
    plan.validate(bytes, options)?;
    if !plan.details.unmatched_selectors.is_empty()
        || (plan.details.regions.is_empty() && !plan.details.scrub_metadata)
    {
        return Err(RedactionError::NoMatches);
    }
    if plan.details.review.iter().any(|entry| !plan.details.reviewed_pages.contains(&entry.page)) {
        return Err(RedactionError::ReviewRequired);
    }
    render_plan(bytes, plan, limits, options, false)
}

fn render_plan(
    bytes: &[u8],
    plan: &RedactionPlan,
    limits: &Limits,
    options: &RedactionOptions,
    preview: bool,
) -> Result<Vec<u8>> {
    let deadline = Deadline::start(options);
    let source = Source::open(bytes, limits, &deadline)?;
    if source.sizes.len() != plan.details.total_pages {
        return Err(RedactionError::InvalidPlan);
    }
    source.validate_regions(&plan.details.regions)?;
    pixels::write(&source, &plan.details.regions, limits, preview, &deadline)
}

/// Returns a fresh, image-only PDF. Rectangles use displayed top-left page coordinates in points.
pub fn redact_flattened(
    bytes: &[u8],
    rectangles: &Value,
    limits: &Limits,
) -> std::result::Result<Vec<u8>, String> {
    redact_flattened_with(bytes, rectangles, limits, &RedactionOptions::default())
}

/// Returns a fresh, image-only PDF within the options' time budget.
pub fn redact_flattened_with(
    bytes: &[u8],
    rectangles: &Value,
    limits: &Limits,
    options: &RedactionOptions,
) -> std::result::Result<Vec<u8>, String> {
    let regions = <Vec<RedactionRegion>>::deserialize(rectangles)
        .ok()
        .filter(|regions| !regions.is_empty() && regions.len() <= MAX_RECTS)
        .ok_or("Send 1 to 256 redaction rectangles, each with page, x, y, width and height")?;
    let deadline = Deadline::start(options);
    let source = Source::open(bytes, limits, &deadline).map_err(|e| e.to_string())?;
    source.validate_regions(&regions).map_err(|e| e.to_string())?;
    pixels::write(&source, &regions, limits, false, &deadline).map_err(|e| e.to_string())
}

/// Renders the visual redaction reference or its masked copy with the same raster pipeline.
/// Rectangle coordinates are fractions of the displayed crop, including the page rotation.
pub fn visual_redaction_pdf(
    bytes: &[u8],
    regions: Option<&[RedactionRegion]>,
    limits: &Limits,
) -> Result<Vec<u8>> {
    let deadline = Deadline::start(&RedactionOptions::default());
    let source = Source::open(bytes, limits, &deadline)?;
    let mut mapped = Vec::new();
    if let Some(regions) = regions {
        if regions.is_empty() || regions.len() > MAX_RECTS {
            return Err(RedactionError::InvalidRegion);
        }
        for region in regions {
            let size = source
                .sizes
                .get(region.page.wrapping_sub(1))
                .ok_or(RedactionError::InvalidRegion)?;
            let right = region.x + region.width;
            let bottom = region.y + region.height;
            if !(region.x >= 0.0
                && region.y >= 0.0
                && right <= 1.0 + f64::EPSILON
                && bottom <= 1.0 + f64::EPSILON)
            {
                return Err(RedactionError::InvalidRegion);
            }
            let x = region.x * size.width;
            let y = region.y * size.height;
            mapped.push(RedactionRegion {
                page: region.page,
                x,
                y,
                width: right.min(1.0) * size.width - x,
                height: bottom.min(1.0) * size.height - y,
            });
        }
    }
    source.validate_regions(&mapped)?;
    pixels::write(&source, &mapped, limits, false, &deadline)
}

#[cfg(test)]
mod tests;
