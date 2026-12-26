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

/// Eligibility: straight-line/flow/memory PIL subset without partial repeats,
/// checkpointed flags, segment/control writes, or load-after-store.
/// Real-mode-only forms are excluded when compiling protected-mode code.
pub fn is_compilable_in(p: &Program, real_mode: bool) -> bool {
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
            | Token::CheckWriteSegment(..)
            | Token::CheckSegment(..)
            | Token::Retire => true,
            Token::RequireRealMode => real_mode,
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

/// Convenience wrapper for 16-bit real-mode compilability checks.
pub fn is_compilable(p: &Program) -> bool {
    is_compilable_in(p, true)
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Reg0Hint {
    ah: Option<u8>,
    eax: Option<u32>,
}

/// Reads up to `max_len` (<= 15) instruction bytes starting at `linear`,
/// working both with and without paging enabled.
fn read_code_bytes(ram: &Ram, linear: u32, max_len: usize, buf: &mut [u8; 15]) -> usize {
    let want = max_len.min(buf.len());
    if let Some(slice) = ram.contiguous_slice(linear, want) {
        buf[..slice.len()].copy_from_slice(slice);
        return slice.len();
    }
    let mut n = 0usize;
    while n < want {
        match ram.diagnostic_ram_byte(linear.wrapping_add(n as u32)) {
            Some(b) => {
                buf[n] = b;
                n += 1;
            }
            None => break,
        }
    }
    n
}

/// Tracks constant AH/EAX values loaded immediately before a software interrupt
/// so the OS caller can decide whether that interrupt terminates execution.
fn updated_reg0(
    decoded: &crate::guest::Decoded,
    bytes: &[u8],
    default_32: bool,
    prev: Reg0Hint,
) -> Reg0Hint {
    let mut opcode = 0usize;
    let mut op32 = default_32;
    while let Some(&b) = bytes.get(opcode) {
        match b {
            0x66 => op32 = !op32,
            0xf0 | 0xf2 | 0xf3 | 0x26 | 0x2e | 0x36 | 0x3e | 0x64 | 0x65 | 0x67 => {}
            _ => break,
        }
        opcode += 1;
    }
    match bytes.get(opcode).copied() {
        Some(0xb4) => Reg0Hint {
            ah: bytes.get(opcode + 1).copied(),
            eax: None,
        },
        Some(0xb0) => match bytes.get(opcode + 1).copied() {
            Some(al) => Reg0Hint {
                ah: prev.ah,
                eax: prev.eax.map(|e| (e & !0xff) | u32::from(al)),
            },
            None => Reg0Hint::default(),
        },
        Some(0xb8) => {
            if op32 {
                if let Some(imm) = bytes.get(opcode + 1..opcode + 5) {
                    let v = u32::from_le_bytes([imm[0], imm[1], imm[2], imm[3]]);
                    Reg0Hint {
                        ah: Some((v >> 8) as u8),
                        eax: Some(v),
                    }
                } else {
                    Reg0Hint::default()
                }
            } else {
                Reg0Hint {
                    ah: bytes.get(opcode + 2).copied(),
                    eax: None,
                }
            }
        }
        Some(0x31 | 0x33) if bytes.get(opcode + 1).copied() == Some(0xc0) => {
            if op32 {
                Reg0Hint {
                    ah: Some(0),
                    eax: Some(0),
                }
            } else {
                Reg0Hint {
                    ah: Some(0),
                    eax: None,
                }
            }
        }
        _ => match &decoded.operation {
            Operation::Pil { program, dst, .. } => {
                let mut ah = prev.ah;
                let mut eax = prev.eax;
                if dst.register == 0 {
                    let touches_dst = program.tokens.iter().any(|t| {
                        matches!(t, Token::Write(..) | Token::WriteIf(..))
                    });
                    if touches_dst {
                        eax = None;
                        if u16::from(dst.low) < 16
                            && u16::from(dst.low) + u16::from(dst.width) > 8
                        {
                            ah = None;
                        }
                    }
                }
                if program.tokens.iter().any(|t| matches!(t, Token::WriteGpr(0, ..))) {
                    ah = None;
                    eax = None;
                }
                Reg0Hint { ah, eax }
            }
            _ => prev,
        },
    }
}

/// Length of an x87 escape instruction in the code stream.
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

/// Discover reachable sites and basic blocks within `code_base..code_base+code_len`.
/// `stop_at_interrupt(vector, ah, eax)` lets the caller stop discovery after
/// OS-specific terminating interrupts without embedding OS rules in `pil-cpu`.
pub fn discover(
    image: &Image,
    ram: &Ram,
    code_base: u32,
    code_len: usize,
    entry_ip: u32,
    stop_at_interrupt: impl Fn(u8, Option<u8>, Option<u32>) -> bool,
) -> DiscoveredCfg {
    let cs = image.segments[SegmentRegister::Cs.index()];
    let cs_base = cs.base;
    let ip_limit = cs.limit;
    let default_32 = cs.default_32();
    let code_base_u64 = u64::from(code_base);
    let code_end = code_base_u64 + code_len as u64;
    let mut sites: BTreeMap<u32, CompiledSite> = BTreeMap::new();
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    queue.push_back((entry_ip, Reg0Hint::default()));

    let mut scan_buf = [0u8; 15];
    while let Some((ip, hint)) = queue.pop_front() {
        if !visited.insert((ip, hint)) || ip > ip_limit {
            continue;
        }
        let Some(linear) = cs_base.checked_add(ip) else {
            continue;
        };
        let lin_u64 = u64::from(linear);
        if lin_u64 < code_base_u64 || lin_u64 >= code_end {
            continue;
        }
        let available = (code_end - lin_u64).min(15) as usize;
        let scan_len = read_code_bytes(ram, linear, available, &mut scan_buf);
        if scan_len == 0 {
            continue;
        }
        let scan = &scan_buf[..scan_len];
        if let Some(length) = x87_instruction_length(scan, default_32) {
            if let Some(next) = ip.checked_add(length as u32) {
                queue.push_back((next, hint));
            }
            continue;
        }
        let Ok(decoded) = image.decode(ram, ip) else {
            continue;
        };
        let Some(end_linear) = lin_u64.checked_add(u64::from(decoded.length)) else {
            continue;
        };
        if end_linear > code_end || (decoded.length as usize) > scan_len {
            continue;
        }
        let bytes = &scan[..decoded.length as usize];
        let next_ip = ip.wrapping_add(decoded.length);
        match decoded.operation {
            Operation::Halt => continue,
            Operation::Interrupt { vector, next, .. } => {
                if !stop_at_interrupt(vector, hint.ah, hint.eax) {
                    queue.push_back((next, Reg0Hint::default()));
                }
                continue;
            }
            Operation::Input { next }
            | Operation::Output { next }
            | Operation::Cpuid { next }
            | Operation::Rdtsc { next }
            | Operation::Rdmsr { next }
            | Operation::Wrmsr { next } => {
                queue.push_back((next, Reg0Hint::default()));
                continue;
            }
            Operation::Pil { .. } => {}
        }
        let next_hint = updated_reg0(&decoded, bytes, default_32, hint);
        if super::engine::answered_by_loop(bytes) {
            queue.push_back((next_ip, next_hint));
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
        if !is_compilable_in(program, image.real_mode) {
            if !decoded.label.starts_with("RETF")
                && !decoded.label.starts_with("IRET")
                && !decoded.label.starts_with("JMP ")
            {
                queue.push_back((flow.next_eip, next_hint));
            }
            continue;
        }
        let terminator = classify_terminator(&decoded.label, program, flow);
        match terminator {
            Terminator::Fallthrough => queue.push_back((flow.next_eip, next_hint)),
            Terminator::ConditionalBranch(t) => {
                queue.push_back((t, next_hint));
                queue.push_back((flow.next_eip, next_hint));
            }
            Terminator::UnconditionalJump(t) => queue.push_back((t, next_hint)),
            Terminator::Call(target) => {
                if let Some(t) = target {
                    queue.push_back((t, next_hint));
                }
                queue.push_back((flow.next_eip, Reg0Hint::default()));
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

    let mut code_mask = vec![0u8; code_len];
    for site in sites.values() {
        let Some(linear) = cs_base.checked_add(site.ip) else {
            continue;
        };
        let off = (u64::from(linear) - code_base_u64) as usize;
        for b in off..(off + site.length as usize).min(code_len) {
            code_mask[b] = 1;
        }
    }
    for &leader in blocks.keys() {
        if let Some(linear) = cs_base.checked_add(leader) {
            let off = (u64::from(linear) - code_base_u64) as usize;
            if off < code_len && code_mask[off] != 0 {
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

fn emit_site_body(
    out: &mut String,
    site: &CompiledSite,
    idx_in_block: usize,
    is_last: bool,
) {
    let p = &site.program;
    let inst_ip = site.ip;
    let mem_seg = static_segment(site.address);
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
    let has_src_write = p
        .tokens
        .iter()
        .any(|t| matches!(t, Token::WriteSource(..) | Token::WriteSourceIf(..)));
    let has_flag_write = p
        .tokens
        .iter()
        .any(|t| matches!(t, Token::Flag(..) | Token::FlagIf(..) | Token::UndefFlag(..)));
    let has_branch = p.tokens.iter().any(|t| matches!(t, Token::BranchIf(..)));

    writeln!(out, "{{").unwrap();
    if has_stores {
        writeln!(out, "let mut modified: bool = false;").unwrap();
    }
    if has_dst_write {
        writeln!(out, "let mut pending_dst: Option<u64> = None;").unwrap();
    }
    if has_src_write {
        writeln!(out, "let mut pending_src: Option<u64> = None;").unwrap();
    }
    if has_flag_write {
        writeln!(
            out,
            "let mut pending_flags: u32 = flags;\nlet mut pending_undef: u32 = undef;"
        )
        .unwrap();
    }
    if has_branch {
        writeln!(out, "let mut next_ip: u32 = {}u32;", site.flow.next_eip).unwrap();
    }

    let mut staged_stores: Vec<(u8, String, String, u8, Option<String>)> = Vec::new();
    let mut gpr_commits = String::new();
    let mut carry_skip = 0usize;

    for (index, t) in p.tokens.iter().enumerate() {
        if carry_skip > 0 {
            carry_skip -= 1;
            continue;
        }
        if let Some(code) = crate::rust_codegen::carry_window(p, index) {
            out.push_str(&code);
            carry_skip = 3;
            continue;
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
            }
            Token::ReadGpr(o, reg, w) => {
                writeln!(out, "let v{o}: u64 = (r{reg} as u64) & {}u64;", mask(w)).unwrap();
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
            Token::ReadSegment(o, seg) => {
                writeln!(out, "let v{o}: u64 = selectors[{seg}] as u64;").unwrap();
            }
            Token::ReadFlag(o, f) => {
                writeln!(out, "let v{o}: u64 = ((flags >> {}) & 1) as u64;", f.bit()).unwrap();
            }
            Token::ReadFlags(o) => {
                writeln!(out, "let v{o}: u64 = flags as u64;").unwrap();
            }
            Token::ReadIp(o, next, w) => {
                let v = if next { site.flow.next_eip } else { inst_ip };
                writeln!(out, "let v{o}: u64 = ({v}u64) & {}u64;", mask(w)).unwrap();
            }
            Token::ReadDisp(o, w) => {
                let v = (site.flow.displacement as u32 as u64) & mask(w);
                writeln!(out, "let v{o}: u64 = {v}u64;").unwrap();
            }
            Token::ReadAddress(o) => {
                writeln!(
                    out,
                    "let v{o}: u64 = {};",
                    emit_effective_offset(site.address)
                )
                .unwrap();
            }
            Token::Const(o, val) => {
                writeln!(out, "let v{o}: u64 = {}u64;", val.bits).unwrap();
            }
            Token::Extend(o, a, w) | Token::Truncate(o, a, w) => {
                writeln!(out, "let v{o}: u64 = v{a} & {}u64;", mask(w)).unwrap();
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
            }
            Token::Less(o, a, b) => {
                writeln!(out, "let v{o}: u64 = u64::from(v{a} < v{b});").unwrap();
            }
            Token::Not(o, a) => {
                writeln!(out, "let v{o}: u64 = (!v{a}) & {}u64;", mask(p.widths[o])).unwrap();
            }
            Token::Bit(o, a, bit) => {
                writeln!(out, "let v{o}: u64 = (v{a} >> {bit}) & 1;").unwrap();
            }
            Token::Zero(o, a) => {
                writeln!(out, "let v{o}: u64 = u64::from(v{a} == 0);").unwrap();
            }
            Token::Parity(o, a) => {
                writeln!(
                    out,
                    "let v{o}: u64 = u64::from((v{a} as u8).count_ones() & 1 == 0);"
                )
                .unwrap();
            }
            Token::Select(o, c, a, b) => {
                writeln!(
                    out,
                    "let v{o}: u64 = if v{c} != 0 {{ v{a} }} else {{ v{b} }};"
                )
                .unwrap();
            }
            Token::Write(a) => {
                writeln!(out, "pending_dst = Some(v{a});").unwrap();
            }
            Token::WriteIf(a, c) => {
                writeln!(out, "if v{c} != 0 {{ pending_dst = Some(v{a}); }}").unwrap();
            }
            Token::WriteSource(a) => {
                writeln!(out, "pending_src = Some(v{a});").unwrap();
            }
            Token::WriteSourceIf(a, c) => {
                writeln!(out, "if v{c} != 0 {{ pending_src = Some(v{a}); }}").unwrap();
            }
            Token::Flag(f, a) => {
                let m = 1u32 << f.bit();
                writeln!(
                    out,
                    "pending_undef &= !{m}u32; pending_flags = (pending_flags & !{m}u32) | ((v{a} as u32) << {});",
                    f.bit()
                )
                .unwrap();
            }
            Token::FlagIf(f, a, d, c) => {
                let m = 1u32 << f.bit();
                writeln!(
                    out,
                    "if v{c} != 0 {{ pending_flags &= !{m}u32; if v{d} != 0 {{ pending_flags |= (v{a} as u32) << {}; pending_undef &= !{m}u32; }} else {{ pending_undef |= {m}u32; }} }}",
                    f.bit()
                )
                .unwrap();
            }
            Token::UndefFlag(f) => {
                let m = 1u32 << f.bit();
                writeln!(
                    out,
                    "pending_flags &= !{m}u32; pending_undef |= {m}u32;"
                )
                .unwrap();
            }
            Token::Load(o, a, w) => {
                let bytes = w.bytes();
                writeln!(
                    out,
                    "let mut tmp_{o}: u32 = 0;\nif fast_read(host, &seg_bases, &seg_limits, seg_fast_mask, ram_ptr, ram_fast_limit, {mem_seg}u8, v{a} as u32, {bytes}u8, {inst_ip}u32, &mut tmp_{o}) < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}\nlet v{o}: u64 = tmp_{o} as u64;"
                )
                .unwrap();
            }
            Token::LoadSegment(o, a, w, seg) => {
                let bytes = w.bytes();
                writeln!(
                    out,
                    "let mut tmp_{o}: u32 = 0;\nif fast_read(host, &seg_bases, &seg_limits, seg_fast_mask, ram_ptr, ram_fast_limit, {seg}u8, v{a} as u32, {bytes}u8, {inst_ip}u32, &mut tmp_{o}) < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}\nlet v{o}: u64 = tmp_{o} as u64;"
                )
                .unwrap();
            }
            Token::CheckSegment(seg, a, bytes) => {
                writeln!(
                    out,
                    "if fast_check_span(host, &seg_limits, seg_fast_mask, {seg}u8, v{a}, {bytes}u32, {inst_ip}u32) < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}"
                )
                .unwrap();
            }
            Token::CheckWriteSegment(seg, a, w) => {
                let bytes = w.bytes();
                writeln!(
                    out,
                    "if fast_check_write(host, &seg_bases, &seg_limits, seg_fast_mask, ram_fast_limit, {seg}u8, v{a} as u32, {bytes}u8, {inst_ip}u32) < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}"
                )
                .unwrap();
            }
            Token::Store(a, v, w) => {
                let bytes = w.bytes();
                writeln!(
                    out,
                    "let store_addr_{index}: u32 = v{a} as u32;\nlet store_val_{index}: u32 = v{v} as u32;\nif fast_check_write(host, &seg_bases, &seg_limits, seg_fast_mask, ram_fast_limit, {mem_seg}u8, store_addr_{index}, {bytes}u8, {inst_ip}u32) < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}"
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
                    "let store_cond_{index}: bool = v{c} != 0;\nlet store_addr_{index}: u32 = v{a} as u32;\nlet store_val_{index}: u32 = v{v} as u32;\nif store_cond_{index} && fast_check_write(host, &seg_bases, &seg_limits, seg_fast_mask, ram_fast_limit, {mem_seg}u8, store_addr_{index}, {bytes}u8, {inst_ip}u32) < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}"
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
                    "let store_addr_{index}: u32 = v{a} as u32;\nlet store_val_{index}: u32 = v{v} as u32;\nif fast_check_write(host, &seg_bases, &seg_limits, seg_fast_mask, ram_fast_limit, {seg}u8, store_addr_{index}, {bytes}u8, {inst_ip}u32) < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}"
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
                writeln!(
                    out,
                    "if v{c} != 0 {{ if (v{a} as u32) > code_limit {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 1; break 'dispatch; }} next_ip = v{a} as u32; }}"
                )
                .unwrap();
            }
            Token::Retire => {
                if has_dst_write
                    && has_src_write
                    && site.dst.register == site.src.register
                    && ((mask(p.operand_width) << site.dst.low)
                        & (mask(p.source_width) << site.src.low))
                        != 0
                {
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
                        "let rc = fast_write(host, &seg_bases, &seg_limits, seg_fast_mask, ram_ptr, watch_ptr, ram_fast_limit, code_start, code_end, {seg}u8, {addr}, {bytes}u8, {val}, {inst_ip}u32);\nif rc < 0 {{ ip = {inst_ip}u32; steps += {idx_in_block}u32; (*ctx).exit_kind = 3; (*ctx).fault_eip = {inst_ip}u32; break 'dispatch; }}\nmodified |= rc == 1;"
                    );
                    if let Some(c) = cond {
                        writeln!(out, "if {c} {{\n{call}\n}}").unwrap();
                    } else {
                        writeln!(out, "{call}").unwrap();
                    }
                }
                if has_dst_write {
                    let m = mask(p.operand_width) << site.dst.low;
                    writeln!(
                        out,
                        "if let Some(value) = pending_dst {{ r{} = (((r{} as u64) & !{m}u64) | ((value << {}) & {m}u64)) as u32; }}",
                        site.dst.register, site.dst.register, site.dst.low
                    )
                    .unwrap();
                }
                if has_src_write {
                    let m = mask(p.source_width) << site.src.low;
                    writeln!(
                        out,
                        "if let Some(value) = pending_src {{ r{} = (((r{} as u64) & !{m}u64) | ((value << {}) & {m}u64)) as u32; }}",
                        site.src.register, site.src.register, site.src.low
                    )
                    .unwrap();
                }
                if !gpr_commits.is_empty() {
                    out.push_str(&gpr_commits);
                }
                if has_flag_write {
                    writeln!(out, "flags = pending_flags;\nundef = pending_undef;").unwrap();
                }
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
            _ => unreachable!("is_compilable filtered all unsupported tokens"),
        }
    }
    writeln!(out, "}}").unwrap();
}

/// Render a complete Rust source module implementing `run_compiled` and linking `dine`.
pub fn emit_application_rust(cfg: &DiscoveredCfg, img_include: &str, name: &str) -> String {
    let mut out = String::new();
    writeln!(
        out,
        "// Generated PIL-lowered Rust blocks; OS, memory, and fallback services stay in the shared library.\n\
         use std::ffi::{{c_char, c_void, CString}};\n\
         #[repr(C)]\n\
         pub struct DinePilCtx {{\n\
             pub regs: [u32; 8],\n\
             pub eflags: u32,\n\
             pub undefined: u32,\n\
             pub eip: u32,\n\
             pub selectors: [u16; 6],\n\
             pub seg_bases: [u32; 6],\n\
             pub seg_limits: [u32; 6],\n\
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
             fn pil_run_application_v1(data: *const u8, len: usize, name: *const c_char, argc: usize, argv: *const *const c_char, entry: unsafe extern \"C\" fn(*mut DinePilCtx, u32)) -> i32;\n\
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
         unsafe fn fast_read(host: *mut c_void, seg_bases: &[u32; 6], seg_limits: &[u32; 6], seg_fast_mask: u8, ram_ptr: *mut u8, ram_fast_limit: u32, seg: u8, offset: u32, bytes: u8, eip: u32, out: *mut u32) -> i32 {{\n\
             if seg < 6 && (seg_fast_mask & (1u8 << seg)) != 0 {{\n\
                 let limit = seg_limits[seg as usize];\n\
                 if bytes > 0 && offset <= limit && limit - offset >= (bytes as u32) - 1 {{\n\
                     if let Some(end) = seg_bases[seg as usize].checked_add(offset).and_then(|l| l.checked_add(bytes as u32)) {{\n\
                         if end <= ram_fast_limit {{\n\
                             let p = ram_ptr.add((end - bytes as u32) as usize);\n\
                             *out = match bytes {{\n\
                                 1 => *p as u32,\n\
                                 2 => (p as *const u16).read_unaligned().to_le() as u32,\n\
                                 4 => (p as *const u32).read_unaligned().to_le(),\n\
                                 _ => return slow_read(host, seg, offset, bytes, eip, out),\n\
                             }};\n\
                             return 0;\n\
                         }}\n\
                     }}\n\
                 }}\n\
             }}\n\
             slow_read(host, seg, offset, bytes, eip, out)\n\
         }}\n\
         #[inline(always)]\n\
         #[allow(dead_code)]\n\
         unsafe fn fast_check_write(host: *mut c_void, seg_bases: &[u32; 6], seg_limits: &[u32; 6], seg_fast_mask: u8, ram_fast_limit: u32, seg: u8, offset: u32, bytes: u8, eip: u32) -> i32 {{\n\
             if seg < 6 && (seg_fast_mask & (1u8 << seg)) != 0 {{\n\
                 let limit = seg_limits[seg as usize];\n\
                 if bytes > 0 && offset <= limit && limit - offset >= (bytes as u32) - 1 {{\n\
                     if let Some(end) = seg_bases[seg as usize].checked_add(offset).and_then(|l| l.checked_add(bytes as u32)) {{\n\
                         if end <= ram_fast_limit {{\n\
                             return 0;\n\
                         }}\n\
                     }}\n\
                 }}\n\
             }}\n\
             slow_check_write(host, seg, offset, bytes, eip)\n\
         }}\n\
         #[inline(always)]\n\
         #[allow(dead_code)]\n\
         unsafe fn fast_write(host: *mut c_void, seg_bases: &[u32; 6], seg_limits: &[u32; 6], seg_fast_mask: u8, ram_ptr: *mut u8, watch_ptr: *mut u64, ram_fast_limit: u32, code_start: u32, code_end: u32, seg: u8, offset: u32, bytes: u8, value: u32, eip: u32) -> i32 {{\n\
             if seg < 6 && (seg_fast_mask & (1u8 << seg)) != 0 {{\n\
                 let limit = seg_limits[seg as usize];\n\
                 if bytes > 0 && offset <= limit && limit - offset >= (bytes as u32) - 1 {{\n\
                     if let Some(end) = seg_bases[seg as usize].checked_add(offset).and_then(|l| l.checked_add(bytes as u32)) {{\n\
                         let lin = end - bytes as u32;\n\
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
                 }}\n\
             }}\n\
             slow_write(host, seg, offset, bytes, value, eip)\n\
         }}\n\
         #[inline(always)]\n\
         #[allow(dead_code)]\n\
         unsafe fn fast_check_span(host: *mut c_void, seg_limits: &[u32; 6], seg_fast_mask: u8, seg: u8, offset: u64, bytes: u32, eip: u32) -> i32 {{\n\
             if seg < 6 && (seg_fast_mask & (1u8 << seg)) != 0 {{\n\
                 let limit = seg_limits[seg as usize] as u64;\n\
                 if bytes > 0 && offset <= limit && limit - offset >= (bytes as u64) - 1 {{\n\
                     return 0;\n\
                 }}\n\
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
             let seg_limits = (*ctx).seg_limits;\n\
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

    for (&block_ip, seq) in &cfg.blocks {
        let k = seq.len();
        writeln!(
            out,
            "{block_ip}u32 => {{\n\
             if steps + {k}u32 > budget {{ (*ctx).exit_kind = 0; break 'dispatch; }}"
        )
        .unwrap();
        for (idx, &site_ip) in seq.iter().enumerate() {
            let site = &cfg.sites[&site_ip];
            emit_site_body(&mut out, site, idx, idx + 1 == k);
        }
        writeln!(out, "steps += {k}u32;\n}}").unwrap();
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
             let args: Vec<CString> = std::env::args().map(|arg| CString::new(arg).expect(\"argument contains NUL\")).collect();\n\
             let argv: Vec<*const c_char> = args.iter().map(|s| s.as_ptr()).collect();\n\
             let status = unsafe {{\n\
                 pil_run_application_v1(data.as_ptr(), data.len(), name.as_ptr(), argv.len(), argv.as_ptr(), run_compiled)\n\
             }};\n\
             std::process::exit(if status < 0 {{ 1 }} else {{ status }});\n\
         }}"
    )
    .unwrap();

    out
}
