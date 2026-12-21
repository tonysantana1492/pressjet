<?php

declare(strict_types=1);

namespace Pressjet;

/**
 * The answer of {@see Client::check()} and {@see Client::checkHtml()}: what is wrong with a
 * document's layout.
 */
final class Check
{
    /**
     * @param bool $ok True when no diagnostic is an error.
     * @param int $pageCount The pages the document renders to; 0 when it cannot be rendered.
     * @param list<CheckedPage> $pages
     * @param list<Diagnostic> $diagnostics
     * @param array<string,mixed>|null $compatibility
     * @param int $dropped Layout warnings omitted from the report.
     * @param list<Anchor> $anchors Where each node with an `id` was placed.
     */
    public function __construct(
        public readonly bool $ok,
        public readonly int $pageCount,
        public readonly array $pages,
        public readonly array $diagnostics,
        public readonly int $dropped = 0,
        public readonly array $anchors = [],
        public readonly ?array $compatibility = null,
    ) {
    }

    /**
     * @return list<Diagnostic> The diagnostics whose severity is `error`.
     */
    public function errors(): array
    {
        return array_values(array_filter(
            $this->diagnostics,
            static fn (Diagnostic $diagnostic): bool => $diagnostic->isError(),
        ));
    }
}
