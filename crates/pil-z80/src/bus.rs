//! Z80 16-bit memory and I/O bus abstraction.
use std::fmt::Write as _;

/// Total Z180 physical address space (1 MiB = 256 pages of 4 KiB each).
pub const Z180_PHYS_SIZE: usize = 0x10_0000;

const PAGE_SIZE: usize = 0x1000;
const PAGE_COUNT: usize = 16;

#[derive(Clone, Debug)]
struct Z180Mmu {
    phys: Vec<u8>,
    map: [u8; PAGE_COUNT],
    cbr: u8,
    bbr: u8,
    cbar: u8,
}

impl Z180Mmu {
    fn from_flat(mem: &[u8]) -> Self {
        let mut phys = vec![0u8; Z180_PHYS_SIZE];
        phys[..0x1_0000].copy_from_slice(&mem[..0x1_0000]);
        let mut map = [0u8; PAGE_COUNT];
        for (i, slot) in map.iter_mut().enumerate() {
            *slot = i as u8;
        }
        Self {
            phys,
            map,
            cbr: 0,
            bbr: 0,
            cbar: 0xf0,
        }
    }

    fn compute_map(&self) -> [u8; PAGE_COUNT] {
        let ca = usize::from(self.cbar >> 4);
        let ba = usize::from(self.cbar & 0x0f);
        let mut next = [0u8; PAGE_COUNT];
        for (p, slot) in next.iter_mut().enumerate() {
            *slot = if p < ba {
                p as u8
            } else if p < ca {
                (p as u8).wrapping_add(self.bbr)
            } else {
                (p as u8).wrapping_add(self.cbr)
            };
        }
        next
    }

    fn flush_to_phys(&mut self, mem: &[u8]) {
        for (p, &q) in self.map.iter().enumerate() {
            let log_off = p * PAGE_SIZE;
            let phys_off = usize::from(q) * PAGE_SIZE;
            self.phys[phys_off..phys_off + PAGE_SIZE]
                .copy_from_slice(&mem[log_off..log_off + PAGE_SIZE]);
        }
    }

    fn remap(&mut self, mem: &mut [u8]) {
        let next = self.compute_map();
        if next == self.map {
            return;
        }
        self.flush_to_phys(mem);
        for (p, &q) in next.iter().enumerate() {
            let log_off = p * PAGE_SIZE;
            let phys_off = usize::from(q) * PAGE_SIZE;
            mem[log_off..log_off + PAGE_SIZE]
                .copy_from_slice(&self.phys[phys_off..phys_off + PAGE_SIZE]);
        }
        self.map = next;
    }

    fn reset(&mut self, mem: &mut [u8]) {
        self.cbr = 0;
        self.bbr = 0;
        self.cbar = 0xf0;
        self.remap(mem);
    }

    fn info(&self) -> String {
        let ca = usize::from(self.cbar >> 4);
        let ba = usize::from(self.cbar & 0x0f);
        let common1_lo = ca.max(ba);
        let mut parts = Vec::with_capacity(3);
        let segments = [
            ("common 0", 0usize, ba, 0u8),
            ("bank", ba, ca, self.bbr),
            ("common 1", common1_lo, PAGE_COUNT, self.cbr),
        ];
        for (name, lo, hi, base) in segments {
            if hi > lo {
                let phys_page = usize::from((lo as u8).wrapping_add(base));
                let mut part = String::new();
                let _ = write!(
                    &mut part,
                    "{name} {:04X}-{:04X}={:05X}",
                    lo << 12,
                    (hi << 12) - 1,
                    phys_page << 12
                );
                parts.push(part);
            }
        }
        format!(
            "CBAR={:02X} BBR={:02X} CBR={:02X}  {}",
            self.cbar,
            self.bbr,
            self.cbr,
            parts.join("  ")
        )
    }
}

pub trait Z80Bus {
    fn read(&mut self, addr: u16) -> u8;
    fn write(&mut self, addr: u16, val: u8);
    fn io_read(&mut self, _port: u16) -> u8 {
        0xff
    }
    fn io_write(&mut self, _port: u16, _val: u8) {}
}

#[derive(Clone, Debug)]
pub struct FlatMemory {
    pub mem: Vec<u8>,
    mmu: Option<Z180Mmu>,
}

impl Default for FlatMemory {
    fn default() -> Self {
        Self::new()
    }
}

impl FlatMemory {
    pub fn new() -> Self {
        Self {
            mem: vec![0; 0x10000],
            mmu: None,
        }
    }

    /// Construct a `FlatMemory` with the Z180 1 MiB MMU enabled (`CBAR=0xF0`).
    pub fn with_z180_mmu() -> Self {
        let mut bus = Self::new();
        bus.set_z180_mmu(true);
        bus
    }

    pub fn load_at(&mut self, addr: u16, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            self.mem[addr.wrapping_add(i as u16) as usize] = b;
        }
    }

    pub fn z180_mmu_enabled(&self) -> bool {
        self.mmu.is_some()
    }

    pub fn set_z180_mmu(&mut self, enabled: bool) {
        if enabled {
            if self.mmu.is_none() {
                self.mmu = Some(Z180Mmu::from_flat(&self.mem));
            }
        } else if let Some(mut mmu) = self.mmu.take() {
            mmu.reset(&mut self.mem);
        }
    }

    /// Reset Z180 MMU mapping registers (`CBAR=0xF0, BBR=0, CBR=0`) while preserving
    /// the underlying 1 MiB physical RAM contents.
    pub fn reset_z180_mmu(&mut self) {
        if let Some(mmu) = self.mmu.as_mut() {
            mmu.reset(&mut self.mem);
        }
    }

    pub fn z180_mmu_regs(&self) -> Option<(u8, u8, u8)> {
        self.mmu.as_ref().map(|m| (m.cbar, m.bbr, m.cbr))
    }

    pub fn z180_mmu_info(&self) -> Option<String> {
        self.mmu.as_ref().map(Z180Mmu::info)
    }

    /// Synchronize active 4 KiB pages into the 1 MiB physical array and return it.
    pub fn z180_physical(&mut self) -> Option<&[u8]> {
        let mmu = self.mmu.as_mut()?;
        mmu.flush_to_phys(&self.mem);
        Some(&mmu.phys)
    }

    /// Handle internal Z180 MMU I/O reads (`38h..=3Ah`). Returns `None` for external ports.
    pub fn try_mmu_io_read(&self, port: u16) -> Option<u8> {
        let mmu = self.mmu.as_ref()?;
        match port {
            0x38 => Some(mmu.cbr),
            0x39 => Some(mmu.bbr),
            0x3a => Some(mmu.cbar),
            _ => None,
        }
    }

    /// Handle internal Z180 MMU I/O writes (`38h..=3Ah`). Returns `true` if handled.
    pub fn try_mmu_io_write(&mut self, port: u16, val: u8) -> bool {
        let Some(mmu) = self.mmu.as_mut() else {
            return false;
        };
        match port {
            0x38 => mmu.cbr = val,
            0x39 => mmu.bbr = val,
            0x3a => mmu.cbar = val,
            _ => return false,
        }
        mmu.remap(&mut self.mem);
        true
    }
}

impl Z80Bus for FlatMemory {
    #[inline]
    fn read(&mut self, addr: u16) -> u8 {
        self.mem[addr as usize]
    }

    #[inline]
    fn write(&mut self, addr: u16, val: u8) {
        self.mem[addr as usize] = val;
    }

    #[inline]
    fn io_read(&mut self, port: u16) -> u8 {
        self.try_mmu_io_read(port).unwrap_or(0xff)
    }

    #[inline]
    fn io_write(&mut self, port: u16, val: u8) {
        let _ = self.try_mmu_io_write(port, val);
    }
}
