//! Native-format scanout surfaces, lock-minimal frame mailbox, and recycled
//! pixel-buffer pool shared between display producers and host presenters
//! (GDI, X11, and OpenGL 2D/video/3D). Keeps zero dependency on CPU/PC/DOS
//! internals.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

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
    /// Only replace magenta desktop pixels. GDI draws the real cursor over the key.
    KeyedI420,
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
            Self::KeyedI420 => 0x81,
            Self::Yv12 => 2,
            Self::Yuy2 => 3,
        }
    }

    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn from_tag(tag: u8) -> Option<Self> {
        match tag {
            1 => Some(Self::I420),
            0x81 => Some(Self::KeyedI420),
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
            VideoFormat::I420 | VideoFormat::KeyedI420 | VideoFormat::Yv12 => {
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
            VideoFormat::I420 | VideoFormat::KeyedI420 | VideoFormat::Yv12 => {
                let y_len = self.src_w * self.src_h;
                let uv_w = self.src_w / 2;
                let uv_len = uv_w * (self.src_h / 2);
                let luma = self.data[sy * self.src_w + sx];
                let uv_idx = (sy / 2) * uv_w + (sx / 2);
                let (u, v) = if self.format != VideoFormat::Yv12 {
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

    /// Number of rows marked dirty in this surface, clamped to `self.height`.
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn dirty_row_count(&self) -> usize {
        match self.dirty {
            DirtyRegion::None => 0,
            DirtyRegion::Full => self.height,
            DirtyRegion::Rows { first, count } => {
                if first >= self.height {
                    0
                } else {
                    count.min(self.height - first)
                }
            }
        }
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
                if ov.format == VideoFormat::KeyedI420 && out[dy * self.width + dx] != 0xff00ff {
                    continue;
                }
                let sx = ((dx - ov.dst_x) * ov.src_w) / ov.dst_w;
                let [r, g, b] = ov.sample_rgb(sx, sy);
                out[dy * self.width + dx] = u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
            }
        }
    }
}

/// Identifies a surface layout and VRAM viewport origin so recycled buffers
/// can perform dirty-row-only snapshots safely across frames.
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SurfaceKey {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) stride: usize,
    pub(crate) format_tag: u8,
    pub(crate) origin_x: usize,
    pub(crate) origin_y: usize,
    pub(crate) source_stride: usize,
}

/// Frame carried through the non-blocking producer->presenter mailbox.
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) enum MailboxFrame {
    Rgb32 {
        width: i32,
        height: i32,
        pixels: Vec<u32>,
        dirty: bool,
    },
    Surface {
        surface: Surface,
        key: Option<SurfaceKey>,
        seq: u64,
    },
}

impl MailboxFrame {
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn dims(&self) -> (i32, i32) {
        match self {
            Self::Rgb32 { width, height, .. } => (*width, *height),
            Self::Surface { surface, .. } => (surface.width as i32, surface.height as i32),
        }
    }

    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn clear_dirty(&mut self) {
        match self {
            Self::Rgb32 { dirty, .. } => *dirty = false,
            Self::Surface { surface, .. } => surface.dirty = DirtyRegion::None,
        }
    }

    /// Preserve any un-uploaded dirty span from `prev` when `self` replaces it.
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn merge_dirty_from(&mut self, prev: &Self) {
        match (prev, self) {
            (
                Self::Surface { surface: a, .. },
                Self::Surface { surface: b, .. },
            ) => {
                if a.width == b.width
                    && a.height == b.height
                    && a.stride == b.stride
                    && a.format.tag() == b.format.tag()
                {
                    b.dirty = a.dirty.merge(b.dirty);
                } else {
                    b.dirty = DirtyRegion::Full;
                }
            }
            (Self::Rgb32 { .. }, Self::Surface { surface: b, .. }) => {
                b.dirty = DirtyRegion::Full;
            }
            (_, Self::Rgb32 { dirty, .. }) => {
                *dirty = true;
            }
        }
    }
}

/// Presenter-thread timing and frame-drop counters for one reporting interval.
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PresentSnapshot {
    pub(crate) presented_frames: u64,
    pub(crate) dropped_frames: u64,
    pub(crate) present_time: Duration,
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
#[derive(Default)]
struct PresentStats {
    presented_frames: AtomicU64,
    dropped_frames: AtomicU64,
    present_ns: AtomicU64,
}

impl PresentStats {
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    fn record_present(&self, elapsed: Duration) {
        self.presented_frames.fetch_add(1, Ordering::Relaxed);
        let ns = elapsed.as_nanos().min(u128::from(u64::MAX)) as u64;
        self.present_ns.fetch_add(ns, Ordering::Relaxed);
    }

    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    fn record_drop(&self) {
        self.dropped_frames.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    fn take(&self) -> PresentSnapshot {
        PresentSnapshot {
            presented_frames: self.presented_frames.swap(0, Ordering::AcqRel),
            dropped_frames: self.dropped_frames.swap(0, Ordering::AcqRel),
            present_time: Duration::from_nanos(self.present_ns.swap(0, Ordering::AcqRel)),
        }
    }
}

/// Recycled pixel buffer paired with the row range that must be refreshed from
/// guest VRAM to bring the buffer up to date with the current frame.
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
#[derive(Debug)]
pub(crate) struct RecycledSurfaceBuffer {
    pub(crate) pixels: Vec<u8>,
    pub(crate) copy_dirty: DirtyRegion,
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
struct RecycledBytes {
    pixels: Vec<u8>,
    key: Option<SurfaceKey>,
    seq: u64,
}

const MAX_RECYCLED_BUFFERS: usize = 2;
const MAX_RECYCLED_BYTES: usize = 16 * 1024 * 1024;
const HISTORY_LEN: usize = 8;

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
struct MailboxInner {
    pending: Option<MailboxFrame>,
    recycled_bytes: Vec<RecycledBytes>,
    recycled_rgb: Vec<Vec<u32>>,
    seq: u64,
    history: [Option<(u64, Option<SurfaceKey>, DirtyRegion)>; HISTORY_LEN],
    redraw: bool,
    clear_borders: bool,
    stop: bool,
}

impl MailboxInner {
    fn new() -> Self {
        Self {
            pending: None,
            recycled_bytes: Vec::with_capacity(MAX_RECYCLED_BUFFERS),
            recycled_rgb: Vec::with_capacity(MAX_RECYCLED_BUFFERS),
            seq: 0,
            history: [None; HISTORY_LEN],
            redraw: false,
            clear_borders: false,
            stop: false,
        }
    }

    fn recycle_into(&mut self, frame: MailboxFrame, drop_bytes: &mut Vec<Vec<u8>>, drop_rgb: &mut Vec<Vec<u32>>) {
        match frame {
            MailboxFrame::Surface { surface, key, seq } => {
                let pixels = surface.pixels;
                if pixels.capacity() == 0 || pixels.capacity() > MAX_RECYCLED_BYTES {
                    drop_bytes.push(pixels);
                    return;
                }
                if self.recycled_bytes.len() >= MAX_RECYCLED_BUFFERS {
                    // Evict the oldest entry so the freshest snapshot stays pooled.
                    let evicted = self.recycled_bytes.remove(0);
                    drop_bytes.push(evicted.pixels);
                }
                self.recycled_bytes.push(RecycledBytes { pixels, key, seq });
            }
            MailboxFrame::Rgb32 { pixels, .. } => {
                if pixels.capacity() == 0 || pixels.capacity() * 4 > MAX_RECYCLED_BYTES {
                    drop_rgb.push(pixels);
                    return;
                }
                if self.recycled_rgb.len() >= MAX_RECYCLED_BUFFERS {
                    drop_rgb.push(self.recycled_rgb.remove(0));
                }
                self.recycled_rgb.push(pixels);
            }
        }
    }

    fn compute_copy_dirty(
        &self,
        entry_key: Option<SurfaceKey>,
        entry_seq: u64,
        entry_len: usize,
        key: SurfaceKey,
        new_dirty: DirtyRegion,
        total_bytes: usize,
        force_full: bool,
    ) -> DirtyRegion {
        if force_full || entry_key != Some(key) || entry_len != total_bytes || entry_seq == 0 {
            return DirtyRegion::Full;
        }
        if self.seq < entry_seq || self.seq - entry_seq > HISTORY_LEN as u64 {
            return DirtyRegion::Full;
        }
        let mut copy = new_dirty;
        for s in (entry_seq + 1)..=self.seq {
            match self.history[(s as usize) & (HISTORY_LEN - 1)] {
                Some((hist_seq, Some(hist_key), hist_dirty))
                    if hist_seq == s && hist_key == key =>
                {
                    copy = copy.merge(hist_dirty);
                    if copy == DirtyRegion::Full {
                        return DirtyRegion::Full;
                    }
                }
                _ => return DirtyRegion::Full,
            }
        }
        copy
    }
}

/// Non-blocking single-slot frame mailbox with drop-frame overwrite semantics,
/// dirty-region merging, and recycled pixel buffers. Lock hold time is limited
/// to pointer moves; VRAM snapshots and GPU/GDI/X11 presentation run lock-free.
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) struct FrameMailbox {
    inner: Mutex<MailboxInner>,
    wake: Condvar,
    dims: AtomicU64,
    stats: PresentStats,
}

impl FrameMailbox {
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn new() -> Self {
        Self {
            inner: Mutex::new(MailboxInner::new()),
            wake: Condvar::new(),
            dims: AtomicU64::new(0),
            stats: PresentStats::default(),
        }
    }

    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn dims(&self) -> Option<(i32, i32)> {
        let packed = self.dims.load(Ordering::Acquire);
        if packed == 0 {
            return None;
        }
        Some(((packed >> 32) as u32 as i32, (packed & 0xffff_ffff) as u32 as i32))
    }

    /// Borrow a recycled surface buffer (if any) and report which rows must be
    /// copied from guest VRAM to bring it up to date.
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn take_surface_buffer(
        &self,
        key: SurfaceKey,
        new_dirty: DirtyRegion,
        total_bytes: usize,
        force_full: bool,
    ) -> RecycledSurfaceBuffer {
        let Ok(mut inner) = self.inner.lock() else {
            return RecycledSurfaceBuffer {
                pixels: Vec::new(),
                copy_dirty: DirtyRegion::Full,
            };
        };
        let picked = inner
            .recycled_bytes
            .iter()
            .rposition(|b| b.key == Some(key) && b.pixels.len() == total_bytes)
            .or_else(|| inner.recycled_bytes.len().checked_sub(1));
        let Some(idx) = picked else {
            return RecycledSurfaceBuffer {
                pixels: Vec::new(),
                copy_dirty: DirtyRegion::Full,
            };
        };
        let entry = inner.recycled_bytes.remove(idx);
        let copy_dirty = inner.compute_copy_dirty(
            entry.key,
            entry.seq,
            entry.pixels.len(),
            key,
            new_dirty,
            total_bytes,
            force_full,
        );
        RecycledSurfaceBuffer {
            pixels: entry.pixels,
            copy_dirty,
        }
    }

    /// Borrow a recycled RGB32 pixel buffer if one is available.
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn take_rgb_buffer(&self) -> Vec<u32> {
        self.inner
            .lock()
            .ok()
            .and_then(|mut inner| inner.recycled_rgb.pop())
            .unwrap_or_default()
    }

    /// Submit a new frame without waiting on the presenter. If an unpresented
    /// frame is still pending, it is dropped, its dirty region is merged into
    /// `incoming`, and its pixel buffer is returned to the pool.
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn submit(&self, mut incoming: MailboxFrame) {
        let (w, h) = incoming.dims();
        if w > 0 && h > 0 {
            let packed = (u64::from(w as u32) << 32) | u64::from(h as u32);
            self.dims.store(packed, Ordering::Release);
        }
        let mut drop_bytes = Vec::new();
        let mut drop_rgb = Vec::new();
        if let Ok(mut inner) = self.inner.lock() {
            let seq = inner.seq.wrapping_add(1).max(1);
            inner.seq = seq;
            let (hist_key, hist_dirty) = match &mut incoming {
                MailboxFrame::Surface { surface, key, seq: slot_seq } => {
                    *slot_seq = seq;
                    (*key, surface.dirty)
                }
                MailboxFrame::Rgb32 { .. } => (None, DirtyRegion::Full),
            };
            inner.history[(seq as usize) & (HISTORY_LEN - 1)] = Some((seq, hist_key, hist_dirty));
            if let Some(old) = inner.pending.take() {
                self.stats.record_drop();
                incoming.merge_dirty_from(&old);
                inner.recycle_into(old, &mut drop_bytes, &mut drop_rgb);
            }
            inner.pending = Some(incoming);
        }
        // Any evicted buffers are freed outside the lock.
        drop(drop_bytes);
        drop(drop_rgb);
        self.wake.notify_one();
    }

    /// Non-blocking poll of the pending frame (used by Win32 `WM_PAINT`).
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    pub(crate) fn take_pending(&self) -> Option<MailboxFrame> {
        self.inner.lock().ok().and_then(|mut inner| inner.pending.take())
    }

    /// Replace the presenter-owned active frame with `incoming`, merging any
    /// un-cleared dirty region from the previous active frame and recycling the
    /// displaced buffer back to the pool.
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn swap_active(&self, active: &mut Option<MailboxFrame>, mut incoming: MailboxFrame) {
        if let Some(prev) = active.as_ref() {
            incoming.merge_dirty_from(prev);
        }
        if let Some(old) = active.replace(incoming) {
            self.recycle_frame(old);
        }
    }

    /// Return a retired frame's pixel buffer to the pool; frees overflow outside
    /// the mutex.
    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn recycle_frame(&self, frame: MailboxFrame) {
        let mut drop_bytes = Vec::new();
        let mut drop_rgb = Vec::new();
        if let Ok(mut inner) = self.inner.lock() {
            inner.recycle_into(frame, &mut drop_bytes, &mut drop_rgb);
        }
        drop(drop_bytes);
        drop(drop_rgb);
    }

    /// Request a presenter redraw (e.g. Expose, resize, menu or scaling change).
    #[cfg_attr(not(any(all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn request_redraw(&self, clear_borders: bool) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.redraw = true;
            inner.clear_borders |= clear_borders;
        }
        self.wake.notify_one();
    }

    /// Wait until a new frame, redraw request, or stop signal arrives.
    /// Returns `None` once `stop()` has been called.
    #[cfg_attr(not(any(all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn wait_work(&self) -> Option<(Option<MailboxFrame>, bool)> {
        let Ok(mut inner) = self.inner.lock() else {
            return None;
        };
        while !inner.stop && inner.pending.is_none() && !inner.redraw {
            let Ok(next) = self.wake.wait(inner) else {
                return None;
            };
            inner = next;
        }
        if inner.stop {
            return None;
        }
        let frame = inner.pending.take();
        let clear_borders = inner.clear_borders;
        inner.redraw = false;
        inner.clear_borders = false;
        Some((frame, clear_borders))
    }

    /// Signal the presenter thread to exit.
    #[cfg_attr(not(any(all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn stop(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.stop = true;
        }
        self.wake.notify_all();
    }

    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn record_present(&self, elapsed: Duration) {
        self.stats.record_present(elapsed);
    }

    #[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
    pub(crate) fn take_stats(&self) -> PresentSnapshot {
        self.stats.take()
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

    #[test]
    fn keyed_video_preserves_the_guest_cursor_and_restores_video_after_motion() {
        let video = VideoOverlay {
            format: VideoFormat::from_tag(0x81).unwrap(),
            src_w: 2, src_h: 2, dst_x: 1, dst_y: 0, dst_w: 2, dst_h: 2,
            data: vec![81, 81, 81, 81, 90, 240], generation: 1,
        };
        let mut s = Surface {
            width: 3, height: 2, stride: 12, format: PixelFormat::Bgrx8888,
            pixels: [255, 0, 255, 0].repeat(6), dirty: DirtyRegion::Full,
            overlay: Some(video),
        };
        let red = s.to_rgb32()[1];
        assert_eq!(red, 0xff0000);
        s.pixels[4..8].fill(0);
        s.pixels[8..12].fill(255);
        assert_eq!(&s.to_rgb32()[..3], &[0xff00ff, 0, 0xffffff]);
        s.pixels[4..8].copy_from_slice(&[255, 0, 255, 0]);
        assert_eq!(s.to_rgb32()[1], red);
        s.format = PixelFormat::Rgb565;
        s.stride = 6;
        s.pixels = [0x1f, 0xf8].repeat(6);
        s.pixels[4..6].fill(0);
        assert_eq!(&s.to_rgb32()[..3], &[0xff00ff, red, 0]);
    }

    #[test]
    fn dirty_row_count_handles_all_regions_and_clamping() {
        let make = |dirty| Surface {
            width: 4,
            height: 10,
            stride: 16,
            format: PixelFormat::Bgrx8888,
            pixels: vec![0; 160],
            dirty,
            overlay: None,
        };
        assert_eq!(make(DirtyRegion::None).dirty_row_count(), 0);
        assert_eq!(make(DirtyRegion::Full).dirty_row_count(), 10);
        assert_eq!(make(DirtyRegion::Rows { first: 2, count: 4 }).dirty_row_count(), 4);
        assert_eq!(make(DirtyRegion::Rows { first: 8, count: 5 }).dirty_row_count(), 2);
        assert_eq!(make(DirtyRegion::Rows { first: 10, count: 3 }).dirty_row_count(), 0);
    }

    #[test]
    fn mailbox_merges_dropped_dirty_regions_and_recycles_buffers() {
        let mb = FrameMailbox::new();
        let key = SurfaceKey {
            width: 4,
            height: 10,
            stride: 16,
            format_tag: PixelFormat::Bgrx8888.tag(),
            origin_x: 0,
            origin_y: 0,
            source_stride: 16,
        };
        let make = |pixels: Vec<u8>, dirty| MailboxFrame::Surface {
            surface: Surface {
                width: 4,
                height: 10,
                stride: 16,
                format: PixelFormat::Bgrx8888,
                pixels,
                dirty,
                overlay: None,
            },
            key: Some(key),
            seq: 0,
        };

        // Submit frame 1, then overwrite with frame 2 before presenter takes it.
        mb.submit(make(vec![1; 160], DirtyRegion::Rows { first: 2, count: 2 }));
        assert_eq!(mb.dims(), Some((4, 10)));
        mb.submit(make(vec![2; 160], DirtyRegion::Rows { first: 6, count: 2 }));

        // Dropping frame 1 should have incremented dropped_frames, merged dirty
        // rows [2..8), and pooled frame 1's buffer.
        let stats = mb.take_stats();
        assert_eq!(stats.dropped_frames, 1);

        let mut active = None;
        let pending = mb.take_pending().unwrap();
        mb.swap_active(&mut active, pending);
        match active.as_ref().unwrap() {
            MailboxFrame::Surface { surface, .. } => {
                assert_eq!(surface.dirty, DirtyRegion::Rows { first: 2, count: 6 });
            }
            _ => panic!("expected surface"),
        }
        active.as_mut().unwrap().clear_dirty();

        // Borrowing a recycled buffer for frame 3 should reuse frame 1's Vec
        // and only require copying frame 2's dirty rows [6..8) merged with
        // frame 3's dirty rows [7..9) -> [6..9).
        let recycled = mb.take_surface_buffer(
            key,
            DirtyRegion::Rows { first: 7, count: 2 },
            160,
            false,
        );
        assert!(recycled.pixels.capacity() >= 160);
        assert_eq!(recycled.copy_dirty, DirtyRegion::Rows { first: 6, count: 3 });

        // Different key or force_full requires a full copy even if buffer is recycled.
        mb.swap_active(&mut active, make(vec![3; 160], DirtyRegion::Rows { first: 0, count: 1 }));
        let mut other_key = key;
        other_key.origin_y = 1;
        let rec_other = mb.take_surface_buffer(other_key, DirtyRegion::None, 160, false);
        assert_eq!(rec_other.copy_dirty, DirtyRegion::Full);
    }

    #[test]
    fn mailbox_intervening_rgb32_invalidates_surface_copy_history() {
        let mb = FrameMailbox::new();
        let key = SurfaceKey {
            width: 2,
            height: 4,
            stride: 8,
            format_tag: PixelFormat::Bgrx8888.tag(),
            origin_x: 0,
            origin_y: 0,
            source_stride: 8,
        };
        mb.submit(MailboxFrame::Surface {
            surface: Surface {
                width: 2,
                height: 4,
                stride: 8,
                format: PixelFormat::Bgrx8888,
                pixels: vec![0; 32],
                dirty: DirtyRegion::Full,
                overlay: None,
            },
            key: Some(key),
            seq: 0,
        });
        let first = mb.take_pending().unwrap();
        mb.recycle_frame(first);
        mb.submit(MailboxFrame::Rgb32 {
            width: 2,
            height: 4,
            pixels: vec![0; 8],
            dirty: true,
        });
        let rec = mb.take_surface_buffer(key, DirtyRegion::Rows { first: 1, count: 1 }, 32, false);
        assert_eq!(rec.copy_dirty, DirtyRegion::Full);
    }

    #[test]
    fn mailbox_async_presenter_drops_without_blocking_producer() {
        use std::sync::{mpsc, Arc};
        use std::thread;
        const TIMEOUT: Duration = Duration::from_secs(10);
        let mb = Arc::new(FrameMailbox::new());
        let rx = Arc::clone(&mb);
        let (taken, first) = mpsc::channel();
        let (resume, gate) = mpsc::channel();
        let (done, presented) = mpsc::channel();
        let worker = thread::spawn(move || {
            let mut active = None;
            while let Some((incoming, _clear)) = rx.wait_work() {
                let frame = incoming.expect("expected a submitted frame");
                let initial = active.is_none();
                rx.swap_active(&mut active, frame);
                if initial {
                    taken.send(()).unwrap();
                    gate.recv_timeout(TIMEOUT).expect("producer did not finish the burst");
                }
                let Some(MailboxFrame::Rgb32 { pixels, .. }) = &active else {
                    panic!("expected an RGB frame");
                };
                rx.record_present(Duration::from_millis(2));
                done.send(pixels[0]).unwrap();
            }
        });
        let submit = |i: u32| {
            let mut pixels = mb.take_rgb_buffer();
            pixels.clear();
            pixels.resize(16, i);
            mb.submit(MailboxFrame::Rgb32 {
                width: 4,
                height: 4,
                pixels,
                dirty: true,
            });
        };
        // Hold frame 0 in the presenter. The producer must finish the burst
        // without waiting for it, leaving only frame 49 in the pending slot.
        submit(0);
        first.recv_timeout(TIMEOUT).expect("presenter did not take frame 0");
        for i in 1..50 {
            submit(i);
        }
        resume.send(()).unwrap();
        let first_id = presented.recv_timeout(TIMEOUT);
        let last_id = presented.recv_timeout(TIMEOUT);
        mb.stop();
        worker.join().unwrap();
        assert_eq!(first_id.unwrap(), 0);
        assert_eq!(last_id.unwrap(), 49);
        let stats = mb.take_stats();
        assert_eq!(stats.presented_frames, 2);
        assert_eq!(stats.dropped_frames, 48);
        assert_eq!(stats.present_time, Duration::from_millis(4));
    }
}
