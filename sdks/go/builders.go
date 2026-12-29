package pressjet

import (
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"reflect"
	"strconv"
)

// NodeType names the kind of a [Node].
type NodeType string

// Node types.
const (
	NodeDocument NodeType = "document"
	NodePage     NodeType = "page"
	NodeView     NodeType = "view"
	NodeText     NodeType = "text"
	NodeImage    NodeType = "image"
	NodeBarcode  NodeType = "barcode"
	NodeSVG      NodeType = "svg"
	NodeTable    NodeType = "table"
	NodeChart    NodeType = "chart"
)

// PageSize is a named paper size, optionally followed by landscape or portrait
// ("A4 landscape"), or a width and a height with units ("210mm 297mm").
type PageSize string

// Named page sizes.
const (
	A4     PageSize = "A4"
	A5     PageSize = "A5"
	Letter PageSize = "LETTER"
	Legal  PageSize = "LEGAL"
)

// Role is a node's place in the logical structure of a tagged (PDF/UA) document.
type Role string

// Roles.
const (
	RoleHeading    Role = "heading"
	RoleParagraph  Role = "paragraph"
	RoleList       Role = "list"
	RoleListItem   Role = "listItem"
	RoleLabel      Role = "label"
	RoleListBody   Role = "listBody"
	RoleTable      Role = "table"
	RoleTableHead  Role = "tableHead"
	RoleTableBody  Role = "tableBody"
	RoleRow        Role = "row"
	RoleHeaderCell Role = "headerCell"
	RoleCell       Role = "cell"
	RoleFigure     Role = "figure"
	RoleCaption    Role = "caption"
	RoleSection    Role = "section"
	RoleQuote      Role = "quote"
	// RoleArtifact leaves decoration out of the logical structure.
	RoleArtifact Role = "artifact"
)

// Standard is a PDF standard a document is written to and validated against.
type Standard string

// Standards.
const (
	// StandardPDFA2B is PDF/A-2b, for archiving; it needs a creation date.
	StandardPDFA2B Standard = "pdf-a-2b"
	StandardPDFA3B Standard = "pdf-a-3b"
	StandardPDFA4  Standard = "pdf-a-4"
	StandardPDFA4F Standard = "pdf-a-4f"
	// StandardPDFUA1 is PDF/UA-1, for accessibility; it needs a title and a language.
	StandardPDFUA1 Standard = "pdf-ua-1"
	// StandardPDFUA2 is PDF 2.0 accessibility and needs a title and language.
	StandardPDFUA2 Standard = "pdf-ua-2"
)

// Conformance lists the standards a PDF is written to and validated against. It is sent as an
// array and read from a single standard or an array.
type Conformance []Standard

// UnmarshalJSON reads one standard or an array of them.
func (c *Conformance) UnmarshalJSON(data []byte) error {
	if string(data) == "null" {
		return nil
	}
	var one Standard
	if err := json.Unmarshal(data, &one); err == nil {
		*c = Conformance{one}
		return nil
	}
	var list []Standard
	if err := json.Unmarshal(data, &list); err != nil {
		return errors.New("pressjet: conformance must be a standard or an array of standards")
	}
	*c = list
	return nil
}

// BarcodeFormat is the symbology of a [Barcode] or of a document's [Verification] code.
type BarcodeFormat string

// Barcode formats.
const (
	BarcodeQR         BarcodeFormat = "qr"
	BarcodePDF417     BarcodeFormat = "pdf417"
	BarcodeDataMatrix BarcodeFormat = "datamatrix"
	// BarcodeCode128 is a linear code that holds printable ASCII only. A [Verification] code
	// cannot use it.
	BarcodeCode128 BarcodeFormat = "code128"
)

// ErrorCorrection is a barcode's error correction: a QR level such as [ErrorCorrectionM], or a
// PDF417 level from 0 to 8 made with [PDF417Level]. PDF417 levels are sent as JSON numbers.
type ErrorCorrection string

// QR error correction levels.
const (
	ErrorCorrectionL ErrorCorrection = "L"
	// ErrorCorrectionM is the QR default.
	ErrorCorrectionM ErrorCorrection = "M"
	ErrorCorrectionQ ErrorCorrection = "Q"
	ErrorCorrectionH ErrorCorrection = "H"
)

// PDF417Level is a PDF417 error correction level from 0 to 8, such as 3.
func PDF417Level(level int) ErrorCorrection { return ErrorCorrection(strconv.Itoa(level)) }

// MarshalJSON writes PDF417 levels as numbers and QR levels as strings.
func (e ErrorCorrection) MarshalJSON() ([]byte, error) {
	if level, err := strconv.Atoi(string(e)); err == nil {
		return json.Marshal(level)
	}
	return json.Marshal(string(e))
}

// UnmarshalJSON reads an integer level or a named one.
func (e *ErrorCorrection) UnmarshalJSON(data []byte) error {
	var level int
	if err := json.Unmarshal(data, &level); err == nil {
		*e = PDF417Level(level)
		return nil
	}
	var name string
	if err := json.Unmarshal(data, &name); err != nil {
		return errors.New("pressjet: error correction must be an integer or a string")
	}
	*e = ErrorCorrection(name)
	return nil
}

// LineMetrics is how tall a document's lines are, from its fonts' ascent, descent and line gap.
type LineMetrics string

// Line metrics.
const (
	// LineMetricsFont takes each font's metrics as they are; it is the default.
	LineMetricsFont LineMetrics = "font"
	// LineMetricsPixel rounds each metric to a whole CSS pixel first, as Chromium sets lines.
	// It also allows a line break after a hyphen between a letter or digit and a digit, as
	// Chromium does.
	LineMetricsPixel LineMetrics = "pixel"
)

// VerificationPosition is where a [Verification] code is printed on each page.
type VerificationPosition string

// Verification code positions.
const (
	// VerificationBottomRight is the default.
	VerificationBottomRight  VerificationPosition = "bottom-right"
	VerificationBottomLeft   VerificationPosition = "bottom-left"
	VerificationBottomCenter VerificationPosition = "bottom-center"
	VerificationTopRight     VerificationPosition = "top-right"
	VerificationTopLeft      VerificationPosition = "top-left"
	// VerificationLeftEdge and VerificationRightEdge run the code and its caption up the page's
	// side margin.
	VerificationLeftEdge  VerificationPosition = "left-edge"
	VerificationRightEdge VerificationPosition = "right-edge"
)

// Verification adds a verification code to the margin of every page: the document id, a digest
// of the source, the page number and total, and, when the server holds a verification key, an
// Ed25519 signature. [Client.Verify] reads a scanned code back. The code is sized to fit the
// page's margin so it never covers content. Zero fields take the server's defaults.
type Verification struct {
	// ID is the document's reference, such as a contract number, matching
	// ^[A-Za-z0-9_.:/-]{1,64}$.
	ID string `json:"id"`
	// URL is where a phone camera opens the code: an https URL of at most 200 characters. The
	// code carries it with id, v, d, p and s query parameters; without it the code is the text
	// PJV1:id:digest:page/total:signature.
	URL string `json:"url,omitempty"`
	// Format is [BarcodeQR] (the default), [BarcodePDF417] or [BarcodeDataMatrix].
	Format BarcodeFormat `json:"format,omitempty"`
	// Position is one of the Verification position constants; [VerificationBottomRight] by
	// default.
	Position VerificationPosition `json:"position,omitempty"`
	// Size is the code's short side in points, 18 to 144 (72 by default), reduced when the margin
	// is smaller.
	Size float64 `json:"size,omitempty"`
	// Inset is the distance from the page edge in points, 0 to 144; use [Float] to set it. By
	// default the code is centred in the margin.
	Inset *float64 `json:"inset,omitempty"`
	// Caption prints the id and page number beside the code; true by default. Use [Bool].
	Caption *bool `json:"caption,omitempty"`
}

// DefaultPageNumberTemplate is the template [PageNumber] uses when given an empty one.
const DefaultPageNumberTemplate = "{pageNumber} / {totalPages}"

// Node is one node of a document tree. It is a plain value that serializes to
// {"type", "properties", "children"} as spec/document.schema.json expects. Children holds
// strings (inside text) and *Node values. The builders are the usual way to make one.
type Node struct {
	Type       NodeType   `json:"type"`
	Properties Properties `json:"properties"`
	Children   []any      `json:"children"`
}

// Properties holds every node property. Each node type uses only some of them; unset ones are
// omitted from the JSON.
type Properties struct {
	// Title and Author apply to the document.
	Title  string `json:"title,omitempty"`
	Author string `json:"author,omitempty"`
	// Lang is the document's language, such as en or es-MX, or the language of a view or text
	// ([ViewProps.Lang], [TextProps.Lang]). PDF/UA-1 needs the document's.
	Lang string `json:"lang,omitempty"`
	// HyphenationExceptions are words Style.Hyphens "auto" breaks only where a "-" marks them,
	// such as "Press-jet"; a word without one is never broken. Up to 256 words of letters, each
	// once.
	HyphenationExceptions []string `json:"hyphenationExceptions,omitempty"`
	// Created is when the document was made, ISO 8601 such as "2026-11-01T09:00:00Z".
	// PDF/A-2b needs it; the engine reads no clock.
	Created string `json:"created,omitempty"`
	// Conformance lists the standards the PDF is written to and validated against.
	Conformance Conformance `json:"conformance,omitempty"`
	// Verification prints a verification code on every page of the document.
	Verification    *Verification    `json:"verification,omitempty"`
	AssociatedFiles []AssociatedFile `json:"associatedFiles,omitempty"`
	FacturX         string           `json:"facturX,omitempty"`
	// ShrinkToFit draws content wider than its page smaller, by one scale for the whole
	// document and no less than two thirds, as Chromium prints it.
	ShrinkToFit bool `json:"shrinkToFit,omitempty"`
	// LineMetrics sets how tall the document's lines are; empty is [LineMetricsFont].
	LineMetrics LineMetrics `json:"lineMetrics,omitempty"`
	// SplitMinHeight counts the MinHeight of a view or a text once over the pages it spans, as
	// Chromium counts min-height; without it each part after a page break keeps the whole
	// MinHeight.
	SplitMinHeight bool `json:"splitMinHeight,omitempty"`
	// SplitFlexMargins splits a flex item's margin at a page break, as Chromium does; without it
	// a margin at an unforced break is dropped, as in block flow.
	SplitFlexMargins bool `json:"splitFlexMargins,omitempty"`
	// EvenColumnShare makes balanced columns an even share of their content tall whenever it
	// fits them, as Chromium balances columns; without it they are as tall as the tallest column.
	EvenColumnShare bool   `json:"evenColumnShare,omitempty"`
	Pagination      string `json:"pagination,omitempty"`
	Kind            string `json:"kind,omitempty"`
	Name            string `json:"name,omitempty"`
	Label           string `json:"label,omitempty"`
	FieldValue      any    `json:"-"`
	ReadOnly        bool   `json:"readOnly,omitempty"`
	Required        bool   `json:"required,omitempty"`
	// Placeholder is drawn in a text field while it is empty; never the field's value.
	Placeholder string `json:"placeholder,omitempty"`
	// PlaceholderColor is the placeholder's RGB colour, 0 to 1 each; grey (#757575) when nil.
	PlaceholderColor []float64      `json:"placeholderColor,omitempty"`
	Options          []any          `json:"options,omitempty"`
	SelectedIndices  []int          `json:"selectedIndices,omitzero"`
	ListRows         []any          `json:"listRows,omitempty"`
	Multiple         bool           `json:"multiple,omitempty"`
	Appearance       map[string]any `json:"appearance,omitempty"`
	// Size applies to a page.
	Size  PageSize `json:"size,omitempty"`
	Style *Style   `json:"style,omitempty"`
	// Fixed repeats the node on every page its parent spans (headers, footers).
	Fixed *bool `json:"fixed,omitempty"`
	// HideOnFirstPage, with Fixed, leaves the node off the first page it would repeat on, such
	// as a running header that starts on page 2.
	HideOnFirstPage *bool `json:"hideOnFirstPage,omitempty"`
	// Wrap false keeps the node on one page, moving it whole to the next.
	Wrap *bool `json:"wrap,omitempty"`
	// Break starts the node on a new page.
	Break *bool `json:"break,omitempty"`
	// BreakPage starts the node on a new page also inside a view's columns, where Break starts
	// the next column; sent as break "page". Elsewhere it is the same as Break.
	BreakPage bool `json:"-"`
	// KeepTogether moves a view or text whole when it fits on a page. Taller ones can split.
	KeepTogether *bool `json:"keepTogether,omitempty"`
	// PageNumberText replaces a text node's children; {pageNumber} and {totalPages} are filled in.
	PageNumberText string `json:"pageNumberText,omitempty"`
	// Href links text or an image to an HTTP(S) URL or a named destination starting with #.
	Href string `json:"href,omitempty"`
	// Src is an image's PNG or JPEG bytes as base64, or a data: URL, or an svg's markup.
	Src string `json:"src,omitempty"`
	// InlineBaseline reserves the parent font's descent after an inline image.
	InlineBaseline *bool `json:"inlineBaseline,omitempty"`
	// PixelSize gives an image without a width the size of its file, a CSS pixel for each of its
	// pixels, instead of filling the room.
	PixelSize *bool `json:"pixelSize,omitempty"`
	// InlineMiddle sits a text, image or svg on the baseline with its middle half the parent
	// font's x-height above the parent's baseline, as CSS vertical-align: middle does.
	InlineMiddle *bool `json:"inlineMiddle,omitempty"`
	// Format is a barcode's symbology.
	Format BarcodeFormat `json:"format,omitempty"`
	// Value is what a barcode holds, 1 to 4000 characters; {pageNumber} and {totalPages} are
	// replaced on each page.
	Value string `json:"value,omitempty"`
	// ErrorCorrection is a QR or PDF417 barcode's error correction; other formats refuse it.
	ErrorCorrection ErrorCorrection `json:"errorCorrection,omitempty"`
	// Columns is a PDF417 barcode's data columns, 1 to 30; by default the symbol takes the shape
	// of its box.
	Columns int `json:"columns,omitempty"`
	// TableColumns are a table's columns, left to right, sent as its "columns" property.
	TableColumns []TableColumn `json:"-"`
	// AutoTableColumns sizes the columns of a view's rows by their narrowest and widest
	// content, as Chromium's automatic table layout does.
	AutoTableColumns *bool `json:"autoTableColumns,omitempty"`
	// ContinueText, on a wrapping row of text and boxes, starts a text that does not fit beside
	// the item before it in the room left on that line, its other lines at the row's edge, as
	// CSS inline layout does.
	ContinueText *bool `json:"continueText,omitempty"`
	// RepeatAtFoot repeats a view written after its parent's content (a table's footer row)
	// under the part of the parent on every page, leaving room for it at each page break.
	RepeatAtFoot *bool `json:"repeatAtFoot,omitempty"`
	// SharedColumn is the column, 0 to 255, a view or text in a row sits in when the rows'
	// parent view sets AutoTableColumns. Use [Int] for column 0.
	SharedColumn *int `json:"sharedColumn,omitempty"`
	// ColumnWidth is the width in points a cell over one column states for its column in an
	// AutoTableColumns view, as an HTML cell's width: the column's widest, never less than its
	// content's narrowest. Other columns take the room left and give it up first.
	ColumnWidth float64 `json:"columnWidth,omitempty"`
	// ColumnShare is the part of the table, in percent, such a cell asks for its column instead,
	// as an HTML cell's percentage width: above 0 and at most 100.
	ColumnShare float64 `json:"columnShare,omitempty"`
	// ColumnSpan is how many columns a cell or headerCell spans, 1 to 64.
	ColumnSpan int `json:"columnSpan,omitempty"`
	// ColumnLayout sets a view's content in columns, sent as its "columns" property.
	ColumnLayout *Columns `json:"-"`
	// SpanColumns makes a view or text that is not a table cell take the whole width of the
	// columns it is in, sent as columnSpan "all".
	SpanColumns bool `json:"-"`
	// Rows are a table's rows, each a list of one cell per column: a string, a number, nil for
	// an empty cell, or a block *Node.
	Rows [][]any `json:"rows,omitempty"`
	// HeaderStyle and RowStyle style a table's header row and each body row, over the defaults.
	HeaderStyle *Style `json:"headerStyle,omitempty"`
	RowStyle    *Style `json:"rowStyle,omitempty"`
	// RepeatHeader false prints a table's header row only on the first page of the table.
	RepeatHeader *bool `json:"repeatHeader,omitempty"`
	// Categories are a chart's categories, or a pie or donut's slice names. Series are the
	// series of a bar, line, area, pie or donut chart, and Points those of a scatter chart.
	Categories  []string      `json:"categories,omitempty"`
	Series      []ChartSeries `json:"series,omitempty"`
	Points      []ChartPoints `json:"points,omitempty"`
	Stacked     *bool         `json:"stacked,omitempty"`
	Horizontal  *bool         `json:"horizontal,omitempty"`
	Legend      ChartLegend   `json:"legend,omitempty"`
	ValueLabels *bool         `json:"valueLabels,omitempty"`
	Grid        *bool         `json:"grid,omitempty"`
	DataTable   *bool         `json:"dataTable,omitempty"`
	Axis        *ChartAxis    `json:"axis,omitempty"`
	// KeepWithNext allows no page break between the node and the start of the next one (CSS
	// break-after: avoid).
	KeepWithNext *bool `json:"keepWithNext,omitempty"`
	// Role is the node's place in the logical structure of a tagged (PDF/UA) document.
	Role Role `json:"role,omitempty"`
	// Level is a heading's level, 1 to 6.
	Level int `json:"level,omitempty"`
	// Alt is the alternative text of an image or figure.
	Alt string `json:"alt,omitempty"`
	// ID is a unique name matching ^[A-Za-z0-9_.:-]{1,64}$: the layout report lists where the
	// node was placed ([CheckResult].Anchors), and the PDF carries it as a named destination.
	ID string `json:"id,omitempty"`
}

// MarshalJSON writes TableColumns or ColumnLayout as the "columns" property, SpanColumns as
// columnSpan "all" and BreakPage as break "page", when they are set.
func (p Properties) MarshalJSON() ([]byte, error) {
	type plain Properties
	var pageBreak any
	if p.BreakPage {
		pageBreak = "page"
	} else if p.Break != nil {
		pageBreak = *p.Break
	}
	if p.Kind != "" {
		return json.Marshal(struct {
			plain
			Break any `json:"break,omitempty"`
			Value any `json:"value,omitempty"`
		}{plain(p), pageBreak, p.FieldValue})
	}
	if p.TableColumns == nil && p.ColumnLayout == nil && !p.SpanColumns && !p.BreakPage {
		return json.Marshal(plain(p))
	}
	var columns, span any
	switch {
	case p.TableColumns != nil:
		columns = p.TableColumns
	case p.ColumnLayout != nil:
		columns = p.ColumnLayout
	case p.Columns != 0:
		columns = p.Columns
	}
	if p.SpanColumns {
		span = "all"
	} else if p.ColumnSpan != 0 {
		span = p.ColumnSpan
	}
	return json.Marshal(struct {
		plain
		Break      any `json:"break,omitempty"`
		Columns    any `json:"columns,omitempty"`
		ColumnSpan any `json:"columnSpan,omitempty"`
	}{plain(p), pageBreak, columns, span})
}

// UnmarshalJSON preserves checkbox booleans and the existing barcode string value, and reads a
// view's columns object into ColumnLayout, columnSpan "all" into SpanColumns and break "page"
// into BreakPage.
func (p *Properties) UnmarshalJSON(data []byte) error {
	type plain Properties
	decoded := struct {
		*plain
		Break      json.RawMessage `json:"break"`
		Value      json.RawMessage `json:"value"`
		Columns    json.RawMessage `json:"columns"`
		ColumnSpan json.RawMessage `json:"columnSpan"`
	}{plain: (*plain)(p)}
	if err := json.Unmarshal(data, &decoded); err != nil {
		return err
	}
	if string(decoded.Break) == `"page"` {
		p.BreakPage = true
	} else if decoded.Break != nil {
		if err := json.Unmarshal(decoded.Break, &p.Break); err != nil {
			return err
		}
	}
	if err := p.readColumns(decoded.Columns, decoded.ColumnSpan); err != nil || decoded.Value == nil {
		return err
	}
	if p.Kind != "" {
		return json.Unmarshal(decoded.Value, &p.FieldValue)
	}
	return json.Unmarshal(decoded.Value, &p.Value)
}

// readColumns reads the "columns" and "columnSpan" properties, each a number or a view's
// columns object and "all".
func (p *Properties) readColumns(columns, span json.RawMessage) error {
	if len(columns) > 0 && columns[0] == '{' {
		p.ColumnLayout = new(Columns)
		if err := json.Unmarshal(columns, p.ColumnLayout); err != nil {
			return err
		}
	} else if columns != nil {
		if err := json.Unmarshal(columns, &p.Columns); err != nil {
			return err
		}
	}
	if string(span) == `"all"` {
		p.SpanColumns = true
	} else if span != nil {
		return json.Unmarshal(span, &p.ColumnSpan)
	}
	return nil
}

// ColumnFill decides how a [Columns] view shares its content between its columns.
type ColumnFill string

// ColumnFill values.
const (
	// ColumnFillBalance, the default, makes the columns as equal in height as the content allows.
	ColumnFillBalance ColumnFill = "balance"
	// ColumnFillAuto fills each column before the next, as pages are filled.
	ColumnFillAuto ColumnFill = "auto"
)

// Columns sets a view's content in columns, as CSS multi-column layout does ([ViewProps.Columns]).
// Set Count, Width or both: Count columns, or as many at least Width points wide as fit, or the
// smaller of the two. Columns do not nest.
type Columns struct {
	// Count is how many columns, 1 to 32.
	Count int `json:"count,omitempty"`
	// Width is the narrowest a column may be, in points.
	Width float64 `json:"width,omitempty"`
	// Gap is the space between two columns, in points; one em of the view's FontSize when nil.
	// Use [Float] to set it.
	Gap *float64 `json:"gap,omitempty"`
	// Rule is a line in the middle of each gap, written as a border: "1pt solid #999999", the
	// style solid, dashed, dotted or none.
	Rule string `json:"rule,omitempty"`
	// Fill is how the content is shared between the columns; empty is [ColumnFillBalance].
	Fill ColumnFill `json:"fill,omitempty"`
}

// TableColumn is a column of a [Table].
type TableColumn struct {
	// Header is the text of the header cell. A table whose headers are all empty has no header
	// row.
	Header string `json:"header,omitempty"`
	// Width is the column's width: [Pt], or a length such as Len("25mm") or [Pct]. Without one
	// the column takes an equal share of what is left.
	Width *Length `json:"width,omitempty"`
	// Align is [TextAlignLeft], [TextAlignCenter] or [TextAlignRight].
	Align TextAlign `json:"align,omitempty"`
	// Style applies to every cell of the column, header included.
	Style *Style `json:"style,omitempty"`
}

// ChartKind is the kind of a [Chart].
type ChartKind string

// The kinds of chart.
const (
	ChartBar     ChartKind = "bar"
	ChartLine    ChartKind = "line"
	ChartArea    ChartKind = "area"
	ChartPie     ChartKind = "pie"
	ChartDonut   ChartKind = "donut"
	ChartScatter ChartKind = "scatter"
)

// ChartLegend is where a chart's legend goes.
type ChartLegend string

// The places of a legend.
const (
	LegendNone   ChartLegend = "none"
	LegendTop    ChartLegend = "top"
	LegendBottom ChartLegend = "bottom"
	LegendRight  ChartLegend = "right"
)

// ChartSeries is a series of a bar, line, area, pie or donut chart.
type ChartSeries struct {
	// Name is shown in the legend and heads the series' row of the data table.
	Name string `json:"name,omitempty"`
	// Values are the series' values, one per category; every value is finite.
	Values []float64 `json:"values"`
	// Color is #rgb or #rrggbb; by default one of the palette's twelve, in order.
	Color string `json:"color,omitempty"`
}

// ChartPoints is a series of a scatter chart.
type ChartPoints struct {
	// Name is shown in the legend and heads the series' row of the data table.
	Name string `json:"name,omitempty"`
	// Values are the [x, y] points.
	Values [][2]float64 `json:"values"`
	// Color is #rgb or #rrggbb; by default one of the palette's twelve, in order.
	Color string `json:"color,omitempty"`
}

// ChartAxis is the value axis of a chart (the vertical one of a scatter chart).
type ChartAxis struct {
	// Minimum and Maximum are the values at the axis' start and end; use a pointer such as
	// new(0.0) to pin one, zero included.
	Minimum *float64 `json:"minimum,omitempty"`
	Maximum *float64 `json:"maximum,omitempty"`
	// Title is the axis title, such as a unit.
	Title string `json:"title,omitempty"`
}

// MarshalJSON always writes children as an array, never null.
func (n Node) MarshalJSON() ([]byte, error) {
	type plain Node
	if n.Children == nil {
		n.Children = []any{}
	}
	return json.Marshal(plain(n))
}

// AssociatedFile embeds a file in a PDF/A-3b or PDF/A-4f document.
type AssociatedFile struct {
	Name        string `json:"name"`
	MediaType   string `json:"mediaType"`
	Description string `json:"description"`
	// Relationship is source, data, or supplement.
	Relationship string `json:"relationship"`
	// Bytes are sent as standard base64.
	Bytes []byte `json:"base64"`
}

// FieldProps are the properties of a page-level interactive PDF field.
type FieldProps struct {
	Kind  string
	Name  string
	Label string
	Style *Style
	// Value is text, a checkbox state or the selected export value(s).
	Value    any
	ReadOnly bool
	Required bool
	// Placeholder is drawn in a text field while it is empty; never the field's value.
	Placeholder string
	// PlaceholderColor is the placeholder's RGB colour, 0 to 1 each; grey (#757575) when nil.
	PlaceholderColor []float64
	Options          []any
	SelectedIndices  []int
	ListRows         []any
	Multiple         bool
	Appearance       map[string]any
}

// DocumentProps are the properties of [Document].
type DocumentProps struct {
	Title  string
	Author string
	// Lang is the document's language, such as en or es-MX. PDF/UA-1 needs it.
	Lang string
	// HyphenationExceptions are words Style.Hyphens "auto" breaks only where a "-" marks them,
	// such as "Press-jet"; a word without one is never broken. Up to 256 words of letters, each
	// once.
	HyphenationExceptions []string
	// Created is when the document was made, ISO 8601; PDF/A-2b needs it. A [time.Time]
	// formatted with [time.RFC3339] fits.
	Created     string
	Conformance Conformance
	// Verification prints a verification code on every page.
	Verification    *Verification
	AssociatedFiles []AssociatedFile
	FacturX         string
	// ShrinkToFit draws content wider than its page smaller, as Chromium prints it.
	ShrinkToFit bool
	// LineMetrics sets how tall lines are; empty is [LineMetricsFont].
	LineMetrics LineMetrics
	// SplitMinHeight counts the MinHeight of a view or a text once over the pages it spans, as Chromium does.
	SplitMinHeight bool
	// SplitFlexMargins splits a flex item's margin at a page break, as Chromium does.
	SplitFlexMargins bool
	// EvenColumnShare balances columns to an even share of their content, as Chromium does.
	EvenColumnShare bool
	// Pagination selects smart (default) or chromium.
	Pagination string
}

// PageProps are the properties of [Page].
type PageProps struct {
	Size  PageSize
	Style *Style
}

// ViewProps are the properties of [View]. Use [Bool] for Fixed, Wrap, Break, KeepTogether and
// KeepWithNext. Role, Level, Alt and ID are described at [Properties].
type ViewProps struct {
	Style           *Style
	Fixed           *bool
	HideOnFirstPage *bool
	Wrap            *bool
	Break           *bool
	BreakPage       bool
	KeepTogether    *bool
	KeepWithNext    *bool
	// AutoTableColumns sizes the columns of the view's rows by their narrowest and widest
	// content, as Chromium's automatic table layout does.
	AutoTableColumns *bool
	// RepeatAtFoot repeats the view, written after its parent's content (a table's footer
	// row), under the part of the parent on every page, leaving room for it at each page break.
	RepeatAtFoot *bool
	// SharedColumn and ColumnSpan place the view in a column of such a table, as a cell;
	// ColumnWidth states the width in points of its
	// column and ColumnShare its part of the table in percent.
	SharedColumn *int
	ColumnSpan   int
	ColumnWidth  float64
	ColumnShare  float64
	// Columns sets the view's content in columns, as CSS multi-column layout does.
	Columns *Columns
	// SpanColumns makes the view take the whole width of the columns it is in (CSS
	// column-span: all).
	SpanColumns bool
	Role        Role
	Level       int
	// Lang is the language of this view's text, such as es; Style.Hyphens "auto" divides words by
	// it.
	Lang string
	Alt  string
	ID   string
}

// TextProps are the properties of [Text]. Use [Bool] for Fixed, Wrap, Break, KeepTogether and
// KeepWithNext. Role, Level, Alt and ID are described at [Properties].
type TextProps struct {
	Style           *Style
	Fixed           *bool
	HideOnFirstPage *bool
	Wrap            *bool
	Break           *bool
	BreakPage       bool
	KeepTogether    *bool
	KeepWithNext    *bool
	Role            Role
	Level           int
	// Lang is the language of this text, such as es; Style.Hyphens "auto" divides words by it.
	Lang string
	Alt  string
	ID   string
	Href string
	// SharedColumn and ColumnSpan place the text in a column of an AutoTableColumns view's
	// rows, as a cell; ColumnWidth states the width in points of its
	// column and ColumnShare its part of the table in percent.
	SharedColumn *int
	ColumnSpan   int
	ColumnWidth  float64
	ColumnShare  float64
	// SpanColumns makes the text take the whole width of the columns it is in (CSS
	// column-span: all).
	SpanColumns bool
	// InlineMiddle is described at [Properties].
	InlineMiddle *bool
}

// ImageProps are the properties of [Image].
type ImageProps struct {
	// Src is the image: []byte holding PNG or JPEG data (base64-encoded for you), or a string
	// that is already base64 or a data: URL (sent unchanged).
	Src             any
	Style           *Style
	Fixed           *bool
	HideOnFirstPage *bool
	Wrap            *bool
	Break           *bool
	BreakPage       bool
	// KeepWithNext, Role, Alt and ID are described at [Properties].
	KeepWithNext   *bool
	Role           Role
	Alt            string
	ID             string
	InlineBaseline *bool
	// InlineMiddle is described at [Properties].
	InlineMiddle *bool
	Href         string
}

// BarcodeProps are the properties of [Barcode]. Format and Value are required.
type BarcodeProps struct {
	Format BarcodeFormat
	// Value is what the code holds, 1 to 4000 characters; {pageNumber} and {totalPages} are
	// replaced on each page.
	Value string
	// ErrorCorrection is a QR level ([ErrorCorrectionM] by default) or, for PDF417,
	// [PDF417Level] (chosen by the data size by default). Other formats refuse it.
	ErrorCorrection ErrorCorrection
	// Columns is the PDF417 data columns, 1 to 30.
	Columns int
	// Style's Color sets the dark modules.
	Style           *Style
	Fixed           *bool
	HideOnFirstPage *bool
	Wrap            *bool
	Break           *bool
	BreakPage       bool
	// KeepWithNext, Role, Alt and ID are described at [Properties]. Alt is "Barcode" when empty.
	KeepWithNext *bool
	Role         Role
	Alt          string
	ID           string
}

// SVGProps are the properties of [SVG].
type SVGProps struct {
	// Src is the SVG markup, up to 128 KB, in the SVG namespace with a viewBox or dimensions.
	Src string
	// Href links the artwork to an HTTP(S) URL or a named destination starting with #.
	Href            string
	Style           *Style
	Fixed           *bool
	HideOnFirstPage *bool
	Wrap            *bool
	Break           *bool
	BreakPage       bool
	// KeepWithNext, Role, Alt and ID are described at [Properties].
	KeepWithNext *bool
	Role         Role
	Alt          string
	ID           string
	// InlineMiddle is described at [Properties].
	InlineMiddle *bool
}

// ChartProps are the properties of [Chart]. Kind is required. Use [Bool] for Stacked,
// Horizontal, ValueLabels, Grid (true unless set), DataTable and the other flags.
type ChartProps struct {
	Kind ChartKind
	// Alt is what the chart shows, for assistive technology; PDF/UA needs it.
	Alt string
	// Categories are the category of each value, or each slice's name for a pie or donut.
	Categories []string
	// Series are for bar, line, area, pie and donut charts (a pie or donut takes one); Points
	// are for scatter charts. Each takes 1 to 12.
	Series []ChartSeries
	Points []ChartPoints
	// Stacked sits each series on the ones before it; Horizontal grows bars from the left.
	Stacked    *bool
	Horizontal *bool
	// Legend defaults to the right of a pie or donut, the bottom of a chart with several
	// series, and none otherwise.
	Legend      ChartLegend
	ValueLabels *bool
	Grid        *bool
	// DataTable adds an invisible table so tagged output carries every number.
	DataTable *bool
	Axis      *ChartAxis
	// Style's Width and Height are the chart's size in points (by default 360 by 200); its
	// FontSize sizes the labels.
	Style *Style
	// KeepWithNext, Break and ID are described at [Properties].
	KeepWithNext *bool
	Break        *bool
	BreakPage    bool
	ID           string
}

// PageNumberProps are the properties of [PageNumber]. Fixed defaults to true; HideOnFirstPage
// leaves the number off the first page.
type PageNumberProps struct {
	Style           *Style
	Fixed           *bool
	HideOnFirstPage *bool
}

// TableProps are the properties of [Table]. Columns is required (1 to 50).
type TableProps struct {
	Columns []TableColumn
	// Rows hold one cell per column: a string, a number, nil for an empty cell, or a block node.
	Rows [][]any
	// Style styles the table's view; HeaderStyle and RowStyle style the header row and each body
	// row, over the defaults.
	Style       *Style
	HeaderStyle *Style
	RowStyle    *Style
	// RepeatHeader false prints the header row only on the first page of the table.
	RepeatHeader *bool
	// KeepWithNext, Break and ID are described at [Properties].
	KeepWithNext *bool
	Break        *bool
	BreakPage    bool
	ID           string
}

// Document makes the root node. Children are pages; nil values are dropped and slices are
// flattened.
func Document(props DocumentProps, pages ...any) *Node {
	return &Node{
		Type: NodeDocument,
		Properties: Properties{
			Title: props.Title, Author: props.Author, Lang: props.Lang, Created: props.Created,
			Conformance: props.Conformance, Verification: props.Verification,
			AssociatedFiles: props.AssociatedFiles, FacturX: props.FacturX,
			HyphenationExceptions: props.HyphenationExceptions, ShrinkToFit: props.ShrinkToFit,
			LineMetrics: props.LineMetrics, SplitMinHeight: props.SplitMinHeight,
			SplitFlexMargins: props.SplitFlexMargins, EvenColumnShare: props.EvenColumnShare,
			Pagination: props.Pagination,
		},
		Children: children(pages),
	}
}

// Page makes a page template. Content that does not fit continues on new pages of the same
// size and style.
func Page(props PageProps, nodes ...any) *Node {
	return &Node{
		Type:       NodePage,
		Properties: Properties{Size: props.Size, Style: props.Style},
		Children:   children(nodes),
	}
}

// Field places an interactive widget directly on a page.
func Field(props FieldProps) *Node {
	return &Node{
		Type: "field",
		Properties: Properties{
			Kind: props.Kind, Name: props.Name, Label: props.Label,
			Style: props.Style, FieldValue: props.Value, ReadOnly: props.ReadOnly, Required: props.Required,
			Placeholder: props.Placeholder, PlaceholderColor: props.PlaceholderColor,
			Options: props.Options, SelectedIndices: props.SelectedIndices, ListRows: props.ListRows,
			Multiple: props.Multiple, Appearance: props.Appearance,
		},
	}
}

// View makes a flexbox container, like a div.
func View(props ViewProps, nodes ...any) *Node {
	return &Node{
		Type: NodeView,
		Properties: Properties{
			Style: props.Style, Fixed: props.Fixed, HideOnFirstPage: props.HideOnFirstPage,
			Wrap: props.Wrap, Break: props.Break, BreakPage: props.BreakPage,
			KeepTogether: props.KeepTogether, KeepWithNext: props.KeepWithNext,
			AutoTableColumns: props.AutoTableColumns, RepeatAtFoot: props.RepeatAtFoot,
			SharedColumn: props.SharedColumn, ColumnSpan: props.ColumnSpan,
			ColumnWidth: props.ColumnWidth, ColumnShare: props.ColumnShare, ColumnLayout: props.Columns, SpanColumns: props.SpanColumns,
			Role: props.Role, Level: props.Level, Lang: props.Lang, Alt: props.Alt, ID: props.ID,
		},
		Children: children(nodes),
	}
}

// Text makes a paragraph. Children are strings, numbers (written as strings), and text or
// image nodes; nil and false are dropped and slices are flattened.
func Text(props TextProps, content ...any) *Node {
	return &Node{
		Type: NodeText,
		Properties: Properties{
			Style: props.Style, Fixed: props.Fixed, HideOnFirstPage: props.HideOnFirstPage,
			Wrap: props.Wrap, Break: props.Break, BreakPage: props.BreakPage,
			KeepTogether: props.KeepTogether, KeepWithNext: props.KeepWithNext,
			Role: props.Role, Level: props.Level, Lang: props.Lang, Alt: props.Alt, ID: props.ID,
			Href: props.Href, SharedColumn: props.SharedColumn, ColumnSpan: props.ColumnSpan,
			ColumnWidth: props.ColumnWidth, ColumnShare: props.ColumnShare, SpanColumns: props.SpanColumns,
			InlineMiddle: props.InlineMiddle,
		},
		Children: children(content),
	}
}

// Image makes a raster image node. It panics when props.Src is neither []byte nor string.
func Image(props ImageProps) *Node {
	return &Node{
		Type: NodeImage,
		Properties: Properties{
			Src:   encodeSource(props.Src),
			Style: props.Style, Fixed: props.Fixed, HideOnFirstPage: props.HideOnFirstPage,
			Wrap: props.Wrap, Break: props.Break, BreakPage: props.BreakPage,
			KeepWithNext: props.KeepWithNext, Role: props.Role, Alt: props.Alt, ID: props.ID,
			InlineBaseline: props.InlineBaseline, InlineMiddle: props.InlineMiddle, Href: props.Href,
		},
		Children: []any{},
	}
}

// Barcode makes a barcode drawn as vectors, never split across pages. It is a block, so it may
// stand wherever a view may, but not inside text. Without a width or height it takes one point
// per module; a two-dimensional code keeps square modules and is centred in its box, a linear
// code fills it.
func Barcode(props BarcodeProps) *Node {
	return &Node{
		Type: NodeBarcode,
		Properties: Properties{
			Format: props.Format, Value: props.Value,
			ErrorCorrection: props.ErrorCorrection, Columns: props.Columns,
			Style: props.Style, Fixed: props.Fixed, HideOnFirstPage: props.HideOnFirstPage,
			Wrap: props.Wrap, Break: props.Break, BreakPage: props.BreakPage,
			KeepWithNext: props.KeepWithNext, Role: props.Role, Alt: props.Alt, ID: props.ID,
		},
		Children: []any{},
	}
}

// SVG makes vector artwork from inline SVG markup, kept as vectors in the PDF. It is a block, so it
// may stand wherever a view may, but not inside text. The engine draws a closed profile (shapes,
// paths, groups, use and symbol, clip paths, pad gradients, simple style sheets, and text set as
// selectable text) and refuses the rest; docs/document-format.md lists it.
func SVG(props SVGProps) *Node {
	return &Node{
		Type: NodeSVG,
		Properties: Properties{
			Src:   props.Src,
			Style: props.Style, Fixed: props.Fixed, HideOnFirstPage: props.HideOnFirstPage,
			Wrap: props.Wrap, Break: props.Break, BreakPage: props.BreakPage,
			KeepWithNext: props.KeepWithNext, Role: props.Role, Alt: props.Alt, ID: props.ID,
			Href: props.Href, InlineMiddle: props.InlineMiddle,
		},
		Children: []any{},
	}
}

// PageNumber makes a text node showing the page number. An empty template means
// [DefaultPageNumberTemplate]; the node is fixed unless props.Fixed says otherwise.
func PageNumber(template string, props PageNumberProps) *Node {
	if template == "" {
		template = DefaultPageNumberTemplate
	}
	fixed := props.Fixed
	if fixed == nil {
		fixed = new(true)
	}
	return &Node{
		Type: NodeText,
		Properties: Properties{
			Style: props.Style, Fixed: fixed, HideOnFirstPage: props.HideOnFirstPage,
			PageNumberText: template,
		},
		Children: []any{},
	}
}

// Table makes a table from columns and rows, a block that stands wherever a view may. The
// engine lays it out as a header row that repeats on every page the table reaches and one row
// per entry of Rows that is never split. It panics when a cell is not a string, a number, nil
// or a node.
func Table(props TableProps) *Node {
	var rows [][]any
	if props.Rows != nil {
		rows = make([][]any, len(props.Rows))
		for i, row := range props.Rows {
			rows[i] = make([]any, len(row))
			for j, value := range row {
				rows[i][j] = cell(value)
			}
		}
	}
	return &Node{
		Type: NodeTable,
		Properties: Properties{
			TableColumns: props.Columns, Rows: rows, Style: props.Style,
			HeaderStyle: props.HeaderStyle, RowStyle: props.RowStyle,
			RepeatHeader: props.RepeatHeader, KeepWithNext: props.KeepWithNext,
			Break: props.Break, BreakPage: props.BreakPage, ID: props.ID,
		},
		Children: []any{},
	}
}

// Chart makes a bar, line, area, pie, donut or scatter chart, a block that stands wherever a
// view may. The engine draws it as one figure that never splits across pages.
func Chart(props ChartProps) *Node {
	series := make([]ChartSeries, len(props.Series))
	for i, item := range props.Series {
		if item.Values == nil {
			item.Values = []float64{}
		}
		series[i] = item
	}
	points := make([]ChartPoints, len(props.Points))
	for i, item := range props.Points {
		if item.Values == nil {
			item.Values = [][2]float64{}
		}
		points[i] = item
	}
	return &Node{
		Type: NodeChart,
		Properties: Properties{
			Kind: string(props.Kind), Alt: props.Alt, Categories: props.Categories,
			Series: nilIfEmpty(series), Points: nilIfEmpty(points),
			Stacked: props.Stacked, Horizontal: props.Horizontal, Legend: props.Legend,
			ValueLabels: props.ValueLabels, Grid: props.Grid, DataTable: props.DataTable,
			Axis: props.Axis, Style: props.Style, KeepWithNext: props.KeepWithNext,
			Break: props.Break, BreakPage: props.BreakPage, ID: props.ID,
		},
		Children: []any{},
	}
}

func nilIfEmpty[T any](items []T) []T {
	if len(items) == 0 {
		return nil
	}
	return items
}

func cell(value any) any {
	switch value := value.(type) {
	case nil, string, *Node,
		int, int8, int16, int32, int64, uint, uint8, uint16, uint32, uint64, float32, float64:
		return value
	case Node:
		return &value
	}
	panic(fmt.Sprintf("pressjet: %T is not a valid table cell; use a string, a number, nil or a node", value))
}

func encodeSource(src any) string {
	switch value := src.(type) {
	case []byte:
		return base64.StdEncoding.EncodeToString(value)
	case string:
		return value
	default:
		panic(fmt.Sprintf("pressjet: an image src must be []byte or string, not %T", src))
	}
}

func children(values []any) []any {
	out := make([]any, 0, len(values))
	for _, value := range values {
		out = appendChild(out, value)
	}
	return out
}

func appendChild(out []any, value any) []any {
	switch child := value.(type) {
	case nil:
		return out
	case *Node:
		if child == nil {
			return out
		}
		return append(out, child)
	case Node:
		return append(out, &child)
	case string:
		return append(out, child)
	case bool:
		if !child {
			return out
		}
		panic("pressjet: true is not a valid child; use a string")
	case int, int8, int16, int32, int64, uint, uint8, uint16, uint32, uint64:
		return append(out, fmt.Sprint(child))
	case float32:
		return append(out, strconv.FormatFloat(float64(child), 'f', -1, 32))
	case float64:
		return append(out, strconv.FormatFloat(child, 'f', -1, 64))
	case fmt.Stringer:
		return append(out, child.String())
	}
	list := reflect.ValueOf(value)
	if list.Kind() == reflect.Slice || list.Kind() == reflect.Array {
		for i := 0; i < list.Len(); i++ {
			out = appendChild(out, list.Index(i).Interface())
		}
		return out
	}
	panic(fmt.Sprintf("pressjet: %T is not a valid child; use strings, numbers or nodes", value))
}
