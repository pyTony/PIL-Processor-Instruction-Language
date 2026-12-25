//! Original RTC fixtures: real CMOS I/O, execution cadence and IRQ8 delivery.
use super::*;

fn out(p:&mut Loaded,port:u16,value:u8){
    p.cpu.regs[0]=(p.cpu.regs[0]&!255)|u32::from(value);
    ports::transfer(p,0xe6,port,1).unwrap();
}
fn register(p:&mut Loaded,index:u8,value:u8){out(p,0x70,index);out(p,0x71,value);}
fn status_c(p:&mut Loaded)->u8{
    out(p,0x70,0x0c);ports::transfer(p,0xe4,0x71,1).unwrap();p.cpu.regs[0]as u8
}
fn machine()->Loaded{
    let mut code=vec![0x90;0x60];code[..2].copy_from_slice(&[0xeb,0xfe]);
    // Count interrupts; read C twice; EOI both PICs; IRET.
    let handler=[0xfe,0x06,0x00,0x02,0xb0,0x0c,0xe6,0x70,0xe4,0x71,
        0xa2,0x01,0x02,0xe4,0x71,0xa2,0x02,0x02,0xb0,0x20,0xe6,0xa0,0xe6,0x20,0xcf];
    code[0x20..0x20+handler.len()].copy_from_slice(&handler);
    let mut p=load(&code,"rtc-fixture.com").unwrap();
    p.ram.store(0x70*4,MemWidth::Dword,u32::from(PSP)<<16|0x120).unwrap();
    register(&mut p,0x0a,0x2d);register(&mut p,0x0b,0x42);
    p.cpu.eflags=0x202;p
}
fn byte(p:&Loaded,offset:u32)->u32{p.ram.load(u32::from(PSP)*16+offset,MemWidth::Byte).unwrap()}
fn pending(p:&mut Loaded){
    p.rtc.tick(Some(0),&mut p.speaker.pic);
    p.rtc.tick(Some(149148),&mut p.speaker.pic);
    assert_eq!(p.rtc.status_c(),0xc0);
}

#[test]
fn rtc_cmos_status_c_clears_flags_and_unacknowledged_pic_request_while_preserving_isr(){
    let mut p=machine();pending(&mut p);
    p.cpu.regs[0]=0xaabb_cc00;
    assert_eq!(status_c(&mut p),0xc0);assert_eq!(p.cpu.regs[0],0xaabb_ccc0);
    // Dropping IRQF before INTA withdraws the unacknowledged slave IR0 request.
    assert_eq!(status_c(&mut p),0);assert!(!p.speaker.pic.slave_ready(0));
    // The next 8 Hz tick raises slave IR0 again; acknowledging moves it into ISR.
    p.rtc.tick(Some(298296),&mut p.speaker.pic);assert!(p.speaker.pic.slave_ready(0));
    p.speaker.pic.acknowledge_slave(0);
    // Reading C clears RTC flags without clearing the PIC's in-service bits.
    assert_eq!(status_c(&mut p),0xc0);assert_eq!(status_c(&mut p),0);
    for port in [0xa0,0x20]{p.speaker.pic.write(port,0x0b).unwrap();assert_ne!(p.speaker.pic.read(port),0);}
    for port in [0xa0,0x20]{p.speaker.pic.write(port,0x20).unwrap();}
    p.rtc.tick(Some(447444),&mut p.speaker.pic);assert!(p.speaker.pic.slave_ready(0));
}

#[test]
fn rtc_execution_polling_delivers_and_rearms_irq8_without_cmos_polling(){
    let r=run(machine(),66000).unwrap();assert_eq!(r.stop,Stop::Budget);
    assert_eq!(byte(&r.loaded,0x200),2);
    assert_eq!(byte(&r.loaded,0x201),0xc0);assert_eq!(byte(&r.loaded,0x202),0);
    assert_eq!(r.instructions.get("RTC IRQ8 to INT 70h"),Some(&2));
}

#[test]
fn rtc_pending_irq_obeys_masks_if_and_instruction_shadows(){
    for case in 0..5{
        let mut p=machine();pending(&mut p);
        match case{0=>p.cpu.eflags&=!0x200,1=>p.speaker.pic.write(0xa1,1).unwrap(),
            2=>p.speaker.pic.write(0x21,4).unwrap(),3=>p.image.sti_shadow=1,_=>p.image.ss_shadow=1}
        let r=run(p,1).unwrap();let mut p=r.loaded;
        assert_eq!(p.cpu.eip,0x100);assert_eq!(byte(&p,0x200),0);
        assert_eq!(p.rtc.status_c(),0xc0);
        p.cpu.eflags|=0x200;p.image.sti_shadow=0;p.image.ss_shadow=0;
        p.speaker.pic.write(0xa1,0).unwrap();p.speaker.pic.write(0x21,0).unwrap();
        let r=run(p,1).unwrap();assert_eq!(r.loaded.cpu.eip,0x120);
        assert_eq!(r.loaded.cpu.regs[4]&0xffff,0xfff8);
    }
}

#[test]
fn rtc_update_ended_irq_uses_the_same_delivery_path_and_wakes_halt(){
    let mut p=machine();register(&mut p,0x0a,0x20);register(&mut p,0x0b,0x12);
    p.rtc.tick(Some(0),&mut p.speaker.pic);p.rtc.tick(Some(1_193_182),&mut p.speaker.pic);
    assert_eq!(p.rtc.status_c(),0x90);p.halted=true;
    let r=run(p,30).unwrap();assert_eq!(r.stop,Stop::Budget);
    assert!(!r.loaded.halted);assert_eq!(byte(&r.loaded,0x200),1);
    assert_eq!(byte(&r.loaded,0x201),0x90);assert_eq!(byte(&r.loaded,0x202),0);
}

#[test]
fn rtc_enabled_hlt_sleeps_under_the_host_clock(){
    let mut p=machine();p.ram.write_bytes(u32::from(PSP)*16+0x100,&[0xf4]).unwrap();
    // Hold the divider so this test does not depend on host scheduling.
    register(&mut p,0x0a,0x6d);p.clock_offset=Some(0);
    let r=run(p,10).unwrap();assert_eq!(r.stop,Stop::WaitingForInput);
    assert!(r.loaded.halted);assert_eq!(r.loaded.cpu.eip,0x101);
}

#[test]
fn rtc_clocked_cmos_access_samples_due_events_without_running_guest_code(){
    let mut p=machine();p.clock_offset=Some(0);
    register(&mut p,0x0a,0x23); // 8192 Hz
    status_c(&mut p);
    std::thread::sleep(std::time::Duration::from_millis(2));
    assert_eq!(status_c(&mut p)&0xc0,0xc0);
    assert_eq!(p.rtc.status_c(),0);
}

#[test]
fn rtc_irq_delivery_fault_preserves_cpu_and_pic_request(){
    let mut p=machine();pending(&mut p);
    let before=p.cpu.clone();
    p.ram.protect(u32::from(PSP)*16+0xfff8,6).unwrap();
    let r=run(p,1).unwrap();assert!(matches!(r.stop,Stop::Service(_)),"{:?}",r.stop);
    assert_eq!(r.loaded.cpu,before);assert!(r.loaded.speaker.pic.slave_ready(0));
    assert_eq!(r.loaded.rtc.status_c(),0xc0);
}

#[test]
fn setup_ram_stores_guest_writes_independently_of_machine_memory(){
    let mut p=machine();
    let before=p.ram.bytes().len();
    let post=(ports::cmos(&p,0x30).unwrap(),ports::cmos(&p,0x31).unwrap());
    let sum:u16=(0x10..=0x2d).map(|i|u16::from(ports::cmos(&p,i).unwrap())).sum();
    assert_eq!(sum.to_be_bytes(),[ports::cmos(&p,0x2e).unwrap(),ports::cmos(&p,0x2f).unwrap()]);
    for (index,value) in [(0x17,42),(0x18,1),(0x2f,9),(0x3f,0x55)]{
        register(&mut p,index,value);ports::transfer(&mut p,0xe4,0x71,1).unwrap();
        assert_eq!(p.cpu.regs[0]as u8,value);
    }
    assert_eq!(p.ram.bytes().len(),before);
    assert_eq!(post,(ports::cmos(&p,0x30).unwrap(),ports::cmos(&p,0x31).unwrap()));
    assert_eq!(ports::cmos(&p,0x32).unwrap(),0x19);
    assert_eq!(ports::cmos(&p,0x17).unwrap(),42);
}
