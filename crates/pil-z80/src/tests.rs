use std::collections::HashMap;
use std::fs;
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use pil_ir::codegen::emit_rust;
use pil_ir::exec::CoreState;
use pil_ir::{compile, RegView};

use crate::ansi::AnsiScreen;
use crate::bus::{FlatMemory, Z180_PHYS_SIZE, Z80Bus};
use crate::console::{
    keymap_bytes, map_input_char, read_edited_line, translate_output_byte, BackspaceMode, Charset,
    CpmConsole, KeymapMode, MemoryConsole, SpecialKey,
};
use crate::cpm::{CpmMachine, StopReason, ALV_ADDR, DPB_ADDR};
use crate::cpu::{CpuModel, Z80Cpu};
use crate::isa::*;
use crate::shell::CpmShell;

fn run_z80(code: &[u8], steps: usize, setup: impl FnOnce(&mut Z80Cpu, &mut FlatMemory)) -> (Z80Cpu, FlatMemory) {
    let mut cpu = Z80Cpu::new();
    let mut bus = FlatMemory::new();
    bus.load_at(0, code);
    setup(&mut cpu, &mut bus);
    cpu.run_until_halt(&mut bus, steps);
    (cpu, bus)
}

#[test]
fn test_add() {
    let (cpu, _) = run_z80(&[0x3e, 0x05, 0x06, 0x07, 0x80, 0x76], 1000, |_, _| {});
    assert_eq!(cpu.a(), 12);
}

#[test]
fn test_add_overflow_flags() {
    let (cpu, _) = run_z80(&[0x3e, 0x7f, 0xc6, 0x01, 0x76], 1000, |_, _| {});
    assert_eq!(cpu.a(), 0x80);
    assert_eq!(cpu.f(), FLAG_SF | FLAG_HF | FLAG_PF);
}

#[test]
fn test_sub_flags() {
    let (cpu, _) = run_z80(&[0x3e, 0x80, 0xd6, 0x01, 0x76], 1000, |_, _| {});
    assert_eq!(cpu.a(), 0x7f);
    assert_eq!(cpu.f(), 0x28 | FLAG_HF | FLAG_PF | FLAG_NF);
}

#[test]
fn test_daa() {
    let (cpu, _) = run_z80(&[0x3e, 0x15, 0xc6, 0x27, 0x27, 0x76], 1000, |_, _| {});
    assert_eq!(cpu.a(), 0x42);
}

#[test]
fn test_djnz_loop_sum() {
    let (cpu, _) = run_z80(&[0x06, 0x0a, 0xaf, 0x80, 0x10, 0xfd, 0x76], 1000, |_, _| {});
    assert_eq!(cpu.a(), 55);
}

#[test]
fn test_ldir() {
    let (cpu, bus) = run_z80(
        &[0x21, 0x00, 0x01, 0x11, 0x00, 0x02, 0x01, 0x05, 0x00, 0xed, 0xb0, 0x76],
        1000,
        |_, bus| bus.load_at(0x100, b"HELLO"),
    );
    assert_eq!(&bus.mem[0x200..0x205], b"HELLO");
    assert_eq!(cpu.bc(), 0);
}

#[test]
fn test_call_ret() {
    let (cpu, _) = run_z80(
        &[0x31, 0x00, 0x80, 0xcd, 0x07, 0x00, 0x76, 0x3e, 0x99, 0xc9],
        1000,
        |_, _| {},
    );
    assert_eq!(cpu.a(), 0x99);
}

#[test]
fn test_index_registers() {
    let (cpu, bus) = run_z80(
        &[0xdd, 0x21, 0x00, 0x10, 0xdd, 0x36, 0x02, 0x42, 0xdd, 0x7e, 0x02, 0x76],
        1000,
        |_, _| {},
    );
    assert_eq!(bus.mem[0x1002], 0x42);
    assert_eq!(cpu.a(), 0x42);
}

#[test]
fn test_cb_rlc() {
    let (cpu, _) = run_z80(&[0x3e, 0x81, 0xcb, 0x07, 0x76], 1000, |_, _| {});
    assert_eq!(cpu.a(), 0x03);
    assert_ne!(cpu.f() & FLAG_CF, 0);
}

#[test]
fn test_bit_and_set() {
    let (cpu, _) = run_z80(&[0x3e, 0x00, 0xcb, 0xff, 0xcb, 0x7f, 0x76], 1000, |_, _| {});
    assert_eq!(cpu.a(), 0x80);
    assert_eq!(cpu.f() & FLAG_ZF, 0);
    assert_ne!(cpu.f() & FLAG_SF, 0);
}

#[test]
fn test_add_hl_carry() {
    let (cpu, _) = run_z80(&[0x21, 0x00, 0x80, 0x01, 0x00, 0x80, 0x09, 0x76], 1000, |_, _| {});
    assert_eq!(cpu.hl(), 0);
    assert_ne!(cpu.f() & FLAG_CF, 0);
}

#[test]
fn test_push_pop() {
    let (cpu, _) = run_z80(&[0x01, 0x34, 0x12, 0xc5, 0xd1, 0x76], 1000, |_, _| {});
    assert_eq!(cpu.de(), 0x1234);
}

#[test]
fn test_exx_and_ex_af() {
    let (cpu, _) = run_z80(
        &[0x01, 0x11, 0x11, 0xd9, 0x01, 0x22, 0x22, 0xd9, 0x76],
        1000,
        |_, _| {},
    );
    assert_eq!(cpu.bc(), 0x1111);

    let (cpu2, _) = run_z80(
        &[0x3e, 0xaa, 0x08, 0x3e, 0x55, 0x08, 0x76],
        1000,
        |_, _| {},
    );
    assert_eq!(cpu2.a(), 0xaa);
}

#[test]
fn test_neg() {
    let (cpu, _) = run_z80(&[0x3e, 0x01, 0xed, 0x44, 0x76], 1000, |_, _| {});
    assert_eq!(cpu.a(), 0xff);
    assert_ne!(cpu.f() & FLAG_CF, 0);
}

#[test]
fn test_irq_im1() {
    let mut cpu = Z80Cpu::new();
    let mut bus = FlatMemory::new();
    bus.load_at(0, &[0xed, 0x56, 0xfb, 0x76, 0x76]); // IM 1 ; EI ; HALT
    bus.load_at(0x38, &[0x3e, 0x77, 0xfb, 0xed, 0x4d]); // LD A,77 ; EI ; RETI
    cpu.run_until_halt(&mut bus, 100);
    assert!(cpu.halted);
    cpu.request_irq(0xff);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0x38);
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert_eq!(cpu.a(), 0x77);
    assert_eq!(cpu.pc, 4);
}

#[test]
fn test_timing() {
    let mut cpu = Z80Cpu::new();
    let mut bus = FlatMemory::new();
    bus.load_at(0, &[0x00, 0x3e, 0x01]);
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!(cpu.step(&mut bus), 7);
    cpu.pc = 0;
    bus.load_at(0, &[0xcd, 0x10, 0x00]);
    assert_eq!(cpu.step(&mut bus), 17);
}

#[test]
fn test_cp_bit_memptr_and_block_edge_cases() {
    // CP takes X/Y flags from operand (0x28), not result (0x00).
    let (cpu, _) = run_z80(&[0x3e, 0x28, 0xfe, 0x28, 0x76], 100, |_, _| {});
    assert_eq!(cpu.f() & (FLAG_ZF | FLAG_YF | FLAG_XF | FLAG_NF), FLAG_ZF | FLAG_YF | FLAG_XF | FLAG_NF);

    let (cpu2, _) = run_z80(&[0x3e, 0x50, 0xfe, 0x28, 0x76], 100, |_, _| {});
    assert_eq!(cpu2.f() & (FLAG_YF | FLAG_XF | FLAG_NF), FLAG_YF | FLAG_XF | FLAG_NF);

    // BIT 0,(IX+0) uses WZ>>8 (0x28) for X/Y flags.
    let (cpu3, _) = run_z80(
        &[0xdd, 0x21, 0x00, 0x28, 0xdd, 0xcb, 0x00, 0x46, 0x76],
        100,
        |_, bus| bus.mem[0x2800] = 0x01,
    );
    assert_eq!(cpu3.f() & (FLAG_YF | FLAG_XF | FLAG_HF | FLAG_ZF), FLAG_YF | FLAG_XF | FLAG_HF);

    // DDCB undocumented copy to register B: RLC (IX+1),B
    let (cpu4, bus4) = run_z80(
        &[0xdd, 0x21, 0x00, 0x30, 0xdd, 0xcb, 0x01, 0x00, 0x76],
        100,
        |_, bus| bus.mem[0x3001] = 0x81,
    );
    assert_eq!(bus4.mem[0x3001], 0x03);
    assert_eq!(cpu4.b(), 0x03);

    // RLD / RRD nibble rotation
    let (cpu5, bus5) = run_z80(
        &[0x21, 0x00, 0x40, 0x3e, 0x12, 0xed, 0x6f, 0xed, 0x67, 0x76],
        100,
        |_, bus| bus.mem[0x4000] = 0x34,
    );
    assert_eq!(cpu5.a(), 0x12);
    assert_eq!(bus5.mem[0x4000], 0x34);

    // CPIR finds match
    let (cpu6, _) = run_z80(
        &[0x21, 0x00, 0x50, 0x01, 0x05, 0x00, 0x3e, b'L', 0xed, 0xb1, 0x76],
        100,
        |_, bus| bus.load_at(0x5000, b"HELLO"),
    );
    assert_eq!(cpu6.hl(), 0x5003);
    assert_eq!(cpu6.bc(), 2);
    assert_ne!(cpu6.f() & FLAG_ZF, 0);
    assert_ne!(cpu6.f() & FLAG_PF, 0);

    // ADC HL,BC / SBC HL,DE
    let (cpu7, _) = run_z80(
        &[0x21, 0xff, 0xff, 0x01, 0x01, 0x00, 0x37, 0xed, 0x4a, 0x76],
        100,
        |_, _| {},
    );
    assert_eq!(cpu7.hl(), 1);
    assert_ne!(cpu7.f() & FLAG_CF, 0);
}

struct IoTestBus {
    mem: FlatMemory,
    ports: HashMap<u16, u8>,
    writes: Vec<(u16, u8)>,
}

impl Z80Bus for IoTestBus {
    fn read(&mut self, addr: u16) -> u8 {
        self.mem.read(addr)
    }
    fn write(&mut self, addr: u16, val: u8) {
        self.mem.write(addr, val);
    }
    fn io_read(&mut self, port: u16) -> u8 {
        *self.ports.get(&port).unwrap_or(&0xff)
    }
    fn io_write(&mut self, port: u16, val: u8) {
        self.writes.push((port, val));
    }
}

#[test]
fn test_io_nmi_and_im2() {
    let mut cpu = Z80Cpu::new();
    let mut bus = IoTestBus {
        mem: FlatMemory::new(),
        ports: HashMap::from([(0x1234, 0x5a)]),
        writes: Vec::new(),
    };
    // LD BC,1234h ; IN E,(C) ; OUT (C),E ; EI ; NOP ; HALT
    bus.mem.load_at(0, &[0x01, 0x34, 0x12, 0xed, 0x58, 0xed, 0x59, 0xfb, 0x00, 0x76]);
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert_eq!(cpu.e(), 0x5a);
    cpu.step(&mut bus);
    assert_eq!(bus.writes, vec![(0x1234, 0x5a)]);

    // EI delay: IRQ requested right after EI waits one instruction (the NOP).
    cpu.step(&mut bus); // EI
    cpu.request_irq(0x20);
    cpu.step(&mut bus); // executes NOP, does NOT take IRQ yet
    assert_eq!(cpu.pc, 9);
    // Now set IM 2 vector table at 0x8020 -> 0x4567
    cpu.im = 2;
    cpu.set_i(0x80);
    bus.mem.load_at(0x8020, &[0x67, 0x45]);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0x4567);

    // NMI jumps to 0x0066 and saves IFF1 into IFF2.
    cpu.iff1 = true;
    cpu.request_nmi();
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0x0066);
    assert!(!cpu.iff1);
    assert!(cpu.iff2);
}

fn ref_daa(a: u8, f: u8) -> (u8, u8) {
    let nf = f & FLAG_NF;
    let mut corr = 0u8;
    let mut carry = f & FLAG_CF;
    if (f & FLAG_HF) != 0 || (a & 0x0f) > 9 {
        corr |= 0x06;
    }
    if carry != 0 || a > 0x99 {
        corr |= 0x60;
        carry = FLAG_CF;
    }
    let res = if nf != 0 {
        a.wrapping_sub(corr)
    } else {
        a.wrapping_add(corr)
    };
    let h = if nf != 0 {
        if (f & FLAG_HF) != 0 && (a & 0x0f) < 6 {
            FLAG_HF
        } else {
            0
        }
    } else if (a & 0x0f) > 9 {
        FLAG_HF
    } else {
        0
    };
    let mut out_f = (res & (FLAG_SF | FLAG_YF | FLAG_XF))
        | if res == 0 { FLAG_ZF } else { 0 }
        | if res.count_ones() % 2 == 0 { FLAG_PF } else { 0 }
        | nf
        | h
        | carry;
    out_f &= 0xff;
    (res, out_f)
}

#[test]
fn exhaustive_daa_matches_reference_for_all_65536_inputs() {
    let prog = compile(&Z80_ISA, &description("daa").unwrap(), 8).unwrap();
    let mut regs = [0u32; 16];
    let mut undef = 0u32;
    let mut pc = 0u32;
    for f in 0u32..=255 {
        for a in 0u32..=255 {
            regs[SLOT_A] = a;
            let mut flags = f;
            let mut state = CoreState {
                regs: &mut regs,
                flags: &mut flags,
                undefined_flags: &mut undef,
                pc: &mut pc,
            };
            pil_ir::exec::execute(&Z80_ISA, &prog, &mut state, VIEW_A, VIEW_A, None, None, 0)
                .unwrap();
            let (exp_a, exp_f) = ref_daa(a as u8, f as u8);
            assert_eq!((regs[SLOT_A] as u8, flags as u8), (exp_a, exp_f), "a={a:#x} f={f:#x}");
        }
    }
}

#[test]
fn z80_pil_codegen_matches_interpreter() {
    let ops_8 = [
        "add8", "adc8", "sub8", "sbc8", "cp8", "and8", "xor8", "or8", "inc8", "dec8", "neg",
        "daa", "cpl", "scf", "ccf", "rlca", "rrca", "rla", "rra", "rlc", "rrc", "rl", "rr",
        "sla", "sra", "sll", "srl", "bit0", "bit7", "res3", "set5", "rld", "rrd", "in_flags",
        "ld_a_ir",
    ];
    let ops_16 = ["add16", "adc16", "sbc16"];
    let pairs: &[(u32, u32, u32)] = &[
        (0x0000, 0x0000, 0x00),
        (0x007f, 0x0001, 0xff),
        (0x0080, 0x0081, 0x55),
        (0x1234, 0x9abc, 0x01),
        (0x8000, 0x8000, 0xaa),
    ];

    let mut rust_src = String::new();
    let mut calls = String::new();

    for (idx, (op, w)) in ops_8
        .iter()
        .map(|&o| (o, 8u8))
        .chain(ops_16.iter().map(|&o| (o, 16u8)))
        .enumerate()
    {
        let prog = compile(&Z80_ISA, &description(op).unwrap(), w).unwrap();
        let fname = format!("z80_{op}_{idx}");
        rust_src.push_str(&emit_rust(&Z80_ISA, &prog, &fname));
        let dst = RegView::new(0, 0, w);
        let src = RegView::new(1, 0, w);

        for &(a, b, fl) in pairs {
            let mut regs = [0u32; 16];
            regs[0] = a;
            regs[1] = b;
            let mut flags = fl;
            let mut undef = 0xffu32;
            let mut pc = 0x100u32;
            let mut state = CoreState {
                regs: &mut regs,
                flags: &mut flags,
                undefined_flags: &mut undef,
                pc: &mut pc,
            };
            pil_ir::exec::execute(&Z80_ISA, &prog, &mut state, dst, src, None, None, 0).unwrap();

            calls.push_str(&format!(
                "{{ let mut r = [0u32; 16]; r[0] = {a}; r[1] = {b}; let mut f = {fl}u32; let mut u = 0xffu32; let mut pc = 0x100u32; let mut m = []; \
                 {fname}(&mut r, &mut f, &mut u, &mut pc, (0, 0), (1, 0), 0x100, 0, 0, &mut m).unwrap(); \
                 assert_eq!(r[0], {:#x}u32, \"{op} r[0]\"); \
                 assert_eq!(r[1], {:#x}u32, \"{op} r[1]\"); \
                 assert_eq!(f, {:#x}u32, \"{op} flags\"); \
                 assert_eq!(u, {:#x}u32, \"{op} undef\"); }}\n",
                regs[0], regs[1], flags, undef
            ));
        }
    }

    let dir = std::env::temp_dir().join(format!(
        "pil-z80-codegen-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let rs = dir.join("z80_check.rs");
    let bin = dir.join(format!("z80_check{}", std::env::consts::EXE_SUFFIX));
    fs::write(&rs, format!("{rust_src}\nfn main() {{\n{calls}}}\n")).unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let out = Command::new(rustc)
        .args(["--edition=2021", "-Dwarnings", "-O"])
        .arg(&rs)
        .arg("-o")
        .arg(&bin)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(Command::new(&bin).status().unwrap().success());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cpm_hello_and_host_folder_file_roundtrip() {
    // Original synthetic CP/M program: prints "Hi!" via BDOS C=9 and exits via RET to 0x0000.
    let mut hello = vec![
        0x11, 0x09, 0x01, // LD DE, 0109h
        0x0e, 0x09,       // LD C, 9
        0xcd, 0x05, 0x00, // CALL 0005h
        0xc9,             // RET -> warm boot
    ];
    hello.extend_from_slice(b"Hi!$");
    let mut m = CpmMachine::new();
    m.load_program(&hello, "").unwrap();
    let summary = m.run(10_000);
    assert_eq!(summary.reason, StopReason::WarmBoot);
    assert_eq!(m.output_bytes(), b"Hi!");

    // Test user-area host folder mounting (A/0) and sequential BDOS write/read roundtrip.
    let dir = std::env::temp_dir().join(format!(
        "pil-cpm-fs-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    let user0 = dir.join("A").join("0");
    fs::create_dir_all(&user0).unwrap();

    let mut m2 = CpmMachine::new();
    m2.mount_disk_root(&dir).unwrap();
    // Program writes one 128-byte record to FCB at 0x0200 ("TEST    TXT"), closes, re-opens, reads to 0x0300, prints first 5 chars.
    let mut prog = vec![
        0x11, 0x00, 0x02, // LD DE, 0200h (FCB)
        0x0e, 0x16,       // LD C, 22 (make file)
        0xcd, 0x05, 0x00, // CALL 0005h
        0x11, 0x80, 0x02, // LD DE, 0280h (write buffer)
        0x0e, 0x1a,       // LD C, 26 (set DMA)
        0xcd, 0x05, 0x00,
        0x11, 0x00, 0x02, // LD DE, 0200h
        0x0e, 0x15,       // LD C, 21 (write seq)
        0xcd, 0x05, 0x00,
        0x11, 0x00, 0x02, // LD DE, 0200h
        0x0e, 0x10,       // LD C, 16 (close)
        0xcd, 0x05, 0x00,
        0x11, 0x00, 0x02, // LD DE, 0200h
        0x0e, 0x0f,       // LD C, 15 (open)
        0xcd, 0x05, 0x00,
        0x11, 0x00, 0x03, // LD DE, 0300h (read buffer)
        0x0e, 0x1a,       // LD C, 26 (set DMA)
        0xcd, 0x05, 0x00,
        0x11, 0x00, 0x02, // LD DE, 0200h
        0x0e, 0x14,       // LD C, 20 (read seq)
        0xcd, 0x05, 0x00,
        0x11, 0x00, 0x03, // LD DE, 0300h
        0x0e, 0x09,       // LD C, 9 (print $)
        0xcd, 0x05, 0x00,
        0xc9,             // RET
    ];
    prog.resize(0x0100, 0);
    // FCB at 0x0200 (offset 0x0100 in TPA binary)
    let mut fcb = [0u8; 36];
    fcb[1..9].copy_from_slice(b"TEST    ");
    fcb[9..12].copy_from_slice(b"TXT");
    prog.extend_from_slice(&fcb);
    prog.resize(0x0180, 0);
    // Data record at 0x0280
    let mut rec = [b' '; 128];
    rec[..6].copy_from_slice(b"OK123$");
    prog.extend_from_slice(&rec);

    m2.load_program(&prog, "").unwrap();
    let s2 = m2.run(10_000);
    assert_eq!(s2.reason, StopReason::WarmBoot);
    assert_eq!(m2.output_bytes(), b"OK123");
    assert!(user0.join("test.txt").is_file());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn console_charsets_keymaps_and_ansi_escape_passthrough() {
    // ISO 646-FI translates 0x7B..0x7D outside ANSI CSI sequences, preserves ESC [ 31 m.
    let mut esc = 0u8;
    let bytes = b"\x1b[31m\x7b\x7c\x7d\x5b\x5c\x5d\x1b[0m";
    let rendered: String = bytes
        .iter()
        .map(|&b| translate_output_byte(b, 0x7f, Charset::Fi, &mut esc))
        .collect();
    assert_eq!(rendered, "\x1b[31mäöåÄÖÅ\x1b[0m");
    assert_eq!(map_input_char('ä', Charset::Fi), 0x7b);
    assert_eq!(map_input_char('Å', Charset::Fi), 0x5d);

    // CP437 8-bit block graphics
    let mut esc2 = 0u8;
    assert_eq!(translate_output_byte(0xdb, 0xff, Charset::Cp437, &mut esc2), '\u{2588}');

    // Keymaps & backspace modes
    assert_eq!(keymap_bytes(KeymapMode::Ws, SpecialKey::Up), &[0x05]);
    assert_eq!(keymap_bytes(KeymapMode::Ws, SpecialKey::Home), &[0x11, 0x13]);
    assert_eq!(keymap_bytes(KeymapMode::Bbc, SpecialKey::Up), &[0x07]);
    assert!(keymap_bytes(KeymapMode::Bbc3, SpecialKey::Up).is_empty());
    assert_eq!(BackspaceMode::Bs.byte(), 0x08);
    assert_eq!(BackspaceMode::Del.byte(), 0x7f);
}

#[test]
fn bdos_console_input_dynamic_dpb_and_runcpm_calls() {
    let dir = std::env::temp_dir().join(format!(
        "pil-cpm-bdos-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    let user0 = dir.join("A").join("0");
    fs::create_dir_all(&user0).unwrap();
    fs::write(user0.join("DATA.BIN"), vec![0u8; 8192]).unwrap();

    let mut m = CpmMachine::new();
    m.mount_disk_root(&dir).unwrap();
    m.push_input(b"Zhello\r");
    // Program exercises:
    // - BDOS 11 (CONST -> FFh), BDOS 1 (CONIN 'Z' + echo)
    // - BDOS 6 (E=FEh status FFh, E=FFh non-blocking 'h', E=FFh 'e')
    // - BDOS 10 (read line "llo\r" into 0x0200)
    // - BDOS 230 (set 8-bit mask), BDOS 2 (emit 0xDB)
    // - BDOS 27 (ALV) & BDOS 31 (DPB), checks SPT==128
    // - BDOS 251 (version 0x64) -> stored at 0x0220
    let mut prog = vec![
        0x0e, 0x0b, 0xcd, 0x05, 0x00, // C=11 -> A = FFh
        0x32, 0x10, 0x02,             // LD (0210h), A
        0x0e, 0x01, 0xcd, 0x05, 0x00, // C=1 -> 'Z'
        0x32, 0x11, 0x02,             // LD (0211h), A
        0x0e, 0x06, 0x1e, 0xff, 0xcd, 0x05, 0x00, // C=6, E=FF -> 'h'
        0x32, 0x12, 0x02,
        0x11, 0x00, 0x02,             // DE = 0200h (max=10)
        0x0e, 0x0a, 0xcd, 0x05, 0x00, // C=10 read line ("ello")
        0x0e, 0xe6, 0x1e, 0xff, 0xcd, 0x05, 0x00, // BDOS 230 mask=FFh
        0x0e, 0x02, 0x1e, 0xdb, 0xcd, 0x05, 0x00, // BDOS 2 emit 0xDB
        0x0e, 0xfb, 0xcd, 0x05, 0x00, // BDOS 251 -> 0x64
        0x32, 0x20, 0x02,
        0x0e, 0x1f, 0xcd, 0x05, 0x00, // BDOS 31 -> HL = DPB_ADDR
        0x22, 0x22, 0x02,
        0x0e, 0x1b, 0xcd, 0x05, 0x00, // BDOS 27 -> HL = ALV_ADDR
        0x22, 0x24, 0x02,
        0xc9,
    ];
    prog.resize(0x0100, 0);
    prog.push(10); // max_len at 0x0200
    prog.resize(0x0130, 0);

    m.load_program(&prog, "").unwrap();
    let s = m.run(20_000);
    assert_eq!(s.reason, StopReason::WarmBoot);
    assert_eq!(m.bus.mem[0x0210], 0xff);
    assert_eq!(m.bus.mem[0x0211], b'Z');
    assert_eq!(m.bus.mem[0x0212], b'h');
    assert_eq!(m.bus.mem[0x0201], 4);
    assert_eq!(&m.bus.mem[0x0202..0x0206], b"ello");
    assert_eq!(m.bus.mem[0x0220], 0x64);
    let dpb_ret = u16::from(m.bus.mem[0x0222]) | (u16::from(m.bus.mem[0x0223]) << 8);
    let alv_ret = u16::from(m.bus.mem[0x0224]) | (u16::from(m.bus.mem[0x0225]) << 8);
    assert_eq!(dpb_ret, DPB_ADDR);
    assert_eq!(alv_ret, ALV_ADDR);
    assert!(m.output_bytes().contains(&0xdb));
    // ALV byte 0 has directory + data blocks marked allocated.
    assert_ne!(m.bus.mem[ALV_ADDR as usize], 0);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cpm_shell_commands_and_path_execution() {
    let dir = std::env::temp_dir().join(format!(
        "pil-cpm-shell-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    let a0 = dir.join("A").join("0");
    let b0 = dir.join("B").join("0");
    let b3 = dir.join("B").join("3");
    fs::create_dir_all(&a0).unwrap();
    fs::create_dir_all(&b0).unwrap();
    fs::create_dir_all(&b3).unwrap();

    // Place a small transient binary in A/0 that prints "P!" and exits via RET.
    let mut prog = vec![0x11, 0x09, 0x01, 0x0e, 0x09, 0xcd, 0x05, 0x00, 0xc9];
    prog.extend_from_slice(b"P!$");
    let cmd_file = format!("PING.{}", "COM");
    fs::write(a0.join(&cmd_file), &prog).unwrap();
    fs::write(a0.join("NOTE.TXT"), b"hello shell\x1aignored").unwrap();

    let mut m = CpmMachine::with_console(Box::new(MemoryConsole::new()));
    m.mount_disk_root(&dir).unwrap();
    let mut sh = CpmShell::new(m);

    assert!(sh.run_line("ALIAS L=DIR *.TXT ; USER 0"));
    assert!(sh.run_line("# comment ignored"));
    assert!(sh.run_line("L"));
    assert!(sh.run_line("COPY NOTE.TXT B3:COPY.TXT"));
    assert!(b3.join("copy.txt").is_file());
    assert!(sh.run_line("B3:"));
    assert_eq!(sh.machine.current_drive, 1);
    assert_eq!(sh.machine.user, 3);
    // Transient command resolved via default PATH ($0: A0:) from B3: without changing shell drive/user.
    assert!(sh.run_line("PING"));
    assert_eq!(sh.machine.current_drive, 1);
    assert_eq!(sh.machine.user, 3);
    assert!(sh.run_line("TYPE COPY.TXT"));
    assert!(sh.run_line("TIME"));
    assert!(sh.run_line("REN RENAMED.TXT=COPY.TXT"));
    assert!(b3.join("renamed.txt").is_file());
    assert!(sh.run_line("ERA RENAMED.TXT"));
    assert!(!b3.join("renamed.txt").is_file());
    assert!(sh.run_line("PATH A0:; SPEED 4; SPEED FULL; KEYMAP WS; TIME OFF; HELP DIR"));
    assert!(!sh.run_line("EXIT"));

    let text = String::from_utf8_lossy(sh.machine.output_bytes());
    assert!(text.contains("NOTE.TXT"), "DIR missing NOTE.TXT:\n{text}");
    assert!(text.contains("P!"), "transient command missing P!:\n{text}");
    assert!(text.contains("hello shell"), "TYPE missing text:\n{text}");
    assert!(!text.contains("ignored"), "TYPE did not stop at ^Z:\n{text}");
    assert!(text.contains("Host:"), "TIME did not report the last run:\n{text}");
    assert!(text.contains("T-states"), "TIME omitted T-state count:\n{text}");
    assert!(text.contains("real-time"), "TIME omitted speed ratio:\n{text}");

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn shell_cpu_and_timing_commands() {
    use crate::cpu::CpuModel;

    let machine = CpmMachine::with_console(Box::new(MemoryConsole::new()));
    let mut shell = CpmShell::new(machine);

    assert_eq!(shell.machine.cpu.model(), CpuModel::Z80);
    assert!(shell.run_line("CPU"));
    shell.machine.cpu.set_bc(0x1234);
    shell.machine.cpu.tstates = 9876;
    assert!(shell.run_line("CPU Z180"));
    assert_eq!(shell.machine.cpu.model(), CpuModel::Z180);
    assert_eq!(shell.machine.cpu.bc(), 0x1234, "CPU switch must preserve registers");
    assert_eq!(shell.machine.cpu.tstates, 9876, "CPU switch must preserve counters");
    assert!(shell.run_line("CPU Z80"));
    assert_eq!(shell.machine.cpu.model(), CpuModel::Z80);

    // TIMING controls automatic summaries. TIME reports the last run, while
    // TIME ON/OFF remains a compatibility form for controlling summaries.
    assert!(shell.run_line("TIMING"));
    assert!(!shell.timing);
    assert!(shell.run_line("TIMING ON"));
    assert!(shell.timing);
    assert!(shell.run_line("TIMING"));
    assert!(shell.run_line("TIMING OFF"));
    assert!(!shell.timing);
    assert!(shell.run_line("TIME"));
    assert!(shell.machine.output_bytes().ends_with(b"No program timing available yet."));
    assert!(shell.run_line("TIME ON"));
    assert!(shell.timing);
    assert!(shell.run_line("TIME OFF"));
    assert!(!shell.timing);

    assert!(shell.run_line("CPU M68000"));
    assert_eq!(shell.machine.cpu.model(), CpuModel::Z80);

    let output = String::from_utf8_lossy(shell.machine.output_bytes());
    assert!(output.contains("CPU: Z80"), "missing Z80 status: {output}");
    assert!(output.contains("CPU: Z180"), "missing Z180 status: {output}");
    assert!(output.contains("Timing: ON"), "missing timing status: {output}");
    assert!(output.contains("Usage: CPU [Z80|Z180]"), "missing CPU usage: {output}");
}

#[test]
fn z180_ed_instruction_subset() {
    use crate::cpu::CpuModel;

    let mut cpu = Z80Cpu::with_model(CpuModel::Z180);
    let mut bus = IoTestBus {
        mem: FlatMemory::new(),
        ports: HashMap::from([(0x22, 0x5a), (0x23, 0x0f)]),
        writes: Vec::new(),
    };

    // IN0 B,(22h), OUT0 (23h),C
    bus.mem.load_at(0, &[0xed, 0x00, 0x22, 0xed, 0x09, 0x23]);
    assert_eq!(cpu.step(&mut bus), 12);
    assert_eq!(cpu.b(), 0x5a);
    assert_eq!(cpu.step(&mut bus), 13);
    assert_eq!(bus.writes, vec![(0x23, 0)]);

    // TST B: A & B == 0, A is not modified, H/Z/P set.
    cpu.set_a(0xf0);
    cpu.set_b(0x0f);
    bus.mem.load_at(6, &[0xed, 0x04]);
    cpu.pc = 6;
    assert_eq!(cpu.step(&mut bus), 7);
    assert_eq!(cpu.a(), 0xf0);
    assert_eq!(cpu.f(), FLAG_HF | FLAG_ZF | FLAG_PF);

    // TST n and MLT BC.
    bus.mem.load_at(8, &[0xed, 0x64, 0x0f, 0xed, 0x4c]);
    cpu.pc = 8;
    assert_eq!(cpu.step(&mut bus), 9);
    cpu.set_bc(0x1234);
    assert_eq!(cpu.step(&mut bus), 17);
    assert_eq!(cpu.bc(), 0x03a8);

    // TSTIO n uses the low-byte C port.
    cpu.set_c(0x22);
    bus.mem.load_at(13, &[0xed, 0x74, 0xf0]);
    cpu.pc = 13;
    assert_eq!(cpu.step(&mut bus), 12);
    assert_eq!(cpu.f() & (FLAG_HF | FLAG_SF | FLAG_YF | FLAG_XF), FLAG_HF);

    // OTIM sends (HL) to C, increments HL/C, decrements B and updates flags.
    cpu.set_hl(0x1000);
    cpu.set_bc(0x0122);
    bus.mem.write(0x1000, 0xa5);
    bus.mem.load_at(16, &[0xed, 0x83]);
    cpu.pc = 16;
    assert_eq!(cpu.step(&mut bus), 14);
    assert_eq!(bus.writes.last(), Some(&(0x22, 0xa5)));
    assert_eq!(cpu.hl(), 0x1001);
    assert_eq!(cpu.bc(), 0x0023);
    assert_eq!(cpu.f() & (FLAG_NF | FLAG_ZF), FLAG_NF | FLAG_ZF);

    // Z80 mode keeps the ED 4C NEG alias; only Z180 interprets it as MLT BC.
    let mut z80 = Z80Cpu::new();
    z80.set_a(2);
    z80.set_bc(0x0304);
    bus.mem.load_at(32, &[0xed, 0x4c]);
    z80.pc = 32;
    z80.step(&mut bus);
    assert_eq!(z80.a(), 0xfe);
    assert_eq!(z80.bc(), 0x0304);
}

#[test]
fn test_z180_mmu_banks_1mb() {
    let mut cpu = Z80Cpu::with_model(CpuModel::Z180);
    let mut bus = FlatMemory::with_z180_mmu();
    assert_eq!(bus.z180_mmu_regs(), Some((0xf0, 0x00, 0x00)));
    bus.mem[0x4000] = 0xaa;
    // LD A,84h; OUT0 (3Ah),A; LD A,10h; OUT0 (39h),A; LD A,(4000h); LD B,A
    // LD A,55h; LD (4000h),A; XOR A; OUT0 (39h),A; LD A,(4000h); HALT
    let prog = [
        0x3e, 0x84, 0xed, 0x39, 0x3a, 0x3e, 0x10, 0xed, 0x39, 0x39, 0x3a, 0x00, 0x40, 0x47,
        0x3e, 0x55, 0x32, 0x00, 0x40, 0xaf, 0xed, 0x39, 0x39, 0x3a, 0x00, 0x40, 0x76,
    ];
    bus.load_at(0, &prog);
    cpu.run_until_halt(&mut bus, 100);
    assert_eq!(cpu.b(), 0x00);
    assert_eq!(cpu.a(), 0xaa);
    assert_eq!(bus.z180_physical().unwrap().len(), Z180_PHYS_SIZE);
    assert_eq!(bus.z180_physical().unwrap()[0x14000], 0x55);
    assert!(bus
        .z180_mmu_info()
        .unwrap()
        .contains("bank 4000-7FFF=04000"));

    // Standard Z80 OUT (C),r writes CBR=F0h; IN r,(C) reads it back.
    bus.io_write(0x38, 0xf0);
    assert_eq!(bus.io_read(0x38), 0xf0);
    assert!(bus
        .z180_mmu_info()
        .unwrap()
        .contains("common 1 8000-FFFF=F8000"));

    // Resetting the MMU returns logical map to 0..64K while 1 MiB backing survives.
    bus.reset_z180_mmu();
    assert_eq!(bus.mem[0x4000], 0xaa);
    assert_eq!(bus.z180_physical().unwrap()[0x14000], 0x55);
}

#[test]
fn test_z180_mmu_ports_bypass_external_io() {
    struct ProbeBus {
        flat: FlatMemory,
        ext_writes: Vec<u16>,
    }
    impl Z80Bus for ProbeBus {
        fn read(&mut self, addr: u16) -> u8 {
            self.flat.read(addr)
        }
        fn write(&mut self, addr: u16, val: u8) {
            self.flat.write(addr, val);
        }
        fn io_read(&mut self, port: u16) -> u8 {
            self.flat.try_mmu_io_read(port).unwrap_or(0x12)
        }
        fn io_write(&mut self, port: u16, val: u8) {
            if !self.flat.try_mmu_io_write(port, val) {
                self.ext_writes.push(port);
            }
        }
    }

    let mut bus = ProbeBus {
        flat: FlatMemory::with_z180_mmu(),
        ext_writes: Vec::new(),
    };
    bus.io_write(0x39, 1);
    bus.io_write(0x3b, 2);
    assert_eq!(bus.ext_writes, vec![0x3b]);
    assert_eq!(bus.io_read(0x39), 1);
    assert_eq!(bus.io_read(0x3b), 0x12);
}

#[test]
fn test_z180_opcode_warns_once_on_z80_and_runs_on_z180() {
    // LD B,3; LD C,5; LD HL,0304h; MLT BC; MLT HL; RET
    let prog = [
        0x06, 0x03, 0x0e, 0x05, 0x21, 0x04, 0x03, 0xed, 0x4c, 0xed, 0x6c, 0xc9,
    ];

    let mut m_z80 = CpmMachine::with_console(Box::new(MemoryConsole::new()));
    m_z80.load_program(&prog, "").unwrap();
    let sum_z80 = m_z80.run(1000);
    assert_eq!(sum_z80.reason, StopReason::WarmBoot);
    let out = String::from_utf8_lossy(m_z80.output_bytes()).to_string();
    assert_eq!(out.matches("is a Z180 instruction").count(), 1);
    assert!(out.contains("0107: MLT BC"), "got: {out}");

    let mut m_z180 = CpmMachine::with_console(Box::new(MemoryConsole::new()));
    m_z180.set_cpu_model(CpuModel::Z180);
    m_z180.load_program(&prog, "").unwrap();
    let sum_z180 = m_z180.run(1000);
    assert_eq!(sum_z180.reason, StopReason::WarmBoot);
    assert!(m_z180.output_bytes().is_empty());
    assert_eq!(m_z180.cpu.bc(), 15);
    assert_eq!(m_z180.cpu.hl(), 12);
}

#[test]
fn test_shell_cpu_command_shows_mmu_info() {
    let dir = std::env::temp_dir().join(format!(
        "pil-z80-shell-cpu-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    let mut machine = CpmMachine::with_console(Box::new(MemoryConsole::new()));
    machine.mount_drive(0, &dir).unwrap();
    let mut shell = CpmShell::new(machine);
    shell.run_line("CPU Z180; CPU; CPU Z80");
    let out = String::from_utf8_lossy(shell.machine.output_bytes()).to_string();
    assert!(out.contains("CPU: Z180"), "got: {out}");
    assert!(out.contains("CBAR=F0 BBR=00 CBR=00"), "got: {out}");
    assert!(out.contains("CPU: Z80"), "got: {out}");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn test_ansi_screen_is_width_independent() {
    let mut a = AnsiScreen::new();
    let mut b = AnsiScreen::new();
    let mut stream = Vec::new();
    stream.extend_from_slice(b"\x1b[2J");
    stream.extend_from_slice(&[0xdb; 85]);
    stream.extend_from_slice(b"\x1b[3;5H\x1b[31mAB\x1b[0m\x1b[2C!\x1b[s\x1b[1;1HZ\x1b[u?");

    // Feed in small chunks to verify ESC sequence buffering across boundaries.
    for chunk in stream.chunks(3) {
        a.feed(chunk);
    }

    assert_eq!(a.cell(0, 79).unwrap().0, 0xdb);
    assert_eq!(a.cell(1, 4).unwrap().0, 0xdb);
    assert_eq!(a.cell(2, 4), Some((b'A', "31")));
    assert_eq!(a.cell(2, 5), Some((b'B', "31")));
    assert_eq!(a.cell(2, 8), Some((b'!', "")));
    assert_eq!(a.cell(0, 0).unwrap().0, b'Z');
    assert_eq!(a.cell(2, 9), Some((b'?', "")));

    let rendered = a.render();
    let rendered_str = String::from_utf8_lossy(&rendered);
    assert!(rendered_str.contains("\x1b[3;5H"), "got: {rendered_str}");
    b.feed(&rendered);
    for row in 0..a.rows() {
        for col in 0..a.cols() {
            if row == a.rows() - 1 && col == a.cols() - 1 {
                continue;
            }
            assert_eq!(a.cell(row, col), b.cell(row, col));
        }
    }
    assert!(a.render().is_empty());
}

#[test]
fn test_shell_play_frames_and_sauce_ansimation() {
    let dir = std::env::temp_dir().join(format!(
        "pil-z80-play-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    let u0 = dir.join("0");
    fs::create_dir_all(&u0).unwrap();

    fs::write(
        u0.join("T.ANS"),
        b"head\x1b[HAAA\x1b[HBBB\x1b[HCCC\x1aSAUCE00",
    )
    .unwrap();
    let mut sauce = Vec::with_capacity(128);
    sauce.extend_from_slice(b"SAUCE00");
    sauce.extend_from_slice(&[b' '; 87]);
    sauce.extend_from_slice(&[1, 2]);
    sauce.extend_from_slice(&[0; 32]);
    let mut ansim = vec![b'x'; 1200];
    ansim.push(0x1a);
    ansim.extend_from_slice(&sauce);
    fs::write(u0.join("S.ANS"), &ansim).unwrap();

    let mut machine = CpmMachine::with_console(Box::new(MemoryConsole::new()));
    machine.mount_drive(0, &dir).unwrap();
    let mut shell = CpmShell::new(machine);

    shell.run_line("PLAY T.ANS 200");
    let out1 = String::from_utf8_lossy(shell.machine.output_bytes()).to_string();
    assert!(out1.contains("\x1b[HAAA"), "got: {out1}");
    assert!(out1.contains("\x1b[HCCC"), "got: {out1}");
    assert!(!out1.contains("SAUCE"), "got: {out1}");
    assert!(out1.contains("\x1b[?25h"), "got: {out1}");

    let t0 = Instant::now();
    shell.run_line("PLAY S.ANS");
    assert!(t0.elapsed().as_secs_f64() < 1.0);
    let out2 = String::from_utf8_lossy(shell.machine.output_bytes()).to_string();
    assert!(!out2.contains("SAUCE"));

    shell.run_line("PLAY NOPE.ANS; PLAY T.ANS bad");
    let out3 = String::from_utf8_lossy(shell.machine.output_bytes()).to_string();
    assert!(out3.contains("NO FILE"), "got: {out3}");
    assert!(out3.contains("BAD RATE"), "got: {out3}");

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn test_console_line_editing_home_ctrl_a_and_history() {
    let mut con = MemoryConsole::new();
    let mut history = Vec::new();

    // Home (\x11\x13) jumps to start, End (\x11\x04) jumps to end.
    con.input.extend(b"bc\x11\x13a\x11\x04d\r");
    let line1 = read_edited_line(&mut con, 64, true, Some(&mut history)).unwrap();
    assert_eq!(line1, b"abcd");
    assert_eq!(history, vec!["abcd"]);

    // Ctrl-A (\x01) jumps to start; Left/Right/Delete edit in place.
    con.input.extend(b"xyz\x01!\x04\x07\x13?\r");
    let line2 = con.read_line(64, true).unwrap();
    assert_eq!(line2, b"!?xz");

    // Up arrow (\x05) recalls previous history entry.
    con.input.extend(b"\x05!\r");
    let line3 = read_edited_line(&mut con, 64, true, Some(&mut history)).unwrap();
    assert_eq!(line3, b"abcd!");

    // History navigation: Up -> last ("abcd!"), Up -> prev ("abcd"), Down -> last ("abcd!"),
    // Down -> clears line (or restores unsaved input), then Up -> still brings last ("abcd!").
    con.input.extend(b"\x05\x05\x18\x18\x05\r");
    let line4 = read_edited_line(&mut con, 64, true, Some(&mut history)).unwrap();
    assert_eq!(line4, b"abcd!");

    // Typing unsaved text, browsing Up, then returning Down restores the unsaved text.
    con.input.extend(b"draft\x05\x18!\r");
    let line5 = read_edited_line(&mut con, 64, true, Some(&mut history)).unwrap();
    assert_eq!(line5, b"draft!");
}

#[test]
fn test_command_tail_and_default_fcbs_do_not_overlap() {
    let mut m = CpmMachine::with_console(Box::new(MemoryConsole::new()));
    m.load_program(&[0xc9], "foo.txt b:bar").unwrap();
    let tail_len = usize::from(m.bus.mem[0x0080]);
    assert_eq!(tail_len, b" FOO.TXT B:BAR".len());
    assert_eq!(&m.bus.mem[0x0081..0x0081 + tail_len], b" FOO.TXT B:BAR");
    assert_eq!(&m.bus.mem[0x005c..0x0068], b"\x00FOO     TXT");
    assert_eq!(&m.bus.mem[0x006c..0x0078], b"\x02BAR        ");
}

#[test]
fn test_nordic_letters_in_default_ascii_fi_and_cp437_charsets() {
    // Default Ascii mode keeps 8-bit clean output so typed/printed öäåÄÖÅ stay intact.
    let mut con = MemoryConsole::new();
    con.write_str("öäåÄÖÅ");
    assert_eq!(con.translated_output(), "öäåÄÖÅ");
    assert_eq!(map_input_char('ä', Charset::Ascii), 0xe4);
    assert_eq!(map_input_char('ö', Charset::Ascii), 0xf6);
    assert_eq!(map_input_char('å', Charset::Ascii), 0xe5);

    // Line editing echoes 8-bit öäåÄÖÅ cleanly under default Charset::Ascii.
    let mut edit_con = MemoryConsole::new();
    edit_con.input.extend([0xf6, 0xe4, 0xe5, b'\r']);
    let edited = edit_con.read_line(64, true).unwrap();
    assert_eq!(edited, [0xf6, 0xe4, 0xe5]);
    assert_eq!(edit_con.translated_output(), "öäå\r\n");

    // CP437 translates öäåÄÖÅ to CP437 codepoints and back.
    assert_eq!(map_input_char('ä', Charset::Cp437), 0x84);
    assert_eq!(map_input_char('ö', Charset::Cp437), 0x94);
    assert_eq!(map_input_char('å', Charset::Cp437), 0x86);
    let mut cp_con = MemoryConsole::new();
    cp_con.set_charset(Charset::Cp437);
    cp_con.write_str("öäåÄÖÅ");
    assert_eq!(cp_con.translated_output(), "öäåÄÖÅ");

    // Shell CHARSET command switches live between Ascii, Fi, and Cp437.
    let machine = CpmMachine::with_console(Box::new(MemoryConsole::new()));
    let mut shell = CpmShell::new(machine);
    shell.run_line("CHARSET; CHARSET FI; CHARSET CP437; CHARSET ASCII");
    let out = shell.machine.console.as_memory().unwrap().translated_output();
    assert!(out.contains("Charset: Ascii"), "got: {out}");
    assert!(out.contains("Charset: Fi"), "got: {out}");
    assert!(out.contains("Charset: Cp437"), "got: {out}");
}
