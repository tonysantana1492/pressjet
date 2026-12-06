use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use axum::http::HeaderValue;
use sha2::{Digest, Sha256};

const MAX_FILES: usize = 128;
const MAX_FILE_BYTES: usize = 1024 * 1024;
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
    pub fn job(&self, request: &[u8]) -> axum::body::Bytes {
        join(&self.bytes, request).into()
    }

    /// The template file exactly as it was read, which `load` checked is UTF-8 text.
    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.bytes).expect("templates are checked as UTF-8 when loaded")
    }
}

pub type Registry = BTreeMap<String, Entry>;

pub fn id_from_path(path: &str) -> Option<&str> {
    path.strip_prefix("/v1/templates/")?.strip_suffix("/render")
}

fn valid_id(id: &str) -> bool {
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
        std::str::from_utf8(&bytes).map_err(|_| invalid("the file is not UTF-8 text"))?;
        let template =
            serde_json::from_slice(&bytes).map_err(|error| invalid(&error.to_string()))?;
        let text_fields =
            pressjet_engine::template_text_fields(&template).map_err(|error| invalid(&error))?;
        remaining -= bytes.len();
        let digest = HeaderValue::from_str(
            &Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
        )
        .expect("a digest is valid header text");
        registry.insert(id.to_owned(), Entry { bytes, digest, text_fields });
    }
    Ok(registry)
}
