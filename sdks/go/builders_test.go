package pressjet_test

import (
	"encoding/json"
	"slices"
	"testing"
	"time"

	pressjet "github.com/tonysantana1492/pressjet/sdks/go"
)

func TestTextChildrenAreNormalized(t *testing.T) {
	var missing *pressjet.Node
	showTotal := false
	node := pressjet.Text(pressjet.TextProps{},
		"Total: ", 42, " / ", 1.5, nil, missing, showTotal && true,
		[]any{" a", []string{" b", " c"}},
		pressjet.Text(pressjet.TextProps{}, "span"),
	)
	want := `{"type":"text","properties":{},"children":["Total: ","42"," / ","1.5"," a"," b"," c",` +
		`{"type":"text","properties":{},"children":["span"]}]}`
	assertJSONString(t, node, want)
}

func TestUnsetPropertiesAreOmittedAndFalseIsSent(t *testing.T) {
	assertJSONString(t, pressjet.View(pressjet.ViewProps{}),
		`{"type":"view","properties":{},"children":[]}`)
	assertJSONString(t, pressjet.View(pressjet.ViewProps{
		Wrap: new(false), Fixed: new(false), Break: new(false), KeepTogether: new(true),
	}), `{"type":"view","properties":{"wrap":false,"fixed":false,"break":false,"keepTogether":true},"children":[]}`)
	assertJSONString(t, pressjet.Page(pressjet.PageProps{}),
		`{"type":"page","properties":{},"children":[]}`)
}

func TestStyleValues(t *testing.T) {
	style := &pressjet.Style{
		Width: pressjet.Pct(50), Height: pressjet.Len("2cm"), Margin: pressjet.Auto,
		Padding: pressjet.Len("4 8"), FontWeight: pressjet.Weight(600),
		LineHeight: pressjet.Num(1.4), Opacity: pressjet.Float(0),
	}
	assertJSONString(t, style, `{"width":"50%","height":"2cm","margin":"auto","padding":"4 8",`+
		`"fontWeight":600,"lineHeight":1.4,"opacity":0}`)
}

func TestNewStyleValues(t *testing.T) {
	style := &pressjet.Style{
		Display: pressjet.DisplayBlock, BoxSizing: pressjet.BoxSizingContentBox,
		MarginVertical: pressjet.Len("4 8"), MarginHorizontal: pressjet.Pt(6),
		FontFamily: "Brand, Archivo, sans-serif", FontStyle: pressjet.FontStyleItalic,
		TextDecoration: "underline line-through", Orphans: 3, Widows: 2,
		BorderTop: pressjet.Len("1 solid #ddd"), BorderLeft: pressjet.Pt(0.5),
		BorderRightWidth: pressjet.Pt(2), BorderLeftWidth: pressjet.Len("1mm"),
		BorderRightColor: "#111", BorderLeftColor: "red",
		BorderStyle: pressjet.BorderHidden, BorderTopStyle: pressjet.BorderNone,
		BorderRightStyle: pressjet.BorderDashed, BorderBottomStyle: pressjet.BorderDotted,
		BorderLeftStyle: pressjet.BorderSolid,
		Transform:       "rotate(-30deg) scale(1.2)", TransformOrigin: "left top",
	}
	assertJSONString(t, style, `{"display":"block","boxSizing":"content-box",`+
		`"marginVertical":"4 8","marginHorizontal":6,`+
		`"fontFamily":"Brand, Archivo, sans-serif","fontStyle":"italic",`+
		`"textDecoration":"underline line-through","orphans":3,"widows":2,`+
		`"borderTop":"1 solid #ddd","borderLeft":0.5,"borderRightWidth":2,"borderLeftWidth":"1mm",`+
		`"borderRightColor":"#111","borderLeftColor":"red","borderStyle":"hidden",`+
		`"borderTopStyle":"none","borderRightStyle":"dashed","borderBottomStyle":"dotted",`+
		`"borderLeftStyle":"solid","transform":"rotate(-30deg) scale(1.2)","transformOrigin":"left top"}`)
}

func TestDocumentAndStructureProperties(t *testing.T) {
	doc := pressjet.Document(pressjet.DocumentProps{
		Title: "Lease", Lang: "es-MX", Created: "2026-11-01T09:00:00Z",
		Conformance: pressjet.Conformance{pressjet.StandardPDFA2B, pressjet.StandardPDFUA1},
	}, pressjet.Page(pressjet.PageProps{Size: "A4 landscape"}))
	assertJSONString(t, doc, `{"type":"document","properties":{"title":"Lease","lang":"es-MX",`+
		`"created":"2026-11-01T09:00:00Z","conformance":["pdf-a-2b","pdf-ua-1"]},`+
		`"children":[{"type":"page","properties":{"size":"A4 landscape"},"children":[]}]}`)

	assertJSONString(t, pressjet.View(pressjet.ViewProps{
		KeepWithNext: new(true), Role: pressjet.RoleFigure, Alt: "Floor plan", ID: "plan",
	}), `{"type":"view","properties":{"keepWithNext":true,"role":"figure","alt":"Floor plan",`+
		`"id":"plan"},"children":[]}`)
	assertJSONString(t, pressjet.Text(pressjet.TextProps{
		KeepWithNext: new(true), KeepTogether: new(false), Role: pressjet.RoleHeading, Level: 2,
		ID: "terms",
	}, "Terms"), `{"type":"text","properties":{"keepTogether":false,"keepWithNext":true,`+
		`"role":"heading","level":2,"id":"terms"},"children":["Terms"]}`)
	assertJSONString(t, pressjet.Image(pressjet.ImageProps{
		Src: "AQID", KeepWithNext: new(false), Role: pressjet.RoleArtifact, ID: "logo",
	}), `{"type":"image","properties":{"src":"AQID","keepWithNext":false,"role":"artifact",`+
		`"id":"logo"},"children":[]}`)
}

func TestConformanceReadsOneStandardOrAList(t *testing.T) {
	for input, want := range map[string]pressjet.Conformance{
		`"pdf-a-2b"`:              {pressjet.StandardPDFA2B},
		`["pdf-a-2b","pdf-ua-1"]`: {pressjet.StandardPDFA2B, pressjet.StandardPDFUA1},
		`null`:                    nil,
	} {
		var got pressjet.Conformance
		if err := json.Unmarshal([]byte(input), &got); err != nil {
			t.Fatalf("%s: %v", input, err)
		}
		if !slices.Equal(got, want) {
			t.Fatalf("%s: got %v, want %v", input, got, want)
		}
	}
	var wrong pressjet.Conformance
	if err := json.Unmarshal([]byte(`7`), &wrong); err == nil {
		t.Fatal("a number was read as conformance")
	}
}

func TestBarcodeAndVerificationProperties(t *testing.T) {
	assertJSONString(t, pressjet.Barcode(pressjet.BarcodeProps{
		Format: pressjet.BarcodeQR, Value: "https://verify.example/{pageNumber}",
		ErrorCorrection: pressjet.ErrorCorrectionQ, Style: &pressjet.Style{Width: pressjet.Pt(90)},
		Fixed: new(true), Wrap: new(false), Break: new(false), KeepWithNext: new(true),
		Role: pressjet.RoleFigure, Alt: "Link to the lease", ID: "link",
	}), `{"type":"barcode","properties":{"format":"qr","value":"https://verify.example/{pageNumber}",`+
		`"errorCorrection":"Q","style":{"width":90},"fixed":true,"wrap":false,"break":false,`+
		`"keepWithNext":true,"role":"figure","alt":"Link to the lease","id":"link"},"children":[]}`)
	assertJSONString(t, pressjet.Barcode(pressjet.BarcodeProps{
		Format: pressjet.BarcodePDF417, Value: "OH-1", ErrorCorrection: pressjet.PDF417Level(0),
		Columns: 6,
	}), `{"type":"barcode","properties":{"format":"pdf417","value":"OH-1","errorCorrection":0,`+
		`"columns":6},"children":[]}`)
	assertJSONString(t, pressjet.Barcode(pressjet.BarcodeProps{
		Format: pressjet.BarcodeCode128, Value: "OH-1",
	}), `{"type":"barcode","properties":{"format":"code128","value":"OH-1"},"children":[]}`)

	doc := pressjet.Document(pressjet.DocumentProps{Title: "Lease", Verification: &pressjet.Verification{
		ID: "OH-2026-0417", URL: "https://verify.example/check", Format: pressjet.BarcodeDataMatrix,
		Position: pressjet.VerificationLeftEdge, Size: 48, Inset: pressjet.Float(0),
		Caption: new(false),
	}})
	assertJSONString(t, doc, `{"type":"document","properties":{"title":"Lease","verification":{`+
		`"id":"OH-2026-0417","url":"https://verify.example/check","format":"datamatrix",`+
		`"position":"left-edge","size":48,"inset":0,"caption":false}},"children":[]}`)
	assertJSONString(t, pressjet.Document(pressjet.DocumentProps{
		Verification: &pressjet.Verification{ID: "OH-1"},
	}), `{"type":"document","properties":{"verification":{"id":"OH-1"}},"children":[]}`)
}

func TestErrorCorrectionReadsALevelOrAName(t *testing.T) {
	for input, want := range map[string]pressjet.ErrorCorrection{
		`"H"`: pressjet.ErrorCorrectionH,
		`8`:   pressjet.PDF417Level(8),
		`0`:   "0",
	} {
		var got pressjet.ErrorCorrection
		if err := json.Unmarshal([]byte(input), &got); err != nil {
			t.Fatalf("%s: %v", input, err)
		}
		if got != want {
			t.Fatalf("%s: got %q, want %q", input, got, want)
		}
		assertJSONString(t, got, input)
	}
	var wrong pressjet.ErrorCorrection
	if err := json.Unmarshal([]byte(`[3]`), &wrong); err == nil {
		t.Fatal("an array was read as error correction")
	}
}

func TestImageSourceAndPageNumberDefaults(t *testing.T) {
	assertJSONString(t, pressjet.Image(pressjet.ImageProps{Src: []byte{1, 2, 3}}),
		`{"type":"image","properties":{"src":"AQID"},"children":[]}`)
	assertJSONString(t, pressjet.Image(pressjet.ImageProps{Src: "data:image/png;base64,AQID"}),
		`{"type":"image","properties":{"src":"data:image/png;base64,AQID"},"children":[]}`)
	assertJSONString(t, pressjet.PageNumber("", pressjet.PageNumberProps{}),
		`{"type":"text","properties":{"fixed":true,"pageNumberText":"{pageNumber} / {totalPages}"},"children":[]}`)
	assertJSONString(t, pressjet.PageNumber("{pageNumber}",
		pressjet.PageNumberProps{Fixed: new(false)}),
		`{"type":"text","properties":{"fixed":false,"pageNumberText":"{pageNumber}"},"children":[]}`)
}

func TestImageRejectsOtherSources(t *testing.T) {
	defer func() {
		if recover() == nil {
			t.Fatal("expected a panic for an int src")
		}
	}()
	pressjet.Image(pressjet.ImageProps{Src: 7})
}

func TestFlowCommandsAndCreationDate(t *testing.T) {
	flow := pressjet.Flow{
		Page:         pressjet.FlowPage{Width: 100, Height: 100, Margin: 10},
		Defaults:     pressjet.FlowDefaults{Size: 10, Gap: 2, KeepTogether: new(false)},
		CreationDate: time.Date(2026, 1, 2, 3, 4, 5, 0, time.FixedZone("x", 3600)),
		Commands: []pressjet.FlowCommand{
			{Type: pressjet.FlowReserve, Amount: 0},
			pressjet.FlowImageBytes([]byte{1, 2, 3}),
		},
	}
	assertJSONString(t, flow, `{"page":{"width":100,"height":100,"margin":10},`+
		`"defaults":{"size":10,"gap":2,"keepTogether":false},`+
		`"commands":[{"type":"reserve","amount":0},{"type":"image","src":"AQID"}],`+
		`"creationDate":"2026-01-02T02:04:05Z"}`)
}

func assertJSONString(t *testing.T, value any, want string) {
	t.Helper()
	got, err := json.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	var gotTree, wantTree any
	if err := json.Unmarshal(got, &gotTree); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal([]byte(want), &wantTree); err != nil {
		t.Fatalf("bad expectation %s: %v", want, err)
	}
	if !jsonEqual(gotTree, wantTree) {
		t.Fatalf("got  %s\nwant %s", got, want)
	}
}

func jsonEqual(a, b any) bool {
	left, _ := json.Marshal(a)
	right, _ := json.Marshal(b)
	return string(left) == string(right)
}

func TestTableProperties(t *testing.T) {
	assertJSONString(t, pressjet.Table(pressjet.TableProps{
		Columns: []pressjet.TableColumn{{Header: "Item"}},
	}), `{"type":"table","properties":{"columns":[{"header":"Item"}]},"children":[]}`)
	node := pressjet.Table(pressjet.TableProps{
		Columns: []pressjet.TableColumn{
			{Header: "Item"},
			{Header: "Qty", Width: pressjet.Pt(60), Align: pressjet.TextAlignRight,
				Style: &pressjet.Style{Color: "#333333"}},
		},
		Rows: [][]any{
			{"Widget", 2.5},
			{nil, pressjet.Text(pressjet.TextProps{}, "n/a")},
		},
		HeaderStyle: &pressjet.Style{FontSize: pressjet.Pt(9)}, RepeatHeader: new(false),
		KeepWithNext: new(true), Break: new(true), ID: "items",
	})
	assertJSONString(t, node, `{"type":"table","properties":{"break":true,"rows":[["Widget",2.5],`+
		`[null,{"type":"text","properties":{},"children":["n/a"]}]],"headerStyle":{"fontSize":9},`+
		`"repeatHeader":false,"keepWithNext":true,"id":"items","columns":[{"header":"Item"},`+
		`{"header":"Qty","width":60,"align":"right","style":{"color":"#333333"}}]},"children":[]}`)
	defer func() {
		if recover() == nil {
			t.Fatal("a bool cell was accepted")
		}
	}()
	pressjet.Table(pressjet.TableProps{
		Columns: []pressjet.TableColumn{{Header: "Paid"}}, Rows: [][]any{{true}},
	})
}

func TestChartProperties(t *testing.T) {
	assertJSONString(t, pressjet.Chart(pressjet.ChartProps{Kind: pressjet.ChartPie}),
		`{"type":"chart","properties":{"kind":"pie"},"children":[]}`)
	node := pressjet.Chart(pressjet.ChartProps{
		Kind: pressjet.ChartBar, Alt: "Sales", Categories: []string{"A", "B"},
		Series:  []pressjet.ChartSeries{{Name: "Units", Values: []float64{1, 2.5}, Color: "#2563eb"}, {}},
		Stacked: new(true), Grid: new(false), Legend: pressjet.LegendTop,
		Axis:  &pressjet.ChartAxis{Minimum: new(0.0), Title: "Units"},
		Style: &pressjet.Style{Width: pressjet.Pt(300)}, ID: "sales",
	})
	assertJSONString(t, node, `{"type":"chart","properties":{"kind":"bar","style":{"width":300},`+
		`"categories":["A","B"],"series":[{"name":"Units","values":[1,2.5],"color":"#2563eb"},`+
		`{"values":[]}],"stacked":true,"legend":"top","grid":false,"axis":{"minimum":0,"title":"Units"},`+
		`"alt":"Sales","id":"sales"},"children":[]}`)
	scatter := pressjet.Chart(pressjet.ChartProps{
		Kind: pressjet.ChartScatter, Points: []pressjet.ChartPoints{{Values: [][2]float64{{1, 2}}}},
	})
	assertJSONString(t, scatter,
		`{"type":"chart","properties":{"kind":"scatter","points":[{"values":[[1,2]]}]},"children":[]}`)
}

func TestHideOnFirstPage(t *testing.T) {
	assertJSONString(t, pressjet.View(pressjet.ViewProps{Fixed: new(true), HideOnFirstPage: new(true)}),
		`{"type":"view","properties":{"fixed":true,"hideOnFirstPage":true},"children":[]}`)
	assertJSONString(t, pressjet.PageNumber("", pressjet.PageNumberProps{HideOnFirstPage: new(true)}),
		`{"type":"text","properties":{"fixed":true,"hideOnFirstPage":true,`+
			`"pageNumberText":"{pageNumber} / {totalPages}"},"children":[]}`)
}

func TestFieldAndAssociatedFileSerialize(t *testing.T) {
	field := pressjet.Field(pressjet.FieldProps{
		Kind: "checkbox", Name: "accept", Label: "Accept",
		Style: &pressjet.Style{Width: pressjet.Pt(18), Height: pressjet.Pt(18)},
		Value: false,
	})
	assertJSONString(t, field, `{"type":"field","properties":{"kind":"checkbox","name":"accept","label":"Accept","style":{"width":18,"height":18},"value":false},"children":[]}`)
	var decoded pressjet.Node
	if err := json.Unmarshal([]byte(`{"type":"field","properties":{"kind":"checkbox","value":false}}`), &decoded); err != nil {
		t.Fatal(err)
	}
	if decoded.Properties.FieldValue != false {
		t.Fatalf("unchecked field decoded as %v", decoded.Properties.FieldValue)
	}
	assertJSONString(t, pressjet.Document(pressjet.DocumentProps{
		Conformance: pressjet.Conformance{pressjet.StandardPDFA3B},
		AssociatedFiles: []pressjet.AssociatedFile{{
			Name: "sample.txt", MediaType: "text/plain", Description: "Source",
			Relationship: "source", Bytes: []byte("bytes"),
		}},
	}), `{"type":"document","properties":{"conformance":["pdf-a-3b"],"associatedFiles":[{"name":"sample.txt","mediaType":"text/plain","description":"Source","relationship":"source","base64":"Ynl0ZXM="}]},"children":[]}`)
}

func TestAnAutomaticTableNamesTheColumnOfEachCell(t *testing.T) {
	cell := func(column int, text string) *pressjet.Node {
		return pressjet.Text(pressjet.TextProps{Role: pressjet.RoleCell, SharedColumn: pressjet.Int(column)}, text)
	}
	row := pressjet.View(pressjet.ViewProps{Role: pressjet.RoleRow}, cell(0, "a"), cell(1, "b"))
	spanning := pressjet.View(pressjet.ViewProps{Role: pressjet.RoleCell, SharedColumn: pressjet.Int(0), ColumnSpan: 2})
	stated := pressjet.Text(pressjet.TextProps{Role: pressjet.RoleCell, SharedColumn: pressjet.Int(0), ColumnWidth: 72.5}, "c")
	shared := pressjet.View(pressjet.ViewProps{Role: pressjet.RoleCell, SharedColumn: pressjet.Int(1), ColumnShare: 25})
	table := pressjet.View(pressjet.ViewProps{Role: pressjet.RoleTable, AutoTableColumns: pressjet.Bool(true)}, row,
		pressjet.View(pressjet.ViewProps{Role: pressjet.RoleRow}, spanning),
		pressjet.View(pressjet.ViewProps{Role: pressjet.RoleRow}, stated, shared))
	assertJSONString(t, table, `{"type":"view","properties":{"autoTableColumns":true,"role":"table"},"children":[`+
		`{"type":"view","properties":{"role":"row"},"children":[`+
		`{"type":"text","properties":{"sharedColumn":0,"role":"cell"},"children":["a"]},`+
		`{"type":"text","properties":{"sharedColumn":1,"role":"cell"},"children":["b"]}]},`+
		`{"type":"view","properties":{"role":"row"},"children":[`+
		`{"type":"view","properties":{"sharedColumn":0,"columnSpan":2,"role":"cell"},"children":[]}]},`+
		`{"type":"view","properties":{"role":"row"},"children":[`+
		`{"type":"text","properties":{"sharedColumn":0,"columnWidth":72.5,"role":"cell"},"children":["c"]},`+
		`{"type":"view","properties":{"sharedColumn":1,"columnShare":25,"role":"cell"},"children":[]}]}]}`)
}

func TestAViewSetsItsContentInColumns(t *testing.T) {
	title := pressjet.Text(pressjet.TextProps{SpanColumns: true}, "Title")
	view := pressjet.View(pressjet.ViewProps{Columns: &pressjet.Columns{
		Count: 3, Width: 120, Gap: pressjet.Float(0), Rule: "1pt solid #999999", Fill: pressjet.ColumnFillAuto,
	}}, title)
	want := `{"type":"view","properties":{"columns":{"count":3,"width":120,"gap":0,"rule":"1pt solid #999999","fill":"auto"}},"children":[` +
		`{"type":"text","properties":{"columnSpan":"all"},"children":["Title"]}]}`
	assertJSONString(t, view, want)

	var decoded pressjet.Node
	if err := json.Unmarshal([]byte(want), &decoded); err != nil {
		t.Fatal(err)
	}
	columns := decoded.Properties.ColumnLayout
	if columns == nil || columns.Count != 3 || *columns.Gap != 0 || columns.Fill != pressjet.ColumnFillAuto {
		t.Fatalf("columns = %+v", columns)
	}
	var barcode pressjet.Properties
	if err := json.Unmarshal([]byte(`{"columns":4,"columnSpan":2}`), &barcode); err != nil ||
		barcode.Columns != 4 || barcode.ColumnSpan != 2 || barcode.ColumnLayout != nil {
		t.Fatalf("barcode = %+v, %v", barcode, err)
	}
}

func TestBreakPage(t *testing.T) {
	node := pressjet.Text(pressjet.TextProps{BreakPage: true}, "Terms")
	assertJSONString(t, node, `{"type":"text","properties":{"break":"page"},"children":["Terms"]}`)

	var page, plain pressjet.Properties
	if err := json.Unmarshal([]byte(`{"break":"page"}`), &page); err != nil || !page.BreakPage || page.Break != nil {
		t.Fatalf("page = %+v, %v", page, err)
	}
	if err := json.Unmarshal([]byte(`{"break":true}`), &plain); err != nil || plain.BreakPage ||
		plain.Break == nil || !*plain.Break {
		t.Fatalf("plain = %+v, %v", plain, err)
	}
}
