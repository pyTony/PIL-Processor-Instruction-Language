//! Host-side Dine ABI 1.3 2D acceleration primitives (`FILL_RECT` and
//! `COPY_RECT` for 8/16/32-bpp packed SVGA modes) and the transient 4 KiB
//! MMIO command window at `DINE_MMIO_BASE` (`0xE100_0000`).
//!
//! Kept in `pil-cpu` so `Ram` can service direct guest MMIO writes without
//! PCI config traps and without introducing any upward crate dependencies.
//! All fields on `Dine2dMmio` are transient host state: they are never
//! serialized into save-states and are ignored by architectural equality.

use super::svga_vram::{SvgaVram, VideoOverlaySpec};

pub const DINE_MMIO_BASE: u32 = 0xe100_0000;
pub const DINE_MMIO_SIZE: u32 = 0x1000;
pub const DINE_ABI_1_3: u32 = (1 << 16) | 3;
pub const DINE_FEATURES_1_3: u32 = 0x1f;
pub const DINE_ABI_1_4: u32 = (1 << 16) | 4;
pub const DINE_FEATURES_1_4: u32 = 0x3f;
pub const DINE_MAGIC: u32 = u32::from_le_bytes(*b"DINE");

pub const OP_FILL_RECT: u32 = 1;
pub const OP_COPY_RECT: u32 = 2;
pub const OP_SET_OVERLAY: u32 = 3;
pub const OP_CLEAR_OVERLAY: u32 = 4;

pub const STATUS_IDLE: u32 = 0;
pub const STATUS_OK: u32 = 1;
pub const STATUS_REJECTED: u32 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DineDisplayLayout {
    pub active: bool,
    pub linear: bool,
    pub mode: u16,
    pub bpp: u8,
    /// Bytes per pixel for supported packed modes (`1`, `2`, `4`), or `0` if unsupported.
    pub bpp_bytes: u8,
    pub width: u16,
    pub height: u16,
    pub bytes_per_scanline: u16,
    pub display_start_x: u16,
    pub display_start_y: u16,
    pub mode_sets: u64,
}

impl DineDisplayLayout {
    pub fn matches_visible(&self, x: usize, y: usize, w: usize, h: usize, vram_len: usize) -> bool {
        if !self.active || !matches!(self.bpp_bytes, 1 | 2 | 4) || w == 0 || h == 0 {
            return false;
        }
        let bpp = usize::from(self.bpp_bytes);
        let pitch = usize::from(self.bytes_per_scanline);
        let left = usize::from(self.display_start_x);
        let top = usize::from(self.display_start_y);
        let width = usize::from(self.width);
        let height = usize::from(self.height);
        let Some(x_end) = x.checked_add(w) else { return false };
        let Some(y_end) = y.checked_add(h) else { return false };
        if x_end > width || y_end > height || pitch == 0 {
            return false;
        }
        let Some(row_end_px) = left.checked_add(width) else { return false };
        let Some(row_end_bytes) = row_end_px.checked_mul(bpp) else { return false };
        let Some(vis_rows_end) = top.checked_add(height) else { return false };
        pitch >= row_end_bytes && vis_rows_end <= vram_len / pitch
    }
}

/// Fill a visible rectangle in canonical SVGA VRAM for 8/16/32-bpp packed modes.
/// Returns `true` when pixels were written and dirty bounds updated.
pub fn fill_rect(
    svga: &mut SvgaVram,
    layout: &DineDisplayLayout,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    color: u32,
) -> bool {
    if !layout.matches_visible(x, y, w, h, svga.bytes().len()) {
        return false;
    }
    let bpp = usize::from(layout.bpp_bytes);
    match bpp {
        1 if color > 0xff => return false,
        2 if color > 0xffff => return false,
        1 | 2 | 4 => {}
        _ => return false,
    }
    let pitch = usize::from(layout.bytes_per_scanline);
    let left = usize::from(layout.display_start_x);
    let top = usize::from(layout.display_start_y);
    let row_bytes = w * bpp;
    let color_le = color.to_le_bytes();
    for row in top + y..top + y + h {
        let start = row * pitch + (left + x) * bpp;
        let Some(dst) = svga.write_slice_mut(start, row_bytes) else {
            return false;
        };
        match bpp {
            1 => dst.fill(color as u8),
            2 => {
                for px in dst.chunks_exact_mut(2) {
                    px.copy_from_slice(&color_le[..2]);
                }
            }
            4 => {
                for px in dst.chunks_exact_mut(4) {
                    px.copy_from_slice(&color_le);
                }
            }
            _ => unreachable!(),
        }
    }
    true
}

/// Overlap-safe screen-to-screen rectangle copy inside visible SVGA VRAM.
/// Returns `true` when pixels were copied and dirty bounds updated.
pub fn copy_rect(
    svga: &mut SvgaVram,
    layout: &DineDisplayLayout,
    dst_x: usize,
    dst_y: usize,
    src_x: usize,
    src_y: usize,
    w: usize,
    h: usize,
) -> bool {
    let vram_len = svga.bytes().len();
    if !layout.matches_visible(dst_x, dst_y, w, h, vram_len)
        || !layout.matches_visible(src_x, src_y, w, h, vram_len)
    {
        return false;
    }
    let bpp = usize::from(layout.bpp_bytes);
    let pitch = usize::from(layout.bytes_per_scanline);
    let left = usize::from(layout.display_start_x);
    let top = usize::from(layout.display_start_y);
    let row_bytes = w * bpp;
    if dst_y > src_y {
        for r in (0..h).rev() {
            let src_start = (top + src_y + r) * pitch + (left + src_x) * bpp;
            let dst_start = (top + dst_y + r) * pitch + (left + dst_x) * bpp;
            if !svga.copy_within(src_start..src_start + row_bytes, dst_start) {
                return false;
            }
        }
    } else {
        for r in 0..h {
            let src_start = (top + src_y + r) * pitch + (left + src_x) * bpp;
            let dst_start = (top + dst_y + r) * pitch + (left + dst_x) * bpp;
            if !svga.copy_within(src_start..src_start + row_bytes, dst_start) {
                return false;
            }
        }
    }
    true
}

/// Transient MMIO register state for the 4 KiB Dine 2D aperture.
/// Architectural equality ignores it so backend comparisons stay focused on guest state.
#[derive(Clone, Debug, Default)]
pub struct Dine2dMmio {
    layout: DineDisplayLayout,
    status: u32,
    dst_xy: u32,
    wh: u32,
    src_xy: u32,
    color: u32,
    ov_src_off: u32,
    ov_src_wh: u32,
    ov_dst_xy: u32,
    ov_dst_wh: u32,
    ov_format: u32,
}

impl PartialEq for Dine2dMmio {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for Dine2dMmio {}

impl Dine2dMmio {
    pub fn new(layout: DineDisplayLayout) -> Self {
        Self {
            layout,
            ..Self::default()
        }
    }

    pub fn set_layout(&mut self, layout: DineDisplayLayout) {
        self.layout = layout;
    }

    pub fn layout(&self) -> DineDisplayLayout {
        self.layout
    }

    pub fn reset(&mut self) {
        self.status = STATUS_IDLE;
        self.dst_xy = 0;
        self.wh = 0;
        self.src_xy = 0;
        self.color = 0;
        self.ov_src_off = 0;
        self.ov_src_wh = 0;
        self.ov_dst_xy = 0;
        self.ov_dst_wh = 0;
        self.ov_format = 0;
    }

    pub fn read_dword(&self, offset: u32) -> u32 {
        match offset & !3 {
            0x00 => DINE_MAGIC,
            0x04 => DINE_ABI_1_4,
            0x08 => DINE_FEATURES_1_4,
            0x0c => self.status,
            0x10 => {
                u32::from(self.layout.mode)
                    | (u32::from(self.layout.bpp) << 16)
                    | (u32::from(self.layout.linear) << 24)
                    | (u32::from(self.layout.active) << 25)
            }
            0x14 => u32::from(self.layout.width) | (u32::from(self.layout.height) << 16),
            0x18 => u32::from(self.layout.bytes_per_scanline),
            0x1c => {
                u32::from(self.layout.display_start_x)
                    | (u32::from(self.layout.display_start_y) << 16)
            }
            0x20 => self.layout.mode_sets as u32,
            0x24 => (self.layout.mode_sets >> 32) as u32,
            0x30 => self.dst_xy,
            0x34 => self.wh,
            0x38 => self.src_xy,
            0x3c => self.color,
            0x44 => self.ov_src_off,
            0x48 => self.ov_src_wh,
            0x4c => self.ov_dst_xy,
            0x50 => self.ov_dst_wh,
            0x54 => self.ov_format,
            _ => 0,
        }
    }

    /// Handle a byte/word/dword read inside the MMIO aperture.
    pub fn read(&self, offset: u32, width: u8) -> u32 {
        let dword = self.read_dword(offset);
        let shift = (offset & 3) * 8;
        let mask = match width {
            1 => 0xff,
            2 => 0xffff,
            _ => u32::MAX,
        };
        (dword >> shift) & mask
    }

    /// Handle a write inside the MMIO aperture. Only aligned dword writes are accepted.
    /// Returns `true` when SVGA VRAM was modified (caller must bump video generation).
    pub fn write(&mut self, offset: u32, width: u8, value: u32, svga: &mut SvgaVram) -> bool {
        if width != 4 || (offset & 3) != 0 {
            return false;
        }
        match offset {
            0x30 => {
                self.dst_xy = value;
                false
            }
            0x34 => {
                self.wh = value;
                false
            }
            0x38 => {
                self.src_xy = value;
                false
            }
            0x3c => {
                self.color = value;
                false
            }
            0x44 => {
                self.ov_src_off = value;
                false
            }
            0x48 => {
                self.ov_src_wh = value;
                false
            }
            0x4c => {
                self.ov_dst_xy = value;
                false
            }
            0x50 => {
                self.ov_dst_wh = value;
                false
            }
            0x54 => {
                self.ov_format = value;
                false
            }
            0x40 => {
                let dst_xy = std::mem::take(&mut self.dst_xy);
                let wh = std::mem::take(&mut self.wh);
                let src_xy = std::mem::take(&mut self.src_xy);
                let color = std::mem::take(&mut self.color);
                let ov_src_off = std::mem::take(&mut self.ov_src_off);
                let ov_src_wh = std::mem::take(&mut self.ov_src_wh);
                let ov_dst_xy = std::mem::take(&mut self.ov_dst_xy);
                let ov_dst_wh = std::mem::take(&mut self.ov_dst_wh);
                let ov_format = std::mem::take(&mut self.ov_format);
                let (dx, dy) = ((dst_xy & 0xffff) as usize, (dst_xy >> 16) as usize);
                let (w, h) = ((wh & 0xffff) as usize, (wh >> 16) as usize);
                let (sx, sy) = ((src_xy & 0xffff) as usize, (src_xy >> 16) as usize);
                let ok = match value {
                    OP_FILL_RECT => fill_rect(svga, &self.layout, dx, dy, w, h, color),
                    OP_COPY_RECT => copy_rect(svga, &self.layout, dx, dy, sx, sy, w, h),
                    OP_SET_OVERLAY => {
                        let src_w = (ov_src_wh & 0xffff) as u16;
                        let src_h = (ov_src_wh >> 16) as u16;
                        let dst_x = (ov_dst_xy & 0xffff) as u16;
                        let dst_y = (ov_dst_xy >> 16) as u16;
                        let dst_w = (ov_dst_wh & 0xffff) as u16;
                        let dst_h = (ov_dst_wh >> 16) as u16;
                        let dst_ok = self.layout.active
                            && ov_format <= u32::from(u8::MAX)
                            && dst_w > 0
                            && dst_h > 0
                            && usize::from(dst_x)
                                .checked_add(usize::from(dst_w))
                                .is_some_and(|e| e <= usize::from(self.layout.width))
                            && usize::from(dst_y)
                                .checked_add(usize::from(dst_h))
                                .is_some_and(|e| e <= usize::from(self.layout.height));
                        dst_ok
                            && svga.set_video_overlay(VideoOverlaySpec {
                                format: ov_format as u8,
                                src_w,
                                src_h,
                                src_offset: ov_src_off as usize,
                                dst_x,
                                dst_y,
                                dst_w,
                                dst_h,
                                generation: 0,
                            })
                    }
                    OP_CLEAR_OVERLAY => {
                        svga.clear_video_overlay();
                        true
                    }
                    _ => false,
                };
                self.status = if ok { STATUS_OK } else { STATUS_REJECTED };
                ok
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(bpp_bytes: u8, w: u16, h: u16, pitch: u16, sx: u16, sy: u16) -> DineDisplayLayout {
        DineDisplayLayout {
            active: true,
            linear: true,
            mode: 0x101,
            bpp: bpp_bytes * 8,
            bpp_bytes,
            width: w,
            height: h,
            bytes_per_scanline: pitch,
            display_start_x: sx,
            display_start_y: sy,
            mode_sets: 7,
        }
    }

    #[test]
    fn fill_rect_supports_8_16_32_bpp_and_rejects_bad_requests() {
        for (bpp, color, bad_color) in [
            (1u8, 0x42u32, Some(0x100u32)),
            (2u8, 0x1234u32, Some(0x1_0000u32)),
            (4u8, 0x0011_2233u32, None),
        ] {
            let mut svga = SvgaVram::new();
            let pitch = 20 * u16::from(bpp);
            let lay = layout(bpp, 16, 12, pitch, 2, 3);
            let _ = svga.take_dirty_range();
            assert!(fill_rect(&mut svga, &lay, 1, 2, 4, 3, color));
            assert_eq!(svga.take_dirty_rows(3, usize::from(pitch), 12), Some((2, 3)));
            let bytes = svga.bytes();
            let color_le = color.to_le_bytes();
            for y in 0..12usize {
                for x in 0..16usize {
                    let off = (3 + y) * usize::from(pitch) + (2 + x) * usize::from(bpp);
                    let inside = (1..5).contains(&x) && (2..5).contains(&y);
                    let expected = if inside { &color_le[..usize::from(bpp)] } else { &[0; 4][..usize::from(bpp)] };
                    assert_eq!(&bytes[off..off + usize::from(bpp)], expected, "bpp={bpp} ({x},{y})");
                }
            }
            if let Some(bad) = bad_color {
                assert!(!fill_rect(&mut svga, &lay, 0, 0, 1, 1, bad));
            }
            assert!(!fill_rect(&mut svga, &lay, 15, 0, 2, 1, color));
            assert!(!fill_rect(&mut svga, &lay, 0, 11, 1, 2, color));
            assert!(!fill_rect(&mut svga, &lay, 0, 0, 0, 1, color));
            assert!(!fill_rect(&mut svga, &lay, 0, 0, 1, 0, color));
        }
    }

    #[test]
    fn copy_rect_handles_all_overlap_directions_across_bpps() {
        for bpp in [1u8, 2, 4] {
            let w = 16usize;
            let h = 12usize;
            let pitch = w * usize::from(bpp);
            let lay = layout(bpp, w as u16, h as u16, pitch as u16, 0, 0);
            for (sx, sy, dx, dy, cw, ch) in [
                (2, 2, 2, 4, 6, 5), // down overlap
                (2, 4, 2, 2, 6, 5), // up overlap
                (2, 2, 4, 2, 6, 5), // right overlap
                (4, 2, 2, 2, 6, 5), // left overlap
                (2, 2, 4, 4, 6, 5), // down-right diagonal overlap
                (4, 4, 2, 2, 6, 5), // up-left diagonal overlap
                (1, 1, 9, 6, 4, 4), // disjoint
            ] {
                let mut svga = SvgaVram::new();
                let mut ref_buf = vec![0u8; h * pitch];
                for y in 0..h {
                    for x in 0..w {
                        let px = ((y * 31 + x * 7 + 13) as u32) & match bpp {
                            1 => 0xff,
                            2 => 0xffff,
                            _ => 0x00ff_ffff,
                        };
                        let le = px.to_le_bytes();
                        let off = y * pitch + x * usize::from(bpp);
                        svga.bytes_mut()[off..off + usize::from(bpp)].copy_from_slice(&le[..usize::from(bpp)]);
                        ref_buf[off..off + usize::from(bpp)].copy_from_slice(&le[..usize::from(bpp)]);
                    }
                }
                let snapshot = ref_buf.clone();
                for r in 0..ch {
                    for c in 0..cw {
                        let src_off = (sy + r) * pitch + (sx + c) * usize::from(bpp);
                        let dst_off = (dy + r) * pitch + (dx + c) * usize::from(bpp);
                        ref_buf[dst_off..dst_off + usize::from(bpp)]
                            .copy_from_slice(&snapshot[src_off..src_off + usize::from(bpp)]);
                    }
                }
                assert!(copy_rect(&mut svga, &lay, dx, dy, sx, sy, cw, ch));
                assert_eq!(&svga.bytes()[..h * pitch], &ref_buf[..], "bpp={bpp} ({sx},{sy})->({dx},{dy})");
            }
        }
    }

    #[test]
    fn mmio_registers_execute_commands_and_clear_staged_args() {
        let mut svga = SvgaVram::new();
        let mut mmio = Dine2dMmio::new(layout(4, 16, 12, 64, 0, 0));
        assert_eq!(mmio.read(0x00, 4), DINE_MAGIC);
        assert_eq!(mmio.read(0x04, 4), DINE_ABI_1_4);
        assert_eq!(mmio.read(0x08, 4), DINE_FEATURES_1_4);
        assert_eq!(mmio.read(0x0c, 4), STATUS_IDLE);
        assert_eq!(mmio.read(0x20, 4), 7);
        assert_eq!(mmio.read(0x14, 4), (12 << 16) | 16);

        assert!(!mmio.write(0x30, 4, (1 << 16) | 2, &mut svga));
        assert!(!mmio.write(0x34, 4, (3 << 16) | 4, &mut svga));
        assert!(!mmio.write(0x3c, 4, 0x00aa_bbcc, &mut svga));
        assert!(mmio.write(0x40, 4, OP_FILL_RECT, &mut svga));
        assert_eq!(mmio.read(0x0c, 4), STATUS_OK);
        assert_eq!(mmio.read(0x30, 4), 0);
        assert_eq!(mmio.read(0x34, 4), 0);
        assert_eq!(mmio.read(0x3c, 4), 0);

        // Staged args were cleared, so re-issuing OP_FILL_RECT rejects cleanly.
        assert!(!mmio.write(0x40, 4, OP_FILL_RECT, &mut svga));
        assert_eq!(mmio.read(0x0c, 4), STATUS_REJECTED);
        // Sub-dword writes are ignored.
        assert!(!mmio.write(0x40, 2, OP_FILL_RECT, &mut svga));

        assert!(!mmio.write(0x30, 4, (2 << 16) | 3, &mut svga));
        assert!(!mmio.write(0x34, 4, (3 << 16) | 4, &mut svga));
        assert!(!mmio.write(0x38, 4, (1 << 16) | 2, &mut svga));
        assert!(mmio.write(0x40, 4, OP_COPY_RECT, &mut svga));
        assert_eq!(mmio.read(0x0c, 4), STATUS_OK);
        let off = 4 * 64 + 6 * 4;
        assert_eq!(&svga.bytes()[off..off + 4], &0x00aa_bbccu32.to_le_bytes());

        // Unknown opcode rejected.
        assert!(!mmio.write(0x40, 4, 99, &mut svga));
        assert_eq!(mmio.read(0x0c, 4), STATUS_REJECTED);
    }

    #[test]
    fn mmio_video_overlay_validates_sets_and_clears() {
        use super::super::svga_vram::{OVERLAY_I420, OVERLAY_YV12, OVERLAY_YUY2, OVERLAY_KEYED_I420};
        let mut svga = SvgaVram::new();
        let mut mmio = Dine2dMmio::new(layout(4, 320, 240, 320 * 4, 0, 0));

        // Plain and destination-keyed formats succeed and clear staged regs.
        for (idx, fmt) in [OVERLAY_I420, OVERLAY_YV12, OVERLAY_YUY2, OVERLAY_KEYED_I420].into_iter().enumerate() {
            let off = 0x0020_0000u32 + (idx as u32) * 0x1000;
            assert!(!mmio.write(0x44, 4, off, &mut svga));
            assert!(!mmio.write(0x48, 4, (8 << 16) | 16, &mut svga));
            assert!(!mmio.write(0x4c, 4, (20 << 16) | 10, &mut svga));
            assert!(!mmio.write(0x50, 4, (120 << 16) | 160, &mut svga));
            assert!(!mmio.write(0x54, 4, u32::from(fmt), &mut svga));
            assert!(mmio.write(0x40, 4, OP_SET_OVERLAY, &mut svga));
            assert_eq!(mmio.read(0x0c, 4), STATUS_OK);
            for reg in (0x44..=0x54).step_by(4) {
                assert_eq!(mmio.read(reg, 4), 0);
            }
            let spec = svga.video_overlay().expect("overlay active");
            assert_eq!(spec.format, fmt);
            assert_eq!((spec.src_offset, spec.src_w, spec.src_h), (off as usize, 16, 8));
            assert_eq!((spec.dst_x, spec.dst_y, spec.dst_w, spec.dst_h), (10, 20, 160, 120));
        }

        // Destination past visible screen edge rejected.
        mmio.write(0x44, 4, 0x0020_0000, &mut svga);
        mmio.write(0x48, 4, (8 << 16) | 16, &mut svga);
        mmio.write(0x4c, 4, (200 << 16) | 300, &mut svga);
        mmio.write(0x50, 4, (100 << 16) | 40, &mut svga);
        mmio.write(0x54, 4, u32::from(OVERLAY_I420), &mut svga);
        assert!(!mmio.write(0x40, 4, OP_SET_OVERLAY, &mut svga));
        assert_eq!(mmio.read(0x0c, 4), STATUS_REJECTED);

        // Out-of-bounds VRAM offset and invalid format rejected.
        for (off, fmt) in [(0x003f_fff0u32, u32::from(OVERLAY_I420)), (0x0020_0000u32, 99u32), (0x0020_0000u32, 0x100u32)] {
            mmio.write(0x44, 4, off, &mut svga);
            mmio.write(0x48, 4, (8 << 16) | 16, &mut svga);
            mmio.write(0x4c, 4, 0, &mut svga);
            mmio.write(0x50, 4, (8 << 16) | 16, &mut svga);
            mmio.write(0x54, 4, fmt, &mut svga);
            assert!(!mmio.write(0x40, 4, OP_SET_OVERLAY, &mut svga));
            assert_eq!(mmio.read(0x0c, 4), STATUS_REJECTED);
        }

        // OP_CLEAR_OVERLAY clears the active slot and returns true to bump video_gen.
        assert!(mmio.write(0x40, 4, OP_CLEAR_OVERLAY, &mut svga));
        assert_eq!(mmio.read(0x0c, 4), STATUS_OK);
        assert!(svga.video_overlay().is_none());

        // Inactive layout rejects OP_SET_OVERLAY.
        let mut inactive = layout(4, 320, 240, 320 * 4, 0, 0);
        inactive.active = false;
        mmio.set_layout(inactive);
        mmio.write(0x44, 4, 0x0020_0000, &mut svga);
        mmio.write(0x48, 4, (8 << 16) | 16, &mut svga);
        mmio.write(0x4c, 4, 0, &mut svga);
        mmio.write(0x50, 4, (8 << 16) | 16, &mut svga);
        mmio.write(0x54, 4, u32::from(OVERLAY_I420), &mut svga);
        assert!(!mmio.write(0x40, 4, OP_SET_OVERLAY, &mut svga));
        assert_eq!(mmio.read(0x0c, 4), STATUS_REJECTED);
    }
}
