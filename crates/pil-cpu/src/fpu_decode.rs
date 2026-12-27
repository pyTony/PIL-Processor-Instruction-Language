//! 80387 instruction classification, independent of the CPU executor.
//! Unsupported encodings are explicitly rejected, never treated as NOPs.
//! The caller must supply the ESC opcode and ModR/M byte after prefix decoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Finit,
    Fnclex,
    /// Old 8087/80287 controls (FENI, FDISI, FSETPM) are FNOP on 80387.
    LegacyControlNop,
    Fnop,
    Fdecstp,
    Fincstp,
    Ffree(u8),
    FnstswAx,
    /// Store the 16-bit status word to a memory operand (DD /7).
    FnstswM16,
    /// Load the 16-bit control word from a memory operand (D9 /5).
    Fldcw,
    /// Store the current 16-bit control word to a memory operand (D9 /7).
    Fnstcw,
    /// Store the 14-byte (16-bit) or 28-byte (32-bit) x87 environment (D9 /6).
    Fnstenv,
    /// FNSAVE: the environment and the eight registers, then FNINIT.
    Fnsave,
    /// FRSTOR: the environment and the eight registers.
    Frstor,
    /// Load the 14-byte (16-bit) or 28-byte (32-bit) x87 environment (D9 /4).
    Fldenv,
    Fchs,
    Fxam,
    Ftst,
    Fxtract,
    Frndint,
    F2xm1,
    Fsin,
    Fcos,
    Fsincos,
    Fptan,
    Fpatan,
    Fprem,
    Fprem1,
    Fld1,
    Fldl2t,
    Fldl2e,
    Fldpi,
    Fldlg2,
    Fldln2,
    Fldz,
    /// Clear the sign bit of ST(0), including negative zero.
    Fabs,
    Fyl2xp1,
    Fyl2x,
    Fscale,
    Fsqrt,
    FldSt(u8),
    Fxch(u8),
    FstSt(u8),
    FstpSt(u8),
    FldM32,
    FstM32,
    FstpM32,
    FldM64,
    FstM64,
    FstpM64,
    FldM80,
    FstpM80,
    FildM16,
    FildM32,
    FildM64,
    FistM16,
    FistM32,
    FistpM16,
    FistpM32,
    FistpM64,
    FbstpM80,
    FbldM80,
    Compare { index: u8, pop: bool },
    ComparePop2,
    /// FUCOM/FUCOMP register comparison, with optional pop of ST(0).
    UnorderedCompare { index: u8, pop: bool },
    /// FUCOMPP (DA E9): quiet unordered compare ST(0) with ST(1), pop both.
    UnorderedComparePop2,
    /// FUCOM/FUCOMP: quiet unordered compare ST(0) with ST(i), optionally pop.
    CompareMemory { bytes: u32, pop: bool },
    /// Pentium Pro (i686) FCOMI/FCOMIP/FUCOMI/FUCOMIP: compare ST(0) with ST(i) into EFLAGS.
    CompareFlags { index: u8, unordered: bool, pop: bool },
    /// Pentium Pro (i686) FCMOVcc: copy ST(i) to ST(0) when EFLAGS matches `cond`.
    Fcmov { cond: FcmovCond, index: u8 },
    /// Register arithmetic, either ST(0) op ST(i) or ST(i) op ST(0), pop.
    Arithmetic { kind: Arithmetic, index: u8, pop: bool },
    /// DC register forms: ST(i) op ST(0) into ST(i), no pop.
    ArithmeticTo { kind: Arithmetic, index: u8 },
    /// ST(0) op IEEE m32/m64, source is read only.
    MemoryArithmetic { kind: Arithmetic, bytes: u32 },
    /// ST(0) op signed m16int/m32int; convert the integer to exact x87 format.
    IntegerMemoryArithmetic { kind: Arithmetic, bytes: u32 },
    /// FICOM/FICOMP: compare ST(0) to a signed m16int/m32int, optionally pop.
    IntegerCompareMemory { bytes: u32, pop: bool },
}
/// Condition selector for Pentium Pro (i686) FCMOVcc instructions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FcmovCond { B, E, Be, U, Nb, Ne, Nbe, Nu }
/// Order is explicit: Subtract is destination-source, ReverseSubtract is source-destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arithmetic { Add, Multiply, Subtract, ReverseSubtract, Divide, ReverseDivide }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError { Unsupported { opcode: u8, modrm: u8 } }

/// Distinguishes register and memory encodings before dispatch.
/// This intentionally does not resolve effective addresses or touch memory.
pub fn classify(opcode: u8, modrm: u8) -> Result<Operation, DecodeError> {
    let mode = modrm >> 6;
    let reg = (modrm >> 3) & 7;
    let rm = modrm & 7;
    let operation = if mode == 3 {
        match (opcode, modrm) {
            (0xdb, 0xe3) => Some(Operation::Finit),
            (0xdb, 0xe2) => Some(Operation::Fnclex),
            // 80387 Programmer's Reference Manual, Appendix A/C:
            // 8087 FENI/FDISI and 80287 FSETPM are all ignored on 80387.
            (0xdb, 0xe0 | 0xe1 | 0xe4) => Some(Operation::LegacyControlNop),
            (0xdf, 0xe0) => Some(Operation::FnstswAx),
            (0xd9, 0xe0) => Some(Operation::Fchs),
            (0xd9, 0xe5) => Some(Operation::Fxam),
            (0xd9, 0xe4) => Some(Operation::Ftst),
            (0xd9, 0xf4) => Some(Operation::Fxtract),
            (0xd9, 0xfc) => Some(Operation::Frndint),
            (0xd9, 0xf0) => Some(Operation::F2xm1),
            (0xd9, 0xfe) => Some(Operation::Fsin),
            (0xd9, 0xff) => Some(Operation::Fcos),
            (0xd9, 0xfb) => Some(Operation::Fsincos),
            (0xd9, 0xf2) => Some(Operation::Fptan),
            (0xd9, 0xf3) => Some(Operation::Fpatan),
            (0xd9, 0xd0) => Some(Operation::Fnop),
            (0xd9, 0xf5) => Some(Operation::Fprem1),
            (0xd9, 0xf6) => Some(Operation::Fdecstp),
            (0xd9, 0xf7) => Some(Operation::Fincstp),
            (0xd9, 0xf8) => Some(Operation::Fprem),
            (0xd9, 0xe8) => Some(Operation::Fld1),
            (0xd9, 0xe9) => Some(Operation::Fldl2t),
            (0xd9, 0xea) => Some(Operation::Fldl2e),
            (0xd9, 0xeb) => Some(Operation::Fldpi),
            (0xd9, 0xec) => Some(Operation::Fldlg2),
            (0xd9, 0xed) => Some(Operation::Fldln2),
            (0xd9, 0xee) => Some(Operation::Fldz),
            (0xd9, 0xe1) => Some(Operation::Fabs),
            (0xd9, 0xf1) => Some(Operation::Fyl2x),

            (0xd9, 0xf9) => Some(Operation::Fyl2xp1),
            (0xd9, 0xfd) => Some(Operation::Fscale),
            (0xd9, 0xfa) => Some(Operation::Fsqrt),
            (0xd9, 0xc0..=0xc7) => Some(Operation::FldSt(rm)),
            (0xd9, 0xc8..=0xcf) => Some(Operation::Fxch(rm)),
            (0xdd, 0xc0..=0xc7) => Some(Operation::Ffree(rm)),
            (0xdd, 0xd0..=0xd7) => Some(Operation::FstSt(rm)),
            (0xdd, 0xd8..=0xdf) => Some(Operation::FstpSt(rm)),
            (0xdd, 0xe0..=0xe7) => Some(Operation::UnorderedCompare { index: rm, pop: false }),
            (0xdd, 0xe8..=0xef) => Some(Operation::UnorderedCompare { index: rm, pop: true }),
            (0xd8, 0xc0..=0xc7) => Some(Operation::Arithmetic { kind: Arithmetic::Add, index: rm, pop: false }),
            (0xd8, 0xc8..=0xcf) => Some(Operation::Arithmetic { kind: Arithmetic::Multiply, index: rm, pop: false }),
            (0xd8, 0xe0..=0xe7) => Some(Operation::Arithmetic { kind: Arithmetic::Subtract, index: rm, pop: false }),
            (0xd8, 0xe8..=0xef) => Some(Operation::Arithmetic { kind: Arithmetic::ReverseSubtract, index: rm, pop: false }),
            (0xd8, 0xf0..=0xf7) => Some(Operation::Arithmetic { kind: Arithmetic::Divide, index: rm, pop: false }),
            (0xd8, 0xf8..=0xff) => Some(Operation::Arithmetic { kind: Arithmetic::ReverseDivide, index: rm, pop: false }),
            (0xd8, 0xd0..=0xd7) => Some(Operation::Compare { index: rm, pop: false }),
            (0xd8, 0xd8..=0xdf) => Some(Operation::Compare { index: rm, pop: true }),
            (0xde, 0xd9) => Some(Operation::ComparePop2),
            (0xda, 0xe9) => Some(Operation::UnorderedComparePop2),
            // Pentium Pro (i686) conditional moves and EFLAGS comparisons.
            (0xda, 0xc0..=0xc7) => Some(Operation::Fcmov { cond: FcmovCond::B, index: rm }),
            (0xda, 0xc8..=0xcf) => Some(Operation::Fcmov { cond: FcmovCond::E, index: rm }),
            (0xda, 0xd0..=0xd7) => Some(Operation::Fcmov { cond: FcmovCond::Be, index: rm }),
            (0xda, 0xd8..=0xdf) => Some(Operation::Fcmov { cond: FcmovCond::U, index: rm }),
            (0xdb, 0xc0..=0xc7) => Some(Operation::Fcmov { cond: FcmovCond::Nb, index: rm }),
            (0xdb, 0xc8..=0xcf) => Some(Operation::Fcmov { cond: FcmovCond::Ne, index: rm }),
            (0xdb, 0xd0..=0xd7) => Some(Operation::Fcmov { cond: FcmovCond::Nbe, index: rm }),
            (0xdb, 0xd8..=0xdf) => Some(Operation::Fcmov { cond: FcmovCond::Nu, index: rm }),
            (0xdb, 0xe8..=0xef) => Some(Operation::CompareFlags { index: rm, unordered: true, pop: false }),
            (0xdf, 0xe8..=0xef) => Some(Operation::CompareFlags { index: rm, unordered: true, pop: true }),
            (0xdb, 0xf0..=0xf7) => Some(Operation::CompareFlags { index: rm, unordered: false, pop: false }),
            (0xdf, 0xf0..=0xf7) => Some(Operation::CompareFlags { index: rm, unordered: false, pop: true }),
            // DC: the destination is ST(i), as DE without the pop (Intel's
            // FSUB/FSUBR and FDIV/FDIVR ST(i),ST(0) encodings).
            (0xdc, 0xc0..=0xc7) => Some(Operation::ArithmeticTo { kind: Arithmetic::Add, index: rm }),
            (0xdc, 0xc8..=0xcf) => Some(Operation::ArithmeticTo { kind: Arithmetic::Multiply, index: rm }),
            (0xdc, 0xe0..=0xe7) => Some(Operation::ArithmeticTo { kind: Arithmetic::ReverseSubtract, index: rm }),
            (0xdc, 0xe8..=0xef) => Some(Operation::ArithmeticTo { kind: Arithmetic::Subtract, index: rm }),
            (0xdc, 0xf0..=0xf7) => Some(Operation::ArithmeticTo { kind: Arithmetic::ReverseDivide, index: rm }),
            (0xdc, 0xf8..=0xff) => Some(Operation::ArithmeticTo { kind: Arithmetic::Divide, index: rm }),
            (0xde, 0xc0..=0xc7) => Some(Operation::Arithmetic { kind: Arithmetic::Add, index: rm, pop: true }),
            (0xde, 0xc8..=0xcf) => Some(Operation::Arithmetic { kind: Arithmetic::Multiply, index: rm, pop: true }),
            (0xde, 0xe0..=0xe7) => Some(Operation::Arithmetic { kind: Arithmetic::ReverseSubtract, index: rm, pop: true }),
            (0xde, 0xe8..=0xef) => Some(Operation::Arithmetic { kind: Arithmetic::Subtract, index: rm, pop: true }),
            (0xde, 0xf0..=0xf7) => Some(Operation::Arithmetic { kind: Arithmetic::ReverseDivide, index: rm, pop: true }),
            (0xde, 0xf8..=0xff) => Some(Operation::Arithmetic { kind: Arithmetic::Divide, index: rm, pop: true }),
            _ => None,
        }
    } else {
        match (opcode, reg) {
            (0xd9, 0) => Some(Operation::FldM32),
            (0xd9, 2) => Some(Operation::FstM32),
            (0xd9, 3) => Some(Operation::FstpM32),
            (0xd9, 4) => Some(Operation::Fldenv),
            (0xd9, 5) => Some(Operation::Fldcw),
            (0xd9, 6) => Some(Operation::Fnstenv),
            (0xd9, 7) => Some(Operation::Fnstcw),
            (0xdd, 0) => Some(Operation::FldM64),
            (0xdd, 2) => Some(Operation::FstM64),
            (0xdd, 3) => Some(Operation::FstpM64),
            (0xdd, 4) => Some(Operation::Frstor),
            (0xdd, 6) => Some(Operation::Fnsave),
            (0xdd, 7) => Some(Operation::FnstswM16),
            (0xdb, 0) => Some(Operation::FildM32),
            (0xdb, 2) => Some(Operation::FistM32),
            (0xdb, 3) => Some(Operation::FistpM32),
            (0xdb, 5) => Some(Operation::FldM80),
            (0xdb, 7) => Some(Operation::FstpM80),
            (0xdf, 0) => Some(Operation::FildM16),
            (0xdf, 2) => Some(Operation::FistM16),
            (0xdf, 3) => Some(Operation::FistpM16),
            (0xdf, 5) => Some(Operation::FildM64),
            (0xdf, 4) => Some(Operation::FbldM80),
            (0xdf, 6) => Some(Operation::FbstpM80),
            (0xdf, 7) => Some(Operation::FistpM64),
            // Integer arithmetic and comparison have the same register-field
            // layout as real-memory arithmetic, but DA uses m32int and DE m16int.
            (0xda | 0xde, 0) => Some(Operation::IntegerMemoryArithmetic { kind: Arithmetic::Add, bytes: if opcode == 0xda { 4 } else { 2 } }),
            (0xda | 0xde, 1) => Some(Operation::IntegerMemoryArithmetic { kind: Arithmetic::Multiply, bytes: if opcode == 0xda { 4 } else { 2 } }),
            (0xda | 0xde, 2 | 3) => Some(Operation::IntegerCompareMemory { bytes: if opcode == 0xda { 4 } else { 2 }, pop: reg == 3 }),
            (0xda | 0xde, 4) => Some(Operation::IntegerMemoryArithmetic { kind: Arithmetic::Subtract, bytes: if opcode == 0xda { 4 } else { 2 } }),
            (0xda | 0xde, 5) => Some(Operation::IntegerMemoryArithmetic { kind: Arithmetic::ReverseSubtract, bytes: if opcode == 0xda { 4 } else { 2 } }),
            (0xda | 0xde, 6) => Some(Operation::IntegerMemoryArithmetic { kind: Arithmetic::Divide, bytes: if opcode == 0xda { 4 } else { 2 } }),
            (0xda | 0xde, 7) => Some(Operation::IntegerMemoryArithmetic { kind: Arithmetic::ReverseDivide, bytes: if opcode == 0xda { 4 } else { 2 } }),
            (0xd8 | 0xdc, 2) => Some(Operation::CompareMemory { bytes: if opcode == 0xd8 { 4 } else { 8 }, pop: false }),
            (0xd8 | 0xdc, 3) => Some(Operation::CompareMemory { bytes: if opcode == 0xd8 { 4 } else { 8 }, pop: true }),
            (0xd8, 0) => Some(Operation::MemoryArithmetic { kind: Arithmetic::Add, bytes: 4 }),
            (0xd8, 1) => Some(Operation::MemoryArithmetic { kind: Arithmetic::Multiply, bytes: 4 }),
            (0xd8, 4) => Some(Operation::MemoryArithmetic { kind: Arithmetic::Subtract, bytes: 4 }),
            (0xd8, 5) => Some(Operation::MemoryArithmetic { kind: Arithmetic::ReverseSubtract, bytes: 4 }),
            (0xdc, 0) => Some(Operation::MemoryArithmetic { kind: Arithmetic::Add, bytes: 8 }),
            (0xdc, 1) => Some(Operation::MemoryArithmetic { kind: Arithmetic::Multiply, bytes: 8 }),
            (0xdc, 4) => Some(Operation::MemoryArithmetic { kind: Arithmetic::Subtract, bytes: 8 }),
            (0xdc, 5) => Some(Operation::MemoryArithmetic { kind: Arithmetic::ReverseSubtract, bytes: 8 }),
            (0xd8 | 0xdc, 6) => Some(Operation::MemoryArithmetic { kind: Arithmetic::Divide, bytes: if opcode == 0xd8 { 4 } else { 8 } }),
            (0xd8 | 0xdc, 7) => Some(Operation::MemoryArithmetic { kind: Arithmetic::ReverseDivide, bytes: if opcode == 0xd8 { 4 } else { 8 } }),
            _ => None,
        }
    };
    operation.ok_or(DecodeError::Unsupported { opcode, modrm })
}
