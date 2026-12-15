import pytest

import pressjet
from pressjet import barcode, chart, document, image, page, page_number, table, text, view


def test_unset_properties_are_omitted() -> None:
    assert dict(view()) == {"type": "view", "properties": {}, "children": []}
    assert dict(page()) == {"type": "page", "properties": {}, "children": []}
    assert dict(document()) == {"type": "document", "properties": {}, "children": []}


def test_none_and_false_children_are_dropped_and_sequences_flattened() -> None:
    items = ["a", "b"]
    node = view(
        None,
        False,
        [text(item) for item in items],
        (text("c"), [None, text("d")]),
    )
    assert [child["children"] for child in node["children"]] == [["a"], ["b"], ["c"], ["d"]]


def test_numbers_in_text_become_strings() -> None:
    assert text("Total: ", 3, " ", 1.5, " ", 2.0)["children"] == [
        "Total: ",
        "3",
        " ",
        "1.5",
        " ",
        "2",
    ]


def test_true_is_refused_as_a_child() -> None:
    with pytest.raises(TypeError, match="True"):
        text(True)


def test_strings_outside_text_are_refused() -> None:
    with pytest.raises(TypeError, match="view holds"):
        view("loose text")


def test_image_passes_strings_through_and_encodes_bytes() -> None:
    assert image("data:image/png;base64,AAAA")["properties"] == {
        "src": "data:image/png;base64,AAAA"
    }
    assert image(b"\x00\x01\x02\x03")["properties"]["src"] == "AAECAw=="
    assert image(bytearray(b"\xff"), wrap=False)["properties"] == {"src": "/w==", "wrap": False}


def test_view_can_keep_a_section_together() -> None:
    assert view(keep_together=True)["properties"] == {"keepTogether": True}


def test_break_is_the_schema_key() -> None:
    assert text("x", break_=True)["properties"] == {"break": True}


def test_page_number_defaults() -> None:
    assert page_number() == {
        "type": "text",
        "properties": {"fixed": True, "pageNumberText": "{pageNumber} / {totalPages}"},
        "children": [],
    }
    assert page_number(fixed=False)["properties"]["fixed"] is False


def test_document_holds_pages_only() -> None:
    with pytest.raises(TypeError, match="document holds page"):
        document(view())  # type: ignore[arg-type]


def test_document_sets_language_creation_and_conformance() -> None:
    assert document(lang="es-MX", created="2026-01-02T03:04:05Z", conformance="pdf-a-2b")[
        "properties"
    ] == {"lang": "es-MX", "created": "2026-01-02T03:04:05Z", "conformance": "pdf-a-2b"}
    standards = document(conformance=("pdf-a-2b", "pdf-ua-1"))["properties"]["conformance"]
    assert standards == ["pdf-a-2b", "pdf-ua-1"]


def test_page_size_takes_an_orientation_or_dimensions() -> None:
    assert page(size="A4 landscape")["properties"] == {"size": "A4 landscape"}
    assert page(size="210mm 297mm")["properties"] == {"size": "210mm 297mm"}


def test_structure_and_pagination_properties_use_the_schema_keys() -> None:
    assert view(keep_with_next=True, role="section", level=2, alt="Totals", id="totals")[
        "properties"
    ] == {"keepWithNext": True, "role": "section", "level": 2, "alt": "Totals", "id": "totals"}
    assert text(
        "Terms", keep_together=True, keep_with_next=True, role="heading", level=1, id="terms"
    )["properties"] == {
        "keepTogether": True,
        "keepWithNext": True,
        "role": "heading",
        "level": 1,
        "id": "terms",
    }
    assert image("AAAA", keep_with_next=False, role="figure", alt="Logo", id="logo:1")[
        "properties"
    ] == {"src": "AAAA", "keepWithNext": False, "role": "figure", "alt": "Logo", "id": "logo:1"}


def test_new_style_keys_and_open_font_families_pass_through() -> None:
    node = text(
        "Draft",
        style={
            "display": "block",
            "boxSizing": "content-box",
            "marginVertical": "4 8",
            "fontFamily": "Brand, Archivo, sans-serif",
            "fontStyle": "italic",
            "textDecoration": "underline line-through",
            "orphans": 3,
            "widows": 3,
            "transform": "rotate(-30deg) scale(1.2)",
            "transformOrigin": "center",
            "borderLeft": "1 solid #ddd",
            "borderRightStyle": "hidden",
            "borderStyle": "none",
        },
    )
    assert node["properties"]["style"]["fontFamily"] == "Brand, Archivo, sans-serif"
    assert node["properties"]["style"]["borderLeft"] == "1 solid #ddd"


def test_barcode_uses_the_schema_keys_and_holds_no_children() -> None:
    assert barcode("qr", "https://verify.example/lease/1") == {
        "type": "barcode",
        "properties": {"format": "qr", "value": "https://verify.example/lease/1"},
        "children": [],
    }
    assert barcode(
        "pdf417",
        "OH-1|{pageNumber}/{totalPages}",
        error_correction=3,
        columns=6,
        style={"width": 200, "height": 60, "color": "#1F2937"},
        fixed=True,
        wrap=False,
        break_=True,
        keep_with_next=True,
        role="figure",
        alt="Lease code",
        id="code",
    )["properties"] == {
        "format": "pdf417",
        "value": "OH-1|{pageNumber}/{totalPages}",
        "errorCorrection": 3,
        "columns": 6,
        "style": {"width": 200, "height": 60, "color": "#1F2937"},
        "fixed": True,
        "wrap": False,
        "break": True,
        "keepWithNext": True,
        "role": "figure",
        "alt": "Lease code",
        "id": "code",
    }
    assert barcode("qr", "x", error_correction="H")["properties"]["errorCorrection"] == "H"


def test_barcodes_are_blocks_but_not_text_content() -> None:
    code = barcode("datamatrix", "OH-1")
    assert view(code)["children"] == [code]
    assert page(code)["children"] == [code]
    with pytest.raises(TypeError, match="text holds image, text nodes, got a 'barcode' node"):
        text(code)  # type: ignore[arg-type]


def test_document_sets_verification() -> None:
    stamp: pressjet.VerificationSettings = {
        "id": "OH-2026-0417",
        "url": "https://verify.example/check",
        "format": "datamatrix",
        "position": "left-edge",
        "size": 48,
        "inset": 12,
        "caption": False,
    }
    assert document(verification=stamp)["properties"] == {"verification": stamp}


def test_table_uses_the_schema_keys_and_holds_no_children() -> None:
    assert table(["Item"]) == {"type": "table", "properties": {"columns": ["Item"]}, "children": []}
    note = text("n/a")
    node = table(
        ["Item", {"header": "Qty", "width": 60, "align": "right", "style": {"color": "#333"}}],
        [("Widget", 2.5), [None, note]],
        style={"marginTop": 8},
        header_style={"fontSize": 9},
        row_style={"paddingVertical": 2},
        repeat_header=False,
        keep_with_next=True,
        break_=True,
        id="items",
    )
    assert node["properties"] == {
        "columns": [
            "Item",
            {"header": "Qty", "width": 60, "align": "right", "style": {"color": "#333"}},
        ],
        "rows": [["Widget", 2.5], [None, note]],
        "style": {"marginTop": 8},
        "headerStyle": {"fontSize": 9},
        "rowStyle": {"paddingVertical": 2},
        "repeatHeader": False,
        "keepWithNext": True,
        "break": True,
        "id": "items",
    }
    assert node["children"] == []
    assert page(node)["children"] == [node]
    with pytest.raises(TypeError, match="a table cell holds"):
        table(["Paid"], [[True]])


def test_chart_uses_the_schema_keys_and_holds_no_children() -> None:
    assert chart("pie") == {"type": "chart", "properties": {"kind": "pie"}, "children": []}
    values = [1, 2.5]
    node = chart(
        "bar",
        alt="Sales",
        categories=("A", "B"),
        series=[{"name": "Units", "values": values, "color": "#2563eb"}],
        stacked=True,
        horizontal=False,
        legend="top",
        value_labels=True,
        grid=False,
        data_table=True,
        axis={"minimum": 0, "title": "Units"},
        style={"width": 300},
        keep_with_next=True,
        break_=True,
        id="sales",
    )
    assert node["properties"] == {
        "kind": "bar",
        "alt": "Sales",
        "categories": ["A", "B"],
        "series": [{"name": "Units", "values": [1, 2.5], "color": "#2563eb"}],
        "stacked": True,
        "horizontal": False,
        "legend": "top",
        "valueLabels": True,
        "grid": False,
        "dataTable": True,
        "axis": {"minimum": 0, "title": "Units"},
        "style": {"width": 300},
        "keepWithNext": True,
        "break": True,
        "id": "sales",
    }
    values.append(9)
    assert node["properties"]["series"][0]["values"] == [1, 2.5]
    scatter = chart("scatter", points=[{"values": [(1, 2), (3, 4)]}])
    assert scatter["properties"]["points"] == [{"values": [[1, 2], [3, 4]]}]
    assert node["children"] == []
    assert page(node)["children"] == [node]
    assert view(node)["children"] == [node]


def test_hide_on_first_page_uses_the_schema_key() -> None:
    assert view(fixed=True, hide_on_first_page=True)["properties"] == {
        "fixed": True,
        "hideOnFirstPage": True,
    }
    assert barcode("qr", "x", hide_on_first_page=True)["properties"]["hideOnFirstPage"] is True
    assert page_number(hide_on_first_page=True)["properties"] == {
        "fixed": True,
        "pageNumberText": "{pageNumber} / {totalPages}",
        "hideOnFirstPage": True,
    }


def test_pdf_fields_and_associated_files_preserve_values() -> None:
    checkbox = pressjet.field(
        "checkbox", "accept", "Accept", style={"width": 18, "height": 18}, value=False
    )
    node = document(page(checkbox))
    assert node["children"][0]["children"] == [checkbox]
    assert checkbox["properties"]["value"] is False

    attachment: pressjet.AssociatedFile = {
        "name": "sample.txt",
        "mediaType": "text/plain",
        "description": "Source",
        "relationship": "source",
        "base64": "Ynl0ZXM=",
    }
    archive = document(
        page(text("Archived")), conformance="pdf-a-3b", associated_files=[attachment]
    )
    assert archive["properties"]["associatedFiles"] == [attachment]


def test_a_break_may_be_the_pages() -> None:
    assert text("Terms", break_="page")["properties"] == {"break": "page"}
