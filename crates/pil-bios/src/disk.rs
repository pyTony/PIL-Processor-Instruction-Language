//! Raw disk images as BIOS drives: INT 13h on floppies (00h, 01h) and
//! fixed disks (80h, 81h), the diskette parameter table INT 1Eh points to, and the
//! drive types the CMOS reports. This is the machine's firmware, used by a
//! boot sector and the real-mode code it loads, not by Dine's DOS (whose
//! drives are file systems, not sector devices).
//!
//! Function numbers, register use, status codes and the 11-byte parameter
//! table follow the IBM PC AT BIOS technical reference and RBIL INT 13h.
//! File-backed disks persist writes, while memory images change only in RAM.
use super::*;
use pil_pc::disks::Disk;

/// Where the diskette parameter table lives in the BIOS area (F000:EFC7, the
/// address the IBM AT BIOS used).
const DPT:u32=0xfefc7;
const DPT_SEGMENT:u16=0xf000;
const DPT_OFFSET:u16=0xefc7;

/// The diskette parameter table for drive A:'s format (IBM AT values: step
/// rate and head unload DFh, head load and DMA 02h, motor off 25h, 512-byte
/// sectors 02h, sectors per track, gap 1Bh, data length FFh, format gap 54h,
/// fill F6h, head settle 0Fh, motor start 08h), written into the BIOS area
/// and pointed to by INT 1Eh.
pub fn install_table<F>(p:&mut Machine<F>)->Result<(),String>{
    let sectors=p.disks.floppy[0].as_ref().map_or(18,|d|d.sectors) as u8;
    refresh_table(&mut p.ram,sectors)?;
    p.ram.store(0x1e*4,MemWidth::Dword,u32::from(DPT_SEGMENT)<<16|u32::from(DPT_OFFSET)).map_err(|e|format!("INT 1Eh vector: {e:?}"))?;
    Ok(())
}
fn refresh_table(ram:&mut Ram,sectors:u8)->Result<(),String>{
    // The table is BIOS ROM contents: written while the bytes are
    // writable, then ROM again, so a guest store there is dropped.
    let table=[0xdf,0x02,0x25,0x02,sectors,0x1b,0xff,0x54,0xf6,0x0f,0x08];
    let rom=|e|format!("diskette parameter table: {e:?}");
    ram.unrom(DPT,table.len()).map_err(rom)?;
    ram.write_bytes(DPT,&table).map_err(rom)?;
    ram.rom(DPT,table.len()).map_err(rom)?;
    Ok(())
}

/// Host drive reconfiguration. Preserve guest hooks and use physical addresses
/// even if the running OS has paged out low memory.
pub fn set_floppy<F>(p:&mut Machine<F>,drive:u8,disk:Option<Disk>)->Result<(),String>{
    let slot=usize::from(drive);
    if slot>=2{return Err("invalid floppy drive".into());}
    let count=u16::from(disk.is_some())+u16::from(p.disks.floppy[1-slot].is_some());
    p.ram.physical(|ram|{
        let err=|e|format!("BIOS floppy equipment: {e:?}");
        let equipment=ram.load(0x410,MemWidth::Word).map_err(err)?;
        let bits=if count==0{0}else{1|(u32::from(count-1)<<6)};
        if drive==0{refresh_table(ram,disk.as_ref().map_or(18,|d|d.sectors as u8))?;}
        ram.store(0x410,MemWidth::Word,(equipment&!0xc1)|bits).map_err(err)
    })?;
    p.disks.floppy[slot]=disk;
    p.disks.changed[slot]=true;
    Ok(())
}

/// The fixed disk parameter tables (F000:E401, where the IBM AT BIOS kept
/// its drive-type table, and the next 16 bytes for the second disk) behind
/// INT 41h (80h) and INT 46h (81h), and the number of fixed disks at
/// 0040:0075. Layout: cylinders (word), heads, reduced write current
/// cylinder (word), write precompensation cylinder (word, FFFFh none), ECC
/// burst, control byte (bit 3: more than 8 heads), three time-outs, landing
/// zone (word), sectors per track, reserved.
const FDPT:u32=0xfe401;
pub fn install_fixed_table<F>(p:&mut Machine<F>)->Result<(),String>{
    for (unit,vector) in [(0usize,0x41u32),(1,0x46)]{
        let Some((cylinders,heads,sectors))=p.disks.fixed[unit].as_ref().map(Disk::bios_geometry)else{continue};
        let c=cylinders as u16;let mut table=[0u8;16];
        table[0..2].copy_from_slice(&c.to_le_bytes());table[2]=heads as u8;
        table[3..5].copy_from_slice(&c.to_le_bytes());table[5..7].copy_from_slice(&0xffffu16.to_le_bytes());
        table[8]=if heads>8{8}else{0};table[12..14].copy_from_slice(&c.to_le_bytes());table[14]=sectors as u8;
        let at=FDPT+16*unit as u32;
        let rom=|e|format!("fixed disk parameter table: {e:?}");
        p.ram.unrom(at,16).map_err(rom)?;p.ram.write_bytes(at,&table).map_err(rom)?;p.ram.rom(at,16).map_err(rom)?;
        p.ram.store(vector*4,MemWidth::Dword,0xf000_0000|(at-0xf0000)).map_err(|e|format!("INT {vector:02x}h vector: {e:?}"))?;
    }
    let count=p.disks.fixed_count();
    if count>0{p.ram.store(0x475,MemWidth::Byte,u32::from(count)).map_err(|e|format!("BIOS fixed disk count: {e:?}"))?;}
    Ok(())
}

fn finish<F>(p:&mut Machine<F>,drive:u8,status:u8)->Result<(),String>{
    let at=if drive&0x80==0{0x441}else{0x474};
    p.ram.store(at,MemWidth::Byte,u32::from(status)).map_err(|e|format!("BIOS disk status write: {e:?}"))?;
    p.cpu.regs[0]=(p.cpu.regs[0]&!0xff00)|u32::from(status)<<8;
    if status==0{p.cpu.eflags&=!1;}else{p.cpu.eflags|=1;}
    p.cpu.undefined_flags&=!1;
    Ok(())
}

/// Prepare the guest OUT sequence for translated CHS and EDD requests.
/// The continuation gets the original registers back even after I/O traps.
fn prepare_lba<F>(p:&mut Machine<F>,unit:u8,total:u32)->Option<()>{
    use super::vectors::{DISK_LBA_CODE,DISK_LBA_OFFSET};
    let (first,count)=match (p.cpu.regs[0]>>8) as u8{
        2..=4=>{
            let cx=p.cpu.regs[1]&0xffff;
            let disk=p.disks.fixed_unit(unit)?;
            (disk.lba((cx>>8)|((cx&0xc0)<<2),(p.cpu.regs[2]>>8)&255,cx&63)?,p.cpu.regs[0]&255)
        }
        0x42|0x43=>{
            let packet=(u32::from(p.selectors[SegmentRegister::Ds.index()])<<4)+(p.cpu.regs[6]&0xffff);
            let rd=|off,width|p.ram.load(packet+off,width).ok();
            if rd(0,MemWidth::Byte)?<16||rd(12,MemWidth::Dword)?!=0{return None;}
            (rd(8,MemWidth::Dword)?,rd(2,MemWidth::Word)?)
        }
        _=>return None,
    };
    let end=first.checked_add(count)?;
    if !(1..=256).contains(&count)||end>total.min(1<<28){return None;}
    // Older saved machines may have a shorter ROM. Keep the direct callback
    // if the mapped page lacks the continuation or there is no stack room.
    let at=0xf0000+u32::from(DISK_LBA_OFFSET);
    if p.ram.contiguous_slice(at,DISK_LBA_CODE.len())?!=DISK_LBA_CODE{return None;}
    let sp=(p.cpu.regs[4]&0xffff).checked_sub(10)?;
    let stack=p.image.segments[SegmentRegister::Ss.index()].base+sp;
    let mut args=[0;10];
    let device=0xe0|(u32::from(unit)<<4);
    args[..4].copy_from_slice(&(first|(device<<24)).to_le_bytes());
    args[4..8].copy_from_slice(&p.cpu.regs[0].to_le_bytes());
    args[8..].copy_from_slice(&(p.cpu.regs[2] as u16).to_le_bytes());
    p.ram.write_bytes(stack,&args).ok()?;
    p.cpu.regs[4]=(p.cpu.regs[4]&!0xffff)|sp;
    p.cpu.regs[0]=(p.cpu.regs[0]&!255)|(count&255);
    p.cpu.regs[2]=(p.cpu.regs[2]&!0xffff)|0x1f2;
    p.cpu.eip+=at-(super::vectors::ENTRIES+3*0x13);
    Some(())
}

/// A virtual-8086 monitor can chain to the original ROM INT 13h entry.
/// Let the monitor observe the task file through
/// guest I/O before the BIOS transfers data. Both callbacks validate the
/// mapped ROM and the caller's frame, including after a reflected I/O trap.
pub fn vm86_entry<F>(p:&mut Machine<F>)->Result<bool,String>{
    use super::vectors;
    let entry=vectors::ENTRIES+3*0x13;
    let resume=0xf0000+u32::from(vectors::DISK_CALLBACK_OFFSET);
    let at_entry=vectors::entry_vector(p)==Some(0x13);
    let site=if at_entry{entry}else{resume};
    let Some(frame)=vectors::vm86_callback_frame_at(p,0x13,site)? else{return Ok(false);};
    let drive=p.cpu.regs[2] as u8;
    if at_entry && p.ata.task_file_idle() && matches!(drive,0x80|0x81){
        let unit=drive-0x80;
        if let Some(disk)=p.disks.fixed_unit(unit){
            let (_,heads,sectors)=disk.bios_geometry();
            let head=(p.cpu.regs[2]>>8) as u8;
            let total=disk.total();
            if matches!((p.cpu.regs[0]>>8) as u8,2..=4) && u32::from(head)<heads && p.ata.accepts_chs(usize::from(unit),heads,sectors){
                p.cpu.eip+=0xf0000+u32::from(vectors::DISK_SELECT_OFFSET)-entry;
                p.image.retired();
                return Ok(true);
            }
            if prepare_lba(p,unit,total).is_some(){
                p.image.retired();
                return Ok(true);
            }
        }
    }
    let status=if p.cpu.regs[2]&0x80==0{0x441}else{0x474};
    p.ram.check_write(status,MemWidth::Byte).map_err(|e|format!("V86 BIOS disk status write: {e:?}"))?;
    int13(p)?;
    super::vectors::finish_vm86_callback(p,frame,1)?;
    Ok(true)
}

/// INT 13h with BIOS drives attached.
pub fn int13<F>(p:&mut Machine<F>)->Result<Option<u8>,String>{
    let ah=(p.cpu.regs[0]>>8)as u8;let al=p.cpu.regs[0]as u8;
    let (cx,dx)=(p.cpu.regs[1] as u16,p.cpu.regs[2] as u16);let drive=dx as u8;
    let present=p.disks.get(drive).is_some();
    // No drive: a timeout (80h) on the diskette side, "bad command" (01h)
    // for a fixed disk the BIOS does not have.
    let missing=if drive&0x80==0{0x80}else{0x01};
    match ah{
        0x00=>finish(p,drive,if present||drive&0x80==0{0}else{missing})?,
        0x01=>{
            let at=if drive&0x80==0{0x441}else{0x474};
            let last=p.ram.load(at,MemWidth::Byte).map_err(|e|format!("BIOS disk status read: {e:?}"))? as u8;
            p.cpu.regs[0]=(p.cpu.regs[0]&!0xffff)|u32::from(last)<<8;
            if last==0{p.cpu.eflags&=!1;}else{p.cpu.eflags|=1;}p.cpu.undefined_flags&=!1;
        },
        0x02|0x03|0x04=>{
            if !present{finish(p,drive,missing)?;return Ok(None);}
            if drive==0xe0&&ah==3{finish(p,drive,0x03)?;return Ok(None);}
            let cylinder=u32::from(cx>>8)|u32::from(cx&0xc0)<<2;
            let sector=u32::from(cx&0x3f);let head=u32::from(dx>>8);let count=u32::from(al);
            let disk=p.disks.get(drive).unwrap();
            let Some(first)=disk.lba(cylinder,head,sector).filter(|_|count>0)else{
                p.cpu.regs[0]&=!0xff;finish(p,drive,0x04)?;return Ok(None)};
            if first+count>disk.total(){p.cpu.regs[0]&=!0xff;finish(p,drive,0x04)?;return Ok(None);}
            let es=u32::from(p.selectors[SegmentRegister::Es.index()]);
            let buffer=(es<<4)+(p.cpu.regs[3]&0xffff);
            // The diskette controller's DMA cannot cross a 64 KiB page; the
            // BIOS refuses such a transfer (09h) and reads nothing.
            if drive&0x80==0&&ah!=0x04&&(buffer&0xffff)+count*512>0x10000{
                p.cpu.regs[0]&=!0xff;finish(p,drive,0x09)?;return Ok(None);
            }
            match ah{
                0x02=>{
                    // Legacy CHS transfers are 512-byte units even when the
                    // El Torito CD's native EDD sector is 2048 bytes.
                    let bytes=if disk.sector_size==512{disk.read(first,count)?}else{
                        let at=first as usize*512;let end=(first+count) as usize*512;
                        disk.data.get(at..end).ok_or("CHS sector outside the CD image")?.to_vec()
                    };
                    p.ram.write_bytes(buffer,&bytes).map_err(|e|format!("INT 13h read into {buffer:05x}h: {e:?}"))?;
                    p.disks.get_mut(drive).unwrap().bytes_read+=bytes.len() as u64;
                },
                0x03=>{
                    let bytes:Vec<u8>=(0..count*512).map(|i|p.ram.load(buffer+i,MemWidth::Byte).map(|b|b as u8)).collect::<Result<_,_>>().map_err(|e|format!("INT 13h write from {buffer:05x}h: {e:?}"))?;
                    p.disks.get_mut(drive).unwrap().write(first,&bytes)?;
                },
                _=>{},
            }
            p.cpu.regs[0]=(p.cpu.regs[0]&!0xff)|count;finish(p,drive,0)?;
        },
        0x08=>{
            let Some(disk)=p.disks.get(drive)else{finish(p,drive,missing)?;return Ok(None)};
            let (cylinders,heads,sectors)=disk.bios_geometry();
            let max_cylinder=cylinders-1;
            let cl=(sectors&0x3f)|(max_cylinder>>2&0xc0);
            p.cpu.regs[1]=(p.cpu.regs[1]&!0xffff)|(max_cylinder&0xff)<<8|cl;
            let drives=u32::from(if drive&0x80==0{p.disks.floppies()}else{u16::from(p.disks.fixed_count())});
            p.cpu.regs[2]=(p.cpu.regs[2]&!0xffff)|(heads-1)<<8|drives;
            if drive&0x80==0{
                p.cpu.regs[3]=(p.cpu.regs[3]&!0xff)|u32::from(disk.cmos_type());
                p.cpu.regs[7]=(p.cpu.regs[7]&!0xffff)|u32::from(DPT_OFFSET);
                load_es(p,DPT_SEGMENT);
            }
            p.cpu.regs[0]&=!0xff;finish(p,drive,0)?;
        },
        0x15=>{
            // Diskette with change line (02h) or fixed disk (03h, CX:DX
            // sectors); AH=00h for no drive. CF clear either way.
            let kind=match p.disks.get(drive){None=>0u32,Some(_) if drive&0x80==0=>2,Some(d)=>{
                p.cpu.regs[1]=(p.cpu.regs[1]&!0xffff)|d.total()>>16;p.cpu.regs[2]=(p.cpu.regs[2]&!0xffff)|(d.total()&0xffff);3}};
            p.cpu.regs[0]=(p.cpu.regs[0]&!0xff00)|kind<<8;p.cpu.eflags&=!1;p.cpu.undefined_flags&=!1;
        },
        // Change line: 06h once after another diskette went in (the BIOS
        // then steps the head, which clears the line).
        0x16 if p.disks.changed(drive)=>{p.disks.stepped(drive);finish(p,drive,6)?;},
        0x16=>finish(p,drive,if present{0}else{missing})?,
        0x17|0x18=>{
            if ah==0x18{p.cpu.regs[7]=(p.cpu.regs[7]&!0xffff)|u32::from(DPT_OFFSET);load_es(p,DPT_SEGMENT);}
            finish(p,drive,if present{0}else{missing})?;
        },
        // Extensions (EDD) for fixed disks and El Torito CD-ROMs: installation
        // check, LBA read/write through a disk address packet at DS:SI, drive
        // parameters, and El Torito Get Status (AH=4Bh AL=01h).
        0x41 if drive&0x80!=0&&present&&p.cpu.regs[3]&0xffff==0x55aa=>{
            let is_cd=drive==0xe0;
            p.cpu.regs[3]=(p.cpu.regs[3]&!0xffff)|0xaa55;
            p.cpu.regs[1]=(p.cpu.regs[1]&!0xffff)|if is_cd{7}else{1};
            p.cpu.regs[0]=(p.cpu.regs[0]&!0xff00)|if is_cd{0x3000}else{0x2100};
            p.cpu.eflags&=!1;p.cpu.undefined_flags&=!1;
        },
        0x42|0x43|0x48 if drive&0x80!=0&&present=>{
            let ds=u32::from(p.selectors[SegmentRegister::Ds.index()]);
            let packet=(ds<<4)+(p.cpu.regs[6]&0xffff);
            let rd=|p:&Machine<F>,at:u32,w:MemWidth|p.ram.load(packet+at,w).map_err(|e|format!("INT 13h extension packet at {packet:05x}h: {e:?}"));
            if ah==0x48{
                let req=rd(p,0,MemWidth::Word)?;
                if req<0x1a{finish(p,drive,0x01)?;return Ok(None);}
                let size:u16=if req>=0x1e{0x1e}else{0x1a};
                let disk=p.disks.get(drive).unwrap();
                let (flags,c,h,s)=if drive==0xe0{(0x0004u16,disk.total(),1u32,1u32)}else{let (c,h,s)=disk.bios_geometry();(0x0002u16,c,h,s)};
                let mut out=Vec::with_capacity(usize::from(size));
                out.extend_from_slice(&size.to_le_bytes());out.extend_from_slice(&flags.to_le_bytes());
                for v in [c,h,s]{out.extend_from_slice(&v.to_le_bytes());}
                out.extend_from_slice(&u64::from(disk.total()).to_le_bytes());
                out.extend_from_slice(&(disk.sector_size as u16).to_le_bytes());
                if size>=0x1e{out.extend_from_slice(&0xffff_ffffu32.to_le_bytes());}
                p.ram.write_bytes(packet,&out).map_err(|e|format!("INT 13h drive parameters at {packet:05x}h: {e:?}"))?;
                finish(p,drive,0)?;return Ok(None);
            }
            if ah==0x43&&drive==0xe0{finish(p,drive,0x03)?;return Ok(None);}
            if rd(p,0,MemWidth::Byte)?<0x10{finish(p,drive,0x01)?;return Ok(None);}
            let count=rd(p,2,MemWidth::Word)?;
            let buffer=(rd(p,6,MemWidth::Word)?<<4)+rd(p,4,MemWidth::Word)?;
            let first=u64::from(rd(p,8,MemWidth::Dword)?)|u64::from(rd(p,12,MemWidth::Dword)?)<<32;
            let disk=p.disks.get(drive).unwrap();
            let total=u64::from(disk.total());
            if count==0||first.checked_add(u64::from(count)).is_none_or(|end|end>total){finish(p,drive,0x04)?;return Ok(None);}
            let first=first as u32;let count=u32::from(count);
            if ah==0x42{
                let bytes=disk.read(first,count)?;
                p.ram.write_bytes(buffer,&bytes).map_err(|e|format!("INT 13h read into {buffer:05x}h: {e:?}"))?;
                p.disks.get_mut(drive).unwrap().bytes_read+=bytes.len() as u64;
            }else{
                let bytes:Vec<u8>=(0..count*512).map(|i|p.ram.load(buffer+i,MemWidth::Byte).map(|b|b as u8)).collect::<Result<_,_>>().map_err(|e|format!("INT 13h write from {buffer:05x}h: {e:?}"))?;
                p.disks.get_mut(drive).unwrap().write(first,&bytes)?;
            }
            finish(p,drive,0)?;
        },
        0x4b if al==0x01=>{
            let Some(disk)=p.disks.get(0xe0)else{finish(p,drive,0x01)?;return Ok(None);};
            let Some(et)=disk.el_torito else{finish(p,drive,0x01)?;return Ok(None);};
            let ds=u32::from(p.selectors[SegmentRegister::Ds.index()]);
            let packet=(ds<<4)+(p.cpu.regs[6]&0xffff);
            let mut out=[0u8;0x13];
            out[0]=0x13;
            out[1]=et.media_type;
            out[2]=if (1..=3).contains(&et.media_type){0}else{0xe0};
            if (1..=3).contains(&et.media_type){
                if let Some(floppy)=p.disks.get(0){
                    out[16]=(floppy.cylinders-1) as u8;
                    out[17]=floppy.sectors as u8;
                    out[18]=(floppy.heads-1) as u8;
                }
            }
            out[4..8].copy_from_slice(&et.load_lba.to_le_bytes());
            out[12..14].copy_from_slice(&et.load_segment.to_le_bytes());
            out[14..16].copy_from_slice(&et.sector_count.to_le_bytes());
            p.ram.write_bytes(packet,&out).map_err(|e|format!("INT 13h AH=4Bh packet at {packet:05x}h: {e:?}"))?;
            finish(p,drive,0)?;
        },
        // Recalibrate, ready test, seek, controller diagnostics: nothing to wait for.
        0x0c|0x0d|0x10|0x11|0x14=>finish(p,drive,if present{0}else{missing})?,
        _=>finish(p,drive,0x01)?,
    }
    Ok(None)
}
fn load_es<F>(p:&mut Machine<F>,selector:u16){
    let es=SegmentRegister::Es.index();
    p.selectors[es]=selector;p.image.selectors[es]=selector;
    p.image.segments[es]=p.image.segments[es].real_mode_reload(selector);
}

/// Read the boot drive's first sector (or El Torito no-emulation boot image)
/// to 0000:7C00 and start there, with DL the drive, CS=DS=ES=SS=0, SP=7C00h
/// and interrupts on, as the AT BIOS leaves the machine after POST.
pub fn load_boot_sector<F>(p:&mut Machine<F>,drive:u8)->Result<(),String>{
    // The emulated floppy is installed at POST, before equipment tables.
    // INT 19h also returns through this path on a CD boot.
    let drive=if drive==0xe0&&p.disks.get(0xe0).and_then(|d|d.el_torito).is_some_and(|et|(1..=3).contains(&et.media_type)){0}else{drive};
    if drive==0xe0{
        let disk=p.disks.get(0xe0).ok_or("no CD-ROM attached at drive E0h")?;
        let et=disk.el_torito.ok_or("CD-ROM has no El Torito boot record")?;
        let seg=if et.load_segment==0{0x07c0}else{et.load_segment};
        let addr=u32::from(seg)<<4;
        let count=usize::from(et.sector_count.max(1))*512;
        let start=et.load_lba as usize*2048;
        let bytes=disk.data[start..start+count].to_vec();
        p.ram.write_bytes(addr,&bytes).map_err(|e|format!("El Torito boot image: {e:?}"))?;
        for i in 0..6{p.selectors[i]=0;p.image.selectors[i]=0;p.image.segments[i]=SegmentCache::real_mode(0);}
        if seg!=0x07c0{
            let cs=SegmentRegister::Cs.index();
            p.selectors[cs]=seg;p.image.selectors[cs]=seg;p.image.segments[cs]=SegmentCache::real_mode(seg);
            p.cpu.eip=0;
        }else{
            p.cpu.eip=0x7c00;
        }
        p.cpu.regs=[0;8];p.cpu.regs[2]=u32::from(drive);p.cpu.regs[4]=0x7c00;
        p.cpu.eflags=0x202;p.cpu.undefined_flags=0;
        return Ok(());
    }
    let sector=p.disks.read_sector(drive,0)?;
    p.ram.write_bytes(0x7c00,&sector).map_err(|e|format!("boot sector: {e:?}"))?;
    for i in 0..6{p.selectors[i]=0;p.image.selectors[i]=0;p.image.segments[i]=SegmentCache::real_mode(0);}
    p.cpu.regs=[0;8];p.cpu.regs[2]=u32::from(drive);p.cpu.regs[4]=0x7c00;
    p.cpu.eip=0x7c00;p.cpu.eflags=0x202;p.cpu.undefined_flags=0;
    Ok(())
}
/// INT 19h: load the boot sector again and start it. The service returns
/// to the loop like any other, which steps over the two bytes of an INT
/// instruction, so CS:IP is left two bytes before 0000:7C00.
pub fn bootstrap<F>(p:&mut Machine<F>)->Result<Option<u8>,String>{
    // Only an active El Torito boot takes priority over the boot disk.
    let drive=if p.disks.cdrom.as_ref().is_some_and(|cd|cd.el_torito.is_some()){0xe0}
        else if p.disks.has_floppy(0){0}else{0x80};
    load_boot_sector(p,drive)?;
    p.cpu.eip=p.cpu.eip.wrapping_sub(2);
    Ok(None)
}
