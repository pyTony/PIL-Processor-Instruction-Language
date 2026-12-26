//! PCI BIOS 2.10 installation, search and configuration services.
use pil_pc::{pci, Machine};

/// PCI interrupt routing table in unused, paragraph-aligned BIOS ROM.
/// Each entry describes a motherboard function (the NIC may be absent).
/// The chipset has no programmable PIRQ router: each INTA# uses its fixed
/// boot IRQ. The Fxh link convention describes a directly wired IRQ.
const PIR_ADDRESS: u32 = 0xfc000;
pub(super) const PIR_ROUTES: [(u8, u8); 2] = [(3 << 3, pil_pc::rtl8139::DEFAULT_IRQ_LINE), (4 << 3, 10)];

pub(super) fn install_routing_rom(ram: &mut pil_cpu::Ram) -> Result<(), String> {
    let mut table = [0u8; 32 + 16 * PIR_ROUTES.len()];
    let len = table.len() as u16;
    table[..4].copy_from_slice(b"$PIR");
    table[4..6].copy_from_slice(&0x0100u16.to_le_bytes());
    table[6..8].copy_from_slice(&len.to_le_bytes());
    // Router identity and miniport data are zero: no PCI router to program.
    let mut exclusive = 0u16;
    for (i, (devfn, irq)) in PIR_ROUTES.into_iter().enumerate() {
        let mask = 1u16 << irq;
        exclusive |= mask;
        let off = 32 + i * 16;
        table[off + 1] = devfn;
        table[off + 2] = 0xf0 | irq;
        table[off + 3..off + 5].copy_from_slice(&mask.to_le_bytes());
        // Other pins are unconnected; slot number zero means on-board.
    }
    table[10..12].copy_from_slice(&exclusive.to_le_bytes());
    table[31] = 0u8.wrapping_sub(table.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)));
    // Keep the table separate from all installed firmware code and data.
    for offset in 0..u32::from(len) {
        if ram.load(PIR_ADDRESS + offset, pil_cpu::MemWidth::Byte).ok() != Some(0xff) {
            return Err("PCI IRQ routing table overlaps BIOS ROM data".into());
        }
    }
    ram.write_bytes(PIR_ADDRESS, &table)
        .map_err(|e| format!("PCI IRQ routing table: {e:?}"))
}

pub(super) fn service<F>(p: &mut Machine<F>) {
    let status = if p.booted || p.nic.is_some() {
        call(p).err().unwrap_or(0)
    } else {
        0x86
    };
    p.cpu.regs[0] = (p.cpu.regs[0] & !0xff00) | (u32::from(status) << 8);
    p.cpu.eflags = (p.cpu.eflags & !1) | u32::from(status != 0);
    p.cpu.undefined_flags &= !1;
}

fn call<F>(p: &mut Machine<F>) -> Result<(), u8> {
    let [ax, cx, dx, bx, _, _, si, di] = p.cpu.regs;
    match ax as u8 {
        1 => {
            p.cpu.regs[0] = (ax & !255) | 1;
            p.cpu.regs[3] = (bx & !65535) | 0x0210;
            p.cpu.regs[1] = cx & !255;
            p.cpu.regs[2] = 0x2049_4350;
            p.cpu.regs[7] = 0; // no protected-mode entry point
        }
        op @ (2 | 3) => {
            if op == 2 && dx as u16 == 0xffff {
                return Err(0x83);
            }
            let bdf = (0..=255)
                .filter(|&bdf| {
                    let id = pci::read(p, bdf, 0, 4);
                    id != u32::MAX
                        && if op == 2 {
                            id == (cx << 16) | (dx & 65535)
                        } else {
                            pci::read(p, bdf, 8, 4) >> 8 == cx & 0xff_ffff
                        }
                })
                .nth(si as u16 as usize)
                .ok_or(0x86u8)?;
            p.cpu.regs[3] = (bx & !65535) | u32::from(bdf);
        }
        op @ 8..=13 => {
            let width = 1u8 << ((op - 8) % 3);
            if di as u16 > 255 || di as u8 % width != 0 {
                return Err(0x87);
            }
            if op < 11 {
                let mask = u32::MAX >> (32 - width * 8);
                p.cpu.regs[1] = (cx & !mask) | pci::read(p, bx as u16, di as u8, width);
            } else {
                pci::write(p, bx as u16, di as u8, width, cx);
            }
        }
        _ => return Err(0x81),
    }
    Ok(())
}
