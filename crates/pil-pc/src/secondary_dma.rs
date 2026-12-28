//! AT secondary 8237 register interface. Channel 4 cascades the primary
//! controller. No peripheral currently drives DREQ on channels 5 through 7.

#[derive(Clone, Debug, Default)]
pub(super) struct SecondaryDma {
    // Interleaved current address and count, in words. Without a transfer
    // these always match the programmed base values.
    registers: [u16; 8],
    high: bool,
    requests: u8,
    enabled: u8,
}

impl SecondaryDma {
    pub(super) fn cycle(&mut self, port: u16, input: bool, value: u8) -> u8 {
        match port {
            0xc0..=0xce => {
                let reg = &mut self.registers[usize::from((port - 0xc0) / 2)];
                let shift = if self.high { 8 } else { 0 };
                self.high = !self.high;
                if input {
                    return (*reg >> shift) as u8;
                }
                *reg = (*reg & !(0xff << shift)) | (u16::from(value) << shift);
            }
            // No terminal counts to clear. Software requests persist until
            // cleared by the guest, independently of the mask.
            0xd0 if input => return self.requests << 4,
            0xde if input => return !self.enabled & 15,
            _ if input => return 0xff,
            0xd2 | 0xd4 => {
                let bit = 1 << (value & 3);
                let set = value & 4 != 0;
                if port == 0xd2 {
                    if set { self.requests |= bit; } else { self.requests &= !bit; }
                } else if set {
                    self.enabled &= !bit;
                } else {
                    self.enabled |= bit;
                }
            }
            0xd8 => self.high = false,
            0xda => {
                self.high = false;
                self.requests = 0;
                self.enabled = 0;
            }
            0xdc => self.enabled = 15,
            0xde => self.enabled = !value & 15,
            // Command and mode writes have no transfer engine to configure.
            _ => {}
        }
        0
    }
    pub(crate) fn save_state<W: std::io::Write>(&self, w: &mut pil_cpu::savestate::Writer<W>) -> Result<(), String> {
        for &r in &self.registers { w.write_u16(r)?; }
        w.write_bool(self.high)?;
        w.write_u8(self.requests)?;
        w.write_u8(self.enabled)
    }
    pub(crate) fn load_state<R: std::io::Read>(r: &mut pil_cpu::savestate::Reader<R>) -> Result<Self, String> {
        let mut registers = [0u16; 8];
        for slot in &mut registers { *slot = r.read_u16()?; }
        Ok(Self { registers, high: r.read_bool()?, requests: r.read_u8()?, enabled: r.read_u8()? })
    }
}
