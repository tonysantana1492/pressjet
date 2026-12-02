package pressjet_test

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"time"

	pressjet "github.com/tonysantana1492/pressjet/sdks/go"
)

func ExampleDocument() {
	doc := pressjet.Document(pressjet.DocumentProps{Title: "Hello"},
		pressjet.Page(pressjet.PageProps{Size: pressjet.A4, Style: &pressjet.Style{Padding: pressjet.Pt(40)}},
			pressjet.Text(pressjet.TextProps{Style: &pressjet.Style{FontWeight: pressjet.FontWeightBold}},
				"Hello, ", "world"),
			pressjet.PageNumber("", pressjet.PageNumberProps{}),
		),
	)
	data, _ := json.Marshal(doc)
	fmt.Println(string(data))
	// Output:
	// {"type":"document","properties":{"title":"Hello"},"children":[{"type":"page","properties":{"size":"A4","style":{"padding":40}},"children":[{"type":"text","properties":{"style":{"fontWeight":"bold"}},"children":["Hello, ","world"]},{"type":"text","properties":{"fixed":true,"pageNumberText":"{pageNumber} / {totalPages}"},"children":[]}]}]}
}

func ExampleText() {
	itemCount := 3
	urgent := false
	line := pressjet.Text(pressjet.TextProps{},
		"Items: ", itemCount,
		urgent && true, // false is dropped
		nil,            // so is nil
		[]any{" (", "boxed", ")"},
	)
	data, _ := json.Marshal(line.Children)
	fmt.Println(string(data))
	// Output: ["Items: ","3"," (","boxed",")"]
}

func ExampleView() {
	row := pressjet.View(pressjet.ViewProps{
		Wrap:  new(false),
		Style: &pressjet.Style{FlexDirection: pressjet.FlexDirectionRow, Width: pressjet.Pct(50)},
	})
	data, _ := json.Marshal(row)
	fmt.Println(string(data))
	// Output: {"type":"view","properties":{"style":{"flexDirection":"row","width":"50%"},"wrap":false},"children":[]}
}

func ExampleClient_Generate() {
	client := pressjet.NewClient(pressjet.WithTimeout(30 * time.Second))
	doc := pressjet.Document(pressjet.DocumentProps{Title: "Receipt"},
		pressjet.Page(pressjet.PageProps{Size: pressjet.Letter},
			pressjet.Text(pressjet.TextProps{}, "Thank you for your order.")))

	pdf, err := client.Generate(context.Background(), doc)
	if err != nil {
		var problem *pressjet.Error
		if errors.As(err, &problem) && problem.Code == pressjet.CodeInvalidDocument {
			fmt.Println("fix the document:", problem.Detail)
		}
		return
	}
	_ = os.WriteFile("receipt.pdf", pdf, 0o644)
}

func ExampleClient_Draw() {
	client := pressjet.NewClient()
	flow := pressjet.Flow{
		Page:     pressjet.FlowPage{Width: 612, Height: 792, Margin: 48},
		Defaults: pressjet.FlowDefaults{Size: 11, Gap: 6},
		Commands: []pressjet.FlowCommand{
			{Type: pressjet.FlowText, Text: "Terms of service", Font: pressjet.FlowFontBold, Size: 16},
			{Type: pressjet.FlowText, Text: "These terms apply to every order."},
		},
	}
	pdf, err := client.Draw(context.Background(), flow)
	if err == nil {
		_ = os.WriteFile("terms.pdf", pdf, 0o644)
	}
}

func ExampleIsRetryable() {
	err := error(&pressjet.Error{Status: 503, Code: pressjet.CodeServerBusy, Title: "Busy", RequestID: "r1"})
	fmt.Println(pressjet.IsRetryable(err), err)
	// Output: true Busy (server_busy, request r1)
}

// A signing flow over your own storage: prepare, open, then show the first signer their view.
func ExampleSigning_Open() {
	ctx := context.Background()
	client := pressjet.NewClient()
	signing := client.Signing()

	pdf, _ := os.ReadFile("agreement.pdf")
	revision, err := signing.PreparePDF(ctx, pdf, []pressjet.SigningField{
		{Role: "cliente", Mark: "signature", Page: 1, X: 72, Y: 600, Width: 180, Height: 48},
	})
	if err != nil {
		return
	}
	opened, err := signing.Open(ctx, pressjet.OpenRequest{Revision: revision, Recipients: []string{"ana@example.com"}})
	if err != nil {
		var problem *pressjet.Error
		if errors.As(err, &problem) && problem.Code == pressjet.CodeSignerCountInvalid {
			var most int
			_ = json.Unmarshal(problem.Extensions["max"], &most)
			fmt.Println("at most", most, "signers")
		}
		return
	}
	// Store opened.Envelope and opened.Events in one transaction, then perform the effects.
	for _, effect := range opened.Effects {
		if effect.Kind == "invite" {
			view, _ := signing.View(ctx, opened.Envelope, effect.Token)
			fmt.Println(view.Role, view.Status)
		}
	}
}
