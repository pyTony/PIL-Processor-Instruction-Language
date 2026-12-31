//! Sound Blaster 16-compatible DSP (4.05), CT1745 mixer, and 8237 DMA channels 1 & 5.
//!
//! All guest-device state stays here. The host's PCM player consumes bounded
//! blocks separately; lack of an audio device never changes guest IRQ results.
//! Timing uses PIT clocks supplied by the DOS executor, or a deterministic
//! synthetic step when the host clock is disabled.
use std::collections::VecDeque;
use super::Ram;
#[cfg(test)]
use super::MemWidth;
use super::ports::{pic::Pair,PIT_HZ};

const BASE:u16=0x220;
const MAX_QUEUED_BLOCKS:usize=8;
const MAX_DSP_REPLY:usize=64;
const TRACE_LIMIT:usize=256;
const COPYRIGHT:&[u8]=b"COPYRIGHT (C) CREATIVE TECHNOLOGY LTD, 1992.\0";

#[derive(Clone,Debug)]
struct TraceEvent{kind:&'static str,port:u16,value:u32,first_tick:u64,last_tick:u64,count:u64}
// Diagnostic history of actual master PIC port accesses, independent of
// the DSP event ring. Keep the last setup writes before the first sound
// interrupt and the first accesses while that interrupt is pending.
const PIC_SETUP_LIMIT:usize=32;
const PIC_PROBE_LIMIT:usize=64;
#[derive(Clone,Debug)]
struct PicAccess{port:u16,input:bool,value:u8,cs:u16,eip:u32,eflags:u32}
impl PicAccess{
    fn json(&self)->String{
        format!(r#"["{}",{},{},"{:04X}:{:08X}",{}]"#,
            if self.input{"in"}else{"out"},self.port,self.value,
            self.cs,self.eip,self.eflags)
    }
}
#[derive(Clone,Debug)]
struct ProbeRead{
    port:u16,cs:u16,eip:u32,eflags:u32,regs:[u32;8],start:u32,code:Vec<u8>,
}
impl ProbeRead{
    fn json(&self)->String{
        let code=self.code.iter().map(|b|format!("{b:02X}")).collect::<Vec<_>>().join(" ");
        format!(r#"{{"port":{},"cs":{},"eip":{},"eflags":{},"registers":{:?},"code_start":{},"code":"{}"}}"#,
            self.port,self.cs,self.eip,self.eflags,self.regs,self.start,code)
    }
}
#[derive(Clone,Debug,Default)]
struct AudioTrace{
    total:u64,first:Vec<TraceEvent>,last:VecDeque<TraceEvent>,first_closed:bool,
    pic_setup:VecDeque<PicAccess>,pic_at_first_irq:Option<VecDeque<PicAccess>>,
    pic_during_first_irq:Vec<PicAccess>,pic_during_total:u64,pic_probe_done:bool,
    probe_reads:Vec<ProbeRead>,
}
impl AudioTrace{
    fn push(&mut self,kind:&'static str,port:u16,value:u32,now:u64){
        self.total+=1;
        let e=TraceEvent{kind,port,value,first_tick:now,last_tick:now,count:1};
        // Compress polling loops without losing command/response ordering.
        let extend=|last:&mut TraceEvent|{
            if (last.kind,last.port,last.value)==(kind,port,value){
                last.count+=1;last.last_tick=now;true
            }else{false}
        };
        if !self.first_closed&&!self.first.last_mut().is_some_and(extend){
            if self.first.len()<TRACE_LIMIT{self.first.push(e.clone());}
            else{self.first_closed=true;}
        }
        if !self.last.back_mut().is_some_and(extend){
            if self.last.len()==TRACE_LIMIT{self.last.pop_front();}
            self.last.push_back(e);
        }
    }
}

#[derive(Clone,Debug)]
struct Dma1{
    base:u16,count:u16,addr:u16,left:u16,page:u8,
    flip:bool,mode:u8,masked:bool,terminal:bool,
}
impl Default for Dma1{
    fn default()->Self{Self{base:0,count:0,addr:0,left:0,page:0,flip:false,mode:0,masked:true,terminal:false}}
}
impl Dma1{
    /// Only channel 1 is consumed by the DSP. Other DMA channels still use
    /// the pre-existing open-bus/no-op policy in dos_ports.rs.
    fn io(&mut self,port:u16,input:bool,value:u8)->Option<u8>{
        let result=match (port,input){
            (0x02,true)=>{
                let byte=if self.flip{(self.addr>>8)as u8}else{self.addr as u8};
                self.flip=!self.flip;byte
            },
            (0x03,true)=>{
                let byte=if self.flip{(self.left>>8)as u8}else{self.left as u8};
                self.flip=!self.flip;byte
            },
            (0x02,false)=>{
                self.base=if self.flip{self.base&0x00ff|u16::from(value)<<8}else{self.base&0xff00|u16::from(value)};
                self.addr=self.base;self.flip=!self.flip;0
            },
            (0x03,false)=>{
                self.count=if self.flip{self.count&0x00ff|u16::from(value)<<8}else{self.count&0xff00|u16::from(value)};
                self.left=self.count;self.terminal=false;self.flip=!self.flip;0
            },
            (0x83,true)=>self.page,
            (0x83,false)=>{self.page=value;0},
            (0x08,true)=>{let result=if self.terminal{2}else{0};self.terminal=false;result},
            (0x0a,false)=>{if value&3==1{self.masked=value&4!=0;}0},
            (0x0b,false)=>{if value&3==1{self.mode=value;}0},
            (0x0c,false)=>{self.flip=false;0},
            (0x0d,false)=>{*self=Self::default();0},
            (0x0e,false)=>{self.masked=false;0},
            (0x0f,false)=>{self.masked=value&2!=0;0},
            (0x0f,true)=>if self.masked{0x0f}else{0x0d},
            _=>return None,
        };
        Some(result)
    }
    fn validate_mode(&self)->Result<(),String>{
        if self.mode&3!=1||self.mode>>2&3!=2{
            return Err(format!("Sound Blaster requires DMA channel 1 memory-to-device mode (got {:02X}h)",self.mode));
        }
        Ok(())
    }
    fn take(&mut self,ram:&Ram,wanted:usize)->Result<Vec<u8>,String>{
        if self.masked||wanted==0{return Ok(Vec::new());}
        self.validate_mode()?;
        let mut bytes=Vec::with_capacity(wanted);
        while bytes.len()<wanted{
            let size=(wanted-bytes.len()).min(usize::from(self.left)+1);
            for offset in 0..size{
                // The 8237 increments the 16-bit address *inside* the page; a
                // transfer wrapping at FFFFh cannot carry into the next page.
                let at=(u32::from(self.page)<<16)|u32::from(self.addr.wrapping_add(offset as u16));
                // ISA DMA addresses RAM on the physical bus, not through the
                // active application's or VMM's CPU page directory.
                bytes.push(ram.load_physical_byte(at)
                    .map_err(|e|format!("Sound Blaster DMA read {at:06X}h: {e:?}"))?);
            }
            self.addr=self.addr.wrapping_add(size as u16);
            if size==usize::from(self.left)+1{
                self.terminal=true;
                if self.mode&0x10!=0{self.addr=self.base;self.left=self.count;}
                else{self.left=0xffff;self.masked=true;break;}
            }else{self.left-=size as u16;}
        }
        Ok(bytes)
    }
}

#[derive(Clone,Debug)]
struct Dma5{
    base:u16,count:u16,addr:u16,left:u16,page:u8,
    flip:bool,mode:u8,masked:bool,terminal:bool,
}
impl Default for Dma5{
    fn default()->Self{Self{base:0,count:0,addr:0,left:0,page:0,flip:false,mode:0,masked:true,terminal:false}}
}
impl Dma5{
    /// Secondary 8237 channel 5 (AT 16-bit word DMA). Other channels keep their
    /// register behavior in secondary_dma.rs while sharing the byte flip-flop.
    fn io(&mut self,port:u16,input:bool,value:u8)->Option<u8>{
        let result=match (port,input){
            (0xc4,true)=>{
                let byte=if self.flip{(self.addr>>8)as u8}else{self.addr as u8};
                self.flip=!self.flip;byte
            },
            (0xc6,true)=>{
                let byte=if self.flip{(self.left>>8)as u8}else{self.left as u8};
                self.flip=!self.flip;byte
            },
            (0xc4,false)=>{
                self.base=if self.flip{self.base&0x00ff|u16::from(value)<<8}else{self.base&0xff00|u16::from(value)};
                self.addr=self.base;self.flip=!self.flip;0
            },
            (0xc6,false)=>{
                self.count=if self.flip{self.count&0x00ff|u16::from(value)<<8}else{self.count&0xff00|u16::from(value)};
                self.left=self.count;self.terminal=false;self.flip=!self.flip;0
            },
            (0xc0|0xc2|0xc8|0xca|0xcc|0xce,_)=>{
                self.flip=!self.flip;return None;
            },
            (0x8b,true)=>self.page,
            (0x8b,false)=>{self.page=value;0},
            (0xd0,true)=>{let result=if self.terminal{2}else{0};self.terminal=false;result},
            (0xd4,false)=>{if value&3==1{self.masked=value&4!=0;}0},
            (0xd6,false)=>{if value&3==1{self.mode=value;}0},
            (0xd8,false)=>{self.flip=false;0},
            (0xda,false)=>{let page=self.page;*self=Self::default();self.page=page;0},
            (0xdc,false)=>{self.masked=false;0},
            (0xde,false)=>{self.masked=value&2!=0;0},
            (0xde,true)=>if self.masked{0x0f}else{0x0d},
            _=>return None,
        };
        Some(result)
    }
    fn validate_mode(&self)->Result<(),String>{
        if self.mode&3!=1||self.mode>>2&3!=2{
            return Err(format!("Sound Blaster requires DMA channel 5 memory-to-device mode (got {:02X}h)",self.mode));
        }
        Ok(())
    }
    fn take(&mut self,ram:&Ram,wanted_words:usize)->Result<Vec<u8>,String>{
        if self.masked||wanted_words==0{return Ok(Vec::new());}
        self.validate_mode()?;
        let mut bytes=Vec::with_capacity(wanted_words*2);
        let mut got_words=0usize;
        while got_words<wanted_words{
            let words=(wanted_words-got_words).min(usize::from(self.left)+1);
            for offset in 0..words{
                // AT 16-bit DMA shifts the word address left by 1 inside a 128 KiB
                // page aligned by page bits 7..1; bit 0 of page 8Bh is ignored.
                let at=(u32::from(self.page&0xfe)<<16)|(u32::from(self.addr.wrapping_add(offset as u16))<<1);
                bytes.push(ram.load_physical_byte(at)
                    .map_err(|e|format!("Sound Blaster DMA5 read {at:06X}h: {e:?}"))?);
                bytes.push(ram.load_physical_byte(at+1)
                    .map_err(|e|format!("Sound Blaster DMA5 read {:06X}h: {e:?}",at+1))?);
            }
            got_words+=words;
            self.addr=self.addr.wrapping_add(words as u16);
            if words==usize::from(self.left)+1{
                self.terminal=true;
                if self.mode&0x10!=0{self.addr=self.base;self.left=self.count;}
                else{self.left=0xffff;self.masked=true;break;}
            }else{self.left-=words as u16;}
        }
        Ok(bytes)
    }
}

/// CT1745 stereo mixer state (SB16 native 30h..47h and SB Pro 04h..2Eh aliases).
#[derive(Clone,Debug,PartialEq,Eq)]
struct Mixer{
    master:[u8;2],
    voice:[u8;2],
    midi:[u8;2],
    cd:[u8;2],
    line:[u8;2],
    mic:u8,
    pc_speaker:u8,
    output_switches:u8,
    input_switches:[u8;2],
    input_gain:[u8;2],
    output_gain:[u8;2],
    mic_agc:u8,
    treble:[u8;2],
    bass:[u8;2],
    sbpro_input:u8,
    sbpro_output:u8,
}
impl Default for Mixer{
    fn default()->Self{Self{
        master:[0xf8,0xf8],
        voice:[0xf8,0xf8],
        midi:[0xf8,0xf8],
        cd:[0,0],
        line:[0,0],
        mic:0,
        pc_speaker:0,
        output_switches:0x1f,
        input_switches:[0x15,0x0b],
        input_gain:[0,0],
        output_gain:[0,0],
        mic_agc:0,
        treble:[0x80,0x80],
        bass:[0x80,0x80],
        sbpro_input:0,
        sbpro_output:0x11,
    }}
}
impl Mixer{
    fn pack_compat(pair:[u8;2])->u8{(pair[0]&0xf0)|(pair[1]>>4)}
    fn unpack_compat(value:u8)->[u8;2]{
        let map=|n:u8|if n==0{0}else{(n<<4)|0x08};
        [map(value>>4),map(value&0x0f)]
    }
    fn sbpro_stereo(&self)->bool{self.sbpro_output&0x02!=0}
    fn read(&self,index:u8)->u8{
        match index{
            0x04=>Self::pack_compat(self.voice),
            0x0a=>self.mic>>5,
            0x0c=>self.sbpro_input,
            0x0e=>self.sbpro_output,
            0x22=>Self::pack_compat(self.master),
            0x26=>Self::pack_compat(self.midi),
            0x28=>Self::pack_compat(self.cd),
            0x2e=>Self::pack_compat(self.line),
            0x30=>self.master[0],
            0x31=>self.master[1],
            0x32=>self.voice[0],
            0x33=>self.voice[1],
            0x34=>self.midi[0],
            0x35=>self.midi[1],
            0x36=>self.cd[0],
            0x37=>self.cd[1],
            0x38=>self.line[0],
            0x39=>self.line[1],
            0x3a=>self.mic,
            0x3b=>self.pc_speaker,
            0x3c=>self.output_switches,
            0x3d=>self.input_switches[0],
            0x3e=>self.input_switches[1],
            0x3f=>self.input_gain[0],
            0x40=>self.input_gain[1],
            0x41=>self.output_gain[0],
            0x42=>self.output_gain[1],
            0x43=>self.mic_agc,
            0x44=>self.treble[0],
            0x45=>self.treble[1],
            0x46=>self.bass[0],
            0x47=>self.bass[1],
            _=>0,
        }
    }
    fn write(&mut self,index:u8,value:u8){
        match index{
            0x00=>*self=Self::default(),
            0x04=>self.voice=Self::unpack_compat(value),
            0x0a=>self.mic=(value&0x07)<<5,
            0x0c=>self.sbpro_input=value,
            0x0e=>self.sbpro_output=value,
            0x22=>self.master=Self::unpack_compat(value),
            0x26=>self.midi=Self::unpack_compat(value),
            0x28=>self.cd=Self::unpack_compat(value),
            0x2e=>self.line=Self::unpack_compat(value),
            0x30=>self.master[0]=value&0xf8,
            0x31=>self.master[1]=value&0xf8,
            0x32=>self.voice[0]=value&0xf8,
            0x33=>self.voice[1]=value&0xf8,
            0x34=>self.midi[0]=value&0xf8,
            0x35=>self.midi[1]=value&0xf8,
            0x36=>self.cd[0]=value&0xf8,
            0x37=>self.cd[1]=value&0xf8,
            0x38=>self.line[0]=value&0xf8,
            0x39=>self.line[1]=value&0xf8,
            0x3a=>self.mic=value&0xf8,
            0x3b=>self.pc_speaker=value&0xc0,
            0x3c=>self.output_switches=value&0x1f,
            0x3d=>self.input_switches[0]=value&0x7f,
            0x3e=>self.input_switches[1]=value&0x7f,
            0x3f=>self.input_gain[0]=value&0xc0,
            0x40=>self.input_gain[1]=value&0xc0,
            0x41=>self.output_gain[0]=value&0xc0,
            0x42=>self.output_gain[1]=value&0xc0,
            0x43=>self.mic_agc=value&0x01,
            0x44=>self.treble[0]=value&0xf0,
            0x45=>self.treble[1]=value&0xf0,
            0x46=>self.bass[0]=value&0xf0,
            0x47=>self.bass[1]=value&0xf0,
            _=>{},
        }
    }
    fn scale_pair(sample:i16,a:[u8;2],b:[u8;2])->i16{
        let sa=i64::from(a[0]>>3)+i64::from(a[1]>>3);
        let sb=i64::from(b[0]>>3)+i64::from(b[1]>>3);
        if sa==62&&sb==62{return sample;}
        ((i64::from(sample)*sa*sb)/(62*62)).clamp(-32768,32767) as i16
    }
}

#[derive(Clone,Debug)]
struct Playback{
    deadline:u64,remaining:Option<u64>,auto:bool,
    /// A DSP block armed while its DMA channel is masked. No transfer or
    /// completion clock exists until the controller accepts the request.
    waiting_dma:bool,
    is_16bit:bool,stereo:bool,signed:bool,samples:usize,legacy:bool,is_silence:bool,
}
/// State of an optional Sound Blaster 16 digital audio card with CT1745 mixer and OPL2 FM synthesis.
#[derive(Clone,Debug)]
pub struct SoundBlaster{
    dma:Dma1,dma5:Dma5,reset_high:bool,reply:VecDeque<u8>,
    pending:Option<(u8,Vec<u8>,usize)>,
    speaker_on:bool,rate:u32,input_rate:u32,block_length:u16,
    mixer_index:u8,mixer:Mixer,irq:u8,hdma_enabled:bool,
    irq8_pending:bool,irq16_pending:bool,test_byte:u8,
    playback:Option<Playback>,pcm:VecDeque<(u32,Vec<i16>)>,now:u64,
    opl:super::opl2::Opl2,
    trace:Option<AudioTrace>,
}
impl Default for SoundBlaster{
    fn default()->Self{Self{
        dma:Dma1::default(),dma5:Dma5::default(),reset_high:false,reply:VecDeque::new(),pending:None,
        speaker_on:false,rate:11_025,input_rate:11_025,block_length:0,
        mixer_index:0,mixer:Mixer::default(),irq:5,hdma_enabled:true,
        irq8_pending:false,irq16_pending:false,test_byte:0,
        playback:None,pcm:VecDeque::new(),now:0,
        opl:super::opl2::Opl2::default(),trace:None,
    }}
}
impl SoundBlaster{
    pub(crate) fn save_state<W:std::io::Write>(&self,w:&mut pil_cpu::savestate::Writer<W>)->Result<(),String>{
        let d1=&self.dma;
        w.write_u16(d1.base)?;w.write_u16(d1.count)?;w.write_u16(d1.addr)?;w.write_u16(d1.left)?;
        w.write_u8(d1.page)?;w.write_bool(d1.flip)?;w.write_u8(d1.mode)?;w.write_bool(d1.masked)?;w.write_bool(d1.terminal)?;
        let d5=&self.dma5;
        w.write_u16(d5.base)?;w.write_u16(d5.count)?;w.write_u16(d5.addr)?;w.write_u16(d5.left)?;
        w.write_u8(d5.page)?;w.write_bool(d5.flip)?;w.write_u8(d5.mode)?;w.write_bool(d5.masked)?;w.write_bool(d5.terminal)?;
        w.write_bool(self.reset_high)?;
        w.write_u32(self.reply.len() as u32)?;
        for &b in &self.reply{w.write_u8(b)?;}
        match &self.pending{
            None=>w.write_bool(false)?,
            Some((cmd,args,need))=>{w.write_bool(true)?;w.write_u8(*cmd)?;w.write_bytes(args)?;w.write_u64(*need as u64)?;}
        }
        w.write_bool(self.speaker_on)?;w.write_u32(self.rate)?;w.write_u32(self.input_rate)?;
        w.write_u16(self.block_length)?;w.write_u8(self.mixer_index)?;
        let m=&self.mixer;
        w.write_raw(&m.master)?;w.write_raw(&m.voice)?;w.write_raw(&m.midi)?;w.write_raw(&m.cd)?;w.write_raw(&m.line)?;
        w.write_u8(m.mic)?;w.write_u8(m.pc_speaker)?;w.write_u8(m.output_switches)?;
        w.write_raw(&m.input_switches)?;w.write_raw(&m.input_gain)?;w.write_raw(&m.output_gain)?;
        w.write_u8(m.mic_agc)?;w.write_raw(&m.treble)?;w.write_raw(&m.bass)?;
        w.write_u8(m.sbpro_input)?;w.write_u8(m.sbpro_output)?;
        w.write_u8(self.irq)?;w.write_bool(self.hdma_enabled)?;
        w.write_bool(self.irq8_pending)?;w.write_bool(self.irq16_pending)?;w.write_u8(self.test_byte)?;
        match &self.playback{
            None=>w.write_bool(false)?,
            Some(pb)=>{
                w.write_bool(true)?;
                w.write_u64(pb.deadline)?;w.write_opt_u64(pb.remaining)?;w.write_bool(pb.auto)?;
                w.write_bool(pb.waiting_dma)?;w.write_bool(pb.is_16bit)?;w.write_bool(pb.stereo)?;
                w.write_bool(pb.signed)?;w.write_u64(pb.samples as u64)?;w.write_bool(pb.legacy)?;w.write_bool(pb.is_silence)?;
            }
        }
        w.write_u64(self.now)?;
        self.opl.save_state(w)
    }
    pub(crate) fn load_state<R:std::io::Read>(r:&mut pil_cpu::savestate::Reader<R>)->Result<Self,String>{
        let dma=Dma1{base:r.read_u16()?,count:r.read_u16()?,addr:r.read_u16()?,left:r.read_u16()?,page:r.read_u8()?,flip:r.read_bool()?,mode:r.read_u8()?,masked:r.read_bool()?,terminal:r.read_bool()?};
        let dma5=Dma5{base:r.read_u16()?,count:r.read_u16()?,addr:r.read_u16()?,left:r.read_u16()?,page:r.read_u8()?,flip:r.read_bool()?,mode:r.read_u8()?,masked:r.read_bool()?,terminal:r.read_bool()?};
        let reset_high=r.read_bool()?;
        let n_rep=r.read_u32()? as usize;
        if n_rep>4096{return Err("SB reply queue too large in save-state".into());}
        let mut reply=VecDeque::with_capacity(n_rep);
        for _ in 0..n_rep{reply.push_back(r.read_u8()?);}
        let pending=if r.read_bool()?{
            let cmd=r.read_u8()?;let args=r.read_bytes(1024)?;let need=usize::try_from(r.read_u64()?).map_err(|_|"SB pending len overflow")?;
            Some((cmd,args,need))
        }else{None};
        let speaker_on=r.read_bool()?;let rate=r.read_u32()?;let input_rate=r.read_u32()?;
        let block_length=r.read_u16()?;let mixer_index=r.read_u8()?;
        let mut master=[0;2];let mut voice=[0;2];let mut midi=[0;2];let mut cd=[0;2];let mut line=[0;2];
        r.read_raw(&mut master)?;r.read_raw(&mut voice)?;r.read_raw(&mut midi)?;r.read_raw(&mut cd)?;r.read_raw(&mut line)?;
        let mic=r.read_u8()?;let pc_speaker=r.read_u8()?;let output_switches=r.read_u8()?;
        let mut input_switches=[0;2];let mut input_gain=[0;2];let mut output_gain=[0;2];
        r.read_raw(&mut input_switches)?;r.read_raw(&mut input_gain)?;r.read_raw(&mut output_gain)?;
        let mic_agc=r.read_u8()?;let mut treble=[0;2];let mut bass=[0;2];
        r.read_raw(&mut treble)?;r.read_raw(&mut bass)?;
        let sbpro_input=r.read_u8()?;let sbpro_output=r.read_u8()?;
        let mixer=Mixer{master,voice,midi,cd,line,mic,pc_speaker,output_switches,input_switches,input_gain,output_gain,mic_agc,treble,bass,sbpro_input,sbpro_output};
        let irq=r.read_u8()?;let hdma_enabled=r.read_bool()?;
        let irq8_pending=r.read_bool()?;let irq16_pending=r.read_bool()?;let test_byte=r.read_u8()?;
        let playback=if r.read_bool()?{
            Some(Playback{
                deadline:r.read_u64()?,remaining:r.read_opt_u64()?,auto:r.read_bool()?,
                waiting_dma:r.read_bool()?,is_16bit:r.read_bool()?,stereo:r.read_bool()?,
                signed:r.read_bool()?,samples:usize::try_from(r.read_u64()?).map_err(|_|"SB samples overflow")?,
                legacy:r.read_bool()?,is_silence:r.read_bool()?,
            })
        }else{None};
        let now=r.read_u64()?;
        let opl=super::opl2::Opl2::load_state(r)?;
        Ok(Self{dma,dma5,reset_high,reply,pending,speaker_on,rate,input_rate,block_length,mixer_index,mixer,irq,hdma_enabled,irq8_pending,irq16_pending,test_byte,playback,pcm:VecDeque::new(),now,opl,trace:None})
    }
    pub fn enable_trace(&mut self){if self.trace.is_none(){self.trace=Some(AudioTrace::default());}}
    pub fn disable_trace(&mut self){self.trace=None;}
    fn record(&mut self,kind:&'static str,port:u16,value:u32){
        if let Some(t)=self.trace.as_mut(){t.push(kind,port,value,self.now);}
    }
    /// Observe actual PIC byte I/O without changing the PIC or CPU.
    /// Before the first audio IRQ keep recent mask/initialization writes;
    /// after assertion keep the first accesses until DSP acknowledgement.
    pub fn trace_pic_access(&mut self,port:u16,input:bool,value:u8,context:(u16,u32,u32)){
        let pending=self.pending_irq();
        let Some(t)=self.trace.as_mut()else{return;};
        if !matches!(port,0x20|0x21|0xa0|0xa1){return;}
        let (cs,eip,eflags)=context;
        let e=PicAccess{port,input,value,cs,eip,eflags};
        if t.pic_at_first_irq.is_none(){
            if !input&&(port==0x21||port==0xa1||value&0x18!=0){
                if t.pic_setup.len()==PIC_SETUP_LIMIT{t.pic_setup.pop_front();}
                t.pic_setup.push_back(e);
            }
        }else if !t.pic_probe_done&&pending{
            t.pic_during_total+=1;
            if t.pic_during_first_irq.len()<PIC_PROBE_LIMIT{t.pic_during_first_irq.push(e);}
        }
    }
    /// Capture at most four command-port read sites during the first probe.
    pub fn wants_probe_read(&self,port:u16)->bool{
        matches!(port,0x20|0xa0)&&self.pending_irq()&&self.trace.as_ref().is_some_and(|t|
            t.pic_at_first_irq.is_some()&&!t.pic_probe_done&&t.probe_reads.len()<4)
    }
    pub fn trace_probe_read(&mut self,port:u16,context:(u16,u32,u32),regs:[u32;8],start:u32,code:Vec<u8>){
        if !self.wants_probe_read(port){return;}
        let (cs,eip,eflags)=context;
        if let Some(t)=self.trace.as_mut(){
            t.probe_reads.push(ProbeRead{port,cs,eip,eflags,regs,start,code});
        }
    }
    fn finish_pic_probe(&mut self){
        if let Some(t)=self.trace.as_mut(){
            if t.pic_at_first_irq.is_some(){t.pic_probe_done=true;}
        }
    }
    /// Preserve opt-in diagnostic history across a guest hardware reboot,
    /// while resetting every guest-visible device register and clock.
    pub fn reset_hardware(&mut self){
        self.record("reset",0,0);
        self.finish_pic_probe();
        let trace=self.trace.take();
        *self=Self::default();self.trace=trace;
    }
    pub fn trace_json(&self)->String{
        let Some(t)=self.trace.as_ref()else{return "null".into();};
        let list=|v:&mut dyn Iterator<Item=&TraceEvent>|v.map(|e|
            format!(r#"["{}",{},{},{},{},{}]"#,e.kind,e.port,e.value,e.first_tick,e.last_tick,e.count)
        ).collect::<Vec<_>>().join(",");
        let pic_before=t.pic_at_first_irq.as_ref().map(|q|
            q.iter().map(PicAccess::json).collect::<Vec<_>>().join(",")).unwrap_or_default();
        let pic_during=t.pic_during_first_irq.iter().map(PicAccess::json).collect::<Vec<_>>().join(",");
        let probe_reads=t.probe_reads.iter().map(ProbeRead::json).collect::<Vec<_>>().join(",");
        format!(r#"{{"total":{},"irq":{},"irq_pending":{},"rate":{},"speaker_on":{},"dma":{{"address":{},"count":{},"left":{},"mode":{},"masked":{},"terminal":{}}},"first_irq_pic_before":[{}],"first_irq_pic_during":[{}],"first_irq_pic_during_total":{},"first_irq_probe_reads":[{}],"first":[{}],"last":[{}]}}"#,
            t.total,self.irq,self.pending_irq(),self.rate,self.speaker_on,
            (u32::from(self.dma.page)<<16)|u32::from(self.dma.addr),self.dma.count,self.dma.left,self.dma.mode,self.dma.masked,self.dma.terminal,
            pic_before,pic_during,t.pic_during_total,probe_reads,
            list(&mut t.first.iter()),list(&mut t.last.iter()))
    }
    fn answer(&mut self,value:u8){
        if self.reply.len()==MAX_DSP_REPLY{self.reply.pop_front();}
        self.reply.push_back(value);
    }
    // Pack the master PIC's diagnostic tuple as four little-endian bytes:
    // vector base, interrupt mask, request register, in-service register.
    fn trace_pic(&mut self,kind:&'static str,pic:&Pair){
        if self.trace.is_none(){return;}
        let (base,mask,irr,isr)=pic.diagnostic()[0];
        self.record(kind,0x20,u32::from_le_bytes([base,mask,irr,isr]));
    }
    pub fn trace_irq_delivery(&mut self,irq:u8,vector:u8,pic:&Pair){
        self.record("irq_delivered",u16::from(irq),u32::from(vector));
        self.trace_pic("pic_delivered",pic);
    }
    fn raise_irq(&mut self,is_16bit:bool,pic:&mut Pair){
        let already=self.pending_irq();
        if is_16bit{self.irq16_pending=true;}else{self.irq8_pending=true;}
        if !already{
            pic.raise_soundblaster(self.irq);
            if let Some(t)=self.trace.as_mut(){
                if t.pic_at_first_irq.is_none(){t.pic_at_first_irq=Some(std::mem::take(&mut t.pic_setup));}
            }
            self.record("irq",0,u32::from(self.irq));
            self.trace_pic("pic_raised",pic);
        }
    }
    fn queue_pcm(&mut self,samples:Vec<i16>,rate:u32,force:bool){
        if (!force&&!self.speaker_on)||samples.is_empty(){return;}
        if self.pcm.len()==MAX_QUEUED_BLOCKS{self.pcm.pop_front();}
        let scaled=samples.into_iter()
            .map(|s|Mixer::scale_pair(s,self.mixer.master,self.mixer.voice))
            .collect();
        self.pcm.push_back((rate,scaled));
    }
    fn queue(&mut self,bytes:&[u8]){
        let samples=bytes.iter().map(|&b|(i16::from(b)-128)<<8).collect();
        self.queue_pcm(samples,self.rate,false);
    }
    /// Audio blocks already prepared for the host; removing them does not
    /// change DSP timing, DMA state, or the PIC.
    pub fn take_pcm(&mut self)->Vec<(u32,Vec<i16>)>{self.pcm.drain(..).collect()}
    fn arm_dma(&mut self,samples:usize,auto:bool,is_16bit:bool,stereo:bool,signed:bool,legacy:bool,at:u64)->Result<(),String>{
        let use_dma5=is_16bit&&self.hdma_enabled;
        let masked=if use_dma5{self.dma5.masked}else{self.dma.masked};
        if masked{
            // Windows can start the DSP before unmasking the ISA channel.
            // Preserve the request rather than dropping the whole block.
            self.playback=Some(Playback{deadline:at,remaining:None,auto,waiting_dma:true,
                is_16bit,stereo,signed,samples,legacy,is_silence:false});
            return Ok(());
        }
        if use_dma5{self.dma5.validate_mode()?;}else{self.dma.validate_mode()?;}
        let duration=self.block_duration(samples,stereo,legacy);
        self.playback=Some(Playback{
            deadline:at.saturating_add(duration),remaining:None,auto,waiting_dma:false,
            is_16bit,stereo,signed,samples,legacy,is_silence:false,
        });
        Ok(())
    }
    fn transfer_dma(&mut self,ram:&Ram,samples:usize,is_16bit:bool,stereo:bool,signed:bool,legacy:bool)->Result<bool,String>{
        let use_dma5=is_16bit&&self.hdma_enabled;
        self.record("dma_request",if use_dma5{5}else{1},samples as u32);
        let bytes=if use_dma5{
            self.dma5.take(ram,samples)?
        }else{
            self.dma.take(ram,if is_16bit{samples*2}else{samples})?
        };
        self.record("dma_bytes",if use_dma5{5}else{1},bytes.len() as u32);
        if bytes.is_empty(){return Ok(false);}
        let mut decoded:Vec<i16>=if is_16bit{
            bytes.chunks_exact(2).map(|c|{
                let raw=u16::from_le_bytes([c[0],c[1]]);
                if signed{raw as i16}else{(raw^0x8000) as i16}
            }).collect()
        }else{
            bytes.iter().map(|&b|{
                if signed{(i16::from(b as i8))<<8}else{(i16::from(b)-128)<<8}
            }).collect()
        };
        if stereo{
            decoded=decoded.chunks(2).map(|c|match c{
                [l,r]=>((i32::from(*l)+i32::from(*r))/2) as i16,
                [s]=>*s,
                _=>0,
            }).collect();
        }
        let frame_rate=if legacy&&stereo{(self.rate/2).max(4_000)}else{self.rate};
        self.queue_pcm(decoded,frame_rate,!legacy);
        Ok(true)
    }

    pub fn dma_active(&self)->bool{
        self.playback.is_some()
    }

    /// Audio blocks already prepared for the host; removing them does not
    /// change DSP timing, DMA state, or the PIC.
    pub fn take_opl(&mut self)->(u32,Vec<i16>){
        let samples=self.opl.take_samples().into_iter()
            .map(|s|Mixer::scale_pair(s,self.mixer.master,self.mixer.midi))
            .collect();
        (super::opl2::OPL_RATE, samples)
    }

    fn block_duration(&self,samples:usize,stereo:bool,legacy:bool)->u64{
        let frame_rate=if legacy&&stereo{(self.rate/2).max(4_000)}else{self.rate};
        let frames=if stereo{(samples/2).max(1)}else{samples.max(1)};
        ((frames as u64)*u64::from(PIT_HZ)/u64::from(frame_rate)).max(1)
    }

    /// Poll completion and make a *single edge* of IRQ5/IRQ7 for each
    /// completed DMA block. Automatic initialization reuses the DMA base
    /// and count, but never queues unbounded audio when a frontend stalls.
    pub fn tick(&mut self,clock:Option<u64>,ram:&Ram,pic:&mut Pair)->Result<(),String>{
        self.now=match clock{Some(t)=>self.now.max(t),None=>self.now.saturating_add(1024)};
        self.opl.tick(self.now);
        let Some(play)=self.playback.as_ref() else{return Ok(())};
        if play.remaining.is_some(){return Ok(());}
        if play.waiting_dma{
            let masked=if play.is_16bit&&self.hdma_enabled{self.dma5.masked}else{self.dma.masked};
            if masked{return Ok(());}
            let play=self.playback.take().unwrap();
            // The block starts now, not at the earlier masked command.
            self.arm_dma(play.samples,play.auto,play.is_16bit,play.stereo,play.signed,play.legacy,self.now)?;
            return Ok(());
        }
        if play.deadline>self.now{return Ok(());}
        let irq_was_pending=self.pending_irq();
        let play=self.playback.take().unwrap();
        if !play.is_silence&&!irq_was_pending{
            let transferred=self.transfer_dma(ram,play.samples,play.is_16bit,play.stereo,play.signed,play.legacy)?;
            if !transferred{
                // DMA was masked before completion; preserve auto-init wait without a bogus IRQ.
                if play.auto{
                    self.playback=Some(Playback{
                        deadline:self.now,remaining:None,auto:true,waiting_dma:true,
                        is_16bit:play.is_16bit,stereo:play.stereo,signed:play.signed,
                        samples:play.samples,legacy:play.legacy,is_silence:false,
                    });
                }
                return Ok(());
            }
        }
        self.raise_irq(play.is_16bit,pic);
        if play.auto&&!play.is_silence{
            let next_samples=if play.legacy{usize::from(self.block_length)+1}else{play.samples};
            let duration=self.block_duration(next_samples,play.stereo,play.legacy);
            let next_at=if irq_was_pending||self.now>=play.deadline.saturating_add(duration){self.now}else{play.deadline};
            self.arm_dma(next_samples,true,play.is_16bit,play.stereo,play.signed,play.legacy,next_at)?;
        }
        Ok(())
    }
    fn execute(&mut self,command:u8,args:&[u8],_ram:&Ram,pic:&mut Pair)->Result<(),String>{
        match command{
            // ASP/CSP probes when no ASP chip is fitted. The Windows 95
            // SB16 driver sends 05h,00h,00h followed by the status query 03h.
            // Report idle status (as in 86Box), not a DSP reset or an IRQ.
            0x03=>self.answer(0x00),
            0x04|0x05|0x0e=>{},
            // 08h/03h requests the optional chip's version. FFh denotes
            // absence (DOSBox-X's non-ASP profile); do not advertise a CSP.
            0x08 if args[0]==0x03=>self.answer(0xff),
            // DSP 4.xx register readback: 05h (83h) and 09h (F8h) return the standard
            // SB16 DSP 4.05 hardware values; other absent ASP registers return 00h.
            0x0f=>self.answer(match args[0]{0x05=>0x83,0x09=>0xf8,_=>0x00}),
            0x10=>self.queue(args),
            0x14=>{
                let len=usize::from(u16::from_le_bytes([args[0],args[1]]))+1;
                self.arm_dma(len,false,false,false,false,true,self.now)?;
            },
            0x1c|0x90=>{
                let stereo=self.mixer.sbpro_stereo();
                self.arm_dma(usize::from(self.block_length)+1,true,false,stereo,false,true,self.now)?;
            },
            0x91=>{
                let stereo=self.mixer.sbpro_stereo();
                self.arm_dma(usize::from(self.block_length)+1,false,false,stereo,false,true,self.now)?;
            },
            0x20=>self.answer(0x80), // silent/unconnected ADC
            // MIDI Write Poll (1 data byte): external MIDI OUT is unconnected,
            // so consume the byte without queueing a DSP reply or raising an IRQ.
            0x38=>{},
            0x40=>{
                self.rate=(1_000_000/(256-u32::from(args[0]))).clamp(4_000,44_100);
            },
            0x41=>{
                let rate=u16::from_be_bytes([args[0],args[1]]);
                self.rate=u32::from(rate).clamp(4_000,44_100);
            },
            0x42=>{
                let rate=u16::from_be_bytes([args[0],args[1]]);
                self.input_rate=u32::from(rate).clamp(4_000,44_100);
            },
            0x45=>{if let Some(play)=self.playback.as_mut(){if !play.is_16bit{play.auto=true;}}},
            0x47=>{if let Some(play)=self.playback.as_mut(){if play.is_16bit{play.auto=true;}}},
            0x48=>self.block_length=u16::from_le_bytes([args[0],args[1]]),
            0x80=>{ // programmed silence, an IRQ after the requested interval
                let len=u64::from(u16::from_le_bytes([args[0],args[1]]))+1;
                self.playback=Some(Playback{
                    deadline:self.now+len*u64::from(PIT_HZ)/u64::from(self.rate),
                    remaining:None,auto:false,waiting_dma:false,is_16bit:false,stereo:false,
                    signed:false,samples:len as usize,legacy:true,is_silence:true,
                });
            },
            0xb0|0xb2|0xb4|0xb6|0xc0|0xc2|0xc4|0xc6=>{
                let is_16bit=command<0xc0;
                let auto=command&4!=0;
                let mode=args[0];
                let stereo=mode&0x20!=0;
                let signed=mode&0x10!=0;
                let samples=usize::from(u16::from_le_bytes([args[1],args[2]]))+1;
                self.arm_dma(samples,auto,is_16bit,stereo,signed,false,self.now)?;
            },
            0xb8|0xba|0xbc|0xbe|0xc8|0xca|0xcc|0xce=>{
                return Err(format!("Sound Blaster DSP ADC/recording command {command:02X}h is not modelled"));
            },
            0xd0=>{if let Some(play)=self.playback.as_mut(){if !play.is_16bit{play.remaining=Some(play.deadline.saturating_sub(self.now));}}},
            0xd1=>self.speaker_on=true,
            0xd3=>self.speaker_on=false,
            0xd4=>{if let Some(play)=self.playback.as_mut(){if !play.is_16bit{if let Some(left)=play.remaining.take(){play.deadline=self.now.saturating_add(left);}}}},
            0xd5=>{if let Some(play)=self.playback.as_mut(){if play.is_16bit{play.remaining=Some(play.deadline.saturating_sub(self.now));}}},
            0xd6=>{if let Some(play)=self.playback.as_mut(){if play.is_16bit{if let Some(left)=play.remaining.take(){play.deadline=self.now.saturating_add(left);}}}},
            0xd8=>self.answer(if self.speaker_on{0xff}else{0x00}),
            0xd9=>{if let Some(play)=self.playback.as_mut(){if play.is_16bit{play.auto=false;}}},
            0xda=>{if let Some(play)=self.playback.as_mut(){if !play.is_16bit{play.auto=false;}}},
            0xe0=>self.answer(!args[0]),
            0xe1=>{self.answer(4);self.answer(5);}, // Sound Blaster 16 DSP 4.05
            0xe3=>{for &b in COPYRIGHT{self.answer(b);}},
            0xe4=>self.test_byte=args[0],
            0xe7=>{}, // ESS AudioDrive identification probe; SB16 does not answer
            0xe8=>self.answer(self.test_byte),
            0xf2=>self.raise_irq(false,pic),
            0xf3=>self.raise_irq(true,pic),
            // Undocumented SB DSP status query returning 00h.
            0xf8=>self.answer(0x00),
            // SB16 DSP 4.xx internal test/RAM readback (matches QEMU/DOSBox/86Box).
            0xf9=>self.answer(match args[0]{0x0e=>0xff,0x0f=>0x07,0x37=>0x38,_=>0x00}),
            // Jazz16 board revision probe. SB16 DSP 4.05 has no reply and
            // does not expect the two RAM-write arguments used by Jazz16.
            0xfa=>{},
            _=>return Err(format!("Sound Blaster DSP command {command:02X}h is not modelled")),
        }
        Ok(())
    }
    fn command(&mut self,value:u8,ram:&Ram,pic:&mut Pair)->Result<(),String>{
        if let Some((_,args,required))=self.pending.as_mut(){
            args.push(value);
            if args.len()==*required{
                let (cmd,args,_)=self.pending.take().unwrap();
                self.execute(cmd,&args,ram,pic)?;
            }
            return Ok(());
        }
        let required=match value{
            0x04|0x08|0x0f|0x10|0x38|0x40|0xe0|0xe4|0xf9=>1,
            0x05|0x0e|0x14|0x41|0x42|0x48|0x80=>2,
            0xb0|0xb2|0xb4|0xb6|0xb8|0xba|0xbc|0xbe|
            0xc0|0xc2|0xc4|0xc6|0xc8|0xca|0xcc|0xce=>3,
            _=>0,
        };
        if required==0{self.execute(value,&[],ram,pic)}
        else{self.pending=Some((value,Vec::new(),required));Ok(())}
    }
    /// Byte I/O to DMA channels 1 & 5 and SB16 at 220h..22Fh. None means another
    /// port owns the access. Even unsupported DSP commands stop explicitly,
    /// instead of pretending the hardware accepted an operation.
    pub fn io(&mut self,port:u16,input:bool,value:u8,ram:&Ram,pic:&mut Pair)->Result<Option<u8>,String>{
        // Record writes before their effects (including rejected commands),
        // reads after the actual reply. Only calls routed to this device
        // enter this wrapper; do not log unrelated/unhandled I/O.
        if self.trace.is_none(){return self.io_inner(port,input,value,ram,pic);}
        let owned=matches!((port,input),
            (0x02|0x03|0x83,_)|(0x08,true)|(0x0a..=0x0f,false)|(0x0f,true)|
            (0x8b|0xc4|0xc6,_)|(0xd0|0xde,true)|(0xd4|0xd6|0xd8|0xda|0xdc|0xde,false)|
            (0x220..=0x22f|0x388|0x389,_));
        if owned&&!input{self.record("out",port,u32::from(value));}
        let result=self.io_inner(port,input,value,ram,pic);
        match &result{
            Ok(Some(v)) if input=>self.record("in",port,u32::from(*v)),
            Err(_)=>self.record("error",port,u32::from(value)),
            _=>{},
        }
        result
    }
    fn io_inner(&mut self,port:u16,input:bool,value:u8,ram:&Ram,pic:&mut Pair)->Result<Option<u8>,String>{
        if let Some(result)=self.dma.io(port,input,value){return Ok(Some(result));}
        if let Some(result)=self.dma5.io(port,input,value){return Ok(Some(result));}
        if matches!(port,0x388|0x389){
            let result=match(port,input){
                (0x388,true)=>self.opl.read_status(self.now),
                (0x388,false)=>{self.opl.write_index(value);0},
                (0x389,true)=>0xff,
                (0x389,false)=>{self.opl.write_data(value,self.now);0},
                _=>unreachable!(),
            };
            return Ok(Some(result));
        }
        if !(BASE..=BASE+15).contains(&port){return Ok(None);}
        let result=match(port-BASE,input){
            // SB16 FM bank 0 at 220h/221h and 228h/229h share OPL2 state with 388h/389h;
            // bank 1 at 222h/223h reports idle status without OPL3 extended voices.
            (0x00|0x08,true)=>self.opl.read_status(self.now),
            (0x00|0x08,false)=>{self.opl.write_index(value);0},
            (0x01|0x09,true)=>0xff,
            (0x01|0x09,false)=>{self.opl.write_data(value,self.now);0},
            (0x02,true)=>0x00,
            (0x02,false)=>0,
            (0x03,true)=>0xff,
            (0x03,false)=>0,
            (0x04,true)=>self.mixer_index,
            (0x04,false)=>{self.mixer_index=value;0},
            (0x05,true)=>match self.mixer_index{
                0x80=>if self.irq==5{0x02}else{0x04},
                0x81=>if self.hdma_enabled{0x22}else{0x02},
                0x82=>0x20|if self.irq8_pending{0x01}else{0}|if self.irq16_pending{0x02}else{0},
                idx=>self.mixer.read(idx),
            },
            (0x05,false)=>{
                match self.mixer_index{
                    0x80=>{
                        self.irq=match value&0x0f{
                            0x02=>5,
                            0x04=>7,
                            _=>return Err(format!("Sound Blaster IRQ mixer mask {value:02X}h is not supported (IRQ5/7 only)")),
                        };
                    },
                    0x81=>{
                        self.hdma_enabled=match value&0xeb{
                            0x22=>true,
                            0x02=>false,
                            _=>return Err(format!("Sound Blaster DMA mixer mask {value:02X}h is not supported (DMA1/5 only)")),
                        };
                    },
                    0x82=>{},
                    idx=>self.mixer.write(idx,value),
                }
                0
            },
            (0x06,true)=>0xff,
            (0x06,false)=>{
                if value&1!=0{self.reset_high=true;}
                else if self.reset_high{
                    self.reset_high=false;self.reply.clear();self.pending=None;
                    self.playback=None;
                    self.irq8_pending=false;self.irq16_pending=false;
                    self.speaker_on=false;
                    self.answer(0xaa);
                }
                0
            },
            (0x0a,true)=>self.reply.pop_front().unwrap_or(0xff),
            // 22Ah is the DSP's read-only data latch. An ISA OUT to
            // that address is not a DSP command and must not consume replies.
            (0x0a,false)=>0,
            (0x0c,true)=>0, // DSP write buffer is ready
            (0x0c,false)=>{self.command(value,ram,pic)?;0},
            (0x0e,true)=>{
                // Reading 22Eh acknowledges the 8-bit DSP interrupt latch.
                if self.irq8_pending{
                    self.irq8_pending=false;
                    self.trace_pic("pic_dsp_ack",pic);
                    if !self.pending_irq(){self.finish_pic_probe();}
                }
                // Bit 7 is the documented data-ready flag. The other
                // bits keep the observed Creative DSP status readback,
                // 2Ah (AAh when data is ready).
                0x2a|if self.reply.is_empty(){0}else{0x80}
            },
            (0x0f,true)=>{
                // Reading 22Fh acknowledges the 16-bit DSP interrupt latch.
                if self.irq16_pending{
                    self.irq16_pending=false;
                    self.trace_pic("pic_dsp_ack",pic);
                    if !self.pending_irq(){self.finish_pic_probe();}
                }
                0
            },
            (0x0e|0x0f,false)=>0,
            // Undecoded ports in 220h..22Fh float high on read and ignore writes.
            (0x07|0x0b|0x0d,true)=>0xff,
            (0x07|0x0b|0x0d,false)=>0,
            _=>return Err(format!("Sound Blaster port {port:03X}h {} is not modelled",if input{"read"}else{"write"})),
        };
        Ok(Some(result))
    }
    pub fn irq(&self)->u8{self.irq}
    pub fn pending_irq(&self)->bool{self.irq8_pending||self.irq16_pending}
}

#[cfg(test)]
mod tests{
    use super::*;
    fn write(sb:&mut SoundBlaster,pic:&mut Pair,ram:&Ram,port:u16,value:u8){
        sb.io(port,false,value,ram,pic).unwrap();
    }
    fn read(sb:&mut SoundBlaster,pic:&mut Pair,ram:&Ram,port:u16)->u8{
        sb.io(port,true,0,ram,pic).unwrap().unwrap()
    }
    #[test]
    fn opl2_timer_detection_and_tone_generation(){
        let ram=Ram::new(1024);let mut sb=SoundBlaster::default();let mut pic=Pair::default();
        // Standard AdLib detection on 388h/389h
        write(&mut sb,&mut pic,&ram,0x388,0x04);write(&mut sb,&mut pic,&ram,0x389,0x60);
        write(&mut sb,&mut pic,&ram,0x388,0x04);write(&mut sb,&mut pic,&ram,0x389,0x80);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x388)&0xe0,0x00);
        write(&mut sb,&mut pic,&ram,0x388,0x02);write(&mut sb,&mut pic,&ram,0x389,0xff);
        write(&mut sb,&mut pic,&ram,0x388,0x04);write(&mut sb,&mut pic,&ram,0x389,0x21);
        sb.tick(Some(200),&ram,&mut pic).unwrap();
        // Both 388h and SB alias 228h report IRQ + Timer 1 (0xC0)
        assert_eq!(read(&mut sb,&mut pic,&ram,0x388)&0xe0,0xc0);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x228)&0xe0,0xc0);
        // Key-on channel 0 and verify non-zero FM samples are generated
        for (r,v) in [(0x20,0x01),(0x40,0x10),(0x60,0xf0),(0x80,0x77),(0x23,0x01),(0x43,0x00),(0x63,0xf0),(0x83,0x77),(0xa0,0x44),(0xb0,0x32)]{
            write(&mut sb,&mut pic,&ram,0x388,r);write(&mut sb,&mut pic,&ram,0x389,v);
        }
        sb.tick(Some(50_000),&ram,&mut pic).unwrap();
        let (rate,samples)=sb.take_opl();
        assert_eq!(rate,22_050);
        assert!(samples.iter().any(|&s|s!=0));
    }
    fn setup(sb:&mut SoundBlaster,pic:&mut Pair,ram:&Ram,count:u16,address:u16,page:u8,mode:u8){
        write(sb,pic,ram,0x0c,0);
        write(sb,pic,ram,0x02,address as u8);
        write(sb,pic,ram,0x02,(address>>8)as u8);
        write(sb,pic,ram,0x03,count as u8);
        write(sb,pic,ram,0x03,(count>>8)as u8);
        write(sb,pic,ram,0x83,page);
        write(sb,pic,ram,0x0b,mode);
        write(sb,pic,ram,0x0a,1);
    }
    #[test]fn diagnostic_trace_is_opt_in_bounded_and_survives_reboot(){
        let(mut sb,mut pic,ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1024));
        write(&mut sb,&mut pic,&ram,0x226,1);
        assert_eq!(sb.trace_json(),"null");
        sb.enable_trace();
        write(&mut sb,&mut pic,&ram,0x226,0);
        for _ in 0..1000{assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0xaa);}
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0xaa);
        write(&mut sb,&mut pic,&ram,0x22c,0xf2);
        let j=sb.trace_json();
        assert!(j.contains(r#"["in",558,170,0,0,1000]"#),"{j}");
        assert!(j.contains(r#"["irq",0,5,0,0,1]"#),"{j}");
        for n in 0..600{write(&mut sb,&mut pic,&ram,0x224,(n%2)as u8);}
        let t=sb.trace.as_ref().unwrap();
        assert_eq!(t.first.len(),TRACE_LIMIT);assert_eq!(t.last.len(),TRACE_LIMIT);
        sb.reset_hardware();
        assert!(!sb.pending_irq());assert!(sb.trace_json().contains(r#"["reset",0,0,0,0,1]"#));
        sb.disable_trace();assert_eq!(sb.trace_json(),"null");
    }
    #[test]fn win95_sb16_optional_asp_status_probe_does_not_stop_or_raise_irq(){
        let(mut sb,mut pic,ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        write(&mut sb,&mut pic,&ram,0x226,1);
        write(&mut sb,&mut pic,&ram,0x226,0);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0xaa);
        // Exact codec-parameter/status sequence from the Windows 95 trace.
        for value in [0x05,0,0]{write(&mut sb,&mut pic,&ram,0x22c,value);}
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        write(&mut sb,&mut pic,&ram,0x22c,0x03);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0xaa);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        write(&mut sb,&mut pic,&ram,0x22c,0x08);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a,"wait for subcommand");
        write(&mut sb,&mut pic,&ram,0x22c,0x03);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0xaa);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0xff,"optional chip absent");
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        assert!(!sb.pending_irq());
        assert!(sb.playback.is_none());
        assert!(sb.pcm.is_empty());
        write(&mut sb,&mut pic,&ram,0x22c,0xe1);
        assert_eq!((read(&mut sb,&mut pic,&ram,0x22a),read(&mut sb,&mut pic,&ram,0x22a)),(4,5));
        assert!(sb.io(0x22c,false,0x08,&ram,&mut pic).is_ok());
        assert!(sb.io(0x22c,false,0x99,&ram,&mut pic).is_err(),"unknown ASP subcommands remain explicit");
    }
    #[test]fn reset_version_and_dsp_reply_status(){
        let(mut sb,mut pic,ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        write(&mut sb,&mut pic,&ram,0x226,1);write(&mut sb,&mut pic,&ram,0x226,0);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0xaa);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0xaa);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        write(&mut sb,&mut pic,&ram,0x22c,0xe1);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),4);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),5);
        write(&mut sb,&mut pic,&ram,0x22c,0xe0);write(&mut sb,&mut pic,&ram,0x22c,0x55);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0xaa);
        write(&mut sb,&mut pic,&ram,0x22c,0xd1);write(&mut sb,&mut pic,&ram,0x22c,0xd8);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0xff);
        // ESS AudioDrive probe (E7h): SB16 leaves the reply buffer empty.
        write(&mut sb,&mut pic,&ram,0x22c,0xe7);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        write(&mut sb,&mut pic,&ram,0x22c,0xe1);
        assert_eq!((read(&mut sb,&mut pic,&ram,0x22a),read(&mut sb,&mut pic,&ram,0x22a)),(4,5));
    }
    #[test]fn masked_software_irq_probe_preserves_full_status_byte(){
        let(mut sb,mut pic,ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1024));
        // A hardware probe can test the request register without CPU
        // delivery. Its subsequent byte read must preserve the board's
        // full status value, not just bit 7.
        pic.write(0x21,0x20).unwrap();
        pic.write(0x20,0x0a).unwrap();
        assert_eq!(pic.read(0x20),0);
        write(&mut sb,&mut pic,&ram,0x22c,0xf2);
        assert!(sb.pending_irq());
        assert_eq!(pic.read(0x20),0x20);
        assert!(!pic.soundblaster_ready(5));
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        assert!(!sb.pending_irq());
        assert_eq!(pic.read(0x20),0x20);
        assert!(!pic.soundblaster_ready(5));
        // A reply still sets bit 7; reading status never consumes it.
        write(&mut sb,&mut pic,&ram,0x22c,0xe1);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0xaa);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),4);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0xaa);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),5);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
    }
    #[test]fn dsp_fa_probe_preserves_replies_and_irq_and_can_still_be_an_argument(){
        let(mut sb,mut pic,ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1024));
        write(&mut sb,&mut pic,&ram,0x22c,0xfa);
        assert!(!sb.pending_irq());
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        // FAh as the argument of E0h must be complemented and queued.
        for value in [0xe0,0xfa,0xf2]{write(&mut sb,&mut pic,&ram,0x22c,value);}
        assert!(sb.pending_irq());
        let before=pic.clone();
        write(&mut sb,&mut pic,&ram,0x22c,0xfa);
        assert!(sb.pending_irq());
        assert_eq!(pic,before);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0x05);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        assert!(sb.io(0x22c,false,0xff,&ram,&mut pic).is_err());
    }
    #[test]fn prince_of_persia_write_to_dsp_read_port_is_ignored(){
        let(mut sb,mut pic,ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        write(&mut sb,&mut pic,&ram,0x226,1);
        write(&mut sb,&mut pic,&ram,0x226,0);
        // Prince writes 22Ah during startup; it is read-only, not a command
        // register. A queued DSP reset acknowledgement must survive.
        write(&mut sb,&mut pic,&ram,0x22a,0x55);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0xaa);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0xaa);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        // Subsequent genuine DSP commands at 22Ch still work.
        write(&mut sb,&mut pic,&ram,0x22c,0xe1);
        write(&mut sb,&mut pic,&ram,0x22a,0xff);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),4);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),5);
    }
    #[test]fn win95_sb16_dma_command_before_unmask_is_not_lost(){
        let(mut sb,mut pic,ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<24));
        // Observed Windows order: mask DMA1, address FF0000h, count 0ABFh,
        // mode 59h, DSP 41h 56h 22h and C6h 00h 5Fh 05h, then unmask.
        for (port,value) in [(0x0a,5),(0x0c,0),(2,0),(2,0),(0x83,0xff),
            (0x0c,0),(3,0xbf),(3,0x0a),(0x0b,0x59)]{
            write(&mut sb,&mut pic,&ram,port,value);
        }
        for b in [0x41,0x56,0x22,0xc6,0,0x5f,5]{write(&mut sb,&mut pic,&ram,0x22c,b);}
        assert!(sb.playback.as_ref().unwrap().waiting_dma);
        sb.tick(Some(100_000),&ram,&mut pic).unwrap();
        assert_eq!(sb.dma.left,2751);
        assert!(sb.take_pcm().is_empty());
        assert!(!sb.pending_irq());
        write(&mut sb,&mut pic,&ram,0x0a,1);
        sb.tick(Some(100_001),&ram,&mut pic).unwrap();
        assert_eq!(sb.dma.left,2751);
        assert!(!sb.playback.as_ref().unwrap().waiting_dma);
        assert!(sb.take_pcm().is_empty());
        let block_ticks=1376*u64::from(PIT_HZ)/22050;
        let deadline=100_001+block_ticks;
        sb.tick(Some(deadline-1),&ram,&mut pic).unwrap();
        assert!(!sb.pending_irq());
        assert_eq!(sb.dma.left,2751);
        sb.tick(Some(deadline),&ram,&mut pic).unwrap();
        assert!(sb.pending_irq());
        assert!(!sb.dma.terminal);
        assert_eq!(sb.dma.left,1375);
        assert_eq!(sb.take_pcm()[0].1.len(),1376);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        sb.tick(Some(deadline+block_ticks),&ram,&mut pic).unwrap();
        assert!(sb.pending_irq());
        assert!(sb.dma.terminal);
        assert_eq!(sb.dma.left,2751);
        assert_eq!(sb.take_pcm()[0].1.len(),1376);
    }
    #[test]fn masked_dma5_wait_respects_pause_and_reset(){
        let(mut sb,mut pic,ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        setup5(&mut sb,&mut pic,&ram,1,0x1000,0,0x49);
        write(&mut sb,&mut pic,&ram,0xd4,5);
        for b in [0xb0,0x10,1,0]{write(&mut sb,&mut pic,&ram,0x22c,b);}
        assert!(sb.playback.as_ref().unwrap().waiting_dma);
        write(&mut sb,&mut pic,&ram,0x22c,0xd5);
        write(&mut sb,&mut pic,&ram,0xd4,1);
        sb.tick(Some(1000),&ram,&mut pic).unwrap();
        assert!(sb.take_pcm().is_empty());
        assert!(!sb.pending_irq());
        write(&mut sb,&mut pic,&ram,0x22c,0xd6);
        sb.tick(Some(1001),&ram,&mut pic).unwrap();
        assert!(!sb.playback.as_ref().unwrap().waiting_dma);
        assert!(sb.take_pcm().is_empty());
        assert!(!sb.pending_irq());
        let deadline=sb.playback.as_ref().unwrap().deadline;
        sb.tick(Some(deadline),&ram,&mut pic).unwrap();
        assert_eq!(sb.take_pcm()[0].1.len(),2);
        assert!(sb.pending_irq());
        write(&mut sb,&mut pic,&ram,0x226,1);
        write(&mut sb,&mut pic,&ram,0x226,0);
        sb.tick(Some(10000),&ram,&mut pic).unwrap();
        assert!(sb.playback.is_none());
        assert!(!sb.pending_irq());
    }
    #[test]fn dma_wraps_within_page_and_irq_waits_for_completion(){
        let(mut sb,mut pic,mut ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        ram.store(0x1ffff,MemWidth::Byte,0).unwrap();
        ram.store(0x10000,MemWidth::Byte,255).unwrap();
        setup(&mut sb,&mut pic,&ram,1,0xffff,1,0x49);
        write(&mut sb,&mut pic,&ram,0x22c,0xd1);
        write(&mut sb,&mut pic,&ram,0x22c,0x14);
        write(&mut sb,&mut pic,&ram,0x22c,1);
        write(&mut sb,&mut pic,&ram,0x22c,0);
        assert!(sb.take_pcm().is_empty());
        assert!(!sb.pending_irq());
        sb.tick(Some(100),&ram,&mut pic).unwrap();
        assert!(sb.take_pcm().is_empty());
        assert!(!sb.pending_irq());
        sb.tick(Some(1000),&ram,&mut pic).unwrap();
        assert_eq!(sb.take_pcm(),vec![(11_025,vec![-32768,32512])]);
        assert!(sb.pending_irq());
        assert!(pic.soundblaster_ready(5));
        pic.acknowledge_soundblaster(5);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        assert!(!sb.pending_irq());
    }
    #[test]fn dma_reads_physical_samples_in_a_paged_guest(){
        let(mut sb,mut pic,mut ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
        ram.store(0x200c,MemWidth::Dword,0x5007).unwrap();
        ram.store(0x3fff,MemWidth::Byte,0x00).unwrap();
        ram.store(0x4000,MemWidth::Byte,0xff).unwrap();
        ram.store(0x5fff,MemWidth::Byte,0x80).unwrap();
        setup(&mut sb,&mut pic,&ram,1,0x3fff,0,0x49);
        ram.set_paging(Some(pil_cpu::memory::Paging{directory:0x1000,user:true,wp:true}));
        assert_eq!(ram.load(0x3fff,MemWidth::Byte).unwrap(),0x80);
        for value in [0xd1,0x14,1,0]{write(&mut sb,&mut pic,&ram,0x22c,value);}
        assert!(sb.take_pcm().is_empty());
        assert!(ram.tlb_contains(0x3fff));
        assert_eq!(ram.load(0x3fff,MemWidth::Byte).unwrap(),0x80);
        assert!(ram.load(0x4000,MemWidth::Byte).unwrap_err().page.is_some());
        assert!(!sb.pending_irq());
        sb.tick(Some(1000),&ram,&mut pic).unwrap();
        assert_eq!(sb.take_pcm(),vec![(11_025,vec![-32768,32512])]);
        assert!(sb.pending_irq());
        assert!(pic.soundblaster_ready(5));
    }
    #[test]fn automatic_dma_reloads_and_pause_defers_irq(){
        let(mut sb,mut pic,mut ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        ram.store(0x2000,MemWidth::Byte,0x80).unwrap();
        setup(&mut sb,&mut pic,&ram,0,0x2000,0,0x59);
        write(&mut sb,&mut pic,&ram,0x22c,0x48);
        write(&mut sb,&mut pic,&ram,0x22c,0);
        write(&mut sb,&mut pic,&ram,0x22c,0);
        write(&mut sb,&mut pic,&ram,0x22c,0xd1);
        write(&mut sb,&mut pic,&ram,0x22c,0x1c);
        write(&mut sb,&mut pic,&ram,0x22c,0xd0);
        sb.tick(Some(2000),&ram,&mut pic).unwrap();assert!(!sb.pending_irq());
        write(&mut sb,&mut pic,&ram,0x22c,0xd4);
        sb.tick(Some(3000),&ram,&mut pic).unwrap();assert!(sb.pending_irq());
        assert!(!sb.take_pcm().is_empty());
        write(&mut sb,&mut pic,&ram,0x22c,0xda);
        sb.tick(Some(4000),&ram,&mut pic).unwrap();
        assert!(sb.playback.is_none());
        // SB 2.01 high-speed auto-init (90h) and single-cycle (91h) use the 48h block length.
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        write(&mut sb,&mut pic,&ram,0x22c,0x90);
        assert!(sb.take_pcm().is_empty());
        sb.tick(Some(6000),&ram,&mut pic).unwrap();assert!(sb.pending_irq());
        assert!(!sb.take_pcm().is_empty());
        assert!(sb.playback.is_some());
        write(&mut sb,&mut pic,&ram,0x226,1);write(&mut sb,&mut pic,&ram,0x226,0);
        assert!(sb.playback.is_none());
        write(&mut sb,&mut pic,&ram,0x22c,0xd1);
        write(&mut sb,&mut pic,&ram,0x22c,0x48);write(&mut sb,&mut pic,&ram,0x22c,0);write(&mut sb,&mut pic,&ram,0x22c,0);
        write(&mut sb,&mut pic,&ram,0x22c,0x91);
        assert!(sb.take_pcm().is_empty());
        sb.tick(Some(8000),&ram,&mut pic).unwrap();
        assert!(!sb.take_pcm().is_empty());
        assert!(sb.playback.is_none());
    }
    #[test]fn clockless_dma_completion_advances_once_per_poll(){
        let(mut sb,mut pic,ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        setup(&mut sb,&mut pic,&ram,15,0x2000,0,0x49);
        // 16 samples at 4000 Hz take about 4772 PIT ticks.
        for value in [0x40,6,0xd1,0x14,15,0]{write(&mut sb,&mut pic,&ram,0x22c,value);}
        assert_eq!(sb.rate,4000);
        let deadline=16*u64::from(PIT_HZ)/4000;
        assert_eq!(sb.playback.as_ref().unwrap().deadline,deadline);
        for n in 1..=4{
            sb.tick(None,&ram,&mut pic).unwrap();
            assert_eq!(sb.now,n*1024);
            assert!(!sb.pending_irq());
        }
        sb.tick(None,&ram,&mut pic).unwrap();
        assert_eq!(sb.now,5120);
        assert!(sb.pending_irq());
        assert!(pic.soundblaster_ready(5));
        assert!(sb.playback.is_none());
    }
    #[test]fn absolute_audio_clock_does_not_double_advance_or_run_backwards(){
        let(mut sb,mut pic,ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1024));
        for (clock,expected) in [(Some(100),100),(Some(100),100),(Some(50),100),(None,1124),(Some(2000),2000)]{
            sb.tick(clock,&ram,&mut pic).unwrap();
            assert_eq!(sb.now,expected);
        }
    }
    #[test]fn dsp_midi_write_poll_consumes_one_byte_without_reply_or_irq(){
        let(mut sb,mut pic,ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1024));
        let before=pic.clone();
        // 38h takes 1 MIDI byte: FFh (invalid as a command) and E1h (version command)
        // must be consumed as MIDI data without queueing a reply or raising an IRQ.
        for data in [0xffu8,0xe1]{
            write(&mut sb,&mut pic,&ram,0x22c,0x38);
            write(&mut sb,&mut pic,&ram,0x22c,data);
            assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
            assert!(!sb.pending_irq());
            assert_eq!(pic,before);
        }
        // Subsequent DSP commands still work normally.
        write(&mut sb,&mut pic,&ram,0x22c,0xe1);
        assert_eq!((read(&mut sb,&mut pic,&ram,0x22a),read(&mut sb,&mut pic,&ram,0x22a)),(4,5));
        // 38h as the argument to E0h is treated as ordinary data.
        write(&mut sb,&mut pic,&ram,0x22c,0xe0);
        write(&mut sb,&mut pic,&ram,0x22c,0x38);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),!0x38u8);
        // Resetting the DSP while waiting for the 38h data byte clears pending state.
        write(&mut sb,&mut pic,&ram,0x22c,0x38);
        write(&mut sb,&mut pic,&ram,0x226,1);
        write(&mut sb,&mut pic,&ram,0x226,0);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0xaa);
        write(&mut sb,&mut pic,&ram,0x22c,0xe1);
        assert_eq!((read(&mut sb,&mut pic,&ram,0x22a),read(&mut sb,&mut pic,&ram,0x22a)),(4,5));
        // Unmodelled MIDI commands and FFh in command position still error explicitly.
        assert!(sb.io(0x22c,false,0x30,&ram,&mut pic).is_err());
        assert!(sb.io(0x22c,false,0x34,&ram,&mut pic).is_err());
        assert!(sb.io(0x22c,false,0xff,&ram,&mut pic).is_err());
    }
    fn setup5(sb:&mut SoundBlaster,pic:&mut Pair,ram:&Ram,count:u16,address:u16,page:u8,mode:u8){
        write(sb,pic,ram,0xd8,0);
        write(sb,pic,ram,0xc4,address as u8);
        write(sb,pic,ram,0xc4,(address>>8)as u8);
        write(sb,pic,ram,0xc6,count as u8);
        write(sb,pic,ram,0xc6,(count>>8)as u8);
        write(sb,pic,ram,0x8b,page);
        write(sb,pic,ram,0xd6,mode);
        write(sb,pic,ram,0xd4,1);
    }
    #[test]fn ct1745_mixer_registers_reset_aliasing_and_volume_scaling(){
        let(mut sb,mut pic,ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1024));
        let mix_read=|sb:&mut SoundBlaster,pic:&mut Pair,idx:u8|->u8{
            write(sb,pic,&ram,0x224,idx);
            assert_eq!(read(sb,pic,&ram,0x224),idx);
            read(sb,pic,&ram,0x225)
        };
        let mix_write=|sb:&mut SoundBlaster,pic:&mut Pair,idx:u8,val:u8|{
            write(sb,pic,&ram,0x224,idx);
            write(sb,pic,&ram,0x225,val);
        };
        // Default CT1745 reset values and hardware config registers.
        for (idx,want) in [
            (0x30,0xf8),(0x31,0xf8),(0x32,0xf8),(0x33,0xf8),(0x34,0xf8),(0x35,0xf8),
            (0x36,0x00),(0x37,0x00),(0x38,0x00),(0x39,0x00),(0x3a,0x00),(0x3b,0x00),
            (0x3c,0x1f),(0x3d,0x15),(0x3e,0x0b),(0x3f,0x00),(0x40,0x00),
            (0x41,0x00),(0x42,0x00),(0x43,0x00),(0x44,0x80),(0x45,0x80),(0x46,0x80),(0x47,0x80),
            (0x80,0x02),(0x81,0x22),(0x82,0x20),
        ]{
            assert_eq!(mix_read(&mut sb,&mut pic,idx),want,"reg {idx:02X}h");
        }
        // Reserved bits are masked on write.
        mix_write(&mut sb,&mut pic,0x30,0xff);assert_eq!(mix_read(&mut sb,&mut pic,0x30),0xf8);
        mix_write(&mut sb,&mut pic,0x3b,0xff);assert_eq!(mix_read(&mut sb,&mut pic,0x3b),0xc0);
        mix_write(&mut sb,&mut pic,0x3c,0xff);assert_eq!(mix_read(&mut sb,&mut pic,0x3c),0x1f);
        mix_write(&mut sb,&mut pic,0x3d,0xff);assert_eq!(mix_read(&mut sb,&mut pic,0x3d),0x7f);
        mix_write(&mut sb,&mut pic,0x43,0xff);assert_eq!(mix_read(&mut sb,&mut pic,0x43),0x01);
        mix_write(&mut sb,&mut pic,0x44,0xaf);assert_eq!(mix_read(&mut sb,&mut pic,0x44),0xa0);
        // SB Pro compatibility aliases sync with CT1745 stereo registers.
        mix_write(&mut sb,&mut pic,0x22,0x84);
        assert_eq!((mix_read(&mut sb,&mut pic,0x30),mix_read(&mut sb,&mut pic,0x31)),(0x88,0x48));
        assert_eq!(mix_read(&mut sb,&mut pic,0x22),0x84);
        mix_write(&mut sb,&mut pic,0x04,0x0f);
        assert_eq!((mix_read(&mut sb,&mut pic,0x32),mix_read(&mut sb,&mut pic,0x33)),(0x00,0xf8));
        assert_eq!(mix_read(&mut sb,&mut pic,0x04),0x0f);
        mix_write(&mut sb,&mut pic,0x26,0x6a);
        assert_eq!((mix_read(&mut sb,&mut pic,0x34),mix_read(&mut sb,&mut pic,0x35)),(0x68,0xa8));
        mix_write(&mut sb,&mut pic,0x0a,0x05);
        assert_eq!(mix_read(&mut sb,&mut pic,0x3a),0xa0);
        // IRQ and DMA config registers 80h/81h validate masks and survive mixer reset (00h).
        mix_write(&mut sb,&mut pic,0x80,0x04);assert_eq!(sb.irq(),7);assert_eq!(mix_read(&mut sb,&mut pic,0x80),0x04);
        mix_write(&mut sb,&mut pic,0x81,0x02);assert!(!sb.hdma_enabled);assert_eq!(mix_read(&mut sb,&mut pic,0x81),0x02);
        write(&mut sb,&mut pic,&ram,0x224,0x80);assert!(sb.io(0x225,false,0x01,&ram,&mut pic).is_err());
        write(&mut sb,&mut pic,&ram,0x224,0x81);assert!(sb.io(0x225,false,0x40,&ram,&mut pic).is_err());
        mix_write(&mut sb,&mut pic,0x00,0x00);
        assert_eq!(mix_read(&mut sb,&mut pic,0x30),0xf8);
        assert_eq!(mix_read(&mut sb,&mut pic,0x32),0xf8);
        assert_eq!(mix_read(&mut sb,&mut pic,0x80),0x04);
        assert_eq!(mix_read(&mut sb,&mut pic,0x81),0x02);
        // Volume scaling scales PCM (Master * Voice) and OPL2 FM (Master * MIDI).
        mix_write(&mut sb,&mut pic,0x30,0x80);mix_write(&mut sb,&mut pic,0x31,0x80);
        write(&mut sb,&mut pic,&ram,0x22c,0xd1);
        write(&mut sb,&mut pic,&ram,0x22c,0x10);write(&mut sb,&mut pic,&ram,0x22c,0xff);
        let scaled=sb.take_pcm();
        let half=scaled[0].1[0];
        assert!(half>0&&half<((127i16)<<8),"expected attenuated positive sample, got {half}");
        mix_write(&mut sb,&mut pic,0x32,0x00);mix_write(&mut sb,&mut pic,0x33,0x00);
        write(&mut sb,&mut pic,&ram,0x22c,0x10);write(&mut sb,&mut pic,&ram,0x22c,0xff);
        assert_eq!(sb.take_pcm()[0].1,vec![0]);
        for (r,v) in [(0x20,0x01),(0x40,0x10),(0x60,0xf0),(0x80,0x77),(0x23,0x01),(0x43,0x00),(0x63,0xf0),(0x83,0x77),(0xa0,0x44),(0xb0,0x32)]{
            write(&mut sb,&mut pic,&ram,0x220,r);write(&mut sb,&mut pic,&ram,0x221,v);
        }
        mix_write(&mut sb,&mut pic,0x34,0x00);mix_write(&mut sb,&mut pic,0x35,0x00);
        sb.tick(Some(50_000),&ram,&mut pic).unwrap();
        let (_,opl_muted)=sb.take_opl();
        assert!(!opl_muted.is_empty()&&opl_muted.iter().all(|&s|s==0));
    }
    #[test]fn sb16_dma5_16bit_playback_stereo_and_irq16_ack(){
        let(mut sb,mut pic,mut ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        // DMA channel 5 wraps within a 128 KiB block aligned by page & FEh.
        // Page 03h -> base 020000h. Word addr FFFFh -> byte 03FFFEh; next word -> 020000h.
        ram.store(0x3fffe,MemWidth::Word,0x2000).unwrap();
        ram.store(0x20000,MemWidth::Word,0x4000).unwrap();
        ram.store(0x20002,MemWidth::Word,0xf000u16 as u32).unwrap();
        ram.store(0x20004,MemWidth::Word,0x1000).unwrap();
        setup5(&mut sb,&mut pic,&ram,3,0xffff,0x03,0x59);
        // Set 44.1 kHz output rate (41h big-endian), start 16-bit signed stereo auto-init (B6h, 4 samples).
        for b in [0x41u8,0xac,0x44,0xb6,0x30,0x03,0x00]{write(&mut sb,&mut pic,&ram,0x22c,b);}
        assert!(sb.take_pcm().is_empty());
        // Pause 16-bit DMA (D5h), verify IRQ does not fire past deadline, then resume (D6h).
        write(&mut sb,&mut pic,&ram,0x22c,0xd5);
        sb.tick(Some(2_000),&ram,&mut pic).unwrap();
        assert!(!sb.pending_irq());
        write(&mut sb,&mut pic,&ram,0x22c,0xd6);
        sb.tick(Some(4_000),&ram,&mut pic).unwrap();
        // 4 samples = 2 stereo frames: (0x2000 + 0x4000)/2 = 0x3000, (-0x1000 + 0x1000)/2 = 0.
        assert_eq!(sb.take_pcm(),vec![(44_100,vec![0x3000,0])]);
        assert!(sb.pending_irq());
        assert!(pic.soundblaster_ready(5));
        // Mixer 82h reports bit 1 (16-bit IRQ) + bit 5 (0x20) = 0x22.
        write(&mut sb,&mut pic,&ram,0x224,0x82);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x225),0x22);
        // Reading 22Eh does not clear the 16-bit IRQ latch; 22Fh clears it.
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        assert!(sb.pending_irq());
        write(&mut sb,&mut pic,&ram,0x224,0x82);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x225),0x22);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22f),0);
        assert!(!sb.pending_irq());
        write(&mut sb,&mut pic,&ram,0x224,0x82);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x225),0x20);
        // Exit auto-init 16-bit (D9h) stops reloading after current block.
        write(&mut sb,&mut pic,&ram,0x22c,0xd9);
        sb.tick(Some(8_000),&ram,&mut pic).unwrap();
        assert!(sb.playback.is_none());
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22f),0);
        // Software 16-bit IRQ (F3h).
        write(&mut sb,&mut pic,&ram,0x22c,0xf3);
        write(&mut sb,&mut pic,&ram,0x224,0x82);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x225),0x22);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22f),0);
    }
    #[test]fn sb16_8bit_c0_transfer_copyright_and_asp_probes(){
        let(mut sb,mut pic,mut ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        ram.store(0x2000,MemWidth::Byte,0x80).unwrap();
        ram.store(0x2001,MemWidth::Byte,0x00).unwrap();
        setup(&mut sb,&mut pic,&ram,1,0x2000,0,0x49);
        // C0h 8-bit single-cycle unsigned mono works even without D1h.
        for b in [0xc0u8,0x00,0x01,0x00]{write(&mut sb,&mut pic,&ram,0x22c,b);}
        assert!(sb.take_pcm().is_empty());
        sb.tick(Some(2_000),&ram,&mut pic).unwrap();
        assert_eq!(sb.take_pcm(),vec![(11_025,vec![0,-32768])]);
        write(&mut sb,&mut pic,&ram,0x224,0x82);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x225),0x21);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        // E3h returns the full 45-byte copyright string.
        write(&mut sb,&mut pic,&ram,0x22c,0xe3);
        let got:Vec<u8>=(0..COPYRIGHT.len()).map(|_|read(&mut sb,&mut pic,&ram,0x22a)).collect();
        assert_eq!(got.as_slice(),COPYRIGHT);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        // ASP/CSP probes consume arguments; 0Fh replies 83h/F8h/00h; 42h sets input rate.
        for b in [0x04u8,0x01,0x05,0x02,0x03,0x0e,0x83,0x55,0x0f,0x05]{write(&mut sb,&mut pic,&ram,0x22c,b);}
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0x83);
        for b in [0x0fu8,0x09]{write(&mut sb,&mut pic,&ram,0x22c,b);}
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0xf8);
        for b in [0x0fu8,0x83]{write(&mut sb,&mut pic,&ram,0x22c,b);}
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0x00);
        // F8h returns 00h; F9h returns SB16 internal test/RAM readback values.
        write(&mut sb,&mut pic,&ram,0x22c,0xf8);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0x00);
        for (arg,expected) in [(0x0eu8,0xffu8),(0x0f,0x07),(0x37,0x38),(0x00,0x00)]{
            write(&mut sb,&mut pic,&ram,0x22c,0xf9);
            write(&mut sb,&mut pic,&ram,0x22c,arg);
            assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),expected);
        }
        for b in [0x42u8,0x56,0x22]{write(&mut sb,&mut pic,&ram,0x22c,b);}
        assert_eq!(sb.input_rate,22_050);
        // ADC/recording commands stop explicitly.
        for b in [0xb8u8,0x10,0x00]{write(&mut sb,&mut pic,&ram,0x22c,b);}
        assert!(sb.io(0x22c,false,0x00,&ram,&mut pic).is_err());
    }
    #[test]fn sb16_fm_base_ports_220_221_alias_opl2(){
        let ram=Ram::new(1024);let mut sb=SoundBlaster::default();let mut pic=Pair::default();
        write(&mut sb,&mut pic,&ram,0x220,0x04);write(&mut sb,&mut pic,&ram,0x221,0x60);
        write(&mut sb,&mut pic,&ram,0x220,0x04);write(&mut sb,&mut pic,&ram,0x221,0x80);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x220)&0xe0,0x00);
        write(&mut sb,&mut pic,&ram,0x220,0x02);write(&mut sb,&mut pic,&ram,0x221,0xff);
        write(&mut sb,&mut pic,&ram,0x220,0x04);write(&mut sb,&mut pic,&ram,0x221,0x21);
        sb.tick(Some(200),&ram,&mut pic).unwrap();
        assert_eq!(read(&mut sb,&mut pic,&ram,0x220)&0xe0,0xc0);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x388)&0xe0,0xc0);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x222),0x00);
    }
    #[test]fn stalled_auto_init_dma_does_not_repeat_stale_audio_before_irq_ack(){
        let(mut sb,mut pic,mut ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        for (i,s) in [0x1000u16,0x1000,0x2000,0x2000].into_iter().enumerate(){
            ram.store(0x20000+(i as u32)*2,MemWidth::Word,u32::from(s)).unwrap();
        }
        setup5(&mut sb,&mut pic,&ram,3,0x0000,0x02,0x59);
        for b in [0x41u8,0xac,0x44,0xb6,0x30,0x03,0x00]{write(&mut sb,&mut pic,&ram,0x22c,b);}
        let deadline=sb.playback.as_ref().unwrap().deadline;
        assert!(sb.take_pcm().is_empty());
        // Stall by 5 blocks in a single tick: only 1 block is queued and IRQ16 raises.
        sb.tick(Some(deadline*5),&ram,&mut pic).unwrap();
        assert_eq!(sb.take_pcm().len(),1);
        assert!(sb.pending_irq());
        // Advance past the next deadline without acknowledging 22Fh: no stale repeat.
        let next_deadline=sb.playback.as_ref().unwrap().deadline;
        sb.tick(Some(next_deadline),&ram,&mut pic).unwrap();
        assert!(sb.take_pcm().is_empty());
        assert!(sb.pending_irq());
        assert!(sb.dma_active());
        // Acknowledge IRQ16 via 22Fh, update RAM samples, and advance: fresh audio queues.
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22f),0);
        assert!(!sb.pending_irq());
        for (i,s) in [0x3000u16,0x3000,0x4000,0x4000].into_iter().enumerate(){
            ram.store(0x20000+(i as u32)*2,MemWidth::Word,u32::from(s)).unwrap();
        }
        let fresh_deadline=sb.playback.as_ref().unwrap().deadline;
        sb.tick(Some(fresh_deadline),&ram,&mut pic).unwrap();
        let fresh=sb.take_pcm();
        assert_eq!(fresh.len(),1);
        assert_eq!(fresh[0].1.len(),2);
        assert!(fresh[0].1[0]>0x2800 && fresh[0].1[1]>0x3800);
    }
    #[test]fn auto_init_dma_wraps_across_terminal_count(){
        // DMA channel 1 (8-bit auto-init): base buffer holds 2 bytes, DSP requests 4.
        let(mut sb,mut pic,mut ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        ram.store(0x2000,MemWidth::Byte,0xff).unwrap();
        ram.store(0x2001,MemWidth::Byte,0x00).unwrap();
        setup(&mut sb,&mut pic,&ram,1,0x2000,0,0x59);
        for b in [0xd1u8,0x48,0x03,0x00,0x1c]{write(&mut sb,&mut pic,&ram,0x22c,b);}
        let deadline=sb.playback.as_ref().unwrap().deadline;
        sb.tick(Some(deadline),&ram,&mut pic).unwrap();
        assert!(sb.dma.terminal);
        let pcm=sb.take_pcm();
        assert_eq!(pcm.len(),1);
        assert_eq!(pcm[0].1.len(),4);
        assert!(pcm[0].1[0]>0 && pcm[0].1[1]<0 && pcm[0].1[2]>0 && pcm[0].1[3]<0);

        // DMA channel 5 (16-bit auto-init): base buffer holds 2 words, DSP requests 4.
        let(mut sb,mut pic,mut ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        ram.store(0x20000,MemWidth::Word,0x4000).unwrap();
        ram.store(0x20002,MemWidth::Word,0xc000).unwrap();
        setup5(&mut sb,&mut pic,&ram,1,0x0000,0x02,0x59);
        for b in [0xb6u8,0x10,0x03,0x00]{write(&mut sb,&mut pic,&ram,0x22c,b);}
        let deadline=sb.playback.as_ref().unwrap().deadline;
        sb.tick(Some(deadline),&ram,&mut pic).unwrap();
        assert!(sb.dma5.terminal);
        let pcm=sb.take_pcm();
        assert_eq!(pcm.len(),1);
        assert_eq!(pcm[0].1.len(),4);
        assert!(pcm[0].1[0]>0 && pcm[0].1[1]<0 && pcm[0].1[2]>0 && pcm[0].1[3]<0);
    }
    #[test]fn double_buffered_auto_init_dma5_stays_in_phase_with_isr_refills(){
        let(mut sb,mut pic,mut ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        let write_half=|ram:&mut Ram,half:u32,val:u16|{
            for i in 0..4u32{
                ram.store(0x20000+half*8+i*2,MemWidth::Word,u32::from(val)).unwrap();
            }
        };
        let read_left=|sb:&mut SoundBlaster,pic:&mut Pair,ram:&Ram|->u16{
            write(sb,pic,ram,0xd8,0);
            let lo=read(sb,pic,ram,0xc6);
            let hi=read(sb,pic,ram,0xc6);
            u16::from_le_bytes([lo,hi])
        };
        // 2-half ring buffer: count = 7 (8 words = 2 * 4 words).
        write_half(&mut ram,0,0x1000);
        write_half(&mut ram,1,0x2000);
        setup5(&mut sb,&mut pic,&ram,7,0x0000,0x02,0x59);
        for b in [0x41u8,0x56,0x22,0xb6,0x30,0x03,0x00]{write(&mut sb,&mut pic,&ram,0x22c,b);}
        assert_eq!(read_left(&mut sb,&mut pic,&ram),7);
        assert!(sb.take_pcm().is_empty());

        // Block 1 completes (Half A -> chunk 0): C6h reads 3 (start of Half B).
        let d1=sb.playback.as_ref().unwrap().deadline;
        sb.tick(Some(d1),&ram,&mut pic).unwrap();
        assert!(sb.pending_irq());
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22f),0);
        assert_eq!(read_left(&mut sb,&mut pic,&ram),3);
        let p0=sb.take_pcm();
        assert_eq!(p0.len(),1);
        assert!(p0[0].1.iter().all(|&s|(s-0x1000).abs()<=20));
        write_half(&mut ram,0,0x3000);

        // Block 2 completes (Half B -> chunk 1): C6h reads 7 (wrapped to Half A).
        let d2=sb.playback.as_ref().unwrap().deadline;
        sb.tick(Some(d2),&ram,&mut pic).unwrap();
        assert!(sb.pending_irq());
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22f),0);
        assert_eq!(read_left(&mut sb,&mut pic,&ram),7);
        let p1=sb.take_pcm();
        assert_eq!(p1.len(),1);
        assert!(p1[0].1.iter().all(|&s|(s-0x2000).abs()<=40));
        write_half(&mut ram,1,0x4000);

        // Block 3 completes (Half A -> fresh chunk 2, NOT stale chunk 0).
        let d3=sb.playback.as_ref().unwrap().deadline;
        sb.tick(Some(d3),&ram,&mut pic).unwrap();
        assert!(sb.pending_irq());
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22f),0);
        assert_eq!(read_left(&mut sb,&mut pic,&ram),3);
        let p2=sb.take_pcm();
        assert_eq!(p2.len(),1);
        assert!(p2[0].1.iter().all(|&s|(s-0x3000).abs()<=60));

        // Block 4 completes (Half B -> fresh chunk 3). Resetting DSP preserves queued PCM.
        let d4=sb.playback.as_ref().unwrap().deadline;
        sb.tick(Some(d4),&ram,&mut pic).unwrap();
        assert!(sb.pending_irq());
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22f),0);
        assert_eq!(read_left(&mut sb,&mut pic,&ram),7);
        write(&mut sb,&mut pic,&ram,0x22c,0xd5);
        write(&mut sb,&mut pic,&ram,0x22c,0xd9);
        write(&mut sb,&mut pic,&ram,0x226,1);
        write(&mut sb,&mut pic,&ram,0x226,0);
        assert!(sb.playback.is_none());
        let p3=sb.take_pcm();
        assert_eq!(p3.len(),1);
        assert!(p3[0].1.iter().all(|&s|(s-0x4000).abs()<=80));
    }
    #[test]fn invalid_dma_mode_and_unknown_dsp_command_are_explicit(){
        let(mut sb,mut pic,ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        setup(&mut sb,&mut pic,&ram,0,0x1000,0,0x45);
        write(&mut sb,&mut pic,&ram,0x22c,0x14);
        write(&mut sb,&mut pic,&ram,0x22c,0);
        assert!(sb.io(0x22c,false,0,&ram,&mut pic).is_err());
        assert!(sb.io(0x22c,false,0xff,&ram,&mut pic).is_err());
    }
}
