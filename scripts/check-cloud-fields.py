#!/usr/bin/env python3
"""Run a two-document PressJet Cloud agreement with editable and automatic fields."""

import argparse
import os
from pathlib import Path
import runpy
import shutil
import struct
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[1]
CLOUD = runpy.run_path(str(ROOT / "scripts/check-cloud-signing.py"))
call = CLOUD["call"]
send = CLOUD["send"]
process = CLOUD["process"]
BASE = CLOUD["BASE"]
INVITE = CLOUD["INVITE"]


def field(anchor, mark, x, y, role="cliente", **options):
    return {"anchorId": anchor, "page": 1, "role": role, "mark": mark,
            "x": x, "y": y, "width": 235, "height": 28} | options


def value(document, anchor, content):
    return {"document": document, "anchorId": anchor, "value": content}


def prepare(url, key, other_project_key):
    template = call(url, key, "GET", BASE + "/templates")[0]
    output = []
    originals = []
    for position, added in enumerate((
        [
            field("date", "date", 45, 260, label="Agreement date"),
            field("submitted", "signedDate", 305, 260),
            field("notes", "text", 45, 300),
            field("amount", "number", 305, 300),
            field("notification", "email", 45, 340),
            field("confirmed", "checkbox", 305, 340),
            field("currency", "dropdown", 45, 380, options=["USD", "EUR"]),
            field("method", "radio", 305, 380, options=["Wire", "Cheque"]),
            field("entered", "signerName", 45, 420),
            field("companyNotes", "text", 305, 420, role="empresa", required=False),
        ],
        [
            field("notes", "text", 45, 260),
            field("newsletter", "checkbox", 305, 260, required=False),
            field("reference", "text", 45, 300, required=False),
        ],
    ), 1):
        original = send(url, key, BASE + "/documents:render",
                        {"templateId": template["id"], "templateSha256": template["sha256"],
                         "data": {"clausulas": f"Review copy number {position}."}}, f"render-{position}")
        originals.append(call(url, key, "GET", original["pdfUrl"]))
        path = f"{BASE}/documents/{original['revisionId']}/fields"
        extended = original["fields"] + added
        if position == 1:
            page = f"{BASE}/documents/{original['revisionId']}/pages/1"
            png = call(url, key, "GET", page)
            thumbnail = call(url, key, "GET", page + "?thumbnail=true")
            assert png.startswith(b"\x89PNG\r\n\x1a\n")
            assert thumbnail.startswith(b"\x89PNG\r\n\x1a\n")
            assert max(struct.unpack(">II", thumbnail[16:24])) <= 161
            assert len(thumbnail) < len(png)
            call(url, key, "GET", page.removesuffix("1") + "0?thumbnail=true", expected=404)
            call(url, other_project_key, "GET", page + "?thumbnail=true", expected=404)
            send(url, key, path, {"fields": extended + [field("bad", "radio", 45, 450, options=["Same", "Same"])]},
                 "invalid-definition", 400)
            send(url, key, path, {"fields": extended + [field("overlap", "text", 50, 265)]},
                 "overlap", 422)
        revision = send(url, key, path, {"fields": extended}, f"fields-{position}")
        assert revision["pdfSha256"] == original["pdfSha256"]
        output.append(CLOUD["reference"](revision))
    return output, originals


def sign(url, key, documents):
    people = [
        {"role": "approver", "email": "reviewer@example.test", "kind": "approver", "stage": 1},
        {"role": "cliente", "email": "client@example.test", "kind": "signer", "stage": 2},
        {"role": "empresa", "email": "company@example.test", "kind": "signer", "stage": 2},
    ]
    call(url, key, "POST", "/v1/signing/envelopes", documents[0] |
         {"recipients": ["client@example.test", "company@example.test"]}, 422)
    envelope = send(url, key, BASE + "/envelopes", {"documents": documents, "recipients": people}, "typed")
    path = f"{BASE}/envelopes/{envelope['envelopeId']}"
    tokens = CLOUD["active"](url, key, path, ["approver"])
    approval = call(url, tokens["approver"], "POST", INVITE, CLOUD["decision"](url, tokens["approver"]))
    tokens.update(CLOUD["active"](url, key, path, ["cliente", "empresa"]))
    client = tokens["cliente"]
    view = call(url, client, "GET", INVITE)
    original = INVITE + "/documents/2/original"
    preview, response_headers = call(url, client, "GET", original + "?page=1", with_headers=True)
    assert preview.startswith(b"\x89PNG\r\n\x1a\n") and response_headers["Cache-Control"] == "no-store"
    call(url, client, "GET", original + "?page=0", expected=404)
    call(url, None, "GET", original + "?page=1", expected=401)
    assert all(field["role"] == "cliente" for doc in view["documents"] for field in doc["fields"])
    input = CLOUD["decision"](url, client)
    expected = [
        value(1, "date", "2028-02-29"), value(1, "notes", "First document comment"),
        value(1, "amount", "-1210.50"), value(1, "notification", "ana@example.test"),
        value(1, "confirmed", True), value(1, "currency", "USD"), value(1, "method", "Wire"),
        value(2, "notes", "Second document comment"), value(2, "newsletter", False),
    ]

    def declined(values, code):
        response = call(url, client, "POST", INVITE, input | {"fieldValues": values}, 422)
        assert response["error"]["code"] == code, response

    declined(expected[1:], "missing_field_value")
    declined(expected + [value(1, "companyNotes", "wrong assignee")], "unassigned_field_value")
    declined(expected + [value(1, "entered", "wrong name")], "unassigned_field_value")
    declined(expected + [expected[0]], "duplicate_field_value")
    declined([value(1, "date", "2027-02-29"), *expected[1:]], "invalid_field_value")
    declined([value(1, "amount", "1e3") if row["anchorId"] == "amount" else row for row in expected],
             "invalid_field_value")
    declined([value(1, "confirmed", False) if row["anchorId"] == "confirmed" else row for row in expected],
             "invalid_field_value")
    declined([value(1, "currency", "GBP") if row["anchorId"] == "currency" else row for row in expected],
             "invalid_field_value")
    decline = CLOUD["decision"](url, client, False)
    call(url, client, "POST", INVITE, decline | {"fieldValues": expected}, 422)
    assert call(url, client, "GET", INVITE)["decision"] is None
    accept = input | {"fieldValues": expected}
    client_receipt = call(url, client, "POST", INVITE, accept)
    assert call(url, client, "POST", INVITE, accept) == client_receipt

    records = {(row["document"], row["anchorId"]): row["value"] for row in client_receipt["fieldValues"]}
    assert records == ({(row["document"], row["anchorId"]): row["value"] for row in expected} |
                       {(1, "entered"): "Alex Client", (1, "submitted"): client_receipt["acceptedAt"][:10]})
    company = call(url, tokens["empresa"], "POST", INVITE, CLOUD["decision"](url, tokens["empresa"]))
    assert "fieldValues" not in company
    return path, tokens, [approval, client_receipt, company]


def run(binary, out):
    templates = out / "templates"
    templates.mkdir()
    shutil.copyfile(ROOT / "examples/signing/servicio.template.json", templates / "servicio.template.json")
    env, key, other_project_key = CLOUD["environment"](out, os.environ["PRESSJET_SIGNING_DATABASE_URL"])
    certificate = CLOUD["identity"](out)
    with process(binary, "serve", env, out) as url:
        documents, originals = prepare(url, key, other_project_key)
        path, tokens, receipts = sign(url, key, documents)
    worker = env | {"PRESSJET_SIGNING_P12_BASE64": certificate, "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture"}
    with process(binary, "serve", env, out) as url, process(binary, "worker", worker, out):
        CLOUD["check_artifacts"](url, key, path, tokens, receipts, originals, out)
    first, second = [subprocess.check_output(["pdftotext", out / f"signed-{n}.pdf", "-"], text=True)
                     for n in (1, 2)]
    for text in ("2028-02-29", "First document comment", "-1210.50", "ana@example.test", "USD", "Wire", "Alex Client"):
        assert text in first, first
    assert "Second document comment" in second and "Second document comment" not in first
    assert "First document comment" not in second
    print("Verified Cloud field assignment, receipt binding, approval, and two certified filled PDFs.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path)
    options = parser.parse_args()
    if options.output:
        options.output.mkdir()
        run(options.binary.resolve(), options.output.resolve())
    else:
        with tempfile.TemporaryDirectory(prefix="pressjet-field-values-") as directory:
            run(options.binary.resolve(), Path(directory))


if __name__ == "__main__":
    main()
