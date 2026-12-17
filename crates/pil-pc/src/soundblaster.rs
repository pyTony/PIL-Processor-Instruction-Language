//! Sound Blaster 2.0-compatible DSP and 8237 channel-1 DMA.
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
const MAX_DSP_REPLY:usize=16;
const TRACE_LIMIT:usize=256;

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
    fn take(&mut self,ram:&Ram,wanted:usize)->Result<Vec<u8>,String>{
        if self.masked{return Ok(Vec::new());}
        if self.mode&3!=1||self.mode>>2&3!=2{
            return Err(format!("Sound Blaster requires DMA channel 1 memory-to-device mode (got {:02X}h)",self.mode));
        }
        let size=wanted.min(usize::from(self.left)+1);
        let mut bytes=Vec::with_capacity(size);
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
            else{self.left=0xffff;self.masked=true;}
        }else{self.left-=size as u16;}
        Ok(bytes)
    }
}

#[derive(Clone,Debug)]
struct Playback{deadline:u64,remaining:Option<u64>,auto:bool}
/// State of an optional SB2 digital audio card with OPL2 FM synthesis.
#[derive(Clone,Debug)]
pub struct SoundBlaster{
    dma:Dma1,reset_high:bool,reply:VecDeque<u8>,
    pending:Option<(u8,Vec<u8>,usize)>,
    speaker_on:bool,rate:u32,block_length:u16,
    mixer_index:u8,irq:u8,irq_pending:bool,test_byte:u8,
    playback:Option<Playback>,pcm:VecDeque<(u32,Vec<i16>)>,now:u64,
    opl:super::opl2::Opl2,
    trace:Option<AudioTrace>,
}
impl Default for SoundBlaster{
    fn default()->Self{Self{
        dma:Dma1::default(),reset_high:false,reply:VecDeque::new(),pending:None,
        speaker_on:false,rate:11_025,block_length:0,
        mixer_index:0,irq:5,irq_pending:false,test_byte:0,
        playback:None,pcm:VecDeque::new(),now:0,
        opl:super::opl2::Opl2::default(),trace:None,
    }}
}
impl SoundBlaster{
    pub fn enable_trace(&mut self){if self.trace.is_none(){self.trace=Some(AudioTrace::default());}}
    pub fn disable_trace(&mut self){self.trace=None;}
    fn record(&mut self,kind:&'static str,port:u16,value:u32){
        if let Some(t)=self.trace.as_mut(){t.push(kind,port,value,self.now);}
    }
    /// Observe actual PIC byte I/O without changing the PIC or CPU.
    /// Before the first audio IRQ keep recent mask/initialization writes;
    /// after assertion keep the first accesses until DSP acknowledgement.
    pub fn trace_pic_access(&mut self,port:u16,input:bool,value:u8,context:(u16,u32,u32)){
        let Some(t)=self.trace.as_mut()else{return;};
        if !matches!(port,0x20|0x21|0xa0|0xa1){return;}
        let (cs,eip,eflags)=context;
        let e=PicAccess{port,input,value,cs,eip,eflags};
        if t.pic_at_first_irq.is_none(){
            if !input&&(port==0x21||port==0xa1||value&0x18!=0){
                if t.pic_setup.len()==PIC_SETUP_LIMIT{t.pic_setup.pop_front();}
                t.pic_setup.push_back(e);
            }
        }else if !t.pic_probe_done&&self.irq_pending{
            t.pic_during_total+=1;
            if t.pic_during_first_irq.len()<PIC_PROBE_LIMIT{t.pic_during_first_irq.push(e);}
        }
    }
    /// Capture at most four command-port read sites during the first probe.
    pub fn wants_probe_read(&self,port:u16)->bool{
        matches!(port,0x20|0xa0)&&self.irq_pending&&self.trace.as_ref().is_some_and(|t|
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
            t.total,self.irq,self.irq_pending,self.rate,self.speaker_on,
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
    fn raise(&mut self,pic:&mut Pair){
        if !self.irq_pending{
            self.irq_pending=true;pic.raise_soundblaster(self.irq);
            if let Some(t)=self.trace.as_mut(){
                if t.pic_at_first_irq.is_none(){t.pic_at_first_irq=Some(std::mem::take(&mut t.pic_setup));}
            }
            self.record("irq",0,u32::from(self.irq));
            self.trace_pic("pic_raised",pic);
        }
    }
    fn queue(&mut self,bytes:&[u8]){
        if !self.speaker_on||bytes.is_empty(){return;}
        if self.pcm.len()==MAX_QUEUED_BLOCKS{self.pcm.pop_front();}
        self.pcm.push_back((self.rate,bytes.iter().map(|&b|(i16::from(b)-128)<<8).collect()));
    }
    /// Audio blocks already prepared for the host; removing them does not
    /// change DSP timing, DMA state, or the PIC.
    pub fn take_pcm(&mut self)->Vec<(u32,Vec<i16>)>{self.pcm.drain(..).collect()}
    fn start(&mut self,ram:&Ram,length:usize,auto:bool,at:u64)->Result<(),String>{
        self.record("dma_request",0,length as u32);
        let bytes=self.dma.take(ram,length)?;
        self.record("dma_bytes",0,bytes.len() as u32);
        if bytes.is_empty(){return Ok(());}
        self.queue(&bytes);
        let duration=((bytes.len() as u64)*u64::from(PIT_HZ)/u64::from(self.rate)).max(1);
        self.playback=Some(Playback{deadline:at.saturating_add(duration),remaining:None,auto});
        Ok(())
    }

    /// Audio blocks already prepared for the host; removing them does not
    /// change DSP timing, DMA state, or the PIC.
    pub fn take_opl(&mut self)->(u32,Vec<i16>){
        (super::opl2::OPL_RATE, self.opl.take_samples())
    }

    /// Poll completion and make a *single edge* of IRQ5/IRQ7 for each
    /// completed DMA block. Automatic initialization reuses the DMA base
    /// and count, but never queues unbounded audio when a frontend stalls.
    pub fn tick(&mut self,clock:Option<u64>,ram:&Ram,pic:&mut Pair)->Result<(),String>{
        self.now=match clock{Some(t)=>self.now.max(t),None=>self.now.saturating_add(1024)};
        self.opl.tick(self.now);
        for _ in 0..8{
            let Some(play)=self.playback.as_ref() else{break};
            if play.remaining.is_some()||play.deadline>self.now{break;}
            let at=play.deadline;
            let repeat=play.auto;
            self.playback=None;
            self.raise(pic);
            if repeat{self.start(ram,usize::from(self.block_length)+1,true,at)?;}
        }
        Ok(())
    }
    fn execute(&mut self,command:u8,args:&[u8],ram:&Ram,pic:&mut Pair)->Result<(),String>{
        match command{
            0x10=>self.queue(args),
            0x14=>{
                let len=usize::from(u16::from_le_bytes([args[0],args[1]]))+1;
                self.start(ram,len,false,self.now)?;
            },
            0x1c|0x90=>self.start(ram,usize::from(self.block_length)+1,true,self.now)?,
            0x91=>self.start(ram,usize::from(self.block_length)+1,false,self.now)?,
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
            0x48=>self.block_length=u16::from_le_bytes([args[0],args[1]]),
            0x80=>{ // programmed silence, an IRQ after the requested interval
                let len=u64::from(u16::from_le_bytes([args[0],args[1]]))+1;
                self.playback=Some(Playback{deadline:self.now+len*u64::from(PIT_HZ)/u64::from(self.rate),remaining:None,auto:false});
            },
            0xd0=>{if let Some(play)=self.playback.as_mut(){play.remaining=Some(play.deadline.saturating_sub(self.now));}},
            0xd1=>self.speaker_on=true,
            0xd3=>self.speaker_on=false,
            0xd4=>{if let Some(play)=self.playback.as_mut(){if let Some(left)=play.remaining.take(){play.deadline=self.now.saturating_add(left);}}},
            0xd8=>self.answer(if self.speaker_on{0xff}else{0x00}),
            0xda=>{if let Some(play)=self.playback.as_mut(){play.auto=false;}},
            0xe0=>self.answer(!args[0]),
            0xe1=>{self.answer(2);self.answer(1);}, // Sound Blaster 2.01
            0xe4=>self.test_byte=args[0],
            0xe7=>{}, // ESS AudioDrive identification probe; SB 2.01 does not answer
            0xe8=>self.answer(self.test_byte),
            0xf2=>self.raise(pic),
            // Jazz16 board revision probe. DSP 2.01 has no reply and
            // does not expect the two RAM-write arguments used by SB16.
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
            0x10|0x38|0x40|0xe0|0xe4=>1,
            0x14|0x41|0x48|0x80=>2,
            _=>0,
        };
        if required==0{self.execute(value,&[],ram,pic)}
        else{self.pending=Some((value,Vec::new(),required));Ok(())}
    }
    /// Byte I/O to DMA channel 1 and SB at 220h..22Fh. None means another
    /// port owns the access. Even unsupported DSP commands stop explicitly,
    /// instead of pretending the hardware accepted an operation.
    pub fn io(&mut self,port:u16,input:bool,value:u8,ram:&Ram,pic:&mut Pair)->Result<Option<u8>,String>{
        // Record writes before their effects (including rejected commands),
        // reads after the actual reply. Only calls routed to this device
        // enter this wrapper; do not log unrelated/unhandled I/O.
        if self.trace.is_none(){return self.io_inner(port,input,value,ram,pic);}
        let owned=matches!((port,input),
            (0x02|0x03|0x83,_)|(0x08,true)|(0x0a..=0x0f,false)|(0x0f,true)|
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
            // SB 2.0 FM aliases share the OPL2 state of 388h/389h.
            // They do not consume DSP replies.
            (0x08,true)=>self.opl.read_status(self.now),
            (0x08,false)=>{self.opl.write_index(value);0},
            (0x09,true)=>0xff,
            (0x09,false)=>{self.opl.write_data(value,self.now);0},
            (0x04,true)=>self.mixer_index,
            (0x04,false)=>{self.mixer_index=value;0},
            (0x05,true)=>match self.mixer_index{
                0x80=>if self.irq==5{2}else{8},
                0x81=>2, // DMA channel 1
                _=>0,
            },
            (0x05,false)=>{
                if self.mixer_index==0x80{
                    self.irq=match value{2=>5,8=>7,_=>return Err(format!("Sound Blaster IRQ mixer mask {value:02X}h is not supported (IRQ5/7 only)"))};
                }
                0
            },
            (0x06,true)=>0xff,
            (0x06,false)=>{
                if value&1!=0{self.reset_high=true;}
                else if self.reset_high{
                    self.reset_high=false;self.reply.clear();self.pending=None;
                    self.playback=None;self.pcm.clear();self.irq_pending=false;self.speaker_on=false;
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
                // Reading the 8-bit IRQ status acknowledges the DSP latch.
                if self.irq_pending{self.trace_pic("pic_dsp_ack",pic);self.finish_pic_probe();}
                self.irq_pending=false;
                // Bit 7 is the documented data-ready flag. The other
                // bits have the observed Creative SB 2.0 readback value,
                // 2Ah (AAh when data is ready), not all zeroes.
                // Keep PIC IRR/ISR independent of this DSP acknowledge.
                0x2a|if self.reply.is_empty(){0}else{0x80}
            },
            (0x0f,true)=>{if self.irq_pending{self.trace_pic("pic_dsp_ack",pic);self.finish_pic_probe();}self.irq_pending=false;0}, // 16-bit acknowledge (no 16-bit DMA)
            (0x0e|0x0f,false)=>0,
            // Nothing on this card decodes 220h-223h (the C/MS chips are
            // not fitted), 227h, 22Bh or 22Dh: an ISA probe of another card
            // there reads the open bus and its writes go nowhere.
            (0x00..=0x03|0x07|0x0b|0x0d,true)=>0xff,
            (0x00..=0x03|0x07|0x0b|0x0d,false)=>0,
            _=>return Err(format!("Sound Blaster port {port:03X}h {} is not modelled",if input{"read"}else{"write"})),
        };
        Ok(Some(result))
    }
    pub fn irq(&self)->u8{self.irq}
    pub fn pending_irq(&self)->bool{self.irq_pending}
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
    #[test]fn reset_version_and_dsp_reply_status(){
        let(mut sb,mut pic,ram)=(SoundBlaster::default(),Pair::default(),Ram::new(1<<20));
        write(&mut sb,&mut pic,&ram,0x226,1);write(&mut sb,&mut pic,&ram,0x226,0);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0xaa);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0xaa);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        write(&mut sb,&mut pic,&ram,0x22c,0xe1);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),2);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),1);
        write(&mut sb,&mut pic,&ram,0x22c,0xe0);write(&mut sb,&mut pic,&ram,0x22c,0x55);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0xaa);
        write(&mut sb,&mut pic,&ram,0x22c,0xd1);write(&mut sb,&mut pic,&ram,0x22c,0xd8);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),0xff);
        // ESS AudioDrive probe (E7h): SB 2.01 leaves the reply buffer empty.
        write(&mut sb,&mut pic,&ram,0x22c,0xe7);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0x2a);
        write(&mut sb,&mut pic,&ram,0x22c,0xe1);
        assert_eq!((read(&mut sb,&mut pic,&ram,0x22a),read(&mut sb,&mut pic,&ram,0x22a)),(2,1));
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
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),2);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22e),0xaa);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),1);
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
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),2);
        assert_eq!(read(&mut sb,&mut pic,&ram,0x22a),1);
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
        assert_eq!(sb.take_pcm(),vec![(11_025,vec![-32768,32512])]);
        assert!(!sb.pending_irq());
        sb.tick(Some(100),&ram,&mut pic).unwrap();
        assert!(!sb.pending_irq());
        sb.tick(Some(1000),&ram,&mut pic).unwrap();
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
        assert_eq!(sb.take_pcm(),vec![(11_025,vec![-32768,32512])]);
        assert!(ram.tlb_contains(0x3fff));
        assert_eq!(ram.load(0x3fff,MemWidth::Byte).unwrap(),0x80);
        assert!(ram.load(0x4000,MemWidth::Byte).unwrap_err().page.is_some());
        assert!(!sb.pending_irq());
        sb.tick(Some(1000),&ram,&mut pic).unwrap();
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
        write(&mut sb,&mut pic,&ram,0x22c,0x90);
        assert!(!sb.take_pcm().is_empty());
        sb.tick(Some(6000),&ram,&mut pic).unwrap();assert!(sb.pending_irq());
        assert!(sb.playback.is_some());
        write(&mut sb,&mut pic,&ram,0x226,1);write(&mut sb,&mut pic,&ram,0x226,0);
        assert!(sb.playback.is_none());
        write(&mut sb,&mut pic,&ram,0x22c,0xd1);
        write(&mut sb,&mut pic,&ram,0x22c,0x48);write(&mut sb,&mut pic,&ram,0x22c,0);write(&mut sb,&mut pic,&ram,0x22c,0);
        write(&mut sb,&mut pic,&ram,0x22c,0x91);
        assert!(!sb.take_pcm().is_empty());
        sb.tick(Some(8000),&ram,&mut pic).unwrap();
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
        assert_eq!((read(&mut sb,&mut pic,&ram,0x22a),read(&mut sb,&mut pic,&ram,0x22a)),(2,1));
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
        assert_eq!((read(&mut sb,&mut pic,&ram,0x22a),read(&mut sb,&mut pic,&ram,0x22a)),(2,1));
        // Unmodelled MIDI commands and FFh in command position still error explicitly.
        assert!(sb.io(0x22c,false,0x30,&ram,&mut pic).is_err());
        assert!(sb.io(0x22c,false,0x34,&ram,&mut pic).is_err());
        assert!(sb.io(0x22c,false,0xff,&ram,&mut pic).is_err());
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
