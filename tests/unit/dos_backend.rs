use super::*;
use crate::host_io::Output;

#[test]
fn clocked_native_block_budget_stops_at_each_irq_poll_boundary() {
    #[derive(Default)]
    struct Observe(Vec<usize>);
    impl InstructionBackend for Observe {
        fn block(&mut self,_:&Image,_:&mut Cpu,_:&mut Ram,_:&mut crate::address::SegmentState,budget:usize,_chain:bool)->Option<(usize,Result<(),crate::ExecError>)>{
            self.0.push(budget);
            None
        }
        fn execute(&mut self,_:&Image,_:&std::rc::Rc<crate::guest::Decoded>,_:&mut Cpu,_:&mut Ram,_:&mut crate::address::SegmentState)->Option<Result<(),crate::ExecError>>{
            None
        }
    }
    // JMP short -2: an infinite loop in the guest, bounded by our step limit.
    let mut p=load(&[0xeb,0xfe],"SPIN.COM").unwrap();
    p.clock_offset=Some(0);
    let mut backend=Observe::default();
    let mut output=crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
    let result=run_with_backend(p,5000,&mut output,Some(&mut backend)).unwrap();
    assert_eq!(result.stop,Stop::Budget);
    assert_eq!(backend.0.len(),5000);
    assert_eq!(backend.0[0],4096);
    assert_eq!(backend.0[4095],1);
    assert_eq!(backend.0[4096],904);
    assert_eq!(backend.0[4999],1);

    // Without a host clock, polling stays on the exact 256-step boundary.
    let p_det=load(&[0xeb,0xfe],"SPIN.COM").unwrap();
    let mut backend_det=Observe::default();
    let mut output_det=crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
    let result_det=run_with_backend(p_det,600,&mut output_det,Some(&mut backend_det)).unwrap();
    assert_eq!(result_det.stop,Stop::Budget);
    assert_eq!(backend_det.0.len(),600);
    assert_eq!(backend_det.0[0],256);
    assert_eq!(backend_det.0[255],1);
    assert_eq!(backend_det.0[256],256);
    assert_eq!(backend_det.0[511],1);
    assert_eq!(backend_det.0[512],88);
    assert_eq!(backend_det.0[599],1);
}


#[test]
fn unsupported_native_sites_skip_hooks_and_preserve_lazy_interpreter_state(){
    struct Unavailable;
    impl InstructionBackend for Unavailable{
        fn may_block(&mut self,_:&Image,_:&Ram,_:u32)->bool{false}
        fn may_execute(&mut self,_:&Image,_:&Ram,_:u32)->bool{false}
        fn block(&mut self,_:&Image,_:&mut Cpu,_:&mut Ram,_:&mut crate::address::SegmentState,_:usize,_:bool)->Option<(usize,Result<(),crate::ExecError>)>{panic!("unavailable native block must not run")}
        fn execute(&mut self,_:&Image,_:&std::rc::Rc<crate::guest::Decoded>,_:&mut Cpu,_:&mut Ram,_:&mut crate::address::SegmentState)->Option<Result<(),crate::ExecError>>{panic!("unavailable native instruction must not run")}
    }
    let bytes=[0xb9,32,0,0xb8,0,0,0x83,0xc0,1,0xe2,0xfb,0xb8,0,0x4c,0xcd,0x21];
    let mut a=load(&bytes,"LAZY.COM").unwrap();let mut b=a.clone();let mut backend=Unavailable;
    for budget in [1,2,4,17,23].into_iter().cycle().take(40){
        let mut x=crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
        let mut y=crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
        let left=run_with_backend(a,budget,&mut x,None).unwrap();
        let right=run_with_backend(b,budget,&mut y,Some(&mut backend)).unwrap();
        assert_eq!(left.loaded.cpu,right.loaded.cpu);assert_eq!(left.loaded.image,right.loaded.image);
        assert_eq!(left.loaded.ram.bytes(),right.loaded.ram.bytes());assert_eq!(left.stop,right.stop);
        assert_eq!(left.completed,right.completed);assert_eq!(x.bytes(),y.bytes());
        if matches!(left.stop,Stop::Exit(0)){assert_eq!(left.loaded.cpu.regs[1],0);return;}
        a=left.loaded;b=right.loaded;
    }
    panic!("fixture did not exit")
}

// Independent handwritten Rust workload using Dine's actual VGA controller
// and memory-mapped latch operations. This is a comparison reference, not
// generated guest code; the caption and keyboard path remain in the DOS run.
#[test]
#[ignore = "long-running graphics and interpreter comparison"]
fn rust_mandelbrot_uses_dine_vga_and_matches_the_dos_program() {
    let bytes=include_bytes!("../../programs/dos/MANDVGA.COM");
    let mut p=load(bytes,"MANDVGA.COM").unwrap();
    let start=std::time::Instant::now();
    loop {
        let result=run(p,MAX_STEPS).unwrap();
        match result.stop {Stop::Budget=>p=result.loaded,Stop::WaitingForInput=>{p=result.loaded;break;},s=>panic!("DOS stop: {s:?}")}
    }
    let interpreter=start.elapsed();
    let mut direct=load(bytes,"MANDVGA.COM").unwrap();
    planar::set_mode(&mut direct,0x12,false).unwrap();
    planar::io(&mut direct,0x3ce,false,0x0205,true).unwrap();
    let start=std::time::Instant::now();
    for y in 0..480i32 { for x in 0..640i32 {
        let (cx,cy)=(-9216+21*x,-5040+21*y);
        let (mut zr,mut zi,mut color)=(0i32,0i32,0u8);
        for k in 0..30u8 {
            if zr<=-8192||zr>=8192||zi<=-8192||zi>=8192 {color=1+k%15;break;}
            let (a,b)=((zr*zr)>>12,(zi*zi)>>12);
            if a+b>16384 {color=1+k%15;break;}
            (zr,zi)=(a-b+cx,((zr*zi)>>12)*2+cy);
        }
        let mask=0x80u16>>(x%8);
        planar::io(&mut direct,0x3ce,false,(mask<<8)|8,true).unwrap();
        let a=0xa0000+(y as u32)*80+(x as u32)/8;
        direct.ram.load(a,MemWidth::Byte).unwrap();
        direct.ram.store(a,MemWidth::Byte,u32::from(color)).unwrap();
    }}
    let elapsed=start.elapsed();
    for n in 0..4 {
        assert_eq!(&direct.ram.planar().unwrap().plane(n)[..80*464],&p.ram.planar().unwrap().plane(n)[..80*464],"plane {n}");
    }
    println!("DOS interpreter: {interpreter:?}; direct Rust and Dine VGA: {elapsed:?}; 296960 pixels matched");
}

#[derive(Default)]
struct Misses(usize,usize);
impl InstructionBackend for Misses {
    fn execute(&mut self,_:&Image,decoded:&std::rc::Rc<super::super::guest::Decoded>,cpu:&mut Cpu,ram:&mut Ram,machine:&mut super::super::address::SegmentState)->Option<Result<(),super::super::flow::ExecError>> {
        self.0+=1;
        if self.0 % 2 == 0 {
            if let Operation::Pil{program,dst,src,flow,address}=&decoded.operation {
                self.1+=1;
                return Some(crate::execute_machine(program,cpu,*dst,*src,*flow,ram,*address,machine));
            }
        }
        None
    }
}

#[test]
fn backend_misses_preserve_interpreter_results_across_slices() {
    let mut left=load(&hello("com").unwrap(),"HELLO.COM").unwrap();
    let mut right=left.clone();
    let mut a=crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
    let mut b=crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
    let mut backend=Misses::default();
    for _ in 0..32 {
        let x=run_with_backend(left,1,&mut a,None).unwrap();
        let y=run_with_backend(right,1,&mut b,Some(&mut backend)).unwrap();
        assert_eq!(x.loaded.cpu,y.loaded.cpu);
        assert_eq!(x.loaded.image,y.loaded.image);
        assert_eq!(x.loaded.ram.bytes(),y.loaded.ram.bytes());
        assert_eq!(a.bytes(),b.bytes());
        assert_eq!(x.stop,y.stop);
        assert_eq!(x.completed,y.completed);
        assert_eq!(x.dos_calls,y.dos_calls);
        if matches!(x.stop,Stop::Exit(0)) { assert!(backend.0>backend.1 && backend.1>0); return; }
        assert_eq!(x.stop,Stop::Budget);
        left=x.loaded;right=y.loaded;
    }
    panic!("hello did not exit");
}

#[test]
fn session_retains_backend_across_frontend_slices() {
    use std::{cell::Cell,rc::Rc};
    struct Count(Rc<Cell<usize>>);
    impl InstructionBackend for Count {
        fn execute(&mut self,_:&Image,_:&std::rc::Rc<crate::guest::Decoded>,_:&mut Cpu,_:&mut Ram,_:&mut crate::address::SegmentState)->Option<Result<(),crate::flow::ExecError>> {
            self.0.set(self.0.get()+1);None
        }
    }
    let program=load(&hello("com").unwrap(),"HELLO.COM").unwrap();
    let count=Rc::new(Cell::new(0));
    let mut normal=session::Session::new(program.clone());
    let mut compiled=session::Session::with_backend(program,Box::new(Count(count.clone())));
    for _ in 0..6 {
        assert_eq!(normal.run(1).unwrap(),compiled.run(1).unwrap());
        assert_eq!(normal.loaded().unwrap().cpu,compiled.loaded().unwrap().cpu);
        assert_eq!(normal.screen().unwrap(),compiled.screen().unwrap());
    }
    assert!(count.get()>=3);
}

#[derive(Default)]
struct ForceInterpreter;
impl InstructionBackend for ForceInterpreter {
    fn may_block(&mut self,_:&Image,_:&Ram,_:u32)->bool{false}
    fn may_execute(&mut self,_:&Image,_:&Ram,_:u32)->bool{true}
    fn execute(&mut self,_:&Image,decoded:&std::rc::Rc<crate::guest::Decoded>,cpu:&mut Cpu,ram:&mut Ram,machine:&mut crate::address::SegmentState)->Option<Result<(),crate::flow::ExecError>>{
        if let Operation::Pil{program,dst,src,flow,address}=&decoded.operation {
            return Some(crate::execute_machine(program,cpu,*dst,*src,*flow,ram,*address,machine));
        }
        None
    }
}

#[test]
fn stores_stay_in_blocks_and_intra_block_smc_and_non_block_rewrites_match_interpreter() {
    // 1. Multi-instruction loop containing stores batches all stores into each iteration's single block.
    let loop_code = [
        0xb9, 0x08, 0x00,             // mov cx, 8
        0xb8, 0x01, 0x00,             // mov ax, 1
        0xa3, 0x00, 0x02,             // mov [0x0200], ax
        0x83, 0x06, 0x00, 0x02, 0x02, // add word ptr [0x0200], 2
        0x50,                         // push ax
        0x5b,                         // pop bx
        0x40,                         // inc ax
        0xe2, 0xf2,                   // loop -14 (back to 0x0106: mov [0x0200], ax)
        0xb8, 0x00, 0x4c,             // mov ax, 0x4c00
        0xcd, 0x21,                   // int 21h
    ];
    let left = load(&loop_code, "STOREBLK.COM").unwrap();
    let right = left.clone();
    let mut out_a = crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
    let mut out_b = crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
    let mut interp = ForceInterpreter;
    let res_blk = run_with_backend(left, 200, &mut out_a, None).unwrap();
    let res_int = run_with_backend(right, 200, &mut out_b, Some(&mut interp)).unwrap();
    assert_eq!(res_blk.stop, Stop::Exit(0));
    assert_eq!(res_blk.stop, res_int.stop);
    assert_eq!(res_blk.loaded.cpu, res_int.loaded.cpu);
    assert_eq!(res_blk.loaded.ram.bytes(), res_int.loaded.ram.bytes());
    // Setup + 8 loop iterations + exit should take far fewer block entries than retired instructions (~51).
    assert!(res_blk.loaded.blocks.blocks < (res_blk.completed as u64) / 2,
        "expected multi-instruction store batching, got blocks={} completed={}",
        res_blk.loaded.blocks.blocks, res_blk.completed);

    // 2. A store inside a block that modifies a later instruction already planned in the same block
    // triggers an immediate early exit so the overwritten instruction executes with the new bytes.
    let smc_code = [
        0x31, 0xc9,                   // 0100: xor cx, cx
        0x31, 0xc0,                   // 0102: xor ax, ax
        0xc6, 0x06, 0x0b, 0x01, 0x41, // 0104: mov byte ptr [0x010b], 0x41 (inc cx)
        0x90, 0x90,                   // 0109: nop; nop
        0x40,                         // 010b: inc ax (overwritten in-flight to inc cx!)
        0x89, 0xcb,                   // 010c: mov bx, cx
        0x89, 0xc2,                   // 010e: mov dx, ax
        0xb8, 0x00, 0x4c,             // 0110: mov ax, 0x4c00
        0xcd, 0x21,                   // 0113: int 21h
    ];
    let left = load(&smc_code, "SMCBLK.COM").unwrap();
    let right = left.clone();
    let mut out_a = crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
    let mut out_b = crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
    let res_blk = run_with_backend(left, 200, &mut out_a, None).unwrap();
    let res_int = run_with_backend(right, 200, &mut out_b, Some(&mut interp)).unwrap();
    assert_eq!(res_blk.stop, Stop::Exit(0));
    assert_eq!(res_blk.loaded.cpu.regs[3] & 0xffff, 1); // BX == CX == 1
    assert_eq!(res_blk.loaded.cpu.regs[2] & 0xffff, 0); // DX == AX == 0 (old inc ax never ran)
    assert_eq!(res_blk.loaded.cpu, res_int.loaded.cpu);

    // 3. Rewriting a previously cached non_block site (rep stosb) with ordinary instructions
    // invalidates the non_block entry and executes the new code cleanly.
    let mut nb_code = vec![0x90; 0x30];
    // 0100: xor ax, ax; xor cx, cx; call 0120; mov word [0120], 0x4040; mov byte [0122], 0xc3; call 0120; mov bx, ax; mov ax, 4c00h; int 21h
    let init = [
        0x31, 0xc0,                   // 0100: xor ax, ax
        0x31, 0xc9,                   // 0102: xor cx, cx
        0xe8, 0x19, 0x00,             // 0104: call 0x0120 (next ip 0x0107 + 0x19 = 0x0120)
        0xc7, 0x06, 0x20, 0x01, 0x40, 0x40, // 0107: mov word ptr [0x0120], 0x4040 (inc ax; inc ax)
        0xc6, 0x06, 0x22, 0x01, 0xc3, // 010d: mov byte ptr [0x0122], 0xc3 (ret)
        0xe8, 0x0b, 0x00,             // 0112: call 0x0120 (next ip 0x0115 + 0x0b = 0x0120)
        0x89, 0xc3,                   // 0115: mov bx, ax
        0xb8, 0x00, 0x4c,             // 0117: mov ax, 0x4c00
        0xcd, 0x21,                   // 011a: int 21h
    ];
    nb_code[..init.len()].copy_from_slice(&init);
    nb_code[0x20..0x23].copy_from_slice(&[0xf3, 0xaa, 0xc3]); // 0120: rep stosb; ret
    let left = load(&nb_code, "NONBLK.COM").unwrap();
    let right = left.clone();
    let mut out_a = crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
    let mut out_b = crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
    let res_blk = run_with_backend(left, 200, &mut out_a, None).unwrap();
    let res_int = run_with_backend(right, 200, &mut out_b, Some(&mut interp)).unwrap();
    assert_eq!(res_blk.stop, Stop::Exit(0));
    assert_eq!(res_blk.loaded.cpu.regs[3] & 0xffff, 2); // BX == 2
    assert_eq!(res_blk.loaded.cpu, res_int.loaded.cpu);
}
