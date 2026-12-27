// SVGA video memory (4 MiB) behind the banked 64 KiB A0000h-AFFFFh window and
// the VBE 2.0 Linear Framebuffer aperture at LFB_BASE (0xE000_0000).
// Kept separate from ordinary guest RAM so switching to/from SVGA does not
// allocate or resize system RAM, and both execution backends embed this module.

pub const VRAM_BYTES: usize = 4 * 1024 * 1024;
pub const BANK_SIZE: usize = 0x10000;
pub const WINDOW_BASE: usize = 0xa0000;
pub const LFB_BASE: u32 = 0xe000_0000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SvgaVram {
    vram: Vec<u8>,
    bank: u16,
    banked: bool,
    lfb: bool,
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
        }
    }

    pub(crate) fn from_parts(vram: Vec<u8>, bank: u16, banked: bool, lfb: bool) -> Self {
        Self { vram, bank, banked, lfb }
    }

    pub fn clear(&mut self) {
        self.vram.fill(0);
    }

    pub fn bytes(&self) -> &[u8] {
        &self.vram
    }

    pub fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.vram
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
        }
    }
}
