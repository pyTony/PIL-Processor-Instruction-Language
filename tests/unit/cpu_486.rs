//! 486DX unit tests: CpuModel profile, EFLAGS.AC (bit 18) across
//! PUSHFD/POPFD/IRETD/TSS task switches, 486DX instructions (BSWAP, XADD,
//! CMPXCHG, INVLPG, INVD, WBINVD), generated-Rust parity, and x86-64 oracle.
use super::*;
use crate::address::{CpuModel, SegmentAccess, SegmentCache};
use crate::dos::LoadedOps;
use crate::interrupt::{deliver, Event};
use crate::task::{switch, Entry};

fn setup_cpu(bytes: &[u8], cpu_model: CpuModel, big_code: bool, big_stack: bool) -> (guest::Image, Ram, Cpu) {
    let (mut image, _) = guest::Image::load(bytes).unwrap();
    image.cpu_model = cpu_model;
    let mut ram = Ram::new(0x20000);
    ram.write_bytes(0x100, bytes).unwrap();
    if big_code {
        image.real_mode = false;
        image.msw = 0x11;
        image.segments[1] = SegmentCache {
            base: 0,
            limit: 0xffff_ffff,
            access: SegmentAccess::Code { readable: true, conforming: false, big: true, dpl: 0 },
        };
    }
    if big_stack {
        image.segments[2] = SegmentCache {
            base: 0,
            limit: 0xffff_ffff,
            access: SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl: 0 },
        };
    } else {
        image.segments[2] = SegmentCache::real_mode(0);
    }
    let cpu = Cpu {
        regs: [0, 0, 0, 0, 0x8000, 0, 0, 0],
        eflags: 0x0202,
        undefined_flags: 0,
        eip: 0x100,
    };
    (image, ram, cpu)
}

fn step_one(image: &mut guest::Image, ram: &mut Ram, cpu: &mut Cpu) -> Result<(), ExecError> {
    let decoded = image.decode(ram, cpu.eip).unwrap();
    let guest::Operation::Pil { program, dst, src, flow, address } = decoded.operation else {
        panic!("expected PIL operation, got {:?}", decoded.label);
    };
    let mut machine = image.segment_state();
    let res = execute_machine(&program, cpu, dst, src, flow, ram, address, &mut machine);
    if res.is_ok() {
        image.set_segment_state(machine);
    }
    res
}

#[test]
fn eflags_ac_probe_distinguishes_386_from_486dx() {
    // Classic 386 vs 486 detection sequence in 32-bit operand mode:
    // 66 9C             pushfd
    // 66 58             pop eax
    // 66 89 C1          mov ecx, eax
    // 66 35 00 00 04 00 xor eax, 0x40000
    // 66 50             push eax
    // 66 9D             popfd
    // 66 9C             pushfd
    // 66 58             pop eax
    // 66 31 C8          xor eax, ecx
    // 66 51             push ecx
    // 66 9D             popfd
    let probe = [
        0x66, 0x9c,
        0x66, 0x58,
        0x66, 0x89, 0xc1,
        0x66, 0x35, 0x00, 0x00, 0x04, 0x00,
        0x66, 0x50,
        0x66, 0x9d,
        0x66, 0x9c,
        0x66, 0x58,
        0x66, 0x31, 0xc8,
        0x66, 0x51,
        0x66, 0x9d,
    ];
    for (model, expected_ac) in [(CpuModel::I386, 0u32), (CpuModel::I486Dx, 0x40000u32)] {
        let (mut image, mut ram, mut cpu) = setup_cpu(&probe, model, false, false);
        let end = 0x100 + probe.len() as u32;
        while cpu.eip < end {
            step_one(&mut image, &mut ram, &mut cpu).unwrap();
        }
        assert_eq!(cpu.regs[0] & 0x40000, expected_ac, "model={model:?}");
        // Final PUSH ECX; POPFD restored AC back to 0.
        assert_eq!(cpu.eflags & 0x40000, 0, "model={model:?}");
    }
}

#[test]
fn popf16_and_iret16_preserve_ac_while_popfd_toggles_it() {
    // 66 68 02 02 04 00  push dword 0x40202
    // 66 9D              popfd
    // 68 46 02           push word 0x0246
    // 9D                 popf (16-bit: preserves AC)
    // 9C                 pushf (16-bit: pushes low 16 bits only)
    let code = [
        0x66, 0x68, 0x02, 0x02, 0x04, 0x00,
        0x66, 0x9d,
        0x68, 0x46, 0x02,
        0x9d,
        0x9c,
    ];
    let (mut image, mut ram, mut cpu) = setup_cpu(&code, CpuModel::I486Dx, false, false);
    let end = 0x100 + code.len() as u32;
    while cpu.eip < end {
        step_one(&mut image, &mut ram, &mut cpu).unwrap();
    }
    assert_ne!(cpu.eflags & 0x40000, 0, "16-bit POPF must preserve AC");
    assert_eq!(cpu.eflags & 0xff, 0x46);
    let pushed16 = ram.load(cpu.regs[4], MemWidth::Word).unwrap();
    assert_eq!(pushed16 & 0xff, 0x46);

    // 16-bit IRET preserves AC on 486DX too.
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0xcf], CpuModel::I486Dx, false, false);
    cpu.eflags |= 0x40000;
    ram.store(0x8000, MemWidth::Word, 0x0150).unwrap();
    ram.store(0x8002, MemWidth::Word, 0x0000).unwrap();
    ram.store(0x8004, MemWidth::Word, 0x0202).unwrap();
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.eip, 0x150);
    assert_ne!(cpu.eflags & 0x40000, 0, "16-bit IRET must preserve AC");
}

#[test]
fn iretd_restores_ac_in_real_protected_and_v86_modes() {
    // Real mode IRETD (66 CF)
    for (model, expect_set) in [(CpuModel::I386, false), (CpuModel::I486Dx, true)] {
        let (mut image, mut ram, mut cpu) = setup_cpu(&[0x66, 0xcf], model, false, false);
        ram.store(0x8000, MemWidth::Dword, 0x0120).unwrap();
        ram.store(0x8004, MemWidth::Dword, 0x0000).unwrap();
        ram.store(0x8008, MemWidth::Dword, 0x0004_0202).unwrap();
        step_one(&mut image, &mut ram, &mut cpu).unwrap();
        assert_eq!(cpu.eip, 0x120);
        assert_eq!(cpu.eflags & 0x40000 != 0, expect_set, "real IRETD {model:?}");
    }

    // Protected mode IRETD (CF in 32-bit CS) at CPL 0 and CPL 3
    for dpl in [0u8, 3u8] {
        for (model, expect_set) in [(CpuModel::I386, false), (CpuModel::I486Dx, true)] {
            let (mut image, mut ram, mut cpu) = setup_cpu(&[0xcf], model, true, true);
            let sel = 0x08 | u16::from(dpl);
            let dsel = 0x10 | u16::from(dpl);
            image.selectors = [dsel, sel, dsel, dsel, dsel, dsel];
            image.segments[1].access = SegmentAccess::Code { readable: true, conforming: false, big: true, dpl };
            image.segments[2].access = SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl };
            // GDT with descriptor 08h (code) and 10h (data) at DPL `dpl`
            image.tables[0] = (0x20, 0x1000);
            let access_code = 0x9au64 | (u64::from(dpl) << 5);
            let access_data = 0x92u64 | (u64::from(dpl) << 5);
            let desc_code = 0x00cf_0000_0000_ffffu64 | (access_code << 40);
            let desc_data = 0x00cf_0000_0000_ffffu64 | (access_data << 40);
            ram.store(0x1008, MemWidth::Dword, desc_code as u32).unwrap();
            ram.store(0x100c, MemWidth::Dword, (desc_code >> 32) as u32).unwrap();
            ram.store(0x1010, MemWidth::Dword, desc_data as u32).unwrap();
            ram.store(0x1014, MemWidth::Dword, (desc_data >> 32) as u32).unwrap();
            ram.store(0x8000, MemWidth::Dword, 0x0140).unwrap();
            ram.store(0x8004, MemWidth::Dword, u32::from(sel)).unwrap();
            ram.store(0x8008, MemWidth::Dword, 0x0004_0202).unwrap();
            step_one(&mut image, &mut ram, &mut cpu).unwrap();
            assert_eq!(cpu.eip, 0x140);
            assert_eq!(cpu.eflags & 0x40000 != 0, expect_set, "PM CPL {dpl} IRETD {model:?}");
        }
    }

    // V86 mode IRETD with IOPL 3 (66 CF)
    for (model, expect_set) in [(CpuModel::I386, false), (CpuModel::I486Dx, true)] {
        let (mut image, mut ram, mut cpu) = setup_cpu(&[0x66, 0xcf], model, false, false);
        image.real_mode = false;
        image.msw = 0x11;
        image.segments = [0u16; 6].map(SegmentCache::v86);
        cpu.eflags = 0x0002_3202; // VM=1, IOPL=3
        ram.store(0x8000, MemWidth::Dword, 0x0130).unwrap();
        ram.store(0x8004, MemWidth::Dword, 0x0000).unwrap();
        ram.store(0x8008, MemWidth::Dword, 0x0006_3202).unwrap();
        step_one(&mut image, &mut ram, &mut cpu).unwrap();
        assert_eq!(cpu.eip, 0x130);
        assert_eq!(cpu.eflags & 0x40000 != 0, expect_set, "V86 IRETD {model:?}");
        assert_ne!(cpu.eflags & 0x20000, 0);
    }
}

#[test]
fn tss_task_switch_handles_eflags_ac_by_cpu_model() {
    for (model, expect_ac) in [(CpuModel::I386, false), (CpuModel::I486Dx, true)] {
        let (mut image, mut ram, mut cpu) = setup_cpu(&[0x90], model, true, true);
        image.tables[0] = (0x40, 0x1000);
        // 08h: flat 32-bit code, 10h: flat 32-bit data, 18h: old TSS (busy), 20h: new TSS (avail)
        let code = 0x00cf_9a00_0000_ffffu64;
        let data = 0x00cf_9200_0000_ffffu64;
        let old_tss = 0x0000_8b00_2000_0067u64;
        let new_tss = 0x0000_8900_2100_0067u64;
        for (idx, desc) in [(1, code), (2, data), (3, old_tss), (4, new_tss)] {
            ram.store(0x1000 + idx * 8, MemWidth::Dword, desc as u32).unwrap();
            ram.store(0x1000 + idx * 8 + 4, MemWidth::Dword, (desc >> 32) as u32).unwrap();
        }
        image.ldt_tr[1] = crate::address::SystemSegment { selector: 0x18, base: 0x2000, limit: 0x67, kind: 0x0b };
        // Populate new TSS at 0x2100: EIP=0x150, EFLAGS=0x40202, ESP=0x9000, CS=0x08, DS/ES/SS/FS/GS=0x10
        ram.store(0x2120, MemWidth::Dword, 0x150).unwrap();
        ram.store(0x2124, MemWidth::Dword, 0x0004_0202).unwrap();
        ram.store(0x2138, MemWidth::Dword, 0x9000).unwrap();
        for (off, sel) in [(0x48, 0x10), (0x4c, 0x08), (0x50, 0x10), (0x54, 0x10), (0x58, 0x10), (0x5c, 0x10)] {
            ram.store(0x2100 + off, MemWidth::Word, sel).unwrap();
        }
        let state = image.segment_state();
        let transfer = switch(&state, &ram, &cpu.regs, cpu.eflags, 0x105, 0x20, Entry::Jump, None, 0, 0x100).unwrap();
        let mut next = state;
        transfer.commit(&mut cpu.regs, &mut cpu.eflags, &mut cpu.undefined_flags, &mut cpu.eip, &mut next, &mut ram).unwrap();
        assert_eq!(cpu.eip, 0x150);
        assert_eq!(cpu.eflags & 0x40000 != 0, expect_ac, "TSS {model:?}");
    }

    // Also verify deliver() works cleanly with an AC-setting IRETD frame.
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x90], CpuModel::I486Dx, true, true);
    image.tables = [(0x20, 0x1000), (0x200, 0x3000)];
    let code = 0x00cf_9a00_0000_ffffu64;
    let data = 0x00cf_9200_0000_ffffu64;
    ram.store(0x1008, MemWidth::Dword, code as u32).unwrap();
    ram.store(0x100c, MemWidth::Dword, (code >> 32) as u32).unwrap();
    ram.store(0x1010, MemWidth::Dword, data as u32).unwrap();
    ram.store(0x1014, MemWidth::Dword, (data >> 32) as u32).unwrap();
    image.selectors = [0x10, 0x08, 0x10, 0x10, 0x10, 0x10];
    let gate = 0x0000_8e00_0008_0200u64; // INT386 to 0x08:0x0200
    ram.store(0x3000 + 3 * 8, MemWidth::Dword, gate as u32).unwrap();
    ram.store(0x3000 + 3 * 8 + 4, MemWidth::Dword, (gate >> 32) as u32).unwrap();
    cpu.eflags = 0x0004_0202;
    deliver(&mut cpu, &mut image, &mut ram, Event::software(3, 0x101)).unwrap();
    let pushed_flags = ram.load(cpu.regs[4] + 8, MemWidth::Dword).unwrap();
    assert_eq!(pushed_flags & 0x40000, 0x40000);
}

#[test]
fn decode_cache_and_code_context_distinguish_386_from_486dx() {
    let bytes = [0x66, 0x9c]; // PUSHFD
    let (image, ram, _cpu) = setup_cpu(&bytes, CpuModel::I386, false, false);
    let mut cache = crate::cache::DecodeCache::default();
    let d386 = cache.fetch(&image, &ram, 0x100).unwrap();
    let guest::Operation::Pil { program: p386, .. } = &d386.operation else { panic!() };
    let mut other = image.clone();
    other.cpu_model = CpuModel::I486Dx;
    assert!(!image.same_code_context(&other));
    let d486 = cache.fetch(&other, &ram, 0x100).unwrap();
    let guest::Operation::Pil { program: p486, .. } = &d486.operation else { panic!() };
    assert_eq!(cache.stats().misses, 2);
    let (_, c386) = crate::precompiled::shape(p386);
    let (_, c486) = crate::precompiled::shape(p486);
    assert_ne!(c386, c486);
}

#[test]
fn dos_session_and_config_wire_486dx_and_integrated_fpu() {
    // 1. LoadedOps::select_cpu(I486Dx) enables FPU, BDA bit 1, MSW ET|MP, and rejects select_fpu(false)
    let mut loaded = dos::load(&[0xcd, 0x20], "CPU486.COM").unwrap();
    assert_eq!(loaded.image.cpu_model, CpuModel::I386);
    assert!(!loaded.fpu.available());
    loaded.select_cpu(CpuModel::I486Dx).unwrap();
    assert_eq!(loaded.image.cpu_model, CpuModel::I486Dx);
    assert!(loaded.fpu.available());
    let eq = loaded.ram.load(0x410, MemWidth::Word).unwrap();
    assert_ne!(eq & 2, 0);
    assert_eq!(loaded.image.msw & 0x16, 0x12);
    assert!(loaded.select_fpu(false).is_err());

    // 2. Session command `cpu 486dx` before start, snapshot, and rejection after run
    let loaded = dos::load(&[0x90, 0xb8, 0x00, 0x4c, 0xcd, 0x21], "SESS486.COM").unwrap();
    let mut session = dos::session::Session::new(loaded);
    let (reply, _) = session.command(1, "cpu 486dx").unwrap();
    assert!(reply.contains("\"ok\":true"), "{reply}");
    let (snap, _) = session.command(2, "snapshot").unwrap();
    assert!(snap.contains("\"cpu_model\":\"486dx\""), "{snap}");
    assert!(snap.contains("\"fpu_present\":true"), "{snap}");
    let (run_reply, _) = session.command(3, "run 10").unwrap();
    assert!(run_reply.contains("\"ok\":true"), "{run_reply}");
    let (late_reply, _) = session.command(4, "cpu 386").unwrap();
    assert!(late_reply.contains("\"ok\":false"), "{late_reply}");

    // 3. Config parser accepts `cpu=486dx`, rejects invalid values, rejects `cpu=486dx` + `fpu=none`
    let root = std::env::temp_dir().join(format!("pil-cpu-config-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let ok_path = root.join("ok.conf");
    std::fs::write(&ok_path, "cpu=486dx\n").unwrap();
    let settings = crate::dos_config::console_settings(Some(ok_path.to_str().unwrap())).unwrap();
    assert_eq!(settings.cpu, Some(CpuModel::I486Dx));

    let bad_path = root.join("bad.conf");
    std::fs::write(&bad_path, "cpu=invalid\n").unwrap();
    assert!(crate::dos_config::console_settings(Some(bad_path.to_str().unwrap())).is_err());

    let conflict_path = root.join("conflict.conf");
    std::fs::write(&conflict_path, "cpu=486dx\nfpu=none\n").unwrap();
    assert!(crate::dos_config::console_settings(Some(conflict_path.to_str().unwrap())).is_err());
    std::fs::remove_dir_all(&root).unwrap();
}

const ARITH_6_FLAGS: u32 = 0x08d5; // CF | PF | AF | ZF | SF | OF

fn make_pm_paged_ram(cpu_model: CpuModel, bytes: &[u8], dpl: u8, v86: bool) -> (guest::Image, Ram, Cpu) {
    let (mut image, mut ram, mut cpu) = setup_cpu(bytes, cpu_model, !v86, !v86);
    image.real_mode = false;
    image.msw = 0x11;
    image.controls[0] = 0x8000_0011;
    image.controls[1] = 0x10000;
    image.paging = true;
    if v86 {
        image.segments = [SegmentCache::v86(0); 6];
        cpu.eflags = 0x0002_0202;
    } else {
        let code_access = SegmentAccess::Code { readable: true, conforming: false, big: true, dpl };
        let data_access = SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl };
        image.segments = [SegmentCache { base: 0, limit: 0xffff_ffff, access: data_access }; 6];
        image.segments[1] = SegmentCache { base: 0, limit: 0xffff_ffff, access: code_access };
    }
    // PDE[0] -> PT at 0x11000 (present, writable, user).
    ram.store(0x10000, MemWidth::Dword, 0x11007).unwrap();
    // PTE[0] -> 0x00000 (code/stack), PTE[2] -> 0x02000, PTE[3] -> 0x03000; PTE[9] left 0.
    ram.store(0x11000, MemWidth::Dword, 0x00007).unwrap();
    ram.store(0x11000 + 2 * 4, MemWidth::Dword, 0x02007).unwrap();
    ram.store(0x11000 + 3 * 4, MemWidth::Dword, 0x03007).unwrap();
    ram.set_paging(Some(memory::Paging { directory: 0x10000, user: dpl == 3 || v86, wp: false }));
    (image, ram, cpu)
}

#[test]
fn i386_rejects_486_instructions() {
    let cases: &[(&str, &[u8])] = &[
        ("BSWAP EAX", &[0x0f, 0xc8]),
        ("BSWAP EDI", &[0x0f, 0xcf]),
        ("XADD AL, CL", &[0x0f, 0xc0, 0xc8]),
        ("XADD [0x1000], ECX", &[0x0f, 0xc1, 0x0e, 0x00, 0x10]),
        ("CMPXCHG CL, AL", &[0x0f, 0xb0, 0xc1]),
        ("CMPXCHG [0x1000], EDX", &[0x0f, 0xb1, 0x16, 0x00, 0x10]),
        ("INVLPG [0x1000]", &[0x0f, 0x01, 0x3e, 0x00, 0x10]),
        ("INVD", &[0x0f, 0x08]),
        ("WBINVD", &[0x0f, 0x09]),
        ("LOCK XADD [0x1000], ECX", &[0xf0, 0x0f, 0xc1, 0x0e, 0x00, 0x10]),
        ("LOCK CMPXCHG [0x1000], EDX", &[0xf0, 0x0f, 0xb1, 0x16, 0x00, 0x10]),
    ];
    for (name, bytes) in cases {
        let (image, ram, cpu) = setup_cpu(bytes, CpuModel::I386, true, true);
        let err = image.decode(&ram, cpu.eip).unwrap_err();
        assert!(matches!(err, guest::GuestError::Decode(_)), "386 should reject {name}, got {err:?}");
    }
}

#[test]
fn bswap_32_and_16_semantics() {
    let preserved_flags = 0x0004_0202 | ARITH_6_FLAGS;
    for reg in 0..8 {
        let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xc8 + reg as u8], CpuModel::I486Dx, true, true);
        cpu.regs = [0x1111_1111; 8];
        cpu.regs[reg] = 0x1234_5678;
        cpu.eflags = preserved_flags;
        cpu.undefined_flags = 0x15;
        step_one(&mut image, &mut ram, &mut cpu).unwrap();
        assert_eq!(cpu.regs[reg], 0x7856_3412, "reg {reg}");
        for other in 0..8 {
            if other != reg {
                assert_eq!(cpu.regs[other], 0x1111_1111);
            }
        }
        assert_eq!(cpu.eflags, preserved_flags);
        assert_eq!(cpu.undefined_flags, 0x15);
    }

    // 16-bit BSWAP zeroes low 16 bits while preserving high 16 bits and flags.
    for (big_code, bytes) in [(true, &[0x66, 0x0f, 0xc8][..]), (false, &[0x0f, 0xc8][..])] {
        let (mut image, mut ram, mut cpu) = setup_cpu(bytes, CpuModel::I486Dx, big_code, big_code);
        cpu.regs[0] = 0xabcd_1234;
        cpu.eflags = preserved_flags;
        step_one(&mut image, &mut ram, &mut cpu).unwrap();
        assert_eq!(cpu.regs[0], 0xabcd_0000);
        assert_eq!(cpu.eflags, preserved_flags);
    }

    // LOCK BSWAP is invalid even on 486DX.
    let (image, ram, cpu) = setup_cpu(&[0xf0, 0x0f, 0xc8], CpuModel::I486Dx, true, true);
    assert!(image.decode(&ram, cpu.eip).is_err());
}

#[test]
fn xadd_register_memory_flags_and_fault_rollback() {
    // 32-bit XADD EAX, EBX (0F C1 D8): 0x7fff_ffff + 1 -> 0x8000_0000, old EAX -> EBX.
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xc1, 0xd8], CpuModel::I486Dx, true, true);
    cpu.regs[0] = 0x7fff_ffff;
    cpu.regs[3] = 1;
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.regs[0], 0x8000_0000);
    assert_eq!(cpu.regs[3], 0x7fff_ffff);
    assert_eq!(cpu.eflags & ARITH_6_FLAGS, 0x0894); // OF | SF | AF | PF

    // Self-register 32-bit XADD EAX, EAX (0F C1 C0): doubles EAX without InvalidBinding.
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xc1, 0xc0], CpuModel::I486Dx, true, true);
    cpu.regs[0] = 0x1122_3344;
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.regs[0], 0x2244_6688);
    assert_eq!(cpu.eflags & ARITH_6_FLAGS, 0x0004); // PF (0x88 has even parity)

    // 16-bit XADD AX, CX (0F C1 C8): preserves upper 16 bits of both registers.
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xc1, 0xc8], CpuModel::I486Dx, false, false);
    cpu.regs[0] = 0xaa55_8000;
    cpu.regs[1] = 0xbb66_8000;
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.regs[0], 0xaa55_0000);
    assert_eq!(cpu.regs[1], 0xbb66_8000);
    assert_eq!(cpu.eflags & ARITH_6_FLAGS, 0x0845); // OF | ZF | PF | CF

    // 8-bit XADD AL, AL (0F C0 C0), XADD AH, AL (0F C0 C4), and XADD AL, AH (0F C0 E0).
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xc0, 0xc0], CpuModel::I486Dx, true, true);
    cpu.regs[0] = 0x1234_5680;
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.regs[0], 0x1234_5600);
    assert_eq!(cpu.eflags & ARITH_6_FLAGS, 0x0845);

    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xc0, 0xc4], CpuModel::I486Dx, true, true);
    cpu.regs[0] = 0x1122_1234; // AH=0x12, AL=0x34 -> AH=0x46, AL=0x12
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.regs[0], 0x1122_4612);

    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xc0, 0xe0], CpuModel::I486Dx, true, true);
    cpu.regs[0] = 0x1122_1234; // AL=0x34, AH=0x12 -> AL=0x46, AH=0x34
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.regs[0], 0x1122_3446);

    // Memory XADD [0x1000], ECX with and without LOCK in 32-bit mode, plus readonly fault rollback.
    let flat_ds = SegmentCache {
        base: 0,
        limit: 0xffff_ffff,
        access: SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl: 0 },
    };
    for locked in [false, true] {
        let bytes: &[u8] = if locked {
            &[0xf0, 0x0f, 0xc1, 0x0d, 0x00, 0x10, 0x00, 0x00]
        } else {
            &[0x0f, 0xc1, 0x0d, 0x00, 0x10, 0x00, 0x00]
        };
        let (mut image, mut ram, mut cpu) = setup_cpu(bytes, CpuModel::I486Dx, true, true);
        image.segments[3] = flat_ds;
        ram.store(0x1000, MemWidth::Dword, 0x0000_000f).unwrap();
        cpu.regs[1] = 0x0000_0001;
        step_one(&mut image, &mut ram, &mut cpu).unwrap();
        assert_eq!(ram.load(0x1000, MemWidth::Dword).unwrap(), 0x0000_0010);
        assert_eq!(cpu.regs[1], 0x0000_000f);
        assert_eq!(cpu.eflags & ARITH_6_FLAGS, 0x0010); // AF
    }

    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xc1, 0x0d, 0x00, 0x10, 0x00, 0x00], CpuModel::I486Dx, true, true);
    image.segments[3] = flat_ds;
    ram.store(0x1000, MemWidth::Dword, 0x1234_5678).unwrap();
    ram.protect(0x1000, 4).unwrap();
    cpu.regs[1] = 0x9abc_def0;
    let saved = (cpu.clone(), image.clone());
    assert!(matches!(step_one(&mut image, &mut ram, &mut cpu), Err(ExecError::MemoryAccess { write: true, .. })));
    assert_eq!((cpu, image), saved);
    assert_eq!(ram.load(0x1000, MemWidth::Dword).unwrap(), 0x1234_5678);

    // LOCK XADD reg, reg is invalid.
    let (image, ram, cpu) = setup_cpu(&[0xf0, 0x0f, 0xc1, 0xd8], CpuModel::I486Dx, true, true);
    assert!(image.decode(&ram, cpu.eip).is_err());
}

#[test]
fn cmpxchg_register_memory_flags_and_fault_rollback() {
    let flat_ds = SegmentCache {
        base: 0,
        limit: 0xffff_ffff,
        access: SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl: 0 },
    };
    // 32-bit register match: CMPXCHG EBX, ECX (0F B1 CB). EAX == EBX -> EBX = ECX, ZF = 1.
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xb1, 0xcb], CpuModel::I486Dx, true, true);
    cpu.regs[0] = 0xdead_beef;
    cpu.regs[3] = 0xdead_beef;
    cpu.regs[1] = 0xcafe_babe;
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.regs[0], 0xdead_beef);
    assert_eq!(cpu.regs[3], 0xcafe_babe);
    assert_eq!(cpu.regs[1], 0xcafe_babe);
    assert_eq!(cpu.eflags & ARITH_6_FLAGS, 0x0044); // ZF | PF

    // 32-bit register mismatch: CMPXCHG EBX, ECX (0F B1 CB). EAX != EBX -> EAX = EBX, EBX unchanged.
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xb1, 0xcb], CpuModel::I486Dx, true, true);
    cpu.regs[0] = 0x8000_0000;
    cpu.regs[3] = 1;
    cpu.regs[1] = 0xcafe_babe;
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.regs[0], 1);
    assert_eq!(cpu.regs[3], 1);
    assert_eq!(cpu.eflags & ARITH_6_FLAGS, 0x0814); // OF | AF | PF (0x80000000 - 1 = 0x7fffffff)

    // 16-bit match & mismatch preserve high bits of EAX and destination.
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xb1, 0xcb], CpuModel::I486Dx, false, false);
    cpu.regs[0] = 0x1234_0010;
    cpu.regs[3] = 0x5678_0020;
    cpu.regs[1] = 0x9abc_00ff;
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.regs[0], 0x1234_0020);
    assert_eq!(cpu.regs[3], 0x5678_0020);
    assert_eq!(cpu.eflags & ARITH_6_FLAGS, 0x0085); // SF | PF | CF (0x10 - 0x20 = 0xfff0)

    // 8-bit high-byte combinations: CMPXCHG BH, AH (0F B0 E7), CMPXCHG AH, AL (0F B0 C4),
    // CMPXCHG AL, AH (0F B0 E0), CMPXCHG AL, AL (0F B0 C0).
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xb0, 0xe7], CpuModel::I486Dx, true, true);
    cpu.regs[0] = 0x1122_7755; // AH=0x77, AL=0x55
    cpu.regs[3] = 0x3344_5566; // BH=0x55, BL=0x66 (BH == AL)
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.regs[3], 0x3344_7766); // BH <- AH (0x77)
    assert_eq!(cpu.regs[0], 0x1122_7755);

    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xb0, 0xe7], CpuModel::I486Dx, true, true);
    cpu.regs[0] = 0x1122_7710; // AL=0x10
    cpu.regs[3] = 0x3344_9966; // BH=0x99 (BH != AL)
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.regs[0], 0x1122_7799); // AL <- BH (0x99)
    assert_eq!(cpu.regs[3], 0x3344_9966);

    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xb0, 0xc4], CpuModel::I486Dx, true, true);
    cpu.regs[0] = 0x1122_3344; // AL=0x44, AH=0x33 (AH != AL -> AL <- AH)
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.regs[0], 0x1122_3333);

    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xb0, 0xe0], CpuModel::I486Dx, true, true);
    cpu.regs[0] = 0x1122_7777; // AL=0x77, AH=0x77 (match)
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.regs[0], 0x1122_7777);
    assert_eq!(cpu.eflags & 0x40, 0x40);

    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xb0, 0xc0], CpuModel::I486Dx, true, true);
    cpu.regs[0] = 0x1122_3344;
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.regs[0], 0x1122_3344);
    assert_eq!(cpu.eflags & 0x40, 0x40);

    // Memory CMPXCHG [0x1000], ECX match & mismatch with LOCK prefix, plus 8-bit AH source.
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0xf0, 0x0f, 0xb1, 0x0d, 0x00, 0x10, 0x00, 0x00], CpuModel::I486Dx, true, true);
    image.segments[3] = flat_ds;
    ram.store(0x1000, MemWidth::Dword, 0xaaaa_bbbb).unwrap();
    cpu.regs[0] = 0xaaaa_bbbb;
    cpu.regs[1] = 0x1234_5678;
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(ram.load(0x1000, MemWidth::Dword).unwrap(), 0x1234_5678);
    assert_eq!(cpu.regs[0], 0xaaaa_bbbb);
    assert_eq!(cpu.eflags & 0x40, 0x40);

    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xb0, 0x25, 0x00, 0x10, 0x00, 0x00], CpuModel::I486Dx, true, true);
    image.segments[3] = flat_ds;
    ram.store(0x1000, MemWidth::Byte, 0x88).unwrap();
    cpu.regs[0] = 0x0000_aa88; // AL == 0x88, AH == 0xaa
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(ram.load(0x1000, MemWidth::Byte).unwrap(), 0xaa);

    // Read-only memory faults on BOTH match and mismatch with full rollback (no EAX or flag write on mismatch!).
    for eax_val in [0x2222_3333u32, 0x9999_9999u32] {
        let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xb1, 0x0d, 0x00, 0x10, 0x00, 0x00], CpuModel::I486Dx, true, true);
        image.segments[3] = flat_ds;
        ram.store(0x1000, MemWidth::Dword, 0x2222_3333).unwrap();
        ram.protect(0x1000, 4).unwrap();
        cpu.regs[0] = eax_val;
        cpu.regs[1] = 0x4444_5555;
        cpu.eflags = 0x0202;
        let saved = (cpu.clone(), image.clone());
        assert!(matches!(step_one(&mut image, &mut ram, &mut cpu), Err(ExecError::MemoryAccess { write: true, .. })));
        assert_eq!((cpu, image), saved);
        assert_eq!(ram.load(0x1000, MemWidth::Dword).unwrap(), 0x2222_3333);
    }

    // LOCK CMPXCHG reg, reg is invalid.
    let (image, ram, cpu) = setup_cpu(&[0xf0, 0x0f, 0xb1, 0xcb], CpuModel::I486Dx, true, true);
    assert!(image.decode(&ram, cpu.eip).is_err());
}

#[test]
fn invlpg_evicts_single_page_and_checks_privilege() {
    // 1. Paged PM CPL 0: INVLPG [0x2000] evicts 0x2000 from TLB while keeping 0x3000 cached and flags preserved.
    let (mut image, mut ram, mut cpu) = make_pm_paged_ram(CpuModel::I486Dx, &[0x0f, 0x01, 0x3d, 0x00, 0x20, 0x00, 0x00], 0, false);
    ram.store(0x2000, MemWidth::Byte, 0xaa).unwrap();
    ram.store(0x3000, MemWidth::Byte, 0xbb).unwrap();
    assert_eq!(ram.load(0x3000, MemWidth::Byte).unwrap(), 0xbb);
    assert_eq!(ram.load(0x2000, MemWidth::Byte).unwrap(), 0xaa);
    assert!(ram.tlb_contains(0x2000));
    assert!(ram.tlb_contains(0x3000));
    let preserved = 0x0004_0202 | ARITH_6_FLAGS;
    cpu.eflags = preserved;
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert!(!ram.tlb_contains(0x2000));
    assert!(ram.tlb_contains(0x3000));
    assert_eq!(cpu.eflags, preserved);

    // 2. Real mode INVLPG [0x2000] also succeeds cleanly (CPL == 0) preserving flags.
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0x01, 0x3e, 0x00, 0x20], CpuModel::I486Dx, false, false);
    cpu.eflags = 0x0246;
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.eflags, 0x0246);

    // 3. Unmapped linear address (PTE[9] = 0): INVLPG never raises #PF.
    let (mut image, mut ram, mut cpu) = make_pm_paged_ram(CpuModel::I486Dx, &[0x0f, 0x01, 0x3d, 0x00, 0x90, 0x00, 0x00], 0, false);
    step_one(&mut image, &mut ram, &mut cpu).unwrap();

    // 4. CPL 3 and V86 raise #GP(0).
    let (mut image, mut ram, mut cpu) = make_pm_paged_ram(CpuModel::I486Dx, &[0x0f, 0x01, 0x3d, 0x00, 0x20, 0x00, 0x00], 3, false);
    assert_eq!(step_one(&mut image, &mut ram, &mut cpu), Err(ExecError::GeneralProtection { eip: 0x100, error_code: 0 }));

    let (mut image, mut ram, mut cpu) = make_pm_paged_ram(CpuModel::I486Dx, &[0x0f, 0x01, 0x3e, 0x00, 0x20], CpuModel::I486Dx as u8 * 0 + 3, true);
    assert_eq!(step_one(&mut image, &mut ram, &mut cpu), Err(ExecError::GeneralProtection { eip: 0x100, error_code: 0 }));

    // 5. Register operand (0F 01 F8) and LOCK INVLPG are rejected at decode.
    let (image, ram, cpu) = setup_cpu(&[0x0f, 0x01, 0xf8], CpuModel::I486Dx, true, true);
    assert!(image.decode(&ram, cpu.eip).is_err());
    let (image, ram, cpu) = setup_cpu(&[0xf0, 0x0f, 0x01, 0x3d, 0x00, 0x20, 0x00, 0x00], CpuModel::I486Dx, true, true);
    assert!(image.decode(&ram, cpu.eip).is_err());
}

#[test]
fn invd_and_wbinvd_privilege_and_noop() {
    for second in [0x08u8, 0x09u8] {
        // Real mode & PM CPL 0 succeed as flag/register-preserving no-ops.
        let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, second], CpuModel::I486Dx, false, false);
        cpu.regs = [0x1122_3344; 8];
        cpu.eflags = 0x0004_02d7;
        step_one(&mut image, &mut ram, &mut cpu).unwrap();
        assert_eq!(cpu.regs, [0x1122_3344; 8]);
        assert_eq!(cpu.eflags, 0x0004_02d7);

        let (mut image, mut ram, mut cpu) = make_pm_paged_ram(CpuModel::I486Dx, &[0x0f, second], 0, false);
        step_one(&mut image, &mut ram, &mut cpu).unwrap();

        // CPL 3 and V86 raise #GP(0).
        let (mut image, mut ram, mut cpu) = make_pm_paged_ram(CpuModel::I486Dx, &[0x0f, second], 3, false);
        assert_eq!(step_one(&mut image, &mut ram, &mut cpu), Err(ExecError::GeneralProtection { eip: 0x100, error_code: 0 }));

        let (mut image, mut ram, mut cpu) = make_pm_paged_ram(CpuModel::I486Dx, &[0x0f, second], 3, true);
        assert_eq!(step_one(&mut image, &mut ram, &mut cpu), Err(ExecError::GeneralProtection { eip: 0x100, error_code: 0 }));

        // LOCK is rejected at decode.
        let (image, ram, cpu) = setup_cpu(&[0xf0, 0x0f, second], CpuModel::I486Dx, true, true);
        assert!(image.decode(&ram, cpu.eip).is_err());
    }
}

#[test]
fn emitted_486_instructions_match_interpreter() {
    use std::{fs, process::Command, time::{SystemTime, UNIX_EPOCH}};
    struct Case {
        name: &'static str,
        bytes: &'static [u8],
        regs: [u32; 8],
        mem: Option<(u32, u32)>,
        paged: bool,
    }
    let cases = [
        Case { name: "bswap", bytes: &[0x0f, 0xca], regs: [0, 0, 0x1234_5678, 0, 0x8000, 0, 0, 0], mem: None, paged: false },
        Case { name: "xadd_reg", bytes: &[0x0f, 0xc1, 0xd8], regs: [0x7fff_ffff, 0, 0, 1, 0x8000, 0, 0, 0], mem: None, paged: false },
        Case { name: "xadd_mem", bytes: &[0x0f, 0xc1, 0x0d, 0x00, 0x10, 0x00, 0x00], regs: [0, 0x22, 0, 0, 0x8000, 0, 0, 0], mem: Some((0x1000, 0x33)), paged: false },
        Case { name: "cmpxchg_match", bytes: &[0x0f, 0xb1, 0xcb], regs: [0x55, 0x77, 0, 0x55, 0x8000, 0, 0, 0], mem: None, paged: false },
        Case { name: "cmpxchg_miss", bytes: &[0x0f, 0xb1, 0xcb], regs: [0x11, 0x77, 0, 0x55, 0x8000, 0, 0, 0], mem: None, paged: false },
        Case { name: "cmpxchg_mem", bytes: &[0x0f, 0xb1, 0x0d, 0x00, 0x10, 0x00, 0x00], regs: [0x99, 0x44, 0, 0, 0x8000, 0, 0, 0], mem: Some((0x1000, 0x99)), paged: false },
        Case { name: "invlpg", bytes: &[0x0f, 0x01, 0x3d, 0x00, 0x20, 0x00, 0x00], regs: [0, 0, 0, 0, 0x8000, 0, 0, 0], mem: Some((0x2000, 0xaa)), paged: true },
        Case { name: "invd", bytes: &[0x0f, 0x08], regs: [0x12, 0x34, 0, 0, 0x8000, 0, 0, 0], mem: None, paged: false },
    ];

    let mut source = emit_rust_support();
    let mut runner = String::from("fn main() {\nuse address::{*, EffectiveAddress::*, SegmentAccess::*, SegmentRegister::*};\n");
    for case in &cases {
        let (mut image, mut ram, mut cpu) = if case.paged {
            make_pm_paged_ram(CpuModel::I486Dx, case.bytes, 0, false)
        } else {
            let (mut image, ram, cpu) = setup_cpu(case.bytes, CpuModel::I486Dx, true, true);
            image.segments[3] = SegmentCache {
                base: 0,
                limit: 0xffff_ffff,
                access: SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl: 0 },
            };
            (image, ram, cpu)
        };
        cpu.regs = case.regs;
        if let Some((addr, val)) = case.mem {
            ram.store(addr, MemWidth::Dword, val).unwrap();
        }
        if case.paged {
            ram.store(0x3000, MemWidth::Dword, 0xbb).unwrap();
            let _ = ram.load(0x3000, MemWidth::Dword).unwrap();
            let _ = ram.load(0x2000, MemWidth::Dword).unwrap();
        }
        let decoded = image.decode(&ram, cpu.eip).unwrap();
        let guest::Operation::Pil { program, dst, src, flow, address } = decoded.operation else {
            panic!("expected PIL op for {}", case.name);
        };
        source.push_str(&format!("\nmod m_{} {{ use super::*;\n{}\n}}\n", case.name, emit_rust_functions(&program)));

        let init_regs = cpu.regs;
        let init_flags = cpu.eflags;
        let init_undef = cpu.undefined_flags;
        let init_eip = cpu.eip;
        step_one(&mut image, &mut ram, &mut cpu).unwrap();
        let expected_mem = case.mem.map(|(a, _)| (a, ram.load(a, MemWidth::Dword).unwrap()));

        let addr_expr = match address {
            Some(a) => format!("Some({a:?})"),
            None => "None".to_string(),
        };
        let setup_paging = if case.paged {
            "ram.store(0x10000, MemWidth::Dword, 0x11007).unwrap();\n\
             ram.store(0x11000, MemWidth::Dword, 0x00007).unwrap();\n\
             ram.store(0x11008, MemWidth::Dword, 0x02007).unwrap();\n\
             ram.store(0x1100c, MemWidth::Dword, 0x03007).unwrap();\n\
             m.controls[1] = 0x10000; m.paging = true;\n\
             ram.set_paging(m.ram_paging());\n\
             let _ = ram.load(0x3000, MemWidth::Dword).unwrap();\n\
             let _ = ram.load(0x2000, MemWidth::Dword).unwrap();\n\
             assert!(ram.tlb_contains(0x2000)); assert!(ram.tlb_contains(0x3000));\n"
        } else {
            ""
        };
        let mem_init = match case.mem {
            Some((a, v)) => format!("ram.store({a}, MemWidth::Dword, {v}).unwrap();\n"),
            None => String::new(),
        };
        let mem_check = match expected_mem {
            Some((a, v)) => format!("assert_eq!(ram.load({a}, MemWidth::Dword).unwrap(), {v}, \"{} mem\");\n", case.name),
            None => String::new(),
        };
        let tlb_check = if case.paged {
            "assert!(!ram.tlb_contains(0x2000), \"emitted INVLPG failed to evict 0x2000\");\n\
             assert!(ram.tlb_contains(0x3000), \"emitted INVLPG evicted unrelated 0x3000\");\n"
        } else {
            ""
        };
        runner.push_str(&format!(
            "{{\n\
             let mut ram = Ram::new(0x20000);\n\
             let code_access = SegmentAccess::Code {{ readable: true, conforming: false, big: true, dpl: 0 }};\n\
             let data_access = SegmentAccess::Data {{ writable: true, expand_down: false, big: true, dpl: 0 }};\n\
             let mut m = SegmentState {{ segments: [SegmentCache {{ base: 0, limit: 0xffff_ffff, access: data_access }}; 6], selectors: [8; 6], msw: 0x11, real_mode: false, ss_shadow: 0, sti_shadow: 0, tables: [(0, 0); 2], controls: [0x11, 0], flag_checkpoint: None, ldt_tr: [SystemSegment::default(); 2], paging: false, debug: [0; 6], cpu_model: CpuModel::I486Dx, cr0_hi: 0, cr4: 0 }};\n\
             m.segments[1] = SegmentCache {{ base: 0, limit: 0xffff_ffff, access: code_access }};\n\
             {mem_init}{setup_paging}\
             let mut regs = {init_regs:?}; let mut flags = {init_flags}u32; let mut undef = {init_undef}u32; let mut ip = {init_eip}u32;\n\
             m_{name}::execute_with_machine(&mut regs, &mut flags, &mut undef, &mut ip, ({dr},{dl}), ({sr},{sl}), {flow:?}, &mut ram, {addr_expr}, &mut m).unwrap();\n\
             assert_eq!(regs, {exp_regs:?}, \"{name} regs\");\n\
             assert_eq!(flags, {exp_flags}u32, \"{name} flags\");\n\
             assert_eq!(undef, {exp_undef}u32, \"{name} undef\");\n\
             assert_eq!(ip, {exp_eip}u32, \"{name} eip\");\n\
             {tlb_check}{mem_check}}}\n",
            name = case.name,
            dr = dst.register, dl = dst.low,
            sr = src.register, sl = src.low,
            exp_regs = cpu.regs,
            exp_flags = cpu.eflags,
            exp_undef = cpu.undefined_flags,
            exp_eip = cpu.eip,
        ));
    }
    runner.push_str("}\n");
    source.push_str(&runner);

    let dir = std::env::temp_dir().join(format!("pil-486-emit-{}-{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("check.rs");
    fs::write(&path, source).unwrap();
    let bin = dir.join(if cfg!(windows) { "check.exe" } else { "check" });
    let out = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .args(["--edition=2021", "-O"])
        .arg(&path)
        .arg("-o")
        .arg(&bin)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let run = Command::new(&bin).status().unwrap();
    assert!(run.success());
    fs::remove_dir_all(&dir).unwrap();
}

#[cfg(target_arch = "x86_64")]
#[test]
fn host_x86_64_oracle_486_instructions() {
    use core::arch::asm;

    // 1. BSWAP r32 against hardware BSWAP.
    for val in [0u32, 1, 0x1234_5678, 0x8000_0000, 0xffff_ff00, 0xa55a_f00f] {
        let mut hw = val;
        let mut hw_flags: u64;
        unsafe {
            asm!(
                "push 0x202",
                "popfq",
                "bswap {v:e}",
                "pushfq",
                "pop {fl}",
                v = inout(reg) hw,
                fl = out(reg) hw_flags,
            );
        }
        let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xc8], CpuModel::I486Dx, true, true);
        cpu.regs[0] = val;
        cpu.eflags = 0x202;
        step_one(&mut image, &mut ram, &mut cpu).unwrap();
        assert_eq!(cpu.regs[0], hw, "BSWAP 0x{val:08x}");
        assert_eq!(cpu.eflags & ARITH_6_FLAGS, (hw_flags as u32) & ARITH_6_FLAGS);
    }

    // 2. XADD r8/r16/r32 against hardware XADD.
    let vals32 = [0u32, 1, 0x7f, 0x80, 0xff, 0x7fff, 0x8000, 0xffff, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff, 0x1234_5678];
    for &a in &vals32 {
        for &b in &vals32 {
            // 32-bit XADD EAX, ECX (0F C1 C8)
            let mut hw_a = a;
            let mut hw_b = b;
            let mut hw_flags: u64;
            unsafe {
                asm!(
                    "push 0x202",
                    "popfq",
                    "xadd eax, ecx",
                    "pushfq",
                    "pop {fl}",
                    inout("eax") hw_a,
                    inout("ecx") hw_b,
                    fl = out(reg) hw_flags,
                );
            }
            let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xc1, 0xc8], CpuModel::I486Dx, true, true);
            cpu.regs[0] = a;
            cpu.regs[1] = b;
            step_one(&mut image, &mut ram, &mut cpu).unwrap();
            assert_eq!((cpu.regs[0], cpu.regs[1]), (hw_a, hw_b), "XADD32 a={a:#x} b={b:#x}");
            assert_eq!(cpu.eflags & ARITH_6_FLAGS, (hw_flags as u32) & ARITH_6_FLAGS);

            // 16-bit XADD AX, CX (0F C1 C8 in 16-bit mode)
            let mut hw_a16 = a as u16;
            let mut hw_b16 = b as u16;
            unsafe {
                asm!(
                    "push 0x202",
                    "popfq",
                    "xadd ax, cx",
                    "pushfq",
                    "pop {fl}",
                    inout("ax") hw_a16,
                    inout("cx") hw_b16,
                    fl = out(reg) hw_flags,
                );
            }
            let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xc1, 0xc8], CpuModel::I486Dx, false, false);
            cpu.regs[0] = 0xaaaa_0000 | u32::from(a as u16);
            cpu.regs[1] = 0x5555_0000 | u32::from(b as u16);
            step_one(&mut image, &mut ram, &mut cpu).unwrap();
            assert_eq!((cpu.regs[0], cpu.regs[1]), (0xaaaa_0000 | u32::from(hw_a16), 0x5555_0000 | u32::from(hw_b16)), "XADD16 a={a:#x} b={b:#x}");
            assert_eq!(cpu.eflags & ARITH_6_FLAGS, (hw_flags as u32) & ARITH_6_FLAGS);

            // 8-bit XADD AL, CL (0F C0 C8)
            let mut hw_a8 = a as u8;
            let mut hw_b8 = b as u8;
            unsafe {
                asm!(
                    "push 0x202",
                    "popfq",
                    "xadd al, cl",
                    "pushfq",
                    "pop {fl}",
                    inout("al") hw_a8,
                    inout("cl") hw_b8,
                    fl = out(reg) hw_flags,
                );
            }
            let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xc0, 0xc8], CpuModel::I486Dx, true, true);
            cpu.regs[0] = 0xdead_be00 | u32::from(a as u8);
            cpu.regs[1] = 0xcafe_ba00 | u32::from(b as u8);
            step_one(&mut image, &mut ram, &mut cpu).unwrap();
            assert_eq!((cpu.regs[0], cpu.regs[1]), (0xdead_be00 | u32::from(hw_a8), 0xcafe_ba00 | u32::from(hw_b8)), "XADD8 a={a:#x} b={b:#x}");
            assert_eq!(cpu.eflags & ARITH_6_FLAGS, (hw_flags as u32) & ARITH_6_FLAGS);
        }
    }

    // 3. CMPXCHG r8/r16/r32 against hardware CMPXCHG.
    let cmp_triples = [
        (0u32, 0u32, 0x1234_5678u32),
        (0x7f, 0x7f, 0x80),
        (0x80, 0x7f, 0x11),
        (0x7fff_ffff, 0x7fff_ffff, 0x8000_0000),
        (0x8000_0000, 1, 0xffff_ffff),
        (0xffff_ffff, 0xffff_ffff, 0),
        (0x1234_5678, 0x8765_4321, 0xaaaa_bbbb),
    ];
    for &(acc, dst, src) in &cmp_triples {
        // 32-bit CMPXCHG ECX, EDX (0F B1 D1)
        let mut hw_acc = acc;
        let mut hw_dst = dst;
        let mut hw_flags: u64;
        unsafe {
            asm!(
                "push 0x202",
                "popfq",
                "cmpxchg ecx, edx",
                "pushfq",
                "pop {fl}",
                inout("eax") hw_acc,
                inout("ecx") hw_dst,
                in("edx") src,
                fl = out(reg) hw_flags,
            );
        }
        let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xb1, 0xd1], CpuModel::I486Dx, true, true);
        cpu.regs[0] = acc;
        cpu.regs[1] = dst;
        cpu.regs[2] = src;
        step_one(&mut image, &mut ram, &mut cpu).unwrap();
        assert_eq!((cpu.regs[0], cpu.regs[1]), (hw_acc, hw_dst), "CMPXCHG32 acc={acc:#x} dst={dst:#x}");
        assert_eq!(cpu.eflags & ARITH_6_FLAGS, (hw_flags as u32) & ARITH_6_FLAGS);

        // 16-bit CMPXCHG CX, DX (0F B1 D1 in 16-bit mode)
        let mut hw_acc16 = acc as u16;
        let mut hw_dst16 = dst as u16;
        unsafe {
            asm!(
                "push 0x202",
                "popfq",
                "cmpxchg cx, dx",
                "pushfq",
                "pop {fl}",
                inout("ax") hw_acc16,
                inout("cx") hw_dst16,
                in("dx") src as u16,
                fl = out(reg) hw_flags,
            );
        }
        let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xb1, 0xd1], CpuModel::I486Dx, false, false);
        cpu.regs[0] = 0x1111_0000 | u32::from(acc as u16);
        cpu.regs[1] = 0x2222_0000 | u32::from(dst as u16);
        cpu.regs[2] = 0x3333_0000 | u32::from(src as u16);
        step_one(&mut image, &mut ram, &mut cpu).unwrap();
        assert_eq!((cpu.regs[0], cpu.regs[1]), (0x1111_0000 | u32::from(hw_acc16), 0x2222_0000 | u32::from(hw_dst16)), "CMPXCHG16 acc={acc:#x} dst={dst:#x}");
        assert_eq!(cpu.eflags & ARITH_6_FLAGS, (hw_flags as u32) & ARITH_6_FLAGS);

        // 8-bit CMPXCHG CL, DL (0F B0 D1)
        let mut hw_acc8 = acc as u8;
        let mut hw_dst8 = dst as u8;
        unsafe {
            asm!(
                "push 0x202",
                "popfq",
                "cmpxchg cl, dl",
                "pushfq",
                "pop {fl}",
                inout("al") hw_acc8,
                inout("cl") hw_dst8,
                in("dl") src as u8,
                fl = out(reg) hw_flags,
            );
        }
        let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0xb0, 0xd1], CpuModel::I486Dx, true, true);
        cpu.regs[0] = 0x1111_2200 | u32::from(acc as u8);
        cpu.regs[1] = 0x3333_4400 | u32::from(dst as u8);
        cpu.regs[2] = 0x5555_6600 | u32::from(src as u8);
        step_one(&mut image, &mut ram, &mut cpu).unwrap();
        assert_eq!((cpu.regs[0], cpu.regs[1]), (0x1111_2200 | u32::from(hw_acc8), 0x3333_4400 | u32::from(hw_dst8)), "CMPXCHG8 acc={acc:#x} dst={dst:#x}");
        assert_eq!(cpu.eflags & ARITH_6_FLAGS, (hw_flags as u32) & ARITH_6_FLAGS);
    }
}

#[test]
fn cr0_and_cr3_486dx_bits_and_386_compatibility() {
    // MOV CR0, EAX (0F 22 C0) on I486Dx accepts NE, WP, AM, NW, CD and reads back identically.
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0x22, 0xc0], CpuModel::I486Dx, true, true);
    cpu.regs[0] = 0x6005_0031; // PE | NE | WP | AM | NW | CD
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(image.segment_state().cr0(), 0x6005_0031);
    assert_eq!(image.cr0_hi, 0x6005);

    // MOV EAX, CR0 (0F 20 C0) & SMSW AX (0F 01 E0).
    let (mut image2, mut ram2, mut cpu2) = setup_cpu(&[0x0f, 0x20, 0xc0, 0x0f, 0x01, 0xe0], CpuModel::I486Dx, false, false);
    image2.msw = 0x0031;
    image2.cr0_hi = 0x6005;
    image2.real_mode = false;
    image2.paging = true;
    cpu2.regs[0] = 0;
    cpu2.regs[1] = 0xffff_0000;
    step_one(&mut image2, &mut ram2, &mut cpu2).unwrap();
    assert_eq!(cpu2.regs[0], 0xe005_0031);
    // SMSW CX (66 0F 01 E1) preserves upper 16 bits and reports low CR0; SMSW ECX (0F 01 E1) writes full CR0.
    let (mut image_smsw, mut ram_smsw, mut cpu_smsw) = setup_cpu(&[0x66, 0x0f, 0x01, 0xe1, 0x0f, 0x01, 0xe1], CpuModel::I486Dx, true, true);
    image_smsw.msw = 0x0031;
    image_smsw.cr0_hi = 0x6005;
    image_smsw.real_mode = false;
    cpu_smsw.regs[1] = 0xabcd_0000;
    step_one(&mut image_smsw, &mut ram_smsw, &mut cpu_smsw).unwrap();
    assert_eq!(cpu_smsw.regs[1], 0xabcd_0031);
    step_one(&mut image_smsw, &mut ram_smsw, &mut cpu_smsw).unwrap();
    assert_eq!(cpu_smsw.regs[1], 0x6005_0031);

    // NW=1 with CD=0 must raise #GP(0) on 486DX without altering CR0.
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0x22, 0xc0], CpuModel::I486Dx, true, true);
    cpu.regs[0] = 0x2000_0001;
    assert_eq!(
        step_one(&mut image, &mut ram, &mut cpu),
        Err(ExecError::GeneralProtection { eip: 0x100, error_code: 0 })
    );
    assert_eq!(image.cr0_hi, 0);

    // LMSW AX (0F 01 F0) preserves NE, PE, PG, and cr0_hi.
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0x01, 0xf0], CpuModel::I486Dx, true, true);
    image.msw = 0x0021; // PE | NE
    image.cr0_hi = 0x6005;
    image.real_mode = false;
    image.paging = true;
    cpu.regs[0] = 0x0002; // attempt to clear PE and NE, set MP
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(image.segment_state().cr0(), 0xe005_0023);

    // MOV CR3, EAX (0F 22 D8) / MOV EAX, CR3 (0F 20 D8): PWT|PCD (0x018) allowed on 486DX, rejected on 386.
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0x22, 0xd8, 0x0f, 0x20, 0xd8], CpuModel::I486Dx, true, true);
    cpu.regs[0] = 0x0001_2018;
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(image.controls[1], 0x0001_2018);
    cpu.regs[0] = 0;
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    assert_eq!(cpu.regs[0], 0x0001_2018);

    // Other low reserved CR3 bits still fault on 486DX.
    for bad_cr3 in [0x0001_2004u32, 0x0001_2020u32] {
        let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0x22, 0xd8], CpuModel::I486Dx, true, true);
        cpu.regs[0] = bad_cr3;
        assert_eq!(
            step_one(&mut image, &mut ram, &mut cpu),
            Err(ExecError::UnsupportedControl { eip: 0x100, register: 3, value: bad_cr3 })
        );
    }

    // I386 keeps rejecting all 486-only CR0 and CR3 bits.
    for bad_cr0 in [0x0000_0021u32, 0x0001_0001, 0x0004_0001, 0x6000_0001] {
        let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0x22, 0xc0], CpuModel::I386, true, true);
        cpu.regs[0] = bad_cr0;
        assert_eq!(
            step_one(&mut image, &mut ram, &mut cpu),
            Err(ExecError::UnsupportedControl { eip: 0x100, register: 0, value: bad_cr0 })
        );
    }
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x0f, 0x22, 0xd8], CpuModel::I386, true, true);
    cpu.regs[0] = 0x0001_2018;
    assert_eq!(
        step_one(&mut image, &mut ram, &mut cpu),
        Err(ExecError::UnsupportedControl { eip: 0x100, register: 3, value: 0x0001_2018 })
    );
}

#[test]
fn cr0_wp_enforces_supervisor_write_protection_including_after_tlb_warmup() {
    for pte_flags in [0x001u32, 0x005u32] {
        // Code:
        //   8b 05 00 20 00 00       MOV EAX, [0x2000]        ; warm TLB/MicroTLB
        //   c7 05 00 20 00 00 ef be ad de ; MOV DWORD PTR [0x2000], 0xdeadbeef (WP=0 ok)
        //   b8 01 00 01 80          MOV EAX, 0x8001_0001
        //   0f 22 c0                MOV CR0, EAX             ; enable WP=1
        //   c7 05 00 20 00 00 44 33 22 11 ; MOV DWORD PTR [0x2000], 0x11223344 (#PF WP=1)
        let code = [
            0x8b, 0x05, 0x00, 0x20, 0x00, 0x00,
            0xc7, 0x05, 0x00, 0x20, 0x00, 0x00, 0xef, 0xbe, 0xad, 0xde,
            0xb8, 0x01, 0x00, 0x01, 0x80,
            0x0f, 0x22, 0xc0,
            0xc7, 0x05, 0x00, 0x20, 0x00, 0x00, 0x44, 0x33, 0x22, 0x11,
        ];
        let (mut image, mut ram, mut cpu) = make_pm_paged_ram(CpuModel::I486Dx, &code, 0, false);
        // Set page 0x2000 read-only in PT (located at 0x1000.. in make_pm_paged_ram).
        // Override PTE for 0x2000 directly after inspecting current PT base from PDE 0.
        ram.set_paging(None);
        let pde0 = ram.load(image.controls[1], MemWidth::Dword).unwrap();
        let pt_base = pde0 & !0xfff;
        ram.store(pt_base + 2 * 4, MemWidth::Dword, 0x2000 | pte_flags).unwrap();
        ram.store(0x2000, MemWidth::Dword, 0x1234_5678).unwrap();
        ram.set_paging(image.segment_state().ram_paging());

        step_one(&mut image, &mut ram, &mut cpu).unwrap();
        assert_eq!(cpu.regs[0], 0x1234_5678);
        step_one(&mut image, &mut ram, &mut cpu).unwrap(); // write succeeds with WP=0
        step_one(&mut image, &mut ram, &mut cpu).unwrap(); // MOV EAX, 0x8001_0001
        step_one(&mut image, &mut ram, &mut cpu).unwrap(); // MOV CR0, EAX (WP=1)
        assert!(image.segment_state().cr0_wp());

        // Write with warm TLB + MicroTLB and WP=1 must #PF with error_code=3 (P=1, W=1, U=0).
        let fault = step_one(&mut image, &mut ram, &mut cpu);
        assert_eq!(
            fault,
            Err(ExecError::PageFault { eip: 0x118, error_code: 0x03, address: 0x2000 }),
            "pte_flags={pte_flags:#x}"
        );
        ram.set_paging(None);
        assert_eq!(ram.load(0x2000, MemWidth::Dword).unwrap(), 0xdead_beef);
    }

    // I386 ignores WP even if PTE is read-only.
    let (mut image, mut ram, mut cpu) = make_pm_paged_ram(CpuModel::I386, &[0xc7, 0x05, 0x00, 0x20, 0x00, 0x00, 0x55, 0x66, 0x77, 0x88], 0, false);
    ram.set_paging(None);
    let pde0 = ram.load(image.controls[1], MemWidth::Dword).unwrap();
    ram.store((pde0 & !0xfff) + 2 * 4, MemWidth::Dword, 0x2001).unwrap();
    ram.set_paging(image.segment_state().ram_paging());
    step_one(&mut image, &mut ram, &mut cpu).unwrap();
    ram.set_paging(None);
    assert_eq!(ram.load(0x2000, MemWidth::Dword).unwrap(), 0x8877_6655);
}

#[test]
fn native_fpu_math_fault_cr0_ne_and_dos_delivery() {
    use crate::fpu::{decode_with_default, Outcome, PresentFpu};

    // 1. Unit PresentFpu behavior with CR0.NE=1 vs CR0.NE=0.
    let mut fpu = PresentFpu { error_irq: false, ..Default::default() };
    let (mut image, mut ram, mut cpu) = setup_cpu(&[0x90], CpuModel::I486Dx, true, true);
    image.segments[3] = SegmentCache {
        base: 0,
        limit: 0xffff_ffff,
        access: SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl: 0 },
    };
    image.msw = 0x0021; // PE | NE
    ram.store(0x2000, MemWidth::Word, 0x037b).unwrap(); // unmask ZM (bit 2 = 0)
    let ins_seq: [&[u8]; 9] = [
        &[0xdb, 0xe3],                   // FNINIT
        &[0xd9, 0x2d, 0x00, 0x20, 0, 0], // FLDCW [0x2000]
        &[0xd9, 0xee],                   // FLDZ (ST1 after FLD1)
        &[0xd9, 0xe8],                   // FLD1 (ST0 = 1.0)
        &[0xd8, 0xf1],                   // FDIV ST(0), ST(1) -> unmasked ZE
        &[0x9b],                         // FWAIT -> #MF
        &[0xd9, 0xe8],                   // FLD1 -> #MF (wait-checking ESC)
        &[0xdf, 0xe0],                   // FNSTSW AX -> no-wait succeeds
        &[0xdb, 0xe2],                   // FNCLEX -> no-wait clears ES
    ];
    let exec_fpu = |fpu: &mut PresentFpu, bytes: &[u8], cpu: &mut crate::Cpu, ram: &mut crate::Ram, image: &crate::guest::Image| {
        let ins = decode_with_default(|o| Ok::<u8, ()>(bytes[o as usize]), true).unwrap().unwrap();
        fpu.execute(&ins, cpu, ram, image)
    };
    for s in &ins_seq[..4] {
        assert_eq!(exec_fpu(&mut fpu, s, &mut cpu, &mut ram, &image), Outcome::Completed);
    }
    // FDIV with NE=1 retires cleanly with ES/ZE set and busy=false.
    assert_eq!(exec_fpu(&mut fpu, ins_seq[4], &mut cpu, &mut ram, &image), Outcome::Completed);
    assert_ne!(fpu.state.status & 0x0084, 0);
    assert!(!fpu.busy);
    // Next WAIT and wait-checking ESC raise MathFault.
    assert_eq!(exec_fpu(&mut fpu, ins_seq[5], &mut cpu, &mut ram, &image), Outcome::MathFault);
    assert_eq!(exec_fpu(&mut fpu, ins_seq[6], &mut cpu, &mut ram, &image), Outcome::MathFault);
    // No-wait FNSTSW AX and FNCLEX still succeed and clear ES so FWAIT completes afterwards.
    assert_eq!(exec_fpu(&mut fpu, ins_seq[7], &mut cpu, &mut ram, &image), Outcome::Completed);
    assert_ne!(cpu.regs[0] & 0x0080, 0);
    assert_eq!(exec_fpu(&mut fpu, ins_seq[8], &mut cpu, &mut ram, &image), Outcome::Completed);
    assert_eq!(exec_fpu(&mut fpu, ins_seq[5], &mut cpu, &mut ram, &image), Outcome::Completed);

    // With CR0.NE=0 and error_irq=true, legacy ErrorSignalled + busy latch path stays active.
    let mut fpu_irq = PresentFpu { error_irq: true, ..Default::default() };
    image.msw = 0x0001; // PE, NE=0
    for s in &ins_seq[..4] {
        assert_eq!(exec_fpu(&mut fpu_irq, s, &mut cpu, &mut ram, &image), Outcome::Completed);
    }
    assert_eq!(exec_fpu(&mut fpu_irq, ins_seq[4], &mut cpu, &mut ram, &image), Outcome::ErrorSignalled);
    assert!(fpu_irq.busy);
    assert_eq!(exec_fpu(&mut fpu_irq, ins_seq[5], &mut cpu, &mut ram, &image), Outcome::Busy);

    // 2. End-to-end DOS run: IDT vector 16 (#MF) runs FNCLEX; IRETD and retries FWAIT cleanly.
    let mut p = crate::dos::load(&[0xf4], "mf486.com").unwrap();
    p.select_fpu(true).unwrap();
    p.image.cpu_model = CpuModel::I486Dx;
    p.image.real_mode = false;
    p.image.msw = 0x0021; // PE | NE
    p.image.fetch_base = 0;
    p.image.start = 0;
    p.image.end = 0x10000;
    p.image.tables = [(0x17, 0x1000), (0xff, 0x2000)];
    p.ram.write_bytes(0x1008, &0x00cf_9a00_0000_ffffu64.to_le_bytes()).unwrap();
    p.ram.write_bytes(0x1010, &0x00cf_9200_0000_ffffu64.to_le_bytes()).unwrap();
    let gate_16 = 0x5000u64 | (0x08u64 << 16) | (0x8eu64 << 40);
    p.ram.write_bytes(0x2000 + 16 * 8, &gate_16.to_le_bytes()).unwrap();
    p.ram.store(0x2800, MemWidth::Word, 0x037b).unwrap();
    // FNINIT; FLDCW [0x2800]; FLDZ; FLD1; FDIV ST(0),ST(1); FWAIT; CLI; HLT
    p.ram.write_bytes(0x600, &[
        0xdb, 0xe3,
        0xd9, 0x2d, 0x00, 0x28, 0x00, 0x00,
        0xd9, 0xee,
        0xd9, 0xe8,
        0xd8, 0xf1,
        0x9b,
        0xfa, 0xf4,
    ]).unwrap();
    // #MF handler at 0x5000: INC EDX; FNCLEX; IRETD
    p.ram.write_bytes(0x5000, &[0x42, 0xdb, 0xe2, 0xcf]).unwrap();
    let code = SegmentCache { base: 0, limit: u32::MAX, access: SegmentAccess::Code { readable: true, conforming: false, big: true, dpl: 0 } };
    let data = SegmentCache { base: 0, limit: u32::MAX, access: SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl: 0 } };
    p.image.selectors = [0x10, 0x08, 0x10, 0x10, 0x10, 0x10];
    p.image.segments = [data; 6];
    p.image.segments[1] = code;
    p.selectors = p.image.selectors;
    p.cpu.eip = 0x600;
    p.cpu.regs[4] = 0x9000;
    p.cpu.regs[2] = 0;
    p.cpu.eflags = 0x202;
    let res = crate::dos::run(p, 20).unwrap();
    assert_eq!(res.instructions.get("#MF (vector 10h)"), Some(&1));
    assert_eq!(res.loaded.cpu.regs[2], 1, "handler must execute once");
    assert!(matches!(res.stop, crate::dos::Stop::Monitor(_)), "must reach HLT after IRETD retry: {:?}", res.stop);
}

fn setup_ring3_ac_cpu(bytes: &[u8], model: CpuModel, cr0_am: bool, eflags_ac: bool, dpl: u8) -> (crate::guest::Image, crate::Ram, crate::Cpu) {
    let (mut image, ram, mut cpu) = setup_cpu(bytes, model, true, true);
    let sel_cs = 0x18 | u16::from(dpl);
    let sel_ds = 0x20 | u16::from(dpl);
    image.selectors = [sel_ds, sel_cs, sel_ds, sel_ds, sel_ds, sel_ds];
    image.segments[1] = SegmentCache {
        base: 0,
        limit: 0xffff_ffff,
        access: SegmentAccess::Code { readable: true, conforming: false, big: true, dpl },
    };
    let data = SegmentCache {
        base: 0,
        limit: 0xffff_ffff,
        access: SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl },
    };
    for seg in [0, 2, 3, 4, 5] {
        image.segments[seg] = data;
    }
    image.cr0_hi = if cr0_am { 0x0004 } else { 0 };
    cpu.eflags = if eflags_ac { 0x0004_0202 } else { 0x0000_0202 };
    cpu.regs[4] = 0x8000;
    (image, ram, cpu)
}

#[test]
fn alignment_check_486dx_instructions_fpu_priority_and_idt_delivery() {
    use crate::fpu::{decode_with_default, Outcome, PresentFpu};
    use crate::interrupt::{name as fault_name, vector as fault_vector, Event};

    // 1. Interrupt mapping for ExecError::AlignmentCheck.
    let ac_err = ExecError::AlignmentCheck { eip: 0x123 };
    assert_eq!(fault_vector(&ac_err), Some(17));
    assert_eq!(Event::fault(&ac_err, 0x123), Some(Event { vector: 17, error_code: Some(0), return_eip: 0x123, software: false, cr2: None }));
    assert_eq!(fault_name(17), "#AC");
    assert_eq!(fault_name(16), "#MF");

    // 2. Unaligned GPR loads/stores, stack PUSH/POP, and strings fault with #AC when AM=1, AC=1, CPL=3 on I486Dx.
    let fault_cases: [(&str, &[u8], [u32; 8]); 8] = [
        ("load16", &[0x66, 0x8b, 0x05, 0x01, 0x20, 0x00, 0x00], [0, 0, 0, 0, 0x8000, 0, 0, 0]),
        ("store16", &[0x66, 0x89, 0x05, 0x01, 0x20, 0x00, 0x00], [0, 0, 0, 0, 0x8000, 0, 0, 0]),
        ("load32", &[0x8b, 0x05, 0x02, 0x20, 0x00, 0x00], [0, 0, 0, 0, 0x8000, 0, 0, 0]),
        ("store32", &[0x89, 0x05, 0x02, 0x20, 0x00, 0x00], [0, 0, 0, 0, 0x8000, 0, 0, 0]),
        ("push32", &[0x50], [0, 0, 0, 0, 0x8002, 0, 0, 0]),
        ("pop32", &[0x58], [0, 0, 0, 0, 0x8002, 0, 0, 0]),
        ("movsw", &[0x66, 0xa5], [0, 1, 0, 0, 0x8000, 0, 0x2001, 0x3000]),
        ("stosd", &[0xab], [0, 1, 0, 0, 0x8000, 0, 0, 0x3002]),
    ];
    for (name, bytes, regs) in fault_cases {
        let (mut image, mut ram, mut cpu) = setup_ring3_ac_cpu(bytes, CpuModel::I486Dx, true, true, 3);
        cpu.regs = regs;
        assert_eq!(
            step_one(&mut image, &mut ram, &mut cpu),
            Err(ExecError::AlignmentCheck { eip: 0x100 }),
            "{name} must raise #AC"
        );
    }

    // 3. Aligned, 8-bit odd, and SGDT/SIDT at 2-byte alignment must succeed.
    let ok_cases: [(&str, &[u8]); 5] = [
        ("load8_odd", &[0x8a, 0x05, 0x01, 0x20, 0x00, 0x00]),
        ("store8_odd", &[0x88, 0x05, 0x01, 0x20, 0x00, 0x00]),
        ("load16_even", &[0x66, 0x8b, 0x05, 0x02, 0x20, 0x00, 0x00]),
        ("load32_aligned", &[0x8b, 0x05, 0x04, 0x20, 0x00, 0x00]),
        ("sgdt_2align", &[0x0f, 0x01, 0x05, 0x02, 0x20, 0x00, 0x00]),
    ];
    for (name, bytes) in ok_cases {
        let (mut image, mut ram, mut cpu) = setup_ring3_ac_cpu(bytes, CpuModel::I486Dx, true, true, 3);
        assert_eq!(step_one(&mut image, &mut ram, &mut cpu), Ok(()), "{name} must succeed");
    }

    // 4. Disabled gates (AM=0, AC=0, CPL=0, I386) do NOT raise #AC.
    for (label, model, am, ac, dpl) in [
        ("am0", CpuModel::I486Dx, false, true, 3),
        ("ac0", CpuModel::I486Dx, true, false, 3),
        ("cpl0", CpuModel::I486Dx, true, true, 0),
        ("i386", CpuModel::I386, true, true, 3),
    ] {
        let (mut image, mut ram, mut cpu) = setup_ring3_ac_cpu(&[0x8b, 0x05, 0x01, 0x20, 0x00, 0x00], model, am, ac, dpl);
        assert_eq!(step_one(&mut image, &mut ram, &mut cpu), Ok(()), "{label} must ignore unaligned access");
    }

    // 5. x87 FPU memory operand alignment checks.
    let (image, mut ram, cpu) = setup_ring3_ac_cpu(&[0x90], CpuModel::I486Dx, true, true, 3);
    let mut fpu = PresentFpu::default();
    let fpu_ac_cases: [(&str, &[u8]); 5] = [
        ("fldcw_odd", &[0xd9, 0x2d, 0x01, 0x20, 0x00, 0x00]),
        ("fld32_mod2", &[0xd9, 0x05, 0x02, 0x20, 0x00, 0x00]),
        ("fld64_mod4", &[0xdd, 0x05, 0x04, 0x20, 0x00, 0x00]),
        ("fld80_odd", &[0xdb, 0x2d, 0x01, 0x20, 0x00, 0x00]),
        ("fnstenv_mod2", &[0xd9, 0x35, 0x02, 0x20, 0x00, 0x00]),
    ];
    for (name, bytes) in fpu_ac_cases {
        let ins = decode_with_default(|o| Ok::<u8, ()>(bytes[o as usize]), true).unwrap().unwrap();
        assert_eq!(fpu.execute(&ins, &mut cpu.clone(), &mut ram, &image), Outcome::AlignmentCheck, "{name}");
    }
    // Aligned tbyte (mod2) and byte-aligned FBLD succeed alignment check.
    ram.store(0x2002, MemWidth::Dword, 0).unwrap();
    let ins_tbyte_ok = decode_with_default(|o| Ok::<u8, ()>([0xdb, 0x2d, 0x02, 0x20, 0x00, 0x00][o as usize]), true).unwrap().unwrap();
    assert_ne!(fpu.execute(&ins_tbyte_ok, &mut cpu.clone(), &mut ram, &image), Outcome::AlignmentCheck);
    let ins_fbld_odd = decode_with_default(|o| Ok::<u8, ()>([0xdf, 0x25, 0x01, 0x20, 0x00, 0x00][o as usize]), true).unwrap().unwrap();
    assert_ne!(fpu.execute(&ins_fbld_odd, &mut cpu.clone(), &mut ram, &image), Outcome::AlignmentCheck);

    // 6. Priority: #GP (segment limit) beats #AC; #AC beats #PF (non-present page).
    let (mut image, mut ram, mut cpu) = setup_ring3_ac_cpu(&[0x8b, 0x05, 0x01, 0x10, 0x00, 0x00], CpuModel::I486Dx, true, true, 3);
    image.segments[3].limit = 0x0fff;
    assert_eq!(step_one(&mut image, &mut ram, &mut cpu), Err(ExecError::GeneralProtection { eip: 0x100, error_code: 0 }));

    let (mut image, mut ram, mut cpu) = make_pm_paged_ram(CpuModel::I486Dx, &[0x8b, 0x05, 0x01, 0x20, 0x00, 0x00], 3, false);
    image.cr0_hi = 0x0004;
    cpu.eflags = 0x0004_0202;
    ram.set_paging(None);
    let pde0 = ram.load(image.controls[1], MemWidth::Dword).unwrap();
    ram.store((pde0 & !0xfff) + 2 * 4, MemWidth::Dword, 0).unwrap(); // mark 0x2000 non-present
    ram.set_paging(image.segment_state().ram_paging());
    assert_eq!(step_one(&mut image, &mut ram, &mut cpu), Err(ExecError::AlignmentCheck { eip: 0x100 }));

    // 7. End-to-end DOS run with block compiler enabled: ring-3 unaligned read delivers IDT vector 17 (#AC) with error code 0.
    let mut p = crate::dos::load(&[0xf4], "ac486.com").unwrap();
    p.image.cpu_model = CpuModel::I486Dx;
    p.image.real_mode = false;
    p.image.msw = 0x0001;
    p.image.cr0_hi = 0x0004; // AM=1
    p.image.fetch_base = 0;
    p.image.start = 0;
    p.image.end = 0x10000;
    p.image.tables = [(0x2f, 0x1000), (0xff, 0x2000)];
    // GDT: 0x08 ring-0 code, 0x10 ring-0 data, 0x18 ring-3 code, 0x20 ring-3 data, 0x28 32-bit TSS at 0x3000.
    p.ram.write_bytes(0x1008, &0x00cf_9a00_0000_ffffu64.to_le_bytes()).unwrap();
    p.ram.write_bytes(0x1010, &0x00cf_9200_0000_ffffu64.to_le_bytes()).unwrap();
    p.ram.write_bytes(0x1018, &0x00cf_fa00_0000_ffffu64.to_le_bytes()).unwrap();
    p.ram.write_bytes(0x1020, &0x00cf_f200_0000_ffffu64.to_le_bytes()).unwrap();
    p.ram.write_bytes(0x1028, &0x0000_8900_3000_0067u64.to_le_bytes()).unwrap();
    p.image.ldt_tr[1] = crate::address::SystemSegment { selector: 0x28, base: 0x3000, limit: 0x67, kind: 0x0b };
    p.ram.store(0x3004, MemWidth::Dword, 0x9000).unwrap(); // TSS ESP0
    p.ram.store(0x3008, MemWidth::Word, 0x0010).unwrap();  // TSS SS0
    let gate_17 = 0x5000u64 | (0x08u64 << 16) | (0x8eu64 << 40); // interrupt gate DPL 0 -> 0x5000
    p.ram.write_bytes(0x2000 + 17 * 8, &gate_17.to_le_bytes()).unwrap();
    // Ring-3 code at 0x600: NOP; MOV EAX, [0x2002] (unaligned dword)
    p.ram.write_bytes(0x600, &[0x90, 0x8b, 0x05, 0x02, 0x20, 0x00, 0x00]).unwrap();
    // Handler at 0x5000: POP ECX (error code 0); ADD DWORD PTR [ESP+8], 0xfffbffff (clear AC); POP EDX; ... wait: keep simple: POP ECX (errcode->ECX); MOV EDX, [ESP] (fault EIP->EDX); HLT
    p.ram.write_bytes(0x5000, &[0x59, 0x8b, 0x14, 0x24, 0xf4]).unwrap();
    let code3 = SegmentCache { base: 0, limit: u32::MAX, access: SegmentAccess::Code { readable: true, conforming: false, big: true, dpl: 3 } };
    let data3 = SegmentCache { base: 0, limit: u32::MAX, access: SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl: 3 } };
    p.image.selectors = [0x23, 0x1b, 0x23, 0x23, 0x23, 0x23];
    p.image.segments = [data3; 6];
    p.image.segments[1] = code3;
    p.selectors = p.image.selectors;
    p.cpu.eip = 0x600;
    p.cpu.regs[4] = 0x8000;
    p.cpu.regs[1] = 0xdead_beef;
    p.cpu.eflags = 0x0004_0002; // AC=1, IF=0
    p.blocks.mode = Some(crate::precompiled::Mode::On);
    let res = crate::dos::run(p, 20).unwrap();
    assert_eq!(res.instructions.get("#AC (vector 11h)"), Some(&1));
    assert_eq!(res.loaded.cpu.regs[1], 0, "#AC error code must be 0");
    assert_eq!(res.loaded.cpu.regs[2], 0x601, "#AC return EIP must point at unaligned MOV");
    assert!(matches!(res.stop, crate::dos::Stop::Monitor(_)));

    // 8. Emitted Rust parity for #AC: verify emitted body returns ExecError::AlignmentCheck too.
    let (image, ram, cpu) = setup_ring3_ac_cpu(&[0x8b, 0x03], CpuModel::I486Dx, true, true, 3);
    let decoded = image.decode(&ram, cpu.eip).unwrap();
    let crate::guest::Operation::Pil { program, .. } = &decoded.operation else { panic!() };
    let emitted = crate::emit_rust_body(program, None);
    assert!(emitted.contains("check_align"), "emitted Rust must enforce alignment check: {emitted}");
}

#[test]
fn eflags_id_bit_is_writable_on_586_and_686_only() {
    // PUSHFD; POP EAX; XOR EAX, 0x200000; PUSH EAX; POPFD; PUSHFD; POP EBX
    let code = [
        0x9c,                         // PUSHFD
        0x58,                         // POP EAX
        0x35, 0x00, 0x00, 0x20, 0x00, // XOR EAX, 0x0020_0000
        0x50,                         // PUSH EAX
        0x9d,                         // POPFD
        0x9c,                         // PUSHFD
        0x5b,                         // POP EBX
    ];
    for (model, expect_id) in [
        (CpuModel::I386, false),
        (CpuModel::I486Dx, false),
        (CpuModel::I586, true),
        (CpuModel::I686, true),
    ] {
        let (mut image, mut ram, mut cpu) = setup_cpu(&code, model, true, true);
        cpu.regs[4] = 0x2000;
        cpu.eflags = 0x0000_0002;
        for _ in 0..7 {
            step_one(&mut image, &mut ram, &mut cpu).unwrap();
        }
        let toggled = (cpu.regs[3] & 0x0020_0000) != 0;
        assert_eq!(toggled, expect_id, "EFLAGS.ID toggle mismatch on {model:?}");
    }
}

#[test]
fn rdmsr_wrmsr_and_cpuid_msr_bit() {
    // Decode checks: 0F 30 (WRMSR) and 0F 32 (RDMSR) require 586+ and reject LOCK.
    for bytes in [&[0x0f, 0x30][..], &[0x0f, 0x32][..]] {
        for model in [CpuModel::I386, CpuModel::I486Dx] {
            let (image, ram, cpu) = setup_cpu(bytes, model, true, true);
            assert!(image.decode(&ram, cpu.eip).is_err(), "{bytes:02x?} should fail on {model:?}");
        }
        for model in [CpuModel::I586, CpuModel::I686] {
            let (image, ram, cpu) = setup_cpu(bytes, model, true, true);
            assert!(image.decode(&ram, cpu.eip).is_ok(), "{bytes:02x?} should decode on {model:?}");
            let mut locked = vec![0xf0];
            locked.extend_from_slice(bytes);
            let (image, ram, cpu) = setup_cpu(&locked, model, true, true);
            assert!(image.decode(&ram, cpu.eip).is_err(), "LOCK {bytes:02x?} must be rejected");
        }
    }

    // Run on 686:
    // MOV EAX, 1; CPUID; MOV [0200h], EDX;
    // MOV ECX, 10h; MOV EAX, 0x12345678; MOV EDX, 0x9abcdef0; WRMSR;
    // XOR EAX, EAX; XOR EDX, EDX; RDMSR; MOV [0204h], EAX; MOV [0208h], EDX;
    // MOV ECX, 8Bh; XOR EAX, EAX; XOR EDX, EDX; WRMSR; RDMSR; MOV [020Ch], EAX; MOV [0210h], EDX;
    // HLT
    #[rustfmt::skip]
    let code: &[u8] = &[
        0x66, 0xb8, 0x01, 0x00, 0x00, 0x00,             // MOV EAX, 1
        0x0f, 0xa2,                                     // CPUID
        0x66, 0x89, 0x16, 0x00, 0x02,                   // MOV [0200h], EDX
        0x66, 0xb9, 0x10, 0x00, 0x00, 0x00,             // MOV ECX, 0x10
        0x66, 0xb8, 0x78, 0x56, 0x34, 0x12,             // MOV EAX, 0x12345678
        0x66, 0xba, 0xf0, 0xde, 0xbc, 0x9a,             // MOV EDX, 0x9abcdef0
        0x0f, 0x30,                                     // WRMSR
        0x66, 0x31, 0xc0,                               // XOR EAX, EAX
        0x66, 0x31, 0xd2,                               // XOR EDX, EDX
        0x0f, 0x32,                                     // RDMSR
        0x66, 0xa3, 0x04, 0x02,                         // MOV [0204h], EAX
        0x66, 0x89, 0x16, 0x08, 0x02,                   // MOV [0208h], EDX
        0x66, 0xb9, 0x8b, 0x00, 0x00, 0x00,             // MOV ECX, 0x8b
        0x66, 0x31, 0xc0,                               // XOR EAX, EAX
        0x66, 0x31, 0xd2,                               // XOR EDX, EDX
        0x0f, 0x30,                                     // WRMSR
        0x0f, 0x32,                                     // RDMSR
        0x66, 0xa3, 0x0c, 0x02,                         // MOV [020Ch], EAX
        0x66, 0x89, 0x16, 0x10, 0x02,                   // MOV [0210h], EDX
        0xf4,                                           // HLT
    ];
    let mut p = crate::dos::load(code, "msr.com").unwrap();
    p.select_cpu(CpuModel::I686).unwrap();
    p.cpu.eflags = 0x002;
    let res = crate::dos::run(p, 50).unwrap();
    assert!(matches!(res.stop, crate::dos::Stop::Monitor(_)), "{:?}", res.stop);
    let base = res.loaded.image.segments[3].base;
    let cpuid_edx = res.loaded.ram.load(base + 0x200, MemWidth::Dword).unwrap();
    assert_ne!(cpuid_edx & 0x20, 0, "CPUID leaf 1 EDX must advertise MSR bit 5");
    assert_ne!(cpuid_edx & 0x100, 0, "CPUID leaf 1 EDX must advertise CX8 bit 8");
    assert_eq!(res.loaded.ram.load(base + 0x204, MemWidth::Dword).unwrap(), 0x1234_5678);
    assert_eq!(res.loaded.ram.load(base + 0x208, MemWidth::Dword).unwrap(), 0x9abc_def0);
    assert_eq!(res.loaded.ram.load(base + 0x20c, MemWidth::Dword).unwrap(), 0);
    assert_eq!(res.loaded.ram.load(base + 0x210, MemWidth::Dword).unwrap(), 0);

    // Unimplemented MSR (ECX = 0x1B IA32_APIC_BASE) faults with #GP(0).
    let bad_msr = [0x66, 0xb9, 0x1b, 0x00, 0x00, 0x00, 0x0f, 0x32, 0xf4];
    let mut p = crate::dos::load(&bad_msr, "badmsr.com").unwrap();
    p.select_cpu(CpuModel::I686).unwrap();
    let res = crate::dos::run(p, 20).unwrap();
    assert!(
        matches!(res.stop, crate::dos::Stop::Fault(ref msg) if msg.contains("GeneralProtection")),
        "expected #GP fault on unknown MSR, got {:?}",
        res.stop
    );
}

#[test]
fn cmpxchg8b_match_mismatch_lock_flags_and_fault_rollback() {
    let flat_ds = SegmentCache {
        base: 0,
        limit: 0xffff_ffff,
        access: SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl: 0 },
    };
    let mem_form = [0x0f, 0xc7, 0x0d, 0x00, 0x10, 0x00, 0x00]; // CMPXCHG8B [0x1000]
    let locked_mem = [0xf0, 0x0f, 0xc7, 0x0d, 0x00, 0x10, 0x00, 0x00]; // LOCK CMPXCHG8B [0x1000]

    // Decode gating: requires 586+, rejects register mod==3 and non-/1 extensions.
    for model in [CpuModel::I386, CpuModel::I486Dx] {
        let (image, ram, cpu) = setup_cpu(&mem_form, model, true, true);
        assert!(image.decode(&ram, cpu.eip).is_err(), "{model:?} must reject CMPXCHG8B");
    }
    for model in [CpuModel::I586, CpuModel::I686] {
        for bytes in [&mem_form[..], &locked_mem[..]] {
            let (image, ram, cpu) = setup_cpu(bytes, model, true, true);
            assert!(image.decode(&ram, cpu.eip).is_ok(), "{model:?} should accept {bytes:02x?}");
        }
        for bad in [
            &[0x0f, 0xc7, 0xc8][..],                                     // mod == 3 (register)
            &[0xf0, 0x0f, 0xc7, 0xc8][..],                               // LOCK + mod == 3
            &[0x0f, 0xc7, 0x05, 0x00, 0x10, 0x00, 0x00][..],             // /0
            &[0xf0, 0x0f, 0xc7, 0x05, 0x00, 0x10, 0x00, 0x00][..],       // LOCK /0
            &[0x0f, 0xc7, 0x15, 0x00, 0x10, 0x00, 0x00][..],             // /2
            &[0xf0, 0x0f, 0xc7, 0x15, 0x00, 0x10, 0x00, 0x00][..],       // LOCK /2
        ] {
            let (image, ram, cpu) = setup_cpu(bad, model, true, true);
            assert!(image.decode(&ram, cpu.eip).is_err(), "{model:?} must reject {bad:02x?}");
        }
    }

    // Equal case in 32-bit mode (with & without LOCK) and with 66h override in 16-bit mode:
    // EDX:EAX == [0x1000..0x1008] -> stores ECX:EBX, sets ZF, preserves other arithmetic flags.
    for (bytes, wide, addr32) in [
        (&mem_form[..], true, true),
        (&locked_mem[..], true, true),
        (&[0x66, 0x0f, 0xc7, 0x0e, 0x00, 0x10][..], false, false),
    ] {
        let (mut image, mut ram, mut cpu) = setup_cpu(bytes, CpuModel::I586, wide, addr32);
        image.segments[3] = if addr32 { flat_ds } else { SegmentCache::real_mode(0) };
        ram.store(0x1000, MemWidth::Dword, 0x1122_3344).unwrap();
        ram.store(0x1004, MemWidth::Dword, 0x5566_7788).unwrap();
        cpu.regs[0] = 0x1122_3344; // EAX
        cpu.regs[2] = 0x5566_7788; // EDX
        cpu.regs[3] = 0xdead_beef; // EBX
        cpu.regs[1] = 0xcafe_babe; // ECX
        cpu.eflags = 0x0881 | 0x0002; // CF | SF | OF (ZF=0, PF=0, AF=0)
        step_one(&mut image, &mut ram, &mut cpu).unwrap();
        assert_eq!(ram.load(0x1000, MemWidth::Dword).unwrap(), 0xdead_beef);
        assert_eq!(ram.load(0x1004, MemWidth::Dword).unwrap(), 0xcafe_babe);
        assert_eq!(cpu.regs[0], 0x1122_3344);
        assert_eq!(cpu.regs[2], 0x5566_7788);
        assert_eq!(cpu.regs[3], 0xdead_beef);
        assert_eq!(cpu.regs[1], 0xcafe_babe);
        assert_eq!(cpu.eflags & ARITH_6_FLAGS, 0x0881 | 0x0040); // ZF set, CF|SF|OF preserved
    }

    // Unequal cases (low-dword mismatch and high-dword mismatch):
    // clears ZF, loads m64 into EDX:EAX, leaves memory & ECX:EBX intact, preserves other flags.
    for (mem_lo, mem_hi) in [(0xaaaa_bbbb, 0x5566_7788), (0x1122_3344, 0xcccc_dddd)] {
        let (mut image, mut ram, mut cpu) = setup_cpu(&mem_form, CpuModel::I686, true, true);
        image.segments[3] = flat_ds;
        ram.store(0x1000, MemWidth::Dword, mem_lo).unwrap();
        ram.store(0x1004, MemWidth::Dword, mem_hi).unwrap();
        cpu.regs[0] = 0x1122_3344;
        cpu.regs[2] = 0x5566_7788;
        cpu.regs[3] = 0xdead_beef;
        cpu.regs[1] = 0xcafe_babe;
        cpu.eflags = 0x08d5 | 0x0002; // all arithmetic flags set, including ZF=1
        step_one(&mut image, &mut ram, &mut cpu).unwrap();
        assert_eq!(ram.load(0x1000, MemWidth::Dword).unwrap(), mem_lo);
        assert_eq!(ram.load(0x1004, MemWidth::Dword).unwrap(), mem_hi);
        assert_eq!(cpu.regs[0], mem_lo);
        assert_eq!(cpu.regs[2], mem_hi);
        assert_eq!(cpu.regs[3], 0xdead_beef);
        assert_eq!(cpu.regs[1], 0xcafe_babe);
        assert_eq!(cpu.eflags & ARITH_6_FLAGS, 0x08d5 & !0x0040); // ZF cleared, others preserved
    }

    // Fault rollback: full read-only m64 faults on both match and mismatch with no changes.
    for (eax, edx) in [(0x1122_3344, 0x5566_7788), (0x0000_0001, 0x5566_7788)] {
        let (mut image, mut ram, mut cpu) = setup_cpu(&mem_form, CpuModel::I586, true, true);
        image.segments[3] = flat_ds;
        ram.store(0x1000, MemWidth::Dword, 0x1122_3344).unwrap();
        ram.store(0x1004, MemWidth::Dword, 0x5566_7788).unwrap();
        ram.protect(0x1000, 8).unwrap();
        cpu.regs[0] = eax;
        cpu.regs[2] = edx;
        cpu.regs[3] = 0xdead_beef;
        cpu.regs[1] = 0xcafe_babe;
        cpu.eflags = 0x0042;
        let saved = (cpu.clone(), image.clone());
        assert!(matches!(step_one(&mut image, &mut ram, &mut cpu), Err(ExecError::MemoryAccess { write: true, .. })));
        assert_eq!((cpu, image), saved);
        assert_eq!(ram.load(0x1000, MemWidth::Dword).unwrap(), 0x1122_3344);
        assert_eq!(ram.load(0x1004, MemWidth::Dword).unwrap(), 0x5566_7788);
    }

    // Partial write-protection fault: second dword read-only leaves first dword, registers, and flags intact.
    let (mut image, mut ram, mut cpu) = setup_cpu(&mem_form, CpuModel::I686, true, true);
    image.segments[3] = flat_ds;
    ram.store(0x1000, MemWidth::Dword, 0x1122_3344).unwrap();
    ram.store(0x1004, MemWidth::Dword, 0x5566_7788).unwrap();
    ram.protect(0x1004, 4).unwrap();
    cpu.regs[0] = 0x1122_3344;
    cpu.regs[2] = 0x5566_7788;
    cpu.regs[3] = 0xdead_beef;
    cpu.regs[1] = 0xcafe_babe;
    cpu.eflags = 0x0002;
    let saved = (cpu.clone(), image.clone());
    assert!(matches!(step_one(&mut image, &mut ram, &mut cpu), Err(ExecError::MemoryAccess { write: true, .. })));
    assert_eq!((cpu, image), saved);
    assert_eq!(ram.load(0x1000, MemWidth::Dword).unwrap(), 0x1122_3344);
    assert_eq!(ram.load(0x1004, MemWidth::Dword).unwrap(), 0x5566_7788);
}

#[test]
fn cpuid_invariant_tsc_leaves_and_tsc_adjust_msr() {
    let run_cpuid = |model: CpuModel, leaf: u32, subleaf: u32| -> [u32; 4] {
        let code = [0x0f, 0xa2, 0xf4]; // CPUID; HLT
        let mut p = crate::dos::load(&code, "cpuid.com").unwrap();
        p.select_cpu(model).unwrap();
        p.cpu.eflags = 0x002;
        p.cpu.regs[0] = leaf;
        p.cpu.regs[1] = subleaf;
        let res = crate::dos::run(p, 10).unwrap();
        assert!(matches!(res.stop, crate::dos::Stop::Monitor(_)), "{:?}", res.stop);
        let r = res.loaded.cpu.regs;
        [r[0], r[3], r[1], r[2]] // [EAX, EBX, ECX, EDX]
    };

    // 686 exposes CPUID leaves 0x07 (subleaf 0), 0x15, 0x8000_0000, 0x8000_0007.
    let l0 = run_cpuid(CpuModel::I686, 0, 0);
    assert_eq!(l0[0], 0x15);
    assert_eq!((l0[1], l0[3], l0[2]), (0x756e_6547, 0x4965_6e69, 0x6c65_746e));
    // Leaf 2 must terminate after one query, regardless of the incoming ECX.
    assert_eq!(run_cpuid(CpuModel::I686, 2, 0), [1, 0, 0, 0]);
    assert_eq!(run_cpuid(CpuModel::I686, 2, u32::MAX), [1, 0, 0, 0]);
    assert_eq!(run_cpuid(CpuModel::I686, 7, 0), [0, 1 << 1, 0, 0]);
    assert_eq!(run_cpuid(CpuModel::I686, 7, 1), [0, 0, 0, 0]);
    assert_eq!(
        run_cpuid(CpuModel::I686, 0x15, 0),
        [
            crate::pc::ports::TSC_RATIO_DENOMINATOR,
            crate::pc::ports::TSC_RATIO_NUMERATOR,
            crate::pc::ports::TSC_CRYSTAL_HZ,
            0,
        ]
    );
    assert_eq!(run_cpuid(CpuModel::I686, 0x8000_0000, 0), [0x8000_0007, 0, 0, 0]);
    assert_eq!(run_cpuid(CpuModel::I686, 0x8000_0007, 0), [0, 0, 0, 1 << 8]);

    // 586 keeps max basic leaf 1, returns zero for extended/new leaves, and faults on MSR 3Bh.
    assert_eq!(run_cpuid(CpuModel::I586, 0, 0)[0], 1);
    for (leaf, subleaf) in [(2, 0), (7, 0), (0x15, 0), (0x8000_0000, 0), (0x8000_0007, 0)] {
        assert_eq!(run_cpuid(CpuModel::I586, leaf, subleaf), [0, 0, 0, 0], "leaf {leaf:#x}");
    }
    let bad_3b = [0x66, 0xb9, 0x3b, 0x00, 0x00, 0x00, 0x0f, 0x32, 0xf4]; // MOV ECX, 3Bh; RDMSR; HLT
    let mut p = crate::dos::load(&bad_3b, "msr3b.com").unwrap();
    p.select_cpu(CpuModel::I586).unwrap();
    let res = crate::dos::run(p, 10).unwrap();
    assert!(
        matches!(res.stop, crate::dos::Stop::Fault(ref msg) if msg.contains("GeneralProtection")),
        "expected #GP on MSR 3Bh for i586, got {:?}",
        res.stop
    );

    // 686 clockless and clocked RDMSR/WRMSR 3Bh, WRMSR 10h, RDTSC round-trips.
    #[rustfmt::skip]
    let msr_code: &[u8] = &[
        0x66, 0xb9, 0x10, 0x00, 0x00, 0x00, // MOV ECX, 10h
        0x66, 0x31, 0xc0,                   // XOR EAX, EAX
        0x66, 0x31, 0xd2,                   // XOR EDX, EDX
        0x0f, 0x30,                         // WRMSR (zero TSC)
        0x0f, 0x31,                         // RDTSC
        0x66, 0xa3, 0x00, 0x02,             // MOV [0200h], EAX
        0x66, 0x89, 0x16, 0x04, 0x02,       // MOV [0204h], EDX
        0x66, 0xb9, 0x3b, 0x00, 0x00, 0x00, // MOV ECX, 3Bh
        0x66, 0x31, 0xc0,                   // XOR EAX, EAX
        0x66, 0x31, 0xd2,                   // XOR EDX, EDX
        0x0f, 0x32,                         // RDMSR (read IA32_TSC_ADJUST)
        0x66, 0xa3, 0x08, 0x02,             // MOV [0208h], EAX
        0x66, 0x89, 0x16, 0x0c, 0x02,       // MOV [020Ch], EDX
        0x66, 0xb8, 0x88, 0x13, 0x00, 0x00, // MOV EAX, 5000
        0x66, 0x31, 0xd2,                   // XOR EDX, EDX
        0x0f, 0x30,                         // WRMSR (write IA32_TSC_ADJUST = 5000)
        0x0f, 0x31,                         // RDTSC
        0x66, 0xa3, 0x10, 0x02,             // MOV [0210h], EAX
        0x66, 0x89, 0x16, 0x14, 0x02,       // MOV [0214h], EDX
        0x0f, 0x32,                         // RDMSR (read back IA32_TSC_ADJUST)
        0x66, 0xa3, 0x18, 0x02,             // MOV [0218h], EAX
        0x66, 0x89, 0x16, 0x1c, 0x02,       // MOV [021Ch], EDX
        0xf4,                               // HLT
    ];
    for clock_offset in [None, Some(0)] {
        let mut p = crate::dos::load(msr_code, "tscadj.com").unwrap();
        p.select_cpu(CpuModel::I686).unwrap();
        p.clock_offset = clock_offset;
        p.cpu.eflags = 0x002;
        if clock_offset.is_some() {
            let _ = p.speaker.pit_now(clock_offset);
        }
        let res = crate::dos::run(p, 60).unwrap();
        assert!(matches!(res.stop, crate::dos::Stop::Monitor(_)), "{:?}", res.stop);
        let base = res.loaded.image.segments[3].base;
        let q = |off: u32| -> u64 {
            let lo = res.loaded.ram.load(base + off, MemWidth::Dword).unwrap();
            let hi = res.loaded.ram.load(base + off + 4, MemWidth::Dword).unwrap();
            (u64::from(hi) << 32) | u64::from(lo)
        };
        let t0 = q(0x200);
        let adj0 = q(0x208);
        let t1 = q(0x210);
        let adj1 = q(0x218);
        assert_eq!(adj1, 5000, "clock={clock_offset:?}");
        if clock_offset.is_none() {
            assert_eq!(t0, 1);
            assert_eq!(adj0, 0);
            assert_eq!(t1, 5002);
        } else {
            assert!(t0 >= 1 && t0 < crate::pc::ports::TSC_HZ, "clocked t0={t0}");
            let delta = t1.wrapping_sub(t0);
            assert!(delta >= 5000 && delta < crate::pc::ports::TSC_HZ, "clocked delta={delta} (t0={t0}, t1={t1}, adj0={adj0})");
        }
    }
}
