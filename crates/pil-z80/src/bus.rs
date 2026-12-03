//! Z80 16-bit memory and I/O bus abstraction.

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
        }
    }

    pub fn load_at(&mut self, addr: u16, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            self.mem[addr.wrapping_add(i as u16) as usize] = b;
        }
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
}
