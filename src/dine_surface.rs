//! Native-format scanout surfaces shared between the display producers and
//! host presenters (GDI, X11 and the planned OpenGL 2D/video/3D backend).
//! Keeps zero dependency on CPU/PC/DOS internals.

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PixelFormat {
    /// 4 bytes/pixel little-endian `[B, G, R, X]`; native for Win32 32-bit
    /// `BI_RGB` DIBs and OpenGL `GL_BGRA`.
    Bgrx8888,
    /// 2 bytes/pixel little-endian RGB565; native for OpenGL `GL_RGB565`.
    Rgb565,
    /// 1 byte/pixel palette index with 256 `[B, G, R, 0]` palette entries;
    /// native for Win32 8-bit palettized DIBs (`RGBQUAD`) and OpenGL palette
    /// shader uploads.
    Indexed8 { palette: Box<[[u8; 4]; 256]> },
}

impl PixelFormat {
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn tag(&self) -> u8 {
        match self {
            Self::Bgrx8888 => 1,
            Self::Rgb565 => 2,
            Self::Indexed8 { .. } => 3,
        }
    }
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DirtyRegion {
    None,
    Rows { first: usize, count: usize },
    Full,
}

impl DirtyRegion {
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn merge(self, next: Self) -> Self {
        match (self, next) {
            (Self::Full, _) | (_, Self::Full) => Self::Full,
            (Self::None, other) | (other, Self::None) => other,
            (
                Self::Rows { first: a, count: ac },
                Self::Rows { first: b, count: bc },
            ) => {
                if ac == 0 {
                    return next;
                }
                if bc == 0 {
                    return self;
                }
                let start = a.min(b);
                let end = a.saturating_add(ac).max(b.saturating_add(bc));
                Self::Rows {
                    first: start,
                    count: end.saturating_sub(start),
                }
            }
        }
    }
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoFormat {
    /// Planar 4:2:0 (Y, U, V).
    I420,
    /// Planar 4:2:0 (Y, V, U).
    Yv12,
    /// Packed 4:2:2 (`[Y0, U, Y1, V]`).
    Yuy2,
}

impl VideoFormat {
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn tag(self) -> u8 {
        match self {
            Self::I420 => 1,
            Self::Yv12 => 2,
            Self::Yuy2 => 3,
        }
    }

    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn from_tag(tag: u8) -> Option<Self> {
        match tag {
            1 => Some(Self::I420),
            2 => Some(Self::Yv12),
            3 => Some(Self::Yuy2),
            _ => None,
        }
    }
}

/// Optional scaled YUV video overlay composited directly over the desktop surface.
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VideoOverlay {
    pub(crate) format: VideoFormat,
    pub(crate) src_w: usize,
    pub(crate) src_h: usize,
    pub(crate) dst_x: usize,
    pub(crate) dst_y: usize,
    pub(crate) dst_w: usize,
    pub(crate) dst_h: usize,
    pub(crate) data: Vec<u8>,
    pub(crate) generation: u64,
}

impl VideoOverlay {
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn expected_len(&self) -> Option<usize> {
        if self.src_w == 0 || self.src_h == 0 || !self.src_w.is_multiple_of(2) {
            return None;
        }
        match self.format {
            VideoFormat::I420 | VideoFormat::Yv12 => {
                if !self.src_h.is_multiple_of(2) {
                    return None;
                }
                let y = self.src_w.checked_mul(self.src_h)?;
                let uv = (self.src_w / 2).checked_mul(self.src_h / 2)?;
                y.checked_add(uv)?.checked_add(uv)
            }
            VideoFormat::Yuy2 => self.src_w.checked_mul(self.src_h)?.checked_mul(2),
        }
    }

    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn is_valid(&self) -> bool {
        self.dst_w > 0
            && self.dst_h > 0
            && self.expected_len().is_some_and(|need| self.data.len() >= need)
    }

    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn sample_rgb(&self, x: usize, y: usize) -> [u8; 3] {
        let sx = x.min(self.src_w - 1);
        let sy = y.min(self.src_h - 1);
        match self.format {
            VideoFormat::I420 | VideoFormat::Yv12 => {
                let y_len = self.src_w * self.src_h;
                let uv_w = self.src_w / 2;
                let uv_len = uv_w * (self.src_h / 2);
                let luma = self.data[sy * self.src_w + sx];
                let uv_idx = (sy / 2) * uv_w + (sx / 2);
                let (u, v) = if self.format == VideoFormat::I420 {
                    (self.data[y_len + uv_idx], self.data[y_len + uv_len + uv_idx])
                } else {
                    (self.data[y_len + uv_len + uv_idx], self.data[y_len + uv_idx])
                };
                yuv_to_rgb_bt601(luma, u, v)
            }
            VideoFormat::Yuy2 => {
                let pair_off = (sy * self.src_w + (sx & !1)) * 2;
                let luma = if sx & 1 == 0 {
                    self.data[pair_off]
                } else {
                    self.data[pair_off + 2]
                };
                yuv_to_rgb_bt601(luma, self.data[pair_off + 1], self.data[pair_off + 3])
            }
        }
    }
}

/// Limited-range BT.601 YUV->RGB conversion shared by software fallback and tests.
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) fn yuv_to_rgb_bt601(y: u8, u: u8, v: u8) -> [u8; 3] {
    let c = (i32::from(y) - 16).max(0);
    let d = i32::from(u) - 128;
    let e = i32::from(v) - 128;
    let r = (298 * c + 409 * e + 128) >> 8;
    let g = (298 * c - 100 * d - 208 * e + 128) >> 8;
    let b = (298 * c + 516 * d + 128) >> 8;
    [r.clamp(0, 255) as u8, g.clamp(0, 255) as u8, b.clamp(0, 255) as u8]
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Surface {
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// Byte stride between rows, always padded to a 4-byte boundary so Win32
    /// DIBs and OpenGL row uploads share the exact same layout.
    pub(crate) stride: usize,
    pub(crate) format: PixelFormat,
    pub(crate) pixels: Vec<u8>,
    pub(crate) dirty: DirtyRegion,
    pub(crate) overlay: Option<VideoOverlay>,
}

impl Surface {
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn byte_len(&self) -> usize {
        self.pixels.len()
    }

    /// Convert any native surface into packed `0x00RRGGBB` pixels matching
    /// `desktop_vbe_frame` bit-for-bit. Used by fallback paths and tests.
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn to_rgb32(&self) -> Vec<u32> {
        let mut out = vec![0u32; self.width * self.height];
        match &self.format {
            PixelFormat::Bgrx8888 => {
                for (y, dst) in out.chunks_exact_mut(self.width).enumerate() {
                    let row = &self.pixels[y * self.stride..y * self.stride + self.width * 4];
                    for (px, bgra) in dst.iter_mut().zip(row.chunks_exact(4)) {
                        *px = u32::from(bgra[2]) << 16
                            | u32::from(bgra[1]) << 8
                            | u32::from(bgra[0]);
                    }
                }
            }
            PixelFormat::Rgb565 => {
                for (y, dst) in out.chunks_exact_mut(self.width).enumerate() {
                    let row = &self.pixels[y * self.stride..y * self.stride + self.width * 2];
                    for (px, pair) in dst.iter_mut().zip(row.chunks_exact(2)) {
                        let val = u16::from_le_bytes([pair[0], pair[1]]);
                        let r5 = u32::from((val >> 11) & 0x1f);
                        let g6 = u32::from((val >> 5) & 0x3f);
                        let b5 = u32::from(val & 0x1f);
                        *px = ((r5 << 3) | (r5 >> 2)) << 16
                            | ((g6 << 2) | (g6 >> 4)) << 8
                            | ((b5 << 3) | (b5 >> 2));
                    }
                }
            }
            PixelFormat::Indexed8 { palette } => {
                for (y, dst) in out.chunks_exact_mut(self.width).enumerate() {
                    let row = &self.pixels[y * self.stride..y * self.stride + self.width];
                    for (px, &idx) in dst.iter_mut().zip(row) {
                        let [b, g, r, _] = palette[usize::from(idx)];
                        *px = u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
                    }
                }
            }
        }
        if let Some(ov) = self.overlay.as_ref() {
            self.composite_overlay_rgb32(ov, &mut out);
        }
        out
    }

    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    fn composite_overlay_rgb32(&self, ov: &VideoOverlay, out: &mut [u32]) {
        if !ov.is_valid() {
            return;
        }
        let x_end = ov.dst_x.saturating_add(ov.dst_w).min(self.width);
        let y_end = ov.dst_y.saturating_add(ov.dst_h).min(self.height);
        for dy in ov.dst_y..y_end {
            let sy = ((dy - ov.dst_y) * ov.src_h) / ov.dst_h;
            for dx in ov.dst_x..x_end {
                let sx = ((dx - ov.dst_x) * ov.src_w) / ov.dst_w;
                let [r, g, b] = ov.sample_rgb(sx, sy);
                out[dy * self.width + dx] = u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgrx8888_surface_to_rgb32_ignores_x_byte() {
        let surface = Surface {
            width: 2,
            height: 2,
            stride: 8,
            format: PixelFormat::Bgrx8888,
            pixels: vec![
                0x33, 0x22, 0x11, 0xff, 0x66, 0x55, 0x44, 0x00,
                0x99, 0x88, 0x77, 0xaa, 0xcc, 0xbb, 0xaa, 0x55,
            ],
            dirty: DirtyRegion::Full,
            overlay: None,
        };
        assert_eq!(
            surface.to_rgb32(),
            vec![0x112233, 0x445566, 0x778899, 0xaabbcc]
        );
    }

    #[test]
    fn rgb565_surface_to_rgb32_handles_padded_stride() {
        // Pure red (0xf800), pure green (0x07e0), pure blue (0x001f) with 2 bytes row padding.
        let mut pixels = Vec::new();
        pixels.extend(0xf800u16.to_le_bytes());
        pixels.extend(0x07e0u16.to_le_bytes());
        pixels.extend(0x001fu16.to_le_bytes());
        pixels.extend([0xee, 0xee]);
        let surface = Surface {
            width: 3,
            height: 1,
            stride: 8,
            format: PixelFormat::Rgb565,
            pixels,
            dirty: DirtyRegion::Rows { first: 0, count: 1 },
            overlay: None,
        };
        assert_eq!(surface.to_rgb32(), vec![0xff0000, 0x00ff00, 0x0000ff]);
    }

    #[test]
    fn indexed8_surface_to_rgb32_handles_padded_stride() {
        let mut palette = Box::new([[0u8; 4]; 256]);
        palette[1] = [0x33, 0x22, 0x11, 0];
        palette[2] = [0x99, 0x88, 0x77, 0];
        let surface = Surface {
            width: 3,
            height: 2,
            stride: 4,
            format: PixelFormat::Indexed8 { palette },
            pixels: vec![0, 1, 2, 0xff, 2, 1, 0, 0xee],
            dirty: DirtyRegion::None,
            overlay: None,
        };
        assert_eq!(
            surface.to_rgb32(),
            vec![0x000000, 0x112233, 0x778899, 0x778899, 0x112233, 0x000000]
        );
    }

    #[test]
    fn dirty_region_merge_combines_spans_and_respects_full_and_none() {
        use DirtyRegion::{Full, None, Rows};
        assert_eq!(None.merge(None), None);
        assert_eq!(None.merge(Rows { first: 4, count: 2 }), Rows { first: 4, count: 2 });
        assert_eq!(Rows { first: 4, count: 2 }.merge(None), Rows { first: 4, count: 2 });
        assert_eq!(
            Rows { first: 10, count: 0 }.merge(Rows { first: 3, count: 5 }),
            Rows { first: 3, count: 5 }
        );
        assert_eq!(
            Rows { first: 3, count: 5 }.merge(Rows { first: 10, count: 0 }),
            Rows { first: 3, count: 5 }
        );
        assert_eq!(
            Rows { first: 2, count: 3 }.merge(Rows { first: 10, count: 4 }),
            Rows { first: 2, count: 12 }
        );
        assert_eq!(
            Rows { first: 8, count: 4 }.merge(Rows { first: 4, count: 6 }),
            Rows { first: 4, count: 8 }
        );
        assert_eq!(Rows { first: 2, count: 3 }.merge(Full), Full);
        assert_eq!(Full.merge(Rows { first: 2, count: 3 }), Full);
        assert_eq!(Full.merge(None), Full);
        assert_eq!(None.merge(Full), Full);
    }

    #[test]
    fn yuv_bt601_and_overlay_compositing_cover_i420_yv12_and_yuy2() {
        // Known limited-range BT.601 endpoints.
        assert_eq!(yuv_to_rgb_bt601(16, 128, 128), [0, 0, 0]);
        assert_eq!(yuv_to_rgb_bt601(235, 128, 128), [255, 255, 255]);
        let red = yuv_to_rgb_bt601(81, 90, 240);
        assert!(red[0] > 240 && red[1] < 20 && red[2] < 20, "red={red:?}");
        let green = yuv_to_rgb_bt601(145, 54, 34);
        assert!(green[1] > 240 && green[0] < 20 && green[2] < 20, "green={green:?}");
        let blue = yuv_to_rgb_bt601(41, 240, 110);
        assert!(blue[2] > 240 && blue[0] < 20 && blue[1] < 20, "blue={blue:?}");

        // 2x2 solid red overlay in all three formats.
        let i420 = VideoOverlay {
            format: VideoFormat::I420,
            src_w: 2, src_h: 2, dst_x: 1, dst_y: 1, dst_w: 2, dst_h: 2,
            data: vec![81, 81, 81, 81, 90, 240],
            generation: 1,
        };
        let yv12 = VideoOverlay {
            format: VideoFormat::Yv12,
            data: vec![81, 81, 81, 81, 240, 90],
            ..i420.clone()
        };
        let yuy2 = VideoOverlay {
            format: VideoFormat::Yuy2,
            data: vec![81, 90, 81, 240, 81, 90, 81, 240],
            ..i420.clone()
        };
        let expected = u32::from(red[0]) << 16 | u32::from(red[1]) << 8 | u32::from(red[2]);
        for ov in [i420, yv12, yuy2] {
            let s = Surface {
                width: 4, height: 4, stride: 16,
                format: PixelFormat::Bgrx8888,
                pixels: vec![0; 64],
                dirty: DirtyRegion::None,
                overlay: Some(ov),
            };
            let rgb = s.to_rgb32();
            assert_eq!(rgb[0], 0);
            assert_eq!(rgb[1 * 4 + 1], expected);
            assert_eq!(rgb[2 * 4 + 2], expected);
            assert_eq!(rgb[3 * 4 + 3], 0);
        }
    }
}
