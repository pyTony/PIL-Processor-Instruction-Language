//! The PC/AT and VGA BIOS firmware on top of `pil_pc::Machine<F>`.
//!
//! Everything here works on any `Machine<F>` without naming Dine's DOS or
//! host front ends: a booted operating system (`Machine<Bios>` or Dine's
//! booted session) and Dine's DOS (`Machine<Dos>`) share the same BIOS
//! interrupt services, vector entries, fonts and parameter tables.
use pil_cpu::address::{MemoryContext,SegmentCache,SegmentRegister};
use pil_cpu::memory::{MemWidth,Ram};
use pil_pc::Machine;

mod acpi;
mod apm;
pub mod block_move;
pub mod boot;
pub mod color_text;
pub mod console;
pub mod disk;
pub mod int09;
pub mod int09_rom;
pub mod int10_rom;
pub mod int14;
pub mod planar;
pub mod rom_font;
pub mod services;
pub mod vbe;
mod pci;
mod pnp;
pub mod vectors;
pub mod video_parameters;

pub use rom_font::rom;
pub use services::{bios_ticks,bios_timer,deliver_pending_timer,dispatch,halt_tick,timer_interrupt,timer_interrupt_at};

/// Plain BIOS firmware for a machine with no host DOS layer (`Machine<Bios>`).
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub struct Bios;

/// Whether keyboard scan codes go through IRQ1 to a guest INT 09h handler.
pub fn keyboard_irq_owned<F>(p:&Machine<F>)->Result<bool,String>{
    Ok(!p.rom_mode&&(!p.image.real_mode||vectors::reachable(p,p.speaker.pic.keyboard_vector())?))
}

/// VGA sequencer, graphics controller and attribute ports under BIOS rules.
pub fn vga_controller_io<F>(p:&mut Machine<F>,port:u16,input:bool,value:u16,word:bool)->Result<u16,String>{
    planar::io(p,port,input,value,word)?.ok_or_else(||format!("port {port:04x}h is not a VGA controller port"))
}

impl pil_pc::Firmware for Bios{
    fn keyboard_irq_owned(p:&Machine<Self>)->Result<bool,String>{keyboard_irq_owned(p)}
    fn deliver_irq(p:&mut Machine<Self>,vector:u8)->Result<(),String>{vectors::deliver_irq(p,vector)}
    fn vga_controller_io(p:&mut Machine<Self>,port:u16,input:bool,value:u16,word:bool)->Result<u16,String>{
        vga_controller_io(p,port,input,value,word)
    }
}

#[cfg(test)]
mod tests{
    use super::*;

    #[test]
    fn standalone_bios_boots_sector_and_answers_bios_interrupts(){
        let mut disk_bytes=vec![0u8;1440*1024];
        disk_bytes[..4].copy_from_slice(&[0xb4,0x0e,0xb0,b'B']);
        disk_bytes[510..512].copy_from_slice(&[0x55,0xaa]);
        let mut m=boot::boot_bios(&disk_bytes,0).unwrap();
        assert!(m.booted);
        assert_eq!(m.cpu.eip,0x7c00);
        assert_eq!(m.cpu.regs[2]&0xff,0);
        // INT 10h AH=0Eh writes 'B' to B800:0000 without any DOS layer.
        m.cpu.regs[0]=0x0e42;
        assert_eq!(dispatch(&mut m,0x10).unwrap(),Some(None));
        assert_eq!(m.ram.load(color_text::VIDEO,MemWidth::Byte).unwrap(),u32::from(b'B'));
        // INT 12h and BDA 0040:0013 report 640 KiB conventional memory; INT 15h AH=88h reports 15 MiB extended.
        assert_eq!(m.ram.load(0x0413,MemWidth::Word).unwrap(),640);
        assert_eq!(dispatch(&mut m,0x12).unwrap(),Some(None));
        assert_eq!(m.cpu.regs[0]&0xffff,640);
        m.cpu.regs[0]=0x8800;
        assert_eq!(dispatch(&mut m,0x15).unwrap(),Some(None));
        assert_eq!(m.cpu.regs[0]&0xffff,15*1024);
        // INT 15h AH=C1h (EBDA), AH=C3h (PS/2 watchdog), AX=E980h (SpeedStep)
        // and AX=EC00h (long-mode hint) report not supported (CF=1, AH=86h).
        for ah in [0xc100u32,0xc300,0xe980,0xec00]{
            m.cpu.regs[0]=ah;m.cpu.eflags&=!1;
            assert_eq!(dispatch(&mut m,0x15).unwrap(),Some(None));
            assert_eq!((m.cpu.regs[0]>>8)&0xff,0x86);
            assert_ne!(m.cpu.eflags&1,0);
        }
        // Undocumented/optional F9h probes are not implemented by this BIOS.
        // Preserve the caller's AL and unrelated registers.
        for ax in [0xf900u32,0xf97f]{
            m.cpu.regs=[0x1234_0000|ax,0x7654_3210,0x99aa_bbcc,0x1020_3040,
                0xaabb_ccdd,0x77,0x88,0x99];
            m.cpu.eflags=0x202;m.cpu.undefined_flags=1;
            let mut expected=m.cpu.clone();
            expected.regs[0]=(expected.regs[0]&!0xff00)|0x8600;
            expected.eflags|=1;expected.undefined_flags&=!1;
            assert_eq!(dispatch(&mut m,0x15).unwrap(),Some(None));
            assert_eq!(m.cpu,expected);
        }
        for ax in [0xe981,0xec01]{
            m.cpu.regs[0]=ax;
            assert_eq!(dispatch(&mut m,0x15).unwrap(),None);
        }
        // INT 10h AH=02h/01h program the CRTC cursor location and shape, which a
        // booted display draws (a boot loader editing its command line).
        m.cpu.regs[0]=0x0200;m.cpu.regs[3]=0;m.cpu.regs[2]=0x0305;
        assert_eq!(dispatch(&mut m,0x10).unwrap(),Some(None));
        assert_eq!(m.vga.cursor(),3*80+5);
        m.cpu.regs[0]=0x0100;m.cpu.regs[1]=0x2000;
        assert_eq!(dispatch(&mut m,0x10).unwrap(),Some(None));
        assert_eq!(m.vga.cursor_registers(),(0x20,0x00));
        m.cpu.regs[0]=0x0100;m.cpu.regs[1]=0x0607;
        assert_eq!(dispatch(&mut m,0x10).unwrap(),Some(None));
        assert_eq!(m.vga.cursor_registers(),(0x06,0x07));
        // INT 1Ah AH=01h sets the 32-bit BDA tick counter and clears midnight rollover.
        m.ram.store(0x0470,MemWidth::Byte,1).unwrap();
        m.cpu.regs[0]=0x0100;m.cpu.regs[1]=0x0012;m.cpu.regs[2]=0x3456;
        assert_eq!(dispatch(&mut m,0x1a).unwrap(),Some(None));
        assert_eq!(m.ram.load(0x046c,MemWidth::Dword).unwrap(),0x0012_3456);
        assert_eq!(m.ram.load(0x0470,MemWidth::Byte).unwrap(),0);
        m.cpu.regs[0]=0x0000;
        assert_eq!(dispatch(&mut m,0x1a).unwrap(),Some(None));
        assert_eq!((m.cpu.regs[0]&0xff,m.cpu.regs[1]&0xffff,m.cpu.regs[2]&0xffff),(0,0x0012,0x3456));
        // INT 10h AX=1104h loads the ROM 8x16 character set into plane 2 block BL.
        m.cpu.regs[0]=0x1104;m.cpu.regs[3]=0x0000;
        assert_eq!(dispatch(&mut m,0x10).unwrap(),Some(None));
        let expected=rom_font::font().unwrap();
        let plane=m.vga.font.as_ref().expect("font plane populated");
        assert_eq!(&plane.plane(2)[usize::from(b'A')*32..usize::from(b'A')*32+16],&expected[usize::from(b'A')*16..usize::from(b'A')*16+16]);
        assert_eq!(&plane.plane(2)[usize::from(b'A')*32+16..usize::from(b'A')*32+32],&[0;16]);
    }

    #[test]
    fn hercules_video_adapter_probe_reports_non_hercules_on_vga(){
        let disk_bytes=vec![0u8;1440*1024];
        let mut m=boot::boot_bios(&disk_bytes,0).unwrap();
        for edx in [0x0000_ffff,0x1234_5678,0x1234_0100]{
            m.cpu.regs=[0x1234_ef00,0x7654_3210,edx,0x1020_3040,
                0xaabb_ccdd,0x5566_7788,0x1122_3344,0xfedc_ba98];
            m.cpu.eflags=0x0202;
            let mut expected=m.cpu.clone();
            expected.regs[2]=(edx&!0xff)|0xff;
            let ram=m.ram.clone();
            let image=m.image.clone();
            assert_eq!(dispatch(&mut m,0x10).unwrap(),Some(None));
            assert_eq!(m.cpu,expected);
            assert_eq!(m.ram,ram);
            assert_eq!(m.image,image);
        }
    }

    #[test]
    fn rom_has_a_copyright_year_string_that_dos_rom_scanners_find(){
        let disk_bytes=vec![0u8;1440*1024];
        let m=boot::boot_bios(&disk_bytes,0).unwrap();
        // Scanners look through F000:0000..FFFA for "198x," or "199x,"; one that
        // does not find it skips a POP DS and leaves DS=F000.
        let rom:Vec<u8>=(0..0xfffbu32).map(|i|m.ram.load(0xf0000+i,MemWidth::Byte).unwrap() as u8).collect();
        let at=rom.windows(5).position(|w|w[0]==b'1'&&w[1]==b'9'&&(w[2]==b'8'||w[2]==b'9')&&w[3].is_ascii_digit()&&w[4]==b',');
        let at=at.expect("copyright year string in F000:0000..FFFA");
        // It must not sit on the fixed disk parameter tables (E401h, E411h).
        assert!(!(0xe401..0xe421).contains(&at),"banner at {at:#x} overlaps the disk tables");
    }

    #[test]
    fn bios_keyboard_intercept_preserves_registers_and_sets_carry(){
        let disk_bytes=vec![0u8;1440*1024];
        let mut m=boot::boot_bios(&disk_bytes,0).unwrap();
        for al in [0x00u32,0x1c,0x1e,0x39,0x80,0x9e,0xe0,0xff]{
            for carry in [0u32,1]{
                m.cpu.regs=[0x1234_4f00|al,0x7654_3210,0x99aa_bbcc,0x1020_3040,
                    0xaabb_ccdd,0x5566_7788,0x1122_3344,0xfedc_ba98];
                m.cpu.eflags=0x0ad6|carry;
                m.cpu.undefined_flags=0xdead_ffff;
                let mut expected=m.cpu.clone();
                expected.eflags|=1;
                expected.undefined_flags&=!1;
                let ram=m.ram.clone();
                let image=m.image.clone();
                let rtc=m.rtc.clone();
                assert_eq!(dispatch(&mut m,0x15).unwrap(),Some(None));
                assert_eq!(m.cpu,expected);
                assert_eq!(m.ram,ram);
                assert_eq!(m.image,image);
                assert_eq!(m.rtc,rtc);
            }
        }
    }

    #[test]
    fn bios_reset_vector_reinitializes_machine_and_preserves_fpu_and_clock(){
        let mut disk_bytes=vec![0u8;1440*1024];
        disk_bytes[..2].copy_from_slice(&[0xeb,0xfe]);
        disk_bytes[510..512].copy_from_slice(&[0x55,0xaa]);
        let mut m=boot::boot_bios(&disk_bytes,0).unwrap();
        let top:Vec<u8>=(0..5u32).map(|i|m.ram.load(0xffff0+i,MemWidth::Byte).unwrap() as u8).collect();
        assert_eq!(top,[0xea,0x5b,0xe0,0x00,0xf0]);
        assert_eq!(m.ram.load(rom_font::RESET_ENTRY,MemWidth::Byte).unwrap(),0xf4);

        m.fpu=pil_cpu::fpu::Fpu::present();
        m.fpu.set_error_irq(true);
        m.clock_offset=Some(1234);
        m.ram.set_a20_enabled(true);
        m.ram.store(0x21*4,MemWidth::Dword,0x1234_5678).unwrap();
        m.ram.store(0x10000,MemWidth::Word,0xabcd).unwrap();
        m.image.real_mode=false;
        m.selectors[1]=8;

        boot::reset(&mut m).unwrap();
        assert_eq!(m.cpu.eip,0x7c00);
        assert_eq!(m.selectors[1],0);
        assert!(m.image.real_mode);
        assert_eq!(m.image.msw,0x12);
        assert!(m.fpu.available());
        assert_eq!(m.clock_offset,Some(1234));
        assert!(!m.ram.a20_enabled());
        assert_eq!(m.ram.load(0x21*4,MemWidth::Dword).unwrap(),0);
        assert_eq!(m.ram.load(0x10000,MemWidth::Word).unwrap(),0);
        assert_eq!(m.ram.load(0x13*4,MemWidth::Dword).unwrap(),vectors::entry(0x13));
    }

    #[test]
    fn bios_post_initializes_vectors_68h_to_6fh_to_iret_and_keeps_user_vectors_null(){
        let mut disk_bytes=vec![0u8;1440*1024];
        disk_bytes[510..512].copy_from_slice(&[0x55,0xaa]);
        let mut m=boot::boot_bios(&disk_bytes,0).unwrap();
        let check=|m:&Machine<Bios>|{
            for n in 0x60..=0x67u8{
                assert_eq!(m.ram.load(u32::from(n)*4,MemWidth::Dword).unwrap(),0,"vector {n:02x}h");
            }
            for n in 0x68..=0x6fu8{
                let vec_ptr=m.ram.load(u32::from(n)*4,MemWidth::Dword).unwrap();
                assert_eq!(vec_ptr,vectors::entry(n)+2,"vector {n:02x}h");
                let linear=((vec_ptr>>16)<<4)+(vec_ptr&0xffff);
                assert_eq!(m.ram.load(linear,MemWidth::Byte).unwrap(),0xcf);
            }
        };
        check(&m);
        boot::reset(&mut m).unwrap();
        check(&m);
    }
}
