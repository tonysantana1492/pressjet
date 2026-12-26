<?php

declare(strict_types=1);

namespace Pressjet\Tests\Unit;

use PHPUnit\Framework\TestCase;
use Pressjet\Anchor;
use Pressjet\Base64;
use Pressjet\CheckedPage;
use Pressjet\Client;
use Pressjet\DiagnosticCode;
use Pressjet\ErrorCode;
use Pressjet\Exception\ApiException;
use Pressjet\Exception\ConnectionException;
use Pressjet\Exception\ResponseTooLargeException;
use Pressjet\Exception\TimeoutException;
use Pressjet\Exception\UnexpectedResponseException;
use Pressjet\Http\Request;
use Pressjet\Http\Response;
use Pressjet\RequestOptions;
use Pressjet\Tests\Support\FakeTransport;
use Pressjet\Tests\Support\Fixtures;
use Pressjet\Tests\Support\RecordingClient;
use Pressjet\Verification;

use function Pressjet\text;

final class ClientTest extends TestCase
{
    private const PDF = "%PDF-1.7\n\x00\xff binary";

    public function testInvalidKeyIsRefusedWithoutEchoingIt(): void
    {
        $this->expectException(\InvalidArgumentException::class);
        $this->expectExceptionMessage('Invalid value for header "Authorization"');
        new Client(apiKey: "private-key-marker\n");
    }

    public function testDebugOutputOmitsCredentials(): void
    {
        $client = new Client(apiKey: 'private-key-marker', headers: ['X-Key' => 'private-header-marker']);
        self::assertStringNotContainsString('private-', print_r($client, true));
    }

    public function testRequestDiagnosticsExposeOnlyLimits(): void
    {
        $request = new Request('POST', 'https://example.test/private-url', [
            'Authorization' => 'Bearer private-key',
            'X-Tenant' => 'private-tenant',
        ], 'private-document', 1.0, 1024);

        self::assertSame(['timeout' => 1, 'maxResponseBytes' => 1024], json_decode(
            json_encode($request, JSON_THROW_ON_ERROR), true, 512, JSON_THROW_ON_ERROR
        ));
        self::assertStringNotContainsString('private-', print_r($request, true));
    }

    public function testHtmlEncodesImageAttachments(): void
    {
        $transport = new FakeTransport(self::pdf());
        $pdf = self::client($transport)->html('<p>Hi</p>', ['images' => ['logo' => 'abc']]);
        self::assertSame(self::PDF, $pdf);
        $request = $transport->requests[0];
        self::assertSame('http://pressjet.test/v1/html', $request->url);
        $body = json_decode((string) $request->body, true, 512, JSON_THROW_ON_ERROR);
        self::assertEquals(['version' => 1, 'html' => '<p>Hi</p>', 'images' => ['logo' => 'YWJj']], $body);
    }

    public function testHtmlMultipartSendsRawImages(): void
    {
        $transport = new FakeTransport(self::pdf());
        $pdf = self::client($transport)->htmlMultipart('<img src="photos/logo.jpg">', ['photos/logo.jpg' => "\x00\xff"]);
        self::assertSame(self::PDF, $pdf);
        $request = $transport->requests[0];
        self::assertSame('http://pressjet.test/v1/html', $request->url);
        self::assertStringStartsWith('multipart/form-data; boundary=', $request->headers['Content-Type']);
        self::assertStringContainsString('"version":1', (string) $request->body);
        self::assertStringContainsString('name="photos/logo.jpg"; filename="image"', (string) $request->body);
        self::assertStringContainsString("\r\n\x00\xff\r\n", (string) $request->body);
    }

    public function testHtmlSendsPrintSettingsWithFontsAndDate(): void
    {
        $transport = new FakeTransport(self::pdf());

        self::client($transport)->html('<p>Hi</p>', [
            'engine' => 'native',
            'profile' => 'pdf-a-2b',
            'conformance' => ['pdf-a-2b', 'pdf-ua-1'],
            'created' => new \DateTimeImmutable('2026-11-01T10:00:00+01:00'),
            'lang' => 'en',
            'fontFamily' => 'Brand',
            'fonts' => [['family' => 'Brand', 'weight' => 700, 'style' => 'italic', 'src' => 'font bytes']],
        ]);

        self::assertSame([
            'version' => 1,
            'html' => '<p>Hi</p>',
            'engine' => 'native',
            'profile' => 'pdf-a-2b',
            'conformance' => ['pdf-a-2b', 'pdf-ua-1'],
            'created' => '2026-11-01T09:00:00Z',
            'lang' => 'en',
            'fontFamily' => 'Brand',
            'fonts' => [['family' => 'Brand', 'weight' => 700, 'style' => 'italic', 'src' => base64_encode('font bytes')]],
        ], $transport->body());
    }

    public function testHtmlSendsTheVerificationSettings(): void
    {
        $transport = new FakeTransport(self::pdf());

        self::client($transport)->html('<p>Lease</p>', [
            'verification' => ['id' => 'OH-2026-0417', 'format' => 'datamatrix', 'position' => 'right-edge', 'inset' => 18],
        ]);

        self::assertSame([
            'version' => 1,
            'html' => '<p>Lease</p>',
            'verification' => ['id' => 'OH-2026-0417', 'format' => 'datamatrix', 'position' => 'right-edge', 'inset' => 18],
        ], $transport->body());
        self::assertStringContainsString('"verification":{"id":', (string) $transport->requests[0]->body);
    }

    public function testVerifyPostsTheCodeKeyAndLayoutAndReadsTheAnswer(): void
    {
        $transport = new FakeTransport(self::json([
            'valid' => true,
            'id' => 'OH-2026-0417',
            'digest' => 'QY7VmyuA4Q_ang5sqG8xaA',
            'page' => 3,
            'totalPages' => 12,
            'signature' => 'valid',
            'documentMatches' => true,
        ]));
        $code = 'https://verify.example/check?id=OH-2026-0417&v=1&d=QY7VmyuA4Q_ang5sqG8xaA&p=3/12&s=abc';
        $lease = ['type' => 'document', 'properties' => ['title' => 'Lease'], 'children' => []];

        $answer = self::client($transport)->verify($code, publicKey: 'public-key', layout: $lease);

        self::assertSame('http://pressjet.test/v1/verify', $transport->requests[0]->url);
        self::assertSame(['version' => 1, 'code' => $code, 'publicKey' => 'public-key', 'layout' => $lease], $transport->body());
        self::assertEquals(
            new Verification(true, null, 'OH-2026-0417', 'QY7VmyuA4Q_ang5sqG8xaA', 3, 12, 'valid', true),
            $answer,
        );
    }

    public function testVerifySendsOnlyTheCodeByDefault(): void
    {
        $transport = new FakeTransport(self::json(['valid' => false, 'reason' => 'not a Pressjet verification code']));

        $answer = self::client($transport)->verify('hello');

        self::assertSame(['version' => 1, 'code' => 'hello'], $transport->body());
        self::assertFalse($answer->valid);
        self::assertSame('not a Pressjet verification code', $answer->reason);
        self::assertNull($answer->signature);
        self::assertNull($answer->documentMatches);
    }

    public function testVerifySendsADocumentAsItsTree(): void
    {
        $transport = new FakeTransport(self::json(['valid' => false, 'signature' => 'absent', 'documentMatches' => false]));

        $answer = self::client($transport)->verify('PJV1:INV-001:abc:1/2', layout: Fixtures::invoice());

        self::assertSame(
            json_decode(Fixtures::invoice()->toJson(), true, 512, JSON_THROW_ON_ERROR),
            $transport->body()['layout'],
        );
        self::assertSame(['absent', false], [$answer->signature, $answer->documentMatches]);
    }

    public function testVerifyRefusesAnAnswerThatIsNotAVerification(): void
    {
        $transport = new FakeTransport(self::json(['ok' => true]));

        $this->expectException(UnexpectedResponseException::class);
        $this->expectExceptionMessage('The answer is not a verification');

        self::client($transport)->verify('PJV1:OH-1:abc:1/1');
    }

    public function testVerifyRefusesAnUnknownSignatureState(): void
    {
        $transport = new FakeTransport(self::json(['valid' => true, 'signature' => 'maybe']));

        $this->expectException(UnexpectedResponseException::class);
        $this->expectExceptionMessage('The answer has the unknown signature "maybe"');

        self::client($transport)->verify('PJV1:OH-1:abc:1/1');
    }

    public function testCheckReadsTheBarcodeModuleWidth(): void
    {
        $transport = new FakeTransport(self::json([
            'ok' => true,
            'pageCount' => 1,
            'pages' => [],
            'diagnostics' => [
                ['code' => 'barcode_too_small', 'severity' => 'warning', 'pointer' => '/children/0/children/0', 'page' => 1,
                    'message' => 'modules too narrow', 'fix' => 'Make it larger.', 'module' => 0.18],
                ['code' => 'barcode_covered', 'severity' => 'warning', 'pointer' => '/children/0/children/1', 'page' => 1,
                    'message' => 'covered', 'fix' => 'Move it.'],
            ],
        ]));

        [$small, $covered] = self::client($transport)->check(Fixtures::invoice())->diagnostics;

        self::assertTrue($small->is(DiagnosticCode::BarcodeTooSmall));
        self::assertSame(0.18, $small->module);
        self::assertTrue($covered->is(DiagnosticCode::BarcodeCovered));
        self::assertNull($covered->module);
    }

    public function testFontsAreSentWithGeneratePreviewAndCheck(): void
    {
        $transport = new FakeTransport(
            self::pdf(),
            self::json(['pdfBase64' => '', 'totalPages' => 1, 'pages' => []]),
            self::json(['ok' => true, 'pageCount' => 1, 'pages' => [], 'diagnostics' => []]),
            self::pdf(),
        );
        $client = self::client($transport);
        $fonts = [['src' => 'regular bytes'], ['family' => 'Brand', 'src' => new Base64('AAEAAA==')]];
        $encoded = [['src' => base64_encode('regular bytes')], ['family' => 'Brand', 'src' => 'AAEAAA==']];

        $client->generate(Fixtures::invoice(), fonts: $fonts);
        $client->preview(Fixtures::invoice(), ['scale' => 1], fonts: $fonts);
        $client->check(Fixtures::invoice(), fonts: $fonts);
        $client->generate(Fixtures::invoice());

        self::assertSame($encoded, $transport->body(0)['fonts']);
        self::assertSame($encoded, $transport->body(1)['fonts']);
        self::assertSame(['scale' => 1], $transport->body(1)['options']);
        self::assertSame($encoded, $transport->body(2)['fonts']);
        self::assertArrayNotHasKey('fonts', $transport->body(3));
    }

    public function testCheckHtmlPostsTheHtmlAndReadsAnchors(): void
    {
        $transport = new FakeTransport(self::json([
            'ok' => true,
            'pageCount' => 1,
            'pages' => [['number' => 1, 'width' => 612, 'height' => 792, 'filled' => 0.5]],
            'diagnostics' => [
                ['code' => 'ignored_css', 'severity' => 'warning', 'pointer' => '', 'message' => 'float is ignored',
                    'fix' => 'Use flexbox.', 'line' => 1, 'source' => 'style[1]', 'element' => '#rent'],
            ],
            'compatibility' => ['reference' => 'Chromium', 'method' => 'static', 'differences' => []],
            'anchors' => [['id' => 'rent', 'page' => 1, 'x' => 72, 'y' => 96.5, 'width' => 468, 'height' => 14]],
        ]));

        $report = self::client($transport)->checkHtml('<h1 id="rent">Rent</h1>', [
            'stylesheets' => ['h1 { float: left }'],
            'images' => ['logo' => 'abc'],
            'lang' => 'en',
        ]);

        self::assertSame('http://pressjet.test/v1/check', $transport->requests[0]->url);
        self::assertSame([
            'version' => 1,
            'html' => '<h1 id="rent">Rent</h1>',
            'stylesheets' => ['h1 { float: left }'],
            'images' => ['logo' => 'YWJj'],
            'lang' => 'en',
        ], $transport->body());
        self::assertTrue($report->ok);
        self::assertTrue($report->diagnostics[0]->is(DiagnosticCode::IgnoredCss));
        self::assertSame('#rent', $report->diagnostics[0]->element);
        self::assertSame(1, $report->diagnostics[0]->line);
        self::assertSame('style[1]', $report->diagnostics[0]->source);
        self::assertSame('Chromium', $report->compatibility['reference'] ?? null);
        self::assertEquals([new Anchor('rent', 1, 72.0, 96.5, 468.0, 14.0)], $report->anchors);
    }

    public function testCheckWithoutAnchorsHasNone(): void
    {
        $transport = new FakeTransport(self::json(['ok' => true, 'pageCount' => 1, 'pages' => [], 'diagnostics' => []]));

        self::assertSame([], self::client($transport)->check(Fixtures::invoice())->anchors);
        self::assertSame(['version', 'layout'], array_keys($transport->body()));
    }

    public function testCheckRefusesAMalformedAnchor(): void
    {
        $transport = new FakeTransport(self::json([
            'ok' => true,
            'pageCount' => 1,
            'pages' => [],
            'diagnostics' => [],
            'anchors' => [['id' => 'rent', 'page' => '1', 'x' => 0, 'y' => 0, 'width' => 0, 'height' => 0]],
        ]));

        $this->expectException(UnexpectedResponseException::class);
        $this->expectExceptionMessage('The answer has no valid "page"');

        self::client($transport)->check(Fixtures::invoice());
    }

    public function testGenerateSendsTheDocumentAndReturnsBytes(): void
    {
        $transport = new FakeTransport(self::pdf());
        $client = self::client($transport, headers: ['X-Tenant' => 'acme']);

        self::assertSame(self::PDF, $client->generate(Fixtures::invoice()));

        $request = $transport->requests[0];
        self::assertSame('POST', $request->method);
        self::assertSame('http://pressjet.test/v1/generate', $request->url);
        self::assertSame('Bearer pj_sk_test', $request->headers['Authorization']);
        self::assertSame('application/json', $request->headers['Content-Type']);
        self::assertSame('pressjet-php/' . Client::VERSION, $request->headers['User-Agent']);
        self::assertSame('acme', $request->headers['X-Tenant']);
        self::assertMatchesRegularExpression('/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/', $request->headers['X-Request-Id']);

        $body = json_decode((string) $request->body, false, 512, JSON_THROW_ON_ERROR);
        self::assertInstanceOf(\stdClass::class, $body);
        self::assertSame(1, $body->version);
        self::assertEquals(Fixtures::json('invoice.document.json'), $body->layout);
    }

    public function testEachCallGetsAFreshRequestId(): void
    {
        $transport = new FakeTransport(self::pdf(), self::pdf());
        $client = self::client($transport);

        $client->generate(Fixtures::invoice());
        $client->generate(Fixtures::invoice());

        self::assertNotSame($transport->requests[0]->headers['X-Request-Id'], $transport->requests[1]->headers['X-Request-Id']);
    }

    public function testPerCallOptionsOverrideHeadersAndTimeout(): void
    {
        $transport = new FakeTransport(self::json(['status' => 'ok', 'version' => '1.0.0']));
        $client = self::client($transport, headers: ['x-tenant' => 'acme']);

        $client->health(new RequestOptions(timeout: 5.0, headers: ['X-Tenant' => 'other', 'X-Request-Id' => 'mine']));

        $request = $transport->requests[0];
        self::assertSame('GET', $request->method);
        self::assertNull($request->body);
        self::assertArrayNotHasKey('Content-Type', $request->headers);
        self::assertArrayNotHasKey('x-tenant', $request->headers);
        self::assertSame('other', $request->headers['X-Tenant']);
        self::assertSame('mine', $request->headers['X-Request-Id']);
        self::assertLessThanOrEqual(5.0, $request->timeout);
    }

    public function testRetriesRetryableStatusesWithBackoff(): void
    {
        $transport = new FakeTransport(
            self::problem(503, 'server_busy', 'Server busy'),
            self::problem(502, 'internal_error', 'Bad gateway'),
            self::pdf(),
        );
        $client = self::client($transport);

        self::assertSame(self::PDF, $client->generate(Fixtures::invoice()));
        self::assertCount(3, $transport->requests);
        self::assertCount(2, $client->sleeps);
        self::assertEqualsWithDelta(0.5, $client->sleeps[0], 0.125);
        self::assertEqualsWithDelta(1.0, $client->sleeps[1], 0.25);
        $ids = array_map(
            static fn (Request $request): string => $request->headers['X-Request-Id'],
            $transport->requests,
        );
        self::assertCount(3, array_unique($ids));
    }

    public function testRetryAfterIsHonored(): void
    {
        $transport = new FakeTransport(
            self::problem(429, 'rate_limited', 'Too many requests', headers: ['Retry-After' => '3']),
            self::pdf(),
        );
        $client = self::client($transport);

        $client->generate(Fixtures::invoice());

        self::assertSame([3.0], $client->sleeps);
    }

    public function testRetryAfterPastTheTimeoutIsNotAwaited(): void
    {
        $transport = new FakeTransport(
            self::problem(503, 'server_busy', 'Server busy', headers: ['Retry-After' => '120']),
            self::pdf(),
        );
        $client = self::client($transport, timeout: 10.0);

        try {
            $client->generate(Fixtures::invoice());
            self::fail('Expected an ApiException');
        } catch (ApiException $error) {
            self::assertSame(120, $error->retryAfter);
            self::assertTrue($error->is(ErrorCode::ServerBusy));
        }

        self::assertCount(1, $transport->requests);
        self::assertSame([], $client->sleeps);
    }

    public function testGivesUpAfterMaxRetries(): void
    {
        $transport = new FakeTransport(
            self::problem(503, 'server_busy', 'Busy'),
            self::problem(503, 'server_busy', 'Busy'),
            self::problem(503, 'server_busy', 'Busy'),
        );
        $client = self::client($transport);

        $this->expectException(ApiException::class);

        try {
            $client->generate(Fixtures::invoice());
        } finally {
            self::assertCount(3, $transport->requests);
        self::assertNotSame($transport->requests[0]->headers['X-Request-Id'], $transport->requests[1]->headers['X-Request-Id']);
        }
    }

    public function testRefusalsThatAreNotRetryableFailAtOnce(): void
    {
        $transport = new FakeTransport(self::problem(
            422,
            'invalid_document',
            'Invalid document',
            detail: '/children/0/properties/size: not one of LETTER, A4',
            requestId: 'req-1',
        ));
        $client = self::client($transport);

        try {
            $client->generate(Fixtures::invoice());
            self::fail('Expected an ApiException');
        } catch (ApiException $error) {
            self::assertSame(422, $error->status);
            self::assertSame(422, $error->getCode());
            self::assertSame('invalid_document', $error->errorCode);
            self::assertSame(ErrorCode::InvalidDocument, $error->errorCodeEnum());
            self::assertSame('Invalid document', $error->title);
            self::assertSame('/children/0/properties/size: not one of LETTER, A4', $error->detail);
            self::assertSame('req-1', $error->requestId);
            self::assertNull($error->retryAfter);
            self::assertSame(
                'Invalid document: /children/0/properties/size: not one of LETTER, A4 (invalid_document, request req-1)',
                $error->getMessage(),
            );
        }

        self::assertCount(1, $transport->requests);
        self::assertSame([], $client->sleeps);
    }

    public function testMessageWithoutDetail(): void
    {
        $transport = new FakeTransport(self::problem(401, 'unauthorized', 'Unauthorized', requestId: 'r2'));

        $this->expectExceptionMessage('Unauthorized (unauthorized, request r2)');

        self::client($transport)->generate(Fixtures::invoice());
    }

    public function testAnswerThatIsNotAProblemUsesHttpStatusCode(): void
    {
        $transport = new FakeTransport(new Response(500, ['Content-Type' => 'text/html', 'X-Request-Id' => 'abc'], '<h1>oops</h1>'));

        try {
            self::client($transport)->generate(Fixtures::invoice());
            self::fail('Expected an ApiException');
        } catch (ApiException $error) {
            self::assertSame('http_500', $error->errorCode);
            self::assertSame(500, $error->status);
            self::assertSame('abc', $error->requestId);
            self::assertNull($error->errorCodeEnum());
            self::assertSame('HTTP 500 (http_500, request abc)', $error->getMessage());
        }
    }

    public function testConnectionFailuresAreRetried(): void
    {
        $transport = new FakeTransport(new ConnectionException('refused', 7), self::pdf());
        $client = self::client($transport);

        self::assertSame(self::PDF, $client->generate(Fixtures::invoice()));
        self::assertCount(1, $client->sleeps);
    }

    public function testConnectionFailureIsThrownAfterRetries(): void
    {
        $failure = new ConnectionException('refused', 7);
        $client = self::client(new FakeTransport($failure, $failure, $failure));

        try {
            $client->generate(Fixtures::invoice());
            self::fail('Expected a ConnectionException');
        } catch (ConnectionException $error) {
            self::assertSame($failure, $error);
        }

        self::assertCount(2, $client->sleeps);
    }

    public function testTransportTimeoutIsNotRetried(): void
    {
        $cause = new TimeoutException('timed out', 28);
        $client = self::client(new FakeTransport($cause, self::pdf()));

        try {
            $client->generate(Fixtures::invoice());
            self::fail('Expected a TimeoutException');
        } catch (TimeoutException $error) {
            self::assertSame($cause, $error->getPrevious());
        }

        self::assertSame([], $client->sleeps);
    }

    public function testResponsesLargerThanTheLimitFail(): void
    {
        $transport = new FakeTransport(new Response(200, [], str_repeat('x', 11)));
        $client = self::client($transport, maxResponseBytes: 10);

        $this->expectException(ResponseTooLargeException::class);

        $client->generate(Fixtures::invoice());
    }

    public function testTheLimitReachesTheTransport(): void
    {
        $transport = new FakeTransport(self::pdf());
        self::client($transport, maxResponseBytes: 1024)->generate(Fixtures::invoice());

        self::assertSame(1024, $transport->requests[0]->maxResponseBytes);
    }

    public function testPreviewDecodesThePdfAndImages(): void
    {
        $png = "\x89PNG\r\n\x1a\nimage";
        $transport = new FakeTransport(self::json([
            'pdfBase64' => base64_encode(self::PDF),
            'totalPages' => 2,
            'pages' => [['pageNumber' => 1, 'width' => 744, 'height' => 1052, 'dataUrl' => 'data:image/png;base64,' . base64_encode($png)]],
        ]));
        $client = self::client($transport);

        $preview = $client->preview(Fixtures::invoice(), ['maximumPages' => 1]);

        self::assertSame(self::PDF, $preview->pdf);
        self::assertSame(2, $preview->totalPages);
        self::assertCount(1, $preview->pages);
        self::assertSame($png, $preview->pages[0]->png);
        self::assertSame(744, $preview->pages[0]->width);
        self::assertSame(['maximumPages' => 1], $transport->body()['options']);
    }

    public function testPreviewOptionsDefaultToAnEmptyObject(): void
    {
        $transport = new FakeTransport(self::json(['pdfBase64' => '', 'totalPages' => 1, 'pages' => []]));

        self::client($transport)->preview(Fixtures::invoice());

        self::assertStringContainsString('"options":{}', (string) $transport->requests[0]->body);
    }

    public function testCheckReadsALayoutReportAndSendsTheDocumentAsItIs(): void
    {
        $transport = new FakeTransport(self::json([
            'ok' => false,
            'pageCount' => 1,
            'pages' => [['number' => 1, 'width' => 595.3, 'height' => 841.9, 'filled' => 0.4]],
            'diagnostics' => [
                ['code' => 'missing_glyph', 'severity' => 'error', 'pointer' => '/children/0', 'page' => 1,
                    'message' => 'no glyph', 'fix' => 'Replace them.', 'characters' => ['U+4E2D'], 'count' => 1],
                ['code' => 'word_broken', 'severity' => 'warning', 'pointer' => '/children/1', 'page' => 1,
                    'message' => 'broken', 'fix' => 'Widen it.', 'lines' => 2, 'width' => 30],
                ['code' => 'outside_page', 'severity' => 'error', 'pointer' => '/children/2', 'page' => 1,
                    'message' => 'cut off', 'fix' => 'Make it fit.', 'overflow' => ['right' => 12.5]],
            ],
            'dropped' => 4,
        ]));
        $loose = ['type' => 'document', 'children' => []];

        $report = self::client($transport)->check($loose);

        self::assertSame('/v1/check', parse_url($transport->requests[0]->url, PHP_URL_PATH));
        self::assertSame(['version' => 1, 'layout' => $loose], $transport->body());
        self::assertFalse($report->ok);
        self::assertSame([1, 4], [$report->pageCount, $report->dropped]);
        self::assertEquals([new CheckedPage(1, 595.3, 841.9, 0.4)], $report->pages);
        [$glyph, $broken, $outside] = $report->diagnostics;
        self::assertTrue($glyph->is(DiagnosticCode::MissingGlyph));
        self::assertSame(['U+4E2D'], $glyph->characters);
        self::assertSame(1, $glyph->count);
        self::assertSame([2, 30.0], [$broken->lines, $broken->width]);
        self::assertSame(['right' => 12.5], $outside->overflow);
        self::assertCount(2, $report->errors());
    }

    public function testCheckRefusesAnAnswerThatIsNotALayoutReport(): void
    {
        $transport = new FakeTransport(self::json(['pageCount' => 0, 'pages' => [], 'diagnostics' => []]));

        $this->expectException(UnexpectedResponseException::class);

        self::client($transport)->check(Fixtures::invoice());
    }

    public function testMalformedAnswerThrows(): void
    {
        $transport = new FakeTransport(self::json(['totalPages' => 'two', 'pages' => []]));

        $this->expectException(UnexpectedResponseException::class);

        self::client($transport)->rasterize(self::PDF);
    }

    public function testBinaryInputsAreEncodedAndBase64PassesThrough(): void
    {
        $transport = new FakeTransport(self::pdf(), self::pdf(), self::json(['totalPages' => 1, 'pages' => []]));
        $client = self::client($transport);

        $client->merge([self::PDF, new Base64('data:application/pdf;base64,AAAA')]);
        $client->draw(Fixtures::terms(), [self::PDF]);
        $client->rasterize(Base64::encode(self::PDF), ['mimeType' => 'application/pdf']);

        self::assertSame([base64_encode(self::PDF), 'data:application/pdf;base64,AAAA'], $transport->body(0)['pdfs']);
        self::assertSame([base64_encode(self::PDF)], $transport->body(1)['appendPdfs']);
        self::assertSame(base64_encode(self::PDF), $transport->body(2)['bytes']);
    }

    public function testOverlaySendsThePdfAndItsMarks(): void
    {
        $transport = new FakeTransport(self::pdf());
        $mark = ['pages' => 'all', 'width' => 300, 'height' => 80, 'content' => text([], 'VOIDED')];

        self::client($transport)->overlay(self::PDF, [$mark]);

        self::assertSame('http://pressjet.test/v1/overlay', $transport->requests[0]->url);
        self::assertSame(base64_encode(self::PDF), $transport->body()['pdf']);
        self::assertSame(
            [['pages' => 'all', 'width' => 300, 'height' => 80, 'content' => ['type' => 'text', 'properties' => [], 'children' => ['VOIDED']]]],
            $transport->body()['marks'],
        );
        self::assertArrayNotHasKey('fonts', $transport->body());
    }

    public function testDrawWithoutAppendedPdfsOmitsTheField(): void
    {
        $transport = new FakeTransport(self::pdf());

        self::client($transport)->draw(['page' => ['width' => 100, 'height' => 100, 'margin' => 10], 'defaults' => ['size' => 10, 'gap' => 2], 'commands' => []]);

        self::assertArrayNotHasKey('appendPdfs', $transport->body());
        self::assertSame('http://pressjet.test/v1/draw', $transport->requests[0]->url);
    }

    public function testSignSendsTheTimeInUtc(): void
    {
        $transport = new FakeTransport(self::pdf());
        $time = new \DateTimeImmutable('2026-03-01T10:30:00+02:00');

        self::client($transport)->sign(self::PDF, 'Ada Lovelace', 'Approved', $time);

        self::assertSame([
            'version' => 1,
            'pdf' => base64_encode(self::PDF),
            'signature' => ['name' => 'Ada Lovelace', 'reason' => 'Approved', 'signingTime' => '2026-03-01T08:30:00Z'],
        ], $transport->body());
    }

    public function testSignOmitsTheTimeWhenNull(): void
    {
        $transport = new FakeTransport(self::pdf());

        self::client($transport)->sign(self::PDF, 'Ada Lovelace', 'Approved');

        self::assertSame([
            'version' => 1,
            'pdf' => base64_encode(self::PDF),
            'signature' => ['name' => 'Ada Lovelace', 'reason' => 'Approved'],
        ], $transport->body());
    }

    public function testSignSendsPadesOptions(): void
    {
        $transport = new FakeTransport(self::pdf());
        $time = new \DateTimeImmutable('2026-03-01T08:30:00Z');

        self::client($transport)->sign(
            self::PDF,
            'Ada Lovelace',
            'Approved',
            $time,
            certify: 2,
            level: 'B-LTA',
            visible: ['page' => 1, 'rect' => [72, 72, 272, 132]],
            lock: ['action' => 'all'],
            digest: 'SHA-384',
        );

        self::assertSame([
            'name' => 'Ada Lovelace',
            'reason' => 'Approved',
            'signingTime' => '2026-03-01T08:30:00Z',
            'certify' => 2,
            'level' => 'B-LTA',
            'visible' => ['page' => 1, 'rect' => [72, 72, 272, 132]],
            'lock' => ['action' => 'all'],
            'digest' => 'SHA-384',
        ], $transport->body()['signature']);

        $this->expectException(\InvalidArgumentException::class);
        self::client($transport)->sign(self::PDF, 'A', 'B', $time, certify: 4);
    }

    public function testEditAndReadText(): void
    {
        $pages = [['page' => 1, 'width' => 612, 'height' => 792, 'unreadableText' => false, 'blocks' => []]];
        $transport = new FakeTransport(self::pdf(), self::json(['version' => 1, 'pages' => $pages]), self::json(['pages' => [[]]]));
        $client = self::client($transport);
        $edits = [['page' => 1, 'find' => 'Draft', 'replace' => 'Final', 'all' => true]];

        self::assertSame(self::PDF, $client->editText(self::PDF, $edits, 'substitute'));
        self::assertSame($pages, $client->readText(self::PDF, [1]));
        self::assertSame('http://pressjet.test/v1/edit-text', $transport->requests[0]->url);
        self::assertSame($edits, $transport->body()['edits']);
        self::assertSame('substitute', $transport->body()['onMissingGlyph']);
        self::assertSame('http://pressjet.test/v1/read-text', $transport->requests[1]->url);
        self::assertSame(['pages' => [1]], $transport->body(1)['options']);

        $this->expectException(UnexpectedResponseException::class);
        $client->readText(self::PDF);
    }

    public function testValidateSignaturesAndEncrypt(): void
    {
        $report = [
            'valid' => false,
            'validationTime' => '2026-03-01T08:30:00Z',
            'signatures' => [['field' => 'Signature1', 'kind' => 'signature', 'indication' => 'FAILED', 'level' => null, 'errors' => ['tampered'], 'warnings' => []]],
        ];
        $transport = new FakeTransport(self::json($report), self::pdf());
        $client = self::client($transport);

        self::assertSame($report, $client->validateSignatures(self::PDF, ['PEM'], new \DateTimeImmutable('2026-03-01T08:30:00Z')));
        self::assertSame(self::PDF, $client->encrypt(self::PDF, 'owner', permissions: ['print']));
        self::assertSame('http://pressjet.test/v1/validate-signatures', $transport->requests[0]->url);
        self::assertSame('http://pressjet.test/v1/encrypt', $transport->requests[1]->url);
        self::assertSame(['ownerPassword' => 'owner', 'permissions' => ['print']], $transport->body(1)['encryption']);
    }

    public function testValidateSignaturesRefusesAMalformedReport(): void
    {
        $transport = new FakeTransport(self::json(['valid' => true, 'signatures' => 'none']));

        $this->expectException(UnexpectedResponseException::class);
        self::client($transport)->validateSignatures(self::PDF);
    }

    public function testEnvironmentFallbacks(): void
    {
        putenv('PRESSJET_API_KEY=pj_sk_env');
        putenv('PRESSJET_URL=http://env.test/');

        try {
            $transport = new FakeTransport(self::json(['status' => 'ok']));
            (new Client(transport: $transport))->health();
        } finally {
            putenv('PRESSJET_API_KEY');
            putenv('PRESSJET_URL');
        }

        self::assertSame('http://env.test/health', $transport->requests[0]->url);
        self::assertSame('Bearer pj_sk_env', $transport->requests[0]->headers['Authorization']);
    }

    public function testDefaultsWithoutEnvironment(): void
    {
        if (getenv('PRESSJET_API_KEY') !== false || getenv('PRESSJET_URL') !== false) {
            self::markTestSkipped('PRESSJET_API_KEY or PRESSJET_URL is set in this environment');
        }

        $transport = new FakeTransport(self::json(['status' => 'ok']));
        (new Client(transport: $transport))->health();

        self::assertSame('http://localhost:8080/health', $transport->requests[0]->url);
        self::assertArrayNotHasKey('Authorization', $transport->requests[0]->headers);
    }

    public function testHeaderInjectionIsRefused(): void
    {
        $this->expectException(\InvalidArgumentException::class);

        new Client(headers: ['X-Bad' => "a\r\nInjected: yes"], transport: new FakeTransport());
    }

    public function testRetryAfterAcceptsAnHttpDate(): void
    {
        $date = gmdate('D, d M Y H:i:s \G\M\T', time() + 30);

        self::assertEqualsWithDelta(30, ApiException::parseRetryAfter($date), 2);
        self::assertSame(7, ApiException::parseRetryAfter(' 7 '));
        self::assertNull(ApiException::parseRetryAfter('soon'));
        self::assertNull(ApiException::parseRetryAfter(null));
    }

    public function testCreateTicketSendsTheRequestAndReturnsTheTicket(): void
    {
        $answer = [
            'ticket' => 'pj_tk_a.b',
            'expiresAt' => 1800000000,
            'method' => 'POST',
            'path' => '/v1/templates/invoice/render',
            'body' => '{"version":1,"data":{}}',
        ];
        $transport = new FakeTransport(self::json($answer));
        $ticket = self::client($transport)->createTicket('template-render', [
            'template' => 'invoice',
            'body' => ['version' => 1, 'data' => new \stdClass()],
            'origin' => 'https://app.example.com',
            'expiresIn' => 120,
        ]);
        self::assertSame($answer, $ticket);
        $request = $transport->requests[0];
        self::assertSame('http://pressjet.test/v1/tickets', $request->url);
        self::assertSame(
            '{"version":1,"operation":"template-render","template":"invoice","body":{"version":1,"data":{}},"origin":"https://app.example.com","expiresIn":120}',
            $request->body,
        );
    }

    public function testCreateTicketSendsLinksAndSingleUse(): void
    {
        $answer = ['ticket' => 'pj_tk_a.b', 'expiresAt' => 1, 'method' => 'GET', 'path' => '/v1/tickets/x', 'url' => '/v1/tickets/pj_tk_a.b'];
        $transport = new FakeTransport(self::json($answer));
        self::client($transport)->createTicket('generate', [
            'body' => ['version' => 1, 'layout' => ['type' => 'document']],
            'link' => true,
            'singleUse' => true,
            'filename' => 'invoice.pdf',
        ]);
        self::assertSame(
            '{"version":1,"operation":"generate","body":{"version":1,"layout":{"type":"document"}},"link":true,"singleUse":true,"filename":"invoice.pdf"}',
            $transport->requests[0]->body,
        );
    }

    public function testCreateTicketRefusesWhatNoTicketCarries(): void
    {
        $transport = new FakeTransport();
        foreach ([['sign', []], ['generate', ['expiresIn' => 3601]], ['generate', ['other' => 1]]] as [$operation, $settings]) {
            try {
                self::client($transport)->createTicket($operation, $settings);
                self::fail("{$operation} was accepted");
            } catch (\InvalidArgumentException) {
            }
        }
        self::assertSame([], $transport->requests);
    }

    public function testTicketErrorsDecodeFromServerProblems(): void
    {
        $spent = ApiException::fromResponse(self::problem(409, 'ticket_used', 'Ticket already used'));
        $disabled = ApiException::fromResponse(self::problem(501, 'tickets_not_configured', 'No ticket keys'));

        self::assertSame(ErrorCode::TicketUsed, $spent->errorCodeEnum());
        self::assertSame(ErrorCode::TicketsNotConfigured, $disabled->errorCodeEnum());
    }

    /**
     * @param array<string, string> $headers
     */
    private static function client(
        FakeTransport $transport,
        float $timeout = 60.0,
        int $maxResponseBytes = Client::DEFAULT_MAX_RESPONSE_BYTES,
        array $headers = [],
    ): RecordingClient {
        return new RecordingClient(
            apiKey: 'pj_sk_test',
            baseUrl: 'http://pressjet.test/',
            timeout: $timeout,
            maxResponseBytes: $maxResponseBytes,
            headers: $headers,
            transport: $transport,
        );
    }

    private static function pdf(): Response
    {
        return new Response(200, ['Content-Type' => 'application/pdf'], self::PDF);
    }

    /**
     * @param array<string, mixed> $body
     */
    private static function json(array $body): Response
    {
        return new Response(200, ['Content-Type' => 'application/json'], json_encode($body, JSON_THROW_ON_ERROR));
    }

    /**
     * @param array<string, string> $headers
     */
    private static function problem(
        int $status,
        string $code,
        string $title,
        ?string $detail = null,
        string $requestId = 'req',
        array $headers = [],
    ): Response {
        $problem = ['type' => 'https://pressjet.dev/errors/' . $code, 'title' => $title, 'status' => $status, 'code' => $code, 'requestId' => $requestId];

        if ($detail !== null) {
            $problem['detail'] = $detail;
        }

        return new Response(
            $status,
            ['Content-Type' => 'application/problem+json'] + $headers,
            json_encode($problem, JSON_THROW_ON_ERROR),
        );
    }
}
