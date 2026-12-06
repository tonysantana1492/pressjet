<?php

declare(strict_types=1);

namespace Pressjet;

/**
 * A node of the document tree: `{type, properties, children}`, serializable with
 * `json_encode()` exactly as `spec/document.schema.json` expects.
 *
 * Build nodes with the functions in `src/functions.php` ({@see document()}, {@see page()},
 * {@see view()}, {@see text()}, {@see image()}, {@see barcode()}, {@see svg()}, {@see table()}, {@see chart()},
 * {@see pageNumber()}) or their constructors.
 */
abstract class Node implements \JsonSerializable
{
    /**
     * @param string $type The node type: `document`, `page`, `view`, `text`, `image`,
     *                     `barcode`, `svg`, `table` or `chart`.
     * @param array<string, mixed> $properties The set properties; unset ones are absent.
     * @param list<string|Node> $children
     */
    protected function __construct(
        public readonly string $type,
        public readonly array $properties,
        public readonly array $children,
    ) {
    }

    /**
     * @return array{type: string, properties: object, children: list<string|Node>}
     */
    public function jsonSerialize(): array
    {
        $properties = $this->properties;

        if (isset($properties['style']) && is_array($properties['style'])) {
            $properties['style'] = (object) $properties['style'];
        }

        return [
            'type' => $this->type,
            'properties' => (object) $properties,
            'children' => $this->children,
        ];
    }

    /**
     * The node as JSON.
     *
     * @param int $flags Extra `json_encode()` flags, such as `JSON_PRETTY_PRINT`.
     *
     * @throws \JsonException When a string is not valid UTF-8.
     */
    public function toJson(int $flags = 0): string
    {
        return json_encode($this, $flags | JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
    }

    /**
     * Checks property keys and drops null values.
     *
     * @param array<mixed> $properties
     * @param list<string> $allowed
     *
     * @return array<string, mixed>
     */
    protected static function properties(string $type, array $properties, array $allowed): array
    {
        $valid = [];

        foreach ($properties as $key => $value) {
            if (!is_string($key) || !in_array($key, $allowed, true)) {
                throw new \InvalidArgumentException(sprintf(
                    'Unknown %s property "%s"; a %s accepts: %s',
                    $type,
                    $key,
                    $type,
                    implode(', ', $allowed),
                ));
            }

            if ($value === null) {
                continue;
            }

            if ($key === 'style') {
                if (!is_array($value)) {
                    throw new \InvalidArgumentException(sprintf(
                        'The %s style must be an array, %s given',
                        $type,
                        get_debug_type($value),
                    ));
                }

                $value = Style::validate($value);
            }

            $valid[$key] = $value;
        }

        return $valid;
    }

    /**
     * Flattens children, drops null and false, turns numbers into strings when text is
     * allowed, and refuses anything else.
     *
     * @param iterable<mixed> $children
     * @param list<class-string<Node>> $nodes The node classes this parent may hold.
     * @param bool $text Whether strings and numbers are allowed.
     *
     * @return list<string|Node>
     */
    protected static function children(string $type, iterable $children, array $nodes, bool $text): array
    {
        $flat = [];

        foreach ($children as $child) {
            if ($child === null || $child === false) {
                continue;
            }

            if ($child instanceof Node) {
                if (!in_array($child::class, $nodes, true)) {
                    throw self::refusedChild($type, $child);
                }

                $flat[] = $child;
            } elseif (is_iterable($child)) {
                array_push($flat, ...self::children($type, $child, $nodes, $text));
            } elseif ($text && is_string($child)) {
                $flat[] = $child;
            } elseif ($text && (is_int($child) || is_float($child))) {
                $flat[] = (string) $child;
            } else {
                throw self::refusedChild($type, $child);
            }
        }

        return $flat;
    }

    private static function refusedChild(string $type, mixed $child): \InvalidArgumentException
    {
        $name = $child instanceof Node ? $child->type . ' node' : get_debug_type($child);

        return new \InvalidArgumentException(sprintf('A %s cannot hold a %s', $type, $name));
    }
}
