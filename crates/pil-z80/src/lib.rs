//! Z80 CPU canary built exclusively on `pil-ir`.

pub mod bus;
pub mod console;
pub mod cpm;
pub mod cpu;
pub mod isa;
pub mod shell;

pub use bus::{FlatMemory, Z80Bus};
pub use console::{BackspaceMode, Charset, CpmConsole, KeymapMode, MemoryConsole};
pub use cpm::{CpmMachine, CpmRunSummary, StopReason};
pub use cpu::{CpuModel, Z80Cpu};
pub use isa::{description, Z80_FLAGS, Z80_ISA};
pub use shell::CpmShell;

#[cfg(test)]
mod tests;
