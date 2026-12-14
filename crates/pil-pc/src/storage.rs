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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_bounds_and_independent_clone() {
        let mut a = MemoryStorage(vec![0; 512]);
        let b = a.clone();
        a.write_at(511, &[42]).unwrap();
        let mut out = [0];
        a.read_at(511, &mut out).unwrap();
        assert_eq!(out, [42]);
        b.read_at(511, &mut out).unwrap();
        assert_eq!(out, [0]);
        assert!(a.read_at(u64::MAX, &mut out).is_err());
        assert!(a.write_at(512, &[1]).is_err());
        assert!(a.read_at(512, &mut []).is_ok());
    }
    #[test]
    fn large_file_random_access_and_persistence() {
        let path = std::env::temp_dir().join(format!("pil-storage-{}-{:?}.img", std::process::id(), std::thread::current().id()));
        let file = OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); }
        }
        let _cleanup = Cleanup(path.clone());
        let size = 504 * 1024 * 1024;
        file.set_len(size).unwrap();
        drop(file);
        let mut disk = FileStorage::open(&path, true).unwrap();
        assert_eq!(disk.len(), size);
        disk.write_at(size - 512, &[42; 512]).unwrap();
        assert!(disk.write_at(size - 1, &[1, 2]).is_err());
        disk.flush().unwrap();
        drop(disk);
        let mut disk = FileStorage::open(&path, false).unwrap();
        let mut out = [0; 512];
        disk.read_at(size - 512, &mut out).unwrap();
        assert_eq!(out, [42; 512]);
        disk.read_at(0, &mut out).unwrap();
        assert_eq!(out, [0; 512]);
        assert_eq!(disk.write_at(0, &[1]).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert!(disk.read_at(u64::MAX, &mut out).is_err());
    }
}
