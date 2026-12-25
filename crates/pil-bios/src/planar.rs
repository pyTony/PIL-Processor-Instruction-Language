//! The VGA BIOS side of the 16-colour planar modes 0Dh, 0Eh, 10h and 12h:
//! mode sets, the sequencer/graphics controller/attribute ports, BIOS pixels,
//! and the INT 10h palette (AH=10h), font information (AX=1130h), EGA
//! information (AH=12h BL=10h) and display combination (AH=1Ah) calls that a
//! colour VGA BIOS answers. The planes themselves live in Ram (vga_planar).
use super::*;
use pil_cpu::vga_planar::Planar;
/// Geometry of a planar mode: pixels, character cell height and text rows.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Geometry{pub width:u32,pub height:u32,pub cell:u32,pub rows:u32}
impl Geometry{
    pub fn columns(&self)->u32{self.width/8}
    pub fn line_bytes(&self)->u32{self.width/8}
    pub fn bytes(&self)->usize{(self.line_bytes()*self.height)as usize}
}
pub fn geometry(mode:u32)->Option<Geometry>{
    Some(match mode{
        0x0d=>Geometry{width:320,height:200,cell:8,rows:25},
        0x0e=>Geometry{width:640,height:200,cell:8,rows:25},
        0x10=>Geometry{width:640,height:350,cell:14,rows:25},
        0x11=>Geometry{width:640,height:480,cell:16,rows:30},
        0x12=>Geometry{width:640,height:480,cell:16,rows:30},
        _=>return None,
    })
}
/// Page storage in each 64 KiB plane, including BIOS alignment padding.
pub fn page_offset(mode:u32,page:u32)->Result<usize,String>{
    let stride=match mode{0x0d=>0x2000,0x0e=>0x4000,0x10=>0x8000,0x11|0x12=>0x10000,_=>return Err("not a planar mode".into())};
    if page>=0x10000/stride{return Err(format!("graphics page {page} outside mode {mode:02x}h"));}
    Ok((page*stride)as usize)
}
fn err(e:pil_cpu::memory::AccessFault)->String{format!("BIOS video write: {e:?}")}
fn commit<F>(p:&mut Machine<F>,writes:&[(u32,MemWidth,u32)])->Result<(),String>{
    for &(at,w,_) in writes{p.ram.check_write(at,w).map_err(err)?;}
    for &(at,w,v) in writes{p.ram.store(at,w,v).map_err(err)?;}Ok(())
}
/// INT 10h AH=00h for a planar mode: BIOS data area, a fresh register set,
/// the mode's palette, and cleared planes unless AL bit 7 asks to keep them.
pub fn set_mode<F>(p:&mut Machine<F>,mode:u32,keep:bool)->Result<(),String>{
    let g=geometry(mode).ok_or("not a planar mode")?;
    // Regen buffer length as the VGA BIOS parameter table gives it.
    let page=match mode{0x0d=>0x2000,0x0e=>0x4000,0x10=>0x8000,0x11=>0x9600,_=>0xa000};
    let mut writes=vec![(0x449,MemWidth::Byte,mode),(0x44a,MemWidth::Word,g.columns()),(0x44c,MemWidth::Word,page),
        (0x44e,MemWidth::Word,0),(0x462,MemWidth::Byte,0),(0x463,MemWidth::Word,0x3d4),
        (0x484,MemWidth::Byte,g.rows-1),(0x485,MemWidth::Word,g.cell),(0x43*4,MemWidth::Dword,graphics_font(g.cell))];
    writes.extend((0..8).map(|page|(0x450+page*2,MemWidth::Word,0)));
    commit(p,&writes)?;
    let mut planar=Planar::new();
    if keep{if let Some(old)=p.ram.planar().or(p.vga.graphics_vram.as_ref()){for n in 0..4{for (i,b) in old.plane(n).iter().enumerate(){planar.poke(n,i,*b);}}}}
    p.vga.graphics_registers(mode);
    planar.seq=p.vga.idle.seq;planar.gc=p.vga.idle.gc;
    p.ram.set_planar(Some(planar));
    p.vga.font=None;
    p.vga.graphics_vram=None;
    p.vga.bios_cga_mode(mode);p.vga.planar_palette(g.height==200);
    if mode==0x11{p.vga.attr[0]=0;p.vga.attr[1]=0x3f;p.vga.attr[18]=1;}
    p.vga.select_color();
    Ok(())
}
/// Sequencer (3C4h/3C5h), graphics controller (3CEh/3CFh) and attribute
/// controller (3C0h/3C1h) accesses; a word OUT to an index port writes the
/// index then the data. Returns the value read, or None for another port.
pub fn io<F>(p:&mut Machine<F>,port:u16,input:bool,value:u16,word:bool)->Result<Option<u16>,String>{
    match port{
        0x3c0|0x3c1=>{
            let lo=p.vga.attribute_io(port,input,value as u8)?;
            let hi=if word&&input&&port==0x3c0{p.vga.attribute_io(0x3c1,true,0)?}else{0};
            if !input{pil_pc::vga_regs::sync(p);}
            return Ok(Some(u16::from(lo)|(u16::from(hi)<<8)));
        },
        0x3c4|0x3c5|0x3ce|0x3cf if p.booted=>return pil_pc::vga_regs::controller_io(p,port,input,value,word).map(Some),
        0x3c4|0x3c5|0x3ce|0x3cf=>{},
        _=>return Ok(None),
    }
    if word&&!matches!(port,0x3c4|0x3ce){return Err("VGA word access must start at index port 3C4h or 3CEh".into());}
    let sequencer=port<0x3ce;
    // Outside the planar modes (where a text mode may still map its font
    // plane at A0000h) the controllers are the idle set.
    let mode=p.ram.load(0x449,MemWidth::Byte).map_err(|e|format!("BIOS video mode read: {e:?}"))?;
    let(true,Some(_))=((geometry(mode).is_some()||p.vga.vbe.is_planar()),p.ram.planar()) else{return idle_io(p,sequencer,port&1==0,input,value,word).map(Some);};
    // The register rules are shared with the native runtime (vga_planar).
    p.ram.planar_mut().unwrap().controller_io(port,input,value,word).map(Some)
}
/// The same ports outside the planar modes (see dos_vga::Controllers):
/// all checks precede any change.
fn idle_io<F>(p:&mut Machine<F>,sequencer:bool,even:bool,input:bool,value:u16,word:bool)->Result<u16,String>{
    let mut next=p.vga.idle.clone();
    let mut index=if sequencer{next.seq_index}else{next.gc_index};
    let mut access=|data:bool,value:u8|->Result<u8,String>{
        if !data{if input{return Ok(index);}index=value;return Ok(0);}
        let i=usize::from(index);
        let regs:&[u8]=if sequencer{&next.seq}else{&next.gc};
        // Unimplemented extension indices are absent on this plain VGA: reads
        // stay FFh and writes have no effect, so vendor probes can fail normally.
        let Some(old)=regs.get(i).copied() else{return Ok(if input{0xff}else{0});};
        if input{return Ok(old);}
        // line 92 removed: allow sequencer/GC register writes outside 16-colour planar modes to latch
        if sequencer{next.seq[i]=value;}else{next.gc[i]=value;}Ok(0)
    };
    let lo=access(!even,value as u8)?;
    let hi=if word{access(true,(value>>8)as u8)?}else{0};
    if sequencer{next.seq_index=index;}else{next.gc_index=index;}
    p.vga.idle=next;
    if p.ram.load(0x449,MemWidth::Byte).ok()==Some(0x13){
        if p.ram.planar().is_none() && p.vga.idle.seq[4]&8==0{
            let mut planes=Planar::new();
            for i in 0..0x10000{planes.poke(i&3,i>>2,p.ram.bytes()[0xa0000+i]);}
            p.ram.set_planar(Some(planes));
        }
        if let Some(planes)=p.ram.planar_mut(){planes.seq=p.vga.idle.seq;planes.gc=p.vga.idle.gc;}
    }else{pil_pc::vga_font::sync(p);}
    Ok(u16::from(lo)|u16::from(hi)<<8)
}
/// INT 10h AH=0Ch/0Dh in a planar mode, page 0. Bit 7 of AL XORs.
pub fn pixel<F>(p:&mut Machine<F>,mode:u32,write:bool)->Result<(),String>{
    let g=geometry(mode).ok_or("not a planar mode")?;
    let(x,y)=(p.cpu.regs[1]&0xffff,p.cpu.regs[2]&0xffff);
    let page=(p.cpu.regs[3]>>8)&255;let page_offset=page_offset(mode,page)?;
    if x>=g.width||y>=g.height{return Err("graphics pixel outside mode bounds".into());}
    let(offset,bit)=(page_offset+(y*g.line_bytes()+x/8)as usize,x%8);
    let planar=p.ram.planar_mut().ok_or("planar memory is not mapped")?;
    let old=planar.pixel(offset,bit);
    let mask=if mode==0x11{1}else{15};
    if write{
        let al=(p.cpu.regs[0]&255)as u8;
        planar.set_pixel(offset,bit,if al&0x80!=0{(old&mask)^(al&mask)}else{al&mask});
    }else{p.cpu.regs[0]=(p.cpu.regs[0]&!255)|u32::from(old&mask);}
    Ok(())
}
fn es_dx<F>(p:&Machine<F>)->u32{(u32::from(p.selectors[SegmentRegister::Es.index()])<<4).wrapping_add(p.cpu.regs[2]&0xffff)}
fn get8<F>(p:&Machine<F>,at:u32)->Result<u8,String>{p.ram.load(at,MemWidth::Byte).map(|v|v as u8).map_err(|e|format!("BIOS palette table read: {e:?}"))}
/// INT 10h AH=10h: attribute palette, DAC, colour paging (13h/1Ah) and
/// grey-scale summing (1Bh) services of a VGA BIOS.
pub fn palette<F>(p:&mut Machine<F>)->Result<(),String>{
    let al=p.cpu.regs[0]&255;let(bl,bh)=((p.cpu.regs[3]&255)as usize,((p.cpu.regs[3]>>8)&255)as u8);
    let set_bh=|p:&mut Machine<F>,v:u8|p.cpu.regs[3]=(p.cpu.regs[3]&0xffff00ff)|u32::from(v)<<8;
    match al{
        0x00=>{if bl>15{return Err("AH=10h AL=00h palette register above 0Fh".into());}p.vga.attr[bl]=bh&0x3f;},
        0x01=>p.vga.attr[17]=bh,
        0x02=>{let at=es_dx(p);let mut regs=[0u8;17];for(n,r)in regs.iter_mut().enumerate(){*r=get8(p,at+n as u32)?;}
            for n in 0..16{p.vga.attr[n]=regs[n]&0x3f;}p.vga.attr[17]=regs[16];},
        0x03=>{if bl>1{return Err("AH=10h AL=03h BL must be 0 or 1".into());}p.vga.attr[16]=(p.vga.attr[16]&!8)|((bl as u8)<<3);let value=(p.vga.cga_mode()&!0x20)|((bl as u8)<<5);p.vga.io(0x3d8,false,value)?;},
        0x07=>{if bl>15{return Err("AH=10h AL=07h palette register above 0Fh".into());}let v=p.vga.attr[bl];set_bh(p,v);},
        0x08=>{let v=p.vga.attr[17];set_bh(p,v);},
        0x09=>{let at=es_dx(p);let mut writes:Vec<_>=(0..16).map(|n|(at+n,MemWidth::Byte,u32::from(p.vga.attr[n as usize]))).collect();
            writes.push((at+16,MemWidth::Byte,u32::from(p.vga.attr[17])));commit(p,&writes)?;},
        0x10=>{
            // VGA BIOS writes BL to DAC write-index port 3C8h and ignores BH.
            let(r,g,b)=(((p.cpu.regs[2]>>8)&255)as u8,((p.cpu.regs[1]>>8)&255)as u8,(p.cpu.regs[1]&255)as u8);p.vga.set_dac(bl,[r,g,b]);},
        0x12=>{let(first,count)=((p.cpu.regs[3]&0xffff)as usize,(p.cpu.regs[1]&0xffff)as usize);
            if first+count>256{return Err("AH=10h AL=12h DAC block runs past entry FFh".into());}
            let at=es_dx(p);let mut rgb=Vec::with_capacity(count);
            for n in 0..count{rgb.push([get8(p,at+3*n as u32)?,get8(p,at+3*n as u32+1)?,get8(p,at+3*n as u32+2)?]);}
            for(n,c)in rgb.into_iter().enumerate(){p.vga.set_dac(first+n,c);}},
        0x13=>match bl{
            0=>{if bh>1{return Err("AH=10h AL=13h BL=00h paging mode must be 0 or 1".into());}
                p.vga.attr[16]=(p.vga.attr[16]&!0x80)|(bh<<7);},
            1=>{if p.vga.attr[16]&0x80!=0{p.vga.attr[20]=bh&0x0f;}else{p.vga.attr[20]=(p.vga.attr[20]&!0x0c)|((bh&3)<<2);}},
            _=>return Err("AH=10h AL=13h BL must be 0 or 1".into()),
        },
        0x15=>{
            // VGA BIOS writes BL to DAC read-index port 3C7h and ignores BH.
            let[r,g,b]=p.vga.dac(bl);p.cpu.regs[2]=(p.cpu.regs[2]&0xffff00ff)|u32::from(r)<<8;
            p.cpu.regs[1]=(p.cpu.regs[1]&0xffff0000)|u32::from(g)<<8|u32::from(b);},
        0x17=>{let(first,count)=((p.cpu.regs[3]&0xffff)as usize,(p.cpu.regs[1]&0xffff)as usize);
            if first+count>256{return Err("AH=10h AL=17h DAC block runs past entry FFh".into());}
            let at=es_dx(p);let writes:Vec<_>=(0..count).flat_map(|n|{let c=p.vga.dac(first+n);(0..3).map(move|k|(at+3*n as u32+k as u32,MemWidth::Byte,u32::from(c[k])))}).collect();
            commit(p,&writes)?;},
        0x18=>p.vga.set_dac_mask(bl as u8),
        0x19=>{let m=p.vga.dac_mask();p.cpu.regs[3]=(p.cpu.regs[3]&0xffffff00)|u32::from(m);},
        0x1a=>{let mode16=p.vga.attr[16]&0x80!=0;let page=if mode16{p.vga.attr[20]&0x0f}else{(p.vga.attr[20]>>2)&3};
            p.cpu.regs[3]=(p.cpu.regs[3]&0xffff0000)|(u32::from(page)<<8)|u32::from(u8::from(mode16));},
        0x1b=>{let(first,count)=((p.cpu.regs[3]&0xffff)as usize,(p.cpu.regs[1]&0xffff)as usize);
            if first+count>256{return Err("AH=10h AL=1Bh DAC block runs past entry FFh".into());}
            for n in 0..count{
                let[r,g,b]=p.vga.dac(first+n);
                let gray=((30*u32::from(r)+59*u32::from(g)+11*u32::from(b)+50)/100) as u8;
                p.vga.set_dac(first+n,[gray,gray,gray]);
            }},
        _=>return Err(format!("INT 10h AX=10{al:02X}h is not modelled")),
    }
    Ok(())
}
/// The INT 43h graphics font a mode set selects: 8x14 for 350-line modes,
/// 8x16 for 480-line modes, else the 8x8 ROM font, as the EGA/VGA BIOS does.
pub fn graphics_font(cell:u32)->u32{
    match cell{14=>super::rom_font::ROM_FONT14,16=>super::rom_font::ROM_FONT16,_=>0xf000_0000|(super::console::graphics_text::FONT&0xffff)}
}
/// AX=1130h: font information. BH=0/1 return the INT 1Fh/43h vectors, BH=2
/// the 8x14 font, BH=3 the 8x8 ROM font (00h-7Fh), BH=4 its upper half
/// (80h-FFh) and BH=6 the 8x16 font; CX is the
/// current character height and DL the last text row.
fn load_rom_font<F>(p:&mut Machine<F>,al:u32)->Result<(),String>{
    let mode=p.ram.load(0x449,MemWidth::Byte).map_err(|e|format!("font mode: {e:?}"))?;
    let block=(p.cpu.regs[3]&255)as usize;
    if !matches!(mode,0..=3|7)||block>7{
        return Err(format!("INT 10h AX=11{al:02X}h requires text mode and font block 0..7"));
    }
    // The 11xx reload variants use the same ROM glyph data as 110xh.
    let height:usize=match al&15{1=>14,2=>8,_=>16};
    let base=((block&3)<<14)|((block&4)<<11);
    let mut font=p.ram.planar().cloned().or_else(||p.vga.font.clone()).unwrap_or_else(Planar::new);
    for glyph in 0..256usize{
        let src=match al&15{
            1=>super::rom_font::linear(super::rom_font::ROM_FONT14)+(glyph*14)as u32,
            2 if glyph<128=>super::console::graphics_text::FONT+(glyph*8)as u32,
            2=>super::rom_font::linear(super::console::graphics_text::UPPER_FONT)+((glyph-128)*8)as u32,
            _=>super::rom_font::linear(super::rom_font::ROM_FONT16)+(glyph*16)as u32,
        };
        for row in 0..32usize{
            let b=if row<height{p.ram.load(src+row as u32,MemWidth::Byte).map_err(|e|format!("ROM font read: {e:?}"))?as u8}else{0};
            font.poke(2,base+glyph*32+row,b);
        }
    }
    if matches!(al,0x12|0x14){
        // The modeled BIOS text modes have 400 visible scanlines. The
        // reload variants change geometry as well as loading ROM glyphs:
        // 8x8 gives 50 rows, 8x16 restores 25. Preserve text cell contents.
        let columns=super::console::read(p,0x44a)?.clamp(1,80);
        let rows=400/height as u32;
        let page=(columns*rows*2).next_multiple_of(256);
        let cursor=if height==8{0x0607}else{0x0d0e};
        super::console::store(p,&[(0x485,MemWidth::Word,height as u32),(0x484,MemWidth::Byte,rows-1),
            (0x44c,MemWidth::Word,page),(0x460,MemWidth::Word,cursor)])?;
        p.vga.bios_text_height(height as u8,rows);
    }
    if p.ram.planar().is_some(){p.ram.set_planar(Some(font));}else{p.vga.font=Some(font);}
    Ok(())
}
pub fn font<F>(p:&mut Machine<F>)->Result<(),String>{
    let al=p.cpu.regs[0]&255;
    if al==0{return pil_pc::vga_font::load_user_patterns(p);}
    if matches!(al,1|2|4|0x12|0x14){return load_rom_font(p,al);}
    if al==3{return pil_pc::vga_font::select_blocks(p);}
    if al!=0x30{return Err(format!("INT 10h AX=11{al:02X}h (font load) is not modelled"));}
    let bh=(p.cpu.regs[3]>>8)&255;
    let pointer=match bh{
        0|1=>p.ram.load(if bh==0{0x1f*4}else{0x43*4},MemWidth::Dword).map_err(|e|format!("{e:?}"))?,
        2|5=>super::rom_font::ROM_FONT14,
        3=>0xf000_fa6e,
        4=>super::console::graphics_text::UPPER_FONT,
        6|7=>super::rom_font::ROM_FONT16,
        _=>return Err(format!("INT 10h AX=1130h BH={bh:02X}h is not a defined font pointer")),
    };
    let height=p.ram.load(0x485,MemWidth::Word).map_err(|e|format!("{e:?}"))?;
    let rows=p.ram.load(0x484,MemWidth::Byte).map_err(|e|format!("{e:?}"))?;
    let es=SegmentRegister::Es.index();let segment=(pointer>>16)as u16;
    p.selectors[es]=segment;p.image.selectors[es]=segment;p.image.segments[es]=p.image.segments[es].real_mode_reload(segment);
    p.cpu.regs[5]=(p.cpu.regs[5]&0xffff0000)|(pointer&0xffff);
    p.cpu.regs[1]=(p.cpu.regs[1]&0xffff0000)|height;
    p.cpu.regs[2]=(p.cpu.regs[2]&0xffff_ff00)|rows;
    Ok(())
}
/// AH=12h BL=10h: EGA information of a colour VGA with 256 KiB.
/// AH=12h BL=30h AL=00h/01h/02h: select 200/350/400-scanline text resolution
/// (updates 40:89h flags and returns AL=12h).
/// Other BL subfunctions return unchanged (AL stays, which callers read as failure).
pub fn alternate<F>(p:&mut Machine<F>){
    match p.cpu.regs[3]&255{
        0x10=>{
            p.cpu.regs[3]=(p.cpu.regs[3]&0xffff0000)|0x0003;
            p.cpu.regs[1]=(p.cpu.regs[1]&0xffff0000)|0x0009;
        },
        0x30=>{
            let bits=match p.cpu.regs[0]&255{
                0x00=>0x80,
                0x01=>0x00,
                0x02=>0x10,
                _=>return,
            };
            if let Ok(flags)=p.ram.load(0x489,MemWidth::Byte){
                let _=p.ram.store(0x489,MemWidth::Byte,(flags&!0x90)|bits);
            }
            p.cpu.regs[0]=(p.cpu.regs[0]&0xffffff00)|0x12;
        },
        _=>{},
    }
}
/// AH=1Ah: AL=00h reads the display combination, colour VGA (08h) with no
/// alternate display. Setting it (AL=01h) is not modelled.
pub fn combination<F>(p:&mut Machine<F>)->Result<(),String>{
    match p.cpu.regs[0]&255{
        0=>{p.cpu.regs[0]=(p.cpu.regs[0]&0xffffff00)|0x1a;p.cpu.regs[3]=(p.cpu.regs[3]&0xffff0000)|0x0008;Ok(())},
        al=>Err(format!("INT 10h AX=1A{al:02X}h is not modelled")),
    }
}
/// Preflight BDA reads and the 64-byte ES:DI buffer for `INT 10h AH=1Bh` so a
/// VM86 monitor sees an architectural page fault before any state is modified.
pub(crate) fn preflight_functionality_state<F>(p:&Machine<F>)->Result<(),pil_cpu::memory::AccessFault>{
    if (p.cpu.regs[3]&0xffff)!=0{return Ok(());}
    for addr in 0x449u32..=0x466{p.ram.load(addr,MemWidth::Byte)?;}
    for addr in [0x484u32,0x485,0x486,0x487,0x489]{p.ram.load(addr,MemWidth::Byte)?;}
    let es=MemoryContext{segment:SegmentRegister::Es,cache:p.image.segments[SegmentRegister::Es.index()]};
    let di=p.cpu.regs[7]&0xffff;
    for i in 0..64u32{
        let Ok(at)=es.translate((di+i)&0xffff,MemWidth::Byte,true,p.cpu.eip) else{return Ok(());};
        p.ram.check_write(at,MemWidth::Byte)?;
    }
    Ok(())
}
/// AH=1Bh: Functionality/State Information for the colour VGA profile.
/// Returns the 64-byte dynamic state buffer at ES:DI when BX=0000h and sets
/// AL=1Bh; non-zero BX leaves AL and memory unchanged.
pub fn functionality_state<F>(p:&mut Machine<F>)->Result<(),String>{
    if (p.cpu.regs[3]&0xffff)!=0{return Ok(());}
    let es=MemoryContext{segment:SegmentRegister::Es,cache:p.image.segments[SegmentRegister::Es.index()]};
    let di=p.cpu.regs[7]&0xffff;
    let mut addrs=[0u32;64];
    for (i,slot) in addrs.iter_mut().enumerate(){
        let at=es.translate((di+i as u32)&0xffff,MemWidth::Byte,true,p.cpu.eip)
            .map_err(|e|format!("INT 10h AH=1Bh buffer: {e:?}"))?;
        p.ram.check_write(at,MemWidth::Byte).map_err(|e|format!("INT 10h AH=1Bh buffer: {e:?}"))?;
        *slot=at;
    }
    let read_byte=|addr:u32|->Result<u8,String>{
        p.ram.load(addr,MemWidth::Byte).map(|v|v as u8).map_err(|e|format!("BIOS video state read: {e:?}"))
    };
    let mut buf=[0u8;64];
    buf[0x00..0x04].copy_from_slice(&super::video_parameters::STATIC_FUNC_TABLE.to_le_bytes());
    for (i,addr) in (0x449u32..=0x466).enumerate(){buf[0x04+i]=read_byte(addr)?;}
    buf[0x22]=read_byte(0x484)?.wrapping_add(1);
    buf[0x23]=read_byte(0x485)?;
    buf[0x24]=read_byte(0x486)?;
    buf[0x25]=0x08;
    buf[0x26]=0x00;
    let mode=buf[0x04]&0x7f;
    let crtc=u16::from_le_bytes([buf[0x1e],buf[0x1f]]);
    let colors:u16=match mode{
        0x00..=0x03|0x0d|0x0e|0x10|0x12=>16,
        0x04|0x05=>4,
        0x06|0x0f|0x11=>2,
        0x07=>0,
        0x13=>256,
        _=>if crtc==0x3b4{0}else{256},
    };
    buf[0x27..0x29].copy_from_slice(&colors.to_le_bytes());
    buf[0x29]=match mode{
        0x00..=0x03|0x07|0x0d=>8,
        0x0e=>4,
        0x0f|0x10=>2,
        _=>1,
    };
    let bda87=read_byte(0x487)?;
    let bda89=read_byte(0x489)?;
    buf[0x2a]=match mode{
        0x04..=0x06|0x0d|0x0e|0x13=>0,
        0x0f|0x10=>1,
        0x11|0x12=>3,
        _=>if bda89&0x10!=0{2}else if bda89&0x80!=0{0}else{1},
    };
    let map=p.ram.planar().map_or(p.vga.idle.seq[3],|pl|pl.seq[3]);
    buf[0x2b]=(map&3)|((map&0x10)>>2);
    buf[0x2c]=((map>>2)&3)|((map&0x20)>>3);
    buf[0x2d]=(bda89&0x01)
        |(bda89&0x02)
        |(bda89&0x08)
        |if bda87&0x01==0{0x10}else{0}
        |if p.vga.attr[16]&0x08!=0{0x20}else{0};
    buf[0x31]=0x03;
    for (at,byte) in addrs.into_iter().zip(buf){
        p.ram.store(at,MemWidth::Byte,u32::from(byte)).map_err(|e|format!("INT 10h AH=1Bh buffer: {e:?}"))?;
    }
    p.cpu.regs[0]=(p.cpu.regs[0]&0xffff_ff00)|0x1b;
    Ok(())
}
/// Append two ASCII hex digits without allocating a temporary String for
/// every byte of a video snapshot (which can contain over 150,000 bytes).
fn push_snapshot_hex(out:&mut String,byte:u8){
    const DIGITS:&[u8;16]=b"0123456789abcdef";
    out.push(DIGITS[usize::from(byte>>4)] as char);
    out.push(DIGITS[usize::from(byte&15)] as char);
}
/// Session view: the used part of each plane and the 16 pixel colours.
pub fn snapshot<F>(p:&Machine<F>)->Option<(u32,Geometry,String,String)>{
    let mode=p.ram.load(0x449,MemWidth::Byte).ok()?;let g=geometry(mode)?;let planar=p.ram.planar()?;
    let mut hex=String::with_capacity(8*g.bytes());
    let start=usize::from(p.vga.start());
    for n in 0..4{for i in 0..g.bytes(){let b=planar.peek(n,(start+i)&0xffff);push_snapshot_hex(&mut hex,b);}}
    let rgb:String=p.vga.planar_rgb().iter().flatten().map(|c|format!("{c:02x}")).collect();
    Some((mode,g,hex,rgb))
}

/// The 320x200, 256-colour scanout. Unchained storage is one byte per
/// pixel in successive planes, 80 bytes per scanline in each plane.
pub fn mode13_snapshot<F>(p:&Machine<F>)->Option<String>{
 if p.ram.load(0x449,MemWidth::Byte).ok()!=Some(0x13){return None;}
 let mut hex=String::with_capacity(2*64000);
 if let Some(planes)=p.ram.planar(){
  let start=usize::from(p.vga.start());
  for i in 0..64000{push_snapshot_hex(&mut hex,planes.peek(i&3,(start+(i>>2))&0xffff));}
 }else{
  for &b in &p.ram.bytes()[0xa0000..0xafa00]{push_snapshot_hex(&mut hex,b);}
 }
 Some(hex)
}

#[cfg(test)]
mod snapshot_tests{
    #[test]
    fn hex_matches_the_snapshot_protocol_for_all_byte_values(){
        let mut actual=String::new();
        for byte in 0..=u8::MAX{super::push_snapshot_hex(&mut actual,byte);}
        let expected=(0..=u8::MAX).map(|byte|format!("{byte:02x}")).collect::<String>();
        assert_eq!(actual,expected);
    }
}
