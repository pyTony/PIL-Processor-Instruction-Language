//! Crash-safe append-only sidecar journal (`PILCOW01`) for persistent
//! copy-on-write fixed-disk overlays.
//!
//! Format (little-endian):
//! - Header (48 bytes at offset 0):
//!   - `0..8`   magic `b"PILCOW01"`
//!   - `8..12`  version (`1`)
//!   - `12..16` flags (`FLAG_CLEAN = 1`)
//!   - `16..24` base virtual byte length (non-zero multiple of 512)
//!   - `24..32` base sampled FNV-1a fingerprint
//!   - `32..36` sector size (`512`)
//!   - `36..44` reserved (`0`)
//!   - `44..48` IEEE CRC-32 over bytes `0..44`
//! - Sector records (524 bytes each, sequentially from offset 48):
//!   - `0..8`   LBA (`< base_len / 512`)
//!   - `8..520` sector payload (512 bytes)
//!   - `520..524` IEEE CRC-32 over bytes `0..520`
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

pub const MAGIC: &[u8; 8] = b"PILCOW01";
pub const VERSION: u32 = 1;
const HEADER_LEN: usize = 48;
const RECORD_LEN: usize = 524;
const SECTOR_BYTES: usize = 512;
const FLAG_CLEAN: u32 = 1 << 0;
const SYNC_EVERY_WRITES: u32 = 64;
const COMPACT_SLACK_RECORDS: u64 = 4096;

/// Standard IEEE CRC-32 (`0xedb8_8320`).
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

fn encode_header(flags: u32, base_len: u64, base_fingerprint: u64) -> [u8; HEADER_LEN] {
    let mut h = [0u8; HEADER_LEN];
    h[0..8].copy_from_slice(MAGIC);
    h[8..12].copy_from_slice(&VERSION.to_le_bytes());
    h[12..16].copy_from_slice(&flags.to_le_bytes());
    h[16..24].copy_from_slice(&base_len.to_le_bytes());
    h[24..32].copy_from_slice(&base_fingerprint.to_le_bytes());
    h[32..36].copy_from_slice(&(SECTOR_BYTES as u32).to_le_bytes());
    let crc = crc32(&h[..44]);
    h[44..48].copy_from_slice(&crc.to_le_bytes());
    h
}

fn decode_header(h: &[u8; HEADER_LEN], expected_len: u64, expected_fp: u64) -> io::Result<u32> {
    if &h[0..8] != MAGIC {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a PILCOW01 journal file (bad magic)",
        ));
    }
    let u32_at = |i: usize| u32::from_le_bytes(h[i..i + 4].try_into().unwrap());
    let u64_at = |i: usize| u64::from_le_bytes(h[i..i + 8].try_into().unwrap());
    let stored_crc = u32_at(44);
    if crc32(&h[..44]) != stored_crc {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "PILCOW01 header checksum mismatch",
        ));
    }
    let version = u32_at(8);
    if version != VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported PILCOW01 version {version} (expected {VERSION})"),
        ));
    }
    let sector_size = u32_at(32);
    if sector_size != SECTOR_BYTES as u32 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported PILCOW01 sector size {sector_size} (expected {SECTOR_BYTES})"),
        ));
    }
    let base_len = u64_at(16);
    if base_len != expected_len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("PILCOW01 base size mismatch (journal {base_len} vs disk {expected_len})"),
        ));
    }
    let base_fp = u64_at(24);
    if base_fp != expected_fp {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "PILCOW01 base disk fingerprint mismatch (backing image changed)",
        ));
    }
    Ok(u32_at(12))
}

fn encode_record(lba: u64, data: &[u8; SECTOR_BYTES]) -> [u8; RECORD_LEN] {
    let mut rec = [0u8; RECORD_LEN];
    rec[0..8].copy_from_slice(&lba.to_le_bytes());
    rec[8..520].copy_from_slice(data);
    let crc = crc32(&rec[..520]);
    rec[520..524].copy_from_slice(&crc.to_le_bytes());
    rec
}

fn decode_record(rec: &[u8; RECORD_LEN], max_sectors: u64) -> Option<(u64, Box<[u8; SECTOR_BYTES]>)> {
    let stored = u32::from_le_bytes(rec[520..524].try_into().unwrap());
    if crc32(&rec[..520]) != stored {
        return None;
    }
    let lba = u64::from_le_bytes(rec[0..8].try_into().unwrap());
    if lba >= max_sectors {
        return None;
    }
    let mut data = Box::new([0u8; SECTOR_BYTES]);
    data.copy_from_slice(&rec[8..520]);
    Some((lba, data))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CowRecoveryReport {
    pub existed: bool,
    pub was_clean: bool,
    pub replayed_records: u64,
    pub unique_sectors: usize,
    pub truncated_tail_bytes: u64,
    pub compacted: bool,
}

impl CowRecoveryReport {
    pub fn summary(&self, label: &str) -> String {
        if !self.existed {
            return format!("{label}: created persistent COW journal");
        }
        let mut msg = if self.was_clean {
            format!(
                "{label}: attached persistent COW journal ({} sectors from {} records)",
                self.unique_sectors, self.replayed_records
            )
        } else if self.truncated_tail_bytes > 0 {
            format!(
                "{label}: recovered unclean COW journal ({} sectors from {} records, discarded {} tail bytes)",
                self.unique_sectors, self.replayed_records, self.truncated_tail_bytes
            )
        } else {
            format!(
                "{label}: recovered unclean COW journal ({} sectors from {} records)",
                self.unique_sectors, self.replayed_records
            )
        };
        if self.compacted {
            msg.push_str(" [compacted]");
        }
        msg
    }
}

#[derive(Debug)]
pub struct CowJournal {
    file: File,
    base_len: u64,
    base_fingerprint: u64,
    writes_since_sync: u32,
    record_count: u64,
    clean_closed: bool,
}

impl CowJournal {
    pub fn open_or_create(
        path: &Path,
        base_len: u64,
        base_fingerprint: u64,
    ) -> io::Result<(Self, BTreeMap<u64, Box<[u8; SECTOR_BYTES]>>, CowRecoveryReport)> {
        if base_len == 0 || base_len % SECTOR_BYTES as u64 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "COW journal base length must be a non-zero multiple of 512",
            ));
        }
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(path)?;
        file.try_lock().map_err(io::Error::from)?;
        let file_len = file.metadata()?.len();
        if file_len == 0 {
            let header = encode_header(0, base_len, base_fingerprint);
            file.seek(SeekFrom::Start(0))?;
            file.write_all(&header)?;
            file.sync_all()?;
            let journal = Self {
                file,
                base_len,
                base_fingerprint,
                writes_since_sync: 0,
                record_count: 0,
                clean_closed: false,
            };
            let report = CowRecoveryReport {
                existed: false,
                was_clean: true,
                replayed_records: 0,
                unique_sectors: 0,
                truncated_tail_bytes: 0,
                compacted: false,
            };
            return Ok((journal, BTreeMap::new(), report));
        }

        if file_len < HEADER_LEN as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "truncated PILCOW01 header",
            ));
        }
        let mut header_buf = [0u8; HEADER_LEN];
        file.seek(SeekFrom::Start(0))?;
        file.read_exact(&mut header_buf)?;
        let flags = decode_header(&header_buf, base_len, base_fingerprint)?;
        let was_clean = (flags & FLAG_CLEAN) != 0;

        let max_sectors = base_len / SECTOR_BYTES as u64;
        let mut map: BTreeMap<u64, Box<[u8; SECTOR_BYTES]>> = BTreeMap::new();
        let mut replayed_records = 0u64;
        let mut valid_end = HEADER_LEN as u64;
        let mut truncated_tail_bytes = 0u64;
        let mut rec_buf = [0u8; RECORD_LEN];

        while valid_end < file_len {
            let remaining = file_len - valid_end;
            if remaining < RECORD_LEN as u64 {
                truncated_tail_bytes = remaining;
                break;
            }
            if file.read_exact(&mut rec_buf).is_err() {
                truncated_tail_bytes = file_len - valid_end;
                break;
            }
            let Some((lba, data)) = decode_record(&rec_buf, max_sectors) else {
                truncated_tail_bytes = file_len - valid_end;
                break;
            };
            map.insert(lba, data);
            replayed_records += 1;
            valid_end += RECORD_LEN as u64;
        }

        if truncated_tail_bytes > 0 {
            file.set_len(valid_end)?;
            file.sync_all()?;
        }

        let mut journal = Self {
            file,
            base_len,
            base_fingerprint,
            writes_since_sync: 0,
            record_count: replayed_records,
            clean_closed: false,
        };

        let mut compacted = false;
        let compact_threshold = (map.len() as u64)
            .saturating_mul(2)
            .saturating_add(COMPACT_SLACK_RECORDS);
        if replayed_records > compact_threshold {
            journal.replace_all(&map)?;
            compacted = true;
        } else {
            let dirty_header = encode_header(0, base_len, base_fingerprint);
            journal.file.seek(SeekFrom::Start(0))?;
            journal.file.write_all(&dirty_header)?;
            journal.file.sync_all()?;
            journal.file.seek(SeekFrom::Start(valid_end))?;
        }

        let report = CowRecoveryReport {
            existed: true,
            was_clean,
            replayed_records,
            unique_sectors: map.len(),
            truncated_tail_bytes,
            compacted,
        };
        Ok((journal, map, report))
    }

    pub fn append_sector(&mut self, lba: u64, data: &[u8; SECTOR_BYTES]) -> io::Result<()> {
        if lba >= self.base_len / SECTOR_BYTES as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "COW journal LBA outside base image",
            ));
        }
        let rec = encode_record(lba, data);
        self.file.write_all(&rec)?;
        self.record_count += 1;
        self.writes_since_sync += 1;
        self.clean_closed = false;
        if self.writes_since_sync >= SYNC_EVERY_WRITES {
            self.file.sync_data()?;
            self.writes_since_sync = 0;
        }
        Ok(())
    }

    pub fn replace_all(&mut self, map: &BTreeMap<u64, Box<[u8; SECTOR_BYTES]>>) -> io::Result<()> {
        let header = encode_header(0, self.base_len, self.base_fingerprint);
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header)?;
        for (&lba, data) in map {
            let rec = encode_record(lba, data);
            self.file.write_all(&rec)?;
        }
        let new_len = HEADER_LEN as u64 + (map.len() as u64) * (RECORD_LEN as u64);
        self.file.set_len(new_len)?;
        self.file.sync_all()?;
        self.record_count = map.len() as u64;
        self.writes_since_sync = 0;
        self.clean_closed = false;
        Ok(())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.file.sync_data()?;
        self.writes_since_sync = 0;
        Ok(())
    }

    pub fn mark_clean(&mut self) -> io::Result<()> {
        self.file.sync_all()?;
        let header = encode_header(FLAG_CLEAN, self.base_len, self.base_fingerprint);
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header)?;
        self.file.sync_all()?;
        self.file.seek(SeekFrom::End(0))?;
        self.writes_since_sync = 0;
        self.clean_closed = true;
        Ok(())
    }
}

impl Drop for CowJournal {
    fn drop(&mut self) {
        if !self.clean_closed {
            let _ = self.mark_clean();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn temp_file(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "pil-cow-journal-{tag}-{}-{:?}.pilcow",
            std::process::id(),
            std::thread::current().id()
        ))
    }

    #[test]
    fn clean_round_trip_persists_sectors_across_reopen() {
        let path = temp_file("clean");
        let _cleanup = Cleanup(path.clone());
        let base_len = 16 * 512;
        let fp = 0x1234_5678_9abc_def0;

        let (mut j, map, r0) = CowJournal::open_or_create(&path, base_len, fp).unwrap();
        assert!(!r0.existed);
        assert!(r0.was_clean);
        assert!(map.is_empty());
        j.append_sector(2, &[0xaa; 512]).unwrap();
        j.append_sector(5, &[0xbb; 512]).unwrap();
        j.append_sector(2, &[0xcc; 512]).unwrap();
        drop(j);

        let (_j2, map2, r1) = CowJournal::open_or_create(&path, base_len, fp).unwrap();
        assert!(r1.existed);
        assert!(r1.was_clean);
        assert_eq!(r1.replayed_records, 3);
        assert_eq!(r1.unique_sectors, 2);
        assert_eq!(r1.truncated_tail_bytes, 0);
        assert!(!r1.compacted);
        assert_eq!(map2.get(&2).unwrap().as_ref(), &[0xcc; 512]);
        assert_eq!(map2.get(&5).unwrap().as_ref(), &[0xbb; 512]);
    }

    #[test]
    fn unclean_crash_recovery_truncates_partial_and_corrupt_tail() {
        let path = temp_file("crash");
        let _cleanup = Cleanup(path.clone());
        let base_len = 16 * 512;
        let fp = 0x0fed_cba9_8765_4321;

        // Synthesize an unclean journal (FLAG_CLEAN cleared) with two valid
        // records followed by a corrupted record and a partial trailing record.
        let mut raw = Vec::new();
        raw.extend_from_slice(&encode_header(0, base_len, fp));
        raw.extend_from_slice(&encode_record(1, &[0x11; 512]));
        raw.extend_from_slice(&encode_record(3, &[0x33; 512]));
        let mut bad = encode_record(4, &[0x44; 512]);
        bad[10] ^= 0xff;
        raw.extend_from_slice(&bad);
        raw.extend_from_slice(&[0x55; 100]);
        std::fs::write(&path, &raw).unwrap();

        let (mut j, map, r) = CowJournal::open_or_create(&path, base_len, fp).unwrap();
        assert!(r.existed);
        assert!(!r.was_clean);
        assert_eq!(r.replayed_records, 2);
        assert_eq!(r.unique_sectors, 2);
        assert_eq!(r.truncated_tail_bytes, (RECORD_LEN + 100) as u64);
        assert_eq!(map.get(&1).unwrap().as_ref(), &[0x11; 512]);
        assert_eq!(map.get(&3).unwrap().as_ref(), &[0x33; 512]);
        assert!(!map.contains_key(&4));
        assert_eq!(
            std::fs::metadata(&path).unwrap().len(),
            (HEADER_LEN + 2 * RECORD_LEN) as u64
        );
        // Subsequent writes append cleanly after truncation.
        j.append_sector(6, &[0x66; 512]).unwrap();
        drop(j);

        let (_j2, map2, r2) = CowJournal::open_or_create(&path, base_len, fp).unwrap();
        assert!(r2.was_clean);
        assert_eq!(r2.replayed_records, 3);
        assert_eq!(map2.get(&6).unwrap().as_ref(), &[0x66; 512]);
    }

    #[test]
    fn rejects_mismatched_base_size_or_fingerprint() {
        let path = temp_file("mismatch");
        let _cleanup = Cleanup(path.clone());
        let base_len = 16 * 512;
        let fp = 0x1111_2222_3333_4444;
        let (j, _, _) = CowJournal::open_or_create(&path, base_len, fp).unwrap();
        drop(j);
        assert!(CowJournal::open_or_create(&path, base_len + 512, fp).is_err());
        assert!(CowJournal::open_or_create(&path, base_len, fp ^ 1).is_err());
    }

    #[test]
    fn auto_compacts_when_redundant_overwrites_exceed_threshold() {
        let path = temp_file("compact");
        let _cleanup = Cleanup(path.clone());
        let base_len = 16 * 512;
        let fp = 0x5555_6666_7777_8888;
        let (mut j, _, _) = CowJournal::open_or_create(&path, base_len, fp).unwrap();
        let total = 4200usize;
        for i in 0..total {
            let mut sector = [0u8; 512];
            sector[..4].copy_from_slice(&(i as u32).to_le_bytes());
            j.append_sector(0, &sector).unwrap();
        }
        drop(j);

        let before = std::fs::metadata(&path).unwrap().len();
        assert_eq!(before, (HEADER_LEN + total * RECORD_LEN) as u64);

        let (_j2, map, r) = CowJournal::open_or_create(&path, base_len, fp).unwrap();
        assert!(r.compacted);
        assert_eq!(r.replayed_records, total as u64);
        assert_eq!(r.unique_sectors, 1);
        assert_eq!(
            std::fs::metadata(&path).unwrap().len(),
            (HEADER_LEN + RECORD_LEN) as u64
        );
        let latest = map.get(&0).unwrap();
        assert_eq!(u32::from_le_bytes(latest[..4].try_into().unwrap()), (total - 1) as u32);
    }

    #[test]
    fn sparse_vmdk_persists_writes_in_sidecar_without_modifying_vmdk() {
        let vmdk = temp_file("backing").with_extension("vmdk");
        let sidecar = crate::disks::Disk::default_cow_path(&vmdk);
        let _c1 = Cleanup(vmdk.clone());
        let _c2 = Cleanup(sidecar.clone());

        let g0 = [0x22u8; 4096];
        crate::storage::write_synthetic_vmdk(&vmdk, 16 * 63, 8, 4, 0, None, &[(0, &g0)]);
        let host_before = std::fs::read(&vmdk).unwrap();

        let (mut disk, r0) = crate::disks::Disk::open_fixed_journaled(&vmdk, &sidecar).unwrap();
        assert!(!r0.existed);
        disk.write(1, &[0x99; 512]).unwrap();
        drop(disk);

        assert_eq!(std::fs::read(&vmdk).unwrap(), host_before);
        let (disk2, r1) = crate::disks::Disk::open_fixed_journaled(&vmdk, &sidecar).unwrap();
        assert!(r1.existed);
        assert!(r1.was_clean);
        assert_eq!(r1.unique_sectors, 1);
        assert_eq!(disk2.read(1, 1).unwrap(), vec![0x99; 512]);
        assert_eq!(disk2.read(0, 1).unwrap(), vec![0x22; 512]);
    }
}
