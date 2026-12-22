//! Large request bodies written to a file as they arrive instead of held in memory.
//!
//! A `/v1/generate` body of at least `PRESSJET_SPOOL_BYTES` is written to a file in a private
//! directory while it is received, and the digests the server needs (the pinned ticket's, the
//! idempotency hash and the result cache key) are computed on the way. The worker maps the file
//! and parses it; the HTTP process holds a 64 KiB buffer instead of the whole request. The file is
//! removed when the last handle to it is dropped, once the job is over.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use http_body_util::BodyExt;
use sha2::{Digest, Sha256};

use crate::pool::Failure;

/// Where spooled bodies are written, and from what size.
pub struct Spool {
    directory: PathBuf,
    pub threshold: usize,
    next: AtomicU64,
}

/// A request body written to a file. The file is removed when this is dropped.
pub struct Spooled {
    path: PathBuf,
    pub length: usize,
    /// SHA-256 of the body.
    pub sha256: [u8; 32],
    /// SHA-256 of the request path, a zero byte and the body: the idempotency hash.
    pub idempotency: [u8; 32],
}

impl Spool {
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    /// Makes a directory only this process may read, under `base`. Bodies of `threshold` bytes
    /// or more are spooled there.
    pub fn create(base: &Path, threshold: usize) -> io::Result<Spool> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let directory = base.join(format!("pressjet-spool-{}-{stamp:x}", std::process::id()));

        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&directory)?;

        Ok(Spool { directory, threshold, next: AtomicU64::new(0) })
    }

    /// Writes `body` to a new file, at most `limit` bytes, hashing it on the way. `path` is the
    /// request path, which the idempotency hash covers.
    pub async fn receive(
        &self,
        body: &mut Body,
        limit: usize,
        path: &str,
    ) -> Result<Spooled, Failure> {
        let unavailable = || Failure::new(503, "server_busy");
        let name = format!("{:016x}", self.next.fetch_add(1, Ordering::Relaxed));
        let file_path = self.directory.join(name);
        let file = open_new(&file_path).map_err(|_| unavailable())?;
        let mut spooled =
            Spooled { path: file_path, length: 0, sha256: [0; 32], idempotency: [0; 32] };
        let mut writer = io::BufWriter::with_capacity(64 * 1024, file);
        let mut body_hash = Sha256::new();
        let mut idempotency = Sha256::new().chain_update(path).chain_update([0]);

        while let Some(frame) = body.frame().await {
            let frame = frame.map_err(|_| Failure::new(400, "invalid_request"))?;
            let Ok(data) = frame.into_data() else { continue };

            spooled.length += data.len();
            if spooled.length > limit {
                return Err(Failure::new(413, "payload_too_large"));
            }
            body_hash.update(&data);
            idempotency.update(&data);
            // Page-cache writes: short enough to run on the request's task.
            writer.write_all(&data).map_err(|_| unavailable())?;
        }

        writer.flush().map_err(|_| unavailable())?;
        spooled.sha256 = body_hash.finalize().into();
        spooled.idempotency = idempotency.finalize().into();

        Ok(spooled)
    }
}

impl Spool {
    /// Reads `length` bytes from `source` into a new file and answers them mapped: the bytes are
    /// file pages, not this process's memory, for as long as the answer is kept. The file has no
    /// name once mapped.
    pub async fn read_mapped(
        &self,
        source: &mut (impl tokio::io::AsyncRead + Unpin),
        length: usize,
    ) -> io::Result<axum::body::Bytes> {
        use tokio::io::AsyncReadExt;

        let name = format!("r{:016x}", self.next.fetch_add(1, Ordering::Relaxed));
        let file_path = self.directory.join(name);
        let file = open_new(&file_path)?;
        let removed = Removed(&file_path);
        let mut writer = io::BufWriter::with_capacity(64 * 1024, file);
        let mut buffer = vec![0u8; 64 * 1024];
        let mut left = length;

        while left > 0 {
            let size = left.min(buffer.len());
            let read = source.read(&mut buffer[..size]).await?;
            if read == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            writer.write_all(&buffer[..read])?;
            left -= read;
        }

        writer.flush()?;
        let map = map(&file_path)?;
        drop(removed);

        Ok(axum::body::Bytes::from_owner(map))
    }
}

/// Removes a file when dropped.
struct Removed<'a>(&'a Path);

impl Drop for Removed<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0);
    }
}

impl Drop for Spool {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

impl Spooled {
    /// The file's path, which the worker opens.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The body, mapped read-only.
    pub fn map(&self) -> io::Result<memmap2::Mmap> {
        map(&self.path)
    }
}

impl Drop for Spooled {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Maps a spooled body read-only.
#[allow(unsafe_code)]
pub fn map(path: &Path) -> io::Result<memmap2::Mmap> {
    let file = File::open(path)?;
    // SAFETY: the file is private to this process and its workers, and nothing writes to it once
    // it has been received; the mapping is read-only.
    unsafe { memmap2::Mmap::map(&file) }
}

fn open_new(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}
