package pressjet

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	mathrand "math/rand/v2"
	"mime/multipart"
	"net/http"
	"os"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"
)

// Defaults of a new [Client].
const (
	DefaultBaseURL          = "http://localhost:8080"
	DefaultTimeout          = 60 * time.Second
	DefaultMaxRetries       = 2
	DefaultMaxResponseBytes = 128 << 20
)

const (
	protocolVersion = 1
	baseRetryDelay  = 500 * time.Millisecond
	maxRetryDelay   = 8 * time.Second
	userAgent       = "pressjet-go/" + Version
)

// Client sends requests to a Pressjet server. It is safe for concurrent use.
type Client struct {
	apiKey           string
	baseURL          string
	timeout          time.Duration
	maxRetries       int
	maxResponseBytes int64
	headers          http.Header
	httpClient       *http.Client
	baseDelay        time.Duration
	maxDelay         time.Duration
}

// Option configures a [Client].
type Option func(*Client)

// String and GoString keep credentials and custom headers out of formatted diagnostics.
func (Client) String() string   { return "pressjet.Client" }
func (Client) GoString() string { return "pressjet.Client" }

// WithAPIKey sets the key sent as "Authorization: Bearer <key>". The default is the
// PRESSJET_API_KEY environment variable.
func WithAPIKey(key string) Option { return func(c *Client) { c.apiKey = key } }

// WithBaseURL sets the server origin. The default is the PRESSJET_URL environment variable,
// else [DefaultBaseURL].
func WithBaseURL(url string) Option {
	return func(c *Client) { c.baseURL = strings.TrimRight(url, "/") }
}

// WithTimeout bounds each call, including retries. The default is [DefaultTimeout]; 0 means no
// client timeout (the context still applies).
func WithTimeout(timeout time.Duration) Option { return func(c *Client) { c.timeout = timeout } }

// WithMaxRetries sets how many times a call is retried after 429, 502, 503, 504 or a
// connection failure. The default is [DefaultMaxRetries]; 0 disables retries.
func WithMaxRetries(retries int) Option {
	return func(c *Client) { c.maxRetries = max(retries, 0) }
}

// WithMaxResponseBytes sets the largest answer the client reads; larger ones fail with an
// error wrapping [ErrResponseTooLarge]. The default is [DefaultMaxResponseBytes].
func WithMaxResponseBytes(limit int64) Option {
	return func(c *Client) {
		if limit > 0 {
			c.maxResponseBytes = limit
		}
	}
}

// WithHeader adds a header to every request.
func WithHeader(key, value string) Option { return func(c *Client) { c.headers.Add(key, value) } }

// WithHTTPClient sets the HTTP client used to send requests. The default is a new client with
// no timeout of its own, since the client timeout and the context bound each call.
func WithHTTPClient(client *http.Client) Option { return func(c *Client) { c.httpClient = client } }

// NewClient makes a client. Options override the PRESSJET_API_KEY and PRESSJET_URL environment
// variables, which override the defaults.
func NewClient(opts ...Option) *Client {
	c := &Client{
		apiKey:           os.Getenv("PRESSJET_API_KEY"),
		baseURL:          DefaultBaseURL,
		timeout:          DefaultTimeout,
		maxRetries:       DefaultMaxRetries,
		maxResponseBytes: DefaultMaxResponseBytes,
		headers:          http.Header{},
		httpClient:       &http.Client{},
		baseDelay:        baseRetryDelay,
		maxDelay:         maxRetryDelay,
	}
	if url := os.Getenv("PRESSJET_URL"); url != "" {
		c.baseURL = strings.TrimRight(url, "/")
	}
	for _, opt := range opts {
		opt(c)
	}
	if c.httpClient == nil {
		c.httpClient = &http.Client{}
	}
	// Preserve the caller's transport and timeout without changing its redirect policy.
	httpClient := *c.httpClient
	httpClient.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
	c.httpClient = &httpClient
	return c
}

type headersKey struct{}

// redirectsKey marks a call that answers a redirect with a [redirected] error instead of failing.
type redirectsKey struct{}

// presignedKey marks a call to an absolute URL that carries its own authorization: it sends
// neither the API key nor the client's or the context's headers.
type presignedKey struct{}

// redirected is the redirect a call marked with [redirectsKey] was answered with.
type redirected struct{ location string }

func (r *redirected) Error() string { return "pressjet: redirected to another location" }

// ContextWithHeaders returns a context whose calls also send these headers, for per-call
// headers. Per-call timeouts come from the context's deadline.
func ContextWithHeaders(ctx context.Context, headers http.Header) context.Context {
	merged := http.Header{}
	if previous, ok := ctx.Value(headersKey{}).(http.Header); ok {
		for key, values := range previous {
			merged[key] = append([]string(nil), values...)
		}
	}
	for key, values := range headers {
		merged[http.CanonicalHeaderKey(key)] = append([]string(nil), values...)
	}
	return context.WithValue(ctx, headersKey{}, merged)
}

// RasterOptions control page images. Zero fields are omitted and take the server's defaults.
type RasterOptions struct {
	// Scale is pixels per point, up to 4. The server default is 1.25.
	Scale float64 `json:"scale,omitempty"`
	// MaximumPages rasterizes only the first pages; TotalPages still counts all of them.
	MaximumPages       int `json:"maximumPages,omitempty"`
	MaximumInputPixels int `json:"maximumInputPixels,omitempty"`
	// MimeType is what the input holds, for Rasterize: one of the MimeType constants.
	MimeType string `json:"mimeType,omitempty"`
	// MaximumImageDimension is, for an image input, the longest side of the output (up to 4096).
	MaximumImageDimension float64 `json:"maximumImageDimension,omitempty"`
}

// Input media types for [RasterOptions].MimeType.
const (
	MimeTypePDF  = "application/pdf"
	MimeTypePNG  = "image/png"
	MimeTypeJPEG = "image/jpeg"
	MimeTypeWebP = "image/webp"
)

// PageImage is one rendered page.
type PageImage struct {
	PageNumber int
	Width      int
	Height     int
	// PNG holds the decoded image bytes.
	PNG []byte
}

// RasterResult is the answer of [Client.Rasterize].
type RasterResult struct {
	TotalPages int
	Pages      []PageImage
}

// PreviewResult is the answer of [Client.Preview].
type PreviewResult struct {
	PDF        []byte
	TotalPages int
	Pages      []PageImage
}

// Diagnostic codes a layout report may carry (spec/check.schema.json). [Diagnostic].Code is a
// plain string, so a code added by a newer server still reads.
const (
	// DiagnosticInvalidDocument is a key, type or value the format does not have.
	DiagnosticInvalidDocument = "invalid_document"
	// DiagnosticLimitExceeded is a document past a budget: pages, nodes or image pixels.
	DiagnosticLimitExceeded = "limit_exceeded"
	// DiagnosticIgnoredValue is a keyword style or color the format does not have.
	DiagnosticIgnoredValue = "ignored_value"
	// DiagnosticCoveredGlyph reports text obscured by a later background.
	DiagnosticCoveredGlyph = "covered_glyph"
	// DiagnosticTableColumnShift reports column changes in a fragmented table row.
	DiagnosticTableColumnShift = "table_column_shift"
	// DiagnosticFullFontEmbedding reports complete embedded font programs.
	DiagnosticFullFontEmbedding = "full_font_embedding"
	// DiagnosticMissingGlyph is characters no embedded font can draw.
	DiagnosticMissingGlyph = "missing_glyph"
	// DiagnosticUnsupportedScript is right-to-left text, not supported yet.
	DiagnosticUnsupportedScript = "unsupported_script"
	// DiagnosticOutsidePage is a node cut off at the page edge.
	DiagnosticOutsidePage = "outside_page"
	// DiagnosticOverflowsParent is a node larger than the view that holds it.
	DiagnosticOverflowsParent = "overflows_parent"
	// DiagnosticCrampedLines is lines closer together than the text is tall.
	DiagnosticCrampedLines = "cramped_lines"
	// DiagnosticWordBroken is words split between letters by a narrow column.
	DiagnosticWordBroken = "word_broken"
	// DiagnosticLooseLine is a justified line whose spaces each widen by more than twice their own
	// advance, so over three times their natural width.
	DiagnosticLooseLine = "loose_line"
	// DiagnosticHyphensWithoutLanguage is hyphens: "auto" on text that has no language, so no
	// word can be divided.
	DiagnosticHyphensWithoutLanguage = "hyphens_without_language"
	// DiagnosticSparseLastPage is a nearly empty last page.
	DiagnosticSparseLastPage = "sparse_last_page"
	// DiagnosticStrandedHeading is a heading at the foot of a page, apart from its content.
	DiagnosticStrandedHeading = "stranded_heading"
	// DiagnosticLowResolutionImage is an image drawn larger than its pixels allow.
	DiagnosticLowResolutionImage = "low_resolution_image"
	// DiagnosticShadowBudget is blurred shadows left out because their masks would pass the
	// document's shadow mask budget even at a lower resolution: one finding per document, at
	// the first, with their Count.
	DiagnosticShadowBudget = "shadow_budget"
	// DiagnosticUnsettledFloats is lines beside floats that still moved when a page's layout
	// passes reached their cap; the last pass is kept. One finding per page, at the first box
	// whose lines had not settled.
	DiagnosticUnsettledFloats = "unsettled_floats"
	// DiagnosticBarcodeTooSmall is a barcode whose modules are drawn too narrow to scan reliably.
	DiagnosticBarcodeTooSmall = "barcode_too_small"
	// DiagnosticBarcodeCovered is a barcode that other content paints over.
	DiagnosticBarcodeCovered = "barcode_covered"
	// DiagnosticFontSubstituted is a font family that lacks the weight or style asked for, or a
	// family that is not available.
	DiagnosticFontSubstituted = "font_substituted"
	// DiagnosticInvalidRequest is an HTML request field that is unknown or malformed.
	DiagnosticInvalidRequest = "invalid_request"
	// DiagnosticIgnoredCSS is CSS the print profile cannot honour; it is left out.
	DiagnosticIgnoredCSS = "ignored_css"
	// DiagnosticIgnoredHTML is HTML that is not rendered, such as scripts.
	DiagnosticIgnoredHTML = "ignored_html"
	// DiagnosticMissingResource is an image, style sheet or font file that is not attached.
	DiagnosticMissingResource = "missing_resource"
	// DiagnosticHTMLTooDeep is HTML whose elements nest more than 512 levels deep.
	DiagnosticHTMLTooDeep = "html_too_deep"
	// DiagnosticHTMLTooManyElements is HTML that makes the parser create far more elements than its size explains.
	DiagnosticHTMLTooManyElements = "html_too_many_elements"
	// DiagnosticHTMLTooLarge is HTML with more elements and comments, styles or layout nodes than the node limit allows.
	DiagnosticHTMLTooLarge = "html_too_large"
	// DiagnosticUnsupportedSVG is an inline SVG the renderer cannot draw.
	DiagnosticUnsupportedSVG = "unsupported_svg"
	// DiagnosticUnsupportedGeneratedContent is CSS generated content the print profile does not
	// have; it is left out.
	DiagnosticUnsupportedGeneratedContent = "unsupported_generated_content"
	// DiagnosticDuplicateFieldName reports a duplicate field received a unique PDF name.
	DiagnosticDuplicateFieldName = "duplicate_field_name"
	// DiagnosticInvalidFieldName reports an HTML field name was adjusted for PDF.
	DiagnosticInvalidFieldName = "invalid_field_name"
	// DiagnosticDuplicateGeneratedDestination is a generated reference to an HTML id that several
	// elements have; the first is used.
	DiagnosticDuplicateGeneratedDestination = "duplicate_generated_destination"
	// DiagnosticHiddenGeneratedDestination is a generated reference to an element with visibility:
	// hidden.
	DiagnosticHiddenGeneratedDestination = "hidden_generated_destination"
	// DiagnosticUnsupportedFootnote is a footnote or endnote inside another.
	DiagnosticUnsupportedFootnote = "unsupported_footnote"
	// DiagnosticHTMLTableGrid is a table whose row and column spans cannot be placed: they
	// overlap, or are too many.
	DiagnosticHTMLTableGrid = "html-table-grid"
	// DiagnosticHTMLGridFallback is a CSS grid the native grid cannot hold, laid out as rows of
	// its column tracks.
	DiagnosticHTMLGridFallback = "html-grid-fallback"
	// DiagnosticHTMLMulticolNested is columns inside other columns, laid out as one column.
	DiagnosticHTMLMulticolNested = "html-multicol-nested"
	// DiagnosticHTMLMulticolSpanNested is column-span: all deeper than a child of the columns;
	// the box stays in its column.
	DiagnosticHTMLMulticolSpanNested = "html-multicol-span-nested"
	// DiagnosticHTMLMulticolPageBreak is a page break inside columns; it is ignored.
	DiagnosticHTMLMulticolPageBreak = "html-multicol-page-break"
	// DiagnosticHTMLMulticolPosition is a positioned box in columns without the offsets that place
	// it.
	DiagnosticHTMLMulticolPosition = "html-multicol-position"
)

// Severities of a [Diagnostic].
const (
	// SeverityError means content is missing or unreadable, or the document cannot be rendered.
	SeverityError = "error"
	// SeverityWarning means the content is complete but the page looks wrong.
	SeverityWarning = "warning"
	SeverityInfo    = "info"
)

// Diagnostic is one problem in a layout report, with its place and its fix. Fields that do not
// apply to its code are zero.
type Diagnostic struct {
	Source   string `json:"source,omitempty"`
	Line     int    `json:"line,omitempty"`
	Element  string `json:"element,omitempty"`
	Code     string `json:"code"`
	Severity string `json:"severity"`
	// Pointer is a JSON Pointer into the document; empty for the document itself.
	Pointer string `json:"pointer"`
	// Page is the first page the problem appears on; 0 for problems found before layout.
	Page    int    `json:"page,omitempty"`
	Message string `json:"message"`
	Fix     string `json:"fix"`
	Glyphs  int    `json:"glyphs,omitempty"`
	Face    string `json:"face,omitempty"`
	Bytes   int    `json:"bytes,omitempty"`
	// Characters are, for missing_glyph, the first distinct code points without a glyph (U+XXXX).
	Characters []string `json:"characters,omitempty"`
	// Count is, for missing_glyph and unsupported_script, how many characters; for
	// shadow_budget, how many shadows are left out.
	Count int `json:"count,omitempty"`
	// Overflow is, for outside_page and overflows_parent, the points past each edge by side.
	Overflow map[string]float64 `json:"overflow,omitempty"`
	// Lines is, for word_broken, the lines that end inside a word and, for loose_line, the
	// justified lines whose spaces stretch too far.
	Lines int `json:"lines,omitempty"`
	// Width is, for word_broken, the width of the text in points.
	Width float64 `json:"width,omitempty"`
	// Filled is, for sparse_last_page, the share of the page used.
	Filled float64 `json:"filled,omitempty"`
	// DPI is, for low_resolution_image, the pixels per inch as drawn.
	DPI float64 `json:"dpi,omitempty"`
	// LineHeight and FontSize are, for cramped_lines, the line distance and text size in points.
	LineHeight float64 `json:"lineHeight,omitempty"`
	FontSize   float64 `json:"fontSize,omitempty"`
	// Module is, for barcode_too_small, the module width as drawn, in millimetres.
	Module float64 `json:"module,omitempty"`
}

// CheckedPage is one page of a checked document.
type CheckedPage struct {
	Number int     `json:"number"`
	Width  float64 `json:"width"`
	Height float64 `json:"height"`
	// Filled is the share of the page's content height its flowing content reaches, 0 to 1.
	Filled float64 `json:"filled"`
}

// Anchor is where a node with an [Properties].ID was placed: the first page it appears on and
// its box there, in points from the page's top left corner.
type Anchor struct {
	ID string `json:"id"`
	// Page counts from 1.
	Page   int     `json:"page"`
	X      float64 `json:"x"`
	Y      float64 `json:"y"`
	Width  float64 `json:"width"`
	Height float64 `json:"height"`
}

// CheckResult is the answer of [Client.Check] and [Client.CheckHTML]: what is wrong with a
// document's layout.
type CheckResult struct {
	Compatibility map[string]any `json:"compatibility,omitempty"`
	// OK is true when no diagnostic is an error.
	OK bool `json:"ok"`
	// PageCount is the pages the document renders to; 0 when it cannot be rendered.
	PageCount   int           `json:"pageCount"`
	Pages       []CheckedPage `json:"pages"`
	Diagnostics []Diagnostic  `json:"diagnostics"`
	// Anchors are where the nodes with an id were placed; empty when no node has one.
	Anchors []Anchor `json:"anchors,omitempty"`
	// Dropped counts the problems found beyond the 50 listed.
	Dropped int `json:"dropped,omitempty"`
}

// Errors returns the diagnostics whose severity is error.
func (r *CheckResult) Errors() []Diagnostic {
	var found []Diagnostic
	for _, diagnostic := range r.Diagnostics {
		if diagnostic.Severity == SeverityError {
			found = append(found, diagnostic)
		}
	}
	return found
}

// SignatureDetails describe a signature. A zero SigningTime is left out and the server records its own clock.
type SignatureDetails struct {
	Name        string
	Reason      string
	SigningTime time.Time
	// Certify marks the document final with a certification signature that allows no changes.
	Certify bool
	// CertifyLevel, when set, certifies with that permission instead: 1 no changes, 2 form
	// filling and signing, 3 also annotations. Only the first signature may certify.
	CertifyLevel int
	// Level is the PAdES level; B-B when empty. Above B-B the server needs a time-stamp
	// authority (PRESSJET_TSA_URL).
	Level SignatureLevel
	// Field signs this empty signature field, or names the new one.
	Field string
	// Visible shows the signature on a page; it is invisible when nil.
	Visible *VisibleSignature
	// Lock locks form fields once signed (FieldMDP).
	Lock *FieldLock
	// Digest is "SHA-256", "SHA-384" or "SHA-512"; the key's natural digest when empty.
	Digest string
	// RSAPadding is "pkcs1" (default) or "pss", for RSA keys.
	RSAPadding string
	// Location overrides the server's configured location.
	Location string
}

// ServerInfo is what a server offers and its limits.
type ServerInfo struct {
	Name            string   `json:"name"`
	Version         string   `json:"version"`
	ProtocolVersion int      `json:"protocolVersion"`
	Operations      []string `json:"operations"`
	Fonts           []string `json:"fonts"`
	// VerificationKey is the public half of the key that signs verification codes, an Ed25519
	// key in base64url; empty when the server signs none. [VerifyOptions].PublicKey takes it.
	VerificationKey string     `json:"verificationKey"`
	PageSizes       []string   `json:"pageSizes"`
	Limits          InfoLimits `json:"limits"`
}

// InfoLimits are a server's limits.
type InfoLimits struct {
	MaxPages         int   `json:"maxPages"`
	MaxNodes         int   `json:"maxNodes"`
	MaxPixels        int64 `json:"maxPixels"`
	MaxRequestBytes  int64 `json:"maxRequestBytes"`
	MaxResponseBytes int64 `json:"maxResponseBytes"`
	TimeoutMs        int64 `json:"timeoutMs"`
}

// HealthStatus is the answer of [Client.Health].
type HealthStatus struct {
	Status  string `json:"status"`
	Version string `json:"version"`
}

// Font is a TrueType or OpenType face sent with a request, through [WithFonts] or
// [HTMLOptions].Fonts. Faces whose license forbids embedding are refused.
type Font struct {
	// Family is the name fontFamily uses; empty means the family the file names.
	Family string `json:"family,omitempty"`
	// Weight is from 1 to 1000; 0 means the weight the file names.
	Weight int `json:"weight,omitempty"`
	// Style is normal, italic or oblique; empty means the style the file names.
	Style FontStyle `json:"style,omitempty"`
	// Src is the font file's bytes, base64-encoded for you.
	Src []byte `json:"src"`
}

// CallOption adds an optional field to the request of [Client.Generate], [Client.Preview],
// [Client.Check], [Client.Overlay] or [Client.EditText].
type CallOption func(*callOptions)

type callOptions struct {
	fonts []Font
}

// WithFonts sends faces the document may name in fontFamily, besides the fonts the server
// embeds and installs. A request takes at most 32.
func WithFonts(fonts ...Font) CallOption {
	return func(o *callOptions) { o.fonts = append(o.fonts, fonts...) }
}

// documentBody is the body of a request that sends a document as its layout.
func documentBody(doc any, opts []CallOption) map[string]any {
	return withCallOptions(map[string]any{"version": protocolVersion, "layout": doc}, opts)
}

// withCallOptions adds the fonts of opts to a request body.
func withCallOptions(body map[string]any, opts []CallOption) map[string]any {
	var call callOptions
	for _, opt := range opts {
		if opt != nil {
			opt(&call)
		}
	}
	if len(call.fonts) > 0 {
		body["fonts"] = call.fonts
	}
	return body
}

// Generate renders a document to PDF.
func (c *Client) Generate(ctx context.Context, doc *Node, opts ...CallOption) ([]byte, error) {
	return c.send(ctx, http.MethodPost, "/v1/generate", documentBody(doc, opts))
}

// HTML engines for [HTMLOptions].Engine.
const (
	// EngineNative compiles the HTML and CSS into a document and renders it like
	// [Client.Generate]. It is the default.
	EngineNative = "native"
	// EngineReference uses the server's optional reference service, which answers
	// [CodeHtmlNotConfigured] when the server has none.
	EngineReference = "reference"
)

// Print profiles for [HTMLOptions].Profile.
const (
	ProfileStandard = "standard"
	// ProfilePDFUA1 needs semantic HTML, a title and a language.
	ProfilePDFUA1 = "pdf-ua-1"
	ProfilePDFUA2 = "pdf-ua-2"
	// ProfilePDFA2B needs a creation date.
	ProfilePDFA2B = "pdf-a-2b"
	ProfilePDFA3B = "pdf-a-3b"
	ProfilePDFA4  = "pdf-a-4"
	ProfilePDFA4F = "pdf-a-4f"
)

// HTMLOptions configures the HTML printer. Images contain raw PNG or JPEG bytes; no URL is
// fetched.
type HTMLOptions struct {
	Compat            bool              `json:"compat,omitempty"`
	OnMissingResource string            `json:"onMissingResource,omitempty"`
	Fetch             bool              `json:"fetch,omitempty"`
	Assets            map[string]string `json:"assets,omitempty"`
	Options           map[string]any    `json:"options,omitempty"`
	Stylesheets       []string          `json:"stylesheets,omitempty"`
	Images            map[string][]byte `json:"images,omitempty"`
	Pagination        string            `json:"pagination,omitempty"`
	Forms             string            `json:"forms,omitempty"`
	OmitImages        []string          `json:"omitImages,omitempty"`
	// Profile is one of the Profile constants; the server default is [ProfileStandard].
	Profile string `json:"profile,omitempty"`
	// Conformance lists the standards the PDF is written to and validated against.
	Conformance     Conformance      `json:"conformance,omitempty"`
	AssociatedFiles []AssociatedFile `json:"associatedFiles,omitempty"`
	FacturX         string           `json:"facturX,omitempty"`
	// Created is when the document was made, ISO 8601; PDF/A-2b needs it.
	Created string `json:"created,omitempty"`
	// Lang is the document's language when the HTML has no lang attribute.
	Lang string `json:"lang,omitempty"`
	// FontFamily is the default family when the CSS names none.
	FontFamily string `json:"fontFamily,omitempty"`
	// Fonts are faces the CSS may name, besides the fonts the server embeds and installs.
	Fonts []Font `json:"fonts,omitempty"`
	// Engine is [EngineNative] (the server default) or [EngineReference]. [Client.CheckHTML]
	// does not send it: the report always describes the native engine.
	Engine string `json:"engine,omitempty"`
	// Verification prints a verification code on every page, as the document property of the
	// same name. The native engine only.
	Verification *Verification `json:"verification,omitempty"`
}

// htmlBody is the body of a request that sends HTML.
func htmlBody(html string, opts *HTMLOptions) any {
	return struct {
		*HTMLOptions
		Version int    `json:"version"`
		HTML    string `json:"html"`
	}{opts, protocolVersion, html}
}

// HTML prints populated HTML. opts may be nil.
func (c *Client) HTML(ctx context.Context, html string, opts *HTMLOptions) ([]byte, error) {
	return c.send(ctx, http.MethodPost, "/v1/html", htmlBody(html, opts))
}

var imageNameSegment = regexp.MustCompile(`^[A-Za-z0-9._-]+$`)

// HTMLMultipart prints using the native engine and attaches JPEG or PNG bytes under
// each image's src. Images in opts, if set, must use distinct names.
func (c *Client) HTMLMultipart(ctx context.Context, html string, images map[string][]byte, opts *HTMLOptions) ([]byte, error) {
	var body bytes.Buffer
	form := multipart.NewWriter(&body)
	manifest, err := form.CreateFormField("request")
	if err != nil {
		return nil, err
	}
	if err := json.NewEncoder(manifest).Encode(htmlBody(html, opts)); err != nil {
		return nil, fmt.Errorf("pressjet: cannot encode request: %w", err)
	}
	names := make([]string, 0, len(images))
	for name := range images {
		names = append(names, name)
	}
	slices.Sort(names)
	for _, name := range names {
		if name == "request" || len(name) > 256 {
			return nil, errors.New("pressjet: invalid image attachment name")
		}
		for _, part := range strings.Split(name, "/") {
			if part == "." || part == ".." || !imageNameSegment.MatchString(part) {
				return nil, errors.New("pressjet: invalid image attachment name")
			}
		}
		file, err := form.CreateFormFile(name, "image")
		if err != nil {
			return nil, err
		}
		if _, err := file.Write(images[name]); err != nil {
			return nil, err
		}
	}
	if err := form.Close(); err != nil {
		return nil, err
	}
	return c.sendBytes(ctx, http.MethodPost, "/v1/html", body.Bytes(), form.FormDataContentType())
}

// Preview renders a document and returns the PDF with one PNG per page. raster may be nil.
func (c *Client) Preview(ctx context.Context, doc *Node, raster *RasterOptions,
	opts ...CallOption,
) (*PreviewResult, error) {
	var answer struct {
		rasterAnswer
		PDFBase64 string `json:"pdfBase64"`
	}
	body := documentBody(doc, opts)
	body["options"] = rasterOptions(raster)
	err := c.sendJSON(ctx, http.MethodPost, "/v1/preview", body, &answer)
	if err != nil {
		return nil, err
	}
	pdf, err := decodeBase64(answer.PDFBase64)
	if err != nil {
		return nil, fmt.Errorf("pressjet: preview PDF is not base64: %w", err)
	}
	pages, err := answer.decodePages()
	if err != nil {
		return nil, err
	}
	return &PreviewResult{PDF: pdf, TotalPages: answer.TotalPages, Pages: pages}, nil
}

// Check reports what is wrong with a document's layout without rendering it: every problem with
// its place as a JSON Pointer and a stated fix. A document that cannot be rendered is a report
// whose OK is false, not an error, so doc may be any JSON value: a [*Node], a map, or the
// [json.RawMessage] a model wrote.
func (c *Client) Check(ctx context.Context, doc any, opts ...CallOption) (*CheckResult, error) {
	return c.check(ctx, documentBody(doc, opts))
}

// CheckHTML reports what is wrong with the layout of populated HTML, as [Client.HTML] would
// print it with the native engine: the HTML compiler's findings (CSS left out, HTML not
// rendered, missing resources, unknown request fields) come first, then the layout's. opts may
// be nil; its Engine is not sent.
func (c *Client) CheckHTML(ctx context.Context, html string, opts *HTMLOptions) (*CheckResult, error) {
	if opts != nil && opts.Engine != "" {
		native := *opts
		native.Engine = ""
		opts = &native
	}
	return c.check(ctx, htmlBody(html, opts))
}

// check posts a body to /v1/check and reads the layout report.
func (c *Client) check(ctx context.Context, body any) (*CheckResult, error) {
	var answer struct {
		CheckResult
		OK          *bool         `json:"ok"`
		Pages       []CheckedPage `json:"pages"`
		Diagnostics []Diagnostic  `json:"diagnostics"`
	}
	err := c.sendJSON(ctx, http.MethodPost, "/v1/check", body, &answer)
	if err != nil {
		return nil, err
	}
	if answer.OK == nil || answer.Pages == nil || answer.Diagnostics == nil {
		return nil, fmt.Errorf("pressjet: the answer of /v1/check is not a layout report")
	}
	result := answer.CheckResult
	result.OK, result.Pages, result.Diagnostics = *answer.OK, answer.Pages, answer.Diagnostics
	return &result, nil
}

// SignatureStatus is what [Client.Verify] found about a code's signature. A state added by a
// newer server still reads.
type SignatureStatus string

// Signature states of a [VerifyResult].
const (
	SignatureValid   SignatureStatus = "valid"
	SignatureInvalid SignatureStatus = "invalid"
	// SignatureUnchecked is a signed code checked against no key: the call sent no
	// [VerifyOptions].PublicKey and the server holds none.
	SignatureUnchecked SignatureStatus = "unchecked"
	// SignatureAbsent is a code printed by a server without a verification key.
	SignatureAbsent SignatureStatus = "absent"
)

// VerifyOptions configures [Client.Verify]. Zero fields are omitted.
type VerifyOptions struct {
	// PublicKey is the Ed25519 public key to check the signature with, base64url without
	// padding, as [ServerInfo].VerificationKey lists it. Empty means the server's own key.
	PublicKey string `json:"publicKey,omitempty"`
	// Layout is the source document to compare the code's digest with: a [*Node], a map or a
	// [json.RawMessage].
	Layout any `json:"layout,omitempty"`
}

// VerifyResult is the answer of [Client.Verify]: what a scanned verification code says.
type VerifyResult struct {
	// Valid is false when the code is not a Pressjet code, names an impossible page, or the
	// signature or the document contradicts it.
	Valid bool `json:"valid"`
	// Reason says why the text is not a verification code.
	Reason string `json:"reason,omitempty"`
	ID     string `json:"id,omitempty"`
	// Digest is the first 16 bytes of the SHA-256 of the canonical source, base64url.
	Digest string `json:"digest,omitempty"`
	// Page and TotalPages count from 1.
	Page       int             `json:"page,omitempty"`
	TotalPages int             `json:"totalPages,omitempty"`
	Signature  SignatureStatus `json:"signature,omitempty"`
	// DocumentMatches is set when [VerifyOptions].Layout was sent: whether the code's digest is
	// that source's.
	DocumentMatches *bool `json:"documentMatches,omitempty"`
}

// Verify reads the decoded text of a code that [Verification] printed, in either form (the url
// with its query parameters, or PJV1:...). The signature covers the id, the source digest and the
// page count. A code whose signature is [SignatureAbsent] or [SignatureUnchecked] proves only what
// DocumentMatches says. Codes are public, so a publishable key may call this. opts may be nil.
func (c *Client) Verify(ctx context.Context, code string, opts *VerifyOptions) (*VerifyResult, error) {
	body := struct {
		*VerifyOptions
		Version int    `json:"version"`
		Code    string `json:"code"`
	}{opts, protocolVersion, code}
	var answer struct {
		VerifyResult
		Valid *bool `json:"valid"`
	}
	if err := c.sendJSON(ctx, http.MethodPost, "/v1/verify", body, &answer); err != nil {
		return nil, err
	}
	if answer.Valid == nil {
		return nil, fmt.Errorf("pressjet: the answer of /v1/verify is not a verification")
	}
	result := answer.VerifyResult
	result.Valid = *answer.Valid
	return &result, nil
}

// Draw draws a flow on fixed pages; the pages of appendPDFs follow, unchanged.
func (c *Client) Draw(ctx context.Context, flow Flow, appendPDFs ...[]byte) ([]byte, error) {
	body := map[string]any{"version": protocolVersion, "flow": flow}
	if len(appendPDFs) > 0 {
		body["appendPdfs"] = encodeAll(appendPDFs)
	}
	return c.send(ctx, http.MethodPost, "/v1/draw", body)
}

// Merge joins PDFs into one, in order.
func (c *Client) Merge(ctx context.Context, pdfs ...[]byte) ([]byte, error) {
	return c.send(ctx, http.MethodPost, "/v1/merge", map[string]any{
		"version": protocolVersion, "pdfs": encodeAll(pdfs),
	})
}

// OverlayMark is content in a box, painted over pages of a PDF by [Client.Overlay].
type OverlayMark struct {
	// Pages are page numbers from 1. Set AllPages instead to paint every page.
	Pages []int
	// AllPages paints every page; Pages must then be empty.
	AllPages bool
	// X and Y place the box's top left corner, in points from the top left corner of the page
	// as shown. Leave both nil to center the box on each page.
	X, Y *float64
	// Width and Height are the box, in points.
	Width, Height float64
	// Content is centered in the box and clipped to it. Fields, links, anchors, page numbers,
	// page breaks and fixed content are refused.
	Content *Node
}

// MarshalJSON writes the mark as the API reads it, with "all" for AllPages.
func (m OverlayMark) MarshalJSON() ([]byte, error) {
	if m.AllPages && len(m.Pages) > 0 {
		return nil, errors.New("pressjet: set Pages or AllPages, not both")
	}
	var pages any = m.Pages
	if m.AllPages {
		pages = "all"
	}
	return json.Marshal(struct {
		Pages   any      `json:"pages"`
		X       *float64 `json:"x,omitempty"`
		Y       *float64 `json:"y,omitempty"`
		Width   float64  `json:"width"`
		Height  float64  `json:"height"`
		Content *Node    `json:"content"`
	}{pages, m.X, m.Y, m.Width, m.Height, m.Content})
}

// Overlay paints marks over the pages of an unsigned PDF, in order. Each mark's content is
// rendered into its box and drawn upright on the page as a reader shows it. [WithFonts] adds
// faces the marks may name in fontFamily.
func (c *Client) Overlay(ctx context.Context, pdf []byte, marks []OverlayMark, opts ...CallOption) ([]byte, error) {
	body := map[string]any{"version": protocolVersion, "pdf": encodeSource(pdf), "marks": marks}
	return c.send(ctx, http.MethodPost, "/v1/overlay", withCallOptions(body, opts))
}

// TextEdit is one change of [Client.EditText]: Find becomes Replace on a page.
type TextEdit struct {
	// Page is the page number, from 1.
	Page int `json:"page"`
	// Find is text as [Client.ReadText] returns it. Case matters.
	Find string `json:"find"`
	// Replace is the new text, without line breaks. Empty removes the old text.
	Replace string `json:"replace"`
	// Occurrence chooses one of several matches, from 1 at the top of the page. Not with All.
	Occurrence int `json:"occurrence,omitempty"`
	// All replaces every match on the page.
	All bool `json:"all,omitempty"`
	// Block looks only in the block with this index.
	Block *int `json:"block,omitempty"`
	// Align is the side of the text that stays in place: auto (the default), left, right or
	// center.
	Align string `json:"align,omitempty"`
}

// EditTextOptions are the options of [Client.EditText].
type EditTextOptions struct {
	// SubstituteMissingGlyphs uses a similar font for characters the PDF's own font lacks.
	// Otherwise they are refused.
	SubstituteMissingGlyphs bool
}

// EditText changes text an unsigned PDF already shows, in order. The new text takes the font, size
// and color of the old, and what follows it moves. [WithFonts] adds faces to substitute from.
// options may be nil.
func (c *Client) EditText(ctx context.Context, pdf []byte, edits []TextEdit, options *EditTextOptions, opts ...CallOption) ([]byte, error) {
	body := map[string]any{"version": protocolVersion, "pdf": encodeSource(pdf), "edits": edits}
	if options != nil && options.SubstituteMissingGlyphs {
		body["onMissingGlyph"] = "substitute"
	}
	return c.send(ctx, http.MethodPost, "/v1/edit-text", withCallOptions(body, opts))
}

// TextBox is a box in points from the top left corner of a page as shown.
type TextBox struct {
	X      float64 `json:"x"`
	Y      float64 `json:"y"`
	Width  float64 `json:"width"`
	Height float64 `json:"height"`
}

// TextLine is one line of a [TextBlock].
type TextLine struct {
	TextBox
	Text string `json:"text"`
}

// TextFont is the font of a [TextBlock].
type TextFont struct {
	Name   string  `json:"name"`
	Size   float64 `json:"size"`
	Bold   bool    `json:"bold"`
	Italic bool    `json:"italic"`
}

// TextBlock is a line or paragraph of a PDF page.
type TextBlock struct {
	TextBox
	// Index is its number on the page, for [TextEdit].
	Index int    `json:"index"`
	Text  string `json:"text"`
	// Align is left, right, center or justify.
	Align    string `json:"align"`
	Editable bool   `json:"editable"`
	// Reason says why it cannot be edited: hidden, clipped, font or shared-actual-text.
	Reason string     `json:"reason,omitempty"`
	Font   TextFont   `json:"font"`
	Lines  []TextLine `json:"lines"`
}

// TextPage is the text of one page of a PDF.
type TextPage struct {
	Page   int     `json:"page"`
	Width  float64 `json:"width"`
	Height float64 `json:"height"`
	// UnreadableText says some text uses a font that cannot be read; it is missing from Blocks.
	UnreadableText bool        `json:"unreadableText"`
	Blocks         []TextBlock `json:"blocks"`
}

// ReadText reads the text blocks of a PDF. pages are numbers from 1; none reads every page.
func (c *Client) ReadText(ctx context.Context, pdf []byte, pages ...int) ([]TextPage, error) {
	body := map[string]any{"version": protocolVersion, "pdf": encodeSource(pdf)}
	if len(pages) > 0 {
		body["options"] = map[string]any{"pages": pages}
	}
	var answer struct {
		Pages []TextPage `json:"pages"`
	}
	if err := c.sendJSON(ctx, http.MethodPost, "/v1/read-text", body, &answer); err != nil {
		return nil, err
	}
	if answer.Pages == nil {
		return nil, errors.New("pressjet: the answer of /v1/read-text has no pages")
	}
	return answer.Pages, nil
}

// Rasterize turns a PDF's pages, or an image, into PNG images. Set opts.MimeType for an image
// input; opts may be nil.
func (c *Client) Rasterize(ctx context.Context, data []byte, opts *RasterOptions) (*RasterResult, error) {
	var answer rasterAnswer
	err := c.sendJSON(ctx, http.MethodPost, "/v1/rasterize", map[string]any{
		"version": protocolVersion, "bytes": encodeSource(data), "options": rasterOptions(opts),
	}, &answer)
	if err != nil {
		return nil, err
	}
	pages, err := answer.decodePages()
	if err != nil {
		return nil, err
	}
	return &RasterResult{TotalPages: answer.TotalPages, Pages: pages}, nil
}

// Sign signs a PDF with the server's certificate, as a PAdES signature in an incremental
// revision: a signed PDF can be signed again and earlier signatures stay valid. A server without
// a certificate refuses with [CodeSigningNotConfigured].
func (c *Client) Sign(ctx context.Context, pdf []byte, signature SignatureDetails) ([]byte, error) {
	signingTime := ""
	if !signature.SigningTime.IsZero() {
		signingTime = signature.SigningTime.UTC().Format(time.RFC3339)
	}
	var certify any
	switch {
	case signature.CertifyLevel != 0:
		if signature.CertifyLevel < 1 || signature.CertifyLevel > 3 {
			return nil, errors.New("pressjet: CertifyLevel is 1, 2 or 3")
		}
		certify = signature.CertifyLevel
	case signature.Certify:
		certify = true
	}
	return c.send(ctx, http.MethodPost, "/v1/sign", map[string]any{
		"version": protocolVersion,
		"pdf":     encodeSource(pdf),
		"signature": struct {
			Name        string            `json:"name"`
			Reason      string            `json:"reason"`
			SigningTime string            `json:"signingTime,omitempty"`
			Certify     any               `json:"certify,omitempty"`
			Level       SignatureLevel    `json:"level,omitempty"`
			Field       string            `json:"field,omitempty"`
			Visible     *VisibleSignature `json:"visible,omitempty"`
			Lock        *FieldLock        `json:"lock,omitempty"`
			Digest      string            `json:"digest,omitempty"`
			RSAPadding  string            `json:"rsaPadding,omitempty"`
			Location    string            `json:"location,omitempty"`
		}{
			signature.Name, signature.Reason, signingTime, certify,
			signature.Level, signature.Field, signature.Visible, signature.Lock, signature.Digest,
			signature.RSAPadding, signature.Location,
		},
	})
}

var templateID = regexp.MustCompile(`^[a-z0-9][a-z0-9-]{0,63}$`)

// RenderTemplate renders application data against a template installed on the server.
func (c *Client) RenderTemplate(ctx context.Context, id string, data map[string]any) ([]byte, error) {
	if !templateID.MatchString(id) {
		return nil, errors.New("invalid template ID")
	}
	if data == nil {
		data = map[string]any{}
	}
	return c.send(ctx, http.MethodPost, "/v1/templates/"+id+"/render",
		map[string]any{"version": protocolVersion, "data": data})
}

// Signing returns the group of stateless signing calls (/v1/signing/*). It needs a secret key
// with the signing permission, and a server with signing keys.
func (c *Client) Signing() *Signing { return &Signing{client: c} }

// Info returns what the server offers and its limits.
func (c *Client) Info(ctx context.Context) (*ServerInfo, error) {
	var info ServerInfo
	if err := c.sendJSON(ctx, http.MethodGet, "/v1/info", nil, &info); err != nil {
		return nil, err
	}
	return &info, nil
}

// Health reports whether the server is up.
func (c *Client) Health(ctx context.Context) (*HealthStatus, error) {
	var health HealthStatus
	if err := c.sendJSON(ctx, http.MethodGet, "/health", nil, &health); err != nil {
		return nil, err
	}
	return &health, nil
}

type rasterAnswer struct {
	TotalPages int `json:"totalPages"`
	Pages      []struct {
		PageNumber int    `json:"pageNumber"`
		DataURL    string `json:"dataUrl"`
		Width      int    `json:"width"`
		Height     int    `json:"height"`
	} `json:"pages"`
}

func (a rasterAnswer) decodePages() ([]PageImage, error) {
	pages := make([]PageImage, 0, len(a.Pages))
	for _, page := range a.Pages {
		png, err := decodeBase64(page.DataURL)
		if err != nil {
			return nil, fmt.Errorf("pressjet: page %d image is not a base64 data URL: %w",
				page.PageNumber, err)
		}
		pages = append(pages, PageImage{
			PageNumber: page.PageNumber, Width: page.Width, Height: page.Height, PNG: png,
		})
	}
	return pages, nil
}

func rasterOptions(opts *RasterOptions) RasterOptions {
	if opts == nil {
		return RasterOptions{}
	}
	return *opts
}

func encodeAll(items [][]byte) []string {
	encoded := make([]string, len(items))
	for i, item := range items {
		encoded[i] = encodeSource(item)
	}
	return encoded
}

// decodeBase64 decodes standard base64 or a data: URL holding it.
func decodeBase64(value string) ([]byte, error) {
	if strings.HasPrefix(value, "data:") {
		marker := strings.Index(value, ";base64,")
		if marker < 0 {
			return nil, errors.New("missing ;base64,")
		}
		value = value[marker+len(";base64,"):]
	}
	return base64.StdEncoding.DecodeString(value)
}

func (c *Client) sendJSON(ctx context.Context, method, path string, body, into any) error {
	data, err := c.send(ctx, method, path, body)
	if err != nil {
		return err
	}
	if err := json.Unmarshal(data, into); err != nil {
		return fmt.Errorf("pressjet: unreadable answer from %s: %w", path, err)
	}
	return nil
}

// send performs a call with retries and returns the body of a 2xx answer.
func (c *Client) send(ctx context.Context, method, path string, body any) ([]byte, error) {
	var payload []byte
	if body != nil {
		var err error
		if payload, err = json.Marshal(body); err != nil {
			return nil, fmt.Errorf("pressjet: cannot encode request: %w", err)
		}
	}
	return c.sendBytes(ctx, method, path, payload, "")
}

func (c *Client) sendBytes(ctx context.Context, method, path string, payload []byte, contentType string) ([]byte, error) {
	if c.timeout > 0 {
		var cancel context.CancelFunc
		ctx, cancel = context.WithTimeout(ctx, c.timeout)
		defer cancel()
	}
	for attempt := 0; ; attempt++ {
		data, retryAfter, err := c.attempt(ctx, method, path, payload, contentType)
		if err == nil {
			return data, nil
		}
		if attempt >= c.maxRetries || !IsRetryable(err) {
			return nil, err
		}
		delay := retryAfter
		if delay <= 0 {
			delay = c.backoff(attempt)
		}
		if deadline, ok := ctx.Deadline(); ok && time.Until(deadline) <= delay {
			return nil, err
		}
		timer := time.NewTimer(delay)
		select {
		case <-ctx.Done():
			timer.Stop()
			return nil, contextError(ctx, err)
		case <-timer.C:
		}
	}
}

// backoff is baseDelay × 2^attempt with ±25% jitter, capped at maxDelay.
func (c *Client) backoff(attempt int) time.Duration {
	delay := float64(c.baseDelay) * math.Pow(2, float64(attempt))
	delay *= 0.75 + mathrand.Float64()*0.5
	return time.Duration(min(delay, float64(c.maxDelay)))
}

// attempt sends one request. It returns the answer body, or an error and the Retry-After wait.
func (c *Client) attempt(ctx context.Context, method, path string, payload []byte, contentType string) ([]byte, time.Duration, error) {
	var reader io.Reader
	if payload != nil {
		reader = bytes.NewReader(payload)
	}
	presigned := ctx.Value(presignedKey{}) != nil
	target := c.baseURL + path
	if presigned {
		target = path
	}
	request, err := http.NewRequestWithContext(ctx, method, target, reader)
	if err != nil {
		return nil, 0, fmt.Errorf("pressjet: cannot make request: %w", err)
	}
	request.Header.Set("User-Agent", userAgent)
	request.Header.Set("Accept", "application/pdf, application/json, application/problem+json")
	request.Header.Set("X-Request-Id", newRequestID())
	if payload != nil {
		request.Header.Set("Content-Type", "application/json")
	}
	if c.apiKey != "" && !presigned {
		request.Header.Set("Authorization", "Bearer "+c.apiKey)
	}
	if !presigned {
		for key, values := range c.headers {
			request.Header[key] = append([]string(nil), values...)
		}
		if extra, ok := ctx.Value(headersKey{}).(http.Header); ok {
			for key, values := range extra {
				request.Header[key] = append([]string(nil), values...)
			}
		}
	}
	if contentType != "" {
		request.Header.Set("Content-Type", contentType)
	}

	response, err := c.httpClient.Do(request)
	if err != nil {
		return nil, 0, contextError(ctx, &ConnectionError{Err: err})
	}
	defer response.Body.Close()

	data, err := c.readBody(response)
	if err != nil {
		if errors.Is(err, ErrResponseTooLarge) {
			return nil, 0, err
		}
		return nil, 0, contextError(ctx, &ConnectionError{Err: err})
	}
	if response.StatusCode >= 200 && response.StatusCode < 300 {
		return data, 0, nil
	}
	if location := response.Header.Get("Location"); location != "" &&
		ctx.Value(redirectsKey{}) != nil && isRedirect(response.StatusCode) {
		return nil, 0, &redirected{location: location}
	}
	problem := parseProblem(response, data, request.Header.Get("X-Request-Id"))
	return nil, problem.RetryAfter, problem
}

func (c *Client) readBody(response *http.Response) ([]byte, error) {
	limit := c.maxResponseBytes
	if limit == math.MaxInt64 {
		limit-- // Reserve one byte to distinguish overflow from an exact fit.
	}
	if response.ContentLength > limit {
		return nil, fmt.Errorf("%w: %d bytes announced, limit %d", ErrResponseTooLarge,
			response.ContentLength, limit)
	}
	data, err := io.ReadAll(io.LimitReader(response.Body, limit+1))
	if err != nil {
		return nil, err
	}
	if int64(len(data)) > limit {
		return nil, fmt.Errorf("%w: limit %d", ErrResponseTooLarge, limit)
	}
	return data, nil
}

// contextError turns a failure caused by the context ending into a timeout or cancellation.
func contextError(ctx context.Context, err error) error {
	switch ctx.Err() {
	case context.DeadlineExceeded:
		cause := errorCause(err)
		if errors.Is(cause, context.DeadlineExceeded) {
			return &TimeoutError{Err: cause}
		}
		return &TimeoutError{Err: fmt.Errorf("%w (%v)", context.DeadlineExceeded, cause)}
	case context.Canceled:
		if errors.Is(err, context.Canceled) {
			return fmt.Errorf("pressjet: request canceled: %w", errorCause(err))
		}
		return fmt.Errorf("pressjet: request canceled: %w (%v)", context.Canceled, err)
	}
	return err
}

func errorCause(err error) error {
	if connection, ok := errors.AsType[*ConnectionError](err); ok {
		return connection.Err
	}
	return err
}

func parseProblem(response *http.Response, data []byte, sentRequestID string) *Error {
	problem := &Error{Status: response.StatusCode}
	var document struct {
		Type      string `json:"type"`
		Title     string `json:"title"`
		Code      string `json:"code"`
		Detail    string `json:"detail"`
		RequestID string `json:"requestId"`
	}
	if json.Unmarshal(data, &document) == nil && document.Code != "" {
		problem.Type = document.Type
		problem.Title = document.Title
		problem.Code = ErrorCode(document.Code)
		problem.Detail = document.Detail
		problem.RequestID = document.RequestID
		problem.Extensions = problemExtensions(data)
	} else {
		problem.Code = HTTPCode(response.StatusCode)
	}
	if problem.Title == "" {
		problem.Title = http.StatusText(response.StatusCode)
		if problem.Title == "" {
			problem.Title = "HTTP " + strconv.Itoa(response.StatusCode)
		}
	}
	if problem.RequestID == "" {
		problem.RequestID = response.Header.Get("X-Request-Id")
	}
	if problem.RequestID == "" {
		problem.RequestID = sentRequestID
	}
	problem.RetryAfter = parseRetryAfter(response.Header.Get("Retry-After"))
	return problem
}

// problemExtensions returns the members of a problem document the Error fields do not hold.
func problemExtensions(data []byte) map[string]json.RawMessage {
	var members map[string]json.RawMessage
	if json.Unmarshal(data, &members) != nil {
		return nil
	}
	for _, known := range []string{"type", "title", "status", "code", "detail", "requestId", "instance"} {
		delete(members, known)
	}
	if len(members) == 0 {
		return nil
	}
	return members
}

// parseRetryAfter reads delay-seconds or an HTTP date.
func parseRetryAfter(value string) time.Duration {
	value = strings.TrimSpace(value)
	if value == "" {
		return 0
	}
	if seconds, err := strconv.ParseFloat(value, 64); err == nil {
		if seconds <= 0 {
			return 0
		}
		return time.Duration(seconds * float64(time.Second))
	}
	if date, err := http.ParseTime(value); err == nil {
		return max(time.Until(date), 0)
	}
	return 0
}

func isRedirect(status int) bool {
	switch status {
	case http.StatusMovedPermanently, http.StatusFound, http.StatusSeeOther,
		http.StatusTemporaryRedirect, http.StatusPermanentRedirect:
		return true
	}
	return false
}

func newRequestID() string {
	var id [12]byte
	_, _ = rand.Read(id[:])
	return hex.EncodeToString(id[:])
}
