<?php

declare(strict_types=1);

namespace Pressjet\Tests\Integration;

use PHPUnit\Framework\TestCase;
use Pressjet\Client;
use Pressjet\Diagnostic;
use Pressjet\DiagnosticCode;
use Pressjet\ErrorCode;
use Pressjet\Exception\ApiException;
use Pressjet\Exception\ResponseTooLargeException;
use Pressjet\Tests\Support\Fixtures;

use function Pressjet\barcode;
use function Pressjet\document;
use function Pressjet\page;
use function Pressjet\text;
use function Pressjet\view;

/**
 * Runs against a real server when PRESSJET_TEST_URL and PRESSJET_TEST_API_KEY are set
 * (see scripts/test-server.sh).
 */
final class ServerTest extends TestCase
{
    private const FIXTURES = __DIR__ . '/../../../../spec/fixtures/';

    private static string $url;
    private static string $apiKey;

    protected function setUp(): void
    {
        $url = getenv('PRESSJET_TEST_URL');
        $apiKey = getenv('PRESSJET_TEST_API_KEY');

        if (!is_string($url) || $url === '' || !is_string($apiKey) || $apiKey === '') {
            self::markTestSkipped('Set PRESSJET_TEST_URL and PRESSJET_TEST_API_KEY to run integration tests');
        }

        self::$url = $url;
        self::$apiKey = $apiKey;
    }

    public function testHealth(): void
    {
        $health = self::client()->health();

        self::assertSame('ok', $health['status']);
        self::assertIsString($health['version']);
    }

    public function testInfo(): void
    {
        $info = self::client()->info();

        self::assertSame('pressjet', $info['name']);
        self::assertIsArray($info['operations']);
        self::assertContains('generate', $info['operations']);
        self::assertContains('verify', $info['operations']);
        self::assertArrayHasKey('verificationKey', $info);
        self::assertTrue($info['verificationKey'] === null || is_string($info['verificationKey']));
    }

    public function testGenerate(): void
    {
        $pdf = self::client()->generate(Fixtures::invoice());

        self::assertStringStartsWith('%PDF-', $pdf);
    }

    public function testPreview(): void
    {
        $preview = self::client()->preview(Fixtures::invoice(), ['scale' => 0.5]);

        self::assertStringStartsWith('%PDF-', $preview->pdf);
        self::assertSame(2, $preview->totalPages);
        self::assertCount(2, $preview->pages);
        self::assertSame(1, $preview->pages[0]->pageNumber);
        self::assertStringStartsWith("\x89PNG\r\n\x1a\n", $preview->pages[0]->png);
        self::assertGreaterThan(0, $preview->pages[0]->width);
        self::assertGreaterThan(0, $preview->pages[0]->height);
    }

    public function testCheck(): void
    {
        $client = self::client();

        self::assertTrue($client->check(Fixtures::invoice())->ok);

        $expected = self::fixture('defects.report.json');
        $document = json_decode((string) file_get_contents(self::FIXTURES . 'defects.document.json'), false, 64, JSON_THROW_ON_ERROR);
        self::assertInstanceOf(\stdClass::class, $document);
        $report = $client->check($document);
        $diagnostics = is_array($expected['diagnostics'] ?? null) ? $expected['diagnostics'] : [];

        self::assertSame($expected['ok'] ?? null, $report->ok);
        self::assertSame($expected['pageCount'] ?? null, $report->pageCount);
        self::assertSame(
            array_map(static fn (mixed $entry): array => is_array($entry) ? [$entry['code'] ?? null, $entry['pointer'] ?? null] : [], $diagnostics),
            array_map(static fn (Diagnostic $entry): array => [$entry->code, $entry->pointer], $report->diagnostics),
        );
    }

    public function testCheckListsAnchors(): void
    {
        $lease = json_decode((string) file_get_contents(self::FIXTURES . 'lease.document.json'), false, 512, JSON_THROW_ON_ERROR);
        self::assertInstanceOf(\stdClass::class, $lease);

        $report = self::client()->check($lease);

        self::assertGreaterThan(0, $report->pageCount);
        self::assertNotSame([], $report->anchors);
        self::assertGreaterThanOrEqual(1, $report->anchors[0]->page);
    }

    public function testCheckHtml(): void
    {
        $report = self::client()->checkHtml('<h1>Lease</h1><script>alert(1)</script>', ['lang' => 'en']);
        $codes = array_map(static fn (Diagnostic $entry): string => $entry->code, $report->diagnostics);

        self::assertGreaterThan(0, $report->pageCount);
        self::assertContains(DiagnosticCode::IgnoredHtml->value, $codes);
    }

    public function testGenerateBarcodesWithAVerificationCode(): void
    {
        $document = document(
            ['title' => 'Lease', 'verification' => ['id' => 'OH-2026-0417', 'position' => 'bottom-left', 'size' => 54]],
            page(
                ['size' => 'LETTER', 'style' => ['padding' => 72]],
                view(
                    ['style' => ['flexDirection' => 'row', 'gap' => 24]],
                    barcode('qr', 'https://verify.example/lease/OH-2026-0417', 'Q', style: ['width' => 90]),
                    barcode('pdf417', 'OH-2026-0417|{pageNumber}/{totalPages}', 3, columns: 6, style: ['width' => 200, 'height' => 60]),
                    barcode('code128', 'OH-2026-0417', style: ['width' => 180, 'height' => 40]),
                ),
                text([], 'The Tenant shall pay the Rent on the first day of each month.'),
            ),
        );

        self::assertStringStartsWith('%PDF-', self::client()->generate($document));
    }

    public function testCheckTheVerifiedFixture(): void
    {
        $verified = json_decode((string) file_get_contents(self::FIXTURES . 'verified.document.json'), false, 512, JSON_THROW_ON_ERROR);
        self::assertInstanceOf(\stdClass::class, $verified);

        $report = self::client()->check($verified);

        self::assertSame(1, $report->pageCount);
        self::assertSame([], $report->errors());
    }

    public function testHtmlWithAVerificationCode(): void
    {
        $pdf = self::client()->html('<h1>Lease</h1><p>Rent is due monthly.</p>', [
            'verification' => ['id' => 'OH-2026-0417', 'format' => 'datamatrix'],
        ]);

        self::assertStringStartsWith('%PDF-', $pdf);
    }

    public function testVerifyReadsAWellFormedCode(): void
    {
        $answer = self::client()->verify('PJV1:OH-2026-0417:QY7VmyuA4Q_ang5sqG8xaA:3/12');

        self::assertTrue($answer->valid);
        self::assertSame(['OH-2026-0417', 'QY7VmyuA4Q_ang5sqG8xaA', 3, 12], [$answer->id, $answer->digest, $answer->page, $answer->totalPages]);
        self::assertSame('absent', $answer->signature);
        self::assertNull($answer->documentMatches);
    }

    public function testVerifyComparesTheDigestWithTheLayout(): void
    {
        $verified = json_decode((string) file_get_contents(self::FIXTURES . 'verified.document.json'), false, 512, JSON_THROW_ON_ERROR);
        self::assertInstanceOf(\stdClass::class, $verified);

        $answer = self::client()->verify('PJV1:OH-2026-0417:QY7VmyuA4Q_ang5sqG8xaA:1/1', layout: $verified);

        self::assertFalse($answer->valid);
        self::assertFalse($answer->documentMatches);
    }

    public function testVerifyAnswersTextThatIsNotACode(): void
    {
        $answer = self::client()->verify('hello');

        self::assertFalse($answer->valid);
        self::assertIsString($answer->reason);
        self::assertNull($answer->id);
    }

    /**
     * @return array<mixed>
     */
    private static function fixture(string $name): array
    {
        $decoded = json_decode((string) file_get_contents(self::FIXTURES . $name), true, 64, JSON_THROW_ON_ERROR);

        return is_array($decoded) ? $decoded : [];
    }

    public function testDrawWithAppendedPdf(): void
    {
        $client = self::client();
        $appended = $client->generate(Fixtures::invoice());

        $pdf = $client->draw(Fixtures::terms(), [$appended]);

        self::assertStringStartsWith('%PDF-', $pdf);
        self::assertSame(4, $client->rasterize($pdf, ['scale' => 0.25, 'maximumPages' => 1])->totalPages);
    }

    public function testDrawFromTheFixtureArray(): void
    {
        $flow = json_decode((string) file_get_contents(Fixtures::path('terms.flow.json')), true, 64, JSON_THROW_ON_ERROR);
        self::assertIsArray($flow);

        /** @var array<string, mixed> $flow */
        self::assertStringStartsWith('%PDF-', self::client()->draw($flow));
    }

    public function testOverlay(): void
    {
        $client = self::client();
        $invoice = $client->generate(Fixtures::invoice());
        $mark = ['pages' => 'all', 'width' => 300, 'height' => 80, 'content' => text([], 'VOIDED')];

        self::assertStringStartsWith('%PDF-', $client->overlay($invoice, [$mark]));
    }

    public function testMerge(): void
    {
        $client = self::client();
        $invoice = $client->generate(Fixtures::invoice());
        $terms = $client->draw(Fixtures::terms());

        $merged = $client->merge([$invoice, $terms]);

        self::assertStringStartsWith('%PDF-', $merged);
        self::assertSame(4, $client->rasterize($merged, ['scale' => 0.25, 'maximumPages' => 1])->totalPages);
    }

    public function testRasterizePdf(): void
    {
        $client = self::client();
        $raster = $client->rasterize($client->generate(Fixtures::invoice()), ['scale' => 0.5]);

        self::assertSame(2, $raster->totalPages);
        self::assertCount(2, $raster->pages);
        self::assertStringStartsWith("\x89PNG", $raster->pages[1]->png);
        self::assertSame(2, $raster->pages[1]->pageNumber);
    }

    public function testRasterizeImage(): void
    {
        $raster = self::client()->rasterize(Fixtures::logo(), ['mimeType' => 'image/png']);

        self::assertSame(1, $raster->totalPages);
        self::assertStringStartsWith("\x89PNG", $raster->pages[0]->png);
    }

    public function testSign(): void
    {
        $client = self::client();
        $pdf = $client->generate(Fixtures::invoice());

        $signed = $client->sign($pdf, 'Pressjet SDK', 'Integration test', new \DateTimeImmutable());

        self::assertStringStartsWith('%PDF-', $signed);
        self::assertStringContainsString('/ByteRange', $signed);
        self::assertGreaterThan(strlen($pdf), strlen($signed));
    }

    public function testInvalidDocumentNamesAJsonPointer(): void
    {
        $document = document([], page(['size' => 'B5'], text([], 'Hello')));

        try {
            self::client()->generate($document);
            self::fail('Expected an invalid_document refusal');
        } catch (ApiException $error) {
            self::assertTrue($error->is(ErrorCode::InvalidDocument), $error->getMessage());
            self::assertSame(422, $error->status);
            self::assertStringContainsString('/children/', (string) $error->detail);
            self::assertNotNull($error->requestId);
        }
    }

    public function testSigning(): void
    {
        $client = self::client();
        $operations = $client->info()['operations'] ?? [];

        if (!is_array($operations) || !in_array('signing', $operations, true)) {
            self::markTestSkipped('The server does not list signing');
        }

        $signing = $client->signing();
        $revision = $signing->preparePdf($client->generate(Fixtures::invoice()), [
            ['role' => 'cliente', 'mark' => 'signature', 'page' => 1, 'x' => 72, 'y' => 600, 'width' => 180, 'height' => 48],
        ]);
        $opened = $signing->open($revision, ['ana@example.test']);
        $token = null;

        foreach ($opened['effects'] as $effect) {
            if ($effect['kind'] === 'invite') {
                $token = $effect['token'] ?? null;
            }
        }

        self::assertIsString($token, 'the invitation effect carries a token');
        $view = $signing->view($opened['envelope'], $token);

        self::assertSame('open', $view['status']);
        self::assertSame('cliente', $view['role']);
    }

    public function testUnauthorized(): void
    {
        $client = new Client(apiKey: 'pj_sk_wrong_0000000000000000000000000000', baseUrl: self::$url);

        try {
            $client->generate(Fixtures::invoice());
            self::fail('Expected an unauthorized refusal');
        } catch (ApiException $error) {
            self::assertSame(401, $error->status);
            self::assertTrue($error->is(ErrorCode::Unauthorized), $error->getMessage());
        }
    }

    public function testStoredDocument(): void
    {
        $documents = self::client()->documents();

        try {
            $stored = $documents->generate(Fixtures::invoice(), ['customer' => 'acme']);
        } catch (ApiException $error) {
            if ($error->is(ErrorCode::StorageUnavailable)) {
                self::markTestSkipped('The server has no database for documents');
            }
            throw $error;
        }

        self::assertMatchesRegularExpression('/\Adoc_[0-9a-f]{32}\z/', $stored['id']);
        self::assertSame(['customer' => 'acme'], $stored['metadata']);
        self::assertSame($stored, $documents->get($stored['id']));

        $pdf = $documents->pdf($stored['id']);
        self::assertSame($stored['bytes'], strlen($pdf));
        self::assertSame($stored['sha256'], hash('sha256', $pdf));

        $documents->delete($stored['id']);

        try {
            $documents->get($stored['id']);
            self::fail('Expected the deleted document to be gone');
        } catch (ApiException $error) {
            self::assertSame(404, $error->status);
            self::assertTrue($error->is(ErrorCode::NotFound), $error->getMessage());
        }
    }

    public function testMaxResponseBytes(): void
    {
        $client = new Client(apiKey: self::$apiKey, baseUrl: self::$url, maxResponseBytes: 256);

        $this->expectException(ResponseTooLargeException::class);

        $client->generate(Fixtures::invoice());
    }

    private static function client(): Client
    {
        return new Client(apiKey: self::$apiKey, baseUrl: self::$url, timeout: 30.0);
    }
}
