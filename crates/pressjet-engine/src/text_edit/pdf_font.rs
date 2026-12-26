//! The fonts of an existing PDF as an edit needs them: how wide each code is, which text it
//! stands for, and which characters the font can still draw.

use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};

use lopdf::{Dictionary, Document, Encoding, Object};
use skrifa::raw::TableProvider;

use crate::fonts::{Family, fonts};

const MIB: usize = 1 << 20;
/// The most bytes read from one embedded font program.
const MAX_PROGRAM: usize = 32 * MIB;

/// Why text set in a font cannot be edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Problem {
    /// Its codes are not one byte or `Identity-H`, so they cannot be split or measured.
    Codes,
    /// It does not say how wide its characters are.
    Widths,
    Missing,
}

enum Program {
    /// The reader supplies the font.
    NotEmbedded,
    /// A TrueType program: its glyphs can be looked up. The map takes a CID to its glyph.
    TrueType {
        data: Vec<u8>,
        glyphs: Option<Vec<u8>>,
    },
    Other,
}

pub(super) struct PdfFont<'d> {
    /// The base font's name without its subset tag.
    pub name: String,
    pub subset: bool,
    /// Codes take two bytes instead of one.
    pub wide: bool,
    pub bold: bool,
    pub italic: bool,
    pub serif: bool,
    pub mono: bool,
    /// Above and below the baseline, as fractions of the font size; below is negative.
    pub ascent: f64,
    pub descent: f64,
    pub problem: Option<Problem>,
    encoding: Option<Encoding<'d>>,
    /// In thousandths of the font size.
    widths: HashMap<u32, f64>,
    default_width: f64,
    program: Program,
    type3: bool,
    has_unicode_map: bool,
    /// The characters the descriptor's `CharSet` lists.
    listed: HashSet<char>,
    /// Codes shown on the page, whose glyphs exist.
    pub shown: RefCell<HashSet<u32>>,
    /// The first code shown for each character, worked out when an edit first asks.
    by_character: OnceCell<HashMap<char, u32>>,
}

fn number(document: &Document, value: &Object) -> Option<f64> {
    document
        .dereference(value)
        .ok()?
        .1
        .as_float()
        .ok()
        .map(f64::from)
        .filter(|value| value.is_finite())
}

fn entry<'d>(document: &'d Document, dictionary: &'d Dictionary, key: &[u8]) -> Option<&'d Object> {
    dictionary.get_deref(key, document).ok()
}

fn integer(document: &Document, dictionary: &Dictionary, key: &[u8]) -> Option<f64> {
    number(document, dictionary.get(key).ok()?)
}

/// The widths of a composite font: `first [w …]` or `first last w`.
fn cid_widths(document: &Document, font: &Dictionary) -> Option<HashMap<u32, f64>> {
    let mut widths = HashMap::new();
    let Some(list) = entry(document, font, b"W") else { return Some(widths) };
    let list = list.as_array().ok()?;
    let mut at = 0;
    let mut ranges = 0;
    while at + 1 < list.len() {
        let first = number(document, &list[at])? as u32;
        let next = document.dereference(&list[at + 1]).ok()?.1;
        if let Ok(items) = next.as_array() {
            for (index, item) in items.iter().enumerate().take(65_536) {
                widths.insert(first.checked_add(index as u32)?, number(document, item)?);
            }
            at += 2;
        } else {
            let last = number(document, next)? as u32;
            let width = number(document, list.get(at + 2)?)?;
            // A few entries could ask for the same thousands of codes again and again.
            ranges += last.saturating_sub(first);
            if last > 65_535 || ranges > 1 << 20 {
                return None;
            }
            widths.extend((first..=last).map(|code| (code, width)));
            at += 3;
        }
    }
    Some(widths)
}

/// The family of the engine with the metrics of a standard font, which a PDF may name without
/// giving its widths.
fn standard_family(name: &str) -> Option<&'static str> {
    let name = name.to_ascii_lowercase();
    if name.contains("symbol") || name.contains("dingbat") {
        None
    } else if name.starts_with("helvetica") || name.starts_with("arial") {
        Some("helvetica")
    } else if name.starts_with("times") {
        Some("times-roman")
    } else if name.starts_with("courier") {
        Some("courier")
    } else {
        None
    }
}

/// The character of a glyph name a `CharSet` lists: letters, digits and common punctuation.
fn glyph_character(name: &[u8]) -> Option<char> {
    const NAMES: [(&[u8], char); 34] = [
        (b"space", ' '),
        (b"zero", '0'),
        (b"one", '1'),
        (b"two", '2'),
        (b"three", '3'),
        (b"four", '4'),
        (b"five", '5'),
        (b"six", '6'),
        (b"seven", '7'),
        (b"eight", '8'),
        (b"nine", '9'),
        (b"period", '.'),
        (b"comma", ','),
        (b"colon", ':'),
        (b"semicolon", ';'),
        (b"hyphen", '-'),
        (b"slash", '/'),
        (b"parenleft", '('),
        (b"parenright", ')'),
        (b"dollar", '$'),
        (b"percent", '%'),
        (b"ampersand", '&'),
        (b"at", '@'),
        (b"numbersign", '#'),
        (b"quoteright", '\u{2019}'),
        (b"quotesingle", '\''),
        (b"aacute", 'á'),
        (b"eacute", 'é'),
        (b"iacute", 'í'),
        (b"oacute", 'ó'),
        (b"uacute", 'ú'),
        (b"ntilde", 'ñ'),
        (b"Ntilde", 'Ñ'),
        (b"udieresis", 'ü'),
    ];
    if let [letter] = name {
        return letter.is_ascii_alphabetic().then(|| char::from(*letter));
    }
    NAMES.iter().find(|(known, _)| *known == name).map(|(_, character)| *character)
}

impl<'d> PdfFont<'d> {
    /// Text whose font the page does not define.
    pub fn missing() -> Self {
        PdfFont {
            name: String::new(),
            subset: false,
            wide: false,
            bold: false,
            italic: false,
            serif: false,
            mono: false,
            ascent: 0.8,
            descent: -0.2,
            problem: Some(Problem::Missing),
            encoding: None,
            widths: HashMap::new(),
            default_width: 0.0,
            program: Program::NotEmbedded,
            type3: false,
            has_unicode_map: false,
            listed: HashSet::new(),
            shown: RefCell::default(),
            by_character: OnceCell::new(),
        }
    }

    pub fn read(document: &'d Document, font: &'d Dictionary) -> Self {
        let mut found = Self::missing();
        let subtype = font.get(b"Subtype").and_then(Object::as_name).unwrap_or_default();
        found.wide = subtype == b"Type0";
        found.type3 = subtype == b"Type3";
        let inner = if found.wide {
            entry(document, font, b"DescendantFonts")
                .and_then(|list| list.as_array().ok()?.first())
                .and_then(|item| document.dereference(item).ok()?.1.as_dict().ok())
        } else {
            Some(font)
        };
        let Some(inner) = inner else { return found };

        let name = entry(document, font, b"BaseFont")
            .or_else(|| entry(document, font, b"Name"))
            .and_then(|name| name.as_name().ok())
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .unwrap_or_default();
        match name.split_once('+') {
            Some((tag, rest))
                if tag.len() == 6 && tag.bytes().all(|byte| byte.is_ascii_uppercase()) =>
            {
                found.subset = true;
                found.name = rest.to_owned();
            }
            _ => found.name = name,
        }

        let descriptor =
            entry(document, inner, b"FontDescriptor").and_then(|value| value.as_dict().ok());
        found.style(document, descriptor);
        found.program = program(document, inner, descriptor);
        found.encoding = font.get_font_encoding_with_limit(document, 4 * MIB).ok();
        found.has_unicode_map = font.has(b"ToUnicode");
        found.problem = found.measure(document, font, inner, descriptor).err();
        found
    }

    fn style(&mut self, document: &Document, descriptor: Option<&Dictionary>) {
        let value = |key: &[u8]| integer(document, descriptor?, key);
        let flags = value(b"Flags").unwrap_or(0.0) as u32;
        let name = self.name.to_ascii_lowercase();
        let named = |words: &[&str]| words.iter().any(|word| name.contains(word));
        self.bold = named(&["bold", "black", "heavy", "semibold", "demi"])
            || flags & 1 << 18 != 0
            || value(b"FontWeight").is_some_and(|weight| weight >= 600.0);
        self.italic = named(&["italic", "oblique"])
            || flags & 1 << 6 != 0
            || value(b"ItalicAngle").is_some_and(|angle| angle != 0.0);
        self.mono = named(&["courier", "mono", "consolas"]) || flags & 1 != 0;
        self.serif = named(&["times", "serif", "georgia", "garamond", "cambria", "roman"])
            && !named(&["sans"])
            || flags & 1 << 1 != 0;
        self.ascent = value(b"Ascent")
            .map(|ascent| ascent / 1000.0)
            .filter(|ascent| (0.4..=1.3).contains(ascent))
            .unwrap_or(0.8);
        self.descent = value(b"Descent")
            .map(|descent| -descent.abs() / 1000.0)
            .filter(|descent| (-0.6..=-0.05).contains(descent))
            .unwrap_or(-0.2);
        if let Some(Object::String(names, _)) =
            descriptor.and_then(|descriptor| entry(document, descriptor, b"CharSet"))
        {
            self.listed = names
                .split(|byte| *byte == b'/')
                .filter_map(|name| glyph_character(name.trim_ascii()))
                .collect();
        }
    }

    fn measure(
        &mut self,
        document: &Document,
        font: &Dictionary,
        inner: &Dictionary,
        descriptor: Option<&Dictionary>,
    ) -> Result<(), Problem> {
        if self.wide {
            let identity = entry(document, font, b"Encoding")
                .and_then(|encoding| encoding.as_name().ok())
                == Some(b"Identity-H");
            if !identity {
                return Err(Problem::Codes);
            }
            self.widths = cid_widths(document, inner).ok_or(Problem::Widths)?;
            self.default_width = integer(document, inner, b"DW").unwrap_or(1000.0);
            return Ok(());
        }

        let scale = if self.type3 {
            let matrix = entry(document, font, b"FontMatrix")
                .and_then(|matrix| matrix.as_array().ok())
                .ok_or(Problem::Widths)?;
            matrix.first().and_then(|first| number(document, first)).ok_or(Problem::Widths)?
                * 1000.0
        } else {
            1.0
        };
        if let Some(widths) = entry(document, font, b"Widths").and_then(|list| list.as_array().ok())
        {
            let first = integer(document, font, b"FirstChar").unwrap_or(0.0) as u32;
            for (index, width) in widths.iter().take(256).enumerate() {
                let width = number(document, width).ok_or(Problem::Widths)?;
                self.widths.insert(first + index as u32, width * scale);
            }
            self.default_width = descriptor
                .and_then(|descriptor| integer(document, descriptor, b"MissingWidth"))
                .unwrap_or(0.0);
            return Ok(());
        }

        let family = standard_family(&self.name).ok_or(Problem::Widths)?;
        let family = Family::from_name(family).ok_or(Problem::Widths)?;
        let weight = if self.bold { 700.0 } else { 400.0 };
        let face = fonts().face(fonts().resolve(family, weight, self.italic).0);
        for code in 0..=255 {
            if let Some(character) = self.text(code).and_then(|text| text.chars().next()) {
                self.widths.insert(code, face.character_width(character, 1000.0).into());
            }
        }
        Ok(())
    }

    /// The bytes of `code` in a string.
    pub fn bytes(&self, code: u32) -> Vec<u8> {
        if self.wide { (code as u16).to_be_bytes().to_vec() } else { vec![code as u8] }
    }

    /// The codes of a string shown in this font.
    pub fn codes(&self, text: &[u8]) -> Vec<u32> {
        if self.wide {
            text.chunks(2)
                .map(|pair| u32::from(pair[0]) << 8 | u32::from(*pair.get(1).unwrap_or(&0)))
                .collect()
        } else {
            text.iter().map(|byte| u32::from(*byte)).collect()
        }
    }

    /// The width of `code` as a fraction of the font size.
    pub fn width(&self, code: u32) -> f64 {
        self.widths.get(&code).copied().unwrap_or(self.default_width) / 1000.0
    }

    /// The text `code` stands for, if the font says.
    pub fn text(&self, code: u32) -> Option<String> {
        let text = self.encoding.as_ref()?.bytes_to_string(&self.bytes(code)).ok()?;
        (!text.is_empty() && !text.contains(['\u{fffd}', '\0'])).then_some(text)
    }

    /// A code that draws `character`, when the font surely has the glyph: an embedded subset
    /// may map a character it no longer holds.
    pub fn code_for(&self, character: char) -> Option<u32> {
        // A code the page already shows comes first, and the choice never depends on hashing.
        let shown = self.by_character.get_or_init(|| {
            let mut codes: Vec<u32> = self.shown.borrow().iter().copied().collect();
            codes.sort_unstable();
            let mut found = HashMap::new();
            for code in codes {
                let text = self.text(code).unwrap_or_default();
                let mut characters = text.chars();
                if let (Some(character), None) = (characters.next(), characters.next()) {
                    found.entry(character).or_insert(code);
                }
            }
            found
        });
        if let Some(code) = shown.get(&character) {
            return Some(*code);
        }
        let wanted = character.to_string();
        let means = |code: &u32| self.text(*code).as_deref() == Some(&wanted);
        if self.wide {
            let bytes = self.encoding.as_ref()?.string_to_bytes(&wanted);
            let code = (bytes.len() == 2).then(|| self.codes(&bytes)[0])?;
            return Some(code).filter(means).filter(|code| self.draws(*code, character));
        }
        (0..=255).filter(means).find(|code| self.draws(*code, character))
    }

    fn draws(&self, code: u32, character: char) -> bool {
        match &self.program {
            Program::NotEmbedded => !self.type3 && self.widths.contains_key(&code),
            Program::TrueType { data, glyphs } => {
                self.has_glyph(data, glyphs.as_deref(), code, character).unwrap_or(false)
            }
            Program::Other => {
                let measured = self.widths.get(&code).is_some_and(|width| *width > 0.0);
                measured
                    && (!self.subset || self.has_unicode_map || self.listed.contains(&character))
            }
        }
    }

    /// Whether the TrueType program has an outline for `code`.
    fn has_glyph(
        &self,
        data: &[u8],
        glyphs: Option<&[u8]>,
        code: u32,
        character: char,
    ) -> Option<bool> {
        let font = skrifa::FontRef::new(data).ok()?;
        let glyph = if self.wide {
            match glyphs {
                Some(map) => {
                    let at = code as usize * 2;
                    u32::from(u16::from_be_bytes(map.get(at..at + 2)?.try_into().ok()?))
                }
                None => code,
            }
        } else {
            let cmap = font.cmap().ok()?;
            let find = |platform: u16, encoding: u16, value: u32| {
                cmap.encoding_records()
                    .iter()
                    .filter(|record| {
                        record.platform_id() as u16 == platform && record.encoding_id() == encoding
                    })
                    .filter_map(|record| record.subtable(cmap.offset_data()).ok())
                    .find_map(|table| table.map_codepoint(value))
                    .map(|glyph| glyph.to_u32())
                    .filter(|glyph| *glyph != 0)
            };
            find(3, 1, character.into())
                .or_else(|| find(3, 0, 0xf000 + code))
                .or_else(|| find(3, 0, code))
                .or_else(|| find(1, 0, code))?
        };
        if glyph == 0 {
            return Some(false);
        }
        let outline =
            font.loca(None).ok()?.get_glyf(skrifa::GlyphId::new(glyph), &font.glyf().ok()?);
        Some(character.is_whitespace() || outline.ok()?.is_some())
    }
}

fn program(document: &Document, font: &Dictionary, descriptor: Option<&Dictionary>) -> Program {
    let Some(descriptor) = descriptor else {
        return if font.has(b"CharProcs") { Program::Other } else { Program::NotEmbedded };
    };
    if let Some(stream) =
        entry(document, descriptor, b"FontFile2").and_then(|value| value.as_stream().ok())
    {
        let Ok(data) = stream.decompressed_content_with_limit(MAX_PROGRAM) else {
            return Program::Other;
        };
        let glyphs = entry(document, font, b"CIDToGIDMap")
            .and_then(|map| map.as_stream().ok())
            .and_then(|map| map.decompressed_content_with_limit(MIB).ok());
        return Program::TrueType { data, glyphs };
    }
    if descriptor.has(b"FontFile") || descriptor.has(b"FontFile3") || font.has(b"CharProcs") {
        Program::Other
    } else {
        Program::NotEmbedded
    }
}
