import unittest
from pathlib import Path

from print_html import compile_html
from print_input import ProfileError


class CommonImportTests(unittest.TestCase):
    def test_new_table_with_arbitrary_classes(self):
        data = b"""<!doctype html><style>.bill td:last-child{text-align:right}</style>
            <table class=bill><tr><td rowspan=2>Lab</td><td>$2.00</td></tr>
            <tr><td>$3.00</td></tr></table>"""
        doc, warnings = compile_html(data)
        runs = [n for n in doc["children"][0]["children"] if n["type"] == "text"]
        self.assertEqual([n["children"][0] for n in runs], ["Lab", "$2.00", "$3.00"])
        self.assertEqual(warnings, [])

    def test_reject_active_content_unattached_resources_and_unbounded_grids(self):
        for body in [
            b"<script>test</script>",
            b"<img src=file:///invoice.png>",
            b"<p onclick='noop()'>adjustment</p>",
            b"<table><tr><td colspan=500>total",
            b"<style>@import 'bill.css';</style>",
            b"<style>p{background:url(logo)}</style>",
            b"<p style='color:bogus'>Total",
            b"<style>@font-face{src:local(hidden)}</style>",
            b"<p style='transform:rotate(30deg)'>x",
        ]:
            with self.subTest(body=body), self.assertRaises(ProfileError):
                compile_html(body)

    def test_images_require_explicit_binding(self):
        source = b"<p>Local logo</p><img src='logo.png'>"
        with self.assertRaises(ProfileError):
            compile_html(source)
        data = (Path(__file__).parent / "references/sparksuite/logo.png").read_bytes()
        doc, _ = compile_html(source, images={"logo.png": data}, stylesheets=["img{width:30px}"])
        self.assertTrue(any(n["type"] == "image" for n in doc["children"][0]["children"]))
        _, warnings = compile_html(source, omissions=["logo.png"])
        self.assertTrue(warnings)
