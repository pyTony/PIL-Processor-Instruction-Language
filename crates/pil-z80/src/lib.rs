//! Z80 CPU canary built exclusively on `pil-ir`.

pub mod bus;
pub mod cpm;
pub mod cpu;
pub mod isa;

pub use bus::{FlatMemory, Z80Bus};
pub use cpm::{CpmMachine, CpmRunSummary};
pub use cpu::Z80Cpu;
pub use isa::{description, Z80_FLAGS, Z80_ISA};

#[cfg(test)]
mod tests;
