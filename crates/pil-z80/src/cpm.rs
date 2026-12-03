//! Portable CP/M 2.2 BDOS/BIOS host-folder runner refactored from `z80-cpm`,
//! executing guest programs on `Z80Cpu` (backed by `pil-ir`).
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::bus::{FlatMemory, Z80Bus};
use crate::cpu::Z80Cpu;

pub const TPA_START: u16 = 0x0100;
pub const BDOS_BASE: u16 = 0xec00;
pub const BDOS_ENTRY: u16 = BDOS_BASE + 6;
pub const DPB_ADDR: u16 = BDOS_BASE + 0x80;
pub const ALV_ADDR: u16 = 0xff00;
pub const BIOS_BASE: u16 = 0xfe00;
pub const BIOS_IMPL: u16 = BIOS_BASE + 0x80;
const BIOS_ENTRIES: usize = 17;
const BIOS_END: u16 = BIOS_IMPL + BIOS_ENTRIES as u16;
const COMMAND_EXT: &str = "COM";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopReason {
    WarmBoot,
    Halted,
    StepBudget,
}

#[derive(Clone, Debug)]
pub struct CpmRunSummary {
    pub reason: StopReason,
    pub instructions: u64,
    pub tstates: u64,
}

#[derive(Clone, Debug)]
struct SearchMatch {
    drive: u8,
    name: [u8; 11],
    size_bytes: u64,
}

#[derive(Clone, Debug)]
struct OpenFile {
    path: PathBuf,
}

pub struct CpmMachine {
    pub cpu: Z80Cpu,
    pub bus: FlatMemory,
    pub drives: [Option<PathBuf>; 16],
    pub current_drive: u8,
    pub user: u8,
    pub dma: u16,
    pub output: Vec<u8>,
    pub input: VecDeque<u8>,
    stream_stdout: bool,
    open_files: HashMap<u16, OpenFile>,
    search_results: Vec<SearchMatch>,
    search_index: usize,
    read_only_mask: u16,
}

impl Default for CpmMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl CpmMachine {
    pub fn new() -> Self {
        let mut m = Self {
            cpu: Z80Cpu::new(),
            bus: FlatMemory::new(),
            drives: std::array::from_fn(|_| None),
            current_drive: 0,
            user: 0,
            dma: 0x0080,
            output: Vec::new(),
            input: VecDeque::new(),
            stream_stdout: false,
            open_files: HashMap::new(),
            search_results: Vec::new(),
            search_index: 0,
            read_only_mask: 0,
        };
        m.init_vectors();
        m
    }

    pub fn set_stream_stdout(&mut self, enabled: bool) {
        self.stream_stdout = enabled;
    }

    pub fn mount_drive(&mut self, drive: u8, path: impl AsRef<Path>) -> Result<(), String> {
        if drive >= 16 {
            return Err("drive index must be 0..15".into());
        }
        self.drives[drive as usize] = Some(path.as_ref().to_path_buf());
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
        Ok(())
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
        self.bus.mem[BDOS_ENTRY as usize] = 0xc9; // RET
        for i in 0..BIOS_ENTRIES {
            let slot = BIOS_BASE as usize + 3 * i;
            let impl_addr = BIOS_IMPL + i as u16;
            self.bus.mem[slot] = 0xc3;
            self.bus.mem[slot + 1] = impl_addr as u8;
            self.bus.mem[slot + 2] = (impl_addr >> 8) as u8;
            self.bus.mem[impl_addr as usize] = 0xc9;
        }
        // Basic DPB at DPB_ADDR (8 MB disk geometry).
        let dpb = DPB_ADDR as usize;
        let write_u16 = |mem: &mut [u8], off: usize, v: u16| {
            mem[off] = v as u8;
            mem[off + 1] = (v >> 8) as u8;
        };
        write_u16(&mut self.bus.mem, dpb, 128); // SPT
        self.bus.mem[dpb + 2] = 5; // BSH (4K block)
        self.bus.mem[dpb + 3] = 31; // BLM
        self.bus.mem[dpb + 4] = 1; // EXM
        write_u16(&mut self.bus.mem, dpb + 5, 2047); // DSM
        write_u16(&mut self.bus.mem, dpb + 7, 1023); // DRM
        self.bus.mem[dpb + 9] = 0xff; // AL0
        self.bus.mem[dpb + 10] = 0xff; // AL1
        write_u16(&mut self.bus.mem, dpb + 11, 0); // CKS
        write_u16(&mut self.bus.mem, dpb + 13, 0); // OFF
    }

    pub fn load_program(&mut self, bytes: &[u8], args: &str) -> Result<(), String> {
        if bytes.is_empty() || TPA_START as usize + bytes.len() > BDOS_BASE as usize {
            return Err("program does not fit in CP/M TPA".into());
        }
        self.cpu.reset();
        self.open_files.clear();
        self.search_results.clear();
        self.dma = 0x0080;
        self.init_vectors();
        self.bus.load_at(TPA_START, bytes);
        self.setup_command_line(args);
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
    }

    fn write_parsed_fcb(&mut self, addr: usize, spec: &str) {
        self.bus.mem[addr..addr + 36].fill(0);
        self.bus.mem[addr + 1..addr + 12].fill(b' ');
        if spec.is_empty() {
            return;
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
        self.bus.mem[addr] = drive;
        let (name, ext) = match rest.split_once('.') {
            Some((n, e)) => (n, e),
            None => (rest, ""),
        };
        Self::fill_fcb_field(&mut self.bus.mem[addr + 1..addr + 9], name);
        Self::fill_fcb_field(&mut self.bus.mem[addr + 9..addr + 12], ext);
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
        while instructions < max_steps {
            let pc = self.cpu.pc;
            if pc == 0x0000 || pc == BIOS_BASE + 3 || pc == BIOS_IMPL + 1 {
                return CpmRunSummary {
                    reason: StopReason::WarmBoot,
                    instructions,
                    tstates: self.cpu.tstates,
                };
            }
            if pc == BDOS_ENTRY {
                if self.handle_bdos() {
                    return CpmRunSummary {
                        reason: StopReason::WarmBoot,
                        instructions,
                        tstates: self.cpu.tstates,
                    };
                }
            } else if (BIOS_IMPL..BIOS_END).contains(&pc) {
                let entry = (pc - BIOS_IMPL) as u8;
                if self.handle_bios(entry) {
                    return CpmRunSummary {
                        reason: StopReason::WarmBoot,
                        instructions,
                        tstates: self.cpu.tstates,
                    };
                }
            }
            self.cpu.step(&mut self.bus);
            instructions += 1;
            if self.cpu.halted {
                return CpmRunSummary {
                    reason: StopReason::Halted,
                    instructions,
                    tstates: self.cpu.tstates,
                };
            }
        }
        CpmRunSummary {
            reason: StopReason::StepBudget,
            instructions,
            tstates: self.cpu.tstates,
        }
    }

    fn emit_char(&mut self, ch: u8) {
        let b = ch & 0x7f;
        self.output.push(b);
        if self.stream_stdout {
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(&[b]);
            let _ = out.flush();
        }
    }

    fn read_key(&mut self) -> u8 {
        self.input.pop_front().unwrap_or(0x1a)
    }

    fn handle_bios(&mut self, entry: u8) -> bool {
        match entry {
            0 | 1 => return true, // BOOT / WBOOT
            2 => {
                // CONST
                let avail = if self.input.is_empty() { 0x00 } else { 0xff };
                self.cpu.set_a(avail);
            }
            3 => {
                // CONIN
                let ch = self.read_key();
                self.cpu.set_a(ch);
            }
            4 => {
                // CONOUT: char in C
                let ch = self.cpu.c();
                self.emit_char(ch);
            }
            _ => {
                self.cpu.set_a(0);
            }
        }
        false
    }

    fn set_ret(&mut self, v: u16) {
        self.cpu.set_hl(v);
        self.cpu.set_a(v as u8);
        self.cpu.set_b((v >> 8) as u8);
    }

    fn handle_bdos(&mut self) -> bool {
        let func = self.cpu.c();
        let de = self.cpu.de();
        let e = self.cpu.e();
        match func {
            0 => return true,
            1 => {
                let ch = self.read_key();
                if ch >= b' ' || matches!(ch, b'\r' | b'\n' | b'\t') {
                    self.emit_char(ch);
                }
                self.set_ret(u16::from(ch));
            }
            2 | 5 => {
                self.emit_char(e);
            }
            6 => {
                if e == 0xff {
                    let ch = self.input.pop_front().unwrap_or(0);
                    self.set_ret(u16::from(ch));
                } else {
                    self.emit_char(e);
                }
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
            }
            10 => {
                let max_len = self.bus.read(de);
                let mut buf = Vec::new();
                while buf.len() < usize::from(max_len) {
                    let ch = self.read_key();
                    if ch == b'\r' || ch == b'\n' || ch == 0x1a {
                        break;
                    }
                    buf.push(ch);
                }
                self.bus.write(de.wrapping_add(1), buf.len() as u8);
                for (i, &b) in buf.iter().enumerate() {
                    self.bus.write(de.wrapping_add(2 + i as u16), b);
                }
            }
            11 => {
                let status: u8 = if self.input.is_empty() { 0x00 } else { 0xff };
                self.set_ret(u16::from(status));
            }
            12 => {
                self.set_ret(0x0022); // CP/M 2.2
            }
            13 => {
                self.current_drive = 0;
                self.dma = 0x0080;
                self.read_only_mask = 0;
                self.bus.mem[4] = (self.user << 4) | self.current_drive;
                self.set_ret(0);
            }
            14 => {
                if e < 16 {
                    self.current_drive = e;
                    self.bus.mem[4] = (self.user << 4) | self.current_drive;
                }
                self.set_ret(0);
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
                self.bus.mem[ALV_ADDR as usize..ALV_ADDR as usize + 256].fill(0);
                self.set_ret(ALV_ADDR);
            }
            28 => {
                self.read_only_mask |= 1 << self.current_drive;
            }
            29 => self.set_ret(self.read_only_mask),
            31 => self.set_ret(DPB_ADDR),
            32 => {
                if e == 0xff {
                    self.set_ret(u16::from(self.user));
                } else {
                    self.user = e & 0x0f;
                    self.bus.mem[4] = (self.user << 4) | self.current_drive;
                }
            }
            33 => self.bdos_read_rand(de),
            34 => self.bdos_write_rand(de),
            35 => self.bdos_file_size(de),
            36 => self.bdos_set_rand(de),
            37 => {
                self.read_only_mask &= !de;
                self.set_ret(0);
            }
            _ => {
                self.set_ret(0);
            }
        }
        false
    }

    fn drive_dir(&self, drive: u8, user: u8) -> Option<PathBuf> {
        let base = self.drives.get(usize::from(drive))?.as_ref()?;
        let user0 = base.join("0");
        if user0.is_dir() {
            Some(base.join(user.to_string()))
        } else {
            Some(base.clone())
        }
    }

    fn fcb_drive_and_pattern(&self, fcb: u16) -> (u8, [u8; 11]) {
        let dr = self.bus.mem[fcb as usize];
        let drive = if dr == 0 {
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

    fn fcb_host_name(pat: &[u8; 11]) -> String {
        let name = String::from_utf8_lossy(&pat[0..8]).trim_end().to_string();
        let ext = String::from_utf8_lossy(&pat[8..11]).trim_end().to_string();
        if ext.is_empty() {
            name
        } else {
            format!("{name}.{ext}")
        }
    }

    fn fcb_match(pat: &[u8; 11], cand: &[u8; 11]) -> bool {
        pat.iter()
            .zip(cand.iter())
            .all(|(&p, &c)| p == b'?' || p == c)
    }

    fn host_name_to_fcb11(file_name: &str) -> Option<[u8; 11]> {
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
        let mut out = [b' '; 11];
        out[..stem.len()].copy_from_slice(stem.as_bytes());
        out[8..8 + ext.len()].copy_from_slice(ext.as_bytes());
        Some(out)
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
            self.open_files.insert(fcb, OpenFile { path });
            self.bus.write(fcb.wrapping_add(12), 0);
            self.bus.write(fcb.wrapping_add(14), 0);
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
        let path = dir.join(Self::fcb_host_name(&pat));
        if File::create(&path).is_ok() {
            self.open_files.insert(fcb, OpenFile { path });
            self.bus.write(fcb.wrapping_add(12), 0);
            self.bus.write(fcb.wrapping_add(14), 0);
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
                    self.open_files
                        .insert(fcb, OpenFile { path: p.clone() });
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
        let mut buf = [0x1au8; 128];
        let mut n = 0usize;
        while n < 128 {
            match f.read(&mut buf[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(_) => return 1,
            }
        }
        if n == 0 {
            return 1; // EOF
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
                    self.open_files
                        .insert(fcb, OpenFile { path: p.clone() });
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

    fn bdos_delete(&mut self, fcb: u16) {
        let (drive, pat) = self.fcb_drive_and_pattern(fcb);
        let Some(dir) = self.drive_dir(drive, self.user) else {
            self.set_ret(0xff);
            return;
        };
        let Ok(entries) = fs::read_dir(&dir) else {
            self.set_ret(0xff);
            return;
        };
        let mut deleted = false;
        for entry in entries.flatten() {
            if !entry.path().is_file() {
                continue;
            }
            if let Some(name) = entry.file_name().to_str().and_then(Self::host_name_to_fcb11) {
                if Self::fcb_match(&pat, &name) && fs::remove_file(entry.path()).is_ok() {
                    deleted = true;
                }
            }
        }
        self.set_ret(if deleted { 0 } else { 0xff });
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
        let (drive, pat) = self.fcb_drive_and_pattern(fcb);
        self.search_results.clear();
        self.search_index = 0;
        if let Some(dir) = self.drive_dir(drive, self.user) {
            if let Ok(entries) = fs::read_dir(dir) {
                let mut found: Vec<SearchMatch> = entries
                    .flatten()
                    .filter(|e| e.path().is_file())
                    .filter_map(|e| {
                        let name = e.file_name().to_str().and_then(Self::host_name_to_fcb11)?;
                        if !Self::fcb_match(&pat, &name) {
                            return None;
                        }
                        let size_bytes = e.metadata().ok().map(|m| m.len()).unwrap_or(0);
                        Some(SearchMatch {
                            drive,
                            name,
                            size_bytes,
                        })
                    })
                    .collect();
                found.sort_by_key(|m| m.name);
                self.search_results = found;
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
        self.bus.write(base, self.user & 0x0f);
        for (i, &b) in m.name.iter().enumerate() {
            self.bus.write(base.wrapping_add(1 + i as u16), b);
        }
        let recs = m.size_bytes.div_ceil(128).min(128) as u8;
        self.bus.write(base.wrapping_add(15), recs);
        let _ = m.drive;
        self.set_ret(0);
    }
}

fn find_case_insensitive(dir: &Path, target: &str) -> Option<PathBuf> {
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
