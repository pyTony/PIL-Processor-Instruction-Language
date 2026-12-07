//! Portable CP/M 2.2 BDOS/BIOS host-folder runner refactored from `z80-cpm`,
//! executing guest programs on `Z80Cpu` (backed by `pil-ir`).
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::bus::{FlatMemory, Z80Bus};
use crate::console::{CpmConsole, MemoryConsole};
use crate::cpu::{CpuModel, Z80Cpu};

pub const TPA_START: u16 = 0x0100;
pub const BDOS_BASE: u16 = 0xfd00;
pub const BDOS_ENTRY: u16 = BDOS_BASE + 6;
pub const DPB_ADDR: u16 = BDOS_BASE + 0x80;
pub const ALV_ADDR: u16 = 0xff00;
pub const BIOS_BASE: u16 = 0xfe00;
pub const BIOS_IMPL: u16 = BIOS_BASE + 0x80;
const BIOS_ENTRIES: usize = 17;
const BIOS_END: u16 = BIOS_IMPL + BIOS_ENTRIES as u16;
const COMMAND_EXT: &str = "COM";
const CTRL_Z: u8 = 0x1a;

const DISK_SIZES: [(u64, u8, u8, u8, u8); 3] = [
    (4096, 5, 31, 1, 0xff),
    (8192, 6, 63, 3, 0xf0),
    (16384, 7, 127, 7, 0xc0),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    WarmBoot,
    ColdBoot,
    Halted,
    StepBudget,
    Interrupted,
}

#[derive(Clone, Debug)]
pub struct CpmRunSummary {
    pub reason: StopReason,
    pub instructions: u64,
    pub tstates: u64,
    pub elapsed_secs: f64,
    pub idle_secs: f64,
}

#[derive(Clone, Debug)]
struct SearchMatch {
    user: u8,
    name: [u8; 11],
    ex: u8,
    s2: u8,
    rc: u8,
}

#[derive(Clone, Debug)]
struct OpenFile {
    path: PathBuf,
}

pub struct CpmMachine {
    pub cpu: Z80Cpu,
    pub bus: FlatMemory,
    pub console: Box<dyn CpmConsole>,
    pub drives: [Option<PathBuf>; 16],
    pub current_drive: u8,
    pub user: u8,
    pub dma: u16,
    pub speed_mhz: Option<f64>,
    pub ref_mhz: f64,
    open_files: HashMap<u16, OpenFile>,
    search_results: Vec<SearchMatch>,
    search_index: usize,
    read_only_mask: u16,
    exm: u8,
    bls: u64,
    start_instant: Instant,
    z180_warned: bool,
}

impl Default for CpmMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl CpmMachine {
    pub fn new() -> Self {
        Self::with_console(Box::new(MemoryConsole::new()))
    }

    pub fn with_console(console: Box<dyn CpmConsole>) -> Self {
        let mut m = Self {
            cpu: Z80Cpu::new(),
            bus: FlatMemory::new(),
            console,
            drives: std::array::from_fn(|_| None),
            current_drive: 0,
            user: 0,
            dma: 0x0080,
            speed_mhz: None,
            ref_mhz: 4.0,
            open_files: HashMap::new(),
            search_results: Vec::new(),
            search_index: 0,
            read_only_mask: 0,
            exm: 1,
            bls: 4096,
            start_instant: Instant::now(),
            z180_warned: false,
        };
        m.init_vectors();
        m
    }

    /// Switch the emulated CPU model (`Z80` or `Z180`) and synchronize Z180 1 MiB MMU state.
    pub fn set_cpu_model(&mut self, model: CpuModel) {
        self.cpu.set_model(model);
        self.bus.set_z180_mmu(model == CpuModel::Z180);
        self.z180_warned = false;
    }

    pub fn output_bytes(&self) -> &[u8] {
        self.console
            .as_memory()
            .map(|c| c.output.as_slice())
            .unwrap_or(&[])
    }

    pub fn push_input(&mut self, bytes: &[u8]) {
        if let Some(mem) = self.console.as_memory_mut() {
            mem.input.extend(bytes.iter().copied());
        }
    }

    pub fn mount_drive(&mut self, drive: u8, path: impl AsRef<Path>) -> Result<(), String> {
        if drive >= 16 {
            return Err("drive index must be 0..15".into());
        }
        self.drives[drive as usize] = Some(path.as_ref().to_path_buf());
        self.refresh_disk_params();
        Ok(())
    }

    pub fn mount_disk_root(&mut self, root: impl AsRef<Path>) -> Result<(), String> {
        let root = root.as_ref();
        for idx in 0..16u8 {
            let letter = (b'A' + idx) as char;
            let candidate = root.join(letter.to_string());
            if candidate.is_dir() {
                self.drives[idx as usize] = Some(candidate);
            }
        }
        self.refresh_disk_params();
        Ok(())
    }

    pub fn select_drive(&mut self, drive: u8) -> bool {
        if usize::from(drive) < 16 && self.drives[usize::from(drive)].is_some() {
            self.current_drive = drive;
            self.bus.mem[4] = ((self.user & 0x0f) << 4) | (self.current_drive & 0x0f);
            true
        } else {
            false
        }
    }

    pub fn set_user(&mut self, user: u8) {
        self.user = user & 0x0f;
        self.bus.mem[4] = ((self.user & 0x0f) << 4) | (self.current_drive & 0x0f);
    }

    pub fn has_user_areas(&self, drive: u8) -> bool {
        self.drives
            .get(usize::from(drive))
            .and_then(|d| d.as_ref())
            .is_some_and(|base| base.join("0").is_dir())
    }

    pub fn drive_dir(&self, drive: u8, user: u8) -> Option<PathBuf> {
        let base = self.drives.get(usize::from(drive))?.as_ref()?;
        if base.join("0").is_dir() {
            Some(base.join((user & 0x0f).to_string()))
        } else {
            Some(base.clone())
        }
    }

    pub fn drive_files_outside_user_areas(&self) -> Vec<(char, Vec<String>)> {
        let mut out = Vec::new();
        for idx in 0..16u8 {
            if !self.has_user_areas(idx) {
                continue;
            }
            let Some(base) = self.drives[usize::from(idx)].as_ref() else {
                continue;
            };
            let Ok(entries) = fs::read_dir(base) else {
                continue;
            };
            let mut names: Vec<String> = entries
                .flatten()
                .filter(|e| e.path().is_file())
                .filter_map(|e| {
                    let s = e.file_name().to_str()?.to_string();
                    Self::host_name_to_fcb11(&s)?;
                    Some(s)
                })
                .collect();
            names.sort();
            if !names.is_empty() {
                out.push(((b'A' + idx) as char, names));
            }
        }
        out
    }

    fn init_vectors(&mut self) {
        self.bus.mem.fill(0);
        // 0x0000: JP BIOS WBOOT (BIOS_BASE + 3)
        let wboot = BIOS_BASE + 3;
        self.bus.mem[0] = 0xc3;
        self.bus.mem[1] = wboot as u8;
        self.bus.mem[2] = (wboot >> 8) as u8;
        self.bus.mem[3] = 0x00;
        self.bus.mem[4] = ((self.user & 0x0f) << 4) | (self.current_drive & 0x0f);
        // 0x0005: JP BDOS_ENTRY
        self.bus.mem[5] = 0xc3;
        self.bus.mem[6] = BDOS_ENTRY as u8;
        self.bus.mem[7] = (BDOS_ENTRY >> 8) as u8;
        // 0x0038: RET
        self.bus.mem[0x0038] = 0xc9;
        // BDOS area: RETs
        self.bus.mem[BDOS_BASE as usize..BDOS_BASE as usize + 0x100].fill(0xc9);
        for i in 0..BIOS_ENTRIES {
            let slot = BIOS_BASE as usize + 3 * i;
            let impl_addr = BIOS_IMPL + i as u16;
            self.bus.mem[slot] = 0xc3;
            self.bus.mem[slot + 1] = impl_addr as u8;
            self.bus.mem[slot + 2] = (impl_addr >> 8) as u8;
            self.bus.mem[impl_addr as usize] = 0xc9;
        }
        self.refresh_disk_params();
    }

    fn drive_file_sizes(&self, drive: u8) -> Vec<u64> {
        let Some(base) = self.drives.get(usize::from(drive)).and_then(|d| d.as_ref()) else {
            return Vec::new();
        };
        let dirs: Vec<PathBuf> = if self.has_user_areas(drive) {
            (0..16u8).map(|u| base.join(u.to_string())).collect()
        } else {
            vec![base.clone()]
        };
        let mut sizes = Vec::new();
        for d in dirs {
            let Ok(entries) = fs::read_dir(d) else {
                continue;
            };
            for e in entries.flatten() {
                if !e.path().is_file() {
                    continue;
                }
                if e.file_name()
                    .to_str()
                    .and_then(Self::host_name_to_fcb11)
                    .is_none()
                {
                    continue;
                }
                if let Ok(meta) = e.metadata() {
                    sizes.push(meta.len());
                }
            }
        }
        sizes
    }

    fn refresh_disk_params(&mut self) {
        let sizes = self.drive_file_sizes(self.current_drive);
        let mut chosen = DISK_SIZES[0];
        let mut used_blocks = 0u64;
        for spec in DISK_SIZES {
            let bls = spec.0;
            used_blocks = sizes.iter().map(|n| n.div_ceil(bls)).sum();
            chosen = spec;
            if used_blocks * 2 <= 2048 || bls == 16384 {
                break;
            }
        }
        let (bls, bsh, blm, exm, al0) = chosen;
        self.bls = bls;
        self.exm = exm;

        let dsm = 2047u16;
        let dpb = DPB_ADDR as usize;
        let write_u16 = |mem: &mut [u8], off: usize, v: u16| {
            mem[off] = v as u8;
            mem[off + 1] = (v >> 8) as u8;
        };
        write_u16(&mut self.bus.mem, dpb, 128);
        self.bus.mem[dpb + 2] = bsh;
        self.bus.mem[dpb + 3] = blm;
        self.bus.mem[dpb + 4] = exm;
        write_u16(&mut self.bus.mem, dpb + 5, dsm);
        write_u16(&mut self.bus.mem, dpb + 7, 1023);
        self.bus.mem[dpb + 9] = al0;
        self.bus.mem[dpb + 10] = 0xff;
        write_u16(&mut self.bus.mem, dpb + 11, 0);
        write_u16(&mut self.bus.mem, dpb + 13, 0);

        let dirblocks = 32768u64 / bls;
        let total = (dirblocks + used_blocks).min(2048) as usize;
        let alv = ALV_ADDR as usize;
        self.bus.mem[alv..alv + 256].fill(0);
        for b in 0..total {
            self.bus.mem[alv + (b >> 3)] |= 0x80 >> (b & 7);
        }
    }

    pub fn load_program(&mut self, bytes: &[u8], args: &str) -> Result<(), String> {
        if bytes.is_empty() || TPA_START as usize + bytes.len() > BDOS_BASE as usize {
            return Err("program does not fit in CP/M TPA".into());
        }
        self.cpu.reset();
        self.z180_warned = false;
        let z180 = self.cpu.model() == CpuModel::Z180;
        if z180 && !self.bus.z180_mmu_enabled() {
            self.bus.set_z180_mmu(true);
        }
        self.bus.reset_z180_mmu();
        self.open_files.clear();
        self.search_results.clear();
        self.dma = 0x0080;
        self.init_vectors();
        self.bus.load_at(TPA_START, bytes);
        self.setup_command_line(args);
        self.cpu.set_a(0);
        self.cpu.set_f(0);
        self.cpu.pc = TPA_START;
        self.cpu.set_sp(BDOS_BASE);
        // Warm-boot return address on stack (0x0000) so plain RET exits cleanly.
        let sp = self.cpu.sp().wrapping_sub(2);
        self.cpu.set_sp(sp);
        self.bus.write(sp, 0);
        self.bus.write(sp.wrapping_add(1), 0);
        Ok(())
    }

    pub fn load_host_command(&mut self, name_or_path: &str, args: &str) -> Result<(), String> {
        let direct = Path::new(name_or_path);
        if direct.is_file() {
            let bytes = fs::read(direct).map_err(|e| e.to_string())?;
            return self.load_program(&bytes, args);
        }
        let stem = name_or_path.to_ascii_uppercase();
        let filename = if stem.contains('.') {
            stem
        } else {
            format!("{stem}.{COMMAND_EXT}")
        };
        if let Some(dir) = self.drive_dir(self.current_drive, self.user) {
            if let Some(found) = find_case_insensitive(&dir, &filename) {
                let bytes = fs::read(found).map_err(|e| e.to_string())?;
                return self.load_program(&bytes, args);
            }
        }
        Err(format!("command not found: {name_or_path}"))
    }

    pub fn resolve_command_path(
        &self,
        cmd: &str,
        path_entries: &[String],
    ) -> Option<(PathBuf, u8, u8)> {
        let upper = cmd.to_ascii_uppercase();
        let (explicit_drive, rest) = if upper.len() >= 2 && upper.as_bytes()[1] == b':' {
            let d = upper.as_bytes()[0];
            if !(b'A'..=b'P').contains(&d) {
                return None;
            }
            (Some(d - b'A'), &upper[2..])
        } else {
            (None, upper.as_str())
        };
        let filename = if rest.contains('.') {
            rest.to_string()
        } else {
            format!("{rest}.{COMMAND_EXT}")
        };
        let start_drive = explicit_drive.unwrap_or(self.current_drive);
        if let Some(dir) = self.drive_dir(start_drive, self.user) {
            if let Some(found) = find_case_insensitive(&dir, &filename) {
                return Some((found, start_drive, self.user));
            }
        }
        if explicit_drive.is_some() {
            return None;
        }
        for entry in path_entries {
            let Some((drv, usr)) = parse_path_entry(entry, self.current_drive, self.user) else {
                continue;
            };
            if let Some(dir) = self.drive_dir(drv, usr) {
                if let Some(found) = find_case_insensitive(&dir, &filename) {
                    return Some((found, drv, usr));
                }
            }
        }
        None
    }

    fn setup_command_line(&mut self, args: &str) {
        let trimmed = args.trim();
        let tail = if trimmed.is_empty() {
            String::new()
        } else {
            format!(" {trimmed}")
        };
        let bytes = tail.as_bytes();
        let len = bytes.len().min(126);
        self.bus.mem[0x0080] = len as u8;
        for (i, &b) in bytes[..len].iter().enumerate() {
            self.bus.mem[0x0081 + i] = b.to_ascii_uppercase();
        }
        self.bus.mem[0x0081 + len] = 0;

        let mut parts = trimmed.split_whitespace();
        let fcb1 = parts.next().unwrap_or("");
        let fcb2 = parts.next().unwrap_or("");
        self.write_parsed_fcb(0x005c, fcb1);
        self.write_parsed_fcb(0x006c, fcb2);
        self.bus.mem[0x007c..0x0080].fill(0);
    }

    pub fn parse_fcb_bytes(spec: &str) -> [u8; 12] {
        let mut out = [b' '; 12];
        out[0] = 0;
        if spec.is_empty() {
            return out;
        }
        let upper = spec.to_ascii_uppercase();
        let (drive, rest) = if upper.len() >= 2 && upper.as_bytes()[1] == b':' {
            let d = upper.as_bytes()[0];
            let idx = if (b'A'..=b'P').contains(&d) {
                d - b'A' + 1
            } else {
                0
            };
            (idx, &upper[2..])
        } else {
            (0, upper.as_str())
        };
        out[0] = drive;
        let (name, ext) = match rest.split_once('.') {
            Some((n, e)) => (n, e),
            None => (rest, ""),
        };
        Self::fill_fcb_field(&mut out[1..9], name);
        Self::fill_fcb_field(&mut out[9..12], ext);
        out
    }

    pub fn write_parsed_fcb(&mut self, addr: usize, spec: &str) {
        self.bus.mem[addr..addr + 16].fill(0);
        let parsed = Self::parse_fcb_bytes(spec);
        self.bus.mem[addr..addr + 12].copy_from_slice(&parsed);
    }

    fn fill_fcb_field(dst: &mut [u8], src: &str) {
        for (i, &b) in src.as_bytes().iter().take(dst.len()).enumerate() {
            if b == b'*' {
                for slot in &mut dst[i..] {
                    *slot = b'?';
                }
                break;
            }
            dst[i] = b;
        }
    }

    pub fn run(&mut self, max_steps: u64) -> CpmRunSummary {
        let mut instructions = 0u64;
        let start_tstates = self.cpu.tstates;
        let started = Instant::now();
        self.console.reset_idle();
        let mut reason = StopReason::StepBudget;

        while instructions < max_steps {
            if (instructions & 0x0fff) == 0 {
                if self.console.take_quit() {
                    reason = StopReason::Interrupted;
                    break;
                }
                if let Some(mhz) = self.speed_mhz {
                    if mhz > 0.0 {
                        let sim_secs =
                            (self.cpu.tstates - start_tstates) as f64 / (mhz * 1_000_000.0);
                        let active_secs =
                            (started.elapsed().as_secs_f64() - self.console.idle_secs()).max(0.0);
                        let ahead = sim_secs - active_secs;
                        if ahead > 0.002 {
                            std::thread::sleep(Duration::from_secs_f64(ahead.min(0.05)));
                        }
                    }
                }
            }

            let pc = self.cpu.pc;
            if pc == 0x0000 || pc == BIOS_BASE + 3 || pc == BIOS_IMPL + 1 {
                reason = StopReason::WarmBoot;
                break;
            }
            if pc == BIOS_BASE || pc == BIOS_IMPL {
                reason = StopReason::ColdBoot;
                break;
            }
            if pc == BDOS_ENTRY {
                if let Some(stop) = self.handle_bdos() {
                    reason = stop;
                    break;
                }
            } else if (BIOS_IMPL..BIOS_END).contains(&pc) {
                let entry = (pc - BIOS_IMPL) as u8;
                if let Some(stop) = self.handle_bios(entry) {
                    reason = stop;
                    break;
                }
            }
            self.cpu.step(&mut self.bus);
            if !self.z180_warned && self.cpu.model() == CpuModel::Z80 {
                if let Some((addr, op)) = self.cpu.first_z180_op {
                    self.z180_warned = true;
                    let imm = self.bus.read(addr.wrapping_add(2));
                    let name = Z80Cpu::z180_ed_mnemonic(op, imm);
                    let msg = format!(
                        "\r\n[{addr:04X}: {name} is a Z180 instruction; this is a Z80. Run Z180 programs with --cpu z180 (or CPU Z180)]\r\n"
                    );
                    self.console.write_str(&msg);
                }
            }
            instructions += 1;
            if self.cpu.halted {
                reason = StopReason::Halted;
                break;
            }
        }

        self.console.flush();
        CpmRunSummary {
            reason,
            instructions,
            tstates: self.cpu.tstates - start_tstates,
            elapsed_secs: started.elapsed().as_secs_f64(),
            idle_secs: self.console.idle_secs(),
        }
    }

    fn emit_char(&mut self, ch: u8) {
        self.console.write_byte(ch);
    }

    fn read_key(&mut self) -> u8 {
        self.console.read_byte().unwrap_or(CTRL_Z)
    }

    fn handle_bios(&mut self, entry: u8) -> Option<StopReason> {
        match entry {
            0 => return Some(StopReason::ColdBoot),
            1 => return Some(StopReason::WarmBoot),
            2 => {
                let avail = if self.console.has_input() { 0xff } else { 0x00 };
                self.cpu.set_a(avail);
            }
            3 => {
                let ch = self.read_key();
                if self.console.take_quit() {
                    return Some(StopReason::Interrupted);
                }
                self.cpu.set_a(ch);
            }
            4 => {
                let ch = self.cpu.c();
                self.emit_char(ch);
                self.console.flush();
            }
            5 | 6 => {}
            7 => self.cpu.set_a(CTRL_Z),
            8..=11 => self.cpu.set_hl(0),
            12 => self.dma = self.cpu.bc(),
            13 | 14 => self.cpu.set_a(1),
            15 => self.cpu.set_a(0xff),
            16 => self.cpu.set_hl(self.cpu.bc()),
            _ => self.cpu.set_a(0),
        }
        None
    }

    fn set_ret(&mut self, v: u16) {
        self.cpu.set_hl(v);
        self.cpu.set_a(v as u8);
        self.cpu.set_b((v >> 8) as u8);
    }

    fn handle_bdos(&mut self) -> Option<StopReason> {
        let func = self.cpu.c();
        let de = self.cpu.de();
        let e = self.cpu.e();
        match func {
            0 => return Some(StopReason::WarmBoot),
            1 => {
                let ch = self.read_key();
                if self.console.take_quit() {
                    return Some(StopReason::Interrupted);
                }
                if ch != CTRL_Z {
                    self.emit_char(ch);
                    self.console.flush();
                }
                self.set_ret(u16::from(ch));
            }
            2 => {
                self.emit_char(e);
                self.console.flush();
            }
            3 => self.set_ret(u16::from(CTRL_Z)),
            4 | 5 => {}
            6 => {
                if e == 0xff {
                    let ch = if self.console.has_input() {
                        self.console.read_byte().unwrap_or(0)
                    } else {
                        0
                    };
                    if self.console.take_quit() {
                        return Some(StopReason::Interrupted);
                    }
                    self.set_ret(u16::from(ch));
                } else if e == 0xfe {
                    let status: u8 = if self.console.has_input() { 0xff } else { 0x00 };
                    self.set_ret(u16::from(status));
                } else {
                    self.emit_char(e);
                    self.console.flush();
                }
            }
            7 => self.set_ret(u16::from(self.bus.mem[3])),
            8 => {
                self.bus.mem[3] = e;
            }
            9 => {
                let mut addr = de;
                for _ in 0..65535 {
                    let b = self.bus.read(addr);
                    if b == b'$' {
                        break;
                    }
                    self.emit_char(b);
                    addr = addr.wrapping_add(1);
                }
                self.console.flush();
            }
            10 => {
                let max_len = usize::from(self.bus.read(de));
                let line = self.console.read_line(max_len, true);
                if self.console.take_quit() {
                    return Some(StopReason::Interrupted);
                }
                let buf = line.unwrap_or_default();
                let n = buf.len().min(max_len);
                self.bus.write(de.wrapping_add(1), n as u8);
                for (i, &b) in buf[..n].iter().enumerate() {
                    self.bus.write(de.wrapping_add(2 + i as u16), b);
                }
            }
            11 => {
                let status: u8 = if self.console.has_input() { 0xff } else { 0x00 };
                self.set_ret(u16::from(status));
            }
            12 => self.set_ret(0x0022),
            13 => {
                self.current_drive = 0;
                self.dma = 0x0080;
                self.read_only_mask = 0;
                self.bus.mem[4] = (self.user << 4) | self.current_drive;
                self.set_ret(0);
            }
            14 => {
                if self.select_drive(e) {
                    self.set_ret(0);
                } else {
                    self.set_ret(0xff);
                }
            }
            15 => self.bdos_open(de),
            16 => self.bdos_close(de),
            17 => self.bdos_search_first(de),
            18 => self.bdos_search_next(),
            19 => self.bdos_delete(de),
            20 => self.bdos_read_seq(de),
            21 => self.bdos_write_seq(de),
            22 => self.bdos_make(de),
            23 => self.bdos_rename(de),
            24 => {
                let mut vec_mask = 0u16;
                for (i, d) in self.drives.iter().enumerate() {
                    if d.is_some() {
                        vec_mask |= 1 << i;
                    }
                }
                self.set_ret(vec_mask);
            }
            25 => self.set_ret(u16::from(self.current_drive)),
            26 => {
                self.dma = de;
            }
            27 => {
                self.refresh_disk_params();
                self.set_ret(ALV_ADDR);
            }
            28 => {
                self.read_only_mask |= 1 << self.current_drive;
                self.set_ret(0);
            }
            29 => self.set_ret(self.read_only_mask),
            30 => self.set_ret(0),
            31 => {
                self.refresh_disk_params();
                self.set_ret(DPB_ADDR);
            }
            32 => {
                if e == 0xff {
                    self.set_ret(u16::from(self.user));
                } else {
                    self.set_user(e);
                    self.set_ret(0);
                }
            }
            33 => self.bdos_read_rand(de),
            34 | 40 => self.bdos_write_rand(de),
            35 => self.bdos_file_size(de),
            36 => self.bdos_set_rand(de),
            37 => {
                self.read_only_mask &= !de;
                self.set_ret(0);
            }
            45 | 48 => self.set_ret(0),
            230 => {
                self.console.set_mask(e);
            }
            248 => {
                let now_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u32;
                let elapsed_ms = self.start_instant.elapsed().as_millis() as u32;
                let ticks = now_ms ^ elapsed_ms.wrapping_mul(0);
                self.cpu.set_de((ticks >> 16) as u16);
                self.set_ret(ticks as u16);
            }
            249 => {
                let d = self.bus.read(de);
                if !(1..=16).contains(&d) {
                    self.set_ret(0xff);
                } else {
                    let idx = d - 1;
                    if self.drives[usize::from(idx)].is_some() {
                        self.set_ret(0);
                    } else if let Some((first_idx, first_path)) = self
                        .drives
                        .iter()
                        .enumerate()
                        .find_map(|(i, p)| p.as_ref().map(|path| (i as u8, path.clone())))
                    {
                        let letter = (b'A' + idx) as char;
                        if let Some(parent) = first_path.parent() {
                            let new_path = parent.join(letter.to_string());
                            let target = if self.has_user_areas(first_idx) {
                                new_path.join("0")
                            } else {
                                new_path.clone()
                            };
                            if fs::create_dir_all(&target).is_ok() {
                                self.drives[usize::from(idx)] = Some(new_path);
                                self.set_ret(0);
                            } else {
                                self.set_ret(0xff);
                            }
                        } else {
                            self.set_ret(0xff);
                        }
                    } else {
                        self.set_ret(0xff);
                    }
                }
            }
            250 => self.set_ret(if cfg!(windows) { 0 } else { 2 }),
            251 => self.set_ret(0x64),
            252 => self.set_ret(0x10),
            253 => self.set_ret(0xf500),
            _ => self.set_ret(0),
        }
        None
    }

    pub fn fcb_drive_and_pattern(&self, fcb: u16) -> (u8, [u8; 11]) {
        let dr = self.bus.mem[fcb as usize];
        let drive = if dr == 0 || dr == 0x3f {
            self.current_drive
        } else {
            (dr - 1) & 0x0f
        };
        let mut pat = [b' '; 11];
        for (i, slot) in pat.iter_mut().enumerate() {
            *slot = (self.bus.mem[fcb.wrapping_add(1 + i as u16) as usize] & 0x7f)
                .to_ascii_uppercase();
        }
        (drive, pat)
    }

    pub fn fcb_host_name(pat: &[u8; 11]) -> String {
        let name = String::from_utf8_lossy(&pat[0..8]).trim_end().to_string();
        let ext = String::from_utf8_lossy(&pat[8..11]).trim_end().to_string();
        if ext.is_empty() {
            name.to_ascii_lowercase()
        } else {
            format!("{name}.{ext}").to_ascii_lowercase()
        }
    }

    pub fn fcb_match(pat: &[u8; 11], cand: &[u8; 11]) -> bool {
        pat.iter()
            .zip(cand.iter())
            .all(|(&p, &c)| p == b'?' || p == c)
    }

    pub fn host_name_to_fcb11(file_name: &str) -> Option<[u8; 11]> {
        let upper = file_name.to_ascii_uppercase();
        let (stem, ext) = match upper.split_once('.') {
            Some((s, e)) => {
                if e.contains('.') {
                    return None;
                }
                (s, e)
            }
            None => (upper.as_str(), ""),
        };
        if stem.is_empty() || stem.len() > 8 || ext.len() > 3 {
            return None;
        }
        let bad = |b: u8| {
            b < 0x20
                || b"<>,;:=?*[]|/\\\" ".contains(&b)
        };
        if stem.bytes().any(bad) || ext.bytes().any(bad) {
            return None;
        }
        let mut out = [b' '; 11];
        out[..stem.len()].copy_from_slice(stem.as_bytes());
        out[8..8 + ext.len()].copy_from_slice(ext.as_bytes());
        Some(out)
    }

    pub fn list_files(&self, drive: u8, user: u8, pat: &[u8; 11]) -> Vec<(String, u64)> {
        let Some(dir) = self.drive_dir(drive, user) else {
            return Vec::new();
        };
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut found: Vec<(String, u64)> = entries
            .flatten()
            .filter(|e| e.path().is_file())
            .filter_map(|e| {
                let raw = e.file_name().to_str()?.to_string();
                let fcb11 = Self::host_name_to_fcb11(&raw)?;
                if !Self::fcb_match(pat, &fcb11) {
                    return None;
                }
                let size = e.metadata().ok().map(|m| m.len()).unwrap_or(0);
                Some((raw.to_ascii_uppercase(), size))
            })
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }

    fn resolve_existing_file(&self, fcb: u16) -> Option<PathBuf> {
        let (drive, pat) = self.fcb_drive_and_pattern(fcb);
        if pat.contains(&b'?') {
            return None;
        }
        let dir = self.drive_dir(drive, self.user)?;
        let wanted = Self::fcb_host_name(&pat);
        find_case_insensitive(&dir, &wanted)
    }

    fn fcb_pos(&self, fcb: u16) -> u64 {
        let ex = u64::from(self.bus.mem[fcb.wrapping_add(12) as usize] & 0x1f);
        let s2 = u64::from(self.bus.mem[fcb.wrapping_add(14) as usize] & 0x3f);
        let cr = u64::from(self.bus.mem[fcb.wrapping_add(32) as usize]);
        ((s2 << 12) | (ex << 7) | cr) * 128
    }

    fn set_fcb_pos(&mut self, fcb: u16, rec: u64) {
        self.bus.write(fcb.wrapping_add(32), (rec & 0x7f) as u8);
        self.bus
            .write(fcb.wrapping_add(12), ((rec >> 7) & 0x1f) as u8);
        self.bus
            .write(fcb.wrapping_add(14), ((rec >> 12) & 0x3f) as u8);
    }

    fn fcb_rand_rec(&self, fcb: u16) -> u64 {
        let r0 = u64::from(self.bus.mem[fcb.wrapping_add(33) as usize]);
        let r1 = u64::from(self.bus.mem[fcb.wrapping_add(34) as usize]);
        let r2 = u64::from(self.bus.mem[fcb.wrapping_add(35) as usize]);
        r0 | (r1 << 8) | (r2 << 16)
    }

    fn bdos_open(&mut self, fcb: u16) {
        if let Some(path) = self.resolve_existing_file(fcb) {
            let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let recs = size.div_ceil(128).min(128) as u8;
            self.open_files.insert(fcb, OpenFile { path });
            self.bus.write(fcb.wrapping_add(12), 0);
            self.bus.write(fcb.wrapping_add(13), 0);
            self.bus.write(fcb.wrapping_add(14), 0);
            self.bus.write(fcb.wrapping_add(15), recs);
            self.bus.write(fcb.wrapping_add(32), 0);
            self.set_ret(0);
        } else {
            self.set_ret(0xff);
        }
    }

    fn bdos_make(&mut self, fcb: u16) {
        let (drive, pat) = self.fcb_drive_and_pattern(fcb);
        if pat.contains(&b'?') {
            self.set_ret(0xff);
            return;
        }
        let Some(dir) = self.drive_dir(drive, self.user) else {
            self.set_ret(0xff);
            return;
        };
        let _ = fs::create_dir_all(&dir);
        let name = Self::fcb_host_name(&pat);
        let path = find_case_insensitive(&dir, &name).unwrap_or_else(|| dir.join(&name));
        if File::create(&path).is_ok() {
            self.open_files.insert(fcb, OpenFile { path });
            self.bus.write(fcb.wrapping_add(12), 0);
            self.bus.write(fcb.wrapping_add(14), 0);
            self.bus.write(fcb.wrapping_add(15), 0);
            self.bus.write(fcb.wrapping_add(32), 0);
            self.set_ret(0);
        } else {
            self.set_ret(0xff);
        }
    }

    fn bdos_close(&mut self, fcb: u16) {
        self.open_files.remove(&fcb);
        self.set_ret(0);
    }

    fn bdos_read_seq(&mut self, fcb: u16) {
        let pos = self.fcb_pos(fcb);
        let code = self.read_record_at(fcb, pos);
        if code == 0 {
            self.set_fcb_pos(fcb, pos / 128 + 1);
        }
        self.set_ret(u16::from(code));
    }

    fn bdos_write_seq(&mut self, fcb: u16) {
        let pos = self.fcb_pos(fcb);
        let code = self.write_record_at(fcb, pos);
        if code == 0 {
            self.set_fcb_pos(fcb, pos / 128 + 1);
        }
        self.set_ret(u16::from(code));
    }

    fn bdos_read_rand(&mut self, fcb: u16) {
        let rec = self.fcb_rand_rec(fcb);
        self.set_fcb_pos(fcb, rec);
        let code = self.read_record_at(fcb, rec * 128);
        self.set_ret(u16::from(code));
    }

    fn bdos_write_rand(&mut self, fcb: u16) {
        let rec = self.fcb_rand_rec(fcb);
        self.set_fcb_pos(fcb, rec);
        let code = self.write_record_at(fcb, rec * 128);
        self.set_ret(u16::from(code));
    }

    fn read_record_at(&mut self, fcb: u16, offset: u64) -> u8 {
        let path = match self.open_files.get(&fcb) {
            Some(entry) => entry.path.clone(),
            None => match self.resolve_existing_file(fcb) {
                Some(p) => {
                    self.open_files.insert(fcb, OpenFile { path: p.clone() });
                    p
                }
                None => return 1,
            },
        };
        let Ok(mut f) = File::open(&path) else {
            return 1;
        };
        if f.seek(SeekFrom::Start(offset)).is_err() {
            return 1;
        }
        let mut buf = [CTRL_Z; 128];
        let mut n = 0usize;
        while n < 128 {
            match f.read(&mut buf[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(_) => return 1,
            }
        }
        if n == 0 {
            return 1;
        }
        for (i, &b) in buf.iter().enumerate() {
            self.bus.write(self.dma.wrapping_add(i as u16), b);
        }
        0
    }

    fn write_record_at(&mut self, fcb: u16, offset: u64) -> u8 {
        let path = match self.open_files.get(&fcb) {
            Some(entry) => entry.path.clone(),
            None => match self.resolve_existing_file(fcb) {
                Some(p) => {
                    self.open_files.insert(fcb, OpenFile { path: p.clone() });
                    p
                }
                None => return 1,
            },
        };
        let Ok(mut f) = OpenOptions::new().write(true).create(true).open(&path) else {
            return 1;
        };
        if f.seek(SeekFrom::Start(offset)).is_err() {
            return 1;
        }
        let mut buf = [0u8; 128];
        for (i, slot) in buf.iter_mut().enumerate() {
            *slot = self.bus.read(self.dma.wrapping_add(i as u16));
        }
        if f.write_all(&buf).is_err() {
            return 1;
        }
        0
    }

    fn bdos_file_size(&mut self, fcb: u16) {
        let recs = self
            .resolve_existing_file(fcb)
            .and_then(|p| fs::metadata(p).ok())
            .map(|m| m.len().div_ceil(128))
            .unwrap_or(0);
        self.bus.write(fcb.wrapping_add(33), (recs & 0xff) as u8);
        self.bus
            .write(fcb.wrapping_add(34), ((recs >> 8) & 0xff) as u8);
        self.bus
            .write(fcb.wrapping_add(35), ((recs >> 16) & 0xff) as u8);
    }

    fn bdos_set_rand(&mut self, fcb: u16) {
        let rec = self.fcb_pos(fcb) / 128;
        self.bus.write(fcb.wrapping_add(33), (rec & 0xff) as u8);
        self.bus
            .write(fcb.wrapping_add(34), ((rec >> 8) & 0xff) as u8);
        self.bus
            .write(fcb.wrapping_add(35), ((rec >> 16) & 0xff) as u8);
    }

    pub fn delete_matching(&self, drive: u8, user: u8, pat: &[u8; 11]) -> usize {
        let Some(dir) = self.drive_dir(drive, user) else {
            return 0;
        };
        let Ok(entries) = fs::read_dir(&dir) else {
            return 0;
        };
        let mut count = 0usize;
        for entry in entries.flatten() {
            if !entry.path().is_file() {
                continue;
            }
            if let Some(name) = entry.file_name().to_str().and_then(Self::host_name_to_fcb11) {
                if Self::fcb_match(pat, &name) && fs::remove_file(entry.path()).is_ok() {
                    count += 1;
                }
            }
        }
        count
    }

    fn bdos_delete(&mut self, fcb: u16) {
        let (drive, pat) = self.fcb_drive_and_pattern(fcb);
        let count = self.delete_matching(drive, self.user, &pat);
        self.set_ret(if count > 0 { 0 } else { 0xff });
    }

    fn bdos_rename(&mut self, fcb: u16) {
        let (drive, old_pat) = self.fcb_drive_and_pattern(fcb);
        let mut new_pat = [b' '; 11];
        for (i, slot) in new_pat.iter_mut().enumerate() {
            *slot = (self.bus.read(fcb.wrapping_add(17 + i as u16)) & 0x7f).to_ascii_uppercase();
        }
        let Some(dir) = self.drive_dir(drive, self.user) else {
            self.set_ret(0xff);
            return;
        };
        let Some(src) = find_case_insensitive(&dir, &Self::fcb_host_name(&old_pat)) else {
            self.set_ret(0xff);
            return;
        };
        let dst = dir.join(Self::fcb_host_name(&new_pat));
        self.set_ret(if fs::rename(src, dst).is_ok() { 0 } else { 0xff });
    }

    fn bdos_search_first(&mut self, fcb: u16) {
        let dr = self.bus.mem[fcb as usize];
        let all_extents = dr == 0x3f || self.bus.mem[fcb.wrapping_add(12) as usize] == b'?';
        let (drive, pat) = self.fcb_drive_and_pattern(fcb);
        self.search_results.clear();
        self.search_index = 0;

        let users: Vec<u8> = if dr == 0x3f && self.has_user_areas(drive) {
            (0..16u8).collect()
        } else {
            vec![self.user]
        };

        let ext_records = u64::from(self.exm + 1) * 128;
        for u in users {
            let Some(dir) = self.drive_dir(drive, u) else {
                continue;
            };
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            let mut raw: Vec<([u8; 11], u64)> = entries
                .flatten()
                .filter(|e| e.path().is_file())
                .filter_map(|e| {
                    let name = e.file_name().to_str().and_then(Self::host_name_to_fcb11)?;
                    if !Self::fcb_match(&pat, &name) {
                        return None;
                    }
                    let size = e.metadata().ok().map(|m| m.len()).unwrap_or(0);
                    Some((name, size))
                })
                .collect();
            raw.sort_by_key(|(n, _)| *n);
            for (name, size_bytes) in raw {
                let total_recs = size_bytes.div_ceil(128);
                if total_recs == 0 {
                    self.search_results.push(SearchMatch {
                        user: u,
                        name,
                        ex: 0,
                        s2: 0,
                        rc: 0,
                    });
                    continue;
                }
                let n_ext = if all_extents {
                    total_recs.div_ceil(ext_records)
                } else {
                    1
                };
                for idx in 0..n_ext {
                    let ext_num = idx * u64::from(self.exm + 1);
                    let rem = total_recs - idx * ext_records;
                    let used_in_dir = rem.min(ext_records);
                    let extra_ex = (used_in_dir.saturating_sub(1)) / 128;
                    let ex = ((ext_num + extra_ex) & 0x1f) as u8;
                    let s2 = (((ext_num + extra_ex) >> 5) & 0x3f) as u8;
                    let rc = if used_in_dir > 128 {
                        (used_in_dir - extra_ex * 128).min(128) as u8
                    } else {
                        used_in_dir as u8
                    };
                    self.search_results.push(SearchMatch {
                        user: u,
                        name,
                        ex,
                        s2,
                        rc,
                    });
                }
            }
        }
        self.bdos_search_next();
    }

    fn bdos_search_next(&mut self) {
        let Some(m) = self.search_results.get(self.search_index).cloned() else {
            self.set_ret(0xff);
            return;
        };
        self.search_index += 1;
        let base = self.dma;
        for i in 0..32u16 {
            self.bus.write(base.wrapping_add(i), 0);
        }
        self.bus.write(base, m.user & 0x0f);
        for (i, &b) in m.name.iter().enumerate() {
            self.bus.write(base.wrapping_add(1 + i as u16), b);
        }
        self.bus.write(base.wrapping_add(12), m.ex);
        self.bus.write(base.wrapping_add(14), m.s2);
        self.bus.write(base.wrapping_add(15), m.rc);
        self.set_ret(0);
    }
}

pub fn find_case_insensitive(dir: &Path, target: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        if let Some(name) = entry.file_name().to_str() {
            if name.eq_ignore_ascii_case(target) {
                return Some(entry.path());
            }
        }
    }
    None
}

pub fn parse_path_entry(entry: &str, cur_drive: u8, cur_user: u8) -> Option<(u8, u8)> {
    let s = entry.trim().trim_end_matches(':').to_ascii_uppercase();
    if s.is_empty() {
        return None;
    }
    let mut chars = s.chars();
    let first = chars.next()?;
    let (drv, rest) = if first == '$' {
        (cur_drive, chars.as_str())
    } else if ('A'..='P').contains(&first) {
        (first as u8 - b'A', chars.as_str())
    } else if first.is_ascii_digit() {
        (cur_drive, s.as_str())
    } else {
        return None;
    };
    let usr = if rest.is_empty() || rest == "$" {
        cur_user
    } else {
        let u: u8 = rest.parse().ok()?;
        if u >= 16 {
            return None;
        }
        u
    };
    Some((drv, usr))
}
