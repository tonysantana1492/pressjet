<?php

declare(strict_types=1);

namespace Pressjet\Tests\Unit;

use PHPUnit\Framework\TestCase;
use Pressjet\Barcode;
use Pressjet\DiagnosticCode;
use Pressjet\Document;
use Pressjet\Field;
use Pressjet\Image;
use Pressjet\Node;
use Pressjet\Page;
use Pressjet\Style;
use Pressjet\Table;
use Pressjet\Tests\Support\Fixtures;
use Pressjet\Text;
use Pressjet\View;

final class ConformanceTest extends TestCase
{
    public function testInvoiceBuildsTheFixture(): void
    {
        $built = json_decode(Fixtures::invoice()->toJson(), false, 512, JSON_THROW_ON_ERROR);

        self::assertEquals(Fixtures::json('invoice.document.json'), $built);
    }

    public function testTypographyBuildsTheFixture(): void
    {
        $built = json_decode(Fixtures::typography()->toJson(), false, 512, JSON_THROW_ON_ERROR);

        self::assertEquals(Fixtures::json('typography.document.json'), $built);
    }

    public function testPaintBuildsTheFixture(): void
    {
        $built = json_decode(Fixtures::paint()->toJson(), false, 512, JSON_THROW_ON_ERROR);

        self::assertEquals(Fixtures::json('paint.document.json'), $built);
    }

    public function testChartsBuildTheFixture(): void
    {
        $built = json_decode(Fixtures::charts()->toJson(), false, 512, JSON_THROW_ON_ERROR);

        self::assertEquals(Fixtures::json('charts.document.json'), $built);
    }

    public function testTermsFlowBuildsTheFixture(): void
    {
        $built = json_decode(json_encode(Fixtures::terms(), JSON_THROW_ON_ERROR), false, 512, JSON_THROW_ON_ERROR);

        self::assertEquals(Fixtures::json('terms.flow.json'), $built);
    }

    /**
     * The lease fixture uses the structure, pagination and conformance properties; every node
     * of it builds with the SDK's node classes and serializes back to the same JSON.
     */
    public function testLeaseBuildsTheFixture(): void
    {
        $fixture = Fixtures::json('lease.document.json');

        $built = json_decode(self::build($fixture)->toJson(), false, 512, JSON_THROW_ON_ERROR);

        self::assertEquals($fixture, $built);
    }

    /**
     * The verified fixture uses barcodes of every format and the document's `verification`
     * property; it builds with the SDK's node classes and serializes back to the same JSON.
     */
    public function testVerifiedBuildsTheFixture(): void
    {
        $fixture = Fixtures::json('verified.document.json');

        $built = json_decode(self::build($fixture)->toJson(), false, 512, JSON_THROW_ON_ERROR);

        self::assertEquals($fixture, $built);
    }

    public function testAssociatedFilesSerializeWithTheirOriginalBytes(): void
    {
        $file = [
            'name' => 'invoice.json',
            'mediaType' => 'application/json',
            'description' => 'Original invoice data',
            'relationship' => 'data',
            'base64' => base64_encode('{"invoice":42}'),
        ];
        $document = \Pressjet\document([
            'conformance' => 'pdf-a-3b',
            'associatedFiles' => [$file],
        ], new Page());

        $json = json_decode($document->toJson(), true, 512, JSON_THROW_ON_ERROR);

        self::assertIsArray($json);
        self::assertIsArray($json['properties']);
        self::assertSame([$file], $json['properties']['associatedFiles']);
    }

    public function testPagePreservesAnUncheckedField(): void
    {
        $field = \Pressjet\field([
            'kind' => 'checkbox',
            'name' => 'accept',
            'label' => 'Accept',
            'style' => ['width' => 18, 'height' => 18],
            'value' => false,
        ]);
        $page = \Pressjet\page([], $field);

        self::assertSame([$field], $page->children);
        self::assertFalse($field->properties['value']);
    }

    public function testChoiceFieldPreservesOptionsAndEmptyAppearance(): void
    {
        $field = \Pressjet\field([
            'kind' => 'listbox',
            'name' => 'delivery',
            'label' => 'Delivery options',
            'style' => ['width' => 100, 'height' => 40],
            'options' => [['value' => 'email', 'label' => 'Email'], 'Print'],
            'multiple' => true,
            'defaultValue' => ['email'],
            'appearance' => [],
        ]);

        $json = $field->toJson();
        self::assertStringContainsString('"options":[{"value":"email","label":"Email"},"Print"]', $json);
        self::assertStringContainsString('"defaultValue":["email"]', $json);
        self::assertStringContainsString('"appearance":{}', $json);
    }

    public function testRadioFieldKeepsItsGroupAndOptionNames(): void
    {
        $field = \Pressjet\field([
            'kind' => 'radio',
            'name' => 'contact',
            'label' => 'Contacto preferido',
            'option' => 'email',
            'optionLabel' => 'Correo',
            'style' => ['width' => 18, 'height' => 18],
        ]);

        self::assertSame('Contacto preferido', $field->properties['label']);
        self::assertSame('Correo', $field->properties['optionLabel']);
    }

    public function testVerificationKeysMatchTheSchema(): void
    {
        $fields = self::definition('document')->properties;
        self::assertInstanceOf(\stdClass::class, $fields);
        $propertiesField = $fields->properties;
        self::assertInstanceOf(\stdClass::class, $propertiesField);
        $documentProperties = $propertiesField->properties;
        self::assertInstanceOf(\stdClass::class, $documentProperties);
        $verification = $documentProperties->verification;
        self::assertInstanceOf(\stdClass::class, $verification);
        $verificationProperties = $verification->properties;
        self::assertInstanceOf(\stdClass::class, $verificationProperties);
        $keys = array_keys(get_object_vars($verificationProperties));
        $expected = Document::VERIFICATION_KEYS;

        sort($keys);
        sort($expected);

        self::assertSame($keys, $expected);
    }

    public function testNodePropertiesMatchTheSchema(): void
    {
        $classes = [
            'field' => Field::PROPERTIES,
            'document' => Document::PROPERTIES,
            'page' => Page::PROPERTIES,
            'view' => View::PROPERTIES,
            'text' => Text::PROPERTIES,
            'image' => Image::PROPERTIES,
            'barcode' => Barcode::PROPERTIES,
            'table' => Table::PROPERTIES,
        ];

        foreach ($classes as $type => $properties) {
            $fields = self::definition($type)->properties;
            self::assertInstanceOf(\stdClass::class, $fields);
            $propertiesField = $fields->properties;
            self::assertInstanceOf(\stdClass::class, $propertiesField);
            $nodeProperties = $propertiesField->properties;
            self::assertInstanceOf(\stdClass::class, $nodeProperties);
            $keys = array_keys(get_object_vars($nodeProperties));

            sort($keys);
            sort($properties);

            self::assertSame($keys, $properties, $type);
        }
    }

    public function testDiagnosticCodesMatchTheSchema(): void
    {
        $schema = Fixtures::json('../check.schema.json');
        self::assertInstanceOf(\stdClass::class, $schema);
        $definitions = $schema->{'$defs'};
        self::assertInstanceOf(\stdClass::class, $definitions);
        $diagnostic = $definitions->diagnostic;
        self::assertInstanceOf(\stdClass::class, $diagnostic);
        $properties = $diagnostic->properties;
        self::assertInstanceOf(\stdClass::class, $properties);
        $code = $properties->code;
        self::assertInstanceOf(\stdClass::class, $code);

        $values = array_map(static fn (DiagnosticCode $case): string => $case->value, DiagnosticCode::cases());

        self::assertSame($code->enum, $values);
    }

    public function testStyleKeysMatchTheSchema(): void
    {
        $schema = Fixtures::json('../document.schema.json');
        self::assertInstanceOf(\stdClass::class, $schema);
        $definitions = $schema->{'$defs'};
        self::assertInstanceOf(\stdClass::class, $definitions);
        $style = $definitions->style;
        self::assertInstanceOf(\stdClass::class, $style);
        $properties = $style->properties;
        self::assertInstanceOf(\stdClass::class, $properties);

        $keys = array_keys(get_object_vars($properties));

        self::assertSame($keys, Style::KEYS);
    }

    /**
     * Every builder documents the full style shape, so PHPStan and editors check style keys.
     */
    public function testEveryBuilderDocumentsEveryStyleKey(): void
    {
        foreach (['page', 'view', 'text', 'image', 'barcode', 'table', 'pageNumber'] as $builder) {
            $doc = (string) (new \ReflectionFunction('Pressjet\\' . $builder))->getDocComment();

            foreach (Style::KEYS as $key) {
                self::assertStringContainsString(' ' . $key . '?:', $doc, sprintf('%s() is missing %s', $builder, $key));
            }
        }

        $doc = (string) (new \ReflectionClass(Style::class))->getDocComment();

        foreach (Style::KEYS as $key) {
            self::assertStringContainsString(' ' . $key . '?:', $doc);
        }
    }

    private static function definition(string $name): \stdClass
    {
        $schema = Fixtures::json('../document.schema.json');
        self::assertInstanceOf(\stdClass::class, $schema);
        $definitions = $schema->{'$defs'};
        self::assertInstanceOf(\stdClass::class, $definitions);
        $definition = $definitions->{$name};
        self::assertInstanceOf(\stdClass::class, $definition);

        return $definition;
    }

    /**
     * Builds a node of decoded document JSON with the SDK's node classes.
     */
    private static function build(mixed $node): Node
    {
        self::assertInstanceOf(\stdClass::class, $node);
        self::assertIsString($node->type);
        self::assertInstanceOf(\stdClass::class, $node->properties);
        self::assertIsArray($node->children);

        $properties = json_decode(json_encode($node->properties, JSON_THROW_ON_ERROR), true, 512, JSON_THROW_ON_ERROR);
        self::assertIsArray($properties);
        $children = array_map(
            static fn (mixed $child): string|Node => is_string($child) ? $child : self::build($child),
            $node->children,
        );

        return match ($node->type) {
            'document' => new Document($properties, $children),
            'page' => new Page($properties, $children),
            'view' => new View($properties, $children),
            'text' => new Text($properties, $children),
            'image' => self::image($properties),
            'barcode' => self::barcode($properties),
            default => throw new \UnexpectedValueException('Unknown node type ' . $node->type),
        };
    }

    /**
     * @param array<mixed> $properties
     */
    private static function image(array $properties): Image
    {
        $string = static fn (string $key): ?string => is_string($properties[$key] ?? null) ? $properties[$key] : null;
        $bool = static fn (string $key): ?bool => is_bool($properties[$key] ?? null) ? $properties[$key] : null;

        return new Image(
            src: $string('src'),
            style: is_array($properties['style'] ?? null) ? $properties['style'] : null,
            fixed: $bool('fixed'),
            wrap: $bool('wrap'),
            break: $bool('break'),
            keepWithNext: $bool('keepWithNext'),
            role: $string('role'),
            alt: $string('alt'),
            id: $string('id'),
        );
    }

    /**
     * @param array<mixed> $properties
     */
    private static function barcode(array $properties): Barcode
    {
        $string = static fn (string $key): ?string => is_string($properties[$key] ?? null) ? $properties[$key] : null;
        $bool = static fn (string $key): ?bool => is_bool($properties[$key] ?? null) ? $properties[$key] : null;
        $errorCorrection = $properties['errorCorrection'] ?? null;
        $columns = $properties['columns'] ?? null;

        return new Barcode(
            format: $string('format') ?? '',
            value: $string('value') ?? '',
            errorCorrection: is_string($errorCorrection) || is_int($errorCorrection) ? $errorCorrection : null,
            columns: is_int($columns) ? $columns : null,
            style: is_array($properties['style'] ?? null) ? $properties['style'] : null,
            fixed: $bool('fixed'),
            wrap: $bool('wrap'),
            break: $bool('break'),
            keepWithNext: $bool('keepWithNext'),
            role: $string('role'),
            alt: $string('alt'),
            id: $string('id'),
        );
    }
}
