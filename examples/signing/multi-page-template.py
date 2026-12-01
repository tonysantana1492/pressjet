#!/usr/bin/env python3
"""Generate a native signing template with initial boxes and a final signature page."""

import argparse
import json


def make_template(signers, pages):
    if not 1 <= signers <= 32 or not 1 <= pages or signers * pages > 256:
        raise ValueError("Choose 1–32 signers and at most 256 boxes across the pages.")

    root = ["document", {"title": "Multi-page service agreement", "lang": "en"}]
    for page_number in range(1, pages + 1):
        final = page_number == pages
        page = [
            "page", {"size": "A4", "style": {"display": "block", "padding": 45, "fontSize": 12}},
            ["text", {"style": {"fontSize": 20, "fontWeight": "bold", "marginBottom": 16}},
             f"Service agreement · page {page_number}"],
            ["text", ["field", f"page_{page_number}"]],
        ]
        columns = (1 if signers <= 16 else 2) if final else 8
        width = (480 if columns == 1 else 225) if final else 54
        mark = "signature" if final else "initials"
        for position in range(signers):
            row, column = divmod(position, columns)
            rows = (signers + columns - 1) // columns
            page.append([
                "view", {"wrap": False, "style": {
                    "position": "absolute", "width": width, "left": 45 + column * (width + 8),
                    "bottom": 45 + (rows - row - 1) * 38,
                }},
                ["text", {"style": {"fontSize": 8}}, f"Signer {position + 1}"],
                ["view", {"id": f"sig:{position + 1}:{mark}:page-{page_number}",
                          "wrap": False, "style": {"width": width, "height": 23, "borderBottomWidth": 1}}],
            ])
        root.append(page)
    return {"v": 1, "root": root}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--signers", type=int, default=4)
    parser.add_argument("--pages", type=int, default=5)
    args = parser.parse_args()
    try:
        print(json.dumps(make_template(args.signers, args.pages), indent=2, ensure_ascii=False))
    except ValueError as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
