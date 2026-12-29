// SVGA video memory (4 MiB) behind the banked 64 KiB A0000h-AFFFFh window and
// the VBE 2.0 Linear Framebuffer aperture at LFB_BASE (0xE000_0000).
// Kept separate from ordinary guest RAM so switching to/from SVGA does not
// allocate or resize system RAM, and both execution backends embed this module.

pub const VRAM_BYTES: usize = 4 * 1024 * 1024;
pub const BANK_SIZE: usize = 0x10000;
pub const WINDOW_BASE: usize = 0xa0000;
pub const LFB_BASE: u32 = 0xe000_0000;

pub const OVERLAY_I420: u8 = 1;
pub const OVERLAY_YV12: u8 = 2;
pub const OVERLAY_YUY2: u8 = 3;

/// Transient host-only video overlay descriptor pointing into SVGA VRAM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoOverlaySpec {
    pub format: u8,
    pub src_w: u16,
    pub src_h: u16,
    pub src_offset: usize,
    pub dst_x: u16,
    pub dst_y: u16,
    pub dst_w: u16,
    pub dst_h: u16,
    pub generation: u64,
}

/// Byte size required for a packed/planar YUV overlay frame, or `None` if invalid.
pub fn overlay_byte_len(format: u8, src_w: usize, src_h: usize) -> Option<usize> {
    if src_w == 0 || src_h == 0 || !src_w.is_multiple_of(2) {
        return None;
    }
    match format {
        OVERLAY_I420 | OVERLAY_YV12 => {
            if !src_h.is_multiple_of(2) {
                return None;
            }
            let y = src_w.checked_mul(src_h)?;
            let uv = (src_w / 2).checked_mul(src_h / 2)?;
            y.checked_add(uv)?.checked_add(uv)
        }
        OVERLAY_YUY2 => src_w.checked_mul(src_h)?.checked_mul(2),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct OverlaySlot {
    spec: Option<VideoOverlaySpec>,
    next_gen: u64,
}

impl PartialEq for OverlaySlot {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for OverlaySlot {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SvgaVram {
    vram: Vec<u8>,
    bank: u16,
    banked: bool,
    lfb: bool,
    dirty: DirtyRange,
    overlay: OverlaySlot,
}

// Host-only dirty byte bounds `[start, end)`. Architectural equality ignores
// dirty tracking so backend comparisons see only guest-visible VRAM state.
struct DirtyRange(std::cell::Cell<(usize, usize)>);

impl DirtyRange {
    const CLEAN: (usize, usize) = (usize::MAX, 0);

    fn full(len: usize) -> Self {
        if len == 0 {
            Self(std::cell::Cell::new(Self::CLEAN))
        } else {
            Self(std::cell::Cell::new((0, len)))
        }
    }

    fn mark(&mut self, offset: usize, len: usize) {
        if len == 0 {
            return;
        }
        let end = offset.saturating_add(len);
        if end <= offset {
            return;
        }
        let slot = self.0.get_mut();
        if slot.0 == usize::MAX {
            *slot = (offset, end);
        } else {
            slot.0 = slot.0.min(offset);
            slot.1 = slot.1.max(end);
        }
    }

    fn get(&self) -> Option<(usize, usize)> {
        let (start, end) = self.0.get();
        (start != usize::MAX && end > start).then_some((start, end))
    }

    fn take(&self) -> Option<(usize, usize)> {
        let (start, end) = self.0.replace(Self::CLEAN);
        (start != usize::MAX && end > start).then_some((start, end))
    }
}

impl Clone for DirtyRange {
    fn clone(&self) -> Self {
        Self(std::cell::Cell::new(self.0.get()))
    }
}

impl PartialEq for DirtyRange {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for DirtyRange {}

impl std::fmt::Debug for DirtyRange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("DirtyRange").field(&self.get()).finish()
    }
}

impl Default for SvgaVram {
    fn default() -> Self {
        Self::new()
    }
}

impl SvgaVram {
    pub fn new() -> Self {
        Self {
            vram: vec![0; VRAM_BYTES],
            bank: 0,
            banked: true,
            lfb: true,
            dirty: DirtyRange::full(VRAM_BYTES),
            overlay: OverlaySlot::default(),
        }
    }

    pub(crate) fn from_parts(vram: Vec<u8>, bank: u16, banked: bool, lfb: bool) -> Self {
        let len = vram.len();
        Self {
            vram,
            bank,
            banked,
            lfb,
            dirty: DirtyRange::full(len),
            overlay: OverlaySlot::default(),
        }
    }

    pub fn clear(&mut self) {
        self.vram.fill(0);
        self.dirty.mark(0, self.vram.len());
        self.overlay.spec = None;
    }

    pub fn set_video_overlay(&mut self, mut spec: VideoOverlaySpec) -> bool {
        if spec.dst_w == 0 || spec.dst_h == 0 {
            return false;
        }
        let Some(len) = overlay_byte_len(spec.format, usize::from(spec.src_w), usize::from(spec.src_h)) else {
            return false;
        };
        if spec.src_offset.checked_add(len).is_none_or(|end| end > self.vram.len()) {
            return false;
        }
        self.overlay.next_gen = self.overlay.next_gen.wrapping_add(1).max(1);
        spec.generation = self.overlay.next_gen;
        self.overlay.spec = Some(spec);
        true
    }

    pub fn clear_video_overlay(&mut self) {
        self.overlay.spec = None;
    }

    pub fn video_overlay(&self) -> Option<VideoOverlaySpec> {
        self.overlay.spec
    }

    pub fn video_overlay_generation(&self) -> u64 {
        self.overlay.spec.map_or(0, |s| s.generation)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.vram
    }

    pub fn bytes_mut(&mut self) -> &mut [u8] {
        self.dirty.mark(0, self.vram.len());
        &mut self.vram
    }

    pub fn mark_dirty(&mut self, offset: usize, len: usize) {
        if len == 0 || offset >= self.vram.len() {
            return;
        }
        let clamped = len.min(self.vram.len() - offset);
        self.dirty.mark(offset, clamped);
    }

    pub fn write_slice_mut(&mut self, offset: usize, len: usize) -> Option<&mut [u8]> {
        let end = offset.checked_add(len)?;
        let slice = self.vram.get_mut(offset..end)?;
        self.dirty.mark(offset, len);
        Some(slice)
    }

    pub fn copy_within(&mut self, src: std::ops::Range<usize>, dst: usize) -> bool {
        if src.start > src.end || src.end > self.vram.len() {
            return false;
        }
        let len = src.end - src.start;
        if dst.checked_add(len).is_none_or(|end| end > self.vram.len()) {
            return false;
        }
        self.vram.copy_within(src, dst);
        self.dirty.mark(dst, len);
        true
    }

    pub fn dirty_range(&self) -> Option<(usize, usize)> {
        self.dirty.get()
    }

    pub fn take_dirty_range(&self) -> Option<(usize, usize)> {
        self.dirty.take()
    }

    pub fn dirty_rows_for_range(
        range: (usize, usize),
        sy: usize,
        pitch: usize,
        height: usize,
    ) -> Option<(usize, usize)> {
        if pitch == 0 || height == 0 || range.1 <= range.0 {
            return None;
        }
        let vis_start = sy.checked_mul(pitch)?;
        let vis_len = height.checked_mul(pitch)?;
        let vis_end = vis_start.checked_add(vis_len)?;
        let start = range.0.max(vis_start);
        let end = range.1.min(vis_end);
        if end <= start {
            return None;
        }
        let first = (start - vis_start) / pitch;
        let last = (end - 1 - vis_start) / pitch;
        Some((first, last - first + 1))
    }

    pub fn take_dirty_rows(&self, sy: usize, pitch: usize, height: usize) -> Option<(usize, usize)> {
        let range = self.dirty.take()?;
        Self::dirty_rows_for_range(range, sy, pitch, height)
    }

    pub fn bank(&self) -> u16 {
        self.bank
    }

    pub fn set_bank(&mut self, bank: u16) {
        self.bank = bank;
    }

    pub fn banked(&self) -> bool {
        self.banked
    }

    pub fn set_banked(&mut self, on: bool) {
        self.banked = on;
    }

    pub fn lfb(&self) -> bool {
        self.lfb
    }

    pub fn set_lfb(&mut self, on: bool) {
        self.lfb = on;
    }

    pub fn window_offset(&self, index: usize) -> Option<usize> {
        if self.banked && (WINDOW_BASE..WINDOW_BASE + BANK_SIZE).contains(&index) {
            Some((usize::from(self.bank) << 16) + (index - WINDOW_BASE))
        } else {
            None
        }
    }

    pub fn lfb_offset(&self, bus: u32) -> Option<usize> {
        if !self.lfb {
            return None;
        }
        let off = bus.checked_sub(LFB_BASE)? as usize;
        (off < self.vram.len()).then_some(off)
    }

    pub fn lfb_span(&self, bus: u32, bytes: usize) -> Option<usize> {
        if !self.lfb {
            return None;
        }
        let off = bus.checked_sub(LFB_BASE)? as usize;
        (off.checked_add(bytes)? <= self.vram.len()).then_some(off)
    }

    pub fn read_at(&self, offset: usize) -> u8 {
        self.vram.get(offset).copied().unwrap_or(0xff)
    }

    pub fn write_at(&mut self, offset: usize, value: u8) {
        if let Some(slot) = self.vram.get_mut(offset) {
            *slot = value;
            self.dirty.mark(offset, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_range_tracks_writes_and_ignores_eq() {
        let mut a = SvgaVram::new();
        assert_eq!(a.dirty_range(), Some((0, VRAM_BYTES)));
        assert_eq!(a.take_dirty_range(), Some((0, VRAM_BYTES)));
        assert_eq!(a.dirty_range(), None);

        a.write_at(120, 0x55);
        a.write_at(100, 0xaa);
        assert_eq!(a.dirty_range(), Some((100, 121)));
        let mut b = a.clone();
        assert_eq!(a.take_dirty_range(), Some((100, 121)));
        assert_eq!(b.dirty_range(), Some((100, 121)));
        // Equality ignores host dirty-range tracking.
        assert_eq!(a, b);

        a.write_slice_mut(4096, 16).unwrap().fill(0x77);
        assert_eq!(a.take_dirty_range(), Some((4096, 4112)));
        assert!(a.copy_within(4096..4112, 8192));
        assert_eq!(a.take_dirty_range(), Some((8192, 8208)));
        assert!(!a.copy_within(0..16, VRAM_BYTES));
        assert_eq!(a.dirty_range(), None);

        let _ = b.bytes_mut();
        assert_eq!(b.take_dirty_range(), Some((0, VRAM_BYTES)));
    }

    #[test]
    fn dirty_rows_maps_byte_spans_to_visible_rows() {
        assert_eq!(SvgaVram::dirty_rows_for_range((100, 101), 0, 800, 480), Some((0, 1)));
        assert_eq!(SvgaVram::dirty_rows_for_range((799, 800), 0, 800, 480), Some((0, 1)));
        assert_eq!(SvgaVram::dirty_rows_for_range((799, 801), 0, 800, 480), Some((0, 2)));
        assert_eq!(SvgaVram::dirty_rows_for_range((5 * 800, 7 * 800), 5, 800, 480), Some((0, 2)));
        assert_eq!(SvgaVram::dirty_rows_for_range((4 * 800, 5 * 800), 5, 800, 480), None);
        assert_eq!(SvgaVram::dirty_rows_for_range((500 * 800, 505 * 800), 5, 800, 480), None);
        assert_eq!(SvgaVram::dirty_rows_for_range((0, 10), 0, 0, 480), None);
        assert_eq!(SvgaVram::dirty_rows_for_range((0, 10), 0, 800, 0), None);
    }

    #[test]
    fn video_overlay_validates_bounds_bumps_generation_and_ignores_eq() {
        let mut a = SvgaVram::new();
        let b = a.clone();
        assert_eq!(overlay_byte_len(OVERLAY_I420, 4, 4), Some(24));
        assert_eq!(overlay_byte_len(OVERLAY_YV12, 4, 4), Some(24));
        assert_eq!(overlay_byte_len(OVERLAY_YUY2, 4, 4), Some(32));
        assert_eq!(overlay_byte_len(OVERLAY_I420, 3, 4), None);
        assert_eq!(overlay_byte_len(OVERLAY_I420, 4, 3), None);
        assert_eq!(overlay_byte_len(99, 4, 4), None);

        let spec = VideoOverlaySpec {
            format: OVERLAY_I420,
            src_w: 4,
            src_h: 4,
            src_offset: 1024,
            dst_x: 10,
            dst_y: 20,
            dst_w: 40,
            dst_h: 40,
            generation: 0,
        };
        assert!(a.set_video_overlay(spec));
        assert_eq!(a.video_overlay_generation(), 1);
        assert_eq!(a, b);
        assert!(a.set_video_overlay(spec));
        assert_eq!(a.video_overlay_generation(), 2);

        // Out-of-bounds VRAM offset rejected without clobbering active overlay.
        let mut bad = spec;
        bad.src_offset = VRAM_BYTES - 8;
        assert!(!a.set_video_overlay(bad));
        assert_eq!(a.video_overlay_generation(), 2);

        a.clear();
        assert!(a.video_overlay().is_none());
        assert_eq!(a.video_overlay_generation(), 0);
    }
}
