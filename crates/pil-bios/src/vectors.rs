//! The interrupt vector table as programs see it. Except for the VGA option ROM, each vector Dine answers
//! starts at a three-byte entry in the BIOS area (F000:F000 + 3*n): a private
//! HLT, the vector number, then IRET. The runner catches CS:IP at an entry by
//! its address before decoding, as DOSBox catches its BIOS callback opcodes,
//! and answers INT n there. IRQ0 instead jumps to executable BIOS code for
//! virtual-8086 monitors that chain to the ROM; INT 1Ch is a real no-op IRET.
//! No entry begins with an INT n: a program that
//! traces an interrupt by following its vector (as anti-virus tunnellers do)
//! would otherwise find INT n at the target and follow it forever.
//! While a vector still holds its entry (or 0, as vectors Dine has
//! no entry for start), INT n is answered by Dine on the spot, as before. When
//! a program has put its own handler there (AH25h or a direct write), INT n
//! is a real-mode interrupt: FLAGS, CS and the return IP are pushed, IF and TF
//! are cleared, and the handler runs. A handler that chains to the address it
//! saved reaches the entry, where Dine answers the call; leaving the entry
//! then returns to the handler's caller with the caller's IF, TF, DF and IOPL
//! and the status flags (CF, PF, AF, ZF, SF, OF) the service left, as DOS and
//! BIOS handlers return them (RETF 2 or a patched IRET frame).
use super::*;
/// Linear address of vector 0's entry; vector n's is 3*n bytes on.
pub const ENTRIES:u32=0xff000;
const SEGMENT:u16=0xf000;
const FIRST:u16=0xf000;
/// The vectors that start at an entry: the divide error (the DOS kernel's
/// default handler, see services::divide_error), the timer and its user hook, the
/// keyboard IRQ, the BIOS video, equipment, memory, disk, serial, system, keyboard, printer and
/// clock services, Ctrl-Break, and the DOS calls (20h, 21h, idle 28h, fast
/// console 29h, network 2Ah, multiplex 2Fh). Data pointers (1Dh-1Eh, 41h,
/// 43h, 46h), the DOS-kept 22h-24h and the free and user vectors stay as
/// they were. INT 1Fh points to the upper graphics font.
pub const ANSWERED:[u8;20]=[0x00,0x08,0x09,0x10,0x11,0x12,0x13,0x14,0x15,0x16,0x17,0x1a,0x1b,0x1c,0x20,0x21,0x28,0x29,0x2a,0x2f];
/// The INT stubs end before the small synthetic IRQ0 BIOS wrapper.
const ENTRY_END:u32=ENTRIES+3*256;
pub const TIMER_OFFSET:u16=0xf300;
// IRQ0 enters here with the interrupted FLAGS/CS/IP on the stack. Save the
// registers BIOS itself uses across INT 1Ch, then return from the hardware IRQ.
const TIMER_CODE:&[u8]=&[0x66,0x50,0x1e,0xcd,0x1c,0x1f,0xb0,0x20,0xe6,0x20,0x66,0x58,0xcf];
// The BIOS keyboard handler's Ctrl+Break, when a program owns INT 1Bh: call
// it, then EOI and return from IRQ1 through the frame already on the stack.
const BREAK_OFFSET:u16=TIMER_OFFSET+TIMER_CODE.len() as u16;
const BREAK_CODE:&[u8]=&[0x50,0xcd,0x1b,0xb0,0x20,0xe6,0x20,0x58,0xcf];
// A private one-byte continuation reached only by a callback's RETF.
pub const MOUSE_RETURN:u32=ENTRY_END+(TIMER_CODE.len()+BREAK_CODE.len()) as u32;
pub const MOUSE_RETURN_SEGMENT:u16=SEGMENT;
pub const MOUSE_RETURN_OFFSET:u16=FIRST+(3*256+TIMER_CODE.len()+BREAK_CODE.len()) as u16;
// Real-mode VBE 2.0 WinFuncPtr (4F05h) stub: PUSHF; MOV AX, 4F05h; CALL FAR F000:(FIRST+3*10h); RETF.
pub const VBE_WINFUNC_OFFSET:u16=MOUSE_RETURN_OFFSET+1;
const VBE_INT10_OFFSET:u16=FIRST+3*0x10;
const VBE_WINFUNC_CODE:&[u8]=&[
    0x9c,
    0xb8,0x05,0x4f,
    0x9a,(VBE_INT10_OFFSET&0xff)as u8,(VBE_INT10_OFFSET>>8)as u8,(SEGMENT&0xff)as u8,(SEGMENT>>8)as u8,
    0xcb,
];
pub const VBE_WINFUNC_PTR:u32=((SEGMENT as u32)<<16)|(VBE_WINFUNC_OFFSET as u32);
// The BIOS fixed-disk IRQ14 handler (INT 76h): set the disk-interrupt flag,
// bit 7 of 0040:008E, then EOI to the slave and the master PIC.
pub const DISK_IRQ_OFFSET:u16=VBE_WINFUNC_OFFSET+VBE_WINFUNC_CODE.len() as u16;
const DISK_IRQ_CODE:&[u8]=&[0x50,0x1e,0x31,0xc0,0x8e,0xd8,0x80,0x0e,0x8e,0x04,0x80,0xb0,0x20,0xe6,0xa0,0xe6,0x20,0x1f,0x58,0xcf];
// The BIOS RTC IRQ8 handler (INT 70h): read Status C to clear pending flags,
// mask against Status B enables, send EOI to both PICs, and invoke INT 4Ah
// when AF & AIE are set and a handler is installed.
pub const RTC_IRQ_OFFSET:u16=DISK_IRQ_OFFSET+DISK_IRQ_CODE.len() as u16;
const RTC_IRQ_CODE:&[u8]=&[
    0x50,0x53,                   // PUSH AX; PUSH BX
    0xb0,0x0c,0xe6,0x70,0xe4,0x71,0x88,0xc4, // MOV AL,0Ch; OUT 70h,AL; IN AL,71h; MOV AH,AL
    0xb0,0x0b,0xe6,0x70,0xe4,0x71,0x20,0xc4, // MOV AL,0Bh; OUT 70h,AL; IN AL,71h; AND AH,AL
    0xb0,0x20,0xe6,0xa0,0xe6,0x20,           // MOV AL,20h; OUT A0h,AL; OUT 20h,AL
    0xf6,0xc4,0x20,0x74,0x12,                // TEST AH,20h; JZ done (+18 -> 2Fh)
    0x1e,0x31,0xdb,0x8e,0xdb,                // PUSH DS; XOR BX,BX; MOV DS,BX
    0x8b,0x1e,0x28,0x01,0x0b,0x1e,0x2a,0x01, // MOV BX,[0128h]; OR BX,[012Ah]
    0x1f,0x74,0x02,                          // POP DS; JZ done (+2 -> 2Fh)
    0xcd,0x4a,                               // INT 4Ah
    0x5b,0x58,0xcf,                          // done: POP BX; POP AX; IRET
];
// Default BIOS hardware-IRQ EOI handlers for master IRQs 2-7 (0Ah-0Fh) and
// slave IRQs 9-15 (71h-77h), so reflected/unhooked IRQs acknowledge the PIC
// instead of jumping to 0000:0000.
pub const IRQ_MASTER_OFFSET:u16=RTC_IRQ_OFFSET+RTC_IRQ_CODE.len() as u16;
const IRQ_MASTER_CODE:&[u8]=&[0x50,0xb0,0x20,0xe6,0x20,0x58,0xcf];
pub const IRQ_SLAVE_OFFSET:u16=IRQ_MASTER_OFFSET+IRQ_MASTER_CODE.len() as u16;
const IRQ_SLAVE_CODE:&[u8]=&[0x50,0xb0,0x20,0xe6,0xa0,0xe6,0x20,0x58,0xcf];
// The host handles IRQ0 at its entry in real mode, but a V86 monitor may
// chain to the saved BIOS vector with an ordinary interrupt frame. The ROM
// must then execute real instructions, not a HLT followed by a vector byte.
// Update the guest's BDA and use the same INT 1Ch/EOI/IRET wrapper as the
// host-assisted path. No privilege checks are bypassed in virtual-8086 mode.
pub const TIMER_GUEST_OFFSET:u16=IRQ_SLAVE_OFFSET+IRQ_SLAVE_CODE.len() as u16;
const TIMER_GUEST_PREFIX:&[u8]=&[
    0x66,0x50,                 // PUSH EAX
    0x1e,                      // PUSH DS
    0x31,0xc0,0x8e,0xd8,       // XOR AX,AX; MOV DS,AX
    0x66,0xa1,0x6c,0x04,       // MOV EAX,[046Ch]
    0x66,0x40,                 // INC EAX
    0x66,0x3d,0xb0,0x00,0x18,0x00, // CMP EAX,1800B0h
    0x72,0x08,                 // JB store
    0x66,0x31,0xc0,            // XOR EAX,EAX
    0xc6,0x06,0x70,0x04,0x01,  // MOV BYTE [0470h],1
    0x66,0xa3,0x6c,0x04,       // store: MOV [046Ch],EAX
    0x1f,0x66,0x58,            // POP DS; POP EAX
];
pub const KEYBOARD_GUEST_OFFSET:u16=TIMER_GUEST_OFFSET+TIMER_GUEST_PREFIX.len() as u16+3;
// When a V86 monitor reflects INT 10h or INT 16h to the saved ROM vector,
// unhandled INT 10h functions and non-blocking / post-wait INT 16h calls
// arrive at these private [F4, vector, CF] callbacks inside the same F000 page.
pub const VIDEO_CALLBACK_OFFSET:u16=KEYBOARD_GUEST_OFFSET+int09_rom::LEN as u16;
const VIDEO_CALLBACK_CODE:&[u8]=&[0xf4,0x10,0xcf];
pub const INT16_GUEST_OFFSET:u16=VIDEO_CALLBACK_OFFSET+VIDEO_CALLBACK_CODE.len() as u16;
// Wait in guest code when AH=00h/10h finds an empty BDA keyboard ring:
//   PUSHF; CMP AH,0; JE wait; CMP AH,10h; JE wait; POPF; JMP +24
// wait: POPF; PUSH DS; PUSH BX; MOV BX,0040h; MOV DS,BX
// poll: STI; MOV BX,[001Ah]; CMP BX,[001Ch]; JNE +3; HLT; JMP poll
// ready: POP BX; POP DS -> falls into KEYBOARD_BIOS_CALLBACK_OFFSET.
const INT16_GUEST_CODE:&[u8]=&[
    0x9c,
    0x80,0xfc,0x00, 0x74,0x08,
    0x80,0xfc,0x10, 0x74,0x03,
    0x9d, 0xeb,0x18,
    0x9d, 0x1e, 0x53, 0xbb,0x40,0x00, 0x8e,0xdb,
    0xfb, 0x8b,0x1e,0x1a,0x00, 0x3b,0x1e,0x1c,0x00, 0x75,0x03, 0xf4, 0xeb,0xf2,
    0x5b, 0x1f,
];
pub const KEYBOARD_BIOS_CALLBACK_OFFSET:u16=INT16_GUEST_OFFSET+INT16_GUEST_CODE.len() as u16;
const KEYBOARD_BIOS_CALLBACK_CODE:&[u8]=&[0xf4,0x16,0xcf];
// INT 13h CHS setup. OUTs and the status IN must be guest instructions
// so a V86 I/O bitmap can trap them. The callback owns the actual data
// transfer, so there is no second disk command or extra IRQ14.
pub const DISK_SELECT_OFFSET:u16=KEYBOARD_BIOS_CALLBACK_OFFSET+KEYBOARD_BIOS_CALLBACK_CODE.len() as u16;
const DISK_SELECT_CODE:&[u8]=&[
    0x50,0x52,              // PUSH AX, DX
    0x88,0xd4,0xc0,0xe4,4, // MOV AH,DL / SHL AH,4
    0x08,0xf4,0x80,0xcc,0xa0, // OR AH,DH / OR AH,A0h
    0xba,0xf2,0x01,0xee,    // MOV DX,1F2h / OUT DX,AL (count)
    0x42,0x88,0xc8,0x24,0x3f,0xee, // sector
    0x42,0x88,0xe8,0xee,    // cylinder low
    0x42,0x88,0xc8,0xc0,0xe8,6,0xee, // cylinder high
    0x42,0x88,0xe0,0xee,    // drive/head
    0x42,0xec,              // INC DX / IN AL,DX
    0x5a,0x58,              // POP DX, AX
];
pub const DISK_CALLBACK_OFFSET:u16=DISK_SELECT_OFFSET+DISK_SELECT_CODE.len() as u16;
const DISK_CALLBACK_CODE:&[u8]=&[0xf4,0x13,0xcf];
pub const DISK_LBA_OFFSET:u16=DISK_CALLBACK_OFFSET+DISK_CALLBACK_CODE.len() as u16;
pub(crate) const DISK_LBA_CODE:&[u8]=&[
    0xee,0x66,0x58,         // OUT DX,AL (count), POP EAX (packed task file)
    0x42,0xee,              // LBA bits 0..7
    0x42,0x88,0xe0,0xee,    // bits 8..15
    0x66,0xc1,0xe8,16,      // SHR EAX,16
    0x42,0xee,              // bits 16..23
    0x42,0x88,0xe0,0xee,    // drive and bits 24..27
    0x42,0xec,              // read status without issuing a command
    0x66,0x58,0x5a,         // restore EAX, DX
    0xeb,0xe3,              // back to the shared disk callback
];
pub const END:u32=0xf0000+DISK_LBA_OFFSET as u32+DISK_LBA_CODE.len() as u32;
const _: () = assert!(END-29==0xf0000+DISK_CALLBACK_OFFSET as u32);
// Must stay strictly below the 8x8 ROM font at F000:FA6Eh (0xFFA6Eh).
const _: () = assert!(END <= 0xffa6e);
/// Points a zero or default-EOI IRQ14 vector at the BIOS handler, so a program
/// that starts the AT controller with interrupts enabled but has no INT 76h of
/// its own is not stopped; the handler acknowledges the interrupt.
pub fn hook_disk_irq<F>(p:&mut Machine<F>)->Result<(),String>{
    let n=u32::from(p.speaker.pic.slave_vector(6));
    let current=p.ram.load(n*4,MemWidth::Dword).map_err(|e|format!("INT {n:02x}h vector read: {e:?}"))?;
    let default_slave=u32::from(SEGMENT)<<16|u32::from(IRQ_SLAVE_OFFSET);
    if current!=0&&current!=default_slave{return Ok(());}
    p.ram.store(n*4,MemWidth::Dword,u32::from(SEGMENT)<<16|u32::from(DISK_IRQ_OFFSET)).map_err(|e|format!("INT {n:02x}h vector: {e:?}"))
}
/// The far pointer of vector n's entry.
pub fn entry(n:u8)->u32{
    if n==0x10{return VGA_VECTOR;}
    u32::from(SEGMENT)<<16|(u32::from(FIRST)+3*u32::from(n))
}

// Keep the entire dispatch path in the VGA aperture for monitors that
// map option ROMs but omit the system BIOS. Retain the F000 copy for chains.
pub const VGA_VECTOR:u32=0xc000_6000;
pub const VGA_ENTRY:u32=0xc0000+(VGA_VECTOR&0xffff);
pub const VGA_CALLBACK:u32=VGA_ENTRY+3;
fn install_video_rom(ram:&mut Ram)->Result<(),String>{
    // 32 KiB ROM. POST has already installed the vector, so init just RETFs.
    ram.write_bytes(0xc0000,&[0x55,0xaa,64,0xcb]).map_err(|e|format!("{e:?}"))?;
    // JMP short over the real-mode return slot and VM86 callback.
    let mut code=vec![0xeb,4,0xcf];
    code.extend_from_slice(VIDEO_CALLBACK_CODE);
    code.extend(int10_rom::build(VGA_VECTOR as u16+6,VGA_CALLBACK as u16));
    ram.write_bytes(VGA_ENTRY,&code).map_err(|e|format!("{e:?}"))?;
    // Include the fonts, VBE data and video parameter tables installed earlier.
    let sum=ram.bytes()[0xc0000..0xc7fff].iter().copied().fold(0u8,u8::wrapping_add);
    ram.write_bytes(0xc7fff,&[sum.wrapping_neg()]).map_err(|e|format!("{e:?}"))
}
/// Writes the entries (into the read-only BIOS area, before it is protected)
/// and points the answered vectors at them.
pub fn install(ram:&mut Ram)->Result<(),String>{
    let mut code=vec![0u8;3*256];
    for n in 0..=255u8{code[3*usize::from(n)..][..3].copy_from_slice(&[0xf4,n,0xcf]);}
    // Keep the original IVT pointers and real-mode dispatch addresses.
    // E9 is a 16-bit relative jump; the third byte is displacement, not IRET.
    let timer_disp=TIMER_GUEST_OFFSET.wrapping_sub(FIRST+3*8+3).to_le_bytes();
    code[3*8..3*8+3].copy_from_slice(&[0xe9,timer_disp[0],timer_disp[1]]);
    let kbd_disp=KEYBOARD_GUEST_OFFSET.wrapping_sub(FIRST+3*9+3).to_le_bytes();
    code[3*9..3*9+3].copy_from_slice(&[0xe9,kbd_disp[0],kbd_disp[1]]);
    let vid_disp=int10_rom::GUEST_OFFSET.wrapping_sub(FIRST+3*0x10+3).to_le_bytes();
    code[3*0x10..3*0x10+3].copy_from_slice(&[0xe9,vid_disp[0],vid_disp[1]]);
    let int16_disp=INT16_GUEST_OFFSET.wrapping_sub(FIRST+3*0x16+3).to_le_bytes();
    code[3*0x16..3*0x16+3].copy_from_slice(&[0xe9,int16_disp[0],int16_disp[1]]);
    // The default Ctrl-Break and user timer hooks are genuinely empty in either mode.
    code[3*0x1b..3*0x1b+3].copy_from_slice(&[0x90,0x90,0xcf]);
    code[3*0x1c..3*0x1c+3].copy_from_slice(&[0x90,0x90,0xcf]);
    code.extend_from_slice(TIMER_CODE);code.extend_from_slice(BREAK_CODE);
    code.push(0xf4); // callback continuation, never executed by the guest
    code.extend_from_slice(VBE_WINFUNC_CODE);code.extend_from_slice(DISK_IRQ_CODE);
    code.extend_from_slice(RTC_IRQ_CODE);
    code.extend_from_slice(IRQ_MASTER_CODE);code.extend_from_slice(IRQ_SLAVE_CODE);
    debug_assert_eq!(ENTRIES+code.len() as u32,0xf0000+u32::from(TIMER_GUEST_OFFSET));
    code.extend_from_slice(TIMER_GUEST_PREFIX);
    let wrapper_disp=TIMER_OFFSET.wrapping_sub(TIMER_GUEST_OFFSET+TIMER_GUEST_PREFIX.len() as u16+3).to_le_bytes();
    code.extend_from_slice(&[0xe9,wrapper_disp[0],wrapper_disp[1]]);
    debug_assert_eq!(ENTRIES+code.len() as u32,0xf0000+u32::from(KEYBOARD_GUEST_OFFSET));
    let kbd_code=int09_rom::build(KEYBOARD_GUEST_OFFSET);
    debug_assert_eq!(kbd_code.len(),int09_rom::LEN);
    code.extend_from_slice(&kbd_code);
    debug_assert_eq!(ENTRIES+code.len() as u32,0xf0000+u32::from(VIDEO_CALLBACK_OFFSET));
    code.extend_from_slice(VIDEO_CALLBACK_CODE);
    debug_assert_eq!(ENTRIES+code.len() as u32,0xf0000+u32::from(INT16_GUEST_OFFSET));
    code.extend_from_slice(INT16_GUEST_CODE);
    debug_assert_eq!(ENTRIES+code.len() as u32,0xf0000+u32::from(KEYBOARD_BIOS_CALLBACK_OFFSET));
    code.extend_from_slice(KEYBOARD_BIOS_CALLBACK_CODE);
    code.extend_from_slice(DISK_SELECT_CODE);
    code.extend_from_slice(DISK_CALLBACK_CODE);
    code.extend_from_slice(DISK_LBA_CODE);
    debug_assert_eq!(ENTRIES+code.len() as u32,END);
    ram.write_bytes(ENTRIES,&code).map_err(|e|format!("interrupt entries: {e:?}"))?;
    let vid_code=int10_rom::build(int10_rom::GUEST_OFFSET,VIDEO_CALLBACK_OFFSET);
    ram.write_bytes(0xf0000+u32::from(int10_rom::GUEST_OFFSET),&vid_code).map_err(|e|format!("INT 10h ROM handler: {e:?}"))?;
    install_video_rom(ram)?;
    for n in ANSWERED{ram.store(u32::from(n)*4,MemWidth::Dword,entry(n)).map_err(|e|format!("INT {n:02x}h vector: {e:?}"))?;}
    let master_eoi=u32::from(SEGMENT)<<16|u32::from(IRQ_MASTER_OFFSET);
    for n in 0x0a..=0x0fu8{ram.store(u32::from(n)*4,MemWidth::Dword,master_eoi).map_err(|e|format!("INT {n:02x}h vector: {e:?}"))?;}
    let rtc_irq=u32::from(SEGMENT)<<16|u32::from(RTC_IRQ_OFFSET);
    ram.store(0x70*4,MemWidth::Dword,rtc_irq).map_err(|e|format!("INT 70h vector: {e:?}"))?;
    let slave_eoi=u32::from(SEGMENT)<<16|u32::from(IRQ_SLAVE_OFFSET);
    for n in 0x71..=0x77u8{ram.store(u32::from(n)*4,MemWidth::Dword,slave_eoi).map_err(|e|format!("INT {n:02x}h vector: {e:?}"))?;}
    Ok(())
}
/// Whether vector n still leads to firmware: its entry, or 0 for a vector that
/// has none.
pub fn answered<F>(p:&Machine<F>,n:u8)->Result<bool,String>{
    if p.rom_mode{return Ok(false);}
    if p.booted{return Ok(p.ram.load(u32::from(n)*4,MemWidth::Dword).map_err(|e|format!("INT {n:02x}h vector read: {e:?}"))?==entry(n));}
    let vector=p.ram.load(u32::from(n)*4,MemWidth::Dword).map_err(|e|format!("INT {n:02x}h vector read: {e:?}"))?;
    Ok(vector==0||vector==entry(n))
}
fn linear<F>(p:&Machine<F>)->u32{p.image.segments[SegmentRegister::Cs.index()].base.wrapping_add(p.cpu.eip)}
/// Whether CS:IP is at an entry, so firmware answers whatever the vector holds.
pub fn at_entry<F>(p:&Machine<F>)->bool{entry_vector(p).is_some()}

fn is_rom_shadow(rom:&[u8],copy:&[u8])->bool{
    if rom==copy{return true;}
    // A monitor may copy F000:F000..FFFF into a per-VM shadow page and patch
    // breakpoints, font bytes, or other vectors while leaving this vector's
    // [F4, n, CF] entry intact. Require that the 256-entry stub table still
    // overwhelmingly matches the original ROM so unrelated guest pages with
    // three marker bytes are never matched.
    let matching_entries=(0..256usize)
        .filter(|&n|copy[3*n..3*n+3]==rom[3*n..3*n+3])
        .count();
    matching_entries>=200
}

/// Recognize a host-assisted firmware entry reached through a V86 monitor.
/// The caller chooses which BIOS services are supported; arbitrary HLTs and
/// software INT instructions are never intercepted here. Preserve the CPU's
/// normal IRET, including its privilege checks. Accept the actual ROM or a
/// genuine shadow copy of its page (even if the monitor patched other entries
/// or bytes in that page), not a guest replacement with just the marker bytes.
/// Preflight the 16-bit return frame before a service can change the machine.
pub(crate) fn vm86_callback_frame<F>(p:&Machine<F>,vector:u8)->Result<Option<(u32,u32)>,String>{
    vm86_callback_frame_at(p,vector,ENTRIES+3*u32::from(vector))
}

pub(crate) fn vm86_callback_frame_at<F>(p:&Machine<F>,vector:u8,entry:u32)->Result<Option<(u32,u32)>,String>{
    if !p.booted||p.rom_mode||!p.image.segment_state().v86()
        ||p.cpu.eflags&0x20000==0{return Ok(None);}
    let linear=p.image.segments[SegmentRegister::Cs.index()].base.wrapping_add(p.cpu.eip);
    if linear!=entry{return Ok(None);}
    // A monitor can execute a shadow copy of the BIOS page instead of
    // mapping the physical ROM. Require a genuine ROM shadow page (at the same
    // page offset), not merely the three-byte marker: unrelated code at this
    // address is not a firmware callback. Read permission is still checked by
    // the CPU fetch.
    let Ok(bytes)=p.image.fetch_signature(&p.ram,p.cpu.eip,3)else{return Ok(None);};
    if bytes[..3]!=[0xf4,vector,0xcf]{return Ok(None);}
    let Ok(mapped)=p.ram.translate(linear,false)else{return Ok(None);};
    let mapped=p.ram.physical_address(mapped);
    if mapped!=entry{
        const PAGE:usize=4096;
        if (mapped&(PAGE as u32-1))!=(entry&(PAGE as u32-1)){return Ok(None);}
        let original=(entry as usize)&!(PAGE-1);
        let shadow=(mapped as usize)&!(PAGE-1);
        let ram=p.ram.bytes();
        let (Some(rom),Some(copy))=(ram.get(original..original+PAGE),
            shadow.checked_add(PAGE).and_then(|end|ram.get(shadow..end)))
            else{return Ok(None);};
        // The video page has executable code, not the system stub table.
        let valid=if entry==VGA_CALLBACK{rom==copy}else{is_rom_shadow(rom,copy)};
        if !valid{return Ok(None);}
    }
    // A BIOS service returns CF in the saved FLAGS word. Preflight the
    // frame and BDA status byte before any sector transfer can take effect.
    let stack=MemoryContext{segment:SegmentRegister::Ss,cache:p.image.segments[SegmentRegister::Ss.index()]};
    let sp=p.cpu.regs[4]&0xffff;
    let err=|e|format!("V86 BIOS frame: {e:?}");
    let mut flags_at=0;
    for i in 0..3{
        let at=stack.translate((sp+2*i)&0xffff,MemWidth::Word,i==2,p.cpu.eip).map_err(err)?;
        p.ram.load(at,MemWidth::Word).map_err(|e|format!("V86 BIOS frame read: {e:?}"))?;
        if i==2{flags_at=at;}
    }
    p.ram.check_write(flags_at,MemWidth::Word).map_err(|e|format!("V86 BIOS flags write: {e:?}"))?;
    let flags=p.ram.load(flags_at,MemWidth::Word).map_err(|e|format!("V86 BIOS flags read: {e:?}"))?;
    Ok(Some((flags_at,flags)))
}

/// Publish only the service's defined result flags to the caller's frame,
/// then advance to the executable IRET at the original firmware entry.
pub(crate) fn finish_vm86_callback<F>(p:&mut Machine<F>,frame:(u32,u32),mask:u32)->Result<(),String>{
    let (at,flags)=frame;
    p.ram.store(at,MemWidth::Word,(flags&!mask)|(p.cpu.eflags&mask))
        .map_err(|e|format!("V86 BIOS flags write: {e:?}"))?;
    p.cpu.eip+=2;
    p.image.retired();
    Ok(())
}

/// The vector of the entry at CS:IP, when CS:IP is at one.
pub fn entry_vector<F>(p:&Machine<F>)->Option<u8>{
    let at=linear(p);
    if at==VGA_ENTRY{return Some(0x10);}
    ((ENTRIES..ENTRY_END).contains(&at)&&(at-ENTRIES)%3==0).then(||((at-ENTRIES)/3)as u8)
}
fn set_cs<F>(p:&mut Machine<F>,selector:u16){
    let cs=SegmentRegister::Cs.index();
    p.selectors[cs]=selector;p.image.selectors[cs]=selector;p.image.segments[cs]=SegmentCache::real_mode(selector);
}
fn stack<F>(p:&Machine<F>,offset:u32,write:bool)->Result<u32,String>{
    let context=MemoryContext{segment:SegmentRegister::Ss,cache:p.image.segments[SegmentRegister::Ss.index()]};
    context.translate(offset&0xffff,MemWidth::Word,write,p.cpu.eip).map_err(|e|format!("interrupt stack access: {e:?}"))
}
fn snapshot<F>(p:&Machine<F>)->(u16,u32,u16,bool){
    (p.selectors[1],p.cpu.eip,p.image.msw,p.image.real_mode)
}
fn record_transition<F>(p:&mut Machine<F>,kind:&'static str,vector:Option<u8>,from:(u16,u32,u16,bool)){
    p.transitions.record_event(pil_pc::history::Transition{
        seq:0,instructions:p.blocks.instructions,kind,vector,
        from_cs:from.0,from_eip:from.1,from_msw:from.2,from_real_mode:from.3,
        to_cs:p.selectors[1],to_eip:p.cpu.eip,to_msw:p.image.msw,to_real_mode:p.image.real_mode,
        ss:p.selectors[2],sp:p.cpu.regs[4],eflags:p.cpu.eflags,
    });
}
/// INT n at CS:IP (length 2) to a program's handler. All three stack words
/// and the target are checked before anything changes.
pub fn deliver<F>(p:&mut Machine<F>,n:u8)->Result<(),String>{
    let from=snapshot(p);
    deliver_at(p,n,(p.cpu.eip+2)&0xffff)?;
    record_transition(p,"int_rm",Some(n),from);
    Ok(())
}
/// A fault whose vector still holds its entry: the frame is pushed as for
/// any fault and execution continues at the entry, where firmware answers it.
pub fn deliver_fault_to_entry<F>(p:&mut Machine<F>,n:u8,fault_ip:u32)->Result<(),String>{
    let from=snapshot(p);
    let at=entry(n);deliver_to(p,(at>>16)as u16,at&0xffff,fault_ip&0xffff)?;
    record_transition(p,"exception_rm",Some(n),from);
    Ok(())
}
/// Whether vector n holds its own entry (not 0 and not a program's handler).
pub fn at_own_entry<F>(p:&Machine<F>,n:u8)->Result<bool,String>{
    if p.rom_mode{return Ok(false);}
    Ok(p.ram.load(u32::from(n)*4,MemWidth::Dword).map_err(|e|format!("INT {n:02x}h vector read: {e:?}"))?==entry(n))
}
/// Whether vector n still holds Dine's default BIOS PIC-EOI stub rather than a
/// program-installed handler.
pub fn is_default_irq<F>(p:&Machine<F>,n:u8)->Result<bool,String>{
    if p.rom_mode||p.booted{return Ok(false);}
    if matches!(n,0x0a..=0x0f){
        let current=p.ram.load(u32::from(n)*4,MemWidth::Dword).map_err(|e|format!("INT {n:02x}h vector read: {e:?}"))?;
        return Ok(current==(u32::from(SEGMENT)<<16|u32::from(IRQ_MASTER_OFFSET)));
    }
    Ok(false)
}
/// Fault/exception delivery (such as #UD, vector 06h) with the faulting EIP.
pub fn deliver_fault<F>(p:&mut Machine<F>,n:u8,fault_ip:u32)->Result<(),String>{
    // In real mode, hardware IRQs 2-7 share vectors 0Ah-0Fh with CPU faults
    // (#SS = 0Ch, #GP = 0Dh). A default BIOS PIC-EOI stub is not an exception
    // handler; returning to the faulting instruction would loop forever.
    if is_default_irq(p,n)?{
        return Err(format!("INT {n:02x}h has no real-mode exception handler"));
    }
    let (segment,offset)=target(p,n)?;
    // A fault saves the faulting IP. The boot BIOS's bare IRET cannot
    // advance it. Keep guest handlers (including relocated IVTs) intact.
    if n==6 && p.booted && !p.rom_mode && p.image.real_mode
        && (u32::from(segment)<<16|offset)==entry(n)+2
        && p.ram.load(ENTRIES+3*u32::from(n)+2,MemWidth::Byte)==Ok(0xcf)
    {
        return Err(format!("unhandled #UD at {:04X}:{:04X} on CPU {} (INT 06h points to the default BIOS IRET)",
            p.selectors[1],fault_ip,p.image.cpu_model.name()));
    }
    let from=snapshot(p);
    deliver_to(p,segment,offset,fault_ip&0xffff)?;
    record_transition(p,"exception_rm",Some(n),from);
    Ok(())
}
fn target<F>(p:&Machine<F>,n:u8)->Result<(u16,u32),String>{
    let(segment,offset)=pil_cpu::interrupt::real_vector(&p.image,&p.ram,n)?;let offset=u32::from(offset);
    let address=u32::from(segment)*16+offset;let image=&p.image;
    let fetchable=(address>=image.fetch_base+image.start&&address<image.fetch_base+image.end)
        ||image.system.iter().any(|&(start,end)|address>=start&&address<end);
    if !fetchable{return Err(format!("INT {n:02x}h handler at {segment:04x}:{offset:04x} is outside the running program"));}
    Ok((segment,offset))
}
/// Whether vector n leads to a program's handler inside runnable code.
pub fn reachable<F>(p:&Machine<F>,n:u8)->Result<bool,String>{Ok(!answered(p,n)?&&target(p,n).is_ok())}
pub fn deliver_timer<F>(p:&mut Machine<F>)->Result<(),String>{
    if !p.image.real_mode||p.cpu.eflags&0x20000!=0{return Err("timer hook outside real mode is not modelled".into());}
    target(p,0x1c)?;
    let from=snapshot(p);
    deliver_to(p,SEGMENT,u32::from(TIMER_OFFSET),p.cpu.eip&0xffff)?;
    p.halted=false;
    record_transition(p,"timer_irq",Some(0x08),from);
    Ok(())
}
/// A hardware interrupt (IRQ0 as INT 08h) between instructions: the frame
/// returns to the current IP.
pub fn deliver_irq<F>(p:&mut Machine<F>,n:u8)->Result<(),String>{
    let from=snapshot(p);
    if !p.image.real_mode{
        let event=pil_cpu::interrupt::Event{vector:n,error_code:None,return_eip:p.cpu.eip,software:false,cr2:None};
        pil_cpu::interrupt::deliver(&mut p.cpu,&mut p.image,&mut p.ram,event)?;
        p.selectors=p.image.selectors;
        p.halted=false;
        record_transition(p,"irq",Some(n),from);
        return Ok(());
    }
    deliver_at(p,n,p.cpu.eip&0xffff)?;
    p.halted=false;
    record_transition(p,"irq",Some(n),from);
    Ok(())
}
/// Continue the BIOS INT 08h handler in its wrapper (INT 1Ch, EOI, IRET),
/// which returns through the frame already on the stack.
pub fn enter_timer_wrapper<F>(p:&mut Machine<F>){
    set_cs(p,SEGMENT);p.cpu.eip=u32::from(TIMER_OFFSET);p.image.retired();
}
/// Continue the BIOS INT 09h handler's Ctrl+Break in its wrapper (INT 1Bh,
/// EOI, IRET), which returns through the frame already on the stack.
pub fn enter_break_wrapper<F>(p:&mut Machine<F>){
    set_cs(p,SEGMENT);p.cpu.eip=u32::from(BREAK_OFFSET);p.image.retired();
}
/// Return from a host-assisted BIOS INT 09h call via a real ROM IRET byte.
pub fn enter_iret_wrapper<F>(p:&mut Machine<F>){
    set_cs(p,SEGMENT);
    p.cpu.eip=u32::from(BREAK_OFFSET+BREAK_CODE.len() as u16-1);
    p.image.retired();
}
/// Whether CS:IP is INT 09h at its own entry, where the BIOS handler runs.
pub fn at_keyboard_entry<F>(p:&Machine<F>)->bool{linear(p)==ENTRIES+3*9}
/// Whether CS:IP is INT 08h at its own entry, where the BIOS handler runs.
pub fn at_timer_entry<F>(p:&Machine<F>)->bool{linear(p)==ENTRIES+3*8}
/// Protected-mode delivery through the IDT (see pil_cpu::interrupt::deliver).
pub fn deliver_protected<F>(p:&mut Machine<F>,event:pil_cpu::interrupt::Event)->Result<(),String>{
    let from=snapshot(p);
    let kind=if event.software{"int_pm"}else{"exception_pm"};
    let vector=event.vector;
    let result=pil_cpu::interrupt::deliver(&mut p.cpu,&mut p.image,&mut p.ram,event);
    p.selectors=p.image.selectors;
    if result.is_ok(){record_transition(p,kind,Some(vector),from);}
    result
}
fn deliver_at<F>(p:&mut Machine<F>,n:u8,return_ip:u32)->Result<(),String>{
    let(segment,offset)=target(p,n)?;deliver_to(p,segment,offset,return_ip)
}
fn deliver_to<F>(p:&mut Machine<F>,segment:u16,offset:u32,return_ip:u32)->Result<(),String>{
    pil_cpu::interrupt::real_frame(&mut p.cpu,&mut p.image,&mut p.ram,segment,offset as u16,return_ip)?;
    p.selectors=p.image.selectors;
    Ok(())
}
/// At an entry's IRET: return to the caller with its own control flags and
/// the status flags the service left. `Ok(false)` anywhere else.
pub fn leave<F>(p:&mut Machine<F>)->Result<bool,String>{
    let at=linear(p);
    if at!=VGA_ENTRY+2&&(!(ENTRIES..ENTRY_END).contains(&at)||(at-ENTRIES)%3!=2||at==ENTRIES+3*8+2||at==ENTRIES+3*9+2){return Ok(false);}
    let sp=p.cpu.regs[4]&0xffff;let mut words=[0u32;3];
    for(k,word)in words.iter_mut().enumerate(){
        let address=stack(p,sp.wrapping_add(2*k as u32),false)?;
        *word=p.ram.load(address,MemWidth::Word).map_err(|e|format!("interrupt stack read: {e:?}"))?;
    }
    let[ip,cs,flags]=words;
    let from=snapshot(p);
    const STATUS:u32=0x08d5;
    p.cpu.eflags=(p.cpu.eflags&0xffff0000)|(flags&0x7fd5&!STATUS)|(p.cpu.eflags&STATUS)|2;
    p.cpu.regs[4]=(p.cpu.regs[4]&0xffff0000)|(sp.wrapping_add(6)&0xffff);
    set_cs(p,cs as u16);p.cpu.eip=ip;p.image.retired();
    record_transition(p,"bios_leave",None,from);
    Ok(true)
}
