<?php

declare(strict_types=1);

namespace Pressjet;

/**
 * A paragraph. Strings are its text; nested text nodes are spans with their own style.
 */
final class Text extends Node
{
    public const PROPERTIES = [
        'resizeGrip',
        'style',
        'fixed',
        'hideOnFirstPage',
        'wrap',
        'break',
        'pageNumberText',
        'floatExclusion',
        'firstLine',
        'sharedColumn',
        'columnWidth',
        'columnShare',
        'keepWithNext',
        'keepTogether',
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
        'href',
        'breakSide',
        'inlineMiddle',
        'namedStrings',
        'marginContent',
        'pageTarget',
        'textTarget',
        'targetStyle',
        'leader',
        'footnoteCall',
        'footnoteBlock',
        'endnoteReference',
    ];

    /**
     * @param array<mixed> $properties
     * @param iterable<mixed> $children Strings, numbers (sent as strings), {@see Text} and
     *                                  {@see Image} nodes.
     */
    public function __construct(array $properties = [], iterable $children = [])
    {
        parent::__construct(
            'text',
            self::properties('text', $properties, self::PROPERTIES),
            self::children('text', $children, [Text::class, Image::class], true),
        );
    }
}
