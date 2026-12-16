use super::*;
use crate::pc::vga_regs::*;

/// CRTC 00h-18h, attribute 00h-14h, graphics controller 00h-08h and
/// sequencer 00h-04h of the standard VGA modes 13h and 12h (IBM VGA
/// register values), and the miscellaneous output.
const MODE13:([u8;25],[u8;21],[u8;9],[u8;5],u8)=(
    [0x5f,0x4f,0x50,0x82,0x54,0x80,0xbf,0x1f,0x00,0x41,0,0,0,0,0,0,0x9c,0x8e,0x8f,0x28,0x40,0x96,0xb9,0xa3,0xff],
    [0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,0x41,0,0x0f,0,0],
    [0,0,0,0,0,0x40,0x05,0x0f,0xff],[0x03,0x01,0x0f,0x00,0x0e],0x63);
const MODE12:([u8;25],[u8;21],[u8;9],[u8;5],u8)=(
    [0x5f,0x4f,0x50,0x82,0x54,0x80,0x0b,0x3e,0x00,0x40,0,0,0,0,0,0,0xea,0x8c,0xdf,0x28,0x00,0xe7,0x04,0xe3,0xff],
    [0,1,2,3,4,5,0x14,7,0x38,0x39,0x3a,0x3b,0x3c,0x3d,0x3e,0x3f,0x01,0,0x0f,0,0],
    [0,0,0,0,0,0,0x05,0x0f,0xff],[0x03,0x01,0x0f,0x00,0x06],0xe3);

/// (port, value) pairs a register-level mode set writes, in svgalib's
/// order: miscellaneous output, sequencer under synchronous reset, CRTC
/// (unprotected first), graphics controller, attribute controller, then
/// the attribute index with bit 5 set (display on). A port with bit 15 set
/// is a word OUT of index and data.
fn mode_set(m:&([u8;25],[u8;21],[u8;9],[u8;5],u8))->Vec<(u16,u16)>{
    let (crtc,attr,gc,seq,misc)=m;
    let mut out=vec![(0x3c2,u16::from(*misc)),(0x83c4,0x0100)];
    for i in 1..5{out.push((0x83c4,u16::from(seq[i])<<8|i as u16));}
    out.push((0x83c4,0x0300));
    out.push((0x83d4,0x0e11));
    for (i,v) in crtc.iter().enumerate(){out.push((0x83d4,u16::from(*v)<<8|i as u16));}
    for (i,v) in gc.iter().enumerate(){out.push((0x83ce,u16::from(*v)<<8|i as u16));}
    for (i,v) in attr.iter().enumerate(){out.push((0x3c0,i as u16));out.push((0x3c0,u16::from(*v)));}
    out.push((0x3c0,0x20));
    out
}

#[test]
fn crtc_horizontal_display_end_can_be_rewritten(){
    let mut v=vga::Vga::default();
    v.io(0x3d4,false,17).unwrap();
    v.io(0x3d5,false,0x0e).unwrap();
    v.io(0x3d4,false,4).unwrap();
    let result=v.io(0x3d5,false,0x50);
    assert!(result.is_ok(),"{result:?}");
    assert_eq!(v.crtc()[4],0x50);
}

/// A 1.44 MB image whose boot sector reads the (port, value) table from
/// sectors 2-3 to 0000:7E00 through INT 13h, plays it, then
/// stores `pixel` bytes (offset, value) through ES=A000h and stops.
fn image(table:&[(u16,u16)],extra:&[(u16,u16)],pixels:&[(u16,u8)])->Vec<u8>{
    let mut code=vec![
        0x31,0xc0,0x8e,0xc0,        // xor ax,ax; mov es,ax
        0xb8,0x02,0x02,0xbb,0x00,0x7e, // mov ax,0202h; mov bx,7E00h
        0xb9,0x02,0x00,0xba,0x00,0x00, // mov cx,0002h; mov dx,0
        0xcd,0x13,                  // int 13h
        0xbe,0x00,0x7e,             // mov si,7E00h
        0xad,                       // next: lodsw (port)
        0x89,0xc2,                  // mov dx,ax
        0x85,0xc0,                  // test ax,ax
        0x74,0x0f,                  // jz done
        0xad,                       // lodsw (value)
        0xf6,0xc6,0x80,             // test dh,80h
        0x75,0x03,                  // jnz word
        0xee,                       // out dx,al
        0xeb,0xf0,                  // jmp next
        0x80,0xe6,0x7f,             // word: and dh,7Fh
        0xef,                       // out dx,ax
        0xeb,0xea,                  // jmp next
        0xb8,0x00,0xa0,0x8e,0xc0,   // done: mov ax,A000h; mov es,ax
    ];
    for &(at,v) in pixels{let [lo,hi]=at.to_le_bytes();code.extend_from_slice(&[0x26,0xc6,0x06,lo,hi,v]);}
    code.extend_from_slice(&[0xfa,0xf4]);
    assert!(code.len()<0x100);
    let mut disk=vec![0u8;1_474_560];
    disk[..code.len()].copy_from_slice(&code);
    let mut at=0x200;
    for &(port,value) in table.iter().chain(extra){
        disk[at..at+2].copy_from_slice(&port.to_le_bytes());disk[at+2..at+4].copy_from_slice(&value.to_le_bytes());at+=4;
    }
    assert!(at<0x600);
    disk[510]=0x55;disk[511]=0xaa;
    disk
}

#[test]
fn a_booted_machine_sets_mode_13h_through_the_registers_and_draws_chained_pixels(){
    let disk=image(&mode_set(&MODE13),&[],&[(5,0x2a),(320,0x07)]);
    let mut p=boot(&disk,0).unwrap();
    p.select_fpu(false).ok();
    let r=run(p,4000).unwrap();
    assert!(!matches!(r.stop,Stop::Fault(_)|Stop::Service(_)|Stop::MissingEncoding{..}),"{:?}",r.stop);
    let p=&r.loaded;
    assert_eq!(p.vga.display,vga::Display{mode:0x13,columns:40,rows:25});
    // Chain-4: byte n lands in plane n&3 at n>>2.
    let planes=p.ram.planar().expect("planes at A0000h");
    assert_eq!((planes.peek(1,1),planes.peek(0,80)),(0x2a,0x07));
    let (w,h,frame)=desktop_vga_frame(p).unwrap();
    assert_eq!((w,h),(320,200));
    let rgb=|i:usize|{let [r,g,b]=p.vga.dac(i).map(|c|u32::from((u16::from(c)*255/63)as u8));r<<16|g<<8|b};
    assert_eq!((frame[5],frame[320]),(rgb(0x2a),rgb(7)));
}

#[test]
fn a_booted_machine_sets_mode_12h_writes_planes_and_returns_to_text(){
    // Mode 12h, map mask plane 2 only, then two pixels; then the text
    // registers of mode 3 (GC 06h = 0Eh puts B8000h back as RAM).
    let back=[(0x83c4,0x0402),(0x83c4,0x0204),(0x83ce,0x1005),(0x83ce,0x0e06)];
    let disk=image(&mode_set(&MODE12),&[(0x83c4,0x0402)],&[(0,0x80),(80,0x01)]);
    let mut p=boot(&disk,0).unwrap();p.select_fpu(false).ok();
    let r=run(p,4000).unwrap();
    let p=&r.loaded;
    assert_eq!(p.vga.display,vga::Display{mode:0x12,columns:80,rows:30});
    let planes=p.ram.planar().unwrap();
    assert_eq!((planes.peek(2,0),planes.peek(0,0),planes.peek(2,80)),(0x80,0,0x01));
    let (w,h,frame)=desktop_vga_frame(p).unwrap();
    assert_eq!((w,h),(640,480));
    let colors=p.vga.planar_rgb().map(|[r,g,b]|u32::from(r)<<16|u32::from(g)<<8|u32::from(b));
    assert_eq!((frame[0],frame[1],frame[640+7]),(colors[4],colors[0],colors[4]));
    // Back to text: the planes are kept aside and B8000h is RAM again.
    let disk=image(&mode_set(&MODE12),&back,&[]);
    let mut q=boot(&disk,0).unwrap();q.select_fpu(false).ok();
    let r=run(q,4000).unwrap();
    assert!(r.loaded.ram.planar().is_none());
    assert_eq!(r.loaded.vga.display.mode,3);
}

/// IBM VGA/EGA graphics colours in BIOS mode 12h; literal oracle rather
/// than asking the renderer to calculate its own expected RGB result.
const VGA12_EGA_RGB:[u32;16]=[
    0x000000,0x0000aa,0x00aa00,0x00aaaa,
    0xaa0000,0xaa00aa,0xaa5500,0xaaaaaa,
    0x555555,0x5555ff,0x55ff55,0x55ffff,
    0xff5555,0xff55ff,0xffff55,0xffffff,
];
/// Exercise the *captured* Win95 Setup VGA12 configuration, not just BIOS
/// defaults: sequencer 03 01 0f 00 06, GC 0f 00 00 00 03 00 05 0f ff.
fn win95_mode12_fixture()->Loaded{
    let mut p=load(&[0xf4],"WIN95-VGA12.COM").unwrap();
    p.booted=true;
    p.cpu.regs[0]=0x12;console::display(&mut p,0).unwrap();
    for (index,value) in [(0,15),(4,3),(5,0),(6,5),(7,15),(8,255)]{
        write_win95_gc(&mut p,index,value);
    }
    assert_eq!(p.vga.idle.seq,[3,1,15,0,6]);
    assert_eq!(p.vga.idle.gc,[15,0,0,0,3,0,5,15,255]);
    assert_eq!(p.vga.display.mode,0x12);
    for (i,&rgb) in VGA12_EGA_RGB.iter().enumerate(){
        assert_eq!(vga12_color(&p,i),rgb,"IBM VGA12 palette entry {i}");
    }
    assert_eq!(p.ram.planar().unwrap().gc,p.vga.idle.gc);
    p
}
fn write_win95_gc(p:&mut Loaded,register:u8,value:u8){
    controller_io(p,0x3ce,false,u16::from(register)|(u16::from(value)<<8),true).unwrap();
}
fn vga12_color(p:&Loaded,index:usize)->u32{
    let [r,g,b]=p.vga.planar_rgb()[index];
    u32::from(r)<<16|u32::from(g)<<8|u32::from(b)
}
/// Pixel-level VGA write-mode-2 operation through the guest A0000h bus.
/// Hardware loads all four latches on read, then applies the selected
/// Boolean operation to each plane with a single-bit GC08 write mask.
fn win95_pixel_rop(p:&mut Loaded,x:usize,y:usize,color:u8,xor:bool){
    write_win95_gc(p,5,2);
    write_win95_gc(p,3,if xor{0x18}else{0});
    write_win95_gc(p,8,1u8<<(7-x%8));
    let address=0xa0000+(y*80+x/8)as u32;
    p.ram.load(address,MemWidth::Byte).unwrap();
    p.ram.store(address,MemWidth::Byte,u32::from(color)).unwrap();
}
fn arrow_kind(dx:usize,dy:usize)->u8{
    if dx==0||dx==dy||dy==0{1}        // outline: black
    else if dx<dy&&dx<9{2}             // fill: white
    else if dx==12&&(4..12).contains(&dy){3} // inverted accent
    else{0}                            // transparent
}
/// Compare a full RGB framebuffer with a separately calculated 16-colour
/// pointer mask; restoring the covered pixels must remove every trace.
#[test]
fn win95_mode12_cursor_bitmask_across_bytes_draw_restore_and_move(){
    const W:usize=640;
    let mut p=win95_mode12_fixture();
    for y in 35..80usize{
        for x in 31..95usize{
            let color=((x*7+y*3)&15)as u8;
            p.ram.planar_mut().unwrap().set_pixel(y*80+x/8,(x%8)as u32,color);
        }
    }
    let raw=desktop_vga_raw(&p).unwrap();
    assert_eq!((raw.0,raw.1,raw.2.len()),(640,480,640*480));
    // Golden 16-colour display conversion independent of CPU latches.
    for y in 35..80usize{for x in 31..95usize{
        let expected=VGA12_EGA_RGB[(x*7+y*3)&15];
        assert_eq!(raw.2[y*W+x],expected,"base pixel ({x},{y})");
    }}
    let baseline=raw.2;
    for (origin_x,origin_y) in [(39usize,47usize),(61,56)]{
        assert_ne!(origin_x%8,0,"the pointer crosses VGA byte boundaries");
        for dy in 0..16usize{for dx in 0..16usize{
            let (x,y)=(origin_x+dx,origin_y+dy);
            match arrow_kind(dx,dy){
                1=>win95_pixel_rop(&mut p,x,y,0,false),
                2=>win95_pixel_rop(&mut p,x,y,15,false),
                3=>win95_pixel_rop(&mut p,x,y,15,true),
                _=>{},
            }
        }}
        let drawn=desktop_vga_raw(&p).unwrap().2;
        let mut changed=0usize;
        for dy in 0..16usize{for dx in 0..16usize{
            let (x,y)=(origin_x+dx,origin_y+dy);
            let base=((x*7+y*3)&15)as usize;
            let expected=match arrow_kind(dx,dy){1=>0,2=>15,3=>base^15,_=>base};
            assert_eq!(drawn[y*W+x],VGA12_EGA_RGB[expected],"cursor pixel ({x},{y})");
            changed+=usize::from(drawn[y*W+x]!=baseline[y*W+x]);
        }}
        assert!(changed>45,"the cursor must visibly change many pixels");
        for dy in 0..16usize{for dx in 0..16usize{
            if arrow_kind(dx,dy)!=0{
                let (x,y)=(origin_x+dx,origin_y+dy);
                let base=((x*7+y*3)&15)as u8;
                win95_pixel_rop(&mut p,x,y,base,false);
            }
        }}
        assert_eq!(desktop_vga_raw(&p).unwrap().2,baseline,
            "restoring the 16-colour pointer must leave zero trails");
    }
}

/// Read map 3 and Set/Reset Fh are recorded in the supplied Win95 snapshot.
/// Verify that write mode 0 modifies all planes, not only the selected read
/// map, and that GC01 gates Set/Reset rather than GC00 alone.
#[test]
fn win95_mode12_captured_write_mode_zero_respects_all_four_planes(){
    let mut p=win95_mode12_fixture();
    let address=0xa0000+51*80+9;
    let offset=51*80+9;
    for (n,value) in [0x55,0xaa,0x33,0xcc].into_iter().enumerate(){
        p.ram.planar_mut().unwrap().poke(n,offset,value);
    }
    write_win95_gc(&mut p,8,0x30);
    p.ram.load(address,MemWidth::Byte).unwrap(); // GC04=3, but all latches load
    p.ram.store(address,MemWidth::Byte,0xf0).unwrap();
    let plane=p.ram.planar().unwrap();
    assert_eq!([0,1,2,3].map(|n|plane.peek(n,offset)),[0x75,0xba,0x33,0xfc]);
    let first=desktop_vga_raw(&p).unwrap().2;
    for bit in 0..8usize{
        let color=p.ram.planar().unwrap().pixel(offset,bit as u32);
        assert_eq!(first[51*640+9*8+bit],vga12_color(&p,usize::from(color)));
    }
    write_win95_gc(&mut p,0,6);
    write_win95_gc(&mut p,1,0x0f);
    write_win95_gc(&mut p,8,0x0c);
    p.ram.load(address,MemWidth::Byte).unwrap();
    p.ram.store(address,MemWidth::Byte,0).unwrap();
    let after=desktop_vga_raw(&p).unwrap().2;
    for bit in 0..8usize{
        let color=if (0x0c>>(7-bit))&1!=0 {6}else{
            p.ram.planar().unwrap().pixel(offset,bit as u32)
        };
        assert_eq!(after[51*640+9*8+bit],vga12_color(&p,usize::from(color)));
    }
    for bit in [4usize,5]{
        assert_eq!(p.ram.planar().unwrap().pixel(offset,bit as u32),6);
    }
}

#[test]
fn register_states_without_a_bios_mode_show_nothing(){
    // A non-BIOS register state retains FFh rather than reporting a stale
    // mode. This fixture still has word-addressed CRTC settings, outside
    // the byte-addressed unchained scanout helper.
    let mut v=vga::Vga::default();
    v.idle.gc=[0,0,0,0,0,0x40,0x05,0x0f,0xff];v.idle.seq=[3,1,0x0f,0,0x06];v.attr[16]=0x41;
    v.free=true;
    for (i,x) in [(0x11u8,0x0e),(6,0x0d),(7,0x3e),(9,0x41),(0x10,0xea),(0x11,0xac),(0x12,0xdf),(0x15,0xe7),(0x16,0x06)]{
        v.io(0x3d4,false,i).unwrap();v.io(0x3d5,false,x).unwrap();
    }
    assert_eq!(classify(&v).mode,0xff);
    assert_eq!(unchained_256_geometry(&v),None);
    assert!(plane_window(&v));
}

#[test]
fn bios_graphics_modes_survive_direct_controller_access(){
    for (mode,w,h) in [(0x0d,320,200),(0x0e,640,200),(0x10,640,350),
                       (0x11,640,480),(0x12,640,480),(0x13,320,200)]{
        let mut disk=image(&[],&[],&[]);
        let code=[
            0xb8,mode,0,0xcd,0x10,           // BIOS mode set
            0xb8,0,0xa0,0x8e,0xc0,           // ES = A000h
            0x26,0xc6,0x06,0,0,0x80,         // first pixel before controller I/O
            0xba,0xce,3,0xb0,6,0xee,0x42,0xec, // read GC memory map
            0x88,0xc3,                         // BL = map
            0xba,0xc4,3,0xb8,2,4,0xef,         // map mask = plane 2
            0x26,0xc6,0x06,1,0,0x40,          // write through the aperture
            0xfa,0xf4,
        ];
        disk[..code.len()].copy_from_slice(&code);
        let r=run(boot(&disk,0).unwrap(),1000).unwrap();
        let p=&r.loaded;
        assert_eq!(p.cpu.regs[3]&255,5,"mode {mode:02x}, {:?}",r.stop);
        assert_eq!(p.vga.display.mode,mode);
        assert_eq!(classify(&p.vga),p.vga.display);
        let planes=p.ram.planar().unwrap();
        assert_eq!(planes.peek(0,0),0x80);
        if mode!=0x13{
            assert_eq!(planes.peek(2,1),0x40);
            assert_eq!(planes.peek(0,1),0);
        }
        let (width,height,_)=desktop_vga_frame(p).unwrap();
        assert_eq!((width,height),(w,h));
        if mode==0x12{assert_eq!(p.vga.crtc(),&MODE12.0);}
        if mode==0x13{assert_eq!(p.vga.crtc(),&MODE13.0);}
    }
}

#[test]
fn byte_addressed_unchained_vga_scanout_uses_live_geometry_stride_and_start(){
    for (max_scan,expected_height,double_x) in [(0x41,200,false),(0x40,400,true)]{
        let mut mode=MODE13;
        mode.3[4]=6; // no chain-4, no odd/even addressing
        mode.0[9]=max_scan;
        mode.0[0x14]=0;
        mode.0[0x17]=0xe3; // byte address mode
        mode.0[0x13]=0x29; // 82 bytes/plane, not the visible 80
        mode.0[0x0c]=0xff;mode.0[0x0d]=0xfe;
        let disk=image(&mode_set(&mode),&[],&[]);
        let r=run(boot(&disk,0).unwrap(),4000).unwrap();
        assert!(!matches!(r.stop,Stop::Fault(_)|Stop::Service(_)|Stop::MissingEncoding{..}),"{:?}",r.stop);
        let mut p=r.loaded;
        assert_eq!(p.vga.display.mode,0xff); // not a BIOS mode number
        assert_eq!(unchained_256_geometry(&p.vga),Some((320,expected_height,82)));
        assert_eq!(unchained_256_double_x(&p.vga),double_x);
        assert_eq!(p.vga.start(),0xfffe);
        p.vga.set_dac(0,[0,0,0]);p.vga.set_dac(1,[63,0,0]);
        p.vga.set_dac(2,[0,63,0]);p.vga.set_dac(3,[0,0,63]);
        p.vga.set_dac(4,[63,63,63]);
        let planes=p.ram.planar_mut().unwrap();
        for (n,index) in [1,2,3,4].into_iter().enumerate(){planes.poke(n,0xfffe,index);}
        planes.poke(0,0,2); // x=8 wraps the CRTC address
        planes.poke(0,0x50,3); // second row, 0xfffe + 82
        let latches=planes.latch_bytes();
        let (w,h,frame)=desktop_vga_raw(&p).unwrap();
        let expected_w=if double_x{640}else{320};
        assert_eq!((w,h),(expected_w,expected_height));
        if double_x{
            assert_eq!(&frame[..10],&[0xff0000,0xff0000,0x00ff00,0x00ff00,0x0000ff,0x0000ff,0xffffff,0xffffff,0,0]);
            assert_eq!(&frame[16..18],&[0x00ff00,0x00ff00]);
            assert_eq!(&frame[640..642],&[0x0000ff,0x0000ff]);
        }else{
            assert_eq!(&frame[..5],&[0xff0000,0x00ff00,0x0000ff,0xffffff,0]);
            assert_eq!(frame[8],0x00ff00);
            assert_eq!(frame[320],0x0000ff);
        }
        let snapshot=super::live_diagnostics::capture(&p,0,0,"running",&[]);
        assert!(snapshot.contains(&format!(r#""unchained_256_memory":{{"width":320,"height":{expected_height},"stride":82,"visible_start":65534,"band_rows":16,"nonzero_indices_by_band":[6, 0"#)),"{snapshot}");
        let expected_rgb_band=if double_x{12}else{6};
        assert!(snapshot.contains(&format!(r#""non_black_by_band":[{expected_rgb_band}, 0"#)),"{snapshot}");
        assert!(snapshot.contains(r#""index_hashes_by_band":["#),"{snapshot}");
        assert_eq!(p.ram.planar().unwrap().latch_bytes(),latches);
    }
}

#[test]
fn unchained_256_scanout_survives_host_aperture_remap_to_b8000(){
    let mut p=load(&[0xf4],"UNCHAINED-SPLIT.COM").unwrap();
    p.booted=true;
    p.vga.free=true;
    let out=|p:&mut Loaded,port:u16,val:u8|{
        p.cpu.regs[0]=u32::from(val);
        crate::pc::ports::transfer(p,0xee,port,1).unwrap();
    };
    // Enter mode 13h via BIOS, then unchain for 320x400 at CRTC start 8000h.
    p.cpu.regs[0]=0x13;
    console::display(&mut p,0).unwrap();
    out(&mut p,0x3c4,4);out(&mut p,0x3c5,6); // unchained, odd/even off
    out(&mut p,0x3d4,0x09);out(&mut p,0x3d5,0x40); // max scan line = 0 (400 lines)
    out(&mut p,0x3d4,0x14);out(&mut p,0x3d5,0x00); // byte mode
    out(&mut p,0x3d4,0x17);out(&mut p,0x3d5,0xe3); // byte addressing
    out(&mut p,0x3d4,0x0c);out(&mut p,0x3d5,0x80); // start = 8000h
    out(&mut p,0x3d4,0x0d);out(&mut p,0x3d5,0x00);
    // Write four pixels at (0,0) across planes 0..3 at offset 8000h.
    for (plane,color) in [(0,1u8),(1,2),(2,3),(3,4)]{
        out(&mut p,0x3c4,2);out(&mut p,0x3c5,1u8<<plane);
        p.ram.store(0xa8000,MemWidth::Byte,u32::from(color)).unwrap();
    }
    p.vga.set_dac(1,[63,0,0]);
    p.vga.set_dac(2,[0,63,0]);
    p.vga.set_dac(3,[0,0,63]);
    p.vga.set_dac(4,[63,63,63]);
    // Remap the CPU host aperture back to B8000h odd/even for background
    // text writes while keeping CRTC/Attribute scanout in 256-colour graphics.
    out(&mut p,0x3c4,2);out(&mut p,0x3c5,0x03);
    out(&mut p,0x3c4,4);out(&mut p,0x3c5,0x02);
    out(&mut p,0x3ce,4);out(&mut p,0x3cf,0x00);
    out(&mut p,0x3ce,5);out(&mut p,0x3cf,0x50); // shift256=1, host odd/even=1
    out(&mut p,0x3ce,6);out(&mut p,0x3cf,0x0f); // graphics=1, map=B8000h

    assert!(p.ram.planar().is_none(),"host aperture must be unmapped for B8000h text");
    assert_eq!(unchained_256_geometry(&p.vga),Some((320,400,80)));
    assert!(unchained_256_double_x(&p.vga));

    // Background writes to B8000h text RAM must not corrupt the parked planes.
    p.ram.store(0xb8000,MemWidth::Word,0x0741).unwrap();
    let (w,h,frame)=desktop_vga_raw(&p).unwrap();
    assert_eq!((w,h),(640,400));
    assert_eq!(&frame[..8],&[0xff0000,0xff0000,0x00ff00,0x00ff00,0x0000ff,0x0000ff,0xffffff,0xffffff]);

    // Live DAC updates (palette cycling) must reflect immediately in scanout.
    out(&mut p,0x3c8,1);out(&mut p,0x3c9,0);out(&mut p,0x3c9,63);out(&mut p,0x3c9,63);
    let (_,_,cycled)=desktop_vga_raw(&p).unwrap();
    assert_eq!(&cycled[..2],&[0x00ffff,0x00ffff]);

    let snap=super::live_diagnostics::capture(&p,0,0,"running",&[]);
    assert!(snap.contains(r#""unchained_256_memory":{"width":320,"height":400"#),"{snap}");
    assert!(snap.contains(r#""non_black_by_band":[8, 0"#),"{snap}");
}

#[test]
fn bios_cursor_and_teletype_preserve_crtc_start_address(){
    let mut p=load(&[0xf4],"BIOS-START.COM").unwrap();
    p.booted=true;
    p.vga.free=true;
    p.cpu.regs[0]=0x03;
    console::display(&mut p,0).unwrap();
    p.vga.io(0x3d4,false,0x0c).unwrap();p.vga.io(0x3d5,false,0x80).unwrap();
    p.vga.io(0x3d4,false,0x0d).unwrap();p.vga.io(0x3d5,false,0x00).unwrap();
    assert_eq!(p.vga.start(),0x8000);

    // INT 10h AH=02h (set cursor position) and AH=0Eh (teletype) keep CRTC start.
    p.cpu.regs[0]=0x0200;p.cpu.regs[2]=0x0105;p.cpu.regs[3]=0x0000;
    crate::bios::services::dispatch(&mut p,0x10).unwrap();
    assert_eq!(p.vga.start(),0x8000);
    p.cpu.regs[0]=0x0e41;p.cpu.regs[3]=0x0007;
    crate::bios::services::dispatch(&mut p,0x10).unwrap();
    assert_eq!(p.vga.start(),0x8000);

    // INT 10h AH=05h (select page) explicitly updates 0040:004Eh and CRTC start.
    p.cpu.regs[0]=0x0501;
    crate::bios::services::dispatch(&mut p,0x10).unwrap();
    assert_eq!(p.vga.start(),0x0800);
}

#[test]
fn keep_memory_text_roundtrip_preserves_upper_unchained_planes(){
    let mut p=load(&[0xf4],"KEEP-TEXT.COM").unwrap();
    p.booted=true;
    p.vga.free=true;
    p.cpu.regs[0]=0x13;
    console::display(&mut p,0).unwrap();
    controller_io(&mut p,0x3c4,false,0x0604,true).unwrap();
    p.ram.planar_mut().unwrap().poke(2,0x9000,0x5a);

    // Switch to text with bit 7 set (keep memory), then back to mode 93h.
    p.cpu.regs[0]=0x83;
    console::display(&mut p,0).unwrap();
    assert!(p.ram.planar().is_none());
    p.cpu.regs[0]=0x93;
    console::display(&mut p,0).unwrap();
    // Re-enable unchained planar window via VGA registers (mode 13h sets chain-4).
    controller_io(&mut p,0x3c4,false,0x0604,true).unwrap();
    assert_eq!(p.ram.planar().unwrap().peek(2,0x9000),0x5a);
}
