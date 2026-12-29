use super::*;
#[test]
fn cdrom_option_requires_one_image_and_a_boot_disk(){
    for (args,message) in [
        ("--cdrom","takes an ISO"),
        ("--cdrom --boot-hd disk.img","takes an ISO"),
        ("--cdrom one.iso --cdrom two.iso","only one"),
        ("--cdrom one.iso","needs --boot-hd"),
        ("--cow --cow-persist --boot-hd disk.img","either --cow"),
        ("--cow-persist","requires a booted guest"),
        ("--cow-persist --load-state vm.pilstate","cannot be combined with --load-state"),
    ]{
        let args:Vec<_>=args.split_whitespace().map(str::to_owned).collect();
        let err=cli(&args,false,"").unwrap_err();
        assert!(err.contains(message),"{err}");
    }
}
#[test]
fn timing_stops_at_exit_or_input_wait_and_bounds_busy_programs(){
    let mut exits=session(&[0xb8,7,0x4c,0xcd,0x21]);
    let (_,steps,boundary)=timed(&mut exits,100).unwrap();
    assert_eq!(boundary,"exit");assert!(steps>0);assert_eq!(exits.exit_code(),Some(7));
    let mut waits=session(&[0xb4,0,0xcd,0x16,0xcd,0x20]);
    assert_eq!(timed(&mut waits,100).unwrap().2,"waiting_input");
    let mut busy=session(&[0xeb,0xfe]);
    assert!(timed(&mut busy,17).unwrap_err().contains("17-step budget"));
    assert_eq!(busy.steps(),17);
}
fn session(bytes:&[u8])->Session{Session::new(dos::load(bytes,"FIXTURE.COM").unwrap())}
fn echo()->Session{session(&[0xb4,1,0xcd,0x21,0x3c,13,0x75,0xf8,0xb8,7,0x4c,0xcd,0x21])}
#[test]
fn typed_cp437_and_crlf_reach_dos_and_preserve_exit_status(){
    let mut s=echo();let mut output=Vec::new();
    assert_eq!(stream(&mut s,&mut io::Cursor::new("äbc\r\n"),&mut output).unwrap(),7);
    assert_eq!(output,"äbc\r".as_bytes());
    assert_eq!(&s.screen().unwrap().0[..6],&[0x84,7,b'b',7,b'c',7]);
    assert_eq!(line_keys("\r\n").unwrap().len(),1);
}
#[test]
fn eof_does_not_synthesize_enter(){
    let mut s=echo();
    assert!(stream(&mut s,&mut io::Cursor::new(""),&mut Vec::new()).unwrap_err().contains("EOF"));
    assert_eq!(s.status().0,"waiting_input");
    assert_eq!(s.machine().unwrap().cpu.eip,0x102);
}
#[test]
fn bounded_lines_and_unmappable_input_fail_explicitly(){
    for text in ["a".repeat(4097),"🙂\n".into()]{
        assert!(stream(&mut echo(),&mut io::Cursor::new(text),&mut Vec::new()).is_err());
    }
}
#[test]
fn a_full_bios_queue_retains_the_rest_of_the_host_line(){
    let mut s=echo();let text=format!("{}\n","a".repeat(80));let mut output=Vec::new();
    assert_eq!(stream(&mut s,&mut io::Cursor::new(text),&mut output).unwrap(),7);
    assert_eq!(output,[vec![b'a';80],vec![13]].concat());
}
#[test]
fn split_ansi_is_handled_by_the_existing_guest_driver(){
    let mut bytes=Vec::new();
    for b in b"\x1b[31mX"{bytes.extend_from_slice(&[0xb2,*b,0xb4,2,0xcd,0x21]);}
    bytes.extend_from_slice(&[0xb8,0,0x4c,0xcd,0x21]);
    let mut s=session(&bytes);s.command(0,"ansi on").unwrap();let mut output=Vec::new();
    stream(&mut s,&mut io::Cursor::new(""),&mut output).unwrap();
    assert_eq!(&s.screen().unwrap().0[..2],&[b'X',4]);
    assert_eq!(output,b"\\x1b[31mX");
}
#[test]
fn direct_video_memory_writes_stay_in_the_shared_screen(){
    let mut s=session(&[0xb8,0,0xb8,0x8e,0xc0,0x26,0xc7,6,0,0,0xdb,0x1e,0xb8,0,0x4c,0xcd,0x21]);
    let mut output=Vec::new();stream(&mut s,&mut io::Cursor::new(""),&mut output).unwrap();
    assert!(output.is_empty());assert_eq!(&s.screen().unwrap().0[..2],&[0xdb,0x1e]);
}
#[test]
fn backend_sessions_use_the_same_io_and_screen(){
    use std::{cell::Cell,rc::Rc};
    struct Backend(Rc<Cell<usize>>);
    impl dos::InstructionBackend for Backend{
        fn execute(&mut self,_:&crate::guest::Image,d:&Rc<crate::guest::Decoded>,cpu:&mut crate::Cpu,ram:&mut crate::Ram,m:&mut crate::address::SegmentState)->Option<Result<(),crate::flow::ExecError>>{
            if let crate::guest::Operation::Pil{program,dst,src,flow,address}=&d.operation{
                self.0.set(self.0.get()+1);
                return Some(crate::execute_machine(program,cpu,*dst,*src,*flow,ram,*address,m));
            }None
        }
    }
    let p=dos::load(&dos::hello("com").unwrap(),"FIXTURE.COM").unwrap();let count=Rc::new(Cell::new(0));
    let mut a=Session::new(p.clone());let mut b=Session::with_backend(p,Box::new(Backend(count.clone())));
    let(mut x,mut y)=(Vec::new(),Vec::new());
    assert_eq!(stream(&mut a,&mut io::Cursor::new(""),&mut x).unwrap(),stream(&mut b,&mut io::Cursor::new(""),&mut y).unwrap());
    assert!(count.get()>0);assert_eq!(x,y);assert_eq!(a.screen().unwrap(),b.screen().unwrap());
}
#[test]
fn transcript_never_operates_the_host_terminal(){
    assert_eq!(transcript(b"\x1b]title\x07\r\n\x84"),"\\x1b]title\\x07\r\nä");
}
#[test]
fn host_pointer_option_takes_only_its_three_values(){
    let args=|v:&str|vec!["--host-pointer".to_string(),v.to_string()];
    assert!(cli(&args("off"),false,"").unwrap_err().contains("auto, show or hide"));
    assert!(cli(&["--host-pointer".to_string()],false,"").unwrap_err().contains("missing"));
}
#[test]
fn speaker_volume_option_takes_0_to_100(){
    let args=|v:&str|vec!["--speaker-volume".to_string(),v.to_string()];
    for v in ["101","-1","x"]{assert!(cli(&args(v),false,"").unwrap_err().contains("0..100"),"{v}");}
    assert!(cli(&["--speaker-volume".to_string()],false,"").unwrap_err().contains("missing"));
}
#[test]
fn mhz_option_validates_range_and_accepts_max(){
    assert_eq!(crate::dos_config::parse_mhz("max").unwrap(),None);
    assert_eq!(crate::dos_config::parse_mhz("full").unwrap(),None);
    assert_eq!(crate::dos_config::parse_mhz("0").unwrap(),None);
    assert_eq!(crate::dos_config::parse_mhz("4.77").unwrap(),Some(4_770));
    assert_eq!(crate::dos_config::parse_mhz("33").unwrap(),Some(33_000));
    let args=|v:&str|vec!["--mhz".to_string(),v.to_string()];
    for v in ["0.05","-1","1001","fast"]{assert!(cli(&args(v),false,"").unwrap_err().contains("0.1..1000"),"{v}");}
    assert!(cli(&["--mhz".to_string()],false,"").unwrap_err().contains("--mhz"));
}
#[test]
fn ram_option_validates_bounds_and_missing_value(){
    let args=|v:&str|vec!["--ram".to_string(),v.to_string()];
    for v in ["0","1","2048","abc","64K"]{assert!(cli(&args(v),false,"").unwrap_err().contains("2..=1024 MiB"),"{v}");}
    assert!(cli(&["--ram".to_string()],false,"").unwrap_err().contains("missing"));
}

#[test]
fn explicit_profile_boots_relative_disk_and_accepts_media_overrides(){
    let dir=std::env::temp_dir().join(format!("pil-profile-{}",std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config=dir.join("machine.conf");
    let mut disk=vec![0;16*63*512];
    disk[..2].copy_from_slice(&[0xcd,0x18]); // BIOS boot failure proves we executed the sector
    disk[510..512].copy_from_slice(&[0x55,0xaa]);
    std::fs::write(dir.join("system.img"),disk).unwrap();
    let mut cd=vec![0;18*2048];
    cd[16*2048+1..16*2048+6].copy_from_slice(b"CD001");
    std::fs::write(dir.join("setup disc.iso"),cd).unwrap();
    let mut args=vec!["--plain".into(),"--config".into(),config.to_str().unwrap().to_owned()];
    std::fs::write(&config,"boot_hd=system.img\ncdrom=setup disc.iso\ncpu=686\nmouse=true\nguest_keymap=fi").unwrap();
    let err=cli(&args,false,"").unwrap_err();
    assert!(err.contains("INT 18h"),"{err}");
    std::fs::write(&config,"boot_hd=absent.img\ncdrom=absent.iso").unwrap();
    args.extend(["--boot-hd".into(),dir.join("system.img").to_str().unwrap().into(),
        "--cdrom".into(),dir.join("setup disc.iso").to_str().unwrap().into()]);
    let err=cli(&args,false,"").unwrap_err();
    assert!(err.contains("INT 18h"),"{err}");
    std::fs::remove_dir_all(dir).unwrap();
}
