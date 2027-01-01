//! Complete the widget references for Form elements emitted by the tagged writer.

use std::collections::HashMap;
use std::fmt::Write;
use std::sync::OnceLock;

use lopdf::{Dictionary, Document, Encoding, Object, ObjectId, Stream, dictionary};
use skrifa::{
    FontRef, MetadataProvider,
    instance::{LocationRef, Size},
};

pub(super) const FORM_ID: &str = "pressjet-field-";
const INVALID: &str = "Could not associate PDF/UA widgets with the document structure";
const FONT: &[u8] = include_bytes!("../../../fonts/LiberationSans-Regular.ttf");
const MONO_FONT: &[u8] = include_bytes!("../../../fonts/LiberationMono-Regular.ttf");

pub(super) struct WidgetTags {
    root: ObjectId,
    forms: HashMap<u32, ObjectId>,
    next: i64,
    entries: Vec<Object>,
}

impl WidgetTags {
    pub(super) fn new(pdf: &Document) -> Result<Self, String> {
        let root = pdf
            .catalog()
            .and_then(|catalog| catalog.get(b"StructTreeRoot"))
            .and_then(Object::as_reference)
            .map_err(|_| INVALID)?;
        let tree = pdf.get_dictionary(root).map_err(|_| INVALID)?;
        let mut forms = HashMap::new();
        for (&id, structure) in &pdf.objects {
            let Ok(tag) = structure.as_dict() else { continue };
            if !tag.get(b"S").and_then(Object::as_name).is_ok_and(|role| role == b"Form") {
                continue;
            }
            let node = tag
                .get(b"ID")
                .and_then(Object::as_str)
                .ok()
                .and_then(|value| std::str::from_utf8(value).ok())
                .and_then(|value| value.strip_prefix('U')?.strip_prefix(FORM_ID)?.parse().ok())
                .ok_or(INVALID)?;
            if forms.insert(node, id).is_some() {
                return Err(INVALID.into());
            }
        }

        // Krilla writes a direct, flat number tree. Preserve every existing MCID and link.
        let entries = match tree.get(b"ParentTree") {
            Ok(value) => value
                .as_dict()
                .and_then(|tree| tree.get(b"Nums"))
                .and_then(Object::as_array)
                .map_err(|_| INVALID)?
                .clone(),
            Err(_) => Vec::new(),
        };
        let next = tree.get(b"ParentTreeNextKey").and_then(Object::as_i64).unwrap_or(0);
        if entries.len() % 2 != 0 || (next as usize).checked_mul(2) != Some(entries.len()) {
            return Err(INVALID.into());
        }
        Ok(Self { root, forms, next, entries })
    }

    pub(super) fn attach(
        &mut self,
        pdf: &mut Document,
        node: u32,
        page: ObjectId,
        widget: ObjectId,
        label: &str,
    ) -> Result<(), String> {
        let tag = self.forms.remove(&node).ok_or(INVALID)?;
        let element = pdf.get_dictionary_mut(tag).map_err(|_| INVALID)?;
        element.set("Pg", page);
        // Readers can use the structure label directly on the widget they expose to AT.
        element.set("Alt", lopdf::text_string(label));
        element.set("K", dictionary! { "Type" => "OBJR", "Obj" => widget, "Pg" => page });
        pdf.get_dictionary_mut(widget).map_err(|_| INVALID)?.set("StructParent", self.next);
        self.entries.extend([self.next.into(), tag.into()]);
        self.next += 1;
        Ok(())
    }

    pub(super) fn finish(self, pdf: &mut Document) -> Result<(), String> {
        if !self.forms.is_empty() {
            return Err(INVALID.into());
        }
        let tree = pdf.get_dictionary_mut(self.root).map_err(|_| INVALID)?;
        tree.set("ParentTree", dictionary! { "Nums" => self.entries });
        tree.set("ParentTreeNextKey", self.next);
        Ok(())
    }
}

struct EmbeddedFont {
    program: Stream,
    widths: Vec<Object>,
    descriptor: Dictionary,
    unicode: Stream,
}

static FORM_FONT: OnceLock<Result<EmbeddedFont, &'static str>> = OnceLock::new();
static PRINT_SERIF: OnceLock<Result<EmbeddedFont, &'static str>> = OnceLock::new();
static PRINT_MONO: OnceLock<Result<EmbeddedFont, &'static str>> = OnceLock::new();
static MONO_FORM_FONT: OnceLock<Result<EmbeddedFont, &'static str>> = OnceLock::new();

static BOLD_FORM_FONT: OnceLock<Result<EmbeddedFont, &'static str>> = OnceLock::new();

/// Embed one WinAnsi face for the whole form, including future edits.
pub(super) fn embed_font(pdf: &mut Document, face: super::FieldFont) -> Result<ObjectId, String> {
    let (cell, bytes, base) = match face {
        super::FieldFont::Bold => (
            &BOLD_FORM_FONT,
            include_bytes!("../../../fonts/LiberationSans-Bold.ttf").as_slice(),
            "LiberationSans-Bold",
        ),
        super::FieldFont::PrintSerif => {
            (&PRINT_SERIF, crate::fonts::print_serif_bytes(), "LiberationSerif")
        }
        super::FieldFont::PrintMono => {
            (&PRINT_MONO, crate::fonts::print_mono_bytes(), "DejaVuSansMono")
        }
        super::FieldFont::Courier => (&MONO_FORM_FONT, MONO_FONT, "LiberationMono"),
        super::FieldFont::Helvetica => (&FORM_FONT, FONT, "LiberationSans"),
    };
    let data =
        cell.get_or_init(|| EmbeddedFont::new(bytes, base)).as_ref().map_err(|error| *error)?;
    let font_file = pdf.add_object(data.program.clone());
    let unicode = pdf.add_object(data.unicode.clone());
    let mut descriptor = data.descriptor.clone();
    descriptor.set("FontFile2", font_file);
    let descriptor = pdf.add_object(descriptor);
    Ok(pdf.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "TrueType", "BaseFont" => base,
        "Encoding" => "WinAnsiEncoding", "FirstChar" => 32, "LastChar" => 255,
        "Widths" => data.widths.clone(), "FontDescriptor" => descriptor, "ToUnicode" => unicode,
    }))
}

impl EmbeddedFont {
    fn new(bytes: &'static [u8], base: &'static str) -> Result<Self, &'static str> {
        const FONT_ERROR: &str = "Unable to prepare the embedded form font";
        let font = FontRef::new(bytes).map_err(|_| FONT_ERROR)?;
        let size = Size::new(1000.0);
        let location = LocationRef::default();
        let glyphs = font.glyph_metrics(size, location);
        let map = font.charmap();
        let metrics = font.metrics(size, location);
        let bounds = metrics.bounds.ok_or(FONT_ERROR)?;
        let mut widths = Vec::new();
        let mut mappings = Vec::new();
        for byte in 32u8..=255 {
            let character = Encoding::SimpleEncoding(b"WinAnsiEncoding")
                .bytes_to_string(&[byte])
                .ok()
                .and_then(|value| value.chars().next())
                .filter(|value| !value.is_control());
            let glyph = character.and_then(|character| map.map(character));
            if let (Some(character), Some(_)) = (character, glyph) {
                mappings.push((byte, u32::from(character)));
            }
            widths.push(glyph.and_then(|id| glyphs.advance_width(id)).unwrap_or_default().into());
        }

        let mut unicode = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n             /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n             /CMapName /PressjetFormUnicode def\n/CMapType 2 def\n             1 begincodespacerange\n<00> <FF>\nendcodespacerange\n",
        );
        for group in mappings.chunks(100) {
            writeln!(unicode, "{} beginbfchar", group.len()).map_err(|_| FONT_ERROR)?;
            for (byte, character) in group {
                writeln!(unicode, "<{byte:02X}> <{character:04X}>").map_err(|_| FONT_ERROR)?;
            }
            unicode.push_str("endbfchar\n");
        }
        unicode.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");

        let mut program =
            Stream::new(dictionary! { "Length1" => bytes.len() as i64 }, bytes.to_vec());
        program.compress().map_err(|_| FONT_ERROR)?;
        let descriptor = dictionary! {
            "Type" => "FontDescriptor", "FontName" => base, "Flags" => if base.ends_with("Mono") { 33 } else { 32 },
            "FontBBox" => vec![bounds.x_min.into(), bounds.y_min.into(), bounds.x_max.into(), bounds.y_max.into()],
            "Ascent" => metrics.ascent, "Descent" => metrics.descent,
            "CapHeight" => metrics.cap_height.unwrap_or(metrics.ascent), "ItalicAngle" => metrics.italic_angle,
            "StemV" => 80,
        };
        let unicode = Stream::new(Dictionary::new(), unicode.into_bytes());
        Ok(Self { program, widths, descriptor, unicode })
    }
}
