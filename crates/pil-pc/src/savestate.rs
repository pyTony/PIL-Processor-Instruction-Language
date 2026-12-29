//! Program-independent PC machine save-state (`PILSTAT1`).
//!
//! Captures architectural CPU, RAM, VRAM, and AT/PCI/ACPI/NIC device state
//! plus sampled backing-disk fingerprints and optional COW sector overlays.
//! Runtime caches (decode cache, compiled blocks, TLB, NAT sockets, audio
//! queues) are rebuilt cleanly on restore.
use crate::disks::{Disk, ElTorito};
use crate::Machine;
use pil_cpu::savestate::{
    load_cpu, load_fpu, load_image, load_ram, save_cpu, save_fpu, save_image, save_ram, Reader,
    Writer,
};
use std::io::{Read, Write};

pub const MAGIC: &[u8; 8] = b"PILSTAT1";
pub const VERSION: u32 = 1;
const MAX_DISKS: usize = 5;
const MAX_OVERLAY_SECTORS: usize = 262_144;
const MAX_FLOPPY_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiskOrigin {
    File(String),
    Folder(String),
    Memory(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskRecord {
    /// 0 = floppy A, 1 = floppy B, 2 = fixed 80h, 3 = fixed 81h, 4 = CD E0h.
    pub slot: u8,
    pub origin: DiskOrigin,
    pub len: u64,
    pub fingerprint: u64,
    pub cylinders: u32,
    pub heads: u32,
    pub sectors: u32,
    pub sector_size: u32,
    pub el_torito: Option<ElTorito>,
    pub overlay: Option<Vec<(u64, [u8; 512])>>,
}

impl DiskRecord {
    pub fn bios_drive(&self) -> Option<u8> {
        match self.slot {
            0 => Some(0x00),
            1 => Some(0x01),
            2 => Some(0x80),
            3 => Some(0x81),
            4 => Some(0xe0),
            _ => None,
        }
    }
    pub fn slot_name(slot: u8) -> &'static str {
        match slot {
            0 => "floppy A:",
            1 => "floppy B:",
            2 => "HD0 (80h)",
            3 => "HD1 (81h)",
            4 => "CD-ROM (E0h)",
            _ => "unknown drive",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveStateHeader {
    pub disks: Vec<DiskRecord>,
    pub has_nic: bool,
    pub ram_bytes: u64,
}

fn write_header<W: Write>(header: &SaveStateHeader, w: &mut Writer<W>) -> Result<(), String> {
    w.write_raw(MAGIC)?;
    w.write_u32(VERSION)?;
    w.write_bool(header.has_nic)?;
    w.write_u64(header.ram_bytes)?;
    w.write_u32(header.disks.len() as u32)?;
    for d in &header.disks {
        w.write_u8(d.slot)?;
        match &d.origin {
            DiskOrigin::File(path) => {
                w.write_u8(0)?;
                w.write_str(path)?;
            }
            DiskOrigin::Folder(path) => {
                w.write_u8(1)?;
                w.write_str(path)?;
            }
            DiskOrigin::Memory(bytes) => {
                w.write_u8(2)?;
                w.write_bytes(bytes)?;
            }
        }
        w.write_u64(d.len)?;
        w.write_u64(d.fingerprint)?;
        w.write_u32(d.cylinders)?;
        w.write_u32(d.heads)?;
        w.write_u32(d.sectors)?;
        w.write_u32(d.sector_size)?;
        match d.el_torito {
            None => w.write_bool(false)?,
            Some(et) => {
                w.write_bool(true)?;
                w.write_u32(et.load_lba)?;
                w.write_u16(et.sector_count)?;
                w.write_u16(et.load_segment)?;
                w.write_u8(et.media_type)?;
            }
        }
        match &d.overlay {
            None => w.write_bool(false)?,
            Some(entries) => {
                w.write_bool(true)?;
                w.write_u32(entries.len() as u32)?;
                for (sector, data) in entries {
                    w.write_u64(*sector)?;
                    w.write_raw(data)?;
                }
            }
        }
    }
    Ok(())
}

fn read_header<R: Read>(r: &mut Reader<R>) -> Result<SaveStateHeader, String> {
    let mut magic = [0u8; 8];
    r.read_raw(&mut magic)?;
    if &magic != MAGIC {
        return Err("not a PIL VM save-state file (bad magic)".into());
    }
    let version = r.read_u32()?;
    if version != VERSION {
        return Err(format!(
            "unsupported save-state version {version} (expected {VERSION})"
        ));
    }
    let has_nic = r.read_bool()?;
    let ram_bytes = r.read_u64()?;
    if ram_bytes == 0 || ram_bytes > pil_cpu::savestate::MAX_RAM_BYTES as u64 {
        return Err("invalid RAM size in snapshot header".into());
    }
    let n_disks = r.read_u32()? as usize;
    if n_disks > MAX_DISKS {
        return Err(format!(
            "save-state lists {n_disks} disks (max {MAX_DISKS})"
        ));
    }
    let mut disks = Vec::with_capacity(n_disks);
    let mut seen = [false; MAX_DISKS];
    for _ in 0..n_disks {
        let slot = r.read_u8()?;
        if slot >= MAX_DISKS as u8 {
            return Err(format!("invalid disk slot {slot} in save-state"));
        }
        if std::mem::replace(&mut seen[slot as usize], true) {
            return Err(format!("duplicate disk slot {slot}"));
        }
        let origin = match r.read_u8()? {
            0 => DiskOrigin::File(r.read_str(4096)?),
            1 => DiskOrigin::Folder(r.read_str(4096)?),
            2 => DiskOrigin::Memory(r.read_bytes(MAX_FLOPPY_BYTES)?),
            v => return Err(format!("invalid disk origin tag {v} in save-state")),
        };
        let len = r.read_u64()?;
        let fingerprint = r.read_u64()?;
        let cylinders = r.read_u32()?;
        let heads = r.read_u32()?;
        let sectors = r.read_u32()?;
        let sector_size = r.read_u32()?;
        let el_torito = if r.read_bool()? {
            Some(ElTorito {
                load_lba: r.read_u32()?,
                sector_count: r.read_u16()?,
                load_segment: r.read_u16()?,
                media_type: r.read_u8()?,
            })
        } else {
            None
        };
        let overlay = if r.read_bool()? {
            let count = r.read_u32()? as usize;
            if count > MAX_OVERLAY_SECTORS {
                return Err(format!(
                    "COW overlay has {count} sectors (max {MAX_OVERLAY_SECTORS})"
                ));
            }
            if !matches!(slot, 2 | 3) || count as u64 > len / 512 {
                return Err("invalid COW disk or sector count".into());
            }
            let mut entries = Vec::new();
            for _ in 0..count {
                let sector = r.read_u64()?;
                if sector >= len / 512 || entries.last().is_some_and(|&(prev, _)| sector <= prev) {
                    return Err("invalid or unordered COW sector".into());
                }
                let mut data = [0u8; 512];
                r.read_raw(&mut data)?;
                entries.push((sector, data));
            }
            Some(entries)
        } else {
            None
        };
        disks.push(DiskRecord {
            slot,
            origin,
            len,
            fingerprint,
            cylinders,
            heads,
            sectors,
            sector_size,
            el_torito,
            overlay,
        });
    }
    Ok(SaveStateHeader {
        disks,
        has_nic,
        ram_bytes,
    })
}

pub fn peek_header<R: Read>(reader: &mut R) -> Result<SaveStateHeader, String> {
    let mut r = Reader::new(reader);
    read_header(&mut r)
}

pub fn save_machine<F, W: Write>(
    p: &mut Machine<F>,
    disks: &[DiskRecord],
    writer: &mut W,
) -> Result<(), String> {
    if !p.booted {
        return Err("VM save-state is only supported for booted machines".into());
    }
    for drive in [0x00u8, 0x01, 0x80, 0x81, 0xe0] {
        if let Some(d) = p.disks.get_mut(drive) {
            d.flush()?;
        }
    }
    let header = SaveStateHeader {
        disks: disks.to_vec(),
        has_nic: p.nic.is_some(),
        ram_bytes: p.ram.bytes().len() as u64,
    };
    for rec in disks {
        if rec
            .overlay
            .as_ref()
            .is_some_and(|entries| entries.len() > MAX_OVERLAY_SECTORS)
        {
            return Err("COW overlay exceeds save-state size limit".into());
        }
    }
    let mut w = Writer::new(writer);
    write_header(&header, &mut w)?;
    save_cpu(&p.cpu, &mut w)?;
    save_image(&p.image, &mut w)?;
    for &sel in &p.selectors {
        w.write_u16(sel)?;
    }
    save_fpu(&p.fpu, &mut w)?;
    save_ram(&mut p.ram, &mut w)?;
    p.vga.save_state(&mut w)?;
    p.speaker.save_state(p.clock_offset, &mut w)?;
    p.rtc.save_state(&mut w)?;
    p.sb.save_state(&mut w)?;
    p.fdc.save_state(&mut w)?;
    p.ata.save_state(&mut w)?;
    match &p.com1 {
        None => w.write_bool(false)?,
        Some(s) => {
            w.write_bool(true)?;
            s.save_state(&mut w)?;
        }
    }
    match &p.nic {
        None => w.write_bool(false)?,
        Some(nic) => {
            w.write_bool(true)?;
            nic.save_state(&mut w)?;
        }
    }
    w.write_u32(p.timer_ticks)?;
    w.write_i64(p.timer_tick_adjust)?;
    match p.clock_offset {
        None => w.write_bool(false)?,
        Some(off) => {
            w.write_bool(true)?;
            w.write_i64(off)?;
        }
    }
    w.write_u8(p.cmos_index)?;
    w.write_u8(p.cmos_shutdown)?;
    w.write_bool(p.rom_mode)?;
    w.write_bool(p.booted)?;
    w.write_bool(p.halted)?;
    w.write_bool(p.disks.changed[0])?;
    w.write_bool(p.disks.changed[1])?;
    Ok(())
}

pub fn load_machine<F, R: Read>(
    p: &mut Machine<F>,
    reader: &mut R,
    force_disk: bool,
) -> Result<SaveStateHeader, String> {
    let mut r = Reader::new(reader);
    let header = read_header(&mut r)?;

    // Stage memory media and overlay replacements until the last byte of
    // device state is validated. Disk clones share writable backing storage.
    let mut floppies = [None, None];
    let mut overlays = Vec::new();
    for (slot, drive) in [0u8, 1, 0x80, 0x81, 0xe0].into_iter().enumerate() {
        let disk = p.disks.get(drive);
        let Some(rec) = header.disks.iter().find(|r| r.slot as usize == slot) else {
            if disk.is_some() {
                return Err(format!(
                    "unexpected attached {}",
                    DiskRecord::slot_name(slot as u8)
                ));
            }
            continue;
        };
        let name = DiskRecord::slot_name(rec.slot);
        if let DiskOrigin::Memory(bytes) = &rec.origin {
            if slot > 1
                || disk.is_some_and(Disk::is_file_backed)
                || rec.len != bytes.len() as u64
                || rec.fingerprint != crate::storage::memory_fingerprint(bytes)
            {
                return Err(format!("invalid embedded media for {name}"));
            }
            floppies[slot] = Some(Disk::floppy(bytes.clone())?);
            continue;
        }
        let disk = disk.ok_or_else(|| format!("save-state expects {name} attached"))?;
        if disk.byte_len() != rec.len || disk.sector_size != rec.sector_size {
            return Err(format!("{name} size or sector size mismatch"));
        }
        if !force_disk && disk.base_fingerprint()? != rec.fingerprint {
            return Err(format!(
                "{name} contents changed since save (use --force-load-state to override)"
            ));
        }
        if disk.is_file_backed() {
            let mut storage = disk.lock_storage()?;
            if storage.overlay_mut().is_some() {
                let map = rec
                    .overlay
                    .iter()
                    .flatten()
                    .map(|(n, bytes)| (*n, Box::new(*bytes)))
                    .collect();
                overlays.push((storage, map));
            } else if rec.overlay.is_some() {
                return Err(format!("{name} requires --cow"));
            }
        } else if rec.overlay.is_some() {
            return Err(format!("{name} cannot accept a COW overlay"));
        }
    }

    let cpu = load_cpu(&mut r)?;
    let image = load_image(&mut r)?;
    let mut selectors = [0u16; 6];
    for slot in &mut selectors {
        *slot = r.read_u16()?;
    }
    let fpu = load_fpu(&mut r)?;
    let mut ram = load_ram(&mut r)?;
    if ram.bytes().len() as u64 != header.ram_bytes {
        return Err("RAM length disagrees with snapshot header".into());
    }
    let vga = crate::vga::Vga::load_state(&mut r)?;
    let speaker = crate::ports::Speaker::load_state(&mut r)?;
    let rtc = crate::rtc::Rtc::load_state(&mut r)?;
    let sb = crate::soundblaster::SoundBlaster::load_state(&mut r)?;
    let fdc = crate::fdc::Fdc::load_state(&mut r)?;
    let ata = crate::ata::Ata::load_state(&mut r)?;
    let com1 = if r.read_bool()? {
        Some(crate::serial::Serial::load_state(&mut r)?)
    } else {
        None
    };
    let nic = if r.read_bool()? {
        // Host network access is a current-session permission, never guest data.
        let allow = p
            .nic
            .as_ref()
            .is_some_and(crate::rtl8139::Rtl8139::allows_host_io);
        Some(crate::rtl8139::Rtl8139::load_state(allow, &mut r)?)
    } else {
        None
    };
    let timer_ticks = r.read_u32()?;
    let timer_tick_adjust = r.read_i64()?;
    let clock_offset = if r.read_bool()? {
        Some(r.read_i64()?)
    } else {
        None
    };
    let cmos_index = r.read_u8()?;
    let cmos_shutdown = r.read_u8()?;
    let rom_mode = r.read_bool()?;
    let booted = r.read_bool()?;
    let halted = r.read_bool()?;
    let changed0 = r.read_bool()?;
    let changed1 = r.read_bool()?;

    if !booted || header.has_nic != nic.is_some() {
        return Err("inconsistent save-state header or machine type".into());
    }
    for (mut storage, map) in overlays {
        *storage
            .overlay_mut()
            .expect("checked while holding the disk lock") = map;
    }
    for (slot, floppy) in floppies.into_iter().enumerate() {
        if floppy.is_some() {
            p.disks.floppy[slot] = floppy;
        }
    }

    if let Some(n) = &nic {
        n.sync_mmio(&mut ram);
    }

    p.cpu = cpu;
    p.image = image;
    p.selectors = selectors;
    p.fpu = fpu;
    p.ram = ram;
    p.vga = vga;
    p.speaker = speaker;
    // Align speaker's clock anchor with the restored `clock_offset`.
    if clock_offset.is_none() {
        p.speaker.clear_clock_anchor();
    }
    p.rtc = rtc;
    p.sb = sb;
    p.fdc = fdc;
    p.ata = ata;
    p.com1 = com1;
    p.nic = nic;
    p.timer_ticks = timer_ticks;
    p.timer_tick_adjust = timer_tick_adjust;
    p.clock_offset = clock_offset;
    p.cmos_index = cmos_index;
    p.cmos_shutdown = cmos_shutdown;
    p.rom_mode = rom_mode;
    p.booted = booted;
    p.halted = halted;
    p.disks.changed = [changed0, changed1];
    p.cache.clear();
    p.blocks.clear();
    p.history = crate::history::History::from_env();
    p.services_trace = crate::history::ServiceTrace::default();
    p.transitions = crate::history::TransitionRing::default();
    p.ram.reset_dine_2d();
    crate::pci::sync_dine_layout(p);
    Ok(header)
}
