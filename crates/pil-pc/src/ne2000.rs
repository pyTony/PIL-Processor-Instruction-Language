//! ISA NE2000 compatible board, 16 KiB packet RAM, DP8390 register pages.
//! Remote DMA transfers bytes between the data port and board memory only.
use crate::net_nat::{NatStack, GUEST_MAC};

pub const BASE: u16 = 0x300;
const RAM: usize = 0x4000;
const END: usize = 0x8000;
const PRX: u8 = 1;
const PTX: u8 = 2;
const TXE: u8 = 8;
const OVW: u8 = 0x10;
const RDC: u8 = 0x40;
const RST: u8 = 0x80;

#[derive(Clone, Debug)]
pub struct Ne2000 {
    nat: NatStack,
    memory: Box<[u8]>,
    // Page zero write registers and page one station/multicast registers.
    regs: [u8; 16],
    page1: [u8; 16],
    isr: u8,
    tsr: u8,
    rsr: u8,
    dma: u16,
    remaining: u16,
    signalled: bool,
}

impl Ne2000 {
    pub fn new(host_io: bool) -> Self {
        let mut dev = Self {
            nat: NatStack::new(host_io),
            memory: vec![0; END - RAM].into_boxed_slice(),
            regs: [0; 16],
            page1: [0; 16],
            isr: 0,
            tsr: 0,
            rsr: 0,
            dma: 0,
            remaining: 0,
            signalled: false,
        };
        dev.reset();
        dev
    }

    fn reset(&mut self) {
        self.regs = [0; 16];
        self.regs[0] = 0x21; // stopped, abort DMA
        self.regs[14] = 4;
        self.page1 = [0; 16];
        self.page1[1..7].copy_from_slice(&GUEST_MAC);
        self.dma = 0;
        self.remaining = 0;
        self.tsr = 0;
        self.rsr = 0;
        self.isr = RST;
        self.signalled = false;
    }

    pub fn irq_pending(&self) -> bool {
        !self.signalled && self.isr & self.regs[15] & 0x7f != 0
    }
    pub fn mark_irq_signalled(&mut self) {
        self.signalled = true;
    }

    fn advance(&mut self) {
        self.dma = self.dma.wrapping_add(1);
        if self.dma == u16::from(self.regs[2]) << 8 {
            self.dma = u16::from(self.regs[1]) << 8;
        }
        self.remaining -= 1;
        if self.remaining == 0 {
            self.isr |= RDC;
        }
    }

    fn data(&mut self, write: Option<u8>) -> u8 {
        let command = self.regs[0] & 0x38;
        if self.remaining == 0 || command != if write.is_some() { 0x10 } else { 0x08 } {
            return 0xff;
        }
        let addr = usize::from(self.dma);
        let value = match addr {
            // 16-bit PROM duplicates each byte, including the 57h signature.
            0..=11 => GUEST_MAC[addr / 2],
            12..=27 => 0,
            28..=31 => 0x57,
            RAM..END => {
                let cell = &mut self.memory[addr - RAM];
                if let Some(byte) = write {
                    *cell = byte;
                }
                *cell
            }
            _ => 0xff,
        };
        self.advance();
        value
    }

    /// Read at a board-relative port offset. Widths are in bytes.
    pub fn read(&mut self, offset: u16, width: u8) -> u32 {
        if !matches!(width, 1 | 2 | 4) {
            return u32::MAX;
        }
        if offset == 0x10 {
            let mut value = 0;
            for i in 0..width {
                value |= u32::from(self.data(None)) << (i * 8);
            }
            return value;
        }
        let reg = usize::from(offset);
        let value = match reg {
            0 => self.regs[0],
            31 => {
                self.reset();
                0
            }
            1..=15 => match self.regs[0] >> 6 {
                0 => match reg {
                    3 => self.regs[3],
                    4 => self.tsr,
                    7 => self.isr,
                    8 => self.dma as u8,
                    9 => (self.dma >> 8) as u8,
                    12 => self.rsr,
                    _ => 0,
                },
                1 => self.page1[reg],
                2 => match reg {
                    1 | 2 | 12..=15 => self.regs[reg],
                    3 => self.page1[7],
                    4 => self.regs[4],
                    _ => 0,
                },
                _ => 0,
            },
            _ => 0xff,
        };
        u32::from(value)
    }

    /// Write at a board-relative port offset. Widths are in bytes.
    pub fn write(&mut self, offset: u16, width: u8, value: u32) {
        if !matches!(width, 1 | 2 | 4) {
            return;
        }
        let reg = usize::from(offset);
        let v = value as u8;
        match reg {
            0 => {
                self.regs[0] = v & !4;
                if v & 1 != 0 {
                    self.isr |= RST;
                } else if v & 2 != 0 {
                    self.isr &= !RST;
                }
                if matches!(v & 0x38, 8 | 16) && self.remaining == 0 {
                    self.isr |= RDC;
                }
                if v & 7 == 6 {
                    self.transmit();
                }
            }
            1..=15 => match self.regs[0] >> 6 {
                0 => match reg {
                    7 => self.isr &= !(v & 0x7f),
                    8 => self.dma = (self.dma & 0xff00) | u16::from(v),
                    9 => self.dma = (self.dma & 255) | (u16::from(v) << 8),
                    10 => self.remaining = (self.remaining & 0xff00) | u16::from(v),
                    11 => self.remaining = (self.remaining & 255) | (u16::from(v) << 8),
                    _ => self.regs[reg] = v,
                },
                1 => self.page1[reg] = v,
                _ => {}
            },
            16 => {
                for i in 0..width {
                    self.data(Some((value >> (8 * i)) as u8));
                }
            }
            _ => {}
        }
        if self.isr & self.regs[15] & 0x7f == 0 {
            self.signalled = false;
        }
    }

    fn transmit(&mut self) {
        let addr = usize::from(self.regs[4]) << 8;
        let len = usize::from(u16::from_le_bytes([self.regs[5], self.regs[6]]));
        if addr < RAM || addr + len > END || !(14..=1518).contains(&len) {
            self.tsr = 8;
            self.isr |= TXE;
            return;
        }
        let frame = &self.memory[addr - RAM..addr - RAM + len];
        if self.regs[13] & 6 != 0 {
            let local = frame.to_vec();
            self.receive(&local);
        } else {
            self.nat.tx_frame(frame);
        }
        self.tsr = 1;
        self.isr |= PTX;
    }

    pub fn tick(&mut self, force: bool) {
        self.nat.poll(force);
        if self.regs[0] & 3 != 2 || self.regs[13] & 6 != 0 {
            return;
        }
        if let Some(frame) = self.nat.pop_rx() {
            self.receive(&frame);
        }
    }

    fn receive(&mut self, frame: &[u8]) {
        let filter = self.regs[12];
        if filter & 0x20 != 0 || frame.len() < 14 {
            return;
        }
        let group = frame[0] & 1 != 0;
        if filter & 0x10 == 0 {
            let accept = if frame[..6] == [0xff; 6] {
                filter & 4 != 0
            } else if group {
                let hash = (!crate::rtl8139::ethernet_crc32(&frame[..6])).reverse_bits() >> 26;
                filter & 8 != 0 && self.page1[8 + (hash / 8) as usize] & (1 << (hash % 8)) != 0
            } else {
                frame[..6] == self.page1[1..7]
            };
            if !accept {
                return;
            }
        }
        let start = usize::from(self.regs[1]);
        let stop = usize::from(self.regs[2]);
        let boundary = usize::from(self.regs[3]);
        let curr = usize::from(self.page1[7]);
        if start < RAM / 256
            || stop > END / 256
            || !(start..stop).contains(&curr)
            || !(start..stop).contains(&boundary)
        {
            return;
        }
        let size = stop - start;
        let length = frame.len() + 4; // includes FCS
        let pages = (length + 4).div_ceil(256);
        let available = if boundary >= curr {
            boundary - curr
        } else {
            size + boundary - curr
        };
        if pages >= available {
            self.isr |= OVW;
            return;
        }
        let next = start + (curr - start + pages) % size;
        self.rsr = PRX | if group { 0x20 } else { 0 };
        let header = [self.rsr, next as u8, length as u8, (length >> 8) as u8];
        let fcs = crate::rtl8139::ethernet_crc32(frame).to_le_bytes();
        let mut addr = curr * 256;
        for byte in header.iter().chain(frame).chain(&fcs) {
            self.memory[addr - RAM] = *byte;
            addr += 1;
            if addr == stop * 256 {
                addr = start * 256;
            }
        }
        self.page1[7] = next as u8;
        self.isr |= PRX;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dma(n: &mut Ne2000, addr: u16, count: u16, command: u8) {
        n.write(0, 1, 0x22);
        for (reg, value) in [(8, addr), (10, count)] {
            n.write(reg, 1, u32::from(value & 255));
            n.write(reg + 1, 1, u32::from(value >> 8));
        }
        n.write(0, 1, u32::from(command));
    }

    #[test]
    fn reset_prom_and_irq_acknowledgement() {
        let mut n = Ne2000::new(false);
        assert_eq!(n.read(7, 1), 0x80);
        n.write(15, 1, 0x40);
        dma(&mut n, 0, 32, 0x0a);
        for mac in GUEST_MAC {
            assert_eq!(n.read(16, 2), u32::from(mac) * 257);
        }
        for _ in 0..4 {
            assert_eq!(n.read(16, 4), 0);
        }
        assert!(!n.irq_pending());
        assert_eq!(n.read(16, 4), 0x57575757);
        assert!(n.irq_pending());
        n.mark_irq_signalled();
        assert!(!n.irq_pending());
        n.write(7, 1, 0x40);
        assert_eq!(n.read(7, 1), 0);
        dma(&mut n, 0, 0, 0x0a);
        assert!(n.irq_pending());
        n.read(31, 1);
        assert_eq!(n.read(7, 1), 0x80);
        assert!(!n.irq_pending());
    }

    #[test]
    fn dma_obeys_direction_count_and_wraps_at_ring_end() {
        let mut n = Ne2000::new(false);
        n.write(1, 1, 0x48);
        n.write(2, 1, 0x80);
        dma(&mut n, 0x7fff, 3, 0x12);
        assert_eq!(n.read(16, 2), 0xffff);
        n.write(16, 5, 0);
        n.write(16, 4, 0x44332211);
        assert_eq!(n.read(8, 1), 2);
        assert_eq!(n.read(9, 1), 0x48);
        dma(&mut n, 0x7fff, 3, 0x0a);
        n.write(16, 1, 0xff);
        assert_eq!(n.read(16, 4), 0xff332211);
        dma(&mut n, 0x4802, 1, 0x0a);
        assert_eq!(n.read(16, 1), 0);
    }

    fn ring(boundary: u8) -> Ne2000 {
        let mut n = Ne2000::new(false);
        n.write(1, 1, 0x48);
        n.write(2, 1, 0x50);
        n.write(3, 1, boundary.into());
        n.write(0, 1, 0x62);
        n.write(7, 1, 0x4f);
        n.write(0, 1, 0x22);
        n
    }

    #[test]
    fn transmit_loopback_wraps_and_updates_current_page() {
        let mut n = ring(0x4a);
        let mut packet = [0x55; 300];
        packet[..6].copy_from_slice(&GUEST_MAC);
        dma(&mut n, 0x4000, 300, 0x12);
        for b in packet {
            n.write(16, 1, b.into());
        }
        for (reg, byte) in [(4, 0x40), (5, 44), (6, 1), (13, 2), (7, 0x7f), (0, 0x26)] {
            n.write(reg, 1, byte);
        }
        assert_eq!(n.read(7, 1), u32::from(PRX | PTX));
        n.write(0, 1, 0x62);
        assert_eq!(n.read(7, 1), 0x49);
        dma(&mut n, 0x4f00, 308, 0x0a);
        assert_eq!(n.read(16, 4), 0x01304901);
        for b in packet {
            assert_eq!(n.read(16, 1), u32::from(b));
        }
        assert_eq!(n.read(16, 4), crate::rtl8139::ethernet_crc32(&packet));
    }

    #[test]
    fn filtering_overflow_and_invalid_buffers_preserve_ram() {
        for boundary in [0x4f, 0x48] {
            let mut n = ring(boundary);
            n.receive(&[0xff; 64]);
            assert_eq!(n.read(7, 1), 0);
            n.write(12, 1, 4);
            n.receive(&[0xff; 64]);
            assert_eq!(n.read(7, 1), u32::from(OVW));
            n.write(4, 1, 0x7f);
            n.write(6, 1, 2);
            n.write(0, 1, 0x26);
            assert_eq!(n.read(7, 1), u32::from(OVW | TXE));
            assert!(n.memory.iter().all(|&b| b == 0));
        }
    }

    #[test]
    fn guest_can_query_the_virtual_gateway_without_host_network_access() {
        use crate::net_nat::{GATEWAY_IP, GATEWAY_MAC, GUEST_IP};
        let mut n = ring(0x4a);
        let mut arp = [0u8; 60];
        arp[..6].fill(0xff);
        arp[6..12].copy_from_slice(&GUEST_MAC);
        arp[12..22].copy_from_slice(&[8, 6, 0, 1, 8, 0, 6, 4, 0, 1]);
        arp[22..28].copy_from_slice(&GUEST_MAC);
        arp[28..32].copy_from_slice(&GUEST_IP);
        arp[38..42].copy_from_slice(&GATEWAY_IP);
        dma(&mut n, 0x4000, 60, 0x12);
        for b in arp {
            n.write(16, 1, b.into());
        }
        for (reg, byte) in [(4, 0x40), (5, 60), (7, 0x7f), (0, 0x26)] {
            n.write(reg, 1, byte);
        }
        n.tick(true);
        assert_eq!(n.read(7, 1), u32::from(PRX | PTX));
        dma(&mut n, 0x4f04, 42, 0x0a);
        let reply: Vec<u8> = (0..42).map(|_| n.read(16, 1) as u8).collect();
        assert_eq!(reply[..6], GUEST_MAC);
        assert_eq!(reply[6..12], GATEWAY_MAC);
        assert_eq!(reply[20..22], [0, 2]);
        assert_eq!(reply[28..32], GATEWAY_IP);
        assert_eq!(reply[38..42], GUEST_IP);
    }
}
