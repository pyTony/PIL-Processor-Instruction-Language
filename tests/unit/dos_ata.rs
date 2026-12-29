use super::*;
use crate::pc::ata::*;
use crate::pc::disks::Disk;

/// 10 cylinders of 16 heads and 63 sectors; LBA n starts with n as a word.
fn disk()->Vec<u8>{
    let mut d=vec![0u8;10*16*63*512];
    for n in 0..10*16*63{d[n*512..n*512+2].copy_from_slice(&(n as u16).to_le_bytes());}
    d
}
/// A booted machine: a 1.44 MB diskette whose boot sector is `code`, and
/// the fixed disk above (in memory only).
fn machine(code:&[u8])->Loaded{
    let mut floppy=vec![0u8;1_474_560];
    floppy[..code.len()].copy_from_slice(code);floppy[510]=0x55;floppy[511]=0xaa;
    let mut p=boot(&floppy,0).unwrap();
    p.disks.attach(0x80,Disk::fixed(disk()).unwrap()).unwrap();
    bios_disk::install_fixed_table(&mut p).unwrap();
    p
}
fn out(p:&mut Loaded,port:u16,value:u8){Ata::io(p,port,false,false,u16::from(value)).unwrap().unwrap();}
fn inp(p:&mut Loaded,port:u16)->u8{Ata::io(p,port,true,false,0).unwrap().unwrap() as u8}
fn word(p:&mut Loaded)->u16{Ata::io(p,0x1f0,true,true,0).unwrap().unwrap()}
/// IRQ14 pending at the slave PIC (IRR bit 6), then taken.
fn irq(p:&mut Loaded)->bool{let r=p.speaker.pic.read(0xa0)&0x40!=0;if r{p.speaker.pic.acknowledge_slave(6);p.speaker.pic.write(0xa0,0x20).unwrap();p.speaker.pic.write(0x20,0x20).unwrap();}r}

#[test]
fn reset_identify_and_the_bios_description(){
    let mut p=machine(&[0xf4]);
    // CMOS: drive C: is extended type 47; INT 41h: 10 cylinders, 16 heads,
    // 63 sectors; one fixed disk in the BIOS data area.
    assert_eq!((ports::cmos(&p,0x12).unwrap(),ports::cmos(&p,0x19).unwrap()),(0xf0,47));
    let table=p.ram.load(0x41*4,MemWidth::Dword).unwrap();
    let at=(table>>16)*16+(table&0xffff);
    assert_eq!((p.ram.load(at,MemWidth::Word).unwrap(),p.ram.load(at+2,MemWidth::Byte).unwrap(),p.ram.load(at+14,MemWidth::Byte).unwrap()),(10,16,63));
    assert_eq!(p.ram.load(0x475,MemWidth::Byte).unwrap(),1);
    // Software reset: busy while SRST is set, then ready with diagnostics
    // passed and no interrupt.
    out(&mut p,0x3f6,4);assert_eq!(inp(&mut p,0x1f7),0x80);
    out(&mut p,0x3f6,0);assert_eq!((inp(&mut p,0x1f7),inp(&mut p,0x1f1)),(0x50,1));assert!(!irq(&mut p));
    // IDENTIFY DRIVE: data ready with IRQ14; geometry, capacity, model.
    out(&mut p,0x1f6,0xa0);out(&mut p,0x1f7,0xec);
    assert!(irq(&mut p));assert_eq!(inp(&mut p,0x1f7),0x58);
    let w:Vec<u16>=(0..256).map(|_|word(&mut p)).collect();
    assert_eq!((w[0],w[1],w[3],w[6]),(0x40,10,16,63));
    assert_eq!(u32::from(w[60])|u32::from(w[61])<<16,10*16*63);
    assert_eq!(&w[27..29],&[u16::from_be_bytes(*b"PI"),u16::from_be_bytes(*b"L ")]);
    assert_eq!(inp(&mut p,0x1f7),0x50);
    // The absent slave reads 0 and takes no command.
    out(&mut p,0x1f6,0xb0);assert_eq!(inp(&mut p,0x1f7),0);out(&mut p,0x1f7,0x10);assert!(!irq(&mut p));
}

#[test]
fn a_chs_read_crosses_to_the_next_head(){
    let mut p=machine(&[0xf4]);
    // Two sectors from cylinder 1, head 15, sector 63: LBA 2015 and 2016
    // (cylinder 2, head 0, sector 1).
    out(&mut p,0x1f2,2);out(&mut p,0x1f3,63);out(&mut p,0x1f4,1);out(&mut p,0x1f5,0);out(&mut p,0x1f6,0xaf);
    out(&mut p,0x1f7,0x20);
    for lba in [2015u16,2016]{
        assert!(irq(&mut p),"IRQ14 for sector {lba}");assert_eq!(inp(&mut p,0x1f7),0x58);
        let first=word(&mut p);for _ in 1..256{word(&mut p);}
        assert_eq!(first,lba);
    }
    assert_eq!(inp(&mut p,0x1f7),0x50);assert!(!irq(&mut p));
    // The task file names the last sector read.
    assert_eq!((inp(&mut p,0x1f3),inp(&mut p,0x1f4),inp(&mut p,0x1f6)&0x0f,inp(&mut p,0x1f2)),(1,2,0,0));
}

#[test]
fn an_lba_write_and_errors(){
    let mut p=machine(&[0xf4]);
    // WRITE SECTORS at LBA 100: DRQ at once, no IRQ until the sector is in.
    out(&mut p,0x1f2,1);out(&mut p,0x1f3,100);out(&mut p,0x1f4,0);out(&mut p,0x1f5,0);out(&mut p,0x1f6,0xe0);
    out(&mut p,0x1f7,0x30);assert!(!irq(&mut p));assert_eq!(inp(&mut p,0x1f7),0x58);
    for i in 0..256u16{Ata::io(&mut p,0x1f0,false,true,0xab00|i).unwrap();}
    assert!(irq(&mut p));assert_eq!(inp(&mut p,0x1f7),0x50);
    let s=p.disks.sector(0x80,100).unwrap();assert_eq!((s[0],s[1],s[511]),(0x00,0xab,0xab));
    // A sector past the disk: ID not found. An unknown command: aborted.
    out(&mut p,0x1f3,0x00);out(&mut p,0x1f4,0x00);out(&mut p,0x1f5,0x10);out(&mut p,0x1f6,0xe0);out(&mut p,0x1f7,0x20);
    assert!(irq(&mut p));assert_eq!((inp(&mut p,0x1f7),inp(&mut p,0x1f1)),(0x51,0x10));
    out(&mut p,0x1f7,0xc6);assert!(irq(&mut p));assert_eq!((inp(&mut p,0x1f7),inp(&mut p,0x1f1)),(0x51,0x04));
    let disk=p.disks.fixed().unwrap();
    assert_eq!((disk.bytes_read,disk.bytes_written),(0,512));
    // nIEN masks the interrupt.
    out(&mut p,0x3f6,2);out(&mut p,0x1f7,0x10);assert!(!irq(&mut p));
}

#[test]
fn irq14_reaches_the_guest_handler(){
    // INT 76h at a handler that sets [0600h] and sends EOI to both PICs;
    // RECALIBRATE; wait with interrupts on; CLI; HLT.
    let code=[
        0xfa,0xc7,0x06,0xd8,0x01,0x1d,0x7c,0xc7,0x06,0xda,0x01,0x00,0x00,
        0xba,0xf7,0x01,0xb0,0x10,0xee,0xfb,
        0x80,0x3e,0x00,0x06,0x00,0x74,0xf9,0xfa,0xf4,
        0xc6,0x06,0x00,0x06,0x01,0xb0,0x20,0xe6,0xa0,0xe6,0x20,0xcf,
    ];
    let r=run(machine(&code),1000).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.loaded.ram.load(0x600,MemWidth::Byte).unwrap(),1);
    assert_eq!(r.loaded.speaker.pic.read(0xa0),0,"no request left");
}

#[test]
fn the_controller_answers_only_with_a_fixed_disk(){
    let mut floppy=vec![0u8;1_474_560];floppy[510]=0x55;floppy[511]=0xaa;
    let mut p=boot(&floppy,0).unwrap();
    assert!(Ata::io(&mut p,0x1f7,true,false,0).unwrap().is_none());
    assert_eq!(ports::cmos(&p,0x12).unwrap(),0);
    let mut q=load(&[0xcd,0x20],"T").unwrap();
    assert!(Ata::io(&mut q,0x1f7,true,false,0).unwrap().is_none());
}

#[test]
fn a_dos_program_can_have_a_fixed_disk_too(){
    let mut p=load(&[0xcd,0x20],"T").unwrap();
    assert!(!p.booted);
    crate::bios::boot::attach_fixed_disk(&mut p,Disk::fixed(disk()).unwrap()).unwrap();
    // The controller, the BIOS data area and CMOS all see one fixed disk.
    assert_eq!(p.ram.load(0x475,crate::memory::MemWidth::Byte).unwrap(),1);
    assert_eq!(ports::cmos(&p,0x12).unwrap(),0xf0);
    out(&mut p,0x1f6,0xa0);out(&mut p,0x1f7,0xec);
    assert_eq!(inp(&mut p,0x1f7)&0x08,0x08,"IDENTIFY data ready");
    // INT 13h reports it: AH=15h type 3 (fixed disk), 10*16*63 sectors.
    p.cpu.regs[0]=0x1500;p.cpu.regs[2]=0x80;bios_disk::int13(&mut p).unwrap();
    assert_eq!((p.cpu.regs[0]>>8&0xff,p.cpu.regs[1]&0xffff,p.cpu.regs[2]&0xffff),(3,0,10*16*63));
    assert_eq!(p.cpu.eflags&1,0);
    // IRQ14 leads to the BIOS handler, which a program without its own INT 76h needs.
    assert_eq!(p.ram.load(0x76*4,crate::memory::MemWidth::Dword).unwrap(),0xf000_0000|u32::from(crate::bios::vectors::DISK_IRQ_OFFSET));
}

#[test]
fn a_fixed_disk_file_gets_its_written_sectors(){
    let path=std::env::temp_dir().join(format!("pil-ata-{}.img",std::process::id()));
    std::fs::write(&path,disk()).unwrap();
    let mut floppy=vec![0u8;1_474_560];floppy[510]=0x55;floppy[511]=0xaa;
    let mut p=boot_with_hard_disk(Some(&floppy),&path,0).unwrap();
    out(&mut p,0x1f2,1);out(&mut p,0x1f3,7);out(&mut p,0x1f6,0xe0);out(&mut p,0x1f7,0x30);
    for _ in 0..256{Ata::io(&mut p,0x1f0,false,true,0x5a5a).unwrap();}
    let fixed=p.disks.fixed().unwrap();
    assert!(fixed.data.is_empty(),"fixed file must not have a RAM copy");
    assert_eq!(fixed.read(7,1).unwrap(),vec![0x5a;512]);
    // Windows blocks reads through other handles until the exclusive mount is released.
    drop(p);
    let file=std::fs::read(&path).unwrap();std::fs::remove_file(&path).unwrap();
    assert!(file[7*512..8*512].iter().all(|&b|b==0x5a));
    assert_eq!(&file[6*512..6*512+2],&6u16.to_le_bytes());
}


#[test]
fn sparse_504_mib_fixed_disk_is_boot_accessible_via_bios_and_ata(){
    use std::io::{Seek,SeekFrom,Write};
    let path=std::env::temp_dir().join(format!(
        "pil-ata-sparse-{}-{:?}.img",std::process::id(),std::thread::current().id()));
    let mut image=std::fs::OpenOptions::new().read(true).write(true).create_new(true)
        .open(&path).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
    let _cleanup=Cleanup(path.clone());
    image.set_len(504*1024*1024).unwrap();
    image.seek(SeekFrom::Start(63*512)).unwrap();
    image.write_all(&[0xb7;512]).unwrap();drop(image);
    let mut floppy=vec![0u8;1_474_560];floppy[510]=0x55;floppy[511]=0xaa;
    let mut p=boot_with_hard_disk(Some(&floppy),&path,0).unwrap();
    assert!(p.disks.fixed().unwrap().data.is_empty());
    assert_eq!(p.disks.fixed().unwrap().total(),504*1024*1024/512);
    // BIOS CHS 0/1/1 is absolute LBA 63 on a 16-head, 63-sector disk.
    p.cpu.regs[0]=0x0201;p.cpu.regs[1]=1;p.cpu.regs[2]=0x0180;p.cpu.regs[3]=0x8000;
    bios_disk::int13(&mut p).unwrap();
    assert_eq!(p.cpu.eflags&1,0);
    assert_eq!(p.ram.load(0x8000,MemWidth::Byte).unwrap(),0xb7);
    // The primary ATA controller sees the same on-disk bytes.
    out(&mut p,0x1f2,1);out(&mut p,0x1f3,63);
    out(&mut p,0x1f4,0);out(&mut p,0x1f5,0);
    out(&mut p,0x1f6,0xe0);out(&mut p,0x1f7,0x20);
    assert_eq!(word(&mut p),0xb7b7);
    let mut session=crate::dos::session::Session::new(p);
    let (snapshot,_)=session.live_snapshot(0).unwrap();
    assert!(snapshot.contains(r#""disk_io":{"80":{"bytes_read":1024,"bytes_written":0}}"#));
    drop(session);
}

#[test]
fn installer_boot_sector_and_disk_writes_survive_a_cold_reboot(){
    use std::time::{SystemTime,UNIX_EPOCH};
    // An installer replaces the boot sector and writes its next-stage marker
    // through BIOS INT 13h. A fresh machine must start from those new bytes,
    // with no stale image copy in memory.
    let suffix=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let path=std::env::temp_dir().join(format!("pil-install-reboot-{}-{suffix}.img",std::process::id()));
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
    let _cleanup=Cleanup(path.clone());
    let mut image=vec![0u8;10*16*63*512];
    image[..2].copy_from_slice(&[0xfa,0xf4]); // first-stage CLI, HLT
    image[510..512].copy_from_slice(&[0x55,0xaa]);
    std::fs::write(&path,&image).unwrap();
    drop(image);
    let mut first=boot_with_hard_disk(None,&path,0x80).unwrap();
    assert_eq!(first.cpu.regs[2]&0xff,0x80,"boot drive is fixed C:");
    assert_eq!(first.cpu.eip,0x7c00);
    assert_eq!(first.ram.load(0x7c00,MemWidth::Word).unwrap(),0xf4fa);

    // Stage a replacement MBR and use guest BIOS CHS write 0/0/1.
    let mut next=[0u8;512];
    next[..2].copy_from_slice(&[0xfb,0xf4]); // replacement STI, HLT
    next[510..512].copy_from_slice(&[0x55,0xaa]);
    first.ram.write_bytes(0x8000,&next).unwrap();
    first.cpu.regs[0]=0x0301; // AH=03h write, AL=one sector
    first.cpu.regs[1]=0x0001; // CH=0 CL=1
    first.cpu.regs[2]=0x0080; // DH=0 DL=80h
    first.cpu.regs[3]=0x8000; // ES=0, BX=8000h
    bios_disk::int13(&mut first).unwrap();
    assert_eq!(first.cpu.eflags&1,0,"BIOS disk write succeeded");
    assert_eq!(first.ram.load(0x7c00,MemWidth::Word).unwrap(),0xf4fa,
        "guest RAM still contains the original boot sector until reboot");

    // Persist setup progress into the first partition's boot sector.
    first.disks.get_mut(0x80).unwrap().write(63,&[0x5a;512]).unwrap();
    drop(first);
    // Cold start creates a fresh Loaded and re-opens the same host image.
    let mut second=boot_with_hard_disk(None,&path,0x80).unwrap();
    assert!(second.disks.get(0x80).unwrap().data.is_empty(),
        "the restarted machine must still be file-backed");
    assert_eq!(second.cpu.eip,0x7c00);
    assert_eq!(second.cpu.regs[2]&0xff,0x80);
    assert_eq!(second.ram.load(0x7c00,MemWidth::Word).unwrap(),0xf4fb,
        "the new boot sector is executed after reboot");
    assert_eq!(second.disks.read_sector(0x80,63).unwrap(),vec![0x5a;512]);

    // BIOS can still read stage-two data after the cold boot.
    second.cpu.regs[0]=0x0201;
    second.cpu.regs[1]=0x0001; // CH=0 CL=1
    second.cpu.regs[2]=0x0180; // DH=1, DL=80h -> LBA 63
    second.cpu.regs[3]=0x9000;
    bios_disk::int13(&mut second).unwrap();
    assert_eq!(second.cpu.eflags&1,0);
    assert_eq!(second.ram.load(0x9000,MemWidth::Byte).unwrap(),0x5a);
}

#[test]
fn a_second_fixed_disk_is_the_primary_slave(){
    let mut p=machine(&[0xf4]);
    // Disk 81h: 5 cylinders, LBA n starts with 1000+n.
    let mut second=vec![0u8;5*16*63*512];
    for n in 0..5*16*63{second[n*512..n*512+2].copy_from_slice(&(1000+n as u16).to_le_bytes());}
    p.disks.attach(0x81,Disk::fixed(second).unwrap()).unwrap();
    bios_disk::install_fixed_table(&mut p).unwrap();
    // CMOS: C: and D: extended type 47; INT 46h: 5 cylinders; two disks.
    assert_eq!((ports::cmos(&p,0x12).unwrap(),ports::cmos(&p,0x19).unwrap(),ports::cmos(&p,0x1a).unwrap()),(0xff,47,47));
    let table=p.ram.load(0x46*4,MemWidth::Dword).unwrap();
    let at=(table>>16)*16+(table&0xffff);
    assert_eq!((p.ram.load(at,MemWidth::Word).unwrap(),p.ram.load(at+2,MemWidth::Byte).unwrap(),p.ram.load(at+14,MemWidth::Byte).unwrap()),(5,16,63));
    assert_ne!(at,{let t=p.ram.load(0x41*4,MemWidth::Dword).unwrap();(t>>16)*16+(t&0xffff)});
    assert_eq!(p.ram.load(0x475,MemWidth::Byte).unwrap(),2);
    // INT 13h: AH=15h on 81h is a fixed disk (03h) of 5*16*63 sectors;
    // AH=08h counts two fixed disks.
    p.cpu.regs[0]=0x1500;p.cpu.regs[2]=0x81;bios_disk::int13(&mut p).unwrap();
    assert_eq!((p.cpu.regs[0]>>8&0xff,p.cpu.regs[1]&0xffff,p.cpu.regs[2]&0xffff),(3,0,5*16*63));
    p.cpu.regs[0]=0x0800;p.cpu.regs[2]=0x81;bios_disk::int13(&mut p).unwrap();
    assert_eq!((p.cpu.regs[1]&0xffff,p.cpu.regs[2]&0xffff),(0x043f,0x0f02));
    // The slave answers IDENTIFY with its own geometry.
    out(&mut p,0x1f6,0xb0);assert_eq!(inp(&mut p,0x1f7),0x50);out(&mut p,0x1f7,0xec);
    assert!(irq(&mut p));
    let w:Vec<u16>=(0..256).map(|_|word(&mut p)).collect();
    assert_eq!((w[1],w[3],w[6]),(5,16,63));
    // INITIALIZE DRIVE PARAMETERS on the slave (8 heads, 32 sectors) leaves
    // the master's geometry alone.
    out(&mut p,0x1f2,32);out(&mut p,0x1f6,0xb7);out(&mut p,0x1f7,0x91);assert!(irq(&mut p));
    // A CHS read from each: cylinder 0, head 1, sector 1 is LBA 32 on the
    // slave and LBA 63 on the master.
    for(head,first)in[(0xb1u8,1032u16),(0xa1,63)]{
        out(&mut p,0x1f2,1);out(&mut p,0x1f3,1);out(&mut p,0x1f4,0);out(&mut p,0x1f5,0);out(&mut p,0x1f6,head);
        out(&mut p,0x1f7,0x20);assert!(irq(&mut p));
        let w:Vec<u16>=(0..256).map(|_|word(&mut p)).collect();assert_eq!(w[0],first);
    }
    // A write to the slave reaches disk 81h only.
    out(&mut p,0x1f2,1);out(&mut p,0x1f3,9);out(&mut p,0x1f4,0);out(&mut p,0x1f5,0);out(&mut p,0x1f6,0xf0);out(&mut p,0x1f7,0x30);
    for _ in 0..256{Ata::io(&mut p,0x1f0,false,true,0x7777).unwrap();}
    assert!(irq(&mut p));
    assert!(p.disks.sector(0x81,9).unwrap().iter().all(|&b|b==0x77));
    assert_eq!(&p.disks.sector(0x80,9).unwrap()[..2],&9u16.to_le_bytes());
}

#[test]
fn a_disk_over_1024_cylinders_is_translated_and_reached_by_the_extensions(){
    use crate::memory::MemWidth::*;
    // 1100 cylinders of 16 heads and 63 sectors (about 540 MiB); the last
    // sector starts with a mark.
    let mut data=vec![0u8;1100*16*63*512];
    let last=1100*16*63-1;data[last*512..last*512+4].copy_from_slice(b"LAST");
    let mut p=load(&[0xcd,0x20],"T").unwrap();
    crate::bios::boot::attach_fixed_disk(&mut p,Disk::fixed(data).unwrap()).unwrap();
    let ds=crate::address::SegmentRegister::Ds.index();p.selectors[ds]=0;
    // AH=08h: translated to 32 heads and 550 cylinders (max 549: CH 25h,
    // CL 80h|63), DH 1Fh.
    p.cpu.regs[0]=0x0800;p.cpu.regs[2]=0x80;bios_disk::int13(&mut p).unwrap();
    assert_eq!((p.cpu.regs[1]&0xffff,p.cpu.regs[2]&0xffff),(0x25bf,0x1f01));
    // AH=41h: extensions present, version 2.1, packet access.
    p.cpu.regs[0]=0x4100;p.cpu.regs[3]=0x55aa;p.cpu.regs[2]=0x80;bios_disk::int13(&mut p).unwrap();
    assert_eq!((p.cpu.regs[3]&0xffff,p.cpu.regs[0]>>8&0xff,p.cpu.regs[1]&0xffff,p.cpu.eflags&1),(0xaa55,0x21,1,0));
    // AH=48h: EDD 2.0 30-byte response (0x1e) with DPTE sentinel, plus 26-byte EDD 1.x fallback.
    p.ram.store(0x500,Word,0x1e).unwrap();
    p.cpu.regs[0]=0x4800;p.cpu.regs[2]=0x80;p.cpu.regs[6]=0x500;bios_disk::int13(&mut p).unwrap();
    assert_eq!(p.cpu.eflags&1,0);
    assert_eq!(p.ram.load(0x500,Word).unwrap(),0x1e);
    assert_eq!((p.ram.load(0x504,Dword).unwrap(),p.ram.load(0x508,Dword).unwrap(),p.ram.load(0x50c,Dword).unwrap()),(550,32,63));
    assert_eq!(p.ram.load(0x510,Dword).unwrap() as usize,last+1);
    assert_eq!(p.ram.load(0x51a,Dword).unwrap(),0xffff_ffff);
    p.ram.store(0x500,Word,0x1a).unwrap();
    p.cpu.regs[0]=0x4800;p.cpu.regs[2]=0x80;p.cpu.regs[6]=0x500;bios_disk::int13(&mut p).unwrap();
    assert_eq!(p.cpu.eflags&1,0);
    assert_eq!(p.ram.load(0x500,Word).unwrap(),0x1a);
    // AH=42h: the last sector, past what CHS reaches.
    for (at,v) in [(0x600u32,0x0001_0010u32),(0x604,0x0000_0700),(0x608,last as u32),(0x60c,0)]{p.ram.store(at,Dword,v).unwrap();}
    p.cpu.regs[0]=0x4200;p.cpu.regs[2]=0x80;p.cpu.regs[6]=0x600;bios_disk::int13(&mut p).unwrap();
    assert_eq!(p.cpu.eflags&1,0,"AH={:02x}",p.cpu.regs[0]>>8&0xff);
    assert_eq!(p.ram.load(0x700,Dword).unwrap(),u32::from_le_bytes(*b"LAST"));
    // A read past the end is refused: sector not found.
    p.ram.store(0x608,Dword,last as u32+1).unwrap();
    p.cpu.regs[0]=0x4200;p.cpu.regs[2]=0x80;p.cpu.regs[6]=0x600;bios_disk::int13(&mut p).unwrap();
    assert_eq!((p.cpu.eflags&1,p.cpu.regs[0]>>8&0xff),(1,0x04));
    // Diskettes have no extensions.
    p.cpu.regs[0]=0x4100;p.cpu.regs[3]=0x55aa;p.cpu.regs[2]=0;bios_disk::int13(&mut p).unwrap();
    assert_eq!(p.cpu.eflags&1,1);
}

fn bootable_iso()->Vec<u8>{
    let mut iso=vec![0u8;22*2048];
    iso[16*2048+1..16*2048+6].copy_from_slice(b"CD001");
    let br=&mut iso[17*2048..18*2048];
    br[1..6].copy_from_slice(b"CD001");
    br[7..30].copy_from_slice(b"EL TORITO SPECIFICATION");
    br[71..75].copy_from_slice(&19u32.to_le_bytes());
    let cat=&mut iso[19*2048..20*2048];
    cat[0]=1;cat[30..33].copy_from_slice(&[0x55,0xaa,0x88]);cat[40]=20;
    for (i,b) in iso[20*2048..].iter_mut().enumerate(){*b=(i^i>>8)as u8;}
    iso
}
fn attach_cd(p:&mut Loaded){
    p.disks.attach(0xe0,Disk::cdrom(bootable_iso()).unwrap()).unwrap();
}
fn cd_word(p:&mut Loaded)->u16{Ata::io(p,0x170,true,true,0).unwrap().unwrap()}
fn packet(p:&mut Loaded,limit:u16,cdb:&[u8]){
    out(p,0x174,limit as u8);out(p,0x175,(limit>>8)as u8);
    out(p,0x177,0xa0);
    assert_eq!((inp(p,0x172),inp(p,0x177)),(1,0x48));
    let mut bytes=[0;12];bytes[..cdb.len()].copy_from_slice(cdb);
    for pair in bytes.chunks_exact(2){
        Ata::io(p,0x170,false,true,u16::from_le_bytes([pair[0],pair[1]])).unwrap().unwrap();
    }
}
fn cd_reply(p:&mut Loaded,n:usize)->Vec<u8>{
    // Acknowledge the device's data-phase INTRQ before draining the phase.
    // The PIC acknowledgement and EOI are independent.
    assert_eq!(inp(p,0x177),0x48);
    assert_eq!(inp(p,0x172),2);
    assert_eq!(u16::from_le_bytes([inp(p,0x174),inp(p,0x175)])as usize,n);
    (0..n.div_ceil(2)).flat_map(|_|cd_word(p).to_le_bytes()).collect()
}

#[test]
fn cdrom_attachment_preserves_hard_disk_boot_and_secondary_ide_reads(){
    let dir=std::env::temp_dir().join(format!("pil-cdrom-{}",std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    let _cleanup=Cleanup(dir.clone());
    let hd=dir.join("disk.img");
    let second=dir.join("second.img");
    let cd=dir.join("setup disc.iso");
    let mut system=disk();
    system[..2].copy_from_slice(&[0xfa,0xf4]);
    system[510..512].copy_from_slice(&[0x55,0xaa]);
    std::fs::write(&hd,&system).unwrap();
    std::fs::write(&second,&system).unwrap();
    let mut iso=bootable_iso();
    std::fs::write(&cd,&iso).unwrap();
    let hd=hd.to_str().unwrap();
    let cd=cd.to_str().unwrap();
    let mut p=boot_command(hd,0x80,None,Some(&second),Some(cd)).unwrap();
    assert_eq!((p.cpu.regs[2],p.disks.fixed_count(),p.disks.floppies()),(0x80,2,0));
    assert_eq!(p.ram.load(0x7c00,MemWidth::Word).unwrap(),0xf4fa);
    assert!(p.disks.get(0xe0).unwrap().el_torito.is_none());
    packet(&mut p,2048,&[0x28,0,0,0,0,20,0,0,1]);
    assert_eq!(cd_reply(&mut p,2048),iso[20*2048..21*2048]);
    assert!(p.disks.get_mut(0xe0).unwrap().write(20,&[0;2048]).is_err());
    p.ram.store(0x7c00,MemWidth::Word,0).unwrap();
    bios_disk::bootstrap(&mut p).unwrap();
    assert_eq!(p.cpu.regs[2],0x80);
    assert_eq!(p.ram.load(0x7c00,MemWidth::Word).unwrap(),0xf4fa);
    drop(p);
    assert_eq!(std::fs::read(cd).unwrap(),iso);

    // Explicit ISO boot still uses the catalog and owns the only CD drive.
    let mut p=boot_command(cd,0,Some(hd),None,None).unwrap();
    bios_disk::bootstrap(&mut p).unwrap();
    assert_eq!(p.cpu.regs[2],0xe0);
    assert!(boot_command(cd,0,None,None,Some(cd)).is_err());
    drop(p);

    // A data disc needs no El Torito record. A floppy remains drive A:.
    iso[17*2048..18*2048].fill(0);
    std::fs::write(cd,&iso).unwrap();
    let floppy=dir.join("boot.img");
    std::fs::write(&floppy,&system[..1_474_560]).unwrap();
    let mut p=boot_command(floppy.to_str().unwrap(),0,None,None,Some(cd)).unwrap();
    bios_disk::bootstrap(&mut p).unwrap();
    assert_eq!(p.cpu.regs[2],0);
    assert_eq!(p.disks.read_sector(0xe0,20).unwrap(),iso[20*2048..21*2048]);
    assert!(boot_command(cd,0,None,None,None).is_err());
    assert!(boot_command(hd,0x80,None,None,Some(hd)).is_err());
    iso.pop();
    assert!(Disk::data_cdrom(iso).is_err());
}

#[test]
fn atapi_signature_identification_and_independent_resets(){
    let mut p=machine(&[0xf4]);
    assert_eq!(Ata::io(&mut p,0x177,true,false,0).unwrap(),None);
    attach_cd(&mut p);
    out(&mut p,0x376,6);assert_eq!(inp(&mut p,0x376),0x80);
    out(&mut p,0x376,2);out(&mut p,0x177,8);
    assert_eq!((inp(&mut p,0x177),inp(&mut p,0x174),inp(&mut p,0x175)),(0,0x14,0xeb));
    out(&mut p,0x174,0);out(&mut p,0x177,0xec);
    assert_eq!((inp(&mut p,0x171),inp(&mut p,0x174)),(4,0x14));
    out(&mut p,0x177,0xa1);assert_eq!(cd_word(&mut p),0x8580);
    out(&mut p,0x3f6,4);out(&mut p,0x3f6,0);
    out(&mut p,0x176,0xb0);assert_eq!(inp(&mut p,0x177),0);
    out(&mut p,0x176,0xa0);
    for _ in 1..27{cd_word(&mut p);}
    assert_eq!(cd_word(&mut p),u16::from_be_bytes(*b"PI"));
    for _ in 28..256{cd_word(&mut p);}
    assert_eq!(inp(&mut p,0x177),0x40);
    assert_eq!(p.speaker.pic.read(0xa0)&0x80,0);
}

#[test]
fn atapi_pio_respects_byte_limits_and_handles_short_final_words(){
    let mut p=machine(&[0xf4]);attach_cd(&mut p);
    p.disks.fixed=[None,None];
    packet(&mut p,1000,&[0x28,0,0,0,0,20,0,0,2]);
    let mut data=Vec::new();
    for count in [1000,1000,1000,1000,96]{
        assert!(p.speaker.pic.slave_ready(7));
        p.speaker.pic.acknowledge_slave(7);
        p.speaker.pic.write(0xa0,0x20).unwrap();p.speaker.pic.write(0x20,0x20).unwrap();
        data.extend(cd_reply(&mut p,count));
    }
    assert!(p.speaker.pic.slave_ready(7));
    assert_eq!(data,&p.disks.cdrom.as_ref().unwrap().data[20*2048..]);
    assert_eq!((inp(&mut p,0x172),inp(&mut p,0x177),cd_word(&mut p)),(3,0x40,0xffff));
    packet(&mut p,2048,&[0x12,0,0,0,5]);
    assert_eq!(cd_reply(&mut p,5),[5,128,0,0x21,31,0]);
    packet(&mut p,2048,&[0x25]);
    assert_eq!(cd_reply(&mut p,8),[0,0,0,21,0,0,8,0]);
    assert_eq!(p.disks.cdrom.as_ref().unwrap().bytes_read,4096);
    packet(&mut p,2048,&[0x43,2,0,0,0,0,0,0,20]);
    assert_eq!(cd_reply(&mut p,20),[0,18,1,1,0,0x14,1,0,0,0,2,0,0,0x14,0xaa,0,0,0,2,22]);
}

#[test]
fn atapi_bad_reads_and_writes_report_sense_and_leave_media_intact(){
    let mut p=machine(&[0xf4]);attach_cd(&mut p);
    let before=p.disks.cdrom.as_ref().unwrap().data.clone();
    for (op,asc) in [(0xa8,0x21),(0x2a,0x20)]{
        packet(&mut p,2048,&[op,0,0xff,0xff,0xff,0xff,0xff,0xff,0xff,0xff]);
        assert_eq!((inp(&mut p,0x172),inp(&mut p,0x171),inp(&mut p,0x177)),(3,0x50,0x41));
        packet(&mut p,2048,&[3,0,0,0,18]);
        let s=cd_reply(&mut p,18);assert_eq!((s[2],s[12]),(5,asc));
        packet(&mut p,2048,&[3,0,0,0,18]);assert_eq!(cd_reply(&mut p,18)[2],0);
    }
    assert_eq!(p.disks.cdrom.as_ref().unwrap().data,before);
}

// Consume the PIC edge without acknowledging the ATAPI device itself.
fn take_irq15(p:&mut Loaded){
    assert!(p.speaker.pic.slave_ready(7));
    p.speaker.pic.acknowledge_slave(7);
    p.speaker.pic.write(0xa0,0x67).unwrap();
    p.speaker.pic.write(0x20,0x62).unwrap();
}

#[test]
fn atapi_irq15_pending_is_gated_by_nien_and_selection(){
    let mut p=machine(&[0xf4]);attach_cd(&mut p);
    out(&mut p,0x376,2); // nIEN
    packet(&mut p,2048,&[0x00]); // TEST UNIT READY completes with no data
    assert_eq!(inp(&mut p,0x376),0x40); // alternate status does not acknowledge
    assert_eq!(p.speaker.pic.read(0xa0)&0x80,0);

    // Enabling interrupts with the absent slave selected must not signal.
    out(&mut p,0x176,0xb0);
    out(&mut p,0x376,0);
    assert_eq!(p.speaker.pic.read(0xa0)&0x80,0);
    assert_eq!(inp(&mut p,0x177),0);
    out(&mut p,0x176,0xa0);
    take_irq15(&mut p);
    assert_eq!(inp(&mut p,0x376),0x40);
    assert!(!p.speaker.pic.slave_ready(7)); // high level, no new edge

    // Masking and unmasking an unacknowledged device produces a new edge.
    out(&mut p,0x376,2);out(&mut p,0x376,0);
    assert!(p.speaker.pic.slave_ready(7));
    assert_eq!(inp(&mut p,0x177),0x40);
    // Reading status cannot erase an edge already latched by the PIC.
    take_irq15(&mut p);
    out(&mut p,0x376,2);out(&mut p,0x376,0);
    assert_eq!(p.speaker.pic.read(0xa0)&0x80,0);

    // Polling main status with nIEN set acknowledges completion before
    // unmasking, so no deferred IRQ should be generated.
    out(&mut p,0x376,2);packet(&mut p,2048,&[0x00]);
    assert_eq!(inp(&mut p,0x177),0x40);
    out(&mut p,0x376,0);
    assert_eq!(p.speaker.pic.read(0xa0)&0x80,0);

    // Software reset drops an outstanding device interrupt.
    out(&mut p,0x376,2);packet(&mut p,2048,&[0x00]);
    out(&mut p,0x376,6);assert_eq!(inp(&mut p,0x376),0x80);
    out(&mut p,0x376,0);
    assert_eq!(p.speaker.pic.read(0xa0)&0x80,0);
    assert_eq!((inp(&mut p,0x174),inp(&mut p,0x175)),(0x14,0xeb));
}

#[test]
fn atapi_irq15_edges_require_device_ack_between_pio_phases(){
    let mut p=machine(&[0xf4]);attach_cd(&mut p);
    packet(&mut p,2,&[0x12,0,0,0,4]); // INQUIRY, two 2-byte phases
    take_irq15(&mut p);
    assert_eq!(inp(&mut p,0x376),0x48);
    assert_eq!(cd_word(&mut p),0x8005);
    // EOI alone did not lower INTRQ, so the second phase cannot raise
    // another edge. It is still accessible via PIO.
    assert_eq!(p.speaker.pic.read(0xa0)&0x80,0);
    assert_eq!(inp(&mut p,0x177),0x48);
    assert_eq!(cd_word(&mut p),0x2100);
    take_irq15(&mut p); // completion edge after the main-status read
    assert_eq!((inp(&mut p,0x172),inp(&mut p,0x177)),(3,0x40));
    assert_eq!(p.speaker.pic.read(0xa0)&0xc0,0); // neither IDE IRQ pending
}

#[test]
fn atapi_irq15_reaches_the_guest_handler(){
    // Install INT 77h, issue IDENTIFY PACKET, STI and wait for the handler.
    let code=[
        0xfa,0xc7,0x06,0xdc,0x01,0x1d,0x7c,0xc7,0x06,0xde,0x01,0x00,0x00,
        0xba,0x77,0x01,0xb0,0xa1,0xee,0xfb,
        0x80,0x3e,0x00,0x06,0x00,0x74,0xf9,0xfa,0xf4,
        0xc6,0x06,0x00,0x06,0x01,0xb0,0x20,0xe6,0xa0,0xe6,0x20,0xcf,
    ];
    let mut p=machine(&code);attach_cd(&mut p);
    let r=run(p,1000).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.loaded.ram.load(0x600,MemWidth::Byte).unwrap(),1);
    assert_eq!(r.loaded.speaker.pic.read(0xa0),0);
}

#[test]
fn cdrom_rejects_bios_chs_writes(){
    let mut p=machine(&[0xf4]);attach_cd(&mut p);
    let before=p.disks.cdrom.as_ref().unwrap().data.clone();
    p.cpu.regs[0]=0x0301;p.cpu.regs[1]=1;p.cpu.regs[2]=0xe0;
    bios_disk::int13(&mut p).unwrap();
    assert_eq!((p.cpu.eflags&1,p.cpu.regs[0]>>8&255),(1,3));
    assert_eq!(p.disks.cdrom.as_ref().unwrap().data,before);
}

#[test]
fn post_ide_handlers_release_cascade_and_allow_following_interrupts(){
    // STI; NOP; CLI; HLT. Both controller interrupts are already pending.
    let mut p=machine(&[0xfb,0x90,0xfa,0xf4]);
    attach_cd(&mut p);
    p.speaker.pic.write(0x21,0xfb).unwrap(); // unmask only cascade
    p.ram.store(0x48e,MemWidth::Byte,0).unwrap();
    out(&mut p,0x1f7,0x10); // ATA RECALIBRATE
    out(&mut p,0x177,0xa1); // ATAPI IDENTIFY PACKET
    // Queue a real NIC TX completion and latch IRQ11 before enabling IF.
    // The tiny guest handler acknowledges the NIC and both PICs.
    let mut nic=crate::pc::rtl8139::Rtl8139::new(false);
    let base=nic.io_base();
    nic.io_write(base+0x37,1,4,&mut p.ram);
    nic.io_write(base+0x3c,2,4,&mut p.ram);
    p.ram.write_bytes(0x8000,&[0u8;60]).unwrap();
    nic.io_write(base+0x20,4,0x8000,&mut p.ram);
    nic.io_write(base+0x10,4,60,&mut p.ram);
    assert!(nic.irq_pending());
    let [lo,hi]=(base+0x3e).to_le_bytes();
    p.ram.write_bytes(0x600,&[
        0x50,0x52,0xba,lo,hi,0xb8,4,0,0xef, // clear TOK
        0xc6,0x06,0x50,0x06,1, // record IRQ11
        0xb0,0x20,0xe6,0xa0,0xe6,0x20,0x5a,0x58,0xcf,
    ]).unwrap();
    p.ram.store(0x73*4,MemWidth::Dword,0x600).unwrap();
    p.speaker.pic.raise_slave(3);
    nic.note_pic_raised(11);
    p.nic=Some(nic);
    assert_eq!(p.speaker.pic.diagnostic()[1].2&0xc8,0xc8);
    let r=run(p,1000).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    let mut p=r.loaded;
    assert_eq!(p.ram.load(0x650,MemWidth::Byte).unwrap(),1);
    assert!(!p.nic.as_ref().unwrap().irq_active());
    assert_eq!(p.ram.load(0x48e,MemWidth::Byte).unwrap()&0x80,0x80);
    assert_eq!(p.speaker.pic.diagnostic()[0].3&4,0);
    assert_eq!(p.speaker.pic.diagnostic()[1].3&0xc0,0);
    assert_eq!(p.speaker.pic.diagnostic()[1].2&0xc0,0);
    p.speaker.pic.raise_slave(3);
    assert!(p.speaker.pic.slave_ready(3),"IRQ11 no longer blocked by IDE");
}

#[test]
fn post_reset_restores_disk_irq_vector(){
    let mut p=machine(&[0xfa,0xf4]);
    let expected=0xf000_0000|u32::from(vectors::DISK_IRQ_OFFSET);
    assert_eq!(p.ram.load(0x76*4,MemWidth::Dword).unwrap(),expected);
    p.ram.store(0x76*4,MemWidth::Dword,0x1234_5678).unwrap();
    crate::bios::boot::reset(&mut p).unwrap();
    assert_eq!(p.ram.load(0x76*4,MemWidth::Dword).unwrap(),expected);
    assert_eq!(p.ram.load(0x77*4,MemWidth::Dword).unwrap(),0xf000_0000|u32::from(vectors::IRQ_SLAVE_OFFSET));
}

#[test]
fn empty_tray_atapi_and_hotswap_unit_attention(){
    let mut fixed=vec![0u8;16*63*512];
    fixed[510]=0x55;fixed[511]=0xaa;
    let mut p=boot(&fixed,0x80).unwrap();
    // Secondary ATAPI drive is present with an empty tray after fixed-disk boot.
    assert!(p.ata.has_secondary());
    assert!(p.disks.cdrom.is_none());
    out(&mut p,0x176,0xa0);
    out(&mut p,0x177,0xa1);
    assert_eq!(cd_word(&mut p),0x8580);
    for _ in 1..256{cd_word(&mut p);}
    assert_eq!(inp(&mut p,0x177),0x40);

    // INQUIRY succeeds with empty tray.
    packet(&mut p,36,&[0x12,0,0,0,36,0]);
    let inq=cd_reply(&mut p,36);
    assert_eq!(&inq[..2],&[5,0x80]);

    // TEST UNIT READY and READ CAPACITY report NOT READY / MEDIUM NOT PRESENT.
    packet(&mut p,0,&[0x00,0,0,0,0,0]);
    assert_eq!((inp(&mut p,0x171),inp(&mut p,0x177)),(0x20,0x41));
    packet(&mut p,18,&[0x03,0,0,0,18,0]);
    let sense=cd_reply(&mut p,18);
    assert_eq!((sense[2],sense[12]),(2,0x3a));

    packet(&mut p,8,&[0x25,0,0,0,0,0]);
    assert_eq!((inp(&mut p,0x171),inp(&mut p,0x177)),(0x20,0x41));
    packet(&mut p,18,&[0x03,0,0,0,18,0]);
    let sense=cd_reply(&mut p,18);
    assert_eq!((sense[2],sense[12]),(2,0x3a));

    // Hot-insert a disc: INQUIRY must preserve UNIT ATTENTION; next media
    // command reports CHECK CONDITION (6, 0x28), then commands succeed.
    let mut iso=bootable_iso();
    iso[20*2048]=0xc3;
    p.disks.attach(0xe0,Disk::data_cdrom(iso.clone()).unwrap()).unwrap();
    p.ata.notify_cdrom_changed();

    packet(&mut p,36,&[0x12,0,0,0,36,0]);
    assert_eq!(&cd_reply(&mut p,36)[..2],&[5,0x80]);

    packet(&mut p,0,&[0x00,0,0,0,0,0]);
    assert_eq!((inp(&mut p,0x171),inp(&mut p,0x177)),(0x60,0x41));
    packet(&mut p,18,&[0x03,0,0,0,18,0]);
    let sense=cd_reply(&mut p,18);
    assert_eq!((sense[2],sense[12]),(6,0x28));

    packet(&mut p,0,&[0x00,0,0,0,0,0]);
    assert_eq!(inp(&mut p,0x177),0x40);
    packet(&mut p,2048,&[0x28,0,0,0,0,20,0,0,1,0]);
    let sector=cd_reply(&mut p,2048);
    assert_eq!(sector[0],0xc3);
    assert_eq!(sector,&iso[20*2048..21*2048]);

    // Hot-eject returns drive to NOT READY / MEDIUM NOT PRESENT.
    p.disks.cdrom=None;
    p.ata.notify_cdrom_ejected();
    packet(&mut p,0,&[0x00,0,0,0,0,0]);
    assert_eq!((inp(&mut p,0x171),inp(&mut p,0x177)),(0x20,0x41));
    packet(&mut p,18,&[0x03,0,0,0,18,0]);
    let sense=cd_reply(&mut p,18);
    assert_eq!((sense[2],sense[12]),(2,0x3a));
}
