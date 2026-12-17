<?php

declare(strict_types=1);

namespace Pressjet;

/**
 * A bar, line, area, pie, donut or scatter chart. The engine draws it as one figure that never
 * splits across pages; with `dataTable` it also carries every number for assistive technology.
 */
final class Chart extends Node
{
    public const PROPERTIES = [
        'kind',
        'alt',
        'categories',
        'series',
        'points',
        'stacked',
        'horizontal',
        'legend',
        'valueLabels',
        'grid',
        'dataTable',
        'axis',
        'style',
        'keepWithNext',
        'break',
        'id',
    ];

    public const SERIES_PROPERTIES = ['name', 'values', 'color'];

    public const AXIS_PROPERTIES = ['minimum', 'maximum', 'title'];

    /**
     * @param string $kind `bar`, `line`, `area`, `pie`, `donut` or `scatter`.
     * @param string|null $alt What the chart shows, for assistive technology. PDF/UA needs it.
     * @param list<string>|null $categories The category of each value, or each slice's name for
     *                                      a pie or donut (up to 366).
     * @param list<array{name?: string, values: list<int|float>, color?: string}>|null $series
     *        For bar, line, area, pie and donut charts: 1 to 12 series, each with its `values`,
     *        one per category. A pie or donut takes exactly one.
     * @param list<array{name?: string, values: list<array{int|float, int|float}>, color?: string}>|null $points
     *        For scatter charts: 1 to 12 series of `[x, y]` points.
     * @param bool|null $stacked Each series sits on the ones before it.
     * @param bool|null $horizontal Bars grow from the left, categories run down the side.
     * @param 'none'|'top'|'bottom'|'right'|null $legend Where the legend goes.
     * @param bool|null $valueLabels Write each value at its bar, point or slice.
     * @param bool|null $grid Grid lines at the axis ticks; `true` when absent.
     * @param bool|null $dataTable Add an invisible table so tagged output carries every number.
     * @param array{minimum?: int|float, maximum?: int|float, title?: string}|null $axis The value
     *        axis.
     * @param array<mixed>|null $style `width` and `height` are the chart's size in points (by
     *                                 default 360 by 200), `fontSize` the size of its labels.
     * @param bool|null $keepWithNext No page break between the chart and the next node.
     * @param bool|'page'|null $break Start the chart on a new page.
     * @param string|null $id A unique name, matching `^[A-Za-z0-9_.:-]{1,64}$`: the layout report
     *                        lists where the chart was placed.
     */
    public function __construct(
        string $kind,
        ?string $alt = null,
        ?array $categories = null,
        ?array $series = null,
        ?array $points = null,
        ?bool $stacked = null,
        ?bool $horizontal = null,
        ?string $legend = null,
        ?bool $valueLabels = null,
        ?bool $grid = null,
        ?bool $dataTable = null,
        ?array $axis = null,
        ?array $style = null,
        ?bool $keepWithNext = null,
        bool|string|null $break = null,
        ?string $id = null,
    ) {
        parent::__construct(
            'chart',
            self::properties('chart', [
                'kind' => $kind,
                'alt' => $alt,
                'categories' => $categories,
                'series' => $series === null ? null : self::seriesList('series', $series),
                'points' => $points === null ? null : self::seriesList('points', $points),
                'stacked' => $stacked,
                'horizontal' => $horizontal,
                'legend' => $legend,
                'valueLabels' => $valueLabels,
                'grid' => $grid,
                'dataTable' => $dataTable,
                'axis' => $axis === null ? null : self::properties('chart axis', $axis, self::AXIS_PROPERTIES),
                'style' => $style,
                'keepWithNext' => $keepWithNext,
                'break' => $break,
                'id' => $id,
            ], self::PROPERTIES),
            [],
        );
    }

    /**
     * Styles, series and the axis are written as JSON objects, even when empty.
     *
     * @return array{type: string, properties: object, children: list<string|Node>}
     */
    public function jsonSerialize(): array
    {
        $properties = $this->properties;

        foreach (['style', 'axis'] as $key) {
            if (isset($properties[$key]) && is_array($properties[$key])) {
                $properties[$key] = (object) $properties[$key];
            }
        }

        foreach (['series', 'points'] as $key) {
            if (isset($properties[$key]) && is_array($properties[$key])) {
                $properties[$key] = array_map(
                    static fn (mixed $item): mixed => is_array($item) ? (object) $item : $item,
                    $properties[$key],
                );
            }
        }

        return [
            'type' => $this->type,
            'properties' => (object) $properties,
            'children' => $this->children,
        ];
    }

    /**
     * @param array<mixed> $list
     *
     * @return list<array<string, mixed>>
     */
    private static function seriesList(string $key, array $list): array
    {
        if (!array_is_list($list)) {
            throw new \InvalidArgumentException(sprintf('A chart\'s %s must be a list of series', $key));
        }

        $valid = [];

        foreach ($list as $item) {
            if (!is_array($item)) {
                throw new \InvalidArgumentException(sprintf(
                    'A chart series must be an array, %s given',
                    get_debug_type($item),
                ));
            }

            $series = self::properties('chart series', $item, self::SERIES_PROPERTIES);

            if (!isset($series['values']) || !is_array($series['values']) || !array_is_list($series['values'])) {
                throw new \InvalidArgumentException('A chart series needs `values`, a list');
            }

            $valid[] = $series;
        }

        return $valid;
    }
}
