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

/// Maximum sector count addressable by 28-bit LBA (just under 128 GiB).
pub const MAX_LBA28_SECTORS: u64 = 0x0fff_ffff;

/// Read-only VMware `monolithicSparse` (`KDMV`) grain-table mapper.
#[derive(Debug)]
struct VmdkSparse {
    grain_size: u64,
    num_gtes_per_gt: u32,
    over_head: u64,
    host_len: u64,
    gd: Vec<u32>,
    gts: Vec<Option<Box<[u32]>>>,
}

impl VmdkSparse {
    fn parse(file: &mut File, host_len: u64) -> io::Result<(Self, u64)> {
        if host_len < 512 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "truncated VMDK header"));
        }
        let mut h = [0u8; 512];
        file.seek(SeekFrom::Start(0))?;
        file.read_exact(&mut h)?;
        if &h[..4] != b"KDMV" {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "not a sparse VMDK image"));
        }
        let u32_at = |i: usize| u32::from_le_bytes(h[i..i + 4].try_into().unwrap());
        let u64_at = |i: usize| u64::from_le_bytes(h[i..i + 8].try_into().unwrap());
        let version = u32_at(4);
        if version != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unsupported VMDK sparse version {version}"),
            ));
        }
        let flags = u32_at(8);
        if flags & ((1 << 16) | (1 << 17)) != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "compressed or stream-optimized VMDK images are not supported",
            ));
        }
        let capacity = u64_at(12);
        if capacity == 0 || capacity > MAX_LBA28_SECTORS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("VMDK capacity {capacity} sectors is outside LBA28 limits"),
            ));
        }
        let grain_size = u64_at(20);
        if grain_size < 8 || !grain_size.is_power_of_two() || grain_size > 16384 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unsupported VMDK grain size {grain_size}"),
            ));
        }
        let num_gtes_per_gt = u32_at(44);
        if !(1..=4096).contains(&num_gtes_per_gt) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unsupported VMDK grain table entry count {num_gtes_per_gt}"),
            ));
        }
        let gd_offset = u64_at(56);
        if gd_offset == 0 || gd_offset == u64::MAX {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "footer-only or stream-optimized VMDK images are not supported",
            ));
        }
        let over_head = u64_at(64);
        let compress_algorithm = u16::from_le_bytes(h[77..79].try_into().unwrap());
        if compress_algorithm != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "compressed VMDK images are not supported",
            ));
        }
        let sectors_per_gt = grain_size
            .checked_mul(u64::from(num_gtes_per_gt))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "VMDK geometry overflow"))?;
        let num_gde = capacity.div_ceil(sectors_per_gt);
        if num_gde > 1_048_576 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "VMDK grain directory too large",
            ));
        }
        let gd_byte_off = gd_offset
            .checked_mul(512)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "VMDK GD offset overflow"))?;
        let gd_bytes_len = num_gde
            .checked_mul(4)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "VMDK GD size overflow"))?;
        if gd_byte_off.checked_add(gd_bytes_len).is_none_or(|end| end > host_len) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "VMDK grain directory extends past end of file",
            ));
        }
        let mut raw_gd = vec![0u8; gd_bytes_len as usize];
        file.seek(SeekFrom::Start(gd_byte_off))?;
        file.read_exact(&mut raw_gd)?;
        let gt_bytes = u64::from(num_gtes_per_gt) * 4;
        let mut gd = Vec::with_capacity(num_gde as usize);
        for chunk in raw_gd.chunks_exact(4) {
            let gt_sector = u32::from_le_bytes(chunk.try_into().unwrap());
            if gt_sector != 0 {
                let gt_off = u64::from(gt_sector) * 512;
                if gt_off.checked_add(gt_bytes).is_none_or(|end| end > host_len) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "VMDK grain table extends past end of file",
                    ));
                }
            }
            gd.push(gt_sector);
        }
        let gts = vec![None; gd.len()];
        let virtual_len = capacity * 512;
        Ok((
            Self {
                grain_size,
                num_gtes_per_gt,
                over_head,
                host_len,
                gd,
                gts,
            },
            virtual_len,
        ))
    }

    fn read_at(&mut self, file: &mut File, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let grain_bytes = self.grain_size * 512;
        let gtes = u64::from(self.num_gtes_per_gt);
        let mut done = 0usize;
        while done < buf.len() {
            let pos = offset + done as u64;
            let grain_idx = pos / grain_bytes;
            let in_grain = pos % grain_bytes;
            let take = (buf.len() - done).min((grain_bytes - in_grain) as usize);
            let gde_idx = (grain_idx / gtes) as usize;
            let gte_idx = (grain_idx % gtes) as usize;
            let gt_sector = self.gd.get(gde_idx).copied().unwrap_or(0);
            if gt_sector == 0 {
                buf[done..done + take].fill(0);
                done += take;
                continue;
            }
            if self.gts[gde_idx].is_none() {
                let mut raw_gt = vec![0u8; (self.num_gtes_per_gt as usize) * 4];
                file.seek(SeekFrom::Start(u64::from(gt_sector) * 512))?;
                file.read_exact(&mut raw_gt)?;
                let table: Vec<u32> = raw_gt
                    .chunks_exact(4)
                    .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
                    .collect();
                self.gts[gde_idx] = Some(table.into_boxed_slice());
            }
            let grain_sector = self.gts[gde_idx].as_ref().unwrap()[gte_idx];
            if grain_sector == 0 {
                buf[done..done + take].fill(0);
            } else {
                let gs = u64::from(grain_sector);
                if gs < self.over_head
                    || gs
                        .checked_add(self.grain_size)
                        .and_then(|s| s.checked_mul(512))
                        .is_none_or(|end| end > self.host_len)
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "VMDK grain extends outside host file",
                    ));
                }
                file.seek(SeekFrom::Start(gs * 512 + in_grain))?;
                file.read_exact(&mut buf[done..done + take])?;
            }
            done += take;
        }
        Ok(())
    }
}

fn is_vmdk_file(file: &mut File, host_len: u64) -> io::Result<bool> {
    if host_len < 512 {
        return Ok(false);
    }
    let mut magic = [0u8; 4];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut magic)?;
    Ok(&magic == b"KDMV")
}

#[derive(Debug)]
struct FileBackend {
    file: File,
    vmdk: Option<VmdkSparse>,
}

/// Fixed-length file storage. No whole-image allocation. The caller must
/// prevent external modifications or simultaneous writable mounts.
#[derive(Debug)]
pub struct FileStorage {
    backend: Mutex<FileBackend>,
    len: u64,
    host_len: u64,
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
        let mut probe = OpenOptions::new().read(true).open(path)?;
        let probe_len = probe.metadata()?.len();
        let is_vmdk = is_vmdk_file(&mut probe, probe_len)?;
        if is_vmdk && !cow {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "sparse VMDK images are read-only; pass --cow to boot or attach them",
            ));
        }
        let mut disk = if cow {
            Self::from_file(probe, false)?
        } else {
            drop(probe);
            Self::open(path, true)?
        };
        let backend = disk.backend.get_mut().map_err(|_| io::Error::other("disk lock poisoned"))?;
        if cow {
            backend.file.try_lock_shared().map_err(io::Error::from)?;
            disk.overlay = Some(Default::default());
        } else {
            backend.file.try_lock().map_err(io::Error::from)?;
        }
        Ok(disk)
    }
    pub fn from_file(mut file: File, writable: bool) -> io::Result<Self> {
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a regular image file"));
        }
        let host_len = metadata.len();
        let (vmdk, len) = if is_vmdk_file(&mut file, host_len)? {
            if writable {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "sparse VMDK images are read-only; pass --cow to boot or attach them",
                ));
            }
            let (parsed, virtual_len) = VmdkSparse::parse(&mut file, host_len)?;
            (Some(parsed), virtual_len)
        } else {
            (None, host_len)
        };
        Ok(Self {
            backend: Mutex::new(FileBackend { file, vmdk }),
            len,
            host_len,
            writable,
            overlay: None,
        })
    }
    /// Fast sampled FNV-1a 64-bit fingerprint over the backing file bytes
    /// (ignoring any in-memory COW overlay).
    pub fn base_fingerprint(&self) -> io::Result<u64> {
        let mut backend = self.backend.lock().map_err(|_| io::Error::other("storage lock poisoned"))?;
        let mut hash = fnv_init(self.len);
        let mut buf = vec![0u8; 64 * 1024];
        for (offset, size) in sample_ranges(self.host_len) {
            let chunk = &mut buf[..size];
            backend.file.seek(SeekFrom::Start(offset))?;
            backend.file.read_exact(chunk)?;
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
        let mut backend = self.backend.lock().map_err(|_| io::Error::other("storage lock poisoned"))?;
        let FileBackend { file, vmdk } = &mut *backend;
        if let Some(sparse) = vmdk.as_mut() {
            sparse.read_at(file, offset, buf)?;
        } else {
            file.seek(SeekFrom::Start(offset))?;
            file.read_exact(buf)?;
        }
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
        let backend = self.backend.get_mut().map_err(|_| io::Error::other("storage lock poisoned"))?;
        backend.file.seek(SeekFrom::Start(offset))?;
        backend.file.write_all(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.writable {
            self.backend.get_mut().map_err(|_| io::Error::other("storage lock poisoned"))?.file.sync_all()?;
        }
        Ok(())
    }
}
