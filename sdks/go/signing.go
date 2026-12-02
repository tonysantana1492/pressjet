package pressjet

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"time"
)

// Envelope is the state of one agreement. It is an opaque value: store the envelope of each
// [Transition] as your source of truth and pass the same value back. It holds the JSON exactly as
// the server sent it (members this SDK does not know, number spellings and all), so an envelope
// is never rebuilt; an edited one is refused with [CodeEnvelopeSealInvalid]. The accessors parse
// it on demand and return zero values for what is missing.
type Envelope json.RawMessage

// Revision is the PDF and the signing fields an envelope is opened on. It is opaque like
// [Envelope]: [Signing.PrepareTemplate] and [Signing.PreparePDF] return it, and
// [Signing.Open] takes it back unchanged.
type Revision json.RawMessage

// Event is one link of an envelope's hash chain. It is opaque like [Envelope]: store each one as
// received, and pass the stored events to [Signing.Verify].
type Event json.RawMessage

func marshalOpaque(raw []byte) ([]byte, error) {
	if len(raw) == 0 {
		return []byte("null"), nil
	}
	return raw, nil
}

func unmarshalOpaque(into *[]byte, data []byte) {
	*into = append((*into)[:0], data...)
}

// MarshalJSON passes the stored bytes through.
func (e Envelope) MarshalJSON() ([]byte, error) { return marshalOpaque(e) }

// UnmarshalJSON keeps the bytes as received.
func (e *Envelope) UnmarshalJSON(data []byte) error {
	raw := []byte(*e)
	unmarshalOpaque(&raw, data)
	*e = raw
	return nil
}

// MarshalJSON passes the stored bytes through.
func (r Revision) MarshalJSON() ([]byte, error) { return marshalOpaque(r) }

// UnmarshalJSON keeps the bytes as received.
func (r *Revision) UnmarshalJSON(data []byte) error {
	raw := []byte(*r)
	unmarshalOpaque(&raw, data)
	*r = raw
	return nil
}

// MarshalJSON passes the stored bytes through.
func (e Event) MarshalJSON() ([]byte, error) { return marshalOpaque(e) }

// UnmarshalJSON keeps the bytes as received.
func (e *Event) UnmarshalJSON(data []byte) error {
	raw := []byte(*e)
	unmarshalOpaque(&raw, data)
	*e = raw
	return nil
}

// JSON returns the exact bytes to store.
func (e Envelope) JSON() []byte { return []byte(e) }

// JSON returns the exact bytes to store.
func (r Revision) JSON() []byte { return []byte(r) }

// JSON returns the exact bytes to store.
func (e Event) JSON() []byte { return []byte(e) }

// String returns the JSON text.
func (e Envelope) String() string { return string(e) }

// String returns the JSON text.
func (r Revision) String() string { return string(r) }

// String returns the JSON text.
func (e Event) String() string { return string(e) }

// ID is the envelope's id, or "".
func (e Envelope) ID() string { return member[string](e, "envelopeId") }

// Version counts the events; it is the optimistic-concurrency check of your own store. 0 when
// the envelope has none.
func (e Envelope) Version() int { return member[int](e, "version") }

// Status is "open", "declined", "revoked", "finalizing", "available" or "voided", or "".
func (e Envelope) Status() string { return member[string](e, "status") }

// Revision returns the revision the envelope was opened on.
func (e Envelope) Revision() Revision { return member[Revision](e, "revision") }

// ID is the revision's id, or "".
func (r Revision) ID() string { return member[string](r, "id") }

// Source is "template" or "pdf", or "".
func (r Revision) Source() string { return member[string](r, "source") }

// PDFSHA256 is the hex SHA-256 of the revision's PDF, or "".
func (r Revision) PDFSHA256() string { return member[string](r, "pdfSha256") }

// Seq is the event's place in the chain, from 1, or 0.
func (e Event) Seq() int { return member[int](e, "seq") }

// Type is "opened", "accepted", "declined", "revoked", "sealed" or "voided", or "".
func (e Event) Type() string { return member[string](e, "type") }

// member reads one top-level member of an opaque value, and the zero value when it cannot.
func member[T any](raw []byte, key string) T {
	var zero T
	if len(raw) == 0 {
		return zero
	}
	var members map[string]json.RawMessage
	if json.Unmarshal(raw, &members) != nil {
		return zero
	}
	var value T
	if json.Unmarshal(members[key], &value) != nil {
		return zero
	}
	return value
}

// SigningField says where a signer's mark goes on a page, in points from the top-left, as
// revisions and views return it. [Signing.PreparePDF] takes a [FieldInput] instead.
type SigningField struct {
	AnchorID string `json:"anchorId,omitempty"`
	// Role is "cliente", "empresa" or "signer-N" (1 to 32).
	Role string `json:"role"`
	// Mark is "signature" or "initials".
	Mark   string  `json:"mark,omitempty"`
	Page   int     `json:"page"`
	X      float64 `json:"x"`
	Y      float64 `json:"y"`
	Width  float64 `json:"width"`
	Height float64 `json:"height"`
}

// FieldInput is a signing field as [Signing.PreparePDF] sends it: where a signer's mark goes on a
// page, in points from the top-left. The server assigns each field's anchor id.
type FieldInput struct {
	// Role is "cliente", "empresa" or "signer-N" (1 to 32).
	Role string `json:"role"`
	// Mark is "signature" or "initials"; it is required and always sent.
	Mark   string  `json:"mark"`
	Page   int     `json:"page"`
	X      float64 `json:"x"`
	Y      float64 `json:"y"`
	Width  float64 `json:"width"`
	Height float64 `json:"height"`
}

// Effect is something you perform once, identified by EffectID: send an invitation, call
// [Signing.Seal], or tell a signer it is complete. A Token is a secret.
type Effect struct {
	EffectID string `json:"effectId"`
	// Kind is "invite" (send the signer the link), "seal" (call Seal) or "notifyCompletion".
	Kind          string `json:"kind"`
	ParticipantID string `json:"participantId,omitempty"`
	Role          string `json:"role,omitempty"`
	Email         string `json:"email,omitempty"`
	Token         string `json:"token,omitempty"`
}

// Transition is what one operation changed: store Envelope and Events in one transaction, then
// perform Effects.
type Transition struct {
	Envelope Envelope `json:"envelope"`
	Events   []Event  `json:"events"`
	Effects  []Effect `json:"effects"`
}

// Receipt is the record of one signer's decision.
type Receipt struct {
	ReceiptID            string `json:"receiptId"`
	EnvelopeID           string `json:"envelopeId"`
	RevisionID           string `json:"revisionId"`
	ParticipantID        string `json:"participantId"`
	Role                 string `json:"role"`
	Action               string `json:"action"`
	Name                 string `json:"name"`
	Email                string `json:"email"`
	PDFSHA256            string `json:"pdfSha256"`
	AcceptedAt           string `json:"acceptedAt"`
	AccessMethod         string `json:"accessMethod"`
	Consent              string `json:"consent"`
	ConsentVersion       string `json:"consentVersion"`
	IPAddress            string `json:"ipAddress"`
	IPAddressSource      string `json:"ipAddressSource"`
	UserAgent            string `json:"userAgent"`
	PriorAcceptanceID    string `json:"priorAcceptanceId"`
	Initials             string `json:"initials"`
	SignatureImageSHA256 string `json:"signatureImageSha256"`
	InitialsImageSHA256  string `json:"initialsImageSha256"`
}

// ViewPage is the size of a page of the revision, in points.
type ViewPage struct {
	Width  float64 `json:"width"`
	Height float64 `json:"height"`
}

// PriorAcceptance is the earlier signer's acceptance, to send back as
// [Decision].PriorAcceptanceID.
type PriorAcceptance struct {
	ReceiptID string  `json:"receiptId"`
	Name      *string `json:"name"`
	Role      string  `json:"role"`
}

// SignerView is what the holder of an invitation token sees of an envelope.
type SignerView struct {
	// Status is "open", "declined", "revoked", "finalizing", "available", "voided" or "expired".
	Status     string         `json:"status"`
	RevisionID string         `json:"revisionId"`
	PDFSHA256  string         `json:"pdfSha256"`
	Fields     []SigningField `json:"fields"`
	Pages      []ViewPage     `json:"pages"`
	// Role is the role this invitation signs for.
	Role string `json:"role"`
	// Decision is the signer's receipt when they already decided, else nil.
	Decision        *Receipt         `json:"decision"`
	PriorAcceptance *PriorAcceptance `json:"priorAcceptance"`
	ConsentVersion  string           `json:"consentVersion"`
	// Consent is the text to show next to the checkbox.
	Consent string `json:"consent"`
}

// Decision is a signer's decision as [Signing.Decide] sends it. Take RevisionID, PDFSHA256 and
// ConsentVersion from the [SignerView].
type Decision struct {
	// Action is "accept" or "decline".
	Action string `json:"action"`
	// Name is the typed name; required to accept.
	Name       string `json:"name,omitempty"`
	Initials   string `json:"initials,omitempty"`
	RevisionID string `json:"revisionId"`
	PDFSHA256  string `json:"pdfSha256"`
	// PriorAcceptanceID is the view's PriorAcceptance.ReceiptID for the second signer on; nil is
	// sent as null.
	PriorAcceptanceID *string `json:"priorAcceptanceId"`
	ConsentVersion    string  `json:"consentVersion,omitempty"`
	// Consent is true to accept.
	Consent bool `json:"consent"`
}

// ClientFacts is what you know of the signer's connection, recorded in the receipt.
type ClientFacts struct {
	IPAddress string `json:"ipAddress,omitempty"`
	UserAgent string `json:"userAgent,omitempty"`
}

// PreparedTemplate is the answer of [Signing.PrepareTemplate]. Keep PDF: every later step and the
// seal need the same bytes.
type PreparedTemplate struct {
	Revision Revision `json:"revision"`
	PDF      []byte   `json:"pdf"`
}

// Decided is the answer of [Signing.Decide]. Transition is nil when the same decision was
// already recorded; there is then nothing to store.
type Decided struct {
	Receipt    Receipt     `json:"receipt"`
	Transition *Transition `json:"transition"`
}

// Sealed is the answer of [Signing.Seal].
type Sealed struct {
	Transition Transition `json:"transition"`
	// PDF is the sealed PDF; Evidence is the evidence file.
	PDF      []byte `json:"pdf"`
	Evidence []byte `json:"evidence"`
}

// Signing is the group of stateless signing calls, reached as [Client.Signing]. You keep the
// envelope and its events in your own storage and pass the envelope back with each call; refusals
// are [*Error]. The routes are stateless, so the client's retries apply.
type Signing struct {
	client *Client
}

// PrepareTemplateRequest is the input of [Signing.PrepareTemplate].
type PrepareTemplateRequest struct {
	// TemplateID is a template of the server's registry.
	TemplateID string
	Data       map[string]any
	// TemplateSHA256, when set, refuses with [CodeTemplateChanged] unless the registry template
	// has this digest.
	TemplateSHA256 string
}

// OpenRequest is the input of [Signing.Open].
type OpenRequest struct {
	Revision Revision
	// Recipients holds one email address per signing slot, in signing order.
	Recipients []string
	// ExpiresAt is when the invitations lapse; zero means the server's default. It is sent in UTC
	// truncated to the millisecond, since the server refuses a finer fraction.
	ExpiresAt time.Time
}

// DecideRequest is the input of [Signing.Decide].
type DecideRequest struct {
	Envelope Envelope
	// Token is the invitation token from the "invite" effect.
	Token    string
	Decision Decision
	Client   *ClientFacts
	// SignatureImage and InitialsImage are the drawn marks as PNG bytes; nil sends none.
	SignatureImage []byte
	InitialsImage  []byte
}

// call posts a body without a "version" member and returns the answer's members.
func (s *Signing) call(ctx context.Context, path string, body map[string]any) (map[string]json.RawMessage, error) {
	var payload bytes.Buffer
	encoder := json.NewEncoder(&payload)
	encoder.SetEscapeHTML(false) // keep the opaque values byte for byte
	if err := encoder.Encode(body); err != nil {
		return nil, fmt.Errorf("pressjet: cannot encode request: %w", err)
	}
	data, err := s.client.sendBytes(ctx, http.MethodPost, path, bytes.TrimSuffix(payload.Bytes(), []byte("\n")), "")
	if err != nil {
		return nil, err
	}
	var members map[string]json.RawMessage
	if err := json.Unmarshal(data, &members); err != nil || members == nil {
		return nil, fmt.Errorf("pressjet: unexpected answer from %s: not a JSON object", path)
	}
	return members, nil
}

func unexpected(path, reason string) error {
	return fmt.Errorf("pressjet: unexpected answer from %s: %s", path, reason)
}

func require(path string, members map[string]json.RawMessage, key string) (json.RawMessage, error) {
	raw, ok := members[key]
	if !ok || bytes.Equal(bytes.TrimSpace(raw), []byte("null")) {
		return nil, unexpected(path, `no "`+key+`"`)
	}
	return raw, nil
}

func requireInto(path string, members map[string]json.RawMessage, key string, into any) error {
	raw, err := require(path, members, key)
	if err != nil {
		return err
	}
	if err := json.Unmarshal(raw, into); err != nil {
		return unexpected(path, `"`+key+`" is not what was expected: `+err.Error())
	}
	return nil
}

func requireBytes(path string, members map[string]json.RawMessage, key string) ([]byte, error) {
	var text string
	if err := requireInto(path, members, key, &text); err != nil {
		return nil, err
	}
	decoded, err := decodeBase64(text)
	if err != nil {
		return nil, unexpected(path, `"`+key+`" is not base64`)
	}
	return decoded, nil
}

func transitionOf(path string, members map[string]json.RawMessage) (*Transition, error) {
	var transition Transition
	if err := requireInto(path, members, "envelope", &transition.Envelope); err != nil {
		return nil, err
	}
	if err := requireInto(path, members, "events", &transition.Events); err != nil {
		return nil, err
	}
	if err := requireInto(path, members, "effects", &transition.Effects); err != nil {
		return nil, err
	}
	return &transition, nil
}

func (s *Signing) transition(ctx context.Context, path string, body map[string]any) (*Transition, error) {
	answer, err := s.call(ctx, path, body)
	if err != nil {
		return nil, err
	}
	return transitionOf(path, answer)
}

// PrepareTemplate renders a template of the server's registry and fixes the revision
// (POST /v1/signing/prepare). Keep the PDF.
func (s *Signing) PrepareTemplate(ctx context.Context, request PrepareTemplateRequest) (*PreparedTemplate, error) {
	const path = "/v1/signing/prepare"
	data := request.Data
	if data == nil {
		data = map[string]any{}
	}
	body := map[string]any{"templateId": request.TemplateID, "data": data}
	if request.TemplateSHA256 != "" {
		body["templateSha256"] = request.TemplateSHA256
	}
	answer, err := s.call(ctx, path, body)
	if err != nil {
		return nil, err
	}
	var prepared PreparedTemplate
	if err := requireInto(path, answer, "revision", &prepared.Revision); err != nil {
		return nil, err
	}
	if prepared.PDF, err = requireBytes(path, answer, "pdf"); err != nil {
		return nil, err
	}
	return &prepared, nil
}

// PreparePDF prepares your own PDF with the signing fields (1 to 256) and returns the revision.
func (s *Signing) PreparePDF(ctx context.Context, pdf []byte, fields []FieldInput) (Revision, error) {
	const path = "/v1/signing/prepare"
	if fields == nil {
		fields = []FieldInput{}
	}
	answer, err := s.call(ctx, path, map[string]any{"pdf": encodeSource(pdf), "fields": fields})
	if err != nil {
		return nil, err
	}
	var revision Revision
	if err := requireInto(path, answer, "revision", &revision); err != nil {
		return nil, err
	}
	return revision, nil
}

// Open opens an envelope for the recipients (POST /v1/signing/open).
func (s *Signing) Open(ctx context.Context, request OpenRequest) (*Transition, error) {
	recipients := request.Recipients
	if recipients == nil {
		recipients = []string{}
	}
	body := map[string]any{"revision": request.Revision, "recipients": recipients}
	if !request.ExpiresAt.IsZero() {
		body["expiresAt"] = request.ExpiresAt.UTC().Truncate(time.Millisecond).Format(time.RFC3339Nano)
	}
	return s.transition(ctx, "/v1/signing/open", body)
}

// View returns what the holder of an invitation token sees (POST /v1/signing/view).
func (s *Signing) View(ctx context.Context, envelope Envelope, token string) (*SignerView, error) {
	const path = "/v1/signing/view"
	data, err := s.rawCall(ctx, path, map[string]any{"envelope": envelope, "token": token})
	if err != nil {
		return nil, err
	}
	var view SignerView
	if err := json.Unmarshal(data, &view); err != nil {
		return nil, unexpected(path, err.Error())
	}
	return &view, nil
}

func (s *Signing) rawCall(ctx context.Context, path string, body map[string]any) ([]byte, error) {
	answer, err := s.call(ctx, path, body)
	if err != nil {
		return nil, err
	}
	return json.Marshal(answer)
}

// Decide records a signer's decision (POST /v1/signing/decide). Transition of the answer is nil
// only when the server answered an explicit null: the same decision was already recorded.
func (s *Signing) Decide(ctx context.Context, request DecideRequest) (*Decided, error) {
	const path = "/v1/signing/decide"
	body := map[string]any{"envelope": request.Envelope, "token": request.Token, "decision": request.Decision}
	if request.Client != nil {
		body["client"] = request.Client
	}
	if request.SignatureImage != nil {
		body["signatureImage"] = encodeSource(request.SignatureImage)
	}
	if request.InitialsImage != nil {
		body["initialsImage"] = encodeSource(request.InitialsImage)
	}
	answer, err := s.call(ctx, path, body)
	if err != nil {
		return nil, err
	}
	var decided Decided
	if err := requireInto(path, answer, "receipt", &decided.Receipt); err != nil {
		return nil, err
	}
	raw, present := answer["transition"]
	if !present {
		return nil, unexpected(path, `no "transition"`)
	}
	if bytes.Equal(bytes.TrimSpace(raw), []byte("null")) {
		return &decided, nil
	}
	var members map[string]json.RawMessage
	if err := json.Unmarshal(raw, &members); err != nil || members == nil {
		return nil, unexpected(path, `"transition" is not an object`)
	}
	if decided.Transition, err = transitionOf(path, members); err != nil {
		return nil, err
	}
	return &decided, nil
}

// Revoke withdraws the invitations (POST /v1/signing/revoke).
func (s *Signing) Revoke(ctx context.Context, envelope Envelope) (*Transition, error) {
	return s.transition(ctx, "/v1/signing/revoke", map[string]any{"envelope": envelope})
}

// Seal seals the signed PDF and builds the evidence file (POST /v1/signing/seal). pdf is the exact
// bytes of the revision; images are the signers' drawn images, when they drew any.
func (s *Signing) Seal(ctx context.Context, envelope Envelope, pdf []byte, images ...[]byte) (*Sealed, error) {
	const path = "/v1/signing/seal"
	body := map[string]any{"envelope": envelope, "pdf": encodeSource(pdf)}
	if len(images) > 0 {
		body["images"] = encodeAll(images)
	}
	answer, err := s.call(ctx, path, body)
	if err != nil {
		return nil, err
	}
	var sealed Sealed
	var members map[string]json.RawMessage
	if err := requireInto(path, answer, "transition", &members); err != nil {
		return nil, err
	}
	transition, err := transitionOf(path, members)
	if err != nil {
		return nil, err
	}
	sealed.Transition = *transition
	if sealed.PDF, err = requireBytes(path, answer, "pdf"); err != nil {
		return nil, err
	}
	if sealed.Evidence, err = requireBytes(path, answer, "evidence"); err != nil {
		return nil, err
	}
	return &sealed, nil
}

// Void voids the envelope (POST /v1/signing/void).
func (s *Signing) Void(ctx context.Context, envelope Envelope, reason string) (*Transition, error) {
	return s.transition(ctx, "/v1/signing/void", map[string]any{"envelope": envelope, "reason": reason})
}

// VoidCopy returns the PDF marked as void (POST /v1/signing/void-copy). label is the text across
// every page; empty means the server's default.
func (s *Signing) VoidCopy(ctx context.Context, envelope Envelope, pdf []byte, label string) ([]byte, error) {
	const path = "/v1/signing/void-copy"
	body := map[string]any{"envelope": envelope, "pdf": encodeSource(pdf)}
	if label != "" {
		body["label"] = label
	}
	answer, err := s.call(ctx, path, body)
	if err != nil {
		return nil, err
	}
	return requireBytes(path, answer, "pdf")
}

// Effects returns the effects the envelope still calls for (POST /v1/signing/effects).
func (s *Signing) Effects(ctx context.Context, envelope Envelope) ([]Effect, error) {
	const path = "/v1/signing/effects"
	answer, err := s.call(ctx, path, map[string]any{"envelope": envelope})
	if err != nil {
		return nil, err
	}
	var effects []Effect
	if err := requireInto(path, answer, "effects", &effects); err != nil {
		return nil, err
	}
	return effects, nil
}

// Verify checks the envelope's seal and the hash chain of its stored events. events is always
// sent, nil as []: an empty list is refused with [CodeEventChainBroken] for an envelope that has
// any event. To check the seal alone, call [Signing.VerifySeal]. A refusal is the returned error;
// success returns nil.
func (s *Signing) Verify(ctx context.Context, envelope Envelope, events []Event) error {
	if events == nil {
		events = []Event{}
	}
	_, err := s.call(ctx, "/v1/signing/verify", map[string]any{"envelope": envelope, "events": events})
	return err
}

// VerifySeal checks only the envelope's seal: it sends no events. A refusal is the returned error;
// success returns nil.
func (s *Signing) VerifySeal(ctx context.Context, envelope Envelope) error {
	_, err := s.call(ctx, "/v1/signing/verify", map[string]any{"envelope": envelope})
	return err
}
