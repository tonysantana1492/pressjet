# Templates Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Template logic and formatting (template v2), Liquid for HTML templates, and a gallery of 36 validated templates.

**Architecture:** Exact decimals and locale formatting live in a new dependency-free crate, `pressjet-format`, shared by the native template expander and by Liquid. Template v2 is a superset of v1 selected by `"v": 2`; v1 documents take today's code path. Liquid is a small closed interpreter inside `pressjet-html`, bounded like the native expander.

**Tech Stack:** Rust 1.100, TypeScript (`sdks/typescript/src/template.ts` is the second implementation), veraPDF.

**Spec:** `plans/surpass-forme/00-design.md` (gaps G9–G11).

## Global Constraints

- A `"v": 1` template expands to the same document as on `bdad1e4`; `spec/fixtures` and `docs/agents/examples` outputs stay byte-identical.
- No floating point in money: every arithmetic and formatting step uses `Decimal`.
- No clock and no locale from the host: the locale is a parameter, the tables are in the crate.
- Budgets stay: depth 32, 500,000 steps, 16 Mi UTF-16 units; Liquid adds `MAXIMUM_OUTPUT_BYTES = 8 * 1024 * 1024`.
- The Rust and TypeScript implementations must agree on every file in `spec/fixtures/templates/`.
- `pressjet-format` is a new published crate: its first crates.io release needs the owner (as `pressjet-pades` did).
- `$CARGO`, `$BIN` and the gates are defined in `00-design.md` §6–§7.

## Review Focus

- `0.1 + 0.2` as decimals prints `0.3`; `19.995` as USD prints `$20.00` (half away from zero).
- A `sum` over an empty array is `0`, formatted with the currency's digits.
- A date `2026-02-30` or a currency `XXX` not in the table: the export fails naming the field and the value.
- Liquid data containing `<script>` or `{{`: escaped, never re-interpreted.
- A Liquid `for` over 1,000,000 items: stops with `work limit exceeded`, not memory exhaustion.

---

### Task 1: `pressjet-format` crate — exact decimals

**Files:**
- Create: `crates/pressjet-format/Cargo.toml`, `crates/pressjet-format/src/lib.rs`, `crates/pressjet-format/src/decimal.rs`, `crates/pressjet-format/README.md`
- Modify: `Cargo.toml` (workspace member and `pressjet-format` workspace dependency), `scripts/package-rust-sdk.sh`, `docs/licensing.md` (table row, FSL like the engine)

**Interfaces:**
- Produces:

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decimal { units: i128, scale: u8 }               // value = units / 10^scale, scale <= 18
impl Decimal {
    pub const ZERO: Decimal;
    pub fn parse(text: &str) -> Option<Decimal>;            // "-1234.50", at most 28 integer and 18 fraction digits
    pub fn from_json(number: &serde_json::Number) -> Option<Decimal>; // through the shortest round-trip text
    pub fn checked_add(self, other: Decimal) -> Option<Decimal>;
    pub fn checked_sub(self, other: Decimal) -> Option<Decimal>;
    pub fn checked_mul(self, other: Decimal) -> Option<Decimal>;
    pub fn round(self, digits: u8) -> Decimal;              // half away from zero
    pub fn cmp_value(self, other: Decimal) -> std::cmp::Ordering;
}
```

- [ ] **Step 1: Write the failing tests** in `decimal.rs`:

```rust
#[test]
fn arithmetic_is_exact() {
    let d = |text| Decimal::parse(text).unwrap();
    assert_eq!(d("0.1").checked_add(d("0.2")).unwrap().to_string(), "0.3");
    assert_eq!(d("19.99").checked_mul(d("3")).unwrap().to_string(), "59.97");
    assert_eq!(d("1.10").cmp_value(d("1.1")), std::cmp::Ordering::Equal);
}

#[test]
fn rounding_is_half_away_from_zero() {
    let d = |text| Decimal::parse(text).unwrap();
    assert_eq!(d("19.995").round(2).to_string(), "20.00");
    assert_eq!(d("-0.125").round(2).to_string(), "-0.13");
    assert_eq!(d("2.5").round(0).to_string(), "3");
}

#[test]
fn refuses_what_is_not_a_plain_decimal() {
    for text in ["", "1e5", "NaN", "1,000", "--1", "1.", ".5", &"9".repeat(29)] {
        assert!(Decimal::parse(text).is_none(), "{text}");
    }
    assert!(Decimal::parse(&"9".repeat(28)).unwrap().checked_mul(Decimal::parse("10").unwrap()).is_none());
}
```

- [ ] **Step 2: Run** `$CARGO test -p pressjet-format`. Expected: FAIL, crate missing.
- [ ] **Step 3: Implement.** `Display` prints exactly `scale` fraction digits. The crate depends only on `serde_json`.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit.** `feat(format): exact decimal arithmetic crate`

### Task 2: `pressjet-format` — numbers, currency, percent, dates

**Files:**
- Create: `crates/pressjet-format/src/locale.rs`, `number.rs`, `date.rs`

**Interfaces:**
- Produces:

```rust
pub enum Locale { EnUs, EnGb, EsEs, EsMx, EsUs, FrFr, DeDe, PtBr, ItIt, NlNl }
impl Locale { pub fn parse(tag: &str) -> Option<Locale>; }  // "en" -> EnUs, "es" -> EsEs, exact tags otherwise
pub fn number(value: Decimal, digits: u8, locale: Locale) -> String;
pub fn currency(value: Decimal, code: &str, locale: Locale) -> Option<String>;
pub fn percent(value: Decimal, digits: u8, locale: Locale) -> String;       // 0.125 -> "12.5%"
pub enum DateStyle { Short, Medium, Long }
pub fn date(iso: &str, style: DateStyle, locale: Locale) -> Option<String>; // "YYYY-MM-DD", or a date-time whose date part is printed as written
```

Currencies (code, symbol, digits): `USD $ 2`, `EUR € 2`, `GBP £ 2`, `MXN $ 2`, `CAD $ 2`, `BRL R$ 2`, `ARS $ 2`, `COP $ 2`, `CLP $ 0`, `PEN S/ 2`, `CHF CHF 2`, `JPY ¥ 0`. A foreign currency that shares the locale's own symbol is disambiguated the way CLDR does for that locale (for example `USD` before the amount in `es-MX`).

- [ ] **Step 1: Write the failing tests** in `number.rs` and `date.rs`:

```rust
#[test]
fn numbers_and_money_follow_the_locale() {
    let d = |text| Decimal::parse(text).unwrap();
    assert_eq!(number(d("1234567.891"), 2, Locale::EnUs), "1,234,567.89");
    assert_eq!(number(d("1234567.891"), 2, Locale::DeDe), "1.234.567,89");
    assert_eq!(number(d("1234.5"), 2, Locale::EsEs), "1234,50");      // CLDR: no grouping under 10,000 in Spanish
    assert_eq!(number(d("12345.5"), 2, Locale::FrFr), "12\u{202f}345,50");
    assert_eq!(currency(d("19.995"), "USD", Locale::EnUs).unwrap(), "$20.00");
    assert_eq!(currency(d("-1234.5"), "EUR", Locale::DeDe).unwrap(), "-1.234,50\u{a0}€");
    assert_eq!(currency(d("1500"), "USD", Locale::EsMx).unwrap(), "USD\u{a0}1,500.00");
    assert_eq!(currency(d("1500"), "JPY", Locale::EnUs).unwrap(), "¥1,500");
    assert!(currency(d("1"), "XXX", Locale::EnUs).is_none());
    assert_eq!(percent(d("0.125"), 1, Locale::EnUs), "12.5%");
}

#[test]
fn dates_print_as_written_without_a_time_zone() {
    assert_eq!(date("2026-12-04", DateStyle::Long, Locale::EnUs).unwrap(), "December 4, 2026");
    assert_eq!(date("2026-12-04", DateStyle::Long, Locale::EsMx).unwrap(), "4 de diciembre de 2026");
    assert_eq!(date("2026-12-04", DateStyle::Short, Locale::EnGb).unwrap(), "04/12/2026");
    assert_eq!(date("2026-12-04T23:30:00-05:00", DateStyle::Medium, Locale::EnUs).unwrap(), "Dec 4, 2026");
    assert!(date("2026-02-30", DateStyle::Short, Locale::EnUs).is_none());
}
```

Before implementing, check each expected string against CLDR 48 for that locale and correct the test where CLDR differs; the test is the contract afterwards.

- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement** with static tables per locale (separators, grouping rule, currency pattern, month names, date patterns). Leap years are computed, not looked up.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit.** `feat(format): locale numbers, currency, percent and dates without ICU`

### Task 3: Template v2 in the engine

**Files:**
- Create: `crates/pressjet-engine/src/template/mod.rs` (moved from `template.rs`), `template/v1.rs`, `template/v2.rs`
- Modify: `crates/pressjet-engine/Cargo.toml` (`pressjet-format.workspace = true`), `spec/template.schema.json` (`v: 1 | 2`, new directive definitions), `docs/agents/templates.md` (section "Authoring contract v2")
- Create: `spec/fixtures/templates/*.json` — one file per case: `{ "template": …, "data": …, "expected": … }` or `{ …, "error": "…" }`

**Interfaces:**
- Consumes: `pressjet_format::{Decimal, Locale, number, currency, percent, date}`.
- Produces, valid only with `"v": 2`:

```text
value      = string | number | ["field", key, ...key]            ; a path of literal own keys
           | ["concat", value, ...] | ["count", key, ...key]
           | ["sum", key, ...key, ["field", key]]                 ; sum of one field over an array
           | ["add" | "sub" | "mul", value, value]
           | ["format", "number", value, { "digits": 0-9, "locale": tag }]
           | ["format", "currency", value, { "currency": code, "locale": tag }]
           | ["format", "percent", value, { "digits": 0-9, "locale": tag }]
           | ["format", "date", value, { "style": "short|medium|long", "locale": tag }]
           | ["index"]                                            ; 1-based position in the nearest each
condition  = ["has", key, ...key] | ["not", condition] | ["and" | "or", condition, condition, ...]
           | ["eq" | "ne" | "gt" | "gte" | "lt" | "lte", value, value]
child      = ...v1 children... | ["if", condition, child] | ["if", condition, child, child]
```

A `value` is allowed wherever v1 allows `["field", key]` (text children, image `src`, barcode `value`). The document may set `"locale"` in the envelope (`{ "v": 2, "locale": "es-MX", "root": … }`) as the default for `format`. Comparisons are decimal when both sides parse as decimals, string equality otherwise; ordering two non-decimals is an error. `has` is true for a present, non-null, non-empty value.

- [ ] **Step 1: Move without change.** `template.rs` → `template/mod.rs` + `template/v1.rs`. Run `$CARGO test -p pressjet-engine template` and `scripts/build-template-gallery.sh`. Expected: PASS, gallery hashes unchanged.
- [ ] **Step 2: Write the conformance fixtures** in `spec/fixtures/templates/`: `if-then.json`, `if-else.json`, `nested-path.json`, `sum-and-currency.json` (three line items `19.99 × 3`, `0.10`, `0.20`; expected total text `$60.27`), `count-and-index.json`, `date-es-mx.json`, `empty-sum.json` (expected `$0.00`), `error-order-non-decimal.json`, `error-unknown-currency.json`, `error-v1-rejects-if.json`, `error-bad-date.json`. And the test that runs them:

```rust
#[test]
fn template_fixtures_expand_as_specified() {
    for case in fixtures("spec/fixtures/templates") {
        match (expand_template(&case.template, &case.data), &case.expected, &case.error) {
            (Ok(document), Some(expected), _) => assert_eq!(&document, expected, "{}", case.name),
            (Err(message), _, Some(error)) => assert!(message.contains(error), "{}: {message}", case.name),
            (result, _, _) => panic!("{}: unexpected {result:?}", case.name),
        }
    }
}
```

- [ ] **Step 3: Run.** Expected: FAIL on every v2 case.
- [ ] **Step 4: Implement `template/v2.rs`.** The compile-then-bind structure of v1 stays (`Op` gains `If`, `Value`); every evaluation step charges the budget. Errors keep the v1 form `Pressjet template at <path>: <reason>`.
- [ ] **Step 5: Run** `$CARGO test -p pressjet-engine template` and `python3 scripts/check-spec.py`. Expected: PASS.
- [ ] **Step 6: Commit.** `feat(engine): template v2 with conditions, exact arithmetic and formatting`

### Task 4: Template v2 in TypeScript

**Files:**
- Modify: `sdks/typescript/src/template.ts`
- Create: `sdks/typescript/src/decimal.ts`, `sdks/typescript/src/format.ts`, `sdks/typescript/test/template-fixtures.test.ts`

**Interfaces:**
- Produces: `expandTemplate` accepts `v: 2`; `decimal.ts` implements the `Decimal` of Task 1 on `bigint`; `format.ts` carries the same tables as `pressjet-format` (no `Intl`, so Node, browsers and Workers agree).

- [ ] **Step 1: Write the failing test:** load every file of `spec/fixtures/templates/` and assert `expandTemplate(template, data)` deep-equals `expected`, or throws a message containing `error`.
- [ ] **Step 2: Run** `pnpm --dir sdks/typescript test template-fixtures` (inside the Node container the SDK README names). Expected: FAIL.
- [ ] **Step 3: Implement.** Port the number and date tests of Task 2 to `sdks/typescript/test/format.test.ts` with the same expected strings.
- [ ] **Step 4: Run** the SDK suite. Expected: PASS.
- [ ] **Step 5: Commit.** `feat(typescript): template v2 matching the engine fixture for fixture`

### Task 5: Liquid for HTML templates

**Files:**
- Create: `crates/pressjet-html/src/liquid.rs`
- Modify: `crates/pressjet-html/Cargo.toml` (`pressjet-format.workspace = true`), `crates/pressjet-html/src/lib.rs` (`compile*` entry points read `data` and `templating`), `crates/pressjet-server/src/html.rs`, `crates/pressjet-server/src/template_registry.rs:50` (`load` also registers `<id>.html` with optional `<id>.css`), `spec/openapi.yaml` (`/v1/html`: `data`, `templating`; `/v1/templates/{id}/render` for HTML entries), `docs/html.md`
- Create: `spec/fixtures/liquid/*.json` (`{ "source", "data", "expected" | "error" }`)

**Interfaces:**
- Consumes: `pressjet_format`.
- Produces: `liquid::render(source: &str, data: &Value, locale: Option<Locale>) -> Result<String, LiquidError>`; `LiquidError { line: u32, column: u32, reason: String }`. Request field `"templating": "liquid"` (absent: `{{` stays literal, as today).

```text
output   {{ path | filter: argument, ... }}        ; always HTML-escaped; there is no raw filter
tags     {% if c %} {% elsif c %} {% else %} {% endif %}   {% unless c %} … {% endunless %}
         {% for item in path %} … {% else %} … {% endfor %}  ; forloop.index, forloop.first, forloop.last
         {% comment %} … {% endcomment %}   {% raw %} … {% endraw %}
operators  == != > >= < <= and or contains
filters  currency: "USD"   number: 2   percent: 1   date: "long"   upcase   downcase   capitalize
         default: "—"   size   plus: n   minus: n   times: n   (decimal, exact)
```

- [ ] **Step 1: Write the fixtures and the failing test** (`liquid_fixtures_render_as_specified`, same shape as Task 3's). Cases: `output-escapes-html.json` (`{"name":"<b>&\"x\"</b>"}` → `&lt;b&gt;&amp;&quot;x&quot;&lt;/b&gt;`), `data-braces-are-not-reinterpreted.json` (`{"note":"{{ secret }}"}` prints the braces), `for-with-forloop.json`, `for-else-on-empty.json`, `if-elsif-else.json`, `currency-and-times.json` (`{{ price | times: qty | currency: "USD" }}` with `19.99`, `3` → `$59.97`), `missing-path-is-empty.json`, `raw-block.json`, `error-unclosed-for.json` (line and column of the opening tag), `error-unknown-filter.json`, `error-unknown-tag.json` (`{% include %}`).
- [ ] **Step 2: Run** `$CARGO test -p pressjet-html liquid`. Expected: FAIL.
- [ ] **Step 3: Implement** a tokenizer and a tree walker; each node visit and each loop iteration charges the 500,000-step budget; output above `MAXIMUM_OUTPUT_BYTES` fails. Budget test: `{% for a in items %}{% for b in items %}x{% endfor %}{% endfor %}` with 1,000 items fails with `work limit exceeded`.
- [ ] **Step 4: Wire the server.** Test in `crates/pressjet-server/tests/service.rs`: `POST /v1/html` with `templating: "liquid"`, a two-row `for` and `data` returns a PDF whose extracted text contains both rows; the same request without `templating` contains the literal `{{`. A registry directory holding `statement.html` and `statement.css` renders through `/v1/templates/statement/render`.
- [ ] **Step 5: Run** `$CARGO test --workspace`, `python3 scripts/check-spec.py`. Expected: PASS.
- [ ] **Step 6: Commit.** `feat(html): bounded Liquid templating for HTML documents and stored templates`

### Task 6: The gallery — 36 validated templates

**Files:**
- Create: `templates/<id>/manifest.json`, `templates/<id>/template.json` or `template.html` + `template.css`, `templates/<id>/data.json`, `templates/<id>/data.schema.json` for each id below; `scripts/check-template-gallery.py`
- Modify: `scripts/build-template-gallery.sh` (iterate `templates/*/manifest.json` instead of fixed calls), `.github/workflows/ci.yml` (job `gallery`), `web/template-builder` (lists the manifests), `docs/licensing.md` (`templates/` is Apache-2.0), `sdks/typescript/templates/*` and `docs/agents/examples/*` (moved into `templates/`, old paths kept as copies made by the build)

**Interfaces:**
- Produces: `manifest.json`: `{ "manifestVersion": 2, "id", "title", "category", "format": "native" | "html", "locale", "pageCount", "standards": ["pdf-ua-1", "pdf-a-2b"], "uses": ["chart", "barcode", …] }`.

Native (24): `invoice`, `invoice-tax`, `invoice-factur-x`, `credit-note`, `receipt`, `quote`, `purchase-order`, `statement-of-account`, `packing-slip`, `shipping-label-4x6`, `bill-of-lading`, `dispatch-list`, `dispatch-slips`, `pay-stub`, `timesheet`, `expense-report`, `work-order`, `inspection-checklist` (form fields), `intake-form` (form fields), `event-ticket` (QR), `gift-voucher`, `name-badges`, `kpi-dashboard` (charts), `section-report` (charts).
HTML + Liquid (12): `html-invoice`, `html-statement`, `html-letter`, `html-contract`, `html-lease`, `html-proposal`, `html-price-list`, `html-catalog`, `html-menu`, `html-certificate`, `html-meeting-minutes`, `html-resume`.

- [ ] **Step 1: Write the gallery check** `scripts/check-template-gallery.py <binary> --verapdf <digest>`: for every manifest, validate `data.json` against `data.schema.json`; run `pressjet check` and require zero diagnostics; render with the sample data and with three stress records it generates (empty arrays, 200 rows, 80-character labels with accents); require the manifest's `pageCount` for the sample; run veraPDF for each entry of `standards`; fail if any id above is missing. Unit test `scripts/tests/test_check_template_gallery.py` covers the stress-record generator and the missing-id failure.
- [ ] **Step 2: Run it.** Expected: FAIL, 33 ids missing.
- [ ] **Step 3: Write the templates**, three at a time per commit, each using only bundled fonts and v2 features where they remove a hand-written total (`sum`, `format`). Render each and look at the first page before committing: the check proves validity, not that it looks right.
- [ ] **Step 4: Run** `scripts/build-template-gallery.sh target/template-gallery` and the gallery check. Expected: 36 of 36 pass both standards.
- [ ] **Step 5: CI and site.** Add the `gallery` job (build binary, run the check with the veraPDF digest the `leases` job pins). `web/template-builder` reads the built manifests and thumbnails.
- [ ] **Step 6: Commit.** `feat(templates): gallery of 36 templates gated on PDF/UA-1 and PDF/A-2b`

### Task 7: Remaining SDKs and documentation

**Files:**
- Modify: `sdks/go` , `sdks/php/src`, `sdks/python/src/pressjet` (HTML request gains `data` and `templating`; template render accepts v2 envelopes unchanged), `sdks/wasm/renderer.js` (`renderHtml({ html, data, templating })`), `crates/pressjet-server/src/mcp/tools.rs` (the template tool lists gallery ids when `PRESSJET_TEMPLATE_DIR` is set), `docs/agents/templates.md`, `docs/migrations/forme.md` (map `$ref/$each/$if` and Liquid to Pressjet), `docs/comparison.md`, `CHANGELOG.md`

- [ ] **Step 1: Add the fields** and one integration case per SDK against `scripts/test-server.sh`: a Liquid HTML request with data returns a PDF.
- [ ] **Step 2: Run** every SDK suite, `python3 scripts/check-mcp-stdio.py`, `python3 scripts/check-docs.py`. Expected: PASS.
- [ ] **Step 3: Commit.** `feat(sdks): Liquid data and template v2 across SDKs, MCP and docs`
