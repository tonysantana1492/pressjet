package pressjet

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"testing"
)

func TestCreateTicketSendsTheRequestAndReadsTheTicket(t *testing.T) {
	var got map[string]any
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost || r.URL.Path != "/v1/tickets" {
			t.Errorf("unexpected %s %s", r.Method, r.URL.Path)
		}
		if r.Header.Get("Authorization") != "Bearer pj_sk_unit" {
			t.Errorf("the secret key is not sent")
		}
		_ = json.NewDecoder(r.Body).Decode(&got)
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusCreated)
		_, _ = w.Write([]byte(`{"ticket":"pj_tk_a.b","expiresAt":1800000000,"method":"POST",` +
			`"path":"/v1/templates/invoice/render","body":"{\"version\":1,\"data\":{}}"}`))
	})

	ticket, err := client.CreateTicket(context.Background(), TicketRequest{
		Operation: "template-render", Template: "invoice", Origin: "https://app.example.com",
		Body: map[string]any{"version": 1, "data": map[string]any{}}, ExpiresIn: 120,
	})
	if err != nil {
		t.Fatal(err)
	}
	if ticket.Ticket != "pj_tk_a.b" || ticket.Path != "/v1/templates/invoice/render" ||
		ticket.Body != `{"version":1,"data":{}}` || ticket.ExpiresAt != 1800000000 {
		t.Fatalf("unexpected ticket %+v", ticket)
	}
	if got["version"] != float64(1) || got["operation"] != "template-render" ||
		got["template"] != "invoice" || got["origin"] != "https://app.example.com" ||
		got["expiresIn"] != float64(120) || got["body"] == nil {
		t.Fatalf("unexpected request %v", got)
	}
}

func TestCreateTicketSendsLinksJobsAndSingleUse(t *testing.T) {
	var got map[string]any
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		_ = json.NewDecoder(r.Body).Decode(&got)
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusCreated)
		_, _ = w.Write([]byte(`{"ticket":"pj_tk_a.b","expiresAt":1,"method":"GET",` +
			`"path":"/v1/jobs/abc/pdf","url":"/v1/jobs/abc/pdf?ticket=pj_tk_a.b","singleUse":true}`))
	})
	ticket, err := client.CreateTicket(context.Background(), TicketRequest{
		Operation: "job-pdf", Job: "abc", SingleUse: true, Filename: "invoice.pdf",
	})
	if err != nil {
		t.Fatal(err)
	}
	if ticket.URL != "/v1/jobs/abc/pdf?ticket=pj_tk_a.b" || !ticket.SingleUse || ticket.Method != "GET" {
		t.Fatalf("unexpected ticket %+v", ticket)
	}
	if got["job"] != "abc" || got["singleUse"] != true || got["filename"] != "invoice.pdf" ||
		got["link"] != nil {
		t.Fatalf("unexpected request %v", got)
	}
}

func TestCreateTicketRefusesWhatNoTicketCarries(t *testing.T) {
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		t.Error("nothing should be sent")
	})
	for _, request := range []TicketRequest{{Operation: "sign"}, {Operation: "generate", ExpiresIn: 3601}} {
		if _, err := client.CreateTicket(context.Background(), request); err == nil {
			t.Errorf("%+v was accepted", request)
		}
	}
}

func TestTicketRefusalsAreTyped(t *testing.T) {
	client := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		writeProblem(w, http.StatusNotImplemented, "tickets_not_configured", "")
	})
	_, err := client.CreateTicket(context.Background(), TicketRequest{Operation: "generate"})
	var problem *Error
	if !errors.As(err, &problem) || problem.Code != CodeTicketsNotConfigured {
		t.Fatalf("unexpected error %v", err)
	}
}
