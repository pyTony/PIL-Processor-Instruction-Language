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
    overlay: Option<std::collections::BTreeMap<u64, Box<[u8; 512]>>>,
}
impl FileStorage {
    pub fn open(path: &Path, writable: bool) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(writable).open(path)?;
        Self::from_file(file, writable)
    }
    /// Lock between participating fixed-disk mounts. Each COW open gets
    /// its own sector map and a read-only handle to the same base.
    pub(crate) fn fixed(path: &Path, cow: bool) -> io::Result<Self> {
        let mut disk = Self::open(path, !cow)?;
        let file = disk.file.get_mut().map_err(|_| io::Error::other("disk lock poisoned"))?;
        if cow {
            file.try_lock_shared().map_err(io::Error::from)?;
            disk.overlay = Some(Default::default());
        } else {
            file.try_lock().map_err(io::Error::from)?;
        }
        Ok(disk)
    }
    pub fn from_file(file: File, writable: bool) -> io::Result<Self> {
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a regular image file"));
        }
        Ok(Self { file: Mutex::new(file), len: metadata.len(), writable, overlay: None })
    }
    /// Fast sampled FNV-1a 64-bit fingerprint over the backing file bytes
    /// (ignoring any in-memory COW overlay).
    pub fn base_fingerprint(&self) -> io::Result<u64> {
        let mut file = self.file.lock().map_err(|_| io::Error::other("storage lock poisoned"))?;
        let mut hash = fnv_init(self.len);
        let mut buf = vec![0u8; 64 * 1024];
        for (offset, size) in sample_ranges(self.len) {
            let chunk = &mut buf[..size];
            file.seek(SeekFrom::Start(offset))?;
            file.read_exact(chunk)?;
            hash = fnv_update(hash, chunk);
        }
        Ok(hash)
    }
    pub fn overlay_entries(&self) -> Option<Vec<(u64, [u8; 512])>> {
        self.overlay.as_ref().map(|map| map.iter().map(|(&s, b)| (s, **b)).collect())
    }
    pub(crate) fn overlay_mut(&mut self) -> Option<&mut std::collections::BTreeMap<u64, Box<[u8; 512]>>> {
        self.overlay.as_mut()
    }
}
/// Same sampled FNV-1a 64-bit fingerprint over an in-memory disk slice.
pub fn memory_fingerprint(data: &[u8]) -> u64 {
    let mut hash = fnv_init(data.len() as u64);
    for (offset, size) in sample_ranges(data.len() as u64) {
        let start = offset as usize;
        hash = fnv_update(hash, &data[start..start + size]);
    }
    hash
}
fn fnv_init(len: u64) -> u64 {
    fnv_update(0xcbf2_9ce4_8422_2325, &len.to_le_bytes())
}
fn fnv_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
/// First 64 KiB, last 64 KiB, and 64 evenly-spaced 4 KiB blocks.
fn sample_ranges(len: u64) -> Vec<(u64, usize)> {
    const EDGE: u64 = 64 * 1024;
    const BLOCK: u64 = 4096;
    const SAMPLES: u64 = 64;
    if len == 0 {
        return Vec::new();
    }
    if len <= EDGE * 2 {
        let mut ranges = Vec::new();
        let first = len.min(EDGE) as usize;
        ranges.push((0, first));
        if len > EDGE {
            ranges.push((EDGE, (len - EDGE) as usize));
        }
        return ranges;
    }
    let mut ranges = Vec::with_capacity(2 + SAMPLES as usize);
    ranges.push((0, EDGE as usize));
    let span = len - EDGE * 2;
    if span > BLOCK {
        let step = (span - BLOCK) / SAMPLES.max(1);
        for i in 0..SAMPLES {
            ranges.push((EDGE + i * step, BLOCK as usize));
        }
    } else {
        ranges.push((EDGE, span as usize));
    }
    ranges.push((len - EDGE, EDGE as usize));
    ranges
}
impl Storage for FileStorage {
    fn len(&self) -> u64 { self.len }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        check(self.len, offset, buf.len())?;
        if self.overlay.is_some() && (offset % 512 != 0 || buf.len() % 512 != 0) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "unaligned overlay read"));
        }
        let mut file = self.file.lock().map_err(|_| io::Error::other("storage lock poisoned"))?;
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(buf)?;
        if let Some(map) = &self.overlay {
            for (&sector, data) in map.range(offset / 512..(offset + buf.len() as u64).div_ceil(512)) {
                let start = (sector * 512 - offset) as usize;
                buf[start..start + 512].copy_from_slice(data.as_ref());
            }
        }
        Ok(())
    }
    fn write_at(&mut self, offset: u64, buf: &[u8]) -> io::Result<()> {
        if let Some(map) = &mut self.overlay {
            check(self.len, offset, buf.len())?;
            if offset % 512 != 0 || buf.len() % 512 != 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "unaligned overlay write"));
            }
            for (i, chunk) in buf.chunks_exact(512).enumerate() {
                let sector = map.entry(offset / 512 + i as u64).or_insert_with(|| Box::new([0; 512]));
                sector.copy_from_slice(chunk);
            }
            return Ok(());
        }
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
