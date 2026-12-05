package pressjet

import (
	"context"
	"fmt"
	"net/http"
)

// TicketRequest says what a render ticket allows. Operation is one of "generate", "html",
// "preview", "check" and "template-render".
type TicketRequest struct {
	Operation string `json:"operation"`
	// Template is the template a "template-render" ticket opens; no other operation names one.
	Template string `json:"template,omitempty"`
	// Body is the exact request the browser will send, such as {"version": 1, "data": ...}. The
	// ticket then accepts that body only, and RenderTicket.Body carries it as the text to send.
	Body any `json:"body,omitempty"`
	// Origin is the browser origin, such as https://app.example.com. Browsers need it for CORS.
	Origin string `json:"origin,omitempty"`
	// ExpiresIn is the ticket's lifetime in seconds, 1 to 3600; zero means the server's 300.
	ExpiresIn int `json:"expiresIn,omitempty"`
	// SingleUse makes the first successful answer spend the ticket. The server needs the durable
	// jobs database, or PRESSJET_TICKET_SINGLE_USE=memory on a single replica.
	SingleUse bool `json:"singleUse,omitempty"`
	// Link makes the ticket carry Body (at most 4096 bytes) and open as a plain URL, URL, for an
	// iframe, a link or a download. Not with Origin.
	Link bool `json:"link,omitempty"`
	// Job is the durable job a "job-pdf" ticket opens; its URL is the job's PDF.
	Job string `json:"job,omitempty"`
	// Filename is the file name a link or job PDF suggests.
	Filename string `json:"filename,omitempty"`
}

// RenderTicket is a ticket and how to use it: hand the whole value to the browser as JSON.
type RenderTicket struct {
	// Ticket is the bearer credential, pj_tk_….
	Ticket string `json:"ticket"`
	// ExpiresAt is the expiry in Unix seconds.
	ExpiresAt int64  `json:"expiresAt"`
	Method    string `json:"method"`
	// Path is the route the ticket opens, such as /v1/templates/invoice/render.
	Path string `json:"path"`
	// Body is the exact JSON text to send, when the ticket pinned a body (not for links).
	Body string `json:"body,omitempty"`
	// URL is the path to open for a link or job-pdf ticket, ticket included.
	URL string `json:"url,omitempty"`
	// SingleUse says the first successful answer spends the ticket.
	SingleUse bool `json:"singleUse,omitempty"`
}

var ticketOperations = map[string]bool{
	"generate": true, "html": true, "preview": true, "check": true, "template-render": true,
	"job-pdf": true,
}

// CreateTicket asks for a render ticket (POST /v1/tickets) with the client's secret key.
func (c *Client) CreateTicket(ctx context.Context, request TicketRequest) (*RenderTicket, error) {
	if !ticketOperations[request.Operation] {
		return nil, fmt.Errorf("pressjet: a ticket carries generate, html, preview, check, template-render or job-pdf, not %q", request.Operation)
	}
	if request.ExpiresIn < 0 || request.ExpiresIn > 3600 {
		return nil, fmt.Errorf("pressjet: ExpiresIn is 1 to 3600 seconds")
	}
	body := struct {
		Version int `json:"version"`
		TicketRequest
	}{1, request}
	var ticket RenderTicket
	if err := c.sendJSON(ctx, http.MethodPost, "/v1/tickets", body, &ticket); err != nil {
		return nil, err
	}
	return &ticket, nil
}
