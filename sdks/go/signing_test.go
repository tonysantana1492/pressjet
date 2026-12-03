package pressjet_test

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"

	pressjet "github.com/tonysantana1492/pressjet/sdks/go"
)

// wireCase is one case of spec/fixtures/signing/wire.json after "$ref" expansion.
type wireCase struct {
	Name     string
	Path     string
	Status   int
	Request  []byte
	Response []byte
}

type wireFixture struct {
	top   map[string]json.RawMessage
	cases map[string]wireCase
}

func loadWire(t *testing.T) *wireFixture {
	t.Helper()
	data, err := os.ReadFile(filepath.Join("..", "..", "spec", "fixtures", "signing", "wire.json"))
	if err != nil {
		t.Fatal(err)
	}
	fixture := &wireFixture{cases: map[string]wireCase{}}
	if err := json.Unmarshal(data, &fixture.top); err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		Name     string          `json:"name"`
		Path     string          `json:"path"`
		Status   int             `json:"status"`
		Request  json.RawMessage `json:"request"`
		Response json.RawMessage `json:"response"`
	}
	if err := json.Unmarshal(fixture.top["cases"], &cases); err != nil {
		t.Fatal(err)
	}
	for _, c := range cases {
		status := c.Status
		if status == 0 {
			status = http.StatusOK
		}
		fixture.cases[c.Name] = wireCase{
			Name: c.Name, Path: c.Path, Status: status,
			Request: fixture.expand(t, c.Request), Response: fixture.expand(t, c.Response),
		}
	}
	return fixture
}

// expand replaces every {"$ref": name} object with the top-level value, keeping its bytes.
func (f *wireFixture) expand(t *testing.T, raw json.RawMessage) []byte {
	t.Helper()
	var walk func(node any) any
	walk = func(node any) any {
		switch value := node.(type) {
		case map[string]any:
			if name, ok := value["$ref"].(string); ok && len(value) == 1 {
				top, found := f.top[name]
				if !found {
					t.Fatalf("no top-level %q", name)
				}
				return top
			}
			for key, member := range value {
				value[key] = walk(member)
			}
		case []any:
			for i, member := range value {
				value[i] = walk(member)
			}
		}
		return node
	}
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()
	var tree any
	if err := decoder.Decode(&tree); err != nil {
		t.Fatal(err)
	}
	out, err := json.Marshal(walk(tree))
	if err != nil {
		t.Fatal(err)
	}
	return out
}

func (f *wireFixture) bytes(t *testing.T, name string) []byte {
	t.Helper()
	var text string
	if err := json.Unmarshal(f.top[name], &text); err != nil {
		t.Fatal(err)
	}
	decoded, err := base64.StdEncoding.DecodeString(text)
	if err != nil {
		t.Fatal(err)
	}
	return decoded
}

func compact(t *testing.T, data []byte) string {
	t.Helper()
	var out bytes.Buffer
	if err := json.Compact(&out, data); err != nil {
		t.Fatal(err)
	}
	return out.String()
}

// decodeTree reads JSON into plain values, keeping numbers as their text.
func decodeTree(t *testing.T, data []byte) any {
	t.Helper()
	decoder := json.NewDecoder(bytes.NewReader(data))
	decoder.UseNumber()
	var tree any
	if err := decoder.Decode(&tree); err != nil {
		t.Fatal(err)
	}
	return tree
}

// signingServer answers one case and records the request body it received.
func signingServer(t *testing.T, c wireCase, got *[]byte) *pressjet.Client {
	t.Helper()
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost || r.URL.Path != c.Path {
			t.Errorf("%s %s, want POST %s", r.Method, r.URL.Path, c.Path)
		}
		body, _ := io.ReadAll(r.Body)
		*got = body
		if c.Status == http.StatusOK {
			w.Header().Set("Content-Type", "application/json")
		} else {
			w.Header().Set("Content-Type", "application/problem+json")
		}
		w.WriteHeader(c.Status)
		_, _ = w.Write(c.Response)
	}))
	t.Cleanup(server.Close)
	return pressjet.NewClient(pressjet.WithBaseURL(server.URL), pressjet.WithAPIKey("pj_sk_unit"),
		pressjet.WithMaxRetries(0))
}

// requestMatches compares the body sent with the fixture's request, without "version".
func requestMatches(t *testing.T, got []byte, c wireCase) {
	t.Helper()
	tree := decodeTree(t, got)
	if _, has := tree.(map[string]any)["version"]; has {
		t.Errorf("%s sends a version member", c.Name)
	}
	if want := decodeTree(t, c.Request); !reflect.DeepEqual(tree, want) {
		t.Errorf("%s request\n%s\nwant\n%s", c.Name, got, c.Request)
	}
}

func TestSigningWire(t *testing.T) {
	fixture := loadWire(t)
	ctx := context.Background()
	pdf := fixture.bytes(t, "pdf")
	png := fixture.bytes(t, "png")
	evidence := fixture.bytes(t, "evidence")
	envelope := pressjet.Envelope(fixture.top["envelope"])
	revision := pressjet.Revision(fixture.top["revision"])
	var events []pressjet.Event
	if err := json.Unmarshal(fixture.top["events"], &events); err != nil {
		t.Fatal(err)
	}
	token := "03cMzxu51-goM3UuZKSNkJZTxIlxnok9.dGVzdA"

	run := func(name string, call func(*pressjet.Signing) error) wireCase {
		t.Helper()
		c := fixture.cases[name]
		var got []byte
		if err := call(signingServer(t, c, &got).Signing()); err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		requestMatches(t, got, c)
		return c
	}
	checkTransition := func(t *testing.T, tr *pressjet.Transition) {
		t.Helper()
		if tr == nil {
			t.Fatal("nil transition")
		}
		if compact(t, tr.Envelope.JSON()) != compact(t, fixture.top["envelope"]) {
			t.Errorf("envelope changed: %s", tr.Envelope.JSON())
		}
		if len(tr.Events) != 4 || tr.Events[0].Seq() != 1 || tr.Events[0].Type() != "opened" {
			t.Errorf("events %v", tr.Events)
		}
		if len(tr.Effects) != 1 || tr.Effects[0].Kind != "invite" || tr.Effects[0].Token != token ||
			tr.Effects[0].Email != "ana@example.test" {
			t.Errorf("effects %+v", tr.Effects)
		}
	}

	t.Run("prepareTemplate", func(t *testing.T) {
		var prepared *pressjet.PreparedTemplate
		run("prepareTemplate", func(s *pressjet.Signing) (err error) {
			prepared, err = s.PrepareTemplate(ctx, pressjet.PrepareTemplateRequest{
				TemplateID: "agreement", Data: map[string]any{"customer": "Ana Ruiz", "amount": 1200.5},
				TemplateSHA256: "46a81739c6ee7c1d5ed084e7de843a7ed79435cd445513e4dd5c4e5ac395fb4b",
			})
			return
		})
		if !bytes.Equal(prepared.PDF, pdf) || compact(t, prepared.Revision.JSON()) != compact(t, fixture.top["revision"]) {
			t.Errorf("prepared %+v", prepared)
		}
		if prepared.Revision.ID() != "-6ktlrlSpZnO5yh7J6CL1RGzwAdCEGdv" || prepared.Revision.Source() != "pdf" {
			t.Errorf("revision accessors %q %q", prepared.Revision.ID(), prepared.Revision.Source())
		}
	})

	t.Run("preparePdf", func(t *testing.T) {
		var got pressjet.Revision
		run("preparePdf", func(s *pressjet.Signing) (err error) {
			got, err = s.PreparePDF(ctx, pdf, []pressjet.FieldInput{
				{Role: "cliente", Mark: "signature", Page: 1, X: 72, Y: 600, Width: 180, Height: 48},
				{Role: "cliente", Mark: "initials", Page: 1, X: 300, Y: 600, Width: 60, Height: 30.5},
				{Role: "empresa", Mark: "signature", Page: 1, X: 72, Y: 700, Width: 180, Height: 48},
			})
			return
		})
		if compact(t, got.JSON()) != compact(t, fixture.top["revision"]) {
			t.Errorf("revision %s", got.JSON())
		}
	})

	for _, name := range []string{"open", "openWithExpiry"} {
		t.Run(name, func(t *testing.T) {
			request := pressjet.OpenRequest{Revision: revision, Recipients: []string{"ana@example.test", "luis@example.test"}}
			if name == "openWithExpiry" {
				request.ExpiresAt = time.Date(2026, 12, 9, 17, 57, 2, 785_000_000, time.UTC)
			}
			var got *pressjet.Transition
			run(name, func(s *pressjet.Signing) (err error) { got, err = s.Open(ctx, request); return })
			checkTransition(t, got)
			if got.Envelope.ID() != "03cMzxu51-goM3UuZKSNkJZTxIlxnok9" || got.Envelope.Version() != 4 ||
				got.Envelope.Status() != "available" {
				t.Errorf("envelope accessors %q %d %q", got.Envelope.ID(), got.Envelope.Version(), got.Envelope.Status())
			}
		})
	}

	t.Run("view", func(t *testing.T) {
		var view *pressjet.SignerView
		run("view", func(s *pressjet.Signing) (err error) { view, err = s.View(ctx, envelope, token); return })
		if view.Status != "open" || view.Role != "cliente" || len(view.Fields) != 2 || len(view.Pages) != 3 ||
			view.Fields[0].AnchorID != "sig:cliente:signature:f1" || view.Pages[0].Width != 612 ||
			view.Decision != nil || view.PriorAcceptance != nil || view.ConsentVersion != "pressjet-en-v1" ||
			!strings.HasPrefix(view.Consent, "I have reviewed") {
			t.Errorf("view %+v", view)
		}
	})

	decision := pressjet.Decision{
		Action: "accept", Name: "Ana Ruiz", Initials: "AR",
		RevisionID:     "-6ktlrlSpZnO5yh7J6CL1RGzwAdCEGdv",
		PDFSHA256:      "f646007bc42f14f32f4413cf7e9e9ce332e23e2367b41cf1595f3ca776d65500",
		ConsentVersion: "pressjet-en-v1", Consent: true,
	}
	t.Run("decide", func(t *testing.T) {
		var decided *pressjet.Decided
		run("decide", func(s *pressjet.Signing) (err error) {
			decided, err = s.Decide(ctx, pressjet.DecideRequest{
				Envelope: envelope, Token: token, Decision: decision,
				Client:         &pressjet.ClientFacts{IPAddress: "203.0.113.9", UserAgent: "check-signing-library/1"},
				SignatureImage: png, InitialsImage: png,
			})
			return
		})
		if decided.Receipt.ReceiptID != "PfYQc6Oa797uA6sefhzluzlVJLZ343JN" || decided.Receipt.Name != "Ana Ruiz" {
			t.Errorf("receipt %+v", decided.Receipt)
		}
		checkTransition(t, decided.Transition)
	})
	t.Run("decideRepeat has a null transition", func(t *testing.T) {
		var decided *pressjet.Decided
		run("decideRepeat", func(s *pressjet.Signing) (err error) {
			decided, err = s.Decide(ctx, pressjet.DecideRequest{Envelope: envelope, Token: token, Decision: decision})
			return
		})
		if decided.Transition != nil || decided.Receipt.Role != "cliente" {
			t.Errorf("decided %+v", decided)
		}
	})

	t.Run("revoke", func(t *testing.T) {
		var got *pressjet.Transition
		run("revoke", func(s *pressjet.Signing) (err error) { got, err = s.Revoke(ctx, envelope); return })
		checkTransition(t, got)
	})
	t.Run("seal", func(t *testing.T) {
		var sealed *pressjet.Sealed
		run("seal", func(s *pressjet.Signing) (err error) { sealed, err = s.Seal(ctx, envelope, pdf, png, png); return })
		checkTransition(t, &sealed.Transition)
		if !bytes.Equal(sealed.PDF, pdf) || !bytes.Equal(sealed.Evidence, evidence) {
			t.Error("sealed bytes differ")
		}
	})
	t.Run("void", func(t *testing.T) {
		var got *pressjet.Transition
		run("void", func(s *pressjet.Signing) (err error) { got, err = s.Void(ctx, envelope, "Signed by mistake"); return })
		checkTransition(t, got)
	})
	t.Run("voidCopy", func(t *testing.T) {
		var got []byte
		run("voidCopy", func(s *pressjet.Signing) (err error) { got, err = s.VoidCopy(ctx, envelope, pdf, "CANCELLED"); return })
		if !bytes.Equal(got, pdf) {
			t.Error("pdf differs")
		}
	})
	t.Run("effects", func(t *testing.T) {
		var got []pressjet.Effect
		run("effects", func(s *pressjet.Signing) (err error) { got, err = s.Effects(ctx, envelope); return })
		if len(got) != 1 || got[0].Kind != "invite" || got[0].Token != token || got[0].EffectID == "" {
			t.Errorf("effects %+v", got)
		}
	})
	t.Run("verify", func(t *testing.T) {
		run("verify", func(s *pressjet.Signing) error { return s.Verify(ctx, envelope, events) })
	})
	for _, empty := range [][]pressjet.Event{nil, {}} {
		t.Run(fmt.Sprintf("verify sends an empty list as [] (nil %v)", empty == nil), func(t *testing.T) {
			c := fixture.cases["verify"]
			var got []byte
			if err := signingServer(t, c, &got).Signing().Verify(ctx, envelope, empty); err != nil {
				t.Fatal(err)
			}
			if !bytes.Contains(got, []byte(`"events":[]`)) {
				t.Errorf("want \"events\":[] in %s", got)
			}
		})
	}
	t.Run("verifySeal omits the events", func(t *testing.T) {
		c := fixture.cases["verify"]
		var got []byte
		if err := signingServer(t, c, &got).Signing().VerifySeal(ctx, envelope); err != nil {
			t.Fatal(err)
		}
		if _, has := decodeTree(t, got).(map[string]any)["events"]; has {
			t.Errorf("events sent: %s", got)
		}
	})
	t.Run("open sends expiresAt with three fractional digits", func(t *testing.T) {
		c := fixture.cases["openWithExpiry"]
		var got []byte
		_, err := signingServer(t, c, &got).Signing().Open(ctx, pressjet.OpenRequest{
			Revision: revision, Recipients: []string{"ana@example.test"},
			ExpiresAt: time.Date(2026, 12, 9, 18, 57, 2, 785_123_456, time.FixedZone("CET", 3600)),
		})
		if err != nil {
			t.Fatal(err)
		}
		sent, _ := decodeTree(t, got).(map[string]any)["expiresAt"].(string)
		if sent != "2026-12-09T17:57:02.785Z" {
			t.Errorf("expiresAt %q, want 2026-12-09T17:57:02.785Z", sent)
		}
	})
	t.Run("voidCopy and prepareTemplate omit empty strings", func(t *testing.T) {
		var got []byte
		if _, err := signingServer(t, fixture.cases["voidCopy"], &got).Signing().VoidCopy(ctx, envelope, pdf, ""); err != nil {
			t.Fatal(err)
		}
		if _, has := decodeTree(t, got).(map[string]any)["label"]; has {
			t.Errorf("label sent: %s", got)
		}
		_, err := signingServer(t, fixture.cases["prepareTemplate"], &got).Signing().PrepareTemplate(ctx,
			pressjet.PrepareTemplateRequest{TemplateID: "agreement"})
		if err != nil {
			t.Fatal(err)
		}
		if _, has := decodeTree(t, got).(map[string]any)["templateSha256"]; has {
			t.Errorf("templateSha256 sent: %s", got)
		}
	})
}

func TestReceiptReadsInitials(t *testing.T) {
	var receipt pressjet.Receipt
	data := []byte(`{"receiptId":"r","initials":"AR","initialsImageSha256":"abc","signatureImageSha256":"def"}`)
	if err := json.Unmarshal(data, &receipt); err != nil {
		t.Fatal(err)
	}
	if receipt.Initials != "AR" || receipt.InitialsImageSHA256 != "abc" || receipt.SignatureImageSHA256 != "def" {
		t.Errorf("receipt %+v", receipt)
	}
}

func TestAnswersMarshalWithCamelCaseNames(t *testing.T) {
	fixture := loadWire(t)
	envelope := pressjet.Envelope(fixture.top["envelope"])
	transition := pressjet.Transition{Envelope: envelope, Events: []pressjet.Event{}, Effects: []pressjet.Effect{}}
	for name, value := range map[string]any{
		"transition": transition,
		"sealed":     pressjet.Sealed{Transition: transition, PDF: []byte{1}, Evidence: []byte{2}},
		"decided":    pressjet.Decided{Transition: &transition},
		"prepared":   pressjet.PreparedTemplate{Revision: envelope.Revision(), PDF: []byte{1}},
	} {
		data, err := json.Marshal(value)
		if err != nil {
			t.Fatal(err)
		}
		var members map[string]json.RawMessage
		if err := json.Unmarshal(data, &members); err != nil {
			t.Fatal(err)
		}
		for key := range members {
			if strings.ToLower(key[:1]) != key[:1] {
				t.Errorf("%s marshals %q, want camelCase", name, key)
			}
		}
	}
}

func TestTheEnvelopeGoesBackUntouched(t *testing.T) {
	fixture := loadWire(t)
	c := fixture.cases["revoke"]
	var got []byte
	client := signingServer(t, c, &got)
	signing := client.Signing()

	first, err := signing.Revoke(context.Background(), pressjet.Envelope(fixture.top["envelope"]))
	if err != nil {
		t.Fatal(err)
	}
	// What the server answered is what the next call sends back.
	if _, err := signing.Revoke(context.Background(), first.Envelope); err != nil {
		t.Fatal(err)
	}
	var sent struct {
		Envelope json.RawMessage `json:"envelope"`
	}
	if err := json.Unmarshal(got, &sent); err != nil {
		t.Fatal(err)
	}
	want := compact(t, fixture.top["envelope"])
	if compact(t, sent.Envelope) != want {
		t.Fatalf("envelope sent\n%s\nwant\n%s", compact(t, sent.Envelope), want)
	}
	if !strings.Contains(compact(t, sent.Envelope), `"futureField":{"a":1.50}`) {
		t.Fatalf("futureField changed: %s", sent.Envelope)
	}
	if compact(t, first.Envelope.JSON()) != want {
		t.Fatalf("returned envelope changed: %s", first.Envelope.JSON())
	}
}

func TestOpaqueValuesPassThrough(t *testing.T) {
	raw := `{"envelopeId":"e1","version":7,"status":"open","x":[1.50,"a&b"]}`
	var envelope pressjet.Envelope
	if err := json.Unmarshal([]byte(raw), &envelope); err != nil {
		t.Fatal(err)
	}
	if string(envelope.JSON()) != raw || envelope.ID() != "e1" || envelope.Version() != 7 || envelope.Status() != "open" {
		t.Fatalf("envelope %s", envelope.JSON())
	}
	out, err := json.Marshal(map[string]any{"envelope": envelope})
	if err != nil || !strings.Contains(string(out), `1.50`) {
		t.Fatalf("%s, %v", out, err)
	}
	var event pressjet.Event
	if err := json.Unmarshal([]byte(`{"seq":3,"type":"sealed","k":1}`), &event); err != nil || event.Seq() != 3 || event.Type() != "sealed" {
		t.Fatalf("event %s, %v", event, err)
	}
	var empty pressjet.Envelope
	if empty.ID() != "" || empty.Version() != 0 || empty.Status() != "" {
		t.Error("an empty envelope has no accessors")
	}
}

func TestRefusalsKeepTheirCodeAndDetails(t *testing.T) {
	fixture := loadWire(t)
	c := fixture.cases["signerCountInvalid"]
	var got []byte
	_, err := signingServer(t, c, &got).Signing().Open(context.Background(), pressjet.OpenRequest{
		Revision: pressjet.Revision(fixture.top["revision"]), Recipients: []string{"ana@example.test", "luis@example.test"},
	})
	var problem *pressjet.Error
	if !errors.As(err, &problem) {
		t.Fatalf("error %v", err)
	}
	if problem.Status != 422 || problem.Code != pressjet.CodeSignerCountInvalid || problem.RequestID != "req_signer_count_invalid" {
		t.Fatalf("problem %+v", problem)
	}
	var max int
	if err := json.Unmarshal(problem.Extensions["max"], &max); err != nil || max != 32 {
		t.Fatalf("max %q, %v", problem.Extensions["max"], err)
	}
	for _, known := range []string{"code", "title", "status", "type", "requestId"} {
		if _, has := problem.Extensions[known]; has {
			t.Errorf("%q is not an extension member", known)
		}
	}

	seal := fixture.cases["envelopeSealInvalid"]
	_, err = signingServer(t, seal, &got).Signing().View(context.Background(),
		pressjet.Envelope(fixture.top["envelope"]), "x")
	if !errors.Is(err, &pressjet.Error{Code: pressjet.CodeEnvelopeSealInvalid}) {
		t.Fatalf("error %v", err)
	}
}

func TestSigningCodes(t *testing.T) {
	codes := map[pressjet.ErrorCode]string{
		pressjet.CodeClockBehind: "clock_behind", pressjet.CodeConsentRequired: "consent_required",
		pressjet.CodeDecisionAlreadyRecorded:    "decision_already_recorded",
		pressjet.CodeDeclineHasSignatureValues:  "decline_has_signature_values",
		pressjet.CodeDistinctRecipientsRequired: "distinct_recipients_required",
		pressjet.CodeEnvelopeClosed:             "envelope_closed", pressjet.CodeEnvelopeExpired: "envelope_expired",
		pressjet.CodeEnvelopeSealInvalid:        "envelope_seal_invalid",
		pressjet.CodeEnvelopeVersionUnsupported: "envelope_version_unsupported",
		pressjet.CodeEventChainBroken:           "event_chain_broken", pressjet.CodeExpiryInvalid: "expiry_invalid",
		pressjet.CodeIncompatibleTemplate: "incompatible_template", pressjet.CodeInvitationInvalid: "invitation_invalid",
		pressjet.CodeLayoutInvalid: "layout_invalid", pressjet.CodePreparedPDFTooLarge: "prepared_pdf_too_large",
		pressjet.CodePriorAcceptanceChanged:   "prior_acceptance_changed",
		pressjet.CodeRecipientCountMismatch:   "recipient_count_mismatch",
		pressjet.CodeRevisionHashMismatch:     "revision_hash_mismatch",
		pressjet.CodeSignatureImageInvalid:    "signature_image_invalid",
		pressjet.CodeSignatureImageMissing:    "signature_image_missing",
		pressjet.CodeSignatureInitialsInvalid: "signature_initials_invalid",
		pressjet.CodeSignatureNameInvalid:     "signature_name_invalid", pressjet.CodeSignerCountInvalid: "signer_count_invalid",
		pressjet.CodeSigningFailed: "signing_failed", pressjet.CodeSigningFieldInvalid: "signing_field_invalid",
		pressjet.CodeSigningKeysNotConfigured: "signing_keys_not_configured",
		pressjet.CodeTemplateChanged:          "template_changed", pressjet.CodeVoidReasonInvalid: "void_reason_invalid",
		pressjet.CodeWaitingForPreviousSigner: "waiting_for_previous_signer",
	}
	if len(codes) != 29 {
		t.Fatalf("%d codes listed", len(codes))
	}
	for code, want := range codes {
		if string(code) != want {
			t.Errorf("%q != %q", code, want)
		}
	}
}

func TestDecideNeedsAnExplicitTransition(t *testing.T) {
	fixture := loadWire(t)
	c := fixture.cases["decideRepeat"]
	c.Response = []byte(`{"receipt":{"receiptId":"r"}}`)
	var got []byte
	_, err := signingServer(t, c, &got).Signing().Decide(context.Background(),
		pressjet.DecideRequest{Envelope: pressjet.Envelope(fixture.top["envelope"]), Token: "t"})
	if err == nil || !strings.Contains(err.Error(), "transition") {
		t.Fatalf("a missing transition must be refused, got %v", err)
	}
}

func TestTransitionNeedsItsMembers(t *testing.T) {
	fixture := loadWire(t)
	c := fixture.cases["revoke"]
	c.Response = []byte(`{"envelope":{"envelopeId":"e"},"events":[]}`)
	var got []byte
	_, err := signingServer(t, c, &got).Signing().Revoke(context.Background(), pressjet.Envelope(fixture.top["envelope"]))
	if err == nil || !strings.Contains(err.Error(), "effects") {
		t.Fatalf("got %v", err)
	}
}
