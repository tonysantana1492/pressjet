//! Parsing a large request where it lies, without copying its images.
//!
//! [`parse_request_in_place`] builds the request's JSON tree from a shared text (a mapped file,
//! for the server). An image `src` of base64 stays in the text: the tree names it, and the
//! [`ImageAssets`] it returns read it from there (see [`ImageData::Base64`]). Every other value is
//! copied into the tree as `serde_json` would copy it.

use std::cell::RefCell;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

use crate::image_data::{Base64Text, SharedText};
use crate::images::{ImageAssets, ImageData};

/// Strings at least this long are left in the text while the tree is built.
const LEFT_IN_PLACE: usize = 4 * 1024;
/// What a string left in place reads as until it is resolved: a prefix no request writes.
const MARK: &str = "\u{0}pressjet-in-place:";

/// Parses the JSON request in `text`, leaving each base64 image `src` in it. `None` when the text
/// is not JSON, as `serde_json::from_slice` would refuse it. A document with verification codes
/// is read whole: its codes cover the source as it was written.
pub fn parse_request_in_place(text: SharedText) -> Option<(Value, ImageAssets)> {
    let bytes: &[u8] = text.as_ref().as_ref();
    let places = RefCell::new(Vec::new());
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let mut request =
        Builder { base: bytes, places: &places }.deserialize(&mut deserializer).ok()?;
    deserializer.end().ok()?;

    let places = places.into_inner();
    let mut assets = ImageAssets::new();
    let verified = request
        .pointer("/layout/properties/verification")
        .is_some_and(|verification| !verification.is_null());

    if !verified && let Some(layout) = request.get_mut("layout") {
        take_images(layout, &places, &text, &mut assets);
    }
    restore(&mut request, &places, bytes, &assets);

    Some((request, assets))
}

/// The index of a string left in place, from the text that stands for it.
fn place(value: &str) -> Option<usize> {
    value.strip_prefix(MARK)?.parse().ok()
}

/// Gives every image node whose `src` was left in place an asset that reads it from the text.
fn take_images(root: &Value, places: &[Range<usize>], text: &SharedText, assets: &mut ImageAssets) {
    let mut pending = vec![root];

    while let Some(value) = pending.pop() {
        match value {
            Value::Object(fields) => {
                if fields.get("type").and_then(Value::as_str) == Some("image")
                    && let Some(mark) = fields.pointer_str("properties", "src")
                    && let Some(index) = place(mark)
                    && let Some(range) = places.get(index)
                    && let Some(image) = base64_image(text, range.clone())
                {
                    assets.insert(mark.to_owned(), ImageData::Base64(Arc::new(image)));
                }
                pending.extend(fields.values());
            }
            Value::Array(items) => pending.extend(items),
            _ => {}
        }
    }
}

/// The base64 at `range`, inside a `data:<type>;base64,` URL or not, as `decode_base64` reads it.
fn base64_image(text: &SharedText, range: Range<usize>) -> Option<Base64Text> {
    let bytes = text.as_ref().as_ref().get(range.clone())?;
    let start = match bytes.strip_prefix(b"data:") {
        Some(rest) => match rest.iter().position(|byte| *byte == b',') {
            Some(comma) if rest[..comma].ends_with(b";base64") && comma <= 128 => 5 + comma + 1,
            _ => 0,
        },
        None => 0,
    };
    Base64Text::new(text.clone(), range.start + start..range.end)
}

/// Puts back the text of every string left in place that is not an image's asset.
fn restore(value: &mut Value, places: &[Range<usize>], text: &[u8], assets: &ImageAssets) {
    match value {
        Value::String(string) => {
            if let Some(index) = place(string)
                && !assets.contains_key(string.as_str())
                && let Some(original) = places.get(index).and_then(|range| text.get(range.clone()))
            {
                // The range was a borrowed `&str` of the text.
                *string = String::from_utf8_lossy(original).into_owned();
            }
        }
        Value::Array(items) => {
            for item in items {
                restore(item, places, text, assets);
            }
        }
        Value::Object(fields) => {
            for field in fields.values_mut() {
                restore(field, places, text, assets);
            }
        }
        _ => {}
    }
}

trait PointerStr {
    fn pointer_str(&self, object: &str, key: &str) -> Option<&str>;
}

impl PointerStr for Map<String, Value> {
    fn pointer_str(&self, object: &str, key: &str) -> Option<&str> {
        self.get(object)?.get(key)?.as_str()
    }
}

/// Builds a `serde_json::Value` as `serde_json` does, leaving long strings it can borrow from the
/// text in place.
#[derive(Clone, Copy)]
struct Builder<'a> {
    base: &'a [u8],
    places: &'a RefCell<Vec<Range<usize>>>,
}

impl<'de> DeserializeSeed<'de> for Builder<'_> {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Builder<'_> {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any valid JSON value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(Value::Number(value.into()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(Value::Number(value.into()))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Value, E> {
        Ok(Number::from_f64(value).map_or(Value::Null, Value::Number))
    }

    fn visit_borrowed_str<E>(self, value: &'de str) -> Result<Value, E> {
        let start = (value.as_ptr() as usize).wrapping_sub(self.base.as_ptr() as usize);

        if value.len() >= LEFT_IN_PLACE && start <= self.base.len() - value.len() {
            let mut places = self.places.borrow_mut();
            places.push(start..start + value.len());
            return Ok(Value::String(format!("{MARK}{}", places.len() - 1)));
        }
        Ok(Value::String(value.to_owned()))
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_owned()))
    }

    fn visit_string<E>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }

    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Value, A::Error> {
        let mut items = Vec::with_capacity(sequence.size_hint().unwrap_or(0));
        while let Some(item) = sequence.next_element_seed(self)? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut fields = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            let value = map.next_value_seed(self)?;
            fields.insert(key, value);
        }
        Ok(Value::Object(fields))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde_json::{Value, json};

    use super::parse_request_in_place;
    use crate::images::ImageData;

    fn parse(request: &Value) -> (Value, crate::ImageAssets) {
        let text = serde_json::to_vec(request).unwrap();
        parse_request_in_place(Arc::new(text)).expect("JSON")
    }

    fn image(src: &str) -> Value {
        json!({"type": "image", "properties": {"src": src}, "children": []})
    }

    #[test]
    fn image_sources_stay_in_the_text_and_everything_else_reads_as_before() {
        let photo: Vec<u8> = (0..9000u32).map(|index| (index % 251) as u8).collect();
        let encoded = STANDARD.encode(&photo);
        let long_text = "x".repeat(5000);
        let request = json!({"version": 1, "layout": {"type": "document", "properties": {}, "children": [
            {"type": "page", "properties": {}, "children": [
                image(&encoded),
                image(&format!("data:image/png;base64,{encoded}")),
                image("aGk="),
                {"type": "text", "properties": {}, "children": [long_text.clone()]},
                {"type": "text", "properties": {"n": 1.5, "m": -3, "t": true}, "children": []}
            ]}
        ]}});

        let (parsed, assets) = parse(&request);
        let children = &parsed["layout"]["children"][0]["children"];

        assert_eq!(assets.len(), 2);
        for index in [0, 1] {
            let src = children[index]["properties"]["src"].as_str().unwrap();
            let ImageData::Base64(_) = &assets[src] else { panic!("text image") };
            assert_eq!(assets[src].bytes().unwrap().as_slice(), photo.as_slice());
        }
        // Short sources and long text are read as serde_json reads them.
        assert_eq!(children[2], request["layout"]["children"][0]["children"][2]);
        assert_eq!(children[3], request["layout"]["children"][0]["children"][3]);
        assert_eq!(children[4], request["layout"]["children"][0]["children"][4]);
    }

    #[test]
    fn verified_documents_and_escaped_or_invalid_text_are_read_whole() {
        let encoded = STANDARD.encode(vec![7u8; 6000]);
        let request = json!({"version": 1, "layout": {"type": "document",
            "properties": {"verification": {"id": "A-1"}},
            "children": [{"type": "page", "properties": {}, "children": [image(&encoded)]}]}});
        let (parsed, assets) = parse(&request);
        assert!(assets.is_empty());
        assert_eq!(parsed, request);

        let broken = format!("{}*", &encoded[..encoded.len() - 1]);
        let request = json!({"layout": {"children": [image(&broken)]}});
        let (parsed, assets) = parse(&request);
        assert!(assets.is_empty());
        assert_eq!(parsed, request);

        // An escaped string cannot be borrowed: it is copied, as before.
        let escaped = format!(
            "{{\"layout\":{{\"type\":\"image\",\"properties\":{{\"src\":\"{}\\/\"}}}}}}",
            "A".repeat(5000)
        );
        let (parsed, assets) =
            parse_request_in_place(Arc::new(escaped.clone().into_bytes())).unwrap();
        assert!(assets.is_empty());
        assert_eq!(parsed, serde_json::from_str::<Value>(&escaped).unwrap());

        assert!(parse_request_in_place(Arc::new(b"{\"a\": 1} x".to_vec())).is_none());
    }
}
