//! Read-only web font programs shared by one worker pool. The parent owns the
//! private directory and only passes it to its workers. Never modify a published
//! inode, even when a worker holding a mapping is recycled or a key is evicted.
use crate::spool::{self, Spool};
use pressjet_engine::{WebFontProgram, WebFontStore};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

pub const DIRECTORY: &str = "PRESSJET_INTERNAL_FONT_DIRECTORY";
const LIMIT: u64 = 8 * 1024 * 1024;
const COUNT: usize = 32;

pub fn directory(workers: usize, spooling: bool) -> Option<Spool> {
    if cfg!(target_os = "linux") && spooling && workers > 1 {
        Spool::create(Path::new("/dev/shm"), 0).ok()
    } else {
        None
    }
}
pub fn install() {
    if let Some(dir) = std::env::var_os(DIRECTORY) {
        pressjet_engine::install_web_font_store(Box::new(Programs(dir.into())));
    }
}
struct Programs(PathBuf);

impl Programs {
    fn lock(&self) -> io::Result<fs::File> {
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.0.join("lock"))?;
        lock.lock()?;
        Ok(lock)
    }
    fn publish(&self, path: &Path, bytes: &[u8]) -> io::Result<memmap2::Mmap> {
        let mut entries = Vec::new();
        let mut size = bytes.len() as u64;
        if size > LIMIT {
            return Err(io::ErrorKind::InvalidData.into());
        }
        for file in fs::read_dir(&self.0)? {
            let file = file?;
            if file.file_name().len() != 64 {
                continue;
            }
            let meta = file.metadata()?;
            size += meta.len();
            entries.push((meta.modified()?, meta.len(), file.path()));
        }
        entries.sort_unstable_by_key(|e| std::cmp::Reverse(e.0));
        while size > LIMIT || entries.len() >= COUNT {
            let (_, len, path) = entries.pop().ok_or(io::ErrorKind::InvalidData)?;
            fs::remove_file(path)?;
            size -= len;
        }
        // A killed writer can leave at most one staging file. The next writer
        // owns the same exclusive lock and can safely replace that file.
        let temp = self.0.join("staging");
        fs::write(&temp, bytes)?;
        fs::rename(temp, path)?;
        spool::map(path)
    }
}
impl WebFontStore for Programs {
    fn load(
        &self,
        key: [u8; 32],
        decode: &mut dyn FnMut() -> Result<Vec<u8>, String>,
    ) -> Result<WebFontProgram, String> {
        use std::fmt::Write;
        let Ok(_lock) = self.lock() else { return Ok(Arc::new(decode()?)) };
        let mut name = String::with_capacity(64);
        for byte in key {
            write!(name, "{byte:02x}").unwrap();
        }
        let path = self.0.join(name);
        if let Ok(program) = spool::map(&path) {
            return Ok(Arc::new(program));
        }
        let bytes = decode()?;
        match self.publish(&path, &bytes) {
            Ok(program) => Ok(Arc::new(program)),
            Err(_) => Ok(Arc::new(bytes)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn second_reader_skips_decode_and_eviction_preserves_mappings() {
        let dir = Spool::create(&std::env::temp_dir(), 0).unwrap();
        let store = || Programs(dir.directory().into());
        let old = store().load([0; 32], &mut || Ok(vec![42])).unwrap();
        let again = store().load([0; 32], &mut || panic!("decoded twice")).unwrap();
        for i in 1..=COUNT as u8 {
            store().load([i; 32], &mut || Ok(vec![i])).unwrap();
        }
        assert_eq!(fs::read_dir(dir.directory()).unwrap().count(), COUNT + 1);
        assert_eq!(old.as_ref().as_ref(), &[42]);
        assert_eq!(again.as_ref().as_ref(), &[42]);
    }
    #[test]
    fn unavailable_storage_is_a_cache_miss() {
        let dir = Spool::create(&std::env::temp_dir(), 0).unwrap();
        let store = Programs(dir.directory().join("missing"));
        assert_eq!(store.load([0; 32], &mut || Ok(vec![5])).unwrap().as_ref().as_ref(), &[5]);
    }
}
