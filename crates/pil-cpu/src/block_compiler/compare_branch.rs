use crate::{
    guest::{Decoded, Operation},
    Binary, Cpu, LazyFlags, PackedOp, Token, View,
};
use std::rc::Rc;

enum Operand {
    Register(View),
    Immediate(u64),
}

#[derive(Clone, Copy)]
enum AluKind {
    Sub { write_cf: bool },
    Add { write_cf: bool },
    And,
    Or,
    Xor,
}

/// Two validated PIL operations with no observable boundary between them.
pub struct CompareBranch {
    left: View,
    right: Operand,
    kind: AluKind,
    write_result: bool,
    condition: u8,
    taken: u32,
    fallthrough: u32,
}

impl CompareBranch {
    pub fn suffix(steps: &[Rc<Decoded>]) -> Option<Self> {
        let [.., arithmetic, branch] = steps else {
            return None;
        };
        let Operation::Pil {
            program,
            dst,
            src,
            address: None,
            ..
        } = &arithmetic.operation
        else {
            return None;
        };
        let (read, kind, r, w, tail) = match program.packed.as_slice() {
            [read, PackedOp::SubLazy { a, b, r, w, write_cf }, tail @ ..] => {
                let valid = match read {
                    PackedOp::ReadDstSrc { a: x, b: y, w: width } => (x, y, width) == (a, b, w),
                    PackedOp::ReadDstConst { a: x, b: y, w: width, .. } => (x, y, width) == (a, b, w),
                    _ => false,
                };
                if !valid {
                    return None;
                }
                (read, AluKind::Sub { write_cf: *write_cf }, *r, *w, tail)
            }
            [read, PackedOp::AddLazy { a, b, r, w, write_cf }, tail @ ..] => {
                let valid = match read {
                    PackedOp::ReadDstSrc { a: x, b: y, w: width } => (x, y, width) == (a, b, w),
                    PackedOp::ReadDstConst { a: x, b: y, w: width, .. } => (x, y, width) == (a, b, w),
                    _ => false,
                };
                if !valid {
                    return None;
                }
                (read, AluKind::Add { write_cf: *write_cf }, *r, *w, tail)
            }
            [
                read,
                PackedOp::Token(Token::Binary(r, op @ (Binary::And | Binary::Or | Binary::Xor), a, b)),
                PackedOp::LogicLazy { r: r2, w },
                tail @ ..,
            ] if r == r2 => {
                let valid = match read {
                    PackedOp::ReadDstSrc { a: x, b: y, w: width } => (x, y, width) == (a, b, w),
                    PackedOp::ReadDstConst { a: x, b: y, w: width, .. } => (x, y, width) == (a, b, w),
                    _ => false,
                };
                if !valid {
                    return None;
                }
                let kind = match op {
                    Binary::And => AluKind::And,
                    Binary::Or => AluKind::Or,
                    Binary::Xor => AluKind::Xor,
                    _ => unreachable!(),
                };
                (read, kind, *r, *w, tail)
            }
            _ => return None,
        };
        let write_result = match tail {
            [PackedOp::Token(Token::Retire)] => false,
            [PackedOp::Token(Token::Write(slot)), PackedOp::Token(Token::Retire)] if *slot == r => {
                true
            }
            _ => return None,
        };
        let right = match read {
            PackedOp::ReadDstSrc { .. } if src.width == w => Operand::Register(*src),
            PackedOp::ReadDstConst { c, .. } if c.width == w => Operand::Immediate(c.bits),
            _ => return None,
        };
        if dst.width != w {
            return None;
        }
        let Operation::Pil {
            program,
            flow,
            address: None,
            ..
        } = &branch.operation
        else {
            return None;
        };
        let [PackedOp::Jcc16 { cond, w }, PackedOp::Token(Token::Retire)] =
            program.packed.as_slice()
        else {
            return None;
        };
        let taken = flow.next_eip.wrapping_add_signed(flow.displacement) & crate::mask(*w) as u32;
        // Leave a potentially faulting branch to the individual instruction path.
        if taken > flow.code_limit {
            return None;
        }
        Some(Self {
            left: *dst,
            right,
            kind,
            write_result,
            condition: *cond,
            taken,
            fallthrough: flow.next_eip,
        })
    }

    /// INC and DEC leave CF as it was. A pending carry from an earlier block
    /// has to be written out before this pair replaces the lazy flags, since
    /// the pair's own flags no longer describe CF.
    pub fn keeps_carry(&self) -> bool {
        matches!(
            self.kind,
            AluKind::Sub { write_cf: false } | AluKind::Add { write_cf: false }
        )
    }

    pub fn execute(&self, cpu: &mut Cpu) -> LazyFlags {
        let a = cpu.read(self.left).bits;
        let b = match self.right {
            Operand::Register(view) => cpu.read(view).bits,
            Operand::Immediate(value) => value,
        };
        let w = self.left.width;
        let (raw, mut flags) = match self.kind {
            AluKind::Sub { write_cf } => {
                let res = crate::value(a.wrapping_sub(b), w);
                (res, LazyFlags::Sub { a, b, r: res.bits, w, write_cf })
            }
            AluKind::Add { write_cf } => {
                let res = crate::value(a.wrapping_add(b), w);
                (res, LazyFlags::Add { a, b, r: res.bits, w, write_cf })
            }
            AluKind::And => {
                let res = crate::value(a & b, w);
                (res, LazyFlags::Logic { r: res.bits, w })
            }
            AluKind::Or => {
                let res = crate::value(a | b, w);
                (res, LazyFlags::Logic { r: res.bits, w })
            }
            AluKind::Xor => {
                let res = crate::value(a ^ b, w);
                (res, LazyFlags::Logic { r: res.bits, w })
            }
        };
        if self.write_result {
            cpu.write(self.left, raw);
        }
        let taken = flags.eval_jcc(self.condition, &mut cpu.eflags, &mut cpu.undefined_flags);
        cpu.eip = if taken { self.taken } else { self.fallthrough };
        flags
    }
}
