# Pagination and repeating headers

PressJet flows content across as many pages as it needs. It repeats headers and footers on every page, prints page numbers and totals, repeats table headers, and keeps blocks, headings and rows together, in both JSON documents and HTML with print CSS.

Start with the page dimensions your users need to print. Set page margins before laying out the body. Test with enough records to reach a second page.

## Compare HTML page breaks

PressJet 0.2.3 uses `smart` by default for HTML. It tries to move a heading
or standalone label with the first lines that follow it. A paragraph of up
to four lines usually moves as a unit. Longer paragraphs can split, normally
with at least two lines on each side. Explicit page breaks take priority.

To see how this affects page count, save the following as `breaks.html`.
The small page leaves room for two of the four lines after “Before”.

```html
<!doctype html>
<style>
  @page { size: 300pt 200pt; margin: 20pt }
  body, p { margin: 0; font: 10pt/20pt sans-serif }
</style>
<div style="height: 120pt">Before</div>
<p>One<br>Two<br>Three<br>Four</p>
<div style="height: 100pt; break-inside: avoid">After</div>
```

```bash
pressjet render breaks.html -o smart.pdf
pressjet render breaks.html --pagination chromium -o chromium.pdf
```

| Mode | Page 1 | Page 2 | Page 3 |
| --- | --- | --- | --- |
| `smart` | Before | One through Four | After |
| `chromium` | Before, One, Two | Three, Four, After | — |

Both commands use PressJet. The `chromium` mode follows CSS break rules
without the extra preference for keeping short paragraphs together.
For the API, set [the same mode for checking and rendering](../html.md#choosing-a-pagination-mode).
For finer control, adjust [widows and orphans](../html.md#short-paragraphs-and-page-breaks).

## Finish a table before a signature

Put column names in `<thead>` so they repeat when a table spans pages.
Group the approval text, signature and date in a block after the table.
With [these print rules](../html.md#keeping-approvals-together), `smart`
can put that block on a fresh page without moving the final row of a
completed table. Include a document number in the approval text so the
reader can identify what they are signing on a separate page.

## Set size, margins, and page numbers

```css
@page {
  size: A4;
  margin: 20mm 16mm;
  @bottom-right { content: "Page " counter(page) " of " counter(pages); }
}
body { margin: 0; }
```

Use a margin box for text shared by every page. Leave enough page margin for the header or footer before increasing its font size.

## Repeat a running header

Give an element a name and place it in the top margin. The name in `running()` and `element()` must match.

```html
<style>
  @page {
    margin: 25mm 16mm 18mm;
    @top-left { content: element(report-heading); }
  }
  .running-header { position: running(report-heading); }
</style>
<div class="running-header">Operations report</div>
<h1>Monthly summary</h1>
```

Use `thead` for headings that should repeat as a table continues. The [paginated statement](../examples/statement.md) shows both the CSS and the final markup.

## Control breaks without fixing the page height

Use `break-before: page` to start a new section, `break-inside: avoid` for a short block that should stay together, and `break-after: avoid` to keep a heading with its following content. A block that is taller than the usable page still needs to flow. For native layouts, see [the equivalent document properties](../document-format.md#pagination).

Inspect page counts and the first row on each page with both typical and maximum-sized inputs. Use [layout diagnostics](../layout-report.md) for overflow and nearly empty final pages.
