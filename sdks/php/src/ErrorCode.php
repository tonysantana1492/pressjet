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
    case NotFound = 'not_found';
    case MethodNotAllowed = 'method_not_allowed';
    case UnsupportedMediaType = 'unsupported_media_type';
    case PayloadTooLarge = 'payload_too_large';
    case RequestTimeout = 'request_timeout';
    case RateLimited = 'rate_limited';
    case ServerBusy = 'server_busy';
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
}
