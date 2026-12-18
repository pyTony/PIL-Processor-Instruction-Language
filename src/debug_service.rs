//! Local stdin command / NDJSON snapshot adapter for the existing debugger.
//! No CPU implementation lives in the frontend. One bounded command per reply.
use super::*;
use std::fmt::Write as _;
use std::io::Read;
const MAX_LINE:usize=4096;
const MAX_QUANTUM:usize=256;
const MAX_HISTORY:usize=65536;
fn budget(d:&Debugger,n:usize)->Result<usize,String>{
 let left=MAX_HISTORY.saturating_sub(d.tx_events.len());
 if left==0{return Err("service guest-output history limit reached; reset or load a program".into());}
 Ok(n.min(left))
}
fn quote(text:&str)->String{
 let mut out=String::from("\"");for c in text.chars(){match c{'"'=>out.push_str("\\\""),'\\'=>out.push_str("\\\\"),'\n'=>out.push_str("\\n"),'\r'=>out.push_str("\\r"),'\t'=>out.push_str("\\t"),c if c<' '=>{write!(out,"\\u{:04x}",c as u32).unwrap();},c=>out.push(c)}}out.push('"');out
}
fn numbers<T:ToString>(values:impl IntoIterator<Item=T>)->String{format!("[{}]",values.into_iter().map(|v|v.to_string()).collect::<Vec<_>>().join(","))}
fn status(stop:&Stop)->&'static str{match stop{Stop::Advanced=>"stepped",Stop::Budget(_)=>"budget",Stop::Breakpoint(_)=>"breakpoint",Stop::WaitingRx(_)=>"waiting_rx",Stop::TxBlocked(_)=>"tx_blocked",Stop::Halt(_)=>"halt",Stop::Fault(_)=>"fault",Stop::Decode{..}=>"decode",Stop::MissingInstruction(_)=>"missing_instruction"}}
fn dump(d:&Debugger,at:u32,size:usize)->String{
 let available=d.ram.bytes().len().saturating_sub(at as usize).min(size);
 if available==0{return "outside RAM".into();}
 d.dump_memory(at,available as u64,super::super::memory::MemWidth::Byte,false).unwrap_or_else(|e|e)
}
fn follow_memory_view(d:&Debugger,view:&mut u32){
 if let Some((access,_,_))=d.active_memory_effect(){
  if !access.is_stack{
   let end=access.address.saturating_add(u32::from(access.bytes));
   if access.address<*view || end>view.saturating_add(64){
    let max_start=d.ram.bytes().len().saturating_sub(64) as u32;
    *view=(access.address & !0x3f).min(max_start);
   }
  }
 }
}
fn memory_effect_json(d:&Debugger)->String{
 match (d.active_memory_effect(),d.format_memory_effect()){
  (Some((access,stage,raw)),Some(summary))=>format!("{{\"address\":{},\"bytes\":{},\"write\":{},\"is_stack\":{},\"stage\":{},\"raw\":{},\"summary\":{}}}",access.address,access.bytes,access.write,access.is_stack,quote(stage),numbers(raw.iter()),quote(&summary)),
  _=>"null".into(),
 }
}
fn reply(d:&Debugger,seq:u64,ok:bool,quit:bool,text:&str,kind:&str,bytes:&[u8],view:u32)->String{
 let selectors=d.image.as_ref().map(|i|i.selectors).unwrap_or([0;6]);
 let segments=d.image.as_ref().map(|image|image.segments.iter().enumerate().map(|(n,s)|format!("{}={:04x} base={:08x} limit={:08x}",["ES","CS","SS","DS","FS","GS"][n],image.selectors[n],s.base,s.limit)).collect::<Vec<_>>().join("\n")).unwrap_or_else(||"no loaded binary".into());
 let stack=d.image.as_ref().and_then(|i|{let ss=i.segments[2];let big=matches!(ss.access,super::super::address::SegmentAccess::Data{big:true,..});ss.base.checked_add(if big{d.cpu.regs[4]}else{d.cpu.regs[4]&0xffff})}).unwrap_or(d.cpu.regs[4]);
 let listing_start=if let Some(image)=&d.image{
  if d.cpu.eip>=image.start && d.cpu.eip<image.end{image.start}else{d.cpu.eip}
 }else{
  #[cfg(any(test, feature = "development"))]
  {d.instructions.keys().next().copied().unwrap_or(d.cpu.eip)}
  #[cfg(not(any(test, feature = "development")))]
  d.cpu.eip
 };
 let listing=d.listing(listing_start,128).unwrap_or_else(|_|d.listing(d.cpu.eip,16).unwrap_or_else(|e|e));
 format!("{{\"protocol\":1,\"seq\":{seq},\"ok\":{ok},\"quit\":{quit},\"text\":{},\"status\":{},\"guest_output\":{},\"state\":{{\"version\":{},\"demo\":{},\"registers\":{},\"eip\":{},\"flags\":{},\"undefined_flags\":{},\"selectors\":{},\"segments\":{},\"breakpoints\":{},\"listing\":{},\"memory_address\":{view},\"memory\":{},\"stack_address\":{stack},\"stack\":{},\"ram_size\":{},\"cache\":{},\"pil\":{},\"memory_effect\":{}}}}}",quote(text),quote(kind),numbers(bytes.iter()),quote(env!("CARGO_PKG_VERSION")),quote(&d.demo),numbers(d.cpu.regs),d.cpu.eip,d.cpu.eflags,d.cpu.undefined_flags,numbers(selectors),quote(&segments),numbers(d.breakpoints.iter()),quote(&listing),quote(&dump(d,view,64)),quote(&dump(d,stack,32)),d.ram.bytes().len(),quote(&d.cache.summary()),quote(&d.current_pil()),memory_effect_json(d))
}
fn command(d:&mut Debugger,line:&str,view:&mut u32)->Result<(String,bool,&'static str),String>{
 let words:Vec<_>=line.split_whitespace().collect();
 match words.as_slice(){
  ["snapshot"]|[]=>Ok((String::new(),false,"ready")),
  ["step"]|["s"]=>{budget(d,1)?;let stop=d.step();follow_memory_view(d,view);Ok((Debugger::stop_text(&stop),false,status(&stop)))},
  ["pilstep"]|["ps"]=>{budget(d,1)?;let(msg,stop)=d.step_pil();follow_memory_view(d,view);Ok((msg,false,status(&stop)))},
  ["run"]|["continue"]|["c"]=>{let(n,stop)=d.run(budget(d,MAX_QUANTUM)?)?;follow_memory_view(d,view);Ok((format!("{n} completed steps; {}",Debugger::stop_text(&stop)),false,status(&stop)))},
  ["run",n]|["continue",n]|["c",n]=>{let n=number(n)?;if n==0||n>MAX_QUANTUM as u64{return Err("service run budget must be1..256".into());}let(n,stop)=d.run(budget(d,n as usize)?)?;follow_memory_view(d,view);Ok((format!("{n} completed steps; {}",Debugger::stop_text(&stop)),false,status(&stop)))},
  ["view",at]=>{let at=u32::try_from(number(at)?).map_err(|_|"view address must fit32 bits")?;if at as usize>=d.ram.bytes().len(){return Err("view address outside RAM".into());}*view=at;Ok((format!("memory view at {at:08x}"),false,"ready"))},
  ["help"]=>Ok(("step | pilstep | run [1..256] | snapshot | load PATH | reset | regs | flags | list | pil | view ADDRESS | mem/mem8/mem16/mem32 | set REG VALUE | break/delete ADDRESS | breaks | serial rx HEX... | serial tx/status/clear | cache | quit".into(),false,"ready")),
  #[cfg(any(test, feature = "development"))]
  ["demo",..]|["check"]=>{let(text,quit)=d.command_mode(line,false)?;if *view as usize>=d.ram.bytes().len(){*view=0;}follow_memory_view(d,view);Ok((text,quit,"ready"))},
  [name,..] if matches!(*name,"load"|"reset"|"regs"|"flags"|"eip"|"set"|"break"|"delete"|"breaks"|"serial"|"cache"|"list"|"pil"|"mem"|"mem8"|"mem16"|"mem32"|"quit"|"exit"|"q")=>{let(text,quit)=d.command_mode(line,false)?;if *view as usize>=d.ram.bytes().len(){*view=0;}follow_memory_view(d,view);Ok((text,quit,"ready"))},
  _=>Err("command is not available in the bounded debugger service; type help".into())
 }
}
pub fn serve<R:BufRead,W:Write>(mut input:R,mut output:W,path:Option<&str>)->io::Result<()>{
 #[cfg(any(test, feature = "development"))]
 let mut d=Debugger::new("counter").map_err(io::Error::other)?;
 #[cfg(not(any(test, feature = "development")))]
 let mut d=Debugger::empty();
 if let Some(path)=path{
  let bytes=super::read_guest_image_file(path)?;
  d.load_image(&bytes,path).map_err(io::Error::other)?;
 }
 let mut view=if d.ram.bytes().len()>0x100{0x100}else{0};let mut seq=0u64;
 writeln!(output,"{}",reply(&d,seq,true,false,"PIL debugger connected","ready",&[],view))?;output.flush()?;
 loop{
  let mut bytes=Vec::new();input.by_ref().take((MAX_LINE+1)as u64).read_until(b'\n',&mut bytes)?;
  if bytes.is_empty(){break;}seq+=1;
  if bytes.len()>MAX_LINE{writeln!(output,"{}",reply(&d,seq,false,true,"command exceeds4096-byte limit","error",&[],view))?;output.flush()?;break;}
  let before=d.tx_events.len();let mut quit=false;
  let (ok,text,kind)=match std::str::from_utf8(&bytes){Ok(line)=>match command(&mut d,line.trim(),&mut view){Ok((text,q,kind))=>{quit=q;(true,text,kind)},Err(e)=>(false,e,"error")},Err(_)=>(false,"commands must be UTF-8".into(),"error")};
  let fresh=d.tx_events.get(before..).unwrap_or(&[]);
  writeln!(output,"{}",reply(&d,seq,ok,quit,&text,kind,fresh,view))?;output.flush()?;
  if quit{break;}
 }
 Ok(())
}
struct DosDebug{
 session:crate::dos::session::Session,
 path:String,
 name:String,
 breakpoints:BTreeSet<u32>,
 view:u32,
 pending_out:Vec<u8>,
}
impl DosDebug{
 fn open(path:&str)->Result<Self,String>{
  let session=crate::dos::session::open(path,None,None,None,None,None,None)?;
  let name=std::path::Path::new(path).file_name().and_then(|s|s.to_str()).unwrap_or(path).to_string();
  let view=session.machine().map(|p|p.image.segments[1].base.wrapping_add(p.cpu.eip)).unwrap_or(0);
  Ok(Self{session,path:path.to_string(),name,breakpoints:BTreeSet::new(),view,pending_out:Vec::new()})
 }
 fn eip(&self)->u32{self.session.machine().map_or(0,|p|p.cpu.eip)}
 fn dump_ram(ram:&Ram,at:u32,size:usize)->String{
  let avail=ram.bytes().len().saturating_sub(at as usize).min(size);
  if avail==0{return "outside RAM".into();}
  let data=&ram.bytes()[at as usize..at as usize+avail];
  let mut lines=Vec::new();
  for (i,chunk) in data.chunks(16).enumerate(){
   let row_addr=at+(i*16)as u32;
   let hex=chunk.iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join(" ");
   let ascii:String=chunk.iter().map(|&b|if (0x20..=0x7e).contains(&b){char::from(b)}else{'.'}).collect();
   lines.push(format!("{row_addr:08x}: {hex:<47} |{ascii}|"));
  }
  lines.join("\n")
 }
 fn listing(p:&crate::dos::Loaded,max_lines:usize)->String{
  let mut at=p.cpu.eip;
  let mut out=Vec::with_capacity(max_lines);
  for _ in 0..max_lines{
   let mark=if at==p.cpu.eip{"* "}else{"  "};
   if let Ok(d)=p.image.decode(&p.ram,at){
    let len=d.length.max(1);
    let bytes=p.image.fetch_signature(&p.ram,at,len).map(|b|b.iter().map(|x|format!("{x:02x}")).collect::<Vec<_>>().join(" ")).unwrap_or_default();
    out.push(format!("{mark}{at:08x}: {bytes:<24} {}",d.label));
    at=at.wrapping_add(len);
   }else if let Ok(b)=p.image.fetch_signature(&p.ram,at,1){
    out.push(format!("{mark}{at:08x}: {:02x}                       db 0x{:02x}",b[0],b[0]));
    at=at.wrapping_add(1);
   }else{
    break;
   }
  }
  out.join("\n")
 }
 fn current_pil(p:&crate::dos::Loaded)->String{
  match p.image.decode(&p.ram,p.cpu.eip){
   Ok(d)=>match &d.operation{
    super::super::guest::Operation::Pil{program,dst,src,address,..}=>{
     let dst_desc=super::super::guest::operand_name(*dst,*address);
     let src_desc=super::super::guest::operand_name(*src,None);
     format!("Instruction: {}\nOperands: dst={}, src={}\nPIL ({} tokens, DOS steps full x86):\n{}",d.label,dst_desc,src_desc,program.tokens.len(),program.disassemble())
    },
    super::super::guest::Operation::Interrupt{vector,..}=>format!("Instruction: {}\nOperation: INT {vector:02X}h (DOS/BIOS/IVT)",d.label),
    super::super::guest::Operation::Halt=>format!("Instruction: {}\nOperation: HLT",d.label),
    super::super::guest::Operation::Input{..}|super::super::guest::Operation::Output{..}=>format!("Instruction: {}\nOperation: port I/O",d.label),
    super::super::guest::Operation::Cpuid{..}=>format!("Instruction: {}\nOperation: CPUID",d.label),
    super::super::guest::Operation::Rdtsc{..}=>format!("Instruction: {}\nOperation: RDTSC",d.label),
    super::super::guest::Operation::Rdmsr{..}=>format!("Instruction: {}\nOperation: RDMSR",d.label),
    super::super::guest::Operation::Wrmsr{..}=>format!("Instruction: {}\nOperation: WRMSR",d.label),
   },
   Err(e)=>format!("Decode at {:04X}:{:04X}: {e:?}",p.selectors[1],p.cpu.eip),
  }
 }
 fn status_kind(&self,default_kind:&'static str)->&'static str{
  match self.session.status().0{
   "exit"=>"halt",
   "waiting_input"=>"waiting_rx",
   "running"=>default_kind,
   _=>"fault",
  }
 }
 fn take_output(&mut self)->Vec<u8>{
  let n=self.pending_out.len().min(256);
  self.pending_out.drain(..n).collect()
 }
 fn reply(&self,seq:u64,ok:bool,quit:bool,text:&str,kind:&str,bytes:&[u8])->String{
  let Some(p)=self.session.machine() else{
   return format!("{{\"protocol\":1,\"seq\":{seq},\"ok\":false,\"quit\":true,\"text\":\"DOS session lost\",\"status\":\"error\",\"guest_output\":[],\"state\":{{\"version\":{},\"demo\":\"DOS\",\"registers\":[0,0,0,0,0,0,0,0],\"eip\":0,\"flags\":0,\"undefined_flags\":0,\"selectors\":[0,0,0,0,0,0],\"segments\":\"\",\"breakpoints\":[],\"listing\":\"\",\"memory_address\":0,\"memory\":\"\",\"stack_address\":0,\"stack\":\"\",\"ram_size\":0,\"cache\":\"\",\"pil\":\"\",\"memory_effect\":null}}}}",quote(env!("CARGO_PKG_VERSION")));
  };
  let demo=format!("DOS: {} (CS={:04X})",self.name,p.selectors[1]);
  let segments=p.image.segments.iter().enumerate().map(|(n,s)|format!("{}={:04x} base={:08x} limit={:08x}",["ES","CS","SS","DS","FS","GS"][n],p.selectors[n],s.base,s.limit)).collect::<Vec<_>>().join("\n");
  let ss=p.image.segments[2];
  let big=matches!(ss.access,super::super::address::SegmentAccess::Data{big:true,..});
  let stack=ss.base.wrapping_add(if big{p.cpu.regs[4]}else{p.cpu.regs[4]&0xffff});
  let listing=Self::listing(p,48);
  let cache=format!("DOS session · steps={} · status={}",self.session.steps(),self.session.status().0);
  format!("{{\"protocol\":1,\"seq\":{seq},\"ok\":{ok},\"quit\":{quit},\"text\":{},\"status\":{},\"guest_output\":{},\"state\":{{\"version\":{},\"demo\":{},\"registers\":{},\"eip\":{},\"flags\":{},\"undefined_flags\":{},\"selectors\":{},\"segments\":{},\"breakpoints\":{},\"listing\":{},\"memory_address\":{},\"memory\":{},\"stack_address\":{stack},\"stack\":{},\"ram_size\":{},\"cache\":{},\"pil\":{},\"memory_effect\":null}}}}",quote(text),quote(kind),numbers(bytes.iter()),quote(env!("CARGO_PKG_VERSION")),quote(&demo),numbers(p.cpu.regs),p.cpu.eip,p.cpu.eflags,p.cpu.undefined_flags,numbers(p.selectors),quote(&segments),numbers(self.breakpoints.iter()),quote(&listing),self.view,quote(&Self::dump_ram(&p.ram,self.view,64)),quote(&Self::dump_ram(&p.ram,stack,32)),p.ram.bytes().len(),quote(&cache),quote(&Self::current_pil(p)))
 }
 fn step_many(&mut self,count:usize)->Result<(String,&'static str),String>{
  let mut done=0usize;
  if self.breakpoints.is_empty(){
   let out=self.session.run(count)?;
   self.pending_out.extend(out);
   done=count;
  }else{
   for i in 0..count{
    if i>0&&self.breakpoints.contains(&self.eip()){
     let ip=self.eip();
     return Ok((format!("{done} completed steps; breakpoint at 0x{ip:04x}"), "breakpoint"));
    }
    let out=self.session.run(1)?;
    self.pending_out.extend(out);
    done+=1;
    if self.session.status().0!="running"{break;}
    if self.breakpoints.contains(&self.eip()){
     let ip=self.eip();
     return Ok((format!("{done} completed steps; breakpoint at 0x{ip:04x}"), "breakpoint"));
    }
   }
  }
  let (st,detail)=self.session.status();
  let kind=self.status_kind(if count==1{"stepped"}else{"budget"});
  let msg=if st=="running"{format!("{done} completed steps (step {})",self.session.steps())}else{format!("{done} completed steps; {st}: {detail}")};
  Ok((msg,kind))
 }
 fn command(&mut self,line:&str)->Result<(String,bool,&'static str),String>{
  let words:Vec<_>=line.split_whitespace().collect();
  match words.as_slice(){
   ["snapshot"]|[]=>Ok((String::new(),false,self.status_kind("ready"))),
   ["step"]|["s"]=>{let (m,k)=self.step_many(1)?;Ok((m,false,k))},
   ["pilstep"]|["ps"]=>Err("pilstep is only available in raw monitor mode; use Step (F7) in DOS mode".into()),
   ["run"]|["continue"]|["c"]=>{let (m,k)=self.step_many(MAX_QUANTUM)?;Ok((m,false,k))},
   ["run",n]|["continue",n]|["c",n]=>{let n=number(n)?;if n==0||n>MAX_QUANTUM as u64{return Err("service run budget must be 1..256".into());}let (m,k)=self.step_many(n as usize)?;Ok((m,false,k))},
   ["view",at]=>{
    let at=u32::try_from(number(at)?).map_err(|_|"view address must fit 32 bits")?;
    let ram_len=self.session.machine().map_or(0,|p|p.ram.bytes().len());
    if at as usize>=ram_len{return Err("view address outside RAM".into());}
    self.view=at;Ok((format!("memory view at {at:08x}"),false,"ready"))
   },
   ["mem",at]|["mem8",at]=>self.cmd_mem(at,16),
   ["mem",at,count]|["mem8",at,count]=>self.cmd_mem(at,number(count)?),
   ["mem16",at,count]=>self.cmd_mem(at,number(count)?.saturating_mul(2)),
   ["mem32",at,count]|["mem32",at,count,_]=>self.cmd_mem(at,number(count)?.saturating_mul(4)),
   ["break",at]=>{let at=u32::try_from(number(at)?).map_err(|_|"breakpoint address must fit 32 bits")?;self.breakpoints.insert(at);Ok((format!("breakpoint set at 0x{at:04x}"),false,"ready"))},
   ["delete",at]=>{let at=u32::try_from(number(at)?).map_err(|_|"breakpoint address must fit 32 bits")?;let had=self.breakpoints.remove(&at);Ok((if had{format!("breakpoint removed at 0x{at:04x}")}else{format!("no breakpoint at 0x{at:04x}")},false,"ready"))},
   ["breaks"]=>{let list=self.breakpoints.iter().map(|b|format!("0x{b:04x}")).collect::<Vec<_>>().join(", ");Ok((if list.is_empty(){"no breakpoints".into()}else{format!("breakpoints: {list}")},false,"ready"))},
   ["reset"]=>{
    let bps=self.breakpoints.clone();
    let fresh=Self::open(&self.path)?;
    *self=fresh;self.breakpoints=bps;
    Ok((format!("reloaded DOS program {}",self.name),false,"ready"))
   },
   ["regs"]=>{
    let p=self.session.machine().ok_or("session state lost")?;
    Ok((format!("EAX={:08x} ECX={:08x} EDX={:08x} EBX={:08x} ESP={:08x} EBP={:08x} ESI={:08x} EDI={:08x} CS:IP={:04x}:{:04x} EFLAGS={:08x}",p.cpu.regs[0],p.cpu.regs[1],p.cpu.regs[2],p.cpu.regs[3],p.cpu.regs[4],p.cpu.regs[5],p.cpu.regs[6],p.cpu.regs[7],p.selectors[1],p.cpu.eip,p.cpu.eflags),false,"ready"))
   },
   ["flags"]=>{let p=self.session.machine().ok_or("session state lost")?;Ok((format!("EFLAGS={:08x} undef={:08x}",p.cpu.eflags,p.cpu.undefined_flags),false,"ready"))},
   ["eip"]=>{let p=self.session.machine().ok_or("session state lost")?;Ok((format!("CS:IP={:04x}:{:04x}",p.selectors[1],p.cpu.eip),false,"ready"))},
   ["serial","tx"]=>Ok((String::new(),false,self.status_kind("ready"))),
   ["serial","rx",bytes @ ..] if !bytes.is_empty()=>{
    for tok in bytes{
     let b=u8::from_str_radix(tok.trim_start_matches("0x").trim_start_matches("0X"),16).map_err(|_|format!("invalid hex byte: {tok}"))?;
     self.session.key(b,0)?;
    }
    Ok((format!("queued {} DOS keystroke byte(s)",bytes.len()),false,"ready"))
   },
   ["help"]=>Ok(("DOS mode: step | run [1..256] | break/delete ADDR | breaks | view ADDR | mem ADDR [N] | regs | flags | eip | serial rx HEX... | reset | quit".into(),false,"ready")),
   ["quit"]|["exit"]|["q"]=>Ok(("closing DOS debug session".into(),true,"ready")),
   _=>Err("command is not available in DOS debug mode; type help".into()),
  }
 }
 fn cmd_mem(&self,at:&str,bytes:u64)->Result<(String,bool,&'static str),String>{
  let at=u32::try_from(number(at)?).map_err(|_|"address must fit 32 bits")?;
  let n=usize::try_from(bytes.clamp(1,256)).unwrap_or(64);
  let p=self.session.machine().ok_or("session state lost")?;
  Ok((Self::dump_ram(&p.ram,at,n),false,"ready"))
 }
}
pub fn serve_dos<R:BufRead,W:Write>(mut input:R,mut output:W,path:&str)->io::Result<()>{
 let mut d=DosDebug::open(path).map_err(io::Error::other)?;
 let mut seq=0u64;
 writeln!(output,"{}",d.reply(seq,true,false,&format!("DOS debugger loaded {}",d.name),"ready",&[]))?;output.flush()?;
 loop{
  let mut bytes=Vec::new();input.by_ref().take((MAX_LINE+1)as u64).read_until(b'\n',&mut bytes)?;
  if bytes.is_empty(){break;}seq+=1;
  if bytes.len()>MAX_LINE{writeln!(output,"{}",d.reply(seq,false,true,"command exceeds 4096-byte limit","error",&[]))?;output.flush()?;break;}
  let mut quit=false;
  let (ok,text,kind)=match std::str::from_utf8(&bytes){
   Ok(line)=>match d.command(line.trim()){Ok((text,q,kind))=>{quit=q;(true,text,kind)},Err(e)=>(false,e,"error")},
   Err(_)=>(false,"commands must be UTF-8".into(),"error"),
  };
  let fresh=d.take_output();
  writeln!(output,"{}",d.reply(seq,ok,quit,&text,kind,&fresh))?;output.flush()?;
  if quit{break;}
 }
 Ok(())
}
#[cfg(test)]
#[path = "../tests/unit/debug_service.rs"]
mod tests;
