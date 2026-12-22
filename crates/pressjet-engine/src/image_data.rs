//! An image's file: bytes in memory, or base64 text that stays where it arrived.
//!
//! A request parsed in place (see [`crate::parse_request_in_place`]) leaves each large image as a
//! range of the request's text. Reading the image's header decodes only its first bytes; writing
//! a JPEG into the PDF decodes it in chunks straight into the output. Only an image that has to be
//! decoded (a PNG, a CMYK JPEG, an archival document's images) is decoded whole, as before.

use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::io::{self, Write};
use std::ops::Range;
use std::sync::Arc;

use base64::Engine;

use crate::images::LENIENT;

/// Text the request was read from, shared by every image that stays in it.
pub type SharedText = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// An image's file.
#[derive(Clone)]
pub enum ImageData {
    Bytes(Arc<Vec<u8>>),
    Base64(Arc<Base64Text>),
}

impl From<Arc<Vec<u8>>> for ImageData {
    fn from(bytes: Arc<Vec<u8>>) -> Self {
        ImageData::Bytes(bytes)
    }
}

impl From<Vec<u8>> for ImageData {
    fn from(bytes: Vec<u8>) -> Self {
        ImageData::Bytes(Arc::new(bytes))
    }
}

/// Base64 text (the standard alphabet, padded) at `range` of a shared request text.
pub struct Base64Text {
    text: SharedText,
    range: Range<usize>,
    decoded: usize,
}

/// Text decoded at a time: a multiple of four characters.
const CHUNK_TEXT: usize = 64 * 1024;

impl Base64Text {
    /// The base64 at `range` of `text`, when it has the strict shape `decode_base64` accepts:
    /// the standard alphabet, at most two padding characters at the end, a multiple of four
    /// characters and at least one decoded byte.
    pub fn new(text: SharedText, range: Range<usize>) -> Option<Base64Text> {
        let bytes = text.as_ref().as_ref().get(range.clone())?;
        let data = bytes.strip_suffix(b"==").or_else(|| bytes.strip_suffix(b"=")).unwrap_or(bytes);
        let padding = bytes.len() - data.len();
        let well_formed = !data.is_empty()
            && bytes.len().is_multiple_of(4)
            && data
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'+' || *byte == b'/');

        if !well_formed {
            return None;
        }

        let decoded = bytes.len() / 4 * 3 - padding;
        Some(Base64Text { text, range, decoded })
    }

    fn text(&self) -> &[u8] {
        &self.text.as_ref().as_ref()[self.range.clone()]
    }

    /// Decodes `text` (whole groups of four characters) onto `output`.
    fn decode_onto(text: &[u8], output: &mut Vec<u8>) -> io::Result<()> {
        LENIENT
            .decode_vec(text, output)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Invalid binary content"))
    }
}

impl ImageData {
    /// The decoded length in bytes.
    pub fn len(&self) -> usize {
        match self {
            ImageData::Bytes(bytes) => bytes.len(),
            ImageData::Base64(text) => text.decoded,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// At most the first `length` decoded bytes: enough to read a header.
    pub fn prefix(&self, length: usize) -> Cow<'_, [u8]> {
        match self {
            ImageData::Bytes(bytes) => Cow::Borrowed(&bytes[..length.min(bytes.len())]),
            ImageData::Base64(text) => {
                let characters = length.div_ceil(3) * 4;
                let mut prefix = Vec::with_capacity(length + 3);
                let slice = &text.text()[..characters.min(text.range.len())];
                // Invalid text was refused when the range was taken.
                let _ = Base64Text::decode_onto(slice, &mut prefix);
                prefix.truncate(length);
                Cow::Owned(prefix)
            }
        }
    }

    /// The whole file in memory, decoded if it is text.
    pub fn bytes(&self) -> Result<Arc<Vec<u8>>, String> {
        match self {
            ImageData::Bytes(bytes) => Ok(bytes.clone()),
            ImageData::Base64(text) => {
                let mut bytes = Vec::with_capacity(text.decoded);
                Base64Text::decode_onto(text.text(), &mut bytes)
                    .map_err(|_| "Invalid binary content".to_string())?;
                Ok(Arc::new(bytes))
            }
        }
    }

    /// Writes the decoded file to `output`, a chunk at a time.
    pub fn write_to(&self, output: &mut impl Write) -> io::Result<()> {
        match self {
            ImageData::Bytes(bytes) => output.write_all(bytes),
            ImageData::Base64(text) => {
                let mut buffer = Vec::with_capacity(CHUNK_TEXT / 4 * 3);
                for chunk in text.text().chunks(CHUNK_TEXT) {
                    buffer.clear();
                    Base64Text::decode_onto(chunk, &mut buffer)?;
                    output.write_all(&buffer)?;
                }
                Ok(())
            }
        }
    }

    /// Digest the decoded file without retaining a full base64 decode.
    pub(crate) fn digest(&self) -> Result<[u8; 32], String> {
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        match self {
            ImageData::Bytes(bytes) => digest.update(bytes.as_slice()),
            ImageData::Base64(text) => {
                let mut buffer = Vec::with_capacity(CHUNK_TEXT / 4 * 3);
                for chunk in text.text().chunks(CHUNK_TEXT) {
                    buffer.clear();
                    Base64Text::decode_onto(chunk, &mut buffer)
                        .map_err(|_| "Invalid binary content".to_owned())?;
                    digest.update(&buffer);
                }
            }
        }
        Ok(digest.finalize().into())
    }

    /// Hashes what identifies the file without decoding it: its bytes, or its text.
    pub(crate) fn hash_identity(&self, state: &mut impl Hasher) {
        match self {
            ImageData::Bytes(bytes) => {
                0u8.hash(state);
                bytes.as_slice().hash(state);
            }
            ImageData::Base64(text) => {
                1u8.hash(state);
                text.text().hash(state);
            }
        }
    }

    /// Whether two files are the same one by what identifies them (see [`Self::hash_identity`]).
    pub(crate) fn same_identity(&self, other: &ImageData) -> bool {
        match (self, other) {
            (ImageData::Bytes(a), ImageData::Bytes(b)) => a.as_slice() == b.as_slice(),
            (ImageData::Base64(a), ImageData::Base64(b)) => a.text() == b.text(),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;

    use super::{Base64Text, ImageData, SharedText};

    fn text_image(bytes: &[u8], before: &str, after: &str) -> ImageData {
        let encoded = STANDARD.encode(bytes);
        let text = format!("{before}{encoded}{after}");
        let range = before.len()..before.len() + encoded.len();
        let shared: SharedText = Arc::new(text.into_bytes());
        ImageData::Base64(Arc::new(Base64Text::new(shared, range).expect("valid base64")))
    }

    #[test]
    fn base64_text_reads_like_the_bytes_it_encodes() {
        for length in [1, 2, 3, 4, 5, 1000, 64 * 1024 / 4 * 3 + 7, 200_000] {
            let bytes: Vec<u8> = (0..length).map(|index| (index * 31 % 251) as u8).collect();
            let image = text_image(&bytes, "{\"src\":\"", "\"}");

            assert_eq!(image.len(), bytes.len());
            assert_eq!(image.bytes().unwrap().as_slice(), bytes.as_slice());
            assert_eq!(&*image.prefix(10), &bytes[..10.min(length)]);

            let mut written = Vec::new();
            image.write_to(&mut written).unwrap();
            assert_eq!(written, bytes);
        }
    }

    #[test]
    fn malformed_text_is_not_taken() {
        let shared: SharedText = Arc::new(b"abc=d===".to_vec());
        assert!(Base64Text::new(shared.clone(), 0..8).is_none());
        assert!(Base64Text::new(shared.clone(), 0..3).is_none());
        assert!(Base64Text::new(shared, 0..9).is_none());
    }
}
