<?php

declare(strict_types=1);

namespace Pressjet;

/** An interactive PDF form field, placed directly on a page. */
final class Field extends Node
{
    public const PROPERTIES = [
        'resizeGrip',
        'kind', 'name', 'label', 'style', 'value', 'readOnly', 'required', 'placeholder', 'placeholderColor',
        'defaultValue', 'option', 'optionLabel', 'options', 'multiple', 'tabIndex', 'break', 'appearance',
        'inlineMiddle', 'selectedIndices', 'listRows',
    ];

    /** @param array<mixed> $properties */
    public function __construct(array $properties)
    {
        // The schema accepts an empty appearance object.
        if (isset($properties['appearance']) && is_array($properties['appearance'])) {
            $properties['appearance'] = (object) $properties['appearance'];
        }

        parent::__construct('field', self::properties('field', $properties, self::PROPERTIES), []);
    }
}
