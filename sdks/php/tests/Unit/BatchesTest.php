<?php

declare(strict_types=1);

namespace Pressjet\Tests\Unit;

use PHPUnit\Framework\TestCase;
use Pressjet\Exception\UnexpectedResponseException;
use Pressjet\Http\Response;
use Pressjet\Tests\Support\FakeTransport;
use Pressjet\Tests\Support\RecordingClient;

final class BatchesTest extends TestCase
{
    private const ID = 'bat_00000000000000000000000000000000';
    private const DOCUMENT = 'doc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa';

    public function testRenderSendsTheRecordsAndKeepsOneKeyAcrossRetries(): void
    {
        $problem = json_encode(['type' => 't', 'title' => 'Busy', 'status' => 503, 'code' => 'server_busy', 'requestId' => 'r'], JSON_THROW_ON_ERROR);
        $transport = new FakeTransport(
            new Response(503, ['Content-Type' => 'application/problem+json'], $problem),
            self::answer(self::queued(), 202),
            self::answer(self::queued(), 202),
        );
        $batches = self::client($transport)->batches();

        $queued = $batches->render('invoice', [['number' => 'A'], ['number' => 'B']], output: 'merged', webhook: true);
        $batches->render('invoice', [[]]);

        self::assertSame(self::queued(), $queued);
        [$first, $retry, $other] = $transport->requests;
        self::assertSame('http://pressjet.test/v1/templates/invoice/batch', $first->url);
        $body = $transport->body(0);
        self::assertSame([['number' => 'A'], ['number' => 'B']], $body['records'] ?? null);
        self::assertSame('merged', $body['output'] ?? null);
        self::assertTrue($body['webhook'] ?? null);
        self::assertSame($body['idempotencyKey'] ?? null, $first->headers['Idempotency-Key']);
        self::assertSame($first->headers['Idempotency-Key'], $retry->headers['Idempotency-Key']);
        self::assertNotSame($first->headers['Idempotency-Key'], $other->headers['Idempotency-Key']);
        self::assertArrayNotHasKey('output', $transport->body(2));
    }

    public function testRenderUsesTheCallersKeyAndSendsAnObjectForAnEmptyRecord(): void
    {
        $transport = new FakeTransport(self::answer(self::queued(), 202));

        self::client($transport)->batches()->render('invoice', [[]], idempotencyKey: 'invoices-12');

        self::assertStringContainsString('"records":[{}]', $transport->requests[0]->body ?? '');
        self::assertSame('invoices-12', $transport->requests[0]->headers['Idempotency-Key']);
    }

    public function testBadInputIsRefusedBeforeAnythingIsSent(): void
    {
        $transport = new FakeTransport(self::answer(self::queued()));
        $batches = self::client($transport)->batches();

        foreach ([
            static fn() => $batches->render('Bad Id', [[]]),
            static fn() => $batches->render('invoice', []),
            static fn() => $batches->render('invoice', array_fill(0, 10001, [])),
            static fn() => $batches->render('invoice', [[]], output: 'zip'),
            static fn() => $batches->get('bat_short'),
        ] as $call) {
            try {
                $call();
                self::fail('The call was sent');
            } catch (\InvalidArgumentException) {
                self::addToAssertionCount(1);
            }
        }

        self::assertSame([], $transport->requests);
    }

    public function testGetReadsProgressFailedRecordsAndDocuments(): void
    {
        $transport = new FakeTransport(
            self::answer([
                'id' => self::ID, 'state' => 'partial', 'output' => 'files', 'total' => 3, 'succeeded' => 2,
                'failed' => 1, 'errors' => [['index' => 1, 'code' => 'invalid_document', 'detail' => 'bad data']],
                'documents' => [self::DOCUMENT, self::DOCUMENT], 'url' => '/v1/batches/' . self::ID,
                'createdAt' => '2026-12-06T10:00:00Z', 'finishedAt' => '2026-12-06T10:00:05Z',
            ]),
            self::answer(['id' => self::ID, 'state' => 'weird']),
        );
        $batches = self::client($transport)->batches();

        $batch = $batches->get(self::ID);

        self::assertSame('http://pressjet.test/v1/batches/' . self::ID, $transport->requests[0]->url);
        self::assertSame('partial', $batch['state']);
        self::assertSame([['index' => 1, 'code' => 'invalid_document', 'detail' => 'bad data']], $batch['errors']);
        self::assertSame([self::DOCUMENT, self::DOCUMENT], $batch['documents'] ?? null);
        self::assertArrayNotHasKey('merged', $batch);

        $this->expectException(UnexpectedResponseException::class);
        $batches->get(self::ID);
    }

    /**
     * @return array<string, mixed>
     */
    private static function queued(): array
    {
        return ['id' => self::ID, 'state' => 'running', 'total' => 2, 'output' => 'merged', 'url' => '/v1/batches/' . self::ID];
    }

    /**
     * @param array<string, mixed> $value
     */
    private static function answer(array $value, int $status = 200): Response
    {
        return new Response($status, ['Content-Type' => 'application/json'], json_encode($value, JSON_THROW_ON_ERROR));
    }

    private static function client(FakeTransport $transport): RecordingClient
    {
        return new RecordingClient(apiKey: 'pj_sk_test', baseUrl: 'http://pressjet.test/', transport: $transport);
    }
}
