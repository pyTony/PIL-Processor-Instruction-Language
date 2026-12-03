//! Z80 architectural specification for `pil-ir`, register views, and `.pil` catalog.
use pil_ir::{FlagSpec, IsaSpec, RegView, R};

// Z80 F register bit positions (S Z Y H X P/V N C).
pub const BIT_CF: u8 = 0;
pub const BIT_NF: u8 = 1;
pub const BIT_PF: u8 = 2;
pub const BIT_XF: u8 = 3;
pub const BIT_HF: u8 = 4;
pub const BIT_YF: u8 = 5;
pub const BIT_ZF: u8 = 6;
pub const BIT_SF: u8 = 7;

pub const FLAG_CF: u8 = 1 << BIT_CF;
pub const FLAG_NF: u8 = 1 << BIT_NF;
pub const FLAG_PF: u8 = 1 << BIT_PF;
pub const FLAG_XF: u8 = 1 << BIT_XF;
pub const FLAG_HF: u8 = 1 << BIT_HF;
pub const FLAG_YF: u8 = 1 << BIT_YF;
pub const FLAG_ZF: u8 = 1 << BIT_ZF;
pub const FLAG_SF: u8 = 1 << BIT_SF;

pub const Z80_FLAGS: &[FlagSpec] = &[
    FlagSpec { name: "CF", bit: BIT_CF, required: true },
    FlagSpec { name: "NF", bit: BIT_NF, required: true },
    FlagSpec { name: "PF", bit: BIT_PF, required: true },
    FlagSpec { name: "XF", bit: BIT_XF, required: true },
    FlagSpec { name: "HF", bit: BIT_HF, required: true },
    FlagSpec { name: "YF", bit: BIT_YF, required: true },
    FlagSpec { name: "ZF", bit: BIT_ZF, required: true },
    FlagSpec { name: "SF", bit: BIT_SF, required: true },
];

pub const Z80_ISA: IsaSpec = IsaSpec {
    name: "z80",
    reg_count: 16,
    reg_bits: 16,
    pc_bits: 16,
    addr_bits: 16,
    allowed_operand_widths: &[8, 16],
    flags: Z80_FLAGS,
};

const _: () = assert!(Z80_ISA.required_flags_mask() == 0xff);

// 16-bit register storage slots inside `Z80Cpu::regs`.
pub const SLOT_BC: usize = 0;
pub const SLOT_DE: usize = 1;
pub const SLOT_HL: usize = 2;
pub const SLOT_A: usize = 3;
pub const SLOT_IX: usize = 4;
pub const SLOT_IY: usize = 5;
pub const SLOT_SP: usize = 6;
pub const SLOT_BC_ALT: usize = 7;
pub const SLOT_DE_ALT: usize = 8;
pub const SLOT_HL_ALT: usize = 9;
pub const SLOT_AF_ALT: usize = 10;
pub const SLOT_IR: usize = 11;
pub const SLOT_WZ: usize = 12;
pub const SLOT_TMP0: usize = 13;
pub const SLOT_TMP1: usize = 14;
pub const SLOT_TMP2: usize = 15;

pub const VIEW_B: RegView = RegView::new(SLOT_BC, 8, 8);
pub const VIEW_C: RegView = RegView::new(SLOT_BC, 0, 8);
pub const VIEW_D: RegView = RegView::new(SLOT_DE, 8, 8);
pub const VIEW_E: RegView = RegView::new(SLOT_DE, 0, 8);
pub const VIEW_H: RegView = RegView::new(SLOT_HL, 8, 8);
pub const VIEW_L: RegView = RegView::new(SLOT_HL, 0, 8);
pub const VIEW_A: RegView = RegView::new(SLOT_A, 0, 8);
pub const VIEW_IXH: RegView = RegView::new(SLOT_IX, 8, 8);
pub const VIEW_IXL: RegView = RegView::new(SLOT_IX, 0, 8);
pub const VIEW_IYH: RegView = RegView::new(SLOT_IY, 8, 8);
pub const VIEW_IYL: RegView = RegView::new(SLOT_IY, 0, 8);
pub const VIEW_I: RegView = RegView::new(SLOT_IR, 8, 8);
pub const VIEW_R: RegView = RegView::new(SLOT_IR, 0, 8);
pub const VIEW_WZH: RegView = RegView::new(SLOT_WZ, 8, 8);
pub const VIEW_TMP0_8: RegView = RegView::new(SLOT_TMP0, 0, 8);
pub const VIEW_TMP1_8: RegView = RegView::new(SLOT_TMP1, 0, 8);
pub const VIEW_TMP2_8: RegView = RegView::new(SLOT_TMP2, 0, 8);

pub const VIEW_BC: RegView = RegView::new(SLOT_BC, 0, 16);
pub const VIEW_DE: RegView = RegView::new(SLOT_DE, 0, 16);
pub const VIEW_HL: RegView = RegView::new(SLOT_HL, 0, 16);
pub const VIEW_IX: RegView = RegView::new(SLOT_IX, 0, 16);
pub const VIEW_IY: RegView = RegView::new(SLOT_IY, 0, 16);
pub const VIEW_SP: RegView = RegView::new(SLOT_SP, 0, 16);
pub const VIEW_TMP0_16: RegView = RegView::new(SLOT_TMP0, 0, 16);
pub const VIEW_TMP1_16: RegView = RegView::new(SLOT_TMP1, 0, 16);

pub fn description(name: &str) -> R<String> {
    if let Some(bit_s) = name.strip_prefix("bit") {
        if let Ok(bit) = bit_s.parse::<u8>() {
            if bit < 8 {
                return Ok(include_str!("../../../isa/z80/bit.pil").replace("$BIT", &bit.to_string()));
            }
        }
    }
    if let Some(bit_s) = name.strip_prefix("res") {
        if let Ok(bit) = bit_s.parse::<u8>() {
            if bit < 8 {
                let mask = (!(1u8 << bit)) as u8;
                return Ok(include_str!("../../../isa/z80/res.pil").replace("$MASK", &mask.to_string()));
            }
        }
    }
    if let Some(bit_s) = name.strip_prefix("set") {
        if let Ok(bit) = bit_s.parse::<u8>() {
            if bit < 8 {
                let mask = 1u8 << bit;
                return Ok(include_str!("../../../isa/z80/set.pil").replace("$MASK", &mask.to_string()));
            }
        }
    }
    let text = match name {
        "add8" => Some(include_str!("../../../isa/z80/add8.pil")),
        "adc8" => Some(include_str!("../../../isa/z80/adc8.pil")),
        "sub8" => Some(include_str!("../../../isa/z80/sub8.pil")),
        "sbc8" => Some(include_str!("../../../isa/z80/sbc8.pil")),
        "cp8" => Some(include_str!("../../../isa/z80/cp8.pil")),
        "and8" => Some(include_str!("../../../isa/z80/and8.pil")),
        "xor8" => Some(include_str!("../../../isa/z80/xor8.pil")),
        "or8" => Some(include_str!("../../../isa/z80/or8.pil")),
        "inc8" => Some(include_str!("../../../isa/z80/inc8.pil")),
        "dec8" => Some(include_str!("../../../isa/z80/dec8.pil")),
        "neg" => Some(include_str!("../../../isa/z80/neg.pil")),
        "daa" => Some(include_str!("../../../isa/z80/daa.pil")),
        "cpl" => Some(include_str!("../../../isa/z80/cpl.pil")),
        "scf" => Some(include_str!("../../../isa/z80/scf.pil")),
        "ccf" => Some(include_str!("../../../isa/z80/ccf.pil")),
        "rlca" => Some(include_str!("../../../isa/z80/rlca.pil")),
        "rrca" => Some(include_str!("../../../isa/z80/rrca.pil")),
        "rla" => Some(include_str!("../../../isa/z80/rla.pil")),
        "rra" => Some(include_str!("../../../isa/z80/rra.pil")),
        "add16" => Some(include_str!("../../../isa/z80/add16.pil")),
        "adc16" => Some(include_str!("../../../isa/z80/adc16.pil")),
        "sbc16" => Some(include_str!("../../../isa/z80/sbc16.pil")),
        "rlc" => Some(include_str!("../../../isa/z80/rlc.pil")),
        "rrc" => Some(include_str!("../../../isa/z80/rrc.pil")),
        "rl" => Some(include_str!("../../../isa/z80/rl.pil")),
        "rr" => Some(include_str!("../../../isa/z80/rr.pil")),
        "sla" => Some(include_str!("../../../isa/z80/sla.pil")),
        "sra" => Some(include_str!("../../../isa/z80/sra.pil")),
        "sll" => Some(include_str!("../../../isa/z80/sll.pil")),
        "srl" => Some(include_str!("../../../isa/z80/srl.pil")),
        "rld" => Some(include_str!("../../../isa/z80/rld.pil")),
        "rrd" => Some(include_str!("../../../isa/z80/rrd.pil")),
        "in_flags" => Some(include_str!("../../../isa/z80/in_flags.pil")),
        "ld_a_ir" => Some(include_str!("../../../isa/z80/ld_a_ir.pil")),
        "ldi_flags" => Some(include_str!("../../../isa/z80/ldi_flags.pil")),
        "cpi_flags" => Some(include_str!("../../../isa/z80/cpi_flags.pil")),
        "nop" => Some(include_str!("../../../isa/z80/nop.pil")),
        _ => None,
    };
    text.map(str::to_owned)
        .ok_or_else(|| format!("unknown Z80 description: {name}"))
}
