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

#[derive(Debug, Clone)]
pub struct RestoreOutcome {
    pub header: SaveStateHeader,
    pub notes: Vec<String>,
}

pub fn load_machine<F, R: Read>(
    p: &mut Machine<F>,
    reader: &mut R,
    force_disk: bool,
) -> Result<SaveStateHeader, String> {
    load_machine_with_report(p, reader, force_disk).map(|outcome| outcome.header)
}

pub fn load_machine_with_report<F, R: Read>(
    p: &mut Machine<F>,
    reader: &mut R,
    force_disk: bool,
) -> Result<RestoreOutcome, String> {
    let mut r = Reader::new(reader);
    let header = read_header(&mut r)?;

    // Stage memory media and overlay replacements until the last byte of
    // device state is validated. Disk clones share writable backing storage.
    let mut floppies = [None, None];
    let mut overlays = Vec::new();
    let mut notes = Vec::new();
    let mut cdrom_action: Option<bool> = None;
    for (slot, drive) in [0u8, 1, 0x80, 0x81, 0xe0].into_iter().enumerate() {
        let disk = p.disks.get(drive);
        let Some(rec) = header.disks.iter().find(|r| r.slot as usize == slot) else {
            if let Some(attached) = disk {
                if slot == 4 && attached.el_torito.is_none() {
                    cdrom_action = Some(true);
                    continue;
                }
                return Err(format!(
                    "unexpected attached {}",
                    DiskRecord::slot_name(slot as u8)
                ));
            }
            continue;
        };
        let name = DiskRecord::slot_name(rec.slot);
        if slot == 4 && rec.el_torito.is_none() {
            match disk {
                None => cdrom_action = Some(false),
                Some(d) => {
                    if d.byte_len() != rec.len
                        || d.sector_size != rec.sector_size
                        || d.base_fingerprint()? != rec.fingerprint
                    {
                        cdrom_action = Some(true);
                    }
                }
            }
            continue;
        }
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
        let base_changed = disk.base_fingerprint()? != rec.fingerprint;
        let is_folder = matches!(rec.origin, DiskOrigin::Folder(_));
        if base_changed && !force_disk && !is_folder {
            return Err(format!(
                "{name} contents changed since save (use --force-load-state to override)"
            ));
        }
        let dropped_overlay = if base_changed {
            rec.overlay.as_ref().map_or(0, Vec::len)
        } else {
            0
        };
        if disk.is_file_backed() {
            let mut storage = disk.lock_storage()?;
            if storage.overlay_mut().is_some() {
                let map = if base_changed {
                    std::collections::BTreeMap::new()
                } else {
                    rec.overlay
                        .iter()
                        .flatten()
                        .map(|(n, bytes)| (*n, Box::new(*bytes)))
                        .collect()
                };
                overlays.push((storage, map));
            } else if rec.overlay.is_some() && !base_changed {
                return Err(format!("{name} requires --cow"));
            }
        } else if rec.overlay.is_some() && !base_changed {
            return Err(format!("{name} cannot accept a COW overlay"));
        }
        if base_changed {
            if is_folder {
                notes.push(format!(
                    "{name}: refreshed from updated folder ({dropped_overlay} stale overlay sector(s) cleared; reboot guest if drive contents were cached)"
                ));
            } else {
                notes.push(format!(
                    "{name}: backing image changed since save ({dropped_overlay} stale overlay sector(s) cleared)"
                ));
            }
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
    let mut ata = crate::ata::Ata::load_state(&mut r)?;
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
    if cdrom_action == Some(true)
        && header.disks.iter().all(|r| r.slot != 4)
        && !ata.has_secondary()
    {
        return Err("unexpected attached CD-ROM (E0h)".into());
    }
    match cdrom_action {
        Some(true) => {
            ata.notify_cdrom_changed();
            notes.push("CD-ROM (E0h): media changed since save (ATAPI unit attention signalled)".into());
        }
        Some(false) => {
            ata.notify_cdrom_ejected();
            notes.push("CD-ROM (E0h): tray empty on resume (ATAPI media ejected signalled)".into());
        }
        None => {}
    }
    for (mut storage, map) in overlays {
        storage
            .replace_overlay(map)
            .map_err(|e| format!("updating COW journal: {e}"))?;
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
    Ok(RestoreOutcome { header, notes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disks::Disk;
    use pil_cpu::address::SegmentCache;
    use pil_cpu::guest::{Image, SYSTEM_RANGES};
    use pil_cpu::{Cpu, MemWidth, Ram};

    fn dummy_machine() -> Machine<()> {
        let mut ram = Ram::new(256 * 1024);
        ram.store(0x7c00, MemWidth::Dword, 0xaa55_1234).unwrap();
        let cpu = Cpu {
            regs: [10, 20, 30, 40, 50, 60, 70, 80],
            eflags: 0x202,
            undefined_flags: 0,
            eip: 0x7c00,
        };
        let image = Image {
            fetch_base: 0,
            start: 0,
            end: 0x40000,
            system: [(0, 0); SYSTEM_RANGES],
            segments: [SegmentCache::real_mode(0); 6],
            selectors: [0; 6],
            msw: 0x10,
            real_mode: true,
            ss_shadow: 0,
            sti_shadow: 0,
            tables: [(0x3ff, 0), (0x3ff, 0)],
            controls: [0; 2],
            flag_checkpoint: None,
            ldt_tr: [pil_cpu::address::TR_RESET; 2],
            paging: false,
            debug: pil_cpu::address::DEBUG_RESET,
            cpu_model: pil_cpu::address::CpuModel::I686,
            cr0_hi: 0,
            cr4: 0,
        };
        Machine {
            dos: (),
            cpu,
            ram,
            image,
            selectors: [0; 6],
            timer_ticks: 123,
            timer_tick_adjust: -5,
            speaker: Default::default(),
            sb: Default::default(),
            clock_offset: Some(0),
            cmos_index: 0x0a,
            cmos_shutdown: 0,
            rtc: Default::default(),
            com1: Some(Default::default()),
            cache: Default::default(),
            rom_mode: false,
            fpu: pil_cpu::fpu::Fpu::present(),
            vga: Default::default(),
            blocks: Default::default(),
            history: Default::default(),
            services_trace: Default::default(),
            transitions: Default::default(),
            disks: Default::default(),
            booted: true,
            fdc: Default::default(),
            ata: Default::default(),
            halted: false,
            nic: Some(crate::rtl8139::Rtl8139::new(false)),
        }
    }

    #[test]
    fn machine_round_trip_preserves_state_clocks_and_nic_mmio() {
        let mut src = dummy_machine();
        src.nic.as_ref().unwrap().sync_mmio(&mut src.ram);
        let pit_before = src.speaker.pit_now(src.clock_offset);
        let tsc_before = src.speaker.tsc_read(src.clock_offset, true);
        let pm_before = src.speaker.pm_timer_now(src.clock_offset).unwrap();
        let disk_bytes = vec![0x5a; 512 * 16 * 63];
        let fp = crate::storage::memory_fingerprint(&disk_bytes);
        let rec = DiskRecord {
            slot: 2,
            origin: DiskOrigin::File("test.img".into()),
            len: disk_bytes.len() as u64,
            fingerprint: fp,
            cylinders: 1,
            heads: 16,
            sectors: 63,
            sector_size: 512,
            el_torito: None,
            overlay: None,
        };
        src.disks
            .attach(0x80, Disk::fixed(disk_bytes.clone()).unwrap())
            .unwrap();

        let mut buf = Vec::new();
        save_machine(&mut src, &[rec], &mut buf).unwrap();

        let header = peek_header(&mut buf.as_slice()).unwrap();
        assert!(header.has_nic);
        assert_eq!(header.ram_bytes, 256 * 1024);
        assert_eq!(header.disks.len(), 1);

        let mut dst = dummy_machine();
        dst.clock_offset = None;
        dst.cpu.regs = [0; 8];
        dst.ram.store(0x7c00, MemWidth::Dword, 0).unwrap();
        dst.disks
            .attach(0x80, Disk::fixed(disk_bytes).unwrap())
            .unwrap();

        load_machine(&mut dst, &mut buf.as_slice(), false).unwrap();
        assert_eq!(dst.clock_offset, Some(0));
        assert_eq!(dst.cpu.regs, src.cpu.regs);
        assert_eq!(dst.cpu.eip, 0x7c00);
        assert_eq!(dst.ram.load(0x7c00, MemWidth::Dword).unwrap(), 0xaa55_1234);
        assert_eq!(dst.timer_ticks, 123);
        assert_eq!(dst.timer_tick_adjust, -5);
        assert!(!dst.nic.as_ref().unwrap().allows_host_io());
        dst.nic = Some(crate::rtl8139::Rtl8139::new(true));
        load_machine(&mut dst, &mut buf.as_slice(), false).unwrap();
        assert!(dst.nic.as_ref().unwrap().allows_host_io());
        let pit_after = dst.speaker.pit_now(dst.clock_offset);
        assert!(
            pit_after >= pit_before
                && pit_after.saturating_sub(pit_before) < u64::from(crate::ports::PIT_HZ)
        );
        assert!(dst.speaker.tsc_read(dst.clock_offset, true) > tsc_before);
        let pm_after = dst.speaker.pm_timer_now(dst.clock_offset).unwrap();
        assert!(pm_after.wrapping_sub(pm_before) & 0x00ff_ffff < 3_579_545);
    }

    #[test]
    fn embedded_floppy_rewinds_only_after_a_complete_load() {
        let mut src = dummy_machine();
        let data = vec![0x31; 163_840];
        let disk = Disk::floppy(data.clone()).unwrap();
        let rec = DiskRecord {
            slot: 0,
            len: disk.byte_len(),
            fingerprint: disk.base_fingerprint().unwrap(),
            cylinders: disk.cylinders,
            heads: disk.heads,
            sectors: disk.sectors,
            sector_size: 512,
            el_torito: None,
            overlay: None,
            origin: DiskOrigin::Memory(data),
        };
        src.disks.attach(0, disk).unwrap();
        let mut buf = Vec::new();
        save_machine(&mut src, &[rec], &mut buf).unwrap();
        let mut dst = dummy_machine();
        dst.cpu.eip = 123;
        dst.nic = None;
        assert!(load_machine(&mut dst, &mut &buf[..buf.len() - 1], false).is_err());
        assert_eq!(dst.cpu.eip, 123);
        assert!(dst.disks.is_empty());
        dst.disks
            .attach(0, Disk::floppy(vec![0x42; 163_840]).unwrap())
            .unwrap();
        load_machine(&mut dst, &mut buf.as_slice(), false).unwrap();
        assert_eq!(dst.disks.read_sector(0, 0).unwrap(), vec![0x31; 512]);
        assert!(!dst.nic.as_ref().unwrap().allows_host_io());
    }

    #[test]
    fn load_rejects_modified_disk_unless_forced() {
        let mut src = dummy_machine();
        let disk_bytes = vec![0x11; 512 * 16 * 63];
        let rec = DiskRecord {
            slot: 2,
            origin: DiskOrigin::File("test.img".into()),
            len: disk_bytes.len() as u64,
            fingerprint: crate::storage::memory_fingerprint(&disk_bytes),
            cylinders: 1,
            heads: 16,
            sectors: 63,
            sector_size: 512,
            el_torito: None,
            overlay: None,
        };
        src.disks
            .attach(0x80, Disk::fixed(disk_bytes).unwrap())
            .unwrap();
        let mut buf = Vec::new();
        save_machine(&mut src, &[rec], &mut buf).unwrap();

        let mut dst = dummy_machine();
        let other = vec![0x22; 512 * 16 * 63];
        dst.disks.attach(0x80, Disk::fixed(other).unwrap()).unwrap();
        assert!(load_machine(&mut dst, &mut buf.as_slice(), false).is_err());
        assert!(load_machine(&mut dst, &mut buf.as_slice(), true).is_ok());
    }

    #[test]
    fn cow_overlay_round_trips_on_file_backed_disk() {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!(
            "pil-cow-state-{}-{:?}.img",
            std::process::id(),
            std::thread::current().id()
        ));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let _cleanup = Cleanup(path.clone());
        {
            let mut f = std::fs::File::create(&path).unwrap();
            f.write_all(&vec![0xaa; 512 * 16 * 63]).unwrap();
        }
        let mut src = dummy_machine();
        let mut disk = Disk::open_fixed(&path, true).unwrap();
        disk.write(3, &[0x77; 512]).unwrap();
        let rec = DiskRecord {
            slot: 2,
            origin: DiskOrigin::File("cow.img".into()),
            len: disk.byte_len(),
            fingerprint: disk.base_fingerprint().unwrap(),
            cylinders: disk.cylinders,
            heads: disk.heads,
            sectors: disk.sectors,
            sector_size: disk.sector_size,
            el_torito: None,
            overlay: disk.overlay_entries(),
        };
        src.disks.attach(0x80, disk).unwrap();
        let mut buf = Vec::new();
        save_machine(&mut src, &[rec], &mut buf).unwrap();

        let mut dst = dummy_machine();
        let mut fresh = Disk::open_fixed(&path, true).unwrap();
        fresh.write(4, &[0x22; 512]).unwrap();
        dst.disks.attach(0x80, fresh).unwrap();
        assert!(load_machine(&mut dst, &mut &buf[..buf.len() - 1], false).is_err());
        assert_eq!(dst.disks.read_sector(0x80, 4).unwrap(), vec![0x22; 512]);
        load_machine(&mut dst, &mut buf.as_slice(), false).unwrap();
        let restored = dst.disks.read_sector(0x80, 3).unwrap();
        assert_eq!(restored, vec![0x77; 512]);
        let untouched = dst.disks.read_sector(0x80, 4).unwrap();
        assert_eq!(untouched, vec![0xaa; 512]);
    }

    #[test]
    fn data_cdrom_can_be_inserted_swapped_and_ejected_on_load() {
        let make_iso = |tag: u8| {
            let mut iso = vec![0u8; 20 * 2048];
            iso[16 * 2048 + 1..16 * 2048 + 6].copy_from_slice(b"CD001");
            iso[19 * 2048] = tag;
            iso
        };
        let send_tur_and_sense = |m: &mut Machine<()>| -> (u8, u8, u8) {
            crate::ata::Ata::io(m, 0x176, false, false, 0xa0).unwrap();
            crate::ata::Ata::io(m, 0x174, false, false, 18).unwrap();
            crate::ata::Ata::io(m, 0x175, false, false, 0).unwrap();
            crate::ata::Ata::io(m, 0x177, false, false, 0xa0).unwrap();
            let tur = [0u16; 6];
            for w in tur {
                crate::ata::Ata::io(m, 0x170, false, true, w).unwrap();
            }
            let st = crate::ata::Ata::io(m, 0x177, true, false, 0).unwrap().unwrap() as u8;
            crate::ata::Ata::io(m, 0x174, false, false, 18).unwrap();
            crate::ata::Ata::io(m, 0x175, false, false, 0).unwrap();
            crate::ata::Ata::io(m, 0x177, false, false, 0xa0).unwrap();
            let cdb = [0x03, 0, 0, 0, 18, 0, 0, 0, 0, 0, 0, 0];
            for pair in cdb.chunks_exact(2) {
                let w = u16::from_le_bytes([pair[0], pair[1]]);
                crate::ata::Ata::io(m, 0x170, false, true, w).unwrap();
            }
            let mut sense = [0u8; 18];
            for chunk in sense.chunks_exact_mut(2) {
                let w = crate::ata::Ata::io(m, 0x170, true, true, 0).unwrap().unwrap();
                chunk.copy_from_slice(&w.to_le_bytes());
            }
            (st, sense[2], sense[12])
        };

        // 1. Save with empty tray (secondary ATAPI enabled).
        let mut empty_src = dummy_machine();
        empty_src.ata.enable_secondary();
        let mut empty_buf = Vec::new();
        save_machine(&mut empty_src, &[], &mut empty_buf).unwrap();

        // Insert a data CD into the empty-tray snapshot on load.
        let mut inserted = dummy_machine();
        inserted
            .disks
            .attach(0xe0, Disk::data_cdrom(make_iso(1)).unwrap())
            .unwrap();
        load_machine(&mut inserted, &mut empty_buf.as_slice(), false).unwrap();
        assert_eq!(send_tur_and_sense(&mut inserted), (0x41, 6, 0x28));

        // 2. Save with data CD #1 attached.
        let cd1 = Disk::data_cdrom(make_iso(1)).unwrap();
        let rec1 = DiskRecord {
            slot: 4,
            origin: DiskOrigin::File("cd1.iso".into()),
            len: cd1.byte_len(),
            fingerprint: cd1.base_fingerprint().unwrap(),
            cylinders: cd1.cylinders,
            heads: cd1.heads,
            sectors: cd1.sectors,
            sector_size: cd1.sector_size,
            el_torito: None,
            overlay: None,
        };
        let mut cd_src = dummy_machine();
        cd_src.ata.enable_secondary();
        cd_src.disks.attach(0xe0, cd1).unwrap();
        let mut cd_buf = Vec::new();
        save_machine(&mut cd_src, &[rec1], &mut cd_buf).unwrap();

        // Swap to CD #2 -> UNIT ATTENTION (6, 0x28).
        let mut swapped = dummy_machine();
        swapped
            .disks
            .attach(0xe0, Disk::data_cdrom(make_iso(2)).unwrap())
            .unwrap();
        load_machine(&mut swapped, &mut cd_buf.as_slice(), false).unwrap();
        assert_eq!(send_tur_and_sense(&mut swapped), (0x41, 6, 0x28));

        // Eject (no CD attached) -> NOT READY (2, 0x3a).
        let mut ejected = dummy_machine();
        load_machine(&mut ejected, &mut cd_buf.as_slice(), false).unwrap();
        assert_eq!(send_tur_and_sense(&mut ejected), (0x41, 2, 0x3a));
    }

    #[test]
    fn forced_load_clears_stale_overlay_when_base_changes() {
        use std::io::{Seek, SeekFrom, Write};
        let path = std::env::temp_dir().join(format!(
            "pil-force-clear-overlay-{}-{:?}.img",
            std::process::id(),
            std::thread::current().id()
        ));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let _cleanup = Cleanup(path.clone());
        std::fs::write(&path, vec![0x11; 512 * 16 * 63]).unwrap();

        let mut src = dummy_machine();
        let mut disk = Disk::open_fixed(&path, true).unwrap();
        disk.write(1, &[0xaa; 512]).unwrap();
        let rec = DiskRecord {
            slot: 2,
            origin: DiskOrigin::File("base.img".into()),
            len: disk.byte_len(),
            fingerprint: disk.base_fingerprint().unwrap(),
            cylinders: disk.cylinders,
            heads: disk.heads,
            sectors: disk.sectors,
            sector_size: disk.sector_size,
            el_torito: None,
            overlay: disk.overlay_entries(),
        };
        src.disks.attach(0x80, disk).unwrap();
        let mut buf = Vec::new();
        save_machine(&mut src, &[rec], &mut buf).unwrap();
        drop(src);

        // Modify base image sectors 0 and 1 so fingerprint changes.
        let mut f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        f.write_all(&[0x33; 512]).unwrap();
        f.seek(SeekFrom::Start(512)).unwrap();
        f.write_all(&[0x77; 512]).unwrap();
        drop(f);

        let mut dst = dummy_machine();
        dst.disks
            .attach(0x80, Disk::open_fixed(&path, true).unwrap())
            .unwrap();
        assert!(load_machine_with_report(&mut dst, &mut buf.as_slice(), false).is_err());

        let outcome = load_machine_with_report(&mut dst, &mut buf.as_slice(), true).unwrap();
        assert!(
            outcome
                .notes
                .iter()
                .any(|n| n.contains("1 stale overlay sector(s) cleared")),
            "{:?}",
            outcome.notes
        );
        assert_eq!(dst.disks.read_sector(0x80, 1).unwrap(), vec![0x77; 512]);
        assert!(dst
            .disks
            .get(0x80)
            .unwrap()
            .overlay_entries()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn folder_disk_refreshes_automatically_and_clears_stale_overlay() {
        use std::io::{Seek, SeekFrom, Write};
        let path = std::env::temp_dir().join(format!(
            "pil-folder-refresh-overlay-{}-{:?}.img",
            std::process::id(),
            std::thread::current().id()
        ));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let _cleanup = Cleanup(path.clone());
        std::fs::write(&path, vec![0x22; 512 * 16 * 63]).unwrap();

        let mut src = dummy_machine();
        let mut disk = Disk::open_fixed(&path, true).unwrap();
        disk.write(1, &[0xbb; 512]).unwrap();
        let rec = DiskRecord {
            slot: 2,
            origin: DiskOrigin::Folder("shared".into()),
            len: disk.byte_len(),
            fingerprint: disk.base_fingerprint().unwrap(),
            cylinders: disk.cylinders,
            heads: disk.heads,
            sectors: disk.sectors,
            sector_size: disk.sector_size,
            el_torito: None,
            overlay: disk.overlay_entries(),
        };
        src.disks.attach(0x80, disk).unwrap();
        let mut buf = Vec::new();
        save_machine(&mut src, &[rec], &mut buf).unwrap();
        drop(src);

        let mut f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        f.seek(SeekFrom::Start(512)).unwrap();
        f.write_all(&[0x55; 512]).unwrap();
        drop(f);

        let mut dst = dummy_machine();
        dst.disks
            .attach(0x80, Disk::open_fixed(&path, true).unwrap())
            .unwrap();
        let outcome = load_machine_with_report(&mut dst, &mut buf.as_slice(), false).unwrap();
        assert!(
            outcome
                .notes
                .iter()
                .any(|n| n.contains("refreshed from updated folder")
                    && n.contains("1 stale overlay sector(s) cleared")),
            "{:?}",
            outcome.notes
        );
        assert_eq!(dst.disks.read_sector(0x80, 1).unwrap(), vec![0x55; 512]);
        assert!(dst
            .disks
            .get(0x80)
            .unwrap()
            .overlay_entries()
            .unwrap()
            .is_empty());
    }
}
