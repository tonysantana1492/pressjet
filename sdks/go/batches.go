package pressjet

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"regexp"
)

// BatchQueued is what [Batches.Render] answers: the batch that was queued, or the one an earlier
// call with the same idempotency key queued.
type BatchQueued struct {
	// ID is "bat_" and 32 hexadecimal digits.
	ID string `json:"id"`
	// State is "running", "succeeded", "partial" or "failed".
	State string `json:"state"`
	// Total is the number of records.
	Total int `json:"total"`
	// Output is "files" or "merged".
	Output string `json:"output"`
	// URL is the batch's path on the server, /v1/batches/{id}.
	URL string `json:"url"`
}

// BatchError is a record that failed, or (with a nil Index) a merge that did.
type BatchError struct {
	// Index is the record's position in the request, counted from zero.
	Index *int    `json:"index"`
	Code  *string `json:"code"`
	// Detail is the server's reason.
	Detail *string `json:"detail"`
}

// Batch is a batch's progress and outcome, from [Batches.Get].
type Batch struct {
	ID    string `json:"id"`
	State string `json:"state"`
	// Output is "files" or "merged".
	Output    string `json:"output"`
	Total     int    `json:"total"`
	Succeeded int    `json:"succeeded"`
	Failed    int    `json:"failed"`
	// Errors lists up to 1,000 failed records.
	Errors []BatchError `json:"errors"`
	// Documents holds the ids of the records that succeeded, in record order (output "files").
	Documents []string `json:"documents,omitempty"`
	// Merged is the id of the joined document once the batch has finished (output "merged").
	Merged     *string `json:"merged,omitempty"`
	URL        string  `json:"url"`
	CreatedAt  string  `json:"createdAt"`
	FinishedAt *string `json:"finishedAt"`
}

// Done reports whether the batch has finished, whatever its outcome.
func (b *Batch) Done() bool { return b.State != "running" }

// BatchOptions are the optional settings of [Batches.Render].
type BatchOptions struct {
	// Output is "files" (the default) or "merged".
	Output string
	// IdempotencyKey names the request: the same key with the same records answers the same batch.
	// Empty sends a new random key, kept across the call's retries.
	IdempotencyKey string
	// Webhook asks for a notice when the batch finishes, if the server has a receiver for the
	// project.
	Webhook bool
}

// Batches is the group of batch-rendering calls, from [Client.Batches]. They need a secret key,
// a stored template and a server with the durable jobs database; otherwise the server answers
// [CodeStorageUnavailable].
type Batches struct {
	client *Client
}

// Batches returns the batch calls (/v1/templates/{id}/batch and /v1/batches).
func (c *Client) Batches() *Batches { return &Batches{client: c} }

var batchID = regexp.MustCompile(`^bat_[0-9a-f]{32}$`)

// Render renders the stored template id for each of records, up to 10,000, each the data of a
// template render. The batch runs in the background: poll [Batches.Get] until it is done.
func (b *Batches) Render(ctx context.Context, id string, records []map[string]any, opts *BatchOptions) (*BatchQueued, error) {
	if !templateID.MatchString(id) {
		return nil, errors.New("invalid template ID")
	}
	if len(records) < 1 || len(records) > 10000 {
		return nil, fmt.Errorf("pressjet: a batch holds 1 to 10,000 records, not %d", len(records))
	}
	if opts == nil {
		opts = &BatchOptions{}
	}
	if opts.Output != "" && opts.Output != "files" && opts.Output != "merged" {
		return nil, errors.New(`pressjet: Output is "files" or "merged"`)
	}
	key := opts.IdempotencyKey
	if key == "" {
		key = newRequestID()
	}
	body := map[string]any{"records": records, "idempotencyKey": key}
	if opts.Output != "" {
		body["output"] = opts.Output
	}
	if opts.Webhook {
		body["webhook"] = true
	}
	// The key is also sent as a header, so a retry after a lost answer is known to be safe.
	headers := http.Header{}
	if previous, ok := ctx.Value(headersKey{}).(http.Header); ok {
		headers = previous.Clone()
	}
	if headers.Get("Idempotency-Key") == "" {
		headers.Set("Idempotency-Key", key)
	}
	ctx = context.WithValue(ctx, headersKey{}, headers)
	var queued BatchQueued
	if err := b.client.sendJSON(ctx, http.MethodPost, "/v1/templates/"+id+"/batch", body, &queued); err != nil {
		return nil, err
	}
	return &queued, nil
}

// Get returns a batch of the key's project; another project's answers [CodeNotFound].
func (b *Batches) Get(ctx context.Context, id string) (*Batch, error) {
	if !batchID.MatchString(id) {
		return nil, errors.New("pressjet: invalid batch ID")
	}
	var batch Batch
	if err := b.client.sendJSON(ctx, http.MethodGet, "/v1/batches/"+id, nil, &batch); err != nil {
		return nil, err
	}
	return &batch, nil
}
