package pressjet

import (
	"context"
	"net/http"
	"net/http/httptest"
	"sync"
	"testing"
)

func TestDocumentPDFFollowsARedirectWithoutTheKey(t *testing.T) {
	var mu sync.Mutex
	var followed http.Header
	bucket := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		followed = r.Header.Clone()
		mu.Unlock()
		if r.URL.RawQuery != "X-Amz-Signature=abc" {
			t.Errorf("presigned query %q", r.URL.RawQuery)
		}
		_, _ = w.Write([]byte("%PDF"))
	}))
	t.Cleanup(bucket.Close)
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "Bearer pj_sk_unit" {
			t.Errorf("the server call lacks the key")
		}
		w.Header().Set("Location", bucket.URL+"/doc.pdf?X-Amz-Signature=abc")
		w.WriteHeader(http.StatusFound)
	}, WithHeader("X-Tenant", "t"))
	ctx := ContextWithHeaders(context.Background(), http.Header{"X-Call": {"c"}})

	pdf, err := client.Documents().PDF(ctx, "doc_"+"00000000000000000000000000000000")
	if err != nil {
		t.Fatal(err)
	}
	mu.Lock()
	defer mu.Unlock()
	if string(pdf) != "%PDF" || followed == nil {
		t.Fatalf("pdf %q, followed %v", pdf, followed != nil)
	}
	for _, name := range []string{"Authorization", "X-Tenant", "X-Call"} {
		if followed.Get(name) != "" {
			t.Errorf("%s was sent to the presigned URL", name)
		}
	}
}

func TestStoredRendersKeepOneIdempotencyKeyAcrossRetries(t *testing.T) {
	var mu sync.Mutex
	var keys []string
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		keys = append(keys, r.Header.Get("Idempotency-Key"))
		call := len(keys)
		mu.Unlock()
		if call == 1 {
			writeProblem(w, http.StatusServiceUnavailable, "server_busy", "")
			return
		}
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"id":"doc_00000000000000000000000000000000","bytes":4,` +
			`"sha256":"aa","pages":1,"url":"/v1/documents/doc_00000000000000000000000000000000/pdf",` +
			`"createdAt":"2026-12-05T10:00:00Z","expiresAt":null,"metadata":{}}`))
	})
	documents := client.Documents()

	if _, err := documents.Generate(context.Background(), Document(DocumentProps{}), nil); err != nil {
		t.Fatal(err)
	}
	if _, err := documents.Generate(context.Background(), Document(DocumentProps{}), nil); err != nil {
		t.Fatal(err)
	}
	mu.Lock()
	defer mu.Unlock()
	if len(keys) != 3 || keys[0] == "" || keys[1] != keys[0] || keys[2] == keys[0] {
		t.Fatalf("idempotency keys %q", keys)
	}
}
