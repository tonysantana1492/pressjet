<?php

declare(strict_types=1);

namespace Pressjet;

/**
 * One problem in a layout report, with its place and its fix. Fields that do not apply to its
 * code are null or empty.
 */
final class Diagnostic
{
    /**
     * @param string $code See {@see DiagnosticCode}.
     * @param 'error'|'warning'|'info' $severity `error`: content is missing or unreadable, or the
     *                                    document cannot be rendered. `warning`: the content is
     *                                    complete but the page looks wrong.
     * @param string $pointer A JSON Pointer into the document; empty for the document itself.
     * @param string $message What is wrong.
     * @param string $fix What to change.
     * @param int|null $page The first page the problem appears on; null before layout.
     * @param list<string> $characters `missing_glyph`: code points without a glyph, as `U+XXXX`.
     * @param int|null $count `missing_glyph`, `unsupported_script`: how many characters;
     *                        `shadow_budget`: how many shadows are left out.
     * @param array<string, float> $overflow `outside_page`, `overflows_parent`: points past each
     *                                       edge, keyed by side.
     * @param int|null $lines `word_broken`: lines that end inside a word; `loose_line`: justified
     *                        lines whose spaces stretch too far.
     * @param float|null $width `word_broken`: the width of the text, in points.
     * @param float|null $filled `sparse_last_page`: the share of the page used.
     * @param float|null $dpi `low_resolution_image`: pixels per inch as drawn.
     * @param float|null $lineHeight `cramped_lines`: the distance between lines, in points.
     * @param float|null $fontSize `cramped_lines`: the size of the text, in points.
     * @param float|null $module `barcode_too_small`: the module width as drawn, in millimetres.
     */
    public function __construct(
        public readonly string $code,
        public readonly string $severity,
        public readonly string $pointer,
        public readonly string $message,
        public readonly string $fix,
        public readonly ?int $page = null,
        public readonly array $characters = [],
        public readonly ?int $count = null,
        public readonly array $overflow = [],
        public readonly ?int $lines = null,
        public readonly ?float $width = null,
        public readonly ?float $filled = null,
        public readonly ?float $dpi = null,
        public readonly ?float $lineHeight = null,
        public readonly ?float $fontSize = null,
        public readonly ?float $module = null,
        public readonly ?string $source = null,
        public readonly ?int $line = null,
        public readonly ?string $element = null,
        public readonly ?int $glyphs = null,
        public readonly ?string $face = null,
        public readonly ?int $bytes = null,
    ) {
    }

    public function is(DiagnosticCode $code): bool
    {
        return $this->code === $code->value;
    }

    public function isError(): bool
    {
        return $this->severity === 'error';
    }
}
