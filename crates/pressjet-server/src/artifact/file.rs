//! Artifacts as files under one directory, `PRESSJET_ARTIFACT_DIR`.

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::{ArtifactStore, StoreError, StoreFuture, Stored, stored, valid_key};

/// Files under one directory, each key a relative path. A file is written under a temporary name
/// in its key's directory, flushed to disk, then renamed over the key, so a reader sees a whole
/// file or none. Temporary names hold `~`, which no key may, so they never answer a read.
pub(crate) struct FileStore {
    root: Arc<Path>,
}

impl FileStore {
    /// Opens the store at `root`, creating the directory when it is missing.
    pub(crate) fn open(root: PathBuf) -> std::io::Result<FileStore> {
        std::fs::create_dir_all(&root)?;
        // The root's own entry reaches the disk before any write is committed in it.
        for directory in root.ancestors().take(2).filter(|path| !path.as_os_str().is_empty()) {
            std::fs::File::open(directory)?.sync_all()?;
        }
        Ok(FileStore { root: root.into() })
    }

    fn path(&self, key: &str) -> Result<PathBuf, StoreError> {
        if valid_key(key) {
            Ok(self.root.join(key))
        } else {
            Err(StoreError::Refused("invalid artifact key".into()))
        }
    }
}

/// Runs blocking file work off the async threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Result<T, StoreError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| StoreError::Unavailable(error.to_string()))?
        .map_err(|error| StoreError::Unavailable(error.kind().to_string()))
}

fn write_atomically(root: &Path, path: &Path, pdf: &[u8]) -> std::io::Result<()> {
    let directory = path.parent().ok_or(ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(directory)?;
    let mut random = [0_u8; 8];
    getrandom::fill(&mut random).map_err(std::io::Error::other)?;
    let suffix: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    let name = path.file_name().ok_or(ErrorKind::InvalidInput)?.to_string_lossy();
    let temporary = directory.join(format!("{name}~{suffix}"));
    let written = (|| {
        let mut file = std::fs::File::create_new(&temporary)?;
        file.write_all(pdf)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written?;
    // The rename reaches the disk with its directory, and directories the write created with
    // theirs, up to the root, so a job committed as succeeded cannot lose its file on power loss.
    for directory in directory.ancestors() {
        std::fs::File::open(directory)?.sync_all()?;
        if directory == root {
            break;
        }
    }
    Ok(())
}

impl ArtifactStore for FileStore {
    fn put<'a>(&'a self, key: &'a str, pdf: &'a [u8]) -> StoreFuture<'a, Stored> {
        Box::pin(async move {
            let path = self.path(key)?;
            let root = self.root.clone();
            let bytes = pdf.to_vec();
            let result = stored(key, &bytes);
            blocking(move || write_atomically(&root, &path, &bytes)).await?;
            Ok(result)
        })
    }

    fn get<'a>(&'a self, key: &'a str) -> StoreFuture<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            let path = self.path(key)?;
            blocking(move || match std::fs::read(path) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error),
            })
            .await
        })
    }

    fn delete<'a>(&'a self, key: &'a str) -> StoreFuture<'a, ()> {
        Box::pin(async move {
            let path = self.path(key)?;
            blocking(move || match std::fs::remove_file(path) {
                Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            })
            .await
        })
    }

    fn download_url(&self, _key: &str, _expires_in: Duration) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use sha2::{Digest, Sha256};

    use super::*;

    /// A directory of its own under the system's temporary directory, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Scratch {
            let mut random = [0_u8; 8];
            getrandom::fill(&mut random).expect("random");
            let name: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
            let path = std::env::temp_dir().join(format!("pressjet-artifacts-{name}"));
            std::fs::create_dir_all(&path).expect("scratch directory");
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn files(root: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(directory) = pending.pop() {
            for entry in std::fs::read_dir(directory).expect("listing") {
                let path = entry.expect("entry").path();
                if path.is_dir() { pending.push(path) } else { found.push(path) }
            }
        }
        found
    }

    #[tokio::test]
    async fn put_then_get_returns_the_same_bytes_and_hash() {
        let scratch = Scratch::new();
        let store = FileStore::open(scratch.0.join("artifacts")).expect("store");
        let pdf = b"%PDF-1.7\n% the same bytes\n%%EOF\n";

        let stored = store.put("acme/2026/12/job.pdf", pdf).await.expect("put");

        assert_eq!(stored.key, "acme/2026/12/job.pdf");
        assert_eq!(stored.bytes, pdf.len() as u64);
        assert_eq!(stored.sha256, <[u8; 32]>::from(Sha256::digest(pdf)));
        assert_eq!(store.get("acme/2026/12/job.pdf").await.expect("get"), Some(pdf.to_vec()));
        assert_eq!(
            std::fs::read(scratch.0.join("artifacts/acme/2026/12/job.pdf")).expect("file"),
            pdf
        );

        // The key is written again on a retry, and deleting it twice is no error.
        store.put("acme/2026/12/job.pdf", b"%PDF-2").await.expect("overwrite");
        assert_eq!(store.get("acme/2026/12/job.pdf").await.expect("get"), Some(b"%PDF-2".to_vec()));
        store.delete("acme/2026/12/job.pdf").await.expect("delete");
        store.delete("acme/2026/12/job.pdf").await.expect("delete again");
        assert_eq!(store.get("acme/2026/12/job.pdf").await.expect("get"), None);
    }

    #[tokio::test]
    async fn get_of_a_missing_key_is_none() {
        let scratch = Scratch::new();
        let store = FileStore::open(scratch.0.clone()).expect("store");

        assert_eq!(store.get("acme/2026/12/missing.pdf").await.expect("get"), None);
    }

    #[tokio::test]
    async fn keys_cannot_escape_the_directory() {
        let scratch = Scratch::new();
        let store = FileStore::open(scratch.0.join("artifacts")).expect("store");

        for key in ["../x.pdf", "a/../../x.pdf", "/tmp/x.pdf", "a/./x.pdf", ""] {
            assert!(
                matches!(store.put(key, b"%PDF").await, Err(StoreError::Refused(_))),
                "put {key:?}"
            );
            assert!(matches!(store.get(key).await, Err(StoreError::Refused(_))), "get {key:?}");
            assert!(
                matches!(store.delete(key).await, Err(StoreError::Refused(_))),
                "delete {key:?}"
            );
        }
        assert!(!scratch.0.join("x.pdf").exists());
        assert!(files(&scratch.0).is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn put_is_atomic() {
        let scratch = Scratch::new();
        let store = Arc::new(FileStore::open(scratch.0.clone()).expect("store"));
        let key = "acme/2026/12/atomic.pdf";
        let path = scratch.0.join(key);
        // Two large versions, so a write in place would be caught part-way through.
        let versions: [Arc<Vec<u8>>; 2] =
            [Arc::new(vec![b'a'; 4 << 20]), Arc::new(vec![b'b'; 4 << 20])];
        store.put(key, &versions[0]).await.expect("first put");

        let done = Arc::new(AtomicBool::new(false));
        let reader = std::thread::spawn({
            let done = done.clone();
            let versions = versions.clone();
            move || {
                let mut reads = 0;
                while !done.load(Ordering::Relaxed) || reads == 0 {
                    let bytes = std::fs::read(&path).expect("the key always holds a whole file");
                    assert!(
                        bytes == *versions[0] || bytes == *versions[1],
                        "a reader saw {} bytes of a partial file",
                        bytes.len()
                    );
                    reads += 1;
                }
                reads
            }
        });
        for round in 0..24 {
            store.put(key, &versions[round % 2]).await.expect("put");
        }
        done.store(true, Ordering::Relaxed);
        assert!(reader.join().expect("reader") > 0);

        // Only the key's file is left: the temporary one was renamed into place.
        assert_eq!(files(&scratch.0), [scratch.0.join(key)]);
    }
}
