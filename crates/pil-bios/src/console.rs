//! Bounded BIOS text console, keyboard ring and graphics pixels.
//! Video RAM and the keyboard ring at 0040:001E are authoritative; VGA port
//! state lives in `pil_pc::vga`. DOS CON character editing and ANSI.SYS live
//! above this module in `crate::dos`.
use super::*;
use super::color_text::{VIDEO,PAGE,CELLS,COLS,ROWS};

pub type Writes=Vec<(u32,MemWidth,u32)>;

pub fn read<F>(p:&Machine<F>,at:u32)->Result<u32,String>{
    p.ram.load(at,MemWidth::Word).map_err(|e|format!("BIOS console read: {e:?}"))
}

fn text_base<F>(p:&Machine<F>)->u32{if read(p,0x463).ok()==Some(0x3b4){0xb0000}else{VIDEO}}

fn check_console_write<F>(p:&Machine<F>,at:u32,width:MemWidth)->Result<(),String>{
    let res=if at>=pil_cpu::memory::PLANE_ALIAS{p.ram.check_plane_alias(at,width)}else{p.ram.check_write(at,width)};
    res.map_err(|e|format!("BIOS console write: {e:?}"))
}

fn commit<F>(p:&mut Machine<F>,writes:&[(u32,MemWidth,u32)])->Result<(),String>{
    for &(at,width,_) in writes{check_console_write(p,at,width)?;}
    for &(at,width,value) in writes{
        let res=if at>=pil_cpu::memory::PLANE_ALIAS{p.ram.store_plane_alias(at,width,value)}else{p.ram.store(at,width,value)};
        res.map_err(|e|format!("BIOS console write: {e:?}"))?;
    }
    if writes.iter().any(|(at,_,_)|*at==0x449){
        if read(p,0x463).ok()==Some(0x3b4){p.vga.select_mono();}else{p.vga.select_color();}
    }
    if writes.iter().any(|(at,_,_)|matches!(*at,0x44e|0x450..=0x45f|0x460|0x462)){
        let start=read(p,0x44e)?/2;let page=byte(p,0x462)?&7;let cursor=read(p,0x450+page*2)?;
        let cols=read(p,0x44a)?.clamp(1,80);
        let planar=super::planar::geometry(byte(p,0x449)?).is_some();
        let video_start=if writes.iter().any(|(at,_,_)|*at==0x44e){
            Some(if planar{read(p,0x44e)? as u16}else{start as u16})
        }else{None};
        let video_cursor=if writes.iter().any(|(at,_,_)|matches!(*at,0x44e|0x450..=0x45f|0x462)){
            Some((start+(cursor>>8)*cols+(cursor&255))as u16)
        }else{None};
        let video_shape=if writes.iter().any(|(at,_,_)|*at==0x460){
            Some(read(p,0x460)? as u16)
        }else{None};
        p.vga.bios_sync(video_start,video_cursor,video_shape);
    }
    Ok(())
}

pub fn initialize(ram:&mut Ram)->Result<(),String>{
    let mut bytes=vec![0;8*PAGE as usize];
    for page in 0..8{for cell in 0..CELLS as usize{
        bytes[page*PAGE as usize+cell*2]=32;bytes[page*PAGE as usize+cell*2+1]=7;
    }}
    ram.write_bytes(VIDEO,&bytes).map_err(|e|format!("video initialization: {e:?}"))?;
    for (at,width,value) in [(0x449,MemWidth::Byte,3),(0x44a,MemWidth::Word,80),
        (0x463,MemWidth::Word,0x3d4),(0x44c,MemWidth::Word,PAGE),(0x484,MemWidth::Byte,24),(0x465,MemWidth::Byte,0x29),
        // VGA BIOS: 9x16 text cells, EGA feature/switch bytes, VGA flags.
        (0x485,MemWidth::Word,16),(0x487,MemWidth::Byte,0x60),(0x488,MemWidth::Byte,0x09),(0x489,MemWidth::Byte,0x11),
        (0x41a,MemWidth::Word,0x1e),(0x41c,MemWidth::Word,0x1e),
        (0x480,MemWidth::Word,0x1e),(0x482,MemWidth::Word,0x3e),
        // 101/102-key enhanced keyboard present (bit 4).
        (0x496,MemWidth::Byte,0x10)]{
        ram.store(at,width,value).map_err(|e|format!("console initialization: {e:?}"))?;
    }
    super::video_parameters::initialize_bda(ram)
}

/// Records the mode a BIOS mode set has just programmed into the display
/// hardware (see vga::Display), from the BIOS data it wrote with it.
fn program_display<F>(p:&mut Machine<F>){
    if let (Ok(mode),Ok(columns),Ok(rows))=(byte(p,0x449),read(p,0x44a),byte(p,0x484)){
        p.vga.display=pil_pc::vga::Display{mode:mode as u8,columns:columns.clamp(1,80),rows:rows+1};
    }
}

/// The display mode the front ends lay the screen out by. In a booted
/// machine it is the one the hardware was programmed for; Dine's DOS reads
/// the BIOS data area, as before.
pub fn shown_mode<F>(p:&Machine<F>)->Result<pil_pc::vga::Display,pil_cpu::memory::AccessFault>{
    if p.booted{return Ok(p.vga.display);}
    Ok(pil_pc::vga::Display{mode:p.ram.load(0x449,MemWidth::Byte)? as u8,columns:p.ram.load(0x44a,MemWidth::Word)?.clamp(1,80),rows:p.ram.load(0x484,MemWidth::Byte)?+1})
}

pub fn ring<F>(p:&Machine<F>)->Result<(u32,u32),String>{
    let head=read(p,0x41a)?;let tail=read(p,0x41c)?;
    if [head,tail].iter().any(|n|!(0x1e..0x3e).contains(n)||n&1!=0){
        return Err("invalid BIOS keyboard ring pointers".into());
    }Ok((head,tail))
}

pub fn next(n:u32)->u32{if n==0x3c{0x1e}else{n+2}}

/// Whether a blocking BIOS INT 16h read must wait for a key.
pub fn waiting<F>(p:&Machine<F>,vector:u8)->Result<bool,String>{
    let ah=(p.cpu.regs[0]>>8)as u8;
    match(vector,ah){
        (0x16,0|0x10)=>{let(head,tail)=ring(p)?;Ok(head==tail)},
        _=>Ok(false),
    }
}

/// Host adapter input: legacy BIOS scan code in AH, character in AL; full is not EOF.
pub fn enqueue<F>(p:&mut Machine<F>,key:u16)->Result<bool,String>{
    let(head,tail)=ring(p)?;let after=next(tail);
    if after==head{return Ok(false);}
    commit(p,&[(0x400+tail,MemWidth::Word,u32::from(key)),(0x41c,MemWidth::Word,after)])?;
    Ok(true)
}

pub fn keyboard<F>(p:&mut Machine<F>,ah:u8)->Result<(),String>{
    match ah{
        0|1|0x10|0x11=>{
            let(head,tail)=ring(p)?;
            if head==tail{
                if ah==0||ah==0x10{return Err("BIOS keyboard requires input".into());}
                p.cpu.eflags|=0x40;p.cpu.undefined_flags&=!0x40;return Ok(());
            }
            let mut key=read(p,0x400+head)?;
            if ah==0||ah==0x10{commit(p,&[(0x41a,MemWidth::Word,next(head))])?;}
            else{p.cpu.eflags&=!0x40;p.cpu.undefined_flags&=!0x40;}
            let (scan,ascii)=((key>>8)as u8,(key&0xff)as u8);
            if matches!(ah,0|1){
                if matches!(ascii,0xe0|0xf0)&&scan!=0{key&=0xff00;}
                else if scan==0xe0&&matches!(ascii,0x0a|0x0d){key=(0x1c<<8)|u32::from(ascii);}
                else if scan==0xe0&&ascii==0x2f{key=0x352f;}
            }else if ascii==0xf0&&scan!=0{
                key&=0xff00;
            }
            p.cpu.regs[0]=(p.cpu.regs[0]&0xffff0000)|key;Ok(())
        },
        2|0x12=>{
            let byte=|at|p.ram.load(at,MemWidth::Byte).map_err(|e|format!("keyboard flags: {e:?}"));
            let flags=byte(0x417)?;
            if ah==2{
                p.cpu.regs[0]=(p.cpu.regs[0]&!255)|flags;
            }else{
                // Enhanced shift status. AH holds SysRq, pressed lock keys,
                // right Alt/Ctrl and left Alt/Ctrl. Host input with no side
                // information sets only the aggregate bits, treated as left.
                let extra=byte(0x418)?;
                let right=byte(0x496)?&0x0c;
                let left=(extra&3)|((flags&!right&0x0c)>>2);
                let high=((extra&4)<<5)|(extra&0x70)|right|left;
                p.cpu.regs[0]=(p.cpu.regs[0]&0xffff0000)|(high<<8)|flags;
            }
            Ok(())
        },
        5=>{
            let inserted=enqueue(p,p.cpu.regs[1]as u16)?;
            p.cpu.regs[0]=(p.cpu.regs[0]&!255)|u32::from(!inserted);Ok(())
        },
        // Set typematic rate and delay (AL=05h, BH delay, BL rate; AL=00h-04h
        // on PC/AT BIOSes of 1986 and later): returns nothing. Key repeat is
        // the host's, so the setting is accepted and has no effect.
        3=>Ok(()),
        // Vectra EX-BIOS keyboard installation check. This AT has no
        // extended driver to return a signature or consume a key.
        0x6f if p.cpu.regs[0]as u8==0=>Ok(()),
        // A Compaq speed probe starts with AL=FFh. No Compaq extension is
        // installed, so preserve its sentinel rather than inventing a speed.
        0xf1 if p.cpu.regs[0]as u8==0xff=>Ok(()),
        // Enhanced keyboard capability check: AH=10h-12h are supported (AH=80h).
        0x92=>{p.cpu.regs[0]=(p.cpu.regs[0]&0xffff_00ff)|0x8000;Ok(())},
        // 122-key keyboard capability check: AH=20h-22h are not supported (AH unchanged).
        0xa2=>Ok(()),
        _=>Err(format!("unimplemented BIOS keyboard AH={ah:02x}")),
    }
}

pub fn video<F>(p:&mut Machine<F>,ah:u8)->Result<(),String>{
    if graphics_text::is_graphics(byte(p,0x449)?){
        if ah==8{let ch=graphics_text::read_char(p)?;p.cpu.regs[0]=(p.cpu.regs[0]&0xffff0000)|ch;return Ok(());}
        let writes=graphics_text::write_chars(p)?;return commit(p,&writes);
    }
    let page=(p.cpu.regs[3]>>8)&255;
    if page>=8{return Err("BIOS video page must be 0..7".into());}
    let grid=text_page(p,page)?;
    let(row,col)=grid.cursor(p)?;
    let first=row*grid.cols+col;let base=grid.base;
    if ah==8{
        let value=read(p,base+first*2)?;
        p.cpu.regs[0]=(p.cpu.regs[0]&0xffff0000)|value;return Ok(());
    }
    let count=p.cpu.regs[1]&0xffff;
    if count>grid.rows*grid.cols-first{return Err("BIOS repeated write exceeds text page".into());}
    let ch=p.cpu.regs[0]&255;let attr=p.cpu.regs[3]&255;
    let writes:Vec<_>=(first..first+count).map(|cell|if ah==9{
        (base+cell*2,MemWidth::Word,ch|(attr<<8))
    }else{(base+cell*2,MemWidth::Byte,ch)}).collect();
    commit(p,&writes)
}

pub fn byte<F>(p:&Machine<F>,at:u32)->Result<u32,String>{
    p.ram.load(at,MemWidth::Byte).map_err(|e|format!("BIOS console read: {e:?}"))
}

pub fn active_page<F>(p:&Machine<F>)->Result<u32,String>{
    let page=byte(p,0x462)?;
    if page>=8{return Err("BIOS active page outside 0..7".into());}Ok(page)
}

/// Font reloads change both the visible grid and the distance between
/// pages. Validate the guest-writable BDA before indexing text RAM.
#[derive(Clone,Copy)]
pub struct TextPage{pub base:u32,pub rows:u32,pub cols:u32,page:u32}

pub fn text_page<F>(p:&Machine<F>,page:u32)->Result<TextPage,String>{
    let cols=read(p,0x44a)?;
    let rows=byte(p,0x484)?+1;
    let stride=read(p,0x44c)?;
    if page>=8 || !(1..=80).contains(&cols) || rows>60 || stride<rows*cols*2
        || stride%2!=0 || page*stride+rows*cols*2>0x8000{
        return Err("invalid BIOS text page geometry".into());
    }
    Ok(TextPage{base:text_base(p)+page*stride,rows,cols,page})
}

impl TextPage{
    pub fn cursor<F>(self,p:&Machine<F>)->Result<(u32,u32),String>{
        let position=read(p,0x450+self.page*2)?;
        let(row,col)=(position>>8,position&255);
        if row>=self.rows||col>=self.cols{return Err(format!("BIOS video cursor outside {}x{} page",self.cols,self.rows));}
        Ok((row,col))
    }

    pub fn cells<F>(self,p:&Machine<F>)->Result<Vec<u32>,String>{
        (0..self.rows*self.cols).map(|cell|read(p,self.base+cell*2)).collect()
    }

    /// Move rows inside an inclusive window; vacated rows become blanks in `attr`.
    /// Zero or more lines than the window height clears the whole window.
    pub fn scroll(self,cells:&mut [u32],window:(u32,u32,u32,u32),lines:u32,attr:u32,up:bool){
        let(top,left,bottom,right)=window;let height=bottom-top+1;
        let lines=if lines==0||lines>height{height}else{lines};
        let rows:Vec<u32>=if up{(top..=bottom).collect()}else{(top..=bottom).rev().collect()};
        for row in rows{
            let source=if up{row+lines}else{row.wrapping_sub(lines)};
            let keep=if up{source<=bottom}else{row>=top+lines};
            for col in left..=right{
                cells[(row*self.cols+col)as usize]=if keep{cells[(source*self.cols+col)as usize]}else{0x20|(attr<<8)};
            }
        }
    }

    pub fn window_writes(self,cells:&[u32],window:(u32,u32,u32,u32))->Writes{
        let(top,left,bottom,right)=window;
        (top..=bottom).flat_map(|row|(left..=right).map(move|col|row*self.cols+col))
            .map(|cell|(self.base+cell*2,MemWidth::Word,cells[cell as usize])).collect()
    }
}

/// Teletype bytes onto a copy of `page`. Text mode keeps cell attributes; a
/// bottom-row scroll fills with the attribute under the cursor before that byte.
pub fn teletype_plan<F>(p:&Machine<F>,page:u32,bytes:&[u8],dos_tabs:bool)->Result<Writes,String>{
    let grid=text_page(p,page)?;
    if !dos_tabs&&bytes.contains(&9){return Err("BIOS teletype TAB policy is not part of this profile".into());}
    let(mut row,mut col)=grid.cursor(p)?;let mut cells=grid.cells(p)?;
    let(mut dirty,mut scrolled)=(Vec::new(),false);
    for &b in bytes{
        let n=if b==9{8-col%8}else{1};
        for _ in 0..n{
            let ch=if b==9{32}else{u32::from(b)};let incoming=(row*grid.cols+col)as usize;
            match ch{
                7=>{},
                8=>col=col.saturating_sub(1),
                10=>row+=1,
                13=>col=0,
                _=>{cells[incoming]=(cells[incoming]&0xff00)|ch;dirty.push(incoming);col+=1;if col==grid.cols{col=0;row+=1;}},
            }
            if row==grid.rows{
                let attr=cells[incoming]>>8;
                grid.scroll(&mut cells,(0,0,grid.rows-1,grid.cols-1),1,attr,true);row=grid.rows-1;scrolled=true;
            }
        }
    }
    let base=grid.base;
    let mut writes=if scrolled{grid.window_writes(&cells,(0,0,grid.rows-1,grid.cols-1))}
        else{dirty.into_iter().map(|cell|(base+cell as u32*2,MemWidth::Byte,cells[cell]&255)).collect()};
    writes.push((0x450+page*2,MemWidth::Word,(row<<8)|col));
    Ok(writes)
}

fn teletype<F>(p:&mut Machine<F>)->Result<(),String>{
    if graphics_text::is_graphics(byte(p,0x449)?){
        let writes=graphics_text::teletype(p,&[p.cpu.regs[0]as u8],p.cpu.regs[3]&255,false)?;commit(p,&writes)?;bells(p,&[p.cpu.regs[0]as u8]);return Ok(());
    }
    let writes=teletype_plan(p,active_page(p)?,&[p.cpu.regs[0]as u8],false)?;
    commit(p,&writes)?;bells(p,&[p.cpu.regs[0]as u8]);Ok(())
}

/// BEL among bytes shown on the screen beeps the speaker, as the BIOS teletype does.
pub fn bells<F>(p:&mut Machine<F>,bytes:&[u8]){
    for _ in bytes.iter().filter(|&&b|b==7){p.speaker.bell(p.clock_offset);}
}

/// INT 10h AH=0Eh for several bytes on the active page, as a DOS kernel prints with it.
pub fn bios_teletype<F>(p:&Machine<F>,bytes:&[u8],color:u32)->Result<Writes,String>{
    if graphics_text::is_graphics(byte(p,0x449)?){return graphics_text::teletype(p,bytes,color,false);}
    teletype_plan(p,active_page(p)?,bytes,false)
}

#[path="graphics_text.rs"]
pub mod graphics_text;

pub fn check<F>(p:&Machine<F>,writes:&[(u32,MemWidth,u32)])->Result<(),String>{
    for &(at,width,_) in writes{check_console_write(p,at,width)?;}
    Ok(())
}

/// Store a write set that `check` already accepted.
pub fn store<F>(p:&mut Machine<F>,writes:&[(u32,MemWidth,u32)])->Result<(),String>{commit(p,writes)}

/// Plan writes that empty the BIOS keyboard ring (`head = tail`).
pub fn flush_writes<F>(p:&Machine<F>)->Result<Writes,String>{
    let(_,tail)=ring(p)?;let writes=vec![(0x41a,MemWidth::Word,tail)];check(p,&writes)?;Ok(writes)
}

fn scroll_service<F>(p:&mut Machine<F>,up:bool)->Result<(),String>{
    if graphics_text::is_graphics(byte(p,0x449)?){let writes=graphics_text::scroll(p,up)?;return commit(p,&writes);}
    let grid=text_page(p,active_page(p)?)?;
    let(cx,dx)=(p.cpu.regs[1]&0xffff,p.cpu.regs[2]&0xffff);
    let(top,left)=(cx>>8,cx&255);let(bottom,right)=((dx>>8).min(grid.rows-1),(dx&255).min(grid.cols-1));
    if top>bottom||left>right{return Ok(());}
    let mut cells=grid.cells(p)?;
    grid.scroll(&mut cells,(top,left,bottom,right),p.cpu.regs[0]&255,(p.cpu.regs[3]>>8)&255,up);
    commit(p,&grid.window_writes(&cells,(top,left,bottom,right)))
}

fn set_mode<F>(p:&mut Machine<F>)->Result<(),String>{
    let al=p.cpu.regs[0]&255;
    if al&0x7f==0x6a{return super::vbe::set_mode_legacy_6a(p,al&0x80!=0);}
    set_mode_num(p,al&0x7f,al&0x80!=0)
}

pub(crate) fn set_mode_num<F>(p:&mut Machine<F>,mode:u32,keep:bool)->Result<(),String>{
    // Unknown vendor mode probes are ignored by this BIOS. Do so before
    // touching VBE, VRAM or the device display state, not just the BDA.
    if !matches!(mode,0..=7|0x0d..=0x13){return Ok(());}
    let al=mode|(if keep{0x80}else{0});
    if super::planar::geometry(mode).is_some(){
        let result=super::planar::set_mode(p,mode,keep);
        if result.is_ok(){pil_pc::vga_regs::leave_packed_mode(p);p.vga.vbe.clear_active(mode as u16);p.vga.mode_sets=p.vga.mode_sets.wrapping_add(1);program_display(p);}
        return result;
    }
    let result=set_other_mode(p,al);
    if result.is_ok(){
        pil_pc::vga_regs::leave_packed_mode(p);
        p.vga.vbe.clear_active(mode as u16);
        p.vga.mode_sets=p.vga.mode_sets.wrapping_add(1);program_display(p);
        p.vga.bios_cga_mode(mode);
        if matches!(mode,0..=3|7){
            if let Some(planes)=p.ram.planar().cloned().or_else(||keep.then(||p.vga.font.clone()).flatten()){p.vga.graphics_vram=Some(planes);}
            p.ram.set_planar(None);
            p.vga.font=None;
        }else if mode==0x13&&keep{
            // Standard mode 13h is chain-4 linear memory. Keep any saved
            // planar framebuffer parked separately; mapping it back here
            // makes scanout prefer stale planes over the preserved A0000h
            // linear pixels.
        }else if mode!=0x13||!keep{
            p.ram.set_planar(None);p.vga.font=None;p.vga.graphics_vram=None;
        }
        if mode==0x13{p.vga.graphics_registers(mode);}
        else{p.vga.idle=pil_pc::vga::Controllers::standard(mode);}
        if let Some(planes)=p.ram.planar_mut(){planes.seq=p.vga.idle.seq;planes.gc=p.vga.idle.gc;}
    }
    result
}

fn set_other_mode<F>(p:&mut Machine<F>,al:u32)->Result<(),String>{
    if matches!(al&0x7f,4|5|6){
        let mode=al&0x7f;let cols=if mode==6{80}else{40};
        let mut writes=vec![(0x449,MemWidth::Byte,mode),(0x44a,MemWidth::Word,cols),
            (0x44c,MemWidth::Word,0x4000),(0x44e,MemWidth::Word,0),(0x462,MemWidth::Byte,0),
            (0x463,MemWidth::Word,0x3d4),(0x466,MemWidth::Byte,if mode==6{0x3f}else{0x30}),
            (0x465,MemWidth::Byte,match mode{4=>0x2a,5=>0x2e,_=>0x1e}),(0x43*4,MemWidth::Dword,super::planar::graphics_font(8))];
        writes.extend((0..8).map(|page|(0x450+page*2,MemWidth::Word,0)));
        if al&0x80==0{writes.extend((0..0x4000).map(|n|(VIDEO+n,MemWidth::Byte,0)));}
        commit(p,&writes)?;p.vga.set_cga_color(if mode==6{0x3f}else{0x30});return Ok(());
    }
    if al&0x7f==0x13{
        let mut writes=vec![(0x449,MemWidth::Byte,0x13),(0x44a,MemWidth::Word,40),(0x44c,MemWidth::Word,0xfa00),(0x44e,MemWidth::Word,0),(0x462,MemWidth::Byte,0),(0x484,MemWidth::Byte,24),(0x485,MemWidth::Word,8),(0x43*4,MemWidth::Dword,super::planar::graphics_font(8))];
        writes.extend((0..8).map(|page|(0x450+page*2,MemWidth::Word,0)));
        if al&0x80==0{writes.extend((0..64000).map(|n|(0xa0000+n,MemWidth::Byte,0)));}
        for &(at,w,_) in &writes{p.ram.check_write(at,w).map_err(|e|format!("BIOS console write: {e:?}"))?;}
        if al&0x80==0{p.ram.set_planar(None);}
        commit(p,&writes)?;p.vga.reset_palette();p.vga.bios_sync(Some(0),None,None);return Ok(());
    }
    let mode=al&0x7f;
    // A VGA BIOS ignores a mode number it does not have (programs probe for
    // vendor modes): the current mode and screen stay as they are. Mode 0Fh
    // (EGA mono graphics) still stops the run.
    if !matches!(mode,0..=7|0x0d..=0x13){return Ok(());}
    if !matches!(mode,0..=3|7){return Err(format!("BIOS video mode {mode:02x} is outside the VGA BIOS profile (00h-07h, 0Dh, 0Eh, 10h-13h)"));}
    let writes=text_mode_writes(mode,al&0x80!=0);
    commit(p,&writes)?;
    p.vga.reset_text_mode(mode<2);
    if mode==7{p.vga.select_mono();}
    Ok(())
}

/// The complete write set of a standard text mode change. Keep preflight
/// and commit on the same address plan, including all eight text pages.
fn text_mode_writes(mode:u32,keep:bool)->Writes{
    let mono=mode==7;
    let cols=if mode<2{40}else{COLS};
    let page_size=if mode<2{0x800}else{PAGE};
    let cells=cols*ROWS;
    let cga_mode=if mode<2{0x28}else{0x29};
    let video_base=if mono{0xb0000}else{VIDEO};
    let crtc=if mono{0x3b4}else{0x3d4};
    let cursor_shape=if mono{0x0b0c}else{0x0607};
    let mut writes=vec![(0x449,MemWidth::Byte,mode),(0x44a,MemWidth::Word,cols),(0x44c,MemWidth::Word,page_size),
        (0x463,MemWidth::Word,crtc),(0x44e,MemWidth::Word,0),(0x460,MemWidth::Word,cursor_shape),(0x462,MemWidth::Byte,0),(0x484,MemWidth::Byte,ROWS-1),(0x465,MemWidth::Byte,cga_mode),(0x485,MemWidth::Word,16)];
    writes.extend((0..8).map(|page|(0x450+page*2,MemWidth::Word,0)));
    if !keep{
        writes.extend((0..8).flat_map(|page|(0..cells).map(move|cell|(video_base+page*page_size+cell*2,MemWidth::Word,0x0720))));
    }
    writes
}

/// A VM86 monitor may have paged out the text aperture while graphics is
/// active. Preserve the actual access fault before changing any mode state.
/// This preflight is limited to standard text mode sets, whose complete
/// memory write set is known and can be retried atomically.
pub(crate) fn preflight_text_mode<F>(p:&Machine<F>)->Result<(),pil_cpu::memory::AccessFault>{
    let ax=p.cpu.regs[0]&0xffff;
    let (mode,keep)=match ax{
        0x0000..=0x00ff=>(ax&0x7f,ax&0x80!=0),
        0x4f02=>{
            let bx=p.cpu.regs[3]&0xffff;
            // Match VBE's reserved-bit and linear-framebuffer checks.
            if bx&0x7e00!=0{return Ok(());}
            (bx&0x01ff,bx&0x8000!=0)
        },
        _=>return Ok(()),
    };
    if matches!(mode,0..=3|7){
        for (at,width,_) in text_mode_writes(mode,keep){
            p.ram.check_write(at,width)?;
        }
    }
    Ok(())
}

/// Reflect an architectural page fault if a VM86 `INT 10h` text-mode service
/// touches unmapped BDA or text-page memory, before any partial state changes.
pub(crate) fn preflight_vm86_video<F>(p:&Machine<F>)->Result<(),pil_cpu::memory::AccessFault>{
    preflight_text_mode(p)?;
    let ah=(p.cpu.regs[0]>>8)&255;
    if ah==0x4f{return super::vbe::preflight_vm86(p);}
    if ah==0x1b{return super::planar::preflight_functionality_state(p);}
    if ah==0x0f{
        // The VM monitor may temporarily unmap the BIOS data area. Reflect
        // the first mode query read as a guest fault before updating AX/BH.
        for at in [0x449,0x44a,0x462]{p.ram.load(at,MemWidth::Byte)?;}
        return Ok(());
    }
    if !matches!(ah,0x06|0x07|0x08|0x09|0x0a|0x0e|0x13){return Ok(());}
    let mode=p.ram.load(0x449,MemWidth::Byte)?;
    if graphics_text::is_graphics(mode){return Ok(());}
    let page=if matches!(ah,0x08..=0x0a){(p.cpu.regs[3]>>8)&255}else{p.ram.load(0x462,MemWidth::Byte)?};
    let cols=p.ram.load(0x44a,MemWidth::Word)?;
    let rows=p.ram.load(0x484,MemWidth::Byte)?+1;
    let stride=p.ram.load(0x44c,MemWidth::Word)?;
    if page>=8||!(1..=80).contains(&cols)||rows>60||stride<rows*cols*2||stride%2!=0||page*stride+rows*cols*2>0x8000{
        return Ok(());
    }
    let crtc=p.ram.load(0x463,MemWidth::Word)?;
    let base=(if crtc==0x3b4{0xb0000}else{VIDEO})+page*stride;
    if ah==0x13{
        let count=p.cpu.regs[1]&0xffff;
        let step=if p.cpu.regs[0]&2!=0{2}else{1};
        let es=MemoryContext{segment:SegmentRegister::Es,cache:p.image.segments[SegmentRegister::Es.index()]};
        let bp=p.cpu.regs[5]&0xffff;
        for i in 0..count*step{
            if let Ok(at)=es.translate((bp+i)&0xffff,MemWidth::Byte,false,p.cpu.eip){
                p.ram.load(at,MemWidth::Byte)?;
            }
        }
    }
    let cursor_at=0x450+page*2;
    let position=p.ram.load(cursor_at,MemWidth::Word)?;
    if ah==0x0e||ah==0x13{p.ram.check_write(cursor_at,MemWidth::Word)?;}
    if matches!(ah,0x08|0x09|0x0a){
        let (row,col)=(position>>8,position&255);
        if row>=rows||col>=cols{return Ok(());}
        let first=row*cols+col;
        let count=if ah==0x08{1}else{(p.cpu.regs[1]&0xffff).min(rows*cols-first)};
        let write=ah!=0x08;
        let width=if ah==0x0a{MemWidth::Byte}else{MemWidth::Word};
        for cell in first..first+count{
            let at=base+cell*2;
            if write{p.ram.check_write(at,width)?;}else{p.ram.load(at,MemWidth::Word)?;}
        }
        return Ok(());
    }
    for cell in 0..rows*cols{
        let at=base+cell*2;
        p.ram.load(at,MemWidth::Word)?;
        p.ram.check_write(at,MemWidth::Word)?;
    }
    Ok(())
}

fn select_page<F>(p:&mut Machine<F>)->Result<(),String>{
    let page=p.cpu.regs[0]&255;
    if page>=8{return Err("BIOS video page must be 0..7".into());}
    let mode=byte(p,0x449)?;
    if matches!(mode,4|5|6|0x13)&&page!=0{return Ok(());}
    let offset=if super::planar::geometry(mode).is_some(){super::planar::page_offset(mode,page)? as u32}else if matches!(mode,0..=3|7){
        text_page(p,page)?.base-text_base(p)
    }else{page*PAGE};
    commit(p,&[(0x462,MemWidth::Byte,page),(0x44e,MemWidth::Word,offset)])?;
    if super::planar::geometry(mode).is_some(){p.vga.bios_sync(Some(offset as u16),None,None);}
    Ok(())
}

fn video_mode<F>(p:&mut Machine<F>)->Result<(),String>{
    let(mode,cols,page)=(byte(p,0x449)?,byte(p,0x44a)?,active_page(p)?);
    p.cpu.regs[0]=(p.cpu.regs[0]&0xffff0000)|(cols<<8)|mode;
    p.cpu.regs[3]=(p.cpu.regs[3]&0xffff00ff)|(page<<8);Ok(())
}

fn graphics_pixel<F>(p:&mut Machine<F>,write:bool)->Result<(),String>{
    if p.vga.vbe.active.is_some(){return super::vbe::pixel(p,write);}
    let mode=byte(p,0x449)?;
    if super::planar::geometry(mode).is_some(){return super::planar::pixel(p,mode,write);}
    let x=p.cpu.regs[1]&0xffff;let y=p.cpu.regs[2]&0xffff;
    let page=(p.cpu.regs[3]>>8)&255;
    if page!=0{return Err("graphics pixel page must be zero".into());}
    let (address,shift,mask)=match mode{
        4|5 if x<320&&y<200=>(VIDEO+(y&1)*0x2000+(y/2)*80+x/4,6-(x%4)*2,3),
        6 if x<640&&y<200=>(VIDEO+(y&1)*0x2000+(y/2)*80+x/8,7-x%8,1),
        0x13 if x<320&&y<200=>(0xa0000+y*320+x,0,255),
        4|5|6|0x13=>return Err("graphics pixel outside mode bounds".into()),
        _=>return Err(format!("BIOS pixel access is not implemented for mode {mode:02x}")),
    };
    let old=byte(p,address)?;
    if write{
        let al=p.cpu.regs[0]&255;let color=al&mask;
        let value=if mode!=0x13&&al&0x80!=0{old^(color<<shift)}else{(old&!(mask<<shift))|(color<<shift)};
        commit(p,&[(address,MemWidth::Byte,value)])
    }else{
        p.cpu.regs[0]=(p.cpu.regs[0]&!255)|((old>>shift)&mask);Ok(())
    }
}

fn cga_palette<F>(p:&mut Machine<F>)->Result<(),String>{
    let mode=byte(p,0x449)?;let bh=(p.cpu.regs[3]>>8)&255;
    if !matches!(mode,4|5|6)&&!(mode==3&&bh==0){return Err("CGA palette requires mode 4, 5 or 6, or border selection in mode 3".into());}
    let bl=p.cpu.regs[3]&255;let old=byte(p,0x466)?;
    let value=match bh{0=>(old&0x20)|(bl&0x1f),1=>(old&0x1f)|((bl&1)<<5),_=>return Err("CGA palette selector must be 0 or 1".into())};
    commit(p,&[(0x466,MemWidth::Byte,value)])?;p.vga.set_cga_color(value as u8);Ok(())
}

pub fn display<F>(p:&mut Machine<F>,ah:u8)->Result<(),String>{
    match ah{
        0x00=>set_mode(p),0x05=>select_page(p),
        0x06|0x07=>scroll_service(p,ah==6),
        0x0b=>cga_palette(p),0x0c=>graphics_pixel(p,true),0x0d=>graphics_pixel(p,false),
        0x0e=>teletype(p),0x0f=>video_mode(p),
        _=>Err(format!("unimplemented BIOS video AH={ah:02x}")),
    }
}

#[cfg(test)]
mod video_mode_02_regressions {
    use super::*;

    #[test]
    fn visicalc_bios_mode_02_is_80x25_b800_text_and_reports_its_mode() {
        let mut disk=vec![0u8;1440*1024];disk[510..512].copy_from_slice(&[0x55,0xaa]);
        let mut p=super::super::boot::boot_bios(&disk,0).unwrap();
        p.cpu.regs[0]=0x0002;
        display(&mut p,0x00).unwrap();
        assert_eq!(p.ram.load(0x449,MemWidth::Byte).unwrap(),2);
        assert_eq!(p.ram.load(0x44a,MemWidth::Word).unwrap(),80);
        assert_eq!(p.ram.load(0x44c,MemWidth::Word).unwrap(),PAGE);
        assert_eq!(p.ram.load(0x463,MemWidth::Word).unwrap(),0x3d4);
        assert_eq!(p.ram.load(0x485,MemWidth::Word).unwrap(),16);
        assert_eq!(p.ram.load(VIDEO,MemWidth::Word).unwrap(),0x0720);
        p.cpu.regs[0]=0x0f00;
        display(&mut p,0x0f).unwrap();
        assert_eq!(p.cpu.regs[0]&0xff,2);
        assert_eq!((p.cpu.regs[0]>>8)&0xff,80);
        p.cpu.regs[0]=0x0003;
        display(&mut p,0x00).unwrap();
        assert_eq!(p.ram.load(0x449,MemWidth::Byte).unwrap(),3);
    }

    #[test]
    fn mode_82_preserves_video_ram_like_mode_83() {
        let mut disk=vec![0u8;1440*1024];disk[510..512].copy_from_slice(&[0x55,0xaa]);
        let mut p=super::super::boot::boot_bios(&disk,0).unwrap();
        p.ram.store(VIDEO,MemWidth::Word,0x1e58).unwrap();
        p.cpu.regs[0]=0x0082;
        display(&mut p,0x00).unwrap();
        assert_eq!(p.ram.load(0x449,MemWidth::Byte).unwrap(),2);
        assert_eq!(p.ram.load(VIDEO,MemWidth::Word).unwrap(),0x1e58);
    }

    #[test]
    fn graphics_vram_survives_text_mode_tab_round_trips(){
        let mut disk=vec![0u8;1440*1024];disk[510..512].copy_from_slice(&[0x55,0xaa]);
        let mut p=super::super::boot::boot_bios(&disk,0).unwrap();
        for mode in [0x0d,0x0e,0x10,0x12]{
            p.cpu.regs[0]=mode;
            display(&mut p,0x00).unwrap();
            p.ram.planar_mut().unwrap().set_pixel(0,0,9);
            for text_mode in [2,3]{
                // FractInt temporarily enters text mode for its Tab status screen.
                p.cpu.regs[0]=text_mode;
                display(&mut p,0x00).unwrap();
                assert!(p.ram.planar().is_none());
                assert!(p.vga.font.is_none());
                assert!(p.vga.graphics_vram.is_some());
                p.cpu.regs[0]=mode|0x80;
                display(&mut p,0x00).unwrap();
                assert_eq!(p.ram.planar().unwrap().pixel(0,0),9,"mode {mode:02X}h via text {text_mode:02X}h");
            }
        }

        // Mode 13h uses the linear A0000h aperture instead of planar storage.
        p.cpu.regs[0]=0x13;
        display(&mut p,0x00).unwrap();
        p.ram.store(0xa0000,MemWidth::Byte,0x5a).unwrap();
        p.cpu.regs[0]=3;
        display(&mut p,0x00).unwrap();
        p.cpu.regs[0]=0x93;
        display(&mut p,0x00).unwrap();
        assert_eq!(p.ram.load(0xa0000,MemWidth::Byte).unwrap(),0x5a);
    }

    #[test]
    fn mode_13_linear_vram_is_kept_when_tab_restore_maps_chain4_planes(){
        let mut disk=vec![0u8;1440*1024];disk[510..512].copy_from_slice(&[0x55,0xaa]);
        let mut p=super::super::boot::boot_bios(&disk,0).unwrap();
        p.cpu.regs[0]=0x13;
        display(&mut p,0x00).unwrap();
        p.ram.store(0xa0000,MemWidth::Byte,5).unwrap();

        p.cpu.regs[0]=3;
        display(&mut p,0x00).unwrap();
        p.cpu.regs[0]=0x93;
        display(&mut p,0x00).unwrap();

        // FractInt restores mode 13h by programming the VGA registers.
        pil_pc::vga_regs::controller_io(&mut p,0x3c4,false,4,false).unwrap();
        pil_pc::vga_regs::controller_io(&mut p,0x3c5,false,0x0e,false).unwrap();
        assert_eq!(p.ram.planar().unwrap().peek(0,0),5);
    }
}
