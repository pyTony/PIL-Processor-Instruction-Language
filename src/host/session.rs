//! Interactive DOS session over stdin/stdout for a frontend: one command per
//! line, one JSON reply per line. The frontend draws text and graphics buffers
//! and sends keys; all execution stays in the PIL interpreter and Dine.
use super::*;
use std::io::{BufRead,Write as _};
const MAX_LINE:usize=1024;
fn parse_drive_letter(text:&str)->Option<u8>{
    match text.as_bytes(){
        [l]|[l,b':'] if l.is_ascii_alphabetic()=>Some(l.to_ascii_uppercase()),
        _=>None,
    }
}
pub(crate) fn open_mount_source(path:&str)->Result<Source,String>{
    let normalized=crate::dos_config::host_path(path);let p=normalized.as_path();
    let is_image=p.extension().and_then(|x|x.to_str()).is_some_and(|x|x.eq_ignore_ascii_case("img")||x.eq_ignore_ascii_case("ima"));
    if is_image&&p.is_file(){
        return Ok(Source::Image(std::sync::Arc::new(super::super::containers::mount_fat(p)?)));
    }
    if p.is_dir(){return Ok(Source::Host(p.to_path_buf()));}
    Err(format!("mount {path} is not a folder or .img/.ima image"))
}
#[cfg(any(windows,all(unix,feature="x11"),test))]
#[path="blank_floppy.rs"]
pub(super) mod blank_floppy;
#[path="disk_set.rs"]
mod disk_set;
/// A booted OS discovers fixed disks at startup. The host console closes
/// the current session and flushes its folder before applying a change.
#[derive(Debug,Default)]
pub(crate) enum FolderMenu{
    #[default] Disabled,
    Available,
    Mounted,
    #[cfg_attr(not(any(windows,all(unix,feature="x11"),test)),allow(dead_code))]
    Restart(Option<std::path::PathBuf>),
}
pub struct Session{
    pub(crate) ps2_irq12:u64,pub(crate) com1_irq4:u64,
    pub(crate) folder_menu:FolderMenu,loaded:Option<Loaded>,stop:Stop,steps:usize,started:bool,exceptions:Vec<ExceptionSite>,recent_exceptions:std::collections::VecDeque<ExceptionSite>,ud_seen:std::collections::HashSet<(u8,u16,u32)>,pf_seen:std::collections::HashSet<(u16,u32)>,ud_pending:Vec<ExceptionSite>,exception_count:usize,idle_hint:bool,native_video:bool,backend:Option<Box<dyn InstructionBackend>>,disk_sets:BTreeMap<u8,disk_set::DiskSet>,
    /// The guest's keyboard layout for pasted text in a booted machine.
    pub(crate) keymap:super::guest_keymap::Keymap,
    /// Save-state path and attached host-folder/CD metadata for booted machines.
    pub(crate) state_path:Option<std::path::PathBuf>,
    pub(crate) boot_folder_path:Option<std::path::PathBuf>,
    pub(crate) cdrom_path:Option<std::path::PathBuf>,
    pub(crate) restored_state:bool,
    pub(crate) prompt_save_on_close:bool}
impl Session{
    #[cfg(any(windows,all(unix,feature="x11"),test))]
    pub(crate) fn change_boot_folder(&mut self,dir:Option<std::path::PathBuf>)->Result<(),String>{
        if !matches!(self.folder_menu,FolderMenu::Available|FolderMenu::Mounted){
            return Err("No second hard disk slot available".into());
        }
        if let Some(path)=&dir{
            if !path.is_dir(){return Err(format!("{} is not a folder",path.display()));}
        }else if !matches!(self.folder_menu,FolderMenu::Mounted){
            return Err("No folder mounted".into());
        }
        self.folder_menu=FolderMenu::Restart(dir);
        Ok(())
    }
    /// A fixed disk visible to the program through INT 13h and the AT
    /// controller (not as a DOS drive).
    pub(crate) fn attach_fixed_disk(&mut self,disk:crate::pc::disks::Disk)->Result<(),String>{
        crate::bios::boot::attach_fixed_disk(self.loaded.as_mut().ok_or("session state lost")?,disk)
    }
    pub(crate) fn mount_media(&mut self,letter:u8,path:&str)->Result<String,String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        if p.booted&&matches!(letter,b'A'|b'B'){
            let path=crate::dos_config::host_path(path);
            // Hardware guests cannot see Dine's internal DOS file mounts.
            // Reopen the same writable sector backing used by new_floppy.
            let disk=super::disks::Disk::floppy_file(&path)?;
            crate::bios::disk::set_floppy(p,letter-b'A',Some(disk))?;
        }else{
            let source=open_mount_source(path)?;
            p.dos.drive.mount(letter,source)?;
        }
        self.disk_sets.remove(&letter);Ok(format!("{}: {path}",char::from(letter)))
    }
    pub(crate) fn unmount_media(&mut self,letter:u8)->Result<String,String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        if p.booted&&matches!(letter,b'A'|b'B'){
            crate::bios::disk::set_floppy(p,letter-b'A',None)?;
        }else{p.dos.drive.unmount(letter)?;}
        self.disk_sets.remove(&letter);Ok(format!("{}: unmounted",char::from(letter)))
    }
    #[cfg(any(windows,all(unix,feature="x11")))]
    pub(crate) fn mount_cdrom(&mut self,path:&Path)->Result<String,String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        if !p.booted{return Err("CD-ROM hot-swap is only supported for booted machines".into());}
        let bytes=std::fs::read(path).map_err(|e|format!("{}: {e}",path.display()))?;
        let disk=super::disks::Disk::data_cdrom(bytes)?;
        p.disks.attach(0xe0,disk)?;
        p.ata.notify_cdrom_changed();
        self.cdrom_path=Some(path.to_owned());
        let name=path.file_name().map(|n|n.to_string_lossy().into_owned()).unwrap_or_else(||path.display().to_string());
        Ok(format!("Mounted CD-ROM: {name}"))
    }
    #[cfg(any(windows,all(unix,feature="x11")))]
    pub(crate) fn eject_cdrom(&mut self)->Result<String,String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        if !p.booted{return Err("CD-ROM hot-swap is only supported for booted machines".into());}
        p.disks.cdrom=None;
        p.ata.notify_cdrom_ejected();
        self.cdrom_path=None;
        Ok("Ejected CD-ROM".into())
    }
    pub fn new(loaded:Loaded)->Self{Self{ps2_irq12:0,com1_irq4:0,folder_menu:Default::default(),loaded:Some(loaded),stop:Stop::Budget,steps:0,started:false,exceptions:Vec::new(),recent_exceptions:std::collections::VecDeque::new(),ud_seen:std::collections::HashSet::new(),pf_seen:std::collections::HashSet::new(),ud_pending:Vec::new(),exception_count:0,idle_hint:false,native_video:false,backend:None,disk_sets:BTreeMap::new(),keymap:Default::default(),state_path:None,boot_folder_path:None,cdrom_path:None,restored_state:false,prompt_save_on_close:false}}
    pub(crate) fn set_backend(&mut self,backend:Box<dyn InstructionBackend>){self.backend=Some(backend);}
    /// Install disk one only after the manifest and media have been checked.
    pub(crate) fn disk_set(&mut self,letter:u8,manifest:&Path)->Result<String,String>{
        if !matches!(letter,b'A'|b'B'){return Err("disk sets use floppy drive A: or B:".into());}
        let set=disk_set::DiskSet::read(manifest)?;
        self.insert_set(letter,set)
    }
    /// Native browsing can infer numbered neighbouring images without a manifest.
    #[cfg(any(windows,all(unix,feature="x11"),test))]
    pub(crate) fn floppy_media(&mut self,letter:u8,image:&Path)->Result<String,String>{
        if !matches!(letter,b'A'|b'B'){return Err("disk sets use floppy drive A: or B:".into());}
        if let Some(set)=disk_set::DiskSet::numbered(image)?{return self.insert_set(letter,set);}
        self.mount_media(letter,image.to_str().ok_or("media path is not Unicode")?)
    }
    fn insert_set(&mut self,letter:u8,set:disk_set::DiskSet)->Result<String,String>{
        let path=set.images[0].to_str().ok_or("disk-set path is not Unicode")?;
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        if p.booted{
            // Preserve disk-set's memory-backed installation media policy.
            let bytes=std::fs::read(path).map_err(|e|format!("{path}: {e}"))?;
            let disk=super::disks::Disk::floppy(bytes)?;
            crate::bios::disk::set_floppy(p,letter-b'A',Some(disk))?;
        }else{
            let source=open_mount_source(path)?;
            p.dos.drive.mount(letter,source)?;
        }
        let text=set.description(letter);self.disk_sets.insert(letter,set);Ok(text)
    }
    /// A failed read or busy-drive refusal leaves both media and index intact.
    pub(crate) fn disk(&mut self,letter:u8,selection:Option<&str>)->Result<String,String>{
        let set=self.disk_sets.get(&letter).ok_or("no disk set on this drive")?;
        let Some(selection)=selection else{return Ok(set.description(letter))};
        let index=set.select(selection)?;
        let path=set.images[index].to_str().ok_or("disk-set path is not Unicode")?;
        let loaded=self.loaded.as_mut().ok_or("session state lost")?;
        if loaded.booted{
            // A booted machine's drive A: or B: gets the next diskette, with
            // its change line, as a hand at the drive would do it.
            let bytes=std::fs::read(path).map_err(|e|format!("{path}: {e}"))?;
            loaded.disks.change_floppy(letter-b'A',super::disks::Disk::floppy(bytes)?)?;
        }else{
            let source=open_mount_source(path)?;
            loaded.dos.drive.mount(letter,source)?;
        }
        let set=self.disk_sets.get_mut(&letter).unwrap();set.current=index;Ok(set.description(letter))
    }
    /// A booted machine's diskettes for drive A:, the one in the drive
    /// first: the host's disk keys change among them.
    pub(crate) fn boot_diskettes(&mut self,images:Vec<std::path::PathBuf>)->Result<(),String>{
        if !self.loaded.as_ref().is_some_and(|p|p.booted){return Err("diskettes to change need a booted machine".into());}
        if images.len()>1{self.disk_sets.insert(b'A',disk_set::DiskSet{images,current:0});}
        Ok(())
    }
    /// Keep the executor for the whole session, including across frontend slices.
    #[allow(dead_code)]
    pub(crate) fn with_backend(loaded:Loaded,backend:Box<dyn InstructionBackend>)->Self{
        let mut session=Self::new(loaded);session.backend=Some(backend);session
    }
    pub(crate) fn after_state_load(&mut self){
        self.stop=Stop::Budget;
        self.idle_hint=false;
        self.backend=None;
        self.restored_state=true;
    }
    fn live(&self)->bool{matches!(self.stop,Stop::Budget|Stop::WaitingForInput)}
    /// Runs up to `budget` steps; output already reaches the screen through Dine.
    pub fn run(&mut self,budget:usize)->Result<Vec<u8>,String>{
        if !self.live(){return Ok(Vec::new());}
        self.started=true;
        let loaded=self.loaded.take().ok_or("session state lost")?;
        let mut output=crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
        let mut probe=match self.backend.as_mut(){
            Some(backend)=>run_with_backend_session(loaded,budget,&mut output,Some(backend.as_mut()))?,
            None=>run_with_backend_session(loaded,budget,&mut output,None)?,
        };
        probe.output=output.into_bytes();
        // A hint only: polling programs continue running, but a frontend may
        // reduce its execution rate while the screen is unchanged.
        let polls=probe.instructions.get("DOS INT16/AH01").copied().unwrap_or(0)+probe.instructions.get("DOS INT16/AH11").copied().unwrap_or(0);
        self.idle_hint=probe.completed>=1000&&polls.saturating_mul(200)>probe.completed&&probe.output.is_empty();
        self.ps2_irq12+=probe.ps2_irq12;
        self.com1_irq4+=probe.com1_irq4;
        self.exception_count+=probe.exception_count;
        for site in probe.exceptions{
            self.remember_exception(&site);
            if self.exceptions.len()<64{self.exceptions.push(site);}
        }
        self.steps+=probe.completed;self.stop=probe.stop;self.loaded=Some(probe.loaded);
        Ok(probe.output)
    }
    #[cfg(test)]
    pub fn loaded(&self)->Option<&Loaded>{self.loaded.as_ref()}
    /// The machine, for a host console in this process.
    pub(crate) fn machine(&self)->Option<&Loaded>{self.loaded.as_ref()}
    pub(crate) fn exit_code(&self)->Option<u8>{match self.stop{Stop::Exit(code)=>Some(code),_=>None}}
    pub(crate) fn machine_mut(&mut self)->Option<&mut Loaded>{self.loaded.as_mut()}
    pub(crate) fn steps(&self)->usize{self.steps}
    /// Keep dispatch history opt-in so snapshots preserve block execution.
    pub(crate) fn live_snapshot(&mut self,host_pending:usize)->Result<String,String>{
        self.loaded.as_mut().ok_or("session state lost")?.speaker.enable_vga_trace();
        // A before/after snapshot pair starts a fresh bounded PF logging window.
        self.pf_seen.clear();
        self.snapshot_json(host_pending)
    }
    fn snapshot_json(&self,host_pending:usize)->Result<String,String>{
        let p=self.loaded.as_ref().ok_or("session state lost")?;
        let recent:Vec<ExceptionSite>=self.recent_exceptions.iter().cloned().collect();
        Ok(super::live_diagnostics::capture(p,self.steps,host_pending,self.status().0,&recent))
    }
    /// Sample one scheduled slice. Restore the original ring before any file I/O.
    pub(crate) fn sample_dispatches(&mut self,budget:usize,host_pending:usize)->Result<String,String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        let previous=std::mem::replace(&mut p.history,history::History::new(256));
        let result=self.run(budget.min(256)).and_then(|_|self.snapshot_json(host_pending));
        if let Some(p)=self.loaded.as_mut(){p.history=previous;}
        result
    }
    /// Enable a bounded DOS dispatch ring without taking an initial snapshot.
    /// Native block execution can resume after the trace is disabled.
    pub(crate) fn enable_live_trace(&mut self,capacity:usize)->Result<(),String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        p.history=history::History::new(capacity);
        Ok(())
    }
    /// Observe writes to all B0000h..BFFFFh text display pages, independent
    /// of DOS program and current active text page. Off by default.
    pub(crate) fn start_text_write_watch(&mut self)->Result<(),String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        p.ram.start_text_watch();
        Ok(())
    }
    pub(crate) fn stop_text_write_watch(&mut self)->Result<(),String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        p.ram.stop_text_watch();
        Ok(())
    }
    /// Diagnostic: record writes to the planar columns and rows where stray
    /// lines were seen (see docs/DOS_CONSOLE.md).
    pub(crate) fn start_planar_trace(&mut self)->Result<(),String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        // PIL_PLANAR_MASK=FILE: 640x480 bytes, 2 = a pixel that must not get cyan.
        match std::env::var_os("PIL_PLANAR_MASK"){
            Some(path)=>{
                let mask=std::fs::read(&path).map_err(|e|format!("PIL_PLANAR_MASK: {e}"))?;
                if mask.len()!=640*480{return Err("PIL_PLANAR_MASK must be 307200 bytes (640x480)".into());}
                p.ram.start_planar_mask_trace(mask);
            }
            None=>p.ram.start_planar_trace(vec![6,22,38,49,65],(370,430)),
        }
        Ok(())
    }
    pub(crate) fn stop_planar_trace(&mut self)->Result<(),String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        p.ram.stop_planar_trace();Ok(())
    }
    pub(crate) fn enable_service_trace(&mut self)->Result<(),String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        p.services_trace.enable();p.speaker.enable_pit_trace();p.sb.enable_trace();Ok(())
    }
    pub(crate) fn disable_service_trace(&mut self)->Result<(),String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        p.services_trace.disable();p.sb.disable_trace();Ok(())
    }
    /// Restore the normal execution pipeline when tracing is no longer needed.
    pub(crate) fn disable_live_trace(&mut self)->Result<(),String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        p.history=history::History::default();
        p.speaker.disable_vga_trace();
        Ok(())
    }
    fn remember_exception(&mut self,site:&ExceptionSite){
        if site.vector==14{
            // Routine demand paging is noisy. Log distinct traced sites only,
            // bounded between snapshots; do not crowd out repeated non-PFs.
            if !site.diagnostic.contains(r#""page_fault":"#)
                ||self.pf_seen.len()>=128
                ||!self.pf_seen.insert((site.cs,site.eip)){return;}
            self.ud_pending.push(site.clone());
        }else if self.ud_seen.insert((site.vector,site.cs,site.eip)){
            self.ud_pending.push(site.clone());
        }
        if self.recent_exceptions.len()>=16{self.recent_exceptions.pop_front();}
        self.recent_exceptions.push_back(site.clone());
    }
    /// Drain newly seen delivered exceptions (including opt-in traced #PFs)
    /// so the host console can append them to `PILdos-stops.jsonl`.
    pub(crate) fn drain_new_ud(&mut self)->Vec<ExceptionSite>{
        std::mem::take(&mut self.ud_pending)
    }
    /// Record a stop in the stop log, as `--dos-session` does.
    pub(crate) fn log_stop(&self,logger:&mut stoplog::Logger){
        if self.status().0=="stopped"{if let Some(p)=self.loaded.as_ref(){logger.record(p,"stopped",&self.status().1,self.steps,&self.exceptions,self.exception_count);}}
    }
    /// Queues one key as the BIOS stores it: scan code in the high byte, ASCII low.
    pub fn key(&mut self,ascii:u8,scan:u8)->Result<bool,String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        let word=u16::from(scan)<<8|u16::from(ascii);
        // A program's own INT 09h handler sees the key arrive through IRQ1.
        if keyboard::hooked(p)?{return keyboard::key(p,word);}
        // The BIOS ring stands behind INT 09h only; IRQ1 moved elsewhere
        // with no program handler there is not modelled.
        let vector=p.speaker.pic.keyboard_vector();
        if vector!=0x09{return Err(format!("IRQ1 through INT {vector:02X}h (PIC base moved), which has no program handler, is not modelled"));}
        console::enqueue(p,word)
    }
    /// Before synthetic paste injects another edge, wait for hardware
    /// IRQ1 input to be consumed, not just for space in the scan-code FIFO.
    /// The BIOS-ring path retains its existing send/retry backpressure.
    pub(crate) fn paste_ready(&self)->Result<bool,String>{
        let p=self.loaded.as_ref().ok_or("session state lost")?;
        if !keyboard::hooked(p)?{return Ok(true);}
        Ok(!p.speaker.kbd.full()&&!p.speaker.kbd.pending())
    }
    /// Whether the guest still has unconsumed keyboard input waiting.
    pub(crate) fn repeat_busy(&self,has_bios_word:bool)->bool{
        let Some(p)=self.loaded.as_ref() else{return false;};
        if p.speaker.kbd.pending(){return true;}
        if has_bios_word&&(!p.booted||p.image.real_mode){
            if let Ok((head,tail))=console::ring(p){if head!=tail{return true;}}
        }
        false
    }
    /// The host mouse at Microsoft virtual coordinates X, Y; BUTTONS bit 0/1/2
    /// is left/right/middle.
    pub(crate) fn mouse(&mut self,x:u16,y:u16,buttons:u16)->Result<(),String>{
        self.mouse_signed(i32::from(x),i32::from(y),buttons)
    }
    /// Unclamped signed host mouse coordinates in virtual screen space; keeps
    /// relative mickeys continuous across window/pillarbox borders.
    pub(crate) fn mouse_signed(&mut self,x:i32,y:i32,buttons:u16)->Result<(),String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        let mode=p.ram.load(0x449,MemWidth::Byte).map_err(|e|format!("mouse mode: {e:?}"))?as u8;
        p.dos.mouse.set_vbe_bounds(p.vga.vbe.active.map(|v|(v.width.saturating_sub(1),v.height.saturating_sub(1))));
        p.dos.mouse.host_signed(x,y,buttons&7,mode);Ok(())
    }
    /// Absolute virtual coordinates and button edges without computing mickeys
    /// from coordinate diffs (used when `mouse_raw_delta` provides hardware motion).
    pub(crate) fn mouse_position(&mut self,x:i32,y:i32,buttons:u16)->Result<(),String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        let mode=p.ram.load(0x449,MemWidth::Byte).map_err(|e|format!("mouse mode: {e:?}"))?as u8;
        p.dos.mouse.set_vbe_bounds(p.vga.vbe.active.map(|v|(v.width.saturating_sub(1),v.height.saturating_sub(1))));
        p.dos.mouse.host_position(x,y,buttons&7,mode);Ok(())
    }
    /// Relative hardware mouse deltas for INT 33h mickeys and motion callbacks.
    pub(crate) fn mouse_raw_delta(&mut self,dx:i32,dy:i32)->Result<(),String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        let mode=p.ram.load(0x449,MemWidth::Byte).map_err(|e|format!("mouse mode: {e:?}"))?as u8;
        p.dos.mouse.set_vbe_bounds(p.vga.vbe.active.map(|v|(v.width.saturating_sub(1),v.height.saturating_sub(1))));
        p.dos.mouse.raw_motion(dx,dy,mode);Ok(())
    }
    /// Route relative host pointer motion and buttons (`buttons`: bit 0 left,
    /// bit 1 right) to the active PS/2 mouse when enabled, or to the COM1
    /// Microsoft serial mouse otherwise.
    pub(crate) fn serial_mouse(&mut self,dx:i32,dy:i32,buttons:u16)->Result<(),String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        if p.speaker.ps2_mouse_active(){
            p.speaker.ps2_mouse_motion(dx,dy,buttons);
        }else if let Some(com1)=p.com1.as_mut(){
            com1.mouse_motion(dx,dy,buttons,&mut p.speaker.pic);
        }
        Ok(())
    }
    /// Ctrl+Break. The inner error is a refusal the frontend may show.
    pub(crate) fn ctrl_break(&mut self)->Result<Result<(),String>,String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        let through_irq=keyboard::hooked(p)?||(super::vectors::answered(p,p.speaker.pic.keyboard_vector())?&&super::vectors::reachable(p,0x1b)?);
        if through_irq{
            Ok(if keyboard::ctrl_break(p)?{Ok(())}else{Err("keyboard scan codes still waiting for the program".into())})
        }else{Ok(brk::ctrl_break(p))}
    }
    /// Immediately terminate a running DOS child command as Ctrl-C (kind 1),
    /// unless it hooked an interrupt vector inside its own memory.
    pub(crate) fn stop_child(&mut self)->Result<Result<(),String>,String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        if p.booted||!exec::has_parent(p){return Ok(Err("no DOS child command running".into()));}
        for vector in 0..=0x77u32{
            if matches!(vector,0x22..=0x24){continue;}
            let vec=p.ram.load(vector*4,MemWidth::Dword).map_err(|e|format!("IVT vector read: {e:?}"))?;
            if vec==0{continue;}
            let addr=((vec>>16)*16)+(vec&0xffff);
            if p.dos.arena.owns_address(&p.ram,p.dos.psp,addr)?{
                return Ok(Err("child hooked an interrupt vector; use break".into()));
            }
        }
        let writes=console::flush_writes(p)?;
        console::store(p,&writes)?;
        let flag=p.ram.load(0x471,MemWidth::Byte).map_err(|e|format!("BIOS break flag: {e:?}"))?;
        p.ram.store(0x471,MemWidth::Byte,flag&0x7f).map_err(|e|format!("BIOS break flag: {e:?}"))?;
        p.dos.pending_scan=None;p.dos.line=None;p.dos.flushed=false;p.dos.input_wait=false;
        exec::terminate(p,0,1)?;
        if matches!(files::system_file(p,1),Ok(Some(3))){aux_device::write(p,b"^C\r\n")?;}
        self.stop=Stop::Budget;
        Ok(Ok(()))
    }
    fn key_edge(&mut self,ascii:u8,scan:u8,down:bool)->Result<bool,String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        if keyboard::hooked(p)?{return keyboard::edge(p,u16::from(scan)<<8|u16::from(ascii),down);}
        if down{self.key(ascii,scan)}else{Ok(true)}
    }
    /// Native window input has physical scan codes, independent of BIOS words.
    pub(crate) fn native_key(&mut self,scan:u8,extended:bool,down:bool,word:Option<u16>)->Result<bool,String>{
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        if keyboard::hooked(p)?{return keyboard::physical(p,scan,extended,down,word);}
        // With the built-in BIOS handler, keys enter the ring directly rather
        // than through IRQ1. Keep INT16/AH02's modifier state in that path too.
        super::int09::bios_modifiers(p,scan|if down{0}else{0x80})?;
        if down{if let Some(word)=word{return self.key(word as u8,(word>>8)as u8);}}
        Ok(true)
    }
    /// The active text page as character/attribute pairs, its width and the cursor.
    pub fn screen(&self)->Result<(Vec<u8>,u32,(u32,u32)),String>{
        let (cells,_,columns,_,cursor)=self.screen_with_margin(false,false)?;
        Ok((cells,columns,cursor))
    }
    /// Read the visible text grid, optionally including one extra column on the
    /// right and/or one extra row at the bottom for sub-cell VGA pixel panning.
    pub(crate) fn screen_with_margin(&self,extra_col:bool,extra_row:bool)->Result<(Vec<u8>,usize,u32,u32,(u32,u32)),String>{
        let p=self.loaded.as_ref().ok_or("session state lost")?;
        Self::screen_from_margin(p,None,extra_col,extra_row)
    }
    /// Read the text grid from a specific VRAM byte offset (used by VGA CRTC
    /// `LINE_COMPARE` split-screen, which resets the scanout address to 0).
    pub(crate) fn screen_at_origin(&self,origin_override:u32,extra_col:bool,extra_row:bool)->Result<(Vec<u8>,usize,u32,u32,(u32,u32)),String>{
        let p=self.loaded.as_ref().ok_or("session state lost")?;
        Self::screen_from_margin(p,Some(origin_override),extra_col,extra_row)
    }
    fn screen_from_margin(p:&Loaded,origin_override:Option<u32>,extra_col:bool,extra_row:bool)->Result<(Vec<u8>,usize,u32,u32,(u32,u32)),String>{
        let byte=|at|p.ram.load(at,MemWidth::Byte).map_err(|e|format!("screen read: {e:?}"));
        let word=|at|p.ram.load(at,MemWidth::Word).map_err(|e|format!("screen read: {e:?}"));
        let columns=super::console::shown_mode(p).map_err(|e|format!("screen read: {e:?}"))?.columns;
        // In a booted machine the CRTC start and cursor registers place the
        // page and the cursor, as the display hardware does (the BIOS keeps
        // them in step with its data area at each call).
        let page=if p.booted{0}else{byte(0x462)?&7};
        let frame_vblank=p.speaker.pit_peek().map(|now|crate::pc::ports::retrace_frame(now,p.vga.crtc()));
        let start=p.vga.visible_start(frame_vblank);
        let origin=origin_override.unwrap_or_else(||if p.booted||p.vga.start_override{u32::from(start)*2}else{page*word(0x44c).unwrap_or(0)});
        let base=if word(0x463).unwrap_or(0x3d4)==0x3b4{0xb0000}else{0xb8000};
        let c = p.vga.crtc();
        let lines = (u32::from(c[0x12]) | ((u32::from(c[7]) & 0x02) << 7) | ((u32::from(c[7]) & 0x40) << 3)) + 1;
        let scan = u32::from(c[9] & 0x1f) + 1;
        let double = if c[9] & 0x80 != 0 { 2 } else { 1 };
        let rows = (lines / (scan * double)).clamp(1, 60);
        let fetch_cols = columns + u32::from(extra_col);
        let fetch_rows = rows + u32::from(extra_row);
        let stride = (u32::from(c[19]) * 4).max(columns * 2);
        let stride_cols = (stride / 2).max(columns);
        let mut cells = Vec::with_capacity((fetch_cols * fetch_rows * 2) as usize);
        for row in 0..fetch_rows {
            let row_start = origin + row * stride;
            for i in 0..fetch_cols * 2 {
                cells.push(byte(base + (row_start + i) % 32768)? as u8);
            }
        }
        let cursor=if p.booted||p.vga.cursor_override{let cell=u32::from(p.vga.cursor()).wrapping_sub(origin/2)&0x3fff;((cell/stride_cols)<<8)|(cell%stride_cols)}else{word(0x450+page*2)?};
        if let Some(at)=Self::mouse_cell(p,columns)?{
            let mr=at/(columns as usize*2);
            let mc=(at/2)%(columns as usize);
            let dst=(mr*fetch_cols as usize+mc)*2;
            if dst+1<cells.len(){
                // The software text cursor: the cell's character/attribute word
                // ANDed with the screen mask and XORed with the cursor mask
                // (INT 33h AX=000Ah), on this copy only, never in B800h.
                let (screen,cursor_mask)=p.dos.mouse.text_masks().unwrap();
                let value=(u16::from(cells[dst])|u16::from(cells[dst+1])<<8)&screen^cursor_mask;
                cells[dst]=value as u8;cells[dst+1]=(value>>8)as u8;
            }
        }
        Ok((cells,fetch_cols as usize,columns,rows,(cursor>>8,cursor&0xff)))
    }
    /// The byte offset in `screen` of the cell under a visible software text
    /// mouse cursor, in text modes only.
    fn mouse_cell(p:&Loaded,columns:u32)->Result<Option<usize>,String>{
        if p.vga.vbe.active.is_some(){return Ok(None);}
        let view=p.dos.mouse.view();
        let mode=super::console::shown_mode(p).map_err(|e|format!("screen read: {e:?}"))?.mode&0x7f;
        if !view.visible||!matches!(mode,0..=3|7)||p.dos.mouse.text_masks().is_none(){return Ok(None);}
        // Virtual X spans 640 for 40 and 80 columns alike; rows are 8 high.
        let (column,row)=((u32::from(view.x)*columns/640).min(columns-1),(u32::from(view.y)/8).min(24));
        Ok(Some(((row*columns+column)*2)as usize))
    }
    pub(crate) fn status(&self)->(&'static str,String){
        match &self.stop{
            Stop::Budget=>("running",String::new()),Stop::WaitingForInput=>("waiting_input",String::new()),
            Stop::Exit(code)=>("exit",format!("exit code {code}")),
            Stop::MissingEncoding{key,detail}=>("stopped",format!("missing encoding {key}: {detail}")),
            Stop::Service(m)=>("stopped",format!("unimplemented service: {m}")),
            Stop::Fault(m)=>("stopped",format!("fault: {m}")),Stop::Boundary(m)=>("stopped",format!("boundary: {m}")),
            Stop::Monitor(m)=>("stopped",format!("monitor stop: {m}")),
        }
    }
    /// The reply line; it hands the frontend what the program sent to COM1
    /// since the last reply.
    fn reply(&mut self,seq:u64,ok:bool,text:&str,output:&[u8])->Result<String,String>{
        let com1:String=self.loaded.as_mut().and_then(|p|p.com1.as_mut()).map_or(Vec::new(),|s|std::mem::take(&mut s.tx)).iter().map(|b|format!("{b:02x}")).collect();
        let(cells,columns,(row,column))=self.screen()?;let(status,detail)=self.status();
        let hex:String=cells.iter().map(|b|format!("{b:02x}")).collect();
        let cs=self.loaded.as_ref().map(|p|p.selectors[SegmentRegister::Cs.index()]).unwrap_or(0);
        let diagnostic=self.loaded.as_ref().map(|p|{
            let mut bytes=Vec::new();
            for n in 0..15{match p.image.fetch_signature(&p.ram,p.cpu.eip,n+1){Ok(b)=>bytes.push(b[n as usize]),Err(_)=>break}}
            format!("\"instruction_bytes\":\"{}\",\"registers\":{:?},\"selectors\":{:?},\"eflags\":{},\"msw\":{}",bytes.iter().map(|b|format!("{b:02X}")).collect::<Vec<_>>().join(" "),p.cpu.regs,p.selectors,p.cpu.eflags,p.image.msw)
        }).unwrap_or_else(||"\"instruction_bytes\":\"\"".into());
        // Native graphics sample VRAM directly; preserve JSON frames for other clients.
        let native_video=self.native_video;
        let native_graphics=native_video&&self.loaded.as_ref()
            .is_some_and(|p|p.vga.vbe.active.is_some()
                ||p.ram.load(0x449,MemWidth::Byte).is_ok_and(|mode|matches!(mode,4|5|6|0x0d|0x0e|0x10|0x12|0x13)));
        let graphics=if native_video{String::new()}else{self.loaded.as_ref().and_then(super::planar::mode13_snapshot).map_or(String::new(),|g|format!(",\"graphics13\":\"{g}\",\"palette\":\"{}\"",self.loaded.as_ref().unwrap().vga.palette_hex()))};
        let cga=if native_video{String::new()}else{self.loaded.as_ref().and_then(|p|match p.ram.load(0x449,MemWidth::Byte).ok(){
            Some(bios_mode @ (4|5|6))=>{let mode=if bios_mode==6{6}else if p.vga.cga_mode()&4!=0{5}else{4};Some(format!(",\"graphics_cga\":\"{}\",\"cga_mode\":{mode},\"cga_color\":{}",
                p.ram.bytes()[0xb8000..0xbc000].iter().map(|b|format!("{b:02x}")).collect::<String>(),p.vga.cga_color()))},
            _=>None,
        }).unwrap_or_default()};
        // 16-colour planar modes: each plane's used bytes, then the 16 RGB colours.
        let planar=if native_video{String::new()}else{self.loaded.as_ref().and_then(super::planar::snapshot).map(|(mode,g,planes,rgb)|
            format!(",\"graphics_planar\":\"{planes}\",\"planar_mode\":{mode},\"planar_width\":{},\"planar_height\":{},\"planar_rgb\":\"{rgb}\"",g.width,g.height)).unwrap_or_default()};
        let raw_keyboard=self.loaded.as_ref().is_some_and(|p|keyboard::hooked(p).unwrap_or(false));
        let eip=self.loaded.as_ref().map(|p|p.cpu.eip).unwrap_or(0);
        // The speaker: times it was switched on so far, and its tone now (0 off).
        let(beeps,tone)=self.loaded.as_ref().map_or((0,0),|p|(p.speaker.beeps,p.speaker.tone()));
        let(blocks,native)=match(self.backend.as_ref(),self.loaded.as_ref()){
            (Some(b),Some(p))=>{let(bb,bn)=b.block_stats();(bb+p.blocks.blocks,bn+p.blocks.native_instructions)},
            (Some(b),None)=>b.block_stats(),
            (None,Some(p))=>(p.blocks.blocks,p.blocks.native_instructions),
            (None,None)=>(0,0),
        };
        let single=match(self.backend.as_ref(),self.loaded.as_ref()){
            (Some(b),Some(p))=>b.single_stats()+p.blocks.single_instructions,
            (Some(b),None)=>b.single_stats(),
            (None,Some(p))=>p.blocks.single_instructions,
            (None,None)=>0,
        };
        let interpreted=self.backend.as_ref().and_then(|b|b.reference_stats()).unwrap_or_else(||self.loaded.as_ref().map_or(0,|p|p.blocks.interpreted_instructions));
        let application=self.backend.as_ref().map_or_else(String::new,|b|b.diagnostics());
        // Returns from block chains to the DOS loop (no chains with a backend).
        let block_runs=match(self.backend.as_ref(),self.loaded.as_ref()){
            (Some(b),Some(p))=>b.block_stats().0+p.blocks.runs,
            (Some(b),None)=>b.block_stats().0,
            (None,Some(p))=>p.blocks.runs,
            (None,None)=>0,
        };
        let mode_control=self.loaded.as_ref().map_or(0x29,|p|p.vga.cga_mode());
        let native_total=native+single;
        let compare_branches=self.loaded.as_ref().map_or(0,|p|p.blocks.compare_branches);
        let diagnostic=format!("\"video_enabled\":{},\"text_blink\":{},\"cga_mode_control\":{mode_control},{diagnostic},\"native_blocks\":{blocks},\"native_compare_branches\":{compare_branches},\"native_block_runs\":{block_runs},\"native_block_instructions\":{native},\"native_single_instructions\":{single},\"native_total_instructions\":{native_total},\"interpreter_instructions\":{interpreted}{application}",mode_control&8!=0,mode_control&0x20!=0);
        let cpu_model=self.loaded.as_ref().map_or("386",|p|p.image.cpu_model.name());
        let fpu_present=self.loaded.as_ref().is_some_and(|p|p.fpu.available());
        let ram_mb=self.loaded.as_ref().map_or(crate::bios::boot::DEFAULT_RAM_MB as usize,|p|p.ram.bytes().len()/(1024*1024));
        let com1_wait=matches!(self.stop,Stop::WaitingForInput)&&self.loaded.as_ref().is_some_and(services::stdin_aux);
        let view=self.loaded.as_ref().map(|p|p.dos.mouse.view());
        let (present,active,visible,mx,my,max_x,max_y)=view.map_or((false,false,false,0,0,639,199),|v|(v.present,v.active,v.visible,v.x,v.y,v.max_x,v.max_y));
        // Text modes: the session already applied the text cursor masks.
        let drawn=self.loaded.as_ref().is_some_and(|p|Self::mouse_cell(p,columns).ok().flatten().is_some());
        // Graphics cursor from AX=0009h: hot spot, then 16 screen-mask and
        // 16 cursor-mask rows (high bit leftmost) as little-endian words.
        let shape=self.loaded.as_ref().and_then(|p|p.dos.mouse.shape()).map_or(String::new(),|(hx,hy,rows)|
            format!(",\"mouse_hotspot\":[{hx},{hy}],\"mouse_shape\":\"{}\"",rows.iter().map(|w|format!("{:02x}{:02x}",w&0xff,w>>8)).collect::<String>()));
        let video_watch=self.loaded.as_ref().map_or_else(||r#"{\"enabled\":false}"#.to_string(),|p|p.ram.video_watch_json());
        let mode_sets=self.loaded.as_ref().map_or(0,|p|p.vga.mode_sets);
        let diagnostic=format!("{diagnostic},\"video_writes\":{video_watch},\"video_mode_sets\":{mode_sets},\"native_graphics\":{native_graphics},\"cpu_model\":\"{cpu_model}\",\"fpu_present\":{fpu_present},\"ram_mb\":{ram_mb},\"mouse_present\":{present},\"mouse_active\":{active},\"mouse_visible\":{visible},\"mouse_drawn\":{drawn},\"mouse_x\":{mx},\"mouse_y\":{my},\"mouse_max_x\":{max_x},\"mouse_max_y\":{max_y}{shape}");
        Ok(format!("{{\"protocol\":1,\"buffered_run\":true,\"key_edges\":true,\"raw_keyboard\":{raw_keyboard},\"seq\":{seq},\"ok\":{ok},\"text\":{},\"status\":\"{status}\",\"detail\":{},\"steps\":{},\"idle_hint\":{},\"com1_wait\":{com1_wait},\"cs\":{cs},\"eip\":{eip},{diagnostic},\"columns\":{columns},\"cursor\":[{row},{column}],\"screen\":\"{hex}\"{graphics}{cga}{planar},\"beeps\":{beeps},\"tone\":{tone},\"com1\":\"{com1}\",\"output\":{}}}",
            quote(text),quote(&detail),self.steps,self.idle_hint,quote(&crate::dos_encoding::decode(output))))
    }
    /// One protocol command: `run N`, `key ASCII SCAN`, `break`, `clock OFFSET`, `snapshot` or `quit`.
    pub fn command(&mut self,seq:u64,line:&str)->Result<(String,bool),String>{
        let words:Vec<&str>=line.split_whitespace().collect();
        // Execute without serializing a framebuffer. The frontend requests a
        // full snapshot when it is ready to present the latest buffered state.
        if let ["run",n,"buffered"]=words.as_slice(){
            if let Ok(n)=n.parse::<usize>(){if (1..=MAX_STEPS).contains(&n){
                let output=self.run(n)?;let(status,detail)=self.status();
                let p=self.loaded.as_mut().ok_or("session state lost")?;
                let com1= p.com1.as_mut().map_or(Vec::new(),|s|std::mem::take(&mut s.tx));
                let hex:String=com1.iter().map(|b|format!("{b:02x}")).collect();
                return Ok((format!("{{\"protocol\":1,\"seq\":{seq},\"ok\":true,\"frame_pending\":true,\"status\":\"{status}\",\"detail\":{},\"steps\":{},\"idle_hint\":{},\"beeps\":{},\"tone\":{},\"com1\":\"{hex}\",\"output\":{}}}",quote(&detail),self.steps,self.idle_hint,p.speaker.beeps,p.speaker.tone(),quote(&crate::dos_encoding::decode(&output))),false));
            }}
        }
        let mut output=Vec::new();
        let(ok,text,quit)=match words.as_slice(){
            []|["snapshot"]=>(true,String::new(),false),
            ["cpu",mode] if crate::address::CpuModel::parse(mode).is_ok()=>{
                if self.started{(false,"CPU selection requires a fresh session before the first run".into(),false)}
                else{
                    let p=self.loaded.as_mut().ok_or("session state lost")?;
                    p.select_cpu(crate::address::CpuModel::parse(mode)?)?;
                    (true,format!("CPU: {}",p.image.cpu_model.name()),false)
                }
            },
            ["cpu",..]=>(false,"cpu requires 386, 486dx, 586 or 686".into(),false),
            ["fpu",mode @ ("none"|"80387")]=>{
                if self.started{(false,"FPU selection requires a fresh session before the first run".into(),false)}
                else{
                    let p=self.loaded.as_mut().ok_or("session state lost")?;
                    p.select_fpu(*mode=="80387")?;
                    (true,format!("FPU: {}",p.fpu.name()),false)
                }
            },
            ["fpu",..]=>(false,"fpu requires none or 80387".into(),false),
            ["ram",value]=>{
                if self.started{(false,"RAM selection requires a fresh session before the first run".into(),false)}
                else{
                    match crate::bios::boot::parse_ram_mb(value){
                        Ok(mb)=>{
                            let p=self.loaded.as_mut().ok_or("session state lost")?;
                            p.select_ram_mb(mb)?;
                            (true,format!("RAM: {mb} MiB"),false)
                        },
                        Err(e)=>(false,e,false),
                    }
                }
            },
            ["ram",..]=>(false,"ram requires 2..=1024 MiB".into(),false),
            // Explicit opt-in while callbacks and custom cursors are incomplete.
            // Never advertise a mouse to an existing DOS app by surprise.
            ["mouse","on"]=>{
                if self.started{(false,"mouse on requires a fresh session before the first run".into(),false)}
                else{
                    let p=self.loaded.as_mut().ok_or("session state lost")?;
                    if p.booted{
                        if p.com1.is_none(){serial::attach(p)?;}
                        p.com1.as_mut().unwrap().attach_mouse();
                        (true,"Serial mouse enabled on COM1".into(),false)
                    }else{
                        let vector=p.ram.load(0x33*4,MemWidth::Dword).map_err(|e|format!("mouse IVT read: {e:?}"))?;
                        if vector!=0 && vector!=vectors::entry(0x33){
                            (false,"INT 33h already belongs to another mouse handler".into(),false)
                        }else{
                            p.ram.store(0x33*4,MemWidth::Dword,vectors::entry(0x33))
                                .map_err(|e|format!("mouse IVT write: {e:?}"))?;
                            p.dos.mouse.enable(vector);(true,"DOS mouse enabled".into(),false)
                        }
                    }
                }
            },
            // X/Y are Microsoft virtual mouse coordinates; BUTTONS bit 0/1/2
            // represents left/right/middle. Events never enter the BIOS key ring.
            ["mouse",x,y,buttons]=>match(x.parse::<u16>(),y.parse::<u16>(),buttons.parse::<u16>()){
                (Ok(x),Ok(y),Ok(buttons)) if buttons<=7=>{self.mouse(x,y,buttons)?;(true,String::new(),false)},
                _=>(false,"mouse needs X Y BUTTONS (0..7)".into(),false),
            },
            ["run",n]=>match n.parse::<usize>(){
                Ok(n) if (1..=MAX_STEPS).contains(&n)=>{output=self.run(n)?;(true,String::new(),false)},
                _=>(false,"run budget must be 1..1000000".into(),false),
            },
            [direction @ ("keydown"|"keyup"),a,s]=>match(a.parse::<u8>(),s.parse::<u8>()){
                (Ok(a),Ok(s))=>if self.key_edge(a,s,*direction=="keydown")?{(true,String::new(),false)}else{(false,"keyboard scan codes still waiting for the program".into(),false)},
                _=>(false,"key edge needs ASCII and scan code bytes".into(),false),
            },
            ["key",a,s]=>match(a.parse::<u8>(),s.parse::<u8>()){
                (Ok(a),Ok(s))=>if self.key(a,s)?{(true,String::new(),false)}else{(false,"BIOS keyboard buffer full".into(),false)},
                _=>(false,"key needs ASCII and scan code bytes".into(),false),
            },
            // `shift FLAGS`: the shift keys held now, as BIOS 0040:0017 bits 0-3
            // (right Shift, left Shift, Ctrl, Alt); the toggle bits are kept.
            ["shift",flags]=>match flags.parse::<u8>(){
                Ok(flags) if flags<16=>{
                    let p=self.loaded.as_mut().ok_or("session state lost")?;
                    let old=p.ram.load(0x417,MemWidth::Byte).map_err(|e|format!("keyboard flags: {e:?}"))?as u8;
                    p.ram.store(0x417,MemWidth::Byte,u32::from(old&0xf0|flags)).map_err(|e|format!("keyboard flags: {e:?}"))?;
                    (true,String::new(),false)
                },
                _=>(false,"shift needs flags 0..15".into(),false),
            },
            // `clock OFFSET`: run the clock on host time, OFFSET seconds east of UTC.
            ["clock",offset]=>match offset.parse::<i64>(){
                Ok(offset) if offset.abs()<=14*3600=>{self.loaded.as_mut().ok_or("session state lost")?.clock_offset=Some(offset);(true,String::new(),false)},
                _=>(false,"clock needs a UTC offset in seconds (-50400..50400)".into(),false),
            },
            // `rtc-year YEAR`: the RTC and DOS's date run in YEAR from today's
            // month, day and time (after `clock`).
            ["rtc-year",year]=>match year.parse::<u32>(){
                Ok(year)=>match self.loaded.as_mut().ok_or("session state lost")?.set_rtc_year(year){Ok(())=>(true,String::new(),false),Err(e)=>(false,e,false)},
                _=>(false,"rtc-year needs a year (1980..2099)".into(),false),
            },
            // `guest-keymap NAME`: the guest's keyboard layout (us, uk, fi) for
            // text pasted into a booted machine.
            ["guest-keymap",name]=>match super::guest_keymap::Keymap::parse(name){
                Ok(map)=>{self.keymap=map;(true,String::new(),false)},
                Err(e)=>(false,e,false),
            },
            // `country CODE`: the DOS country, as AH38 with DX=FFFFh would set it.
            ["country",code]=>match code.parse::<u16>(){
                Ok(code) if COUNTRIES.contains(&code)=>{self.loaded.as_mut().ok_or("session state lost")?.dos.country=code;(true,String::new(),false)},
                _=>(false,"country needs 1 or 358".into(),false),
            },
            // `ansi on`: load the ANSI.SYS-style CON driver, as DEVICE=ANSI.SYS would.
            // Diagnostics are opt-in to preserve normal Termux performance.
            ["video-watch","on"]=>{
                self.loaded.as_mut().ok_or("session state lost")?.ram.start_video_watch();
                (true,"Video write counter enabled".into(),false)
            },
            ["video-watch","off"]=>{
                self.loaded.as_mut().ok_or("session state lost")?.ram.stop_video_watch();
                (true,"Video write counter disabled".into(),false)
            },
            ["ansi","on"]=>{super::console::ansi::install(self.loaded.as_mut().ok_or("session state lost")?)?;(true,String::new(),false)},
            ["console","com1"]=>{
                let p=self.loaded.as_mut().ok_or("session state lost")?;
                if self.steps!=0{return Err("console com1 must be selected before execution".into());}
                if p.com1.is_none(){return Err("COM1 is not attached".into());}
                let table=u32::from(p.dos.psp)*16+0x18;
                p.ram.check_write(table,MemWidth::Word).map_err(|e|format!("console handles: {e:?}"))?;
                p.ram.store(table,MemWidth::Word,0x0303).map_err(|e|format!("console handles: {e:?}"))?;
                p.com1.as_mut().unwrap().info|=0x23;
                (true,String::new(),false)
            },
            // Media selection is a host operation; it does not run the guest.
            ["diskset",drive,..]=>{
                let path=line.trim_start().strip_prefix("diskset").unwrap_or("").trim_start().strip_prefix(drive).unwrap_or("").trim();
                let result=match parse_drive_letter(drive){
                    Some(letter) if !path.is_empty()=>self.disk_set(letter,&crate::dos_config::host_path(path)),
                    _=>Err("diskset needs A or B and a manifest path".into()),
                };
                match result{Ok(text)=>(true,text,false),Err(e)=>(false,e,false)}
            },
            ["disk",drive]|["disk",drive,_]=>{
                let selection=line.split_whitespace().nth(2);
                let result=match parse_drive_letter(drive){Some(letter)=>self.disk(letter,selection),None=>Err("disk needs A or B and optionally next, prev or a disk number".into())};
                match result{Ok(text)=>(true,text,false),Err(e)=>(false,e,false)}
            },
            // `mount DRIVE PATH`: mount or replace drive A..E with a host folder or .img/.ima image.
            ["mount",drive,..]=>{
                let path=line.trim_start().strip_prefix("mount").unwrap_or("").trim_start().strip_prefix(drive).unwrap_or("").trim();
                match parse_drive_letter(drive){
                    Some(letter) if !path.is_empty()=>{
                        match self.mount_media(letter,path){
                            Ok(text)=>(true,text,false),
                            Err(e)=>(false,e,false),
                        }
                    },
                    _=>(false,"mount needs drive A..E and a folder or .img/.ima path".into(),false),
                }
            },
            ["mount"]=>(false,"mount needs drive A..E and a folder or .img/.ima path".into(),false),
            // `unmount DRIVE`: detach drive A..E when no files are open on it.
            ["unmount",drive]=>match parse_drive_letter(drive){
                Some(letter)=>{
                    match self.unmount_media(letter){
                        Ok(text)=>(true,text,false),
                        Err(e)=>(false,e,false),
                    }
                },
                None=>(false,"unmount needs drive A..E".into(),false),
            },
            ["unmount"]=>(false,"unmount needs drive A..E".into(),false),
            // `com1 HEX`: bytes arriving at COM1 from the host terminal.
            ["com1",hex]=>match(0..hex.len()).step_by(2).map(|i|hex.get(i..i+2).and_then(|b|u8::from_str_radix(b,16).ok())).collect::<Option<Vec<u8>>>(){
                Some(bytes) if !bytes.is_empty()=>{
                    let p=self.loaded.as_mut().ok_or("session state lost")?;
                    let pic=&mut p.speaker.pic;
                    match p.com1.as_mut(){
                        Some(port)=>{port.rx.extend(bytes);port.update_irq(pic);(true,String::new(),false)},
                        None=>(false,"COM1 is not attached".into(),false),
                    }
                },
                _=>(false,"com1 needs bytes in hex".into(),false),
            },
            // `break`: Ctrl+Break, as the BIOS and DOS's INT 1Bh handler take it.
            // When the program owns INT 09h or INT 1Bh, Ctrl and Scroll Lock
            // arrive through IRQ1 and the BIOS keyboard handler calls INT 1Bh.
            ["break"]=>match self.ctrl_break()?{
                Ok(())=>(true,String::new(),false),
                Err(message)=>(false,message,false),
            },
            ["stop-child"]=>match self.stop_child()?{
                Ok(())=>(true,"child command stopped".into(),false),
                Err(message)=>(false,message,false),
            },
            ["quit"]=>(true,String::new(),true),
            _=>(false,format!("unknown command: {line}"),false),
        };
        Ok((self.reply(seq,ok,&text,&output)?,quit))
    }
}
pub(crate) fn quote(text:&str)->String{crate::pc::json_quote(text)}
/// `--dos-session [--mount DIR] [--args TEXT] PATH`: PATH is a file or
/// IMAGE::INNER inside a container. A FAT16 image becomes read-only drive C:
/// and DIR the next drive; TEXT is the program's command line.
pub fn serve(path:&str,mount:Option<&str>,args:Option<&str>,log_path:&str,config:Option<&str>,fpu_mode:Option<&str>,cpu_mode:Option<&str>,ram_mb:Option<u32>)->Result<(),String>{
    let mut logger=stoplog::Logger::new(log_path,path);
    let mut session=open(path,mount,args,config,fpu_mode,cpu_mode,ram_mb)?;
    serve_session(&mut session,&mut logger)
}
#[cfg(feature="dine-library")]
pub(crate) fn serve_native(mut session:Session,name:&str)->Result<(),String>{
    let mut logger=stoplog::Logger::new("",name);serve_session(&mut session,&mut logger)
}
/// Load PATH (a file or IMAGE::INNER) with its drives, configuration, FPU
/// choice, command line and COM1, as `--dos-session` and `--dos-console` do.
pub(crate) fn open(path:&str,mount:Option<&str>,args:Option<&str>,config:Option<&str>,fpu_mode:Option<&str>,cpu_mode:Option<&str>,ram_mb:Option<u32>)->Result<Session,String>{
    if Path::new(path).extension().is_some_and(|e|e=="pilapp"){return crate::native_application::open(path,mount,args,config,fpu_mode,cpu_mode,ram_mb);}
    let _span=crate::profile::span("dos_session_open");
    let containers=super::super::containers::split_container_path(path);
    let mut drives=Vec::new();let mut inner=None;
    let bytes=match containers{
        Some((container,entry))=>{
            let is_image=Path::new(container).extension().and_then(|x|x.to_str()).is_some_and(|x|x.eq_ignore_ascii_case("img")||x.eq_ignore_ascii_case("ima"));
            if is_image{
                let tree=std::sync::Arc::new(super::super::containers::mount_fat(Path::new(container))?);
                let bytes=tree.read_entry(entry)?.as_ref().clone();
                drives.push(Source::Image(tree));inner=Some(entry);
                bytes
            }else{
                super::super::containers::read_entry(Path::new(container),entry)?
            }
        },
        None=>read_file(Path::new(path))?,
    };
    if let Some(mount)=mount{drives.push(open_mount_source(mount)?);}
    // Z: holds files in memory for the session, and TEMP points there.
    drives.push(Source::Memory(MemDir::default()));
    let loaded=load_with_drives(&bytes,path,drives,inner)?;
    let skip=mount.map(|_|if inner.is_some(){b'D'}else{b'C'});
    configured(loaded,args,config,skip,fpu_mode,cpu_mode,ram_mb)
}
/// Common configuration for file-backed and embedded guest sessions.
pub(crate) fn configured(mut loaded:Loaded,args:Option<&str>,config:Option<&str>,skip:Option<u8>,fpu_mode:Option<&str>,cpu_mode:Option<&str>,ram_mb:Option<u32>)->Result<Session,String>{
    crate::dos_config::apply(&mut loaded,config,skip)?;
    let ram_mb=match ram_mb{Some(mb)=>Some(mb),None=>crate::dos_config::console_settings(config)?.ram_mb};
    if let Some(mb)=ram_mb{loaded.select_ram_mb(mb)?;}
    if let Some(mode)=cpu_mode{
        loaded.select_cpu(crate::address::CpuModel::parse(mode)?)?;
    }
    if let Some(mode)=fpu_mode{
        match mode{"none"=>loaded.select_fpu(false)?,"80387"=>loaded.select_fpu(true)?,_=>return Err("FPU must be none or 80387".into())}
    }
    if let Some(args)=args{set_command_tail(&mut loaded,args)?;}
    serial::attach(&mut loaded)?;
    // Extenders can reflect INT 33h through the IVT even with no mouse.
    // Make the existing absent-driver response callable in DOS sessions.
    if loaded.ram.load(0x33*4,MemWidth::Dword)==Ok(0){
        loaded.ram.store(0x33*4,MemWidth::Dword,vectors::entry(0x33))
            .map_err(|e|format!("mouse IVT write: {e:?}"))?;
    }
    let mut session=Session::new(loaded);
    for (letter,manifest) in crate::dos_config::disk_sets(config)?{session.disk_set(letter,&manifest)?;}
    Ok(session)
}
fn serve_session(session:&mut Session,logger:&mut stoplog::Logger)->Result<(),String>{
    // The normal interpreted pil.exe owns opt-in Win32 graphics, not Python.
    #[cfg(windows)]
    let mut desktop=std::env::var("DINE_VIDEO").ok()
        .filter(|mode|matches!(mode.to_ascii_lowercase().as_str(),"window"|"desktop"))
        .map(|_|crate::dine_display::Display::new());
    #[cfg(windows)]
    {session.native_video=desktop.is_some();}
    #[cfg(windows)]
    let mut last_video=std::time::Instant::now()-std::time::Duration::from_millis(40);
    #[cfg(windows)]
    let mut last_bda_mode:Option<u32>=None;
    #[cfg(windows)]
    let mut last_mode_sets:u64=0;
    #[cfg(windows)]
    crate::dine_display::debug_log(&format!("DOS session started: DINE_VIDEO={:?}, native_window={}",
        std::env::var("DINE_VIDEO").ok(),desktop.is_some()));
    let stdin=std::io::stdin();let mut stdout=std::io::stdout();
    let(first,_)=session.command(0,"snapshot")?;writeln!(stdout,"{first}").map_err(|e|e.to_string())?;stdout.flush().map_err(|e|e.to_string())?;
    for(seq,line)in stdin.lock().lines().enumerate(){
        let line=line.map_err(|e|e.to_string())?;
        #[cfg(windows)]
        let mut native_mouse_dirty=false;
        #[cfg(windows)]
        if let Some(display)=desktop.as_ref(){
            let events=display.drain_mouse_events();
            if !events.is_empty(){
                if let Some(p)=session.loaded.as_mut(){
                    let mode=p.ram.load(0x449,MemWidth::Byte).unwrap_or(3) as u8;
                    p.dos.mouse.set_vbe_bounds(p.vga.vbe.active.map(|v|(v.width.saturating_sub(1),v.height.saturating_sub(1))));
                    for (x,y,buttons) in events {
                        p.dos.mouse.host(x,y,buttons,mode);
                    }
                    native_mouse_dirty=p.dos.mouse.view().visible;
                }
            }
        }
        let(reply,quit)=if line.len()>MAX_LINE{(session.reply(seq as u64+1,false,"command line too long",&[])?,false)}else{session.command(seq as u64+1,&line)?};
        #[cfg(windows)]
        let (mode_changed,mode_sets_changed)=if let Some(p)=session.loaded.as_ref(){
            let mode=p.ram.load(0x449,MemWidth::Byte).ok();
            let mode_changed=mode!=last_bda_mode;
            if mode_changed{
                crate::dine_display::debug_log(&format!(
                    "BDA video mode changed: previous={last_bda_mode:?} current={mode:?}; steps={} status={}",
                    session.steps,session.status().0));
                last_bda_mode=mode;
            }
            let mode_sets=p.vga.mode_sets;
            let mode_sets_changed=mode_sets!=last_mode_sets;
            last_mode_sets=mode_sets;
            (mode_changed,mode_sets_changed)
        }else{(false,false)};
        #[cfg(windows)]
        let reply=if let Some(display)=desktop.as_mut(){
            let waiting=session.status().0=="waiting_input";
            if waiting||native_mouse_dirty||mode_changed||mode_sets_changed||last_video.elapsed()>=std::time::Duration::from_millis(33){
                if let Some(p)=session.loaded.as_ref(){
                    display.update(p,waiting);
                    last_video=std::time::Instant::now();
                }
            }
            // Host window close is not a guest DOS exit.
            if display.window_closed(){
                format!("{},\"native_window_closed\":true}}",reply.strip_suffix('}').unwrap_or(&reply))
            }else{reply}
        }else{reply};
        if session.status().0=="stopped"{if let Some(p)=session.loaded.as_ref(){logger.record(p,"stopped",&session.status().1,session.steps,&session.exceptions,session.exception_count);}}
        writeln!(stdout,"{reply}").map_err(|e|e.to_string())?;stdout.flush().map_err(|e|e.to_string())?;
        if quit{break;}
    }
    Ok(())
}

