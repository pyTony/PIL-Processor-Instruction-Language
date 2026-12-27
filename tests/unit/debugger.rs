use super::*;
#[test]
fn counter_runs_to_harness_halt() {
    let mut d=Debugger::new("counter").unwrap();
    assert_eq!(d.run(100).unwrap(),(6,Stop::Halt(0x108)));
    assert_eq!(d.cpu.regs[0],0);assert_eq!(d.cpu.regs[3],1);
}
#[test]
fn breakpoint_stops_before_execution_and_continue_skips_it_once() {
    let mut d=Debugger::new("counter").unwrap();d.command("break 0x102").unwrap();
    assert_eq!(d.run(100).unwrap(),(1,Stop::Breakpoint(0x102)));assert_eq!(d.cpu.regs[0],2);
    assert_eq!(d.run(100).unwrap(),(2,Stop::Breakpoint(0x102)));assert_eq!(d.cpu.regs[0],1);
    assert_eq!(d.run(100).unwrap(),(2,Stop::Breakpoint(0x102)));assert_eq!(d.cpu.regs[0],0);
    assert_eq!(d.run(100).unwrap(),(1,Stop::Halt(0x108)));
}
#[test]
fn explicit_step_ignores_current_breakpoint() {
    let mut d=Debugger::new("counter").unwrap();d.command("break 0x100").unwrap();
    assert_eq!(d.run(100).unwrap(),(0,Stop::Breakpoint(0x100)));
    assert_eq!(d.step(),Stop::Advanced);assert_eq!(d.cpu.eip,0x102);
}
#[test]
fn budget_is_bounded_and_invalid_budget_preserves_stop_state() {
    let mut d=Debugger::new("counter").unwrap();d.command("break 0x100").unwrap();
    d.run(1).unwrap();let before=d.cpu.clone();let marker=d.stopped_at_break;
    assert!(d.run(0).is_err());assert!(d.run(MAX_RUN+1).is_err());
    assert_eq!(d.cpu,before);assert_eq!(d.stopped_at_break,marker);
    assert_eq!(d.run(1).unwrap(),(1,Stop::Budget(0x102)));
}
#[test]
fn echo_waits_for_rx_and_transmits_binary_zero() {
    let mut d=Debugger::new("echo").unwrap();let before=d.cpu.clone();
    assert_eq!(d.step(),Stop::WaitingRx(0x200));assert_eq!(d.cpu,before);
    d.command("serial rx 00").unwrap();
    assert_eq!(d.run(10).unwrap(),(2,Stop::Halt(0x202)));
    assert_eq!(d.serial.take_tx(),vec![0]);assert_eq!(d.cpu.eflags,before.eflags);
}
#[test]
fn tx_backpressure_retries_same_harness_operation() {
    let mut d=Debugger::new("echo").unwrap();d.serial=MockSerial::new(1,1);
    d.serial.try_write(99).unwrap();d.serial.inject_rx(&[65]).unwrap();
    assert_eq!(d.step(),Stop::Advanced);let before=d.cpu.clone();
    assert_eq!(d.step(),Stop::TxBlocked(0x201));assert_eq!(d.cpu,before);
    assert_eq!(d.serial.take_tx(),vec![99]);
    assert_eq!(d.step(),Stop::Advanced);assert_eq!(d.serial.take_tx(),vec![65]);
    assert_eq!(d.step(),Stop::Halt(0x202));assert!(d.serial.take_tx().is_empty());
}
#[test]
fn reset_clears_queues_and_preserves_breakpoints() {
    let mut d=Debugger::new("echo").unwrap();d.command("break 0x201").unwrap();
    d.command("serial rx 41").unwrap();d.run(10).unwrap();
    d.reset();assert_eq!(d.cpu,d.initial);assert_eq!(d.serial.lengths(),(0,0));
    assert!(d.breakpoints.contains(&0x201));assert_eq!(d.stopped_at_break,None);
}
#[test]
fn malformed_commands_and_rx_chunks_do_not_partially_apply() {
    let mut d=Debugger::new("counter").unwrap();let before=d.cpu.clone();
    for command in ["set nope 1","set eax 0x100000000","set eax -1","run 0",
                    "run 10001","break 0x999","serial rx 41 zz","serial rx",
                    "demo missing","step unexpected"] {
        assert!(d.command(command).is_err(),"{command}");
        assert_eq!(d.cpu,before);assert_eq!(d.serial.lengths(),(0,0));
    }
    d.serial=MockSerial::new(1,1);
    assert!(d.command("serial rx 41 42").is_err());assert_eq!(d.serial.lengths(),(0,0));
}
#[test]
fn register_and_flag_inspection_preserves_concrete_undefined_bits() {
    let mut d=Debugger::new("counter").unwrap();d.command("set EAX 0x12345678").unwrap();
    assert!(d.command("regs").unwrap().0.contains("EAX=12345678"));
    d.cpu.eflags|=16;d.cpu.undefined_flags=16;
    assert!(d.command("flags").unwrap().0.contains("AF=1?"));
    d.command("set eflags 0x202").unwrap();assert_eq!(d.cpu.undefined_flags,0);
}
#[test]
fn scripted_repl_separates_console_and_guest_serial_data() {
    let input=b"demo echo\nrun\nserial rx 41\nrun\nserial tx\nserial status\nquit\n";
    let mut output=Vec::new();repl(&input[..],&mut output).unwrap();
    let text=String::from_utf8(output).unwrap();
    assert!(text.contains("RX empty"));assert!(text.contains("TX: 41"));
    assert!(text.contains("RX=0/256"));assert!(text.contains("bye"));
    let mut output=Vec::new();repl(&b""[..],&mut output).unwrap();
    assert!(String::from_utf8(output).unwrap().ends_with("pil> "));
}
#[test]
fn missing_predecoded_instruction_is_not_misreported_as_a_guest_page_fault() {
    let mut d=Debugger::new("counter").unwrap();d.command("set eip 0x999").unwrap();
    let before=d.cpu.clone();assert_eq!(d.step(),Stop::MissingInstruction(0x999));assert_eq!(d.cpu,before);
}
#[test]
fn guest_branch_fault_preserves_cpu_at_source_eip() {
    let mut d=Debugger::new("counter").unwrap();assert_eq!(d.step(),Stop::Advanced);
    if let Action::Cpu{context,..}=&mut d.instructions.get_mut(&0x102).unwrap().action {
        context.code_limit=0;
    } else {panic!("expected JNE");}
    let before=d.cpu.clone();
    assert_eq!(d.step(),Stop::Fault(ExecError::GeneralProtection{eip:0x102,error_code:0}));
    assert_eq!(d.cpu,before);
}
#[test]
fn invalid_demo_selection_retains_program_and_breakpoints() {
    let mut d=Debugger::new("counter").unwrap();d.command("break 0x100").unwrap();
    assert!(d.load_demo("missing").is_err());
    assert_eq!(d.demo,"counter");assert!(d.breakpoints.contains(&0x100));
    d.load_demo("echo").unwrap();assert_eq!(d.cpu.eip,0x200);assert!(d.breakpoints.is_empty());
}

#[test]
fn memory_demo_commits_store_then_loads_value() {
    let mut d=Debugger::new("memory").unwrap();
    assert_eq!(d.run(10).unwrap(),(2,Stop::Halt(0x304)));
    assert_eq!(d.cpu.regs[0],0x12345678);
    assert_eq!(d.command("mem 0x10 4").unwrap().0,"00000010: 78 56 34 12");
}
#[test]
fn debugger_poke_is_atomic_and_reset_restores_ram_permissions() {
    let mut d=Debugger::new("memory").unwrap();d.command("poke 0x10 aa bb cc dd").unwrap();
    d.command("protect 0x12 1").unwrap();let before=d.ram.clone();
    assert!(d.command("poke 0x10 00 00 00 00").is_err());assert_eq!(d.ram,before);
    assert!(d.command("poke 0x10 41 zz").is_err());assert_eq!(d.ram,before);
    assert!(d.command("mem 0xff 2").is_err());assert!(d.command("mem 0 257").is_err());
    d.reset();assert!(d.command("poke 0x10 01 02 03 04").is_ok());
    assert_eq!(d.command("mem 0x10 4").unwrap().0,"00000010: 01 02 03 04");
}
#[test]
fn protected_memory_demo_faults_at_store_without_changing_state() {
    let mut d=Debugger::new("memory").unwrap();d.command("protect 0x10 4").unwrap();
    let cpu=d.cpu.clone();let ram=d.ram.clone();
    assert_eq!(d.step(),Stop::Fault(ExecError::MemoryAccess{eip:0x300,address:0x10,bytes:4,write:true}));
    assert_eq!(d.cpu,cpu);assert_eq!(d.ram,ram);
}

#[test]
fn actual_guest_selftest_runs_through_decoder_and_pil_to_serial() {
    let mut d=Debugger::new("selftest").unwrap();let (_,stop)=d.run(1000).unwrap();
    assert!(matches!(stop,Stop::WaitingRx(_)),"{stop:?}");
    assert!(d.command("check").is_err());d.command("serial rx 41").unwrap();
    let text=d.command("run").unwrap().0;assert!(text.contains("serial output: 41 | A"));
    assert_eq!(d.cpu.regs[2]&0xffff,0x600d);assert!(d.command("check").unwrap().0.starts_with("PASS"));
    assert_eq!(d.command("serial tx").unwrap().0,"TX: 41");assert!(d.command("check").is_ok());
}
#[test]
fn executable_breakpoint_and_reset_restore_program_and_data() {
    let mut d=Debugger::new("selftest").unwrap();d.command("break 0x100").unwrap();
    assert_eq!(d.run(100).unwrap(),(0,Stop::Breakpoint(0x100)));assert_eq!(d.run(1).unwrap(),(1,Stop::Budget(0x103)));
    d.command("poke 0x100 63").unwrap();d.reset();assert_eq!(d.ram.load(0x100,super::super::memory::MemWidth::Byte),Ok(0xb8));
    assert_eq!(d.cpu.eip,0x100);assert!(d.breakpoints.contains(&0x100));
}
#[test]
fn corrupted_guest_check_reaches_failure_marker() {
    let mut d=Debugger::new("selftest").unwrap();d.command("poke 0x101 00 00").unwrap();
    let (_,stop)=d.run(1000).unwrap();assert!(matches!(stop,Stop::Halt(_)));assert_eq!(d.cpu.regs[2]&0xffff,0xdead);assert!(d.command("check").is_err());
}
#[test]
fn binary_decode_error_preserves_cpu_and_ram() {
    let mut d=Debugger::new("selftest").unwrap();d.command("poke 0x100 63").unwrap();let c=d.cpu.clone();let m=d.ram.clone();
    assert!(matches!(d.step(),Stop::Decode{eip:0x100,..}));assert_eq!(d.cpu,c);assert_eq!(d.ram,m);
    assert!(d.load_image(&[],"bad").is_err());assert_eq!(d.cpu,c);assert_eq!(d.ram,m);
}
#[test]
fn monitor_input_and_output_backpressure_retry_without_duplicate_output() {
    let mut d=Debugger::new("counter").unwrap();d.load_image(&[0xe4,0xe9,0xe6,0xe9,0xf4],"io").unwrap();
    d.serial=MockSerial::new(1,1);assert_eq!(d.step(),Stop::WaitingRx(0x100));d.serial.inject_rx(&[0]).unwrap();d.serial.try_write(99).unwrap();
    assert_eq!(d.step(),Stop::Advanced);let before=d.cpu.clone();assert_eq!(d.step(),Stop::TxBlocked(0x102));assert_eq!(d.cpu,before);assert!(d.tx_events.is_empty());
    d.serial.take_tx();let out=d.command("step").unwrap().0;assert!(out.contains("serial output: 00 | \\x00"));assert_eq!(d.tx_events,vec![0]);assert_eq!(d.serial.take_tx(),vec![0]);
}

#[test]
fn hello_guest_outputs_text_without_input() {
    let mut d=Debugger::new("hello").unwrap();
    assert_eq!(d.run(100).unwrap(),(28,Stop::Halt(0x138)));
    assert_eq!(d.serial.take_tx(),b"Hello, world!\n");
    assert_eq!(d.serial.lengths(),(0,0));assert_eq!(d.cpu.eflags,0x202);
    assert!(d.command("check").is_err());
}
#[test]
fn hello_reset_replays_console_output_and_standalone_image() {
    let mut d=Debugger::new("counter").unwrap();let bytes=super::super::guest::hello_bytes().unwrap();
    assert_eq!(bytes.len(),57);d.load_image(&bytes,"hello.bin").unwrap();
    let output=d.command("run").unwrap().0;assert!(output.contains("Hello, world!\\n"));
    d.reset();assert!(d.tx_events.is_empty());assert_eq!(d.serial.lengths(),(0,0));
    d.command("run").unwrap();assert_eq!(d.serial.take_tx(),b"Hello, world!\n");
}

#[test]
fn factorial_guest_computes_all_twelve_results_and_detects_corruption() {
    let mut d=Debugger::new("factorials").unwrap();assert!(d.command("check").is_err());
    assert_eq!(d.run(1000).unwrap(),(336,Stop::Halt(0x146)));
    assert!(d.command("check").unwrap().0.contains("12!=479001600"));
    assert_eq!(d.cpu.regs[0],479001600);assert!(d.tx_events.is_empty());
    d.command("poke 0x510 00").unwrap();assert!(d.command("check").is_err());
    d.reset();assert_eq!(d.run(1000).unwrap().0,336);assert!(d.command("check").is_ok());
}
#[test]
fn counted_loop_iterations_steps_and_flags_match_for_varied_counts() {
    for n in [1,2,17,257] {
        let mut d=Debugger::new("counter").unwrap();d.load_image(&super::super::guest::loop_bytes(n).unwrap(),"loop.bin").unwrap();
        assert_eq!(d.run(1000).unwrap(),(3*n as usize+3,Stop::Halt(0x11a)));
        assert_eq!(d.cpu.regs[0],n);assert_eq!(d.cpu.regs[1],0);assert!(d.command("check").is_ok());
        d.cpu.eflags|=1;assert!(d.command("check").is_err());
    }
}
#[test]
fn timed_run_honours_breakpoints_and_invalid_budget_preserves_continuation() {
    let mut d=Debugger::new("loop").unwrap();d.command("break 0x112").unwrap();
    let output=d.command("time 10000").unwrap().0;
    assert!(output.contains("3 completed steps; breakpoint"));let c=d.cpu.clone();let marker=d.stopped_at_break;
    for bad in ["time 0","time 1000001","time 0x10000000000000000"] {assert!(d.command(bad).is_err());assert_eq!(d.cpu,c);assert_eq!(d.stopped_at_break,marker);}
    let output=d.command("time 1").unwrap().0;assert!(output.contains("1 completed steps"));assert!(output.contains("elapsed="));assert_eq!(d.cpu.eip,0x115);
}
#[test]
fn timed_run_zero_steps_has_no_division_by_zero_or_state_change() {
    let mut d=Debugger::new("factorials").unwrap();d.run(1000).unwrap();let c=d.cpu.clone();let ram=d.ram.clone();
    let output=d.command("time 1").unwrap().0;assert!(output.contains("0 completed steps"));assert!(output.contains("rate unavailable"));assert_eq!(d.cpu,c);assert_eq!(d.ram,ram);
}
#[test]
fn large_run_batches_keep_exact_total_budget() {
    let mut d=Debugger::new("loop").unwrap();let (steps,stop)=d.run_large(10001).unwrap();
    assert_eq!(steps,10001);assert!(matches!(stop,Stop::Budget(_)));
    let (_,stop)=d.run_large(4).unwrap();assert!(matches!(stop,Stop::Budget(_)));
}
#[test]
#[ignore = "run with the performance checks"]
fn benchmark_is_repeatable_and_does_not_replace_debugger_state() {
    let mut d=Debugger::new("echo").unwrap();d.serial.inject_rx(&[65]).unwrap();d.command("break 0x201").unwrap();let c=d.cpu.clone();let ram=d.ram.clone();let serial=d.serial.clone();
    let output=d.command("bench 16 2").unwrap().0;
    assert!(output.contains("51 completed instructions/sample"));assert!(output.contains("2 measured samples, 1 excluded warmup"));assert!(output.contains("median="));
    assert_eq!(d.cpu,c);assert_eq!(d.ram,ram);assert_eq!(d.serial,serial);assert!(d.breakpoints.contains(&0x201));
}
#[test]
fn numeric_stress_verifies_every_fresh_run_and_rejects_invalid_counts() {
    assert!(factorial_stress(2).unwrap().contains("24 results verified; 672 completed instructions"));
    let mut d=Debugger::new("loop").unwrap();let c=d.cpu.clone();
    for command in ["bench 0","bench 100001","bench 16 0","bench 16 10","bench 4294967296","stress 0","stress 1001","stress 4294967296"] {
        assert!(d.command(command).is_err(),"{command}");assert_eq!(d.cpu,c);
    }
}

#[test]
fn cached_and_uncached_execution_match_at_every_instruction() {
    let images=vec![super::super::guest::selftest_bytes().unwrap(),super::super::guest::hello_bytes().unwrap(),super::super::guest::factorial_bytes().unwrap(),super::super::guest::loop_bytes(257).unwrap()];
    for bytes in images {
        let mut cached=Debugger::new("counter").unwrap();let mut plain=Debugger::new("counter").unwrap();
        cached.load_image(&bytes,"comparison").unwrap();plain.load_image(&bytes,"comparison").unwrap();plain.cache.set_enabled(false);
        cached.serial.inject_rx(&[65]).unwrap();plain.serial.inject_rx(&[65]).unwrap();let mut halted=false;
        for _ in 0..1000 {
            let a=cached.step();let b=plain.step();assert_eq!(a,b);assert_eq!(cached.cpu,plain.cpu);assert_eq!(cached.ram,plain.ram);assert_eq!(cached.serial,plain.serial);assert_eq!(cached.tx_events,plain.tx_events);
            if matches!(a,Stop::Halt(_)){halted=true;break;}assert_eq!(a,Stop::Advanced);
        }
        assert!(halted);assert!(cached.cache.stats().misses>0);assert_eq!(plain.cache.stats(),super::super::cache::Stats::default());
    }
}
#[test]
fn guest_store_invalidates_its_previously_cached_instruction() {
    // First MOV AL,1 is cached. A guest store replaces its immediate with 2,
    // then a taken JE returns to execute that instruction again.
    let bytes=[0xb0,1,0x66,0xbb,1,0,0,0,0xb0,2,0x88,0x07,0x38,0xc0,0x74,0xf0];
    let mut d=Debugger::new("counter").unwrap();d.load_image(&bytes,"self-modifying").unwrap();
    assert_eq!(d.step(),Stop::Advanced);assert_eq!(d.cpu.regs[0]&255,1);
    assert!(matches!(d.run(5).unwrap().1,Stop::Budget(0x100)));
    assert_eq!(d.step(),Stop::Advanced);assert_eq!(d.cpu.regs[0]&255,2);assert_eq!(d.cache.stats().invalidations,1);
}
#[test]
fn cached_store_recomputes_addresses_and_rechecks_ram_protection() {
    let mut d=Debugger::new("counter").unwrap();d.load_image(&[0x89,0x07,0xf4],"store").unwrap();d.cpu.regs[0]=0x1234;d.cpu.regs[3]=0x400;
    assert_eq!(d.step(),Stop::Advanced);assert_eq!(d.ram.load(0x500,super::super::memory::MemWidth::Word),Ok(0x1234));
    d.cpu.eip=0x100;d.cpu.regs[3]=0x500;d.ram.protect(0x600,2).unwrap();let cpu=d.cpu.clone();let ram=d.ram.clone();
    assert_eq!(d.step(),Stop::Fault(ExecError::MemoryAccess{eip:0x100,address:0x600,bytes:2,write:true}));
    assert_eq!(d.cpu,cpu);assert_eq!(d.ram,ram);assert_eq!(d.cache.stats().hits,1);
}
#[test]
fn cache_controls_and_reset_load_keep_the_requested_mode() {
    let mut d=Debugger::new("loop").unwrap();d.run(20).unwrap();assert!(d.cache.stats().hits>0);
    let stats=d.cache.stats();assert!(d.command("cache nonsense").is_err());assert_eq!(d.cache.stats(),stats);
    d.command("reset").unwrap();assert_eq!(d.cache.stats(),super::super::cache::Stats::default());assert!(d.cache.enabled());
    d.command("cache off").unwrap();d.run(20).unwrap();assert_eq!(d.cache.stats(),super::super::cache::Stats::default());
    d.command("demo hello").unwrap();assert!(!d.cache.enabled());d.command("cache on").unwrap();d.step();
    assert!(d.command("cache stats").unwrap().0.contains("misses=1"));d.command("cache clear").unwrap();assert!(d.command("cache").unwrap().0.contains(&format!("entries=0/{}",super::super::cache::CAPACITY)));
}
#[test]
fn patched_cached_opcode_reports_error_without_cpu_or_ram_mutation() {
    let mut d=Debugger::new("hello").unwrap();d.step();d.cpu.eip=0x100;d.command("poke 0x100 63").unwrap();let cpu=d.cpu.clone();let ram=d.ram.clone();
    assert!(matches!(d.step(),Stop::Decode{eip:0x100,..}));assert_eq!(d.cpu,cpu);assert_eq!(d.ram,ram);assert_eq!(d.cache.stats().invalidations,1);
}
#[test]
#[ignore = "run with the performance checks"]
fn benchmark_labels_and_counts_both_interpreter_modes() {
    let cached=benchmark_mode(16,2,true).unwrap();assert!(cached.contains("cache=on (cold per sample); last_sample_hits=45 misses=7 invalidations=0"));
    let plain=benchmark_mode(16,2,false).unwrap();assert!(plain.contains("cache=off (cold per sample); last_sample_hits=0 misses=0 invalidations=0"));
    let mut d=Debugger::new("hello").unwrap();d.command("cache off").unwrap();assert!(d.command("bench 2 1").unwrap().0.contains("cache=off"));
}
#[test]
fn full_65536_iteration_loop_passes_with_cache_reuse_and_batched_runs() {
    let mut d=Debugger::new("loop").unwrap();assert_eq!(d.run_large(250000).unwrap(),(196611,Stop::Halt(0x11a)));assert!(d.command("check").is_ok());
    assert_eq!(d.cache.stats(),super::super::cache::Stats{hits:196605,misses:7,invalidations:0,evictions:0});
}

#[test]
fn typed_dumps_show_little_endian_values_and_safe_ascii(){
    let mut d=Debugger::new("counter").unwrap();d.command("poke 0x10 41 42 20 7e 00 1b 7f ff").unwrap();
    for (command,values) in [("mem8 0x10 8","41 42 20 7e 00 1b 7f ff"),("mem16 0x10 4","4241 7e20 1b00 ff7f"),("mem32 0x10 2","7e204241 ff7f1b00")] {
        let out=d.command(command).unwrap().0;assert!(out.starts_with("00000010: "));assert!(out.contains(values),"{out}");assert!(out.ends_with("|AB ~....        |"),"{out}");assert!(!out.contains(char::from(27)));
    }
    let out=d.command("mem16 0x11 2").unwrap().0;assert!(out.contains("2042 007e"),"{out}");
}
#[test]
fn typed_dumps_default_to_sixteen_bytes_and_split_partial_rows(){
    let mut d=Debugger::new("counter").unwrap();d.command("poke 0 41 42 43 44 45 46 47 48 49 4a 4b 4c 4d 4e 4f 50 51 52").unwrap();
    for command in ["mem8 0","mem16 0","mem32 0"]{let out=d.command(command).unwrap().0;assert_eq!(out.lines().count(),1);assert!(out.ends_with("|ABCDEFGHIJKLMNOP|"));}
    let out=d.command("mem16 0 9").unwrap().0;let rows:Vec<_>=out.lines().collect();assert_eq!(rows.len(),2);assert!(rows[1].starts_with("00000010: 5251"));assert!(rows[1].ends_with("|QR              |"));
    // Legacy byte dump retains its exact existing syntax/output.
    assert_eq!(d.command("mem 0 2").unwrap().0,"00000000: 41 42");
}
#[test]
fn typed_decimal_dump_reads_factorials_as_unsigned_values(){
    let mut d=Debugger::new("factorials").unwrap();d.run(1000).unwrap();let out=d.command("mem32 0x500 12 dec").unwrap().0;
    let values:Vec<u32>=out.lines().flat_map(|line|line.split('|').next().unwrap().split_once(':').unwrap().1.split_whitespace()).map(|s|s.parse().unwrap()).collect();
    assert_eq!(values,super::super::guest::FACTORIALS);
    d.command("poke 0 ff ff ff ff").unwrap();assert!(d.command("mem32 0 1 dec").unwrap().0.contains("4294967295"));
    assert!(d.command("mem8 0 1 dec").unwrap().0.contains("255"));assert!(d.command("mem16 0 1 dec").unwrap().0.contains("65535"));
}
#[test]
fn typed_dump_rejects_invalid_ranges_and_does_not_mutate_debugger(){
    let mut d=Debugger::new("counter").unwrap();d.command("serial rx 41").unwrap();let cpu=d.cpu.clone();let ram=d.ram.clone();let queues=d.serial.snapshot();let cache=d.cache.stats();
    for command in ["mem8 0 0","mem16 0 257","mem32 254 1","mem32 0xffffffff 1","mem8 0x100000000 1","mem16 0 2 oct","mem8 0 1 hex extra","mem32 0 -1"]{assert!(d.command(command).is_err(),"{command}");}
    assert!(d.command("mem8 255 1").is_ok());assert!(d.command("mem16 254 1").is_ok());assert!(d.command("mem32 252 1").is_ok());
    assert_eq!(d.cpu,cpu);assert_eq!(d.ram,ram);assert_eq!(d.serial.snapshot(),queues);assert_eq!(d.cache.stats(),cache);
}

#[test]
fn factorial_listing_has_bytes_operands_targets_and_current_ip_without_execution(){
    let mut d=Debugger::new("factorials").unwrap();let cpu=d.cpu.clone();let ram=d.ram.clone();let cache=d.cache.stats();
    let default=d.command("list").unwrap().0;assert_eq!(default.lines().count(),16);
    let out=d.command("list 64").unwrap().0;assert_eq!(out.lines().count(),18);assert!(out.starts_with("* 00000100  66 be 01 00 00 00"));
    for text in ["MOV ESI,0x00000001","ADD EAX,EDX","JNE 0x00000130","JNE 0x00000124","MOV dword DS:[DI],EAX","HLT (monitor stop)"]{assert!(out.contains(text),"{text} missing: {out}");}
    assert_eq!(d.cpu,cpu);assert_eq!(d.ram,ram);assert_eq!(d.cache.stats(),cache);
    d.run(1000).unwrap();let out=d.command("list 0x100 64").unwrap().0;assert!(out.lines().last().unwrap().starts_with("* 00000146"));assert_eq!(d.command("list 64").unwrap().0.lines().count(),1);
}
#[test]
fn listing_validates_limits_and_uses_live_bytes_for_binary_and_predecoded_demos(){
    let mut d=Debugger::new("hello").unwrap();d.command("poke 0x101 5a").unwrap();let cpu=d.cpu.clone();let ram=d.ram.clone();
    let out=d.command("list 1").unwrap().0;assert!(out.contains("b0 5a"));assert!(out.contains("MOV AL,0x5a"));
    for command in ["list 0","list 257","list 0x100000000 1","list 0 1","list 0x100 0","list 0x100 16 extra"] {assert!(d.command(command).is_err(),"{command}");}
    assert_eq!(d.cpu,cpu);assert_eq!(d.ram,ram);
    d.command("poke 0x100 63").unwrap();let cpu=d.cpu.clone();let out=d.command("list 4").unwrap().0;assert_eq!(out.lines().count(),1);assert!(out.contains("Decode"));assert_eq!(d.cpu,cpu);
    d.command("demo counter").unwrap();assert_eq!(d.command("list 1").unwrap().0.lines().count(),1);assert!(d.command("list 0x100 4").is_ok());
}

#[test]
fn mandelbrot_debugger_demo_checks_pixels_after_tx_is_drained(){
    let mut d=Debugger::new("mandelbrot").unwrap();assert!(d.command("check").is_err());let(_,stop)=d.run_large(1000000).unwrap();assert!(matches!(stop,Stop::Halt(_)));assert_eq!(d.serial.take_tx().len(),64);assert!(d.command("check").unwrap().0.contains("all 64 serial pixels"));
}

#[test]
fn check_distinguishes_unsupported_demos_from_incomplete_checked_images(){
    for name in ["hello","counter","echo","memory"]{
        let mut d=Debugger::new(name).unwrap();let before=d.cpu.clone();let ram=d.ram.clone();let serial=d.serial.snapshot();
        let error=d.command("check").unwrap_err();
        assert_eq!(error,"no built-in check for this program; supported images: selftest, factorials, loop, mandelbrot, extensions");
        assert_eq!(d.cpu,before);assert_eq!(d.ram,ram);assert_eq!(d.serial.snapshot(),serial);
    }
    for name in ["selftest","factorials","loop","mandelbrot","extensions"]{
        let mut d=Debugger::new(name).unwrap();let error=d.command("check").unwrap_err();
        assert!(!error.contains("no built-in check"),"{name}: {error}");
    }
}

#[test]
fn extensions_demo_runs_lists_and_checks_new_instruction_forms(){
    let mut d=Debugger::new("extensions").unwrap();
    let listing=d.command("list 64").unwrap().0;
    for label in ["MOVZX EBX,AL","MOVSX ECX,AL","CBW","CWDE","CDQ","LEA SI,[BX+DI+0x5]","MOVSX DI,AX","MOVSX DI,DI","MOVZX DI,DI","MOVSX BP,word DS:[BX]"]{assert!(listing.contains(label),"missing {label}: {listing}");}
    assert!(d.command("check").is_err());
    let (done,stop)=d.run(1000).unwrap();assert_eq!(done,15);assert!(matches!(stop,Stop::Halt(_)));
    assert!(d.command("check").unwrap().0.starts_with("PASS: extensions"));
}

#[test]
fn isolated_dos_probe_preserves_current_debugger_even_on_import_error(){
    let mut d=Debugger::new("counter").unwrap();let old=d.cpu.clone();let ram=d.ram.clone();let demo=d.demo.clone();
    let(text,_)=d.command("dosprobe missing-dos-probe-test-file.com 100").unwrap();assert!(text.contains("IMPORT ERROR"));assert_eq!(d.cpu,old);assert_eq!(d.ram,ram);assert_eq!(d.demo,demo);
    assert!(d.command("dosprobe missing.com 0").is_err());assert_eq!(d.cpu,old);
}

#[test]
fn bounded_guest_file_loader_accepts_hex_and_rejects_oversized_inputs(){
    use std::time::{SystemTime,UNIX_EPOCH};
    let dir=std::env::temp_dir().join(format!("pil-load-{}-{}",std::process::id(),SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir_all(&dir).unwrap();
    let ok_hex=dir.join("ok.hex");std::fs::write(&ok_hex,"# comment\n0xb0 41 ; inline\nf4\n").unwrap();
    let mut d=Debugger::new("counter").unwrap();
    assert!(d.command(&format!("load {}",ok_hex.display())).unwrap().0.contains("loaded 3 guest bytes"));
    let big_bin=dir.join("big.bin");std::fs::write(&big_bin,vec![0x90;4096]).unwrap();
    let old_cpu=d.cpu.clone();
    assert!(d.command(&format!("load {}",big_bin.display())).is_err());
    assert_eq!(d.cpu,old_cpu);
    let big_hex=dir.join("big.hex");std::fs::write(&big_hex,"90 ".repeat(4000)).unwrap();
    assert!(d.command(&format!("load {}",big_hex.display())).is_err());
    assert_eq!(d.cpu,old_cpu);
    let huge_hex=dir.join("huge.hex");std::fs::write(&huge_hex,"#".repeat(70000)).unwrap();
    assert!(d.command(&format!("load {}",huge_hex.display())).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn memory_effect_tracks_affected_cell_width_bytes_and_characters(){
    let mut d=Debugger::new("memory").unwrap();
    let (acc,stage,raw)=d.active_memory_effect().unwrap();
    assert_eq!((acc.address,acc.bytes,acc.write,stage,raw),(0x10,4,true,"next_write",&[0,0,0,0][..]));
    assert_eq!(d.step(),Stop::Advanced);
    let (acc,stage,raw)=d.active_memory_effect().unwrap();
    assert_eq!((acc.address,acc.bytes,acc.write,stage,raw),(0x10,4,true,"written",&[0x78,0x56,0x34,0x12][..]));
    let summary=d.format_memory_effect().unwrap();
    assert!(summary.contains("[0x00000010..0x00000013] (4 bytes, written)"));
    assert!(summary.contains("Hex=0x12345678  Dec=305419896  Bytes=[78 56 34 12]  Chars (4): |xV4.| ('x' 'V' '4' '\\x12')"));
    assert_eq!(d.step(),Stop::Advanced);
    let (acc,stage,raw)=d.active_memory_effect().unwrap();
    assert_eq!((acc.address,acc.bytes,acc.write,stage,raw),(0x10,4,false,"read",&[0x78,0x56,0x34,0x12][..]));
    d.load_demo("extensions").unwrap();
    d.run(1000).unwrap();
    let ext_summary=d.format_memory_effect().unwrap();
    assert!(ext_summary.contains("[0x00000180..0x00000181] (2 bytes, read)"));
    assert!(ext_summary.contains("Hex=0xFF80  Dec=65408 (signed -128)  Bytes=[80 ff]  Chars (2): |..|"));
    d.load_demo("factorials").unwrap();
    d.run(1000).unwrap();
    let fact_summary=d.format_memory_effect().unwrap();
    assert!(fact_summary.contains("[0x0000052C..0x0000052F] (4 bytes, written)"));
    assert!(fact_summary.contains("Hex=0x1C8CFC00  Dec=479001600  Bytes=[00 fc 8c 1c]  Chars (4): |....|"));
}

#[test]
fn pilstep_traces_individual_tokens_and_retires_at_end(){
    let mut d=Debugger::new("counter").unwrap();
    assert!(d.current_pil().contains("PIL (0/"));
    assert!(d.current_pil().contains("> 00: v0 = read Dst 32"));
    let (msg1,stop1)=d.step_pil();
    assert_eq!(stop1,Stop::Advanced);
    assert!(msg1.contains("PIL step 1/"));
    assert_eq!(d.cpu.eip,0x100);
    assert_eq!(d.cpu.regs[0],3); // not yet committed before retire
    let pil1=d.current_pil();
    assert!(pil1.contains("✓ 00: v0 = read Dst 32"));
    assert!(pil1.contains("; v0 = 0x3 (3)"));
    assert!(pil1.contains("> 01: v1 = read Src 32"));
    for _ in 0..30 {
        let (msg,_)=d.step_pil();
        if msg.contains("retired instruction"){break;}
    }
    assert_eq!(d.cpu.eip,0x102);
    assert_eq!(d.cpu.regs[0],2);
}

#[test]
fn pilstep_fault_stops_at_failed_check_without_reporting_retirement(){
    let mut d=Debugger::new("counter").unwrap();
    // HLT above CPL 0 is #GP(0) at its require_ring0 check.
    d.load_image(&[0xf4],"faulting HLT").unwrap();
    d.image.as_mut().unwrap().real_mode=false;d.image.as_mut().unwrap().segments[1].access=crate::address::SegmentAccess::Code{readable:true,conforming:false,big:false,dpl:3};
    let before=d.cpu.clone();let ram=d.ram.clone();
    assert!(d.current_pil().contains("FAULT (CPL 0 required)"),"{}",d.current_pil());
    let (message,stop)=d.step_pil();
    assert_eq!(stop,Stop::Fault(ExecError::GeneralProtection{eip:0x100,error_code:0}));
    assert!(message.contains("execution stopped"));
    assert!(!message.contains("retired instruction"));
    assert_eq!(d.cpu,before);assert_eq!(d.ram,ram);
}

#[test]
fn edits_restart_partial_pil_trace(){
 let mut d=Debugger::new("hello").unwrap();
 d.step_pil();assert!(d.pil_cursor.is_some());
 d.command("set eax 7").unwrap();assert!(d.pil_cursor.is_none());
 d.step_pil();assert!(d.pil_cursor.is_some());
 d.command("poke 0x100 90").unwrap();assert!(d.pil_cursor.is_none());
}
