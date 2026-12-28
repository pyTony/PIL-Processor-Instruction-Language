//! Minimal PCI Bus 0 (configuration mechanism #1: 0CF8h/0CFCh) and Realtek
//! RTL8139D PCI Ethernet NIC (10EC:8139) backed by the user-mode virtual NAT.
//!
//! Hardware model:
//! - PCI 00:00.0: Intel 440FX host bridge (8086:1237)
//! - PCI 00:03.0: Realtek RTL8139D NIC (10EC:8139), I/O BAR0 (256 bytes,
//!   default 0xC000), IRQ 11 (slave PIC IR3).
use pil_cpu::{memory::MmioDevice, MemWidth, Ram};
use crate::net_nat::{NatStack, GUEST_MAC};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const DEFAULT_IO_BASE: u16 = 0xc000;
pub const DEFAULT_MMIO_BASE: u32 = 0xfea0_0000;
pub const DEFAULT_IRQ_LINE: u8 = 11;
/// Slave PIC line for IRQ 11 (`11 - 8 = 3`).
pub const SLAVE_IRQ_LINE: u8 = DEFAULT_IRQ_LINE - 8;

const PCI_NIC_DEV: u8 = 3;
// RTL8139D datasheet §5.16: PCI RID and RERID must agree. Revisions
// >= 0x20 identify C+ devices with a different DMA programming model.
const RTL8139D_REVISION: u8 = 0x10;
const RTL8139D_HWVER: u32 = 0x7440_0000; // TxConfig bits 30:26 and 23:22
const HWVER_MASK: u32 = 0x7cc0_0000;
const CSCR_LINK_DEFAULT: u16 = 0x0c48; // CON_STATUS | PASS_SCR | F_LINK_100 | LINK_OK
const BMCR_DEFAULT: u16 = 0x3100; // 100Mbps | Auto-Neg Enable | Full Duplex
const PM_REGS_BASE: u16 = 0x84;
const PM_REGS_LEN: usize = 0x54; // 0x84..=0xd7

#[derive(Clone, Debug)]
struct Eeprom9346 {
    words: [u16; 64],
    cs: bool,
    sk: bool,
    shift_in: u16,
    in_bits: u8,
    out_word: u16,
    out_bits: u8,
    do_bit: bool,
}

impl Eeprom9346 {
    fn new(mac: [u8; 6]) -> Self {
        let mut words = [0u16; 64];
        words[0] = 0x8129;
        words[1] = 0x10ec;
        words[2] = 0x8139;
        words[7] = u16::from_le_bytes([mac[0], mac[1]]);
        words[8] = u16::from_le_bytes([mac[2], mac[3]]);
        words[9] = u16::from_le_bytes([mac[4], mac[5]]);
        Self {
            words,
            cs: false,
            sk: false,
            shift_in: 0,
            in_bits: 0,
            out_word: 0,
            out_bits: 0,
            do_bit: false,
        }
    }

    fn do_bit(&self) -> bool {
        self.do_bit
    }

    fn deselect(&mut self) {
        self.cs = false;
        self.sk = false;
        self.shift_in = 0;
        self.in_bits = 0;
        self.out_word = 0;
        self.out_bits = 0;
        self.do_bit = false;
    }

    fn write(&mut self, value: u8) {
        let cs = value & 0x08 != 0;
        let sk = value & 0x04 != 0;
        let di = value & 0x02 != 0;
        if !cs {
            self.deselect();
            return;
        }
        if self.cs && !self.sk && sk {
            if self.out_bits > 0 {
                self.do_bit = (self.out_word & 0x8000) != 0;
                self.out_word <<= 1;
                self.out_bits -= 1;
            } else if self.in_bits > 0 || di {
                self.shift_in = (self.shift_in << 1) | u16::from(di);
                self.in_bits += 1;
                if self.in_bits == 9 {
                    if (self.shift_in >> 6) & 0x07 == 0b110 {
                        let addr = (self.shift_in & 0x3f) as usize;
                        self.out_word = self.words[addr];
                        self.out_bits = 16;
                        self.do_bit = false; // dummy 0 bit after READ address
                    }
                    self.shift_in = 0;
                    self.in_bits = 0;
                }
            }
        }
        self.cs = cs;
        self.sk = sk;
    }
}

#[derive(Clone, Debug)]
struct Rtl8139State {
    /// PCI configuration address register (port 0CF8h).
    pci_addr: u32,
    trace: Option<std::sync::Arc<Trace>>,
    /// PCI command register for 00:03.0 (bit 0 = I/O, bit 1 = Mem, bit 2 = bus master).
    pci_command: u16,
    /// PCI BAR0 I/O base address (256-byte aligned, raw register bits excluding bit 0).
    bar0: u32,
    /// PCI BAR1 32-bit MMIO base address (256-byte aligned, non-prefetchable).
    bar1: u32,
    /// PCI Cache Line Size register (offset 0Ch).
    cache_line_size: u8,
    /// PCI Latency Timer register (offset 0Dh).
    latency_timer: u8,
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
    tctr: u32,
    tctr_start: std::time::Instant,
    mpc: u32,
    cfg9346: u8,
    config0: u8,
    config1: u8,
    timer_int: u32,
    msr: u8,
    config3: u8,
    config4: u8,
    mulint: u16,
    bmcr: u16,
    anar: u16,
    nwaytr: u16,
    cscr: u16,
    pm_regs: [u8; PM_REGS_LEN],
    config5: u8,
    eeprom: Eeprom9346,

    /// Edge tracker so the PIC is raised once per rising IRQ edge.
    irq_signalled: bool,
    /// IRQ line currently latched in the PIC by this device until acknowledged or lowered.
    pic_raised: Option<u8>,
    /// Set by MMIO TX descriptor writes so the run loop pumps NAT replies immediately.
    tx_needs_tick: bool,
    /// Lock-free hint mirrored from `tx_needs_tick || pic_raised.is_some() || irq_active()`.
    work_hint: Arc<AtomicBool>,
    pub nat: NatStack,
}

#[derive(Debug)]
pub struct Rtl8139 {
    state: Arc<Mutex<Rtl8139State>>,
    work_hint: Arc<AtomicBool>,
}

impl Clone for Rtl8139 {
    fn clone(&self) -> Self {
        let mut cloned = self.state.lock().unwrap().clone();
        let hint = Arc::new(AtomicBool::new(cloned.work_needed()));
        cloned.work_hint = hint.clone();
        Self { state: Arc::new(Mutex::new(cloned)), work_hint: hint }
    }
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
        let work_hint = Arc::new(AtomicBool::new(false));
        let state = Rtl8139State::new(allow_host_io, work_hint.clone());
        Self { state: Arc::new(Mutex::new(state)), work_hint }
    }

    pub(crate) fn allows_host_io(&self) -> bool {
        self.state.lock().is_ok_and(|s| s.nat.allows_host_io())
    }

    pub(crate) fn save_state<W: std::io::Write>(&self, w: &mut pil_cpu::savestate::Writer<W>) -> Result<(), String> {
        let s = self.state.lock().unwrap();
        w.write_u32(s.pci_addr)?;
        w.write_u16(s.pci_command)?;
        w.write_u32(s.bar0)?;
        w.write_u32(s.bar1)?;
        w.write_u8(s.cache_line_size)?;
        w.write_u8(s.latency_timer)?;
        w.write_u8(s.irq_line)?;
        w.write_raw(&s.mac)?;
        w.write_raw(&s.mar)?;
        for &v in &s.tsd { w.write_u32(v)?; }
        for &v in &s.tsad { w.write_u32(v)?; }
        w.write_u32(s.rbstart)?;
        w.write_u8(s.cr)?;
        w.write_u16(s.capr)?;
        w.write_u16(s.cbr)?;
        w.write_u16(s.imr)?;
        w.write_u16(s.isr)?;
        w.write_u32(s.tcr)?;
        w.write_u32(s.rcr)?;
        w.write_u32(s.tctr_now())?;
        w.write_u32(s.mpc)?;
        w.write_u8(s.cfg9346)?;
        w.write_u8(s.config0)?;
        w.write_u8(s.config1)?;
        w.write_u32(s.timer_int)?;
        w.write_u8(s.msr)?;
        w.write_u8(s.config3)?;
        w.write_u8(s.config4)?;
        w.write_u16(s.mulint)?;
        w.write_u16(s.bmcr)?;
        w.write_u16(s.anar)?;
        w.write_u16(s.nwaytr)?;
        w.write_u16(s.cscr)?;
        w.write_raw(&s.pm_regs)?;
        w.write_u8(s.config5)?;
        let e = &s.eeprom;
        for &word in &e.words { w.write_u16(word)?; }
        w.write_bool(e.cs)?;
        w.write_bool(e.sk)?;
        w.write_u16(e.shift_in)?;
        w.write_u8(e.in_bits)?;
        w.write_u16(e.out_word)?;
        w.write_u8(e.out_bits)?;
        w.write_bool(e.do_bit)?;
        w.write_bool(s.irq_signalled)?;
        w.write_opt_u8(s.pic_raised)?;
        w.write_bool(s.tx_needs_tick)
    }

    pub(crate) fn load_state<R: std::io::Read>(
        allow_host_io: bool,
        r: &mut pil_cpu::savestate::Reader<R>,
    ) -> Result<Self, String> {
        let pci_addr = r.read_u32()?;
        let pci_command = r.read_u16()?;
        let bar0 = r.read_u32()?;
        let bar1 = r.read_u32()?;
        let cache_line_size = r.read_u8()?;
        let latency_timer = r.read_u8()?;
        let irq_line = r.read_u8()?;
        let mut mac = [0u8; 6]; r.read_raw(&mut mac)?;
        let mut mar = [0u8; 8]; r.read_raw(&mut mar)?;
        let mut tsd = [0u32; 4]; for v in &mut tsd { *v = r.read_u32()?; }
        let mut tsad = [0u32; 4]; for v in &mut tsad { *v = r.read_u32()?; }
        let rbstart = r.read_u32()?;
        let cr = r.read_u8()?;
        let capr = r.read_u16()?;
        let cbr = r.read_u16()?;
        let imr = r.read_u16()?;
        let isr = r.read_u16()?;
        let tcr = r.read_u32()?;
        let rcr = r.read_u32()?;
        let tctr = r.read_u32()?;
        let mpc = r.read_u32()?;
        let cfg9346 = r.read_u8()?;
        let config0 = r.read_u8()?;
        let config1 = r.read_u8()?;
        let timer_int = r.read_u32()?;
        let msr = r.read_u8()?;
        let config3 = r.read_u8()?;
        let config4 = r.read_u8()?;
        let mulint = r.read_u16()?;
        let bmcr = r.read_u16()?;
        let anar = r.read_u16()?;
        let nwaytr = r.read_u16()?;
        let cscr = r.read_u16()?;
        let mut pm_regs = [0u8; PM_REGS_LEN]; r.read_raw(&mut pm_regs)?;
        let config5 = r.read_u8()?;
        let mut words = [0u16; 64]; for w in &mut words { *w = r.read_u16()?; }
        let eeprom = Eeprom9346 {
            words,
            cs: r.read_bool()?,
            sk: r.read_bool()?,
            shift_in: r.read_u16()?,
            in_bits: r.read_u8()?,
            out_word: r.read_u16()?,
            out_bits: r.read_u8()?,
            do_bit: r.read_bool()?,
        };
        let irq_signalled = r.read_bool()?;
        let pic_raised = r.read_opt_u8()?;
        let tx_needs_tick = r.read_bool()?;
        let work_hint = Arc::new(AtomicBool::new(false));
        let state = Rtl8139State {
            pci_addr, trace: None, pci_command, bar0, bar1, cache_line_size, latency_timer, irq_line,
            mac, mar, tsd, tsad, rbstart, cr, capr, cbr, imr, isr, tcr, rcr, tctr, mpc,
            tctr_start: std::time::Instant::now(),
            cfg9346, config0, config1, timer_int, msr, config3, config4, mulint,
            bmcr, anar, nwaytr, cscr, pm_regs, config5, eeprom,
            irq_signalled, pic_raised, tx_needs_tick, work_hint: work_hint.clone(),
            nat: NatStack::new(allow_host_io),
        };
        work_hint.store(state.work_needed(), Ordering::Release);
        Ok(Self { state: Arc::new(Mutex::new(state)), work_hint })
    }

    #[inline]
    pub fn has_work_hint(&self) -> bool {
        self.work_hint.load(Ordering::Acquire)
    }

    pub fn reset_hardware(&mut self) {
        self.state.lock().unwrap().reset_hardware();
    }

    pub fn io_base(&self) -> u16 {
        self.state.lock().unwrap().io_base()
    }

    pub fn mmio_base(&self) -> u32 {
        self.state.lock().unwrap().bar1
    }

    pub fn mmio_enabled(&self) -> bool {
        self.state.lock().unwrap().mmio_enabled()
    }

    pub fn sync_mmio(&self, ram: &mut Ram) {
        if self.mmio_enabled() {
            let base = self.mmio_base();
            let dev: Arc<Mutex<dyn MmioDevice + Send>> = self.state.clone();
            ram.map_mmio(Some((base, 0x100, dev)));
        } else {
            ram.map_mmio(None);
        }
    }

    pub fn take_tx_needs_tick(&mut self) -> bool {
        let mut s = self.state.lock().unwrap();
        let needed = std::mem::take(&mut s.tx_needs_tick);
        if needed {
            s.update_work_hint();
        }
        needed
    }

    pub fn irq_line(&self) -> u8 {
        self.state.lock().unwrap().irq_line
    }

    pub fn handles_io(&self, port: u16) -> bool {
        self.state.lock().unwrap().handles_io(port)
    }

    pub fn irq_active(&self) -> bool {
        self.state.lock().unwrap().irq_active()
    }

    pub fn irq_pending(&self) -> bool {
        self.state.lock().unwrap().irq_pending()
    }

    pub fn note_pic_raised(&mut self, irq: u8) {
        let mut s = self.state.lock().unwrap();
        s.pic_raised = Some(irq);
        s.update_work_hint();
    }

    pub fn sync_pic_lower(&mut self, pic: &mut crate::ports::pic::Pair, audio_irq_asserted: bool) {
        let mut s = self.state.lock().unwrap();
        if let Some(raised) = s.pic_raised {
            if !s.irq_active() || s.irq_line != raised {
                s.pic_raised = None;
                s.update_work_hint();
                if (8..=15).contains(&raised) {
                    if !(raised == 10 && audio_irq_asserted) {
                        pic.lower_slave(raised - 8);
                    }
                } else if (3..=7).contains(&raised) {
                    pic.lower_master(raised);
                }
            }
        }
    }

    pub fn mark_irq_signalled(&mut self) {
        self.state.lock().unwrap().mark_irq_signalled();
    }

    pub fn tick(&mut self, ram: &mut Ram, force_poll: bool) {
        self.state.lock().unwrap().tick(ram, force_poll);
    }

    pub fn pci_read(&self, port: u16, width: u8) -> u32 {
        self.state.lock().unwrap().pci_read(port, width)
    }

    pub fn pci_write(&mut self, port: u16, width: u8, value: u32) {
        self.state.lock().unwrap().pci_write(port, width, value);
    }

    pub(crate) fn trace_pci_read(&self, reg: u8, width: u8, value: u32) {
        self.state.lock().unwrap().trace_pci_read(reg, width, value);
    }

    pub(crate) fn write_config(&mut self, address: u32, port: u16, width: u8, value: u32) {
        self.state.lock().unwrap().write_config(address, port, width, value);
    }

    pub(crate) fn pci_config_read_dword(&self, bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
        self.state.lock().unwrap().pci_config_read_dword(bus, dev, func, reg)
    }

    pub fn io_read(&mut self, port: u16, width: u8) -> u32 {
        self.state.lock().unwrap().io_read(port, width)
    }

    pub fn io_write(&mut self, port: u16, width: u8, value: u32, ram: &mut Ram) {
        self.state.lock().unwrap().io_write(port, width, value, ram);
    }
}

impl Rtl8139State {
    fn new(allow_host_io: bool, work_hint: Arc<AtomicBool>) -> Self {
        let mut dev = Self {
            pci_addr: 0,
            trace: std::env::var_os("PIL_NET_LOG").map(|_| Default::default()),
            pci_command: 0x0007, // I/O + Memory + bus master enabled
            bar0: u32::from(DEFAULT_IO_BASE),
            bar1: DEFAULT_MMIO_BASE,
            cache_line_size: 0,
            latency_timer: 0,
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
            tcr: RTL8139D_HWVER, // RTL8139D hardware version ID
            rcr: 0,
            tctr: 0,
            tctr_start: std::time::Instant::now(),
            mpc: 0,
            cfg9346: 0,
            config0: 0,
            config1: 0,
            timer_int: 0,
            msr: 0,
            config3: 0,
            config4: 0,
            mulint: 0,
            bmcr: BMCR_DEFAULT,
            anar: 0x01e1,
            nwaytr: 0,
            cscr: CSCR_LINK_DEFAULT,
            pm_regs: [0; PM_REGS_LEN],
            config5: 0,
            eeprom: Eeprom9346::new(GUEST_MAC),
            irq_signalled: false,
            pic_raised: None,
            tx_needs_tick: false,
            work_hint,
            nat: NatStack::new(allow_host_io),
        };
        trace!(dev, State, "attached 00:03.0 id=10ec:8139 cmd={:04x} BAR0={:04x} BAR1={:08x} IRQ{} host_io={allow_host_io}", dev.pci_command, dev.io_base(), dev.bar1, dev.irq_line);
        dev.soft_reset();
        dev
    }

    // Nominal 33 MHz PCI clock, measured using monotonic host time.
    // Saved state stores a sampled count and resumes from that value.
    fn tctr_after(&self, elapsed: std::time::Duration) -> u32 {
        self.tctr.wrapping_add((elapsed.as_nanos() * 33 / 1000) as u32)
    }

    fn tctr_now(&self) -> u32 {
        self.tctr_after(self.tctr_start.elapsed())
    }

    fn reset_hardware(&mut self) {
        self.pci_addr = 0;
        self.pci_command = 0x0007;
        self.bar0 = u32::from(DEFAULT_IO_BASE);
        self.bar1 = DEFAULT_MMIO_BASE;
        self.cache_line_size = 0;
        self.latency_timer = 0;
        self.irq_line = DEFAULT_IRQ_LINE;
        self.mac = GUEST_MAC;
        self.mar = [0; 8];
        self.tsad = [0; 4];
        self.rbstart = 0;
        self.tcr = RTL8139D_HWVER;
        self.rcr = 0;
        self.tctr = 0;
        self.tctr_start = std::time::Instant::now();
        self.mpc = 0;
        self.cfg9346 = 0;
        self.config0 = 0;
        self.config1 = 0;
        self.timer_int = 0;
        self.msr = 0;
        self.config3 = 0;
        self.config4 = 0;
        self.mulint = 0;
        self.bmcr = BMCR_DEFAULT;
        self.anar = 0x01e1;
        self.nwaytr = 0;
        self.cscr = CSCR_LINK_DEFAULT;
        self.pm_regs = [0; PM_REGS_LEN];
        self.config5 = 0;
        self.eeprom = Eeprom9346::new(GUEST_MAC);
        self.tx_needs_tick = false;
        self.soft_reset();
        self.nat.reset();
    }

    fn work_needed(&self) -> bool {
        self.tx_needs_tick || self.pic_raised.is_some() || self.irq_active()
    }

    fn update_work_hint(&self) {
        self.work_hint.store(self.work_needed(), Ordering::Release);
    }

    fn soft_reset(&mut self) {
        self.tsd = [0x2000; 4];
        self.cr = 0x01; // BUFE=1, TE=0, RE=0, RST=0
        self.capr = 0xfff0;
        self.cbr = 0;
        self.imr = 0;
        self.isr = 0;
        self.irq_signalled = false;
        self.pic_raised = None;
        self.update_work_hint();
    }

    fn tsad_status(&self) -> u16 {
        let mut status = 0u16;
        for i in 0..4 {
            let tsd = self.tsd[i];
            if tsd & (1 << 13) != 0 {
                status |= 1 << i; // OWN
            }
            if tsd & (1 << 30) != 0 {
                status |= 1 << (4 + i); // TABT
            }
            if tsd & (1 << 14) != 0 {
                status |= 1 << (8 + i); // TUN
            }
            if tsd & (1 << 15) != 0 {
                status |= 1 << (12 + i); // TOK
            }
        }
        status
    }

    fn io_base(&self) -> u16 {
        self.bar0 as u16
    }

    fn mmio_enabled(&self) -> bool {
        (self.pci_command & 2 != 0) && (0x4000_0000..0xfef0_0000).contains(&self.bar1)
    }

    fn handles_io(&self, port: u16) -> bool {
        (self.pci_command & 1 != 0)
            && (0x0400..=0xff00).contains(&self.bar0)
            && u32::from(port).wrapping_sub(self.bar0) < 0x100
    }

    fn irq_active(&self) -> bool {
        (self.isr & self.imr) != 0
    }

    fn irq_pending(&self) -> bool {
        self.irq_active() && !self.irq_signalled
    }

    fn mark_irq_signalled(&mut self) {
        self.irq_signalled = true;
        self.pic_raised = None;
        self.update_work_hint();
        trace!(self, Irq, "IRQ{} delivered ISR={:04x} IMR={:04x}", self.irq_line, self.isr, self.imr);
    }

    fn raise_isr(&mut self, bits: u16) {
        self.isr |= bits;
        trace!(self, Irq, "status raised={bits:04x} ISR={:04x} IMR={:04x} active={}", self.isr, self.imr, self.irq_active());
        if (self.isr & self.imr) != 0 {
            self.irq_signalled = false;
        }
        self.update_work_hint();
    }

    fn refresh_irq(&mut self) {
        trace!(self, Irq, "mask/ack ISR={:04x} IMR={:04x} active={}", self.isr, self.imr, self.irq_active());
        // PCI interrupts are level-triggered: whenever ISR/IMR is written,
        // allow a new IRQ edge if any unmasked status bits remain active.
        self.irq_signalled = false;
        self.update_work_hint();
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

    pub(crate) fn write_config(&mut self, address: u32, port: u16, width: u8, value: u32) {
        let bus = ((address >> 16) & 0xff) as u8;
        let dev = ((address >> 11) & 0x1f) as u8;
        let func = ((address >> 8) & 0x07) as u8;
        if bus != 0 || dev != PCI_NIC_DEV || func != 0 {
            return;
        }
        let reg = ((address & 0xfc) as u16 + (port - 0x0cfc)) as u8;
        trace!(self, Pci, "write reg={reg:02x} bytes={width} value={value:08x}");
        let reg_dword = (address & 0xfc) as u8;
        let shift = u32::from((port - 0x0cfc) * 8);
        let bits = width_mask(width) << shift;
        let old = self.pci_config_read_dword(0, PCI_NIC_DEV, 0, reg_dword);
        let merged = (old & !bits) | ((value & width_mask(width)) << shift);
        match reg_dword {
            0x04 => {
                let next = (merged as u16) & 0x0147;
                if next != self.pci_command {
                    trace!(self, State, "PCI cmd write {next:04x}");
                }
                self.pci_command = next;
            }
            0x0c => {
                self.cache_line_size = merged as u8;
                self.latency_timer = (merged >> 8) as u8;
            }
            0x10 => {
                let next = merged & !0xff;
                if next != self.bar0 {
                    trace!(self, State, "PCI BAR0 write {next:08x}");
                }
                self.bar0 = next;
            }
            0x14 => {
                let next = merged & !0xff;
                if next != self.bar1 {
                    trace!(self, State, "PCI BAR1 write {next:08x}");
                }
                self.bar1 = next;
            }
            0x3c => {
                self.irq_line = merged as u8;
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
                0x04 => 0x0280_0000 | u32::from(self.pci_command),
                0x08 => 0x0200_0000 | u32::from(RTL8139D_REVISION), // Ethernet controller
                0x0c => u32::from(self.cache_line_size) | (u32::from(self.latency_timer) << 8),
                0x10 => self.bar0 | 1,
                0x14 => self.bar1,
                0x2c => 0x8139_10ec, // Subsystem ID/Vendor
                0x3c => 0x0000_0100 | u32::from(self.irq_line), // INTA#, IRQ line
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
        let off = port.wrapping_sub(self.io_base());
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

    fn read_reg_byte(&self, off: u16, tctr_sample: u32) -> u8 {
        match off {
            0x00..=0x05 => self.mac[usize::from(off)],
            0x08..=0x0f => self.mar[usize::from(off - 0x08)],
            0x10..=0x1f => {
                let idx = usize::from((off - 0x10) / 4);
                let shift = ((off - 0x10) % 4) * 8;
                (self.tsd[idx] >> shift) as u8
            }
            0x20..=0x2f => {
                let idx = usize::from((off - 0x20) / 4);
                let shift = ((off - 0x20) % 4) * 8;
                (self.tsad[idx] >> shift) as u8
            }
            0x30..=0x33 => (self.rbstart >> ((off - 0x30) * 8)) as u8,
            0x37 => (self.cr & !0x01) | u8::from(self.rx_empty()),
            0x38 => self.capr as u8,
            0x39 => (self.capr >> 8) as u8,
            0x3a => self.cbr as u8,
            0x3b => (self.cbr >> 8) as u8,
            0x3c => self.imr as u8,
            0x3d => (self.imr >> 8) as u8,
            0x3e => self.isr as u8,
            0x3f => (self.isr >> 8) as u8,
            0x40..=0x43 => (self.tcr >> ((off - 0x40) * 8)) as u8,
            0x44..=0x47 => (self.rcr >> ((off - 0x44) * 8)) as u8,
            0x48..=0x4b => (tctr_sample >> ((off - 0x48) * 8)) as u8,
            0x4c..=0x4f => (self.mpc >> ((off - 0x4c) * 8)) as u8,
            0x50 => (self.cfg9346 & !0x01) | u8::from(self.eeprom.do_bit()),
            0x51 => self.config0,
            0x52 => self.config1,
            0x54..=0x57 => (self.timer_int >> ((off - 0x54) * 8)) as u8,
            0x58 => self.msr & 0xc0, // LINKB=0 (link up), SPEED_10=0 (100Mbps)
            0x59 => self.config3,
            0x5a => self.config4,
            0x5c => self.mulint as u8,
            0x5d => (self.mulint >> 8) as u8,
            0x5e => RTL8139D_REVISION, // RERID (RTL8139D)
            0x60 => self.tsad_status() as u8,
            0x61 => (self.tsad_status() >> 8) as u8,
            0x62 => self.bmcr as u8,
            0x63 => (self.bmcr >> 8) as u8,
            0x64 => 0x2d, // BMSR low: 100Base-TX, auto-neg done, link up
            0x65 => 0x78, // BMSR high
            0x66 => self.anar as u8,
            0x67 => (self.anar >> 8) as u8,
            0x68 => 0xe1, // ANLPAR low
            0x69 => 0x45, // ANLPAR high
            0x6a => 0x01, // ANER low: LP_NW_ABLE
            0x6b => 0x00,
            0x70 => self.nwaytr as u8,
            0x71 => (self.nwaytr >> 8) as u8,
            0x74 => (self.cscr | CSCR_LINK_DEFAULT) as u8,
            0x75 => ((self.cscr | CSCR_LINK_DEFAULT) >> 8) as u8,
            0x84..=0xd7 => self.pm_regs[usize::from(off - PM_REGS_BASE)],
            0xd8 => self.config5,
            _ => 0,
        }
    }

    fn read_reg(&self, off: u16, width: u8) -> u32 {
        // Latch once for the entire I/O or MMIO transaction; byte-by-byte
        // samples can tear when the low byte rolls over.
        let sample = if off <= 0x4b && off.saturating_add(u16::from(width)) > 0x48 {
            self.tctr_now()
        } else { 0 };
        self.read_reg_sampled(off, width, sample)
    }

    fn read_reg_sampled(&self, off: u16, width: u8, sample: u32) -> u32 {
        let mut out = 0u32;
        for i in 0..u16::from(width) {
            out |= u32::from(self.read_reg_byte(off.wrapping_add(i), sample)) << (i * 8);
        }
        out
    }

    fn io_read(&mut self, port: u16, width: u8) -> u32 {
        let off = port.wrapping_sub(self.io_base());
        let out = self.read_reg(off, width);
        self.trace_port(port, width, out, true);
        out
    }

    fn write_reg_byte(&mut self, off: u16, byte: u8, irq_touched: &mut bool, tcr_touched: &mut bool) {
        match off {
            0x00..=0x05 => self.mac[usize::from(off)] = byte,
            0x08..=0x0f => self.mar[usize::from(off - 0x08)] = byte,
            0x10..=0x1f => {
                let idx = usize::from((off - 0x10) / 4);
                let shift = ((off - 0x10) % 4) * 8;
                self.tsd[idx] = (self.tsd[idx] & !(0xffu32 << shift)) | (u32::from(byte) << shift);
            }
            0x20..=0x2f => {
                let idx = usize::from((off - 0x20) / 4);
                let shift = ((off - 0x20) % 4) * 8;
                self.tsad[idx] = (self.tsad[idx] & !(0xffu32 << shift)) | (u32::from(byte) << shift);
            }
            0x30..=0x33 => {
                let shift = (off - 0x30) * 8;
                self.rbstart = (self.rbstart & !(0xffu32 << shift)) | (u32::from(byte) << shift);
            }
            0x37 => {
                trace!(self, State, "CR write {byte:02x}");
                if byte & 0x10 != 0 {
                    self.soft_reset();
                } else {
                    if byte & 0x08 == 0 {
                        self.capr = 0xfff0;
                        self.cbr = 0;
                    }
                    self.cr = (self.cr & 0x01) | (byte & 0x0c);
                }
            }
            0x38 => self.capr = (self.capr & 0xff00) | u16::from(byte),
            0x39 => self.capr = (self.capr & 0x00ff) | (u16::from(byte) << 8),
            0x3c => {
                self.imr = (self.imr & 0xff00) | u16::from(byte);
                *irq_touched = true;
            }
            0x3d => {
                self.imr = (self.imr & 0x00ff) | (u16::from(byte) << 8);
                *irq_touched = true;
            }
            0x3e => {
                self.isr &= !u16::from(byte);
                *irq_touched = true;
            }
            0x3f => {
                self.isr &= !(u16::from(byte) << 8);
                *irq_touched = true;
            }
            0x40..=0x43 => {
                let shift = (off - 0x40) * 8;
                self.tcr = (self.tcr & !(0xffu32 << shift)) | (u32::from(byte) << shift);
                *tcr_touched = true;
            }
            0x44..=0x47 => {
                let shift = (off - 0x44) * 8;
                self.rcr = (self.rcr & !(0xffu32 << shift)) | (u32::from(byte) << shift);
            }
            0x48..=0x4b => {
                // The data sheet defines a counter restart on write.
                self.tctr = 0;
                self.tctr_start = std::time::Instant::now();
            }
            0x4c..=0x4f => self.mpc = 0,
            0x50 => {
                self.cfg9346 = byte;
                if byte & 0xc0 == 0x80 {
                    self.eeprom.write(byte);
                } else {
                    self.eeprom.deselect();
                }
            }
            0x51 => self.config0 = byte,
            0x52 => self.config1 = byte,
            0x54..=0x57 => {
                let shift = (off - 0x54) * 8;
                self.timer_int = (self.timer_int & !(0xffu32 << shift)) | (u32::from(byte) << shift);
            }
            0x58 => self.msr = byte & 0xc0,
            0x59 => self.config3 = byte,
            0x5a => self.config4 = byte,
            0x5c => self.mulint = (self.mulint & 0xff00) | u16::from(byte),
            0x5d => self.mulint = (self.mulint & 0x00ff) | (u16::from(byte) << 8),
            0x62 => self.bmcr = ((self.bmcr & 0xff00) | u16::from(byte)) & !0x8200,
            0x63 => self.bmcr = ((self.bmcr & 0x00ff) | (u16::from(byte) << 8)) & !0x8200,
            0x66 => self.anar = (self.anar & 0xff00) | u16::from(byte),
            0x67 => self.anar = (self.anar & 0x00ff) | (u16::from(byte) << 8),
            0x70 => self.nwaytr = (self.nwaytr & 0xff00) | u16::from(byte),
            0x71 => self.nwaytr = (self.nwaytr & 0x00ff) | (u16::from(byte) << 8),
            0x74 => self.cscr = (self.cscr & 0xff00) | u16::from(byte),
            0x75 => self.cscr = (self.cscr & 0x00ff) | (u16::from(byte) << 8),
            0x84..=0xd7 => self.pm_regs[usize::from(off - PM_REGS_BASE)] = byte,
            0xd8 => self.config5 = byte,
            _ => {}
        }
    }

    fn write_reg(&mut self, off: u16, width: u8, value: u32, read_phys: impl Fn(u32) -> u8) -> bool {
        let mut irq_touched = false;
        let mut tcr_touched = false;
        let prev_imr = self.imr;
        let prev_rbstart = self.rbstart;
        let prev_rcr = self.rcr;
        for i in 0..u16::from(width) {
            let byte = (value >> (i * 8)) as u8;
            self.write_reg_byte(off.wrapping_add(i), byte, &mut irq_touched, &mut tcr_touched);
        }
        if tcr_touched {
            self.tcr = (self.tcr & !(HWVER_MASK | 1)) | RTL8139D_HWVER;
        }
        if self.rbstart != prev_rbstart {
            trace!(self, State, "RBSTART={:08x}", self.rbstart);
        }
        if self.rcr != prev_rcr {
            trace!(
                self,
                State,
                "RCR write {:08x} (ring={}K wrap={})",
                self.rcr,
                self.rx_ring_size_for(self.rcr) / 1024,
                (self.rcr >> 7) & 1
            );
        }
        if irq_touched {
            if self.imr != prev_imr {
                trace!(self, State, "IMR write {:04x}", self.imr);
            }
            self.refresh_irq();
        }
        let mut tx_triggered = false;
        if (0x10..=0x1f).contains(&off) {
            let idx = usize::from((off - 0x10) / 4);
            let start = usize::from((off - 0x10) % 4);
            let triggers = width == 4 || (start <= 1 && start + usize::from(width) > 1);
            if triggers {
                let tsd = self.tsd[idx];
                let size = (tsd & 0x1fff) as usize;
                // OWN=0 triggers DMA transmit when TE=1.
                if tsd & 0x2000 == 0 && size > 0 && self.cr & 0x04 != 0 {
                    let addr = self.tsad[idx];
                    trace!(self, State, "TX desc={idx} addr={addr:08x} size={size}");
                    let mut frame = vec![0u8; size];
                    for (i, slot) in frame.iter_mut().enumerate() {
                        *slot = read_phys(addr.wrapping_add(i as u32));
                    }
                    self.nat.tx_frame(&frame);
                    // Preserve ERTXTH (bits 21:16) and size (bits 12:0), set OWN=1 | TOK=1.
                    self.tsd[idx] = (tsd & 0x003f_1fff) | 0xa000;
                    self.raise_isr(0x0004); // TOK
                    tx_triggered = true;
                }
            }
        }
        tx_triggered
    }

    fn io_write(&mut self, port: u16, width: u8, value: u32, ram: &mut Ram) {
        let off = port.wrapping_sub(self.io_base());
        self.trace_port(port, width, value, false);
        let tx = if (0x10..=0x1f).contains(&off) {
            ram.physical(|phys_ram| {
                self.write_reg(off, width, value, |addr| {
                    phys_ram.load(addr, MemWidth::Byte).unwrap_or(0) as u8
                })
            })
        } else {
            self.write_reg(off, width, value, |_| 0)
        };
        let _ = tx;
    }
}

impl MmioDevice for Rtl8139State {
    fn mmio_read(&mut self, offset: u32, width: u8) -> u32 {
        let off = offset as u16;
        let out = self.read_reg(off, width);
        if let Some(t) = &self.trace {
            if off == 0x50 && width == 1 {
                t.log(Group::Eeprom, format_args!("MMIO-R addr={:08x} CFG9346={out:02x} mode={} CS={} CLK={} DI={} DO={}",
                    self.bar1.wrapping_add(offset), out >> 6, (out >> 3) & 1, (out >> 2) & 1, (out >> 1) & 1, out & 1));
            } else {
                t.log(Group::Read, format_args!("MMIO-R addr={:08x} reg={off:02x} bytes={width} value={out:08x}",
                    self.bar1.wrapping_add(offset)));
            }
        }
        out
    }

    fn mmio_write(&mut self, offset: u32, width: u8, value: u32, phys_ram: &[u8]) {
        let off = offset as u16;
        let value = value & width_mask(width);
        if let Some(t) = &self.trace {
            if off == 0x50 && width == 1 {
                t.log(Group::Eeprom, format_args!("MMIO-W addr={:08x} CFG9346={value:02x} mode={} CS={} CLK={} DI={} DO={}",
                    self.bar1.wrapping_add(offset), value >> 6, (value >> 3) & 1, (value >> 2) & 1, (value >> 1) & 1, value & 1));
            } else {
                t.log(Group::Write, format_args!("MMIO-W addr={:08x} reg={off:02x} bytes={width} value={value:08x}",
                    self.bar1.wrapping_add(offset)));
            }
        }
        let tx = self.write_reg(off, width, value, |addr| phys_ram.get(addr as usize).copied().unwrap_or(0));
        if tx {
            self.tx_needs_tick = true;
            self.update_work_hint();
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

pub(crate) fn ethernet_crc32(data: &[u8]) -> u32 {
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
    fn rtl8139_timer_advances_wraps_and_reads_coherently() {
        use std::time::Duration;
        let mut nic = Rtl8139::new(false);
        let mut ram = Ram::new(65536);
        let base = nic.io_base();
        {
            let mut s = nic.state.lock().unwrap();
            s.tctr = u32::MAX - 15;
            assert_eq!(s.tctr_after(Duration::from_micros(1)), 17);
            let sample = 0x01ff_fffe;
            assert_eq!(s.read_reg_sampled(0x48, 4, sample), sample);
            assert_eq!(s.read_reg_sampled(0x49, 2, sample), 0xffff);
        }
        nic.io_write(base + 0x48, 4, 0xdead_beef, &mut ram);
        let s = nic.state.lock().unwrap();
        assert_eq!(s.tctr, 0);
        assert_eq!(s.tctr_after(Duration::from_millis(1)), 33_000);
    }

    #[test]
    fn rtl8139_trace_is_passive_and_budgets_are_independent() {
        use std::sync::atomic::Ordering::Relaxed;
        let mut plain = Rtl8139::new(false);
        plain.state.lock().unwrap().trace = None;
        let mut traced = plain.clone();
        let trace = std::sync::Arc::new(Trace::default());
        traced.state.lock().unwrap().trace = Some(trace.clone());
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
            nic.state.lock().unwrap().raise_isr(1);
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
    fn rtl8139d_identity_survives_driver_writes_and_reset() {
        let mut nic = Rtl8139::new(false);
        let mut ram = Ram::new(65536);
        let base = nic.io_base();
        nic.pci_write(0xcf8, 4, 0x8000_1808);
        assert_eq!(nic.pci_read(0xcfc, 4), 0x0200_0010);
        for value in [0, u32::MAX] {
            nic.io_write(base + 0x40, 4, value, &mut ram);
            assert_eq!(nic.io_read(base + 0x40, 4) & 0x7cc0_0000, 0x7440_0000);
        }
        nic.io_write(base + 0x37, 1, 0x10, &mut ram);
        assert_eq!(nic.pci_read(0xcfc, 1), 0x10);
        assert_eq!(nic.io_read(base + 0x5e, 1), 0x10);
        // Soft reset retains writable TxConfig fields. Hardware reset clears them.
        assert_eq!(nic.io_read(base + 0x40, 4) & 0x7cc0_0000, 0x7440_0000);
        nic.reset_hardware();
        assert_eq!(nic.io_read(base + 0x40, 4), 0x7440_0000);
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
        {
            let mut s = nic.state.lock().unwrap();
            s.cbr = 0xffe0;
            s.capr = 0xffd0;
        }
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

    fn eeprom_read_word(nic: &mut Rtl8139, ram: &mut Ram, addr: u8) -> u16 {
        let base = nic.io_base();
        let mode = 0x80u32; // EEM1=1, EEM0=0 (93C46 programming mode)
        let cs = 0x08u32;
        let sk = 0x04u32;
        let di = 0x02u32;
        let clock = |nic: &mut Rtl8139, ram: &mut Ram, bit: bool| {
            let v = mode | cs | if bit { di } else { 0 };
            nic.io_write(base + 0x50, 1, v, ram);
            nic.io_write(base + 0x50, 1, v | sk, ram);
            let out = nic.io_read(base + 0x50, 1) & 1;
            nic.io_write(base + 0x50, 1, v, ram);
            out
        };
        nic.io_write(base + 0x50, 1, mode, ram);
        nic.io_write(base + 0x50, 1, mode | cs, ram);
        // Start (1), READ opcode (10), 6-bit address MSB first.
        for bit in [true, true, false] {
            clock(nic, ram, bit);
        }
        for shift in (0..6).rev() {
            clock(nic, ram, (addr >> shift) & 1 != 0);
        }
        // Dummy 0 bit right after address.
        assert_eq!(nic.io_read(base + 0x50, 1) & 1, 0);
        let mut word = 0u16;
        for _ in 0..16 {
            word = (word << 1) | (clock(nic, ram, false) as u16);
        }
        nic.io_write(base + 0x50, 1, 0, ram);
        word
    }

    #[test]
    fn tsad_reflects_own_and_tok_across_all_descriptors() {
        let mut nic = Rtl8139::new(false);
        let mut ram = Ram::new(256 * 1024);
        let base = nic.io_base();
        nic.io_write(base + 0x37, 1, 0x10, &mut ram);
        // After reset all four OWN bits (0..3) are set and TOK bits (12..15) are clear.
        assert_eq!(nic.io_read(base + 0x60, 2), 0x000f);
        nic.io_write(base + 0x37, 1, 0x0c, &mut ram); // TE | RE
        ram.write_bytes(0x20000, &[0u8; 60]).unwrap();
        let expected = [0x100fu32, 0x300f, 0x700f, 0xf00f];
        for i in 0..4u16 {
            let ertxth = (u32::from(i) + 1) << 16;
            nic.io_write(base + 0x20 + i * 4, 4, 0x20000, &mut ram);
            nic.io_write(base + 0x10 + i * 4, 4, ertxth | 60, &mut ram);
            assert_eq!(nic.io_read(base + 0x60, 2), expected[usize::from(i)]);
            assert_eq!(nic.io_read(base + 0x10 + i * 4, 4), ertxth | 0xa000 | 60);
        }
    }

    #[test]
    fn multi_width_io_and_rx_disable_reset() {
        let mut nic = Rtl8139::new(false);
        let mut ram = Ram::new(256 * 1024);
        let base = nic.io_base();
        nic.io_write(base + 0x37, 1, 0x10, &mut ram);
        nic.io_write(base + 0x30, 4, 0x10000, &mut ram);
        nic.io_write(base + 0x44, 4, 0x0000_000f, &mut ram);
        // Byte/word writes to IMR and ISR.
        nic.io_write(base + 0x3c, 1, 0x05, &mut ram);
        nic.io_write(base + 0x3d, 1, 0x80, &mut ram);
        assert_eq!(nic.io_read(base + 0x3c, 2), 0x8005);
        assert_eq!(nic.io_read(base + 0x3d, 1), 0x80);
        nic.state.lock().unwrap().raise_isr(0x0005);
        nic.io_write(base + 0x3e, 1, 0x04, &mut ram);
        assert_eq!(nic.io_read(base + 0x3e, 2), 0x0001);
        nic.io_write(base + 0x3c, 4, 0x0001_000f, &mut ram);
        assert_eq!(nic.io_read(base + 0x3c, 4), 0x0000_000f);
        // Byte write to TCR low byte clears CLRABT (bit 0) without clobbering HWVERID.
        nic.io_write(base + 0x40, 1, 0x01, &mut ram);
        assert_eq!(nic.io_read(base + 0x40, 4), 0x7440_0000);
        // Byte-by-byte MAC write actually updates self.mac.
        nic.io_write(base + 0x00, 1, 0x02, &mut ram);
        nic.io_write(base + 0x01, 1, 0xaa, &mut ram);
        assert_eq!(nic.io_read(base + 0x00, 2), 0xaa02);
        // Clearing RE in CR resets CAPR and CBR and restores BUFE=1.
        nic.io_write(base + 0x37, 1, 0x0c, &mut ram);
        {
            let mut s = nic.state.lock().unwrap();
            s.cbr = 0x100;
            s.capr = 0x0020;
        }
        assert_eq!(nic.io_read(base + 0x37, 1) & 1, 0);
        nic.io_write(base + 0x37, 1, 0x04, &mut ram); // TE=1, RE=0
        assert_eq!(nic.io_read(base + 0x38, 2), 0xfff0);
        assert_eq!(nic.io_read(base + 0x3a, 2), 0x0000);
        assert_eq!(nic.io_read(base + 0x37, 1) & 1, 1);
    }

    #[test]
    fn phy_link_config_and_eeprom_registers() {
        let mut nic = Rtl8139::new(false);
        let mut ram = Ram::new(256 * 1024);
        let base = nic.io_base();
        assert_eq!(nic.io_read(base + 0x5e, 1), 0x10); // RERID
        assert_eq!(nic.io_read(base + 0x62, 2), BMCR_DEFAULT as u32);
        assert_eq!(nic.io_read(base + 0x6a, 2), 0x0001); // ANER: LP_NW_ABLE
        assert_eq!(nic.io_read(base + 0x74, 2), CSCR_LINK_DEFAULT as u32);
        // BMCR clears self-clearing Reset (bit 15) and Restart Auto-Neg (bit 9).
        nic.io_write(base + 0x62, 2, 0x9200, &mut ram);
        assert_eq!(nic.io_read(base + 0x62, 2), 0x1000);
        // Config3/4/5 and PM register round-trip.
        nic.io_write(base + 0x59, 1, 0x31, &mut ram);
        nic.io_write(base + 0x5a, 1, 0x12, &mut ram);
        nic.io_write(base + 0xd8, 1, 0x04, &mut ram);
        nic.io_write(base + 0x84, 4, 0x1234_5678, &mut ram);
        nic.io_write(base + 0xc4, 4, 0xdead_beef, &mut ram);
        assert_eq!(nic.io_read(base + 0x59, 1), 0x31);
        assert_eq!(nic.io_read(base + 0x5a, 1), 0x12);
        assert_eq!(nic.io_read(base + 0xd8, 1), 0x04);
        assert_eq!(nic.io_read(base + 0x84, 4), 0x1234_5678);
        assert_eq!(nic.io_read(base + 0xc4, 4), 0xdead_beef);
        // 93C46 EEPROM bit-bang reads ID words and MAC address.
        assert_eq!(eeprom_read_word(&mut nic, &mut ram, 0), 0x8129);
        assert_eq!(eeprom_read_word(&mut nic, &mut ram, 1), 0x10ec);
        assert_eq!(eeprom_read_word(&mut nic, &mut ram, 2), 0x8139);
        assert_eq!(eeprom_read_word(&mut nic, &mut ram, 7), u16::from_le_bytes([GUEST_MAC[0], GUEST_MAC[1]]));
        assert_eq!(eeprom_read_word(&mut nic, &mut ram, 8), u16::from_le_bytes([GUEST_MAC[2], GUEST_MAC[3]]));
        assert_eq!(eeprom_read_word(&mut nic, &mut ram, 9), u16::from_le_bytes([GUEST_MAC[4], GUEST_MAC[5]]));
    }

    #[test]
    fn pci_config_byte_writes_and_flexible_bar0_probing() {
        let mut nic = Rtl8139::new(false);
        let mut ram = Ram::new(64 * 1024);
        // Status bit 4 (Capabilities List) must be clear; I/O, Mem and Bus Master enabled.
        nic.pci_write(0x0cf8, 4, 0x8000_1804);
        assert_eq!(nic.pci_read(0x0cfc, 4), 0x0280_0007);
        // Byte write to Command (04h) preserves high status bits and masks command bits.
        nic.pci_write(0x0cfc, 1, 0x05);
        assert_eq!(nic.pci_read(0x0cfc, 4), 0x0280_0005);
        nic.pci_write(0x0cfc, 1, 0x07);
        assert_eq!(nic.pci_read(0x0cfc, 4), 0x0280_0007);
        // Byte write to Latency Timer (0Dh).
        nic.pci_write(0x0cf8, 4, 0x8000_180c);
        nic.pci_write(0x0cfd, 1, 0x80);
        assert_eq!(nic.pci_read(0x0cfc, 4), 0x0000_8000);
        // Flexible BAR0 probing (0xffff_fffc and 0x0000_ffff).
        nic.pci_write(0x0cf8, 4, 0x8000_1810);
        nic.pci_write(0x0cfc, 4, 0xffff_fffc);
        assert_eq!(nic.pci_read(0x0cfc, 4), 0xffff_ff01);
        nic.pci_write(0x0cfc, 4, 0x0000_ffff);
        assert_eq!(nic.pci_read(0x0cfc, 4), 0x0000_ff01);
        // BAR0 below 0x1000 is valid (e.g. 0x0400).
        nic.pci_write(0x0cfc, 4, 0x0401);
        assert_eq!(nic.io_base(), 0x0400);
        assert!(nic.handles_io(0x0437));
        // BAR0 = 0 disables decoding.
        nic.pci_write(0x0cfc, 4, 0x0000);
        assert!(!nic.handles_io(0x0037));
        // IRQ line rewrite + reset_hardware restoration.
        nic.pci_write(0x0cf8, 4, 0x8000_183c);
        nic.pci_write(0x0cfc, 1, 10);
        assert_eq!(nic.irq_line(), 10);
        nic.io_write(0x043c, 2, 0x0005, &mut ram);
        nic.reset_hardware();
        assert_eq!(nic.io_base(), DEFAULT_IO_BASE);
        assert_eq!(nic.irq_line(), DEFAULT_IRQ_LINE);
        assert_eq!(nic.io_read(DEFAULT_IO_BASE + 0x3c, 2), 0);
        nic.pci_write(0x0cf8, 4, 0x8000_180c);
        assert_eq!(nic.pci_read(0x0cfc, 4), 0);
    }

    #[test]
    fn bar1_mmio_roundtrip_and_sync_pic_lower() {
        let mut nic = Rtl8139::new(false);
        let mut ram = Ram::new(256 * 1024);
        // BAR1 default and size probe (256 bytes, non-prefetchable).
        nic.pci_write(0x0cf8, 4, 0x8000_1814);
        assert_eq!(nic.pci_read(0x0cfc, 4), DEFAULT_MMIO_BASE);
        nic.pci_write(0x0cfc, 4, 0xffff_ffff);
        assert_eq!(nic.pci_read(0x0cfc, 4), 0xffff_ff00);
        nic.sync_mmio(&mut ram);
        assert!(ram.load(DEFAULT_MMIO_BASE, MemWidth::Byte).is_err());
        // Relocate BAR1 and enable Memory space decoding.
        let mmio = 0xfea8_0000u32;
        nic.pci_write(0x0cfc, 4, mmio);
        nic.sync_mmio(&mut ram);
        assert_eq!(nic.mmio_base(), mmio);
        assert!(ram.load(mmio, MemWidth::Byte).is_ok());
        // Disabling PCI command bit 1 unmaps MMIO.
        nic.pci_write(0x0cf8, 4, 0x8000_1804);
        nic.pci_write(0x0cfc, 1, 0x05);
        nic.sync_mmio(&mut ram);
        assert!(ram.load(mmio, MemWidth::Byte).is_err());
        nic.pci_write(0x0cfc, 1, 0x07);
        nic.sync_mmio(&mut ram);
        assert!(ram.load(mmio, MemWidth::Byte).is_ok());

        // Full MMIO-driven ARP TX/RX roundtrip.
        ram.store(mmio + 0x37, MemWidth::Byte, 0x10).unwrap();
        ram.store(mmio + 0x30, MemWidth::Dword, 0x10000).unwrap();
        ram.store(mmio + 0x44, MemWidth::Dword, 0x0000_000f).unwrap();
        ram.store(mmio + 0x3c, MemWidth::Word, 0x0005).unwrap();
        ram.store(mmio + 0x37, MemWidth::Byte, 0x0c).unwrap();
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
        ram.store(mmio + 0x20, MemWidth::Dword, 0x20000).unwrap();
        ram.store(mmio + 0x10, MemWidth::Dword, arp.len() as u32).unwrap();
        assert!(nic.take_tx_needs_tick());
        assert!(!nic.take_tx_needs_tick());
        nic.tick(&mut ram, true);
        assert_eq!(ram.load(mmio + 0x3e, MemWidth::Word).unwrap() & 0x0005, 0x0005);
        assert_eq!(&ram.bytes()[0x10004 + 6..0x10004 + 12], &GATEWAY_MAC);

        // sync_pic_lower clears unacknowledged IRR bit 3 (IRQ11) so slave IRQ12 is not starved.
        let mut pic = crate::ports::pic::Pair::default();
        pic.raise_slave(3); // IRQ11
        nic.note_pic_raised(11);
        pic.raise_slave(4); // IRQ12
        assert!(!pic.slave_ready(4));
        // Clearing ISR via MMIO drops irq_active() -> lowers slave IRR bit 3.
        ram.store(mmio + 0x3e, MemWidth::Word, 0x0005).unwrap();
        nic.sync_pic_lower(&mut pic, false);
        assert_eq!(pic.diagnostic()[1].2 & (1 << 3), 0);
        assert!(pic.slave_ready(4));

        // Masking IMR also withdraws unacknowledged IRR, but preserves ISR after INTA.
        nic.state.lock().unwrap().raise_isr(1);
        pic.raise_slave(3);
        nic.note_pic_raised(11);
        ram.store(mmio + 0x3c, MemWidth::Word, 0x0000).unwrap();
        nic.sync_pic_lower(&mut pic, false);
        assert_eq!(pic.diagnostic()[1].2 & (1 << 3), 0);

        // After acknowledge, sync_pic_lower never clears slave ISR.
        ram.store(mmio + 0x3c, MemWidth::Word, 0x0001).unwrap();
        pic.raise_slave(3);
        nic.note_pic_raised(11);
        pic.acknowledge_slave(3);
        nic.mark_irq_signalled();
        ram.store(mmio + 0x3e, MemWidth::Word, 0x0001).unwrap();
        nic.sync_pic_lower(&mut pic, false);
        assert_eq!(pic.diagnostic()[1].3 & (1 << 3), 1 << 3);

        // Shared IRQ10 is never lowered while AC'97 asserts it.
        nic.pci_write(0x0cf8, 4, 0x8000_183c);
        nic.pci_write(0x0cfc, 1, 10);
        nic.state.lock().unwrap().raise_isr(1);
        pic.raise_slave(2);
        nic.note_pic_raised(10);
        ram.store(mmio + 0x3e, MemWidth::Word, 0x0001).unwrap();
        nic.sync_pic_lower(&mut pic, true);
        assert_eq!(pic.diagnostic()[1].2 & (1 << 2), 1 << 2);
    }

    #[test]
    fn work_hint_tracks_tx_irq_pic_reset_and_clone() {
        let mut nic = Rtl8139::new(false);
        assert!(!nic.has_work_hint());
        let mut ram = Ram::new(0x40000);
        let mmio = nic.mmio_base();
        nic.sync_mmio(&mut ram);
        ram.store(mmio + 0x37, MemWidth::Byte, 0x0c).unwrap();
        ram.store(mmio + 0x3c, MemWidth::Word, 0x0005).unwrap();
        assert!(!nic.has_work_hint());
        // TX via MMIO sets tx_needs_tick + raises TOK.
        ram.store(mmio + 0x20, MemWidth::Dword, 0x20000).unwrap();
        ram.store(mmio + 0x10, MemWidth::Dword, 60).unwrap();
        assert!(nic.has_work_hint());
        assert!(nic.take_tx_needs_tick());
        // TOK is still active in ISR & IMR.
        assert!(nic.has_work_hint());
        let mut pic = crate::ports::pic::Pair::default();
        nic.note_pic_raised(11);
        assert!(nic.has_work_hint());
        // Clone gets an independent work_hint initialized from cloned state.
        let mut cloned = nic.clone();
        assert!(cloned.has_work_hint());
        // Acknowledge ISR on original -> pic_raised still keeps hint true until sync_pic_lower.
        ram.store(mmio + 0x3e, MemWidth::Word, 0x0005).unwrap();
        assert!(nic.has_work_hint());
        assert!(cloned.has_work_hint());
        nic.sync_pic_lower(&mut pic, false);
        assert!(!nic.has_work_hint());
        assert!(cloned.has_work_hint());
        cloned.mark_irq_signalled();
        assert!(cloned.has_work_hint()); // cloned ISR is still active
        cloned.reset_hardware();
        assert!(!cloned.has_work_hint());
    }
}
