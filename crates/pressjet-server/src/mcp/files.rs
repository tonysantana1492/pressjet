//! Local inputs are regular files below the workspace. Open each component relative to the
//! pinned parent directory so a concurrent rename or symlink cannot redirect a lookup.
use std::ffi::CString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

pub(super) const FILE_BUDGET: usize = 32 * 1024 * 1024;

#[allow(unsafe_code)]
fn open_component(parent: BorrowedFd<'_>, name: &std::ffi::OsStr, flags: i32) -> io::Result<File> {
    let name = CString::new(name.as_bytes())?;
    // SAFETY: parent and the NUL-terminated name live through the call. No create flag is used.
    let fd = unsafe {
        libc::openat(parent.as_raw_fd(), name.as_ptr(), flags | libc::O_CLOEXEC | libc::O_NOFOLLOW)
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat returned a new descriptor, now owned solely by this File.
    Ok(unsafe { File::from_raw_fd(fd) })
}

pub(super) struct Workspace {
    pub root: PathBuf,
    directory: File,
}

impl Workspace {
    pub fn enter(path: &Path) -> io::Result<Self> {
        std::env::set_current_dir(path)?;
        Ok(Self { root: std::env::current_dir()?, directory: File::open(".")? })
    }

    pub fn read(&self, name: &str, remaining: &mut usize) -> Result<Vec<u8>, String> {
        let path = Path::new(name);
        let relative = path.strip_prefix(&self.root).unwrap_or(path);
        let mut components = relative.components().filter(|c| *c != Component::CurDir).peekable();
        let mut parent = self.directory.try_clone().map_err(|e| e.to_string())?;
        while let Some(component) = components.next() {
            let Component::Normal(name) = component else {
                return Err("Use a file inside the workspace".into());
            };
            if components.peek().is_some() {
                parent = open_component(parent.as_fd(), name, libc::O_DIRECTORY | libc::O_RDONLY)
                    .map_err(|e| format!("Cannot open input directory: {e}"))?;
                continue;
            }
            let file = open_component(parent.as_fd(), name, libc::O_RDONLY | libc::O_NONBLOCK)
                .map_err(|e| format!("Cannot open input file: {e}"))?;
            let meta = file.metadata().map_err(|e| e.to_string())?;
            if !meta.is_file() {
                return Err("Input must be a regular file".into());
            }
            if meta.len() > *remaining as u64 {
                return Err("Inputs exceed the 32 MiB budget".into());
            }
            let mut bytes = Vec::with_capacity(meta.len() as usize);
            file.take(*remaining as u64 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            *remaining =
                remaining.checked_sub(bytes.len()).ok_or("Inputs exceed the 32 MiB budget")?;
            return Ok(bytes);
        }
        Err("Expected an input file path".into())
    }
}

/// Owns unpublished outputs until the response is written. Tool failures and cancellations
/// discard the whole group, including a partially written preview.
#[derive(Default)]
pub(super) struct Outputs {
    names: Vec<String>,
    size: usize,
}

impl Outputs {
    pub fn write(
        &mut self,
        workspace: &Workspace,
        extension: &str,
        bytes: &[u8],
    ) -> Result<PathBuf, String> {
        if bytes.len() > FILE_BUDGET - self.size {
            return Err("Outputs exceed the 32 MiB budget".into());
        }
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| "System random source failed")?;
        let name = format!("pressjet-{:032x}.{extension}", u128::from_le_bytes(random));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&name)
            .map_err(|e| format!("Cannot create output: {e}"))?;
        self.names.push(name.clone());
        file.write_all(bytes).map_err(|e| format!("Cannot write output: {e}"))?;
        self.size += bytes.len();
        Ok(workspace.root.join(name))
    }

    pub fn keep(mut self) {
        self.names.clear();
    }
}

impl Drop for Outputs {
    fn drop(&mut self) {
        for name in &self.names {
            let _ = std::fs::remove_file(name);
        }
    }
}
