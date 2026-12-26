package pressjet

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"reflect"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

// testClient talks to a fake server with short backoff delays.
func testClient(t *testing.T, handler http.HandlerFunc, opts ...Option) *Client {
	t.Helper()
	server := httptest.NewServer(handler)
	t.Cleanup(server.Close)
	client := NewClient(append([]Option{WithBaseURL(server.URL + "/"), WithAPIKey("pj_sk_unit")},
		opts...)...)
	client.baseDelay = time.Millisecond
	return client
}

// hang answers only after the request context ends, or after a while so the test server can
// close.
func hang(started chan<- struct{}) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if started != nil {
			close(started)
		}
		select {
		case <-r.Context().Done():
		case <-time.After(time.Second):
		}
	}
}

func writeProblem(w http.ResponseWriter, status int, code, detail string) {
	w.Header().Set("Content-Type", "application/problem+json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(map[string]any{
		"type": "https://example.test/" + code, "title": "Refused", "status": status,
		"code": code, "detail": detail, "requestId": "req-1",
	})
}

func TestRetriesRetryableStatusesThenSucceeds(t *testing.T) {
	var calls atomic.Int32
	statuses := []int{http.StatusServiceUnavailable, http.StatusBadGateway}
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		call := int(calls.Add(1))
		if call <= len(statuses) {
			writeProblem(w, statuses[call-1], "server_busy", "")
			return
		}
		_, _ = w.Write([]byte("%PDF-1.7"))
	})
	pdf, err := client.Merge(context.Background(), []byte("a"))
	if err != nil {
		t.Fatal(err)
	}
	if string(pdf) != "%PDF-1.7" || calls.Load() != 3 {
		t.Fatalf("pdf %q after %d calls", pdf, calls.Load())
	}
}

func TestStopsAfterMaxRetries(t *testing.T) {
	var calls atomic.Int32
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		writeProblem(w, http.StatusTooManyRequests, "rate_limited", "")
	}, WithMaxRetries(1))
	_, err := client.Merge(context.Background(), []byte("a"))
	var problem *Error
	if !errors.As(err, &problem) || problem.Code != CodeRateLimited || !IsRetryable(err) {
		t.Fatalf("unexpected error %v", err)
	}
	if calls.Load() != 2 {
		t.Fatalf("%d calls, want 2", calls.Load())
	}
}

func TestDoesNotRetryOtherRefusals(t *testing.T) {
	var calls atomic.Int32
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		writeProblem(w, http.StatusBadRequest, "invalid_document", "/children/0: bad")
	})
	_, err := client.Generate(context.Background(), Document(DocumentProps{}))
	if calls.Load() != 1 || IsRetryable(err) {
		t.Fatalf("%d calls, err %v", calls.Load(), err)
	}
}

func TestWaitsForRetryAfter(t *testing.T) {
	var calls atomic.Int32
	var gap time.Duration
	var first time.Time
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		if calls.Add(1) == 1 {
			first = time.Now()
			w.Header().Set("Retry-After", "1")
			writeProblem(w, http.StatusServiceUnavailable, "server_busy", "")
			return
		}
		gap = time.Since(first)
		_, _ = w.Write([]byte("ok"))
	})
	if _, err := client.Merge(context.Background(), []byte("a")); err != nil {
		t.Fatal(err)
	}
	if gap < 900*time.Millisecond {
		t.Fatalf("retried after %v, want about 1s", gap)
	}
}

func TestRetryAfterPastTheTimeoutFailsAtOnce(t *testing.T) {
	var calls atomic.Int32
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		w.Header().Set("Retry-After", "30")
		writeProblem(w, http.StatusServiceUnavailable, "server_busy", "")
	}, WithTimeout(2*time.Second))
	start := time.Now()
	_, err := client.Merge(context.Background(), []byte("a"))
	var problem *Error
	if !errors.As(err, &problem) || problem.RetryAfter != 30*time.Second {
		t.Fatalf("unexpected error %v", err)
	}
	if calls.Load() != 1 || time.Since(start) > time.Second {
		t.Fatalf("%d calls in %v", calls.Load(), time.Since(start))
	}
}

func TestBackoffIsJitteredAndCapped(t *testing.T) {
	client := NewClient()
	for attempt := range 8 {
		delay := client.backoff(attempt)
		nominal := float64(baseRetryDelay) * float64(int(1)<<attempt)
		low, high := time.Duration(nominal*0.75), time.Duration(nominal*1.25)
		if delay < min(low, maxRetryDelay) || delay > min(high, maxRetryDelay) {
			t.Fatalf("attempt %d: delay %v outside [%v, %v]", attempt, delay, low, high)
		}
	}
}

func TestParsesProblemDocuments(t *testing.T) {
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		writeProblem(w, http.StatusUnprocessableEntity, "invalid_document", "/children/0/type: unknown")
	})
	_, err := client.Generate(context.Background(), Document(DocumentProps{}))
	var problem *Error
	if !errors.As(err, &problem) {
		t.Fatalf("not an *Error: %v", err)
	}
	if problem.Status != 422 || problem.Code != CodeInvalidDocument || problem.Title != "Refused" ||
		problem.Detail != "/children/0/type: unknown" || problem.RequestID != "req-1" ||
		problem.Type != "https://example.test/invalid_document" {
		t.Fatalf("unexpected problem %+v", problem)
	}
	want := "Refused: /children/0/type: unknown (invalid_document, request req-1)"
	if err.Error() != want {
		t.Fatalf("message %q, want %q", err.Error(), want)
	}
	if !errors.Is(err, &Error{Code: CodeInvalidDocument}) || errors.Is(err, &Error{Code: CodeUnauthorized}) {
		t.Fatal("errors.Is does not match by code")
	}
}

func TestAnswersThatAreNotProblems(t *testing.T) {
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("X-Request-Id", "proxy-7")
		w.WriteHeader(http.StatusBadGateway)
		_, _ = w.Write([]byte("<html>bad gateway</html>"))
	}, WithMaxRetries(0))
	_, err := client.Health(context.Background())
	var problem *Error
	if !errors.As(err, &problem) || problem.Code != "http_502" || problem.Status != 502 ||
		problem.RequestID != "proxy-7" {
		t.Fatalf("unexpected error %v", err)
	}
	if err.Error() != "Bad Gateway (http_502, request proxy-7)" {
		t.Fatalf("message %q", err.Error())
	}
}

func TestMaxResponseBytes(t *testing.T) {
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		flusher := w.(http.Flusher)
		_, _ = w.Write([]byte(strings.Repeat("x", 600)))
		flusher.Flush() // no Content-Length: the limit applies while reading
		_, _ = w.Write([]byte(strings.Repeat("x", 600)))
	}, WithMaxResponseBytes(1000))
	if _, err := client.Merge(context.Background(), []byte("a")); !errors.Is(err, ErrResponseTooLarge) {
		t.Fatalf("unexpected error %v", err)
	}

	announced := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write([]byte(strings.Repeat("x", 1001)))
	}, WithMaxResponseBytes(1000))
	if _, err := announced.Merge(context.Background(), []byte("a")); !errors.Is(err, ErrResponseTooLarge) {
		t.Fatalf("unexpected error %v", err)
	}
}

func TestContextDeadline(t *testing.T) {
	client := testClient(t, hang(nil))
	ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
	defer cancel()
	_, err := client.Merge(ctx, []byte("a"))
	var timeout *TimeoutError
	if !errors.As(err, &timeout) || !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("unexpected error %v", err)
	}
	if IsRetryable(err) {
		t.Fatal("a timeout is not retryable")
	}
}

func TestClientTimeout(t *testing.T) {
	client := testClient(t, hang(nil), WithTimeout(50*time.Millisecond))
	_, err := client.Merge(context.Background(), []byte("a"))
	if !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("unexpected error %v", err)
	}
}

func TestContextCancel(t *testing.T) {
	started := make(chan struct{})
	client := testClient(t, hang(started))
	ctx, cancel := context.WithCancel(context.Background())
	go func() {
		<-started
		cancel()
	}()
	_, err := client.Merge(ctx, []byte("a"))
	var timeout *TimeoutError
	if !errors.Is(err, context.Canceled) || errors.As(err, &timeout) {
		t.Fatalf("unexpected error %v", err)
	}
}

func TestConnectionFailuresAreRetriedAndWrapped(t *testing.T) {
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	var accepted atomic.Int32
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			accepted.Add(1)
			_ = conn.Close()
		}
	}()
	t.Cleanup(func() { _ = listener.Close() })

	client := NewClient(WithBaseURL("http://"+listener.Addr().String()), WithMaxRetries(2))
	client.baseDelay = time.Millisecond
	_, err = client.Health(context.Background())
	var connection *ConnectionError
	if !errors.As(err, &connection) || connection.Unwrap() == nil || !IsRetryable(err) {
		t.Fatalf("unexpected error %v", err)
	}
	if accepted.Load() != 3 {
		t.Fatalf("%d connections, want 3", accepted.Load())
	}
}

func TestCheckReadsALayoutReport(t *testing.T) {
	var path string
	var body map[string]any
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		path = r.URL.Path
		data, _ := io.ReadAll(r.Body)
		_ = json.Unmarshal(data, &body)
		_, _ = w.Write([]byte(`{"ok":false,"pageCount":1,
			"pages":[{"number":1,"width":595.3,"height":841.9,"filled":0.4}],
			"diagnostics":[
			 {"code":"missing_glyph","severity":"error","pointer":"/children/0","page":1,
			  "message":"no glyph","fix":"Replace them.","characters":["U+4E2D"],"count":1},
			 {"code":"word_broken","severity":"warning","pointer":"/children/1","page":1,
			  "message":"broken","fix":"Widen it.","lines":2,"width":30},
			 {"code":"outside_page","severity":"error","pointer":"/children/2","page":1,
			  "message":"cut off","fix":"Make it fit.","overflow":{"right":12.5}}],
			"dropped":4}`))
	})
	loose := json.RawMessage(`{"type":"document","children":[]}`)
	report, err := client.Check(context.Background(), loose)
	if err != nil {
		t.Fatal(err)
	}
	if path != "/v1/check" || body["version"] != float64(1) || body["layout"].(map[string]any)["type"] != "document" {
		t.Fatalf("sent %s %v", path, body)
	}
	if report.OK || report.PageCount != 1 || report.Dropped != 4 || len(report.Pages) != 1 ||
		report.Pages[0].Filled != 0.4 || len(report.Diagnostics) != 3 {
		t.Fatalf("unexpected report %+v", report)
	}
	glyph, broken, outside := report.Diagnostics[0], report.Diagnostics[1], report.Diagnostics[2]
	if glyph.Code != DiagnosticMissingGlyph || glyph.Characters[0] != "U+4E2D" || glyph.Count != 1 ||
		broken.Lines != 2 || broken.Width != 30 || outside.Overflow["right"] != 12.5 {
		t.Fatalf("unexpected diagnostics %+v", report.Diagnostics)
	}
	if found := report.Errors(); len(found) != 2 {
		t.Fatalf("%d errors, want 2", len(found))
	}
}

func TestCheckRefusesAnAnswerThatIsNotALayoutReport(t *testing.T) {
	client := testClient(t, func(w http.ResponseWriter, _ *http.Request) {
		_, _ = w.Write([]byte(`{"pageCount":0}`))
	})
	_, err := client.Check(context.Background(), Document(DocumentProps{}))
	if err == nil || !strings.Contains(err.Error(), "not a layout report") {
		t.Fatalf("err = %v", err)
	}
}

func TestRequestShapeAndHeaders(t *testing.T) {
	var request *http.Request
	var body map[string]any
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		request = r
		data, _ := io.ReadAll(r.Body)
		_ = json.Unmarshal(data, &body)
		_ = json.NewEncoder(w).Encode(map[string]any{
			"pdfBase64": "JVBERg==", "totalPages": 1,
			"pages": []any{map[string]any{
				"pageNumber": 1, "width": 2, "height": 3, "dataUrl": "data:image/png;base64,iVBO",
			}},
		})
	}, WithHeader("X-Tenant", "acme"))
	ctx := ContextWithHeaders(context.Background(), http.Header{"X-Call": {"one"}})
	preview, err := client.Preview(ctx, Document(DocumentProps{Title: "t"}), nil)
	if err != nil {
		t.Fatal(err)
	}
	if string(preview.PDF) != "%PDF" || preview.TotalPages != 1 || len(preview.Pages) != 1 ||
		preview.Pages[0].Width != 2 || preview.Pages[0].Height != 3 ||
		string(preview.Pages[0].PNG) != "\x89PN" {
		t.Fatalf("unexpected preview %+v", preview)
	}
	if request.Method != http.MethodPost || request.URL.Path != "/v1/preview" {
		t.Fatalf("sent %s %s", request.Method, request.URL.Path)
	}
	for header, want := range map[string]string{
		"Authorization": "Bearer pj_sk_unit", "User-Agent": "pressjet-go/" + Version,
		"Content-Type": "application/json", "X-Tenant": "acme", "X-Call": "one",
	} {
		if got := request.Header.Get(header); got != want {
			t.Errorf("%s: %q, want %q", header, got, want)
		}
	}
	if len(request.Header.Get("X-Request-Id")) == 0 {
		t.Error("no X-Request-Id")
	}
	if body["version"] != float64(1) || body["layout"] == nil {
		t.Fatalf("unexpected body %v", body)
	}
	if options, ok := body["options"].(map[string]any); !ok || len(options) != 0 {
		t.Fatalf("options %v, want {}", body["options"])
	}
}

func TestSignSendsUTCSigningTime(t *testing.T) {
	var body struct {
		PDF       string            `json:"pdf"`
		Signature map[string]string `json:"signature"`
	}
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		_ = json.NewDecoder(r.Body).Decode(&body)
		_, _ = w.Write([]byte("%PDF"))
	})
	when := time.Date(2026, 5, 1, 12, 0, 0, 0, time.FixedZone("x", -5*3600))
	_, err := client.Sign(context.Background(), []byte("%PDF"),
		SignatureDetails{Name: "Ada", Reason: "Approval", SigningTime: when})
	if err != nil {
		t.Fatal(err)
	}
	if body.PDF != "JVBERg==" || body.Signature["signingTime"] != "2026-05-01T17:00:00Z" ||
		body.Signature["name"] != "Ada" || body.Signature["reason"] != "Approval" {
		t.Fatalf("unexpected body %+v", body)
	}
}

func TestSignOmitsZeroSigningTime(t *testing.T) {
	var body map[string]any
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		_ = json.NewDecoder(r.Body).Decode(&body)
		_, _ = w.Write([]byte("%PDF"))
	})
	if _, err := client.Sign(context.Background(), []byte("%PDF"),
		SignatureDetails{Name: "Ada", Reason: "Approval"}); err != nil {
		t.Fatal(err)
	}
	signature, ok := body["signature"].(map[string]any)
	if !ok {
		t.Fatalf("unexpected body %+v", body)
	}
	if _, present := signature["signingTime"]; present {
		t.Fatalf("signingTime sent for a zero time: %+v", signature)
	}
	if signature["name"] != "Ada" || signature["reason"] != "Approval" {
		t.Fatalf("unexpected signature %+v", signature)
	}
}

func TestOverlaySendsPageNumbersOrAll(t *testing.T) {
	var path string
	var body map[string]any
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		path = r.URL.Path
		_ = json.NewDecoder(r.Body).Decode(&body)
		_, _ = w.Write([]byte("%PDF"))
	})
	x, y := 72.0, 600.0
	marks := []OverlayMark{
		{Pages: []int{2}, X: &x, Y: &y, Width: 160, Height: 40, Content: Text(TextProps{}, "Signed")},
		{AllPages: true, Width: 300, Height: 80, Content: Text(TextProps{}, "VOIDED")},
	}
	if _, err := client.Overlay(context.Background(), []byte("%PDF"), marks); err != nil {
		t.Fatal(err)
	}
	sent, _ := json.Marshal(body["marks"])
	want := `[{"content":{"children":["Signed"],"properties":{},"type":"text"},"height":40,"pages":[2],"width":160,"x":72,"y":600},` +
		`{"content":{"children":["VOIDED"],"properties":{},"type":"text"},"height":80,"pages":"all","width":300}]`
	if path != "/v1/overlay" || body["pdf"] != "JVBERg==" || string(sent) != want {
		t.Fatalf("unexpected request %s %+v %s", path, body, sent)
	}
	if _, ok := body["fonts"]; ok {
		t.Fatalf("fonts sent without WithFonts: %+v", body)
	}
	both := []OverlayMark{{Pages: []int{1}, AllPages: true, Width: 1, Height: 1, Content: Text(TextProps{}, "A")}}
	if _, err := client.Overlay(context.Background(), []byte("%PDF"), both); err == nil {
		t.Fatal("a mark with Pages and AllPages was sent")
	}
}

func TestEnvironmentFallbacks(t *testing.T) {
	t.Setenv("PRESSJET_API_KEY", "pj_sk_env")
	t.Setenv("PRESSJET_URL", "http://env.example:9/")
	client := NewClient()
	if client.apiKey != "pj_sk_env" || client.baseURL != "http://env.example:9" {
		t.Fatalf("got %q %q", client.apiKey, client.baseURL)
	}
	client = NewClient(WithAPIKey("explicit"), WithBaseURL("http://x"))
	if client.apiKey != "explicit" || client.baseURL != "http://x" {
		t.Fatalf("options did not win: %q %q", client.apiKey, client.baseURL)
	}
	t.Setenv("PRESSJET_URL", "")
	if NewClient().baseURL != DefaultBaseURL {
		t.Fatal("default base URL not used")
	}
}

func TestParseRetryAfter(t *testing.T) {
	if parseRetryAfter("2") != 2*time.Second || parseRetryAfter("") != 0 ||
		parseRetryAfter("soon") != 0 {
		t.Fatal("seconds not parsed")
	}
	date := time.Now().Add(3 * time.Second).UTC().Format(http.TimeFormat)
	if got := parseRetryAfter(date); got <= time.Second || got > 3*time.Second {
		t.Fatalf("date parsed as %v", got)
	}
}

func TestRedirectIsReturnedWithoutFollowing(t *testing.T) {
	var calls atomic.Int32
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		http.Redirect(w, r, "/elsewhere", http.StatusTemporaryRedirect)
	})
	_, err := client.Health(context.Background())
	var problem *Error
	if !errors.As(err, &problem) || problem.Status != http.StatusTemporaryRedirect || calls.Load() != 1 {
		t.Fatalf("redirect returned %v after %d requests", err, calls.Load())
	}
}

func TestNonpositiveResponseLimitKeepsDefault(t *testing.T) {
	if NewClient(WithMaxResponseBytes(0)).maxResponseBytes != DefaultMaxResponseBytes {
		t.Fatal("zero removed the default response bound")
	}
}

func TestFormattedClientOmitsCredentials(t *testing.T) {
	client := NewClient(WithAPIKey("private-key-marker"), WithHeader("X-Key", "private-header-marker"))
	if strings.Contains(fmt.Sprintf("%v %+v %#v", client, client, client), "private-") {
		t.Fatal("formatted client exposed a credential")
	}
}

func TestHTMLImageAttachment(t *testing.T) {
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		var body struct {
			Version int
			HTML    string
			Images  map[string]string
		}
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil || r.URL.Path != "/v1/html" || body.Version != 1 || body.HTML != "<p>Hi</p>" || body.Images["logo"] != "YWJj" {
			t.Errorf("unexpected HTML request: %+v, %v", body, err)
		}
		_, _ = io.WriteString(w, "pdf")
	})
	pdf, err := client.HTML(context.Background(), "<p>Hi</p>", &HTMLOptions{Images: map[string][]byte{"logo": []byte("abc")}})
	if err != nil || string(pdf) != "pdf" {
		t.Fatalf("HTML returned %q, %v", pdf, err)
	}
}

// sameJSON reports whether value marshals to the JSON want, ignoring key order and escaping.
func sameJSON(t *testing.T, value any, want string) bool {
	t.Helper()
	data, err := json.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	var got, expected any
	if err := json.Unmarshal(data, &got); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal([]byte(want), &expected); err != nil {
		t.Fatalf("bad expectation %s: %v", want, err)
	}
	return reflect.DeepEqual(got, expected)
}

// recordBodies answers every request with answer and keeps each request's path and body.
func recordBodies(t *testing.T, answer string) (*Client, map[string]map[string]any) {
	t.Helper()
	bodies := map[string]map[string]any{}
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		var body map[string]any
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
			t.Errorf("%s: %v", r.URL.Path, err)
		}
		bodies[r.URL.Path] = body
		_, _ = io.WriteString(w, answer)
	})
	return client, bodies
}

func TestFontsAreSentWithDocuments(t *testing.T) {
	client, bodies := recordBodies(t, `{"ok":true,"pageCount":1,"pages":[],"diagnostics":[],`+
		`"pdfBase64":"JVBERg==","totalPages":0}`)
	ctx := context.Background()
	doc := Document(DocumentProps{})
	brand := WithFonts(
		Font{Family: "Brand", Weight: 700, Style: FontStyleItalic, Src: []byte("abc")},
		Font{Src: []byte{1, 2, 3}},
	)
	if _, err := client.Generate(ctx, doc, brand); err != nil {
		t.Fatal(err)
	}
	if _, err := client.Preview(ctx, doc, &RasterOptions{Scale: 2}, brand); err != nil {
		t.Fatal(err)
	}
	if _, err := client.Check(ctx, doc, brand, nil); err != nil {
		t.Fatal(err)
	}
	want := `[{"family":"Brand","weight":700,"style":"italic","src":"YWJj"},{"src":"AQID"}]`
	for _, path := range []string{"/v1/generate", "/v1/preview", "/v1/check"} {
		if !sameJSON(t, bodies[path]["fonts"], want) || bodies[path]["layout"] == nil {
			t.Errorf("%s sent %v", path, bodies[path])
		}
	}
	if options := bodies["/v1/preview"]["options"].(map[string]any); options["scale"] != float64(2) {
		t.Errorf("preview options %v", options)
	}

	if _, err := client.Generate(ctx, doc); err != nil {
		t.Fatal(err)
	}
	if _, sent := bodies["/v1/generate"]["fonts"]; sent {
		t.Errorf("fonts sent without WithFonts: %v", bodies["/v1/generate"])
	}
}

func TestHTMLSendsPrintSettings(t *testing.T) {
	client, bodies := recordBodies(t, "%PDF")
	_, err := client.HTML(context.Background(), "<p>Lease</p>", &HTMLOptions{
		Profile: ProfilePDFA2B, Conformance: Conformance{StandardPDFA2B, StandardPDFUA1},
		Created: "2026-11-01T09:00:00Z", Lang: "en", FontFamily: "Brand",
		Fonts: []Font{{Family: "Brand", Src: []byte("abc")}}, Engine: EngineReference,
	})
	if err != nil {
		t.Fatal(err)
	}
	want := `{"version":1,"html":"<p>Lease</p>","profile":"pdf-a-2b",` +
		`"conformance":["pdf-a-2b","pdf-ua-1"],"created":"2026-11-01T09:00:00Z","lang":"en",` +
		`"fontFamily":"Brand","fonts":[{"family":"Brand","src":"YWJj"}],"engine":"reference"}`
	if !sameJSON(t, bodies["/v1/html"], want) {
		t.Fatalf("sent %v\nwant %s", bodies["/v1/html"], want)
	}
}

func TestHTMLMultipartSendsRawImages(t *testing.T) {
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/v1/html" {
			t.Error(r.URL.Path)
		}
		form, err := r.MultipartReader()
		if err != nil {
			t.Error(err)
			return
		}
		manifest, err := form.NextPart()
		if err != nil {
			t.Error(err)
			return
		}
		body, err := io.ReadAll(manifest)
		if err != nil || manifest.FormName() != "request" || !strings.Contains(string(body), `"version":1`) {
			t.Errorf("unexpected manifest: %s, %v", body, err)
		}
		part, err := form.NextPart()
		if err != nil {
			t.Error(err)
			return
		}
		body, err = io.ReadAll(part)
		if err != nil || part.FormName() != "photos/logo.jpg" || !slices.Equal(body, []byte{0, 255}) {
			t.Errorf("unexpected attachment: %v, %v", body, err)
		}
		io.WriteString(w, "%PDF")
	})
	pdf, err := client.HTMLMultipart(context.Background(), "<img src='photos/logo.jpg'>", map[string][]byte{"photos/logo.jpg": {0, 255}}, nil)
	if err != nil || string(pdf) != "%PDF" {
		t.Fatalf("HTMLMultipart returned %s, %v", pdf, err)
	}
}

func TestCheckHTMLReadsAReportWithAnchors(t *testing.T) {
	client, bodies := recordBodies(t, `{"ok":false,"pageCount":1,
		"pages":[{"number":1,"width":612,"height":792,"filled":0.5}],
		"diagnostics":[
		 {"code":"missing_resource","severity":"error","pointer":"","message":"no logo",
		  "fix":"Attach it."},
		 {"code":"ignored_css","severity":"warning","pointer":"","message":"float",
		  "fix":"Use flexbox."}],
		"anchors":[{"id":"terms","page":1,"x":72,"y":90.5,"width":468,"height":14}]}`)
	options := &HTMLOptions{
		Stylesheets: []string{"p { color: red }"}, Profile: ProfilePDFUA1, Lang: "en",
		Engine: EngineReference,
	}
	report, err := client.CheckHTML(context.Background(), "<p id=terms>Terms</p>", options)
	if err != nil {
		t.Fatal(err)
	}
	body := bodies["/v1/check"]
	if body["version"] != float64(1) || body["html"] != "<p id=terms>Terms</p>" ||
		body["profile"] != "pdf-ua-1" || body["lang"] != "en" || body["layout"] != nil {
		t.Fatalf("sent %v", body)
	}
	if _, sent := body["engine"]; sent || options.Engine != EngineReference {
		t.Fatalf("engine sent %v, caller's options now %+v", body["engine"], options)
	}
	if report.OK || len(report.Diagnostics) != 2 ||
		report.Diagnostics[0].Code != DiagnosticMissingResource ||
		report.Diagnostics[1].Code != DiagnosticIgnoredCSS || len(report.Errors()) != 1 {
		t.Fatalf("unexpected report %+v", report)
	}
	want := []Anchor{{ID: "terms", Page: 1, X: 72, Y: 90.5, Width: 468, Height: 14}}
	if !slices.Equal(report.Anchors, want) {
		t.Fatalf("anchors %+v, want %+v", report.Anchors, want)
	}

	if _, err := client.CheckHTML(context.Background(), "<p>Hi</p>", nil); err != nil {
		t.Fatal(err)
	}
	if !sameJSON(t, bodies["/v1/check"], `{"version":1,"html":"<p>Hi</p>"}`) {
		t.Fatalf("sent %v", bodies["/v1/check"])
	}
}

func TestVerifySendsTheCodeAndReadsTheAnswer(t *testing.T) {
	client, bodies := recordBodies(t, `{"valid":true,"id":"OH-2026-0417",
		"digest":"q3f0bJ4mWkqfXp7wE0v1Zw","page":2,"totalPages":19,"signature":"valid",
		"documentMatches":true}`)
	code := "https://verify.example/check?id=OH-2026-0417&v=1&d=q3f0bJ4mWkqfXp7wE0v1Zw&p=2/19&s=abc"
	doc := Document(DocumentProps{Verification: &Verification{ID: "OH-2026-0417"}})
	result, err := client.Verify(context.Background(), code, &VerifyOptions{
		PublicKey: "MCowBQYDK2VwAyEA", Layout: doc,
	})
	if err != nil {
		t.Fatal(err)
	}
	want := `{"version":1,"code":"` + code + `","publicKey":"MCowBQYDK2VwAyEA",` +
		`"layout":{"type":"document","properties":{"verification":{"id":"OH-2026-0417"}},"children":[]}}`
	if !sameJSON(t, bodies["/v1/verify"], want) {
		t.Fatalf("sent %v\nwant %s", bodies["/v1/verify"], want)
	}
	if !result.Valid || result.ID != "OH-2026-0417" || result.Digest != "q3f0bJ4mWkqfXp7wE0v1Zw" ||
		result.Page != 2 || result.TotalPages != 19 || result.Signature != SignatureValid ||
		result.DocumentMatches == nil || !*result.DocumentMatches || result.Reason != "" {
		t.Fatalf("unexpected result %+v", result)
	}

	client, bodies = recordBodies(t, `{"valid":false,"reason":"not a Pressjet verification code"}`)
	result, err = client.Verify(context.Background(), "hello", nil)
	if err != nil {
		t.Fatal(err)
	}
	if !sameJSON(t, bodies["/v1/verify"], `{"version":1,"code":"hello"}`) {
		t.Fatalf("sent %v", bodies["/v1/verify"])
	}
	if result.Valid || result.Reason == "" || result.DocumentMatches != nil || result.Signature != "" {
		t.Fatalf("unexpected result %+v", result)
	}
}

func TestVerifyRefusesAnAnswerThatIsNotAVerification(t *testing.T) {
	client := testClient(t, func(w http.ResponseWriter, _ *http.Request) {
		_, _ = w.Write([]byte(`{"id":"OH-1"}`))
	})
	_, err := client.Verify(context.Background(), "PJV1:OH-1:abc:1/1", nil)
	if err == nil || !strings.Contains(err.Error(), "not a verification") {
		t.Fatalf("err = %v", err)
	}
}

func TestVerificationInHTMLAndInfo(t *testing.T) {
	client, bodies := recordBodies(t, "%PDF")
	_, err := client.HTML(context.Background(), "<p>Lease</p>", &HTMLOptions{
		Verification: &Verification{ID: "OH-1", Position: VerificationTopLeft, Caption: new(false)},
	})
	if err != nil {
		t.Fatal(err)
	}
	want := `{"version":1,"html":"<p>Lease</p>",` +
		`"verification":{"id":"OH-1","position":"top-left","caption":false}}`
	if !sameJSON(t, bodies["/v1/html"], want) {
		t.Fatalf("sent %v\nwant %s", bodies["/v1/html"], want)
	}

	for answer, key := range map[string]string{
		`{"name":"pressjet","operations":["check","verify"],"verificationKey":"8ZJ3q"}`: "8ZJ3q",
		`{"name":"pressjet","operations":["check","verify"],"verificationKey":null}`:    "",
	} {
		client := testClient(t, func(w http.ResponseWriter, _ *http.Request) {
			_, _ = io.WriteString(w, answer)
		})
		info, err := client.Info(context.Background())
		if err != nil || info.VerificationKey != key || !slices.Contains(info.Operations, "verify") {
			t.Fatalf("info %+v, %v", info, err)
		}
	}
}

func TestBarcodeDiagnosticsAreRead(t *testing.T) {
	client, _ := recordBodies(t, `{"ok":true,"pageCount":1,
		"pages":[{"number":1,"width":612,"height":792,"filled":0.3}],
		"diagnostics":[
		 {"code":"barcode_too_small","severity":"warning","pointer":"/children/0/children/0",
		  "page":1,"message":"narrow modules","fix":"Make it larger.","module":0.18},
		 {"code":"barcode_covered","severity":"warning","pointer":"/children/0/children/1",
		  "page":1,"message":"covered","fix":"Move it."}]}`)
	report, err := client.Check(context.Background(), Document(DocumentProps{}))
	if err != nil {
		t.Fatal(err)
	}
	small, covered := report.Diagnostics[0], report.Diagnostics[1]
	if small.Code != DiagnosticBarcodeTooSmall || small.Module != 0.18 ||
		covered.Code != DiagnosticBarcodeCovered || len(report.Errors()) != 0 {
		t.Fatalf("unexpected diagnostics %+v", report.Diagnostics)
	}
}

func assertJSONEqual(t *testing.T, got []byte, want string) {
	t.Helper()
	var a, b any
	if err := json.Unmarshal(got, &a); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal([]byte(want), &b); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(a, b) {
		t.Fatalf("body %s, want %s", got, want)
	}
}

func TestSignSendsPAdESOptions(t *testing.T) {
	var body struct {
		Signature map[string]any `json:"signature"`
	}
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		_ = json.NewDecoder(r.Body).Decode(&body)
		_, _ = w.Write([]byte("%PDF"))
	})
	_, err := client.Sign(context.Background(), []byte("%PDF"), SignatureDetails{
		Name: "Ada", Reason: "Approval", SigningTime: time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC),
		CertifyLevel: 2, Level: LevelBLTA, Field: "Buyer", Digest: "SHA-384",
		Visible: &VisibleSignature{Page: 1, Rect: [4]float64{72, 72, 272, 132}},
		Lock:    &FieldLock{Action: "include", Fields: []string{"Total"}},
	})
	if err != nil {
		t.Fatal(err)
	}
	signature := body.Signature
	if signature["certify"] != 2.0 || signature["level"] != "B-LTA" || signature["field"] != "Buyer" ||
		signature["digest"] != "SHA-384" || signature["rsaPadding"] != nil {
		t.Fatalf("unexpected signature %+v", signature)
	}
	visible := signature["visible"].(map[string]any)
	if visible["page"] != 1.0 || len(visible["rect"].([]any)) != 4 || visible["lines"] != nil {
		t.Fatalf("unexpected visible %+v", visible)
	}
	if lock := signature["lock"].(map[string]any); lock["action"] != "include" {
		t.Fatalf("unexpected lock %+v", lock)
	}
	if _, err := client.Sign(context.Background(), nil, SignatureDetails{CertifyLevel: 4}); err == nil {
		t.Fatal("CertifyLevel 4 was accepted")
	}
}

func TestEditAndReadText(t *testing.T) {
	var paths []string
	var bodies []map[string]any
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		paths = append(paths, r.URL.Path)
		var body map[string]any
		_ = json.NewDecoder(r.Body).Decode(&body)
		bodies = append(bodies, body)
		if r.URL.Path == "/v1/read-text" {
			w.Header().Set("content-type", "application/json")
			_, _ = w.Write([]byte(`{"version":1,"pages":[{"page":2,"width":612,"height":792,"unreadableText":false,"blocks":[{"index":0,"text":"Draft","align":"left","editable":true,"font":{"name":"Helvetica","size":12,"bold":false,"italic":false},"lines":[{"text":"Draft","x":72,"y":80,"width":27,"height":12}],"x":72,"y":80,"width":27,"height":12}]}]}`))
			return
		}
		_, _ = w.Write([]byte("%PDF"))
	})
	block := 0
	edits := []TextEdit{{Page: 2, Find: "Draft", Replace: "", Block: &block}}
	if _, err := client.EditText(context.Background(), []byte("%PDF"), edits,
		&EditTextOptions{SubstituteMissingGlyphs: true}); err != nil {
		t.Fatal(err)
	}
	edit := bodies[0]["edits"].([]any)[0].(map[string]any)
	if paths[0] != "/v1/edit-text" || bodies[0]["onMissingGlyph"] != "substitute" ||
		edit["replace"] != "" || edit["block"] != 0.0 || len(edit) != 4 {
		t.Fatalf("unexpected edit request %s %+v", paths[0], bodies[0])
	}
	pages, err := client.ReadText(context.Background(), []byte("%PDF"), 2)
	if err != nil {
		t.Fatal(err)
	}
	if len(pages) != 1 || pages[0].Blocks[0].X != 72 || pages[0].Blocks[0].Lines[0].Text != "Draft" ||
		bodies[1]["options"].(map[string]any)["pages"].([]any)[0] != 2.0 {
		t.Fatalf("unexpected text %+v", pages)
	}
}

func TestValidateSignaturesAndEncrypt(t *testing.T) {
	var paths []string
	var bodies []map[string]any
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		paths = append(paths, r.URL.Path)
		var body map[string]any
		_ = json.NewDecoder(r.Body).Decode(&body)
		bodies = append(bodies, body)
		if r.URL.Path == "/v1/validate-signatures" {
			w.Header().Set("content-type", "application/json")
			_, _ = w.Write([]byte(`{"valid":false,"validationTime":"2026-05-01T12:00:00Z","signatures":[{"field":"Signature1","kind":"signature","indication":"FAILED","level":null,"modifications":{"level":"other","details":["page changed"]},"errors":["tampered"],"warnings":[]}]}`))
			return
		}
		_, _ = w.Write([]byte("%PDF"))
	})
	when := time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC)
	report, err := client.ValidateSignatures(context.Background(), []byte("%PDF"),
		&ValidationOptions{TrustAnchors: []string{"PEM"}, ValidationTime: &when})
	if err != nil {
		t.Fatal(err)
	}
	if report.Valid || len(report.Signatures) != 1 || report.Signatures[0].Indication != "FAILED" ||
		report.Signatures[0].Modifications.Level != "other" || report.Signatures[0].Errors[0] != "tampered" {
		t.Fatalf("unexpected report %+v", report)
	}
	if bodies[0]["validationTime"] != "2026-05-01T12:00:00Z" || bodies[0]["trustAnchors"].([]any)[0] != "PEM" {
		t.Fatalf("unexpected body %+v", bodies[0])
	}
	if _, err := client.Encrypt(context.Background(), []byte("%PDF"),
		EncryptOptions{OwnerPassword: "owner", Permissions: []string{"print"}}); err != nil {
		t.Fatal(err)
	}
	encryption := bodies[1]["encryption"].(map[string]any)
	if paths[1] != "/v1/encrypt" || encryption["ownerPassword"] != "owner" || encryption["userPassword"] != nil {
		t.Fatalf("unexpected encrypt request %s %+v", paths[1], encryption)
	}
	if _, err := client.Encrypt(context.Background(), nil, EncryptOptions{}); err == nil {
		t.Fatal("an empty owner password was accepted")
	}
}
