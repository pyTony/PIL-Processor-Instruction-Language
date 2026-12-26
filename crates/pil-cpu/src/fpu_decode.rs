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
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn control_and_constant_instructions() {
        assert_eq!(classify(0xdb,0xe3),Ok(Operation::Finit));
        assert_eq!(classify(0xdb,0xe2),Ok(Operation::Fnclex));
        for opcode in [0xe0, 0xe1, 0xe4] {
            assert_eq!(classify(0xdb, opcode), Ok(Operation::LegacyControlNop));
        }
        assert_eq!(classify(0xdf,0xe0),Ok(Operation::FnstswAx));
        assert_eq!(classify(0xd9,0xe8),Ok(Operation::Fld1));
        assert_eq!(classify(0xd9,0xeb),Ok(Operation::Fldpi));
        assert_eq!(classify(0xd9,0xec),Ok(Operation::Fldlg2));
        assert_eq!(classify(0xd9,0xed),Ok(Operation::Fldln2));
        assert_eq!(classify(0xd9,0xee),Ok(Operation::Fldz));
        assert_eq!(classify(0xd9,0xe1),Ok(Operation::Fabs));
        assert_eq!(classify(0xd9,0xf1),Ok(Operation::Fyl2x));

        assert_eq!(classify(0xd9,0xf9),Ok(Operation::Fyl2xp1));
        assert_eq!(classify(0xd9,0x26),Ok(Operation::Fldenv)); // FLDENV [disp16]
        assert_eq!(classify(0xd9,0x2f),Ok(Operation::Fldcw)); // FLDCW [BX]
        assert_eq!(classify(0xd9,0x36),Ok(Operation::Fnstenv)); // FNSTENV [disp16]
        assert_eq!(classify(0xd9,0x3f),Ok(Operation::Fnstcw)); // FNSTCW [BX]
        // /5 and /7 require memory operands, not ModR/M register mode.
        assert_eq!(classify(0xd9,0xef),Err(DecodeError::Unsupported{opcode:0xd9,modrm:0xef}));
    }
    #[test]
    fn decode_fst_st() {
        for i in 0..8u8 {
            assert_eq!(classify(0xdd, 0xd0 + i), Ok(Operation::FstSt(i)));
        }
    }
    #[test]
    fn register_stack_indices() {
        for i in 0..8 {
            assert_eq!(classify(0xd9,0xc0+i),Ok(Operation::FldSt(i)));
            assert_eq!(classify(0xd9,0xc8+i),Ok(Operation::Fxch(i)));
            assert_eq!(classify(0xdd,0xd8+i),Ok(Operation::FstpSt(i)));
        }
    }
    #[test]
    fn memory_width_and_modrm_reg_fields() {
        for mode in [0u8,1,2] {
            let m=mode<<6;
            assert_eq!(classify(0xd9,m),Ok(Operation::FldM32));
            assert_eq!(classify(0xd9,m|0x18),Ok(Operation::FstpM32));
            assert_eq!(classify(0xdd,m),Ok(Operation::FldM64));
            assert_eq!(classify(0xdd,m|0x10),Ok(Operation::FstM64));
            assert_eq!(classify(0xdd,m|0x18),Ok(Operation::FstpM64));
        }
    }
    #[test]
    fn register_arithmetic_opcode_order_and_pop_semantics() {
        for i in 0..8 {
            for (op,base,kind,pop) in [
                (0xd8,0xc0,Arithmetic::Add,false),
                (0xd8,0xc8,Arithmetic::Multiply,false),
                (0xd8,0xe0,Arithmetic::Subtract,false),
                (0xd8,0xe8,Arithmetic::ReverseSubtract,false),
                (0xde,0xc0,Arithmetic::Add,true),
                (0xde,0xc8,Arithmetic::Multiply,true),
                (0xde,0xe0,Arithmetic::ReverseSubtract,true),
                (0xde,0xe8,Arithmetic::Subtract,true),
                (0xd8,0xf0,Arithmetic::Divide,false),
                (0xd8,0xf8,Arithmetic::ReverseDivide,false),
                (0xde,0xf0,Arithmetic::ReverseDivide,true),
                (0xde,0xf8,Arithmetic::Divide,true),
            ] {
                assert_eq!(classify(op,base+i),Ok(Operation::Arithmetic{kind,index:i,pop}));
            }
        }
    }
    #[test]
    fn memory_arithmetic_opcodes_are_distinct_from_store() {
        for (opcode,bytes) in [(0xd8,4),(0xdc,8)] {
            for (reg,kind) in [(0,Arithmetic::Add),(1,Arithmetic::Multiply),
                               (4,Arithmetic::Subtract),(5,Arithmetic::ReverseSubtract),
                               (6,Arithmetic::Divide),(7,Arithmetic::ReverseDivide)] {
                assert_eq!(classify(opcode,reg<<3),
                    Ok(Operation::MemoryArithmetic{kind,bytes}));
            }
        }
        assert_eq!(classify(0xdb,0x28), Ok(Operation::FldM80));
        assert_eq!(classify(0xdb,0x38), Ok(Operation::FstpM80));
        assert_eq!(classify(0xd8,0x10), Ok(Operation::CompareMemory{bytes:4,pop:false}));
        assert_eq!(classify(0xdc,0x18), Ok(Operation::CompareMemory{bytes:8,pop:true}));
    }
    #[test]
    fn compare_register_encodings_and_double_pop() {
        for i in 0..8 {
            assert_eq!(classify(0xd8,0xd0+i), Ok(Operation::Compare{index:i,pop:false}));
            assert_eq!(classify(0xd8,0xd8+i), Ok(Operation::Compare{index:i,pop:true}));
        }
        assert_eq!(classify(0xde,0xd9),Ok(Operation::ComparePop2));
        assert_eq!(classify(0xda,0xe9),Ok(Operation::UnorderedComparePop2));
    }
    #[test]
    fn signed_integer_arithmetic_and_comparison_cover_m16_and_m32() {
        let kinds = [
            (0, Arithmetic::Add), (1, Arithmetic::Multiply),
            (4, Arithmetic::Subtract), (5, Arithmetic::ReverseSubtract),
            (6, Arithmetic::Divide), (7, Arithmetic::ReverseDivide),
        ];
        for (opcode, width) in [(0xda, 4), (0xde, 2)] {
            for mode in 0..3u8 {
                for (reg, kind) in kinds {
                    let modrm = (mode << 6) | (reg << 3) | 6;
                    assert_eq!(classify(opcode, modrm),
                        Ok(Operation::IntegerMemoryArithmetic { kind, bytes: width }));
                }
                for (reg, pop) in [(2, false), (3, true)] {
                    let modrm = (mode << 6) | (reg << 3) | 6;
                    assert_eq!(classify(opcode, modrm),
                        Ok(Operation::IntegerCompareMemory { bytes: width, pop }));
                }
            }
            // Undefined register forms of DA/DE are rejected.
            assert_eq!(classify(opcode, if opcode == 0xda { 0xe0 } else { 0xd6 }),
                Err(DecodeError::Unsupported { opcode, modrm: if opcode == 0xda { 0xe0 } else { 0xd6 } }));
        }
        // The actual general CS-relative FIDIV m32int encoding.
        assert_eq!(classify(0xda, 0x36), Ok(Operation::IntegerMemoryArithmetic {
            kind: Arithmetic::Divide, bytes: 4
        }));
    }
    #[test]
    fn compare_flags_and_fcmov_encodings() {
        for i in 0..8u8 {
            assert_eq!(classify(0xdb, 0xe8 + i), Ok(Operation::CompareFlags { index: i, unordered: true, pop: false }));
            assert_eq!(classify(0xdf, 0xe8 + i), Ok(Operation::CompareFlags { index: i, unordered: true, pop: true }));
            assert_eq!(classify(0xdb, 0xf0 + i), Ok(Operation::CompareFlags { index: i, unordered: false, pop: false }));
            assert_eq!(classify(0xdf, 0xf0 + i), Ok(Operation::CompareFlags { index: i, unordered: false, pop: true }));
            assert_eq!(classify(0xda, 0xc0 + i), Ok(Operation::Fcmov { cond: FcmovCond::B, index: i }));
            assert_eq!(classify(0xda, 0xc8 + i), Ok(Operation::Fcmov { cond: FcmovCond::E, index: i }));
            assert_eq!(classify(0xda, 0xd0 + i), Ok(Operation::Fcmov { cond: FcmovCond::Be, index: i }));
            assert_eq!(classify(0xda, 0xd8 + i), Ok(Operation::Fcmov { cond: FcmovCond::U, index: i }));
            assert_eq!(classify(0xdb, 0xc0 + i), Ok(Operation::Fcmov { cond: FcmovCond::Nb, index: i }));
            assert_eq!(classify(0xdb, 0xc8 + i), Ok(Operation::Fcmov { cond: FcmovCond::Ne, index: i }));
            assert_eq!(classify(0xdb, 0xd0 + i), Ok(Operation::Fcmov { cond: FcmovCond::Nbe, index: i }));
            assert_eq!(classify(0xdb, 0xd8 + i), Ok(Operation::Fcmov { cond: FcmovCond::Nu, index: i }));
        }
    }
    #[test]
    fn remaining_x87_opcodes_are_classified() {
        assert_eq!(classify(0xd9, 0xd0), Ok(Operation::Fnop));
        assert_eq!(classify(0xd9, 0xe9), Ok(Operation::Fldl2t));
        assert_eq!(classify(0xd9, 0xea), Ok(Operation::Fldl2e));
        assert_eq!(classify(0xd9, 0xf5), Ok(Operation::Fprem1));
        assert_eq!(classify(0xd9, 0xf6), Ok(Operation::Fdecstp));
        assert_eq!(classify(0xd9, 0xf7), Ok(Operation::Fincstp));
        assert_eq!(classify(0xd9, 0xf8), Ok(Operation::Fprem));
        for i in 0..8u8 {
            assert_eq!(classify(0xdd, 0xc0 + i), Ok(Operation::Ffree(i)));
        }
        for mode in [0u8, 1, 2] {
            let m = mode << 6;
            assert_eq!(classify(0xd9, m | 0x10), Ok(Operation::FstM32));
            assert_eq!(classify(0xdb, m | 0x10), Ok(Operation::FistM32));
            assert_eq!(classify(0xdf, m | 0x10), Ok(Operation::FistM16));
        }
    }
    #[test]
    fn unsupported_is_not_silent_success() {
        assert_eq!(classify(0xd9,0xe0),Ok(Operation::Fchs));
        assert_eq!(classify(0xd9,0xe5),Ok(Operation::Fxam));
        assert_eq!(classify(0xd9,0xfc),Ok(Operation::Frndint));
        assert_eq!(classify(0xd9,0xfd),Ok(Operation::Fscale));
        assert_eq!(classify(0xd9,0xfa),Ok(Operation::Fsqrt));
        assert_eq!(classify(0xd9,0xfe),Ok(Operation::Fsin));
        assert_eq!(classify(0xd9,0xff),Ok(Operation::Fcos));
        assert_eq!(classify(0xd9,0xfb),Ok(Operation::Fsincos));
        assert_eq!(classify(0xdd,0x3f),Ok(Operation::FnstswM16));
        assert_eq!(classify(0xd9,0xe4),Ok(Operation::Ftst));
        assert_eq!(classify(0xd9,0xf3),Ok(Operation::Fpatan));
        for (op,modrm) in [(0xdb,0xe5),(0xdf,0xe1),(0xd9,0x08),(0xdd,0x08)] {
            assert_eq!(classify(op,modrm),Err(DecodeError::Unsupported{opcode:op,modrm}));
        }
    }
}

#[cfg(test)]
mod trig_opcode_coverage {
    use super::*;
    #[test]
    fn remaining_x87_trigonometric_opcodes_are_recognized() {
        assert!(classify(0xd9, 0xf2).is_ok(), "D9 F2 is FPTAN");
        assert!(classify(0xd9, 0xf3).is_ok(), "D9 F3 is FPATAN");
    }
}
