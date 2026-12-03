# SPDX-License-Identifier: Apache-2.0
"""CSS accepted by the local text-block invoice profile."""

import math
import re

import tinycss2


class ProfileError(ValueError):
    """A document falls outside the local pilot profile."""


def declarations(source):
    styles = {}
    for decl in tinycss2.parse_blocks_contents(source, skip_comments=True, skip_whitespace=True):
        if decl.type != "declaration" or decl.important:
            raise ProfileError("unsupported CSS declaration or priority")
        tokens = [v for v in decl.value if v.type not in {"whitespace", "comment"}]
        if len(tokens) != 1:
            raise ProfileError("expected one CSS value")
        value = tokens[0]
        prop = decl.lower_name
        if prop == "color" and value.type == "hash" and re.fullmatch("[a-fA-F0-9]{6}", value.value):
            styles["color"] = "#" + value.value.lower()
        elif (
            prop == "text-align"
            and value.type == "ident"
            and value.lower_value in {"left", "right", "center"}
        ):
            styles["textAlign"] = value.lower_value
        elif (
            prop == "font-weight"
            and value.type == "ident"
            and value.lower_value in {"bold", "normal"}
        ):
            styles["fontWeight"] = value.lower_value
        elif prop in {"font-size", "padding-top", "padding-bottom", "margin-top", "margin-bottom"}:
            if value.type != "dimension" or value.lower_unit not in {"pt", "px"}:
                raise ProfileError("expected a point or pixel length")
            points = value.value * (0.75 if value.lower_unit == "px" else 1)
            if (
                not math.isfinite(points)
                or not 0 <= points <= 100
                or (prop == "font-size" and points < 1)
            ):
                raise ProfileError("CSS length exceeds the pilot range")
            first, second = prop.split("-")
            styles[first + second.title()] = points
        else:
            raise ProfileError("unsupported CSS property or value")
    return styles


def append_rules(source, rules):
    for rule in tinycss2.parse_stylesheet(source, skip_comments=True, skip_whitespace=True):
        if len(rules) >= 64:
            raise ProfileError("stylesheet exceeds 64 rules")
        if rule.type != "qualified-rule":
            raise ProfileError("only tag and class rules are supported")
        selector = rule.prelude[:]
        while selector and selector[-1].type == "whitespace":
            selector.pop()
        if (
            len(selector) == 1
            and selector[0].type == "ident"
            and selector[0].lower_value in {"h1", "h2", "p", "th", "td"}
        ):
            rules.append((0, selector[0].lower_value, declarations(rule.content)))
        elif (
            len(selector) == 2
            and selector[0].type == "literal"
            and selector[0].value == "."
            and selector[1].type == "ident"
        ):
            rules.append((1, selector[1].value, declarations(rule.content)))
        else:
            raise ProfileError("only single tag and class selectors are supported")
