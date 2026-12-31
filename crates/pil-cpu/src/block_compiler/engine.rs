//! Run-time blocks over the precompiled instruction forms.
//!
//! Dine plans a block the first time execution reaches an address: it
//! decodes straight-line PIL instructions from there (through the shared
//! decode cache). One short forward JMP may join its target under the same
//! guard. Planning otherwise stops after any instruction that transfers control,
//! changes the machine context, or writes a flag the DOS loop watches between
//! instructions (IF, TF, IOPL, NT, VM). Ordinary RAM/stack stores may stay
//! inside a block; after a non-final store runs, the block re-checks its code
//! and paging stamp and exits immediately if the store touched its lines or a
//! page table. A block runs only
//! when its entry guard holds: the segment state and fetch window are the
//! ones it was planned for, and its code bytes are unchanged. Each
//! instruction runs its precompiled native form (src/precompiled), or the
//! interpreter when the form table has none; either way the semantics are
//! the instruction's PIL description.
//!
//! What the DOS loop does between instructions stays outside blocks:
//! instructions that the loop answers before decoding (port I/O, INT n, HLT,
//! Dine's interrupt entries and BIOS area) never join a block, a block starts
//! only with no interrupt shadow and TF clear, and the caller bounds each
//! call by the next timer poll, so IRQ, keyboard and mouse delivery happen at
//! the same instruction boundaries as before. 80387 escapes and WAIT run
//! inside blocks and return to the loop immediately when ERROR# is signalled
//! or when an escape traps or waits on BUSY#.
//!
//! The planner knows nothing about which program runs: blocks are keyed by
//! linear address and validated by state and bytes alone.
use crate::{address::{CodeContext,SegmentState},guest::{self,Decoded,Image,Operation},cache::DecodeCache,Cpu,ExecError,Ram,Token,Flag};
use std::collections::{BTreeMap,HashMap};
use std::rc::Rc;
use super::sites::MAX_BLOCK_INSTRUCTIONS;

/// Blocks kept before incremental slot recycling.
pub const CAPACITY:usize=131_072;

/// Compact flat representation of a precompiled PIL instruction inside a block.
/// Eliminates per-step `Rc<Decoded>`, `OnceCell`, and `Operation::Pil` indirection.
#[derive(Clone,Copy)]
struct NativeStep {
    form:crate::precompiled::FormFn,
    dst:(usize,u8),
    src:(usize,u8),
    flow:crate::FlowContext,
    address:Option<crate::address::AddressContext>,
    const_start:u16,
    const_len:u8,
    writes_mem:bool,
}

enum Step {
    Pil(Rc<Decoded>,bool),
    Fpu(Box<crate::fpu::Instruction>),
    Mmx(Box<crate::mmx::Instruction>),
}

pub struct BlockRun {
    pub steps:usize,
    pub pil_steps:usize,
    pub error_signalled:bool,
    pub result:Result<(),ExecError>,
}

struct Block {
    // Number of instructions through the first jump when chaining is off.
    jump_end:Option<usize>,
    eip:u32,
    code_context:CodeContext,
    window:(u32,u32,u32,[(u32,u32);guest::SYSTEM_RANGES]),
    fpu_present:bool,
    linear:u32,
    bytes:Vec<u8>,
    stamp:Option<crate::memory::CodeStamp>,
    steps:Vec<Step>,
    /// Populated when every step in `steps` is a precompiled PIL form whose
    /// constants fit in `u8` / `u16` offsets.
    native_steps:Box<[NativeStep]>,
    consts:Box<[u64]>,
    /// runs[n]: entries that retired exactly n instructions.
    runs:Vec<u64>,
    /// The last instruction leaves segments, control state and the flags
    /// the DOS loop watches as they were, so another block may follow.
    chains:bool,
    // A register-only block may reuse its code guard on a back edge.
    register_only:bool,
    compare_branch:Option<super::compare_branch::CompareBranch>,
    /// Blocks that followed this one in a chain: (EIP, slot, slot version).
    /// A link only saves the table lookup and the segment and window
    /// comparison, which a chain cannot change; the code guard of the next
    /// block is still checked every time.
    links:[Option<(u32,usize,u64)>;2],
}

/// A multiplicative hash for linear addresses (the table is host-only).
#[derive(Default,Clone,Copy)]
struct LinearHash(u64);
impl std::hash::Hasher for LinearHash {
    fn finish(&self)->u64{self.0}
    fn write(&mut self,bytes:&[u8]){for &b in bytes{self.0=(self.0.rotate_left(8)^u64::from(b)).wrapping_mul(0x9e37_79b9_7f4a_7c15);}}
    fn write_u32(&mut self,n:u32){self.0=(u64::from(n)^self.0).wrapping_mul(0x9e37_79b9_7f4a_7c15);}
}
/// Blocks kept for one linear address: the same code entered with
/// different segment states (a routine called with several DS or ES values)
/// keeps a block for each, instead of planning anew on every alternation.
const VARIANTS:usize=4;
/// Slots for one linear address, most recently planned first; NONE is free.
type Variants=[usize;VARIANTS];
const NONE:usize=usize::MAX;
type Map=HashMap<u32,Variants,std::hash::BuildHasherDefault<LinearHash>>;

const NON_BLOCK_SLOTS:usize=1024;
#[derive(Clone,Copy)]
struct NonBlockEntry{
    linear:u32,
    len:usize,
    default_32:bool,
    fpu_present:bool,
    real_v86:bool,
    window:(u32,u32,u32,[(u32,u32);guest::SYSTEM_RANGES]),
    stamp:crate::memory::CodeStamp,
}

pub struct Blocks {
    /// Linear address to slot.
    map:Map,
    slots:Vec<(u64,Block)>,
    /// Direct-mapped cache of addresses where `Self::plan` returned `None`,
    /// avoiding repeated planning of loop-handled/unsupported instructions.
    non_block:Box<[Option<NonBlockEntry>]>,
    /// Retired counts by mnemonic from blocks that were replaced or evicted
    /// before `report`.
    pending:BTreeMap<String,usize>,
    collect_mnemonics:bool,
    /// Overrides `PIL_PRECOMPILED` for this machine (tests and tools).
    pub mode:Option<crate::precompiled::Mode>,
    /// Raw ROM execution (`--run-rom`): no DOS low-memory hooks or BIOS
    /// interrupt stubs exist, so only video MMIO is excluded.
    pub rom:bool,
    /// Block entries and instructions retired in blocks, for diagnostics.
    pub blocks:u64,
    pub instructions:u64,
    /// Successfully retired native forms, excluding interpreter fallback.
    pub native_instructions:u64,
    /// Successfully retired PIL instructions executed by the interpreter.
    pub interpreted_instructions:u64,
    /// Native forms retired outside blocks.
    pub single_instructions:u64,
    pub compare_branches:u64,
    /// Returns to the DOS loop with at least one instruction retired (a
    /// chain of blocks counts once).
    pub runs:u64,
    next_version:u64,
    evict_cursor:usize,
}
impl Default for Blocks {
    fn default()->Self{
        Self{
            map:Map::default(),
            slots:Vec::new(),
            non_block:vec![None;NON_BLOCK_SLOTS].into_boxed_slice(),
            pending:BTreeMap::new(),
            collect_mnemonics:true,
            mode:None,
            rom:false,
            blocks:0,
            instructions:0,
            native_instructions:0,
            interpreted_instructions:0,
            single_instructions:0,
            compare_branches:0,
            runs:0,
            next_version:0,
            evict_cursor:0,
        }
    }
}
impl Clone for Blocks { fn clone(&self)->Self{Self{rom:self.rom,..Self::default()}} }

fn window(image:&Image)->(u32,u32,u32,[(u32,u32);guest::SYSTEM_RANGES]){(image.fetch_base,image.start,image.end,image.system)}

/// The first opcode byte after prefixes.
fn opcode(bytes:&[u8])->Option<u8>{
    bytes.iter().copied().find(|b|!matches!(b,0x66|0x67|0x26|0x2e|0x36|0x3e|0x64|0x65|0xf0|0xf2|0xf3))
}
/// Instructions the DOS loop handles before the PIL decoder sees them.
pub fn answered_by_loop(bytes:&[u8])->bool{
    matches!(opcode(bytes),None|Some(0xe4..=0xe7|0xec..=0xef|0x6c..=0x6f|0xd8..=0xdf|0x9b|0xcc..=0xce|0xf4))
}
/// Instructions that never enter a run-time block (port I/O, INT n, HLT).
fn non_block_opcode(bytes:&[u8])->bool{
    matches!(opcode(bytes),None|Some(0xe4..=0xe7|0xec..=0xef|0x6c..=0x6f|0xcc..=0xce|0xf4))
}
fn fpu_writes_memory(ins:&crate::fpu::Instruction)->bool{
    use crate::fpu::Operation as Op;
    ins.modrm.is_some_and(|m|m>>6!=3&&matches!(crate::fpu::classify(ins.opcode,m),Ok(
        Op::Fnstcw|Op::FnstswM16|Op::Fnstenv|Op::Fnsave|Op::FstpM32|Op::FstpM64|
        Op::FstpM80|Op::FistpM16|Op::FistpM32|Op::FistpM64|Op::FbstpM80)))
}
/// Code addresses blocks never cover. In real and virtual-8086 mode,
/// linear: Dine's own low memory (vector table, BIOS data and the DOS data
/// area with its break-handler stubs, whose return points the DOS loop
/// watches), video memory, the ROM/BIOS area with Dine's interrupt entries,
/// and anything above 1 MiB. Otherwise, bus addresses (after paging): video
/// memory and the ROM/BIOS area; Dine watches no return points in 16- or
/// 32-bit protected-mode code. In raw ROM mode (`rom`), Dine installs no
/// stubs or low-memory hooks, so only video MMIO (`A0000h..BFFFFh`) is
/// excluded.
fn excluded(image:&Image,ram:&Ram,linear:u32,rom:bool)->bool{
    if rom{return ram.bus_address(linear,false).map_or(true,|bus|(0xa0000..0xc0000).contains(&bus));}
    if image.real_mode||image.segment_state().v86(){return !(0x1000..0xa0000).contains(&linear);}
    ram.bus_address(linear,false).map_or(true,|bus|(0xa0000..0x100000).contains(&bus))
}

/// Does `p` end a block after it runs? Data-segment loads (ES/DS/FS/GS) and
/// memory stores (including segment/flags pushes via `StoreSegment`) stay
/// inside blocks and re-check code/paging stamps via `writes_memory`.
fn boundary(p:&crate::Program)->bool{
    p.uses_flow||p.tokens.iter().any(|t|match t{
        Token::WriteSegment(1|2,_)|Token::WriteControl(..)|
        Token::WriteTable(..)|Token::LoadSystem(..)|Token::Invlpg(..)|Token::FarBranch(..)|Token::FarJump(..)|Token::FarCall(..)|
        Token::FarReturn(..)|Token::TaskReturnIf(..)|Token::InterruptShadowIf(..)|Token::CheckIo(..)|Token::CheckpointFlags=>true,
        Token::Flag(f,_)|Token::FlagIf(f,..)=>matches!(f,Flag::TF|Flag::IF|Flag::IOPL0|Flag::IOPL1|Flag::NT|Flag::VM|Flag::AC),
        _=>false,
    })
}
fn writes_memory(p:&crate::Program)->bool{
    p.tokens.iter().any(|t|matches!(t,Token::Store(..)|Token::StoreIf(..)|Token::StoreSegment(..)|Token::WriteSegment(..)))
}

/// Does `p` change what the DOS loop or a block's entry guard depends on:
/// CS, SS, descriptor tables, control registers, the TSS, the interrupt
/// shadow, a flag checkpoint, I/O permission, or IF, TF, IOPL, NT, VM?
/// A near jump, CALL, RET, store or ES/DS/FS/GS reload does not.
fn context(p:&crate::Program)->bool{
    p.partial||p.tokens.iter().any(|t|match t{
        Token::WriteSegment(1|2,_)|Token::WriteControl(..)|Token::WriteTable(..)|Token::LoadSystem(..)|Token::Invlpg(..)|Token::FarBranch(..)|
        Token::FarJump(..)|Token::FarCall(..)|Token::FarReturn(..)|Token::TaskReturnIf(..)|Token::InterruptShadowIf(..)|
        Token::CheckIo(..)|Token::CheckpointFlags|Token::ResumeIf(..)=>true,
        Token::Flag(f,_)|Token::FlagIf(f,..)=>matches!(f,Flag::TF|Flag::IF|Flag::IOPL0|Flag::IOPL1|Flag::NT|Flag::VM|Flag::AC),
        _=>false,
    })
}

impl Blocks {
    /// Interactive slices need retirement totals, not per-mnemonic histograms.
    /// Clear old histogram samples when switching policy, retaining all guards
    /// and lifetime retirement counters.
    pub fn set_collect_mnemonics(&mut self,enabled:bool){
        if self.collect_mnemonics==enabled{return;}
        self.collect_mnemonics=enabled;
        self.pending.clear();
        for (_,b) in &mut self.slots{b.runs.fill(0);}
    }
    pub fn clear(&mut self){
        if self.collect_mnemonics{for (_,b) in self.slots.drain(..){count(&b,&mut self.pending);}}
        else{self.slots.clear();}
        self.map.clear();
        self.non_block.fill(None);
        self.evict_cursor=0;
    }

    fn plan(cache:&mut DecodeCache,image:&Image,ram:&Ram,eip:u32,rom:bool,fpu_present:bool,required:bool)->Option<Block>{
        let base=image.segments[1].base;
        let linear=base.checked_add(eip)?;
        // An IP past FFFFh wraps in a 16-bit code segment: a block ends there.
        let default_32=image.segments[1].default_32();
        let wrap=if default_32{u32::MAX}else{0xffff};
        let mut steps=Vec::new();let mut bytes=Vec::new();let mut ip=eip;
        let mut jump_end=None;
        while steps.len()<MAX_BLOCK_INSTRUCTIONS {
            let at=base.checked_add(ip)?;
            if excluded(image,ram,at,rom){break;}
            let first=image.fetch_signature(ram,ip,1).ok().map(|s|s[0]);
            let numerics=if first.is_some_and(|b|matches!(b,0x26|0x2e|0x36|0x3e|0x64..=0x67|0x9b|0xd8..=0xdf|0xf0|0xf2|0xf3)){
                crate::fpu::decode_with_default(|offset|{
                    let sig=image.fetch_signature(ram,ip,offset+1)?;
                    Ok::<u8,guest::GuestError>(sig[offset as usize])
                },default_32)
            }else{Ok(None)};
            if let Ok(Some(ins))=numerics{
                if image.paging&&(at>>12!=linear>>12||at.checked_add(ins.length-1).is_none_or(|end|end>>12!=linear>>12)){break;}
                let last=fpu_writes_memory(&ins);
                let Some(next)=ip.checked_add(ins.length)else{break};
                bytes.extend_from_slice(&ins.bytes[..ins.length as usize]);
                steps.push(Step::Fpu(Box::new(ins)));
                if last||next<=ip||next>wrap{break;}
                ip=next;
                continue;
            }
            if image.cpu_model.is_686()&&fpu_present&&first.is_some_and(|b|matches!(b,0x0f|0x26|0x2e|0x36|0x3e|0x64|0x65|0x67)){
                let mmx=crate::mmx::decode_with_default(|offset|{
                    let sig=image.fetch_signature(ram,ip,offset+1)?;
                    Ok::<u8,guest::GuestError>(sig[offset as usize])
                },default_32);
                if let Ok(Some(ins))=mmx{
                    if image.paging&&(at>>12!=linear>>12||at.checked_add(ins.length-1).is_none_or(|end|end>>12!=linear>>12)){break;}
                    let Some(next)=ip.checked_add(ins.length)else{break};
                    bytes.extend_from_slice(&ins.bytes[..ins.length as usize]);
                    steps.push(Step::Mmx(Box::new(ins)));
                    if next<=ip||next>wrap{break;}
                    ip=next;
                    continue;
                }
            }
            let Ok(decoded)=cache.fetch(image,ram,ip)else{break};
            // With paging a block stays in one page, so one translation
            // covers its code (see Ram::watch_code).
            if image.paging&&(at>>12!=linear>>12||at.checked_add(decoded.length-1).is_none_or(|end|end>>12!=linear>>12)){break;}
            let Ok(signature)=image.fetch_signature(ram,ip,decoded.length)else{break};
            let code=&signature[..decoded.length as usize];
            if non_block_opcode(code){break;}
            let Operation::Pil{program,flow,..}=&decoded.operation else{break};
            if required && decoded.native().is_none(){break;}
            if program.partial{break;}
            let last=boundary(program);let next=flow.next_eip;
            bytes.extend_from_slice(code);steps.push(Step::Pil(decoded.clone(),writes_memory(program)));
            if next<=ip||next>wrap{break;}
            if last{
                // Retain the actual JMP for retirement, faults and profiling.
                // Only unprefixed direct jumps can use the default IP width.
                if jump_end.is_some()||steps.len()==MAX_BLOCK_INSTRUCTIONS
                    ||!matches!(code.first(),Some(0xeb|0xe9))
                    ||context(program)||!(0..=15).contains(&flow.displacement){break;}
                let gap=flow.displacement as u32;
                let Some(target)=next.checked_add(gap) else{break};
                if target>wrap||target>flow.code_limit
                    ||base.checked_add(target).is_none_or(|a|a>>12!=linear>>12){break;}
                // Include skipped bytes in the contiguous guard, never decode them.
                if gap!=0{
                    let Ok(skipped)=image.fetch_signature(ram,next,gap) else{break};
                    bytes.extend_from_slice(&skipped[..gap as usize]);
                }
                jump_end=Some(steps.len());
                ip=target;
            }else{ip=next;}
        }
        if steps.is_empty(){return None;}
        let stamp=ram.watch_code(linear,bytes.len());
        let chains=steps.last().is_some_and(|s|match s{
            Step::Pil(d,_)=>matches!(&d.operation,Operation::Pil{program,..} if !context(program)),
            Step::Fpu(_)|Step::Mmx(_)=>true,
        });
        let register_only = chains && steps.iter().all(|step| matches!(
            step, Step::Pil(d, false) if matches!(&d.operation, Operation::Pil { program, address: None, .. } if !program.uses_memory)
        ));
        let compare_branch = match steps.as_slice() {
            [.., Step::Pil(a, _), Step::Pil(b, _)] => super::compare_branch::CompareBranch::suffix(&[a.clone(), b.clone()]),
            _ => None,
        };
        let (native_steps, consts) = {
            let mut flat = Vec::with_capacity(steps.len());
            let mut pool = Vec::new();
            let mut ok = true;
            for step in &steps {
                let Step::Pil(decoded, writes_mem) = step else { ok = false; break; };
                let Operation::Pil { dst, src, flow, address, .. } = &decoded.operation else { ok = false; break; };
                let Some(native) = decoded.native() else { ok = false; break; };
                let (Ok(const_start), Ok(const_len)) = (u16::try_from(pool.len()), u8::try_from(native.consts.len())) else { ok = false; break; };
                if pool.len() + native.consts.len() > u16::MAX as usize { ok = false; break; }
                pool.extend_from_slice(&native.consts);
                flat.push(NativeStep {
                    form: native.form,
                    dst: (dst.register, dst.low),
                    src: (src.register, src.low),
                    flow: *flow,
                    address: *address,
                    const_start,
                    const_len,
                    writes_mem: *writes_mem,
                });
            }
            if ok { (flat.into_boxed_slice(), pool.into_boxed_slice()) } else { (Box::default(), Box::default()) }
        };
        Some(Block{jump_end,compare_branch,register_only,eip,code_context:image.code_context(),window:window(image),fpu_present,linear,bytes,stamp,runs:vec![0;steps.len()+1],steps,native_steps,consts,chains,links:[None;2]})
    }

    /// Run blocks from `cpu.eip`, at most `budget` instructions in all.
    /// Nothing inside a block can make a timer, keyboard, mouse or break
    /// event due (see `boundary`), and the caller bounds `budget` by the
    /// next timer poll, so the DOS loop sees events at the same instruction
    /// boundaries as the interpreter.
    ///
    /// With `chain`, a block that ended on a near transfer of control (a
    /// jump, CALL, RET, LOOP) or a store goes straight on to the block at the
    /// new CS:IP, with that block's full entry guard, instead of returning to
    /// the DOS loop first. The caller sets `chain` only when the loop has no
    /// pending keyboard or mouse event to look at between instructions; a
    /// block that changed segments, control registers, IF, TF, IOPL, NT, VM
    /// or an interrupt shadow, or that faulted, always returns to the loop.
    /// None: no block applies here; the caller interprets.
    pub fn run(&mut self,cache:&mut DecodeCache,image:&Image,cpu:&mut Cpu,ram:&mut Ram,fpu:&mut crate::fpu::Fpu,machine:&mut SegmentState,budget:usize,chain:bool)->Option<BlockRun>{
        let mut total=0usize;let mut pil_total=0usize;let mut from=None;
        let mut flags = crate::LazyFlags::None;
        // Code guards translate with the current CR3 and privilege level.
        ram.set_paging(machine.ram_paging());
        loop {
            let Some((slot,n,pil_n,error_signalled,result,more))=self.enter(cache,image,cpu,ram,fpu,machine,budget-total,from,chain,&mut flags)else{
                if total>0{self.runs+=1;}
                flags.flush(&mut cpu.eflags, &mut cpu.undefined_flags);
                return (total>0).then_some(BlockRun{steps:total,pil_steps:pil_total,error_signalled:false,result:Ok(())});
            };
            total+=n;pil_total+=pil_n;
            if error_signalled||result.is_err()||!more||!chain||total==budget{
                if total>0||result.is_err(){self.runs+=1;}
                flags.flush(&mut cpu.eflags, &mut cpu.undefined_flags);
                if total==0&&!error_signalled&&result.is_ok(){return None;}
                return Some(BlockRun{steps:total,pil_steps:pil_total,error_signalled,result});
            }
            from=Some(slot);
        }
    }

    /// The slot of a valid block for CS:IP, planning one if needed.
    /// `from`: the block that just ran to its end in the same chain, so the
    /// segment state and window are the ones it was entered with.
    fn find(&mut self,cache:&mut DecodeCache,image:&Image,ram:&Ram,fpu_present:bool,machine:&SegmentState,eip:u32,from:Option<usize>)->Option<usize>{
        let linear=machine.segments[1].base.checked_add(eip)?;
        let linked=from.and_then(|f|self.slots[f].1.links.iter().flatten().find(|l|l.0==eip).copied())
            .filter(|&(_,slot,version)|self.slots.get(slot).is_some_and(|s|s.0==version&&s.1.fpu_present==fpu_present));
        let mut stale=None;
        let mut matched_link=false;
        if let Some((_,i,_))=linked{
            let b=&mut self.slots[i].1;
            if b.stamp.as_mut().is_some_and(|s|ram.code_unchanged_sync(s,b.linear,b.bytes.len())){
                return Some(i);
            }
            let other_phys=b.stamp.is_some_and(|s|s.other_physical(ram.bus_address(b.linear,false).ok()));
            if !other_phys{
                if ram.contiguous_slice(b.linear,b.bytes.len()).is_some_and(|s|s==b.bytes){
                    b.stamp=ram.watch_code(b.linear,b.bytes.len());
                    return Some(i);
                }
                stale=Some(i);
                matched_link=true;
            }
        }
        if stale.is_none(){
            let cur_bus=ram.bus_address(linear,false).ok();
            let ctx=machine.code_context();
            let win=window(image);
            let candidates=self.map.get(&linear).copied();
            if let Some(variants)=candidates{
                for i in variants{
                    if i==NONE{continue;}
                    let b=&mut self.slots[i].1;
                    if b.eip!=eip||b.fpu_present!=fpu_present||b.code_context!=ctx||b.window!=win{continue;}
                    if b.stamp.as_mut().is_some_and(|s|ram.code_unchanged_sync(s,b.linear,b.bytes.len())){
                        self.link(from,eip,i);
                        return Some(i);
                    }
                    if b.stamp.is_some_and(|s|s.other_physical(cur_bus)){
                        // Different CR3 physical frame at the same linear address:
                        // keep this variant intact for when the guest switches back.
                        continue;
                    }
                    if ram.contiguous_slice(b.linear,b.bytes.len()).is_some_and(|s|s==b.bytes){
                        b.stamp=ram.watch_code(b.linear,b.bytes.len());
                        self.link(from,eip,i);
                        return Some(i);
                    }
                    stale=Some(i);
                    break;
                }
            }
        }
        if stale.is_none()&&!matched_link{
            let nb_idx=((linear^(linear>>8)) as usize)&(NON_BLOCK_SLOTS-1);
            if let Some(nb)=self.non_block[nb_idx].as_mut(){
                if nb.linear==linear&&nb.default_32==machine.segments[1].default_32()&&nb.fpu_present==fpu_present&&nb.real_v86==(image.real_mode||machine.v86())&&nb.window==window(image)&&ram.code_unchanged_sync(&mut nb.stamp,linear,nb.len){
                    return None;
                }
            }
        }
        // Plan anew. A replaced block keeps its slot under a new version,
        // so links to the old one stop matching. The block whose code
        // changed is replaced; otherwise a free variant is used, and with
        // none free the least recently planned one gives way.
        let mut from=from;
        let Some(planned)=Self::plan(cache,image,ram,eip,self.rom,fpu_present,self.mode.unwrap_or_else(crate::precompiled::mode)==crate::precompiled::Mode::Required) else {
            let len=if image.paging{(0x1000-(linear as usize&0xfff)).min(15)}else{15};
            let watched=ram.watch_code(linear,len).map(|s|(len,s)).or_else(||ram.watch_code(linear,1).map(|s|(1,s)));
            if let Some((len,stamp))=watched{
                let nb_idx=((linear^(linear>>8)) as usize)&(NON_BLOCK_SLOTS-1);
                self.non_block[nb_idx]=Some(NonBlockEntry{
                    linear,
                    len,
                    default_32:machine.segments[1].default_32(),
                    fpu_present,
                    real_v86:image.real_mode||machine.v86(),
                    window:window(image),
                    stamp,
                });
            }
            return None;
        };
        let mut reuse=stale.or_else(||self.map.get(&linear).and_then(|v|v.iter().copied().all(|s|s!=NONE).then(||v[VARIANTS-1])));
        if reuse.is_none()&&self.slots.len()>=CAPACITY{
            let victim=self.evict_cursor%self.slots.len();
            self.evict_cursor=(victim+1)%self.slots.len();
            if from==Some(victim){from=None;}
            let old_linear=self.slots[victim].1.linear;
            if let Some(old_variants)=self.map.get(&old_linear).copied(){
                let mut out=[NONE;VARIANTS];let mut n=0usize;
                for s in old_variants{if s!=victim&&s!=NONE{out[n]=s;n+=1;}}
                if n==0{self.map.remove(&old_linear);}else{self.map.insert(old_linear,out);}
            }
            reuse=Some(victim);
        }
        let mut variants=self.map.get(&linear).copied().unwrap_or([NONE;VARIANTS]);
        let i=match reuse{
            Some(i)=>{let (version,old)=&mut self.slots[i];if self.collect_mnemonics{count(old,&mut self.pending);}*old=planned;*version+=1;i},
            None=>{self.slots.push((self.next_version,planned));self.next_version+=1;self.slots.len()-1},
        };
        // Most recently planned first.
        let at=variants.iter().position(|&v|v==i).unwrap_or(VARIANTS-1);
        variants.copy_within(0..at,1);variants[0]=i;
        self.map.insert(linear,variants);
        self.link(from,eip,i);
        Some(i)
    }
    fn link(&mut self,from:Option<usize>,eip:u32,to:usize){
        let Some(f)=from else{return};
        let version=self.slots[to].0;
        let links=&mut self.slots[f].1.links;
        if links[0].is_some_and(|l|l.0!=eip){links[1]=links[0];}
        links[0]=Some((eip,to,version));
    }

    /// One block and eligible self-loops: slot, retired instructions, retired PIL instructions,
    /// whether ERROR# was signalled, the PIL result, and whether the block
    /// ran to its end on an instruction after which another block may follow.
    fn enter(&mut self,cache:&mut DecodeCache,image:&Image,cpu:&mut Cpu,ram:&mut Ram,fpu:&mut crate::fpu::Fpu,machine:&mut SegmentState,budget:usize,from:Option<usize>,chain:bool,flags:&mut crate::LazyFlags)->Option<(usize,usize,usize,bool,Result<(),ExecError>,bool)>{
        if budget==0||cpu.eflags&0x100!=0||machine.ss_shadow!=0||machine.sti_shadow!=0||machine.ac_active(cpu.eflags){return None;}
        let slot=self.find(cache,image,ram,fpu.available(),machine,cpu.eip,from)?;
        let block=&mut self.slots[slot].1;
        let b_stamp=block.stamp;
        let mut total = 0;
        let mut pil_total = 0;
        // Accumulate diagnostics across self-loop iterations; no guest code
        // observes these counters until this block returns to its caller.
        let mut native_total = 0u64;
        let mut interpreted_total = 0u64;
        let mut compare_total = 0u64;
        let mut block_total = 0u64;
        let wrap = if machine.segments[1].default_32() { u32::MAX } else { 0xffff };
        loop {
            let mut n=0usize;let mut pil_n=0usize;let mut failure=None;let mut error_signalled=false;let mut fpu_stop=false;let mut early_exit=false;
            let limit=if chain{block.steps.len()}else{block.jump_end.unwrap_or(block.steps.len())};
            let available = (budget - total).min(limit);
            let pair = block.compare_branch.as_ref().filter(|_| available == block.steps.len());
            let prefix = available - if pair.is_some() { 2 } else { 0 };
            if prefix != 0 {
                flags.flush(&mut cpu.eflags, &mut cpu.undefined_flags);
            } else if pair.is_some_and(|p| p.keeps_carry()) {
                // A block that is only the pair (`dec ecx; jnz loop`) has no
                // prefix to flush the flags the previous block left pending,
                // and INC/DEC must keep that block's CF.
                flags.flush_cf_only(&mut cpu.eflags, &mut cpu.undefined_flags);
            }
            if !block.native_steps.is_empty() {
                let consts = &block.consts;
                for step in &block.native_steps[..prefix] {
                    let c_start = usize::from(step.const_start);
                    let c_end = c_start + usize::from(step.const_len);
                    let result = (step.form)(
                        &mut cpu.regs,
                        &mut cpu.eflags,
                        &mut cpu.undefined_flags,
                        &mut cpu.eip,
                        step.dst,
                        step.src,
                        step.flow,
                        ram,
                        step.address,
                        machine,
                        &consts[c_start..c_end],
                    );
                    if let Err(e) = result { failure = Some(e); break; }
                    native_total += 1;
                    n += 1;
                    pil_n += 1;
                    if step.writes_mem && n < available && !b_stamp.is_some_and(|s| ram.stamp_intact(s)) {
                        early_exit = true;
                        break;
                    }
                }
            } else {
            for step in &block.steps[..prefix]{
                match step {
                    Step::Pil(decoded,writes_mem)=>{
                        let Operation::Pil{program,dst,src,flow,address}=&decoded.operation else{unreachable!("blocks hold PIL operations")};
                        let native = decoded.native();
                        let result=match native{
                            Some(native)=>(native.form)(&mut cpu.regs,&mut cpu.eflags,&mut cpu.undefined_flags,&mut cpu.eip,(dst.register,dst.low),(src.register,src.low),*flow,ram,*address,machine,&native.consts),
                            None=>{let mut lazy=crate::LazyFlags::None;let r=crate::execute_machine_lazy(program,cpu,*dst,*src,*flow,ram,*address,machine,&mut lazy).map(|_|());lazy.flush(&mut cpu.eflags,&mut cpu.undefined_flags);r},
                        };
                        if let Err(e)=result{failure=Some(e);break;}
                        if native.is_some(){native_total+=1;}else{interpreted_total+=1;}
                        n+=1;pil_n+=1;
                        if *writes_mem && n<available && !b_stamp.is_some_and(|s|ram.stamp_intact(s)){early_exit=true;break;}
                    }
                    Step::Fpu(ins)=>{
                        ram.set_paging(machine.ram_paging());
                        match fpu.execute_state(ins,cpu,ram,machine,image.cpu_model){
                            crate::fpu::Outcome::Completed=>{
                                cpu.eip=cpu.eip.wrapping_add(ins.length)&wrap;
                                machine.retired();
                                n+=1;
                            }
                            crate::fpu::Outcome::ErrorSignalled=>{
                                cpu.eip=cpu.eip.wrapping_add(ins.length)&wrap;
                                machine.retired();
                                n+=1;
                                error_signalled=true;
                                break;
                            }
                            // Atomic pre-execution conditions (#NM, BUSY#,
                            // memory fault, unsupported): return to the outer
                            // loop so its existing handler runs at cpu.eip.
                            _=>{fpu_stop=true;break;}
                        }
                    }
                    Step::Mmx(ins)=>{
                        ram.set_paging(machine.ram_paging());
                        match crate::mmx::execute_state(ins,fpu,cpu,ram,machine,image.cpu_model){
                            Ok(crate::mmx::Outcome::Completed)=>{
                                cpu.eip=cpu.eip.wrapping_add(ins.length)&wrap;
                                machine.retired();
                                n+=1;
                                if ins.writes_memory() && n<available && !b_stamp.is_some_and(|s|ram.stamp_intact(s)){
                                    early_exit=true;
                                    break;
                                }
                            }
                            // Atomic pre-execution conditions (#NM, #UD, #MF): return to
                            // the outer loop so its existing handler runs at cpu.eip.
                            Ok(_)=>{fpu_stop=true;break;}
                            Err(e)=>{failure=Some(e);break;}
                        }
                    }
                }
            }
            }
            if failure.is_none() && !error_signalled && !fpu_stop && !early_exit {
                if let Some(pair) = pair {
                    ram.set_paging(machine.ram_paging());
                    // A pair overwrites all arithmetic flags before its branch,
                    // except CF for INC/DEC (flushed above).
                    *flags = pair.execute(cpu);
                    compare_total += 1;
                    native_total += 2;
                    machine.retired();
                    n += 2;
                    pil_n += 2;
                }
            }
            if n > 0 || failure.is_some() {
                if self.collect_mnemonics{block.runs[n] += 1;}
                block_total += 1;
            }
            total += n;
            pil_total += pil_n;
            let more = !error_signalled && !fpu_stop && (early_exit || (n == block.steps.len() && block.chains));
            // A taken back edge can stay in this dispatch even for memory
            // loops. The entry guard established the RAM and code context.
            // Recheck watched lines and the paging epoch before reusing it.
            // A store that cut execution short must always re-enter find().
            if failure.is_some() || !more || !chain || early_exit
                || cpu.eip != block.eip || total == budget
                || (!block.register_only && !b_stamp.is_some_and(|s|ram.stamp_intact(s))) {
                self.native_instructions += native_total;
                self.interpreted_instructions += interpreted_total;
                self.compare_branches += compare_total;
                self.blocks += block_total;
                self.instructions += total as u64;
                return Some((slot, total, pil_total, error_signalled, failure.map_or(Ok(()), Err), more));
            }
        }
    }

    /// Move the per-mnemonic counts of retired block instructions into the
    /// probe's instruction mix, keyed as the interpreter keys them.
    pub fn report(&mut self,mix:&mut BTreeMap<String,usize>){
        if !self.collect_mnemonics{return;}
        for (_,block) in self.slots.iter_mut(){count(block,mix);block.runs.fill(0);}
        for (k,n) in std::mem::take(&mut self.pending){*mix.entry(k).or_insert(0)+=n;}
    }
}
fn count(block:&Block,mix:&mut BTreeMap<String,usize>){
    let fpu_key=if block.fpu_present{"80387 finite arithmetic backend (partial)"}else{"80387 unavailable (no coprocessor installed)"};
    let mut at_least=0u64;
    for n in (1..block.runs.len()).rev(){
        at_least+=block.runs[n];
        if at_least>0{
            let key=match &block.steps[n-1]{
                Step::Pil(d,_)=>d.label.split_whitespace().next().unwrap_or("?"),
                Step::Fpu(_)=>fpu_key,
                Step::Mmx(_)=>"MMX",
            };
            *mix.entry(key.to_string()).or_insert(0)+=at_least as usize;
        }
    }
}

#[cfg(test)]
mod mnemonic_policy_tests{
    use super::*;
    #[test]
    fn memory_back_edge_reuses_dispatch_until_exit_budget_or_code_write(){
        // MOV [BX],AL / DEC CX / JNZ start / HLT. DS base is 0100h.
        let bytes=[0x88,0x07,0x49,0x75,0xfb,0xf4];
        let (mut image,_)=Image::load(&bytes).unwrap();
        image.segments[1].base=0x1000;
        image.system[0]=(0x1100,0x1106);
        for (bx,chain,budget,steps,ip,cx) in [
            (0x500,true,16,9,0x105,0), // two taken branches, then fall through
            (0x500,true,4,4,0x102,2),  // stop inside the second iteration
            (0x500,false,16,3,0x100,2),
            (0x1000,true,16,1,0x102,3), // replace the first opcode with HLT
        ]{
            let mut ram=Ram::new(0x2000);
            ram.write_bytes(0x1100,&bytes).unwrap();
            let mut cpu=Cpu{eip:0x100,..Default::default()};
            cpu.regs[0]=0xf4;
            cpu.regs[1]=3;
            cpu.regs[3]=bx;
            let mut blocks=Blocks::default();
            let mut cache=DecodeCache::default();
            let mut fpu=crate::fpu::Fpu::default();
            let mut machine=image.segment_state();
            let mut flags=crate::LazyFlags::None;
            let (_,n,_,_,result,_)=blocks.enter(&mut cache,&image,&mut cpu,&mut ram,
                &mut fpu,&mut machine,budget,None,chain,&mut flags).unwrap();
            result.unwrap();
            assert_eq!((n,cpu.eip,cpu.regs[1]),(steps,ip,cx));
            assert_eq!(blocks.instructions,steps as u64);
            assert_eq!(ram.load(0x100+bx,crate::memory::MemWidth::Byte).unwrap(),0xf4);
            if bx==0x1000{
                assert!(blocks.run(&mut cache,&image,&mut cpu,&mut ram,&mut fpu,
                    &mut machine,16,true).is_some());
                assert_eq!((cpu.eip,cpu.regs[1]),(0x100,2));
            }
        }
    }

    #[test]
    fn forward_jump_merges_only_when_allowed_and_guards_the_target(){
        // JMP over HLT to INC AX, then stop before the second HLT.
        let bytes=[0xeb,1,0xf4,0x40,0xf4];
        let (mut image,_)=Image::load(&bytes).unwrap();
        let mut ram=Ram::new(0x2000);
        ram.write_bytes(0x1100,&bytes).unwrap();
        image.segments[1].base=0x1000;
        image.system[0]=(0x1100,0x1105);
        let mut cache=DecodeCache::default();
        let mut blocks=Blocks::default();
        let mut fpu=crate::fpu::Fpu::default();
        for (chain,budget,expected) in [(false,4,1),(true,1,1),(true,4,2)]{
            let mut cpu=Cpu{eip:0x100,..Default::default()};
            let before=blocks.blocks;
            let r=blocks.run(&mut cache,&image,&mut cpu,&mut ram,&mut fpu,&mut image.segment_state(),budget,chain).unwrap();
            assert!(r.result.is_ok());
            assert_eq!(r.steps,expected);
            assert_eq!(blocks.blocks-before,1);
            assert_eq!(cpu.eip,0x102+expected as u32);
            assert_eq!(cpu.regs[0],expected as u32-1);
        }
        ram.write_bytes(0x1103,&[0x43]).unwrap(); // INC BX
        let mut cpu=Cpu{eip:0x100,..Default::default()};
        let r=blocks.run(&mut cache,&image,&mut cpu,&mut ram,&mut fpu,&mut image.segment_state(),2,true).unwrap();
        assert_eq!(r.steps,2);
        assert_eq!((cpu.regs[0],cpu.regs[3]),(0,1));
    }

    #[test]
    fn disabled_histograms_do_not_change_retirement_totals(){
        let mut blocks=Blocks::default();
        blocks.instructions=42;
        blocks.native_instructions=40;
        blocks.pending.insert("MOV".into(),2);
        blocks.set_collect_mnemonics(false);
        let mut mix=BTreeMap::new();
        blocks.report(&mut mix);
        assert!(mix.is_empty());
        assert_eq!(blocks.instructions,42);
        assert_eq!(blocks.native_instructions,40);
        blocks.set_collect_mnemonics(true);
        blocks.report(&mut mix);
        assert!(mix.is_empty());
        blocks.pending.insert("ADD".into(),3);
        blocks.report(&mut mix);
        assert_eq!(mix.get("ADD"),Some(&3));
    }

    #[test]
    fn capacity_recycling_evicts_incrementally_and_preserves_other_blocks() {
        let mut bytes=vec![0x90u8; 64];
        bytes.extend_from_slice(&[0xeb, 0xfe]);
        let (mut image, _)=Image::load(&bytes).unwrap();
        let mut ram=Ram::new(0x2000);
        ram.write_bytes(0x1100,&bytes).unwrap();
        image.segments[1].base=0x1000;
        image.system[0]=(0x1100,0x40000);
        let mut cache=DecodeCache::default();
        let mut blocks=Blocks::default();
        let sample=Blocks::plan(&mut cache,&image,&ram,0x100,false,false,false).unwrap();
        for i in 0..CAPACITY {
            let linear=0x2000u32+(i as u32)*4;
            let b=Block{
                jump_end:None,
                eip:linear,
                code_context:sample.code_context,
                window:sample.window,
                fpu_present:false,
                linear,
                bytes:sample.bytes.clone(),
                stamp:sample.stamp,
                steps:Vec::new(),
                native_steps:Box::default(),
                consts:Box::default(),
                runs:vec![0;1],
                chains:true,
                register_only:true,
                compare_branch:None,
                links:[None;2],
            };
            let mut variants=[NONE;VARIANTS];
            variants[0]=blocks.slots.len();
            blocks.slots.push((blocks.next_version,b));
            blocks.next_version+=1;
            blocks.map.insert(linear,variants);
        }
        assert_eq!(blocks.slots.len(),CAPACITY);
        let machine=image.segment_state();
        let new_slot=blocks.find(&mut cache,&image,&ram,false,&machine,0x100,Some(10)).unwrap();
        assert_eq!(new_slot,0);
        assert_eq!(blocks.slots.len(),CAPACITY);
        assert_eq!(blocks.evict_cursor,1);
        assert!(blocks.map.contains_key(&0x2004));
        assert!(!blocks.map.contains_key(&0x2000));
        assert!(blocks.slots[10].1.links[0].is_some());
    }
    #[test]
    fn paged_cr3_switches_preserve_distinct_physical_frame_blocks() {
        use crate::address::{SegmentAccess, SegmentCache};
        use crate::memory::Paging;
        use crate::MemWidth;
        let mut ram = Ram::new(0x10000);
        // PD_A (0x1000) -> PT_A (0x2000) maps linear 0x4000 -> phys 0x5000 (INC EAX; HLT)
        // PD_B (0x3000) -> PT_B (0x6000) maps linear 0x4000 -> phys 0x7000 (INC ECX; HLT)
        ram.store(0x1000, MemWidth::Dword, 0x2007).unwrap();
        ram.store(0x2010, MemWidth::Dword, 0x5007).unwrap();
        ram.store(0x3000, MemWidth::Dword, 0x6007).unwrap();
        ram.store(0x6010, MemWidth::Dword, 0x7007).unwrap();
        ram.write_bytes(0x5000, &[0x40, 0x40, 0xeb, 0xfe]).unwrap();
        ram.write_bytes(0x7000, &[0x41, 0x41, 0xeb, 0xfe]).unwrap();
        let (mut image, _) = Image::load(&[0x90]).unwrap();
        image.real_mode = false;
        image.paging = true;
        image.cr0_hi = 0x8000;
        image.start = 0;
        image.end = 0x10000;
        let c32 = SegmentCache { base: 0, limit: u32::MAX, access: SegmentAccess::Code { readable: true, conforming: false, big: true, dpl: 0 } };
        let d32 = SegmentCache { base: 0, limit: u32::MAX, access: SegmentAccess::Data { writable: true, expand_down: false, big: true, dpl: 0 } };
        image.segments = [d32, c32, d32, d32, d32, d32];
        let mut cache = DecodeCache::default();
        let mut blocks = Blocks::default();
        // Enter CR3_A
        image.controls[1] = 0x1000;
        ram.set_paging(Some(Paging { directory: 0x1000, user: false, wp: false }));
        let m = image.segment_state();
        let slot_a = blocks.find(&mut cache, &image, &ram, false, &m, 0x4000, None).unwrap();
        let ver_a = blocks.slots[slot_a].0;
        // Switch to CR3_B: must allocate a second slot without replacing A.
        image.controls[1] = 0x3000;
        ram.set_paging(Some(Paging { directory: 0x3000, user: false, wp: false }));
        let m = image.segment_state();
        let slot_b = blocks.find(&mut cache, &image, &ram, false, &m, 0x4000, None).unwrap();
        assert_ne!(slot_a, slot_b);
        assert_eq!(blocks.slots[slot_a].0, ver_a);
        // Switch back to CR3_A: must reuse slot_a with the same version.
        image.controls[1] = 0x1000;
        ram.set_paging(Some(Paging { directory: 0x1000, user: false, wp: false }));
        let m = image.segment_state();
        let slot_a2 = blocks.find(&mut cache, &image, &ram, false, &m, 0x4000, None).unwrap();
        assert_eq!(slot_a2, slot_a);
        assert_eq!(blocks.slots[slot_a].0, ver_a);
        // True SMC on CR3_A's physical page invalidates and replans A only.
        let ver_b = blocks.slots[slot_b].0;
        ram.physical(|r| r.write_bytes(0x5000, &[0x42, 0x42, 0xeb, 0xfe]).unwrap());
        let slot_a3 = blocks.find(&mut cache, &image, &ram, false, &m, 0x4000, None).unwrap();
        assert_eq!(slot_a3, slot_a);
        assert_ne!(blocks.slots[slot_a].0, ver_a);
        assert_eq!(blocks.slots[slot_b].0, ver_b);
    }

    #[test]
    fn flat_native_steps_execute_stores_smc_and_reports_mnemonics() {
        // MOV [BX], AL (store to code byte); INC AX; DEC CX; JNZ 0100h; HLT
        let bytes = [0x88, 0x07, 0x40, 0x49, 0x75, 0xfa, 0xf4];
        let (mut image, _) = Image::load(&bytes).unwrap();
        image.segments[1].base = 0x1000;
        image.system[0] = (0x1100, 0x1107);
        let mut ram = Ram::new(0x2000);
        ram.write_bytes(0x1100, &bytes).unwrap();
        let mut cache = DecodeCache::default();
        let mut blocks = Blocks::default();
        let mut fpu = crate::fpu::Fpu::default();
        // Plan while mnemonic collection is disabled, then re-enable and report.
        blocks.set_collect_mnemonics(false);
        let mut cpu = Cpu { eip: 0x100, ..Default::default() };
        cpu.regs[0] = 0x00; // AL
        cpu.regs[1] = 3;    // CX
        cpu.regs[3] = 0x0500; // BX (non-code data address)
        let r = blocks.run(&mut cache, &image, &mut cpu, &mut ram, &mut fpu, &mut image.segment_state(), 20, true).unwrap();
        assert!(r.result.is_ok());
        assert_eq!(r.steps, 12); // 3 iterations * 4 instructions
        assert_eq!(cpu.regs[0], 3);
        assert_eq!(cpu.regs[1], 0);
        assert_eq!(cpu.eip, 0x106);
        assert_eq!(ram.load(0x600, crate::MemWidth::Byte).unwrap(), 2); // DS.base (0100h) + BX (0500h)
        // When native forms are built into this binary, the block uses flat native_steps.
        if !crate::precompiled::forms::FORMS.is_empty() {
            let slot = blocks.find(&mut cache, &image, &ram, false, &image.segment_state(), 0x100, None).unwrap();
            let block = &blocks.slots[slot].1;
            assert_eq!(block.native_steps.len(), block.steps.len());
            assert!(block.compare_branch.is_some());
        }
        // Re-enable collection and execute again: mnemonics come from `steps`.
        blocks.set_collect_mnemonics(true);
        let mut cpu2 = Cpu { eip: 0x100, ..Default::default() };
        cpu2.regs[0] = 0x42; // INC DX (overwrites INC AX at 0x1102)
        cpu2.regs[1] = 1;
        cpu2.regs[3] = 0x1002; // DS.base (0100h) + 1002h = 1102h (code byte inside block)
        let blocks_before = blocks.blocks;
        let r2 = blocks.run(&mut cache, &image, &mut cpu2, &mut ram, &mut fpu, &mut image.segment_state(), 4, true).unwrap();
        assert!(r2.result.is_ok());
        // Step 1 writes 0x42 (INC DX) to 0x1102 and exits early at 0x102;
        // chaining then plans and executes INC DX; DEC CX; JNZ (3 steps).
        assert_eq!(r2.steps, 4);
        assert_eq!(blocks.blocks - blocks_before, 2);
        assert_eq!(cpu2.regs[0], 0x42); // AL untouched (INC AX was overwritten)
        assert_eq!(cpu2.regs[2], 1);    // DX incremented by patched INC DX
        assert_eq!(cpu2.regs[1], 0);
        assert_eq!(cpu2.eip, 0x106);
        assert_eq!(ram.load(0x1102, crate::MemWidth::Byte).unwrap(), 0x42);
        let mut mix = BTreeMap::new();
        blocks.report(&mut mix);
        assert!(mix.values().copied().sum::<usize>() >= 1);
    }

    fn make_32bit_i686(bytes: &[u8]) -> (Image, Ram, crate::fpu::Fpu) {
        let (mut image, _) = Image::load(bytes).unwrap();
        image.cpu_model = crate::address::CpuModel::I686;
        image.real_mode = false;
        image.msw = 1; // PE=1
        image.system[0] = (0x1100, 0x1100 + bytes.len() as u32);
        let seg = crate::address::SegmentCache {
            base: 0x1000,
            limit: 0xffff,
            access: crate::address::SegmentAccess::Code {
                readable: true,
                conforming: false,
                big: true,
                dpl: 0,
            },
        };
        let data_seg = crate::address::SegmentCache {
            access: crate::address::SegmentAccess::Data {
                writable: true,
                expand_down: false,
                big: true,
                dpl: 0,
            },
            ..seg
        };
        image.segments[1] = seg; // CS
        for i in [0, 2, 3, 4, 5] {
            image.segments[i] = data_seg;
        }
        let mut ram = Ram::new(0x8000);
        ram.write_bytes(0x1100, bytes).unwrap();
        let fpu = crate::fpu::Fpu::present();
        (image, ram, fpu)
    }

    #[test]
    fn mmx_loop_runs_inside_single_block_with_compare_branch_fusion() {
        // MOVQ mm0, [esi]; PADDUSB mm0, mm1; MOVQ [edi], mm0;
        // ADD esi, 8; ADD edi, 8; DEC ecx; JNZ loop; EMMS; HLT
        let bytes = [
            0x0f, 0x6f, 0x06,
            0x0f, 0xdc, 0xc1,
            0x0f, 0x7f, 0x07,
            0x83, 0xc6, 0x08,
            0x83, 0xc7, 0x08,
            0x49,
            0x75, 0xee,
            0x0f, 0x77,
            0xf4,
        ];
        let (image, mut ram, mut fpu) = make_32bit_i686(&bytes);
        let addend = 0x10_20_30_40_50_60_70_80u64;
        fpu.state_mut().unwrap().set_mm(1, addend);
        let src_vals = [
            0x01_02_03_04_05_06_07_08u64,
            0xf8_e8_d8_c8_b8_a8_98_88u64,
            0xff_ff_00_00_10_20_30_40u64,
            0x00_80_ff_7f_01_02_03_04u64,
        ];
        let src_off = 0x0400u32;
        let dst_off = 0x0500u32;
        for (i, &v) in src_vals.iter().enumerate() {
            ram.write_bytes(0x1000 + src_off + (i as u32) * 8, &v.to_le_bytes()).unwrap();
        }

        let mut cache = DecodeCache::default();
        let mut blocks = Blocks::default();
        blocks.set_collect_mnemonics(true);
        let mut cpu = Cpu { eip: 0x100, ..Default::default() };
        cpu.regs[1] = 4; // ECX
        cpu.regs[6] = src_off; // ESI
        cpu.regs[7] = dst_off; // EDI
        let r = blocks.run(&mut cache, &image, &mut cpu, &mut ram, &mut fpu, &mut image.segment_state(), 100, true).unwrap();
        assert!(r.result.is_ok());
        // 4 * 7 loop instructions + 1 EMMS = 29 steps, stopping at HLT (0x114).
        assert_eq!(r.steps, 29);
        assert_eq!(blocks.instructions, 29);
        assert_eq!(blocks.runs, 1);
        assert!(blocks.compare_branches >= 4);
        assert_eq!(cpu.eip, 0x114);
        for (i, &v) in src_vals.iter().enumerate() {
            let mut want = [0u8; 8];
            let a = v.to_le_bytes();
            let b = addend.to_le_bytes();
            for lane in 0..8 {
                want[lane] = a[lane].saturating_add(b[lane]);
            }
            let got = ram.contiguous_slice(0x1000 + dst_off + (i as u32) * 8, 8).unwrap();
            assert_eq!(got, want, "lane mismatch at quadword {i}");
        }
        let mut mix = BTreeMap::new();
        blocks.report(&mut mix);
        assert_eq!(mix.get("MMX").copied(), Some(13)); // 4 * 3 MMX ops + 1 EMMS
    }

    #[test]
    fn mmx_store_self_modifying_code_and_ts_trap_exit_block_cleanly() {
        // (a) MOVQ [ebx], mm0 overwrites the following NOP at 0x103 with INC eax (0x40).
        let smc_bytes = [0x0f, 0x7f, 0x03, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0xf4];
        let (image, mut ram, mut fpu) = make_32bit_i686(&smc_bytes);
        fpu.state_mut().unwrap().set_mm(0, 0x90_90_90_90_90_90_90_40u64);
        let mut cache = DecodeCache::default();
        let mut blocks = Blocks::default();
        let mut cpu = Cpu { eip: 0x100, ..Default::default() };
        cpu.regs[3] = 0x103; // EBX -> DS.base (0x1000) + 0x103 = 0x1103
        let r = blocks.run(&mut cache, &image, &mut cpu, &mut ram, &mut fpu, &mut image.segment_state(), 2, true).unwrap();
        assert!(r.result.is_ok());
        assert_eq!(r.steps, 2);
        assert_eq!(cpu.regs[0], 1); // EAX incremented by patched INC eax
        assert_eq!(cpu.eip, 0x104);

        // (b) CR0.TS = 1: NOP retires, then PADDUSB exits cleanly with None so loop delivers #NM.
        let ts_bytes = [0x90, 0x0f, 0xdc, 0xc1, 0xf4];
        let (mut ts_image, mut ts_ram, mut ts_fpu) = make_32bit_i686(&ts_bytes);
        ts_image.msw |= 0x08; // CR0.TS
        let mut ts_cache = DecodeCache::default();
        let mut ts_blocks = Blocks::default();
        let mut ts_cpu = Cpu { eip: 0x100, ..Default::default() };
        let r_ts = ts_blocks.run(&mut ts_cache, &ts_image, &mut ts_cpu, &mut ts_ram, &mut ts_fpu, &mut ts_image.segment_state(), 10, true).unwrap();
        assert!(r_ts.result.is_ok());
        assert_eq!(r_ts.steps, 1);
        assert_eq!(ts_cpu.eip, 0x101);
        assert!(ts_blocks.run(&mut ts_cache, &ts_image, &mut ts_cpu, &mut ts_ram, &mut ts_fpu, &mut ts_image.segment_state(), 10, true).is_none());
        assert_eq!(ts_cpu.eip, 0x101);

        // (c) Paging enabled with unmapped source page: MOVQ mm0, [esi] returns #PF at MOVQ's EIP.
        let pf_bytes = [0x0f, 0x6f, 0x06, 0xf4];
        let (mut pf_image, mut pf_ram, mut pf_fpu) = make_32bit_i686(&pf_bytes);
        pf_ram.store(0x2000, crate::MemWidth::Dword, 0x3007).unwrap(); // PDE 0 -> PT at 0x3000
        pf_ram.store(0x3004, crate::MemWidth::Dword, 0x1007).unwrap(); // PTE 1 (0x1000..0x1fff) -> 0x1000
        pf_image.paging = true;
        pf_image.controls[1] = 0x2000; // CR3
        let mut pf_cache = DecodeCache::default();
        let mut pf_blocks = Blocks::default();
        let mut pf_cpu = Cpu { eip: 0x100, ..Default::default() };
        pf_cpu.regs[6] = 0x4000; // linear 0x5000 (unmapped)
        let r_pf = pf_blocks.run(&mut pf_cache, &pf_image, &mut pf_cpu, &mut pf_ram, &mut pf_fpu, &mut pf_image.segment_state(), 10, true).unwrap();
        assert!(matches!(r_pf.result, Err(ExecError::PageFault { address: 0x5000, .. })));
        assert_eq!(pf_cpu.eip, 0x100);
    }
}
