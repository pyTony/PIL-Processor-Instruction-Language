//! PCI bus zero. Both firmware and mechanism #1 use the same functions.
//! The synthetic VGA ID avoids binding drivers for hardware we do not emulate.
use crate::Machine;
use pil_cpu::svga_vram::{LFB_BASE, VRAM_BYTES};
const VGA_ID: u32 = 0x5049_fffe;
const BAR_MASK: u32 = !(VRAM_BYTES as u32 - 1);
const VGA: u16 = 2 << 3;
const AUDIO: u16 = 4 << 3;
const NIC: u16 = 3 << 3;

#[derive(Clone, Debug)]
pub struct Bus {
    pub audio: crate::ac97::Audio,
    address: u32,
    command: u16,
    base: u32,
    probing: bool,
}
impl Default for Bus {
    fn default() -> Self {
        Self {
            audio: Default::default(),
            address: 0,
            command: 3,
            base: LFB_BASE,
            probing: false,
        }
    }
}
impl Bus {
    pub fn framebuffer(&self) -> u32 {
        self.base
    }
    fn video(&self, reg: u8) -> u32 {
        match reg {
            0 | 0x2c => VGA_ID,
            4 => self.command.into(),
            8 => 0x0300_0001,
            0x10 => (if self.probing { BAR_MASK } else { self.base }) | 8,
            0x3c => 0xff, // no interrupt pin
            _ => 0,
        }
    }
}
pub(crate) fn bridge(reg: u8) -> u32 {
    match reg {
        0 => 0x1237_8086,
        4 => 6,
        8 => 0x0600_0002,
        _ => 0,
    }
}
fn mask(width: u8) -> u32 {
    match width {
        1 => 255,
        2 => 65535,
        _ => u32::MAX,
    }
}

pub fn read<F>(p: &Machine<F>, bdf: u16, offset: u8, width: u8) -> u32 {
    let reg = offset & 0xfc;
    let value = match bdf {
        0 => bridge(reg),
        AUDIO => p.speaker.pci.audio.config(reg),
        VGA => p.speaker.pci.video(reg),
        NIC => p
            .nic
            .as_ref()
            .map_or(u32::MAX, |nic| nic.pci_config_read_dword(0, 3, 0, reg)),
        _ => u32::MAX,
    };
    let result = (value >> ((offset & 3) * 8)) & mask(width);
    if bdf == NIC {
        if let Some(nic) = &p.nic {
            nic.trace_pci_read(offset, width, result);
        }
    }
    result
}

pub fn write<F>(p: &mut Machine<F>, bdf: u16, offset: u8, width: u8, value: u32) {
    let reg = offset & 0xfc;
    if bdf == AUDIO {
        let audio = &mut p.speaker.pci.audio;
        let shift = (offset & 3) * 8;
        let bits = mask(width) << shift;
        audio.configure(reg, (audio.config(reg) & !bits) | ((value << shift) & bits));
    } else if bdf == NIC {
        if let Some(nic) = p.nic.as_mut() {
            nic.write_config(
                (u32::from(NIC) << 8) | u32::from(reg),
                0xcfc + u16::from(offset & 3),
                width,
                value & mask(width),
            );
        }
    } else if bdf == VGA {
        let bus = &mut p.speaker.pci;
        let shift = (offset & 3) * 8;
        let bits = mask(width) << shift;
        let merged = (bus.video(reg) & !bits) | ((value << shift) & bits);
        match reg {
            4 => bus.command = merged as u16 & 3,
            0x10 => {
                bus.probing = merged & BAR_MASK == BAR_MASK;
                // Keep guest RAM and the internal planar alias out of the BAR.
                let base = merged & BAR_MASK;
                if (0x4000_0000..0xf000_0000).contains(&base) {
                    bus.base = base;
                }
            }
            _ => return,
        }
        p.ram.map_lfb((bus.command & 2 != 0).then_some(bus.base));
    }
}

pub(crate) fn transfer<F>(p: &mut Machine<F>, port: u16, width: u8, input: bool) {
    let addr = p.speaker.pci.address;
    let eax = p.cpu.regs[0];
    let bdf = (addr >> 8) as u16;
    let offset = (addr as u8 & 0xfc) | (port as u8 & 3);
    let select = port == 0xcf8 && width == 4;
    let valid = port >= 0xcfc && addr >> 31 != 0 && port % u16::from(width) == 0;
    if input {
        let value = if select {
            addr
        } else if valid {
            read(p, bdf, offset, width)
        } else {
            u32::MAX
        };
        p.cpu.regs[0] = (eax & !mask(width)) | (value & mask(width));
    } else if select {
        p.speaker.pci.address = eax & 0x80ff_fffc;
    } else if valid {
        write(p, bdf, offset, width, eax);
    }
}
