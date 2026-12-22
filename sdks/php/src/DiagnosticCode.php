<?php

declare(strict_types=1);

namespace Pressjet;

/**
 * Every code a layout report may carry (`spec/check.schema.json`).
 *
 * {@see Diagnostic::$code} is a string, so a code added by a newer server still reads; compare it
 * with `DiagnosticCode::MissingGlyph->value`, or use {@see Diagnostic::is()}.
 */
enum DiagnosticCode: string
{
    /** A key, type or value the format does not have; all unknown keys are listed at once. */
    case InvalidDocument = 'invalid_document';
    /** The document passes a budget: pages, nodes or image pixels. */
    case LimitExceeded = 'limit_exceeded';
    /** A keyword style or a color whose value the format does not have; rendering ignores it. */
    case IgnoredValue = 'ignored_value';
    /** Characters no embedded font can draw; they would print as boxes. */
    case MissingGlyph = 'missing_glyph';
    /** A later opaque background covers glyphs. */
    case CoveredGlyph = 'covered_glyph';
    /** A fragmented table row changes its cell columns. */
    case TableColumnShift = 'table_column_shift';
    /** A font requires a complete embedded program. */
    case FullFontEmbedding = 'full_font_embedding';
    /** Right-to-left text, which is not supported yet. */
    case UnsupportedScript = 'unsupported_script';
    /** A node reaches past the page edge and is cut off. */
    case OutsidePage = 'outside_page';
    /** A node is larger than the view that holds it and may cover what follows. */
    case OverflowsParent = 'overflows_parent';
    /** Lines are closer together than the text is tall and print over one another. */
    case CrampedLines = 'cramped_lines';
    /** A column is so narrow that words are split between letters. */
    case WordBroken = 'word_broken';
    /** A justified line whose spaces each widen by more than twice their own advance, so over three times their natural width. */
    case LooseLine = 'loose_line';
    /** `hyphens: "auto"` on text that has no language, so no word can be divided. */
    case HyphensWithoutLanguage = 'hyphens_without_language';
    /** The last page is nearly empty. */
    case SparseLastPage = 'sparse_last_page';
    /** A heading sits at the bottom of a page, apart from its content. */
    case StrandedHeading = 'stranded_heading';
    /** An image is drawn larger than its pixels allow. */
    case LowResolutionImage = 'low_resolution_image';
    /**
     * Blurred shadows are left out: their masks would pass the document's shadow mask budget even
     * at a lower resolution. One finding per document, at the first, with their `count`.
     */
    case ShadowBudget = 'shadow_budget';
    /**
     * The lines beside floats still moved when a page's layout passes reached their cap; the last
     * pass is kept. One finding per page, at the first box whose lines had not settled.
     */
    case UnsettledFloats = 'unsettled_floats';
    /** A barcode's modules are narrower than 0.25 mm and may not scan. */
    case BarcodeTooSmall = 'barcode_too_small';
    /** Something is drawn over a barcode, so it may not scan. */
    case BarcodeCovered = 'barcode_covered';
    /** The font family lacks the weight or style asked for, or a family is not available. */
    case FontSubstituted = 'font_substituted';
    /** An HTML request field is unknown or malformed. */
    case InvalidRequest = 'invalid_request';
    /** CSS the print profile cannot honour; it is left out. */
    case IgnoredCss = 'ignored_css';
    /** HTML that is not rendered, such as scripts. */
    case IgnoredHtml = 'ignored_html';
    /** An image, style sheet or font file that is not attached. */
    case MissingResource = 'missing_resource';
    /** HTML whose elements nest more than 512 levels deep. */
    case HtmlTooDeep = 'html_too_deep';
    /** HTML that makes the parser create far more elements than its size explains. */
    case HtmlTooManyElements = 'html_too_many_elements';
    /** HTML with more elements and comments, styles or layout nodes than the node limit allows. */
    case HtmlTooLarge = 'html_too_large';
    /** An inline SVG the renderer cannot draw. */
    case UnsupportedSvg = 'unsupported_svg';
    /** CSS generated content the print profile does not have; it is left out. */
    case UnsupportedGeneratedContent = 'unsupported_generated_content';
    /** A duplicate field received a unique PDF name. */
    case DuplicateFieldName = 'duplicate_field_name';
    /** An HTML field name was adjusted for PDF. */
    case InvalidFieldName = 'invalid_field_name';
    /** A generated reference to an HTML `id` that several elements have; the first is used. */
    case DuplicateGeneratedDestination = 'duplicate_generated_destination';
    /** A generated reference to an element with `visibility: hidden`. */
    case HiddenGeneratedDestination = 'hidden_generated_destination';
    /** A footnote or endnote inside another. */
    case UnsupportedFootnote = 'unsupported_footnote';
    /** A table whose row and column spans cannot be placed: they overlap, or are too many. */
    case HtmlTableGrid = 'html-table-grid';
    /** A CSS grid the native grid cannot hold, laid out as rows of its column tracks. */
    case HtmlGridFallback = 'html-grid-fallback';
    /** Columns inside other columns, laid out as one column. */
    case HtmlMulticolNested = 'html-multicol-nested';
    /** `column-span: all` deeper than a child of the columns; the box stays in its column. */
    case HtmlMulticolSpanNested = 'html-multicol-span-nested';
    /** A page break inside columns; it is ignored. */
    case HtmlMulticolPageBreak = 'html-multicol-page-break';
    /** A positioned box in columns without the offsets that place it. */
    case HtmlMulticolPosition = 'html-multicol-position';
}
