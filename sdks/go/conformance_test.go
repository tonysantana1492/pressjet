package pressjet_test

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"sort"
	"strings"
	"testing"

	pressjet "github.com/tonysantana1492/pressjet/sdks/go"
)

const fixturePNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg=="

// invoiceDocument builds spec/fixtures/invoice.document.json with the builders.
func invoiceDocument(t testing.TB) *pressjet.Node {
	t.Helper()
	png, err := base64.StdEncoding.DecodeString(fixturePNG)
	if err != nil {
		t.Fatal(err)
	}
	return pressjet.Document(pressjet.DocumentProps{Title: "Invoice INV-001", Author: "Pressjet"},
		pressjet.Page(pressjet.PageProps{Size: pressjet.A4, Style: &pressjet.Style{
			Padding: pressjet.Pt(40), FontFamily: pressjet.FontHelvetica,
			FontSize: pressjet.Pt(10), Color: "#111827",
		}},
			pressjet.View(pressjet.ViewProps{Fixed: new(true), Style: &pressjet.Style{
				FlexDirection:  pressjet.FlexDirectionRow,
				JustifyContent: pressjet.JustifySpaceBetween,
				MarginBottom:   pressjet.Pt(24),
			}},
				pressjet.Image(pressjet.ImageProps{Src: png, Style: &pressjet.Style{
					Width: pressjet.Pt(48), Height: pressjet.Pt(48),
				}}),
				pressjet.Text(pressjet.TextProps{Style: &pressjet.Style{
					FontSize: pressjet.Pt(20), FontWeight: pressjet.FontWeightBold,
				}}, "Invoice"),
			),
			pressjet.Text(pressjet.TextProps{}, "Billed to ",
				pressjet.Text(pressjet.TextProps{Style: &pressjet.Style{
					FontWeight: pressjet.FontWeightBold,
				}}, "Acme Corp.")),
			pressjet.View(pressjet.ViewProps{Wrap: new(false), Style: &pressjet.Style{
				BorderTopWidth: pressjet.Pt(1), BorderTopColor: "#e5e7eb",
				PaddingTop: pressjet.Pt(8), MarginTop: pressjet.Pt(16),
			}},
				pressjet.View(pressjet.ViewProps{Style: &pressjet.Style{
					FlexDirection: pressjet.FlexDirectionRow,
				}},
					pressjet.Text(pressjet.TextProps{Style: &pressjet.Style{Flex: pressjet.Num(1)}},
						"Design work"),
					pressjet.Text(pressjet.TextProps{Style: &pressjet.Style{
						Width: pressjet.Pt(80), TextAlign: pressjet.TextAlignRight,
					}}, "$1,200.00"),
				),
			),
			pressjet.Text(pressjet.TextProps{Break: new(true)}, "Terms and conditions"),
			pressjet.PageNumber("Page {pageNumber} of {totalPages}", pressjet.PageNumberProps{
				Style: &pressjet.Style{
					Position: pressjet.PositionAbsolute, Bottom: pressjet.Pt(20),
					Right: pressjet.Pt(40), FontSize: pressjet.Pt(8),
				},
			}),
		),
	)
}

// termsFlow builds spec/fixtures/terms.flow.json.
func termsFlow() pressjet.Flow {
	return pressjet.Flow{
		Page:     pressjet.FlowPage{Width: 612, Height: 792, Margin: 48},
		Defaults: pressjet.FlowDefaults{Size: 11, Gap: 6},
		Title:    "Terms",
		Commands: []pressjet.FlowCommand{
			{Type: pressjet.FlowText, Text: "Terms of service", Font: pressjet.FlowFontBold,
				Size: 16, Gap: 12},
			{Type: pressjet.FlowText, Text: "These terms apply to every order."},
			{Type: pressjet.FlowSpace, Amount: 12},
			{Type: pressjet.FlowPageBreak},
			{Type: pressjet.FlowText, Text: "Second page"},
		},
		Footer: &pressjet.FlowFooter{
			Text: "Page {pageNumber} of {totalPages}", X: 48, Y: 24, Size: 8,
			Color: pressjet.RGB{0.4, 0.4, 0.4},
		},
	}
}

func readFixture(t *testing.T, name string) []byte {
	t.Helper()
	data, err := os.ReadFile(filepath.Join("..", "..", "spec", "fixtures", name))
	if err != nil {
		t.Fatal(err)
	}
	return data
}

func assertSameJSON(t *testing.T, value any, want []byte) {
	t.Helper()
	got, err := json.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	var gotTree, wantTree any
	if err := json.Unmarshal(got, &gotTree); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(want, &wantTree); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(gotTree, wantTree) {
		pretty, _ := json.MarshalIndent(gotTree, "", "  ")
		t.Fatalf("built JSON differs from the fixture:\n%s", pretty)
	}
}

func TestConformanceInvoiceDocument(t *testing.T) {
	assertSameJSON(t, invoiceDocument(t), readFixture(t, "invoice.document.json"))
}

func TestConformanceTermsFlow(t *testing.T) {
	assertSameJSON(t, termsFlow(), readFixture(t, "terms.flow.json"))
}

// decodeNode reads a document tree into nodes, refusing any property or style key the SDK has
// no field for.
func decodeNode(t *testing.T, data []byte) *pressjet.Node {
	t.Helper()
	var raw struct {
		Type       pressjet.NodeType `json:"type"`
		Properties json.RawMessage   `json:"properties"`
		Children   []json.RawMessage `json:"children"`
	}
	if err := json.Unmarshal(data, &raw); err != nil {
		t.Fatal(err)
	}
	node := &pressjet.Node{Type: raw.Type, Children: []any{}}
	decoder := json.NewDecoder(bytes.NewReader(raw.Properties))
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(&node.Properties); err != nil {
		t.Fatalf("%s properties %s: %v", raw.Type, raw.Properties, err)
	}
	for _, child := range raw.Children {
		var text string
		if json.Unmarshal(child, &text) == nil {
			node.Children = append(node.Children, text)
			continue
		}
		node.Children = append(node.Children, decodeNode(t, child))
	}
	return node
}

// TestConformanceLeaseDocument reads spec/fixtures/lease.document.json, which uses the
// pagination, structure and conformance properties, into typed nodes and writes it back.
func TestConformanceLeaseDocument(t *testing.T) {
	fixture := readFixture(t, "lease.document.json")
	assertSameJSON(t, decodeNode(t, fixture), fixture)
}

// verifiedDocument builds spec/fixtures/verified.document.json with the builders.
func verifiedDocument() *pressjet.Node {
	return pressjet.Document(pressjet.DocumentProps{
		Title: "Residential lease OH-2026-0417", Lang: "en-US",
		Verification: &pressjet.Verification{
			ID: "OH-2026-0417", URL: "https://verify.example/check", Format: pressjet.BarcodeQR,
			Position: pressjet.VerificationBottomRight, Size: 60, Caption: new(true),
		},
	},
		pressjet.Page(pressjet.PageProps{Size: pressjet.Letter, Style: &pressjet.Style{
			Padding: pressjet.Pt(72), FontSize: pressjet.Pt(10),
		}},
			pressjet.View(pressjet.ViewProps{Style: &pressjet.Style{
				FlexDirection: pressjet.FlexDirectionRow, Gap: pressjet.Pt(24),
				AlignItems: pressjet.AlignFlexEnd, MarginBottom: pressjet.Pt(20),
			}},
				pressjet.Barcode(pressjet.BarcodeProps{
					Format: pressjet.BarcodeQR, Value: "https://verify.example/lease/OH-2026-0417",
					Style:           &pressjet.Style{Width: pressjet.Pt(90)},
					ErrorCorrection: pressjet.ErrorCorrectionQ, Alt: "Link to the lease",
				}),
				pressjet.Barcode(pressjet.BarcodeProps{
					Format: pressjet.BarcodePDF417, Columns: 6,
					Value:           "OH-2026-0417|1847 Larkspur Ct|{pageNumber}/{totalPages}",
					ErrorCorrection: pressjet.PDF417Level(3),
					Style:           &pressjet.Style{Width: pressjet.Pt(200), Height: pressjet.Pt(60)},
				}),
				pressjet.Barcode(pressjet.BarcodeProps{
					Format: pressjet.BarcodeDataMatrix, Value: "OH-2026-0417",
					Style: &pressjet.Style{Width: pressjet.Pt(60)},
				}),
				pressjet.Barcode(pressjet.BarcodeProps{
					Format: pressjet.BarcodeCode128, Value: "OH-2026-0417",
					Style: &pressjet.Style{
						Width: pressjet.Pt(180), Height: pressjet.Pt(40), Color: "#1F2937",
					},
				}),
			),
			pressjet.Text(pressjet.TextProps{Role: pressjet.RoleParagraph},
				"The Tenant shall pay the Rent in full on or before the first day of each month."),
		),
	)
}

// TestConformanceVerifiedDocument builds spec/fixtures/verified.document.json, which uses every
// barcode format and the verification property, and reads it into typed nodes and back.
func TestConformanceVerifiedDocument(t *testing.T) {
	fixture := readFixture(t, "verified.document.json")
	assertSameJSON(t, verifiedDocument(), fixture)
	assertSameJSON(t, decodeNode(t, fixture), fixture)
}

// typographyDocument builds spec/fixtures/typography.document.json with the builders.
func typographyDocument() *pressjet.Node {
	justified := func(marginBottom float64) *pressjet.Style {
		return &pressjet.Style{
			Width: pressjet.Pt(262), TextAlign: pressjet.TextAlignJustify,
			TextWrap: pressjet.TextWrapPretty, Hyphens: pressjet.HyphensAuto,
			MarginBottom: pressjet.Pt(marginBottom),
		}
	}
	row := func(label, amount string, weight pressjet.FontWeight) *pressjet.Node {
		return pressjet.View(pressjet.ViewProps{Style: &pressjet.Style{
			FlexDirection: pressjet.FlexDirectionRow,
		}},
			pressjet.Text(pressjet.TextProps{Style: &pressjet.Style{
				Flex: pressjet.Num(1), FontWeight: weight,
			}}, label),
			pressjet.Text(pressjet.TextProps{Style: &pressjet.Style{
				Width: pressjet.Pt(80), TextAlign: pressjet.TextAlignRight, FontWeight: weight,
			}}, amount),
		)
	}
	return pressjet.Document(pressjet.DocumentProps{
		Title: "Typography fixture", Lang: "en-US", HyphenationExceptions: []string{"Press-jet"},
	},
		pressjet.Page(pressjet.PageProps{Size: pressjet.Letter, Style: &pressjet.Style{
			Padding: pressjet.Pt(54), FontFamily: pressjet.FontArchivo, FontSize: pressjet.Pt(10.5),
			LineHeight: pressjet.Num(1.4), Color: "#111827",
		}},
			pressjet.Text(pressjet.TextProps{Style: &pressjet.Style{
				Width: pressjet.Pt(262), FontSize: pressjet.Pt(16), FontWeight: pressjet.FontWeightBold,
				TextWrap: pressjet.TextWrapBalance, MarginBottom: pressjet.Pt(12),
			}}, "Typographic composition for long documents and short headings alike"),
			pressjet.Text(pressjet.TextProps{Role: pressjet.RoleParagraph, Style: justified(14)},
				"Typographic composition decides where every line ends. Pressjet chooses the breaks of a whole paragraph together, so no line is left much looser than the others, and it divides long words at their syllables when the language is known."),
			pressjet.Text(pressjet.TextProps{Role: pressjet.RoleParagraph, Lang: "es", Style: justified(18)},
				"La composición tipográfica decide dónde termina cada línea. Pressjet elige los cortes de todo el párrafo a la vez, de modo que ninguna línea queda mucho más abierta que las demás, y separa las palabras largas por sílabas cuando conoce el idioma."),
			pressjet.View(pressjet.ViewProps{Style: &pressjet.Style{
				Width: pressjet.Pt(262), FontVariantNumeric: pressjet.FontVariantNumericTabular,
				MarginBottom: pressjet.Pt(18),
			}},
				row("Design work", "$1,111.11", ""),
				row("Print production", "$8,880.88", ""),
				row("Total", "$9,991.99", pressjet.FontWeightBold),
			),
			pressjet.Text(pressjet.TextProps{Style: &pressjet.Style{
				Width: pressjet.Pt(262), MarginBottom: pressjet.Pt(18),
				FontFeatureSettings: map[string]int{"liga": 0, "zero": 1},
			}}, "Reference 0042-0420, set without ligatures and with a slashed zero."),
			pressjet.Text(pressjet.TextProps{Style: &pressjet.Style{
				Width: pressjet.Pt(262), MaxLines: 2, TextOverflow: pressjet.TextOverflowEllipsis,
			}},
				"A long product description that would run to many lines in a card of this width is cut after the second line and ends with an ellipsis, so every card in a grid keeps the same height whatever its text."),
		),
	)
}

// TestConformanceTypographyDocument builds spec/fixtures/typography.document.json, which uses
// the line breaking, numeric and line clamp properties, and reads it into typed nodes and back.
func TestConformanceTypographyDocument(t *testing.T) {
	fixture := readFixture(t, "typography.document.json")
	assertSameJSON(t, typographyDocument(), fixture)
	assertSameJSON(t, decodeNode(t, fixture), fixture)
}

// paintLogo is the SVG logo of spec/fixtures/paint.document.json: a rounded square with a
// gradient fill.
const paintLogo = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48">` +
	`<defs><linearGradient id="mark" x1="0" y1="0" x2="1" y2="1">` +
	`<stop offset="0" stop-color="#f59e0b"/><stop offset="1" stop-color="#ef4444"/>` +
	`</linearGradient></defs>` +
	`<rect width="48" height="48" rx="12" fill="url(#mark)"/>` +
	`<path d="M16 36V12h10a8 8 0 0 1 0 16h-4v8z" fill="#ffffff"/>` +
	`</svg>`

// paintDocument builds spec/fixtures/paint.document.json with the builders.
func paintDocument() *pressjet.Node {
	return pressjet.Document(pressjet.DocumentProps{Title: "Paint fixture", Lang: "en-US"},
		pressjet.Page(pressjet.PageProps{Size: pressjet.Letter, Style: &pressjet.Style{
			Padding: pressjet.Pt(54), FontFamily: pressjet.FontArchivo, FontSize: pressjet.Pt(10.5),
			LineHeight: pressjet.Num(1.4), Color: "#0f172a", BackgroundColor: "#f1f5f9",
		}},
			pressjet.View(pressjet.ViewProps{Style: &pressjet.Style{
				Width: pressjet.Pt(300), BorderRadius: pressjet.Pt(12), BackgroundColor: "#ffffff",
				BoxShadow: "0 6pt 18pt rgba(15, 23, 42, 0.18), 0 1pt 2pt #0f172a1f",
			}},
				pressjet.View(pressjet.ViewProps{Style: &pressjet.Style{
					FlexDirection: pressjet.FlexDirectionRow, AlignItems: pressjet.AlignCenter,
					Gap: pressjet.Pt(12), Padding: pressjet.Pt(18),
					BorderTopLeftRadius: pressjet.Pt(12), BorderTopRightRadius: pressjet.Pt(12),
					BackgroundImage: "linear-gradient(135deg, #0ea5e9, #6366f1)",
				}},
					pressjet.SVG(pressjet.SVGProps{
						Src: paintLogo, Alt: "Pressjet logo",
						Style: &pressjet.Style{Width: pressjet.Pt(36), Height: pressjet.Pt(36)},
					}),
					pressjet.Text(pressjet.TextProps{Role: pressjet.RoleHeading, Level: 1, Style: &pressjet.Style{
						FontSize: pressjet.Pt(16), FontWeight: pressjet.FontWeightBold, Color: "#ffffff",
					}}, "Paint and vector"),
				),
				pressjet.View(pressjet.ViewProps{Style: &pressjet.Style{
					Padding: pressjet.Pt(18), Gap: pressjet.Pt(10),
				}},
					pressjet.Text(pressjet.TextProps{Role: pressjet.RoleParagraph},
						"The header is a linear gradient, the card casts a blurred shadow that follows its rounded corners, and the logo is SVG artwork with a gradient fill, kept as vectors."),
					pressjet.View(pressjet.ViewProps{Style: &pressjet.Style{
						Height: pressjet.Pt(48), BorderRadius: pressjet.Pt(8), BackgroundColor: "#e2e8f0",
						BackgroundImage: "radial-gradient(circle at 25% 75%, #ffffff, rgba(99, 102, 241, 0.35))",
					}}),
				),
			),
		),
	)
}

// TestConformancePaintDocument builds spec/fixtures/paint.document.json, which uses gradients, a
// blurred shadow and an svg node, and reads it into typed nodes and back.
func TestConformancePaintDocument(t *testing.T) {
	fixture := readFixture(t, "paint.document.json")
	assertSameJSON(t, paintDocument(), fixture)
	assertSameJSON(t, decodeNode(t, fixture), fixture)
}

// chartsDocument builds spec/fixtures/charts.document.json with the builders.
func chartsDocument() *pressjet.Node {
	return pressjet.Document(pressjet.DocumentProps{Title: "Charts fixture", Lang: "en-US"},
		pressjet.Page(pressjet.PageProps{Size: pressjet.Letter, Style: &pressjet.Style{
			Padding: pressjet.Pt(54), FontFamily: pressjet.FontArchivo, FontSize: pressjet.Pt(10.5),
			LineHeight: pressjet.Num(1.4), Color: "#0f172a", Gap: pressjet.Pt(14),
		}},
			pressjet.Text(pressjet.TextProps{Role: pressjet.RoleHeading, Level: 1, Style: &pressjet.Style{
				FontSize: pressjet.Pt(20), FontWeight: pressjet.FontWeightBold,
			}}, "Quarterly report"),
			pressjet.Chart(pressjet.ChartProps{
				Kind:       pressjet.ChartBar,
				Alt:        "Revenue and costs by quarter in thousands of dollars: revenue grows from 120 to 210, costs from 90 to 130.",
				Categories: []string{"Q1", "Q2", "Q3", "Q4"},
				Series: []pressjet.ChartSeries{
					{Name: "Revenue", Values: []float64{120, 150, 180, 210}, Color: "#2563eb"},
					{Name: "Costs", Values: []float64{90, 100, 115, 130}},
				},
				Legend:    pressjet.LegendTop,
				DataTable: pressjet.Bool(true),
				Axis:      &pressjet.ChartAxis{Minimum: new(0.0), Title: "USD thousands"},
				Style:     &pressjet.Style{Width: pressjet.Pt(460), Height: pressjet.Pt(220)},
				ID:        "revenue",
			}),
			pressjet.Chart(pressjet.ChartProps{
				Kind:       pressjet.ChartBar,
				Alt:        "Orders by region and channel, stacked: the north leads with 70 orders.",
				Categories: []string{"North", "South", "West"},
				Series: []pressjet.ChartSeries{
					{Name: "Web", Values: []float64{40, 25, 30}},
					{Name: "Store", Values: []float64{20, 30, 15}},
					{Name: "Phone", Values: []float64{10, 5, 12}},
				},
				Stacked: pressjet.Bool(true), Horizontal: pressjet.Bool(true),
				Legend: pressjet.LegendBottom, ValueLabels: pressjet.Bool(true),
				Style: &pressjet.Style{Width: pressjet.Pt(460), Height: pressjet.Pt(200)},
			}),
			pressjet.Chart(pressjet.ChartProps{
				Kind:       pressjet.ChartLine,
				Alt:        "Visits per month rise from 12 thousand in January to 31 thousand in June.",
				Categories: []string{"Jan", "Feb", "Mar", "Apr", "May", "Jun"},
				Series: []pressjet.ChartSeries{
					{Name: "Visits", Values: []float64{12, 15, 14, 22, 27, 31}, Color: "#10b981"},
				},
				ValueLabels: pressjet.Bool(true), Grid: pressjet.Bool(false),
				Style: &pressjet.Style{Width: pressjet.Pt(460), Height: pressjet.Pt(180)},
			}),
			pressjet.Chart(pressjet.ChartProps{
				Kind:       pressjet.ChartPie,
				Alt:        "Share of sales by product: hardware 55 percent, software 30 percent, services 15 percent.",
				Categories: []string{"Hardware", "Software", "Services"},
				Series:     []pressjet.ChartSeries{{Name: "Share", Values: []float64{55, 30, 15}}},
				Legend:     pressjet.LegendRight, ValueLabels: pressjet.Bool(true),
				Style: &pressjet.Style{Width: pressjet.Pt(300), Height: pressjet.Pt(180)},
			}),
			pressjet.Chart(pressjet.ChartProps{
				Kind: pressjet.ChartScatter,
				Alt:  "Weight against height for two groups; both rise together.",
				Points: []pressjet.ChartPoints{
					{Name: "Group A", Values: [][2]float64{{150, 52}, {160, 58}, {170, 66}, {180, 77}}},
					{Name: "Group B", Values: [][2]float64{{155, 50}, {165, 59}, {175, 64}, {185, 80}}},
				},
				Legend: pressjet.LegendBottom,
				Axis:   &pressjet.ChartAxis{Title: "Weight (kg)"},
				Style:  &pressjet.Style{Width: pressjet.Pt(360), Height: pressjet.Pt(220)},
			}),
		),
	)
}

// TestConformanceChartsDocument builds spec/fixtures/charts.document.json, which uses a bar, a
// stacked bar, a line, a pie and a scatter chart, and reads it into typed nodes and back.
func TestConformanceChartsDocument(t *testing.T) {
	fixture := readFixture(t, "charts.document.json")
	assertSameJSON(t, chartsDocument(), fixture)
	assertSameJSON(t, decodeNode(t, fixture), fixture)
}

// TestStyleFieldsMatchTheSchema keeps Style in step with the style properties of
// spec/document.schema.json: every schema key has a field, and every field a schema key.
func TestStyleFieldsMatchTheSchema(t *testing.T) {
	var schema struct {
		Defs struct {
			Style struct {
				Properties map[string]json.RawMessage `json:"properties"`
			} `json:"style"`
		} `json:"$defs"`
	}
	if err := json.Unmarshal(readFixture(t, "../document.schema.json"), &schema); err != nil {
		t.Fatal(err)
	}
	var want []string
	for key := range schema.Defs.Style.Properties {
		want = append(want, key)
	}
	var got []string
	styleType := reflect.TypeOf(pressjet.Style{})
	for i := range styleType.NumField() {
		got = append(got, strings.Split(styleType.Field(i).Tag.Get("json"), ",")[0])
	}
	sort.Strings(want)
	sort.Strings(got)
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("Style fields %v differ from the schema's style properties %v", got, want)
	}
}
