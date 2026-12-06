<?php

declare(strict_types=1);

namespace Pressjet;

use Pressjet\Exception\PressjetException;
use Pressjet\Exception\UnexpectedResponseException;

/**
 * Saved documents, reached as {@see Client::documents()}: renders the server keeps for the key's
 * project (`"store": true`), then reads, lists and deletes. They need a secret key and a server
 * with the durable jobs database; otherwise the server refuses with `storage_unavailable`.
 *
 * ```php
 * $stored = $client->documents()->generate($invoice, ['customer' => 'acme']);
 * $pdf = $client->documents()->pdf($stored['id']);
 * ```
 *
 * @phpstan-import-type Font from Client
 * @phpstan-import-type HtmlSettings from Client
 * @phpstan-type StoredDocument array{
 *     id: string,
 *     bytes: int,
 *     sha256: string,
 *     pages: int,
 *     url: string,
 *     createdAt: string,
 *     expiresAt: ?string,
 *     metadata: array<string, string>,
 * }
 * @phpstan-type DocumentList array{documents: list<StoredDocument>, next: ?string}
 */
final class Documents
{
    private const DOCUMENT_ID = '/\Adoc_[0-9a-f]{32}\z/';
    private const TEMPLATE_ID = '/\A[a-z0-9][a-z0-9-]{0,63}\z/';

    /**
     * @param \Closure(string, array<string, mixed>, ?RequestOptions): array<string, mixed> $store
     *        Posts a request body with `"store": true` and answers the decoded JSON.
     * @param \Closure(string, string, ?RequestOptions): string $send
     *        Sends a request without a body and answers the answer's body.
     * @param \Closure(string, ?RequestOptions): string $download
     *        Gets a PDF, following a redirect to a presigned URL without the API key.
     * @param \Closure(Document, list<Font>): array<string, mixed> $documentPayload
     * @param \Closure(string, HtmlSettings): array<string, mixed> $htmlPayload
     *
     * @internal Use {@see Client::documents()}.
     */
    public function __construct(
        private readonly \Closure $store,
        private readonly \Closure $send,
        private readonly \Closure $download,
        private readonly \Closure $documentPayload,
        private readonly \Closure $htmlPayload,
    ) {
    }

    /**
     * Renders a document and keeps the PDF (`POST /v1/generate` with `"store": true`).
     *
     * @param array<string, string> $metadata At most 16 labels, keys of 1 to 64 characters and
     *                                        values of at most 256, kept as given.
     * @param list<Font> $fonts
     *
     * @return StoredDocument
     *
     * @throws PressjetException
     */
    public function generate(
        Document $document,
        array $metadata = [],
        ?RequestOptions $options = null,
        array $fonts = [],
    ): array {
        return $this->stored('/v1/generate', ($this->documentPayload)($document, $fonts), $metadata, $options);
    }

    /**
     * Prints HTML and keeps the PDF (`POST /v1/html` with `"store": true`). `$settings` are those
     * of {@see Client::html()}.
     *
     * @param HtmlSettings $settings
     * @param array<string, string> $metadata
     *
     * @return StoredDocument
     *
     * @throws PressjetException
     */
    public function html(string $html, array $settings = [], array $metadata = [], ?RequestOptions $options = null): array
    {
        return $this->stored('/v1/html', ($this->htmlPayload)($html, $settings), $metadata, $options);
    }

    /**
     * Renders a server template and keeps the PDF (`POST /v1/templates/{id}/render` with
     * `"store": true`).
     *
     * @param array<string, mixed> $data
     * @param array<string, string> $metadata
     *
     * @return StoredDocument
     *
     * @throws PressjetException
     */
    public function renderTemplate(string $id, array $data, array $metadata = [], ?RequestOptions $options = null): array
    {
        if (preg_match(self::TEMPLATE_ID, $id) !== 1) {
            throw new \InvalidArgumentException('Invalid template ID');
        }

        return $this->stored("/v1/templates/{$id}/render", ['data' => (object) $data], $metadata, $options);
    }

    /**
     * A document of the key's project (`GET /v1/documents/{id}`); another project's is `not_found`.
     *
     * @return StoredDocument
     *
     * @throws PressjetException
     */
    public function get(string $id, ?RequestOptions $options = null): array
    {
        return self::document(self::decode(($this->send)('GET', '/v1/documents/' . self::id($id), $options)));
    }

    /**
     * The document's PDF (`GET /v1/documents/{id}/pdf`). A server that keeps PDFs in a bucket may
     * answer with a redirect to a presigned URL; it is followed without the API key or the
     * client's headers.
     *
     * @return string The PDF file contents.
     *
     * @throws PressjetException
     */
    public function pdf(string $id, ?RequestOptions $options = null): string
    {
        return ($this->download)('/v1/documents/' . self::id($id) . '/pdf', $options);
    }

    /**
     * Deletes the document and its PDF (`DELETE /v1/documents/{id}`).
     *
     * @throws PressjetException
     */
    public function delete(string $id, ?RequestOptions $options = null): void
    {
        ($this->send)('DELETE', '/v1/documents/' . self::id($id), $options);
    }

    /**
     * One page of the project's documents, ordered by id (`GET /v1/documents`). Pass the answer's
     * `next` as `$after` for the following page; it is null on the last one.
     *
     * @return DocumentList
     *
     * @throws PressjetException
     */
    public function list(?string $after = null, ?int $limit = null, ?RequestOptions $options = null): array
    {
        $query = [];

        if ($after !== null) {
            $query['after'] = self::id($after);
        }

        if ($limit !== null) {
            if ($limit < 1 || $limit > 100) {
                throw new \InvalidArgumentException('limit is 1 to 100');
            }
            $query['limit'] = $limit;
        }

        $path = $query === [] ? '/v1/documents' : '/v1/documents?' . http_build_query($query);
        $answer = self::decode(($this->send)('GET', $path, $options));
        $documents = $answer['documents'] ?? null;
        $next = $answer['next'] ?? null;

        if (!is_array($documents) || !array_is_list($documents) || ($next !== null && !is_string($next))) {
            throw new UnexpectedResponseException('The document list has an unexpected shape');
        }

        return ['documents' => array_map(self::document(...), $documents), 'next' => $next];
    }

    /**
     * @param array<string, mixed> $payload
     * @param array<string, string> $metadata
     *
     * @return StoredDocument
     */
    private function stored(string $path, array $payload, array $metadata, ?RequestOptions $options): array
    {
        $payload['store'] = true;

        if ($metadata !== []) {
            $payload['metadata'] = (object) $metadata;
        }

        // One key for the call, kept across its retries: a retry gets the same document. A key
        // in the call's headers is used instead.
        $headers = $options === null ? [] : $options->headers;
        $named = array_filter(
            array_keys($headers),
            static fn(string $name): bool => strcasecmp($name, 'Idempotency-Key') === 0,
        );
        if ($named === []) {
            $headers = ['Idempotency-Key' => bin2hex(random_bytes(16))] + $headers;
        }
        $options = new RequestOptions(timeout: $options?->timeout, headers: $headers);

        return self::document(($this->store)($path, $payload, $options));
    }

    private static function id(string $id): string
    {
        if (preg_match(self::DOCUMENT_ID, $id) !== 1) {
            throw new \InvalidArgumentException('Invalid document ID');
        }

        return $id;
    }

    /**
     * @return array<mixed>
     */
    private static function decode(string $body): array
    {
        try {
            $decoded = json_decode($body, true, 64, JSON_THROW_ON_ERROR);
        } catch (\JsonException $exception) {
            throw new UnexpectedResponseException('The server answered with invalid JSON', 0, $exception);
        }

        if (!is_array($decoded)) {
            throw new UnexpectedResponseException('The server answered with JSON that is not an object');
        }

        return $decoded;
    }

    /**
     * @return StoredDocument
     */
    private static function document(mixed $value): array
    {
        $wrong = static fn(string $what): UnexpectedResponseException
            => new UnexpectedResponseException("The document has an unexpected shape: {$what}");

        if (!is_array($value)) {
            throw $wrong('not an object');
        }

        $id = $value['id'] ?? null;
        $bytes = $value['bytes'] ?? null;
        $sha256 = $value['sha256'] ?? null;
        $pages = $value['pages'] ?? null;
        $url = $value['url'] ?? null;
        $createdAt = $value['createdAt'] ?? null;
        $expiresAt = $value['expiresAt'] ?? null;
        $metadata = $value['metadata'] ?? null;

        if (!is_string($id) || preg_match(self::DOCUMENT_ID, $id) !== 1) {
            throw $wrong('id');
        }
        if (!is_int($bytes) || !is_int($pages)) {
            throw $wrong('bytes or pages');
        }
        if (!is_string($sha256) || !is_string($url) || !is_string($createdAt)) {
            throw $wrong('sha256, url or createdAt');
        }
        if ($expiresAt !== null && !is_string($expiresAt)) {
            throw $wrong('expiresAt');
        }
        if (!is_array($metadata)) {
            throw $wrong('metadata');
        }

        $labels = [];
        foreach ($metadata as $name => $label) {
            if (!is_string($label)) {
                throw $wrong('metadata');
            }
            $labels[(string) $name] = $label;
        }

        return [
            'id' => $id,
            'bytes' => $bytes,
            'sha256' => $sha256,
            'pages' => $pages,
            'url' => $url,
            'createdAt' => $createdAt,
            'expiresAt' => $expiresAt,
            'metadata' => $labels,
        ];
    }
}
