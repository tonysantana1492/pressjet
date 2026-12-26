<?php

declare(strict_types=1);

namespace Pressjet;

use Pressjet\Exception\ApiException;
use Pressjet\Exception\ConnectionException;
use Pressjet\Exception\PressjetException;
use Pressjet\Exception\ResponseTooLargeException;
use Pressjet\Exception\TimeoutException;
use Pressjet\Exception\UnexpectedResponseException;
use Pressjet\Http\CurlTransport;
use Pressjet\Http\Request;
use Pressjet\Http\Response;
use Pressjet\Http\Transport;
use Pressjet\Internal\Time;

/**
 * Talks to a Pressjet server (`spec/openapi.yaml`).
 *
 * ```php
 * $pressjet = new Client(apiKey: 'pj_sk_...', baseUrl: 'https://pdf.example.com');
 * $pdf = $pressjet->generate($document);
 * ```
 *
 * Every operation is safe to retry, so the client retries 429, 502, 503 and 504 answers and
 * connection failures, waiting for `Retry-After` when the server sends it and otherwise
 * backing off from 0.5 s, doubling each time with ±25% jitter, capped at 8 s, and never past
 * the timeout.
 *
 * @phpstan-import-type AssociatedFile from Document
 * @phpstan-import-type VerificationSettings from Document
 * @phpstan-type RasterOptions array{
 *     scale?: int|float,
 *     maximumPages?: int,
 *     maximumInputPixels?: int,
 *     mimeType?: 'application/pdf'|'image/png'|'image/jpeg'|'image/webp',
 *     maximumImageDimension?: int|float,
 * }
 * @phpstan-type Font array{
 *     family?: string,
 *     weight?: int|float,
 *     style?: 'normal'|'italic'|'oblique',
 *     src: string|Base64,
 * }
 * @phpstan-type OverlayMark array{
 *     pages: 'all'|list<int>,
 *     x?: int|float,
 *     y?: int|float,
 *     width: int|float,
 *     height: int|float,
 *     content: Node,
 * }
 * @phpstan-type TextEdit array{
 *     page: int,
 *     find: string,
 *     replace: string,
 *     occurrence?: int,
 *     all?: bool,
 *     block?: int,
 *     align?: 'auto'|'left'|'right'|'center',
 * }
 * @phpstan-type HtmlSettings array{
 *     stylesheets?: list<string>,
 *     images?: array<string, string|Base64>,
 *     options?: array<string, mixed>,
 *     fetch?: bool,
 *     assets?: array<string, string>,
 *     onMissingResource?: 'error'|'browser'|'omit',
 *     pagination?: 'smart'|'chromium',
 *     forms?: 'static'|'fillable',
 *     omitImages?: list<string>,
 *     profile?: 'standard'|'pdf-ua-1'|'pdf-ua-2'|'pdf-a-2b'|'pdf-a-3b'|'pdf-a-4'|'pdf-a-4f',
 *     conformance?: 'pdf-a-2b'|'pdf-a-3b'|'pdf-a-4'|'pdf-a-4f'|'pdf-ua-1'|'pdf-ua-2'|list<'pdf-a-2b'|'pdf-a-3b'|'pdf-a-4'|'pdf-a-4f'|'pdf-ua-1'|'pdf-ua-2'>,
 *     facturX?: string,
 *     associatedFiles?: list<AssociatedFile>,
 *     created?: string|\DateTimeInterface,
 *     lang?: string,
 *     fontFamily?: string,
 *     fonts?: list<Font>,
 *     engine?: 'native'|'reference',
 *     verification?: VerificationSettings,
 * }
 * @phpstan-type HtmlCheckSettings array{
 *     compat?: bool,
 *     stylesheets?: list<string>,
 *     images?: array<string, string|Base64>,
 *     options?: array<string, mixed>,
 *     fetch?: bool,
 *     assets?: array<string, string>,
 *     onMissingResource?: 'error'|'browser'|'omit',
 *     pagination?: 'smart'|'chromium',
 *     forms?: 'static'|'fillable',
 *     omitImages?: list<string>,
 *     profile?: 'standard'|'pdf-ua-1'|'pdf-ua-2'|'pdf-a-2b'|'pdf-a-3b'|'pdf-a-4'|'pdf-a-4f',
 *     conformance?: 'pdf-a-2b'|'pdf-a-3b'|'pdf-a-4'|'pdf-a-4f'|'pdf-ua-1'|'pdf-ua-2'|list<'pdf-a-2b'|'pdf-a-3b'|'pdf-a-4'|'pdf-a-4f'|'pdf-ua-1'|'pdf-ua-2'>,
 *     facturX?: string,
 *     associatedFiles?: list<AssociatedFile>,
 *     created?: string|\DateTimeInterface,
 *     lang?: string,
 *     fontFamily?: string,
 *     fonts?: list<Font>,
 * }
 */
class Client
{
    public const VERSION = '0.2.5';
    public const DEFAULT_BASE_URL = 'http://localhost:8080';
    public const DEFAULT_TIMEOUT = 60.0;
    public const DEFAULT_MAX_RETRIES = 2;
    public const DEFAULT_MAX_RESPONSE_BYTES = 128 * 1024 * 1024;

    private const PROTOCOL_VERSION = 1;

    /** The operations a render ticket may carry. */

    public const TICKET_OPERATIONS = ['generate', 'html', 'preview', 'check', 'template-render', 'job-pdf'];
    private const RETRYABLE_STATUSES = [429, 502, 503, 504];
    private const BACKOFF_BASE = 0.5;
    private const BACKOFF_CAP = 8.0;
    private const BACKOFF_JITTER = 0.25;
    private const PNG_DATA_URL_PREFIX = 'data:image/png;base64,';
    private const SIGNATURE_STATES = ['valid', 'invalid', 'unchecked', 'absent'];

    private readonly ?string $apiKey;
    private readonly string $baseUrl;
    /** @var array<string, string> */
    private readonly array $headers;
    private readonly Transport $transport;

    /** @return array<string, int|float> Configuration safe to include in diagnostics. */
    public function __debugInfo(): array
    {
        return [
            'timeout' => $this->timeout,
            'maxRetries' => $this->maxRetries,
            'maxResponseBytes' => $this->maxResponseBytes,
        ];
    }

    /**
     * @param string|null $apiKey Sent as `Authorization: Bearer <key>`; defaults to the
     *                            `PRESSJET_API_KEY` environment variable.
     * @param string|null $baseUrl The server origin; defaults to the `PRESSJET_URL` environment
     *                             variable, else `http://localhost:8080`.
     * @param float $timeout Seconds for a whole call, including retries.
     * @param int $maxRetries Retries after 429, 502, 503, 504 and connection failures.
     * @param int $maxResponseBytes Larger answers throw {@see ResponseTooLargeException}.
     * @param array<string, string> $headers Extra headers on every request.
     * @param Transport|null $transport How requests are sent; defaults to {@see CurlTransport}.
     */
    public function __construct(
        ?string $apiKey = null,
        ?string $baseUrl = null,
        private readonly float $timeout = self::DEFAULT_TIMEOUT,
        private readonly int $maxRetries = self::DEFAULT_MAX_RETRIES,
        private readonly int $maxResponseBytes = self::DEFAULT_MAX_RESPONSE_BYTES,
        array $headers = [],
        ?Transport $transport = null,
    ) {
        if (!($timeout > 0)) {
            throw new \InvalidArgumentException('timeout must be greater than 0 seconds');
        }

        if ($maxRetries < 0) {
            throw new \InvalidArgumentException('maxRetries must not be negative');
        }

        if ($maxResponseBytes < 1) {
            throw new \InvalidArgumentException('maxResponseBytes must be at least 1');
        }

        $apiKey ??= self::environment('PRESSJET_API_KEY');
        if ($apiKey !== null) {
            self::checkHeaders(['Authorization' => 'Bearer ' . $apiKey]);
        }
        $this->apiKey = $apiKey === '' ? null : $apiKey;
        $this->baseUrl = rtrim($baseUrl ?? self::environment('PRESSJET_URL') ?? self::DEFAULT_BASE_URL, '/');
        $this->headers = self::checkHeaders($headers);
        $this->transport = $transport ?? new CurlTransport();
    }

    /**
     * Renders a document to PDF.
     *
     * @param list<Font> $fonts Font files the document may name in `fontFamily`, besides the
     *                          built-in and installed ones (at most 32).
     *
     * @return string The PDF file contents.
     *
     * @throws PressjetException
     */
    public function generate(Document $document, ?RequestOptions $options = null, array $fonts = []): string
    {
        return $this->post('/v1/generate', ['layout' => $document] + self::fonts($fonts), $options)->body;
    }

    /**
     * Renders application data against a template installed on the server.
     *
     * @param array<string, mixed> $data
     */
    public function renderTemplate(string $id, array $data, ?RequestOptions $options = null): string
    {
        if (preg_match('/\A[a-z0-9][a-z0-9-]{0,63}\z/', $id) !== 1) {
            throw new \InvalidArgumentException('Invalid template ID');
        }

        return $this->post("/v1/templates/{$id}/render", ['data' => (object) $data], $options)->body;
    }

    /**
     * Prints populated HTML and its print CSS. Image and font strings are raw bytes; Base64
     * values pass through. `created` may be a date-time, sent as RFC 3339 in UTC.
     * `verification` adds a code to every page, as the document property of that name (the
     * native engine only).
     *
     * @param HtmlSettings $settings
     *
     * @return string The PDF file contents.
     *
     * @throws PressjetException
     */
    public function html(string $html, array $settings = [], ?RequestOptions $options = null): string
    {
        return $this->post('/v1/html', self::htmlPayload($html, $settings), $options)->body;
    }

    /**
     * Prints HTML with binary JPEG or PNG attachments named by their image src.
     *
     * @param array<string, string> $images Raw image bytes.
     * @param HtmlSettings $settings
     */
    public function htmlMultipart(
        string $html,
        array $images,
        array $settings = [],
        ?RequestOptions $options = null,
    ): string {
        $boundary = bin2hex(random_bytes(24));
        $body = "--{$boundary}\r\nContent-Disposition: form-data; name=\"request\"\r\n\r\n"
            . self::jsonBody(self::htmlPayload($html, $settings)) . "\r\n";
        foreach ($images as $name => $image) {
            if ($name === 'request' || strlen((string) $name) > 256) {
                throw new \InvalidArgumentException('Invalid image attachment name');
            }
            foreach (explode('/', (string) $name) as $part) {
                if ($part === '.' || $part === '..' || preg_match('/\A[A-Za-z0-9._-]+\z/', $part) !== 1) {
                    throw new \InvalidArgumentException('Invalid image attachment name');
                }
            }
            $body .= "--{$boundary}\r\nContent-Disposition: form-data; name=\"{$name}\"; filename=\"image\"\r\n\r\n"
                . $image . "\r\n";
        }
        $body .= "--{$boundary}--\r\n";

        return $this->send('POST', '/v1/html', $body, $options, "multipart/form-data; boundary={$boundary}")->body;
    }

    /**
     * Renders a document and returns the PDF with an image of each page.
     *
     * @param RasterOptions $rasterOptions
     * @param list<Font> $fonts As for {@see generate()}.
     *
     * @throws PressjetException
     */
    public function preview(
        Document $document,
        array $rasterOptions = [],
        ?RequestOptions $options = null,
        array $fonts = [],
    ): Preview {
        $answer = $this->json($this->post(
            '/v1/preview',
            ['layout' => $document, 'options' => (object) $rasterOptions] + self::fonts($fonts),
            $options,
        ));

        $pdf = self::decodeBase64(self::string($answer, 'pdfBase64'), 'pdfBase64');

        return new Preview($pdf, self::totalPages($answer), self::pageImages($answer));
    }

    /**
     * Reports what is wrong with a document's layout without rendering it: every problem with its
     * place as a JSON Pointer and a stated fix. A document that cannot be rendered is a report
     * whose `ok` is false, not an exception, so the document may also be JSON a model wrote.
     * Decode such JSON to objects (`json_decode($json)`): decoding to arrays turns the empty
     * objects of a document, such as `"properties": {}`, into lists.
     *
     * @param Document|\stdClass|array<mixed> $document
     * @param list<Font> $fonts As for {@see generate()}.
     *
     * @throws PressjetException
     */
    public function check(
        Document|\stdClass|array $document,
        ?RequestOptions $options = null,
        array $fonts = [],
    ): Check {
        return $this->report($this->post('/v1/check', ['layout' => $document] + self::fonts($fonts), $options));
    }

    /**
     * Reports what is wrong with populated HTML before printing it: what the HTML and CSS
     * compiler leaves out or cannot find comes first, then the layout's problems, each with its
     * fix. Takes the settings of {@see html()} except `engine`.
     *
     * @param HtmlCheckSettings $settings
     *
     * @throws PressjetException
     */
    public function checkHtml(string $html, array $settings = [], ?RequestOptions $options = null): Check
    {
        return $this->report($this->post('/v1/check', self::htmlPayload($html, $settings), $options));
    }

    /**
     * Reads the text a scanner returns from a code that the document property `verification`
     * printed, in either form: the url with `id`, `v`, `d`, `p` and `s` parameters, or
     * `PJV1:id:digest:page/total:signature`. Text that is not such a code is an answer whose
     * `valid` is false, not an exception. A publishable key may call it.
     *
     * @param string $code The decoded text of the code, at most 4000 characters.
     * @param string|null $publicKey An Ed25519 public key, base64url without padding, as
     *                               {@see info()} lists it in `verificationKey`, to check the
     *                               signature with; defaults to the server's own key.
     * @param Document|\stdClass|array<mixed>|null $layout The source document the issuer kept,
     *                                                    to compare the code's digest with.
     *
     * @throws PressjetException
     */
    public function verify(
        string $code,
        ?string $publicKey = null,
        Document|\stdClass|array|null $layout = null,
        ?RequestOptions $options = null,
    ): Verification {
        $payload = ['code' => $code];

        if ($publicKey !== null) {
            $payload['publicKey'] = $publicKey;
        }

        if ($layout !== null) {
            $payload['layout'] = $layout;
        }

        return self::verification($this->json($this->post('/v1/verify', $payload, $options)));
    }

    /**
     * Draws a flow of text and images on fixed pages, optionally followed by other PDFs.
     *
     * @param Flow|array<string, mixed> $flow A {@see Flow}, or an array shaped like
     *                                        `spec/flow.schema.json`.
     * @param list<string|Base64> $appendPdfs PDFs whose pages follow, unchanged: raw bytes, or
     *                                        {@see Base64} values.
     *
     * @return string The PDF file contents.
     *
     * @throws PressjetException
     */
    public function draw(Flow|array $flow, array $appendPdfs = [], ?RequestOptions $options = null): string
    {
        $payload = ['flow' => $flow];

        if ($appendPdfs !== []) {
            $payload['appendPdfs'] = array_map([Base64::class, 'of'], $appendPdfs);
        }

        return $this->post('/v1/draw', $payload, $options)->body;
    }

    /**
     * Joins PDFs into one, in order.
     *
     * @param list<string|Base64> $pdfs Raw bytes, or {@see Base64} values.
     *
     * @return string The PDF file contents.
     *
     * @throws PressjetException
     */
    public function merge(array $pdfs, ?RequestOptions $options = null): string
    {
        return $this->post('/v1/merge', ['pdfs' => array_map([Base64::class, 'of'], $pdfs)], $options)->body;
    }

    /**
     * Paints marks over the pages of an unsigned PDF, in order. Each mark's `content` is
     * rendered into its box and drawn upright on the page as a reader shows it. `pages` lists
     * page numbers from 1, or is `'all'`. `x` and `y` are points from the left and top edges of
     * the page as shown and come together; without them the box is centered on each page.
     * Fields, links, anchors, page numbers, page breaks and fixed content are refused.
     *
     * @param string|Base64 $pdf Raw bytes, or a {@see Base64} value.
     * @param list<OverlayMark> $marks
     * @param list<Font> $fonts As for {@see generate()}.
     *
     * @return string The PDF file contents.
     *
     * @throws PressjetException
     */
    public function overlay(string|Base64 $pdf, array $marks, ?RequestOptions $options = null, array $fonts = []): string
    {
        $payload = ['pdf' => Base64::of($pdf), 'marks' => $marks] + self::fonts($fonts);

        return $this->post('/v1/overlay', $payload, $options)->body;
    }

    /**
     * Changes text an unsigned PDF already shows, in order: `find` becomes `replace` on `page`,
     * numbered from 1. The new text takes the font, size and color of the old, and what follows it
     * moves. When `find` is on the page more than once, choose with `occurrence`, `all` or `block`.
     *
     * @param string|Base64 $pdf Raw bytes, or a {@see Base64} value.
     * @param list<TextEdit> $edits
     * @param 'error'|'substitute'|null $onMissingGlyph `substitute` uses a similar font, or one of
     *                                                  `$fonts`, for characters the PDF's own font
     *                                                  lacks; by default they are refused.
     * @param list<Font> $fonts As for {@see generate()}.
     *
     * @return string The PDF file contents.
     *
     * @throws PressjetException
     */
    public function editText(
        string|Base64 $pdf,
        array $edits,
        ?string $onMissingGlyph = null,
        ?RequestOptions $options = null,
        array $fonts = [],
    ): string {
        $payload = ['pdf' => Base64::of($pdf), 'edits' => $edits] + self::fonts($fonts);

        if ($onMissingGlyph !== null) {
            $payload['onMissingGlyph'] = $onMissingGlyph;
        }

        return $this->post('/v1/edit-text', $payload, $options)->body;
    }

    /**
     * Reads the text blocks of a PDF, with their place and font.
     *
     * @param string|Base64 $pdf Raw bytes, or a {@see Base64} value.
     * @param list<int>|null $pages Page numbers from 1; every page when null.
     *
     * @return list<array<string, mixed>> One item per page, as the server writes it: `page`,
     *                                    `width`, `height`, `unreadableText` and `blocks`.
     *
     * @throws PressjetException
     */
    public function readText(string|Base64 $pdf, ?array $pages = null, ?RequestOptions $options = null): array
    {
        $payload = ['pdf' => Base64::of($pdf)];

        if ($pages !== null) {
            $payload['options'] = ['pages' => $pages];
        }

        $entries = $this->json($this->post('/v1/read-text', $payload, $options))['pages'] ?? null;

        if (!is_array($entries)) {
            throw new UnexpectedResponseException('The answer has no pages');
        }

        $result = [];

        foreach ($entries as $entry) {
            if (!is_array($entry) || !is_array($entry['blocks'] ?? null)) {
                throw new UnexpectedResponseException('A page of the answer has no text blocks');
            }

            $page = [];

            foreach ($entry as $key => $value) {
                $page[(string) $key] = $value;
            }

            $result[] = $page;
        }

        return $result;
    }

    /**
     * Turns a PDF's pages, or an image, into PNG images. Set `mimeType` for an image input.
     *
     * @param string|Base64 $bytes Raw bytes, or a {@see Base64} value.
     * @param RasterOptions $rasterOptions
     *
     * @throws PressjetException
     */
    public function rasterize(string|Base64 $bytes, array $rasterOptions = [], ?RequestOptions $options = null): Raster
    {
        $answer = $this->json($this->post(
            '/v1/rasterize',
            ['bytes' => Base64::of($bytes), 'options' => (object) $rasterOptions],
            $options,
        ));

        return new Raster(self::totalPages($answer), self::pageImages($answer));
    }

    /**
     * Signs a PDF with the server's certificate, as a PAdES signature in an incremental
     * revision: a signed PDF can be signed again and earlier signatures stay valid. Servers
     * without a certificate refuse with `signing_not_configured`; `level` above `B-B` without a
     * time-stamp authority with `timestamp_authority_not_configured`.
     *
     * @param string|Base64 $pdf Raw bytes, or a {@see Base64} value.
     * @param string $name Who signs.
     * @param string $reason Why.
     * @param \DateTimeInterface|null $signingTime Sent as RFC 3339 in UTC; null leaves it out and the
     *     server records its own clock. A time more than 300 seconds from it is refused.
     * @param bool|int $certify `true` or `1`: no changes allowed afterwards; `2`: form filling
     *                          and signing; `3`: also annotations. First signature only.
     * @param 'B-B'|'B-T'|'B-LT'|'B-LTA'|null $level The PAdES level; `B-B` when null.
     * @param string|null $field Sign this empty signature field, or name the new one.
     * @param array{page: int, rect: array{float|int, float|int, float|int, float|int}, lines?: list<string>}|null $visible
     *        Shows the signature on a page: `rect` is `[left, bottom, right, top]` in points.
     * @param array{action: 'all'|'include'|'exclude', fields?: list<string>}|null $lock Fields
     *        locked once signed.
     * @param 'SHA-256'|'SHA-384'|'SHA-512'|null $digest
     * @param 'pkcs1'|'pss'|null $rsaPadding RSA keys only.
     * @param string|null $location Overrides the server's configured location.
     *
     * @return string The signed PDF file contents.
     *
     * @throws PressjetException
     */
    public function sign(
        string|Base64 $pdf,
        string $name,
        string $reason,
        ?\DateTimeInterface $signingTime = null,
        ?RequestOptions $options = null,
        bool|int $certify = false,
        ?string $level = null,
        ?string $field = null,
        ?array $visible = null,
        ?array $lock = null,
        ?string $digest = null,
        ?string $rsaPadding = null,
        ?string $location = null,
    ): string {
        if (is_int($certify) && ($certify < 1 || $certify > 3)) {
            throw new \InvalidArgumentException('certify is true, false, 1, 2 or 3');
        }

        $signature = [
            'name' => $name,
            'reason' => $reason,
        ];
        $optional = [
            'signingTime' => $signingTime === null ? null : Time::rfc3339($signingTime),
            'certify' => $certify === false ? null : $certify,
            'level' => $level,
            'field' => $field,
            'visible' => $visible,
            'lock' => $lock,
            'digest' => $digest,
            'rsaPadding' => $rsaPadding,
            'location' => $location,
        ];

        foreach ($optional as $key => $value) {
            if ($value !== null) {
                $signature[$key] = $value;
            }
        }

        return $this->post('/v1/sign', ['pdf' => Base64::of($pdf), 'signature' => $signature], $options)->body;
    }

    /**
     * Validates every signature and document time-stamp of a PDF, offline: revocation data
     * comes from the PDF itself, so sign at `B-LT` or `B-LTA` to validate without the network.
     *
     * @param string|Base64 $pdf Raw bytes, or a {@see Base64} value.
     * @param string|list<string>|null $trustAnchors PEM certificates; the server's configured
     *                                               anchors when null.
     * @param 'require'|'bestEffort'|'off'|null $revocation
     *
     * @return array{valid: bool, validationTime: string, signatures: list<array<string, mixed>>}
     *         The report as the server writes it: each signature has `field`, `kind`,
     *         `indication` (PASSED, FAILED or INDETERMINATE), `level`, `errors` and `warnings`.
     *
     * @throws PressjetException
     */
    public function validateSignatures(
        string|Base64 $pdf,
        string|array|null $trustAnchors = null,
        ?\DateTimeInterface $validationTime = null,
        ?string $revocation = null,
        ?RequestOptions $options = null,
    ): array {
        $payload = ['pdf' => Base64::of($pdf)];

        if ($trustAnchors !== null) {
            $payload['trustAnchors'] = $trustAnchors;
        }

        if ($validationTime !== null) {
            $payload['validationTime'] = Time::rfc3339($validationTime);
        }

        if ($revocation !== null) {
            $payload['revocation'] = $revocation;
        }

        $answer = $this->json($this->post('/v1/validate-signatures', $payload, $options));
        $valid = $answer['valid'] ?? null;
        $time = $answer['validationTime'] ?? null;
        $entries = $answer['signatures'] ?? null;

        if (!is_bool($valid) || !is_string($time) || !is_array($entries) || !array_is_list($entries)) {
            throw new UnexpectedResponseException('The answer is not a signature validation report');
        }

        $signatures = [];

        foreach ($entries as $entry) {
            if (!is_array($entry) || !is_string($entry['indication'] ?? null) || !is_array($entry['errors'] ?? null)) {
                throw new UnexpectedResponseException('A signature in the validation report is malformed');
            }

            $signature = [];

            foreach ($entry as $key => $value) {
                $signature[(string) $key] = $value;
            }

            $signatures[] = $signature;
        }

        return ['valid' => $valid, 'validationTime' => $time, 'signatures' => $signatures];
    }

    /**
     * Protects an unsigned PDF with AES-256 passwords. Signed PDFs are refused.
     *
     * @param string|Base64 $pdf Raw bytes, or a {@see Base64} value.
     * @param string $ownerPassword Opens the PDF with full rights; must differ from the user one.
     * @param string|null $userPassword Opens it with `$permissions`; empty or null opens it
     *                                  without a password.
     * @param list<'print'|'printHighQuality'|'modify'|'copy'|'annotate'|'fillForms'|'accessibility'|'assemble'>|null $permissions
     *
     * @return string The encrypted PDF file contents.
     *
     * @throws PressjetException
     */
    public function encrypt(
        string|Base64 $pdf,
        string $ownerPassword,
        ?string $userPassword = null,
        ?array $permissions = null,
        ?bool $encryptMetadata = null,
        ?RequestOptions $options = null,
    ): string {
        $encryption = ['ownerPassword' => $ownerPassword];

        if ($userPassword !== null) {
            $encryption['userPassword'] = $userPassword;
        }

        if ($permissions !== null) {
            $encryption['permissions'] = $permissions;
        }

        if ($encryptMetadata !== null) {
            $encryption['encryptMetadata'] = $encryptMetadata;
        }

        return $this->post('/v1/encrypt', ['pdf' => Base64::of($pdf), 'encryption' => $encryption], $options)->body;
    }

    /**
     * The stateless signing calls (`/v1/signing/*`): you keep the envelope in your own storage.
     * Needs a secret key.
     */
    public function signing(): Signing
    {
        return new Signing(
            fn(string $path, string $body, ?RequestOptions $options): string => $this->send('POST', $path, $body, $options)->body,
        );
    }

    /**
     * Saved documents: renders the server keeps for the key's project (`"store": true`), and
     * `/v1/documents`. Needs a secret key and a server with the durable jobs database.
     */
    public function documents(): Documents
    {
        return new Documents(
            fn(string $path, array $payload, ?RequestOptions $options): array => $this->json($this->post($path, $payload, $options)),
            fn(string $method, string $path, ?RequestOptions $options): string => $this->send($method, $path, null, $options)->body,
            fn(string $path, ?RequestOptions $options): string => $this->download($path, $options),
            fn(Document $document, array $fonts): array => ['layout' => $document] + self::fonts($fonts),
            fn(string $html, array $settings): array => self::htmlPayload($html, $settings),
        );
    }

    /**
     * Batches: one stored template rendered for many records, in the background
     * (`POST /v1/templates/{id}/batch` and `/v1/batches/{id}`). Needs a secret key and a server
     * with the durable jobs database.
     */
    public function batches(): Batches
    {
        return new Batches(
            fn(string $path, array $payload, ?RequestOptions $options): array => $this->json($this->post($path, $payload, $options)),
            fn(string $path, ?RequestOptions $options): array => $this->json($this->send('GET', $path, null, $options)),
        );
    }

    /**
     * A render ticket (`POST /v1/tickets`), asked for with this client's secret key. `$operation`
     * is `generate`, `html`, `preview`, `check` or `template-render`. `$settings` may hold
     * `template` (for `template-render`), `body` (the exact request the browser will send: the
     * ticket then accepts it only, and the answer's `body` is the text to send), `origin` (the
     * browser origin, needed for CORS), `expiresIn` (1 to 3600 seconds), `singleUse` (spent by its
     * first successful answer), `link` (the ticket carries `body` and opens as the answer's `url`),
     * `job` (for `job-pdf`, the durable job whose PDF it opens) and `filename`. Hand the whole
     * answer (`ticket`, `expiresAt`, `method`, `path`, `body`, `url`) to the browser.
     *
     * @param array{template?: string, body?: mixed, origin?: string, expiresIn?: int, singleUse?: bool, link?: bool, job?: string, filename?: string} $settings
     *
     * @return array<string, mixed>
     *
     * @throws PressjetException
     */
    public function createTicket(string $operation, array $settings = [], ?RequestOptions $options = null): array
    {
        if (!in_array($operation, self::TICKET_OPERATIONS, true)) {
            throw new \InvalidArgumentException(
                'A ticket carries one of ' . implode(', ', self::TICKET_OPERATIONS),
            );
        }

        $unknown = array_diff(
            array_keys($settings),
            ['template', 'body', 'origin', 'expiresIn', 'singleUse', 'link', 'job', 'filename'],
        );
        if ($unknown !== []) {
            throw new \InvalidArgumentException('Unknown ticket setting: ' . implode(', ', $unknown));
        }

        $lifetime = $settings['expiresIn'] ?? null;
        if ($lifetime !== null && (!is_int($lifetime) || $lifetime < 1 || $lifetime > 3600)) {
            throw new \InvalidArgumentException('expiresIn is 1 to 3600 seconds');
        }

        return $this->json($this->post('/v1/tickets', ['operation' => $operation] + $settings, $options));
    }

    /**
     * What the server offers and its limits: `name`, `version`, `protocolVersion`,
     * `operations`, `fonts`, `verificationKey` (the base64url public key that signs
     * verification codes, or null when the server signs none), `pageSizes` and `limits`.
     *
     * @return array<string, mixed>
     *
     * @throws PressjetException
     */
    public function info(?RequestOptions $options = null): array
    {
        return $this->json($this->send('GET', '/v1/info', null, $options));
    }

    /**
     * Liveness: `['status' => 'ok', 'version' => ...]`.
     *
     * @return array<string, mixed>
     *
     * @throws PressjetException
     */
    public function health(?RequestOptions $options = null): array
    {
        return $this->json($this->send('GET', '/health', null, $options));
    }

    /**
     * Waits before a retry. Override to observe or skip waiting, for example in tests.
     */
    protected function sleep(float $seconds): void
    {
        if ($seconds > 0) {
            usleep((int) round($seconds * 1_000_000));
        }
    }

    /**
     * The `fonts` field of a request, absent when there are none.
     *
     * @param list<Font> $fonts
     *
     * @return array{fonts?: list<array<string, mixed>>}
     */
    private static function fonts(array $fonts): array
    {
        if ($fonts === []) {
            return [];
        }

        $encoded = [];

        foreach ($fonts as $font) {
            $font['src'] = Base64::of($font['src']);
            $encoded[] = $font;
        }

        return ['fonts' => $encoded];
    }

    /**
     * The body of an HTML request, for printing or checking.
     *
     * @param HtmlSettings|HtmlCheckSettings $settings
     *
     * @return array<string, mixed>
     */
    private static function htmlPayload(string $html, array $settings): array
    {
        $payload = ['html' => $html] + $settings;

        if (isset($settings['images'])) {
            $payload['images'] = (object) array_map([Base64::class, 'of'], $settings['images']);
        }

        if (isset($settings['fonts'])) {
            $payload = array_replace($payload, self::fonts($settings['fonts']));
        }

        if (isset($settings['created']) && $settings['created'] instanceof \DateTimeInterface) {
            $payload['created'] = Time::rfc3339($settings['created']);
        }

        return $payload;
    }

    /**
     * @param array<string, mixed> $payload
     */
    private function post(string $path, array $payload, ?RequestOptions $options): Response
    {
        return $this->send('POST', $path, self::jsonBody($payload), $options);
    }

    /** @param array<string, mixed> $payload */
    private static function jsonBody(array $payload): string
    {
        try {
            return json_encode(
                ['version' => self::PROTOCOL_VERSION] + $payload,
                JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION,
            );
        } catch (\JsonException $exception) {
            throw new \InvalidArgumentException(
                'The request cannot be encoded as JSON: ' . $exception->getMessage(),
                0,
                $exception,
            );
        }

    }

    /**
     * A PDF from the server. A redirect to an absolute http or https URL, as a server that keeps
     * PDFs in a bucket answers, is followed once without the API key or any custom header: the
     * presigned URL carries its own authorization.
     */
    private function download(string $path, ?RequestOptions $options): string
    {
        $answer = $this->send('GET', $path, null, $options, redirects: true);

        if ($answer->status < 300) {
            return $answer->body;
        }

        $location = $answer->header('location') ?? '';
        $scheme = strtolower((string) parse_url($location, PHP_URL_SCHEME));

        if (!in_array($scheme, ['http', 'https'], true) || parse_url($location, PHP_URL_HOST) === null) {
            throw new UnexpectedResponseException('The server redirected the PDF to no http or https URL');
        }

        return $this->send('GET', $location, null, new RequestOptions(timeout: $options?->timeout), presigned: true)->body;
    }

    private function send(
        string $method,
        string $path,
        ?string $body,
        ?RequestOptions $options,
        ?string $contentType = null,
        bool $redirects = false,
        bool $presigned = false,
    ): Response
    {
        $timeout = $options->timeout ?? $this->timeout;

        if (!($timeout > 0)) {
            throw new \InvalidArgumentException('timeout must be greater than 0 seconds');
        }

        $deadline = self::now() + $timeout;
        $lastFailure = null;

        for ($attempt = 0; ; $attempt++) {
            $remaining = $deadline - self::now();

            if ($remaining <= 0) {
                throw new TimeoutException(
                    sprintf('%s %s did not finish within %s seconds', $method, $path, $timeout),
                    0,
                    $lastFailure,
                );
            }

            $headers = $presigned
                ? [
                    'User-Agent' => 'pressjet-php/' . self::VERSION,
                    'Accept' => 'application/pdf',
                    'X-Request-Id' => self::requestId(),
                ]
                : $this->requestHeaders($body !== null, $options);
            if ($contentType !== null) {
                $headers = self::mergeHeaders($headers, ['Content-Type' => $contentType]);
            }
            $url = $presigned ? $path : $this->baseUrl . $path;
            $request = new Request($method, $url, $headers, $body, $remaining, $this->maxResponseBytes);

            try {
                $response = $this->transport->send($request);
            } catch (TimeoutException $exception) {
                throw new TimeoutException(
                    sprintf('%s %s did not finish within %s seconds', $method, $path, $timeout),
                    $exception->getCode(),
                    $exception,
                );
            } catch (ConnectionException $exception) {
                if ($this->waitToRetry($attempt, null, $deadline)) {
                    $lastFailure = $exception;

                    continue;
                }

                throw $exception;
            }

            if (strlen($response->body) > $this->maxResponseBytes) {
                throw new ResponseTooLargeException($this->maxResponseBytes);
            }

            if ($response->status >= 200 && $response->status < 300) {
                return $response;
            }

            if (
                $redirects
                && in_array($response->status, [301, 302, 303, 307, 308], true)
                && $response->header('location') !== null
            ) {
                return $response;
            }

            $error = ApiException::fromResponse($response);

            if (
                in_array($response->status, self::RETRYABLE_STATUSES, true)
                && $this->waitToRetry($attempt, $error->retryAfter, $deadline)
            ) {
                $lastFailure = $error;

                continue;
            }

            throw $error;
        }
    }

    /**
     * Sleeps before the next attempt when one is allowed and fits before the deadline.
     */
    private function waitToRetry(int $attempt, ?int $retryAfter, float $deadline): bool
    {
        if ($attempt >= $this->maxRetries) {
            return false;
        }

        $wait = $retryAfter ?? self::backoff($attempt);

        if (self::now() + $wait >= $deadline) {
            return false;
        }

        $this->sleep($wait);

        return true;
    }

    private static function backoff(int $attempt): float
    {
        $base = min(self::BACKOFF_CAP, self::BACKOFF_BASE * (2 ** $attempt));
        $jitter = 1 + self::BACKOFF_JITTER * (2 * mt_rand() / mt_getrandmax() - 1);

        return min(self::BACKOFF_CAP, $base * $jitter);
    }

    /**
     * @return array<string, string>
     */
    private function requestHeaders(bool $hasBody, ?RequestOptions $options): array
    {
        $headers = [
            'User-Agent' => 'pressjet-php/' . self::VERSION,
            'Accept' => 'application/pdf, application/json, application/problem+json',
        ];

        if ($hasBody) {
            $headers['Content-Type'] = 'application/json';
        }

        if ($this->apiKey !== null) {
            $headers['Authorization'] = 'Bearer ' . $this->apiKey;
        }

        $headers = self::mergeHeaders($headers, $this->headers);

        if ($options !== null) {
            $headers = self::mergeHeaders($headers, self::checkHeaders($options->headers));
        }

        $names = array_map('strtolower', array_keys($headers));

        if (!in_array('x-request-id', $names, true)) {
            $headers['X-Request-Id'] = self::requestId();
        }

        return $headers;
    }

    /**
     * Adds headers, replacing same-named ones regardless of case.
     *
     * @param array<string, string> $headers
     * @param array<string, string> $overrides
     *
     * @return array<string, string>
     */
    private static function mergeHeaders(array $headers, array $overrides): array
    {
        foreach ($overrides as $name => $value) {
            foreach (array_keys($headers) as $existing) {
                if (strcasecmp($existing, $name) === 0) {
                    unset($headers[$existing]);
                }
            }

            $headers[$name] = $value;
        }

        return $headers;
    }

    /**
     * @param array<mixed> $headers
     *
     * @return array<string, string>
     */
    private static function checkHeaders(array $headers): array
    {
        $checked = [];

        foreach ($headers as $name => $value) {
            if (!is_string($name) || preg_match('/^[!#$%&\'*+.^_`|~0-9A-Za-z-]+$/', $name) !== 1) {
                throw new \InvalidArgumentException(sprintf('Invalid header name "%s"', $name));
            }

            if (!is_string($value) || preg_match('/[\r\n\0]/', $value) === 1) {
                throw new \InvalidArgumentException(sprintf('Invalid value for header "%s"', $name));
            }

            $checked[$name] = $value;
        }

        return $checked;
    }

    /**
     * @return array<string, mixed>
     */
    private function json(Response $response): array
    {
        try {
            $decoded = json_decode($response->body, true, 64, JSON_THROW_ON_ERROR);
        } catch (\JsonException $exception) {
            throw new UnexpectedResponseException('The server answered with invalid JSON', 0, $exception);
        }

        if (!is_array($decoded) || ($decoded !== [] && array_is_list($decoded))) {
            throw new UnexpectedResponseException('The server answered with JSON that is not an object');
        }

        $object = [];

        foreach ($decoded as $key => $value) {
            $object[(string) $key] = $value;
        }

        return $object;
    }

    /**
     * @param array<mixed> $values
     */
    private static function string(array $values, string $key): string
    {
        $value = $values[$key] ?? null;

        return is_string($value) ? $value : throw self::missing($key);
    }

    /**
     * @param array<mixed> $values
     */
    private static function int(array $values, string $key): int
    {
        $value = $values[$key] ?? null;

        return is_int($value) ? $value : throw self::missing($key);
    }

    /**
     * @param array<mixed> $values
     *
     * @return list<mixed>
     */
    private static function list(array $values, string $key): array
    {
        $value = $values[$key] ?? null;

        return is_array($value) && array_is_list($value) ? $value : throw self::missing($key);
    }

    /**
     * @param array<mixed> $values
     */
    private static function number(array $values, string $key): float
    {
        return self::optionalNumber($values[$key] ?? null) ?? throw self::missing($key);
    }

    private static function optionalNumber(mixed $value): ?float
    {
        return is_int($value) || is_float($value) ? (float) $value : null;
    }

    /**
     * Reads a layout report.
     */
    private function report(Response $response): Check
    {
        $answer = $this->json($response);
        $ok = $answer['ok'] ?? null;

        if (!is_bool($ok)) {
            throw new UnexpectedResponseException('The answer is not a layout report');
        }

        $pages = [];

        foreach (self::list($answer, 'pages') as $page) {
            if (!is_array($page)) {
                throw new UnexpectedResponseException('The answer has a page that is not an object');
            }

            $pages[] = new CheckedPage(
                self::int($page, 'number'),
                self::number($page, 'width'),
                self::number($page, 'height'),
                self::number($page, 'filled'),
            );
        }

        $diagnostics = array_map(self::diagnostic(...), self::list($answer, 'diagnostics'));
        $dropped = $answer['dropped'] ?? 0;
        $anchors = [];

        foreach (isset($answer['anchors']) ? self::list($answer, 'anchors') : [] as $anchor) {
            if (!is_array($anchor)) {
                throw new UnexpectedResponseException('The answer has an anchor that is not an object');
            }

            $anchors[] = new Anchor(
                self::string($anchor, 'id'),
                self::int($anchor, 'page'),
                self::number($anchor, 'x'),
                self::number($anchor, 'y'),
                self::number($anchor, 'width'),
                self::number($anchor, 'height'),
            );
        }

        $compatibility = $answer['compatibility'] ?? null;

        return new Check(
            $ok,
            self::int($answer, 'pageCount'),
            $pages,
            $diagnostics,
            is_int($dropped) ? $dropped : 0,
            $anchors,
            is_array($compatibility) ? [
                'reference' => self::string($compatibility, 'reference'),
                'method' => self::string($compatibility, 'method'),
                'differences' => self::list($compatibility, 'differences'),
            ] : null,
        );
    }

    private static function diagnostic(mixed $value): Diagnostic
    {
        if (!is_array($value)) {
            throw new UnexpectedResponseException('The answer has a diagnostic that is not an object');
        }

        $severity = self::string($value, 'severity');

        if ($severity !== 'error' && $severity !== 'warning' && $severity !== 'info') {
            throw new UnexpectedResponseException(sprintf('The answer has the unknown severity "%s"', $severity));
        }

        $integer = static fn (string $key): ?int => is_int($value[$key] ?? null) ? $value[$key] : null;
        $characters = is_array($value['characters'] ?? null) ? $value['characters'] : [];
        $overflow = [];

        foreach (is_array($value['overflow'] ?? null) ? $value['overflow'] : [] as $side => $amount) {
            $points = self::optionalNumber($amount);

            if ($points !== null) {
                $overflow[(string) $side] = $points;
            }
        }

        return new Diagnostic(
            self::string($value, 'code'),
            $severity,
            self::string($value, 'pointer'),
            self::string($value, 'message'),
            self::string($value, 'fix'),
            source: is_string($value['source'] ?? null) ? $value['source'] : null,
            element: is_string($value['element'] ?? null) ? $value['element'] : null,
            line: $integer('line'),
            page: $integer('page'),
            characters: array_values(array_filter($characters, 'is_string')),
            glyphs: $integer('glyphs'),
            face: is_string($value['face'] ?? null) ? $value['face'] : null,
            bytes: $integer('bytes'),
            count: $integer('count'),
            overflow: $overflow,
            lines: $integer('lines'),
            width: self::optionalNumber($value['width'] ?? null),
            filled: self::optionalNumber($value['filled'] ?? null),
            dpi: self::optionalNumber($value['dpi'] ?? null),
            lineHeight: self::optionalNumber($value['lineHeight'] ?? null),
            fontSize: self::optionalNumber($value['fontSize'] ?? null),
            module: self::optionalNumber($value['module'] ?? null),
        );
    }

    /**
     * Reads the answer of {@see verify()}.
     *
     * @param array<string, mixed> $answer
     */
    private static function verification(array $answer): Verification
    {
        $valid = $answer['valid'] ?? null;

        if (!is_bool($valid)) {
            throw new UnexpectedResponseException('The answer is not a verification');
        }

        $string = static fn (string $key): ?string => is_string($answer[$key] ?? null) ? $answer[$key] : null;
        $integer = static fn (string $key): ?int => is_int($answer[$key] ?? null) ? $answer[$key] : null;
        $signature = $string('signature');

        if ($signature !== null && !in_array($signature, self::SIGNATURE_STATES, true)) {
            throw new UnexpectedResponseException(sprintf('The answer has the unknown signature "%s"', $signature));
        }

        $matches = $answer['documentMatches'] ?? null;

        return new Verification(
            $valid,
            reason: $string('reason'),
            id: $string('id'),
            digest: $string('digest'),
            page: $integer('page'),
            totalPages: $integer('totalPages'),
            signature: $signature,
            documentMatches: is_bool($matches) ? $matches : null,
        );
    }

    private static function missing(string $key): UnexpectedResponseException
    {
        return new UnexpectedResponseException(sprintf('The answer has no valid "%s"', $key));
    }

    /**
     * @param array<string, mixed> $answer
     */
    private static function totalPages(array $answer): int
    {
        return self::int($answer, 'totalPages');
    }

    /**
     * @param array<string, mixed> $answer
     *
     * @return list<PageImage>
     */
    private static function pageImages(array $answer): array
    {
        $images = [];

        foreach (self::list($answer, 'pages') as $page) {
            if (!is_array($page)) {
                throw new UnexpectedResponseException('The answer has a page that is not an object');
            }

            $dataUrl = self::string($page, 'dataUrl');

            if (!str_starts_with($dataUrl, self::PNG_DATA_URL_PREFIX)) {
                throw new UnexpectedResponseException('A page image is not a data:image/png;base64, URL');
            }

            $images[] = new PageImage(
                self::int($page, 'pageNumber'),
                self::int($page, 'width'),
                self::int($page, 'height'),
                self::decodeBase64(substr($dataUrl, strlen(self::PNG_DATA_URL_PREFIX)), 'dataUrl'),
            );
        }

        return $images;
    }

    private static function decodeBase64(string $value, string $field): string
    {
        $bytes = base64_decode($value, true);

        if ($bytes === false) {
            throw new UnexpectedResponseException(sprintf('The answer\'s "%s" is not valid base64', $field));
        }

        return $bytes;
    }

    private static function environment(string $name): ?string
    {
        $value = getenv($name);

        if (is_string($value) && $value !== '') {
            return $value;
        }

        $value = $_SERVER[$name] ?? $_ENV[$name] ?? null;

        return is_string($value) && $value !== '' ? $value : null;
    }

    private static function requestId(): string
    {
        $bytes = random_bytes(16);
        $bytes[6] = chr((ord($bytes[6]) & 0x0f) | 0x40);
        $bytes[8] = chr((ord($bytes[8]) & 0x3f) | 0x80);

        return vsprintf('%s%s-%s-%s-%s-%s%s%s', str_split(bin2hex($bytes), 4));
    }

    private static function now(): float
    {
        return hrtime(true) / 1e9;
    }
}
