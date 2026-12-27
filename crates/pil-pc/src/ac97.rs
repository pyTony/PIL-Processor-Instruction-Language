//! Intel 82801AA AC'97 playback subset. Fixed PCI interrupt routing to IRQ10.
use crate::{
    ports::{pic::Pair, PIT_HZ},
    Ram,
};
// Internal I/O offsets 0x000..0x0ff are the codec BAR. 0x100..0x13f
// are the bus master BAR. Each 16-byte stream bank has BDBAR at 0,
// CIV/LVI at 4/5, status at 6, PICB at 8, PIV at 10 and control at 11.
const RATE: u32 = 48000;
const HALT: u8 = 1;
const LAST: u8 = 2;
const LVBCI: u8 = 4;
const BCIS: u8 = 8;
const FIFO: u8 = 16;

#[derive(Clone, Debug)]
pub struct Audio {
    command: u32,
    bars: [u32; 2],
    mixer: [u16; 64],
    global: u32,
    streams: [[u8; 16]; 3],
    addr: u32,
    ioc: bool,
    asserted: bool,
    prev: Option<u64>,
    phase: u64,
    pcm: Vec<i16>,
}
fn codec() -> [u16; 64] {
    let mut m = [0; 64];
    m[1] = 0x8000;
    m[12] = 0x8808;
    m[0x26 / 2] = 15;
    m[0x2c / 2] = RATE as u16;
    m[62] = 0x5049;
    m[63] = 0x4c01;
    m
}
fn reset_stream() -> [u8; 16] {
    let mut r = [0; 16];
    r[6] = HALT;
    r[10] = 1;
    r
}
impl Default for Audio {
    fn default() -> Self {
        Self {
            command: 1,
            bars: [0xd800, 0xdc00],
            mixer: codec(),
            global: 2,
            streams: [reset_stream(); 3],
            addr: 0,
            ioc: false,
            asserted: false,
            prev: None,
            phase: 0,
            pcm: vec![],
        }
    }
}
impl Audio {
    pub(super) fn config(&self, r: u8) -> u32 {
        match r {
            0 | 0x2c => 0x24158086,
            4 => self.command,
            8 => 0x04010002,
            0x10 => self.bars[0] | 1,
            0x14 => self.bars[1] | 1,
            0x3c => 0x10a,
            _ => 0,
        }
    }
    pub(super) fn configure(&mut self, r: u8, v: u32) {
        match r {
            4 => self.command = v & 5,
            0x10 => self.bars[0] = v & !255,
            0x14 => self.bars[1] = v & !63,
            _ => (),
        }
    }
    pub(crate) fn decode(&self, port: u16) -> Option<usize> {
        if self.command & 1 == 0 {
            return None;
        }
        for (i, &base) in self.bars.iter().enumerate() {
            if base >= 0x400 && base <= 65535 {
                let off = u32::from(port).wrapping_sub(base);
                if off < if i == 0 { 256 } else { 64 } {
                    return Some(i * 256 + off as usize);
                }
            }
        }
        None
    }
    fn pending(&self) -> bool {
        // Match completion, last-buffer and FIFO flags to their enable bits.
        let s = self.streams[1];
        s[6] & ((s[11] & 4) | ((s[11] & 16) >> 1) | ((s[11] & 8) << 1)) != 0
    }
    pub fn irq_asserted(&self) -> bool {
        self.asserted
    }
    pub(crate) fn save_state<W: std::io::Write>(&self, w: &mut pil_cpu::savestate::Writer<W>) -> Result<(), String> {
        w.write_u32(self.command)?;
        for &b in &self.bars { w.write_u32(b)?; }
        for &m in &self.mixer { w.write_u16(m)?; }
        w.write_u32(self.global)?;
        for s in &self.streams { w.write_raw(s)?; }
        w.write_u32(self.addr)?;
        w.write_bool(self.ioc)?;
        w.write_bool(self.asserted)?;
        w.write_opt_u64(self.prev)?;
        w.write_u64(self.phase)
    }
    pub(crate) fn load_state<R: std::io::Read>(r: &mut pil_cpu::savestate::Reader<R>) -> Result<Self, String> {
        let command = r.read_u32()?;
        let bars = [r.read_u32()?, r.read_u32()?];
        let mut mixer = [0u16; 64];
        for slot in &mut mixer { *slot = r.read_u16()?; }
        let global = r.read_u32()?;
        let mut streams = [[0u8; 16]; 3];
        for s in &mut streams { r.read_raw(s)?; }
        Ok(Self {
            command,
            bars,
            mixer,
            global,
            streams,
            addr: r.read_u32()?,
            ioc: r.read_bool()?,
            asserted: r.read_bool()?,
            prev: r.read_opt_u64()?,
            phase: r.read_u64()?,
            pcm: Vec::new(),
        })
    }
    fn irq(&mut self, pic: &mut Pair) {
        let high = self.pending();
        if high && !self.asserted {
            pic.raise_slave(2)
        }
        self.asserted = high;
    }
    fn read(&self, o: usize) -> u8 {
        match o {
            0..=127 => (self.mixer[o / 2] >> ((o & 1) * 8)) as u8,
            128..=255 => 255,
            0x100..=0x12b => self.streams[(o - 256) / 16][o & 15],
            0x12c..=0x12f => self.global.to_le_bytes()[o & 3],
            0x130 => {
                if self.pending() {
                    0x40
                } else {
                    0
                }
            }
            0x131 => u8::from(self.global & 2 != 0),
            _ => 0,
        }
    }
    fn write(&mut self, o: usize, v: u8) {
        match o {
            0 | 1 => self.mixer = codec(),
            2..=0x1d | 0x20..=0x23 | 0x27 => {
                let reg = &mut self.mixer[o / 2];
                let shift = (o & 1) * 8;
                *reg = (*reg & !(255 << shift)) | (u16::from(v) << shift);
                if o <= 3 || o == 0x18 || o == 0x19 {
                    *reg &= 0x9f1f;
                }
            }
            0x100..=0x12b => {
                let n = (o - 256) / 16;
                let r = &mut self.streams[n];
                match o & 15 {
                    i @ 0..=3 => r[i] = if i == 0 { v & !7 } else { v },
                    5 => {
                        r[5] = v & 31;
                        if r[6] & LAST != 0 && r[4] != r[5] {
                            r[4] = r[10];
                            r[10] = (r[4] + 1) & 31;
                            r[6] &= !LAST;
                            if r[11] & 1 != 0 {
                                r[6] &= !HALT
                            }
                        }
                    }
                    6 => r[6] &= !(v & (LVBCI | BCIS | FIFO)),
                    11 => {
                        if v & 2 != 0 {
                            *r = reset_stream();
                            if n == 1 {
                                self.phase = 0;
                                self.pcm.clear()
                            }
                        } else {
                            r[11] = v & 0x1d;
                            if v & 1 == 0 {
                                r[6] |= HALT
                            } else if n == 1 && r[6] & LAST == 0 {
                                r[6] &= !HALT
                            }
                        }
                    }
                    _ => (),
                }
            }
            0x12c => {
                self.global = u32::from(v & 3);
                if v & 2 == 0 {
                    self.mixer = codec();
                    self.streams = [reset_stream(); 3];
                    self.phase = 0;
                    self.pcm.clear()
                }
            }
            _ => (),
        }
    }
    pub(crate) fn io(
        &mut self,
        offset: usize,
        width: u8,
        input: bool,
        eax: &mut u32,
        pic: &mut Pair,
    ) {
        for i in 0..usize::from(width) {
            let o = offset + i;
            if o / 256 != offset / 256 {
                break;
            }
            let shift = i * 8;
            if input {
                *eax = (*eax & !(255 << shift)) | (u32::from(self.read(o)) << shift)
            } else {
                self.write(o, (*eax >> shift) as u8)
            }
        }
        self.irq(pic)
    }
    pub fn dma_active(&self) -> bool {
        self.command & 4 != 0 && self.global & 2 != 0 && self.streams[1][6] & HALT == 0
    }
    pub fn take_pcm(&mut self) -> Vec<i16> {
        std::mem::take(&mut self.pcm)
    }
    pub fn tick(&mut self, now: Option<u64>, ram: &Ram, pic: &mut Pair) {
        let elapsed = match now {
            Some(t) => t.saturating_sub(self.prev.replace(t).unwrap_or(t)),
            None => PIT_HZ as u64 / 1000,
        };
        if self.command & 4 == 0 || self.global & 2 == 0 || self.streams[1][6] & HALT != 0 {
            return;
        }
        let hz = u64::from(PIT_HZ);
        self.phase += elapsed.min(hz / 4) * u64::from(RATE);
        let frames = self.phase / hz;
        self.phase %= hz;
        if self.play(ram, frames).is_none() {
            self.streams[1][6] |= HALT | FIFO;
        }
        self.irq(pic)
    }
    fn play(&mut self, ram: &Ram, frames: u64) -> Option<()> {
        let byte = |a| ram.load_physical_byte(a).ok();
        let word = |a: u32| Some(i16::from_le_bytes([byte(a)?, byte(a.checked_add(1)?)?]));
        let s = &mut self.streams[1];
        // PICB counts individual 16-bit samples, including both channels.
        let mut count = u16::from_le_bytes([s[8], s[9]]);
        let mut stereo = [0i32; 2];
        if frames == 0 {
            return Some(());
        }
        let master = self.mixer[1];
        let pcm = self.mixer[12];
        let gain = |shift: u32| {
            if (master | pcm) & 0x8000 != 0 {
                return 0.;
            }
            let steps = ((master >> shift) & 31) + ((pcm >> shift) & 31);
            10f32.powf((8. - f32::from(steps)) * 0.075)
        };
        let (left, right) = (gain(8), gain(0));
        for _ in 0..frames {
            for (channel, sample) in stereo.iter_mut().enumerate() {
                if count == 0 {
                    let b = u32::from_le_bytes(s[..4].try_into().ok()?)
                        .checked_add(u32::from(s[4]) * 8)?;
                    b.checked_add(7)?;
                    self.addr =
                        u32::from_le_bytes([byte(b)?, byte(b + 1)?, byte(b + 2)?, byte(b + 3)?])
                            & !1;
                    count = word(b + 4)? as u16;
                    self.ioc = byte(b + 7)? & 128 != 0;
                    if count == 0 {
                        return None;
                    }
                }
                *sample = i32::from(word(self.addr)?);
                if self.addr == u32::MAX - 1 && count > 1 {
                    return None;
                }
                self.addr = self.addr.wrapping_add(2);
                count -= 1;
                if count == 0 {
                    if self.ioc {
                        s[6] |= BCIS
                    }
                    if s[4] == s[5] {
                        s[6] |= HALT | LAST | LVBCI;
                        if channel == 0 {
                            stereo[1] = 0;
                        }
                        break;
                    }
                    s[4] = s[10];
                    s[10] = (s[4] + 1) & 31;
                }
            }
            if self.pcm.len() < RATE as usize / 4 {
                let mixed = ((stereo[0] as f32 * left + stereo[1] as f32 * right) * 0.5) as i16;
                self.pcm.push(mixed);
            }
            if s[6] & HALT != 0 {
                break;
            }
        }
        s[8..10].copy_from_slice(&count.to_le_bytes());
        Some(())
    }
}
