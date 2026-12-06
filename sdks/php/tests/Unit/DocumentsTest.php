<?php

declare(strict_types=1);

namespace Pressjet\Tests\Unit;

use PHPUnit\Framework\TestCase;
use Pressjet\Http\Response;
use Pressjet\Tests\Support\FakeTransport;
use Pressjet\Tests\Support\Fixtures;
use Pressjet\Tests\Support\RecordingClient;

final class DocumentsTest extends TestCase
{
    private const ID = 'doc_00000000000000000000000000000000';

    public function testPdfFollowsARedirectWithoutTheKey(): void
    {
        $presigned = 'https://bucket.test/doc.pdf?X-Amz-Signature=abc';
        $transport = new FakeTransport(
            new Response(302, ['Location' => $presigned], ''),
            new Response(200, ['Content-Type' => 'application/pdf'], '%PDF'),
        );

        self::assertSame('%PDF', self::client($transport)->documents()->pdf(self::ID));

        [$asked, $followed] = $transport->requests;
        self::assertSame('http://pressjet.test/v1/documents/' . self::ID . '/pdf', $asked->url);
        self::assertSame('Bearer pj_sk_test', $asked->headers['Authorization']);
        self::assertSame($presigned, $followed->url);
        $names = array_map('strtolower', array_keys($followed->headers));
        self::assertNotContains('authorization', $names);
        self::assertNotContains('x-tenant', $names);
    }

    public function testStoredRendersKeepOneIdempotencyKeyAcrossRetries(): void
    {
        $problem = json_encode(['type' => 't', 'title' => 'Busy', 'status' => 503, 'code' => 'server_busy', 'requestId' => 'r'], JSON_THROW_ON_ERROR);
        $document = json_encode([
            'id' => self::ID, 'bytes' => 4, 'sha256' => 'aa', 'pages' => 1,
            'url' => '/v1/documents/' . self::ID . '/pdf', 'createdAt' => '2026-12-05T10:00:00Z',
            'expiresAt' => null, 'metadata' => ['customer' => 'acme'],
        ], JSON_THROW_ON_ERROR);
        $transport = new FakeTransport(
            new Response(503, ['Content-Type' => 'application/problem+json'], $problem),
            new Response(201, ['Content-Type' => 'application/json'], $document),
            new Response(201, ['Content-Type' => 'application/json'], $document),
        );
        $documents = self::client($transport)->documents();

        $stored = $documents->generate(Fixtures::invoice(), ['customer' => 'acme']);
        $documents->generate(Fixtures::invoice());

        self::assertSame(['customer' => 'acme'], $stored['metadata']);
        $keys = array_map(static fn($request): string => $request->headers['Idempotency-Key'], $transport->requests);
        self::assertMatchesRegularExpression('/\A[0-9a-f]{32}\z/', $keys[0]);
        self::assertSame($keys[0], $keys[1]);
        self::assertNotSame($keys[0], $keys[2]);
        self::assertTrue($transport->body()['store']);
    }

    private static function client(FakeTransport $transport): RecordingClient
    {
        return new RecordingClient(
            apiKey: 'pj_sk_test',
            baseUrl: 'http://pressjet.test/',
            headers: ['X-Tenant' => 'acme'],
            transport: $transport,
        );
    }
}
