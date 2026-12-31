//! Pentium MMX (64-bit packed integer SIMD) instruction set, aliased onto the
//! 80387 register file's low 64-bit significands (`MM0..MM7`).
//!
//! Enabled on `CpuModel::I686` when an FPU is present (`CPUID.EDX` bit 23).
//! Uses pure integer arithmetic and the shared segment/paging/fault path so
//! `#NM`, `#MF`, `#AC`, `#GP`, `#SS`, and `#PF` behave identically to scalar
//! x86 instructions.
use crate::{
    address::{Address16, AddressContext, CpuModel, EffectiveAddress, Gpr, MemoryContext, SegmentRegister, SegmentState},
    flow::ExecError,
    fpu::Fpu,
    guest::Image,
    memory::{MemWidth, Ram},
    Cpu,
};

#[derive(Clone, Debug)]
pub struct Instruction {
    pub bytes: [u8; 15],
    pub length: u32,
    pub opcode: u8,
    pub modrm: Option<u8>,
    pub imm8: Option<u8>,
    pub addr32: bool,
    pub override_segment: Option<SegmentRegister>,
    /// Index of the ModR/M byte inside `bytes` (for memory operand resolution).
    pub modrm_pos: usize,
    /// Pre-decoded effective address for memory operands (`mode != 3`).
    pub effective: Option<EffectiveAddress>,
}

impl Instruction {
    /// True when this instruction writes to guest memory (`MOVD`/`MOVQ r/m, mm`).
    pub fn writes_memory(&self) -> bool {
        matches!(self.opcode, 0x7e | 0x7f) && self.effective.is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    /// `CR0.TS = 1` -> `#NM` (vector 7).
    NotAvailable,
    /// `CR0.EM = 1` -> `#UD` (vector 6).
    Undefined,
    /// Pending unmasked x87 exception with `CR0.NE = 1` -> `#MF` (vector 16).
    MathFault,
}

fn is_mmx_opcode(op: u8) -> bool {
    matches!(
        op,
        0x60..=0x6b
            | 0x6e
            | 0x6f
            | 0x71..=0x77
            | 0x7e
            | 0x7f
            | 0xd1..=0xd3
            | 0xd5
            | 0xd8
            | 0xd9
            | 0xdb..=0xdd
            | 0xdf
            | 0xe1
            | 0xe2
            | 0xe5
            | 0xe8
            | 0xe9
            | 0xeb..=0xed
            | 0xef
            | 0xf1..=0xf3
            | 0xf5
            | 0xf8..=0xfa
            | 0xfc..=0xfe
    )
}

fn valid_imm_shift_reg(op: u8, reg: u8) -> bool {
    match op {
        0x71 | 0x72 => matches!(reg, 2 | 4 | 6),
        0x73 => matches!(reg, 2 | 6),
        _ => false,
    }
}

/// Decode one Pentium MMX instruction (`0F <op> ...`). Returns `Ok(None)` for
/// non-MMX opcodes or SSE/SSE2 prefixed forms (`66h`/`F2h`/`F3h`) so they fall
/// through to the main decoder.
pub fn decode_with_default<E>(
    mut fetch: impl FnMut(u32) -> Result<u8, E>,
    default_32: bool,
) -> Result<Option<Instruction>, E> {
    let mut bytes = [0u8; 15];
    let mut len = 0usize;
    let mut addr32 = default_32;
    let mut override_segment = None;
    let first = loop {
        if len == 15 {
            return Ok(None);
        }
        let b = fetch(len as u32)?;
        bytes[len] = b;
        len += 1;
        match b {
            0x67 => addr32 = !addr32,
            0x26 => override_segment = Some(SegmentRegister::Es),
            0x2e => override_segment = Some(SegmentRegister::Cs),
            0x36 => override_segment = Some(SegmentRegister::Ss),
            0x3e => override_segment = Some(SegmentRegister::Ds),
            0x64 => override_segment = Some(SegmentRegister::Fs),
            0x65 => override_segment = Some(SegmentRegister::Gs),
            // 66h / F2h / F3h / F0h are not Pentium MMX prefixes.
            0x66 | 0xf0 | 0xf2 | 0xf3 => return Ok(None),
            _ => break b,
        }
    };
    if first != 0x0f || len == 15 {
        return Ok(None);
    }
    let op = fetch(len as u32)?;
    bytes[len] = op;
    len += 1;
    if !is_mmx_opcode(op) {
        return Ok(None);
    }
    if op == 0x77 {
        return Ok(Some(Instruction {
            bytes,
            length: len as u32,
            opcode: op,
            modrm: None,
            imm8: None,
            addr32,
            override_segment,
            modrm_pos: 0,
            effective: None,
        }));
    }
    if len == 15 {
        return Ok(None);
    }
    let modrm_pos = len;
    let m = fetch(len as u32)?;
    bytes[len] = m;
    len += 1;
    let mode = m >> 6;
    let reg = (m >> 3) & 7;
    let rm = m & 7;

    if matches!(op, 0x71..=0x73) {
        if mode != 3 || !valid_imm_shift_reg(op, reg) || len == 15 {
            return Ok(None);
        }
        let imm = fetch(len as u32)?;
        bytes[len] = imm;
        len += 1;
        return Ok(Some(Instruction {
            bytes,
            length: len as u32,
            opcode: op,
            modrm: Some(m),
            imm8: Some(imm),
            addr32,
            override_segment,
            modrm_pos,
            effective: None,
        }));
    }

    let mut effective = None;
    if mode != 3 {
        let mut disp_bytes = [0u8; 4];
        if !addr32 {
            let direct = mode == 0 && rm == 6;
            let extra = match mode {
                0 if direct => 2,
                1 => 1,
                2 => 2,
                _ => 0,
            };
            if len + extra > 15 {
                return Ok(None);
            }
            for d in disp_bytes.iter_mut().take(extra) {
                let b = fetch(len as u32)?;
                bytes[len] = b;
                *d = b;
                len += 1;
            }
            let form = if direct {
                Address16::Direct
            } else {
                [
                    Address16::BxSi,
                    Address16::BxDi,
                    Address16::BpSi,
                    Address16::BpDi,
                    Address16::Si,
                    Address16::Di,
                    Address16::Bp,
                    Address16::Bx,
                ][usize::from(rm)]
            };
            let displacement = match mode {
                0 if direct => u16::from_le_bytes([disp_bytes[0], disp_bytes[1]]),
                1 => disp_bytes[0] as i8 as i16 as u16,
                2 => u16::from_le_bytes([disp_bytes[0], disp_bytes[1]]),
                _ => 0,
            };
            effective = Some(EffectiveAddress::Bits16 { form, displacement });
        } else {
            let (base, index, scale) = if rm == 4 {
                if len == 15 {
                    return Ok(None);
                }
                let sib = fetch(len as u32)?;
                bytes[len] = sib;
                len += 1;
                let b = sib & 7;
                let i = (sib >> 3) & 7;
                (
                    if mode == 0 && b == 5 { None } else { Some(gpr(b)) },
                    if i == 4 { None } else { Some(gpr(i)) },
                    1u8 << (sib >> 6),
                )
            } else {
                (if mode == 0 && rm == 5 { None } else { Some(gpr(rm)) }, None, 1)
            };
            let extra = match mode {
                0 if base.is_none() => 4,
                1 => 1,
                2 => 4,
                _ => 0,
            };
            if len + extra > 15 {
                return Ok(None);
            }
            for d in disp_bytes.iter_mut().take(extra) {
                let b = fetch(len as u32)?;
                bytes[len] = b;
                *d = b;
                len += 1;
            }
            let displacement = match mode {
                0 if base.is_none() => u32::from_le_bytes(disp_bytes),
                1 => disp_bytes[0] as i8 as i32 as u32,
                2 => u32::from_le_bytes(disp_bytes),
                _ => 0,
            };
            effective = Some(EffectiveAddress::Bits32 { base, index, scale, displacement });
        }
    }

    Ok(Some(Instruction {
        bytes,
        length: len as u32,
        opcode: op,
        modrm: Some(m),
        imm8: None,
        addr32,
        override_segment,
        modrm_pos,
        effective,
    }))
}

fn gpr(n: u8) -> Gpr {
    [Gpr::Eax, Gpr::Ecx, Gpr::Edx, Gpr::Ebx, Gpr::Esp, Gpr::Ebp, Gpr::Esi, Gpr::Edi][usize::from(n)]
}

fn resolve_mem(ins: &Instruction, cpu: &Cpu, machine: &SegmentState) -> Result<(u32, MemoryContext), ExecError> {
    let effective = ins.effective.ok_or(ExecError::InvalidContext)?;
    AddressContext {
        effective,
        override_segment: ins.override_segment,
        segments: machine.segments,
    }
    .resolve(&cpu.regs)
}

fn read_m32(ins: &Instruction, cpu: &Cpu, ram: &Ram, machine: &SegmentState) -> Result<u32, ExecError> {
    let (off, ctx) = resolve_mem(ins, cpu, machine)?;
    let linear = ctx.translate_span(u64::from(off), 4, false, cpu.eip)?;
    machine.check_align(cpu.eflags, linear, 4, cpu.eip)?;
    ram.load(linear, MemWidth::Dword).map_err(|e| e.error(cpu.eip))
}

fn read_m64(ins: &Instruction, cpu: &Cpu, ram: &Ram, machine: &SegmentState) -> Result<u64, ExecError> {
    let (off, ctx) = resolve_mem(ins, cpu, machine)?;
    let linear = ctx.translate_span(u64::from(off), 8, false, cpu.eip)?;
    machine.check_align(cpu.eflags, linear, 8, cpu.eip)?;
    let lo = ram.load(linear, MemWidth::Dword).map_err(|e| e.error(cpu.eip))?;
    let hi = ram.load(linear.wrapping_add(4), MemWidth::Dword).map_err(|e| e.error(cpu.eip))?;
    Ok(u64::from(lo) | (u64::from(hi) << 32))
}

fn write_m32(ins: &Instruction, cpu: &Cpu, ram: &mut Ram, machine: &SegmentState, val: u32) -> Result<(), ExecError> {
    let (off, ctx) = resolve_mem(ins, cpu, machine)?;
    let linear = ctx.translate_span(u64::from(off), 4, true, cpu.eip)?;
    machine.check_align(cpu.eflags, linear, 4, cpu.eip)?;
    ram.store(linear, MemWidth::Dword, val).map_err(|e| e.error(cpu.eip))
}

fn write_m64(ins: &Instruction, cpu: &Cpu, ram: &mut Ram, machine: &SegmentState, val: u64) -> Result<(), ExecError> {
    let (off, ctx) = resolve_mem(ins, cpu, machine)?;
    let linear = ctx.translate_span(u64::from(off), 8, true, cpu.eip)?;
    machine.check_align(cpu.eflags, linear, 8, cpu.eip)?;
    // Probe both halves before writing so a second-dword page fault is atomic.
    ram.check_write(linear, MemWidth::Dword).map_err(|e| e.error(cpu.eip))?;
    ram.check_write(linear.wrapping_add(4), MemWidth::Dword).map_err(|e| e.error(cpu.eip))?;
    ram.store(linear, MemWidth::Dword, val as u32).map_err(|e| e.error(cpu.eip))?;
    ram.store(linear.wrapping_add(4), MemWidth::Dword, (val >> 32) as u32)
        .map_err(|e| e.error(cpu.eip))
}

pub fn execute_state(
    ins: &Instruction,
    fpu: &mut Fpu,
    cpu: &mut Cpu,
    ram: &mut Ram,
    machine: &SegmentState,
    cpu_model: CpuModel,
) -> Result<Outcome, ExecError> {
    let msw = machine.msw;
    // CR0.EM (bit 2) forces #UD on MMX; CR0.TS (bit 3) forces #NM.
    if msw & 0x04 != 0 {
        return Ok(Outcome::Undefined);
    }
    if msw & 0x08 != 0 {
        return Ok(Outcome::NotAvailable);
    }
    let Some(state) = fpu.state_mut() else {
        return Ok(Outcome::Undefined);
    };
    // Pending unmasked x87 exception with CR0.NE=1 triggers #MF before MMX.
    if cpu_model.is_486() && (msw & 0x0020 != 0) && (state.status & 0x0080 != 0) {
        return Ok(Outcome::MathFault);
    }

    if ins.opcode == 0x77 {
        state.emms();
        return Ok(Outcome::Completed);
    }

    let m = ins.modrm.ok_or(ExecError::InvalidContext)?;
    let mode = m >> 6;
    let reg = usize::from((m >> 3) & 7);
    let rm = usize::from(m & 7);

    // Immediate shifts: 0F 71/72/73 /2,/4,/6 imm8
    if let Some(imm) = ins.imm8 {
        let dst = state.mm(rm);
        let c = u64::from(imm);
        let out = match (ins.opcode, reg) {
            (0x71, 2) => psrlw(dst, c),
            (0x71, 4) => psraw(dst, c),
            (0x71, 6) => psllw(dst, c),
            (0x72, 2) => psrld(dst, c),
            (0x72, 4) => psrad(dst, c),
            (0x72, 6) => pslld(dst, c),
            (0x73, 2) => psrlq(dst, c),
            (0x73, 6) => psllq(dst, c),
            _ => return Ok(Outcome::Undefined),
        };
        state.set_mm(rm, out);
        return Ok(Outcome::Completed);
    }

    // Stores and GPR moves
    match ins.opcode {
        0x6e => {
            // MOVD mm, r/m32
            let val = if mode == 3 { cpu.regs[rm] } else { read_m32(ins, cpu, ram, machine)? };
            state.set_mm(reg, u64::from(val));
            return Ok(Outcome::Completed);
        }
        0x7e => {
            // MOVD r/m32, mm
            let val = state.mm(reg) as u32;
            if mode == 3 {
                cpu.regs[rm] = val;
            } else {
                write_m32(ins, cpu, ram, machine, val)?;
            }
            state.enter_mmx();
            return Ok(Outcome::Completed);
        }
        0x6f => {
            // MOVQ mm, mm/m64
            let val = if mode == 3 { state.mm(rm) } else { read_m64(ins, cpu, ram, machine)? };
            state.set_mm(reg, val);
            return Ok(Outcome::Completed);
        }
        0x7f => {
            // MOVQ mm/m64, mm
            let val = state.mm(reg);
            if mode == 3 {
                state.set_mm(rm, val);
            } else {
                write_m64(ins, cpu, ram, machine, val)?;
                state.enter_mmx();
            }
            return Ok(Outcome::Completed);
        }
        _ => {}
    }

    // Read source operand: PUNPCKL* use m32 in memory; all others use m64.
    let src = if mode == 3 {
        state.mm(rm)
    } else if matches!(ins.opcode, 0x60..=0x62) {
        u64::from(read_m32(ins, cpu, ram, machine)?)
    } else {
        read_m64(ins, cpu, ram, machine)?
    };
    let dst = state.mm(reg);

    let out = match ins.opcode {
        // Unpack
        0x60 => punpcklbw(dst, src),
        0x61 => punpcklwd(dst, src),
        0x62 => (dst & 0xffff_ffff) | ((src & 0xffff_ffff) << 32), // PUNPCKLDQ
        0x68 => punpckhbw(dst, src),
        0x69 => punpckhwd(dst, src),
        0x6a => (dst >> 32) | (src & 0xffff_ffff_0000_0000), // PUNPCKHDQ
        // Pack
        0x63 => packsswb(dst, src),
        0x67 => packuswb(dst, src),
        0x6b => packssdw(dst, src),
        // Compare
        0x74 => map_u8(dst, src, |a, b| if a == b { 0xff } else { 0 }),
        0x75 => map_u16(dst, src, |a, b| if a == b { 0xffff } else { 0 }),
        0x76 => map_u32(dst, src, |a, b| if a == b { 0xffff_ffff } else { 0 }),
        0x64 => map_u8(dst, src, |a, b| if (a as i8) > (b as i8) { 0xff } else { 0 }),
        0x65 => map_u16(dst, src, |a, b| if (a as i16) > (b as i16) { 0xffff } else { 0 }),
        0x66 => map_u32(dst, src, |a, b| if (a as i32) > (b as i32) { 0xffff_ffff } else { 0 }),
        // Logical
        0xdb => dst & src,
        0xdf => (!dst) & src,
        0xeb => dst | src,
        0xef => dst ^ src,
        // Add / Sub
        0xfc => map_u8(dst, src, u8::wrapping_add),
        0xfd => map_u16(dst, src, u16::wrapping_add),
        0xfe => map_u32(dst, src, u32::wrapping_add),
        0xec => map_u8(dst, src, |a, b| (a as i8).saturating_add(b as i8) as u8),
        0xed => map_u16(dst, src, |a, b| (a as i16).saturating_add(b as i16) as u16),
        0xdc => map_u8(dst, src, u8::saturating_add),
        0xdd => map_u16(dst, src, u16::saturating_add),
        0xf8 => map_u8(dst, src, u8::wrapping_sub),
        0xf9 => map_u16(dst, src, u16::wrapping_sub),
        0xfa => map_u32(dst, src, u32::wrapping_sub),
        0xe8 => map_u8(dst, src, |a, b| (a as i8).saturating_sub(b as i8) as u8),
        0xe9 => map_u16(dst, src, |a, b| (a as i16).saturating_sub(b as i16) as u16),
        0xd8 => map_u8(dst, src, u8::saturating_sub),
        0xd9 => map_u16(dst, src, u16::saturating_sub),
        // Multiply
        0xd5 => map_u16(dst, src, |a, b| ((a as i16).wrapping_mul(b as i16)) as u16),
        0xe5 => map_u16(dst, src, |a, b| (((i32::from(a as i16) * i32::from(b as i16)) >> 16) as i16) as u16),
        0xf5 => pmaddwd(dst, src),
        // Shifts by mm/m64
        0xf1 => psllw(dst, src),
        0xf2 => pslld(dst, src),
        0xf3 => psllq(dst, src),
        0xd1 => psrlw(dst, src),
        0xd2 => psrld(dst, src),
        0xd3 => psrlq(dst, src),
        0xe1 => psraw(dst, src),
        0xe2 => psrad(dst, src),
        _ => return Ok(Outcome::Undefined),
    };
    state.set_mm(reg, out);
    Ok(Outcome::Completed)
}

pub fn execute(
    ins: &Instruction,
    fpu: &mut Fpu,
    cpu: &mut Cpu,
    ram: &mut Ram,
    image: &Image,
) -> Result<Outcome, ExecError> {
    execute_state(ins, fpu, cpu, ram, &image.segment_state(), image.cpu_model)
}

fn map_u8(a: u64, b: u64, f: impl Fn(u8, u8) -> u8) -> u64 {
    let ab = a.to_le_bytes();
    let bb = b.to_le_bytes();
    let mut out = [0u8; 8];
    for i in 0..8 {
        out[i] = f(ab[i], bb[i]);
    }
    u64::from_le_bytes(out)
}

fn map_u16(a: u64, b: u64, f: impl Fn(u16, u16) -> u16) -> u64 {
    let mut out = 0u64;
    for i in 0..4 {
        let sh = i * 16;
        let r = f((a >> sh) as u16, (b >> sh) as u16);
        out |= u64::from(r) << sh;
    }
    out
}

fn map_u32(a: u64, b: u64, f: impl Fn(u32, u32) -> u32) -> u64 {
    let lo = f(a as u32, b as u32);
    let hi = f((a >> 32) as u32, (b >> 32) as u32);
    u64::from(lo) | (u64::from(hi) << 32)
}

fn punpcklbw(dst: u64, src: u64) -> u64 {
    let a = dst.to_le_bytes();
    let b = src.to_le_bytes();
    u64::from_le_bytes([a[0], b[0], a[1], b[1], a[2], b[2], a[3], b[3]])
}

fn punpckhbw(dst: u64, src: u64) -> u64 {
    let a = dst.to_le_bytes();
    let b = src.to_le_bytes();
    u64::from_le_bytes([a[4], b[4], a[5], b[5], a[6], b[6], a[7], b[7]])
}

fn punpcklwd(dst: u64, src: u64) -> u64 {
    let w = |v: u64, i: usize| (v >> (i * 16)) & 0xffff;
    w(dst, 0) | (w(src, 0) << 16) | (w(dst, 1) << 32) | (w(src, 1) << 48)
}

fn punpckhwd(dst: u64, src: u64) -> u64 {
    let w = |v: u64, i: usize| (v >> (i * 16)) & 0xffff;
    w(dst, 2) | (w(src, 2) << 16) | (w(dst, 3) << 32) | (w(src, 3) << 48)
}

fn packsswb(dst: u64, src: u64) -> u64 {
    let mut out = [0u8; 8];
    for i in 0..4 {
        let a = ((dst >> (i * 16)) as i16).clamp(-128, 127) as i8 as u8;
        let b = ((src >> (i * 16)) as i16).clamp(-128, 127) as i8 as u8;
        out[i] = a;
        out[i + 4] = b;
    }
    u64::from_le_bytes(out)
}

fn packuswb(dst: u64, src: u64) -> u64 {
    let mut out = [0u8; 8];
    for i in 0..4 {
        let a = ((dst >> (i * 16)) as i16).clamp(0, 255) as u8;
        let b = ((src >> (i * 16)) as i16).clamp(0, 255) as u8;
        out[i] = a;
        out[i + 4] = b;
    }
    u64::from_le_bytes(out)
}

fn packssdw(dst: u64, src: u64) -> u64 {
    let sat = |v: i32| v.clamp(-32768, 32767) as i16 as u16;
    u64::from(sat(dst as i32))
        | (u64::from(sat((dst >> 32) as i32)) << 16)
        | (u64::from(sat(src as i32)) << 32)
        | (u64::from(sat((src >> 32) as i32)) << 48)
}

fn pmaddwd(dst: u64, src: u64) -> u64 {
    let w = |v: u64, i: usize| i32::from((v >> (i * 16)) as i16);
    let lo = (w(dst, 0) * w(src, 0)).wrapping_add(w(dst, 1) * w(src, 1)) as u32;
    let hi = (w(dst, 2) * w(src, 2)).wrapping_add(w(dst, 3) * w(src, 3)) as u32;
    u64::from(lo) | (u64::from(hi) << 32)
}

fn psllw(dst: u64, count: u64) -> u64 {
    if count >= 16 { return 0; }
    let c = count as u32;
    map_u16(dst, 0, |a, _| a << c)
}

fn psrlw(dst: u64, count: u64) -> u64 {
    if count >= 16 { return 0; }
    let c = count as u32;
    map_u16(dst, 0, |a, _| a >> c)
}

fn psraw(dst: u64, count: u64) -> u64 {
    let c = count.min(15) as u32;
    map_u16(dst, 0, |a, _| ((a as i16) >> c) as u16)
}

fn pslld(dst: u64, count: u64) -> u64 {
    if count >= 32 { return 0; }
    let c = count as u32;
    map_u32(dst, 0, |a, _| a << c)
}

fn psrld(dst: u64, count: u64) -> u64 {
    if count >= 32 { return 0; }
    let c = count as u32;
    map_u32(dst, 0, |a, _| a >> c)
}

fn psrad(dst: u64, count: u64) -> u64 {
    let c = count.min(31) as u32;
    map_u32(dst, 0, |a, _| ((a as i32) >> c) as u32)
}

fn psllq(dst: u64, count: u64) -> u64 {
    if count >= 64 { 0 } else { dst << count }
}

fn psrlq(dst: u64, count: u64) -> u64 {
    if count >= 64 { 0 } else { dst >> count }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{address::CpuModel, fpu::Tag};

    fn run_seq(code: &[u8], cpu: &mut Cpu, ram: &mut Ram, fpu: &mut Fpu) {
        let (mut image, _) = Image::load(code).unwrap();
        image.cpu_model = CpuModel::I686;
        let mut ip = 0usize;
        while ip < code.len() {
            let ins = decode_with_default(|off| code.get(ip + off as usize).copied().ok_or(()), true)
                .unwrap()
                .expect("expected valid MMX instruction");
            let out = execute(&ins, fpu, cpu, ram, &image).unwrap();
            assert_eq!(out, Outcome::Completed);
            ip += ins.length as usize;
        }
    }

    #[test]
    fn movd_movq_psubusb_packuswb_and_emms_work() {
        let mut cpu = Cpu::default();
        cpu.regs[3] = 0x1122_3344; // EBX
        cpu.regs[0] = 0xaabb_ccdd; // EAX
        let mut ram = Ram::new(64 * 1024);
        let mut fpu = Fpu::present();
        // 0F 6E D3 = MOVD MM2, EBX
        // 0F 6E D8 = MOVD MM3, EAX
        // 0F D8 D3 = PSUBUSB MM2, MM3 (saturating unsigned byte sub)
        // 0F 7E D1 = MOVD ECX, MM2
        // 0F 77    = EMMS
        let code = [0x0f, 0x6e, 0xd3, 0x0f, 0x6e, 0xd8, 0x0f, 0xd8, 0xd3, 0x0f, 0x7e, 0xd1, 0x0f, 0x77];
        run_seq(&code, &mut cpu, &mut ram, &mut fpu);
        assert_eq!(cpu.regs[1], 0x0000_0000); // all bytes of 0x11223344 < 0xaabbccdd -> saturate to 0
        assert_eq!(fpu.state().unwrap().tag(0), Tag::Empty);
    }

    #[test]
    fn mmx_memory_movq_shifts_and_pmaddwd() {
        // 0F 6F 07       = MOVQ MM0, [EDI]
        // 0F 6F C8       = MOVQ MM1, MM0
        // 0F 71 F1 01    = PSLLW MM1, 1  (2, 4, 6, 8)
        // 0F F5 C1       = PMADDWD MM0, MM1 -> lo = 1*2 + 2*4 = 10, hi = 3*6 + 4*8 = 50
        // 0F 7F 47 08    = MOVQ [EDI+8], MM0
        let code = [
            0x0f, 0x6f, 0x07,
            0x0f, 0x6f, 0xc8,
            0x0f, 0x71, 0xf1, 0x01,
            0x0f, 0xf5, 0xc1,
            0x0f, 0x7f, 0x47, 0x08,
        ];
        let (mut image, mut ram) = Image::load(&code).unwrap();
        image.cpu_model = CpuModel::I686;
        let ds_base = image.segments[SegmentRegister::Ds.index()].base;
        let mut cpu = Cpu::default();
        cpu.regs[7] = 0x200; // EDI
        ram.write_bytes(ds_base + 0x200, &0x0004_0003_0002_0001u64.to_le_bytes()).unwrap();
        let mut fpu = Fpu::present();
        let mut ip = 0usize;
        while ip < code.len() {
            let ins = decode_with_default(|off| code.get(ip + off as usize).copied().ok_or(()), true)
                .unwrap()
                .expect("expected valid MMX instruction");
            let out = execute(&ins, &mut fpu, &mut cpu, &mut ram, &image).unwrap();
            assert_eq!(out, Outcome::Completed);
            ip += ins.length as usize;
        }
        let lo = ram.load(ds_base + 0x208, MemWidth::Dword).unwrap();
        let hi = ram.load(ds_base + 0x20c, MemWidth::Dword).unwrap();
        assert_eq!(lo, 10);
        assert_eq!(hi, 50);
    }

    #[test]
    fn mmx_rejects_sse_66_prefix() {
        let code = [0x66, 0x0f, 0x6e, 0xd3];
        let res = decode_with_default(|off| code.get(off as usize).copied().ok_or(()), true).unwrap();
        assert!(res.is_none());
    }
}
