//! Booting a disk image on the host session and running headless boot probes.
//! BIOS POST, IVT setup, parameter tables and sector bootstrap live in
//! `crate::bios::boot`.
use super::*;
#[cfg(any(test, feature = "development"))]
pub(crate) use crate::bios::boot::screen_lines;

/// A machine that has booted `image` from BIOS drive `drive` (00h, the
/// first diskette, or 80h, the first fixed disk).
#[cfg(test)]
pub fn boot(image:&[u8],drive:u8)->Result<Loaded,String>{
    let disk=match drive{0|1=>disks::Disk::floppy(image.to_vec())?,0x80=>disks::Disk::fixed(image.to_vec())?,_=>return Err("boot drive must be 00h, 01h or 80h".into())};
    if drive==0x80{start(None,vec![disk],None,drive)}else{start(Some((drive,disk)),Vec::new(),None,drive)}
}
/// Boot with a fixed disk read from `hard_disk` as drive 80h (its writes go
/// back to the file), and optionally a diskette image as drive A:; start
/// from drive 00h or 80h.
#[cfg(test)]
pub fn boot_with_hard_disk(floppy:Option<&[u8]>,hard_disk:&std::path::Path,drive:u8)->Result<Loaded,String>{
    if drive==0&&floppy.is_none(){return Err("booting from drive A: needs a diskette image".into());}
    let floppy=floppy.map(|f|disks::Disk::floppy(f.to_vec())).transpose()?.map(|d|(0,d));
    start(floppy,vec![disks::Disk::fixed_file(hard_disk)?],None,drive)
}

/// The console and headless probe share a single secondary IDE master.
pub(crate) fn cdrom_arg<'a>(slot:&mut Option<&'a str>,value:Option<&'a String>)->Result<(),String>{
    if slot.is_some(){return Err("only one --cdrom image is supported".into());}
    let path=value.filter(|s|!s.is_empty()&&!s.starts_with("--")).ok_or("--cdrom takes an ISO image")?;
    *slot=Some(path);
    Ok(())
}

/// Boot from the selected disk. An additional CD never occupies a fixed
/// disk slot or supplies an El Torito boot image.
#[cfg(any(test, feature = "development"))]
pub(crate) fn boot_command(image:&str,drive:u8,hard_disk:Option<&str>,folder:Option<&std::path::Path>,cdrom:Option<&str>)->Result<Loaded,String>{
    boot_with_overlay(image,drive,hard_disk,folder,cdrom,false)
}

pub(crate) fn boot_with_overlay(image:&str,drive:u8,hard_disk:Option<&str>,folder:Option<&std::path::Path>,cdrom:Option<&str>,cow:bool)->Result<Loaded,String>{
    boot_with_cow_mode(image,drive,hard_disk,folder,cdrom,cow,false,None,false)
}

/// Named sessions share only the read-only disk. Never read a live writer's
/// journal, or publish a partial copy if disk space runs out.
fn session_journal(path:&std::path::Path,name:&str,copy:bool)->Result<std::path::PathBuf,String>{
    use std::{fs,io};
    let source=disks::Disk::default_cow_path(path);
    let mut dir=source.as_os_str().to_owned();
    dir.push(".sessions");
    let dir=std::path::PathBuf::from(dir);
    let target=dir.join(format!("session-{name}.pilcow"));
    let prepare=||->io::Result<()>{
        fs::create_dir_all(&dir)?;
        // All launchers use the same short-lived initialization lock. A
        // second launch must never see a partially copied journal.
        let guard=fs::OpenOptions::new().create(true).truncate(false).write(true)
            .open(dir.join("update.lock"))?;
        guard.lock()?;
        if target.try_exists()?{return Ok(());}
        if !copy {fs::File::create_new(&target)?;return Ok(());}
        let mut input=match fs::File::open(&source){
            Ok(input)=>input,
            Err(e) if e.kind()==io::ErrorKind::NotFound=>{fs::File::create_new(&target)?;return Ok(());},
            Err(e)=>return Err(e),
        };
        input.try_lock_shared().map_err(|_|io::Error::other(
            "the default journal is in use. Close its guest before copying or start from the base image"))?;
        let temp=dir.join(format!("session-{name}-{}.tmp",std::process::id()));
        let mut out=fs::File::create_new(&temp)?;
        let result=(||{
            io::copy(&mut input,&mut out)?;
            out.sync_all()?;
            drop(out);
            fs::rename(&temp,&target)
        })();
        let _=fs::remove_file(temp);
        result
    };
    prepare().map_err(|e|format!("Cannot prepare {} from {}: {e}",target.display(),source.display()))?;
    Ok(target)
}

pub(crate) fn boot_with_cow_mode(image:&str,drive:u8,hard_disk:Option<&str>,folder:Option<&std::path::Path>,cdrom:Option<&str>,cow:bool,cow_persist:bool,session:Option<&str>,copy:bool)->Result<Loaded,String>{
    let mut fixed:Vec<(&std::path::Path,bool)>=Vec::new();
    if drive==0x80{fixed.push((std::path::Path::new(image),false));}
    if let Some(disk)=hard_disk{fixed.push((std::path::Path::new(disk),false));}
    if let Some(folder)=folder{fixed.push((folder,true));}
    if session.is_some()&&!fixed.iter().any(|(_,folder)|!*folder){return Err("A COW session needs a fixed disk image".into());}
    if fixed.len()>2{return Err("the AT controller takes two fixed disks (the boot disk, --hd-image, --hd-folder)".into());}
    let read=|path:&str|std::fs::read(path).map_err(|e|format!("{path}: {e}"));
    let (floppy,cd,drive)=if drive==0x80{
        (None,None,drive)
    }else{
        let bytes=read(image)?;
        if disks::Disk::is_iso(&bytes){
            if cdrom.is_some(){return Err("--cdrom cannot be combined with booting an ISO".into());}
            (None,Some(disks::Disk::cdrom(bytes)?),0xe0)
        }else{
            (Some((0,disks::Disk::floppy(bytes)?)),None,0)
        }
    };
    let cd=if let Some(path)=cdrom{
        Some(disks::Disk::data_cdrom(read(path)?).map_err(|e|format!("--cdrom {path}: {e}"))?)
    }else{cd};
    let fixed=fixed.into_iter().map(|(path,is_folder)|{
        if cow_persist && !is_folder{
            let sidecar=match session{
                Some(name)=>session_journal(path,name,copy)?,
                None=>disks::Disk::default_cow_path(path),
            };
            let (disk,report)=disks::Disk::open_fixed_journaled(path,&sidecar)?;
            let label=path.file_name().map(|n|n.to_string_lossy().into_owned()).unwrap_or_else(||path.display().to_string());
            eprintln!("{}",report.summary(&label));
            Ok(disk)
        }else{
            disks::Disk::open_fixed(path,cow || is_folder && cow_persist)
        }
    }).collect::<Result<Vec<_>,String>>()?;
    start(floppy,fixed,cd,drive)
}
fn start(floppy:Option<(u8,disks::Disk)>,fixed:Vec<disks::Disk>,cd:Option<disks::Disk>,drive:u8)->Result<Loaded,String>{
    let mut p=load(&[0xf4],"BOOT")?;
    p.select_xms(false)?;
    crate::bios::boot::setup_boot_with_cdrom(&mut p,floppy,fixed,cd,drive)?;
    Ok(p)
}

/// Run a booted image headless for at most `steps` instructions and report
/// the screen and why the run stopped. `keys` are typed (ASCII; carriage
/// return is Enter) the first time the run waits for keyboard input or
/// after `keys_after` steps (a boot loader that polls the keyboard never
/// waits); a second wait for input ends the run. Each `typed` (STEPS, TEXT)
/// is typed once the run has made STEPS steps (an operating system that
/// idles in its own loop never waits as the BIOS does).
/// Each `changes` (STEPS, IMAGE) puts another diskette into drive A: once
/// the run has made STEPS steps, as for a boot disk that asks for its root
/// disk.
#[cfg(any(test, feature = "development"))]
pub fn probe(mut p:Loaded,steps:usize,keys:&str,keys_after:usize,typed_at:&[(usize,String)],changes:&[(usize,Vec<u8>)],rtc_year:Option<u32>,keymap:super::guest_keymap::Keymap)->Result<String,String>{
    // The host clock drives the timer, so BIOS time-outs (a boot loader's
    // prompt) pass as they would on the machine.
    p.clock_offset=Some(0);
    if let Some(year)=rtc_year{p.set_rtc_year(year)?;}
    let mut session=session::Session::new(p);
    session.keymap=keymap;
    let (mut left,mut done,mut typed)=(steps,0usize,keys.is_empty());
    enum Event<'a>{Type(&'a str),Floppy(&'a [u8])}
    let mut later:Vec<(usize,Event)>=typed_at.iter().map(|(at,text)|(*at,Event::Type(text)))
        .chain(changes.iter().map(|(at,image)|(*at,Event::Floppy(image)))).collect();
    later.sort_by_key(|t|t.0);
    let mut later=later.into_iter().peekable();
    let mut reason=String::from("budget");
    while left>0{
        let next=later.peek().map_or(usize::MAX,|t|t.0.saturating_sub(done).max(1));
        let slice=left.min(1_000_000).min(next).min(if typed{usize::MAX}else{keys_after.saturating_sub(done).max(1)});
        session.run(slice)?;done+=slice;left-=slice;
        while later.peek().is_some_and(|t|t.0<=done){
            match later.next().unwrap().1{
                Event::Type(text)=>{let ran=type_text(&mut session,text)?;done+=ran;left=left.saturating_sub(ran);},
                Event::Floppy(image)=>{
                    let disk=disks::Disk::floppy(image.to_vec())?;
                    session.machine_mut().ok_or("session state lost")?.disks.change_floppy(0,disk)?;
                },
            }
        }
        let (status,detail)=session.status();
        let due=!typed&&(status=="waiting_input"||(status=="running"&&done>=keys_after));
        match status{
            _ if due=>{typed=true;let ran=type_text(&mut session,keys)?;done+=ran;left=left.saturating_sub(ran);},
            "running"=>{},
            _=>{reason=format!("{status} {detail}");break;},
        }
    }
    let p=session.machine().ok_or("session state lost")?;
    let mut report=String::new();
    for line in screen_lines(p){report.push_str(&line);report.push('\n');}
    let cs=p.selectors[SegmentRegister::Cs.index()];
    writeln!(report,"-- stop: {}; CS:EIP={cs:04x}:{:08x}; {} mode; at most {done} steps",reason.trim(),p.cpu.eip,if p.image.real_mode{"real"}else{"protected"}).unwrap();
    if let Some(serial)=p.com1.as_ref().filter(|s|!s.tx.is_empty()){
        writeln!(report,"-- serial COM1 ({} bytes):\n{}",serial.tx.len(),String::from_utf8_lossy(&serial.tx)).unwrap();
    }
    if std::env::var_os("PIL_PROBE_DIAG").is_some(){
        writeln!(report,"-- regs: {:08x?}",p.cpu.regs).unwrap();
    }
    for site in session.drain_new_ud(){
        writeln!(report,"-- exception: {} ({:04x}:{:08x}) {} [{}]",crate::interrupt::name(site.vector),site.cs,site.eip,site.detail,site.diagnostic).unwrap();
    }
    Ok(report)
}

/// A diskette image of `size` bytes holding a ustar archive of `files`
/// (each stored under its own file name, mode 0644, owner root), as
/// `tar cf /dev/fd0` writes one; the rest of the diskette is zeros. A
/// system without a file system for the diskette reads it with
/// `cpio -i -H ustar </dev/fd0`.
pub fn tar_floppy(files:&[String],size:usize)->Result<Vec<u8>,String>{
    let mut out=Vec::new();
    for file in files{
        let data=std::fs::read(file).map_err(|e|format!("{file}: {e}"))?;
        let name=std::path::Path::new(file).file_name().and_then(|n|n.to_str()).ok_or_else(||format!("{file}: no file name"))?;
        if name.len()>99||!name.is_ascii(){return Err(format!("{name}: a ustar name holds up to 99 ASCII characters"));}
        let mut h=[0u8;512];
        let field=|h:&mut [u8;512],at:usize,text:&[u8]|h[at..at+text.len()].copy_from_slice(text);
        field(&mut h,0,name.as_bytes());
        field(&mut h,100,b"0000644\0");field(&mut h,108,b"0000000\0");field(&mut h,116,b"0000000\0");
        field(&mut h,124,format!("{:011o}\0",data.len()).as_bytes());
        // 1 January 1994, 00:00 UTC.
        field(&mut h,136,format!("{:011o}\0",757_382_400u32).as_bytes());
        field(&mut h,148,b"        ");h[156]=b'0';
        field(&mut h,257,b"ustar\0");field(&mut h,263,b"00");field(&mut h,265,b"root");field(&mut h,297,b"root");
        let sum:u32=h.iter().map(|&b|u32::from(b)).sum();
        field(&mut h,148,format!("{sum:06o}\0 ").as_bytes());
        out.extend_from_slice(&h);out.extend_from_slice(&data);
        out.resize(out.len().div_ceil(512)*512,0);
    }
    out.resize(out.len()+1024,0);
    if out.len()>size{return Err(format!("the archive takes {} bytes; the diskette holds {size}",out.len()));}
    out.resize(size,0);
    Ok(out)
}

/// One line of a `--script` file for the boot probe.
#[cfg(any(test, feature = "development"))]
#[derive(Debug,Clone,PartialEq)]
pub enum ScriptStep{
    /// Run until the screen has changed since the last typed text and its
    /// last non-blank line ends with the text (a shell prompt).
    Prompt(String),
    /// Run until the text is anywhere on the screen.
    Screen(String),
    /// Type the text (US layout; `\r` is Enter, `\\` a backslash).
    Type(String),
    /// Put another diskette image of the same format into drive A:.
    Floppy(Vec<u8>),
    /// Run this many steps.
    Run(usize),
    /// Print the screen into the report.
    Show,
    /// Print the steps and host seconds since the last mark.
    Mark(String),
    /// Write the graphics screen to a binary PPM (P6) file.
    Shot(String),
    /// Attach a Microsoft serial mouse to COM1 (must come before execution starts).
    MouseOn,
    /// Move or click the serial mouse (`dx dy buttons`, buttons: 0..3).
    Mouse(i32,i32,u16),
}

/// Read a probe script: one step per line, `#` starts a comment line.
/// `prompt TEXT`, `screen TEXT`, `type TEXT`, `floppy IMAGE`, `run STEPS`,
/// `show`, `mark LABEL`, `shot FILE` (the graphics screen as a PPM
/// picture), `mouse on`, `mouse DX DY BUTTONS`. Image paths are relative to the current folder.
#[cfg(any(test, feature = "development"))]
pub fn parse_script(text:&str)->Result<Vec<ScriptStep>,String>{
    let unescape=|t:&str|->String{
        let mut out=String::new();let mut chars=t.chars();
        while let Some(c)=chars.next(){
            if c!='\\'{out.push(c);continue;}
            match chars.next(){Some('r'|'n')=>out.push('\r'),Some('t')=>out.push('\t'),Some('s')=>out.push(' '),Some('b')=>out.push('\u{8}'),Some('e')=>out.push('\u{1b}'),Some(o)=>out.push(o),None=>out.push('\\')}
        }
        out
    };
    let mut steps=Vec::new();
    for (n,line) in text.lines().enumerate(){
        let line=line.trim_end_matches('\r');
        if line.trim().is_empty()||line.trim_start().starts_with('#'){continue;}
        let (word,rest)=line.trim_start().split_once(' ').unwrap_or((line.trim(),""));
        let at=|e:String|format!("script line {}: {e}",n+1);
        steps.push(match word{
            "prompt"=>ScriptStep::Prompt(unescape(rest)),
            "screen"=>ScriptStep::Screen(unescape(rest)),
            "type"=>ScriptStep::Type(unescape(rest)),
            "floppy"=>ScriptStep::Floppy(std::fs::read(rest.trim()).map_err(|e|at(format!("{}: {e}",rest.trim())))?),
            "run"=>ScriptStep::Run(rest.trim().replace('_',"").parse().map_err(|_|at("run takes a step count".into()))?),
            "show"=>ScriptStep::Show,
            "mark"=>ScriptStep::Mark(rest.trim().to_string()),
            "shot" if !rest.trim().is_empty()=>ScriptStep::Shot(rest.trim().to_string()),
            "shot"=>return Err(at("shot takes a file name".into())),
            "mouse" if rest.trim()=="on"=>ScriptStep::MouseOn,
            "mouse"=>{
                let parts:Vec<&str>=rest.split_whitespace().collect();
                let [dx,dy,buttons]=parts.as_slice() else{return Err(at("mouse takes `on` or `DX DY BUTTONS`".into()));};
                let (Ok(dx),Ok(dy),Ok(buttons))=(dx.parse::<i32>(),dy.parse::<i32>(),buttons.parse::<u16>()) else{
                    return Err(at("mouse needs integer DX, DY and BUTTONS (0..3)".into()));
                };
                if buttons>3{return Err(at("mouse buttons must be 0..3".into()));}
                ScriptStep::Mouse(dx,dy,buttons)
            },
            _=>return Err(at(format!("unknown step `{word}`"))),
        });
    }
    Ok(steps)
}

/// Run a booted machine through a probe script within `steps` instructions
/// in all; the report holds what `show` and `mark` print, then the final
/// screen and why the run stopped.
/// `progress`, when given, receives the report so far after each step.
#[cfg(any(test, feature = "development"))]
pub fn script_probe(mut p:Loaded,steps:usize,script:&[ScriptStep],rtc_year:Option<u32>,keymap:super::guest_keymap::Keymap,mut progress:Option<&mut dyn FnMut(&str)>)->Result<String,String>{
    p.clock_offset=Some(0);
    if let Some(year)=rtc_year{p.set_rtc_year(year)?;}
    let mut session=session::Session::new(p);
    session.keymap=keymap;
    let mut report=String::new();
    let (mut done,mut mark_steps,mut mark_time)=(0usize,0usize,std::time::Instant::now());
    let mut typed_screen:Vec<String>=Vec::new();
    let mut reason=String::from("script done");
    let screen=|s:&session::Session|->Result<Vec<String>,String>{Ok(screen_lines(s.machine().ok_or("session state lost")?))};
    'script: for step in script{
        match step{
            ScriptStep::Prompt(_)|ScriptStep::Screen(_)|ScriptStep::Run(_)=>{
                let target=if let ScriptStep::Run(n)=step{done.saturating_add(*n)}else{usize::MAX};
                let mut stalled=false;
                loop{
                    let lines=screen(&session)?;
                    let met=match step{
                        ScriptStep::Prompt(t)=>lines!=typed_screen&&lines.iter().rev().find(|l|!l.trim().is_empty()).is_some_and(|l|l.trim_end().ends_with(t.trim_end())),
                        ScriptStep::Screen(t)=>lines.iter().any(|l|l.contains(t.as_str())),
                        _=>done>=target,
                    };
                    if met{break;}
                    if done>=steps{reason=format!("budget, waiting for {step:?}");break 'script;}
                    let slice=(steps-done).min(target.saturating_sub(done)).min(if matches!(step,ScriptStep::Run(_)){1_000_000}else{500_000});
                    session.run(slice)?;done+=slice;
                    let (status,detail)=session.status();
                    // A BIOS key wait goes on once the screen has been
                    // checked again; a second one in a row cannot change it.
                    if status=="waiting_input"&&!stalled{stalled=true;continue;}
                    stalled=false;
                    if status!="running"{reason=format!("{status} {detail}");break 'script;}
                }
            },
            ScriptStep::Type(text)=>{
                typed_screen=screen(&session)?;
                done+=type_text(&mut session,text)?;
            },
            ScriptStep::Floppy(image)=>{
                let disk=disks::Disk::floppy(image.clone())?;
                session.machine_mut().ok_or("session state lost")?.disks.change_floppy(0,disk)?;
            },
            ScriptStep::Show=>{
                for line in screen(&session)?{report.push_str(&line);report.push('\n');}
                writeln!(report,"-- at {done} steps").unwrap();
            },
            ScriptStep::Mark(label)=>{
                let seconds=mark_time.elapsed().as_secs_f64();
                writeln!(report,"-- mark {label}: {} steps, {seconds:.3} s host time since the last mark ({done} steps in all)",done-mark_steps).unwrap();
                mark_steps=done;mark_time=std::time::Instant::now();
            },
            ScriptStep::Shot(file)=>{
                let p=session.machine().ok_or("session state lost")?;
                let display=p.vga.display;
                if matches!(display.mode&0x7f,0..=3|7){
                    reason=format!("shot {file}: no graphics screen (display mode {:02x}h)",display.mode);break 'script;
                }
                let Some((width,height,pixels))=super::desktop_vga_frame(p) else{
                    reason=format!("shot {file}: no graphics screen (display mode {:02x}h)",display.mode);break 'script;
                };
                let mut ppm=format!("P6\n{width} {height}\n255\n").into_bytes();
                for px in pixels{ppm.extend_from_slice(&[(px>>16)as u8,(px>>8)as u8,px as u8]);}
                std::fs::write(file,&ppm).map_err(|e|format!("shot {file}: {e}"))?;
                writeln!(report,"-- shot {file}: {width}x{height}, mode {:02x}h, at {done} steps",display.mode).unwrap();
            },
            ScriptStep::MouseOn=>{
                let (reply,_)=session.command(0,"mouse on")?;
                if reply.contains("\"ok\":false"){return Err(format!("mouse on: {reply}"));}
            },
            ScriptStep::Mouse(dx,dy,buttons)=>{
                session.serial_mouse(*dx,*dy,*buttons)?;
            },
        }
        // A long script shows its progress as it goes.
        if let Some(out)=progress.as_mut(){out(&report);report.clear();}
    }
    let p=session.machine().ok_or("session state lost")?;
    for line in screen_lines(p){report.push_str(&line);report.push('\n');}
    let cs=p.selectors[SegmentRegister::Cs.index()];
    writeln!(report,"-- stop: {}; CS:EIP={cs:04x}:{:08x}; {} mode; {done} steps",reason.trim(),p.cpu.eip,if p.image.real_mode{"real"}else{"protected"}).unwrap();
    Ok(report)
}

/// Type text as key presses on the guest's layout (`session.keymap`, US
/// unless set): Shift and AltGr around the keys that need them; carriage
/// return or line feed is Enter. While the keyboard queue is full the
/// machine runs on in short slices; the steps run are returned.
#[cfg(any(test, feature = "development"))]
fn type_text(session:&mut session::Session,text:&str)->Result<usize,String>{
    let mut ran=0usize;
    for (scan,extended,down,word) in super::guest_keymap::edges(session.keymap,text){
        let mut taken=false;
        for _ in 0..1000{
            if session.native_key(scan,extended,down,word)?{taken=true;break;}
            session.run(10_000)?;ran+=10_000;
        }
        if !taken{return Err("the keyboard queue stays full".into());}
    }
    Ok(ran)
}

#[cfg(test)]
#[path="../../tests/unit/dos_boot.rs"]
mod tests;
