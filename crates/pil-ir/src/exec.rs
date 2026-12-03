//! ISA-agnostic PIL interpreter.
use crate::{mask, value, Binary, Binding, CoreProgram, CoreToken, IsaSpec, RegView, Shift, Value, MAX_PROGRAM_STORES};

pub trait FlatBus {
    fn read(&mut self, addr: u32, bytes: u8) -> Result<u32, String>;
    fn write(&mut self, addr: u32, bytes: u8, value: u32) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug)]
pub struct CoreFlow {
    pub next_pc: u32,
    pub displacement: i64,
    pub displacement_bits: u8,
    pub code_limit: u32,
}

impl CoreFlow {
    pub fn validate(&self, operand_width: u8, uses_displacement: bool) -> Result<(), String> {
        if !uses_displacement {
            return Ok(());
        }
        if ![8, 16, 32].contains(&self.displacement_bits) {
            return Err("invalid displacement width".into());
        }
        if self.displacement_bits != 8 && self.displacement_bits != operand_width {
            return Err("displacement width mismatch".into());
        }
        let min = -(1i64 << (self.displacement_bits - 1));
        let max = (1i64 << (self.displacement_bits - 1)) - 1;
        if !(min..=max).contains(&self.displacement) {
            return Err("displacement out of range".into());
        }
        Ok(())
    }
}

pub struct CoreState<'a> {
    pub regs: &'a mut [u32],
    pub flags: &'a mut u32,
    pub undefined_flags: &'a mut u32,
    pub pc: &'a mut u32,
}

impl<'a> CoreState<'a> {
    #[inline]
    pub fn read_reg(&self, v: RegView) -> Value {
        value((u64::from(self.regs[v.register])) >> v.low, v.width)
    }

    #[inline]
    pub fn write_reg(&mut self, v: RegView, x: Value, reg_mask: u64) {
        let m = (mask(v.width) << v.low) & reg_mask;
        let current = u64::from(self.regs[v.register]);
        self.regs[v.register] = ((current & !m) | ((x.bits << v.low) & m)) as u32;
    }
}

pub fn execute(
    isa: &IsaSpec,
    p: &CoreProgram,
    state: &mut CoreState<'_>,
    dst: RegView,
    src: RegView,
    flow: Option<CoreFlow>,
    mut bus: Option<&mut dyn FlatBus>,
    address: u32,
) -> Result<bool, String> {
    if state.regs.len() < isa.reg_count {
        return Err("register slice too small for ISA".into());
    }
    dst.validate(isa, p.operand_width)?;
    src.validate(isa, p.source_width)?;
    if p.uses_flow && flow.is_none() {
        return Err("flow context required".into());
    }
    if p.uses_memory && bus.is_none() {
        return Err("memory bus required".into());
    }
    let flow = flow.unwrap_or(CoreFlow {
        next_pc: *state.pc,
        displacement: 0,
        displacement_bits: p.operand_width,
        code_limit: isa.pc_mask(),
    });
    flow.validate(p.operand_width, p.uses_displacement)?;

    let reg_mask = mask(isa.reg_bits);
    let pc_mask = isa.pc_mask();
    let addr_mask = isa.addr_mask();

    let mut stack_values = [value(0, 1); 64];
    let mut heap_values = Vec::new();
    let values: &mut [Value] = if p.widths.len() <= stack_values.len() {
        &mut stack_values[..p.widths.len()]
    } else {
        heap_values.resize(p.widths.len(), value(0, 1));
        &mut heap_values
    };
    let mut pending_dst: Option<Value> = None;
    let mut pending_src: Option<Value> = None;
    let mut stack_regs = [None; 8];
    let mut reg_count = 0usize;
    let mut extra_regs: Vec<(RegView, Value)> = Vec::new();
    let mut stack_stores = [None; 8];
    let mut store_count = 0usize;
    let mut extra_stores: Vec<(u32, u8, u32)> = Vec::new();
    let mut pending_flags = *state.flags;
    let mut pending_undefined = *state.undefined_flags;
    let mut pending_pc = flow.next_pc & pc_mask;
    let mut pending_resume = false;

    for t in &p.tokens {
        match *t {
            CoreToken::Const(o, x) => values[o] = x,
            CoreToken::Read(o, b, _) => {
                values[o] = match b {
                    Binding::Dst => state.read_reg(dst),
                    Binding::Src => state.read_reg(src),
                };
            }
            CoreToken::ReadReg(o, reg, low, w) => {
                values[o] = state.read_reg(RegView::new(reg, low, w));
            }
            CoreToken::ReadFlag(o, bit) => {
                values[o] = value(u64::from((*state.flags >> bit) & 1), 1);
            }
            CoreToken::ReadFlags(o, w) => {
                values[o] = value(u64::from(*state.flags), w);
            }
            CoreToken::Extend(o, a, w) | CoreToken::Truncate(o, a, w) => {
                values[o] = value(values[a].bits, w);
            }
            CoreToken::SignExtend(o, a, w) => {
                let x = values[a];
                let bits = if x.bits & (1u64 << (x.width - 1)) != 0 {
                    x.bits | !mask(x.width)
                } else {
                    x.bits
                };
                values[o] = value(bits, w);
            }
            CoreToken::Binary(o, op, a, b) => {
                let x = values[a];
                let y = values[b];
                let n = match op {
                    Binary::Add => x.bits.wrapping_add(y.bits),
                    Binary::Sub => x.bits.wrapping_sub(y.bits),
                    Binary::Div => if y.bits == 0 { 0 } else { x.bits / y.bits },
                    Binary::Rem => if y.bits == 0 { 0 } else { x.bits % y.bits },
                    Binary::Mul => x.bits.wrapping_mul(y.bits),
                    Binary::Xor => x.bits ^ y.bits,
                    Binary::And => x.bits & y.bits,
                    Binary::Or => x.bits | y.bits,
                };
                values[o] = value(n, x.width);
            }
            CoreToken::Shift(o, kind, a, b) => {
                let x = values[a];
                let c = values[b].bits;
                let n = match kind {
                    Shift::Left => {
                        if c >= u64::from(x.width) {
                            0
                        } else {
                            x.bits << c
                        }
                    }
                    Shift::Right => {
                        if c >= u64::from(x.width) {
                            0
                        } else {
                            x.bits >> c
                        }
                    }
                    Shift::Arithmetic => {
                        let signed = ((x.bits << (64 - x.width)) as i64) >> (64 - x.width);
                        (signed >> c.min(u64::from(x.width - 1))) as u64
                    }
                };
                values[o] = value(n, x.width);
            }
            CoreToken::Less(o, a, b) => {
                values[o] = value(u64::from(values[a].bits < values[b].bits), 1);
            }
            CoreToken::Not(o, a) => {
                values[o] = value(!values[a].bits, values[a].width);
            }
            CoreToken::Bit(o, a, i) => {
                values[o] = value((values[a].bits >> i) & 1, 1);
            }
            CoreToken::Zero(o, a) => {
                values[o] = value(u64::from(values[a].bits == 0), 1);
            }
            CoreToken::Parity(o, a) => {
                values[o] = value(u64::from((values[a].bits as u8).count_ones() % 2 == 0), 1);
            }
            CoreToken::Select(o, c, a, b) => {
                values[o] = if values[c].bits != 0 {
                    values[a]
                } else {
                    values[b]
                };
            }
            CoreToken::ReadPc(o, next, w) => {
                let pc_val = if next { flow.next_pc } else { *state.pc } & pc_mask;
                values[o] = value(u64::from(pc_val), w);
            }
            CoreToken::ReadDisp(o, w) => {
                values[o] = value(flow.displacement as u64, w);
            }
            CoreToken::ReadAddress(o, w) => {
                values[o] = value(u64::from(address & addr_mask), w);
            }
            CoreToken::Load(o, a, w) => {
                let at = (values[a].bits as u32) & addr_mask;
                let b = bus.as_deref_mut().ok_or("memory bus required")?;
                let v = b.read(at, w / 8)?;
                values[o] = value(u64::from(v), w);
            }
            CoreToken::StoreIf(_, _, c, _) if values[c].bits == 0 => {}
            CoreToken::Store(a, v, w) | CoreToken::StoreIf(a, v, _, w) => {
                if store_count >= MAX_PROGRAM_STORES {
                    return Err("too many staged stores".into());
                }
                let at = (values[a].bits as u32) & addr_mask;
                let entry = (at, w / 8, values[v].bits as u32);
                if store_count < stack_stores.len() {
                    stack_stores[store_count] = Some(entry);
                } else {
                    extra_stores.push(entry);
                }
                store_count += 1;
            }
            CoreToken::BranchIf(a, c) => {
                if values[c].bits != 0 {
                    let target = (values[a].bits as u32) & pc_mask;
                    if target > flow.code_limit {
                        return Err(format!("branch target {target:#x} exceeds code limit"));
                    }
                    pending_pc = target;
                }
            }
            CoreToken::ResumeIf(c) => {
                if values[c].bits != 0 {
                    pending_pc = *state.pc & pc_mask;
                    pending_resume = true;
                }
            }
            CoreToken::Write(a) => pending_dst = Some(values[a]),
            CoreToken::WriteIf(a, c) => {
                if values[c].bits != 0 {
                    pending_dst = Some(values[a]);
                }
            }
            CoreToken::WriteSource(a) => pending_src = Some(values[a]),
            CoreToken::WriteSourceIf(a, c) => {
                if values[c].bits != 0 {
                    pending_src = Some(values[a]);
                }
            }
            CoreToken::WriteReg(reg, low, a, w) => {
                let entry = (RegView::new(reg, low, w), values[a]);
                if reg_count < stack_regs.len() {
                    stack_regs[reg_count] = Some(entry);
                } else {
                    extra_regs.push(entry);
                }
                reg_count += 1;
            }
            CoreToken::Flag(bit, a) => {
                let m = 1u32 << bit;
                pending_undefined &= !m;
                pending_flags = (pending_flags & !m) | ((values[a].bits as u32) << bit);
            }
            CoreToken::FlagIf(bit, a, d, c) => {
                if values[c].bits != 0 {
                    let m = 1u32 << bit;
                    pending_flags &= !m;
                    if values[d].bits != 0 {
                        pending_flags |= (values[a].bits as u32) << bit;
                        pending_undefined &= !m;
                    } else {
                        pending_undefined |= m;
                    }
                }
            }
            CoreToken::PreserveFlags(_) => {}
            CoreToken::UndefFlag(bit) => {
                let m = 1u32 << bit;
                pending_flags &= !m;
                pending_undefined |= m;
            }
            CoreToken::Retire => {
                if let (Some(a), Some(b)) = (pending_dst, pending_src) {
                    let overlap = (mask(dst.width) << dst.low) & (mask(src.width) << src.low);
                    if dst.register == src.register
                        && ((a.bits << dst.low) ^ (b.bits << src.low)) & overlap != 0
                    {
                        return Err("invalid conflicting destination/source bindings".into());
                    }
                }
                for (at, bytes, val) in stack_stores.into_iter().flatten().chain(extra_stores) {
                    let b = bus.as_deref_mut().ok_or("memory bus required")?;
                    b.write(at, bytes, val)?;
                }
                if let Some(x) = pending_dst {
                    state.write_reg(dst, x, reg_mask);
                }
                if let Some(x) = pending_src {
                    state.write_reg(src, x, reg_mask);
                }
                for (view, x) in stack_regs.into_iter().flatten().chain(extra_regs) {
                    state.write_reg(view, x, reg_mask);
                }
                *state.flags = pending_flags;
                *state.undefined_flags = pending_undefined;
                *state.pc = pending_pc;
                return Ok(pending_resume);
            }
        }
    }
    Err("missing retire".into())
}
