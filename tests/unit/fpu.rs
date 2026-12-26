#[test]
fn supercalc_fldlg2_pushes_exact_x87_log10_2(){
    // SuperCalc 5.5 executes D9 EC when committing a numeric cell.
    let bytes=[0xdb,0xe3,0xd9,0xec,0xcd,0x20];
    let mut p=dos::load(&bytes,"supercalc-fldlg2.com").unwrap();
    p.fpu=Fpu::present();
    let result=dos::run(p,12).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    let state=result.loaded.fpu.state().unwrap();
    assert_eq!(state.top(),7);
    assert_eq!(state.st(0),Some(Extended80::from_bits(0x9a20_9a84_fbcf_f799,0x3ffd)));
    assert_eq!(state.st(1),None);
    assert_eq!(state.status&0x003f,0);
}

#[test]
fn supercalc_fldlg2_full_stack_does_not_mutate_stack(){
    let p=dos::load(&[0xd9,0xec],"supercalc-fldlg2-full.com").unwrap();
    let mut cpu=p.cpu.clone();let mut ram=p.ram.clone();
    let mut fpu=PresentFpu::default();
    for _ in 0..8{fpu.state.push(Extended80::from_bits(1u64<<63,0x3fff)).unwrap();}
    let before=fpu.state.clone();
    assert_eq!(fpu.execute(&instruction(&[0xd9,0xec]),&mut cpu,&mut ram,&p.image),
               Outcome::StackFault(StackError::Overflow));
    assert_eq!(fpu.state.tag_word(),before.tag_word());
    assert_eq!(fpu.state.status,before.status);
    for i in 0..8{assert_eq!(fpu.state.st(i),before.st(i));}
    assert_eq!(cpu,p.cpu);
    assert_eq!(ram,p.ram);
}

#[test]
fn present_80387_fldpi_pushes_exact_80bit_constant(){
    // The System Information application stops on D9 EB (FLDPI).
    let bytes=[0xdb,0xe3,0xd9,0xeb,0xcd,0x20]; // FNINIT; FLDPI; INT 20h
    let mut p=dos::load(&bytes,"system-info-fldpi.com").unwrap();
    p.fpu=Fpu::present();
    let result=dos::run(p,12).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    let state=result.loaded.fpu.state().unwrap();
    assert_eq!(state.top(),7);
    assert_eq!(state.st(0),Some(Extended80::from_bits(0xc90f_daa2_2168_c235,0x4000)));
    assert_eq!(state.st(1),None);
    assert_eq!(state.control,0x037f);
    assert_eq!(state.status&0x003f,0);
}
#[test]
fn fractint_fldln2_pushes_exact_80bit_constant(){
    // FractInt's batch-mode startup stops on D9 ED (FLDLN2).
    let bytes=[0xdb,0xe3,0xd9,0xed,0xcd,0x20]; // FNINIT; FLDLN2; INT 20h
    let mut p=dos::load(&bytes,"fldln2.com").unwrap();
    p.fpu=Fpu::present();
    let result=dos::run(p,12).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    let state=result.loaded.fpu.state().unwrap();
    assert_eq!(state.top(),7);
    assert_eq!(state.st(0),Some(Extended80::from_bits(0xb172_17f7_d1cf_79ac,0x3ffe)));
    assert_eq!(state.st(1),None);
    assert_eq!(state.control,0x037f);
    assert_eq!(state.status&0x003f,0);
}
#[test]
fn present_80387_fldpi_full_stack_is_atomic(){
    let p=dos::load(&[0xd9,0xeb],"fldpi-overflow.com").unwrap();
    let mut cpu=p.cpu.clone();let mut ram=p.ram.clone();
    let mut fpu=PresentFpu::default();
    for _ in 0..8{fpu.state.push(Extended80::from_bits(1u64<<63,0x3fff)).unwrap();}
    let before=fpu.state.clone();
    assert_eq!(fpu.execute(&instruction(&[0xd9,0xeb]),&mut cpu,&mut ram,&p.image),
               Outcome::StackFault(StackError::Overflow));
    assert_eq!(fpu.state.tag_word(),before.tag_word());
    assert_eq!(fpu.state.status,before.status);
    for i in 0..8{assert_eq!(fpu.state.st(i),before.st(i));}
    assert_eq!(cpu,p.cpu);
    assert_eq!(ram,p.ram);
}

use crate::fpu::*;
use crate::{Cpu, guest::Image};
use crate::{dos, memory::MemWidth};

#[test]
fn present_80387_fxtract_preserves_exact_significand_and_pushes_exponent(){
 for (significand,sign_exp,exponent) in [(0x8000000000000000,0x3fff,0),(0xc000000000000001,0xc002,3),(0x8000000000000001,0x0001,-16382),(0xffffffffffffffff,0x7ffe,16383)]{
  let p=dos::load(&[0xd9,0xf4],"extract.com").unwrap();let mut cpu=p.cpu.clone();let mut ram=p.ram.clone();
  let mut fpu=PresentFpu::default();fpu.state.push(Extended80::from_bits(significand,sign_exp)).unwrap();
  assert_eq!(fpu.execute(&instruction(&[0xd9,0xf4]),&mut cpu,&mut ram,&p.image),Outcome::Completed);
  assert_eq!(fpu.state.st(0),Some(Extended80::from_bits(significand,(sign_exp&0x8000)|0x3fff)));
  assert_eq!(fpu.state.st(1),Some(convert::from_i32(exponent)));assert_eq!(cpu,p.cpu);assert_eq!(ram,p.ram);
 }
}

#[test]
fn present_80387_fxtract_overflow_does_not_replace_the_source(){
 let p=dos::load(&[0xd9,0xf4],"extract-full.com").unwrap();let mut cpu=p.cpu.clone();let mut ram=p.ram.clone();let mut fpu=PresentFpu::default();
 let one=Extended80::from_bits(1<<63,0x3fff);for _ in 0..8{fpu.state.push(one).unwrap();}
 let before=fpu.state.clone();assert!(matches!(fpu.execute(&instruction(&[0xd9,0xf4]),&mut cpu,&mut ram,&p.image),Outcome::StackFault(_)));
 assert_eq!(fpu.state.status,before.status);assert_eq!(fpu.state.tag_word(),before.tag_word());for i in 0..8{assert_eq!(fpu.state.st(i),before.st(i));}
}

#[test]
fn present_80387_ftst_sets_comparison_codes_without_popping_or_changing_cpu(){
 for (value,codes) in [
  (Extended80::from_bits(1u64<<63,0x3fff),0),
  (Extended80::from_bits(1u64<<63,0xbfff),0x0100),
  (Extended80::default(),0x4000),
  (Extended80::from_bits(0,0x8000),0x4000),
  (Extended80::from_bits(1u64<<63,0x7fff),0),
  (Extended80::from_bits(1u64<<63,0xffff),0x0100),
 ]{
  let p=dos::load(&[0xd9,0xe4],"zero-test.com").unwrap();
  let mut cpu=p.cpu.clone();let mut ram=p.ram.clone();let before_cpu=cpu.clone();
  let mut fpu=PresentFpu::default();fpu.state.push(value).unwrap();fpu.state.status|=0x4700|0x20;
  let before=fpu.state.clone();
  assert_eq!(fpu.execute(&instruction(&[0xd9,0xe4]),&mut cpu,&mut ram,&p.image),Outcome::Completed);
  assert_eq!(fpu.state.status,(before.status&!0x4700)|codes);
  assert_eq!(fpu.state.st(0),Some(value));assert_eq!(fpu.state.tag_word(),before.tag_word());
  assert_eq!(cpu,before_cpu);assert_eq!(ram,p.ram);
 }
}

#[test]
fn present_80387_ftst_empty_and_nan_leave_the_stack_and_status_unchanged(){
 let p=dos::load(&[0xd9,0xe4],"zero-invalid.com").unwrap();
 let mut cpu=p.cpu.clone();let mut ram=p.ram.clone();
 let mut fpu=PresentFpu::default();fpu.state.status|=0x4700;let before=fpu.state.clone();
 assert_eq!(fpu.execute(&instruction(&[0xd9,0xe4]),&mut cpu,&mut ram,&p.image),
            Outcome::StackFault(StackError::Underflow));
 assert_eq!(fpu.state.status,before.status);assert_eq!(fpu.state.st(0),before.st(0));assert_eq!(fpu.state.tag_word(),before.tag_word());

 // Unmasked IM=0 with QNaN stops atomically when error_irq is off.
 let qnan=Extended80::from_bits(0xc000000000000001,0x7fff);
 let mut fpu=PresentFpu::default();fpu.state.control&=!0x0001;
 fpu.state.push(qnan).unwrap();fpu.state.status|=0x4700;let before=fpu.state.clone();
 assert_eq!(fpu.execute(&instruction(&[0xd9,0xe4]),&mut cpu,&mut ram,&p.image),Outcome::Unsupported);
 assert_eq!(fpu.state.status,before.status);assert_eq!(fpu.state.st(0),before.st(0));assert_eq!(fpu.state.tag_word(),before.tag_word());

 // Masked IM=1 with QNaN sets C3|C2|C0|IE, clears C1, and keeps ST(0) and TOP.
 let mut fpu=PresentFpu::default();fpu.state.control=0x037f;
 fpu.state.push(qnan).unwrap();fpu.state.status|=0x0200;let before=fpu.state.clone();
 assert_eq!(fpu.execute(&instruction(&[0xd9,0xe4]),&mut cpu,&mut ram,&p.image),Outcome::Completed);
 assert_eq!(fpu.state.status&0x4701,0x4501);
 assert_eq!(fpu.state.st(0),Some(qnan));assert_eq!(fpu.state.tag_word(),before.tag_word());
 assert_eq!(fpu.state.top(),before.top());
}

#[test]
fn present_80387_fbld_exact_digits_sign_zero_and_padding(){
 for magnitude in [0i64,1,42,123456789012345678,999999999999999999]{
  for negative in [false,true]{
   let mut raw=[0u8;10];let mut digits=magnitude;
   for byte in &mut raw[..9]{*byte=(digits%10)as u8;digits/=10;*byte|=((digits%10)as u8)<<4;digits/=10;}
   raw[9]=if negative{0xff}else{0x7f};
   let mut p=dos::load(&[0xdf,0x26,0,2,0xcd,0x20],"decimal.com").unwrap();p.fpu=Fpu::present();
   let base=p.image.segments[3].base;p.ram.write_bytes(base+0x200,&raw).unwrap();
   let ram=p.ram.clone();let result=dos::run(p,8).unwrap();
   assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
   let mut expected=convert::from_i64(magnitude);if negative{expected.sign_exponent|=0x8000;}
   assert_eq!(result.loaded.fpu.state().unwrap().st(0),Some(expected));assert_eq!(result.loaded.ram,ram);
  }
 }
}

#[test]
fn present_80387_fbld_invalid_and_cross_segment_read_do_not_push(){
 for (offset,invalid) in [(0x200u16,true),(0xfff8,false)]{
  let [lo,hi]=offset.to_le_bytes();let mut p=dos::load(&[0xdf,0x26,lo,hi,0xcd,0x20],"decimal-fault.com").unwrap();
  p.fpu=Fpu::present();let base=p.image.segments[3].base;
  if invalid{p.ram.write_bytes(base+u32::from(offset),&[0xfa,0,0,0,0,0,0,0,0,0]).unwrap();}
  let ram=p.ram.clone();let result=dos::run(p,8).unwrap();
  assert!(matches!(result.stop,dos::Stop::Fault(_)));assert_eq!(result.completed,0);
  assert_eq!(result.loaded.fpu.state().unwrap().tag_word(),0xffff);assert_eq!(result.loaded.ram,ram);
 }
}

fn instruction(bytes: &[u8]) -> Instruction {
    decode(|at| bytes.get(at as usize).copied().ok_or(())).unwrap().unwrap()
}

#[test]
fn fpu_envelope_lengths_cover_register_memory_sib_and_wait() {
    for (bytes, length) in [
        (&[0xdb,0xe3][..],2), (&[0xdf,0xe0][..],2),
        (&[0xd9,0x3e,0x00,0x02][..],4),
        (&[0x26,0xd9,0x7e,0xfe][..],4),
        (&[0x67,0xd9,0x3c,0x25,0,0,0,0][..],8),
        (&[0x67,0xdd,0xbc,0x8d,0,0,0,0][..],8),
        (&[0x66,0x9b,0xdb,0xe3][..],2),
    ] {
        let decoded=instruction(bytes);
        assert_eq!(decoded.length,length);
        assert_eq!(&decoded.bytes[..length as usize],&bytes[..length as usize]);
    }
}

#[test]
fn fpu_envelope_fetches_no_following_instruction() {
    assert_eq!(instruction(&[0x9b]).length,1);
    assert_eq!(instruction(&[0xdb,0xe3]).length,2);
    assert!(decode(|at| [0xd9].get(at as usize).copied().ok_or(())).is_err());
    assert!(decode(|at| [0x67,0xd9,0x3c].get(at as usize).copied().ok_or(())).is_err());
    for bytes in [&[0xf0,0xdb,0xe3][..],&[0xf3,0xdb,0xe3][..],&[0x66,0x66,0xdb,0xe3][..],&[0x90][..]] {
        assert!(decode(|at| bytes.get(at as usize).copied().ok_or(())).unwrap().is_none());
    }
}

#[test]
fn fpu_all_modrm_envelopes_consume_expected_displacements() {
    for addr32 in [false,true] {
        for m in 0..=255u8 {
            let mode=m>>6;let rm=m&7;
            let prefix=usize::from(addr32);
            let sib=usize::from(addr32&&mode!=3&&rm==4);
            // SIB=25h has no base, so mod=00 needs disp32.
            let displacement=match mode {
                3=>0,1=>1,2=>if addr32{4}else{2},
                _=>if addr32&&(rm==5||rm==4){4}else if !addr32&&rm==6{2}else{0},
            };
            let length=prefix+2+sib+displacement;
            let mut bytes=vec![];
            if addr32{bytes.push(0x67);}
            bytes.extend([0xd9,m]);
            if sib!=0{bytes.push(0x25);}
            bytes.resize(length,0);
            assert_eq!(instruction(&bytes).length as usize,length);
        }
    }
}

#[test]
fn fpu_esc_and_wait_obey_all_em_mp_ts_combinations_without_effects() {
    let (mut image,mut ram)=Image::load(&[0x90]).unwrap();
    let mut cpu=Cpu::default();cpu.regs=[0xa5a55a5a;8];cpu.eip=0x100;cpu.eflags=0xad7;
    let original=cpu.clone();let original_ram=ram.clone();
    let mut fpu=Fpu::default();
    assert!(!fpu.available());assert_eq!(fpu.equipment(0xffff),0xfffd);
    for msw in 0..16 {
        image.msw=msw;
        for bytes in [&[0xdb,0xe3][..],&[0xdf,0xe0][..],&[0xd9,0x3e,0,2][..],&[0x9b][..]] {
            let ins=instruction(bytes);
            let trap=if ins.opcode==0x9b{msw&2!=0&&msw&8!=0}else{msw&4!=0||msw&8!=0};
            assert_eq!(fpu.execute(&ins,&mut cpu,&mut ram,&image),
                if trap{Outcome::NotAvailable}else{Outcome::Completed});
            assert_eq!(cpu,original);assert_eq!(ram,original_ram);
        }
    }
}

#[test]
fn fpu_absent_probe_preserves_ax_and_memory_and_reaches_dos_exit() {
    let mut p=dos::load(&[0x9b,0xdb,0xe3,0xd9,0x3e,0,2,0xdf,0xe0,0x9b,0xcd,0x20],"fpu.com").unwrap();
    p.cpu.regs[0]=0xaabbffff;
    let at=p.image.segments[3].base+0x200;
    p.ram.store(at,MemWidth::Word,0xa55a).unwrap();
    let result=dos::run(p,20).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)));
    assert_eq!(result.loaded.cpu.regs[0],0xaabbffff);
    assert_eq!(result.loaded.ram.load(at,MemWidth::Word).unwrap(),0xa55a);
}

#[test]
fn fpu_nm_without_handler_reports_unavailable_at_original_ip() {
    let mut p=dos::load(&[0xdb,0xe3],"fpu.com").unwrap();
    p.image.msw|=4;
    let original=p.cpu.clone();let ram=p.ram.clone();
    let result=dos::run(p,2).unwrap();
    match result.stop {
        dos::Stop::Fault(detail)=>{
            assert!(detail.contains("80387 unavailable"));
            assert!(detail.contains("#NM (vector 07h)"));
            assert!(detail.contains("bytes=db e3"));
        },
        other=>panic!("{other:?}"),
    }
    assert_eq!(result.loaded.cpu,original);assert_eq!(result.loaded.ram,ram);
    assert_eq!(result.completed,0);
}

#[test]
fn fpu_nm_guest_handler_receives_prefix_ip_without_retiring_instruction() {
    let mut p=dos::load(&[0x66,0xdb,0xe3,0x90,0x90,0x90,0x90,0x90,0xf4],"fpu.com").unwrap();
    p.image.msw|=4;
    let cs=p.selectors[1];
    p.ram.store(7*4,MemWidth::Dword,(u32::from(cs)<<16)|0x108).unwrap();
    let ss=p.image.segments[2].base;
    let sp=p.cpu.regs[4]&0xffff;
    let result=dos::run(p,1).unwrap();
    assert!(matches!(result.stop,dos::Stop::Budget));
    assert_eq!(result.loaded.cpu.eip,0x108);
    assert_eq!(result.loaded.ram.load(ss+sp-6,MemWidth::Word).unwrap(),0x100);
    assert_eq!(result.completed,0);
    assert_eq!(result.loaded.cpu.eflags&0x300,0);
}

#[test]
fn fpu_backend_survives_session_slices_and_reports_absence_in_bios() {
    let p=dos::load(&[0xdb,0xe3,0x9b,0xcd,0x11,0xcd,0x20],"fpu.com").unwrap();
    let first=dos::run(p,1).unwrap();
    assert!(matches!(first.stop,dos::Stop::Budget));
    assert_eq!(first.loaded.cpu.eip,0x102);
    let result=dos::run(first.loaded.clone(),10).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)));
    assert_eq!(result.loaded.cpu.regs[0]&2,0);
    assert!(!result.loaded.fpu.available());
}


#[test]
fn present_80387_legacy_control_nops_preserve_exact_machine_state() {
    // Intel 80387: FENI (DB E0), FDISI (DB E1), FSETPM (DB E4)
    // are all FNOP. They must not secretly FNINIT, FNCLEX, or pop ST(0).
    let (image,mut ram)=Image::load(&[0x90]).unwrap();
    let mut cpu=Cpu::default();
    cpu.regs=[0xa55a_3cc3;8];
    cpu.eflags=0x0000_0ad7;
    let mut fpu=PresentFpu::default();
    fpu.state.push(Extended80::from_bits(0x8000_0000_0000_0000,0xbfff)).unwrap();
    fpu.state.control=0x027f;
    fpu.state.status|=0x0220;
    let state_before=fpu.state.clone();
    let cpu_before=cpu.clone();
    let ram_before=ram.clone();
    for modrm in [0xe0,0xe1,0xe4] {
        assert_eq!(fpu.execute(&instruction(&[0xdb,modrm]),&mut cpu,&mut ram,&image),
                   Outcome::Completed);
        assert_eq!(fpu.state,state_before);
        assert_eq!(cpu,cpu_before);
        assert_eq!(ram,ram_before);
    }
}

#[test]
fn present_80387_fnsetpm_with_empty_stack_runs_dos_program() {
    // Regression for a protected-mode runtime probe that executes DB E4
    // before loading any x87 registers. The 80387 state stays initialized.
    let code=[0xdb,0xe4,0xdb,0xe0,0xdb,0xe1,0xcd,0x20];
    let mut p=dos::load(&code,"x87-legacy-nops.com").unwrap();
    p.fpu=Fpu::present();
    let result=dos::run(p,12).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)), "{:?}",result.stop);
    let state=result.loaded.fpu.state().unwrap();
    assert_eq!(state.top(),0);
    assert_eq!(state.tag_word(),0xffff);
    assert_eq!(state.control,0x037f);
    assert_eq!(state.status,0);
}

#[test]
fn present_80387_executes_register_stack_com_program() {
    // FNINIT; FLD1; FLDZ; FXCH ST(1); FSTP ST(1); FNSTSW AX; INT 20h.
    let bytes=[0xdb,0xe3, 0xd9,0xe8, 0xd9,0xee, 0xd9,0xc9,
               0xdd,0xd9, 0xdf,0xe0, 0xcd,0x20];
    let mut p=dos::load(&bytes,"x87-register.com").unwrap();
    p.fpu=Fpu::present();
    p.cpu.regs[0]=0xabcd_ffff;
    let result=dos::run(p,20).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)), "{:?}",result.stop);
    assert_eq!(result.loaded.cpu.regs[0],0xabcd_3800); // TOP=7
    let state=result.loaded.fpu.state().unwrap();
    assert_eq!(state.control,0x037f);
    assert_eq!(state.top(),7);
    assert_eq!(state.st(0),Some(Extended80::from_bits(1u64<<63,0x3fff)));
    assert_eq!(state.st(1),None);
}

#[test]
fn present_80387_reports_equipment_and_persists_across_slices() {
    let bytes=[0xdb,0xe3, 0xd9,0xe8, 0xdf,0xe0, 0xcd,0x11, 0xcd,0x20];
    let mut p=dos::load(&bytes,"x87-slice.com").unwrap();
    p.fpu=Fpu::present();
    let first=dos::run(p,2).unwrap();
    assert!(matches!(first.stop,dos::Stop::Budget));
    assert_eq!(first.loaded.fpu.state().unwrap().top(),7);
    assert_eq!(first.loaded.fpu.state().unwrap().st(0),
               Some(Extended80::from_bits(1u64<<63,0x3fff)));
    let result=dos::run(first.loaded,10).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)), "{:?}",result.stop);
    assert_eq!(result.loaded.cpu.regs[0]&0xffff,0x27); // BIOS INT11h
    assert_eq!(result.loaded.fpu.state().unwrap().top(),7);
}

#[test]
fn present_80387_fchs_fabs_preserve_exact_sign_and_top_in_dos() {
    // FNINIT; FLD1; FCHS; FSTP m80; FLDZ; FCHS; FSTP m80;
    // FLD m80; FABS; FSTP m80; INT 20h.
    let code=[
        0xdb,0xe3, 0xd9,0xe8, 0xd9,0xe0, 0xdb,0x3e,0x00,0x02,
        0xd9,0xee, 0xd9,0xe0, 0xdb,0x3e,0x10,0x02,
        0xdb,0x2e,0x00,0x02, 0xd9,0xe1, 0xdb,0x3e,0x20,0x02,
        0xcd,0x20,
    ];
    let mut p=dos::load(&code,"x87-sign.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    let result=dos::run(p,40).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)), "{:?}",result.stop);
    // -1.0 in the exact 80-bit representation.
    assert_eq!(result.loaded.ram.load(base+0x200,MemWidth::Dword).unwrap(),0);
    assert_eq!(result.loaded.ram.load(base+0x204,MemWidth::Dword).unwrap(),0x8000_0000);
    assert_eq!(result.loaded.ram.load(base+0x208,MemWidth::Word).unwrap(),0xbfff);
    // FCHS turns +0 into -0, without dropping the sign bit.
    assert_eq!(result.loaded.ram.load(base+0x210,MemWidth::Dword).unwrap(),0);
    assert_eq!(result.loaded.ram.load(base+0x214,MemWidth::Dword).unwrap(),0);
    assert_eq!(result.loaded.ram.load(base+0x218,MemWidth::Word).unwrap(),0x8000);
    // FABS restores positive 1.0 from the stored negative value.
    assert_eq!(result.loaded.ram.load(base+0x220,MemWidth::Dword).unwrap(),0);
    assert_eq!(result.loaded.ram.load(base+0x224,MemWidth::Dword).unwrap(),0x8000_0000);
    assert_eq!(result.loaded.ram.load(base+0x228,MemWidth::Word).unwrap(),0x3fff);
    let state=result.loaded.fpu.state().unwrap();
    assert_eq!(state.top(),0);
    assert_eq!(state.tag_word(),0xffff);
}

#[test]
fn present_80387_sign_ops_clear_c1_but_do_not_change_cpu_flags() {
    let (image,mut ram)=Image::load(&[0x90]).unwrap();
    let mut cpu=Cpu::default();
    cpu.eflags=0x0000_0ad7;
    let original=cpu.clone();
    let mut device=PresentFpu::default();
    device.state.push(Extended80::from_bits(1u64<<63,0x3fff)).unwrap();
    let top=device.state.top();
    device.state.status|=0x0200;
    assert_eq!(device.execute(&instruction(&[0xd9,0xe0]),&mut cpu,&mut ram,&image),Outcome::Completed);
    assert_eq!(device.state.st(0),Some(Extended80::from_bits(1u64<<63,0xbfff)));
    assert_eq!(device.state.status&0x0200,0);
    assert_eq!(device.state.top(),top);
    device.state.status|=0x0200;
    assert_eq!(device.execute(&instruction(&[0xd9,0xe1]),&mut cpu,&mut ram,&image),Outcome::Completed);
    assert_eq!(device.state.st(0),Some(Extended80::from_bits(1u64<<63,0x3fff)));
    assert_eq!(device.state.status&0x0200,0);
    assert_eq!(device.state.top(),top);
    assert_eq!(cpu,original);
}

#[test]
fn present_80387_sign_ops_on_empty_stack_do_not_retire() {
    for opcode in [0xe0,0xe1] {
        let mut p=dos::load(&[0xdb,0xe3,0xd9,opcode,0xcd,0x20],"x87-empty-sign.com").unwrap();
        p.fpu=Fpu::present();
        let result=dos::run(p,10).unwrap();
        assert!(matches!(result.stop,dos::Stop::Fault(ref s) if s.contains("stack fault (Underflow)")));
        assert_eq!(result.completed,1);
        assert_eq!(result.loaded.cpu.eip,0x102);
        assert_eq!(result.loaded.fpu.state().unwrap().tag_word(),0xffff);
    }
}

#[test]
fn present_80387_ftst_empty_stack_does_not_retire() {
    let mut p=dos::load(&[0xdb,0xe3,0xd9,0xe4,0xcd,0x20],"x87-ftst-unsupported.com").unwrap();
    p.fpu=Fpu::present();
    let result=dos::run(p,20).unwrap();
    match result.stop {
        dos::Stop::Fault(message)=>{
            assert!(message.contains("stack fault (Underflow)"),"{message}");
            assert!(message.contains("d9 e4"),"{message}");
        },
        other=>panic!("{other:?}"),
    }
    assert_eq!(result.completed,1);
    assert_eq!(result.loaded.cpu.eip,0x102);
    assert_eq!(result.loaded.fpu.state().unwrap().tag_word(),0xffff);
}

#[test]
fn present_80387_stack_overflow_is_reported_without_mutation() {
    let mut code=vec![0xdb,0xe3];
    for _ in 0..9 { code.extend([0xd9,0xe8]); }
    code.extend([0xcd,0x20]);
    let mut p=dos::load(&code,"x87-overflow.com").unwrap();
    p.fpu=Fpu::present();
    let result=dos::run(p,30).unwrap();
    assert!(matches!(result.stop,dos::Stop::Fault(ref s) if s.contains("stack fault (Overflow)")));
    assert_eq!(result.completed,9); // FNINIT + eight successful pushes
    assert_eq!(result.loaded.cpu.eip,0x112);
    assert_eq!(result.loaded.fpu.state().unwrap().top(),0);
    assert_eq!(result.loaded.fpu.state().unwrap().tag_word(),0);
}

#[test]
fn present_80387_em_trap_precedes_execution() {
    let mut p=dos::load(&[0xdb,0xe3],"x87-em.com").unwrap();
    p.fpu=Fpu::present();
    p.image.msw|=4; // EM (emulation): #NM even with device installed
    let result=dos::run(p,2).unwrap();
    assert!(matches!(result.stop,dos::Stop::Fault(ref s) if s.contains("#NM")));
    assert_eq!(result.loaded.cpu.eip,0x100);
    assert_eq!(result.loaded.fpu.state().unwrap().tag_word(),0xffff);
}


#[test]
fn present_80387_dos_loads_and_stores_ieee_f32_f64() {
    // FNINIT; FLD m64 [0200h]; FSTP m64 [0208h];
    // FLD m32 [0210h]; FSTP m32 [0214h]; INT 20h.
    let bytes=[0xdb,0xe3, 0xdd,0x06,0x00,0x02, 0xdd,0x1e,0x08,0x02,
               0xd9,0x06,0x10,0x02, 0xd9,0x1e,0x14,0x02, 0xcd,0x20];
    let mut p=dos::load(&bytes,"x87-ieee.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    let value64=0xbff8_0000_0000_0000u64; // -1.5
    p.ram.store(base+0x200,MemWidth::Dword,value64 as u32).unwrap();
    p.ram.store(base+0x204,MemWidth::Dword,(value64>>32)as u32).unwrap();
    p.ram.store(base+0x210,MemWidth::Dword,0x3f80_0001).unwrap();
    let result=dos::run(p,20).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    let low=result.loaded.ram.load(base+0x208,MemWidth::Dword).unwrap()as u64;
    let high=result.loaded.ram.load(base+0x20c,MemWidth::Dword).unwrap()as u64;
    assert_eq!(low|(high<<32),value64);
    assert_eq!(result.loaded.ram.load(base+0x214,MemWidth::Dword).unwrap(),0x3f80_0001);
    assert_eq!(result.loaded.fpu.state().unwrap().top(),0);
    assert_eq!(result.loaded.fpu.state().unwrap().tag_word(),0xffff);
}

#[test]
fn present_80387_fstp_m32_rounds_ties_to_even_and_sets_precision_flag() {
    // FLD m64; FSTP m32; INT 20h. The double is 1+2^-24,
    // exactly between 1.0f32 and the next float; round to even 1.0.
    let bytes=[0xdd,0x06,0x00,0x02, 0xd9,0x1e,0x08,0x02, 0xcd,0x20];
    let mut p=dos::load(&bytes,"x87-round.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    p.ram.store(base+0x200,MemWidth::Dword,0x1000_0000).unwrap();
    p.ram.store(base+0x204,MemWidth::Dword,0x3ff0_0000).unwrap();
    let result=dos::run(p,15).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    assert_eq!(result.loaded.ram.load(base+0x208,MemWidth::Dword).unwrap(),0x3f80_0000);
    assert_eq!(result.loaded.fpu.state().unwrap().status&0x20,0x20);
}

#[test]
fn present_80387_masked_ieee_store_overflow_obeys_rounding_and_pop() {
    // A finite extended value well beyond either IEEE destination range.
    // 67 D9 5D FC is FSTP m32 [EBP-4] in a 16-bit code segment.
    for (opcode, inf, max, sign) in [
        (0xd9, 0x7f80_0000u64, 0x7f7f_ffffu64, 0x8000_0000u64),
        (0xdd, 0x7ff0_0000_0000_0000, 0x7fef_ffff_ffff_ffff, 0x8000_0000_0000_0000),
    ] {
        for negative in [false,true] {
            for rc in 0u16..4 {
                for pop in [false,true] {
                    let bytes=[0x67,opcode,if pop{0x5d}else{0x55},0xfc,0xcd,0x20];
                    let mut p=dos::load(&bytes,"x87-masked-store-overflow.com").unwrap();
                    p.fpu=Fpu::present();
                    p.cpu.regs[5]=0x304;
                    let at=p.image.segments[2].base+0x300;
                    let value=Extended80::from_bits(0x8eb3_9714_297f_0000,0x47c8|if negative{0x8000}else{0});
                    let state=p.fpu.state_mut().unwrap();
                    state.control=0x027f|(rc<<10);
                    state.push(value).unwrap();
                    state.status|=0x0200; // ensure C1 is overwritten
                    let r=dos::run(p,12).unwrap();
                    assert!(matches!(r.stop,dos::Stop::Exit(0)),"{:?}",r.stop);
                    let low=u64::from(r.loaded.ram.load(at,MemWidth::Dword).unwrap());
                    let bits=if opcode==0xdd {
                        low|(u64::from(r.loaded.ram.load(at+4,MemWidth::Dword).unwrap())<<32)
                    }else{low};
                    let infinity=rc==0||(rc==1&&negative)||(rc==2&&!negative);
                    assert_eq!(bits,(if infinity{inf}else{max})|if negative{sign}else{0});
                    let state=r.loaded.fpu.state().unwrap();
                    assert_eq!(state.status&0x82ff,if infinity{0x0228}else{0x0028});
                    assert_eq!(state.st(0),if pop{None}else{Some(value)});
                    assert_eq!(state.top(),if pop{0}else{7});
                }
            }
        }
    }
}

#[test]
fn present_80387_masked_store_overflow_checks_memory_before_retirement() {
    let p=dos::load(&[0x67,0xd9,0x5d,0xfc],"x87-overflow-protected.com").unwrap();
    let mut cpu=p.cpu.clone();
    cpu.regs[5]=0x304;
    let at=p.image.segments[2].base+0x300;
    let mut ram=p.ram.clone();
    ram.store(at,MemWidth::Dword,0xdead_beef).unwrap();
    ram.protect(at,4).unwrap();
    let mut fpu=PresentFpu::default();
    fpu.state.push(Extended80::from_bits(1u64<<63,0x47c8)).unwrap();
    let old=fpu.state.clone();
    assert_eq!(fpu.execute(&instruction(&[0x67,0xd9,0x5d,0xfc]),&mut cpu,&mut ram,&p.image),
               Outcome::MemoryFault);
    assert_eq!(fpu.state,old);
    assert_eq!(ram.load(at,MemWidth::Dword).unwrap(),0xdead_beef);
}

#[test]
fn present_80387_32bit_sib_addressing_uses_reg_scale_and_disp32() {
    // 67 DD 04 8D 00 02 00 00 = FLD m64 [ECX*4+0200h]
    // followed by FSTP m64 [0200h], so output overwrites the first slot.
    let bytes=[0x67,0xdd,0x04,0x8d,0,2,0,0, 0xdd,0x1e,0,2, 0xcd,0x20];
    let mut p=dos::load(&bytes,"x87-sib.com").unwrap();
    p.fpu=Fpu::present();p.cpu.regs[1]=2;
    let base=p.image.segments[3].base;
    p.ram.store(base+0x208,MemWidth::Dword,0x0000_0000).unwrap();
    p.ram.store(base+0x20c,MemWidth::Dword,0x4008_0000).unwrap(); // 3.0
    let result=dos::run(p,15).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    assert_eq!(result.loaded.ram.load(base+0x200,MemWidth::Dword).unwrap(),0);
    assert_eq!(result.loaded.ram.load(base+0x204,MemWidth::Dword).unwrap(),0x4008_0000);
}

#[test]
fn present_80387_faulted_fstp_keeps_memory_and_stack_intact() {
    let bytes=[0xd9,0xe8, 0xdd,0x1e,0x00,0x02, 0xcd,0x20];
    let mut p=dos::load(&bytes,"x87-protected.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    p.ram.store(base+0x200,MemWidth::Dword,0xdeadbeef).unwrap();
    p.ram.store(base+0x204,MemWidth::Dword,0xcafebabe).unwrap();
    p.ram.protect(base+0x205,1).unwrap();
    let result=dos::run(p,15).unwrap();
    assert!(matches!(result.stop,dos::Stop::Fault(ref s) if s.contains("80387 memory operand")));
    assert_eq!(result.completed,1);
    assert_eq!(result.loaded.cpu.eip,0x102);
    assert_eq!(result.loaded.ram.load(base+0x200,MemWidth::Dword).unwrap(),0xdeadbeef);
    assert_eq!(result.loaded.ram.load(base+0x204,MemWidth::Dword).unwrap(),0xcafebabe);
    assert_eq!(result.loaded.fpu.state().unwrap().st(0),
               Some(Extended80::from_bits(1u64<<63,0x3fff)));
}


#[test]
fn runtime_fpu_selection_is_opt_in_updates_bios_and_rejects_late_changes(){
    // FNINIT; FLD1; INT 11h; INT 20h. The opt-in is a protocol command,
    // not a test-only Loaded field assignment.
    let code=[0xdb,0xe3,0xd9,0xe8,0xcd,0x11,0xcd,0x20];
    let mut default=dos::session::Session::new(dos::load(&code,"fpu-session.com").unwrap());
    let (snapshot,_)=default.command(1,"snapshot").unwrap();
    assert!(snapshot.contains("\"fpu_present\":false"),"{snapshot}");
    let (reply,_)=default.command(2,"run 16").unwrap();
    assert!(reply.contains("\"status\":\"exit\""),"{reply}");
    assert_eq!(default.loaded().unwrap().cpu.regs[0]&2,0);

    let mut enabled=dos::session::Session::new(dos::load(&code,"fpu-session.com").unwrap());
    let before=enabled.loaded().unwrap().ram.load(0x410,MemWidth::Word).unwrap();
    let (bad,_)=enabled.command(1,"fpu 8087").unwrap();
    assert!(bad.contains("\"ok\":false"),"{bad}");
    assert!(!enabled.loaded().unwrap().fpu.available());
    let (good,_)=enabled.command(2,"fpu 80387").unwrap();
    assert!(good.contains("\"ok\":true")&&good.contains("\"fpu_present\":true"),"{good}");
    assert_eq!(enabled.loaded().unwrap().ram.load(0x410,MemWidth::Word).unwrap(),before|2);
    let (done,_)=enabled.command(3,"run 16").unwrap();
    assert!(done.contains("\"status\":\"exit\""),"{done}");
    assert_eq!(enabled.loaded().unwrap().cpu.regs[0]&2,2);
    assert_eq!(enabled.loaded().unwrap().fpu.state().unwrap().st(0),
               Some(Extended80::from_bits(1u64<<63,0x3fff)));
    let (late,_)=enabled.command(4,"fpu none").unwrap();
    assert!(late.contains("\"ok\":false"),"{late}");
    assert!(enabled.loaded().unwrap().fpu.available());
}

#[test]
fn runtime_fpu_selection_rejects_switch_after_a_waiting_run_without_retirement(){
    let mut session=dos::session::Session::new(dos::load(&[0xcd,0x16,0xcd,0x20],"wait.com").unwrap());
    let (reply,_)=session.command(1,"run 1").unwrap();
    assert!(reply.contains("\"status\":\"waiting_input\""),"{reply}");
    let (reply,_)=session.command(2,"fpu 80387").unwrap();
    assert!(reply.contains("\"ok\":false"),"{reply}");
    assert!(!session.loaded().unwrap().fpu.available());
}

#[test]
fn present_80387_dos_register_arithmetic_pop_and_ieee_store() {
    // FNINIT; FLD1; FLD1; FADDP => 2; FLD1; FLD1; FADDP => 2;
    // FMULP ST(1),ST(0) => 4; FSTP m64; INT 20h.
    let bytes=[0xdb,0xe3, 0xd9,0xe8, 0xd9,0xe8, 0xde,0xc1,
               0xd9,0xe8, 0xd9,0xe8, 0xde,0xc1, 0xde,0xc9,
               0xdd,0x1e,0x00,0x02, 0xcd,0x20];
    let mut p=dos::load(&bytes,"x87-arith.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    let result=dos::run(p,32).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    let low=u64::from(result.loaded.ram.load(base+0x200,MemWidth::Dword).unwrap());
    let high=u64::from(result.loaded.ram.load(base+0x204,MemWidth::Dword).unwrap());
    assert_eq!(low|(high<<32),0x4010_0000_0000_0000); // 4.0f64
    assert_eq!(result.loaded.fpu.state().unwrap().tag_word(),0xffff);
}

#[test]
fn present_80387_register_subtract_and_reverse_subtract() {
    // FLDZ; FLD1; FSUB ST0,ST1 = 1; FSTP m32
    // FLD1; FLDZ; FSUBR ST0,ST1 = 1; FSTP m32; INT 20h
    let bytes=[0xd9,0xee, 0xd9,0xe8, 0xd8,0xe1,
               0xd9,0x1e,0x00,0x02,
               0xd9,0xe8, 0xd9,0xee, 0xd8,0xe9,
               0xd9,0x1e,0x04,0x02, 0xcd,0x20];
    let mut p=dos::load(&bytes,"x87-sub.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    let result=dos::run(p,32).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    assert_eq!(result.loaded.ram.load(base+0x200,MemWidth::Dword).unwrap(),0x3f80_0000);
    assert_eq!(result.loaded.ram.load(base+0x204,MemWidth::Dword).unwrap(),0x3f80_0000);
}

#[test]
fn present_80387_precision_masking_is_atomic_and_sets_pe_when_masked() {
    // 1 + 2^-64 is halfway between two extended80 numbers: tie to even 1.
    // D8 C1 is FADD ST(0), ST(1), using an already populated FPU stack.
    let mut p=dos::load(&[0xd8,0xc1,0xcd,0x20],"x87-pe.com").unwrap();
    let one=Extended80::from_bits(1u64<<63,0x3fff);
    let half_ulp=Extended80::from_bits(1u64<<63,0x3fff-64);
    let mut backend=PresentFpu::default();
    backend.state.push(half_ulp).unwrap();
    backend.state.push(one).unwrap();
    backend.state.control &= !0x0020; // precision exception unmasked
    let snapshot=backend.state.clone();
    p.fpu=Fpu::Present(backend);
    let rejected=dos::run(p.clone(),8).unwrap();
    assert!(matches!(rejected.stop,dos::Stop::Fault(ref s) if s.contains("80387 unsupported")));
    assert_eq!(rejected.completed,0);
    assert_eq!(rejected.loaded.cpu.eip,0x100);
    assert_eq!(rejected.loaded.fpu.state().unwrap(),&snapshot);
    if let Fpu::Present(ref mut backend)=p.fpu {
        backend.state.control|=0x0020;
    }
    let result=dos::run(p,8).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    let state=result.loaded.fpu.state().unwrap();
    assert_eq!(state.st(0),Some(one));
    assert_eq!(state.st(1),Some(half_ulp));
    assert_eq!(state.status&0x20,0x20); // PE recorded, masked
    assert_eq!(state.status&0x200,0);  // C1: tied downward to even
}

#[test]
fn present_80387_memory_arithmetic_m32_m64_dos_com_roundtrip() {
    // FNINIT; FLD m64(1.5); FADD m64(2.25); FMUL m64(2.0);
    // FSUB m32(0.5); FSUBR m32(8.0); FSTP m64; INT 20h.
    // 8 - ((1.5+2.25)*2 - 0.5) = 1.0.
    let bytes=[0xdb,0xe3, 0xdd,0x06,0x00,0x02,
               0xdc,0x06,0x08,0x02, 0xdc,0x0e,0x10,0x02,
               0xd8,0x26,0x18,0x02, 0xd8,0x2e,0x1c,0x02,
               0xdd,0x1e,0x20,0x02, 0xcd,0x20];
    let mut p=dos::load(&bytes,"x87-memory-math.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    for (addr,value) in [(0x200,0x3ff8_0000_0000_0000u64),
                         (0x208,0x4002_0000_0000_0000),
                         (0x210,0x4000_0000_0000_0000)] {
        p.ram.store(base+addr,MemWidth::Dword,value as u32).unwrap();
        p.ram.store(base+addr+4,MemWidth::Dword,(value>>32) as u32).unwrap();
    }
    p.ram.store(base+0x218,MemWidth::Dword,0x3f00_0000).unwrap();
    p.ram.store(base+0x21c,MemWidth::Dword,0x4100_0000).unwrap();
    let result=dos::run(p,32).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    assert_eq!(result.loaded.ram.load(base+0x220,MemWidth::Dword).unwrap(),0);
    assert_eq!(result.loaded.ram.load(base+0x224,MemWidth::Dword).unwrap(),0x3ff0_0000);
    assert_eq!(result.loaded.fpu.state().unwrap().tag_word(),0xffff);
}

#[test]
fn present_80387_memory_arithmetic_fault_preserves_stack_and_ip() {
    // FLD1; FADD m64 [0200h]; INT 20h. Last bytes exceed DS limit.
    let mut p=dos::load(&[0xd9,0xe8, 0xdc,0x06,0x00,0x02,
                          0xcd,0x20],"x87-memory-math-fault.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    p.ram.store(base+0x200,MemWidth::Dword,0).unwrap();
    p.ram.store(base+0x204,MemWidth::Dword,0x3ff0_0000).unwrap();
    p.image.segments[3].limit=0x205; // DS:0200..0207 crosses segment limit
    let result=dos::run(p,16).unwrap();
    assert!(matches!(result.stop,dos::Stop::Fault(ref s)
                     if s.contains("GeneralProtection")), "{:?}",result.stop);
    assert_eq!(result.completed,1);
    assert_eq!(result.loaded.cpu.eip,0x102);
    let state=result.loaded.fpu.state().unwrap();
    assert_eq!(state.st(0),Some(Extended80::from_bits(1u64<<63,0x3fff)));
    assert_eq!(state.status & 0x003f,0);
}

#[test]
fn present_80387_fd_iv_computes_exact_ext80_rounded_third() {
    // FLD m64(3); FLD m64(1); FDIV ST0,ST1; FSTP m80; INT 20h.
    let code=[0xdd,0x06,0x00,0x02, 0xdd,0x06,0x08,0x02,
              0xd8,0xf1, 0xdb,0x3e,0x20,0x02, 0xcd,0x20];
    let mut p=dos::load(&code,"x87-div.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    for (at,hi) in [(0x200,0x4008_0000u32),(0x208,0x3ff0_0000u32)] {
        p.ram.store(base+at,MemWidth::Dword,0).unwrap();
        p.ram.store(base+at+4,MemWidth::Dword,hi).unwrap();
    }
    let result=dos::run(p,32).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    let bits=u64::from(result.loaded.ram.load(base+0x220,MemWidth::Dword).unwrap())
        |u64::from(result.loaded.ram.load(base+0x224,MemWidth::Dword).unwrap())<<32;
    assert_eq!(bits,0xaaaa_aaaa_aaaa_aaab);
    assert_eq!(result.loaded.ram.load(base+0x228,MemWidth::Word).unwrap(),0x3ffd);
    assert_eq!(result.loaded.fpu.state().unwrap().status&0x20,0x20);
    assert_eq!(result.loaded.fpu.state().unwrap().tag_word(),0x3fff); // ST(0)=3 lives in physical register 7
}

#[test]
fn present_80387_fcompp_and_fcom_memory_set_correct_condition_codes() {
    // FLD1; FLDZ; FCOMPP, then FNSTSW AX; INT20.
    let code=[0xd9,0xe8,0xd9,0xee,0xde,0xd9,0xdf,0xe0,0xcd,0x20];
    let mut p=dos::load(&code,"x87-compare.com").unwrap();
    p.fpu=Fpu::present();
    let result=dos::run(p,20).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    assert_eq!(result.loaded.cpu.regs[0]&0x4700,0x0100);
    assert_eq!(result.loaded.fpu.state().unwrap().top(),0);
    assert_eq!(result.loaded.fpu.state().unwrap().tag_word(),0xffff);

    // FLD1; FCOM m32(1): equal without pop; FCOMP m64(2): less and pop.
    let code=[0xd9,0xe8,0xd8,0x16,0x00,0x02,
              0xdc,0x1e,0x08,0x02,0xcd,0x20];
    let mut p=dos::load(&code,"x87-compare-memory.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    p.ram.store(base+0x200,MemWidth::Dword,0x3f80_0000).unwrap();
    p.ram.store(base+0x208,MemWidth::Dword,0).unwrap();
    p.ram.store(base+0x20c,MemWidth::Dword,0x4000_0000).unwrap();
    let first=dos::run(p,2).unwrap();
    assert!(matches!(first.stop,dos::Stop::Budget));
    assert_eq!(first.loaded.fpu.state().unwrap().status&0x4700,0x4000);
    assert_eq!(first.loaded.fpu.state().unwrap().top(),7);
    let result=dos::run(first.loaded,16).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    assert_eq!(result.loaded.fpu.state().unwrap().status&0x4700,0x0100);
    assert_eq!(result.loaded.fpu.state().unwrap().tag_word(),0xffff);
}

#[test]
fn present_80387_m80_exact_transfer_negative_and_protected_atomicity() {
    let code=[0xdb,0x2e,0x00,0x02,0xdb,0x3e,0x20,0x02,0xcd,0x20];
    let mut p=dos::load(&code,"x87-tbyte.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    let source=Extended80::from_bits(0xc000_0123_4567_89ab,0xbfff);
    p.ram.store(base+0x200,MemWidth::Dword,source.significand as u32).unwrap();
    p.ram.store(base+0x204,MemWidth::Dword,(source.significand>>32)as u32).unwrap();
    p.ram.store(base+0x208,MemWidth::Word,u32::from(source.sign_exponent)).unwrap();
    let before=p.clone();
    // A protected final byte must prevent any output bytes or stack pops.
    p.ram.protect(base+0x229,1).unwrap();
    let stopped=dos::run(p,16).unwrap();
    assert!(matches!(stopped.stop,dos::Stop::Fault(ref s) if s.contains("memory operand")));
    assert_eq!(stopped.completed,1);
    assert_eq!(stopped.loaded.cpu.eip,0x104);
    assert_eq!(stopped.loaded.fpu.state().unwrap().st(0),Some(source));
    for at in 0x220..=0x229 {
        assert_eq!(stopped.loaded.ram.load(base+at,MemWidth::Byte).unwrap(),
                   before.ram.load(base+at,MemWidth::Byte).unwrap());
    }

    let result=dos::run(before,16).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    let got=u64::from(result.loaded.ram.load(base+0x220,MemWidth::Dword).unwrap())
        |(u64::from(result.loaded.ram.load(base+0x224,MemWidth::Dword).unwrap())<<32);
    assert_eq!(got,source.significand);
    assert_eq!(result.loaded.ram.load(base+0x228,MemWidth::Word).unwrap(),
               u32::from(source.sign_exponent));
    assert_eq!(result.loaded.fpu.state().unwrap().tag_word(),0xffff);
}

#[test]
fn present_80387_invalid_tbyte_and_divide_by_zero_do_not_retire() {
    let mut p=dos::load(&[0xdb,0x2e,0x00,0x02,0xcd,0x20],
                        "x87-unnormal.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    p.ram.store(base+0x200,MemWidth::Dword,1).unwrap();
    p.ram.store(base+0x204,MemWidth::Dword,0).unwrap();
    p.ram.store(base+0x208,MemWidth::Word,0x3fff).unwrap(); // missing integer bit
    let stopped=dos::run(p,8).unwrap();
    assert!(matches!(stopped.stop,dos::Stop::Fault(ref s) if s.contains("unsupported")));
    assert_eq!(stopped.completed,0);
    assert_eq!(stopped.loaded.cpu.eip,0x100);
    assert_eq!(stopped.loaded.fpu.state().unwrap().tag_word(),0xffff);

    // FLDCW [0x200] (ZM=0); FLDZ; FLD1; FDIV ST0,ST1 = 1/0 (unmasked ZE)
    // must not retire or mutate stack/status.
    let mut p=dos::load(&[0xd9,0x2e,0x00,0x02,0xd9,0xee,0xd9,0xe8,0xd8,0xf1,0xcd,0x20],
                        "x87-divzero.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    p.ram.store(base+0x200,MemWidth::Word,0x037b).unwrap();
    let stopped=dos::run(p,8).unwrap();
    assert!(matches!(stopped.stop,dos::Stop::Fault(ref s) if s.contains("unsupported")));
    assert_eq!(stopped.completed,3);
    assert_eq!(stopped.loaded.cpu.eip,0x108);
    let state=stopped.loaded.fpu.state().unwrap();
    assert_eq!(state.st(0),Some(Extended80::from_bits(1u64<<63,0x3fff)));
    assert_eq!(state.st(1),Some(Extended80::default()));
    assert_eq!(state.status&0x0004,0);
}

#[test]
fn present_80387_affine_infinity_probe_fchs_fcompp_fnstsw_m16() {
    // FNINIT; FLD1; FLDZ; FDIVP ST(1),ST(0); FLD ST(0); FCHS; FCOMPP;
    // MOV BX, 0x200; FNSTSW [BX]; INT 20h
    let code=[
        0xdb,0xe3, 0xd9,0xe8, 0xd9,0xee, 0xde,0xf9,
        0xd9,0xc0, 0xd9,0xe0, 0xde,0xd9,
        0xbb,0x00,0x02, 0xdd,0x3f, 0xcd,0x20,
    ];
    let mut p=dos::load(&code,"x87-probe.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    let stopped=dos::run(p,20).unwrap();
    assert!(matches!(stopped.stop,dos::Stop::Exit(0)),"{:?}",stopped.stop);
    let sw=stopped.loaded.ram.load(base+0x200,MemWidth::Word).unwrap() as u16;
    // Affine infinity: -Inf < +Inf => C3=0, C2=0, C0=1 (0x0100); ZE=1 (bit 2); TOP=0.
    assert_eq!(sw&0x4700,0x0100);
    assert_ne!(sw&0x0004,0);
    let state=stopped.loaded.fpu.state().unwrap();
    assert_eq!(state.tag_word(),0xffff);
}

#[test]
fn present_80387_fild_m16_and_m32_load_signed_integers() {
    // FNINIT; FILD word [0x200]; FILD dword [0x204]; FILD word [0x208];
    // FSTP tbyte [0x210]; FSTP tbyte [0x220]; FSTP tbyte [0x230]; INT 20h
    let code=[
        0xdb,0xe3,
        0xdf,0x06,0x00,0x02,
        0xdb,0x06,0x04,0x02,
        0xdf,0x06,0x08,0x02,
        0xdb,0x3e,0x10,0x02,
        0xdb,0x3e,0x20,0x02,
        0xdb,0x3e,0x30,0x02,
        0xcd,0x20,
    ];
    let mut p=dos::load(&code,"x87-fild.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    p.ram.store(base+0x200,MemWidth::Word,0x8000).unwrap(); // -32768
    p.ram.store(base+0x204,MemWidth::Dword,0x8000_0000).unwrap(); // i32::MIN
    p.ram.store(base+0x208,MemWidth::Word,0x0000).unwrap(); // 0
    let stopped=dos::run(p,20).unwrap();
    assert!(matches!(stopped.stop,dos::Stop::Exit(0)),"{:?}",stopped.stop);
    let ram=&stopped.loaded.ram;
    // 0 -> +0.0
    assert_eq!(ram.load(base+0x218,MemWidth::Word).unwrap(),0);
    // i32::MIN = -2^31 -> sign=1, exp=16383+31=16414 (0x401e), sig=1<<63
    assert_eq!(ram.load(base+0x224,MemWidth::Dword).unwrap(),0x8000_0000);
    assert_eq!(ram.load(base+0x228,MemWidth::Word).unwrap(),0xc01e);
    // -32768 = -2^15 -> sign=1, exp=16383+15=16398 (0x400e), sig=1<<63
    assert_eq!(ram.load(base+0x234,MemWidth::Dword).unwrap(),0x8000_0000);
    assert_eq!(ram.load(base+0x238,MemWidth::Word).unwrap(),0xc00e);
}

#[test]
fn present_80387_dividing_reverse_memory_operands() {
    // FLD m64(3); FDIVR m64(1) => 1/3; FSTP m80
    let code=[0xdd,0x06,0x00,0x02,0xdc,0x3e,0x08,0x02,
              0xdb,0x3e,0x20,0x02,0xcd,0x20];
    let mut p=dos::load(&code,"x87-fdivr.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    for (at,hi) in [(0x200,0x4008_0000u32),(0x208,0x3ff0_0000u32)] {
        p.ram.store(base+at,MemWidth::Dword,0).unwrap();
        p.ram.store(base+at+4,MemWidth::Dword,hi).unwrap();
    }
    let result=dos::run(p,20).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    assert_eq!(result.loaded.ram.load(base+0x220,MemWidth::Dword).unwrap(),0xaaaa_aaab);
    assert_eq!(result.loaded.ram.load(base+0x224,MemWidth::Dword).unwrap(),0xaaaa_aaaa);
    assert_eq!(result.loaded.ram.load(base+0x228,MemWidth::Word).unwrap(),0x3ffd);
}

#[test]
fn present_80387_turbo_fnstcw_bx_and_fldcw_roundtrip() {
    // FNINIT; MOV BX,0200h; FNSTCW [BX] (D9 3F, Turbo Pascal);
    // FLDCW [BX+2]; FNSTCW [BX+4]; INT 20h.
    let code=[0xdb,0xe3, 0xbb,0x00,0x02, 0xd9,0x3f,
              0xd9,0x6f,0x02, 0xd9,0x7f,0x04, 0xcd,0x20];
    let mut p=dos::load(&code,"x87-control.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    p.ram.store(base+0x200,MemWidth::Word,0xdead).unwrap();
    p.ram.store(base+0x202,MemWidth::Word,0x027f).unwrap();
    p.ram.store(base+0x204,MemWidth::Word,0xdead).unwrap();

    let result=dos::run(p,32).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    assert_eq!(result.loaded.ram.load(base+0x200,MemWidth::Word).unwrap(),0x037f);
    assert_eq!(result.loaded.ram.load(base+0x202,MemWidth::Word).unwrap(),0x027f);
    assert_eq!(result.loaded.ram.load(base+0x204,MemWidth::Word).unwrap(),0x027f);
    let state=result.loaded.fpu.state().unwrap();
    assert_eq!(state.control,0x027f);
    assert_eq!(state.status,0);
    assert_eq!(state.tag_word(),0xffff);
}

#[test]
fn present_80387_fnstcw_protected_destination_is_atomic() {
    // FNSTCW [BX] with protection covering the *second* destination byte.
    let mut p=dos::load(&[0xd9,0x3f,0xcd,0x20],"x87-control-protected.com").unwrap();
    p.fpu=Fpu::present();
    p.cpu.regs[3]=0x200;
    let base=p.image.segments[3].base;
    p.ram.store(base+0x200,MemWidth::Word,0xa55a).unwrap();
    let prior=p.fpu.state().unwrap().clone();
    p.ram.protect(base+0x201,1).unwrap();

    let result=dos::run(p,8).unwrap();
    assert!(matches!(result.stop,dos::Stop::Fault(ref s)
        if s.contains("80387 memory operand")),"{:?}",result.stop);
    assert_eq!(result.completed,0);
    assert_eq!(result.loaded.cpu.eip,0x100);
    assert_eq!(result.loaded.ram.load(base+0x200,MemWidth::Word).unwrap(),0xa55a);
    assert_eq!(result.loaded.fpu.state().unwrap(),&prior);
}

#[test]
fn present_80387_fldcw_cross_segment_limit_preserves_control() {
    let mut p=dos::load(&[0xd9,0x2f,0xcd,0x20],"x87-control-limit.com").unwrap();
    p.fpu=Fpu::present();
    p.cpu.regs[3]=0x200;
    let base=p.image.segments[3].base;
    p.ram.store(base+0x200,MemWidth::Word,0x0b7f).unwrap();
    p.image.segments[3].limit=0x200; // BX=0200, but word extends to 0201.
    let prior=p.fpu.state().unwrap().clone();

    let result=dos::run(p,8).unwrap();
    assert!(matches!(result.stop,dos::Stop::Fault(ref s)
        if s.contains("GeneralProtection")),"{:?}",result.stop);
    assert_eq!(result.completed,0);
    assert_eq!(result.loaded.cpu.eip,0x100);
    assert_eq!(result.loaded.fpu.state().unwrap(),&prior);
}

#[test]
fn present_80387_fnstcw_uses_ss_default_for_bp_and_supports_override() {
    // FNSTCW [BP-2], then FLDCW ES:[BX], intentionally different source.
    let code=[0xd9,0x7e,0xfe, 0x26,0xd9,0x2f, 0xcd,0x20];
    let mut p=dos::load(&code,"x87-control-segments.com").unwrap();
    p.fpu=Fpu::present();
    p.cpu.regs[5]=0x302; // [BP-2] points to SS:0300
    p.cpu.regs[3]=0x200;
    let ss=p.image.segments[2].base;
    let es=p.image.segments[0].base;
    p.ram.store(ss+0x300,MemWidth::Word,0).unwrap();
    p.ram.store(es+0x200,MemWidth::Word,0x0b7f).unwrap();
    let result=dos::run(p,16).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    assert_eq!(result.loaded.ram.load(ss+0x300,MemWidth::Word).unwrap(),0x037f);
    assert_eq!(result.loaded.fpu.state().unwrap().control,0x0b7f);
}

#[test]
fn present_80387_fldcw_does_not_silently_enable_unsupported_arithmetic_mode() {
    // Loading reserved PC=01 is legal. Subsequent FADD still explicitly refuses
    // unsupported precision-control modes rather than computing wrong data.
    let code=[0xd9,0x2f, 0xd9,0xe8, 0xd9,0xe8, 0xd8,0xc1, 0xcd,0x20];
    let mut p=dos::load(&code,"x87-control-precision.com").unwrap();
    p.fpu=Fpu::present();
    p.cpu.regs[3]=0x200;
    let base=p.image.segments[3].base;
    p.ram.store(base+0x200,MemWidth::Word,0x017f).unwrap();
    let stopped=dos::run(p,16).unwrap();
    assert!(matches!(stopped.stop,dos::Stop::Fault(ref s)
        if s.contains("80387 unsupported")),"{:?}",stopped.stop);
    assert_eq!(stopped.completed,3);
    assert_eq!(stopped.loaded.cpu.eip,0x106);
    let state=stopped.loaded.fpu.state().unwrap();
    assert_eq!(state.control,0x017f);
    assert_eq!(state.st(0),Some(Extended80::from_bits(1u64<<63,0x3fff)));
    assert_eq!(state.st(1),Some(Extended80::from_bits(1u64<<63,0x3fff)));
}

#[test]
fn at_coprocessor_port_f0h_clears_nothing_with_or_without_80387() {
    // FLD1, then XOR AL,AL; OUT F0h,AL (the busy-latch clear a runtime does
    // before probing for a coprocessor and in its IRQ13 handler); INT 20h.
    let mut p=dos::load(&[0xd9,0xe8,0x32,0xc0,0xe6,0xf0,0xcd,0x20],"x87-port-f0.com").unwrap();
    p.fpu=Fpu::present();
    let result=dos::run(p,16).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    let state=result.loaded.fpu.state().unwrap();
    assert_eq!(state.tag_word()&0xc000,0,"OUT F0h must not empty the stack");
    for present in [false, true] {
        let mut p=dos::load(&[0x32,0xc0,0xe6,0xf0,0xcd,0x20],"x87-port-f0-only.com").unwrap();
        if present { p.fpu=Fpu::present(); }
        let result=dos::run(p,16).unwrap();
        assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
        assert_eq!(result.completed,3);
    }
}

#[test]
fn at_coprocessor_port_f1h_resets_80387_to_fninit_state() {
    // FLDCW [BX] (precision 53 bits), FLD1, OUT F1h,AL, INT 20h.
    let mut p=dos::load(&[0xd9,0x2f,0xd9,0xe8,0xe6,0xf1,0xcd,0x20],"x87-port-f1.com").unwrap();
    p.fpu=Fpu::present();
    p.cpu.regs[3]=0x200;
    let base=p.image.segments[3].base;
    p.ram.store(base+0x200,MemWidth::Word,0x027f).unwrap();
    let result=dos::run(p,16).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    let state=result.loaded.fpu.state().unwrap();
    assert_eq!(state.control,0x037f);
    assert_eq!(state.status,0);
    assert_eq!(state.tag_word(),0xffff);
    // With no coprocessor the reset reaches nothing and the run goes on.
    let p=dos::load(&[0xe6,0xf1,0xcd,0x20],"x87-port-f1-absent.com").unwrap();
    let result=dos::run(p,16).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
}

#[test]
fn at_coprocessor_port_reads_still_stop() {
    for port in [0xf0u8, 0xf1] {
        let p=dos::load(&[0xe4,port,0xcd,0x20],"x87-port-read.com").unwrap();
        let result=dos::run(p,16).unwrap();
        assert!(matches!(result.stop,dos::Stop::Service(ref s) if s.contains("coprocessor control")),"{:?}",result.stop);
        assert_eq!(result.completed,0);
    }
}

#[test]
fn present_80387_fidiv_m32_reads_cs_override_and_leaves_ds_alone() {
    // The generic opcode encoding 2E DA /6 disp16 selects CS, not DS.
    let code=[0x2e,0xda,0x36,0xb0,0x33,0xcd,0x20];
    let mut p=dos::load(&code,"x87-fi-segment.com").unwrap();
    p.fpu=Fpu::present();
    if let Fpu::Present(ref mut backend)=p.fpu {
        backend.state.push(convert::from_i32(12)).unwrap();
    }
    let cs=p.image.segments[1].base;
    p.image.segments[3].base=cs+0x1000;
    p.ram.store(cs+0x33b0,MemWidth::Dword,3).unwrap();
    p.ram.store(cs+0x1000+0x33b0,MemWidth::Dword,9).unwrap();
    let before=p.ram.clone();
    let r=dos::run(p,12).unwrap();
    assert!(matches!(r.stop,dos::Stop::Exit(0)),"{:?}",r.stop);
    assert_eq!(r.loaded.fpu.state().unwrap().st(0),Some(convert::from_i32(4)));
    assert_eq!(r.loaded.ram,before,"FIDIV must read the CS integer, not alter memory");
}

#[test]
fn present_80387_fi_arithmetic_all_m16_m32_operations_are_signed() {
    // FIADD, FIMUL, FISUB, FISUBR, FIDIV, FIDIVR.
    // The reverse division 3/12 is exactly 0.25 in extended precision.
    for (opcode,bytes) in [(0xdau8,4u32),(0xde,2)] {
        for (reg,answer) in [(0u8,15i32),(1,36),(4,9),(5,-9),(6,4),(7,0)] {
            let code=[opcode,(reg<<3)|6,0,2,0xcd,0x20];
            let mut p=dos::load(&code,"x87-fi-family.com").unwrap();
            p.fpu=Fpu::present();
            if let Fpu::Present(ref mut backend)=p.fpu {
                backend.state.push(convert::from_i32(12)).unwrap();
            }
            let base=p.image.segments[3].base;
            p.ram.store(base+0x200,
                if bytes==2{MemWidth::Word}else{MemWidth::Dword},3).unwrap();
            let before=p.ram.clone();
            let r=dos::run(p,12).unwrap();
            assert!(matches!(r.stop,dos::Stop::Exit(0)),
                    "opcode={opcode:02x} /{reg}: {:?}",r.stop);
            let expected=if reg==7 {
                Extended80::from_bits(1u64<<63,0x3ffd)
            }else{
                convert::from_i32(answer)
            };
            assert_eq!(r.loaded.fpu.state().unwrap().st(0),Some(expected),
                       "opcode={opcode:02x} /{reg}");
            assert_eq!(r.loaded.ram,before);
        }
        // Two's-complement m16/m32 is signed; -3 must not become 65533/2^32-3.
        let code=[opcode,0x26,0,2,0xcd,0x20]; // FISUB [0200h]
        let mut p=dos::load(&code,"x87-fi-negative.com").unwrap();
        p.fpu=Fpu::present();
        if let Fpu::Present(ref mut backend)=p.fpu {
            backend.state.push(convert::from_i32(12)).unwrap();
        }
        let base=p.image.segments[3].base;
        p.ram.store(base+0x200,
            if bytes==2{MemWidth::Word}else{MemWidth::Dword},
            if bytes==2{0xfffdu32}else{0xfffffffdu32}).unwrap();
        let r=dos::run(p,12).unwrap();
        assert!(matches!(r.stop,dos::Stop::Exit(0)),"{:?}",r.stop);
        assert_eq!(r.loaded.fpu.state().unwrap().st(0),Some(convert::from_i32(15)));
    }
}

#[test]
fn present_80387_ficom_ficomp_integer_memory_status_and_pop() {
    for (opcode,width) in [(0xdau8,MemWidth::Dword),(0xde,MemWidth::Word)] {
        for (source,codes) in [(12i32,0x4000u16),(15,0x0100),(-5,0)] {
            for (reg,pop) in [(2u8,false),(3,true)] {
                let code=[opcode,(reg<<3)|6,0,2,0xcd,0x20];
                let mut p=dos::load(&code,"x87-fi-compare.com").unwrap();
                p.fpu=Fpu::present();
                if let Fpu::Present(ref mut backend)=p.fpu {
                    backend.state.push(convert::from_i32(12)).unwrap();
                }
                let base=p.image.segments[3].base;
                p.ram.store(base+0x200,width,source as u32).unwrap();
                let before=p.ram.clone();
                let r=dos::run(p,12).unwrap();
                assert!(matches!(r.stop,dos::Stop::Exit(0)),"{:?}",r.stop);
                let state=r.loaded.fpu.state().unwrap();
                assert_eq!(state.status&0x4700,codes);
                assert_eq!(state.st(0),
                    if pop{None}else{Some(convert::from_i32(12))});
                assert_eq!(r.loaded.ram,before);
            }
        }
    }
}

#[test]
fn present_80387_fi_memory_fault_and_unmasked_zero_divide_are_atomic() {
    for opcode in [0xdau8,0xde] {
        for reg in [3u8,6u8] {
            let code=[opcode,(reg<<3)|6,0,2,0xcd,0x20];
            let mut p=dos::load(&code,"x87-fi-fault.com").unwrap();
            p.fpu=Fpu::present();
            if let Fpu::Present(ref mut backend)=p.fpu {
                backend.state.push(convert::from_i32(12)).unwrap();
            }
            p.image.segments[3].limit=0x200;
            let snapshot=p.fpu.state().unwrap().clone();
            let cpu=p.cpu.clone();let ram=p.ram.clone();
            let r=dos::run(p,12).unwrap();
            assert!(matches!(r.stop,dos::Stop::Fault(ref msg)
                if msg.contains("GeneralProtection")),"{:?}",r.stop);
            assert_eq!(r.completed,0);
            assert_eq!(r.loaded.cpu,cpu);
            assert_eq!(r.loaded.ram,ram);
            assert_eq!(r.loaded.fpu.state().unwrap(),&snapshot);
        }
    }
    for (opcode,width) in [(0xdau8,MemWidth::Dword),(0xde,MemWidth::Word)] {
        let code=[opcode,0x36,0,2,0xcd,0x20];
        let mut p=dos::load(&code,"x87-fi-zero.com").unwrap();
        p.fpu=Fpu::present();
        if let Fpu::Present(ref mut backend)=p.fpu {
            backend.state.push(convert::from_i32(12)).unwrap();
            backend.state.control &= !0x0004; // ZE unmasked
        }
        let base=p.image.segments[3].base;
        p.ram.store(base+0x200,width,0).unwrap();
        let snapshot=p.fpu.state().unwrap().clone();
        let cpu=p.cpu.clone();let ram=p.ram.clone();
        let r=dos::run(p,12).unwrap();
        assert!(matches!(r.stop,dos::Stop::Fault(ref msg)
            if msg.contains("80387 unsupported")),"{:?}",r.stop);
        assert_eq!(r.completed,0);
        assert_eq!(r.loaded.cpu,cpu);
        assert_eq!(r.loaded.ram,ram);
        assert_eq!(r.loaded.fpu.state().unwrap(),&snapshot);
    }
}

#[test]
fn fistp_m16_stores_exact_words_with_independent_address_and_operand_sizes(){
    for code in [&[0xdf,0x9e,0x22,0][..],&[0x66,0xdf,0x9e,0x22,0][..],
                 &[0x3e,0xdf,0x9e,0x22,0][..],&[0x67,0xdf,0x5c,0x24,0x22][..]]{
        for value in [-32768i64,-17,0,1,32767]{
            let mut p=dos::load(code,"word-store.com").unwrap();
            p.selectors[2]=0x3000;p.image.selectors=p.selectors;
            p.image.segments[2]=crate::address::SegmentCache::real_mode(0x3000);
            p.cpu.regs[5]=0x500;p.cpu.regs[4]=0x500;
            let segment=if code[0]==0x3e{3}else{2};
            let at=p.image.segments[segment].base+0x522;
            p.ram.write_bytes(at-1,&[0x91,0xcc,0xcc,0x92]).unwrap();
            let mut fpu=PresentFpu::default();
            fpu.state.push(convert::from_i64(value)).unwrap();
            let cpu=p.cpu.clone();
            assert_eq!(fpu.execute(&instruction(code),&mut p.cpu,&mut p.ram,&p.image),Outcome::Completed);
            assert_eq!(p.cpu,cpu);
            assert_eq!(p.ram.load(at,MemWidth::Word).unwrap(),value as i16 as u16 as u32);
            assert_eq!(p.ram.load(at-1,MemWidth::Byte).unwrap(),0x91);
            assert_eq!(p.ram.load(at+2,MemWidth::Byte).unwrap(),0x92);
            assert_eq!(fpu.state.st(0),None);
        }
    }
}

#[test]
fn fistp_m16_obeys_all_rounding_modes_and_updates_precision_and_c1(){
    for (value,expected,up) in [(1.5f64,[2,1,2,1],[true,false,true,false]),
                              (-1.5,[-2,-2,-1,-1],[true,true,false,false]),
                              (2.5,[2,2,3,2],[false,false,true,false])]{
        for mode in 0..4{
            let mut p=dos::load(&[0xdf,0x1e,0,2],"word-round.com").unwrap();
            let mut fpu=PresentFpu::default();
            fpu.state.control=(fpu.state.control&!0x0c00)|((mode as u16)<<10);
            fpu.state.push(convert::from_f64_bits(value.to_bits()).unwrap()).unwrap();
            fpu.state.status|=0x0200;
            assert_eq!(fpu.execute(&instruction(&[0xdf,0x1e,0,2]),&mut p.cpu,&mut p.ram,&p.image),Outcome::Completed);
            assert_eq!(p.ram.load(p.image.segments[3].base+0x200,MemWidth::Word).unwrap(),expected[mode] as i16 as u16 as u32);
            assert_ne!(fpu.state.status&0x0020,0);
            assert_eq!(fpu.state.status&0x0200!=0,up[mode]);
            assert_eq!(fpu.state.st(0),None);
        }
    }
}

#[test]
fn fistp_m16_faults_and_unsupported_conversions_commit_nothing(){
    for case in 0..7{
        let mut p=dos::load(&[0xdf,0x1e,0,2],"word-fault.com").unwrap();
        let mut fpu=PresentFpu::default();
        let value=match case{0=>-32769.0,1=>32768.0,2=>32767.75,_=>1.5};
        if case!=6{fpu.state.push(convert::from_f64_bits((value as f64).to_bits()).unwrap()).unwrap();}
        let at=p.image.segments[3].base+0x200;
        p.ram.write_bytes(at,&[0xa5,0x5a,0x77,0x88]).unwrap();
        if case==3{p.ram.protect(at+1,1).unwrap();}
        if case==4{p.image.segments[3].limit=0x200;}
        if case==5{fpu.state.control&=!0x0020;}
        let old=(p.cpu.clone(),p.ram.clone(),fpu.state.clone());
        let outcome=fpu.execute(&instruction(&[0xdf,0x1e,0,2]),&mut p.cpu,&mut p.ram,&p.image);
        if matches!(case,0..=2){
            // Masked #IA (IM=1) stores 16-bit integer indefinite 8000h, sets IE, clears C1 and pops.
            assert_eq!(outcome,Outcome::Completed,"case {case}");
            assert_eq!(p.ram.load(at,MemWidth::Word).unwrap(),0x8000,"case {case}");
            assert_eq!(fpu.state.st(0),None,"case {case}");
            assert_ne!(fpu.state.status&0x0001,0,"case {case}");
            assert_eq!(fpu.state.status&0x0200,0,"case {case}");
        }else{
            let expected=match case{
                3=>Outcome::MemoryFault,
                4=>Outcome::Fault(crate::flow::ExecError::GeneralProtection{eip:0x100,error_code:0}),
                6=>Outcome::StackFault(StackError::Underflow),
                _=>Outcome::Unsupported,
            };
            assert_eq!(outcome,expected,"case {case}");
            assert_eq!(p.cpu,old.0);assert_eq!(p.ram,old.1);assert_eq!(fpu.state,old.2);
        }
    }
}

#[test]
fn pc_player_fistp_m32_stores_signed_integer_then_pops(){
    // PC Player: DB 5C 24 08 is FISTP dword ptr [ESP+8].
    // Use a 32-bit addressing override with a deterministic DOS stack.
    for value in [-2147483648i64,-3,0,1,2147483647]{
        let code=[0x67,0xdb,0x5c,0x24,0x08,0xcd,0x20];
        let mut p=dos::load(&code,"pcplayer-fistp.com").unwrap();
        p.fpu=Fpu::present();
        p.cpu.regs[4]=0x400;
        if let Fpu::Present(ref mut f)=p.fpu{f.state.push(convert::from_i64(value)).unwrap();}
        let at=p.image.segments[2].base+0x408;
        p.ram.store(at,MemWidth::Dword,0xdead_beef).unwrap();
        let r=dos::run(p,12).unwrap();
        assert!(matches!(r.stop,dos::Stop::Exit(0)),"value={value}: {:?}",r.stop);
        assert_eq!(r.loaded.ram.load(at,MemWidth::Dword).unwrap(),value as i32 as u32);
        assert_eq!(r.loaded.fpu.state().unwrap().st(0),None);
    }
}
#[test]
fn fistp_m32_overflow_and_readonly_destination_leave_state_untouched(){
    for protected in [false,true]{
        let p=dos::load(&[0xdb,0x1e,0,2],"fistp-atomic.com").unwrap();
        let mut cpu=p.cpu.clone();let mut ram=p.ram.clone();
        let mut fpu=PresentFpu::default();
        fpu.state.push(convert::from_i64(if protected{7}else{2147483648})).unwrap();
        let at=p.image.segments[3].base+0x200;
        ram.store(at,MemWidth::Dword,0xdeadbeef).unwrap();
        if protected{ram.protect(at,4).unwrap();}
        let before=fpu.state.clone();let old_cpu=cpu.clone();let old_ram=ram.clone();
        let result=fpu.execute(&instruction(&[0xdb,0x1e,0,2]),&mut cpu,&mut ram,&p.image);
        if protected{
            assert_eq!(result,Outcome::MemoryFault);
            assert_eq!(cpu,old_cpu);assert_eq!(ram,old_ram);
            assert_eq!(fpu.state,before);
        }else{
            // Masked #IA stores 32-bit integer indefinite 80000000h, sets IE, clears C1 and pops.
            assert_eq!(result,Outcome::Completed);
            assert_eq!(ram.load(at,MemWidth::Dword).unwrap(),0x8000_0000);
            assert_eq!(fpu.state.st(0),None);
            assert_ne!(fpu.state.status&0x0001,0);
            assert_eq!(fpu.state.status&0x0200,0);
        }
    }
}

#[test]
fn system_information_f2xm1_has_exact_endpoints_and_preserves_stack(){
    // System Information 8.0: D9 F0. F2XM1 replaces only ST(0).
    let mut p=dos::load(&[0xdb,0xe3,0xd9,0xe8,0xd9,0xf0,0xcd,0x20],"sysinfo-f2xm1.com").unwrap();
    p.fpu=Fpu::present();
    let result=dos::run(p,12).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    let state=result.loaded.fpu.state().unwrap();
    assert_eq!(state.st(0),Some(Extended80::from_bits(1u64<<63,0x3fff)));
    assert_eq!(state.st(1),None);
    let p=dos::load(&[0xd9,0xf0],"sysinfo-f2xm1-negative.com").unwrap();
    let mut cpu=p.cpu.clone();let mut ram=p.ram.clone();
    let mut fpu=PresentFpu::default();
    let minus_one=Extended80::from_bits(1u64<<63,0xbfff);
    let guard=convert::from_i32(73);
    fpu.state.push(guard).unwrap();fpu.state.push(minus_one).unwrap();
    let top=fpu.state.top();
    assert_eq!(fpu.execute(&instruction(&[0xd9,0xf0]),&mut cpu,&mut ram,&p.image),Outcome::Completed);
    assert_eq!(fpu.state.st(0),Some(Extended80::from_bits(1u64<<63,0xbffe)));
    assert_eq!(fpu.state.st(1),Some(guard));
    assert_eq!(fpu.state.top(),top);
    assert_eq!(cpu,p.cpu);assert_eq!(ram,p.ram);
}

#[test]
fn f2xm1_finite_half_inputs_agree_with_reference_and_zero_keeps_its_sign(){
    for value in [-0.75f64,-0.5,-0.125,0.125,0.5,0.75]{
        let input=convert::from_f64_bits(value.to_bits()).unwrap();
        let computed=math::f2xm1(input,0x037f).unwrap();
        let result_bits=convert::to_f64_bits(computed.value,0x037f).unwrap().bits;
        let actual=f64::from_bits(result_bits);
        let expected=value.exp2()-1.0;
        assert!((actual-expected).abs()<3e-15,"x={value}: {actual} vs {expected}");
        assert!(computed.inexact);
    }
    assert_eq!(math::f2xm1(Extended80::default(),0x037f).unwrap().value,
               Extended80::default());
    assert_eq!(math::f2xm1(Extended80::from_bits(0,0x8000),0x037f).unwrap().value,
               Extended80::from_bits(0,0x8000));
}

#[test]
fn f2xm1_unsupported_ranges_unmasked_precision_and_empty_stack_are_atomic(){
    let p=dos::load(&[0xd9,0xf0],"f2xm1-atomic.com").unwrap();
    let mut cpu=p.cpu.clone();let mut ram=p.ram.clone();let mut fpu=PresentFpu::default();
    let before=fpu.state.clone();
    assert_eq!(fpu.execute(&instruction(&[0xd9,0xf0]),&mut cpu,&mut ram,&p.image),
               Outcome::StackFault(StackError::Underflow));
    assert_eq!(fpu.state,before);
    for (value,control) in [
        (convert::from_i32(2),0x035f),
        (convert::from_i32(-2),0x035f),
        (convert::from_i32(1),0x017f),
        (convert::from_i32(1),0x035f),
    ]{
        let mut fpu=PresentFpu::default();
        fpu.state.control=control;fpu.state.push(value).unwrap();
        let saved=fpu.state.clone();
        assert_eq!(fpu.execute(&instruction(&[0xd9,0xf0]),&mut cpu,&mut ram,&p.image),
                   if control==0x035f && value==convert::from_i32(1){Outcome::Completed}else{Outcome::Unsupported});
        if control!=0x035f {assert_eq!(fpu.state,saved);}
    }
}

#[test]
fn sysinfo_f2xm1_pi_out_of_range_is_nontrapping_with_precision_flag(){
    // System Information 8.0 diagnostic, at CS:IP=32F1:023C:
    // CW=037F, SW=3800, ST0 is the exact FLDPI 80-bit ROM value.
    let p=dos::load(&[0xd9,0xf0],"sysinfo-f2xm1-pi.com").unwrap();
    let mut cpu=p.cpu.clone();let mut ram=p.ram.clone();
    let mut fpu=PresentFpu::default();
    let pi=Extended80::from_bits(14488038916154245685,0x4000);
    fpu.state.push(pi).unwrap();
    assert_eq!(fpu.state.status,0x3800);
    let before=fpu.state.top();
    assert_eq!(fpu.execute(&instruction(&[0xd9,0xf0]),&mut cpu,&mut ram,&p.image),Outcome::Completed);
    assert_eq!(fpu.state.st(0),Some(pi));
    assert_eq!(fpu.state.st(1),None);
    assert_eq!(fpu.state.top(),before);
    assert_eq!(fpu.state.status,0x3820);
    assert_eq!(cpu,p.cpu);assert_eq!(ram,p.ram);
}

#[test]
fn out_of_range_f2xm1_rejects_unmasked_precision_without_changes(){
    let p=dos::load(&[0xd9,0xf0],"f2xm1-pi-unmasked.com").unwrap();
    let mut cpu=p.cpu.clone();let mut ram=p.ram.clone();
    let mut fpu=PresentFpu::default();
    fpu.state.control &= !0x0020;
    fpu.state.push(Extended80::from_bits(14488038916154245685,0x4000)).unwrap();
    let before=fpu.state.clone();
    assert_eq!(fpu.execute(&instruction(&[0xd9,0xf0]),&mut cpu,&mut ram,&p.image),Outcome::Unsupported);
    assert_eq!(fpu.state,before);
    assert_eq!(cpu,p.cpu);assert_eq!(ram,p.ram);
}

#[test]
fn quake_fucomp_dd_e9_compares_and_pops_only_st0(){
    // Quake's latest stop: 00A7:54788, DD E9 = FUCOMP ST(1).
    for (left,right,codes) in [(0,1,0x0100u16),(1,1,0x4000),(2,1,0)] {
        let p=dos::load(&[0xdd,0xe9],"quake-fucomp.com").unwrap();
        let mut cpu=p.cpu.clone();let mut ram=p.ram.clone();
        let mut fpu=PresentFpu::default();
        fpu.state.push(convert::from_i32(right)).unwrap();
        fpu.state.push(convert::from_i32(left)).unwrap();
        let original=fpu.state.top();
        fpu.state.status|=0x4700|0x0020;
        assert_eq!(fpu.execute(&instruction(&[0xdd,0xe9]),&mut cpu,&mut ram,&p.image),
                   Outcome::Completed);
        assert_eq!(fpu.state.st(0),Some(convert::from_i32(right)));
        assert_eq!(fpu.state.top(),(original+1)&7);
        assert_eq!(fpu.state.status&0x4700,codes);
        assert_ne!(fpu.state.status&0x0020,0,"preserve precision flag");
        assert_eq!(cpu,p.cpu);assert_eq!(ram,p.ram);
    }
}
#[test]
fn fucom_does_not_pop_and_quiet_nan_sets_unordered_flags(){
    for (opcode,modrm,pop) in [(0xdd,0xe1,false),(0xdd,0xe9,true)] {
        let p=dos::load(&[opcode,modrm],"fucom-qnan.com").unwrap();
        let mut cpu=p.cpu.clone();let mut ram=p.ram.clone();
        let mut fpu=PresentFpu::default();
        let one=convert::from_i32(1);
        let qnan=Extended80::from_bits(0xc000_0000_0000_0001,0x7fff);
        fpu.state.push(one).unwrap();fpu.state.push(qnan).unwrap();
        let original_top=fpu.state.top();
        assert_eq!(fpu.execute(&instruction(&[opcode,modrm]),&mut cpu,&mut ram,&p.image),
                   Outcome::Completed);
        assert_eq!(fpu.state.status&0x4700,0x4500);
        assert_eq!(fpu.state.top(),(original_top+usize::from(pop))&7);
        assert_eq!(fpu.state.st(0),Some(if pop{one}else{qnan}));
        assert_eq!(cpu,p.cpu);assert_eq!(ram,p.ram);
    }
}
#[test]
fn fucomp_missing_operand_and_signaling_nan_are_atomic(){
    let p=dos::load(&[0xdd,0xe9],"fucomp-invalid.com").unwrap();
    let mut cpu=p.cpu.clone();let mut ram=p.ram.clone();let mut fpu=PresentFpu::default();
    let before=fpu.state.clone();
    assert_eq!(fpu.execute(&instruction(&[0xdd,0xe9]),&mut cpu,&mut ram,&p.image),
               Outcome::StackFault(StackError::Underflow));
    assert_eq!(fpu.state,before);
    let one=convert::from_i32(1);
    let snan=Extended80::from_bits(0x8000_0000_0000_0001,0x7fff);
    fpu.state.push(one).unwrap();fpu.state.push(snan).unwrap();
    let before=fpu.state.clone();
    assert_eq!(fpu.execute(&instruction(&[0xdd,0xe9]),&mut cpu,&mut ram,&p.image),
               Outcome::Unsupported);
    assert_eq!(fpu.state,before);assert_eq!(cpu,p.cpu);assert_eq!(ram,p.ram);
}

#[test]
fn present_80387_dc_register_forms_write_st_i_without_popping() {
    // FLD1; FLD1; FADD ST(1),ST (DC C1) => ST1=2; FDIV ST(1),ST (DC F9)
    // => 2/1=2; FDIVR ST(1),ST (DC F1) => 1/2; FSUB ST(1),ST (DC E9)
    // => 0.5-1; FMUL ST(1),ST (DC C9) => -0.5; FSUBR ST(1),ST (DC E1)
    // => 1-(-0.5)=1.5; FSTP ST(0); FSTP m32 [200h]; INT 20h.
    let bytes=[0xd9,0xe8, 0xd9,0xe8, 0xdc,0xc1, 0xdc,0xf9, 0xdc,0xf1,
               0xdc,0xe9, 0xdc,0xc9, 0xdc,0xe1, 0xdd,0xd8,
               0xd9,0x1e,0x00,0x02, 0xcd,0x20];
    let mut p=dos::load(&bytes,"x87-dc.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    let result=dos::run(p,32).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    assert_eq!(result.loaded.ram.load(base+0x200,MemWidth::Dword).unwrap(),0x3fc0_0000); // 1.5f32
    assert_eq!(result.loaded.fpu.state().unwrap().tag_word(),0xffff);
}

#[test]
fn present_80387_unmasked_zero_divide_signals_error_and_waits_on_the_busy_latch() {
    // MOV AL,20h; OUT A1h,AL (IRQ13 masked at the slave PIC, so no
    // handler runs); FLDCW [200h] (all exceptions unmasked); FLDZ; FLD1;
    // FDIVR ST(1),ST = 1/0 (DC F1), as Linux 1.0's "386/387 coupling"
    // check; FWAIT; INT 20h.
    let bytes=[0xb0,0x20,0xe6,0xa1, 0xd9,0x2e,0x00,0x02, 0xd9,0xee, 0xd9,0xe8, 0xdc,0xf1,
               0x9b, 0xcd,0x20];
    let mut p=dos::load(&bytes,"x87-irq13.com").unwrap();
    p.fpu=Fpu::present();
    p.fpu.set_error_irq(true);
    let base=p.image.segments[3].base;
    p.ram.store(base+0x200,MemWidth::Word,0x0340).unwrap();
    // The first FWAIT waits while the latch is set: no IRQ13 handler
    // runs here, so the run stays before it.
    let waiting=dos::run(p,40).unwrap();
    assert_eq!(waiting.loaded.cpu.eip,0x10e,"{:?}",waiting.stop);
    let state=waiting.loaded.fpu.state().unwrap();
    // The destination and the stack are unchanged; ZE, ES and B are set.
    assert_eq!(state.st(0),Some(Extended80::from_bits(1u64<<63,0x3fff)));
    assert_eq!(state.st(1),Some(Extended80::default()));
    assert_eq!(state.status&0x80ff,0x8084);
    // With the latch cleared through port F0h the program goes on.
    let mut p=dos::load(&[0xb0,0x20,0xe6,0xa1, 0xd9,0x2e,0x00,0x02, 0xd9,0xee, 0xd9,0xe8, 0xdc,0xf1,
                          0xe6,0xf0, 0x9b, 0xcd,0x20],"x87-irq13b.com").unwrap();
    p.fpu=Fpu::present();
    p.fpu.set_error_irq(true);
    p.ram.store(base+0x200,MemWidth::Word,0x0340).unwrap();
    let done=dos::run(p,40).unwrap();
    assert!(matches!(done.stop,dos::Stop::Exit(0)),"{:?}",done.stop);
    assert_eq!(done.loaded.fpu.state().unwrap().status&0x0004,0x0004);
}

#[test]
fn present_80387_fnsave_frstor_round_trip_and_fnsave_reinitialises() {
    // FLD1; FLDPI; FNSAVE [200h]; FLDZ; FRSTOR [200h];
    // FSTP m64 [300h] (pi); FSTP m64 [308h] (1.0); INT 20h.
    let bytes=[0xd9,0xe8, 0xd9,0xeb, 0xdd,0x36,0x00,0x02, 0xd9,0xee,
               0xdd,0x26,0x00,0x02, 0xdd,0x1e,0x00,0x03, 0xdd,0x1e,0x08,0x03,
               0xcd,0x20];
    let mut p=dos::load(&bytes,"x87-save.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    let result=dos::run(p,32).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    let ram=&result.loaded.ram;
    let q=|at:u32|u64::from(ram.load(base+at,MemWidth::Dword).unwrap())|u64::from(ram.load(base+at+4,MemWidth::Dword).unwrap())<<32;
    // The 14-byte real-mode environment: control 037Fh, TOP=6, two tags valid.
    assert_eq!(ram.load(base+0x200,MemWidth::Word).unwrap(),0x037f);
    assert_eq!(ram.load(base+0x202,MemWidth::Word).unwrap()>>11&7,6);
    assert_eq!(ram.load(base+0x204,MemWidth::Word).unwrap(),0x0fff);
    // ST(0) = pi as 80 bits right after it.
    assert_eq!(q(0x20e),0xc90f_daa2_2168_c235);
    assert_eq!(q(0x300),0x4009_21fb_5444_2d18);
    assert_eq!(q(0x308),0x3ff0_0000_0000_0000);
    assert_eq!(result.loaded.fpu.state().unwrap().tag_word(),0xffff);
}

#[test]
fn present_80387_fucompp_compares_st0_with_st1_and_pops_both() {
    // FLD1; FLDZ; FUCOMPP (DA E9): 0 < 1 gives C0; FNSTSW [200h];
    // FLDZ; FLD1; FUCOMPP: 1 > 0 clears C3 C2 C0; FNSTSW [202h]; INT 20h.
    let bytes=[0xd9,0xe8, 0xd9,0xee, 0xda,0xe9, 0xdd,0x3e,0x00,0x02,
               0xd9,0xee, 0xd9,0xe8, 0xda,0xe9, 0xdd,0x3e,0x02,0x02,
               0xcd,0x20];
    let mut p=dos::load(&bytes,"x87-fucompp.com").unwrap();
    p.fpu=Fpu::present();
    let base=p.image.segments[3].base;
    let result=dos::run(p,32).unwrap();
    assert!(matches!(result.stop,dos::Stop::Exit(0)),"{:?}",result.stop);
    let first=result.loaded.ram.load(base+0x200,MemWidth::Word).unwrap();
    let second=result.loaded.ram.load(base+0x202,MemWidth::Word).unwrap();
    assert_eq!(first&0x4700,0x0100,"{first:04x}");
    assert_eq!(first&0x3800,0x0000,"TOP back to 0: {first:04x}");
    assert_eq!(second&0x4700,0x0000,"{second:04x}");
    assert_eq!(result.loaded.fpu.state().unwrap().tag_word(),0xffff);
}

#[test]
fn present_80387_unmasked_exceptions_signal_error_on_the_irq13_path() {
    let p=dos::load(&[0x90],"x87-exc.com").unwrap();
    let base=p.image.segments[3].base;
    let one=Extended80::from_bits(1u64<<63,0x3fff);

    // 1. Stack underflow (FADD ST(0),ST(1) on empty stack, IM=0): IE|SF|ES|B, C1=0.
    let mut fpu=PresentFpu{error_irq:true,..Default::default()};
    fpu.state.control=0x037e;fpu.state.status=0x0200;
    assert_eq!(fpu.execute(&instruction(&[0xd8,0xc1]),&mut p.cpu.clone(),&mut p.ram.clone(),&p.image),Outcome::ErrorSignalled);
    assert_eq!(fpu.state.status&0x82ff,0x80c1);
    assert!(fpu.busy);
    assert_eq!(fpu.state.tag_word(),0xffff);

    // 2. Stack overflow (FLD1 on full stack, IM=0): IE|SF|C1|ES|B, registers preserved.
    let mut fpu=PresentFpu{error_irq:true,..Default::default()};
    fpu.state.control=0x037e;
    for i in 1..=8{fpu.state.push(convert::from_i32(i)).unwrap();}
    let before=fpu.state.clone();
    assert_eq!(fpu.execute(&instruction(&[0xd9,0xe8]),&mut p.cpu.clone(),&mut p.ram.clone(),&p.image),Outcome::ErrorSignalled);
    assert_eq!(fpu.state.status&0x82ff,0x82c1);
    for i in 0..8{assert_eq!(fpu.state.st(i),before.st(i));}

    // 3. Invalid operation (0.0 / 0.0, SNaN FUCOMP, out-of-range FISTP m16, IM=0): IE|ES|B, SF=0, C1=0.
    let mut fpu=PresentFpu{error_irq:true,..Default::default()};
    fpu.state.control=0x037e;fpu.state.status=0x0200;
    fpu.state.push(Extended80::default()).unwrap();
    fpu.state.push(Extended80::default()).unwrap();
    assert_eq!(fpu.execute(&instruction(&[0xd8,0xf1]),&mut p.cpu.clone(),&mut p.ram.clone(),&p.image),Outcome::ErrorSignalled);
    assert_eq!(fpu.state.status&0x82ff,0x8081);

    let mut fpu=PresentFpu{error_irq:true,..Default::default()};
    fpu.state.control=0x037e;
    fpu.state.push(one).unwrap();
    fpu.state.push(Extended80::from_bits(0x8000_0000_0000_0001,0x7fff)).unwrap();
    assert_eq!(fpu.execute(&instruction(&[0xdd,0xe9]),&mut p.cpu.clone(),&mut p.ram.clone(),&p.image),Outcome::ErrorSignalled);
    assert_eq!(fpu.state.status&0x82ff,0x8081);
    assert!(fpu.state.st(1).is_some(),"FUCOMP SNaN must not pop");

    let mut fpu=PresentFpu{error_irq:true,..Default::default()};
    fpu.state.control=0x037e;
    fpu.state.push(convert::from_i32(40_000)).unwrap();
    let mut ram=p.ram.clone();ram.store(base+0x200,MemWidth::Word,0x1234).unwrap();
    assert_eq!(fpu.execute(&instruction(&[0xdf,0x1e,0x00,0x02]),&mut p.cpu.clone(),&mut ram,&p.image),Outcome::ErrorSignalled);
    assert_eq!(fpu.state.status&0x82ff,0x8081);
    assert_eq!(ram.load(base+0x200,MemWidth::Word).unwrap(),0x1234);

    // 4. Denormalized operand (subnormal m32 FLD, DM=0): DE|ES|B, stack untouched.
    let mut fpu=PresentFpu{error_irq:true,..Default::default()};
    fpu.state.control=0x037d;
    let mut ram=p.ram.clone();ram.store(base+0x200,MemWidth::Dword,0x0000_0001).unwrap();
    assert_eq!(fpu.execute(&instruction(&[0xd9,0x06,0x00,0x02]),&mut p.cpu.clone(),&mut ram,&p.image),Outcome::ErrorSignalled);
    assert_eq!(fpu.state.status&0x82ff,0x8082);
    assert_eq!(fpu.state.tag_word(),0xffff);

    // 5. FXTRACT on 0.0 (ZM=0): ZE|ES|B, ST(0) untouched.
    let mut fpu=PresentFpu{error_irq:true,..Default::default()};
    fpu.state.control=0x037b;
    fpu.state.push(Extended80::default()).unwrap();
    assert_eq!(fpu.execute(&instruction(&[0xd9,0xf4]),&mut p.cpu.clone(),&mut p.ram.clone(),&p.image),Outcome::ErrorSignalled);
    assert_eq!(fpu.state.status&0x82ff,0x8084);
    assert_eq!(fpu.state.st(0),Some(Extended80::default()));

    // 6. Register overflow (2^10000 * 2^10000, OM=0): bias-adjusted by -24576 (0x6000) + OE|ES|B.
    let mut fpu=PresentFpu{error_irq:true,..Default::default()};
    fpu.state.control=0x0377;
    let big=Extended80::from_bits(1u64<<63,0x3fff+10_000);
    fpu.state.push(big).unwrap();fpu.state.push(big).unwrap();
    assert_eq!(fpu.execute(&instruction(&[0xd8,0xc9]),&mut p.cpu.clone(),&mut p.ram.clone(),&p.image),Outcome::ErrorSignalled);
    assert_eq!(fpu.state.status&0x82ff,0x8088);
    assert_eq!(fpu.state.st(0),Some(Extended80::from_bits(1u64<<63,0x3fff+20_000-0x6000)));

    // 7. Register underflow (2^-10000 * 2^-10000, UM=0): bias-adjusted by +24576 (0x6000) + UE|ES|B.
    let mut fpu=PresentFpu{error_irq:true,..Default::default()};
    fpu.state.control=0x036f;
    let tiny=Extended80::from_bits(1u64<<63,0x3fff-10_000);
    fpu.state.push(tiny).unwrap();fpu.state.push(tiny).unwrap();
    assert_eq!(fpu.execute(&instruction(&[0xd8,0xc9]),&mut p.cpu.clone(),&mut p.ram.clone(),&p.image),Outcome::ErrorSignalled);
    assert_eq!(fpu.state.status&0x82ff,0x8090);
    assert_eq!(fpu.state.st(0),Some(Extended80::from_bits(1u64<<63,0x3fff+0x6000-20_000)));

    // 8. Memory FSTP m32 overflow (OM=0), underflow (UM=0), and inexact (PM=0).
    let mut fpu=PresentFpu{error_irq:true,..Default::default()};
    fpu.state.control=0x0377;
    fpu.state.push(Extended80::from_bits(1u64<<63,0x3fff+200)).unwrap();
    let mut ram=p.ram.clone();ram.store(base+0x200,MemWidth::Dword,0xdead_beef).unwrap();
    assert_eq!(fpu.execute(&instruction(&[0xd9,0x1e,0x00,0x02]),&mut p.cpu.clone(),&mut ram,&p.image),Outcome::ErrorSignalled);
    assert_eq!(fpu.state.status&0x82ff,0x8088);
    assert_eq!(ram.load(base+0x200,MemWidth::Dword).unwrap(),0xdead_beef);
    assert!(fpu.state.st(0).is_some());

    let mut fpu=PresentFpu{error_irq:true,..Default::default()};
    fpu.state.control=0x036f;
    fpu.state.push(Extended80::from_bits((1u64<<63)+1,0x3fff-140)).unwrap();
    assert_eq!(fpu.execute(&instruction(&[0xd9,0x1e,0x00,0x02]),&mut p.cpu.clone(),&mut ram,&p.image),Outcome::ErrorSignalled);
    assert_eq!(fpu.state.status&0x82ff,0x8090);
    assert_eq!(ram.load(base+0x200,MemWidth::Dword).unwrap(),0xdead_beef);
    assert!(fpu.state.st(0).is_some());

    let mut fpu=PresentFpu{error_irq:true,..Default::default()};
    fpu.state.control=0x035f;
    fpu.state.push(Extended80::from_bits((1u64<<63)+1,0x3fff)).unwrap();
    assert_eq!(fpu.execute(&instruction(&[0xd9,0x1e,0x00,0x02]),&mut p.cpu.clone(),&mut ram,&p.image),Outcome::ErrorSignalled);
    assert_eq!(fpu.state.status&0x82ff,0x80a0);
    assert_eq!(ram.load(base+0x200,MemWidth::Dword).unwrap(),0x3f80_0000);
    assert_eq!(fpu.state.tag_word(),0xffff);
}

#[test]
fn fsincos_zero_pushes_cosine_and_preserves_sine() {
    let p = dos::load(&[0xd9, 0xfb], "fsincos-zero.com").unwrap();
    let mut cpu = p.cpu.clone();
    let mut ram = p.ram.clone();
    let mut fpu = PresentFpu::default();

    let zero = Extended80::default();
    fpu.state.push(zero).unwrap();

    assert_eq!(
        fpu.execute(&instruction(&[0xd9, 0xfb]), &mut cpu, &mut ram, &p.image),
        Outcome::Completed
    );

    assert_eq!(
        fpu.state.st(0),
        Some(Extended80::from_bits(1u64 << 63, 0x3fff))
    );
    assert_eq!(fpu.state.st(1), Some(zero));
    assert_eq!(fpu.state.top(), 6);
}

#[test]
fn fsincos_full_stack_overflow_does_not_mutate_state() {
    let p = dos::load(&[0xd9, 0xfb], "fsincos-full.com").unwrap();
    let mut cpu = p.cpu.clone();
    let mut ram = p.ram.clone();
    let mut fpu = PresentFpu::default();

    for i in 0..8 {
        fpu.state
            .push(Extended80::from_bits((1u64 << 63) | i, 0x3fff))
            .unwrap();
    }

    let before = fpu.state.clone();

    assert_eq!(
        fpu.execute(&instruction(&[0xd9, 0xfb]), &mut cpu, &mut ram, &p.image),
        Outcome::StackFault(StackError::Overflow)
    );

    assert_eq!(fpu.state, before);
    assert_eq!(cpu, p.cpu);
    assert_eq!(ram, p.ram);
}

#[test]
fn fptan_and_fpatan_follow_x87_stack_order() {
    let p = dos::load(&[0xd9, 0xf2], "fptan-zero.com").unwrap();
    let mut cpu = p.cpu.clone();
    let mut ram = p.ram.clone();
    let mut fpu = PresentFpu::default();
    let zero = Extended80::default();
    let one = Extended80::from_bits(1u64 << 63, 0x3fff);
    fpu.state.push(zero).unwrap();
    assert_eq!(fpu.execute(&instruction(&[0xd9, 0xf2]), &mut cpu, &mut ram, &p.image), Outcome::Completed);
    assert_eq!(fpu.state.st(0), Some(one));
    assert_eq!(fpu.state.st(1), Some(zero));
    assert_eq!(fpu.state.top(), 6);

    let mut fpu = PresentFpu::default();
    fpu.state.push(one).unwrap(); // Y
    fpu.state.push(one).unwrap(); // X is now ST(0)
    assert_eq!(fpu.execute(&instruction(&[0xd9, 0xf3]), &mut cpu, &mut ram, &p.image), Outcome::Completed);
    assert_eq!(fpu.state.top(), 7);
    assert_eq!(fpu.state.st(0), Some(Extended80::from_bits(0xc90f_daa2_2168_c235, 0x3ffe)));
}

#[test]
fn fldl2t_pushes_exact_80bit_rom_constant() {
    // FNINIT; FLDL2T; FSTP TBYTE PTR [0x0200]; INT 20h.
    // Exact 80387 ROM constant for log2(10): 0x4000_D49A_784B_CD1B_8AFE
    let code = [
        0xdb, 0xe3,
        0xd9, 0xe9,
        0xdb, 0x3e, 0x00, 0x02,
        0xcd, 0x20,
    ];
    let mut p = dos::load(&code, "fldl2t.com").unwrap();
    p.fpu = Fpu::present();
    let base = p.image.segments[3].base;
    let result = dos::run(p, 20).unwrap();
    assert!(matches!(result.stop, dos::Stop::Exit(0)), "{:?}", result.stop);
    assert_eq!(result.loaded.ram.load(base + 0x200, MemWidth::Dword).unwrap(), 0xcd1b_8afe);
    assert_eq!(result.loaded.ram.load(base + 0x204, MemWidth::Dword).unwrap(), 0xd49a_784b);
    assert_eq!(result.loaded.ram.load(base + 0x208, MemWidth::Word).unwrap(), 0x4000);
}

#[test]
fn fldl2e_pushes_exact_80bit_rom_constant() {
    // FNINIT; FLDL2E; FSTP TBYTE PTR [0x0200]; INT 20h.
    // Exact 80387 ROM constant for log2(e): 0x3FFF_B8AA_3B29_5C17_F0BC
    let code = [
        0xdb, 0xe3,
        0xd9, 0xea,
        0xdb, 0x3e, 0x00, 0x02,
        0xcd, 0x20,
    ];
    let mut p = dos::load(&code, "fldl2e.com").unwrap();
    p.fpu = Fpu::present();
    let base = p.image.segments[3].base;
    let result = dos::run(p, 20).unwrap();
    assert!(matches!(result.stop, dos::Stop::Exit(0)), "{:?}", result.stop);
    assert_eq!(result.loaded.ram.load(base + 0x200, MemWidth::Dword).unwrap(), 0x5c17_f0bc);
    assert_eq!(result.loaded.ram.load(base + 0x204, MemWidth::Dword).unwrap(), 0xb8aa_3b29);
    assert_eq!(result.loaded.ram.load(base + 0x208, MemWidth::Word).unwrap(), 0x3fff);
}

#[test]
fn fst_m32_stores_single_precision_without_popping_stack() {
    // FNINIT; FLDPI; FST DWORD PTR [0x0200]; INT 20h
    let code = [
        0xdb, 0xe3,
        0xd9, 0xeb,
        0xd9, 0x16, 0x00, 0x02,
        0xcd, 0x20,
    ];
    let mut p = dos::load(&code, "fst-m32.com").unwrap();
    p.fpu = Fpu::present();
    let base = p.image.segments[3].base;
    let result = dos::run(p, 20).unwrap();
    assert!(matches!(result.stop, dos::Stop::Exit(0)), "{:?}", result.stop);
    assert_eq!(result.loaded.ram.load(base + 0x200, MemWidth::Dword).unwrap(), 0x4049_0fdb);
    let state = result.loaded.fpu.state().unwrap();
    assert_eq!(state.top(), 7);
    assert_eq!(state.st(0), Some(Extended80::from_bits(0xc90f_daa2_2168_c235, 0x4000)));
}

#[test]
fn fprem_computes_truncating_remainder_and_quotient_bits() {
    // 5.0 rem 2.0 = 1.0 (quotient = 2 = 0b010 -> C0=Q2=0, C3=Q1=1, C1=Q0=0, C2=0)
    let code = [
        0xdb, 0xe3,             // FNINIT
        0xd9, 0xe8,             // FLD1 (1.0)
        0xd8, 0xc0,             // FADD ST(0), ST(0) -> 2.0
        0xd9, 0xc0,             // FLD ST(0) -> 2.0, 2.0
        0xd8, 0xc0,             // FADD ST(0), ST(0) -> 4.0, 2.0
        0xd9, 0xe8,             // FLD1 -> 1.0, 4.0, 2.0
        0xde, 0xc1,             // FADDP ST(1), ST(0) -> 5.0, 2.0
        0xd9, 0xf8,             // FPREM -> ST(0) = 1.0, ST(1) = 2.0
        0xdf, 0xe0,             // FNSTSW AX
        0xdd, 0x1e, 0x00, 0x02, // FSTP QWORD PTR [0x0200]
        0xa3, 0x08, 0x02,       // MOV [0x0208], AX
        0xcd, 0x20,             // INT 20h
    ];
    let mut p = dos::load(&code, "fprem.com").unwrap();
    p.fpu = Fpu::present();
    let base = p.image.segments[3].base;
    let result = dos::run(p, 40).unwrap();
    assert!(matches!(result.stop, dos::Stop::Exit(0)), "{:?}", result.stop);
    let lo = result.loaded.ram.load(base + 0x200, MemWidth::Dword).unwrap();
    let hi = result.loaded.ram.load(base + 0x204, MemWidth::Dword).unwrap();
    let val = f64::from_bits((u64::from(hi) << 32) | u64::from(lo));
    let sw = result.loaded.ram.load(base + 0x208, MemWidth::Word).unwrap();
    assert_eq!(val, 1.0);
    assert_eq!(sw & 0x4700, 0x4000);
}

#[test]
fn fprem1_computes_ieee_nearest_remainder_and_quotient_bits() {
    // 5.0 rem 3.0 = -1.0 (IEEE nearest quotient = 2 = 0b010 -> C0=Q2=0, C3=Q1=1, C1=Q0=0, C2=0)
    let code = [
        0xdb, 0xe3,             // FNINIT
        0xd9, 0xe8,             // FLD1 -> 1.0
        0xd8, 0xc0,             // FADD ST(0), ST(0) -> 2.0
        0xd9, 0xe8,             // FLD1 -> 1.0, 2.0
        0xde, 0xc1,             // FADDP ST(1), ST(0) -> 3.0
        0xd9, 0xc0,             // FLD ST(0) -> 3.0, 3.0
        0xd9, 0xe8,             // FLD1 -> 1.0, 3.0, 3.0
        0xd8, 0xc0,             // FADD ST(0), ST(0) -> 2.0, 3.0, 3.0
        0xde, 0xc1,             // FADDP ST(1), ST(0) -> 5.0, 3.0
        0xd9, 0xf5,             // FPREM1 -> ST(0) = -1.0, ST(1) = 3.0, Q = 2
        0xdf, 0xe0,             // FNSTSW AX
        0xdd, 0x1e, 0x00, 0x02, // FSTP QWORD PTR [0x0200]
        0xa3, 0x08, 0x02,       // MOV [0x0208], AX
        0xcd, 0x20,             // INT 20h
    ];
    let mut p = dos::load(&code, "fprem1.com").unwrap();
    p.fpu = Fpu::present();
    let base = p.image.segments[3].base;
    let result = dos::run(p, 40).unwrap();
    assert!(matches!(result.stop, dos::Stop::Exit(0)), "{:?}", result.stop);
    let lo = result.loaded.ram.load(base + 0x200, MemWidth::Dword).unwrap();
    let hi = result.loaded.ram.load(base + 0x204, MemWidth::Dword).unwrap();
    let val = f64::from_bits((u64::from(hi) << 32) | u64::from(lo));
    let sw = result.loaded.ram.load(base + 0x208, MemWidth::Word).unwrap();
    assert_eq!(val, -1.0);
    assert_eq!(sw & 0x4700, 0x4000);
}

#[test]
fn fist_stores_integer_without_popping_stack() {
    // FNINIT; FLDPI; FIST WORD PTR [0x0200]; FIST DWORD PTR [0x0204]; INT 20h
    let code = [
        0xdb, 0xe3,
        0xd9, 0xeb,
        0xdf, 0x16, 0x00, 0x02,
        0xdb, 0x16, 0x04, 0x02,
        0xcd, 0x20,
    ];
    let mut p = dos::load(&code, "fist.com").unwrap();
    p.fpu = Fpu::present();
    let base = p.image.segments[3].base;
    let result = dos::run(p, 30).unwrap();
    assert!(matches!(result.stop, dos::Stop::Exit(0)), "{:?}", result.stop);
    assert_eq!(result.loaded.ram.load(base + 0x200, MemWidth::Word).unwrap() as i16, 3);
    assert_eq!(result.loaded.ram.load(base + 0x204, MemWidth::Dword).unwrap() as i32, 3);
    let state = result.loaded.fpu.state().unwrap();
    assert_eq!(state.top(), 7);
    assert!(state.st(0).is_some());
}

#[test]
fn fincstp_fdecstp_ffree_and_fnop_update_top_and_tags_without_push_pop() {
    let code = [
        0xdb, 0xe3,             // FNINIT -> TOP=0
        0xd9, 0xe8,             // FLD1 -> TOP=7
        0xd9, 0xd0,             // FNOP
        0xd9, 0xf6,             // FDECSTP -> TOP=6
        0xd9, 0xf7,             // FINCSTP -> TOP=7
        0xdd, 0xc0,             // FFREE ST(0) -> physical reg 7 tagged Empty
        0xd9, 0x36, 0x00, 0x02, // FNSTENV [0x0200]
        0xcd, 0x20,             // INT 20h
    ];
    let mut p = dos::load(&code, "fstack.com").unwrap();
    p.fpu = Fpu::present();
    let base = p.image.segments[3].base;
    let result = dos::run(p, 30).unwrap();
    assert!(matches!(result.stop, dos::Stop::Exit(0)), "{:?}", result.stop);
    let sw = result.loaded.ram.load(base + 0x202, MemWidth::Word).unwrap();
    let tw = result.loaded.ram.load(base + 0x204, MemWidth::Word).unwrap();
    assert_eq!((sw >> 11) & 7, 7);
    assert_eq!(sw & 0x0200, 0);
    assert_eq!(tw, 0xffff);
}

#[test]
fn wait_prefixed_control_instructions_execute_cleanly_when_no_unmasked_exception() {
    let code = [
        0x9b, 0xdb, 0xe3,             // FINIT
        0x9b, 0xd9, 0x3e, 0x00, 0x02, // FSTCW [0x0200]
        0x9b, 0xdb, 0xe2,             // FCLEX
        0x9b, 0xdf, 0xe0,             // FSTSW AX
        0xa3, 0x02, 0x02,             // MOV [0x0202], AX
        0xcd, 0x20,                   // INT 20h
    ];
    let mut p = dos::load(&code, "fwait-ctl.com").unwrap();
    p.fpu = Fpu::present();
    let base = p.image.segments[3].base;
    let result = dos::run(p, 30).unwrap();
    assert!(matches!(result.stop, dos::Stop::Exit(0)), "{:?}", result.stop);
    assert_eq!(result.loaded.ram.load(base + 0x200, MemWidth::Word).unwrap(), 0x037f);
    assert_eq!(result.loaded.ram.load(base + 0x202, MemWidth::Word).unwrap() & 0x00ff, 0);
}

#[test]
fn fprem_and_fprem1_edge_cases() {
    let p = dos::load(&[0x90], "fprem-edge.com").unwrap();
    let mut cpu = p.cpu.clone();
    let mut ram = p.ram.clone();
    let fprem = instruction(&[0xd9, 0xf8]);
    let fprem1 = instruction(&[0xd9, 0xf5]);

    // Partial reduction: (2^64 + 4) rem 1.5
    // First FPREM reduces exponent by 63: 2^64+4 -> 2.0 (C2=1), second FPREM finishes: 0.5 (C2=0).
    let mut fpu = PresentFpu::default();
    let one_half = Extended80::from_bits(0xc000_0000_0000_0000, 0x3fff);
    let two_64_plus_4 = Extended80::from_bits(0x8000_0000_0000_0002, 0x3fff + 64);
    fpu.state.push(one_half).unwrap();
    fpu.state.push(two_64_plus_4).unwrap();
    assert_eq!(fpu.execute(&fprem, &mut cpu, &mut ram, &p.image), Outcome::Completed);
    assert_eq!(fpu.state.status & 0x0400, 0x0400);
    assert_eq!(fpu.state.st(0), Some(Extended80::from_bits(1u64 << 63, 0x4000)));
    assert_eq!(fpu.execute(&fprem, &mut cpu, &mut ram, &p.image), Outcome::Completed);
    assert_eq!(fpu.state.status & 0x4700, 0x0200); // Q=1 -> C1=1, C2=0
    assert_eq!(fpu.state.st(0), Some(Extended80::from_bits(1u64 << 63, 0x3ffe)));

    // FPREM1 ties-to-even: 3.0 rem 2.0 = -1.0 (Q=2 -> C3=1), 1.0 rem 2.0 = 1.0 (Q=0)
    let two = Extended80::from_bits(1u64 << 63, 0x4000);
    let three = Extended80::from_bits(0xc000_0000_0000_0000, 0x4000);
    let one = Extended80::from_bits(1u64 << 63, 0x3fff);
    let mut fpu = PresentFpu::default();
    fpu.state.push(two).unwrap();
    fpu.state.push(three).unwrap();
    assert_eq!(fpu.execute(&fprem1, &mut cpu, &mut ram, &p.image), Outcome::Completed);
    assert_eq!(fpu.state.st(0), Some(Extended80::from_bits(1u64 << 63, 0xbfff)));
    assert_eq!(fpu.state.status & 0x4700, 0x4000);

    let mut fpu = PresentFpu::default();
    fpu.state.push(two).unwrap();
    fpu.state.push(one).unwrap();
    assert_eq!(fpu.execute(&fprem1, &mut cpu, &mut ram, &p.image), Outcome::Completed);
    assert_eq!(fpu.state.st(0), Some(one));
    assert_eq!(fpu.state.status & 0x4700, 0x0000);

    // Negative dividend exact zero remainder preserves -0.0
    let neg_four = Extended80::from_bits(1u64 << 63, 0xc001);
    let mut fpu = PresentFpu::default();
    fpu.state.push(two).unwrap();
    fpu.state.push(neg_four).unwrap();
    assert_eq!(fpu.execute(&fprem, &mut cpu, &mut ram, &p.image), Outcome::Completed);
    assert_eq!(fpu.state.st(0), Some(Extended80::from_bits(0, 0x8000)));
    assert_eq!(fpu.state.status & 0x4700, 0x4000);

    // Divisor == 0 leaves state untouched
    let zero = Extended80::default();
    let mut fpu = PresentFpu::default();
    fpu.state.push(zero).unwrap();
    fpu.state.push(one).unwrap();
    let before = fpu.state.clone();
    assert_eq!(fpu.execute(&fprem, &mut cpu, &mut ram, &p.image), Outcome::Unsupported);
    assert_eq!(fpu.state, before);
}

#[test]
fn fst_m32_and_fist_faults_are_atomic() {
    let mut p = dos::load(&[0x90], "fst-fault.com").unwrap();
    let base = p.image.segments[3].base;
    let mut cpu = p.cpu.clone();
    p.ram.store(base + 0x200, MemWidth::Dword, 0x1234_5678).unwrap();
    p.ram.protect(base + 0x202, 1).unwrap();

    // Protected destination on FST m32fp leaves RAM and stack untouched
    let mut fpu = PresentFpu::default();
    let one = Extended80::from_bits(1u64 << 63, 0x3fff);
    fpu.state.push(one).unwrap();
    let before = fpu.state.clone();
    assert_eq!(
        fpu.execute(&instruction(&[0xd9, 0x16, 0x00, 0x02]), &mut cpu, &mut p.ram, &p.image),
        Outcome::MemoryFault
    );
    assert_eq!(fpu.state, before);
    assert_eq!(p.ram.load(base + 0x200, MemWidth::Dword).unwrap(), 0x1234_5678);

    // Out-of-range FIST m16int with masked #IA stores 8000h, sets IE, and does not pop
    let mut fpu = PresentFpu::default();
    let big = Extended80::from_bits(1u64 << 63, 0x3fff + 20);
    fpu.state.push(big).unwrap();
    assert_eq!(
        fpu.execute(&instruction(&[0xdf, 0x16, 0x10, 0x02]), &mut cpu, &mut p.ram, &p.image),
        Outcome::Completed
    );
    assert_eq!(p.ram.load(base + 0x210, MemWidth::Word).unwrap(), 0x8000);
    assert_eq!(fpu.state.st(0), Some(big));
    assert_ne!(fpu.state.status & 0x0001, 0);
}

#[test]
fn x87_memory_faults_preserve_state_and_report_architectural_exceptions() {
    use crate::address::{SegmentAccess, SegmentCache};
    use crate::flow::ExecError;

    // 32-bit paged setup: PD at 0x10000, PT at 0x11000. Pages 0x0000..0x3000 present+rw; 0x3000 unmapped.
    let mut p = dos::load(&[0x90], "x87-pf.com").unwrap();
    p.image.real_mode = false;
    p.image.msw = 0x0001;
    p.image.paging = true;
    p.image.cr0_hi = 0x8000; // PG=1
    p.image.controls[1] = 0x10000;
    let code = SegmentCache { base: 0, limit: u32::MAX, access: SegmentAccess::Code { readable: true, conforming: false, big: true, dpl: 0 } };
    let data = SegmentCache { base: 0, limit: u32::MAX, access: SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl: 0 } };
    p.image.selectors = [0x10, 0x08, 0x10, 0x10, 0x10, 0x10];
    p.image.segments = [data, code, data, data, data, data];
    p.ram.set_paging(None);
    p.ram.store(0x10000, MemWidth::Dword, 0x11003).unwrap();
    for page in 0..3u32 {
        p.ram.store(0x11000 + page * 4, MemWidth::Dword, (page * 0x1000) | 0x03).unwrap();
    }
    p.ram.store(0x11000 + 3 * 4, MemWidth::Dword, 0).unwrap();
    p.ram.set_paging(p.image.segment_state().ram_paging());

    // FNSAVE [edi] straddling 0x2FF0..0x305C: second page 0x3000 is unmapped.
    p.ram.set_paging(None);
    p.ram.write_bytes(0x2ff0, &[0xa5; 16]).unwrap();
    p.ram.set_paging(p.image.segment_state().ram_paging());

    let mut cpu = p.cpu.clone();
    cpu.eip = 0x500;
    cpu.regs[7] = 0x2ff0; // EDI
    let mut fpu = PresentFpu::default();
    let one = Extended80::from_bits(1u64 << 63, 0x3fff);
    fpu.state.push(one).unwrap();
    let fpu_before = fpu.state.clone();
    let fnsave = crate::fpu::decode_with_default(|at| [0xdd, 0x37].get(at as usize).copied().ok_or(()), true).unwrap().unwrap();
    assert_eq!(
        fpu.execute(&fnsave, &mut cpu, &mut p.ram, &p.image),
        Outcome::Fault(ExecError::PageFault { eip: 0x500, address: 0x3000, error_code: 0x02 })
    );
    assert_eq!(fpu.state, fpu_before, "faulting FNSAVE must not reset x87 state");
    p.ram.set_paging(None);
    let mut sentinel = [0u8; 16];
    for (i, b) in sentinel.iter_mut().enumerate() {
        *b = p.ram.load(0x2ff0 + i as u32, MemWidth::Byte).unwrap() as u8;
    }
    assert_eq!(sentinel, [0xa5; 16], "faulting FNSAVE must not modify page 0x2000");

    // FRSTOR [edi] with first page unmapped must fault on 0x3000 (lowest env address), not 0x301c.
    p.ram.store(0x11000 + 4 * 4, MemWidth::Dword, 0x4003).unwrap();
    p.ram.set_paging(p.image.segment_state().ram_paging());
    cpu.regs[7] = 0x3ff0;
    let frstor = crate::fpu::decode_with_default(|at| [0xdd, 0x27].get(at as usize).copied().ok_or(()), true).unwrap().unwrap();
    assert_eq!(
        fpu.execute(&frstor, &mut cpu, &mut p.ram, &p.image),
        Outcome::Fault(ExecError::PageFault { eip: 0x500, address: 0x3ff0, error_code: 0x00 })
    );
    assert_eq!(fpu.state, fpu_before);

    // SS-relative limit violation must report #SS(0) rather than generic MemoryFault.
    cpu.regs[5] = 0x200; // EBP -> SS default
    p.image.segments[2].limit = 0x201;
    let fst_ebp = crate::fpu::decode_with_default(|at| [0xd9, 0x55, 0x00].get(at as usize).copied().ok_or(()), true).unwrap().unwrap();
    assert_eq!(
        fpu.execute(&fst_ebp, &mut cpu, &mut p.ram, &p.image),
        Outcome::Fault(ExecError::StackSegment { eip: 0x500, error_code: 0 })
    );
    assert_eq!(fpu.state, fpu_before);
}

#[test]
fn x87_fnsave_page_fault_delivers_through_idt_and_resumes_in_dos_run() {
    use crate::address::{SegmentAccess, SegmentCache};

    let mut p = dos::load(&[0xf4], "x87-pf-idt.com").unwrap();
    p.fpu = Fpu::present();
    p.image.cpu_model = crate::address::CpuModel::I486Dx;
    p.image.real_mode = false;
    p.image.msw = 0x0001;
    p.image.paging = true;
    p.image.cr0_hi = 0x8000; // PG=1
    p.image.controls[1] = 0x10000;
    p.image.fetch_base = 0;
    p.image.start = 0;
    p.image.end = 0x10000;
    p.image.tables = [(0x1f, 0x1000), (0xff, 0x2000)];
    // GDT: 0x08 ring-0 code, 0x10 ring-0 data.
    p.ram.write_bytes(0x1008, &0x00cf_9a00_0000_ffffu64.to_le_bytes()).unwrap();
    p.ram.write_bytes(0x1010, &0x00cf_9200_0000_ffffu64.to_le_bytes()).unwrap();
    // IDT vector 14 (#PF) -> 0008:00005000 (32-bit interrupt gate).
    let gate_14 = 0x5000u64 | (0x08u64 << 16) | (0x8eu64 << 40);
    p.ram.write_bytes(0x2000 + 14 * 8, &gate_14.to_le_bytes()).unwrap();
    // Page tables: identity-map 0x0000..0x3000 and 0x5000..0x6000; leave 0x4000 unmapped initially.
    p.ram.store(0x10000, MemWidth::Dword, 0x11003).unwrap();
    for page in [0u32, 1, 2, 3, 5, 7, 0x10, 0x11] {
        p.ram.store(0x11000 + page * 4, MemWidth::Dword, (page * 0x1000) | 0x03).unwrap();
    }
    p.ram.store(0x11000 + 4 * 4, MemWidth::Dword, 0).unwrap();

    // Code at 0x600: FLD1 (D9 E8); FNSAVE [EDI] (DD 37); HLT (F4) with EDI=0x3FF0 (straddles 0x4000).
    p.ram.write_bytes(0x600, &[0xd9, 0xe8, 0xdd, 0x37, 0xf4]).unwrap();
    // #PF handler at 0x5000:
    //   POP ECX                       (59 -> error_code)
    //   MOV EDX, CR2                  (0F 20 D2 -> faulting address)
    //   MOV DWORD [0x11010], 0x4003   (C7 05 10 10 01 00 03 40 00 00 -> map page 0x4000)
    //   MOV EAX, 0x10000; MOV CR3,EAX (B8 00 00 01 00 0F 22 D8 -> flush TLB)
    //   IRETD                         (CF)
    p.ram.write_bytes(0x5000, &[
        0x59,
        0x0f, 0x20, 0xd2,
        0xc7, 0x05, 0x10, 0x10, 0x01, 0x00, 0x03, 0x40, 0x00, 0x00,
        0xb8, 0x00, 0x00, 0x01, 0x00, 0x0f, 0x22, 0xd8,
        0xcf,
    ]).unwrap();

    let code = SegmentCache { base: 0, limit: u32::MAX, access: SegmentAccess::Code { readable: true, conforming: false, big: true, dpl: 0 } };
    let data = SegmentCache { base: 0, limit: u32::MAX, access: SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl: 0 } };
    p.image.selectors = [0x10, 0x08, 0x10, 0x10, 0x10, 0x10];
    p.image.segments = [data, code, data, data, data, data];
    p.selectors = p.image.selectors;
    p.cpu.eip = 0x600;
    p.cpu.regs[4] = 0x8000; // ESP
    p.cpu.regs[7] = 0x3ff0; // EDI
    p.cpu.eflags = 0x0000_0002;
    p.blocks.mode = Some(crate::precompiled::Mode::On);

    let res = dos::run(p, 30).unwrap();
    assert!(matches!(res.stop, dos::Stop::Monitor(_)), "{:?}", res.stop);
    assert_eq!(res.instructions.get("#PF (vector 0eh)"), Some(&1));
    assert_eq!(res.loaded.cpu.regs[1], 2, "#PF error code must reflect write");
    assert_eq!(res.loaded.cpu.regs[2], 0x4000, "CR2 must identify the unmapped second page");
    assert_eq!(res.loaded.cpu.eip, 0x604, "FNSAVE must resume and finish cleanly");
    assert_eq!(res.loaded.fpu.state().unwrap().st(0), None, "FNSAVE resets stack after retry");
    let mut ram = res.loaded.ram;
    ram.set_paging(None);
    // Saved ST(0) = 1.0 begins at 0x3ff0 + 28 = 0x400c.
    assert_eq!(ram.load(0x400c, MemWidth::Dword).unwrap(), 0);
    assert_eq!(ram.load(0x4010, MemWidth::Dword).unwrap(), 0x8000_0000);
    assert_eq!(ram.load(0x4014, MemWidth::Word).unwrap(), 0x3fff);
}

#[test]
fn present_80387_masked_invalid_arithmetic_produces_indefinite_qnan_and_roundtrips_ieee() {
    // FNINIT; FLD m64 [0200h]; FMUL ST(0),ST(0); FSTP m32 [0210h];
    // FLD m32 [0210h]; FLD ST(0); FMUL m32 [0208h]; FSTP m64 [0218h];
    // FST m64 [0220h]; FCHS; FSTP m64 [0228h]; FNCLEX;
    // FLD m64 [0218h]; FUCOMP ST(0); FNSTSW [0230h];
    // FLD m64 [0218h]; FLD m64 [0220h]; FCOMPP; FNSTSW [0232h]; INT 20h
    let code = [
        0xdb, 0xe3,
        0xdd, 0x06, 0x00, 0x02,
        0xd8, 0xc8,
        0xd9, 0x1e, 0x10, 0x02,
        0xd9, 0x06, 0x10, 0x02,
        0xd9, 0xc0,
        0xd8, 0x0e, 0x08, 0x02,
        0xdd, 0x1e, 0x18, 0x02,
        0xdd, 0x16, 0x20, 0x02,
        0xd9, 0xe0,
        0xdd, 0x1e, 0x28, 0x02,
        0xdb, 0xe2,
        0xdd, 0x06, 0x18, 0x02,
        0xdd, 0xe8,
        0xdd, 0x3e, 0x30, 0x02,
        0xdd, 0x06, 0x18, 0x02,
        0xdd, 0x06, 0x20, 0x02,
        0xde, 0xd9,
        0xdd, 0x3e, 0x32, 0x02,
        0xcd, 0x20,
    ];
    let mut p = dos::load(&code, "x87-masked-ia-qnan.com").unwrap();
    p.fpu = Fpu::present();
    let base = p.image.segments[3].base;
    // Huge finite double that overflows to +Inf when squared.
    p.ram.store(base + 0x200, MemWidth::Dword, 0x0000_0000).unwrap();
    p.ram.store(base + 0x204, MemWidth::Dword, 0x7fe0_0000).unwrap();
    // Binary32 +0.0.
    p.ram.store(base + 0x208, MemWidth::Dword, 0x0000_0000).unwrap();

    let result = dos::run(p, 48).unwrap();
    assert!(matches!(result.stop, dos::Stop::Exit(0)), "{:?}", result.stop);
    let ram = &result.loaded.ram;
    let q = |off: u32| {
        u64::from(ram.load(base + off, MemWidth::Dword).unwrap())
            | (u64::from(ram.load(base + off + 4, MemWidth::Dword).unwrap()) << 32)
    };
    assert_eq!(ram.load(base + 0x210, MemWidth::Dword).unwrap(), 0x7f80_0000);
    assert_eq!(q(0x218), 0xfff8_0000_0000_0000);
    assert_eq!(q(0x220), 0x7ff0_0000_0000_0000);
    assert_eq!(q(0x228), 0xfff0_0000_0000_0000);
    let sw_fucomp = ram.load(base + 0x230, MemWidth::Word).unwrap();
    assert_eq!(sw_fucomp & 0x4501, 0x4500, "FUCOMP on QNaN must set C3|C2|C0 without IE: {sw_fucomp:04x}");
    let sw_fcompp = ram.load(base + 0x232, MemWidth::Word).unwrap();
    assert_eq!(sw_fcompp & 0x4701, 0x4501, "FCOMPP on QNaN must set C3|C2|C0|IE and clear C1: {sw_fcompp:04x}");
    assert_eq!(result.loaded.fpu.state().unwrap().tag_word(), 0xffff);
}

#[test]
fn present_80387_qnan_and_infinity_arithmetic_and_m80_roundtrip() {
    let p = dos::load(&[0x90], "x87-qnan-inf.com").unwrap();
    let base = p.image.segments[3].base;
    let pos_inf = Extended80::from_bits(1u64 << 63, 0x7fff);
    let neg_inf = Extended80::from_bits(1u64 << 63, 0xffff);
    let one = convert::from_i32(1);
    let neg_two = convert::from_i32(-2);
    let zero = Extended80::default();
    let neg_zero = Extended80::from_bits(0, 0x8000);
    let qnan = Extended80::from_bits(0xc000_0000_0000_0005, 0x7fff);

    // Masked 0/0, +Inf - +Inf, and +Inf / +Inf return real indefinite and set IE, clearing C1.
    for (op, a, b) in [
        (&[0xd8, 0xf1][..], zero, zero),
        (&[0xd8, 0xe1][..], pos_inf, pos_inf),
        (&[0xd8, 0xf1][..], pos_inf, pos_inf),
    ] {
        let mut fpu = PresentFpu::default();
        fpu.state.control = 0x037f;
        fpu.state.status = 0x0200;
        fpu.state.push(b).unwrap();
        fpu.state.push(a).unwrap();
        assert_eq!(fpu.execute(&instruction(op), &mut p.cpu.clone(), &mut p.ram.clone(), &p.image), Outcome::Completed);
        assert_eq!(fpu.state.st(0), Some(math::QNAN_INDEFINITE));
        assert_eq!(fpu.state.status & 0x0201, 0x0001);

        // Unmasked IM=0 with error_irq leaves stack untouched and signals error.
        let mut unmasked = PresentFpu { error_irq: true, ..Default::default() };
        unmasked.state.control = 0x037e;
        unmasked.state.push(b).unwrap();
        unmasked.state.push(a).unwrap();
        assert_eq!(unmasked.execute(&instruction(op), &mut p.cpu.clone(), &mut p.ram.clone(), &p.image), Outcome::ErrorSignalled);
        assert_eq!(unmasked.state.st(0), Some(a));
        assert_eq!(unmasked.state.st(1), Some(b));
        assert_eq!(unmasked.state.status & 0x8081, 0x8081);
    }

    // QNaN propagates through FADD and FMUL without setting IE.
    for op in [&[0xd8, 0xc1][..], &[0xd8, 0xc9][..]] {
        let mut fpu = PresentFpu::default();
        fpu.state.push(one).unwrap();
        fpu.state.push(qnan).unwrap();
        assert_eq!(fpu.execute(&instruction(op), &mut p.cpu.clone(), &mut p.ram.clone(), &p.image), Outcome::Completed);
        assert_eq!(fpu.state.st(0), Some(qnan));
        assert_eq!(fpu.state.status & 0x0001, 0);
    }

    // Valid infinity arithmetic including +Inf / 0 (no ZE).
    for (op, a, b, expected) in [
        (&[0xd8, 0xc1][..], pos_inf, one, pos_inf),
        (&[0xd8, 0xc9][..], pos_inf, neg_two, neg_inf),
        (&[0xd8, 0xf1][..], one, neg_inf, neg_zero),
        (&[0xd8, 0xf1][..], pos_inf, zero, pos_inf),
    ] {
        let mut fpu = PresentFpu::default();
        fpu.state.push(b).unwrap();
        fpu.state.push(a).unwrap();
        assert_eq!(fpu.execute(&instruction(op), &mut p.cpu.clone(), &mut p.ram.clone(), &p.image), Outcome::Completed);
        assert_eq!(fpu.state.st(0), Some(expected));
        assert_eq!(fpu.state.status & 0x0005, 0);
    }

    // FLD/FSTP m80 round-trips QNaN without exceptions.
    let mut ram = p.ram.clone();
    let mut fpu = PresentFpu::default();
    fpu.state.push(qnan).unwrap();
    assert_eq!(fpu.execute(&instruction(&[0xdb, 0x3e, 0x00, 0x02]), &mut p.cpu.clone(), &mut ram, &p.image), Outcome::Completed);
    assert_eq!(fpu.state.st(0), None);
    assert_eq!(fpu.execute(&instruction(&[0xdb, 0x2e, 0x00, 0x02]), &mut p.cpu.clone(), &mut ram, &p.image), Outcome::Completed);
    assert_eq!(fpu.state.st(0), Some(qnan));

    // FSTP m32/m64 with QNaN checks destination permissions before popping.
    for op in [&[0xd9, 0x1e, 0x00, 0x02][..], &[0xdd, 0x1e, 0x00, 0x02][..]] {
        let mut ram = p.ram.clone();
        ram.protect(base + 0x200, 8).unwrap();
        let mut fpu = PresentFpu::default();
        fpu.state.push(qnan).unwrap();
        assert_eq!(fpu.execute(&instruction(op), &mut p.cpu.clone(), &mut ram, &p.image), Outcome::MemoryFault);
        assert_eq!(fpu.state.st(0), Some(qnan));
    }

    // FSQRT(-1) masked produces real indefinite QNaN and sets IE, clearing C1.
    let mut fpu = PresentFpu::default();
    fpu.state.control = 0x037f;
    fpu.state.status = 0x0200;
    fpu.state.push(convert::from_i32(-1)).unwrap();
    assert_eq!(fpu.execute(&instruction(&[0xd9, 0xfa]), &mut p.cpu.clone(), &mut p.ram.clone(), &p.image), Outcome::Completed);
    assert_eq!(fpu.state.st(0), Some(math::QNAN_INDEFINITE));
    assert_eq!(fpu.state.status & 0x0201, 0x0001);
}

#[test]
fn i686_fcomi_fucomi_and_fcomip_fucomip_update_eflags_and_handle_nans() {
    let mut p = dos::load(&[0x90], "x87-fcomi.com").unwrap();
    p.image.cpu_model = crate::address::CpuModel::I686;
    let zero = Extended80::default();
    let neg_zero = Extended80::from_bits(0, 0x8000);
    let one = convert::from_i32(1);
    let two_63 = Extended80::from_bits(0x8000_0000_0000_0000, 0x403e); // exact 2^63
    let qnan = Extended80::from_bits(0xc000_0000_0000_0001, 0x7fff);
    let snan = Extended80::from_bits(0x8000_0000_0000_0001, 0x7fff);

    // Ordered comparisons across all four encodings: ST(0) <, ==, > ST(1),
    // including +0.0 == -0.0 and ST(0)=0, ST(1)=2^63.
    let forms = [
        (&[0xdb, 0xe9][..], false), // FUCOMI ST(0), ST(1)
        (&[0xdf, 0xe9][..], true),  // FUCOMIP ST(0), ST(1)
        (&[0xdb, 0xf1][..], false), // FCOMI ST(0), ST(1)
        (&[0xdf, 0xf1][..], true),  // FCOMIP ST(0), ST(1)
    ];
    for (op, pops) in forms {
        for (a, b, expected_arith) in [
            (zero, two_63, 0x0001u32), // < : CF=1, PF=0, ZF=0
            (two_63, zero, 0x0000u32), // > : CF=0, PF=0, ZF=0
            (one, one, 0x0040u32),     // ==: CF=0, PF=0, ZF=1
            (zero, neg_zero, 0x0040u32),
        ] {
            let mut fpu = PresentFpu::default();
            fpu.state.control = 0x027f;
            fpu.state.status = 0x3700; // sentinel C0..C3 bits must remain untouched
            fpu.state.push(b).unwrap();
            fpu.state.push(a).unwrap();
            let mut cpu = p.cpu.clone();
            // Set OF, SF, AF, DF, IF plus arbitrary ZF/PF/CF.
            cpu.eflags = 0x0000_0fd7;
            cpu.undefined_flags = 0x08d5;
            let outcome = fpu.execute(&instruction(op), &mut cpu, &mut p.ram.clone(), &p.image);
            assert_eq!(outcome, Outcome::Completed);
            // OF, SF, AF cleared; ZF/PF/CF set; DF (0x400) and IF (0x200) preserved.
            assert_eq!(cpu.eflags & 0x0ed5, 0x0600 | expected_arith, "op={op:02x?}");
            assert_eq!(cpu.undefined_flags & 0x08d5, 0);
            assert_eq!(fpu.state.status & 0x4701, 0x0700, "FPU condition codes must be untouched");
            if pops {
                assert_eq!(fpu.state.st(0), Some(b));
                assert_eq!(fpu.state.st(1), None);
            } else {
                assert_eq!(fpu.state.st(0), Some(a));
                assert_eq!(fpu.state.st(1), Some(b));
            }
        }
    }

    // Quiet NaN: FUCOMI/FUCOMIP set ZF|PF|CF with IE=0; FCOMI/FCOMIP set IE=1 when masked.
    for (op, unordered, pops) in [
        (&[0xdb, 0xe9][..], true, false),
        (&[0xdf, 0xe9][..], true, true),
        (&[0xdb, 0xf1][..], false, false),
        (&[0xdf, 0xf1][..], false, true),
    ] {
        let mut fpu = PresentFpu::default();
        fpu.state.control = 0x027f;
        fpu.state.push(qnan).unwrap();
        fpu.state.push(one).unwrap();
        let mut cpu = p.cpu.clone();
        cpu.eflags = 0x0000_0e92;
        assert_eq!(fpu.execute(&instruction(op), &mut cpu, &mut p.ram.clone(), &p.image), Outcome::Completed);
        assert_eq!(cpu.eflags & 0x0ed5, 0x0645, "unordered sets ZF|PF|CF and clears OF|SF|AF");
        assert_eq!(fpu.state.status & 0x0001, if unordered { 0 } else { 1 });
        assert_eq!(fpu.state.st(0), Some(if pops { qnan } else { one }));

        // Unmasked FCOMI/FCOMIP on QNaN signals #IA without changing EFLAGS or popping.
        if !unordered {
            let mut um = PresentFpu { error_irq: true, ..Default::default() };
            um.state.control = 0x027e;
            um.state.push(qnan).unwrap();
            um.state.push(one).unwrap();
            let mut cpu = p.cpu.clone();
            cpu.eflags = 0x0000_0202;
            assert_eq!(um.execute(&instruction(op), &mut cpu, &mut p.ram.clone(), &p.image), Outcome::ErrorSignalled);
            assert_eq!(cpu.eflags, 0x0000_0202);
            assert_eq!(um.state.st(0), Some(one));
            assert_eq!(um.state.status & 0x8081, 0x8081);
        }
    }

    // Signalling NaN: both FUCOMI and FCOMI set IE=1 when masked and signal #IA when unmasked.
    for (op, pops) in forms {
        let mut masked = PresentFpu::default();
        masked.state.control = 0x027f;
        masked.state.push(snan).unwrap();
        masked.state.push(one).unwrap();
        let mut cpu = p.cpu.clone();
        cpu.eflags = 0x0000_0200;
        assert_eq!(masked.execute(&instruction(op), &mut cpu, &mut p.ram.clone(), &p.image), Outcome::Completed);
        assert_eq!(cpu.eflags & 0x08d5, 0x0045);
        assert_eq!(masked.state.status & 0x0001, 1);
        assert_eq!(masked.state.st(0), Some(if pops { snan } else { one }));

        let mut um = PresentFpu { error_irq: true, ..Default::default() };
        um.state.control = 0x027e;
        um.state.push(snan).unwrap();
        um.state.push(one).unwrap();
        let mut cpu = p.cpu.clone();
        cpu.eflags = 0x0000_0202;
        assert_eq!(um.execute(&instruction(op), &mut cpu, &mut p.ram.clone(), &p.image), Outcome::ErrorSignalled);
        assert_eq!(cpu.eflags, 0x0000_0202);
        assert_eq!(um.state.st(0), Some(one));
        assert_eq!(um.state.status & 0x8081, 0x8081);
    }
}

#[test]
fn i686_fcmovcc_moves_conditionally_and_preserves_flags() {
    let mut p = dos::load(&[0x90], "x87-fcmov.com").unwrap();
    p.image.cpu_model = crate::address::CpuModel::I686;
    let a = convert::from_i32(7);
    let qnan = Extended80::from_bits(0xc000_0000_0000_0009, 0x7fff);

    let cases: &[([u8; 2], u32, bool)] = &[
        ([0xda, 0xc1], 0x0001, true),  // FCMOVB  with CF=1
        ([0xda, 0xc1], 0x0000, false), // FCMOVB  with CF=0
        ([0xda, 0xc9], 0x0040, true),  // FCMOVE  with ZF=1
        ([0xda, 0xc9], 0x0000, false), // FCMOVE  with ZF=0
        ([0xda, 0xd1], 0x0001, true),  // FCMOVBE with CF=1
        ([0xda, 0xd1], 0x0040, true),  // FCMOVBE with ZF=1
        ([0xda, 0xd1], 0x0000, false), // FCMOVBE with CF=0,ZF=0
        ([0xda, 0xd9], 0x0004, true),  // FCMOVU  with PF=1
        ([0xda, 0xd9], 0x0000, false), // FCMOVU  with PF=0
        ([0xdb, 0xc1], 0x0000, true),  // FCMOVNB with CF=0
        ([0xdb, 0xc1], 0x0001, false), // FCMOVNB with CF=1
        ([0xdb, 0xc9], 0x0000, true),  // FCMOVNE with ZF=0
        ([0xdb, 0xc9], 0x0040, false), // FCMOVNE with ZF=1
        ([0xdb, 0xd1], 0x0000, true),  // FCMOVNBE with CF=0,ZF=0
        ([0xdb, 0xd1], 0x0001, false), // FCMOVNBE with CF=1
        ([0xdb, 0xd1], 0x0040, false), // FCMOVNBE with ZF=1
        ([0xdb, 0xd9], 0x0000, true),  // FCMOVNU with PF=0
        ([0xdb, 0xd9], 0x0004, false), // FCMOVNU with PF=1
    ];
    for &(op, flags, taken) in cases {
        let mut fpu = PresentFpu::default();
        fpu.state.status = 0x1200;
        fpu.state.push(qnan).unwrap();
        fpu.state.push(a).unwrap();
        let mut cpu = p.cpu.clone();
        cpu.eflags = 0x0202 | flags;
        assert_eq!(fpu.execute(&instruction(&op), &mut cpu, &mut p.ram.clone(), &p.image), Outcome::Completed);
        assert_eq!(fpu.state.st(0), Some(if taken { qnan } else { a }), "op={op:02x?} flags={flags:04x}");
        assert_eq!(fpu.state.st(1), Some(qnan));
        assert_eq!(cpu.eflags, 0x0202 | flags);
        assert_eq!(fpu.state.status, 0x0200);
    }

    // Not-taken FCMOVB does not fault even when ST(1) is empty.
    let mut fpu = PresentFpu::default();
    fpu.state.push(a).unwrap();
    let mut cpu = p.cpu.clone();
    cpu.eflags = 0x0202;
    assert_eq!(fpu.execute(&instruction(&[0xda, 0xc1]), &mut cpu, &mut p.ram.clone(), &p.image), Outcome::Completed);
    assert_eq!(fpu.state.st(0), Some(a));
}

#[test]
fn i686_fucomi_and_fcmov_require_686_and_chain_in_blocks() {
    // Non-686 CPUs must raise #UD (vector 6) for FUCOMI and FCMOVB.
    for model in [
        crate::address::CpuModel::I386,
        crate::address::CpuModel::I486Dx,
        crate::address::CpuModel::I586,
    ] {
        for op in [&[0xdb, 0xe9][..], &[0xda, 0xc1][..]] {
            let mut p = dos::load(&[0x90], "x87-ud.com").unwrap();
            p.image.cpu_model = model;
            let mut fpu = PresentFpu::default();
            fpu.state.push(convert::from_i32(2)).unwrap();
            fpu.state.push(convert::from_i32(1)).unwrap();
            assert_eq!(
                fpu.execute(&instruction(op), &mut p.cpu.clone(), &mut p.ram.clone(), &p.image),
                Outcome::Fault(crate::flow::ExecError::Exception { eip: p.cpu.eip, vector: 6 }),
                "model={model:?} op={op:02x?}"
            );
        }
    }

    // Real-mode block vs interpreter lockstep: FLDZ; FLD1; FUCOMI ST(0),ST(1); JB taken; HLT
    // (1.0 > 0.0 -> JB not taken -> AL=1; then FLD1; FLDZ; FUCOMI; JB taken -> AL|=2).
    let code = [
        0xd9, 0xee,             // FLDZ (ST0=0)
        0xd9, 0xe8,             // FLD1 (ST0=1, ST1=0)
        0xdb, 0xe9,             // FUCOMI ST(0), ST(1) -> > (CF=0)
        0x72, 0x02,             // JB +2
        0xb0, 0x01,             // MOV AL, 1
        0xd9, 0xe8,             // FLD1 (ST0=1)
        0xd9, 0xee,             // FLDZ (ST0=0, ST1=1)
        0xdb, 0xe9,             // FUCOMI ST(0), ST(1) -> < (CF=1)
        0x72, 0x02,             // JB +2
        0xeb, 0x02,             // JMP +2 (past OR AL, 2)
        0x0c, 0x02,             // OR AL, 2
        0xd9, 0xc0,             // FLD ST(0) (0)
        0xdb, 0xe9,             // FUCOMI ST(0), ST(1) -> == (ZF=1)
        0x75, 0x02,             // JNE +2
        0x0c, 0x04,             // OR AL, 4
        0xcd, 0x20,             // INT 20h
    ];
    let mut interp = dos::load(&code, "fucomi-block.com").unwrap();
    interp.image.cpu_model = crate::address::CpuModel::I686;
    interp.fpu = Fpu::present();
    interp.blocks.mode = Some(crate::precompiled::Mode::Off);
    let mut blocked = interp.clone();
    blocked.blocks.mode = Some(crate::precompiled::Mode::On);
    let r_interp = dos::run(interp, 64).unwrap();
    let r_block = dos::run(blocked, 64).unwrap();
    assert!(matches!(r_interp.stop, dos::Stop::Exit(0)), "{:?}", r_interp.stop);
    assert!(matches!(r_block.stop, dos::Stop::Exit(0)), "{:?}", r_block.stop);
    assert_eq!(r_interp.loaded.cpu.regs[0] & 0xff, 7);
    assert_eq!(r_block.loaded.cpu.regs[0] & 0xff, 7);

    // 32-bit protected-mode block vs interpreter lockstep (ends with CLI; HLT).
    use crate::address::{SegmentAccess, SegmentCache};
    let mut pm_code = code.to_vec();
    let n = pm_code.len();
    pm_code[n - 2..].copy_from_slice(&[0xfa, 0xf4]);
    let mut pm = dos::load(&[0x90], "fucomi-pm32.com").unwrap();
    pm.image.cpu_model = crate::address::CpuModel::I686;
    pm.fpu = Fpu::present();
    pm.image.real_mode = false;
    pm.image.msw = 0x0001;
    let c32 = SegmentCache { base: 0, limit: u32::MAX, access: SegmentAccess::Code { readable: true, conforming: false, big: true, dpl: 0 } };
    let d32 = SegmentCache { base: 0, limit: u32::MAX, access: SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl: 0 } };
    pm.image.selectors = [0x10, 0x08, 0x10, 0x10, 0x10, 0x10];
    pm.selectors = pm.image.selectors;
    pm.image.segments = [d32, c32, d32, d32, d32, d32];
    pm.image.fetch_base = 0;
    pm.image.start = 0;
    pm.image.end = 0x20000;
    pm.ram.write_bytes(0x1000, &pm_code).unwrap();
    pm.cpu.eip = 0x1000;
    pm.cpu.regs[0] = 0;
    pm.blocks.mode = Some(crate::precompiled::Mode::Off);
    let mut pm_block = pm.clone();
    pm_block.blocks.mode = Some(crate::precompiled::Mode::On);
    let rp_interp = dos::run(pm, 64).unwrap();
    let rp_block = dos::run(pm_block, 64).unwrap();
    assert!(matches!(rp_interp.stop, dos::Stop::Monitor(_)), "{:?}", rp_interp.stop);
    assert!(matches!(rp_block.stop, dos::Stop::Monitor(_)), "{:?}", rp_block.stop);
    assert_eq!(rp_interp.loaded.cpu.regs[0] & 0xff, 7);
    assert_eq!(rp_block.loaded.cpu.regs[0] & 0xff, 7);
}
