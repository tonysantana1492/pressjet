<?php

declare(strict_types=1);

namespace Pressjet;

/**
 * A flexbox container, like a div.
 */
final class View extends Node
{
    public const PROPERTIES = [
        'resizeGrip',
        'style',
        'fixed',
        'hideOnFirstPage',
        'wrap',
        'break',
        'keepTogether',
        'tableColumns',
        'pageMargin',
        'sharedColumns',
        'sharedColumn',
        'columnWidth',
        'columnShare',
        'autoTableColumns',
        'continueText',
        'repeatAtFoot',
        'columns',
        'keepWithNext',
        'role',
        'level',
        'lang',
        'headerScope',
        'columnSpan',
        'rowSpan',
        'tableHeaderId',
        'headers',
        'alt',
        'id',
        'breakSide',
        'namedStrings',
        'pageMask',
        'runningName',
        'runningContent',
        'runningAlign',
        'footnoteArea',
        'endnoteArea',
    ];

    /**
     * @param array<mixed> $properties
     * @param iterable<mixed> $children {@see View}, {@see Text}, {@see Image},
     *                                  {@see Barcode}, {@see Svg}, {@see Table} and {@see Chart} nodes.
     */
    public function __construct(array $properties = [], iterable $children = [])
    {
        parent::__construct(
            'view',
            self::properties('view', $properties, self::PROPERTIES),
            self::children('view', $children, [View::class, Text::class, Image::class, Barcode::class, Svg::class, Table::class, Chart::class], false),
        );
    }
}
