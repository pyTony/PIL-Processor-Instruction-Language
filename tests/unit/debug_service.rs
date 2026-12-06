use super::*;
#[test]
fn service_keeps_guest_bytes_separate_and_preserves_cli_results(){
 let commands=b"demo hello\nrun256\nrun 256\nregs\nquit\n";let mut out=vec![];serve(&commands[..],&mut out,None).unwrap();let text=String::from_utf8(out).unwrap();let lines:Vec<_>=text.lines().collect();assert_eq!(lines.len(),6);assert!(lines[2].contains("\"ok\":false"));assert!(lines[3].contains("\"status\":\"halt\""));assert!(lines[3].contains("\"guest_output\":[72,101,108,108,111,44,32,119,111,114,108,100,33,10]"));assert!(!lines[3].contains("serial output:"));assert!(lines[4].contains("\"guest_output\":[]"));assert!(lines[5].contains("\"quit\":true"));
 let mut d=Debugger::new("hello").unwrap();d.run(256).unwrap();assert!(lines[4].contains(&quote(&d.command("regs").unwrap().0)));
}
#[test]
fn service_bounds_commands_and_does_not_mutate_on_rejection(){
 let mut d=Debugger::new("counter").unwrap();let old=d.cpu.clone();let mut view=0x100;
 for input in ["run 257","run 0","bench 10000","time 1000000","view 999999","dosprobe a.com","load a.bin"]{assert!(command(&mut d,input,&mut view).is_err());assert_eq!(d.cpu,old);}
 d.tx_events=vec![0;MAX_HISTORY];assert!(command(&mut d,"run",&mut view).is_err());assert!(command(&mut d,"step",&mut view).is_err());assert_eq!(d.cpu,old);command(&mut d,"reset",&mut view).unwrap();assert!(command(&mut d,"step",&mut view).is_ok());
 let mut out=vec![];serve(&vec![b'x';4097][..],&mut out,None).unwrap();let text=String::from_utf8(out).unwrap();assert_eq!(text.lines().count(),2);assert!(text.contains("\"quit\":true"));
}
#[test]
fn service_reports_input_wait_binary_zero_and_precise_stop(){
 let mut d=Debugger::new("echo").unwrap();let mut view=0x100;assert_eq!(command(&mut d,"run",&mut view).unwrap().2,"waiting_rx");assert_eq!(d.cpu.eip,0x200);command(&mut d,"serial rx 00",&mut view).unwrap();assert_eq!(command(&mut d,"run",&mut view).unwrap().2,"halt");assert_eq!(d.tx_events,[0]);assert_eq!(d.cpu.eip,0x202);
}
#[test]
fn json_text_is_lossless_for_control_characters_and_quoting(){
 assert_eq!(quote("a\"\\\n\r\t\0\u{1f}ä"),"\"a\\\"\\\\\\n\\r\\t\\u0000\\u001fä\"");
}
#[test]
fn dos_service_loads_com_larger_than_monitor_limit_steps_breaks_and_captures_stdout(){
 // Build a 5000-byte DOS .COM (> 3840-byte raw monitor limit):
 //   0100: B4 09       mov ah, 0x09
 //   0102: BA 0C 01    mov dx, 0x010C
 //   0105: CD 21       int 0x21
 //   0107: B8 00 4C    mov ax, 0x4C00
 //   010A: CD 21       int 0x21
 //   010C: "Hi!\r\n$"
 let mut com=vec![0xb4,0x09,0xba,0x0c,0x01,0xcd,0x21,0xb8,0x00,0x4c,0xcd,0x21];
 com.extend_from_slice(b"Hi!\r\n$");
 com.resize(5000,0x90);
 let dir=std::env::temp_dir().join(format!("pil_dos_dbg_{}",std::process::id()));
 std::fs::create_dir_all(&dir).unwrap();
 let path=dir.join("big.com");
 std::fs::write(&path,&com).unwrap();
 let commands=b"break 0x105\nrun 64\nstep\nrun 64\nquit\n";
 let mut out=vec![];
 serve_dos(&commands[..],&mut out,path.to_str().unwrap()).unwrap();
 let _=std::fs::remove_dir_all(&dir);
 let text=String::from_utf8(out).unwrap();
 let lines:Vec<_>=text.lines().collect();
 assert_eq!(lines.len(),6);
 assert!(lines[0].contains("\"ram_size\":"));
 assert!(lines[0].contains("\"eip\":256"));
 assert!(lines[2].contains("\"status\":\"breakpoint\""));
 assert!(lines[2].contains("\"eip\":261"));
 // After stepping INT 21h AH=09h at 0x105, stdout bytes "Hi!\r\n" appear in guest_output.
 assert!(lines[3].contains("\"guest_output\":[72,105,33,13,10]"));
 assert!(lines[4].contains("\"status\":\"halt\""));
 assert!(lines[5].contains("\"quit\":true"));
}
