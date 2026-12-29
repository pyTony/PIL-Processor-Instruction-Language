//! PIL and Dine: DOS runtime, host front ends and command-line implementation
//! over the CPU core (`crates/pil-cpu`, re-exported here as the crate root),
//! the PC machine (`crates/pil-pc`, module `pc`) and the BIOS (`crates/pil-bios`,
//! module `bios`).
pub(crate) use pil_cpu::*;
mod serial;
mod host_io;
mod debugger;
pub(crate) use pil_pc as pc;
pub(crate) use pil_bios as bios;
mod dos;
#[allow(unused_imports)]
use dos::LoadedOps;
#[cfg(any(feature = "dine-library",test))]
mod dine_ffi;
// Win32 window presentation for --dos-session (DINE_VIDEO=window).
#[cfg(windows)]
mod dine_display;
// Native-format scanout surface shared by window presenters (zero CPU conversion).
mod dine_surface;
// OS-agnostic OpenGL 2D presenter (no external crates; loaded via platform GL context).
mod dine_gl;
// Window code is Windows-only inside; the layout helpers are tested everywhere.
mod dine_window;
// X11 window (Linux, Termux:X11) for --dos-console --window; key translation
// is pure and tested everywhere.
#[cfg(all(unix,feature = "x11"))]
mod dine_x11;
#[cfg(any(all(unix,feature = "x11"),test))]
mod dine_x11_keys;
#[cfg(any(all(unix,feature = "x11"),test))]
mod dine_x11_menu;
mod block_compiler;
mod linux_elf;
mod native_application;
mod win32_pe;
#[path="dos/encoding.rs"]
mod dos_encoding;
#[path="dos/text_io.rs"]
mod dos_text_io;
#[path="host/config.rs"]
mod dos_config;
mod containers;
pub mod media_files {
    pub use crate::containers::{drive_image_name, extract, extract_drive, listing, listing_all, read_entry};
    pub use crate::dos::tar_floppy;
    pub use crate::hd_check::report;
}
#[path="host/hd_check.rs"]
mod hd_check;
mod inflate;


const CLI_HELP:&str = "PIL - Processor Instruction Language
Usage: pil COMMAND [ARGUMENTS]

DOS and PC:
  --launcher [--tty|--window] [DIR]   Browse, edit and start guest profiles
  --pildos [--tty|--window] [CONFIG]  PILdos setup screen: edit pildos.conf
      (or CONFIG, or PILDOS_CONFIG) and start its program. With a program set
      it opens on a start page: Enter starts, S opens the setup screen.
  --pildos --shared [CONFIG]         Edit shared defaults for this profile
  --pildos-startup [CONFIG]          Read configured program and arguments as JSON
  --dos-session [--config FILE] [--mount DIR] [--args TEXT] [--fpu none|80387] [--cpu 386|486dx|586|686] [--ram MB] PROGRAM
  --dos-media SHELL_PROGRAM [IMAGE_OR_DISK_SET]  Native Windows media browser
      Interactive JSON service; PROGRAM can be IMAGE.img::INNER_PATH.
  --dos-text [--plain] [OPTIONS] [PROGRAM]  Rust terminal; config startup if omitted
  --dos-console [--tty|--window] [--mouse] [--ansi] [--net] [--mhz MHz|max] [--host-pointer auto|show|hide] [--ram MB] [OPTIONS] [PROGRAM]
      DOS session with its own keyboard and screen: the host terminal
      (--tty, default except on Windows) or a window (--window: Win32 on
      Windows; on Linux and Termux:X11 an X11 window, in a build made with
      --features x11).
      Ctrl+Shift+F11 toggles VGA text capture (PILdos-text-*.txt).
      Ctrl+] in a terminal ends it. Same OPTIONS as --dos-session, plus
      --country 1|358 and --utc-offset SECONDS (default: host time zone).
      --rtc-year YEAR (1980-2099) runs the RTC and DOS date in that year
      from today's date and time, for systems that cannot read this
      century (Linux 0.99). --boot IMAGE boots a floppy or El Torito ISO.
      --boot-hd DISK boots a fixed disk. --cdrom ISO adds a read-only
      ATAPI CD to a hard disk or floppy boot. --hd-image DISK adds a
      fixed disk. --hd-folder DIR adds a FAT16 disk with copy-back.
      --guest-keymap us|uk|fi is the booted system's keyboard layout for
      pasted text. In DOS mode --hd-image DISK gives the program a fixed
      disk for INT 13h and the AT controller (not a DOS drive).
      --load-state FILE resumes a trusted booted PC snapshot. Omit --cpu,
      --ram and --fpu. --force-load-state skips the disk fingerprint check.
      --cow keeps booted fixed disks and folder changes in RAM until exit.
      Shared preferences use pil.conf or PIL_CONFIG.
      With --config FILE, boot_hd and cdrom can select a hard disk and CD.
      Without a boot image or PROGRAM, the configuration's program and args start. Its
      fpu, mouse, ansi, utc_offset and host_pointer apply unless options
      are given. --host-pointer: the window's own arrow is hidden while the
      DOS mouse cursor shows (auto, default), never (show) or always (hide).

Linux and Win32:
  --run-elf PATH [ARGS...]           Run a static i386 Linux ELF32 executable
  --run-pe PATH [ARGS...]            Run a 32-bit i386 Win32 PE32 executable

For archives and disk images, see pil-files --help.

Debugger:
  --repl [--load PATH]               Interactive debugger
  --debug-service [--load PATH|--dos PATH]  JSON debugger service

Native compiler:
  --emit-native-application INPUT OUTPUT.rs
                                     Prepare native application calls and relocated startup
  --emit-native-pil INPUT OUTPUT.rs
                                     Emit whole-block PIL-lowered Rust calling shared Dine library

Options:
  --help, -h                         Show this help
";
/// Run the PIL command line using the shared CPU and DOS implementation.
pub fn run_cli() -> Result<(), String> {
    let dos_args: Vec<_> = std::env::args().collect();
    if dos_args.get(1).map(String::as_str)==Some("--pildos-startup"){
        if dos_args.len()>3{return Err("usage: pil --pildos-startup [CONFIG]".into());}
        let(program,args)=dos_config::startup(dos_args.get(2).map(String::as_str))?;
        println!("{{\"program\":{},\"args\":{}}}",dos::session::quote(&program),args.as_deref().map(dos::session::quote).unwrap_or_else(||"null".into()));return Ok(());
    }
    if dos_args.len()==1 || matches!(dos_args.get(1).map(String::as_str),Some("--help"|"-h")){
        if dos_args.len()>2{return Err("--help accepts no arguments".into());}
        print!("{CLI_HELP}");
        return Ok(());
    }
    let stop_log = String::new();
    if dos_args.get(1).map(String::as_str)==Some("--dos-catalog"){
        if dos_args.len()!=4{return Err("usage: pil --dos-catalog SHELL_PROGRAM CATALOG_TSV".into());}
        return dos::host_console::catalog::run(&dos_args[2],&dos_args[3]).map_err(Into::into);
    }
    if dos_args.get(1).map(String::as_str)==Some("--dos-media"){
        let usage="usage: pil --dos-media SHELL_PROGRAM [IMAGE_OR_DISK_SET]";
        if !(3..=4).contains(&dos_args.len()){return Err(usage.into());}
        return dos::host_console::media_launch::run(&dos_args[2],dos_args.get(3).map(String::as_str),&stop_log).map_err(Into::into);
    }
    if dos_args.get(1).map(String::as_str)==Some("--dos-session"){
        let usage="usage: pil --dos-session [--config FILE] [--mount HOST_FOLDER] [--args COMMAND_LINE] [--fpu none|80387] [--cpu 386|486dx|586|686] [--ram MB] PROGRAM.COM|PROGRAM.EXE|IMAGE.img::INNER_PATH";
        let(mut mount,mut tail,mut config,mut fpu,mut cpu,mut ram_mb,mut rest)=(None,None,None,None,None,None,&dos_args[2..]);
        while let[flag,value,more@..]=rest{
            match flag.as_str(){"--mount" if mount.is_none()=>mount=Some(value.as_str()),"--args" if tail.is_none()=>tail=Some(value.as_str()),"--config" if config.is_none()=>config=Some(value.as_str()),"--fpu" if fpu.is_none()&&matches!(value.as_str(),"none"|"80387")=>fpu=Some(value.as_str()),"--cpu" if cpu.is_none()&&address::CpuModel::parse(value).is_ok()=>cpu=Some(value.as_str()),"--ram" if ram_mb.is_none()=>ram_mb=Some(bios::boot::parse_ram_mb(value)?),_=>break}
            rest=more;
        }
        let[program]=rest else{return Err(usage.into())};
        return dos::session::serve(program,mount,tail,&stop_log,config,fpu,cpu,ram_mb).map_err(Into::into);
    }
    if matches!(dos_args.get(1).map(String::as_str),Some("--dos-console"|"--dos-text")){
        let code=dos_text_io::cli(&dos_args[2..],dos_args[1]=="--dos-text",&stop_log)?;
        if code!=0{std::process::exit(code);}
        return Ok(());
    }
    if dos_args.get(1).map(String::as_str)==Some("--launcher"){
        let mut window=cfg!(windows);
        let mut directory=None;
        for arg in &dos_args[2..]{
            match arg.as_str(){
                "--tty"=>window=false,
                "--window"=>window=true,
                a if a.starts_with("--")||directory.is_some()=>return Err("usage: pil --launcher [--tty|--window] [DIR]".into()),
                a=>directory=Some(dos_config::host_path(a)),
            }
        }
        return dos::setup::launcher::run(directory,window,&stop_log);
    }
    if dos_args.get(1).map(String::as_str)==Some("--pildos"){
        let usage="usage: pil --pildos [--shared] [--tty|--window] [CONFIG]";
        let mut shared=false;
        let mut window=cfg!(windows);let mut config=None;
        for arg in &dos_args[2..]{
            match arg.as_str(){
                "--shared"=>shared=true,
                "--tty"=>window=false,
                "--window"=>window=true,
                a if a.starts_with("--")||config.is_some()=>return Err(usage.into()),
                a=>config=Some(a),
            }
        }
        println!("{}",if shared{dos::setup::edit_shared(config,window)?}else{dos::setup::run(config,window,&stop_log)?});
        return Ok(());
    }

    let args = dos_args;
    if args.get(1).map(String::as_str)==Some("--debug-service") {
        return match args.len(){
            2=>debugger::serve(std::io::stdin().lock(),std::io::stdout().lock(),None).map_err(|e|e.to_string()),
            4 if args[2]=="--load"=>debugger::serve(std::io::stdin().lock(),std::io::stdout().lock(),Some(args[3].as_str())).map_err(|e|e.to_string()),
            4 if args[2]=="--dos"=>debugger::serve_dos(std::io::stdin().lock(),std::io::stdout().lock(),args[3].as_str()).map_err(|e|e.to_string()),
            _=>Err("usage: pil --debug-service [--load RAW_BINARY | --dos DOS_PROGRAM]".into()),
        };
    }
    if args.get(1).map(String::as_str)==Some("--repl") {
        if args.len()>2 {
            if args.len()!=4 || args[2]!="--load" {return Err("usage: pil --repl [--load PATH]".into());}
            return debugger::repl_image(std::io::stdin().lock(),std::io::stdout().lock(),&args[3]).map_err(|e|e.to_string());
        }
        return debugger::repl(std::io::stdin().lock(),std::io::stdout().lock()).map_err(|e|e.to_string());
    }
    if args.get(1).map(String::as_str)==Some("--run-elf"){
        let path=args.get(2).ok_or("usage: pil --run-elf PATH [ARGS...]")?;
        let status=linux_elf::run_file(path,&args[2..])?;
        std::process::exit(status);
    }
    if args.get(1).map(String::as_str)==Some("--run-pe"){
        let path=args.get(2).ok_or("usage: pil --run-pe PATH [ARGS...]")?;
        let status=win32_pe::run_file(path,&args[2..])?;
        std::process::exit(status);
    }
    if args.get(1).map(String::as_str)==Some("--emit-native-application"){
        if args.len()!=4{return Err("usage: pil --emit-native-application INPUT OUTPUT.rs".into());}
        println!("{}",native_application::emit(&args[2],&args[3])?);return Ok(());
    }
    if args.get(1).map(String::as_str)==Some("--emit-native-pil"){
        if args.len()!=4{return Err("usage: pil --emit-native-pil INPUT OUTPUT.rs".into());}
        println!("{}",native_application::emit_pil(&args[2],&args[3])?);return Ok(());
    }
    Err(format!("unknown command or option: {}. Use pil --help for usage.",args.get(1).map(String::as_str).unwrap_or("(missing command)")))
}
