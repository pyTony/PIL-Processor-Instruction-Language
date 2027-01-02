use super::*;
use crate::dos::{run,Stop};

#[test]
fn private_journals_copy_once_and_isolate_concurrent_guests(){
    use crate::pc::disks::Disk;
    let root=std::env::temp_dir().join(format!("pil-journals-{}",std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let base=root.join("fixed.img");
    std::fs::write(&base,vec![0;16*63*512]).unwrap();
    let original=Disk::default_cow_path(&base);
    {
        let (mut disk,_)=Disk::open_fixed_journaled(&base,&original).unwrap();
        disk.write(1,&[11;512]).unwrap();
        assert!(session_journal(&base,"blocked",true).is_err());
    }
    let seed=std::fs::read(&original).unwrap();
    let open=|name,copy|Disk::open_fixed_journaled(&base,&session_journal(&base,name,copy).unwrap());
    {
        let (mut a,_)=open("work",true).unwrap();
        let (b,_)=open("second",true).unwrap();
        assert!(open("work",true).is_err());
        assert_eq!(a.read(1,1).unwrap(),vec![11;512]);
        a.write(1,&[33;512]).unwrap();
        assert_eq!(b.read(1,1).unwrap(),vec![11;512]);
        assert_eq!(open("base",false).unwrap().0.read(1,1).unwrap(),vec![0;512]);
    }
    assert_eq!(open("work",true).unwrap().0.read(1,1).unwrap(),vec![33;512]);
    assert_eq!(std::fs::read(&original).unwrap(),seed);
    assert_eq!(std::fs::read(&base).unwrap(),vec![0;16*63*512]);
    std::fs::remove_dir_all(root).unwrap();
}

/// A 1.44 MB image whose boot sector prints 'B' through INT 10h, reads
/// sector 2 (CHS 0/0/2) to 0000:8000 and prints its first byte, then asks
/// for two sectors at 0000:FF00 (across a 64 KiB DMA page) and stores the
/// AX it gets at 0000:9000, then stops with CLI; HLT.
fn image()->Vec<u8>{
    let code:&[u8]=&[
        0xb4,0x0e,0xb0,b'B',0xcd,0x10,             // mov ah,0Eh; mov al,'B'; int 10h
        0xb8,0x01,0x02,0xb9,0x02,0x00,             // mov ax,0201h; mov cx,0002h
        0xba,0x00,0x00,0xbb,0x00,0x80,0xcd,0x13,   // mov dx,0; mov bx,8000h; int 13h
        0xa0,0x00,0x80,0xb4,0x0e,0xcd,0x10,        // mov al,[8000h]; mov ah,0Eh; int 10h
        0xb8,0x02,0x02,0xb9,0x02,0x00,             // mov ax,0202h; mov cx,0002h
        0xbb,0x00,0xff,0xcd,0x13,                  // mov bx,0FF00h; int 13h
        0xa3,0x00,0x90,0xfa,0xf4,                  // mov [9000h],ax; cli; hlt
    ];
    let mut disk=vec![0u8;1_474_560];
    disk[..code.len()].copy_from_slice(code);
    disk[510]=0x55;disk[511]=0xaa;
    disk[512]=b'X';
    disk
}

#[test]
fn boot_sector_discovers_pci_vga_and_reads_monitor_without_net(){
    let code:&[u8]=&[
        0x31,0xc0,0x8e,0xc0,0x8e,0xd8, // ES=DS=0
        0xba,0xf8,0x0c,0x66,0xb8,8,0x10,0,0x80,0x66,0xef, // CONFIG_ADDRESS
        0xba,0xfc,0x0c,0x66,0xed,0x66,0xa3,0,0x90, // class/revision
        0xb8,3,0xb1,0x66,0xb9,0,0,3,0,0x31,0xf6,0xcd,0x1a, // PCI find class
        0x89,0x1e,4,0x90,
        0xb8,0x15,0x4f,0xbb,1,0,0x31,0xc9,0x31,0xd2,0xbf,0,0x91,0xcd,0x10, // DDC
        0xa3,6,0x90,0xfa,0xf4,
    ];
    let mut disk=image();
    disk[..code.len()].copy_from_slice(code);
    let r=run(boot(&disk,0).unwrap(),2000).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    let ram=&r.loaded.ram;
    assert_eq!(ram.load(0x9000,MemWidth::Dword).unwrap(),0x03000001);
    assert_eq!(ram.load(0x9004,MemWidth::Word).unwrap(),0x10);
    assert_eq!(ram.load(0x9006,MemWidth::Word).unwrap(),0x004f);
    assert_eq!(ram.load(0x9108,MemWidth::Word).unwrap(),0x2c41);
}

#[test]
fn a_boot_sector_runs_with_bios_disk_and_video_services(){
    let p=boot(&image(),0).unwrap();
    assert!(p.booted);
    assert_eq!((p.cpu.eip,p.cpu.regs[2]&0xff,p.cpu.regs[4]&0xffff),(0x7c00,0,0x7c00));
    // DOS vectors are a real 0000:0000 once a disk has booted.
    assert_eq!(p.ram.load(0x21*4,MemWidth::Dword).unwrap(),0);
    assert_eq!(p.ram.load(0x13*4,MemWidth::Dword).unwrap(),vectors::entry(0x13));
    let r=run(p,1000).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    let p=r.loaded;
    let screen=screen_lines(&p);
    assert!(screen[0].starts_with("BX"),"{screen:?}");
    // The transfer across the DMA page fails with status 09h and no sectors.
    assert_eq!(p.ram.load(0x9000,MemWidth::Word).unwrap(),0x0900);
    assert_eq!(p.ram.load(0x441,MemWidth::Byte).unwrap(),0x09);
}

#[test]
fn booted_vga_bios_rejects_hercules_adapter_probe_without_stopping(){
    let mut disk=image();
    let code=[
        0xb8,0x00,0xef, // mov ax,ef00h
        0xba,0x00,0x12, // mov dx,1200h
        0xcd,0x10,      // int 10h
        0xfa,0xf4,      // cli; hlt
    ];
    disk[..code.len()].copy_from_slice(&code);
    let r=run(boot(&disk,0).unwrap(),100).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.exception_count,0);
    assert_eq!(r.loaded.cpu.regs[0]&0xffff,0xef00);
    assert_eq!(r.loaded.cpu.regs[2]&0xffff,0x12ff);
}

#[test]
fn int18_boot_failure_stops_at_the_caller_without_entering_the_ivt(){
    let mut disk=vec![0;16*63*512];
    disk[..4].copy_from_slice(&[0xcd,0x18,0xeb,0xfe]);
    disk[510..512].copy_from_slice(&[0x55,0xaa]);
    let p=boot(&disk,0x80).unwrap();
    let r=run(p,100).unwrap();
    assert!(matches!(&r.stop,Stop::Monitor(m) if m.contains("INT 18h")),"{:?}",r.stop);
    assert_eq!(r.exception_count,0);
    assert_eq!((r.loaded.selectors[1],r.loaded.cpu.eip,r.loaded.cpu.regs[4]),(0,0x7c00,0x7c00));
    assert_eq!(r.loaded.disks.read_sector(0x80,0).unwrap(),disk[..512]);
}

#[test]
fn int18_can_still_return_through_a_guest_boot_handler(){
    let mut disk=image();
    disk[..4].copy_from_slice(&[0xcd,0x18,0xfa,0xf4]);
    let mut p=boot(&disk,0).unwrap();
    assert_eq!(p.ram.load(0x18*4,MemWidth::Dword).unwrap(),vectors::entry(0x18));
    p.ram.store(0x18*4,MemWidth::Dword,0x600).unwrap();
    p.ram.write_bytes(0x600,&[0xb8,0x34,0x12,0xcf]).unwrap(); // mov ax,1234h; iret
    let r=run(p,100).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)));
    assert_eq!((r.loaded.cpu.regs[0],r.loaded.cpu.regs[4]),(0x1234,0x7c00));
}

#[test]
fn drive_parameters_cmos_type_and_equipment_follow_the_image(){
    let mut disk=vec![0u8;1_228_800];disk[510]=0x55;disk[511]=0xaa;
    let mut p=boot(&disk,0).unwrap();
    // AH=08h: CH max cylinder 79, CL 15 sectors, DH max head 1, DL one drive,
    // BL drive type 2 (1.2M), ES:DI the parameter table.
    p.cpu.regs[0]=0x0800;p.cpu.regs[2]=0;
    bios_disk::int13(&mut p).unwrap();
    assert_eq!((p.cpu.regs[1]&0xffff,p.cpu.regs[2]&0xffff,p.cpu.regs[3]&0xff,p.cpu.eflags&1),(0x4f0f,0x0101,2,0));
    assert_eq!((p.selectors[SegmentRegister::Es.index()],p.cpu.regs[7]&0xffff),(0xf000,0xefc7));
    assert_eq!(p.ram.load(0xfefc7+4,MemWidth::Byte).unwrap(),15);
    // CMOS register 10h: A: is a 1.2M drive, B: absent.
    assert_eq!(p.disks.cmos_floppy_types(),0x20);
    // Equipment word: one diskette drive.
    assert_eq!(p.ram.load(0x410,MemWidth::Word).unwrap()&0xc1,0x01);
    // No second drive: a time-out, CF set.
    p.cpu.regs[0]=0x0201;p.cpu.regs[1]=1;p.cpu.regs[2]=1;
    bios_disk::int13(&mut p).unwrap();
    assert_eq!(((p.cpu.regs[0]>>8)&0xff,p.cpu.eflags&1),(0x80,1));
}

#[test]
fn images_of_other_sizes_are_refused(){
    assert!(boot(&vec![0u8;1_000_000],0).is_err());
    assert!(crate::pc::disks::Disk::floppy(vec![0;737_280]).is_ok());
    assert!(crate::pc::disks::Disk::fixed(vec![0;16*63*512*20]).is_ok());
    assert!(crate::pc::disks::Disk::fixed(vec![0;1024]).is_err());
}

#[test]
fn typed_text_reaches_int_16h_with_shift_for_capitals(){
    // Three INT 16h AH=00h reads, their AX words stored at 0000:0600; CLI; HLT.
    let code:&[u8]=&[
        0x31,0xc0,0xcd,0x16,0xa3,0x00,0x06,
        0x31,0xc0,0xcd,0x16,0xa3,0x02,0x06,
        0x31,0xc0,0xcd,0x16,0xa3,0x04,0x06,0xfa,0xf4,
    ];
    let mut disk=vec![0u8;1_474_560];disk[..code.len()].copy_from_slice(code);disk[510]=0x55;disk[511]=0xaa;
    let mut session=session::Session::new(boot(&disk,0).unwrap());
    // More keys than the keyboard queue holds: typing waits for room.
    type_text(&mut session,"aB?").unwrap();
    session.run(10_000).unwrap();
    let p=session.machine().unwrap();
    let words:Vec<u32>=(0..3).map(|i|p.ram.load(0x600+2*i,MemWidth::Word).unwrap()).collect();
    assert_eq!(words,vec![0x1e61,0x3042,0x353f]);
}

/// An operating system may reuse the BIOS data area (Linux 0.99 has its
/// kernel at physical 0); the front ends lay the screen out by the mode the
/// hardware was programmed for. The boot sector prints 'L', fills
/// 0000:0400-04FF with 01h and stops.
#[test]
fn the_screen_layout_survives_an_os_writing_over_the_bios_data_area(){
    let code:&[u8]=&[
        0xb4,0x0e,0xb0,b'L',0xcd,0x10,             // mov ah,0Eh; mov al,'L'; int 10h
        0x31,0xdb,0x8e,0xc3,                       // xor bx,bx; mov es,bx
        0xbf,0x00,0x04,0xb9,0x00,0x01,0xb0,0x01,   // mov di,400h; mov cx,100h; mov al,1
        0xfc,0xf3,0xaa,0xfa,0xf4,                  // cld; rep stosb; cli; hlt
    ];
    let mut disk=vec![0u8;1_474_560];
    disk[..code.len()].copy_from_slice(code);
    disk[510]=0x55;disk[511]=0xaa;
    let r=run(boot(&disk,0).unwrap(),2000).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    let p=r.loaded;
    assert_eq!(p.ram.load(0x44a,MemWidth::Word).unwrap(),0x0101);
    let display=console::shown_mode(&p).unwrap();
    assert_eq!((display.mode,display.columns),(3,80));
    let session=session::Session::new(p);
    let (cells,columns,cursor)=session.screen().unwrap();
    assert_eq!(columns,80);
    assert_eq!(cells[0],b'L');
    // The cursor after 'L', from the CRTC cursor location register.
    assert_eq!(cursor,(0,1));
}

/// The cursor shape the window draws comes from the CRTC cursor registers.
#[test]
fn the_cursor_shape_survives_an_os_writing_over_the_bios_data_area(){
    let code:&[u8]=&[
        0x31,0xdb,0x8e,0xc3,                       // xor bx,bx; mov es,bx
        0xbf,0x00,0x04,0xb9,0x00,0x01,0xb0,0x01,   // mov di,400h; mov cx,100h; mov al,1
        0xfc,0xf3,0xaa,0xfa,0xf4,                  // cld; rep stosb; cli; hlt
    ];
    let mut disk=vec![0u8;1_474_560];
    disk[..code.len()].copy_from_slice(code);
    disk[510]=0x55;disk[511]=0xaa;
    let r=run(boot(&disk,0).unwrap(),2000).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    // BIOS shape 06h-07h in 8 lines is 13-14 in a 16-line cell.
    assert_eq!(host_console::cursor_shape(&r.loaded),Some((13,14)));
}

/// IN or OUT through DX in a booted machine: EC/ED in, EE/EF out; AL or AX.
fn port_io(p:&mut Loaded,first:u8,port:u16,value:u32)->u32{
    p.cpu.regs[0]=value;ports::transfer(p,first,port,if first&1==0{1}else{2}).unwrap();p.cpu.regs[0]
}

#[test]
fn vga_extension_probe_takes_the_absent_branch_in_planar_mode(){
    let mut disk=image();
    let code=[
        0xb8,0x12,0,0xcd,0x10,          // select VGA mode 12h
        0xba,0xd6,3,0xec,               // mov dx,03D6h; in al,dx
        0x8a,0xd8,0x3c,0xff,0x74,3,     // mov bl,al; cmp al,FFh; je done
        0xba,0xc4,3,                    // only probe the sequencer if present
        0xfa,0xf4,                      // done: cli; hlt
    ];
    disk[..code.len()].copy_from_slice(&code);
    let r=run(boot(&disk,0).unwrap(),100).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.loaded.cpu.regs[3]&0xff,0xff);
    assert_eq!(r.loaded.cpu.regs[2]&0xffff,0x3d6);
}

#[test]
fn vga_extension_index_and_data_float_high_without_changing_the_display(){
    let mut p=boot(&image(),0).unwrap();
    let vga=p.vga.clone();
    let ram=p.ram.clone();
    let flags=p.cpu.eflags;
    // The plain VGA does not decode original 6845 mirrors or absent
    // chipset extension pairs. In particular Win95 probes 03D1h.
    for port in [0x3b0,0x3b1,0x3b2,0x3b3,0x3b6,0x3b7,0x3b8,0x3b9,
                 0x3d0,0x3d1,0x3d2,0x3d3,0x3d6,0x3d7,0x3de,0x3df]{
        port_io(&mut p,0xee,port,0x5a);
        assert_eq!(port_io(&mut p,0xec,port,0x1234_5600),0x1234_56ff,"{port:04x}");
    }
    for port in [0x3b0,0x3b2,0x3b6,0x3b8,0x3d0,0x3d2,0x3d6,0x3de]{
        port_io(&mut p,0xef,port,0x550f);
        assert_eq!(port_io(&mut p,0xed,port,0x1234_0000),0x1234_ffff,"{port:04x}");
    }
    assert_eq!(p.cpu.eflags,flags);
    assert_eq!(p.vga,vga);
    assert!(p.ram==ram);
    // Unmodelled video ports still report an error.
    assert!(ports::transfer(&mut p,0xec,0x3dc,1).is_err());
}

#[test]
fn absent_epp_data_probe_completes_in_a_boot_sector(){
    let mut disk=image();
    let code=[
        0xba,0x7c,0x02,               // mov dx,027Ch
        0x66,0xb8,0x07,0x56,0x34,0x12,// mov eax,12345607h
        0xec,0x89,0xc3,               // in al,dx; mov bx,ax
        0x66,0xef,0x66,0xed,          // out dx,eax; in eax,dx
        0xfa,0xf4,                    // cli; hlt
    ];
    disk[..code.len()].copy_from_slice(&code);
    let r=run(boot(&disk,0).unwrap(),100).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.loaded.cpu.regs[3]&0xffff,0x56ff);
    assert_eq!(r.loaded.cpu.regs[0],u32::MAX);
}

#[test]
fn absent_epp_ports_float_high_and_leave_legacy_and_pnp_ports_alone(){
    let mut p=boot(&image(),0).unwrap();
    let flags=p.cpu.eflags;
    for base in [0x278,0x378]{
        for port in base+3..=base+7{
            port_io(&mut p,0xee,port,0x5a);
            assert_eq!(port_io(&mut p,0xec,port,0x1234_5600),0x1234_56ff);
        }
        port_io(&mut p,0xef,base+4,0x55aa);
        assert_eq!(port_io(&mut p,0xed,base+4,0x1234_0000),0x1234_ffff);
        // A wide access crossing the end of the EPP window is still unsupported.
        assert!(ports::transfer(&mut p,0xed,base+7,2).is_err());
        assert!(ports::transfer(&mut p,0xef,base+5,4).is_err());
        for port in base..=base+2{
            assert_eq!(port_io(&mut p,0xec,port,0),0x80);
        }
    }
    assert_eq!(p.cpu.eflags,flags);
    // Select a nonzero ISA PnP register first, then set the read-data port.
    port_io(&mut p,0xee,0x279,1);
    port_io(&mut p,0xee,0xa79,0xf6);
    assert!(ports::transfer(&mut p,0xec,0x3db,1).is_err());
    port_io(&mut p,0xee,0x279,0);
    port_io(&mut p,0xee,0xa79,0xf6);
    assert_eq!(port_io(&mut p,0xec,0x3db,0),0xff);
}

#[test]
fn dma_mask_and_mode_word_probe_reads_open_bus_in_a_boot_sector(){
    let mut disk=image();
    let code=[
        0xfa,                           // cli
        0xba,0x0a,0x00,                 // mov dx,000Ah
        0x66,0xb8,0x00,0x00,0x34,0x12, // mov eax,12340000h
        0xed,0xf4,                      // in ax,dx; hlt
    ];
    disk[..code.len()].copy_from_slice(&code);
    let r=run(boot(&disk,0).unwrap(),100).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.loaded.cpu.regs[0],0x1234_ffff);
}

#[test]
fn dma_insw_writes_one_word_to_es_di_even_with_zero_cx(){
    let mut disk=image();
    let code=[
        0xfa,0xfc,                     // cli; cld
        0x31,0xc0,0x8e,0xc0,           // xor ax,ax; mov es,ax
        0x31,0xc9,                     // xor cx,cx
        0xba,0x0a,0x00,                // mov dx,000Ah
        0xbf,0x01,0x06,                // mov di,0601h
        0x66,0xb8,0x78,0x56,0x34,0x12, // mov eax,12345678h
        0x6d,0xf4,                     // insw; hlt
    ];
    disk[..code.len()].copy_from_slice(&code);
    let mut p=boot(&disk,0).unwrap();
    p.ram.store(0x600,MemWidth::Dword,0x5a00_00a5).unwrap();
    let r=run(p,100).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.loaded.cpu.regs[0],0x1234_5678);
    assert_eq!(r.loaded.cpu.regs[1]&0xffff,0);
    assert_eq!(r.loaded.cpu.regs[7]&0xffff,0x603);
    assert_eq!(r.loaded.ram.load(0x600,MemWidth::Dword).unwrap(),0x5aff_ffa5);
}

#[test]
fn secondary_dma_status_probe_runs_from_a_boot_sector(){
    let mut disk=image();
    let code=[
        0xfa,                           // cli
        0x66,0xb8,0xff,0x56,0x34,0x12, // mov eax,123456ffh
        0xe4,0xd0,                      // in al,0d0h
        0xf4,                           // hlt
    ];
    disk[..code.len()].copy_from_slice(&code);
    let r=run(boot(&disk,0).unwrap(),100).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.loaded.cpu.regs[0],0x1234_5600);
}

#[test]
fn secondary_dma_requests_masks_and_byte_pointer_are_independent(){
    let mut p=boot(&image(),0).unwrap();
    let flags=p.cpu.eflags;
    port_io(&mut p,0xee,0x0f,0x0d);
    port_io(&mut p,0xee,0xda,0);
    assert_eq!(port_io(&mut p,0xec,0xde,0),15);
    port_io(&mut p,0xee,0xd4,1);
    assert_eq!(port_io(&mut p,0xec,0xde,0),13);
    port_io(&mut p,0xee,0xd2,5);
    assert_eq!(port_io(&mut p,0xed,0xd0,0x1234_0000),0x1234_ff20);
    assert_eq!(port_io(&mut p,0xec,0xd0,0),0x20);
    port_io(&mut p,0xee,0xd2,1);
    assert_eq!(port_io(&mut p,0xec,0xd0,0),0);
    port_io(&mut p,0xef,0xc4,0x7734);
    port_io(&mut p,0xee,0x0c,0); // primary clear must not affect channel 5
    port_io(&mut p,0xee,0xc4,0x12);
    assert_eq!(port_io(&mut p,0xec,0xc4,0),0x34);
    port_io(&mut p,0xee,0xd8,0);
    assert_eq!(port_io(&mut p,0xec,0xc4,0),0x34);
    assert_eq!(port_io(&mut p,0xec,0xc4,0),0x12);
    port_io(&mut p,0xee,0xdc,0);
    assert_eq!(port_io(&mut p,0xec,0xde,0),0);
    assert_eq!(port_io(&mut p,0xec,0x0f,0),0x0d);
    assert_eq!(p.cpu.eflags,flags);
}

#[test]
fn dma_word_cycles_preserve_masks_and_use_adjacent_registers(){
    let mut p=boot(&image(),0).unwrap();
    let flags=p.cpu.eflags;
    // Unmask channel 1 in AL, program its mode in AH.
    assert_eq!(port_io(&mut p,0xef,0x0a,0x1234_4901),0x1234_4901);
    assert_eq!(port_io(&mut p,0xed,0x0a,0x1234_0000),0x1234_ffff);
    assert_eq!(port_io(&mut p,0xed,0x0e,0),0x0dff);
    // An out-of-bank write must not touch the low register at 0Fh.
    p.cpu.regs[0]=0xff;
    assert!(ports::transfer(&mut p,0xef,0x0f,2).is_err());
    assert!(ports::transfer(&mut p,0xed,0x0a,4).is_err());
    assert_eq!(port_io(&mut p,0xec,0x0f,0),0x0d);
    // The address and count share a low/high byte flip-flop.
    for port in [0x02,0x04]{
        port_io(&mut p,0xee,0x0c,0);
        port_io(&mut p,0xef,port,0xabcd);
        assert_eq!(port_io(&mut p,0xed,port,0),0xabcd);
        assert_eq!(port_io(&mut p,0xec,port,0),0xcd);
        assert_eq!(port_io(&mut p,0xec,port+1,0),0xab);
    }
    assert_eq!(p.cpu.eflags,flags);
}

#[test]
fn dsp_fa_probe_gets_no_reply_and_the_next_command_reads_the_version(){
    let mut disk=image();
    let code=[
        0xfa,                         // cli
        0xba,0x2c,0x02,0xb0,0xfa,0xee, // send FAh to the DSP
        0xba,0x2e,0x02,0xec,0x88,0xc3, // save reply status in BL
        0xba,0x2c,0x02,0xb0,0xe1,0xee, // request the DSP version
        0xba,0x2a,0x02,0xec,0x88,0xc4, // save the major version in AH
        0xec,0xf4,                     // read the minor version and halt
    ];
    disk[..code.len()].copy_from_slice(&code);
    let r=run(boot(&disk,0).unwrap(),100).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.loaded.cpu.regs[3]&0xff,0x2a); // Empty DSP reply buffer, bit 7 clear.
    assert_eq!(r.loaded.cpu.regs[0]&0xffff,0x0405);
}

#[test]
fn sound_blaster_status_word_probe_runs_in_a_boot_sector(){
    let mut disk=image();
    let code=[
        0xfa,                         // cli
        0xba,0x2e,0x02,               // mov dx,022Eh
        0x66,0xb8,0xff,0xff,0x34,0x12,// mov eax,1234FFFFh
        0xed,0xf4,                    // in ax,dx; hlt
    ];
    disk[..code.len()].copy_from_slice(&code);
    let r=run(boot(&disk,0).unwrap(),100).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.loaded.cpu.regs[0],0x1234_002a);
}

#[test]
fn sound_blaster_status_word_acknowledges_irq_without_consuming_the_reply(){
    let mut p=boot(&image(),0).unwrap();
    port_io(&mut p,0xee,0x226,1);
    port_io(&mut p,0xee,0x226,0); // queue reset reply AAh
    port_io(&mut p,0xee,0x22c,0xf2); // raise a DSP interrupt
    assert!(p.sb.pending_irq());
    let pic=p.speaker.pic.clone();
    let flags=p.cpu.eflags;
    // Both status ports ignore writes. Wider or misaligned probes still stop.
    assert_eq!(port_io(&mut p,0xef,0x22e,0x55aa),0x55aa);
    assert!(ports::transfer(&mut p,0xed,0x22e,4).is_err());
    assert!(ports::transfer(&mut p,0xed,0x22f,2).is_err());
    assert!(p.sb.pending_irq());
    assert_eq!(port_io(&mut p,0xed,0x22e,0xabcd_ffff),0xabcd_00aa);
    assert!(!p.sb.pending_irq());
    assert_eq!(p.speaker.pic,pic);
    assert_eq!(p.cpu.eflags,flags);
    assert_eq!(port_io(&mut p,0xec,0x22a,0),0xaa);
    assert_eq!(port_io(&mut p,0xed,0x22e,0xffff),0x002a);
}

#[test]
fn serial_word_probe_of_absent_com4_reads_the_open_bus(){
    let mut disk=image();
    let code=[
        0xfa,                           // cli
        0xba,0xee,0x02,                 // mov dx,02EEh (COM4 modem status)
        0x66,0xb8,0x00,0x00,0x34,0x12, // mov eax,12340000h
        0xed,0xf4,                      // in ax,dx; hlt
    ];
    disk[..code.len()].copy_from_slice(&code);
    let r=run(boot(&disk,0).unwrap(),100).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.loaded.cpu.regs[0],0x1234_ffff);
}

#[test]
fn serial_word_io_respects_uart_presence_and_register_boundaries(){
    let mut p=boot(&image(),0).unwrap();
    let flags=p.cpu.eflags;
    for base in [0x2f8,0x3e8,0x2e8]{
        for port in base..=base+6{
            assert_eq!(port_io(&mut p,0xef,port,0x55aa),0x55aa);
            assert_eq!(port_io(&mut p,0xed,port,0xabcd_0000),0xabcd_ffff);
        }
        assert!(ports::transfer(&mut p,0xed,base+7,2).is_err());
    }
    // On COM1 the same probe reads modem status in AL and scratch in AH.
    port_io(&mut p,0xef,0x3fe,0x5a00);
    assert_eq!(port_io(&mut p,0xed,0x3fe,0xabcd_0000),0xabcd_5ab0);
    // Reject a split across the UART boundary before overwriting scratch.
    p.cpu.regs[0]=0;
    assert!(ports::transfer(&mut p,0xef,0x3ff,2).is_err());
    assert_eq!(port_io(&mut p,0xec,0x3ff,0),0x5a);
    // With DLAB set the pair at offset zero addresses the baud divisor.
    port_io(&mut p,0xee,0x3fb,0x80);
    port_io(&mut p,0xef,0x3f8,0x1234);
    assert_eq!(port_io(&mut p,0xed,0x3f8,0),0x1234);
    assert!(p.com1.as_ref().unwrap().tx.is_empty());
    assert_eq!(p.cpu.eflags,flags);
    p.com1=None;
    assert_eq!(port_io(&mut p,0xed,0x3fe,0),0xffff);
}

#[test]
fn probes_of_absent_isa_cards_read_the_open_bus(){
    let mut disk=vec![0u8;1_228_800];disk[510]=0x55;disk[511]=0xaa;
    let mut p=boot(&disk,0).unwrap();
    // A word probe of an Ethernet card's data port: FFFFh, writes go nowhere.
    assert_eq!(port_io(&mut p,0xed,0x300,0x1234_0000),0x1234_ffff);
    port_io(&mut p,0xef,0x300,0x5555);
    // Sound Blaster addresses the card does not decode: FFh, writes ignored,
    // and its DSP still answers a reset.
    for port in [0x227,0x22b,0x22d]{
        assert_eq!(port_io(&mut p,0xec,port,0)&0xff,0xff,"{port:03x}h");
        port_io(&mut p,0xee,port,0x5a);
    }
    port_io(&mut p,0xee,0x226,1);port_io(&mut p,0xee,0x226,0);
    assert_eq!(port_io(&mut p,0xec,0x22a,0)&0xff,0xaa);
    // Outside a booted machine an unassigned word port still stops.
    let mut q=boot(&disk,0).unwrap();q.booted=false;q.cpu.regs[0]=0;
    assert!(ports::transfer(&mut q,0xed,0x300,2).is_err());
}

#[test]
fn dword_probes_of_unassigned_ports_read_the_open_bus(){
    let mut disk=vec![0u8;1_228_800];disk[510]=0x55;disk[511]=0xaa;
    let mut p=boot(&disk,0).unwrap();
    // Unassigned 32-bit reads return all-ones and writes are discarded.
    p.cpu.regs[0]=0x1234_5678;
    ports::transfer(&mut p,0xed,0x4200,4).unwrap();
    assert_eq!(p.cpu.regs[0],u32::MAX);
    p.cpu.regs[0]=0xdead_beef;
    ports::transfer(&mut p,0xef,0x4200,4).unwrap();
    assert_eq!(p.cpu.regs[0],0xdead_beef);
    // Accesses on or overlapping assigned or special ports still stop.
    for port in [0x0060,0x0cf7,0x03be,0xfffd]{
        p.cpu.regs[0]=0;
        let err=ports::transfer(&mut p,0xed,port,4).unwrap_err();
        assert!(err.contains("dword I/O"),"port {port:04x}h: {err}");
    }
    // Outside a booted machine an unassigned dword port still stops.
    let mut q=boot(&disk,0).unwrap();q.booted=false;q.cpu.regs[0]=0;
    let err=ports::transfer(&mut q,0xed,0x4200,4).unwrap_err();
    assert!(err.contains("dword I/O"),"{err}");
}

#[test]
fn polling_an_at_keyboard_observes_serial_refill_between_bytes(){
    let mut disk=vec![0u8;1_228_800];disk[510]=0x55;disk[511]=0xaa;
    let mut p=boot(&disk,0).unwrap();
    p.cpu.eflags&=!0x200;
    // A boot-time flush must see the latch empty even with a full host queue.
    for _ in 0..16{assert!(keyboard::key(&mut p,0x1e61).unwrap());}
    for i in 0..32{
        if i!=0{assert_eq!(port_io(&mut p,0xec,0x64,0)&1,0);}
        assert_eq!(port_io(&mut p,0xec,0x64,0)&1,1);
        assert_eq!(port_io(&mut p,0xec,0x64,0)&1,1,"status preserves unread data");
        assert_eq!(port_io(&mut p,0xec,0x60,0)&255,if i%2==0{0x1e}else{0x9e});
    }
    assert_eq!(port_io(&mut p,0xec,0x64,0)&1,0);
    assert!(keyboard::physical(&mut p,0x38,true,true,None).unwrap());
    assert_eq!(port_io(&mut p,0xec,0x64,0)&1,1);
    assert_eq!(port_io(&mut p,0xec,0x60,0)&255,0xe0);
    port_io(&mut p,0xee,0x60,0xee);
    assert_eq!(port_io(&mut p,0xec,0x64,0)&1,1);
    assert_eq!(port_io(&mut p,0xec,0x60,0)&255,0xee);
    assert!(keyboard::interrupt(&mut p,true).unwrap());
    assert_eq!(port_io(&mut p,0xec,0x60,0)&255,0x38);
}

#[test]
fn the_keyboard_interface_holds_keys_while_the_controller_disables_it(){
    let mut disk=vec![0u8;1_228_800];disk[510]=0x55;disk[511]=0xaa;
    let mut p=boot(&disk,0).unwrap();
    // Interrupts off: a port 64h read brings a waiting code in (polling).
    p.cpu.eflags&=!0x200;
    port_io(&mut p,0xee,0x64,0xad);
    assert!(keyboard::key(&mut p,0x1e61).unwrap());
    assert_eq!(port_io(&mut p,0xec,0x64,0)&1,0,"held while the interface is off");
    assert!(!keyboard::interrupt(&mut p,true).unwrap(),"no IRQ1 for a held code");
    port_io(&mut p,0xee,0x64,0xae);
    assert_eq!(port_io(&mut p,0xec,0x64,0)&1,1);
    assert_eq!(port_io(&mut p,0xec,0x60,0)&0xff,0x1e);
}

#[test]
fn a_diskette_change_raises_the_change_line_until_the_head_steps(){
    let mut disk=vec![0u8;1_228_800];disk[510]=0x55;disk[511]=0xaa;
    let mut p=boot(&disk,0).unwrap();
    let mut other=vec![0u8;1_228_800];other[512]=0x77;
    // Only a diskette of the drive's format, into a drive that is there.
    assert!(p.disks.change_floppy(0,crate::pc::disks::Disk::floppy(vec![0;1_474_560]).unwrap()).is_err());
    assert!(p.disks.change_floppy(1,crate::pc::disks::Disk::floppy(other.clone()).unwrap()).is_err());
    assert!(!p.disks.changed(0));
    p.disks.change_floppy(0,crate::pc::disks::Disk::floppy(other).unwrap()).unwrap();
    assert_eq!(p.disks.sector(0,1).unwrap()[0],0x77,"the new diskette's data");
    // INT 13h AH=16h: 06h (CF set) once, then 00h.
    for expect in [(6,1),(0,0)]{
        p.cpu.regs[0]=0x1600;p.cpu.regs[2]=0;bios_disk::int13(&mut p).unwrap();
        assert_eq!(((p.cpu.regs[0]>>8)&0xff,p.cpu.eflags&1),expect);
    }
    // The controller's digital input register (3F7h bit 7) for the drive
    // the DOR selects, until a seek.
    p.disks.change_floppy(0,crate::pc::disks::Disk::floppy(vec![0;1_228_800]).unwrap()).unwrap();
    crate::pc::fdc::Fdc::io(&mut p,0x3f2,false,0x1c).unwrap();
    assert_eq!(crate::pc::fdc::Fdc::io(&mut p,0x3f7,true,0).unwrap(),Some(0x80));
    crate::pc::fdc::Fdc::io(&mut p,0x3f2,false,0x1d).unwrap();
    assert_eq!(crate::pc::fdc::Fdc::io(&mut p,0x3f7,true,0).unwrap(),Some(0),"drive B: selected");
    crate::pc::fdc::Fdc::io(&mut p,0x3f2,false,0x1c).unwrap();
    for b in [0x0f,0x00,0x01]{crate::pc::fdc::Fdc::io(&mut p,0x3f5,false,b).unwrap();}
    assert_eq!(crate::pc::fdc::Fdc::io(&mut p,0x3f7,true,0).unwrap(),Some(0));
}

#[test]
fn the_console_changes_a_booted_machines_diskette(){
    let mut disk=vec![0u8;1_228_800];disk[510]=0x55;disk[511]=0xaa;
    let dir=std::env::temp_dir().join(format!("pil-diskettes-{}",std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (first,second)=(dir.join("boot.img"),dir.join("root.img"));
    let mut root=vec![0u8;1_228_800];root[0]=0x42;
    std::fs::write(&first,&disk).unwrap();std::fs::write(&second,&root).unwrap();
    let mut session=session::Session::new(boot(&disk,0).unwrap());
    session.boot_diskettes(vec![first,second]).unwrap();
    assert!(session.disk(b'A',Some("next")).unwrap().contains("2/2"));
    let p=session.machine().unwrap();
    assert!(p.disks.changed(0));assert_eq!(p.disks.sector(0,0).unwrap()[0],0x42);
    assert!(session.disk(b'A',Some("next")).is_err(),"no third diskette");
    // Dine's own DOS has no BIOS diskette to change this way.
    let dos=crate::dos::load(&[0xc3],"x.com").unwrap();
    assert!(session::Session::new(dos).boot_diskettes(vec![dir.join("boot.img")]).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `--rtc-year`: the CMOS year and century read through ports 70h/71h are
/// the chosen year's, for kernels that cannot read this century.
#[test]
fn the_rtc_runs_in_the_chosen_year(){
    let code:&[u8]=&[
        0xb0,0x09,0xe6,0x70,0xe4,0x71,0xa2,0x00,0x90,   // year -> [9000h]
        0xb0,0x32,0xe6,0x70,0xe4,0x71,0xa2,0x01,0x90,   // century -> [9001h]
        0xfa,0xf4,                                      // cli; hlt
    ];
    let mut disk=vec![0u8;1_474_560];
    disk[..code.len()].copy_from_slice(code);
    disk[510]=0x55;disk[511]=0xaa;
    let mut p=boot(&disk,0).unwrap();
    p.clock_offset=Some(0);
    assert!(p.set_rtc_year(1979).is_err());
    p.set_rtc_year(1993).unwrap();
    let r=run(p,1000).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.loaded.ram.load(0x9000,MemWidth::Word).unwrap(),0x1993);
}

/// A boot sector that programs the CRTC itself: cursor off through register
/// 0Ah (bit 5) and the start address through 0Ch/0Dh, then a word written
/// to 0040:004A. The display follows the registers and ignores the data
/// area, as the hardware does.
#[test]
fn a_booted_screen_follows_the_crtc_registers_not_the_bios_data_area(){
    let code:&[u8]=&[
        0xba,0xd4,0x03,                            // mov dx,3D4h
        0xb8,0x0a,0x20,0xef,                       // mov ax,200Ah; out dx,ax (cursor off)
        0xb8,0x0c,0x00,0xef,                       // mov ax,000Ch; out dx,ax (start high 00h)
        0xb8,0x0d,0x50,0xef,                       // mov ax,500Dh; out dx,ax (start low 50h: row 1)
        0x31,0xdb,0x8e,0xc3,                       // xor bx,bx; mov es,bx
        0x26,0xc7,0x06,0x4a,0x04,0x28,0x00,        // mov word [es:44Ah],40
        0xb8,0x00,0xb8,0x8e,0xc0,                  // mov ax,0B800h; mov es,ax
        0x26,0xc6,0x06,0xa0,0x00,b'R',             // mov byte [es:0A0h],'R' (row 1, column 0)
        0xfa,0xf4,                                 // cli; hlt
    ];
    let mut disk=vec![0u8;1_474_560];
    disk[..code.len()].copy_from_slice(code);
    disk[510]=0x55;disk[511]=0xaa;
    let r=run(boot(&disk,0).unwrap(),2000).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(host_console::cursor_shape(&r.loaded),None);
    let session=session::Session::new(r.loaded);
    let (cells,columns,_)=session.screen().unwrap();
    assert_eq!(columns,80);
    assert_eq!(cells[0],b'R');
}

#[test]
fn probe_scripts_parse_their_steps_and_refuse_unknown_ones(){
    let steps=parse_script("# comment\nprompt >\nscreen login:\ntype ls -l\\r\ntype a\\\\b\\s\nrun 1_000\nshow\nmark compile\n").unwrap();
    assert_eq!(steps,vec![
        ScriptStep::Prompt(">".into()),ScriptStep::Screen("login:".into()),
        ScriptStep::Type("ls -l\r".into()),ScriptStep::Type("a\\b ".into()),
        ScriptStep::Run(1000),ScriptStep::Show,ScriptStep::Mark("compile".into()),
    ]);
    assert!(parse_script("wait 5\n").unwrap_err().contains("line 1"));
    assert!(parse_script("run many\n").is_err());
    assert_eq!(parse_script("shot a.ppm\n").unwrap(),vec![ScriptStep::Shot("a.ppm".into())]);
    assert!(parse_script("shot\n").unwrap_err().contains("file name"));
    assert_eq!(parse_script("mouse on\nmouse 5 -3 1\n").unwrap(),vec![ScriptStep::MouseOn,ScriptStep::Mouse(5,-3,1)]);
    assert!(parse_script("mouse 1 2 9\n").unwrap_err().contains("0..3"));
}

#[test]
fn a_script_shot_writes_the_graphics_screen_and_refuses_text(){
    // Mode 13h through INT 10h, pixel (1,0) in colour 4 (red), then a loop.
    let code:&[u8]=&[
        0xb8,0x13,0x00,0xcd,0x10,                  // mov ax,13h; int 10h
        0xb8,0x00,0xa0,0x8e,0xc0,                  // mov ax,A000h; mov es,ax
        0x26,0xc6,0x06,0x01,0x00,0x04,             // mov byte [es:1],4
        0xeb,0xfe,                                 // jmp $
    ];
    let mut disk=vec![0u8;1_474_560];
    disk[..code.len()].copy_from_slice(code);disk[510]=0x55;disk[511]=0xaa;
    let file=std::env::temp_dir().join(format!("pil-shot-{}.ppm",std::process::id()));
    let name=file.to_string_lossy().into_owned();
    let script=parse_script(&format!("run 100000\nshot {name}\n")).unwrap();
    let report=script_probe(boot(&disk,0).unwrap(),1_000_000,&script,None,Default::default(),None).unwrap();
    assert!(report.contains(": 320x200, mode 13h,"),"{report}");
    let ppm=std::fs::read(&file).unwrap();std::fs::remove_file(&file).unwrap();
    let header=b"P6\n320 200\n255\n";
    assert_eq!(&ppm[..header.len()],header);
    assert_eq!(ppm.len(),header.len()+320*200*3);
    assert_eq!(&ppm[header.len()..header.len()+6],&[0,0,0,0xaa,0,0]);
    // A text screen has no picture: the script stops and says so.
    let mut text=vec![0u8;1_474_560];
    text[..2].copy_from_slice(&[0xeb,0xfe]);text[510]=0x55;text[511]=0xaa;
    let script=parse_script(&format!("run 1000\nshot {name}\n")).unwrap();
    let report=script_probe(boot(&text,0).unwrap(),1_000_000,&script,None,Default::default(),None).unwrap();
    assert!(report.contains("no graphics screen (display mode 03h)"),"{report}");
    assert!(!file.exists());
}

#[test]
fn a_script_types_into_a_booted_machine_and_waits_for_the_screen(){
    // A boot sector that echoes each key through INT 16h/INT 10h, after a
    // '>' prompt, forever.
    let code:&[u8]=&[
        0xb4,0x0e,0xb0,b'>',0xcd,0x10,             // mov ah,0Eh; mov al,'>'; int 10h
        0x31,0xc0,0xcd,0x16,                       // xor ax,ax; int 16h
        0xb4,0x0e,0xcd,0x10,                       // mov ah,0Eh; int 10h
        0xeb,0xf6,                                 // jmp back to xor ax,ax
    ];
    let mut disk=vec![0u8;1_474_560];
    disk[..code.len()].copy_from_slice(code);disk[510]=0x55;disk[511]=0xaa;
    let script=parse_script("prompt >\ntype hi\nscreen >hi\nmark typed\nshow\n").unwrap();
    let report=script_probe(boot(&disk,0).unwrap(),2_000_000,&script,None,Default::default(),None).unwrap();
    assert!(report.contains("-- mark typed:"),"{report}");
    assert!(report.lines().any(|l|l==">hi"),"{report}");
    assert!(report.contains("script done"),"{report}");
}

#[test]
fn a_tar_floppy_holds_a_ustar_archive_with_correct_checksums(){
    let dir=std::env::temp_dir().join(format!("pil-tar-floppy-{}",std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file=dir.join("hello.c");std::fs::write(&file,b"main(){}\n").unwrap();
    let image=tar_floppy(&[file.to_string_lossy().into_owned()],1_228_800).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(image.len(),1_228_800);
    assert_eq!(&image[..7],b"hello.c");
    assert_eq!(&image[257..263],b"ustar\0");
    assert_eq!(&image[124..136],b"00000000011\0");
    let mut header=image[..512].to_vec();header[148..156].copy_from_slice(b"        ");
    let sum:u32=header.iter().map(|&b|u32::from(b)).sum();
    assert_eq!(&image[148..156],format!("{sum:06o}\0 ").as_bytes());
    assert_eq!(&image[512..521],b"main(){}\n");
    assert!(image[1024..].iter().all(|&b|b==0));
    let big=dir.with_extension("big");
    assert!(tar_floppy(&[big.to_string_lossy().into_owned()],1_228_800).is_err());
}

#[test]
fn booted_com1_delivers_irq4_and_mouse_id_on_dtr_rts(){
    // Install INT 0Ch (IRQ4) handler at 0000:0500 that reads RBR, stores AL at
    // 0000:0520, sends EOI (20h -> 20h) and IRETs; enable OUT2|DTR|RTS + IER.RDA.
    let mut disk=vec![0u8;1_474_560];disk[510]=0x55;disk[511]=0xaa;
    let boot_code:&[u8]=&[
        0xfa,                                           // cli
        0x31,0xc0,0x8e,0xd8,                            // xor ax,ax; mov ds,ax
        0xc7,0x06,0x30,0x00,0x00,0x05,                  // mov word [0030h], 0500h (INT 0Ch IP)
        0xc7,0x06,0x32,0x00,0x00,0x00,                  // mov word [0032h], 0000h (INT 0Ch CS)
        0xba,0xf9,0x03,0xb0,0x01,0xee,                  // mov dx,3F9h; mov al,1; out dx,al (IER=RDA)
        0xba,0xfc,0x03,0xb0,0x0b,0xee,                  // mov dx,3FCh; mov al,0Bh; out dx,al (DTR|RTS|OUT2)
        0xfb,                                           // sti
        0xf4,                                           // hlt (wait for IRQ4)
        0xfa,0xf4,                                      // cli; hlt
    ];
    let isr:&[u8]=&[
        0xba,0xf8,0x03,0xec,                            // mov dx,3F8h; in al,dx
        0xa2,0x20,0x05,                                 // mov [0520h],al
        0xb0,0x20,0xe6,0x20,                            // mov al,20h; out 20h,al
        0xcf,                                           // iret
    ];
    disk[..boot_code.len()].copy_from_slice(boot_code);
    let mut session=session::Session::new(boot(&disk,0).unwrap());
    let (reply,_)=session.command(1,"mouse on").unwrap();
    assert!(reply.contains("\"ok\":true"),"{reply}");
    {
        let p=session.machine_mut().unwrap();
        // INT 33h stays zero in a booted machine (serial mouse only).
        assert_eq!(p.ram.load(0x33*4,MemWidth::Dword).unwrap(),0);
        p.ram.write_bytes(0x500,isr).unwrap();
    }
    session.run(100).unwrap();
    let p=session.machine().unwrap();
    assert_eq!(p.ram.load(0x520,MemWidth::Byte).unwrap(),u32::from(b'M'));
    assert!(session.com1_irq4>0);
    assert_eq!(session.ps2_irq12,0);
}

#[test]
fn absent_floppy_status_ports_preserve_reset_and_pending_command(){
    let mut p=boot(&image(),0).unwrap();
    port_io(&mut p,0xee,0x3f2,0);
    port_io(&mut p,0xee,0x3f0,0xdc);
    assert_eq!(port_io(&mut p,0xec,0x3f2,0),0);
    port_io(&mut p,0xee,0x3f2,4);
    port_io(&mut p,0xee,0x3f5,4);
    for port in [0x3f0,0x3f1]{
        port_io(&mut p,0xee,port,0xdc);
        assert_eq!(port_io(&mut p,0xec,port,0x1234_5600),0x1234_56ff);
    }
    assert_eq!(port_io(&mut p,0xec,0x3f2,0),4);
    assert_eq!(port_io(&mut p,0xec,0x3f4,0),0x90);
    port_io(&mut p,0xee,0x3f5,0);
    assert_eq!(port_io(&mut p,0xec,0x3f5,0),0x38);
}

#[test]
fn absent_tape_register_preserves_primary_floppy_command(){
    let mut p=boot(&image(),0).unwrap();
    assert_eq!(port_io(&mut p,0xec,0x3f3,0x1234_5600),0x1234_56ff);
    port_io(&mut p,0xee,0x3f2,4);
    port_io(&mut p,0xee,0x3f5,4); // SENSE DRIVE STATUS awaits drive number
    port_io(&mut p,0xee,0x3f3,0);
    assert_eq!(port_io(&mut p,0xec,0x3f3,0),0xff);
    assert_eq!(port_io(&mut p,0xec,0x3f2,0),4);
    assert_eq!(port_io(&mut p,0xec,0x3f4,0),0x90);
    port_io(&mut p,0xee,0x3f5,0);
    assert_eq!(port_io(&mut p,0xec,0x3f5,0),0x38);
}

#[test]
fn absent_secondary_floppy_probe_leaves_primary_fifo_alone(){
    let mut p=boot(&image(),0).unwrap();
    port_io(&mut p,0xee,0x3f2,4);
    port_io(&mut p,0xee,0x3f5,4);
    for port in 0x372..=0x375{
        port_io(&mut p,0xee,port,0);
        assert_eq!(port_io(&mut p,0xec,port,0),0xff);
    }
    assert_eq!(port_io(&mut p,0xec,0x3f4,0),0x90);
    port_io(&mut p,0xee,0x3f5,0);
    assert_eq!(port_io(&mut p,0xec,0x3f5,0),0x38);
}

#[test]
fn aux_irq_count_waits_for_guest_delivery(){
    let mut disk=image();
    disk[..3].copy_from_slice(&[0xfb,0xeb,0xfe]); // STI then spin
    let mut p=boot(&disk,0).unwrap();
    let vector=p.speaker.pic.slave_vector(4);
    p.ram.store(u32::from(vector)*4,MemWidth::Dword,0x500).unwrap();
    // Read AUX, acknowledge slave then master, IRET.
    p.ram.write_bytes(0x500,&[0xe4,0x60,0xb0,0x20,0xe6,0xa0,0xe6,0x20,0xcf]).unwrap();
    port_io(&mut p,0xee,0x21,0xfb);
    port_io(&mut p,0xee,0xa1,0xff);
    port_io(&mut p,0xee,0x64,0x60);
    port_io(&mut p,0xee,0x60,0x47);
    port_io(&mut p,0xee,0x64,0xd3);
    port_io(&mut p,0xee,0x60,0x08);
    assert!(p.speaker.ps2_mouse_irq_pending());
    let mut session=session::Session::new(p);
    session.run(64).unwrap();
    assert_eq!(session.ps2_irq12,0);
    port_io(session.machine_mut().unwrap(),0xee,0xa1,0xef);
    session.run(64).unwrap();
    assert_eq!((session.ps2_irq12,session.com1_irq4),(1,0));
    assert!(!session.machine().unwrap().speaker.ps2_mouse_irq_pending());
}

#[test]
fn shared_8042_keeps_irq1_data_visible_until_read(){
    let mut p=boot(&image(),0).unwrap();
    port_io(&mut p,0xee,0x64,0x60);
    port_io(&mut p,0xee,0x60,0x47); // enable both interrupts
    port_io(&mut p,0xee,0x21,0);
    assert!(keyboard::key(&mut p,0x1e61).unwrap());
    assert!(keyboard::interrupt(&mut p,true).unwrap());
    // An AUX byte arrives after IRQ1 entry but before the ISR reads status.
    port_io(&mut p,0xee,0x64,0xd3);
    port_io(&mut p,0xee,0x60,0x08);
    assert_eq!(port_io(&mut p,0xec,0x64,0)&0x21,1);
    assert!(!p.speaker.ps2_mouse_irq_pending());
    port_io(&mut p,0xee,0x20,0x20); // early EOI must not replace the make
    assert!(!keyboard::interrupt(&mut p,true).unwrap());
    assert_eq!(port_io(&mut p,0xec,0x60,0),0x1e);
    assert!(p.speaker.ps2_mouse_irq_pending());
    assert!(!keyboard::interrupt(&mut p,true).unwrap());
    assert_eq!(port_io(&mut p,0xec,0x64,0)&0x21,0x21);
    assert_eq!(port_io(&mut p,0xec,0x60,0),0x08);
    assert!(keyboard::interrupt(&mut p,true).unwrap());
    assert_eq!(port_io(&mut p,0xec,0x60,0),0x9e);
    assert!(!p.speaker.kbd.full()&&!p.speaker.kbd.pending());
}

#[test]
fn shared_8042_polling_preserves_aux_before_keyboard_ack_and_scan(){
    let mut p=boot(&image(),0).unwrap();
    p.cpu.eflags&=!0x200;
    port_io(&mut p,0xee,0x64,0xd3);
    port_io(&mut p,0xee,0x60,0x08);
    assert!(keyboard::physical(&mut p,0x20,false,true,None).unwrap());
    assert_eq!(port_io(&mut p,0xec,0x64,0)&0x21,0x21);
    port_io(&mut p,0xee,0x60,0xf4);
    for (status,data) in [(0x21,0x08),(1,0xfa),(1,0x20)]{
        assert_eq!(port_io(&mut p,0xec,0x64,0)&0x21,status);
        assert_eq!(port_io(&mut p,0xec,0x60,0),data);
    }
    assert_eq!(port_io(&mut p,0xec,0x64,0)&1,0);
}

#[test]
fn booted_keyboard_controller_reports_unlocked_with_and_without_data(){
    let mut p=boot(&image(),0).unwrap();
    assert_eq!(port_io(&mut p,0xec,0x64,0)&0x31,0x10);
    port_io(&mut p,0xee,0x64,0x20);
    assert_eq!(port_io(&mut p,0xec,0x64,0)&0x31,0x11);
    port_io(&mut p,0xec,0x60,0);
    port_io(&mut p,0xee,0x64,0xd3);
    port_io(&mut p,0xee,0x60,0xab);
    assert_eq!(port_io(&mut p,0xec,0x64,0)&0x31,0x31);
    assert_eq!(port_io(&mut p,0xec,0x60,0),0xab);
    assert_eq!(port_io(&mut p,0xec,0x64,0)&0x31,0x10);
}

#[test]
fn booted_int15_4f_keyboard_intercept_preserves_registers_sets_carry_and_returns(){
    let code:&[u8]=&[
        0xb8,0x1e,0x4f,             // mov ax, 4f1eh
        0xbb,0x34,0x12,             // mov bx, 1234h
        0xb9,0x78,0x56,             // mov cx, 5678h
        0xba,0xbc,0x9a,             // mov dx, 9abch
        0xbe,0x11,0x11,             // mov si, 1111h
        0xbf,0x22,0x22,             // mov di, 2222h
        0xbd,0x33,0x33,             // mov bp, 3333h
        0xf8,                       // clc
        0xcd,0x15,                  // int 15h
        0x9c,                       // pushf
        0x8f,0x06,0x00,0x06,        // pop word ptr [0600h]
        0xa3,0x02,0x06,             // mov [0602h], ax
        0xb0,0x9e,                  // mov al, 9eh
        0xf9,                       // stc
        0xcd,0x15,                  // int 15h
        0x9c,                       // pushf
        0x8f,0x06,0x04,0x06,        // pop word ptr [0604h]
        0xa3,0x06,0x06,             // mov [0606h], ax
        0xfa,0xf4,                  // cli; hlt
    ];
    let mut disk=vec![0u8;1_474_560];
    disk[..code.len()].copy_from_slice(code);
    disk[510]=0x55;disk[511]=0xaa;

    let check=|r:crate::dos::Probe|{
        assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
        assert_eq!(r.exception_count,0);
        assert_eq!(r.dos_calls,2);
        assert_eq!(r.loaded.ram.load(0x0600,MemWidth::Word).unwrap()&1,1);
        assert_eq!(r.loaded.ram.load(0x0602,MemWidth::Word).unwrap(),0x4f1e);
        assert_eq!(r.loaded.ram.load(0x0604,MemWidth::Word).unwrap()&1,1);
        assert_eq!(r.loaded.ram.load(0x0606,MemWidth::Word).unwrap(),0x4f9e);
        assert_eq!(r.loaded.cpu.regs[0]&0xffff,0x4f9e);
        assert_eq!(r.loaded.cpu.regs[3]&0xffff,0x1234);
        assert_eq!(r.loaded.cpu.regs[1]&0xffff,0x5678);
        assert_eq!(r.loaded.cpu.regs[2]&0xffff,0x9abc);
        assert_eq!(r.loaded.cpu.regs[4]&0xffff,0x7c00);
        assert_eq!(r.loaded.cpu.regs[5]&0xffff,0x3333);
        assert_eq!(r.loaded.cpu.regs[6]&0xffff,0x1111);
        assert_eq!(r.loaded.cpu.regs[7]&0xffff,0x2222);
    };

    // Direct BIOS IVT entry path on a booted machine.
    let p=boot(&disk,0).unwrap();
    check(run(p,200).unwrap());

    // Guest-hooked INT 15h chaining back to the BIOS entry.
    let mut p=boot(&disk,0).unwrap();
    let entry=vectors::entry(0x15);
    p.ram.store(0x15*4,MemWidth::Dword,0x0000_0700).unwrap();
    p.ram.write_bytes(0x0700,&[0xea,entry as u8,(entry>>8)as u8,(entry>>16)as u8,(entry>>24)as u8]).unwrap();
    check(run(p,200).unwrap());
}

#[test]
fn jump_to_reset_vector_reboots_machine_without_invalid_opcode(){
    let mut disk=vec![0u8;1440*1024];
    let code:[u8;80]=[
        0x31,0xc0,0x8e,0xd8,0x8e,0xc0,          // xor ax,ax; mov ds,ax; mov es,ax
        0xbb,0x00,0x80,                         // mov bx,8000h
        0xb8,0x01,0x02,0xb9,0x02,0x00,0xba,0x00,0x00,0xcd,0x13, // read cyl0,sec2
        0x80,0x3e,0x00,0x80,0x52,               // cmp byte [8000h],'R'
        0x74,0x20,                              // jz rebooted
        0xc6,0x06,0x00,0x80,0x52,               // mov byte [8000h],'R'
        0xb8,0x01,0x03,0xcd,0x13,               // write cyl0,sec2
        0xb0,0x02,0xe6,0x92,                    // out 92h,2 (enable A20)
        0xc7,0x06,0x00,0x90,0xef,0xbe,          // mov word [9000h],0beefh
        0xc7,0x06,0x84,0x00,0x78,0x56,          // dirty INT 21h vector
        0xfa,                                   // cli
        0xea,0x00,0x00,0xff,0xff,               // jmp far FFFF:0000h
        // rebooted:
        0xa1,0x00,0x90,0x09,0xc0,0x75,0x07,     // mov ax,[9000h]; or ax,ax; jnz fail
        0xb8,0x52,0x0e,0xcd,0x10,0xeb,0x05,     // int 10h 'R'; jmp halt
        0xb8,0x46,0x0e,0xcd,0x10,               // fail: int 10h 'F'
        0xfa,0xf4,                              // halt: cli; hlt
    ];
    disk[..code.len()].copy_from_slice(&code);
    disk[510..512].copy_from_slice(&[0x55,0xaa]);
    let p=boot(&disk,0).unwrap();
    let result=run(p,5_000).unwrap();
    assert!(matches!(&result.stop,Stop::Monitor(s) if s.contains("HLT with IF=0")),"{:?}",result.stop);
    assert_eq!(result.instructions.get("BIOS reset (F000:E05B)"),Some(&1));
    assert!(!result.loaded.ram.a20_enabled());
    assert_eq!(result.loaded.ram.load(0x21*4,MemWidth::Dword).unwrap(),0);
    assert_eq!(screen_lines(&result.loaded)[0],"R");
}

#[test]
fn int_68h_returns_cleanly_via_bios_iret_without_exceptions(){
    let mut disk=vec![0u8;1440*1024];
    let code:[u8;33]=[
        0xb8,0x8e,0x4f,             // mov ax,4f8eh
        0xbf,0x85,0x10,             // mov di,1085h
        0xcd,0x68,                  // int 68h
        0x3d,0x8e,0x4f,0x75,0x0d,   // cmp ax,4f8eh; jnz fail
        0x81,0xff,0x85,0x10,0x75,0x07, // cmp di,1085h; jnz fail
        0xb8,0x4f,0x0e,0xcd,0x10,0xeb,0x05, // mov ax,0e4fh ('O'); int 10h; jmp halt
        0xb8,0x46,0x0e,0xcd,0x10,   // fail: mov ax,0e46h ('F'); int 10h
        0xfa,0xf4,                  // halt: cli; hlt
    ];
    disk[..code.len()].copy_from_slice(&code);
    disk[510..512].copy_from_slice(&[0x55,0xaa]);
    let p=boot(&disk,0).unwrap();
    let result=run(p,1_000).unwrap();
    assert!(matches!(&result.stop,Stop::Monitor(s) if s.contains("HLT with IF=0")),"{:?}",result.stop);
    assert!(result.exceptions.is_empty(),"unexpected exceptions: {:?}",result.exceptions);
    assert_eq!(result.loaded.cpu.regs[7]&0xffff,0x1085);
    assert_eq!(screen_lines(&result.loaded)[0],"O");
}

#[test]
fn boot_invalid_opcode_stops_before_dummy_iret_and_respects_cpu_model(){
    let mut disk=image();
    // BSWAP EAX is unavailable on a 386. A 486 can reach CLI; HLT.
    disk[..5].copy_from_slice(&[0x66,0x0f,0xc8,0xfa,0xf4]);
    let r=run(boot(&disk,0).unwrap(),16).unwrap();
    assert!(matches!(&r.stop,Stop::Fault(m) if m.contains("unhandled #UD")&&m.contains("CPU 386")),"{:?}",r.stop);
    assert_eq!((r.loaded.cpu.eip,r.loaded.cpu.regs[4]),(0x7c00,0x7c00));
    let mut p=boot(&disk,0).unwrap();
    p.image.cpu_model=crate::address::CpuModel::I486Dx;
    p.cpu.regs[0]=0x12345678;
    let r=run(p,16).unwrap();
    assert_eq!(r.loaded.cpu.regs[0],0x78563412);
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
}

#[test]
fn boot_invalid_opcode_reaches_guest_handler_in_relocated_ivt(){
    let mut disk=image();
    disk[..4].copy_from_slice(&[0x0f,0x0b,0xfa,0xf4]);
    let mut p=boot(&disk,0).unwrap();
    p.image.tables[1]=(0x3ff,0x1000);
    p.ram.store(0x1000+6*4,MemWidth::Dword,0x600).unwrap();
    p.ram.write_bytes(0x600,&[0xbb,0x34,0x12,0xfa,0xf4]).unwrap();
    let r=run(p,16).unwrap();
    assert_eq!(r.exception_count,1);
    assert_eq!(r.loaded.cpu.regs[3],0x1234);
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
}

#[test]
fn boot_program_can_select_special_mask_and_read_both_pic_isrs(){
    let mut disk=image();
    let code=[
        0xfa,                         // CLI
        0xb0,0x6b,0xe6,0x20,0xe6,0xa0, // OCW3 special mask and ISR selection
        0xe4,0x20,0x88,0xc3,          // IN AL,20h; MOV BL,AL
        0xe4,0xa0,0x88,0xc7,          // IN AL,A0h; MOV BH,AL
        0xb0,0x48,0xe6,0x20,0xe6,0xa0, // restore normal mode
        0xf4,
    ];
    disk[..code.len()].copy_from_slice(&code);
    let mut p=boot(&disk,0).unwrap();
    p.speaker.pic.acknowledge_slave(6);
    let r=run(p,32).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.loaded.cpu.regs[3]&0xffff,0x4004);
}


#[test]
fn vm86_reflected_bios_timer_executes_rom_and_returns_through_monitor(){
    // A monitor reflects IRQ0 to the saved BIOS vector, with a V86 interrupt
    // frame. Its DPL3 INT 1Ch gate records the hook and IRETD returns to the
    // ROM wrapper; the TSS bitmap permits the BIOS's PIC EOI.
    for (initial,want,rollover) in [(7,8,0),(TICKS_PER_DAY-1,0,1)]{
        let mut p=boot(&image(),0).unwrap();
        p.history=history::History::new(32);
        p.clock_offset=None;
        p.image.real_mode=false;p.image.msw|=1;
        p.image.tables=[(23,0x1000),(0x1c*8+7,0x2000)];
        for (n,d) in [0u64,0x00cf9a000000ffff,0x00cf92000000ffff].iter().enumerate(){
            p.ram.write_bytes(0x1000+8*n as u32,&d.to_le_bytes()).unwrap();
        }
        let gate=0x0000_ee00_0008_5000u64;
        p.ram.write_bytes(0x2000+0x1c*8,&gate.to_le_bytes()).unwrap();
        p.image.ldt_tr[1]=crate::address::SystemSegment{selector:0x18,base:0x3000,limit:0x8f,kind:0x0b};
        p.ram.store(0x3004,MemWidth::Dword,0x7000).unwrap();
        p.ram.store(0x3008,MemWidth::Word,0x10).unwrap();
        p.ram.store(0x3066,MemWidth::Word,0x68).unwrap();
        p.ram.write_bytes(0x3068,&[0;0x28]).unwrap();
        // MOV AX,10h; MOV DS,AX; INC BYTE [6000h]; IRETD.
        // V86 interrupt entry nulls DS; the monitor loads a writable segment.
        p.ram.write_bytes(0x5000,&[0x66,0xb8,0x10,0x00,0x8e,0xd8,0xfe,0x05,0x00,0x60,0x00,0x00,0xcf]).unwrap();
        p.ram.write_bytes(0x7c00,&[0xeb,0xfe]).unwrap();
        p.selectors=[0,0xf000,0,0x123,0,0];p.image.selectors=p.selectors;
        p.image.segments=p.selectors.map(SegmentCache::v86);
        p.cpu.eip=0xf018;p.cpu.eflags=0x23002;
        p.cpu.regs[0]=0x12345678;p.cpu.regs[4]=0x9000;
        for (i,w) in [0x7c00,0,0x3002].into_iter().enumerate(){
            p.ram.store(0x9000+2*i as u32,MemWidth::Word,w).unwrap();
        }
        p.ram.store(0x46c,MemWidth::Dword,initial).unwrap();
        p.ram.store(0x470,MemWidth::Byte,0).unwrap();
        p.speaker.pic.raise_timer();p.speaker.pic.acknowledge_timer();
        let r=run(p,64).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
        assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
        let mut p=r.loaded;
        assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
        assert_eq!((p.cpu.regs[0],p.selectors[3],p.cpu.eflags),(0x12345678,0x123,0x23002));
        assert_eq!(p.ram.load(0x46c,MemWidth::Dword).unwrap(),want);
        assert_eq!(p.ram.load(0x470,MemWidth::Byte).unwrap(),rollover);
        assert_eq!(p.ram.load(0x6000,MemWidth::Byte).unwrap(),1);
        p.speaker.pic.write(0x20,0x0b).unwrap();
        assert_eq!(p.speaker.pic.read(0x20)&1,0);
    }
}

fn vm86_disk_frame()->Loaded{
    let mut p=boot(&image(),0).unwrap();
    p.history=history::History::new(32);
    p.clock_offset=None;
    p.image.real_mode=false;p.image.msw|=1;
    p.selectors=[0,0xf000,0,0x123,0,0];p.image.selectors=p.selectors;
    p.image.segments=p.selectors.map(SegmentCache::v86);
    p.cpu.eip=0xf039;p.cpu.eflags=0x23002;
    p.cpu.regs[4]=0x9000;
    p.ram.write_bytes(0x7c00,&[0xeb,0xfe]).unwrap();
    for (i,w) in [0x7c00,0,0x3202].into_iter().enumerate(){
        p.ram.store(0x9000+2*i as u32,MemWidth::Word,w).unwrap();
    }
    p
}

fn trap_vm86_io(p:&mut Loaded){
    // GDT + #GP gate (0x5000) + TSS (0x3000) whose I/O bitmap denies ports 0..3FFh.
    p.image.tables=[(23,0x1000),(14*8+7,0x2000)];
    for (n,d) in [0u64,0x00cf9a000000ffff,0x00cf92000000ffff].iter().enumerate(){
        p.ram.write_bytes(0x1000+8*n as u32,&d.to_le_bytes()).unwrap();
    }
    p.ram.write_bytes(0x2000+13*8,&0x0000_8e00_0008_5000u64.to_le_bytes()).unwrap();
    p.image.ldt_tr[1]=crate::address::SystemSegment{selector:0x18,base:0x3000,limit:0xf0,kind:0x0b};
    p.ram.store(0x3004,MemWidth::Dword,0x7000).unwrap();
    p.ram.store(0x3008,MemWidth::Word,0x10).unwrap();
    p.ram.store(0x3066,MemWidth::Word,0x68).unwrap();
    p.ram.write_bytes(0x3068,&[0xff;0x80]).unwrap();
    p.ram.store(0x6000,MemWidth::Byte,0).unwrap();
    // #GP handler: record trap at 0x6000 and halt.
    p.ram.write_bytes(0x5000,&[
        0x50,0x66,0xb8,0x10,0x00,0x8e,0xd8,
        0xc6,0x05,0x00,0x60,0x00,0x00,0x01,
        0x58,0x83,0xc4,0x04,0xfa,0xf4,
    ]).unwrap();
}

#[test]
fn vm86_fixed_disk_chs_reaches_the_task_file_and_transfers_once(){
    use crate::pc::disks::Disk;
    for unit in 0..=1u8{
        let mut p=vm86_disk_frame();
        for n in 0..=unit{
            let mut data=vec![0;2*16*63*512];
            data[((16+3)*63+4)*512]=0x70+n;
            p.disks.attach(0x80+n,Disk::fixed(data).unwrap()).unwrap();
        }
        p.cpu.regs[..4].copy_from_slice(&[0x12340202,0x0105,0x0380+u32::from(unit),0x8000]);
        let r=run(p,64).unwrap();
        assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
        let mut p=r.loaded;
        assert_eq!((p.selectors[1],p.cpu.regs[4],p.cpu.eflags),(0,0x9006,0x23202));
        assert_eq!(&p.cpu.regs[..4],&[0x12340002,0x0105,0x0380+u32::from(unit),0x8000]);
        assert_eq!(p.ram.load(0x8000,MemWidth::Byte).unwrap(),0x70+u32::from(unit));
        let regs:Vec<_>=(0x1f2..=0x1f6).map(|port|
            crate::pc::ata::Ata::io(&mut p,port,true,false,0).unwrap().unwrap()).collect();
        assert_eq!(regs,[2,5,1,0,0xa3+16*u16::from(unit)]);
        assert_eq!(p.disks.fixed_unit(unit).unwrap().bytes_read,1024);
        assert_eq!(p.ata.activity()[usize::from(unit)].commands,0);
    }
}

#[test]
fn vm86_fixed_disk_translated_and_extended_reads_program_lba_once(){
    use crate::pc::disks::Disk;
    let path=std::env::temp_dir().join(format!("pil-lba-{}.img",std::process::id()));
    let file=std::fs::File::create_new(&path).unwrap();
    file.set_len(1025*16*63*512).unwrap();
    drop(file);
    for extended in [false,true]{
        let mut p=vm86_disk_frame();
        p.disks.attach(0x80,Disk::fixed(vec![0;16*63*512]).unwrap()).unwrap();
        p.disks.attach(0x81,Disk::open_fixed(&path,true).unwrap()).unwrap();
        let lba:u32=(257*32+27)*63+4;
        p.cpu.regs[..4].copy_from_slice(&[0x12340202,0x0145,0xabcd1b81,0x8000]);
        if extended{
            p.cpu.regs[0]=0x12344200;
            p.cpu.regs[6]=0x100;
            p.ram.write_bytes(0x1330,&[16,0,2,0,0,0x80,0,0]).unwrap();
            p.ram.store(0x1338,MemWidth::Dword,lba).unwrap();
            p.ram.store(0x133c,MemWidth::Dword,0).unwrap();
        }
        let mut expected=p.cpu.regs;
        expected[0]&=!0xff00;
        expected[4]+=6;
        let r=run(p,80).unwrap();
        assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
        let mut p=r.loaded;
        assert_eq!(p.cpu.regs,expected);
        assert_eq!((p.selectors[1],p.cpu.eflags),(0,0x23202));
        let regs:Vec<_>=(0x1f2..=0x1f6).map(|port|
            crate::pc::ata::Ata::io(&mut p,port,true,false,0).unwrap().unwrap()).collect();
        let [lo,mid,hi,_]=lba.to_le_bytes();
        assert_eq!(regs,[2,lo.into(),mid.into(),hi.into(),0xf0]);
        assert_eq!(p.disks.fixed_unit(1).unwrap().bytes_read,1024);
        assert_eq!(p.ata.activity()[1].commands,0);
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn vm86_fixed_disk_extended_write_traps_before_transfer(){
    let mut p=vm86_disk_frame();
    p.disks.attach(0x80,crate::pc::disks::Disk::fixed(vec![0;16*63*512]).unwrap()).unwrap();
    trap_vm86_io(&mut p);
    p.cpu.eflags=0x20002;
    p.cpu.regs[0]=0x4300;
    p.cpu.regs[2]=0x80;
    p.cpu.regs[6]=0x100;
    p.ram.write_bytes(0x1330,&[16,0,1,0,0,0x80,0,0,4,0,0,0,0,0,0,0]).unwrap();
    let r=run(p,64).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.exceptions.len(),1);
    assert_eq!(r.exceptions[0].vector,13);
    assert_eq!(r.loaded.cpu.regs[2]&0xffff,0x1f2);
    assert_eq!(r.loaded.disks.fixed().unwrap().bytes_written,0);
}

#[test]
fn vm86_fixed_disk_io_traps_before_bios_transfer(){
    let mut p=vm86_disk_frame();
    p.disks.attach(0x80,crate::pc::disks::Disk::fixed(vec![0;16*63*512]).unwrap()).unwrap();
    trap_vm86_io(&mut p);
    p.cpu.eflags=0x20002;
    p.cpu.regs[..4].copy_from_slice(&[0x0301,1,0x80,0x8000]);
    let r=run(p,64).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.exceptions.len(),1);
    assert_eq!(r.exceptions[0].vector,13);
    assert_eq!(r.loaded.cpu.regs[2]&0xffff,0x1f2);
    assert_eq!(r.loaded.disks.fixed().unwrap().bytes_written,0);
}

#[test]
fn vm86_disk_bios_missing_drive_returns_error_through_saved_flags(){
    let mut p=vm86_disk_frame();
    // Try a CHS write to a non-existent fixed disk; no media is modified.
    p.cpu.regs[0]=0x0301;p.cpu.regs[1]=1;p.cpu.regs[2]=0x81;
    let r=run(p,2).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0]&0xffff,0x0101);
    assert_eq!(p.cpu.eflags,0x23203);
    assert_eq!(p.ram.load(0x474,MemWidth::Byte).unwrap(),1);
    assert_eq!(p.disks.get(0).unwrap().bytes_written,0);
}

#[test]
fn vm86_disk_bios_uses_guest_pages_and_preserves_caller_flags(){
    let mut p=vm86_disk_frame();
    // First 4 MiB: user-readable/writable identity mapping, except the
    // guest's sector buffer at linear 8000h maps to physical 18000h.
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    for i in 0..1024u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
    p.ram.store(0x2000+4*8,MemWidth::Dword,0x18007).unwrap();
    p.image.paging=true;p.image.controls[1]=0x1000;
    p.cpu.regs[0]=0x0201;p.cpu.regs[1]=2;p.cpu.regs[2]=0;
    p.cpu.regs[3]=0x8000;
    p.ram.store(0x9004,MemWidth::Word,0x3203).unwrap();
    let r=run(p,2).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0]&0xffff,1);
    assert_eq!(p.cpu.eflags,0x23202);
    assert_eq!(p.ram.load(0x18000,MemWidth::Byte).unwrap(),u32::from(b'X'));
    assert_eq!(p.ram.load(0x8000,MemWidth::Byte).unwrap(),0);
}

#[test]
fn vm86_disk_callback_does_not_intercept_a_remapped_rom_address(){
    let mut p=vm86_disk_frame();
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    // The guest supplies its own page, even with identical callback bytes.
    p.ram.store(0x2000+4*0xff,MemWidth::Dword,0x18007).unwrap();
    p.ram.write_bytes(0x18039,&[0xf4,0x13,0xcf]).unwrap();
    p.image.paging=true;p.image.controls[1]=0x1000;
    p.ram.set_paging(p.image.segment_state().ram_paging());
    let before=p.cpu.clone();
    assert!(!crate::bios::disk::vm86_entry(&mut p).unwrap());
    assert_eq!(p.cpu,before);
}

#[test]
fn vm86_disk_bios_accepts_exact_and_patched_rom_shadow_not_modified_entry(){
    for patch_at in [None,Some(0x40u32),Some(0x3au32)]{
        let mut p=vm86_disk_frame();
        let copy=p.ram.bytes()[0xff000..0x100000].to_vec();
        p.ram.write_bytes(0x18000,&copy).unwrap();
        if let Some(off)=patch_at{p.ram.store(0x18000+off,MemWidth::Byte,0x90).unwrap();}
        p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
        for i in 0..1024u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
        // User-readable, read-only shadow page. Stack/BDA stay writable.
        p.ram.store(0x2000+4*0xff,MemWidth::Dword,0x18005).unwrap();
        p.image.paging=true;p.image.controls[1]=0x1000;
        p.cpu.regs[0]=0x0301;p.cpu.regs[1]=8;p.cpu.regs[2]=0x0a90;
        if patch_at==Some(0x3a){
            p.ram.set_paging(p.image.segment_state().ram_paging());
            let before=p.cpu.clone();
            assert!(!crate::bios::disk::vm86_entry(&mut p).unwrap());
            assert_eq!(p.cpu,before);
            // Capture the same physical address even if the callback is rejected.
            let site=ExceptionSite::capture(&p,13,"shadow probe");
            assert!(site.diagnostic.contains(r#""instruction_physical":98361"#),"{:?}",site);
        }else{
            let r=run(p,2).unwrap();
            assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
            assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
            let p=r.loaded;
            assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
            assert_eq!(p.cpu.regs[0]&0xffff,0x0101);
            assert_eq!(p.cpu.eflags,0x23203);
            assert_eq!(p.ram.load(0x474,MemWidth::Byte).unwrap(),1);
            assert_eq!(p.disks.get(0).unwrap().bytes_written,0);
        }
    }
}

#[test]
fn boot_vga_input_status_zero_reads_without_changing_misc_output(){
    let mut disk=image();
    let code=[
        0xfa,                            // CLI
        0xba,0xc2,0x03,                  // MOV DX,03C2h
        0x66,0xb8,0xff,0x56,0x34,0x12, // MOV EAX,123456FFh
        0xec,                            // IN AL,DX (Input Status 0)
        0x66,0xa3,0x00,0x90,            // MOV [9000h],EAX
        0xb0,0x66,0xee,                 // write misc output: mono bank
        0xec,0xa2,0x04,0x90,            // read status, not misc output
        0xba,0xcc,0x03,0xec,             // read misc output separately
        0xa2,0x05,0x90,
        0xf4,
    ];
    disk[..code.len()].copy_from_slice(&code);
    let r=run(boot(&disk,0).unwrap(),64).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    let p=r.loaded;
    assert_eq!(p.ram.load(0x9000,MemWidth::Dword).unwrap(),0x12345610);
    assert_eq!(p.ram.load(0x9004,MemWidth::Byte).unwrap(),0x10);
    assert_eq!(p.ram.load(0x9005,MemWidth::Byte).unwrap(),0x66);
    assert!(!p.vga.color_io());
}

#[test]
fn boot_vga_feature_control_reads_and_writes_selected_bank(){
    let mut disk=image();
    let code=[
        0xfa,                           // CLI
        0xba,0xca,0x03,                 // MOV DX,03CAh
        0x66,0xb8,0xff,0x56,0x34,0x12, // MOV EAX,123456FFh
        0xec,                           // IN AL,DX
        0x66,0xa3,0x00,0x90,           // MOV [9000h],EAX
        0xba,0xda,0x03,0xb0,0xff,0xee, // OUT 03DAh,FFh
        0xba,0xca,0x03,0xec,0xa2,0x04,0x90,
        0xba,0xba,0x03,0x30,0xc0,0xee, // inactive mono bank
        0xba,0xca,0x03,0xec,0xa2,0x05,0x90,
        0xba,0xc2,0x03,0xb0,0x66,0xee, // select mono
        0xba,0xba,0x03,0x30,0xc0,0xee,
        0xba,0xca,0x03,0xec,0xa2,0x06,0x90,
        0xf4,
    ];
    disk[..code.len()].copy_from_slice(&code);
    let r=run(boot(&disk,0).unwrap(),64).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    let p=r.loaded;
    assert_eq!(p.ram.load(0x9000,MemWidth::Dword).unwrap(),0x12345600);
    assert_eq!(p.ram.load(0x9004,MemWidth::Byte).unwrap(),8);
    assert_eq!(p.ram.load(0x9005,MemWidth::Byte).unwrap(),8);
    assert_eq!(p.ram.load(0x9006,MemWidth::Byte).unwrap(),0);
}

#[test]
fn vm86_video_bios_far_chain_sets_and_queries_planar_mode(){
    let mut p=vm86_disk_frame();
    // V86 monitor's PUSHF / CALL FAR to the original video BIOS, followed
    // by a second call querying the resulting mode. No privileged HLT.
    p.ram.write_bytes(0x7c00,&[
        0x9c,0x9a,0x30,0xf0,0x00,0xf0,
        0xb8,0x00,0x0f,
        0x9c,0x9a,0x30,0xf0,0x00,0xf0,
        0xeb,0xfe,
    ]).unwrap();
    p.selectors[1]=0;p.image.selectors[1]=0;p.image.segments[1]=SegmentCache::v86(0);
    p.cpu.eip=0x7c00;p.cpu.regs[0]=0x12340010;p.cpu.eflags=0x23046;
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    for i in 0..1024u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
    p.image.paging=true;p.image.controls[1]=0x1000;
    let r=run(p,80_000).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    assert_eq!(r.instructions.get("V86 BIOS INT 10h ROM callback"),Some(&1));
    let p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c0f,0x9000));
    assert_eq!(p.cpu.regs[0],0x12345010);
    assert_eq!(p.cpu.eflags,0x23046);
    assert_eq!(p.ram.load(0x449,MemWidth::Byte).unwrap(),0x10);
    assert_eq!(p.ram.load(0x44a,MemWidth::Word).unwrap(),80);
    assert_eq!(p.ram.load(0x485,MemWidth::Word).unwrap(),14);
    assert!(p.ram.planar().is_some());
}

#[test]
fn vm86_video_bios_rejects_replacement_page_and_unmodelled_service(){
    let mut p=vm86_disk_frame();
    let cb=u32::from(crate::bios::vectors::VIDEO_CALLBACK_OFFSET);
    p.cpu.eip=cb;p.cpu.regs[0]=0x0010;
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    p.ram.store(0x2000+4*0xff,MemWidth::Dword,0x18007).unwrap();
    p.ram.write_bytes(0x18000+(cb-0xf000),&[0xf4,0x10,0xcf]).unwrap();
    p.image.paging=true;p.image.controls[1]=0x1000;
    p.ram.set_paging(p.image.segment_state().ram_paging());
    let before=p.cpu.clone();
    assert!(!crate::bios::services::vm86_video_entry(&mut p).unwrap());
    assert_eq!(p.cpu,before);
    p.ram.set_paging(None);p.image.paging=false;
    p.cpu.regs[0]=0x9900;
    let before=p.cpu.clone();
    let err=crate::bios::services::vm86_video_entry(&mut p).unwrap_err();
    assert!(matches!(&err,crate::bios::services::Vm86CallbackError::Service(message) if message.contains("AH=99h")),"{err:?}");
    assert_eq!(p.cpu,before);
}

#[test]
fn vm86_keyboard_status_returns_zf_without_consuming_key(){
    for (ah,key) in [(1,None),(1,Some(0x1e61)),(0x11,None),(0x11,Some(0x1e61))]{
        let mut p=vm86_disk_frame();
        p.cpu.eip=0xf042;
        p.cpu.regs[0]=0x12340000|(ah<<8);
        p.ram.store(0x9004,MemWidth::Word,0x3243).unwrap();
        if let Some(key)=key{assert!(crate::bios::console::enqueue(&mut p,key).unwrap());}
        let before=crate::bios::console::ring(&p).unwrap();
        let r=run(p,16).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
        assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
        let p=r.loaded;
        assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
        assert_eq!(p.cpu.eflags,if key.is_some(){0x23203}else{0x23243});
        assert_eq!(p.cpu.regs[0],0x12340000|key.map(u32::from).unwrap_or(ah<<8));
        assert_eq!(crate::bios::console::ring(&p).unwrap(),before);
    }
}

#[test]
fn boot_and_vm86_information_queries_return_current_bda_and_preserve_flags(){
    for (vector,at,value) in [(0x11,0x410,0x1266),(0x12,0x413,0x027f)]{
        let mut p=boot(&image(),0).unwrap();
        p.ram.store(at,MemWidth::Word,value).unwrap();
        p.cpu.regs[0]=0x1234ffff;p.cpu.eflags=0x203;
        assert_eq!(crate::bios::services::dispatch(&mut p,vector).unwrap(),Some(None));
        assert_eq!(p.cpu.regs[0],0x12340000|value);
        assert_eq!(p.cpu.eflags,0x203);

        let mut p=vm86_disk_frame();
        p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
        for i in 0..1024u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
        // V86 page zero (including the BIOS data area) is a private mapping.
        p.ram.store(0x2000,MemWidth::Dword,0x18007).unwrap();
        p.ram.store(0x18000+at,MemWidth::Word,value).unwrap();
        p.image.paging=true;p.image.controls[1]=0x1000;
        p.cpu.eip=0xf000+3*u32::from(vector);p.cpu.regs[0]=0x1234ffff;
        p.ram.store(0x9004,MemWidth::Word,0x3243).unwrap();
        let r=run(p,2).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
        assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
        let p=r.loaded;
        assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
        assert_eq!(p.cpu.regs[0],0x12340000|value);
        assert_eq!(p.cpu.eflags,0x23243);
    }
}

#[test]
fn vm86_system_hp_probe_returns_unsupported_and_passes_through_other_4d_calls(){
    let mut p=vm86_disk_frame();
    p.cpu.eip=0xf03f;
    p.cpu.regs[0]=0x23864dd5;
    assert!(!crate::bios::services::vm86_system_probe_entry(&mut p).unwrap());
    p.cpu.regs[0]=0x23864dd4;
    p.cpu.regs[3]=0x4954;
    p.ram.store(0x9004,MemWidth::Word,0x3242).unwrap();
    let r=run(p,2).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0],0x238686d4);
    assert_eq!(p.cpu.regs[3],0x4954);
    assert_eq!(p.cpu.eflags,0x23243);
}

#[test]
fn vm86_system_pos_probe_returns_unsupported_and_passes_through_other_c4_calls(){
    let mut p=vm86_disk_frame();
    p.cpu.eip=0xf03f;
    p.cpu.regs[0]=0x219ec401;
    assert!(!crate::bios::services::vm86_system_probe_entry(&mut p).unwrap());
    p.cpu.regs[0]=0x219ec400;
    p.cpu.regs[3]=0x4954;
    p.ram.store(0x9004,MemWidth::Word,0x3242).unwrap();
    let r=run(p,2).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0],0x219e8600);
    assert_eq!(p.cpu.regs[3],0x4954);
    assert_eq!(p.cpu.eflags,0x23243);
}

#[test]
fn vm86_system_f9_probe_reports_unsupported_with_carry_and_preserves_flags(){
    let mut p=vm86_disk_frame();
    p.cpu.eip=0xf03f;p.cpu.regs[0]=0x1234f963;p.cpu.regs[3]=0x4954;
    p.ram.store(0x9004,MemWidth::Word,0x3242).unwrap();
    let r=run(p,2).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0],0x12348663);
    assert_eq!(p.cpu.regs[3],0x4954);
    assert_eq!(p.cpu.eflags,0x23243);
}

#[test]
fn vm86_mode_query_retries_after_bios_data_page_is_mapped(){
    let mut p=vm86_disk_frame();
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    for i in 1..256u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
    p.image.paging=true;
    p.image.controls[1]=0x1000;
    p.ram.set_paging(p.image.segment_state().ram_paging());
    p.cpu.eip=u32::from(crate::bios::vectors::VIDEO_CALLBACK_OFFSET);
    p.cpu.regs[0]=0x0f00;
    p.cpu.regs[3]=0x1234;
    let before=p.cpu.regs;
    let err=crate::bios::services::vm86_video_entry(&mut p).unwrap_err();
    assert!(matches!(err,crate::bios::services::Vm86CallbackError::PageFault(f)
        if f.address==0x449 && f.page==Some(4)),"{err:?}");
    assert_eq!(p.cpu.regs,before);
    p.ram.store(0x2000,MemWidth::Dword,7).unwrap();
    p.ram.invlpg(0);
    assert!(crate::bios::services::vm86_video_entry(&mut p).unwrap());
    assert_eq!(p.cpu.regs[0],0x5003);
    assert_eq!(p.cpu.regs[3],0x34);
}

#[test]
fn vm86_vbe_preflight_reflects_unmapped_buffer_page_fault_without_mutating_state(){
    let mut p=vm86_disk_frame();
    // Identity-map low 4 MiB except page 0x50 (linear 0x50000).
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    for i in 0..1024u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
    p.ram.store(0x2000+4*0x50,MemWidth::Dword,0).unwrap();
    p.image.paging=true;
    p.image.controls[1]=0x1000;
    p.ram.set_paging(p.image.segment_state().ram_paging());
    p.selectors[SegmentRegister::Es.index()]=0x5000;
    p.image.segments[SegmentRegister::Es.index()]=p.image.segments[SegmentRegister::Es.index()].real_mode_reload(0x5000);
    p.cpu.regs[7]=0;

    let entry=u32::from(crate::bios::vectors::VIDEO_CALLBACK_OFFSET);
    // 4F00h: unmapped output buffer reflects #PF without touching VBE state.
    p.cpu.eip=entry;
    p.cpu.regs[0]=0x4f00;
    let err=crate::bios::services::vm86_video_entry(&mut p).unwrap_err();
    assert!(matches!(err,crate::bios::services::Vm86CallbackError::PageFault(f) if f.page.is_some()),"{err:?}");
    assert!(p.vga.vbe.active.is_none());

    // 4F01h: unmapped mode-info buffer reflects #PF without touching VBE state.
    p.cpu.eip=entry;
    p.cpu.regs[0]=0x4f01;
    p.cpu.regs[1]=0x0105;
    let err=crate::bios::services::vm86_video_entry(&mut p).unwrap_err();
    assert!(matches!(err,crate::bios::services::Vm86CallbackError::PageFault(f) if f.page.is_some()),"{err:?}");
    assert!(p.vga.vbe.active.is_none());

    // Activate mode 105h (800/1024 indexed) and verify 4F09h unmapped buffer reflects #PF without altering DAC[1].
    p.cpu.eip=entry;
    p.cpu.regs[0]=0x4f02;
    p.cpu.regs[3]=0x0105;
    assert!(crate::bios::services::vm86_video_entry(&mut p).unwrap());
    let before_dac=p.vga.dac(1);
    p.selectors[1]=0xf000;
    p.image.selectors[1]=0xf000;
    p.image.segments[1]=p.image.segments[1].real_mode_reload(0xf000);
    p.cpu.regs[4]=0x9000;
    p.cpu.eip=entry;
    p.cpu.regs[0]=0x4f09;
    p.cpu.regs[3]=0x0000;
    p.cpu.regs[1]=1;
    p.cpu.regs[2]=1;
    p.ram.store(0x9004,MemWidth::Word,0x3242).unwrap();
    let err=crate::bios::services::vm86_video_entry(&mut p).unwrap_err();
    assert!(matches!(err,crate::bios::services::Vm86CallbackError::PageFault(f) if f.page.is_some()),"{err:?}");
    assert_eq!(p.vga.dac(1),before_dac);

    // Map page 0x50 and retry 4F09h: succeeds with AX=004Fh and updates DAC[1].
    p.ram.store(0x2000+4*0x50,MemWidth::Dword,0x50007).unwrap();
    p.ram.set_paging(p.image.segment_state().ram_paging());
    p.ram.write_bytes(0x50000,&[0x11,0x22,0x33,0x00]).unwrap();
    p.cpu.eip=entry;
    p.cpu.regs[0]=0x4f09;
    p.cpu.regs[3]=0x0000;
    p.cpu.regs[1]=1;
    p.cpu.regs[2]=1;
    assert!(crate::bios::services::vm86_video_entry(&mut p).unwrap());
    assert_eq!(p.cpu.regs[0]&0xffff,0x004f);
    assert_eq!(p.vga.dac(1),[0x33,0x22,0x11]);
}

#[test]
fn vm86_text_mode_set_fault_is_delivered_and_retries_after_guest_maps_video(){
    text_mode_set_fault_retry(false);
}

#[test]
fn vm86_vbe_text_mode_set_fault_is_delivered_and_retries_after_guest_maps_video(){
    text_mode_set_fault_retry(true);
}

fn text_mode_set_fault_retry(vbe:bool){
    let mut p=vm86_disk_frame();
    // Guest monitor with flat ring-zero code/data, a #PF gate, and a
    // ring-zero stack. Everything except the first text aperture page
    // is mapped. All addresses below belong to this synthetic fixture.
    p.image.tables=[(23,0x3000),(14*8+7,0x4000)];
    for (n,d) in [0u64,0x00cf9a000000ffff,0x00cf92000000ffff].iter().enumerate(){
        p.ram.write_bytes(0x3000+8*n as u32,&d.to_le_bytes()).unwrap();
    }
    p.ram.write_bytes(0x4000+14*8,&0x0000_8e00_0008_6000u64.to_le_bytes()).unwrap();
    p.image.ldt_tr[1]=crate::address::SystemSegment{selector:0x18,base:0x5000,limit:0xef,kind:0x0b};
    p.ram.store(0x5004,MemWidth::Dword,0x7000).unwrap();
    p.ram.store(0x5008,MemWidth::Word,0x10).unwrap();
    p.ram.store(0x5066,MemWidth::Word,0x68).unwrap();
    p.ram.write_bytes(0x5068,&[0;0x88]).unwrap();
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    for i in 0..1024u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
    p.ram.store(0x2000+4*0xb8,MemWidth::Dword,0).unwrap();
    // #PF handler: preserve EAX, load DS, install B8000h PTE, remove the
    // error code and IRETD. The core invalidates its TLB on PTE writes.
    p.ram.write_bytes(0x6000,&[
        0x50,0x66,0xb8,0x10,0x00,0x8e,0xd8,
        0xc7,0x05,0xe0,0x22,0x00,0x00,0x07,0x80,0x0b,0x00,
        0x58,0x83,0xc4,0x04,0xcf,
    ]).unwrap();
    p.cpu.eip=0xf030;p.cpu.regs[0]=0x12340003;
    // The failed mode change must not alter the previous graphics state.
    crate::bios::console::display(&mut p,0x00).unwrap();
    p.cpu.regs[0]=0x0012;crate::bios::console::display(&mut p,0x00).unwrap();
    p.ram.planar_mut().unwrap().set_pixel(0,0,9);
    if vbe{
        p.cpu.regs[0]=0x4f02;p.cpu.regs[3]=0x4122;
        crate::bios::vbe::service(&mut p).unwrap();
        assert_eq!(p.cpu.regs[0],0x004f);
        assert!(p.vga.vbe.active.is_some());
        p.cpu.regs[3]=3;
    }
    p.cpu.regs[0]=if vbe{0x12344f02}else{0x12340003};
    p.image.paging=true;p.image.controls[1]=0x1000;
    let p=if vbe{
        let cb=u32::from(crate::bios::vectors::VIDEO_CALLBACK_OFFSET);
        let r=run(p,15).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
        assert_eq!(r.exceptions.len(),1);
        assert_eq!((r.exceptions[0].vector,r.exceptions[0].cs,r.exceptions[0].eip),(14,0xf000,cb));
        let p=r.loaded;
        assert_eq!((p.image.controls[0],p.selectors[1],p.cpu.eip),(0xb8000,8,0x6000));
        assert_eq!(p.ram.load(p.cpu.regs[4],MemWidth::Dword).unwrap(),6);
        assert_eq!(p.ram.load(p.cpu.regs[4]+4,MemWidth::Dword).unwrap(),cb);
        assert_eq!(p.ram.load(0x449,MemWidth::Byte).unwrap(),0x6f);
        assert_eq!(p.vga.vbe.active.unwrap().mode,0x122);
        assert!(p.ram.svga().is_some());
        assert_eq!(p.ram.load(0x9004,MemWidth::Word).unwrap(),0x3202);
        let r=run(p,16).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
        assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
        r.loaded
    }else{
        let r=run(p,60_000).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
        assert_eq!(r.exceptions.len(),1);
        assert_eq!((r.exceptions[0].vector,r.exceptions[0].cs),(14,0xf000));
        assert_eq!(r.loaded.image.controls[0],0xb8000);
        r.loaded
    };
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0],if vbe{0x1234004f}else{0x12340003});
    assert_eq!(p.ram.load(0x449,MemWidth::Byte).unwrap(),3);
    assert_eq!(p.ram.load(0xb8000,MemWidth::Word).unwrap(),0x0720);
    assert!(p.ram.planar().is_none());
    assert!(!p.ram.svga().unwrap().banked());
    assert!(p.vga.vbe.active.is_none());
    assert_eq!(p.vga.crtc()[1],0x4f);
    assert_eq!(p.vga.crtc()[9],0x4f);
    assert_eq!(p.vga.crtc()[10..=11],[0x0d,0x0e]);
    assert_eq!(p.vga.crtc()[0x13],0x28);
    assert_eq!(p.vga.idle.seq,[3,0,3,0,2]);
    assert_eq!(p.vga.attr[0x10],0x0c);
}

#[test]
fn vm86_rtc_time_and_date_calls_use_session_clock_and_return_through_iret(){
    // Exercise both setters and readers, with the original ROM entry
    // and saved interrupt frame. No host wall-clock dependency.
    let mut p=vm86_disk_frame();
    let tick=p.timer_ticks;
    let bda=p.ram.load(0x46c,MemWidth::Dword).unwrap();
    // At the guest caller, chain to the original BIOS RTC entry again.
    p.ram.write_bytes(0x7c00,&[0x9c,0x9a,0x4e,0xf0,0x00,0xf0,0xeb,0xfe]).unwrap();
    p.cpu.eip=0xf04e;p.cpu.regs[0]=0x12340300;
    p.cpu.regs[1]=0x56781234;p.cpu.regs[2]=0x9abc5600;
    p.ram.store(0x9004,MemWidth::Word,0x3243).unwrap();
    let r=run(p,2).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    assert_eq!(r.instructions.get("V86 BIOS INT 1Ah ROM callback"),Some(&1));
    let mut p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.eflags,0x23242);
    assert_eq!(p.cpu.regs[0],0x12340300);
    assert_eq!(p.rtc.bios(None)[4..],[0x12,0x34,0x56]);
    // Set date via the guest's PUSHF / FAR CALL chain.
    p.cpu.regs[0]=0x12340500;p.cpu.regs[1]=0x56781995;p.cpu.regs[2]=0x9abc1215;
    let r=run(p,4).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let mut p=r.loaded;
    assert_eq!((p.cpu.eip,p.cpu.regs[4]),(0x7c06,0x9006));
    assert_eq!(p.rtc.bios(None),[0x19,0x95,0x12,0x15,0x12,0x34,0x56]);
    for (ah,cx,dx) in [(2,0x1234,0x5600),(4,0x1995,0x1215)]{
        p.cpu.eip=0x7c00;p.cpu.regs[0]=0x12340000|(ah<<8);
        p.cpu.regs[1]=0x5678ffff;p.cpu.regs[2]=0x9abcffff;p.cpu.eflags|=1;
        let r=run(p,4).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
        assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
        p=r.loaded;
        assert_eq!((p.cpu.eip,p.cpu.regs[4]),(0x7c06,0x9006));
        assert_eq!((p.cpu.regs[1],p.cpu.regs[2]),(0x56780000|cx,0x9abc0000|dx));
        assert_eq!(p.cpu.eflags,0x23242);
    }
    assert_eq!(p.timer_ticks,tick);
    assert_eq!(p.ram.load(0x46c,MemWidth::Dword).unwrap(),bda);
}

#[test]
fn int1a_ah06_sets_rtc_alarm_unmasks_irq8_and_delivers_int4a_through_int70(){
    // Real mode: AH=06h stores BCD CH:CL:DH, sets AIE (bit 5), unmasks slave IR0
    // and master IR2, clears AH and CF, and preserves AL and upper halves.
    let mut p=load(&[0xcd,0x1a,0xeb,0xfe],"set-alarm.com").unwrap();
    p.speaker.pic.write(0xa1,0xff).unwrap();
    p.speaker.pic.write(0x21,0xff).unwrap();
    p.cpu.regs[0]=0x1234_0655;
    p.cpu.regs[1]=0x3333_1234; // CH=12h, CL=34h
    p.cpu.regs[2]=0x5555_5699; // DH=56h, DL=99h
    p.cpu.eflags|=1;
    let r=run(p,10).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let mut p=r.loaded;
    assert_eq!(p.cpu.regs[0],0x1234_0055);
    assert_eq!(p.cpu.regs[1],0x3333_1234);
    assert_eq!(p.cpu.regs[2],0x5555_5699);
    assert_eq!(p.cpu.eflags&1,0);
    assert_eq!([p.rtc.read(None,5),p.rtc.read(None,3),p.rtc.read(None,1)],[Some(0x12),Some(0x34),Some(0x56)]);
    assert_eq!(p.rtc.status_b()&0x20,0x20);
    assert_eq!(p.speaker.pic.diagnostic()[1].1&0x01,0);
    assert_eq!(p.speaker.pic.diagnostic()[0].1&0x04,0);

    // Calling AH=06h again while AIE is set fails with CF=1 and leaves bytes intact.
    p.cpu.eip=0x100;
    p.cpu.regs[0]=0x0655;
    p.cpu.regs[1]=0x0102;
    p.cpu.regs[2]=0x0300;
    let r=run(p,10).unwrap();
    let mut p=r.loaded;
    assert_eq!(p.cpu.eflags&1,1);
    assert_eq!([p.rtc.read(None,5),p.rtc.read(None,3),p.rtc.read(None,1)],[Some(0x12),Some(0x34),Some(0x56)]);

    // Calling AH=07h disables AIE so AH=06h succeeds again; SET prevents AH=06h.
    p.rtc.reset_bios_alarm(&mut p.speaker.pic);
    p.rtc.write(None,0x0b,0x82).unwrap();
    p.cpu.eip=0x100;
    p.cpu.regs[0]=0x0600;
    p.cpu.eflags&=!1;
    let r=run(p,10).unwrap();
    assert_eq!(r.loaded.cpu.eflags&1,1);
    assert_eq!(r.loaded.rtc.status_b()&0x20,0);

    // VM86 callback entry: success clears CF, second call sets CF in IRET frame.
    let mut vp=vm86_disk_frame();
    vp.cpu.eip=0xf04e;
    vp.cpu.regs[0]=0xdead_06aa;
    vp.cpu.regs[1]=0x0000_0708;
    vp.cpu.regs[2]=0x0000_0900;
    vp.cpu.eflags|=1;
    vp.ram.store(0x9004,MemWidth::Word,0x3243).unwrap();
    assert!(crate::bios::services::vm86_rtc_entry(&mut vp).unwrap());
    assert_eq!(vp.cpu.regs[0],0xdead_00aa);
    assert_eq!(vp.ram.load(0x9004,MemWidth::Word).unwrap()&1,0);
    vp.cpu.eip=0xf04e;
    vp.cpu.regs[0]=0xdead_06aa;
    assert!(crate::bios::services::vm86_rtc_entry(&mut vp).unwrap());
    assert_eq!(vp.ram.load(0x9004,MemWidth::Word).unwrap()&1,1);

    // End-to-end BIOS INT 70h -> INT 4Ah alarm dispatch (DOS-loaded machine).
    let mut p=load(&[0xeb,0xfe],"alarm-irq.com").unwrap();
    // INT 4Ah handler at PSP:0200h: INC BYTE [0220h]; IRET (uses CS override).
    p.ram.write_bytes(u32::from(PSP)*16+0x200,&[0x2e,0xfe,0x06,0x20,0x02,0xcf]).unwrap();
    p.ram.store(0x4a*4,MemWidth::Dword,u32::from(PSP)<<16|0x200).unwrap();
    assert!(p.rtc.set_bios_alarm(None,0xc0,0xc0,0x05,&mut p.speaker.pic));
    let base_sec=315_532_800i64; // matches deterministic base(None)
    p.rtc.tick_at(base_sec+6,Some(0),&mut p.speaker.pic);
    assert_eq!(p.rtc.status_c()&0xa0,0xa0);
    p.cpu.eflags=0x202;
    let r=run(p,100).unwrap();
    let p=r.loaded;
    assert_eq!(p.ram.load(u32::from(PSP)*16+0x220,MemWidth::Byte).unwrap(),1);
    assert_eq!(p.rtc.status_c(),0);
    assert_eq!((p.speaker.pic.diagnostic()[0].3,p.speaker.pic.diagnostic()[1].3),(0,0));

    // Same path on a booted PC with NO INT 4Ah handler installed: cleans Status C and EOIs.
    let mut disk=image();
    disk[..2].copy_from_slice(&[0xeb,0xfe]);
    let mut bp=boot(&disk,0).unwrap();
    assert_eq!(bp.ram.load(0x70*4,MemWidth::Dword).unwrap(),0xf000_0000|u32::from(crate::bios::vectors::RTC_IRQ_OFFSET));
    assert_eq!(bp.ram.load(0x4a*4,MemWidth::Dword).unwrap(),0);
    assert!(bp.rtc.set_bios_alarm(None,0xc0,0xc0,0x05,&mut bp.speaker.pic));
    bp.rtc.tick_at(base_sec+6,Some(0),&mut bp.speaker.pic);
    bp.cpu.eflags=0x202;
    let r=run(bp,100).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert_eq!(r.loaded.rtc.status_c(),0);
    assert_eq!((r.loaded.speaker.pic.diagnostic()[0].3,r.loaded.speaker.pic.diagnostic()[1].3),(0,0));

    // Non-alarm IRQ8 (PIE) clears Status C and EOIs without invoking INT 4Ah.
    let mut np=load(&[0xeb,0xfe],"pie-irq.com").unwrap();
    np.ram.write_bytes(u32::from(PSP)*16+0x200,&[0x2e,0xfe,0x06,0x20,0x02,0xcf]).unwrap();
    np.ram.store(0x4a*4,MemWidth::Dword,u32::from(PSP)<<16|0x200).unwrap();
    np.rtc.write(None,0x0a,0x2d).unwrap();
    np.rtc.write(None,0x0b,0x42).unwrap();
    np.rtc.tick_at(base_sec,Some(0),&mut np.speaker.pic);
    np.rtc.tick_at(base_sec,Some(149_148),&mut np.speaker.pic);
    assert_eq!(np.rtc.status_c()&0xc0,0xc0);
    np.cpu.eflags=0x202;
    let r=run(np,100).unwrap();
    assert_eq!(r.loaded.ram.load(u32::from(PSP)*16+0x220,MemWidth::Byte).unwrap(),0);
    assert_eq!(r.loaded.rtc.status_c(),0);
    assert_eq!((r.loaded.speaker.pic.diagnostic()[0].3,r.loaded.speaker.pic.diagnostic()[1].3),(0,0));
}

#[test]
fn int1a_ah07_resets_rtc_alarm_in_real_and_vm86_modes(){
    // Real mode: AH=07h clears AH and CF, preserves AL/upper halves/other regs,
    // and leaves CMOS Status Register B bit 5 (AIE) clear.
    let mut p=load(&[0xcd,0x1a,0xf4],"alarm.com").unwrap();
    p.cpu.regs[0]=0x1234_0755;
    p.cpu.regs[1]=0x3333_4444;
    p.cpu.regs[2]=0x5555_6666;
    p.cpu.regs[3]=0x1111_2222;
    p.cpu.eflags|=1;
    let r=run(p,10).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    assert_eq!(r.loaded.cpu.regs[0],0x1234_0055);
    assert_eq!(r.loaded.cpu.regs[1],0x3333_4444);
    assert_eq!(r.loaded.cpu.regs[2],0x5555_6666);
    assert_eq!(r.loaded.cpu.regs[3],0x1111_2222);
    assert_eq!(r.loaded.cpu.eflags&1,0);
    assert_eq!(r.loaded.rtc.status_b()&0x20,0);

    // VM86 callback entry: clears AH and CF in the caller's IRET frame.
    let mut vp=vm86_disk_frame();
    vp.cpu.eip=0xf04e;
    vp.cpu.regs[0]=0xdead_07aa;
    vp.cpu.eflags|=1;
    vp.ram.store(0x9004,MemWidth::Word,0x3243).unwrap();
    assert!(crate::bios::services::vm86_rtc_entry(&mut vp).unwrap());
    assert_eq!(vp.cpu.regs[0],0xdead_00aa);
    assert_eq!(vp.ram.load(0x9004,MemWidth::Word).unwrap()&1,0);
}

#[test]
fn vm86_int1a_timer_read_and_set_use_guest_bda_and_clear_rollover(){
    let mut vp=vm86_disk_frame();
    vp.cpu.eip=0xf04e;
    vp.ram.store(0x046c,MemWidth::Dword,0x0012_3456).unwrap();
    vp.ram.store(0x0470,MemWidth::Byte,1).unwrap();
    vp.timer_ticks=0x9999;
    vp.cpu.regs[0]=0xabcd_0055;
    vp.cpu.regs[1]=0x1111_0000;
    vp.cpu.regs[2]=0x2222_0000;
    vp.cpu.eflags|=1;
    vp.ram.store(0x9004,MemWidth::Word,0x3243).unwrap();
    assert!(crate::bios::services::vm86_rtc_entry(&mut vp).unwrap());
    assert_eq!(vp.cpu.regs[0],0xabcd_0001);
    assert_eq!(vp.cpu.regs[1],0x1111_0012);
    assert_eq!(vp.cpu.regs[2],0x2222_3456);
    assert_eq!(vp.ram.load(0x046c,MemWidth::Dword).unwrap(),0x0012_3456);
    assert_eq!(vp.ram.load(0x0470,MemWidth::Byte).unwrap(),0);
    assert_eq!(vp.ram.load(0x9004,MemWidth::Word).unwrap()&1,0);

    vp.cpu.eip=0xf04e;
    vp.ram.store(0x0470,MemWidth::Byte,1).unwrap();
    vp.cpu.regs[0]=0xabcd_0155;
    vp.cpu.regs[1]=0x3333_0003;
    vp.cpu.regs[2]=0x4444_4567;
    vp.cpu.eflags|=1;
    vp.ram.store(0x9004,MemWidth::Word,0x3243).unwrap();
    assert!(crate::bios::services::vm86_rtc_entry(&mut vp).unwrap());
    assert_eq!(vp.ram.load(0x046c,MemWidth::Dword).unwrap(),0x0003_4567);
    assert_eq!(vp.ram.load(0x0470,MemWidth::Byte).unwrap(),0);
    assert_eq!(vp.ram.load(0x9004,MemWidth::Word).unwrap()&1,0);
}

#[test]
fn vm86_rtc_callback_does_not_claim_unmodelled_functions_or_replacement_rom(){
    let mut p=vm86_disk_frame();
    p.cpu.eip=0xf04e;p.cpu.regs[0]=0x0800;
    let before=p.cpu.clone();
    assert!(!crate::bios::services::vm86_rtc_entry(&mut p).unwrap());
    assert_eq!(p.cpu,before);
    p.cpu.regs[0]=0x0300;
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    p.ram.store(0x2000+4*0xff,MemWidth::Dword,0x18007).unwrap();
    p.ram.write_bytes(0x1804e,&[0xf4,0x1a,0xcf]).unwrap();
    p.image.paging=true;p.image.controls[1]=0x1000;
    p.ram.set_paging(p.image.segment_state().ram_paging());
    let before=p.cpu.clone();let rtc=p.rtc.clone();
    assert!(!crate::bios::services::vm86_rtc_entry(&mut p).unwrap());
    assert_eq!(p.cpu,before);assert_eq!(p.rtc,rtc);
}

#[test]
fn vm86_rtc_mrci_probe_preserves_state_and_passes_through_other_b0_calls(){
    for saved_flags in [0x3242u32,0x3243]{
        let mut p=vm86_disk_frame();
        p.cpu.eip=0xf04e;
        p.cpu.regs[0]=0x1234_b001;
        p.cpu.regs[1]=0x5678_4d52;
        p.cpu.regs[2]=0x9abc_4349;
        p.cpu.regs[3]=0x55;
        p.selectors[0]=0x1111;
        p.image.selectors[0]=0x1111;
        p.cpu.regs[7]=0x2222;
        p.ram.store(0x9004,MemWidth::Word,saved_flags).unwrap();
        let regs=p.cpu.regs;
        let r=run(p,2).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
        assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
        let p=r.loaded;
        assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
        assert_eq!(p.cpu.regs[0],regs[0]);
        assert_eq!(p.cpu.regs[1],regs[1]);
        assert_eq!(p.cpu.regs[2],regs[2]);
        assert_eq!(p.cpu.regs[3],regs[3]);
        assert_eq!(p.cpu.regs[7],regs[7]);
        assert_eq!(p.selectors[0],0x1111);
        assert_eq!(p.cpu.eflags&1,saved_flags&1);
    }
    for (ax,cx,dx) in [(0xb000u32,0x4d52u32,0x4349u32),(0xb001,0,0x4349),(0xb001,0x4d52,0)]{
        let mut p=vm86_disk_frame();
        p.cpu.eip=0xf04e;
        p.cpu.regs[0]=ax;
        p.cpu.regs[1]=cx;
        p.cpu.regs[2]=dx;
        let before=p.cpu.clone();
        assert!(!crate::bios::services::vm86_rtc_entry(&mut p).unwrap());
        assert_eq!(p.cpu,before);
    }
}

#[test]
fn vm86_system_absent_probes_return_unsupported_and_pass_through_other_d8_calls(){
    for ax in [0xd801u32,0xbf03]{
        let mut p=vm86_disk_frame();
        p.cpu.eip=0xf03f;
        p.cpu.regs[0]=ax;
        let before=p.cpu.clone();
        assert!(!crate::bios::services::vm86_system_probe_entry(&mut p).unwrap());
        assert_eq!(p.cpu,before);
    }
    for ax in [0x4100u32,0x8400,0xc100,0xc300,0xd800,0xbf00,0xe980,0xec00]{
        let mut p=vm86_disk_frame();
        p.cpu.eip=0xf03f;
        p.cpu.regs[0]=0x2468_0000|ax;
        p.ram.store(0x9004,MemWidth::Word,0x3242).unwrap();
        let r=run(p,2).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{ax:#x}: {:?}",r.stop);
        assert!(r.exceptions.is_empty(),"{ax:#x}: {:?}",r.exceptions);
        let p=r.loaded;
        assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
        assert_eq!(p.cpu.regs[0],0x2468_8600|(ax&0xff),"{ax:#x}");
        assert_eq!(p.cpu.eflags&1,1,"{ax:#x}");
    }
}

#[test]
fn vm86_apm_int15_answers_install_errors_and_power_off(){
    // Installation check (AX=5300h, BX=0000h) with saved CF initially set.
    let mut p=vm86_disk_frame();
    p.cpu.eip=0xf03f;
    p.cpu.regs[0]=0x1111_5300;
    p.cpu.regs[3]=0x4444_0000;
    p.cpu.regs[1]=0x2222_ffff;
    p.ram.store(0x9004,MemWidth::Word,0x3243).unwrap();
    let r=run(p,2).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0],0x1111_0102);
    assert_eq!(p.cpu.regs[3],0x4444_504d);
    assert_eq!(p.cpu.regs[1],0x2222_0000);
    assert_eq!(p.cpu.eflags&1,0);

    // Protected-mode interface connect requests report unsupported errors with CF=1.
    for (ax,ah_err) in [(0x5302u32,0x86u32),(0x5303,0x06)]{
        let mut p=vm86_disk_frame();
        p.cpu.eip=0xf03f;
        p.cpu.regs[0]=0xabcd_0000|ax;
        p.ram.store(0x9004,MemWidth::Word,0x3242).unwrap();
        let r=run(p,2).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{ax:#x}: {:?}",r.stop);
        assert!(r.exceptions.is_empty(),"{ax:#x}: {:?}",r.exceptions);
        let p=r.loaded;
        assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
        assert_eq!(p.cpu.regs[0]>>8&0xff,ah_err,"{ax:#x}");
        assert_eq!(p.cpu.eflags&1,1,"{ax:#x}");
    }

    // Power-off (AX=5307h, BX=0001h, CX=0003h) exits cleanly with code 0.
    let mut p=vm86_disk_frame();
    p.cpu.eip=0xf03f;
    p.cpu.regs[0]=0x5307;
    p.cpu.regs[3]=0x0001;
    p.cpu.regs[1]=0x0003;
    p.ram.store(0x9004,MemWidth::Word,0x3243).unwrap();
    let r=run(p,2).unwrap();
    assert!(matches!(r.stop,Stop::Exit(0)),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);

    // Non-APM calls and replacement ROM pages are not claimed.
    let mut p=vm86_disk_frame();
    p.cpu.eip=0xf03f;
    p.cpu.regs[0]=0x8700;
    let before=p.cpu.clone();
    assert_eq!(crate::bios::services::vm86_apm_entry(&mut p).unwrap(),None);
    assert_eq!(p.cpu,before);

    p.cpu.regs[0]=0x5300;
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    p.ram.store(0x2000+4*0xff,MemWidth::Dword,0x18007).unwrap();
    p.ram.write_bytes(0x1803f,&[0xf4,0x15,0xcf]).unwrap();
    p.image.paging=true;p.image.controls[1]=0x1000;
    p.ram.set_paging(p.image.segment_state().ram_paging());
    let before=p.cpu.clone();
    assert_eq!(crate::bios::services::vm86_apm_entry(&mut p).unwrap(),None);
    assert_eq!(p.cpu,before);
}

#[test]
fn vm86_pci_bios_int1a_answers_install_find_config_and_unsupported(){
    let mut p=vm86_disk_frame();
    p.nic=Some(crate::pc::rtl8139::Rtl8139::new(false));
    p.ram.write_bytes(0x7c00,&[0x9c,0x9a,0x4e,0xf0,0x00,0xf0,0xeb,0xfe]).unwrap();
    // Installation check (AX=B101h) via direct callback entry with CF initially set.
    p.cpu.eip=0xf04e;p.cpu.regs[0]=0x0000_b101;p.cpu.eflags|=1;
    p.ram.store(0x9004,MemWidth::Word,0x3243).unwrap();
    let r=run(p,2).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    assert_eq!(r.instructions.get("V86 BIOS INT 1Ah ROM callback"),Some(&1));
    let mut p=r.loaded;
    assert_eq!(p.cpu.eflags&1,0);
    assert_eq!(p.cpu.regs[0]&0xffff,0x0001);
    assert_eq!(p.cpu.regs[3]&0xffff,0x0210);
    assert_eq!(p.cpu.regs[1]&0xff,0);
    assert_eq!(p.cpu.regs[2],0x2049_4350);
    assert_eq!(p.cpu.regs[7],0);
    // Find PCI device 10EC:8139 (AX=B102h) via guest PUSHF; CALL FAR F000:F04E.
    p.cpu.eip=0x7c00;p.cpu.regs[0]=0xb102;p.cpu.regs[1]=0x8139;p.cpu.regs[2]=0x10ec;p.cpu.regs[6]=0;
    let r=run(p,4).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let mut p=r.loaded;
    assert_eq!(p.cpu.eflags&1,0);
    assert_eq!((p.cpu.regs[0]>>8)&0xff,0);
    assert_eq!(p.cpu.regs[3]&0xffff,0x0018);
    // Read BAR0 dword (AX=B10Ah, BX=0018h, DI=10h).
    p.cpu.eip=0x7c00;p.cpu.regs[0]=0xb10a;p.cpu.regs[3]=0x0018;p.cpu.regs[7]=0x10;
    let r=run(p,4).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let mut p=r.loaded;
    assert_eq!(p.cpu.eflags&1,0);
    assert_eq!((p.cpu.regs[0]>>8)&0xff,0);
    assert_eq!(p.cpu.regs[1],0x0000_c001);
    // Unsupported subfunction (AX=B10Eh) returns CF=1, AH=81h without faulting.
    p.cpu.eip=0x7c00;p.cpu.regs[0]=0xb10e;p.cpu.eflags&=!1;
    let r=run(p,4).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let p=r.loaded;
    assert_eq!(p.cpu.eflags&1,1);
    assert_eq!((p.cpu.regs[0]>>8)&0xff,0x81);
}

#[test]
fn vm86_video_rom_8x8_reload_returns_to_guest_with_50_rows(){
    let mut p=vm86_disk_frame();
    // Original BIOS INT 10h callback with an identity-paged V86 caller.
    p.cpu.eip=0xf030;p.cpu.regs[0]=0x12341112;p.cpu.regs[3]=0x56780000;
    p.ram.store(0xb8000,MemWidth::Word,0x0758).unwrap();
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    for i in 0..1024u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
    p.image.paging=true;p.image.controls[1]=0x1000;
    let r=run(p,16).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    assert_eq!(r.instructions.get("V86 BIOS INT 10h ROM callback"),Some(&1));
    let p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0],0x12341112);
    assert_eq!(p.cpu.regs[3],0x56780000);
    assert_eq!(p.ram.load(0x485,MemWidth::Word).unwrap(),8);
    assert_eq!(p.ram.load(0x484,MemWidth::Byte).unwrap(),49);
    assert_eq!(p.ram.load(0x44c,MemWidth::Word).unwrap(),8192);
    assert_eq!(p.ram.load(0xb8000,MemWidth::Word).unwrap(),0x0758);
    assert_eq!(p.vga.display.rows,50);
    assert_eq!(p.vga.crtc()[9]&31,7);
    assert_eq!(p.vga.cursor_registers(),(6,7));
    assert!((0..8).any(|i|p.vga.font.as_ref().unwrap().peek(2,65*32+i)!=0));
}

#[test]
fn vm86_vbe_option_rom_without_system_bios_mapping(){
    let mut p=vm86_disk_frame();
    let rom=&p.ram.bytes()[0xc0000..0xc8000];
    assert_eq!(&rom[..4],&[0x55,0xaa,64,0xcb]);
    assert_eq!(rom.iter().copied().fold(0u8,u8::wrapping_add),0);
    let far=p.ram.load(0x40,MemWidth::Dword).unwrap();
    let cs=(far>>16)as u16;
    let ip=far&0xffff;
    // Xvesa validates the linear IVT target before entering VM86.
    assert!((0xc0000..0xf0000).contains(&(u32::from(cs)*16+ip)));
    p.selectors[1]=cs;p.image.selectors=p.selectors;
    p.image.segments[1]=SegmentCache::v86(cs);
    p.cpu.eip=ip;
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    for i in 0..0xf0u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
    p.image.paging=true;p.image.controls[1]=0x1000;
    p.cpu.regs[0]=0x4f00;p.cpu.regs[7]=0x8000;
    let r=run(p,32).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0]&0xffff,0x004f);
    assert_eq!(&p.ram.bytes()[0x8000..0x8004],b"VESA");
}

#[test]
fn vm86_vbe_service_trace_records_success_and_bios_failure(){
    for (enabled,mode,expected) in [(true,0x101,0x004f),(true,0x1ff,0x014f),(false,0x101,0x004f)]{
        let mut p=vm86_disk_frame();
        p.cpu.eip=0xf030;p.cpu.regs[0]=0x12344f01;
        p.cpu.regs[1]=mode;p.cpu.regs[7]=0x8000;
        if enabled{p.services_trace.enable();}
        let r=run(p,16).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
        assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
        assert_eq!(r.instructions.get("V86 BIOS INT 10h ROM callback"),Some(&1));
        assert_eq!(r.loaded.cpu.regs[0],0x12340000|expected);
        let trace=r.loaded.services_trace.json();
        if enabled{
            assert!(trace.contains(r#""vbe_calls":[{"sequence":0,"vector":"10","location":"F000:F030","ax":20225"#),"{trace}");
            assert!(trace.contains(&format!(r#""cx":{mode},"dx":"#)),"{trace}");
            assert!(trace.contains(&format!(r#""result_ax":{expected}"#)),"{trace}");
        }else{assert_eq!(trace,r#"{"enabled":false}"#);}
    }
}

#[test]
fn vm86_system_configuration_probe_matches_real_mode_unsupported_status(){
    // Both an unpaged and an identity-paged V86 caller chain to INT 15h.
    // The configuration table is not advertised: return AH=86h, CF=1,
    // leaving ES:BX and unrelated state alone.
    for paged in [false,true]{
        let mut p=vm86_disk_frame();
        p.cpu.eip=0xf03f;
        p.cpu.regs[0]=0x1234c0ef;p.cpu.regs[3]=0x56784954;
        p.cpu.regs[1]=0x23456789;p.cpu.regs[2]=0x3456789a;
        p.ram.store(0x9004,MemWidth::Word,0x3242).unwrap();
        if paged{
            p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
            for i in 0..1024u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
            p.image.paging=true;p.image.controls[1]=0x1000;
        }
        let selectors=p.selectors;
        let r=run(p,2).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
        assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
        assert_eq!(r.instructions.get("V86 BIOS INT 15h ROM callback"),Some(&1));
        let p=r.loaded;
        assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
        assert_eq!(p.cpu.regs[0],0x123486ef);
        assert_eq!(p.cpu.regs[3],0x56784954);
        assert_eq!(p.cpu.regs[1],0x23456789);
        assert_eq!(p.cpu.regs[2],0x3456789a);
        assert_eq!(p.selectors[0],selectors[0]);
        assert_eq!(p.selectors[3],selectors[3]);
        assert_eq!(p.cpu.eflags,0x23243);
    }
}

#[test]
fn hardware_reset_ports_reboot_and_preserve_boot_disk(){
    for (command,source) in [
        (&[0xb0,0xfe,0xe6,0x64][..],"8042 pulse"),
        (&[0xb0,0x01,0xe6,0x92][..],"port 92h"),
        (&[0xb0,0xd1,0xe6,0x64,0xb0,0x00,0xe6,0x60][..],"8042 output port"),
    ]{
        let mut disk=vec![0u8;1440*1024];
        let mut code=vec![
            0x31,0xc0,0x8e,0xd8,0x8e,0xc0,
            0xbb,0x00,0x80,
            0xb8,0x01,0x02,0xb9,0x02,0x00,0xba,0x00,0x00,0xcd,0x13,
            0x80,0x3e,0x00,0x80,0x52,0x74,0x00,
            0xc6,0x06,0x00,0x80,0x52,0xb8,0x01,0x03,0xcd,0x13,
            0xb0,0x02,0xe6,0x92,
            0xc7,0x06,0x00,0x90,0xef,0xbe,
            0xfa,
        ];
        let branch=26;
        code.extend_from_slice(command);
        // If reset did not happen, halt before reaching the success path.
        code.extend_from_slice(&[0xfa,0xf4]);
        code[branch]=(code.len()-branch-1) as u8;
        code.extend_from_slice(&[
            0xa1,0x00,0x90,0x09,0xc0,0x75,0x07,
            0xb8,0x52,0x0e,0xcd,0x10,0xeb,0x05,
            0xb8,0x46,0x0e,0xcd,0x10,0xfa,0xf4,
        ]);
        disk[..code.len()].copy_from_slice(&code);
        disk[510..512].copy_from_slice(&[0x55,0xaa]);
        let result=run(boot(&disk,0).unwrap(),5_000).unwrap();
        assert!(matches!(&result.stop,Stop::Monitor(s) if s.contains("HLT with IF=0")),"{source}: {:?}",result.stop);
        assert_eq!(result.instructions.get(&format!("Hardware reset ({source})")),Some(&1));
        assert!(!result.loaded.ram.a20_enabled());
        assert_eq!(screen_lines(&result.loaded)[0],"R");
    }
}

#[test]
fn vm86_ps2_bios_probe_matches_real_mode_unsupported_status(){
    // The guest chained AX=C205h (initialize pointing device) to F000:F03F.
    // The firmware does not offer INT 15h/C2h, even when the 8042 is present.
    // Check both the observed initialization call and other C2h functions.
    for paged in [false,true]{
        for al in [0x00,0x01,0x05,0x07,0xff]{
            let mut p=vm86_disk_frame();
            p.cpu.eip=0xf03f;
            p.cpu.regs[0]=0x1234c200|al;
            p.cpu.regs[3]=0x56780354;
            p.cpu.regs[1]=0x23456789;p.cpu.regs[2]=0x3456789a;
            p.ram.store(0x9004,MemWidth::Word,0x3242).unwrap();
            if paged{
                p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
                for i in 0..1024u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
                p.image.paging=true;p.image.controls[1]=0x1000;
            }
            let mut regs=p.cpu.regs;
            regs[0]=0x12348600|al;regs[4]=0x9006;
            let selectors=p.selectors;
            let r=run(p,2).unwrap();
            assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
            assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
            assert_eq!(r.instructions.get("V86 BIOS INT 15h ROM callback"),Some(&1));
            let p=r.loaded;
            assert_eq!((p.selectors[1],p.cpu.eip),(0,0x7c00));
            assert_eq!(p.cpu.regs,regs);
            assert_eq!(p.selectors[0],selectors[0]);
            assert_eq!(p.selectors[3],selectors[3]);
            assert_eq!(p.cpu.eflags,0x23243);
        }
    }
}

#[test]
fn vm86_int15_memory_queries_return_e820_e801_and_88_through_iret(){
    let mut p=vm86_disk_frame();
    p.selectors[0]=0x0900;
    p.image.segments[0].base=0x9000;
    p.cpu.regs[7]=0x0100;
    let ram_len=p.ram.bytes().len() as u64;
    let mut ebx=0u32;
    let mut entries=Vec::new();
    for expected_next in [1u32,2,0]{
        p.cpu.eip=0xf03f;
        p.cpu.regs[0]=0xe820;
        p.cpu.regs[1]=20;
        p.cpu.regs[2]=0x534d_4150;
        p.cpu.regs[3]=ebx;
        p.cpu.eflags|=1;
        p.ram.store(0x9004,MemWidth::Word,0x3243).unwrap();
        assert!(crate::bios::services::vm86_system_probe_entry(&mut p).unwrap());
        assert_eq!(p.cpu.regs[0],0x534d_4150);
        assert_eq!(p.cpu.regs[1],20);
        assert_eq!(p.cpu.regs[3],expected_next);
        assert_eq!(p.ram.load(0x9004,MemWidth::Word).unwrap()&1,0);
        let mut raw=[0u8;20];
        for (i,b) in raw.iter_mut().enumerate(){
            *b=p.ram.load(0x9100+i as u32,MemWidth::Byte).unwrap() as u8;
        }
        let base=u64::from_le_bytes(raw[0..8].try_into().unwrap());
        let len=u64::from_le_bytes(raw[8..16].try_into().unwrap());
        let kind=u32::from_le_bytes(raw[16..20].try_into().unwrap());
        entries.push((base,len,kind));
        ebx=p.cpu.regs[3];
    }
    assert_eq!(
        entries,
        vec![
            (0,ram_len.min(0x000a_0000),1),
            (0x000a_0000,0x0006_0000,2),
            (0x0010_0000,ram_len-0x0010_0000,1),
        ]
    );

    let ext_kb=(ram_len.saturating_sub(0x0010_0000)/1024).min(0x3c00) as u32;
    p.cpu.eip=0xf03f;
    p.cpu.regs[0]=0xe801;
    p.cpu.eflags|=1;
    p.ram.store(0x9004,MemWidth::Word,0x3243).unwrap();
    assert!(crate::bios::services::vm86_system_probe_entry(&mut p).unwrap());
    assert_eq!(p.cpu.regs[0]&0xffff,ext_kb);
    assert_eq!(p.cpu.regs[1]&0xffff,ext_kb);
    assert_eq!(p.ram.load(0x9004,MemWidth::Word).unwrap()&1,0);

    p.cpu.eip=0xf03f;
    p.cpu.regs[0]=0x8800;
    p.cpu.eflags|=1;
    p.ram.store(0x9004,MemWidth::Word,0x3243).unwrap();
    assert!(crate::bios::services::vm86_system_probe_entry(&mut p).unwrap());
    assert_eq!(p.cpu.regs[0]&0xffff,((ram_len-0x0010_0000)/1024).min(0xffff) as u32);
    assert_eq!(p.ram.load(0x9004,MemWidth::Word).unwrap()&1,0);
}

#[test]
fn vm86_ps2_bios_probe_does_not_claim_replaced_rom_or_other_system_calls(){
    let mut p=vm86_disk_frame();
    p.cpu.eip=0xf03f;p.cpu.regs[0]=0x8700;
    let before=p.cpu.clone();
    assert!(!crate::bios::services::vm86_system_probe_entry(&mut p).unwrap());
    assert_eq!(p.cpu,before);
    p.cpu.regs[0]=0xc205;
    // A replacement page with only the marker is not a trusted BIOS shadow.
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    p.ram.store(0x2000+4*0xff,MemWidth::Dword,0x18007).unwrap();
    p.ram.write_bytes(0x1803f,&[0xf4,0x15,0xcf]).unwrap();
    p.image.paging=true;p.image.controls[1]=0x1000;
    p.ram.set_paging(p.image.segment_state().ram_paging());
    let before=p.cpu.clone();
    assert!(!crate::bios::services::vm86_system_probe_entry(&mut p).unwrap());
    assert_eq!(p.cpu,before);
}

#[test]
fn sb16_secondary_dma5_playback_sets_tc_and_16bit_irq_status(){
    let mut p=boot(&image(),0).unwrap();
    p.clock_offset=None;
    p.ram.store(0x20000,MemWidth::Word,0x1234).unwrap();
    p.ram.store(0x20002,MemWidth::Word,0x5678).unwrap();
    port_io(&mut p,0xee,0xd8,0);
    port_io(&mut p,0xee,0xc4,0);port_io(&mut p,0xee,0xc4,0); // word addr 0000h
    port_io(&mut p,0xee,0xc6,1);port_io(&mut p,0xee,0xc6,0); // 2 words
    port_io(&mut p,0xee,0x8b,2); // page 02h -> physical 020000h
    port_io(&mut p,0xee,0xd6,0x49); // channel 5 single-cycle read
    port_io(&mut p,0xee,0xd4,1); // unmask channel 5
    for b in [0xb0u32,0x10,0x01,0x00]{port_io(&mut p,0xee,0x22c,b);}
    assert!(p.sb.take_pcm().is_empty());
    for _ in 0..4{p.sb.tick(None,&p.ram,&mut p.speaker.pic).unwrap();}
    assert_eq!(p.sb.take_pcm(),vec![(11_025,vec![0x1234,0x5678])]);
    assert_eq!(port_io(&mut p,0xec,0xd0,0)&0x02,0x02);
    assert_eq!(port_io(&mut p,0xec,0xd0,0)&0x02,0x00);
    assert!(p.sb.pending_irq());
    port_io(&mut p,0xee,0x224,0x82);
    assert_eq!(port_io(&mut p,0xec,0x225,0),0x22);
    assert_eq!(port_io(&mut p,0xec,0x22f,0),0);
    assert!(!p.sb.pending_irq());
}

#[test]
fn sound_blaster_pending_irq_is_delivered_and_traced(){
    for irq in [5u8,7]{
        let mut disk=image();
        let code=[
            0xfa,                         // cli
            0x31,0xc0,0x8e,0xd8,          // xor ax,ax; mov ds,ax
            0xba,0x2c,0x02,0xb0,0xf2,0xee,// request DSP interrupt
            0xb0,0x00,0xe6,0x21,          // unmask master PIC
            0xfb,0x90,0x90,               // sti; allow interrupt after shadow
            0xfa,0xf4,
        ];
        disk[..code.len()].copy_from_slice(&code);
        let mut p=boot(&disk,0).unwrap();
        p.clock_offset=None;
        p.sb.enable_trace();
        if irq==7{
            port_io(&mut p,0xee,0x224,0x80);
            port_io(&mut p,0xee,0x225,4);
        }
        let vector=8+irq;
        p.ram.store(u32::from(vector)*4,MemWidth::Dword,0x600).unwrap();
        p.ram.write_bytes(0x600,&[
            0xfe,0x06,0x00,0x07,          // inc byte [0700h]
            0xe4,0x20,                    // in al,20h: inspect master PIC
            0xe4,0xa0,                    // in al,A0h: inspect slave PIC
            0xba,0x2e,0x02,0xec,          // acknowledge DSP inside handler
            0xb0,0x20,0xe6,0x20,0xcf,     // nonspecific EOI; iret
        ]).unwrap();
        p.ram.store(0x700,MemWidth::Byte,0).unwrap();
        port_io(&mut p,0xee,0x21,u32::from(1u8<<irq));
        let r=run(p,100).unwrap();
        assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
        assert_eq!(r.instructions.get(&format!("Sound Blaster IRQ{irq} to INT {vector:02X}h")),Some(&1));
        assert_eq!(r.loaded.ram.load(0x700,MemWidth::Byte).unwrap(),1);
        assert!(!r.loaded.sb.pending_irq());
        let (_,_,irr,isr)=r.loaded.speaker.pic.diagnostic()[0];
        assert_eq!((irr|isr)&(1<<irq),0);
        let trace=r.loaded.sb.trace_json();
        assert!(trace.contains(&format!(r#"["irq_delivered",{irq},{vector},"#)),"{trace}");
        assert!(trace.contains(r#""pic_dsp_ack""#),"{trace}");
        assert!(trace.contains(&format!(r#""first_irq_pic_before":[["out",33,{},"#,1u8<<irq)),"{trace}");
        assert!(trace.contains(r#""first_irq_pic_during":[["out",33,0,"#),"{trace}");
        assert!(trace.contains(r#""first_irq_probe_reads":[{"port":32,"cs":0,"eip":1540"#),"{trace}");
        assert!(trace.contains(r#"{"port":160,"cs":0,"eip":1542"#),"{trace}");
        assert!(trace.contains("FE 06 00 07 E4 20 E4 A0 BA 2E 02 EC"),"{trace}");
    }
}

#[test]
fn vm86_video_bios_accepts_patched_rom_shadow_and_scanline_select(){
    let mut p=vm86_disk_frame();
    let copy=p.ram.bytes()[0xff000..0x100000].to_vec();
    p.ram.write_bytes(0x18000,&copy).unwrap();
    // Simulate a VMM patching another entry in the shadow page while leaving
    // INT 10h's [F4, 10, CF] callback entry intact.
    p.ram.store(0x18033,MemWidth::Byte,0x63).unwrap();
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    for i in 0..1024u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
    p.ram.store(0x2000+4*0xff,MemWidth::Dword,0x18005).unwrap();
    p.image.paging=true;p.image.controls[1]=0x1000;
    p.cpu.eip=0xf030;p.cpu.regs[0]=0x12341202;p.cpu.regs[3]=0x0030;
    let r=run(p,16).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let mut p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0],0x12341212);

    // Patching INT 10h's own callback marker is NOT intercepted as a ROM callback.
    let cb=u32::from(crate::bios::vectors::VIDEO_CALLBACK_OFFSET);
    p.ram.store(0x18000+(cb-0xf000),MemWidth::Byte,0x63).unwrap();
    p.cpu.eip=cb;
    p.ram.set_paging(p.image.segment_state().ram_paging());
    assert!(!crate::bios::services::vm86_video_entry(&mut p).unwrap());
}

#[test]
fn vm86_system_keyboard_intercept_returns_carry_and_preserves_scan(){
    let mut p=vm86_disk_frame();
    p.cpu.eip=0xf03f;
    p.cpu.regs[0]=0x12344f1e;
    p.ram.store(0x9004,MemWidth::Word,0x3202).unwrap();
    let r=run(p,2).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0],0x12344f1e);
    assert_eq!(p.cpu.eflags,0x23203);
}

#[test]
fn vm86_reflected_bios_keyboard_executes_rom_and_translates_keys(){
    let mut p=boot(&image(),0).unwrap();
    p.history=history::History::new(32);
    p.clock_offset=None;
    p.image.real_mode=false;p.image.msw|=1;
    p.image.tables=[(23,0x1000),(0x20*8+7,0x2000)];
    for (n,d) in [0u64,0x00cf9a000000ffff,0x00cf92000000ffff].iter().enumerate(){
        p.ram.write_bytes(0x1000+8*n as u32,&d.to_le_bytes()).unwrap();
    }
    // DPL3 interrupt gates for INT 15h (0x5000) and INT 1Bh (0x5100).
    p.ram.write_bytes(0x2000+0x15*8,&0x0000_ee00_0008_5000u64.to_le_bytes()).unwrap();
    p.ram.write_bytes(0x2000+0x1b*8,&0x0000_ee00_0008_5100u64.to_le_bytes()).unwrap();
    p.image.ldt_tr[1]=crate::address::SystemSegment{selector:0x18,base:0x3000,limit:0x8f,kind:0x0b};
    p.ram.store(0x3004,MemWidth::Dword,0x7000).unwrap();
    p.ram.store(0x3008,MemWidth::Word,0x10).unwrap();
    p.ram.store(0x3066,MemWidth::Word,0x68).unwrap();
    p.ram.write_bytes(0x3068,&[0;0x28]).unwrap();
    // INT 15h gate: consume AL=20h (clear CF on V86 stack), else pass through (set CF).
    p.ram.write_bytes(0x5000,&[
        0x66,0x3d,0x20,0x4f,       // CMP AX, 4F20h
        0x75,0x07,                 // JNZ pass
        0x66,0x83,0x64,0x24,0x08,0xfe, // AND WORD [ESP+8], 0FFFEh
        0xcf,                      // IRETD
        0x66,0x83,0x4c,0x24,0x08,0x01, // pass: OR WORD [ESP+8], 1
        0xcf,                      // IRETD
    ]).unwrap();
    // INT 1Bh gate: record break callback at 6000h and return.
    p.ram.write_bytes(0x5100,&[
        0x50,0x66,0xb8,0x10,0x00,0x8e,0xd8,
        0xfe,0x05,0x00,0x60,0x00,0x00,
        0x58,0xcf,
    ]).unwrap();
    p.ram.write_bytes(0x7c00,&[0xeb,0xfe]).unwrap();
    p.ram.store(0x6000,MemWidth::Byte,0).unwrap();

    let send=|p:&mut Loaded,scan:u8|{
        p.selectors=[0,0xf000,0,0x123,0,0];p.image.selectors=p.selectors;
        p.image.segments=p.selectors.map(SegmentCache::v86);
        p.cpu.eip=0xf01b;p.cpu.eflags=0x23002;
        p.cpu.regs=[0x1111_2222,0x3333_4444,0x5555_6666,0x7777_8888,0x9000,0x9999_aaaa,0xbbbb_cccc,0xdddd_eeee];
        for (i,w) in [0x7c00,0,0x3002].into_iter().enumerate(){
            p.ram.store(0x9000+2*i as u32,MemWidth::Word,w).unwrap();
        }
        p.speaker.kbd.latch=Some(crate::pc::keyboard::Code{raw:scan,word:None});
        p.speaker.kbd.unread=true;
        p.speaker.pic.raise(1);p.speaker.pic.acknowledge_keyboard();
        let before_regs=p.cpu.regs;
        let r=run(p.clone(),512).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
        assert!(r.exceptions.is_empty(),"scan {scan:#x}: {:?}",r.exceptions);
        *p=r.loaded;
        assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
        assert_eq!(p.selectors[3],0x123);
        assert_eq!(p.cpu.eflags,0x23002);
        let mut expected_regs=before_regs;
        expected_regs[4]=0x9006;
        assert_eq!(p.cpu.regs,expected_regs,"registers clobbered on scan {scan:#x}");
        p.speaker.pic.write(0x20,0x0b).unwrap();
        assert_eq!(p.speaker.pic.read(0x20)&2,0,"IRQ1 EOI not sent for scan {scan:#x}");
    };

    let read_ring=|p:&Loaded|->Vec<u16>{
        let head=p.ram.load(0x41a,MemWidth::Word).unwrap();
        let tail=p.ram.load(0x41c,MemWidth::Word).unwrap();
        let mut out=Vec::new();
        let mut cur=head;
        while cur!=tail{
            out.push(p.ram.load(0x400+cur,MemWidth::Word).unwrap() as u16);
            cur=if cur+2>=0x3e{0x1e}else{cur+2};
        }
        out
    };

    // Normal, Shift, CapsLock, Ctrl, E0-prefixed nav (with NumLock), fake E0 shift, and INT 15h consume.
    send(&mut p,0x1e); // 'a' -> 1E61h
    send(&mut p,0x2a); // LShift down
    send(&mut p,0x1e); // 'A' -> 1E41h
    send(&mut p,0xaa); // LShift up
    send(&mut p,0x3a); send(&mut p,0xba); // CapsLock toggle on
    send(&mut p,0x1e); // 'A' -> 1E41h
    send(&mut p,0x3a); send(&mut p,0xba); // CapsLock toggle off
    send(&mut p,0x1d); // Ctrl down
    send(&mut p,0x2e); // Ctrl+C -> 2E03h
    send(&mut p,0x9d); // Ctrl up
    send(&mut p,0x45); send(&mut p,0xc5); // NumLock on
    send(&mut p,0xe0); send(&mut p,0x48); // E0 Up arrow -> 4800h (not '8')
    send(&mut p,0xe0); send(&mut p,0x2a); // E0 fake LShift ignored
    send(&mut p,0x20); // consumed by INT 15h AH=4Fh (CF=0)
    send(&mut p,0x1e); // 'a' -> 1E61h (Shift not stuck)
    assert_eq!(read_ring(&p),vec![0x1e61,0x1e41,0x1e41,0x2e03,0x4800,0x1e61]);

    // Ring wrap around 0040:0080..0082 (001E..003E): place head/tail at 003Ch.
    p.ram.store(0x41a,MemWidth::Word,0x3c).unwrap();
    p.ram.store(0x41c,MemWidth::Word,0x3c).unwrap();
    send(&mut p,0x1e);
    assert_eq!(p.ram.load(0x41c,MemWidth::Word).unwrap(),0x1e);
    assert_eq!(read_ring(&p),vec![0x1e61]);

    // Ctrl+Break: set 0040:0071 bit 7, flush ring, enqueue 0000h, call INT 1Bh.
    send(&mut p,0x1d);
    send(&mut p,0x46);
    assert_eq!(p.ram.load(0x471,MemWidth::Byte).unwrap()&0x80,0x80);
    assert_eq!(read_ring(&p),vec![0x0000]);
    assert_eq!(p.ram.load(0x6000,MemWidth::Byte).unwrap(),1);
}

#[test]
fn booted_pit_channel_zero_accepts_software_triggered_strobe(){
    let mut p=boot(&image(),0).unwrap();
    // Clockless port I/O is deterministic, and the counter takes explicit clocks.
    p.clock_offset=None;
    port_io(&mut p,0xee,0x43,0x38);
    port_io(&mut p,0xee,0x40,3);
    port_io(&mut p,0xee,0x40,0);
    port_io(&mut p,0xee,0x43,0);
    assert_eq!(port_io(&mut p,0xec,0x40,0),3);
    assert_eq!(port_io(&mut p,0xec,0x40,0),0);
    assert_eq!(p.speaker.pit.interrupts(4),0);
    assert_eq!(p.speaker.pit.interrupts(5),1);
    assert_eq!(p.speaker.pit.interrupts(100_000),1);
}

#[test]
fn booted_pit_channel_two_accepts_count_without_reprogramming_mode(){
    let mut disk=image();
    // Program a count using the BIOS's default mode 3 and low/high access.
    // Read it back with GATE low, then enable the speaker.
    let code=[
        0xb0,0x34,0xe6,0x42,
        0xb0,0x12,0xe6,0x42,
        0xb0,0x80,0xe6,0x43,
        0xe4,0x42,0xa2,0x00,0x06,
        0xe4,0x42,0xa2,0x01,0x06,
        0xb0,0x03,0xe6,0x61,
        0xfa,0xf4,
    ];
    disk[..code.len()].copy_from_slice(&code);
    let r=run(boot(&disk,0).unwrap(),100).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.loaded.ram.load(0x600,MemWidth::Word).unwrap(),0x1234);
    assert_eq!(r.loaded.speaker.tone(),1_193_182/0x1234);
}

#[test]
fn vm86_int10_mode_set_traps_vga_ports_and_preserves_host_vbe(){
    let mut p=vm86_disk_frame();
    p.cpu.regs[0]=0x4f02;p.cpu.regs[3]=0x4122;
    crate::bios::vbe::service(&mut p).unwrap();
    assert!(p.vga.vbe.active.is_some());
    assert!(p.ram.svga().is_some());

    trap_vm86_io(&mut p);
    p.cpu.eip=0xf030;p.cpu.regs[0]=0x12340003;p.cpu.eflags=0x20002;
    let r=run(p,100).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.exceptions.len(),1);
    assert_eq!(r.exceptions[0].vector,13);
    let p=r.loaded;
    assert_eq!(p.ram.load(0x6000,MemWidth::Byte).unwrap(),1);
    assert!(p.vga.vbe.active.is_some());
    assert!(p.ram.svga().is_some());
}

#[test]
fn vm86_int10_untrapped_mode_set_leaves_vbe_and_loads_font(){
    let mut p=vm86_disk_frame();
    p.cpu.regs[0]=0x4f02;p.cpu.regs[3]=0x4122;
    crate::bios::vbe::service(&mut p).unwrap();
    assert!(p.vga.vbe.active.is_some());
    assert!(p.ram.svga().is_some());
    p.ram.store(0xb8000,MemWidth::Word,0x5555).unwrap();

    p.cpu.eip=0xf030;p.cpu.regs[0]=0x12340003;
    let r=run(p,60_000).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0],0x12340003);
    assert!(p.vga.vbe.active.is_none());
    assert!(!p.ram.svga().unwrap().banked());
    assert!(p.ram.planar().is_none());
    assert_eq!(p.vga.display,pil_pc::vga::Display{mode:3,columns:80,rows:25});
    assert_eq!(p.vga.crtc()[1],0x4f);
    assert_eq!(p.vga.crtc()[9],0x4f);
    assert_eq!(p.vga.crtc()[10..=11],[0x0d,0x0e]);
    assert_eq!(p.vga.idle.seq,[3,0,3,0,2]);
    assert_eq!(p.vga.attr[16],0x0c);
    assert_eq!(p.ram.load(0xb8000,MemWidth::Word).unwrap(),0x0720);
    let font=p.vga.font.as_ref().expect("text font loaded in plane 2");
    assert!((0..16).any(|i|font.peek(2,65*32+i)!=0));
}

#[test]
fn vm86_int10_teletype_reflects_unmapped_vram_page_fault(){
    let mut p=vm86_disk_frame();
    p.image.tables=[(23,0x3000),(14*8+7,0x4000)];
    for (n,d) in [0u64,0x00cf9a000000ffff,0x00cf92000000ffff].iter().enumerate(){
        p.ram.write_bytes(0x3000+8*n as u32,&d.to_le_bytes()).unwrap();
    }
    p.ram.write_bytes(0x4000+14*8,&0x0000_8e00_0008_6000u64.to_le_bytes()).unwrap();
    p.image.ldt_tr[1]=crate::address::SystemSegment{selector:0x18,base:0x5000,limit:0xef,kind:0x0b};
    p.ram.store(0x5004,MemWidth::Dword,0x7000).unwrap();
    p.ram.store(0x5008,MemWidth::Word,0x10).unwrap();
    p.ram.store(0x5066,MemWidth::Word,0x68).unwrap();
    p.ram.write_bytes(0x5068,&[0;0x88]).unwrap();
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    for i in 0..1024u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
    p.ram.store(0x2000+4*0xb8,MemWidth::Dword,0).unwrap();
    p.ram.write_bytes(0x6000,&[
        0x50,0x66,0xb8,0x10,0x00,0x8e,0xd8,
        0xc7,0x05,0xe0,0x22,0x00,0x00,0x07,0x80,0x0b,0x00,
        0x58,0x83,0xc4,0x04,0xcf,
    ]).unwrap();

    p.cpu.eip=0xf030;p.cpu.regs[0]=0x12340e41;p.cpu.regs[3]=0x0007;
    p.image.paging=true;p.image.controls[1]=0x1000;
    let rom_base=u32::from(crate::bios::int10_rom::GUEST_OFFSET);
    let r=run(p,256).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert_eq!(r.exceptions.len(),1);
    assert_eq!(r.exceptions[0].vector,14);
    assert_eq!(r.exceptions[0].cs,0xf000);
    assert!((rom_base..rom_base+0x1000).contains(&r.exceptions[0].eip),"{:x}",r.exceptions[0].eip);
    assert_eq!(r.loaded.image.controls[0],0xb8000);
    let p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0],0x12340e41);
    assert_eq!(p.ram.load(0xb8000,MemWidth::Byte).unwrap(),u32::from(b'A'));
    assert_eq!(p.ram.load(0x450,MemWidth::Word).unwrap(),1);
    assert_eq!(p.vga.crtc()[14..=15],[0,1]);
}

#[test]
fn vm86_int10_write_char_preflight_reflects_unmapped_vram_page_fault(){
    let mut p=vm86_disk_frame();
    p.image.tables=[(23,0x3000),(14*8+7,0x4000)];
    for (n,d) in [0u64,0x00cf9a000000ffff,0x00cf92000000ffff].iter().enumerate(){
        p.ram.write_bytes(0x3000+8*n as u32,&d.to_le_bytes()).unwrap();
    }
    p.ram.write_bytes(0x4000+14*8,&0x0000_8e00_0008_6000u64.to_le_bytes()).unwrap();
    p.image.ldt_tr[1]=crate::address::SystemSegment{selector:0x18,base:0x5000,limit:0xef,kind:0x0b};
    p.ram.store(0x5004,MemWidth::Dword,0x7000).unwrap();
    p.ram.store(0x5008,MemWidth::Word,0x10).unwrap();
    p.ram.store(0x5066,MemWidth::Word,0x68).unwrap();
    p.ram.write_bytes(0x5068,&[0;0x88]).unwrap();
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    for i in 0..1024u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
    p.ram.store(0x2000+4*0xb8,MemWidth::Dword,0).unwrap();
    p.ram.write_bytes(0x6000,&[
        0x50,0x66,0xb8,0x10,0x00,0x8e,0xd8,
        0xc7,0x05,0xe0,0x22,0x00,0x00,0x07,0x80,0x0b,0x00,
        0x58,0x83,0xc4,0x04,0xcf,
    ]).unwrap();

    p.cpu.eip=0xf030;p.cpu.regs[0]=0x12340942;p.cpu.regs[1]=0x0001;p.cpu.regs[3]=0x001e;
    p.image.paging=true;p.image.controls[1]=0x1000;
    let cb=u32::from(crate::bios::vectors::VIDEO_CALLBACK_OFFSET);
    let r=run(p,16).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert_eq!(r.exceptions.len(),1);
    assert_eq!((r.exceptions[0].vector,r.exceptions[0].cs,r.exceptions[0].eip),(14,0xf000,cb));
    assert_eq!(r.loaded.image.controls[0],0xb8000);
    let r=run(r.loaded,16).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.ram.load(0xb8000,MemWidth::Word).unwrap(),0x1e42);
}

#[test]
fn vm86_int10_teletype_traps_crtc_cursor_and_scrolls(){
    // 1. Trapped CRTC ports (3D4h/3D5h denied in TSS I/O bitmap) raise #GP on cursor update.
    let mut p=vm86_disk_frame();
    p.image.tables=[(23,0x1000),(14*8+7,0x2000)];
    for (n,d) in [0u64,0x00cf9a000000ffff,0x00cf92000000ffff].iter().enumerate(){
        p.ram.write_bytes(0x1000+8*n as u32,&d.to_le_bytes()).unwrap();
    }
    p.ram.write_bytes(0x2000+13*8,&0x0000_8e00_0008_5000u64.to_le_bytes()).unwrap();
    p.image.ldt_tr[1]=crate::address::SystemSegment{selector:0x18,base:0x3000,limit:0xf0,kind:0x0b};
    p.ram.store(0x3004,MemWidth::Dword,0x7000).unwrap();
    p.ram.store(0x3008,MemWidth::Word,0x10).unwrap();
    p.ram.store(0x3066,MemWidth::Word,0x68).unwrap();
    p.ram.write_bytes(0x3068,&[0xff;0x80]).unwrap();
    p.ram.store(0x6000,MemWidth::Byte,0).unwrap();
    p.ram.write_bytes(0x5000,&[
        0x50,0x66,0xb8,0x10,0x00,0x8e,0xd8,
        0xc6,0x05,0x00,0x60,0x00,0x00,0x01,
        0x58,0x83,0xc4,0x04,0xfa,0xf4,
    ]).unwrap();
    p.cpu.eip=0xf030;p.cpu.regs[0]=0x12340e58;
    let r=run(p,128).unwrap();
    assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
    assert_eq!(r.exceptions.len(),1);
    assert_eq!(r.exceptions[0].vector,13);
    assert_eq!(r.loaded.ram.load(0x6000,MemWidth::Byte).unwrap(),1);
    assert_eq!(r.loaded.ram.load(0xb8000,MemWidth::Byte).unwrap(),u32::from(b'X'));
    assert_eq!(r.loaded.ram.load(0x450,MemWidth::Word).unwrap(),1);

    // 2. Untrapped teletype updates VRAM, BDA cursor, and CRTC 0Eh/0Fh while preserving state.
    let call_tt=|p:&mut Loaded,ch:u8|{
        p.selectors=[0,0xf000,0,0x1234,0x5678,0x9abc];p.image.selectors=p.selectors;
        p.image.segments=p.selectors.map(SegmentCache::v86);
        p.cpu.eip=0xf030;p.cpu.eflags=0x23202;
        for (i,w) in [0x7c00,0,0x3202].into_iter().enumerate(){
            p.ram.store(0x9000+2*i as u32,MemWidth::Word,w).unwrap();
        }
        p.cpu.regs=[0x1111_0e00|u32::from(ch),0x2222_3333,0x4444_5555,0x6666_7777,0x9000,0x8888_9999,0xaaaa_bbbb,0xcccc_dddd];
        let before=p.cpu.regs;
        let r=run(p.clone(),3000).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
        assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
        *p=r.loaded;
        let mut expected=before;
        expected[4]=0x9006;
        assert_eq!(p.cpu.regs,expected);
        assert_eq!(p.selectors[2..],[0,0x1234,0x5678,0x9abc]);
        assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.eflags),(0,0x7c00,0x23202));
    };

    let mut p=vm86_disk_frame();
    p.ram.store(0xb8000,MemWidth::Word,0x1e20).unwrap();
    call_tt(&mut p,b'A');
    assert_eq!(p.ram.load(0xb8000,MemWidth::Word).unwrap(),0x1e41);
    assert_eq!(p.ram.load(0x450,MemWidth::Word).unwrap(),1);
    assert_eq!(p.vga.crtc()[14..=15],[0,1]);

    call_tt(&mut p,8); // BS -> col 0
    assert_eq!(p.ram.load(0x450,MemWidth::Word).unwrap(),0);
    assert_eq!(p.vga.crtc()[14..=15],[0,0]);
    call_tt(&mut p,8); // BS at col 0 stays 0
    assert_eq!(p.ram.load(0x450,MemWidth::Word).unwrap(),0);

    call_tt(&mut p,b'B');
    call_tt(&mut p,13); // CR -> col 0
    call_tt(&mut p,10); // LF -> row 1, col 0
    assert_eq!(p.ram.load(0x450,MemWidth::Word).unwrap(),0x0100);
    assert_eq!(p.vga.crtc()[14..=15],[0,80]);

    // Line wrap at bottom-right cell scrolls up 1 row using incoming attribute (0x2f).
    p.ram.store(0xb8000+80*2,MemWidth::Word,0x175a).unwrap(); // 'Z' at row 1, col 0
    p.ram.store(0xb8000+(24*80+79)*2,MemWidth::Word,0x2f20).unwrap();
    p.ram.store(0x450,MemWidth::Word,(24<<8)|79).unwrap();
    call_tt(&mut p,b'!');
    assert_eq!(p.ram.load(0xb8000,MemWidth::Word).unwrap(),0x175a);
    assert_eq!(p.ram.load(0xb8000+(23*80+79)*2,MemWidth::Word).unwrap(),0x2f21);
    assert_eq!(p.ram.load(0xb8000+(24*80)*2,MemWidth::Word).unwrap(),0x2f20);
    assert_eq!(p.ram.load(0xb8000+(24*80+79)*2,MemWidth::Word).unwrap(),0x2f20);
    assert_eq!(p.ram.load(0x450,MemWidth::Word).unwrap(),24<<8);
    assert_eq!(p.vga.crtc()[14..=15],[0x07,0x80]); // 24 * 80 = 1920 = 0x0780
}

#[test]
fn vm86_int16_blocking_read_halts_until_key_arrives(){
    let mut p=vm86_disk_frame();
    p.image.tables=[(23,0x1000),(14*8+7,0x2000)];
    for (n,d) in [0u64,0x00cf9a000000ffff,0x00cf92000000ffff].iter().enumerate(){
        p.ram.write_bytes(0x1000+8*n as u32,&d.to_le_bytes()).unwrap();
    }
    p.ram.write_bytes(0x2000+13*8,&0x0000_8e00_0008_5000u64.to_le_bytes()).unwrap();
    p.image.ldt_tr[1]=crate::address::SystemSegment{selector:0x18,base:0x3000,limit:0x67,kind:0x0b};
    p.ram.store(0x3004,MemWidth::Dword,0x7000).unwrap();
    p.ram.store(0x3008,MemWidth::Word,0x10).unwrap();
    p.ram.store(0x6000,MemWidth::Byte,0).unwrap();
    // #GP handler: skip trapped HLT (1 byte), record marker, enqueue 'a', IRETD.
    p.ram.write_bytes(0x5000,&[
        0x50,0x66,0xb8,0x10,0x00,0x8e,0xd8,
        0xc6,0x05,0x00,0x60,0x00,0x00,0x01,
        0x66,0xc7,0x05,0x1e,0x04,0x00,0x00,0x61,0x1e,
        0x66,0xc7,0x05,0x1c,0x04,0x00,0x00,0x20,0x00,
        0x83,0x44,0x24,0x08,0x01,
        0x58,0x83,0xc4,0x04,0xcf,
    ]).unwrap();

    p.cpu.eip=0xf042;p.cpu.regs[0]=0x12340000;p.cpu.eflags=0x23002;
    let r=run(p,40).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert_eq!(r.exceptions.len(),1);
    assert_eq!(r.exceptions[0].vector,13);
    let p=r.loaded;
    assert_eq!(p.ram.load(0x6000,MemWidth::Byte).unwrap(),1);
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0],0x12341e61);
    assert_eq!(crate::bios::console::ring(&p).unwrap(),(0x20,0x20));
}

#[test]
fn vm86_int16_capability_checks_return_enhanced_and_preserve_flags(){
    for (eax_in,eax_out) in [(0x1234_92fc,0x1234_80fc),(0x5678_a2fc,0x5678_a2fc)]{
        let mut p=vm86_disk_frame();
        p.cpu.eip=0xf042;
        p.cpu.regs[0]=eax_in;
        p.cpu.eflags=0x23203;
        p.ram.store(0x9004,MemWidth::Word,0x3203).unwrap();
        let r=run(p,16).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
        assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
        let p=r.loaded;
        assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
        assert_eq!(p.cpu.regs[0],eax_out);
        assert_eq!(p.cpu.eflags,0x23203);
    }
}

#[test]
fn vm86_int16_standard_read_strips_e0_low_byte_from_extended_arrows(){
    let mut p=vm86_disk_frame();
    crate::bios::console::enqueue(&mut p,0x48e0).unwrap();
    p.cpu.eip=0xf042;p.cpu.regs[0]=0x12340100;p.cpu.eflags=0x23242;
    let r=run(p,32).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let mut p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0],0x12344800);
    assert_eq!(p.cpu.eflags&0x40,0);

    p.selectors=[0,0xf000,0,0,0,0];p.image.selectors=p.selectors;
    p.image.segments=p.selectors.map(SegmentCache::v86);
    p.cpu.eip=0xf042;p.cpu.regs[0]=0x12340000;p.cpu.regs[4]=0x9000;p.cpu.eflags=0x23202;
    for (i,w) in [0x7c00,0,0x3202].into_iter().enumerate(){
        p.ram.store(0x9000+2*i as u32,MemWidth::Word,w).unwrap();
    }
    let r=run(p,32).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.cpu.regs[0],0x12344800);
}

#[test]
fn vm86_int10_cursor_shape_emulates_cga_scanlines_in_vga_text(){
    let call_01=|p:&mut Loaded,cx:u16|{
        p.selectors=[0,0xf000,0,0,0,0];p.image.selectors=p.selectors;
        p.image.segments=p.selectors.map(SegmentCache::v86);
        p.cpu.eip=0xf030;p.cpu.eflags=0x23202;
        for (i,w) in [0x7c00,0,0x3202].into_iter().enumerate(){
            p.ram.store(0x9000+2*i as u32,MemWidth::Word,w).unwrap();
        }
        p.cpu.regs[0]=0x12340100;
        p.cpu.regs[1]=0x5678_0000|u32::from(cx);
        p.cpu.regs[4]=0x9000;
        let r=run(p.clone(),128).unwrap();
        assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
        assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
        *p=r.loaded;
        assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
        assert_eq!(p.cpu.regs[1],0x5678_0000|u32::from(cx));
        assert_eq!(p.ram.load(0x460,MemWidth::Word).unwrap(),u32::from(cx));
    };

    let mut p=vm86_disk_frame();
    call_01(&mut p,0x0607);
    assert_eq!(p.vga.crtc()[10..=11],[0x0d,0x0e]);

    call_01(&mut p,0x0007);
    assert_eq!(p.vga.crtc()[10..=11],[0x00,0x0e]);

    call_01(&mut p,0x2000);
    assert_eq!(p.vga.crtc()[10..=11],[0x20,0x00]);

    call_01(&mut p,0x0e0f);
    assert_eq!(p.vga.crtc()[10..=11],[0x0e,0x0f]);

    p.ram.store(0x487,MemWidth::Byte,0x61).unwrap();
    call_01(&mut p,0x0607);
    assert_eq!(p.vga.crtc()[10..=11],[0x06,0x07]);
}

#[test]
fn vm86_int10_planar_teletype_writes_planes_with_paging_enabled(){
    let mut p=vm86_disk_frame();
    p.cpu.regs[0]=0x0012;
    crate::bios::console::display(&mut p,0).unwrap();
    assert!(p.ram.planar().is_some());

    // Identity-map low 4 MiB only; host-only PLANE_ALIAS (0xF000_0000) is unmapped in CR3.
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    for i in 0..1024u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
    p.image.paging=true;p.image.controls[1]=0x1000;

    p.cpu.eip=0xf030;p.cpu.regs[0]=0x12340e56;p.cpu.regs[3]=0x0007; // 'V' in white (7)
    let r=run(p,64).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let p=r.loaded;
    assert_eq!((p.selectors[1],p.cpu.eip,p.cpu.regs[4]),(0,0x7c00,0x9006));
    assert_eq!(p.ram.load(0x450,MemWidth::Word).unwrap(),1);
    let planar=p.ram.planar().unwrap();
    for plane in 0..3usize{
        assert!((0..16).any(|row|planar.peek(plane,row*80)!=0),"plane {plane} missing glyph pixels");
    }
    assert!((0..16).all(|row|planar.peek(3,row*80)==0));
}

#[test]
fn cmos_alarm_bytes_round_trip_independently_across_set(){
    let mut p=boot(&image(),0).unwrap();
    let alarm=[(1,0x11),(3,0xc0),(5,0x23)];
    for (index,value) in alarm{
        port_io(&mut p,0xee,0x70,index);
        assert_eq!(port_io(&mut p,0xec,0x71,0),0);
        port_io(&mut p,0xee,0x71,value);
    }
    port_io(&mut p,0xee,0x70,0x0b);
    port_io(&mut p,0xee,0x71,0x82);
    for (index,value) in alarm{
        port_io(&mut p,0xee,0x70,index);
        assert_eq!(port_io(&mut p,0xec,0x71,0),value);
    }
    port_io(&mut p,0xee,0x70,3);
    port_io(&mut p,0xee,0x71,0xff);
    port_io(&mut p,0xee,0x70,0x0b);
    port_io(&mut p,0xee,0x71,2);
    port_io(&mut p,0xee,0x70,3);
    assert_eq!(port_io(&mut p,0xec,0x71,0),0xff);
}

#[test]
fn real_mode_tf_after_popf_saves_next_ip_even_for_halt(){
    for opcode in [0x90,0xf4]{
        let mut disk=image();
        // CLI, PUSH 0102h, POPF, NOP or HLT, sentinel HLT
        disk[..7].copy_from_slice(&[0xfa,0x68,2,1,0x9d,opcode,0xf4]);
        let mut p=boot(&disk,0).unwrap();
        p.ram.store(4,MemWidth::Dword,0x600).unwrap();
        p.ram.store(0x600,MemWidth::Byte,0xf4).unwrap();
        let r=run(p,32).unwrap();
        assert!(matches!(r.stop,Stop::Monitor(_)),"{:?}",r.stop);
        let p=r.loaded;
        assert_eq!(p.cpu.eip,0x600);
        assert_eq!(p.cpu.eflags&0x300,0);
        let sp=p.cpu.regs[4]&0xffff;
        assert_eq!(p.ram.load(sp,MemWidth::Word).unwrap(),0x7c06);
        assert_eq!(p.ram.load(sp+4,MemWidth::Word).unwrap()&0x300,0x100);
        assert_ne!(p.image.debug[4]&0x4000,0);
    }
}

#[test]
fn primary_ata_diagnostics_keep_failed_probe_across_reset(){
    let mut disk=vec![0;16*63*512];
    disk[510..512].copy_from_slice(&[0x55,0xaa]);
    let mut p=boot(&disk,0x80).unwrap();
    port_io(&mut p,0xee,0x1f7,0xa1); // IDENTIFY PACKET on fixed disk
    port_io(&mut p,0xee,0x3f6,4);
    port_io(&mut p,0xee,0x3f6,0);
    port_io(&mut p,0xee,0x1f7,0xec);
    let [master,slave]=p.ata.activity();
    assert_eq!((master.commands,master.identifies,master.failures),(2,1,1));
    assert_eq!(master.last_command,Some(0xec));
    assert_eq!(master.last_failure,Some((0xa1,4)));
    assert_eq!(slave.commands,0);
}

#[test]
fn apm_real_mode_power_off_exits_cleanly(){
    let mut disk=image();
    let code:&[u8]=&[
        0xb8,0x00,0x53,0x33,0xdb,0xcd,0x15,                // 00: 5300h install check
        0x72,0x3b,                                         // 07: jc fail (68)
        0x81,0xfb,0x4d,0x50,                               // 09: cmp bx,'PM'
        0x75,0x35,                                         // 13: jne fail (68)
        0x3d,0x01,0x01,                                    // 15: cmp ax,0101h
        0x72,0x30,                                         // 18: jb fail (68)
        0xb8,0x01,0x53,0x33,0xdb,0xcd,0x15,                // 20: 5301h connect
        0xb8,0x0e,0x53,0x33,0xdb,0xb9,0x01,0x01,0xcd,0x15, // 27: 530Eh driver version 1.1
        0xb8,0x0f,0x53,0xbb,0x01,0x00,0x8b,0xcb,0xcd,0x15, // 37: 530Fh engage
        0xb8,0x08,0x53,0xbb,0x01,0x00,0x8b,0xcb,0xcd,0x15, // 47: 5308h enable
        0xb8,0x07,0x53,0xbb,0x01,0x00,0xb9,0x03,0x00,0xcd,0x15, // 57: 5307h power off
        0xfa,0xf4,                                         // 68: fail/trap: cli; hlt
    ];
    disk[..code.len()].copy_from_slice(code);
    let r=run(boot(&disk,0).unwrap(),1000).unwrap();
    assert_eq!(r.stop,Stop::Exit(0),"{:?}",r.stop);
    assert_eq!(r.exception_count,0);
}

#[test]
fn vm86_int10_1bh_writes_paged_buffer_and_reflects_page_fault(){
    // 1) Non-identity paging: linear 0x8000 maps to physical 0x12000 (not 0x8000).
    let mut p=vm86_disk_frame();
    p.cpu.regs[0]=0x0003;
    crate::bios::console::display(&mut p,0).unwrap();
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    for i in 0..1024u32{
        let phys=if i==8{0x12000}else{i<<12};
        p.ram.store(0x2000+4*i,MemWidth::Dword,phys|7).unwrap();
    }
    p.ram.write_bytes(0x8000,&[0x55u8;64]).unwrap();
    p.ram.write_bytes(0x12000,&[0xaau8;64]).unwrap();
    p.image.paging=true;p.image.controls[1]=0x1000;
    p.selectors[0]=0x0800;p.image.selectors[0]=0x0800;p.image.segments[0]=SegmentCache::v86(0x0800);
    p.cpu.eip=0xf030;p.cpu.regs[0]=0x1b00;p.cpu.regs[3]=0;p.cpu.regs[7]=0;
    let r=run(p,64).unwrap();
    assert!(matches!(r.stop,Stop::Budget),"{:?}",r.stop);
    assert!(r.exceptions.is_empty(),"{:?}",r.exceptions);
    let p=r.loaded;
    assert_eq!(p.cpu.regs[0]&0xff,0x1b);
    assert_eq!(&p.ram.bytes()[0x8000..0x8040],&[0x55u8;64]);
    let out=&p.ram.bytes()[0x12000..0x12040];
    assert_eq!(u32::from_le_bytes([out[0],out[1],out[2],out[3]]),crate::bios::video_parameters::STATIC_FUNC_TABLE);
    assert_eq!((out[0x04],out[0x22]),(0x03,25));
    assert_eq!(u16::from_le_bytes([out[0x05],out[0x06]]),80);
    assert_eq!(u16::from_le_bytes([out[0x27],out[0x28]]),16);

    // 2) Buffer crossing an unmapped page (0xffe0..0x10020 with page 0x10 unmapped): #PF, zero bytes changed, AL untouched.
    // Keep page 8 mapped because the VM86 stack grows down from 0x9000 into 0x8ffe.
    let mut p=vm86_disk_frame();
    p.cpu.regs[0]=0x0003;
    crate::bios::console::display(&mut p,0).unwrap();
    // GDT + IDT #PF gate (vec 14 -> 0008:0x6000) + ring-0 TSS so #PF delivers cleanly.
    // Keep IDT at 0x5800 so it does not overlap the page table at 0x2000..0x3000.
    p.image.tables=[(23,0x1800),(14*8+7,0x5800)];
    for (i,q) in [0u64,0x00cf_9a00_0000_ffff,0x00cf_9200_0000_ffff].into_iter().enumerate(){
        p.ram.write_bytes(0x1800+(i*8)as u32,&q.to_le_bytes()).unwrap();
    }
    let gate=[0x00u8,0x60,0x08,0x00,0x00,0x8e,0x00,0x00];
    p.ram.write_bytes(0x5800+14*8,&gate).unwrap();
    p.image.ldt_tr[1]=crate::address::SystemSegment{selector:0x18,base:0x3000,limit:103,kind:0x0b};
    p.ram.store(0x3004,MemWidth::Dword,0x4000).unwrap();
    p.ram.store(0x3008,MemWidth::Word,0x10).unwrap();
    p.ram.store(0x6000,MemWidth::Byte,0xf4).unwrap();
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    for i in 0..1024u32{
        let entry=if i==0x10{0}else{(i<<12)|7};
        p.ram.store(0x2000+4*i,MemWidth::Dword,entry).unwrap();
    }
    p.ram.write_bytes(0xffe0,&[0xccu8;32]).unwrap();
    p.image.paging=true;p.image.controls[1]=0x1000;
    p.selectors[0]=0x0ffe;p.image.selectors[0]=0x0ffe;p.image.segments[0]=SegmentCache::v86(0x0ffe);
    p.cpu.eip=0xf030;p.cpu.regs[0]=0x1b00;p.cpu.regs[3]=0;p.cpu.regs[7]=0;
    let r=run(p,16).unwrap();
    assert_eq!(r.exception_count,1,"{:?}",r.exceptions);
    assert_eq!(r.exceptions[0].vector,14);
    assert_eq!(r.loaded.image.controls[0],0x10000);
    assert_eq!(r.loaded.cpu.regs[0]&0xff,0x00);
    assert_eq!(&r.loaded.ram.bytes()[0xffe0..0x10000],&[0xccu8;32]);
}

#[test]
fn acpi_enable_pm_timer_s5_power_off_and_reset(){
    // Real-mode guest locates RSDP -> RSDT -> FADT in ROM, enables ACPI via
    // SMI_CMD, verifies SCI_EN in PM1a_CNT, reads PM_TMR twice (dword IN),
    // and requests S5 power-off by writing 0x3400 to PM1a_CNT.
    let mut sector=vec![0u8;512];
    let code:[u8;_]=[
        // Point DS=F000h, scan for "RSD PTR " at C100h -> RSDT -> FADT.
        0xb8,0x00,0xf0,0x8e,0xd8, // MOV AX, F000h; MOV DS, AX
        0xbe,0x00,0xc1,           // MOV SI, C100h (RSDP)
        0x66,0x8b,0x44,0x10,      // MOV EAX, [SI+10h] (RSDT phys)
        0x25,0xff,0xff,           // AND AX, FFFFh -> RSDT offset C120h
        0x89,0xc6,                // MOV SI, AX
        0x66,0x8b,0x44,0x24,      // MOV EAX, [SI+24h] (FADT phys)
        0x89,0xc6,                // MOV SI, AX
        0x66,0x8b,0x54,0x30,      // MOV EDX, [SI+30h] (SMI_CMD = 00B2h)
        0x8a,0x44,0x34,           // MOV AL, [SI+34h]  (ACPI_ENABLE = F1h)
        0xee,                     // OUT DX, AL
        0x66,0x8b,0x54,0x40,      // MOV EDX, [SI+40h] (PM1a_CNT = 0604h)
        0xed,                     // IN AX, DX -> SCI_EN bit 0 must be 1
        0x89,0xc3,                // MOV BX, AX
        0x66,0x8b,0x54,0x4c,      // MOV EDX, [SI+4Ch] (PM_TMR = 0608h)
        0x66,0xed,                // IN EAX, DX (first sample)
        0x66,0x89,0xc1,           // MOV ECX, EAX
        0x66,0xed,                // IN EAX, DX (second sample)
        0x66,0x29,0xc8,           // SUB EAX, ECX
        0x66,0x89,0xc7,           // MOV EDI, EAX (delta)
        0x66,0x8b,0x54,0x40,      // MOV EDX, [SI+40h] (PM1a_CNT = 0604h)
        0xb8,0x01,0x34,           // MOV AX, 3401h (SLP_EN | S5 << 10 | SCI_EN)
        0xef,                     // OUT DX, AX -> Stop::Exit(0)
        0xf4,                     // HLT (unreachable)
    ];
    sector[..code.len()].copy_from_slice(&code);
    sector[510..512].copy_from_slice(&[0x55,0xaa]);
    let mut disk=vec![0u8;1440*1024];
    disk[..512].copy_from_slice(&sector);
    let mut p=boot::boot(&disk,0).unwrap();
    p.clock_offset=None;
    let r=run(p,100).unwrap();
    assert_eq!(r.stop,Stop::Exit(0));
    assert_eq!(r.loaded.cpu.regs[3]&1,1,"SCI_EN must be set after ACPI_ENABLE");
    assert_eq!(r.loaded.cpu.regs[7],1,"unclocked PM_TMR must advance monotonically");
    assert_eq!(r.instructions.get("ACPI S5 power off"),Some(&1));

    // Hardware reset clears SCI_EN back to legacy mode.
    let mut p=r.loaded;
    assert!(p.speaker.acpi.sci_enabled());
    crate::bios::boot::reset(&mut p).unwrap();
    assert!(!p.speaker.acpi.sci_enabled());

    // Non-booted DOS sessions reject ACPI PM ports.
    let dos_p=load(&[0xba,0x04,0x06,0xec,0xf4],"acpi-off.com").unwrap();
    let dos_r=run(dos_p,10).unwrap();
    assert!(matches!(dos_r.stop,Stop::Service(_)),"{:?}",dos_r.stop);
}

#[test]
fn com1_irq4_does_not_retrigger_while_isr_defers_rbr_read(){
    let mut sector=vec![0u8;512];
    // Main loop at 0000:7C00: install INT 0Ch handler at 0000:7C60,
    // unmask only IRQ 4 (IMR = EFh), enable IF, and spin.
    let main_code:[u8;39]=[
        0xfa,                         // CLI
        0x31,0xc0,                    // XOR AX, AX
        0x8e,0xd8,                    // MOV DS, AX
        0x8e,0xc0,                    // MOV ES, AX
        0x8e,0xd0,                    // MOV SS, AX
        0xbc,0x00,0x7c,               // MOV SP, 7C00h
        0xc7,0x06,0x00,0x7d,0x00,0x00,// MOV WORD [7D00h], 0
        0xc7,0x06,0x30,0x00,0x60,0x7c,// MOV WORD [0030h], 7C60h (INT 0Ch offset)
        0xc7,0x06,0x32,0x00,0x00,0x00,// MOV WORD [0032h], 0000h (INT 0Ch segment)
        0xb0,0xef,                    // MOV AL, 0EFh (unmask IRQ 4 only)
        0xe6,0x21,                    // OUT 21h, AL
        0xfb,                         // STI
        0xeb,0xfe,                    // JMP $
        0x90,0x90,
    ];
    // INT 0Ch ISR at 0000:7C60: increment counter, send EOI, enable IF
    // (like an OS HAL), leave COM1 RBR unread, and return via IRET.
    let isr_code:[u8;15]=[
        0x50,                         // PUSH AX
        0x1e,                         // PUSH DS
        0x31,0xc0,                    // XOR AX, AX
        0x8e,0xd8,                    // MOV DS, AX
        0xff,0x06,0x00,0x7d,          // INC WORD [7D00h]
        0xb0,0x20,                    // MOV AL, 20h
        0xe6,0x20,                    // OUT 20h, AL (EOI)
        0xfb,                         // STI
    ];
    let isr_tail:[u8;3]=[
        0x1f,                         // POP DS
        0x58,                         // POP AX
        0xcf,                         // IRET
    ];
    sector[..main_code.len()].copy_from_slice(&main_code);
    sector[0x60..0x60+isr_code.len()].copy_from_slice(&isr_code);
    sector[0x60+isr_code.len()..0x60+isr_code.len()+isr_tail.len()].copy_from_slice(&isr_tail);
    sector[510..512].copy_from_slice(&[0x55,0xaa]);
    let mut disk=vec![0u8;1440*1024];
    disk[..512].copy_from_slice(&sector);

    let mut p=boot::boot(&disk,0).unwrap();
    p.clock_offset=None;
    crate::pc::serial::attach(&mut p).unwrap();
    p.com1.as_mut().unwrap().attach_mouse();

    // Run until the ISR is installed, IRQ 4 is unmasked, and IF=1.
    let mut session=session::Session::new(p);
    session.run(200).unwrap();

    // Enable DTR/RTS/OUT2, discard initial 'M', enable RDA interrupt, and queue 3-byte packet.
    {
        let m=session.machine_mut().unwrap();
        crate::pc::serial::io(m,0x3fc,false,0x0b).unwrap();
        assert_eq!(crate::pc::serial::io(m,0x3f8,true,0).unwrap(),Some(b'M'));
        crate::pc::serial::io(m,0x3f9,false,0x01).unwrap();
        let com1=m.com1.as_mut().unwrap();
        let pic=&mut m.speaker.pic;
        com1.mouse_motion(10,-5,1,pic);
    }

    // Must fire exactly once even though the ISR sends EOI, runs STI, and leaves RBR unread.
    session.run(5_000).unwrap();
    let count=|s:&session::Session|{
        let m=s.machine().unwrap().clone();
        m.ram.load(0x7d00,MemWidth::Word).unwrap()
    };
    assert_eq!(count(&session),1,"edge-triggered IRQ 4 must not storm while RBR is unread");

    // Each RBR read while bytes remain queued produces one new IRQ 4 edge.
    crate::pc::serial::io(session.machine_mut().unwrap(),0x3f8,true,0).unwrap();
    session.run(1_000).unwrap();
    assert_eq!(count(&session),2);

    crate::pc::serial::io(session.machine_mut().unwrap(),0x3f8,true,0).unwrap();
    session.run(1_000).unwrap();
    assert_eq!(count(&session),3);

    crate::pc::serial::io(session.machine_mut().unwrap(),0x3f8,true,0).unwrap();
    session.run(1_000).unwrap();
    assert_eq!(count(&session),3);
    assert!(session.machine().unwrap().com1.as_ref().unwrap().rx.is_empty());
    assert_eq!(session.com1_irq4,3);
}

#[test]
fn ata_dword_pio_splits_into_two_little_endian_words(){
    let mut disk=vec![0u8;16*63*512];
    disk[..8].copy_from_slice(&[0x11,0x22,0x33,0x44,0x55,0x66,0x77,0x88]);
    let mut p=boot(&disk,0x80).unwrap();
    let pio=|m:&mut Loaded,first:u8,port:u16,width:u8,value:u32|->u32{
        m.cpu.regs[0]=value;
        ports::transfer(m,first,port,width).unwrap();
        m.cpu.regs[0]
    };

    // Unattached secondary ATA data port floats high for dword reads.
    assert_eq!(pio(&mut p,0xed,0x170,4,0),0xffff_ffff);

    // Issue ATA READ SECTORS (20h) for LBA 0, 1 sector.
    pio(&mut p,0xee,0x1f6,1,0xe0);
    pio(&mut p,0xee,0x1f2,1,1);
    pio(&mut p,0xee,0x1f3,1,0);
    pio(&mut p,0xee,0x1f4,1,0);
    pio(&mut p,0xee,0x1f5,1,0);
    pio(&mut p,0xee,0x1f7,1,0x20);
    assert_eq!(pio(&mut p,0xed,0x1f0,4,0),0x4433_2211);
    assert_eq!(pio(&mut p,0xed,0x1f0,4,0),0x8877_6655);
    for _ in 2..128{pio(&mut p,0xed,0x1f0,4,0);}

    // Issue ATA WRITE SECTORS (30h) for LBA 1, 1 sector via 128 dword writes.
    pio(&mut p,0xee,0x1f6,1,0xe0);
    pio(&mut p,0xee,0x1f2,1,1);
    pio(&mut p,0xee,0x1f3,1,1);
    pio(&mut p,0xee,0x1f4,1,0);
    pio(&mut p,0xee,0x1f5,1,0);
    pio(&mut p,0xee,0x1f7,1,0x30);
    for i in 0..128u32{
        let word=0x1020_3040u32.wrapping_add(i.wrapping_mul(0x0101_0101));
        pio(&mut p,0xef,0x1f0,4,word);
    }

    // Read LBA 1 back using 16-bit word PIO and confirm little-endian word order.
    pio(&mut p,0xee,0x1f6,1,0xe0);
    pio(&mut p,0xee,0x1f2,1,1);
    pio(&mut p,0xee,0x1f3,1,1);
    pio(&mut p,0xee,0x1f4,1,0);
    pio(&mut p,0xee,0x1f5,1,0);
    pio(&mut p,0xee,0x1f7,1,0x20);
    for i in 0..128u32{
        let expected=0x1020_3040u32.wrapping_add(i.wrapping_mul(0x0101_0101));
        let lo=pio(&mut p,0xed,0x1f0,2,0)&0xffff;
        let hi=pio(&mut p,0xed,0x1f0,2,0)&0xffff;
        assert_eq!(lo|(hi<<16),expected,"dword {i}");
    }
}

#[test]
fn pnp_bios_real_mode_enumerates_all_nodes_and_rejects_bad_calls(){
    // Tiny real-mode helper: executes `CALL FAR F000:C830` with caller-prepared stack args.
    let call_pnp = |p: &mut Loaded, args: &[u16], df: bool| -> (u16, Loaded) {
        let mut q = p.clone();
        let sp = 0x7000u16 - (args.len() as u16) * 2;
        q.selectors = [0, 0, 0, 0, 0, 0];
        q.image.selectors = q.selectors;
        for i in 0..6 {
            q.image.segments[i] = pil_cpu::address::SegmentCache::real_mode(0);
        }
        q.cpu.regs[4] = u32::from(sp);
        for (i, &w) in args.iter().enumerate() {
            q.ram.store(u32::from(sp) + (i as u32) * 2, MemWidth::Word, u32::from(w)).unwrap();
        }
        // Preserve sentinel values across the call.
        q.cpu.regs[3] = 0x1234_55AA;
        q.cpu.regs[1] = 0x5678_33CC;
        q.cpu.regs[2] = 0x9ABC_77EE;
        q.cpu.regs[6] = 0x0000_BEEF;
        q.cpu.regs[7] = 0x0000_CAFE;
        q.cpu.eflags = 0x0202 | if df { 0x0400 } else { 0 };
        // CALL FAR F000:C830; CLI; HLT at 0000:7C00
        let code: [u8; 7] = [0x9a, 0x30, 0xc8, 0x00, 0xf0, 0xfa, 0xf4];
        q.ram.write_bytes(0x7c00, &code).unwrap();
        q.cpu.eip = 0x7c00;
        let r = run(q, 500).unwrap();
        assert!(matches!(r.stop, Stop::Monitor(_)), "{:?} CS:EIP={:04X}:{:04X} AX={:04X} SP={:04X}", r.stop, r.loaded.selectors[1], r.loaded.cpu.eip, r.loaded.cpu.regs[0] & 0xffff, r.loaded.cpu.regs[4] & 0xffff);
        assert_eq!(r.loaded.cpu.regs[3] & 0xffff, 0x55AA);
        assert_eq!(r.loaded.cpu.regs[1] & 0xffff, 0x33CC);
        assert_eq!(r.loaded.cpu.regs[2] & 0xffff, 0x77EE);
        assert_eq!(r.loaded.cpu.regs[6] & 0xffff, 0xBEEF);
        assert_eq!(r.loaded.cpu.regs[7] & 0xffff, 0xCAFE);
        assert_eq!(r.loaded.cpu.eflags & 0x0400 != 0, df, "DF must be preserved");
        ((r.loaded.cpu.regs[0] & 0xffff) as u16, r.loaded)
    };

    let mut disk = vec![0u8; 1440 * 1024];
    disk[510..512].copy_from_slice(&[0x55, 0xaa]);
    let mut p = boot::boot(&disk, 0).unwrap();

    // Function 0x00: GetNumberOfSystemDeviceNodes (with DF=1 to confirm CLD doesn't leak).
    let (ax, mut p) = call_pnp(&mut p, &[0x0000, 0x8000, 0x0000, 0x8002, 0x0000, 0xf000], true);
    assert_eq!(ax, 0);
    let num_nodes = p.ram.load(0x8000, MemWidth::Byte).unwrap() as u8;
    let max_size = p.ram.load(0x8002, MemWidth::Word).unwrap() as u16;
    assert_eq!(num_nodes, 11);
    assert!(max_size >= 24 && max_size <= 128);

    // Function 0x01: Enumerate all 11 device nodes via returned handle chain.
    let mut handle = 0u8;
    let mut seen_eisa = Vec::new();
    for expected in 0..11u8 {
        p.ram.store(0x8000, MemWidth::Byte, u32::from(handle)).unwrap();
        p.ram.write_bytes(0x8100, &vec![0xaa; max_size as usize]).unwrap();
        let (ax, q) = call_pnp(&mut p, &[0x0001, 0x8000, 0x0000, 0x8100, 0x0000, 0x0001, 0xf000], false);
        p = q;
        assert_eq!(ax, 0);
        let size = p.ram.load(0x8100, MemWidth::Word).unwrap() as usize;
        assert!(size >= 18 && size <= max_size as usize);
        let node_handle = p.ram.load(0x8102, MemWidth::Byte).unwrap() as u8;
        assert_eq!(node_handle, expected);
        let eisa = p.ram.load(0x8103, MemWidth::Dword).unwrap();
        seen_eisa.push(eisa);
        // Verify all 3 resource/compat EndTags ([0x79, 0x00]) exist at the tail.
        let bytes: Vec<u8> = (0..size as u32)
            .map(|i| p.ram.load(0x8100 + i, MemWidth::Byte).unwrap() as u8)
            .collect();
        assert_eq!(&bytes[size - 6..], &[0x79, 0x00, 0x79, 0x00, 0x79, 0x00]);
        handle = p.ram.load(0x8000, MemWidth::Byte).unwrap() as u8;
    }
    assert_eq!(handle, 0xff);
    assert_eq!(seen_eisa[0], 0x030a_d041, "first node must be PNP0A03 (PCI bus)");

    // Invalid handle (0x0B -> 0x0083).
    p.ram.store(0x8000, MemWidth::Byte, 11).unwrap();
    let (ax, mut p) = call_pnp(&mut p, &[0x0001, 0x8000, 0x0000, 0x8100, 0x0000, 0x0001, 0xf000], false);
    assert_eq!(ax, 0x0083);

    // Invalid control (0 -> 0x0085).
    p.ram.store(0x8000, MemWidth::Byte, 0).unwrap();
    let (ax, mut p) = call_pnp(&mut p, &[0x0001, 0x8000, 0x0000, 0x8100, 0x0000, 0x0000, 0xf000], false);
    assert_eq!(ax, 0x0085);

    // Unsupported functions return FUNCTION_NOT_SUPPORTED (0x0082).
    for func in [0x0002u16, 0x0040, 0x0041] {
        let (ax, q) = call_pnp(&mut p, &[func, 0x8000, 0x0000, 0xf000], false);
        p = q;
        assert_eq!(ax, 0x0082, "func {func:#x}");
    }
}

#[test]
fn pnp_bios_protected_mode_16bit_enumerates_with_custom_selectors(){
    let mut disk = vec![0u8; 1440 * 1024];
    disk[510..512].copy_from_slice(&[0x55, 0xaa]);
    let mut p = boot::boot(&disk, 0).unwrap();

    // Build a 16-bit protected-mode GDT at 0x00008000:
    //   0x00: null
    //   0x08: 16-bit code, base 0x000F0000, limit 0xFFFF (PnP BIOS entry)
    //   0x10: 16-bit data (RO), base 0x000F0000, limit 0xFFFF (BiosSelector)
    //   0x18: 16-bit data (RW), base 0x00000000, limit 0xFFFF (stack & buffers)
    //   0x20: 16-bit code, base 0x00000000, limit 0xFFFF (caller)
    let gdt: [u64; 5] = [
        0,
        0x0000_9a0f_0000_ffff,
        0x0000_900f_0000_ffff,
        0x0000_9200_0000_ffff,
        0x0000_9a00_0000_ffff,
    ];
    for (i, desc) in gdt.iter().enumerate() {
        p.ram.write_bytes(0x8000 + (i as u32) * 8, &desc.to_le_bytes()).unwrap();
    }
    p.image.tables[0] = ((gdt.len() * 8 - 1) as u16, 0x8000);
    p.image.msw = 1;
    p.image.real_mode = false;
    let load_seg = |p: &mut Loaded, reg: pil_cpu::address::SegmentRegister, sel: u16, base: u32, access: pil_cpu::address::SegmentAccess| {
        p.selectors[reg.index()] = sel;
        p.image.selectors[reg.index()] = sel;
        p.image.segments[reg.index()] = pil_cpu::address::SegmentCache {
            base,
            limit: 0xffff,
            access,
        };
    };
    let code16 = pil_cpu::address::SegmentAccess::Code { readable: true, conforming: false, big: false, dpl: 0 };
    let data16 = pil_cpu::address::SegmentAccess::Data { writable: true, expand_down: false, big: false, dpl: 0 };
    load_seg(&mut p, pil_cpu::address::SegmentRegister::Cs, 0x20, 0, code16);
    load_seg(&mut p, pil_cpu::address::SegmentRegister::Ds, 0x18, 0, data16);
    load_seg(&mut p, pil_cpu::address::SegmentRegister::Es, 0x18, 0, data16);
    load_seg(&mut p, pil_cpu::address::SegmentRegister::Ss, 0x18, 0, data16);

    // Push cdecl args for Function 0x0000, call 0x08:0xC830, save AX in DX, then
    // call Function 0x0001 for node 0 with BiosSelector=0x10 and buffer at 0x18:0x8200.
    let sp = 0x7000u16;
    p.cpu.regs[4] = u32::from(sp);
    p.ram.store(0x8100, MemWidth::Byte, 0).unwrap();
    let code: [u8; 42] = [
        // Function 0x0000(NumNodes=0x18:0x8104, NodeSize=0x18:0x8106, BiosSel=0x10)
        0x6a, 0x10, 0x6a, 0x18, 0x68, 0x06, 0x81, 0x6a, 0x18, 0x68, 0x04, 0x81, 0x6a, 0x00,
        0x9a, 0x30, 0xc8, 0x08, 0x00,
        0x89, 0xc2, // mov dx, ax
        // Function 0x0001(Node=0x18:0x8100, Buf=0x18:0x8200, Control=1, BiosSel=0x10)
        0x6a, 0x10, 0x6a, 0x01, 0x6a, 0x18, 0x68, 0x00, 0x82, 0x6a, 0x18, 0x68, 0x00, 0x81, 0x6a, 0x01,
        0x9a, 0x30, 0xc8, 0x08, 0x00,
    ];
    let mut full = code.to_vec();
    full.push(0xfa); // CLI
    full.push(0xf4); // HLT
    p.ram.write_bytes(0x7c00, &full).unwrap();
    p.cpu.eip = 0x7c00;
    let r = run(p, 500).unwrap();
    assert!(matches!(r.stop, Stop::Monitor(_)), "{:?} CS:EIP={:04X}:{:04X} AX={:04X} DX={:04X}", r.stop, r.loaded.selectors[1], r.loaded.cpu.eip, r.loaded.cpu.regs[0] & 0xffff, r.loaded.cpu.regs[2] & 0xffff);
    assert_eq!(r.loaded.cpu.regs[2] & 0xffff, 0, "PM16 Function 0x00 failed");
    assert_eq!(r.loaded.cpu.regs[0] & 0xffff, 0, "PM16 Function 0x01 failed");
    assert_eq!(r.loaded.ram.load(0x8104, MemWidth::Byte).unwrap(), 11);
    assert_eq!(r.loaded.ram.load(0x8100, MemWidth::Byte).unwrap(), 1);
    assert_eq!(r.loaded.ram.load(0x8203, MemWidth::Dword).unwrap(), 0x030a_d041);
}

#[test]
fn cross_page_x87_and_mmx_fetch_delivers_page_fault_not_ud(){
    let setup_paged_pm32 = |bytes_at_end: &[u8], i686_mmx: bool| -> Loaded {
        let mut disk = vec![0u8; 1440 * 1024];
        disk[510..512].copy_from_slice(&[0x55, 0xaa]);
        let mut p = boot::boot(&disk, 0).unwrap();
        if i686_mmx {
            p.image.cpu_model = pil_cpu::address::CpuModel::I686;
            p.fpu = crate::fpu::Fpu::present();
        }
        // Flat 32-bit protected-mode GDT at 0x8000: 0x08 code, 0x10 data.
        let gdt: [u64; 3] = [0, 0x00cf_9a00_0000_ffff, 0x00cf_9200_0000_ffff];
        for (i, desc) in gdt.iter().enumerate() {
            p.ram.write_bytes(0x8000 + (i as u32) * 8, &desc.to_le_bytes()).unwrap();
        }
        p.image.tables[0] = ((gdt.len() * 8 - 1) as u16, 0x8000);
        // 32-bit IDT at 0x9000 with interrupt gates for #UD (6) -> 0x12000 and #PF (14) -> 0x12100.
        let gate = |off: u32| -> u64 {
            let lo = (off & 0xffff) | (0x0008 << 16);
            let hi = (off & 0xffff_0000) | 0x8e00;
            u64::from(lo) | (u64::from(hi) << 32)
        };
        p.image.tables[1] = (0x7ff, 0x9000);
        p.ram.write_bytes(0x9000 + 6 * 8, &gate(0x12000).to_le_bytes()).unwrap();
        p.ram.write_bytes(0x9000 + 14 * 8, &gate(0x12100).to_le_bytes()).unwrap();
        // Handler #UD sets BX=0x0006 and halts; handler #PF sets BX=0x000e and halts.
        p.ram.write_bytes(0x12000, &[0xbb, 0x06, 0x00, 0x00, 0x00, 0xfa, 0xf4]).unwrap();
        p.ram.write_bytes(0x12100, &[0xbb, 0x0e, 0x00, 0x00, 0x00, 0xfa, 0xf4]).unwrap();
        // Identity-map the low 4 MiB except leave linear 0x11000 not present.
        p.ram.store(0x1000, MemWidth::Dword, 0x2007).unwrap();
        for i in 0..1024u32 {
            p.ram.store(0x2000 + 4 * i, MemWidth::Dword, (i << 12) | 7).unwrap();
        }
        p.ram.store(0x2000 + 4 * 0x11, MemWidth::Dword, 0).unwrap();
        p.image.msw = 0x11; // PE | ET (x87 available, EM=0, TS=0)
        p.image.real_mode = false;
        p.image.paging = true;
        p.image.controls[1] = 0x1000;
        let code32 = pil_cpu::address::SegmentAccess::Code { readable: true, conforming: false, big: true, dpl: 0 };
        let data32 = pil_cpu::address::SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl: 0 };
        for (reg, sel, access) in [
            (pil_cpu::address::SegmentRegister::Cs, 0x08u16, code32),
            (pil_cpu::address::SegmentRegister::Ds, 0x10, data32),
            (pil_cpu::address::SegmentRegister::Es, 0x10, data32),
            (pil_cpu::address::SegmentRegister::Ss, 0x10, data32),
        ] {
            p.selectors[reg.index()] = sel;
            p.image.selectors[reg.index()] = sel;
            p.image.segments[reg.index()] = pil_cpu::address::SegmentCache { base: 0, limit: u32::MAX, access };
        }
        p.cpu.regs[4] = 0x10f00;
        let start = 0x11000u32 - bytes_at_end.len() as u32;
        p.ram.write_bytes(start, bytes_at_end).unwrap();
        p.cpu.eip = start;
        p
    };

    // Case 1: x87 FSTP m64fp [disp32] (DD 1D ...) crossing into unmapped 0x11000.
    let r_x87 = run(setup_paged_pm32(&[0xdd, 0x1d], false), 16).unwrap();
    assert_eq!(r_x87.loaded.cpu.regs[3], 0x0e, "expected #PF handler, got {:?} stop={:?}", r_x87.exceptions, r_x87.stop);
    assert_eq!(r_x87.loaded.image.controls[0], 0x11000);

    // Case 2: MMX MOVQ mm, r/m64 (0F 6F ...) crossing into unmapped 0x11000.
    let r_mmx = run(setup_paged_pm32(&[0x0f, 0x6f], true), 16).unwrap();
    assert_eq!(r_mmx.loaded.cpu.regs[3], 0x0e, "expected #PF handler, got {:?} stop={:?}", r_mmx.exceptions, r_mmx.stop);
    assert_eq!(r_mmx.loaded.image.controls[0], 0x11000);
}
