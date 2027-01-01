# Advanced typography

PressJet shapes text with OpenType (HarfRust 0.16), lays out right-to-left and mixed-direction
paragraphs with the Unicode bidi algorithm, hyphenates automatically by language, and offers
greedy, balanced and total-fit (`pretty`) line breaking. The properties that
tune composition, `textWrap`, `hyphens`, `fontFeatureSettings`, `fontVariantNumeric`, `maxLines`
and `textOverflow`, are described in the [document format](document-format.md#styles).
[Engine dependencies](../crates/pressjet-engine/Cargo.toml) ·
[Beta 9 text implementation](https://github.com/tonysantana1492/pressjet/blob/v0.1.0-beta.9/crates/pressjet-engine/src/layout/text.rs)

## Shape character runs

Styled text becomes logical runs segmented by direction, style, font coverage and script.
HarfRust shapes each run into glyph IDs, clusters, advances and offsets. OpenType **GSUB**
handles substitutions such as contextual forms and ligatures. **GPOS** handles positioning
such as mark placement and kerning. **GDEF** supplies glyph classes and related lookups.
The shaper follows the face's tables and default features. `fontVariantNumeric` and
`fontFeatureSettings` switch named OpenType features on or off for a text and its descendants
(`tnum`, `onum`, `zero`, `liga` and so on; the face must have them). PressJet does not expose
variable-font axes. Skrifa reads character maps and metrics,
and Krilla embeds font subsets when writing the PDF. Source cluster mappings let the painter
associate glyphs with original text.
[Font and shaping code](../crates/pressjet-engine/src/fonts.rs) ·
[Text pipeline](../crates/pressjet-engine/src/layout/text.rs) ·
[PDF glyph painting](../crates/pressjet-engine/src/layout/paint.rs)

The layout layer keeps source UTF-8 and cluster ranges. It does not rewrite whole paragraphs to a
chosen Unicode normalization form. The shaper can normalize internally as part of shaping.
PressJet resolves embedding levels with `unicode-bidi`, reorders per physical line, and reshapes
Arabic fragments where a line break changes joining. The regression suite covers Arabic and
Hebrew with embedded Latin or numbers. Coverage for a script depends on the actual font. The
cache equivalence tests include additional scripts and combining sequences, with broader
visual, extraction and assistive-technology coverage still open. Complex writing modes and
browser-equivalent `dir` or `unicode-bidi` styling are outside the documented surface.
[Paragraph tests](../crates/pressjet-engine/src/layout/text.rs) ·
[Chromium comparison corpus](../bench/fidelity/README.md) · [Unicode bidi algorithm](https://www.unicode.org/reports/tr9/)

## Compose lines and pages

Paragraph composition measures shaped clusters and inline image dimensions. The
`unicode-linebreak` iterator supplies Unicode line-break opportunities. By default First Fit
greedily packs clusters up to the available width and breaks at the last eligible boundary.
`textWrap: "pretty"` instead chooses all the breaks of a paragraph together with a total-fit
search that minimizes how far each justified or ragged line departs from its natural width, and
`textWrap: "balance"` narrows the line width of a short text, to at most ten lines, to the least
that keeps its line count. Both fall back to First Fit where a paragraph has too many break
opportunities or a float is beside it. `hyphens: "auto"` adds break opportunities inside words
from the hyphenation patterns of the text's language, with at least 2 letters before and 3 after
a break and only in words of 5 letters or more; words with digits or author soft hyphens stay
whole. For `en` and `en-US`, the TeX Users Group's US English exception list takes
precedence over generic patterns. A document's `hyphenationExceptions` override both.
With smart pagination, HTML maps a printed automatic hyphen to U+2010 for text extraction.
The Chromium profile follows Linux headless Chrome without platform dictionaries.
A local `lang` tag identifies the language but does not install a dictionary.
To match a dictionary-enabled system, use `pressjet render --pagination chromium
--dictionary-hyphens` or supply `hyphenationExceptions` in the native document
(an empty list selects the bundled patterns without additional overrides).
It keeps authored U+00AD characters in extracted text and adds U+2010 at a selected break.
Use smart pagination for automatic dictionary breaks. Explicit newlines are
respected. Trailing spaces do not contribute to the line width, an overlong token can break at a
shaping cluster boundary, and U+00AD displays a hyphen only at a chosen break. Justification
expands eligible spaces on non-final lines. `maxLines` keeps the first lines of a paragraph, and
`textOverflow: "ellipsis"` ends the last kept line with U+2026 (three periods in a face without
it). There is no Arabic-specific justification. The separate `draw` flow uses a simpler
whitespace wrapper.
[Line-breaking and justification tests](../crates/pressjet-engine/src/layout/text.rs) ·
[Flow writer](../crates/pressjet-engine/src/flow.rs) · [Unicode line breaking](https://www.unicode.org/reports/tr14/)

The paginator consumes line ranges and enforces the available height, `orphans`, `widows`,
keep rules and explicit breaks. Pagination reuses measured lines when the width and layout
permit. For a page in a narrow column, look at `check` findings for broken words, overflow
and missing glyphs, and use `inspect` to inspect the resolved fonts and cuts.
[Pagination and tests](../crates/pressjet-engine/src/layout/paginate.rs) ·
[Layout diagnostics](layout-report.md) · [Inspection schema](../spec/inspection.schema.json)

## Choose and register fonts

Font selection uses family, style and weight. Built-ins include Archivo, aliases for
Liberation Sans, Serif and Mono, and DejaVu Sans for extra symbols. A family list chooses
the first known family. Glyph fallback then tries the selected face, Liberation Sans and
DejaVu Sans. Test representative text with the real fonts for each language and watch for
`font_substituted` and `missing_glyph`.

- Native JSON can include request `fonts` with embeddable TTF or OTF bytes. In CLI input,
  you can point to a supported local file. The server and CLI load deployment fonts from
  `PRESSJET_FONTS_DIR`.
- HTML can register fonts with `@font-face` using inline or supplied bytes. The rendering engines
  do not fetch font URLs. Use `Renderer::add_font` to register fonts in a Rust renderer instance.
  Browser and edge callers supply the supported resource fields with the render request.
- The native engine reads [OpenType OS/2 fsType](https://learn.microsoft.com/en-us/typography/opentype/spec/os2#fstype).
  It ignores reserved bit zero and refuses Restricted License embedding (`0x0002`).
  For conflicting permissions it uses the least restrictive one. From OS/2 version 2
  onward, bitmap-only fonts are refused. When subsetting is prohibited (`0x0100`),
  the workspace PDF writer embeds the complete static TrueType program. The
  `full_font_embedding` information entry gives the face and compressed program
  size in bytes. A process caches at most 32 programs in 2 MiB by SHA-256.
  Writers without full embedding support, variable fonts and CFF outlines
  still reject that flag. Check the license for the intended use, including
  preview and print restrictions (`0x0004`) versus editable embedding (`0x0008`).

[Resource formats and examples](guides/resources.md) · [Font admission and tests](../crates/pressjet-engine/src/fonts.rs) ·
[Deployment font loader](../crates/pressjet-server/src/fonts.rs) · [Bundled font notices](../crates/pressjet-engine/fonts)

## Reuse and bound expensive work

Built-in fonts load lazily from static bytes. Installed faces are shared per process.
Request font-cache keys include the caller scope, face metadata and a content digest. The cache
is bounded by entry count and estimated bytes. Admission bounds source size and shaping metadata,
including expanded OpenType tables. A face retains its HarfRust shaper data and a small set of
plans keyed by script, direction and language. Short runs can reuse a thread-local shaping buffer.
The layout shares paragraph spans and line results and the paginator refers to shared ranges.
Tests compare cached and fresh glyph output, enforce cache budgets and compare full and windowed
pagination. These checks cover implementation equivalence and bounds for their fixtures.
[Cache and plan tests](../crates/pressjet-engine/src/fonts.rs) ·
[Shared layout text](../crates/pressjet-engine/src/layout/tree.rs) ·
[Pagination](../crates/pressjet-engine/src/layout/paginate.rs)

## Searching and copying shaped text

A glyph can represent more than one source spelling. The workspace TrueType
writer assigns separate PDF character codes to distinct spellings of the same
outline. For example, the ligature character `ﬁ` and the two letters `fi`
can share an outline and still have different ToUnicode entries. Extraction
software may apply compatibility normalization independently. Compare the
raw extracted characters before normalizing symbols or ligatures.

## Transport and map symbols

For missing characters in U+1F680–U+1F6FF the last fallback is a color
subset of [Noto Color Emoji](https://github.com/google/fonts/tree/main/ofl/notocoloremoji).
It covers individual characters in the block, not arbitrary emoji sequences.
The browser package loads the subset on demand. To reproduce the bundled
file from version 2.055, use FontTools on the Google Fonts source.

```sh
pyftsubset NotoColorEmoji-Regular.ttf --unicodes=U+1F680-1F6FF --drop-tables+=SVG --layout-features='' --output-file=Transport.ttf --name-IDs='*'
```
