"""Builds the spec/fixtures documents with the builders (docs/sdk-design.md)."""

import base64
import json
from typing import Any

from conftest import SPEC, load_fixture

from pressjet import (
    BarcodeProperties,
    DiagnosticCode,
    DocumentNode,
    Style,
    VerificationSettings,
    barcode,
    document,
    image,
    page,
    page_number,
    text,
    view,
)


def build_invoice(logo: bytes) -> DocumentNode:
    return document(
        page(
            view(
                image(logo, style={"width": 48, "height": 48}),
                text("Invoice", style={"fontSize": 20, "fontWeight": "bold"}),
                fixed=True,
                style={
                    "flexDirection": "row",
                    "justifyContent": "space-between",
                    "marginBottom": 24,
                },
            ),
            text("Billed to ", text("Acme Corp.", style={"fontWeight": "bold"})),
            view(
                view(
                    text("Design work", style={"flex": 1}),
                    text("$1,200.00", style={"width": 80, "textAlign": "right"}),
                    style={"flexDirection": "row"},
                ),
                wrap=False,
                style={
                    "borderTopWidth": 1,
                    "borderTopColor": "#e5e7eb",
                    "paddingTop": 8,
                    "marginTop": 16,
                },
            ),
            text("Terms and conditions", break_=True),
            page_number(
                "Page {pageNumber} of {totalPages}",
                style={"position": "absolute", "bottom": 20, "right": 40, "fontSize": 8},
            ),
            size="A4",
            style={"padding": 40, "fontFamily": "Helvetica", "fontSize": 10, "color": "#111827"},
        ),
        title="Invoice INV-001",
        author="Pressjet",
    )


def fixture_logo(fixture: Any) -> bytes:
    src = fixture["children"][0]["children"][0]["children"][0]["properties"]["src"]
    assert isinstance(src, str)
    return base64.b64decode(src, validate=True)


def test_invoice_matches_the_fixture_as_json() -> None:
    fixture = load_fixture("invoice.document.json")
    built = build_invoice(fixture_logo(fixture))
    assert json.loads(json.dumps(built)) == fixture


def test_bytes_are_encoded_as_standard_padded_base64() -> None:
    fixture = load_fixture("invoice.document.json")
    src = fixture["children"][0]["children"][0]["children"][0]["properties"]["src"]
    built = build_invoice(fixture_logo(fixture))
    header = built["children"][0]["children"][0]
    assert header["type"] == "view"
    logo = header["children"][0]
    assert logo["type"] == "image"
    assert logo["properties"]["src"] == src


def test_diagnostic_codes_match_the_check_schema() -> None:
    schema = json.loads((SPEC / "check.schema.json").read_text(encoding="utf-8"))
    codes = schema["$defs"]["diagnostic"]["properties"]["code"]["enum"]
    assert sorted(DiagnosticCode) == sorted(codes)


def build_verified_lease() -> DocumentNode:
    return document(
        page(
            view(
                barcode(
                    "qr",
                    "https://verify.example/lease/OH-2026-0417",
                    error_correction="Q",
                    style={"width": 90},
                    alt="Link to the lease",
                ),
                barcode(
                    "pdf417",
                    "OH-2026-0417|1847 Larkspur Ct|{pageNumber}/{totalPages}",
                    error_correction=3,
                    columns=6,
                    style={"width": 200, "height": 60},
                ),
                barcode("datamatrix", "OH-2026-0417", style={"width": 60}),
                barcode(
                    "code128",
                    "OH-2026-0417",
                    style={"width": 180, "height": 40, "color": "#1F2937"},
                ),
                style={
                    "flexDirection": "row",
                    "gap": 24,
                    "alignItems": "flex-end",
                    "marginBottom": 20,
                },
            ),
            text(
                "The Tenant shall pay the Rent in full on or before the first day of each month.",
                role="paragraph",
            ),
            size="LETTER",
            style={"padding": 72, "fontSize": 10},
        ),
        title="Residential lease OH-2026-0417",
        lang="en-US",
        verification={
            "id": "OH-2026-0417",
            "url": "https://verify.example/check",
            "format": "qr",
            "position": "bottom-right",
            "size": 60,
            "caption": True,
        },
    )


def test_verified_lease_matches_the_fixture_as_json() -> None:
    assert json.loads(json.dumps(build_verified_lease())) == load_fixture("verified.document.json")


def test_barcode_and_verification_keys_match_the_document_schema() -> None:
    schema = json.loads((SPEC / "document.schema.json").read_text(encoding="utf-8"))
    barcode_schema = schema["$defs"]["barcode"]["properties"]["properties"]
    verification_schema = schema["$defs"]["document"]["properties"]["properties"]["properties"][
        "verification"
    ]
    for typed, keys in (
        (BarcodeProperties, barcode_schema),
        (VerificationSettings, verification_schema),
    ):
        assert typed.__required_keys__ == frozenset(keys["required"])
        assert typed.__required_keys__ | typed.__optional_keys__ == frozenset(keys["properties"])


def build_typography() -> DocumentNode:
    justified: Style = {
        "width": 262,
        "textAlign": "justify",
        "textWrap": "pretty",
        "hyphens": "auto",
    }

    def row(label: str, amount: str, weight: Style | None = None) -> Any:
        extra = weight or {}
        return view(
            text(label, style={"flex": 1, **extra}),
            text(amount, style={"width": 80, "textAlign": "right", **extra}),
            style={"flexDirection": "row"},
        )

    return document(
        page(
            text(
                "Typographic composition for long documents and short headings alike",
                style={
                    "width": 262,
                    "fontSize": 16,
                    "fontWeight": "bold",
                    "textWrap": "balance",
                    "marginBottom": 12,
                },
            ),
            text(
                "Typographic composition decides where every line ends. Pressjet chooses the "
                "breaks of a whole paragraph together, so no line is left much looser than the "
                "others, and it divides long words at their syllables when the language is "
                "known.",
                role="paragraph",
                style={**justified, "marginBottom": 14},
            ),
            text(
                "La composición tipográfica decide dónde termina cada línea. Pressjet elige los "
                "cortes de todo el párrafo a la vez, de modo que ninguna línea queda mucho más "
                "abierta que las demás, y separa las palabras largas por sílabas cuando conoce "
                "el idioma.",
                role="paragraph",
                lang="es",
                style={**justified, "marginBottom": 18},
            ),
            view(
                row("Design work", "$1,111.11"),
                row("Print production", "$8,880.88"),
                row("Total", "$9,991.99", {"fontWeight": "bold"}),
                style={"width": 262, "fontVariantNumeric": "tabular-nums", "marginBottom": 18},
            ),
            text(
                "Reference 0042-0420, set without ligatures and with a slashed zero.",
                style={
                    "width": 262,
                    "fontFeatureSettings": {"liga": 0, "zero": 1},
                    "marginBottom": 18,
                },
            ),
            text(
                "A long product description that would run to many lines in a card of this "
                "width is cut after the second line and ends with an ellipsis, so every card in "
                "a grid keeps the same height whatever its text.",
                style={"width": 262, "maxLines": 2, "textOverflow": "ellipsis"},
            ),
            size="LETTER",
            style={
                "padding": 54,
                "fontFamily": "Archivo",
                "fontSize": 10.5,
                "lineHeight": 1.4,
                "color": "#111827",
            },
        ),
        title="Typography fixture",
        lang="en-US",
        hyphenation_exceptions=["Press-jet"],
    )


def test_typography_matches_the_fixture_as_json() -> None:
    assert json.loads(json.dumps(build_typography())) == load_fixture("typography.document.json")
