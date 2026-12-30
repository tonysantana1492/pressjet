<?php

declare(strict_types=1);

namespace Pressjet;

/**
 * The style properties a node accepts (`#/$defs/style` in `spec/document.schema.json`).
 *
 * Styles are plain associative arrays. Import the shape in your own docblocks with
 * `@phpstan-import-type StyleArray from \Pressjet\Style` so PHPStan and editors check keys and
 * values. Lengths are points as numbers, or strings such as `"12mm"`, `"50%"` or `"auto"`.
 * `fontFamily` is any family or a CSS-style list (`"Brand, Archivo, sans-serif"`): the built-in
 * Helvetica, Times-Roman, Courier and Archivo, a family installed on the server, or one sent in
 * a request's `fonts`. The side borders (`borderTop`, ...) take a width or `"1 solid #ddd"`.
 * Use `'normal'` for `lineHeight` to restore the font's natural line height.
 *
 * @phpstan-type StyleArray array{
 *     display?: 'flex'|'block'|'grid'|'flow-root',
 *     boxSizing?: 'border-box'|'content-box',
 *     flex?: int|float|string,
 *     flexDirection?: 'column'|'row'|'column-reverse'|'row-reverse',
 *     flexWrap?: 'nowrap'|'wrap'|'wrap-reverse',
 *     alignSelf?: 'auto'|'flex-start'|'flex-end'|'center'|'stretch'|'baseline',
 *     alignItems?: 'flex-start'|'flex-end'|'center'|'stretch'|'baseline',
 *     justifyContent?: 'flex-start'|'flex-end'|'center'|'space-between'|'space-around'|'space-evenly',
 *     gap?: int|float|string,
 *     gridTemplateColumns?: list<string>,
 *     gridTemplateRows?: list<string>,
 *     gridAutoColumns?: string,
 *     gridAutoRows?: string,
 *     gridAutoFlow?: 'row'|'column'|'row dense'|'column dense',
 *     gridColumn?: string,
 *     gridRow?: string,
 *     aspectRatio?: int|float,
 *     width?: int|float|string,
 *     height?: int|float|string,
 *     maxWidth?: int|float|string,
 *     maxHeight?: int|float|string,
 *     minWidth?: int|float|string,
 *     minHeight?: int|float|string,
 *     top?: int|float|string,
 *     bottom?: int|float|string,
 *     left?: int|float|string,
 *     right?: int|float|string,
 *     padding?: int|float|string,
 *     paddingVertical?: int|float|string,
 *     paddingHorizontal?: int|float|string,
 *     paddingTop?: int|float|string,
 *     paddingBottom?: int|float|string,
 *     paddingLeft?: int|float|string,
 *     paddingRight?: int|float|string,
 *     margin?: int|float|string,
 *     marginTop?: int|float|string,
 *     marginBottom?: int|float|string,
 *     marginLeft?: int|float|string,
 *     marginRight?: int|float|string,
 *     marginVertical?: int|float|string,
 *     marginHorizontal?: int|float|string,
 *     fontFamily?: 'Helvetica'|'Times-Roman'|'Courier'|'Archivo'|string,
 *     fontSize?: int|float|string,
 *     fontWeight?: int|float|'thin'|'hairline'|'ultralight'|'extralight'|'light'|'normal'|'medium'|'semibold'|'demibold'|'bold'|'ultrabold'|'extrabold'|'heavy'|'black',
 *     fontStyle?: 'normal'|'italic'|'oblique',
 *     tabSize?: int|float|string,
 *     letterSpacing?: int|float|string,
 *     lineHeight?: int|float|string,
 *     textAlign?: 'left'|'right'|'center'|'justify',
 *     textAlignLast?: 'auto'|'left'|'right'|'center'|'justify',
 *     verticalAlign?: 'baseline'|'top'|'bottom',
 *     textDirection?: 'ltr'|'rtl',
 *     textWrap?: 'wrap'|'pretty'|'balance',
 *     hyphens?: 'manual'|'auto',
 *     wordSpacing?: int|float|string,
 *     baselineShift?: int|float|string,
 *     wordBreak?: 'normal'|'break-all'|'keep-all',
 *     textIndent?: int|float|string,
 *     whiteSpace?: 'normal'|'nowrap',
 *     overflowWrap?: 'normal'|'break-word'|'anywhere',
 *     visibility?: 'visible'|'hidden',
 *     fontFeatureSettings?: array<string, int>,
 *     fontVariantNumeric?: 'normal'|'tabular-nums'|'oldstyle-nums'|'slashed-zero',
 *     maxLines?: int,
 *     textOverflow?: 'clip'|'ellipsis',
 *     textDecoration?: string,
 *     orphans?: int,
 *     widows?: int,
 *     color?: string,
 *     backgroundColor?: string,
 *     backgroundImage?: string,
 *     boxShadow?: string,
 *     position?: 'relative'|'absolute',
 *     float?: 'none'|'left'|'right',
 *     clear?: 'none'|'left'|'right'|'both',
 *     zIndex?: int,
 *     borderRadius?: int|float|string,
 *     borderBottomLeftRadius?: int|float|string,
 *     borderBottomRightRadius?: int|float|string,
 *     borderTopRightRadius?: int|float|string,
 *     borderTopLeftRadius?: int|float|string,
 *     borderWidth?: int|float|string,
 *     borderColor?: string,
 *     borderStyle?: 'solid'|'dashed'|'dotted'|'double'|'groove'|'ridge'|'inset'|'outset'|'none'|'hidden',
 *     borderTop?: int|float|string,
 *     borderRight?: int|float|string,
 *     borderBottom?: int|float|string,
 *     borderLeft?: int|float|string,
 *     borderTopWidth?: int|float|string,
 *     borderBottomWidth?: int|float|string,
 *     borderTopColor?: string,
 *     borderBottomColor?: string,
 *     objectFit?: 'fill'|'contain'|'cover'|'none'|'scale-down',
 *     objectPosition?: string,
 *     opacity?: int|float,
 *     transform?: string,
 *     transformOrigin?: string,
 *     borderTopStyle?: 'solid'|'dashed'|'dotted'|'double'|'groove'|'ridge'|'inset'|'outset'|'none'|'hidden',
 *     borderRightWidth?: int|float|string,
 *     borderRightColor?: string,
 *     borderRightStyle?: 'solid'|'dashed'|'dotted'|'double'|'groove'|'ridge'|'inset'|'outset'|'none'|'hidden',
 *     borderBottomStyle?: 'solid'|'dashed'|'dotted'|'double'|'groove'|'ridge'|'inset'|'outset'|'none'|'hidden',
 *     borderLeftWidth?: int|float|string,
 *     borderLeftColor?: string,
 *     borderLeftStyle?: 'solid'|'dashed'|'dotted'|'double'|'groove'|'ridge'|'inset'|'outset'|'none'|'hidden',
 * }
 */
final class Style
{
    /**
     * Every style key the document format allows, in schema order.
     */
    public const KEYS = [
        'display',
        'boxSizing',
        'flex',
        'flexDirection',
        'flexWrap',
        'alignSelf',
        'alignItems',
        'justifyContent',
        'gap',
        'width',
        'height',
        'maxWidth',
        'maxHeight',
        'minWidth',
        'minHeight',
        'top',
        'bottom',
        'left',
        'right',
        'padding',
        'paddingVertical',
        'paddingHorizontal',
        'paddingTop',
        'paddingBottom',
        'paddingLeft',
        'paddingRight',
        'margin',
        'marginTop',
        'marginBottom',
        'marginLeft',
        'marginRight',
        'marginVertical',
        'marginHorizontal',
        'fontFamily',
        'fontSize',
        'fontWeight',
        'fontStyle',
        'tabSize',
        'letterSpacing',
        'lineHeight',
        'textAlign',
        'textAlignLast',
        'verticalAlign',
        'textDirection',
        'textWrap',
        'hyphens',
        'fontFeatureSettings',
        'fontVariantNumeric',
        'maxLines',
        'textOverflow',
        'textDecoration',
        'orphans',
        'widows',
        'color',
        'backgroundColor',
        'backgroundImage',
        'boxShadow',
        'position',
        'float',
        'clear',
        'borderRadius',
        'borderBottomLeftRadius',
        'borderBottomRightRadius',
        'borderTopRightRadius',
        'borderTopLeftRadius',
        'borderWidth',
        'borderColor',
        'borderStyle',
        'borderTop',
        'borderRight',
        'borderBottom',
        'borderLeft',
        'borderTopWidth',
        'borderBottomWidth',
        'borderTopColor',
        'borderBottomColor',
        'objectFit',
        'objectPosition',
        'opacity',
        'wordSpacing',
        'baselineShift',
        'wordBreak',
        'textIndent',
        'zIndex',
        'whiteSpace',
        'overflowWrap',
        'visibility',
        'gridTemplateColumns',
        'gridTemplateRows',
        'gridAutoColumns',
        'gridAutoRows',
        'gridAutoFlow',
        'gridColumn',
        'gridRow',
        'aspectRatio',
        'transform',
        'transformOrigin',
        'borderTopStyle',
        'borderRightWidth',
        'borderRightColor',
        'borderRightStyle',
        'borderBottomStyle',
        'borderLeftWidth',
        'borderLeftColor',
        'borderLeftStyle',
    ];

    private function __construct()
    {
    }

    /**
     * Checks that every key is a known style property and returns the style unchanged, without
     * null values.
     *
     * @param array<mixed> $style
     *
     * @return array<string, mixed>
     *
     * @throws \InvalidArgumentException On an unknown key.
     */
    public static function validate(array $style): array
    {
        $valid = [];

        foreach ($style as $key => $value) {
            if (!is_string($key) || !in_array($key, self::KEYS, true)) {
                throw new \InvalidArgumentException(sprintf(
                    'Unknown style property "%s"; a style accepts: %s',
                    $key,
                    implode(', ', self::KEYS),
                ));
            }

            if ($value !== null) {
                $valid[$key] = $value;
            }
        }

        return $valid;
    }
}
