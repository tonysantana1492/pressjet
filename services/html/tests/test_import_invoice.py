from pathlib import Path
import unittest

from import_invoice import import_invoice, MAX_BYTES, MAX_MARKUP_OPENERS, ProfileError


class ImportTests(unittest.TestCase):
    def test_invoice(self):
        doc = import_invoice(Path(__file__).with_name("simple.html").read_bytes())
        self.assertEqual(doc["properties"]["title"], "Invoice PJ-001")
        blocks = doc["children"][0]["children"]
        self.assertEqual([block["children"][0] for block in blocks], [
            "Invoice PJ-001", "Billed to North & Pine", "Services",
            "Layout review — 2 × $45.00 = $90.00",
            "Proof copy — 1 × $10.00 = $10.00", "Total USD $100.00",
        ])
        self.assertEqual(blocks[-1]["properties"]["style"]["textAlign"], "right")

    def test_rejected_input(self):
        for fragment in [
            b"<script></script>", b"<img src='logo.png'>", b"<p hidden>total</p>",
            b"<p style='display:none'>total</p>", b"<p>A</p>lost",
            b"<table><tr><td>item</td></tr></table>", b"<p><span>item</span></p>",
            b"<link rel='stylesheet' href='style.css'>", b"<p>invalid \xff</p>",
        ]:
            with self.subTest(fragment=fragment), self.assertRaises(ProfileError):
                import_invoice(b"<!doctype html>" + fragment)

    def test_input_budgets(self):
        for source in (b"x" * (MAX_BYTES + 1), b"<p>" * (MAX_MARKUP_OPENERS + 1)):
            with self.assertRaisesRegex(ProfileError, "limit"):
                import_invoice(source)

    def test_stylesheet_cascade(self):
        source = b"""<!doctype html><style>.price {color:#111111} p {color:#222222}
            .right {text-align:right} .price {color:#333333}</style>
            <p class="price right">1</p><p class="price" style="COLOR:#444444">2</p>"""
        blocks = import_invoice(source)["children"][0]["children"]
        self.assertEqual(blocks[0]["properties"]["style"]["color"], "#333333")
        self.assertEqual(blocks[0]["properties"]["style"]["textAlign"], "right")
        self.assertEqual(blocks[1]["properties"]["style"]["color"], "#444444")

    def test_stylesheet_profile(self):
        for css in [".a .b {color:#abcdef}", "@import 'file.css';", "p{color:url(a)}",
                    "p{color:#ffffff!important}", ".unused{display:none}", "p{}" * 65]:
            with self.subTest(css=css), self.assertRaises(ProfileError):
                import_invoice(f"<!doctype html><style>{css}</style><p>Total</p>".encode())

    def test_published_reference_profiles(self):
        references = Path(__file__).with_name("references")
        for family in ["anvil", "sparksuite"]:
            with self.subTest(family=family), self.assertRaises(ProfileError):
                import_invoice((references / family / "invoice.html").read_bytes())
        sample = import_invoice((references / "anvil/items-pilot.html").read_bytes())
        blocks = sample["children"][0]["children"]
        self.assertEqual(blocks[-1]["children"], ["Total Due $105.00"])
        self.assertEqual(blocks[-1]["properties"]["style"]["color"], "#fb7578")
