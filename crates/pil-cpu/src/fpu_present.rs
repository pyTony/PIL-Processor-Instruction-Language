//! Partial opt-in 80387 backend: register stack, IEEE loads/stores,
//! and finite register/memory arithmetic. Unsupported exceptional/rounding
//! behaviours stop explicitly rather than fabricating successful execution.
use super::{address, classify, convert, math, Arithmetic, Cpu, Extended80, FcmovCond, Instruction, Operation, Outcome, Ram, StackError, X87State};
use crate::{address::{CpuModel, SegmentState}, flow::ExecError, guest::Image, memory::{AccessFault, MemWidth}};
use std::cmp::Ordering;

/// FLD/FSTP m80 is an exact, non-rounded transfer. Do not treat pseudo-
/// denormals, unnormals or NaNs as ordinary numbers until their exceptional
/// x87 behaviour is modelled. Signed zero and infinities have exact bits.
fn supported_m80(value: Extended80) -> bool {
    let exp=value.sign_exponent&0x7fff;
    (exp==0&&value.significand==0) ||
    (exp>0&&exp<0x7fff&&value.significand&(1u64<<63)!=0) ||
    (exp==0x7fff&&(value.significand==1u64<<63||value.significand&(3u64<<62)==(3u64<<62)))
}


#[derive(Clone, Debug, Default)]
pub struct PresentFpu {
    pub state: X87State,
    /// The machine reports unmasked exceptions as an AT does: the 387's
    /// ERROR# sets a busy latch that raises IRQ13 (a booted machine with
    /// its own IRQ13 handler). Without it an unmasked exception stops.
    pub error_irq: bool,
    /// The AT busy latch: set by an unmasked exception, cleared by OUT F0h
    /// or the coprocessor reset (OUT F1h). While it is set the CPU waits on
    /// BUSY# before the next coprocessor instruction.
    pub busy: bool,
    /// Latch for CR0.NE on 486+: true when native #MF reporting is active
    /// for the executing instruction instead of the AT IRQ13/busy-latch path.
    pub native_ne: bool,
}
impl PresentFpu {
    fn reports_errors(&self) -> bool { self.error_irq || self.native_ne }

    fn check_align(cpu: &Cpu, machine: &SegmentState, linear: u32, align_bytes: u8) -> bool {
        machine.check_align(cpu.eflags, linear, align_bytes, cpu.eip).is_ok()
    }

    fn map_exec_fault(error: ExecError) -> Outcome {
        if crate::interrupt::vector(&error).is_some() {
            Outcome::Fault(error)
        } else {
            Outcome::MemoryFault
        }
    }

    fn map_access_fault(error: AccessFault, eip: u32) -> Outcome {
        Self::map_exec_fault(error.error(eip))
    }

    fn resolve_operand(instruction: &Instruction, cpu: &Cpu, machine: &SegmentState,
                       bytes: u32, write: bool, align: u8) -> Result<u32, Outcome> {
        let (offset, context) = address::resolve_state(instruction, cpu, &machine.segments).map_err(Self::map_exec_fault)?;
        let linear = context.translate_span(u64::from(offset), bytes, write, cpu.eip).map_err(Self::map_exec_fault)?;
        if !Self::check_align(cpu, machine, linear, align) {
            return Err(Outcome::AlignmentCheck);
        }
        Ok(linear)
    }

    fn check_write_bytes(ram: &mut Ram, linear: u32, bytes: u32, eip: u32) -> Result<(), Outcome> {
        for i in 0..bytes {
            let address = linear.checked_add(i).ok_or(Outcome::MemoryFault)?;
            ram.check_write(address, MemWidth::Byte).map_err(|e| Self::map_access_fault(e, eip))?;
        }
        Ok(())
    }

    pub fn execute(&mut self, instruction: &Instruction, cpu: &mut Cpu,
                   ram: &mut Ram, image: &Image) -> Outcome {
        self.execute_state(instruction, cpu, ram, &image.segment_state(), image.cpu_model)
    }

    pub fn execute_state(&mut self, instruction: &Instruction, cpu: &mut Cpu,
                         ram: &mut Ram, machine: &SegmentState,
                         cpu_model: CpuModel) -> Outcome {
        // The CPU owns #NM delivery. EM or TS forces #NM on ESC even with a
        // physically installed 80387; WAIT traps only if MP and TS are set.
        let msw = machine.msw;
        self.native_ne = cpu_model.is_486() && (msw & 0x0020 != 0);
        let trap = if instruction.opcode == 0x9b {
            msw & 0x0a == 0x0a
        } else {
            msw & 0x0c != 0
        };
        if trap { return Outcome::NotAvailable; }
        if instruction.opcode == 0x9b {
            if self.native_ne {
                return if self.state.status & 0x0080 != 0 {
                    Outcome::MathFault
                } else {
                    Outcome::Completed
                };
            }
            return if self.busy { Outcome::Busy } else { Outcome::Completed };
        }

        let Some(modrm) = instruction.modrm else { return Outcome::Unsupported; };
        let Ok(operation) = classify(instruction.opcode, modrm) else {
            return Outcome::Unsupported;
        };
        if matches!(operation, Operation::CompareFlags { .. } | Operation::Fcmov { .. })
            && !cpu_model.is_686()
        {
            return Outcome::Fault(ExecError::Exception { eip: cpu.eip, vector: 6 });
        }
        // The 386/486 does not sample ERROR#/BUSY# on the no-wait
        // control/store-status forms (FNINIT, FNCLEX, FNSTSW, FNSTCW, FNSTENV,
        // FNSAVE), so a fault handler can save or clear x87 status first.
        let no_wait = matches!(
            operation,
            Operation::Finit
                | Operation::Fnclex
                | Operation::FnstswAx
                | Operation::FnstswM16
                | Operation::Fnstcw
                | Operation::Fnstenv
                | Operation::Fnsave
        );
        if !no_wait {
            if self.native_ne && self.state.status & 0x0080 != 0 {
                return Outcome::MathFault;
            }
            if self.busy {
                return Outcome::Busy;
            }
        }
        let one = Extended80::from_bits(0x8000_0000_0000_0000, 0x3fff);
        let result: Result<(), StackError> = match operation {
            Operation::Finit => { self.state.finit(); Ok(()) },
            Operation::Fnclex => { self.state.fnclex(); Ok(()) },
            // These control instructions are genuine no-ops on 80387, even
            // with an empty register stack. #NM has already been checked.
            Operation::LegacyControlNop | Operation::Fnop => Ok(()),
            Operation::Fdecstp => { self.state.fdecstp(); Ok(()) },
            Operation::Fincstp => { self.state.fincstp(); Ok(()) },
            Operation::Ffree(i) => { self.state.ffree(usize::from(i)); Ok(()) },
            Operation::FnstswAx => {
                cpu.regs[0] = (cpu.regs[0] & 0xffff_0000) | u32::from(self.state.status);
                Ok(())
            },
            Operation::Fldcw | Operation::Fnstcw | Operation::FnstswM16 =>
                return self.execute_word_memory(operation,instruction,cpu,ram,machine),
            Operation::Fnstenv | Operation::Fldenv =>
                return self.execute_env(operation == Operation::Fnstenv, instruction, cpu, ram, machine),
            Operation::Fnsave | Operation::Frstor =>
                return self.execute_save(operation == Operation::Fnsave, instruction, cpu, ram, machine),
            Operation::Fchs | Operation::Fabs => {
                // Only the sign bit changes: no rounding, TOP and tags stay,
                // and signed zero is kept. An empty ST(0) changes nothing.
                let Some(mut value) = self.state.st(0) else {
                    return self.stack_fault(StackError::Underflow);
                };
                if operation == Operation::Fabs {
                    value.sign_exponent &= 0x7fff;
                } else {
                    value.sign_exponent ^= 0x8000;
                }
                self.state.store(0, value);
                self.state.status &= !0x0200;
                return Outcome::Completed;
            },
            Operation::Fsin | Operation::Fcos => {
                let Some(x) = self.state.st(0) else {
                    return self.stack_fault(StackError::Underflow);
                };
                let computed = match math::sin_cos(x, matches!(operation, Operation::Fcos), self.state.control) {
                    Ok(c) => c,
                    Err(math::MathError::InvalidOperation) => return self.invalid_operation(),
                    Err(math::MathError::Denormal) => return self.denormal_operand(),
                    Err(_) => return Outcome::Unsupported,
                };
                let inexact_unmasked = computed.inexact && self.state.control & 0x0020 == 0;
                if inexact_unmasked && !self.reports_errors() {
                    return Outcome::Unsupported;
                }
                self.state.store(0, computed.value);
                self.state.status &= !0x0600;
                if computed.rounded_up { self.state.status |= 0x0200; }
                if computed.inexact { self.state.status |= 0x0020; }
                if inexact_unmasked { return self.signal_error(); }
                return Outcome::Completed;
            },
            Operation::Fsincos => {
                let Some(x) = self.state.st(0) else {
                    return self.stack_fault(StackError::Underflow);
                };
                let sin_c = match math::sin_cos(x, false, self.state.control) {
                    Ok(c) => c,
                    Err(math::MathError::InvalidOperation) => return self.invalid_operation(),
                    Err(math::MathError::Denormal) => return self.denormal_operand(),
                    Err(_) => return Outcome::Unsupported,
                };
                let cos_c = match math::sin_cos(x, true, self.state.control) {
                    Ok(c) => c,
                    Err(math::MathError::InvalidOperation) => return self.invalid_operation(),
                    Err(math::MathError::Denormal) => return self.denormal_operand(),
                    Err(_) => return Outcome::Unsupported,
                };
                let inexact = sin_c.inexact || cos_c.inexact;
                let inexact_unmasked = inexact && self.state.control & 0x0020 == 0;
                if inexact_unmasked && !self.reports_errors() {
                    return Outcome::Unsupported;
                }
                let mut next_state = self.state.clone();
                next_state.store(0, sin_c.value);

                if let Err(err) = next_state.push(cos_c.value) {
                    return self.stack_fault(err);
                }

                self.state = next_state;
                self.state.status &= !0x0600;
                if cos_c.rounded_up { self.state.status |= 0x0200; }
                if inexact { self.state.status |= 0x0020; }
                if inexact_unmasked { return self.signal_error(); }
                return Outcome::Completed;
            },
            Operation::Fptan => {
                let Some(x) = self.state.st(0) else {
                    return self.stack_fault(StackError::Underflow);
                };
                let computed = match math::fptan(x, self.state.control) {
                    Ok(c) => c,
                    Err(math::MathError::InvalidOperation) => return self.invalid_operation(),
                    Err(math::MathError::Denormal) => return self.denormal_operand(),
                    Err(_) => return Outcome::Unsupported,
                };
                let inexact_unmasked = computed.inexact && self.state.control & 0x0020 == 0;
                if inexact_unmasked && !self.reports_errors() { return Outcome::Unsupported; }
                let mut next_state = self.state.clone();
                next_state.store(0, computed.value);
                if let Err(err) = next_state.push(one) { return self.stack_fault(err); }
                self.state = next_state;
                self.state.status &= !0x0600;
                if computed.rounded_up { self.state.status |= 0x0200; }
                if computed.inexact { self.state.status |= 0x0020; }
                if inexact_unmasked { return self.signal_error(); }
                return Outcome::Completed;
            },
            Operation::Fpatan => {
                let (Some(x), Some(y)) = (self.state.st(0), self.state.st(1)) else {
                    return self.stack_fault(StackError::Underflow);
                };
                let computed = match math::fpatan(y, x, self.state.control) {
                    Ok(c) => c,
                    Err(math::MathError::InvalidOperation) => return self.invalid_operation(),
                    Err(math::MathError::Denormal) => return self.denormal_operand(),
                    Err(_) => return Outcome::Unsupported,
                };
                let inexact_unmasked = computed.inexact && self.state.control & 0x0020 == 0;
                if inexact_unmasked && !self.reports_errors() { return Outcome::Unsupported; }
                self.state.store(1, computed.value);
                self.state.pop().expect("checked FPATAN ST(0)");
                self.state.status &= !0x0600;
                if computed.rounded_up { self.state.status |= 0x0200; }
                if computed.inexact { self.state.status |= 0x0020; }
                if inexact_unmasked { return self.signal_error(); }
                return Outcome::Completed;
            },            Operation::F2xm1 => {
                let Some(x) = self.state.st(0) else {
                    return self.stack_fault(StackError::Underflow);
                };
                // 80387 specifies the result of F2XM1 outside [-1,1] as
                // undefined, not as an invalid opcode. On current x87 hardware
                // FLDPI; F2XM1 leaves the operand unchanged and sets PE.
                // This compatibility behavior allows DOS hardware probes to
                // continue without manufacturing 2^pi - 1. Keep unsupported
                // control modes and unmasked precision exceptions atomic.
                let magnitude_exp = x.sign_exponent & 0x7fff;
                if magnitude_exp > 0x3fff && magnitude_exp < 0x7fff &&
                   x.significand & (1u64 << 63) != 0 {
                    if self.state.control & 0x0f00 != 0x0300 ||
                       self.state.control & 0x0020 == 0 {
                        return Outcome::Unsupported;
                    }
                    self.state.status |= 0x0020;
                    return Outcome::Completed;
                }
                let computed = match math::f2xm1(x, self.state.control) {
                    Ok(c) => c,
                    Err(math::MathError::InvalidOperation) => return self.invalid_operation(),
                    Err(math::MathError::Denormal) => return self.denormal_operand(),
                    Err(_) => return Outcome::Unsupported,
                };
                let inexact_unmasked = computed.inexact && self.state.control & 0x0020 == 0;
                if inexact_unmasked && !self.reports_errors() {
                    return Outcome::Unsupported;
                }
                self.state.store(0, computed.value);
                self.state.status &= !0x0200;
                if computed.rounded_up { self.state.status |= 0x0200; }
                if computed.inexact { self.state.status |= 0x0020; }
                if inexact_unmasked { return self.signal_error(); }
                return Outcome::Completed;
            },
            Operation::Frndint => {
                let Some(x) = self.state.st(0) else {
                    return self.stack_fault(StackError::Underflow);
                };
                let computed = match math::frndint(x, self.state.control) {
                    Ok(c) => c,
                    Err(math::MathError::InvalidOperation) => return self.invalid_operation(),
                    Err(math::MathError::Denormal) => return self.denormal_operand(),
                    Err(_) => return Outcome::Unsupported,
                };
                let inexact_unmasked = computed.inexact && self.state.control & 0x0020 == 0;
                if inexact_unmasked && !self.reports_errors() {
                    return Outcome::Unsupported;
                }
                self.state.store(0, computed.value);
                self.state.status &= !0x0200;
                if computed.rounded_up { self.state.status |= 0x0200; }
                if computed.inexact { self.state.status |= 0x0020; }
                if inexact_unmasked { return self.signal_error(); }
                return Outcome::Completed;
            },
            Operation::Fxam => {
                let raw = self.state.raw_st(0);
                let c1 = if raw.sign_exponent & 0x8000 != 0 { 0x0200 } else { 0 };
                let exp = raw.sign_exponent & 0x7fff;
                let sig = raw.significand;
                let class = if self.state.tag(0) == crate::fpu::Tag::Empty {
                    0x4100 // Empty: C3=1, C2=0, C0=1
                } else if exp == 0 && sig == 0 {
                    0x4000 // Zero: C3=1, C2=0, C0=0
                } else if exp == 0 {
                    0x4400 // Denormal: C3=1, C2=1, C0=0
                } else if exp == 0x7fff {
                    if sig == (1u64 << 63) { 0x0500 } else { 0x0100 } // Infinity / NaN
                } else if sig & (1u64 << 63) != 0 {
                    0x0400 // Normal: C3=0, C2=1, C0=0
                } else {
                    0x0000 // Unnormal: C3=0, C2=0, C0=0
                };
                self.state.status = (self.state.status & !0x4700) | class | c1;
                return Outcome::Completed;
            },
            Operation::Fld1 => self.state.push(one),
            // 80387 ROM constants: exact 80-bit encodings, no host f64 rounding.
            Operation::Fldl2t => self.state.push(Extended80::from_bits(0xd49a_784b_cd1b_8afe, 0x4000)),
            Operation::Fldl2e => self.state.push(Extended80::from_bits(0xb8aa_3b29_5c17_f0bc, 0x3fff)),
            // 80387 FLDPI: exact 80-bit ROM constant, no host f64 rounding.
            Operation::Fldpi => self.state.push(Extended80::from_bits(0xc90f_daa2_2168_c235,0x4000)),
            // 80387 FLDLG2 (D9 EC): log10(2), exact extended-precision ROM constant.
            Operation::Fldlg2 => self.state.push(Extended80::from_bits(0x9a20_9a84_fbcf_f799,0x3ffd)),
            // 80387 FLDLN2 (D9 ED): ln(2), exact extended-precision ROM constant.
            Operation::Fldln2 => self.state.push(Extended80::from_bits(0xb172_17f7_d1cf_79ac,0x3ffe)),
            Operation::Fldz => self.state.push(Extended80::default()),
            Operation::Fprem | Operation::Fprem1 => {
                let (Some(st0), Some(st1)) = (self.state.st(0), self.state.st(1)) else {
                    return self.stack_fault(StackError::Underflow);
                };
                let rem = match math::fprem(st0, st1, matches!(operation, Operation::Fprem1)) {
                    Ok(r) => r,
                    Err(math::MathError::InvalidOperation) => return self.invalid_operation(),
                    Err(math::MathError::Denormal) => return self.denormal_operand(),
                    Err(math::MathError::Underflow { value, inexact, rounded_up }) => {
                        if !self.reports_errors() || self.state.control & 0x0010 != 0 {
                            return Outcome::Unsupported;
                        }
                        self.state.store(0, value);
                        self.state.status &= !0x0200;
                        if rounded_up { self.state.status |= 0x0200; }
                        self.state.status |= 0x0010 | if inexact { 0x0020 } else { 0 };
                        return self.signal_error();
                    }
                    Err(_) => return Outcome::Unsupported,
                };
                self.state.store(0, rem.value);
                self.state.status &= !0x4700;
                if rem.incomplete {
                    self.state.status |= 0x0400;
                } else {
                    if rem.quotient_low3 & 1 != 0 { self.state.status |= 0x0200; }
                    if rem.quotient_low3 & 2 != 0 { self.state.status |= 0x4000; }
                    if rem.quotient_low3 & 4 != 0 { self.state.status |= 0x0100; }
                }
                return Outcome::Completed;
            },
            Operation::Fscale => {
                let (Some(st0), Some(st1)) = (self.state.st(0), self.state.st(1)) else {
                    return self.stack_fault(StackError::Underflow);
                };
                let computed = match math::fscale(st0, st1, self.state.control) {
                    Ok(c) => c,
                    Err(math::MathError::InvalidOperation) => return self.invalid_operation(),
                    Err(math::MathError::Denormal) => return self.denormal_operand(),
                    Err(_) => return Outcome::Unsupported,
                };
                let inexact_unmasked = computed.inexact && self.state.control & 0x0020 == 0;
                if inexact_unmasked && !self.reports_errors() {
                    return Outcome::Unsupported;
                }
                self.state.store(0, computed.value);
                self.state.status &= !0x0200;
                if computed.rounded_up { self.state.status |= 0x0200; }
                if computed.inexact { self.state.status |= 0x0020; }
                if inexact_unmasked { return self.signal_error(); }
                return Outcome::Completed;
            },
            Operation::Fsqrt => {
                let Some(x) = self.state.st(0) else {
                    return self.stack_fault(StackError::Underflow);
                };
                let computed = match math::fsqrt(x, self.state.control) {
                    Ok(c) => c,
                    Err(math::MathError::InvalidOperation) => {
                        if self.state.control & 0x0001 != 0 {
                            let masked = math::masked_invalid_nan(x, Extended80::default());
                            self.state.store(0, masked);
                            self.state.status = (self.state.status & !0x0200) | 0x0001;
                            return Outcome::Completed;
                        }
                        return self.invalid_operation();
                    }
                    Err(math::MathError::Denormal) => return self.denormal_operand(),
                    Err(_) => return Outcome::Unsupported,
                };
                let inexact_unmasked = computed.inexact && self.state.control & 0x0020 == 0;
                if inexact_unmasked && !self.reports_errors() {
                    return Outcome::Unsupported;
                }
                self.state.store(0, computed.value);
                self.state.status &= !0x0200;
                if computed.rounded_up { self.state.status |= 0x0200; }
                if computed.inexact { self.state.status |= 0x0020; }
                if inexact_unmasked { return self.signal_error(); }
                return Outcome::Completed;
            },
            Operation::Fyl2x => {
                let (Some(x), Some(y)) = (self.state.st(0), self.state.st(1)) else {
                    return self.stack_fault(StackError::Underflow);
                };
                let computed = match math::fyl2x(y, x, self.state.control) {
                    Ok(c) => c,
                    Err(math::MathError::InvalidOperation) => return self.invalid_operation(),
                    Err(math::MathError::Denormal) => return self.denormal_operand(),
                    Err(_) => return Outcome::Unsupported,
                };
                let inexact_unmasked = computed.inexact && self.state.control & 0x0020 == 0;
                if inexact_unmasked && !self.reports_errors() {
                    return Outcome::Unsupported;
                }
                self.state.store(1, computed.value);
                self.state.pop().expect("checked FYL2X ST(0)");
                self.state.status &= !0x0200;
                if computed.rounded_up { self.state.status |= 0x0200; }
                if computed.inexact { self.state.status |= 0x0020; }
                if inexact_unmasked { return self.signal_error(); }
                return Outcome::Completed;
            },
            Operation::Fyl2xp1 => {
                let (Some(x), Some(y)) = (self.state.st(0), self.state.st(1)) else {
                    return self.stack_fault(StackError::Underflow);
                };
                let computed = match math::fyl2xp1(y, x, self.state.control) {
                    Ok(c) => c,
                    Err(math::MathError::InvalidOperation) => return self.invalid_operation(),
                    Err(math::MathError::Denormal) => return self.denormal_operand(),
                    Err(_) => return Outcome::Unsupported,
                };
                let inexact_unmasked = computed.inexact && self.state.control & 0x0020 == 0;
                if inexact_unmasked && !self.reports_errors() {
                    return Outcome::Unsupported;
                }
                self.state.store(1, computed.value);
                self.state.pop().expect("checked FYL2XP1 ST(0)");
                self.state.status &= !0x0200;
                if computed.rounded_up { self.state.status |= 0x0200; }
                if computed.inexact { self.state.status |= 0x0020; }
                if inexact_unmasked { return self.signal_error(); }
                return Outcome::Completed;
            },
            Operation::FldSt(i) => self.state.st(usize::from(i))
                .ok_or(StackError::Underflow)
                .and_then(|value| self.state.push(value)),
            Operation::Fxch(i) => self.state.fxch(usize::from(i)),
            Operation::FstpSt(i) => {
                // FSTP permits an empty destination register. The source ST0
                // must exist. No modifications occur on an empty ST0.
                self.state.st(0).ok_or(StackError::Underflow)
                    .and_then(|value| {
                        self.state.store(usize::from(i), value);
                        self.state.pop().map(|_| ())
                    })
            },
            Operation::FstSt(i) => {
                // FST permits an empty destination register. The source ST0
                // must exist. No modifications occur on an empty ST0.
                self.state.st(0).ok_or(StackError::Underflow)
                    .map(|value| {
                        self.state.store(usize::from(i), value);
                    })
            },
            Operation::Arithmetic { kind, index, pop } =>
                return self.execute_arithmetic(kind, index, pop),
            Operation::ArithmeticTo { kind, index } => {
                let dst = usize::from(index);
                let Some(lhs) = self.state.st(dst) else { return self.stack_fault(StackError::Underflow); };
                let Some(rhs) = self.state.st(0) else { return self.stack_fault(StackError::Underflow); };
                return self.commit_arithmetic(kind, lhs, rhs, dst, false);
            },
            Operation::MemoryArithmetic { kind, bytes } =>
                return self.execute_arithmetic_memory(kind, bytes, instruction, cpu, ram, machine),
            Operation::IntegerMemoryArithmetic { kind, bytes } =>
                return self.execute_integer_arithmetic_memory(kind, bytes, instruction, cpu, ram, machine),
            Operation::IntegerCompareMemory { bytes, pop } =>
                return self.compare_integer_memory(bytes, pop, instruction, cpu, ram, machine),
            Operation::Compare { index, pop } =>
                return self.compare_register(index, if pop {1}else{0}),
            Operation::UnorderedCompare { index, pop } =>
                return self.compare_unordered_register(index, u8::from(pop)),
            Operation::UnorderedComparePop2 =>
                return self.compare_unordered_register(1, 2),
            Operation::CompareFlags { index, unordered, pop } =>
                return self.compare_flags(index, unordered, pop, cpu),
            Operation::Fcmov { cond, index } =>
                return self.execute_fcmov(cond, index, cpu),
            Operation::Ftst => {
                let Some(value)=self.state.st(0) else{return self.stack_fault(StackError::Underflow);};
                return self.commit_compare(value,Extended80::default(),0);
            },
            Operation::Fxtract => {
                let Some(value)=self.state.st(0) else{return self.stack_fault(StackError::Underflow);};
                let exponent=value.sign_exponent&0x7fff;
                if exponent==0&&value.significand==0{return self.zero_divide();}
                if exponent==0{return self.denormal_operand();}
                if Self::is_snan_or_unnormal(value){return self.invalid_operation();}
                if exponent==0x7fff{return Outcome::Unsupported;}
                let significand=Extended80::from_bits(value.significand,(value.sign_exponent&0x8000)|0x3fff);
                let exponent=convert::from_i32(i32::from(exponent)-16383);
                let mut next=self.state.clone();next.store(0,exponent);
                if let Err(e)=next.push(significand){return self.stack_fault(e);}
                next.status&=!0x0200;self.state=next;return Outcome::Completed;
            },
            Operation::ComparePop2 =>
                return self.compare_register(1, 2),
            Operation::CompareMemory { bytes, pop } =>
                return self.compare_memory(bytes, pop, instruction, cpu, ram, machine),
            Operation::FldM32 | Operation::FstM32 | Operation::FstpM32 |
            Operation::FldM64 | Operation::FstM64 | Operation::FstpM64 |
            Operation::FldM80 | Operation::FstpM80 |
            Operation::FildM16 | Operation::FildM32 | Operation::FildM64 |
            Operation::FistM16 | Operation::FistM32 |
            Operation::FistpM16 | Operation::FistpM32 | Operation::FistpM64 |
            Operation::FbstpM80 | Operation::FbldM80 =>
                return self.execute_memory(operation,instruction,cpu,ram,machine),
        };
        match result {
            Ok(()) => Outcome::Completed,
            Err(error) => self.stack_fault(error),
        }
    }



    /// FLDCW/FNSTCW/FNSTSW m16 use the same segment and effective-address model
    /// as all other x87 memory operands. An unsuccessful read/write cannot
    /// change the control word, RAM or instruction retirement state.
    fn execute_word_memory(&mut self, operation:Operation,
                           instruction:&Instruction, cpu:&Cpu,
                           ram:&mut Ram, machine:&SegmentState) -> Outcome {
        let write=matches!(operation,Operation::Fnstcw|Operation::FnstswM16);
        let linear=match Self::resolve_operand(instruction,cpu,machine,2,write,2) {
            Ok(linear)=>linear,
            Err(stop)=>return stop,
        };
        if write {
            if let Err(e)=ram.check_write(linear,MemWidth::Word) {
                return Self::map_access_fault(e,cpu.eip);
            }
            let value=match operation {
                Operation::Fnstcw=>self.state.control,
                Operation::FnstswM16=>self.state.status,
                _=>unreachable!(),
            };
            if let Err(e)=ram.store(linear,MemWidth::Word,u32::from(value)) {
                return Self::map_access_fault(e,cpu.eip);
            }
        } else {
            let control=match ram.load(linear,MemWidth::Word) {
                Ok(v)=>v,
                Err(e)=>return Self::map_access_fault(e,cpu.eip),
            };
            // Preserve the guest control word. The finite arithmetic backend
            // still explicitly rejects unsupported precision/rounding modes.
            self.state.control=control as u16;
        }
        Outcome::Completed
    }

    fn read_env_words(wide: bool, linear: u32, ram: &Ram, eip: u32) -> Result<[u32; 7], Outcome> {
        let width = if wide { MemWidth::Dword } else { MemWidth::Word };
        let step = if wide { 4u32 } else { 2u32 };
        let mut words = [0u32; 7];
        for (i, slot) in words.iter_mut().enumerate() {
            let addr = linear.checked_add((i as u32) * step).ok_or(Outcome::MemoryFault)?;
            *slot = ram.load(addr, width).map_err(|e| Self::map_access_fault(e, eip))?;
        }
        Ok(words)
    }

    fn write_env_words(&self, wide: bool, linear: u32, ram: &mut Ram, eip: u32) -> Result<(), Outcome> {
        let width = if wide { MemWidth::Dword } else { MemWidth::Word };
        let step = if wide { 4u32 } else { 2u32 };
        for i in 0..7u32 {
            let addr = linear.checked_add(i * step).ok_or(Outcome::MemoryFault)?;
            ram.check_write(addr, width).map_err(|e| Self::map_access_fault(e, eip))?;
        }
        let words: [u32; 7] = if wide {
            [
                u32::from(self.state.control),
                u32::from(self.state.status),
                u32::from(self.state.tag_word()),
                self.state.instruction_pointer,
                u32::from(self.state.instruction_selector) | (u32::from(self.state.last_opcode & 0x07ff) << 16),
                self.state.operand_pointer,
                u32::from(self.state.operand_selector),
            ]
        } else {
            [
                u32::from(self.state.control),
                u32::from(self.state.status),
                u32::from(self.state.tag_word()),
                self.state.instruction_pointer & 0xffff,
                u32::from(self.state.instruction_selector),
                self.state.operand_pointer & 0xffff,
                u32::from(self.state.operand_selector),
            ]
        };
        for (i, &val) in words.iter().enumerate() {
            let addr = linear.checked_add((i as u32) * step).ok_or(Outcome::MemoryFault)?;
            ram.store(addr, width, val).map_err(|e| Self::map_access_fault(e, eip))?;
        }
        Ok(())
    }

    fn apply_env_words(&mut self, wide: bool, words: &[u32; 7]) {
        self.state.control = words[0] as u16;
        self.state.status = words[1] as u16;
        self.state.set_tag_word(words[2] as u16);
        if wide {
            self.state.instruction_pointer = words[3];
            self.state.instruction_selector = words[4] as u16;
            self.state.last_opcode = ((words[4] >> 16) as u16) & 0x07ff;
            self.state.operand_pointer = words[5];
            self.state.operand_selector = words[6] as u16;
        } else {
            self.state.instruction_pointer = words[3] & 0xffff;
            self.state.instruction_selector = words[4] as u16;
            self.state.operand_pointer = words[5] & 0xffff;
            self.state.operand_selector = words[6] as u16;
        }
    }

    /// FNSTENV/FLDENV m14/m28 store or restore the x87 environment atomically.
    fn execute_env(&mut self, store: bool, instruction: &Instruction, cpu: &Cpu,
                   ram: &mut Ram, machine: &SegmentState) -> Outcome {
        let wide = instruction.operand_32;
        let span = if wide { 28 } else { 14 };
        let linear = match Self::resolve_operand(instruction, cpu, machine, span, store, if wide { 4 } else { 2 }) {
            Ok(linear) => linear,
            Err(stop) => return stop,
        };
        if store {
            if let Err(stop) = self.write_env_words(wide, linear, ram, cpu.eip) {
                return stop;
            }
            self.state.control |= 0x003f;
        } else {
            let words = match Self::read_env_words(wide, linear, ram, cpu.eip) {
                Ok(w) => w,
                Err(stop) => return stop,
            };
            self.apply_env_words(wide, &words);
        }
        Outcome::Completed
    }

    /// FNSAVE/FRSTOR: the 14- or 28-byte environment followed by ST(0) to
    /// ST(7), ten bytes each. The whole area is checked before anything is
    /// written or loaded; FNSAVE ends in the FNINIT state.
    fn execute_save(&mut self, store: bool, instruction: &Instruction, cpu: &Cpu,
                    ram: &mut Ram, machine: &SegmentState) -> Outcome {
        let wide = instruction.operand_32;
        let env = if wide { 28u32 } else { 14u32 };
        let linear = match Self::resolve_operand(instruction, cpu, machine, env + 80, store, if wide { 4 } else { 2 }) {
            Ok(linear) => linear,
            Err(stop) => return stop,
        };
        if store {
            if let Err(stop) = Self::check_write_bytes(ram, linear, env + 80, cpu.eip) {
                return stop;
            }
            let registers: Vec<[u8; 10]> = (0..8).map(|i| self.state.raw_st(i).to_le_bytes()).collect();
            if let Err(stop) = self.write_env_words(wide, linear, ram, cpu.eip) {
                return stop;
            }
            self.state.control |= 0x003f;
            for (i, bytes) in registers.iter().enumerate() {
                for (j, &b) in bytes.iter().enumerate() {
                    let addr = linear + env + (i * 10 + j) as u32;
                    if let Err(e) = ram.store(addr, MemWidth::Byte, u32::from(b)) {
                        return Self::map_access_fault(e, cpu.eip);
                    }
                }
            }
            self.state.finit();
        } else {
            let words = match Self::read_env_words(wide, linear, ram, cpu.eip) {
                Ok(w) => w,
                Err(stop) => return stop,
            };
            let mut registers = [[0u8; 10]; 8];
            for (i, value) in registers.iter_mut().enumerate() {
                for (j, b) in value.iter_mut().enumerate() {
                    let Some(addr) = linear.checked_add(env + (i * 10 + j) as u32) else {
                        return Outcome::MemoryFault;
                    };
                    let v = match ram.load(addr, MemWidth::Byte) {
                        Ok(v) => v,
                        Err(e) => return Self::map_access_fault(e, cpu.eip),
                    };
                    *b = v as u8;
                }
            }
            self.apply_env_words(wide, &words);
            for (i, bytes) in registers.iter().enumerate() {
                self.state.set_raw(i, Extended80::from_le_bytes(*bytes));
            }
        }
        Outcome::Completed
    }

    /// Register arithmetic validates both operands before any state change.
    fn execute_arithmetic(&mut self, kind: Arithmetic, index: u8, pop: bool) -> Outcome {
        let dst = if pop { usize::from(index) } else { 0 };
        let src = if pop { 0 } else { usize::from(index) };
        let Some(lhs) = self.state.st(dst) else {
            return self.stack_fault(StackError::Underflow);
        };
        let Some(rhs) = self.state.st(src) else {
            return self.stack_fault(StackError::Underflow);
        };
        self.commit_arithmetic(kind, lhs, rhs, dst, pop)
    }

    fn is_snan_or_unnormal(value: Extended80) -> bool {
        let exp = value.sign_exponent & 0x7fff;
        if exp == 0 {
            return false;
        }
        if exp < 0x7fff {
            return value.significand & (1u64 << 63) == 0;
        }
        if value.significand & (1u64 << 63) == 0 {
            return true;
        }
        value.significand & (1u64 << 62) == 0 && value.significand & ((1u64 << 62) - 1) != 0
    }

    /// Read an IEEE binary32 or binary64 memory operand, raising unmasked DE
    /// on subnormals and IE on SNaNs. Quiet NaNs widen to extended precision so
    /// loads/arithmetic propagate them and comparisons enforce their own rules.
    fn read_ieee_memory(&mut self, bytes: u32, linear: u32,
                        ram: &Ram, eip: u32) -> Result<Extended80, Outcome> {
        let low = ram.load(linear, MemWidth::Dword).map_err(|e| Self::map_access_fault(e, eip))?;
        if bytes == 4 {
            let exp = low & 0x7f80_0000;
            let frac = low & 0x007f_ffff;
            if exp == 0 && frac != 0 && self.reports_errors() && self.state.control & 0x0002 == 0 {
                return Err(self.denormal_operand());
            }
            if exp == 0x7f80_0000 && frac != 0 && frac & 0x0040_0000 == 0 {
                return Err(self.invalid_operation());
            }
            convert::from_f32_bits(low).map_err(|_| Outcome::Unsupported)
        } else {
            let high = linear.checked_add(4).ok_or(Outcome::MemoryFault)?;
            let upper = ram.load(high, MemWidth::Dword).map_err(|e| Self::map_access_fault(e, eip))?;
            let bits = u64::from(low) | (u64::from(upper) << 32);
            let exp = bits & 0x7ff0_0000_0000_0000;
            let frac = bits & 0x000f_ffff_ffff_ffff;
            if exp == 0 && frac != 0 && self.reports_errors() && self.state.control & 0x0002 == 0 {
                return Err(self.denormal_operand());
            }
            if exp == 0x7ff0_0000_0000_0000 && frac != 0 && frac & 0x0008_0000_0000_0000 == 0 {
                return Err(self.invalid_operation());
            }
            convert::from_f64_bits(bits).map_err(|_| Outcome::Unsupported)
        }
    }

    /// Memory arithmetic uses the same effective-address and segment checks
    /// as FLD/FSTP, without writing RAM or changing the x87 stack until
    /// the entire IEEE source and arithmetic result are valid.
    fn execute_arithmetic_memory(&mut self, kind: Arithmetic, bytes: u32,
                                 instruction: &Instruction, cpu: &Cpu,
                                 ram: &mut Ram, machine: &SegmentState) -> Outcome {
        let Some(lhs) = self.state.st(0) else {
            return self.stack_fault(StackError::Underflow);
        };
        let linear = match Self::resolve_operand(instruction, cpu, machine, bytes, false, bytes as u8) {
            Ok(linear) => linear,
            Err(stop) => return stop,
        };
        let rhs = match self.read_ieee_memory(bytes, linear, ram, cpu.eip) {
            Ok(v) => v,
            Err(stop) => return stop,
        };
        self.commit_arithmetic(kind, lhs, rhs, 0, false)
    }

    /// Read a signed integer x87 memory operand without changing any CPU,
    /// coprocessor or RAM state. All integer ESC instructions share segment
    /// selection, effective-address decoding and protection checks.
    fn integer_memory_operand(bytes:u32, instruction:&Instruction, cpu:&Cpu,
                              ram:&Ram, machine:&SegmentState) -> Result<Extended80,Outcome> {
        let width=match bytes {
            2=>MemWidth::Word,
            4=>MemWidth::Dword,
            _=>return Err(Outcome::Unsupported),
        };
        let linear=Self::resolve_operand(instruction,cpu,machine,bytes,false,bytes as u8)?;
        let raw=ram.load(linear,width).map_err(|e|Self::map_access_fault(e,cpu.eip))?;
        let value=if bytes==2 { i32::from(raw as u16 as i16) } else { raw as i32 };
        // Every m16int/m32int is representable exactly in x87 extended precision.
        Ok(convert::from_i32(value))
    }

    /// DA /0,/1,/4-/7 and DE equivalents use the same precision,
    /// exception-mask and atomic-commit rules as real-memory arithmetic.
    fn execute_integer_arithmetic_memory(&mut self,kind:Arithmetic,bytes:u32,
                                         instruction:&Instruction,cpu:&Cpu,
                                         ram:&Ram,machine:&SegmentState)->Outcome {
        let Some(lhs)=self.state.st(0) else {
            return self.stack_fault(StackError::Underflow);
        };
        let rhs=match Self::integer_memory_operand(bytes,instruction,cpu,ram,machine){
            Ok(value)=>value,
            Err(stop)=>return stop,
        };
        self.commit_arithmetic(kind,lhs,rhs,0,false)
    }

    /// DA/DE /2 and /3 share the ordinary x87 condition codes and only
    /// FICOMP pops. Failed reads, unordered operands and empty registers
    /// must not pop or alter the status word.
    fn compare_integer_memory(&mut self,bytes:u32,pop:bool,
                              instruction:&Instruction,cpu:&Cpu,
                              ram:&Ram,machine:&SegmentState)->Outcome {
        let Some(lhs)=self.state.st(0) else {
            return self.stack_fault(StackError::Underflow);
        };
        let rhs=match Self::integer_memory_operand(bytes,instruction,cpu,ram,machine){
            Ok(value)=>value,
            Err(stop)=>return stop,
        };
        self.commit_compare(lhs,rhs,u8::from(pop))
    }

    /// Atomic retirement shared by register and memory arithmetic. Pre-
    /// computation exceptions (IE, DE, ZE) leave the destination and stack as
    /// they were; post-computation exceptions (OE, UE with +/-24576 exponent
    /// bias adjustment, and PE) store the rounded result and pop. With
    /// `error_irq` any unmasked exception sets ES and B and signals ERROR#
    /// (IRQ13 on an AT); without that wiring it stops as unsupported.
    fn commit_arithmetic(&mut self, kind: Arithmetic, lhs: Extended80,
                         rhs: Extended80, dst: usize, pop: bool) -> Outcome {
        let computed = match math::calculate(kind, lhs, rhs, self.state.control) {
            Ok(c) => c,
            Err(math::MathError::InvalidOperation) => {
                if self.state.control & 0x0001 != 0 {
                    self.state.store(dst, math::masked_invalid_nan(lhs, rhs));
                    if pop { self.state.pop().expect("checked arithmetic ST(0)"); }
                    self.state.status = (self.state.status & !0x0200) | 0x0001;
                    return Outcome::Completed;
                }
                return self.invalid_operation();
            }
            Err(math::MathError::Denormal) => return self.denormal_operand(),
            Err(math::MathError::Overflow { value, inexact, rounded_up }) => {
                if !self.reports_errors() || self.state.control & 0x0008 != 0 {
                    return Outcome::Unsupported;
                }
                self.state.store(dst, value);
                if pop { self.state.pop().expect("checked arithmetic ST(0)"); }
                self.state.status &= !0x0200;
                if rounded_up { self.state.status |= 0x0200; }
                self.state.status |= 0x0008 | if inexact { 0x0020 } else { 0 };
                return self.signal_error();
            }
            Err(math::MathError::Underflow { value, inexact, rounded_up }) => {
                if !self.reports_errors() || self.state.control & 0x0010 != 0 {
                    return Outcome::Unsupported;
                }
                self.state.store(dst, value);
                if pop { self.state.pop().expect("checked arithmetic ST(0)"); }
                self.state.status &= !0x0200;
                if rounded_up { self.state.status |= 0x0200; }
                self.state.status |= 0x0010 | if inexact { 0x0020 } else { 0 };
                return self.signal_error();
            }
            Err(math::MathError::Unsupported) => return Outcome::Unsupported,
        };
        let zero_unmasked = computed.zero_divide && self.state.control & 0x0004 == 0;
        let inexact_unmasked = computed.inexact && self.state.control & 0x0020 == 0;
        if (zero_unmasked || inexact_unmasked) && !self.reports_errors() {
            return Outcome::Unsupported;
        }
        if zero_unmasked {
            self.state.status = (self.state.status & !0x0200) | 0x0004;
            return self.signal_error();
        }
        self.state.store(dst, computed.value);
        if pop { self.state.pop().expect("checked arithmetic ST(0)"); }
        // C1 describes upward rounding; ZE/PE record masked exceptions.
        self.state.status &= !0x0200;
        if computed.rounded_up { self.state.status |= 0x0200; }
        if computed.zero_divide { self.state.status |= 0x0004; }
        if computed.inexact { self.state.status |= 0x0020; }
        if inexact_unmasked { return self.signal_error(); }
        Outcome::Completed
    }

    fn stack_fault(&mut self, err: StackError) -> Outcome {
        if self.reports_errors() && self.state.control & 0x0001 == 0 {
            self.state.status = (self.state.status & !0x0200) | 0x0041
                | if err == StackError::Overflow { 0x0200 } else { 0 };
            return self.signal_error();
        }
        Outcome::StackFault(err)
    }

    fn invalid_operation(&mut self) -> Outcome {
        if self.reports_errors() && self.state.control & 0x0001 == 0 {
            self.state.status = (self.state.status & !0x0200) | 0x0001;
            return self.signal_error();
        }
        Outcome::Unsupported
    }

    fn denormal_operand(&mut self) -> Outcome {
        if self.reports_errors() && self.state.control & 0x0002 == 0 {
            self.state.status = (self.state.status & !0x0200) | 0x0002;
            return self.signal_error();
        }
        Outcome::Unsupported
    }

    fn zero_divide(&mut self) -> Outcome {
        if self.reports_errors() && self.state.control & 0x0004 == 0 {
            self.state.status = (self.state.status & !0x0200) | 0x0004;
            return self.signal_error();
        }
        Outcome::Unsupported
    }

    /// An unmasked exception: the error summary (ES) and busy (B) bits go
    /// on. On 486+ with CR0.NE=1 the instruction retires cleanly and the next
    /// wait/numeric instruction delivers native #MF; otherwise ERROR# sets the
    /// AT busy latch (IRQ13) until port F0h is written.
    fn signal_error(&mut self) -> Outcome {
        self.state.status |= 0x8080;
        if self.native_ne {
            Outcome::Completed
        } else {
            self.busy = true;
            Outcome::ErrorSignalled
        }
    }

    /// Comparisons change only C0/C1/C2/C3 and optionally pop the stack.
    /// Never change condition codes or TOP for missing operands/NaNs.
    fn commit_compare(&mut self, lhs:Extended80, rhs:Extended80,
                      pops:u8) -> Outcome {
        let order = match math::compare(lhs, rhs) {
            Ok(o) => o,
            Err(math::MathError::InvalidOperation) => {
                if self.state.control & 0x0001 != 0
                    && (math::is_qnan(lhs) || math::is_qnan(rhs) || math::is_snan(lhs) || math::is_snan(rhs))
                {
                    self.state.status = (self.state.status & !0x4700) | 0x4501;
                    for _ in 0..pops {
                        self.state.pop().expect("all comparison pops validated before commit");
                    }
                    return Outcome::Completed;
                }
                return self.invalid_operation();
            }
            Err(math::MathError::Denormal) => return self.denormal_operand(),
            Err(_) => return Outcome::Unsupported,
        };
        self.state.status &= !0x4700;
        match order {
            Ordering::Less=>self.state.status|=0x0100,
            Ordering::Equal=>self.state.status|=0x4000,
            Ordering::Greater=>{},
        }
        for _ in 0..pops {
            self.state.pop().expect("all comparison pops validated before commit");
        }
        Outcome::Completed
    }

    /// FUCOM/FUCOMP are quiet comparisons: a quiet NaN sets C3,C2,C0
    /// without signalling invalid-operation. Other exceptional encodings
    /// remain unsupported rather than silently changing x87 state.
    fn compare_unordered_register(&mut self, index:u8, pops:u8) -> Outcome {
        let (Some(lhs),Some(rhs))=(self.state.st(0),self.state.st(usize::from(index))) else {
            return self.stack_fault(StackError::Underflow);
        };
        if Self::is_snan_or_unnormal(lhs)||Self::is_snan_or_unnormal(rhs){
            return self.invalid_operation();
        }
        let quiet_nan=|x:Extended80| {
            x.sign_exponent & 0x7fff == 0x7fff &&
            x.significand & (3u64<<62) == (3u64<<62)
        };
        if quiet_nan(lhs)||quiet_nan(rhs){
            self.state.status=(self.state.status&!0x4700)|0x4500;
            for _ in 0..pops {self.state.pop().expect("FUCOMP/FUCOMPP checked ST(0) and ST(i)");}
            return Outcome::Completed;
        }
        self.commit_compare(lhs,rhs,pops)
    }

    /// Pentium Pro (i686) FCOMI/FCOMIP/FUCOMI/FUCOMIP: compare ST(0) and ST(i)
    /// directly into EFLAGS (ZF, PF, CF; OF, SF, AF cleared) without touching
    /// FPU condition codes C0..C3.
    fn compare_flags(&mut self, index: u8, unordered: bool, pop: bool, cpu: &mut Cpu) -> Outcome {
        const ARITH_MASK: u32 = 0x08d5;
        let (Some(lhs), Some(rhs)) = (self.state.st(0), self.state.st(usize::from(index))) else {
            return self.stack_fault(StackError::Underflow);
        };
        let commit = |cpu: &mut Cpu, state: &mut X87State, bits: u32| {
            cpu.eflags = (cpu.eflags & !ARITH_MASK) | bits;
            cpu.undefined_flags &= !ARITH_MASK;
            if pop { state.pop().expect("FCOMIP/FUCOMIP checked ST(0) and ST(i)"); }
            Outcome::Completed
        };
        if Self::is_snan_or_unnormal(lhs) || Self::is_snan_or_unnormal(rhs) {
            if self.state.control & 0x0001 != 0 {
                self.state.status |= 0x0001;
                return commit(cpu, &mut self.state, 0x0045);
            }
            return self.invalid_operation();
        }
        if math::is_qnan(lhs) || math::is_qnan(rhs) {
            if unordered {
                return commit(cpu, &mut self.state, 0x0045);
            }
            if self.state.control & 0x0001 != 0 {
                self.state.status |= 0x0001;
                return commit(cpu, &mut self.state, 0x0045);
            }
            return self.invalid_operation();
        }
        let order = match math::compare(lhs, rhs) {
            Ok(o) => o,
            Err(math::MathError::Denormal) => return self.denormal_operand(),
            Err(math::MathError::InvalidOperation) => return self.invalid_operation(),
            Err(_) => return Outcome::Unsupported,
        };
        let bits = match order {
            Ordering::Greater => 0x0000,
            Ordering::Less => 0x0001,
            Ordering::Equal => 0x0040,
        };
        commit(cpu, &mut self.state, bits)
    }

    /// Pentium Pro (i686) FCMOVcc: copy ST(i) into ST(0) when EFLAGS matches
    /// `cond`; when not taken, ST(0) and the stack are untouched.
    fn execute_fcmov(&mut self, cond: FcmovCond, index: u8, cpu: &Cpu) -> Outcome {
        let cf = cpu.eflags & 0x01 != 0;
        let pf = cpu.eflags & 0x04 != 0;
        let zf = cpu.eflags & 0x40 != 0;
        let taken = match cond {
            FcmovCond::B => cf,
            FcmovCond::E => zf,
            FcmovCond::Be => cf || zf,
            FcmovCond::U => pf,
            FcmovCond::Nb => !cf,
            FcmovCond::Ne => !zf,
            FcmovCond::Nbe => !cf && !zf,
            FcmovCond::Nu => !pf,
        };
        if !taken {
            return Outcome::Completed;
        }
        let (Some(_), Some(value)) = (self.state.st(0), self.state.st(usize::from(index))) else {
            return self.stack_fault(StackError::Underflow);
        };
        self.state.store(0, value);
        Outcome::Completed
    }

    fn compare_register(&mut self, index:u8, pops:u8) -> Outcome {
        let Some(lhs)=self.state.st(0) else {
            return self.stack_fault(StackError::Underflow);
        };
        let Some(rhs)=self.state.st(usize::from(index)) else {
            return self.stack_fault(StackError::Underflow);
        };
        self.commit_compare(lhs,rhs,pops)
    }

    fn compare_memory(&mut self, bytes:u32, pop:bool,
                      instruction:&Instruction, cpu:&Cpu,
                      ram:&mut Ram, machine:&SegmentState)->Outcome {
        let Some(lhs)=self.state.st(0) else {
            return self.stack_fault(StackError::Underflow);
        };
        let linear=match Self::resolve_operand(instruction,cpu,machine,bytes,false,bytes as u8) {
            Ok(linear)=>linear,
            Err(stop)=>return stop,
        };
        let rhs=match self.read_ieee_memory(bytes,linear,ram,cpu.eip){
            Ok(v)=>v,
            Err(stop)=>return stop,
        };
        self.commit_compare(lhs,rhs,u8::from(pop))
    }

    /// Load/store IEEE m32/m64 or exact extended m80. Segment permission and complete span are
    /// checked before RAM access; FSTP commits a pop only after a successful write.
    fn execute_memory(&mut self,operation:Operation,instruction:&Instruction,
                      cpu:&Cpu,ram:&mut Ram,machine:&SegmentState)->Outcome {
        let write=matches!(operation,Operation::FstM32|Operation::FstM64|Operation::FstpM32|Operation::FstpM64|Operation::FstpM80|Operation::FistM16|Operation::FistM32|Operation::FistpM16|Operation::FistpM32|Operation::FistpM64|Operation::FbstpM80);
        let pop=matches!(operation,Operation::FstpM32|Operation::FstpM64|Operation::FstpM80|Operation::FistpM16|Operation::FistpM32|Operation::FistpM64|Operation::FbstpM80);
        let bytes: u32=match operation {
            Operation::FildM16|Operation::FistM16|Operation::FistpM16=>2,
            Operation::FldM32|Operation::FstM32|Operation::FstpM32|Operation::FildM32|Operation::FistM32|Operation::FistpM32=>4,
            Operation::FldM64|Operation::FstM64|Operation::FstpM64|Operation::FildM64|Operation::FistpM64=>8,
            Operation::FldM80|Operation::FstpM80|Operation::FbstpM80|Operation::FbldM80=>10,
            _=>return Outcome::Unsupported,
        };
        let align=if bytes==10 {
            if matches!(operation,Operation::FbldM80|Operation::FbstpM80){1}else{2}
        } else { bytes as u8 };
        let linear=match Self::resolve_operand(instruction,cpu,machine,bytes,write,align) {
            Ok(linear)=>linear,
            Err(stop)=>return stop,
        };
        if bytes==2 && !write {
            let raw=match ram.load(linear,MemWidth::Word) {
                Ok(v)=>v,
                Err(e)=>return Self::map_access_fault(e,cpu.eip),
            };
            let value=convert::from_i32(i32::from(raw as i16));
            return match self.state.push(value) {
                Ok(())=>Outcome::Completed,
                Err(err)=>self.stack_fault(err),
            };
        }
        let Some(high)=linear.checked_add(4) else {return Outcome::MemoryFault;};
        if bytes==10 {
            let Some(top)=linear.checked_add(8) else {return Outcome::MemoryFault;};
            if !write {
                let lo=match ram.load(linear,MemWidth::Dword) {
                    Ok(v)=>v,
                    Err(e)=>return Self::map_access_fault(e,cpu.eip),
                };
                let hi=match ram.load(high,MemWidth::Dword) {
                    Ok(v)=>v,
                    Err(e)=>return Self::map_access_fault(e,cpu.eip),
                };
                let se=match ram.load(top,MemWidth::Word) {
                    Ok(v)=>v,
                    Err(e)=>return Self::map_access_fault(e,cpu.eip),
                };
                let value=if operation==Operation::FbldM80{
                    let mut raw=[0u8;10];raw[..4].copy_from_slice(&lo.to_le_bytes());
                    raw[4..8].copy_from_slice(&hi.to_le_bytes());raw[8..].copy_from_slice(&(se as u16).to_le_bytes());
                    let Ok(value)=convert::from_bcd80(raw) else{return Outcome::Unsupported;};value
                }else{Extended80::from_bits(u64::from(lo)|(u64::from(hi)<<32),se as u16)};
                if !supported_m80(value){return Outcome::Unsupported;}
                return match self.state.push(value) {
                    Ok(())=>Outcome::Completed,
                    Err(e)=>self.stack_fault(e),
                };
            }
            let Some(value)=self.state.st(0) else {
                return self.stack_fault(StackError::Underflow);
            };
            // Validate every byte of the 10-byte destination before numeric
            // exceptions or writes, so protection failures take precedence.
            if let Err(stop)=Self::check_write_bytes(ram,linear,10,cpu.eip) {
                return stop;
            }
            if matches!(operation,Operation::FbstpM80) {
                if (value.sign_exponent&0x7fff)==0 && value.significand!=0 {
                    return self.denormal_operand();
                }
                if (self.state.control&0x0300)==0x0100 {
                    return Outcome::Unsupported;
                }
                let Ok((raw,inexact,rounded_up))=convert::to_bcd80(value,self.state.control) else {
                    return self.invalid_operation();
                };
                let inexact_unmasked=inexact && self.state.control & 0x0020 == 0;
                if inexact_unmasked && !self.reports_errors() {
                    return Outcome::Unsupported;
                }
                let lo=u32::from_le_bytes([raw[0],raw[1],raw[2],raw[3]]);
                let hi=u32::from_le_bytes([raw[4],raw[5],raw[6],raw[7]]);
                let ex=u16::from_le_bytes([raw[8],raw[9]]);
                for (addr,width,val) in [(linear,MemWidth::Dword,lo),(high,MemWidth::Dword,hi),(top,MemWidth::Word,u32::from(ex))] {
                    if let Err(e)=ram.store(addr,width,val) {
                        return Self::map_access_fault(e,cpu.eip);
                    }
                }
                self.state.status &= !0x0200;
                if rounded_up { self.state.status |= 0x0200; }
                if inexact { self.state.status |= 0x0020; }
                self.state.pop().expect("FBSTP m80 checked ST(0)");
                if inexact_unmasked { return self.signal_error(); }
                return Outcome::Completed;
            }
            if !supported_m80(value){return Outcome::Unsupported;}
            let raw=value.to_le_bytes();
            let lo=u32::from_le_bytes([raw[0],raw[1],raw[2],raw[3]]);
            let hi=u32::from_le_bytes([raw[4],raw[5],raw[6],raw[7]]);
            let ex=u16::from_le_bytes([raw[8],raw[9]]);
            for (addr,width,val) in [(linear,MemWidth::Dword,lo),(high,MemWidth::Dword,hi),(top,MemWidth::Word,u32::from(ex))] {
                if let Err(e)=ram.store(addr,width,val) {
                    return Self::map_access_fault(e,cpu.eip);
                }
            }
            self.state.pop().expect("FSTP m80 checked ST(0)");
            return Outcome::Completed;
        }
        if !write {
            if matches!(operation,Operation::FildM32) {
                let low=match ram.load(linear,MemWidth::Dword) {
                    Ok(v)=>v,
                    Err(e)=>return Self::map_access_fault(e,cpu.eip),
                };
                return match self.state.push(convert::from_i32(low as i32)) {
                    Ok(())=>Outcome::Completed,
                    Err(err)=>self.stack_fault(err),
                };
            }
            if matches!(operation,Operation::FildM64) {
                let low=match ram.load(linear,MemWidth::Dword) {
                    Ok(v)=>v,
                    Err(e)=>return Self::map_access_fault(e,cpu.eip),
                };
                let upper=match ram.load(high,MemWidth::Dword) {
                    Ok(v)=>v,
                    Err(e)=>return Self::map_access_fault(e,cpu.eip),
                };
                let bits = u64::from(low)|(u64::from(upper)<<32);
                return match self.state.push(convert::from_i64(bits as i64)) {
                    Ok(())=>Outcome::Completed,
                    Err(err)=>self.stack_fault(err),
                };
            }
            let value=match self.read_ieee_memory(bytes,linear,ram,cpu.eip){
                Ok(v)=>v,
                Err(stop)=>return stop,
            };
            return match self.state.push(value){
                Ok(())=>Outcome::Completed,
                Err(err)=>self.stack_fault(err),
            };
        }
        let Some(value)=self.state.st(0) else {
            return self.stack_fault(StackError::Underflow);
        };
        if matches!(operation,Operation::FistM16|Operation::FistM32|Operation::FistpM16|Operation::FistpM32|Operation::FistpM64) {
            if let Err(stop)=Self::check_write_bytes(ram,linear,bytes,cpu.eip) {
                return stop;
            }
            if (value.sign_exponent&0x7fff)==0 && value.significand!=0 {
                return self.denormal_operand();
            }
            if (self.state.control&0x0300)==0x0100 {
                return Outcome::Unsupported;
            }
            let converted=convert::to_i64(value,self.state.control).ok().filter(|&(ival,_,_)|{
                (bytes!=2 || i16::try_from(ival).is_ok()) && (bytes!=4 || i32::try_from(ival).is_ok())
            });
            let Some((ival,inexact,rounded_up))=converted else {
                // Masked #IA (IM=1): store the integer indefinite (8000h /
                // 80000000h / 8000000000000000h), set IE, clear C1, and pop
                // for FISTP. Unmasked #IA leaves memory and stack untouched.
                if self.state.control & 0x0001 != 0 {
                    let width=if bytes==2{MemWidth::Word}else{MemWidth::Dword};
                    let (lo,hi)=match bytes {
                        2 => (0x8000u32, 0u32),
                        4 => (0x8000_0000u32, 0u32),
                        _ => (0u32, 0x8000_0000u32),
                    };
                    if ram.store(linear,width,lo).is_err()
                        ||(bytes==8&&ram.store(high,MemWidth::Dword,hi).is_err()) {
                        return Outcome::MemoryFault;
                    }
                    self.state.status = (self.state.status & !0x0200) | 0x0001;
                    if pop { self.state.pop().expect("FISTP checked ST(0)"); }
                    return Outcome::Completed;
                }
                return self.invalid_operation();
            };
            let inexact_unmasked=inexact && self.state.control & 0x0020 == 0;
            if inexact_unmasked && !self.reports_errors() {
                return Outcome::Unsupported;
            }
            let bits=ival as u64;
            let width=if bytes==2{MemWidth::Word}else{MemWidth::Dword};
            if let Err(e)=ram.store(linear,width,bits as u32) {
                return Self::map_access_fault(e,cpu.eip);
            }
            if bytes==8 {
                if let Err(e)=ram.store(high,MemWidth::Dword,(bits>>32) as u32) {
                    return Self::map_access_fault(e,cpu.eip);
                }
            }
            self.state.status &= !0x0200;
            if rounded_up { self.state.status |= 0x0200; }
            if inexact { self.state.status |= 0x0020; }
            if pop { self.state.pop().expect("FISTP checked ST(0)"); }
            if inexact_unmasked { return self.signal_error(); }
            return Outcome::Completed;
        }
        // Check every destination byte first so memory protection faults take
        // precedence over numeric overflow/underflow/inexact exceptions.
        if let Err(stop)=Self::check_write_bytes(ram,linear,bytes,cpu.eip) {
            return stop;
        }
        let converted=if bytes==4{
            convert::to_f32_bits(value,self.state.control)
        }else{
            convert::to_f64_bits(value,self.state.control)
        };
        let result=match converted {
            Ok(r)=>r,
            Err(convert::ConversionError::OutOfRange)=>{
                if self.reports_errors() && self.state.control & 0x0008 == 0 {
                    self.state.status = (self.state.status & !0x0200) | 0x0008;
                    return self.signal_error();
                }
                return Outcome::Unsupported;
            },
            Err(convert::ConversionError::UnsupportedSpecial)=>{
                if (value.sign_exponent&0x7fff)==0 && value.significand!=0 {
                    return self.denormal_operand();
                }
                if Self::is_snan_or_unnormal(value) {
                    return self.invalid_operation();
                }
                return Outcome::Unsupported;
            },
            Err(convert::ConversionError::UnsupportedRounding)=>return Outcome::Unsupported,
        };
        if result.underflow && self.state.control & 0x0010 == 0 {
            if self.reports_errors() {
                self.state.status = (self.state.status & !0x0200) | 0x0010;
                return self.signal_error();
            }
            return Outcome::Unsupported;
        }
        let exceptions=u16::from(result.inexact)<<5 | u16::from(result.underflow)<<4
            | u16::from(result.overflow)<<3;
        let inexact_unmasked=result.inexact && self.state.control & 0x0020 == 0;
        if inexact_unmasked && !self.reports_errors() {
            return Outcome::Unsupported;
        }
        if let Err(e)=ram.store(linear,MemWidth::Dword,result.bits as u32) {
            return Self::map_access_fault(e,cpu.eip);
        }
        if bytes==8 {
            if let Err(e)=ram.store(high,MemWidth::Dword,(result.bits>>32)as u32) {
                return Self::map_access_fault(e,cpu.eip);
            }
        }
        self.state.status = (self.state.status & !0x0200) | exceptions;
        if result.rounded_up { self.state.status |= 0x0200; }
        if pop {
            self.state.pop().expect("FSTP requires checked ST(0)");
        }
        if inexact_unmasked { return self.signal_error(); }
        Outcome::Completed
    }
}
