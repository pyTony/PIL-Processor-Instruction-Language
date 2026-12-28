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

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn page_fault_context_uses_pending_address_and_does_not_walk_guest_pages(){
        let mut p=load(&[0x90],"PAGE.COM").unwrap();
        p.image.controls=[0xdeadbeef,0x1000];
        p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
        p.ram.store(0x200c,MemWidth::Dword,0).unwrap();
        p.image.paging=true;
        p.ram.set_paging(Some(crate::memory::Paging{directory:0x1000,user:true,wp:true}));
        let mut out=String::new();
        page_fault(&p,0x3000,6,&mut out);
        assert!(out.is_empty());
        p.history=history::History::new(32);
        page_fault(&p,0x3000,6,&mut out);
        assert!(out.contains(r#""page_fault":{"cr2":12288,"cr3":4096,"error_code":6,"pde":8199,"pte":0"#),"{out}");
        assert!(!p.ram.tlb_contains(0x3000));
        assert_eq!(p.ram.load_physical_byte(0x1000).unwrap(),7);
        assert_eq!(p.ram.load_physical_byte(0x200c).unwrap(),0);
        out.clear();
        page_fault(&p,0x400000,4,&mut out);
        assert!(out.contains(r#""pde":0,"pte":null"#),"{out}");
    }

    #[test]
    fn selector_context_preserves_rpl_and_observes_table_and_stack_limits(){
        let mut p=load(&[0x1f],"POP.COM").unwrap();
        p.image.real_mode=false;
        p.image.tables[0]=(15,0x500);
        p.ram.store(0x508,MemWidth::Word,0x1234).unwrap();
        p.image.segments[2]=SegmentCache{limit:0x101,..SegmentCache::real_mode(0)};
        p.cpu.regs[4]=0x12340100;
        p.ram.store(0x100,MemWidth::Word,11).unwrap();
        let mut out=String::new();
        selector_fault(&p,8,&mut out);
        assert!(out.contains(r#""descriptor_bytes":[52, 18, 0, 0, 0, 0, 0, 0]"#),"{out}");
        assert!(out.contains(r#""stack_words":[11]"#));
        out.clear();
        p.image.tables[0].0=14;
        selector_fault(&p,8,&mut out);
        assert!(out.contains(r#""entry_addressable":false,"descriptor_bytes":null"#));
        out.clear();
        selector_fault(&p,0,&mut out);
        selector_fault(&p,10,&mut out);
        assert!(out.is_empty());
        p.image.ldt_tr[0].selector=16;
        p.image.ldt_tr[0].base=0x508;
        p.image.ldt_tr[0].limit=7;
        selector_fault(&p,4,&mut out);
        assert!(out.contains(r#""table":"LDT""#));
        assert!(out.contains(r#""index":0,"entry_addressable":true,"descriptor_bytes":[52, 18,"#));
        out.clear();
        p.image.paging=true;
        selector_fault(&p,8,&mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn vm86_exception_keeps_pre_delivery_boundary_history(){
        let mut p=load(&[0x90],"BOUNDARY.COM").unwrap();
        p.image.real_mode=false;
        p.image.msw|=1;
        p.cpu.eflags|=0x20000;
        p.image.segments[1]=SegmentCache::v86(p.selectors[1]);
        p.image.segments[2]=SegmentCache::v86(p.selectors[2]);
        p.cpu.regs[4]=0x100;
        let ss=p.image.segments[2].base;
        p.ram.store(ss+0x100,MemWidth::Word,0x1234).unwrap();
        p.history=history::History::new(32);
        p.cpu.eip=0xffff;
        let dispatch=history::Dispatch::capture(&p);
        p.history.record(dispatch);
        p.cpu.eip=0x10000;
        let site=ExceptionSite::capture(&p,13,"boundary");
        // Simulate subsequent handler execution and ring replacement.
        p.history=history::History::default();
        p.cpu.eip=0x100;
        p.cpu.eflags&=!0x20000;
        p.ram.store(ss+0x100,MemWidth::Word,0x5678).unwrap();
        let d=&site.diagnostic;
        assert!(d.contains(r#""eip":65536"#),"{d}");
        assert!(d.contains(r#""limit":65535"#),"{d}");
        assert!(d.contains(r#""stack_words":[4660,"#),"{d}");
        assert!(d.contains(r#""vm86":true"#),"{d}");
        assert!(d.contains(r#""segment_caches":[{"base":"#),"{d}");
        assert!(d.contains(r#":FFFF""#),"{d}");
        assert!(d.contains(r#""dispatches":[{"sequence":0"#),"{d}");
        assert!(!ExceptionSite::capture(&p,14,"page fault").diagnostic.contains("pre_fault"));
        assert!(!ExceptionSite::capture(&p,13,"no history").diagnostic.contains(r#""dispatches""#));
    }

    #[test]
    fn paged_vm86_iret_history_records_cross_page_stack_without_marking_it(){
        let mut p=load(&[0x90],"FRAME.COM").unwrap();
        p.image.real_mode=false;
        p.image.msw|=1;
        p.image.paging=true;
        p.cpu.eflags|=0x20000;
        p.selectors[1]=0x500;
        p.selectors[2]=0x300;
        p.image.selectors[1]=0x500;
        p.image.selectors[2]=0x300;
        p.image.segments[1]=SegmentCache::v86(0x500);
        p.image.segments[2]=SegmentCache::v86(0x300);
        p.cpu.eip=0;
        p.cpu.regs[4]=0xffc;
        p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
        for (index,entry) in [(3,0x8007),(4,0x9007),(5,0xa007)]{
            p.ram.store(0x2000+index*4,MemWidth::Dword,entry).unwrap();
        }
        p.ram.store(0x8ffc,MemWidth::Word,0x1234).unwrap();
        p.ram.store(0x8ffe,MemWidth::Word,0x5678).unwrap();
        p.ram.store(0x9000,MemWidth::Word,0x3202).unwrap();
        p.ram.store(0xa000,MemWidth::Byte,0xcf).unwrap();
        // The instruction fetch guard uses the translated physical address.
        p.image.system[0]=(0xa000,0xb000);
        p.ram.set_paging(Some(crate::memory::Paging{directory:0x1000,user:true,wp:true}));
        p.history=history::History::new(32);
        let dispatch=history::Dispatch::capture(&p);
        assert!(dispatch.json().contains(r#""return_stack_words":[4660, 22136, 12802,"#),"{}",dispatch.json());
        assert!(!p.ram.tlb_contains(0x3ffc));
        assert!(!p.ram.tlb_contains(0x4000));
        p.history.record(dispatch);
        let d=exception_diagnostic(&p,13);
        assert!(d.contains(r#""stack_words":[4660, 22136, 12802,"#),"{d}");
        assert!(d.contains(r#""stack_sample_available":true"#),"{d}");
        assert!(!p.ram.tlb_contains(0x3ffc));
        assert!(!p.ram.tlb_contains(0x4000));
        p.history=history::History::default();
        assert!(!history::Dispatch::capture(&p).json().contains("return_stack_words"));
        assert!(exception_diagnostic(&p,13).contains(r#""stack_sample_available":false"#));
    }

    #[test]
    fn same_cs_vm86_transition_is_not_lost(){
        let mut p=load(&[0x90],"MODE.COM").unwrap();
        p.image.real_mode=false;
        p.image.msw|=1;
        let before=(p.selectors[1],p.cpu.eip,p.image.msw,p.image.real_mode,false);
        p.cpu.eflags|=0x20000;
        super::super::note_step_transition(&mut p,before);
        assert!(p.transitions.events_json().contains(r#""kind":"vm86_enter""#));
        let before=(p.selectors[1],p.cpu.eip,p.image.msw,p.image.real_mode,true);
        p.cpu.eflags&=!0x20000;
        super::super::note_step_transition(&mut p,before);
        assert!(p.transitions.events_json().contains(r#""kind":"vm86_leave""#));
    }

    #[test]
    fn fatal_stop_record_includes_cs_cache_stack_words_and_transitions(){
        let mut p=load(&[0x90],"STOP.COM").unwrap();
        p.image.segments[1]=SegmentCache{
            base:0x1230,limit:0x0fff,
            access:crate::address::SegmentAccess::Code{readable:true,conforming:false,big:false,dpl:2},
        };
        p.image.real_mode=false;
        let ss_base=p.image.segments[2].base;
        p.cpu.regs[4]=0x100;
        p.ram.store(ss_base+0x100,MemWidth::Word,0x1111).unwrap();
        p.ram.store(ss_base+0x102,MemWidth::Word,0x2222).unwrap();
        p.transitions.record_event(pil_pc::history::Transition{
            seq:0,instructions:42,kind:"mode_change",vector:None,
            from_cs:0x0080,from_eip:0x10,from_msw:0x11,from_real_mode:false,
            to_cs:0x0123,to_eip:0x20,to_msw:0x10,to_real_mode:true,
            ss:0x0200,sp:0x100,eflags:0x202,
        });
        p.transitions.record_cs(pil_pc::history::Transition{
            seq:0,instructions:40,kind:"far_cs",vector:None,
            from_cs:0x0010,from_eip:1,from_msw:0x11,from_real_mode:false,
            to_cs:0x0080,to_eip:2,to_msw:0x11,to_real_mode:false,
            ss:0x0200,sp:0x100,eflags:0x202,
        });
        let path=std::env::temp_dir().join(format!("pil-stoplog-test-{}.jsonl",std::process::id()));
        let _=std::fs::remove_file(&path);
        let mut logger=Logger::new(path.to_str().unwrap(),"STOP.COM");
        logger.record(&p,"stopped","test fault",42,&[],0);
        let written=std::fs::read_to_string(&path).unwrap();
        let _=std::fs::remove_file(&path);
        assert!(written.contains(r#""cs_cache":{"base":4656,"limit":4095,"real_mode":false,"default_32":false,"dpl":2}"#),"{written}");
        assert!(written.contains(r#""stack_words":[4369, 8738,"#),"{written}");
        assert!(written.contains(r#""transitions":[{"seq":0,"ins":42,"kind":"mode_change","#),"{written}");
        assert!(written.contains(r#""recent_cs":[{"seq":1,"ins":40,"kind":"far_cs","#),"{written}");
    }
}
