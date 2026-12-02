<?php

declare(strict_types=1);

namespace Pressjet\Tests\Unit;

use PHPUnit\Framework\TestCase;
use Pressjet\Client;
use Pressjet\ErrorCode;
use Pressjet\Exception\ApiException;
use Pressjet\Exception\UnexpectedResponseException;
use Pressjet\Http\Response;
use Pressjet\Signing;
use Pressjet\Tests\Support\FakeTransport;
use Pressjet\Tests\Support\Fixtures;
use Pressjet\Tests\Support\RecordingClient;

/**
 * The signing group against the shared wire fixture `spec/fixtures/signing/wire.json`. The data
 * provider yields every case of the fixture, so a new case cannot go untested: one with a method
 * this test cannot call fails.
 */
final class SigningTest extends TestCase
{
    private static \stdClass $wire;

    public static function setUpBeforeClass(): void
    {
        $wire = Fixtures::json('signing/wire.json');
        self::assertInstanceOf(\stdClass::class, $wire);
        self::$wire = $wire;
    }

    /**
     * @return iterable<string, array{string}>
     */
    public static function caseNames(): iterable
    {
        $wire = Fixtures::json('signing/wire.json');
        self::assertInstanceOf(\stdClass::class, $wire);
        self::assertIsArray($wire->cases);

        foreach ($wire->cases as $case) {
            self::assertInstanceOf(\stdClass::class, $case);
            self::assertIsString($case->name);
            yield $case->name => [$case->name];
        }
    }

    #[\PHPUnit\Framework\Attributes\DataProvider('caseNames')]
    public function testTheWireFixtureCase(string $name): void
    {
        $case = self::caseNamed($name);
        $request = self::obj($this->expand($case->request));
        $response = self::obj($this->expand($case->response));
        $status = $case->status ?? 200;
        self::assertIsInt($status);
        self::assertIsString($case->method);
        self::assertIsString($case->path);
        $transport = new FakeTransport(new Response(
            $status,
            ['Content-Type' => $status === 200 ? 'application/json' : 'application/problem+json'],
            json_encode($response, JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES),
        ));
        $signing = self::client($transport)->signing();

        $answer = null;
        $error = null;

        try {
            $answer = $this->call($signing, $case->method, $request);
        } catch (ApiException $caught) {
            $error = $caught;
        }

        self::assertCount(1, $transport->requests);
        self::assertSame('POST', $transport->requests[0]->method);
        self::assertSame('http://pressjet.test' . $case->path, $transport->requests[0]->url);
        $sent = json_decode((string) $transport->requests[0]->body, false, 512, JSON_THROW_ON_ERROR);
        self::assertEquals($request, $sent);
        self::assertIsObject($sent);
        self::assertObjectNotHasProperty('version', $sent);

        if ($status !== 200) {
            self::assertNotNull($error, 'the refusal must raise');
            self::assertSame($response->code ?? null, $error->errorCode);

            return;
        }

        self::assertNull($error);

        switch ($case->method) {
            case 'prepareTemplate':
                self::assertIsArray($answer);
                self::assertEquals($response->revision ?? null, $answer['revision']);
                self::assertSame(base64_decode($this->pdf64(), true), $answer['pdf']);
                break;
            case 'preparePdf':
                self::assertEquals($response->revision, $answer);
                break;
            case 'open':
            case 'revoke':
            case 'void':
                self::assertIsArray($answer);
                self::assertEquals($response->envelope, $answer['envelope']);
                self::assertEquals($response->events, $answer['events']);
                self::assertEquals(self::assoc($response->effects ?? null), $answer['effects']);
                break;
            case 'view':
                self::assertEquals(self::assoc($response), $answer);
                break;
            case 'decide':
                self::assertIsArray($answer);
                self::assertEquals(self::assoc($response->receipt), $answer['receipt']);

                if ($response->transition === null) {
                    self::assertNull($answer['transition']);
                } else {
                    $expected = self::obj($response->transition);
                    self::assertIsArray($answer['transition']);
                    self::assertEquals($expected->envelope, $answer['transition']['envelope']);
                    self::assertEquals($expected->events, $answer['transition']['events']);
                }
                break;
            case 'seal':
                self::assertIsArray($answer);
                self::assertIsArray($answer['transition']);
                self::assertEquals(self::obj($response->transition)->envelope, $answer['transition']['envelope']);
                self::assertSame(base64_decode($this->pdf64(), true), $answer['pdf']);
                self::assertSame(base64_decode(self::text($response->evidence), true), $answer['evidence']);
                break;
            case 'voidCopy':
                self::assertSame(base64_decode($this->pdf64(), true), $answer);
                break;
            case 'effects':
                self::assertEquals(self::assoc($response->effects), $answer);
                break;
            case 'verify':
                self::assertNull($answer);
                break;
            default:
                self::fail('The case ' . $name . ' calls an unknown method');
        }
    }

    public function testTheEnvelopeGoesBackUntouched(): void
    {
        $envelope = self::obj(self::$wire->envelope);
        $events = self::objects(self::$wire->events);
        $revoked = json_decode(
            '{"at":"2026-12-03T00:00:00.000Z","data":{},"envelopeId":"e1","hash":"h","prevHash":"p","seq":5,"type":"revoked"}',
            false,
            512,
            JSON_THROW_ON_ERROR,
        );
        $events[] = $revoked;
        $transport = new FakeTransport(
            self::ok(['envelope' => $envelope, 'events' => $events, 'effects' => []]),
            self::ok(['valid' => true]),
        );
        $signing = self::client($transport)->signing();

        $transition = $signing->revoke($envelope);
        // What the integrator stores, then loads again, then sends back.
        $stored = Signing::toJson($transition['envelope']);
        $storedEvents = Signing::toJson($transition['events']);
        $signing->verify(self::obj(Signing::fromJson($stored)), self::objects(Signing::fromJson($storedEvents)));

        $body = (string) $transport->requests[1]->body;
        self::assertStringContainsString('"data":{}', $body);
        self::assertStringNotContainsString('"data":[]', $body);
        $sent = self::obj(json_decode($body, false, 512, JSON_THROW_ON_ERROR));
        self::assertEquals($envelope, $sent->envelope);
        self::assertEquals($events, $sent->events);
        self::assertEquals(1.5, self::obj(self::obj($sent->envelope)->futureField)->a);
        self::assertSame('revoked', Signing::member($transition['events'][4], 'type'));
        self::assertSame($envelope->status ?? null, Signing::member($transition['envelope'], 'status'));
    }

    public function testRefusalsKeepTheirCodeAndDetails(): void
    {
        $case = self::caseNamed('signerCountInvalid');
        $revision = self::obj(self::$wire->revision);
        $transport = new FakeTransport(new Response(
            422,
            ['Content-Type' => 'application/problem+json'],
            json_encode($this->expand($case->response), JSON_THROW_ON_ERROR),
        ));

        try {
            self::client($transport)->signing()->open(
                $revision,
                array_fill(0, 33, 'ana@example.test'),
            );
            self::fail('The refusal must raise');
        } catch (ApiException $error) {
            self::assertSame(422, $error->status);
            self::assertTrue($error->is(ErrorCode::SignerCountInvalid));
            self::assertSame(32, $error->extensions()['max']);
            self::assertSame('req_signer_count_invalid', $error->requestId);
            self::assertArrayNotHasKey('code', $error->extensions());
            self::assertArrayNotHasKey('title', $error->extensions());
        }
    }

    public function testEmptyOptionalsAreOmitted(): void
    {
        $revision = self::obj(self::$wire->revision);
        $envelope = self::obj(self::$wire->envelope);
        $transport = new FakeTransport(
            self::ok(['revision' => $revision, 'pdf' => $this->pdf64()]),
            self::ok(['envelope' => $envelope, 'events' => [], 'effects' => []]),
            self::ok(['pdf' => $this->pdf64()]),
        );
        $signing = self::client($transport)->signing();

        $signing->prepareTemplate('agreement', ['a' => 1]);
        $signing->open($revision, ['ana@example.test']);
        $signing->voidCopy($envelope, 'x');

        self::assertStringNotContainsString('templateSha256', (string) $transport->requests[0]->body);
        self::assertStringNotContainsString('expiresAt', (string) $transport->requests[1]->body);
        self::assertStringNotContainsString('label', (string) $transport->requests[2]->body);
    }

    public function testEmptyStringOptionalsAreOmitted(): void
    {
        $envelope = self::obj(self::$wire->envelope);
        $transport = new FakeTransport(
            self::ok(['revision' => self::obj(self::$wire->revision), 'pdf' => $this->pdf64()]),
            self::ok(['pdf' => $this->pdf64()]),
        );
        $signing = self::client($transport)->signing();

        $signing->prepareTemplate('agreement', ['a' => 1], templateSha256: '');
        $signing->voidCopy($envelope, 'x', label: '');

        self::assertStringNotContainsString('templateSha256', (string) $transport->requests[0]->body);
        self::assertStringNotContainsString('label', (string) $transport->requests[1]->body);
    }

    public function testDecideOmitsAnEmptyClient(): void
    {
        $transport = new FakeTransport(self::ok(self::assoc(self::caseNamed('decideRepeat')->response)));

        self::client($transport)->signing()->decide(self::obj(self::$wire->envelope), 't', ['action' => 'accept'], client: []);

        self::assertStringNotContainsString('"client"', (string) $transport->requests[0]->body);
    }

    public function testVerifySendsAnEmptyEventList(): void
    {
        $envelope = self::obj(self::$wire->envelope);
        $empty = static fn(): Response => new Response(200, ['Content-Type' => 'application/json'], '{}');
        $transport = new FakeTransport($empty(), $empty());
        $signing = self::client($transport)->signing();

        $signing->verify($envelope, []);
        $signing->verify($envelope);

        self::assertStringContainsString('"events":[]', (string) $transport->requests[0]->body);
        self::assertStringNotContainsString('"events"', (string) $transport->requests[1]->body);
    }

    public function testAnEmptyTemplateDataIsAnObject(): void
    {
        $transport = new FakeTransport(self::ok(['revision' => self::$wire->revision, 'pdf' => $this->pdf64()]));
        self::client($transport)->signing()->prepareTemplate('agreement', []);

        self::assertStringContainsString('"data":{}', (string) $transport->requests[0]->body);
    }

    public function testDecideNeedsAnExplicitNullTransition(): void
    {
        $receipt = self::assoc(self::obj(self::caseNamed('decide')->response)->receipt);
        $transport = new FakeTransport(self::ok(['receipt' => $receipt]));

        $this->expectException(UnexpectedResponseException::class);
        self::client($transport)->signing()->decide(self::obj(self::$wire->envelope), 't', ['action' => 'accept']);
    }

    public function testASuccessWithoutAMemberIsUnexpected(): void
    {
        $envelope = self::obj(self::$wire->envelope);
        $transport = new FakeTransport(self::ok(['envelope' => $envelope]));

        $this->expectException(UnexpectedResponseException::class);
        self::client($transport)->signing()->revoke($envelope);
    }

    public function testTheSigningCodesExist(): void
    {
        foreach (
            [
                'clock_behind', 'consent_required', 'decision_already_recorded', 'decline_has_signature_values',
                'distinct_recipients_required', 'envelope_closed', 'envelope_expired', 'envelope_seal_invalid',
                'envelope_version_unsupported', 'event_chain_broken', 'expiry_invalid', 'incompatible_template',
                'invitation_invalid', 'layout_invalid', 'prepared_pdf_too_large', 'prior_acceptance_changed',
                'recipient_count_mismatch', 'revision_hash_mismatch', 'signature_image_invalid',
                'signature_image_missing', 'signature_initials_invalid', 'signature_name_invalid',
                'signer_count_invalid', 'signing_failed', 'signing_field_invalid', 'signing_keys_not_configured',
                'template_changed', 'void_reason_invalid', 'waiting_for_previous_signer',
            ] as $code
        ) {
            self::assertNotNull(ErrorCode::tryFrom($code), $code);
        }
    }

    /**
     * Calls the method the way an integrator would, from what the fixture sent.
     */
    private function call(Signing $signing, string $method, \stdClass $request): mixed
    {
        $envelope = self::object($request, 'envelope', true);
        $png = static fn(mixed $b64): string => (string) base64_decode(self::text($b64), true);

        return match ($method) {
            'prepareTemplate' => $signing->prepareTemplate(
                self::text($request->templateId ?? null),
                self::assoc($request->data ?? null),
                self::text($request->templateSha256 ?? null),
            ),
            'preparePdf' => $signing->preparePdf($png($request->pdf ?? null), self::fields($request->fields ?? null)),
            'open' => $signing->open(
                self::object($request, 'revision', false),
                self::strings($request->recipients ?? null),
                isset($request->expiresAt) ? new \DateTimeImmutable(self::text($request->expiresAt)) : null,
            ),
            'view' => $signing->view($envelope, self::text($request->token ?? null)),
            'decide' => $signing->decide(
                $envelope,
                self::text($request->token ?? null),
                self::assoc($request->decision ?? null),
                isset($request->client) ? self::assoc($request->client) : null,
                isset($request->signatureImage) ? $png($request->signatureImage) : null,
                isset($request->initialsImage) ? $png($request->initialsImage) : null,
            ),
            'revoke' => $signing->revoke($envelope),
            'seal' => $signing->seal(
                $envelope,
                $png($request->pdf ?? null),
                array_map($png, self::strings($request->images ?? null)),
            ),
            'void' => $signing->void($envelope, self::text($request->reason ?? null)),
            'voidCopy' => $signing->voidCopy(
                $envelope,
                $png($request->pdf ?? null),
                isset($request->label) ? self::text($request->label) : null,
            ),
            'effects' => $signing->effects($envelope),
            'verify' => $signing->verify($envelope, self::objects($request->events ?? null)),
            default => self::fail('Unknown method ' . $method),
        };
    }

    private static function object(\stdClass $from, string $key, bool $optional): \stdClass
    {
        $value = $from->{$key} ?? null;
        self::assertTrue($value instanceof \stdClass || $optional, 'the case has no ' . $key);

        return $value instanceof \stdClass ? $value : new \stdClass();
    }

    private static function text(mixed $value): string
    {
        self::assertIsString($value);

        return $value;
    }

    /**
     * @return list<string>
     */
    private static function strings(mixed $value): array
    {
        self::assertIsArray($value);

        return array_map(static fn(mixed $item): string => self::text($item), array_values($value));
    }

    /**
     * @return list<\stdClass>
     */
    private static function objects(mixed $value): array
    {
        self::assertIsArray($value);

        return array_map(static fn(mixed $item): \stdClass => self::obj($item), array_values($value));
    }

    /**
     * @return list<array{role: string, mark: 'signature'|'initials', page: int, x: int|float, y: int|float, width: int|float, height: int|float}>
     */
    private static function fields(mixed $value): array
    {
        $number = static function (mixed $item): int|float {
            self::assertTrue(is_int($item) || is_float($item));

            return $item;
        };
        $fields = [];

        foreach (self::objects($value) as $field) {
            $mark = $field->mark ?? null;
            self::assertTrue($mark === 'signature' || $mark === 'initials');
            self::assertIsInt($field->page ?? null);
            $fields[] = [
                'role' => self::text($field->role ?? null),
                'mark' => $mark,
                'page' => $field->page,
                'x' => $number($field->x ?? null),
                'y' => $number($field->y ?? null),
                'width' => $number($field->width ?? null),
                'height' => $number($field->height ?? null),
            ];
        }

        return $fields;
    }

    private static function caseNamed(string $name): \stdClass
    {
        foreach (self::objects(self::$wire->cases) as $case) {
            if ($case->name === $name) {
                return $case;
            }
        }

        self::fail('No fixture case ' . $name);
    }

    private function pdf64(): string
    {
        $pdf = self::$wire->pdf;
        self::assertIsString($pdf);

        return $pdf;
    }

    /**
     * Replaces `{"$ref": name}` with the top-level value of that name; replaced values are not
     * expanded again.
     */
    private function expand(mixed $node): mixed
    {
        if (is_array($node)) {
            return array_map(fn(mixed $item): mixed => $this->expand($item), $node);
        }

        if (!$node instanceof \stdClass) {
            return $node;
        }

        $members = get_object_vars($node);

        if (array_keys($members) === ['$ref']) {
            return self::$wire->{$members['$ref']};
        }

        $copy = new \stdClass();

        foreach ($members as $key => $value) {
            $copy->{$key} = $this->expand($value);
        }

        return $copy;
    }

    /**
     * @return array<string, mixed>
     */
    private static function assoc(mixed $value): array
    {
        $decoded = json_decode(json_encode($value, JSON_THROW_ON_ERROR), true, 512, JSON_THROW_ON_ERROR);
        self::assertIsArray($decoded);

        /** @var array<string, mixed> $decoded */
        return $decoded;
    }

    private static function obj(mixed $value): \stdClass
    {
        self::assertInstanceOf(\stdClass::class, $value);

        return $value;
    }

    /**
     * @param array<string, mixed> $body
     */
    private static function ok(array $body): Response
    {
        return new Response(
            200,
            ['Content-Type' => 'application/json'],
            json_encode($body, JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES),
        );
    }

    private static function client(FakeTransport $transport): Client
    {
        return new RecordingClient(
            apiKey: 'pj_sk_test',
            baseUrl: 'http://pressjet.test',
            transport: $transport,
        );
    }
}
