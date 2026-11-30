<?php

declare(strict_types=1);

namespace Pressjet;

/** An interactive text field or checkbox, placed directly on a page. */
final class Field extends Node
{
    public const PROPERTIES = ['kind', 'name', 'label', 'style', 'value', 'readOnly', 'required'];

    /** @param array<mixed> $properties */
    public function __construct(array $properties)
    {
        parent::__construct('field', self::properties('field', $properties, self::PROPERTIES), []);
    }
}
