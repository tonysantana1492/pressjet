"""Generate relocation-free lookup tables in private copies of pinned dependencies."""
import hashlib
from pathlib import Path
import re
import sys


def source(path, digest):
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"Review compact table generation for {path}")
    return data.decode()


# Each table uses one contiguous UTF-8 string and byte ranges instead of a
# pointer per entry. Rust checks slicing boundaries. No runtime initialization.
def table(name, value_type, rows, visibility="pub(crate)"):
    ordered = sorted(rows.items())
    blob = "".join(key for key, _ in ordered)
    if not re.fullmatch(r"[A-Za-z0-9_.;]*", blob):
        raise ValueError(f"Unexpected character in {name}")
    entries = []
    start = 0
    for key, value in ordered:
        end = start + len(key)
        entries.append(f"({start},{end},{value}),")
        start = end
    return f"""
#[allow(non_camel_case_types)]
{visibility} struct {name}Table;
{visibility} static {name}: {name}Table = {name}Table;
impl {name}Table {{
    {visibility} fn get(&self, key: &str) -> Option<&'static {value_type}> {{
        const TEXT: &str = "{blob}";
        static ROWS: &[(u32, u32, {value_type})] = &[{''.join(entries)}];
        let i = ROWS.binary_search_by(|&(a,b,_)| TEXT[a as usize..b as usize].cmp(key)).ok()?;
        Some(&ROWS[i].2)
    }}
}}
"""


def glyphs(path):
    text = source(path, "3ae9e18c10206ce893c50572c6a121db69c3f7f7c0f75ea9607b41b4c5d3dc4b")
    forward = re.findall(r'"(\w+)" => "((?:\\u\{[\da-fA-F]+\})+)",', text)
    reverse = re.findall(r"""'\\u\{([\da-fA-F]+)\}' => "(\w+)",""", text)
    if len(forward) != 4408 or len(reverse) != 3696:
        raise ValueError("Incomplete glyph table")
    # Keep the original reverse mapping. Several names share a code point.
    strings, offsets = [], {}
    pos = 0
    for value in [v for _, v in forward + reverse]:
        if value not in offsets:
            decoded = re.sub(r'\\u\{([\da-fA-F]+)\}', lambda m: chr(int(m[1], 16)), value)
            end = pos + len(decoded.encode())
            offsets[value] = f"({pos},{end})"
            strings.append(value)
            pos = end
    rows = ",".join(f"({int(k, 16)},{offsets[v]})" for k, v in sorted(reverse, key=lambda r: int(r[0], 16)))
    path.write_text(table("NAMES", "(u32,u32)", {k: offsets[v] for k, v in forward}) + f"""
fn value(&(a,b): &(u32,u32)) -> &'static str {{
    &"{''.join(strings)}"[a as usize..b as usize]
}}
pub(crate) fn get(name: &str) -> Option<&'static str> {{
    NAMES.get(name).map(value)
}}
pub(crate) fn get_reverse(c: char) -> Option<&'static str> {{
    static REVERSE: &[(u32,(u32,u32))] = &[{rows}];
    let i = REVERSE.binary_search_by_key(&(c as u32), |row| row.0).ok()?;
    Some(value(&REVERSE[i].1))
}}
""")
    return text


def metrics(path):
    text = source(path, "2ec9e608573eda459de1e1d9bda3bb494315e36bee885acc88912a11fe0caa41")
    output = []
    for name, body in re.findall(r"static (\w+): .*?phf_map! \{([^}]+)\}", text):
        rows = dict(re.findall(r'"(\w+)" => (\d+_f32),', body))
        if len(rows) != body.count("=>"):
            raise ValueError(f"Incomplete metric table {name}")
        output.append(table(name, "f32", rows))
    if len(output) != 14:
        raise ValueError("Expected 14 standard faces")
    path.write_text("".join(output))
    return text


def entities(root):
    text = source(root / "entities.rs", "4f1f33f9d1c8777371be06e2fd2987d7721b1229daeb4a0879f3f800d50256c9")
    rows = {k: f"({a},{b})" for k, a, b in re.findall(r'"&([\w;]+)", (\d+), (\d+)', text)}
    if len(rows) != 2231:
        raise ValueError("Incomplete HTML entity table")
    for k in list(rows):
        for n in range(len(k)):
            rows.setdefault(k[:n], "(0,0)")
    lib = root / "lib.rs"
    original = source(lib, "c09bff419cb84f51a5d43b6cb00b9a07af12b472ff41a9ab4b347e316c1f98ef")
    (root / "compact.rs").write_text(table("NAMED_ENTITIES", "(u32,u32)", rows, visibility="pub"))
    lib.write_text(original.replace("use phf::Map;", "").replace(
        'include!(concat!(env!("OUT_DIR"), "/named_entities.rs"));', 'include!("compact.rs");'))


if __name__ == "__main__":
    root = Path(sys.argv[1])
    fonts = root / "hayro-font-0.6.0/src/generated"
    names = glyphs(fonts / "glyph_names.rs")
    widths = metrics(fonts / "metrics.rs")
    entities(root / "web_atoms-0.3.0")
    # Parse the original Rust literals independently for the exhaustive check.
    checks = []
    for name, body in re.findall(r"static (\w+): .*?phf_map! \{\n(.*?)\n\};", names + widths, re.S):
        lookup = {"GLYPH_NAMES": "glyphs::get", "REVERSE_GLYPH_NAMES": "glyphs::get_reverse"}.get(name)
        expr = f"{lookup}(k)" if lookup else f"metrics::{name}.get(k).copied()"
        checks.append(f"for &(k,v) in pairs!{{{body}}} {{assert_eq!({expr},Some(v));}}")
    if len(checks) != 16:
        raise ValueError("Expected 16 font checks")
    (root / "checks.rs").write_text("\n".join(["{", *checks, "}"]))
