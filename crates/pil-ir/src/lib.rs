//! ISA-agnostic PIL core: data-driven architecture specification (`IsaSpec`),
//! bitvector SSA parser and verifier, shared interpreter (`exec`), and
//! standalone Rust code generator (`codegen`).
use std::collections::HashMap;

pub mod codegen;
pub mod exec;

pub type R<T> = Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Value {
    pub bits: u64,
    pub width: u8,
}

#[inline]
pub fn mask(w: u8) -> u64 {
    if w >= 64 {
        u64::MAX
    } else if w == 0 {
        0
    } else {
        (1u64 << w) - 1
    }
}

#[inline]
pub fn value(bits: u64, width: u8) -> Value {
    Value {
        bits: bits & mask(width),
        width,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    Dst,
    Src,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shift {
    Left,
    Right,
    Arithmetic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Xor,
    And,
    Or,
}

/// Architectural flag bit declaration for an ISA.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlagSpec {
    pub name: &'static str,
    pub bit: u8,
    pub required: bool,
}

/// Data-driven processor architecture description consumed by PIL's parser,
/// interpreter, and code generator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IsaSpec {
    pub name: &'static str,
    pub reg_count: usize,
    pub reg_bits: u8,
    pub pc_bits: u8,
    pub addr_bits: u8,
    pub allowed_operand_widths: &'static [u8],
    pub flags: &'static [FlagSpec],
}

impl IsaSpec {
    /// Bitmask of flags that every `.pil` instruction description for this ISA
    /// must classify (`flag`, `flag_if`, `preserve_flag`, `preserve_flags`, or `undef_flag`).
    pub const fn required_flags_mask(&self) -> u32 {
        let mut m = 0u32;
        let mut i = 0;
        while i < self.flags.len() {
            if self.flags[i].required {
                m |= 1u32 << self.flags[i].bit;
            }
            i += 1;
        }
        m
    }

    pub fn find_flag(&self, name: &str) -> Option<FlagSpec> {
        self.flags.iter().copied().find(|f| f.name == name)
    }

    pub fn flag_bit(&self, name: &str) -> R<u8> {
        self.find_flag(name)
            .map(|f| f.bit)
            .ok_or_else(|| format!("unknown flag for {}: {name}", self.name))
    }

    pub const fn pc_mask(&self) -> u32 {
        if self.pc_bits >= 32 {
            u32::MAX
        } else if self.pc_bits == 0 {
            0
        } else {
            (1u32 << self.pc_bits) - 1
        }
    }

    pub const fn addr_mask(&self) -> u32 {
        if self.addr_bits >= 32 {
            u32::MAX
        } else if self.addr_bits == 0 {
            0
        } else {
            (1u32 << self.addr_bits) - 1
        }
    }
}

/// A register slice binding `(register_index, bit_offset, width)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegView {
    pub register: usize,
    pub low: u8,
    pub width: u8,
}

impl RegView {
    pub const fn new(register: usize, low: u8, width: u8) -> Self {
        Self {
            register,
            low,
            width,
        }
    }

    pub fn validate(self, isa: &IsaSpec, expected_width: u8) -> R<()> {
        if self.register >= isa.reg_count
            || self.width != expected_width
            || (self.low as u16) + (self.width as u16) > isa.reg_bits as u16
        {
            return Err("invalid register binding".into());
        }
        Ok(())
    }
}

pub const MAX_PROGRAM_STORES: usize = 33;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoreToken {
    Const(usize, Value),
    Read(usize, Binding, u8),
    ReadReg(usize, usize, u8, u8),
    ReadFlag(usize, u8),
    ReadFlags(usize, u8),
    Extend(usize, usize, u8),
    SignExtend(usize, usize, u8),
    Truncate(usize, usize, u8),
    Binary(usize, Binary, usize, usize),
    Shift(usize, Shift, usize, usize),
    Less(usize, usize, usize),
    Not(usize, usize),
    Bit(usize, usize, u8),
    Zero(usize, usize),
    Parity(usize, usize),
    Select(usize, usize, usize, usize),
    ReadPc(usize, bool, u8),
    ReadDisp(usize, u8),
    ReadAddress(usize, u8),
    Load(usize, usize, u8),
    Store(usize, usize, u8),
    StoreIf(usize, usize, usize, u8),
    BranchIf(usize, usize),
    ResumeIf(usize),
    Write(usize),
    WriteIf(usize, usize),
    WriteSource(usize),
    WriteSourceIf(usize, usize),
    WriteReg(usize, u8, usize, u8),
    Flag(u8, usize),
    FlagIf(u8, usize, usize, usize),
    PreserveFlags(u32),
    UndefFlag(u8),
    Retire,
}

#[derive(Clone, Debug)]
pub struct CoreProgram {
    pub tokens: Vec<CoreToken>,
    pub widths: Vec<u8>,
    pub operand_width: u8,
    pub source_width: u8,
    pub required_flags_mask: u32,
    pub addr_bits: u8,
    pub pc_bits: u8,
    pub uses_flow: bool,
    pub uses_displacement: bool,
    pub uses_memory: bool,
    pub partial: bool,
}

pub fn number(s: &str) -> R<u64> {
    if let Some(hex) = s.strip_prefix("0x") {
        u64::from_str_radix(hex, 16).map_err(|_| format!("bad number: {s}"))
    } else {
        s.parse().map_err(|_| format!("bad number: {s}"))
    }
}

pub fn width(s: &str) -> R<u8> {
    let w = number(s)?;
    if (1..=64).contains(&w) {
        Ok(w as u8)
    } else {
        Err("width must be 1..64".into())
    }
}

pub fn slot(names: &HashMap<String, usize>, s: &str) -> R<usize> {
    names
        .get(s)
        .copied()
        .ok_or_else(|| format!("undefined value: {s}"))
}

pub fn define(
    names: &mut HashMap<String, usize>,
    widths: &mut Vec<u8>,
    s: &str,
    w: u8,
) -> R<usize> {
    if names.contains_key(s) {
        return Err(format!("duplicate value: {s}"));
    }
    let id = widths.len();
    widths.push(w);
    names.insert(s.to_owned(), id);
    Ok(id)
}

pub fn instantiate(text: impl AsRef<str>, w: u8) -> String {
    text.as_ref()
        .replace("$BYTES", &(w / 8).to_string())
        .replace("$DOUBLE", &(2 * w as u16).to_string())
        .replace("$EXT", &(w + 1).to_string())
        .replace("$SIGN", &(w - 1).to_string())
        .replace("$W", &w.to_string())
}

pub fn compile(isa: &IsaSpec, source: &str, operand_width: u8) -> R<CoreProgram> {
    if !isa.allowed_operand_widths.contains(&operand_width) {
        return Err(format!(
            "operand width {operand_width} not valid for {}",
            isa.name
        ));
    }
    let required_mask = isa.required_flags_mask();
    let mut names = HashMap::new();
    let mut widths = Vec::new();
    let mut tokens = Vec::new();
    let mut retired = false;
    let mut wrote = false;
    let mut wrote_src = false;
    let mut branched = false;
    let mut stored = false;
    let mut store_count = 0usize;
    let mut flags_seen = 0u32;
    let mut source_width = None;

    for (line_no, raw) in source.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let fields: Vec<_> = line.split_whitespace().collect();
        let parsed: R<CoreToken> = (|| {
            if retired {
                return Err("tokens after retire".into());
            }
            let t = match fields.as_slice() {
                ["require_width", required] => {
                    let available = if *required == "16_or_32" {
                        [16, 32].contains(&operand_width)
                    } else {
                        width(required)? == operand_width
                    };
                    if !available {
                        return Err("instruction width not available".into());
                    }
                    CoreToken::PreserveFlags(0)
                }
                ["preserve_flag", name] => {
                    let bit = isa.flag_bit(name)?;
                    let m = 1u32 << bit;
                    if flags_seen & m != 0 {
                        return Err("duplicate flag classification".into());
                    }
                    flags_seen |= m;
                    CoreToken::PreserveFlags(m)
                }
                ["preserve_flags", what] => {
                    let m = match *what {
                        "all" => required_mask,
                        "remaining" => required_mask & !flags_seen,
                        _ => return Err("expected all or remaining".into()),
                    };
                    if flags_seen & m != 0 {
                        return Err("duplicate flag classification".into());
                    }
                    flags_seen |= m;
                    CoreToken::PreserveFlags(m)
                }
                ["undef_flag", name] => {
                    let bit = isa.flag_bit(name)?;
                    let m = 1u32 << bit;
                    if flags_seen & m != 0 {
                        return Err("duplicate flag classification".into());
                    }
                    flags_seen |= m;
                    CoreToken::UndefFlag(bit)
                }
                ["flag_if", name, input, defined, active] => {
                    let bit = isa.flag_bit(name)?;
                    let m = 1u32 << bit;
                    if flags_seen & m != 0 {
                        return Err("duplicate flag classification".into());
                    }
                    let a = slot(&names, input)?;
                    let d = slot(&names, defined)?;
                    let c = slot(&names, active)?;
                    if [a, d, c].iter().any(|&n| widths[n] != 1) {
                        return Err("flag_if requires three bv<1> inputs".into());
                    }
                    flags_seen |= m;
                    CoreToken::FlagIf(bit, a, d, c)
                }
                [op @ ("shl" | "lshr" | "ashr"), out, input, count] => {
                    let a = slot(&names, input)?;
                    let b = slot(&names, count)?;
                    let w = widths[a];
                    let kind = match *op {
                        "shl" => Shift::Left,
                        "lshr" => Shift::Right,
                        _ => Shift::Arithmetic,
                    };
                    CoreToken::Shift(define(&mut names, &mut widths, out, w)?, kind, a, b)
                }
                ["ult", out, left, right] => {
                    let a = slot(&names, left)?;
                    let b = slot(&names, right)?;
                    if widths[a] != widths[b] {
                        return Err("ult width mismatch".into());
                    }
                    CoreToken::Less(define(&mut names, &mut widths, out, 1)?, a, b)
                }
                ["select", out, predicate, yes, no] => {
                    let c = slot(&names, predicate)?;
                    let a = slot(&names, yes)?;
                    let b = slot(&names, no)?;
                    if widths[c] != 1 {
                        return Err("select predicate needs bv<1>".into());
                    }
                    if widths[a] != widths[b] {
                        return Err("select arm width mismatch".into());
                    }
                    let w = widths[a];
                    CoreToken::Select(define(&mut names, &mut widths, out, w)?, c, a, b)
                }
                ["write", "src", input] | ["write_if", "src", input, _] => {
                    let a = slot(&names, input)?;
                    let w = widths[a];
                    if !isa.allowed_operand_widths.contains(&w) {
                        return Err("source write width not allowed for ISA".into());
                    }
                    if source_width.is_some_and(|old| old != w) {
                        return Err("inconsistent source binding widths".into());
                    }
                    source_width = Some(w);
                    if wrote_src {
                        return Err("multiple source writes".into());
                    }
                    wrote_src = true;
                    if fields[0] == "write_if" {
                        let c = slot(&names, fields[3])?;
                        if widths[c] != 1 {
                            return Err("write_if predicate needs bv<1>".into());
                        }
                        CoreToken::WriteSourceIf(a, c)
                    } else {
                        CoreToken::WriteSource(a)
                    }
                }
                ["write_if", "dst", input, predicate] => {
                    let a = slot(&names, input)?;
                    let c = slot(&names, predicate)?;
                    if widths[a] != operand_width {
                        return Err("write width mismatch".into());
                    }
                    if widths[c] != 1 {
                        return Err("write_if predicate needs bv<1>".into());
                    }
                    if wrote {
                        return Err("multiple destination writes".into());
                    }
                    wrote = true;
                    CoreToken::WriteIf(a, c)
                }
                ["read_flags", out] => {
                    CoreToken::ReadFlags(define(&mut names, &mut widths, out, 32)?, 32)
                }
                ["read_flags", out, bits] => {
                    let w = width(bits)?;
                    CoreToken::ReadFlags(define(&mut names, &mut widths, out, w)?, w)
                }
                ["read_gpr", out, register, bits] => {
                    let reg = number(register)? as usize;
                    let w = width(bits)?;
                    if reg >= isa.reg_count || w > isa.reg_bits {
                        return Err("read_gpr register or width out of range".into());
                    }
                    CoreToken::ReadReg(define(&mut names, &mut widths, out, w)?, reg, 0, w)
                }
                ["read_reg", out, register, low, bits] => {
                    let reg = number(register)? as usize;
                    let l = number(low)?;
                    let w = width(bits)?;
                    if reg >= isa.reg_count || l + u64::from(w) > u64::from(isa.reg_bits) {
                        return Err("read_reg register slice out of range".into());
                    }
                    CoreToken::ReadReg(
                        define(&mut names, &mut widths, out, w)?,
                        reg,
                        l as u8,
                        w,
                    )
                }
                ["write_gpr", register, input] => {
                    let reg = number(register)? as usize;
                    let a = slot(&names, input)?;
                    let w = widths[a];
                    if reg >= isa.reg_count || w > isa.reg_bits {
                        return Err("write_gpr register or width out of range".into());
                    }
                    CoreToken::WriteReg(reg, 0, a, w)
                }
                ["write_reg", register, low, input] => {
                    let reg = number(register)? as usize;
                    let l = number(low)?;
                    let a = slot(&names, input)?;
                    let w = widths[a];
                    if reg >= isa.reg_count || l + u64::from(w) > u64::from(isa.reg_bits) {
                        return Err("write_reg register slice out of range".into());
                    }
                    CoreToken::WriteReg(reg, l as u8, a, w)
                }
                ["resume_if", predicate] => {
                    let c = slot(&names, predicate)?;
                    if widths[c] != 1 || branched {
                        return Err("one resume/branch effect with bv1 required".into());
                    }
                    branched = true;
                    CoreToken::ResumeIf(c)
                }
                ["read_address", out] => {
                    let w = isa.addr_bits;
                    CoreToken::ReadAddress(define(&mut names, &mut widths, out, w)?, w)
                }
                ["read_address", out, bits] => {
                    let w = width(bits)?;
                    if w != isa.addr_bits {
                        return Err("read_address width mismatch".into());
                    }
                    CoreToken::ReadAddress(define(&mut names, &mut widths, out, w)?, w)
                }
                ["load", out, address, bits] => {
                    if stored {
                        return Err("loads after a staged store are not supported".into());
                    }
                    let a = slot(&names, address)?;
                    if widths[a] != isa.addr_bits {
                        return Err("memory address width mismatch".into());
                    }
                    let w = width(bits)?;
                    if ![8, 16, 32].contains(&w) {
                        return Err("memory width must be 8, 16, or 32".into());
                    }
                    CoreToken::Load(define(&mut names, &mut widths, out, w)?, a, w)
                }
                ["store", address, input] => {
                    let a = slot(&names, address)?;
                    let v = slot(&names, input)?;
                    if widths[a] != isa.addr_bits {
                        return Err("memory address width mismatch".into());
                    }
                    let w = widths[v];
                    if ![8, 16, 32].contains(&w) {
                        return Err("memory width must be 8, 16, or 32".into());
                    }
                    if store_count >= MAX_PROGRAM_STORES {
                        return Err("too many staged stores".into());
                    }
                    stored = true;
                    store_count += 1;
                    CoreToken::Store(a, v, w)
                }
                ["store_if", address, input, predicate] => {
                    let a = slot(&names, address)?;
                    let v = slot(&names, input)?;
                    let c = slot(&names, predicate)?;
                    if widths[a] != isa.addr_bits {
                        return Err("memory address width mismatch".into());
                    }
                    if widths[c] != 1 {
                        return Err("store_if predicate must be bv<1>".into());
                    }
                    let w = widths[v];
                    if ![8, 16, 32].contains(&w) {
                        return Err("memory width must be 8, 16, or 32".into());
                    }
                    if store_count >= MAX_PROGRAM_STORES {
                        return Err("too many staged stores".into());
                    }
                    stored = true;
                    store_count += 1;
                    CoreToken::StoreIf(a, v, c, w)
                }
                ["read_ip" | "read_pc", out, which, w] => {
                    let next = match *which {
                        "next" => true,
                        "current" => false,
                        _ => return Err("read_pc needs current or next".into()),
                    };
                    let w = width(w)?;
                    CoreToken::ReadPc(define(&mut names, &mut widths, out, w)?, next, w)
                }
                ["read_disp", out, w] => {
                    let w = width(w)?;
                    if w != operand_width || ![8, 16, 32].contains(&w) {
                        return Err("read_disp needs operand width".into());
                    }
                    CoreToken::ReadDisp(define(&mut names, &mut widths, out, w)?, w)
                }
                ["branch_if", target, predicate] => {
                    let a = slot(&names, target)?;
                    let c = slot(&names, predicate)?;
                    if widths[a] != isa.pc_bits || widths[c] != 1 {
                        return Err("branch_if requires pc-width target and bv<1> predicate".into());
                    }
                    if branched {
                        return Err("multiple branch effects".into());
                    }
                    branched = true;
                    CoreToken::BranchIf(a, c)
                }
                ["read", out, binding, w] => {
                    let w = width(w)?;
                    let b = match *binding {
                        "dst" => Binding::Dst,
                        "src" => Binding::Src,
                        _ => return Err("expected dst or src".into()),
                    };
                    match b {
                        Binding::Dst if w != operand_width => {
                            return Err("destination binding width mismatch".into());
                        }
                        Binding::Src => {
                            if !isa.allowed_operand_widths.contains(&w) {
                                return Err("source binding width not allowed for ISA".into());
                            }
                            if source_width.is_some_and(|old| old != w) {
                                return Err("inconsistent source binding widths".into());
                            }
                            source_width = Some(w);
                        }
                        _ => {}
                    }
                    CoreToken::Read(define(&mut names, &mut widths, out, w)?, b, w)
                }
                ["const", out, w, n] => {
                    let w = width(w)?;
                    let n = number(n)?;
                    if n & !mask(w) != 0 {
                        return Err("constant does not fit".into());
                    }
                    CoreToken::Const(define(&mut names, &mut widths, out, w)?, value(n, w))
                }
                ["read_flag", out, name] => {
                    let bit = isa.flag_bit(name)?;
                    CoreToken::ReadFlag(define(&mut names, &mut widths, out, 1)?, bit)
                }
                ["zext", out, input, w]
                | ["sext", out, input, w]
                | ["trunc", out, input, w] => {
                    let a = slot(&names, input)?;
                    let w = width(w)?;
                    let extend = fields[0] != "trunc";
                    if (extend && w < widths[a]) || (!extend && w > widths[a]) {
                        return Err("invalid conversion direction".into());
                    }
                    let o = define(&mut names, &mut widths, out, w)?;
                    if fields[0] == "sext" {
                        CoreToken::SignExtend(o, a, w)
                    } else if extend {
                        CoreToken::Extend(o, a, w)
                    } else {
                        CoreToken::Truncate(o, a, w)
                    }
                }
                [op @ ("add" | "sub" | "mul" | "div" | "rem" | "xor" | "and" | "or"), out, left, right] =>
                {
                    let a = slot(&names, left)?;
                    let b = slot(&names, right)?;
                    if widths[a] != widths[b] {
                        return Err("binary width mismatch".into());
                    }
                    let w = widths[a];
                    let o = define(&mut names, &mut widths, out, w)?;
                    let op = match *op {
                        "add" => Binary::Add,
                        "sub" => Binary::Sub,
                        "div" => Binary::Div,
                        "rem" => Binary::Rem,
                        "mul" => Binary::Mul,
                        "xor" => Binary::Xor,
                        "or" => Binary::Or,
                        _ => Binary::And,
                    };
                    CoreToken::Binary(o, op, a, b)
                }
                ["not", out, input] => {
                    let a = slot(&names, input)?;
                    let w = widths[a];
                    CoreToken::Not(define(&mut names, &mut widths, out, w)?, a)
                }
                ["bit", out, input, index] => {
                    let a = slot(&names, input)?;
                    let i = number(index)?;
                    if i >= widths[a] as u64 {
                        return Err("bit index out of range".into());
                    }
                    CoreToken::Bit(define(&mut names, &mut widths, out, 1)?, a, i as u8)
                }
                ["zero", out, input] | ["parity", out, input] => {
                    let a = slot(&names, input)?;
                    if fields[0] == "parity" && widths[a] < 8 {
                        return Err("parity requires >=8 bits".into());
                    }
                    let o = define(&mut names, &mut widths, out, 1)?;
                    if fields[0] == "zero" {
                        CoreToken::Zero(o, a)
                    } else {
                        CoreToken::Parity(o, a)
                    }
                }
                ["write", "dst", input] => {
                    let a = slot(&names, input)?;
                    if widths[a] != operand_width {
                        return Err("write width mismatch".into());
                    }
                    if wrote {
                        return Err("multiple destination writes".into());
                    }
                    wrote = true;
                    CoreToken::Write(a)
                }
                ["flag", name, input] => {
                    let a = slot(&names, input)?;
                    if widths[a] != 1 {
                        return Err("flag needs bv<1>".into());
                    }
                    let bit = isa.flag_bit(name)?;
                    if flags_seen & (1 << bit) != 0 {
                        return Err("duplicate flag write".into());
                    }
                    flags_seen |= 1 << bit;
                    CoreToken::Flag(bit, a)
                }
                ["retire"] => {
                    retired = true;
                    CoreToken::Retire
                }
                _ => return Err("unknown token or wrong operand count".into()),
            };
            Ok(t)
        })();
        tokens.push(parsed.map_err(|e| format!("line {}: {e}", line_no + 1))?);
    }

    if !retired {
        return Err("missing retire".into());
    }
    if flags_seen & required_mask != required_mask {
        return Err(format!(
            "missing required {} flag classification(s)",
            isa.name
        ));
    }

    let uses_flow = tokens.iter().any(|t| {
        matches!(
            t,
            CoreToken::ReadPc(..)
                | CoreToken::ReadDisp(..)
                | CoreToken::BranchIf(..)
                | CoreToken::ResumeIf(..)
        )
    });
    let uses_displacement = tokens.iter().any(|t| matches!(t, CoreToken::ReadDisp(..)));
    let uses_memory = tokens.iter().any(|t| {
        matches!(
            t,
            CoreToken::ReadAddress(..)
                | CoreToken::Load(..)
                | CoreToken::Store(..)
                | CoreToken::StoreIf(..)
        )
    });
    let partial = tokens.iter().any(|t| matches!(t, CoreToken::ResumeIf(..)));

    Ok(CoreProgram {
        tokens,
        widths,
        operand_width,
        source_width: source_width.unwrap_or(operand_width),
        required_flags_mask: required_mask,
        addr_bits: isa.addr_bits,
        pc_bits: isa.pc_bits,
        uses_flow,
        uses_displacement,
        uses_memory,
        partial,
    })
}
