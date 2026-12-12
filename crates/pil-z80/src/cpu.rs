//! Z80 CPU model: pre-stage instruction decoder refactored from `z80-cpm`
//! (`z80sim.py`), delegating instruction semantics and flag updates to `pil-ir`
//! compiled from `isa/z80/*.pil`.
use std::sync::OnceLock;

use pil_ir::exec::CoreState;
use pil_ir::{CoreProgram, RegView};

use crate::bus::Z80Bus;
use crate::isa::*;

/// CPU instruction-set model selected by the emulator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CpuModel {
    #[default]
    Z80,
    Z180,
}

struct CompiledOps {
    add8: CoreProgram,
    adc8: CoreProgram,
    sub8: CoreProgram,
    sbc8: CoreProgram,
    cp8: CoreProgram,
    and8: CoreProgram,
    xor8: CoreProgram,
    or8: CoreProgram,
    inc8: CoreProgram,
    dec8: CoreProgram,
    neg: CoreProgram,
    daa: CoreProgram,
    cpl: CoreProgram,
    scf: CoreProgram,
    ccf: CoreProgram,
    rlca: CoreProgram,
    rrca: CoreProgram,
    rla: CoreProgram,
    rra: CoreProgram,
    add16: CoreProgram,
    adc16: CoreProgram,
    sbc16: CoreProgram,
    rlc: CoreProgram,
    rrc: CoreProgram,
    rl: CoreProgram,
    rr: CoreProgram,
    sla: CoreProgram,
    sra: CoreProgram,
    sll: CoreProgram,
    srl: CoreProgram,
    bit: [CoreProgram; 8],
    res: [CoreProgram; 8],
    set: [CoreProgram; 8],
    rld: CoreProgram,
    rrd: CoreProgram,
    in_flags: CoreProgram,
    ld_a_ir: CoreProgram,
    ldi_flags: CoreProgram,
    cpi_flags: CoreProgram,
    nop: CoreProgram,
}

fn compile_op(name: &str, w: u8) -> CoreProgram {
    let text = description(name).expect("embedded Z80 .pil description");
    pil_ir::compile(&Z80_ISA, &text, w)
        .unwrap_or_else(|e| panic!("valid Z80 .pil description ({name}): {e}"))
}

fn ops() -> &'static CompiledOps {
    static OPS: OnceLock<CompiledOps> = OnceLock::new();
    OPS.get_or_init(|| CompiledOps {
        add8: compile_op("add8", 8),
        adc8: compile_op("adc8", 8),
        sub8: compile_op("sub8", 8),
        sbc8: compile_op("sbc8", 8),
        cp8: compile_op("cp8", 8),
        and8: compile_op("and8", 8),
        xor8: compile_op("xor8", 8),
        or8: compile_op("or8", 8),
        inc8: compile_op("inc8", 8),
        dec8: compile_op("dec8", 8),
        neg: compile_op("neg", 8),
        daa: compile_op("daa", 8),
        cpl: compile_op("cpl", 8),
        scf: compile_op("scf", 8),
        ccf: compile_op("ccf", 8),
        rlca: compile_op("rlca", 8),
        rrca: compile_op("rrca", 8),
        rla: compile_op("rla", 8),
        rra: compile_op("rra", 8),
        add16: compile_op("add16", 16),
        adc16: compile_op("adc16", 16),
        sbc16: compile_op("sbc16", 16),
        rlc: compile_op("rlc", 8),
        rrc: compile_op("rrc", 8),
        rl: compile_op("rl", 8),
        rr: compile_op("rr", 8),
        sla: compile_op("sla", 8),
        sra: compile_op("sra", 8),
        sll: compile_op("sll", 8),
        srl: compile_op("srl", 8),
        bit: std::array::from_fn(|i| compile_op(&format!("bit{i}"), 8)),
        res: std::array::from_fn(|i| compile_op(&format!("res{i}"), 8)),
        set: std::array::from_fn(|i| compile_op(&format!("set{i}"), 8)),
        rld: compile_op("rld", 8),
        rrd: compile_op("rrd", 8),
        in_flags: compile_op("in_flags", 8),
        ld_a_ir: compile_op("ld_a_ir", 8),
        ldi_flags: compile_op("ldi_flags", 8),
        cpi_flags: compile_op("cpi_flags", 8),
        nop: compile_op("nop", 8),
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IndexReg {
    Ix,
    Iy,
}

#[derive(Clone, Debug)]
pub struct Z80Cpu {
    model: CpuModel,
    pub regs: [u32; 16],
    pub flags: u32,
    pub undefined_flags: u32,
    pub pc: u16,
    pub iff1: bool,
    pub iff2: bool,
    pub im: u8,
    pub halted: bool,
    pub irq: bool,
    pub irq_vector: u8,
    pub nmi: bool,
    pub ei_delay: bool,
    pub tstates: u64,
    /// First Z180-only ED instruction `(ed_pc, op)` seen while executing in Z80 mode.
    pub first_z180_op: Option<(u16, u8)>,
}

impl Default for Z80Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Z80Cpu {
    pub fn new() -> Self {
        Self::with_model(CpuModel::Z80)
    }

    /// Construct a CPU with the requested instruction-set model.
    pub fn with_model(model: CpuModel) -> Self {
        let _ = ops();
        let mut cpu = Self {
            model,
            regs: [0; 16],
            flags: 0xff,
            undefined_flags: 0,
            pc: 0,
            iff1: false,
            iff2: false,
            im: 0,
            halted: false,
            irq: false,
            irq_vector: 0xff,
            nmi: false,
            ei_delay: false,
            tstates: 0,
            first_z180_op: None,
        };
        cpu.reset();
        cpu
    }

    /// Return the currently selected instruction-set model.
    pub fn model(&self) -> CpuModel {
        self.model
    }

    /// Change the instruction-set model without resetting registers or counters.
    pub fn set_model(&mut self, model: CpuModel) {
        self.model = model;
        if model == CpuModel::Z180 {
            self.first_z180_op = None;
        }
    }

    /// Return whether an ED-prefixed second opcode byte is Z180-only (`IN0`/`OUT0`/`TST`/
    /// `MLT`/`TSTIO`/`SLP`/`OTIM*`/`OTDM*`), matching `z80sim.py::Z180_ONLY_ED`.
    pub fn is_z180_only_ed(op: u8) -> bool {
        let z = op & 7;
        (op < 0x40 && (z == 0 || z == 4 || (z == 1 && op != 0x31)))
            || matches!(
                op,
                0x4c | 0x5c | 0x6c | 0x7c | 0x64 | 0x74 | 0x76 | 0x83 | 0x8b | 0x93 | 0x9b
            )
    }

    /// Human-readable disassembly for a Z180-only ED opcode + optional immediate byte.
    pub fn z180_ed_mnemonic(op: u8, imm: u8) -> String {
        const REG8: [&str; 8] = ["B", "C", "D", "E", "H", "L", "(HL)", "A"];
        let x = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        if x == 0 && z == 0 {
            return if y == 6 {
                format!("IN0 ({imm:02X}h)")
            } else {
                format!("IN0 {},({imm:02X}h)", REG8[usize::from(y)])
            };
        }
        if x == 0 && z == 1 && y != 6 {
            return format!("OUT0 ({imm:02X}h),{}", REG8[usize::from(y)]);
        }
        if x == 0 && z == 4 {
            return format!("TST {}", REG8[usize::from(y)]);
        }
        match op {
            0x64 => format!("TST {imm:02X}h"),
            0x74 => format!("TSTIO {imm:02X}h"),
            0x4c => "MLT BC".to_string(),
            0x5c => "MLT DE".to_string(),
            0x6c => "MLT HL".to_string(),
            0x7c => "MLT SP".to_string(),
            0x76 => "SLP".to_string(),
            0x83 => "OTIM".to_string(),
            0x8b => "OTDM".to_string(),
            0x93 => "OTIMR".to_string(),
            0x9b => "OTDMR".to_string(),
            _ => format!("ED {op:02X}"),
        }
    }

    pub fn reset(&mut self) {
        self.regs = [0; 16];
        self.regs[SLOT_A] = 0xff;
        self.regs[SLOT_AF_ALT] = 0xffff;
        self.regs[SLOT_IX] = 0xffff;
        self.regs[SLOT_IY] = 0xffff;
        self.regs[SLOT_SP] = 0xffff;
        self.flags = 0xff;
        self.undefined_flags = 0;
        self.pc = 0;
        self.iff1 = false;
        self.iff2 = false;
        self.im = 0;
        self.halted = false;
        self.irq = false;
        self.irq_vector = 0xff;
        self.nmi = false;
        self.ei_delay = false;
        self.tstates = 0;
        self.first_z180_op = None;
    }

    // --- Register accessors ---

    #[inline]
    pub fn a(&self) -> u8 {
        self.regs[SLOT_A] as u8
    }
    #[inline]
    pub fn set_a(&mut self, v: u8) {
        self.regs[SLOT_A] = u32::from(v);
    }
    #[inline]
    pub fn f(&self) -> u8 {
        self.flags as u8
    }
    #[inline]
    pub fn set_f(&mut self, v: u8) {
        self.flags = u32::from(v);
    }
    #[inline]
    pub fn af(&self) -> u16 {
        (u16::from(self.a()) << 8) | u16::from(self.f())
    }
    #[inline]
    pub fn set_af(&mut self, v: u16) {
        self.set_a((v >> 8) as u8);
        self.set_f(v as u8);
    }
    #[inline]
    pub fn b(&self) -> u8 {
        (self.regs[SLOT_BC] >> 8) as u8
    }
    #[inline]
    pub fn set_b(&mut self, v: u8) {
        self.regs[SLOT_BC] = (self.regs[SLOT_BC] & 0x00ff) | (u32::from(v) << 8);
    }
    #[inline]
    pub fn c(&self) -> u8 {
        self.regs[SLOT_BC] as u8
    }
    #[inline]
    pub fn set_c(&mut self, v: u8) {
        self.regs[SLOT_BC] = (self.regs[SLOT_BC] & 0xff00) | u32::from(v);
    }
    #[inline]
    pub fn bc(&self) -> u16 {
        self.regs[SLOT_BC] as u16
    }
    #[inline]
    pub fn set_bc(&mut self, v: u16) {
        self.regs[SLOT_BC] = u32::from(v);
    }
    #[inline]
    pub fn d(&self) -> u8 {
        (self.regs[SLOT_DE] >> 8) as u8
    }
    #[inline]
    pub fn set_d(&mut self, v: u8) {
        self.regs[SLOT_DE] = (self.regs[SLOT_DE] & 0x00ff) | (u32::from(v) << 8);
    }
    #[inline]
    pub fn e(&self) -> u8 {
        self.regs[SLOT_DE] as u8
    }
    #[inline]
    pub fn set_e(&mut self, v: u8) {
        self.regs[SLOT_DE] = (self.regs[SLOT_DE] & 0xff00) | u32::from(v);
    }
    #[inline]
    pub fn de(&self) -> u16 {
        self.regs[SLOT_DE] as u16
    }
    #[inline]
    pub fn set_de(&mut self, v: u16) {
        self.regs[SLOT_DE] = u32::from(v);
    }
    #[inline]
    pub fn h(&self) -> u8 {
        (self.regs[SLOT_HL] >> 8) as u8
    }
    #[inline]
    pub fn l(&self) -> u8 {
        self.regs[SLOT_HL] as u8
    }
    #[inline]
    pub fn hl(&self) -> u16 {
        self.regs[SLOT_HL] as u16
    }
    #[inline]
    pub fn set_hl(&mut self, v: u16) {
        self.regs[SLOT_HL] = u32::from(v);
    }
    #[inline]
    pub fn ix(&self) -> u16 {
        self.regs[SLOT_IX] as u16
    }
    #[inline]
    pub fn set_ix(&mut self, v: u16) {
        self.regs[SLOT_IX] = u32::from(v);
    }
    #[inline]
    pub fn iy(&self) -> u16 {
        self.regs[SLOT_IY] as u16
    }
    #[inline]
    pub fn set_iy(&mut self, v: u16) {
        self.regs[SLOT_IY] = u32::from(v);
    }
    #[inline]
    pub fn sp(&self) -> u16 {
        self.regs[SLOT_SP] as u16
    }
    #[inline]
    pub fn set_sp(&mut self, v: u16) {
        self.regs[SLOT_SP] = u32::from(v);
    }
    #[inline]
    pub fn i(&self) -> u8 {
        (self.regs[SLOT_IR] >> 8) as u8
    }
    #[inline]
    pub fn set_i(&mut self, v: u8) {
        self.regs[SLOT_IR] = (self.regs[SLOT_IR] & 0x00ff) | (u32::from(v) << 8);
    }
    #[inline]
    pub fn r(&self) -> u8 {
        self.regs[SLOT_IR] as u8
    }
    #[inline]
    pub fn set_r(&mut self, v: u8) {
        self.regs[SLOT_IR] = (self.regs[SLOT_IR] & 0xff00) | u32::from(v);
    }
    #[inline]
    pub fn wz(&self) -> u16 {
        self.regs[SLOT_WZ] as u16
    }
    #[inline]
    pub fn set_wz(&mut self, v: u16) {
        self.regs[SLOT_WZ] = u32::from(v);
    }

    pub fn request_irq(&mut self, vector: u8) {
        self.irq = true;
        self.irq_vector = vector;
    }

    pub fn request_nmi(&mut self) {
        self.nmi = true;
    }

    // --- PIL execution helper ---

    #[inline]
    fn exec_pil(&mut self, prog: &CoreProgram, dst: RegView, src: RegView) {
        let mut pc_u32 = u32::from(self.pc);
        let mut state = CoreState {
            regs: &mut self.regs,
            flags: &mut self.flags,
            undefined_flags: &mut self.undefined_flags,
            pc: &mut pc_u32,
        };
        pil_ir::exec::execute(&Z80_ISA, prog, &mut state, dst, src, None, None, 0)
            .expect("validated Z80 PIL program");
    }

    // --- Bus / fetch helpers ---

    #[inline]
    fn rd16(&self, bus: &mut dyn Z80Bus, addr: u16) -> u16 {
        let lo = u16::from(bus.read(addr));
        let hi = u16::from(bus.read(addr.wrapping_add(1)));
        lo | (hi << 8)
    }

    #[inline]
    fn wr16(&self, bus: &mut dyn Z80Bus, addr: u16, v: u16) {
        bus.write(addr, v as u8);
        bus.write(addr.wrapping_add(1), (v >> 8) as u8);
    }

    #[inline]
    fn fetch(&mut self, bus: &mut dyn Z80Bus) -> u8 {
        let v = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    #[inline]
    fn fetch16(&mut self, bus: &mut dyn Z80Bus) -> u16 {
        let lo = u16::from(self.fetch(bus));
        let hi = u16::from(self.fetch(bus));
        lo | (hi << 8)
    }

    #[inline]
    fn inc_r(&mut self) {
        let rr = self.r();
        self.set_r((rr & 0x80) | ((rr.wrapping_add(1)) & 0x7f));
    }

    #[inline]
    fn fetch_op(&mut self, bus: &mut dyn Z80Bus) -> u8 {
        self.inc_r();
        self.fetch(bus)
    }

    #[inline]
    fn push(&mut self, bus: &mut dyn Z80Bus, v: u16) {
        let sp1 = self.sp().wrapping_sub(1);
        bus.write(sp1, (v >> 8) as u8);
        let sp2 = sp1.wrapping_sub(1);
        bus.write(sp2, v as u8);
        self.set_sp(sp2);
    }

    #[inline]
    fn pop(&mut self, bus: &mut dyn Z80Bus) -> u16 {
        let sp = self.sp();
        let lo = u16::from(bus.read(sp));
        let hi = u16::from(bus.read(sp.wrapping_add(1)));
        self.set_sp(sp.wrapping_add(2));
        lo | (hi << 8)
    }

    // --- Register mapping helpers ---

    #[inline]
    fn raw8(&self, n: u8) -> u8 {
        match n {
            0 => self.b(),
            1 => self.c(),
            2 => self.d(),
            3 => self.e(),
            4 => self.h(),
            5 => self.l(),
            7 => self.a(),
            _ => 0,
        }
    }

    #[inline]
    fn set_raw8(&mut self, n: u8, v: u8) {
        match n {
            0 => self.set_b(v),
            1 => self.set_c(v),
            2 => self.set_d(v),
            3 => self.set_e(v),
            4 => self.regs[SLOT_HL] = (self.regs[SLOT_HL] & 0x00ff) | (u32::from(v) << 8),
            5 => self.regs[SLOT_HL] = (self.regs[SLOT_HL] & 0xff00) | u32::from(v),
            7 => self.set_a(v),
            _ => {}
        }
    }

    #[inline]
    fn reg8_view(xy: Option<IndexReg>, n: u8) -> RegView {
        match (xy, n) {
            (_, 0) => VIEW_B,
            (_, 1) => VIEW_C,
            (_, 2) => VIEW_D,
            (_, 3) => VIEW_E,
            (None, 4) => VIEW_H,
            (None, 5) => VIEW_L,
            (Some(IndexReg::Ix), 4) => VIEW_IXH,
            (Some(IndexReg::Ix), 5) => VIEW_IXL,
            (Some(IndexReg::Iy), 4) => VIEW_IYH,
            (Some(IndexReg::Iy), 5) => VIEW_IYL,
            (_, 7) => VIEW_A,
            _ => VIEW_TMP0_8,
        }
    }

    #[inline]
    fn get8(&self, xy: Option<IndexReg>, n: u8) -> u8 {
        match (xy, n) {
            (Some(IndexReg::Ix), 4) => (self.ix() >> 8) as u8,
            (Some(IndexReg::Ix), 5) => self.ix() as u8,
            (Some(IndexReg::Iy), 4) => (self.iy() >> 8) as u8,
            (Some(IndexReg::Iy), 5) => self.iy() as u8,
            _ => self.raw8(n),
        }
    }

    #[inline]
    fn set8(&mut self, xy: Option<IndexReg>, n: u8, v: u8) {
        match (xy, n) {
            (Some(IndexReg::Ix), 4) => {
                self.regs[SLOT_IX] = (self.regs[SLOT_IX] & 0x00ff) | (u32::from(v) << 8);
            }
            (Some(IndexReg::Ix), 5) => {
                self.regs[SLOT_IX] = (self.regs[SLOT_IX] & 0xff00) | u32::from(v);
            }
            (Some(IndexReg::Iy), 4) => {
                self.regs[SLOT_IY] = (self.regs[SLOT_IY] & 0x00ff) | (u32::from(v) << 8);
            }
            (Some(IndexReg::Iy), 5) => {
                self.regs[SLOT_IY] = (self.regs[SLOT_IY] & 0xff00) | u32::from(v);
            }
            _ => self.set_raw8(n, v),
        }
    }

    #[inline]
    fn hl_view(xy: Option<IndexReg>) -> RegView {
        match xy {
            None => VIEW_HL,
            Some(IndexReg::Ix) => VIEW_IX,
            Some(IndexReg::Iy) => VIEW_IY,
        }
    }

    #[inline]
    fn get_hl(&self, xy: Option<IndexReg>) -> u16 {
        match xy {
            None => self.hl(),
            Some(IndexReg::Ix) => self.ix(),
            Some(IndexReg::Iy) => self.iy(),
        }
    }

    #[inline]
    fn set_hl_xy(&mut self, xy: Option<IndexReg>, v: u16) {
        match xy {
            None => self.set_hl(v),
            Some(IndexReg::Ix) => self.set_ix(v),
            Some(IndexReg::Iy) => self.set_iy(v),
        }
    }

    #[inline]
    fn rp_view(xy: Option<IndexReg>, p: u8) -> RegView {
        match p {
            0 => VIEW_BC,
            1 => VIEW_DE,
            2 => Self::hl_view(xy),
            _ => VIEW_SP,
        }
    }

    #[inline]
    fn get_rp(&self, xy: Option<IndexReg>, p: u8) -> u16 {
        match p {
            0 => self.bc(),
            1 => self.de(),
            2 => self.get_hl(xy),
            _ => self.sp(),
        }
    }

    #[inline]
    fn set_rp(&mut self, xy: Option<IndexReg>, p: u8, v: u16) {
        match p {
            0 => self.set_bc(v),
            1 => self.set_de(v),
            2 => self.set_hl_xy(xy, v),
            _ => self.set_sp(v),
        }
    }

    #[inline]
    fn addr_hl(&mut self, bus: &mut dyn Z80Bus, xy: Option<IndexReg>) -> u16 {
        match xy {
            None => self.hl(),
            Some(idx) => {
                let d = self.fetch(bus) as i8 as i16;
                let base = match idx {
                    IndexReg::Ix => self.ix(),
                    IndexReg::Iy => self.iy(),
                };
                let a = base.wrapping_add(d as u16);
                self.set_wz(a);
                a
            }
        }
    }

    #[inline]
    fn cond(&self, y: u8) -> bool {
        let mask = match y >> 1 {
            0 => FLAG_ZF,
            1 => FLAG_CF,
            2 => FLAG_PF,
            _ => FLAG_SF,
        };
        let set = (self.f() & mask) != 0;
        set == ((y & 1) != 0)
    }

    // --- ALU & shifts via PIL ---

    fn exec_alu(&mut self, y: u8, src: RegView) {
        let o = ops();
        let prog = match y {
            0 => &o.add8,
            1 => &o.adc8,
            2 => &o.sub8,
            3 => &o.sbc8,
            4 => &o.and8,
            5 => &o.xor8,
            6 => &o.or8,
            _ => &o.cp8,
        };
        self.exec_pil(prog, VIEW_A, src);
    }

    fn exec_shift(&mut self, y: u8, dst: RegView) {
        let o = ops();
        let prog = match y {
            0 => &o.rlc,
            1 => &o.rrc,
            2 => &o.rl,
            3 => &o.rr,
            4 => &o.sla,
            5 => &o.sra,
            6 => &o.sll,
            _ => &o.srl,
        };
        self.exec_pil(prog, dst, dst);
    }

    // --- Interrupts & step ---

    fn accept_irq(&mut self, bus: &mut dyn Z80Bus) -> u32 {
        self.irq = false;
        self.halted = false;
        self.iff1 = false;
        self.iff2 = false;
        self.inc_r();
        self.push(bus, self.pc);
        let t = if self.im == 2 {
            let vec_addr = (u16::from(self.i()) << 8) | u16::from(self.irq_vector & 0xfe);
            self.pc = self.rd16(bus, vec_addr);
            19
        } else if self.im == 0 && (self.irq_vector & 0xc7) == 0xc7 {
            self.pc = u16::from(self.irq_vector & 0x38);
            13
        } else {
            self.pc = 0x0038;
            13
        };
        self.set_wz(self.pc);
        self.tstates += u64::from(t);
        t
    }

    pub fn step(&mut self, bus: &mut dyn Z80Bus) -> u32 {
        let ei_block = self.ei_delay;
        self.ei_delay = false;

        if self.nmi {
            self.nmi = false;
            self.halted = false;
            self.iff2 = self.iff1;
            self.iff1 = false;
            self.inc_r();
            self.push(bus, self.pc);
            self.pc = 0x0066;
            self.set_wz(0x0066);
            self.tstates += 11;
            return 11;
        }

        if self.irq && self.iff1 && !ei_block {
            return self.accept_irq(bus);
        }

        if self.halted {
            self.inc_r();
            self.tstates += 4;
            return 4;
        }

        let mut xy: Option<IndexReg> = None;
        let mut t: u32 = 0;
        let mut op = self.fetch_op(bus);
        while op == 0xdd || op == 0xfd {
            xy = Some(if op == 0xdd {
                IndexReg::Ix
            } else {
                IndexReg::Iy
            });
            t += 4;
            op = self.fetch_op(bus);
        }

        t += if op == 0xcb {
            self.step_cb(bus, xy)
        } else if op == 0xed {
            self.step_ed(bus)
        } else {
            self.step_main(bus, xy, op)
        };

        self.tstates += u64::from(t);
        t
    }

    pub fn run_until_halt(&mut self, bus: &mut dyn Z80Bus, max_steps: usize) -> usize {
        let mut n = 0;
        while !self.halted && n < max_steps {
            self.step(bus);
            n += 1;
        }
        n
    }

    fn step_main(&mut self, bus: &mut dyn Z80Bus, xy: Option<IndexReg>, op: u8) -> u32 {
        let x = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        let p = y >> 1;
        let q = y & 1;
        let indexed = xy.is_some();
        let o = ops();

        if x == 1 {
            if op == 0x76 {
                self.halted = true;
                return 4;
            }
            if y == 6 {
                let addr = self.addr_hl(bus, xy);
                let v = self.raw8(z);
                bus.write(addr, v);
                return if indexed { 15 } else { 7 };
            }
            if z == 6 {
                let addr = self.addr_hl(bus, xy);
                let v = bus.read(addr);
                self.set_raw8(y, v);
                return if indexed { 15 } else { 7 };
            }
            let v = self.get8(xy, z);
            self.set8(xy, y, v);
            return 4;
        }

        if x == 2 {
            if z == 6 {
                let addr = self.addr_hl(bus, xy);
                self.regs[SLOT_TMP0] = u32::from(bus.read(addr));
                self.exec_alu(y, VIEW_TMP0_8);
                return if indexed { 15 } else { 7 };
            }
            let src = Self::reg8_view(xy, z);
            self.exec_alu(y, src);
            return 4;
        }

        if x == 0 {
            match z {
                0 => {
                    if y == 0 {
                        self.exec_pil(&o.nop, VIEW_A, VIEW_A);
                        return 4;
                    }
                    if y == 1 {
                        // EX AF, AF'
                        let cur_af = self.af();
                        let alt_af = self.regs[SLOT_AF_ALT] as u16;
                        self.regs[SLOT_AF_ALT] = u32::from(cur_af);
                        self.set_af(alt_af);
                        return 4;
                    }
                    let d = self.fetch(bus) as i8 as i16;
                    if y == 2 {
                        let b = self.b().wrapping_sub(1);
                        self.set_b(b);
                        if b != 0 {
                            let target = self.pc.wrapping_add(d as u16);
                            self.pc = target;
                            self.set_wz(target);
                            return 13;
                        }
                        return 8;
                    }
                    if y == 3 || self.cond(y - 4) {
                        let target = self.pc.wrapping_add(d as u16);
                        self.pc = target;
                        self.set_wz(target);
                        return 12;
                    }
                    return 7;
                }
                1 => {
                    if q == 0 {
                        let nn = self.fetch16(bus);
                        self.set_rp(xy, p, nn);
                        return 10;
                    }
                    let hl = self.get_hl(xy);
                    self.set_wz(hl.wrapping_add(1));
                    let dst = Self::hl_view(xy);
                    let src = Self::rp_view(xy, p);
                    self.exec_pil(&o.add16, dst, src);
                    return 11;
                }
                2 => {
                    if q == 0 {
                        if p == 0 || p == 1 {
                            let addr = self.get_rp(xy, p);
                            let a = self.a();
                            bus.write(addr, a);
                            self.set_wz(((addr.wrapping_add(1)) & 0x00ff) | (u16::from(a) << 8));
                            return 7;
                        }
                        let nn = self.fetch16(bus);
                        if p == 2 {
                            let v = self.get_hl(xy);
                            self.wr16(bus, nn, v);
                            self.set_wz(nn.wrapping_add(1));
                            return 16;
                        }
                        let a = self.a();
                        bus.write(nn, a);
                        self.set_wz(((nn.wrapping_add(1)) & 0x00ff) | (u16::from(a) << 8));
                        return 13;
                    }
                    if p == 0 || p == 1 {
                        let addr = self.get_rp(xy, p);
                        let v = bus.read(addr);
                        self.set_a(v);
                        self.set_wz(addr.wrapping_add(1));
                        return 7;
                    }
                    let nn = self.fetch16(bus);
                    self.set_wz(nn.wrapping_add(1));
                    if p == 2 {
                        let v = self.rd16(bus, nn);
                        self.set_hl_xy(xy, v);
                        return 16;
                    }
                    let v = bus.read(nn);
                    self.set_a(v);
                    return 13;
                }
                3 => {
                    let v = self.get_rp(xy, p);
                    let next = if q == 0 { v.wrapping_add(1) } else { v.wrapping_sub(1) };
                    self.set_rp(xy, p, next);
                    return 6;
                }
                4 => {
                    if y == 6 {
                        let addr = self.addr_hl(bus, xy);
                        self.regs[SLOT_TMP0] = u32::from(bus.read(addr));
                        self.exec_pil(&o.inc8, VIEW_TMP0_8, VIEW_TMP0_8);
                        bus.write(addr, self.regs[SLOT_TMP0] as u8);
                        return if indexed { 19 } else { 11 };
                    }
                    let view = Self::reg8_view(xy, y);
                    self.exec_pil(&o.inc8, view, view);
                    return 4;
                }
                5 => {
                    if y == 6 {
                        let addr = self.addr_hl(bus, xy);
                        self.regs[SLOT_TMP0] = u32::from(bus.read(addr));
                        self.exec_pil(&o.dec8, VIEW_TMP0_8, VIEW_TMP0_8);
                        bus.write(addr, self.regs[SLOT_TMP0] as u8);
                        return if indexed { 19 } else { 11 };
                    }
                    let view = Self::reg8_view(xy, y);
                    self.exec_pil(&o.dec8, view, view);
                    return 4;
                }
                6 => {
                    if y == 6 {
                        let addr = self.addr_hl(bus, xy);
                        let n = self.fetch(bus);
                        bus.write(addr, n);
                        return if indexed { 15 } else { 10 };
                    }
                    let n = self.fetch(bus);
                    self.set8(xy, y, n);
                    return 7;
                }
                _ => {
                    let prog = match y {
                        0 => &o.rlca,
                        1 => &o.rrca,
                        2 => &o.rla,
                        3 => &o.rra,
                        4 => &o.daa,
                        5 => &o.cpl,
                        6 => &o.scf,
                        _ => &o.ccf,
                    };
                    self.exec_pil(prog, VIEW_A, VIEW_A);
                    return 4;
                }
            }
        }

        // x == 3
        match z {
            0 => {
                if self.cond(y) {
                    let ret = self.pop(bus);
                    self.pc = ret;
                    self.set_wz(ret);
                    return 11;
                }
                5
            }
            1 => {
                if q == 0 {
                    let v = self.pop(bus);
                    if p == 3 {
                        self.set_af(v);
                    } else {
                        self.set_rp(xy, p, v);
                    }
                    return 10;
                }
                match p {
                    0 => {
                        let ret = self.pop(bus);
                        self.pc = ret;
                        self.set_wz(ret);
                        10
                    }
                    1 => {
                        self.regs.swap(SLOT_BC, SLOT_BC_ALT);
                        self.regs.swap(SLOT_DE, SLOT_DE_ALT);
                        self.regs.swap(SLOT_HL, SLOT_HL_ALT);
                        4
                    }
                    2 => {
                        self.pc = self.get_hl(xy);
                        4
                    }
                    _ => {
                        let hl = self.get_hl(xy);
                        self.set_sp(hl);
                        6
                    }
                }
            }
            2 => {
                let nn = self.fetch16(bus);
                self.set_wz(nn);
                if self.cond(y) {
                    self.pc = nn;
                }
                10
            }
            3 => match y {
                0 => {
                    let nn = self.fetch16(bus);
                    self.pc = nn;
                    self.set_wz(nn);
                    10
                }
                2 => {
                    let n = self.fetch(bus);
                    let a = self.a();
                    bus.io_write((u16::from(a) << 8) | u16::from(n), a);
                    self.set_wz(((u16::from(n).wrapping_add(1)) & 0x00ff) | (u16::from(a) << 8));
                    11
                }
                3 => {
                    let n = self.fetch(bus);
                    let port = (u16::from(self.a()) << 8) | u16::from(n);
                    let v = bus.io_read(port);
                    self.set_a(v);
                    self.set_wz(port.wrapping_add(1));
                    11
                }
                4 => {
                    let sp = self.sp();
                    let lo = u16::from(bus.read(sp));
                    let hi = u16::from(bus.read(sp.wrapping_add(1)));
                    let cur = self.get_hl(xy);
                    bus.write(sp, cur as u8);
                    bus.write(sp.wrapping_add(1), (cur >> 8) as u8);
                    let val = (hi << 8) | lo;
                    self.set_hl_xy(xy, val);
                    self.set_wz(val);
                    19
                }
                5 => {
                    self.regs.swap(SLOT_DE, SLOT_HL);
                    4
                }
                6 => {
                    self.iff1 = false;
                    self.iff2 = false;
                    4
                }
                _ => {
                    self.iff1 = true;
                    self.iff2 = true;
                    self.ei_delay = true;
                    4
                }
            },
            4 => {
                let nn = self.fetch16(bus);
                self.set_wz(nn);
                if self.cond(y) {
                    self.push(bus, self.pc);
                    self.pc = nn;
                    return 17;
                }
                10
            }
            5 => {
                if q == 0 {
                    let v = if p == 3 {
                        self.af()
                    } else {
                        self.get_rp(xy, p)
                    };
                    self.push(bus, v);
                    return 11;
                }
                let nn = self.fetch16(bus);
                self.set_wz(nn);
                self.push(bus, self.pc);
                self.pc = nn;
                17
            }
            6 => {
                let n = self.fetch(bus);
                self.regs[SLOT_TMP0] = u32::from(n);
                self.exec_alu(y, VIEW_TMP0_8);
                7
            }
            _ => {
                self.push(bus, self.pc);
                let target = u16::from(y) * 8;
                self.pc = target;
                self.set_wz(target);
                11
            }
        }
    }

    fn step_cb(&mut self, bus: &mut dyn Z80Bus, xy: Option<IndexReg>) -> u32 {
        let (op, addr, v, t) = if let Some(idx) = xy {
            let d = self.fetch(bus) as i8 as i16;
            let op = self.fetch(bus); // DDCB/FDCB: displacement precedes opcode; not M1.
            let base = match idx {
                IndexReg::Ix => self.ix(),
                IndexReg::Iy => self.iy(),
            };
            let a = base.wrapping_add(d as u16);
            self.set_wz(a);
            let val = bus.read(a);
            let x = op >> 6;
            (op, Some(a), val, if x == 1 { 16 } else { 19 })
        } else {
            let op = self.fetch_op(bus);
            let x = op >> 6;
            let z = op & 7;
            if z == 6 {
                let a = self.hl();
                let val = bus.read(a);
                (op, Some(a), val, if x == 1 { 12 } else { 15 })
            } else {
                (op, None, self.raw8(z), 8)
            }
        };

        let x = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        let o = ops();

        if x == 1 {
            self.regs[SLOT_TMP0] = u32::from(v);
            let xy_src = if xy.is_none() && z != 6 {
                VIEW_TMP0_8
            } else {
                VIEW_WZH
            };
            self.exec_pil(&o.bit[y as usize], VIEW_TMP0_8, xy_src);
            return t;
        }

        if let Some(a) = addr {
            self.regs[SLOT_TMP0] = u32::from(v);
            match x {
                0 => self.exec_shift(y, VIEW_TMP0_8),
                2 => self.exec_pil(&o.res[y as usize], VIEW_TMP0_8, VIEW_TMP0_8),
                _ => self.exec_pil(&o.set[y as usize], VIEW_TMP0_8, VIEW_TMP0_8),
            }
            let res = self.regs[SLOT_TMP0] as u8;
            bus.write(a, res);
            if xy.is_some() && z != 6 {
                self.set_raw8(z, res);
            }
        } else {
            let view = Self::reg8_view(None, z);
            match x {
                0 => self.exec_shift(y, view),
                2 => self.exec_pil(&o.res[y as usize], view, view),
                _ => self.exec_pil(&o.set[y as usize], view, view),
            }
        }
        t
    }

    fn step_ed(&mut self, bus: &mut dyn Z80Bus) -> u32 {
        let op = self.fetch_op(bus);
        if self.model == CpuModel::Z180 {
            if let Some(t) = self.step_ed_z180(bus, op) {
                return t;
            }
        } else if self.first_z180_op.is_none() && Self::is_z180_only_ed(op) {
            self.first_z180_op = Some((self.pc.wrapping_sub(2), op));
        }
        let x = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        let p = y >> 1;
        let q = y & 1;
        let o = ops();

        if x == 1 {
            return match z {
                0 => {
                    let bc = self.bc();
                    let v = bus.io_read(bc);
                    if y != 6 {
                        self.set_raw8(y, v);
                    }
                    self.regs[SLOT_TMP0] = u32::from(v);
                    self.exec_pil(&o.in_flags, VIEW_TMP0_8, VIEW_TMP0_8);
                    self.set_wz(bc.wrapping_add(1));
                    12
                }
                1 => {
                    let bc = self.bc();
                    let v = if y == 6 { 0 } else { self.raw8(y) };
                    bus.io_write(bc, v);
                    self.set_wz(bc.wrapping_add(1));
                    12
                }
                2 => {
                    self.set_wz(self.hl().wrapping_add(1));
                    let src = Self::rp_view(None, p);
                    if q == 0 {
                        self.exec_pil(&o.sbc16, VIEW_HL, src);
                    } else {
                        self.exec_pil(&o.adc16, VIEW_HL, src);
                    }
                    15
                }
                3 => {
                    let nn = self.fetch16(bus);
                    if q == 0 {
                        let v = self.get_rp(None, p);
                        self.wr16(bus, nn, v);
                    } else {
                        let v = self.rd16(bus, nn);
                        self.set_rp(None, p, v);
                    }
                    self.set_wz(nn.wrapping_add(1));
                    20
                }
                4 => {
                    self.exec_pil(&o.neg, VIEW_A, VIEW_A);
                    8
                }
                5 => {
                    self.iff1 = self.iff2;
                    let ret = self.pop(bus);
                    self.pc = ret;
                    self.set_wz(ret);
                    14
                }
                6 => {
                    self.im = [0, 0, 1, 2, 0, 0, 1, 2][y as usize];
                    8
                }
                _ => match y {
                    0 => {
                        self.set_i(self.a());
                        9
                    }
                    1 => {
                        self.set_r(self.a());
                        9
                    }
                    2 | 3 => {
                        let val = if y == 2 { self.i() } else { self.r() };
                        self.regs[SLOT_TMP0] = u32::from(val);
                        self.regs[SLOT_TMP1] = u32::from(self.iff2);
                        self.exec_pil(&o.ld_a_ir, VIEW_TMP0_8, VIEW_TMP1_8);
                        self.set_a(self.regs[SLOT_TMP0] as u8);
                        9
                    }
                    4 | 5 => {
                        let hl = self.hl();
                        let m = bus.read(hl);
                        self.regs[SLOT_TMP0] = u32::from(m);
                        if y == 4 {
                            self.exec_pil(&o.rrd, VIEW_A, VIEW_TMP0_8);
                        } else {
                            self.exec_pil(&o.rld, VIEW_A, VIEW_TMP0_8);
                        }
                        bus.write(hl, self.regs[SLOT_TMP0] as u8);
                        self.set_wz(hl.wrapping_add(1));
                        18
                    }
                    _ => 8,
                },
            };
        }

        if x == 2 && z < 4 && y >= 4 {
            return self.step_block(bus, y, z);
        }
        8
    }


    /// Execute an ED opcode added by the Z180. `None` means the
    /// opcode retains its ordinary Z80 interpretation.
    fn step_ed_z180(&mut self, bus: &mut dyn Z80Bus, op: u8) -> Option<u32> {
        let x = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;

        // IN0 r,(n). ED 30 is the flags-only form (r code 6).
        if x == 0 && z == 0 {
            let port = u16::from(self.fetch(bus));
            let value = bus.io_read(port);
            if y != 6 {
                self.set_raw8(y, value);
            }
            self.set_f((self.f() & FLAG_CF) | Self::sz53p(value));
            return Some(12);
        }

        // OUT0 (n),r. The y=6 encoding is not an OUT0 instruction.
        if x == 0 && z == 1 && y != 6 {
            let port = u16::from(self.fetch(bus));
            bus.io_write(port, self.raw8(y));
            return Some(13);
        }

        // TST r and TST (HL).
        if x == 0 && z == 4 {
            let value = if y == 6 { bus.read(self.hl()) } else { self.raw8(y) };
            self.set_f(Self::sz53p(self.a() & value) | FLAG_HF);
            return Some(if y == 6 { 10 } else { 7 });
        }

        if x == 1 && z == 4 {
            if y == 4 { // TST n
                let mask = self.fetch(bus);
                self.set_f(Self::sz53p(self.a() & mask) | FLAG_HF);
                return Some(9);
            }
            if y == 6 { // TSTIO n, using C as the 8-bit I/O address
                let value = bus.io_read(u16::from(self.c()));
                let mask = self.fetch(bus);
                self.set_f(Self::sz53p(value & mask) | FLAG_HF);
                return Some(12);
            }
            if y & 1 != 0 { // MLT BC, DE, HL, SP
                let pair = y >> 1;
                let product = match pair {
                    0 => u32::from(self.b()) * u32::from(self.c()),
                    1 => u32::from(self.d()) * u32::from(self.e()),
                    2 => u32::from(self.h()) * u32::from(self.l()),
                    _ => u32::from((self.sp() >> 8) as u8) * u32::from(self.sp() as u8),
                } as u16;
                match pair {
                    0 => self.set_bc(product),
                    1 => self.set_de(product),
                    2 => self.set_hl(product),
                    _ => self.set_sp(product),
                }
                return Some(17);
            }
        }

        // SLP enters the existing halted state; IRQ/NMI handling wakes it.
        if op == 0x76 {
            self.halted = true;
            return Some(8);
        }

        // OTIM, OTIMR, OTDM, OTDMR.
        if x == 2 && z == 3 && y < 4 {
            let decrement = y & 1 != 0;
            let repeat = y >= 2;
            let step = if decrement { 0xffff } else { 1 };
            let value = bus.read(self.hl());
            bus.io_write(u16::from(self.c()), value);
            self.set_hl(self.hl().wrapping_add(step));
            self.set_c(self.c().wrapping_add(step as u8));
            self.set_b(self.b().wrapping_sub(1));
            self.set_f((self.f() & FLAG_CF) | Self::sz53(self.b()) | FLAG_NF);
            if repeat && self.b() != 0 {
                self.pc = self.pc.wrapping_sub(2);
            }
            return Some(14);
        }

        None
    }

    #[inline]
    fn sz53(value: u8) -> u8 {
        (value & (FLAG_SF | FLAG_YF | FLAG_XF)) | if value == 0 { FLAG_ZF } else { 0 }
    }

    #[inline]
    fn sz53p(value: u8) -> u8 {
        Self::sz53(value) | if value.count_ones() % 2 == 0 { FLAG_PF } else { 0 }
    }

    fn step_block(&mut self, bus: &mut dyn Z80Bus, y: u8, z: u8) -> u32 {
        let step: u16 = if (y & 1) == 0 { 1 } else { 0xffff };
        let rep = y >= 6;
        let hl = self.hl();
        let o = ops();

        if z == 0 {
            let v = bus.read(hl);
            let de = self.de();
            bus.write(de, v);
            self.set_hl(hl.wrapping_add(step));
            self.set_de(de.wrapping_add(step));
            let bc = self.bc().wrapping_sub(1);
            self.set_bc(bc);
            self.regs[SLOT_TMP0] = u32::from(v.wrapping_add(self.a()));
            self.regs[SLOT_TMP1] = u32::from(bc);
            self.exec_pil(&o.ldi_flags, VIEW_TMP0_8, VIEW_TMP1_16);
            if rep && bc != 0 {
                self.pc = self.pc.wrapping_sub(2);
                self.set_wz(self.pc.wrapping_add(1));
                return 21;
            }
            return 16;
        }

        if z == 1 {
            let v = bus.read(hl);
            self.set_hl(hl.wrapping_add(step));
            let bc = self.bc().wrapping_sub(1);
            self.set_bc(bc);
            self.regs[SLOT_TMP0] = u32::from(v);
            self.exec_pil(&o.cpi_flags, VIEW_A, VIEW_TMP0_8);
            self.set_wz(self.wz().wrapping_add(step));
            let zf_set = (self.f() & FLAG_ZF) != 0;
            if rep && bc != 0 && !zf_set {
                self.pc = self.pc.wrapping_sub(2);
                self.set_wz(self.pc.wrapping_add(1));
                return 21;
            }
            return 16;
        }

        let (v, b, k) = if z == 2 {
            let bc = self.bc();
            let v = bus.io_read(bc);
            bus.write(hl, v);
            self.set_wz(bc.wrapping_add(step));
            let b = self.b().wrapping_sub(1);
            self.set_b(b);
            self.set_hl(hl.wrapping_add(step));
            let k = u16::from(v) + u16::from(self.c().wrapping_add(step as u8));
            (v, b, k)
        } else {
            let v = bus.read(hl);
            let b = self.b().wrapping_sub(1);
            self.set_b(b);
            let bc = self.bc();
            bus.io_write(bc, v);
            self.set_wz(bc.wrapping_add(step));
            self.set_hl(hl.wrapping_add(step));
            let k = u16::from(v) + u16::from(self.l());
            (v, b, k)
        };

        let mut f = (b & (FLAG_SF | FLAG_YF | FLAG_XF)) | if b == 0 { FLAG_ZF } else { 0 };
        if (v & 0x80) != 0 {
            f |= FLAG_NF;
        }
        let p_in = ((k as u8) & 7) ^ b;
        if p_in.count_ones() % 2 == 0 {
            f |= FLAG_PF;
        }
        if k > 255 {
            f |= FLAG_HF | FLAG_CF;
        }
        self.set_f(f);
        if rep && b != 0 {
            self.pc = self.pc.wrapping_sub(2);
            return 21;
        }
        16
    }
}
