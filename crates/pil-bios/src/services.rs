//! BIOS interrupt services (INT 08h, 10h, 11h, 12h, 13h, 14h, 15h, 16h, 18h,
//! 19h, 1Ah, 1Ch) answered from `Machine<F>` state alone.
use super::*;
use pil_pc::{sampled_ticks,timer_edge,TICKS_PER_DAY};

/// Answer a BIOS interrupt vector on `p`. Returns `Ok(Some(exit))` when
/// `vector` is a BIOS service handled here, `Ok(None)` when `vector` belongs
/// to an upper layer (such as DOS), or `Err` on an unmodelled subfunction or fault.
pub fn dispatch<F>(p:&mut Machine<F>,vector:u8)->Result<Option<Option<u8>>,String>{
    let ah=(p.cpu.regs[0]>>8)as u8;
    let handled:Option<u8>=match(vector,ah){
        // No parallel printer ports are installed. Standard printer calls
        // report not selected/not ready and an I/O error (AH bit 3);
        // printing also reports timeout (bit 0). Never discard a byte as
        // if it were successfully printed. AL and other registers survive.
        (0x17,0x00..=0x02)=>{
            let status=if ah==0{0x09}else{0x08};
            p.cpu.regs[0]=(p.cpu.regs[0]&0xffff00ff)|(status<<8);
            None
        },
        (0x14,ah) if p.com1.is_some()=>{int14::bios(p,ah)?;None},
        (0x10,ah @ (0x08|0x09|0x0a))=>{console::video(p,ah)?;None},
        // Everex/Trident, Video7 and Chips & Technologies / Realtek probes:
        // retain AL=00 / BX=0000 rather than claiming vendor extensions.
        (0x10,0x70) if p.cpu.regs[0]&0xffff==0x7000&&p.cpu.regs[3]&0xffff==0=>None,
        (0x10,0x6f) if p.cpu.regs[0]&0xffff==0x6f00=>None,
        (0x10,0x5f) if p.cpu.regs[0]&0xffff==0x5f00&&p.cpu.regs[3]&0xffff==0=>None,
        // Hercules graphics detection (RBIL INT 10h/AH=EFh). The VGA
        // machine is not a Hercules adapter: DL=FFh. DH's Hercules memory
        // mode is inapplicable; preserve it and all unrelated state.
        (0x10,0xef)=>{p.cpu.regs[2]|=0xff;None},
        (0x10,ah @ (0x00|0x05|0x06|0x07|0x0b|0x0c|0x0d|0x0e|0x0f))=>{console::display(p,ah)?;None},
        // AH=01h/02h go through the console commit so the CRTC cursor start/end
        // (0Ah/0Bh) and location (0Eh/0Fh) registers follow, as the VGA BIOS
        // programs them; a booted machine's display draws the cursor from them.
        (0x10,0x01)=>{console::store(p,&[(0x460,MemWidth::Word,p.cpu.regs[1]&0xffff)])?;None},
        (0x10,0x02)=>{
            let page=(p.cpu.regs[3]>>8)&255;
            if page>=8{return Err("BIOS cursor page must be 0..7".into());}
            let pos=p.cpu.regs[2]&0xffff;
            console::store(p,&[(0x450+page*2,MemWidth::Word,pos)])?;
            None
        },
        (0x10,0x03)=>{
            let page=(p.cpu.regs[3]>>8)&255;
            let shape=p.ram.load(0x460,MemWidth::Word).map_err(|e|format!("BIOS cursor shape read: {e:?}"))?;
            let position=if page<8{p.ram.load(0x450+page*2,MemWidth::Word).map_err(|e|format!("BIOS cursor position read: {e:?}"))?}else{0};
            p.cpu.regs[1]=(p.cpu.regs[1]&0xffff0000)|shape;
            p.cpu.regs[2]=(p.cpu.regs[2]&0xffff0000)|position;
            None
        },
        (0x10,0x10)=>{planar::palette(p)?;None},
        (0x10,0x11)=>{planar::font(p)?;None},
        (0x10,0x12)=>{planar::alternate(p);None},
        (0x10,0x1a)=>{planar::combination(p)?;None},
        (0x10,0x4f)=>{vbe::service(p)?;None},
        (0x10,0x1b)=>{planar::functionality_state(p)?;None},
        (0x10,0x1c|0xfe|0xff)=>None,
        (0x11|0x12,_)=>{
            // On a booted PC, POST and the guest own the BIOS data area.
            // Report its current values, including changes to conventional
            // memory size and the installed equipment, not fixed defaults.
            let value=if p.booted{
                let at=if vector==0x11{0x410}else{0x413};
                p.ram.load(at,MemWidth::Word).map_err(|e|format!("BIOS system information read: {e:?}"))?
            }else if vector==0x11{u32::from(p.fpu.equipment(0x0025))}
            else{0x0280};
            p.cpu.regs[0]=(p.cpu.regs[0]&0xffff0000)|value;
            None
        },
        (0x16,ah)=>{console::keyboard(p,ah)?;None},
        (0x1c,_)=>None,
        (0x19,_) if p.booted=>disk::bootstrap(p)?,
        (0x18,_) if p.booted=>return Err("INT 18h: no bootable disk and no ROM BASIC".into()),
        (0x13,_) if !p.disks.is_empty()=>disk::int13(p)?,
        (0x13,0x08)=>{
            p.cpu.regs[0]=(p.cpu.regs[0]&!0xff00)|0x0100;
            p.cpu.eflags|=1;p.cpu.undefined_flags&=!1;
            None
        },
        // Seek, alternate reset, ready test, recalibrate and diagnostics need no
        // data transfer: the AT disk BIOS reports success (AH=00h, CF=0).
        (0x13,0x0c|0x0d|0x10|0x11|0x14)=>{
            p.cpu.regs[0]&=!0xff00;
            p.cpu.eflags&=!1;p.cpu.undefined_flags&=!1;
            None
        },
        (0x13,ah) if !matches!(ah,0x00..=0x05|0x08..=0x0d|0x10|0x11|0x14..=0x18)=>{
            let status=if p.cpu.regs[2]&0x80==0{0x441}else{0x474};
            p.ram.store(status,MemWidth::Byte,1).map_err(|e|format!("BIOS disk status write: {e:?}"))?;
            p.cpu.regs[0]=(p.cpu.regs[0]&!0xff00)|0x0100;
            p.cpu.eflags|=1;p.cpu.undefined_flags&=!1;None
        },
        (0x15,0xd8) if p.cpu.regs[0]as u8==0=>{
            p.cpu.regs[0]=(p.cpu.regs[0]&!0xff00)|0x8600;
            p.cpu.eflags|=1;p.cpu.undefined_flags&=!1;None
        },
        (0x15,0x84)=>{
            p.cpu.regs[0]=(p.cpu.regs[0]&0xffff00ff)|0x8600;
            p.cpu.eflags|=1;p.cpu.undefined_flags&=!1;None
        },
        // Device busy / interrupt complete hooks. No task dispatcher is
        // installed, so the caller performs its own wait (CF clear).
        (0x15,0x90|0x91)=>{p.cpu.eflags&=!1;p.cpu.undefined_flags&=!1;None},
        // Keyboard intercept hook (IBM PC/AT BIOS): with no intercept
        // installed, preserve AL (and all other registers) and return with
        // CF set so the caller continues processing the scan code.
        (0x15,0x4f)=>{p.cpu.eflags|=1;p.cpu.undefined_flags&=!1;None},
        // Optional external-event wait (Convertible/PS/2): this AT BIOS
        // does not advertise it through AH=C0h. Report unsupported without
        // accessing the caller's ES:DI byte or DX port and without waiting.
        (0x15,0x41)=>{
            p.cpu.regs[0]=(p.cpu.regs[0]&!0xff00)|0x8600;
            p.cpu.eflags|=1;p.cpu.undefined_flags&=!1;None
        },
        (0x15,0x24) if (p.cpu.regs[0]as u8)<=3=>{
            let op=p.cpu.regs[0]as u8;
            if op<=1{p.speaker.bios_a20(&mut p.ram,op==1);}
            if op==2{p.cpu.regs[0]=(p.cpu.regs[0]&!255)|u32::from(p.ram.a20_enabled());}
            if op==3{p.cpu.regs[3]=(p.cpu.regs[3]&0xffff0000)|3;}
            p.cpu.regs[0]&=!0xff00;p.cpu.eflags&=!1;p.cpu.undefined_flags&=!1;None
        },
        // Optional firmware interfaces, including SpeedStep (E980h) and
        // the long-mode hint (EC00h), are absent. Leave other calls alone.
        (0x15,_) if matches!(p.cpu.regs[0]&0xffff,0xbf00..=0xbf02|0xbfdc|0xbfde|0xe980|0xec00)=>{
            p.cpu.regs[0]=(p.cpu.regs[0]&0xffff00ff)|0x8600;
            p.cpu.eflags|=1;p.cpu.undefined_flags&=!1;None
        },
        // Windows 95 hardware detection probes HP palmtop/OmniBook firmware
        // via AX=4DD4h. On this ordinary PC/AT, no HP firmware is installed.
        // Return a conventional unsupported BIOS service result instead of
        // stopping the entire guest. In particular do not fake the "HP" BX
        // signature; preserve AL, all unrelated registers, and other flags.
        (0x15,0x4d) if p.cpu.regs[0]as u8==0xd4=>{
            p.cpu.regs[0]=(p.cpu.regs[0]&!0xff00)|0x8600;
            p.cpu.eflags|=1;p.cpu.undefined_flags&=!1;None
        },
        // AX=C400h requests PS/2 Programmable Option Select, absent on this AT.
        (0x15,0xc4) if p.cpu.regs[0] as u8==0=>{
            p.cpu.regs[0]=(p.cpu.regs[0]&!0xff00)|0x8600;
            p.cpu.eflags|=1;p.cpu.undefined_flags&=!1;None
        },
        // AH=F9h is not part of this AT BIOS's advertised interface.
        // Firmware-specific probes must receive a conventional unsupported
        // result, not a fatal DOS service stop. Preserve AL, all unrelated
        // registers and flags (apart from the defined carry bit).
        (0x15,0xf9)=>{
            p.cpu.regs[0]=(p.cpu.regs[0]&!0xff00)|0x8600;
            p.cpu.eflags|=1;p.cpu.undefined_flags&=!1;None
        },
        // APM 1.2 real-mode interface on booted PC machines.
        (0x15,0x53) if p.booted=>apm::service(p),
        // APM on non-booted DOS sessions (53h), system configuration (C0h),
        // EBDA segment (C1h), PS/2 mouse (C2h), and PS/2 watchdog timer (C3h): not present.
        (0x15,0x53|0xc0|0xc1|0xc2|0xc3)=>{
            p.cpu.regs[0]=(p.cpu.regs[0]&0xffff00ff)|0x8600;
            p.cpu.eflags|=1;p.cpu.undefined_flags&=!1;None
        },
        (0x15,0x87)=>{block_move::block_move(p)?;None},
        (0x15,0xe8) if p.cpu.regs[0]as u8==0x01=>{block_move::memory_size(p);None},
        (0x15,0xe8) if p.cpu.regs[0]as u8==0x20=>{block_move::memory_map(p)?;None},
        (0x15,0xe8)=>{
            p.cpu.regs[0]=(p.cpu.regs[0]&0xffff00ff)|0x8600;
            p.cpu.eflags|=1;p.cpu.undefined_flags&=!1;None
        },
        (0x15,0x88)=>{
            let kb=p.ram.bytes().len().saturating_sub(0x100000)/1024;
            p.cpu.regs[0]=(p.cpu.regs[0]&0xffff0000)|kb.min(0xffff)as u32;
            p.cpu.eflags&=!1;p.cpu.undefined_flags&=!1;None
        },
        (0x1a,0x00)=>{
            let (ticks,rollover)=bios_ticks(p)?;
            p.cpu.regs[0]=(p.cpu.regs[0]&!255)|rollover;
            p.cpu.regs[1]=(p.cpu.regs[1]&0xffff0000)|((ticks>>16)&0xffff);
            p.cpu.regs[2]=(p.cpu.regs[2]&0xffff0000)|(ticks&0xffff);
            p.cpu.eflags&=!1;p.cpu.undefined_flags&=!1;None
        },
        (0x1a,0x01)=>{
            // Set system tick counter from CX:DX (IBM PC/AT BIOS): store
            // 0040:006C and clear the midnight flag at 0040:0070.
            let desired=((p.cpu.regs[1]&0xffff)<<16)|(p.cpu.regs[2]&0xffff);
            p.ram.check_write(0x046c,MemWidth::Dword).map_err(|e|format!("BIOS timer BDA write: {e:?}"))?;
            p.ram.check_write(0x0470,MemWidth::Byte).map_err(|e|format!("BIOS timer rollover write: {e:?}"))?;
            if p.clock_offset.is_some(){
                let raw=p.speaker.pit_interrupts(p.clock_offset)%u64::from(TICKS_PER_DAY);
                p.timer_tick_adjust=i64::from(desired)-raw as i64;
                p.speaker.irq_edges=Some(desired);
            }
            p.ram.store(0x046c,MemWidth::Dword,desired).map_err(|e|format!("BIOS timer BDA write: {e:?}"))?;
            p.ram.store(0x0470,MemWidth::Byte,0).map_err(|e|format!("BIOS timer rollover write: {e:?}"))?;
            p.timer_ticks=desired;
            p.cpu.eflags&=!1;p.cpu.undefined_flags&=!1;None
        },
        (0x1a,ah @ (0x03|0x05))=>{
            let (cx,dx)=(p.cpu.regs[1]as u16,p.cpu.regs[2]as u16);
            let [ch,cl,dh,dl]=[(cx>>8)as u8,cx as u8,(dx>>8)as u8,dx as u8];
            if ah==3{
                if dl!=0{return Err(format!("INT 1Ah AH=03h daylight-saving flag DL={dl:02X}h is not modelled"));}
                p.rtc.set_bios_time(p.clock_offset,ch,cl,dh)?;
            }else{p.rtc.set_bios_date(p.clock_offset,ch,cl,dh,dl)?;}
            p.cpu.eflags&=!1;p.cpu.undefined_flags&=!1;None
        },
        // ROM compression interface installation check (MRCI). With no
        // ROM server, leave the input signature and ES:DI untouched.
        (0x1a,0xb0) if p.cpu.regs[0]as u16==0xb001
            &&p.cpu.regs[1]as u16==0x4d52&&p.cpu.regs[2]as u16==0x4349=>None,
        (0x1a,0xb1)=>{
            super::pci::service(p);
            None
        },
        (0x1a,ah @ (0x02|0x04))=>{
            let [century,year,month,day,hour,minute,second]=p.rtc.bios(p.clock_offset);
            let (cx,dx)=if ah==2{(u32::from(hour)<<8|u32::from(minute),u32::from(second)<<8)}
                else{(u32::from(century)<<8|u32::from(year),u32::from(month)<<8|u32::from(day))};
            p.cpu.regs[1]=(p.cpu.regs[1]&0xffff0000)|cx;
            p.cpu.regs[2]=(p.cpu.regs[2]&0xffff0000)|dx;
            p.cpu.eflags&=!1;p.cpu.undefined_flags&=!1;None
        },
        // Set Real-Time Clock alarm (IBM PC/AT BIOS): store BCD CH:CL:DH in
        // CMOS 05h/03h/01h, set Status Register B bit 5 (AIE), and unmask
        // IRQ8 and cascade IR2. Returns CF=1 without changing state if the
        // alarm is already enabled or the RTC is stopped.
        (0x1a,0x06)=>{
            let (cx,dx)=(p.cpu.regs[1]as u16,p.cpu.regs[2]as u16);
            let [ch,cl,dh]=[(cx>>8)as u8,cx as u8,(dx>>8)as u8];
            if p.rtc.set_bios_alarm(p.clock_offset,ch,cl,dh,&mut p.speaker.pic){
                p.cpu.regs[0]&=!0xff00;
                p.cpu.eflags&=!1;
            }else{
                p.cpu.eflags|=1;
            }
            p.cpu.undefined_flags&=!1;None
        },
        // Reset Real-Time Clock alarm (IBM PC/AT BIOS): clear Status Register B
        // bit 5 (AIE), release IRQ8 if idle, and report success (AH=00h, CF=0)
        // while preserving AL and other registers.
        (0x1a,0x07)=>{
            p.rtc.reset_bios_alarm(&mut p.speaker.pic);
            p.cpu.regs[0]&=!0xff00;
            p.cpu.eflags&=!1;p.cpu.undefined_flags&=!1;None
        },
        _=>return Ok(None),
    };
    Ok(Some(handled))
}

/// Reflected INT 11h/12h are read-only system-information queries.
pub fn vm86_information_entry<F>(p:&mut Machine<F>,vector:u8)->Result<bool,String>{
    if !matches!(vector,0x11|0x12){return Ok(false);}
    let Some(frame)=vectors::vm86_callback_frame(p,vector)? else{return Ok(false);};
    match dispatch(p,vector)?{
        Some(None)=>{},
        _=>return Err(format!("unimplemented V86 BIOS information service {vector:02x}h")),
    }
    // Neither function defines arithmetic flags.
    vectors::finish_vm86_callback(p,frame,0)?;
    Ok(true)
}

/// Distinguish an architectural page fault in a restartable BIOS operation
/// from an unsupported service or a host-side model error.
#[derive(Debug)]
pub enum Vm86CallbackError{
    Service(String),
    PageFault(pil_cpu::memory::AccessFault),
}
impl From<String> for Vm86CallbackError{
    fn from(message:String)->Self{Self::Service(message)}
}

/// A V86 monitor may chain to the original INT 10h ROM service. Use the
/// existing video BIOS dispatch with guest memory mappings, then return
/// through the CPU's ordinary IRET. No Dine DOS services are eligible.
pub fn vm86_video_entry<F>(p:&mut Machine<F>)->Result<bool,Vm86CallbackError>{
    let entry=if p.image.segments[1].base.wrapping_add(p.cpu.eip)==vectors::VGA_CALLBACK{
        vectors::VGA_CALLBACK
    }else{0xf0000+u32::from(vectors::VIDEO_CALLBACK_OFFSET)};
    let Some(frame)=vectors::vm86_callback_frame_at(p,0x10,entry)? else{return Ok(false);};
    let ah=(p.cpu.regs[0]>>8)as u8;
    // Reflect guest page faults before changing mode or text-page state so the
    // monitor can map VRAM and retry atomically.
    console::preflight_vm86_video(p).map_err(|fault|if fault.page.is_some(){
        Vm86CallbackError::PageFault(fault)
    }else{Vm86CallbackError::Service(format!("BIOS console write: {fault:?}"))})?;
    match dispatch(p,0x10)?{
        Some(None)=>{},
        _=>return Err(format!("unimplemented V86 BIOS video service AH={ah:02x}h").into()),
    }
    // Same status-flag convention as the real-mode BIOS callback return.
    vectors::finish_vm86_callback(p,frame,0x08d5)?;
    Ok(true)
}

/// Keyboard BIOS chains from a virtual-8086 monitor.
/// Status calls publish ZF in the saved interrupt frame and leave the
/// keyboard queue intact. Blocking reads run a guest STI/HLT poll loop in ROM
/// until a key arrives, then enter this callback with the queue non-empty.
pub fn vm86_keyboard_entry<F>(p:&mut Machine<F>)->Result<bool,String>{
    let Some(frame)=vectors::vm86_callback_frame_at(p,0x16,0xf0000+u32::from(vectors::KEYBOARD_BIOS_CALLBACK_OFFSET))? else{return Ok(false);};
    let ah=(p.cpu.regs[0]>>8)as u8;
    if matches!(ah,0|0x10)&&console::waiting(p,0x16)?{
        return Err("V86 BIOS keyboard blocking read requires guest IRQ/wait integration".into());
    }
    console::keyboard(p,ah)?;
    vectors::finish_vm86_callback(p,frame,if matches!(ah,1|0x11){0x40}else{0})?;
    Ok(true)
}

/// A virtual-8086 monitor can chain BDA system tick counter (AH=00h..=01h),
/// RTC calendar/time/alarm (AH=02h..=07h), MRCI ROM compression installation
/// check (AX=B001h, CX=4D52h, DX=4349h) and PCI BIOS 2.10 (AH=B1h) calls to
/// the BIOS. AH=00h reads the guest BDA tick counter at 0040:006Ch and clears
/// midnight rollover at 0040:0070h without overwriting the guest counter. RTC
/// operations access the session-local RTC, and PCI BIOS calls share PCI bus 0
/// with mechanism #1. MRCI leaves all caller flags and registers untouched;
/// the other calls propagate CF (bit 0) into the VM86 interrupt frame.
/// Leave other INT 1Ah functions to their existing paths until their VM86
/// semantics are implemented.
pub fn vm86_rtc_entry<F>(p:&mut Machine<F>)->Result<bool,String>{
    let ah=(p.cpu.regs[0]>>8)&255;
    let mrci=p.cpu.regs[0]as u16==0xb001
        &&p.cpu.regs[1]as u16==0x4d52&&p.cpu.regs[2]as u16==0x4349;
    if !mrci&&!matches!(ah,0x00..=0x07|0xb1){return Ok(false);}
    let Some(frame)=vectors::vm86_callback_frame(p,0x1a)? else{return Ok(false);};
    if ah==0x00{
        let ticks=p.ram.load(0x046c,MemWidth::Dword).map_err(|e|format!("BIOS timer BDA read: {e:?}"))?;
        let rollover=p.ram.load(0x0470,MemWidth::Byte).map_err(|e|format!("BIOS timer rollover read: {e:?}"))?;
        p.ram.check_write(0x0470,MemWidth::Byte).map_err(|e|format!("BIOS timer rollover write: {e:?}"))?;
        p.ram.store(0x0470,MemWidth::Byte,0).map_err(|e|format!("BIOS timer rollover write: {e:?}"))?;
        p.cpu.regs[0]=(p.cpu.regs[0]&!0xff)|u32::from(rollover!=0);
        p.cpu.regs[1]=(p.cpu.regs[1]&0xffff0000)|((ticks>>16)&0xffff);
        p.cpu.regs[2]=(p.cpu.regs[2]&0xffff0000)|(ticks&0xffff);
        p.cpu.eflags&=!1;p.cpu.undefined_flags&=!1;
    }else{
        match dispatch(p,0x1a)?{
            Some(None)=>{},
            _=>return Err("unimplemented V86 BIOS INT 1Ah service".into()),
        }
    }
    vectors::finish_vm86_callback(p,frame,if mrci{0}else{1})?;
    Ok(true)
}

/// Optional INT 15h external-event wait (41h), keyboard intercept (4Fh),
/// joystick (84h), extended memory queries (AH=88h, AX=E801h, AX=E820h),
/// device busy/complete (90h/91h), system configuration (C0h), EBDA segment
/// (C1h), PS/2 pointing-device BIOS (C2h), PS/2 watchdog timer (C3h),
/// absent firmware probes (AX=4DD4h, C400h, D800h, BF00h..=BF02h, BFDCh,
/// BFDEh, E980h, EC00h) and OEM (F9h) services when chained from a
/// virtual-8086 monitor.
/// A V86 caller must receive the same result as in real mode, not execute the
/// ROM marker. C2h is the BIOS interface, independent of whether the guest can
/// drive an attached PS/2 device directly via the 8042.
/// Other system-service callbacks (such as block move 87h and A20 24h) require
/// their own semantics and tests. APM 1.2 (AH=53h) is served by
/// `vm86_apm_entry`.
pub fn vm86_system_probe_entry<F>(p:&mut Machine<F>)->Result<bool,String>{
    // Limit optional firmware, PS/2 POS and EISA probes to exact subfunctions.
    let ax=p.cpu.regs[0] as u16;
    if !matches!(ax,0x4dd4|0xc400|0xd800|0xbf00..=0xbf02|0xbfdc|0xbfde|0xe980|0xec00)
        && !matches!(ax>>8,0x41|0x4f|0x84|0x88|0x90|0x91|0xc0|0xc1|0xc2|0xc3|0xe8|0xf9)
    {
        return Ok(false);
    }
    let Some(frame)=vectors::vm86_callback_frame(p,0x15)? else{return Ok(false);};
    match dispatch(p,0x15)?{
        Some(None)=>{},
        _=>return Err("unimplemented V86 BIOS system probe".into()),
    }
    vectors::finish_vm86_callback(p,frame,1)?;
    Ok(true)
}

/// Optional INT 15h APM 1.2 real-mode interface (AH=53h) when chained from a
/// virtual-8086 monitor. Propagates CF (bit 0) into the VM86 interrupt frame
/// and returns `Ok(Some(Some(0)))` when the caller requests system power-off
/// (`AX=5307h`, `BX=0001h` or `FFFFh`, `CX=0003h`).
pub fn vm86_apm_entry<F>(p:&mut Machine<F>)->Result<Option<Option<u8>>,String>{
    if (p.cpu.regs[0]>>8)&0xff!=0x53{return Ok(None);}
    let Some(frame)=vectors::vm86_callback_frame(p,0x15)? else{return Ok(None);};
    let exit=match dispatch(p,0x15)?{
        Some(exit)=>exit,
        None=>return Err("unimplemented V86 BIOS INT 15h APM service".into()),
    };
    vectors::finish_vm86_callback(p,frame,1)?;
    Ok(Some(exit))
}

/// The timer interrupt's effect while time runs on the host clock.
pub fn timer_interrupt<F>(p:&mut Machine<F>)->Result<(),String>{
    if p.clock_offset.is_none(){return Ok(());}
    let now=sampled_ticks(p);
    timer_interrupt_at(p,now)
}

/// Commit a sampled PIT IRQ edge total through the PIC and INT 08h.
pub fn timer_interrupt_at<F>(p:&mut Machine<F>,now:u32)->Result<(),String>{
    timer_edge(p,now);
    timer_pending(p,now)?;
    Ok(())
}

/// Deliver a PIT IRQ0 already latched in the PIC without re-sampling the host
/// clock. Requires an active host clock or a latched `irq_edges` sample so
/// deterministic port-I/O tests that raise IRR before executing `CLI` keep
/// their un-delivered IRR bit.
pub fn deliver_pending_timer<F>(p:&mut Machine<F>)->Result<bool,String>{
    if p.clock_offset.is_none()&&p.speaker.irq_edges.is_none(){return Ok(false);}
    let now=p.speaker.irq_edges.unwrap_or(p.timer_ticks);
    timer_pending(p,now)
}

fn timer_pending<F>(p:&mut Machine<F>,now:u32)->Result<bool,String>{
    if p.cpu.eflags&0x200==0||p.image.sti_shadow!=0||p.image.ss_shadow!=0{return Ok(false);}
    if !p.speaker.pic.timer_ready(){return Ok(false);}
    let vector=p.speaker.pic.timer_vector();
    if !p.image.real_mode{
        vectors::deliver_irq(p,vector)?;
        p.speaker.pic.acknowledge_timer();
        return Ok(true);
    }
    if !vectors::answered(p,vector)?{
        vectors::deliver_irq(p,vector)?;
        p.speaker.pic.acknowledge_timer();
        return Ok(true);
    }
    if vector!=0x08{return Err(format!("IRQ0 through INT {vector:02X}h (PIC base moved), which has no program handler, is not modelled"));}
    let hook=!vectors::answered(p,0x1c)?;
    p.ram.check_write(0x046c,MemWidth::Dword).map_err(|e|format!("BIOS timer BDA write: {e:?}"))?;
    p.ram.check_write(0x0470,MemWidth::Byte).map_err(|e|format!("BIOS timer rollover write: {e:?}"))?;
    if hook{vectors::deliver_timer(p)?;}
    p.speaker.pic.acknowledge_timer();
    if !hook{p.speaker.pic.finish_timer();}
    p.ram.store(0x046c,MemWidth::Dword,now).map_err(|e|format!("BIOS timer BDA write: {e:?}"))?;
    if now<p.timer_ticks{p.ram.store(0x0470,MemWidth::Byte,1).map_err(|e|format!("BIOS timer rollover write: {e:?}"))?;}
    p.timer_ticks=now;
    Ok(true)
}

/// HLT with IF=1 under the host clock while a program owns INT 08h.
pub fn halt_tick<F>(p:&mut Machine<F>)->Result<(),String>{
    p.speaker.pic.raise_timer();
    timer_pending(p,p.timer_ticks)?;
    Ok(())
}

/// The BIOS INT 08h handler, reached by INT 08h at its entry.
pub fn bios_timer<F>(p:&mut Machine<F>)->Result<(),String>{
    let ticks=p.ram.load(0x046c,MemWidth::Dword).map_err(|e|format!("BIOS timer BDA read: {e:?}"))?;
    p.ram.check_write(0x046c,MemWidth::Dword).map_err(|e|format!("BIOS timer BDA write: {e:?}"))?;
    p.ram.check_write(0x0470,MemWidth::Byte).map_err(|e|format!("BIOS timer rollover write: {e:?}"))?;
    let next=ticks.wrapping_add(1);let wrapped=next>=TICKS_PER_DAY;let next=if wrapped{0}else{next};
    p.ram.store(0x046c,MemWidth::Dword,next).map_err(|e|format!("BIOS timer BDA write: {e:?}"))?;
    if wrapped{p.ram.store(0x0470,MemWidth::Byte,1).map_err(|e|format!("BIOS timer rollover write: {e:?}"))?;}
    p.timer_ticks=next;
    vectors::enter_timer_wrapper(p);
    Ok(())
}

/// One INT 1Ah AH=00h read: returns `(ticks, rollover)`.
pub fn bios_ticks<F>(p:&mut Machine<F>)->Result<(u32,u32),String>{
    let(ticks,next_ticks,rollover)=match p.clock_offset{
        Some(_)=>{
            if vectors::answered(p,0x1c)?&&vectors::answered(p,p.speaker.pic.timer_vector())?{timer_interrupt(p)?;}
            let now=p.timer_ticks;
            let flagged=p.ram.load(0x0470,MemWidth::Byte).map_err(|e|format!("BIOS timer rollover read: {e:?}"))?!=0;
            (now,now,u32::from(flagged))
        },
        None=>{
            let ticks=p.timer_ticks;let next=ticks+1;
            if next>=TICKS_PER_DAY{(ticks,0,1)}else{(ticks,next,0)}
        },
    };
    p.ram.check_write(0x046c,MemWidth::Dword).map_err(|e|format!("BIOS timer BDA write: {e:?}"))?;
    p.ram.check_write(0x0470,MemWidth::Byte).map_err(|e|format!("BIOS timer rollover write: {e:?}"))?;
    p.ram.store(0x046c,MemWidth::Dword,ticks).map_err(|e|format!("BIOS timer BDA write: {e:?}"))?;
    p.ram.store(0x0470,MemWidth::Byte,0).map_err(|e|format!("BIOS timer rollover write: {e:?}"))?;
    p.timer_ticks=next_ticks;
    Ok((ticks,rollover))
}
