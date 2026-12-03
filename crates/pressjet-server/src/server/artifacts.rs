//! Short-lived files returned by MCP tools. Resource reads always check the credential
//! digest and its current permission for the operation that produced the file.
use crate::{keys::Key, pool::Failure};
use axum::body::Bytes;
use pressjet_engine::Operation;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub(super) const URI: &str = "pressjet://artifacts/";
pub(super) const DOWNLOAD: &str = "/mcp/artifacts/";
const TTL: Duration = Duration::from_secs(300);
const MAX_FILES: usize = 256;
const MAX_BYTES: usize = 64 << 20;
const MAX_FILES_PER_SCOPE: usize = 32;
const MAX_BYTES_PER_SCOPE: usize = 16 << 20;

#[derive(Clone)]
pub(super) struct File {
    pub mime: &'static str,
    pub bytes: Bytes,
    pub operation: Operation,
}
struct Entry {
    id: String,
    scope: [u8; 32],
    expires: Instant,
    file: File,
}

#[derive(Default)]
pub(super) struct Store {
    entries: VecDeque<Entry>,
    size: usize,
}

impl Store {
    fn pop(&mut self) {
        if let Some(entry) = self.entries.pop_front() {
            self.size -= entry.file.bytes.len();
        }
    }

    pub fn get(&mut self, id: &str, key: &Key) -> Result<File, Failure> {
        let now = Instant::now();
        while self.entries.front().is_some_and(|e| e.expires <= now) {
            self.pop();
        }
        self.entries
            .iter()
            .find(|e| e.id == id && e.scope == key.cache_scope && key.allows(e.file.operation))
            .map(|e| e.file.clone())
            .ok_or(Failure::new(404, "not_found"))
    }

    /// Publish the group together so every link in a multipage preview is valid at return.
    pub fn publish(
        &mut self,
        scope: [u8; 32],
        op: Operation,
        parts: Vec<Part>,
    ) -> Result<Value, Failure> {
        let size: usize = parts.iter().map(|p| p.bytes.len()).sum();
        if size > MAX_BYTES_PER_SCOPE || parts.len() > MAX_FILES_PER_SCOPE {
            return Err(Failure::new(422, "limit_exceeded"));
        }
        let count = parts.len();
        let mut entries = Vec::with_capacity(count);
        let mut links = Vec::with_capacity(count);
        let mut details = Vec::with_capacity(count);
        let expires = Instant::now() + TTL;
        for part in parts {
            let mut rand = [0u8; 16];
            getrandom::fill(&mut rand).map_err(|_| Failure::new(500, "internal_error"))?;
            let id = format!("{:032x}", u128::from_be_bytes(rand));
            let uri = format!("{URI}{id}");
            let name = if let Some(page) = part.page {
                format!("page-{}.png", page.number)
            } else {
                "document.pdf".to_owned()
            };
            let mime = if part.page.is_some() { "image/png" } else { "application/pdf" };
            let mut detail = json!({"uri":uri,"downloadPath":format!("{DOWNLOAD}{id}"),"mimeType":mime,"bytes":part.bytes.len()});
            if let Some(page) = part.page {
                detail["page"] = json!(page.number);
                detail["width"] = json!(page.width);
                detail["height"] = json!(page.height);
            }
            details.push(detail);
            links.push(json!({"type":"resource_link","name":name,"mimeType":mime,"uri":uri,"size":part.bytes.len()}));
            entries.push(Entry {
                id,
                scope,
                expires,
                file: File { mime, bytes: part.bytes, operation: op },
            });
        }
        // Make room inside the publisher's own quota first, oldest entry first, so one key
        // never displaces another key's files while it is within its own limits.
        loop {
            let (files, bytes) = self
                .entries
                .iter()
                .filter(|e| e.scope == scope)
                .fold((0, 0), |(n, b), e| (n + 1, b + e.file.bytes.len()));
            if files + count <= MAX_FILES_PER_SCOPE && bytes + size <= MAX_BYTES_PER_SCOPE {
                break;
            }
            let Some(index) = self.entries.iter().position(|e| e.scope == scope) else {
                // Nothing of this scope is left to evict; the size check above bounds the rest.
                break;
            };
            if let Some(entry) = self.entries.remove(index) {
                self.size -= entry.file.bytes.len();
            }
        }
        // Only when every scope is within quota but the shared cap is reached does the
        // oldest entry overall go.
        while self.entries.len() + count > MAX_FILES || self.size + size > MAX_BYTES {
            self.pop();
        }
        self.entries.extend(entries);
        self.size += size;
        let summary =
            if op == Operation::Preview { json!({"pages":details}) } else { details.remove(0) };
        Ok(json!({"structuredContent":summary,"content":links}))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Page {
    number: u32,
    width: u32,
    height: u32,
}
pub(super) struct Part {
    bytes: Bytes,
    page: Option<Page>,
}

pub(super) fn parts(op: Operation, mut bytes: Bytes) -> Result<(Vec<Part>, Option<u32>), Failure> {
    if op != Operation::Preview {
        return Ok((vec![Part { bytes, page: None }], None));
    }
    let invalid = || Failure::new(500, "render_failed");
    let next = |bytes: &mut Bytes| -> Result<u32, Failure> {
        if bytes.len() < 4 {
            return Err(invalid());
        }
        Ok(u32::from_le_bytes(bytes.split_to(4)[..].try_into().unwrap()))
    };
    let total = next(&mut bytes)?;
    let mut parts = Vec::new();
    while !bytes.is_empty() {
        let page =
            Page { number: next(&mut bytes)?, width: next(&mut bytes)?, height: next(&mut bytes)? };
        let length = next(&mut bytes)? as usize;
        if length > bytes.len() || parts.len() >= 8 {
            return Err(invalid());
        }
        // Each PNG has its own lifetime under eviction. Avoid retaining an entire preview
        // allocation when only its last page is still live.
        parts.push(Part {
            bytes: Bytes::copy_from_slice(&bytes.split_to(length)),
            page: Some(page),
        });
    }
    if parts.is_empty() {
        return Err(invalid());
    }
    Ok((parts, Some(total)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::KeyRing;

    #[test]
    fn evicts_old_files_and_expires_links_even_for_the_owner() {
        let key = KeyRing::single("owner", None).find("owner").unwrap();
        let mut store = Store::default();
        let mut ids = Vec::new();
        for _ in 0..=MAX_FILES_PER_SCOPE {
            let part = Part { bytes: Bytes::from_static(b"%PDF-"), page: None };
            let result = store.publish(key.cache_scope, Operation::Generate, vec![part]).unwrap();
            ids.push(
                result["structuredContent"]["uri"]
                    .as_str()
                    .unwrap()
                    .strip_prefix(URI)
                    .unwrap()
                    .to_owned(),
            );
        }
        assert!(store.get(&ids[0], &key).is_err());
        assert_eq!(store.get(&ids[1], &key).unwrap().bytes.as_ref(), b"%PDF-");
        store.entries.front_mut().unwrap().expires = Instant::now();
        assert!(store.get(&ids[1], &key).is_err());
        assert_eq!(store.size, (MAX_FILES_PER_SCOPE - 1) * 5);
    }

    fn publish_one(store: &mut Store, key: &Key, len: usize) -> String {
        let part = Part { bytes: Bytes::from(vec![b'x'; len]), page: None };
        let result = store.publish(key.cache_scope, Operation::Generate, vec![part]).unwrap();
        result["structuredContent"]["uri"].as_str().unwrap().strip_prefix(URI).unwrap().to_owned()
    }

    #[test]
    fn one_scope_cannot_evict_another() {
        let a = KeyRing::single("key-a", None).find("key-a").unwrap();
        let b = KeyRing::single("key-b", None).find("key-b").unwrap();
        let mut store = Store::default();
        let kept = publish_one(&mut store, &a, 5);
        for _ in 0..MAX_FILES {
            publish_one(&mut store, &b, 5);
        }
        assert!(store.get(&kept, &a).is_ok());
        assert_eq!(
            store.entries.iter().filter(|e| e.scope == b.cache_scope).count(),
            MAX_FILES_PER_SCOPE
        );
    }

    #[test]
    fn a_scope_over_quota_evicts_its_own_oldest() {
        let a = KeyRing::single("key-a", None).find("key-a").unwrap();
        let mut store = Store::default();
        let first = publish_one(&mut store, &a, 6 << 20);
        let second = publish_one(&mut store, &a, 6 << 20);
        let third = publish_one(&mut store, &a, 6 << 20);
        assert!(store.get(&first, &a).is_err());
        assert!(store.get(&second, &a).is_ok());
        assert!(store.get(&third, &a).is_ok());
        assert!(store.size <= MAX_BYTES_PER_SCOPE);
    }

    #[test]
    fn the_shared_cap_evicts_the_oldest_entry_overall() {
        let mut store = Store::default();
        let keys: Vec<_> = (0..9)
            .map(|i| {
                let name = format!("key-{i}");
                KeyRing::single(&name, None).find(&name).unwrap()
            })
            .collect();
        let mut first = None;
        for key in &keys[..8] {
            for _ in 0..MAX_FILES_PER_SCOPE {
                let id = publish_one(&mut store, key, 5);
                first.get_or_insert(id);
            }
        }
        assert_eq!(store.entries.len(), MAX_FILES);
        let first = first.unwrap();
        assert!(store.get(&first, &keys[0]).is_ok());
        publish_one(&mut store, &keys[8], 5);
        assert_eq!(store.entries.len(), MAX_FILES);
        assert!(store.get(&first, &keys[0]).is_err());
        assert_eq!(store.size, MAX_FILES * 5);
    }

    #[test]
    fn the_shared_byte_cap_evicts_the_oldest_entry_overall() {
        let mut store = Store::default();
        let keys: Vec<_> = (0..5)
            .map(|i| {
                let name = format!("key-{i}");
                KeyRing::single(&name, None).find(&name).unwrap()
            })
            .collect();
        let first = publish_one(&mut store, &keys[0], MAX_BYTES_PER_SCOPE);
        for key in &keys[1..4] {
            publish_one(&mut store, key, MAX_BYTES_PER_SCOPE);
        }
        assert_eq!(store.size, MAX_BYTES);
        publish_one(&mut store, &keys[4], MAX_BYTES_PER_SCOPE);
        assert!(store.get(&first, &keys[0]).is_err());
        assert_eq!(store.size, MAX_BYTES);
        assert_eq!(store.entries.len(), 4);
    }
}
