<?php

declare(strict_types=1);

namespace Pressjet;

/**
 * A barcode drawn as vectors (QR, PDF417, Data Matrix or Code 128), never split across pages.
 * Without a width or height it takes one point per module; style `color` sets the dark modules.
 */
final class Barcode extends Node
{
    public const PROPERTIES = [
        'format',
        'value',
        'errorCorrection',
        'columns',
        'style',
        'fixed',
        'hideOnFirstPage',
        'wrap',
        'break',
        'keepWithNext',
        'role',
        'alt',
        'id',
        'breakSide',
    ];

    /**
     * @param string $format `qr`, `pdf417`, `datamatrix` or `code128` (printable ASCII only).
     * @param string $value What the code holds, 1 to 4000 characters. `{pageNumber}` and
     *                      `{totalPages}` are replaced on each page.
     * @param string|int|null $errorCorrection QR: `L`, `M` (the default), `Q` or `H`. PDF417: 0
     *                                         to 8. Other formats refuse it.
     * @param int|null $columns PDF417 data columns, 1 to 30.
     * @param array<mixed>|null $style
     * @param bool|null $keepWithNext No page break between this barcode and the next node.
     * @param bool|'page'|null $break Start this node on a new page; in `columns`, true starts the next column and 'page' the next page.
     * @param string|null $role Its place in a tagged (PDF/UA) document, such as `figure`, or
     *                          `artifact` for decoration.
     * @param string|null $alt Alternative text; `Barcode` when absent.
     * @param string|null $id A unique name, matching `^[A-Za-z0-9_.:-]{1,64}$`: the layout report
     *                        lists where the barcode was placed.
     * @param bool|null $hideOnFirstPage With `fixed`, leave it off the first page it would
     *                                     repeat on.
     */
    public function __construct(
        string $format,
        string $value,
        string|int|null $errorCorrection = null,
        ?int $columns = null,
        ?array $style = null,
        ?bool $fixed = null,
        ?bool $wrap = null,
        bool|string|null $break = null,
        ?bool $keepWithNext = null,
        ?string $role = null,
        ?string $alt = null,
        ?string $id = null,
        ?bool $hideOnFirstPage = null,
        ?string $breakSide = null,
    ) {
        parent::__construct(
            'barcode',
            self::properties('barcode', [
                'format' => $format,
                'value' => $value,
                'errorCorrection' => $errorCorrection,
                'columns' => $columns,
                'style' => $style,
                'fixed' => $fixed,
                'hideOnFirstPage' => $hideOnFirstPage,
                'wrap' => $wrap,
                'break' => $break,
                'breakSide' => $breakSide,
                'keepWithNext' => $keepWithNext,
                'role' => $role,
                'alt' => $alt,
                'id' => $id,
            ], self::PROPERTIES),
            [],
        );
    }
}
