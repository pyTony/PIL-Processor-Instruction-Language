//! Standalone ISA-agnostic PIL-to-Rust emitter.
use crate::{mask, Binary, Binding, CoreProgram, CoreToken, IsaSpec, Shift};

pub fn emit_rust(isa: &IsaSpec, p: &CoreProgram, fn_name: &str) -> String {
    let reg_mask = mask(isa.reg_bits);
    let pc_mask = isa.pc_mask();
    let addr_mask = isa.addr_mask();

    let register_commits: String = p
        .tokens
        .iter()
        .enumerate()
        .filter_map(|(index, t)| {
            if let CoreToken::WriteReg(reg, low, _, width) = *t {
                let m = (mask(width) << low) & reg_mask;
                Some(format!(
                    "regs[{reg}] = (((regs[{reg}] as u64) & !{m:#x}u64) | ((pending_reg_{index} << {low}) & {m:#x}u64)) as u32;\n"
                ))
            } else {
                None
            }
        })
        .collect();

    let stores = p
        .tokens
        .iter()
        .filter(|t| matches!(t, CoreToken::Store(..) | CoreToken::StoreIf(..)))
        .count()
        .max(1);
    let mut_if = |cond: bool| if cond { "mut " } else { "" };
    let has_stores = p
        .tokens
        .iter()
        .any(|t| matches!(t, CoreToken::Store(..) | CoreToken::StoreIf(..)));
    let has_pc = p
        .tokens
        .iter()
        .any(|t| matches!(t, CoreToken::BranchIf(..) | CoreToken::ResumeIf(..)));
    let has_resume = p
        .tokens
        .iter()
        .any(|t| matches!(t, CoreToken::ResumeIf(..)));
    let has_flags = p.tokens.iter().any(|t| {
        matches!(
            t,
            CoreToken::Flag(..) | CoreToken::FlagIf(..) | CoreToken::UndefFlag(..)
        )
    });
    let has_dst_uncond = p
        .tokens
        .iter()
        .any(|t| matches!(t, CoreToken::Write(..)));
    let has_dst_if = p
        .tokens
        .iter()
        .any(|t| matches!(t, CoreToken::WriteIf(..)));
    let has_src_uncond = p
        .tokens
        .iter()
        .any(|t| matches!(t, CoreToken::WriteSource(..)));
    let has_src_if = p
        .tokens
        .iter()
        .any(|t| matches!(t, CoreToken::WriteSourceIf(..)));
    let dst_decl = if has_dst_uncond {
        ""
    } else if has_dst_if {
        "\tlet mut pending_dst: Option<u64> = None;\n"
    } else {
        "\tlet pending_dst: Option<u64> = None;\n"
    };
    let src_decl = if has_src_uncond {
        ""
    } else if has_src_if {
        "\tlet mut pending_src: Option<u64> = None;\n"
    } else {
        "\tlet pending_src: Option<u64> = None;\n"
    };

    let mut out = String::new();
    out.push_str(&format!(
        "// Generated from validated PIL tokens for ISA `{}`.\n\
         #[allow(unused_variables)]\n\
         pub fn {fn_name}(\n\
         \tregs: &mut [u32],\n\
         \tflags: &mut u32,\n\
         \tundefined: &mut u32,\n\
         \tpc: &mut u32,\n\
         \tdst: (usize, u8),\n\
         \tsrc: (usize, u8),\n\
         \tnext_pc: u32,\n\
         \tdisp: i64,\n\
         \taddress: u32,\n\
         \tmem: &mut [u8],\n\
         ) -> Result<bool, &'static str> {{\n\
         \tif regs.len() < {} {{ return Err(\"register slice too small\"); }}\n\
         \tif dst.0 >= {} || src.0 >= {} || dst.1 as u16 + {}u16 > {} || src.1 as u16 + {}u16 > {} {{\n\
         \t\treturn Err(\"invalid register binding\");\n\
         \t}}\n\
         \tlet _ = (disp, address, &*mem);\n\
         \tlet {m_st}pending_stores: [Option<(u32, u8, u32)>; {stores}] = [None; {stores}];\n\
         \tlet {m_st}store_index: usize = 0;\n\
         \tlet {m_pc}pending_pc: u32 = next_pc & {pc_mask:#x}u32;\n\
         \tlet {m_res}pending_resume: bool = false;\n\
         \tlet {m_fl}pending_flags: u32 = *flags;\n\
         \tlet {m_fl}pending_undefined: u32 = *undefined;\n\
         {dst_decl}{src_decl}",
        isa.name,
        isa.reg_count,
        isa.reg_count,
        isa.reg_count,
        p.operand_width,
        isa.reg_bits,
        p.source_width,
        isa.reg_bits,
        m_st = mut_if(has_stores),
        m_pc = mut_if(has_pc),
        m_res = mut_if(has_resume),
        m_fl = mut_if(has_flags),
    ));

    for (index, t) in p.tokens.iter().enumerate() {
        let line = match *t {
            CoreToken::Const(o, x) => format!("let v{o}: u64 = {}u64;", x.bits),
            CoreToken::Read(o, b, w) => {
                let binding = match b {
                    Binding::Dst => "dst",
                    Binding::Src => "src",
                };
                format!(
                    "let v{o}: u64 = ((regs[{binding}.0] as u64) >> {binding}.1) & {:#x}u64;",
                    mask(w)
                )
            }
            CoreToken::ReadReg(o, reg, low, w) => {
                format!(
                    "let v{o}: u64 = ((regs[{reg}] as u64) >> {low}) & {:#x}u64;",
                    mask(w)
                )
            }
            CoreToken::ReadFlag(o, bit) => {
                format!("let v{o}: u64 = ((*flags >> {bit}) & 1) as u64;")
            }
            CoreToken::ReadFlags(o, w) => {
                format!("let v{o}: u64 = (*flags as u64) & {:#x}u64;", mask(w))
            }
            CoreToken::Extend(o, a, w) | CoreToken::Truncate(o, a, w) => {
                format!("let v{o}: u64 = v{a} & {:#x}u64;", mask(w))
            }
            CoreToken::SignExtend(o, a, w) => {
                let aw = p.widths[a];
                format!(
                    "let v{o}: u64 = (if v{a} & {:#x}u64 != 0 {{ v{a} | !{:#x}u64 }} else {{ v{a} }}) & {:#x}u64;",
                    1u64 << (aw - 1),
                    mask(aw),
                    mask(w)
                )
            }
            CoreToken::Binary(o, op, a, b) => {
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
                format!("let v{o}: u64 = ({expr}) & {:#x}u64;", mask(p.widths[o]))
            }
            CoreToken::Shift(o, kind, a, b) => {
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
                format!("let v{o}: u64 = ({expr}) & {:#x}u64;", mask(w))
            }
            CoreToken::Less(o, a, b) => {
                format!("let v{o}: u64 = u64::from(v{a} < v{b});")
            }
            CoreToken::Not(o, a) => {
                format!("let v{o}: u64 = (!v{a}) & {:#x}u64;", mask(p.widths[o]))
            }
            CoreToken::Bit(o, a, i) => {
                format!("let v{o}: u64 = (v{a} >> {i}) & 1;")
            }
            CoreToken::Zero(o, a) => {
                format!("let v{o}: u64 = u64::from(v{a} == 0);")
            }
            CoreToken::Parity(o, a) => {
                format!("let v{o}: u64 = u64::from((v{a} as u8).count_ones() % 2 == 0);")
            }
            CoreToken::Select(o, c, a, b) => {
                format!("let v{o}: u64 = if v{c} != 0 {{ v{a} }} else {{ v{b} }};")
            }
            CoreToken::ReadPc(o, next, w) => {
                let src = if next { "next_pc" } else { "*pc" };
                format!(
                    "let v{o}: u64 = ((({src}) & {pc_mask:#x}u32) as u64) & {:#x}u64;",
                    mask(w)
                )
            }
            CoreToken::ReadDisp(o, w) => {
                format!("let v{o}: u64 = (disp as u64) & {:#x}u64;", mask(w))
            }
            CoreToken::ReadAddress(o, w) => {
                format!(
                    "let v{o}: u64 = ((address & {addr_mask:#x}u32) as u64) & {:#x}u64;",
                    mask(w)
                )
            }
            CoreToken::Load(o, a, w) => {
                let bytes = w / 8;
                format!(
                    "let v{o}: u64 = {{ \
                     if mem.is_empty() {{ return Err(\"memory required\"); }} \
                     let base = (v{a} as u32) & {addr_mask:#x}u32; \
                     let mut acc = 0u64; \
                     for i in 0..{bytes}u32 {{ \
                     let idx = ((base.wrapping_add(i) & {addr_mask:#x}u32) as usize) % mem.len(); \
                     acc |= (mem[idx] as u64) << (8 * i); \
                     }} \
                     acc \
                     }};"
                )
            }
            CoreToken::Store(a, v, w) => {
                let bytes = w / 8;
                format!(
                    "pending_stores[store_index] = Some(((v{a} as u32) & {addr_mask:#x}u32, {bytes}, v{v} as u32)); \
                     store_index += 1;"
                )
            }
            CoreToken::StoreIf(a, v, c, w) => {
                let bytes = w / 8;
                format!(
                    "if v{c} != 0 {{ \
                     pending_stores[store_index] = Some(((v{a} as u32) & {addr_mask:#x}u32, {bytes}, v{v} as u32)); \
                     store_index += 1; \
                     }}"
                )
            }
            CoreToken::BranchIf(a, c) => {
                format!("if v{c} != 0 {{ pending_pc = (v{a} as u32) & {pc_mask:#x}u32; }}")
            }
            CoreToken::ResumeIf(c) => {
                format!("if v{c} != 0 {{ pending_pc = *pc & {pc_mask:#x}u32; pending_resume = true; }}")
            }
            CoreToken::Write(a) => format!("let pending_dst = Some(v{a});"),
            CoreToken::WriteIf(a, c) => format!("if v{c} != 0 {{ pending_dst = Some(v{a}); }}"),
            CoreToken::WriteSource(a) => format!("let pending_src = Some(v{a});"),
            CoreToken::WriteSourceIf(a, c) => {
                format!("if v{c} != 0 {{ pending_src = Some(v{a}); }}")
            }
            CoreToken::WriteReg(_, _, a, _) => format!("let pending_reg_{index} = v{a};"),
            CoreToken::Flag(bit, a) => {
                let m = 1u32 << bit;
                format!(
                    "pending_undefined &= !{m:#x}u32; \
                     pending_flags = (pending_flags & !{m:#x}u32) | ((v{a} as u32) << {bit});"
                )
            }
            CoreToken::FlagIf(bit, a, d, c) => {
                let m = 1u32 << bit;
                format!(
                    "if v{c} != 0 {{ \
                     pending_flags &= !{m:#x}u32; \
                     if v{d} != 0 {{ pending_flags |= (v{a} as u32) << {bit}; pending_undefined &= !{m:#x}u32; }} \
                     else {{ pending_undefined |= {m:#x}u32; }} \
                     }}"
                )
            }
            CoreToken::PreserveFlags(m) => {
                format!("// Preserve flag mask {m:#x}.")
            }
            CoreToken::UndefFlag(bit) => {
                let m = 1u32 << bit;
                format!("pending_flags &= !{m:#x}u32; pending_undefined |= {m:#x}u32;")
            }
            CoreToken::Retire => {
                let dst_mask = mask(p.operand_width);
                let src_mask = mask(p.source_width);
                format!(
                    "if let (Some(a), Some(b)) = (pending_dst, pending_src) {{\n\
                     \t\tlet overlap = ({dst_mask:#x}u64 << dst.1) & ({src_mask:#x}u64 << src.1);\n\
                     \t\tif dst.0 == src.0 && ((a << dst.1) ^ (b << src.1)) & overlap != 0 {{\n\
                     \t\t\treturn Err(\"invalid conflicting bindings\");\n\
                     \t\t}}\n\
                     \t}}\n\
                     \tfor (at, bytes, val) in pending_stores[..store_index].iter().flatten() {{\n\
                     \t\tif mem.is_empty() {{ return Err(\"memory required\"); }}\n\
                     \t\tfor i in 0..u32::from(*bytes) {{\n\
                     \t\t\tlet idx = ((at.wrapping_add(i) & {addr_mask:#x}u32) as usize) % mem.len();\n\
                     \t\t\tmem[idx] = ((val >> (8 * i)) & 0xff) as u8;\n\
                     \t\t}}\n\
                     \t}}\n\
                     \tif let Some(v) = pending_dst {{\n\
                     \t\tlet m = ({dst_mask:#x}u64 << dst.1) & {reg_mask:#x}u64;\n\
                     \t\tregs[dst.0] = (((regs[dst.0] as u64) & !m) | ((v << dst.1) & m)) as u32;\n\
                     \t}}\n\
                     \tif let Some(v) = pending_src {{\n\
                     \t\tlet m = ({src_mask:#x}u64 << src.1) & {reg_mask:#x}u64;\n\
                     \t\tregs[src.0] = (((regs[src.0] as u64) & !m) | ((v << src.1) & m)) as u32;\n\
                     \t}}\n\
                     \t{register_commits}\
                     \t*flags = pending_flags;\n\
                     \t*undefined = pending_undefined;\n\
                     \t*pc = pending_pc;\n\
                     \tOk(pending_resume)"
                )
            }
        };
        out.push('\t');
        out.push_str(&line);
        out.push('\n');
    }

    out.push_str("}\n");
    out
}
