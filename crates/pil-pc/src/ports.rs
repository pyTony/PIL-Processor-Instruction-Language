//! DOS ISA port devices: PC speaker, Sound Blaster PCM and AT peripherals.
//! The PC speaker ports, answered on the host as INT services are: PIT
//! channel 2 (count at 42h, mode at 43h) sets the tone and port 61h bits 0
//! and 1 gate it to the speaker. The CMOS clock and setup bytes read through
//! ports 70h (index) and 71h (data). Byte IN and OUT only; any other port, a
//! word access, unsupported CMOS writes or unsupported PIT use stops the run.
//! Channel 0 supports binary modes 0/2/3/4; channel 2 has timed binary modes
//! 0/2/3 and latched reads. Port 3DAh (and 3BAh) reports video status.
//! Writes to the AT coprocessor ports F0h (clear busy) and F1h (reset) are
//! taken; reads from them stop.
use super::*;
#[path="secondary_dma.rs"]
mod secondary_dma;
#[path="pit.rs"]
mod pit;
#[path="vga_trace.rs"]
mod vga_trace;
#[path="string_io.rs"]
pub mod string_io;
pub use string_io::{access as string_access,io as string_io,Error as StringError};
#[path="pic.rs"]
pub mod pic;
#[path="speaker_wave.rs"]
pub mod wave;
/// PIT input clock in Hz.
pub static IGNORE_UNASSIGNED_OUT:std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(false);

struct RomPortCapture {
    port: u16,
    output: std::io::BufWriter<std::fs::File>,
}

thread_local! {
    // Capture belongs to a single, synchronous ROM run, not to the CPU or
    // persistent PC hardware state. Concurrent runs on other threads are isolated.
    static ROM_PORT_CAPTURE: std::cell::RefCell<Option<RomPortCapture>> =
        const { std::cell::RefCell::new(None) };
}

/// Record raw byte OUT instructions during one ROM run without altering the
/// emulated device's normal behaviour. The file must not already exist.
/// A buffer avoids a host write syscall for each guest byte.
pub fn with_rom_port_capture<T>(
    port: u16,
    path: &std::path::Path,
    run: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    use std::io::Write;
    if ROM_PORT_CAPTURE.with(|slot| slot.borrow().is_some()) {
        return Err("ROM port capture is already active on this thread".into());
    }
    let file = std::fs::OpenOptions::new()
        .write(true).create_new(true).open(path)
        .map_err(|e| format!("Cannot create ROM capture {}: {e}", path.display()))?;
    // Cleanup also runs when the ROM runner panics in a test.
    struct ClearCapture;
    impl Drop for ClearCapture {
        fn drop(&mut self) {
            ROM_PORT_CAPTURE.with(|slot| { slot.borrow_mut().take(); });
        }
    }
    ROM_PORT_CAPTURE.with(|slot| {
        *slot.borrow_mut() = Some(RomPortCapture {
            port,
            output: std::io::BufWriter::new(file),
        });
    });
    let _guard = ClearCapture;
    let result = run();
    let flush = ROM_PORT_CAPTURE.with(|slot| {
        slot.borrow_mut().take().expect("ROM capture installed").output.flush()
    }).map_err(|e| format!("Cannot flush ROM capture {}: {e}", path.display()));
    result.and_then(|value| flush.map(|()| value))
}

fn record_rom_port(port: u16, value: u8) -> Result<(), String> {
    use std::io::Write;
    ROM_PORT_CAPTURE.with(|slot| {
        let mut current = slot.borrow_mut();
        match current.as_mut() {
            Some(capture) if capture.port == port => capture.output.write_all(&[value])
                .map_err(|e| format!("ROM capture write at port {port:04X}h failed: {e}")),
            _ => Ok(()),
        }
    })
}

/// Conventional PC assignments, not an exhaustive list of expansion hardware.
fn device(port:u16)->Option<&'static str>{Some(match port{
    0x00..=0x0f|0x80..=0x8f|0xc0..=0xdf=>"DMA controller/page registers",
    0x20..=0x21|0xa0..=0xa1=>"interrupt controller",
    0x40..=0x43=>"PIT timer",0x60..=0x64=>"keyboard/system control",
    0x70..=0x71=>"CMOS/RTC",0x92=>"system control/A20",
    0xb2..=0xb3|0x600..=0x60b=>"ACPI power management",
    0xf0..=0xf1=>"coprocessor control",0x168..=0x177|0x1e8..=0x1f7|0x36e|0x376|0x3f6=>"ATA disk controller",
    0x200..=0x207=>"game/joystick port",0x220..=0x22f=>"Sound Blaster",
    0x278..=0x27f|0x378..=0x37f|0x3bc..=0x3bf=>"parallel port",
    _ if serial::handles(port)=>"serial port",
    0x388..=0x389=>"AdLib/OPL2 FM",
    0x3b0..=0x3bb|0x3c0..=0x3df=>"video controller",
    0x3f0..=0x3f5|0x3f7=>"floppy controller",
    _=>return None,
})}
pub const PIT_HZ:u32=1_193_182;
/// Nominal invariant TSC crystal clock (Hz) reported in CPUID leaf 15h ECX.
/// An exact multiple of 1000 Hz avoids kHz truncation error.
pub const TSC_CRYSTAL_HZ:u32=1_000_000;
/// TSC-to-crystal ratio numerator reported in CPUID leaf 15h EBX.
pub const TSC_RATIO_NUMERATOR:u32=100;
/// TSC-to-crystal ratio denominator reported in CPUID leaf 15h EAX.
pub const TSC_RATIO_DENOMINATOR:u32=1;
/// Nominal invariant TSC frequency (100 MHz, 10 ns per tick).
pub const TSC_HZ:u64=(TSC_CRYSTAL_HZ as u64)*(TSC_RATIO_NUMERATOR as u64)/(TSC_RATIO_DENOMINATOR as u64);
/// Speaker changes kept for a frontend that has not taken them.
const MAX_CHANGES:usize=4096;
/// The first and the latest guest accesses to the PIT ports, with the PIT
/// clock each one saw: (true for OUT, port, value, PIT clock).
#[derive(Clone,Debug,Default)]
struct PitTrace{first:Vec<(bool,u16,u8,u64)>,last:std::collections::VecDeque<(bool,u16,u8,u64)>,total:u64}
const PIT_TRACE_FIRST:usize=96;
const PIT_TRACE_LAST:usize=96;
#[derive(Clone,Debug,Default)]
pub struct Speaker{
    pub pci:crate::pci::Bus,
    pub acpi:crate::acpi::Acpi,
    /// Pending hardware reset, consumed by the firmware execution layer.
    pub reset_request:Option<&'static str>,
    /// Port 61h bits 0..3 as last written; bit 4 toggles on each read as
    /// the refresh bit does.
    control:u8,refresh:bool,
    /// Channel 2 access mode (1 low, 2 high, 3 low then high), the count and
    /// whether the high byte comes next.
    counter2:pit::Counter2,
    pub pic:pic::Pair,
    secondary_dma:secondary_dma::SecondaryDma,
    /// The channel 0 IRQ edge total (BIOS ticks since midnight) last seen;
    /// a different total is a new edge that sets IRR bit 0.
    pub irq_edges:Option<u32>,
    /// Times the speaker was switched on, for a frontend to sound.
    pub beeps:u64,
    /// The speaker signal now, and its changes (PIT clock, signal) not yet
    /// taken by a frontend.
    signal:Option<wave::Wave>,
    changes:Vec<(u64,wave::Wave)>,
    /// BIOS beeps (BEL on the console) not yet taken, at their PIT clocks.
    bells:Vec<u64>,
    pub pit:pit::Counter0,
    /// Diagnostic: guest accesses to PIT ports 40h, 42h and 43h (off by default).
    pit_trace:Option<PitTrace>,
    vga_trace:Option<vga_trace::Trace>,
    pit_clock:Option<(std::time::Instant,u64)>,
    /// The PIT clock at the last guest access to ports 40h-43h or 61h.
    pit_last_io:u64,
    /// Monotonic time-stamp counter for i586 RDTSC (0F 31).
    pub tsc:u64,
    /// Wrapping offset applied to host-elapsed `TSC_HZ` ticks when a host clock is active.
    tsc_offset:u64,
    /// `IA32_TSC_ADJUST` (MSR 3Bh) architectural offset.
    tsc_adjust:u64,
    /// Base counter value for the 24-bit ACPI PM timer on host-clock resume.
    pm_base:u32,
    /// 8042 keyboard controller command byte (default 45h), and pending port 60h data state.
    kbc_cmd_byte:Option<u8>,
    kbc_write_cmd:bool,
    kbc_write_aux:bool,
    kbc_write_kbd_out:bool,
    kbc_write_aux_out:bool,
    kbc_aux_expect:bool,
    ps2_mouse_enabled:bool,
    ps2_mouse_buttons:u8,
    pub ps2_mouse_irq_signalled:bool,
    /// Counter for video status register 1 (port 3DAh/3BAh): toggles horizontal
    /// blanking and cycles vertical retrace so snow-check and sync loops advance.
    retrace:u32,
    ignored_out:std::collections::BTreeSet<u16>,
    fast_a20:u8,kbc_a20:bool,kbc_write_output:bool,kbc_reply:std::collections::VecDeque<(u8,bool)>,
    /// ISA Plug and Play: the register last selected through the address
    /// port 279h, and the read-data port software placed with register 00h
    /// (Set RD_DATA Port). No PnP card is fitted, so that port reads FFh.
    pnp_register:u8,pnp_read_port:Option<u16>,
    /// Scan codes on their way to port 60h and IRQ1.
    pub kbd:keyboard::Keyboard,
}
impl Speaker{
    fn update_a20(&self,ram:&mut Ram){ram.set_a20_enabled(self.kbc_a20||self.fast_a20&2!=0);}
    pub fn bios_a20(&mut self,ram:&mut Ram,enabled:bool){self.kbc_a20=enabled;if !enabled{self.fast_a20&=!2;}self.update_a20(ram);}
    pub fn ps2_mouse_active(&self)->bool{self.ps2_mouse_enabled}
    pub(crate) fn controller_reply_pending(&self)->bool{!self.kbc_reply.is_empty()}
    pub fn ps2_mouse_irq_pending(&self)->bool{
        !self.kbd.full()&&!self.ps2_mouse_irq_signalled
            &&(self.kbc_cmd_byte.unwrap_or(0x45)&0x02!=0)
            &&self.kbc_reply.front().is_some_and(|&(_,aux)|aux)
    }
    /// Encode host relative motion and buttons (bit 0 left, 1 right, 2 middle)
    /// into a standard 3-byte PS/2 mouse packet queued on the 8042 AUX buffer.
    pub fn ps2_mouse_motion(&mut self,mut dx:i32,mut dy:i32,buttons:u16){
        if !self.ps2_mouse_enabled{return;}
        let btns=(buttons&7)as u8;
        if dx==0&&dy==0&&btns==self.ps2_mouse_buttons{return;}
        // A three-byte PS/2 packet represents at most 127 steps in each
        // direction in this emulator. Previous code clamped a fast host
        // movement to one packet, silently losing the remaining distance.
        // Split the motion, as the COM1 serial mouse path already does.
        // The 8042 queue is bounded; never write a partial packet.
        let mut first=true;
        while (first||dx!=0||dy!=0)&&self.kbc_reply.len()+3<=64{
            first=false;
            let mx=dx.clamp(-127,127);
            let host_y=dy.clamp(-127,127);
            dx-=mx;dy-=host_y;
            // Host Y grows downward; the PS/2 protocol grows upward.
            // Negating the bounded component also handles i32::MIN safely.
            let my=-host_y;
            let status=0x08|btns|(if mx<0{0x10}else{0})|(if my<0{0x20}else{0});
            self.kbc_reply.push_back((status,true));
            self.kbc_reply.push_back(((mx as i8)as u8,true));
            self.kbc_reply.push_back(((my as i8)as u8,true));
            self.ps2_mouse_buttons=btns;
        }
    }
    fn clock_anchor(&mut self,offset:i64)->(std::time::Instant,u64){
        *self.pit_clock.get_or_insert_with(||{
            let ns=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()as i128+i128::from(offset)*1_000_000_000;
            let initial=(ns.rem_euclid(86_400_000_000_000)*i128::from(PIT_HZ)/1_000_000_000)as u64;
            (std::time::Instant::now(),initial)
        })
    }
    /// Host PIT time is sampled once, then advances monotonically. Headless
    /// deterministic sessions keep it at zero unless a host clock is selected.
    pub fn pit_now(&mut self,clock:Option<i64>)->u64{
        let Some(offset)=clock else{return 0;};
        let (start,initial)=self.clock_anchor(offset);
        initial+(start.elapsed().as_nanos()*u128::from(PIT_HZ)/1_000_000_000)as u64
    }
    pub(crate) fn clear_clock_anchor(&mut self){self.pit_clock=None;self.tsc_offset=0;self.pm_base=0;}
    /// Host ACPI PM timer counter (3.579545 MHz, 24-bit) anchored to the same
    /// monotonic clock as the PIT; `None` when running without a host clock.
    pub fn pm_timer_now(&mut self,clock:Option<i64>)->Option<u32>{
        let offset=clock?;
        let (start,_)=self.clock_anchor(offset);
        let elapsed=(start.elapsed().as_nanos()*u128::from(crate::acpi::PM_TMR_HZ)/1_000_000_000)as u32;
        Some(self.pm_base.wrapping_add(elapsed)&0x00ff_ffff)
    }
    pub(crate) fn save_state<W:std::io::Write>(&mut self,clock:Option<i64>,w:&mut pil_cpu::savestate::Writer<W>)->Result<(),String>{
        let saved_pit_now=self.pit_now(clock);
        let saved_tsc=self.tsc_read(clock,false);
        let saved_pm=self.pm_timer_now(clock).unwrap_or(0);
        self.pci.save_state(w)?;
        self.acpi.save_state(w)?;
        w.write_u8(self.control)?;w.write_bool(self.refresh)?;
        self.counter2.save_state(w)?;
        self.pic.save_state(w)?;
        self.secondary_dma.save_state(w)?;
        w.write_opt_u32(self.irq_edges)?;
        w.write_u64(self.beeps)?;
        self.pit.save_state(w)?;
        w.write_u64(saved_pit_now)?;
        w.write_u64(saved_tsc)?;
        w.write_u32(saved_pm)?;
        w.write_u64(self.pit_last_io)?;
        w.write_u64(self.tsc_adjust)?;
        w.write_opt_u8(self.kbc_cmd_byte)?;
        w.write_bool(self.kbc_write_cmd)?;w.write_bool(self.kbc_write_aux)?;
        w.write_bool(self.kbc_write_kbd_out)?;w.write_bool(self.kbc_write_aux_out)?;
        w.write_bool(self.kbc_aux_expect)?;
        w.write_bool(self.ps2_mouse_enabled)?;w.write_u8(self.ps2_mouse_buttons)?;
        w.write_bool(self.ps2_mouse_irq_signalled)?;
        w.write_u32(self.retrace)?;
        w.write_u32(self.ignored_out.len() as u32)?;
        for &p in &self.ignored_out{w.write_u16(p)?;}
        w.write_u8(self.fast_a20)?;w.write_bool(self.kbc_a20)?;w.write_bool(self.kbc_write_output)?;
        w.write_u32(self.kbc_reply.len() as u32)?;
        for &(b,aux) in &self.kbc_reply{w.write_u8(b)?;w.write_bool(aux)?;}
        w.write_u8(self.pnp_register)?;w.write_opt_u16(self.pnp_read_port)?;
        self.kbd.save_state(w)
    }
    pub(crate) fn load_state<R:std::io::Read>(r:&mut pil_cpu::savestate::Reader<R>)->Result<Self,String>{
        let pci=crate::pci::Bus::load_state(r)?;
        let acpi=crate::acpi::Acpi::load_state(r)?;
        let control=r.read_u8()?;let refresh=r.read_bool()?;
        let counter2=pit::Counter2::load_state(r)?;
        let pic=pic::Pair::load_state(r)?;
        let secondary_dma=secondary_dma::SecondaryDma::load_state(r)?;
        let irq_edges=r.read_opt_u32()?;
        let beeps=r.read_u64()?;
        let pit=pit::Counter0::load_state(r)?;
        let saved_pit_now=r.read_u64()?;
        let saved_tsc=r.read_u64()?;
        let saved_pm=r.read_u32()?;
        let pit_last_io=r.read_u64()?;
        let tsc_adjust=r.read_u64()?;
        let kbc_cmd_byte=r.read_opt_u8()?;
        let kbc_write_cmd=r.read_bool()?;let kbc_write_aux=r.read_bool()?;
        let kbc_write_kbd_out=r.read_bool()?;let kbc_write_aux_out=r.read_bool()?;
        let kbc_aux_expect=r.read_bool()?;
        let ps2_mouse_enabled=r.read_bool()?;let ps2_mouse_buttons=r.read_u8()?;
        let ps2_mouse_irq_signalled=r.read_bool()?;
        let retrace=r.read_u32()?;
        let n_ign=r.read_u32()? as usize;
        if n_ign>65536{return Err("ignored_out too large in save-state".into());}
        let mut ignored_out=std::collections::BTreeSet::new();
        for _ in 0..n_ign{ignored_out.insert(r.read_u16()?);}
        let fast_a20=r.read_u8()?;let kbc_a20=r.read_bool()?;let kbc_write_output=r.read_bool()?;
        let n_rep=r.read_u32()? as usize;
        if n_rep>4096{return Err("kbc_reply too large in save-state".into());}
        let mut kbc_reply=std::collections::VecDeque::with_capacity(n_rep);
        for _ in 0..n_rep{kbc_reply.push_back((r.read_u8()?,r.read_bool()?));}
        let pnp_register=r.read_u8()?;let pnp_read_port=r.read_opt_u16()?;
        let kbd=keyboard::Keyboard::load_state(r)?;
        let (pit_clock,tsc_offset,pm_base)=(Some((std::time::Instant::now(),saved_pit_now)),saved_tsc,saved_pm);
        Ok(Self{
            pci,acpi,reset_request:None,control,refresh,counter2,pic,secondary_dma,irq_edges,beeps,
            signal:None,changes:Vec::new(),bells:Vec::new(),pit,pit_trace:None,vga_trace:None,
            pit_clock,pit_last_io,tsc:saved_tsc,tsc_offset,tsc_adjust,pm_base,
            kbc_cmd_byte,kbc_write_cmd,kbc_write_aux,kbc_write_kbd_out,kbc_write_aux_out,kbc_aux_expect,
            ps2_mouse_enabled,ps2_mouse_buttons,ps2_mouse_irq_signalled,retrace,ignored_out,
            fast_a20,kbc_a20,kbc_write_output,kbc_reply,pnp_register,pnp_read_port,kbd,
        })
    }
    fn tsc_raw(&mut self,clock:Option<i64>)->Option<u64>{
        let offset=clock?;
        let (start,_)=self.clock_anchor(offset);
        Some((start.elapsed().as_nanos()*u128::from(TSC_HZ)/1_000_000_000)as u64)
    }
    /// Read the time-stamp counter using the shared monotonic clock anchor.
    /// When `advance_on_tie` is set, repeated reads within a single tick step by 1.
    pub fn tsc_read(&mut self,clock:Option<i64>,advance_on_tie:bool)->u64{
        if let Some(raw)=self.tsc_raw(clock){
            let current=raw.wrapping_add(self.tsc_offset);
            let ahead=current.wrapping_sub(self.tsc);
            if ahead!=0&&ahead<(1u64<<63){
                self.tsc=current;
            }else if advance_on_tie{
                self.tsc=self.tsc.wrapping_add(1);
            }
        }else if advance_on_tie{
            self.tsc=self.tsc.wrapping_add(1);
        }
        self.tsc
    }
    /// Write `IA32_TIME_STAMP_COUNTER` (MSR 10h) and propagate the delta to `IA32_TSC_ADJUST`.
    pub fn tsc_write(&mut self,clock:Option<i64>,value:u64){
        let prev=self.tsc_read(clock,false);
        self.tsc_adjust=self.tsc_adjust.wrapping_add(value.wrapping_sub(prev));
        if let Some(raw)=self.tsc_raw(clock){
            self.tsc_offset=value.wrapping_sub(raw);
        }
        self.tsc=value;
    }
    /// Read `IA32_TSC_ADJUST` (MSR 3Bh).
    pub fn tsc_adjust_read(&self)->u64{
        self.tsc_adjust
    }
    /// Write `IA32_TSC_ADJUST` (MSR 3Bh), shifting the TSC offset by the delta.
    pub fn tsc_adjust_write(&mut self,clock:Option<i64>,value:u64){
        let _=self.tsc_read(clock,false);
        let delta=value.wrapping_sub(self.tsc_adjust);
        self.tsc_adjust=value;
        self.tsc_offset=self.tsc_offset.wrapping_add(delta);
        self.tsc=self.tsc.wrapping_add(delta);
    }
    /// Non-mutating read of the host PIT clock if it has been started.
    pub fn pit_peek(&self)->Option<u64>{
        self.pit_clock.map(|(start,initial)|initial+(start.elapsed().as_nanos()*u128::from(PIT_HZ)/1_000_000_000)as u64)
    }
    /// The PIT clock for a guest port access. An AT bus I/O cycle takes about
    /// a microsecond, longer than one PIT clock (838 ns), so no two accesses
    /// see the same count: on a host clock this waits until the next PIT
    /// clock after the previous access. It waits at most one PIT clock.
    pub fn pit_io(&mut self,clock:Option<i64>)->u64{
        let mut now=self.pit_now(clock);
        if clock.is_some(){
            while now<=self.pit_last_io{std::hint::spin_loop();now=self.pit_now(clock);}
            self.pit_last_io=now;
        }
        now
    }
    /// 8254 read-back control word (port 43h, channel select 11b).
    /// Bits 1/2/3 select channels 0/1/2 respectively, unlike the 8253
    /// individual-channel latch commands. COUNT=0 latches count, STATUS=0
    /// latches status. The booted Win95 probe D2h selects *only channel 0*
    /// and latches its count; reuse the fully timed channel-0 latch.
    ///
    /// Fail explicitly for channel 1 or status reads until their register
    /// semantics are modelled; an unimplemented hardware access is not a
    /// harmless firmware identification probe.
    fn pit_read_back(&mut self,value:u8,now:u64)->Result<(),String>{
        if value&0xc0!=0xc0||value&1!=0{
            return Err(format!("invalid PIT read-back command {value:02x}h"));
        }
        if value&0x04!=0{return Err("PIT read-back channel 1 is not modelled".into());}
        if value&0x10==0{return Err("PIT read-back status latch is not modelled".into());}
        if value&0x20!=0||value&0x0a==0{
            return Err(format!("PIT read-back command {value:02x}h does not select a modelled count latch"));
        }
        // Validate/latch channel 2 first. If it refuses an unsupported
        // operating mode, don't partially mutate channel 0.
        if value&0x08!=0{self.counter2.command(0x80,now)?;}
        if value&0x02!=0{self.pit.command(0x00,now)?;}
        Ok(())
    }
    pub fn enable_vga_trace(&mut self){if self.vga_trace.is_none(){self.vga_trace=Some(vga_trace::Trace::default());}}
    pub fn disable_vga_trace(&mut self){self.vga_trace=None;}
    pub fn vga_trace_json(&self)->String{
        self.vga_trace.as_ref().map_or_else(||r#"{"enabled":false}"#.into(),vga_trace::Trace::json)
    }
    pub fn enable_pit_trace(&mut self){if self.pit_trace.is_none(){self.pit_trace=Some(PitTrace::default());}}
    fn pit_trace_push(&mut self,out:bool,port:u16,value:u8,now:u64){
        let Some(t)=self.pit_trace.as_mut()else{return;};
        t.total+=1;let e=(out,port,value,now);
        if t.first.len()<PIT_TRACE_FIRST{t.first.push(e);}
        if t.last.len()==PIT_TRACE_LAST{t.last.pop_front();}
        t.last.push_back(e);
    }
    /// JSON for a diagnostic snapshot: null while the trace is off.
    pub fn pit_trace_json(&self)->String{
        let Some(t)=self.pit_trace.as_ref()else{return "null".into();};
        let list=|v:&mut dyn Iterator<Item=&(bool,u16,u8,u64)>|v.map(|(o,p,x,c)|format!("[\"{}\",{p},{x},{c}]",if *o{"out"}else{"in"})).collect::<Vec<_>>().join(",");
        format!(r#"{{"total":{},"channel0":{{"mode":{},"reload":{}}},"first":[{}],"last":[{}]}}"#,t.total,self.pit.mode_for_trace(),self.pit.reload_for_trace(),list(&mut t.first.iter()),list(&mut t.last.iter()))
    }
    pub fn pit_interrupts(&mut self,clock:Option<i64>)->u64{let now=self.pit_now(clock);self.pit.interrupts(now)}
    /// Record the speaker signal after a write to port 61h, 42h or 43h:
    /// port 61h bit 1 AND channel 2's OUT, whose gate is bit 0.
    fn sound(&mut self,now:u64){
        let signal=if self.control&2==0{wave::Wave::Level(false)}else{self.counter2.wave(now)};
        if self.signal==Some(signal){return;}
        self.signal=Some(signal);
        // A program that never lets a frontend look keeps only recent changes.
        if self.changes.len()>=MAX_CHANGES{self.changes.drain(..MAX_CHANGES/2);}
        self.changes.push((now,signal));
    }
    /// A BIOS beep (BEL written to the console).
    pub fn bell(&mut self,clock:Option<i64>){
        let now=self.pit_now(clock);
        if self.bells.len()<16{self.bells.push(now);}
    }
    /// The speaker changes and BIOS beeps since the last call, for a frontend.
    pub fn take_sound(&mut self)->(Vec<(u64,wave::Wave)>,Vec<u64>){
        (std::mem::take(&mut self.changes),std::mem::take(&mut self.bells))
    }
    /// The host time of a PIT clock this speaker recorded, once a host
    /// clock was sampled.
    pub fn host_time(&self,clock:u64)->Option<std::time::Instant>{
        let (start,initial)=self.pit_clock?;
        let ahead=clock.checked_sub(initial)?;
        Some(start+std::time::Duration::from_nanos((u128::from(ahead)*1_000_000_000/u128::from(PIT_HZ)) as u64))
    }
    /// The tone the speaker plays now in Hz, or 0 when it is off.
    pub fn tone(&self)->u32{
        if self.control&3!=3{return 0;}
        PIT_HZ/self.counter2.divisor()
    }
}
/// Runs the IN or OUT at CS:IP when it is one, returning its length;
/// `Ok(None)` for any other instruction.
/// The port and byte count of the unprefixed IN or OUT at CS:EIP, for the
/// protected-mode I/O permission check before `io` answers it.
fn instruction<F>(p:&Machine<F>)->Option<(u8,u16,u32,u8)>{
    let mut at=0u32;let mut operand=false;
    let first=loop{
        if at>=15{return None;}
        let byte=p.image.fetch_signature(&p.ram,p.cpu.eip,at+1).ok()?[at as usize];at+=1;
        match byte{0x66=>operand=true,0x67|0x26|0x2e|0x36|0x3e|0x64|0x65|0xf2|0xf3=>{},_=>break byte}
    };
    let port=match first{
        0xe4..=0xe7=>{if at>=15{return None;}let byte=p.image.fetch_signature(&p.ram,p.cpu.eip,at+1).ok()?[at as usize];at+=1;u16::from(byte)},
        0xec..=0xef=>(p.cpu.regs[2]&0xffff)as u16,
        _=>return None,
    };
    let width=if first&1==0{1}else if p.image.segments[1].default_32()^operand{4}else{2};
    Some((first,port,at,width))
}
pub fn access<F>(p:&Machine<F>)->Option<(u16,u8)>{
    string_access(p).or_else(||instruction(p).map(|(_,port,_,width)|(port,width)))
}
pub fn io<F:Firmware>(p:&mut Machine<F>)->Result<Option<u32>,String>{
    let Some((first,port,length,width))=instruction(p)else{return Ok(None)};
    transfer(p,first,port,width)?;
    Ok(Some(length))
}
/// The hardware-device logic shared by scalar and string port instructions.
/// FIRST is the effective scalar IN/OUT opcode and WIDTH is the operand
/// size in bytes.  The caller handles its own guest instruction retirement.
pub fn transfer<F:Firmware>(p:&mut Machine<F>,first:u8,port:u16,width:u8)->Result<(),String>{
    if p.speaker.vga_trace.is_some()&&first&2!=0
        &&matches!(port,0x3b0..=0x3ba|0x3c0|0x3c2|0x3c4|0x3c5|0x3cd..=0x3cf|0x3d0..=0x3da|0x3de|0x3df){
        let before=vga_trace::Registers::capture(&p.vga);
        let value=match width{1=>p.cpu.regs[0]&255,2=>p.cpu.regs[0]&65535,_=>p.cpu.regs[0]};
        let result=transfer_device(p,first,port,width);
        if result.is_ok(){
            let after=vga_trace::Registers::capture(&p.vga);
            let vm86=p.image.segment_state().v86();
            if let Some(trace)=p.speaker.vga_trace.as_mut(){
                trace.record(p.selectors[1],p.cpu.eip,vm86,p.image.controls[1],port,width,value,p.vga.mode_sets,before,after);
            }
        }
        return result;
    }
    transfer_device(p,first,port,width)
}

fn transfer_device<F:Firmware>(p:&mut Machine<F>,first:u8,port:u16,width:u8)->Result<(),String>{
    let input=first&2==0;
    if p.rom_mode && !input && width==1 {
        // Observe byte OUTs before their normal device dispatch. The capture
        // is passive: POST messages, Bochs E9 stdout and hardware still work.
        record_rom_port(port, p.cpu.regs[0] as u8)?;
    }
    // Mechanism #1 is independent of the optional network device.
    if matches!(port,0x0cf8..=0x0cff){
        if p.booted||p.nic.is_some(){
            crate::pci::transfer(p,port,width,input);
        }else if input{
            p.cpu.regs[0]|=match width{1=>0xff,2=>0xffff,_=>u32::MAX};
        }
        return Ok(());
    }
    if p.booted && port >= 0x400 {
        if let Some(offset)=p.speaker.pci.audio.decode(port){
            let clock=p.clock_offset.map(|_|p.speaker.pit_now(p.clock_offset));
            let audio=&mut p.speaker.pci.audio;
            if clock.is_some(){audio.tick(clock,&p.ram,&mut p.speaker.pic);}
            audio.io(offset,width,input,&mut p.cpu.regs[0],&mut p.speaker.pic);
            return Ok(());
        }
    }
    // PCI RTL8139 Ethernet NIC I/O BAR (byte, word, and dword access).
    if p.nic.as_ref().is_some_and(|n|n.handles_io(port)){
        let mut nic=p.nic.take().unwrap();
        if input{
            let v=nic.io_read(port,width);
            match width{
                1=>p.cpu.regs[0]=(p.cpu.regs[0]&!0xff)|(v&0xff),
                2=>p.cpu.regs[0]=(p.cpu.regs[0]&!0xffff)|(v&0xffff),
                _=>p.cpu.regs[0]=v,
            }
        }else{
            nic.io_write(port,width,p.cpu.regs[0],&mut p.ram);
            // Only pump immediate NAT replies on TX descriptor writes (TSD 0x10..0x1f),
            // not on CAPR/ISR writes inside the guest's RX interrupt handler.
            let off=port.wrapping_sub(nic.io_base());
            if (0x10..=0x1f).contains(&off){
                nic.tick(&mut p.ram,false);
            }
            nic.sync_pic_lower(&mut p.speaker.pic,p.speaker.pci.audio.irq_asserted());
        }
        p.nic=Some(nic);
        return Ok(());
    }
    // Neither LPT base has an Enhanced Parallel Port controller. Its address
    // (+3) and data (+4..+7) registers float high. Only handle transfers
    // wholly inside that window, leaving legacy LPT and ISA PnP (279h) alone.
    if matches!(port,0x27b..=0x27f|0x37b..=0x37f) {
        let mask=match width {
            1=>0xff,
            2 if port&7<=6=>0xffff,
            4 if port&7<=4=>u32::MAX,
            _=>return Err(format!("unsupported EPP transfer of {width} bytes at port {port:04x}h")),
        };
        if input{p.cpu.regs[0]|=mask;}
        return Ok(());
    }
    if p.booted && crate::acpi::Acpi::handles(port) {
        if input {
            let ticks = if matches!(port, 0x0608..=0x060b) {
                p.speaker.pm_timer_now(p.clock_offset)
            } else {
                None
            };
            let v = p.speaker.acpi.read(port, width, ticks)?;
            match width {
                1 => p.cpu.regs[0] = (p.cpu.regs[0] & !0xff) | (v & 0xff),
                2 => p.cpu.regs[0] = (p.cpu.regs[0] & !0xffff) | (v & 0xffff),
                _ => p.cpu.regs[0] = v,
            }
        } else {
            let mask = match width { 1 => 0xff, 2 => 0xffff, _ => u32::MAX };
            p.speaker.acpi.write(port, width, p.cpu.regs[0] & mask)?;
        }
        return Ok(());
    }
    // 32-bit PIO at the ATA data ports (primary 1F0h, secondary 170h, and
    // unattached tertiary/quaternary 1E8h/168h): split each dword transfer into
    // two consecutive 16-bit little-endian data-port accesses (low word first).
    if width==4 && matches!(port,0x1f0|0x170|0x1e8|0x168){
        if input{
            if let Some(lo)=ata::Ata::io(p,port,true,true,0)?{
                let hi=ata::Ata::io(p,port,true,true,0)?.unwrap_or(0xffff);
                p.cpu.regs[0]=u32::from(lo)|(u32::from(hi)<<16);
            }else{
                p.cpu.regs[0]=u32::MAX;
            }
        }else{
            let raw=p.cpu.regs[0];
            if ata::Ata::io(p,port,false,true,raw as u16)?.is_some(){
                ata::Ata::io(p,port,false,true,(raw>>16) as u16)?;
            }
        }
        return Ok(());
    }
    // On a booted PC, a 32-bit probe across wholly unassigned ports reads the
    // open bus (FFFFFFFFh) and discards writes, matching the byte and word
    // open-bus policy below. Any overlap with an assigned or special port
    // still stops explicitly.
    if width==4{
        let unassigned=p.booted&&(0..4u16).all(|i|{
            let q=port.wrapping_add(i);
            device(q).is_none()
                && !matches!(q,0x0cf8..=0x0cff|0xe9|0x190|0x279|0xa79)
                && Some(q)!=p.speaker.pnp_read_port
                && p.speaker.pci.audio.decode(q).is_none()
                && !p.nic.as_ref().is_some_and(|n|n.handles_io(q))
        });
        if unassigned{
            if input{p.cpu.regs[0]=u32::MAX;}
            return Ok(());
        }
        return Err(format!("dword I/O at port {port:04x}h is not modelled in Dine"));
    }
    if matches!(port,0x3c0|0x3c1|0x3c4|0x3c5|0x3ce|0x3cf){
        let word=first&1!=0;
        let value=F::vga_controller_io(p,port,input,p.cpu.regs[0]as u16,word)?;
        if input{let mask=if word{65535}else{255};p.cpu.regs[0]=(p.cpu.regs[0]&!mask)|(u32::from(value)&mask);}
        return Ok(());
    }
    // Feature control uses the *write* side of the status ports. Keep
    // status reads on their existing retrace / attribute flip-flop path.
    if (input&&port==0x3ca)||(!input&&matches!(port,0x3ba|0x3da)){
        let lo=p.vga.io(port,input,p.cpu.regs[0] as u8)?.unwrap_or(0xff);
        if input{
            let mask=if width==2{0xffff}else{0xff};
            let value=u32::from(lo)|if width==2{0xff00}else{0};
            p.cpu.regs[0]=(p.cpu.regs[0]&!mask)|value;
        }
        // The adjacent byte at 3BBh/3DBh is not a feature-control register.
        return Ok(());
    }
    // An absent adapter's probe must not clone VRAM or trigger a display
    // reclassification. A mixed word access still takes the bytewise path.
    if crate::vga::Vga::probe_port(port)
        &&(width==1||crate::vga::Vga::probe_port(port+1)){
        if input{p.cpu.regs[0]|=if width==2{0xffff}else{0xff};}
        return Ok(());
    }
    if matches!(port,0x3b0..=0x3b9|0x3c2|0x3c6..=0x3c9|0x3cc|0x3cd|0x3d0..=0x3d9|0x3de|0x3df){
        let word=first&1!=0;
        let mut device=p.vga.clone();
        let lo=device.io(port,input,p.cpu.regs[0] as u8)?.ok_or_else(||format!("unsupported VGA port direction at {port:04X}h"))?;
        let hi=if word{device.io(port+1,input,(p.cpu.regs[0]>>8)as u8)?.unwrap_or(if input{0xff}else{0})}else{0};
        let prev_start=p.vga.start();
        p.vga=device;
        if !input&&p.vga.start()!=prev_start{
            let fv=p.clock_offset.map(|_|retrace_frame(p.speaker.pit_now(p.clock_offset),p.vga.crtc()));
            p.vga.note_start_write(fv);
        }
        if !input{super::vga_regs::sync(p);}
        if input{let mask=if word{65535}else{255};p.cpu.regs[0]=(p.cpu.regs[0]&!mask)|u32::from(lo)|(u32::from(hi)<<8);}
        return Ok(());
    }
    let word=first&1!=0;
    // Primary fixed disks and secondary ATAPI CD-ROM.
    if let Some(value)=ata::Ata::io(p,port,input,word,p.cpu.regs[0] as u16)?{
        if input{let mask=if word{65535}else{255};p.cpu.regs[0]=(p.cpu.regs[0]&!mask)|(u32::from(value)&mask);}
        return Ok(());
    }
    // ATA task-file and device-control ports at the primary (1F0h/3F6h),
    // secondary (170h/376h), third (1E8h/3EEh) and fourth (168h/36Eh)
    // addresses. On unattached channels
    // nothing answers on the bus: reads float high, as on an ISA bus with no
    // card at the address, and writes reach nothing. A driver that polls the
    // status for BSY clear or DRDY sees FFh and gives up.
    if matches!(port,0x168..=0x16f|0x170..=0x177|0x1e8..=0x1ef|0x1f0..=0x1f7|0x36e|0x376|0x3ee|0x3f6){
        if input{let mask=if word{65535}else{255};p.cpu.regs[0]|=mask;}
        return Ok(());
    }
    let assigned=device(port).or_else(||if word{device(port.wrapping_add(1))}else{None});
    // DOS sound libraries probe optional AdLib/OPL and nearby ISA expansion
    // addresses even when no board is installed. No FM synthesizer is modeled
    // yet, so these ports float high on reads and ignore writes rather than
    // stopping the entire DOS program. This deliberately does not simulate
    // OPL timers, synthesize audio, or claim an installed AdLib device.
    if matches!(port,0x380..=0x387|0x38a..=0x38b)&&(!word||!matches!(port,0x387|0x38b)){
        if input{p.cpu.regs[0]|=if word{0xffff}else{0xff};}
        return Ok(());
    }
    // Only truly unassigned writes qualify; normal device handlers still run.
    if !input&&assigned.is_none()&&!matches!(port,0xe9|0x190)&&IGNORE_UNASSIGNED_OUT.load(std::sync::atomic::Ordering::Relaxed){
        if p.speaker.ignored_out.insert(port){eprintln!("Ignored unassigned OUT port {port:04X}h, width {}, value {:04X}, CS:IP={:04X}:{:04X}",if word{16}else{8},p.cpu.regs[0]&if word{65535}else{255},p.selectors[1],p.cpu.eip);}
        return Ok(());
    }
    // The AT spaces the second controller's byte registers two ports
    // apart. A word at an even port touches only one register.
    if (0xc0..=0xde).contains(&port)&&port&1==0{
        let value=p.cpu.regs[0] as u8;
        if matches!(port,0xc4|0xc6|0xd0|0xd4|0xd6|0xd8|0xda|0xdc|0xde){
            let now=p.clock_offset.map(|_|p.speaker.pit_now(p.clock_offset));
            p.sb.tick(now,&p.ram,&mut p.speaker.pic)?;
        }
        let sec=p.speaker.secondary_dma.cycle(port,input,value);
        let sb_val=p.sb.io(port,input,value,&p.ram,&mut p.speaker.pic)?;
        let byte=match (port,input){
            (0xc4|0xc6,_)=>sb_val.unwrap_or(sec),
            (0xd0,true)=>sec|sb_val.unwrap_or(0),
            _=>sec,
        };
        if input{
            p.cpu.regs[0]=(p.cpu.regs[0]&!0xff)|u32::from(byte);
            if word{p.cpu.regs[0]|=0xff00;}
        }
        return Ok(());
    }
    // The primary 8237 has an 8-bit data bus. A word addresses two
    // adjacent registers, never two halves of the same register. Validate
    // both ports before advancing either channel's byte flip-flop.
    if port<=0x0f && (!word||port<0x0f){
        let [lo,hi]=(p.cpu.regs[0] as u16).to_le_bytes();
        let audio=|port|matches!(port,0x02|0x03|0x08|0x0a..=0x0f);
        if audio(port)||(word&&audio(port+1)){
            let now=p.clock_offset.map(|_|p.speaker.pit_now(p.clock_offset));
            p.sb.tick(now,&p.ram,&mut p.speaker.pic)?;
        }
        let mut cycle=|port,value|->Result<u8,String>{
            // Shared control writes reach both floppy and audio DMA.
            if let Some(v)=fdc::Fdc::io(p,port,input,value)?{return Ok(v);}
            Ok(p.sb.io(port,input,value,&p.ram,&mut p.speaker.pic)?.unwrap_or(0xff))
        };
        let lo=cycle(port,lo)?;
        let hi=if word{cycle(port+1,hi)?}else{hi};
        if input{p.cpu.regs[0]=(p.cpu.regs[0]&!0xffff)|u32::from(u16::from_le_bytes([lo,hi]));}
        return Ok(());
    }
    // A word transfer to an 8-bit UART uses two ordered byte cycles.
    // Check the whole span before a read can consume data or clear a latch.
    if word && serial::handles(port) && port & 7 != 7 {
        let [lo,hi]=(p.cpu.regs[0] as u16).to_le_bytes();
        let lo=serial::io(p,port,input,lo)?.ok_or("UART low byte port unavailable")?;
        let hi=serial::io(p,port+1,input,hi)?.ok_or("UART high byte port unavailable")?;
        if input{p.cpu.regs[0]=(p.cpu.regs[0]&!0xffff)|u32::from(u16::from_le_bytes([lo,hi]));}
        return Ok(());
    }
    if word&&matches!(port,0x220|0x222|0x224|0x228|0x22e|0x388){
        // AT word I/O to the 8-bit ISA mixer, FM or DSP status pair
        // uses two byte cycles. At 22Eh the low byte reads DSP status
        // and acknowledges the IRQ, then the high byte reads 22Fh.
        // Stage both accesses so an unsupported second byte cannot leave
        // partially changed device state.
        let mut sb=p.sb.clone();let mut pic=p.speaker.pic.clone();
        let now=p.clock_offset.map(|_|p.speaker.pit_now(p.clock_offset));
        sb.tick(now,&p.ram,&mut pic)?;
        let lo=sb.io(port,input,p.cpu.regs[0]as u8,&p.ram,&mut pic)?
            .ok_or("Sound Blaster low byte port unavailable")?;
        let hi=sb.io(port+1,input,(p.cpu.regs[0]>>8)as u8,&p.ram,&mut pic)?
            .ok_or("Sound Blaster high byte port unavailable")?;
        p.sb=sb;p.speaker.pic=pic;
        if input{p.cpu.regs[0]=(p.cpu.regs[0]&!0xffff)|u32::from(lo)|(u32::from(hi)<<8);}
        return Ok(());
    }
    // A booted OS's word probe of an ISA card that is not there (an
    // Ethernet card's data port, for one) reads the open bus, FFFFh, and its
    // writes go nowhere, as the byte accesses below do.
    if first&1!=0&&p.booted&&assigned.is_none(){
        if input{p.cpu.regs[0]|=0xffff;}
        return Ok(());
    }
    if first&1!=0{return Err(format!("word {} port {port:02x}h is not modelled",if input{"IN from"}else{"OUT to"}));}
    // The diskette controller and channel-2 DMA page register.
    if let Some(value)=fdc::Fdc::io(p,port,input,p.cpu.regs[0]as u8)?{
        if input{p.cpu.regs[0]=(p.cpu.regs[0]&!255)|u32::from(value);}
        return Ok(());
    }
    if let Some(value)=serial::io(p,port,input,p.cpu.regs[0]as u8)?{
        if input{p.cpu.regs[0]=(p.cpu.regs[0]&!255)|u32::from(value);}
        return Ok(());
    }
    // Digital audio card and its ISA channel-1/5 DMA controllers. Route
    // only the documented DMA registers; other channels keep their current
    // compatibility behaviour until their devices are implemented.
    if matches!(port,0x83|0x8b|0x220..=0x22f|0x388|0x389){
        let now=p.clock_offset.map(|_|p.speaker.pit_now(p.clock_offset));
        p.sb.tick(now,&p.ram,&mut p.speaker.pic)?;
        if let Some(value)=p.sb.io(port,input,p.cpu.regs[0]as u8,&p.ram,&mut p.speaker.pic)?{
            if input{p.cpu.regs[0]=(p.cpu.regs[0]&!255)|u32::from(value);}
            return Ok(());
        }
    }
    if port==0x71{
        // Synchronize clocked CMOS accesses as well as the bounded run-loop
        // polls. Clockless sessions advance only at the run-loop cadence.
        if p.clock_offset.is_some(){
            let now=p.speaker.pit_now(p.clock_offset);
            p.rtc.tick_clock(p.clock_offset,Some(now),&mut p.speaker.pic);
        }
        if !input{
            match p.cmos_index{
                // BIOS shutdown byte: a subsequent CPU reset is separate.
                0x0f=>p.cmos_shutdown=p.cpu.regs[0]as u8,
                // BCD calendar-year writes adjust only this virtual RTC.
                // The clock registers and status B (SET freezes the clock).
                0x00..=0x0b|0x32=>p.rtc.write(p.clock_offset,p.cmos_index,p.cpu.regs[0]as u8)?,
                0x10..=0x3f=>{
                    // The guest owns the stored checksum after POST. Changing
                    // a setup byte never resizes RAM or detaches a device.
                    if p.rtc.setup.is_none(){
                        let mut bytes=Box::new([0;48]);
                        for i in 0x10..=0x3f{bytes[usize::from(i-0x10)]=cmos(p,i)?;}
                        p.rtc.setup=Some(bytes);
                    }
                    p.rtc.setup.as_mut().unwrap()[usize::from(p.cmos_index-0x10)]=p.cpu.regs[0]as u8;
                }
                _=>return Err(format!("CMOS write to register {:02x}h is not modelled",p.cmos_index)),
            }
            p.rtc.update_irq(&mut p.speaker.pic);
            return Ok(());
        }
        let value=if p.cmos_index==0x0c{p.rtc.acknowledge_status_c(&mut p.speaker.pic)}else{cmos(p,p.cmos_index)?};
        p.cpu.regs[0]=(p.cpu.regs[0]&!255)|u32::from(value);
        return Ok(());
    }
    if port==0x70{
        if input{return Err("IN from port 70h is not modelled (the index register is write-only)".into());}
        // Bit 7 masks NMI, which nothing raises here; the index is 6 bits.
        p.cmos_index=p.cpu.regs[0]as u8&0x3f;
        return Ok(());
    }
    if matches!(port,0x20|0x21|0xa0|0xa1){
        if input{
            // IRR must reflect a pending edge even when IF or the IRQ mask
            // prevents the BIOS timer shortcut from delivering it.
            if port==0x20&&p.clock_offset.is_some(){
                let now=super::sampled_ticks(p);
                super::timer_edge(p,now);
            }
            let value=p.speaker.pic.read(port);p.cpu.regs[0]=(p.cpu.regs[0]&!255)|u32::from(value);
            p.sb.trace_pic_access(port,true,value,(p.selectors[1],p.cpu.eip,p.cpu.eflags));
            if p.sb.wants_probe_read(port){
                // The executing IN instruction has already fetched this
                // code page. Do not fetch an adjacent page or cross CS's
                // limit just to inspect surrounding driver code.
                let ip=p.cpu.eip;
                let cs=p.image.segments[1];
                let page_offset=cs.base.wrapping_add(ip)&0xfff;
                let start=ip-ip.min(page_offset).min(64);
                let before=ip-start;
                let after=128u32.min(4096-page_offset).min(cs.limit.saturating_sub(ip).saturating_add(1));
                let mut code=Vec::new();
                for n in 0..before+after{
                    let Some(at)=start.checked_add(n)else{break;};
                    match p.image.fetch_signature(&p.ram,at,1){
                        Ok(bytes)=>code.push(bytes[0]),
                        Err(_)=>{code.clear();break;},
                    }
                }
                p.sb.trace_probe_read(port,(p.selectors[1],ip,p.cpu.eflags),p.cpu.regs,start,code);
            }
        }else{
            let value=p.cpu.regs[0]as u8;
            p.speaker.pic.write(port,value)?;
            p.sb.trace_pic_access(port,false,value,(p.selectors[1],p.cpu.eip,p.cpu.eflags));
        }
        return Ok(());
    }
    // Bounded AT keyboard-controller output-port interface and fast A20 gate.
    // Booted machines defer reset requests to the firmware execution layer.
    if matches!(port,0x60|0x64|0x92){
        let irq_possible=p.cpu.eflags&0x200!=0&&p.speaker.pic.keyboard_ready();
        let announce=port==0x60&&!input&&keyboard::hooked(p)?;
        let s=&mut p.speaker;
        if input&&port==0x64&&!s.controller_reply_pending(){s.kbd.poll_controller(irq_possible,p.booted);}
        if input{
            let value=match port{
                // Output full (a controller/aux reply or a scan code); bit 5 = AUX data.
                // On the booted AT, bit 4 high means the physical key
                // switch is unlocked. It is independent of scan inhibition.
                // The 8042 has one visible byte. A later AUX packet cannot
                // change the source between interrupt, status and data reads.
                0x64 if s.kbd.full()=>if p.booted{0x11}else{1},
                0x64=>(if p.booted{0x10}else{0})|match s.kbc_reply.front(){
                    Some(&(_,aux))=>1|if aux{0x20}else{0},
                    None=>0,
                },
                0x60 if s.kbd.full()=>s.kbd.read(),
                0x60=>match s.kbc_reply.pop_front(){
                    Some((reply,aux))=>{if aux{s.ps2_mouse_irq_signalled=false;}reply},
                    None=>s.kbd.read(),
                },
                _=>s.fast_a20,
            };
            p.cpu.regs[0]=(p.cpu.regs[0]&!255)|u32::from(value);
        }else{
            let value=p.cpu.regs[0]as u8;
            match port{
                0x92=>{if value&1!=0{if !p.booted||p.rom_mode{return Err("system reset through port 92h is not modelled".into());}s.reset_request=Some("port 92h");return Ok(()); }s.fast_a20=value;s.update_a20(&mut p.ram);},
                0x64=>match value{
                    0x20=>{s.kbc_reply.push_back((s.kbc_cmd_byte.unwrap_or(0x45),false));},
                    0x60=>{s.kbc_write_cmd=true;s.kbc_write_output=false;s.kbc_write_aux=false;s.kbc_write_kbd_out=false;s.kbc_write_aux_out=false;},
                    0xa7=>{let b=s.kbc_cmd_byte.unwrap_or(0x45)|0x20;s.kbc_cmd_byte=Some(b);},
                    0xa8=>{let b=s.kbc_cmd_byte.unwrap_or(0x45)&!0x20;s.kbc_cmd_byte=Some(b);},
                    0xa9=>{s.kbc_reply.push_back((0x00,false));},
                    0xaa=>{s.kbc_reply.push_back((0x55,false));},
                    0xab=>{s.kbc_reply.push_back((0x00,false));},
                    0xc0=>{s.kbc_reply.push_back((0x00,false));},
                    0xd0=>{if !s.kbc_reply.is_empty(){return Err("keyboard-controller output buffer is already full".into());}s.kbc_reply.push_back((1|u8::from(s.kbc_a20)<<1,false));},
                    0xd1=>{s.kbc_write_output=true;s.kbc_write_cmd=false;s.kbc_write_aux=false;s.kbc_write_kbd_out=false;s.kbc_write_aux_out=false;},
                    0xd2=>{s.kbc_write_kbd_out=true;s.kbc_write_aux_out=false;s.kbc_write_output=false;s.kbc_write_cmd=false;s.kbc_write_aux=false;},
                    0xd3=>{s.kbc_write_aux_out=true;s.kbc_write_kbd_out=false;s.kbc_write_output=false;s.kbc_write_cmd=false;s.kbc_write_aux=false;},
                    0xd4=>{s.kbc_write_aux=true;s.kbc_write_output=false;s.kbc_write_cmd=false;s.kbc_write_kbd_out=false;s.kbc_write_aux_out=false;},
                    // Disable and enable the keyboard interface (an OS
                    // keyboard handler brackets its port 60h read so).
                    0xad=>s.kbd.disabled=true,
                    0xae=>s.kbd.disabled=false,
                    // F0h-FFh pulse the output-port lines whose bits 3-0 are
                    // clear low for about 6 us. Bit 0 is the CPU reset line,
                    // which requests a firmware reboot. A pulse of the A20 line
                    // (bit 1) ends before the next guest access, and bits 2-3
                    // are not wired on an AT, so the other values leave the
                    // output port as it was. FFh pulses nothing: software
                    // sends it to wait until the 8042 has taken a command.
                    0xf0..=0xff if value&1==0=>{if !p.booted||p.rom_mode{return Err("keyboard-controller CPU reset (pulse command) is not modelled".into());}s.reset_request=Some("8042 pulse");},
                    0xf0..=0xff=>{},
                    _=>return Err(format!("keyboard-controller command {value:02x}h is not modelled")),
                },
                0x60 if s.kbc_write_cmd=>{s.kbc_write_cmd=false;s.kbc_cmd_byte=Some(value);s.kbd.disabled=value&0x10!=0;},
                0x60 if s.kbc_write_kbd_out=>{s.kbc_write_kbd_out=false;s.kbc_reply.push_back((value,false));},
                0x60 if s.kbc_write_aux_out=>{s.kbc_write_aux_out=false;s.kbc_reply.push_back((value,true));},
                0x60 if s.kbc_write_aux=>{
                    s.kbc_write_aux=false;
                    let replies:&[u8]=if s.kbc_aux_expect{s.kbc_aux_expect=false;&[0xfa]}else{match value{
                        0xff=>{s.ps2_mouse_enabled=false;s.ps2_mouse_buttons=0;&[0xfa,0xaa,0x00]},
                        0xf2=>&[0xfa,0x00],
                        0xe9=>&[0xfa,0x00,0x02,0x64],
                        0xf3|0xe8=>{s.kbc_aux_expect=true;&[0xfa]},
                        0xf4=>{s.ps2_mouse_enabled=true;&[0xfa]},
                        0xf5=>{s.ps2_mouse_enabled=false;&[0xfa]},
                        0xe6|0xe7|0xea|0xf0|0xf6=>&[0xfa],
                        _=>&[0xfe],
                    }};
                    for &b in replies{s.kbc_reply.push_back((b,true));}
                },
                0x60 if s.kbc_write_output=>{if value&1==0{if !p.booted||p.rom_mode{return Err("keyboard-controller CPU reset is not modelled".into());}s.kbc_write_output=false;s.reset_request=Some("8042 output port");return Ok(()); }s.kbc_write_output=false;s.kbc_a20=value&2!=0;s.update_a20(&mut p.ram);},
                // Any other byte goes to the keyboard itself.
                0x60=>s.kbd.command_with_output(value,announce,s.kbc_reply.is_empty()),
                _=>unreachable!("port 60h, 64h or 92h"),
            }
        }
        return Ok(());
    }
    // DOS benchmarks turn off diskette motors while measuring. This does
    // not issue a disk command; controller/data accesses remain unsupported.
    if port==0x3f2&&!input&&p.cpu.regs[0]&0xf0==0{return Ok(());}
    let booted=p.booted;
    let s=&mut p.speaker;
    if input{
        let value=match port{
            0x200..=0x207=>0xff, // no game adapter decodes them: open bus
            // The ISA PnP read-data port the program placed: no card drives
            // it, so isolation and register reads float high.
            port if Some(port)==s.pnp_read_port=>0xff,
            0x81..=0x8f=>0xff,
            0x61=>{let now=s.pit_now(p.clock_offset);s.refresh=!s.refresh;s.control|(if s.refresh{0x10}else{0})|(if s.counter2.out(now){0x20}else{0})},
            0x3da|0x3ba if !p.vga.status_active(port)=>0xff,
            0x3da|0x3ba=>{
                p.vga.reset_attribute_flip_flop();
                s.retrace=s.retrace.wrapping_add(1);
                let pit_clock=p.clock_offset.map(|_|s.pit_now(p.clock_offset));
                if let Some(now)=pit_clock{
                    let (frame,in_vblank)=retrace_frame(now,p.vga.crtc());
                    p.vga.latch_display_start(frame,in_vblank);
                }
                retrace_status(s.retrace,pit_clock,p.vga.crtc())
            },
            0x40=>{let now=s.pit_io(p.clock_offset);let v=s.pit.read(now);s.pit_trace_push(false,0x40,v,now);v},
            0x42=>{let now=s.pit_io(p.clock_offset);let v=s.counter2.read(now)?;s.pit_trace_push(false,0x42,v,now);v},
                        0x378..=0x37a | 0x278..=0x27a | 0x3bc..=0x3be => 0x80,
            // A booted OS probes for ISA cards that are not there (SCSI,
            // sound, network); an address no device answers is an open bus.
            // A device the table knows but Dine does not model still stops.
            _ if booted&&device(port).is_none()=>0xff,
            _=>return Err(format!("IN from port {port:04x}h ({}) is not modelled",device(port).unwrap_or("unassigned or unknown device"))),
        };
        p.cpu.regs[0]=(p.cpu.regs[0]&!255)|u32::from(value);
    }else{
        let value=p.cpu.regs[0]as u8;
        match port{
            0x200..=0x207=>{}, // no game adapter to receive the write
            0x81..=0x8f=>{},
            0x61=>{
                let was=s.tone()!=0;let now=s.pit_io(p.clock_offset);s.counter2.gate(value&1!=0,now);s.control=value&0x0f;
                if !was&&s.tone()!=0{s.beeps+=1;}
                s.sound(now);
            },
            // Channel 2 owns its mode and byte access phase, including the
            // default BIOS mode 3 / low-high configuration.
            0x43 if value>>6==2=>{let now=s.pit_io(p.clock_offset);s.pit_trace_push(true,0x43,value,now);s.counter2.command(value,now)?;s.sound(now);},
            0x43 if value>>6==0=>{let now=s.pit_io(p.clock_offset);s.pit_trace_push(true,0x43,value,now);s.pit.command(value,now)?;},
            // 8254 read-back is distinct from 8253 individual counter
            // commands; D2h latches channel 0 for Windows 95 detection.
            0x43 if value>>6==3=>{
                let now=s.pit_io(p.clock_offset);
                s.pit_read_back(value,now)?;
                s.pit_trace_push(true,0x43,value,now);
            },
            0x43=>return Err(format!("PIT command {value:02x}h is not modelled")),
            0x40=>{let now=s.pit_io(p.clock_offset);s.pit_trace_push(true,0x40,value,now);s.pit.write(value,now)?;},
            0x42=>{
                let now=s.pit_io(p.clock_offset);
                s.pit_trace_push(true,0x42,value,now);
                s.counter2.write(value,now);
                s.sound(now);
            },
            // The POST diagnostic port: writes go nowhere on a PC. The ROM
            // runner traces them (test386 reports its stages there); an
            // operating system uses port 80h only as an I/O delay.
            0x80 | 0x190 => {
                if p.rom_mode{eprintln!("  [POST] Stage 0x{:02X} (CS:IP={:04X}:{:04X})", value, p.selectors[1], p.cpu.eip);}
            },
            // Port E9h (the Bochs debug port): the ROM runner passes its bytes to
            // stdout, so test386 built with OUT_PORT equ 0E9h prints its POST EEh
            // results there; a DOS session ignores them.
            0xe9 if p.rom_mode => {use std::io::Write;let _=std::io::stdout().write_all(&[value]);},
            // 279h is also the ISA Plug and Play address port; the register
            // it selects matters only for a write to A79h below.
            0x279 => s.pnp_register=value,
            0xe9 | 0x378..=0x37a | 0x278..=0x27a | 0x3bc..=0x3be => {},
            // Port EDh is unassigned on the AT; software writes to it as an
            // I/O delay (one bus cycle), like port 80h. Nothing receives it.
            0xed => {},
            // ISA Plug and Play write-data port. No PnP card is on this bus,
            // so the initiation key and commands reach nothing; register 00h
            // (Set RD_DATA Port) still places the port the software reads
            // next, at (value << 2) | 3, inside 203h-3FFh.
            0xa79 => if s.pnp_register==0{s.pnp_read_port=Some(u16::from(value)<<2|3);},
            // AT coprocessor ports, any byte value. F0h clears the busy latch
            // that the 287/387 ERROR# output sets and that raises IRQ13 (in
            // a booted machine; Dine's DOS stops on an unmasked exception
            // instead, so there the latch is never set). F1h resets it.
            0xf0 => p.fpu.clear_busy(),
            0xf1 => p.fpu.reset(),
            _ if booted&&device(port).is_none()=>{},
            _=>return Err(format!("OUT to port {port:04x}h ({}) is not modelled",device(port).unwrap_or("unassigned or unknown device"))),
        }
    }
    Ok(())
}
/// One CMOS byte as an AT with no diskette or hard disk, 640 KiB base memory
/// and no extended memory would hold it. The clock registers are BCD in 24-hour
/// form: the host's local time with the session clock, else midnight on
/// Tuesday 1 January 1980. Direct RTC year changes are session-local and do
/// not alter the DOS-maintained clock or the host clock. Bit 7 of register
/// 0Ah (update in progress) stays clear, so a read never has to wait.
pub fn cmos<F>(p:&Machine<F>,index:u8)->Result<u8,String>{
    if index<0x0a||index==0x32{
        if let Some(value)=p.rtc.read(p.clock_offset,index){return Ok(value);}
    }else if (0x10..=0x3f).contains(&index){
        if let Some(bytes)=&p.rtc.setup{return Ok(bytes[usize::from(index-0x10)]);}
    }
    Ok(match index{
        // The helper inspects C; guest reads via port 71h clear it above.
        0x0a=>p.rtc.status_a(),0x0b=>p.rtc.status_b(),0x0c=>p.rtc.status_c(),0x0d=>0x80,
        // Diagnostics passed, normal shutdown.
        0x0e|0x11|0x13=>0,0x0f=>p.cmos_shutdown,
        // Fixed disk types: drive C: in the high nibble, D: in the low, Fh
        // meaning the extended type in register 19h (C:) or 1Ah (D:): 47,
        // user-defined geometry.
        0x12=>(if p.disks.fixed_unit(0).is_some(){0xf0}else{0})|if p.disks.fixed_unit(1).is_some(){0x0f}else{0},
        0x19=>if p.disks.fixed_unit(0).is_some(){47}else{0},
        0x1a=>if p.disks.fixed_unit(1).is_some(){47}else{0},
        // Diskette drive types (A: high nibble, B: low) of attached BIOS disks.
        0x10=>p.disks.cmos_floppy_types(),
        // Equipment: CGA 80 columns, no diskette, no coprocessor.
        0x14=>p.fpu.equipment(0x20) as u8,
        0x15=>0x80,0x16=>0x02,
        // No expansion card or pending setup notice in the POST information byte.
        0x17|0x30=>(p.ram.bytes().len().saturating_sub(0x100000)/1024).min(0xffff)as u8,
        0x18|0x31=>((p.ram.bytes().len().saturating_sub(0x100000)/1024).min(0xffff)>>8)as u8,
        0x2e|0x2f=>{
            let mut sum=0u16;
            for i in 0x10..=0x2d{sum+=u16::from(cmos(p,i)?);}
            sum.to_be_bytes()[usize::from(index-0x2e)]
        }
        0x1b..=0x2d|0x33..=0x3f=>0,
        _=>return Err(format!("CMOS register {index:02x}h is not modelled")),
    })
}

/// Compute `(frame_index, in_vblank)` from the host PIT clock and CRTC vertical
/// display lines (60 Hz for >= 480 lines, 70 Hz otherwise).
pub fn retrace_frame(now:u64,crtc:&[u8;25])->(u64,bool){
    let lines=(u32::from(crtc[0x12])
        |((u32::from(crtc[7])&0x02)<<7)
        |((u32::from(crtc[7])&0x40)<<3))+1;
    let hz=if lines>=480{60u64}else{70u64};
    let period=u64::from(PIT_HZ)/hz;
    (now/period,(now%period)>=period-period/10)
}

/// Video Status Register 1 (ports 3DAh/3BAh): bit 3 is vertical retrace,
/// bit 0 is horizontal blanking (also asserted during vertical retrace).
/// When a host PIT clock is active, vertical retrace follows real 60/70 Hz
/// frame timing derived from CRTC vertical display lines; headless runs
/// without a host clock keep the deterministic 64-poll cycle.
pub fn retrace_status(retrace:u32,pit_clock:Option<u64>,crtc:&[u8;25])->u8{
    let phase=retrace&0x3f;
    let vblank=match pit_clock{
        Some(now)=>retrace_frame(now,crtc).1,
        None=>phase>=56,
    };
    let hblank=vblank||(phase&0x0f)>=8;
    (if hblank{1}else{0})|(if vblank{8}else{0})
}

#[cfg(test)]
mod ps2_pointer_regressions{
    use super::*;
    #[test]
    fn fast_diagonal_move_in_vga_640x480_is_not_truncated_to_one_packet(){
        // A 300-pixel Windows host pointer movement previously became 127,
        // visibly separating the 16-colour guest cursor from host motion.
        let mut s=Speaker::default();s.ps2_mouse_enabled=true;
        // Guest enables the AUX interrupt in the 8042 command byte.
        s.kbc_cmd_byte=Some(0x47);
        s.ps2_mouse_motion(300,-300,1);
        let b:Vec<u8>=s.kbc_reply.iter().map(|(byte,aux)|{
            assert!(*aux,"every PS/2 mouse byte belongs to the AUX port");
            *byte
        }).collect();
        assert_eq!(b,vec![0x09,127,127,0x09,127,127,0x09,46,46]);
        assert!(s.ps2_mouse_irq_pending());
        assert_eq!(s.ps2_mouse_buttons,1);
    }
    #[test]
    fn negative_motion_preserves_sign_and_buttons_and_stays_packet_aligned(){
        let mut s=Speaker::default();s.ps2_mouse_enabled=true;
        s.ps2_mouse_motion(-300,300,0b110);
        let b:Vec<u8>=s.kbc_reply.iter().map(|(byte,aux)|{
            assert!(*aux);*byte
        }).collect();
        assert_eq!(b,vec![0x3e,0x81,0x81,0x3e,0x81,0x81,0x3e,0xd2,0xd2]);
        s.kbc_reply.clear();
        // Button-only transitions must still produce a packet.
        s.ps2_mouse_motion(0,0,0);
        assert_eq!(s.kbc_reply.iter().map(|v|v.0).collect::<Vec<_>>(),[0x08,0,0]);
        s.kbc_reply.clear();
        s.ps2_mouse_motion(0,0,0);
        assert!(s.kbc_reply.is_empty());
    }
    #[test]
    fn bounded_8042_queue_never_contains_partial_mouse_packet(){
        let mut s=Speaker::default();s.ps2_mouse_enabled=true;
        s.ps2_mouse_motion(i32::MIN,i32::MAX,0);
        assert!(s.kbc_reply.len()<=64);
        assert_eq!(s.kbc_reply.len()%3,0);
        assert!(s.kbc_reply.iter().all(|(_,aux)|*aux));
    }
}

#[cfg(test)]
mod retrace_tests{
    use super::*;
    #[test]
    fn wall_clock_retrace_paces_60hz_and_70hz_modes_without_poll_drift(){
        let crtc_400=crate::vga::Vga::default().crtc().to_owned();
        // 400 lines -> 70 Hz (period = 17,045 PIT ticks, vblank in last 10%).
        for poll in 0..100{
            assert_eq!(retrace_status(poll,Some(0),&crtc_400)&8,0,"must not vblank on poll count alone");
        }
        assert_eq!(retrace_status(0,Some(15_341),&crtc_400)&9,9);
        assert_eq!(retrace_status(0,Some(17_045),&crtc_400)&8,0);

        // 480 lines (e.g. 320x240@60Hz / 640x480) -> 60 Hz (period = 19,886 PIT ticks).
        let mut crtc_480=crtc_400;
        crtc_480[0x12]=0xdf;crtc_480[7]=0x2e;
        assert_eq!(retrace_status(0,Some(16_000),&crtc_480)&8,0);
        assert_eq!(retrace_status(0,Some(17_898),&crtc_480)&9,9);
        assert_eq!(retrace_status(0,Some(19_886),&crtc_480)&8,0);

        // Headless (None) keeps deterministic 64-poll cycle and 8-poll hblank.
        assert_eq!(retrace_status(55,None,&crtc_400)&8,0);
        assert_eq!(retrace_status(56,None,&crtc_400)&9,9);
        assert_eq!(retrace_status(8,None,&crtc_400)&9,1);
    }
    #[test]
    fn speaker_frequency_uses_complete_counter_value_in_all_access_modes(){
        let mut s=Speaker::default();
        s.control=3;
        assert_eq!(s.tone(),PIT_HZ/65536);
        s.counter2.write(0x34,0);
        assert_eq!(s.tone(),PIT_HZ/65536,"partial count is not loaded");
        s.counter2.write(0x12,0);
        assert_eq!(s.tone(),PIT_HZ/0x1234);
        s.counter2.command(0x96,1).unwrap(); // LSB only
        s.counter2.write(0x40,1);
        assert_eq!(s.tone(),PIT_HZ/0x40);
        s.counter2.command(0xa6,2).unwrap(); // MSB only
        s.counter2.write(0x20,2);
        assert_eq!(s.tone(),PIT_HZ/0x2000);
        s.counter2.write(0,3);
        assert_eq!(s.tone(),PIT_HZ/65536);
    }

    #[test]
    fn win95_pit_d2_read_back_latches_channel_zero_without_resetting_timer(){
        let mut s=Speaker::default();
        s.pit.command(0x34,0).unwrap();
        s.pit.write(0x34,0).unwrap();
        s.pit.write(0x12,0).unwrap();
        let before=s.pit.interrupts(100);
        let sample=s.pit.count(100);
        s.pit_read_back(0xd2,100).unwrap();
        assert_eq!(s.pit.interrupts(100),before,"read-back cannot change PIT IRQ schedule");
        assert_eq!(s.pit.read(800),sample as u8,"low byte comes from latched clock");
        // Another read-back while the first latch is half-consumed must
        // not replace the original high byte.
        s.pit_read_back(0xd2,900).unwrap();
        assert_eq!(s.pit.read(1000),(sample>>8)as u8);
        assert_eq!(s.pit.read(1001),s.pit.count(1001)as u8);
    }

    #[test]
    fn pit_read_back_targets_only_selected_supported_channels(){
        let mut s=Speaker::default();
        s.counter2.command(0xb6,0).unwrap();
        s.counter2.write(0x34,0);s.counter2.write(0x12,0);
        s.counter2.gate(true,10);
        let (c0,c2)=(s.pit.count(25),s.counter2.count(25));
        s.pit_read_back(0xd8,25).unwrap(); // channel 2 only
        assert_eq!(s.counter2.read(100).unwrap(),c2 as u8);
        assert_eq!(s.counter2.read(101).unwrap(),(c2>>8)as u8);
        // Channel 0 was not latched by D8h; its count remains live.
        assert_eq!(s.pit.read(100),s.pit.count(100)as u8);
        s.pit.read(101); // Finish the live low/high pair before the next latch.
        s.pit_read_back(0xda,110).unwrap(); // both channels 0 and 2
        let now0=s.pit.count(110);let now2=s.counter2.count(110);
        assert_eq!(s.pit.read(500),now0 as u8);
        assert_eq!(s.counter2.read(500).unwrap(),now2 as u8);
        assert_ne!(c0,0);
    }

    #[test]
    fn unsupported_pit_read_back_forms_do_not_mutate_timers(){
        let mut s=Speaker::default();
        let timer=s.pit.clone();
        let speaker=format!("{:?}",s.counter2);
        // Status latch, channel 1, no counter, reserved low bit.
        for value in [0xe2,0xd4,0xd0,0xd3,0xfa]{
            assert!(s.pit_read_back(value,55).is_err(),"{value:02x}");
            assert_eq!(s.pit,timer);
            assert_eq!(format!("{:?}",s.counter2),speaker);
        }
    }

    #[test]
    fn pit_trace_is_off_until_enabled_and_keeps_first_and_last_accesses(){
        let mut s=Speaker::default();
        s.pit_trace_push(true,0x43,0x34,5);assert_eq!(s.pit_trace_json(),"null");
        s.enable_pit_trace();
        for n in 0..200u64{s.pit_trace_push(n%2==0,0x40,n as u8,n);}
        let j=s.pit_trace_json();
        assert!(j.contains(r#""total":200"#)&&j.contains(r#"["out",40"#.replace("40","64").as_str()));
        assert!(j.contains(r#"["out",64,0,0]"#)&&j.contains(r#"["in",64,199,199]"#));
        assert!(!j.contains(r#"["out",64,100,100]"#.replace("out","in").as_str()));
    }
}


#[cfg(test)]
mod rom_port_capture_tests {
    use super::*;

    fn path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "pil-rom-capture-{name}-{}-{:?}.bin",
            std::process::id(), std::thread::current().id()
        ))
    }

    #[test]
    fn records_only_selected_port_and_preserves_byte_order() {
        let target = path("selected");
        let returned = with_rom_port_capture(0xe9, &target, || {
            record_rom_port(0xe9, b'A')?;
            record_rom_port(0x190, 0xee)?;
            record_rom_port(0xe9, b'B')?;
            Ok(42)
        }).unwrap();
        assert_eq!(returned, 42);
        assert_eq!(std::fs::read(&target).unwrap(), b"AB");
        std::fs::remove_file(target).unwrap();
    }

    #[test]
    fn flushes_bytes_and_clears_state_on_runner_error() {
        let target = path("runner-error");
        let err = with_rom_port_capture(0xe9, &target, || {
            record_rom_port(0xe9, b'Z')?;
            Err::<(), String>("ROM stopped".into())
        }).unwrap_err();
        assert_eq!(err, "ROM stopped");
        assert_eq!(std::fs::read(&target).unwrap(), b"Z");
        // Writes without an active capture must not append to the old file.
        record_rom_port(0xe9, b'!').unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"Z");
        std::fs::remove_file(target).unwrap();
    }

    #[test]
    fn refuses_to_overwrite_an_existing_file() {
        let target = path("existing");
        std::fs::write(&target, b"reference").unwrap();
        let err = with_rom_port_capture(0xe9, &target, || Ok(())).unwrap_err();
        assert!(err.contains("Cannot create ROM capture"));
        assert_eq!(std::fs::read(&target).unwrap(), b"reference");
        std::fs::remove_file(target).unwrap();
    }
}

#[cfg(test)]
mod tsc_tests {
    use super::*;

    #[test]
    fn clockless_tsc_and_adjust_track_exact_deltas() {
        let mut s = Speaker::default();
        assert_eq!(s.tsc_read(None, false), 0);
        assert_eq!(s.tsc_adjust_read(), 0);
        assert_eq!(s.tsc_read(None, true), 1);
        assert_eq!(s.tsc_read(None, true), 2);
        assert_eq!(s.tsc_read(None, false), 2);

        // Writing TSC updates IA32_TSC_ADJUST by (new - old).
        s.tsc_write(None, 1002);
        assert_eq!(s.tsc_read(None, false), 1002);
        assert_eq!(s.tsc_adjust_read(), 1000);

        // Shifting IA32_TSC_ADJUST forward and back shifts TSC by the same delta.
        s.tsc_adjust_write(None, 1500);
        assert_eq!(s.tsc_read(None, false), 1502);
        s.tsc_adjust_write(None, 500);
        assert_eq!(s.tsc_read(None, false), 502);

        // Full 64-bit round-trip including wrapping values.
        s.tsc_write(None, 0x9abc_def0_1234_5678);
        assert_eq!(s.tsc_read(None, false), 0x9abc_def0_1234_5678);
    }

    #[test]
    fn clocked_tsc_stays_near_written_value_and_applies_adjust() {
        let mut s = Speaker::default();
        // Prime the shared PIT/TSC anchor.
        let _ = s.pit_now(Some(0));
        s.tsc_write(Some(0), 0);
        let after_zero = s.tsc_read(Some(0), true);
        // Must stay small relative to 0 (not jump to PIT time * 100).
        assert!(after_zero >= 1 && after_zero < TSC_HZ, "unexpected TSC after zero write: {after_zero}");
        let second = s.tsc_read(Some(0), true);
        assert!(second > after_zero && second < TSC_HZ, "TSC did not advance monotonically: {after_zero} -> {second}");

        // Shifting IA32_TSC_ADJUST forward by 5000 shifts subsequent reads by at least 5000.
        let before_adj = s.tsc_read(Some(0), false);
        let adj_before = s.tsc_adjust_read();
        s.tsc_adjust_write(Some(0), adj_before.wrapping_add(5000));
        let after_adj = s.tsc_read(Some(0), false);
        let diff = after_adj.wrapping_sub(before_adj);
        assert!(diff >= 5000 && diff < TSC_HZ, "unexpected adjust delta: {diff}");
    }
}
