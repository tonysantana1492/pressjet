<?php

declare(strict_types=1);

namespace Pressjet;

use Pressjet\Internal\Time;

/**
 * The root of a document: one or more pages. Pass it to {@see Client::generate()}.
 *
 * @phpstan-type AssociatedFile array{
 *     name: string,
 *     mediaType: string,
 *     description: string,
 *     relationship: 'source'|'data'|'supplement',
 *     base64: string,
 * }
 * @phpstan-type VerificationSettings array{
 *     id: string,
 *     url?: string,
 *     format?: 'qr'|'pdf417'|'datamatrix',
 *     position?: 'bottom-right'|'bottom-left'|'bottom-center'|'top-right'|'top-left'|'left-edge'|'right-edge',
 *     size?: int|float,
 *     inset?: int|float,
 *     caption?: bool,
 * }
 */
final class Document extends Node
{
    public const PROPERTIES = ['title', 'author', 'lang', 'hyphenationExceptions', 'created', 'conformance', 'verification', 'facturX', 'associatedFiles', 'shrinkToFit', 'lineMetrics', 'splitMinHeight', 'splitFlexMargins', 'evenColumnShare', 'pagination'];
    public const VERIFICATION_KEYS = ['id', 'url', 'format', 'position', 'size', 'caption', 'inset'];

    /**
     * @param array<mixed> $properties `title`, `author`, `lang` (a language tag such as `en`),
     *                                 `hyphenationExceptions` (words `hyphens: "auto"` breaks
     *                                 only where a `-` marks them, such as `Press-jet`),
     *                                 `created` (ISO 8601, or a {@see \DateTimeInterface} sent as
     *                                 RFC 3339 in UTC), `conformance`, `associatedFiles` (for
     *                                 PDF/A-3b or PDF/A-4f), `verification` (a code on every
     *                                 page that {@see Client::verify()} reads back) and
     *                                 `lineMetrics` (`font`, the default, or `pixel`: line
     *                                 metrics rounded to whole CSS pixels, as in Chromium, and
     *                                 a line break allowed after a hyphen between a letter or
     *                                 digit and a digit, as Chromium does), and
     *                                 `splitMinHeight` (the `minHeight` of a view or a text
     *                                 counted once over the pages it spans, as Chromium
     *                                 counts `min-height`), and
     *                                 `splitFlexMargins` (a flex item's margin at a page break
     *                                 split, as Chromium splits it, not dropped), and
     *                                 `evenColumnShare` (balanced columns an even share of
     *                                 their content tall when it fits, as Chromium balances
     *                                 them).
     * @param iterable<mixed> $pages {@see Page} nodes; nested lists are flattened.
     */
    public function __construct(array $properties = [], iterable $pages = [])
    {
        if (($properties['created'] ?? null) instanceof \DateTimeInterface) {
            $properties['created'] = Time::rfc3339($properties['created']);
        }

        if (is_array($properties['verification'] ?? null)) {
            self::checkVerification($properties['verification']);
        }

        parent::__construct(
            'document',
            self::properties('document', $properties, self::PROPERTIES),
            self::children('document', $pages, [Page::class], false),
        );
    }

    /**
     * Refuses keys the `verification` property does not have.
     *
     * @param array<mixed> $verification
     */
    private static function checkVerification(array $verification): void
    {
        foreach (array_keys($verification) as $key) {
            if (!is_string($key) || !in_array($key, self::VERIFICATION_KEYS, true)) {
                throw new \InvalidArgumentException(sprintf(
                    'Unknown verification property "%s"; verification accepts: %s',
                    $key,
                    implode(', ', self::VERIFICATION_KEYS),
                ));
            }
        }
    }
}
