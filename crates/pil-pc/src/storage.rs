//! Random-access byte storage, independent of disk geometry and guest state.
//! Memory copies are independent; file handles are deliberately not Clone.
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;

pub trait Storage {
    fn len(&self) -> u64;
    fn is_empty(&self) -> bool { self.len() == 0 }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()>;
    fn write_at(&mut self, offset: u64, buf: &[u8]) -> io::Result<()>;
    fn flush(&mut self) -> io::Result<()>;
}

fn check(len: u64, offset: u64, count: usize) -> io::Result<()> {
    if offset.checked_add(count as u64).is_none_or(|end| end > len) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "storage range outside image"));
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct MemoryStorage(pub Vec<u8>);
impl Storage for MemoryStorage {
    fn len(&self) -> u64 { self.0.len() as u64 }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        check(self.len(), offset, buf.len())?;
        let start = offset as usize;
        buf.copy_from_slice(&self.0[start..start + buf.len()]);
        Ok(())
    }
    fn write_at(&mut self, offset: u64, buf: &[u8]) -> io::Result<()> {
        check(self.len(), offset, buf.len())?;
        let start = offset as usize;
        self.0[start..start + buf.len()].copy_from_slice(buf);
        Ok(())
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

/// Fixed-length file storage. No whole-image allocation. The caller must
/// prevent external modifications or simultaneous writable mounts.
#[derive(Debug)]
pub struct FileStorage {
    file: Mutex<File>,
    len: u64,
    writable: bool,
}
impl FileStorage {
    pub fn open(path: &Path, writable: bool) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(writable).open(path)?;
        Self::from_file(file, writable)
    }
    pub(crate) fn from_file(file: File, writable: bool) -> io::Result<Self> {
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a regular image file"));
        }
        Ok(Self { file: Mutex::new(file), len: metadata.len(), writable })
    }
}
impl Storage for FileStorage {
    fn len(&self) -> u64 { self.len }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        check(self.len, offset, buf.len())?;
        let mut file = self.file.lock().map_err(|_| io::Error::other("storage lock poisoned"))?;
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(buf)
    }
    fn write_at(&mut self, offset: u64, buf: &[u8]) -> io::Result<()> {
        if !self.writable {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "read-only image"));
        }
        check(self.len, offset, buf.len())?;
        let file = self.file.get_mut().map_err(|_| io::Error::other("storage lock poisoned"))?;
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.writable {
            self.file.get_mut().map_err(|_| io::Error::other("storage lock poisoned"))?.sync_all()?;
        }
        Ok(())
    }
}
