use super::*;
#[test]
fn named_disk_profile_validates_names_and_modes(){
    let c=parse("boot_hd=test.img\ncow_session=test-1\ncow_copy=true\nseparate_terminal=true",Path::new("base")).unwrap();
    assert_eq!(c.cow_session.as_deref(),Some("test-1"));
    assert_eq!((c.cow_copy,c.separate_terminal),(Some(true),Some(true)));
    for bad in ["cow_session=../bad","cow_session=","cow_copy=true","cow_session=a\ncow=true",
        "cow_session=a\nload_state=saved.pilstate","cow=true\ncow_persist=true","separate_terminal=maybe"]{
        assert!(parse(bad,Path::new("base")).is_err(),"{bad}");
    }
}
#[test]
fn disk_set_config_paths_and_drive_conflicts(){
    let c=parse("diskset_a=media/install.lst\ndiskset_B=other.lst\nD=programs",Path::new("base")).unwrap();
    assert_eq!(c.disk_sets,vec![(b'A',PathBuf::from("base/media/install.lst")),(b'B',PathBuf::from("base/other.lst"))]);
    for text in ["diskset_c=set.lst","diskset_a=","diskset_a=x\ndiskset_A=y","A=disk.img\ndiskset_a=x","diskset_b=x\nB=disk.img"]{
        assert!(parse(text,Path::new("base")).is_err(),"{text}");
    }
}
#[test]
fn parses_drives_country_and_rejects_ambiguous_entries(){
    let c=parse("# drives\n#@program=images/FD14LITE.img::COMMAND.COM\n#@args=/K D:\\AUTOEXEC.BAT\nC=images/FD14LITE.img\nd: = drive D\ncountry=358\nheadless=true\nrust_graphics=true\nmouse=true\nfpu=80387\nshell=true\nengine=target/release/pil.exe\n",Path::new("base")).unwrap();
    assert_eq!(c.country,Some(358));
    assert_eq!(c.mouse,Some(true));
    assert_eq!(c.fpu,Some(true));
    assert_eq!(c.program,Some(format!("{}::COMMAND.COM",Path::new("base").join("images/FD14LITE.img").display())));
    assert_eq!(c.args.as_deref(),Some("/K D:\\AUTOEXEC.BAT"));
    assert_eq!(c.drives,vec![(b'C',PathBuf::from("base/images/FD14LITE.img")),(b'D',PathBuf::from("base/drive D"))]);
    for text in ["C=one\nc=two", "Z=ram", "country=999", "country=1\ncountry=358", "C=", "other=x", "headless=maybe", "fpu=8087", "#@program=a\n#@program=b", "#@args=a\n#@args=b", "own_programs=Z", "own_programs=DD", "own_programs=D\nown_programs=none"]{
        assert!(parse(text,Path::new("base")).is_err(),"{text}");
    }
}
#[test]
fn config_mounts_selects_c_and_updates_the_startup_environment(){
    use std::time::{SystemTime,UNIX_EPOCH};
    let root=std::env::temp_dir().join(format!("pil-config-{}-{}",std::process::id(),SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&root).unwrap();std::fs::create_dir(root.join("cdrive")).unwrap();std::fs::create_dir(root.join("ddrive")).unwrap();
    let path=root.join("pildos.conf");std::fs::write(&path,"C=cdrive\nD=ddrive\ncountry=358\n").unwrap();
    let mut p=dos::load(&dos::hello("com").unwrap(),"HELLO.COM").unwrap();
    assert_eq!(p.dos.drive.letter(),b'A');
    apply(&mut p,path.to_str(),None).unwrap();
    assert_eq!(p.dos.drive.letter(),b'C');assert_eq!(p.dos.country,358);
    let env=p.ram.load(u32::from(p.dos.psp)*16+0x2c,crate::memory::MemWidth::Word).unwrap()*16;
    let bytes=p.ram.bytes();let start=env as usize;
    assert!(bytes[start..].starts_with(b"COMSPEC=C:\\COMMAND.COM\0"));
    assert!(bytes[start..start+100].windows(12).any(|v|v==b"C:\\HELLO.COM"));
    let mut z=dos::load_with_drives(&dos::hello("com").unwrap(),"HELLO.COM",vec![dos::Source::Memory(dos::MemDir::default())],None).unwrap();
    apply(&mut z,path.to_str(),None).unwrap();
    let ze=z.ram.load(u32::from(z.dos.psp)*16+0x2c,crate::memory::MemWidth::Word).unwrap()as usize*16;
    assert!(z.ram.bytes()[ze..ze+100].windows(12).any(|v|v==b"C:\\HELLO.COM"));
    assert!(z.ram.bytes()[ze..ze+100].windows(9).any(|v|v==b"TEMP=Z:\\\0"));
    let mut q=dos::load(&dos::hello("com").unwrap(),"HELLO.COM").unwrap();
    apply(&mut q,path.to_str(),Some(b'C')).unwrap();assert_eq!(q.dos.drive.letter(),b'A');
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn starts_update_the_own_programs_drive_from_programs_dos(){
    use std::time::{SystemTime,UNIX_EPOCH};
    let root=std::env::temp_dir().join(format!("pil-own-config-{}-{}",std::process::id(),SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    let source=root.join("programs").join("dos");
    std::fs::create_dir_all(&source).unwrap();std::fs::create_dir(root.join("ddrive")).unwrap();std::fs::create_dir(root.join("edrive")).unwrap();
    std::fs::write(source.join("DEMO.COM"),b"demo").unwrap();
    assert_eq!(parse("own_programs=e:",&root).unwrap().own_programs,Some(Some(b'E')));
    assert_eq!(parse("own-programs=None",&root).unwrap().own_programs,Some(None));
    let path=root.join("pildos.conf");
    // Off: nothing is copied.
    std::fs::write(&path,"D=ddrive\nown_programs=none\n").unwrap();
    assert_eq!(refresh_own_programs(path.to_str()).unwrap(),None);
    assert!(!root.join("ddrive/PIL").exists());
    // Another drive, then the default D: as a session start does it.
    std::fs::write(&path,"D=ddrive\nE=edrive\nown_programs=E\n").unwrap();
    assert_eq!(refresh_own_programs(path.to_str()).unwrap().as_deref(),Some("E:\\PIL from programs/dos: added DEMO.COM."));
    assert!(root.join("edrive/PIL/DEMO.COM").is_file());
    assert!(!root.join("ddrive/PIL").exists());
    std::fs::write(&path,"D=ddrive\n").unwrap();
    let mut p=dos::load(&dos::hello("com").unwrap(),"HELLO.COM").unwrap();
    apply(&mut p,path.to_str(),None).unwrap();
    assert_eq!(std::fs::read(root.join("ddrive/PIL/DEMO.COM")).unwrap(),b"demo");
    // The folder is on PATH in the program's environment.
    let environment=|p:&dos::Loaded|{let env=p.ram.load(u32::from(p.dos.psp)*16+0x2c,crate::memory::MemWidth::Word).unwrap()*16;
        (0..256).map(|i|p.ram.load(env+i,crate::memory::MemWidth::Byte).unwrap() as u8).collect::<Vec<u8>>()};
    assert!(environment(&p).windows(12).any(|w|w==b"PATH=D:\\PIL\0"));
    // A legacy --mount for D: replaces the configured folder: left alone,
    // and with no D: mounted there is no PATH.
    std::fs::remove_dir_all(root.join("ddrive/PIL")).unwrap();
    let mut q=dos::load(&dos::hello("com").unwrap(),"HELLO.COM").unwrap();
    apply(&mut q,path.to_str(),Some(b'D')).unwrap();
    assert!(!root.join("ddrive/PIL").exists());
    assert!(!environment(&q).windows(5).any(|w|w==b"PATH="));
    std::fs::remove_dir_all(root).unwrap();
}
#[cfg(windows)]
#[test]
fn wsl_paths_convert_for_windows_targets(){
    assert_eq!(host_path("/mnt/c/fixtures/drive D"),PathBuf::from(r"C:\fixtures\drive D"));
}
#[test]
fn console_settings_and_offsets_follow_the_frontend_rules(){
    let c=parse("program=A.COM\nfpu=80387\nmouse=1\nansi=false\nutc-offset=5.5\nspeaker_volume=100\n",Path::new("base")).unwrap();
    assert_eq!((c.fpu,c.mouse,c.ansi,c.utc_offset),(Some(true),Some(true),Some(false),Some(19800)));
    assert_eq!(c.speaker_volume,Some(100));
    assert_eq!(parse("speaker-volume=0\nspeaker_volume=7\n",Path::new("base")).unwrap().speaker_volume,Some(7));
    assert_eq!(parse("mouse=1\n",Path::new("base")).unwrap().speaker_volume,None);
    for (text,seconds) in [("2",7200),("-5",-18000),("+02:00",7200),("-3:30",-12600),("14",50400),("-12",-43200),("0",0)]{
        assert_eq!(parse_offset(text),Ok(seconds),"{text}");
    }
    for text in ["","7200","15","-12:30","2:60","x","1e3","+"]{assert!(parse_offset(text).is_err(),"{text}");}
    for text in ["mouse=1\nmouse=0","utc_offset=99","speaker_volume=101","speaker-volume=x","fpu=none\nfpu=80387"]{
        assert!(parse(text,Path::new("base")).is_err(),"{text}");
    }
}
#[test]
fn the_editor_keeps_lines_spelling_and_line_ends(){
    use edit::Document;
    let text="\u{feff}; profile\r\n  #@Program = a.com\r\nD:=drive\r\n\r\nutc-offset=2";
    let mut d=Document::parse(text);
    assert_eq!(d.text(),text);
    assert_eq!(d.get("program").as_deref(),Some("a.com"));
    assert_eq!(d.get("d").as_deref(),Some("drive"));
    assert_eq!(d.get("utc_offset").as_deref(),Some("2"));
    d.set("program",Some("b.exe"));d.set("utc_offset",None);d.set("e",Some("e dir"));d.set("country",Some("358"));
    assert_eq!(d.text(),"\u{feff}; profile\r\n  #@Program = b.exe\r\nD:=drive\r\n\r\nE=e dir\r\ncountry=358\r\n");
    assert!(d.check(Path::new("base")).is_ok());
    assert_eq!(Document::parse("").text(),"");
    let mut empty=Document::parse("");empty.set("program",Some("x.com"));
    assert_eq!(empty.text(),"program=x.com\n");
}
#[test]
fn host_pointer_setting_parses_and_decides_when_to_hide(){
    assert_eq!(parse("mouse=1\n",Path::new("base")).unwrap().host_pointer,None);
    for (text,want) in [("auto",HostPointer::Auto),("Show",HostPointer::Show),(" HIDE ",HostPointer::Hide)]{
        assert_eq!(parse(&format!("host_pointer={text}\n"),Path::new("base")).unwrap().host_pointer,Some(want),"{text}");
    }
    assert_eq!(parse("host-pointer=hide\n",Path::new("base")).unwrap().host_pointer,Some(HostPointer::Hide));
    for text in ["host_pointer=","host_pointer=off","host_pointer=auto\nhost_pointer=show"]{
        assert!(parse(text,Path::new("base")).is_err(),"{text}");
    }
    assert_eq!(HostPointer::default(),HostPointer::Auto);
    // Auto follows the INT 33h cursor; show and hide ignore it.
    assert_eq!([false,true].map(|v|HostPointer::Auto.hides(v)),[false,true]);
    assert_eq!([false,true].map(|v|HostPointer::Show.hides(v)),[false,false]);
    assert_eq!([false,true].map(|v|HostPointer::Hide.hides(v)),[true,true]);
}
#[test]
fn forms_model_parses_exposes_console_settings_and_disables_runtime_forms_when_none(){
    use std::time::{SystemTime,UNIX_EPOCH};
    assert_eq!(parse("mouse=1\n",Path::new("base")).unwrap().forms_model,None);
    for (text,want) in [("full",FormsModel::Full),("Compact",FormsModel::Compact),(" NONE ",FormsModel::None)]{
        assert_eq!(parse(&format!("forms_model={text}\n"),Path::new("base")).unwrap().forms_model,Some(want),"{text}");
    }
    assert_eq!(parse("forms-model=compact\n",Path::new("base")).unwrap().forms_model,Some(FormsModel::Compact));
    for text in ["forms_model=","forms_model=minimal","forms_model=full\nforms_model=compact"]{
        assert!(parse(text,Path::new("base")).is_err(),"{text}");
    }
    let root=std::env::temp_dir().join(format!("pil-forms-config-{}-{}",std::process::id(),SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir_all(&root).unwrap();
    let path=root.join("pildos.conf");
    std::fs::write(&path,"forms-model=compact\n").unwrap();
    assert_eq!(console_settings(path.to_str()).unwrap().forms_model,Some(FormsModel::Compact));
    let mut p_compact=dos::load(&dos::hello("com").unwrap(),"HELLO.COM").unwrap();
    apply(&mut p_compact,path.to_str(),None).unwrap();
    assert_eq!(p_compact.blocks.mode,None);
    std::fs::write(&path,"forms_model=none\n").unwrap();
    assert_eq!(console_settings(path.to_str()).unwrap().forms_model,Some(FormsModel::None));
    let mut p_none=dos::load(&dos::hello("com").unwrap(),"HELLO.COM").unwrap();
    apply(&mut p_none,path.to_str(),None).unwrap();
    if std::env::var("PIL_PRECOMPILED").unwrap_or_default().is_empty(){
        assert_eq!(p_none.blocks.mode,Some(crate::precompiled::Mode::Off));
    }
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn ram_setting_parses_suffixes_and_rejects_invalid_sizes(){
    assert_eq!(parse("mouse=1\n",Path::new("base")).unwrap().ram_mb,None);
    for (text,want) in [("ram=64",64),("ram=32M",32),("ram_mb=128MB",128),("ram-mb= 1024 MiB ",1024),("ram=2m",2)]{
        assert_eq!(parse(text,Path::new("base")).unwrap().ram_mb,Some(want),"{text}");
    }
    for bad in ["ram=0","ram=1","ram=1025","ram=64K","ram=abc","ram=","ram=32\nram_mb=64"]{
        assert!(parse(bad,Path::new("base")).is_err(),"{bad}");
    }
}

#[test]
fn explicit_boot_configuration_uses_the_second_slot_and_honours_overrides(){
    let root=std::env::temp_dir().join(format!("pil-boot-config-{}",std::process::id()));
    std::fs::create_dir_all(root.join("shared")).unwrap();
    let config=root.join("boot.conf");
    std::fs::write(&config,"C=system.img\nD=shared\nE=other\ncpu=486dx\nram=32\n").unwrap();
    let defaults=console_settings(Some(config.to_str().unwrap())).unwrap();
    assert_eq!(defaults.ram_mb,Some(32));
    assert_eq!(defaults.boot_folder(None,0,true),Some(root.join("shared")));
    assert_eq!(defaults.boot_folder(None,0x80,false),Some(root.join("shared")));
    assert_eq!(defaults.boot_folder(None,0,false),None);
    assert_eq!(defaults.boot_folder(None,0x80,true),None);
    assert_eq!(defaults.boot_folder(Some("other".into()),0,true),Some("other".into()));
    std::fs::remove_file(config).unwrap();std::fs::remove_dir(root.join("shared")).unwrap();std::fs::remove_dir(root).unwrap();
}

#[test]
fn boot_profile_is_separate_from_dos_startup(){
    let profile=parse(include_str!("../../win95.conf"),Path::new("base")).unwrap();
    assert_eq!(profile.cpu,Some(crate::address::CpuModel::I686));
    assert_eq!(profile.mouse,Some(true));
    assert_eq!(profile.guest_keymap,Some(dos::guest_keymap::Keymap::Fi));
    assert_eq!(profile.host_pointer,Some(HostPointer::Auto));
    assert!(profile.program.is_none()&&profile.args.is_none());
    assert_eq!(profile.drives,vec![
        (b'D',Path::new("base").join("drive95")),
        (b'E',Path::new("base").join("images/FD14LITE.img")),
    ]);
    assert_eq!(profile.boot_hd.as_deref(),Path::new("base").join("images/win95-install-ready.img").to_str());
    assert_eq!(profile.cdrom.as_deref(),Path::new("base").join("images/Win95 OSR2.ISO").to_str());
    assert_eq!(profile.cow,None);
    assert_eq!(parse("boot_hd=test.img\ncow=true",Path::new("base")).unwrap().cow,Some(true));
    assert_eq!(parse("boot_hd=test.img\ncow_persist=true",Path::new("base")).unwrap().cow_persist,Some(true));
    assert_eq!(parse("boot_hd=test.img\ncow-persist=false",Path::new("base")).unwrap().cow_persist,Some(false));
    assert_eq!(parse("boot_hd=test.img\nnet=true",Path::new("base")).unwrap().net,Some(true));
    assert_eq!(parse("boot_hd=test.img\nnet=false",Path::new("base")).unwrap().net,Some(false));
    for bad in ["cow=invalid","cow=true\ncow=false","cow_persist=invalid","cow_persist=true\ncow-persist=false","net=invalid","net=true\nnet=false","boot-hd=","cdrom=","boot_hd=a\nboot-hd=b","cdrom=a\nCDROM=b",
        "program=x\nboot_hd=y","boot_hd=x\nargs=y","guest_keymap=invalid"]{
        assert!(parse(bad,Path::new("base")).is_err(),"{bad}");
    }
}

#[test]
fn general_pil_conf_provides_defaults_and_profile_overrides_win(){
    let root=std::env::temp_dir().join(format!("pil-general-conf-{}",std::process::id()));
    let _=std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("pil.conf"),
        "guest_keymap=fi\nmouse=true\nspeaker_volume=50\nhost_pointer=auto\ncountry=358\nforms_model=compact\nansi=true\nmhz=33\n",
    ).unwrap();
    let profile=root.join("guest.conf");
    std::fs::write(
        &profile,
        "boot_hd=disk.img\nspeaker_volume=25\ncpu=686\nansi=false\nmhz=max\n",
    ).unwrap();
    let settings=console_settings(Some(profile.to_str().unwrap())).unwrap();
    assert_eq!(settings.guest_keymap,Some(dos::guest_keymap::Keymap::Fi));
    assert!(settings.mouse);
    assert_eq!(settings.host_pointer,Some(HostPointer::Auto));
    assert_eq!(settings.forms_model,Some(FormsModel::Compact));
    assert_eq!(settings.speaker_volume,Some(25));
    assert!(!settings.ansi);
    assert_eq!(settings.cpu_khz,None);
    assert_eq!(settings.cpu,Some(crate::address::CpuModel::I686));
    assert_eq!(settings.boot_hd.as_deref(),root.join("disk.img").to_str());
    let _=std::fs::remove_dir_all(&root);
}

#[test]
fn general_pil_conf_rejects_guest_specific_keys(){
    for bad in [
        "boot_hd=disk.img",
        "cdrom=disc.iso",
        "load_state=disk.pilstate",
        "program=HELLO.COM",
        "args=/k",
        "cpu=686",
        "fpu=80387",
        "ram=256",
        "cow=true",
        "net=true",
        "#@shell=true",
        "own_programs=none",
        "load_state=image.pilstate",
        "own_programs=D",
        "D=driveD",
        "diskset_a=set.lst",
    ]{
        assert!(parse_settings(bad,Path::new("base"),true).is_err(),"expected reject for: {bad}");
    }
}

#[test]
fn load_state_config_parses_and_rejects_hardware_conflicts(){
    let root=std::env::temp_dir().join(format!("pil-loadstate-conf-{}",std::process::id()));
    let _=std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let profile=root.join("resume.conf");
    std::fs::write(&profile,"load_state=images/foo.pilstate\ncow=true\n").unwrap();
    let settings=console_settings(Some(profile.to_str().unwrap())).unwrap();
    assert_eq!(settings.load_state.as_deref(),root.join("images/foo.pilstate").to_str());
    assert!(settings.cow);
    for bad in [
        "load_state=",
        "load_state=a.pilstate\nload_state=b.pilstate",
        "load_state=a.pilstate\ncpu=686",
        "load_state=a.pilstate\nfpu=80387",
        "load_state=a.pilstate\nram=256",
        "load_state=a.pilstate\nprogram=HELLO.COM",
        "load_state=a.pilstate\nargs=/k",
    ]{
        assert!(parse(bad,Path::new("base")).is_err(),"expected reject for: {bad}");
    }
    let _=std::fs::remove_dir_all(&root);
}
