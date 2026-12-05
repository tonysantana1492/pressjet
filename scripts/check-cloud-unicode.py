#!/usr/bin/env python3
"""Verify searchable multilingual marks in the certified Cloud PDFs."""
import argparse
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
from xml.etree import ElementTree

ROOT = Path(__file__).resolve().parents[1]
CLOUD = runpy.run_path(str(ROOT / "scripts/check-cloud-signing.py"))
call, process, send = (CLOUD[name] for name in ("call", "process", "send"))
BASE, INVITE, ENVELOPES = (CLOUD[name] for name in ("BASE", "INVITE", "ENVELOPES"))
CLIENT = "山田 太郎"
COMPANY = "Ирина Орлова"
APPROVER = "Ελένη Ιωάννου"
NOTE = "契約の内容 Αξία"
PRODUCT = "東京"
COMPANY_NOTE = "Оплата подтверждена"
GREEK = "Ελλάδα"


def field(anchor, kind, x, y, role="cliente", width=190, **extra):
    return {"anchorId": anchor, "role": role, "mark": kind, "page": 1, "x": x, "y": y,
            "width": width, "height": 20} | extra


def placed(*fields):
    return {"fields": fields}


def strings_in_box(path, box):
    xml = subprocess.check_output(["pdftotext", "-bbox", path, "-"])
    words = ElementTree.fromstring(xml).findall(".//{*}word")
    x, y = box["x"], box["y"]
    return "".join(word.text for word in words
                   if x <= float(word.attrib["xMin"]) < float(word.attrib["xMax"]) <= x + box["width"]
                   and y <= float(word.attrib["yMin"]) < float(word.attrib["yMax"]) <= y + box["height"])


def run(binary, cjk, out):
    (out / "templates").mkdir()
    shutil.copyfile(ROOT / "examples/signing/servicio.template.json",
                    out / "templates/servicio.template.json")
    env, sender, _ = CLOUD["environment"](out, os.environ["PRESSJET_SIGNING_DATABASE_URL"])
    env.pop("PRESSJET_FONTS_DIR", None)
    font_dir = out / "fonts"
    font_dir.mkdir()
    shutil.copyfile(cjk, font_dir / cjk.name)
    certificate = CLOUD["identity"](out)
    first_fields = [
        field("customer", "signature", 45, 260),
        field("customer-initials", "initials", 45, 290, width=70),
        field("automatic-name", "signerName", 45, 320),
        field("description", "text", 45, 350),
        field("company", "signature", 290, 260, role="empresa"),
        field("company-notes", "text", 290, 320, role="empresa"),
    ]
    second_fields = [
        field("selection", "dropdown", 45, 260, options=[PRODUCT, "北京"]),
        field("country", "radio", 45, 290, options=[GREEK, "Чехия"]),
    ]
    with process(binary, "serve", env, out) as url:
        template = call(url, sender, "GET", BASE + "/templates")[0]
        original = send(url, sender, BASE + "/documents:render",
                        {"templateId": template["id"], "templateSha256": template["sha256"],
                         "data": {"clausulas": "Multilingual signing test."}}, "source")
        stored = call(url, sender, "GET", original["pdfUrl"])
        field_route = BASE + f"/documents/{original['revisionId']}/fields"
        # Without a CJK font, a new edition with CJK choice labels fails before it can be sent.
        send(url, sender, field_route, placed(*second_fields), "missing-cjk-font", 400)
    env["PRESSJET_FONTS_DIR"] = str(font_dir)
    with process(binary, "serve", env, out) as url:
        first = send(url, sender, field_route, placed(*first_fields), "unicode-first")
        second = send(url, sender, field_route, placed(*second_fields), "unicode-second")
        people = [
            {"role": "approver", "email": "approver@example.test", "kind": "approver", "stage": 1},
            {"role": "cliente", "email": "client@example.test", "kind": "signer", "stage": 2},
            {"role": "empresa", "email": "company@example.test", "kind": "signer", "stage": 2},
        ]
        envelope = send(url, sender, ENVELOPES, {
            "documents": [CLOUD["reference"](doc) for doc in (first, second)], "recipients": people,
        }, "unicode-send")
        path = f"{ENVELOPES}/{envelope['envelopeId']}"
        tokens = CLOUD["active"](url, sender, path, ["approver"])
        approval = CLOUD["decision"](url, tokens["approver"]) | {"name": APPROVER}
        approved = call(url, tokens["approver"], "POST", INVITE, approval)
        tokens.update(CLOUD["active"](url, sender, path, ["cliente", "empresa"]))
        client = tokens["cliente"]
        values = [{"document": 1, "anchorId": "description", "value": NOTE},
                  {"document": 2, "anchorId": "selection", "value": PRODUCT},
                  {"document": 2, "anchorId": "country", "value": GREEK}]
        decision = CLOUD["decision"](url, client) | {"name": CLIENT, "initials": "山太", "fieldValues": values}
        for bad in ("Name \u0378", "Name \u202e", "Name\u2028Other"):
            assert call(url, client, "POST", INVITE, decision | {"name": bad}, 422)["error"]["code"] == "signature_name_invalid"
        overlong = [{"document": 1, "anchorId": "description", "value": "東" * 60}, *values[1:]]
        assert call(url, client, "POST", INVITE, decision | {"fieldValues": overlong}, 422)["error"][
            "code"] == "invalid_field_value"
        signed_client = call(url, client, "POST", INVITE, decision)
        assert signed_client["name"] == CLIENT and signed_client["initials"] == "山太"
        assert {"document": 1, "anchorId": "automatic-name", "value": CLIENT} in signed_client["fieldValues"]
        company = tokens["empresa"]
        signed_company = call(url, company, "POST", INVITE, CLOUD["decision"](url, company) | {
            "name": COMPANY, "fieldValues": [{"document": 1, "anchorId": "company-notes", "value": COMPANY_NOTE}],
        })
    worker = env | {"PRESSJET_SIGNING_P12_BASE64": certificate, "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture"}
    with process(binary, "serve", env, out) as url, process(binary, "worker", worker, out):
        CLOUD["check_artifacts"](url, sender, path, tokens, [approved, signed_client, signed_company],
                                 [stored, stored], out)
    for number, fields, values in [
        (1, first_fields, [CLIENT, "山太", CLIENT, NOTE, COMPANY, COMPANY_NOTE]),
        (2, second_fields, [PRODUCT, GREEK]),
    ]:
        for box, value in zip(fields, values, strict=True):
            extracted = strings_in_box(out / f"signed-{number}.pdf", box)
            assert extracted == value.replace(" ", ""), (box, extracted, value)
    proof = subprocess.check_output(["pdftotext", out / "certificate.pdf", "-"], text=True)
    assert all(name in proof for name in (APPROVER, CLIENT, COMPANY)), proof
    print("Verified CJK, Greek and Cyrillic in searchable, certified PDFs and the completion certificate.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--cjk-font", type=Path, required=True)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.output:
        args.output.mkdir()
        run(args.binary.resolve(), args.cjk_font, args.output.resolve())
    else:
        with tempfile.TemporaryDirectory(prefix="pressjet-unicode-") as out:
            run(args.binary.resolve(), args.cjk_font, Path(out))
