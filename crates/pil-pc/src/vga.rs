//! Text CRTC device, initially 80x25 color text. No planar framebuffer yet.
// Conventional VGA mode 13h palette: 16 EGA colours, 16 greys and nine
// 24-colour hue rings. Components are 6-bit DAC values.
fn default_palette()->[[u8;3];256]{
    let mut p=[[0u8;3];256];
    for i in 0..16usize {
        let bright=if i&8!=0{21}else{0};
        let c=|bit|if i&bit!=0{42+bright}else{bright};
        p[i]=[c(4),if i==6{21}else{c(2)},c(1)];
    }
    let grey=[0,5,8,11,14,17,20,24,28,32,36,40,45,50,56,63];
    for (i,&v) in grey.iter().enumerate(){p[16+i]=[v;3];}
    let rings=[[0,16,31,47,63],[31,39,47,55,63],[45,49,54,58,63],
        [0,7,14,21,28],[14,17,21,24,28],[20,22,24,26,28],
        [0,4,8,12,16],[8,10,12,14,16],[11,12,13,15,16]];
    let mut n=32;
    for a in rings {
        let [lo,_,_,_,hi]=a;
        for k in 0..24 {
            let rgb=match k/4 {
                0=>[a[k%4],lo,hi],1=>[hi,lo,a[4-k%4]],
                2=>[hi,a[k%4],lo],3=>[a[4-k%4],hi,lo],
                4=>[lo,hi,a[k%4]],_=>[lo,a[4-k%4],hi],
            };p[n]=rgb;n+=1;
        }
    }
    p
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat { Planar4, Indexed8, Rgb555, Rgb565, Rgb888, Xrgb8888 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VbeMode {
    pub mode: u16,
    pub width: u16,
    pub height: u16,
    pub bpp: u8,
    pub format: PixelFormat,
    pub bytes_per_scanline: u16,
    pub display_start_x: u16,
    pub display_start_y: u16,
    pub linear: bool,
    pub no_clear: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VbeState {
    pub active: Option<VbeMode>,
    pub current_mode: u16,
    pub dac_bits: u8,
    pub bank: u16,
}

impl Default for VbeState {
    fn default() -> Self {
        Self { active: None, current_mode: 3, dac_bits: 6, bank: 0 }
    }
}

impl VbeState {
    pub fn is_planar(&self) -> bool {
        self.active.is_some_and(|m| m.format == PixelFormat::Planar4)
    }

    pub fn clear_active(&mut self, standard_mode: u16) {
        self.active = None;
        self.current_mode = standard_mode;
        self.dac_bits = 6;
        self.bank = 0;
    }
}

#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Vga { pub attr:[u8;21], attr_index:u8, attr_data:bool, cga_color:u8, cga_mode:u8, dac:[[u8;3];256], dac_mask:u8, dac_index:u8, dac_component:u8, dac_read_mode:bool, index:u8, misc_output:u8, feature_control:u8, regs:[u8;25], pub start_override:bool, pub cursor_override:bool, display_start:u16, start_written_frame:Option<u64>, pub idle:Controllers,
    /// Text-mode font memory (plane 2, see dos_vga_font) while A0000h does not show it.
    pub font:Option<crate::vga_planar::Planar>,
    /// Graphics planes temporarily unmapped while a BIOS text screen is shown.
    pub graphics_vram:Option<crate::vga_planar::Planar>,
    /// The mode the last BIOS mode set programmed into the CRTC, sequencer
    /// and attribute controller; see console::shown_mode.
    pub display:Display,
    /// Number of successful BIOS video mode-set requests, including same-mode resets.
    pub mode_sets:u64,
    /// A booted machine: CRTC timing and miscellaneous output writes are
    /// taken as written (see dos_vga_regs), not refused.
    pub free:bool,
    /// VESA VBE 2.0 mode, DAC width and active window bank state.
    pub vbe:VbeState }
/// A display mode as the hardware shows it: BIOS mode number, character
/// columns and rows. The model keeps no per-mode CRTC timing values (it
/// refuses timing changes), so it keeps the mode they describe; only a
/// BIOS mode set changes it, never a write to the BIOS data area.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Display{pub mode:u8,pub columns:u32,pub rows:u32}
impl Default for Display{fn default()->Self{Self{mode:3,columns:80,rows:25}}}
const TEXT_CRTC_80:[u8;25]=[0x5f,0x4f,0x50,0x82,0x55,0x81,0xbf,0x1f,0,0x4f,0x0d,0x0e,0,0,0,0,0x9c,0x8e,0x8f,0x28,0x1f,0x96,0xb9,0xa3,0xff];
fn default_text_dac()->[[u8;3];256]{let mut d=default_palette();for i in 0..64{d[i]=ega_dac(i);}d}
impl Default for Vga {fn default()->Self{Self{attr:{let mut a=EGA_ATTR;a[16]=0x0c;a},attr_index:0x20,attr_data:false,cga_color:0x30,cga_mode:0x29,dac:default_text_dac(),dac_mask:255,dac_index:0,dac_component:0,dac_read_mode:false,index:0,misc_output:0x67,feature_control:0,regs:TEXT_CRTC_80,start_override:false,cursor_override:false,display_start:0,start_written_frame:None,idle:Controllers::standard(3),font:None,graphics_vram:None,display:Display::default(),mode_sets:0,free:false,vbe:VbeState::default()}}}
impl Vga {
    pub(crate) fn save_state<W:std::io::Write>(&self,w:&mut pil_cpu::savestate::Writer<W>)->Result<(),String>{
        w.write_raw(&self.attr)?;
        w.write_u8(self.attr_index)?;w.write_bool(self.attr_data)?;
        w.write_u8(self.cga_color)?;w.write_u8(self.cga_mode)?;
        for rgb in &self.dac{w.write_raw(rgb)?;}
        w.write_u8(self.dac_mask)?;w.write_u8(self.dac_index)?;
        w.write_u8(self.dac_component)?;w.write_bool(self.dac_read_mode)?;
        w.write_u8(self.index)?;w.write_u8(self.misc_output)?;w.write_u8(self.feature_control)?;
        w.write_raw(&self.regs)?;
        w.write_bool(self.start_override)?;w.write_bool(self.cursor_override)?;
        w.write_u16(self.display_start)?;w.write_opt_u64(self.start_written_frame)?;
        w.write_raw(&self.idle.seq)?;w.write_raw(&self.idle.gc)?;
        w.write_u8(self.idle.seq_index)?;w.write_u8(self.idle.gc_index)?;
        w.write_opt_u8(self.idle.text_map)?;
        match &self.font{None=>w.write_bool(false)?,Some(p)=>{w.write_bool(true)?;pil_cpu::savestate::save_planar(p,w)?;}}
        match &self.graphics_vram{None=>w.write_bool(false)?,Some(p)=>{w.write_bool(true)?;pil_cpu::savestate::save_planar(p,w)?;}}
        w.write_u8(self.display.mode)?;w.write_u32(self.display.columns)?;w.write_u32(self.display.rows)?;
        w.write_u64(self.mode_sets)?;w.write_bool(self.free)?;
        match self.vbe.active{
            None=>w.write_bool(false)?,
            Some(m)=>{
                w.write_bool(true)?;
                w.write_u16(m.mode)?;w.write_u16(m.width)?;w.write_u16(m.height)?;w.write_u8(m.bpp)?;
                w.write_u8(match m.format{PixelFormat::Planar4=>0,PixelFormat::Indexed8=>1,PixelFormat::Rgb555=>2,PixelFormat::Rgb565=>3,PixelFormat::Rgb888=>4,PixelFormat::Xrgb8888=>5})?;
                w.write_u16(m.bytes_per_scanline)?;w.write_u16(m.display_start_x)?;w.write_u16(m.display_start_y)?;
                w.write_bool(m.linear)?;w.write_bool(m.no_clear)?;
            }
        }
        w.write_u16(self.vbe.current_mode)?;w.write_u8(self.vbe.dac_bits)?;w.write_u16(self.vbe.bank)
    }
    pub(crate) fn load_state<R:std::io::Read>(r:&mut pil_cpu::savestate::Reader<R>)->Result<Self,String>{
        let mut attr=[0u8;21];r.read_raw(&mut attr)?;
        let attr_index=r.read_u8()?;let attr_data=r.read_bool()?;
        let cga_color=r.read_u8()?;let cga_mode=r.read_u8()?;
        let mut dac=[[0u8;3];256];for rgb in &mut dac{r.read_raw(rgb)?;}
        let dac_mask=r.read_u8()?;let dac_index=r.read_u8()?;
        let dac_component=r.read_u8()?;let dac_read_mode=r.read_bool()?;
        let index=r.read_u8()?;let misc_output=r.read_u8()?;let feature_control=r.read_u8()?;
        let mut regs=[0u8;25];r.read_raw(&mut regs)?;
        let start_override=r.read_bool()?;let cursor_override=r.read_bool()?;
        let display_start=r.read_u16()?;let start_written_frame=r.read_opt_u64()?;
        let mut seq=[0u8;5];r.read_raw(&mut seq)?;
        let mut gc=[0u8;9];r.read_raw(&mut gc)?;
        let seq_index=r.read_u8()?;let gc_index=r.read_u8()?;
        let text_map=r.read_opt_u8()?;
        let idle=Controllers{seq,gc,seq_index,gc_index,text_map};
        let font=if r.read_bool()?{Some(pil_cpu::savestate::load_planar(r)?)}else{None};
        let graphics_vram=if r.read_bool()?{Some(pil_cpu::savestate::load_planar(r)?)}else{None};
        let display=Display{mode:r.read_u8()?,columns:r.read_u32()?,rows:r.read_u32()?};
        let mode_sets=r.read_u64()?;let free=r.read_bool()?;
        let active=if r.read_bool()?{
            let mode=r.read_u16()?;let width=r.read_u16()?;let height=r.read_u16()?;let bpp=r.read_u8()?;
            let format=match r.read_u8()?{0=>PixelFormat::Planar4,1=>PixelFormat::Indexed8,2=>PixelFormat::Rgb555,3=>PixelFormat::Rgb565,4=>PixelFormat::Rgb888,5=>PixelFormat::Xrgb8888,v=>return Err(format!("invalid VBE pixel format {v}"))};
            let bytes_per_scanline=r.read_u16()?;let display_start_x=r.read_u16()?;let display_start_y=r.read_u16()?;
            let linear=r.read_bool()?;let no_clear=r.read_bool()?;
            Some(VbeMode{mode,width,height,bpp,format,bytes_per_scanline,display_start_x,display_start_y,linear,no_clear})
        }else{None};
        let vbe=VbeState{active,current_mode:r.read_u16()?,dac_bits:r.read_u8()?,bank:r.read_u16()?};
        Ok(Self{attr,attr_index,attr_data,cga_color,cga_mode,dac,dac_mask,dac_index,dac_component,dac_read_mode,index,misc_output,feature_control,regs,start_override,cursor_override,display_start,start_written_frame,idle,font,graphics_vram,display,mode_sets,free,vbe})
    }
}
/// Sequencer and graphics controller registers outside the planar modes,
/// where the planes are not mapped. The BIOS mode set loads the mode's
/// standard values. Programs may write the registers that only steer planar
/// writes and reads (map mask, set/reset, compare, rotate, read map, write
/// mode, bit mask): they read back, and video memory keeps the mode's own
/// layout until the next mode set, so a program may program them ahead of
/// its own mode set. Registers that remap or reshape video memory (memory
/// mode, miscellaneous, shift and 256-colour bits) stay refused, except in
/// the text modes, where a program may map the font plane at A0000h (see
/// dos_vga_font).
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Controllers{pub seq:[u8;5],pub gc:[u8;9],pub seq_index:u8,pub gc_index:u8,
    /// The text modes' own memory map (GC 06h bits 2-3), None in graphics modes.
    pub text_map:Option<u8>}
impl Controllers{
    pub fn standard(mode:u32)->Self{
        let(seq,gc)=match mode{
            4|5=>([3,9,3,0,2],[0,0,0,0,0,0x30,0x0f,0,0xff]),
            6=>([3,1,1,0,6],[0,0,0,0,0,0,0x0d,0,0xff]),
            7=>([3,0,3,0,2],[0,0,0,0,0,0x10,0x0a,0,0xff]),
            0x0d|0x0e|0x10..=0x12=>([3,if mode==0x0d{9}else{1},0x0f,0,6],[0,0,0,0,0,0,5,0x0f,0xff]),
            0x13=>([3,1,0x0f,0,0x0e],[0,0,0,0,0,0x40,5,0x0f,0xff]),
            _=>([3,0,3,0,2],[0,0,0,0,0,0x10,0x0e,0,0xff]),
        };
        let text_map=matches!(mode,0..=3|7).then_some(gc[6]&0x0c);
        Self{seq,gc,seq_index:0,gc_index:0,text_map}
    }
    /// Whether a write keeps the memory layout of the current mode.
    pub fn allowed(&self,sequencer:bool,index:usize,value:u8)->bool{
        if self.gc[5]&0x40!=0 && sequencer && index==4{return value&!8==self.seq[4]&!8;}
        if let Some(map)=self.text_map{
            match(sequencer,index){
                // Odd/even and extended memory may change; chain-4 may not.
                (true,4)=>return value&0x08==0,
                // Character map select picks font blocks in plane 2.
                (true,3)=>return true,
                // The memory map may move to A0000h and back; alphanumeric
                // mode and the shift/256-colour bits stay.
                (false,6)=>return value&0x01==self.gc[6]&0x01&&(value&0x0c==map||value&0x0c<=0x04),
                _=>{},
            }
        }
        match(sequencer,index){
            (true,2)=>true,
            (false,0..=4|7|8)=>true,
            (false,5)=>value&0x60==self.gc[5]&0x60,
            (true,i)=>self.seq.get(i)==Some(&value),
            (false,i)=>self.gc.get(i)==Some(&value),
        }
    }
}
/// Attribute controller after a 350/480-line 16-colour mode set: palette
/// 0-5, 14h, 7, 38h-3Fh (the EGA colours in a 64-colour DAC), mode control
/// 01h (graphics), plane enable 0Fh.
const EGA_ATTR:[u8;21]=[0,1,2,3,4,5,0x14,7,0x38,0x39,0x3a,0x3b,0x3c,0x3d,0x3e,0x3f,1,0,0x0f,0,0];
/// The 64-colour EGA DAC layout: index bits 0-2 are blue/green/red at 2/3
/// and bits 3-5 the same at 1/3 (rgbRGB).
fn ega_dac(i:usize)->[u8;3]{let c=|hi:usize,lo:usize|(if i>>hi&1!=0{42}else{0})+(if i>>lo&1!=0{21}else{0});[c(2,5),c(1,4),c(0,3)]}
/// The 16 CGA colours repeated over 64 entries, as a 200-line mode loads:
/// index bit 4 is intensity, and colour 6 without it is brown.
fn cga_dac(i:usize)->[u8;3]{
    let bright=if i&0x10!=0{21}else{0};let c=|bit:usize|if i&bit!=0{42+bright}else{bright};
    [c(4),if i&0x17==6{21}else{c(2)},c(1)]
}
/// 6-bit RGB bytes of the standard 256-colour VGA DAC palette.
pub fn default_palette_bytes()->Vec<u8>{
    default_palette().into_iter().flatten().collect()
}
/// 6-bit RGB bytes of the 64-colour EGA DAC palette.
pub fn ega_dac_bytes()->Vec<u8>{
    (0..64).flat_map(ega_dac).collect()
}
/// 6-bit RGB bytes of the 64-colour CGA-compatible DAC palette.
pub fn cga_dac_bytes()->Vec<u8>{
    (0..64).flat_map(cga_dac).collect()
}
impl Vga {
    /// Legacy CGA latch. Port 3D8h is output-only; BIOS 0040:0065 is
    /// software's shadow and direct OUT must not update that RAM byte.
    pub fn cga_mode(&self)->u8{self.cga_mode}
    pub fn bios_cga_mode(&mut self,mode:u32){self.cga_mode=match mode{4=>0x2a,5=>0x2e,6=>0x1e,_=>0x29};self.attr[16]=(self.attr[16]&!8)|((self.cga_mode&0x20)>>2);}
    pub fn reset_palette(&mut self){self.dac=default_palette();self.dac_mask=255;self.vbe.dac_bits=6;}
    /// BIOS palette and CRTC reset for 400-line VGA text modes (00h-03h).
    pub fn reset_text_mode(&mut self,forty_col:bool){
        for i in 0..64{self.dac[i]=ega_dac(i);}
        self.attr=EGA_ATTR;self.attr[16]=0x0c;self.dac_mask=255;self.vbe.dac_bits=6;
        self.misc_output=0x66|(self.misc_output&1);
        self.regs=TEXT_CRTC_80;
        if forty_col{self.regs[1]=0x27;self.regs[19]=0x14;}
        self.start_override=false;self.cursor_override=false;
        self.display_start=0;self.start_written_frame=None;
        self.attr_index=0x20;self.reset_attribute_flip_flop();
    }
    /// A BIOS graphics mode set must leave the same register state that
    /// subsequent port accesses use to map A0000h and determine scanout.
    pub fn graphics_registers(&mut self,mode:u32){
        self.idle=Controllers::standard(mode);
        self.misc_output=match mode{0x11|0x12=>0xe3,0x10=>0xa3,_=>0x63};
        self.regs=match mode{
            // 480, 350 and 400 physical scan lines respectively.
            0x11|0x12=>[0x5f,0x4f,0x50,0x82,0x54,0x80,0x0b,0x3e,0,0x40,0,0,0,0,0,0,0xea,0x8c,0xdf,0x28,0,0xe7,4,0xe3,0xff],
            0x10=>[0x5f,0x4f,0x50,0x82,0x54,0x80,0xbf,0x1f,0,0x40,0,0,0,0,0,0,0x83,0x85,0x5d,0x28,0x0f,0x63,0xba,0xe3,0xff],
            _=>[0x5f,0x4f,0x50,0x82,0x54,0x80,0xbf,0x1f,0,0xc0,0,0,0,0,0,0,0x9c,0x8e,0x8f,0x28,0,0x96,0xb9,0xe3,0xff],
        };
        if mode==0x0d{
            self.regs[..6].copy_from_slice(&[0x2d,0x27,0x28,0x90,0x2b,0x80]);
            self.regs[0x13]=0x14;
        }else if mode==0x13{
            self.regs[9]=0x41;self.regs[0x14]=0x40;self.regs[0x17]=0xa3;
            self.attr=[0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,0x41,0,0x0f,0,0];
        }
        self.attr_index=0x20;self.reset_attribute_flip_flop();
    }
    /// BIOS palette load for a 16-colour planar mode (EGA layout for 350 and
    /// 480 lines, CGA-compatible for 200 lines).
    pub fn planar_palette(&mut self,two_hundred:bool){
        for i in 0..64{self.dac[i]=if two_hundred{cga_dac(i)}else{ega_dac(i)};}
        self.attr=EGA_ATTR;self.dac_mask=255;self.vbe.dac_bits=6;
        if two_hundred{for i in 0..16{self.attr[i]=if i<8{i as u8}else{i as u8+8};}}
    }
    /// Resets the attribute address/data flip-flop, as reading Input Status 1 does.
    pub fn reset_attribute_flip_flop(&mut self){self.attr_data=false;}
    /// Port 3C0h (index, then data) and 3C1h (data read).
    pub fn attribute_io(&mut self,port:u16,input:bool,value:u8)->Result<u8,String>{
        match(port,input){
            (0x3c0,true)=>Ok(self.attr_index),
            (0x3c1,true)=>Ok(self.attr.get(usize::from(self.attr_index&0x1f)).copied().unwrap_or(0xff)),
            (0x3c0,false) if !self.attr_data=>{self.attr_index=value&0x3f;self.attr_data=true;Ok(0)},
            (0x3c0,false)=>{
                let i=usize::from(self.attr_index&0x1f);self.attr_data=false;
                if i>=self.attr.len(){return Err(format!("VGA attribute register {i:02X}h does not exist"));}
                self.attr[i]=if i<16{value&0x3f}else{value};if i==16{self.cga_mode=(self.cga_mode&!0x20)|((value&8)<<2);}Ok(0)
            },
            _=>Err(format!("VGA attribute controller port {port:03X}h {} is not modelled",if input{"read"}else{"write"})),
        }
    }
    fn dac_mask_bits(&self)->u8{if self.vbe.dac_bits==8{0xff}else{0x3f}}
    fn dac_to_rgb8(&self,rgb:[u8;3])->[u8;3]{
        if self.vbe.dac_bits==8{rgb}else{rgb.map(|c|(u16::from(c)*255/63)as u8)}
    }
    /// Switch the DAC between 6-bit (standard VGA) and 8-bit (VBE 2.0 4F08h).
    pub fn set_dac_bits(&mut self,bits:u8){
        let bits=if bits>=8{8}else{6};
        if bits==self.vbe.dac_bits{return;}
        for entry in &mut self.dac{
            for c in entry{
                *c=if bits==8{(*c<<2)|(*c>>4)}else{*c>>2};
            }
        }
        self.vbe.dac_bits=bits;
    }
    /// DAC entry n as 6- or 8-bit RGB, and its replacement (AH=10h AL=10h/12h, 4F09h).
    pub fn dac(&self,n:usize)->[u8;3]{self.dac[n]}
    pub fn dac_rgb8(&self,n:usize)->[u8;3]{self.dac_to_rgb8(self.dac[n&usize::from(self.dac_mask)])}
    pub fn set_dac(&mut self,n:usize,rgb:[u8;3]){let mask=self.dac_mask_bits();self.dac[n]=rgb.map(|c|c&mask);}
    pub fn dac_mask(&self)->u8{self.dac_mask}
    pub fn set_dac_mask(&mut self,mask:u8){self.dac_mask=mask;}
    /// RGB (8 bits each) of the 16 planar pixel values through the attribute
    /// palette, colour plane enable, colour select and the DAC.
    pub fn planar_rgb(&self)->[[u8;3];16]{
        let(mode,enable,select)=(self.attr[16],self.attr[18],self.attr[20]);
        std::array::from_fn(|pixel|{
            let p=self.attr[pixel&usize::from(enable)];
            let high=if mode&0x80!=0{(select&3)<<4|(p&0x0f)}else{p&0x3f};
            let index=usize::from((select&0x0c)<<4|high)&usize::from(self.dac_mask);
            self.dac_to_rgb8(self.dac[index])
        })
    }
    pub fn palette_hex(&self)->String{
        (0..256).flat_map(|i|self.dac_rgb8(i))
            .map(|c|format!("{c:02x}")).collect()
    }
    pub fn cga_color(&self)->u8{self.cga_color}
    pub fn set_cga_color(&mut self,value:u8){self.cga_color=value&0x3f;}
    pub fn color_io(&self)->bool{self.misc_output&1!=0}
    pub fn status_active(&self,port:u16)->bool{port==if self.color_io(){0x3da}else{0x3ba}}
    pub fn select_color(&mut self){self.misc_output|=1;}
    pub fn select_mono(&mut self){self.misc_output&=!1;}
    /// CRTC registers 00h-18h.
    pub fn crtc(&self)->&[u8;25]{&self.regs}
    pub fn start(&self)->u16{u16::from_be_bytes([self.regs[12],self.regs[13]])}
    /// Record a guest CRTC start-address write (0Ch/0Dh). On real VGA, writes
    /// during active display do not take effect until the next vertical retrace,
    /// so double-buffered/panning loops that write 0Ch/0Dh before WaitVsync and
    /// panning during VSync stay tear-free.
    pub fn note_start_write(&mut self,frame_vblank:Option<(u64,bool)>){
        match frame_vblank{
            Some((frame,false))=>{self.start_written_frame=Some(frame);},
            _=>{self.display_start=self.start();self.start_written_frame=None;},
        }
    }
    /// Latch any pending CRTC start-address write on vertical retrace.
    pub fn latch_display_start(&mut self,frame:u64,in_vblank:bool){
        if in_vblank||self.start_written_frame.is_some_and(|f|f!=frame){
            self.display_start=self.start();
            self.start_written_frame=None;
        }
    }
    /// The start address visible to scanout at the given `(frame, in_vblank)`.
    pub fn visible_start(&self,frame_vblank:Option<(u64,bool)>)->u16{
        let (Some(written),Some((frame,in_vblank)))=(self.start_written_frame,frame_vblank) else{
            return self.start();
        };
        if in_vblank||frame!=written{self.start()}else{self.display_start}
    }
    /// Hash of all register/palette state that affects graphics scanout.
    pub fn render_hash(&self,visible_start:u16)->u64{
        let mut h:u64=0xcbf2_9ce4_8422_2325;
        let mix=|h:&mut u64,b:u8|{*h=(*h^u64::from(b)).wrapping_mul(0x100_0000_01b3);};
        let mix_bytes=|h:&mut u64,bs:&[u8]|{for &b in bs{mix(h,b);}};
        mix(&mut h,self.display.mode);
        let hash_dac=match self.vbe.active{
            None=>{mix(&mut h,0);true},
            Some(v)=>{
                mix(&mut h,1);
                mix_bytes(&mut h,&v.mode.to_le_bytes());
                mix_bytes(&mut h,&v.width.to_le_bytes());
                mix_bytes(&mut h,&v.height.to_le_bytes());
                mix(&mut h,v.bpp);
                mix(&mut h,v.format as u8);
                mix_bytes(&mut h,&v.bytes_per_scanline.to_le_bytes());
                mix_bytes(&mut h,&v.display_start_x.to_le_bytes());
                mix_bytes(&mut h,&v.display_start_y.to_le_bytes());
                mix(&mut h,u8::from(v.linear));
                matches!(v.format,PixelFormat::Planar4|PixelFormat::Indexed8)
            },
        };
        mix(&mut h,self.vbe.dac_bits);
        mix(&mut h,self.dac_mask);
        mix(&mut h,self.cga_mode);
        mix(&mut h,self.cga_color);
        mix(&mut h,self.misc_output);
        mix_bytes(&mut h,&self.mode_sets.to_le_bytes());
        mix_bytes(&mut h,&visible_start.to_le_bytes());
        mix_bytes(&mut h,&self.attr);
        mix_bytes(&mut h,&self.regs);
        mix_bytes(&mut h,&self.idle.seq);
        mix_bytes(&mut h,&self.idle.gc);
        if hash_dac{
            for entry in &self.dac{mix_bytes(&mut h,entry);}
        }
        h
    }
    pub fn cursor(&self)->u16{u16::from_be_bytes([self.regs[14],self.regs[15]])}
    /// CRTC cursor start (0Ah, bit 5 off) and end (0Bh) registers.
    pub fn cursor_registers(&self)->(u8,u8){(self.regs[10],self.regs[11])}
    /// Known absent CRTC mirror and extension ports on the plain VGA profile.
    /// Keep other unmodelled addresses (including 3DBh-3DDh) on the normal
    /// device/PnP dispatch path rather than silently accepting them.
    pub(crate) fn probe_port(port:u16)->bool{
        matches!(port,0x3b0..=0x3b3|0x3b6..=0x3b9|
            0x3cd|0x3d0..=0x3d3|0x3d6|0x3d7|0x3de|0x3df)
    }
    pub fn io(&mut self,port:u16,input:bool,value:u8)->Result<Option<u8>,String>{
        match (port,input) {
            // Input Status 0 shares 3C2h with the *write-only* miscellaneous
            // output register. This virtual ISA VGA has a fixed high monitor
            // sense input (bit 4) and no vertical-retrace IRQ (bit 7 clear).
            // Reserved bits are zero; unlike Status 1 this read does not
            // reset the attribute-controller address/data phase.
            (0x3c2,true)=>return Ok(Some(0x10)),
            // VGA feature control readback is separate from Input Status 1.
            // Retain vertical-sync-select (bit 3); reserved bits read zero.
            // No external feature connector or monitor sync pin is modelled.
            (0x3ca,true)=>return Ok(Some(self.feature_control)),
            (0x3ba|0x3da,false)=>{
                if self.status_active(port){self.feature_control=value&8;}
                return Ok(Some(0));
            },
            (0x3d8,true)=>return Ok(Some(0xff)),
            (0x3d8,false)=>{
                // In a booted VGA machine the sequencer, GC, CRTC and
                // attribute registers own the layout, including during
                // intermediate text or unclassified register states. The
                // CGA compatibility latch is not another VGA mode setter.
                // Keep its explicit CGA graphics profile and the bounded
                // direct-DOS text/graphics compatibility behavior.
                if (self.free&&!matches!(self.display.mode,4..=6))
                    ||matches!(self.display.mode,0x0d..=0x13)||self.vbe.active.is_some(){
                    return Ok(Some(0));
                }
                // In CGA-compatible modes retain the strict layout check:
                // we must not silently claim to switch the pixel format.
                if (value^self.cga_mode)&0x13!=0{return Err("CGA mode-control width/graphics/pixel-layout change is not modelled".into());}
                self.cga_mode=value;self.attr[16]=(self.attr[16]&!8)|((value&0x20)>>2);return Ok(Some(0));
            },
            // Plain VGA lacks the Tseng bank switch and the Chips & Technologies
            // (3D6h/3D7h) and Oak (3DEh/3DFh) extension index/data pairs.
            // The configured adapter is VGA, not an original 6845 CGA/MDA
            // or Hercules card. The 6845 mirror ports and absent extension
            // registers must not answer as aliases of the VGA CRTC: a probe
            // could otherwise detect an adapter that is not implemented.
            (port,_) if Self::probe_port(port)=>return Ok(Some(if input{0xff}else{0})),
            (0x3d9,false)=>{self.set_cga_color(value);return Ok(Some(0));},
            (0x3d9,true)=>return Ok(Some(0xff)),
            (0x3c6,true)=>return Ok(Some(self.dac_mask)),
            (0x3c6,false)=>{self.dac_mask=value;return Ok(Some(0));},
            (0x3c7,true)=>return Ok(Some(if self.dac_read_mode{3}else{0})),
            (0x3c7,false)=>{self.dac_index=value;self.dac_component=0;self.dac_read_mode=true;return Ok(Some(0));},
            (0x3c8,true)=>return Ok(Some(self.dac_index)),
            (0x3c8,false)=>{self.dac_index=value;self.dac_component=0;self.dac_read_mode=false;return Ok(Some(0));},
            (0x3c9,true)=>{let x=self.dac[self.dac_index as usize][self.dac_component as usize];self.dac_component+=1;if self.dac_component==3{self.dac_component=0;self.dac_index=self.dac_index.wrapping_add(1);}return Ok(Some(x));},
            (0x3c9,false)=>{let mask=self.dac_mask_bits();self.dac[self.dac_index as usize][self.dac_component as usize]=value&mask;self.dac_component+=1;if self.dac_component==3{self.dac_component=0;self.dac_index=self.dac_index.wrapping_add(1);}return Ok(Some(0));},
            _=>{},
        }
        if port==0x3cc&&input{return Ok(Some(self.misc_output));}
        if port==0x3c2&&!input{
            // if !self.free&&value&!1!=self.misc_output&!1{return Err("VGA miscellaneous clock/memory/polarity changes are not implemented".into());}
            self.misc_output=value;return Ok(Some(0));
        }
        if !matches!(port,0x3b4|0x3b5|0x3d4|0x3d5){return Ok(None);}
        // One VGA CRTC is decoded at the selected bank. Inactive writes have no
        // effect; inactive reads return the profile's unconnected-bus value.
        if (port>=0x3d0)!=self.color_io(){return Ok(Some(if input{0xff}else{0}));}
        if port&1==0 {if input{return Ok(Some(self.index));}self.index=value;return Ok(Some(0));}
        let i=self.index as usize;
        // Do not alias an absent SVGA index such as 33h onto standard 13h.
        if i>=self.regs.len(){return Ok(Some(if input{0xff}else{0}));}
        if input{return Ok(Some(self.regs[i]));}
        if self.free{
            if self.regs[17]&0x80!=0&&i<=7{
                if i==7{self.regs[7]=(self.regs[7]&!0x10)|(value&0x10);}
                return Ok(Some(0));
            }
            self.regs[i]=value;
            if matches!(i,12|13){self.start_override=true;}
            if matches!(i,14|15){self.cursor_override=true;}
            return Ok(Some(0));
        }
        if self.regs[17]&0x80!=0&&i<=7{
            if i==7{self.regs[7]=(self.regs[7]&!0x10)|(value&0x10);}
            return Ok(Some(0));
        }
        // Cursor and start-address changes have visible text-mode effects.
        // Accept the protection bit without pretending timing/mode changes work.
        // if i==17 {if value&0x7f!=self.regs[i]&0x7f{return Err("VGA retrace timing changes are not implemented".into());}}
        // else if !(4..=15).contains(&i)&&!(self.idle.gc[5]&0x40!=0&&(i==20||(i==23&&(value^self.regs[i])&!0x40==0)))&&value!=self.regs[i]{return Err(format!("VGA CRTC timing/mode register {i:02X} change is not implemented"));}
        self.regs[i]=value;
        if matches!(i,12|13){self.start_override=true;}
        if matches!(i,14|15){self.cursor_override=true;}
        Ok(Some(0))
    }
    /// Set the character height in the standard 400-line BIOS text profile.
    pub fn bios_text_height(&mut self,height:u8,rows:u32){
        let max_scan=height-1;
        self.regs[9]=(self.regs[9]&0xe0)|max_scan;
        self.regs[0x14]=(self.regs[0x14]&0xe0)|max_scan;
        self.display.rows=rows;
    }
    pub fn bios_sync(&mut self,start:Option<u16>,cursor:Option<u16>,shape:Option<u16>){
        if let Some(v)=start{let [hi,lo]=v.to_be_bytes();self.regs[12]=hi;self.regs[13]=lo;self.start_override=false;self.display_start=v;self.start_written_frame=None;}
        if let Some(v)=cursor{let [hi,lo]=v.to_be_bytes();self.regs[14]=hi;self.regs[15]=lo;self.cursor_override=false;}
        if let Some(v)=shape{let [hi,lo]=v.to_be_bytes();self.regs[10]=hi;self.regs[11]=lo;}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    fn write(v:&mut Vga,i:u8,x:u8){v.io(0x3d4,false,i).unwrap();v.io(0x3d5,false,x).unwrap();}
    #[test]fn extension_probe_does_not_alias_standard_crtc(){
        let mut v=Vga::default();let before=v.regs;
        for index in [0x33,0x3f,0xff]{write(&mut v,index,0x0a);assert_eq!(v.io(0x3d4,true,0).unwrap(),Some(index));assert_eq!(v.io(0x3d5,true,0).unwrap(),Some(0xff));}
        assert_eq!(v.regs,before);assert!(!v.start_override&&!v.cursor_override);
    }
    #[test]
    fn dac_shared_pel_index_reads_after_write_index_in_6bit_and_8bit_modes(){
        let mut v=Vga::default();
        v.io(0x3c8,false,5).unwrap();
        for x in [10,20,30]{v.io(0x3c9,false,x).unwrap();}
        assert_eq!(v.io(0x3c7,true,0).unwrap(),Some(0));
        assert_eq!(v.io(0x3c8,true,0).unwrap(),Some(6));
        v.io(0x3c8,false,5).unwrap();
        for x in [10,20,30]{assert_eq!(v.io(0x3c9,true,0).unwrap(),Some(x));}
        assert_eq!(v.io(0x3c8,true,0).unwrap(),Some(6));

        v.set_dac_bits(8);
        v.io(0x3c8,false,200).unwrap();
        for x in [0x12,0x9a,0xf3]{v.io(0x3c9,false,x).unwrap();}
        v.io(0x3c8,false,200).unwrap();
        for x in [0x12,0x9a,0xf3]{assert_eq!(v.io(0x3c9,true,0).unwrap(),Some(x));}
        assert_eq!(v.io(0x3c8,true,0).unwrap(),Some(201));

        v.io(0x3c7,false,200).unwrap();
        assert_eq!(v.io(0x3c7,true,0).unwrap(),Some(3));
        for x in [0x12,0x9a,0xf3]{assert_eq!(v.io(0x3c9,true,0).unwrap(),Some(x));}
        assert_eq!(v.io(0x3c8,true,0).unwrap(),Some(201));
    }
    #[test]fn dac_components_mask_and_wrap(){
        let mut v=Vga::default();
        v.io(0x3c8,false,255).unwrap();
        for x in [63,32,1,7,8,9]{v.io(0x3c9,false,x).unwrap();}
        assert_eq!(v.io(0x3c8,true,0).unwrap(),Some(1));
        v.io(0x3c7,false,255).unwrap();
        for x in [63,32,1,7,8,9]{assert_eq!(v.io(0x3c9,true,0).unwrap(),Some(x));}
        v.io(0x3c6,false,0).unwrap();
        assert_eq!(&v.palette_hex()[..6],"1c2024");
        assert_eq!(v.palette_hex().len(),1536);
    }
    #[test]fn default_mode13_palette_has_standard_colours(){
        let mut v=Vga::default();v.reset_palette();assert_eq!(v.dac[1],[0,0,42]);assert_eq!(v.dac[6],[42,21,0]);
        assert_eq!(v.dac[31],[63,63,63]);assert_eq!(v.dac[32],[0,0,63]);assert_eq!(v.dac[248],[0,0,0]);
    }
    #[test]fn default_text_palette_has_standard_ega_colours(){
        let v=Vga::default();let p=v.planar_rgb();
        assert_eq!(p[0],[0,0,0]);assert_eq!(p[1],[0,0,170]);assert_eq!(p[6],[170,85,0]);
        assert_eq!(p[7],[170,170,170]);assert_eq!(p[8],[85,85,85]);assert_eq!(p[14],[255,255,85]);assert_eq!(p[15],[255,255,255]);
    }
    #[test]fn crtc_roundtrip_cursor_start_and_bios_sync(){let mut v=Vga::default();write(&mut v,12,0x12);write(&mut v,13,0x34);write(&mut v,14,0x56);write(&mut v,15,0x78);assert_eq!((v.start(),v.cursor()),(0x1234,0x5678));assert_eq!(v.io(0x3d5,true,0).unwrap(),Some(0x78));v.bios_sync(Some(0),Some(81),Some(0x607));assert_eq!(v.cursor(),81);assert!(!v.start_override&&!v.cursor_override);}
    #[test]fn start_address_latches_at_vblank_to_prevent_scroll_tearing(){
        let mut v=Vga::default();
        // Establish frame 10 start = 0x0010 during vblank.
        write(&mut v,12,0x00);write(&mut v,13,0x10);v.note_start_write(Some((10,true)));
        assert_eq!(v.visible_start(Some((11,false))),0x0010);
        // Program writes next start = 0x0011 during active display of frame 11 (before WaitVsync).
        write(&mut v,13,0x11);v.note_start_write(Some((11,false)));
        assert_eq!(v.start(),0x0011);
        assert_eq!(v.visible_start(Some((11,false))),0x0010,"active display keeps previous frame start");
        // VSync arrives -> latches 0x0011.
        assert_eq!(v.visible_start(Some((11,true))),0x0011);
        v.latch_display_start(11,true);
        assert_eq!(v.visible_start(Some((12,false))),0x0011);
    }
    #[test]
    fn input_status_zero_is_read_only_and_independent_of_misc_output(){
        let mut v=Vga::default();
        for misc in [0x00,0x63,0x66,0x67,0xff]{
            v.io(0x3c2,false,misc).unwrap();
            for phase in [false,true]{
                v.attr_data=phase;
                let before=v.clone();
                assert_eq!(v.io(0x3c2,true,0).unwrap(),Some(0x10));
                assert_eq!(v.io(0x3cc,true,0).unwrap(),Some(misc));
                assert_eq!(v,before);
            }
        }
    }

    #[test]
    fn feature_control_readback_uses_selected_write_bank_without_touching_attribute_phase(){
        let mut v=Vga::default();
        assert_eq!(v.io(0x3ca,true,0).unwrap(),Some(0));
        v.attr_data=true;
        v.io(0x3ba,false,8).unwrap();
        assert_eq!(v.io(0x3ca,true,0).unwrap(),Some(0));
        v.io(0x3da,false,0xff).unwrap();
        assert_eq!(v.io(0x3ca,true,0).unwrap(),Some(8));
        assert!(v.attr_data);
        v.select_mono();
        v.io(0x3da,false,0).unwrap();
        assert_eq!(v.io(0x3ca,true,0).unwrap(),Some(8));
        v.io(0x3ba,false,0xf7).unwrap();
        assert_eq!(v.io(0x3ca,true,0).unwrap(),Some(0));
        assert!(v.attr_data);
        assert_eq!(Vga::default().io(0x3ca,true,0).unwrap(),Some(0));
    }
    #[test]fn inactive_mono_probe_does_not_change_color_controller(){
        let mut v=Vga::default();write(&mut v,14,0x12);let before=v.clone();
        v.io(0x3b4,false,15).unwrap();v.io(0x3b5,false,0x55).unwrap();
        assert_eq!(v.io(0x3b4,true,0).unwrap(),Some(0xff));assert_eq!(v.io(0x3b5,true,0).unwrap(),Some(0xff));
        assert_eq!(v.index,before.index);assert_eq!(v.regs,before.regs);assert!(v.status_active(0x3da));assert!(!v.status_active(0x3ba));
    }
    #[test]
    fn legacy_video_probe_ports_do_not_claim_an_absent_adapter(){
        let mut v=Vga::default();
        for misc in [0x67,0x66]{
            v.io(0x3c2,false,misc).unwrap();
            let before=v.clone();
            for port in [0x3b0,0x3b1,0x3b2,0x3b3,0x3b6,0x3b7,0x3b8,0x3b9,
                         0x3cd,0x3d0,0x3d1,0x3d2,0x3d3,0x3d6,0x3d7,0x3de,0x3df]{
                assert_eq!(v.io(port,true,0).unwrap(),Some(0xff),"{port:04x}");
                assert_eq!(v.io(port,false,0x55).unwrap(),Some(0),"{port:04x}");
                assert_eq!(v,before,"probe mutated VGA state at {port:04x}");
            }
        }
        for port in [0x3bb,0x3db,0x3dc,0x3dd]{
            assert_eq!(v.io(port,true,0).unwrap(),None,"{port:04x}");
            assert_eq!(v.io(port,false,0x55).unwrap(),None,"{port:04x}");
        }
    }

    #[test]fn io_bank_selection_retains_the_same_crtc(){
        let mut v=Vga::default();write(&mut v,15,0x42);v.io(0x3c2,false,0x66).unwrap();
        assert_eq!(v.io(0x3cc,true,0).unwrap(),Some(0x66));assert_eq!(v.io(0x3b5,true,0).unwrap(),Some(0x42));
        v.io(0x3d4,false,14).unwrap();assert_eq!(v.io(0x3d4,true,0).unwrap(),Some(0xff));
        v.io(0x3b5,false,0x43).unwrap();v.io(0x3c2,false,0x67).unwrap();assert_eq!(v.io(0x3d5,true,0).unwrap(),Some(0x43));
        v.io(0x3c2,false,0).unwrap();assert_eq!(v.misc_output,0);
    }
    #[test]fn locked_timing_and_unimplemented_mode_changes(){let mut v=Vga::default();write(&mut v,0,0);assert_eq!(v.regs[0],0x5f);write(&mut v,17,0x0e);v.io(0x3d4,false,0).unwrap();v.io(0x3d5,false,0).unwrap();assert_eq!(v.regs[0],0);}    #[test]
    fn cga_port_write_does_not_change_ega_vga_graphics_layout(){
        // Windows 95 Setup probes/writes legacy CGA port 3D8h in mode
        // 12h. This must not change its 640x480 planar memory mapping.
        for mode in [0x0du8,0x10,0x11,0x12,0x13]{
            let mut v=Vga::default();
            v.display.mode=mode;
            v.graphics_registers(u32::from(mode));
            v.bios_cga_mode(u32::from(mode));
            let original=v.clone();
            assert_eq!(v.io(0x3d8,false,0xff),Ok(Some(0)),"mode {mode:02x}");
            assert_eq!(v,original,"the CGA write must not touch VGA state in mode {mode:02x}");
            assert_eq!(v.io(0x3d8,false,0x00),Ok(Some(0)));
            assert_eq!(v,original);
        }
    }

    #[test]
    fn booted_vga_ignores_legacy_mode_latch_during_register_mode_transitions(){
        for mode in [0u8,1,2,3,7,0x11,0x12,0xff]{
            let mut v=Vga::default();
            v.free=true;
            v.display.mode=mode;
            for mono in [false,true]{
                if mono{v.select_mono();}else{v.select_color();}
                let before=v.clone();
                for value in [0xff,0x00,0x21,0x09]{
                    assert_eq!(v.io(0x3d8,false,value),Ok(Some(0)));
                    assert_eq!(v,before,"mode {mode:02x}, mono {mono}, value {value:02x}");
                }
            }
        }
        // The separate explicit CGA graphics compatibility profile still
        // rejects an unimplemented pixel-layout change before any mutation.
        for mode in [4u8,5,6]{
            let mut v=Vga::default();v.free=true;v.display.mode=mode;
            v.bios_cga_mode(u32::from(mode));
            let before=v.clone();
            assert!(v.io(0x3d8,false,0xff).is_err());
            assert_eq!(v,before);
        }
    }

    #[test]
    fn cga_mode_layout_change_still_refuses_in_cga_compatible_mode(){
        let mut v=Vga::default();
        for mode in [3u8,4,5,6]{
            v.display.mode=mode;
            v.bios_cga_mode(u32::from(mode));
            let before=v.clone();
            assert!(v.io(0x3d8,false,0xff).unwrap_err().contains("layout change"),"mode {mode:02x}");
            assert_eq!(v,before,"reject before mutation");
        }
    }

    #[test]
    fn cga_mode_control_io_toggles_video_and_blink_and_rejects_layout_change(){
        let mut v=Vga::default();
        assert_eq!(v.cga_mode(),0x29);
        assert_eq!(v.attr[16]&8,8);
        v.io(0x3d8,false,0x21).unwrap();
        assert_eq!(v.cga_mode(),0x21);
        assert_eq!(v.attr[16]&8,8);
        v.io(0x3d8,false,0x09).unwrap();
        assert_eq!(v.cga_mode(),0x09);
        assert_eq!(v.attr[16]&8,0);
        v.io(0x3d8,false,0x01).unwrap();
        assert_eq!(v.cga_mode(),0x01);
        assert_eq!(v.attr[16]&8,0);
        v.io(0x3d8,false,0x29).unwrap();
        assert_eq!(v.cga_mode(),0x29);
        assert_eq!(v.attr[16]&8,8);
    }
}

