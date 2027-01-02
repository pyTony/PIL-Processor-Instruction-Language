//! Shared startup configuration for interpreted and compiled DOS frontends.
use crate::dos::{self,Loaded};
use std::path::{Path,PathBuf};

#[derive(Debug,Default)]
struct Config{
    cow_session:Option<String>,cow_copy:Option<bool>,separate_terminal:Option<bool>,
    cow:Option<bool>,cow_persist:Option<bool>,boot_hd:Option<String>,cdrom:Option<String>,load_state:Option<String>,guest_keymap:Option<dos::guest_keymap::Keymap>,
    drives:Vec<(u8,PathBuf)>,disk_sets:Vec<(u8,PathBuf)>,country:Option<u16>,program:Option<String>,args:Option<String>,
    cpu:Option<crate::address::CpuModel>,fpu:Option<bool>,ram_mb:Option<u32>,mouse:Option<bool>,ansi:Option<bool>,net:Option<bool>,utc_offset:Option<i64>,host_pointer:Option<HostPointer>,speaker_volume:Option<u8>,
    forms_model:Option<FormsModel>,
    /// `mhz`: Some(None) for max/unlimited, Some(Some(khz)) for a target MHz.
    mhz:Option<Option<u32>>,
    /// `own_programs`: Some(None) for none, Some(Some(letter)) for a drive.
    own_programs:Option<Option<u8>>,
    #[cfg(any(test, feature = "development"))]
    base:PathBuf,
}

/// Whether the console window shows the host's own mouse pointer over the
/// picture (`host_pointer` in the configuration, `--host-pointer`).
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub(crate) enum HostPointer{
    /// Hidden while the program's INT 33h driver shows its cursor, so only
    /// one arrow is seen; shown otherwise.
    #[default]
    Auto,
    /// Always shown, for programs that draw their own pointer without the
    /// driver's cursor, or when the host arrow is easier to follow.
    Show,
    /// Always hidden over the window's picture.
    Hide,
}
impl HostPointer{
    pub(crate) fn parse(text:&str)->Option<Self>{
        match text.trim().to_ascii_lowercase().as_str(){"auto"=>Some(Self::Auto),"show"=>Some(Self::Show),"hide"=>Some(Self::Hide),_=>None}
    }
    /// Whether to hide the host pointer, given whether the driver's cursor
    /// is on screen.
    #[cfg(any(windows,all(unix,feature="x11"),test))]
    pub(crate) fn hides(self,guest_cursor_visible:bool)->bool{
        match self{Self::Auto=>guest_cursor_visible,Self::Show=>false,Self::Hide=>true}
    }
}

/// Which precompiled PIL instruction form table to build and run
/// (`forms_model` in the configuration): `full` (default, all forms),
/// `compact` (`common-forms` subset), or `none` (`compact-interpreter` /
/// interpreter only).
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub(crate) enum FormsModel{
    #[default]
    Full,
    Compact,
    None,
}
impl FormsModel{
    pub(crate) fn parse(text:&str)->Option<Self>{
        match text.trim().to_ascii_lowercase().as_str(){
            "full"=>Some(Self::Full),
            "compact"=>Some(Self::Compact),
            "none"=>Some(Self::None),
            _=>None,
        }
    }
}

/// The settings `pil --dos-console` takes from a configuration besides the
/// drives and country (which `apply` loads into the machine).
#[derive(Debug,Default,PartialEq,Eq)]
pub(crate) struct ConsoleSettings{
    pub(crate) cow_session:Option<String>,pub(crate) cow_copy:bool,pub(crate) separate_terminal:bool,
    pub(crate) cow:bool,pub(crate) cow_persist:bool,pub(crate) boot_hd:Option<String>,pub(crate) cdrom:Option<String>,pub(crate) load_state:Option<String>,
    pub(crate) guest_keymap:Option<dos::guest_keymap::Keymap>,
    pub(crate) drive_d:Option<PathBuf>,pub(crate) cpu:Option<crate::address::CpuModel>,pub(crate) fpu:Option<bool>,pub(crate) ram_mb:Option<u32>,pub(crate) mouse:bool,pub(crate) ansi:bool,pub(crate) net:bool,pub(crate) utc_offset:Option<i64>,pub(crate) host_pointer:Option<HostPointer>,pub(crate) speaker_volume:Option<u8>,pub(crate) forms_model:Option<FormsModel>,pub(crate) cpu_khz:Option<u32>}

/// Parse a CPU speed in MHz (`--mhz` / `mhz = ...`) into kHz (`None` for max/unlimited).
pub(crate) fn parse_mhz(text:&str)->Result<Option<u32>,String>{
    let t=text.trim().to_ascii_lowercase();
    if matches!(t.as_str(),"max"|"full"|"unlimited"|"0"){return Ok(None);}
    let mhz=t.parse::<f64>().map_err(|_|format!("invalid MHz value `{text}` (use max or 0.1..1000)"))?;
    if !mhz.is_finite()||!(0.1..=1000.0).contains(&mhz){
        return Err(format!("MHz value `{text}` must be max or within 0.1..1000"));
    }
    Ok(Some((mhz*1000.0).round() as u32))
}

/// A UTC offset as the frontends write it: hours ("2", "-5", "5.5") or
/// "+HH:MM", in seconds; -12:00..+14:00.
pub(crate) fn parse_offset(text:&str)->Result<i64,String>{
    let text=text.trim();
    let bad=||format!("UTC offset {text} needs hours (2, -5, 5.5) or +HH:MM within -12:00..+14:00");
    let sign=if text.starts_with('-'){-1}else{1};
    let body=text.trim_start_matches(['+','-']);
    let seconds=if let Some((h,m))=body.split_once(':'){
        let (h,m)=(h.parse::<i64>().map_err(|_|bad())?,m.parse::<i64>().map_err(|_|bad())?);
        if !(0..60).contains(&m){return Err(bad());}
        h*3600+m*60
    }else{
        if body.is_empty()||!body.chars().all(|c|c.is_ascii_digit()||c=='.'){return Err(bad());}
        let hours=body.parse::<f64>().map_err(|_|bad())?;
        if !hours.is_finite()||hours>24.0{return Err(bad());}
        (hours*3600.0).round() as i64
    };
    let seconds=sign*seconds;
    if !(-12*3600..=14*3600).contains(&seconds){return Err(bad());}
    Ok(seconds)
}
fn boolean(key:&str,value:&str,line:usize)->Result<bool,String>{
    match value.to_ascii_lowercase().as_str(){"true"|"1"=>Ok(true),"false"|"0"=>Ok(false),_=>Err(format!("invalid boolean for {key} on config line {line}"))}
}

pub(crate) fn host_path(text:&str)->PathBuf{
    #[cfg(windows)]{
        let b=text.as_bytes();
        if b.len()>=7 && &b[..5]==b"/mnt/" && b[5].is_ascii_alphabetic() && b[6]==b'/'{
            return PathBuf::from(format!("{}:\\{}",char::from(b[5].to_ascii_uppercase()),text[7..].replace('/' ,"\\")));
        }
    }
    PathBuf::from(text)
}
fn parse(text:&str,parent:&Path)->Result<Config,String>{
    parse_settings(text,parent,false)
}
pub(crate) fn shared_key(key:&str)->bool{
    matches!(key,"guest_keymap"|"country"|"utc_offset"|"host_pointer"|"speaker_volume"|"mouse"|"ansi"|"forms_model"|"mhz")
}
pub(crate) fn check_shared(text:&str,parent:&Path)->Result<(),String>{
    parse_settings(text,parent,true).map(|_|())
}
pub(crate) fn valid_session_name(value:&str)->bool{
    (1..=48).contains(&value.len()) && value.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'-'|b'_'))
}

fn parse_settings(text:&str,parent:&Path,general:bool)->Result<Config,String>{
    let mut config=Config{
        #[cfg(any(test, feature = "development"))]
        base:parent.to_path_buf(),
        ..Config::default()
    };
    for (i,line) in text.trim_start_matches('\u{feff}').lines().enumerate(){
        let line=line.trim();
        let line=if let Some(setting)=line.strip_prefix("#@"){setting.trim()}else{
            if line.is_empty()||line.starts_with('#')||line.starts_with(';'){continue;}line
        };
        let (key,value)=line.split_once('=').ok_or_else(||format!("config line {} needs KEY=VALUE",i+1))?;
        let key=key.trim();let value=value.trim();
        let normalized=key.to_ascii_lowercase().replace('-',"_");
        if general && !shared_key(&normalized){
            return Err(format!("general config cannot set {key} on line {}. Use a guest profile.",i+1));
        }
        if key.eq_ignore_ascii_case("program"){
            if value.is_empty()||config.program.is_some(){return Err(format!("invalid or duplicate program on config line {}",i+1));}
            let (outer,inner)=crate::containers::split_container_path(value).map_or((value,None),|(a,b)|(a,Some(b)));
            let path=host_path(outer);let path=if path.is_absolute(){path}else{parent.join(path)};
            let path=path.to_str().ok_or("DOS program path is not Unicode")?;
            config.program=Some(match inner{Some(part)=>format!("{path}::{part}"),None=>path.to_string()});
            continue;
        }
        if key.eq_ignore_ascii_case("args"){
            if config.args.replace(value.to_string()).is_some(){return Err(format!("duplicate args on config line {}",i+1));}
            continue;
        }
        if key.eq_ignore_ascii_case("country"){
            let country=value.parse::<u16>().map_err(|_|format!("invalid country on config line {}",i+1))?;
            if !matches!(country,1|358)||config.country.replace(country).is_some(){return Err(format!("invalid or duplicate country on config line {}",i+1));}
            continue;
        }
        let lower=normalized;
        let once=|seen:bool|if seen{Err(format!("duplicate {key} on config line {}",i+1))}else{Ok(())};
        match lower.as_str(){
            "boot_hd"|"cdrom"|"load_state"=>{
                let slot=match lower.as_str(){"boot_hd"=>&mut config.boot_hd,"cdrom"=>&mut config.cdrom,_=>&mut config.load_state};
                once(slot.is_some())?;
                if value.is_empty(){return Err(format!("empty {key} on config line {}",i+1));}
                let path=parent.join(host_path(value));
                *slot=Some(path.into_os_string().into_string().map_err(|_|format!("{key} path is not Unicode"))?);
                continue;
            },
            "guest_keymap"=>{
                once(config.guest_keymap.is_some())?;
                config.guest_keymap=Some(dos::guest_keymap::Keymap::parse(value)?);
                continue;
            },
            "cow_session"=>{
                once(config.cow_session.is_some())?;
                if !valid_session_name(value){
                    return Err("cow_session needs 1-48 letters (A-Z), digits, underscores or hyphens".into());
                }
                config.cow_session=Some(value.to_owned());continue;
            },
            "cow_copy"=>{once(config.cow_copy.is_some())?;config.cow_copy=Some(boolean(key,value,i+1)?);continue;},
            "separate_terminal"=>{once(config.separate_terminal.is_some())?;config.separate_terminal=Some(boolean(key,value,i+1)?);continue;},
            "cow"=>{once(config.cow.is_some())?;config.cow=Some(boolean(key,value,i+1)?);continue;},
            "cow_persist"=>{once(config.cow_persist.is_some())?;config.cow_persist=Some(boolean(key,value,i+1)?);continue;},
            "mouse"=>{once(config.mouse.is_some())?;config.mouse=Some(boolean(key,value,i+1)?);continue;},
            "ansi"=>{once(config.ansi.is_some())?;config.ansi=Some(boolean(key,value,i+1)?);continue;},
            "net"=>{once(config.net.is_some())?;config.net=Some(boolean(key,value,i+1)?);continue;},
            "headless"|"rust_graphics"|"shell"=>{boolean(key,value,i+1)?;continue;},
            "cpu"=>{
                once(config.cpu.is_some())?;
                config.cpu=Some(crate::address::CpuModel::parse(value).map_err(|e|format!("{e} on config line {}",i+1))?);
                continue;
            },
            "fpu"=>{
                once(config.fpu.is_some())?;
                config.fpu=Some(match value.to_ascii_lowercase().as_str(){"none"=>false,"80387"=>true,_=>return Err(format!("invalid fpu on config line {}",i+1))});
                continue;
            },
            "utc_offset"=>{
                once(config.utc_offset.is_some())?;
                config.utc_offset=Some(parse_offset(value).map_err(|e|format!("{e} on config line {}",i+1))?);
                continue;
            },
            "host_pointer"=>{
                once(config.host_pointer.is_some())?;
                config.host_pointer=Some(HostPointer::parse(value).ok_or_else(||format!("host_pointer must be auto, show or hide on config line {}",i+1))?);
                continue;
            },
            "own_programs"=>{
                once(config.own_programs.is_some())?;
                let v=value.trim_end_matches(':').to_ascii_uppercase();
                config.own_programs=Some(match v.as_bytes(){
                    b"NONE"=>None,
                    [l] if (b'A'..=b'E').contains(l)=>Some(*l),
                    _=>return Err(format!("own_programs must be a drive letter A..E or none on config line {}",i+1)),
                });
                continue;
            },
            "speaker_volume"=>{
                config.speaker_volume=Some(value.parse::<u8>().ok().filter(|v|*v<=100).ok_or_else(||format!("speaker volume must be 0..100 on config line {}",i+1))?);
                continue;
            },
            "forms_model"=>{
                once(config.forms_model.is_some())?;
                config.forms_model=Some(FormsModel::parse(value).ok_or_else(||format!("forms_model must be full, compact or none on config line {}",i+1))?);
                continue;
            },
            "mhz"=>{
                once(config.mhz.is_some())?;
                config.mhz=Some(parse_mhz(value).map_err(|e|format!("{e} on config line {}",i+1))?);
                continue;
            },
            "ram"|"ram_mb"=>{
                once(config.ram_mb.is_some())?;
                config.ram_mb=Some(crate::bios::boot::parse_ram_mb(value).map_err(|e|format!("{e} on config line {}",i+1))?);
                continue;
            },
            "engine"|"com1"=>{
                if value.is_empty(){return Err(format!("empty {key} on config line {}",i+1));}
                continue;
            },
            _=>{},
        }
        if let Some(drive)=lower.strip_prefix("diskset_"){
            let letter=match drive{"a"=>b'A',"b"=>b'B',_=>return Err(format!("disk set needs drive A or B on config line {}",i+1))};
            if value.is_empty()||config.disk_sets.iter().any(|(d,_)|*d==letter){return Err(format!("empty or duplicate disk set on config line {}",i+1));}
            let path=host_path(value);let path=if path.is_absolute(){path}else{parent.join(path)};
            config.disk_sets.push((letter,path));continue;
        }
        let drive=key.trim_end_matches(':').as_bytes();
        if drive.len()!=1||!(b'A'..=b'E').contains(&drive[0].to_ascii_uppercase())||value.is_empty(){return Err(format!("invalid drive on config line {}",i+1));}
        let letter=drive[0].to_ascii_uppercase();
        if config.drives.iter().any(|(d,_)|*d==letter){return Err(format!("duplicate drive on config line {}",i+1));}
        let path=host_path(value);let path=if path.is_absolute(){path}else{parent.join(path)};
        config.drives.push((letter,path));
    }
    if config.boot_hd.is_some() && (config.program.is_some()||config.args.is_some()){
        return Err("boot_hd cannot be combined with program or args".into());
    }
    if config.load_state.is_some(){
        if config.program.is_some()||config.args.is_some(){
            return Err("load_state cannot be combined with program or args".into());
        }
        if config.cpu.is_some()||config.fpu.is_some()||config.ram_mb.is_some(){
            return Err("load_state restores CPU, FPU and RAM from the state file; omit cpu, fpu and ram".into());
        }
    }
    if config.disk_sets.iter().any(|(letter,_)|config.drives.iter().any(|(d,_)|d==letter)){
        return Err("a drive cannot have both a mount and a disk set".into());
    }
    if config.cpu.is_some_and(|c|c.is_486())&&config.fpu==Some(false){
        return Err("fpu cannot be none when cpu is 486dx".into());
    }
    if config.cow_copy==Some(true)&&config.cow_session.is_none(){return Err("cow_copy requires a cow_session name".into());}
    if config.cow_session.is_some()||config.cow_persist==Some(true){
        if config.cow==Some(true)||config.load_state.is_some(){return Err("Persistent disk writes cannot be combined with cow=true or load_state".into());}
    }
    Ok(config)
}
/// The configuration file to use: the explicit one, PILDOS_CONFIG, or
/// ./pildos.conf, and whether it was asked for (a default may be absent).
pub(crate) fn selected_path(explicit:Option<&str>)->(PathBuf,bool){
    let selected=if let Some(path)=explicit{Some(host_path(path))}else{
        std::env::var_os("PILDOS_CONFIG").filter(|p|!p.is_empty()).map(|p|p.to_str().map(host_path).unwrap_or_else(||PathBuf::from(&p)))
    };
    let required=selected.is_some();
    (selected.unwrap_or_else(||PathBuf::from("pildos.conf")),required)
}
/// Check configuration text as `load` would, with paths based on `parent`.
pub(crate) fn check(text:&str,parent:&Path)->Result<(),String>{parse(text,parent).map(|_|())}
pub(crate) fn read_text(path:&Path,required:bool)->Result<Option<String>,String>{
    let meta=match std::fs::metadata(path){
        Ok(meta)=>meta,
        Err(e) if !required && e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),
        Err(e)=>return Err(format!("cannot read {}: {e}",path.display())),
    };
    if meta.len()>32768{return Err(format!("{} is larger than 32 KiB",path.display()));}
    std::fs::read_to_string(path).map(Some).map_err(|e|format!("cannot read {}: {e}",path.display()))
}
pub(crate) fn shared_path(profile:&Path)->(PathBuf,bool){
    let global=std::env::var_os("PIL_CONFIG").filter(|p|!p.is_empty());
    let path=global.as_ref().map(|p|p.to_str().map(host_path).unwrap_or_else(||PathBuf::from(p)))
        .unwrap_or_else(||profile.with_file_name("pil.conf"));
    (path,global.is_some())
}
pub(crate) fn shared_text(profile:&Path)->Result<Option<String>,String>{
    let (path,required)=shared_path(profile);
    if path==profile || matches!((profile.canonicalize(),path.canonicalize()),(Ok(a),Ok(b)) if a==b){
        return Ok(None);
    }
    read_text(&path,required)
}
fn load(explicit:Option<&str>)->Result<Option<Config>,String>{
    let (path,required)=selected_path(explicit);
    let parent=path.parent().unwrap_or(Path::new("."));
    let profile=read_text(&path,required)?.map(|s|parse(&s,parent)
        .map_err(|e|format!("{}: {e}",path.display()))).transpose()?;
    let Some(text)=shared_text(&path)? else{return Ok(profile)};
    let defaults=parse_settings(&text,parent,true)
        .map_err(|e|format!("{}: {e}",shared_path(&path).0.display()))?;
    let mut config=profile.unwrap_or_default();
    config.guest_keymap=config.guest_keymap.or(defaults.guest_keymap);
    config.country=config.country.or(defaults.country);
    config.utc_offset=config.utc_offset.or(defaults.utc_offset);
    config.host_pointer=config.host_pointer.or(defaults.host_pointer);
    config.speaker_volume=config.speaker_volume.or(defaults.speaker_volume);
    config.mouse=config.mouse.or(defaults.mouse);
    config.ansi=config.ansi.or(defaults.ansi);
    config.forms_model=config.forms_model.or(defaults.forms_model);
    config.mhz=config.mhz.or(defaults.mhz);
    Ok(Some(config))
}
pub(crate) fn startup(explicit:Option<&str>)->Result<(String,Option<String>),String>{
    startup_optional(explicit)?.ok_or_else(||"DOS configuration needs #@program=...".to_string())
}
pub(crate) fn startup_optional(explicit:Option<&str>)->Result<Option<(String,Option<String>)>,String>{
    let Some(config)=load(explicit)? else{return Ok(None)};
    Ok(config.program.map(|p|(p,config.args)))
}
/// FPU, mouse, ANSI driver, clock offset, host pointer, speaker volume and forms model for `pil --dos-console`.
pub(crate) fn console_settings(explicit:Option<&str>)->Result<ConsoleSettings,String>{
    let Some(config)=load(explicit)? else{return Ok(ConsoleSettings::default())};
    // Sharing a host directory with a booted OS requires explicit --config.
    let drive_d=config.drives.into_iter().find(|(d,path)|explicit.is_some() && *d==b'D' && path.is_dir()).map(|(_,path)|path);
    // Writable boot media must be selected by an explicit profile.
    let (boot_hd,cdrom,load_state)=if explicit.is_some(){(config.boot_hd,config.cdrom,config.load_state)}else{(None,None,None)};
    Ok(ConsoleSettings{
        cow_copy:explicit.is_some()&&config.cow_copy==Some(true),
        cow_session:if explicit.is_some(){config.cow_session}else{None},
        separate_terminal:explicit.is_some()&&config.separate_terminal==Some(true),
        cow:explicit.is_some()&&config.cow==Some(true),cow_persist:explicit.is_some()&&config.cow_persist==Some(true),boot_hd,cdrom,load_state,guest_keymap:config.guest_keymap,drive_d,cpu:config.cpu,fpu:config.fpu,ram_mb:config.ram_mb,mouse:config.mouse==Some(true),ansi:config.ansi==Some(true),net:config.net==Some(true),utc_offset:config.utc_offset,host_pointer:config.host_pointer,speaker_volume:config.speaker_volume,forms_model:config.forms_model,cpu_khz:config.mhz.flatten()})
}
impl ConsoleSettings{
    /// Only add the configured D folder when exactly one fixed disk precedes it.
    pub(crate) fn boot_folder(&self,folder:Option<String>,drive:u8,has_image:bool)->Option<PathBuf>{
        folder.map(PathBuf::from).or_else(||if (drive==0x80)^has_image{self.drive_d.clone()}else{None})
    }
}
#[cfg(any(test, feature = "development"))]
/// The drive `own_programs` names (default D:) and the report of copying
/// programs/dos next to the configuration into its host folder.
fn refresh(config:&Config,skip:Option<u8>)->Option<(u8,crate::dos_own_programs::Report)>{
    let letter=config.own_programs.unwrap_or(Some(b'D'))?;
    if Some(letter)==skip{return None;}
    let (_,folder)=config.drives.iter().find(|(d,_)|*d==letter)?;
    if !folder.is_dir(){return None;}
    Some((letter,crate::dos_own_programs::refresh(&config.base.join("programs").join("dos"),folder)))
}
#[cfg(any(test, feature = "development"))]
/// Bring the project's own programs on the `own_programs` drive up to date
/// now; a line saying what changed, if anything did.
pub(crate) fn refresh_own_programs(explicit:Option<&str>)->Result<Option<String>,String>{
    let Some(config)=load(explicit)? else{return Ok(None)};
    Ok(refresh(&config,None).and_then(|(letter,report)|report.summary(letter)))
}
pub(crate) fn apply(p:&mut Loaded,explicit:Option<&str>,skip:Option<u8>)->Result<(),String>{
    let Some(config)=load(explicit)? else{return Ok(())};
    #[cfg(any(test, feature = "development"))]
    {refresh(&config,skip);}
    let mut mounts=Vec::new();
    for (letter,path) in config.drives{
        if Some(letter)==skip{continue;}
        let path=path.to_str().ok_or("DOS config path is not Unicode")?;
        mounts.push((letter,dos::session::open_mount_source(path)?));
    }
    let choose_c=p.dos.drive.letter()==b'A'&&mounts.iter().any(|(d,_)|*d==b'C');
    for (letter,source) in mounts{p.dos.drive.mount(letter,source)?;}
    if choose_c{dos::select_startup_drive(p,b'C')?;}
    #[cfg(any(test, feature = "development"))]
    if let Some(letter)=config.own_programs.unwrap_or(Some(b'D')).filter(|&l|p.dos.drive.is_mounted(l)){
        dos::set_environment_path(p,&format!("{}:\\{}",char::from(letter),crate::dos_own_programs::FOLDER))?;
    }
    if let Some(country)=config.country{p.dos.country=country;}
    if config.forms_model==Some(FormsModel::None)&&p.blocks.mode.is_none()&&std::env::var("PIL_PRECOMPILED").unwrap_or_default().is_empty(){
        p.blocks.mode=Some(crate::precompiled::Mode::Off);
    }
    Ok(())
}
/// Ordered installation media used by the persistent Dine session.
pub(crate) fn disk_sets(explicit:Option<&str>)->Result<Vec<(u8,PathBuf)>,String>{
    Ok(load(explicit)?.map_or_else(Vec::new,|config|config.disk_sets))
}

/// Line-preserving editing of a configuration file, for `pil --pildos`.
#[path="config_edit.rs"]
pub(crate) mod edit;

#[cfg(test)]
#[path="../../tests/unit/dos_config.rs"]
mod tests;
