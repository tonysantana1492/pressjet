<?php

declare(strict_types=1);

namespace Pressjet;

/**
 * A PNG or JPEG image, never split across pages and never fetched from a network.
 */
final class Image extends Node
{
    public const PROPERTIES = ['src', 'style', 'fixed', 'hideOnFirstPage', 'wrap', 'break', 'keepWithNext', 'role', 'alt', 'id', 'inlineBaseline', 'href', 'breakSide', 'inlineMiddle', 'pixelSize'];

    /**
     * Give exactly one source.
     *
     * @param string|null $src Base64 or a `data:` URL, sent unchanged.
     * @param string|null $bytes The raw PNG or JPEG file contents, base64-encoded by the SDK.
     * @param array<mixed>|null $style
     * @param bool|null $keepWithNext No page break between this image and the next node.
     * @param bool|'page'|null $break Start this node on a new page; in `columns`, true starts the next column and 'page' the next page.
     * @param string|null $role Its place in a tagged (PDF/UA) document, such as `figure`, or
     *                          `artifact` for decoration.
     * @param string|null $alt Alternative text.
     * @param string|null $id A unique name, matching `^[A-Za-z0-9_.:-]{1,64}$`: the layout report
     *                        lists where the image was placed.
     * @param bool|null $hideOnFirstPage With `fixed`, leave it off the first page it would
     *                                     repeat on.
     * @param bool|null $pixelSize Without a width, take the size of the file, a CSS pixel for each
     *                             of its pixels, instead of filling the room.
     */
    public function __construct(
        ?string $src = null,
        ?string $bytes = null,
        ?array $style = null,
        ?bool $fixed = null,
        ?bool $wrap = null,
        bool|string|null $break = null,
        ?bool $keepWithNext = null,
        ?string $role = null,
        ?string $alt = null,
        ?string $id = null,
        ?bool $hideOnFirstPage = null,
        ?bool $inlineBaseline = null,
        ?string $href = null,
        ?string $breakSide = null,
        ?bool $inlineMiddle = null,
        ?bool $pixelSize = null,
    ) {
        if (($src === null) === ($bytes === null)) {
            throw new \InvalidArgumentException(
                'An image needs exactly one source: src (base64 or a data: URL) or bytes (raw file contents)',
            );
        }

        parent::__construct(
            'image',
            self::properties('image', [
                'src' => $src ?? base64_encode((string) $bytes),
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
                'inlineBaseline' => $inlineBaseline,
                'inlineMiddle' => $inlineMiddle,
                'pixelSize' => $pixelSize,
                'href' => $href,
            ], self::PROPERTIES),
            [],
        );
    }
}
