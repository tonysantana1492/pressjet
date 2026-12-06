<?php

declare(strict_types=1);

namespace Pressjet;

use Pressjet\Exception\PressjetException;
use Pressjet\Exception\UnexpectedResponseException;

/**
 * Batch rendering, reached as {@see Client::batches()}: one stored template rendered for many
 * records, in the background. It needs a secret key, a stored template and a server with the
 * durable jobs database; otherwise the server refuses with `storage_unavailable`.
 *
 * ```php
 * $queued = $client->batches()->render('invoice', $records, output: 'merged');
 * do {
 *     sleep(1);
 *     $batch = $client->batches()->get($queued['id']);
 * } while ($batch['state'] === 'running');
 * ```
 *
 * @phpstan-type QueuedBatch array{id: string, state: string, total: int, output: string, url: string}
 * @phpstan-type BatchError array{index: ?int, code: ?string, detail: ?string}
 * @phpstan-type Batch array{
 *     id: string,
 *     state: string,
 *     total: int,
 *     output: string,
 *     url: string,
 *     succeeded: int,
 *     failed: int,
 *     errors: list<BatchError>,
 *     createdAt: string,
 *     finishedAt: ?string,
 *     documents?: list<string>,
 *     merged?: string,
 * }
 */
final class Batches
{
    private const BATCH_ID = '/\Abat_[0-9a-f]{32}\z/';
    private const DOCUMENT_ID = '/\Adoc_[0-9a-f]{32}\z/';
    private const TEMPLATE_ID = '/\A[a-z0-9][a-z0-9-]{0,63}\z/';
    private const STATES = ['running', 'succeeded', 'partial', 'failed'];
    private const MAXIMUM_RECORDS = 10000;

    /**
     * @param \Closure(string, array<string, mixed>, ?RequestOptions): array<string, mixed> $post
     *        Posts a request body and answers the decoded JSON.
     * @param \Closure(string, ?RequestOptions): array<string, mixed> $get
     *        Gets a path and answers the decoded JSON.
     *
     * @internal Use {@see Client::batches()}.
     */
    public function __construct(
        private readonly \Closure $post,
        private readonly \Closure $get,
    ) {
    }

    /**
     * Renders the stored template `$templateId` for each of `$records` (up to 10,000), each the
     * `data` of a template render (`POST /v1/templates/{id}/batch`). `$output` is `files` (the
     * default: each record's PDF is a saved document) or `merged` (one document with a bookmark for
     * each record). The same `$idempotencyKey` with the same records answers the same batch;
     * without one, a new random key is kept across the call's retries. The batch runs in the
     * background: poll {@see Batches::get()} until its `state` is not `running`.
     *
     * @param list<array<string, mixed>> $records
     *
     * @return QueuedBatch
     *
     * @throws PressjetException
     */
    public function render(
        string $templateId,
        array $records,
        ?string $output = null,
        ?string $idempotencyKey = null,
        bool $webhook = false,
        ?RequestOptions $options = null,
    ): array {
        if (preg_match(self::TEMPLATE_ID, $templateId) !== 1) {
            throw new \InvalidArgumentException('Invalid template ID');
        }

        if ($records === [] || count($records) > self::MAXIMUM_RECORDS) {
            throw new \InvalidArgumentException('A batch holds 1 to ' . self::MAXIMUM_RECORDS . ' records, got ' . count($records));
        }

        if ($output !== null && $output !== 'files' && $output !== 'merged') {
            throw new \InvalidArgumentException('output is "files" or "merged"');
        }

        // One key for the call, kept across its retries: a retry gets the same batch. It is also
        // sent as a header, which marks the request as safe to retry.
        $key = $idempotencyKey ?? bin2hex(random_bytes(16));
        $payload = [
            'records' => array_map(static fn(array $record): object => (object) $record, array_values($records)),
            'idempotencyKey' => $key,
        ];

        if ($output !== null) {
            $payload['output'] = $output;
        }

        if ($webhook) {
            $payload['webhook'] = true;
        }

        $headers = $options === null ? [] : $options->headers;
        $named = array_filter(
            array_keys($headers),
            static fn(string $name): bool => strcasecmp($name, 'Idempotency-Key') === 0,
        );
        if ($named === []) {
            $headers = ['Idempotency-Key' => $key] + $headers;
        }
        $options = new RequestOptions(timeout: $options?->timeout, headers: $headers);

        return self::queued(($this->post)("/v1/templates/{$templateId}/batch", $payload, $options));
    }

    /**
     * A batch of the key's project (`GET /v1/batches/{id}`); another project's is `not_found`.
     *
     * @return Batch
     *
     * @throws PressjetException
     */
    public function get(string $id, ?RequestOptions $options = null): array
    {
        if (preg_match(self::BATCH_ID, $id) !== 1) {
            throw new \InvalidArgumentException('Invalid batch ID');
        }

        return self::batch(($this->get)("/v1/batches/{$id}", $options));
    }

    /**
     * @return QueuedBatch
     */
    private static function queued(mixed $value): array
    {
        $wrong = static fn(string $what): UnexpectedResponseException
            => new UnexpectedResponseException("The batch has an unexpected shape: {$what}");

        if (!is_array($value)) {
            throw $wrong('not an object');
        }

        $id = $value['id'] ?? null;
        $state = $value['state'] ?? null;
        $total = $value['total'] ?? null;
        $output = $value['output'] ?? null;
        $url = $value['url'] ?? null;

        if (!is_string($id) || preg_match(self::BATCH_ID, $id) !== 1) {
            throw $wrong('id');
        }
        if (!is_string($state) || !in_array($state, self::STATES, true) || !is_int($total)) {
            throw $wrong('state or total');
        }
        if (($output !== 'files' && $output !== 'merged') || !is_string($url)) {
            throw $wrong('output or url');
        }

        return ['id' => $id, 'state' => $state, 'total' => $total, 'output' => $output, 'url' => $url];
    }

    /**
     * @return Batch
     */
    private static function batch(mixed $value): array
    {
        $wrong = static fn(string $what): UnexpectedResponseException
            => new UnexpectedResponseException("The batch has an unexpected shape: {$what}");

        $batch = self::queued($value);
        $value = (array) $value;
        $succeeded = $value['succeeded'] ?? null;
        $failed = $value['failed'] ?? null;
        $errors = $value['errors'] ?? null;
        $createdAt = $value['createdAt'] ?? null;
        $finishedAt = $value['finishedAt'] ?? null;

        if (!is_int($succeeded) || !is_int($failed)) {
            throw $wrong('succeeded or failed');
        }
        if (!is_array($errors) || !array_is_list($errors) || !is_string($createdAt)) {
            throw $wrong('errors or createdAt');
        }
        if ($finishedAt !== null && !is_string($finishedAt)) {
            throw $wrong('finishedAt');
        }

        $read = [];
        foreach ($errors as $error) {
            if (!is_array($error)) {
                throw $wrong('an error');
            }
            $index = $error['index'] ?? null;
            $code = $error['code'] ?? null;
            $detail = $error['detail'] ?? null;
            if ($index !== null && !is_int($index)) {
                throw $wrong("an error's index");
            }
            $read[] = [
                'index' => $index,
                'code' => is_string($code) ? $code : null,
                'detail' => is_string($detail) ? $detail : null,
            ];
        }

        $answer = $batch + [
            'succeeded' => $succeeded,
            'failed' => $failed,
            'errors' => $read,
            'createdAt' => $createdAt,
            'finishedAt' => $finishedAt,
        ];

        $documents = $value['documents'] ?? null;
        if ($documents !== null) {
            if (!is_array($documents) || !array_is_list($documents)) {
                throw $wrong('documents');
            }
            $ids = [];
            foreach ($documents as $document) {
                if (!is_string($document) || preg_match(self::DOCUMENT_ID, $document) !== 1) {
                    throw $wrong('documents');
                }
                $ids[] = $document;
            }
            $answer['documents'] = $ids;
        }

        $merged = $value['merged'] ?? null;
        if ($merged !== null) {
            if (!is_string($merged) || preg_match(self::DOCUMENT_ID, $merged) !== 1) {
                throw $wrong('merged');
            }
            $answer['merged'] = $merged;
        }

        return $answer;
    }
}
