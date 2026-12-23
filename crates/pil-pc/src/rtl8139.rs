//! Minimal PCI Bus 0 (configuration mechanism #1: 0CF8h/0CFCh) and Realtek
//! RTL8139D PCI Ethernet NIC (10EC:8139) backed by the user-mode virtual NAT.
//!
//! Hardware model:
//! - PCI 00:00.0: Intel 440FX host bridge (8086:1237)
//! - PCI 00:03.0: Realtek RTL8139D NIC (10EC:8139), I/O BAR0 (256 bytes,
//!   default 0xC000), IRQ 11 (slave PIC IR3).
use pil_cpu::{MemWidth, Ram};
use crate::net_nat::{NatStack, GUEST_MAC};

pub const DEFAULT_IO_BASE: u16 = 0xc000;
pub const DEFAULT_IRQ_LINE: u8 = 11;
/// Slave PIC line for IRQ 11 (`11 - 8 = 3`).
pub const SLAVE_IRQ_LINE: u8 = DEFAULT_IRQ_LINE - 8;

const PCI_NIC_DEV: u8 = 3;

#[derive(Clone, Debug)]
pub struct Rtl8139 {
    /// PCI configuration address register (port 0CF8h).
    pci_addr: u32,
    trace: Option<std::sync::Arc<Trace>>,
    /// PCI command register for 00:03.0 (bit 0 = I/O enable, bit 2 = bus master).
    pci_command: u16,
    /// PCI BAR0 I/O base address (256-byte aligned).
    io_base: u16,
    /// True after guest writes 0xFFFF_FFFF to BAR0 to probe its size.
    bar0_size_probe: bool,
    /// PCI Interrupt Line register (default 11).
    irq_line: u8,

    // RTL8139 registers
    mac: [u8; 6],
    mar: [u8; 8],
    tsd: [u32; 4],
    tsad: [u32; 4],
    rbstart: u32,
    cr: u8,
    capr: u16,
    cbr: u16,
    imr: u16,
    isr: u16,
    tcr: u32,
    rcr: u32,
    cfg9346: u8,
    config1: u8,
    bmcr: u16,

    /// Edge tracker so the slave PIC is raised once per rising IRQ edge.
    irq_signalled: bool,
    pub nat: NatStack,
}

// Keep noisy EEPROM bit-banging and polling from hiding later setup or IRQs.
// Clones of the same machine share a budget. No packet payload is logged.
#[derive(Clone, Copy, Debug)]
enum Group { Pci, Read, Write, Eeprom, Irq, State }

#[derive(Debug, Default)]
struct Trace {
    counts: [std::sync::atomic::AtomicUsize; 6],
}

impl Trace {
    const LIMIT: usize = 2048;

    fn log(&self, group: Group, msg: std::fmt::Arguments<'_>) {
        use std::io::Write;
        use std::sync::atomic::Ordering::Relaxed;
        let count = &self.counts[group as usize];
        if count.load(Relaxed) > Self::LIMIT { return; }
        let n = count.fetch_add(1, Relaxed);
        if n < Self::LIMIT {
            let _ = writeln!(std::io::stderr().lock(), "[rtl8139] {group:?} {msg}");
        } else if n == Self::LIMIT {
            let _ = writeln!(std::io::stderr().lock(), "[rtl8139] {group:?} trace limit reached");
        }
    }
}

macro_rules! trace {
    ($nic:expr, $group:ident, $($arg:tt)*) => {
        if let Some(t) = &$nic.trace {
            t.log(Group::$group, format_args!($($arg)*));
        }
    };
}

impl Rtl8139 {
    pub fn new(allow_host_io: bool) -> Self {
        let mut dev = Self {
            pci_addr: 0,
            trace: std::env::var_os("PIL_NET_LOG").map(|_| Default::default()),
            pci_command: 0x0005, // I/O space + bus master enabled
            io_base: DEFAULT_IO_BASE,
            bar0_size_probe: false,
            irq_line: DEFAULT_IRQ_LINE,
            mac: GUEST_MAC,
            mar: [0; 8],
            tsd: [0x2000; 4],
            tsad: [0; 4],
            rbstart: 0,
            cr: 0x01, // BUFE=1
            capr: 0xfff0,
            cbr: 0,
            imr: 0,
            isr: 0,
            tcr: 0x7400_0000, // RTL8139D hardware version ID
            rcr: 0,
            cfg9346: 0,
            config1: 0,
            bmcr: 0x1000,
            irq_signalled: false,
            nat: NatStack::new(allow_host_io),
        };
        trace!(dev, State, "attached 00:03.0 id=10ec:8139 cmd={:04x} BAR0={:04x} IRQ{} host_io={allow_host_io}", dev.pci_command, dev.io_base, dev.irq_line);
        dev.soft_reset();
        dev
    }

    fn soft_reset(&mut self) {
        self.tsd = [0x2000; 4];
        self.cr = 0x01; // BUFE=1, TE=0, RE=0, RST=0
        self.capr = 0xfff0;
        self.cbr = 0;
        self.imr = 0;
        self.isr = 0;
        self.irq_signalled = false;
    }

    pub fn io_base(&self) -> u16 {
        self.io_base
    }

    pub fn handles_io(&self, port: u16) -> bool {
        (self.pci_command & 1 != 0) && port >= self.io_base && port < self.io_base.saturating_add(0x100)
    }

    pub fn irq_active(&self) -> bool {
        (self.isr & self.imr) != 0
    }

    pub fn irq_pending(&self) -> bool {
        self.irq_active() && !self.irq_signalled
    }

    pub fn mark_irq_signalled(&mut self) {
        self.irq_signalled = true;
        trace!(self, Irq, "IRQ11 delivered ISR={:04x} IMR={:04x}", self.isr, self.imr);
    }

    fn raise_isr(&mut self, bits: u16) {
        self.isr |= bits;
        trace!(self, Irq, "status raised={bits:04x} ISR={:04x} IMR={:04x} active={}", self.isr, self.imr, self.irq_active());
        if (self.isr & self.imr) != 0 {
            self.irq_signalled = false;
        }
    }

    fn refresh_irq(&mut self) {
        trace!(self, Irq, "mask/ack ISR={:04x} IMR={:04x} active={}", self.isr, self.imr, self.irq_active());
        // PCI interrupts are level-triggered: whenever ISR/IMR is written,
        // allow a new IRQ edge if any unmasked status bits remain active.
        self.irq_signalled = false;
    }

    fn rx_ring_size(&self) -> usize {
        self.rx_ring_size_for(self.rcr)
    }

    fn rx_ring_size_for(&self, rcr: u32) -> usize {
        match (rcr >> 11) & 3 {
            0 => 8 * 1024,
            1 => 16 * 1024,
            2 => 32 * 1024,
            _ => 64 * 1024,
        }
    }

    fn rx_empty(&self) -> bool {
        let capr_next = self.capr.wrapping_add(16) as usize % self.rx_ring_size();
        capr_next == (self.cbr as usize % self.rx_ring_size())
    }

    /// Poll host sockets and DMA-deliver any pending RX frames into guest RAM.
    pub fn tick(&mut self, ram: &mut Ram, force_poll: bool) {
        self.nat.poll(force_poll);
        if self.cr & 0x08 == 0 || self.rbstart == 0 {
            return;
        }
        let ring_size = self.rx_ring_size();
        // Per the RTL8139D specification, RCR.WRAP (bit 7) only permits linear
        // overflow past the end of 8K/16K/32K rings; a 64K ring (RBLEN=11)
        // always wraps modulo 65536.
        let wrap_linear = (self.rcr & 0x80 != 0) && ring_size < 64 * 1024;
        let mut delivered = 0;
        while delivered < 4 {
            let Some(next_len) = self.nat.peek_rx().map(<[u8]>::len) else { break; };
            let pkt_len = next_len + 4; // payload + 4-byte CRC-32
            let total_aligned = (4 + pkt_len + 3) & !3;
            let capr_next = self.capr.wrapping_add(16) as usize % ring_size;
            let cbr = self.cbr as usize % ring_size;
            let used = (cbr + ring_size - capr_next) % ring_size;
            if used + total_aligned + 16 >= ring_size {
                // Ring full: keep frame queued in nat.rx_queue until driver advances CAPR.
                break;
            }
            let frame = self.nat.pop_rx().unwrap();
            let mut status: u16 = 0x0001; // ROK
            if frame.len() >= 6 {
                if frame[0..6] == [0xff; 6] {
                    status |= 0x2000; // BAR (broadcast)
                } else if frame[0] & 1 != 0 {
                    status |= 0x4000; // MAR (multicast)
                } else if frame[0..6] == self.mac {
                    status |= 0x8000; // PAM (physical address match)
                }
            }
            let crc = ethernet_crc32(&frame);
            let mut full = Vec::with_capacity(4 + pkt_len);
            full.extend_from_slice(&status.to_le_bytes());
            full.extend_from_slice(&(pkt_len as u16).to_le_bytes());
            full.extend_from_slice(&frame);
            full.extend_from_slice(&crc.to_le_bytes());

            let rb = self.rbstart;
            ram.physical(|phys_ram| {
                for (i, &byte) in full.iter().enumerate() {
                    let off = if wrap_linear { cbr + i } else { (cbr + i) % ring_size };
                    let _ = phys_ram.store(rb.wrapping_add(off as u32), MemWidth::Byte, u32::from(byte));
                }
            });
            self.cbr = ((cbr + total_aligned) % ring_size) as u16;
            self.raise_isr(0x0001); // ROK
            delivered += 1;
        }
    }

    // -----------------------------------------------------------------------
    // PCI Configuration Mechanism #1 (0CF8h / 0CFCh..0CFFh)
    // -----------------------------------------------------------------------

    pub fn pci_read(&self, port: u16, width: u8) -> u32 {
        if port == 0x0cf8 && width == 4 {
            return self.pci_addr;
        }
        if !(0x0cfc..=0x0cff).contains(&port) {
            return 0xffff_ffff;
        }
        if self.pci_addr & 0x8000_0000 == 0 {
            return 0xffff_ffff;
        }
        let bus = ((self.pci_addr >> 16) & 0xff) as u8;
        let dev = ((self.pci_addr >> 11) & 0x1f) as u8;
        let func = ((self.pci_addr >> 8) & 0x07) as u8;
        let reg = (self.pci_addr & 0xfc) as u8;
        let dword = self.pci_config_read_dword(bus, dev, func, reg);
        let shift = u32::from((port - 0x0cfc) * 8);
        let mask = match width {
            1 => 0xff,
            2 => 0xffff,
            _ => 0xffff_ffff,
        };
        let value = (dword >> shift) & mask;
        if bus == 0 && dev == PCI_NIC_DEV && func == 0 {
            self.trace_pci_read(reg + (port - 0xcfc) as u8, width, value);
        }
        value
    }

    pub fn pci_write(&mut self, port: u16, width: u8, value: u32) {
        if port == 0x0cf8 && width == 4 {
            self.pci_addr = value;
            return;
        }
        if !(0x0cfc..=0x0cff).contains(&port) || self.pci_addr & 0x8000_0000 == 0 {
            return;
        }
        self.write_config(self.pci_addr, port, width, value);
    }

    pub(crate) fn trace_pci_read(&self, reg: u8, width: u8, value: u32) {
        trace!(self, Pci, "read reg={reg:02x} bytes={width} value={value:08x}");
    }

    pub(crate) fn write_config(&mut self, address:u32, port:u16, width:u8, value:u32) {
        let bus = ((address >> 16) & 0xff) as u8;
        let dev = ((address >> 11) & 0x1f) as u8;
        let func = ((address >> 8) & 0x07) as u8;
        if bus != 0 || dev != PCI_NIC_DEV || func != 0 {
            return;
        }
        let reg = ((address & 0xfc) as u16 + (port - 0x0cfc)) as u8;
        trace!(self, Pci, "write reg={reg:02x} bytes={width} value={value:08x}");
        match reg {
            0x04 => {
                trace!(self, State, "PCI cmd write {:04x}", value as u16);
                self.pci_command = value as u16;
            }
            0x10 if width == 4 => {
                if value == 0xffff_ffff || value == 0xffff_fffe {
                    self.bar0_size_probe = true;
                } else {
                    self.bar0_size_probe = false;
                    let base = (value & 0xff00) as u16;
                    if base >= 0x1000 {
                        trace!(self, State, "PCI BAR0 set to {:04x}", base);
                        self.io_base = base;
                    }
                }
            }
            0x3c => {
                self.irq_line = value as u8;
                trace!(self, Irq, "PCI line={} wired=11", self.irq_line);
            }
            _ => {}
        }
    }

    pub(crate) fn pci_config_read_dword(&self, bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
        if bus != 0 || func != 0 {
            return 0xffff_ffff;
        }
        match dev {
            // 00:00.0 Intel 440FX Host Bridge
            0 => crate::pci::bridge(reg),
            // 00:03.0 Realtek RTL8139D Ethernet NIC
            PCI_NIC_DEV => match reg {
                0x00 => 0x8139_10ec,
                0x04 => 0x0290_0000 | u32::from(self.pci_command),
                0x08 => 0x0200_0020, // Ethernet controller, rev 0x20 (RTL8139D)
                0x0c => 0x0000_0000, // Header type 0
                0x10 => {
                    if self.bar0_size_probe {
                        0xffff_ff01 // 256-byte I/O BAR
                    } else {
                        u32::from(self.io_base) | 1
                    }
                }
                0x2c => 0x8139_10ec, // Subsystem ID/Vendor
                0x3c => 0x0000_0100 | u32::from(self.irq_line), // INTA#, IRQ 11
                _ => 0,
            },
            _ => 0xffff_ffff,
        }
    }

    // -----------------------------------------------------------------------
    // RTL8139 I/O Register Access (byte / word / dword)
    // -----------------------------------------------------------------------

    fn trace_port(&self, port: u16, width: u8, value: u32, read: bool) {
        let Some(t) = &self.trace else { return };
        let off = port.wrapping_sub(self.io_base);
        let value = value & width_mask(width);
        let op = if read { "IN" } else { "OUT" };
        if off == 0x50 && width == 1 {
            t.log(Group::Eeprom, format_args!("{op} port={port:04x} CFG9346={value:02x} mode={} CS={} CLK={} DI={} DO={}",
                value >> 6, (value >> 3) & 1, (value >> 2) & 1, (value >> 1) & 1, value & 1));
        } else {
            t.log(if read { Group::Read } else { Group::Write },
                format_args!("{op} port={port:04x} reg={off:02x} bytes={width} value={value:08x}"));
        }
    }

    pub fn io_read(&mut self, port: u16, width: u8) -> u32 {
        let off = port.wrapping_sub(self.io_base);
        let value = match (off, width) {
            (0x00..=0x05, 1) => u32::from(self.mac[usize::from(off)]),
            (0x00..=0x05, _) => self.read_bytes_le(&self.mac, usize::from(off), width),
            (0x08..=0x0f, _) => self.read_bytes_le(&self.mar, usize::from(off - 0x08), width),
            (0x10..=0x1f, _) => {
                let idx = usize::from((off - 0x10) / 4);
                let shift = u32::from(((off - 0x10) % 4) * 8);
                (self.tsd[idx] >> shift) & width_mask(width)
            }
            (0x20..=0x2f, _) => {
                let idx = usize::from((off - 0x20) / 4);
                let shift = u32::from(((off - 0x20) % 4) * 8);
                (self.tsad[idx] >> shift) & width_mask(width)
            }
            (0x30..=0x33, _) => {
                let shift = u32::from((off - 0x30) * 8);
                (self.rbstart >> shift) & width_mask(width)
            }
            (0x37, 1) => u32::from((self.cr & !0x01) | u8::from(self.rx_empty())),
            (0x38, 2) => u32::from(self.capr),
            (0x3a, 2) => u32::from(self.cbr),
            (0x3c, 2) => u32::from(self.imr),
            (0x3e, 2) => u32::from(self.isr),
            (0x3c, 4) => u32::from(self.imr) | (u32::from(self.isr) << 16),
            (0x40..=0x43, _) => (self.tcr >> u32::from((off - 0x40) * 8)) & width_mask(width),
            (0x44..=0x47, _) => (self.rcr >> u32::from((off - 0x44) * 8)) & width_mask(width),
            (0x50, 1) => u32::from(self.cfg9346),
            (0x52, 1) => u32::from(self.config1),
            (0x58, 1) => 0x00, // MEDIASTATUS: link up (bit 2=0), 100Mbps (bit 3=0)
            (0x62, 2) => u32::from(self.bmcr),
            (0x64, 2) => 0x782d, // BMSR: 100Base-TX, auto-neg done, link up
            (0x66, 2) => 0x01e1, // ANAR
            (0x68, 2) => 0x45e1, // ANLPAR
            _ => 0,
        };
        self.trace_port(port, width, value, true);
        value
    }

    pub fn io_write(&mut self, port: u16, width: u8, value: u32, ram: &mut Ram) {
        let off = port.wrapping_sub(self.io_base);
        self.trace_port(port, width, value, false);
        match (off, width) {
            (0x00..=0x05, _) => self.write_bytes_le(&mut self.mac.clone(), off, width, value, true),
            (0x08..=0x0f, _) => {
                let start = usize::from(off - 0x08);
                for i in 0..usize::from(width) {
                    if start + i < 8 {
                        self.mar[start + i] = (value >> (i * 8)) as u8;
                    }
                }
            }
            (0x10..=0x1f, 4) => {
                let idx = usize::from((off - 0x10) / 4);
                self.tsd[idx] = value;
                let size = (value & 0x1fff) as usize;
                // OWN=0 triggers DMA transmit when TE=1.
                if value & 0x2000 == 0 && size > 0 && self.cr & 0x04 != 0 {
                    let addr = self.tsad[idx];
                    trace!(self, State, "TX desc={idx} addr={addr:08x} size={size}");
                    let mut frame = vec![0u8; size];
                    ram.physical(|phys_ram| {
                        for (i, slot) in frame.iter_mut().enumerate() {
                            *slot = phys_ram.load(addr.wrapping_add(i as u32), MemWidth::Byte).unwrap_or(0) as u8;
                        }
                    });
                    self.nat.tx_frame(&frame);
                    self.tsd[idx] = (value & 0x1fff) | 0xa000; // OWN=1 | TOK=1
                    self.raise_isr(0x0004); // TOK
                }
            }
            (0x20..=0x2f, 4) => {
                let idx = usize::from((off - 0x20) / 4);
                self.tsad[idx] = value;
            }
            (0x30, 4) => { trace!(self, State, "RBSTART={value:08x}"); self.rbstart = value; },
            (0x37, 1) => {
                trace!(self, State, "CR write {:02x}", value as u8);
                if value & 0x10 != 0 {
                    self.soft_reset();
                } else {
                    self.cr = (self.cr & 0x01) | ((value as u8) & 0x0c);
                }
            }
            (0x38, 2) => self.capr = value as u16,
            (0x3c, 2) => {
                trace!(self, State, "IMR write {:04x}", value as u16);
                self.imr = value as u16;
                self.refresh_irq();
            }
            (0x3e, 2) => {
                self.isr &= !(value as u16);
                self.refresh_irq();
            }
            (0x3c, 4) => {
                self.imr = value as u16;
                self.isr &= !(value >> 16) as u16;
                self.refresh_irq();
            }
            (0x40, 4) => self.tcr = (value & !0x7c80_0000) | 0x7400_0000,
            (0x44, 4) => {
                trace!(self, State, "RCR write {value:08x} (ring={}K wrap={})", self.rx_ring_size_for(value) / 1024, (value >> 7) & 1);
                self.rcr = value;
            }
            (0x50, 1) => self.cfg9346 = value as u8,
            (0x52, 1) => self.config1 = value as u8,
            (0x62, 2) => self.bmcr = (value as u16) & !0x8000,
            _ => {}
        }
    }

    fn read_bytes_le(&self, slice: &[u8], start: usize, width: u8) -> u32 {
        let mut out = 0u32;
        for i in 0..usize::from(width) {
            if let Some(&b) = slice.get(start + i) {
                out |= u32::from(b) << (i * 8);
            }
        }
        out
    }

    fn write_bytes_le(&mut self, _dummy: &mut [u8], off: u16, width: u8, value: u32, is_mac: bool) {
        if !is_mac {
            return;
        }
        let start = usize::from(off);
        for i in 0..usize::from(width) {
            if start + i < 6 {
                self.mac[start + i] = (value >> (i * 8)) as u8;
            }
        }
    }
}

fn width_mask(width: u8) -> u32 {
    match width {
        1 => 0xff,
        2 => 0xffff,
        _ => 0xffff_ffff,
    }
}

fn ethernet_crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net_nat::{GATEWAY_IP, GATEWAY_MAC, GUEST_IP, GUEST_MAC};

    #[test]
    fn rtl8139_trace_is_passive_and_budgets_are_independent() {
        use std::sync::atomic::Ordering::Relaxed;
        let mut plain = Rtl8139::new(false);
        plain.trace = None;
        let mut traced = plain.clone();
        let trace = std::sync::Arc::new(Trace::default());
        traced.trace = Some(trace.clone());
        let mut ram = Ram::new(65536);
        let base = plain.io_base();
        for nic in [&mut plain, &mut traced] {
            nic.pci_write(0xcf8, 4, 0x8000_1800);
            assert_eq!(nic.pci_read(0xcfe, 2), 0x8139);
            nic.pci_write(0xcf8, 4, 0x8000_183c);
            nic.pci_write(0xcfc, 1, 11);
            nic.io_write(base + 0x37, 1, 0x10, &mut ram);
            nic.io_write(base + 0x50, 1, 0x8e, &mut ram);
            assert_eq!(nic.io_read(base + 0x50, 1), 0x8e);
            nic.io_write(base + 0x3c, 2, 1, &mut ram);
            nic.raise_isr(1);
            assert!(nic.irq_pending());
            nic.mark_irq_signalled();
            assert!(!nic.irq_pending());
            nic.io_write(base + 0x3e, 2, 1, &mut ram);
            assert!(!nic.irq_active());
        }
        let count = |g: Group| trace.counts[g as usize].load(Relaxed);
        assert_eq!(count(Group::Pci), 2);
        assert_eq!(count(Group::Eeprom), 2);
        assert_eq!(count(Group::Irq), 5);
        assert_eq!(count(Group::Write), 3);
        trace.counts[Group::Eeprom as usize].store(Trace::LIMIT, Relaxed);
        for off in [0x00, 0x37, 0x50, 0x58, 0xff] {
            assert_eq!(traced.io_read(base + off, 1), plain.io_read(base + off, 1));
        }
        assert_eq!(traced.io_read(base + 0x50, 1), 0x8e);
        assert_eq!(count(Group::Eeprom), Trace::LIMIT + 1);
        assert_eq!(count(Group::Read), 4);
    }

    #[test]
    fn pci_enumerates_rtl8139_and_probes_bar0() {
        let mut nic = Rtl8139::new(false);
        // 00:00.0 host bridge
        nic.pci_write(0x0cf8, 4, 0x8000_0000);
        assert_eq!(nic.pci_read(0x0cfc, 4), 0x1237_8086);
        // 00:03.0 RTL8139
        nic.pci_write(0x0cf8, 4, 0x8000_1800);
        assert_eq!(nic.pci_read(0x0cfc, 4), 0x8139_10ec);
        // BAR0 size probe
        nic.pci_write(0x0cf8, 4, 0x8000_1810);
        assert_eq!(nic.pci_read(0x0cfc, 4), u32::from(DEFAULT_IO_BASE) | 1);
        nic.pci_write(0x0cfc, 4, 0xffff_ffff);
        assert_eq!(nic.pci_read(0x0cfc, 4), 0xffff_ff01);
        nic.pci_write(0x0cfc, 4, 0xd001);
        assert_eq!(nic.io_base(), 0xd000);
        assert!(nic.handles_io(0xd037));
        // IRQ line 11
        nic.pci_write(0x0cf8, 4, 0x8000_183c);
        assert_eq!(nic.pci_read(0x0cfc, 1), u32::from(DEFAULT_IRQ_LINE));
    }

    #[test]
    fn rtl8139_dma_arp_and_dhcp_roundtrip_raises_irq() {
        let mut nic = Rtl8139::new(false);
        let mut ram = Ram::new(256 * 1024);
        let base = nic.io_base();
        // Configure RX ring at 0x10000 (8 KiB) and enable TX+RX + ROK/TOK IMR.
        nic.io_write(base + 0x37, 1, 0x10, &mut ram); // reset
        nic.io_write(base + 0x30, 4, 0x10000, &mut ram);
        nic.io_write(base + 0x44, 4, 0x0000_000f, &mut ram); // RCR: 8K, AB/AM/APM/AAP
        nic.io_write(base + 0x3c, 2, 0x0005, &mut ram); // IMR: ROK | TOK
        nic.io_write(base + 0x37, 1, 0x0c, &mut ram); // CR: TE | RE

        // Build an ARP request for 10.0.2.2 in guest RAM at 0x20000.
        let mut arp = [0u8; 42];
        arp[0..6].copy_from_slice(&[0xff; 6]);
        arp[6..12].copy_from_slice(&GUEST_MAC);
        arp[12..14].copy_from_slice(&0x0806u16.to_be_bytes());
        arp[14..16].copy_from_slice(&1u16.to_be_bytes());
        arp[16..18].copy_from_slice(&0x0800u16.to_be_bytes());
        arp[18] = 6;
        arp[19] = 4;
        arp[20..22].copy_from_slice(&1u16.to_be_bytes());
        arp[22..28].copy_from_slice(&GUEST_MAC);
        arp[28..32].copy_from_slice(&GUEST_IP);
        arp[38..42].copy_from_slice(&GATEWAY_IP);
        ram.write_bytes(0x20000, &arp).unwrap();

        // Trigger TX descriptor 0.
        nic.io_write(base + 0x20, 4, 0x20000, &mut ram);
        nic.io_write(base + 0x10, 4, arp.len() as u32, &mut ram);
        nic.tick(&mut ram, true);

        // Both TOK and ROK should be set and IRQ pending.
        let isr = nic.io_read(base + 0x3e, 2);
        assert_eq!(isr & 0x0005, 0x0005);
        assert!(nic.irq_pending());
        // Verify ARP reply header and gateway MAC in RX ring at 0x10000.
        let rx_status = ram.load(0x10000, MemWidth::Word).unwrap() as u16;
        assert_eq!(rx_status & 0x0001, 1); // ROK
        assert_eq!(&ram.bytes()[0x10004 + 6..0x10004 + 12], &GATEWAY_MAC);
        assert_eq!(&ram.bytes()[0x10004 + 20..0x10004 + 22], &2u16.to_be_bytes()); // ARP reply

        // Clearing only TOK while ROK remains set must re-assert IRQ11 (level-triggered PCI IRQ).
        nic.mark_irq_signalled();
        assert!(!nic.irq_pending());
        nic.io_write(base + 0x3e, 2, 0x0004, &mut ram); // clear TOK only
        assert_eq!(nic.io_read(base + 0x3e, 2) & 0x0005, 0x0001);
        assert!(nic.irq_pending());
        nic.io_write(base + 0x3e, 2, 0x0001, &mut ram); // clear ROK
        assert!(!nic.irq_pending());
    }

    #[test]
    fn rtl8139_64k_ring_wraps_modulo_65536_even_when_rcr_wrap_bit_set() {
        let mut nic = Rtl8139::new(false);
        let mut ram = Ram::new(256 * 1024);
        let base = nic.io_base();
        let rb = 0x10000u32;
        nic.io_write(base + 0x37, 1, 0x10, &mut ram); // reset
        nic.io_write(base + 0x30, 4, rb, &mut ram);
        nic.io_write(base + 0x44, 4, 0x0000_ffbe, &mut ram); // 64K ring (RBLEN=3) + WRAP=1
        nic.io_write(base + 0x37, 1, 0x0c, &mut ram); // TE | RE

        // Position CBR near the end of the 64K ring so the next 68-byte DMA
        // frame crosses the 65536-byte boundary.
        nic.cbr = 0xffe0;
        nic.capr = 0xffd0;
        // Inject a 60-byte ARP reply via an ARP request TX.
        let mut arp = [0u8; 42];
        arp[0..6].copy_from_slice(&[0xff; 6]);
        arp[6..12].copy_from_slice(&GUEST_MAC);
        arp[12..14].copy_from_slice(&0x0806u16.to_be_bytes());
        arp[14..16].copy_from_slice(&1u16.to_be_bytes());
        arp[16..18].copy_from_slice(&0x0800u16.to_be_bytes());
        arp[18] = 6;
        arp[19] = 4;
        arp[20..22].copy_from_slice(&1u16.to_be_bytes());
        arp[22..28].copy_from_slice(&GUEST_MAC);
        arp[28..32].copy_from_slice(&GUEST_IP);
        arp[38..42].copy_from_slice(&GATEWAY_IP);
        ram.write_bytes(0x30000, &arp).unwrap();
        nic.io_write(base + 0x20, 4, 0x30000, &mut ram);
        nic.io_write(base + 0x10, 4, arp.len() as u32, &mut ram);
        nic.tick(&mut ram, true);

        // Header sits at rb + 0xffe0; frame byte 28 (ARP SPA[0] = GATEWAY_IP[0],
        // DMA offset 32) must wrap to rb + 0x0000 rather than overflowing to rb + 0x10000.
        assert_eq!(ram.load(rb + 0xffe0, MemWidth::Word).unwrap() as u16 & 1, 1);
        assert_eq!(ram.bytes()[rb as usize], GATEWAY_IP[0]);
        assert_eq!(ram.bytes()[(rb + 0x10000) as usize], 0);
        assert_eq!(nic.io_read(base + 0x3a, 2), 0x0024); // (0xffe0 + 68) & 0xffff
    }
}
