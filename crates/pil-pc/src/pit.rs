//! Bounded binary PIT channel 0. Supplied input clocks make device tests exact.
//! GATE is tied high. Modes 2/3 reload at a period boundary; modes 0/4
//! are software-triggered and produce a single rising edge.
/// Channel 2 starts with the conventional BIOS square-wave configuration and
/// its gate low. Binary modes 0, 2 and 3 are timed; other speaker modes can still be written
/// for audio but cannot be read as though they were modelled.
#[derive(Clone,Debug)]
pub struct Counter2{mode:u8,access:u8,reload:u32,epoch:u64,frozen:u32,gate:bool,armed:bool,mode0_done:bool,low:Option<u8>,read_high:bool,latch:Option<(u16,bool)>}
impl Default for Counter2{fn default()->Self{Self{mode:3,access:3,reload:65536,epoch:0,frozen:0,gate:false,armed:false,mode0_done:false,low:None,read_high:false,latch:None}}}
impl Counter2{
    fn count_full(&self,now:u64)->u32{
        if !self.gate{return self.frozen;}
        if self.mode==0{return u64::from(self.frozen).wrapping_sub(now.saturating_sub(self.epoch))as u16 as u32;}
        let phase=now.saturating_sub(self.epoch)%u64::from(self.reload);
        if self.mode==2{(u64::from(self.reload)-phase)as u32}else{
            let half=u64::from(self.reload).div_ceil(2);let at=if phase<half{phase}else{phase-half};
            u64::from(self.reload&!1).saturating_sub(2*at)as u32
        }
    }
    pub(crate) fn count(&self,now:u64)->u16{self.count_full(now)as u16}
    /// The last complete count, not a partially written low/high pair.
    pub(crate) fn divisor(&self)->u32{self.reload}
    pub fn gate(&mut self,gate:bool,now:u64){
        if self.gate&&!gate{
            if self.mode==0&&!self.armed&&now.saturating_sub(self.epoch)>=u64::from(self.frozen){
                self.mode0_done=true;
            }
            self.frozen=self.count_full(now);
        }
        if !self.gate&&gate{self.epoch=if self.mode==0{now}else{now.saturating_add(1)};}
        self.gate=gate;
    }
    /// Channel 2 OUT pin signal (read via system control port B, 61h bit 5).
    pub fn out(&self,now:u64)->bool{
        match self.mode{
            0=>!self.armed&&(self.mode0_done||(self.gate&&now.saturating_sub(self.epoch)>=u64::from(self.frozen))),
            2=>!self.gate||now.saturating_sub(self.epoch)%u64::from(self.reload)+1<u64::from(self.reload),
            3=>!self.gate||now.saturating_sub(self.epoch)%u64::from(self.reload)<u64::from(self.reload).div_ceil(2),
            _=>true,
        }
    }
    /// The channel's OUT signal from `now` on, for the speaker. With the
    /// gate low, modes 2 and 3 hold OUT high (and mode 0 is taken as high
    /// too); with it high, mode 3 is a square wave, mode 2 low for one clock
    /// per period, mode 0 low until the count runs out. Other modes are high.
    pub fn wave(&self,now:u64)->super::wave::Wave{
        use super::wave::Wave;
        if !self.gate{return Wave::Level(true);}
        match self.mode{
            3=>Wave::Periodic{period:self.reload,high:self.reload.div_ceil(2)},
            2=>Wave::Periodic{period:self.reload,high:self.reload-1},
            0=>{
                let elapsed=now.saturating_sub(self.epoch);
                if elapsed>=u64::from(self.frozen){Wave::Level(true)}else{Wave::OneShot{low:(u64::from(self.frozen)-elapsed)as u32}}
            },
            _=>Wave::Level(true),
        }
    }
    pub fn command(&mut self,value:u8,now:u64)->Result<(),String>{
        if value&0x30==0{
            if !matches!(self.mode,0|2|3){return Err(format!("PIT channel 2 latch: mode {} is not modelled",self.mode));}
            if self.latch.is_none(){self.latch=Some((self.count(now),self.read_high));}
        }else{
            self.frozen=self.count_full(now);self.mode=if value&1!=0{255}else{match value>>1&7{6=>2,7=>3,n=>n}};
            self.access=value>>4&3;self.armed=true;self.mode0_done=false;self.low=None;self.read_high=false;self.latch=None;
        }
        Ok(())
    }
    pub fn write(&mut self,value:u8,now:u64){
        let raw=match self.access{1=>u16::from(value),2=>u16::from(value)<<8,3=>match self.low.take(){None=>{self.low=Some(value);return},Some(lo)=>u16::from_le_bytes([lo,value])},_=>return};
        self.reload=if raw==0{65536}else{u32::from(raw)};self.frozen=self.reload;self.epoch=now.saturating_add(1);self.armed=false;self.mode0_done=false;
    }
    pub fn read(&mut self,now:u64)->Result<u8,String>{
        if !matches!(self.mode,0|2|3){return Err("PIT channel 2 read requires a modelled binary mode 0, 2 or 3".into());}
        let(count,high)=self.latch.unwrap_or((self.count(now),self.read_high));
        let value=if self.access==2||self.access==3&&high{(count>>8)as u8}else{count as u8};
        if self.latch.is_some(){if self.access!=3||high{self.latch=None}else{self.latch=Some((count,true));}}
        self.read_high=self.access==3&&!high;Ok(value)
    }
    pub(crate) fn save_state<W:std::io::Write>(&self,w:&mut pil_cpu::savestate::Writer<W>)->Result<(),String>{
        w.write_u8(self.mode)?;w.write_u8(self.access)?;w.write_u32(self.reload)?;w.write_u64(self.epoch)?;
        w.write_u32(self.frozen)?;w.write_bool(self.gate)?;w.write_bool(self.armed)?;w.write_bool(self.mode0_done)?;
        w.write_opt_u8(self.low)?;w.write_bool(self.read_high)?;
        match self.latch{None=>w.write_bool(false),Some((v,h))=>{w.write_bool(true)?;w.write_u16(v)?;w.write_bool(h)}}
    }
    pub(crate) fn load_state<R:std::io::Read>(r:&mut pil_cpu::savestate::Reader<R>)->Result<Self,String>{
        let mode=r.read_u8()?;let access=r.read_u8()?;let reload=r.read_u32()?;let epoch=r.read_u64()?;
        let frozen=r.read_u32()?;let gate=r.read_bool()?;let armed=r.read_bool()?;let mode0_done=r.read_bool()?;
        let low=r.read_opt_u8()?;let read_high=r.read_bool()?;
        let latch=if r.read_bool()?{Some((r.read_u16()?,r.read_bool()?))}else{None};
        Ok(Self{mode,access,reload,epoch,frozen,gate,armed,mode0_done,low,read_high,latch})
    }
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Counter0{mode:u8,access:u8,reload:u32,epoch:u64,irq_base:u64,running:bool,frozen:u16,frozen_irqs:u64,armed:bool,low:Option<u8>,read_high:bool,latch:Option<(u16,bool)>,
    /// A count written while the counter runs, and the PIT clock where it
    /// loads (at a period boundary in modes 2/3, next clock in mode 4).
    next:Option<(u64,u32)>}
impl Default for Counter0{fn default()->Self{Self{mode:3,access:3,reload:65536,epoch:0,irq_base:0,running:true,frozen:0,frozen_irqs:0,armed:false,low:None,read_high:false,latch:None,next:None}}}
impl Counter0{
    /// Epoch, divisor and edge total in force at `now`, with a pending count
    /// loaded once its period boundary has passed.
    fn view(&self,now:u64)->(u64,u32,u64){
        match self.next{
            Some((at,reload)) if now>=at=>{
                let elapsed=at.saturating_sub(self.epoch);
                // Mode 4 only counts the rising edge after the one-clock
                // strobe, including an edge coinciding with the new load.
                let edges=if self.mode==4{u64::from(elapsed>u64::from(self.reload))}else{elapsed/u64::from(self.reload)};
                (at,reload,self.irq_base+edges)
            },
            _=>(self.epoch,self.reload,self.irq_base),
        }
    }
    fn settle(&mut self,now:u64){
        if self.next.is_some_and(|(at,_)|now>=at){(self.epoch,self.reload,self.irq_base)=self.view(now);self.next=None;}
    }
    pub fn count(&self,now:u64)->u16{
        if !self.running{return self.frozen;}
        if self.mode==0{return u64::from(self.reload).wrapping_sub(now.saturating_sub(self.epoch))as u16;}
        let(epoch,reload,_)=self.view(now);
        if self.mode==4{return u64::from(reload).wrapping_sub(now.saturating_sub(epoch))as u16;}
        let phase=now.saturating_sub(epoch)%u64::from(reload);
        let count=if self.mode==2{u64::from(reload)-phase}else{
            let high=u64::from(reload).div_ceil(2);let at=if phase<high{phase}else{phase-high};
            u64::from(reload&!1).saturating_sub(2*at)
        };count as u16
    }
    pub fn mode_for_trace(&self)->u8{self.mode}
    pub fn reload_for_trace(&self)->u32{self.reload}
    pub(crate) fn save_state<W:std::io::Write>(&self,w:&mut pil_cpu::savestate::Writer<W>)->Result<(),String>{
        w.write_u8(self.mode)?;w.write_u8(self.access)?;w.write_u32(self.reload)?;w.write_u64(self.epoch)?;
        w.write_u64(self.irq_base)?;w.write_bool(self.running)?;w.write_u16(self.frozen)?;w.write_u64(self.frozen_irqs)?;
        w.write_bool(self.armed)?;w.write_opt_u8(self.low)?;w.write_bool(self.read_high)?;
        match self.latch{None=>w.write_bool(false)?,Some((v,h))=>{w.write_bool(true)?;w.write_u16(v)?;w.write_bool(h)?;}}
        match self.next{None=>w.write_bool(false),Some((a,rl))=>{w.write_bool(true)?;w.write_u64(a)?;w.write_u32(rl)}}
    }
    pub(crate) fn load_state<R:std::io::Read>(r:&mut pil_cpu::savestate::Reader<R>)->Result<Self,String>{
        let mode=r.read_u8()?;let access=r.read_u8()?;let reload=r.read_u32()?;let epoch=r.read_u64()?;
        let irq_base=r.read_u64()?;let running=r.read_bool()?;let frozen=r.read_u16()?;let frozen_irqs=r.read_u64()?;
        let armed=r.read_bool()?;let low=r.read_opt_u8()?;let read_high=r.read_bool()?;
        let latch=if r.read_bool()?{Some((r.read_u16()?,r.read_bool()?))}else{None};
        let next=if r.read_bool()?{Some((r.read_u64()?,r.read_u32()?))}else{None};
        Ok(Self{mode,access,reload,epoch,irq_base,running,frozen,frozen_irqs,armed,low,read_high,latch,next})
    }
    pub fn interrupts(&self,now:u64)->u64{
        if !self.running{return self.frozen_irqs;}
        if self.mode==0{return self.irq_base+u64::from(now.saturating_sub(self.epoch)>=u64::from(self.reload));}
        let(epoch,reload,base)=self.view(now);
        if self.mode==4{return base+u64::from(now.saturating_sub(epoch)>u64::from(reload));}
        base+now.saturating_sub(epoch)/u64::from(reload)
    }
    pub fn command(&mut self,value:u8,now:u64)->Result<(),String>{
        if value>>6!=0{return Err("PIT channel 0 command selects another channel".into());}
        if value&0x30==0{if self.latch.is_none(){self.latch=Some((self.count(now),self.read_high));}return Ok(());}
        let mode=match value>>1&7{6=>2,7=>3,n=>n};
        if value&1!=0||!matches!(mode,0|2|3|4){return Err(format!("PIT channel 0 command {value:02X}h: binary modes 0/2/3/4 only"));}
        self.settle(now);self.frozen=self.count(now);self.frozen_irqs=self.interrupts(now);self.running=false;self.next=None;
        self.mode=mode;self.access=value>>4&3;self.armed=true;self.low=None;self.read_high=false;self.latch=None;Ok(())
    }
    pub fn write(&mut self,value:u8,now:u64)->Result<(),String>{
        self.settle(now);
        let raw=match self.access{
            1=>u16::from(value),
            2=>u16::from(value)<<8,
            _=>match self.low{
                None=>{
                    if self.mode==0&&self.running{
                        self.frozen=self.count(now);self.frozen_irqs=self.interrupts(now);self.running=false;
                    }
                    self.low=Some(value);return Ok(())
                },
                Some(lo)=>u16::from_le_bytes([lo,value]),
            },
        };
        let reload=if raw==0{65536}else{u32::from(raw)};
        if matches!(self.mode,2|3)&&reload<2{return Err("PIT modes 2/3 require a count of at least two (zero means 65536)".into());}
        self.low=None;
        if self.mode==0{
            if self.running{self.frozen_irqs=self.interrupts(now);}
            self.reload=reload;self.epoch=now.saturating_add(1);self.irq_base=self.frozen_irqs;self.running=true;self.armed=false;self.next=None;
            return Ok(());
        }
        if self.mode==4&&!self.armed{
            // A complete count retriggers the strobe on the next clock. The
            // first byte of a low/high pair leaves the old countdown running.
            self.next=Some((now.saturating_add(1),reload));
            return Ok(());
        }
        if !self.armed{
            // A new count without a control word (a program speeding up its
            // timer for music): the 8254 loads it when the current
            // period ends (mode 3: half-cycle; here the whole period, so the
            // edge count stays whole). The same count leaves the phase alone.
            self.next=(reload!=self.reload).then(||{
                let periods=now.saturating_sub(self.epoch)/u64::from(self.reload);
                (self.epoch+(periods+1)*u64::from(self.reload),reload)
            });
            return Ok(());
        }
        self.reload=reload;self.epoch=now.saturating_add(1);self.irq_base=self.frozen_irqs;self.running=true;self.armed=false;self.next=None;Ok(())
    }
    pub fn read(&mut self,now:u64)->u8{
        self.settle(now);
        let (count,high)=self.latch.unwrap_or((self.count(now),self.read_high));
        let value=if self.access==2||self.access==3&&high{(count>>8)as u8}else{count as u8};
        let finished=self.access!=3||high;
        if self.latch.is_some(){if finished{self.latch=None;}else{self.latch=Some((count,true));}}
        self.read_high=if self.access==3{!high}else{false};value
    }
}
