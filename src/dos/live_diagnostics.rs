//! On-demand, read-only DOS guest snapshots for the native host console.
//! Capture only between execution slices, while Session owns the Loaded state.
//! The first capture may opt into bounded dispatch tracing, which intentionally
//! disables native block execution until the user turns tracing off.
use super::*;
use std::time::{SystemTime,UNIX_EPOCH};

fn bda(p:&Loaded,address:u32,width:MemWidth)->Option<u32>{
    p.ram.load(address,width).ok()
}
fn number(value:Option<u32>)->String{
    value.map_or_else(||"null".into(),|v|v.to_string())
}
/// Standard DOS PSP:2Ch points to the environment. After its double NUL,
/// Dine's EXEC loader writes a count word (1) and the child's full path.
/// Treat this as best-effort, untrusted guest data: bound both scans.
fn current_program(p:&Loaded)->Option<String>{
    let psp=u32::from(p.dos.psp)*16;
    let segment=bda(p,psp+0x2c,MemWidth::Word)?;
    if segment==0{return None;}
    let base=segment.checked_mul(16)?;
    let mut previous_zero=false;
    for i in 0..0x8000u32{
        let value=bda(p,base.checked_add(i)?,MemWidth::Byte)? as u8;
        if value==0&&previous_zero{
            let count=bda(p,base.checked_add(i+1)?,MemWidth::Word)?;
            if count!=1{return None;}
            let start=base.checked_add(i+3)?;
            let mut bytes=Vec::new();
            for n in 0..260u32{
                let value=bda(p,start.checked_add(n)?,MemWidth::Byte)? as u8;
                if value==0{
                    return (!bytes.is_empty()).then(||String::from_utf8_lossy(&bytes).into_owned());
                }
                bytes.push(value);
            }
            return None;
        }
        previous_zero=value==0;
    }
    None
}
/// Raw first five rows of the active text page, character/attribute pairs.
/// Capture before mouse overlays or host palette conversion.
fn text_cells_hex(p:&Loaded,mode:Option<u32>)->Option<String>{
    if !mode.is_some_and(|m|matches!(m,0..=3|7)){return None;}
    let columns=bda(p,0x44a,MemWidth::Word)?.clamp(1,80);
    let page=bda(p,0x462,MemWidth::Byte)?&7;
    let size=bda(p,0x44c,MemWidth::Word)?;
    let origin=if p.vga.start_override{u32::from(p.vga.start())*2}else{page*size};
    let base=if mode==Some(7){0xb0000}else{0xb8000};
    let mut hex=String::with_capacity((columns*5*4)as usize);
    use std::fmt::Write as _;
    for index in 0..columns*5*2{
        let byte=bda(p,base+(origin+index)%32768,MemWidth::Byte)? as u8;
        write!(&mut hex,"{byte:02x}").ok()?;
    }
    Some(hex)
}
/// On-demand, byte-exact VGA12 validation data. The old snapshot only
/// contained a whole-screen RGB hash and BIOS/idle register values; that
/// could not distinguish a damaged 16-colour plane, palette or cursor mask.
/// This never reads via the guest A0000h bus, so it leaves VGA latches intact.
fn mode12_profile(p:&Loaded)->String{
    let Some(planes)=p.ram.planar() else{return r#"{"mapped":false}"#.into();};
    const LEN:usize=80*480; // 640 pixels per scanline, 8 pixels per byte
    let hash=|bytes:&[u8]|bytes.iter().take(LEN).fold(0xcbf29ce484222325u64,
        |h,b|(h^u64::from(*b)).wrapping_mul(0x100000001b3));
    let plane_hashes=(0..4).map(|n|format!(r#""{:016x}""#,hash(planes.plane(n))))
        .collect::<Vec<_>>().join(",");
    let mut histogram=[0usize;16];
    for offset in 0..LEN{for bit in 0..8{
        histogram[usize::from(planes.pixel(offset,bit))]+=1;
    }}
    let palette=p.vga.planar_rgb().iter().map(|[r,g,b]|
        format!(r#""{r:02x}{g:02x}{b:02x}""#)).collect::<Vec<_>>().join(",");
    format!(
        r#"{{"mapped":true,"active_seq":{:?},"active_gc":{:?},"latches":{:?},"plane_visible_hashes":[{plane_hashes}],"indexed_pixel_histogram":{histogram:?},"palette_rgb_hex":[{palette}]}}"#,
        planes.seq,planes.gc,planes.latch_bytes()
    )
}

/// Compare the visible indexed data to RGB scanout in fixed 16-row bands.
/// Use the same geometry, latched start and wrap as the unchained renderer;
/// reading backing planes directly must not touch the CPU's VGA latches.
fn unchained_profile(p:&Loaded)->Option<String>{
    if !p.booted||p.vga.vbe.active.is_some(){return None;}
    let (width,height,stride)=crate::pc::vga_regs::unchained_256_geometry(&p.vga)?;
    let planes=p.ram.planar().or(p.vga.font.as_ref()).or(p.vga.graphics_vram.as_ref())?;
    let frame_vblank=p.speaker.pit_peek().map(|now|crate::pc::ports::retrace_frame(now,p.vga.crtc()));
    let start=usize::from(p.vga.visible_start(frame_vblank));
    let mut counts=vec![0usize;(height+15)/16];
    let mut hashes=vec![0xcbf29ce484222325u64;counts.len()];
    for y in 0..height{
        for x in 0..width{
            let index=planes.peek(x&3,(start+y*stride+(x>>2))&0xffff);
            counts[y/16]+=usize::from(index!=0);
            hashes[y/16]=(hashes[y/16]^u64::from(index)).wrapping_mul(0x100000001b3);
        }
    }
    let hashes=hashes.iter().map(|h|format!(r#""{h:016x}""#)).collect::<Vec<_>>().join(",");
    Some(format!(r#"{{"width":{width},"height":{height},"stride":{stride},"visible_start":{start},"band_rows":16,"nonzero_indices_by_band":{counts:?},"index_hashes_by_band":[{hashes}]}}"#))
}

/// One JSON object, with no embedded newlines, for the append-only log.
/// The initial executable name belongs to the session; PSP and EXEC depth
/// distinguish a running child from the original COMMAND.COM loader.
fn stack_slots(p:&Loaded,paging:Option<crate::memory::Paging>,start:u32,width32:bool,count:usize)->Vec<String>{
    let mut out=Vec::with_capacity(count);
    for i in 0..count{
        let base=start.wrapping_add((i*if width32{4}else{2}) as u32);
        let Some(b0)=p.ram.diagnostic_ram_byte_in(paging,base) else{break;};
        let Some(b1)=p.ram.diagnostic_ram_byte_in(paging,base.wrapping_add(1)) else{break;};
        if width32{
            let Some(b2)=p.ram.diagnostic_ram_byte_in(paging,base.wrapping_add(2)) else{break;};
            let Some(b3)=p.ram.diagnostic_ram_byte_in(paging,base.wrapping_add(3)) else{break;};
            let v=u32::from_le_bytes([b0,b1,b2,b3]);
            out.push(format!(r#""{v:08x}""#));
        }else{
            let v=u16::from_le_bytes([b0,b1]);
            out.push(format!(r#""{v:04x}""#));
        }
    }
    out
}

fn stack_json(p:&Loaded)->String{
    let paging=p.image.segment_state().ram_paging();
    let ss_seg=p.image.segments[2];
    let big=matches!(ss_seg.access,crate::address::SegmentAccess::Data{big:true,..});
    let sp=if big{p.cpu.regs[4]}else{p.cpu.regs[4]&0xffff};
    let linear=ss_seg.base.wrapping_add(sp);
    let values=stack_slots(p,paging,linear,big,if big{64}else{32});
    let ebp=p.cpu.regs[5];
    let frame_values=if big&&ebp!=sp&&ebp.wrapping_sub(sp)<0x4000{
        stack_slots(p,paging,ss_seg.base.wrapping_add(ebp),true,16)
    }else{Vec::new()};
    format!(
        r#"{{"ss":{},"sp":{sp},"linear":{linear},"width":{},"values":[{}],"frame_values":[{}]}}"#,
        p.selectors[2],if big{32}else{16},values.join(","),frame_values.join(",")
    )
}

fn devices_json(p:&Loaded)->String{
    let ((status,error,control,head,transfer),atapi)=p.ata.diagnostic();
    let units=p.ata.activity().iter().map(|u|{
        let last=u.last_command.map_or_else(||"null".to_string(),|cmd|cmd.to_string());
        let failure=u.last_failure.map_or_else(||"null".to_string(),|(cmd,error)|format!(r#"{{"command":{cmd},"error":{error}}}"#));
        format!(r#"{{"commands":{},"identifies":{},"reads":{},"writes":{},"failures":{},"last_command":{last},"last_failure":{failure}}}"#,
            u.commands,u.identifies,u.reads,u.writes,u.failures)
    }).collect::<Vec<_>>().join(",");
    let ata_json=format!(r#"{{"status":{status},"error":{error},"control":{control},"head":{head},"transfer":"{transfer}","units":[{units}]}}"#);
    let atapi_json=atapi.map_or_else(||"null".into(),|(status,error,reason,control,head,irq_pending,phase)|
        format!(r#"{{"status":{status},"error":{error},"reason":{reason},"control":{control},"head":{head},"irq_pending":{irq_pending},"phase":"{phase}"}}"#));
    let (dor,cmd_len,res_len,sense_len)=p.fdc.diagnostic();
    let fdc_json=format!(r#"{{"dor":{dor},"command_len":{cmd_len},"result_len":{res_len},"sense_len":{sense_len}}}"#);
    let (sa,sb,sc,irq_raised)=p.rtc.diagnostic();
    let rtc_json=format!(r#"{{"status_a":{sa},"status_b":{sb},"status_c":{sc},"irq_raised":{irq_raised}}}"#);
    let com1_json=p.com1.as_ref().map_or_else(||"null".into(),|s|{
        let (mcr,ier,iir,lsr,rx_len,irq_active,irq_line)=s.diagnostic();
        format!(r#"{{"mcr":{mcr},"ier":{ier},"iir":{iir},"lsr":{lsr},"rx_len":{rx_len},"irq_active":{irq_active},"irq_line":{irq_line}}}"#)
    });
    format!(r#"{{"ata":{ata_json},"atapi":{atapi_json},"fdc":{fdc_json},"rtc":{rtc_json},"com1":{com1_json}}}"#)
}

pub(super) fn capture(p:&Loaded,steps:usize,host_pending:usize,status:&str,recent_exceptions:&[ExceptionSite])->String{
    let timestamp=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    let mode=bda(p,0x449,MemWidth::Byte).map(|n|n&0x7f);
    let graphics=p.vga.vbe.active.is_some()||mode.is_some_and(|n|!matches!(n,0..=3|7));
    let (master,slave)={let [m,s]=p.speaker.pic.diagnostic();(m,s)};
    let pic=|(base,mask,request,in_service):(u8,u8,u8,u8)|format!(
        r#"{{"base":{base},"imr":{mask},"irr":{request},"isr":{in_service}}}"#);
    let optional_u64=|n:Option<u64>|n.map_or_else(||"null".to_string(),|n|n.to_string());
    let interrupts=format!(
        r#"{{"real_mode":{},"paging":{},"halted":{},"master":{},"slave":{},"timer_ready":{},"bda_ticks":{},"timer_ticks":{},"pit_irq_edges":{},"pit_clock":{},"transitions":{},"recent_cs":{}}}"#,
        p.image.real_mode,p.image.paging,p.halted,pic(master),pic(slave),p.speaker.pic.timer_ready(),
        number(bda(p,0x46c,MemWidth::Dword)),p.timer_ticks,number(p.speaker.irq_edges),
        optional_u64(p.speaker.pit_peek()),p.transitions.events_json(),p.transitions.cs_changes_json()
    );
    let video=format!(
        r#"{{"bios_mode":{},"graphics_mode":{graphics},"bios_columns":{},"bios_page_start":{},"crtc_start":{},"crtc_start_override":{},"cga_mode_control":{},"attribute_mode_control":{},"sequencer":{:?},"graphics_controller":{:?},"display_mode":{},"crtc":{:?},"attribute_registers":{:?}}}"#,
        number(mode),number(bda(p,0x44a,MemWidth::Word)),
        number(bda(p,0x44e,MemWidth::Word)),p.vga.start(),
        p.vga.start_override,p.vga.cga_mode(),p.vga.attr[16],
        p.vga.idle.seq,p.vga.idle.gc,p.vga.display.mode,p.vga.crtc(),p.vga.attr
    );
    // Distinguish the three possible pointer sources in setup screens.
    // The host cursor's Auto/Show/Hide policy lives in Front, not Machine.
    // The DOS software cursor is drawn as an RGB overlay by desktop_vga_frame;
    // a booted OS using PS/2 or COM1 draws its pointer into VGA guest pixels.
    let mouse=p.dos.mouse.view();
    let pointer=format!(
        r#"{{"dos_driver_present":{},"dos_driver_active":{},"dos_cursor_visible":{},"dos_cursor_x":{},"dos_cursor_y":{},"dos_max_x":{},"dos_max_y":{},"ps2_stream_active":{},"com1_stream_active":{}}}"#,
        mouse.present,mouse.active,mouse.visible,mouse.x,mouse.y,mouse.max_x,
        mouse.max_y,p.speaker.ps2_mouse_active(),
        p.com1.as_ref().is_some_and(crate::pc::serial::Serial::mouse_active)
    );
    let mode12_memory=if mode==Some(0x12)&&p.vga.vbe.active.is_none(){
        mode12_profile(p)
    }else{"null".into()};
    let scanout_frame=super::desktop_vga_raw(p).map(|(width,height,pixels)|{
        let non_black=pixels.iter().filter(|&&pixel|pixel!=0).count();
        let hash=pixels.iter().fold(0xcbf29ce484222325u64,|hash,pixel|(hash^u64::from(*pixel)).wrapping_mul(0x100000001b3));
        let bands=pixels.chunks(width*16).map(|band|band.iter().filter(|&&pixel|pixel!=0).count()).collect::<Vec<_>>();
        format!(r#"{{"width":{width},"height":{height},"non_black_pixels":{non_black},"rgb_hash":"{hash:016x}","band_rows":16,"non_black_by_band":{bands:?}}}"#)
    }).unwrap_or_else(||"null".into());
    let unchained_256_memory=unchained_profile(p).unwrap_or_else(||"null".into());
    let mode13_memory=if mode==Some(0x13)||unchained_256_memory!="null"{
        let linear=p.ram.bytes().get(0xa0000..0xb0000).unwrap_or(&[]);
        let byte_hash=|bytes:&[u8]|bytes.iter().fold(0xcbf29ce484222325u64,|hash,byte|(hash^u64::from(*byte)).wrapping_mul(0x100000001b3));
        let planar=p.ram.planar().or(p.vga.font.as_ref()).or(p.vga.graphics_vram.as_ref()).map(|planes|format!("[{}]",(0..4).map(|n|{
            let plane=planes.plane(n);let nonzero=plane.iter().filter(|&&byte|byte!=0).count();
            format!(r#"{{"nonzero_bytes":{nonzero},"hash":"{:016x}"}}"#,byte_hash(plane))
        }).collect::<Vec<_>>().join(","))).unwrap_or_else(||"null".into());
        let dac_nonblack=(0..256).filter(|&n|p.vga.dac(n)!=[0,0,0]).count();
        let dac_hash=(0..256).flat_map(|n|p.vga.dac(n)).fold(0xcbf29ce484222325u64,|hash,byte|(hash^u64::from(byte)).wrapping_mul(0x100000001b3));
        let linear_nonzero=linear.iter().filter(|&&byte|byte!=0).count();
        format!(r#"{{"linear_nonzero_bytes":{linear_nonzero},"linear_hash":"{:016x}","planar_planes":{planar},"dac_nonblack_entries":{dac_nonblack},"dac_hash":"{dac_hash:016x}","dac_mask":{}}}"#,byte_hash(linear),p.vga.dac_mask())
    }else{"null".into()};
    let text_cells=text_cells_hex(p,mode).map_or_else(||"null".into(),|v|stoplog::quote(&v));
    let text_write_watch=p.ram.text_watch_json();
    let service_trace=p.services_trace.json();
    let pit_trace=p.speaker.pit_trace_json();
    let vga_trace=p.speaker.vga_trace_json();
    let soundblaster_trace=p.sb.trace_json();
    let planar_trace=p.ram.planar_trace_json();
    let head=bda(p,0x41a,MemWidth::Word);
    let tail=bda(p,0x41c,MemWidth::Word);
    let valid=|n:u32|(0x1e..0x3e).contains(&n)&&n&1==0;
    let bios_queued=match(head,tail){
        (Some(h),Some(t)) if valid(h)&&valid(t)=>Some((t+32-h)%32/2),
        _=>None,
    };
    let (irq_queued,controller_unread,controller_latch)=p.speaker.kbd.diagnostic();
    let keyboard=format!(
        r#"{{"host_pending":{host_pending},"bios_head":{},"bios_tail":{},"bios_queued":{},"irq_queued":{irq_queued},"controller_unread":{controller_unread},"controller_latch":{},"irq1_announced":{},"keyboard_disabled":{},"aux_irq_pending":{}}}"#,
        number(head),number(tail),number(bios_queued),
        number(controller_latch.map(u32::from)),controller_unread&&p.speaker.kbd.signalled,
        p.speaker.kbd.disabled,p.speaker.ps2_mouse_irq_pending()
    );
    let disk_io=[0x80,0x81,0xe0].into_iter().filter_map(|drive|{
        let disk=p.disks.get(drive)?;
        Some(format!(r#""{drive:02X}":{{"bytes_read":{},"bytes_written":{}}}"#,disk.bytes_read,disk.bytes_written))
    }).collect::<Vec<_>>().join(",");
    let pc=history::Dispatch::capture(p).json();
    let limit=if p.history.capacity()>32{p.history.capacity()}else{16};
    let recent=p.history.recent_json(limit);
    let short_loops=p.history.short_loops_json();
    let exceptions_json=format!("[{}]",recent_exceptions.iter().map(|e|format!(
        r#"{{"vector":{},"name":{},"location":"{:04X}:{:08X}","detail":{},"diagnostic":{}}}"#,
        e.vector,stoplog::quote(crate::interrupt::name(e.vector)),e.cs,e.eip,
        stoplog::quote(&e.detail),stoplog::quote(&e.diagnostic)
    )).collect::<Vec<_>>().join(","));
    let stack=stack_json(p);
    let devices=devices_json(p);
    let program=stoplog::quote(&String::from_utf8_lossy(&p.dos.own_name));
    let active=current_program(p).map_or_else(||"null".into(),|s|stoplog::quote(&s));
    format!(
        r#"{{"schema":1,"time_unix_ms":{timestamp},"status":{},"cpu_model":{},"steps":{steps},"initial_executable":{program},"active_executable":{active},"current_psp":"{:04X}","exec_depth":{},"current_instruction":{pc},"history_enabled":{},"history_capacity":{},"recent_dispatches":{recent},"recent_exceptions":{exceptions_json},"short_loops":{short_loops},"interrupts":{interrupts},"disk_io":{{{disk_io}}},"video":{video},"pointer":{pointer},"scanout_frame":{scanout_frame},"mode12_memory":{mode12_memory},"mode13_memory":{mode13_memory},"unchained_256_memory":{unchained_256_memory},"text_cells_first5_hex":{text_cells},"text_write_watch":{text_write_watch},"service_trace":{service_trace},"planar_trace":{planar_trace},"pit_trace":{pit_trace},"vga_register_trace":{vga_trace},"soundblaster_trace":{soundblaster_trace},"keyboard":{keyboard},"stack":{stack},"devices":{devices}}}"#,
        stoplog::quote(status),stoplog::quote(p.image.cpu_model.name()),p.dos.psp,p.dos.exec.len(),p.history.enabled(),p.history.capacity()
    )
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn live_snapshot_leaves_dispatch_history_opt_in(){
        // Infinite guest loop. The host is able to inspect it without a stop.
        let mut p=load(&[0xeb,0xfe],"SPIN.COM").unwrap();
        p.history=history::History::default(); // independent of the test runner environment
        let mut session=session::Session::new(p);
        let before=session.machine().unwrap().cpu.eip;
        let first=session.live_snapshot(3).unwrap();
        assert!(!session.machine().unwrap().history.enabled());
        assert!(first.contains(r#""history_enabled":false"#));
        assert!(first.contains(r#""vga_register_trace":{"enabled":true,"total":0"#));
        assert!(first.contains(r#""host_pending":3"#));
        assert!(first.contains(r#""cpu_model":"386""#));
        assert!(first.contains(r#""disk_io":{}"#));
        assert!(first.contains(r#""current_psp":"#));
        assert!(first.contains(r#""active_executable":"#));
        assert!(current_program(session.machine().unwrap()).unwrap().to_ascii_uppercase().ends_with("SPIN.COM"));
        assert!(first.contains(r#""bios_mode":3"#));
        assert!(first.contains(r#""pointer":{"dos_driver_present":false"#));
        assert!(first.contains(r#""scanout_frame":{"width":720,"height":400"#));
        assert!(first.contains(r#""text_cells_first5_hex":"2007"#));
        assert!(first.contains(r#""recent_dispatches":[]"#));
        assert!(!first.contains('\n'));
        assert_eq!(session.machine().unwrap().cpu.eip,before);
        session.enable_live_trace(32).unwrap();
        session.run(24).unwrap();
        let second=session.live_snapshot(0).unwrap();
        assert!(second.contains(r#""recent_dispatches":[{"sequence":"#));
        assert!(second.contains(r#""steps":24"#));
        let recent=second.split(r#""recent_dispatches":"#).nth(1).unwrap().split(r#","recent_exceptions":"#).next().unwrap();
        assert_eq!(recent.matches(r#""sequence":"#).count(),16);
        assert!(!second.contains('\n'));
        session.disable_live_trace().unwrap();
        assert!(!session.machine().unwrap().history.enabled());
    }
    #[test]
    fn dispatch_sample_is_bounded_and_restores_normal_execution(){
        let mut p=load(&[0xeb,0xfe],"SPIN.COM").unwrap();
        p.history=history::History::default();
        let mut session=session::Session::new(p);
        let sample=session.sample_dispatches(50000,2).unwrap();
        assert_eq!(session.steps(),256);
        assert!(sample.contains(r#""time_unix_ms":"#));
        assert!(sample.contains(r#""host_pending":2"#));
        let recent=sample.split(r#""recent_dispatches":"#).nth(1).unwrap().split(r#","recent_exceptions":"#).next().unwrap();
        assert_eq!(recent.matches(r#""sequence":"#).count(),256);
        assert!(!session.machine().unwrap().history.enabled());
        session.sample_dispatches(7,0).unwrap();
        assert_eq!(session.steps(),263);
        assert!(session.live_snapshot(0).unwrap().contains(r#""history_enabled":false"#));
    }
    #[test]
    fn live_snapshot_retains_the_approach_to_a_stable_two_instruction_loop(){
        // MOV AX,1234h; NOP; JMP back to NOP.
        let mut p=load(&[0xb8,0x34,0x12,0x90,0xeb,0xfd],"SPIN.COM").unwrap();
        let initial=history::Dispatch::capture(&p).json();
        p.history=history::History::new(64);
        let mut session=session::Session::new(p);
        session.run(128).unwrap();
        let p=session.machine().unwrap();
        assert!(!p.history.json().contains(&initial));
        let loops=p.history.short_loops_json();
        assert!(loops.contains(&initial),"{loops}");
        assert_eq!(loops.matches(r#""dispatches":"#).count(),1);
        let snapshot=session.live_snapshot(0).unwrap();
        assert!(snapshot.contains(&format!(r#""short_loops":{loops}"#)));
        session.run(128).unwrap();
        assert_eq!(session.machine().unwrap().history.short_loops_json(),loops);
    }

    #[test]
    fn live_snapshot_reports_pic_requests_without_changing_pic_selection(){
        let mut p=load(&[0x90],"IRQ.COM").unwrap();
        p.speaker.pic.raise_timer();
        p.speaker.pic.acknowledge_timer();
        p.speaker.pic.raise_timer();
        p.speaker.pic.write(0x21,1).unwrap();
        p.speaker.pic.write(0x20,0x0b).unwrap();
        let before=p.speaker.pic.clone();
        let json=capture(&p,0,0,"running",&[]);
        assert!(json.contains(r#""master":{"base":8,"imr":1,"irr":1,"isr":1}"#),"{json}");
        assert!(json.contains(r#""timer_ready":false"#));
        assert_eq!(p.speaker.pic,before);
    }

    #[test]
    fn explicit_dos_history_can_be_enabled_without_running_guest(){
        let p=load(&[0xeb,0xfe],"SPIN.COM").unwrap();
        let mut session=session::Session::new(p);
        let before=session.machine().unwrap().cpu.eip;
        session.enable_live_trace(256).unwrap();
        assert_eq!(session.machine().unwrap().history.capacity(),256);
        assert_eq!(session.machine().unwrap().cpu.eip,before);
        session.run(32).unwrap();
        let snapshot=session.live_snapshot(0).unwrap();
        assert!(snapshot.contains(r#""history_capacity":256"#));
        assert!(snapshot.contains(r#""recent_dispatches":[{"sequence":"#));
        let recent=snapshot.split(r#""recent_dispatches":"#).nth(1).unwrap().split(r#","recent_exceptions":"#).next().unwrap();
        assert_eq!(recent.matches(r#""sequence":"#).count(),32);
        session.disable_live_trace().unwrap();
        assert_eq!(session.machine().unwrap().history.capacity(),0);
    }
    #[test]
    fn text_diagnostics_capture_exact_guest_character_and_attribute_bytes(){
        let mut p=load(&[0xcd,0x20],"VC.COM").unwrap();
        p.ram.store(0x449,MemWidth::Byte,2).unwrap();
        // VisiCalc A1 near the top of the sheet, with black-on-black '1'.
        p.ram.store(0xb8000+(3*80+1)*2,MemWidth::Word,0x0031).unwrap();
        let hex=text_cells_hex(&p,Some(2)).unwrap();
        let offset=(3*80+1)*4;
        assert_eq!(&hex[offset..offset+4],"3100");
        assert_eq!(hex.len(),80*5*4);
        assert_eq!(text_cells_hex(&p,Some(0x13)),None);
    }
    #[test]
    fn win95_mode12_snapshot_exposes_active_planes_palette_and_histogram(){
        let mut p=load(&[0x90],"VGA12.COM").unwrap();
        p.booted=true;p.cpu.regs[0]=0x12;console::display(&mut p,0).unwrap();
        let profile=mode12_profile(&p);
        assert!(profile.contains(r#""mapped":true"#),"{profile}");
        assert!(profile.contains(r#""active_gc":[0, 0, 0, 0, 0, 0, 5, 15, 255]"#),"{profile}");
        assert!(profile.contains(r#""indexed_pixel_histogram":[307200, 0"#),"{profile}");
        assert_eq!(profile.matches("palette_rgb_hex").count(),1);
        assert!(profile.contains("palette_rgb_hex"));
        p.ram.planar_mut().unwrap().set_pixel(0,0,7);
        let before=p.ram.planar().unwrap().latch_bytes();
        let json=capture(&p,0,0,"running",&[]);
        assert!(json.contains(r#""mode12_memory":{"mapped":true"#),"{json}");
        assert!(json.contains(r#""indexed_pixel_histogram":[307199, 0, 0, 0, 0, 0, 0, 1"#),"{json}");
        assert_eq!(p.ram.planar().unwrap().latch_bytes(),before,
            "screen-mode diagnostics must not disturb guest VGA latches");
    }

    #[test]
    fn graphics_snapshot_reports_framebuffer_content_summary(){
        let mut p=load(&[0xcd,0x20],"FRAME.COM").unwrap();
        p.ram.store(0x449,MemWidth::Byte,0x13).unwrap();
        p.ram.store(0xa0000,MemWidth::Byte,1).unwrap();
        let snapshot=capture(&p,0,0,"running",&[]);
        assert!(snapshot.contains(r#""pointer":{"dos_driver_present":false"#),"{snapshot}");
        assert!(snapshot.contains(r#""ps2_stream_active":false"#),"{snapshot}");
        assert!(snapshot.contains(r#""scanout_frame":{"width":320,"height":200,"non_black_pixels":1,"rgb_hash":""#),"{snapshot}");
        assert!(snapshot.contains(r#""mode13_memory":{"linear_nonzero_bytes":1,"linear_hash":""#),"{snapshot}");
    }
    #[test]
    fn service_trace_keeps_mode_sets_after_polling_evicts_general_ring(){
        let p=load(&[0xcd,0x20],"TRACE.COM").unwrap();
        let mut trace=history::ServiceTrace::default();trace.enable();
        for mode in [0x13u16,0x03,0x13]{trace.record(&p,0x10,(0x1234,0x5678),[mode,0,0,0,0,0]);}
        for _ in 0..300{trace.record(&p,0x16,(0x1234,0x567a),[0x0100,0,0,0,0,0]);}
        let json=trace.json();
        assert!(!json.split(r#""calls":["#).nth(1).unwrap().split(r#"],"video_mode_calls""#).next().unwrap().contains(r#""ax":19"#));
        assert!(json.contains(r#""video_mode_calls":[{"sequence":0,"location":"1234:5678","ax":19"#),"{json}");
        assert!(json.contains(r#"{"sequence":2,"location":"1234:5678","ax":19"#),"{json}");
    }
    #[test]
    fn vbe_discovery_and_mode_set_survive_unrelated_service_polling(){
        let mut p=load(&[0x90],"VBE.COM").unwrap();
        let mut trace=history::ServiceTrace::default();trace.enable();
        p.cpu.regs[0]=0x004f;
        trace.record(&p,0x10,(0x1234,0x5678),[0x4f00,0,0,0,0,0]);
        p.cpu.regs[0]=0x014f;
        trace.record(&p,0x10,(0x1234,0x567a),[0x4f02,0x4101,0,0,0,0]);
        for _ in 0..300{trace.record(&p,0x16,(0x1234,0x567c),[0x0100,0,0,0,0,0]);}
        let json=trace.json();
        let vbe=json.split(r#""vbe_calls":["#).nth(1).unwrap().split(r#"],"memory_calls""#).next().unwrap();
        assert!(vbe.contains(r#""ax":20224"#),"{json}");
        assert!(vbe.contains(r#""ax":20226,"bx":16641"#),"{json}");
        assert!(vbe.contains(r#""result_ax":335"#),"{json}");
        assert!(json.contains(r#""video_mode_calls":[{"sequence":1,"location":"1234:567A","ax":20226"#),"{json}");
        trace.enable();
        assert!(trace.json().contains(r#""vbe_calls":[]"#));
    }
    #[test]
    fn whole_screen_text_write_watch_tracks_changed_bytes_and_runtime_site(){
        let p=load(&[0xeb,0xfe],"GENERIC.COM").unwrap();
        let mut session=session::Session::new(p);
        assert!(!session.machine().unwrap().ram.text_watch_enabled());
        session.start_text_write_watch().unwrap();
        let p=session.machine_mut().unwrap();
        p.ram.text_watch_site(0x1234,0x5678);
        // CGA page 0, later text page and the MDA aperture.
        // Change the attribute too: the initialized screen already uses 07h.
        p.ram.store(0xb8000,MemWidth::Word,0x1f31).unwrap();
        p.ram.store(0xb9000,MemWidth::Byte,0x41).unwrap();
        p.ram.write_bytes(0xb0000,&[0x42,0x1f]).unwrap();
        // An identical write must not generate a spurious event.
        p.ram.store(0xb9000,MemWidth::Byte,0x41).unwrap();
        // Normal DOS memory is outside the watched region.
        p.ram.store(0x2000,MemWidth::Byte,0x44).unwrap();
        let json=p.ram.text_watch_json();
        assert!(json.contains(r#""total":5"#),"{json}");
        assert!(json.contains(r#""address":753664"#),"{json}"); // B8000h
        assert!(json.contains(r#""address":757760"#),"{json}"); // B9000h
        assert!(json.contains(r#""address":720896"#),"{json}"); // B0000h
        assert!(json.contains(r#""cs":"1234","ip":"5678""#),"{json}");
        let snapshot=session.live_snapshot(0).unwrap();
        assert!(snapshot.contains(r#""text_write_watch":{"enabled":true"#));
        session.stop_text_write_watch().unwrap();
        assert!(!session.machine().unwrap().ram.text_watch_enabled());
        assert!(session.machine().unwrap().ram.text_watch_json().contains(r#""enabled":false"#));
    }
    #[test]
    fn bios_service_trace_is_opt_in_and_exported_without_dispatch_history(){
        for paragraphs in [0u16,1]{
        let mut p=load(&[0xcd,0x10,0xcd,0x20],"VID.COM").unwrap();
        p.history=history::History::default();
        // The same instruction bytes through two real-mode CS:IP aliases.
        p.cpu.regs[0]=0x0f00; // Supported BIOS video-mode query.
        p.selectors[1]+=paragraphs;p.image.selectors=p.selectors;
        p.image.segments[1]=crate::address::SegmentCache::real_mode(p.selectors[1]);
        p.cpu.eip-=u32::from(paragraphs)*16;
        let entry=p.cpu.eip;
        let location=format!(r#""location":"{:04X}:{entry:04X}""#,p.selectors[1]);
        let mut session=session::Session::new(p);
        assert!(!session.machine().unwrap().services_trace.enabled());
        session.enable_service_trace().unwrap();
        assert!(!session.machine().unwrap().history.enabled());
        session.run(1).unwrap();
        let trace=session.machine().unwrap().services_trace.json();
        assert!(trace.contains(r#""vector":"10""#),"{trace}");
        assert!(trace.contains(&location),"{trace}");
        assert_eq!(session.machine().unwrap().cpu.eip,entry+2);
        let snapshot=session.live_snapshot(0).unwrap();
        assert!(snapshot.contains(r#""service_trace":{"enabled":true"#));
        assert!(snapshot.contains(r#""soundblaster_trace":{"total":0"#));
        session.disable_service_trace().unwrap();
        assert!(session.machine().unwrap().services_trace.json().contains(r#""enabled":false"#));
        }
    }
    #[test]
    fn live_snapshot_preserves_preexisting_dispatch_history(){
        let mut p=load(&[0xeb,0xfe],"SPIN.COM").unwrap();
        p.history=history::History::new(64);
        let mut session=session::Session::new(p);
        let _=session.live_snapshot(0).unwrap();
        assert_eq!(session.machine().unwrap().history.capacity(),64);
    }
    #[test]
    fn live_snapshot_captures_paged_stack_and_devices_passively(){
        let mut p=load(&[0x90],"STACK.COM").unwrap();
        crate::pc::serial::attach(&mut p).unwrap();
        // Map linear page 0x10000 to physical page 0x12000 (clean PDE/PTE: no A/D bits).
        p.ram.store(0x2000,MemWidth::Dword,0x3007).unwrap();
        p.ram.store(0x3040,MemWidth::Dword,0x12007).unwrap();
        // Stack slots at 0x10100 (ESP=0x100) and frame slots at 0x10140 (EBP=0x140).
        p.ram.store(0x12100,MemWidth::Dword,0xc000_8e27).unwrap();
        p.ram.store(0x12104,MemWidth::Dword,0xdead_beef).unwrap();
        p.ram.store(0x12140,MemWidth::Dword,0x1234_5678).unwrap();
        p.image.real_mode=false;
        p.image.msw=0x11;
        p.image.paging=true;
        p.image.controls[1]=0x2000;
        p.image.selectors[2]=0x30;
        p.selectors[2]=0x30;
        p.image.segments[2]=crate::address::SegmentCache{
            base:0,
            limit:u32::MAX,
            access:crate::address::SegmentAccess::Data{writable:true,expand_down:false,big:true,dpl:0},
        };
        p.cpu.regs[4]=0x10100;
        p.cpu.regs[5]=0x10140;
        // Simulate between-slice host view where Ram::paging is None.
        p.ram.host_access();
        let snapshot=capture(&p,1,0,"running",&[]);
        assert!(snapshot.contains(r#""stack":{"ss":48,"sp":65792,"linear":65792,"width":32,"values":["c0008e27","deadbeef""#),"{snapshot}");
        assert!(snapshot.contains(r#""frame_values":["12345678""#),"{snapshot}");
        assert!(snapshot.contains(r#""devices":{"ata":{"#),"{snapshot}");
        assert!(snapshot.contains(r#""fdc":{"#),"{snapshot}");
        assert!(snapshot.contains(r#""rtc":{"#),"{snapshot}");
        assert!(snapshot.contains(r#""com1":{"#),"{snapshot}");
        assert!(!p.ram.tlb_contains(0x10100));
        assert_eq!(p.ram.load(0x2000,MemWidth::Dword).unwrap(),0x3007);
        assert_eq!(p.ram.load(0x3040,MemWidth::Dword).unwrap(),0x12007);
    }
}
