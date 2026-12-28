//! PCI bus zero. Both firmware and mechanism #1 use the same functions.
//! The synthetic VGA ID avoids binding drivers for hardware we do not emulate.
use crate::Machine;
use pil_cpu::svga_vram::{LFB_BASE, VRAM_BYTES};
const VGA_ID: u32 = 0x5049_fffe;
// Vendor capability on the synthetic VGA function. No new
// device, BAR, interrupt, host access or mutable save-state fields.
const DINE_CAP: u32 = 0x40;
const DINE_ABI: u32 = (1 << 16) | 2; // major.minor
const DINE_FEATURES: u32 = 3; // display query and indexed fill

// The guest explicitly requests a snapshot with a single aligned dword.
// This transient reply is invalid after reset or restore. Never serialize
// it as an authorization to access VRAM.
#[derive(Clone, Debug, Default)]
struct DisplayReply([u32; 7]);

impl DisplayReply {
    fn query(request: u32, vga: &crate::vga::Vga) -> Self {
        let tag = request & 0xffff_0000;
        if tag == 0 || request as u16 != 0x0101 {
            return Self([tag | 3, 0, 0, 0, 0, 0, 0]);
        }
        let epoch = vga.mode_sets;
        let mut words = [tag | 2, u32::from(vga.display.mode), 0, 0, 0,
                         epoch as u32, (epoch >> 32) as u32];
        if let Some(m) = vga.vbe.active {
            let pair = |lo: u16, hi: u16| u32::from(lo) | (u32::from(hi) << 16);
            words[0] = tag | 1;
            words[1] = pair(m.mode, u16::from(m.bpp)) | (u32::from(m.linear) << 24);
            words[2] = pair(m.width, m.height);
            words[3] = u32::from(m.bytes_per_scanline);
            words[4] = pair(m.display_start_x, m.display_start_y);
        }
        Self(words)
    }
}

// A fill consumes one query and three fresh arguments. Validate everything
// before taking mutable VRAM, which also invalidates the displayed frame.
fn fill_indexed<F>(p: &mut Machine<F>, tag: u32, args: [Option<u32>; 3]) -> u32 {
    let [Some(origin), Some(size), Some(color)] = args else { return 3 };
    let snapshot = DisplayReply::query(tag | 0x0101, &p.vga);
    if tag == 0 || color > 255 || snapshot.0[0] != (tag | 1)
        || p.speaker.pci.reply.0 != snapshot.0 || p.speaker.pci.command & 2 == 0
    {
        return 3;
    }
    let Some(m) = p.vga.vbe.active else { return 3 };
    if m.format != crate::vga::PixelFormat::Indexed8 || m.bpp != 8 {
        return 3;
    }
    let unpack = |v: u32| ((v & 65535) as usize, (v >> 16) as usize);
    let (x, y) = unpack(origin);
    let (w, h) = unpack(size);
    let pitch = usize::from(m.bytes_per_scanline);
    let left = usize::from(m.display_start_x);
    let top = usize::from(m.display_start_y);
    let width = usize::from(m.width);
    let height = usize::from(m.height);
    let Some(vram) = p.ram.svga() else { return 3 };
    // Bounding whole rows by division keeps offsets safe on 32-bit hosts too.
    if w == 0 || h == 0 || x + w > width || y + h > height
        || pitch == 0 || pitch < left + width || top + height > vram.bytes().len() / pitch
    {
        return 3;
    }
    let svga = p.ram.svga_mut().unwrap();
    for row in top + y..top + y + h {
        let start = row * pitch + left + x;
        svga.write_slice_mut(start, w).unwrap().fill(color as u8);
    }
    4
}

const IDE_ID: u32 = 0x7010_8086;
const BAR_MASK: u32 = !(VRAM_BYTES as u32 - 1);
const IDE: u16 = 1 << 3;
const VGA: u16 = 2 << 3;
const AUDIO: u16 = 4 << 3;
const NIC: u16 = 3 << 3;

#[derive(Clone, Debug)]
pub struct Bus {
    pub audio: crate::ac97::Audio,
    address: u32,
    command: u16,
    ide_command: u16,
    ide_tim0: Option<u16>,
    ide_tim1: Option<u16>,
    ide_sidetim: u8,
    base: u32,
    probing: bool,
    reply: DisplayReply,
    fill: [Option<u32>; 3],
}
impl Default for Bus {
    fn default() -> Self {
        Self {
            audio: Default::default(),
            address: 0,
            command: 3,
            ide_command: 1,
            ide_tim0: None,
            ide_tim1: None,
            ide_sidetim: 0,
            base: LFB_BASE,
            probing: false,
            reply: DisplayReply::default(),
            fill: [None; 3],
        }
    }
}
impl Bus {
    pub fn framebuffer(&self) -> u32 {
        self.base
    }
    pub(crate) fn save_state<W: std::io::Write>(&self, w: &mut pil_cpu::savestate::Writer<W>) -> Result<(), String> {
        self.audio.save_state(w)?;
        w.write_u32(self.address)?;
        w.write_u16(self.command)?;
        w.write_u16(self.ide_command)?;
        w.write_opt_u16(self.ide_tim0)?;
        w.write_opt_u16(self.ide_tim1)?;
        w.write_u8(self.ide_sidetim)?;
        w.write_u32(self.base)?;
        w.write_bool(self.probing)
    }
    pub(crate) fn load_state<R: std::io::Read>(r: &mut pil_cpu::savestate::Reader<R>) -> Result<Self, String> {
        Ok(Self {
            audio: crate::ac97::Audio::load_state(r)?,
            address: r.read_u32()?,
            command: r.read_u16()?,
            ide_command: r.read_u16()?,
            ide_tim0: r.read_opt_u16()?,
            ide_tim1: r.read_opt_u16()?,
            ide_sidetim: r.read_u8()?,
            base: r.read_u32()?,
            probing: r.read_bool()?,
            reply: DisplayReply::default(),
            fill: [None; 3],
        })
    }
    fn ide(&self, reg: u8, has_fixed: bool, has_cdrom: bool) -> u32 {
        match reg {
            0 | 0x2c => IDE_ID,
            4 => self.ide_command.into(),
            // Mass storage / IDE, ProgIf 00h: Intel 82371SB PIIX3 IDE with
            // primary and secondary fixed in legacy compatibility mode
            // (1F0h/3F6h/IRQ14, 170h/376h/IRQ15), PIO-only (BAR4 = 0, no DMA).
            8 => 0x0101_0001,
            0x3c => 0xff, // compatibility mode uses ISA IRQ14/IRQ15 directly
            0x40 => {
                let t0 = self.ide_tim0.unwrap_or(if has_fixed { 0x8000 } else { 0 });
                let t1 = self.ide_tim1.unwrap_or(if has_cdrom { 0x8000 } else { 0 });
                u32::from(t0) | (u32::from(t1) << 16)
            }
            0x44 => u32::from(self.ide_sidetim),
            _ => 0,
        }
    }
    fn video(&self, reg: u8) -> u32 {
        match reg {
            0 | 0x2c => VGA_ID,
            4 => u32::from(self.command) | (1 << 20), // Status.Capabilities List
            8 => 0x0300_0001,
            0x10 => (if self.probing { BAR_MASK } else { self.base }) | 8,
            0x34 => DINE_CAP,
            0x3c => 0xff, // no interrupt pin
            0x40 => 0x003c_0009, // vendor-specific, end of chain, 60 bytes
            0x44 => u32::from_le_bytes(*b"DINE"),
            0x48 => DINE_ABI,
            0x4c => DINE_FEATURES,
            0x54..=0x6c => self.reply.0[usize::from((reg - 0x54) / 4)],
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
        IDE if p.disks.fixed().is_some() || p.disks.cdrom.is_some() => p
            .speaker
            .pci
            .ide(reg, p.disks.fixed().is_some(), p.disks.cdrom.is_some()),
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
    } else if bdf == IDE && (p.disks.fixed().is_some() || p.disks.cdrom.is_some()) {
        let has_fixed = p.disks.fixed().is_some();
        let has_cdrom = p.disks.cdrom.is_some();
        let bus = &mut p.speaker.pci;
        let shift = (offset & 3) * 8;
        let bits = mask(width) << shift;
        let merged = (bus.ide(reg, has_fixed, has_cdrom) & !bits) | ((value << shift) & bits);
        match reg {
            4 => bus.ide_command = merged as u16 & 1,
            0x40 => {
                if bits & 0xffff != 0 {
                    bus.ide_tim0 = Some(merged as u16);
                }
                if bits & 0xffff_0000 != 0 {
                    bus.ide_tim1 = Some((merged >> 16) as u16);
                }
            }
            0x44 => {
                if bits & 0xff != 0 {
                    bus.ide_sidetim = merged as u8;
                }
            }
            _ => {}
        }
    } else if bdf == NIC {
        if let Some(mut nic) = p.nic.take() {
            nic.write_config(
                (u32::from(NIC) << 8) | u32::from(reg),
                0xcfc + u16::from(offset & 3),
                width,
                value & mask(width),
            );
            nic.sync_pic_lower(&mut p.speaker.pic, p.speaker.pci.audio.irq_asserted());
            nic.sync_mmio(&mut p.ram);
            p.nic = Some(nic);
        }
    } else if bdf == VGA {
        if width == 4 && matches!(offset, 0x70 | 0x74 | 0x78) {
            p.speaker.pci.fill[usize::from((offset - 0x70) / 4)] = Some(value);
            return;
        }
        if offset == 0x50 && width == 4 {
            let args = std::mem::take(&mut p.speaker.pci.fill);
            p.speaker.pci.reply = if value as u16 == 0x0102 {
                let tag = value & 0xffff_0000;
                let status = fill_indexed(p, tag, args);
                DisplayReply([tag | status, 0, 0, 0, 0, 0, 0])
            } else {
                DisplayReply::query(value, &p.vga)
            };
            return;
        }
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
