<?php

declare(strict_types=1);

namespace Pressjet;

/**
 * A table from columns and rows. The engine lays it out as views: a header row that repeats on
 * every page the table reaches, and one row per entry of `rows` that is never split.
 */
final class Table extends Node
{
    public const PROPERTIES = [
        'columns',
        'rows',
        'style',
        'headerStyle',
        'rowStyle',
        'repeatHeader',
        'keepWithNext',
        'break',
        'id',
    ];

    public const COLUMN_PROPERTIES = ['header', 'width', 'align', 'style'];

    private const CELL_NODES = [View::class, Text::class, Image::class, Barcode::class, Svg::class, Table::class, Chart::class];

    /**
     * @param array<mixed> $columns 1 to 50 columns, left to right: a header string, or an array
     *                              of `header`, `width`, `align` and `style`.
     * @param iterable<mixed>|null $rows Each row lists one cell per column: a string, a number,
     *                                   null for an empty cell, or a {@see View}, {@see Text},
     *                                   {@see Image}, {@see Barcode}, {@see Svg} or {@see Table}
     *                                   node.
     * @param array<mixed>|null $style Styles of the table's view.
     * @param array<mixed>|null $headerStyle Styles of the header row, over its defaults.
     * @param array<mixed>|null $rowStyle Styles of each body row, over its defaults.
     * @param bool|null $repeatHeader `false` prints the header row only on the table's first page.
     * @param bool|null $keepWithNext No page break between the table and the next node.
     * @param bool|'page'|null $break Start the table on a new page.
     * @param string|null $id A unique name, matching `^[A-Za-z0-9_.:-]{1,64}$`: the layout report
     *                        lists where the table was placed.
     */
    public function __construct(
        array $columns,
        ?iterable $rows = null,
        ?array $style = null,
        ?array $headerStyle = null,
        ?array $rowStyle = null,
        ?bool $repeatHeader = null,
        ?bool $keepWithNext = null,
        bool|string|null $break = null,
        ?string $id = null,
    ) {
        parent::__construct(
            'table',
            self::properties('table', [
                'columns' => self::columns($columns),
                'rows' => $rows === null ? null : self::rows($rows),
                'style' => $style,
                'headerStyle' => $headerStyle === null ? null : Style::validate($headerStyle),
                'rowStyle' => $rowStyle === null ? null : Style::validate($rowStyle),
                'repeatHeader' => $repeatHeader,
                'keepWithNext' => $keepWithNext,
                'break' => $break,
                'id' => $id,
            ], self::PROPERTIES),
            [],
        );
    }

    /**
     * Styles and columns are written as JSON objects, even when empty.
     *
     * @return array{type: string, properties: object, children: list<string|Node>}
     */
    public function jsonSerialize(): array
    {
        $properties = $this->properties;

        foreach (['style', 'headerStyle', 'rowStyle'] as $key) {
            if (isset($properties[$key]) && is_array($properties[$key])) {
                $properties[$key] = (object) $properties[$key];
            }
        }

        if (isset($properties['columns']) && is_array($properties['columns'])) {
            $properties['columns'] = array_map(static function (mixed $column): mixed {
                if (!is_array($column)) {
                    return $column;
                }

                if (isset($column['style']) && is_array($column['style'])) {
                    $column['style'] = (object) $column['style'];
                }

                return (object) $column;
            }, $properties['columns']);
        }

        return [
            'type' => $this->type,
            'properties' => (object) $properties,
            'children' => $this->children,
        ];
    }

    /**
     * @param array<mixed> $columns
     *
     * @return list<string|array<string, mixed>>
     */
    private static function columns(array $columns): array
    {
        if ($columns === [] || count($columns) > 50 || !array_is_list($columns)) {
            throw new \InvalidArgumentException('A table needs a list of 1 to 50 columns');
        }

        $valid = [];

        foreach ($columns as $column) {
            if (is_string($column)) {
                $valid[] = $column;
            } elseif (is_array($column)) {
                $valid[] = self::properties('table column', $column, self::COLUMN_PROPERTIES);
            } else {
                throw new \InvalidArgumentException(sprintf(
                    'A table column must be a header string or an array, %s given',
                    get_debug_type($column),
                ));
            }
        }

        return $valid;
    }

    /**
     * @param iterable<mixed> $rows
     *
     * @return list<list<string|int|float|Node|null>>
     */
    private static function rows(iterable $rows): array
    {
        $valid = [];

        foreach ($rows as $row) {
            if (!is_iterable($row)) {
                throw new \InvalidArgumentException(sprintf(
                    'A table row must be a list of cells, %s given',
                    get_debug_type($row),
                ));
            }

            $cells = [];

            foreach ($row as $cell) {
                if ($cell === null || is_string($cell) || is_int($cell) || is_float($cell)) {
                    $cells[] = $cell;
                } elseif ($cell instanceof Node && in_array($cell::class, self::CELL_NODES, true)) {
                    $cells[] = $cell;
                } else {
                    $name = $cell instanceof Node ? $cell->type . ' node' : get_debug_type($cell);

                    throw new \InvalidArgumentException(sprintf('A table cell cannot hold a %s', $name));
                }
            }

            $valid[] = $cells;
        }

        return $valid;
    }
}
