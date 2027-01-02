use super::*;
use super::super::guest::ENTRY;
use super::super::address::{SegmentAccess,SegmentRegister};

#[test]
fn block_planning_gets_the_current_instruction_bytes(){
    let (image,_)=Image::load(&[0x40,0xf4]).unwrap();
    let mut ram=Ram::new(0x4000);
    let mut cache=DecodeCache::default();
    for enabled in [true,false]{
        cache.set_enabled(enabled);
        for (opcode,label) in [(0x40,"INC AX"),(0x41,"INC CX")]{
            ram.write_bytes(ENTRY,&[opcode,0xf4]).unwrap();
            for _ in 0..2{
                let (decoded,bytes)=cache.fetch_with_signature(&image,&ram,ENTRY).unwrap();
                assert_eq!(decoded.label,label);
                assert_eq!(&bytes[..decoded.length as usize],&[opcode]);
            }
        }
    }
}

#[test]
fn code_is_trusted_until_a_write_reaches_its_line_and_again_after_a_byte_check(){
    let (image,_)=Image::load(&[0x40,0xf4]).unwrap();let mut ram=Ram::new(0x4000);
    ram.write_bytes(ENTRY,&[0x40,0xf4]).unwrap();let mut cache=DecodeCache::default();
    let old=cache.fetch(&image,&ram,ENTRY).unwrap();
    let stamp=cache.entries[&ENTRY][0].code_stamp.unwrap();
    assert!(ram.code_unchanged(stamp,ENTRY,1));
    // Writes to another page, or to another 64-byte line of the same page
    // (data kept next to code), do not change the code's tag.
    ram.store(0x3000,super::super::MemWidth::Dword,42).unwrap();
    ram.store(ENTRY+0x40,super::super::MemWidth::Word,7).unwrap();
    assert!(ram.code_unchanged(stamp,ENTRY,1));
    assert!(Rc::ptr_eq(&old,&cache.fetch(&image,&ram,ENTRY).unwrap()));
    // A write to the same line that leaves the byte: compared, then trusted
    // again under a new stamp.
    ram.store(ENTRY+1,super::super::MemWidth::Byte,0xf4).unwrap();
    assert!(!ram.code_unchanged(stamp,ENTRY,1));
    assert!(Rc::ptr_eq(&old,&cache.fetch(&image,&ram,ENTRY).unwrap()));
    let stamp=cache.entries[&ENTRY][0].code_stamp.unwrap();
    assert!(ram.code_unchanged(stamp,ENTRY,1));
    // An aliased guest write is still an ordinary successful RAM write.
    ram.store(ENTRY,super::super::MemWidth::Byte,0x41).unwrap();
    assert!(!ram.code_unchanged(stamp,ENTRY,1));
    assert_eq!(cache.fetch(&image,&ram,ENTRY).unwrap().label,"INC CX");
    ram.write_bytes(ENTRY,&[0x42]).unwrap();
    assert_eq!(cache.fetch(&image,&ram,ENTRY).unwrap().label,"INC DX");
}

#[test]
fn code_watch_covers_cross_page_spans_a20_aliases_and_ram_identity(){
    let mut ram=Ram::new(0x110000);
    let cross=ram.watch_code(4095,2).unwrap();
    ram.store(4096,super::super::MemWidth::Byte,1).unwrap();
    assert!(!ram.code_unchanged(cross,4095,2));
    ram.set_a20_enabled(false);
    let alias=ram.watch_code(0x100100,1).unwrap();
    ram.store(0x100,super::super::MemWidth::Byte,0x90).unwrap();
    assert!(!ram.code_unchanged(alias,0x100100,1));
    let clean=ram.watch_code(0x4000,1).unwrap();
    assert!(!ram.clone().code_unchanged(clean,0x4000,1));
    let unrelated=Ram::new(0x110000);
    assert!(!unrelated.code_unchanged(clean,0x4000,1));
}

#[test]
fn paging_accessed_bit_writes_invalidate_watched_physical_code(){
    let mut ram=Ram::new(0x5000);
    ram.store(0x1000,super::super::MemWidth::Dword,0x2007).unwrap();
    ram.store(0x2000,super::super::MemWidth::Dword,0x3007).unwrap();
    let stamp=ram.watch_code(0x1000,4).unwrap();
    ram.set_paging(Some(super::super::memory::Paging{directory:0x1000,user:false,wp:false}));
    ram.load(0,super::super::MemWidth::Byte).unwrap();
    ram.set_paging(None); // settles the PDE/PTE accessed bits
    assert!(!ram.code_unchanged(stamp,0x1000,4));
}

#[test]
fn failed_code_write_keeps_protection_and_cache_validation(){
    let (image,mut ram)=Image::load(&[0x40]).unwrap();let mut cache=DecodeCache::default();
    cache.fetch(&image,&ram,ENTRY).unwrap();let stamp=cache.entries[&ENTRY][0].code_stamp.unwrap();
    ram.protect(ENTRY,1).unwrap();let before=ram.clone();
    assert!(ram.store(ENTRY,super::super::MemWidth::Byte,0x41).is_err());
    assert_eq!(ram,before);assert!(ram.code_unchanged(stamp,ENTRY,1));
}

#[test]
fn valid_instruction_reuses_the_same_decoded_program() {
    let (image,ram)=Image::load(&[0xb8,1,0,0xf4]).unwrap();let mut c=DecodeCache::default();
    let a=c.fetch(&image,&ram,ENTRY).unwrap();let b=c.fetch(&image,&ram,ENTRY).unwrap();
    assert!(Rc::ptr_eq(&a,&b));assert_eq!(c.stats(),Stats{hits:1,misses:1,..Stats::default()});
}
#[test]
fn a20_gate_changes_fetch_and_invalidates_cached_instruction(){
    let (mut image,_)=Image::load(&[0x90]).unwrap();let mut ram=Ram::new(0x110000);
    ram.write_bytes(0x100,&[0x90]).unwrap();ram.write_bytes(0x100100,&[0x40]).unwrap();
    image.segments[SegmentRegister::Cs.index()]=super::super::address::SegmentCache::real_mode(0xffff);image.system[0]=(0x100100,0x100101);
    let mut cache=DecodeCache::default();ram.set_a20_enabled(false);let low=cache.fetch(&image,&ram,0x110).unwrap();assert_eq!(low.label,"NOP");
    ram.set_a20_enabled(true);let high=cache.fetch(&image,&ram,0x110).unwrap();assert!(high.label.starts_with("INC"));assert_eq!(cache.stats().invalidations,1);
    ram.set_a20_enabled(false);assert_eq!(cache.fetch(&image,&ram,0x110).unwrap().label,"NOP");assert_eq!(cache.stats().invalidations,2);
}
#[test]
fn changed_bytes_redecode_immediates_lengths_and_unsupported_opcodes() {
    let (image,mut ram)=Image::load(&[0xb8,1,0,0xf4]).unwrap();let mut c=DecodeCache::default();
    let old=c.fetch(&image,&ram,ENTRY).unwrap();
    ram.write_bytes(ENTRY,&[0xb0,2]).unwrap();let new=c.fetch(&image,&ram,ENTRY).unwrap();
    assert!(!Rc::ptr_eq(&old,&new));assert_eq!(new.length,2);assert_eq!(c.stats().invalidations,1);
    ram.write_bytes(ENTRY,&[0x63]).unwrap();assert!(matches!(c.fetch(&image,&ram,ENTRY),Err(GuestError::Decode(_))));
    assert!(!c.entries.contains_key(&ENTRY));assert_eq!(c.stats().invalidations,2);
}
#[test]
fn changed_fetch_limits_permissions_and_image_extent_are_rechecked() {
    let (original,ram)=Image::load(&[0xb8,1,0,0xf4]).unwrap();
    for kind in 0..3 {
        let mut c=DecodeCache::default();c.fetch(&original,&ram,ENTRY).unwrap();let mut image=original.clone();
        match kind {
            0=>image.segments[SegmentRegister::Cs.index()].limit=ENTRY,
            1=>image.segments[SegmentRegister::Cs.index()].access=SegmentAccess::Unusable,
            _=>image.end=ENTRY+1,
        }
        assert_eq!(c.fetch(&image,&ram,ENTRY).unwrap_err(),image.decode(&ram,ENTRY).unwrap_err());
        assert_eq!(c.stats().hits,0);assert_eq!(c.stats().invalidations,1);
    }
}
#[test]
fn data_segment_context_changes_preserve_decoded_entry_and_use_live_segment() {
    use super::super::{Cpu, MemWidth, execute_machine};
    let (mut image, mut ram) = Image::load(&[0x8b, 0x07, 0xf4]).unwrap();
    ram.store(0x200, MemWidth::Word, 0x1122).unwrap();
    ram.store(0x500, MemWidth::Word, 0x3344).unwrap();
    let mut c = DecodeCache::default();
    let old = c.fetch(&image, &ram, ENTRY).unwrap();
    image.segments[SegmentRegister::Ds.index()].base = 0x500;
    let new = c.fetch(&image, &ram, ENTRY).unwrap();
    assert!(Rc::ptr_eq(&old, &new));
    assert_eq!(c.stats().invalidations, 0);
    let super::super::guest::Operation::Pil { program, dst, src, flow, address } = &new.operation else {
        panic!("memory operation");
    };
    let mut cpu = Cpu { eip: ENTRY, ..Cpu::default() };
    let mut machine = image.segment_state();
    machine.segments[SegmentRegister::Ds.index()].base = 0x200;
    execute_machine(program, &mut cpu, *dst, *src, *flow, &mut ram, *address, &mut machine).unwrap();
    assert_eq!(cpu.regs[0] & 0xffff, 0x1122);
    cpu.eip = ENTRY;
    machine.segments[SegmentRegister::Ds.index()].base = 0x500;
    execute_machine(program, &mut cpu, *dst, *src, *flow, &mut ram, *address, &mut machine).unwrap();
    assert_eq!(cpu.regs[0] & 0xffff, 0x3344);
}
#[test]
fn entry_capacity_is_bounded_and_evicts_incrementally_without_changing_decode() {
    const N: usize = 256;
    let (image, ram) = Image::load(&vec![0xf4; N + 1]).unwrap();
    let mut c = DecodeCache::with_capacity(N);
    for i in 0..N {
        assert_eq!(c.fetch(&image, &ram, ENTRY + i as u32).unwrap().length, 1);
    }
    let last_in_cap = c.fetch(&image, &ram, ENTRY + (N - 1) as u32).unwrap();
    assert_eq!(c.fetch(&image, &ram, ENTRY + N as u32).unwrap().length, 1);
    assert!(c.entries.len() <= N);
    assert!(c.entries.len() > 1);
    assert!(c.stats().evictions >= 1);
    assert_eq!(c.stats().misses, (N + 1) as u64);
    assert!(Rc::ptr_eq(&last_in_cap, &c.fetch(&image, &ram, ENTRY + (N - 1) as u32).unwrap()));
    assert!(DecodeCache::default().summary().contains(&format!("entries=0/{CAPACITY}")));
}
#[test]
fn data_writes_and_readonly_code_keep_valid_cached_programs() {
    let (image,mut ram)=Image::load(&[0xb8,1,0,0xf4]).unwrap();let mut c=DecodeCache::default();
    let first=c.fetch(&image,&ram,ENTRY).unwrap();ram.write_bytes(0x500,&[42]).unwrap();ram.protect(ENTRY,3).unwrap();
    let second=c.fetch(&image,&ram,ENTRY).unwrap();assert!(Rc::ptr_eq(&first,&second));assert_eq!(c.stats().invalidations,0);
}
#[test]
fn disabling_and_clearing_reset_entries_and_counters() {
    let (image,ram)=Image::load(&[0xf4]).unwrap();let mut c=DecodeCache::default();c.fetch(&image,&ram,ENTRY).unwrap();
    c.set_enabled(false);assert!(!c.enabled());assert!(c.entries.is_empty());
    let a=c.fetch(&image,&ram,ENTRY).unwrap();let b=c.fetch(&image,&ram,ENTRY).unwrap();assert!(!Rc::ptr_eq(&a,&b));assert_eq!(c.stats(),Stats::default());
    c.set_enabled(true);c.fetch(&image,&ram,ENTRY).unwrap();c.clear();assert!(c.enabled());assert!(c.entries.is_empty());assert_eq!(c.stats(),Stats::default());
}
#[test]
fn failed_decodes_are_not_stored_or_reused() {
    let (image,ram)=Image::load(&[0x63]).unwrap();let mut c=DecodeCache::default();
    for _ in 0..2 {assert!(c.fetch(&image,&ram,ENTRY).is_err());}
    assert!(c.entries.is_empty());assert_eq!(c.stats().misses,2);assert_eq!(c.stats().hits,0);
}

#[test]
fn executed_cs_write_invalidates_an_already_cached_instruction(){
 use super::super::{Cpu,execute_machine};
 use super::super::guest::Operation;
 let (mut image,mut ram)=Image::load(&[0x2e,0xc6,6,6,1,0x41,0x40,0xf4]).unwrap();let mut cache=DecodeCache::default();
 let old=cache.fetch(&image,&ram,0x106).unwrap();assert_eq!(old.label,"INC AX");
 let d=cache.fetch(&image,&ram,ENTRY).unwrap();let mut cpu=Cpu{eip:ENTRY,..Cpu::default()};let mut machine=image.segment_state();
 if let Operation::Pil{program,dst,src,flow,address}=&d.operation{execute_machine(program,&mut cpu,*dst,*src,*flow,&mut ram,*address,&mut machine).unwrap();}else{panic!()}
 image.set_segment_state(machine);let new=cache.fetch(&image,&ram,0x106).unwrap();assert_eq!(new.label,"INC CX");assert!(!Rc::ptr_eq(&old,&new));assert_eq!(cache.stats().invalidations,1);
}

#[test]
fn decoded_code_survives_page_faults_and_task_switches_but_not_a_new_code_segment(){
    // CR2 (a page fault), CR3 (another task's page tables), LDTR, TR and
    // the interrupt shadows are read when an instruction runs; the code
    // stamps check the bytes under the current page tables. Decoding
    // depends on CS, SS, the selectors and the mode.
    let (image,_)=Image::load(&[0x40,0xf4]).unwrap();let mut ram=Ram::new(0x4000);
    ram.write_bytes(ENTRY,&[0x40,0xf4]).unwrap();let mut cache=DecodeCache::default();
    let first=cache.fetch(&image,&ram,ENTRY).unwrap();
    let mut task=image.clone();
    task.controls=[0x1234_5000,0x0009_c000];
    task.ldt_tr[0].selector=0x28;task.ldt_tr[1].selector=0x30;
    task.sti_shadow=1;task.debug[5]=0x401;
    assert!(task.same_code_context(&image));
    assert!(Rc::ptr_eq(&first,&cache.fetch(&task,&ram,ENTRY).unwrap()));
    assert_eq!(cache.stats().misses,1);
    let mut other=image.clone();
    other.segments[SegmentRegister::Cs.index()].base+=0x10;other.selectors[1]+=1;
    assert!(!other.same_code_context(&image));
    let mut stack=image.clone();stack.selectors[SegmentRegister::Ss.index()]^=8;
    assert!(stack.same_code_context(&image));
    stack.segments[SegmentRegister::Ss.index()].access=SegmentAccess::Data{writable:true,expand_down:false,big:true,dpl:0};
    assert!(!stack.same_code_context(&image));
}

#[test]
fn selector_and_paged_context_changes_preserve_distinct_variants() {
    let (mut user_img, mut ram) = Image::load(&[0x40, 0xf4]).unwrap();
    ram.write_bytes(ENTRY, &[0x40, 0xf4]).unwrap();
    let mut cache = DecodeCache::default();
    user_img.real_mode = false;
    user_img.selectors[1] = 0x1b;
    user_img.segments[1].access = SegmentAccess::Code { readable: true, conforming: false, big: false, dpl: 3 };
    let first = cache.fetch(&user_img, &ram, ENTRY).unwrap();
    let mut kernel_img = user_img.clone();
    kernel_img.selectors[1] = 0x10;
    kernel_img.segments[1].access = SegmentAccess::Code { readable: true, conforming: false, big: false, dpl: 0 };
    let second = cache.fetch(&kernel_img, &ram, ENTRY).unwrap();
    assert!(!Rc::ptr_eq(&first, &second));
    assert_eq!(cache.stats().invalidations, 0);
    assert!(Rc::ptr_eq(&first, &cache.fetch(&user_img, &ram, ENTRY).unwrap()));
    assert!(Rc::ptr_eq(&second, &cache.fetch(&kernel_img, &ram, ENTRY).unwrap()));
    assert_eq!(cache.stats().misses, 2);
}

#[test]
fn multiple_protected_code_segments_sharing_ip_do_not_collide() {
    let mut ram = Ram::new(0x10000);
    ram.write_bytes(0x1100, &[0x40, 0xf4]).unwrap();
    ram.write_bytes(0x2100, &[0x41, 0xf4]).unwrap();
    let (mut seg1, _) = Image::load(&[0x40, 0xf4]).unwrap();
    seg1.real_mode = false;
    seg1.start = 0x1000;
    seg1.end = 0x3000;
    seg1.segments[1] = super::super::address::SegmentCache {
        base: 0x1000,
        limit: 0xffff,
        access: SegmentAccess::Code { readable: true, conforming: false, big: false, dpl: 0 },
    };
    seg1.selectors[1] = 0x0087;
    let mut seg2 = seg1.clone();
    seg2.segments[1].base = 0x2000;
    seg2.selectors[1] = 0x008f;

    let mut cache = DecodeCache::default();
    let a = cache.fetch(&seg1, &ram, 0x100).unwrap();
    let b = cache.fetch(&seg2, &ram, 0x100).unwrap();
    assert_eq!(a.label, "INC AX");
    assert_eq!(b.label, "INC CX");
    assert_eq!(cache.entries.len(), 2);
    assert_eq!(cache.stats().invalidations, 0);
    assert!(Rc::ptr_eq(&a, &cache.fetch(&seg1, &ram, 0x100).unwrap()));
    assert!(Rc::ptr_eq(&b, &cache.fetch(&seg2, &ram, 0x100).unwrap()));
    assert_eq!(cache.stats().misses, 2);
    assert_eq!(cache.stats().hits, 2);
}

#[test]
fn incremental_eviction_retains_recent_entries() {
    const N: usize = 8;
    let (image, ram) = Image::load(&[0x90; 16]).unwrap();
    let mut cache = DecodeCache::with_capacity(N);
    for i in 0..N as u32 {
        cache.fetch(&image, &ram, ENTRY + i).unwrap();
    }
    let recent: Vec<_> = (4..N as u32)
        .map(|i| cache.fetch(&image, &ram, ENTRY + i).unwrap())
        .collect();
    cache.fetch(&image, &ram, ENTRY + N as u32).unwrap();
    assert!(cache.entries.len() <= N);
    assert!(!cache.entries.contains_key(&ENTRY));
    for (offset, prev) in (4..N as u32).zip(recent) {
        let now = cache.fetch(&image, &ram, ENTRY + offset).unwrap();
        assert!(Rc::ptr_eq(&prev, &now));
    }
}

#[test]
fn paged_cr3_switches_preserve_distinct_physical_frame_entries() {
    use super::super::address::{SegmentAccess, SegmentCache};
    use super::super::memory::Paging;
    let mut ram = Ram::new(0x10000);
    // PD_A (0x1000) -> PT_A (0x2000) maps linear 0x4000 -> phys 0x5000 (INC EAX; HLT)
    // PD_B (0x3000) -> PT_B (0x6000) maps linear 0x4000 -> phys 0x7000 (INC ECX; HLT)
    ram.store(0x1000, crate::MemWidth::Dword, 0x2007).unwrap();
    ram.store(0x2010, crate::MemWidth::Dword, 0x5007).unwrap();
    ram.store(0x3000, crate::MemWidth::Dword, 0x6007).unwrap();
    ram.store(0x6010, crate::MemWidth::Dword, 0x7007).unwrap();
    ram.write_bytes(0x5000, &[0x40, 0xf4]).unwrap();
    ram.write_bytes(0x7000, &[0x41, 0xf4]).unwrap();
    let (mut image, _) = Image::load(&[0x90]).unwrap();
    image.real_mode = false;
    image.paging = true;
    image.cr0_hi = 0x8000;
    image.start = 0;
    image.end = 0x10000;
    let c32 = SegmentCache { base: 0, limit: u32::MAX, access: SegmentAccess::Code { readable: true, conforming: false, big: true, dpl: 0 } };
    image.segments[1] = c32;
    let mut cache = DecodeCache::default();

    image.controls[1] = 0x1000;
    ram.set_paging(Some(Paging { directory: 0x1000, user: false, wp: false }));
    let a = cache.fetch(&image, &ram, 0x4000).unwrap();
    assert_eq!(a.label, "INC EAX");

    image.controls[1] = 0x3000;
    ram.set_paging(Some(Paging { directory: 0x3000, user: false, wp: false }));
    let b = cache.fetch(&image, &ram, 0x4000).unwrap();
    assert_eq!(b.label, "INC ECX");
    assert_eq!(cache.stats().invalidations, 0);

    // Switching back to CR3_A hits without re-decoding or invalidating B.
    image.controls[1] = 0x1000;
    ram.set_paging(Some(Paging { directory: 0x1000, user: false, wp: false }));
    let a2 = cache.fetch(&image, &ram, 0x4000).unwrap();
    assert!(Rc::ptr_eq(&a, &a2));
    assert_eq!(cache.stats().misses, 2);
    assert_eq!(cache.stats().hits, 1);
    assert_eq!(cache.stats().invalidations, 0);

    // Modifying CR3_A's physical page invalidates A only.
    ram.physical(|r| r.write_bytes(0x5000, &[0x42, 0xf4]).unwrap());
    let a3 = cache.fetch(&image, &ram, 0x4000).unwrap();
    assert_eq!(a3.label, "INC EDX");
    image.controls[1] = 0x3000;
    ram.set_paging(Some(Paging { directory: 0x3000, user: false, wp: false }));
    assert!(Rc::ptr_eq(&b, &cache.fetch(&image, &ram, 0x4000).unwrap()));
}
