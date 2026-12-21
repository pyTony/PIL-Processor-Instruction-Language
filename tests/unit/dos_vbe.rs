use super::*;
use crate::bios::vbe::BDA_VBE_MODE;
use pil_cpu::svga_vram::LFB_BASE;

fn load_vbe_com() -> Loaded {
    load(&[0xcd, 0x10, 0xcd, 0x20], "vbetest.com").unwrap()
}

fn call_int10(p: &mut Loaded, ax: u16, bx: u16, cx: u16, dx: u16) -> u16 {
    p.cpu.regs[0] = (p.cpu.regs[0] & 0xffff_0000) | u32::from(ax);
    p.cpu.regs[3] = (p.cpu.regs[3] & 0xffff_0000) | u32::from(bx);
    p.cpu.regs[1] = (p.cpu.regs[1] & 0xffff_0000) | u32::from(cx);
    p.cpu.regs[2] = (p.cpu.regs[2] & 0xffff_0000) | u32::from(dx);
    service(p, 0x10, &mut vec![]).unwrap();
    (p.cpu.regs[0] & 0xffff) as u16
}

fn set_es_di(p: &mut Loaded, seg: u16, off: u16) {
    let es = SegmentRegister::Es.index();
    p.selectors[es] = seg;
    p.image.selectors[es] = seg;
    p.image.segments[es] = SegmentCache::real_mode(seg);
    p.cpu.regs[7] = (p.cpu.regs[7] & 0xffff_0000) | u32::from(off);
}

fn read_u16(ram: &Ram, addr: u32) -> u16 {
    ram.load(addr, MemWidth::Word).unwrap() as u16
}

fn read_u32(ram: &Ram, addr: u32) -> u32 {
    ram.load(addr, MemWidth::Dword).unwrap()
}

fn read_far_bytes(ram: &Ram, far: u32, max: usize) -> Vec<u8> {
    let lin = ((far >> 16) * 16) + (far & 0xffff);
    (0..max)
        .map(|i| ram.load(lin + i as u32, MemWidth::Byte).unwrap() as u8)
        .take_while(|&b| b != 0)
        .collect()
}

#[test]
fn vbe_4f00_controller_info_v12_and_vbe2() {
    let mut p = load_vbe_com();
    let seg = p.selectors[SegmentRegister::Ds.index()];
    let buf_off = 0x2000u16;
    let buf_lin = u32::from(seg) * 16 + u32::from(buf_off);
    set_es_di(&mut p, seg, buf_off);

    // Pre-fill tail beyond 256 bytes with sentinel to verify VBE 1.2 does not clobber it.
    p.ram.write_bytes(buf_lin, &vec![0xa5; 512]).unwrap();
    assert_eq!(call_int10(&mut p, 0x4f00, 0, 0, 0), 0x004f);
    let sig: [u8; 4] = [0, 1, 2, 3].map(|i| p.ram.load(buf_lin + i, MemWidth::Byte).unwrap() as u8);
    assert_eq!(&sig, b"VESA");
    assert_eq!(read_u16(&p.ram, buf_lin + 4), 0x0200);
    assert_eq!(read_u32(&p.ram, buf_lin + 10), 1); // 8-bit DAC capability
    assert_eq!(read_u16(&p.ram, buf_lin + 18), 64); // 64 * 64 KiB = 4 MiB
    assert_eq!(p.ram.load(buf_lin + 256, MemWidth::Byte).unwrap(), 0xa5);

    let oem = read_far_bytes(&p.ram, read_u32(&p.ram, buf_lin + 6), 64);
    assert_eq!(oem, b"PIL VESA SVGA");
    let mode_ptr = read_u32(&p.ram, buf_lin + 14);
    let mode_lin = ((mode_ptr >> 16) * 16) + (mode_ptr & 0xffff);
    let mut modes = Vec::new();
    for i in 0..64u32 {
        let m = read_u16(&p.ram, mode_lin + i * 2);
        if m == 0xffff {
            break;
        }
        modes.push(m);
    }
    assert!(modes.contains(&0x101));
    assert!(modes.contains(&0x104));
    assert!(modes.contains(&0x111));
    assert!(modes.contains(&0x123));

    // VBE 2.0 request ("VBE2" signature in buffer) populates 512 bytes and OEM strings.
    p.ram.write_bytes(buf_lin, b"VBE2").unwrap();
    assert_eq!(call_int10(&mut p, 0x4f00, 0, 0, 0), 0x004f);
    assert_eq!(read_u16(&p.ram, buf_lin + 20), 0x0200);
    assert_eq!(read_far_bytes(&p.ram, read_u32(&p.ram, buf_lin + 22), 64), b"PIL Project");
    assert_eq!(read_far_bytes(&p.ram, read_u32(&p.ram, buf_lin + 26), 64), b"PIL VBE 2.0 SVGA");
    assert_eq!(read_far_bytes(&p.ram, read_u32(&p.ram, buf_lin + 30), 64), b"2.0");
    assert_eq!(p.ram.load(buf_lin + 256, MemWidth::Byte).unwrap(), 0);
}

#[test]
fn vbe_4f01_mode_info_formats_and_unknown_mode() {
    let mut p = load_vbe_com();
    let seg = p.selectors[SegmentRegister::Ds.index()];
    let buf_off = 0x2400u16;
    let buf_lin = u32::from(seg) * 16 + u32::from(buf_off);
    set_es_di(&mut p, seg, buf_off);

    // Unsupported mode returns 014Fh without touching buffer.
    p.ram.store(buf_lin, MemWidth::Byte, 0x77).unwrap();
    assert_eq!(call_int10(&mut p, 0x4f01, 0, 0x0199, 0), 0x014f);
    assert_eq!(p.ram.load(buf_lin, MemWidth::Byte).unwrap(), 0x77);

    // 0x111: 640x480x16bpp (RGB565) with LFB.
    assert_eq!(call_int10(&mut p, 0x4f01, 0, 0x4111, 0), 0x004f);
    assert_eq!(read_u16(&p.ram, buf_lin + 0x00), 0x009b);
    assert_eq!(read_u16(&p.ram, buf_lin + 0x04), 64);
    assert_eq!(read_u16(&p.ram, buf_lin + 0x08), 0xa000);
    assert_ne!(read_u32(&p.ram, buf_lin + 0x0c), 0); // WinFuncPtr
    assert_eq!(read_u16(&p.ram, buf_lin + 0x10), 1280);
    assert_eq!(read_u16(&p.ram, buf_lin + 0x12), 640);
    assert_eq!(read_u16(&p.ram, buf_lin + 0x14), 480);
    assert_eq!(p.ram.load(buf_lin + 0x18, MemWidth::Byte).unwrap(), 1);
    assert_eq!(p.ram.load(buf_lin + 0x19, MemWidth::Byte).unwrap(), 16);
    assert_eq!(p.ram.load(buf_lin + 0x1b, MemWidth::Byte).unwrap(), 6);
    assert_eq!(p.ram.load(buf_lin + 0x1f, MemWidth::Byte).unwrap(), 5);
    assert_eq!(p.ram.load(buf_lin + 0x20, MemWidth::Byte).unwrap(), 11);
    assert_eq!(p.ram.load(buf_lin + 0x21, MemWidth::Byte).unwrap(), 6);
    assert_eq!(p.ram.load(buf_lin + 0x22, MemWidth::Byte).unwrap(), 5);
    assert_eq!(read_u32(&p.ram, buf_lin + 0x28), LFB_BASE);

    // 0x104: 1024x768x4bpp planar (no LFB).
    assert_eq!(call_int10(&mut p, 0x4f01, 0, 0x0104, 0), 0x004f);
    assert_eq!(read_u16(&p.ram, buf_lin + 0x00), 0x001b);
    assert_eq!(read_u16(&p.ram, buf_lin + 0x10), 128);
    assert_eq!(p.ram.load(buf_lin + 0x18, MemWidth::Byte).unwrap(), 4);
    assert_eq!(p.ram.load(buf_lin + 0x19, MemWidth::Byte).unwrap(), 4);
    assert_eq!(p.ram.load(buf_lin + 0x1b, MemWidth::Byte).unwrap(), 3);
    assert_eq!(read_u32(&p.ram, buf_lin + 0x28), 0);
}

#[test]
fn vbe_4f02_4f03_and_return_to_text_mode() {
    let mut p = load_vbe_com();
    assert_eq!(call_int10(&mut p, 0x4f02, 0x4103, 0, 0), 0x004f);
    assert!(p.ram.svga().is_some());
    assert_eq!(p.ram.load(0x449, MemWidth::Byte).unwrap(), u32::from(BDA_VBE_MODE));
    assert_eq!(call_int10(&mut p, 0x4f03, 0, 0, 0), 0x004f);
    assert_eq!(p.cpu.regs[3] & 0xffff, 0x4103);

    // Return to standard mode 03h via 4F02h.
    assert_eq!(call_int10(&mut p, 0x4f02, 0x0003, 0, 0), 0x004f);
    assert!(p.ram.svga().is_none());
    assert!(p.vga.vbe.active.is_none());
    assert_eq!(p.ram.load(0x449, MemWidth::Byte).unwrap(), 3);
    assert_eq!(desktop_vga_frame(&p).map(|(w, h, _)| (w, h)), Some((720, 400)));

    // Set VBE mode again and exit via standard INT 10h AH=00h AL=03h.
    assert_eq!(call_int10(&mut p, 0x4f02, 0x0101, 0, 0), 0x004f);
    assert!(p.vga.vbe.active.is_some());
    assert_eq!(call_int10(&mut p, 0x0003, 0, 0, 0), 0x0003);
    assert!(p.vga.vbe.active.is_none());
    assert!(p.ram.svga().is_none());
}

#[test]
fn vbe_4f05_banking_and_guest_winfuncptr_execution() {
    // Guest COM program:
    //   1. Query mode 101h via 4F01h into ES:2000h
    //   2. Set mode 101h via 4F02h
    //   3. Call WinFuncPtr at [200Ch] with BH=0, BL=0, DX=2
    //   4. Write 0x2A at A000:0000
    //   5. Call WinFuncPtr with BH=1, BL=0 (returns DX=2) and store DX at [2080h]
    //   6. Exit via INT 20h
    let mut code = Vec::new();
    // mov ax, 4f01h; mov cx, 0101h; mov di, 2000h; int 10h
    code.extend_from_slice(&[0xb8, 0x01, 0x4f, 0xb9, 0x01, 0x01, 0xbf, 0x00, 0x20, 0xcd, 0x10]);
    // mov ax, 4f02h; mov bx, 0101h; int 10h
    code.extend_from_slice(&[0xb8, 0x02, 0x4f, 0xbb, 0x01, 0x01, 0xcd, 0x10]);
    // xor bx, bx; mov dx, 2; call far [200ch]
    code.extend_from_slice(&[0x31, 0xdb, 0xba, 0x02, 0x00, 0xff, 0x1e, 0x0c, 0x20]);
    // mov ax, 0a000h; mov es, ax; mov byte ptr es:[0], 2ah
    code.extend_from_slice(&[0xb8, 0x00, 0xa0, 0x8e, 0xc0, 0x26, 0xc6, 0x06, 0x00, 0x00, 0x2a]);
    // mov bx, 0100h; call far [200ch]
    code.extend_from_slice(&[0xbb, 0x00, 0x01, 0xff, 0x1e, 0x0c, 0x20]);
    // mov [2080h], dx; int 20h
    code.extend_from_slice(&[0x89, 0x16, 0x80, 0x20, 0xcd, 0x20]);

    let p = load(&code, "winfunc.com").unwrap();
    let probe = run(p, 50_000).unwrap();
    assert_eq!(probe.stop, Stop::Exit(0), "stop: {:?}", probe.stop);
    let ds_base = u32::from(probe.loaded.selectors[SegmentRegister::Ds.index()]) * 16;
    assert_eq!(read_u16(&probe.loaded.ram, ds_base + 0x2080), 2);
    // Bank 2 offset 0 is 2 * 64 KiB = 0x20000 in SVGA VRAM.
    assert_eq!(probe.loaded.ram.svga().unwrap().bytes()[0x20000], 0x2a);
    // Out-of-range bank and Window B are rejected cleanly.
    let mut p = probe.loaded;
    assert_eq!(call_int10(&mut p, 0x4f05, 0x0000, 0, 64), 0x014f);
    assert_eq!(call_int10(&mut p, 0x4f05, 0x0001, 0, 0), 0x014f);
}

#[test]
fn vbe_lfb_and_all_pixel_formats_scanout() {
    let mut p = load_vbe_com();
    p.ram.set_a20_enabled(true);

    // 1. 32bpp Xrgb8888 with LFB (0x4121: 640x480x32).
    assert_eq!(call_int10(&mut p, 0x4f02, 0x4121, 0, 0), 0x004f);
    // Write pixel (0,0) via LFB (B=0x12, G=0x34, R=0x56, X=0xaa).
    p.ram.store(LFB_BASE, MemWidth::Dword, 0xaa56_3412).unwrap();
    // Verify banked A0000h window reads the same pixel.
    assert_eq!(p.ram.load(0xa0000, MemWidth::Dword).unwrap(), 0xaa56_3412);
    // Write pixel in bank 1 via LFB and verify via bank 1 at A0000h.
    p.ram.store(LFB_BASE + 0x10004, MemWidth::Dword, 0x00ff_8040).unwrap();
    assert_eq!(call_int10(&mut p, 0x4f05, 0x0000, 0, 1), 0x004f);
    assert_eq!(p.ram.load(0xa0004, MemWidth::Dword).unwrap(), 0x00ff_8040);
    let (w, h, px) = desktop_vga_frame(&p).unwrap();
    assert_eq!((w, h), (640, 480));
    assert_eq!(px[0], 0x0056_3412);

    // Also verify LFB access through 386 paging (virtual 0x20000 -> physical LFB_BASE).
    p.ram.store(0x1000, MemWidth::Dword, 0x2003).unwrap();
    p.ram.store(0x2080, MemWidth::Dword, LFB_BASE | 3).unwrap();
    p.ram.set_paging(Some(pil_cpu::memory::Paging { directory: 0x1000, user: false, wp: false }));
    p.ram.store(0x20000, MemWidth::Dword, 0x0011_2233).unwrap();
    p.ram.set_paging(None);
    assert_eq!(p.ram.svga().unwrap().bytes()[0..4], [0x33, 0x22, 0x11, 0x00]);

    // 2. 15bpp Rgb555 (0x410d: 320x200x15).
    assert_eq!(call_int10(&mut p, 0x4f02, 0x410d, 0, 0), 0x004f);
    p.ram.store(LFB_BASE, MemWidth::Word, (0x1f << 10) | (0x10 << 5) | 0x04).unwrap();
    let (w, h, px) = desktop_vga_frame(&p).unwrap();
    assert_eq!((w, h), (320, 200));
    assert_eq!(px[0], (0xff << 16) | (0x84 << 8) | 0x21);

    // 3. 16bpp Rgb565 (0x4111: 640x480x16).
    assert_eq!(call_int10(&mut p, 0x4f02, 0x4111, 0, 0), 0x004f);
    p.ram.store(LFB_BASE, MemWidth::Word, (0x1f << 11) | (0x20 << 5) | 0x00).unwrap();
    let (_, _, px) = desktop_vga_frame(&p).unwrap();
    assert_eq!(px[0], (0xff << 16) | (0x82 << 8));

    // 4. 24bpp Rgb888 (0x4112: 640x480x24).
    assert_eq!(call_int10(&mut p, 0x4f02, 0x4112, 0, 0), 0x004f);
    p.ram.write_bytes(LFB_BASE, &[0x10, 0x20, 0x30]).unwrap();
    let (_, _, px) = desktop_vga_frame(&p).unwrap();
    assert_eq!(px[0], 0x0030_2010);

    // 5. 4bpp Planar4 across 2 banks (0x104: 1024x768x4).
    assert_eq!(call_int10(&mut p, 0x4f02, 0x0104, 0, 0), 0x004f);
    // Bank 1 offset 0x0000 is plane byte 0x10000 (scanline 512, pixel 0..7).
    assert_eq!(call_int10(&mut p, 0x4f05, 0x0000, 0, 1), 0x004f);
    p.ram.store(0xa0000, MemWidth::Byte, 0x80).unwrap();
    let (w, h, px) = desktop_vga_frame(&p).unwrap();
    assert_eq!((w, h), (1024, 768));
    assert_eq!(px[512 * 1024], 0x00ff_ffff);
}

#[test]
fn vbe_4f06_4f07_scanline_and_panning_and_4f08_4f09_dac() {
    let mut p = load_vbe_com();
    p.ram.set_a20_enabled(true);
    let seg = p.selectors[SegmentRegister::Ds.index()];
    set_es_di(&mut p, seg, 0x3000);
    let pal_lin = u32::from(seg) * 16 + 0x3000;

    assert_eq!(call_int10(&mut p, 0x4f02, 0x4101, 0, 0), 0x004f);

    // 8-bit DAC switch (4F08h) + BGR palette load/readback (4F09h).
    assert_eq!(call_int10(&mut p, 0x4f08, 0x0800, 0, 0), 0x004f);
    assert_eq!((p.cpu.regs[3] >> 8) & 0xff, 8);
    // Entry 1: B=0x11, G=0x88, R=0xee, pad=0x00.
    p.ram.write_bytes(pal_lin, &[0x11, 0x88, 0xee, 0x00]).unwrap();
    assert_eq!(call_int10(&mut p, 0x4f09, 0x0000, 1, 1), 0x004f);
    // Read back to offset 0x3020.
    set_es_di(&mut p, seg, 0x3020);
    assert_eq!(call_int10(&mut p, 0x4f09, 0x0001, 1, 1), 0x004f);
    let rb = [0, 1, 2, 3].map(|i| p.ram.load(pal_lin + 0x20 + i, MemWidth::Byte).unwrap() as u8);
    assert_eq!(rb, [0x11, 0x88, 0xee, 0]);

    // Widen scanline to 800 bytes (4F06h BL=00h) and pan to (10, 2) (4F07h).
    assert_eq!(call_int10(&mut p, 0x4f06, 0x0000, 800, 0), 0x004f);
    assert_eq!(p.cpu.regs[3] & 0xffff, 800);
    assert_eq!(p.cpu.regs[1] & 0xffff, 800);
    assert_eq!(call_int10(&mut p, 0x4f07, 0x0000, 10, 2), 0x004f);
    assert_eq!(call_int10(&mut p, 0x4f07, 0x0001, 0, 0), 0x004f);
    assert_eq!((p.cpu.regs[1] & 0xffff, p.cpu.regs[2] & 0xffff), (10, 2));

    p.ram.store(LFB_BASE + 2 * 800 + 10, MemWidth::Byte, 1).unwrap();
    let (_, _, px) = desktop_vga_frame(&p).unwrap();
    assert_eq!(px[0], 0x00ee_8811);

    // Unsupported subfunctions 4F04h / 4F0Ah / 4F16h return cleanly without stopping.
    assert_eq!(call_int10(&mut p, 0x4f04, 0, 0, 0), 0x014f);
    assert_eq!(call_int10(&mut p, 0x4f0a, 0, 0, 0), 0x014f);
    assert_eq!(call_int10(&mut p, 0x4f16, 0, 0, 0), 0x0100);
}

#[test]
fn vbe_ddc_primary_only_and_exact_buffer() {
    let mut p = load_vbe_com();
    set_es_di(&mut p, 0x2000, 0xffc0);
    p.ram.write_bytes(0x2ffbf, &[0xa5; 65]).unwrap();
    p.ram.write_bytes(0x20000, &[0xa5; 65]).unwrap();
    p.cpu.regs[3] = 0xabcd0000;
    assert_eq!(call_int10(&mut p, 0x4f15, 0, 0, 0), 0x004f);
    assert_eq!(p.cpu.regs[3], 0xabcd0102);
    for (bl, cx, dx) in [(0,1,0),(1,1,0),(1,0,1),(2,0,0)] {
        assert_eq!(call_int10(&mut p, 0x4f15, bl, cx, dx), 0x014f);
    }
    let read = |p: &Loaded| (0..128).map(|i| p.ram.load(0x20000 + ((0xffc0+i)&65535), MemWidth::Byte).unwrap() as u8).collect::<Vec<_>>();
    assert_eq!(read(&p), vec![0xa5;128]);
    assert_eq!(call_int10(&mut p, 0x4f15, 1, 0, 0), 0x004f);
    let b = read(&p);
    assert_eq!(&b[..12], &[0,255,255,255,255,255,255,0,0x41,0x2c,1,0]);
    assert_eq!(&b[18..20], &[1,3]);
    assert_eq!(&b[77..88], b"PIL Display");
    assert_eq!(b[126], 0);
    assert_eq!(b.into_iter().fold(0u8, u8::wrapping_add), 0);
    for addr in [0x2ffbf,0x20040] {
        assert_eq!(p.ram.load(addr, MemWidth::Byte).unwrap(), 0xa5);
    }
}

#[test]
fn booted_machine_dac_writes_do_not_clobber_active_vbe_display() {
    let mut disk = vec![0u8; 1440 * 1024];
    disk[510..512].copy_from_slice(&[0x55, 0xaa]);
    let mut m = crate::bios::boot::boot_bios(&disk, 0).unwrap();
    m.cpu.regs[0] = 0x4f02;
    m.cpu.regs[3] = 0x0101;
    assert_eq!(crate::bios::dispatch(&mut m, 0x10).unwrap(), Some(None));
    assert_eq!(m.vga.display.mode, BDA_VBE_MODE);

    // Simulate guest OUT 3C8h/3C9h DAC palette write on a booted machine.
    m.vga.io(0x3c8, false, 1).unwrap();
    m.vga.io(0x3c9, false, 63).unwrap();
    m.vga.io(0x3c9, false, 0).unwrap();
    m.vga.io(0x3c9, false, 0).unwrap();
    pil_pc::vga_regs::sync(&mut m);
    assert!(m.vga.vbe.active.is_some());
    assert_eq!(m.vga.display.mode, BDA_VBE_MODE);
}

#[test]
fn vbe_32bit_lfb_to_standard_text_restores_registers_and_visible_glyphs(){
    let mut p=load_vbe_com();
    for (ax,bx,keep) in [(0x0003,0,false),(0x0083,0,true),(0x4f02,3,false),(0x4f02,0x8003,true)]{
        assert_eq!(call_int10(&mut p,0x4f02,0x4122,0,0),0x004f);
        assert_eq!(desktop_vga_frame(&p).map(|(w,h,_)|(w,h)),Some((800,600)));
        p.ram.store(0xb8000,MemWidth::Word,0x0f41).unwrap();
        assert_eq!(call_int10(&mut p,ax,bx,0,0),if ax==0x4f02{0x004f}else{ax});
        assert!(p.vga.vbe.active.is_none());
        assert!(p.ram.svga().is_none());
        assert_eq!(p.vga.crtc()[1],0x4f);
        assert_eq!(p.vga.crtc()[9],0x4f);
        assert_eq!(p.vga.crtc()[0x13],0x28);
        assert_eq!(p.vga.idle.seq,[3,0,3,0,2]);
        assert_eq!(p.vga.attr[0x10],0x0c);
        assert_eq!(p.ram.load(0xb8000,MemWidth::Word).unwrap(),if keep{0x0f41}else{0x0720});
        p.ram.store(0xb8000,MemWidth::Word,0x0f41).unwrap();
        let (w,h,pixels)=desktop_vga_frame(&p).unwrap();
        assert_eq!((w,h),(720,400));
        assert!(pixels.iter().any(|&pixel|pixel==0xffffff));
    }
}

#[test]
fn indexed_desktop_switch_preserves_linear_pixels_and_uses_all_dac_entries() {
    let mut p = load_vbe_com();
    p.ram.set_a20_enabled(true);
    let seg = p.selectors[SegmentRegister::Ds.index()];
    set_es_di(&mut p, seg, 0x3000);
    let buffer = u32::from(seg) * 16 + 0x3000;
    assert_eq!(call_int10(&mut p, 0x4f02, 0x4117, 0, 0), 0x004f);
    let indices: Vec<u8> = (0..=255).collect();
    let offset = 767 * 1024 + 768;
    p.ram.write_bytes(LFB_BASE + offset, &indices).unwrap();
    // Linear framebuffer, preserve memory, 1024x768 indexed.
    assert_eq!(call_int10(&mut p, 0x4f02, 0xc105, 0, 0), 0x004f);
    assert_eq!(call_int10(&mut p, 0x4f08, 0x0800, 0, 0), 0x004f);
    for &i in &indices {
        p.ram.write_bytes(buffer, &[255 - i, i ^ 0xaa, i, 0]).unwrap();
        assert_eq!(call_int10(&mut p, 0x4f09, 0, 1, i.into()), 0x004f);
    }
    let (w, h, frame) = desktop_vga_frame(&p).unwrap();
    assert_eq!((w, h), (1024, 768));
    for &i in &indices {
        assert_eq!(frame[offset as usize + usize::from(i)],
                   u32::from_le_bytes([255 - i, i ^ 0xaa, i, 0]));
    }
}

#[test]
fn indexed_diagnostic_frame_is_clean_after_drawing() {
    let mut p = load(include_bytes!("../../programs/dos/VGATEST.COM"), "VGATEST.COM").unwrap();
    set_command_tail(&mut p, "/V").unwrap();
    p.blocks.mode = Some(crate::precompiled::Mode::On);
    let mut out = crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
    let mut result = run_with_backend_session(p, 1_000_000, &mut out, None).unwrap();
    for _ in 1..20 {
        if result.stop != Stop::Budget {
            break;
        }
        result = run_with_backend_session(result.loaded, 1_000_000, &mut out, None).unwrap();
    }
    assert_eq!(result.stop, Stop::WaitingForInput);
    let p = result.loaded;
    let (w, h, frame) = desktop_vga_frame(&p).unwrap();
    assert_eq!((w, h), (640, 400));
    let bytes = p.ram.svga().unwrap().bytes();
    // Inspect the final frame outside the swatches, including the header
    // stripe and stray bank signatures formerly visible in the margins.
    for y in (1..160).chain(300..h - 1) {
        for x in 1..w - 1 {
            let at = y * w + x;
            assert!(matches!(bytes[at], 0 | 15), "unexpected colour at {x},{y}");
            assert!(matches!(frame[at], 0 | 0xffffff), "unexpected RGB at {x},{y}");
        }
    }
    assert!(frame[8 * w..24 * w].iter().filter(|&&c| c == 0xffffff).count() > 200);
}

#[test]
fn vbe_8bit_to_16bit_and_back_resets_dac_width_and_supports_8bit_port_palette() {
    let mut p = load_vbe_com();
    p.ram.set_a20_enabled(true);
    let seg = p.selectors[SegmentRegister::Ds.index()];
    set_es_di(&mut p, seg, 0x3000);
    let buffer = u32::from(seg) * 16 + 0x3000;

    // 1024x768x8 LFB (no clear), switch to 8-bit DAC, write & read back entry 42 via ports.
    assert_eq!(call_int10(&mut p, 0x4f02, 0xc105, 0, 0), 0x004f);
    assert_eq!(call_int10(&mut p, 0x4f08, 0x0800, 0, 0), 0x004f);
    assert_eq!(p.vga.vbe.dac_bits, 8);
    p.vga.io(0x3c8, false, 42).unwrap();
    for c in [0x12, 0x9a, 0xf3] {
        p.vga.io(0x3c9, false, c).unwrap();
    }
    p.vga.io(0x3c8, false, 42).unwrap();
    let rb_ports = [0, 1, 2].map(|_| p.vga.io(0x3c9, true, 0).unwrap().unwrap());
    assert_eq!(rb_ports, [0x12, 0x9a, 0xf3]);
    assert_eq!(call_int10(&mut p, 0x4f09, 0x0001, 1, 42), 0x004f);
    let rb_vbe = [0, 1, 2, 3].map(|i| p.ram.load(buffer + i, MemWidth::Byte).unwrap() as u8);
    assert_eq!(rb_vbe, [0xf3, 0x9a, 0x12, 0]);
    p.ram.store(LFB_BASE, MemWidth::Byte, 42).unwrap();
    let (w, h, frame) = desktop_vga_frame(&p).unwrap();
    assert_eq!((w, h), (1024, 768));
    assert_eq!(frame[0], 0x0012_9af3);

    // Switch to 1024x768x16 RGB565: DAC width resets to 6-bit, palette functions return 034Fh.
    assert_eq!(call_int10(&mut p, 0x4f02, 0xc117, 0, 0), 0x004f);
    assert_eq!(p.vga.vbe.dac_bits, 6);
    assert_eq!(call_int10(&mut p, 0x4f08, 0x0800, 0, 0), 0x034f);
    assert_eq!(call_int10(&mut p, 0x4f09, 0x0001, 1, 0), 0x034f);
    let (w, h, _) = desktop_vga_frame(&p).unwrap();
    assert_eq!((w, h), (1024, 768));

    // Switch back to 800x600x8: DAC width starts at 6-bit, can re-enable 8-bit and draw.
    assert_eq!(call_int10(&mut p, 0x4f02, 0xc103, 0, 0), 0x004f);
    assert_eq!(p.vga.vbe.dac_bits, 6);
    assert_eq!(call_int10(&mut p, 0x4f08, 0x0800, 0, 0), 0x004f);
    p.vga.io(0x3c8, false, 7).unwrap();
    for c in [0xe1, 0x44, 0x22] {
        p.vga.io(0x3c9, false, c).unwrap();
    }
    p.ram.store(LFB_BASE, MemWidth::Byte, 7).unwrap();
    let (w, h, frame) = desktop_vga_frame(&p).unwrap();
    assert_eq!((w, h), (800, 600));
    assert_eq!(frame[0], 0x00e1_4422);
}
