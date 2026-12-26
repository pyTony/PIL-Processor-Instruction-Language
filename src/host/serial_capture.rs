//! Optional, byte-exact capture of guest COM1 output by the Rust console.
//! The device itself remains independent of host files and capture settings.
use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) struct Log {
    file: File,
    path: PathBuf,
}

impl Log {
    pub(super) fn open() -> io::Result<Self> {
        Self::open_in(&std::env::current_dir()?)
    }

    pub(super) fn open_in(dir: &Path) -> io::Result<Self> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        let path = dir.join(format!("PILdos-com1-{stamp}-{}.log", std::process::id()));
        Self::create(path)
    }

    fn create(path: PathBuf) -> io::Result<Self> {
        // Never truncate an earlier guest's diagnostic log.
        let file = OpenOptions::new().create_new(true).write(true).open(&path)?;
        Ok(Self { file, path })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        // Unbuffered File writes are visible during execution, preserve CR/LF
        // and non-UTF8 bytes, and do not require a separate exit flush.
        if bytes.is_empty() { return Ok(()); }
        self.file.write_all(bytes)
    }
}
