<?php

declare(strict_types=1);

namespace Pressjet;

/**
 * Every stable `code` a Pressjet problem document may carry (`spec/openapi.yaml`).
 *
 * Answers that are not problem documents use `http_<status>` codes, which have no case here;
 * compare {@see Exception\ApiException::$errorCode} as a string for those.
 */
enum ErrorCode: string
{
    case Unauthorized = 'unauthorized';
    case Forbidden = 'forbidden';
    case OriginNotAllowed = 'origin_not_allowed';
    case TicketExpired = 'ticket_expired';
    case TicketMismatch = 'ticket_mismatch';
    case TicketUsed = 'ticket_used';
    case TicketsNotConfigured = 'tickets_not_configured';
    case NotFound = 'not_found';
    case MethodNotAllowed = 'method_not_allowed';
    case UnsupportedMediaType = 'unsupported_media_type';
    case PayloadTooLarge = 'payload_too_large';
    case RequestTimeout = 'request_timeout';
    case RateLimited = 'rate_limited';
    case QuotaExceeded = 'quota_exceeded';
    case ServerBusy = 'server_busy';
    case StorageUnavailable = 'storage_unavailable';
    case ShuttingDown = 'shutting_down';
    case HtmlNotConfigured = 'html_not_configured';
    case SigningNotConfigured = 'signing_not_configured';
    case PdfAlreadySigned = 'pdf_already_signed';
    case PdfHasFormFields = 'pdf_has_form_fields';
    case InvalidRequest = 'invalid_request';
    case InvalidDocument = 'invalid_document';
    case LimitExceeded = 'limit_exceeded';
    case RenderTimeout = 'render_timeout';
    case RenderFailed = 'render_failed';
    case InternalError = 'internal_error';
    case ClockBehind = 'clock_behind';
    case ConsentRequired = 'consent_required';
    case DecisionAlreadyRecorded = 'decision_already_recorded';
    case DeclineHasSignatureValues = 'decline_has_signature_values';
    case DistinctRecipientsRequired = 'distinct_recipients_required';
    case EnvelopeClosed = 'envelope_closed';
    case EnvelopeExpired = 'envelope_expired';
    case EnvelopeSealInvalid = 'envelope_seal_invalid';
    case EnvelopeVersionUnsupported = 'envelope_version_unsupported';
    case EventChainBroken = 'event_chain_broken';
    case ExpiryInvalid = 'expiry_invalid';
    case IncompatibleTemplate = 'incompatible_template';
    case InvitationInvalid = 'invitation_invalid';
    case LayoutInvalid = 'layout_invalid';
    case PreparedPdfTooLarge = 'prepared_pdf_too_large';
    case PriorAcceptanceChanged = 'prior_acceptance_changed';
    case RecipientCountMismatch = 'recipient_count_mismatch';
    case RevisionHashMismatch = 'revision_hash_mismatch';
    case SignatureImageInvalid = 'signature_image_invalid';
    case SignatureImageMissing = 'signature_image_missing';
    case SignatureInitialsInvalid = 'signature_initials_invalid';
    case SignatureNameInvalid = 'signature_name_invalid';
    case SignerCountInvalid = 'signer_count_invalid';
    case SigningFailed = 'signing_failed';
    case SigningFieldInvalid = 'signing_field_invalid';
    case SigningKeysNotConfigured = 'signing_keys_not_configured';
    case TemplateChanged = 'template_changed';
    case VoidReasonInvalid = 'void_reason_invalid';
    case WaitingForPreviousSigner = 'waiting_for_previous_signer';
}
