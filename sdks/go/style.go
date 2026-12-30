package pressjet

import (
	"encoding/json"
	"errors"
	"strconv"
)

// Length is a style value that is either a bare number or a string such as "2cm", "50%",
// "auto" or a multi-value shorthand like "4 8". Make one with [Pt], [Num], [Pct], [Len] or use
// [Auto]. A nil *Length is unset and omitted from the JSON.
type Length struct {
	number   float64
	text     string
	isNumber bool
}

// Pt is a length in points, sent as a bare number.
func Pt(points float64) *Length { return &Length{number: points, isNumber: true} }

// Num is a bare number, for values that are not lengths such as flex or a lineHeight factor.
func Num(value float64) *Length { return &Length{number: value, isNumber: true} }

// Pct is a percentage of the parent, sent as "<percent>%".
func Pct(percent float64) *Length {
	return &Length{text: strconv.FormatFloat(percent, 'f', -1, 64) + "%"}
}

// Len is a length or shorthand written as a string, sent unchanged: "2cm", "1in", "4 8 4 8".
func Len(value string) *Length { return &Length{text: value} }

// Auto is the "auto" length.
var Auto = Len("auto")

// MarshalJSON writes the number or the string.
func (l Length) MarshalJSON() ([]byte, error) {
	if l.isNumber {
		return json.Marshal(l.number)
	}
	return json.Marshal(l.text)
}

// UnmarshalJSON reads a number or a string.
func (l *Length) UnmarshalJSON(data []byte) error {
	var number float64
	if err := json.Unmarshal(data, &number); err == nil {
		*l = Length{number: number, isNumber: true}
		return nil
	}
	var text string
	if err := json.Unmarshal(data, &text); err != nil {
		return errors.New("pressjet: a length must be a number or a string")
	}
	*l = Length{text: text}
	return nil
}

// String returns the length as it is sent.
func (l Length) String() string {
	if l.isNumber {
		return strconv.FormatFloat(l.number, 'f', -1, 64)
	}
	return l.text
}

// FontWeight is a named weight such as [FontWeightBold], or a number from 1 to 1000 made with
// [Weight]. Numeric weights are sent as JSON numbers.
type FontWeight string

// Named font weights.
const (
	FontWeightThin       FontWeight = "thin"
	FontWeightHairline   FontWeight = "hairline"
	FontWeightUltralight FontWeight = "ultralight"
	FontWeightExtralight FontWeight = "extralight"
	FontWeightLight      FontWeight = "light"
	FontWeightNormal     FontWeight = "normal"
	FontWeightMedium     FontWeight = "medium"
	FontWeightSemibold   FontWeight = "semibold"
	FontWeightDemibold   FontWeight = "demibold"
	FontWeightBold       FontWeight = "bold"
	FontWeightUltrabold  FontWeight = "ultrabold"
	FontWeightExtrabold  FontWeight = "extrabold"
	FontWeightHeavy      FontWeight = "heavy"
	FontWeightBlack      FontWeight = "black"
)

// Weight is a numeric font weight from 1 to 1000, such as 600.
func Weight(value int) FontWeight { return FontWeight(strconv.Itoa(value)) }

// MarshalJSON writes numeric weights as numbers and named weights as strings.
func (w FontWeight) MarshalJSON() ([]byte, error) {
	if number, err := strconv.ParseFloat(string(w), 64); err == nil {
		return json.Marshal(number)
	}
	return json.Marshal(string(w))
}

// UnmarshalJSON reads a number or a name.
func (w *FontWeight) UnmarshalJSON(data []byte) error {
	var length Length
	if err := length.UnmarshalJSON(data); err != nil {
		return errors.New("pressjet: a font weight must be a number or a string")
	}
	*w = FontWeight(length.String())
	return nil
}

// FlexDirection is the main axis of a container.
type FlexDirection string

// Flex directions.
const (
	FlexDirectionColumn        FlexDirection = "column"
	FlexDirectionRow           FlexDirection = "row"
	FlexDirectionColumnReverse FlexDirection = "column-reverse"
	FlexDirectionRowReverse    FlexDirection = "row-reverse"
)

// FlexWrap decides whether children wrap onto more lines.
type FlexWrap string

// Flex wrap values.
const (
	FlexWrapNoWrap      FlexWrap = "nowrap"
	FlexWrapWrap        FlexWrap = "wrap"
	FlexWrapWrapReverse FlexWrap = "wrap-reverse"
)

// Align is used by alignItems and alignSelf. [AlignAuto] is valid only for alignSelf.
type Align string

// Alignment values.
const (
	AlignAuto      Align = "auto"
	AlignFlexStart Align = "flex-start"
	AlignFlexEnd   Align = "flex-end"
	AlignCenter    Align = "center"
	AlignStretch   Align = "stretch"
	AlignBaseline  Align = "baseline"
)

// JustifyContent distributes children along the main axis.
type JustifyContent string

// Justify content values.
const (
	JustifyFlexStart    JustifyContent = "flex-start"
	JustifyFlexEnd      JustifyContent = "flex-end"
	JustifyCenter       JustifyContent = "center"
	JustifySpaceBetween JustifyContent = "space-between"
	JustifySpaceAround  JustifyContent = "space-around"
	JustifySpaceEvenly  JustifyContent = "space-evenly"
)

// FontFamily is a family or a CSS-style list such as "Brand, Archivo, sans-serif"; the first
// available wins. Any family works: the ones every server embeds (the constants below),
// sans-serif, serif, monospace, a family installed on the server, or one sent with [WithFonts].
type FontFamily string

// Font families every Pressjet server embeds.
const (
	FontHelvetica  FontFamily = "Helvetica"
	FontTimesRoman FontFamily = "Times-Roman"
	FontCourier    FontFamily = "Courier"
	FontArchivo    FontFamily = "Archivo"
)

// FontStyle selects an upright or slanted face. Italic uses the family's italic face, or slants
// the upright one when it has none.
type FontStyle string

// Font styles.
const (
	FontStyleNormal  FontStyle = "normal"
	FontStyleItalic  FontStyle = "italic"
	FontStyleOblique FontStyle = "oblique"
)

// TextDecoration is none, or one or both of underline and line-through separated by a space,
// such as "underline line-through". Nested text inherits it.
type TextDecoration string

// Text decorations.
const (
	TextDecorationNone        TextDecoration = "none"
	TextDecorationUnderline   TextDecoration = "underline"
	TextDecorationLineThrough TextDecoration = "line-through"
)

// Display decides how a node lays out its children.
type Display string

// Display values.
const (
	// DisplayFlex, the default, lays children out with flexbox, column first.
	DisplayFlex Display = "flex"
	// DisplayBlock stacks children as CSS block flow, where adjoining vertical margins collapse.
	DisplayBlock Display = "block"
	// DisplayGrid places children on the tracks of GridTemplateColumns and GridTemplateRows, as
	// a CSS grid that breaks across pages between its rows.
	DisplayGrid Display = "grid"
	// DisplayFlowRoot is block flow that holds its floats, grows to their bottom and sits beside
	// the floats around it.
	DisplayFlowRoot Display = "flow-root"
)

// FloatSide decides which side of its block-flow parent a box floats to.
type FloatSide string

// Float values.
const (
	// FloatNone, the default, keeps the box in the flow.
	FloatNone FloatSide = "none"
	// FloatLeft places the box against its parent's left side, beside earlier left floats.
	FloatLeft FloatSide = "left"
	// FloatRight places the box against its parent's right side, beside earlier right floats.
	FloatRight FloatSide = "right"
)

// Clear decides which earlier floats a box moves below.
type Clear string

// Clear values.
const (
	ClearNone  Clear = "none"
	ClearLeft  Clear = "left"
	ClearRight Clear = "right"
	ClearBoth  Clear = "both"
)

// GridAutoFlow decides how a grid places the items not given a place.
type GridAutoFlow string

// Grid auto flow values.
const (
	// GridAutoFlowRow, the default, fills each row before the next.
	GridAutoFlowRow GridAutoFlow = "row"
	// GridAutoFlowColumn fills each column before the next.
	GridAutoFlowColumn GridAutoFlow = "column"
	// GridAutoFlowRowDense fills rows, going back to fill earlier holes.
	GridAutoFlowRowDense GridAutoFlow = "row dense"
	// GridAutoFlowColumnDense fills columns, going back to fill earlier holes.
	GridAutoFlowColumnDense GridAutoFlow = "column dense"
)

// BoxSizing decides whether width and height include padding and border.
type BoxSizing string

// Box sizing values.
const (
	// BoxSizingBorderBox, the default, includes padding and border in width and height.
	BoxSizingBorderBox  BoxSizing = "border-box"
	BoxSizingContentBox BoxSizing = "content-box"
)

// TextDirection sets the inherited paragraph base direction.
type TextDirection string

// Paragraph directions. The zero value keeps automatic direction at the root.
const (
	TextDirectionLTR TextDirection = "ltr"
	TextDirectionRTL TextDirection = "rtl"
)

// VerticalAlign places an inline run relative to its containing line.
type VerticalAlign string

const (
	VerticalAlignBaseline VerticalAlign = "baseline"
	VerticalAlignTop      VerticalAlign = "top"
	VerticalAlignBottom   VerticalAlign = "bottom"
)

// TextAlign aligns lines of text.
type TextAlign string

// Text alignments.
const (
	TextAlignLeft    TextAlign = "left"
	TextAlignRight   TextAlign = "right"
	TextAlignCenter  TextAlign = "center"
	TextAlignJustify TextAlign = "justify"
)

// WordBreak decides where a word may break across lines.
type WordBreak string

// Word break values.
const (
	// WordBreakNormal breaks lines only between words.
	WordBreakNormal WordBreak = "normal"
	// WordBreakBreakAll breaks between any two letters.
	WordBreakBreakAll WordBreak = "break-all"
	// WordBreakKeepAll breaks only between words, CJK text included.
	WordBreakKeepAll WordBreak = "keep-all"
)

// WhiteSpace decides whether lines break at a text's spaces.
type WhiteSpace string

// White space values.
const (
	// WhiteSpaceNormal breaks lines at spaces.
	WhiteSpaceNormal WhiteSpace = "normal"
	// WhiteSpaceNowrap keeps the text on one line.
	WhiteSpaceNowrap WhiteSpace = "nowrap"
)

// OverflowWrap decides whether a word wider than its line is broken to fit.
type OverflowWrap string

// Overflow wrap values.
const (
	// OverflowWrapNormal keeps a long word whole, so it overflows its box, as in CSS.
	OverflowWrapNormal OverflowWrap = "normal"
	// OverflowWrapBreakWord, the default, breaks a word wider than its line.
	OverflowWrapBreakWord OverflowWrap = "break-word"
	// OverflowWrapAnywhere breaks a word wider than its line, as break-word.
	OverflowWrapAnywhere OverflowWrap = "anywhere"
)

// Visibility decides whether text is drawn.
type Visibility string

// Visibility values.
const (
	// VisibilityVisible draws the text.
	VisibilityVisible Visibility = "visible"
	// VisibilityHidden leaves the text out of the page, so it cannot be copied or found.
	VisibilityHidden Visibility = "hidden"
)

// TextWrap decides how text breaks into lines.
type TextWrap string

// Text wrap values.
const (
	// TextWrapWrap, the default, fills each line in turn.
	TextWrapWrap TextWrap = "wrap"
	// TextWrapPretty chooses the breaks of a whole paragraph together, so no line is left much
	// looser than the others.
	TextWrapPretty TextWrap = "pretty"
	// TextWrapBalance evens out the lines of a short text such as a heading.
	TextWrapBalance TextWrap = "balance"
)

// Hyphens decides where words may break across lines.
type Hyphens string

// Hyphens values.
const (
	// HyphensManual, the default, breaks only at the soft hyphens (U+00AD) the text holds.
	HyphensManual Hyphens = "manual"
	// HyphensAuto also breaks at the syllables of the text's language: its own Lang, the nearest
	// view's, or the document's.
	HyphensAuto Hyphens = "auto"
)

// FontVariantNumeric decides how digits are drawn. It needs a face that has the feature.
type FontVariantNumeric string

// Font variant numeric values.
const (
	// FontVariantNumericNormal resets what an ancestor set.
	FontVariantNumericNormal FontVariantNumeric = "normal"
	// FontVariantNumericTabular gives every digit the same width, so columns of figures line up.
	FontVariantNumericTabular FontVariantNumeric = "tabular-nums"
	// FontVariantNumericOldstyle sits digits on and below the baseline.
	FontVariantNumericOldstyle FontVariantNumeric = "oldstyle-nums"
	// FontVariantNumericSlashedZero strikes the zero.
	FontVariantNumericSlashedZero FontVariantNumeric = "slashed-zero"
)

// TextOverflow decides what marks text that [Style.MaxLines] cut short.
type TextOverflow string

// Text overflow values.
const (
	// TextOverflowClip, the default, leaves the lines out with no mark.
	TextOverflowClip TextOverflow = "clip"
	// TextOverflowEllipsis ends the last line kept with an ellipsis.
	TextOverflowEllipsis TextOverflow = "ellipsis"
)

// Position decides whether a node takes part in the flex layout.
type Position string

// Positions.
const (
	PositionRelative Position = "relative"
	PositionAbsolute Position = "absolute"
)

// BorderStyle is the line style of a border.
type BorderStyle string

// Border styles.
const (
	BorderSolid  BorderStyle = "solid"
	BorderDashed BorderStyle = "dashed"
	BorderDotted BorderStyle = "dotted"
	// BorderDouble draws two lines with a gap between them, each a third of the width.
	BorderDouble BorderStyle = "double"
	// BorderGroove, BorderRidge, BorderInset and BorderOutset shade the sides lighter and
	// darker than the color, as Chromium does.
	BorderGroove BorderStyle = "groove"
	BorderRidge  BorderStyle = "ridge"
	BorderInset  BorderStyle = "inset"
	BorderOutset BorderStyle = "outset"
	BorderNone   BorderStyle = "none"
	BorderHidden BorderStyle = "hidden"
)

// ObjectFit decides how an image fills its box.
type ObjectFit string

// Object fit values.
const (
	ObjectFitFill      ObjectFit = "fill"
	ObjectFitContain   ObjectFit = "contain"
	ObjectFitCover     ObjectFit = "cover"
	ObjectFitNone      ObjectFit = "none"
	ObjectFitScaleDown ObjectFit = "scale-down"
)

// Style lists every style property of spec/document.schema.json. Unset fields are omitted.
// Colors are CSS colors: a name, #rgb, #rrggbb, #rrggbbaa, rgb(), rgba() or hsl().
type Style struct {
	Display Display `json:"display,omitempty"`
	// BoxSizing decides whether width and height include padding and border.
	BoxSizing BoxSizing `json:"boxSizing,omitempty"`
	// Flex is a number n (grow n, shrink 1, basis 0) or "auto", "none", "initial" or
	// "<grow> <shrink> <basis>".
	Flex           *Length        `json:"flex,omitempty"`
	FlexDirection  FlexDirection  `json:"flexDirection,omitempty"`
	FlexWrap       FlexWrap       `json:"flexWrap,omitempty"`
	AlignSelf      Align          `json:"alignSelf,omitempty"`
	AlignItems     Align          `json:"alignItems,omitempty"`
	JustifyContent JustifyContent `json:"justifyContent,omitempty"`
	// Gap is the row gap, optionally followed by the column gap.
	Gap *Length `json:"gap,omitempty"`

	// GridTemplateColumns, with DisplayGrid, lists the column tracks, at most 256: points
	// ("120pt"), a percentage, a share ("1fr", never narrower than its items' content), "auto",
	// "min-content", "max-content", "minmax(0, 1fr)" or "fit-content(120pt)".
	GridTemplateColumns []string `json:"gridTemplateColumns,omitempty"`
	// GridTemplateRows lists the row tracks as GridTemplateColumns lists the columns.
	GridTemplateRows []string `json:"gridTemplateRows,omitempty"`
	// GridAutoColumns sizes the columns a grid adds past its template, as one track.
	GridAutoColumns string `json:"gridAutoColumns,omitempty"`
	// GridAutoRows sizes the rows a grid adds past its template, as one track.
	GridAutoRows string `json:"gridAutoRows,omitempty"`
	// GridAutoFlow decides how a grid places the items not given a place.
	GridAutoFlow GridAutoFlow `json:"gridAutoFlow,omitempty"`
	// GridColumn is a grid item's columns: a line ("2", or "-1" for the last), "span 2", or
	// "start / end" such as "2 / 4".
	GridColumn string `json:"gridColumn,omitempty"`
	// GridRow is a grid item's rows, written as GridColumn.
	GridRow string `json:"gridRow,omitempty"`
	// AspectRatio is the width over the height a box keeps when only one of them is set. Use
	// [Float] to set it.
	AspectRatio *float64 `json:"aspectRatio,omitempty"`

	Width     *Length `json:"width,omitempty"`
	Height    *Length `json:"height,omitempty"`
	MaxWidth  *Length `json:"maxWidth,omitempty"`
	MaxHeight *Length `json:"maxHeight,omitempty"`
	MinWidth  *Length `json:"minWidth,omitempty"`
	MinHeight *Length `json:"minHeight,omitempty"`

	Top    *Length `json:"top,omitempty"`
	Bottom *Length `json:"bottom,omitempty"`
	Left   *Length `json:"left,omitempty"`
	Right  *Length `json:"right,omitempty"`

	// Padding is one to four lengths in CSS order: top, right, bottom, left.
	Padding           *Length `json:"padding,omitempty"`
	PaddingVertical   *Length `json:"paddingVertical,omitempty"`
	PaddingHorizontal *Length `json:"paddingHorizontal,omitempty"`
	PaddingTop        *Length `json:"paddingTop,omitempty"`
	PaddingBottom     *Length `json:"paddingBottom,omitempty"`
	PaddingLeft       *Length `json:"paddingLeft,omitempty"`
	PaddingRight      *Length `json:"paddingRight,omitempty"`

	// Margin is one to four lengths in CSS order; lengths may be auto.
	Margin       *Length `json:"margin,omitempty"`
	MarginTop    *Length `json:"marginTop,omitempty"`
	MarginBottom *Length `json:"marginBottom,omitempty"`
	MarginLeft   *Length `json:"marginLeft,omitempty"`
	MarginRight  *Length `json:"marginRight,omitempty"`
	// MarginVertical is the top and bottom margins: one length, or two ("4 8").
	MarginVertical *Length `json:"marginVertical,omitempty"`
	// MarginHorizontal is the right and left margins: one length, or two.
	MarginHorizontal *Length `json:"marginHorizontal,omitempty"`

	FontFamily    FontFamily `json:"fontFamily,omitempty"`
	FontSize      *Length    `json:"fontSize,omitempty"`
	FontWeight    FontWeight `json:"fontWeight,omitempty"`
	FontStyle     FontStyle  `json:"fontStyle,omitempty"`
	TabSize       *Length    `json:"tabSize,omitempty"`
	LetterSpacing *Length    `json:"letterSpacing,omitempty"`
	// LineHeight as a bare number ([Num]) multiplies the font size. A length is absolute.
	// Use Len("normal") to reset inherited line height to the font's natural metrics.
	LineHeight     *Length        `json:"lineHeight,omitempty"`
	TextAlign      TextAlign      `json:"textAlign,omitempty"`
	TextAlignLast  TextAlign      `json:"textAlignLast,omitempty"`
	VerticalAlign  VerticalAlign  `json:"verticalAlign,omitempty"`
	TextDirection  TextDirection  `json:"textDirection,omitempty"`
	TextDecoration TextDecoration `json:"textDecoration,omitempty"`
	// TextWrap decides how text breaks into lines; it is inherited.
	TextWrap TextWrap `json:"textWrap,omitempty"`
	// Hyphens decides where words may break across lines; it is inherited.
	Hyphens Hyphens `json:"hyphens,omitempty"`
	// WordSpacing is the extra advance of each word separator; it is inherited.
	WordSpacing *Length `json:"wordSpacing,omitempty"`
	// BaselineShift raises a span of text inside a text above the baseline of its line, or
	// lowers it when negative, as CSS vertical-align with a length; the line grows to hold
	// it. It is not inherited, but a span inside a shifted span moves with it.
	BaselineShift *Length `json:"baselineShift,omitempty"`
	// WordBreak decides where a word may break across lines; it is inherited.
	WordBreak WordBreak `json:"wordBreak,omitempty"`
	// TextIndent moves a text's first line in: a length or a percentage of the text's width;
	// negative hangs it out. It is inherited.
	TextIndent *Length `json:"textIndent,omitempty"`
	// WhiteSpace nowrap keeps a text from breaking at its spaces; it is inherited.
	WhiteSpace WhiteSpace `json:"whiteSpace,omitempty"`
	// OverflowWrap decides whether a word wider than its line is broken; it is inherited.
	OverflowWrap OverflowWrap `json:"overflowWrap,omitempty"`
	// Visibility hidden leaves text out of the page; it is inherited, and a descendant may set
	// it visible.
	Visibility Visibility `json:"visibility,omitempty"`
	// FontFeatureSettings switches OpenType features on or sets them, by four-character tag:
	// {"tnum": 1} turns tabular figures on, {"liga": 0} turns ligatures off. At most 16 tags,
	// each from 0 to 99. It wins over FontVariantNumeric for the same tag, and is inherited.
	FontFeatureSettings map[string]int `json:"fontFeatureSettings,omitempty"`
	// FontVariantNumeric decides how digits are drawn; it is inherited.
	FontVariantNumeric FontVariantNumeric `json:"fontVariantNumeric,omitempty"`
	// MaxLines is the most lines a text node shows, 1 to 1000; the lines past them are left out.
	// It is not inherited.
	MaxLines int `json:"maxLines,omitempty"`
	// TextOverflow marks text that MaxLines cut short. It is not inherited.
	TextOverflow TextOverflow `json:"textOverflow,omitempty"`
	// Orphans is the fewest lines of a paragraph left at the bottom of a page, 1 to 1000. The
	// server default is 2; it is inherited.
	Orphans int `json:"orphans,omitempty"`
	// Widows is the fewest lines of a paragraph carried to the top of the next page, 1 to 1000.
	// The server default is 2; it is inherited.
	Widows          int    `json:"widows,omitempty"`
	Color           string `json:"color,omitempty"`
	BackgroundColor string `json:"backgroundColor,omitempty"`
	// BackgroundImage is a CSS linear-gradient or radial-gradient, up to 1024 characters, painted
	// over BackgroundColor inside the same rounded box: "linear-gradient(90deg, #0ea5e9, #6366f1)".
	// It covers the border box. It is not inherited.
	BackgroundImage string `json:"backgroundImage,omitempty"`
	// BoxShadow is up to 4 outer shadows as CSS box-shadow, up to 512 characters, lengths in
	// points: "0 4pt 12pt rgba(0, 0, 0, 0.25)". Blurs run from 0 to 64; inset is refused. A
	// blurred shadow past the document's mask budget is left out and reported as
	// [DiagnosticShadowBudget]. It is not inherited.
	BoxShadow string `json:"boxShadow,omitempty"`

	Position Position `json:"position,omitempty"`
	// Float takes the box out of block flow and places it against that side of its parent, as
	// a CSS float: beside earlier floats, or below them when it does not fit, and as wide as its
	// content without a Width. Only a child of a DisplayBlock or DisplayFlowRoot parent floats.
	Float FloatSide `json:"float,omitempty"`
	// Clear moves the box below the earlier floats of that side, or of both.
	Clear Clear `json:"clear,omitempty"`
	// ZIndex is a positioned box's paint order among its siblings: negative under the flow,
	// positive over other positioned boxes. Use [Int] to set it.
	ZIndex *int `json:"zIndex,omitempty"`

	BorderRadius            *Length `json:"borderRadius,omitempty"`
	BorderBottomLeftRadius  *Length `json:"borderBottomLeftRadius,omitempty"`
	BorderBottomRightRadius *Length `json:"borderBottomRightRadius,omitempty"`
	BorderTopRightRadius    *Length `json:"borderTopRightRadius,omitempty"`
	BorderTopLeftRadius     *Length `json:"borderTopLeftRadius,omitempty"`
	// BorderWidth is a width or the shorthand "<width> <style> <color>".
	BorderWidth       *Length     `json:"borderWidth,omitempty"`
	BorderColor       string      `json:"borderColor,omitempty"`
	BorderStyle       BorderStyle `json:"borderStyle,omitempty"`
	BorderTopWidth    *Length     `json:"borderTopWidth,omitempty"`
	BorderBottomWidth *Length     `json:"borderBottomWidth,omitempty"`
	BorderTopColor    string      `json:"borderTopColor,omitempty"`
	BorderBottomColor string      `json:"borderBottomColor,omitempty"`
	// BorderTop, BorderRight, BorderBottom and BorderLeft are one side's border: a width ([Pt])
	// or the shorthand "<width> <style> <color>" ([Len]).
	BorderTop         *Length     `json:"borderTop,omitempty"`
	BorderRight       *Length     `json:"borderRight,omitempty"`
	BorderBottom      *Length     `json:"borderBottom,omitempty"`
	BorderLeft        *Length     `json:"borderLeft,omitempty"`
	BorderRightWidth  *Length     `json:"borderRightWidth,omitempty"`
	BorderLeftWidth   *Length     `json:"borderLeftWidth,omitempty"`
	BorderRightColor  string      `json:"borderRightColor,omitempty"`
	BorderLeftColor   string      `json:"borderLeftColor,omitempty"`
	BorderTopStyle    BorderStyle `json:"borderTopStyle,omitempty"`
	BorderRightStyle  BorderStyle `json:"borderRightStyle,omitempty"`
	BorderBottomStyle BorderStyle `json:"borderBottomStyle,omitempty"`
	BorderLeftStyle   BorderStyle `json:"borderLeftStyle,omitempty"`

	ObjectFit ObjectFit `json:"objectFit,omitempty"`
	// ObjectPosition is keywords (left, center, right, top, bottom) or lengths, horizontal then
	// vertical.
	ObjectPosition string `json:"objectPosition,omitempty"`
	// Opacity from 0 to 1; use [Float] to set it.
	Opacity *float64 `json:"opacity,omitempty"`

	// Transform is rotate(), scale(), translate() and skew() functions, such as
	// "rotate(-30deg) scale(1.2)", applied when painting about TransformOrigin. Layout ignores
	// it, as in CSS.
	Transform string `json:"transform,omitempty"`
	// TransformOrigin is one or two positions (keywords, lengths or percentages); the centre by
	// default.
	TransformOrigin string `json:"transformOrigin,omitempty"`
}

// Bool returns a pointer to v, for the optional Fixed, Wrap and Break properties.
//
//go:fix inline
func Bool(v bool) *bool { return new(v) }

// Float returns a pointer to v, for optional numbers such as Style.Opacity.
//
//go:fix inline
func Float(v float64) *float64 { return new(v) }

// Int returns a pointer to v, for optional integers such as Style.ZIndex.
//
//go:fix inline
func Int(v int) *int { return new(v) }
