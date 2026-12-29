//! Engine-owned stop diagnostics; never writes to the JSON protocol stream.
use super::*;
use std::io::Write;
pub(super) fn quote(text:&str)->String{session::quote(text)}
pub(super) fn diagnostic(p:&Loaded)->String{
    let mut bytes=Vec::new();
    for n in 1..=15{match bytes_at(p,n){Ok(b)=>bytes.push(b[n as usize-1]),Err(_)=>break}}
    format!("\"cpu_model\":{},\"cs\":{},\"eip\":{},\"location\":\"{:04X}:{:04X}\",\"instruction_bytes\":{},\"registers\":{:?},\"selectors\":{:?},\"eflags\":{},\"msw\":{},\"control_registers\":[{},{},{}]",
        quote(p.image.cpu_model.name()),p.selectors[1],p.cpu.eip,p.selectors[1],p.cpu.eip,quote(&bytes.iter().map(|b|format!("{b:02X}")).collect::<Vec<_>>().join(" ")),p.cpu.regs,p.selectors,p.cpu.eflags,p.image.msw,p.image.segment_state().machine_status(),p.image.controls[0],p.image.controls[1])
}
/// Freeze diagnostic context before delivering an exception changes registers,
/// stack, or execution mode. The larger trace is opt-in and excludes routine
/// page faults. Keep the existing flat diagnostic keys for log consumers.
pub(super) fn exception_diagnostic(p:&Loaded,vector:u8)->String{
    let mut out=diagnostic(p);
    if vector==14{return out;}
    use std::fmt::Write as _;
    let stack_words=if p.image.paging&&p.history.enabled(){history::sample_return_stack(p)}else{sample_stack_words(p)};
    let _=write!(out,r#","pre_fault":{{"cs_cache":{},"stack_words":{:?},"stack_sample_available":{},"vm86":{},"history_enabled":{},"history_capacity":{}"#,
        cs_cache_json(p),stack_words,!p.image.paging||!stack_words.is_empty(),p.image.segment_state().v86(),p.history.enabled(),p.history.capacity());
    // String and stack faults also depend on hidden data-segment caches;
    // a real-mode selector alone cannot distinguish a flat unreal-mode cache.
    let caches=p.image.segments.iter().map(|cache|format!(
        r#"{{"base":{},"limit":{},"access":{}}}"#,
        cache.base,cache.limit,quote(&format!("{:?}",cache.access))
    )).collect::<Vec<_>>().join(",");
    let _=write!(out,r#","segment_caches":[{caches}]"#);
    if p.history.enabled(){
        // The instruction fetch above already establishes the access.
        // Record its backing bus address as well as the visible CS:EIP.
        // Do not probe a page when the fault was outside the CS limit.
        let physical=if p.cpu.eip<=p.image.segments[1].limit{
            let linear=p.image.segments[1].base.wrapping_add(p.cpu.eip);
            p.ram.translate(linear,false).ok().map(|at|p.ram.physical_address(at))
        }else{None};
        let address=physical.map_or_else(||"null".to_string(),|at|at.to_string());
        let _=write!(out,r#","paging":{},"instruction_physical":{address}"#,p.image.paging);
        let _=write!(out,r#","dispatches":{},"transitions":{},"recent_cs":{}"#,
            p.history.recent_json(32),p.transitions.events_json(),p.transitions.cs_changes_json());
    }
    out.push('}');
    out
}
/// Fault-specific context must use the pending CR2 value, not the old
/// CR2 register in the generic pre-delivery record. Opt in with the same
/// instruction history used by live snapshots; ordinary demand paging
/// otherwise keeps the existing compact diagnostics.
pub(super) fn page_fault(p:&Loaded,address:u32,code:u16,out:&mut String){
    if !p.history.enabled(){return;}
    use std::fmt::Write as _;
    let (pde,pte)=p.ram.diagnostic_page_entries(address);
    let json_entry=|entry:Option<u32>|entry.map_or_else(||"null".to_string(),|n|n.to_string());
    let _=write!(out,r#","page_fault":{{"cr2":{address},"cr3":{},"error_code":{code},"pde":{},"pte":{},"vm86":{},"cpl":{},"cs_cache":{},"dispatches":{},"transitions":{},"recent_cs":{}}}"#,
        p.image.controls[1],json_entry(pde),json_entry(pte),p.image.segment_state().v86(),
        p.image.segment_state().cpl(),cs_cache_json(p),p.history.recent_json(32),
        p.transitions.events_json(),p.transitions.cs_changes_json());
}

fn cs_cache_json(p:&Loaded)->String{
    use crate::address::SegmentAccess;
    let cs=p.image.segments[1];
    let dpl=match cs.access{
        SegmentAccess::Data{dpl,..}|SegmentAccess::Code{dpl,..}=>dpl,
        _=>0,
    };
    format!(r#"{{"base":{},"limit":{},"real_mode":{},"default_32":{},"dpl":{dpl}}}"#,
        cs.base,cs.limit,p.image.real_mode,cs.default_32())
}
fn sample_stack_words(p:&Loaded)->Vec<u16>{
    use crate::address::SegmentAccess;
    let state=p.image.segment_state();
    if state.paging{return Vec::new();}
    let byte=|at|p.ram.bytes().get(p.ram.physical_address(at) as usize).copied();
    let stack=MemoryContext{segment:SegmentRegister::Ss,cache:state.segments[2]};
    let big=matches!(stack.cache.access,SegmentAccess::Data{big:true,..});
    let mask=if big{u32::MAX}else{0xffff};
    let mut words=Vec::with_capacity(16);
    for i in 0..16u32{
        let offset=p.cpu.regs[4].wrapping_add(i*2)&mask;
        let Ok(at)=stack.translate(offset,MemWidth::Word,false,p.cpu.eip) else{break};
        let (Some(lo),Some(hi))=(byte(at),byte(at.wrapping_add(1))) else{break};
        words.push(u16::from_le_bytes([lo,hi]));
    }
    words
}
pub(crate) struct Logger{path:String,program:String,last:Option<String>}
impl Logger{
    pub fn new(path:&str,program:&str)->Self{Self{path:path.into(),program:program.into(),last:None}}
    pub fn record(&mut self,p:&Loaded,status:&str,detail:&str,steps:usize,exceptions:&[ExceptionSite],exception_count:usize){
        if self.path.is_empty(){return;}
        let sites=exceptions.iter().map(|s|format!("{{\"vector\":{},\"detail\":{},{}}}",s.vector,quote(&s.detail),s.diagnostic)).collect::<Vec<_>>().join(",");
        let recent=if p.history.enabled(){format!(r#","recent_dispatches":{}"#,p.history.json())}else{String::new()};
        let stack_words=sample_stack_words(p);
        let body=format!(
            "\"status\":{},\"detail\":{},\"steps\":{steps},\"program\":{},{},\"cs_cache\":{},\"stack_words\":{:?},\"exception_count\":{exception_count},\"exceptions\":[{sites}],\"transitions\":{},\"recent_cs\":{}{recent}",
            quote(status),quote(detail),quote(&self.program),diagnostic(p),cs_cache_json(p),stack_words,p.transitions.events_json(),p.transitions.cs_changes_json()
        );
        if self.last.as_ref()==Some(&body){return;}
        self.last=Some(body.clone());
        let time=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
        let line=format!("{{\"time_unix_ms\":{time},{body}}}\n");
        if let Err(e)=std::fs::OpenOptions::new().create(true).append(true).open(&self.path).and_then(|mut f|f.write_all(line.as_bytes())){eprintln!("Cannot write stop log {}: {e}",self.path);}
    }
    /// Record a delivered architectural exception (such as `#UD` caught by a
    /// protected-mode OS) without stopping the session.
    pub fn record_exception(&mut self,site:&ExceptionSite,steps:usize){
        if self.path.is_empty(){return;}
        let name=crate::interrupt::name(site.vector);
        let body=format!("\"status\":\"exception\",\"vector\":{},\"name\":{},\"detail\":{},\"steps\":{steps},\"program\":{},{}",
            site.vector,quote(name),quote(&site.detail),quote(&self.program),site.diagnostic);
        if self.last.as_ref()==Some(&body){return;}
        self.last=Some(body.clone());
        let time=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
        let line=format!("{{\"time_unix_ms\":{time},{body}}}\n");
        if let Err(e)=std::fs::OpenOptions::new().create(true).append(true).open(&self.path).and_then(|mut f|f.write_all(line.as_bytes())){eprintln!("Cannot write stop log {}: {e}",self.path);}
    }
}

/// Sample RAM before delivery overwrites the stack. Avoid page walks, TLB
/// fills and device reads. IDT errors and #GP(0) do not name a segment.
pub(super) fn selector_fault(p:&Loaded,code:u16,out:&mut String){
    use crate::address::SegmentAccess;
    use std::fmt::Write as _;
    let state=p.image.segment_state();
    if code&2!=0 || code&!3==0 || state.paging || state.v86(){return;}
    let byte=|at|p.ram.bytes().get(p.ram.physical_address(at) as usize).copied();
    let (table,base,limit)=if code&4==0{
        ("GDT",state.tables[0].1,u32::from(state.tables[0].0))
    }else{
        ("LDT",state.ldt_tr[0].base,state.ldt_tr[0].limit)
    };
    let address=state.descriptor_address(code);
    let descriptor=address.and_then(|at|{
        (0..8).map(|i|byte(at.wrapping_add(i))).collect::<Option<Vec<_>>>()
    }).map_or_else(||"null".into(),|bytes|format!("{bytes:?}"));
    let stack=MemoryContext{segment:SegmentRegister::Ss,cache:state.segments[2]};
    let big=matches!(stack.cache.access,SegmentAccess::Data{big:true,..});
    let mask=if big{u32::MAX}else{0xffff};
    let mut words=Vec::new();
    for i in 0..8{
        let offset=p.cpu.regs[4].wrapping_add(i*2)&mask;
        let Ok(at)=stack.translate(offset,MemWidth::Word,false,p.cpu.eip) else{break};
        let (Some(lo),Some(hi))=(byte(at),byte(at.wrapping_add(1))) else{break};
        words.push(u16::from_le_bytes([lo,hi]));
    }
    let _=write!(out,r#","selector_fault":{{"error_code":{code},"cpl":{},"table":"{table}","base":{base},"limit":{limit},"index":{},"entry_addressable":{},"descriptor_bytes":{descriptor},"stack_32":{big},"stack_words":{words:?}}}"#,state.cpl(),code>>3,address.is_some());
}
