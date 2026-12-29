//! VESA VBE 2.0 SVGA BIOS services (`INT 10h AH=4Fh`), controller and mode
//! tables in video ROM, and VBE pixel/mode-set helpers.
use super::*;
use pil_cpu::svga_vram::{SvgaVram, VRAM_BYTES};
#[cfg(test)]
use pil_cpu::svga_vram::LFB_BASE;
use pil_cpu::vga_planar::{PLANE, Planar};
use pil_pc::vga::{Display, PixelFormat, VbeMode};

const OEM_STRING_PTR: u32 = 0xc000_4000;
const OEM_VENDOR_PTR: u32 = 0xc000_4020;
const OEM_PRODUCT_PTR: u32 = 0xc000_4040;
const OEM_REV_PTR: u32 = 0xc000_4060;
const MODE_LIST_PTR: u32 = 0xc000_4080;

const OEM_STRING: &[u8] = b"PIL VESA SVGA\0";
const OEM_VENDOR: &[u8] = b"PIL Project\0";
const OEM_PRODUCT: &[u8] = b"PIL VBE 2.0 SVGA\0";
const OEM_REV: &[u8] = b"2.0\0";

/// BIOS mode byte written to BDA 0040:0049 while a VBE mode is active, distinct
/// from standard VGA modes (0..=13h) so mode 103h is never confused with 03h.
pub const BDA_VBE_MODE: u8 = 0x6f;

#[derive(Clone, Copy, Debug)]
struct ModeDef {
    mode: u16,
    width: u16,
    height: u16,
    bpp: u8,
    format: PixelFormat,
    bytes_per_scanline: u16,
}

const VBE_MODES: &[ModeDef] = &[
    ModeDef { mode: 0x100, width: 640,  height: 400,  bpp: 8,  format: PixelFormat::Indexed8, bytes_per_scanline: 640 },
    ModeDef { mode: 0x101, width: 640,  height: 480,  bpp: 8,  format: PixelFormat::Indexed8, bytes_per_scanline: 640 },
    ModeDef { mode: 0x102, width: 800,  height: 600,  bpp: 4,  format: PixelFormat::Planar4,  bytes_per_scanline: 100 },
    ModeDef { mode: 0x103, width: 800,  height: 600,  bpp: 8,  format: PixelFormat::Indexed8, bytes_per_scanline: 800 },
    ModeDef { mode: 0x104, width: 1024, height: 768,  bpp: 4,  format: PixelFormat::Planar4,  bytes_per_scanline: 128 },
    ModeDef { mode: 0x105, width: 1024, height: 768,  bpp: 8,  format: PixelFormat::Indexed8, bytes_per_scanline: 1024 },
    ModeDef { mode: 0x107, width: 1280, height: 1024, bpp: 8,  format: PixelFormat::Indexed8, bytes_per_scanline: 1280 },
    ModeDef { mode: 0x10d, width: 320,  height: 200,  bpp: 15, format: PixelFormat::Rgb555,   bytes_per_scanline: 640 },
    ModeDef { mode: 0x10e, width: 320,  height: 200,  bpp: 16, format: PixelFormat::Rgb565,   bytes_per_scanline: 640 },
    ModeDef { mode: 0x10f, width: 320,  height: 200,  bpp: 24, format: PixelFormat::Rgb888,   bytes_per_scanline: 960 },
    ModeDef { mode: 0x110, width: 640,  height: 480,  bpp: 15, format: PixelFormat::Rgb555,   bytes_per_scanline: 1280 },
    ModeDef { mode: 0x111, width: 640,  height: 480,  bpp: 16, format: PixelFormat::Rgb565,   bytes_per_scanline: 1280 },
    ModeDef { mode: 0x112, width: 640,  height: 480,  bpp: 24, format: PixelFormat::Rgb888,   bytes_per_scanline: 1920 },
    ModeDef { mode: 0x113, width: 800,  height: 600,  bpp: 15, format: PixelFormat::Rgb555,   bytes_per_scanline: 1600 },
    ModeDef { mode: 0x114, width: 800,  height: 600,  bpp: 16, format: PixelFormat::Rgb565,   bytes_per_scanline: 1600 },
    ModeDef { mode: 0x115, width: 800,  height: 600,  bpp: 24, format: PixelFormat::Rgb888,   bytes_per_scanline: 2400 },
    ModeDef { mode: 0x116, width: 1024, height: 768,  bpp: 15, format: PixelFormat::Rgb555,   bytes_per_scanline: 2048 },
    ModeDef { mode: 0x117, width: 1024, height: 768,  bpp: 16, format: PixelFormat::Rgb565,   bytes_per_scanline: 2048 },
    ModeDef { mode: 0x118, width: 1024, height: 768,  bpp: 24, format: PixelFormat::Rgb888,   bytes_per_scanline: 3072 },
    ModeDef { mode: 0x120, width: 320,  height: 200,  bpp: 32, format: PixelFormat::Xrgb8888, bytes_per_scanline: 1280 },
    ModeDef { mode: 0x121, width: 640,  height: 480,  bpp: 32, format: PixelFormat::Xrgb8888, bytes_per_scanline: 2560 },
    ModeDef { mode: 0x122, width: 800,  height: 600,  bpp: 32, format: PixelFormat::Xrgb8888, bytes_per_scanline: 3200 },
    ModeDef { mode: 0x123, width: 1024, height: 768,  bpp: 32, format: PixelFormat::Xrgb8888, bytes_per_scanline: 4096 },
];

fn find_mode(mode: u16) -> Option<ModeDef> {
    let normalized = if mode == 0x6a { 0x102 } else { mode };
    VBE_MODES.iter().copied().find(|m| m.mode == normalized)
}

fn plane_size_for(height: u16, bytes_per_scanline: u16) -> usize {
    let used = usize::from(height) * usize::from(bytes_per_scanline);
    used.div_ceil(PLANE).max(1) * PLANE
}

fn avail_bytes_for(format: PixelFormat, height: u16, bytes_per_scanline: u16) -> usize {
    if format == PixelFormat::Planar4 {
        plane_size_for(height, bytes_per_scanline)
    } else {
        VRAM_BYTES
    }
}

fn far_ptr_bytes(far: u32) -> [u8; 4] {
    let off = (far & 0xffff) as u16;
    let seg = (far >> 16) as u16;
    [off as u8, (off >> 8) as u8, seg as u8, (seg >> 8) as u8]
}

/// Write VBE OEM strings and mode list into the read-only video BIOS ROM at
/// `C000:4000` before `rom_font::rom` write-protects `C0000h..FFFFFh`.
pub fn install_rom(ram: &mut Ram) -> Result<(), String> {
    ram.write_bytes(rom_font::linear(OEM_STRING_PTR), OEM_STRING)
        .map_err(|e| format!("VBE OEM string: {e:?}"))?;
    ram.write_bytes(rom_font::linear(OEM_VENDOR_PTR), OEM_VENDOR)
        .map_err(|e| format!("VBE OEM vendor: {e:?}"))?;
    ram.write_bytes(rom_font::linear(OEM_PRODUCT_PTR), OEM_PRODUCT)
        .map_err(|e| format!("VBE OEM product: {e:?}"))?;
    ram.write_bytes(rom_font::linear(OEM_REV_PTR), OEM_REV)
        .map_err(|e| format!("VBE OEM rev: {e:?}"))?;
    let mut modes = Vec::with_capacity((VBE_MODES.len() + 1) * 2);
    for m in VBE_MODES {
        modes.extend_from_slice(&m.mode.to_le_bytes());
    }
    modes.extend_from_slice(&0xffffu16.to_le_bytes());
    ram.write_bytes(rom_font::linear(MODE_LIST_PTR), &modes)
        .map_err(|e| format!("VBE mode list: {e:?}"))?;
    Ok(())
}

fn set_ax<F>(p: &mut Machine<F>, ax: u16) {
    p.cpu.regs[0] = (p.cpu.regs[0] & 0xffff_0000) | u32::from(ax);
}

fn set_bx<F>(p: &mut Machine<F>, bx: u16) {
    p.cpu.regs[3] = (p.cpu.regs[3] & 0xffff_0000) | u32::from(bx);
}

fn set_cx<F>(p: &mut Machine<F>, cx: u16) {
    p.cpu.regs[1] = (p.cpu.regs[1] & 0xffff_0000) | u32::from(cx);
}

fn set_dx<F>(p: &mut Machine<F>, dx: u16) {
    p.cpu.regs[2] = (p.cpu.regs[2] & 0xffff_0000) | u32::from(dx);
}

fn es_di_addrs<F>(p: &Machine<F>, len: usize, write: bool) -> Result<Vec<u32>, String> {
    let context = MemoryContext {
        segment: SegmentRegister::Es,
        cache: p.image.segments[SegmentRegister::Es.index()],
    };
    let di = p.cpu.regs[7] & 0xffff;
    (0..len as u32)
        .map(|i| {
            let at = context
                .translate((di + i) & 0xffff, MemWidth::Byte, write, p.cpu.eip)
                .map_err(|e| format!("VBE buffer: {e:?}"))?;
            if write {
                p.ram.check_write(at, MemWidth::Byte)
            } else {
                p.ram.load(at, MemWidth::Byte).map(|_| ())
            }
            .map_err(|e| format!("VBE buffer: {e:?}"))?;
            Ok(at)
        })
        .collect()
}

fn controller_info<F>(p: &mut Machine<F>) -> Result<(), String> {
    let sig_addrs = es_di_addrs(p, 4, false)?;
    let mut sig = [0u8; 4];
    for (dst, &at) in sig.iter_mut().zip(&sig_addrs) {
        *dst = p.ram.load(at, MemWidth::Byte).map_err(|e| format!("VBE read: {e:?}"))? as u8;
    }
    let vbe2 = sig == *b"VBE2";
    let len = if vbe2 { 512 } else { 256 };
    let addrs = es_di_addrs(p, len, true)?;
    let mut buf = vec![0u8; len];
    buf[0..4].copy_from_slice(b"VESA");
    buf[4..6].copy_from_slice(&0x0200u16.to_le_bytes());
    buf[6..10].copy_from_slice(&far_ptr_bytes(OEM_STRING_PTR));
    buf[10..14].copy_from_slice(&1u32.to_le_bytes()); // Bit 0: DAC switchable to 8-bit
    buf[14..18].copy_from_slice(&far_ptr_bytes(MODE_LIST_PTR));
    buf[18..20].copy_from_slice(&((VRAM_BYTES / 0x10000) as u16).to_le_bytes());
    if vbe2 {
        buf[20..22].copy_from_slice(&0x0200u16.to_le_bytes());
        buf[22..26].copy_from_slice(&far_ptr_bytes(OEM_VENDOR_PTR));
        buf[26..30].copy_from_slice(&far_ptr_bytes(OEM_PRODUCT_PTR));
        buf[30..34].copy_from_slice(&far_ptr_bytes(OEM_REV_PTR));
    }
    for (at, b) in addrs.into_iter().zip(buf) {
        p.ram.store(at, MemWidth::Byte, u32::from(b)).map_err(|e| format!("VBE write: {e:?}"))?;
    }
    set_ax(p, 0x004f);
    Ok(())
}

fn color_fields(format: PixelFormat) -> (u8, u8, u8, u8, u8, u8, u8, u8) {
    match format {
        PixelFormat::Rgb555 => (5, 10, 5, 5, 5, 0, 1, 15),
        PixelFormat::Rgb565 => (5, 11, 6, 5, 5, 0, 0, 0),
        PixelFormat::Rgb888 => (8, 16, 8, 8, 8, 0, 0, 0),
        PixelFormat::Xrgb8888 => (8, 16, 8, 8, 8, 0, 8, 24),
        PixelFormat::Planar4 | PixelFormat::Indexed8 => (0, 0, 0, 0, 0, 0, 0, 0),
    }
}

fn mode_info<F>(p: &mut Machine<F>) -> Result<(), String> {
    let cx = (p.cpu.regs[1] & 0x3fff) as u16;
    let Some(def) = find_mode(cx) else {
        set_ax(p, 0x014f);
        return Ok(());
    };
    let addrs = es_di_addrs(p, 256, true)?;
    let mut buf = [0u8; 256];
    let planar = def.format == PixelFormat::Planar4;
    let attrs: u16 = if planar { 0x001b } else { 0x009b };
    let char_h = if def.height >= 480 { 16u8 } else { 8u8 };
    let planes = if planar { 4u8 } else { 1u8 };
    let mem_model = match def.format {
        PixelFormat::Planar4 => 3u8,
        PixelFormat::Indexed8 => 4u8,
        _ => 6u8,
    };
    let avail = avail_bytes_for(def.format, def.height, def.bytes_per_scanline);
    let frame_bytes = usize::from(def.bytes_per_scanline) * usize::from(def.height);
    let pages = (avail / frame_bytes.max(1)).saturating_sub(1).min(255) as u8;
    let (rm, rp, gm, gp, bm, bp, am, ap) = color_fields(def.format);

    buf[0x00..0x02].copy_from_slice(&attrs.to_le_bytes());
    buf[0x02] = 0x07; // WinAAttributes: relocatable, readable, writable
    buf[0x03] = 0x00; // WinBAttributes: not supported
    buf[0x04..0x06].copy_from_slice(&64u16.to_le_bytes()); // WinGranularity (KiB)
    buf[0x06..0x08].copy_from_slice(&64u16.to_le_bytes()); // WinSize (KiB)
    buf[0x08..0x0a].copy_from_slice(&0xa000u16.to_le_bytes()); // WinASegment
    buf[0x0a..0x0c].copy_from_slice(&0x0000u16.to_le_bytes()); // WinBSegment
    buf[0x0c..0x10].copy_from_slice(&far_ptr_bytes(vectors::VBE_WINFUNC_PTR));
    buf[0x10..0x12].copy_from_slice(&def.bytes_per_scanline.to_le_bytes());
    buf[0x12..0x14].copy_from_slice(&def.width.to_le_bytes());
    buf[0x14..0x16].copy_from_slice(&def.height.to_le_bytes());
    buf[0x16] = 8;
    buf[0x17] = char_h;
    buf[0x18] = planes;
    buf[0x19] = def.bpp;
    buf[0x1a] = 1; // NumberOfBanks
    buf[0x1b] = mem_model;
    buf[0x1c] = 0; // BankSize
    buf[0x1d] = pages;
    buf[0x1e] = 1; // Reserved
    buf[0x1f] = rm;
    buf[0x20] = rp;
    buf[0x21] = gm;
    buf[0x22] = gp;
    buf[0x23] = bm;
    buf[0x24] = bp;
    buf[0x25] = am;
    buf[0x26] = ap;
    buf[0x27] = 0; // DirectColorModeInfo
    buf[0x28..0x2c].copy_from_slice(&(if planar { 0u32 } else { p.speaker.pci.framebuffer() }).to_le_bytes());

    for (at, b) in addrs.into_iter().zip(buf) {
        p.ram.store(at, MemWidth::Byte, u32::from(b)).map_err(|e| format!("VBE write: {e:?}"))?;
    }
    set_ax(p, 0x004f);
    Ok(())
}

fn commit<F>(p: &mut Machine<F>, writes: &[(u32, MemWidth, u32)]) -> Result<(), String> {
    for &(at, w, _) in writes {
        p.ram.check_write(at, w).map_err(|e| format!("BIOS video write: {e:?}"))?;
    }
    for &(at, w, v) in writes {
        p.ram.store(at, w, v).map_err(|e| format!("BIOS video write: {e:?}"))?;
    }
    Ok(())
}

fn activate_vbe_mode<F>(
    p: &mut Machine<F>,
    def: ModeDef,
    bx: u16,
    linear: bool,
    no_clear: bool,
) -> Result<(), String> {
    let cell = if def.height >= 480 { 16u32 } else { 8u32 };
    let cols = u32::from(def.width) / 8;
    let rows = u32::from(def.height) / cell;
    let mut writes = vec![
        (0x449, MemWidth::Byte, u32::from(BDA_VBE_MODE)),
        (0x44a, MemWidth::Word, cols),
        (0x44c, MemWidth::Word, 0),
        (0x44e, MemWidth::Word, 0),
        (0x462, MemWidth::Byte, 0),
        (0x463, MemWidth::Word, 0x3d4),
        (0x484, MemWidth::Byte, rows.saturating_sub(1)),
        (0x485, MemWidth::Word, cell),
        (0x43 * 4, MemWidth::Dword, planar::graphics_font(cell)),
    ];
    writes.extend((0..8).map(|page| (0x450 + page * 2, MemWidth::Word, 0)));
    commit(p, &writes)?;

    p.vga.font = None;
    p.vga.graphics_vram = None;
    // Keep the register model and RAM aperture in agreement. In particular,
    // a later CRTC or DAC OUT on a booted PC must not copy chain-4 registers
    // into the planar VBE framebuffer.
    p.vga.idle = pil_pc::vga::Controllers::standard(
        if def.format == PixelFormat::Planar4 { 0x12 } else { 0x13 });

    if def.format == PixelFormat::Planar4 {
        let plane_size = plane_size_for(def.height, def.bytes_per_scanline);
        pil_pc::vga_regs::leave_packed_mode(p);
        let mut pl = if no_clear {
            p.ram
                .planar()
                .filter(|old| old.plane_size() == plane_size)
                .cloned()
                .unwrap_or_else(|| Planar::with_plane_size(plane_size))
        } else {
            Planar::with_plane_size(plane_size)
        };
        pl.set_bank(0);
        pl.seq = p.vga.idle.seq;
        pl.gc = p.vga.idle.gc;
        pl.seq_index = 0;
        pl.gc_index = 0;
        p.ram.set_planar(Some(pl));
        p.vga.planar_palette(false);
        p.vga.select_color();
    } else {
        p.ram.set_planar(None);
        if p.ram.svga().is_none() {
            p.ram.set_svga(Some(SvgaVram::new()));
        } else if !no_clear {
            p.ram.svga_mut().unwrap().clear();
        }
        let svga = p.ram.svga_mut().unwrap();
        svga.set_bank(0);
        svga.set_banked(true);
        svga.set_lfb(true);
        p.vga.reset_palette();
        p.vga.select_color();
        p.vga.bios_sync(Some(0), None, None);
    }

    p.vga.vbe.dac_bits = 6;
    p.vga.vbe.bank = 0;
    p.vga.vbe.current_mode = bx;
    p.vga.vbe.active = Some(VbeMode {
        mode: def.mode,
        width: def.width,
        height: def.height,
        bpp: def.bpp,
        format: def.format,
        bytes_per_scanline: def.bytes_per_scanline,
        display_start_x: 0,
        display_start_y: 0,
        linear,
        no_clear,
    });
    p.vga.display = Display { mode: BDA_VBE_MODE, columns: cols, rows };
    p.vga.mode_sets = p.vga.mode_sets.wrapping_add(1);
    pil_pc::pci::sync_dine_layout(p);
    Ok(())
}

/// Legacy INT 10h AH=00h AL=6Ah/EAh (VESA 800x600x4 mode 102h alias).
pub fn set_mode_legacy_6a<F>(p: &mut Machine<F>, no_clear: bool) -> Result<(), String> {
    let def = find_mode(0x102).expect("mode 102h defined");
    let bx = 0x0102 | if no_clear { 0x8000 } else { 0 };
    activate_vbe_mode(p, def, bx, false, no_clear)
}

fn set_mode<F>(p: &mut Machine<F>) -> Result<(), String> {
    let bx = (p.cpu.regs[3] & 0xffff) as u16;
    if bx & 0x3e00 != 0 {
        set_ax(p, 0x014f);
        return Ok(());
    }
    let mode_num = bx & 0x01ff;
    let linear = bx & 0x4000 != 0;
    let no_clear = bx & 0x8000 != 0;
    if mode_num < 0x100 && mode_num != 0x6a {
        if linear || !matches!(mode_num, 0..=7 | 0x0d | 0x0e | 0x10..=0x13) {
            // INT 10h AH=00h ignores unknown legacy modes, whereas 4F02h
            // must report failure without clearing the current VBE state.
            set_ax(p, 0x014f);
            return Ok(());
        }
        match console::set_mode_num(p, u32::from(mode_num), no_clear) {
            Ok(()) => {
                p.vga.vbe.current_mode = mode_num | if no_clear { 0x8000 } else { 0 };
                set_ax(p, 0x004f);
            }
            Err(_) => set_ax(p, 0x014f),
        }
        return Ok(());
    }
    let Some(def) = find_mode(mode_num) else {
        set_ax(p, 0x014f);
        return Ok(());
    };
    if linear && def.format == PixelFormat::Planar4 {
        set_ax(p, 0x014f);
        return Ok(());
    }
    activate_vbe_mode(p, def, bx & 0xc1ff, linear, no_clear)?;
    set_ax(p, 0x004f);
    Ok(())
}

fn get_mode<F>(p: &mut Machine<F>) -> Result<(), String> {
    let bx = if p.vga.vbe.active.is_some() {
        p.vga.vbe.current_mode
    } else {
        let bda = p.ram.load(0x449, MemWidth::Byte).map_err(|e| format!("VBE mode read: {e:?}"))? as u16;
        bda & 0x7f
    };
    set_bx(p, bx);
    set_ax(p, 0x004f);
    Ok(())
}

fn window_control<F>(p: &mut Machine<F>) -> Result<(), String> {
    let Some(vbe) = p.vga.vbe.active else {
        set_ax(p, 0x034f);
        return Ok(());
    };
    let bx = (p.cpu.regs[3] & 0xffff) as u16;
    let bl = (bx & 0xff) as u8;
    let bh = (bx >> 8) as u8;
    if bl != 0 || bh > 1 {
        set_ax(p, 0x014f);
        return Ok(());
    }
    if bh == 1 {
        set_dx(p, p.vga.vbe.bank);
        set_ax(p, 0x004f);
        return Ok(());
    }
    let dx = (p.cpu.regs[2] & 0xffff) as u16;
    let max_banks = if vbe.format == PixelFormat::Planar4 {
        p.ram.planar().map_or(1, |pl| (pl.plane_size() / PLANE) as u16)
    } else {
        (active_capacity(p, vbe.format) / PLANE) as u16
    };
    if dx >= max_banks {
        set_ax(p, 0x014f);
        return Ok(());
    }
    p.vga.vbe.bank = dx;
    if vbe.format == PixelFormat::Planar4 {
        if let Some(pl) = p.ram.planar_mut() {
            pl.set_bank(dx);
        }
    } else if let Some(svga) = p.ram.svga_mut() {
        svga.set_bank(dx);
    }
    set_ax(p, 0x004f);
    Ok(())
}

fn scanline_bytes_for_pixels(format: PixelFormat, pixels: u16) -> Option<u16> {
    let p = u32::from(pixels);
    let b = match format {
        PixelFormat::Planar4 => p.div_ceil(8),
        PixelFormat::Indexed8 => p,
        PixelFormat::Rgb555 | PixelFormat::Rgb565 => p.checked_mul(2)?,
        PixelFormat::Rgb888 => p.checked_mul(3)?,
        PixelFormat::Xrgb8888 => p.checked_mul(4)?,
    };
    u16::try_from(b).ok()
}

fn pixels_for_scanline(format: PixelFormat, bytes: u16) -> u16 {
    match format {
        PixelFormat::Planar4 => bytes.saturating_mul(8),
        PixelFormat::Indexed8 => bytes,
        PixelFormat::Rgb555 | PixelFormat::Rgb565 => bytes / 2,
        PixelFormat::Rgb888 => bytes / 3,
        PixelFormat::Xrgb8888 => bytes / 4,
    }
}

/// Capacity of the actual mapped aperture, not a new allocation calculated
/// from the requested pitch. For planar modes this is bytes per plane.
fn active_capacity<F>(p: &Machine<F>, format: PixelFormat) -> usize {
    if format == PixelFormat::Planar4 {
        p.ram.planar().map_or(0, |pl| pl.plane_size())
    } else {
        p.ram.svga().map_or(0, |svga| svga.bytes().len())
    }
}

fn viewport_fits(vbe: VbeMode, pitch: u16, x: u16, y: u16, capacity: usize) -> bool {
    pitch != 0
        && usize::from(x) + usize::from(vbe.width)
            <= usize::from(pixels_for_scanline(vbe.format, pitch))
        && (usize::from(y) + usize::from(vbe.height))
            .checked_mul(usize::from(pitch)).is_some_and(|end| end <= capacity)
}

fn scanline_length<F>(p: &mut Machine<F>) -> Result<(), String> {
    let Some(mut vbe) = p.vga.vbe.active else {
        set_ax(p, 0x034f);
        return Ok(());
    };
    let bl = (p.cpu.regs[0] >> 8) as u8;
    let _ = bl;
    let sub = (p.cpu.regs[3] & 0xff) as u8;
    let avail = active_capacity(p, vbe.format);
    match sub {
        0x00 | 0x02 => {
            let cx = (p.cpu.regs[1] & 0xffff) as u16;
            let requested = if sub == 0x00 {
                let Some(b) = scanline_bytes_for_pixels(vbe.format, cx) else {
                    set_ax(p, 0x014f);
                    return Ok(());
                };
                b
            } else {
                cx
            };
            let min_bytes = scanline_bytes_for_pixels(vbe.format, vbe.width).unwrap_or(1);
            if requested < min_bytes || !viewport_fits(
                vbe, requested, vbe.display_start_x, vbe.display_start_y, avail) {
                set_ax(p, 0x014f);
                return Ok(());
            }
            let max_lines = avail / usize::from(requested);
            if max_lines < usize::from(vbe.height) {
                set_ax(p, 0x014f);
                return Ok(());
            }
            vbe.bytes_per_scanline = requested;
            p.vga.vbe.active = Some(vbe);
            pil_pc::pci::sync_dine_layout(p);
            set_bx(p, requested);
            set_cx(p, pixels_for_scanline(vbe.format, requested));
            set_dx(p, max_lines.min(u16::MAX as usize) as u16);
            set_ax(p, 0x004f);
        }
        0x01 => {
            let max_lines = avail / usize::from(vbe.bytes_per_scanline).max(1);
            set_bx(p, vbe.bytes_per_scanline);
            set_cx(p, pixels_for_scanline(vbe.format, vbe.bytes_per_scanline));
            set_dx(p, max_lines.min(u16::MAX as usize) as u16);
            set_ax(p, 0x004f);
        }
        0x03 => {
            let max_bytes = (avail / usize::from(vbe.height).max(1)).min(u16::MAX as usize) as u16;
            let max_pixels = pixels_for_scanline(vbe.format, max_bytes);
            let max_lines = (avail / usize::from(max_bytes).max(1)).min(u16::MAX as usize) as u16;
            set_bx(p, max_bytes);
            set_cx(p, max_pixels);
            set_dx(p, max_lines);
            set_ax(p, 0x004f);
        }
        _ => set_ax(p, 0x014f),
    }
    Ok(())
}

fn display_start<F>(p: &mut Machine<F>) -> Result<(), String> {
    let Some(mut vbe) = p.vga.vbe.active else {
        set_ax(p, 0x034f);
        return Ok(());
    };
    let bx = (p.cpu.regs[3] & 0xffff) as u16;
    let bl = (bx & 0xff) as u8;
    let bh = (bx >> 8) as u8;
    match bl {
        0x00 | 0x80 => {
            if bh != 0 {
                set_ax(p, 0x014f);
                return Ok(());
            }
            let cx = (p.cpu.regs[1] & 0xffff) as u16;
            let dx = (p.cpu.regs[2] & 0xffff) as u16;
            let avail = active_capacity(p, vbe.format);
            if !viewport_fits(vbe, vbe.bytes_per_scanline, cx, dx, avail) {
                set_ax(p, 0x014f);
                return Ok(());
            }
            vbe.display_start_x = cx;
            vbe.display_start_y = dx;
            p.vga.vbe.active = Some(vbe);
            pil_pc::pci::sync_dine_layout(p);
            set_ax(p, 0x004f);
        }
        0x01 => {
            set_bx(p, 0);
            set_cx(p, vbe.display_start_x);
            set_dx(p, vbe.display_start_y);
            set_ax(p, 0x004f);
        }
        _ => set_ax(p, 0x014f),
    }
    Ok(())
}

fn is_direct_color(vbe: Option<VbeMode>) -> bool {
    vbe.is_some_and(|m| !matches!(m.format, PixelFormat::Planar4 | PixelFormat::Indexed8))
}

fn dac_format<F>(p: &mut Machine<F>) -> Result<(), String> {
    if is_direct_color(p.vga.vbe.active) {
        set_ax(p, 0x034f);
        return Ok(());
    }
    let bx = (p.cpu.regs[3] & 0xffff) as u16;
    let bl = (bx & 0xff) as u8;
    let bh = (bx >> 8) as u8;
    match bl {
        0x00 => {
            if bh == 0 {
                set_ax(p, 0x014f);
                return Ok(());
            }
            let bits = if bh >= 8 { 8 } else { 6 };
            p.vga.set_dac_bits(bits);
            set_bx(p, (u16::from(bits) << 8) | u16::from(bl));
            set_ax(p, 0x004f);
        }
        0x01 => {
            set_bx(p, (u16::from(p.vga.vbe.dac_bits) << 8) | u16::from(bl));
            set_ax(p, 0x004f);
        }
        _ => set_ax(p, 0x014f),
    }
    Ok(())
}

fn palette_data<F>(p: &mut Machine<F>) -> Result<(), String> {
    if is_direct_color(p.vga.vbe.active) {
        set_ax(p, 0x034f);
        return Ok(());
    }
    let bl = (p.cpu.regs[3] & 0xff) as u8;
    if matches!(bl, 0x02 | 0x03) {
        set_ax(p, 0x024f);
        return Ok(());
    }
    if !matches!(bl, 0x00 | 0x01 | 0x80) {
        set_ax(p, 0x014f);
        return Ok(());
    }
    let count = (p.cpu.regs[1] & 0xffff) as usize;
    let first = (p.cpu.regs[2] & 0xffff) as usize;
    if first + count > 256 {
        set_ax(p, 0x014f);
        return Ok(());
    }
    let len = count * 4;
    if bl == 0x01 {
        let addrs = es_di_addrs(p, len, true)?;
        for i in 0..count {
            let [r, g, b] = p.vga.dac(first + i);
            for (k, val) in [b, g, r, 0].into_iter().enumerate() {
                p.ram.store(addrs[i * 4 + k], MemWidth::Byte, u32::from(val))
                    .map_err(|e| format!("VBE palette write: {e:?}"))?;
            }
        }
    } else {
        let addrs = es_di_addrs(p, len, false)?;
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let b = p.ram.load(addrs[i * 4], MemWidth::Byte).map_err(|e| format!("VBE palette read: {e:?}"))? as u8;
            let g = p.ram.load(addrs[i * 4 + 1], MemWidth::Byte).map_err(|e| format!("VBE palette read: {e:?}"))? as u8;
            let r = p.ram.load(addrs[i * 4 + 2], MemWidth::Byte).map_err(|e| format!("VBE palette read: {e:?}"))? as u8;
            entries.push([r, g, b]);
        }
        for (i, rgb) in entries.into_iter().enumerate() {
            p.vga.set_dac(first + i, rgb);
        }
    }
    set_ax(p, 0x004f);
    Ok(())
}

/// INT 10h AH=0Ch/0Dh pixel access while a VBE 4bpp or 8bpp mode is active.
pub fn pixel<F>(p: &mut Machine<F>, write: bool) -> Result<(), String> {
    let vbe = p.vga.vbe.active.ok_or("no active VBE mode")?;
    let x = p.cpu.regs[1] & 0xffff;
    let y = p.cpu.regs[2] & 0xffff;
    if x >= u32::from(vbe.width) || y >= u32::from(vbe.height) {
        return Err("graphics pixel outside VBE mode bounds".into());
    }
    let stride = u32::from(vbe.bytes_per_scanline);
    match vbe.format {
        PixelFormat::Planar4 => {
            let offset = (y * stride + x / 8) as usize;
            let bit = x % 8;
            let pl = p.ram.planar_mut().ok_or("planar memory is not mapped")?;
            let old = pl.pixel(offset, bit);
            if write {
                let al = (p.cpu.regs[0] & 255) as u8;
                pl.set_pixel(offset, bit, if al & 0x80 != 0 { old ^ (al & 15) } else { al & 15 });
            } else {
                p.cpu.regs[0] = (p.cpu.regs[0] & !255) | u32::from(old);
            }
            Ok(())
        }
        PixelFormat::Indexed8 => {
            let offset = (y * stride + x) as usize;
            let svga = p.ram.svga_mut().ok_or("SVGA memory is not mapped")?;
            let old = svga.read_at(offset);
            if write {
                svga.write_at(offset, (p.cpu.regs[0] & 255) as u8);
            } else {
                p.cpu.regs[0] = (p.cpu.regs[0] & !255) | u32::from(old);
            }
            Ok(())
        }
        _ => Err(format!("BIOS pixel access is not implemented for VBE mode {:03X}h", vbe.mode)),
    }
}

fn preflight_es_di<F>(p: &Machine<F>, len: usize, write: bool) -> Result<(), pil_cpu::memory::AccessFault> {
    let context = MemoryContext {
        segment: SegmentRegister::Es,
        cache: p.image.segments[SegmentRegister::Es.index()],
    };
    let di = p.cpu.regs[7] & 0xffff;
    for i in 0..len as u32 {
        let Ok(at) = context.translate((di + i) & 0xffff, MemWidth::Byte, write, p.cpu.eip) else {
            return Ok(());
        };
        if write {
            p.ram.check_write(at, MemWidth::Byte)?;
        } else {
            p.ram.load(at, MemWidth::Byte)?;
        }
    }
    Ok(())
}

/// Preflight guest-memory and BDA accesses of VBE calls before any state changes
/// so a VM86 monitor can reflect `#PF` and retry atomically.
pub(crate) fn preflight_vm86<F>(p: &Machine<F>) -> Result<(), pil_cpu::memory::AccessFault> {
    let al = (p.cpu.regs[0] & 0xff) as u8;
    match al {
        0x00 => {
            preflight_es_di(p, 4, false)?;
            let context = MemoryContext {
                segment: SegmentRegister::Es,
                cache: p.image.segments[SegmentRegister::Es.index()],
            };
            let di = p.cpu.regs[7] & 0xffff;
            let mut sig = [0u8; 4];
            for (i, dst) in sig.iter_mut().enumerate() {
                let Ok(at) = context.translate((di + i as u32) & 0xffff, MemWidth::Byte, false, p.cpu.eip) else {
                    return Ok(());
                };
                *dst = p.ram.load(at, MemWidth::Byte)? as u8;
            }
            let len = if sig == *b"VBE2" { 512 } else { 256 };
            preflight_es_di(p, len, true)?;
        }
        0x01 => {
            if find_mode((p.cpu.regs[1] & 0x3fff) as u16).is_some() {
                preflight_es_di(p, 256, true)?;
            }
        }
        0x02 => {
            let bx = (p.cpu.regs[3] & 0xffff) as u16;
            if bx & 0x3e00 != 0 {
                return Ok(());
            }
            let mode_num = bx & 0x01ff;
            let linear = bx & 0x4000 != 0;
            if mode_num < 0x100 && mode_num != 0x6a {
                return Ok(());
            }
            let Some(def) = find_mode(mode_num) else {
                return Ok(());
            };
            if linear && def.format == PixelFormat::Planar4 {
                return Ok(());
            }
            for (at, width) in [
                (0x449, MemWidth::Byte),
                (0x44a, MemWidth::Word),
                (0x44c, MemWidth::Word),
                (0x44e, MemWidth::Word),
                (0x462, MemWidth::Byte),
                (0x463, MemWidth::Word),
                (0x484, MemWidth::Byte),
                (0x485, MemWidth::Word),
                (0x43 * 4, MemWidth::Dword),
            ] {
                p.ram.check_write(at, width)?;
            }
            for page in 0..8u32 {
                p.ram.check_write(0x450 + page * 2, MemWidth::Word)?;
            }
        }
        0x09 => {
            if is_direct_color(p.vga.vbe.active) {
                return Ok(());
            }
            let bl = (p.cpu.regs[3] & 0xff) as u8;
            if !matches!(bl, 0x00 | 0x01 | 0x80) {
                return Ok(());
            }
            let count = (p.cpu.regs[1] & 0xffff) as usize;
            let first = (p.cpu.regs[2] & 0xffff) as usize;
            if first + count > 256 {
                return Ok(());
            }
            preflight_es_di(p, count * 4, bl == 0x01)?;
        }
        0x15 if reads_edid(p) => preflight_es_di(p, 128, true)?,
        _ => {}
    }
    Ok(())
}

/// DDC2 base block for the virtual analogue display. One detailed timing,
/// 1024x768 at 60 Hz (65 MHz, negative H/V sync), and no extension blocks.
fn edid() -> [u8; 128] {
    let mut b = [0u8; 128];
    b[..8].copy_from_slice(&[0,255,255,255,255,255,255,0]);
    b[8..12].copy_from_slice(&[0x41,0x2c,1,0]); // PIL, product 0001
    b[16..25].copy_from_slice(&[1,10,1,3,0x08,32,24,120,0x0e]);
    // sRGB primaries, established 640x480, 800x600 and 1024x768 at 60 Hz.
    b[25..38].copy_from_slice(&[0xee,0x91,0xa3,0x54,0x4c,0x99,0x26,0x0f,0x50,0x54,0x21,0x08,0]);
    b[38..54].fill(1);
    b[54..72].copy_from_slice(&[0x64,0x19,0,0x40,0x41,0,0x26,0x30,24,136,0x36,0,0x40,0xf0,0x10,0,0,0x18]);
    b[75] = 0xfc;
    b[77..90].copy_from_slice(b"PIL Display\n ");
    b[93] = 0xfd;
    b[95..108].copy_from_slice(&[50,75,30,82,14,0,10,32,32,32,32,32,32]);
    b[111] = 0x10; // unused descriptor
    b[127] = 0u8.wrapping_sub(b[..127].iter().copied().fold(0u8, u8::wrapping_add));
    b
}

fn reads_edid<F>(p: &Machine<F>) -> bool {
    p.cpu.regs[3] as u8 == 1 && p.cpu.regs[1] as u16 == 0 && p.cpu.regs[2] as u16 == 0
}

fn ddc<F>(p: &mut Machine<F>) -> Result<(), String> {
    if p.cpu.regs[3] as u8 == 0 && p.cpu.regs[1] as u16 == 0 {
        set_bx(p, 0x0102); // DDC2, up to one second per block
    } else if reads_edid(p) {
        let addrs = es_di_addrs(p, 128, true)?;
        for (addr, byte) in addrs.into_iter().zip(edid()) {
            p.ram.store(addr, MemWidth::Byte, u32::from(byte))
                .map_err(|e| format!("VBE EDID: {e:?}"))?;
        }
    } else {
        set_ax(p, 0x014f);
        return Ok(());
    }
    set_ax(p, 0x004f);
    Ok(())
}

/// Dispatch `INT 10h AH=4Fh` (VESA VBE 2.0).
pub fn service<F>(p: &mut Machine<F>) -> Result<(), String> {
    let al = (p.cpu.regs[0] & 0xff) as u8;
    match al {
        0x00 => controller_info(p),
        0x01 => mode_info(p),
        0x02 => set_mode(p),
        0x03 => get_mode(p),
        0x04 | 0x0a => {
            set_ax(p, 0x014f);
            Ok(())
        }
        0x05 => window_control(p),
        0x06 => scanline_length(p),
        0x07 => display_start(p),
        0x08 => dac_format(p),
        0x09 => palette_data(p),
        0x15 => ddc(p),
        _ => {
            set_ax(p, 0x0100);
            Ok(())
        }
    }
}

#[cfg(test)]
mod capacity_tests {
    use super::*;
    #[test]
    fn advertised_modes_fit_their_backing_store() {
        for def in VBE_MODES {
            let frame = usize::from(def.height) * usize::from(def.bytes_per_scanline);
            let capacity = avail_bytes_for(def.format, def.height, def.bytes_per_scanline);
            assert!(frame <= capacity, "mode {:03x}", def.mode);
            if def.format == PixelFormat::Planar4 {
                assert!(capacity * 4 <= VRAM_BYTES);
            }
            assert_eq!(find_mode(def.mode).unwrap().mode, def.mode);
            assert_eq!(scanline_bytes_for_pixels(def.format, def.width), Some(def.bytes_per_scanline));
        }
    }

    fn booted() -> Machine<crate::Bios> {
        let mut disk = vec![0u8; 1440 * 1024];
        disk[510..512].copy_from_slice(&[0x55, 0xaa]);
        crate::boot::boot_bios(&disk, 0).unwrap()
    }

    #[test]
    fn physical_framebuffer_is_accessible_before_mode_set_without_banking_vga() {
        let mut p = booted();
        p.ram.set_a20_enabled(true);
        let end = LFB_BASE + VRAM_BYTES as u32;
        p.ram.store(0xa0000, MemWidth::Byte, 0x31).unwrap();
        p.ram.store(LFB_BASE, MemWidth::Byte, 0x67).unwrap();
        p.ram.store(end - 4, MemWidth::Dword, 0x12345678).unwrap();
        assert!(p.ram.store(end, MemWidth::Byte, 1).is_err());
        assert_eq!(p.ram.load(0xa0000, MemWidth::Byte).unwrap(), 0x31);
        assert!(p.vga.vbe.active.is_none());

        for (request, first, last) in [(0xc105, 0x67, 0x12345678), (0x4105, 0, 0)] {
            p.cpu.regs[3] = request;
            set_mode(&mut p).unwrap();
            assert_eq!(p.cpu.regs[0] & 0xffff, 0x004f);
            assert_eq!(p.ram.load(0xa0000, MemWidth::Byte).unwrap(), first);
            assert_eq!(p.ram.load(end - 4, MemWidth::Dword).unwrap(), last);
            console::set_mode_num(&mut p, 3, false).unwrap();
            assert!(!p.ram.svga().unwrap().banked());
            assert_eq!(p.ram.load(LFB_BASE, MemWidth::Byte).unwrap(), first);
        }
    }

    #[test]
    fn each_advertised_mode_can_be_set_and_has_a_backed_last_byte() {
        let mut p = booted();
        let mut seen = std::collections::BTreeSet::new();
        for def in VBE_MODES {
            assert!(seen.insert(def.mode));
            for linear in [false, true] {
                if linear && def.format == PixelFormat::Planar4 { continue; }
                // A booted PC starts with A20 disabled. A linear framebuffer
                // client must enable it before accessing addresses with bit 20
                // set (e.g. the last byte of 1280x1024x8, mode 107h).
                // Exercise the real fast-A20 port rather than bypassing RAM's
                // address translation. Banked tests retain the boot-time gate.
                p.cpu.regs[0] = if linear { 2 } else { 0 };
                pil_pc::ports::transfer(&mut p, 0xee, 0x92, 1).unwrap();
                assert_eq!(p.ram.a20_enabled(), linear);
                let requested = def.mode | if linear { 0x4000 } else { 0 };
                p.cpu.regs[3] = u32::from(requested);
                set_mode(&mut p).unwrap();
                assert_eq!(p.cpu.regs[0] & 0xffff, 0x004f, "mode {requested:04x}");
                let active = p.vga.vbe.active.unwrap();
                assert_eq!((active.width, active.height, active.bpp, active.bytes_per_scanline),
                           (def.width, def.height, def.bpp, def.bytes_per_scanline));
                assert_eq!(active.linear, linear);
                get_mode(&mut p).unwrap();
                assert_eq!(p.cpu.regs[3] & 0xffff, u32::from(requested));
                let last = usize::from(def.height) * usize::from(def.bytes_per_scanline) - 1;
                assert!(last < active_capacity(&p, def.format));
                let bank = (last / PLANE) as u16;
                p.cpu.regs[3] = 0;
                p.cpu.regs[2] = u32::from(bank);
                window_control(&mut p).unwrap();
                assert_eq!(p.cpu.regs[0] & 0xffff, 0x004f);
                let window = 0xa0000 + (last % PLANE) as u32;
                p.ram.store(window, MemWidth::Byte, 0x5a).unwrap();
                assert_eq!(p.ram.load(window, MemWidth::Byte).unwrap(), 0x5a, "banked mode {requested:04x}, offset {last:06x}");
                if linear {
                    let lfb = LFB_BASE + last as u32;
                    assert_eq!(p.ram.load(lfb, MemWidth::Byte).unwrap(), 0x5a, "linear mode {requested:04x}, offset {last:06x}");
                    p.ram.store(lfb, MemWidth::Byte, 0xa5).unwrap();
                    assert_eq!(p.ram.load(window, MemWidth::Byte).unwrap(), 0xa5, "linear-to-banked mode {requested:04x}, offset {last:06x}");
                }
                console::set_mode_num(&mut p, 3, false).unwrap();
                assert!(p.vga.vbe.active.is_none());
            }
        }
    }

    #[test]
    fn vbe_planar_register_write_preserves_planar_aperture() {
        let mut p = booted();
        p.cpu.regs[3] = 0x104;
        set_mode(&mut p).unwrap();
        assert_eq!(p.cpu.regs[0] & 0xffff, 0x004f);
        assert_eq!(p.vga.idle.seq[4], 6);
        assert_eq!(p.vga.idle.gc[5], 0);
        // Actual port dispatch, including the Win95 legacy probe.
        p.cpu.regs[0] = 0x1234_5678;
        pil_pc::ports::transfer(&mut p, 0xec, 0x3d1, 1).unwrap();
        assert_eq!(p.cpu.regs[0], 0x1234_56ff);
        pil_pc::ports::transfer(&mut p, 0xed, 0x3d0, 2).unwrap();
        assert_eq!(p.cpu.regs[0], 0x1234_ffff);
        p.cpu.regs[0] = 0x550f;
        pil_pc::ports::transfer(&mut p, 0xef, 0x3d4, 2).unwrap();
        assert_eq!(p.ram.planar().unwrap().seq[4], 6);
        assert_eq!(p.ram.planar().unwrap().gc[5], 0);
        assert_eq!(p.vga.vbe.active.unwrap().mode, 0x104);
        p.ram.planar_mut().unwrap().set_bank(1);
        p.ram.store(0xa0000, MemWidth::Byte, 0x5a).unwrap();
        assert_eq!(p.ram.planar().unwrap().peek(0, PLANE), 0x5a);
    }

    #[test]
    fn rejected_mode_probes_keep_active_framebuffer() {
        let mut p = booted();
        p.cpu.regs[3] = 0x111;
        set_mode(&mut p).unwrap();
        let before = p.vga.vbe.clone();
        p.ram.svga_mut().unwrap().write_at(0, 0xa5);
        for mode in [0x08, 0x0f, 0x77, 0x1ff, 0x4104] {
            p.cpu.regs[3] = mode;
            set_mode(&mut p).unwrap();
            assert_eq!(p.cpu.regs[0] & 0xffff, 0x014f);
            assert_eq!(p.vga.vbe, before);
            assert_eq!(p.ram.svga().unwrap().read_at(0), 0xa5);
        }
        console::set_mode_num(&mut p, 0x77, false).unwrap();
        assert_eq!(p.vga.vbe, before);
        assert_eq!(p.ram.svga().unwrap().read_at(0), 0xa5);
    }

    #[test]
    fn pitch_change_cannot_invalidate_the_current_viewport() {
        let v = VbeMode {
            mode: 0x102, width: 800, height: 600, bpp: 4, format: PixelFormat::Planar4,
            bytes_per_scanline: 100, display_start_x: 0, display_start_y: 40,
            linear: false, no_clear: false,
        };
        let capacity = PLANE;
        assert!(viewport_fits(v, 100, 0, 40, capacity));
        assert!(!viewport_fits(v, 109, 0, 40, capacity));
        assert!(viewport_fits(v, 105, 0, 0, capacity));
        assert!(!viewport_fits(v, 105, 41, 0, capacity));
        assert!(!viewport_fits(v, 110, 0, 0, capacity));
    }
}
