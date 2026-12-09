<?php

declare(strict_types=1);

namespace Pressjet;

/**
 * A page template; content that does not fit continues on new pages of the same size and style.
 */
final class Page extends Node
{
    public const PROPERTIES = ['size', 'style', 'pageReset', 'pageGeometry'];

    /**
     * @param array<mixed> $properties
     * @param iterable<mixed> $children {@see View}, {@see Text}, {@see Image},
     *                                  {@see Barcode}, {@see Svg}, {@see Table} and {@see Field}
     *                                  nodes.
     */
    public function __construct(array $properties = [], iterable $children = [])
    {
        parent::__construct(
            'page',
            self::properties('page', $properties, self::PROPERTIES),
            self::children('page', $children, [View::class, Text::class, Image::class, Barcode::class, Svg::class, Table::class, Chart::class, Field::class], false),
        );
    }
}
