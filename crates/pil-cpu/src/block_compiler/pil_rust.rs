//! Whole-block PIL-to-Rust compiler for ahead-of-time native applications.
//!
//! Discovers reachable 16-bit real-mode basic blocks from a relocated guest
//! image and lowers each block's PIL tokens inline using local scalar CPU state
//! (`r0..r7`, `flags`, `undef`, `ip`). `rustc`/LLVM sees consecutive
//! instructions together so it can eliminate dead flags, fold branches, and
//! allocate guest registers to host registers, calling `dine` only through a
//! non-aliasing memory/service C ABI.
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;

use crate::address::{Address16, AddressContext, EffectiveAddress, Gpr, SegmentRegister};
use crate::guest::{Image, Operation};
use crate::{mask, Binary, Binding, Flag, FlowContext, Program, Ram, Shift, Token, View};

pub const MAX_BLOCK_INSTRUCTIONS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terminator {
    Fallthrough,
    ConditionalBranch(u32),
    UnconditionalJump(u32),
    Call(Option<u32>),
    DynamicJump,
    Return,
}

#[derive(Clone)]
pub struct CompiledSite {
    pub ip: u32,
    pub length: u32,
    pub program: Program,
    pub dst: View,
    pub src: View,
    pub flow: FlowContext,
    pub address: Option<AddressContext>,
    pub terminator: Terminator,
}

pub struct DiscoveredCfg {
    pub entry_ip: u32,
    pub sites: BTreeMap<u32, CompiledSite>,
    pub blocks: BTreeMap<u32, Vec<u32>>,
    pub code_mask: Vec<u8>,
}

fn flag_allowed(flag: Flag) -> bool {
    matches!(
        flag,
        Flag::CF | Flag::PF | Flag::AF | Flag::ZF | Flag::SF | Flag::DF | Flag::OF
    )
}

/// Phase-1 eligibility: straight-line/flow/memory PIL subset without partial
/// repeats, checkpointed flags, segment/control writes, or load-after-store.
pub fn is_compilable(p: &Program) -> bool {
    if p.partial || p.checkpoint_flags {
        return false;
    }
    let mut saw_store = false;
    for t in &p.tokens {
        let ok = match *t {
            Token::Read(..)
            | Token::ReadGpr(..)
            | Token::ReadFlag(..)
            | Token::ReadFlags(..)
            | Token::ReadSegment(..)
            | Token::ReadIp(..)
            | Token::ReadDisp(..)
            | Token::ReadAddress(..)
            | Token::Const(..)
            | Token::Extend(..)
            | Token::SignExtend(..)
            | Token::Truncate(..)
            | Token::Binary(..)
            | Token::Shift(..)
            | Token::Less(..)
            | Token::Not(..)
            | Token::Bit(..)
            | Token::Zero(..)
            | Token::Parity(..)
            | Token::Select(..)
            | Token::Write(..)
            | Token::WriteIf(..)
            | Token::WriteSource(..)
            | Token::WriteSourceIf(..)
            | Token::WriteGpr(..)
            | Token::PreserveFlags(..)
            | Token::BranchIf(..)
            | Token::RaiseUnless(..)
            | Token::Require(..)
            | Token::RequireRealMode
            | Token::CheckWriteSegment(..)
            | Token::CheckSegment(..)
            | Token::Retire => true,
            Token::Flag(f, _) | Token::FlagIf(f, ..) | Token::UndefFlag(f) => flag_allowed(f),
            Token::Load(..) | Token::LoadSegment(..) => !saw_store,
            Token::Store(..) | Token::StoreIf(..) | Token::StoreSegment(..) => {
                saw_store = true;
                true
            }
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    true
}

fn classify_terminator(label: &str, program: &Program, flow: &FlowContext) -> Terminator {
    if !program.uses_flow {
        return Terminator::Fallthrough;
    }
    let target = program.uses_displacement.then(|| {
        flow.next_eip.wrapping_add_signed(flow.displacement) & mask(program.operand_width) as u32
    });
    if label.starts_with("CALL ") {
        Terminator::Call(target)
    } else if label == "RET" || label.starts_with("RET ") {
        Terminator::Return
    } else if label.starts_with("JMP ") {
        match target {
            Some(t) => Terminator::UnconditionalJump(t),
            None => Terminator::DynamicJump,
        }
    } else if let Some(t) = target {
        Terminator::ConditionalBranch(t)
    } else {
        Terminator::DynamicJump
    }
}

/// Discover reachable 16-bit real-mode sites and basic blocks inside `module_base..module_base+module_len`.
fn updated_ah(decoded: &crate::guest::Decoded, bytes: &[u8], ah: Option<u8>) -> Option<u8> {
    let mut opcode = 0usize;
    while matches!(
        bytes.get(opcode).copied(),
        Some(0xf0 | 0xf2 | 0xf3 | 0x26 | 0x2e | 0x36 | 0x3e | 0x64 | 0x65 | 0x66 | 0x67)
    ) {
        opcode += 1;
    }
    match bytes.get(opcode).copied() {
        Some(0xb4) => bytes.get(opcode + 1).copied(),
        Some(0xb8) => bytes.get(opcode + 2).copied(),
        Some(0xb0) => ah,
        _ => match &decoded.operation {
            Operation::Pil { dst, .. }
                if dst.register == 0
                    && u16::from(dst.low) < 16
                    && u16::from(dst.low) + u16::from(dst.width) > 8 =>
            {
                None
            }
            _ => ah,
        },
    }
}

/// Length of an x87 escape instruction in the 16-bit real-mode code stream.
/// FPU operations execute through the separate coprocessor path, so the PIL
/// block compiler skips their complete encoding and keeps discovering at the
/// following instruction.
fn x87_instruction_length(bytes: &[u8], default_32: bool) -> Option<usize> {
    let mut at = 0usize;
    let mut address_32 = default_32;
    while matches!(bytes.get(at).copied(),Some(0xf0|0xf2|0xf3|0x26|0x2e|0x36|0x3e|0x64|0x65|0x66|0x67)) {
        if bytes[at] == 0x67 { address_32 = !address_32; }
        at += 1;
        if at >= 14 { return None; }
    }
    if !matches!(bytes.get(at),Some(0xd8..=0xdf)) { return None; }
    at += 1;
    let modrm=*bytes.get(at)?;
    at+=1;
    let mode=modrm>>6;
    let rm=modrm&7;
    if mode!=3 {
        if address_32 {
            if rm==4 {
                let sib=*bytes.get(at)?;
                at+=1;
                if mode==0&&sib&7==5 { at+=4; }
            } else if mode==0&&rm==5 { at+=4; }
            if mode==1 { at+=1; } else if mode==2 { at+=4; }
        } else if mode==0&&rm==6 { at+=2; }
        else if mode==1 { at+=1; }
        else if mode==2 { at+=2; }
    }
    (at<=15&&bytes.get(..at).is_some()).then_some(at)
}

/// Discover reachable 16-bit real-mode sites and basic blocks within the module.
pub fn discover_real16(
    image: &Image,
    ram: &Ram,
    module_base: u32,
    module_len: usize,
    entry_ip: u32,
) -> DiscoveredCfg {
    let cs_base = image.segments[SegmentRegister::Cs.index()].base;
    let module_end = module_base as usize + module_len;
    let mut sites: BTreeMap<u32, CompiledSite> = BTreeMap::new();
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    queue.push_back((entry_ip, None::<u8>));

    while let Some((ip, ah)) = queue.pop_front() {
        if !visited.insert((ip, ah)) || ip > 0xffff {
            continue;
        }
        let Some(linear) = cs_base.checked_add(ip) else {
            continue;
        };
        let linear_usize = linear as usize;
        if linear_usize < module_base as usize || linear_usize >= module_end {
            continue;
        }
        let available=(module_end-linear_usize).min(15);
        let Some(scan)=ram.contiguous_slice(linear,available) else {continue;};
        if let Some(length)=x87_instruction_length(scan,image.segments[SegmentRegister::Cs.index()].default_32()) {
            if let Some(next)=ip.checked_add(length as u32) { queue.push_back((next,ah)); }
            continue;
        }
        let Ok(decoded) = image.decode(ram, ip) else {
            continue;
        };
        let Some(end_linear) = linear_usize.checked_add(decoded.length as usize) else {
            continue;
        };
        if end_linear > module_end {
            continue;
        }
        let Some(bytes) = ram.contiguous_slice(linear, decoded.length as usize) else {
            continue;
        };
        let next_ip = ip + decoded.length;
        match decoded.operation {
            Operation::Halt => continue,
            Operation::Interrupt { vector: 0x20, .. } => continue,
            Operation::Interrupt { vector: 0x21, .. }
                if matches!(ah, Some(0x00) | Some(0x31) | Some(0x4c)) =>
            {
                continue;
            }
            Operation::Interrupt { next, .. } => {
                queue.push_back((next, None));
                continue;
            }
            Operation::Input { next } | Operation::Output { next } => {
                queue.push_back((next, None));
                continue;
            }
            Operation::Pil { .. } => {}
        }
        let next_ah = updated_ah(&decoded, bytes, ah);
        if super::engine::answered_by_loop(bytes) {
            queue.push_back((next_ip, next_ah));
            continue;
        }
        let Operation::Pil {
            program,
            dst,
            src,
            flow,
            address,
        } = &decoded.operation
        else {
            continue;
        };
        if !is_compilable(program) {
            if !decoded.label.starts_with("RETF")
                && !decoded.label.starts_with("IRET")
                && !decoded.label.starts_with("JMP ")
            {
                queue.push_back((flow.next_eip, next_ah));
            }
            continue;
        }
        let terminator = classify_terminator(&decoded.label, program, flow);
        match terminator {
            Terminator::Fallthrough => queue.push_back((flow.next_eip, next_ah)),
            Terminator::ConditionalBranch(t) => {
                queue.push_back((t, next_ah));
                queue.push_back((flow.next_eip, next_ah));
            }
            Terminator::UnconditionalJump(t) => queue.push_back((t, next_ah)),
            Terminator::Call(target) => {
                if let Some(t) = target {
                    queue.push_back((t, next_ah));
                }
                queue.push_back((flow.next_eip, None));
            }
            Terminator::DynamicJump | Terminator::Return => {}
        }
        sites.entry(ip).or_insert_with(|| CompiledSite {
            ip,
            length: decoded.length,
            program: program.clone(),
            dst: *dst,
            src: *src,
            flow: *flow,
            address: *address,
            terminator,
        });
    }

    let mut leaders = BTreeSet::new();
    let mut predecessors: BTreeMap<u32, usize> = BTreeMap::new();
    if sites.contains_key(&entry_ip) {
        leaders.insert(entry_ip);
    }
    for (&ip, site) in &sites {
        match site.terminator {
            Terminator::Fallthrough => {
                if sites.contains_key(&site.flow.next_eip) {
                    if site.flow.next_eip <= ip {
                        leaders.insert(site.flow.next_eip);
                    } else {
                        *predecessors.entry(site.flow.next_eip).or_default() += 1;
                    }
                }
            }
            Terminator::ConditionalBranch(t) => {
                if sites.contains_key(&t) {
                    leaders.insert(t);
                }
                if sites.contains_key(&site.flow.next_eip) {
                    leaders.insert(site.flow.next_eip);
                }
            }
            Terminator::UnconditionalJump(t) => {
                if sites.contains_key(&t) {
                    leaders.insert(t);
                }
            }
            Terminator::Call(target) => {
                if let Some(t) = target.filter(|t| sites.contains_key(t)) {
                    leaders.insert(t);
                }
                if sites.contains_key(&site.flow.next_eip) {
                    leaders.insert(site.flow.next_eip);
                }
            }
            Terminator::DynamicJump | Terminator::Return => {}
        }
    }
    for &ip in sites.keys() {
        if predecessors.get(&ip) != Some(&1) {
            leaders.insert(ip);
        }
    }

    let mut blocks = BTreeMap::new();
    let mut covered = BTreeSet::new();
    for &start in &leaders {
        if covered.contains(&start) || !sites.contains_key(&start) {
            continue;
        }
        let mut seq = Vec::new();
        let mut cur = start;
        loop {
            let site = &sites[&cur];
            seq.push(cur);
            covered.insert(cur);
            if seq.len() >= MAX_BLOCK_INSTRUCTIONS
                || !matches!(site.terminator, Terminator::Fallthrough)
            {
                break;
            }
            let next = site.flow.next_eip;
            if next <= cur
                || !sites.contains_key(&next)
                || leaders.contains(&next)
                || covered.contains(&next)
            {
                break;
            }
            cur = next;
        }
        blocks.insert(start, seq);
    }

    let mut code_mask = vec![0u8; module_len];
    for site in sites.values() {
        let Some(linear) = cs_base.checked_add(site.ip) else {
            continue;
        };
        let off = (linear - module_base) as usize;
        for b in off..(off + site.length as usize).min(module_len) {
            code_mask[b] = 1;
        }
    }
    for &leader in blocks.keys() {
        if let Some(linear) = cs_base.checked_add(leader) {
            let off = (linear - module_base) as usize;
            if off < module_len && code_mask[off] != 0 {
                code_mask[off] = 2;
            }
        }
    }

    DiscoveredCfg {
        entry_ip,
        sites,
        blocks,
        code_mask,
    }
}
fn static_segment(address: Option<AddressContext>) -> u8 {
    match address {
        Some(a) => a
            .effective
            .resolve(&[0; 8], a.override_segment)
            .map_or(255, |r| r.segment.index() as u8),
        None => 255,
    }
}

fn emit_effective_offset(address: Option<AddressContext>) -> String {
    let Some(a) = address else {
        return "0u64".to_string();
    };
    let gpr_expr = |g: Gpr| format!("(r{} as u32)", g as usize);
    let gpr_bare = |g: Gpr| format!("r{} as u32", g as usize);
    match a.effective {
        EffectiveAddress::Bits16 { form, displacement } => {
            let (base, index) = match form {
                Address16::BxSi => (Some(Gpr::Ebx), Some(Gpr::Esi)),
                Address16::BxDi => (Some(Gpr::Ebx), Some(Gpr::Edi)),
                Address16::BpSi => (Some(Gpr::Ebp), Some(Gpr::Esi)),
                Address16::BpDi => (Some(Gpr::Ebp), Some(Gpr::Edi)),
                Address16::Si => (None, Some(Gpr::Esi)),
                Address16::Di => (None, Some(Gpr::Edi)),
                Address16::Bp => (Some(Gpr::Ebp), None),
                Address16::Bx => (Some(Gpr::Ebx), None),
                Address16::Direct => (None, None),
            };
            let mut sum = match (base, index) {
                (Some(b), Some(i)) => format!("{}.wrapping_add({})", gpr_expr(b), gpr_bare(i)),
                (Some(b), None) => gpr_expr(b),
                (None, Some(i)) => gpr_expr(i),
                (None, None) => "0u32".to_string(),
            };
            if displacement != 0 {
                sum = format!("{sum}.wrapping_add({displacement}u32)");
            }
            format!("({sum} & 0xffffu32) as u64")
        }
        EffectiveAddress::Bits32 {
            base,
            index,
            scale,
            displacement,
        } => {
            let mut sum = base.map_or_else(|| "0u32".to_string(), gpr_expr);
            if let Some(i) = index {
                let term = if scale == 1 {
                    if base.is_none() { gpr_expr(i) } else { gpr_bare(i) }
                } else {
                    format!("{}.wrapping_mul({scale}u32)", gpr_expr(i))
                };
                sum = if base.is_none() && scale == 1 {
                    term
                } else if base.is_none() {
                    term
                } else {
                    format!("{sum}.wrapping_add({term})")
                };
            }
            if displacement != 0 {
                sum = format!("{sum}.wrapping_add({displacement}u32)");
            }
            format!("{sum} as u64")
        }
    }
}

const TRACKED_FLAGS: u32 =
    (1 << 0) | (1 << 2) | (1 << 4) | (1 << 6) | (1 << 7) | (1 << 10) | (1 << 11);
const MAX_SCC_BLOCKS: usize = 16;
const MAX_LEAF_INSTRUCTIONS: usize = 12;

fn flag_bit_mask(f: Flag) -> u32 {
    1u32 << f.bit()
}

fn target_fits_16(p: &Program, a: usize) -> bool {
    p.widths.get(a).copied().is_some_and(|w| w <= 16)
        || p.tokens.iter().any(|t| {
            matches!(
                *t,
                Token::Extend(out, input, _)
                    if out == a && p.widths.get(input).copied().is_some_and(|w| w <= 16)
            )
        })
}

fn site_uses_static_branch_target(site: &CompiledSite, a: usize) -> Option<u32> {
    if !site.program.uses_displacement
        || site.program.operand_width > 16
        || !target_fits_16(&site.program, a)
    {
        return None;
    }
    match site.terminator {
        Terminator::ConditionalBranch(t)
        | Terminator::UnconditionalJump(t)
        | Terminator::Call(Some(t)) => Some(t),
        _ => None,
    }
}

fn site_flag_reads(site: &CompiledSite) -> u32 {
    let mut reads = 0u32;
    for t in &site.program.tokens {
        match *t {
            Token::ReadFlag(_, f) => reads |= flag_bit_mask(f),
            Token::ReadFlags(_) => reads |= TRACKED_FLAGS,
            _ => {}
        }
    }
    reads
}

fn site_flag_kills(site: &CompiledSite) -> u32 {
    let mut kills = 0u32;
    for t in &site.program.tokens {
        match *t {
            Token::Flag(f, _) | Token::UndefFlag(f) => kills |= flag_bit_mask(f),
            _ => {}
        }
    }
    kills
}

fn site_has_flag_if(site: &CompiledSite) -> bool {
    site.program
        .tokens
        .iter()
        .any(|t| matches!(t, Token::FlagIf(..)))
}

fn site_has_dst_src_overlap(site: &CompiledSite) -> bool {
    let p = &site.program;
    let has_dst = p
        .tokens
        .iter()
        .any(|t| matches!(t, Token::Write(..) | Token::WriteIf(..)));
    let has_src = p
        .tokens
        .iter()
        .any(|t| matches!(t, Token::WriteSource(..) | Token::WriteSourceIf(..)));
    has_dst
        && has_src
        && site.dst.register == site.src.register
        && ((mask(p.operand_width) << site.dst.low)
            & (mask(p.source_width) << site.src.low))
            != 0
}

fn site_may_exit_before_retire(site: &CompiledSite) -> bool {
    if site_has_dst_src_overlap(site) {
        return true;
    }
    let p = &site.program;
    p.tokens.iter().any(|t| match *t {
        Token::Load(..)
        | Token::LoadSegment(..)
        | Token::CheckSegment(..)
        | Token::CheckWriteSegment(..)
        | Token::Store(..)
        | Token::StoreIf(..)
        | Token::StoreSegment(..)
        | Token::Require(..)
        | Token::RaiseUnless(..) => true,
        Token::BranchIf(a, _) => !(p.operand_width <= 16 && target_fits_16(p, a)),
        _ => false,
    })
}

fn site_may_exit_after_retire(site: &CompiledSite) -> bool {
    site.program.tokens.iter().any(|t| {
        matches!(
            t,
            Token::Store(..) | Token::StoreIf(..) | Token::StoreSegment(..)
        )
    })
}

fn compute_needed_ssa(
    site: &CompiledSite,
    flag_mask: u32,
    include_side_effects: bool,
) -> Vec<bool> {
    let p = &site.program;
    let mut needed = vec![false; p.widths.len()];
    for t in p.tokens.iter().rev() {
        match *t {
            Token::Write(a) | Token::WriteSource(a) | Token::WriteGpr(_, a, _) => {
                if include_side_effects {
                    needed[a] = true;
                }
            }
            Token::WriteIf(a, c) | Token::WriteSourceIf(a, c) => {
                if include_side_effects {
                    needed[a] = true;
                    needed[c] = true;
                }
            }
            Token::Load(_, a, _)
            | Token::LoadSegment(_, a, _, _)
            | Token::CheckSegment(_, a, _)
            | Token::CheckWriteSegment(_, a, _)
            | Token::Require(a)
            | Token::RaiseUnless(a, _) => {
                if include_side_effects {
                    needed[a] = true;
                }
            }
            Token::Store(a, v, _) | Token::StoreSegment(a, v, _, _) => {
                if include_side_effects {
                    needed[a] = true;
                    needed[v] = true;
                }
            }
            Token::StoreIf(a, v, c, _) => {
                if include_side_effects {
                    needed[a] = true;
                    needed[v] = true;
                    needed[c] = true;
                }
            }
            Token::BranchIf(a, c) => {
                if include_side_effects {
                    if site_uses_static_branch_target(site, a).is_none() {
                        needed[a] = true;
                    }
                    needed[c] = true;
                }
            }
            Token::Flag(f, a) => {
                if (flag_mask & flag_bit_mask(f)) != 0 {
                    needed[a] = true;
                }
            }
            Token::FlagIf(f, a, d, c) => {
                if (flag_mask & flag_bit_mask(f)) != 0 {
                    needed[a] = true;
                    needed[d] = true;
                    needed[c] = true;
                }
            }
            Token::Extend(o, a, _)
            | Token::SignExtend(o, a, _)
            | Token::Truncate(o, a, _)
            | Token::Not(o, a)
            | Token::Bit(o, a, _)
            | Token::Zero(o, a)
            | Token::Parity(o, a) => {
                if needed[o] {
                    needed[a] = true;
                }
            }
            Token::Binary(o, _, a, b) | Token::Shift(o, _, a, b) | Token::Less(o, a, b) => {
                if needed[o] {
                    needed[a] = true;
                    needed[b] = true;
                }
            }
            Token::Select(o, c, a, b) => {
                if needed[o] {
                    needed[c] = true;
                    needed[a] = true;
                    needed[b] = true;
                }
            }
            Token::Read(..)
            | Token::ReadGpr(..)
            | Token::ReadSegment(..)
            | Token::ReadFlag(..)
            | Token::ReadFlags(..)
            | Token::ReadIp(..)
            | Token::ReadDisp(..)
            | Token::ReadAddress(..)
            | Token::Const(..)
            | Token::PreserveFlags(..)
            | Token::RequireRealMode
            | Token::UndefFlag(..)
            | Token::Retire => {}
            _ => unreachable!("is_compilable filtered all unsupported tokens"),
        }
    }
    needed
}

fn emit_pure_token(out: &mut String, site: &CompiledSite, t: &Token) -> Option<usize> {
    let p = &site.program;
    let inst_ip = site.ip;
    match *t {
        Token::Read(o, b, w) => {
            let view = match b {
                Binding::Dst => site.dst,
                Binding::Src => site.src,
            };
            let m = mask(w);
            if view.low == 0 {
                writeln!(out, "let v{o}: u64 = (r{} as u64) & {m}u64;", view.register).unwrap();
            } else {
                writeln!(
                    out,
                    "let v{o}: u64 = ((r{} as u64) >> {}) & {m}u64;",
                    view.register, view.low
                )
                .unwrap();
            }
            Some(o)
        }
        Token::ReadGpr(o, reg, w) => {
            writeln!(out, "let v{o}: u64 = (r{reg} as u64) & {}u64;", mask(w)).unwrap();
            Some(o)
        }
        Token::ReadSegment(o, seg) => {
            writeln!(out, "let v{o}: u64 = selectors[{seg}] as u64;").unwrap();
            Some(o)
        }
        Token::ReadFlag(o, f) => {
            writeln!(out, "let v{o}: u64 = ((flags >> {}) & 1) as u64;", f.bit()).unwrap();
            Some(o)
        }
        Token::ReadFlags(o) => {
            writeln!(out, "let v{o}: u64 = flags as u64;").unwrap();
            Some(o)
        }
        Token::ReadIp(o, next, w) => {
            let v = if next { site.flow.next_eip } else { inst_ip };
            writeln!(out, "let v{o}: u64 = ({v}u64) & {}u64;", mask(w)).unwrap();
            Some(o)
        }
        Token::ReadDisp(o, w) => {
            let v = (site.flow.displacement as u32 as u64) & mask(w);
            writeln!(out, "let v{o}: u64 = {v}u64;").unwrap();
            Some(o)
        }
        Token::ReadAddress(o) => {
            writeln!(
                out,
                "let v{o}: u64 = {};",
                emit_effective_offset(site.address)
            )
            .unwrap();
            Some(o)
        }
        Token::Const(o, val) => {
            writeln!(out, "let v{o}: u64 = {}u64;", val.bits).unwrap();
            Some(o)
        }
        Token::Extend(o, a, w) | Token::Truncate(o, a, w) => {
            writeln!(out, "let v{o}: u64 = v{a} & {}u64;", mask(w)).unwrap();
            Some(o)
        }
        Token::SignExtend(o, a, w) => {
            let in_w = p.widths[a];
            writeln!(
                out,
                "let v{o}: u64 = (if v{a} & {}u64 != 0 {{ v{a} | !{}u64 }} else {{ v{a} }}) & {}u64;",
                1u64 << (in_w - 1),
                mask(in_w),
                mask(w)
            )
            .unwrap();
            Some(o)
        }
        Token::Binary(o, op, a, b) => {
            let expr = match op {
                Binary::Add => format!("v{a}.wrapping_add(v{b})"),
                Binary::Sub => format!("v{a}.wrapping_sub(v{b})"),
                Binary::Div => format!("if v{b} == 0 {{ 0 }} else {{ v{a} / v{b} }}"),
                Binary::Rem => format!("if v{b} == 0 {{ 0 }} else {{ v{a} % v{b} }}"),
                Binary::Mul => format!("v{a}.wrapping_mul(v{b})"),
                Binary::Xor => format!("v{a} ^ v{b}"),
                Binary::And => format!("v{a} & v{b}"),
                Binary::Or => format!("v{a} | v{b}"),
            };
            writeln!(out, "let v{o}: u64 = ({expr}) & {}u64;", mask(p.widths[o])).unwrap();
            Some(o)
        }
        Token::Shift(o, kind, a, b) => {
            let w = p.widths[a];
            let expr = match kind {
                Shift::Left => format!("if v{b} >= {w}u64 {{ 0 }} else {{ v{a} << v{b} }}"),
                Shift::Right => format!("if v{b} >= {w}u64 {{ 0 }} else {{ v{a} >> v{b} }}"),
                Shift::Arithmetic => format!(
                    "((((v{a} << {}) as i64) >> {}) >> v{b}.min({}u64)) as u64",
                    64 - w,
                    64 - w,
                    w - 1
                ),
            };
            writeln!(out, "let v{o}: u64 = ({expr}) & {}u64;", mask(w)).unwrap();
            Some(o)
        }
        Token::Less(o, a, b) => {
            writeln!(out, "let v{o}: u64 = u64::from(v{a} < v{b});").unwrap();
            Some(o)
        }
        Token::Not(o, a) => {
            writeln!(out, "let v{o}: u64 = (!v{a}) & {}u64;", mask(p.widths[o])).unwrap();
            Some(o)
        }
        Token::Bit(o, a, bit) => {
            writeln!(out, "let v{o}: u64 = (v{a} >> {bit}) & 1;").unwrap();
            Some(o)
        }
        Token::Zero(o, a) => {
            writeln!(out, "let v{o}: u64 = u64::from(v{a} == 0);").unwrap();
            Some(o)
        }
        Token::Parity(o, a) => {
            writeln!(
                out,
                "let v{o}: u64 = u64::from((v{a} as u8).count_ones() & 1 == 0);"
            )
            .unwrap();
            Some(o)
        }
        Token::Select(o, c, a, b) => {
            writeln!(
                out,
                "let v{o}: u64 = if v{c} != 0 {{ v{a} }} else {{ v{b} }};"
            )
            .unwrap();
            Some(o)
        }
        _ => None,
    }
}

fn emit_deferred_flags(
    out: &mut String,
    site: &CompiledSite,
    already_bound: &[bool],
    deferred_bits: u32,
) {
    if deferred_bits == 0 {
        return;
    }
    let needed_cold = compute_needed_ssa(site, deferred_bits, false);
    for t in &site.program.tokens {
        match *t {
            Token::Flag(f, a) => {
                let m = flag_bit_mask(f);
                if (deferred_bits & m) != 0 {
                    writeln!(
                        out,
                        "undef &= !{m}u32; flags = (flags & !{m}u32) | ((v{a} as u32) << {});",
                        f.bit()
                    )
                    .unwrap();
                }
            }
            Token::UndefFlag(f) => {
                let m = flag_bit_mask(f);
                if (deferred_bits & m) != 0 {
                    writeln!(out, "flags &= !{m}u32; undef |= {m}u32;").unwrap();
                }
            }
            _ => {
                if let Some(o) = pure_token_output(t) {
                    if needed_cold[o] && !already_bound[o] {
                        emit_pure_token(out, site, t);
                    }
                }
            }
        }
    }
}

fn pure_token_output(t: &Token) -> Option<usize> {
    match *t {
        Token::Read(o, ..)
        | Token::ReadGpr(o, ..)
        | Token::ReadSegment(o, _)
        | Token::ReadFlag(o, _)
        | Token::ReadFlags(o)
        | Token::ReadIp(o, ..)
        | Token::ReadDisp(o, _)
        | Token::ReadAddress(o)
        | Token::Const(o, _)
        | Token::Extend(o, ..)
        | Token::SignExtend(o, ..)
        | Token::Truncate(o, ..)
        | Token::Binary(o, ..)
        | Token::Shift(o, ..)
        | Token::Less(o, ..)
        | Token::Not(o, _)
        | Token::Bit(o, ..)
        | Token::Zero(o, _)
        | Token::Parity(o, _)
        | Token::Select(o, ..) => Some(o),
        _ => None,
    }
}

fn emit_site_body(
    out: &mut String,
    site: &CompiledSite,
    idx_in_block: usize,
    is_last: bool,
    live_flags_after: u32,
    wrap_scope: bool,
    mid_branch_taken_only: bool,
) -> Vec<bool> {
    let p = &site.program;
    let inst_ip = site.ip;
    let mem_seg = static_segment(site.address);
    let needed_hot = compute_needed_ssa(site, live_flags_after, true);
    let mut already_bound = needed_hot.clone();

    let has_stores = p.tokens.iter().any(|t| {
        matches!(
            t,
            Token::Store(..) | Token::StoreIf(..) | Token::StoreSegment(..)
        )
    });
    let has_dst_write = p
        .tokens
        .iter()
        .any(|t| matches!(t, Token::Write(..) | Token::WriteIf(..)));
    let has_dst_write_if = p.tokens.iter().any(|t| matches!(t, Token::WriteIf(..)));
    let has_src_write = p
        .tokens
        .iter()
        .any(|t| matches!(t, Token::WriteSource(..) | Token::WriteSourceIf(..)));
    let has_src_write_if = p
        .tokens
        .iter()
        .any(|t| matches!(t, Token::WriteSourceIf(..)));
    let has_overlap = site_has_dst_src_overlap(site);
    let dst_needs_option = has_dst_write_if || has_overlap;
    let src_needs_option = has_src_write_if || has_overlap;
    let emits_any_flag = p.tokens.iter().any(|t| match *t {
        Token::Flag(f, _) | Token::FlagIf(f, ..) | Token::UndefFlag(f) => {
            (live_flags_after & flag_bit_mask(f)) != 0
        }
        _ => false,
    });
    let has_branch = p.tokens.iter().any(|t| matches!(t, Token::BranchIf(..)));

    if wrap_scope {
        writeln!(out, "{{").unwrap();
    }
    if has_stores {
        writeln!(out, "let mut modified: bool = false;").unwrap();
    }
    if has_dst_write {
        if dst_needs_option {
            writeln!(out, "let mut pending_dst: Option<u64> = None;").unwrap();
        } else {
            writeln!(out, "let mut pending_dst: u64 = 0;").unwrap();
        }
    }
    if has_src_write {
        if src_needs_option {
            writeln!(out, "let mut pending_src: Option<u64> = None;").unwrap();
        } else {
            writeln!(out, "let mut pending_src: u64 = 0;").unwrap();
        }
    }
    if emits_any_flag {
        writeln!(
            out,
            "let mut pending_flags: u32 = flags;\nlet mut pending_undef: u32 = undef;"
        )
        .unwrap();
    }
    if has_branch {
        if mid_branch_taken_only {
            writeln!(out, "let mut branch_taken: bool = false;").unwrap();
        } else {
            writeln!(out, "let mut next_ip: u32 = {}u32;", site.flow.next_eip).unwrap();
        }
    }

    let mut staged_stores: Vec<(u8, String, String, u8, Option<String>)> = Vec::new();
    let mut gpr_commits = String::new();
    let mut carry_skip = 0usize;

    for (index, t) in p.tokens.iter().enumerate() {
        if carry_skip > 0 {
            carry_skip -= 1;
            continue;
        }
        if let Some(cw) = crate::pil_opt::carry_window(p, index) {
            if needed_hot[cw.result] && needed_hot[cw.cf] {
                if let Some(code) = crate::rust_codegen::carry_window(p, index) {
                    out.push_str(&code);
                    carry_skip = 3;
                    continue;
                }
            }
        }
        match *t {
            Token::PreserveFlags(_) => {}
            Token::RequireRealMode => {
                // Backend only enters compiled code in 16-bit real mode without VM,
                // so this always holds; keep guard out of hot path.
            }
            Token::Require(c) => {
                writeln!(
                    out,
                    "if v{c} == 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 1; break 'dispatch; }}"
                )
                .unwrap();
            }
            Token::RaiseUnless(c, v) => {
                if v == 13 {
                    writeln!(
                        out,
                        "if v{c} == 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 1; break 'dispatch; }}"
                    )
                    .unwrap();
                } else {
                    writeln!(
                        out,
                        "if v{c} == 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 4; (*ctx).fault_eip = {inst_ip}u32; (*ctx).fault_vector = {v}u8; break 'dispatch; }}"
                    )
                    .unwrap();
                }
            }
            Token::WriteGpr(reg, a, w) => {
                let m = mask(w);
                writeln!(out, "let pending_gpr_{index}: u64 = v{a};").unwrap();
                writeln!(
                    &mut gpr_commits,
                    "r{reg} = ((r{reg} as u64 & !{m}u64) | (pending_gpr_{index} & {m}u64)) as u32;"
                )
                .unwrap();
            }
            Token::Write(a) => {
                if dst_needs_option {
                    writeln!(out, "pending_dst = Some(v{a});").unwrap();
                } else {
                    writeln!(out, "pending_dst = v{a};").unwrap();
                }
            }
            Token::WriteIf(a, c) => {
                writeln!(out, "if v{c} != 0 {{ pending_dst = Some(v{a}); }}").unwrap();
            }
            Token::WriteSource(a) => {
                if src_needs_option {
                    writeln!(out, "pending_src = Some(v{a});").unwrap();
                } else {
                    writeln!(out, "pending_src = v{a};").unwrap();
                }
            }
            Token::WriteSourceIf(a, c) => {
                writeln!(out, "if v{c} != 0 {{ pending_src = Some(v{a}); }}").unwrap();
            }
            Token::Flag(f, a) => {
                let m = flag_bit_mask(f);
                if (live_flags_after & m) != 0 {
                    writeln!(
                        out,
                        "pending_undef &= !{m}u32; pending_flags = (pending_flags & !{m}u32) | ((v{a} as u32) << {});",
                        f.bit()
                    )
                    .unwrap();
                }
            }
            Token::FlagIf(f, a, d, c) => {
                let m = flag_bit_mask(f);
                if (live_flags_after & m) != 0 {
                    writeln!(
                        out,
                        "if v{c} != 0 {{ pending_flags &= !{m}u32; if v{d} != 0 {{ pending_flags |= (v{a} as u32) << {}; pending_undef &= !{m}u32; }} else {{ pending_undef |= {m}u32; }} }}",
                        f.bit()
                    )
                    .unwrap();
                }
            }
            Token::UndefFlag(f) => {
                let m = flag_bit_mask(f);
                if (live_flags_after & m) != 0 {
                    writeln!(
                        out,
                        "pending_flags &= !{m}u32; pending_undef |= {m}u32;"
                    )
                    .unwrap();
                }
            }
            Token::Load(o, a, w) => {
                already_bound[o] = true;
                let bytes = w.bytes();
                writeln!(
                    out,
                    "let mut tmp_{o}: u32 = 0;\nif fast_read(host, &seg_bases, seg_fast_mask, ram_ptr, ram_fast_limit, {mem_seg}u8, v{a} as u32, {bytes}u8, {inst_ip}u32, &mut tmp_{o}) < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}\nlet v{o}: u64 = tmp_{o} as u64;"
                )
                .unwrap();
            }
            Token::LoadSegment(o, a, w, seg) => {
                already_bound[o] = true;
                let bytes = w.bytes();
                writeln!(
                    out,
                    "let mut tmp_{o}: u32 = 0;\nif fast_read(host, &seg_bases, seg_fast_mask, ram_ptr, ram_fast_limit, {seg}u8, v{a} as u32, {bytes}u8, {inst_ip}u32, &mut tmp_{o}) < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}\nlet v{o}: u64 = tmp_{o} as u64;"
                )
                .unwrap();
            }
            Token::CheckSegment(seg, a, bytes) => {
                writeln!(
                    out,
                    "if fast_check_span(host, seg_fast_mask, {seg}u8, v{a}, {bytes}u32, {inst_ip}u32) < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}"
                )
                .unwrap();
            }
            Token::CheckWriteSegment(seg, a, w) => {
                let bytes = w.bytes();
                writeln!(
                    out,
                    "if fast_check_write(host, &seg_bases, seg_fast_mask, ram_fast_limit, {seg}u8, v{a} as u32, {bytes}u8, {inst_ip}u32) < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}"
                )
                .unwrap();
            }
            Token::Store(a, v, w) => {
                let bytes = w.bytes();
                writeln!(
                    out,
                    "let store_addr_{index}: u32 = v{a} as u32;\nlet store_val_{index}: u32 = v{v} as u32;\nif fast_check_write(host, &seg_bases, seg_fast_mask, ram_fast_limit, {mem_seg}u8, store_addr_{index}, {bytes}u8, {inst_ip}u32) < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}"
                )
                .unwrap();
                staged_stores.push((
                    mem_seg,
                    format!("store_addr_{index}"),
                    format!("store_val_{index}"),
                    bytes,
                    None,
                ));
            }
            Token::StoreIf(a, v, c, w) => {
                let bytes = w.bytes();
                writeln!(
                    out,
                    "let store_cond_{index}: bool = v{c} != 0;\nlet store_addr_{index}: u32 = v{a} as u32;\nlet store_val_{index}: u32 = v{v} as u32;\nif store_cond_{index} && fast_check_write(host, &seg_bases, seg_fast_mask, ram_fast_limit, {mem_seg}u8, store_addr_{index}, {bytes}u8, {inst_ip}u32) < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}"
                )
                .unwrap();
                staged_stores.push((
                    mem_seg,
                    format!("store_addr_{index}"),
                    format!("store_val_{index}"),
                    bytes,
                    Some(format!("store_cond_{index}")),
                ));
            }
            Token::StoreSegment(a, v, w, seg) => {
                let bytes = w.bytes();
                writeln!(
                    out,
                    "let store_addr_{index}: u32 = v{a} as u32;\nlet store_val_{index}: u32 = v{v} as u32;\nif fast_check_write(host, &seg_bases, seg_fast_mask, ram_fast_limit, {seg}u8, store_addr_{index}, {bytes}u8, {inst_ip}u32) < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}"
                )
                .unwrap();
                staged_stores.push((
                    seg as u8,
                    format!("store_addr_{index}"),
                    format!("store_val_{index}"),
                    bytes,
                    None,
                ));
            }
            Token::BranchIf(a, c) => {
                if mid_branch_taken_only {
                    writeln!(out, "if v{c} != 0 {{ branch_taken = true; }}").unwrap();
                } else if let Some(static_t) = site_uses_static_branch_target(site, a) {
                    writeln!(out, "if v{c} != 0 {{ next_ip = {static_t}u32; }}").unwrap();
                } else if p.operand_width <= 16 && target_fits_16(p, a) {
                    writeln!(out, "if v{c} != 0 {{ next_ip = v{a} as u32; }}").unwrap();
                } else {
                    writeln!(
                        out,
                        "if v{c} != 0 {{ if (v{a} as u32) > code_limit {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 1; break 'dispatch; }} next_ip = v{a} as u32; }}"
                    )
                    .unwrap();
                }
            }
            Token::Retire => {
                if has_overlap {
                    let overlap = (mask(p.operand_width) << site.dst.low)
                        & (mask(p.source_width) << site.src.low);
                    writeln!(
                        out,
                        "if let (Some(a), Some(b)) = (pending_dst, pending_src) {{ if (((a << {}) ^ (b << {})) & {overlap}u64) != 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 1; break 'dispatch; }} }}",
                        site.dst.low, site.src.low
                    )
                    .unwrap();
                }
                for (seg, addr, val, bytes, cond) in &staged_stores {
                    let call = format!(
                        "let rc = fast_write(host, &seg_bases, seg_fast_mask, ram_ptr, watch_ptr, ram_fast_limit, code_start, code_end, {seg}u8, {addr}, {bytes}u8, {val}, {inst_ip}u32);\nif rc < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}\nmodified |= rc == 1;"
                    );
                    if let Some(c) = cond {
                        writeln!(out, "if {c} {{\n{call}\n}}").unwrap();
                    } else {
                        writeln!(out, "{call}").unwrap();
                    }
                }
                if has_dst_write {
                    let m = mask(p.operand_width) << site.dst.low;
                    if dst_needs_option {
                        writeln!(
                            out,
                            "if let Some(value) = pending_dst {{ r{} = (((r{} as u64) & !{m}u64) | ((value << {}) & {m}u64)) as u32; }}",
                            site.dst.register, site.dst.register, site.dst.low
                        )
                        .unwrap();
                    } else {
                        writeln!(
                            out,
                            "r{} = (((r{} as u64) & !{m}u64) | ((pending_dst << {}) & {m}u64)) as u32;",
                            site.dst.register, site.dst.register, site.dst.low
                        )
                        .unwrap();
                    }
                }
                if has_src_write {
                    let m = mask(p.source_width) << site.src.low;
                    if src_needs_option {
                        writeln!(
                            out,
                            "if let Some(value) = pending_src {{ r{} = (((r{} as u64) & !{m}u64) | ((value << {}) & {m}u64)) as u32; }}",
                            site.src.register, site.src.register, site.src.low
                        )
                        .unwrap();
                    } else {
                        writeln!(
                            out,
                            "r{} = (((r{} as u64) & !{m}u64) | ((pending_src << {}) & {m}u64)) as u32;",
                            site.src.register, site.src.register, site.src.low
                        )
                        .unwrap();
                    }
                }
                if !gpr_commits.is_empty() {
                    out.push_str(&gpr_commits);
                }
                if emits_any_flag {
                    writeln!(out, "flags = pending_flags;\nundef = pending_undef;").unwrap();
                }
                if mid_branch_taken_only {
                    writeln!(out, "branch_taken").unwrap();
                } else {
                    let next_expr = if has_branch {
                        "next_ip".to_string()
                    } else {
                        format!("{}u32", site.flow.next_eip)
                    };
                    if has_stores {
                        writeln!(
                            out,
                            "if modified {{ ip = {next_expr}; steps += {}u32; (*ctx).exit_kind = 2; break 'dispatch; }}",
                            idx_in_block + 1
                        )
                        .unwrap();
                    }
                    if is_last {
                        writeln!(out, "ip = {next_expr};").unwrap();
                    }
                }
            }
            _ => {
                if let Some(o) = pure_token_output(t) {
                    if needed_hot[o] {
                        emit_pure_token(out, site, t);
                    }
                } else {
                    unreachable!("is_compilable filtered all unsupported tokens");
                }
            }
        }
    }
    if wrap_scope {
        writeln!(out, "}}").unwrap();
    }
    already_bound
}

fn build_chain<'a>(cfg: &'a DiscoveredCfg, start_ip: u32) -> Vec<&'a CompiledSite> {
    let mut seen_blocks = BTreeSet::new();
    let mut chain_sites = Vec::new();
    let mut cur = start_ip;
    loop {
        if !seen_blocks.insert(cur) {
            break;
        }
        let Some(seq) = cfg.blocks.get(&cur) else {
            break;
        };
        if !chain_sites.is_empty() && chain_sites.len() + seq.len() > MAX_BLOCK_INSTRUCTIONS {
            break;
        }
        for &site_ip in seq {
            chain_sites.push(&cfg.sites[&site_ip]);
        }
        let last = chain_sites.last().unwrap();
        let next = match last.terminator {
            Terminator::Fallthrough => last.flow.next_eip,
            Terminator::UnconditionalJump(t) => t,
            Terminator::ConditionalBranch(_) if !site_may_exit_before_retire(last) => {
                last.flow.next_eip
            }
            _ => break,
        };
        cur = next;
    }
    chain_sites
}

struct ChainLiveness {
    live_after: Vec<u32>,
    pair_deferred: Vec<u32>,
    paired_prev: Vec<bool>,
    paired_branch: Vec<bool>,
}

fn compute_chain_liveness(sites: &[&CompiledSite]) -> ChainLiveness {
    let n = sites.len();
    let mut live_after = vec![TRACKED_FLAGS; n];
    let mut pair_deferred = vec![0u32; n];
    let mut paired_prev = vec![false; n];
    let mut paired_branch = vec![false; n];
    if n == 0 {
        return ChainLiveness {
            live_after,
            pair_deferred,
            paired_prev,
            paired_branch,
        };
    }
    live_after[n - 1] = TRACKED_FLAGS;
    let mut i = n - 1;
    while i > 0 {
        let cur = sites[i];
        let is_mid_branch = matches!(cur.terminator, Terminator::ConditionalBranch(_))
            && !site_may_exit_before_retire(cur);
        if is_mid_branch {
            let prev = sites[i - 1];
            let can_defer = !site_may_exit_after_retire(prev)
                && !site_may_exit_before_retire(cur)
                && site_flag_kills(cur) == 0
                && !site_has_flag_if(cur)
                && !site_has_flag_if(prev);
            let live_hot = live_after[i] | site_flag_reads(cur);
            let deferred = if can_defer {
                site_flag_kills(prev) & !live_hot
            } else {
                0
            };
            if deferred != 0 {
                live_after[i - 1] = live_hot;
                pair_deferred[i - 1] = deferred;
                paired_prev[i - 1] = true;
                paired_branch[i] = true;
            } else {
                // Any taken branch exits to an arbitrary block; require all flags before `cur`.
                live_after[i - 1] = TRACKED_FLAGS;
            }
            i -= 1;
            continue;
        }
        let live_in = if site_may_exit_before_retire(cur) {
            TRACKED_FLAGS
        } else {
            let after_cur = if site_may_exit_after_retire(cur)
                || paired_branch.get(i + 1).copied().unwrap_or(false)
            {
                TRACKED_FLAGS
            } else {
                live_after[i]
            };
            (after_cur & !site_flag_kills(cur)) | site_flag_reads(cur)
        };
        live_after[i - 1] = live_in;
        i -= 1;
    }
    ChainLiveness {
        live_after,
        pair_deferred,
        paired_prev,
        paired_branch,
    }
}

struct LoopScc {
    members: Vec<u32>,
    absorbed_leaves: Vec<u32>,
    targets: BTreeSet<u32>,
}

fn compute_loop_sccs(cfg: &DiscoveredCfg) -> Vec<LoopScc> {
    let nodes: Vec<u32> = cfg.blocks.keys().copied().collect();
    let idx_map: BTreeMap<u32, usize> = nodes.iter().enumerate().map(|(i, &ip)| (ip, i)).collect();
    let n = nodes.len();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (u, &b_ip) in nodes.iter().enumerate() {
        let seq = &cfg.blocks[&b_ip];
        let last = &cfg.sites[seq.last().unwrap()];
        let mut push_edge = |target_ip: u32| {
            if let Some(&v) = idx_map.get(&target_ip) {
                if !adj[u].contains(&v) {
                    adj[u].push(v);
                }
            }
        };
        match last.terminator {
            Terminator::Fallthrough => push_edge(last.flow.next_eip),
            Terminator::UnconditionalJump(t) => push_edge(t),
            Terminator::ConditionalBranch(t) => {
                push_edge(t);
                push_edge(last.flow.next_eip);
            }
            Terminator::Call(_) => push_edge(last.flow.next_eip),
            Terminator::DynamicJump | Terminator::Return => {}
        }
    }

    // Tarjan's strongly connected components.
    struct State {
        index: usize,
        indices: Vec<usize>,
        lowlink: Vec<usize>,
        on_stack: Vec<bool>,
        stack: Vec<usize>,
        raw_sccs: Vec<Vec<usize>>,
    }
    fn strongconnect(v: usize, adj: &[Vec<usize>], st: &mut State) {
        st.indices[v] = st.index;
        st.lowlink[v] = st.index;
        st.index += 1;
        st.stack.push(v);
        st.on_stack[v] = true;
        for &w in &adj[v] {
            if st.indices[w] == usize::MAX {
                strongconnect(w, adj, st);
                st.lowlink[v] = st.lowlink[v].min(st.lowlink[w]);
            } else if st.on_stack[w] {
                st.lowlink[v] = st.lowlink[v].min(st.indices[w]);
            }
        }
        if st.lowlink[v] == st.indices[v] {
            let mut comp = Vec::new();
            loop {
                let w = st.stack.pop().unwrap();
                st.on_stack[w] = false;
                comp.push(w);
                if w == v {
                    break;
                }
            }
            st.raw_sccs.push(comp);
        }
    }

    let mut st = State {
        index: 0,
        indices: vec![usize::MAX; n],
        lowlink: vec![0; n],
        on_stack: vec![false; n],
        stack: Vec::new(),
        raw_sccs: Vec::new(),
    };
    for v in 0..n {
        if st.indices[v] == usize::MAX {
            strongconnect(v, &adj, &mut st);
        }
    }

    let mut result = Vec::new();
    for mut comp in st.raw_sccs {
        let is_loop = if comp.len() > 1 {
            comp.len() <= MAX_SCC_BLOCKS
        } else {
            let u = comp[0];
            adj[u].contains(&u)
        };
        if !is_loop {
            continue;
        }
        comp.sort_by_key(|&u| nodes[u]);
        let members: Vec<u32> = comp.iter().map(|&u| nodes[u]).collect();
        let member_set: BTreeSet<u32> = members.iter().copied().collect();
        let mut absorbed = BTreeSet::new();
        for &m_ip in &members {
            for &site_ip in &cfg.blocks[&m_ip] {
                if let Terminator::Call(Some(callee_ip)) = cfg.sites[&site_ip].terminator {
                    if !member_set.contains(&callee_ip) && cfg.blocks.contains_key(&callee_ip) {
                        let leaf_chain = build_chain(cfg, callee_ip);
                        let is_leaf = !leaf_chain.is_empty()
                            && leaf_chain.len() <= MAX_LEAF_INSTRUCTIONS
                            && matches!(leaf_chain.last().unwrap().terminator, Terminator::Return)
                            && leaf_chain.iter().all(|s| {
                                !matches!(
                                    s.terminator,
                                    Terminator::Call(_)
                                        | Terminator::DynamicJump
                                        | Terminator::ConditionalBranch(_)
                                )
                            });
                        if is_leaf {
                            absorbed.insert(callee_ip);
                        }
                    }
                }
            }
        }
        let absorbed_leaves: Vec<u32> = absorbed.into_iter().collect();
        let mut targets: BTreeSet<u32> = member_set;
        targets.extend(absorbed_leaves.iter().copied());
        result.push(LoopScc {
            members,
            absorbed_leaves,
            targets,
        });
    }
    result.sort_by_key(|s| s.members[0]);
    result
}

fn emit_chain(
    out: &mut String,
    cfg: &DiscoveredCfg,
    start_ip: u32,
    scc_ctx: Option<(&str, &BTreeSet<u32>, Option<u32>)>,
) {
    let sites = build_chain(cfg, start_ip);
    let k = sites.len();
    writeln!(
        out,
        "if steps + {k}u32 > budget {{ (*ctx).exit_kind = 0; break 'dispatch; }}"
    )
    .unwrap();
    let liveness = compute_chain_liveness(&sites);
    let mut i = 0usize;
    while i < k {
        let site = sites[i];
        let is_last = i + 1 == k;
        if liveness.paired_prev[i] {
            let next_site = sites[i + 1];
            let Terminator::ConditionalBranch(taken_ip) = next_site.terminator else {
                unreachable!("paired_prev must be followed by ConditionalBranch");
            };
            let target_lbl = match scc_ctx {
                Some((lbl, targets, _)) if targets.contains(&taken_ip) => lbl,
                _ => "dispatch",
            };
            writeln!(out, "{{").unwrap();
            let already_bound = emit_site_body(
                out,
                site,
                i,
                false,
                liveness.live_after[i],
                false,
                false,
            );
            writeln!(out, "let branch_taken: bool = {{").unwrap();
            let _ = emit_site_body(
                out,
                next_site,
                i + 1,
                false,
                liveness.live_after[i + 1],
                false,
                true,
            );
            writeln!(out, "}};").unwrap();
            writeln!(out, "if branch_taken {{").unwrap();
            emit_deferred_flags(out, site, &already_bound, liveness.pair_deferred[i]);
            writeln!(
                out,
                "ip = {taken_ip}u32; steps += {}u32; continue '{target_lbl};",
                i + 2
            )
            .unwrap();
            writeln!(out, "}}").unwrap();
            writeln!(out, "}}").unwrap();
            i += 2;
            continue;
        }
        if !is_last {
            if let Terminator::ConditionalBranch(taken_ip) = site.terminator {
                let target_lbl = match scc_ctx {
                    Some((lbl, targets, _)) if targets.contains(&taken_ip) => lbl,
                    _ => "dispatch",
                };
                writeln!(out, "let branch_taken: bool = {{").unwrap();
                let _ = emit_site_body(
                    out,
                    site,
                    i,
                    false,
                    liveness.live_after[i],
                    false,
                    true,
                );
                writeln!(out, "}};").unwrap();
                writeln!(
                    out,
                    "if branch_taken {{ ip = {taken_ip}u32; steps += {}u32; continue '{target_lbl}; }}",
                    i + 1
                )
                .unwrap();
                i += 1;
                continue;
            }
        }
        let _ = emit_site_body(
            out,
            site,
            i,
            is_last,
            liveness.live_after[i],
            true,
            false,
        );
        i += 1;
    }
    writeln!(out, "steps += {k}u32;").unwrap();
    if let Some((lbl, targets, single_ip)) = scc_ctx {
        let last = sites.last().unwrap();
        let exit_kind = match last.terminator {
            Terminator::Fallthrough => Some(targets.contains(&last.flow.next_eip)),
            Terminator::UnconditionalJump(t) => Some(targets.contains(&t)),
            Terminator::ConditionalBranch(t) => {
                let in_t = targets.contains(&t);
                let in_f = targets.contains(&last.flow.next_eip);
                if in_t && in_f {
                    Some(true)
                } else if !in_t && !in_f {
                    Some(false)
                } else {
                    None
                }
            }
            Terminator::Call(Some(t)) => Some(targets.contains(&t)),
            Terminator::Call(None) | Terminator::DynamicJump | Terminator::Return => None,
        };
        match exit_kind {
            Some(true) => writeln!(out, "continue '{lbl};").unwrap(),
            Some(false) => writeln!(out, "continue 'dispatch;").unwrap(),
            None => {
                if let Some(ip_const) = single_ip {
                    writeln!(
                        out,
                        "if ip == {ip_const}u32 {{ continue '{lbl}; }} continue 'dispatch;"
                    )
                    .unwrap();
                } else {
                    writeln!(out, "continue '{lbl};").unwrap();
                }
            }
        }
    }
}

/// Render a complete Rust source module implementing `run_compiled` and linking `dine`.
pub fn emit_application_rust(cfg: &DiscoveredCfg, img_include: &str, name: &str) -> String {
    let mut out = String::new();
    writeln!(
        out,
        "// Generated PIL-lowered Rust blocks; DOS/BIOS/memory/fallback services stay in Dine.\n\
         use std::ffi::{{c_char, c_void, CString}};\n\
         #[repr(C)]\n\
         pub struct DinePilCtx {{\n\
             pub regs: [u32; 8],\n\
             pub eflags: u32,\n\
             pub undefined: u32,\n\
             pub eip: u32,\n\
             pub selectors: [u16; 6],\n\
             pub seg_bases: [u32; 6],\n\
             pub seg_fast_mask: u8,\n\
             pub code_limit: u32,\n\
             pub ram_ptr: *mut u8,\n\
             pub watch_ptr: *mut u64,\n\
             pub ram_fast_limit: u32,\n\
             pub code_start: u32,\n\
             pub code_end: u32,\n\
             pub steps_done: u32,\n\
             pub exit_kind: u32,\n\
             pub fault_eip: u32,\n\
             pub fault_vector: u8,\n\
             pub host: *mut c_void,\n\
         }}\n\
         #[cfg_attr(windows, link(name = \"dine\", kind = \"raw-dylib\"))]\n\
         #[cfg_attr(not(windows), link(name = \"dine\"))]\n\
         #[allow(dead_code)]\n\
         extern \"C\" {{\n\
             fn dine_run_pil_v1(data: *const u8, len: usize, name: *const c_char, tail: *const c_char, entry: unsafe extern \"C\" fn(*mut DinePilCtx, u32)) -> i32;\n\
             fn dine_session_pil_v1(data: *const u8, len: usize, name: *const c_char, tail: *const c_char, entry: unsafe extern \"C\" fn(*mut DinePilCtx, u32)) -> i32;\n\
             fn dine_pil_read(host: *mut c_void, seg: u8, offset: u32, bytes: u8, eip: u32, out: *mut u32) -> i32;\n\
             fn dine_pil_write(host: *mut c_void, seg: u8, offset: u32, bytes: u8, value: u32, eip: u32) -> i32;\n\
             fn dine_pil_check_write(host: *mut c_void, seg: u8, offset: u32, bytes: u8, eip: u32) -> i32;\n\
             fn dine_pil_check_span(host: *mut c_void, seg: u8, offset: u64, bytes: u32, eip: u32) -> i32;\n\
         }}\n\
         #[cold]\n\
         #[inline(never)]\n\
         #[allow(dead_code)]\n\
         unsafe fn slow_read(host: *mut c_void, seg: u8, offset: u32, bytes: u8, eip: u32, out: *mut u32) -> i32 {{\n\
             dine_pil_read(host, seg, offset, bytes, eip, out)\n\
         }}\n\
         #[cold]\n\
         #[inline(never)]\n\
         #[allow(dead_code)]\n\
         unsafe fn slow_write(host: *mut c_void, seg: u8, offset: u32, bytes: u8, value: u32, eip: u32) -> i32 {{\n\
             dine_pil_write(host, seg, offset, bytes, value, eip)\n\
         }}\n\
         #[cold]\n\
         #[inline(never)]\n\
         #[allow(dead_code)]\n\
         unsafe fn slow_check_write(host: *mut c_void, seg: u8, offset: u32, bytes: u8, eip: u32) -> i32 {{\n\
             dine_pil_check_write(host, seg, offset, bytes, eip)\n\
         }}\n\
         #[cold]\n\
         #[inline(never)]\n\
         #[allow(dead_code)]\n\
         unsafe fn slow_check_span(host: *mut c_void, seg: u8, offset: u64, bytes: u32, eip: u32) -> i32 {{\n\
             dine_pil_check_span(host, seg, offset, bytes, eip)\n\
         }}\n\
         #[inline(always)]\n\
         #[allow(dead_code)]\n\
         unsafe fn fast_read(host: *mut c_void, seg_bases: &[u32; 6], seg_fast_mask: u8, ram_ptr: *mut u8, ram_fast_limit: u32, seg: u8, offset: u32, bytes: u8, eip: u32, out: *mut u32) -> i32 {{\n\
             if seg < 6 && (seg_fast_mask & (1u8 << seg)) != 0 && offset <= 0x10000u32 - bytes as u32 {{\n\
                 let lin = seg_bases[seg as usize].wrapping_add(offset);\n\
                 if lin.wrapping_add(bytes as u32) <= ram_fast_limit {{\n\
                     let p = ram_ptr.add(lin as usize);\n\
                     *out = match bytes {{\n\
                         1 => *p as u32,\n\
                         2 => (p as *const u16).read_unaligned().to_le() as u32,\n\
                         4 => (p as *const u32).read_unaligned().to_le(),\n\
                         _ => return slow_read(host, seg, offset, bytes, eip, out),\n\
                     }};\n\
                     return 0;\n\
                 }}\n\
             }}\n\
             slow_read(host, seg, offset, bytes, eip, out)\n\
         }}\n\
         #[inline(always)]\n\
         #[allow(dead_code)]\n\
         unsafe fn fast_check_write(host: *mut c_void, seg_bases: &[u32; 6], seg_fast_mask: u8, ram_fast_limit: u32, seg: u8, offset: u32, bytes: u8, eip: u32) -> i32 {{\n\
             if seg < 6 && (seg_fast_mask & (1u8 << seg)) != 0 && offset <= 0x10000u32 - bytes as u32 {{\n\
                 let lin = seg_bases[seg as usize].wrapping_add(offset);\n\
                 if lin.wrapping_add(bytes as u32) <= ram_fast_limit {{\n\
                     return 0;\n\
                 }}\n\
             }}\n\
             slow_check_write(host, seg, offset, bytes, eip)\n\
         }}\n\
         #[inline(always)]\n\
         #[allow(dead_code)]\n\
         unsafe fn fast_write(host: *mut c_void, seg_bases: &[u32; 6], seg_fast_mask: u8, ram_ptr: *mut u8, watch_ptr: *mut u64, ram_fast_limit: u32, code_start: u32, code_end: u32, seg: u8, offset: u32, bytes: u8, value: u32, eip: u32) -> i32 {{\n\
             if seg < 6 && (seg_fast_mask & (1u8 << seg)) != 0 && offset <= 0x10000u32 - bytes as u32 {{\n\
                 let lin = seg_bases[seg as usize].wrapping_add(offset);\n\
                 let end = lin.wrapping_add(bytes as u32);\n\
                 if end <= ram_fast_limit && (end <= code_start || lin >= code_end) {{\n\
                     let p = ram_ptr.add(lin as usize);\n\
                     match bytes {{\n\
                         1 => *p = value as u8,\n\
                         2 => (p as *mut u16).write_unaligned((value as u16).to_le()),\n\
                         4 => (p as *mut u32).write_unaligned(value.to_le()),\n\
                         _ => return slow_write(host, seg, offset, bytes, value, eip),\n\
                     }}\n\
                     let l0 = (lin >> 6) as usize;\n\
                     let l1 = ((end - 1) >> 6) as usize;\n\
                     *watch_ptr.add(l0) = (*watch_ptr.add(l0)).wrapping_add(1);\n\
                     if l1 != l0 {{\n\
                         *watch_ptr.add(l1) = (*watch_ptr.add(l1)).wrapping_add(1);\n\
                     }}\n\
                     return 0;\n\
                 }}\n\
             }}\n\
             slow_write(host, seg, offset, bytes, value, eip)\n\
         }}\n\
         #[inline(always)]\n\
         #[allow(dead_code)]\n\
         unsafe fn fast_check_span(host: *mut c_void, seg_fast_mask: u8, seg: u8, offset: u64, bytes: u32, eip: u32) -> i32 {{\n\
             if seg < 6 && (seg_fast_mask & (1u8 << seg)) != 0 && bytes > 0 && offset <= 0x10000u64 - bytes as u64 {{\n\
                 return 0;\n\
             }}\n\
             slow_check_span(host, seg, offset, bytes, eip)\n\
         }}"
    )
    .unwrap();

    writeln!(
        out,
        "#[allow(unused_variables, unused_mut, unused_assignments)]\n\
         pub unsafe extern \"C\" fn run_compiled(ctx: *mut DinePilCtx, budget: u32) {{\n\
             let mut r0 = (*ctx).regs[0];\n\
             let mut r1 = (*ctx).regs[1];\n\
             let mut r2 = (*ctx).regs[2];\n\
             let mut r3 = (*ctx).regs[3];\n\
             let mut r4 = (*ctx).regs[4];\n\
             let mut r5 = (*ctx).regs[5];\n\
             let mut r6 = (*ctx).regs[6];\n\
             let mut r7 = (*ctx).regs[7];\n\
             let mut flags = (*ctx).eflags;\n\
             let mut undef = (*ctx).undefined;\n\
             let mut ip = (*ctx).eip;\n\
             let selectors = (*ctx).selectors;\n\
             let seg_bases = (*ctx).seg_bases;\n\
             let seg_fast_mask = (*ctx).seg_fast_mask;\n\
             let code_limit = (*ctx).code_limit;\n\
             let ram_ptr = (*ctx).ram_ptr;\n\
             let watch_ptr = (*ctx).watch_ptr;\n\
             let ram_fast_limit = (*ctx).ram_fast_limit;\n\
             let code_start = (*ctx).code_start;\n\
             let code_end = (*ctx).code_end;\n\
             let host = (*ctx).host;\n\
             let mut steps: u32 = 0;\n\
             'dispatch: loop {{\n\
                 match ip {{"
    )
    .unwrap();

    let sccs = compute_loop_sccs(cfg);
    let mut scc_of: BTreeMap<u32, usize> = BTreeMap::new();
    for (scc_idx, scc) in sccs.iter().enumerate() {
        for &m in &scc.members {
            scc_of.insert(m, scc_idx);
        }
    }
    let mut emitted_sccs = BTreeSet::new();

    for &block_ip in cfg.blocks.keys() {
        if let Some(&scc_idx) = scc_of.get(&block_ip) {
            if !emitted_sccs.insert(scc_idx) {
                continue;
            }
            let scc = &sccs[scc_idx];
            let label = format!("scc_{scc_idx}");
            if scc.members.len() == 1 && scc.absorbed_leaves.is_empty() {
                let only_ip = scc.members[0];
                writeln!(out, "{only_ip}u32 => {{\n'{label}: loop {{").unwrap();
                emit_chain(&mut out, cfg, only_ip, Some((&label, &scc.targets, Some(only_ip))));
                writeln!(out, "}}\n}}").unwrap();
            } else {
                let pat = scc
                    .members
                    .iter()
                    .map(|ip| format!("{ip}u32"))
                    .collect::<Vec<_>>()
                    .join(" | ");
                writeln!(out, "{pat} => {{\n'{label}: loop {{\nmatch ip {{").unwrap();
                for &m in &scc.members {
                    writeln!(out, "{m}u32 => {{").unwrap();
                    emit_chain(&mut out, cfg, m, Some((&label, &scc.targets, None)));
                    writeln!(out, "}}").unwrap();
                }
                for &leaf in &scc.absorbed_leaves {
                    writeln!(out, "{leaf}u32 => {{").unwrap();
                    emit_chain(&mut out, cfg, leaf, Some((&label, &scc.targets, None)));
                    writeln!(out, "}}").unwrap();
                }
                writeln!(out, "_ => continue 'dispatch,\n}}\n}}\n}}").unwrap();
            }
        } else {
            writeln!(out, "{block_ip}u32 => {{").unwrap();
            emit_chain(&mut out, cfg, block_ip, None);
            writeln!(out, "}}").unwrap();
        }
    }

    writeln!(
        out,
        "_ => {{ (*ctx).exit_kind = 1; break 'dispatch; }}\n\
             }}\n\
         }}\n\
         (*ctx).regs[0] = r0;\n\
         (*ctx).regs[1] = r1;\n\
         (*ctx).regs[2] = r2;\n\
         (*ctx).regs[3] = r3;\n\
         (*ctx).regs[4] = r4;\n\
         (*ctx).regs[5] = r5;\n\
         (*ctx).regs[6] = r6;\n\
         (*ctx).regs[7] = r7;\n\
         (*ctx).eflags = flags;\n\
         (*ctx).undefined = undef;\n\
         (*ctx).eip = ip;\n\
         (*ctx).steps_done = steps;\n\
     }}"
    )
    .unwrap();

    writeln!(
        out,
        "fn main() {{\n\
             let data = include_bytes!({img_include:?});\n\
             let name = CString::new({name:?}).unwrap();\n\
             let protocol = std::env::var(\"DINE_PROTOCOL\").is_ok_and(|v| v == \"1\");\n\
             let tail = std::env::args().skip(1).map(|arg| {{\n\
                 if arg.is_empty() || arg.chars().any(char::is_whitespace) {{ format!(\"\\\"{{arg}}\\\"\") }} else {{ arg }}\n\
             }}).collect::<Vec<_>>().join(\" \");\n\
             let tail = CString::new(tail).expect(\"command tail contains NUL\");\n\
             let status = unsafe {{\n\
                 if protocol {{\n\
                     dine_session_pil_v1(data.as_ptr(), data.len(), name.as_ptr(), tail.as_ptr(), run_compiled)\n\
                 }} else {{\n\
                     dine_run_pil_v1(data.as_ptr(), data.len(), name.as_ptr(), tail.as_ptr(), run_compiled)\n\
                 }}\n\
             }};\n\
             std::process::exit(if status < 0 {{ 1 }} else {{ status }});\n\
         }}"
    )
    .unwrap();

    out
}
