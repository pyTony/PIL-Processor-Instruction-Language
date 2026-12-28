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
        out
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
}
