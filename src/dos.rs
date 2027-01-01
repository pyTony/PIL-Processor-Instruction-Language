//! Bounded DOS executable importer and diagnostic runner, not a DOS/BIOS kernel.
use std::{collections::BTreeMap,fmt::Write as _,io::Read,path::Path};
use super::Cpu;
use super::address::{MemoryContext,SegmentCache,SegmentRegister};
use super::guest::{GuestError,Image,Operation,SYSTEM_RANGES};
use super::memory::{MemWidth,Ram};
use crate::pc::{ports,soundblaster,rtc,vga,serial,keyboard,history,disks};
#[path="dos/memory.rs"]
mod memory_arena;
use memory_arena::{Arena,memory_service};
// Declared compatibility version of this bounded host shim, not an OS boot.
const DOS_COMPAT_VERSION:u16=0x1606; // major6, minor22 decimal
const PSP:u16=0x1000;
const LOAD:u16=PSP+0x10;
const LIMIT:usize=0xa0000;
/// Default physical RAM; DOS MCB allocations still end at the 640 KiB LIMIT.
const PHYSICAL_RAM:usize=crate::bios::boot::DEFAULT_RAM;
/// Paragraphs of the environment block the probe gives each program.
const ENV_PARAS:u16=0x10;
const ENV:u16=PSP-1-ENV_PARAS;
/// Segment of Dine's DOS data: the critical-error and InDOS bytes (AH34) at
/// offsets 0 and 1, and the AH52 list of lists at SYSVARS with the first MCB
/// segment in the word before it.
const DOSDATA:u16=0x0070;
const INDOS:u16=0x0001;
const SYSVARS:u16=0x0026;
/// Offset in DOSDATA of the single-block System File Table (AH52 +04h),
/// and its DOS 4-6 entry count (59 bytes per entry, clear of XMS at 03D0h).
const SFT:u16=0x0400;
const SFT_COUNT:u16=40;
/// Offset in DOSDATA of the 128-byte line buffer CON reads (AH3F) edit into.
const CON_LINE:u16=0x0300;
/// BIOS timer ticks in 24 hours (INT1A, BDA 0040:006C).
use crate::pc::TICKS_PER_DAY;
pub const MAX_FILE:usize=16*1024*1024;
pub const MAX_STEPS:usize=1_000_000;
/// test386 runs tens of millions of instructions (its LEA test alone).
pub const MAX_ROM_STEPS:usize=1_000_000_000;
#[cfg(test)]
const MAX_OUTPUT:usize=crate::host_io::DOS_OUTPUT_LIMIT;
use crate::bios::{int09,planar,rom as bios_rom,vectors};
#[cfg(test)]
use crate::bios::disk as bios_disk;
#[path="dos/services.rs"]
mod services;
#[path="dos/console.rs"]
pub(crate) mod console;
#[path="host/session.rs"]
pub mod session;
#[path="host/console.rs"]
pub(crate) mod host_console;
#[path="host/vga_text.rs"]
pub(crate) mod vga_text;
#[path="host/setup.rs"]
pub(crate) mod setup;
#[path="dos/files.rs"]
mod files;
#[path="dos/lfn.rs"]
mod lfn;
#[path="dos/nls.rs"]
mod nls;
#[path="dos/exec.rs"]
mod exec;
#[path="host/folder_disk.rs"]
mod folder_disk;
pub(crate) use folder_disk::FolderDisk;
#[path="host/boot.rs"]
mod boot;
#[path="host/savestate.rs"]
pub(crate) mod savestate;
#[path="host/guest_keymap.rs"]
pub(crate) mod guest_keymap;
pub use boot::tar_floppy;
#[cfg(any(test, feature = "development"))]
pub use boot::{probe as boot_probe,parse_script as boot_script,script_probe as boot_script_probe};
pub(crate) use boot::{boot_with_cow_mode,cdrom_arg};
#[cfg(test)]
pub(crate) use boot::boot_with_overlay;
#[cfg(any(test, feature = "development"))]
pub(crate) use boot::boot_command;
#[cfg(test)]
pub(crate) use boot::{boot,boot_with_hard_disk};
#[path="dos/xms.rs"]
mod xms;
#[path="dos/break.rs"]
mod brk;
#[path="dos/mouse.rs"]
mod mouse;
#[path="dos/aux_device.rs"]
mod aux_device;
// Machine- and BIOS-level tests that run through Dine's loader and BIOS.
#[cfg(test)]
#[path="../tests/unit/dos_vectors.rs"]
mod vectors_tests;
#[cfg(test)]
#[path="../tests/unit/dos_port_io.rs"]
mod port_io_tests;
#[cfg(test)]
#[path="../tests/unit/dos_rtc.rs"]
mod rtc_tests;
#[cfg(test)]
#[path="../tests/unit/dos_string_io.rs"]
mod string_io_tests;
#[cfg(test)]
#[path="../tests/unit/dos_ata.rs"]
mod ata_tests;
#[cfg(test)]
#[path="../tests/unit/dos_fdc.rs"]
mod fdc_tests;
#[cfg(test)]
#[path="../tests/unit/dos_keyboard.rs"]
mod keyboard_tests;
#[cfg(test)]
#[path="../tests/unit/dos_vga_font.rs"]
mod vga_font_tests;
#[cfg(test)]
#[path="../tests/unit/dos_vga_regs.rs"]
mod vga_regs_tests;
use services::dispatch as service;
#[cfg(any(feature = "dine-library", test))]
pub(crate) fn compiled_interrupt(
    guest: &mut Loaded,
    vector: u8,
    output: &mut impl crate::host_io::Output,
) -> Result<Option<u8>, String> {
    let ah = (guest.cpu.regs[0] >> 8) as u8;
    if !matches!(vector, 0x10 | 0x16 | 0x20 | 0x21)
        || (vector == 0x21 && matches!(ah, 0x25 | 0x31 | 0x4b))
        || !vectors::answered(guest, vector)?
    {
        return Err(format!("INT {vector:02x}h AH={ah:02x} needs an unsupported compiled-mode control transfer or service"));
    }
    if console::waiting(guest, vector)? {
        return Err("compiled guest requested blocking input".into());
    }
    let result = service(guest, vector, output);
    if std::mem::take(&mut guest.dos.input_wait) {
        return Err("compiled guest requested blocking input".into());
    }
    result
}

#[cfg(any(feature = "dine-library", test))]
pub(crate) fn compiled_port(
    guest: &mut Loaded, port: u16, bytes: u8, input: bool, value: u32,
) -> Result<u32, String> {
    let opcode = (if input { 0xec } else { 0xee }) | u8::from(bytes != 1);
    let saved = std::mem::replace(&mut guest.cpu.regs[0], value);
    let result = ports::transfer(guest, opcode, port, bytes);
    let accumulator = std::mem::replace(&mut guest.cpu.regs[0], saved);
    result.map(|()| accumulator)
}

#[derive(Clone,Debug,PartialEq,Eq)]
pub enum Format{Com,Mz}
/// The machine running Dine's DOS.
pub type Loaded=crate::pc::Machine<Dos>;
/// Dine's DOS and BIOS answer the device events that depend on the
/// firmware: keys reach a program's IRQ1 handler only when Dine can run it,
/// IRQs go through Dine's vector entries, and the VGA controllers follow the
/// BIOS mode outside a booted machine.
impl crate::pc::Firmware for Dos{
    fn keyboard_irq_owned(p:&Loaded)->Result<bool,String>{crate::bios::keyboard_irq_owned(p)}
    fn deliver_irq(p:&mut Loaded,vector:u8)->Result<(),String>{vectors::deliver_irq(p,vector)}
    fn vga_controller_io(p:&mut Loaded,port:u16,input:bool,value:u16,word:bool)->Result<u16,String>{
        crate::bios::vga_controller_io(p,port,input,value,word)
    }
}
/// DOS state Dine keeps for the program it runs, apart from the machine
/// (CPU, memory, devices) it runs on.
#[derive(Clone)]
pub struct Dos{
    arena:Arena,
    pub format:Format,
    pub relocations:usize,
    pub module_bytes:usize,
    pub header_bytes:usize,
    pub module_base:u32,
    pub allocated_end:u32,
    pub trailing_bytes:usize,
    pub open_handles:u32,
    /// Most recent reported DOS error for INT 21h/AH=59h.
    pub dos_error:u16,
    pub dta:(u16,u16),
    /// DOS console state: scan code owed after an ASCII-0 key, and an AH0C flush
    /// already performed for the read that is waiting.
    pub pending_scan:Option<u8>,
    pub flushed:bool,
    /// AH0A line being edited across waits: bytes so far, entry column, first key.
    pub line:Option<(Vec<u8>,usize,bool)>,
    /// Set by a service that consumed what input there was and must wait.
    pub input_wait:bool,
    /// AH58 allocation strategy (first fit only is modelled) and the AH31
    /// paragraphs kept resident when the program terminated that way.
    pub alloc_strategy:u8,
    pub resident:Option<u16>,
    /// Handle masks for resident PSPs and processes switched out via AH50.
    inactive_handles:BTreeMap<u16,u32>,
    /// The program's own file, which opens read-only by its upper-case base
    /// name from any directory, and the drive with the files AH3D opened.
    pub own_file:std::sync::Arc<Vec<u8>>,
    pub own_name:Vec<u8>,
    pub drive:files::Drives,
    /// The running program's PSP, the parents waiting in EXEC, the last
    /// child's return code for AH4D, and console bytes AH3F read but did not
    /// return yet.
    pub psp:u16,
    exec:Vec<exec::Frame>,
    in_memory:Vec<exec::InMemoryChild>,
    /// Programs loaded by EXEC AL=01h remain allocated while the caller runs.
    load_only:Vec<exec::LoadedChild>,
    pub return_code:u16,
    con_pending:Vec<u8>,
    pub(super) con_info:[u8;3],
    /// The BREAK setting of INT21/AH33 AL=00h-02h; DOS starts with it off.
    pub break_check:bool,
    /// The VERIFY setting of INT21/AH2E (set) and AH54 (get); off at start.
    pub verify:bool,
    dos_date_adjust:i64,
    /// The DOS country code (001 or 358) for AH38 and AH65.
    pub country:u16,
    /// INT 23h handlers Dine called for Ctrl-C that have not returned yet.
    breaks:Vec<brk::Frame>,
    /// Optional software INT 33h mouse driver, enabled by interactive sessions.
    mouse:mouse::Mouse,
    /// The XMS 3.0 driver (installed unless PIL_XMS=off or `select_xms`).
    xms:xms::Xms,
}
/// What Dine adds to the machine it runs on (`Loaded` is the pil-pc crate's
/// `Machine<Dos>`, so these are trait methods; bring the trait into scope).
pub(crate) trait LoadedOps{
    /// Inject one BIOS scan/ASCII word; false means the bounded ring is full.
    #[allow(dead_code)]
    fn enqueue_key(&mut self,key:u16)->Result<bool,String>;
    /// Ctrl+Break: see `brk::ctrl_break`. Retained for a future frontend hook.
    #[allow(dead_code)]
    fn ctrl_break(&mut self)->Result<(),String>;
    /// Install or remove the XMS driver before the first guest instruction.
    #[allow(dead_code)]
    fn select_xms(&mut self,installed:bool)->Result<(),String>;
    /// Select the optional 80387 backend before executing the first guest instruction.
    /// Keep the BIOS equipment word consistent with INT 11h without replacing
    /// unrelated BDA bits. Commit the device only after the RAM write succeeds.
    fn select_fpu(&mut self,present:bool)->Result<(),String>;
    /// Select the CPU model (`386` default, or `486dx`) before executing the
    /// first guest instruction. Selecting `486dx` also enables the integrated FPU.
    fn select_cpu(&mut self,model:crate::address::CpuModel)->Result<(),String>;
    /// Select installed physical RAM in MiB (`2..=1024`, default 16) before
    /// executing the first guest instruction.
    fn select_ram_mb(&mut self,mb:u32)->Result<(),String>;
    /// Run the RTC and DOS's date in `year` (1980-2099), from today's month,
    /// day and time on the session clock: for systems that cannot read a
    /// date in this century (Linux 0.99 takes CMOS year 26 as 1926).
    fn set_rtc_year(&mut self,year:u32)->Result<(),String>;
}
impl LoadedOps for Loaded{
    fn enqueue_key(&mut self,key:u16)->Result<bool,String>{console::enqueue(self,key)}
    fn ctrl_break(&mut self)->Result<(),String>{brk::ctrl_break(self)}
    fn select_xms(&mut self,installed:bool)->Result<(),String>{
        memory_arena::set_umbs(self,installed)?;self.dos.xms.set_installed(installed);Ok(())
    }
    fn select_fpu(&mut self,present:bool)->Result<(),String>{
        if !present&&self.image.cpu_model.is_486(){
            return Err("486DX has an integrated FPU; FPU cannot be set to none".into());
        }
        let selected=if present{super::fpu::Fpu::present()}else{super::fpu::Fpu::default()};
        let equipment=self.ram.load(0x410,MemWidth::Word).map_err(|e|format!("FPU BIOS equipment read: {e:?}"))? as u16;
        self.ram.store(0x410,MemWidth::Word,u32::from(selected.equipment(equipment))).map_err(|e|format!("FPU BIOS equipment write: {e:?}"))?;
        if present { self.image.msw=(self.image.msw&!0x0004)|0x0012; } else { self.image.msw&=!0x0012; }
        self.fpu=selected;
        // A booted operating system takes the 387's errors through IRQ13.
        self.fpu.set_error_irq(self.booted);
        Ok(())
    }
    fn select_cpu(&mut self,model:crate::address::CpuModel)->Result<(),String>{
        if model.is_486(){
            self.select_fpu(true)?;
        }
        self.image.cpu_model=model;
        self.cache.clear();
        self.blocks.clear();
        Ok(())
    }
    fn select_ram_mb(&mut self,mb:u32)->Result<(),String>{
        if !(crate::bios::boot::MIN_RAM_MB..=crate::bios::boot::MAX_RAM_MB).contains(&mb){
            return Err(format!("RAM size {mb} MiB must be {}..={} MiB",crate::bios::boot::MIN_RAM_MB,crate::bios::boot::MAX_RAM_MB));
        }
        let bytes=(mb as usize)*1024*1024;
        if bytes!=self.ram.bytes().len(){
            self.ram.resize(bytes)?;
            self.image.system[2]=(0x100000,bytes as u32);
            if self.booted{self.image.end=bytes as u32;}
            self.cache.clear();
            self.blocks.clear();
        }
        Ok(())
    }
    fn set_rtc_year(&mut self,year:u32)->Result<(),String>{
        if !(1980..=2099).contains(&year){return Err(format!("RTC year {year} is outside 1980..2099"));}
        let (year,month,day)=self.rtc.date_in_year(self.clock_offset,year);
        self.dos.dos_date_adjust=self.rtc.set_dos_date(self.clock_offset,self.dos.dos_date_adjust,year,month,day);
        Ok(())
    }
}
fn word(bytes:&[u8],at:usize)->Result<u16,String>{
    let b=bytes.get(at..at+2).ok_or("truncated DOS header/relocation word")?;Ok(u16::from_le_bytes([b[0],b[1]]))
}
fn put_word(bytes:&mut[u8],at:usize,n:u16){bytes[at..at+2].copy_from_slice(&n.to_le_bytes());}
/// Updates the active PSP and mirrors it into DOS's Swappable Data Area
/// (SDA + 10h at DOSDATA:0010), which DPMI hosts and TSRs read directly.
pub(super) fn set_psp(p:&mut Loaded,psp:u16)->Result<(),String>{
    p.dos.psp=psp;
    p.ram.store(u32::from(DOSDATA)*16+0x10,MemWidth::Word,u32::from(psp))
        .map_err(|e|format!("DOS SDA PSP write: {e:?}"))
}
/// C000:0000..F000:FFFF reads as an empty bus (FFh, so no option-ROM 55AAh
/// signature) and is read-only. The top 16 bytes carry what a PC/AT-class BIOS
/// identifies itself with: the reset jump, a BIOS date at F000:FFF5 and model
/// byte FCh at F000:FFFE. No BIOS code is present; services are answered by Dine.
/// The list of lists holds only what Dine models: the first MCB, 512-byte
/// sectors, a single-block SFT header and a NUL device header ending the device
/// chain. Pointers to structures Dine has no (DPB, CLOCK$, CON, buffers, CDS,
/// FCBs) are FFFF:FFFF, and there are no block devices or drives yet.
fn dos_data(ram:&mut Ram)->Result<(),String>{
    let mut data=vec![0u8;usize::from(brk::HANDLER)+brk::CODE.len()];
    put_word(&mut data,0x10,PSP);
    put_word(&mut data,usize::from(SYSVARS)-2,ENV-1);
    for field in [0x00,0x08,0x0c,0x12,0x16,0x1a]{data[usize::from(SYSVARS)+field..][..4].fill(0xff);}
    put_word(&mut data,usize::from(SYSVARS)+0x04,SFT);
    put_word(&mut data,usize::from(SYSVARS)+0x06,DOSDATA);
    put_word(&mut data,usize::from(SYSVARS)+0x10,512);
    let nul=usize::from(SYSVARS)+0x22;data[nul..nul+4].fill(0xff);put_word(&mut data,nul+4,0x8004);data[nul+10..nul+18].copy_from_slice(b"NUL     ");
    data[usize::from(brk::HANDLER)..][..brk::CODE.len()].copy_from_slice(&brk::CODE);
    ram.write_bytes(u32::from(DOSDATA)*16,&data).map_err(|e|format!("DOS data area: {e:?}"))?;
    let mut sft=vec![0u8;6+usize::from(SFT_COUNT)*59];
    sft[0..4].fill(0xff);
    put_word(&mut sft,4,SFT_COUNT);
    ram.write_bytes(u32::from(DOSDATA)*16+u32::from(SFT),&sft).map_err(|e|format!("DOS SFT table: {e:?}"))?;
    // INT 23h starts at Dine's default Ctrl-C handler, which aborts the program.
    ram.store(0x23*4,MemWidth::Dword,u32::from(DOSDATA)<<16|u32::from(brk::HANDLER)).map_err(|e|format!("INT 23h vector: {e:?}"))?;
    xms::install(ram)?;
    nls::install(ram)
}
#[cfg(test)]
pub(crate) use tests::hello;
pub fn read_file(path:&Path)->Result<Vec<u8>,String>{
    let file=std::fs::File::open(path).map_err(|e|e.to_string())?;let mut bytes=Vec::new();
    file.take((MAX_FILE+1)as u64).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
    if bytes.len()>MAX_FILE{return Err(format!("DOS input exceeds {} MiB file limit",MAX_FILE>>20));}Ok(bytes)
}
fn base_name(path:&[u8])->Vec<u8>{
    let start=path.iter().rposition(|&b|matches!(b,b'/'|b'\\'|b':')).map_or(0,|i|i+1);
    path[start..].iter().filter(|b|b.is_ascii_graphic()).map(|b|b.to_ascii_uppercase()).take(12).collect()
}
const BLASTER_ENV:&[u8]=b"BLASTER=A220 I5 D1 H5 T6\0";
/// DOS 3+ environment: COMSPEC, TEMP on the memory drive when there is one,
/// an empty string ending the list, the count word 1, then the program's
/// own path: `path` on the default drive.
fn environment(path:&[u8],drive:u8,temp:Option<u8>)->Vec<u8>{
    let drive=char::from(drive);
    let mut env=format!("COMSPEC={drive}:\\COMMAND.COM\0").into_bytes();
    if let Some(temp)=temp{env.extend(format!("TEMP={}:\\\0",char::from(temp)).bytes());}
    env.extend_from_slice(BLASTER_ENV);
    env.extend(format!("\0\x01\0{drive}:\\").bytes());env.extend(path);env.push(0);
    env
}
pub use files::{MemDir,Source};
/// Adjust the initial environment when configuration supplies the DOS drive.
pub(crate) fn select_startup_drive(p:&mut Loaded,letter:u8)->Result<(),String>{
    let env=p.ram.load(u32::from(p.dos.psp)*16+0x2c,MemWidth::Word).map_err(|e|format!("DOS environment pointer: {e:?}"))?*16;
    let tail=b"COMSPEC=A:\\COMMAND.COM\0".len()+if p.dos.drive.memory_letter().is_some(){b"TEMP=Z:\\\0".len()}else{0}+BLASTER_ENV.len()+3;
    for at in [env+8,env+tail as u32]{p.ram.check_write(at,MemWidth::Byte).map_err(|e|format!("DOS environment: {e:?}"))?;}
    p.dos.drive.select_default(letter)?;
    for at in [env+8,env+tail as u32]{p.ram.store(at,MemWidth::Byte,u32::from(letter)).map_err(|e|format!("DOS environment: {e:?}"))?;}
    Ok(())
}
use nls::COUNTRIES;
#[cfg(any(test, feature = "development"))]
/// Set PATH in the first program's environment (added, or replaced when
/// there is one), keeping the other strings and the program path after
/// them. The whole block must still fit the environment's paragraphs.
pub(crate) fn set_environment_path(p:&mut Loaded,value:&str)->Result<(),String>{
    let env=p.ram.load(u32::from(p.dos.psp)*16+0x2c,MemWidth::Word).map_err(|e|format!("DOS environment pointer: {e:?}"))?*16;
    let size=usize::from(ENV_PARAS)*16;
    let mut block=vec![0u8;size];
    for (i,b) in block.iter_mut().enumerate(){*b=p.ram.load(env+i as u32,MemWidth::Byte).map_err(|e|format!("DOS environment: {e:?}"))? as u8;}
    let block=with_path(&block,value.as_bytes()).ok_or("DOS environment: no room for PATH")?;
    for at in [env,env+size as u32-1]{p.ram.check_write(at,MemWidth::Byte).map_err(|e|format!("DOS environment: {e:?}"))?;}
    p.ram.write_bytes(env,&block).map_err(|e|format!("DOS environment: {e:?}"))
}
/// Where a host-launched program (a native application or a Dine launcher)
/// finds itself and its files, as when DOS runs it from its own folder:
/// - The launch folder is the default drive and directory. A configured
///   host drive that contains it is used (cd'ed into); otherwise it goes on
///   a free letter, so every configured drive stays.
/// - The program's path in its environment (DOS 3+, what programs read to
///   find support files beside themselves) names `program_folder`, the
///   host executable's folder: through a configured drive that contains
///   it, else that folder mounted on a free letter.
#[cfg(any(feature = "dine-library", test))]
pub(crate) fn place_host_program(p:&mut Loaded,launch:&Path,program_folder:&Path,name:&str)->Result<(),String>{
    match p.dos.drive.host_location(launch){
        Some((letter,path))=>{select_startup_drive(p,letter)?;p.dos.drive.select_directory(letter,path)?;}
        None=>{
            // Every configured drive stays; the launch folder takes a free
            // letter (C: only when all of A:-E: are in use).
            let letter=p.dos.drive.free_letter().unwrap_or(b'C');
            p.dos.drive.mount(letter,Source::Host(launch.to_path_buf()))?;select_startup_drive(p,letter)?;
        }
    }
    let directory=match p.dos.drive.host_location(program_folder){
        Some((letter,path))=>files::Drives::dos_directory(letter,&path),
        None=>{
            let Some(letter)=p.dos.drive.free_letter() else{return Ok(())};
            p.dos.drive.mount(letter,Source::Host(program_folder.to_path_buf()))?;
            files::Drives::dos_directory(letter,&[])
        }
    };
    let mut path=directory;path.extend(base_name(name.as_bytes()));
    set_program_path(p,&path)
}
/// Set the program's own path after the first program's environment
/// strings (what DOS 3+ programs read to find files beside themselves),
/// keeping the strings. The whole block must still fit.
#[cfg(any(feature = "dine-library", test))]
pub(crate) fn set_program_path(p:&mut Loaded,value:&[u8])->Result<(),String>{
    let env=p.ram.load(u32::from(p.dos.psp)*16+0x2c,MemWidth::Word).map_err(|e|format!("DOS environment pointer: {e:?}"))?*16;
    let size=usize::from(ENV_PARAS)*16;
    let mut block=vec![0u8;size];
    for (i,b) in block.iter_mut().enumerate(){*b=p.ram.load(env+i as u32,MemWidth::Byte).map_err(|e|format!("DOS environment: {e:?}"))? as u8;}
    let block=with_program(&block,value).ok_or("DOS environment: no room for the program path")?;
    for at in [env,env+size as u32-1]{p.ram.check_write(at,MemWidth::Byte).map_err(|e|format!("DOS environment: {e:?}"))?;}
    p.ram.write_bytes(env,&block).map_err(|e|format!("DOS environment: {e:?}"))
}
/// `block` with the program path after the count word replaced by `value`.
#[cfg(any(feature = "dine-library", test))]
fn with_program(block:&[u8],value:&[u8])->Option<Vec<u8>>{
    let mut at=0;
    loop{
        let end=at+block.get(at..)?.iter().position(|&b|b==0)?;
        if end==at{break;}
        at=end+1;
    }
    let mut out=block.get(..at+1)?.to_vec();
    out.extend([1,0]);out.extend(value);out.push(0);
    if out.len()>block.len(){return None;}
    out.resize(block.len(),0);
    Some(out)
}
#[cfg(any(test, feature = "development"))]
/// `block` (an environment: strings, an empty one, count word, program
/// path) with PATH=`value`, the same size, or None when it does not fit
/// or the block is not an environment.
fn with_path(block:&[u8],value:&[u8])->Option<Vec<u8>>{
    let mut strings=Vec::new();let mut at=0;
    loop{
        let end=at+block.get(at..)?.iter().position(|&b|b==0)?;
        if end==at{break;}
        strings.push(&block[at..end]);at=end+1;
    }
    let rest=block.get(at+1..)?;
    let count=u16::from_le_bytes([*rest.first()?,*rest.get(1)?]);
    let tail=if count==0{&rest[..2]}else{let n=2+rest[2..].iter().position(|&b|b==0)?+1;&rest[..n]};
    let mut path=b"PATH=".to_vec();path.extend(value);
    let mut out=Vec::new();let mut placed=false;
    for string in strings{
        if string.len()>=5&&string[..5].eq_ignore_ascii_case(b"PATH="){if !placed{out.extend(&path);out.push(0);placed=true;}continue;}
        out.extend(string);out.push(0);
    }
    if !placed{out.extend(&path);out.push(0);}
    out.push(0);out.extend(tail);
    if out.len()>block.len(){return None;}
    out.resize(block.len(),0);
    Some(out)
}
/// DOS PSP tail format: count, leading space, CP437 text, CR.
pub(crate) fn command_tail(ram:&mut Ram,psp_base:u32,text:&str)->Result<(),String>{
    let encoded=crate::dos_encoding::command_line(text)?;
    let mut tail=vec![encoded.len() as u8+1,b' '];tail.extend(encoded);tail.push(0x0d);
    ram.write_bytes(psp_base+0x80,&tail).map_err(|e|format!("{e:?}"))
}
/// Puts `text` in the PSP command tail at 80h as COMMAND.COM passes it: a
/// count, a leading space, the text and CR. Unicode is encoded as CP437, up to
/// 125 DOS bytes, so that the tail fits its 127 bytes.
pub fn set_command_tail(p:&mut Loaded,text:&str)->Result<(),String>{
    command_tail(&mut p.ram,u32::from(PSP)*16,text)
}
/// Loads a program with no drives: A: is an empty read-only drive.
pub fn load(bytes:&[u8],name:&str)->Result<Loaded,String>{load_with_drives(bytes,name,Vec::new(),None)}

/// FreeDOS DosExeLoader counts resident paragraphs in a 16-bit word.
/// Validate the full file declaration before calling this. The last page
/// is read up to EOF, even when the declared byte count is smaller.
fn mz_load_end(pages:usize,header:usize,file_len:usize)->Option<usize>{
    let end=((pages & 0x7ff)*512).min(file_len);
    (end>header).then_some(end)
}
/// Loads a program with `drives` as read-only C:, D:, ...; `path` is where the
/// program lies on C: (else its base name in the root).
pub fn load_with_drives(bytes:&[u8],name:&str,drives:Vec<Source>,path:Option<&str>)->Result<Loaded,String>{
    load_program(bytes, name, drives, path, None)
}
#[cfg(any(feature = "dine-library", test))]
pub(crate) fn load_compiled_com(
    data: &[u8], image_len: usize, offset: usize, name: &str, drives: Vec<Source>,
) -> Result<Loaded, String> {
    if image_len > 0xff00 || offset > image_len || data.len() > image_len - offset {
        return Err("compiled COM data lies outside its reserved image".into());
    }
    load_program(data, name, drives, None, Some((image_len, offset)))
}
fn load_program(bytes:&[u8],name:&str,drives:Vec<Source>,path:Option<&str>,compiled_image:Option<(usize,usize)>)->Result<Loaded,String>{
    let compiled=compiled_image.is_some();
    let (image_len, data_offset) = compiled_image.unwrap_or((bytes.len(), 0));
    for source in &drives{if let Source::Host(root)=source{if !root.is_dir(){return Err(format!("mount {} is not a folder",root.display()));}}}
    let drive=files::Drives::new(drives);
    let program=match path{
        Some(path)=>path.bytes().map(|b|if b==b'/'{b'\\'}else{b.to_ascii_uppercase()}).filter(|b|b.is_ascii_graphic()).take(64).collect(),
        None=>base_name(name.as_bytes()),
    };
    if (!compiled&&bytes.is_empty())||bytes.len()>MAX_FILE{return Err(format!("DOS input must contain 1..{MAX_FILE} bytes"));}
    let mz=!compiled&&(bytes.starts_with(b"MZ")||bytes.starts_with(b"ZM"));
    if !compiled&&!mz&&Path::new(name).extension().is_some_and(|x|x.to_str().is_some_and(|s|s.eq_ignore_ascii_case("exe"))){
        return Err(".EXE input requires a DOS MZ/ZM header; not a raw monitor image".into());
    }
    let(mut format,mut cpu,mut selectors,mut header_bytes,mut relocations)=(Format::Com,Cpu::default(),[PSP;6],0,0);
    let(mut module_base,mut module_bytes,mut allocation_end,mut trailing)=(u32::from(PSP)*16+0x100,image_len,LIMIT,0);
    let mut module=bytes.to_vec();
    cpu.eip=0x100;cpu.regs[4]=0xfffe;cpu.eflags=0x202;
    if mz{
        format=Format::Mz;
        if bytes.len()<28{return Err("truncated MZ header (minimum 28 bytes)".into());}
        let last=usize::from(word(bytes,2)?);let pages=usize::from(word(bytes,4)?);
        if pages==0||last>511{return Err("invalid MZ page/last-page size".into());}
        let declared=(pages-1)*512+if last==0{512}else{last};
        header_bytes=usize::from(word(bytes,8)?)*16;
        if header_bytes<28||header_bytes>=declared||declared>bytes.len(){return Err("MZ header/module sizes exceed file or describe an empty module".into());}
        if word(bytes,26)?!=0{return Err("MZ overlays are not supported".into());}
        if header_bytes>=64{
            let at=u32::from_le_bytes(bytes[60..64].try_into().unwrap())as usize;
            if let Some(sig)=bytes.get(at..at.saturating_add(2)){
                if [b"NE".as_slice(),b"LE",b"LX",b"PE",b"W3",b"W4"].contains(&sig){return Err("NE/LE/LX/PE/Windows executables are not DOS MZ inputs for this probe".into());}
            }
        }
        let min=usize::from(word(bytes,10)?);let max=usize::from(word(bytes,12)?);
        if max<min{return Err("MZ maximum allocation is below minimum".into());}
        if min==0&&max==0{return Err("MZ high-load convention (min=max=0) is not supported".into());}
        let loaded=mz_load_end(pages,header_bytes,bytes.len()).ok_or("MZ resident pages do not extend past the header")?;
        module=bytes[header_bytes..loaded].to_vec();module_bytes=module.len();trailing=bytes.len()-loaded;
        let resident=(module_bytes+15)/16;let available=(LIMIT-usize::from(PSP)*16)/16;
        if 16+resident+min>available{return Err("MZ image/minimum allocation exceeds conventional probe memory".into());}
        allocation_end=(usize::from(PSP)+(16+resident+max).min(available))*16;
        module_base=u32::from(LOAD)*16;
        relocations=usize::from(word(bytes,6)?);let table=usize::from(word(bytes,24)?);
        if relocations!=0&&(table<28||table+relocations*4>header_bytes){return Err("MZ relocation table is outside header".into());}
        for i in 0..relocations{
            let at=table+i*4;let offset=usize::from(word(bytes,at)?);let seg=usize::from(word(bytes,at+2)?);
            let target=seg*16+offset;
            if target+2>module.len(){return Err(format!("MZ relocation {i} is outside load module"));}
            let n=word(&module,target)?.wrapping_add(LOAD);put_word(&mut module,target,n);
        }
        let cs=word(bytes,22)?;let ip=word(bytes,20)?;let ss=word(bytes,14)?;let sp=word(bytes,16)?;
        // MZ segment values are relocated as16-bit words. FFF0:0100 commonly
        // wraps CS to the PSP while still entering the module at LOAD:0000.
        let cs=LOAD.wrapping_add(cs);let ss=LOAD.wrapping_add(ss);
        let cs_base=usize::from(cs)*16;let entry=cs_base+usize::from(ip);
        if entry<module_base as usize||entry>=module_base as usize+module.len(){return Err("MZ initial CS:IP is outside load module".into());}
        if usize::from(ss)*16<usize::from(PSP)*16||usize::from(ss)*16+usize::from(sp)>allocation_end{return Err("MZ initial SS:SP is outside allocated probe block".into());}
        selectors[SegmentRegister::Cs.index()]=cs;selectors[SegmentRegister::Ss.index()]=ss;
        cpu.eip=u32::from(ip);cpu.regs[4]=u32::from(sp);
    }else if bytes.len()>0xff00{return Err("COM input exceeds 65280-byte single-segment limit".into());}
    // Conventional memory plus the 64 KiB high-memory area; DOS starts with
    // A20 masked. This does not advertise extended-memory or protected-mode support.
    let mut ram=Ram::new(PHYSICAL_RAM);ram.set_a20_enabled(false);
    console::initialize(&mut ram)?;
    bios_rom(&mut ram)?;
    let psp_base=u32::from(PSP)*16;let mut psp=[0u8;256];psp[..2].copy_from_slice(&[0xcd,0x20]);
    put_word(&mut psp,2,(allocation_end/16)as u16);psp[0x18..0x1d].copy_from_slice(&[0,1,2,3,4]);psp[0x1d..0x2c].fill(0xff);
    put_word(&mut psp,0x40,DOS_COMPAT_VERSION);psp[0x81]=0x0d;put_word(&mut psp,0x2c,ENV);
    put_word(&mut psp,0x32,20);put_word(&mut psp,0x34,0x18);put_word(&mut psp,0x36,PSP);
    ram.write_bytes(psp_base,&psp).map_err(|e|format!("{e:?}"))?;
    ram.write_bytes(u32::from(ENV)*16,&environment(&program,drive.letter(),drive.memory_letter())).map_err(|e|format!("{e:?}"))?;
    ram.write_bytes(module_base + data_offset as u32,&module).map_err(|e|format!("{e:?}"))?;
    if format==Format::Com{ram.store(psp_base+0xfffe,MemWidth::Word,0).map_err(|e|format!("{e:?}"))?;}
    let segments=selectors.map(SegmentCache::real_mode);
    let arena=Arena::new((allocation_end/16)as u16);arena.write_initial(&mut ram)?;
    dos_data(&mut ram)?;
    // The first program's PSP keeps the INT 22h/23h/24h vectors it started with.
    for(at,vector)in [(0x0a,0x22u32),(0x0e,0x23),(0x12,0x24)]{
        let saved=ram.load(vector*4,MemWidth::Dword).map_err(|e|format!("{e:?}"))?;
        ram.store(psp_base+at,MemWidth::Dword,saved).map_err(|e|format!("{e:?}"))?;
    }
    ram.store(0x460,MemWidth::Word,0x0607).map_err(|e|format!("BIOS cursor initialization: {e:?}"))?;
    // Code may run anywhere in the block DOS gave the program (PSP to allocation
    // end), e.g. self-relocating unpackers; fetches elsewhere stay a Boundary.
    let mut system=[(0,0);SYSTEM_RANGES];
    // Dine's own guest code: the INT 23h handler and return point, then the
    // case-map routine and the XMS driver entry.
    system[0]=(u32::from(DOSDATA)*16+u32::from(brk::HANDLER),u32::from(DOSDATA)*16+u32::from(brk::HANDLER)+brk::CODE.len()as u32);
    system[3]=(nls::CODE.0,xms::CODE_END);
    system[1]=(vectors::ENTRIES,vectors::END);
    // Raw DOS extenders load executable code above 1 MiB themselves.
    system[2]=(0x100000,PHYSICAL_RAM as u32);
    with_upper_memory(Loaded{dos:Dos{arena,format,relocations,module_bytes,header_bytes,module_base,allocated_end:allocation_end as u32,trailing_bytes:trailing,open_handles:0x1f,dos_error:0,dta:(PSP,0x80),pending_scan:None,flushed:false,line:None,input_wait:false,alloc_strategy:0,resident:None,inactive_handles:Default::default(),own_file:std::sync::Arc::new(if compiled { Vec::new() } else { bytes.to_vec() }),own_name:base_name(name.as_bytes()),drive,psp:PSP,exec:Vec::new(),in_memory:Vec::new(),load_only:Vec::new(),return_code:0,con_pending:Vec::new(),con_info:[0xc3;3],break_check:false,verify:false,dos_date_adjust:0,country:1,breaks:Vec::new(),mouse:mouse::Mouse::default(),xms:xms::Xms::default()},cpu,ram,image:Image{fetch_base:psp_base,start:0,end:allocation_end as u32-psp_base,system,segments,selectors,msw:0x10,real_mode:true,ss_shadow:0,sti_shadow:0,tables:[(0,0),crate::interrupt::RESET_IDTR],controls:[0;2],flag_checkpoint:None,ldt_tr:[Default::default(),super::address::TR_RESET],paging:false,debug:super::address::DEBUG_RESET,cpu_model:super::address::CpuModel::I386,cr0_hi:0,cr4:0},selectors,timer_ticks:0,timer_tick_adjust:0,speaker:ports::Speaker::default(),sb:soundblaster::SoundBlaster::default(),clock_offset:None,cmos_index:0,cmos_shutdown:0,rtc:rtc::Rtc::default(),com1:None,cache:super::cache::DecodeCache::default(),rom_mode:false,fpu:super::fpu::Fpu::default(),vga:vga::Vga::default(),blocks:Default::default(),history:history::History::from_env(),services_trace:history::ServiceTrace::default(),transitions:history::TransitionRing::default(),disks:Default::default(),booted:false,fdc:Default::default(),ata:Default::default(),halted:false,nic:None})
}
/// DOS=UMB comes with the XMS driver (dos_memory_arena::set_umbs).
fn with_upper_memory(mut p:Loaded)->Result<Loaded,String>{
    if p.dos.xms.installed(){memory_arena::set_umbs(&mut p,true)?;}
    Ok(p)
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub enum Stop{Exit(u8),MissingEncoding{key:String,detail:String},Service(String),Fault(String),Boundary(String),Budget,WaitingForInput,Monitor(String)}
#[derive(Clone,Debug)]
pub struct Probe{
    pub ps2_irq12:u64,pub com1_irq4:u64,
    pub loaded:Loaded,pub stop:Stop,pub completed:usize,pub pil_steps:usize,pub dos_calls:usize,
    pub exceptions:Vec<ExceptionSite>,pub exception_count:usize,
    pub output:Vec<u8>,pub instructions:BTreeMap<String,usize>,pub stop_bytes:Vec<u8>,pub file_offset:Option<usize>,
}
#[path="dos/stoplog.rs"]
pub(super) mod stoplog;
#[path="dos/live_diagnostics.rs"]
mod live_diagnostics;
#[derive(Clone,Debug)]
pub struct ExceptionSite{pub vector:u8,pub detail:String,pub diagnostic:String,pub cs:u16,pub eip:u32}
impl ExceptionSite{
    fn capture(p:&Loaded,vector:u8,detail:&str)->Self{Self{vector,detail:detail.into(),diagnostic:stoplog::exception_diagnostic(p,vector),cs:p.selectors[1],eip:p.cpu.eip}}
}
fn bytes_at(p:&Loaded,n:u32)->Result<Vec<u8>,String>{
    p.image.fetch_signature(&p.ram,p.cpu.eip,n).map(|b|b[..n as usize].to_vec()).map_err(|e|format!("{e:?}"))
}
fn site_bytes(p:&Loaded)->Vec<u8>{
    (1..=8).filter_map(|n|bytes_at(p,n).ok().and_then(|b|b.last().copied())).collect()
}
fn opcode_key(bytes:&[u8])->String{
    let at=bytes.iter().position(|b|!matches!(*b,0x26|0x2e|0x36|0x3e|0x64|0x65|0x66|0x67)).unwrap_or(0);
    match bytes.get(at){Some(0x0f)=>format!("opcode 0f {}",bytes.get(at+1).map(|x|format!("{x:02x}")).unwrap_or_else(||"??".into())),Some(b)=>format!("opcode {b:02x}"),None=>"fetch/truncated encoding".into()}
}

/// Delivers an architectural fault to the program's real-mode handler, with
/// the faulting instruction's address as the return address. `None` keeps
/// the old stop: a model fault, a vector Dine still answers (no handler is
/// installed), or a mode where delivery is not modelled yet.
fn exception(p:&mut Loaded,e:&super::flow::ExecError,lazy:&mut super::LazyFlags)->Option<Result<ExceptionSite,String>>{
    let vector=crate::interrupt::vector(e)?;
    if !p.image.real_mode{
        // Protected and virtual-8086 mode: always through the IDT; Dine answers nothing there.
        lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
        let mut site=ExceptionSite::capture(p,vector,&format!("{e:?}"));
        let event=crate::interrupt::Event::fault(e,p.cpu.eip)?;
        if let (13,Some(code))=(vector,event.error_code){
            stoplog::selector_fault(p,code,&mut site.diagnostic);
        }
        if let (14,Some(address),Some(code))=(vector,event.cr2,event.error_code){
            stoplog::page_fault(p,address,code,&mut site.diagnostic);
        }
        return Some(vectors::deliver_protected(p,event).map(|()|{crate::interrupt::after_fault(&mut p.cpu,e);site}));
    }
    // A divide error with vector 0 still at its entry goes to the DOS
    // kernel's default handler there (services::divide_error).
    let kernel=vector==0&&vectors::at_own_entry(p,0)==Ok(true);
    if !kernel&&(vectors::answered(p,vector)!=Ok(false)||vectors::is_default_irq(p,vector)==Ok(true)){return None;}
    lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
    let site=ExceptionSite::capture(p,vector,&format!("{e:?}"));
    let eip=p.cpu.eip;
    let delivered=if kernel{vectors::deliver_fault_to_entry(p,vector,eip)}else{vectors::deliver_fault(p,vector,eip)};
    Some(delivered.map(|()|{crate::interrupt::after_fault(&mut p.cpu,e);site}))
}
pub fn run(p:Loaded,budget:usize)->Result<Probe,String>{
    let mut output=crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
    let mut probe=run_with_output(p,budget,&mut output)?;
    probe.output=output.into_bytes();Ok(probe)
}
pub fn run_with_output(p:Loaded,budget:usize,output:&mut impl crate::host_io::Output)->Result<Probe,String>{
    run_with_backend(p,budget,output,None)
}

/// Reduced 80x24 ANSI true-colour view for self-running Dine programs when
/// they wait for keyboard input in a 16-colour planar VGA mode. This is a
/// console preview, not a full VGA graphics frontend. It samples the actual
/// shared VGA planar framebuffer, without reinterpreting guest code.
#[cfg(windows)]
pub(crate) fn ansi_graphics_preview(p:&Loaded)->Option<String>{
    if p.vga.vbe.active.is_some(){
        let(width,height,pixels)=desktop_vga_raw(p)?;
        let(columns,rows)=(80usize,24usize);
        let mut rendered=String::new();
        for row in 0..rows{
            let mut previous=None;
            for col in 0..columns{
                let x=col*width/columns;
                let y=row*height/rows;
                let px=pixels[y*width+x];
                let current=[(px>>16)as u8,(px>>8)as u8,px as u8];
                if previous!=Some(current){
                    use std::fmt::Write as _;
                    write!(rendered,"\x1b[48;2;{};{};{}m",current[0],current[1],current[2]).ok()?;
                    previous=Some(current);
                }
                rendered.push(' ');
            }
            rendered.push_str("\x1b[0m\n");
        }
        return Some(rendered);
    }
    let mode=p.ram.load(0x449,MemWidth::Byte).ok()?;
    let geometry=planar::geometry(mode)?;
    let planes=p.ram.planar()?;
    let rgb=p.vga.planar_rgb();
    let (columns,rows)=(80usize,24usize);
    let width=geometry.width as usize;
    let height=geometry.height as usize;
    let start=usize::from(p.vga.start());
    let mut rendered=String::new();
    for row in 0..rows{
        let mut previous=None;
        for col in 0..columns{
            let x=col*width/columns;
            let y=row*height/rows;
            let offset=(start+y*(width/8)+x/8)&0xffff;
            let color=planes.pixel(offset,(x%8)as u32)as usize;
            let current=rgb[color];
            if previous!=Some(current){
                use std::fmt::Write as _;
                write!(rendered,"\x1b[48;2;{};{};{}m",current[0],current[1],current[2]).ok()?;
                previous=Some(current);
            }
            rendered.push(' ');
        }
        rendered.push_str("\x1b[0m\n");
    }
    Some(rendered)
}
// Match the EGA/CGA 16-colour host palette already used by the PILdos
// Python frontend. The CGA colour-select register 3D9h selects entries in
// this palette; it is not the VGA 256-entry DAC.
#[cfg(any(windows,unix,test))]
const CGA_RGB:[u32;16]=[
    0x000000,0x0000aa,0x00aa00,0x00aaaa,
    0xaa0000,0xaa00aa,0xaa5500,0xaaaaaa,
    0x555555,0x5555ff,0x55ff55,0x55ffff,
    0xff5555,0xff55ff,0xffff55,0xffffff,
];
/// CGA even/odd banks, the 3D9h background/palette/intensity latch, and
/// 320x200 four-colour / 640x200 two-colour scanout.
#[cfg(any(windows,unix,test))]
fn desktop_cga_frame(p:&Loaded,mode:u32)->Option<(usize,usize,Vec<u32>)>{
    let width=if mode==6{640}else{320};
    let height=200usize;
    let ram=p.ram.bytes();
    if ram.len()<0xbc000{return None;}
    let register=p.vga.cga_color();
    let current=if mode==6{6}else if p.vga.cga_mode()&4!=0{5}else{4};
    let palette:[u32;4]=if current==6{
        [CGA_RGB[0],CGA_RGB[usize::from(register&15)],0,0]
    }else{
        let base=if current==5{[3,4,7]}else if register&0x20==0{
            [2,4,6]
        }else{[3,5,7]};
        let high=if register&0x10!=0{8}else{0};
        [
            CGA_RGB[usize::from(register&15)],
            CGA_RGB[base[0]+high],
            CGA_RGB[base[1]+high],
            CGA_RGB[base[2]+high],
        ]
    };
    let blank=p.vga.cga_mode()&0x08==0;
    let mut pixels=vec![0u32;width*height];
    for y in 0..height{
        let row=0xb8000+(y&1)*0x2000+(y/2)*80;
        for bx in 0..80{
            let byte=ram[row+bx];
            if blank{continue;}
            if current==6{
                for bit in 0..8{
                    pixels[y*width+bx*8+bit]=palette[usize::from((byte>>(7-bit))&1)];
                }
            }else{
                for pair in 0..4{
                    pixels[y*width+bx*4+pair]=palette[usize::from((byte>>(6-2*pair))&3)];
                }
            }
        }
    }
    Some((width,height,pixels))
}

/// Standard 16x16 white arrow with a black outline (hot spot 0,0) when a DOS
/// program uses graphics mouse mode without defining a custom shape (AX=0009h).
#[cfg(any(windows,unix,test))]
const DEFAULT_GRAPHICS_MOUSE_ARROW:(i16,i16,[u16;32])=(0,0,[
    0x3fff,0x1fff,0x0fff,0x07ff,0x03ff,0x01ff,0x00ff,0x007f,
    0x003f,0x003f,0x01ff,0x10ff,0x30ff,0xf87f,0xf87f,0xfcff,
    0x0000,0x4000,0x6000,0x7000,0x7800,0x7c00,0x7e00,0x7f00,
    0x7f80,0x7c00,0x6c00,0x4600,0x0600,0x0300,0x0300,0x0000,
]);
/// Native desktop scanout of the *existing* emulated VGA framebuffer.
/// All text drawn by BIOS in a graphics mode has already reached these pixels
/// via dos_graphics_text, so the host renderer needs no duplicate font logic.
/// The output never aliases guest RAM and cannot mutate VGA/CPU state.
#[cfg(any(windows,unix,test))]
fn overlay_mouse_cursor(p:&Loaded,width:usize,height:usize,pixels:&mut [u32]){
    // A booted OS with a live hardware mouse owns its graphical pointer.
    // If the optional DOS INT 33h shim was also enabled, compositing its
    // software arrow on top of the guest VGA pixels creates a second cursor.
    // DOS-only sessions still use the host-rendered INT 33h graphics cursor.
    if p.booted&&(p.speaker.ps2_mouse_active()
        ||p.com1.as_ref().is_some_and(crate::pc::serial::Serial::mouse_active)){return;}
    let view=p.dos.mouse.view();
    if !view.visible{return;}
    let (hx,hy,rows)=p.dos.mouse.shape().unwrap_or(DEFAULT_GRAPHICS_MOUSE_ARROW);
    let mx=i32::from(view.x)*(width as i32)/(i32::from(view.max_x)+1);
    let my=i32::from(view.y)*(height as i32)/(i32::from(view.max_y)+1);
    for dy in 0..16i32{
        let py=my-i32::from(hy)+dy;
        if !(0..height as i32).contains(&py){continue;}
        let and_row=rows[dy as usize];
        let xor_row=rows[16+dy as usize];
        for dx in 0..16i32{
            let px=mx-i32::from(hx)+dx;
            if !(0..width as i32).contains(&px){continue;}
            let bit=15-dx;
            let and_bit=(and_row>>bit)&1!=0;
            let xor_bit=(xor_row>>bit)&1!=0;
            let idx=(py as usize)*width+(px as usize);
            match (and_bit,xor_bit){
                (false,false)=>pixels[idx]=0x000000,
                (false,true)=>pixels[idx]=0xffffff,
                (true,true)=>pixels[idx]^=0xffffff,
                (true,false)=>{},
            }
        }
    }
}
#[cfg(windows)]
pub(crate) fn mouse_state(p:&Loaded)->(u16,u16,bool){
    let view=p.dos.mouse.view();
    (view.max_x,view.max_y,view.visible)
}
#[cfg(any(windows,unix,test))]
pub(crate) fn desktop_graphics_stamp(p:&Loaded)->(u64,u64,u8,Option<(u16,u16,u16,u16,u64)>){
    let frame_vblank=p.speaker.pit_peek().map(|now|crate::pc::ports::retrace_frame(now,p.vga.crtc()));
    let visible_start=p.vga.visible_start(frame_vblank);
    let flags=u8::from(p.booted)
        |(u8::from(p.vga.free)<<1)
        |(u8::from(p.ram.planar().is_some())<<2)
        |(u8::from(p.ram.svga().is_some())<<3)
        |(u8::from(p.vga.font.is_some())<<4)
        |(u8::from(p.vga.graphics_vram.is_some())<<5);
    let hw_mouse=p.booted&&(p.speaker.ps2_mouse_active()
        ||p.com1.as_ref().is_some_and(crate::pc::serial::Serial::mouse_active));
    let mouse_stamp=if hw_mouse{None}else{
        let view=p.dos.mouse.view();
        if !view.visible{None}else{
            let (hx,hy,rows)=p.dos.mouse.shape().unwrap_or(DEFAULT_GRAPHICS_MOUSE_ARROW);
            let mut sh:u64=0xcbf2_9ce4_8422_2325;
            for b in hx.to_le_bytes().into_iter().chain(hy.to_le_bytes()){sh=(sh^u64::from(b)).wrapping_mul(0x100_0000_01b3);}
            for w in &rows{
                for b in w.to_le_bytes(){sh=(sh^u64::from(b)).wrapping_mul(0x100_0000_01b3);}
            }
            Some((view.x,view.y,view.max_x,view.max_y,sh))
        }
    };
    (p.ram.video_generation(),p.vga.render_hash(visible_start),flags,mouse_stamp)
}
#[cfg(any(windows,unix,test))]
pub(crate) fn desktop_vga_frame(p:&Loaded)->Option<(usize,usize,Vec<u32>)>{
    let (width,height,mut pixels)=desktop_vga_raw(p)?;
    overlay_mouse_cursor(p,width,height,&mut pixels);
    Some((width,height,pixels))
}
/// Native-format VBE linear framebuffer surface with zero CPU pixel conversion.
/// Returns `None` for planar/RGB888/RGB555 modes or when the DOS software mouse
/// cursor needs CPU overlay via `desktop_vga_frame`.
#[cfg(test)]
pub(crate) fn desktop_vbe_surface(p:&Loaded)->Option<crate::dine_surface::Surface>{
    desktop_vbe_surface_with_pool(p,false,|_,_,_,_|crate::dine_surface::RecycledSurfaceBuffer{
        pixels:Vec::new(),
        copy_dirty:crate::dine_surface::DirtyRegion::Full,
    }).map(|(surface,_)|surface)
}
/// Same as `desktop_vbe_surface`, but reuses a recycled pixel buffer from the
/// presenter mailbox and copies only the dirty row span needed to bring that
/// buffer up to date with guest VRAM.
#[cfg(any(windows,unix,test))]
#[cfg_attr(not(any(windows,all(unix,feature="x11"),test)),allow(dead_code))]
pub(crate) fn desktop_vbe_surface_with_pool(
    p:&Loaded,
    force_full:bool,
    take_buffer:impl FnOnce(
        crate::dine_surface::SurfaceKey,
        crate::dine_surface::DirtyRegion,
        usize,
        bool,
    )->crate::dine_surface::RecycledSurfaceBuffer,
)->Option<(crate::dine_surface::Surface,crate::dine_surface::SurfaceKey)>{
    use crate::dine_surface::{DirtyRegion,PixelFormat,Surface,SurfaceKey};
    use pil_pc::vga::PixelFormat as VbeFormat;
    let vbe=p.vga.vbe.active?;
    if p.dos.mouse.view().visible{return None;}
    let (bpp_bytes,format)=match vbe.format{
        VbeFormat::Indexed8=>{
            let mut palette=Box::new([[0u8;4];256]);
            for (i,slot) in palette.iter_mut().enumerate(){
                let [r,g,b]=p.vga.dac_rgb8(i);
                *slot=[b,g,r,0];
            }
            (1usize,PixelFormat::Indexed8{palette})
        }
        VbeFormat::Rgb565=>(2usize,PixelFormat::Rgb565),
        VbeFormat::Xrgb8888=>(4usize,PixelFormat::Bgrx8888),
        VbeFormat::Planar4|VbeFormat::Rgb555|VbeFormat::Rgb888=>return None,
    };
    let svga=p.ram.svga()?;
    let vram=svga.bytes();
    let width=usize::from(vbe.width);
    let height=usize::from(vbe.height);
    let vbe_stride=usize::from(vbe.bytes_per_scanline);
    let sx=usize::from(vbe.display_start_x);
    let sy=usize::from(vbe.display_start_y);
    if width==0||height==0{return None;}
    let row_bytes=width.checked_mul(bpp_bytes)?;
    let x_off=sx.checked_mul(bpp_bytes)?;
    if vbe_stride<x_off.checked_add(row_bytes)?{return None;}
    let start=sy.checked_mul(vbe_stride)?;
    let span=height.checked_mul(vbe_stride)?;
    if start.checked_add(span)?>vram.len(){return None;}
    let stride=(row_bytes+3)&!3;
    let total_bytes=height.checked_mul(stride)?;
    let key=SurfaceKey{
        width,
        height,
        stride,
        format_tag:format.tag(),
        origin_x:sx,
        origin_y:sy,
        source_stride:vbe_stride,
    };
    let raw_dirty=match svga.take_dirty_rows(sy,vbe_stride,height){
        None=>DirtyRegion::None,
        Some((0,h)) if h==height=>DirtyRegion::Full,
        Some((first,count))=>DirtyRegion::Rows{first,count},
    };
    let dirty=if force_full{DirtyRegion::Full}else{raw_dirty};
    let recycled=take_buffer(key,dirty,total_bytes,force_full);
    let mut pixels=recycled.pixels;
    let copy_dirty=if pixels.len()!=total_bytes{DirtyRegion::Full}else{recycled.copy_dirty};
    match copy_dirty{
        DirtyRegion::None=>{}
        DirtyRegion::Full=>{
            if sx==0&&vbe_stride==stride{
                pixels.clear();
                pixels.extend_from_slice(&vram[start..start+total_bytes]);
            }else{
                pixels.resize(total_bytes,0);
                for y in 0..height{
                    let src_off=start+y*vbe_stride+x_off;
                    let dst_off=y*stride;
                    pixels[dst_off..dst_off+row_bytes].copy_from_slice(&vram[src_off..src_off+row_bytes]);
                    if stride>row_bytes{
                        pixels[dst_off+row_bytes..dst_off+stride].fill(0);
                    }
                }
            }
        }
        DirtyRegion::Rows{first,count}=>{
            if first<height&&count>0{
                let rows=count.min(height-first);
                if sx==0&&vbe_stride==stride{
                    let byte_off=first*stride;
                    let byte_len=rows*stride;
                    pixels[byte_off..byte_off+byte_len]
                        .copy_from_slice(&vram[start+byte_off..start+byte_off+byte_len]);
                }else{
                    for y in first..first+rows{
                        let src_off=start+y*vbe_stride+x_off;
                        let dst_off=y*stride;
                        pixels[dst_off..dst_off+row_bytes]
                            .copy_from_slice(&vram[src_off..src_off+row_bytes]);
                    }
                }
            }
        }
    }
    let overlay=svga.video_overlay().and_then(|spec|{
        let format=crate::dine_surface::VideoFormat::from_tag(spec.format)?;
        let len=pil_cpu::svga_vram::overlay_byte_len(spec.format,usize::from(spec.src_w),usize::from(spec.src_h))?;
        let end=spec.src_offset.checked_add(len)?;
        let data=vram.get(spec.src_offset..end)?.to_vec();
        Some(crate::dine_surface::VideoOverlay{
            format,
            src_w:usize::from(spec.src_w),
            src_h:usize::from(spec.src_h),
            dst_x:usize::from(spec.dst_x),
            dst_y:usize::from(spec.dst_y),
            dst_w:usize::from(spec.dst_w),
            dst_h:usize::from(spec.dst_h),
            data,
            generation:spec.generation,
        })
    });
    Some((Surface{width,height,stride,format,pixels,dirty,overlay},key))
}
#[cfg(test)]
mod desktop_vbe_surface_tests {
    use super::*;
    use crate::dine_surface::DirtyRegion;
    use pil_pc::vga::{PixelFormat as VbeFormat,VbeMode};

    fn setup_vbe(format:VbeFormat,bpp:u8,width:u16,height:u16,pitch:u16,sx:u16,sy:u16)->Loaded{
        let mut p=load(&[0xf4],"vbe-surface.com").unwrap();
        p.ram.set_svga(Some(pil_cpu::svga_vram::SvgaVram::new()));
        p.vga.vbe.active=Some(VbeMode{
            mode:0x101,width,height,bpp,bytes_per_scanline:pitch,
            format,linear:true,no_clear:false,display_start_x:sx,display_start_y:sy,
        });
        p
    }

    #[test]
    fn desktop_vbe_surface_matches_desktop_vga_frame_for_all_native_formats(){
        // Indexed8 with odd width (4-byte stride padding) and non-zero origin.
        let mut p=setup_vbe(VbeFormat::Indexed8,8,5,3,16,2,1);
        for y in 0..4usize{
            for x in 0..16usize{
                p.ram.svga_mut().unwrap().write_at(y*16+x,((y*13+x*7)&255) as u8);
            }
        }
        let expected=desktop_vga_frame(&p).unwrap().2;
        let _=p.ram.svga().unwrap().take_dirty_range();
        p.ram.svga_mut().unwrap().write_at(2*16+3,0x2a);
        let surface=desktop_vbe_surface(&p).unwrap();
        assert_eq!(surface.stride,8);
        assert_eq!(surface.dirty,DirtyRegion::Rows{first:1,count:1});
        assert_eq!(surface.to_rgb32(),desktop_vga_frame(&p).unwrap().2);
        assert_ne!(surface.to_rgb32(),expected);

        // Rgb565 with odd width (4-byte stride padding) and non-zero origin.
        let mut p=setup_vbe(VbeFormat::Rgb565,16,3,2,16,1,2);
        for y in 0..4usize{
            for x in 0..8usize{
                let v=((y as u16)<<11)|((x as u16)<<6)|((x+y) as u16);
                p.ram.svga_mut().unwrap().write_slice_mut(y*16+x*2,2).unwrap().copy_from_slice(&v.to_le_bytes());
            }
        }
        let surface=desktop_vbe_surface(&p).unwrap();
        assert_eq!(surface.stride,8);
        assert_eq!(surface.to_rgb32(),desktop_vga_frame(&p).unwrap().2);

        // Xrgb8888 with fast direct memcpy path (sx=0, pitch==width*4).
        let mut p=setup_vbe(VbeFormat::Xrgb8888,32,4,2,16,0,0);
        for y in 0..2usize{
            for x in 0..4usize{
                let px=0xff00_0000u32|((x as u32)*0x33)<<16|((y as u32)*0x55)<<8|((x+y) as u32)*0x11;
                p.ram.svga_mut().unwrap().write_slice_mut(y*16+x*4,4).unwrap().copy_from_slice(&px.to_le_bytes());
            }
        }
        let surface=desktop_vbe_surface(&p).unwrap();
        assert_eq!(surface.dirty,DirtyRegion::Full);
        assert_eq!(surface.to_rgb32(),desktop_vga_frame(&p).unwrap().2);
        let next=desktop_vbe_surface(&p).unwrap();
        assert_eq!(next.dirty,DirtyRegion::None);

        // Visible DOS software mouse cursor keeps desktop_vga_frame fallback.
        let mut session=session::Session::new(p);
        assert!(session.command(1,"mouse on").unwrap().0.contains("DOS mouse enabled"));
        let p=session.machine_mut().unwrap();
        p.ram.write_bytes(p.image.segments[1].base+0x100,&[0xb8,0x00,0x00,0xcd,0x33,0xb8,0x01,0x00,0xcd,0x33,0xeb,0xfe]).unwrap();
        p.cpu.eip=0x100;
        session.run(5).unwrap();
        assert!(desktop_vbe_surface(session.machine().unwrap()).is_none());
        assert!(desktop_vga_frame(session.machine().unwrap()).is_some());
    }

    #[test]
    fn desktop_vbe_surface_attaches_and_composites_yuv_overlay(){
        let mut p=setup_vbe(VbeFormat::Xrgb8888,32,8,8,32,0,0);
        let svga=p.ram.svga_mut().unwrap();
        let off=1024usize;
        // Solid white 2x2 I420 frame at off.
        svga.write_slice_mut(off,6).unwrap().copy_from_slice(&[235,235,235,235,128,128]);
        assert!(svga.set_video_overlay(pil_cpu::svga_vram::VideoOverlaySpec{
            format:pil_cpu::svga_vram::OVERLAY_I420,
            src_w:2,src_h:2,src_offset:off,
            dst_x:2,dst_y:2,dst_w:4,dst_h:4,generation:0,
        }));
        let surface=desktop_vbe_surface(&p).unwrap();
        assert!(surface.overlay.is_some());
        let rgb=surface.to_rgb32();
        assert_eq!(rgb[0],0);
        assert_eq!(rgb[2*8+2],0x00ff_ffff);
        assert_eq!(rgb[5*8+5],0x00ff_ffff);
        assert_eq!(rgb[6*8+6],0);
    }

    #[test]
    fn desktop_vbe_surface_with_pool_reuses_buffer_and_copies_only_dirty_rows(){
        use crate::dine_surface::{FrameMailbox,MailboxFrame};
        let mut p=setup_vbe(VbeFormat::Xrgb8888,32,4,6,16,0,0);
        for y in 0..6usize{
            for x in 0..4usize{
                let px=0xff00_0000u32|((y as u32+1)*0x20)<<16|((x as u32+1)*0x30)<<8|0x11;
                p.ram.svga_mut().unwrap().write_slice_mut(y*16+x*4,4).unwrap().copy_from_slice(&px.to_le_bytes());
            }
        }
        let mb=FrameMailbox::new();
        let (s1,k1)=desktop_vbe_surface_with_pool(&p,true,|k,d,len,ff|mb.take_surface_buffer(k,d,len,ff)).unwrap();
        let orig_ptr=s1.pixels.as_ptr();
        mb.submit(MailboxFrame::Surface{surface:s1,key:Some(k1),seq:0});
        // Presenter takes frame 1 and recycles it once frame 2 arrives, or recycles directly.
        let taken1=mb.take_pending().unwrap();
        mb.recycle_frame(taken1);

        // Mutate only row 3 in VRAM; recycled snapshot should reuse orig_ptr and match full frame.
        let new_px:u32=0x00aa_bbcc;
        p.ram.svga_mut().unwrap().write_slice_mut(3*16+8,4).unwrap().copy_from_slice(&new_px.to_le_bytes());
        let (s2,k2)=desktop_vbe_surface_with_pool(&p,false,|k,d,len,ff|mb.take_surface_buffer(k,d,len,ff)).unwrap();
        assert_eq!(k1,k2);
        assert_eq!(s2.pixels.as_ptr(),orig_ptr);
        assert_eq!(s2.dirty,DirtyRegion::Rows{first:3,count:1});
        assert_eq!(s2.to_rgb32(),desktop_vga_frame(&p).unwrap().2);
    }
}
#[cfg(any(windows,unix,test))]
fn desktop_vbe_frame(p:&Loaded,vbe:pil_pc::vga::VbeMode)->Option<(usize,usize,Vec<u32>)>{
    use pil_pc::vga::PixelFormat;
    let width=usize::from(vbe.width);
    let height=usize::from(vbe.height);
    let stride=usize::from(vbe.bytes_per_scanline);
    let sx=usize::from(vbe.display_start_x);
    let sy=usize::from(vbe.display_start_y);
    let color=|rgb:[u8;3]|u32::from(rgb[0])<<16|u32::from(rgb[1])<<8|u32::from(rgb[2]);
    if vbe.format==PixelFormat::Planar4{
        let planes=p.ram.planar()?;
        let colors=p.vga.planar_rgb().map(color);
        let mut pixels=vec![0u32;width*height];
        for y in 0..height{
            let row_off=(sy+y)*stride;
            for x in 0..width{
                let bit_x=sx+x;
                let offset=row_off+bit_x/8;
                if offset>=planes.plane_size(){return None;}
                let shift=7-(bit_x%8);
                let index=(planes.peek(0,offset)>>shift&1)
                    |((planes.peek(1,offset)>>shift&1)<<1)
                    |((planes.peek(2,offset)>>shift&1)<<2)
                    |((planes.peek(3,offset)>>shift&1)<<3);
                pixels[y*width+x]=colors[usize::from(index)];
            }
        }
        return Some((width,height,pixels));
    }
    let vram=p.ram.svga()?.bytes();
    let mut pixels=vec![0u32;width*height];
    match vbe.format{
        PixelFormat::Indexed8=>{
            let mut colors=[0u32;256];
            for(i,slot)in colors.iter_mut().enumerate(){*slot=color(p.vga.dac_rgb8(i));}
            for(y,dst)in pixels.chunks_exact_mut(width).enumerate(){
                let row=vram.get((sy+y)*stride+sx..(sy+y)*stride+sx+width)?;
                for(out,&idx)in dst.iter_mut().zip(row){*out=colors[usize::from(idx)];}
            }
        }
        PixelFormat::Rgb555|PixelFormat::Rgb565=>{
            let is_565=vbe.format==PixelFormat::Rgb565;
            for(y,dst)in pixels.chunks_exact_mut(width).enumerate(){
                let off=(sy+y)*stride+sx*2;
                let row=vram.get(off..off+width*2)?;
                for(out,pair)in dst.iter_mut().zip(row.chunks_exact(2)){
                    let val=u16::from_le_bytes([pair[0],pair[1]]);
                    let(r,g,b)=if is_565{
                        let r5=((val>>11)&0x1f)as u32;
                        let g6=((val>>5)&0x3f)as u32;
                        let b5=(val&0x1f)as u32;
                        ((r5<<3)|(r5>>2),(g6<<2)|(g6>>4),(b5<<3)|(b5>>2))
                    }else{
                        let r5=((val>>10)&0x1f)as u32;
                        let g5=((val>>5)&0x1f)as u32;
                        let b5=(val&0x1f)as u32;
                        ((r5<<3)|(r5>>2),(g5<<3)|(g5>>2),(b5<<3)|(b5>>2))
                    };
                    *out=(r<<16)|(g<<8)|b;
                }
            }
        }
        PixelFormat::Rgb888=>{
            for(y,dst)in pixels.chunks_exact_mut(width).enumerate(){
                let off=(sy+y)*stride+sx*3;
                let row=vram.get(off..off+width*3)?;
                for(out,bgr)in dst.iter_mut().zip(row.chunks_exact(3)){
                    *out=u32::from(bgr[2])<<16|u32::from(bgr[1])<<8|u32::from(bgr[0]);
                }
            }
        }
        PixelFormat::Xrgb8888=>{
            for(y,dst)in pixels.chunks_exact_mut(width).enumerate(){
                let off=(sy+y)*stride+sx*4;
                let row=vram.get(off..off+width*4)?;
                for(out,bgra)in dst.iter_mut().zip(row.chunks_exact(4)){
                    *out=u32::from(bgra[2])<<16|u32::from(bgra[1])<<8|u32::from(bgra[0]);
                }
            }
        }
        PixelFormat::Planar4=>unreachable!(),
    }
    Some((width,height,pixels))
}
#[cfg(any(windows,unix,test))]
pub(crate) fn desktop_vga_raw(p:&Loaded)->Option<(usize,usize,Vec<u32>)>{
    if let Some(vbe)=p.vga.vbe.active{return desktop_vbe_frame(p,vbe);}
    if p.booted{
        let double_x=crate::pc::vga_regs::unchained_256_double_x(&p.vga);
        if let Some((width,height,stride))=crate::pc::vga_regs::unchained_256_geometry(&p.vga){
            let planes=p.ram.planar().or(p.vga.font.as_ref()).or(p.vga.graphics_vram.as_ref())?;
            let frame_vblank=p.speaker.pit_peek().map(|now|crate::pc::ports::retrace_frame(now,p.vga.crtc()));
            let start=usize::from(p.vga.visible_start(frame_vblank));
            let colors:[u32;256]=std::array::from_fn(|i|{
                let [r,g,b]=p.vga.dac_rgb8(i);
                u32::from(r)<<16|u32::from(g)<<8|u32::from(b)
            });
            let out_width=if double_x{width*2}else{width};
            let mut pixels=Vec::with_capacity(out_width*height);
            for y in 0..height{
                let row=start+y*stride;
                for x in 0..width{
                    let index=planes.peek(x&3,(row+(x>>2))&0xffff);
                    let px=colors[usize::from(index)];
                    pixels.push(px);
                    if double_x{pixels.push(px);}
                }
            }
            return Some((out_width,height,pixels));
        }
    }
    let mode=u32::from(console::shown_mode(p).ok()?.mode);
    if matches!(mode,0..=3|7){return desktop_text_frame(p);}
    if matches!(mode,4|5|6){return desktop_cga_frame(p,mode);}
    let color=|rgb:[u8;3]|u32::from(rgb[0])<<16|u32::from(rgb[1])<<8|u32::from(rgb[2]);
    if mode==0x13 {
        let (width,height)=(320usize,200usize);
        let mut colors=[0u32;256];
        for (i,slot) in colors.iter_mut().enumerate(){
            *slot=color(p.vga.dac_rgb8(i));
        }
        let start=usize::from(p.vga.start());
        let bytes=p.ram.bytes();
        let planes=p.ram.planar();
        if planes.is_none()&&bytes.len()<0xa0000+width*height{return None;}
        let mut pixels=Vec::with_capacity(width*height);
        let use_planes=planes.is_some_and(|pl|(0..4).any(|n|pl.plane(n).iter().any(|&b|b!=0)));
        for i in 0..width*height {
            let linear=if bytes.len()>0xa0000+i{bytes[0xa0000+i]}else{0};
            let index=if use_planes{
                let p=planes.unwrap().peek(i&3,(start+(i>>2))&0xffff);
                if p!=0 { p } else { linear }
            }else{
                linear
            };
            pixels.push(colors[usize::from(index)]);
        }
        return Some((width,height,pixels));
    }
    let geometry=planar::geometry(mode)?;
    let planes=p.ram.planar()?;
    let width=geometry.width as usize;
    let height=geometry.height as usize;
    let colors=p.vga.planar_rgb().map(color);
    let mut pixels=vec![0u32;width*height];
    let start=usize::from(p.vga.start());
    for y in 0..height {
        for bx in 0..width/8 {
            let offset=(start+y*(width/8)+bx)&0xffff;
            let bytes=[
                planes.peek(0,offset),planes.peek(1,offset),
                planes.peek(2,offset),planes.peek(3,offset),
            ];
            let base=y*width+bx*8;
            for bit in 0..8 {
                let shift=7-bit;
                let index=(bytes[0]>>shift&1)|((bytes[1]>>shift&1)<<1)|
                    ((bytes[2]>>shift&1)<<2)|((bytes[3]>>shift&1)<<3);
                pixels[base+bit]=colors[usize::from(index)];
            }
        }
    }
    Some((width,height,pixels))
}

#[cfg(any(windows,unix,test))]
fn desktop_text_frame(p:&Loaded)->Option<(usize,usize,Vec<u32>)>{
    let display=console::shown_mode(p).ok()?;
    if !matches!(display.mode,0..=3|7){return None;}
    let columns=display.columns.clamp(1,80) as usize;
    let rows=usize::from(p.ram.load(0x484,MemWidth::Byte).ok()? as u8).saturating_add(1).clamp(1,60);
    let page_start=usize::from(p.ram.load(0x44e,MemWidth::Word).ok()? as u16)*2;
    let base:usize=if p.ram.load(0x463,MemWidth::Word).ok()? as u16==0x3b4{0xb0000}else{0xb8000};
    let start=base.checked_add(page_start)?;
    let len=columns.checked_mul(rows)?.checked_mul(2)?;
    let cells=p.ram.bytes().get(start..start.checked_add(len)?)?;
    let rom=vga_text::font().unwrap_or_else(|_|vec![0;256*vga_text::CELL_HEIGHT]);
    let font=host_console::visible_text_font(p,&rom);
    let page=p.ram.load(0x462,MemWidth::Byte).ok()? as u8;
    let cursor_word=p.ram.load(0x450+u32::from(page)*2,MemWidth::Word).ok()? as u16;
    let shape=p.ram.load(0x460,MemWidth::Word).ok()? as u16;
    let cursor=vga_text::cursor_lines((shape>>8) as u8,shape as u8)
        .filter(|_|((cursor_word>>8) as usize)<rows&&((cursor_word&255)as usize)<columns)
        .map(|(top,bottom)|((cursor_word>>8)as u32,(cursor_word&255)as u32,top,bottom));
    Some(vga_text::text_pixels(cells,columns as u32,&font,cursor))
}

#[cfg(test)]
mod desktop_scanout_tests{
    use super::*;
    #[test]
    fn mode12_frame_preserves_graphics_pixels_and_existing_vga_palette(){
        let mut p=load(&[0xcd,0x20],"PIX.COM").unwrap();
        assert_eq!(desktop_vga_frame(&p).map(|(w,h,_)|(w,h)),Some((720,400)));
        planar::set_mode(&mut p,0x12,false).unwrap();
        p.ram.planar_mut().unwrap().set_pixel(0,0,1);
        let (width,height,pixels)=desktop_vga_frame(&p).unwrap();
        assert_eq!((width,height,pixels.len()),(640,480,640*480));
        let rgb=p.vga.planar_rgb()[1];
        let expected=(u32::from(rgb[0])<<16)|(u32::from(rgb[1])<<8)|u32::from(rgb[2]);
        assert_eq!(pixels[0],expected);
        assert_ne!(pixels[0],pixels[1]);
    }
    #[test]
    fn desktop_scanout_round_trips_all_graphics_modes_through_text(){
        let mut p=load(&[0xcd,0x20],"MODE-CYCLE.COM").unwrap();
        for (mode,expected) in [
            (4,(320,200)),(5,(320,200)),(6,(640,200)),
            (0x0d,(320,200)),(0x0e,(640,200)),(0x10,(640,350)),
            (0x12,(640,480)),(0x13,(320,200)),
        ]{
            p.cpu.regs[0]=mode;
            console::display(&mut p,0).unwrap();
            let frame=desktop_vga_frame(&p).unwrap_or_else(||panic!("mode {mode:02X}h has no graphics frame"));
            assert_eq!((frame.0,frame.1),expected,"graphics mode {mode:02X}h");
            for text_mode in [2,3]{
                p.cpu.regs[0]=text_mode;
                console::display(&mut p,0).unwrap();
                p.ram.store(0xb8000,MemWidth::Word,0x0f54).unwrap();
                let text=desktop_vga_frame(&p).unwrap_or_else(||panic!("text display missing after mode {mode:02X}h"));
                assert_eq!((text.0,text.1),(720,400),"text mode {text_mode:02X}h after graphics mode {mode:02X}h");
                assert!(text.2.iter().any(|pixel|*pixel==0xffffff),"text glyph missing after mode {mode:02X}h");
                p.cpu.regs[0]=mode;
                console::display(&mut p,0).unwrap();
                let frame=desktop_vga_frame(&p).unwrap_or_else(||panic!("graphics frame missing after returning to mode {mode:02X}h"));
                assert_eq!((frame.0,frame.1),expected,"graphics mode {mode:02X}h after text mode {text_mode:02X}h");
            }
        }
    }
    #[test]
    fn cga_banks_palette_intensity_monochrome_and_display_blank(){
        let mut p=load(&[0xcd,0x20],"CGA.COM").unwrap();
        p.ram.store(0x449,MemWidth::Byte,4).unwrap();
        // A new CGA test must select the low-intensity palette explicitly;
        // the emulated adapter defaults to colour-select 30h (bright palette).
        p.vga.set_cga_color(0x00);
        p.ram.store(0xb8000,MemWidth::Byte,0x1b).unwrap();
        p.ram.store(0xba000,MemWidth::Byte,0xe4).unwrap();
        let (width,height,pixels)=desktop_vga_frame(&p).unwrap();
        assert_eq!((width,height,pixels.len()),(320,200,64000));
        assert_eq!(&pixels[..4],&[CGA_RGB[0],CGA_RGB[2],CGA_RGB[4],CGA_RGB[6]]);
        assert_eq!(&pixels[320..324],&[CGA_RGB[6],CGA_RGB[4],CGA_RGB[2],CGA_RGB[0]]);
        p.vga.set_cga_color(0x30);
        assert_eq!(&desktop_vga_frame(&p).unwrap().2[..4],
            &[CGA_RGB[0],CGA_RGB[11],CGA_RGB[13],CGA_RGB[15]]);
        p.ram.store(0x449,MemWidth::Byte,6).unwrap();
        p.vga.set_cga_color(0x0e);
        p.ram.store(0xb8000,MemWidth::Byte,0x80).unwrap();
        let (width,_,pixels)=desktop_vga_frame(&p).unwrap();
        assert_eq!(width,640);
        assert_eq!(&pixels[..2],&[CGA_RGB[14],CGA_RGB[0]]);
        p.vga.bios_cga_mode(4);
        p.vga.io(0x3d8,false,0x22).unwrap(); // clear video-enable only
        assert!(desktop_vga_frame(&p).unwrap().2.iter().all(|c|*c==0));
    }
    #[test]
    fn cga_mode5_ignores_palette_selection_for_cyan_red_and_white(){
        let mut p=load(&[0xcd,0x20],"CGA.COM").unwrap();
        p.ram.store(0x449,MemWidth::Byte,5).unwrap();
        p.vga.bios_cga_mode(5);
        p.vga.set_cga_color(0x20);
        p.ram.store(0xb8000,MemWidth::Byte,0x1b).unwrap();
        let pixels=desktop_vga_frame(&p).unwrap().2;
        assert_eq!(&pixels[..4],&[CGA_RGB[0],CGA_RGB[3],CGA_RGB[4],CGA_RGB[7]]);
    }
    #[test]
    fn mode13_frame_uses_dac_and_linear_vram(){
        let mut p=load(&[0xcd,0x20],"PIX.COM").unwrap();
        p.ram.store(0x449,MemWidth::Byte,0x13).unwrap();
        p.ram.store(0xa0000,MemWidth::Byte,1).unwrap();
        let (width,height,pixels)=desktop_vga_frame(&p).unwrap();
        assert_eq!((width,height,pixels.len()),(320,200,320*200));
        let rgb=p.vga.dac(1);
        let expected=(u32::from(rgb[0])*255/63)<<16|
            (u32::from(rgb[1])*255/63)<<8|(u32::from(rgb[2])*255/63);
        assert_eq!(pixels[0],expected);
    }
    #[test]
    fn mode13_linear_frame_survives_kept_planar_and_text_mode_round_trip(){
        let mut p=load(&[0xcd,0x20],"MODE13-ROUNDTRIP.COM").unwrap();
        p.booted=true;
        p.cpu.regs[0]=0x13;console::display(&mut p,0).unwrap();
        p.ram.store(0xa0000,MemWidth::Byte,1).unwrap();
        let before=desktop_vga_frame(&p).unwrap().2[0];
        assert_ne!(before,0);
        for mode in [0x8e,0x83,0x93]{
            p.cpu.regs[0]=mode;console::display(&mut p,0).unwrap();
        }
        // FractInt's VGA driver selects 256-colour mode through the VGA
        // registers after the BIOS returns to mode 13h.
        p.vga.attr[16]|=0x40;
        pil_pc::vga_regs::controller_io(&mut p,0x3ce,false,5,false).unwrap();
        pil_pc::vga_regs::controller_io(&mut p,0x3cf,false,0x45,false).unwrap();
        assert_eq!(p.ram.planar().unwrap().peek(0,0),1);
    }
    #[test]
    fn booted_vga16_hardware_mouse_does_not_double_dos_software_pointer(){
        // Recreate the Windows 95 setup screen's 640x480x16 mode. In a
        // booted session the guest PS/2 driver draws its own cursor into
        // VGA memory, whereas DOS-only sessions composite an INT 33h arrow.
        let mut p=load(&[0xcd,0x20],"WIN95-VGA16.COM").unwrap();
        p.cpu.regs[0]=0x12;console::display(&mut p,0).unwrap();
        p.dos.mouse.enable(0);
        p.cpu.regs[0]=0x0000;mouse::service(&mut p).unwrap();
        p.cpu.regs[0]=0x0001;mouse::service(&mut p).unwrap();
        assert!(p.dos.mouse.view().visible);
        let raw=desktop_vga_raw(&p).unwrap();
        let software=desktop_vga_frame(&p).unwrap();
        assert_eq!((software.0,software.1),(640,480));
        assert_ne!(software.2,raw.2,"the DOS-only cursor must remain visible");
        // Program a PS/2 mouse through real 8042 controller commands.
        p.booted=true;
        p.cpu.regs[0]=0xd4;
        crate::pc::ports::transfer(&mut p,0xee,0x64,1).unwrap();
        p.cpu.regs[0]=0xf4;
        crate::pc::ports::transfer(&mut p,0xee,0x60,1).unwrap();
        assert!(p.speaker.ps2_mouse_active());
        assert_eq!(desktop_vga_frame(&p).unwrap().2,raw.2,
            "a hardware-owned Win95 cursor must not get a second DOS overlay");
    }

    #[test]
    fn mode13_visible_mouse_draws_default_arrow_without_custom_shape(){
        let mut p=load(&[0xcd,0x20],"PTR.COM").unwrap();
        p.ram.store(0x449,MemWidth::Byte,0x13).unwrap();
        let rgb=p.vga.dac(1);
        let bg=(u32::from(rgb[0])*255/63)<<16|
            (u32::from(rgb[1])*255/63)<<8|(u32::from(rgb[2])*255/63);
        assert_ne!(bg,0x000000);
        assert_ne!(bg,0xffffff);
        for y in 10..26u32{
            for x in 19..36u32{
                p.ram.store(0xa0000+y*320+x,MemWidth::Byte,1).unwrap();
            }
        }
        p.dos.mouse.enable(0);
        p.cpu.regs[0]=0x0000;
        mouse::service(&mut p).unwrap();
        p.cpu.regs[0]=0x0001;
        mouse::service(&mut p).unwrap();
        p.cpu.regs[0]=0x0004;
        p.cpu.regs[1]=40;
        p.cpu.regs[2]=10;
        mouse::service(&mut p).unwrap();
        assert!(p.dos.mouse.shape().is_none());
        assert!(p.dos.mouse.view().visible);
        let (_,_,pixels)=desktop_vga_frame(&p).unwrap();
        assert_eq!(pixels[10*320+20],0x000000);
        assert_eq!(pixels[11*320+21],0xffffff);
        assert_eq!(pixels[10*320+19],bg);
        p.cpu.regs[0]=0x0002;
        mouse::service(&mut p).unwrap();
        let (_,_,hidden_pixels)=desktop_vga_frame(&p).unwrap();
        assert_eq!(hidden_pixels[10*320+20],bg);
        assert_eq!(hidden_pixels[11*320+21],bg);
    }
}

/// An optional executor for decoded PIL instructions. A miss falls back to the
/// interpreter; DOS services and instruction retirement stay in the shared loop.
pub(crate) trait InstructionBackend {
    /// An ahead-of-time application can supply instruction metadata directly.
    /// Returning None keeps runtime-generated/modified code on the normal path.
    fn decode(&mut self,_image:&Image,_ram:&Ram,_ip:u32)->Option<Result<std::rc::Rc<super::guest::Decoded>,super::guest::GuestError>>{None}
    /// Conservative eligibility hints: false skips native dispatch without
    /// forcing pending interpreter flags. True still requires normal guards.
    fn may_block(&mut self,_image:&Image,_ram:&Ram,_ip:u32)->bool{true}
    fn may_execute(&mut self,_image:&Image,_ram:&Ram,_ip:u32)->bool{true}
    fn block_stats(&self)->(u64,u64){(0,0)}
    /// Number of generated single-instruction dispatches outside native blocks.
    fn single_stats(&self)->u64{0}
    fn reference_retired(&mut self){}
    fn reference_instruction(&mut self,_image:&Image,_ram:&Ram,_ip:u32,_decoded:&super::guest::Decoded){}
    fn reference_stats(&self)->Option<u64>{None}
    fn fallback_mode(&self)->Option<crate::precompiled::Mode>{None}
    fn fallback_blocks(&self)->bool{false}
    fn diagnostics(&self)->String{String::new()}
    fn block(&mut self,_image:&Image,_cpu:&mut Cpu,_ram:&mut Ram,_machine:&mut super::address::SegmentState,_budget:usize,_chain:bool)->Option<(usize,Result<(),super::flow::ExecError>)>{None}
    fn execute(&mut self,image:&Image,decoded:&std::rc::Rc<super::guest::Decoded>,cpu:&mut Cpu,ram:&mut Ram,machine:&mut super::address::SegmentState)->Option<Result<(),super::flow::ExecError>>;
}
/// Run one decoded PIL instruction through its precompiled native form
/// (src/precompiled). None: no form, or `PIL_PRECOMPILED=off`; the caller
/// interprets. In verify mode the interpreter also runs on a copy of the
/// state and any difference stops the session.
fn precompiled_step(m:crate::precompiled::Mode,decoded:&super::guest::Decoded,p:&mut Loaded,machine:&mut super::address::SegmentState,lazy:&mut super::LazyFlags)->Option<Result<(),super::flow::ExecError>>{
    use crate::precompiled::Mode;
    if m==Mode::Off||machine.ac_active(p.cpu.eflags){return None;}
    let native=decoded.native()?;
    let Operation::Pil{program,dst,src,flow,address}=&decoded.operation else{return None};
    lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
    let before=(m==Mode::Verify).then(||(p.cpu.clone(),p.ram.clone(),*machine));
    let _span=crate::profile::span("precompiled_execute");
    let old_ip=p.cpu.eip;
    let cpu=&mut p.cpu;
    let result=(native.form)(&mut cpu.regs,&mut cpu.eflags,&mut cpu.undefined_flags,&mut cpu.eip,(dst.register,dst.low),(src.register,src.low),*flow,&mut p.ram,*address,machine,&native.consts);
    if result.is_ok()&&(!program.partial||cpu.eip!=old_ip){p.blocks.single_instructions+=1;}
    if let Some((mut cpu,mut ram,mut reference))=before{
        let mut none=super::LazyFlags::None;
        let expected=super::execute_machine_lazy(program,&mut cpu,*dst,*src,*flow,&mut ram,*address,&mut reference,&mut none).map(|_|());
        none.flush(&mut cpu.eflags,&mut cpu.undefined_flags);
        if expected!=result||cpu!=p.cpu||reference!=*machine||ram!=p.ram{
            panic!("precompiled form of {} disagrees with the interpreter at {:04x}:{:08x}: native {:?} {:?}, interpreter {:?} {:?}; machine equal {}, RAM equal {}",
                decoded.label,p.selectors[1],cpu.eip,result,p.cpu,expected,cpu,reference==*machine,ram==p.ram);
        }
    }
    Some(result)
}
#[inline]
fn note_step_transition(p:&mut Loaded,before:(u16,u32,u16,bool,bool)){
    let vm=p.cpu.eflags&0x20000!=0;
    if p.image.msw==before.2&&p.image.real_mode==before.3&&p.selectors[1]==before.0&&vm==before.4{return;}
    let kind=if vm!=before.4{if vm{"vm86_enter"}else{"vm86_leave"}}
        else if p.image.msw!=before.2||p.image.real_mode!=before.3{"mode_change"}else{"far_cs"};
    let t=history::Transition{
        seq:0,instructions:p.blocks.instructions,kind,vector:None,
        from_cs:before.0,from_eip:before.1,from_msw:before.2,from_real_mode:before.3,
        to_cs:p.selectors[1],to_eip:p.cpu.eip,to_msw:p.image.msw,to_real_mode:p.image.real_mode,
        ss:p.selectors[2],sp:p.cpu.regs[4],eflags:p.cpu.eflags,
    };
    if kind!="far_cs"{p.transitions.record_event(t);}else{p.transitions.record_cs(t);}
}
pub(crate) fn run_with_backend(p:Loaded,budget:usize,output:&mut impl crate::host_io::Output,backend:Option<&mut dyn InstructionBackend>)->Result<Probe,String>{
    run_with_backend_inner(p,budget,output,backend,true)
}
/// Interactive session slice: keeps event counters (such as keyboard-poll
/// counts for `idle_hint`, exceptions and IRQs) while skipping the
/// per-instruction mnemonic mix.
pub(crate) fn run_with_backend_session(p:Loaded,budget:usize,output:&mut impl crate::host_io::Output,backend:Option<&mut dyn InstructionBackend>)->Result<Probe,String>{
    run_with_backend_inner(p,budget,output,backend,false)
}
fn run_with_backend_inner(mut p:Loaded,budget:usize,output:&mut impl crate::host_io::Output,mut backend:Option<&mut dyn InstructionBackend>,collect_mnemonic_mix:bool)->Result<Probe,String>{
    if !(1..=if p.rom_mode{MAX_ROM_STEPS}else{MAX_STEPS}).contains(&budget){return Err(if p.rom_mode{"ROM step budget must be 1..1000000000"}else{"DOS step budget must be 1..1000000"}.into());}
    let _profile_run=crate::profile::span("dos_run");
    p.blocks.set_collect_mnemonics(collect_mnemonic_mix);
    // Between runs RAM is in host view (see Ram::host_access); the CPU's
    // paging comes back here.
    p.ram.set_paging(p.image.segment_state().ram_paging());
    if let Some(nic)=&p.nic{nic.sync_mmio(&mut p.ram);}
    let (mut ps2_irq12,mut com1_irq4)=(0,0);
    let(mut completed,mut pil_steps,mut dos_calls)=(0,0,0);let mut execution_steps=0;let mut next_timer_check=0usize;let mut instructions=BTreeMap::new();let mut native_block_count=0usize;
    let mut exceptions=Vec::new();let mut exception_count=0;
    let mut lazy=super::LazyFlags::None;

    let mode=backend.as_ref().and_then(|b|b.fallback_mode()).unwrap_or_else(||p.blocks.mode.unwrap_or_else(crate::precompiled::mode));
    // Native blocks would hide intermediate control flow from the trace.
    // The ordinary one-instruction interpreter still handles any DOS guest.
    let history_enabled=p.history.enabled();
    let watched=p.ram.text_watch_enabled()||p.ram.planar_trace_enabled();
    let blocks_enabled=matches!(mode,crate::precompiled::Mode::On|crate::precompiled::Mode::Required)&&!history_enabled&&!watched;
    let stop=loop{
        crate::profile::site(p.selectors[1],p.cpu.eip);
        if execution_steps==budget{break Stop::Budget;}
        if watched{p.ram.text_watch_site(p.selectors[1],p.cpu.eip);p.ram.planar_trace_context(p.selectors[2],p.cpu.regs);}
        if history_enabled{
            // Report architectural flags, not the previous lazy-flags backing value.
            lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
            let entry=history::Dispatch::capture(&p);
            p.history.record(entry);
        }
        if !p.rom_mode {
        // A callback returns by RETF to the private BIOS continuation.
        // Its scratch registers/flags are discarded; guest memory writes remain.
        // A booted OS has none of Dine's DOS: its return points are
        // ordinary memory there (Linux runs its kernel at physical 0).
        if !p.booted{
        match mouse::returned(&mut p){
            Ok(true)=>{lazy=super::LazyFlags::None;execution_steps+=1;
                *instructions.entry("DOS mouse callback RETF".into()).or_insert(0)+=1;continue;},
            Ok(false)=>{},
            Err(message)=>break Stop::Service(message),
        }
        // A far call to the XMS driver reaches its private HLT.
        match xms::trapped(&mut p){
            Ok(Some(ah))=>{execution_steps+=1;completed+=1;dos_calls+=1;
                *instructions.entry(format!("XMS driver AH{ah:02x}")).or_insert(0)+=1;continue;},
            Ok(None)=>{},
            Err(message)=>break Stop::Service(message),
        }
        if !p.dos.breaks.is_empty(){lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);}
        match brk::returned(&mut p){
            Ok(None)=>{},
            Ok(Some(brk::Return::Resume))=>{execution_steps+=1;*instructions.entry("DOS INT23 return (resume)".into()).or_insert(0)+=1;continue;},
            Ok(Some(brk::Return::Abort))=>{
                execution_steps+=1;*instructions.entry("DOS INT23 return (abort)".into()).or_insert(0)+=1;
                if !exec::has_parent(&p){break Stop::Exit(0);}
                if let Err(message)=exec::terminate(&mut p,0,1){break Stop::Service(message);}
                continue;
            },
            Err(message)=>break Stop::Service(message),
        }
        }
        // The host clock is checked adaptively (4096 steps when idle, 512 with
        // active audio DMA, or exact 256 steps deterministically without a host clock),
        // or immediately while the CPU is halted waiting for an interrupt.
        if execution_steps>=next_timer_check||p.halted{
            next_timer_check=execution_steps+poll_stride(p.clock_offset.is_some(),p.sb.dma_active()||(p.booted&&p.speaker.pci.audio.dma_active()));
            // An asynchronous hook observes the flags of the interrupted instruction.
            lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
            if let Err(message)=services::timer_interrupt(&mut p){break Stop::Service(message);}
            // Share one PIT-clock sample between RTC scheduling and DSP DMA.
            // Without a host clock, deterministic progress advances one poll.
            let now=p.clock_offset.map(|_|p.speaker.pit_now(p.clock_offset));
            p.rtc.tick_clock(p.clock_offset,now,&mut p.speaker.pic);
            if p.booted{p.speaker.pci.audio.tick(now,&p.ram,&mut p.speaker.pic);}
            if let Err(message)=p.sb.tick(now,&p.ram,&mut p.speaker.pic){break Stop::Service(message);}
            if let Some(mut nic)=p.nic.take(){
                nic.tick(&mut p.ram,p.halted);
                p.nic=Some(nic);
            }
        }
        // A PIT IRQ0 already latched in the PIC must fire on the first
        // interruptible instruction (for example a narrow `STI; NOP; NOP; CLI`
        // window) rather than waiting for the next 256-step host-clock poll;
        // while bit 0 sits in master IRR it also blocks lower-priority IRQs.
        if p.cpu.eflags&0x200!=0&&p.image.sti_shadow==0&&p.image.ss_shadow==0&&p.speaker.pic.timer_ready(){
            lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
            let vector=p.speaker.pic.timer_vector();
            match crate::bios::deliver_pending_timer(&mut p){
                Ok(true)=>{
                    execution_steps+=1;
                    *instructions.entry(format!("IRQ0 to INT {vector:02X}h")).or_insert(0)+=1;
                    continue;
                },
                Ok(false)=>{},
                Err(message)=>break Stop::Service(message),
            }
        }
        // A scan code waiting for a program's INT 09h handler (IRQ1).
        if p.speaker.kbd.pending(){
            lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
            match keyboard::interrupt(&mut p,false){
                Ok(true)=>{execution_steps+=1;*instructions.entry("IRQ1 to INT 09h".into()).or_insert(0)+=1;continue;},
                Ok(false)=>{},
                Err(message)=>break Stop::Service(message),
            }
        }
        // IRQ8 from the RTC, through the slave PIC. Status C and PIC EOI
        // are independent: the guest must read C to rearm the RTC pin.
        if p.cpu.eflags&0x200!=0&&p.image.sti_shadow==0&&p.image.ss_shadow==0&&p.speaker.pic.slave_ready(0){
            lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
            let vector=p.speaker.pic.slave_vector(0);
            match vectors::deliver_irq(&mut p,vector){
                Ok(())=>{
                    p.speaker.pic.acknowledge_slave(0);execution_steps+=1;
                    *instructions.entry(format!("RTC IRQ8 to INT {vector:02X}h")).or_insert(0)+=1;continue;},
                Err(message)=>break Stop::Service(message),
            }
        }
        // PCI audio INTA is wired to IRQ10 (slave input 2).
        if p.booted&&p.cpu.eflags&0x200!=0&&p.image.sti_shadow==0&&p.image.ss_shadow==0&&p.speaker.pic.slave_ready(2){
            lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
            let vector=p.speaker.pic.slave_vector(2);
            match vectors::deliver_irq(&mut p,vector){
                Ok(())=>{
                    if p.nic.as_ref().is_some_and(|n|n.irq_line()==10&&n.irq_pending()){
                        p.nic.as_mut().unwrap().mark_irq_signalled();
                    }
                    p.speaker.pic.acknowledge_slave(2);execution_steps+=1;
                    *instructions.entry(format!("AC97 IRQ10 to INT {vector:02X}h")).or_insert(0)+=1;continue;},
                Err(message)=>break Stop::Service(message),
            }
        }
        // IRQ12 (slave PIC IRQ 4) from the PS/2 auxiliary mouse port.
        if p.speaker.ps2_mouse_irq_pending()
            &&p.cpu.eflags&0x200!=0&&p.image.sti_shadow==0&&p.image.ss_shadow==0{
            p.speaker.pic.raise_slave(4);
            if p.speaker.pic.slave_ready(4){
                let vector=p.speaker.pic.slave_vector(4);
                let installed=if p.image.real_mode{vectors::reachable(&p,vector)}else{Ok(true)};
                match installed{
                    Ok(true)=>{
                        lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
                        match vectors::deliver_irq(&mut p,vector){
                            Ok(())=>{
                                p.speaker.ps2_mouse_irq_signalled=true;
                                p.speaker.pic.acknowledge_slave(4);execution_steps+=1;ps2_irq12+=1;
                                *instructions.entry(format!("PS/2 IRQ12 to INT {vector:02X}h")).or_insert(0)+=1;continue;},
                            Err(message)=>break Stop::Service(message),
                        }
                    },
                    Ok(false)=>{},
                    Err(message)=>break Stop::Service(message),
                }
            }
        }
        // IRQ4 from COM1 (16450 UART), through the master PIC.
        // ISA IRQ4 is edge-triggered on the 8259 PIC: `Serial::update_irq`
        // raises master IRR on rising edges and lowers unacknowledged IRR when
        // the interrupt output drops, so the step loop must not re-raise IRR
        // while `irq_active()` remains high during an ISR.
        if p.com1.is_some()
            &&p.cpu.eflags&0x200!=0&&p.image.sti_shadow==0&&p.image.ss_shadow==0
            &&p.speaker.pic.master_ready(4){
            let vector=p.speaker.pic.master_vector(4);
            let installed=if p.image.real_mode{vectors::reachable(&p,vector)}else{Ok(true)};
            match installed{
                Ok(true)=>{
                    lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
                    match vectors::deliver_irq(&mut p,vector){
                        Ok(())=>{
                            p.speaker.pic.acknowledge_master(4);execution_steps+=1;com1_irq4+=1;
                            *instructions.entry(format!("COM1 IRQ4 to INT {vector:02X}h")).or_insert(0)+=1;continue;},
                        Err(message)=>break Stop::Service(message),
                    }
                },
                Ok(false)=>{},
                Err(message)=>break Stop::Service(message),
            }
        }
        // IRQ5/IRQ7 from the Sound Blaster DSP. A DOS game installs its own
        // handler and sends EOI to the PIC; reading DSP port 22Eh clears
        // the DSP's interrupt latch, independently of PIC EOI.
        // Restore the pre-#467 delivery gate while investigating the boot
        // regression. The PIC retains its edge; dispatching an acknowledged
        // DSP request independently requires further protected-mode testing.
        if p.sb.pending_irq()&&p.cpu.eflags&0x200!=0
            &&p.image.sti_shadow==0&&p.image.ss_shadow==0{
            let irq=p.sb.irq();
            let vector=p.speaker.pic.soundblaster_vector(irq);
            if p.speaker.pic.soundblaster_ready(irq){
                let installed=if p.image.real_mode{vectors::reachable(&p,vector)}else{Ok(true)};
                match installed{
                    Ok(true)=>{
                        lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
                        match vectors::deliver_irq(&mut p,vector){
                            Ok(())=>{p.speaker.pic.acknowledge_soundblaster(irq);
                                p.sb.trace_irq_delivery(irq,vector,&p.speaker.pic);execution_steps+=1;
                                *instructions.entry(format!("Sound Blaster IRQ{irq} to INT {vector:02X}h")).or_insert(0)+=1;continue;},
                            Err(message)=>break Stop::Service(message),
                        }
                    },
                    Ok(false)=>{}, // no guest handler: preserve IRR for polling
                    Err(message)=>break Stop::Service(message),
                }
            }
        }
        // IRQ6 from the diskette controller, through the master PIC.
        if p.booted&&p.cpu.eflags&0x200!=0&&p.image.sti_shadow==0&&p.image.ss_shadow==0&&p.speaker.pic.master_ready(6){
            lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
            let vector=p.speaker.pic.master_vector(6);
            match vectors::deliver_irq(&mut p,vector){
                Ok(())=>{
                    p.speaker.pic.acknowledge_master(6);execution_steps+=1;
                    *instructions.entry(format!("IRQ6 to INT {vector:02X}h")).or_insert(0)+=1;continue;},
                Err(message)=>break Stop::Service(message),
            }
        }
        // IRQ13 from the 387's ERROR# through the AT busy latch.
        if p.cpu.eflags&0x200!=0&&p.image.sti_shadow==0&&p.image.ss_shadow==0&&p.speaker.pic.slave_ready(5){
            lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
            let vector=p.speaker.pic.slave_vector(5);
            match vectors::deliver_irq(&mut p,vector){
                Ok(())=>{
                    p.speaker.pic.acknowledge_slave(5);execution_steps+=1;
                    *instructions.entry(format!("IRQ13 to INT {vector:02X}h")).or_insert(0)+=1;continue;},
                Err(message)=>break Stop::Service(message),
            }
        }
        // Primary ATA and secondary ATAPI share the slave PIC cascade.
        if p.cpu.eflags&0x200!=0&&p.image.sti_shadow==0&&p.image.ss_shadow==0
            &&(p.speaker.pic.slave_ready(6)||p.disks.cdrom.is_some()&&p.speaker.pic.slave_ready(7)){
            let line=if p.speaker.pic.slave_ready(6){6}else{7};
            lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
            let vector=p.speaker.pic.slave_vector(line);
            match vectors::deliver_irq(&mut p,vector){
                Ok(())=>{
                    p.speaker.pic.acknowledge_slave(line);execution_steps+=1;
                    *instructions.entry(format!("IRQ{} to INT {vector:02X}h",line+8)).or_insert(0)+=1;continue;},
                Err(message)=>break Stop::Service(message),
            }
        }
        // Dynamic PCI IRQ routing (default IRQ11, slave PIC IR3) from the RTL8139 Ethernet NIC.
        if p.nic.as_ref().is_some_and(crate::pc::rtl8139::Rtl8139::has_work_hint){
        if p.nic.as_mut().is_some_and(crate::pc::rtl8139::Rtl8139::take_tx_needs_tick){
            if let Some(mut nic)=p.nic.take(){
                nic.tick(&mut p.ram,false);
                p.nic=Some(nic);
            }
        }
        if let Some(nic)=p.nic.as_mut(){
            nic.sync_pic_lower(&mut p.speaker.pic,p.speaker.pci.audio.irq_asserted());
        }
        if let Some(irq)=p.nic.as_ref().filter(|n|n.irq_pending()).map(crate::pc::rtl8139::Rtl8139::irq_line){
            if (8..=15).contains(&irq){
                p.speaker.pic.raise_slave(irq-8);
                p.nic.as_mut().unwrap().note_pic_raised(irq);
            }else if (3..=7).contains(&irq){
                p.speaker.pic.raise(irq);
                p.nic.as_mut().unwrap().note_pic_raised(irq);
            }
            if p.cpu.eflags&0x200!=0&&p.image.sti_shadow==0&&p.image.ss_shadow==0{
                let (ready,vector)=if (8..=15).contains(&irq){
                    (p.speaker.pic.slave_ready(irq-8),p.speaker.pic.slave_vector(irq-8))
                }else if (3..=7).contains(&irq){
                    (p.speaker.pic.master_ready(irq),p.speaker.pic.master_vector(irq))
                }else{
                    (false,0)
                };
                if ready{
                    let installed=if p.image.real_mode{vectors::reachable(&p,vector)}else{Ok(true)};
                    match installed{
                        Ok(true)=>{
                            lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
                            match vectors::deliver_irq(&mut p,vector){
                                Ok(())=>{
                                    p.nic.as_mut().unwrap().mark_irq_signalled();
                                    if irq>=8{p.speaker.pic.acknowledge_slave(irq-8);}
                                    else{p.speaker.pic.acknowledge_master(irq);}
                                    execution_steps+=1;
                                    *instructions.entry(format!("NIC IRQ{irq} to INT {vector:02X}h")).or_insert(0)+=1;continue;},
                                Err(message)=>break Stop::Service(message),
                            }
                        },
                        Ok(false)=>{},
                        Err(message)=>break Stop::Service(message),
                    }
                }
            }
        }
        }
        // Mouse callbacks behave as asynchronous far calls, not hardware IRQ12.
        // Defer them while IF is clear, the interrupt shadow is active, or a
        // previous callback has not yet returned.
        if mouse::ready(&p){
            lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
            match mouse::deliver(&mut p){
                Ok(true)=>{execution_steps+=1;
                    *instructions.entry("DOS mouse callback FAR".into()).or_insert(0)+=1;continue;},
                Ok(false)=>{},
                Err(message)=>break Stop::Service(message),
            }
        }
        // While halted with IF=1 under the host clock, stay asleep until a
        // hardware interrupt (PIT, keyboard, mouse, disk, audio) wakes the CPU.
        if p.halted{break Stop::WaitingForInput;}
        let linear=p.image.segments[SegmentRegister::Cs.index()].base.wrapping_add(p.cpu.eip);
        if (vectors::ENTRIES..vectors::END).contains(&linear)||(vectors::VGA_ENTRY..=vectors::VGA_CALLBACK).contains(&linear){lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);}
        // A V86 monitor may explicitly chain to the original video or disk
        // BIOS ROM entry. Firmware owns these callbacks, but not the guest's
        // INT n, IRET, HLT or port privilege checks.
        if p.booted&&!p.image.real_mode{
            let callback=match linear.checked_sub(vectors::ENTRIES){
                _ if linear==vectors::VGA_CALLBACK||linear==0xf0000+u32::from(vectors::VIDEO_CALLBACK_OFFSET)=>{
                    // A booted protected-mode guest reaches the BIOS through
                    // this callback, not the real-mode service trace below.
                    let site=(p.selectors[1],if linear==vectors::VGA_CALLBACK{vectors::VGA_VECTOR&0xffff}else{0xf030});
                    let before=[p.cpu.regs[0] as u16,p.cpu.regs[3] as u16,
                        p.cpu.regs[1] as u16,p.cpu.regs[2] as u16,p.selectors[3],p.selectors[0]];
                    let result=crate::bios::services::vm86_video_entry(&mut p);
                    if matches!(&result,Ok(true))&&p.services_trace.enabled(){
                        let mut trace=std::mem::take(&mut p.services_trace);
                        trace.record(&p,0x10,site,before);
                        p.services_trace=trace;
                    }
                    Some((result,"V86 BIOS INT 10h ROM callback"))
                },
                Some(0x33)=>Some((crate::bios::services::vm86_information_entry(&mut p,0x11).map_err(crate::bios::services::Vm86CallbackError::from),"V86 BIOS INT 11h ROM callback")),
                Some(0x36)=>Some((crate::bios::services::vm86_information_entry(&mut p,0x12).map_err(crate::bios::services::Vm86CallbackError::from),"V86 BIOS INT 12h ROM callback")),
                Some(off) if off==0x39||off==u32::from(vectors::DISK_CALLBACK_OFFSET-0xf000)=>Some((crate::bios::disk::vm86_entry(&mut p).map_err(crate::bios::services::Vm86CallbackError::from),"V86 BIOS INT 13h ROM callback")),
                Some(0x3f)=>match crate::bios::services::vm86_apm_entry(&mut p){
                    Ok(Some(Some(code)))=>{
                        completed+=1;dos_calls+=1;
                        *instructions.entry("V86 BIOS INT 15h APM power off".into()).or_insert(0)+=1;
                        break Stop::Exit(code);
                    },
                    Ok(Some(None))=>Some((Ok(true),"V86 BIOS INT 15h APM callback")),
                    Ok(None)=>Some((crate::bios::services::vm86_system_probe_entry(&mut p).map_err(crate::bios::services::Vm86CallbackError::from),"V86 BIOS INT 15h ROM callback")),
                    Err(message)=>Some((Err(crate::bios::services::Vm86CallbackError::Service(message)),"V86 BIOS INT 15h APM callback")),
                },
                Some(off) if off==u32::from(vectors::KEYBOARD_BIOS_CALLBACK_OFFSET-0xf000)=>Some((crate::bios::services::vm86_keyboard_entry(&mut p).map_err(crate::bios::services::Vm86CallbackError::from),"V86 BIOS INT 16h ROM callback")),
                Some(0x4e)=>Some((crate::bios::services::vm86_rtc_entry(&mut p).map_err(crate::bios::services::Vm86CallbackError::from),"V86 BIOS INT 1Ah ROM callback")),
                _=>None,
            };
            if let Some((result,label))=callback{
                match result{
                    Ok(true)=>{execution_steps+=1;completed+=1;dos_calls+=1;
                        *instructions.entry(label.into()).or_insert(0)+=1;continue;},
                    Ok(false)=>{},
                    Err(crate::bios::services::Vm86CallbackError::Service(message))=>break Stop::Service(message),
                    Err(crate::bios::services::Vm86CallbackError::PageFault(fault))=>{
                        let e=fault.error(p.cpu.eip);
                        match exception(&mut p,&e,&mut lazy){
                            Some(Ok(site))=>{
                                exception_count+=1;
                                *instructions.entry(format!("{} (vector {:02x}h)",crate::interrupt::name(site.vector),site.vector)).or_insert(0)+=1;
                                if exceptions.len()<64{exceptions.push(site);}
                                execution_steps+=1;
                                continue;
                            },
                            Some(Err(message))=>break Stop::Fault(message),
                            None=>break Stop::Fault(format!("{e:?}")),
                        }
                    },
                }
            }
        }
        // Dine's DOS services and the other host BIOS entries are real-mode
        // only; in protected mode INT n goes through the IDT below.
        let dine=p.image.real_mode;
        if dine&&p.booted&&linear==crate::bios::rom_font::RESET_ENTRY{
            lazy=super::LazyFlags::None;
            match crate::bios::boot::reset(&mut p){
                Ok(())=>{
                    p.ram.set_paging(p.image.segment_state().ram_paging());
                    execution_steps+=1;completed+=1;dos_calls+=1;
                    *instructions.entry("BIOS reset (F000:E05B)".into()).or_insert(0)+=1;
                    continue;
                },
                Err(message)=>break Stop::Service(message),
            }
        }
        match if dine{vectors::leave(&mut p)}else{Ok(false)}{
            Ok(true)=>{execution_steps+=1;completed+=1;*instructions.entry("IRET (Dine interrupt entry)".into()).or_insert(0)+=1;continue;},
            Ok(false)=>{},
            Err(message)=>break Stop::Service(message),
        }
        // INT n in a program, or CS:IP at one of Dine's own entries.
        let software=if !dine{None}else if let Some(n)=vectors::entry_vector(&p){Some(n)}else{
            match p.image.fetch_signature(&p.ram,p.cpu.eip,2){Ok(encoded) if encoded[0]==0xcd=>Some(encoded[1]),_=>None}};
        if let Some(vector)=software{{
            lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
            if vector==8&&vectors::at_timer_entry(&p){
                match services::bios_timer(&mut p){
                    Ok(())=>{execution_steps+=1;completed+=1;dos_calls+=1;*instructions.entry("BIOS INT 08h (timer tick)".into()).or_insert(0)+=1;continue;},
                    Err(message)=>break Stop::Service(message),
                }
            }
            if vector==9&&vectors::at_keyboard_entry(&p){
                match int09::bios(&mut p){
                    Ok(int09::Bios::Done)=>{vectors::enter_iret_wrapper(&mut p);execution_steps+=1;completed+=1;dos_calls+=1;*instructions.entry("BIOS INT 09h (keyboard)".into()).or_insert(0)+=1;continue;},
                    Ok(int09::Bios::HandledBreak)=>{p.dos.pending_scan=None;vectors::enter_iret_wrapper(&mut p);execution_steps+=1;completed+=1;dos_calls+=1;*instructions.entry("BIOS INT 09h (keyboard)".into()).or_insert(0)+=1;continue;},
                    Ok(int09::Bios::Break)=>{p.dos.pending_scan=None;vectors::enter_break_wrapper(&mut p);execution_steps+=1;completed+=1;dos_calls+=1;*instructions.entry("BIOS INT 09h (Ctrl+Break, INT 1Bh)".into()).or_insert(0)+=1;continue;},
                    Err(message)=>break Stop::Service(message),
                }
            }
            // A software INT 08h or INT 09h through the BIOS vector enters its
            // entry with a frame, as any interrupt does, so the handler can IRET.
            if matches!(vector,8|9)&&vectors::answered(&p,vector)==Ok(true){
                match vectors::deliver(&mut p,vector){
                    Ok(())=>{execution_steps+=1;completed+=1;*instructions.entry(format!("INT {vector:02x}h to the BIOS handler")).or_insert(0)+=1;continue;},
                    Err(message)=>break Stop::Service(message),
                }
            }
            match vectors::answered(&p,vector){
                Ok(true)=>{},
                Ok(false) if vectors::at_entry(&p)=>{},
                Ok(false)=>match vectors::deliver(&mut p,vector){
                    Ok(())=>{execution_steps+=1;completed+=1;*instructions.entry(format!("INT {vector:02x}h to the program's handler")).or_insert(0)+=1;continue;},
                    Err(message)=>break Stop::Service(message),
                },
                Err(message)=>break Stop::Service(message),
            }
            let key=format!("DOS INT{vector:02x}/AH{:02x}",(p.cpu.regs[0]>>8)&255);
            // Non-blocking BIOS INT 16h status polls (AH=01h/11h): IBM PC BIOS
            // executes STI before sampling the ring, so when the ring is empty
            // a pending IRQ1 reaches INT 09h first (e.g. when a protected-mode
            // DOS extender reflects INT 16h AH=01h to real mode with IF=0).
            if vector==0x16&&matches!((p.cpu.regs[0]>>8)as u8,0x01|0x11)&&p.speaker.kbd.pending(){
                match console::ring(&p){
                    Ok((head,tail)) if head==tail=>match keyboard::interrupt(&mut p,true){
                        Ok(true)=>{execution_steps+=1;*instructions.entry("IRQ1 to INT 09h".into()).or_insert(0)+=1;continue;},
                        Ok(false)=>{},
                        Err(message)=>break Stop::Service(message),
                    },
                    Ok(_)=>{},
                    Err(message)=>break Stop::Service(message),
                }
            }
            match console::waiting(&mut p,vector){
                // The BIOS waits with interrupts on, so a scan code still on
                // its way reaches INT 09h first; the read then runs again.
                Ok(true) if p.speaker.kbd.pending()=>match keyboard::interrupt(&mut p,true){
                    Ok(true)=>{execution_steps+=1;*instructions.entry("IRQ1 to INT 09h".into()).or_insert(0)+=1;continue;},
                    Ok(false)=>break Stop::WaitingForInput,
                    Err(message)=>break Stop::Service(message),
                },
                Ok(true)=>break Stop::WaitingForInput,
                Err(message)=>break Stop::Service(message),
                Ok(false)=>{},
            }
            // Save the caller and input registers before the shim mutates AX
            // or advances IP. This records the serviced call, not its inner
            // implementation in Rust; hooked guest interrupts are excluded.
            let call_site=(p.selectors[1],p.cpu.eip);
            let input_regs=[
                p.cpu.regs[0] as u16,p.cpu.regs[3] as u16,
                p.cpu.regs[1] as u16,p.cpu.regs[2] as u16,
                p.selectors[3],p.selectors[0],
            ];
            let serviced=service(&mut p,vector,output);
            if p.services_trace.enabled()&&matches!(vector,0x10|0x16|0x21|0x2f){
                let mut trace=std::mem::take(&mut p.services_trace);
                trace.record(&p,vector,call_site,input_regs);
                let ax=input_regs[0];
                if matches!((vector,ax),(0x21,0x4800..=0x4aff)|(0x2f,0x1687|0x4300|0x4310)){
                    let largest=p.dos.arena.available(&p.ram,p.dos.alloc_strategy);
                    trace.retain_memory_call(p.dos.psp,p.cpu.regs[3] as u16,largest,serviced.is_ok());
                }
                p.services_trace=trace;
            }
            match serviced{
                Ok(_) if p.dos.input_wait=>{p.dos.input_wait=false;break Stop::WaitingForInput},
                Ok(exit)=>{p.cpu.eip=(p.cpu.eip+2)&0xffff;p.image.retired();completed+=1;execution_steps+=1;dos_calls+=1;*instructions.entry(key).or_insert(0)+=1;
                    if let Some(code)=exit{
                        // A child returns to the parent that ran it; the first program ends the run.
                        if !exec::has_parent(&p){break Stop::Exit(code);}
                        let kind=if p.dos.resident.is_some(){3}else{0};
                        if let Err(message)=exec::terminate(&mut p,code,kind){break Stop::Service(message);}
                    }continue;},
                // A boot loader explicitly gave up. Guest hooks were dispatched above.
                Err(message) if p.booted&&vector==0x18=>break Stop::Monitor(message),
                Err(message) if message==console::BREAK=>match brk::start(&mut p,output){
                    Ok(())=>{execution_steps+=1;*instructions.entry("DOS ^C -> INT23".into()).or_insert(0)+=1;continue;},
                    Err(message)=>break Stop::Service(message),
                },
                Err(message)=>break Stop::Service(message),
            }
        }}
        } // DOS-only services and synthetic interrupt entries
        // Sample TF before execution. POPF/IRET that first set TF must
        // allow the following instruction to execute before trapping.
        let stepping=p.image.real_mode&&p.cpu.eflags&0x100!=0;
        macro_rules! debug_after_step {
            () => {
                if stepping&&p.image.real_mode&&p.image.ss_shadow==0 {
                    lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
                    let next=p.cpu.eip;
                    if let Err(message)=vectors::deliver_fault(&mut p,1,next){
                        break Stop::Fault(message);
                    }
                    p.image.debug[4]|=1<<14; // DR6.BS
                    *instructions.entry("INT 01h (single step)".into()).or_insert(0)+=1;
                }
            };
        }
        // Protected mode above IOPL: the TSS I/O bitmap decides, before Dine answers.
        if !p.image.real_mode{if let Some((port,bytes))=ports::access(&p){
            let machine=p.image.segment_state();let eip=p.cpu.eip;let ram=&p.ram;
            if let Err(e)=machine.io_permitted(p.cpu.eflags,port,bytes,eip,&mut |at|ram.as_level(false,|r|r.load(at,crate::memory::MemWidth::Byte)).map(|v|v as u8).map_err(|f|f.error(eip))){
                match exception(&mut p,&e,&mut lazy){
                    Some(Ok(site))=>{exception_count+=1;*instructions.entry(format!("{} (vector {:02x}h)",crate::interrupt::name(site.vector),site.vector)).or_insert(0)+=1;if exceptions.len()<64{exceptions.push(site);}execution_steps+=1;continue;},
                    Some(Err(message))=>break Stop::Fault(message),
                    None=>break Stop::Fault(format!("{e:?}")),
                }
            }
        }}
        // The 386 decoder already recognizes INS/OUTS, but its generic PIL
        // mode uses an open bus. Dine must route each element to the actual
        // device, retaining EIP across REP elements for interruptibility.
        match ports::string_io(&mut p){
            Ok(Some((length,partial)))=>{
                if let Some(source)=p.speaker.reset_request.take(){
                    lazy=super::LazyFlags::None;
                    let shutdown=p.cmos_shutdown;
                    // Nonzero CMOS shutdown codes may request a protected-mode
                    // return rather than POST. Do not silently destroy that state.
                    if shutdown!=0{break Stop::Service(format!("hardware reset ({source}) with CMOS shutdown code {shutdown:02x}h is not modelled"));}
                    match crate::bios::boot::reset(&mut p){
                        Ok(())=>{
                            p.ram.set_paging(p.image.segment_state().ram_paging());
                            execution_steps+=1;completed+=1;dos_calls+=1;
                            *instructions.entry(format!("Hardware reset ({source})")).or_insert(0)+=1;
                            continue;
                        },
                        Err(message)=>break Stop::Service(message),
                    }
                }
                if p.speaker.acpi.take_power_off(){
                    let wrap=if p.image.segments[1].default_32(){u32::MAX}else{0xffff};
                    p.cpu.eip=p.cpu.eip.wrapping_add(length)&wrap;
                    if !partial{p.image.retired();completed+=1;}
                    *instructions.entry("ACPI S5 power off".into()).or_insert(0)+=1;
                    break Stop::Exit(0);
                }
                let wrap=if p.image.segments[1].default_32(){u32::MAX}else{0xffff};
                p.cpu.eip=p.cpu.eip.wrapping_add(length)&wrap;
                if !partial{p.image.retired();completed+=1;}
                execution_steps+=1;
                debug_after_step!();
                *instructions.entry(if partial{"string I/O elements".into()}else{"INS/OUTS".into()}).or_insert(0)+=1;
                continue;
            },
            Ok(None)=>{},
            Err(ports::StringError::Device(message))=>break Stop::Service(message),
            Err(ports::StringError::Fault(e))=>{
                lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
                match exception(&mut p,&e,&mut lazy){
                    Some(Ok(site))=>{
                        exception_count+=1;
                        *instructions.entry(format!("{} (vector {:02x}h)",crate::interrupt::name(site.vector),site.vector)).or_insert(0)+=1;
                        if exceptions.len()<64{exceptions.push(site);}
                        execution_steps+=1;
                        continue;
                    },
                    Some(Err(message))=>break Stop::Fault(message),
                    None=>break Stop::Fault(format!("{e:?}")),
                }
            },
        }
        match ports::io(&mut p){
            Ok(Some(length))=>{
                if let Some(source)=p.speaker.reset_request.take(){
                    lazy=super::LazyFlags::None;
                    let shutdown=p.cmos_shutdown;
                    // Nonzero CMOS shutdown codes may request a protected-mode
                    // return rather than POST. Do not silently destroy that state.
                    if shutdown!=0{break Stop::Service(format!("hardware reset ({source}) with CMOS shutdown code {shutdown:02x}h is not modelled"));}
                    match crate::bios::boot::reset(&mut p){
                        Ok(())=>{
                            p.ram.set_paging(p.image.segment_state().ram_paging());
                            execution_steps+=1;completed+=1;dos_calls+=1;
                            *instructions.entry(format!("Hardware reset ({source})")).or_insert(0)+=1;
                            continue;
                        },
                        Err(message)=>break Stop::Service(message),
                    }
                }
                if p.speaker.acpi.take_power_off(){
                    let wrap=if p.image.segments[1].default_32(){u32::MAX}else{0xffff};
                    p.cpu.eip=p.cpu.eip.wrapping_add(length)&wrap;
                    p.image.retired();completed+=1;
                    *instructions.entry("ACPI S5 power off".into()).or_insert(0)+=1;
                    break Stop::Exit(0);
                }
                let wrap=if p.image.segments[1].default_32(){u32::MAX}else{0xffff};
                p.cpu.eip=p.cpu.eip.wrapping_add(length)&wrap;p.image.retired();completed+=1;execution_steps+=1;
                debug_after_step!();
                *instructions.entry(if length==1{"IN/OUT DX".into()}else{"IN/OUT imm8".into()}).or_insert(0)+=1;continue;
            },
            Ok(None)=>{},
            Err(message)=>break Stop::Service(message),
        }
        if !stepping&&!history_enabled&&!watched{
            let mut machine=p.image.segment_state();
            if machine.ss_shadow==0&&machine.sti_shadow==0{
                // Never step past the next device poll boundary.
                let to_poll=if p.clock_offset.is_none(){
                    256-execution_steps%256
                }else{
                    next_timer_check.saturating_sub(execution_steps).max(1)
                };
                let block_budget=(budget-execution_steps).min(to_poll);
                if let Some(b)=backend.as_deref_mut(){
                    let chain=!p.rom_mode&&!p.speaker.kbd.pending()&&!mouse::ready(&p)&&!p.sb.pending_irq();
                    let may_compiled=b.may_block(&p.image,&p.ram,p.cpu.eip);
                    let mut handled=false;
                    if may_compiled{
                        lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
                        let before=(p.selectors[1],p.cpu.eip,p.image.msw,p.image.real_mode,p.cpu.eflags&0x20000!=0);
                        if let Some((n,result))=b.block(&p.image,&mut p.cpu,&mut p.ram,&mut machine,block_budget,chain){
                            handled=true;
                            p.image.set_segment_state(machine);p.selectors=machine.selectors;
                            note_step_transition(&mut p,before);
                            execution_steps+=n;completed+=n;pil_steps+=n;
                            native_block_count+=n;
                            if let Err(e)=result{match exception(&mut p,&e,&mut lazy){Some(Ok(site))=>{exception_count+=1;if exceptions.len()<64{exceptions.push(site);}execution_steps+=1;continue;},Some(Err(message))=>break Stop::Fault(message),None=>break Stop::Fault(format!("{e:?}"))}}
                            if n>0{continue;}
                        }
                    }
                    if !handled&&blocks_enabled&&b.fallback_blocks(){
                        lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
                        // One shared block per pass, so the next compiled block start is seen
                        // (chaining kept hot loops in the shared engine for most slices).
                        let fallback_chain=false;
                        let before=(p.selectors[1],p.cpu.eip,p.image.msw,p.image.real_mode,p.cpu.eflags&0x20000!=0);
                        if let Some(r)=p.blocks.run(&mut p.cache,&p.image,&mut p.cpu,&mut p.ram,&mut p.fpu,&mut machine,block_budget,fallback_chain){
                            p.image.set_segment_state(machine);p.selectors=machine.selectors;
                            note_step_transition(&mut p,before);
                            execution_steps+=r.steps;completed+=r.steps;pil_steps+=r.pil_steps;
                            if r.error_signalled{p.speaker.pic.raise_slave(5);}
                            if let Err(e)=r.result{match exception(&mut p,&e,&mut lazy){Some(Ok(site))=>{exception_count+=1;*instructions.entry(format!("{} (vector {:02x}h)",crate::interrupt::name(site.vector),site.vector)).or_insert(0)+=1;if exceptions.len()<64{exceptions.push(site);}execution_steps+=1;continue;},Some(Err(message))=>break Stop::Fault(message),None=>break Stop::Fault(format!("{e:?}"))}}
                            if r.steps>0{continue;}
                        }
                    }
                }else if blocks_enabled{
                    lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
                    // Blocks may follow one another without coming back here
                    // only while nothing waits for the checks at the top of
                    // the loop: a scan code or mouse event could become
                    // deliverable at any boundary.
                    let chain=!p.speaker.kbd.pending()&&(p.rom_mode||!mouse::ready(&p));
                    let before=(p.selectors[1],p.cpu.eip,p.image.msw,p.image.real_mode,p.cpu.eflags&0x20000!=0);
                    if let Some(r)=p.blocks.run(&mut p.cache,&p.image,&mut p.cpu,&mut p.ram,&mut p.fpu,&mut machine,block_budget,chain){
                        p.image.set_segment_state(machine);p.selectors=machine.selectors;
                        note_step_transition(&mut p,before);
                        execution_steps+=r.steps;completed+=r.steps;pil_steps+=r.pil_steps;
                        if r.error_signalled{p.speaker.pic.raise_slave(5);}
                        if let Err(e)=r.result{match exception(&mut p,&e,&mut lazy){Some(Ok(site))=>{exception_count+=1;*instructions.entry(format!("{} (vector {:02x}h)",crate::interrupt::name(site.vector),site.vector)).or_insert(0)+=1;if exceptions.len()<64{exceptions.push(site);}execution_steps+=1;continue;},Some(Err(message))=>break Stop::Fault(message),None=>break Stop::Fault(format!("{e:?}"))}}
                        if r.steps>0{continue;}
                    }
                }
            }
        }
        // Numerics are a replaceable device, separate from integer PIL semantics.
        // Decode afresh so self-modifying code and changes to EM/TS are visible.
        let first=p.image.fetch_signature(&p.ram,p.cpu.eip,1).ok().map(|s|s[0]);
        let numerics=if first.is_some_and(|b|matches!(b,0x26|0x2e|0x36|0x3e|0x64..=0x67|0x9b|0xd8..=0xdf|0xf0|0xf2|0xf3)){
            super::fpu::decode_with_default(|offset|{
                let bytes=p.image.fetch_signature(&p.ram,p.cpu.eip,offset+1)?;
                Ok::<u8,GuestError>(bytes[offset as usize])
            },p.image.segments[SegmentRegister::Cs.index()].default_32())
        }else{Ok(None)};
        match numerics {
            Ok(Some(instruction))=>{
                lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
                let outcome=p.fpu.execute(&instruction,&mut p.cpu,&mut p.ram,&p.image);
                match outcome{
                    super::fpu::Outcome::Completed=>{
                        let mask=if p.image.segments[SegmentRegister::Cs.index()].default_32(){u32::MAX}else{0xffff};
                        p.cpu.eip=p.cpu.eip.wrapping_add(instruction.length)&mask;
                        p.image.retired();completed+=1;execution_steps+=1;
                        debug_after_step!();
                        *instructions.entry(p.fpu.name().into()).or_insert(0)+=1;
                        continue;
                    },
                    super::fpu::Outcome::ErrorSignalled=>{
                        // ERROR# sets the AT busy latch, which raises IRQ13
                        // (slave PIC IRQ5).
                        p.speaker.pic.raise_slave(5);
                        let mask=if p.image.segments[SegmentRegister::Cs.index()].default_32(){u32::MAX}else{0xffff};
                        p.cpu.eip=p.cpu.eip.wrapping_add(instruction.length)&mask;
                        p.image.retired();completed+=1;execution_steps+=1;
                        debug_after_step!();
                        *instructions.entry(p.fpu.name().into()).or_insert(0)+=1;
                        continue;
                    },
                    super::fpu::Outcome::Busy=>{
                        // BUSY# held by the AT latch: the CPU waits before
                        // this instruction, taking interrupts meanwhile (the
                        // IRQ13 handler writes port F0h), and runs it after.
                        execution_steps+=1;
                        *instructions.entry("80387 BUSY# wait".into()).or_insert(0)+=1;
                        continue;
                    },
                    super::fpu::Outcome::NotAvailable
                    |super::fpu::Outcome::MathFault
                    |super::fpu::Outcome::AlignmentCheck=>{
                        let (vector,error_code,key,name)=match outcome{
                            super::fpu::Outcome::NotAvailable=>(7u8,None,"#NM (vector 07h)","#NM"),
                            super::fpu::Outcome::MathFault=>(16,None,"#MF (vector 10h)","#MF"),
                            super::fpu::Outcome::AlignmentCheck=>(17,Some(0),"#AC (vector 11h)","#AC"),
                            _=>unreachable!(),
                        };
                        let fault_ip=p.cpu.eip;
                        // #NM, #MF, and #AC are CPU faults/traps. In protected
                        // mode their handler is an IDT gate rather than a DOS
                        // real-mode IVT entry.
                        let deliver=if p.image.real_mode{
                            match vectors::answered(&p,vector){
                                Ok(false)=>vectors::deliver_fault(&mut p,vector,fault_ip),
                                Ok(true)=>Err(format!("no guest {name} handler (vector {vector:02x}h)")),
                                Err(message)=>Err(message),
                            }
                        }else{
                            vectors::deliver_protected(&mut p,crate::interrupt::Event{
                                vector,error_code,return_eip:fault_ip,
                                software:false,cr2:None,
                            })
                        };
                        match deliver{
                            Ok(())=>{
                                execution_steps+=1;
                                *instructions.entry(key.into()).or_insert(0)+=1;
                                continue;
                            },
                            Err(message)=>break Stop::Fault(format!(
                                "{}; {key}; CS:IP={:04x}:{:08x}; MSW={:04x}; bytes={}; delivery: {message}",
                                p.fpu.name(),p.selectors[1],fault_ip,p.image.msw,
                                instruction.bytes[..instruction.length as usize].iter()
                                    .map(|b|format!("{b:02x}")).collect::<Vec<_>>().join(" "))),
                        }
                    },
                    super::fpu::Outcome::Unsupported=>{
                        let detail=p.fpu.state().map_or(String::new(),|s|format!(
                            "; cw={:04x}; sw={:04x}; st0={:?}; st1={:?}",
                            s.control,s.status,s.st(0),s.st(1)));
                        break Stop::Fault(format!(
                            "80387 unsupported instruction; CS:IP={:04x}:{:08x}; bytes={}{detail}",
                            p.selectors[1],p.cpu.eip,
                            instruction.bytes[..instruction.length as usize].iter()
                                .map(|b|format!("{b:02x}")).collect::<Vec<_>>().join(" ")));
                    },
                    super::fpu::Outcome::StackFault(error)=>{
                        break Stop::Fault(format!(
                            "80387 stack fault ({error:?}); masked exception semantics not yet implemented; CS:IP={:04x}:{:08x}; bytes={}",
                            p.selectors[1],p.cpu.eip,
                            instruction.bytes[..instruction.length as usize].iter()
                                .map(|b|format!("{b:02x}")).collect::<Vec<_>>().join(" ")));
                    },
                    super::fpu::Outcome::Fault(e)=>match exception(&mut p,&e,&mut lazy){
                        Some(Ok(site))=>{exception_count+=1;*instructions.entry(format!("{} (vector {:02x}h)",crate::interrupt::name(site.vector),site.vector)).or_insert(0)+=1;if exceptions.len()<64{exceptions.push(site);}execution_steps+=1;continue;},
                        Some(Err(message))=>break Stop::Fault(message),
                        None=>break Stop::Fault(format!("{e:?}")),
                    },
                    super::fpu::Outcome::MemoryFault=>{
                        break Stop::Fault(format!(
                            "80387 memory operand address/access fault; CS:IP={:04x}:{:08x}; bytes={}",
                            p.selectors[1],p.cpu.eip,
                            instruction.bytes[..instruction.length as usize].iter()
                                .map(|b|format!("{b:02x}")).collect::<Vec<_>>().join(" ")));
                    },
                }
            },
            // Propagate fetch-time CPU faults (#PF/#GP across page or segment bounds)
            // rather than letting the integer decoder misreport a partial x87 fetch as #UD.
            Err(GuestError::Execution(e))=>match exception(&mut p,&e,&mut lazy){
                Some(Ok(site))=>{exception_count+=1;*instructions.entry(format!("{} (vector {:02x}h)",crate::interrupt::name(site.vector),site.vector)).or_insert(0)+=1;if exceptions.len()<64{exceptions.push(site);}execution_steps+=1;continue;},
                Some(Err(message))=>break Stop::Fault(message),
                None=>break Stop::Fault(format!("{e:?}")),
            },
            Ok(None)|Err(GuestError::Decode(_))=>{},
        }
        let prepared=backend.as_deref_mut().and_then(|b|b.decode(&p.image,&p.ram,p.cpu.eip));
        let decoded=match prepared.unwrap_or_else(||{let _span=crate::profile::span("decode_cache");p.cache.fetch(&p.image,&p.ram,p.cpu.eip)}){
            Ok(d)=>d,Err(GuestError::Execution(e))=>match exception(&mut p,&e,&mut lazy){
                Some(Ok(site))=>{exception_count+=1;*instructions.entry(format!("{} (vector {:02x}h)",crate::interrupt::name(site.vector),site.vector)).or_insert(0)+=1;if exceptions.len()<64{exceptions.push(site);}execution_steps+=1;continue;},
                Some(Err(message))=>break Stop::Fault(message),
                None=>break Stop::Fault(format!("{e:?}")),
            },
            Err(GuestError::Decode(detail))=>{
                if p.image.cpu_model.is_686()&&p.fpu.available(){
                    match super::mmx::decode_with_default(|offset|{
                        let bytes=p.image.fetch_signature(&p.ram,p.cpu.eip,offset+1)?;
                        Ok::<u8,GuestError>(bytes[offset as usize])
                    },p.image.segments[SegmentRegister::Cs.index()].default_32()){
                        Ok(Some(ins))=>{
                        lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
                        match super::mmx::execute(&ins,&mut p.fpu,&mut p.cpu,&mut p.ram,&p.image){
                            Ok(super::mmx::Outcome::Completed)=>{
                                let mask=if p.image.segments[SegmentRegister::Cs.index()].default_32(){u32::MAX}else{0xffff};
                                p.cpu.eip=p.cpu.eip.wrapping_add(ins.length)&mask;
                                p.image.retired();completed+=1;execution_steps+=1;
                                debug_after_step!();
                                *instructions.entry("MMX".into()).or_insert(0)+=1;
                                continue;
                            },
                            Ok(out)=>{
                                let (vector,key,name)=match out{
                                    super::mmx::Outcome::NotAvailable=>(7u8,"#NM (vector 07h)","#NM"),
                                    super::mmx::Outcome::Undefined=>(6u8,"#UD (vector 06h)","#UD"),
                                    super::mmx::Outcome::MathFault=>(16u8,"#MF (vector 10h)","#MF"),
                                    super::mmx::Outcome::Completed=>unreachable!(),
                                };
                                let fault_ip=p.cpu.eip;
                                let site=ExceptionSite::capture(&p,vector,name);
                                let deliver=if p.image.real_mode{
                                    match vectors::answered(&p,vector){
                                        Ok(false)=>vectors::deliver_fault(&mut p,vector,fault_ip),
                                        Ok(true)=>Err(format!("no guest {name} handler (vector {vector:02x}h)")),
                                        Err(message)=>Err(message),
                                    }
                                }else{
                                    vectors::deliver_protected(&mut p,crate::interrupt::Event{
                                        vector,error_code:None,return_eip:fault_ip,
                                        software:false,cr2:None,
                                    })
                                };
                                match deliver{
                                    Ok(())=>{
                                        exception_count+=1;if exceptions.len()<64{exceptions.push(site);}
                                        execution_steps+=1;
                                        *instructions.entry(key.into()).or_insert(0)+=1;
                                        continue;
                                    },
                                    Err(message)=>break Stop::Fault(format!("MMX {key}: {message}")),
                                }
                            },
                            Err(e)=>match exception(&mut p,&e,&mut lazy){
                                Some(Ok(site))=>{exception_count+=1;*instructions.entry(format!("{} (vector {:02x}h)",crate::interrupt::name(site.vector),site.vector)).or_insert(0)+=1;if exceptions.len()<64{exceptions.push(site);}execution_steps+=1;continue;},
                                Some(Err(message))=>break Stop::Fault(message),
                                None=>break Stop::Fault(format!("{e:?}")),
                            },
                        }
                        }
                        Err(GuestError::Execution(e))=>match exception(&mut p,&e,&mut lazy){
                            Some(Ok(site))=>{exception_count+=1;*instructions.entry(format!("{} (vector {:02x}h)",crate::interrupt::name(site.vector),site.vector)).or_insert(0)+=1;if exceptions.len()<64{exceptions.push(site);}execution_steps+=1;continue;},
                            Some(Err(message))=>break Stop::Fault(message),
                            None=>break Stop::Fault(format!("{e:?}")),
                        },
                        Ok(None)|Err(GuestError::Decode(_))=>{},
                    }
                }
                lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
                if !detail.starts_with("fetch outside loaded image") && (!p.image.real_mode||vectors::answered(&p,6)==Ok(false)) {
                    let fault_eip=p.cpu.eip;
                    let site=ExceptionSite::capture(&p,6,&detail);
                    let delivered=if p.image.real_mode{vectors::deliver_fault(&mut p,6,fault_eip)}else{vectors::deliver_protected(&mut p,crate::interrupt::Event{vector:6,error_code:None,return_eip:fault_eip,software:false,cr2:None})};
                    match delivered{
                        Ok(())=>{
                            exception_count+=1;if exceptions.len()<64{exceptions.push(site);}
                            execution_steps+=1;completed+=1;
                            *instructions.entry("#UD (vector 06h)".into()).or_insert(0)+=1;
                            continue;
                        },
                        Err(message)=>break Stop::Fault(format!("{message}: {detail}")),
                    }
                }
                break if detail.starts_with("fetch outside loaded image"){Stop::Boundary(detail)}else{Stop::MissingEncoding{key:opcode_key(&site_bytes(&p)),detail}};
            }
        };
        // The decoder treats ports as an open bus (for SingleStepTests); Dine
        // answers its device ports itself in ports::io, so any port access
        // that reaches here (a prefixed IN/OUT, INS or OUTS) is not modelled.
        if is_port_access(&decoded.label){break Stop::Service(format!("{} at {:04x}:{:04x}: this port access is not modelled in Dine",decoded.label,p.selectors[1],p.cpu.eip));}
        let old_ip=p.cpu.eip;let old_count=p.cpu.regs[1];let mut repeated_elements=0usize;
        let result=match &decoded.operation{
            Operation::Pil{program,dst,src,flow,address}=>{
                if mode==crate::precompiled::Mode::Required && decoded.native().is_none(){
                    break Stop::Service(format!("native form required for {} at {:04x}:{:08x}; interpreter fallback refused",decoded.label,p.selectors[1],p.cpu.eip));
                }
                let before=(p.selectors[1],p.cpu.eip,p.image.msw,p.image.real_mode,p.cpu.eflags&0x20000!=0);
                let mut machine=p.image.segment_state();
                // One instruction, or one element of a repeated string
                // instruction (REP leaves EIP on itself until it is done).
                macro_rules! element{()=>{{
                    let native=if let Some(b)=backend.as_deref_mut(){
                        if b.may_execute(&p.image,&p.ram,p.cpu.eip){
                            lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
                            b.execute(&p.image,&decoded,&mut p.cpu,&mut p.ram,&mut machine)
                        }else{None}
                    }else{None};
                    let native=match native{Some(result)=>Some(result),None=>precompiled_step(mode,&decoded,&mut p,&mut machine,&mut lazy)};
                    match native{Some(result)=>result,None=>{let _span=crate::profile::span("pil_execute");if let Some(b)=backend.as_deref_mut(){b.reference_instruction(&p.image,&p.ram,old_ip,&decoded);}let result=super::execute_machine_lazy(program,&mut p.cpu,*dst,*src,*flow,&mut p.ram,*address,&mut machine,&mut lazy).map(|_|());if result.is_ok()&&(!program.partial||p.cpu.eip!=old_ip){p.blocks.interpreted_instructions+=1;if let Some(b)=backend.as_deref_mut(){b.reference_retired();}}result}}
                }}}
                let shadowed=machine.ss_shadow!=0||machine.sti_shadow!=0;
                let mut result=element!();
                // Further elements of the same REP run here, without a trip
                // round the DOS loop each: up to the next timer poll and the
                // budget, so interrupts and host events are still seen at
                // the same step counts. A string element raises no event
                // the loop looks at; a fault ends the batch where it was.
                if !stepping&&program.partial&&result.is_ok()&&p.cpu.eip==old_ip&&!shadowed&&!p.rom_mode&&!history_enabled&&!watched{
                    let limit=(budget-execution_steps-1).min(255-execution_steps%256);
                    if backend.is_none()&&mode==crate::precompiled::Mode::On&&p.cpu.eflags&0x400==0
                        &&matches!(program.tokens.first(),Some(crate::Token::ReadGpr(_,1,32)))
                    {
                        let kind=match decoded.label.as_str(){
                            "REP STOSB"=>Some((false,1usize)),"REP STOSW"=>Some((false,2)),"REP STOSD"=>Some((false,4)),
                            "REP MOVSB"=>Some((true,1)),"REP MOVSW"=>Some((true,2)),"REP MOVSD"=>Some((true,4)),
                            _=>None,
                        };
                        if let Some((is_movs,eb))=kind{
                            let es=machine.segments[0];
                            let es_ok=matches!(es.access,crate::address::SegmentAccess::Data{writable:true,expand_down:false,..});
                            let src_seg=if is_movs{program.tokens.iter().find_map(|t|match t{crate::Token::LoadSegment(_,_,_,seg)=>Some(*seg),_=>None})}else{None};
                            let src_ok=!is_movs||src_seg.is_some_and(|s|matches!(machine.segments[s].access,
                                crate::address::SegmentAccess::Data{expand_down:false,..}|crate::address::SegmentAccess::Code{readable:true,..}));
                            if es_ok&&src_ok{
                                let bulk_limit=(budget-execution_steps-1).min(16_384);
                                while repeated_elements<bulk_limit&&p.cpu.regs[1]>1{
                                    let ecx=p.cpu.regs[1];
                                    let edi=p.cpu.regs[7];
                                    let es_lim=(u64::from(es.limit)+1).saturating_sub(u64::from(edi));
                                    let Some(dst_lin)=es.base.checked_add(edi) else{break;};
                                    let dst_no_wrap=0x1_0000_0000u64-u64::from(dst_lin);
                                    let mut avail=(es_lim.min(dst_no_wrap)/(eb as u64))
                                        .min(u64::from(ecx-1))
                                        .min((bulk_limit-repeated_elements)as u64) as usize;
                                    let done=if is_movs{
                                        let sc=machine.segments[src_seg.unwrap()];
                                        let esi=p.cpu.regs[6];
                                        let s_lim=(u64::from(sc.limit)+1).saturating_sub(u64::from(esi));
                                        let Some(src_lin)=sc.base.checked_add(esi) else{break;};
                                        let src_no_wrap=0x1_0000_0000u64-u64::from(src_lin);
                                        avail=avail.min((s_lim.min(src_no_wrap)/(eb as u64))as usize);
                                        p.ram.bulk_movs(dst_lin,src_lin,eb,avail)
                                    }else{
                                        p.ram.bulk_stos(dst_lin,eb,p.cpu.regs[0],avail)
                                    };
                                    if done==0{break;}
                                    let delta=(done*eb)as u32;
                                    p.cpu.regs[1]=ecx.wrapping_sub(done as u32);
                                    p.cpu.regs[7]=edi.wrapping_add(delta);
                                    if is_movs{p.cpu.regs[6]=p.cpu.regs[6].wrapping_add(delta);}
                                    repeated_elements+=done;
                                }
                            }
                        }
                    }
                    while repeated_elements<limit{
                        let r=element!();
                        if r.is_err(){result=r;break;}
                        repeated_elements+=1;
                        if p.cpu.eip!=old_ip{break;}
                    }
                }
                p.image.set_segment_state(machine);p.selectors=machine.selectors;note_step_transition(&mut p,before);result
            },
            Operation::Halt if stepping=>{
                // The pending #DB wakes HLT even when maskable IRQs are off.
                p.cpu.eip=p.cpu.eip.wrapping_add(decoded.length)&0xffff;
                p.image.retired();
                completed+=1;execution_steps+=1;
                debug_after_step!();
                continue;
            },
            Operation::Halt if p.cpu.eflags&0x200!=0=>{
                // With IF=1 the timer or another hardware interrupt ends HLT.
                // Under the host clock with an enabled RTC, guest IRQ0 handler
                // or protected-mode IDT, sleep until a real IRQ arrives instead of
                // manufacturing synthetic timer ticks on every HLT.
                lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
                let protected=!p.image.real_mode&&!p.image.segment_state().v86();
                let program_irq=!p.rom_mode&&p.clock_offset.is_some()
                    &&(protected||p.rtc.status_b()&0x70!=0||vectors::answered(&p,p.speaker.pic.timer_vector())==Ok(false));
                p.cpu.eip=if protected{p.cpu.eip.wrapping_add(decoded.length)}else{(p.cpu.eip+decoded.length)&0xffff};
                p.image.retired();
                if program_irq{
                    p.halted=true;
                }else{
                    p.timer_ticks=(p.timer_ticks+1)%TICKS_PER_DAY;
                }
                completed+=1;execution_steps+=1;*instructions.entry("HLT (idle tick)".into()).or_insert(0)+=1;continue;
            },
            Operation::Halt=>break Stop::Monitor("HLT with IF=0 never resumes; monitor stop is not DOS process termination".into()),
            Operation::Interrupt{vector,overflow,next}=>{
                lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
                // Virtual-8086 mode delivers through the IDT too, with a 16-bit IP.
                let vector=*vector;let protected=!p.image.real_mode;
                let next=if protected&&!p.image.segment_state().v86(){*next}else{*next&0xffff};
                let label=decoded.label.split_whitespace().next().unwrap_or("INT").to_string();
                if *overflow&&p.cpu.eflags&0x800==0{
                    // INTO with OF=0 does nothing.
                    p.cpu.eip=next;p.image.retired();completed+=1;execution_steps+=1;
                    *instructions.entry(label).or_insert(0)+=1;continue;
                }
                if protected{
                    match vectors::deliver_protected(&mut p,crate::interrupt::Event::software(vector,next)){
                        Ok(())=>{completed+=1;execution_steps+=1;*instructions.entry(label).or_insert(0)+=1;continue;},
                        Err(message)=>break Stop::Fault(message),
                    }
                }
                match vectors::answered(&p,vector){
                    Ok(false)=>match vectors::deliver_fault(&mut p,vector,next){
                        Ok(())=>{completed+=1;execution_steps+=1;*instructions.entry(label).or_insert(0)+=1;continue;},
                        Err(message)=>break Stop::Fault(message),
                    },
                    Ok(true)=>break Stop::Service(format!("{} with no program handler for INT {vector:02x}h",decoded.label)),
                    Err(message)=>break Stop::Service(message),
                }
            },
            Operation::Cpuid{next}=>{
                let next=if !p.image.real_mode&&!p.image.segment_state().v86(){*next}else{*next&0xffff};
                let leaf=p.cpu.regs[0];
                let subleaf=p.cpu.regs[1];
                let is_686=p.image.cpu_model.is_686();
                match leaf{
                    0=>{
                        p.cpu.regs[0]=if is_686{0x15}else{1};
                        p.cpu.regs[3]=0x756e_6547;p.cpu.regs[2]=0x4965_6e69;p.cpu.regs[1]=0x6c65_746e;
                    },
                    1=>{
                        let (sig,extra)=if is_686{
                            let mmx=if p.fpu.available(){1u32<<23}else{0};
                            (0x0000_0611,(1u32<<15)|mmx)
                        }else{(0x0000_052c,0)};
                        p.cpu.regs[0]=sig;p.cpu.regs[3]=0;p.cpu.regs[1]=0;p.cpu.regs[2]=0x0000_0130|extra|u32::from(p.fpu.available());
                    },
                    2 if is_686=>{
                        // One CPUID round, with all cache/TLB descriptor slots unused.
                        // A zero count underflows guest loops that decrement after reading.
                        p.cpu.regs[0]=1;p.cpu.regs[3]=0;p.cpu.regs[1]=0;p.cpu.regs[2]=0;
                    },
                    7 if is_686&&subleaf==0=>{
                        p.cpu.regs[0]=0;p.cpu.regs[3]=1u32<<1;p.cpu.regs[1]=0;p.cpu.regs[2]=0;
                    },
                    0x15 if is_686=>{
                        p.cpu.regs[0]=crate::pc::ports::TSC_RATIO_DENOMINATOR;
                        p.cpu.regs[3]=crate::pc::ports::TSC_RATIO_NUMERATOR;
                        p.cpu.regs[1]=crate::pc::ports::TSC_CRYSTAL_HZ;
                        p.cpu.regs[2]=0;
                    },
                    0x8000_0000 if is_686=>{
                        p.cpu.regs[0]=0x8000_0007;p.cpu.regs[3]=0;p.cpu.regs[1]=0;p.cpu.regs[2]=0;
                    },
                    0x8000_0007 if is_686=>{
                        p.cpu.regs[0]=0;p.cpu.regs[3]=0;p.cpu.regs[1]=0;p.cpu.regs[2]=1u32<<8;
                    },
                    _=>{p.cpu.regs[0]=0;p.cpu.regs[3]=0;p.cpu.regs[1]=0;p.cpu.regs[2]=0;},
                }
                p.cpu.eip=next;p.image.retired();completed+=1;execution_steps+=1;
                debug_after_step!();
                *instructions.entry("CPUID".into()).or_insert(0)+=1;continue;
            },
            Operation::Rdtsc{next}=>{
                let next=if !p.image.real_mode&&!p.image.segment_state().v86(){*next}else{*next&0xffff};
                let tsc=p.speaker.tsc_read(p.clock_offset,true);
                p.cpu.regs[0]=tsc as u32;p.cpu.regs[2]=(tsc>>32)as u32;
                p.cpu.eip=next;p.image.retired();completed+=1;execution_steps+=1;
                debug_after_step!();
                *instructions.entry("RDTSC".into()).or_insert(0)+=1;continue;
            },
            Operation::Rdmsr{next}=>{
                if !p.image.real_mode&&p.image.segment_state().cpl()!=0{
                    Err(super::flow::ExecError::GeneralProtection{eip:old_ip,error_code:0})
                }else{
                    let next=if !p.image.real_mode&&!p.image.segment_state().v86(){*next}else{*next&0xffff};
                    let val=match p.cpu.regs[1]{
                        0x0000_0000|0x0000_0001=>Ok((0u32,0u32)),
                        0x0000_0010=>{
                            let tsc=p.speaker.tsc_read(p.clock_offset,false);
                            Ok((tsc as u32,(tsc>>32)as u32))
                        },
                        0x0000_003b if p.image.cpu_model.is_686()=>{
                            let v=p.speaker.tsc_adjust_read();
                            Ok((v as u32,(v>>32)as u32))
                        },
                        0x0000_008b if p.image.cpu_model.is_686()=>Ok((0u32,0u32)),
                        _=>Err(super::flow::ExecError::GeneralProtection{eip:old_ip,error_code:0}),
                    };
                    match val{
                        Ok((lo,hi))=>{
                            p.cpu.regs[0]=lo;p.cpu.regs[2]=hi;
                            p.cpu.eip=next;p.image.retired();completed+=1;execution_steps+=1;
                            debug_after_step!();
                            *instructions.entry("RDMSR".into()).or_insert(0)+=1;continue;
                        },
                        Err(e)=>Err(e),
                    }
                }
            },
            Operation::Wrmsr{next}=>{
                if !p.image.real_mode&&p.image.segment_state().cpl()!=0{
                    Err(super::flow::ExecError::GeneralProtection{eip:old_ip,error_code:0})
                }else{
                    let next=if !p.image.real_mode&&!p.image.segment_state().v86(){*next}else{*next&0xffff};
                    let res=match p.cpu.regs[1]{
                        0x0000_0000|0x0000_0001=>Ok(()),
                        0x0000_0010=>{
                            p.speaker.tsc_write(p.clock_offset,(u64::from(p.cpu.regs[2])<<32)|u64::from(p.cpu.regs[0]));
                            Ok(())
                        },
                        0x0000_003b if p.image.cpu_model.is_686()=>{
                            p.speaker.tsc_adjust_write(p.clock_offset,(u64::from(p.cpu.regs[2])<<32)|u64::from(p.cpu.regs[0]));
                            Ok(())
                        },
                        0x0000_008b if p.image.cpu_model.is_686()=>Ok(()),
                        _=>Err(super::flow::ExecError::GeneralProtection{eip:old_ip,error_code:0}),
                    };
                    match res{
                        Ok(())=>{
                            p.cpu.eip=next;p.image.retired();completed+=1;execution_steps+=1;
                            debug_after_step!();
                            *instructions.entry("WRMSR".into()).or_insert(0)+=1;continue;
                        },
                        Err(e)=>Err(e),
                    }
                }
            },
            _=>break Stop::Monitor("monitor-port I/O is outside the DOS probe shim".into()),
        };
        // Elements a REP batch completed before its last one (or its fault).
        execution_steps+=repeated_elements;pil_steps+=repeated_elements;
        if let Err(e)=result{
            match exception(&mut p,&e,&mut lazy){
                Some(Ok(site))=>{exception_count+=1;*instructions.entry(format!("{} (vector {:02x}h)",crate::interrupt::name(site.vector),site.vector)).or_insert(0)+=1;if exceptions.len()<64{exceptions.push(site);}execution_steps+=1;continue;},
                Some(Err(message))=>break Stop::Fault(message),
                None=>break Stop::Fault(format!("{e:?}")),
            }
        }
        execution_steps+=1;pil_steps+=1;
        let repeated=matches!(&decoded.operation,Operation::Pil{program,..}if program.partial);
        let partial=repeated&&p.cpu.eip==old_ip;
        debug_after_step!();
        if collect_mnemonic_mix&&repeated&&p.cpu.regs[1]!=old_count{*instructions.entry(format!("{} elements",decoded.label)).or_insert(0)+=1+repeated_elements;}
        if !partial{
            completed+=1;
            if collect_mnemonic_mix{
                let key=if repeated{decoded.label.as_str()}else{decoded.label.split_whitespace().next().unwrap_or("?")};
                if let Some(count)=instructions.get_mut(key){*count+=1;}else{instructions.insert(key.to_string(),1);}
            }
        }

    };
    lazy.flush(&mut p.cpu.eflags,&mut p.cpu.undefined_flags);
    if native_block_count>0{*instructions.entry("native block instructions".into()).or_insert(0)+=native_block_count;}
    p.blocks.report(&mut instructions);
    let stop_bytes=site_bytes(&p);let linear=p.image.segments[SegmentRegister::Cs.index()].base.checked_add(p.cpu.eip);
    let file_offset=linear.and_then(|a|a.checked_sub(p.dos.module_base)).filter(|n|(*n as usize)<p.dos.module_bytes).map(|n|n as usize+p.dos.header_bytes);
    // Front ends read video memory and the BIOS data area between runs at
    // their physical addresses, as the display hardware does.
    p.ram.host_access();
    Ok(Probe{ps2_irq12,com1_irq4,exceptions,exception_count,loaded:p,stop,completed,pil_steps,dos_calls,output:output.bytes().to_vec(),instructions,stop_bytes,file_offset})
}
fn ranked(counts:&BTreeMap<String,usize>)->Vec<(&String,&usize)>{let mut v:Vec<_>=counts.iter().collect();v.sort_by(|a,b|b.1.cmp(a.1).then(a.0.cmp(b.0)));v}
pub fn report(paths:&[String],budget:usize)->Result<String,String>{
    if paths.is_empty()||paths.len()>256{return Err("DOS probe accepts 1..256 file paths".into());}
    if !(1..=MAX_STEPS).contains(&budget){return Err("DOS step budget must be 1..1000000".into());}
    let mut report=format!("DOS executable probe v{}; step budget={} per program: concrete PIL interpreter plus minimal host DOS-call shim.\nSHIM PROFILE version6.22, OEM FF, serial0, no ROM; 80387 unavailable (no coprocessor installed); PSP:0040 supplies AH30 and AH33/06 version; default drive A: (empty, read-only; images and host folders become drives only in --dos-session); country 001 (358 Finland on request in --dos-session), code page 437; AH67 moves the handle table to an AH48 block when it grows; AH52 list of lists at 0070:0026 (first MCB, 40-entry SFT, NUL device; no drives, DPB or CDS); AH34 InDOS at 0070:0001; Ctrl-C/Ctrl-Break at a DOS break check echoes ^C and calls INT 23h (default handler at 0070:0074 ends the program); INT1A/AH00 advances deterministic tick counter; PSP:002C environment with COMSPEC and the program path; INT21/AH3D validates DS:DX and returns file-not-found except for the program's own file, which opens read-only for AH3F/AH42; INT21/AH3E tracks open PSP handles 0..4; INT21/AH40 writes CON handles 0..2; INT21/AH31 ends the run as a TSR exit; date 1980-01-01 (no clock driver); first-fit allocation only; FFh read-only bus C000-C7FF and F000-FFFF (C800-EFFF too without XMS) with PC/AT model byte FCh and BIOS date 01/01/89 at F000:FFF5; vectors Dine answers start at entries at F000:F000+3n (a private HLT, n, IRET), caught by address, and INT n through a vector a program changed runs its handler; HLT with IF=1 idles one timer tick; PIT channel 0 latch reads 0 (time moves a tick at a time); NUL device; 16 MiB physical RAM (15 MiB extended: AX E801/E820 and CMOS; INT15 AH87 block move); XMS 3.0 driver at 0070:03D0 (INT2F 4300h/4310h; 48 handles, HMA; INT15 AH88 then reports 0 KiB; PIL_XMS=off removes it) and DOS=UMB: C800-EFFF upper memory behind a system MCB at 9FFF, linked by AX=5803h; no LFN API; INT2F installation checks find no PRINT, ASSIGN, APPEND, redirector, Windows, DPMI or ANSI.SYS; colour VGA INT10 (AH10 palette/DAC, AX1130 8x8 font, AH12 BL10, AH1A; 16-colour planar modes 0D/0E/10/12; VBE 2.0 SVGA with 4 MiB banked + LFB); INT33 reset finds no mouse driver; no serial port (COM1 only in --dos-session); CMOS at ports 70h/71h reads as an AT with 640K conventional and 15 MiB extended memory and no disks, its clock as AH2A/AH2C; MZ programs load whole 512-byte pages, as DOS does. Not a running DOS kernel.\n",env!("CARGO_PKG_VERSION"),budget);
    let mut inputs:Vec<(String,Result<Vec<u8>,String>)>=Vec::new();
    let mut fingerprints:BTreeMap<u64,Vec<Vec<u8>>>=BTreeMap::new();
    for path in paths{
        if let Some((container,inner))=super::containers::split_container_path(path){
            match super::containers::read_entry(Path::new(container),inner){
                Ok(bytes)=>inputs.push((path.clone(),Ok(bytes))),
                Err(e)=>inputs.push((path.clone(),Err(e))),
            }continue;
        }
        match super::containers::open(Path::new(path)){
        Ok(Some(archive))=>{
            let mut candidates=0;let mut added=0;
            for note in archive.notes{writeln!(report,"CONTAINER NOTE {path}: {note}").unwrap();}
            for e in archive.files{if !super::containers::executable(&e.path){continue;}candidates+=1;
                use std::hash::{Hash,Hasher};let mut h=std::collections::hash_map::DefaultHasher::new();e.bytes.hash(&mut h);
                let bucket=fingerprints.entry(h.finish()).or_default();if bucket.iter().any(|b|b==&e.bytes){continue;}bucket.push(e.bytes.clone());
                inputs.push((format!("{path}::{}",e.path),Ok(e.bytes)));added+=1;
                if inputs.len()>256{return Err("more than256 unique container executables;extract and select a smaller corpus".into());}
            }
            writeln!(report,"CONTAINER {path}: candidates={candidates} added_unique={added}").unwrap();
        },
        Ok(None)=>inputs.push((path.clone(),read_file(Path::new(path)))),
        Err(e)=>inputs.push((path.clone(),Err(e))),
    }}
    if inputs.len()>256{return Err("probe input count exceeds256 after container expansion".into());}
    let total=inputs.len();

    let(mut exited,mut imported)=(0,0);let mut blockers=BTreeMap::new();let mut mix=BTreeMap::new();
    for(path,bytes)in inputs{
        writeln!(report,"\nFILE {path}").unwrap();
        let p=match bytes.and_then(|b|load(&b,&path)){
            Ok(p)=>p,Err(e)=>{writeln!(report,"IMPORT ERROR: {e}").unwrap();continue;}
        };imported+=1;
        writeln!(report,"IMPORT {:?}: module={} bytes header={} relocations={} trailing={} PSP={PSP:04x} allocation_end={:05x}",p.dos.format,p.dos.module_bytes,p.dos.header_bytes,p.dos.relocations,p.dos.trailing_bytes,p.dos.allocated_end).unwrap();
        writeln!(report,"ENTRY CS:IP={:04x}:{:04x} DS={:04x} ES={:04x} SS:SP={:04x}:{:04x}",p.selectors[1],p.cpu.eip,p.selectors[3],p.selectors[0],p.selectors[2],p.cpu.regs[4]).unwrap();
        let result=run(p,budget)?;
        if matches!(result.stop,Stop::Exit(_)){exited+=1;}
        if let Stop::MissingEncoding{key,..}=&result.stop{*blockers.entry(key.clone()).or_insert(0)+=1;}
        for(k,n)in &result.instructions{*mix.entry(k.clone()).or_insert(0)+=n;}
        writeln!(report,"STOP {:?}; CS:IP={:04x}:{:04x}; file_offset={:?}; bytes={}",result.stop,result.loaded.selectors[1],result.loaded.cpu.eip,result.file_offset,result.stop_bytes.iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join(" ")).unwrap();
        if let Some(paragraphs)=result.loaded.dos.resident{writeln!(report,"RESIDENT INT21/AH31 kept {paragraphs} paragraphs; no resident code runs after this probe stop").unwrap();}
        writeln!(report,"completed={} PIL={} DOS_calls={} EAX={:08x} ESP={:08x}",result.completed,result.pil_steps,result.dos_calls,result.loaded.cpu.regs[0],result.loaded.cpu.regs[4]).unwrap();
        writeln!(report,"OUTPUT (escaped bytes): {}",result.output.iter().map(|b|std::ascii::escape_default(*b).map(char::from).collect::<String>()).collect::<String>()).unwrap();
    }
    writeln!(report,"\nSUMMARY imported={imported}/{} exited={exited}; first missing-encoding blockers (program count):",total).unwrap();
    if blockers.is_empty(){report.push_str("none encountered on executed paths\n");}
    for(k,n)in ranked(&blockers){writeln!(report,"{n} {k}").unwrap();}
    report.push_str("Reached instruction mix (retired instructions; REP elements and DOS bridges listed separately):\n");
    for(k,n)in ranked(&mix).into_iter().take(20){writeln!(report,"{n} {k}").unwrap();}
    report.push_str("Budget counts execution steps (including REP elements);completed counts fully retired instructions.\nStops at the first blocker per program; no skipping unknown bytes or static scanning of data. This is not whole-program coverage or a full DOS/BIOS implementation.\n");
    Ok(report)
}

#[cfg(any(test, feature = "development"))]
pub fn run_rom(rom_path: &Path, budget: usize) -> Result<Probe, String> {
    if !rom_path.exists() {
        return Err(format!("ROM file not found: {}", rom_path.display()));
    }
    let rom_data = std::fs::read(rom_path).map_err(|e| format!("failed to read ROM: {e}"))?;
    // A 64 KB ROM sits at F0000h; a 128 KB one at
    // E0000h, its upper half at F0000h as before. Both end at FFFFFh, so the
    // reset vector stays at F000:FFF0.
    if rom_data.len() != 0x10000 && rom_data.len() != 0x20000 {
        return Err(format!("ROM image size must be exactly 64 KB or 128 KB (got {} bytes)", rom_data.len()));
    }
    let rom_base = 0x100000 - rom_data.len() as u32;
    let mut p = load(&[0x90], "ROM")?;
    let mut ram = Ram::new(0x100000);
    ram.write_bytes(rom_base, &rom_data).map_err(|e| format!("ROM write failed: {e:?}"))?;
    ram.protect(rom_base,rom_data.len()).map_err(|e|format!("ROM protection: {e:?}"))?;
    p.ram = ram;
    p.rom_mode = true;
    p.blocks.rom = true;
    p.cpu.regs = [0;8];
    p.image.system = [(0,0);SYSTEM_RANGES];
    p.image.fetch_base = 0;
    p.image.start = 0;
    p.image.end = 0x100000;
    let selectors = [0x0000, 0xF000, 0x0000, 0x0000, 0x0000, 0x0000];
    p.selectors = selectors;
    p.image.selectors = selectors;
    p.image.segments = selectors.map(SegmentCache::real_mode);
    p.cpu.eip = 0xFFF0;
    p.cpu.eflags = 0x0002;
    println!("Starting {} execution at F000:FFF0...", rom_path.display());
    run(p, budget)
}

#[cfg(any(test, feature = "development"))]
pub fn format_rom_report(result: &Probe) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    writeln!(out, "\n=== ROM EXECUTION REPORT ===").unwrap();
    writeln!(out, "Stop reason: {:?}", result.stop).unwrap();
    writeln!(out, "Executed instructions: {}", result.completed).unwrap();
    writeln!(out, "PIL steps:           {}", result.pil_steps).unwrap();
    writeln!(out, "Final CS:IP:       {:04X}:{:04X}", result.loaded.selectors[1], result.loaded.cpu.eip).unwrap();
    writeln!(out, "Next bytes:        {}", result.stop_bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")).unwrap();
    writeln!(out, "Registers:             EAX={:08X} EBX={:08X} ECX={:08X} EDX={:08X} ESP={:08X} EBP={:08X}",
        result.loaded.cpu.regs[0], result.loaded.cpu.regs[3], result.loaded.cpu.regs[1],
        result.loaded.cpu.regs[2], result.loaded.cpu.regs[4], result.loaded.cpu.regs[5]).unwrap();
    for site in &result.exceptions{
        writeln!(out,"Exception #{:02X} at {:04X}:{:04X}: {}",site.vector,site.cs,site.eip,site.detail).unwrap();
        writeln!(out,"  {}",site.diagnostic).unwrap();
    }
    if result.exception_count>result.exceptions.len(){writeln!(out,"{} additional exceptions omitted",result.exception_count-result.exceptions.len()).unwrap();}
    writeln!(out, "\nExecuted instruction types:").unwrap();
    for (opcode, count) in &result.instructions {
        writeln!(out, "  {:20} : {}", opcode, count).unwrap();
    }
    out
}

#[cfg(test)]
#[path="../tests/unit/dos.rs"]
mod tests;

#[cfg(test)]
#[path="../tests/unit/dos_backend.rs"]
mod backend_tests;

#[cfg(test)]
#[path="../tests/unit/dos_vbe.rs"]
mod vbe_tests;

/// IN, OUT, INS and OUTS labels as the decoder writes them.
fn is_port_access(label:&str)->bool{
    let name=label.strip_prefix("REP ").unwrap_or(label);
    name.starts_with("IN ")||name.starts_with("OUT ")||name.starts_with("INS")||name.starts_with("OUTS")
}

/// Device poll stride in execution steps: deterministic 256 without a host clock,
/// 512 while audio DMA is active, and 4096 during normal host-clock execution.
#[inline]
fn poll_stride(host_clock:bool,audio_dma_active:bool)->usize{
    if !host_clock{256}else if audio_dma_active{512}else{4096}
}

#[cfg(test)]
mod poll_stride_tests{
    #[test]
    fn adaptive_poll_stride_respects_clock_and_audio_dma(){
        assert_eq!(super::poll_stride(false,false),256);
        assert_eq!(super::poll_stride(false,true),256);
        assert_eq!(super::poll_stride(true,true),512);
        assert_eq!(super::poll_stride(true,false),4096);
    }
}
