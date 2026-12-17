<?php

declare(strict_types=1);

namespace Pressjet\Tests\Unit;

use PHPUnit\Framework\TestCase;
use Pressjet\Node;

use function Pressjet\barcode;
use function Pressjet\chart;
use function Pressjet\document;
use function Pressjet\image;
use function Pressjet\page;
use function Pressjet\pageNumber;
use function Pressjet\table;
use function Pressjet\text;
use function Pressjet\view;

final class BuildersTest extends TestCase
{
    public function testEmptyPropertiesSerializeAsAnObject(): void
    {
        self::assertSame('{"type":"text","properties":{},"children":["Hi"]}', text([], 'Hi')->toJson());
        self::assertSame(
            '{"type":"view","properties":{"style":{}},"children":[]}',
            view(['style' => []])->toJson(),
        );
    }

    public function testNothingIsDroppedAndListsAreFlattened(): void
    {
        $paid = self::isPaid();
        $items = ['One', ['Two', null, ['Three']]];

        $paragraph = text([], $paid ? 'Paid' : null, false, $items, 4, 2.5);

        self::assertSame(['One', 'Two', 'Three', '4', '2.5'], $paragraph->children);
    }

    private static function isPaid(): bool
    {
        return random_int(0, 1) > 1;
    }

    public function testIteratorsAreFlattened(): void
    {
        $rows = (static function (): \Generator {
            yield text([], 'A');
            yield text([], 'B');
        })();

        $children = view([], $rows)->children;

        self::assertCount(2, $children);
        self::assertContainsOnlyInstancesOf(Node::class, $children);
    }

    public function testViewAcceptsKeepTogether(): void
    {
        self::assertSame(['keepTogether' => true], view(['keepTogether' => true])->properties);
    }

    public function testNodesAcceptStructureAndPaginationProperties(): void
    {
        self::assertSame(
            ['keepWithNext' => true, 'role' => 'section', 'id' => 'parties'],
            view(['keepWithNext' => true, 'role' => 'section', 'id' => 'parties'])->properties,
        );
        self::assertSame(
            ['keepWithNext' => true, 'keepTogether' => true, 'role' => 'heading', 'level' => 2, 'id' => 'rent'],
            text(['keepWithNext' => true, 'keepTogether' => true, 'role' => 'heading', 'level' => 2, 'id' => 'rent'], 'Rent')
                ->properties,
        );
        self::assertSame(
            ['src' => 'AAAA', 'keepWithNext' => true, 'role' => 'figure', 'alt' => 'Floor plan', 'id' => 'plan'],
            image(src: 'AAAA', keepWithNext: true, role: 'figure', alt: 'Floor plan', id: 'plan')->properties,
        );
    }

    public function testDocumentAcceptsLanguageDateAndConformance(): void
    {
        $lease = document([
            'title' => 'Lease',
            'lang' => 'es-MX',
            'created' => new \DateTimeImmutable('2026-11-01T10:00:00+01:00'),
            'conformance' => ['pdf-a-2b', 'pdf-ua-1'],
        ]);

        self::assertSame([
            'title' => 'Lease',
            'lang' => 'es-MX',
            'created' => '2026-11-01T09:00:00Z',
            'conformance' => ['pdf-a-2b', 'pdf-ua-1'],
        ], $lease->properties);
        self::assertSame(['created' => '2026-11-01T09:00:00Z'], document(['created' => '2026-11-01T09:00:00Z'])->properties);
    }

    public function testPageSizeIsAString(): void
    {
        self::assertSame(['size' => 'A4 landscape'], page(['size' => 'A4 landscape'])->properties);
        self::assertSame(['size' => '210mm 297mm'], page(['size' => '210mm 297mm'])->properties);
    }

    public function testNewStyleKeysAndAnyFontFamily(): void
    {
        $style = [
            'display' => 'block',
            'boxSizing' => 'content-box',
            'marginVertical' => '6 12',
            'fontFamily' => 'Brand, Archivo, sans-serif',
            'fontStyle' => 'italic',
            'textDecoration' => 'underline line-through',
            'orphans' => 3,
            'widows' => 3,
            'borderTop' => '1 solid #ddd',
            'borderLeftStyle' => 'dashed',
            'borderStyle' => 'hidden',
            'transform' => 'rotate(-30deg) scale(1.2)',
            'transformOrigin' => 'left top',
        ];

        self::assertSame($style, text(['style' => $style], 'Draft')->properties['style']);
    }

    public function testUnsetPropertiesAreOmitted(): void
    {
        $node = view(['fixed' => null, 'wrap' => false, 'style' => ['flex' => 1], 'break' => null]);

        self::assertSame('{"type":"view","properties":{"wrap":false,"style":{"flex":1}},"children":[]}', $node->toJson());
    }

    public function testUnknownStyleKeyThrows(): void
    {
        $this->expectException(\InvalidArgumentException::class);
        $this->expectExceptionMessage('Unknown style property "colour"');

        text(['style' => ['colour' => 'red']], 'x');
    }

    public function testUnknownPropertyThrows(): void
    {
        $this->expectException(\InvalidArgumentException::class);
        $this->expectExceptionMessage('Unknown page property "margin"');

        page(['margin' => 10]);
    }

    public function testStringsOutsideTextThrow(): void
    {
        $this->expectException(\InvalidArgumentException::class);
        $this->expectExceptionMessage('A view cannot hold a string');

        // @phpstan-ignore argument.type (a refused child is the point of the test)
        view([], 'loose text');
    }

    public function testWrongNodeThrows(): void
    {
        $this->expectException(\InvalidArgumentException::class);
        $this->expectExceptionMessage('A document cannot hold a view node');

        // @phpstan-ignore argument.type (a refused child is the point of the test)
        document([], view([]));
    }

    public function testImageBytesAreBase64Encoded(): void
    {
        self::assertSame(base64_encode("\x89PNG\x00\xff"), image(bytes: "\x89PNG\x00\xff")->properties['src']);
    }

    public function testImageSrcIsSentUnchanged(): void
    {
        $src = 'data:image/png;base64,AAAA';

        self::assertSame($src, image(src: $src)->properties['src']);
    }

    public function testImageNeedsExactlyOneSource(): void
    {
        $this->expectException(\InvalidArgumentException::class);

        image(src: 'AAAA', bytes: 'raw');
    }

    public function testBarcodeIsALeafWithItsSymbologySettings(): void
    {
        $code = barcode(
            'pdf417',
            'OH-2026-0417|{pageNumber}/{totalPages}',
            errorCorrection: 3,
            columns: 6,
            style: ['width' => 200, 'height' => 60, 'color' => '#1F2937'],
            keepWithNext: true,
            role: 'figure',
            alt: 'Lease reference',
            id: 'reference',
        );

        self::assertSame(
            '{"type":"barcode","properties":{"format":"pdf417","value":"OH-2026-0417|{pageNumber}/{totalPages}",'
            . '"errorCorrection":3,"columns":6,"style":{"width":200,"height":60,"color":"#1F2937"},'
            . '"keepWithNext":true,"role":"figure","alt":"Lease reference","id":"reference"},"children":[]}',
            $code->toJson(),
        );
        self::assertSame(['format' => 'qr', 'value' => 'https://example.com', 'errorCorrection' => 'H'], barcode('qr', 'https://example.com', 'H')->properties);
    }

    public function testBarcodesGoWhereImagesGo(): void
    {
        $code = barcode('datamatrix', 'OH-2026-0417');

        self::assertSame([$code], page([], $code)->children);
        self::assertSame([$code], view([], $code)->children);
    }

    public function testBarcodeInsideTextThrows(): void
    {
        $this->expectException(\InvalidArgumentException::class);
        $this->expectExceptionMessage('A text cannot hold a barcode node');

        // @phpstan-ignore argument.type (a refused child is the point of the test)
        text([], barcode('qr', 'x'));
    }

    public function testDocumentAcceptsVerification(): void
    {
        $verification = ['id' => 'OH-2026-0417', 'url' => 'https://verify.example/check', 'position' => 'left-edge', 'size' => 54, 'caption' => false];

        self::assertSame(
            '{"type":"document","properties":{"verification":{"id":"OH-2026-0417","url":"https://verify.example/check",'
            . '"position":"left-edge","size":54,"caption":false}},"children":[]}',
            document(['verification' => $verification])->toJson(),
        );
    }

    public function testUnknownVerificationKeyThrows(): void
    {
        $this->expectException(\InvalidArgumentException::class);
        $this->expectExceptionMessage('Unknown verification property "key"');

        document(['verification' => ['id' => 'OH-1', 'key' => 'secret']]);
    }

    public function testPageNumberDefaults(): void
    {
        self::assertSame(
            '{"type":"text","properties":{"fixed":true,"pageNumberText":"{pageNumber} / {totalPages}"},"children":[]}',
            pageNumber()->toJson(),
        );
    }

    public function testTableBuildsColumnsAndRows(): void
    {
        self::assertSame('{"type":"table","properties":{"columns":["Item"]},"children":[]}', table(['Item'])->toJson());

        $table = table(
            ['Item', ['header' => 'Qty', 'width' => 60, 'align' => 'right', 'style' => ['color' => '#333333']]],
            [['Widget', 2.5], [null, text([], 'n/a')]],
            headerStyle: ['fontSize' => 9],
            rowStyle: [],
            repeatHeader: false,
            keepWithNext: true,
            break: true,
            id: 'items',
        );

        self::assertSame(
            '{"type":"table","properties":{"columns":["Item",{"header":"Qty","width":60,"align":"right",'
            . '"style":{"color":"#333333"}}],"rows":[["Widget",2.5],[null,{"type":"text","properties":{},'
            . '"children":["n/a"]}]],"headerStyle":{"fontSize":9},"rowStyle":{},"repeatHeader":false,'
            . '"keepWithNext":true,"break":true,"id":"items"},"children":[]}',
            $table->toJson(),
        );
        self::assertSame([$table], page([], $table)->children);
        self::assertSame([$table], view([], $table)->children);
    }

    public function testTableRefusesAnUnknownColumnKeyAndABadCell(): void
    {
        try {
            table([['header' => 'Qty', 'colspan' => 2]]);
            self::fail('an unknown column key was accepted');
        } catch (\InvalidArgumentException $error) {
            self::assertStringContainsString('Unknown table column property "colspan"', $error->getMessage());
        }

        $this->expectException(\InvalidArgumentException::class);
        $this->expectExceptionMessage('A table cell cannot hold a bool');

        // @phpstan-ignore argument.type (a refused cell is the point of the test)
        table(['Paid'], [[true]]);
    }

    public function testChartBuildsFromAKindAndData(): void
    {
        self::assertSame('{"type":"chart","properties":{"kind":"pie"},"children":[]}', chart('pie')->toJson());

        $chart = chart(
            'bar',
            alt: 'Sales',
            categories: ['A', 'B'],
            series: [['name' => 'Units', 'values' => [1, 2.5], 'color' => '#2563eb']],
            stacked: true,
            grid: false,
            legend: 'top',
            axis: ['minimum' => 0, 'title' => 'Units'],
            style: ['width' => 300],
            id: 'sales',
        );

        self::assertSame(
            '{"type":"chart","properties":{"kind":"bar","alt":"Sales","categories":["A","B"],'
            . '"series":[{"name":"Units","values":[1,2.5],"color":"#2563eb"}],"stacked":true,"legend":"top",'
            . '"grid":false,"axis":{"minimum":0,"title":"Units"},"style":{"width":300},"id":"sales"},"children":[]}',
            $chart->toJson(),
        );
        self::assertSame([$chart], page([], $chart)->children);
        self::assertSame([$chart], view([], $chart)->children);
    }

    public function testChartRefusesAnUnknownKeyAndAnUnlistedSeries(): void
    {
        try {
            chart('bar', series: [['values' => [1], 'label' => 'x']]);
            self::fail('an unknown series key was accepted');
        } catch (\InvalidArgumentException $error) {
            self::assertStringContainsString('Unknown chart series property "label"', $error->getMessage());
        }

        $this->expectException(\InvalidArgumentException::class);
        $this->expectExceptionMessage('A chart series needs `values`, a list');

        // @phpstan-ignore argument.type (a series without values is the point of the test)
        chart('bar', series: [['name' => 'x']]);
    }

    public function testHideOnFirstPageIsAcceptedWhereFixedIs(): void
    {
        self::assertSame(
            '{"type":"view","properties":{"fixed":true,"hideOnFirstPage":true},"children":[]}',
            view(['fixed' => true, 'hideOnFirstPage' => true])->toJson(),
        );
        self::assertSame(['format' => 'qr', 'value' => 'x', 'fixed' => true, 'hideOnFirstPage' => true], barcode('qr', 'x', fixed: true, hideOnFirstPage: true)->properties);
        self::assertSame(
            '{"type":"text","properties":{"fixed":true,"hideOnFirstPage":true,"pageNumberText":"{pageNumber} / {totalPages}"},"children":[]}',
            pageNumber(hideOnFirstPage: true)->toJson(),
        );
    }

    public function testBreakPageIsSent(): void
    {
        self::assertSame(
            '{"type":"view","properties":{"break":"page"},"children":[]}',
            view(['break' => 'page'])->toJson(),
        );
        self::assertSame(['format' => 'qr', 'value' => 'x', 'break' => 'page'], barcode('qr', 'x', break: 'page')->properties);
    }
}
