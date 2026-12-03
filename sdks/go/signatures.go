package pressjet

import (
	"context"
	"errors"
	"net/http"
	"time"
)

// SignatureLevel is a PAdES baseline level (ETSI EN 319 142-1).
type SignatureLevel string

const (
	LevelBB   SignatureLevel = "B-B"
	LevelBT   SignatureLevel = "B-T"
	LevelBLT  SignatureLevel = "B-LT"
	LevelBLTA SignatureLevel = "B-LTA"
)

// VisibleSignature is where a signature is shown. Lines default to the signer's name and the
// time.
type VisibleSignature struct {
	// Page counts from 1.
	Page int `json:"page"`
	// Rect is [left, bottom, right, top] in points, in the page's default user space.
	Rect  [4]float64 `json:"rect"`
	Lines []string   `json:"lines,omitempty"`
}

// FieldLock names the form fields a signature locks once applied: Action is "all", "include"
// or "exclude".
type FieldLock struct {
	Action string   `json:"action"`
	Fields []string `json:"fields,omitempty"`
}

// ValidationOptions are the options of [Client.ValidateSignatures].
type ValidationOptions struct {
	// TrustAnchors are PEM certificates; the server's configured anchors when empty.
	TrustAnchors []string `json:"trustAnchors,omitempty"`
	// ValidationTime validates as of that time instead of now.
	ValidationTime *time.Time `json:"-"`
	// Revocation is "require" (default), "bestEffort" or "off".
	Revocation string `json:"revocation,omitempty"`
}

// SignatureCheck is one signature or document time-stamp of a [SignatureValidationReport].
type SignatureCheck struct {
	Field string `json:"field"`
	// Kind is "signature" or "documentTimestamp".
	Kind string `json:"kind"`
	// Indication is "PASSED", "FAILED" or "INDETERMINATE" (ETSI EN 319 102-1).
	Indication string `json:"indication"`
	// Level is the PAdES level reached, or empty.
	Level  SignatureLevel `json:"level"`
	Signer *struct {
		Subject string `json:"subject"`
		Issuer  string `json:"issuer"`
		Serial  string `json:"serial"`
	} `json:"signer"`
	Algorithm           string `json:"algorithm"`
	ProofOfExistence    string `json:"proofOfExistence"`
	CoversWholeDocument bool   `json:"coversWholeDocument"`
	Modifications       struct {
		// Level is none, validationData, signatures, formFilling, annotations or other.
		Level   string   `json:"level"`
		Details []string `json:"details"`
	} `json:"modifications"`
	CertificatePath []string `json:"certificatePath"`
	Errors          []string `json:"errors"`
	Warnings        []string `json:"warnings"`
}

// SignatureValidationReport is the answer of [Client.ValidateSignatures]. Valid is true when
// every entry PASSED.
type SignatureValidationReport struct {
	Valid          bool             `json:"valid"`
	ValidationTime string           `json:"validationTime"`
	Signatures     []SignatureCheck `json:"signatures"`
}

// ValidateSignatures validates every signature and document time-stamp of a PDF, offline:
// revocation data comes from the PDF itself, so sign at B-LT or B-LTA to validate without the
// network.
func (c *Client) ValidateSignatures(ctx context.Context, pdf []byte, opts *ValidationOptions) (*SignatureValidationReport, error) {
	if opts == nil {
		opts = &ValidationOptions{}
	}
	body := map[string]any{"version": protocolVersion, "pdf": encodeSource(pdf)}
	if len(opts.TrustAnchors) > 0 {
		body["trustAnchors"] = opts.TrustAnchors
	}
	if opts.ValidationTime != nil {
		body["validationTime"] = opts.ValidationTime.UTC().Format(time.RFC3339)
	}
	if opts.Revocation != "" {
		body["revocation"] = opts.Revocation
	}
	var answer struct {
		SignatureValidationReport
		Valid      *bool            `json:"valid"`
		Signatures []SignatureCheck `json:"signatures"`
	}
	if err := c.sendJSON(ctx, http.MethodPost, "/v1/validate-signatures", body, &answer); err != nil {
		return nil, err
	}
	if answer.Valid == nil || answer.Signatures == nil {
		return nil, errors.New("pressjet: the answer of /v1/validate-signatures is not a validation report")
	}
	report := answer.SignatureValidationReport
	report.Valid = *answer.Valid
	report.Signatures = answer.Signatures
	return &report, nil
}

// EncryptOptions are the passwords and permissions of [Client.Encrypt].
type EncryptOptions struct {
	// OwnerPassword opens the PDF with full rights; it must differ from UserPassword.
	OwnerPassword string `json:"ownerPassword"`
	// UserPassword opens it with Permissions; empty opens it without a password.
	UserPassword string `json:"userPassword,omitempty"`
	// Permissions are any of print, printHighQuality, modify, copy, annotate, fillForms,
	// accessibility and assemble; none when empty.
	Permissions []string `json:"permissions,omitempty"`
	// EncryptMetadata defaults to true.
	EncryptMetadata *bool `json:"encryptMetadata,omitempty"`
}

// Encrypt protects an unsigned PDF with AES-256 passwords. Signed PDFs are refused.
func (c *Client) Encrypt(ctx context.Context, pdf []byte, encryption EncryptOptions) ([]byte, error) {
	if encryption.OwnerPassword == "" {
		return nil, errors.New("pressjet: OwnerPassword is required")
	}
	return c.send(ctx, http.MethodPost, "/v1/encrypt", map[string]any{
		"version":    protocolVersion,
		"pdf":        encodeSource(pdf),
		"encryption": encryption,
	})
}
