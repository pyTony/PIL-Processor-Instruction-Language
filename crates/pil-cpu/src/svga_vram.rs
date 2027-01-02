// SVGA video memory (4 MiB) behind the banked 64 KiB A0000h-AFFFFh window and
// the VBE 2.0 Linear Framebuffer aperture at LFB_BASE (0xE000_0000).
// Kept separate from ordinary guest RAM so switching to/from SVGA does not
// allocate or resize system RAM, and both execution backends embed this module.

pub const VRAM_BYTES: usize = 4 * 1024 * 1024;
pub const BANK_SIZE: usize = 0x10000;
pub const WINDOW_BASE: usize = 0xa0000;
pub const LFB_BASE: u32 = 0xe000_0000;

pub const OVERLAY_I420: u8 = 1;
/// I420 restricted to RGB FF00FF destination pixels (software cursor exclusion).
pub const OVERLAY_KEYED_I420: u8 = 0x81;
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
        OVERLAY_I420 | OVERLAY_KEYED_I420 | OVERLAY_YV12 => {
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
    dirty: DirtyTrack,
    overlay: OverlaySlot,
}

const DIRTY_PAGE_SHIFT: usize = 12;
const DIRTY_PAGE_SIZE: usize = 1 << DIRTY_PAGE_SHIFT;
const DIRTY_PAGES: usize = VRAM_BYTES / DIRTY_PAGE_SIZE;
const DIRTY_WORDS: usize = DIRTY_PAGES / 64;

#[derive(Clone, Copy)]
struct DirtyState {
    start: usize,
    end: usize,
    pages: [u64; DIRTY_WORDS],
}

impl DirtyState {
    const CLEAN: Self = Self {
        start: usize::MAX,
        end: 0,
        pages: [0; DIRTY_WORDS],
    };
}

fn set_page_bits(pages: &mut [u64; DIRTY_WORDS], first: usize, last: usize) {
    if first >= DIRTY_PAGES {
        return;
    }
    let last = last.min(DIRTY_PAGES - 1);
    if first > last {
        return;
    }
    let w0 = first / 64;
    let w1 = last / 64;
    let lo = u64::MAX << (first & 63);
    let hi = u64::MAX >> (63 - (last & 63));
    if w0 == w1 {
        pages[w0] |= lo & hi;
    } else {
        pages[w0] |= lo;
        for word in &mut pages[(w0 + 1)..w1] {
            *word = u64::MAX;
        }
        pages[w1] |= hi;
    }
}

fn masked_word(word: u64, w: usize, w0: usize, w1: usize, first: usize, last: usize) -> u64 {
    let mut mask = u64::MAX;
    if w == w0 {
        mask &= u64::MAX << (first & 63);
    }
    if w == w1 {
        mask &= u64::MAX >> (63 - (last & 63));
    }
    word & mask
}

// Host-only dirty byte bounds `[start, end)` plus a 4 KiB page bitmap for
// ignoring off-screen VRAM writes (e.g. video overlays at 0x300000) and
// separating disjoint dirty row bands. Architectural equality ignores dirty
// tracking so backend comparisons see only guest-visible VRAM state.
struct DirtyTrack(std::cell::Cell<DirtyState>);

impl DirtyTrack {
    fn full(len: usize) -> Self {
        let mut state = DirtyState::CLEAN;
        if len > 0 {
            state.start = 0;
            state.end = len;
            set_page_bits(&mut state.pages, 0, (len - 1) >> DIRTY_PAGE_SHIFT);
        }
        Self(std::cell::Cell::new(state))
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
        if slot.start == usize::MAX {
            slot.start = offset;
            slot.end = end;
        } else {
            slot.start = slot.start.min(offset);
            slot.end = slot.end.max(end);
        }
        if offset < VRAM_BYTES {
            let first = offset >> DIRTY_PAGE_SHIFT;
            let last = (end.min(VRAM_BYTES) - 1) >> DIRTY_PAGE_SHIFT;
            set_page_bits(&mut slot.pages, first, last);
        }
    }

    fn get(&self) -> Option<(usize, usize)> {
        let state = self.0.get();
        (state.start != usize::MAX && state.end > state.start).then_some((state.start, state.end))
    }

    fn take(&self) -> Option<(usize, usize)> {
        let state = self.take_state();
        (state.start != usize::MAX && state.end > state.start).then_some((state.start, state.end))
    }

    fn take_state(&self) -> DirtyState {
        self.0.replace(DirtyState::CLEAN)
    }
}

impl Clone for DirtyTrack {
    fn clone(&self) -> Self {
        Self(std::cell::Cell::new(self.0.get()))
    }
}

impl PartialEq for DirtyTrack {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for DirtyTrack {}

impl std::fmt::Debug for DirtyTrack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("DirtyTrack").field(&self.get()).finish()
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
            dirty: DirtyTrack::full(VRAM_BYTES),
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
            dirty: DirtyTrack::full(len),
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
        let state = self.dirty.take_state();
        if pitch == 0 || height == 0 || state.start == usize::MAX || state.end <= state.start {
            return None;
        }
        let vis_start = sy.checked_mul(pitch)?;
        let vis_len = height.checked_mul(pitch)?;
        let vis_end = vis_start.checked_add(vis_len)?;
        if vis_end > VRAM_BYTES {
            return Self::dirty_rows_for_range((state.start, state.end), sy, pitch, height);
        }
        let first_vis_page = vis_start >> DIRTY_PAGE_SHIFT;
        let last_vis_page = (vis_end - 1) >> DIRTY_PAGE_SHIFT;
        let w0 = first_vis_page / 64;
        let w1 = last_vis_page / 64;
        let mut lo_page = None;
        let mut hi_page = None;
        for w in w0..=w1 {
            let bits = masked_word(state.pages[w], w, w0, w1, first_vis_page, last_vis_page);
            if bits != 0 {
                if lo_page.is_none() {
                    lo_page = Some(w * 64 + bits.trailing_zeros() as usize);
                }
                hi_page = Some(w * 64 + (63 - bits.leading_zeros() as usize));
            }
        }
        let (lo_page, hi_page) = (lo_page?, hi_page?);
        let start = (lo_page << DIRTY_PAGE_SHIFT).max(vis_start).max(state.start);
        let end = ((hi_page + 1) << DIRTY_PAGE_SHIFT).min(vis_end).min(state.end);
        Self::dirty_rows_for_range((start, end), sy, pitch, height)
    }

    pub fn take_dirty_row_spans(&self, sy: usize, pitch: usize, height: usize) -> Vec<(usize, usize)> {
        let state = self.dirty.take_state();
        if pitch == 0 || height == 0 || state.start == usize::MAX || state.end <= state.start {
            return Vec::new();
        }
        let (Some(vis_start), Some(vis_len)) = (sy.checked_mul(pitch), height.checked_mul(pitch)) else {
            return Vec::new();
        };
        let Some(vis_end) = vis_start.checked_add(vis_len) else {
            return Vec::new();
        };
        if vis_end > VRAM_BYTES {
            return Self::dirty_rows_for_range((state.start, state.end), sy, pitch, height)
                .into_iter()
                .collect();
        }
        let first_vis_page = vis_start >> DIRTY_PAGE_SHIFT;
        let last_vis_page = (vis_end - 1) >> DIRTY_PAGE_SHIFT;
        let w0 = first_vis_page / 64;
        let w1 = last_vis_page / 64;
        let mut spans: Vec<(usize, usize)> = Vec::new();
        let mut active: Option<(usize, usize)> = None;
        let push_run = |spans: &mut Vec<(usize, usize)>, run_start: usize, run_end: usize| {
            let start = (run_start << DIRTY_PAGE_SHIFT).max(vis_start).max(state.start);
            let end = ((run_end + 1) << DIRTY_PAGE_SHIFT).min(vis_end).min(state.end);
            if let Some((r0, rc)) = Self::dirty_rows_for_range((start, end), sy, pitch, height) {
                if let Some(last) = spans.last_mut() {
                    if r0 <= last.0 + last.1 {
                        last.1 = (r0 + rc).max(last.0 + last.1) - last.0;
                        return;
                    }
                }
                spans.push((r0, rc));
            }
        };
        for w in w0..=w1 {
            let mut bits = masked_word(state.pages[w], w, w0, w1, first_vis_page, last_vis_page);
            while bits != 0 {
                let bit = bits.trailing_zeros() as usize;
                let page = w * 64 + bit;
                bits &= bits - 1;
                match active {
                    Some((run_start, run_end)) if page == run_end + 1 => {
                        active = Some((run_start, page));
                    }
                    Some((run_start, run_end)) => {
                        push_run(&mut spans, run_start, run_end);
                        active = Some((page, page));
                    }
                    None => active = Some((page, page)),
                }
            }
        }
        if let Some((run_start, run_end)) = active {
            push_run(&mut spans, run_start, run_end);
        }
        spans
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

    #[test]
    fn offscreen_overlay_write_does_not_expand_visible_dirty_rows() {
        let mut vram = SvgaVram::new();
        let _ = vram.take_dirty_range();
        // 1024x768x32: pitch = 4096 (one 4 KiB page per row). Visible VRAM is 0..3 MiB.
        vram.write_slice_mut(20 * 4096, 16).unwrap().fill(0x11);
        vram.write_slice_mut(0x30_0000, 90 * 1024).unwrap().fill(0x22);
        assert_eq!(vram.take_dirty_rows(0, 4096, 768), Some((20, 1)));

        // Overlay-only write past visible VRAM yields no dirty visible rows.
        vram.write_slice_mut(0x30_0000, 90 * 1024).unwrap().fill(0x33);
        assert_eq!(vram.take_dirty_rows(0, 4096, 768), None);
    }

    #[test]
    fn take_dirty_row_spans_separates_disjoint_bands_and_coalesces_adjacent() {
        let mut vram = SvgaVram::new();
        let _ = vram.take_dirty_range();
        vram.write_slice_mut(5 * 4096, 16).unwrap().fill(0xaa);
        vram.write_slice_mut(750 * 4096, 16).unwrap().fill(0xbb);
        assert_eq!(vram.take_dirty_row_spans(0, 4096, 768), vec![(5, 1), (750, 1)]);

        vram.write_slice_mut(10 * 4096, 16).unwrap().fill(0xcc);
        vram.write_slice_mut(11 * 4096, 16).unwrap().fill(0xdd);
        assert_eq!(vram.take_dirty_row_spans(0, 4096, 768), vec![(10, 2)]);
    }
}
