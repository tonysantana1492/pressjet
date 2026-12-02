<?php

declare(strict_types=1);

namespace Pressjet\Exception;

use Pressjet\ErrorCode;
use Pressjet\Http\Response;

/**
 * The server answered with a refusal (an RFC 9457 problem document, or any non-2xx answer).
 *
 * The problem's `code` is {@see self::$errorCode}, because PHP reserves `$code` and `getCode()`
 * for an integer; `getCode()` returns the HTTP status.
 */
class ApiException extends PressjetException
{
    private const STANDARD_MEMBERS = ['type', 'title', 'status', 'code', 'detail', 'instance', 'requestId'];
    private const HTTP_DATE = 'D, d M Y H:i:s \G\M\T';

    /**
     * @param int $status The HTTP status.
     * @param string $errorCode The stable problem code ({@see ErrorCode}), or `http_<status>`
     *                          when the answer was not a problem document.
     * @param string $title A short summary of the problem.
     * @param string|null $detail What is wrong and, for invalid input, where (a JSON Pointer).
     * @param string|null $requestId The server's request id, for support and logs.
     * @param int|null $retryAfter Seconds the server asked to wait before retrying.
     * @param string|null $type The problem type URI.
     * @param array<string, mixed> $extensions The problem document's extension members, such as
     *                                         `max`, `expected`, `maxBytes`, `seq` and `diagnostics`.
     */
    public function __construct(
        public readonly int $status,
        public readonly string $errorCode,
        public readonly string $title,
        public readonly ?string $detail = null,
        public readonly ?string $requestId = null,
        public readonly ?int $retryAfter = null,
        public readonly ?string $type = null,
        private readonly array $extensions = [],
    ) {
        parent::__construct(self::describe($errorCode, $title, $detail, $requestId), $status);
    }

    /**
     * Builds the error for a non-2xx answer, reading its problem document when it has one.
     */
    public static function fromResponse(Response $response): self
    {
        $retryAfter = self::parseRetryAfter($response->header('retry-after'));
        $headerRequestId = $response->header('x-request-id');
        $problem = self::decodeProblem($response->body);

        if ($problem === null) {
            return new self(
                status: $response->status,
                errorCode: 'http_' . $response->status,
                title: 'HTTP ' . $response->status,
                requestId: $headerRequestId,
                retryAfter: $retryAfter,
            );
        }

        return new self(
            status: $response->status,
            errorCode: $problem['code'],
            title: $problem['title'],
            detail: $problem['detail'],
            requestId: $problem['requestId'] ?? $headerRequestId,
            retryAfter: $retryAfter,
            type: $problem['type'],
            extensions: $problem['extensions'],
        );
    }

    /**
     * The members of the problem document beyond the standard ones (`type`, `title`, `status`,
     * `code`, `detail`, `instance`, `requestId`), for example `max`, `expected`, `maxBytes`,
     * `seq` and `diagnostics`. Empty when there are none.
     *
     * @return array<string, mixed>
     */
    public function extensions(): array
    {
        return $this->extensions;
    }

    /**
     * Whether the problem carries the given code.
     */
    public function is(ErrorCode $code): bool
    {
        return $this->errorCode === $code->value;
    }

    /**
     * The code as an {@see ErrorCode}, or null for `http_<status>` and codes newer than this SDK.
     */
    public function errorCodeEnum(): ?ErrorCode
    {
        return ErrorCode::tryFrom($this->errorCode);
    }

    /**
     * Reads a `Retry-After` header: delay seconds or an HTTP date. Returns null when absent or
     * unreadable.
     */
    public static function parseRetryAfter(?string $value): ?int
    {
        if ($value === null) {
            return null;
        }

        $value = trim($value);

        if (preg_match('/^\d+$/', $value) === 1) {
            return (int) $value;
        }

        $date = \DateTimeImmutable::createFromFormat(self::HTTP_DATE, $value, new \DateTimeZone('UTC'));

        if ($date === false) {
            return null;
        }

        return max(0, $date->getTimestamp() - time());
    }

    private static function describe(
        string $errorCode,
        string $title,
        ?string $detail,
        ?string $requestId,
    ): string {
        $message = $detail === null || $detail === '' ? $title : $title . ': ' . $detail;
        $context = $requestId === null ? $errorCode : $errorCode . ', request ' . $requestId;

        return $message . ' (' . $context . ')';
    }

    /**
     * @return array{code: string, title: string, detail: ?string, requestId: ?string, type: ?string, extensions: array<string, mixed>}|null
     */
    private static function decodeProblem(string $body): ?array
    {
        if ($body === '') {
            return null;
        }

        try {
            $decoded = json_decode($body, true, 32, JSON_THROW_ON_ERROR);
        } catch (\JsonException) {
            return null;
        }

        if (!is_array($decoded)) {
            return null;
        }

        $code = $decoded['code'] ?? null;
        $title = $decoded['title'] ?? null;

        if (!is_string($code) || $code === '' || !is_string($title)) {
            return null;
        }

        $extensions = [];

        foreach (array_diff_key($decoded, array_flip(self::STANDARD_MEMBERS)) as $key => $value) {
            $extensions[(string) $key] = $value;
        }

        return [
            'code' => $code,
            'title' => $title,
            'detail' => self::optionalString($decoded['detail'] ?? null),
            'requestId' => self::optionalString($decoded['requestId'] ?? null),
            'type' => self::optionalString($decoded['type'] ?? null),
            'extensions' => $extensions,
        ];
    }

    private static function optionalString(mixed $value): ?string
    {
        return is_string($value) ? $value : null;
    }
}
