package pressjet

import (
	"context"
	"encoding/json"
	"net/http"
	"strings"
	"sync"
	"testing"
)

const testBatchID = "bat_00000000000000000000000000000000"

func TestBatchRenderSendsRecordsAndOneKeyAcrossRetries(t *testing.T) {
	var mu sync.Mutex
	var bodies []map[string]any
	var headers []string
	var paths []string
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		var body map[string]any
		_ = json.NewDecoder(r.Body).Decode(&body)
		mu.Lock()
		bodies = append(bodies, body)
		headers = append(headers, r.Header.Get("Idempotency-Key"))
		paths = append(paths, r.Method+" "+r.URL.Path)
		call := len(bodies)
		mu.Unlock()
		if call == 1 {
			writeProblem(w, http.StatusServiceUnavailable, "server_busy", "")
			return
		}
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusAccepted)
		_, _ = w.Write([]byte(`{"id":"` + testBatchID + `","state":"running","total":2,"output":"merged","url":"/v1/batches/` + testBatchID + `"}`))
	})

	queued, err := client.Batches().Render(context.Background(), "invoice",
		[]map[string]any{{"number": "A"}, {"number": "B"}}, &BatchOptions{Output: "merged", Webhook: true})
	if err != nil {
		t.Fatal(err)
	}
	if queued.ID != testBatchID || queued.Total != 2 || queued.Output != "merged" || queued.State != "running" {
		t.Fatalf("queued %+v", queued)
	}
	mu.Lock()
	defer mu.Unlock()
	if len(bodies) != 2 || paths[0] != "POST /v1/templates/invoice/batch" {
		t.Fatalf("calls %q", paths)
	}
	key, _ := bodies[0]["idempotencyKey"].(string)
	if key == "" || bodies[1]["idempotencyKey"] != key || headers[0] != key || headers[1] != key {
		t.Fatalf("keys %v %v %q", bodies[0]["idempotencyKey"], bodies[1]["idempotencyKey"], headers)
	}
	records, _ := bodies[0]["records"].([]any)
	if len(records) != 2 || bodies[0]["output"] != "merged" || bodies[0]["webhook"] != true {
		t.Fatalf("body %v", bodies[0])
	}
}

func TestBatchRenderUsesTheCallersKeyAndRefusesBadInputBeforeSending(t *testing.T) {
	var mu sync.Mutex
	var sent []map[string]any
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		var body map[string]any
		_ = json.NewDecoder(r.Body).Decode(&body)
		mu.Lock()
		sent = append(sent, body)
		mu.Unlock()
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"id":"` + testBatchID + `","state":"running","total":1,"output":"files","url":"x"}`))
	})
	batches := client.Batches()
	one := []map[string]any{{}}

	if _, err := batches.Render(context.Background(), "invoice", one, &BatchOptions{IdempotencyKey: "invoices-12"}); err != nil {
		t.Fatal(err)
	}
	if _, ok := sent[0]["output"]; ok || sent[0]["idempotencyKey"] != "invoices-12" {
		t.Fatalf("body %v", sent[0])
	}
	for name, call := range map[string]func() error{
		"template": func() error { _, err := batches.Render(context.Background(), "Bad Id", one, nil); return err },
		"empty":    func() error { _, err := batches.Render(context.Background(), "invoice", nil, nil); return err },
		"many": func() error {
			_, err := batches.Render(context.Background(), "invoice", make([]map[string]any, 10001), nil)
			return err
		},
		"output": func() error {
			_, err := batches.Render(context.Background(), "invoice", one, &BatchOptions{Output: "zip"})
			return err
		},
	} {
		if err := call(); err == nil {
			t.Errorf("%s was sent", name)
		}
	}
	if len(sent) != 1 {
		t.Fatalf("%d calls reached the server", len(sent))
	}
}

func TestBatchGetReadsProgressErrorsAndDocuments(t *testing.T) {
	doc := "doc_" + strings.Repeat("a", 32)
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet || r.URL.Path != "/v1/batches/"+testBatchID {
			t.Errorf("%s %s", r.Method, r.URL.Path)
		}
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"id":"` + testBatchID + `","state":"partial","output":"files","total":3,` +
			`"succeeded":2,"failed":1,"errors":[{"index":1,"code":"invalid_document","detail":"bad data"}],` +
			`"documents":["` + doc + `","` + doc + `"],"url":"/v1/batches/` + testBatchID + `",` +
			`"createdAt":"2026-12-06T10:00:00Z","finishedAt":"2026-12-06T10:00:05Z"}`))
	})

	batch, err := client.Batches().Get(context.Background(), testBatchID)
	if err != nil {
		t.Fatal(err)
	}
	if !batch.Done() || batch.State != "partial" || batch.Succeeded != 2 || batch.Failed != 1 {
		t.Fatalf("batch %+v", batch)
	}
	if len(batch.Errors) != 1 || *batch.Errors[0].Index != 1 || *batch.Errors[0].Detail != "bad data" {
		t.Fatalf("errors %+v", batch.Errors)
	}
	if len(batch.Documents) != 2 || batch.Merged != nil || batch.FinishedAt == nil {
		t.Fatalf("batch %+v", batch)
	}
	if _, err := client.Batches().Get(context.Background(), "bat_short"); err == nil {
		t.Fatal("a malformed id was sent")
	}
}
