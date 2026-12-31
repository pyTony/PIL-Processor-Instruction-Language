//! Replaceable numerics-coprocessor boundary. The default machine has no FPU.
//! The absent backend remains default; present execution is explicitly opt-in.
use crate::{Cpu, guest::Image, memory::Ram};
#[path = "fpu_decode.rs"]
mod operations;
#[allow(unused_imports)]
pub use operations::{classify, Arithmetic, DecodeError, FcmovCond, Operation};
#[path = "fpu_state.rs"]
mod state;
#[allow(unused_imports)]
pub use state::{Extended80, StackError, Tag, X87State};
#[path = "fpu_present.rs"]
mod present;
#[allow(unused_imports)]
pub use present::PresentFpu;
#[path = "fpu_convert.rs"]
pub mod convert;
#[path = "fpu_math.rs"]
pub mod math;
#[path = "fpu_address.rs"]
pub mod address;

#[derive(Clone, Debug, Default)]
pub struct AbsentFpu;
/// DOS sessions clone their selected device. The default is always absent,
/// preserving existing machine and probe behaviour until explicitly enabled.
#[derive(Clone, Debug)]
pub enum Fpu {
    Absent(AbsentFpu),
    Present(PresentFpu),
}
impl Default for Fpu {
    fn default() -> Self { Self::Absent(AbsentFpu) }
}
impl Fpu {
    pub fn present() -> Self { Self::Present(PresentFpu::default()) }
    // Kept as an inspection hook for tests and debugger integration.
    #[allow(dead_code)]
    pub fn state(&self) -> Option<&X87State> {
        match self { Self::Absent(_) => None, Self::Present(fpu) => Some(&fpu.state) }
    }
    pub fn state_mut(&mut self) -> Option<&mut X87State> {
        match self { Self::Absent(_) => None, Self::Present(fpu) => Some(&mut fpu.state) }
    }
    pub fn available(&self) -> bool { matches!(self, Self::Present(_)) }
    pub fn name(&self) -> &'static str {
        match self {
            Self::Absent(device) => device.name(),
            Self::Present(_) => "80387 finite arithmetic backend (partial)",
        }
    }
    pub fn equipment(&self, value: u16) -> u16 {
        (value & !2) | if self.available() { 2 } else { 0 }
    }
    /// The AT coprocessor reset (any byte written to port F1h). A 387 leaves
    /// RESET in the FNINIT state; with no coprocessor nothing receives it.
    pub fn reset(&mut self) {
        if let Self::Present(device) = self { device.state.finit(); device.busy = false; }
    }
    /// Port F0h: clear the AT busy latch that an unmasked exception set.
    pub fn clear_busy(&mut self) {
        if let Self::Present(device) = self { device.busy = false; }
    }
    /// Report unmasked exceptions through ERROR# and IRQ13, as an AT does,
    /// instead of stopping (a booted machine, whose own handler takes IRQ13).
    pub fn set_error_irq(&mut self, on: bool) {
        if let Self::Present(device) = self { device.error_irq = on; }
    }
    pub fn execute(&mut self, instruction: &Instruction, cpu: &mut Cpu,
                   ram: &mut Ram, image: &Image) -> Outcome {
        self.execute_state(instruction, cpu, ram, &image.segment_state(), image.cpu_model)
    }
    pub fn execute_state(&mut self, instruction: &Instruction, cpu: &mut Cpu,
                         ram: &mut Ram, machine: &crate::address::SegmentState,
                         cpu_model: crate::address::CpuModel) -> Outcome {
        match self {
            Self::Absent(device) => device.execute_state(instruction, cpu, ram, machine, cpu_model),
            Self::Present(device) => device.execute_state(instruction, cpu, ram, machine, cpu_model),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed, NotAvailable, Unsupported, StackFault(StackError), MemoryFault,
    /// An architectural CPU fault raised by operand addressing, segmentation,
    /// or paging (#GP, #SS, #PF), to be delivered through the IVT/IDT.
    Fault(crate::flow::ExecError),
    /// The instruction retired with an unmasked exception; ERROR# is
    /// signalled (IRQ13 through the AT busy latch).
    ErrorSignalled,
    /// The instruction observed a pending unmasked x87 exception with CR0.NE=1
    /// on 486+, raising native vector 16 (#MF) without retiring.
    MathFault,
    /// A memory operand failed a 486+ alignment check (#AC, vector 17).
    AlignmentCheck,
    /// The AT busy latch is still set from an unmasked exception: the CPU
    /// waits on BUSY# before this instruction (taking interrupts) until
    /// port F0h is written; the instruction has not run.
    Busy,
}

#[derive(Clone, Debug)]
pub struct Instruction {
    pub bytes: [u8; 15],
    pub length: u32,
    pub opcode: u8,
    /// None for WAIT; ESC ModR/M is retained after consuming any prefixes.
    pub modrm: Option<u8>,
    pub operand_32: bool,
}

/// Decode the CPU's ESC envelope, without interpreting the coprocessor opcode.
/// Fetch only bytes belonging to this instruction; WAIT is a separate instruction.
/// Prefix/address sizes follow the existing real-mode decoder's profile.
// Convenience decoder used by contract tests; production decoding supplies
// its actual CS default address size through decode_with_default.
#[allow(dead_code)]
pub fn decode<E>(fetch: impl FnMut(u32) -> Result<u8, E>) -> Result<Option<Instruction>, E> {
    decode_with_default(fetch,false)
}
/// CS.D selects the default address size; 67h inverts it for memory ESC forms.
pub fn decode_with_default<E>(mut fetch: impl FnMut(u32) -> Result<u8, E>,
                              default_32: bool) -> Result<Option<Instruction>, E> {
    let mut bytes = [0; 15];
    let mut length = 0usize;
    let mut addr32 = default_32;
    let mut wide = false;
    let mut address_override = false;
    let mut segment = false;
    let opcode = loop {
        if length == 15 { return Ok(None); }
        let b = fetch(length as u32)?;
        bytes[length] = b;
        length += 1;
        match b {
            0x66 if !wide => wide = true,
            0x67 if !address_override => { addr32 = !addr32; address_override = true; },
            0x26 | 0x2e | 0x36 | 0x3e | 0x64 | 0x65 if !segment => segment = true,
            // Leave LOCK, REP and duplicate prefixes to the ordinary decoder.
            _ => break b,
        }
    };
    if opcode != 0x9b && !(0xd8..=0xdf).contains(&opcode) { return Ok(None); }
    let mut modrm = None;
    if opcode != 0x9b {
        if length == 15 { return Ok(None); }
        let m = fetch(length as u32)?;
        modrm = Some(m);
        bytes[length] = m;
        length += 1;
        let mode = m >> 6;
        let rm = m & 7;
        let mut displacement = 0;
        if mode != 3 {
            if addr32 {
                let mut base = rm;
                if rm == 4 {
                    if length == 15 { return Ok(None); }
                    let sib = fetch(length as u32)?;
                    bytes[length] = sib;
                    length += 1;
                    base = sib & 7;
                }
                displacement = match mode { 0 if base == 5 => 4, 1 => 1, 2 => 4, _ => 0 };
            } else {
                displacement = match mode { 0 if rm == 6 => 2, 1 => 1, 2 => 2, _ => 0 };
            }
        }
        if length + displacement > 15 { return Ok(None); }
        for _ in 0..displacement {
            bytes[length] = fetch(length as u32)?;
            length += 1;
        }
    }
    Ok(Some(Instruction { bytes, length: length as u32, opcode, modrm, operand_32: default_32 ^ wide }))
}

impl AbsentFpu {
    // Retain these methods for the explicitly swappable absent-FPU contract.
    #[allow(dead_code)]
    pub fn available(&self) -> bool { false }
    pub fn name(&self) -> &'static str { "80387 unavailable (no coprocessor installed)" }
    /// BIOS equipment bit 1 is shared by INT 11h, the BDA and CMOS.
    #[allow(dead_code)]
    pub fn equipment(&self, value: u16) -> u16 {
        (value & !2) | if self.available() { 2 } else { 0 }
    }
    /// Hardware-absent policy: BUSY#/ERROR# inactive; ESC has no numerics effects.
    /// In particular FNSTCW/FNSTSW do not write RAM or AX, preserving probe
    /// sentinels. Never clear EM/TS or advance IP here: the CPU owns retirement
    /// and fault delivery. CPU/RAM/image are explicit future backend inputs.
    pub fn execute(&mut self, instruction: &Instruction, cpu: &mut Cpu,
                   ram: &mut Ram, image: &Image) -> Outcome {
        self.execute_state(instruction, cpu, ram, &image.segment_state(), image.cpu_model)
    }
    pub fn execute_state(&mut self, instruction: &Instruction, _cpu: &mut Cpu,
                         _ram: &mut Ram, machine: &crate::address::SegmentState,
                         _cpu_model: crate::address::CpuModel) -> Outcome {
        let msw = machine.msw;
        // Intel 80386 PRM 11.1.3 / 11.1.5: ESC traps on EM or TS;
        // WAIT ignores EM and only traps on MP together with TS.
        let trap = if instruction.opcode == 0x9b {
            msw & 0x0a == 0x0a
        } else {
            msw & 0x0c != 0
        };
        if trap { Outcome::NotAvailable } else { Outcome::Completed }
    }
}
