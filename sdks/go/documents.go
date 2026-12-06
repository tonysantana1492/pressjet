package pressjet

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"regexp"
	"strconv"
)

// StoredDocument is a saved document: a render the server keeps for the key's project.
type StoredDocument struct {
	// ID is "doc_" and 32 hexadecimal digits.
	ID string `json:"id"`
	// Bytes is the PDF's length.
	Bytes int64 `json:"bytes"`
	// SHA256 is the PDF's SHA-256 in lowercase hexadecimal.
	SHA256 string `json:"sha256"`
	Pages  int    `json:"pages"`
	// URL is the PDF's path on the server, /v1/documents/{id}/pdf.
	URL string `json:"url"`
	// CreatedAt is RFC 3339 in UTC.
	CreatedAt string `json:"createdAt"`
	// ExpiresAt is when the server removes the document (RFC 3339, UTC), or nil when it is kept
	// until deleted.
	ExpiresAt *string `json:"expiresAt"`
	// Metadata holds the labels the document was stored with.
	Metadata map[string]string `json:"metadata"`
}

// DocumentList is one page of [Documents.List].
type DocumentList struct {
	Documents []StoredDocument `json:"documents"`
	// Next is the After of the following page, or nil on the last one.
	Next *string `json:"next"`
}

// ListDocumentsOptions pages through [Documents.List]. The zero value is the first page of 20.
type ListDocumentsOptions struct {
	// After is the Next of the previous page.
	After string
	// Limit is 1 to 100; zero means the server's 20.
	Limit int
}

// Documents is the group of saved-document calls, from [Client.Documents]. They need a secret
// key, and a server with the durable jobs database; otherwise the server answers
// [CodeStorageUnavailable].
type Documents struct {
	client *Client
}

// Documents returns the saved-document calls (/v1/documents and "store": true on renders).
func (c *Client) Documents() *Documents { return &Documents{client: c} }

var documentID = regexp.MustCompile(`^doc_[0-9a-f]{32}$`)

func checkDocumentID(id string) error {
	if !documentID.MatchString(id) {
		return errors.New("pressjet: invalid document ID")
	}
	return nil
}

// stored adds "store": true and the metadata to a render body.
func stored(body map[string]any, metadata map[string]string) map[string]any {
	body["store"] = true
	if metadata != nil {
		body["metadata"] = metadata
	}
	return body
}

func (d *Documents) store(ctx context.Context, path string, body any) (*StoredDocument, error) {
	// One key for the call, kept across its retries, so a retry gets the same document. A key
	// already in the context's headers is used instead.
	headers := http.Header{}
	if previous, ok := ctx.Value(headersKey{}).(http.Header); ok {
		headers = previous.Clone()
	}
	if headers.Get("Idempotency-Key") == "" {
		headers.Set("Idempotency-Key", newRequestID())
	}
	ctx = context.WithValue(ctx, headersKey{}, headers)
	var document StoredDocument
	if err := d.client.sendJSON(ctx, http.MethodPost, path, body, &document); err != nil {
		return nil, err
	}
	return &document, nil
}

// Generate renders a document and keeps the PDF. metadata may be nil; it holds at most 16
// labels, keys of 1 to 64 characters and values of at most 256.
func (d *Documents) Generate(ctx context.Context, doc *Node, metadata map[string]string, opts ...CallOption) (*StoredDocument, error) {
	return d.store(ctx, "/v1/generate", stored(documentBody(doc, opts), metadata))
}

// HTML prints HTML and keeps the PDF. opts and metadata may be nil.
func (d *Documents) HTML(ctx context.Context, html string, opts *HTMLOptions, metadata map[string]string) (*StoredDocument, error) {
	body := struct {
		*HTMLOptions
		Version  int               `json:"version"`
		HTML     string            `json:"html"`
		Store    bool              `json:"store"`
		Metadata map[string]string `json:"metadata,omitempty"`
	}{opts, protocolVersion, html, true, metadata}
	return d.store(ctx, "/v1/html", body)
}

// RenderTemplate renders a server template with data and keeps the PDF. metadata may be nil.
func (d *Documents) RenderTemplate(ctx context.Context, id string, data map[string]any, metadata map[string]string) (*StoredDocument, error) {
	if !templateID.MatchString(id) {
		return nil, errors.New("invalid template ID")
	}
	if data == nil {
		data = map[string]any{}
	}
	body := stored(map[string]any{"version": protocolVersion, "data": data}, metadata)
	return d.store(ctx, "/v1/templates/"+id+"/render", body)
}

// Get returns a document of the key's project; another project's answers [CodeNotFound].
func (d *Documents) Get(ctx context.Context, id string) (*StoredDocument, error) {
	if err := checkDocumentID(id); err != nil {
		return nil, err
	}
	var document StoredDocument
	if err := d.client.sendJSON(ctx, http.MethodGet, "/v1/documents/"+id, nil, &document); err != nil {
		return nil, err
	}
	return &document, nil
}

// PDF returns the document's PDF. A server that keeps PDFs in a bucket may answer with a redirect
// to a presigned URL; it is followed without the API key or the client's headers.
func (d *Documents) PDF(ctx context.Context, id string) ([]byte, error) {
	if err := checkDocumentID(id); err != nil {
		return nil, err
	}
	asking := context.WithValue(ctx, redirectsKey{}, true)
	pdf, err := d.client.send(asking, http.MethodGet, "/v1/documents/"+id+"/pdf", nil)
	var moved *redirected
	if !errors.As(err, &moved) {
		return pdf, err
	}
	target, err := url.Parse(moved.location)
	if err != nil || !target.IsAbs() || (target.Scheme != "https" && target.Scheme != "http") {
		return nil, errors.New("pressjet: the server redirected the PDF to no http or https URL")
	}
	following := context.WithValue(ctx, presignedKey{}, true)
	return d.client.send(following, http.MethodGet, target.String(), nil)
}

// Delete removes the document and its PDF.
func (d *Documents) Delete(ctx context.Context, id string) error {
	if err := checkDocumentID(id); err != nil {
		return err
	}
	_, err := d.client.send(ctx, http.MethodDelete, "/v1/documents/"+id, nil)
	return err
}

// List returns one page of the project's documents, ordered by id. opts may be nil.
func (d *Documents) List(ctx context.Context, opts *ListDocumentsOptions) (*DocumentList, error) {
	query := url.Values{}
	if opts != nil && opts.After != "" {
		if err := checkDocumentID(opts.After); err != nil {
			return nil, err
		}
		query.Set("after", opts.After)
	}
	if opts != nil && opts.Limit != 0 {
		if opts.Limit < 1 || opts.Limit > 100 {
			return nil, fmt.Errorf("pressjet: Limit is 1 to 100, not %d", opts.Limit)
		}
		query.Set("limit", strconv.Itoa(opts.Limit))
	}
	path := "/v1/documents"
	if len(query) > 0 {
		path += "?" + query.Encode()
	}
	var list DocumentList
	if err := d.client.sendJSON(ctx, http.MethodGet, path, nil, &list); err != nil {
		return nil, err
	}
	return &list, nil
}
