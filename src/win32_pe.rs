//! Win32 PE32 loader, hybrid guest DLL loader, and core Rust builtin API layer.
//!
//! Lives strictly inside the shared `dine` library so compiled guest
//! applications carry zero Windows- or OS-specific code. Builtin system DLLs
//! (`kernel32.dll`, `user32.dll`, `advapi32.dll`) dispatch to portable Rust
//! handlers over `INT 0x81` thunks, while non-builtin DLLs (original Win95
//! helper DLLs or application DLLs) are loaded, relocated, and executed as
//! guest x86 code with full import/export resolution and `DllMain` startup.
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::address::{CpuModel, SegmentAccess, SegmentCache, SegmentRegister, DEBUG_RESET, TR_RESET};
use crate::fpu::{self, Fpu};
use crate::guest::{Image, Operation, SYSTEM_RANGES};
#[cfg(any(feature = "dine-library", test))]
use crate::memory::CodeStamp;
use crate::{Cpu, ExecError, MemWidth, Ram};

const IMAGE_FILE_MACHINE_I386: u16 = 0x014c;
const IMAGE_NT_OPTIONAL_HDR32_MAGIC: u16 = 0x010b;
const IMAGE_FILE_DLL: u16 = 0x2000;
const IMAGE_SCN_MEM_WRITE: u32 = 0x8000_0000;
const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;
const IMAGE_SCN_CNT_CODE: u32 = 0x0000_0020;
const IMAGE_REL_BASED_ABSOLUTE: u16 = 0;
const IMAGE_REL_BASED_HIGHLOW: u16 = 3;

const PAGE_SIZE: u32 = 0x1000;
const PAGE_MASK: u32 = !0xfff;
const DEFAULT_RAM_BYTES: usize = 16 * 1024 * 1024;

const GDT_PHYS_BASE: u32 = 0x1000;
const GDT_VADDR: u32 = 0xffff_0000;
const GDT_ENTRIES: usize = 16;
const USER_CS_SEL: u16 = (4 << 3) | 3; // 0x23
const USER_DS_SEL: u16 = (5 << 3) | 3; // 0x2b
const USER_FS_SEL: u16 = (6 << 3) | 3; // 0x33 (TEB)

const USER_STACK_BASE: u32 = 0x0010_0000;
const USER_STACK_SIZE: u32 = 0x0010_0000; // 1 MiB
const DLL_ARENA_START: u32 = 0x1000_0000;
const HEAP_ARENA_START: u32 = 0x2000_0000;
const VALLOC_ARENA_START: u32 = 0x3000_0000;
const PROC_DATA_VADDR: u32 = 0x7ffd_c000;
const TEB_VADDR: u32 = 0x7ffd_e000;
const PEB_VADDR: u32 = 0x7ffd_f000;
const THUNK_VADDR: u32 = 0x7ffe_0000;
const THUNK_AREA_SIZE: u32 = 0x1_0000;
const EXIT_SENTINEL: u32 = 0x7ffe_fff8;
const MAX_THUNKS: usize = 8176;

const PTE_P: u32 = 1 << 0;
const PTE_RW: u32 = 1 << 1;
const PTE_U: u32 = 1 << 2;
const PTE_A: u32 = 1 << 5;
const PTE_D: u32 = 1 << 6;

const STD_INPUT_HANDLE: u32 = 0xffff_fff6; // -10
const STD_OUTPUT_HANDLE: u32 = 0xffff_fff5; // -11
const STD_ERROR_HANDLE: u32 = 0xffff_fff4; // -12
const INVALID_HANDLE_VALUE: u32 = 0xffff_ffff;
const HANDLE_STDIN: u32 = 0x100;
const HANDLE_STDOUT: u32 = 0x104;
const HANDLE_STDERR: u32 = 0x108;

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_PROC_NOT_FOUND: u32 = 127;
const ERROR_MOD_NOT_FOUND: u32 = 126;

const MAX_CODE_SPAN: usize = crate::dos::MAX_FILE;

#[derive(Clone, Copy, Debug, Default)]
struct DataDir {
    rva: u32,
    size: u32,
}

#[derive(Clone, Debug)]
struct Section {
    virtual_size: u32,
    virtual_address: u32,
    size_of_raw_data: u32,
    pointer_to_raw_data: u32,
    characteristics: u32,
}

#[derive(Clone, Debug)]
struct Pe32 {
    entry_rva: u32,
    image_base: u32,
    size_of_image: u32,
    size_of_headers: u32,
    characteristics: u16,
    export_dir: DataDir,
    import_dir: DataDir,
    reloc_dir: DataDir,
    sections: Vec<Section>,
}

impl Pe32 {
    fn is_dll(&self) -> bool {
        self.characteristics & IMAGE_FILE_DLL != 0
    }
}

fn rd16(b: &[u8], off: usize) -> Result<u16, String> {
    let s = b.get(off..off + 2).ok_or("truncated PE32 header")?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn rd32(b: &[u8], off: usize) -> Result<u32, String> {
    let s = b.get(off..off + 4).ok_or("truncated PE32 header")?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Fast check distinguishing PE executables from 16-bit DOS MZ executables.
pub(crate) fn is_pe(bytes: &[u8]) -> bool {
    if bytes.len() < 0x40 || &bytes[..2] != b"MZ" {
        return false;
    }
    let e_lfanew = u32::from_le_bytes([bytes[0x3c], bytes[0x3d], bytes[0x3e], bytes[0x3f]]) as usize;
    e_lfanew >= 0x40 && bytes.get(e_lfanew..e_lfanew + 4) == Some(b"PE\0\0")
}

fn parse_pe32(bytes: &[u8]) -> Result<Pe32, String> {
    if !is_pe(bytes) {
        return Err("not a valid PE32 executable".into());
    }
    let pe_off = rd32(bytes, 0x3c)? as usize;
    let coff_off = pe_off + 4;
    let machine = rd16(bytes, coff_off)?;
    if machine != IMAGE_FILE_MACHINE_I386 {
        return Err(format!(
            "only i386 PE32 binaries are supported (machine={machine:#06x})"
        ));
    }
    let num_sections = rd16(bytes, coff_off + 2)? as usize;
    let size_of_optional = rd16(bytes, coff_off + 16)? as usize;
    let characteristics = rd16(bytes, coff_off + 18)?;

    let opt_off = coff_off + 20;
    if size_of_optional < 96 || opt_off + size_of_optional > bytes.len() {
        return Err("PE32 optional header is truncated or too small".into());
    }
    let magic = rd16(bytes, opt_off)?;
    if magic != IMAGE_NT_OPTIONAL_HDR32_MAGIC {
        return Err(format!(
            "only 32-bit PE32 binaries are supported (optional magic={magic:#06x}; PE32+ is not supported)"
        ));
    }
    let entry_rva = rd32(bytes, opt_off + 16)?;
    let image_base = rd32(bytes, opt_off + 28)?;
    let size_of_image = rd32(bytes, opt_off + 56)?;
    let size_of_headers = rd32(bytes, opt_off + 60)?;
    let num_dirs = rd32(bytes, opt_off + 92)? as usize;

    let read_dir = |idx: usize| -> Result<DataDir, String> {
        if idx >= num_dirs || 96 + (idx + 1) * 8 > size_of_optional {
            return Ok(DataDir::default());
        }
        let off = opt_off + 96 + idx * 8;
        Ok(DataDir {
            rva: rd32(bytes, off)?,
            size: rd32(bytes, off + 4)?,
        })
    };
    let export_dir = read_dir(0)?;
    let import_dir = read_dir(1)?;
    let reloc_dir = read_dir(5)?;

    let sec_off = opt_off + size_of_optional;
    let sec_end = sec_off
        .checked_add(num_sections.checked_mul(40).ok_or("PE32 section table overflow")?)
        .ok_or("PE32 section table overflow")?;
    if sec_end > bytes.len() {
        return Err("PE32 section table exceeds file size".into());
    }
    let mut sections = Vec::with_capacity(num_sections);
    for i in 0..num_sections {
        let s = sec_off + i * 40;
        let virtual_size = rd32(bytes, s + 8)?;
        let virtual_address = rd32(bytes, s + 12)?;
        let size_of_raw_data = rd32(bytes, s + 16)?;
        let pointer_to_raw_data = rd32(bytes, s + 20)?;
        let characteristics = rd32(bytes, s + 36)?;
        if size_of_raw_data > 0 {
            let raw_end = (pointer_to_raw_data as usize)
                .checked_add(size_of_raw_data as usize)
                .ok_or("PE32 section raw range overflow")?;
            if raw_end > bytes.len() {
                return Err("PE32 section data exceeds file size".into());
            }
        }
        sections.push(Section {
            virtual_size,
            virtual_address,
            size_of_raw_data,
            pointer_to_raw_data,
            characteristics,
        });
    }
    if size_of_image == 0 || image_base.checked_add(size_of_image).is_none() {
        return Err("invalid PE32 image_base/size_of_image".into());
    }
    Ok(Pe32 {
        entry_rva,
        image_base,
        size_of_image,
        size_of_headers,
        characteristics,
        export_dir,
        import_dir,
        reloc_dir,
        sections,
    })
}

/// Validate a 32-bit i386 PE executable image.
#[cfg(any(feature = "dine-library", test))]
pub(crate) fn validate_pe32(bytes: &[u8]) -> Result<(), String> {
    parse_pe32(bytes).map(|_| ())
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

fn teb_data_cache() -> SegmentCache {
    SegmentCache {
        base: TEB_VADDR,
        limit: 0x0fff,
        access: SegmentAccess::Data {
            writable: true,
            expand_down: false,
            big: true,
            dpl: 3,
        },
    }
}

fn encode_gdt_entry(base: u32, limit: u32, access: u8, gran: u8) -> [u8; 8] {
    let mut e = [0u8; 8];
    e[0..2].copy_from_slice(&(limit as u16).to_le_bytes());
    e[2..4].copy_from_slice(&(base as u16).to_le_bytes());
    e[4] = (base >> 16) as u8;
    e[5] = access;
    e[6] = ((limit >> 16) as u8 & 0x0f) | (gran & 0xf0);
    e[7] = (base >> 24) as u8;
    e
}

fn is_builtin_dll(name_lower: &str) -> bool {
    matches!(
        name_lower,
        "kernel32.dll" | "kernel32" | "user32.dll" | "user32" | "advapi32.dll" | "advapi32"
    )
}

fn normalize_dll_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).to_ascii_lowercase();
    if base.ends_with(".dll") {
        base
    } else {
        format!("{base}.dll")
    }
}

#[derive(Clone)]
enum ApiTarget {
    Builtin { dll: String, name: String },
    Placeholder { dll: String, name: String },
}

#[derive(Clone)]
struct LoadedModule {
    base: u32,
    is_builtin: bool,
    exports_by_name: BTreeMap<String, u32>,
    exports_by_ordinal: BTreeMap<u16, u32>,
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

pub(crate) struct Win32Process {
    pub(crate) cpu: Cpu,
    pub(crate) image: Image,
    pub(crate) ram: Ram,
    fpu: Fpu,
    next_frame: u32,
    total_frames: u32,
    pub(crate) code_base: u32,
    pub(crate) code_len: usize,
    image_base: u32,
    entry_va: u32,
    dll_next_base: u32,
    heap_next: u32,
    heap_allocs: BTreeMap<u32, u32>,
    valloc_next: u32,
    proc_data_next: u32,
    cmdline_a_ptr: u32,
    cmdline_w_ptr: u32,
    env_a_ptr: u32,
    last_error: u32,
    tls_slots: Vec<Option<u32>>,
    modules: BTreeMap<String, LoadedModule>,
    pending_dllmains: Vec<(u32, u32)>,
    thunks: Vec<ApiTarget>,
    thunk_map: BTreeMap<(String, String), u32>,
    files: BTreeMap<u32, File>,
    next_handle: u32,
    search_dirs: Vec<PathBuf>,
    allow_missing_dlls: bool,
    module_name: String,
    start_instant: Instant,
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

impl Win32Process {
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
            let flags =
                PTE_P | PTE_A | if user { PTE_U } else { 0 } | if writable { PTE_RW | PTE_D } else { 0 };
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

    fn write_supervisor_bytes(&mut self, vaddr: u32, data: &[u8]) -> Result<(), String> {
        for (i, &byte) in data.iter().enumerate() {
            let at = vaddr.wrapping_add(i as u32);
            self.ram
                .store_as(false, at, MemWidth::Byte, u32::from(byte))
                .map_err(|e| format!("PE load write at {at:#010x} failed: {e:?}"))?;
        }
        Ok(())
    }

    fn write_supervisor_u32(&mut self, vaddr: u32, val: u32) -> Result<(), String> {
        self.write_supervisor_bytes(vaddr, &val.to_le_bytes())
    }

    fn read_supervisor_u32(&self, vaddr: u32) -> Result<u32, String> {
        let mut bytes = [0u8; 4];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = self
                .ram
                .diagnostic_ram_byte(vaddr.wrapping_add(i as u32))
                .ok_or_else(|| format!("unmapped PE address {:#010x}", vaddr.wrapping_add(i as u32)))?;
        }
        Ok(u32::from_le_bytes(bytes))
    }

    fn read_supervisor_cstr(&self, vaddr: u32) -> Result<String, String> {
        let mut out = Vec::new();
        for i in 0..512u32 {
            let b = self
                .ram
                .diagnostic_ram_byte(vaddr.wrapping_add(i))
                .ok_or_else(|| format!("unmapped PE string at {:#010x}", vaddr.wrapping_add(i)))?;
            if b == 0 {
                return String::from_utf8(out).map_err(|_| "invalid UTF-8 in PE string".into());
            }
            out.push(b);
        }
        Err("PE string exceeds bound".into())
    }

    fn read_user_u32(&self, vaddr: u32) -> Result<u32, ExecError> {
        self.ram
            .load(vaddr, MemWidth::Dword)
            .map_err(|f| f.error(self.cpu.eip))
    }

    fn read_user_bytes(&self, vaddr: u32, len: usize) -> Result<Vec<u8>, ()> {
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            let addr = vaddr.checked_add(i as u32).ok_or(())?;
            let b = self.ram.load(addr, MemWidth::Byte).map_err(|_| ())? as u8;
            out.push(b);
        }
        Ok(out)
    }

    fn read_user_cstr(&self, vaddr: u32, max_len: usize) -> Result<String, ()> {
        if vaddr == 0 {
            return Err(());
        }
        let mut buf = Vec::new();
        for i in 0..max_len {
            let addr = vaddr.checked_add(i as u32).ok_or(())?;
            let b = self.ram.load(addr, MemWidth::Byte).map_err(|_| ())? as u8;
            if b == 0 {
                return Ok(String::from_utf8_lossy(&buf).into_owned());
            }
            buf.push(b);
        }
        Err(())
    }

    fn write_user_bytes(&mut self, vaddr: u32, data: &[u8]) -> Result<(), ()> {
        for i in 0..data.len() {
            let addr = vaddr.checked_add(i as u32).ok_or(())?;
            self.ram.check_write(addr, MemWidth::Byte).map_err(|_| ())?;
        }
        for (i, &b) in data.iter().enumerate() {
            self.ram
                .store(vaddr.wrapping_add(i as u32), MemWidth::Byte, u32::from(b))
                .map_err(|_| ())?;
        }
        #[cfg(any(feature = "dine-library", test))]
        if let Some(c) = self.compiled.as_mut() {
            let ws = u64::from(vaddr);
            let we = ws + data.len() as u64;
            let cs = u64::from(self.code_base);
            let ce = cs + self.code_len as u64;
            if ws < ce && we > cs {
                c.code_dirty = true;
            }
        }
        Ok(())
    }

    fn write_user_u32(&mut self, vaddr: u32, val: u32) -> Result<(), ()> {
        self.write_user_bytes(vaddr, &val.to_le_bytes())
    }

    fn write_user_u16(&mut self, vaddr: u32, val: u16) -> Result<(), ()> {
        self.write_user_bytes(vaddr, &val.to_le_bytes())
    }

    fn alloc_proc_data(&mut self, bytes: &[u8]) -> Result<u32, String> {
        let aligned = (self.proc_data_next + 3) & !3;
        if aligned + bytes.len() as u32 > PROC_DATA_VADDR + PAGE_SIZE {
            return Err("process static data page full".into());
        }
        self.write_supervisor_bytes(aligned, bytes)?;
        self.proc_data_next = aligned + bytes.len() as u32;
        Ok(aligned)
    }

    fn alloc_thunk(&mut self, target: ApiTarget) -> Result<u32, String> {
        let (dll, name) = match &target {
            ApiTarget::Builtin { dll, name } | ApiTarget::Placeholder { dll, name } => {
                (dll.clone(), name.clone())
            }
        };
        if let Some(&va) = self.thunk_map.get(&(dll.clone(), name.clone())) {
            return Ok(va);
        }
        if self.thunks.len() >= MAX_THUNKS {
            return Err("Win32 thunk table exhausted".into());
        }
        let idx = self.thunks.len();
        let va = THUNK_VADDR + (idx as u32) * 8;
        self.thunks.push(target);
        self.thunk_map.insert((dll, name), va);
        self.write_supervisor_bytes(va, &[0xcd, 0x81, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc])?;
        Ok(va)
    }

    fn find_dll_file(&self, dll_name: &str) -> Option<PathBuf> {
        let target_lower = normalize_dll_name(dll_name);
        for dir in &self.search_dirs {
            let direct = dir.join(&target_lower);
            if direct.is_file() {
                return Some(direct);
            }
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() {
                    if let Some(fname) = p.file_name().and_then(|n| n.to_str()) {
                        if fname.to_ascii_lowercase() == target_lower {
                            return Some(p);
                        }
                    }
                }
            }
        }
        None
    }

    fn apply_relocations(&mut self, base: u32, preferred: u32, reloc_dir: DataDir) -> Result<(), String> {
        if base == preferred || reloc_dir.rva == 0 || reloc_dir.size == 0 {
            return Ok(());
        }
        let delta = base.wrapping_sub(preferred);
        let mut off = 0u32;
        while off + 8 <= reloc_dir.size {
            let block_va = base.wrapping_add(reloc_dir.rva).wrapping_add(off);
            let page_rva = self.read_supervisor_u32(block_va)?;
            let block_size = self.read_supervisor_u32(block_va + 4)?;
            if block_size < 8 || off + block_size > reloc_dir.size {
                break;
            }
            let entries = (block_size - 8) / 2;
            for i in 0..entries {
                let ent_va = block_va + 8 + i * 2;
                let lo = self
                    .ram
                    .diagnostic_ram_byte(ent_va)
                    .ok_or("unmapped PE reloc entry")?;
                let hi = self
                    .ram
                    .diagnostic_ram_byte(ent_va + 1)
                    .ok_or("unmapped PE reloc entry")?;
                let entry = u16::from_le_bytes([lo, hi]);
                let kind = entry >> 12;
                let page_off = u32::from(entry & 0x0fff);
                match kind {
                    IMAGE_REL_BASED_ABSOLUTE => {}
                    IMAGE_REL_BASED_HIGHLOW => {
                        let target_va = base.wrapping_add(page_rva).wrapping_add(page_off);
                        let old = self.read_supervisor_u32(target_va)?;
                        self.write_supervisor_u32(target_va, old.wrapping_add(delta))?;
                    }
                    other => {
                        return Err(format!("unsupported PE base relocation type {other}"));
                    }
                }
            }
            off += block_size;
        }
        Ok(())
    }

    fn parse_exports(
        &self,
        base: u32,
        export_dir: DataDir,
    ) -> Result<(BTreeMap<String, u32>, BTreeMap<u16, u32>), String> {
        let mut by_name = BTreeMap::new();
        let mut by_ord = BTreeMap::new();
        if export_dir.rva == 0 || export_dir.size < 40 {
            return Ok((by_name, by_ord));
        }
        let exp = base.wrapping_add(export_dir.rva);
        let ord_base = self.read_supervisor_u32(exp + 16)?;
        let num_funcs = self.read_supervisor_u32(exp + 20)?;
        let num_names = self.read_supervisor_u32(exp + 24)?;
        let addr_funcs = base.wrapping_add(self.read_supervisor_u32(exp + 28)?);
        let addr_names = base.wrapping_add(self.read_supervisor_u32(exp + 32)?);
        let addr_name_ords = base.wrapping_add(self.read_supervisor_u32(exp + 36)?);

        for i in 0..num_funcs {
            let func_rva = self.read_supervisor_u32(addr_funcs + i * 4)?;
            if func_rva != 0 {
                let ord = ord_base.wrapping_add(i) as u16;
                by_ord.insert(ord, base.wrapping_add(func_rva));
            }
        }
        for i in 0..num_names {
            let name_rva = self.read_supervisor_u32(addr_names + i * 4)?;
            let ord_va = addr_name_ords + i * 2;
            let lo = self.ram.diagnostic_ram_byte(ord_va).unwrap_or(0);
            let hi = self.ram.diagnostic_ram_byte(ord_va + 1).unwrap_or(0);
            let idx = u16::from_le_bytes([lo, hi]) as u32;
            if idx < num_funcs {
                let func_rva = self.read_supervisor_u32(addr_funcs + idx * 4)?;
                if func_rva != 0 {
                    if let Ok(name) = self.read_supervisor_cstr(base.wrapping_add(name_rva)) {
                        by_name.insert(name, base.wrapping_add(func_rva));
                    }
                }
            }
        }
        Ok((by_name, by_ord))
    }

    fn load_module(
        &mut self,
        name_lower: &str,
        bytes: &[u8],
        force_relocate: bool,
    ) -> Result<LoadedModule, String> {
        let pe = parse_pe32(bytes)?;
        let base = if force_relocate {
            let b = self.dll_next_base;
            let aligned_size = (pe.size_of_image.saturating_add(0xffff)) & !0xffff;
            self.dll_next_base = b.saturating_add(aligned_size.max(0x1_0000));
            b
        } else {
            pe.image_base
        };

        // Map headers and each section with its write permissions.
        let hdr_len = pe.size_of_headers.min(bytes.len() as u32).max(PAGE_SIZE.min(pe.size_of_image));
        self.map_range(base, hdr_len, true, false)?;
        let copy_hdr = (pe.size_of_headers as usize).min(bytes.len());
        self.write_supervisor_bytes(base, &bytes[..copy_hdr])?;

        for sec in &pe.sections {
            let span = sec.virtual_size.max(sec.size_of_raw_data);
            if span == 0 {
                continue;
            }
            let writable = sec.characteristics & IMAGE_SCN_MEM_WRITE != 0;
            self.map_range(base.wrapping_add(sec.virtual_address), span, true, writable)?;
            if sec.size_of_raw_data > 0 {
                let raw_start = sec.pointer_to_raw_data as usize;
                let raw_end = raw_start + sec.size_of_raw_data as usize;
                self.write_supervisor_bytes(
                    base.wrapping_add(sec.virtual_address),
                    &bytes[raw_start..raw_end],
                )?;
            }
        }

        // Apply base relocations if loaded at a non-preferred address.
        self.apply_relocations(base, pe.image_base, pe.reloc_dir)?;

        let (exports_by_name, exports_by_ordinal) = self.parse_exports(base, pe.export_dir)?;
        let entry_va = if pe.entry_rva != 0 {
            base.wrapping_add(pe.entry_rva)
        } else {
            0
        };
        let module = LoadedModule {
            base,
            is_builtin: false,
            exports_by_name,
            exports_by_ordinal,
        };
        // Insert before resolving imports to avoid infinite recursion on cyclic DLLs.
        self.modules.insert(name_lower.to_owned(), module.clone());
        self.resolve_imports(base, pe.import_dir)?;
        if pe.is_dll() && entry_va != 0 {
            self.pending_dllmains.push((base, entry_va));
        }
        Ok(module)
    }

    fn load_guest_dll(&mut self, dll_name: &str) -> Result<LoadedModule, String> {
        let lower = normalize_dll_name(dll_name);
        if let Some(m) = self.modules.get(&lower) {
            return Ok(m.clone());
        }
        let path = self
            .find_dll_file(&lower)
            .ok_or_else(|| format!("guest DLL not found: {dll_name} (set PIL_WIN32_DLL_PATH or place beside executable)"))?;
        let bytes = fs::read(&path).map_err(|e| format!("reading DLL {}: {e}", path.display()))?;
        self.load_module(&lower, &bytes, true)
    }

    fn resolve_imports(&mut self, base: u32, import_dir: DataDir) -> Result<(), String> {
        if import_dir.rva == 0 || import_dir.size < 20 {
            return Ok(());
        }
        let mut desc_va = base.wrapping_add(import_dir.rva);
        loop {
            let orig_ft = self.read_supervisor_u32(desc_va)?;
            let name_rva = self.read_supervisor_u32(desc_va + 12)?;
            let first_ft = self.read_supervisor_u32(desc_va + 16)?;
            if orig_ft == 0 && name_rva == 0 && first_ft == 0 {
                break;
            }
            let dll_name = self.read_supervisor_cstr(base.wrapping_add(name_rva))?;
            let dll_lower = normalize_dll_name(&dll_name);
            let lookup_rva = if orig_ft != 0 { orig_ft } else { first_ft };
            let mut idx = 0u32;
            loop {
                let entry_val = self.read_supervisor_u32(base.wrapping_add(lookup_rva) + idx * 4)?;
                if entry_val == 0 {
                    break;
                }
                let by_ord = entry_val & 0x8000_0000 != 0;
                let (ord, sym_name) = if by_ord {
                    ((entry_val & 0xffff) as u16, format!("#{ord}", ord = entry_val & 0xffff))
                } else {
                    let hint_name_va = base.wrapping_add(entry_val);
                    (0, self.read_supervisor_cstr(hint_name_va + 2)?)
                };
                let target_va = if is_builtin_dll(&dll_lower) {
                    self.alloc_thunk(ApiTarget::Builtin {
                        dll: dll_lower.clone(),
                        name: sym_name,
                    })?
                } else if self.allow_missing_dlls {
                    self.alloc_thunk(ApiTarget::Placeholder {
                        dll: dll_lower.clone(),
                        name: sym_name,
                    })?
                } else {
                    let dll_mod = self.load_guest_dll(&dll_lower)?;
                    if by_ord {
                        *dll_mod
                            .exports_by_ordinal
                            .get(&ord)
                            .ok_or_else(|| format!("missing ordinal {ord} in {dll_name}"))?
                    } else {
                        *dll_mod
                            .exports_by_name
                            .get(&sym_name)
                            .ok_or_else(|| format!("missing export {sym_name} in {dll_name}"))?
                    }
                };
                self.write_supervisor_u32(base.wrapping_add(first_ft) + idx * 4, target_va)?;
                idx += 1;
            }
            desc_va = desc_va.wrapping_add(20);
        }
        Ok(())
    }

    fn compute_code_span(pe: &Pe32) -> (u32, usize) {
        let exec_secs: Vec<&Section> = pe
            .sections
            .iter()
            .filter(|s| {
                (s.characteristics & (IMAGE_SCN_MEM_EXECUTE | IMAGE_SCN_CNT_CODE) != 0)
                    && s.virtual_size.max(s.size_of_raw_data) > 0
            })
            .collect();
        if !exec_secs.is_empty() {
            let lo = exec_secs
                .iter()
                .map(|s| pe.image_base.wrapping_add(s.virtual_address))
                .min()
                .unwrap();
            let hi = exec_secs
                .iter()
                .map(|s| {
                    pe.image_base
                        .wrapping_add(s.virtual_address)
                        .saturating_add(s.virtual_size.max(s.size_of_raw_data))
                })
                .max()
                .unwrap();
            let span = (hi - lo) as usize;
            if span <= MAX_CODE_SPAN {
                return (lo, span);
            }
        }
        for s in &pe.sections {
            let span = s.virtual_size.max(s.size_of_raw_data);
            if pe.entry_rva >= s.virtual_address
                && pe.entry_rva < s.virtual_address.saturating_add(span)
            {
                return (
                    pe.image_base.wrapping_add(s.virtual_address),
                    (span as usize).min(MAX_CODE_SPAN),
                );
            }
        }
        (pe.image_base, (pe.size_of_image as usize).min(MAX_CODE_SPAN))
    }

    fn default_search_dirs(exe_path: Option<&Path>) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(p) = exe_path {
            if let Some(parent) = p.parent() {
                dirs.push(parent.to_path_buf());
            }
        }
        if let Ok(env_paths) = std::env::var("PIL_WIN32_DLL_PATH") {
            let sep = if cfg!(windows) { ';' } else { ':' };
            for part in env_paths.split(sep).filter(|s| !s.is_empty()) {
                dirs.push(PathBuf::from(part));
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            dirs.push(cwd);
        }
        dirs
    }

    pub(crate) fn load(
        bytes: &[u8],
        argv: &[String],
        search_dirs: Vec<PathBuf>,
        allow_missing_dlls: bool,
    ) -> Result<Self, String> {
        let pe = parse_pe32(bytes)?;
        let ram = Ram::new(DEFAULT_RAM_BYTES);
        let module_name = argv
            .first()
            .cloned()
            .unwrap_or_else(|| "application".to_owned());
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
                    teb_data_cache(),
                    flat_data_cache(3),
                ],
                selectors: [USER_DS_SEL, USER_CS_SEL, USER_DS_SEL, USER_DS_SEL, USER_FS_SEL, 0],
                msw: 0x11,
                real_mode: false,
                ss_shadow: 0,
                sti_shadow: 0,
                tables: [(GDT_ENTRIES as u16 * 8 - 1, GDT_VADDR), (0, 0)],
                controls: [0, 0],
                flag_checkpoint: None,
                ldt_tr: [Default::default(), TR_RESET],
                paging: true,
                debug: DEBUG_RESET,
                cpu_model: CpuModel::I686,
                cr0_hi: 0x8000,
                cr4: 0,
            },
            ram,
            fpu: Fpu::present(),
            next_frame: 2, // frame 0 = PD, frame 1 = GDT
            total_frames: (DEFAULT_RAM_BYTES / PAGE_SIZE as usize) as u32,
            code_base: 0,
            code_len: 0,
            image_base: pe.image_base,
            entry_va: pe.image_base.wrapping_add(pe.entry_rva),
            dll_next_base: DLL_ARENA_START,
            heap_next: HEAP_ARENA_START,
            heap_allocs: BTreeMap::new(),
            valloc_next: VALLOC_ARENA_START,
            proc_data_next: PROC_DATA_VADDR,
            cmdline_a_ptr: 0,
            cmdline_w_ptr: 0,
            env_a_ptr: 0,
            last_error: 0,
            tls_slots: Vec::new(),
            modules: BTreeMap::new(),
            pending_dllmains: Vec::new(),
            thunks: Vec::new(),
            thunk_map: BTreeMap::new(),
            files: BTreeMap::new(),
            next_handle: 0x200,
            search_dirs,
            allow_missing_dlls,
            module_name,
            start_instant: Instant::now(),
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

        // Install supervisor GDT at frame 1 mapped at GDT_VADDR.
        let mut gdt = [0u8; GDT_ENTRIES * 8];
        gdt[4 * 8..5 * 8].copy_from_slice(&encode_gdt_entry(0, 0xfffff, 0xfb, 0xcf));
        gdt[5 * 8..6 * 8].copy_from_slice(&encode_gdt_entry(0, 0xfffff, 0xf3, 0xcf));
        gdt[6 * 8..7 * 8].copy_from_slice(&encode_gdt_entry(TEB_VADDR, 0x0fff, 0xf3, 0x40));
        proc.ram
            .physical(|r| r.write_bytes(GDT_PHYS_BASE, &gdt))
            .map_err(|e| format!("GDT init failed: {e:?}"))?;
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

        proc.ram.set_paging(proc.image.segment_state().ram_paging());

        // Map process data page, TEB, PEB, thunk table, stack, and initial heap.
        proc.map_range(PROC_DATA_VADDR, PAGE_SIZE, true, false)?;
        proc.map_range(TEB_VADDR, PAGE_SIZE, true, true)?;
        proc.map_range(PEB_VADDR, PAGE_SIZE, true, true)?;
        proc.map_range(THUNK_VADDR, THUNK_AREA_SIZE, true, false)?;
        proc.map_range(USER_STACK_BASE, USER_STACK_SIZE, true, true)?;
        proc.map_range(HEAP_ARENA_START, PAGE_SIZE * 16, true, true)?;

        // Write exit sentinel (INT 0x82) at EXIT_SENTINEL.
        proc.write_supervisor_bytes(EXIT_SENTINEL, &[0xcd, 0x82, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc])?;

        // Populate TEB and minimal PEB.
        proc.write_supervisor_u32(TEB_VADDR + 0x00, 0xffff_ffff)?;
        proc.write_supervisor_u32(TEB_VADDR + 0x04, USER_STACK_BASE + USER_STACK_SIZE)?;
        proc.write_supervisor_u32(TEB_VADDR + 0x08, USER_STACK_BASE)?;
        proc.write_supervisor_u32(TEB_VADDR + 0x18, TEB_VADDR)?;
        proc.write_supervisor_u32(TEB_VADDR + 0x20, 1000)?;
        proc.write_supervisor_u32(TEB_VADDR + 0x24, 1004)?;
        proc.write_supervisor_u32(TEB_VADDR + 0x30, PEB_VADDR)?;
        proc.write_supervisor_u32(PEB_VADDR + 0x08, pe.image_base)?;
        proc.write_supervisor_u32(PEB_VADDR + 0x18, HEAP_ARENA_START)?;

        // Prepare command line (ANSI and UTF-16LE) and empty environment block.
        let cmdline = if argv.is_empty() {
            "application".to_owned()
        } else {
            argv.iter()
                .map(|a| {
                    if a.is_empty() || a.contains(' ') {
                        format!("\"{a}\"")
                    } else {
                        a.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        let mut cmd_a = cmdline.as_bytes().to_vec();
        cmd_a.push(0);
        proc.cmdline_a_ptr = proc.alloc_proc_data(&cmd_a)?;
        let mut cmd_w = Vec::with_capacity((cmdline.len() + 1) * 2);
        for u in cmdline.encode_utf16() {
            cmd_w.extend_from_slice(&u.to_le_bytes());
        }
        cmd_w.extend_from_slice(&0u16.to_le_bytes());
        proc.cmdline_w_ptr = proc.alloc_proc_data(&cmd_w)?;
        proc.env_a_ptr = proc.alloc_proc_data(&[0, 0])?;

        // Register builtin module records.
        for name in ["kernel32.dll", "user32.dll", "advapi32.dll"] {
            proc.modules.insert(
                name.to_owned(),
                LoadedModule {
                    base: THUNK_VADDR,
                    is_builtin: true,
                    exports_by_name: BTreeMap::new(),
                    exports_by_ordinal: BTreeMap::new(),
                },
            );
        }

        // Load primary executable and resolve its imports (recursively loading guest DLLs).
        let primary_name = proc.module_name.to_ascii_lowercase();
        let loaded_mod = proc.load_module(&primary_name, bytes, false)?;
        let _ = loaded_mod;

        let (code_base, code_len) = Self::compute_code_span(&pe);
        proc.code_base = code_base;
        proc.code_len = code_len;

        // Place EXIT_SENTINEL as the return address on the stack.
        let initial_esp = USER_STACK_BASE + USER_STACK_SIZE - 16;
        proc.write_supervisor_u32(initial_esp, EXIT_SENTINEL)?;
        proc.cpu.eip = proc.entry_va;
        proc.cpu.regs[4] = initial_esp;
        proc.cpu.eflags = 0x202;
        Ok(proc)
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
        let is_leader = {
            let c = self.compiled.as_ref()?;
            let rel = self.cpu.eip.checked_sub(self.code_base)? as usize;
            let mark = c.code_mask.get(rel).copied().unwrap_or(0);
            if c.has_leader_marks { mark == 2 } else { mark != 0 }
        };
        if !is_leader {
            return None;
        }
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
            seg_fast_mask: 0,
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
            3 => Some((done, Err(fault.unwrap_or(ExecError::InvalidContext)))),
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

    fn run_pending_dllmains(&mut self) -> Result<(), String> {
        while !self.pending_dllmains.is_empty() {
            let queue = std::mem::take(&mut self.pending_dllmains);
            for (dll_base, dll_entry) in queue {
                let saved_eip = self.cpu.eip;
                let saved_esp = self.cpu.regs[4];
                // stdcall DllMain(HINSTANCE hinstDLL, DWORD fdwReason=1, LPVOID lpvReserved=0)
                let sp = saved_esp.wrapping_sub(16);
                self.write_supervisor_u32(sp, EXIT_SENTINEL)?;
                self.write_supervisor_u32(sp + 4, dll_base)?;
                self.write_supervisor_u32(sp + 8, 1)?; // DLL_PROCESS_ATTACH
                self.write_supervisor_u32(sp + 12, 0)?;
                self.cpu.eip = dll_entry;
                self.cpu.regs[4] = sp;
                self.run_inner(1_000_000, true)?;
                self.cpu.eip = saved_eip;
                self.cpu.regs[4] = saved_esp;
                if self.exit_code.is_some() {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    pub(crate) fn run_budget(&mut self, max_steps: usize) -> Result<Option<i32>, String> {
        if !self.pending_dllmains.is_empty() && self.exit_code.is_none() {
            self.run_pending_dllmains()?;
        }
        self.run_inner(max_steps, false)
    }

    fn run_inner(&mut self, max_steps: usize, stop_at_sentinel: bool) -> Result<Option<i32>, String> {
        let mut remaining = max_steps;
        while remaining > 0 && self.exit_code.is_none() {
            #[cfg(any(feature = "dine-library", test))]
            if let Some((done, res)) = self.try_run_compiled(remaining) {
                res.map_err(|e| format!("Win32 guest fault at {:#010x}: {e:?}", self.cpu.eip))?;
                remaining = remaining.saturating_sub(done);
                continue;
            }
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
                        return Err(format!("Win32 guest x87 fault at {:#010x}: {other:?}", self.cpu.eip));
                    }
                }
            }

            let decoded = self
                .image
                .decode(&self.ram, self.cpu.eip)
                .map_err(|e| format!("Win32 guest decode error at {:#010x}: {e:?}", self.cpu.eip))?;
            match decoded.operation {
                Operation::Interrupt { vector: 0x81, .. } => {
                    let eip_before = self.cpu.eip;
                    self.handle_thunk(eip_before)?;
                    self.image.retired();
                    self.steps += 1;
                    remaining -= 1;
                }
                Operation::Interrupt { vector: 0x82, .. } => {
                    self.image.retired();
                    self.steps += 1;
                    if stop_at_sentinel {
                        return Ok(None);
                    }
                    self.exit_code = Some((self.cpu.regs[0] & 0xff) as i32);
                    return Ok(self.exit_code);
                }
                Operation::Interrupt { vector, .. } => {
                    return Err(format!(
                        "unhandled Win32 guest interrupt INT {vector:#04x} at {:#010x}",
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
                            "Win32 guest fault ({}) at {:#010x}: {e:?}",
                            decoded.label, self.cpu.eip
                        )
                    })?;
                    self.steps += 1;
                    self.interpreter_instructions += 1;
                    remaining -= 1;
                }
                Operation::Halt => {
                    return Err(format!("Win32 guest executed HLT at {:#010x}", self.cpu.eip));
                }
                other => {
                    return Err(format!(
                        "unsupported Win32 guest operation at {:#010x}: {other:?}",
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
                self.cpu.regs[0] = 0x0681;
                self.cpu.regs[3] = 0;
                self.cpu.regs[1] = 0;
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

    fn arg(&self, idx: u32) -> Result<u32, String> {
        let sp = self.cpu.regs[4];
        self.read_user_u32(sp.wrapping_add(4 + idx * 4))
            .map_err(|e| format!("reading Win32 stack arg {idx}: {e:?}"))
    }

    fn handle_thunk(&mut self, eip_before: u32) -> Result<(), String> {
        let Some(off) = eip_before.checked_sub(THUNK_VADDR) else {
            return Err(format!("invalid Win32 thunk address {eip_before:#010x}"));
        };
        let id = (off / 8) as usize;
        let target = self
            .thunks
            .get(id)
            .cloned()
            .ok_or_else(|| format!("unknown Win32 thunk id {id}"))?;
        let (dll, name) = match target {
            ApiTarget::Builtin { dll, name } => (dll, name),
            ApiTarget::Placeholder { dll, name } => {
                return Err(format!("unresolved external DLL import {dll}!{name}"));
            }
        };
        let ret_addr = self
            .read_user_u32(self.cpu.regs[4])
            .map_err(|e| format!("reading Win32 return address for {dll}!{name}: {e:?}"))?;
        let (ret_val, stack_pop) = self.dispatch_api(&dll, &name)?;
        self.cpu.regs[0] = ret_val;
        self.cpu.regs[4] = self.cpu.regs[4].wrapping_add(4 + stack_pop);
        self.cpu.eip = ret_addr;
        Ok(())
    }

    fn heap_alloc(&mut self, size: u32, zero: bool) -> u32 {
        let alloc_size = size.max(1);
        let aligned = (alloc_size.saturating_add(15)) & !15;
        let addr = self.heap_next;
        let end = addr.saturating_add(aligned);
        let cur_page_end = (addr.saturating_add(PAGE_SIZE - 1)) & PAGE_MASK;
        let new_page_end = (end.saturating_add(PAGE_SIZE - 1)) & PAGE_MASK;
        if new_page_end > cur_page_end {
            let map_start = cur_page_end.max(HEAP_ARENA_START + PAGE_SIZE * 16);
            if new_page_end > map_start {
                if self.map_range(map_start, new_page_end - map_start, true, true).is_err() {
                    self.last_error = ERROR_NOT_ENOUGH_MEMORY;
                    return 0;
                }
            }
        }
        self.heap_next = end;
        self.heap_allocs.insert(addr, alloc_size);
        if zero {
            let _ = self.write_supervisor_bytes(addr, &vec![0u8; alloc_size as usize]);
        }
        addr
    }

    fn set_last_error(&mut self, code: u32) {
        self.last_error = code;
        let _ = self.write_supervisor_u32(TEB_VADDR + 0x34, code);
    }

    fn dispatch_api(&mut self, dll: &str, name: &str) -> Result<(u32, u32), String> {
        match (dll, name) {
            // --- kernel32.dll ---
            ("kernel32.dll", "ExitProcess") => {
                let code = self.arg(0)?;
                self.exit_code = Some((code & 0xff) as i32);
                Ok((0, 4))
            }
            ("kernel32.dll", "GetCurrentProcess") => Ok((0xffff_ffff, 0)),
            ("kernel32.dll", "GetCurrentProcessId") => Ok((1000, 0)),
            ("kernel32.dll", "GetCurrentThread") => Ok((0xffff_fffe, 0)),
            ("kernel32.dll", "GetCurrentThreadId") => Ok((1004, 0)),
            ("kernel32.dll", "GetCommandLineA") => Ok((self.cmdline_a_ptr, 0)),
            ("kernel32.dll", "GetCommandLineW") => Ok((self.cmdline_w_ptr, 0)),
            ("kernel32.dll", "GetEnvironmentStrings")
            | ("kernel32.dll", "GetEnvironmentStringsA") => Ok((self.env_a_ptr, 0)),
            ("kernel32.dll", "FreeEnvironmentStringsA") => Ok((1, 4)),
            ("kernel32.dll", "GetEnvironmentVariableA") => {
                self.set_last_error(203); // ERROR_ENVVAR_NOT_FOUND
                Ok((0, 12))
            }
            ("kernel32.dll", "GetStartupInfoA") | ("kernel32.dll", "GetStartupInfoW") => {
                let ptr = self.arg(0)?;
                let mut si = [0u8; 68];
                si[0..4].copy_from_slice(&68u32.to_le_bytes());
                let _ = self.write_user_bytes(ptr, &si);
                Ok((0, 4))
            }
            ("kernel32.dll", "GetVersion") => {
                // Report Windows 95 (4.0, build 950, platform id bit set).
                Ok((0xc3b6_0004, 0))
            }
            ("kernel32.dll", "GetVersionExA") => {
                let ptr = self.arg(0)?;
                let mut vi = [0u8; 148];
                vi[0..4].copy_from_slice(&148u32.to_le_bytes());
                vi[4..8].copy_from_slice(&4u32.to_le_bytes()); // major 4
                vi[8..12].copy_from_slice(&0u32.to_le_bytes()); // minor 0
                vi[12..16].copy_from_slice(&950u32.to_le_bytes()); // build 950
                vi[16..20].copy_from_slice(&1u32.to_le_bytes()); // VER_PLATFORM_WIN32_WINDOWS
                let _ = self.write_user_bytes(ptr, &vi);
                Ok((1, 4))
            }
            ("kernel32.dll", "GetModuleHandleA") => {
                let name_ptr = self.arg(0)?;
                if name_ptr == 0 {
                    return Ok((self.image_base, 4));
                }
                let Ok(mod_name) = self.read_user_cstr(name_ptr, 260) else {
                    self.set_last_error(ERROR_MOD_NOT_FOUND);
                    return Ok((0, 4));
                };
                let lower = normalize_dll_name(&mod_name);
                if let Some(m) = self.modules.get(&lower) {
                    Ok((m.base, 4))
                } else {
                    self.set_last_error(ERROR_MOD_NOT_FOUND);
                    Ok((0, 4))
                }
            }
            ("kernel32.dll", "GetModuleFileNameA") => {
                let _hmod = self.arg(0)?;
                let buf = self.arg(1)?;
                let size = self.arg(2)? as usize;
                let mut name = self.module_name.as_bytes().to_vec();
                name.push(0);
                if size == 0 {
                    return Ok((0, 12));
                }
                let n = name.len().min(size);
                name[n - 1] = 0;
                let _ = self.write_user_bytes(buf, &name[..n]);
                Ok(((n - 1) as u32, 12))
            }
            ("kernel32.dll", "LoadLibraryA") => {
                let name_ptr = self.arg(0)?;
                let Ok(dll_name) = self.read_user_cstr(name_ptr, 260) else {
                    self.set_last_error(ERROR_INVALID_PARAMETER);
                    return Ok((0, 4));
                };
                let lower = normalize_dll_name(&dll_name);
                if let Some(m) = self.modules.get(&lower) {
                    return Ok((m.base, 4));
                }
                match self.load_guest_dll(&lower) {
                    Ok(m) => {
                        if let Err(e) = self.run_pending_dllmains() {
                            return Err(e);
                        }
                        Ok((m.base, 4))
                    }
                    Err(_) => {
                        self.set_last_error(ERROR_MOD_NOT_FOUND);
                        Ok((0, 4))
                    }
                }
            }
            ("kernel32.dll", "FreeLibrary") => Ok((1, 4)),
            ("kernel32.dll", "GetProcAddress") => {
                let hmod = self.arg(0)?;
                let proc_ptr = self.arg(1)?;
                let found_mod = self.modules.iter().find(|(_, m)| m.base == hmod).map(|(k, m)| (k.clone(), m.clone()));
                let Some((mod_name, m)) = found_mod else {
                    self.set_last_error(ERROR_INVALID_HANDLE);
                    return Ok((0, 8));
                };
                if proc_ptr < 0x10000 {
                    let ord = proc_ptr as u16;
                    if let Some(&va) = m.exports_by_ordinal.get(&ord) {
                        return Ok((va, 8));
                    }
                    self.set_last_error(ERROR_PROC_NOT_FOUND);
                    return Ok((0, 8));
                }
                let Ok(sym) = self.read_user_cstr(proc_ptr, 260) else {
                    self.set_last_error(ERROR_PROC_NOT_FOUND);
                    return Ok((0, 8));
                };
                if m.is_builtin {
                    let va = self.alloc_thunk(ApiTarget::Builtin {
                        dll: mod_name,
                        name: sym,
                    })?;
                    return Ok((va, 8));
                }
                if let Some(&va) = m.exports_by_name.get(&sym) {
                    Ok((va, 8))
                } else {
                    self.set_last_error(ERROR_PROC_NOT_FOUND);
                    Ok((0, 8))
                }
            }
            ("kernel32.dll", "GetStdHandle") => {
                let which = self.arg(0)?;
                let h = match which {
                    STD_INPUT_HANDLE => HANDLE_STDIN,
                    STD_OUTPUT_HANDLE => HANDLE_STDOUT,
                    STD_ERROR_HANDLE => HANDLE_STDERR,
                    _ => INVALID_HANDLE_VALUE,
                };
                Ok((h, 4))
            }
            ("kernel32.dll", "GetFileType") => {
                let h = self.arg(0)?;
                match h {
                    HANDLE_STDIN | HANDLE_STDOUT | HANDLE_STDERR => Ok((2, 4)), // FILE_TYPE_CHAR
                    _ if self.files.contains_key(&h) => Ok((1, 4)), // FILE_TYPE_DISK
                    _ => Ok((0, 4)),
                }
            }
            ("kernel32.dll", "WriteFile") | ("kernel32.dll", "WriteConsoleA") => {
                let h = self.arg(0)?;
                let buf = self.arg(1)?;
                let len = self.arg(2)? as usize;
                let written_ptr = self.arg(3)?;
                let Ok(data) = self.read_user_bytes(buf, len) else {
                    self.set_last_error(ERROR_INVALID_PARAMETER);
                    return Ok((0, 20));
                };
                let ok = match h {
                    HANDLE_STDOUT => self.output.write_all(&data).is_ok(),
                    HANDLE_STDERR => {
                        let mut err = io::stderr().lock();
                        err.write_all(&data).and_then(|_| err.flush()).is_ok()
                    }
                    _ => match self.files.get_mut(&h) {
                        Some(file) => file.write_all(&data).is_ok(),
                        None => {
                            self.set_last_error(ERROR_INVALID_HANDLE);
                            false
                        }
                    },
                };
                if ok && written_ptr != 0 {
                    let _ = self.write_user_u32(written_ptr, data.len() as u32);
                }
                Ok((u32::from(ok), 20))
            }
            ("kernel32.dll", "ReadFile") => {
                let h = self.arg(0)?;
                let buf = self.arg(1)?;
                let len = self.arg(2)? as usize;
                let read_ptr = self.arg(3)?;
                let mut tmp = vec![0u8; len];
                let res = match h {
                    HANDLE_STDIN => io::stdin().read(&mut tmp),
                    _ => match self.files.get_mut(&h) {
                        Some(file) => file.read(&mut tmp),
                        None => {
                            self.set_last_error(ERROR_INVALID_HANDLE);
                            return Ok((0, 20));
                        }
                    },
                };
                match res {
                    Ok(n) => {
                        if self.write_user_bytes(buf, &tmp[..n]).is_err() {
                            return Ok((0, 20));
                        }
                        if read_ptr != 0 {
                            let _ = self.write_user_u32(read_ptr, n as u32);
                        }
                        Ok((1, 20))
                    }
                    Err(_) => Ok((0, 20)),
                }
            }
            ("kernel32.dll", "CreateFileA") => {
                let path_ptr = self.arg(0)?;
                let access = self.arg(1)?;
                let creation = self.arg(4)?;
                let Ok(path) = self.read_user_cstr(path_ptr, 4096) else {
                    self.set_last_error(ERROR_INVALID_PARAMETER);
                    return Ok((INVALID_HANDLE_VALUE, 28));
                };
                let want_read = access & 0x8000_0000 != 0;
                let want_write = access & 0x4000_0000 != 0;
                let mut opts = OpenOptions::new();
                opts.read(want_read || !want_write).write(want_write);
                match creation {
                    1 => {
                        opts.create_new(true);
                    }
                    2 => {
                        opts.create(true).truncate(true);
                    }
                    4 => {
                        opts.create(true);
                    }
                    5 => {
                        opts.truncate(true);
                    }
                    _ => {}
                }
                match opts.open(Path::new(&path)) {
                    Ok(f) => {
                        let h = self.next_handle;
                        self.next_handle += 4;
                        self.files.insert(h, f);
                        Ok((h, 28))
                    }
                    Err(_) => {
                        self.set_last_error(ERROR_FILE_NOT_FOUND);
                        Ok((INVALID_HANDLE_VALUE, 28))
                    }
                }
            }
            ("kernel32.dll", "CloseHandle") => {
                let h = self.arg(0)?;
                self.files.remove(&h);
                Ok((1, 4))
            }
            ("kernel32.dll", "SetFilePointer") => {
                let h = self.arg(0)?;
                let dist = self.arg(1)? as i32 as i64;
                let method = self.arg(3)?;
                let Some(file) = self.files.get_mut(&h) else {
                    self.set_last_error(ERROR_INVALID_HANDLE);
                    return Ok((INVALID_HANDLE_VALUE, 16));
                };
                let pos = match method {
                    0 => SeekFrom::Start(dist as u64),
                    1 => SeekFrom::Current(dist),
                    2 => SeekFrom::End(dist),
                    _ => return Ok((INVALID_HANDLE_VALUE, 16)),
                };
                match file.seek(pos) {
                    Ok(n) => Ok((n as u32, 16)),
                    Err(_) => Ok((INVALID_HANDLE_VALUE, 16)),
                }
            }
            ("kernel32.dll", "GetFileSize") => {
                let h = self.arg(0)?;
                let high_ptr = self.arg(1)?;
                let Some(file) = self.files.get(&h) else {
                    self.set_last_error(ERROR_INVALID_HANDLE);
                    return Ok((INVALID_HANDLE_VALUE, 8));
                };
                let len = file.metadata().map(|m| m.len()).unwrap_or(0);
                if high_ptr != 0 {
                    let _ = self.write_user_u32(high_ptr, (len >> 32) as u32);
                }
                Ok((len as u32, 8))
            }
            ("kernel32.dll", "DeleteFileA") => {
                let path_ptr = self.arg(0)?;
                let ok = self
                    .read_user_cstr(path_ptr, 4096)
                    .ok()
                    .and_then(|p| fs::remove_file(p).ok())
                    .is_some();
                Ok((u32::from(ok), 4))
            }
            ("kernel32.dll", "GetCurrentDirectoryA") => {
                let size = self.arg(0)? as usize;
                let buf = self.arg(1)?;
                let cur = std::env::current_dir()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| ".".into());
                let mut bytes = cur.into_bytes();
                bytes.push(0);
                if size < bytes.len() {
                    return Ok((bytes.len() as u32, 8));
                }
                let _ = self.write_user_bytes(buf, &bytes);
                Ok(((bytes.len() - 1) as u32, 8))
            }
            ("kernel32.dll", "SetCurrentDirectoryA") => {
                let path_ptr = self.arg(0)?;
                let ok = self
                    .read_user_cstr(path_ptr, 4096)
                    .ok()
                    .and_then(|p| std::env::set_current_dir(p).ok())
                    .is_some();
                Ok((u32::from(ok), 4))
            }
            ("kernel32.dll", "GetProcessHeap") => Ok((HEAP_ARENA_START, 0)),
            ("kernel32.dll", "HeapCreate") => Ok((HEAP_ARENA_START, 12)),
            ("kernel32.dll", "HeapDestroy") => Ok((1, 4)),
            ("kernel32.dll", "HeapAlloc") => {
                let flags = self.arg(1)?;
                let size = self.arg(2)?;
                let zero = flags & 0x08 != 0; // HEAP_ZERO_MEMORY
                Ok((self.heap_alloc(size, zero), 12))
            }
            ("kernel32.dll", "HeapReAlloc") => {
                let flags = self.arg(1)?;
                let old_ptr = self.arg(2)?;
                let new_size = self.arg(3)?;
                let old_size = self.heap_allocs.get(&old_ptr).copied().unwrap_or(0);
                let new_ptr = self.heap_alloc(new_size, flags & 0x08 != 0);
                if new_ptr != 0 && old_size > 0 {
                    let copy_len = old_size.min(new_size) as usize;
                    if let Ok(data) = self.read_user_bytes(old_ptr, copy_len) {
                        let _ = self.write_supervisor_bytes(new_ptr, &data);
                    }
                }
                Ok((new_ptr, 16))
            }
            ("kernel32.dll", "HeapFree") => Ok((1, 12)),
            ("kernel32.dll", "HeapSize") => {
                let ptr = self.arg(2)?;
                Ok((self.heap_allocs.get(&ptr).copied().unwrap_or(0xffff_ffff), 12))
            }
            ("kernel32.dll", "LocalAlloc") | ("kernel32.dll", "GlobalAlloc") => {
                let flags = self.arg(0)?;
                let size = self.arg(1)?;
                Ok((self.heap_alloc(size, flags & 0x40 != 0), 8))
            }
            ("kernel32.dll", "LocalFree") | ("kernel32.dll", "GlobalFree") => Ok((0, 4)),
            ("kernel32.dll", "VirtualAlloc") => {
                let _addr = self.arg(0)?;
                let size = self.arg(1)?;
                let aligned = (size.max(1).saturating_add(PAGE_SIZE - 1)) & PAGE_MASK;
                let base = self.valloc_next;
                if self.map_range(base, aligned, true, true).is_err() {
                    self.set_last_error(ERROR_NOT_ENOUGH_MEMORY);
                    return Ok((0, 16));
                }
                self.valloc_next = base.saturating_add(aligned);
                Ok((base, 16))
            }
            ("kernel32.dll", "VirtualFree") => Ok((1, 12)),
            ("kernel32.dll", "GetLastError") => Ok((self.last_error, 0)),
            ("kernel32.dll", "SetLastError") => {
                let code = self.arg(0)?;
                self.set_last_error(code);
                Ok((0, 4))
            }
            ("kernel32.dll", "TlsAlloc") => {
                if let Some(idx) = self.tls_slots.iter().position(|s| s.is_none()) {
                    self.tls_slots[idx] = Some(0);
                    Ok((idx as u32, 0))
                } else {
                    let idx = self.tls_slots.len() as u32;
                    self.tls_slots.push(Some(0));
                    Ok((idx, 0))
                }
            }
            ("kernel32.dll", "TlsFree") => {
                let idx = self.arg(0)? as usize;
                if let Some(slot) = self.tls_slots.get_mut(idx) {
                    *slot = None;
                    Ok((1, 4))
                } else {
                    Ok((0, 4))
                }
            }
            ("kernel32.dll", "TlsGetValue") => {
                let idx = self.arg(0)? as usize;
                let val = self.tls_slots.get(idx).and_then(|s| *s).unwrap_or(0);
                self.set_last_error(0);
                Ok((val, 4))
            }
            ("kernel32.dll", "TlsSetValue") => {
                let idx = self.arg(0)? as usize;
                let val = self.arg(1)?;
                if let Some(slot) = self.tls_slots.get_mut(idx) {
                    *slot = Some(val);
                    Ok((1, 8))
                } else {
                    Ok((0, 8))
                }
            }
            ("kernel32.dll", "InitializeCriticalSection")
            | ("kernel32.dll", "DeleteCriticalSection")
            | ("kernel32.dll", "EnterCriticalSection")
            | ("kernel32.dll", "LeaveCriticalSection") => Ok((0, 4)),
            ("kernel32.dll", "GetTickCount") => {
                Ok((self.start_instant.elapsed().as_millis() as u32, 0))
            }
            ("kernel32.dll", "Sleep") => {
                let ms = self.arg(0)?;
                std::thread::sleep(std::time::Duration::from_millis(u64::from(ms.min(5000))));
                Ok((0, 4))
            }
            ("kernel32.dll", "QueryPerformanceFrequency") => {
                let ptr = self.arg(0)?;
                let _ = self.write_user_bytes(ptr, &1_000_000u64.to_le_bytes());
                Ok((1, 4))
            }
            ("kernel32.dll", "QueryPerformanceCounter") => {
                let ptr = self.arg(0)?;
                let us = self.start_instant.elapsed().as_micros() as u64;
                let _ = self.write_user_bytes(ptr, &us.to_le_bytes());
                Ok((1, 4))
            }
            ("kernel32.dll", "GetSystemTime") | ("kernel32.dll", "GetLocalTime") => {
                let ptr = self.arg(0)?;
                let secs = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let mut st = [0u8; 16];
                st[0..2].copy_from_slice(&(1970u16 + (secs / 31_536_000) as u16).to_le_bytes());
                st[2..4].copy_from_slice(&1u16.to_le_bytes());
                st[6..8].copy_from_slice(&1u16.to_le_bytes());
                let _ = self.write_user_bytes(ptr, &st);
                Ok((0, 4))
            }
            ("kernel32.dll", "GetACP") => Ok((1252, 0)),
            ("kernel32.dll", "GetOEMCP") => Ok((437, 0)),
            ("kernel32.dll", "GetCPInfo") => {
                let ptr = self.arg(1)?;
                let mut info = [0u8; 20];
                info[0..4].copy_from_slice(&1u32.to_le_bytes()); // MaxCharSize = 1
                let _ = self.write_user_bytes(ptr, &info);
                Ok((1, 8))
            }
            ("kernel32.dll", "IsBadReadPtr") | ("kernel32.dll", "IsBadWritePtr") => Ok((0, 8)),
            ("kernel32.dll", "SetUnhandledExceptionFilter") => Ok((0, 4)),
            ("kernel32.dll", "MultiByteToWideChar") => {
                let src = self.arg(2)?;
                let src_len = self.arg(3)? as i32;
                let dst = self.arg(4)?;
                let dst_len = self.arg(5)? as usize;
                let input = if src_len < 0 {
                    let s = self.read_user_cstr(src, 65536).unwrap_or_default();
                    let mut b = s.into_bytes();
                    b.push(0);
                    b
                } else {
                    self.read_user_bytes(src, src_len as usize).unwrap_or_default()
                };
                let wide: Vec<u16> = input.iter().map(|&b| u16::from(b)).collect();
                if dst_len == 0 {
                    return Ok((wide.len() as u32, 24));
                }
                let n = wide.len().min(dst_len);
                for (i, &w) in wide[..n].iter().enumerate() {
                    let _ = self.write_user_u16(dst.wrapping_add((i * 2) as u32), w);
                }
                Ok((n as u32, 24))
            }
            ("kernel32.dll", "WideCharToMultiByte") => {
                let src = self.arg(2)?;
                let src_len = self.arg(3)? as i32;
                let dst = self.arg(4)?;
                let dst_len = self.arg(5)? as usize;
                let mut out = Vec::new();
                if src_len < 0 {
                    for i in 0..65536u32 {
                        let lo = self.ram.load(src + i * 2, MemWidth::Byte).unwrap_or(0) as u8;
                        let hi = self.ram.load(src + i * 2 + 1, MemWidth::Byte).unwrap_or(0) as u8;
                        let w = u16::from_le_bytes([lo, hi]);
                        out.push(if w < 128 { w as u8 } else { b'?' });
                        if w == 0 {
                            break;
                        }
                    }
                } else {
                    for i in 0..src_len as u32 {
                        let lo = self.ram.load(src + i * 2, MemWidth::Byte).unwrap_or(0) as u8;
                        let hi = self.ram.load(src + i * 2 + 1, MemWidth::Byte).unwrap_or(0) as u8;
                        let w = u16::from_le_bytes([lo, hi]);
                        out.push(if w < 128 { w as u8 } else { b'?' });
                    }
                }
                if dst_len == 0 {
                    return Ok((out.len() as u32, 32));
                }
                let n = out.len().min(dst_len);
                let _ = self.write_user_bytes(dst, &out[..n]);
                Ok((n as u32, 32))
            }
            ("kernel32.dll", "lstrlenA") => {
                let ptr = self.arg(0)?;
                let n = self.read_user_cstr(ptr, 65536).map(|s| s.len()).unwrap_or(0);
                Ok((n as u32, 4))
            }
            ("kernel32.dll", "lstrcpyA") => {
                let dst = self.arg(0)?;
                let src = self.arg(1)?;
                let mut b = self.read_user_cstr(src, 65536).unwrap_or_default().into_bytes();
                b.push(0);
                let _ = self.write_user_bytes(dst, &b);
                Ok((dst, 8))
            }
            ("kernel32.dll", "lstrcatA") => {
                let dst = self.arg(0)?;
                let src = self.arg(1)?;
                let mut a = self.read_user_cstr(dst, 65536).unwrap_or_default().into_bytes();
                let b = self.read_user_cstr(src, 65536).unwrap_or_default().into_bytes();
                a.extend_from_slice(&b);
                a.push(0);
                let _ = self.write_user_bytes(dst, &a);
                Ok((dst, 8))
            }
            ("kernel32.dll", "lstrcmpA") => {
                let a = self.read_user_cstr(self.arg(0)?, 65536).unwrap_or_default();
                let b = self.read_user_cstr(self.arg(1)?, 65536).unwrap_or_default();
                let c = match a.cmp(&b) {
                    std::cmp::Ordering::Less => (-1i32) as u32,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                };
                Ok((c, 8))
            }

            // --- user32.dll ---
            ("user32.dll", "MessageBoxA") => {
                let text = self.read_user_cstr(self.arg(1)?, 4096).unwrap_or_default();
                let caption = self.read_user_cstr(self.arg(2)?, 1024).unwrap_or_default();
                let line = format!("[MessageBox] {caption}: {text}\n");
                let _ = self.output.write_all(line.as_bytes());
                Ok((1, 16)) // IDOK
            }
            ("user32.dll", "wsprintfA") => {
                // cdecl: caller cleans arguments!
                let out_ptr = self.arg(0)?;
                let fmt_ptr = self.arg(1)?;
                let fmt = self.read_user_cstr(fmt_ptr, 4096).unwrap_or_default();
                let mut out = String::new();
                let mut arg_idx = 2u32;
                let mut chars = fmt.chars();
                while let Some(ch) = chars.next() {
                    if ch != '%' {
                        out.push(ch);
                        continue;
                    }
                    match chars.next() {
                        Some('%') => out.push('%'),
                        Some('s') => {
                            let p = self.arg(arg_idx).unwrap_or(0);
                            arg_idx += 1;
                            if let Ok(s) = self.read_user_cstr(p, 4096) {
                                out.push_str(&s);
                            }
                        }
                        Some('d') | Some('i') => {
                            let v = self.arg(arg_idx).unwrap_or(0) as i32;
                            arg_idx += 1;
                            out.push_str(&v.to_string());
                        }
                        Some('u') => {
                            let v = self.arg(arg_idx).unwrap_or(0);
                            arg_idx += 1;
                            out.push_str(&v.to_string());
                        }
                        Some('x') => {
                            let v = self.arg(arg_idx).unwrap_or(0);
                            arg_idx += 1;
                            out.push_str(&format!("{v:x}"));
                        }
                        Some('X') => {
                            let v = self.arg(arg_idx).unwrap_or(0);
                            arg_idx += 1;
                            out.push_str(&format!("{v:X}"));
                        }
                        Some('c') => {
                            let v = (self.arg(arg_idx).unwrap_or(0) & 0xff) as u8 as char;
                            arg_idx += 1;
                            out.push(v);
                        }
                        Some(other) => {
                            out.push('%');
                            out.push(other);
                        }
                        None => break,
                    }
                }
                let mut bytes = out.into_bytes();
                let n = bytes.len() as u32;
                bytes.push(0);
                let _ = self.write_user_bytes(out_ptr, &bytes);
                Ok((n, 0)) // cdecl: stack_pop = 0
            }

            // --- advapi32.dll ---
            ("advapi32.dll", "RegOpenKeyExA") => Ok((ERROR_FILE_NOT_FOUND, 20)),
            ("advapi32.dll", "RegQueryValueExA") => Ok((ERROR_FILE_NOT_FOUND, 24)),
            ("advapi32.dll", "RegCloseKey") => Ok((0, 4)),

            _ => Err(format!("unimplemented Win32 builtin API: {dll}!{name}")),
        }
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
        let init = self.snapshot_json(true, "ready", "win32 pe32 ready");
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
        Ok(0)
    }
}

/// Prepare a Win32 PE32 executable for ahead-of-time PIL block discovery.
/// External non-builtin DLL imports are stubbed so compilation succeeds without
/// requiring companion DLLs at compile time.
pub(crate) fn prepare_for_compile(bytes: &[u8]) -> Result<(Image, Ram, u32, usize, u32), String> {
    let proc = Win32Process::load(bytes, &[], Vec::new(), true)?;
    Ok((proc.image, proc.ram, proc.code_base, proc.code_len, proc.cpu.eip))
}

/// Run a Win32 PE32 executable with compiled PIL blocks attached and hybrid DLL loading.
#[cfg(feature = "dine-library")]
pub(crate) fn run_compiled(
    pe_bytes: &[u8],
    code_mask: Vec<u8>,
    argv: &[String],
    entry: crate::native_application::PilEntryFn,
    protocol: bool,
) -> Result<i32, String> {
    let exe_dir = std::env::current_exe().ok();
    let search_dirs = Win32Process::default_search_dirs(exe_dir.as_deref());
    let mut proc = Win32Process::load(pe_bytes, argv, search_dirs, false)?;
    proc.attach_compiled(entry, code_mask);
    if protocol {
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

/// Run a Win32 PE32 executable from disk using the shared interpreter and hybrid DLL loader.
pub(crate) fn run_file(path: &str, argv: &[String]) -> Result<i32, String> {
    let bytes = fs::read(path).map_err(|e| format!("PE32 input {path}: {e}"))?;
    let search_dirs = Win32Process::default_search_dirs(Some(Path::new(path)));
    let mut proc = Win32Process::load(&bytes, argv, search_dirs, false)?;
    loop {
        if let Some(code) = proc.run_budget(1_000_000)? {
            return Ok(code);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put16(b: &mut [u8], off: usize, v: u16) {
        b[off..off + 2].copy_from_slice(&v.to_le_bytes());
    }
    fn put32(b: &mut [u8], off: usize, v: u32) {
        b[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }

    struct PeBuilder {
        image_base: u32,
        is_dll: bool,
        writable_text: bool,
        entry_off: u32,
        text: Vec<u8>,
        idata: Vec<u8>,
        edata: Vec<u8>,
        reloc: Vec<u8>,
    }

    impl PeBuilder {
        fn new(image_base: u32, is_dll: bool) -> Self {
            Self {
                image_base,
                is_dll,
                writable_text: false,
                entry_off: 0,
                text: Vec::new(),
                idata: Vec::new(),
                edata: Vec::new(),
                reloc: Vec::new(),
            }
        }

        fn build_imports_map(dlls: &[(&str, &[&str])], idata_rva: u32) -> (Vec<u8>, Vec<Vec<u32>>) {
            let mut out = Vec::new();
            let desc_bytes = (dlls.len() + 1) * 20;
            out.resize(desc_bytes, 0);
            let mut ptrs_off = desc_bytes;
            let mut iat_offsets = Vec::new();
            for (_, funcs) in dlls {
                iat_offsets.push(ptrs_off);
                ptrs_off += (funcs.len() + 1) * 4;
            }
            out.resize(ptrs_off, 0);
            let mut slots = Vec::new();
            for (di, (dll_name, funcs)) in dlls.iter().enumerate() {
                let name_rva = idata_rva + out.len() as u32;
                out.extend_from_slice(dll_name.as_bytes());
                out.push(0);
                let iat_off = iat_offsets[di];
                put32(&mut out, di * 20 + 12, name_rva);
                put32(&mut out, di * 20 + 16, idata_rva + iat_off as u32);
                let mut fslots = Vec::new();
                for (fi, &fname) in funcs.iter().enumerate() {
                    let hn_rva = idata_rva + out.len() as u32;
                    out.extend_from_slice(&0u16.to_le_bytes());
                    out.extend_from_slice(fname.as_bytes());
                    out.push(0);
                    let slot_off = iat_off + fi * 4;
                    put32(&mut out, slot_off, hn_rva);
                    fslots.push(idata_rva + slot_off as u32);
                }
                slots.push(fslots);
            }
            (out, slots)
        }

        fn build_exports(dll_name: &str, exports: &[(&str, u32)], edata_rva: u32) -> Vec<u8> {
            let mut out = vec![0u8; 40];
            let funcs_off = out.len();
            out.resize(funcs_off + exports.len() * 4, 0);
            let names_off = out.len();
            out.resize(names_off + exports.len() * 4, 0);
            let ords_off = out.len();
            out.resize(ords_off + exports.len() * 2, 0);
            let dll_name_rva = edata_rva + out.len() as u32;
            out.extend_from_slice(dll_name.as_bytes());
            out.push(0);
            for (i, &(name, rva)) in exports.iter().enumerate() {
                let name_rva = edata_rva + out.len() as u32;
                out.extend_from_slice(name.as_bytes());
                out.push(0);
                put32(&mut out, funcs_off + i * 4, rva);
                put32(&mut out, names_off + i * 4, name_rva);
                put16(&mut out, ords_off + i * 2, i as u16);
            }
            put32(&mut out, 12, dll_name_rva);
            put32(&mut out, 16, 1); // ordinal base
            put32(&mut out, 20, exports.len() as u32);
            put32(&mut out, 24, exports.len() as u32);
            put32(&mut out, 28, edata_rva + funcs_off as u32);
            put32(&mut out, 32, edata_rva + names_off as u32);
            put32(&mut out, 36, edata_rva + ords_off as u32);
            out
        }

        fn build_reloc_highlow(page_rva: u32, offsets: &[u16]) -> Vec<u8> {
            let mut out = Vec::new();
            let mut size = 8 + offsets.len() * 2;
            if size % 4 != 0 {
                size += 2;
            }
            out.resize(size, 0);
            put32(&mut out, 0, page_rva);
            put32(&mut out, 4, size as u32);
            for (i, &off) in offsets.iter().enumerate() {
                put16(&mut out, 8 + i * 2, (IMAGE_REL_BASED_HIGHLOW << 12) | off);
            }
            out
        }

        fn finish(self) -> Vec<u8> {
            let mut buf = vec![0u8; 0x200]; // headers
            buf[0..2].copy_from_slice(b"MZ");
            put32(&mut buf, 0x3c, 0x40);
            buf[0x40..0x44].copy_from_slice(b"PE\0\0");
            put16(&mut buf, 0x44, IMAGE_FILE_MACHINE_I386);
            let mut secs: Vec<(u32, &[u8], u32)> = vec![(0x1000, &self.text, IMAGE_SCN_CNT_CODE | IMAGE_SCN_MEM_EXECUTE | 0x4000_0000 | if self.writable_text { IMAGE_SCN_MEM_WRITE } else { 0 })];
            if !self.idata.is_empty() {
                secs.push((0x2000, &self.idata, 0xc000_0040));
            }
            if !self.edata.is_empty() {
                secs.push((0x3000, &self.edata, 0x4000_0040));
            }
            if !self.reloc.is_empty() {
                secs.push((0x4000, &self.reloc, 0x4200_0040));
            }
            put16(&mut buf, 0x46, secs.len() as u16);
            let opt_size = 224u16; // standard PE32 optional header (16 dirs)
            put16(&mut buf, 0x54, opt_size);
            let chars = 0x0102 | if self.is_dll { IMAGE_FILE_DLL } else { 0 };
            put16(&mut buf, 0x56, chars);

            let opt = 0x58;
            put16(&mut buf, opt, IMAGE_NT_OPTIONAL_HDR32_MAGIC);
            put32(&mut buf, opt + 16, 0x1000 + self.entry_off);
            put32(&mut buf, opt + 28, self.image_base);
            put32(&mut buf, opt + 32, 0x1000);
            put32(&mut buf, opt + 36, 0x200);
            put32(&mut buf, opt + 56, 0x5000); // size_of_image
            put32(&mut buf, opt + 60, 0x200); // size_of_headers
            put32(&mut buf, opt + 92, 16); // num dirs

            if !self.edata.is_empty() {
                put32(&mut buf, opt + 96 + 0 * 8, 0x3000);
                put32(&mut buf, opt + 96 + 0 * 8 + 4, self.edata.len() as u32);
            }
            if !self.idata.is_empty() {
                put32(&mut buf, opt + 96 + 1 * 8, 0x2000);
                put32(&mut buf, opt + 96 + 1 * 8 + 4, self.idata.len() as u32);
            }
            if !self.reloc.is_empty() {
                put32(&mut buf, opt + 96 + 5 * 8, 0x4000);
                put32(&mut buf, opt + 96 + 5 * 8 + 4, self.reloc.len() as u32);
            }

            let mut file_off = 0x200usize;
            for (i, &(rva, data, sflags)) in secs.iter().enumerate() {
                let sh = opt + opt_size as usize + i * 40;
                put32(&mut buf, sh + 8, data.len().max(1) as u32);
                put32(&mut buf, sh + 12, rva);
                put32(&mut buf, sh + 16, data.len() as u32);
                put32(&mut buf, sh + 20, file_off as u32);
                put32(&mut buf, sh + 36, sflags);
                buf.extend_from_slice(data);
                file_off += data.len();
            }
            buf
        }
    }

    #[test]
    fn pe32_validation_rejects_non_pe_and_pe32_plus() {
        assert!(!is_pe(b"MZshort"));
        assert!(validate_pe32(b"MZshort").is_err());

        let mut b = PeBuilder::new(0x0040_0000, false);
        b.text = vec![0xc3];
        let mut pe = b.finish();
        assert!(is_pe(&pe));
        assert!(validate_pe32(&pe).is_ok());

        // Flip optional header magic to PE32+ (0x020b).
        put16(&mut pe, 0x58, 0x020b);
        let err = validate_pe32(&pe).unwrap_err();
        assert!(err.contains("PE32+"), "{err}");
    }

    #[test]
    fn pe32_runs_kernel32_writefile_heap_teb_and_exit() {
        let base = 0x0040_0000u32;
        let (idata, slots) = PeBuilder::build_imports_map(
            &[("KERNEL32.DLL", &["GetStdHandle", "WriteFile", "HeapAlloc", "GetProcessHeap", "ExitProcess"])],
            0x2000,
        );
        let iat_get_std = base + slots[0][0];
        let iat_write = base + slots[0][1];
        let iat_heap_alloc = base + slots[0][2];
        let iat_get_heap = base + slots[0][3];
        let iat_exit = base + slots[0][4];

        let mut code = Vec::new();
        // Verify FS:[0x18] == TEB_VADDR (0x7ffd_e000); store in esi
        code.extend_from_slice(&[0x64, 0xa1, 0x18, 0x00, 0x00, 0x00]); // mov eax, fs:[0x18]
        code.extend_from_slice(&[0x3d, 0x00, 0xe0, 0xfd, 0x7f]); // cmp eax, 0x7ffde000
        code.extend_from_slice(&[0x74, 0x07]); // je +7
        code.extend_from_slice(&[0x6a, 0x01]); // push 1
        code.extend_from_slice(&[0xff, 0x15]);
        code.extend_from_slice(&iat_exit.to_le_bytes());

        // GetProcessHeap() -> eax; HeapAlloc(eax, 8, 16) -> eax (written_ptr)
        code.extend_from_slice(&[0xff, 0x15]);
        code.extend_from_slice(&iat_get_heap.to_le_bytes());
        code.extend_from_slice(&[0x6a, 0x10, 0x6a, 0x08, 0x50]); // push 16; push 8; push eax
        code.extend_from_slice(&[0xff, 0x15]);
        code.extend_from_slice(&iat_heap_alloc.to_le_bytes());
        code.extend_from_slice(&[0x89, 0xc7]); // mov edi, eax (written_ptr)

        // GetStdHandle(-11) -> ebx
        code.extend_from_slice(&[0x6a, 0xf5]);
        code.extend_from_slice(&[0xff, 0x15]);
        code.extend_from_slice(&iat_get_std.to_le_bytes());
        code.extend_from_slice(&[0x89, 0xc3]); // mov ebx, eax

        // WriteFile(ebx, msg, 7, edi, 0)
        code.extend_from_slice(&[0x6a, 0x00, 0x57, 0x6a, 0x07]); // push 0; push edi; push 7
        code.push(0x68);
        let msg_patch = code.len();
        code.extend_from_slice(&0u32.to_le_bytes());
        code.push(0x53); // push ebx
        code.extend_from_slice(&[0xff, 0x15]);
        code.extend_from_slice(&iat_write.to_le_bytes());

        // ExitProcess(42)
        code.extend_from_slice(&[0x6a, 42]);
        code.extend_from_slice(&[0xff, 0x15]);
        code.extend_from_slice(&iat_exit.to_le_bytes());

        let msg_va = base + 0x1000 + code.len() as u32;
        code[msg_patch..msg_patch + 4].copy_from_slice(&msg_va.to_le_bytes());
        code.extend_from_slice(b"Win32!\n");

        let mut b = PeBuilder::new(base, false);
        b.text = code;
        b.idata = idata;
        let pe = b.finish();

        let mut proc = Win32Process::load(&pe, &["test_pe".into()], Vec::new(), false).unwrap();
        proc.output = OutputSink::Buffer(Vec::new());
        let exit = proc.run_budget(10_000).unwrap();
        assert_eq!(exit, Some(42));
        match proc.output {
            OutputSink::Buffer(buf) => assert_eq!(buf, b"Win32!\n"),
            OutputSink::Stdio => unreachable!(),
        }
    }

    #[test]
    fn pe32_hybrid_guest_dll_relocates_runs_dllmain_and_exports() {
        let dir = std::env::temp_dir().join(format!("pil-win32-hybrid-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Build guest DLL (preferred base 0x0050_0000 -> relocated to 0x1000_0000!).
        let dll_pref = 0x0050_0000u32;
        let (dll_idata, dll_slots) = PeBuilder::build_imports_map(
            &[("KERNEL32.DLL", &["GetStdHandle", "WriteFile"])],
            0x2000,
        );
        let d_iat_std = dll_pref + dll_slots[0][0];
        let d_iat_write = dll_pref + dll_slots[0][1];

        let mut dll_code = Vec::new();
        // DllMain at +0: returns 1 (stdcall, ret 12)
        dll_code.extend_from_slice(&[0xb8, 0x01, 0x00, 0x00, 0x00, 0xc2, 0x0c, 0x00]);
        let add_and_print_off = dll_code.len() as u32;
        // add_and_print(a, b): prints "DLL" via kernel32!WriteFile, returns a + b (stdcall ret 8)
        let mut reloc_offsets = Vec::new();
        dll_code.extend_from_slice(&[0x6a, 0xf5]); // push -11
        dll_code.extend_from_slice(&[0xff, 0x15]);
        reloc_offsets.push(dll_code.len() as u16);
        dll_code.extend_from_slice(&d_iat_std.to_le_bytes());
        dll_code.extend_from_slice(&[0x6a, 0x00, 0x6a, 0x00, 0x6a, 0x03]); // push 0; push 0; push 3
        dll_code.push(0x68);
        let dll_msg_patch = dll_code.len();
        reloc_offsets.push(dll_msg_patch as u16);
        dll_code.extend_from_slice(&0u32.to_le_bytes());
        dll_code.push(0x50); // push eax
        dll_code.extend_from_slice(&[0xff, 0x15]);
        reloc_offsets.push(dll_code.len() as u16);
        dll_code.extend_from_slice(&d_iat_write.to_le_bytes());
        // mov eax, [esp+4]; add eax, [esp+8]; ret 8
        dll_code.extend_from_slice(&[0x8b, 0x44, 0x24, 0x04, 0x03, 0x44, 0x24, 0x08, 0xc2, 0x08, 0x00]);
        let dll_msg_va = dll_pref + 0x1000 + dll_code.len() as u32;
        put32(&mut dll_code, dll_msg_patch, dll_msg_va);
        dll_code.extend_from_slice(b"DLL");

        let mut db = PeBuilder::new(dll_pref, true);
        db.text = dll_code;
        db.idata = dll_idata;
        db.edata = PeBuilder::build_exports("helper.dll", &[("add_and_print", 0x1000 + add_and_print_off)], 0x3000);
        db.reloc = PeBuilder::build_reloc_highlow(0x1000, &reloc_offsets);
        let dll_bytes = db.finish();
        fs::write(dir.join("helper.dll"), &dll_bytes).unwrap();

        // Build EXE importing helper.dll!add_and_print + kernel32!ExitProcess.
        let base = 0x0040_0000u32;
        let (idata, slots) = PeBuilder::build_imports_map(
            &[
                ("helper.dll", &["add_and_print"]),
                ("KERNEL32.DLL", &["ExitProcess"]),
            ],
            0x2000,
        );
        let iat_add = base + slots[0][0];
        let iat_exit = base + slots[1][0];
        let mut code = Vec::new();
        code.extend_from_slice(&[0x6a, 19, 0x6a, 23]); // push 19; push 23
        code.extend_from_slice(&[0xff, 0x15]);
        code.extend_from_slice(&iat_add.to_le_bytes()); // returns 42
        code.push(0x50);
        code.extend_from_slice(&[0xff, 0x15]);
        code.extend_from_slice(&iat_exit.to_le_bytes());
        let mut eb = PeBuilder::new(base, false);
        eb.text = code;
        eb.idata = idata;
        let exe_bytes = eb.finish();

        let mut proc = Win32Process::load(&exe_bytes, &["hybrid".into()], vec![dir.clone()], false).unwrap();
        proc.output = OutputSink::Buffer(Vec::new());
        let exit = proc.run_budget(10_000).unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(exit, Some(42));
        match proc.output {
            OutputSink::Buffer(buf) => assert_eq!(buf, b"DLL"),
            OutputSink::Stdio => unreachable!(),
        }
    }

    #[test]
    fn pe32_user32_wsprintf_cdecl_and_messagebox() {
        let base = 0x0040_0000u32;
        let (idata, slots) = PeBuilder::build_imports_map(
            &[
                ("USER32.DLL", &["wsprintfA", "MessageBoxA"]),
                ("KERNEL32.DLL", &["GetProcessHeap", "HeapAlloc", "ExitProcess"]),
            ],
            0x2000,
        );
        let iat_wsprintf = base + slots[0][0];
        let iat_msgbox = base + slots[0][1];
        let iat_get_heap = base + slots[1][0];
        let iat_heap_alloc = base + slots[1][1];
        let iat_exit = base + slots[1][2];

        let mut code = Vec::new();
        code.extend_from_slice(&[0xff, 0x15]);
        code.extend_from_slice(&iat_get_heap.to_le_bytes());
        code.extend_from_slice(&[0x6a, 64, 0x6a, 8, 0x50]);
        code.extend_from_slice(&[0xff, 0x15]);
        code.extend_from_slice(&iat_heap_alloc.to_le_bytes());
        code.extend_from_slice(&[0x89, 0xc7]); // edi = buf
        // wsprintfA(buf, "n=%d", 7) — cdecl, caller cleans 12 bytes
        code.extend_from_slice(&[0x6a, 7, 0x68]);
        let fmt_patch = code.len();
        code.extend_from_slice(&0u32.to_le_bytes());
        code.push(0x57); // push edi
        code.extend_from_slice(&[0xff, 0x15]);
        code.extend_from_slice(&iat_wsprintf.to_le_bytes());
        code.extend_from_slice(&[0x83, 0xc4, 0x0c]); // add esp, 12
        // MessageBoxA(0, buf, "T", 0)
        code.extend_from_slice(&[0x6a, 0, 0x68]);
        let cap_patch = code.len();
        code.extend_from_slice(&0u32.to_le_bytes());
        code.extend_from_slice(&[0x57, 0x6a, 0]);
        code.extend_from_slice(&[0xff, 0x15]);
        code.extend_from_slice(&iat_msgbox.to_le_bytes());
        // ExitProcess(eax) (IDOK = 1)
        code.push(0x50);
        code.extend_from_slice(&[0xff, 0x15]);
        code.extend_from_slice(&iat_exit.to_le_bytes());

        let fmt_va = base + 0x1000 + code.len() as u32;
        put32(&mut code, fmt_patch, fmt_va);
        code.extend_from_slice(b"n=%d\0");
        let cap_va = base + 0x1000 + code.len() as u32;
        put32(&mut code, cap_patch, cap_va);
        code.extend_from_slice(b"T\0");

        let mut b = PeBuilder::new(base, false);
        b.text = code;
        b.idata = idata;
        let pe = b.finish();
        let mut proc = Win32Process::load(&pe, &["msg".into()], Vec::new(), false).unwrap();
        proc.output = OutputSink::Buffer(Vec::new());
        let exit = proc.run_budget(10_000).unwrap();
        assert_eq!(exit, Some(1));
        match proc.output {
            OutputSink::Buffer(buf) => assert_eq!(buf, b"[MessageBox] T: n=7\n"),
            OutputSink::Stdio => unreachable!(),
        }
    }

    #[test]
    fn pe32_compiled_pil_block_and_smc_fallback() {
        use crate::native_application::DinePilCtx;
        unsafe extern "C" fn mock_block(ctx: *mut DinePilCtx, _budget: u32) {
            if (*ctx).eip == 0x0040_1000 {
                (*ctx).regs[0] = 7;
                (*ctx).eip = 0x0040_1005;
                (*ctx).steps_done = 1;
                (*ctx).exit_kind = 0;
            } else {
                (*ctx).exit_kind = 1;
            }
        }
        // mov eax, 7; ret (exits through EXIT_SENTINEL with eax & 0xff)
        let mut b = PeBuilder::new(0x0040_0000, false);
        b.writable_text = true;
        b.text = vec![0xb8, 7, 0, 0, 0, 0xc3];
        let pe = b.finish();

        let mut proc = Win32Process::load(&pe, &["smc".into()], Vec::new(), false).unwrap();
        let mut mask = vec![0u8; proc.code_len];
        mask[0] = 2;
        mask[1..5].fill(1);
        proc.attach_compiled(mock_block, mask);
        assert_eq!(proc.run_budget(100).unwrap(), Some(7));
        assert_eq!(proc.compiled_blocks, 1);

        let mut proc2 = Win32Process::load(&pe, &["smc".into()], Vec::new(), false).unwrap();
        let mut mask2 = vec![0u8; proc2.code_len];
        mask2[0] = 2;
        mask2[1..5].fill(1);
        proc2.attach_compiled(mock_block, mask2);
        proc2.write_user_bytes(0x0040_1001, &[99]).unwrap();
        assert_eq!(proc2.run_budget(100).unwrap(), Some(99));
        assert_eq!(proc2.compiled_blocks, 0);
    }
}
