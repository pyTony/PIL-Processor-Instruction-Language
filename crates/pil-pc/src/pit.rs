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

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn channel_two_latches_count_and_gate_restarts_square_wave(){
        let mut p=Counter2::default();p.command(0xb6,0).unwrap();p.write(0x34,0);p.write(0x12,0);p.gate(true,10);
        p.command(0x80,20).unwrap();let expected=p.count(20);p.command(0x80,30).unwrap();
        assert_eq!(p.read(50).unwrap(),expected as u8);assert_eq!(p.read(100).unwrap(),(expected>>8)as u8);
        p.gate(false,101);let frozen=p.count(101);assert_eq!(p.count(200),frozen);
        p.gate(true,200);assert_eq!(p.count(201),0x1234);assert_ne!(p.count(205),frozen);
        p.command(0xb2,210).unwrap();assert!(p.read(211).is_err());
    }
    #[test]fn channel_two_mode_zero_latches_and_gate_pauses_count(){
        let mut p=Counter2::default();p.command(0xb0,0).unwrap();p.write(0,0);p.write(0,0);p.gate(true,10);
        assert_eq!(p.count(10),0);assert_eq!(p.count(11),0xffff);
        p.command(0x80,15).unwrap();assert_eq!(p.read(19).unwrap(),0xfb);assert_eq!(p.read(100).unwrap(),0xff);
        p.gate(false,101);let frozen=p.count(101);assert_eq!(p.count(500),frozen);p.gate(true,500);
        assert_eq!(p.count(501),frozen.wrapping_sub(1));assert_eq!(p.count(100000),frozen.wrapping_sub(99500u32 as u16));
    }
    #[test]fn channel_two_out_follows_modes_zero_two_and_three(){
        let mut p=Counter2::default();
        assert!(p.out(0));
        // Mode 0: OUT stays low on control word and countdown, goes high at terminal count, and latches high if gated low after completion.
        p.command(0xb0,0).unwrap();assert!(!p.out(0));
        p.write(4,0);assert!(!p.out(0));
        p.write(0,0);assert!(!p.out(0));
        p.gate(true,10);assert!(!p.out(13));assert!(p.out(14));
        p.gate(false,15);assert!(p.out(15));
        // Mode 2: high with gate low, and high except final clock of each period with gate high.
        p.command(0xb4,20).unwrap();p.write(4,20);p.write(0,20);
        assert!(p.out(20));
        p.gate(true,20);
        assert!(p.out(21));assert!(p.out(22));assert!(p.out(23));assert!(!p.out(24));assert!(p.out(25));
        // Mode 3: square wave when gated high (divisor 5: high for 3, low for 2).
        p.gate(false,30);p.command(0xb6,30).unwrap();p.write(5,30);p.write(0,30);
        assert!(p.out(30));
        p.gate(true,30);
        assert_eq!((31..=36).map(|t|p.out(t)).collect::<Vec<_>>(),vec![true,true,true,false,false,true]);
    }
    fn start(word:u8,count:u16,now:u64)->Counter0{let mut p=Counter0::default();p.command(word,now).unwrap();p.write(count as u8,now).unwrap();p.write((count>>8)as u8,now).unwrap();p}
    #[test]fn mode_two_uses_programmed_divisor_next_clock_load_and_periodic_edges(){
        for n in [2u16,3,0xe90b,0]{let p=start(0x34,n,100);let period=if n==0{65536}else{u64::from(n)};
            assert_eq!(p.count(100),n);assert_eq!(p.count(101),n);assert_eq!(p.count(102),(period-1)as u16);
            assert_eq!(p.count(100+period),1);assert_eq!(p.count(101+period),n);
            assert_eq!(p.interrupts(100+period),0);assert_eq!(p.interrupts(101+3*period),3);
        }
    }
    #[test]fn mode_three_reads_count_by_two_with_even_and_odd_periods(){
        let p=start(0x36,6,0);assert_eq!((1..=13).map(|t|p.count(t)).collect::<Vec<_>>(),vec![6,4,2,6,4,2,6,4,2,6,4,2,6]);
        let p=start(0x36,5,0);assert_eq!((1..=11).map(|t|p.count(t)).collect::<Vec<_>>(),vec![4,2,0,4,2,4,2,0,4,2,4]);
        assert_eq!(p.interrupts(5),0);assert_eq!(p.interrupts(6),1);
    }
    #[test]fn latch_is_stable_ignored_when_unread_and_released_after_complete_read(){
        let mut p=start(0x34,0x1234,0);p.command(0,17).unwrap();assert_eq!(p.read(100),0x24);
        p.command(0,200).unwrap();assert_eq!(p.read(90000),0x12);
        assert_eq!(p.read(90001),p.count(90001)as u8);
        // A latch during a live high-byte read retains the byte sequence.
        p.command(0,90002).unwrap();assert_eq!(p.read(99999),(p.count(90002)>>8)as u8);
    }
    #[test]fn control_word_freezes_counter_until_complete_write_and_preserves_edge_total(){
        let mut p=start(0x34,10,0);p.command(0x34,36).unwrap();assert_eq!(p.count(100),5);assert_eq!(p.interrupts(100),3);
        p.write(20,100).unwrap();assert_eq!(p.count(200),5);assert_eq!(p.interrupts(200),3);
        p.write(0,200).unwrap();assert_eq!(p.count(201),20);assert_eq!(p.interrupts(220),3);assert_eq!(p.interrupts(221),4);
    }
    #[test]fn single_byte_modes_zero_count_and_mode_aliases(){
        let mut p=Counter0::default();p.command(0x14,0).unwrap();p.write(7,0).unwrap();assert_eq!(p.read(1),7);
        p.command(0x24,1).unwrap();p.write(0x12,1).unwrap();assert_eq!(p.count(2),0x1200);assert_eq!(p.read(2),0x12);
        for (a,b) in [(0x34,0x3c),(0x36,0x3e)]{let x=start(a,8,0);let y=start(b,8,0);for t in 0..100{assert_eq!(x.count(t),y.count(t));}}
    }
    #[test]fn identical_live_reload_preserves_running_phase_and_interrupts(){
        for mode in [0x34,0x36]{
            for value in [20u16,0]{
                let mut p=start(mode,value,0);let baseline=p.clone();
                p.write(value as u8,10).unwrap();p.write((value>>8)as u8,11).unwrap();
                for t in [11,19,21,100,65538]{assert_eq!(p.count(t),baseline.count(t));assert_eq!(p.interrupts(t),baseline.interrupts(t));}
            }
        }
    }
    #[test]fn invalid_commands_and_counts_stop_without_mutation(){
        let mut p=start(0x34,20,0);
        for cmd in [0x31,0x35,0x39,0x32,0x3a,0x76,0xc2]{let old=p.clone();assert!(p.command(cmd,100).is_err());assert_eq!(p,old);}
        p.command(0x34,100).unwrap();p.write(1,100).unwrap();let old=p.clone();assert!(p.write(0,100).is_err());assert_eq!(p,old);p.write(1,100).unwrap();assert_eq!(p.count(101),257);
    }
    #[test]fn mode_zero_fires_one_edge_at_terminal_count_and_reloads_immediately(){
        let mut p=start(0x30,10,100);
        assert_eq!(p.count(101),10);assert_eq!(p.count(110),1);assert_eq!(p.interrupts(110),0);
        assert_eq!(p.count(111),0);assert_eq!(p.interrupts(111),1);
        assert_eq!(p.count(112),0xffff);assert_eq!(p.interrupts(100_000),1);
        // Live reload without a control word stops on the low byte and rearms on the high byte.
        p.write(1,200).unwrap();assert_eq!(p.interrupts(250),1);
        p.write(0,250).unwrap();assert_eq!(p.count(251),1);assert_eq!(p.interrupts(251),1);
        assert_eq!(p.count(252),0);assert_eq!(p.interrupts(252),2);
    }
    #[test]fn mode_four_strobes_once_after_terminal_count(){
        for n in [1u16,10,0]{
            let mut p=start(0x38,n,100);
            let period=if n==0{65536}else{u64::from(n)};
            let terminal=101+period;
            assert_eq!(p.mode_for_trace(),4);
            assert_eq!(p.count(101),n);
            assert_eq!(p.count(terminal-1),1);
            assert_eq!(p.count(terminal),0);
            assert_eq!(p.interrupts(terminal),0);
            assert_eq!(p.count(terminal+1),0xffff);
            assert_eq!(p.interrupts(terminal+1),1);
            assert_eq!(p.interrupts(terminal+131072),1);
            p.command(0,terminal+1).unwrap();
            assert_eq!(p.read(terminal+10),0xff);
            assert_eq!(p.read(terminal+20),0xff);
        }
    }
    #[test]fn mode_four_partial_write_does_not_stop_and_complete_write_retriggers(){
        let mut p=start(0x38,10,0);
        p.write(4,4).unwrap();
        assert_eq!(p.count(6),5);
        p.write(0,6).unwrap();
        assert_eq!(p.count(6),5);
        assert_eq!(p.count(7),4);
        assert_eq!(p.interrupts(11),0);
        assert_eq!(p.interrupts(12),1);
        // Same-count reload also retriggers, without losing the completed edge.
        p.write(4,20).unwrap();p.write(0,20).unwrap();
        assert_eq!(p.count(21),4);
        assert_eq!(p.interrupts(25),1);
        assert_eq!(p.interrupts(26),2);
        // Counter/IRQ total survive a subsequent periodic control word.
        p.command(0x34,30).unwrap();
        assert_eq!(p.interrupts(100),2);
        p.write(2,100).unwrap();p.write(0,100).unwrap();
        assert_eq!(p.interrupts(103),3);
    }
    #[test]fn mode_four_reload_at_terminal_strobe_keeps_rising_edge(){
        let mut p=start(0x38,3,0);
        // Old strobe is low at clock 4; the new load at 5 coincides with
        // the end of that pulse and must not discard the old IRQ edge.
        p.write(2,4).unwrap();p.write(0,4).unwrap();
        assert_eq!(p.count(4),0);
        assert_eq!(p.interrupts(4),0);
        assert_eq!(p.count(5),2);
        assert_eq!(p.interrupts(5),1);
        assert_eq!(p.interrupts(7),1);
        assert_eq!(p.interrupts(8),2);
    }
    #[test]fn mode_four_accepts_both_single_byte_access_modes(){
        let mut p=Counter0::default();
        p.command(0x18,0).unwrap();p.write(1,0).unwrap();
        assert_eq!(p.read(1),1);assert_eq!(p.interrupts(2),0);assert_eq!(p.interrupts(3),1);
        p.command(0x28,4).unwrap();p.write(1,4).unwrap();
        assert_eq!(p.read(5),1);assert_eq!(p.interrupts(261),1);assert_eq!(p.interrupts(262),2);
    }
    #[test]fn live_reload_takes_effect_at_the_end_of_the_period(){
        // Mode 2, divisor 100 from clock 1: edges at 101, 201, 301...
        let mut p=start(0x34,100,0);
        assert_eq!(p.interrupts(250),2);
        p.write(10,250).unwrap();p.write(0,250).unwrap();
        // Still 100 until 301, then 10 per edge.
        assert_eq!(p.count(300),1);assert_eq!(p.interrupts(300),2);
        assert_eq!(p.interrupts(301),3);assert_eq!(p.count(301),10);assert_eq!(p.interrupts(311),4);assert_eq!(p.interrupts(401),13);
        // Another rewrite of the same count changes nothing; a read settles it.
        p.write(10,405).unwrap();p.write(0,405).unwrap();assert_eq!(p.interrupts(411),14);
        let before=p.interrupts(500);p.read(450);assert_eq!(p.interrupts(500),before);
        // A control word cancels a count still waiting.
        let mut q=start(0x36,100,0);q.write(50,10).unwrap();q.write(0,10).unwrap();
        q.command(0x36,20).unwrap();q.write(30,20).unwrap();q.write(0,20).unwrap();assert_eq!(q.interrupts(21+30*3),q.interrupts(21)+3);
    }
}
