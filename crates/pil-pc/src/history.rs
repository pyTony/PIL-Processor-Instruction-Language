//! Bounded generic DOS CPU dispatch history (opt-in).
//! Neither opcode semantics nor guest-program contents are changed.
use super::*;
use std::collections::VecDeque;
pub const MAX_HISTORY:usize=256;
#[derive(Clone,Debug,Default)]
pub struct History{
    capacity:usize,next:u64,entries:VecDeque<Dispatch>,
    // Opt-in diagnostic only. Retain the approach to a stable one- or
    // two-dispatch loop before the rolling ring fills with repetitions.
    short_run:usize,short_loops:VecDeque<ShortLoop>,
}
#[derive(Clone,Debug)]
struct ShortLoop{
    sites:[(u16,u32,u16);2],
    dispatches:Vec<Dispatch>,
}
impl History{
    pub fn new(capacity:usize)->Self{
        let capacity=capacity.min(MAX_HISTORY);
        Self{capacity,next:0,entries:VecDeque::with_capacity(capacity),..Self::default()}
    }
    pub fn from_env()->Self{
        let n=std::env::var("PIL_DOS_HISTORY").ok()
            .and_then(|v|v.parse::<usize>().ok()).unwrap_or(0);
        Self::new(n)
    }
    pub fn enabled(&self)->bool{self.capacity>0}
    pub fn record(&mut self,mut entry:Dispatch){
        if !self.enabled(){return;}
        entry.sequence=self.next;self.next=self.next.saturating_add(1);
        let n=self.entries.len();
        self.short_run=if n>=2&&entry.same_state(&self.entries[n-2]){
            self.short_run.saturating_add(1)
        }else{0};
        if self.short_run==8{
            let mut sites=[entry.site(),self.entries[n-1].site()];
            sites.sort_unstable();
            // The same loop may resume after an interrupt. Keep the first
            // approach, and bound storage even for many distinct loops.
            if !self.short_loops.iter().any(|capture|capture.sites==sites){
                let dispatches=self.entries.iter().skip(n.saturating_sub(63))
                    .cloned().chain(std::iter::once(entry.clone())).collect();
                if self.short_loops.len()==8{self.short_loops.pop_front();}
                self.short_loops.push_back(ShortLoop{sites,dispatches});
            }
        }
        if n==self.capacity{self.entries.pop_front();}
        self.entries.push_back(entry);
    }
    /// Bounded pre-dispatch history of observed stable short loops; not a
    /// claim that the guest is stuck (interrupts can still end a busy wait).
    pub fn short_loops_json(&self)->String{
        let captures=self.short_loops.iter().map(|capture|{
            let dispatches=capture.dispatches.iter().map(Dispatch::json).collect::<Vec<_>>().join(",");
            format!(r#"{{"dispatches":[{dispatches}]}}"#)
        }).collect::<Vec<_>>().join(",");
        format!("[{captures}]")
    }
    pub fn json(&self)->String{
        format!("[{}]",self.entries.iter().map(Dispatch::json).collect::<Vec<_>>().join(","))
    }
    pub fn capacity(&self)->usize{self.capacity}
    /// Most recent dispatches, chronological and capped at the requested size.
    pub fn recent_json(&self,count:usize)->String{
        let skip=self.entries.len().saturating_sub(count);
        format!("[{}]",self.entries.iter().skip(skip).map(Dispatch::json).collect::<Vec<_>>().join(","))
    }
    #[cfg(any(test,feature="test-support"))]
    pub fn len(&self)->usize{self.entries.len()}
}
/// Bounded raw stack sample in little-endian words, using the active
/// mappings without architectural memory accesses. Eighteen words cover
/// the nine dwords of a protected-mode IRETD frame returning to V86.
pub fn sample_return_stack<F>(p:&Machine<F>)->Vec<u16>{
    use crate::address::SegmentAccess;
    let stack=MemoryContext{segment:SegmentRegister::Ss,cache:p.image.segments[2]};
    let mask=if matches!(stack.cache.access,SegmentAccess::Data{big:true,..}){u32::MAX}else{0xffff};
    let mut words=Vec::with_capacity(18);
    for i in 0..18u32{
        let offset=p.cpu.regs[4].wrapping_add(i*2)&mask;
        let Ok(at)=stack.translate(offset,MemWidth::Word,false,p.cpu.eip)else{break;};
        let (Some(lo),Some(hi))=(p.ram.diagnostic_ram_byte(at),p.ram.diagnostic_ram_byte(at.wrapping_add(1)))else{break;};
        words.push(u16::from_le_bytes([lo,hi]));
    }
    words
}

/// Pre-dispatch snapshot. It may be repeated by interrupt/retry, and
/// presence here does not prove the instruction retired.
#[derive(Clone,Debug)]
pub struct Dispatch{
    sequence:u64,cs:u16,eip:u32,bytes:[u8;8],length:usize,
    registers:[u32;8],selectors:[u16;6],eflags:u32,msw:u16,
    return_stack:Option<Vec<u16>>,
}
impl Dispatch{
    fn site(&self)->(u16,u32,u16){(self.cs,self.eip,self.msw)}
    fn same_state(&self,other:&Self)->bool{
        self.site()==other.site()&&self.bytes==other.bytes&&self.length==other.length
            &&self.registers==other.registers&&self.selectors==other.selectors
            &&self.eflags==other.eflags&&self.return_stack==other.return_stack
    }
    pub fn capture<F>(p:&Machine<F>)->Self{
        let mut bytes=[0u8;8];let mut length=0;
        for n in (1..=8).rev(){
            if let Ok(raw)=p.image.fetch_signature(&p.ram,p.cpu.eip,n){
                bytes[..n as usize].copy_from_slice(&raw[..n as usize]);
                length=n as usize;break;
            }
        }
        // Only sample IRET/IRETD in protected mode, and only while
        // history is enabled. Skip legacy prefixes, not arbitrary bytes.
        let opcode=bytes[..length].iter().copied().find(|&b|
            !matches!(b,0x26|0x2e|0x36|0x3e|0x64|0x65|0x66|0x67|0xf0|0xf2|0xf3));
        let return_stack=(!p.image.real_mode&&p.history.enabled()&&opcode==Some(0xcf))
            .then(||sample_return_stack(p));
        Self{sequence:0,cs:p.selectors[1],eip:p.cpu.eip,
             bytes,length,registers:p.cpu.regs,selectors:p.selectors,
             eflags:p.cpu.eflags,msw:p.image.msw,return_stack}
    }
    pub fn json(&self)->String{
        let bytes=self.bytes[..self.length].iter()
            .map(|v|format!("{v:02X}")).collect::<Vec<_>>().join(" ");
        let stack=self.return_stack.as_ref().map_or_else(String::new,|words|
            format!(r#","return_stack_words":{words:?}"#));
        format!(r#"{{"sequence":{},"location":"{:04X}:{:04X}","instruction_bytes":{},"registers":{:?},"selectors":{:?},"eflags":{},"msw":{}{stack}}}"#,
            self.sequence,self.cs,self.eip,super::json_quote(&bytes),
            self.registers,self.selectors,self.eflags,self.msw)
    }
}

/// Optional, bounded record of emulated DOS/BIOS service calls.
/// This is independent of CPU dispatch history, so native block execution
/// remains available while service tracing is enabled.
#[derive(Clone,Debug,Default)]
pub struct ServiceTrace{
    next:u64,
    entries:VecDeque<ServiceCall>,
    video_modes:VecDeque<ServiceCall>,
    vbe_calls:VecDeque<ServiceCall>,
    memory_calls:VecDeque<MemoryCall>,
    enabled:bool,
}
#[derive(Clone,Debug)]
struct MemoryCall{
    call:ServiceCall,psp:u16,result_bx:u16,largest:Option<u16>,completed:bool,
}
#[derive(Clone,Debug)]
struct ServiceCall{
    sequence:u64,vector:u8,cs:u16,ip:u32,
    ax:u16,bx:u16,cx:u16,dx:u16,ds:u16,es:u16,
    result_ax:u16,carry:bool,video_mode:Option<u8>,
}
impl ServiceTrace{
    const CAPACITY:usize=256;
    pub fn enable(&mut self){self.enabled=true;self.entries.clear();self.video_modes.clear();self.vbe_calls.clear();self.memory_calls.clear();self.next=0;}
    pub fn disable(&mut self){self.enabled=false;self.entries.clear();self.video_modes.clear();self.vbe_calls.clear();self.memory_calls.clear();}
    pub fn enabled(&self)->bool{self.enabled}
    pub fn record<F>(&mut self,p:&Machine<F>,vector:u8,site:(u16,u32),before:[u16;6]){
        if !self.enabled{return;}
        let entry=ServiceCall{
            sequence:self.next,vector,cs:site.0,ip:site.1,
            ax:before[0],bx:before[1],cx:before[2],dx:before[3],
            ds:before[4],es:before[5],
            result_ax:p.cpu.regs[0] as u16,carry:p.cpu.eflags&1!=0,
            video_mode:p.ram.load(0x449,MemWidth::Byte).ok().map(|v|v as u8),
        };
        self.next=self.next.saturating_add(1);
        if self.entries.len()==Self::CAPACITY{self.entries.pop_front();}
        self.entries.push_back(entry.clone());
        // High-frequency keyboard and DOS polling can otherwise evict the
        // mode switches that explain a graphics/text transition.
        // Retain VBE discovery and mode-info calls independently of the
        // ordinary ring, including BIOS-reported failure status in AX.
        if vector==0x10 && entry.ax>>8==0x4f{
            if self.vbe_calls.len()==Self::CAPACITY{self.vbe_calls.pop_front();}
            self.vbe_calls.push_back(entry.clone());
        }
        if vector==0x10 && (entry.ax>>8==0||entry.ax==0x4f02) {
            if self.video_modes.len()==64{self.video_modes.pop_front();}
            self.video_modes.push_back(entry);
        }
    }
    /// Retain the just-recorded allocation or driver probe across input polling.
    pub fn retain_memory_call(&mut self,psp:u16,result_bx:u16,largest:Option<u16>,completed:bool){
        let Some(call)=self.entries.back().cloned() else{return};
        if self.memory_calls.len()==128{self.memory_calls.pop_front();}
        self.memory_calls.push_back(MemoryCall{call,psp,result_bx,largest,completed});
    }
    pub fn json(&self)->String{
        if !self.enabled{return r#"{"enabled":false}"#.to_string();}
        let call_json=|e:&ServiceCall|format!(
            r#"{{"sequence":{},"vector":"{:02X}","location":"{:04X}:{:04X}","ax":{},"bx":{},"cx":{},"dx":{},"ds":{},"es":{},"result_ax":{},"carry":{},"video_mode":{}}}"#,
            e.sequence,e.vector,e.cs,e.ip,e.ax,e.bx,e.cx,e.dx,e.ds,e.es,e.result_ax,
            e.carry,e.video_mode.map_or_else(||"null".to_string(),|v|v.to_string())
        );
        let entries=self.entries.iter().map(&call_json).collect::<Vec<_>>().join(",");
        let vbe=self.vbe_calls.iter().map(&call_json).collect::<Vec<_>>().join(",");
        let modes=self.video_modes.iter().map(|e|format!(r#"{{"sequence":{},"location":"{:04X}:{:04X}","ax":{},"video_mode":{}}}"#,e.sequence,e.cs,e.ip,e.ax,e.video_mode.map_or_else(||"null".to_string(),|v|v.to_string()))).collect::<Vec<_>>().join(",");
        let memory=self.memory_calls.iter().map(|m|{
            let e=&m.call;
            let largest=m.largest.map_or_else(||"null".to_string(),|v|v.to_string());
            format!(r#"{{"sequence":{},"vector":"{:02X}","location":"{:04X}:{:04X}","psp":"{:04X}","ax":{},"bx":{},"es":{},"completed":{},"result_ax":{},"result_bx":{},"carry":{},"largest_free_paragraphs":{largest}}}"#,
                e.sequence,e.vector,e.cs,e.ip,m.psp,e.ax,e.bx,e.es,m.completed,e.result_ax,m.result_bx,e.carry)
        }).collect::<Vec<_>>().join(",");
        format!(r#"{{"enabled":true,"capacity":{},"total":{},"calls":[{}],"video_mode_calls":[{}],"vbe_calls":[{vbe}],"memory_calls":[{memory}]}}"#,Self::CAPACITY,self.next,entries,modes)
    }
}

/// Fixed-capacity snapshot of a CPU control, mode or code-segment transition.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Transition{
    pub seq:u64,
    pub instructions:u64,
    pub kind:&'static str,
    pub vector:Option<u8>,
    pub from_cs:u16,
    pub from_eip:u32,
    pub from_msw:u16,
    pub from_real_mode:bool,
    pub to_cs:u16,
    pub to_eip:u32,
    pub to_msw:u16,
    pub to_real_mode:bool,
    pub ss:u16,
    pub sp:u32,
    pub eflags:u32,
}
impl Transition{
    pub fn json(&self)->String{
        let vector=self.vector.map_or_else(||"null".to_string(),|v|v.to_string());
        format!(
            r#"{{"seq":{},"ins":{},"kind":"{}","vector":{},"from":"{:04X}:{:04X}","from_msw":{},"from_real_mode":{},"to":"{:04X}:{:04X}","to_msw":{},"to_real_mode":{},"ss":{},"sp":{},"eflags":{}}}"#,
            self.seq,self.instructions,self.kind,vector,
            self.from_cs,self.from_eip,self.from_msw,self.from_real_mode,
            self.to_cs,self.to_eip,self.to_msw,self.to_real_mode,
            self.ss,self.sp,self.eflags
        )
    }
}

/// Zero-allocation ring buffer of recent mode/IRQ/exception transitions and far CS changes.
#[derive(Clone,Debug)]
pub struct TransitionRing{
    seq:u64,
    events:[Option<Transition>;64],
    events_head:usize,
    cs_changes:[Option<Transition>;32],
    cs_head:usize,
}
impl Default for TransitionRing{
    fn default()->Self{
        Self{
            seq:0,
            events:[None;64],
            events_head:0,
            cs_changes:[None;32],
            cs_head:0,
        }
    }
}
impl TransitionRing{
    #[inline]
    pub fn record_event(&mut self,mut t:Transition){
        t.seq=self.seq;
        self.seq=self.seq.wrapping_add(1);
        self.events[self.events_head]=Some(t);
        self.events_head=(self.events_head+1)%self.events.len();
    }
    #[inline]
    pub fn record_cs(&mut self,mut t:Transition){
        t.seq=self.seq;
        self.seq=self.seq.wrapping_add(1);
        self.cs_changes[self.cs_head]=Some(t);
        self.cs_head=(self.cs_head+1)%self.cs_changes.len();
    }
    fn ring_json<const N:usize>(ring:&[Option<Transition>;N],head:usize)->String{
        let mut items=Vec::with_capacity(N);
        for offset in 0..N{
            if let Some(t)=&ring[(head+offset)%N]{items.push(t.json());}
        }
        format!("[{}]",items.join(","))
    }
    pub fn events_json(&self)->String{Self::ring_json(&self.events,self.events_head)}
    pub fn cs_changes_json(&self)->String{Self::ring_json(&self.cs_changes,self.cs_head)}
}

#[cfg(test)]
mod transition_tests{
    use super::*;
    #[test]
    fn transition_ring_wraps_in_chronological_order(){
        let mut ring=TransitionRing::default();
        for i in 0..70u32{
            ring.record_event(Transition{
                seq:0,instructions:u64::from(i),kind:"irq",vector:Some(8),
                from_cs:0x100,from_eip:i,from_msw:0x11,from_real_mode:false,
                to_cs:0x200,to_eip:0,to_msw:0x10,to_real_mode:true,
                ss:0x300,sp:0x400,eflags:0x202,
            });
        }
        for i in 0..40u32{
            ring.record_cs(Transition{
                seq:0,instructions:100+u64::from(i),kind:"far_cs",vector:None,
                from_cs:0x10,from_eip:i,from_msw:0x11,from_real_mode:false,
                to_cs:0x20,to_eip:i+1,to_msw:0x11,to_real_mode:false,
                ss:0x30,sp:0x40,eflags:0x2,
            });
        }
        let events=ring.events_json();
        assert!(events.starts_with(r#"[{"seq":6,"ins":6,"#),"{events}");
        assert!(events.ends_with("}]"),"{events}");
        assert!(events.contains(r#""seq":69,"ins":69,"kind":"irq","vector":8,"#));
        assert!(!events.contains(r#""seq":5,"#));

        let cs=ring.cs_changes_json();
        assert!(cs.starts_with(r#"[{"seq":78,"ins":108,"#),"{cs}");
        assert!(cs.contains(r#""seq":109,"ins":139,"kind":"far_cs","vector":null,"#));
        assert!(!cs.contains(r#""seq":77,"#));
    }
}
