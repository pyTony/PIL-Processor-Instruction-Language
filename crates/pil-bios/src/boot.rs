//! BIOS POST and disk-sector bootstrap, independent of Dine's DOS.
use super::*;
use pil_cpu::Cpu;
use pil_cpu::guest::{Image,SYSTEM_RANGES};
use pil_pc::disks::Disk;

/// Minimum, default, and maximum physical RAM sizes in MiB.
pub const MIN_RAM_MB:u32=2;
pub const DEFAULT_RAM_MB:u32=16;
pub const MAX_RAM_MB:u32=1024;
/// Default physical RAM installed in a PC session (16 MiB).
pub const DEFAULT_RAM:usize=(DEFAULT_RAM_MB as usize)*1024*1024;

/// Parse a physical RAM size in MiB (`2..=1024`, optional `M`, `MB` or `MiB` suffix).
pub fn parse_ram_mb(text:&str)->Result<u32,String>{
    let trimmed=text.trim();
    let lower=trimmed.to_ascii_lowercase();
    let digits=lower.strip_suffix("mib")
        .or_else(||lower.strip_suffix("mb"))
        .or_else(||lower.strip_suffix('m'))
        .unwrap_or(&lower)
        .trim();
    let mb=(!digits.is_empty()&&digits.bytes().all(|b|b.is_ascii_digit()))
        .then(||digits.parse::<u32>().ok())
        .flatten()
        .filter(|v|(MIN_RAM_MB..=MAX_RAM_MB).contains(v))
        .ok_or_else(||format!("RAM size {text:?} must be {MIN_RAM_MB}..={MAX_RAM_MB} MiB (e.g. 16, 64 or 64M)"))?;
    Ok(mb)
}

/// Vectors the BIOS itself serves after POST: timer and keyboard IRQs,
/// video, equipment, memory size, disk, serial, system services, keyboard,
/// printer, boot failure, bootstrap, clock, Ctrl-Break and the user timer hook.
pub const BIOS:[u8;15]=[0x08,0x09,0x10,0x11,0x12,0x13,0x14,0x15,0x16,0x17,0x18,0x19,0x1a,0x1b,0x1c];

/// Vectors a BIOS points at a bare IRET: the CPU exceptions 00h-07h, the
/// master PIC's IRQs 2-7 (0Ah-0Fh), reserved vectors 68h-6Fh, and
/// otherwise unused slave vectors. POST overrides 70h, 76h and 77h with
/// RTC and IDE handlers that acknowledge the PIC. User/EMS
/// vectors 60h-67h remain 0000:0000.
pub fn dummy(n:u8)->bool{n<8||(0x0a..=0x0f).contains(&n)||(0x68..=0x77).contains(&n)}

/// Real ROM handlers for the RTC and both IDE channels. Install even when a
/// drive is absent, since media may be attached after POST.
fn post_slave_vector(n:u8)->Option<u32>{
    let offset=match n{
        0x70=>vectors::RTC_IRQ_OFFSET,
        0x76=>vectors::DISK_IRQ_OFFSET,
        0x77=>vectors::IRQ_SLAVE_OFFSET,
        _=>return None,
    };
    Some(0xf000_0000|u32::from(offset))
}

/// Give a machine that did not boot (Dine's DOS) a fixed disk: INT 13h, the
/// AT controller, the parameter table and the BIOS data area see it as on a
/// booted machine. The next free fixed unit (80h, then 81h) is used.
pub fn attach_fixed_disk<F>(p:&mut Machine<F>,disk:Disk)->Result<(),String>{
    let unit=u8::try_from(p.disks.fixed_count()).map_err(|_|"too many fixed disks")?;
    if unit>=2{return Err("the AT controller takes two fixed disks".into());}
    p.disks.attach(0x80+unit,disk)?;
    disk::install_fixed_table(p)?;
    if !p.booted{vectors::hook_disk_irq(p)?;}
    Ok(())
}

/// Attach BIOS drives, clear conventional memory above the BDA, set POST IVT
/// vectors, parameter tables and equipment word, and read sector 0 (or the El
/// Torito boot image on drive E0h) to 0000:7C00.
pub fn setup_boot<F>(p:&mut Machine<F>,floppy:Option<(u8,Disk)>,fixed:Vec<Disk>,drive:u8)->Result<(),String>{
    setup_boot_with_cdrom(p,floppy,fixed,None,drive)
}
pub fn setup_boot_with_cdrom<F>(p:&mut Machine<F>,floppy:Option<(u8,Disk)>,fixed:Vec<Disk>,cdrom:Option<Disk>,drive:u8)->Result<(),String>{
    if let Some((at,disk))=floppy{p.disks.attach(at,disk)?;}
    for(unit,disk)in fixed.into_iter().enumerate(){p.disks.attach(0x80+unit as u8,disk)?;}
    if let Some(cd)=cdrom{
        if drive==0xe0{
            if let Some(boot_floppy)=cd.boot_floppy()?{
                if p.disks.has_floppy(0){return Err("El Torito floppy boot requires drive A:".into());}
                p.disks.attach(0,boot_floppy)?;
            }
        }
        p.disks.attach(0xe0,cd)?;
    }
    if p.disks.fixed().is_some() || p.disks.cdrom.is_some() {
        p.ata.enable_secondary();
    }
    p.booted=true;
    p.ram.enable_pc_high_pci_reads();
    p.vga.free=true;
    pil_pc::vga_regs::leave_packed_mode(p);
    p.ram.write_bytes(0x500,&vec![0;0xa0000-0x500]).map_err(|e|format!("clearing conventional memory: {e:?}"))?;
    for n in 0..=255u8{
        // A bare IRET at an IDE vector leaves IRQ2 and the slave IRQ in service.
        let vector=if let Some(vector)=post_slave_vector(n){vector}else if BIOS.contains(&n){vectors::entry(n)}else if dummy(n){vectors::entry(n)+2}else{
            if matches!(n,0x1d|0x1f|0x43){continue;}
            0
        };
        p.ram.store(u32::from(n)*4,MemWidth::Dword,vector).map_err(|e|format!("INT {n:02x}h vector: {e:?}"))?;
    }
    disk::install_table(p)?;
    disk::install_fixed_table(p)?;
    pil_pc::serial::attach(p)?;
    let floppies=p.disks.floppies();
    let equipment=p.ram.load(0x410,MemWidth::Word).map_err(|e|format!("BIOS equipment read: {e:?}"))? as u16;
    let equipment=(equipment&!0x00c1)|if floppies>0{1|((floppies-1)&3)<<6}else{0};
    p.ram.store(0x410,MemWidth::Word,u32::from(equipment)).map_err(|e|format!("BIOS equipment write: {e:?}"))?;
    p.ram.store(0x413,MemWidth::Word,0x0280).map_err(|e|format!("BIOS base memory write: {e:?}"))?;
    p.image.fetch_base=0;p.image.start=0;p.image.end=p.ram.bytes().len() as u32;
    disk::load_boot_sector(p,drive)
}

/// Re-run PC/AT POST and bootstrap the active drive when execution reaches the
/// BIOS reset vector (`F000:FFF0` -> `F000:E05B`). Attached disks, host clock
/// offset, NIC and FPU/serial mouse configuration persist across the reset.
pub fn reset<F>(p:&mut Machine<F>)->Result<(),String>{
    if !p.booted{return Err("BIOS reset requires a booted machine".into());}
    let fpu_present=p.fpu.available();
    let serial_mouse=p.com1.as_ref().is_some_and(|s|s.mouse);
    p.ram.host_access();
    p.ram.set_a20_enabled(false);
    p.ram.set_planar(None);
    p.vga=pil_pc::vga::Vga::default();
    p.vga.free=true;
    pil_pc::vga_regs::leave_packed_mode(p);
    p.ram.write_bytes(0x400,&vec![0;0xa0000-0x400]).map_err(|e|format!("clearing conventional memory: {e:?}"))?;
    console::initialize(&mut p.ram)?;
    p.ram.store(0x410,MemWidth::Word,0x0025).map_err(|e|format!("BIOS equipment init: {e:?}"))?;
    p.ram.store(0x460,MemWidth::Word,0x0607).map_err(|e|format!("BIOS cursor init: {e:?}"))?;
    p.ram.store(0x413,MemWidth::Word,0x0280).map_err(|e|format!("BIOS base memory write: {e:?}"))?;
    for n in 0..=255u8{
        let vector=match n{
            0x1f=>console::graphics_text::UPPER_FONT,
            0x43=>0xf000_0000|(console::graphics_text::FONT&0xffff),
            _ if post_slave_vector(n).is_some()=>post_slave_vector(n).unwrap(),
            _ if BIOS.contains(&n)=>vectors::entry(n),
            _ if dummy(n)=>vectors::entry(n)+2,
            _=>0,
        };
        p.ram.store(u32::from(n)*4,MemWidth::Dword,vector).map_err(|e|format!("INT {n:02x}h vector: {e:?}"))?;
    }
    disk::install_table(p)?;
    disk::install_fixed_table(p)?;
    pil_pc::serial::attach(p)?;
    if serial_mouse{if let Some(s)=p.com1.as_mut(){s.attach_mouse();}}
    let floppies=p.disks.floppies();
    let equipment=p.ram.load(0x410,MemWidth::Word).map_err(|e|format!("BIOS equipment read: {e:?}"))? as u16;
    let equipment=(equipment&!0x00c1)|if floppies>0{1|((floppies-1)&3)<<6}else{0};
    p.fpu=if fpu_present{pil_cpu::fpu::Fpu::present()}else{pil_cpu::fpu::Fpu::default()};
    p.fpu.set_error_irq(true);
    p.ram.store(0x410,MemWidth::Word,u32::from(p.fpu.equipment(equipment))).map_err(|e|format!("BIOS equipment write: {e:?}"))?;
    p.speaker=pil_pc::ports::Speaker::default();
    p.ram.map_lfb(Some(p.speaker.pci.framebuffer()));
    p.ram.reset_dine_2d();
    pil_pc::pci::sync_dine_layout(p);
    p.sb.reset_hardware();
    if let Some(nic)=p.nic.as_mut(){nic.reset_hardware();nic.sync_mmio(&mut p.ram);}
    p.rtc.reset_irqs();
    p.fdc=pil_pc::fdc::Fdc::default();
    p.ata=pil_pc::ata::Ata::default();
    p.cmos_index=0;
    p.cmos_shutdown=0;
    p.halted=false;
    p.timer_ticks=0;
    p.timer_tick_adjust=0;
    p.image.real_mode=true;
    p.image.paging=false;
    p.image.msw=if fpu_present{0x12}else{0x10};
    p.image.cr0_hi=0;
    p.image.cr4=0;
    p.image.ss_shadow=0;
    p.image.sti_shadow=0;
    p.image.tables=[(0,0),pil_cpu::interrupt::RESET_IDTR];
    p.image.controls=[0;2];
    p.image.flag_checkpoint=None;
    p.image.ldt_tr=[Default::default(),pil_cpu::address::TR_RESET];
    p.image.debug=pil_cpu::address::DEBUG_RESET;
    p.image.fetch_base=0;
    p.image.start=0;
    p.image.end=p.ram.bytes().len() as u32;
    p.cache.clear();
    p.blocks.clear();
    let drive=if p.disks.cdrom.as_ref().is_some_and(|cd|cd.el_torito.is_some()){0xe0}
        else if p.disks.has_floppy(0){0}else{0x80};
    disk::load_boot_sector(p,drive)
}

/// Build a freshly POSTed `Machine<F>` and boot `drive` without touching any DOS layer.
pub fn prepare<F>(dos:F,ram_bytes:usize,floppy:Option<(u8,Disk)>,fixed:Vec<Disk>,drive:u8)->Result<Machine<F>,String>{
    let mut ram=Ram::new(ram_bytes);ram.set_a20_enabled(false);
    console::initialize(&mut ram)?;
    rom_font::rom(&mut ram)?;
    ram.store(0x410,MemWidth::Word,0x0025).map_err(|e|format!("BIOS equipment init: {e:?}"))?;
    ram.store(0x460,MemWidth::Word,0x0607).map_err(|e|format!("BIOS cursor init: {e:?}"))?;
    let selectors=[0u16;6];
    let segments=selectors.map(SegmentCache::real_mode);
    let mut system=[(0,0);SYSTEM_RANGES];
    system[1]=(vectors::ENTRIES,vectors::END);
    system[2]=(0x100000,ram_bytes as u32);
    let mut p=Machine{
        dos,cpu:Cpu::default(),ram,
        image:Image{
            fetch_base:0,start:0,end:ram_bytes as u32,system,segments,selectors,
            msw:0x10,real_mode:true,ss_shadow:0,sti_shadow:0,
            tables:[(0,0),pil_cpu::interrupt::RESET_IDTR],controls:[0;2],
            flag_checkpoint:None,ldt_tr:[Default::default(),pil_cpu::address::TR_RESET],
            paging:false,debug:pil_cpu::address::DEBUG_RESET,
            cpu_model:pil_cpu::address::CpuModel::I386,
            cr0_hi:0,
            cr4:0,
        },
        selectors,timer_ticks:0,timer_tick_adjust:0,
        speaker:pil_pc::ports::Speaker::default(),
        sb:pil_pc::soundblaster::SoundBlaster::default(),
        clock_offset:None,cmos_index:0,cmos_shutdown:0,
        rtc:pil_pc::rtc::Rtc::default(),com1:None,
        cache:pil_cpu::cache::DecodeCache::default(),
        rom_mode:false,fpu:pil_cpu::fpu::Fpu::default(),
        vga:pil_pc::vga::Vga::default(),blocks:Default::default(),
        history:pil_pc::history::History::from_env(),
        services_trace:pil_pc::history::ServiceTrace::default(),
        transitions:pil_pc::history::TransitionRing::default(),
        disks:Default::default(),booted:true,
        fdc:Default::default(),ata:Default::default(),halted:false,nic:None,
    };
    setup_boot(&mut p,floppy,fixed,drive)?;
    Ok(p)
}

/// Boot `image` on a plain `Machine<Bios>` (no DOS state).
pub fn boot_bios(image:&[u8],drive:u8)->Result<Machine<Bios>,String>{
    let disk=match drive{
        0|1=>Disk::floppy(image.to_vec())?,
        0x80=>Disk::fixed(image.to_vec())?,
        _=>return Err("boot drive must be 00h, 01h or 80h".into()),
    };
    if drive==0x80{prepare(Bios,DEFAULT_RAM,None,vec![disk],drive)}
    else{prepare(Bios,DEFAULT_RAM,Some((drive,disk)),Vec::new(),drive)}
}

/// The shown 80x25 text page as lines, for a headless run: from the CRTC
/// start address when a program set it (an OS console scrolls that way),
/// else from the BIOS page.
pub fn screen_lines<F>(p:&Machine<F>)->Vec<String>{
    let origin=if p.booted||p.vga.start_override{u32::from(p.vga.start())*2}else{0};
    (0..25u32).map(|row|{
        let line:String=(0..80u32).map(|col|{
            let c=p.ram.load(0xb8000+((origin+(row*80+col)*2)&0x7fff),MemWidth::Byte).unwrap_or(0x20) as u8;
            if (0x20..0x7f).contains(&c){char::from(c)}else{' '}
        }).collect();
        line.trim_end().to_string()
    }).collect()
}
