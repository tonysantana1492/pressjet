#!/usr/bin/env python3
"""Exercise fields across independent PDF readers and validate signatures locally."""
import argparse
import base64
from contextlib import closing, contextmanager
from ctypes import byref, c_ushort
from datetime import datetime, timezone
from io import BytesIO
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
from urllib.request import Request, urlopen

from asn1crypto import pem, x509
import pymupdf
import pypdfium2
from pypdfium2 import raw
from pyhanko.pdf_utils.reader import PdfFileReader
from pyhanko.sign.validation import validate_pdf_signature
from pyhanko_certvalidator import ValidationContext
from pypdf import PdfReader, PdfWriter


CERTIFICATION_REASON = "Pressjet fixture certification"


def field(kind, name, label, value, **flags):
    return {"type": "field", "properties": {
        "kind": kind, "name": name, "label": label, "value": value,
        "style": {"width": 150, "height": 24}, **flags,
    }, "children": []}


def fixture():
    return {"type": "document", "properties": {"title": "Reader acceptance"}, "children": [
        {"type": "page", "properties": {"style": {"padding": 24, "gap": 14}}, "children": [
            field("text", "name", "Account name", "Initial name", required=True),
            field("checkbox", "consent", "Accept sample terms", False),
            field("text", "reference", "Reference", "READ-ONLY", readOnly=True),
        ]},
    ]}


def pdfium_string(read, form, annotation):
    size = read(form, annotation, None, 0)
    if not size:
        return ""
    buffer = (c_ushort * (size // 2))()
    assert read(form, annotation, buffer, size) == size
    return bytes(buffer)[:-2].decode("utf-16-le")


def pdfium_read(path):
    fields = {}
    with pypdfium2.PdfDocument(path) as pdf:
        pdf.init_forms()
        with closing(pdf[0]) as page:
            for index in range(raw.FPDFPage_GetAnnotCount(page.raw)):
                annotation = raw.FPDFPage_GetAnnot(page.raw, index)
                try:
                    if raw.FPDFAnnot_GetSubtype(annotation) != raw.FPDF_ANNOT_WIDGET:
                        continue
                    form = pdf.formenv.raw
                    name = pdfium_string(raw.FPDFAnnot_GetFormFieldName, form, annotation)
                    fields[name] = (
                        pdfium_string(raw.FPDFAnnot_GetFormFieldValue, form, annotation),
                        pdfium_string(raw.FPDFAnnot_GetFormFieldAlternateName, form, annotation),
                        raw.FPDFAnnot_GetFormFieldFlags(form, annotation),
                    )
                finally:
                    raw.FPDFPage_CloseAnnot(annotation)
            with closing(page.render(scale=1, may_draw_forms=True)) as bitmap:
                return fields, bytes(bitmap.buffer)


def edit_in_pdfium(source, destination):
    with pypdfium2.PdfDocument(source) as pdf:
        pdf.init_forms()
        form = pdf.formenv.raw
        with closing(pdf[0]) as page:
            for index in range(raw.FPDFPage_GetAnnotCount(page.raw)):
                annotation = raw.FPDFPage_GetAnnot(page.raw, index)
                try:
                    name = pdfium_string(raw.FPDFAnnot_GetFormFieldName, form, annotation)
                    if name not in ("name", "consent"):
                        continue
                    rect = raw.FS_RECTF()
                    assert raw.FPDFAnnot_GetRect(annotation, byref(rect))
                finally:
                    raw.FPDFPage_CloseAnnot(annotation)
                x, y = (rect.left + rect.right) / 2, (rect.bottom + rect.top) / 2
                raw.FORM_OnLButtonDown(form, page.raw, 0, x, y)
                assert raw.FORM_OnLButtonUp(form, page.raw, 0, x, y)
                if name == "name":
                    assert raw.FORM_SelectAllText(form, page.raw)
                    value = ("Edited in PDFium" + chr(0)).encode("utf-16-le")
                    raw.FORM_ReplaceSelection(
                        form, page.raw, (c_ushort * (len(value) // 2)).from_buffer_copy(value)
                    )
                assert raw.FORM_ForceToKillFocus(form)
            pdf.save(destination)


def check_fields(source, edited, pdfium_edited):
    before, original_pixels = pdfium_read(source)
    assert before == {
        "name": ("Initial name", "Account name", 2),
        "consent": ("Off", "Accept sample terms", 0),
        "reference": ("READ-ONLY", "Reference", 1),
    }, before
    with pymupdf.open(source) as document:
        page = document[0]
        widgets = {widget.field_name: widget for widget in page.widgets()}
        assert widgets["reference"].field_flags & pymupdf.PDF_FIELD_IS_READ_ONLY
        widgets["name"].field_value = "Edited in MuPDF"
        widgets["name"].update()
        widgets["consent"].field_value = widgets["consent"].on_state()
        widgets["consent"].update()
        document.save(edited)
    after, edited_pixels = pdfium_read(edited)
    assert after == before | {
        "name": ("Edited in MuPDF", "Account name", 2),
        "consent": ("Yes", "Accept sample terms", 0),
    }, after
    assert edited_pixels != original_pixels
    with pymupdf.open(edited) as document:
        values = {widget.field_name: widget.field_value for widget in document[0].widgets()}
        assert values == {name: state[0] for name, state in after.items()}, values
    edit_in_pdfium(source, pdfium_edited)
    pdfium_values, pdfium_pixels = pdfium_read(pdfium_edited)
    assert pdfium_values == after | {"name": ("Edited in PDFium", "Account name", 2)}, pdfium_values
    assert pdfium_pixels != original_pixels
    with pymupdf.open(pdfium_edited) as document:
        widgets = {widget.field_name: widget for widget in document[0].widgets()}
        assert {name: (field.field_value, field.field_label, field.field_flags)
                for name, field in widgets.items()} == pdfium_values
    print("MuPDF and PDFium both edited and reopened the form. Values, labels and flags survived cross-reader.")


def openssl(directory, *arguments):
    subprocess.run(["openssl", *arguments], cwd=directory, check=True, capture_output=True)


def test_certificate(directory):
    openssl(directory, "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
            "-subj", "/CN=Pressjet Fixture Root", "-addext", "basicConstraints=critical,CA:TRUE,pathlen:0",
            "-addext", "keyUsage=critical,keyCertSign,cRLSign", "-keyout", "root.key", "-out", "root.pem")
    openssl(directory, "req", "-new", "-newkey", "rsa:2048", "-nodes",
            "-subj", "/CN=Pressjet Fixture Signer", "-keyout", "leaf.key", "-out", "leaf.csr")
    (directory / "leaf.ext").write_text(
        "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,nonRepudiation\n"
    )
    openssl(directory, "x509", "-req", "-in", "leaf.csr", "-CA", "root.pem", "-CAkey", "root.key",
            "-set_serial", "1", "-days", "1", "-sha256", "-extfile", "leaf.ext", "-out", "leaf.pem")
    openssl(directory, "pkcs12", "-export", "-inkey", "leaf.key", "-in", "leaf.pem",
            "-certfile", "root.pem", "-passout", "pass:fixture", "-out", "signer.p12")
    return base64.b64encode((directory / "signer.p12").read_bytes()).decode()


@contextmanager
def signing_server(binary, identity):
    key = secrets.token_hex(24)
    environment = os.environ | {
        "PRESSJET_HOST": "127.0.0.1", "PRESSJET_PORT": "0", "PRESSJET_WORKERS": "1",
        "PRESSJET_ACCESS_LOG": "false", "PRESSJET_API_KEY": key,
        "PRESSJET_SIGNING_P12_BASE64": identity, "PRESSJET_SIGNING_P12_PASSPHRASE": "fixture",
    }
    with subprocess.Popen([binary, "serve"], env=environment, stderr=subprocess.PIPE, text=True) as process:
        try:
            for line in process.stderr:
                if " listening on " in line:
                    origin = line.split(" listening on ", 1)[1].split()[0]
                    yield f"http://{origin}/v1/sign", key
                    break
            else:
                raise RuntimeError("The fixture signing server did not report a loopback address")
        finally:
            process.terminate()
            process.wait(timeout=10)


def signature_status(data, roots):
    reader = PdfFileReader(BytesIO(data))
    signature, = reader.embedded_signatures
    return validate_pdf_signature(signature, ValidationContext(trust_roots=roots, allow_fetching=False))


def certify_fixture(binary, source, directory):
    identity = test_certificate(directory)
    with signing_server(binary, identity) as (url, key):
        body = {"version": 1, "pdf": base64.b64encode(source.read_bytes()).decode(), "signature": {
            "name": "Pressjet Fixture Signer", "reason": CERTIFICATION_REASON, "certify": True,
            "signingTime": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        }}
        request = Request(url, data=json.dumps(body).encode(), headers={
            "Authorization": "Bearer " + key, "Content-Type": "application/json",
        })
        with urlopen(request, timeout=15) as response:
            data = response.read()

    signed = directory / "certified.pdf"
    signed.write_bytes(data)
    return signed


def check_recipient_signature(pdf, root, accepted):
    verifier = Path(__file__).with_name("verify_recipient_pdf.py")
    result = subprocess.run([sys.executable, verifier, pdf, "--trust-anchor", root,
                             "--require-certification"], capture_output=True, text=True)
    report = json.loads(result.stdout)
    assert result.returncode == (0 if accepted else 1) and report["accepted"] == accepted, report
    if accepted:
        signature, = report["signatures"]
        assert signature["authorSignature"] and signature["coverage"] == "ENTIRE_FILE", report


def check_signatures(binary, edited, directory):
    signed = certify_fixture(binary, edited, directory)
    data = signed.read_bytes()
    root = x509.Certificate.load(pem.unarmor((directory / "root.pem").read_bytes())[2])
    status = signature_status(data, [root])
    assert status.intact and status.valid and status.trusted and status.docmdp_ok, status
    unknown_signer = signature_status(data, [])
    assert unknown_signer.intact and unknown_signer.valid and not unknown_signer.trusted, unknown_signer
    tool = subprocess.run(["pdfsig", "-nocert", signed], capture_output=True, text=True, check=True)
    assert "Signature is Valid" in tool.stdout, tool.stdout

    marker = CERTIFICATION_REASON.encode()
    assert data.count(marker) == 1
    tampered = data.replace(marker, b"x" + marker[1:], 1)
    bad = signature_status(tampered, [root])
    assert not bad.intact, bad
    tampered_path = directory / "changed-bytes.pdf"
    tampered_path.write_bytes(tampered)
    tool = subprocess.run(["pdfsig", "-nocert", tampered_path], capture_output=True, text=True)
    assert "Signature is Valid" not in tool.stdout and "Signature Validation" in tool.stdout, tool.stdout

    writer = PdfWriter(signed, incremental=True)
    writer.add_blank_page(width=612, height=792)
    changed = BytesIO()
    writer.write(changed)
    assert changed.getvalue().startswith(data)
    revision = signature_status(changed.getvalue(), [root])
    assert revision.intact and revision.valid and not revision.docmdp_ok, revision
    appended = directory / "appended-page.pdf"
    appended.write_bytes(changed.getvalue())

    for pdf, accepted in ((signed, True), (tampered_path, False), (appended, False), (edited, False)):
        check_recipient_signature(pdf, directory / "root.pem", accepted)
    print("The recipient verifier accepted the certified PDF and rejected unsigned or modified copies.")


def check_nss_trust(directory):
    store = directory / "recipient-nss"
    store.mkdir()
    database = f"sql:{store}"
    subprocess.run(["certutil", "-N", "--empty-password", "-d", database], check=True)
    command = ["pdfsig", "-nssdir", store, directory / "certified.pdf"]
    before = subprocess.run(command, capture_output=True, text=True, check=True).stdout
    assert "Signature is Valid" in before and "Certificate issuer isn't Trusted" in before, before
    subprocess.run(["certutil", "-A", "-d", database, "-n", "Pressjet fixture root",
                    "-t", "CT,C,C", "-i", directory / "root.pem"], check=True)
    after = subprocess.run(command, capture_output=True, text=True, check=True).stdout
    assert "Signature is Valid" in after and "Certificate is Trusted" in after, after
    print("Poppler verified the certificate chain after adding the fixture root to the isolated NSS store.")



def check_html_form(binary, directory):
    sample = Path(__file__).resolve().parent.parent / "examples" / "forms" / "intake.html"
    output = directory / "intake.pdf"
    subprocess.run([binary, "render", sample, "--quiet", "-o", output], check=True)

    fields = PdfReader(output).get_fields()
    assert set(fields) == {"applicant", "notes", "consent", "contact", "language", "services", "approval"}
    assert fields["applicant"]["/V"] == "José García"
    assert fields["notes"]["/V"] == "Primera línea\nSegunda línea"
    assert fields["contact"]["/V"] == "/email"
    assert fields["contact"]["/TU"] == "Contacto preferido"
    assert {reference.get_object()["/Contents"] for reference in fields["contact"]["/Kids"]} == {"Correo", "Teléfono"}
    assert fields["language"]["/V"] == "es"
    assert fields["services"]["/V"] == ["housing", "transport"]
    assert "/V" not in fields["approval"]

    pdfium, _ = pdfium_read(output)
    assert set(pdfium) == set(fields)
    assert pdfium["applicant"][0] == "José García"
    with pymupdf.open(output) as pdf:
        widgets = [widget for page in pdf for widget in page.widgets()]
        assert sorted(widget.field_type_string for widget in widgets) == [
            "CheckBox", "ComboBox", "ListBox", "RadioButton", "RadioButton", "Signature", "Text", "Text",
        ]
    print("pypdf, PDFium and MuPDF opened the HTML example and read its interactive fields.")

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--artifacts", type=Path, help="Save synthetic recipient fixtures in a new folder")
    parser.add_argument("--check-nss", action="store_true", help="Verify recipient trust with Poppler and certutil")
    parser.add_argument("--certify-input", type=Path, help="Also certify an unsigned PDF with a fixture key")
    args = parser.parse_args()
    binary = args.binary.resolve()
    with TemporaryDirectory(prefix="pressjet-pdf-readers-") as path:
        directory = Path(path)
        layout = directory / "layout.json"
        layout.write_text(json.dumps(fixture()))
        source = directory / "fields.pdf"
        subprocess.run([binary, "render", layout, "--quiet", "-o", source], check=True)
        edited = directory / "edited.pdf"
        check_fields(source, edited, directory / "edited-pdfium.pdf")
        check_html_form(binary, directory)
        check_signatures(binary, edited, directory)
        if args.check_nss:
            check_nss_trust(directory)
        if args.certify_input:
            extra = directory / "additional-certification"
            extra.mkdir()
            certified = certify_fixture(binary, args.certify_input, extra)
            check_recipient_signature(certified, extra / "root.pem", True)
            check_recipient_signature(directory / "certified.pdf", extra / "root.pem", False)
            print("The recipient verifier accepted the additionally certified PDF.")
        if args.artifacts:
            args.artifacts.mkdir(parents=True)
            for name in ("fields.pdf", "edited.pdf", "edited-pdfium.pdf", "certified.pdf", "changed-bytes.pdf",
                         "appended-page.pdf", "root.pem"):
                shutil.copyfile(directory / name, args.artifacts / name)
            if args.certify_input:
                shutil.copyfile(certified, args.artifacts / "certified-input.pdf")
                shutil.copyfile(extra / "root.pem", args.artifacts / "certified-input-root.pem")


if __name__ == "__main__":
    main()
