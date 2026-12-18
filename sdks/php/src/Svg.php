<?php

declare(strict_types=1);

namespace Pressjet;

/**
 * Inline SVG artwork, kept as vectors in the PDF and never split across pages. The engine draws
 * the profile {@see svg()} describes and refuses what lies outside it.
 */
final class Svg extends Node
{
    public const PROPERTIES = ['src', 'style', 'fixed', 'hideOnFirstPage', 'wrap', 'break', 'keepWithNext', 'role', 'alt', 'id', 'href', 'breakSide', 'inlineMiddle'];

    /**
     * @param string $src SVG markup, up to 128 KB, in the SVG namespace with a viewBox or
     *                    dimensions.
     * @param array<mixed>|null $style
     * @param bool|null $keepWithNext No page break between this artwork and the next node.
     * @param bool|'page'|null $break Start this node on a new page; in `columns`, true starts the next column and 'page' the next page.
     * @param string|null $role Its place in a tagged (PDF/UA) document, such as `figure`, or
     *                          `artifact` for decoration.
     * @param string|null $alt Alternative text.
     * @param string|null $id A unique name, matching `^[A-Za-z0-9_.:-]{1,64}$`: the layout report
     *                        lists where the artwork was placed.
     * @param bool|null $hideOnFirstPage With `fixed`, leave it off the first page it would
     *                                     repeat on.
     * @param string|null $href An HTTP(S) URL or a named destination starting with `#`.
     */
    public function __construct(
        string $src,
        ?array $style = null,
        ?bool $fixed = null,
        ?bool $wrap = null,
        bool|string|null $break = null,
        ?bool $keepWithNext = null,
        ?string $role = null,
        ?string $alt = null,
        ?string $id = null,
        ?bool $hideOnFirstPage = null,
        ?string $href = null,
        ?string $breakSide = null,
        ?bool $inlineMiddle = null,
    ) {
        parent::__construct(
            'svg',
            self::properties('svg', [
                'src' => $src,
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
                'href' => $href,
                'inlineMiddle' => $inlineMiddle,
            ], self::PROPERTIES),
            [],
        );
    }
}
