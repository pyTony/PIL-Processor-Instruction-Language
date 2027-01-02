//! Startup and redirected I/O for the shared Rust DOS console.
//! Interactive drawing and BIOS key mapping belong to dos::host_console.
use crate::dos::{self,session::Session,host_console::{self,Key,Mods}};
use crate::dos::LoadedOps;
use std::{collections::VecDeque,io::{self,BufRead,Read,Write,IsTerminal}};

pub(crate) fn transcript(bytes:&[u8])->String{
    let mut out=String::new();
    for &b in bytes{
        if matches!(b,b'\r'|b'\n'|b'\t')||b>=32&&b!=127{out.push_str(&crate::dos_encoding::decode(&[b]));}
        else{use std::fmt::Write as _;let _=write!(out,"\\x{b:02x}");}
    }
    out
}
pub(crate) fn line_keys(line:&str)->Result<VecDeque<u16>,String>{
    let mut keys=VecDeque::new();let mut previous_cr=false;
    for c in line.chars(){
        if c=='\n'&&previous_cr{previous_cr=false;continue;}
        let key=match c{'\r'|'\n'=>Key::Enter,'\t'=>Key::Tab,'\u{8}'|'\u{7f}'=>Key::Backspace,'\u{1b}'=>Key::Escape,_=>Key::Char(c)};
        keys.push_back(host_console::bios_word(key,Mods::default()).ok_or_else(||format!("input character U+{:04X} is not a DOS key",c as u32))?);
        previous_cr=c=='\r';
    }
    Ok(keys)
}

/// No detached stdin reader: a library caller can unload Dine after return.
pub(crate) fn stream<R:BufRead,W:Write>(session:&mut Session,input:&mut R,output:&mut W)->Result<i32,String>{
    let mut pending=VecDeque::new();
    loop{
        while let Some(&word)=pending.front(){
            if session.key(word as u8,(word>>8)as u8)?{pending.pop_front();}else{break;}
        }
        let bytes=session.run(10_000)?;
        output.write_all(transcript(&bytes).as_bytes()).and_then(|_|output.flush()).map_err(|e|e.to_string())?;
        match session.status().0{
            "running"=>{},
            "waiting_input"=>if pending.is_empty(){
                let mut line=Vec::new();
                let n=(&mut *input).take(4097).read_until(b'\n',&mut line).map_err(|e|e.to_string())?;
                if n==0{return Err("DOS guest is waiting for input, but host stdin reached EOF".into());}
                if n>4096{return Err("host input line exceeds 4096 UTF-8 bytes".into());}
                pending=line_keys(std::str::from_utf8(&line).map_err(|e|e.to_string())?)?;
            },
            "exit"=>return Ok(exit_code(session).unwrap_or(0)),
            _=>return Err(format!("DOS stopped: {}",session.status().1)),
        }
    }
}
fn exit_code(session:&Session)->Option<i32>{
    session.exit_code().map(i32::from)
}
/// Execution-only timing: no host rendering or human input time is included.
#[cfg_attr(not(any(feature="dine-library",test)),allow(dead_code))]
pub(crate) fn timed(session:&mut Session,budget:usize)->Result<(std::time::Duration,usize,&'static str),String>{
    let start=std::time::Instant::now();let initial=session.steps();let mut remaining=budget;
    while remaining>0{
        let slice=remaining.min(1_000_000);
        session.run(slice)?;
        let status=session.status().0;
        match status{
            "exit"|"waiting_input"=>return Ok((start.elapsed(),session.steps()-initial,status)),
            "running"=>remaining-=slice,
            _=>return Err(format!("DOS timing stopped: {}",session.status().1)),
        }
    }
    Err(format!("DOS timing exceeded its {budget}-step budget before exit or input wait"))
}
pub(crate) fn run(session:&mut Session,options:&host_console::Options,plain:bool)->Result<i32,String>{
    run_mode(session,options,plain,options.window)
}
fn write_stdout_line(text:&str){
    let _=writeln!(io::stdout(),"{text}");
}
fn run_mode(session:&mut Session,options:&host_console::Options,plain:bool,explicit_window:bool)->Result<i32,String>{
    let mode=std::env::var("DINE_TEXT").unwrap_or_else(|_|"auto".into());
    let viewer=cfg!(any(unix,windows))&&mode=="viewer";
    if viewer&&(plain||explicit_window){
        return Err("DINE_TEXT=viewer requires the console without --window or --plain".into());
    }
    if !viewer&&!matches!(mode.as_str(),"auto"|"terminal"|"headless"){return Err("DINE_TEXT must be auto, terminal, headless or viewer".into());}
    let tty=io::stdin().is_terminal()&&io::stdout().is_terminal();
    if !plain&&mode=="terminal"&&!tty{return Err("DINE_TEXT=terminal requires terminal stdin and stdout".into());}
    if plain||mode=="headless"||!viewer&&!options.window&&!tty{
        host_console::configure(session,options)?;
        stream(session,&mut io::stdin().lock(),&mut io::stdout().lock())
    }else{
        // The window or alternate screen has closed: say how the program ended.
        write_stdout_line(&host_console::run(session,options,viewer)?);
        match session.status().0{"exit"=>Ok(exit_code(session).unwrap_or(0)),"running"|"waiting_input"=>Ok(0),_=>Err(format!("DOS stopped: {}",session.status().1))}
    }
}
pub(crate) fn cli(args:&[String],text_alias:bool,log_path:&str)->Result<i32,String>{
    with_runner_mode(args,text_alias,log_path,|session,options,plain,explicit_window|run_mode(session,options,plain,explicit_window))
}

/// Setup and the command line use the same profile resolution and machine lifecycle.
pub(crate) fn with_runner(args:&[String],text_alias:bool,log_path:&str,
    mut run:impl FnMut(&mut Session,&mut host_console::Options,bool)->Result<i32,String>
)->Result<i32,String>{
    with_runner_mode(args,text_alias,log_path,|session,options,plain,_|run(session,options,plain))
}
fn with_runner_mode(args:&[String],text_alias:bool,log_path:&str,
    mut run:impl FnMut(&mut Session,&mut host_console::Options,bool,bool)->Result<i32,String>
)->Result<i32,String>{
    let(mut config,mut mount,mut tail,mut fpu,mut cpu,mut ram_mb,mut program)=(None,None,None,None,None,None,None);
    let mut options=host_console::Options{window:cfg!(windows)&&!text_alias,mouse:false,ansi:false,country:None,utc_offset:None,host_pointer:Default::default(),speaker_volume:host_console::speaker::DEFAULT_VOLUME,rtc_year:None,guest_keymap:None,cpu_khz:None};
    let mut plain=false;
    let mut explicit_window=false;
    let mut net=false;
    let mut boot:Option<(String,u8)>=None;
    let mut cdrom=None;
    let mut hard_disk:Option<String>=None;
    let mut cow=false;
    let mut cow_persist=false;
    let mut cow_session=None;
    let mut cow_copy=false;
    let mut load_state:Option<std::path::PathBuf>=None;
    let mut force_load_state=false;
    let mut folder:Option<String>=None;
    let mut floppies:Vec<std::path::PathBuf>=Vec::new();
    let mut host_pointer=None;
    let mut speaker_volume=None;
    let mut cpu_khz:Option<Option<u32>>=None;
    let mut at=0;
    while at<args.len(){
        match args[at].as_str(){
            "--tty"|"--rust-graphics"=>{options.window=false;explicit_window=false;},"--window"=>{options.window=true;explicit_window=true;},"--plain"=>{plain=true;options.window=false;explicit_window=false;},
            "--ansi"=>options.ansi=true,"--mouse"=>options.mouse=true,"--net"=>net=true,
            "--host-pointer"=>{
                let value=args.get(at+1).ok_or("missing DOS console option value")?;
                host_pointer=Some(crate::dos_config::HostPointer::parse(value).ok_or("--host-pointer takes auto, show or hide")?);at+=1;
            },
            "--speaker-volume"=>{
                let value=args.get(at+1).ok_or("missing DOS console option value")?;
                speaker_volume=Some(value.parse::<u8>().ok().filter(|v|*v<=100).ok_or("--speaker-volume takes 0..100")?);at+=1;
            },
            "--mhz"=>{
                let value=args.get(at+1).ok_or("--mhz takes a number in MHz (0.1..1000) or max")?;
                cpu_khz=Some(crate::dos_config::parse_mhz(value)?);at+=1;
            },
            "--ram"=>{
                let value=args.get(at+1).ok_or("missing DOS console option value")?;
                ram_mb=Some(crate::bios::boot::parse_ram_mb(value)?);at+=1;
            },
            "--floppy"=>{floppies.push(std::path::PathBuf::from(args.get(at+1).ok_or("--floppy takes a diskette image")?));at+=1;},
            "--cdrom"=>{dos::cdrom_arg(&mut cdrom,args.get(at+1))?;at+=1;},
            "--hd-image"=>{hard_disk=Some(args.get(at+1).ok_or("--hd-image takes a fixed-disk image")?.clone());at+=1;},
            "--cow"=>cow=true,
            "--cow-persist"=>cow_persist=true,
            "--cow-session"=>{
                let name=args.get(at+1).ok_or("--cow-session takes a name")?;
                if !crate::dos_config::valid_session_name(name)||cow_session.replace(name.as_str()).is_some(){
                    return Err("Invalid or duplicate --cow-session name".into());
                }
                at+=1;
            },
            "--cow-copy"=>cow_copy=true,
            "--load-state"=>{
                let value=args.get(at+1).ok_or("--load-state takes a .pilstate file")?;
                if load_state.replace(std::path::PathBuf::from(value)).is_some(){return Err("duplicate --load-state".into());}at+=1;
            },
            "--force-load-state"=>force_load_state=true,
            "--hd-folder"=>{folder=Some(args.get(at+1).ok_or("--hd-folder takes a host folder")?.clone());at+=1;},
            "--rtc-year"=>{
                let value=args.get(at+1).ok_or("--rtc-year takes a year")?;
                options.rtc_year=Some(value.parse::<u32>().ok().filter(|y|(1980..=2099).contains(y)).ok_or("--rtc-year takes a year 1980..2099")?);at+=1;
            },
            "--guest-keymap"=>{
                let value=args.get(at+1).ok_or("--guest-keymap takes us, uk or fi")?;
                options.guest_keymap=Some(crate::dos::guest_keymap::Keymap::parse(value)?);at+=1;
            },
            "--boot"|"--boot-hd"=>{
                let value=args.get(at+1).ok_or("--boot takes a disk image")?;
                boot=Some((value.clone(),if args[at]=="--boot-hd"{0x80}else{0}));at+=1;
            },
            "--config"|"--mount"|"--args"|"--fpu"|"--cpu"|"--country"|"--utc-offset"=>{
                let value=args.get(at+1).ok_or("missing DOS console option value")?.as_str();
                match args[at].as_str(){"--config"=>config=Some(value),"--mount"=>mount=Some(value),"--args"=>tail=Some(value),"--fpu"=>fpu=Some(value),"--cpu"=>cpu=Some(value),"--country"=>options.country=Some(value.parse().map_err(|_|"invalid country")?),_=>options.utc_offset=Some(value.parse().map_err(|_|"invalid UTC offset")?)}at+=1;
            },
            flag if flag.starts_with('-')=>return Err(format!("unknown DOS console option: {flag}")),
            path=>if program.replace(path.to_string()).is_some(){return Err("only one DOS program is allowed".into());},
        }at+=1;
    }
    let defaults=crate::dos_config::console_settings(config)?;
    cow|=defaults.cow;
    let cow_session=cow_session.or(defaults.cow_session.as_deref());
    cow_copy|=defaults.cow_copy;
    if cow_copy&&cow_session.is_none(){return Err("--cow-copy requires --cow-session".into());}
    cow_persist|=defaults.cow_persist||cow_session.is_some();
    if cow && cow_persist{return Err("choose either --cow (discard on exit) or --cow-persist (persistent .pilcow journal)".into());}
    options.guest_keymap=options.guest_keymap.or(defaults.guest_keymap);
    options.ansi|=defaults.ansi;options.mouse|=defaults.mouse;
    options.utc_offset=options.utc_offset.or(defaults.utc_offset);
    options.host_pointer=host_pointer.or(defaults.host_pointer).unwrap_or_default();
    options.speaker_volume=speaker_volume.or(defaults.speaker_volume).unwrap_or(host_console::speaker::DEFAULT_VOLUME);
    options.cpu_khz=cpu_khz.unwrap_or(defaults.cpu_khz);
    if load_state.is_none()&&boot.is_none()&&program.is_none(){
        load_state=defaults.load_state.clone().map(std::path::PathBuf::from);
    }
    if let Some(state_path)=load_state{
        if cow_persist{return Err("--cow-persist cannot be combined with --load-state (snapshots carry their own COW overlay)".into());}
        dos::savestate::validate_load_state_flags(cpu.is_some(),fpu.is_some(),ram_mb.is_some())?;
        if program.is_some() || mount.is_some() || tail.is_some() || options.rtc_year.is_some() {
            return Err("--load-state cannot be combined with a program, --mount, --args or --rtc-year".into());
        }
        let hd0=match boot.as_ref(){
            Some((image,0x80))=>Some(image.as_str()),
            Some(_)=>return Err("--load-state restores the boot drive; use --boot-hd to specify a fixed disk".into()),
            None=>defaults.boot_hd.as_deref(),
        };
        let explicit_dir=folder.map(std::path::PathBuf::from).or(defaults.drive_d);
        if explicit_dir.is_some() && hard_disk.is_some(){return Err("select either --hd-image or --hd-folder for HD1".into());}
        let need_auto_dir=explicit_dir.is_none() && hard_disk.is_none();
        let saved_folder=dos::savestate::saved_folder_info(&state_path,need_auto_dir)?;
        let auto_folder=saved_folder.as_ref().and_then(|i| i.dir.clone());
        let saved_cylinders=saved_folder.as_ref().map(|i| i.cylinders as usize);
        let folder_cow=cow || auto_folder.is_some();
        if let Some(dir)=&auto_folder{
            eprintln!("{} uses copy-on-write. Changes are discarded on exit unless saved in a snapshot.",dir.display());
        }
        let directory=explicit_dir.or(auto_folder);
        let folder_disk=directory
            .as_deref()
            .map(|dir| dos::FolderDisk::create_with_cylinders(dir,saved_cylinders))
            .transpose()?;
        if let Some((_,notes))=&folder_disk{for note in notes{eprintln!("--hd-folder: {note}");}}
        let mut resumed=false;
        let result=(||{
            let mut session=dos::savestate::resume(
                &state_path,hd0.map(std::path::Path::new),hard_disk.as_deref().map(std::path::Path::new),
                folder_disk.as_ref().map(|f| f.0.image.as_path()),
                cdrom.or(defaults.cdrom.as_deref()).map(std::path::Path::new),
                &floppies,
                cow,folder_cow,net||defaults.net,force_load_state)?;
            session.boot_folder_path=directory;
            session.prompt_save_on_close=true;
            resumed=true;
            let result=run(&mut session,&mut options,plain,explicit_window);
            session.log_stop(&mut dos::stoplog::Logger::new(log_path,&state_path.to_string_lossy()));
            result
        })();
        if let Some((fd,_))=folder_disk{
            if folder_cow || !resumed {let _=std::fs::remove_file(&fd.image);}
            else {write_stdout_line(&format!("--hd-folder {}",fd.finish()?));}
        }
        return result;
    }
    if force_load_state{return Err("--force-load-state requires --load-state".into());}
    net|=defaults.net;
    if boot.is_none()&&program.is_none(){
        boot=defaults.boot_hd.clone().map(|path|(path,0x80));
    }
    if let Some((_,0x80))=&boot{
        cdrom=cdrom.or(defaults.cdrom.as_deref());
    }
    if cdrom.is_some()&&boot.is_none(){return Err("--cdrom needs --boot-hd or --boot with a diskette".into());}
    if let Some((image,drive))=boot{
        use dos::session::FolderMenu;
        if cow{eprintln!("Copy-on-write: fixed disk and folder changes are discarded on exit.");}
        let mut directory=defaults.boot_folder(folder,drive,hard_disk.is_some());
        loop{
            let folder=directory.as_deref().map(dos::FolderDisk::create).transpose()?;
            if let Some((_,notes))=&folder{for note in notes{eprintln!("--hd-folder: {note}");}}
            let mut restart=None;
            let result=(||{
                let mut machine=dos::boot_with_cow_mode(&image,drive,hard_disk.as_deref(),folder.as_ref().map(|f|f.0.image.as_path()),cdrom,cow,cow_persist,cow_session,cow_copy)?;
                if let Some(mb)=ram_mb.or(defaults.ram_mb){machine.select_ram_mb(mb)?;}
                let cpu=cpu.or(defaults.cpu.map(|c|c.name()));
                let fpu=fpu.or(defaults.fpu.map(|on|if on{"80387"}else{"none"}));
                if let Some(model)=cpu{machine.select_cpu(crate::address::CpuModel::parse(model)?)?;}
                if let Some(mode)=fpu{
                    match mode{"none"=>machine.select_fpu(false)?,"80387"=>machine.select_fpu(true)?,_=>return Err("FPU must be none or 80387".into())}
                }
                if net{let nic=crate::pc::rtl8139::Rtl8139::new(true);nic.sync_mmio(&mut machine.ram);machine.nic=Some(nic);}
                let mut session=dos::session::Session::new(machine);
                let mut state=dos::savestate::default_state_path(&image);
                if let Some(name)=cow_session{state.set_extension(format!("{name}.pilstate"));}
                session.state_path=Some(state);
                session.prompt_save_on_close=cow;
                session.boot_folder_path=directory.clone();
                session.cdrom_path=cdrom.map(std::path::PathBuf::from).or_else(||
                    (drive!=0x80 && session.machine().is_some_and(|m|m.disks.cdrom.is_some())).then(||std::path::PathBuf::from(&image)));
                if !cow&&cow_session.is_none()&&((drive==0x80)^hard_disk.is_some()){
                    session.folder_menu=if folder.is_some(){FolderMenu::Mounted}else{FolderMenu::Available};
                }
                if !floppies.is_empty(){
                    if drive!=0{return Err("--floppy changes the diskette a --boot started from".into());}
                    let disks=std::iter::once(std::path::PathBuf::from(&image)).chain(floppies.iter().cloned()).collect();
                    session.boot_diskettes(disks)?;
                }
                let result=run(&mut session,&mut options,plain,explicit_window);
                session.log_stop(&mut dos::stoplog::Logger::new(log_path,&image));
                if let FolderMenu::Restart(next)=session.folder_menu{restart=Some(next);}
                result
            })();
            // The session (and its open image file) is gone; copy back.
            if let Some((folder,_))=folder{
                if cow||cow_session.is_some(){
                    std::fs::remove_file(&folder.image).map_err(|e|format!("{}: {e}",folder.image.display()))?;
                    return result;
                }
                match folder.finish(){Ok(report)=>write_stdout_line(&format!("--hd-folder {report}")),Err(e)=>{eprintln!("--hd-folder {e}");if result.is_ok(){return Err(e);}}}
            }
            let Some(next)=restart else{return result};
            result?;
            directory=next;
        }
    }
    if cow{return Err("--cow requires a booted guest".into());}
    if cow_persist{return Err("--cow-persist requires a booted guest".into());}
    if folder.is_some(){return Err("--hd-folder needs --boot (a booted machine); for DOS use --mount".into());}
    if !floppies.is_empty(){return Err("--floppy needs --boot (a booted machine)".into());}
    let startup=if program.is_none(){Some(crate::dos_config::startup(config)?)}else{None};
    let path=program.as_deref().or_else(||startup.as_ref().map(|s|s.0.as_str())).ok_or("DOS program required")?;
    let tail=tail.or_else(||startup.as_ref().and_then(|s|s.1.as_deref()));
    let mut session=dos::session::open(path,mount,tail,config,fpu.or(defaults.fpu.map(|on|if on{"80387"}else{"none"})),cpu.or(defaults.cpu.map(|c|c.name())),ram_mb.or(defaults.ram_mb))?;
    // A fixed disk for the program's own INT 13h and ATA probes; DOS keeps
    // its mounted drives.
    if let Some(disk)=&hard_disk{session.attach_fixed_disk(crate::pc::disks::Disk::fixed_file(std::path::Path::new(disk))?)?;}
    if net{if let Some(m)=session.machine_mut(){let nic=crate::pc::rtl8139::Rtl8139::new(true);nic.sync_mmio(&mut m.ram);m.nic=Some(nic);}}
    let result=run(&mut session,&mut options,plain,explicit_window);
    session.log_stop(&mut dos::stoplog::Logger::new(log_path,path));
    result
}

#[cfg(test)]
#[path="../../tests/unit/dos_text_io.rs"]
mod tests;
