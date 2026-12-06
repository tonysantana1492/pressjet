package pressjet

import (
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"strconv"
	"time"
)

// ErrorCode is the stable code of a refusal. Answers that are not problem documents get the
// code "http_<status>".
type ErrorCode string

// Every code in spec/openapi.yaml.
const (
	CodeUnauthorized         ErrorCode = "unauthorized"
	CodeForbidden            ErrorCode = "forbidden"
	CodeOriginNotAllowed     ErrorCode = "origin_not_allowed"
	CodeTicketExpired        ErrorCode = "ticket_expired"
	CodeTicketMismatch       ErrorCode = "ticket_mismatch"
	CodeTicketUsed           ErrorCode = "ticket_used"
	CodeTicketsNotConfigured ErrorCode = "tickets_not_configured"
	CodeNotFound             ErrorCode = "not_found"
	CodeMethodNotAllowed     ErrorCode = "method_not_allowed"
	CodeUnsupportedMediaType ErrorCode = "unsupported_media_type"
	CodePayloadTooLarge      ErrorCode = "payload_too_large"
	CodeRequestTimeout       ErrorCode = "request_timeout"
	CodeRateLimited          ErrorCode = "rate_limited"
	CodeQuotaExceeded        ErrorCode = "quota_exceeded"
	CodeServerBusy           ErrorCode = "server_busy"
	CodeStorageUnavailable   ErrorCode = "storage_unavailable"
	CodeShuttingDown         ErrorCode = "shutting_down"
	CodeHtmlNotConfigured    ErrorCode = "html_not_configured"
	CodeSigningNotConfigured ErrorCode = "signing_not_configured"
	CodeInvalidRequest       ErrorCode = "invalid_request"
	CodeInvalidDocument      ErrorCode = "invalid_document"
	CodeLimitExceeded        ErrorCode = "limit_exceeded"
	CodeRenderTimeout        ErrorCode = "render_timeout"
	CodeRenderFailed         ErrorCode = "render_failed"
	CodeInternalError        ErrorCode = "internal_error"
	CodePDFAlreadySigned     ErrorCode = "pdf_already_signed"
	CodePDFHasFormFields     ErrorCode = "pdf_has_form_fields"
)

// Codes of the signing routes (/v1/signing/*); `detail` says more, and some carry extension members in [Error].Extensions.
const (
	CodeClockBehind                ErrorCode = "clock_behind"
	CodeConsentRequired            ErrorCode = "consent_required"
	CodeDecisionAlreadyRecorded    ErrorCode = "decision_already_recorded"
	CodeDeclineHasSignatureValues  ErrorCode = "decline_has_signature_values"
	CodeDistinctRecipientsRequired ErrorCode = "distinct_recipients_required"
	CodeEnvelopeClosed             ErrorCode = "envelope_closed"
	CodeEnvelopeExpired            ErrorCode = "envelope_expired"
	CodeEnvelopeSealInvalid        ErrorCode = "envelope_seal_invalid"
	CodeEnvelopeVersionUnsupported ErrorCode = "envelope_version_unsupported"
	CodeEventChainBroken           ErrorCode = "event_chain_broken"
	CodeExpiryInvalid              ErrorCode = "expiry_invalid"
	CodeIncompatibleTemplate       ErrorCode = "incompatible_template"
	CodeInvitationInvalid          ErrorCode = "invitation_invalid"
	CodeLayoutInvalid              ErrorCode = "layout_invalid"
	CodePreparedPDFTooLarge        ErrorCode = "prepared_pdf_too_large"
	CodePriorAcceptanceChanged     ErrorCode = "prior_acceptance_changed"
	CodeRecipientCountMismatch     ErrorCode = "recipient_count_mismatch"
	CodeRevisionHashMismatch       ErrorCode = "revision_hash_mismatch"
	CodeSignatureImageInvalid      ErrorCode = "signature_image_invalid"
	CodeSignatureImageMissing      ErrorCode = "signature_image_missing"
	CodeSignatureInitialsInvalid   ErrorCode = "signature_initials_invalid"
	CodeSignatureNameInvalid       ErrorCode = "signature_name_invalid"
	CodeSignerCountInvalid         ErrorCode = "signer_count_invalid"
	CodeSigningFailed              ErrorCode = "signing_failed"
	CodeSigningFieldInvalid        ErrorCode = "signing_field_invalid"
	CodeSigningKeysNotConfigured   ErrorCode = "signing_keys_not_configured"
	CodeTemplateChanged            ErrorCode = "template_changed"
	CodeVoidReasonInvalid          ErrorCode = "void_reason_invalid"
	CodeWaitingForPreviousSigner   ErrorCode = "waiting_for_previous_signer"
)

// HTTPCode is the code given to an answer with this status that is not a problem document.
func HTTPCode(status int) ErrorCode { return ErrorCode("http_" + strconv.Itoa(status)) }

// Error is a refusal from the server (an RFC 9457 problem document, or any other non-2xx
// answer). Get it with errors.As:
//
//	var problem *pressjet.Error
//	if errors.As(err, &problem) && problem.Code == pressjet.CodeInvalidDocument { ... }
type Error struct {
	// Status is the HTTP status.
	Status int
	// Code is stable and safe to branch on.
	Code ErrorCode
	// Title is a short human summary.
	Title string
	// Detail, for invalid requests and documents, says what is wrong and where (a JSON Pointer).
	Detail string
	// Type is the problem type URI, when the server sent one.
	Type string
	// RequestID identifies the request in the server's logs.
	RequestID string
	// RetryAfter is how long the server asked to wait, or 0.
	RetryAfter time.Duration
	// Extensions holds the problem document's other members as the server sent them, such as
	// "max", "expected", "maxBytes", "seq" or "diagnostics". Decode one with json.Unmarshal; it is
	// nil when there are none.
	Extensions map[string]json.RawMessage
}

// Error reads "<title>: <detail> (<code>, request <requestId>)".
func (e *Error) Error() string {
	message := e.Title
	if e.Detail != "" {
		message += ": " + e.Detail
	}
	return fmt.Sprintf("%s (%s, request %s)", message, e.Code, e.RequestID)
}

// Is reports whether target is an *Error with the same Code, so
// errors.Is(err, &pressjet.Error{Code: pressjet.CodeUnauthorized}) works.
func (e *Error) Is(target error) bool {
	other, ok := target.(*Error)
	return ok && other.Code != "" && other.Code == e.Code
}

// Retryable reports whether the status is one the client retries: 429, 502, 503 or 504.
func (e *Error) Retryable() bool { return retryableStatus(e.Status) }

func retryableStatus(status int) bool {
	switch status {
	case http.StatusTooManyRequests, http.StatusBadGateway, http.StatusServiceUnavailable,
		http.StatusGatewayTimeout:
		return true
	}
	return false
}

// ConnectionError is a failure to reach the server or read its answer. It wraps the cause.
type ConnectionError struct {
	Err error
}

func (e *ConnectionError) Error() string { return "pressjet: connection failed: " + e.Err.Error() }

// Unwrap returns the cause.
func (e *ConnectionError) Unwrap() error { return e.Err }

// TimeoutError means the client timeout or the context deadline passed. It wraps the cause, so
// errors.Is(err, context.DeadlineExceeded) is true.
type TimeoutError struct {
	Err error
}

func (e *TimeoutError) Error() string { return "pressjet: request timed out: " + e.Err.Error() }

// Unwrap returns the cause.
func (e *TimeoutError) Unwrap() error { return e.Err }

// ErrResponseTooLarge is wrapped by the error returned when an answer exceeds the client's
// maximum response size.
var ErrResponseTooLarge = errors.New("pressjet: response larger than the maximum response size")

// IsRetryable reports whether err is a refusal with status 429, 502, 503 or 504, or a
// connection failure: the cases the client already retries.
func IsRetryable(err error) bool {
	if problem, ok := errors.AsType[*Error](err); ok {
		return problem.Retryable()
	}
	var connection *ConnectionError
	return errors.As(err, &connection)
}
