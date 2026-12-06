use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;

use axum::http::HeaderValue;
use sha2::{Digest, Sha256};

const MAX_FILES: usize = 128;
pub const MAX_FILE_BYTES: usize = 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 16 * 1024 * 1024;

pub struct Entry {
    bytes: Vec<u8>,
    pub digest: HeaderValue,
    pub text_fields: Option<Vec<String>>,
}

/// The body of a template job: the template's bytes and the request, as a JSON array.
pub fn join(template: &[u8], request: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(template.len() + request.len() + 3);
    bytes.push(b'[');
    bytes.extend(template);
    bytes.push(b',');
    bytes.extend(request);
    bytes.push(b']');
    bytes
}

impl Entry {
    /// A template from its file's bytes: UTF-8 JSON that compiles, with its digest and the text
    /// fields a simple form can fill. The reason names what is wrong.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Entry, String> {
        std::str::from_utf8(&bytes).map_err(|_| "the file is not UTF-8 text".to_owned())?;
        let template = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        let text_fields = pressjet_engine::template_text_fields(&template)?;
        let digest = HeaderValue::from_str(
            &Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
        )
        .expect("a digest is valid header text");

        Ok(Entry { bytes, digest, text_fields })
    }

    pub fn job(&self, request: &[u8]) -> axum::body::Bytes {
        join(&self.bytes, request).into()
    }

    /// The size of the template file in bytes.
    pub fn size(&self) -> usize {
        self.bytes.len()
    }

    /// The template file exactly as it was read, which `load` checked is UTF-8 text.
    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.bytes).expect("templates are checked as UTF-8 when loaded")
    }
}

pub type Registry = BTreeMap<String, Arc<Entry>>;

pub fn id_from_path(path: &str) -> Option<&str> {
    path.strip_prefix("/v1/templates/")?.strip_suffix("/render")
}

pub fn valid_id(id: &str) -> bool {
    let alphanumeric = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    id.len() <= 64
        && id.bytes().next().is_some_and(alphanumeric)
        && id.bytes().all(|byte| alphanumeric(byte) || byte == b'-')
}

pub fn load(directory: &Path) -> io::Result<Registry> {
    let mut registry = Registry::new();
    let mut remaining = MAX_TOTAL_BYTES;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".template.json")) else {
            continue;
        };
        let invalid = |reason: &str| {
            io::Error::new(io::ErrorKind::InvalidData, format!("template {id:?}: {reason}"))
        };
        if !valid_id(id) || registry.contains_key(id) {
            return Err(invalid("invalid or duplicate ID"));
        }
        if registry.len() == MAX_FILES {
            return Err(invalid("registry exceeds 128 entries"));
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(entry.path())
            .map_err(|error| invalid(&error.to_string()))?;
        if !file.metadata()?.is_file() {
            return Err(invalid("expected a regular file"));
        }
        let limit = MAX_FILE_BYTES.min(remaining);
        let mut bytes = Vec::new();
        file.take((limit + 1) as u64).read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(invalid("template registry byte limit exceeded"));
        }
        remaining -= bytes.len();
        let entry = Entry::from_bytes(bytes).map_err(|reason| invalid(&reason))?;
        registry.insert(id.to_owned(), Arc::new(entry));
    }
    Ok(registry)
}
