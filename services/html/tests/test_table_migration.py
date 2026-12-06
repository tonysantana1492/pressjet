import unittest

from import_invoice import ProfileError, import_invoice
from migrate_reference import REFERENCES, migrate


class TableTests(unittest.TestCase):
    table = """<!doctype html><table><colgroup><col style="width:70%"><col style="width:30%"></colgroup>
    <thead><tr><th>Item</th><th>Amount</th></tr></thead>
    <tbody><tr><td>A</td><td>$25</td></tr></tbody></table>"""

    def test_grid_survives_translation(self):
        page = import_invoice(self.table.encode())["children"][0]
        header, row = page["children"][0]["children"]
        self.assertTrue(header["properties"]["fixed"])
        self.assertFalse(row["properties"]["wrap"])
        self.assertEqual(
            [c["properties"]["style"]["width"] for c in row["children"]], ["70%", "30%"]
        )

    def test_unsupported_grids_fail_closed(self):
        for old, new in [
            ("70%", "69%"),
            ("<td>A", '<td rowspan="2">A'),
            ("<td>$25</td>", ""),
            ("</tr></tbody>", "</tr>lost</tbody>"),
            ("<td>A", "<td><img src='a'>A"),
        ]:
            with self.subTest(new=new), self.assertRaises(ProfileError):
                import_invoice(self.table.replace(old, new).encode())


class MigrationTests(unittest.TestCase):
    def test_changed_invoice_values_come_from_input(self):
        for family, old, new in [
            ("anvil", "$105.00", "$107.50"),
            ("sparksuite", "Website design", "Illustration"),
        ]:
            with self.subTest(family=family):
                source = (REFERENCES / family / "invoice.html").read_bytes()
                doc = migrate(source.replace(old.encode(), new.encode()), family)

                def strings(node):
                    for child in node["children"]:
                        if isinstance(child, str):
                            yield child
                        else:
                            yield from strings(child)

                words = " ".join(strings(doc))
                self.assertIn(new, words)
                self.assertNotIn(old, words)

    def test_template_drift_is_rejected(self):
        source = (REFERENCES / "sparksuite" / "invoice.html").read_bytes()
        for old, new in [
            (b"<td>$300.00", b"<td hidden>$300.00"),
            (b"#555", b"#444"),
            (b"</body>", b"<p>Adjustment $12</p></body>"),
        ]:
            with self.subTest(new=new), self.assertRaises(ProfileError):
                migrate(source.replace(old, new), "sparksuite")
