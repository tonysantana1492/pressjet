//! Fonts added to a PDF for the characters its own fonts do not have.

use std::collections::BTreeMap;
use std::sync::Arc;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use skrifa::raw::TableProvider;
use subsetter::{GlyphRemapper, subset};

use super::pdf_font::PdfFont;
use crate::fonts::{Face, Family, fonts};

/// One face added to the PDF, holding only the glyphs its edits use.
pub(super) struct Substitute {
    face_id: usize,
    face: Arc<Face>,
    /// The font's object, which grows with later edits.
    pub object: ObjectId,
    glyphs: GlyphRemapper,
    characters: BTreeMap<u16, char>,
}

pub(super) struct Substitutes {
    pub list: Vec<Substitute>,
    changed: bool,
    last_id: u32,
}

/// Whether the font file may be embedded in part.
fn usable(face: &Face) -> bool {
    let Ok(font) = skrifa::FontRef::new(face.file()) else { return false };
    let restricted =
        font.os2().is_ok_and(|os2| os2.fs_type() & 0xf == 2 || os2.fs_type() & 0x0100 != 0);
    !restricted && (font.glyf().is_ok() || font.cff().is_ok())
}

/// A family name without the spaces and style words a PDF's font name may differ in.
fn family_key(name: &str) -> String {
    let name = name.split(['-', ',']).next().unwrap_or_default();
    let name = name.strip_suffix("MT").or_else(|| name.strip_suffix("PS")).unwrap_or(name);
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

impl Substitutes {
    /// Numbers new objects after those the document has.
    pub fn new(document: &Document) -> Self {
        Substitutes { list: Vec::new(), changed: false, last_id: document.max_id }
    }

    /// The number of an object to be added while the document is still being read.
    pub fn new_id(&mut self) -> ObjectId {
        self.last_id += 1;
        (self.last_id, 0)
    }

    /// Lets the document number its own new objects again.
    pub fn sync(&mut self, document: &mut Document) {
        document.max_id = document.max_id.max(self.last_id);
        self.last_id = document.max_id;
    }

    /// A face that looks like `font` and has every character of `text`: the same family among
    /// the fonts sent with the request or installed, or else a built-in one of the same kind.
    pub fn find(&mut self, font: &PdfFont, text: &str) -> Option<usize> {
        let key = family_key(&font.name);
        let same = crate::fonts::font_families()
            .into_iter()
            .find(|family| !key.is_empty() && family_key(family) == key);
        let similar = if font.mono {
            "courier"
        } else if font.serif {
            "times-roman"
        } else {
            "helvetica"
        };
        let weight = if font.bold { 700.0 } else { 400.0 };
        let catalog = fonts();
        let (id, face) = same
            .as_deref()
            .into_iter()
            .chain([similar, "helvetica", "dejavu sans"])
            .filter_map(Family::from_name)
            .map(|family| catalog.resolve(family, weight, font.italic).0)
            .map(|id| (id, catalog.face(id)))
            .find(|(_, face)| usable(face) && text.chars().all(|c| face.glyph(c).is_some()))?;
        if let Some(known) = self.list.iter().position(|known| known.face_id == id) {
            return Some(known);
        }
        let object = self.new_id();
        self.list.push(Substitute {
            face_id: id,
            face,
            object,
            glyphs: GlyphRemapper::new(),
            characters: BTreeMap::new(),
        });
        Some(self.list.len() - 1)
    }

    /// The code of a character in a font [`Substitutes::find`] returned, and its width as a
    /// fraction of the font size.
    pub fn code(&mut self, font: usize, character: char) -> (u32, f64) {
        let font = &mut self.list[font];
        let glyph = font.face.glyph(character).unwrap_or(0);
        let code = font.glyphs.remap(glyph);
        // Characters that share a glyph share its code: the first one names it.
        font.characters.entry(code).or_insert_with(|| {
            self.changed = true;
            character
        });
        (code.into(), f64::from(font.face.character_width(character, 1000.0)) / 1000.0)
    }

    /// Writes the fonts whose glyphs changed since the last call.
    pub fn write(&mut self, document: &mut Document) -> Result<(), String> {
        if !std::mem::take(&mut self.changed) {
            return Ok(());
        }
        for font in &self.list {
            font.write(document)?;
        }
        self.last_id = document.max_id;
        Ok(())
    }
}

impl Substitute {
    fn write(&self, document: &mut Document) -> Result<(), String> {
        const FAILED: &str = "The substitute font could not be embedded";
        let face = &self.face;
        let program = subset(face.file(), 0, &self.glyphs).map_err(|_| FAILED)?;
        let read = skrifa::FontRef::new(face.file()).map_err(|_| FAILED)?;
        let truetype = read.glyf().is_ok();
        let name: String = crate::fonts::fonts()
            .family_name(face.family)
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let style = match (face.weight >= 600.0, face.italic) {
            (true, true) => "-BoldItalic",
            (true, false) => "-Bold",
            (false, true) => "-Italic",
            (false, false) => "",
        };
        // The tag names the glyphs in the subset, so equal requests give equal files.
        let digest = {
            use sha2::{Digest, Sha256};
            Sha256::digest(&program)
        };
        let tag: String = digest[..6].iter().map(|byte| char::from(b'A' + byte % 26)).collect();
        let name = format!("{tag}+{name}{style}");

        let mut data = Dictionary::new();
        let program = if truetype {
            data.set("Length1", program.len() as i64);
            program
        } else {
            data.set("Subtype", "CIDFontType0C");
            // Only the CFF table of the subset is a font program a PDF may hold.
            let read = skrifa::FontRef::new(&program).map_err(|_| FAILED)?;
            let table = read.table_data(skrifa::Tag::new(b"CFF ")).ok_or(FAILED)?;
            table.as_bytes().to_vec()
        };
        let mut data = Stream::new(data, program);
        data.compress().map_err(|_| FAILED)?;
        let data = document.add_object(data);

        let thousandths = |value: f32| Object::Real((value * 1000.0).round().into());
        let head = read.head().map_err(|_| FAILED)?;
        let em = f32::from(head.units_per_em());
        let scaled = |value: i16| thousandths(f32::from(value) / em);
        let mut descriptor = dictionary! {
            "Type" => "FontDescriptor",
            "FontName" => name.as_str(),
            "Flags" => 4 | i64::from(face.italic) << 6,
            "FontBBox" => vec![
                scaled(head.x_min()),
                scaled(head.y_min()),
                scaled(head.x_max()),
                scaled(head.y_max()),
            ],
            "ItalicAngle" => if face.italic { -12 } else { 0 },
            "Ascent" => thousandths(face.ascent),
            "Descent" => thousandths(face.descent),
            "CapHeight" => thousandths(0.7),
            "StemV" => if face.weight >= 600.0 { 140 } else { 80 },
        };
        descriptor.set(if truetype { "FontFile2" } else { "FontFile3" }, data);
        let descriptor = document.add_object(descriptor);

        let widths: Vec<Object> = (0..self.glyphs.num_gids())
            .map(|code| {
                let width = self
                    .characters
                    .get(&code)
                    .map_or(500.0, |character| face.character_width(*character, 1000.0));
                Object::Real(width.into())
            })
            .collect();
        let mut inner = dictionary! {
            "Type" => "Font",
            "Subtype" => if truetype { "CIDFontType2" } else { "CIDFontType0" },
            "BaseFont" => name.as_str(),
            "CIDSystemInfo" => dictionary! {
                "Registry" => Object::string_literal("Adobe"),
                "Ordering" => Object::string_literal("Identity"),
                "Supplement" => 0,
            },
            "FontDescriptor" => descriptor,
            "DW" => 0,
            "W" => vec![0.into(), widths.into()],
        };
        if truetype {
            inner.set("CIDToGIDMap", "Identity");
        }
        let inner = document.add_object(inner);

        let mut map = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
             /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
             /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
             1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        );
        let characters: Vec<_> = self.characters.iter().collect();
        for chunk in characters.chunks(100) {
            map.push_str(&format!("{} beginbfchar\n", chunk.len()));
            for (code, character) in chunk {
                let mut units = [0; 2];
                let text: String = character
                    .encode_utf16(&mut units)
                    .iter()
                    .map(|unit| format!("{unit:04X}"))
                    .collect();
                map.push_str(&format!("<{code:04X}> <{text}>\n"));
            }
            map.push_str("endbfchar\n");
        }
        map.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
        let mut map = Stream::new(Dictionary::new(), map.into_bytes());
        map.compress().map_err(|_| FAILED)?;
        let map = document.add_object(map);

        document.set_object(
            self.object,
            dictionary! {
                "Type" => "Font",
                "Subtype" => "Type0",
                "BaseFont" => name.as_str(),
                "Encoding" => "Identity-H",
                "DescendantFonts" => vec![inner.into()],
                "ToUnicode" => map,
            },
        );
        Ok(())
    }
}
