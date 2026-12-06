<?php

declare(strict_types=1);

namespace Pressjet\Tests\Support;

use Pressjet\Document;
use Pressjet\Flow;
use Pressjet\View;

use function Pressjet\chart;
use function Pressjet\document;
use function Pressjet\image;
use function Pressjet\page;
use function Pressjet\pageNumber;
use function Pressjet\svg;
use function Pressjet\text;
use function Pressjet\view;

/**
 * The conformance fixtures of `spec/fixtures`, and those same documents built with the SDK.
 */
final class Fixtures
{
    public const LOGO_BASE64 = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==';

    public static function path(string $name): string
    {
        return dirname(__DIR__, 4) . '/spec/fixtures/' . $name;
    }

    public static function json(string $name): mixed
    {
        $contents = file_get_contents(self::path($name));

        if ($contents === false) {
            throw new \RuntimeException('Missing fixture ' . $name);
        }

        return json_decode($contents, false, 512, JSON_THROW_ON_ERROR);
    }

    public static function logo(): string
    {
        return base64_decode(self::LOGO_BASE64, true) ?: throw new \LogicException('Bad logo fixture');
    }

    public static function invoice(): Document
    {
        return document(
            ['title' => 'Invoice INV-001', 'author' => 'Pressjet'],
            page(
                ['size' => 'A4', 'style' => ['padding' => 40, 'fontFamily' => 'Helvetica', 'fontSize' => 10, 'color' => '#111827']],
                view(
                    ['fixed' => true, 'style' => ['flexDirection' => 'row', 'justifyContent' => 'space-between', 'marginBottom' => 24]],
                    image(bytes: self::logo(), style: ['width' => 48, 'height' => 48]),
                    text(['style' => ['fontSize' => 20, 'fontWeight' => 'bold']], 'Invoice'),
                ),
                text([], 'Billed to ', text(['style' => ['fontWeight' => 'bold']], 'Acme Corp.')),
                view(
                    ['wrap' => false, 'style' => ['borderTopWidth' => 1, 'borderTopColor' => '#e5e7eb', 'paddingTop' => 8, 'marginTop' => 16]],
                    view(
                        ['style' => ['flexDirection' => 'row']],
                        text(['style' => ['flex' => 1]], 'Design work'),
                        text(['style' => ['width' => 80, 'textAlign' => 'right']], '$1,200.00'),
                    ),
                ),
                text(['break' => true], 'Terms and conditions'),
                pageNumber(
                    'Page {pageNumber} of {totalPages}',
                    style: ['position' => 'absolute', 'bottom' => 20, 'right' => 40, 'fontSize' => 8],
                ),
            ),
        );
    }

    public static function typography(): Document
    {
        $justified = ['width' => 262, 'textAlign' => 'justify', 'textWrap' => 'pretty', 'hyphens' => 'auto'];
        return document(
            ['title' => 'Typography fixture', 'lang' => 'en-US', 'hyphenationExceptions' => ['Press-jet']],
            page(
                ['size' => 'LETTER', 'style' => ['padding' => 54, 'fontFamily' => 'Archivo', 'fontSize' => 10.5, 'lineHeight' => 1.4, 'color' => '#111827']],
                text(
                    ['style' => ['width' => 262, 'fontSize' => 16, 'fontWeight' => 'bold', 'textWrap' => 'balance', 'marginBottom' => 12]],
                    'Typographic composition for long documents and short headings alike',
                ),
                text(
                    ['role' => 'paragraph', 'style' => $justified + ['marginBottom' => 14]],
                    'Typographic composition decides where every line ends. Pressjet chooses the breaks of a whole paragraph together, so no line is left much looser than the others, and it divides long words at their syllables when the language is known.',
                ),
                text(
                    ['role' => 'paragraph', 'lang' => 'es', 'style' => $justified + ['marginBottom' => 18]],
                    'La composición tipográfica decide dónde termina cada línea. Pressjet elige los cortes de todo el párrafo a la vez, de modo que ninguna línea queda mucho más abierta que las demás, y separa las palabras largas por sílabas cuando conoce el idioma.',
                ),
                view(
                    ['style' => ['width' => 262, 'fontVariantNumeric' => 'tabular-nums', 'marginBottom' => 18]],
                    self::amountRow('Design work', '$1,111.11', false),
                    self::amountRow('Print production', '$8,880.88', false),
                    self::amountRow('Total', '$9,991.99', true),
                ),
                text(
                    ['style' => ['width' => 262, 'fontFeatureSettings' => ['liga' => 0, 'zero' => 1], 'marginBottom' => 18]],
                    'Reference 0042-0420, set without ligatures and with a slashed zero.',
                ),
                text(
                    ['style' => ['width' => 262, 'maxLines' => 2, 'textOverflow' => 'ellipsis']],
                    'A long product description that would run to many lines in a card of this width is cut after the second line and ends with an ellipsis, so every card in a grid keeps the same height whatever its text.',
                ),
            ),
        );
    }

    /** The SVG logo of the paint fixture: a rounded square with a gradient fill. */
    public const PAINT_LOGO = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48">'
        . '<defs><linearGradient id="mark" x1="0" y1="0" x2="1" y2="1">'
        . '<stop offset="0" stop-color="#f59e0b"/><stop offset="1" stop-color="#ef4444"/>'
        . '</linearGradient></defs>'
        . '<rect width="48" height="48" rx="12" fill="url(#mark)"/>'
        . '<path d="M16 36V12h10a8 8 0 0 1 0 16h-4v8z" fill="#ffffff"/>'
        . '</svg>';

    /**
     * `charts.document.json` built with the SDK.
     */
    public static function charts(): Document
    {
        return document(
            ['title' => 'Charts fixture', 'lang' => 'en-US'],
            page(
                ['size' => 'LETTER', 'style' => ['padding' => 54, 'fontFamily' => 'Archivo', 'fontSize' => 10.5, 'lineHeight' => 1.4, 'color' => '#0f172a', 'gap' => 14]],
                text(['role' => 'heading', 'level' => 1, 'style' => ['fontSize' => 20, 'fontWeight' => 'bold']], 'Quarterly report'),
                chart(
                    'bar',
                    alt: 'Revenue and costs by quarter in thousands of dollars: revenue grows from 120 to 210, costs from 90 to 130.',
                    categories: ['Q1', 'Q2', 'Q3', 'Q4'],
                    series: [
                        ['name' => 'Revenue', 'values' => [120, 150, 180, 210], 'color' => '#2563eb'],
                        ['name' => 'Costs', 'values' => [90, 100, 115, 130]],
                    ],
                    legend: 'top',
                    dataTable: true,
                    axis: ['minimum' => 0, 'title' => 'USD thousands'],
                    style: ['width' => 460, 'height' => 220],
                    id: 'revenue',
                ),
                chart(
                    'bar',
                    alt: 'Orders by region and channel, stacked: the north leads with 70 orders.',
                    categories: ['North', 'South', 'West'],
                    series: [
                        ['name' => 'Web', 'values' => [40, 25, 30]],
                        ['name' => 'Store', 'values' => [20, 30, 15]],
                        ['name' => 'Phone', 'values' => [10, 5, 12]],
                    ],
                    stacked: true,
                    horizontal: true,
                    legend: 'bottom',
                    valueLabels: true,
                    style: ['width' => 460, 'height' => 200],
                ),
                chart(
                    'line',
                    alt: 'Visits per month rise from 12 thousand in January to 31 thousand in June.',
                    categories: ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun'],
                    series: [['name' => 'Visits', 'values' => [12, 15, 14, 22, 27, 31], 'color' => '#10b981']],
                    valueLabels: true,
                    grid: false,
                    style: ['width' => 460, 'height' => 180],
                ),
                chart(
                    'pie',
                    alt: 'Share of sales by product: hardware 55 percent, software 30 percent, services 15 percent.',
                    categories: ['Hardware', 'Software', 'Services'],
                    series: [['name' => 'Share', 'values' => [55, 30, 15]]],
                    legend: 'right',
                    valueLabels: true,
                    style: ['width' => 300, 'height' => 180],
                ),
                chart(
                    'scatter',
                    alt: 'Weight against height for two groups; both rise together.',
                    points: [
                        ['name' => 'Group A', 'values' => [[150, 52], [160, 58], [170, 66], [180, 77]]],
                        ['name' => 'Group B', 'values' => [[155, 50], [165, 59], [175, 64], [185, 80]]],
                    ],
                    legend: 'bottom',
                    axis: ['title' => 'Weight (kg)'],
                    style: ['width' => 360, 'height' => 220],
                ),
            ),
        );
    }

    public static function paint(): Document
    {
        return document(
            ['title' => 'Paint fixture', 'lang' => 'en-US'],
            page(
                ['size' => 'LETTER', 'style' => ['padding' => 54, 'fontFamily' => 'Archivo', 'fontSize' => 10.5, 'lineHeight' => 1.4, 'color' => '#0f172a', 'backgroundColor' => '#f1f5f9']],
                view(
                    ['style' => ['width' => 300, 'borderRadius' => 12, 'backgroundColor' => '#ffffff', 'boxShadow' => '0 6pt 18pt rgba(15, 23, 42, 0.18), 0 1pt 2pt #0f172a1f']],
                    view(
                        ['style' => [
                            'flexDirection' => 'row',
                            'alignItems' => 'center',
                            'gap' => 12,
                            'padding' => 18,
                            'borderTopLeftRadius' => 12,
                            'borderTopRightRadius' => 12,
                            'backgroundImage' => 'linear-gradient(135deg, #0ea5e9, #6366f1)',
                        ]],
                        svg(self::PAINT_LOGO, style: ['width' => 36, 'height' => 36], alt: 'Pressjet logo'),
                        text(
                            ['role' => 'heading', 'level' => 1, 'style' => ['fontSize' => 16, 'fontWeight' => 'bold', 'color' => '#ffffff']],
                            'Paint and vector',
                        ),
                    ),
                    view(
                        ['style' => ['padding' => 18, 'gap' => 10]],
                        text(
                            ['role' => 'paragraph'],
                            'The header is a linear gradient, the card casts a blurred shadow that follows its rounded corners, and the logo is SVG artwork with a gradient fill, kept as vectors.',
                        ),
                        view(['style' => [
                            'height' => 48,
                            'borderRadius' => 8,
                            'backgroundColor' => '#e2e8f0',
                            'backgroundImage' => 'radial-gradient(circle at 25% 75%, #ffffff, rgba(99, 102, 241, 0.35))',
                        ]]),
                    ),
                ),
            ),
        );
    }

    private static function amountRow(string $label, string $amount, bool $bold): View
    {
        return view(
            ['style' => ['flexDirection' => 'row']],
            text(['style' => $bold ? ['flex' => 1, 'fontWeight' => 'bold'] : ['flex' => 1]], $label),
            text(
                ['style' => $bold ? ['width' => 80, 'textAlign' => 'right', 'fontWeight' => 'bold'] : ['width' => 80, 'textAlign' => 'right']],
                $amount,
            ),
        );
    }

    public static function terms(): Flow
    {
        return new Flow(
            page: ['width' => 612, 'height' => 792, 'margin' => 48],
            defaults: ['size' => 11, 'gap' => 6],
            title: 'Terms',
            commands: [
                Flow::text('Terms of service', font: 'bold', size: 16, gap: 12),
                Flow::text('These terms apply to every order.'),
                Flow::space(12),
                Flow::pageBreak(),
                Flow::text('Second page'),
            ],
            footer: ['text' => 'Page {pageNumber} of {totalPages}', 'x' => 48, 'y' => 24, 'size' => 8, 'color' => [0.4, 0.4, 0.4]],
        );
    }
}
