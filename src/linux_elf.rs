//! Static i386 Linux ELF32 loader and `int 80h` syscall runtime.
//!
//! Lives strictly inside the shared `dine` library so compiled guest
//! applications carry zero Linux- or OS-specific code. Both the interpreter
//! path (`pil --run-elf`) and AOT PIL-lowered blocks (`pil_run_application_v1`)
//! share the same paged 32-bit process model and syscall layer.
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::address::{CpuModel, SegmentAccess, SegmentCache, SegmentRegister, DEBUG_RESET, TR_RESET};
use crate::fpu::{self, Fpu};
use crate::guest::{Image, Operation, SYSTEM_RANGES};
#[cfg(any(feature = "dine-library", test))]
use crate::memory::CodeStamp;
#[cfg(any(feature = "dine-library", test))]
use crate::ExecError;
use crate::{Cpu, MemWidth, Ram};

const ELF_MAGIC: &[u8; 4] = b"\x7fELF";
const ELFCLASS32: u8 = 1;
const ELFDATA2LSB: u8 = 1;
const ET_EXEC: u16 = 2;
const EM_386: u16 = 3;
const PT_LOAD: u32 = 1;
const PT_INTERP: u32 = 3;
const PF_X: u32 = 1;
const PF_W: u32 = 2;

const PAGE_SIZE: u32 = 0x1000;
const PAGE_MASK: u32 = !0xfff;
const DEFAULT_RAM_BYTES: usize = 16 * 1024 * 1024;
const GDT_PHYS_BASE: u32 = 0x1000;
const GDT_VADDR: u32 = 0xffff_0000;
const GDT_ENTRIES: usize = 16;
const USER_CS_SEL: u16 = (4 << 3) | 3; // 0x23
const USER_DS_SEL: u16 = (5 << 3) | 3; // 0x2b
const TLS_FIRST_INDEX: u32 = 6;
const TLS_COUNT: u32 = 3;
const USER_STACK_TOP: u32 = 0xc000_0000;
const USER_STACK_SIZE: u32 = 0x0010_0000; // 1 MiB
const MMAP_START: u32 = 0x4000_0000;

const PTE_P: u32 = 1 << 0;
const PTE_RW: u32 = 1 << 1;
const PTE_U: u32 = 1 << 2;
const PTE_A: u32 = 1 << 5;
const PTE_D: u32 = 1 << 6;

const AT_NULL: u32 = 0;
const AT_PHDR: u32 = 3;
const AT_PHENT: u32 = 4;
const AT_PHNUM: u32 = 5;
const AT_PAGESZ: u32 = 6;
const AT_ENTRY: u32 = 9;

const AT_FDCWD: i32 = -100;
const ENOENT: i32 = -2;
const EBADF: i32 = -9;
const ENOMEM: i32 = -12;
const EFAULT: i32 = -14;
const EINVAL: i32 = -22;
const ENOTTY: i32 = -25;
const ENOSYS: i32 = -38;

const MAX_CODE_SPAN: usize = crate::dos::MAX_FILE;

#[derive(Clone, Debug)]
struct ProgramHeader {
    p_type: u32,
    p_offset: u32,
    p_vaddr: u32,
    p_filesz: u32,
    p_memsz: u32,
    p_flags: u32,
}

#[derive(Clone, Debug)]
struct Elf32 {
    e_entry: u32,
    e_phentsize: u16,
    e_phnum: u16,
    phdr_vaddr: u32,
    loads: Vec<ProgramHeader>,
}

fn rd16(b: &[u8], off: usize) -> Result<u16, String> {
    let s = b.get(off..off + 2).ok_or("truncated ELF32 header")?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn rd32(b: &[u8], off: usize) -> Result<u32, String> {
    let s = b.get(off..off + 4).ok_or("truncated ELF32 header")?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn parse_elf32(bytes: &[u8]) -> Result<Elf32, String> {
    if bytes.len() < 52 || &bytes[..4] != ELF_MAGIC {
        return Err("not a valid ELF32 executable".into());
    }
    if bytes[4] != ELFCLASS32 || bytes[5] != ELFDATA2LSB {
        return Err("only 32-bit little-endian ELF executables are supported".into());
    }
    let e_type = rd16(bytes, 16)?;
    if e_type != ET_EXEC {
        return Err(format!("only static ET_EXEC ELF binaries are supported (e_type={e_type})"));
    }
    let e_machine = rd16(bytes, 18)?;
    if e_machine != EM_386 {
        return Err(format!("only i386 (EM_386) ELF binaries are supported (e_machine={e_machine})"));
    }
    let e_entry = rd32(bytes, 24)?;
    let e_phoff = rd32(bytes, 28)?;
    let e_phentsize = rd16(bytes, 42)?;
    let e_phnum = rd16(bytes, 44)?;
    if e_phnum == 0 {
        return Err("ELF32 executable has no program headers".into());
    }
    if e_phentsize < 32 {
        return Err("ELF32 program header entry size is too small".into());
    }
    let ph_table_len = (e_phnum as usize)
        .checked_mul(e_phentsize as usize)
        .ok_or("ELF32 program header table size overflow")?;
    let ph_end = (e_phoff as usize)
        .checked_add(ph_table_len)
        .ok_or("ELF32 program header offset overflow")?;
    if ph_end > bytes.len() {
        return Err("ELF32 program header table exceeds file size".into());
    }

    let mut loads = Vec::new();
    let mut phdr_vaddr = 0u32;
    for i in 0..e_phnum as usize {
        let base = e_phoff as usize + i * e_phentsize as usize;
        let ph = ProgramHeader {
            p_type: rd32(bytes, base)?,
            p_offset: rd32(bytes, base + 4)?,
            p_vaddr: rd32(bytes, base + 8)?,
            p_filesz: rd32(bytes, base + 16)?,
            p_memsz: rd32(bytes, base + 20)?,
            p_flags: rd32(bytes, base + 24)?,
        };
        if ph.p_type == PT_INTERP {
            return Err("dynamic ELF executables (PT_INTERP) are not yet supported; link statically".into());
        }
        if ph.p_type == PT_LOAD {
            if ph.p_filesz > ph.p_memsz {
                return Err("ELF32 PT_LOAD has p_filesz > p_memsz".into());
            }
            let file_end = (ph.p_offset as usize)
                .checked_add(ph.p_filesz as usize)
                .ok_or("ELF32 PT_LOAD file range overflow")?;
            if file_end > bytes.len() {
                return Err("ELF32 PT_LOAD exceeds file size".into());
            }
            if ph.p_vaddr.checked_add(ph.p_memsz).is_none() {
                return Err("ELF32 PT_LOAD virtual address range overflow".into());
            }
            if phdr_vaddr == 0
                && e_phoff >= ph.p_offset
                && e_phoff < ph.p_offset.saturating_add(ph.p_filesz)
            {
                phdr_vaddr = ph.p_vaddr.wrapping_add(e_phoff - ph.p_offset);
            }
            loads.push(ph);
        }
    }
    if loads.is_empty() {
        return Err("ELF32 executable has no PT_LOAD segments".into());
    }
    Ok(Elf32 {
        e_entry,
        e_phentsize,
        e_phnum,
        phdr_vaddr,
        loads,
    })
}

/// Validate a static i386 ELF32 executable image.
#[cfg(any(feature = "dine-library", test))]
pub(crate) fn validate_elf32(bytes: &[u8]) -> Result<(), String> {
    parse_elf32(bytes).map(|_| ())
}

fn flat_code_cache(dpl: u8) -> SegmentCache {
    SegmentCache {
        base: 0,
        limit: 0xffff_ffff,
        access: SegmentAccess::Code {
            readable: true,
            conforming: false,
            big: true,
            dpl,
        },
    }
}

fn flat_data_cache(dpl: u8) -> SegmentCache {
    SegmentCache {
        base: 0,
        limit: 0xffff_ffff,
        access: SegmentAccess::Data {
            writable: true,
            expand_down: false,
            big: true,
            dpl,
        },
    }
}

fn encode_gdt_entry(base: u32, limit_pages: u32, access: u8, gran: u8) -> [u8; 8] {
    let mut e = [0u8; 8];
    e[0..2].copy_from_slice(&(limit_pages as u16).to_le_bytes());
    e[2..4].copy_from_slice(&(base as u16).to_le_bytes());
    e[4] = (base >> 16) as u8;
    e[5] = access;
    e[6] = ((limit_pages >> 16) as u8 & 0x0f) | (gran & 0xf0);
    e[7] = (base >> 24) as u8;
    e
}

fn encode_user_desc_entry(base: u32, limit: u32, seg_32bit: bool, contents: u8, read_exec_only: bool, limit_in_pages: bool) -> [u8; 8] {
    let type_nibble = match contents & 3 {
        0 => if read_exec_only { 0x10 } else { 0x12 }, // data
        1 => if read_exec_only { 0x14 } else { 0x16 }, // expand-down data
        _ => if read_exec_only { 0x18 } else { 0x1a }, // code
    };
    let access = 0x80 | (3 << 5) | type_nibble | 0x01; // P=1, DPL=3, S=1, A=1
    let gran = (u8::from(limit_in_pages) << 7) | (u8::from(seg_32bit) << 6);
    encode_gdt_entry(base, limit & 0x000f_ffff, access, gran)
}

enum Fd {
    Stdin,
    Stdout,
    Stderr,
    Null,
    File(File),
}

enum ResolvedPath {
    NullDevice,
    Host(PathBuf),
}

enum OutputSink {
    Stdio,
    #[cfg(any(feature = "dine-library", test))]
    Buffer(Vec<u8>),
}

impl OutputSink {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        match self {
            Self::Stdio => {
                let mut out = io::stdout().lock();
                out.write_all(bytes)?;
                out.flush()
            }
            #[cfg(any(feature = "dine-library", test))]
            Self::Buffer(buf) => {
                buf.extend_from_slice(bytes);
                Ok(())
            }
        }
    }
}

#[cfg(any(feature = "dine-library", test))]
struct CompiledState {
    entry: crate::native_application::PilEntryFn,
    code_mask: Vec<u8>,
    has_leader_marks: bool,
    original: Vec<u8>,
    code_pages: Vec<(u32, CodeStamp)>,
    code_dirty: bool,
}

pub(crate) struct LinuxProcess {
    pub(crate) cpu: Cpu,
    pub(crate) image: Image,
    pub(crate) ram: Ram,
    fpu: Fpu,
    next_frame: u32,
    total_frames: u32,
    pub(crate) code_base: u32,
    pub(crate) code_len: usize,
    brk_start: u32,
    brk_cur: u32,
    mmap_next: u32,
    fds: BTreeMap<i32, Fd>,
    next_fd: i32,
    sysroot: Option<PathBuf>,
    exit_code: Option<i32>,
    output: OutputSink,
    #[cfg(any(feature = "dine-library", test))]
    compiled: Option<CompiledState>,
    steps: u64,
    interpreter_instructions: u64,
    #[cfg(any(feature = "dine-library", test))]
    compiled_blocks: u64,
    #[cfg(any(feature = "dine-library", test))]
    compiled_instructions: u64,
}

impl LinuxProcess {
    fn alloc_frame(&mut self) -> Result<u32, String> {
        if self.next_frame >= self.total_frames {
            return Err("out of guest physical memory".into());
        }
        let phys = self.next_frame * PAGE_SIZE;
        self.next_frame += 1;
        Ok(phys)
    }

    fn map_page(&mut self, vaddr: u32, user: bool, writable: bool) -> Result<u32, String> {
        let vpage = vaddr & PAGE_MASK;
        let pd_idx = (vpage >> 22) as usize;
        let pt_idx = ((vpage >> 12) & 0x3ff) as usize;
        let pde_addr = (pd_idx * 4) as u32;
        let pde = self
            .ram
            .physical(|r| r.load(pde_addr, MemWidth::Dword))
            .map_err(|e| format!("PDE read failed: {e:?}"))?;
        let pt_phys = if pde & PTE_P != 0 {
            let mut new_pde = pde | PTE_A;
            if user {
                new_pde |= PTE_U;
            }
            if writable {
                new_pde |= PTE_RW;
            }
            if new_pde != pde {
                self.ram
                    .physical(|r| r.store(pde_addr, MemWidth::Dword, new_pde))
                    .map_err(|e| format!("PDE update failed: {e:?}"))?;
            }
            pde & PAGE_MASK
        } else {
            let pt_phys = self.alloc_frame()?;
            let flags = PTE_P | PTE_RW | PTE_A | if user { PTE_U } else { 0 };
            self.ram
                .physical(|r| r.store(pde_addr, MemWidth::Dword, pt_phys | flags))
                .map_err(|e| format!("PDE write failed: {e:?}"))?;
            pt_phys
        };
        let pte_addr = pt_phys + (pt_idx * 4) as u32;
        let pte = self
            .ram
            .physical(|r| r.load(pte_addr, MemWidth::Dword))
            .map_err(|e| format!("PTE read failed: {e:?}"))?;
        let frame_phys = if pte & PTE_P != 0 {
            let mut new_pte = pte | PTE_A;
            if user {
                new_pte |= PTE_U;
            }
            if writable {
                new_pte |= PTE_RW | PTE_D;
            }
            if new_pte != pte {
                self.ram
                    .physical(|r| r.store(pte_addr, MemWidth::Dword, new_pte))
                    .map_err(|e| format!("PTE update failed: {e:?}"))?;
                self.ram.invlpg(vpage);
            }
            pte & PAGE_MASK
        } else {
            let frame = self.alloc_frame()?;
            let flags = PTE_P | PTE_A | if user { PTE_U } else { 0 } | if writable { PTE_RW | PTE_D } else { 0 };
            self.ram
                .physical(|r| r.store(pte_addr, MemWidth::Dword, frame | flags))
                .map_err(|e| format!("PTE write failed: {e:?}"))?;
            self.ram.invlpg(vpage);
            frame
        };
        Ok(frame_phys)
    }

    fn map_range(&mut self, start: u32, len: u32, user: bool, writable: bool) -> Result<(), String> {
        if len == 0 {
            return Ok(());
        }
        let end = start
            .checked_add(len)
            .ok_or("virtual mapping range overflow")?;
        let mut page = start & PAGE_MASK;
        let last = (end - 1) & PAGE_MASK;
        loop {
            self.map_page(page, user, writable)?;
            if page == last {
                break;
            }
            page = page.wrapping_add(PAGE_SIZE);
        }
        Ok(())
    }

    fn unmap_range(&mut self, start: u32, len: u32) {
        if len == 0 {
            return;
        }
        let start_page = start & PAGE_MASK;
        let end = start.saturating_add(len);
        let end_page = end.saturating_add(PAGE_SIZE - 1) & PAGE_MASK;
        let mut page = start_page;
        while page < end_page {
            let pd_idx = (page >> 22) as usize;
            let pt_idx = ((page >> 12) & 0x3ff) as usize;
            let pde_addr = (pd_idx * 4) as u32;
            if let Ok(pde) = self.ram.physical(|r| r.load(pde_addr, MemWidth::Dword)) {
                if pde & PTE_P != 0 {
                    let pte_addr = (pde & PAGE_MASK) + (pt_idx * 4) as u32;
                    let _ = self.ram.physical(|r| r.store(pte_addr, MemWidth::Dword, 0));
                    self.ram.invlpg(page);
                }
            }
            match page.checked_add(PAGE_SIZE) {
                Some(next) => page = next,
                None => break,
            }
        }
    }

    fn write_supervisor_bytes(&mut self, vaddr: u32, data: &[u8]) -> Result<(), String> {
        let mut at = vaddr;
        for &byte in data {
            self.ram
                .store_as(false, at, MemWidth::Byte, u32::from(byte))
                .map_err(|e| format!("kernel load write at {at:#010x} failed: {e:?}"))?;
            at = at.wrapping_add(1);
        }
        Ok(())
    }

    fn read_user_bytes(&self, vaddr: u32, len: usize) -> Result<Vec<u8>, i32> {
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            let addr = vaddr.checked_add(i as u32).ok_or(EFAULT)?;
            let b = self.ram.load(addr, MemWidth::Byte).map_err(|_| EFAULT)? as u8;
            out.push(b);
        }
        Ok(out)
    }

    fn read_user_cstr(&self, vaddr: u32, max_len: usize) -> Result<String, i32> {
        if vaddr == 0 {
            return Err(EFAULT);
        }
        let mut buf = Vec::new();
        for i in 0..max_len {
            let addr = vaddr.checked_add(i as u32).ok_or(EFAULT)?;
            let b = self.ram.load(addr, MemWidth::Byte).map_err(|_| EFAULT)? as u8;
            if b == 0 {
                return String::from_utf8(buf).map_err(|_| EINVAL);
            }
            buf.push(b);
        }
        Err(EINVAL)
    }

    fn read_user_u32(&self, vaddr: u32) -> Result<u32, i32> {
        self.ram.load(vaddr, MemWidth::Dword).map_err(|_| EFAULT)
    }

    fn write_user_bytes(&mut self, vaddr: u32, data: &[u8]) -> Result<(), i32> {
        // Pre-validate every byte so partial failures leave memory clean where possible.
        for i in 0..data.len() {
            let addr = vaddr.checked_add(i as u32).ok_or(EFAULT)?;
            self.ram.check_write(addr, MemWidth::Byte).map_err(|_| EFAULT)?;
        }
        for (i, &b) in data.iter().enumerate() {
            let addr = vaddr.wrapping_add(i as u32);
            self.ram
                .store(addr, MemWidth::Byte, u32::from(b))
                .map_err(|_| EFAULT)?;
        }
        #[cfg(any(feature = "dine-library", test))]
        if let Some(c) = self.compiled.as_mut() {
            let write_start = u64::from(vaddr);
            let write_end = write_start + data.len() as u64;
            let code_start = u64::from(self.code_base);
            let code_end = code_start + self.code_len as u64;
            if write_start < code_end && write_end > code_start {
                c.code_dirty = true;
            }
        }
        Ok(())
    }

    fn write_user_u32(&mut self, vaddr: u32, val: u32) -> Result<(), i32> {
        self.write_user_bytes(vaddr, &val.to_le_bytes())
    }

    fn compute_code_span(elf: &Elf32) -> (u32, usize) {
        let exec_loads: Vec<&ProgramHeader> = elf
            .loads
            .iter()
            .filter(|ph| ph.p_flags & PF_X != 0 && ph.p_memsz > 0)
            .collect();
        if !exec_loads.is_empty() {
            let lo = exec_loads.iter().map(|ph| ph.p_vaddr).min().unwrap();
            let hi = exec_loads
                .iter()
                .map(|ph| ph.p_vaddr.saturating_add(ph.p_memsz))
                .max()
                .unwrap();
            let span = (hi - lo) as usize;
            if span <= MAX_CODE_SPAN {
                return (lo, span);
            }
        }
        if let Some(ph) = elf.loads.iter().find(|ph| {
            elf.e_entry >= ph.p_vaddr
                && elf.e_entry < ph.p_vaddr.saturating_add(ph.p_memsz)
        }) {
            return (ph.p_vaddr, (ph.p_memsz as usize).min(MAX_CODE_SPAN));
        }
        let ph = &elf.loads[0];
        (ph.p_vaddr, (ph.p_memsz as usize).min(MAX_CODE_SPAN))
    }

    pub(crate) fn load(bytes: &[u8], argv: &[String]) -> Result<Self, String> {
        let elf = parse_elf32(bytes)?;
        let ram = Ram::new(DEFAULT_RAM_BYTES);
        let mut proc = Self {
            cpu: Cpu::default(),
            image: Image {
                fetch_base: 0,
                start: 0,
                end: 0xffff_ffff,
                system: [(0, 0); SYSTEM_RANGES],
                segments: [
                    flat_data_cache(3),
                    flat_code_cache(3),
                    flat_data_cache(3),
                    flat_data_cache(3),
                    flat_data_cache(3),
                    flat_data_cache(3),
                ],
                selectors: [USER_DS_SEL, USER_CS_SEL, USER_DS_SEL, USER_DS_SEL, 0, 0],
                msw: 0x11,
                real_mode: false,
                ss_shadow: 0,
                sti_shadow: 0,
                tables: [(GDT_ENTRIES as u16 * 8 - 1, GDT_VADDR), (0, 0)],
                controls: [0, 0], // CR2 = 0, CR3 = 0 (frame 0)
                flag_checkpoint: None,
                ldt_tr: [Default::default(), TR_RESET],
                paging: true,
                debug: DEBUG_RESET,
                cpu_model: CpuModel::I686,
                cr0_hi: 0x8000, // PG bit (CR0 bit 31)
                cr4: 0,
            },
            ram,
            fpu: Fpu::present(),
            next_frame: 2, // frame 0 = PD, frame 1 = GDT
            total_frames: (DEFAULT_RAM_BYTES / PAGE_SIZE as usize) as u32,
            code_base: 0,
            code_len: 0,
            brk_start: 0,
            brk_cur: 0,
            mmap_next: MMAP_START,
            fds: BTreeMap::new(),
            next_fd: 3,
            sysroot: std::env::var_os("PIL_LINUX_SYSROOT")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            exit_code: None,
            output: OutputSink::Stdio,
            #[cfg(any(feature = "dine-library", test))]
            compiled: None,
            steps: 0,
            interpreter_instructions: 0,
            #[cfg(any(feature = "dine-library", test))]
            compiled_blocks: 0,
            #[cfg(any(feature = "dine-library", test))]
            compiled_instructions: 0,
        };
        proc.fds.insert(0, Fd::Stdin);
        proc.fds.insert(1, Fd::Stdout);
        proc.fds.insert(2, Fd::Stderr);

        // Install supervisor GDT at frame 1 (GDT_PHYS_BASE) mapped at GDT_VADDR.
        let mut gdt = [0u8; GDT_ENTRIES * 8];
        let user_cs = encode_gdt_entry(0, 0xfffff, 0xfb, 0xcf);
        let user_ds = encode_gdt_entry(0, 0xfffff, 0xf3, 0xcf);
        gdt[4 * 8..5 * 8].copy_from_slice(&user_cs);
        gdt[5 * 8..6 * 8].copy_from_slice(&user_ds);
        proc.ram
            .physical(|r| r.write_bytes(GDT_PHYS_BASE, &gdt))
            .map_err(|e| format!("GDT init failed: {e:?}"))?;
        // Point GDT_VADDR's PTE at GDT_PHYS_BASE (supervisor read/write).
        let pd_idx = (GDT_VADDR >> 22) as usize;
        let pt_idx = ((GDT_VADDR >> 12) & 0x3ff) as usize;
        let pt_phys = proc.alloc_frame()?;
        proc.ram
            .physical(|r| {
                r.store((pd_idx * 4) as u32, MemWidth::Dword, pt_phys | PTE_P | PTE_RW | PTE_A)?;
                r.store(
                    pt_phys + (pt_idx * 4) as u32,
                    MemWidth::Dword,
                    GDT_PHYS_BASE | PTE_P | PTE_RW | PTE_A,
                )
            })
            .map_err(|e| format!("GDT mapping failed: {e:?}"))?;

        // Enable paging on RAM matching the image's CR0/CR3/CPL3 state.
        proc.ram.set_paging(proc.image.segment_state().ram_paging());

        // Map and load all PT_LOAD segments.
        let mut max_end = 0u32;
        for ph in &elf.loads {
            let writable = ph.p_flags & PF_W != 0;
            proc.map_range(ph.p_vaddr, ph.p_memsz, true, writable)?;
            if ph.p_filesz > 0 {
                let start = ph.p_offset as usize;
                let end = start + ph.p_filesz as usize;
                proc.write_supervisor_bytes(ph.p_vaddr, &bytes[start..end])?;
            }
            let seg_end = ph.p_vaddr.saturating_add(ph.p_memsz);
            let aligned_end = seg_end.saturating_add(PAGE_SIZE - 1) & PAGE_MASK;
            if aligned_end > max_end {
                max_end = aligned_end;
            }
        }
        proc.brk_start = max_end;
        proc.brk_cur = max_end;

        let (code_base, code_len) = Self::compute_code_span(&elf);
        proc.code_base = code_base;
        proc.code_len = code_len;

        // Map user stack and build the initial Linux i386 process stack.
        let stack_base = USER_STACK_TOP - USER_STACK_SIZE;
        proc.map_range(stack_base, USER_STACK_SIZE, true, true)?;
        let initial_esp = proc.build_initial_stack(&elf, argv)?;

        proc.cpu.eip = elf.e_entry;
        proc.cpu.regs[4] = initial_esp;
        proc.cpu.eflags = 0x202;
        Ok(proc)
    }

    fn build_initial_stack(&mut self, elf: &Elf32, argv: &[String]) -> Result<u32, String> {
        let mut sp = USER_STACK_TOP - 16;
        let mut arg_ptrs = Vec::with_capacity(argv.len());
        for arg in argv.iter().rev() {
            let bytes = arg.as_bytes();
            let len = bytes.len() + 1;
            sp = sp
                .checked_sub(len as u32)
                .ok_or("initial Linux stack overflow")?;
            self.write_supervisor_bytes(sp, bytes)?;
            self.write_supervisor_bytes(sp + bytes.len() as u32, &[0])?;
            arg_ptrs.push(sp);
        }
        arg_ptrs.reverse();

        let auxv: [(u32, u32); 6] = [
            (AT_PHDR, elf.phdr_vaddr),
            (AT_PHENT, u32::from(elf.e_phentsize)),
            (AT_PHNUM, u32::from(elf.e_phnum)),
            (AT_PAGESZ, PAGE_SIZE),
            (AT_ENTRY, elf.e_entry),
            (AT_NULL, 0),
        ];

        // Total dwords: argc + argv ptrs + NULL + envp NULL + auxv pairs.
        let dwords = 1 + arg_ptrs.len() + 1 + 1 + auxv.len() * 2;
        sp &= !0xf;
        sp = sp
            .checked_sub((dwords * 4) as u32)
            .ok_or("initial Linux stack overflow")?;
        // Ensure 16-byte stack alignment at _start.
        if sp & 0xf != 0 {
            sp &= !0xf;
        }
        let mut cur = sp;
        let mut push_u32 = |proc: &mut Self, val: u32| -> Result<(), String> {
            proc.write_supervisor_bytes(cur, &val.to_le_bytes())?;
            cur += 4;
            Ok(())
        };
        push_u32(self, arg_ptrs.len() as u32)?;
        for ptr in arg_ptrs {
            push_u32(self, ptr)?;
        }
        push_u32(self, 0)?; // argv terminator
        push_u32(self, 0)?; // envp terminator (empty envp)
        for (k, v) in auxv {
            push_u32(self, k)?;
            push_u32(self, v)?;
        }
        Ok(sp)
    }

    #[cfg(any(feature = "dine-library", test))]
    pub(crate) fn attach_compiled(
        &mut self,
        entry: crate::native_application::PilEntryFn,
        code_mask: Vec<u8>,
    ) {
        let mut original = vec![0u8; self.code_len];
        for (i, slot) in original.iter_mut().enumerate() {
            if let Some(b) = self.ram.diagnostic_ram_byte(self.code_base.wrapping_add(i as u32)) {
                *slot = b;
            }
        }
        let mut code_pages = Vec::new();
        if self.code_len > 0 {
            let first_page = self.code_base & PAGE_MASK;
            let last_page = self.code_base.wrapping_add(self.code_len as u32 - 1) & PAGE_MASK;
            let mut page = first_page;
            loop {
                if let Ok(phys) = self.ram.bus_address(page, false) {
                    if let Some(stamp) = self.ram.watch_code(phys, PAGE_SIZE as usize) {
                        code_pages.push((phys, stamp));
                    }
                }
                if page == last_page {
                    break;
                }
                page = page.wrapping_add(PAGE_SIZE);
            }
        }
        let has_leader_marks = code_mask.contains(&2);
        self.compiled = Some(CompiledState {
            entry,
            code_mask,
            has_leader_marks,
            original,
            code_pages,
            code_dirty: false,
        });
    }

    #[cfg(any(feature = "dine-library", test))]
    fn compiled_eligible(&self) -> bool {
        let machine = self.image.segment_state();
        !self.image.real_mode
            && self.image.paging
            && self.image.segments[SegmentRegister::Cs.index()].default_32()
            && self.cpu.eflags & 0x100 == 0
            && machine.ss_shadow == 0
            && machine.sti_shadow == 0
            && machine.flag_checkpoint.is_none()
    }

    #[cfg(any(feature = "dine-library", test))]
    fn try_run_compiled(&mut self, budget: usize) -> Option<(usize, Result<(), ExecError>)> {
        if budget == 0 || !self.compiled_eligible() {
            return None;
        }
        let (rel, is_leader) = {
            let c = self.compiled.as_ref()?;
            let rel = self.cpu.eip.checked_sub(self.code_base)? as usize;
            let mark = c.code_mask.get(rel).copied().unwrap_or(0);
            let ok = if c.has_leader_marks { mark == 2 } else { mark != 0 };
            (rel, ok)
        };
        if !is_leader {
            return None;
        }
        let _ = rel;
        {
            let c = self.compiled.as_mut()?;
            if !c.code_dirty {
                for &(phys, stamp) in &c.code_pages {
                    if !self.ram.code_unchanged(stamp, phys, PAGE_SIZE as usize) {
                        c.code_dirty = true;
                        break;
                    }
                }
            }
            if c.code_dirty {
                let mut still_dirty = false;
                for (i, &m) in c.code_mask.iter().enumerate() {
                    if m != 0
                        && self
                            .ram
                            .diagnostic_ram_byte(self.code_base.wrapping_add(i as u32))
                            != Some(c.original[i])
                    {
                        still_dirty = true;
                        break;
                    }
                }
                if still_dirty {
                    for (phys, stamp) in &mut c.code_pages {
                        if let Some(new_stamp) = self.ram.watch_code(*phys, PAGE_SIZE as usize) {
                            *stamp = new_stamp;
                        }
                    }
                    return None;
                }
                c.code_dirty = false;
            }
        }
        let mut machine = self.image.segment_state();
        let seg_bases = machine.segments.map(|s| s.base);
        let seg_limits = machine.segments.map(|s| s.limit);
        let code_base = self.code_base;
        let code_end = self.code_base.saturating_add(self.code_len as u32);
        let c = self.compiled.as_mut()?;
        let entry = c.entry;
        let mut host = crate::native_application::HostMem {
            ram: &mut self.ram as *mut Ram,
            segments: &machine.segments,
            code_base,
            paging: true,
            original: &c.original,
            code_mask: &c.code_mask,
            code_dirty: &mut c.code_dirty,
            fault: None,
        };
        let mut ctx = crate::native_application::DinePilCtx {
            regs: self.cpu.regs,
            eflags: self.cpu.eflags,
            undefined: self.cpu.undefined_flags,
            eip: self.cpu.eip,
            selectors: machine.selectors,
            seg_bases,
            seg_limits,
            seg_fast_mask: 0, // Paged virtual memory always goes through HostMem.
            code_limit: machine.segments[1].limit,
            ram_ptr: std::ptr::null_mut(),
            watch_ptr: std::ptr::null_mut(),
            ram_fast_limit: 0,
            code_start: code_base,
            code_end,
            steps_done: 0,
            exit_kind: 0,
            fault_eip: 0,
            fault_vector: 0,
            host: (&mut host as *mut crate::native_application::HostMem<'_>).cast(),
        };
        unsafe { entry(&mut ctx, budget.min(u32::MAX as usize) as u32) };
        self.cpu.regs = ctx.regs;
        self.cpu.eflags = ctx.eflags;
        self.cpu.undefined_flags = ctx.undefined;
        self.cpu.eip = ctx.eip;
        let done = ctx.steps_done as usize;
        let fault = host.fault;
        if done > 0 {
            self.compiled_blocks += 1;
            self.compiled_instructions += done as u64;
            self.steps += done as u64;
            machine.retired();
            self.image.set_segment_state(machine);
        }
        match ctx.exit_kind {
            0..=2 => (done > 0).then_some((done, Ok(()))),
            3 => Some((
                done,
                Err(fault.unwrap_or(ExecError::InvalidContext)),
            )),
            4 => Some((
                done,
                Err(ExecError::Exception {
                    eip: ctx.fault_eip,
                    vector: ctx.fault_vector,
                }),
            )),
            _ => Some((done, Err(ExecError::InvalidContext))),
        }
    }

    pub(crate) fn run_budget(&mut self, max_steps: usize) -> Result<Option<i32>, String> {
        let mut remaining = max_steps;
        while remaining > 0 && self.exit_code.is_none() {
            #[cfg(any(feature = "dine-library", test))]
            if let Some((done, res)) = self.try_run_compiled(remaining) {
                res.map_err(|e| format!("Linux guest fault at {:#010x}: {e:?}", self.cpu.eip))?;
                remaining = remaining.saturating_sub(done);
                continue;
            }
            // Check x87 FPU instructions before integer decoding.
            let cs = self.image.segments[SegmentRegister::Cs.index()];
            let default_32 = cs.default_32();
            let ip = self.cpu.eip;
            let fpu_inst = fpu::decode_with_default(
                |off| {
                    let addr = cs.base.wrapping_add(ip.wrapping_add(off));
                    self.ram.load(addr, MemWidth::Byte).map(|v| v as u8)
                },
                default_32,
            );
            if let Ok(Some(ins)) = fpu_inst {
                let len = ins.length;
                match self.fpu.execute(&ins, &mut self.cpu, &mut self.ram, &self.image) {
                    fpu::Outcome::Completed | fpu::Outcome::ErrorSignalled => {
                        self.cpu.eip = self.cpu.eip.wrapping_add(len);
                        self.image.retired();
                        self.steps += 1;
                        self.interpreter_instructions += 1;
                        remaining -= 1;
                        continue;
                    }
                    other => {
                        return Err(format!("Linux guest x87 fault at {:#010x}: {other:?}", self.cpu.eip));
                    }
                }
            }

            let decoded = self
                .image
                .decode(&self.ram, self.cpu.eip)
                .map_err(|e| format!("Linux guest decode error at {:#010x}: {e:?}", self.cpu.eip))?;
            match decoded.operation {
                Operation::Interrupt { vector: 0x80, next, .. } => {
                    self.cpu.eip = next;
                    self.image.retired();
                    self.steps += 1;
                    remaining -= 1;
                    self.handle_syscall();
                }
                Operation::Interrupt { vector, .. } => {
                    return Err(format!(
                        "unhandled Linux guest interrupt INT {vector:#04x} at {:#010x}",
                        self.cpu.eip
                    ));
                }
                Operation::Cpuid { next } => {
                    self.handle_cpuid();
                    self.cpu.eip = next;
                    self.image.retired();
                    self.steps += 1;
                    self.interpreter_instructions += 1;
                    remaining -= 1;
                }
                Operation::Rdtsc { next } => {
                    self.cpu.regs[0] = self.steps as u32;
                    self.cpu.regs[2] = (self.steps >> 32) as u32;
                    self.cpu.eip = next;
                    self.image.retired();
                    self.steps += 1;
                    self.interpreter_instructions += 1;
                    remaining -= 1;
                }
                Operation::Pil {
                    program,
                    dst,
                    src,
                    flow,
                    address,
                } => {
                    let mut machine = self.image.segment_state();
                    let mut lazy = crate::LazyFlags::None;
                    let res = crate::execute_machine_lazy(
                        &program,
                        &mut self.cpu,
                        dst,
                        src,
                        flow,
                        &mut self.ram,
                        address,
                        &mut machine,
                        &mut lazy,
                    );
                    lazy.flush(&mut self.cpu.eflags, &mut self.cpu.undefined_flags);
                    self.image.set_segment_state(machine);
                    res.map_err(|e| {
                        format!(
                            "Linux guest fault ({}) at {:#010x}: {e:?}",
                            decoded.label, self.cpu.eip
                        )
                    })?;
                    self.steps += 1;
                    self.interpreter_instructions += 1;
                    remaining -= 1;
                }
                Operation::Halt => {
                    return Err(format!("Linux guest executed HLT at {:#010x}", self.cpu.eip));
                }
                other => {
                    return Err(format!(
                        "unsupported Linux guest operation at {:#010x}: {other:?}",
                        self.cpu.eip
                    ));
                }
            }
        }
        Ok(self.exit_code)
    }

    fn handle_cpuid(&mut self) {
        let leaf = self.cpu.regs[0];
        match leaf {
            0 => {
                self.cpu.regs[0] = 1;
                self.cpu.regs[3] = u32::from_le_bytes(*b"Genu");
                self.cpu.regs[2] = u32::from_le_bytes(*b"ineI");
                self.cpu.regs[1] = u32::from_le_bytes(*b"ntel");
            }
            1 => {
                self.cpu.regs[0] = 0x0681; // i686 family/model/stepping
                self.cpu.regs[3] = 0;
                self.cpu.regs[1] = 0;
                // FPU | TSC | CX8 | CMOV | MMX
                self.cpu.regs[2] = (1 << 0) | (1 << 4) | (1 << 8) | (1 << 15) | (1 << 23);
            }
            _ => {
                self.cpu.regs[0] = 0;
                self.cpu.regs[1] = 0;
                self.cpu.regs[2] = 0;
                self.cpu.regs[3] = 0;
            }
        }
    }

    fn handle_syscall(&mut self) {
        let num = self.cpu.regs[0];
        let a1 = self.cpu.regs[3]; // EBX
        let a2 = self.cpu.regs[1]; // ECX
        let a3 = self.cpu.regs[2]; // EDX
        let a4 = self.cpu.regs[6]; // ESI
        let a5 = self.cpu.regs[7]; // EDI
        let a6 = self.cpu.regs[5]; // EBP
        let ret = self.dispatch_syscall(num, a1, a2, a3, a4, a5, a6);
        self.cpu.regs[0] = ret;
    }

    fn dispatch_syscall(
        &mut self,
        num: u32,
        a1: u32,
        a2: u32,
        a3: u32,
        a4: u32,
        a5: u32,
        a6: u32,
    ) -> u32 {
        let ok = |v: i32| v as u32;
        match num {
            // exit, exit_group
            1 | 252 => {
                self.exit_code = Some((a1 & 0xff) as i32);
                0
            }
            // read
            3 => self.sys_read(a1 as i32, a2, a3 as usize) as u32,
            // write
            4 => self.sys_write(a1 as i32, a2, a3 as usize) as u32,
            // open
            5 => self.sys_open(a1, a2, a3) as u32,
            // close
            6 => self.sys_close(a1 as i32) as u32,
            // time
            13 => {
                let secs = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs() as u32)
                    .unwrap_or(0);
                if a1 != 0 && self.write_user_u32(a1, secs).is_err() {
                    return EFAULT as u32;
                }
                secs
            }
            // lseek
            19 => self.sys_lseek(a1 as i32, a2 as i32 as i64, a3) as u32,
            // getpid, gettid
            20 | 224 => 1,
            // getuid, getgid, geteuid, getegid (16- and 32-bit variants)
            24 | 47 | 49 | 50 | 199 | 200 | 201 | 202 => 1000,
            // brk
            45 => self.sys_brk(a1),
            // ioctl
            54 => match a2 {
                0x5401 | 0x5413 => ENOTTY as u32, // TCGETS, TIOCGWINSZ
                _ => ENOSYS as u32,
            },
            // gettimeofday
            78 => {
                let dur = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default();
                if a1 != 0 {
                    let mut buf = [0u8; 8];
                    buf[0..4].copy_from_slice(&(dur.as_secs() as u32).to_le_bytes());
                    buf[4..8].copy_from_slice(&dur.subsec_micros().to_le_bytes());
                    if self.write_user_bytes(a1, &buf).is_err() {
                        return EFAULT as u32;
                    }
                }
                if a2 != 0 && self.write_user_bytes(a2, &[0u8; 8]).is_err() {
                    return EFAULT as u32;
                }
                0
            }
            // old_mmap(struct mmap_arg_struct *)
            90 => {
                let Ok(len) = self.read_user_u32(a1.wrapping_add(4)) else {
                    return EFAULT as u32;
                };
                let Ok(flags) = self.read_user_u32(a1.wrapping_add(12)) else {
                    return EFAULT as u32;
                };
                let Ok(fd) = self.read_user_u32(a1.wrapping_add(16)) else {
                    return EFAULT as u32;
                };
                self.sys_mmap_anon(len, flags, fd as i32)
            }
            // munmap
            91 => {
                if a1 & (PAGE_SIZE - 1) != 0 {
                    return EINVAL as u32;
                }
                self.unmap_range(a1, a2);
                0
            }
            // stat / fstat / stat64 / fstat64 (minimal zeroed stub)
            106 | 108 => {
                if self.write_user_bytes(a2, &[0u8; 64]).is_err() {
                    EFAULT as u32
                } else {
                    0
                }
            }
            195 | 197 => {
                if self.write_user_bytes(a2, &[0u8; 96]).is_err() {
                    EFAULT as u32
                } else {
                    0
                }
            }
            // uname
            122 => {
                let mut uts = [0u8; 65 * 5];
                for (slot, val) in [
                    (0, b"Linux".as_slice()),
                    (1, b"pil".as_slice()),
                    (2, b"5.15.0".as_slice()),
                    (3, b"#1 PIL".as_slice()),
                    (4, b"i686".as_slice()),
                ] {
                    let off = slot * 65;
                    uts[off..off + val.len()].copy_from_slice(val);
                }
                if self.write_user_bytes(a1, &uts).is_err() {
                    EFAULT as u32
                } else {
                    0
                }
            }
            // mprotect (accepted no-op for static user processes)
            125 => 0,
            // _llseek
            140 => {
                let offset = ((a2 as u64) << 32) | (a3 as u64);
                let pos = self.sys_lseek(a1 as i32, offset as i64, a5);
                if pos < 0 {
                    return pos as u32;
                }
                let mut buf = [0u8; 8];
                buf.copy_from_slice(&(pos as u64).to_le_bytes());
                if self.write_user_bytes(a4, &buf).is_err() {
                    EFAULT as u32
                } else {
                    0
                }
            }
            // readv
            145 => self.sys_readv(a1 as i32, a2, a3 as usize) as u32,
            // writev
            146 => self.sys_writev(a1 as i32, a2, a3 as usize) as u32,
            // getcwd
            183 => {
                let path = std::env::current_dir()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| "/".into());
                let mut bytes = path.into_bytes();
                bytes.push(0);
                if bytes.len() > a2 as usize {
                    return EINVAL as u32;
                }
                if self.write_user_bytes(a1, &bytes).is_err() {
                    return EFAULT as u32;
                }
                bytes.len() as u32
            }
            // mmap2 (anonymous private)
            192 => {
                let _ = a6;
                self.sys_mmap_anon(a2, a4, a5 as i32)
            }
            // set_thread_area
            243 => self.sys_set_thread_area(a1) as u32,
            // set_tid_address
            258 => 1,
            // clock_gettime
            265 => {
                let dur = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default();
                let mut buf = [0u8; 8];
                buf[0..4].copy_from_slice(&(dur.as_secs() as u32).to_le_bytes());
                buf[4..8].copy_from_slice(&dur.subsec_nanos().to_le_bytes());
                if self.write_user_bytes(a2, &buf).is_err() {
                    EFAULT as u32
                } else {
                    0
                }
            }
            // openat
            295 => {
                if a1 as i32 != AT_FDCWD {
                    return ok(ENOSYS);
                }
                self.sys_open(a2, a3, a4) as u32
            }
            // getrandom
            355 => {
                let len = a2 as usize;
                let mut out = vec![0u8; len];
                let mut state = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_nanos() as u64)
                    .unwrap_or(0x9e37_79b9_7f4a_7c15)
                    ^ self.steps.wrapping_mul(0x5851_f42d_4c95_7f2d);
                for b in &mut out {
                    state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    *b = (state >> 33) as u8;
                }
                if self.write_user_bytes(a1, &out).is_err() {
                    EFAULT as u32
                } else {
                    len as u32
                }
            }
            _ => ENOSYS as u32,
        }
    }

    fn sys_brk(&mut self, addr: u32) -> u32 {
        if addr == 0 || addr < self.brk_start {
            return self.brk_cur;
        }
        let target_end = addr.saturating_add(PAGE_SIZE - 1) & PAGE_MASK;
        let cur_end = self.brk_cur.saturating_add(PAGE_SIZE - 1) & PAGE_MASK;
        if target_end > cur_end {
            if self.map_range(cur_end, target_end - cur_end, true, true).is_err() {
                return self.brk_cur;
            }
        }
        self.brk_cur = addr;
        self.brk_cur
    }

    fn sys_mmap_anon(&mut self, len: u32, flags: u32, fd: i32) -> u32 {
        const MAP_ANONYMOUS: u32 = 0x20;
        if len == 0 {
            return EINVAL as u32;
        }
        if flags & MAP_ANONYMOUS == 0 && fd != -1 {
            return ENOSYS as u32;
        }
        let aligned_len = match len.checked_add(PAGE_SIZE - 1).map(|n| n & PAGE_MASK) {
            Some(n) if n > 0 => n,
            _ => return EINVAL as u32,
        };
        let addr = self.mmap_next;
        if self.map_range(addr, aligned_len, true, true).is_err() {
            return ENOMEM as u32;
        }
        self.mmap_next = addr.saturating_add(aligned_len);
        addr
    }

    fn sys_read(&mut self, fd: i32, buf_addr: u32, len: usize) -> i32 {
        if len == 0 {
            return 0;
        }
        let mut tmp = vec![0u8; len];
        let n = match self.fds.get_mut(&fd) {
            Some(Fd::Null) => return 0,
            Some(Fd::Stdin) => match io::stdin().read(&mut tmp) {
                Ok(n) => n,
                Err(_) => return EINVAL,
            },
            Some(Fd::File(file)) => match file.read(&mut tmp) {
                Ok(n) => n,
                Err(_) => return EINVAL,
            },
            _ => return EBADF,
        };
        if self.write_user_bytes(buf_addr, &tmp[..n]).is_err() {
            return EFAULT;
        }
        n as i32
    }

    fn sys_write(&mut self, fd: i32, buf_addr: u32, len: usize) -> i32 {
        if len == 0 {
            return 0;
        }
        let Ok(data) = self.read_user_bytes(buf_addr, len) else {
            return EFAULT;
        };
        match self.fds.get_mut(&fd) {
            Some(Fd::Null) => data.len() as i32,
            Some(Fd::Stdout) => {
                if self.output.write_all(&data).is_err() {
                    return EINVAL;
                }
                data.len() as i32
            }
            Some(Fd::Stderr) => {
                let mut err = io::stderr().lock();
                if err.write_all(&data).is_err() {
                    return EINVAL;
                }
                let _ = err.flush();
                data.len() as i32
            }
            Some(Fd::File(file)) => match file.write(&data) {
                Ok(n) => n as i32,
                Err(_) => EINVAL,
            },
            _ => EBADF,
        }
    }

    fn sys_readv(&mut self, fd: i32, iov_addr: u32, iovcnt: usize) -> i32 {
        let mut total = 0i32;
        for i in 0..iovcnt.min(1024) {
            let entry = iov_addr.wrapping_add((i * 8) as u32);
            let Ok(base) = self.read_user_u32(entry) else {
                return EFAULT;
            };
            let Ok(len) = self.read_user_u32(entry.wrapping_add(4)) else {
                return EFAULT;
            };
            if len == 0 {
                continue;
            }
            let n = self.sys_read(fd, base, len as usize);
            if n < 0 {
                return if total > 0 { total } else { n };
            }
            total = total.saturating_add(n);
            if (n as u32) < len {
                break;
            }
        }
        total
    }

    fn sys_writev(&mut self, fd: i32, iov_addr: u32, iovcnt: usize) -> i32 {
        let mut total = 0i32;
        for i in 0..iovcnt.min(1024) {
            let entry = iov_addr.wrapping_add((i * 8) as u32);
            let Ok(base) = self.read_user_u32(entry) else {
                return EFAULT;
            };
            let Ok(len) = self.read_user_u32(entry.wrapping_add(4)) else {
                return EFAULT;
            };
            if len == 0 {
                continue;
            }
            let n = self.sys_write(fd, base, len as usize);
            if n < 0 {
                return if total > 0 { total } else { n };
            }
            total = total.saturating_add(n);
        }
        total
    }

    fn resolve_guest_path(&self, raw: &str) -> Result<ResolvedPath, i32> {
        if raw.contains('\0') {
            return Err(EINVAL);
        }
        if raw == "/dev/null" {
            return Ok(ResolvedPath::NullDevice);
        }
        if raw.starts_with('/') {
            if let Some(root) = &self.sysroot {
                let mut stack: Vec<&str> = Vec::new();
                for part in raw.split('/') {
                    match part {
                        "" | "." => {}
                        ".." => {
                            stack.pop();
                        }
                        other => stack.push(other),
                    }
                }
                let mut joined = root.clone();
                for part in stack {
                    joined.push(part);
                }
                return Ok(ResolvedPath::Host(joined));
            }
        }
        Ok(ResolvedPath::Host(PathBuf::from(raw)))
    }

    fn sys_open(&mut self, path_addr: u32, flags: u32, _mode: u32) -> i32 {
        let path = match self.read_user_cstr(path_addr, 4096) {
            Ok(p) => p,
            Err(e) => return e,
        };
        let fd_obj = match self.resolve_guest_path(&path) {
            Ok(ResolvedPath::NullDevice) => Fd::Null,
            Ok(ResolvedPath::Host(host_path)) => {
                let acc = flags & 3;
                let create = flags & 0x40 != 0;
                let trunc = flags & 0x200 != 0;
                let append = flags & 0x400 != 0;
                let file = match OpenOptions::new()
                    .read(acc == 0 || acc == 2)
                    .write(acc == 1 || acc == 2)
                    .create(create)
                    .truncate(trunc)
                    .append(append)
                    .open(&host_path)
                {
                    Ok(f) => f,
                    Err(_) => return ENOENT,
                };
                Fd::File(file)
            }
            Err(e) => return e,
        };
        let fd = self.next_fd;
        self.next_fd += 1;
        self.fds.insert(fd, fd_obj);
        fd
    }

    fn sys_close(&mut self, fd: i32) -> i32 {
        if self.fds.remove(&fd).is_some() { 0 } else { EBADF }
    }

    fn sys_lseek(&mut self, fd: i32, offset: i64, whence: u32) -> i64 {
        let Some(Fd::File(file)) = self.fds.get_mut(&fd) else {
            return EBADF as i64;
        };
        let pos = match whence {
            0 => SeekFrom::Start(offset as u64),
            1 => SeekFrom::Current(offset),
            2 => SeekFrom::End(offset),
            _ => return EINVAL as i64,
        };
        match file.seek(pos) {
            Ok(n) => n as i64,
            Err(_) => EINVAL as i64,
        }
    }

    fn sys_set_thread_area(&mut self, u_info: u32) -> i32 {
        let Ok(entry_number) = self.read_user_u32(u_info) else {
            return EFAULT;
        };
        let Ok(base_addr) = self.read_user_u32(u_info.wrapping_add(4)) else {
            return EFAULT;
        };
        let Ok(limit) = self.read_user_u32(u_info.wrapping_add(8)) else {
            return EFAULT;
        };
        let Ok(flags) = self.read_user_u32(u_info.wrapping_add(12)) else {
            return EFAULT;
        };
        let idx = if entry_number == u32::MAX {
            TLS_FIRST_INDEX
        } else if (TLS_FIRST_INDEX..TLS_FIRST_INDEX + TLS_COUNT).contains(&entry_number) {
            entry_number
        } else {
            return EINVAL;
        };
        let seg_32bit = flags & 1 != 0;
        let contents = ((flags >> 1) & 3) as u8;
        let read_exec_only = (flags >> 3) & 1 != 0;
        let limit_in_pages = (flags >> 4) & 1 != 0;
        let desc = encode_user_desc_entry(
            base_addr,
            limit,
            seg_32bit,
            contents,
            read_exec_only,
            limit_in_pages,
        );
        let addr = GDT_PHYS_BASE + idx * 8;
        if self.ram.physical(|r| r.write_bytes(addr, &desc)).is_err() {
            return EFAULT;
        }
        if self.write_user_u32(u_info, idx).is_err() {
            return EFAULT;
        }
        0
    }

    #[cfg(feature = "dine-library")]
    fn snapshot_json(&self, ok: bool, status: &str, detail: &str) -> String {
        let native_total = self.compiled_instructions;
        format!(
            "{{\"ok\":{ok},\"status\":\"{status}\",\"detail\":\"{detail}\",\"steps\":{},\"pil_compiled_blocks\":{},\"pil_compiled_instructions\":{},\"interpreter_instructions\":{},\"native_total_instructions\":{native_total}}}",
            self.steps,
            self.compiled_blocks,
            self.compiled_instructions,
            self.interpreter_instructions,
        )
    }

    #[cfg(feature = "dine-library")]
    fn serve_protocol(&mut self) -> Result<i32, String> {
        let stdin = io::stdin();
        let mut stdout = io::stdout();
        let init = self.snapshot_json(true, "ready", "linux elf32 ready");
        writeln!(stdout, "{init}").map_err(|e| e.to_string())?;
        stdout.flush().map_err(|e| e.to_string())?;
        let mut line = String::new();
        loop {
            line.clear();
            let n = stdin.read_line(&mut line).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            let cmd = line.trim();
            if cmd == "quit" {
                let msg = self.snapshot_json(true, "quit", "closed");
                writeln!(stdout, "{msg}").map_err(|e| e.to_string())?;
                stdout.flush().map_err(|e| e.to_string())?;
                return Ok(0);
            } else if cmd == "snapshot" {
                let (status, detail) = match self.exit_code {
                    Some(code) => ("exit".to_string(), format!("exit code {code}")),
                    None => ("ready".to_string(), "paused".to_string()),
                };
                let msg = self.snapshot_json(true, &status, &detail);
                writeln!(stdout, "{msg}").map_err(|e| e.to_string())?;
                stdout.flush().map_err(|e| e.to_string())?;
            } else if let Some(rest) = cmd.strip_prefix("run ") {
                let budget = rest
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| format!("invalid run budget: {rest}"))?;
                match self.run_budget(budget) {
                    Ok(Some(code)) => {
                        let msg = self.snapshot_json(true, "exit", &format!("exit code {code}"));
                        writeln!(stdout, "{msg}").map_err(|e| e.to_string())?;
                        stdout.flush().map_err(|e| e.to_string())?;
                    }
                    Ok(None) => {
                        let msg = self.snapshot_json(true, "budget", "step budget reached");
                        writeln!(stdout, "{msg}").map_err(|e| e.to_string())?;
                        stdout.flush().map_err(|e| e.to_string())?;
                    }
                    Err(e) => {
                        let escaped = e.replace('\\', "\\\\").replace('"', "\\\"");
                        let msg = self.snapshot_json(false, "error", &escaped);
                        writeln!(stdout, "{msg}").map_err(|e| e.to_string())?;
                        stdout.flush().map_err(|e| e.to_string())?;
                    }
                }
            } else {
                let msg = self.snapshot_json(false, "error", "unknown command");
                writeln!(stdout, "{msg}").map_err(|e| e.to_string())?;
                stdout.flush().map_err(|e| e.to_string())?;
            }
        }
        Ok(self.exit_code.unwrap_or(0))
    }
}

/// Prepare a static i386 ELF32 image for ahead-of-time PIL block discovery.
pub(crate) fn prepare_for_compile(bytes: &[u8]) -> Result<(Image, Ram, u32, usize, u32), String> {
    let proc = LinuxProcess::load(bytes, &[])?;
    Ok((proc.image, proc.ram, proc.code_base, proc.code_len, proc.cpu.eip))
}

/// Run a static i386 ELF32 executable with compiled PIL blocks attached.
#[cfg(feature = "dine-library")]
pub(crate) fn run_compiled(
    elf_bytes: &[u8],
    code_mask: Vec<u8>,
    argv: &[String],
    entry: crate::native_application::PilEntryFn,
    protocol: bool,
) -> Result<i32, String> {
    let mut proc = LinuxProcess::load(elf_bytes, argv)?;
    proc.attach_compiled(entry, code_mask);
    if protocol {
        // Keep guest stdout separate from the JSON protocol stream.
        proc.output = OutputSink::Buffer(Vec::new());
        proc.serve_protocol()
    } else {
        loop {
            if let Some(code) = proc.run_budget(1_000_000)? {
                return Ok(code);
            }
        }
    }
}

/// Run a static i386 ELF32 executable from disk using the shared interpreter.
pub(crate) fn run_file(path: &str, argv: &[String]) -> Result<i32, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("ELF input {path}: {e}"))?;
    let mut proc = LinuxProcess::load(&bytes, argv)?;
    loop {
        if let Some(code) = proc.run_budget(1_000_000)? {
            return Ok(code);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_elf32(base_vaddr: u32, code: &[u8], writable: bool) -> Vec<u8> {
        let header_size = 52usize;
        let phent_size = 32usize;
        let code_offset = 0x100usize;
        let entry = base_vaddr + code_offset as u32;
        let file_len = code_offset + code.len();
        let mut buf = vec![0u8; file_len];
        buf[0..4].copy_from_slice(b"\x7fELF");
        buf[4] = 1; // ELFCLASS32
        buf[5] = 1; // ELFDATA2LSB
        buf[6] = 1; // EV_CURRENT
        buf[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
        buf[18..20].copy_from_slice(&3u16.to_le_bytes()); // EM_386
        buf[20..24].copy_from_slice(&1u32.to_le_bytes()); // EV_CURRENT
        buf[24..28].copy_from_slice(&entry.to_le_bytes());
        buf[28..32].copy_from_slice(&(header_size as u32).to_le_bytes()); // e_phoff
        buf[40..42].copy_from_slice(&(header_size as u16).to_le_bytes()); // e_ehsize
        buf[42..44].copy_from_slice(&(phent_size as u16).to_le_bytes()); // e_phentsize
        buf[44..46].copy_from_slice(&1u16.to_le_bytes()); // e_phnum

        let ph = header_size;
        buf[ph..ph + 4].copy_from_slice(&PT_LOAD.to_le_bytes());
        buf[ph + 4..ph + 8].copy_from_slice(&0u32.to_le_bytes()); // p_offset
        buf[ph + 8..ph + 12].copy_from_slice(&base_vaddr.to_le_bytes()); // p_vaddr
        buf[ph + 12..ph + 16].copy_from_slice(&base_vaddr.to_le_bytes()); // p_paddr
        buf[ph + 16..ph + 20].copy_from_slice(&(file_len as u32).to_le_bytes());
        buf[ph + 20..ph + 24].copy_from_slice(&(file_len as u32).to_le_bytes());
        let flags = 4 | PF_X | if writable { PF_W } else { 0 };
        buf[ph + 24..ph + 28].copy_from_slice(&flags.to_le_bytes());
        buf[ph + 28..ph + 32].copy_from_slice(&0x1000u32.to_le_bytes());

        buf[code_offset..code_offset + code.len()].copy_from_slice(code);
        buf
    }

    #[test]
    fn elf32_validation_rejects_invalid_and_dynamic_inputs() {
        assert!(validate_elf32(b"MZnotelf").is_err());
        let mut elf64 = build_elf32(0x0804_8000, &[0xc3], false);
        elf64[4] = 2; // ELFCLASS64
        assert!(validate_elf32(&elf64).is_err());

        // Dynamic ELF with PT_INTERP must be rejected clearly.
        let mut dyn_elf = vec![0u8; 0x100];
        dyn_elf[0..4].copy_from_slice(b"\x7fELF");
        dyn_elf[4] = 1;
        dyn_elf[5] = 1;
        dyn_elf[16..18].copy_from_slice(&2u16.to_le_bytes());
        dyn_elf[18..20].copy_from_slice(&3u16.to_le_bytes());
        dyn_elf[28..32].copy_from_slice(&52u32.to_le_bytes());
        dyn_elf[42..44].copy_from_slice(&32u16.to_le_bytes());
        dyn_elf[44..46].copy_from_slice(&2u16.to_le_bytes());
        dyn_elf[52..56].copy_from_slice(&PT_INTERP.to_le_bytes());
        dyn_elf[84..88].copy_from_slice(&PT_LOAD.to_le_bytes());
        let err = validate_elf32(&dyn_elf).unwrap_err();
        assert!(err.contains("PT_INTERP"), "{err}");
    }

    #[test]
    fn elf32_runs_write_argv_and_exit_group() {
        let base = 0x0804_8000u32;
        let msg = b"hi:";
        let msg_vaddr = base + 0x100 + 36;
        let mut code = Vec::new();
        // write(1, msg, 3)
        code.extend_from_slice(&[0xb8, 4, 0, 0, 0]); // mov eax, 4
        code.extend_from_slice(&[0xbb, 1, 0, 0, 0]); // mov ebx, 1
        code.push(0xb9);
        code.extend_from_slice(&msg_vaddr.to_le_bytes()); // mov ecx, msg
        code.extend_from_slice(&[0xba, 3, 0, 0, 0]); // mov edx, 3
        code.extend_from_slice(&[0xcd, 0x80]); // int 0x80
        // write(1, argv[1], 2)  (argv[1] is at [esp+8])
        code.extend_from_slice(&[0x8b, 0x4c, 0x24, 0x08]); // mov ecx, [esp+8]
        code.extend_from_slice(&[0xb8, 4, 0, 0, 0]); // mov eax, 4
        code.extend_from_slice(&[0xbb, 1, 0, 0, 0]); // mov ebx, 1
        code.extend_from_slice(&[0xba, 2, 0, 0, 0]); // mov edx, 2
        code.extend_from_slice(&[0xcd, 0x80]); // int 0x80
        // exit_group(42)
        code.extend_from_slice(&[0xb8, 252, 0, 0, 0]); // mov eax, 252
        code.extend_from_slice(&[0xbb, 42, 0, 0, 0]); // mov ebx, 42
        code.extend_from_slice(&[0xcd, 0x80]); // int 0x80
        let msg_vaddr = base + 0x100 + code.len() as u32;
        code[11..15].copy_from_slice(&msg_vaddr.to_le_bytes());
        code.extend_from_slice(msg);

        let elf = build_elf32(base, &code, false);
        let argv = vec!["test_elf".into(), "ok".into()];
        let mut proc = LinuxProcess::load(&elf, &argv).unwrap();
        proc.output = OutputSink::Buffer(Vec::new());
        let exit = proc.run_budget(1000).unwrap();
        assert_eq!(exit, Some(42));
        match proc.output {
            OutputSink::Buffer(buf) => assert_eq!(buf, b"hi:ok"),
            OutputSink::Stdio => unreachable!(),
        }
    }

    #[test]
    fn elf32_brk_mmap2_writev_uname_and_tls() {
        let base = 0x0804_8000u32;
        let mut code = Vec::new();
        // brk(0) -> eax = brk_start
        code.extend_from_slice(&[0xb8, 45, 0, 0, 0]); // mov eax, 45
        code.extend_from_slice(&[0x31, 0xdb]); // xor ebx, ebx
        code.extend_from_slice(&[0xcd, 0x80]);
        // mov ebx, eax; add ebx, 0x100; mov eax, 45; int 0x80 -> grow brk by 256
        code.extend_from_slice(&[0x89, 0xc3]);
        code.extend_from_slice(&[0x81, 0xc3, 0x00, 0x01, 0x00, 0x00]);
        code.extend_from_slice(&[0xb8, 45, 0, 0, 0]);
        code.extend_from_slice(&[0xcd, 0x80]);
        // Save heap base in esi = eax - 0x100
        code.extend_from_slice(&[0x89, 0xc6]);
        code.extend_from_slice(&[0x81, 0xee, 0x00, 0x01, 0x00, 0x00]);
        // uname(esi)
        code.extend_from_slice(&[0xb8, 122, 0, 0, 0]);
        code.extend_from_slice(&[0x89, 0xf3]); // mov ebx, esi
        code.extend_from_slice(&[0xcd, 0x80]);
        // iov at esi+0x100: {base=esi, len=5}
        // mov dword [esi+0x100], esi; mov dword [esi+0x104], 5
        code.extend_from_slice(&[0x89, 0xb6, 0x00, 0x01, 0x00, 0x00]);
        code.extend_from_slice(&[0xc7, 0x86, 0x04, 0x01, 0x00, 0x00, 5, 0, 0, 0]);
        // writev(1, esi+0x100, 1)
        code.extend_from_slice(&[0xb8, 146, 0, 0, 0]);
        code.extend_from_slice(&[0xbb, 1, 0, 0, 0]);
        code.extend_from_slice(&[0x8d, 0x8e, 0x00, 0x01, 0x00, 0x00]);
        code.extend_from_slice(&[0xba, 1, 0, 0, 0]);
        code.extend_from_slice(&[0xcd, 0x80]);
        // Save uname buffer across mmap2 (which uses esi for flags).
        code.push(0x56); // push esi
        // mmap2(0, 4096, 3, 0x22, -1, 0) -> returns addr in eax
        code.extend_from_slice(&[0xb8, 192, 0, 0, 0]);
        code.extend_from_slice(&[0x31, 0xdb]);
        code.extend_from_slice(&[0xb9, 0x00, 0x10, 0x00, 0x00]);
        code.extend_from_slice(&[0xba, 3, 0, 0, 0]);
        code.extend_from_slice(&[0xbe, 0x22, 0x00, 0x00, 0x00]);
        code.extend_from_slice(&[0xbf, 0xff, 0xff, 0xff, 0xff]);
        code.extend_from_slice(&[0x31, 0xed]);
        code.extend_from_slice(&[0xcd, 0x80]);
        code.push(0x5e); // pop esi
        // Write user_desc at eax: entry=-1, base=esi, limit=0xfffff, flags=0x51
        code.extend_from_slice(&[0x89, 0xc3]); // ebx = user_desc
        code.extend_from_slice(&[0xc7, 0x03, 0xff, 0xff, 0xff, 0xff]); // entry = -1
        code.extend_from_slice(&[0x89, 0x73, 0x04]); // base = esi
        code.extend_from_slice(&[0xc7, 0x43, 0x08, 0xff, 0xff, 0x0f, 0x00]); // limit
        code.extend_from_slice(&[0xc7, 0x43, 0x0c, 0x51, 0x00, 0x00, 0x00]); // flags
        // set_thread_area(ebx)
        code.extend_from_slice(&[0xb8, 243, 0, 0, 0]);
        code.extend_from_slice(&[0xcd, 0x80]);
        // Load GS = (entry_number << 3) | 3
        code.extend_from_slice(&[0x8b, 0x03]); // mov eax, [ebx]
        code.extend_from_slice(&[0xc1, 0xe0, 0x03]); // shl eax, 3
        code.extend_from_slice(&[0x0c, 0x03]); // or al, 3
        code.extend_from_slice(&[0x8e, 0xe8]); // mov gs, ax
        // Read first byte of "Linux" through GS:[0] = 'L' (76)
        code.extend_from_slice(&[0x65, 0x0f, 0xb6, 0x1d, 0, 0, 0, 0]); // movzx ebx, byte gs:[0]
        // exit_group(ebx)
        code.extend_from_slice(&[0xb8, 252, 0, 0, 0]);
        code.extend_from_slice(&[0xcd, 0x80]);

        let elf = build_elf32(base, &code, false);
        let mut proc = LinuxProcess::load(&elf, &["test".into()]).unwrap();
        proc.output = OutputSink::Buffer(Vec::new());
        let exit = proc.run_budget(1000).unwrap();
        assert_eq!(exit, Some(b'L' as i32));
        match proc.output {
            OutputSink::Buffer(buf) => assert_eq!(buf, b"Linux"),
            OutputSink::Stdio => unreachable!(),
        }
    }

    #[test]
    fn elf32_compiled_pil_block_and_smc_fallback() {
        use crate::native_application::DinePilCtx;
        unsafe extern "C" fn mock_block(ctx: *mut DinePilCtx, _budget: u32) {
            if (*ctx).eip == 0x0804_8100 {
                // Emulate mov eax, 7 (at 0x0804_8100, len 5)
                (*ctx).regs[0] = 7;
                (*ctx).eip = 0x0804_8105;
                (*ctx).steps_done = 1;
                (*ctx).exit_kind = 0;
            } else {
                (*ctx).exit_kind = 1;
            }
        }
        // mov eax, 7; mov ebx, eax; mov eax, 252; int 0x80
        let code = [
            0xb8, 7, 0, 0, 0, // 0x0804_8100
            0x89, 0xc3, // 0x0804_8105
            0xb8, 252, 0, 0, 0,
            0xcd, 0x80,
        ];
        let elf = build_elf32(0x0804_8000, &code, true);
        let mut proc = LinuxProcess::load(&elf, &["smc".into()]).unwrap();
        let mut mask = vec![0u8; proc.code_len];
        mask[0x100] = 2; // leader at 0x0804_8100
        mask[0x101..0x105].fill(1); // remaining bytes of `mov eax, 7`
        proc.attach_compiled(mock_block, mask);
        let exit = proc.run_budget(100).unwrap();
        assert_eq!(exit, Some(7));
        assert_eq!(proc.compiled_blocks, 1);
        assert_eq!(proc.compiled_instructions, 1);

        // Now patch the immediate byte in the writable PT_LOAD to 99 and verify SMC fallback.
        let mut proc2 = LinuxProcess::load(&elf, &["smc".into()]).unwrap();
        let mut mask2 = vec![0u8; proc2.code_len];
        mask2[0x100] = 2;
        mask2[0x101..0x105].fill(1);
        proc2.attach_compiled(mock_block, mask2);
        proc2.write_user_bytes(0x0804_8101, &[99]).unwrap();
        let exit2 = proc2.run_budget(100).unwrap();
        assert_eq!(exit2, Some(99));
        assert_eq!(proc2.compiled_blocks, 0);
    }

    #[test]
    fn elf32_sysroot_resolves_safely_and_handles_dev_null() {
        let base = 0x0804_8000u32;
        let code = [0xb8, 252, 0, 0, 0, 0xbb, 0, 0, 0, 0, 0xcd, 0x80];
        let elf = build_elf32(base, &code, false);
        let mut proc = LinuxProcess::load(&elf, &["sysroot".into()]).unwrap();

        let tmp = std::env::temp_dir().join(format!("pil-linux-sysroot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("etc")).unwrap();
        std::fs::write(tmp.join("etc/hello"), b"hi").unwrap();
        proc.sysroot = Some(tmp.clone());

        match proc.resolve_guest_path("/dev/null") {
            Ok(ResolvedPath::NullDevice) => {}
            _ => panic!("expected /dev/null to resolve to NullDevice"),
        }
        match proc.resolve_guest_path("/etc/hello") {
            Ok(ResolvedPath::Host(p)) => assert_eq!(p, tmp.join("etc").join("hello")),
            _ => panic!("expected /etc/hello inside sysroot"),
        }
        match proc.resolve_guest_path("/../../outside") {
            Ok(ResolvedPath::Host(p)) => assert_eq!(p, tmp.join("outside")),
            _ => panic!("traversal must clamp inside sysroot"),
        }

        // Exercise Fd::Null read (EOF 0) and write (discards, returns len).
        proc.fds.insert(7, Fd::Null);
        assert_eq!(proc.sys_read(7, base + 0x100, 4), 0);
        assert_eq!(proc.sys_write(7, base + 0x100, 4), 4);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
