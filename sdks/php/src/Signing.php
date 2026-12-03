<?php

declare(strict_types=1);

namespace Pressjet;

use Pressjet\Exception\PressjetException;
use Pressjet\Exception\UnexpectedResponseException;
use Pressjet\Internal\Time;

/**
 * The stateless signing calls (`/v1/signing/*`), reached as {@see Client::signing()}. You keep the
 * envelope and its events in your own storage and pass the envelope back with each call; refusals
 * are {@see Exception\ApiException}. The routes are stateless, so the client's retries apply.
 *
 * **Opaque values.** An envelope, a revision and an event are returned as the plain `\stdClass`
 * tree `json_decode($json, false)` builds, and a method that takes one sends it back exactly as
 * it received it. Do not rebuild them. They are objects, not arrays, on purpose: PHP turns an
 * empty JSON object `{}` into the empty array `[]` when it decodes to arrays, and that changes
 * the bytes the envelope's seal covers (the `data` of a `revoked` event is `{}`) so the server
 * would refuse the envelope with `envelope_seal_invalid`. To store one, use {@see self::toJson()};
 * to load it, {@see self::fromJson()}; never `json_decode($json, true)`. Read members with
 * {@see self::member()}.
 *
 * Every parameter that takes an opaque value is typed `\stdClass` (a list of events is
 * `list<\stdClass>`): pass what this SDK returned or what {@see self::fromJson()} loaded, never
 * an array.
 *
 * Effects, receipts and views are ordinary arrays that this SDK only reads. A token is a secret.
 *
 * ```php
 * $prepared = $client->signing()->prepareTemplate('agreement', ['customer' => 'Ana Ruiz']);
 * $transition = $client->signing()->open($prepared['revision'], ['ana@example.test']);
 * $store($transition['envelope'], $transition['events']); // one transaction
 * ```
 *
 * @phpstan-type Opaque \stdClass
 * @phpstan-type SigningField array{
 *     anchorId?: string,
 *     role: string,
 *     mark?: 'signature'|'initials',
 *     page: int,
 *     x: int|float,
 *     y: int|float,
 *     width: int|float,
 *     height: int|float,
 * }
 * @phpstan-type SigningFieldInput array{
 *     role: string,
 *     mark: 'signature'|'initials',
 *     page: int,
 *     x: int|float,
 *     y: int|float,
 *     width: int|float,
 *     height: int|float,
 * }
 * @phpstan-type Effect array{
 *     effectId: string,
 *     kind: string,
 *     participantId?: string,
 *     role?: string,
 *     email?: string,
 *     token?: string,
 * }
 * @phpstan-type Transition array{envelope: \stdClass, events: list<\stdClass>, effects: list<Effect>}
 * @phpstan-type Decision array{
 *     action: 'accept'|'decline',
 *     name?: string,
 *     initials?: string,
 *     revisionId: string,
 *     pdfSha256: string,
 *     priorAcceptanceId: string|null,
 *     consentVersion?: string,
 *     consent: bool,
 * }
 */
final class Signing
{
    private const MAX_DEPTH = 512;
    private const ENCODE_FLAGS = JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE;

    /**
     * @param \Closure(string, string, ?RequestOptions): string $post Posts a JSON body to a path
     *                                                              and returns the answer's body.
     *
     * @internal Use {@see Client::signing()}.
     */
    public function __construct(private readonly \Closure $post)
    {
    }

    /**
     * Loads an envelope, a revision, an event or a list of them from the JSON text you stored,
     * keeping empty objects as objects.
     *
     * @return \stdClass|list<\stdClass>
     */
    public static function fromJson(string $json): \stdClass|array
    {
        try {
            $value = json_decode($json, false, self::MAX_DEPTH, JSON_THROW_ON_ERROR);
        } catch (\JsonException $exception) {
            throw new \InvalidArgumentException('Not valid JSON: ' . $exception->getMessage(), 0, $exception);
        }

        if ($value instanceof \stdClass) {
            return $value;
        }

        if (is_array($value) && array_is_list($value)) {
            $objects = [];

            foreach ($value as $item) {
                if (!$item instanceof \stdClass) {
                    throw new \InvalidArgumentException('Expected a JSON object or a list of objects');
                }

                $objects[] = $item;
            }

            return $objects;
        }

        throw new \InvalidArgumentException('Expected a JSON object or a list of objects');
    }

    /**
     * The JSON text to store for an envelope, a revision, an event or a list of them.
     */
    public static function toJson(mixed $value): string
    {
        return self::encode($value);
    }

    /**
     * Reads one top-level member of an envelope, revision or event, for example `status`,
     * `envelopeId` and `version` of an envelope, or `seq` and `type` of an event. Null when it is
     * missing.
     */
    public static function member(\stdClass $value, string $key): mixed
    {
        return $value->{$key} ?? null;
    }

    /**
     * Renders a template of the server's registry and fixes the revision
     * (`POST /v1/signing/prepare`). Keep the PDF: every later step and the seal need the same bytes.
     *
     * @param array<string, mixed>|\stdClass $data The template's data.
     * @param string|null $templateSha256 When set, refuses with `template_changed` unless the
     *                                    registry template has this digest.
     *
     * @return array{revision: \stdClass, pdf: string} The revision and the PDF bytes.
     *
     * @throws PressjetException
     */
    public function prepareTemplate(
        string $templateId,
        array|\stdClass $data = [],
        ?string $templateSha256 = null,
        ?RequestOptions $options = null,
    ): array {
        $path = '/v1/signing/prepare';
        $body = ['templateId' => $templateId, 'data' => $data === [] ? new \stdClass() : $data];

        if ($templateSha256 !== null && $templateSha256 !== '') {
            $body['templateSha256'] = $templateSha256;
        }

        [$object] = $this->call($path, $body, $options);

        return ['revision' => self::object($path, $object, 'revision'), 'pdf' => self::bytes($path, $object, 'pdf')];
    }

    /**
     * Prepares your own PDF with the signing fields (1 to 256) and returns the revision.
     *
     * @param string|Base64 $pdf Raw bytes, or a {@see Base64} value.
     * @param list<SigningFieldInput> $fields Boxes in points from the top-left of the page; `mark`
     *                                        is required and the server assigns each `anchorId`.
     *
     * @return \stdClass The revision.
     *
     * @throws PressjetException
     */
    public function preparePdf(string|Base64 $pdf, array $fields, ?RequestOptions $options = null): \stdClass
    {
        $path = '/v1/signing/prepare';
        [$object] = $this->call($path, ['pdf' => Base64::of($pdf), 'fields' => $fields], $options);

        return self::object($path, $object, 'revision');
    }

    /**
     * Opens an envelope for the recipients (`POST /v1/signing/open`).
     *
     * @param \stdClass $revision What {@see self::prepareTemplate()} or
     *                                                 {@see self::preparePdf()} returned, unchanged.
     * @param list<string> $recipients One email address per signing slot, in signing order.
     * @param \DateTimeInterface|null $expiresAt When the invitations lapse; null is the server's default.
     *
     * @return Transition
     *
     * @throws PressjetException
     */
    public function open(
        \stdClass $revision,
        array $recipients,
        ?\DateTimeInterface $expiresAt = null,
        ?RequestOptions $options = null,
    ): array {
        $body = ['revision' => $revision, 'recipients' => $recipients];

        if ($expiresAt !== null) {
            $body['expiresAt'] = Time::rfc3339($expiresAt);
        }

        return $this->transition('/v1/signing/open', $body, $options);
    }

    /**
     * What the holder of an invitation token sees of the envelope (`POST /v1/signing/view`):
     * `status`, `revisionId`, `pdfSha256`, `fields`, `pages`, `role`, `decision`,
     * `priorAcceptance`, `consentVersion` and `consent`.
     *
     * @param \stdClass $envelope
     *
     * @return array<string, mixed>
     *
     * @throws PressjetException
     */
    public function view(\stdClass $envelope, string $token, ?RequestOptions $options = null): array
    {
        [, $plain] = $this->call('/v1/signing/view', ['envelope' => $envelope, 'token' => $token], $options);

        return $plain;
    }

    /**
     * Records a signer's decision (`POST /v1/signing/decide`). `transition` of the answer is null
     * only when the server answered an explicit null: the same decision was already recorded and
     * there is nothing to store.
     *
     * @param \stdClass $envelope
     * @param string $token The invitation token of the `invite` effect.
     * @param Decision|array<string, mixed> $decision Take `revisionId`, `pdfSha256` and
     *                                                `consentVersion` from {@see self::view()};
     *                                                `priorAcceptanceId` is sent as null when null.
     * @param array{ipAddress?: string, userAgent?: string}|array<string, mixed>|null $client What you know of the
     *                                                                   signer's connection; null
     *                                                                   or `[]` sends none.
     * @param string|Base64|null $signatureImage The drawn signature as PNG bytes.
     * @param string|Base64|null $initialsImage The drawn initials as PNG bytes.
     *
     * @return array{receipt: array<string, mixed>, transition: Transition|null}
     *
     * @throws PressjetException
     */
    public function decide(
        \stdClass $envelope,
        string $token,
        array $decision,
        ?array $client = null,
        string|Base64|null $signatureImage = null,
        string|Base64|null $initialsImage = null,
        ?RequestOptions $options = null,
    ): array {
        $path = '/v1/signing/decide';
        $body = ['envelope' => $envelope, 'token' => $token, 'decision' => $decision];

        if ($client !== null && $client !== []) {
            $body['client'] = $client;
        }

        if ($signatureImage !== null) {
            $body['signatureImage'] = Base64::of($signatureImage);
        }

        if ($initialsImage !== null) {
            $body['initialsImage'] = Base64::of($initialsImage);
        }

        [$object, $plain] = $this->call($path, $body, $options);
        $receipt = $plain['receipt'] ?? null;

        if (!is_array($receipt) || array_is_list($receipt) && $receipt !== []) {
            throw self::unexpected($path, 'no "receipt"');
        }

        /** @var array<string, mixed> $receipt */
        if (!property_exists($object, 'transition')) {
            throw self::unexpected($path, 'no "transition"');
        }

        if ($object->transition === null) {
            return ['receipt' => $receipt, 'transition' => null];
        }

        if (!$object->transition instanceof \stdClass || !is_array($plain['transition'])) {
            throw self::unexpected($path, '"transition" is not an object');
        }

        return ['receipt' => $receipt, 'transition' => self::transitionOf($path, $object->transition, $plain['transition'])];
    }

    /**
     * Withdraws the invitations (`POST /v1/signing/revoke`).
     *
     * @param \stdClass $envelope
     *
     * @return Transition
     *
     * @throws PressjetException
     */
    public function revoke(\stdClass $envelope, ?RequestOptions $options = null): array
    {
        return $this->transition('/v1/signing/revoke', ['envelope' => $envelope], $options);
    }

    /**
     * Seals the signed PDF and builds the evidence file (`POST /v1/signing/seal`).
     *
     * @param \stdClass $envelope
     * @param string|Base64 $pdf The exact bytes of the revision.
     * @param list<string|Base64> $images The signers' drawn images, when they drew any.
     *
     * @return array{transition: Transition, pdf: string, evidence: string} The PDF and evidence
     *                                                                       file contents.
     *
     * @throws PressjetException
     */
    public function seal(
        \stdClass $envelope,
        string|Base64 $pdf,
        array $images = [],
        ?RequestOptions $options = null,
    ): array {
        $path = '/v1/signing/seal';
        $body = ['envelope' => $envelope, 'pdf' => Base64::of($pdf)];

        if ($images !== []) {
            $body['images'] = array_map([Base64::class, 'of'], $images);
        }

        [$object, $plain] = $this->call($path, $body, $options);
        $inner = $object->transition ?? null;

        if (!$inner instanceof \stdClass || !is_array($plain['transition'] ?? null)) {
            throw self::unexpected($path, 'no "transition"');
        }

        return [
            'transition' => self::transitionOf($path, $inner, $plain['transition']),
            'pdf' => self::bytes($path, $object, 'pdf'),
            'evidence' => self::bytes($path, $object, 'evidence'),
        ];
    }

    /**
     * Voids the envelope (`POST /v1/signing/void`).
     *
     * @param \stdClass $envelope
     *
     * @return Transition
     *
     * @throws PressjetException
     */
    public function void(\stdClass $envelope, string $reason, ?RequestOptions $options = null): array
    {
        return $this->transition('/v1/signing/void', ['envelope' => $envelope, 'reason' => $reason], $options);
    }

    /**
     * Returns the PDF marked as void (`POST /v1/signing/void-copy`).
     *
     * @param \stdClass $envelope
     * @param string|Base64 $pdf The exact bytes of the revision.
     * @param string|null $label The text across every page; null is the server's default.
     *
     * @return string The PDF file contents.
     *
     * @throws PressjetException
     */
    public function voidCopy(
        \stdClass $envelope,
        string|Base64 $pdf,
        ?string $label = null,
        ?RequestOptions $options = null,
    ): string {
        $path = '/v1/signing/void-copy';
        $body = ['envelope' => $envelope, 'pdf' => Base64::of($pdf)];

        if ($label !== null && $label !== '') {
            $body['label'] = $label;
        }

        [$object] = $this->call($path, $body, $options);

        return self::bytes($path, $object, 'pdf');
    }

    /**
     * The effects the envelope still calls for (`POST /v1/signing/effects`).
     *
     * @param \stdClass $envelope
     *
     * @return list<Effect>
     *
     * @throws PressjetException
     */
    public function effects(\stdClass $envelope, ?RequestOptions $options = null): array
    {
        $path = '/v1/signing/effects';
        [, $plain] = $this->call($path, ['envelope' => $envelope], $options);

        return self::effectList($path, $plain);
    }

    /**
     * Checks the envelope's seal, and its event chain when events are given. A refusal raises
     * {@see Exception\ApiException}; success returns nothing.
     *
     * @param \stdClass $envelope
     * @param list<\stdClass>|null $events The stored events, as received. Null checks only the
     *                                    seal; `[]` is sent as is and checks the chain, which is
     *                                    refused with `event_chain_broken` for an envelope that
     *                                    has events.
     *
     * @throws PressjetException
     */
    public function verify(\stdClass $envelope, ?array $events = null, ?RequestOptions $options = null): void
    {
        $body = ['envelope' => $envelope];

        if ($events !== null) {
            $body['events'] = $events;
        }

        $this->call('/v1/signing/verify', $body, $options);
    }

    /**
     * @param array<string, mixed> $body
     *
     * @return Transition
     */
    private function transition(string $path, array $body, ?RequestOptions $options): array
    {
        [$object, $plain] = $this->call($path, $body, $options);

        return self::transitionOf($path, $object, $plain);
    }

    /**
     * Posts a body without a `version` member and decodes the answer twice: once with objects
     * as `\stdClass`, which keeps empty objects, for the opaque values, and once as arrays for
     * the ordinary ones.
     *
     * @param array<string, mixed> $body
     *
     * @return array{0: \stdClass, 1: array<string, mixed>}
     */
    private function call(string $path, array $body, ?RequestOptions $options): array
    {
        $answer = ($this->post)($path, self::encode($body), $options);

        try {
            $object = json_decode($answer, false, self::MAX_DEPTH, JSON_THROW_ON_ERROR);
            $plain = json_decode($answer, true, self::MAX_DEPTH, JSON_THROW_ON_ERROR);
        } catch (\JsonException $exception) {
            throw new UnexpectedResponseException('The server answered with invalid JSON', 0, $exception);
        }

        if (!$object instanceof \stdClass || !is_array($plain)) {
            throw new UnexpectedResponseException('The server answered with JSON that is not an object');
        }

        /** @var array<string, mixed> $plain */
        return [$object, $plain];
    }

    /**
     * @param array<mixed> $plain
     *
     * @return Transition
     */
    private static function transitionOf(string $path, \stdClass $object, array $plain): array
    {
        $events = $object->events ?? null;

        if (!is_array($events) || !array_is_list($events)) {
            throw self::unexpected($path, 'no "events"');
        }

        $list = [];

        foreach ($events as $event) {
            if (!$event instanceof \stdClass) {
                throw self::unexpected($path, '"events" holds something that is not an object');
            }

            $list[] = $event;
        }

        return [
            'envelope' => self::object($path, $object, 'envelope'),
            'events' => $list,
            'effects' => self::effectList($path, $plain),
        ];
    }

    /**
     * @param array<mixed> $plain
     *
     * @return list<Effect>
     */
    private static function effectList(string $path, array $plain): array
    {
        $effects = $plain['effects'] ?? null;

        if (!is_array($effects) || !array_is_list($effects)) {
            throw self::unexpected($path, 'no "effects"');
        }

        /** @var list<Effect> $effects */
        return $effects;
    }

    private static function object(string $path, \stdClass $object, string $key): \stdClass
    {
        $value = $object->{$key} ?? null;

        return $value instanceof \stdClass ? $value : throw self::unexpected($path, 'no "' . $key . '"');
    }

    private static function bytes(string $path, \stdClass $object, string $key): string
    {
        $value = $object->{$key} ?? null;

        if (!is_string($value)) {
            throw self::unexpected($path, 'no "' . $key . '"');
        }

        $decoded = base64_decode($value, true);

        return $decoded === false ? throw self::unexpected($path, '"' . $key . '" is not base64') : $decoded;
    }

    private static function unexpected(string $path, string $reason): UnexpectedResponseException
    {
        return new UnexpectedResponseException('Unexpected answer from ' . $path . ': ' . $reason);
    }

    private static function encode(mixed $value): string
    {
        try {
            return json_encode($value, self::ENCODE_FLAGS);
        } catch (\JsonException $exception) {
            throw new \InvalidArgumentException(
                'The request cannot be encoded as JSON: ' . $exception->getMessage(),
                0,
                $exception,
            );
        }
    }
}
