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

#[cfg(test)]
mod tests {
    use super::*;
    use pil_cpu::{
        svga_vram::{LFB_BASE, VRAM_BYTES},
        MemWidth,
    };
    use pil_pc::ports::transfer;

    fn pc() -> Machine<crate::Bios> {
        let mut disk = vec![0; 1440 * 1024];
        disk[510..512].copy_from_slice(&[0x55, 0xaa]);
        crate::boot::boot_bios(&disk, 0).unwrap()
    }
    fn out(p: &mut Machine<crate::Bios>, port: u16, value: u32) {
        p.cpu.regs[0] = value;
        transfer(p, 0xef, port, 4).unwrap();
    }
    fn input(p: &mut Machine<crate::Bios>, port: u16, width: u8) -> u32 {
        transfer(p, 0xed, port, width).unwrap();
        p.cpu.regs[0]
    }

    #[test]
    fn pci_irq_routing_table_is_discoverable_and_matches_boot_pins() {
        let mut p = pc();
        p.nic = Some(pil_pc::rtl8139::Rtl8139::new(false));
        // Scan paragraphs like a legacy BIOS consumer.
        let found: Vec<_> = (0xf0000..0x100000).step_by(16)
            .filter(|&address| p.ram.load(address, MemWidth::Dword).unwrap() == 0x5249_5024)
            .collect();
        assert_eq!(found, [PIR_ADDRESS]);
        let read = |offset| p.ram.load(PIR_ADDRESS + offset, MemWidth::Byte).unwrap() as u8;
        let table: Vec<_> = (0..64).map(read).collect();
        assert_eq!(&table[4..8], &[0, 1, 64, 0]);
        assert_eq!(&table[10..12], &0x0c00u16.to_le_bytes());
        assert_eq!(table.iter().fold(0u8, |a, b| a.wrapping_add(*b)), 0);
        for (off, bdf, irq) in [(32, 0x18, 11), (48, 0x20, 10)] {
            assert_eq!(table[off], 0);
            assert_eq!(table[off + 1], bdf as u8);
            assert_eq!(table[off + 2], 0xf0 | irq);
            assert_eq!(&table[off+3..off+5], &(1u16 << irq).to_le_bytes());
            assert_eq!(&table[off+5..off+16], &[0;11]);
            assert_eq!(pci::read(&p, bdf, 0x3c, 2), 0x100 | u32::from(irq));
        }
        // Guest writes must not corrupt the firmware checksum/signature.
        p.ram.store(PIR_ADDRESS, MemWidth::Dword, 0).unwrap();
        assert_eq!(p.ram.load(PIR_ADDRESS, MemWidth::Dword).unwrap(), 0x5249_5024);
    }

    #[test]
    fn pci_vga_independent_of_network() {
        let mut p = pc();
        assert!(p.nic.is_none());
        for net in [false, true] {
            if net {
                p.nic = Some(pil_pc::rtl8139::Rtl8139::new(false));
            }
            for (addr, expected) in [
                (0, u32::MAX),
                (0x80000000, 0x12378086),
                (0x80001000, 0x5049fffe),
                (0x80001008, 0x03000001),
                (0x80001100, u32::MAX),
                (0x80011000, u32::MAX),
                (0x80001800, if net { 0x813910ec } else { u32::MAX }),
            ] {
                out(&mut p, 0xcf8, addr);
                assert_eq!(input(&mut p, 0xcfc, 4), expected);
            }
            out(&mut p, 0xcf8, 0x80001008);
            assert_eq!(input(&mut p, 0xcfe, 2), 0x80000300);
            assert_eq!(input(&mut p, 0xcff, 1), 0x80000303);
            if net {
                out(&mut p, 0xcf8, 0x80001810);
                out(&mut p, 0xcfc, 0xd001);
                assert_eq!(input(&mut p, 0xcfc, 4), 0xd001);
            }
        }
    }

    #[test]
    fn dine_discovery_matches_pci_bios_and_ports() {
        let mut p = pc();
        let bios = |p: &mut Machine<crate::Bios>, ax| {
            p.cpu.regs[0] = ax;
            assert_eq!(crate::dispatch(p, 0x1a).unwrap(), Some(None));
            assert_eq!(p.cpu.eflags & 1, 0);
        };
        p.cpu.regs[1] = 0x5049;
        p.cpu.regs[2] = 0xfffe;
        p.cpu.regs[6] = 0;
        bios(&mut p, 0xb102);
        assert_eq!(p.cpu.regs[3] as u16, 0x10);
        for (reg, expected) in [
            (0x04, 0x0010_0003),
            (0x34, 0x40),
            (0x40, 0x0040_0009),
            (0x44, u32::from_le_bytes(*b"DINE")),
            (0x48, 0x0001_0004),
            (0x4c, 0x3f),
            (0x7c, pil_cpu::dine_2d::DINE_MMIO_BASE),
        ] {
            p.cpu.regs[7] = reg;
            bios(&mut p, 0xb10a);
            assert_eq!(p.cpu.regs[1], expected);
            out(&mut p, 0xcf8, 0x8000_1000 | reg);
            if reg != 4 {
                out(&mut p, 0xcfc, !expected);
            }
            assert_eq!(input(&mut p, 0xcfc, 4), expected);
        }
        // PCI status is read-only even when disabling both command bits.
        out(&mut p, 0xcf8, 0x8000_1004);
        out(&mut p, 0xcfc, 0);
        assert_eq!(input(&mut p, 0xcfe, 2) as u16, 0x10);
        out(&mut p, 0xcf8, 0x8000_1040);
        assert_eq!(input(&mut p, 0xcfe, 1) as u8, 64);
        assert_eq!(pci::read(&p, 0, 0x34, 1), 0);
        assert_eq!(pci::read(&p, 0x11, 0x44, 4), u32::MAX);
        crate::boot::reset(&mut p).unwrap();
        assert_eq!(pci::read(&p, 0x10, 4, 4), 0x0010_0003);
    }

    #[test]
    fn dine_query_latches_one_vbe_layout_until_replaced() {
        let mut p = pc();
        let reply = |p: &Machine<crate::Bios>, reg| pci::read(p, 0x10, reg, 4);
        assert_eq!(reply(&p, 0x54), 0);
        out(&mut p, 0xcf8, 0x8000_1050);
        out(&mut p, 0xcfc, 0x1234_0101);
        assert_eq!(reply(&p, 0x54), 0x1234_0002);
        assert_eq!(reply(&p, 0x5c), 0);

        p.cpu.regs[0] = 0x4f02;
        p.cpu.regs[3] = 0x4101;
        crate::dispatch(&mut p, 0x10).unwrap();
        assert_eq!(p.cpu.regs[0] as u16, 0x004f);
        assert_eq!(reply(&p, 0x54), 0x1234_0002);
        p.cpu.regs[0] = 0xb10d;
        p.cpu.regs[3] = 0x10;
        p.cpu.regs[7] = 0x50;
        p.cpu.regs[1] = 0xabcd_0101;
        crate::dispatch(&mut p, 0x1a).unwrap();
        assert_eq!(p.cpu.eflags & 1, 0);
        assert_eq!(reply(&p, 0x54), 0xabcd_0001);
        assert_eq!(reply(&p, 0x58), 0x0108_0101);
        assert_eq!(reply(&p, 0x5c), (480 << 16) | 640);
        assert_eq!(reply(&p, 0x60), 640);
        assert_eq!(reply(&p, 0x64), 0);
        assert_eq!(reply(&p, 0x68), p.vga.mode_sets as u32);
        p.vga.vbe.active.as_mut().unwrap().bytes_per_scanline = 800;
        pci::write(&mut p, 0x10, 0x50, 2, 0);
        pci::write(&mut p, 0x10, 0x60, 4, 0);
        assert_eq!(reply(&p, 0x60), 640);
        pci::write(&mut p, 0x10, 0x50, 4, 0x1235_0101);
        assert_eq!(reply(&p, 0x60), 800);
        for bad in [0x0101, 0x2222_0102, 0x3333_0201] {
            pci::write(&mut p, 0x10, 0x50, 4, bad);
            assert_eq!(reply(&p, 0x54), (bad & 0xffff_0000) | 3);
            assert!((0x58..=0x6c).step_by(4).all(|reg| reply(&p, reg) == 0));
        }
        crate::boot::reset(&mut p).unwrap();
        assert_eq!(reply(&p, 0x54), 0);
    }

    #[test]
    fn dine_fill_checks_layout_and_preserves_vram_across_restore() {
        let mut p = pc();
        p.cpu.regs[0] = 0x4f02;
        p.cpu.regs[3] = 0x4101;
        crate::dispatch(&mut p, 0x10).unwrap();
        let m = p.vga.vbe.active.as_mut().unwrap();
        m.bytes_per_scanline = 800;
        m.display_start_x = 3;
        m.display_start_y = 5;
        let mut expected = vec![0x77; VRAM_BYTES];
        p.ram.svga_mut().unwrap().bytes_mut().copy_from_slice(&expected);
        let stage = |p: &mut Machine<crate::Bios>| {
            pci::write(p, 0x10, 0x50, 4, 0xabcd_0101);
            pci::write(p, 0x10, 0x70, 4, (478 << 16) | 637);
            pci::write(p, 0x10, 0x74, 4, (2 << 16) | 3);
            pci::write(p, 0x10, 0x78, 4, 0x42);
        };
        let submit = |p: &mut Machine<crate::Bios>, status: u32| {
            out(p, 0xcf8, 0x8000_1050);
            out(p, 0xcfc, 0xabcd_0102);
            assert_eq!(pci::read(p, 0x10, 0x54, 4), 0xabcd_0000 | status);
        };
        let generation = p.ram.video_generation();
        let _ = p.ram.svga().unwrap().take_dirty_range();
        stage(&mut p);
        submit(&mut p, 4);
        assert_ne!(generation, p.ram.video_generation());
        assert_eq!(p.ram.svga().unwrap().take_dirty_rows(5, 800, 480), Some((478, 2)));
        for y in 478..480 {
            for x in 637..640 {
                expected[(y + 5) * 800 + x + 3] = 0x42;
            }
        }
        assert_eq!(p.ram.svga().unwrap().bytes(), expected);
        let generation = p.ram.video_generation();
        submit(&mut p, 3);
        stage(&mut p);
        pci::write(&mut p, 0x10, 0x50, 4, 0x1234_0102);
        assert_eq!(pci::read(&p, 0x10, 0x54, 4), 0x1234_0003);
        stage(&mut p);
        pci::write(&mut p, 0x10, 0x78, 4, 256);
        submit(&mut p, 3);
        stage(&mut p);
        pci::write(&mut p, 0x10, 0x50, 4, 0xabcd_0101);
        pci::write(&mut p, 0x10, 0x70, 4, 0);
        pci::write(&mut p, 0x10, 0x74, 4, 0x10001);
        pci::write(&mut p, 0x10, 0x78, 1, 0);
        submit(&mut p, 3);
        for size in [0, 0x20004, 0x30003, u32::MAX] {
            stage(&mut p);
            pci::write(&mut p, 0x10, 0x74, 4, size);
            submit(&mut p, 3);
        }
        stage(&mut p);
        p.vga.vbe.active.as_mut().unwrap().display_start_x += 1;
        submit(&mut p, 3);
        stage(&mut p);
        p.vga.mode_sets += 1;
        submit(&mut p, 3);
        stage(&mut p);
        pci::write(&mut p, 0x10, 4, 2, 1);
        submit(&mut p, 3);
        pci::write(&mut p, 0x10, 4, 2, 3);
        assert_eq!(generation, p.ram.video_generation());
        assert_eq!(p.ram.svga().unwrap().bytes(), expected);

        stage(&mut p);
        p.disks = Default::default();
        let mut state = Vec::new();
        pil_pc::savestate::save_machine(&mut p, &[], &mut state).unwrap();
        p.ram.svga_mut().unwrap().clear();
        pil_pc::savestate::load_machine(&mut p, &mut state.as_slice(), false).unwrap();
        assert_eq!(pci::read(&p, 0x10, 0x54, 4), 0);
        submit(&mut p, 3);
        assert_eq!(p.ram.svga().unwrap().bytes(), expected);
    }

    #[test]
    fn dine_multi_bpp_fill_copy_and_mmio_work_and_survive_restore() {
        use pil_cpu::dine_2d::{DINE_MMIO_BASE, OP_COPY_RECT, OP_FILL_RECT, STATUS_OK};
        for (mode, bpp, color) in [
            (0x4111u32, 2usize, 0xf81fu32),
            (0x4121u32, 4usize, 0x0011_2233u32),
        ] {
            let mut p = pc();
            p.cpu.regs[0] = 0x4f02;
            p.cpu.regs[3] = mode;
            crate::dispatch(&mut p, 0x10).unwrap();
            let pitch = 640 * bpp;

            // PCI mailbox multi-bpp FILL_RECT (0x0102)
            pci::write(&mut p, 0x10, 0x50, 4, 0x2222_0101);
            pci::write(&mut p, 0x10, 0x70, 4, (5 << 16) | 10);
            pci::write(&mut p, 0x10, 0x74, 4, (3 << 16) | 4);
            pci::write(&mut p, 0x10, 0x78, 4, color);
            pci::write(&mut p, 0x10, 0x50, 4, 0x2222_0102);
            assert_eq!(pci::read(&p, 0x10, 0x54, 4), 0x2222_0004);
            let le = color.to_le_bytes();
            let off = 5 * pitch + 10 * bpp;
            assert_eq!(&p.ram.svga().unwrap().bytes()[off..off + bpp], &le[..bpp]);

            // PCI mailbox COPY_RECT (0x0103)
            pci::write(&mut p, 0x10, 0x50, 4, 0x2223_0101);
            pci::write(&mut p, 0x10, 0x70, 4, (6 << 16) | 12); // dst (12,6) overlaps src (10,5)
            pci::write(&mut p, 0x10, 0x74, 4, (3 << 16) | 4);
            pci::write(&mut p, 0x10, 0x78, 4, (5 << 16) | 10); // src (10,5)
            pci::write(&mut p, 0x10, 0x50, 4, 0x2223_0103);
            assert_eq!(pci::read(&p, 0x10, 0x54, 4), 0x2223_0004);
            let dst_off = 8 * pitch + 15 * bpp;
            assert_eq!(&p.ram.svga().unwrap().bytes()[dst_off..dst_off + bpp], &le[..bpp]);

            // Direct MMIO aperture (0xE100_0000)
            let gen_before = p.ram.video_generation();
            let _ = p.ram.svga().unwrap().take_dirty_range();
            p.ram.store(DINE_MMIO_BASE + 0x30, MemWidth::Dword, (20 << 16) | 30).unwrap();
            p.ram.store(DINE_MMIO_BASE + 0x34, MemWidth::Dword, (2 << 16) | 5).unwrap();
            p.ram.store(DINE_MMIO_BASE + 0x3c, MemWidth::Dword, color).unwrap();
            p.ram.store(DINE_MMIO_BASE + 0x40, MemWidth::Dword, OP_FILL_RECT).unwrap();
            assert_eq!(p.ram.load(DINE_MMIO_BASE + 0x0c, MemWidth::Dword).unwrap(), STATUS_OK);
            assert_ne!(p.ram.video_generation(), gen_before);
            assert_eq!(p.ram.svga().unwrap().take_dirty_rows(0, pitch, 480), Some((20, 2)));

            p.ram.store(DINE_MMIO_BASE + 0x30, MemWidth::Dword, (40 << 16) | 50).unwrap();
            p.ram.store(DINE_MMIO_BASE + 0x34, MemWidth::Dword, (2 << 16) | 5).unwrap();
            p.ram.store(DINE_MMIO_BASE + 0x38, MemWidth::Dword, (20 << 16) | 30).unwrap();
            p.ram.store(DINE_MMIO_BASE + 0x40, MemWidth::Dword, OP_COPY_RECT).unwrap();
            assert_eq!(p.ram.load(DINE_MMIO_BASE + 0x0c, MemWidth::Dword).unwrap(), STATUS_OK);
            let copy_off = 40 * pitch + 50 * bpp;
            assert_eq!(&p.ram.svga().unwrap().bytes()[copy_off..copy_off + bpp], &le[..bpp]);

            // Savestate round-trip keeps VRAM and clears transient MMIO state.
            p.disks = Default::default();
            let mut state = Vec::new();
            pil_pc::savestate::save_machine(&mut p, &[], &mut state).unwrap();
            p.ram.store(DINE_MMIO_BASE + 0x30, MemWidth::Dword, 0x1234_5678).unwrap();
            p.ram.svga_mut().unwrap().clear();
            pil_pc::savestate::load_machine(&mut p, &mut state.as_slice(), false).unwrap();
            assert_eq!(p.ram.load(DINE_MMIO_BASE + 0x0c, MemWidth::Dword).unwrap(), 0);
            assert_eq!(p.ram.load(DINE_MMIO_BASE + 0x30, MemWidth::Dword).unwrap(), 0);
            assert_eq!(&p.ram.svga().unwrap().bytes()[copy_off..copy_off + bpp], &le[..bpp]);
        }
    }

    #[test]
    fn dine_video_overlay_mmio_sets_validates_and_clears_overlay() {
        use pil_cpu::dine_2d::{DINE_MMIO_BASE, OP_CLEAR_OVERLAY, OP_SET_OVERLAY, STATUS_OK, STATUS_REJECTED};
        use pil_cpu::svga_vram::OVERLAY_I420;
        let mut p = pc();
        p.cpu.regs[0] = 0x4f02;
        p.cpu.regs[3] = 0x4121;
        crate::dispatch(&mut p, 0x10).unwrap();

        let src_off = 0x0020_0000u32;
        let gen_before = p.ram.video_generation();
        p.ram.store(DINE_MMIO_BASE + 0x44, MemWidth::Dword, src_off).unwrap();
        p.ram.store(DINE_MMIO_BASE + 0x48, MemWidth::Dword, (8 << 16) | 16).unwrap();
        p.ram.store(DINE_MMIO_BASE + 0x4c, MemWidth::Dword, (40 << 16) | 20).unwrap();
        p.ram.store(DINE_MMIO_BASE + 0x50, MemWidth::Dword, (120 << 16) | 160).unwrap();
        p.ram.store(DINE_MMIO_BASE + 0x54, MemWidth::Dword, u32::from(OVERLAY_I420)).unwrap();
        p.ram.store(DINE_MMIO_BASE + 0x40, MemWidth::Dword, OP_SET_OVERLAY).unwrap();
        assert_eq!(p.ram.load(DINE_MMIO_BASE + 0x0c, MemWidth::Dword).unwrap(), STATUS_OK);
        assert_ne!(p.ram.video_generation(), gen_before);
        let ov = p.ram.svga().unwrap().video_overlay().expect("overlay set");
        assert_eq!((ov.format, ov.src_offset, ov.src_w, ov.src_h), (OVERLAY_I420, src_off as usize, 16, 8));
        assert_eq!((ov.dst_x, ov.dst_y, ov.dst_w, ov.dst_h), (20, 40, 160, 120));

        // Out-of-bounds destination rejected without dropping active overlay.
        p.ram.store(DINE_MMIO_BASE + 0x44, MemWidth::Dword, src_off).unwrap();
        p.ram.store(DINE_MMIO_BASE + 0x48, MemWidth::Dword, (8 << 16) | 16).unwrap();
        p.ram.store(DINE_MMIO_BASE + 0x4c, MemWidth::Dword, (400 << 16) | 600).unwrap();
        p.ram.store(DINE_MMIO_BASE + 0x50, MemWidth::Dword, (120 << 16) | 160).unwrap();
        p.ram.store(DINE_MMIO_BASE + 0x54, MemWidth::Dword, u32::from(OVERLAY_I420)).unwrap();
        p.ram.store(DINE_MMIO_BASE + 0x40, MemWidth::Dword, OP_SET_OVERLAY).unwrap();
        assert_eq!(p.ram.load(DINE_MMIO_BASE + 0x0c, MemWidth::Dword).unwrap(), STATUS_REJECTED);
        assert!(p.ram.svga().unwrap().video_overlay().is_some());

        // Clear overlay bumps video_gen and removes the slot.
        let gen_clear = p.ram.video_generation();
        p.ram.store(DINE_MMIO_BASE + 0x40, MemWidth::Dword, OP_CLEAR_OVERLAY).unwrap();
        assert_eq!(p.ram.load(DINE_MMIO_BASE + 0x0c, MemWidth::Dword).unwrap(), STATUS_OK);
        assert_ne!(p.ram.video_generation(), gen_clear);
        assert!(p.ram.svga().unwrap().video_overlay().is_none());

        // Re-set overlay, then verify savestate restore clears transient MMIO and overlay state.
        p.ram.store(DINE_MMIO_BASE + 0x44, MemWidth::Dword, src_off).unwrap();
        p.ram.store(DINE_MMIO_BASE + 0x48, MemWidth::Dword, (8 << 16) | 16).unwrap();
        p.ram.store(DINE_MMIO_BASE + 0x4c, MemWidth::Dword, (10 << 16) | 10).unwrap();
        p.ram.store(DINE_MMIO_BASE + 0x50, MemWidth::Dword, (16 << 16) | 32).unwrap();
        p.ram.store(DINE_MMIO_BASE + 0x54, MemWidth::Dword, u32::from(OVERLAY_I420)).unwrap();
        p.ram.store(DINE_MMIO_BASE + 0x40, MemWidth::Dword, OP_SET_OVERLAY).unwrap();
        p.disks = Default::default();
        let mut state = Vec::new();
        pil_pc::savestate::save_machine(&mut p, &[], &mut state).unwrap();
        pil_pc::savestate::load_machine(&mut p, &mut state.as_slice(), false).unwrap();
        assert_eq!(p.ram.load(DINE_MMIO_BASE + 0x0c, MemWidth::Dword).unwrap(), 0);
        assert_eq!(p.ram.load(DINE_MMIO_BASE + 0x44, MemWidth::Dword).unwrap(), 0);
        assert!(p.ram.svga().unwrap().video_overlay().is_none());
    }

    #[test]
    fn pci_bios_and_bar_share_aperture() {
        let mut p = pc();
        let int1a = |p: &mut Machine<crate::Bios>, ax: u32| {
            p.cpu.regs[0] = ax;
            assert_eq!(crate::dispatch(p, 0x1a).unwrap(), Some(None));
            (p.cpu.regs[0] >> 8) & 255
        };
        assert_eq!(int1a(&mut p, 0xb101), 0);
        assert_eq!(p.cpu.regs[2], 0x20494350);
        p.cpu.regs[1] = 0x030000;
        p.cpu.regs[6] = 0;
        assert_eq!(int1a(&mut p, 0xb103), 0);
        assert_eq!(p.cpu.regs[3] & 65535, 0x10);
        p.cpu.regs[6] = 1;
        assert_eq!(int1a(&mut p, 0xb103), 0x86);
        assert_eq!(p.cpu.eflags & 1, 1);
        p.cpu.regs[6] = 0;
        p.cpu.regs[1] = 0x5049;
        p.cpu.regs[2] = 0xfffe;
        assert_eq!(int1a(&mut p, 0xb102), 0);
        out(&mut p, 0xcf8, 0x80001010);
        assert_eq!(input(&mut p, 0xcfc, 4), LFB_BASE | 8);
        out(&mut p, 0xcfc, u32::MAX);
        assert_eq!(input(&mut p, 0xcfc, 4), (!(VRAM_BYTES as u32 - 1)) | 8);
        p.ram.store(LFB_BASE, MemWidth::Byte, 0x5a).unwrap();
        let base = 0xd0000000;
        out(&mut p, 0xcfc, base);
        assert!(p.ram.load(LFB_BASE, MemWidth::Byte).is_err());
        assert_eq!(p.ram.load(base, MemWidth::Byte).unwrap(), 0x5a);
        p.cpu.regs[7] = 4;
        p.cpu.regs[1] = 1;
        assert_eq!(int1a(&mut p, 0xb10c), 0);
        assert!(p.ram.load(base, MemWidth::Byte).is_err());
        p.cpu.regs[1] = 3;
        assert_eq!(int1a(&mut p, 0xb10c), 0);
        assert_eq!(input(&mut p, 0xcfc, 4), base | 8);
        p.cpu.regs[7] = 0x10;
        assert_eq!(int1a(&mut p, 0xb10a), 0);
        assert_eq!(p.cpu.regs[1], base | 8);
        p.cpu.regs[7] = 0x11;
        assert_eq!(int1a(&mut p, 0xb10a), 0x87);
        p.cpu.regs[0] = 0x4f01;
        p.cpu.regs[1] = 0x101;
        p.cpu.regs[7] = 0x5000;
        let es = pil_cpu::address::SegmentRegister::Es.index();
        let buffer = p.image.segments[es].base + 0x5000;
        crate::dispatch(&mut p, 0x10).unwrap();
        assert_eq!(p.ram.load(buffer + 0x28, MemWidth::Dword).unwrap(), base);
        crate::boot::reset(&mut p).unwrap();
        assert_eq!(p.speaker.pci.framebuffer(), LFB_BASE);
        assert!(p.ram.load(base, MemWidth::Byte).is_err());
        assert!(p.ram.load(LFB_BASE, MemWidth::Byte).is_ok());
    }

    #[test]
    fn ac97_discovery_and_io_decode() {
        let mut p = pc();
        out(&mut p, 0xcf8, 0x80002000);
        assert_eq!(input(&mut p, 0xcfc, 4), 0x24158086);
        assert_eq!(pci::read(&p, 32, 8, 4) >> 8, 0x040100);
        assert_eq!(pci::read(&p, 32, 0x3c, 2), 0x10a);
        for (reg, mask, base) in [(0x10, 0xffffff01, 0xd400), (0x14, 0xffffffc1, 0xd600)] {
            pci::write(&mut p, 32, reg, 4, u32::MAX);
            assert_eq!(pci::read(&p, 32, reg, 4), mask);
            pci::write(&mut p, 32, reg, 4, base);
            assert_eq!(pci::read(&p, 32, reg, 4), base | 1);
        }
        assert_eq!(input(&mut p, 0xd47c, 2) & 65535, 0x5049);
        assert_eq!(input(&mut p, 0xd630, 4), 0x100);
        pci::write(&mut p, 32, 4, 2, 0);
        assert_eq!(input(&mut p, 0xd47c, 2) & 65535, 65535);
        assert!(p.nic.is_none());
    }
    fn put(p: &mut Machine<crate::Bios>, port: u16, width: u8, value: u32) {
        p.cpu.regs[0] = value;
        transfer(p, if width == 1 { 0xee } else { 0xef }, port, width).unwrap();
    }
    #[test]
    fn ac97_pcm_position_irq_and_restart() {
        let mut p = pc();
        p.clock_offset = None;
        for (i, d) in [0x8100, 0x80000004, 0x8104, 2].into_iter().enumerate() {
            p.ram
                .store(0x8000 + i as u32 * 4, MemWidth::Dword, d)
                .unwrap();
        }
        p.ram.store(0x8100, MemWidth::Dword, 0x01000300).unwrap();
        p.ram.store(0x8104, MemWidth::Dword, 0xff00ff00).unwrap();
        put(&mut p, 0xd802, 2, 0);
        put(&mut p, 0xd818, 2, 0x0808);
        out(&mut p, 0xdc10, 0x8000);
        put(&mut p, 0xdc1b, 1, 0x15);
        let tick = |p: &mut Machine<crate::Bios>, t| {
            p.speaker
                .pci
                .audio
                .tick(Some(t), &p.ram, &mut p.speaker.pic)
        };
        tick(&mut p, 0);
        tick(&mut p, 25);
        assert!(p.speaker.pci.audio.take_pcm().is_empty());
        pci::write(&mut p, 32, 4, 2, 5);
        tick(&mut p, 50);
        assert_eq!(input(&mut p, 0xdc18, 2) & 65535, 2);
        assert_eq!(p.speaker.pci.audio.take_pcm(), [512]);
        put(&mut p, 0xdc1b, 1, 0x14);
        tick(&mut p, 100);
        assert!(p.speaker.pci.audio.take_pcm().is_empty());
        put(&mut p, 0xdc1b, 1, 0x15);
        tick(&mut p, 125);
        assert_eq!(p.speaker.pci.audio.take_pcm(), [-256]);
        assert_eq!(input(&mut p, 0xdc16, 2) & 65535, 15);
        assert_eq!(input(&mut p, 0xdc30, 4), 0x140);
        assert_ne!(p.speaker.pic.read(0xa0) & 4, 0);
        p.speaker.pic.acknowledge_slave(2);
        put(&mut p, 0xdc16, 2, 12);
        assert_eq!(input(&mut p, 0xdc30, 4), 0x100);
        put(&mut p, 0xd802, 2, 0x8000);
        put(&mut p, 0xdc15, 1, 1);
        tick(&mut p, 150);
        assert_eq!(p.speaker.pci.audio.take_pcm(), [0]);
        assert_eq!(input(&mut p, 0xdc14, 1) & 255, 1);
        assert_ne!(p.speaker.pic.read(0xa0) & 4, 0);
        put(&mut p, 0xdc1b, 1, 2);
        assert_eq!(input(&mut p, 0xdc16, 2) & 65535, 1);
    }
    #[test]
    fn ac97_bad_dma_halts_without_faulting_cpu() {
        let mut p = pc();
        p.clock_offset = None;
        pci::write(&mut p, 32, 4, 2, 5);
        out(&mut p, 0xdc10, 0xfffffff8);
        put(&mut p, 0xdc1b, 1, 9);
        p.speaker.pci.audio.tick(None, &p.ram, &mut p.speaker.pic);
        assert_eq!(input(&mut p, 0xdc16, 2) & 65535, 17);
        assert_eq!(input(&mut p, 0xdc30, 4), 0x140);
    }

    #[test]
    fn ac97_ring_wrap_and_cold_reset() {
        let mut p = pc();
        p.clock_offset = None;
        pci::write(&mut p, 32, 4, 2, 5);
        for i in 0..32 {
            p.ram
                .store(0x8000 + i * 8, MemWidth::Dword, 0x8100)
                .unwrap();
            p.ram.store(0x8004 + i * 8, MemWidth::Dword, 2).unwrap();
        }
        out(&mut p, 0xdc10, 0x8000);
        put(&mut p, 0xdc15, 1, 31);
        put(&mut p, 0xdc1b, 1, 1);
        p.speaker.pci.audio.tick(None, &p.ram, &mut p.speaker.pic);
        assert_eq!(input(&mut p, 0xdc14, 1) & 255, 31);
        assert_eq!(input(&mut p, 0xdc1a, 1) & 255, 0);
        assert_eq!(p.speaker.pci.audio.take_pcm().len(), 32);
        assert_eq!(input(&mut p, 0xdc30, 4), 0x100);
        put(&mut p, 0xdc15, 1, 0);
        p.speaker.pci.audio.tick(None, &p.ram, &mut p.speaker.pic);
        assert_eq!(input(&mut p, 0xdc14, 1) & 255, 0);
        assert_eq!(p.speaker.pci.audio.take_pcm().len(), 1);
        out(&mut p, 0xdc2c, 0);
        assert_eq!(input(&mut p, 0xdc30, 4), 0);
        out(&mut p, 0xdc2c, 2);
        assert_eq!(input(&mut p, 0xdc30, 4), 0x100);
        assert_eq!(input(&mut p, 0xdc10, 4), 0);
    }

    #[test]
    fn bios_reset_resets_attached_nic() {
        let mut p = pc();
        let mut nic = pil_pc::rtl8139::Rtl8139::new(false);
        let mut ram = pil_cpu::Ram::new(64 * 1024);
        nic.io_write(pil_pc::rtl8139::DEFAULT_IO_BASE + 0x3c, 2, 0x0005, &mut ram);
        p.nic = Some(nic);
        pci::write(&mut p, 24, 0x10, 4, 0xd401);
        pci::write(&mut p, 24, 0x14, 4, 0xfe80_0000);
        pci::write(&mut p, 24, 0x3c, 1, 10);
        assert_eq!(p.nic.as_ref().unwrap().io_base(), 0xd400);
        assert_eq!(p.nic.as_ref().unwrap().mmio_base(), 0xfe80_0000);
        assert_eq!(p.nic.as_ref().unwrap().irq_line(), 10);
        assert!(p.ram.load(0xfe80_0000, MemWidth::Byte).is_ok());
        assert!(p.ram.load(pil_pc::rtl8139::DEFAULT_MMIO_BASE, MemWidth::Byte).is_err());
        crate::boot::reset(&mut p).unwrap();
        let nic = p.nic.as_mut().unwrap();
        assert_eq!(nic.io_base(), pil_pc::rtl8139::DEFAULT_IO_BASE);
        assert_eq!(nic.mmio_base(), pil_pc::rtl8139::DEFAULT_MMIO_BASE);
        assert_eq!(nic.irq_line(), pil_pc::rtl8139::DEFAULT_IRQ_LINE);
        assert_eq!(nic.io_read(pil_pc::rtl8139::DEFAULT_IO_BASE + 0x3c, 2), 0);
        assert!(p.ram.load(0xfe80_0000, MemWidth::Byte).is_err());
        assert!(p.ram.load(pil_pc::rtl8139::DEFAULT_MMIO_BASE, MemWidth::Byte).is_ok());
    }

    #[test]
    fn pci_ide_controller_matches_attached_storage() {
        let find_ide = |p: &mut Machine<crate::Bios>| {
            p.cpu.regs[0] = 0xb103;
            p.cpu.regs[1] = 0x010100;
            p.cpu.regs[3] = 0;
            p.cpu.regs[6] = 0;
            p.cpu.eflags = 0;
            service(p);
            (
                (p.cpu.eflags & 1) != 0,
                ((p.cpu.regs[0] >> 8) & 0xff) as u8,
                (p.cpu.regs[3] & 0xffff) as u16,
            )
        };
        let check_ide = |p: &mut Machine<crate::Bios>| {
            let bdf = 1u16 << 3;
            assert_eq!(pci::read(p, bdf, 0x00, 4), 0x7010_8086);
            assert_eq!(pci::read(p, bdf, 0x2c, 4), 0x7010_8086);
            assert_eq!(pci::read(p, bdf, 0x08, 4), 0x0101_0001);
            assert_eq!(pci::read(p, bdf, 0x04, 2), 0x0001);
            assert_eq!(pci::read(p, bdf, 0x3c, 2), 0x00ff);
            for bar in (0x10u8..=0x24).step_by(4) {
                pci::write(p, bdf, bar, 4, u32::MAX);
                assert_eq!(pci::read(p, bdf, bar, 4), 0);
            }
            pci::write(p, bdf, 0x04, 2, 0x0007);
            assert_eq!(pci::read(p, bdf, 0x04, 2), 0x0001);
            pci::write(p, bdf, 0x04, 2, 0x0000);
            assert_eq!(pci::read(p, bdf, 0x04, 2), 0x0000);
            pci::write(p, bdf, 0x04, 2, 0x0001);
            assert_eq!(find_ide(p), (false, 0, bdf));
        };

        // Floppy-only machine: no PCI IDE controller advertised.
        let mut p = pc();
        assert_eq!(pci::read(&p, 1 << 3, 0, 4), u32::MAX);
        assert_eq!(find_ide(&mut p).0, true);
        assert_eq!(find_ide(&mut p).1, 0x86);

        // Fixed disk only: primary IDETIM enabled (8000h), secondary disabled.
        let fixed = pil_pc::disks::Disk::fixed(vec![0; 16 * 63 * 512]).unwrap();
        p.disks.attach(0x80, fixed).unwrap();
        assert_eq!(pci::read(&p, 1 << 3, 0x40, 2), 0x8000);
        assert_eq!(pci::read(&p, 1 << 3, 0x42, 2), 0x0000);
        check_ide(&mut p);

        // CD-ROM only: primary IDETIM disabled, secondary enabled (8000h).
        let mut p_cd = pc();
        let mut iso = vec![0u8; 18 * 2048];
        iso[16 * 2048 + 1..16 * 2048 + 6].copy_from_slice(b"CD001");
        let cd = pil_pc::disks::Disk::data_cdrom(iso.clone()).unwrap();
        p_cd.disks.attach(0xe0, cd).unwrap();
        assert_eq!(pci::read(&p_cd, 1 << 3, 0x40, 2), 0x0000);
        assert_eq!(pci::read(&p_cd, 1 << 3, 0x42, 2), 0x8000);
        check_ide(&mut p_cd);

        // Both attached: both IDETIM halves enabled; partial writes preserve the other half.
        let mut p_both = pc();
        let fixed2 = pil_pc::disks::Disk::fixed(vec![0; 16 * 63 * 512]).unwrap();
        p_both.disks.attach(0x80, fixed2).unwrap();
        // Writing only 0x40 before CD-ROM is attached must not freeze 0x42.
        pci::write(&mut p_both, 1 << 3, 0x40, 2, 0x8023);
        let cd2 = pil_pc::disks::Disk::data_cdrom(iso).unwrap();
        p_both.disks.attach(0xe0, cd2).unwrap();
        assert_eq!(pci::read(&p_both, 1 << 3, 0x40, 2), 0x8023);
        assert_eq!(pci::read(&p_both, 1 << 3, 0x42, 2), 0x8000);
        pci::write(&mut p_both, 1 << 3, 0x42, 2, 0x8031);
        assert_eq!(pci::read(&p_both, 1 << 3, 0x40, 2), 0x8023);
        assert_eq!(pci::read(&p_both, 1 << 3, 0x42, 2), 0x8031);
        pci::write(&mut p_both, 1 << 3, 0x44, 1, 0x5a);
        assert_eq!(pci::read(&p_both, 1 << 3, 0x44, 1), 0x5a);
        check_ide(&mut p_both);
    }

    #[test]
    fn machine_clone_isolates_rtl8139_mmio_mapping() {
        let mut p = pc();
        let nic = pil_pc::rtl8139::Rtl8139::new(false);
        nic.sync_mmio(&mut p.ram);
        p.nic = Some(nic);
        let base = pil_pc::rtl8139::DEFAULT_MMIO_BASE;
        p.ram.store(base + 0x3c, MemWidth::Word, 0x0005).unwrap();
        let mut cloned = p.clone();
        cloned.ram.store(base + 0x3c, MemWidth::Word, 0x000f).unwrap();
        assert_eq!(p.ram.load(base + 0x3c, MemWidth::Word).unwrap(), 0x0005);
        assert_eq!(cloned.ram.load(base + 0x3c, MemWidth::Word).unwrap(), 0x000f);
    }
}
