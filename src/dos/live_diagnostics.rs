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
