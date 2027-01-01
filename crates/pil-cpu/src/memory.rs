//! RAM addressed by linear address. While paging is on (CR0.PG), every
//! access walks the two-level 386 page tables (see `translate`); otherwise a
//! linear address is the bus address. The one memory-mapped device is
//! optional EGA/VGA planar memory (vga_planar) behind A0000h-AFFFFh, present
//! only while a 16-colour planar mode is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemWidth { Byte, Word, Dword }
impl MemWidth {
    pub fn from_bits(bits:u8)->Option<Self> {
        match bits {8=>Some(Self::Byte),16=>Some(Self::Word),32=>Some(Self::Dword),_=>None}
    }
    pub fn bits(self)->u8 {self.bytes()*8}
    pub fn bytes(self)->u8 {match self {Self::Byte=>1,Self::Word=>2,Self::Dword=>4}}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccessFault {pub address:u32,pub bytes:usize,pub write:bool,
    /// A page fault (#PF) and its error code (P, W/R, U/S bits); `address`
    /// is then the faulting linear address that goes to CR2. None is a bus
    /// fault: the access left RAM or hit write-protected memory.
    pub page:Option<u8>}
impl AccessFault {
    fn bus(address:u32,bytes:usize,write:bool)->Self{Self{address,bytes,write,page:None}}
    /// The CPU-level error at instruction `eip`.
    pub fn error(self,eip:u32)->super::ExecError{
        match self.page{
            Some(code)=>super::ExecError::PageFault{eip,address:self.address,error_code:u16::from(code)},
            None=>super::ExecError::MemoryAccess{eip,address:self.address,bytes:self.bytes as u8,write:self.write},
        }
    }
}
/// Paging state while CR0.PG is set: the page directory base (CR3),
/// whether accesses are user-level (CPL 3), and whether CR0.WP enforces
/// read-only pages on supervisor writes (486+).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Paging {pub directory:u32,pub user:bool,pub wp:bool}

// Host cache metadata, never guest write protection. Every write to RAM
// counts in its 64-byte line; a stamp holds the sum of the counts over the
// lines its code covers, so code stays trusted until a write lands in one of
// those lines, however close other writes come (data next to code, as small
// programs keep it). After such a write the owner compares bytes, and may
// take a new stamp once they match.
pub const CODE_LINE:usize=64;
#[derive(Clone,Copy,Debug)]
pub struct CodeStamp {
    owner: u64,
    address: u32,
    bytes: usize,
    /// The bus address the code was found at, whether paging was on, and
    /// whether accesses ran at user privilege along with the TLB epoch.
    bus: u32,
    paged: bool,
    paged_user: bool,
    tlb_epoch: u64,
    a20: bool,
    planar: bool,
    svga_banked: bool,
    first_line: usize,
    last_line: usize,
    writes: u64,
}
impl CodeStamp {
    /// True when this paged stamp belongs to a different physical frame than `cur_bus`.
    #[inline]
    pub fn other_physical(&self, cur_bus: Option<u32>) -> bool {
        self.paged && cur_bus.is_some_and(|bus| bus != self.bus)
    }
}
struct CodeWatch {owner:u64,lines:Vec<std::cell::Cell<u64>>}
impl CodeWatch {
    fn new(bytes:usize)->Self{
        static NEXT:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(1);
        Self{owner:NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed),lines:(0..bytes.div_ceil(CODE_LINE)).map(|_|std::cell::Cell::new(0)).collect()}
    }
    #[inline]
    fn write(&self,start:usize,bytes:usize){
        if bytes==0{return;}
        for line in start/CODE_LINE..=(start+bytes-1)/CODE_LINE {
            if let Some(count)=self.lines.get(line){count.set(count.get()+1);}
        }
    }
    fn writes(&self,lines:std::ops::RangeInclusive<usize>)->u64{lines.map(|i|self.lines[i].get()).sum()}
}
impl Clone for CodeWatch {fn clone(&self)->Self{let mut copy=Self::new(0);copy.lines=self.lines.clone();copy}}
// Cache bookkeeping is not architectural RAM state.
impl PartialEq for CodeWatch {fn eq(&self,_:&Self)->bool{true}}
impl Eq for CodeWatch {}
impl std::fmt::Debug for CodeWatch {fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str("CodeWatch")}}

// Optional host debugger watch for the complete MDA/CGA/VGA text apertures.
// Guest memory comparison deliberately ignores this diagnostic-only state.
#[derive(Clone,Debug)]
struct TextWrite{address:u32,before:u8,after:u8,cs:u16,ip:u32}
#[derive(Clone,Debug)]
struct TextWatch{
    site:(u16,u32),events:std::collections::VecDeque<TextWrite>,total:u64,
}
impl TextWatch{
    const CAPACITY:usize=2048;
    fn new()->Self{Self{site:(0,0),events:std::collections::VecDeque::new(),total:0}}
    fn write(&mut self,at:usize,before:u8,after:u8){
        if before==after||!(0xb0000..0xc0000).contains(&at){return;}
        self.total=self.total.saturating_add(1);
        if self.events.len()==Self::CAPACITY{self.events.pop_front();}
        self.events.push_back(TextWrite{address:at as u32,before,after,cs:self.site.0,ip:self.site.1});
    }
    fn json(&self)->String{
        let entries=self.events.iter().map(|e|format!(
            r#"{{"address":{},"old":{},"new":{},"cs":"{:04X}","ip":"{:04X}"}}"#,
            e.address,e.before,e.after,e.cs,e.ip)).collect::<Vec<_>>().join(",");
        format!(r#"{{"enabled":true,"total":{},"capacity":{},"writes":[{}]}}"#,
            self.total,Self::CAPACITY,entries)
    }
}
impl PartialEq for TextWatch{fn eq(&self,_:&Self)->bool{true}}
impl Eq for TextWatch{}
#[derive(Clone,Debug,Default)]
struct VideoWatch{total:u64,changed_known:u64,graphics:u64,text:u64}
impl PartialEq for VideoWatch{fn eq(&self,_:&Self)->bool{true}}
impl Eq for VideoWatch{}
impl VideoWatch{
    fn note(&mut self,index:usize,changed:Option<bool>){
        if !(0xa0000..0xc0000).contains(&index){return;}
        self.total=self.total.saturating_add(1);
        if index<0xb0000{self.graphics=self.graphics.saturating_add(1);}
        else{self.text=self.text.saturating_add(1);}
        if changed==Some(true){self.changed_known=self.changed_known.saturating_add(1);}
    }
    fn json(&self)->String{
        format!(r#"{{"enabled":true,"total":{},"graphics":{},"text":{},"changed_known":{}}}"#,
            self.total,self.graphics,self.text,self.changed_known)
    }
}
/// Diagnostic: the first guest writes into planar memory at chosen byte
/// columns and rows (stride 80), with the writing instruction's CS:IP and the
/// VGA registers in force. Not architectural state.
#[derive(Clone,Debug,Default)]
struct PlanarTrace{site:(u16,u32),ss:u16,regs:[u32;8],columns:Vec<usize>,rows:(usize,usize),mask:Option<Vec<u8>>,total:u64,entries:Vec<String>,dumps:Vec<String>}
impl PartialEq for PlanarTrace{fn eq(&self,_:&Self)->bool{true}}
impl Eq for PlanarTrace{}
/// Optional origin hints for code read from an immutable executable resource.
/// A hint never authorizes execution: the application backend still checks its
/// compiled bytes. Ordinary CPU writes can leave hints stale safely; changed
/// instructions take the reference path. These are not architectural RAM state.
#[derive(Clone,Debug,Default)]
struct CodeOrigins{identity:Option<usize>,ranges:std::collections::BTreeMap<u32,(u32,u32)>}
impl PartialEq for CodeOrigins{fn eq(&self,_:&Self)->bool{true}}
impl Eq for CodeOrigins{}
/// A translation lookaside buffer: 4096 entries, direct-mapped by linear
/// page. An entry keeps the page frame, the permission bits of PDE AND PTE
/// (bit 1 writable, bit 2 user) and whether the PTE is already dirty. It
/// is flushed when the page directory changes, when paging goes off, and
/// when the CPU writes into a frame an entry's PDE or PTE came from. The
/// 386 does not watch its tables (software reloads CR3 after changing
/// them), so this TLB is never staler than the tables, only less stale
/// than the 386's.
const TLB_ENTRIES: usize = 4096;
const TLB_MASK: u32 = (TLB_ENTRIES as u32) - 1;
const MICRO_TLB_SLOTS: usize = 64;
const MICRO_TLB_MASK: u32 = (MICRO_TLB_SLOTS as u32) - 1;
#[derive(Clone,Debug)]
struct Tlb{tags:Box<[u32]>,frames:Box<[u32]>,bits:Box<[u8]>,tables:Box<[u64]>,directory:Option<u32>,used:bool}
impl Default for Tlb{fn default()->Self{Self::new(16*1024*1024)}}
impl PartialEq for Tlb{fn eq(&self,_:&Self)->bool{true}}
impl Eq for Tlb{}
impl Tlb{
    fn table_words(bytes:usize)->usize{bytes.div_ceil(4096).div_ceil(64).max(1)}
    fn new(bytes:usize)->Self{Self{tags:vec![0;TLB_ENTRIES].into_boxed_slice(),frames:vec![0;TLB_ENTRIES].into_boxed_slice(),bits:vec![0;TLB_ENTRIES].into_boxed_slice(),tables:vec![0u64;Self::table_words(bytes)].into_boxed_slice(),directory:None,used:false}}
    fn flush(&mut self){if self.used{self.tags.fill(0);self.tables.fill(0);self.used=false;}}
    fn resize(&mut self,bytes:usize){
        self.flush();
        self.tables=vec![0u64;Self::table_words(bytes)].into_boxed_slice();
    }
    /// Frames outside installed RAM are not tracked: their writes cannot be
    /// seen, so their translations are not kept.
    fn table(&mut self,physical:u32)->bool{
        let f=(physical>>12) as usize;
        let word=f>>6;
        if word>=self.tables.len(){return false;}
        self.tables[word]|=1<<(f&63);
        true
    }
    fn holds_table(&self,index:usize)->bool{
        let f=index>>12;
        let word=f>>6;
        word<self.tables.len()&&self.tables[word]&(1<<(f&63))!=0
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MicroTlb {
    directory: u32,
    page: u32,
    frame: u32,
    bits: u8,
}
#[derive(Clone, Debug)]
struct MicroTlbCache {
    slots: [std::cell::Cell<Option<MicroTlb>>; MICRO_TLB_SLOTS],
    epoch: std::cell::Cell<u64>,
}
impl Default for MicroTlbCache {
    fn default() -> Self {
        Self { slots: [const { std::cell::Cell::new(None) }; MICRO_TLB_SLOTS], epoch: std::cell::Cell::new(0) }
    }
}
impl PartialEq for MicroTlbCache { fn eq(&self, _: &Self) -> bool { true } }
impl Eq for MicroTlbCache {}
impl MicroTlbCache {
    #[inline]
    fn slot(page: u32) -> usize { ((page ^ (page >> 6)) & MICRO_TLB_MASK) as usize }
    #[inline]
    fn get(&self, page: u32) -> Option<MicroTlb> { self.slots[Self::slot(page)].get() }
    #[inline]
    fn set(&self, page: u32, entry: MicroTlb) { self.slots[Self::slot(page)].set(Some(entry)); }
    #[inline]
    fn invalidate(&self, page: u32) {
        let s = Self::slot(page);
        if self.slots[s].get().is_some_and(|m| m.page == page) { self.slots[s].set(None); }
    }
    #[inline]
    fn clear(&self) {
        for slot in &self.slots { slot.set(None); }
        self.epoch.set(self.epoch.get().wrapping_add(1));
    }
    #[inline]
    fn bump_epoch(&self) { self.epoch.set(self.epoch.get().wrapping_add(1)); }
}

/// A memory-mapped device aperture attached to the physical bus.
pub trait MmioDevice: Send {
    fn mmio_read(&mut self, offset: u32, width: u8) -> u32;
    fn mmio_write(&mut self, offset: u32, width: u8, value: u32, phys_ram: &[u8]);
}
#[derive(Clone)]
struct MmioSlot {
    base: u32,
    size: u32,
    device: std::sync::Arc<std::sync::Mutex<dyn MmioDevice + Send>>,
}
impl PartialEq for MmioSlot {
    fn eq(&self, other: &Self) -> bool { self.base == other.base && self.size == other.size }
}
impl Eq for MmioSlot {}
impl std::fmt::Debug for MmioSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MmioSlot").field("base", &self.base).field("size", &self.size).finish()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LfbTraffic {
    pub fill:u64,
    pub copy:u64,
    pub upload:u64,
    pub skipped_upload:u64,
    pub readback:u64,
}
// Host diagnostics are excluded from guest equality and saved state.
#[derive(Clone, Copy, Debug, Default)]
struct VideoGen{generation:u64,traffic:LfbTraffic}
impl PartialEq for VideoGen {
    fn eq(&self, _other: &Self) -> bool { true }
}
impl Eq for VideoGen {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ram {
    data:Vec<u8>,
    readonly:Vec<std::ops::Range<usize>>,
    readonly_end:usize,
    /// ROM: writes pass every check and change nothing, as a write to a
    /// ROM chip on the bus does. Unlike `readonly`, no fault is raised.
    rom:Vec<std::ops::Range<usize>>,
    a20_enabled:bool,
    pc_high_pci_reads:bool,
    planar:Option<Box<super::vga_planar::Planar>>,
    svga:Option<Box<super::svga_vram::SvgaVram>>,
    lfb_base:Option<u32>,
    dine_2d:Option<Box<super::dine_2d::Dine2dMmio>>,
    mmio:Option<MmioSlot>,
    video_gen:VideoGen,
    /// A Cell so that `as_level` can make one access supervisor-level (a
    /// descriptor or TSS read at CPL 3) through `&self`.
    paging:std::cell::Cell<Option<Paging>>,
    /// 64-slot lock-free fast-path cache for recently translated pages + TLB flush epoch.
    micro_tlb:MicroTlbCache,
    /// Accessed and dirty bits a page walk has set but `&self` methods could
    /// not yet write: (physical byte, bits to OR). Reads see them at once;
    /// `settle` writes them, and every `&mut` method settles first.
    marks:std::cell::RefCell<Vec<(usize,u8)>>,
    has_marks:std::cell::Cell<bool>,
    /// Translations the page walk made, as the 386's TLB holds them.
    tlb:std::cell::RefCell<Tlb>,
    code_watch:CodeWatch,
    text_watch:Option<TextWatch>,
    video_watch:Option<VideoWatch>,
    planar_trace:Option<PlanarTrace>,
    code_origins:CodeOrigins,
}
/// Host-only alias of the four planes (plane n at PLANE_ALIAS + n*10000h),
/// for BIOS services that write pixels without the graphics controller. Real-
/// mode guest addresses end at 10FFEFh, so guests cannot reach it.
pub const PLANE_ALIAS:u32=0xf000_0000;
impl Ram {
    pub fn new(bytes:usize)->Self {Self{data:vec![0;bytes],readonly:Vec::new(),readonly_end:0,rom:Vec::new(),a20_enabled:true,pc_high_pci_reads:false,planar:None,svga:None,lfb_base:Some(super::svga_vram::LFB_BASE),dine_2d:None,mmio:None,video_gen:VideoGen::default(),paging:std::cell::Cell::new(None),micro_tlb:Default::default(),marks:Default::default(),has_marks:std::cell::Cell::new(false),tlb:std::cell::RefCell::new(Tlb::new(bytes)),code_watch:CodeWatch::new(bytes),text_watch:None,video_watch:None,planar_trace:None,code_origins:Default::default()}}
    /// Resize physical RAM cleanly before execution (preserving existing contents
    /// below `bytes` and invalidating cached code/TLB state).
    pub fn resize(&mut self,bytes:usize)->Result<(),String>{
        self.settle();
        if self.readonly.iter().chain(self.rom.iter()).any(|r|r.end>bytes){
            return Err("cannot shrink RAM below existing ROM or read-only ranges".into());
        }
        self.data.resize(bytes,0);
        self.code_watch=CodeWatch::new(bytes);
        self.tlb.get_mut().resize(bytes);
        self.micro_tlb.clear();
        self.code_origins.ranges.clear();
        Ok(())
    }
    pub fn track_resource(&mut self,identity:usize){self.code_origins=CodeOrigins{identity:Some(identity),ranges:Default::default()};}
    pub fn resource_origin(&self,address:u32)->Option<(usize,u32)>{
        if self.paging.get().is_some(){return None;}
        let identity=self.code_origins.identity?;let at=self.physical_address(address);
        let(&start,&(end,offset))=self.code_origins.ranges.range(..=at).next_back()?;
        (at<end).then(||offset.checked_add(at-start)).flatten().map(|offset|(identity,offset))
    }
    pub fn resource_read(&mut self,identity:usize,address:u32,offset:u32,bytes:usize){
        if self.code_origins.identity!=Some(identity)||self.paging.get().is_some(){return;}
        if bytes>u32::MAX as usize||offset.checked_add(bytes as u32).is_none(){return;}
        let mut done=0;
        while done<bytes{
            let guest=address.wrapping_add(done as u32);let start=self.physical_address(guest);
            let count=if self.a20_enabled{bytes-done}else{(bytes-done).min(0x100000-(guest as usize&0xfffff))};
            let Some(end)=start.checked_add(count as u32)else{return};
            let ranges=&mut self.code_origins.ranges;
            let overlaps:Vec<_>=ranges.range(..end).filter(|(_,r)|r.0>start).map(|(&s,&r)|(s,r)).collect();
            for(old,(old_end,old_offset))in overlaps{
                ranges.remove(&old);
                if old<start{ranges.insert(old,(start,old_offset));}
                if old_end>end{ranges.insert(end,(old_end,old_offset+(end-old)));}
            }
            if ranges.len()>=4096{ranges.clear();}
            ranges.insert(start,(end,offset+done as u32));done+=count;
        }
    }
    /// The bus address and lines of `bytes` of code at linear `address`.
    /// With paging on the code must lie in one page, which the current
    /// privilege level may read (a fetch would fault otherwise).
    fn code_pages(&self,address:u32,bytes:usize)->Option<(u32,std::ops::RangeInclusive<usize>)>{
        if bytes==0{return None;}
        let start=if self.paging.get().is_some(){
            if (address as usize&0xfff)+bytes>0x1000{return None;}
            let bus=self.locate(address,false).ok()?;
            self.data.get(bus as usize..bus as usize+bytes)?;
            bus as usize
        }else{
            self.contiguous_slice(address,bytes)?;
            self.physical_address(address)as usize
        };
        let end=start+bytes;
        if (self.planar.is_some()||self.svga_banked())&&start<0xb0000&&end>0xa0000{return None;}
        Some((start as u32,start/CODE_LINE..=(end-1)/CODE_LINE))
    }
    /// A stamp for code at `address`: valid until a write reaches one of
    /// its lines (or A20 or the RAM object changes). The caller must have
    /// read the bytes it trusts after the last such write.
    pub fn watch_code(&self,address:u32,bytes:usize)->Option<CodeStamp>{
        let (bus,lines)=self.code_pages(address,bytes)?;
        Some(CodeStamp {
            owner: self.code_watch.owner,
            address,
            bytes,
            bus,
            paged: self.paging.get().is_some(),
            paged_user: self.paging.get().is_some_and(|p| p.user),
            tlb_epoch: self.micro_tlb.epoch.get(),
            a20: self.a20_enabled,
            planar: self.planar.is_some(),
            svga_banked: self.svga_banked(),
            first_line: *lines.start(),
            last_line: *lines.end(),
            writes: self.code_watch.writes(lines),
        })
    }
    #[inline]
    pub fn code_unchanged(&self, stamp: CodeStamp, address: u32, bytes: usize) -> bool {
        let paging = self.paging.get();
        if stamp.owner != self.code_watch.owner || stamp.address != address
            || stamp.bytes != bytes || stamp.a20 != self.a20_enabled
            || stamp.planar != self.planar.is_some()
            || stamp.svga_banked != self.svga_banked()
            || stamp.paged != paging.is_some()
        {
            return false;
        }
        // With paging the same linear page must still map to the same
        // frame (skip the TLB check when neither CR3 nor any page table changed).
        if stamp.paged {
            let user = paging.is_some_and(|p| p.user);
            if stamp.paged_user != user { return false; }
            if stamp.tlb_epoch != self.micro_tlb.epoch.get() && self.locate(address, false).ok() != Some(stamp.bus) {
                return false;
            }
        }
        // The owner fixes the backing RAM and the stamp was issued for this
        // exact address, length, and mapping.
        let writes = if stamp.first_line == stamp.last_line {
            self.code_watch.lines[stamp.first_line].get()
        } else {
            self.code_watch.writes(stamp.first_line..=stamp.last_line)
        };
        writes == stamp.writes
    }
    /// Like `code_unchanged`, and synchronizes `stamp.tlb_epoch` when a
    /// verified page translation still matches `stamp.bus`.
    #[inline]
    pub fn code_unchanged_sync(&self, stamp: &mut CodeStamp, address: u32, bytes: usize) -> bool {
        if !self.code_unchanged(*stamp, address, bytes) {
            return false;
        }
        if stamp.paged {
            stamp.tlb_epoch = self.micro_tlb.epoch.get();
        }
        true
    }
    /// Fast intra-block check after a data/stack store: confirms no store wrote to
    /// the remaining bytes of the current block and no page table was invalidated.
    #[inline]
    pub fn stamp_intact(&self, stamp: CodeStamp) -> bool {
        if stamp.paged && stamp.tlb_epoch != self.micro_tlb.epoch.get() {
            return false;
        }
        let writes = if stamp.first_line == stamp.last_line {
            self.code_watch.lines[stamp.first_line].get()
        } else {
            self.code_watch.writes(stamp.first_line..=stamp.last_line)
        };
        writes == stamp.writes
    }
    /// Runs `f` on physical addresses, with paging off for its accesses
    /// (a DMA transfer, which bypasses the CPU's page tables).
    pub fn physical<R>(&mut self,f:impl FnOnce(&mut Self)->R)->R{
        let saved=self.paging.get();self.set_paging(None);
        let result=f(self);self.set_paging(saved);result
    }
    /// Paging off for host-side accesses (a front end reading video memory
    /// or the BIOS data area, as the display hardware does), keeping the
    /// TLB: writes to page-table frames flush it whatever the paging state
    /// (`store` and `write_bytes` call `table_write` on both paths), and
    /// `set_paging` with the same directory turns it back on.
    pub fn host_access(&mut self){
        if self.has_marks.get(){self.settle();}
        self.paging.set(None);
    }
    /// A CPU write to a frame holding a page table the TLB has used.
    fn table_write(&mut self,index:usize){let tlb=self.tlb.get_mut();if tlb.used&&tlb.holds_table(index){tlb.flush();self.micro_tlb.clear();}}
    /// Evicts the single linear page containing `linear` from both the
    /// micro-TLB and the 4096-entry TLB, without faulting or walking page tables.
    pub fn invlpg(&mut self,linear:u32){
        if self.has_marks.get(){self.settle();}
        let page=linear>>12;
        self.micro_tlb.invalidate(page);
        self.micro_tlb.bump_epoch();
        let slot=(page&TLB_MASK)as usize;
        let tlb=self.tlb.get_mut();
        if tlb.tags[slot]==(page<<1|1){tlb.tags[slot]=0;}
    }
    /// Returns whether the page containing `linear` is currently cached in
    /// the micro-TLB or 4096-entry TLB.
    pub fn tlb_contains(&self,linear:u32)->bool{
        let page=linear>>12;
        if self.micro_tlb.get(page).is_some_and(|m|m.page==page){return true;}
        let slot=(page&TLB_MASK)as usize;
        self.tlb.borrow().tags[slot]==(page<<1|1)
    }
    /// Turns paging on or off (CR0.PG, CR3, CPL). Paging off, or another
    /// page directory, flushes the TLB.
    #[inline]
    pub fn set_paging(&mut self, paging: Option<Paging>) {
        if self.has_marks.get() {
            self.settle();
        }
        // An already active, unchanged paging context has the same TLB
        // directory. Do not take this shortcut for None: host_access()
        // temporarily disables paging while deliberately retaining the TLB.
        if paging.is_some() && self.paging.get() == paging {
            return;
        }
        let tlb=self.tlb.get_mut();
        match paging{
            None=>{if tlb.directory.is_some()||tlb.used{tlb.flush();self.micro_tlb.clear();}},
            Some(p) if tlb.directory!=Some(p.directory)=>{tlb.flush();tlb.directory=Some(p.directory);self.micro_tlb.clear();},
            _=>{}
        }
        self.paging.set(paging);
    }
    /// Runs `f` with accesses at user level (`user`) or supervisor level,
    /// whatever CPL selected: the 386 reads descriptor tables and the TSS,
    /// and pushes on an inner-level stack, at supervisor level.
    pub fn as_level<T>(&self,user:bool,f:impl FnOnce(&Self)->T)->T{
        let saved=self.paging.get();
        self.paging.set(saved.map(|p|Paging{user,..p}));
        let result=f(self);
        self.paging.set(saved);
        result
    }
    /// A store at user or supervisor level (see `as_level`).
    pub fn store_as(&mut self,user:bool,address:u32,width:MemWidth,value:u32)->Result<(),AccessFault>{
        let saved=self.paging.get();
        self.paging.set(saved.map(|p|Paging{user,..p}));
        let result=self.store(address,width,value);
        self.paging.set(saved);
        result
    }
    /// Writes the accessed and dirty bits that walks have marked.
    pub fn settle(&mut self){
        if self.has_marks.get(){
            self.has_marks.set(false);
            for (at,bits) in self.marks.get_mut().drain(..){if let Some(b)=self.data.get_mut(at){self.code_watch.write(at,1);*b|=bits;}}
        }
    }
    fn byte(&self,index:usize)->u8{
        let mut b=self.data[index];
        if self.has_marks.get(){for &(at,bits) in self.marks.borrow().iter(){if at==index{b|=bits;}}}
        b
    }
    /// A page-table entry at a physical address, with marks applied.
    fn entry(&self,at:u32,linear:u32,write:bool)->Result<u32,AccessFault>{
        let at=self.physical_address(at);
        let range=self.range(at,4,false).map_err(|_|AccessFault::bus(linear,1,write))?;
        Ok(range.fold((0u32,0u32),|(v,i),index|(v|(u32::from(self.byte(index))<<(8*i)),i+1)).0)
    }
    /// Inspect the current 386-style page tables without a translation,
    /// TLB fill, device access or accessed/dirty update. These are table
    /// contents, not a claim about a cached translation's permissions.
    pub fn diagnostic_page_entries(&self,linear:u32)->(Option<u32>,Option<u32>){
        let Some(paging)=self.paging.get() else{return (None,None);};
        let pde_at=(paging.directory&!0xfff).wrapping_add((linear>>22)*4);
        let pde=self.entry(pde_at,linear,false).ok();
        let pte=pde.filter(|entry|entry&1!=0).and_then(|entry|{
            let at=(entry&!0xfff).wrapping_add(((linear>>12)&0x3ff)*4);
            self.entry(at,linear,false).ok()
        });
        (pde,pte)
    }
    /// The bus address of linear byte `linear` (before the A20 gate). With
    /// paging on: the PDE at CR3 + bits 31-22 * 4, then the PTE at its frame +
    /// bits 21-12 * 4. A missing entry is #PF with error bit 0 clear; a user
    /// access to a supervisor page, or a user write to a read-only page, is
    /// #PF with bit 0 set (the 386 does not check writes at CPL 0-2). Bit 1 is
    /// set for a write, bit 2 for user level. Only a walk that succeeds sets
    /// the accessed bits of both entries, and the PTE's dirty bit on a write.
    #[inline]
    pub fn translate(&self,linear:u32,write:bool)->Result<u32,AccessFault>{
        let Some(paging)=self.paging.get() else{return Ok(linear);};
        let code=(u8::from(write)<<1)|(u8::from(paging.user)<<2);
        let write_blocked=write&&(paging.user||paging.wp);
        let fault=|p:u8|AccessFault{address:linear,bytes:1,write,page:Some(code|p)};
        let page=linear>>12;
        if let Some(m)=self.micro_tlb.get(page){
            if m.directory==paging.directory&&m.page==page{
                if (paging.user&&m.bits&4==0)||(write_blocked&&m.bits&2==0){return Err(fault(1));}
                if !write||m.bits&0x40!=0{return Ok(m.frame|(linear&0xfff));}
            }
        }
        let slot=(page&TLB_MASK)as usize;
        {
            let tlb=self.tlb.borrow();
            if tlb.directory==Some(paging.directory)&&tlb.tags[slot]==(page<<1|1){
                let bits=tlb.bits[slot];
                if (paging.user&&bits&4==0)||(write_blocked&&bits&2==0){return Err(fault(1));}
                // A write to a page not yet dirty walks, to set the D bit.
                if !write||bits&0x40!=0{
                    self.micro_tlb.set(page,MicroTlb{directory:paging.directory,page,frame:tlb.frames[slot],bits});
                    return Ok(tlb.frames[slot]|(linear&0xfff));
                }
            }
        }
        let pde_at=(paging.directory&!0xfff).wrapping_add((linear>>22)*4);
        let pde=self.entry(pde_at,linear,write)?;
        if pde&1==0{return Err(fault(0));}
        let pte_at=(pde&!0xfff).wrapping_add(((linear>>12)&0x3ff)*4);
        let pte=self.entry(pte_at,linear,write)?;
        if pte&1==0{return Err(fault(0));}
        let both=pde&pte;
        if (paging.user&&both&4==0)||(write_blocked&&both&2==0){return Err(fault(1));}
        let mut marks=self.marks.borrow_mut();
        if pde&0x20==0{marks.push((self.physical_address(pde_at)as usize,0x20));}
        let bits:u8=0x20|if write{0x40}else{0};
        if pte&u32::from(bits)!=u32::from(bits){marks.push((self.physical_address(pte_at)as usize,bits));}
        if !marks.is_empty(){self.has_marks.set(true);}
        let mut tlb=self.tlb.borrow_mut();
        if tlb.directory==Some(paging.directory)&&tlb.table(self.physical_address(pde_at))&&tlb.table(self.physical_address(pte_at)){
            tlb.tags[slot]=page<<1|1;tlb.frames[slot]=pte&!0xfff;
            tlb.bits[slot]=(both&6) as u8|if write||pte&0x40!=0{0x40}else{0};tlb.used=true;
        }
        Ok((pte&!0xfff)|(linear&0xfff))
    }
    /// Observe a linear RAM byte for diagnostics, without changing guest
    /// A/D bits, filling the TLB, or touching device read latches.
    /// Cached mappings take precedence, as in an architectural read.
    pub fn diagnostic_ram_byte(&self,linear:u32)->Option<u8>{
        self.diagnostic_ram_byte_in(self.paging.get(),linear)
    }
    /// Passive linear RAM read under an explicit `paging` context, without
    /// changing `self.paging`, guest A/D bits, TLB state, or device read latches.
    pub fn diagnostic_ram_byte_in(&self,paging:Option<Paging>,linear:u32)->Option<u8>{
        let physical=if let Some(paging)=paging{
            let page=linear>>12;
            let cached=if let Some(m)=self.micro_tlb.get(page).filter(|m|m.directory==paging.directory&&m.page==page){
                Some((m.frame,m.bits))
            }else{
                let tlb=self.tlb.borrow();
                let slot=(page&TLB_MASK)as usize;
                if tlb.directory==Some(paging.directory)&&tlb.tags[slot]==(page<<1|1){
                    Some((tlb.frames[slot],tlb.bits[slot]))
                }else{None}
            };
            let (frame,bits)=if let Some(cached)=cached{cached}else{
                let pde_at=(paging.directory&!0xfff).wrapping_add((linear>>22)*4);
                let pde=self.entry(pde_at,linear,false).ok()?;
                if pde&1==0{return None;}
                let pte_at=(pde&!0xfff).wrapping_add(((linear>>12)&0x3ff)*4);
                let pte=self.entry(pte_at,linear,false).ok()?;
                if pte&1==0{return None;}
                (pte&!0xfff,(pde&pte&6) as u8)
            };
            if paging.user&&bits&4==0{return None;}
            frame|(linear&0xfff)
        }else{linear};
        let bus=self.physical_address(physical);
        let index=bus as usize;
        if self.svga_lfb(bus).is_some()||self.window(index).is_some()||self.svga_window(index).is_some(){
            return None;
        }
        self.data.get(index)?;
        Some(self.byte(index))
    }
    /// The physical byte (A20 applied) behind a linear byte.
    pub fn bus_address(&self,linear:u32,write:bool)->Result<u32,AccessFault>{self.locate(linear,write)}
    fn locate(&self,linear:u32,write:bool)->Result<u32,AccessFault>{Ok(self.physical_address(self.translate(linear,write)?))}
    /// Watch all text pages at B0000h..BFFFFh, regardless of program or mode.
    /// Disabled by default; only *changed* bytes create history records.
    pub fn start_text_watch(&mut self){self.text_watch=Some(TextWatch::new());}
    pub fn stop_text_watch(&mut self){self.text_watch=None;}
    pub fn text_watch_enabled(&self)->bool{self.text_watch.is_some()}
    pub fn text_watch_site(&mut self,cs:u16,ip:u32){
        if let Some(w)=self.text_watch.as_mut(){w.site=(cs,ip);}
        if let Some(t)=self.planar_trace.as_mut(){t.site=(cs,ip);}
    }
    pub fn text_watch_json(&self)->String{
        self.text_watch.as_ref().map_or_else(||r#"{"enabled":false}"#.into(),TextWatch::json)
    }
    /// Record writes to the given byte columns (stride 80) and row range of the planar window.
    pub fn start_planar_trace(&mut self,columns:Vec<usize>,rows:(usize,usize)){self.planar_trace=Some(PlanarTrace{columns,rows,..Default::default()});}
    /// Record cyan (set/reset colour 11, write mode 0) writes that land on a
    /// pixel the 640x480 `mask` marks 2 (not meant to be drawn); any row/column.
    pub fn start_planar_mask_trace(&mut self,mask:Vec<u8>){self.planar_trace=Some(PlanarTrace{mask:Some(mask),..Default::default()});}
    /// Registers at the instruction being run, kept for the trace entries.
    pub fn planar_trace_context(&mut self,ss:u16,regs:[u32;8]){if let Some(t)=self.planar_trace.as_mut(){t.ss=ss;t.regs=regs;}}
    pub fn stop_planar_trace(&mut self){self.planar_trace=None;}
    pub fn planar_trace_enabled(&self)->bool{self.planar_trace.is_some()}
    pub fn planar_trace_json(&self)->String{
        self.planar_trace.as_ref().map_or_else(||r#"{"enabled":false}"#.into(),|t|format!(r#"{{"enabled":true,"matching_writes":{},"first":[{}],"code_dumps":[{}]}}"#,t.total,t.entries.join(","),t.dumps.join(",")))
    }
    fn trace_planar_write(&mut self,at:usize,byte:u8){
        let Some(p)=self.planar.as_deref() else{return;};
        let Some(t)=self.planar_trace.as_ref() else{return;};
        let off=p.bank()as usize*super::vga_planar::PLANE+at;
        let (row,col)=(off/80,off%80);
        if let Some(mask)=t.mask.as_ref(){
            let cyan=p.gc[0]&15==11&&p.gc[1]&15==15&&p.gc[5]&3==0&&p.gc[3]&0x18==0;
            let bits=if p.gc[5]&3==0{p.gc[8]}else{0xff};
            let stray=(0..8).any(|b|bits&(0x80>>b)!=0&&mask.get(row*640+col*8+b)==Some(&2));
            if !cyan||!stray||row>=480{return;}
        }else if row<t.rows.0||row>=t.rows.1||!t.columns.contains(&col){return;}
        let entry=format!(r#"{{"site":"{:04X}:{:X}","row":{row},"col":{col},"value":{byte},"seq_map":{},"gc":{:?},"latch":{:?},"regs_eax_ecx_edx_ebx_esp_ebp_esi_edi":"{}","ss":"{:04X}"}}"#,t.site.0,t.site.1,p.seq[2],p.gc,p.latch_bytes(),t.regs.map(|r|format!("{r:08X}")).join(" "),t.ss);
        let (site,ss,sp)=(t.site,t.ss,t.regs[4]);
        let new_dump=t.dumps.len()<4&&!t.dumps.iter().any(|d|d.contains(&format!(r#""site":"{:04X}:{:X}""#,site.0,site.1)));
        let dump=if new_dump{
            let hex=|lin:usize,n:usize|self.data.get(lin..lin+n).map_or(String::new(),|b|b.iter().map(|x|format!("{x:02X}")).collect());
            let start=((site.0 as usize)<<4)+(site.1 as usize).saturating_sub(0xa0);
            let from=(site.1 as usize).saturating_sub(0xa0);
            let stack=((ss as usize)<<4)+(sp as usize&0xffff);
            Some(format!(r#"{{"site":"{:04X}:{:X}","code_from_ip":"{from:X}","code":"{}","stack_words":"{}"}}"#,site.0,site.1,hex(start,0x100),hex(stack,0x40)))
        }else{None};
        let t=self.planar_trace.as_mut().unwrap();
        t.total=t.total.saturating_add(1);
        if t.entries.len()<48{t.entries.push(entry);}
        if let Some(d)=dump{t.dumps.push(d);}
    }
    pub fn start_video_watch(&mut self){self.video_watch=Some(VideoWatch::default());}
    pub fn stop_video_watch(&mut self){self.video_watch=None;}
    pub fn video_watch_json(&self)->String{
        self.video_watch.as_ref().map_or_else(||r#"{"enabled":false}"#.into(),VideoWatch::json)
    }
    #[inline]
    fn note_video_write(&mut self,index:usize,changed:Option<bool>){
        if let Some(w)=self.video_watch.as_mut(){w.note(index,changed);}
    }
    pub fn bytes(&self)->&[u8] {&self.data}
    /// Physical limit below 0xA0000 (640 KiB conventional RAM) that has no
    /// paging, readonly ranges, or ROM mappings, so reads and non-code writes
    /// can access `data` directly without MMIO/ROM/fault handling.
    pub fn fast_conventional_limit(&self) -> u32 {
        if self.paging.get().is_some() {
            return 0;
        }
        let mut limit = 0xa0000u32.min(self.data.len() as u32);
        for r in self.readonly.iter().chain(self.rom.iter()) {
            if r.start < limit as usize {
                limit = r.start as u32;
            }
        }
        limit
    }
    /// Settles pending page-table marks and returns `(ram_ptr, watch_ptr, fast_limit)`
    /// for guarded direct conventional-RAM access on the current thread.
    pub fn fast_conventional_mut(&mut self) -> (*mut u8, *mut u64, u32) {
        self.settle();
        let limit = self.fast_conventional_limit();
        // `Cell<u64>` is `#[repr(transparent)]` over `u64`, and `code_watch.lines`
        // covers the full `data` buffer in `CODE_LINE` (64-byte) increments.
        (
            self.data.as_mut_ptr(),
            self.code_watch.lines.as_ptr() as *mut u64,
            limit,
        )
    }
    /// Physical read-only spans, for reproducing an initialized guest snapshot.
    pub fn a20_enabled(&self)->bool{self.a20_enabled}
    /// Monotonic counter bumped whenever video memory (`A0000h..BFFFFh`,
    /// planar planes, or SVGA banked/LFB VRAM) is written or replaced.
    #[inline]
    pub fn video_generation(&self)->u64{self.video_gen.generation}
    #[inline]
    /// Cumulative bytes from completed bulk operations on the linear aperture.
    pub fn lfb_traffic(&self)->LfbTraffic{self.video_gen.traffic}
    fn bump_video(&mut self){self.video_gen.generation=self.video_gen.generation.wrapping_add(1);}
    pub fn planar(&self)->Option<&super::vga_planar::Planar>{self.planar.as_deref()}
    pub fn planar_mut(&mut self)->Option<&mut super::vga_planar::Planar>{self.bump_video();self.planar.as_deref_mut()}
    pub fn set_planar(&mut self,planar:Option<super::vga_planar::Planar>){self.bump_video();self.planar=planar.map(Box::new);}
    pub fn svga(&self)->Option<&super::svga_vram::SvgaVram>{self.svga.as_deref()}
    pub fn svga_mut(&mut self)->Option<&mut super::svga_vram::SvgaVram>{self.bump_video();self.svga.as_deref_mut()}
    pub fn set_svga(&mut self,svga:Option<super::svga_vram::SvgaVram>){self.bump_video();self.svga=svga.map(Box::new);}
    fn svga_banked(&self)->bool{self.svga.as_deref().is_some_and(|s|s.banked())}
    fn svga_window(&self,index:usize)->Option<usize>{self.svga.as_deref()?.window_offset(index)}
    /// The PCI aperture can be disabled or moved independently of mode changes.
    pub fn map_lfb(&mut self,base:Option<u32>){
        self.lfb_base=base;
    }
    /// Update the transient Dine ABI 1.3 MMIO display layout snapshot.
    pub fn sync_dine_layout(&mut self,layout:super::dine_2d::DineDisplayLayout){
        if let Some(d)=self.dine_2d.as_deref_mut(){
            d.set_layout(layout);
        }else if self.svga.is_some(){
            self.dine_2d=Some(Box::new(super::dine_2d::Dine2dMmio::new(layout)));
        }
    }
    /// Clear transient Dine 2D MMIO staged args/status on reset or restore.
    pub fn reset_dine_2d(&mut self){
        if let Some(d)=self.dine_2d.as_deref_mut(){d.reset();}
    }
    fn dine_mmio_span(&self,bus:u32,bytes:usize)->Option<u32>{
        if self.lfb_base.is_none()||self.svga.is_none()||self.dine_2d.is_none(){return None;}
        let off=bus.checked_sub(super::dine_2d::DINE_MMIO_BASE)?;
        (u64::from(off)+bytes as u64<=u64::from(super::dine_2d::DINE_MMIO_SIZE)).then_some(off)
    }
    /// Attach or detach a single device-independent MMIO aperture on the physical bus.
    pub fn map_mmio(&mut self,mapping:Option<(u32,u32,std::sync::Arc<std::sync::Mutex<dyn MmioDevice + Send>>)>){
        self.mmio=mapping.map(|(base,size,device)|MmioSlot{base,size,device});
    }
    fn mmio_span(&self,bus:u32,bytes:usize)->Option<(&std::sync::Arc<std::sync::Mutex<dyn MmioDevice + Send>>,u32)>{
        let slot=self.mmio.as_ref()?;
        let off=bus.checked_sub(slot.base)?;
        (u64::from(off)+bytes as u64<=u64::from(slot.size)).then_some((&slot.device,off))
    }
    fn svga_lfb(&self,bus:u32)->Option<usize>{self.svga_lfb_span(bus,1)}
    fn svga_lfb_span(&self,bus:u32,bytes:usize)->Option<usize>{
        let svga=self.svga.as_deref()?;
        let off=bus.checked_sub(self.lfb_base?)?;
        let off=off as usize;
        (svga.lfb() && off.checked_add(bytes)?<=svga.bytes().len()).then_some(off)
    }
    /// Plane offset of a physical byte in the planar window, while one is mapped.
    fn window(&self,index:usize)->Option<usize>{
        self.planar.as_deref()?.aperture_offset(index)
    }
    fn alias(&self,address:u32,bytes:usize)->Option<usize>{
        let offset=address.checked_sub(PLANE_ALIAS)? as usize;
        (self.planar.as_deref().is_some_and(|p|offset+bytes<=4*p.plane_size())).then_some(offset)
    }
    /// Verify a host-only `PLANE_ALIAS` write span while planar memory is mapped.
    pub fn check_plane_alias(&self,address:u32,width:MemWidth)->Result<(),AccessFault>{
        let bytes=width.bytes()as usize;
        self.alias(address,bytes).map(|_|()).ok_or_else(||AccessFault::bus(address,bytes,true))
    }
    /// Commit a host-only `PLANE_ALIAS` write directly into mapped VGA planes.
    pub fn store_plane_alias(&mut self,address:u32,width:MemWidth,value:u32)->Result<(),AccessFault>{
        let bytes=width.bytes()as usize;
        let offset=self.alias(address,bytes).ok_or_else(||AccessFault::bus(address,bytes,true))?;
        self.write_plane_alias(offset,bytes,value);
        Ok(())
    }
    fn write_plane_alias(&mut self,offset:usize,bytes:usize,value:u32){
        self.bump_video();
        if self.video_watch.is_some(){
            for shift in 0..bytes{self.note_video_write(0xa0000+(offset+shift)%super::vga_planar::PLANE,None);}
        }
        let p=self.planar.as_deref_mut().unwrap();let ps=p.plane_size();
        for shift in 0..bytes{let at=offset+shift;p.poke(at/ps,at%ps,(value>>(shift*8))as u8);}
    }
    /// Unclaimed PCI reads in the high address gap return all ones on a PC.
    /// Limit this to the gap above the local APIC reservation and below the
    /// 440FX high BIOS region. A mapped framebuffer takes priority.
    /// Keep standalone CPU memory and DMA validation strict.
    pub fn enable_pc_high_pci_reads(&mut self){self.pc_high_pci_reads=true;}
    fn high_pci_read(&self,bus:u32,bytes:usize)->bool{
        bus>=0xfef0_0000 && self.pc_high_pci_reads && bus as usize>=self.data.len()
            && u64::from(bus)+bytes as u64<=0xffe0_0000
    }
    /// Unpopulated physical DRAM above installed RAM and below the 3 GiB PCI
    /// MMIO window behaves as open bus on a booted PC (reads return 0xFF, writes
    /// are silently dropped). Standalone CPU/DOS tests and DMA remain strict.
    fn open_dram_bus(&self,bus:u32,bytes:usize)->bool{
        self.pc_high_pci_reads
            && (bus as usize)>=self.data.len()
            && u64::from(bus)+bytes as u64<=0xc000_0000
    }
    pub fn set_a20_enabled(&mut self,enabled:bool){self.a20_enabled=enabled;}
    pub fn physical_address(&self,address:u32)->u32{if self.a20_enabled{address}else{address&!0x10_0000}}
    /// A contiguous bus span, or None when it crosses an A20 boundary.
    pub fn contiguous_slice(&self,address:u32,bytes:usize)->Option<&[u8]>{
        // Paged fetches go byte by byte, so the walk marks the code page.
        if self.paging.get().is_some(){return None;}
        if !self.a20_enabled&&bytes>0x100000-(address as usize&0xfffff){return None;}
        let start=self.physical_address(address)as usize;let end=start.checked_add(bytes)?;self.data.get(start..end)
    }
    fn range(&self,address:u32,bytes:usize,write:bool)->Result<std::ops::Range<usize>,AccessFault> {
        let fault=AccessFault::bus(address,bytes,write);
        let start=usize::try_from(address).map_err(|_|fault)?;
        let end=start.checked_add(bytes).ok_or(fault)?;
        if end>self.data.len() {return Err(fault);}
        // A 32-bit guest access cannot wrap to the beginning of RAM.
        if (address as u64)+(bytes as u64)>0x1_0000_0000 {return Err(fault);}
        if write && bytes!=0 && start<self.readonly_end && self.readonly.iter().any(|r|start<r.end && end>r.start) {return Err(fault);}
        Ok(start..end)
    }
    pub fn protect(&mut self,address:u32,bytes:usize)->Result<(),AccessFault> {
        self.settle();
        let range=self.range(address,bytes,false)?;
        if !range.is_empty() {self.readonly_end=self.readonly_end.max(range.end);self.readonly.push(range);}
        Ok(())
    }
    /// Marks physical bytes as ROM: later stores to them are accepted and
    /// dropped. Load the contents first (with `write_bytes`).
    pub fn rom(&mut self,address:u32,bytes:usize)->Result<(),AccessFault> {
        self.settle();
        let range=self.range(address,bytes,false)?;
        if !range.is_empty() {self.rom.push(range);}
        Ok(())
    }
    /// Makes physical bytes ordinary RAM again (the reverse of `rom`).
    pub fn unrom(&mut self,address:u32,bytes:usize)->Result<(),AccessFault> {
        self.settle();
        let cut=self.range(address,bytes,false)?;
        let mut kept=Vec::new();
        for r in self.rom.drain(..){
            if r.end<=cut.start||r.start>=cut.end{kept.push(r);continue;}
            if r.start<cut.start{kept.push(r.start..cut.start);}
            if r.end>cut.end{kept.push(cut.end..r.end);}
        }
        self.rom=kept;Ok(())
    }
    fn in_rom(&self,index:usize)->bool{self.rom.iter().any(|r|r.contains(&index))}
    pub fn check_write(&self,address:u32,width:MemWidth)->Result<(),AccessFault> {
        self.check_bus(address,width.bytes()as usize,true)
    }
    fn check_bus(&self,address:u32,bytes:usize,write:bool)->Result<(),AccessFault>{
        let fault=AccessFault::bus(address,bytes,write);
        if u64::from(address).checked_add(bytes as u64).is_none_or(|end|end>0x1_0000_0000){return Err(fault);}
        if self.paging.get().is_some(){
            // Same-page fast path: one translation and span check instead of byte-by-byte.
            if self.a20_enabled&&bytes>0&&(address&0xfff)+bytes as u32<=0x1000{
                let at=self.locate(address,write)?;
                let index=at as usize;
                if at<super::svga_vram::LFB_BASE{
                    if let Some(end)=index.checked_add(bytes){
                        if end<=self.data.len()&&(!write||index>=self.readonly_end){return Ok(());}
                    }
                }
                if self.svga_lfb_span(at,bytes).is_none()&&self.dine_mmio_span(at,bytes).is_none()&&self.mmio_span(at,bytes).is_none()&&!self.open_dram_bus(at,bytes)&&(write||!self.high_pci_read(at,bytes)){self.range(at,bytes,write).map_err(|_|fault)?;}
                return Ok(());
            }
            // Byte by byte: a page fault names the first byte that faults.
            for i in 0..bytes as u32{
                let at=self.locate(address+i,write)?;
                if self.svga_lfb(at).is_none()&&self.dine_mmio_span(at,1).is_none()&&self.mmio_span(at,1).is_none()&&!self.open_dram_bus(at,1)&&(write||!self.high_pci_read(at,1)){self.range(at,1,write).map_err(|_|fault)?;}
            }
            return Ok(());
        }
        if self.alias(address,bytes).is_some(){return Ok(());}
        let mut done=0usize;
        while done<bytes{
            let guest=address+done as u32;
            let chunk=if self.a20_enabled{bytes-done}else{(bytes-done).min(0x100000-(guest as usize&0xfffff))};
            let phys=self.physical_address(guest);
            if self.svga_lfb_span(phys,chunk).is_none()&&self.dine_mmio_span(phys,chunk).is_none()&&self.mmio_span(phys,chunk).is_none()&&!self.open_dram_bus(phys,chunk)&&(write||!self.high_pci_read(phys,chunk)){self.range(phys,chunk,write).map_err(|_|fault)?;}
            done+=chunk;
        }
        if bytes==0{
            let phys=self.physical_address(address);
            if self.svga_lfb(phys).is_none()&&self.dine_mmio_span(phys,0).is_none()&&self.mmio_span(phys,0).is_none()&&!self.open_dram_bus(phys,0){self.range(phys,0,write).map_err(|_|fault)?;}
        }
        Ok(())
    }
    fn load_bus_byte(&self,bus:u32,paged:bool)->u8{
        if let Some(off)=self.svga_lfb(bus){return self.svga.as_deref().unwrap().read_at(off);}
        if let Some(off)=self.dine_mmio_span(bus,1){return self.dine_2d.as_deref().unwrap().read(off,1) as u8;}
        if let Some((dev,off))=self.mmio_span(bus,1){return dev.lock().unwrap().mmio_read(off,1) as u8;}
        let index=bus as usize;
        if self.high_pci_read(bus,1)||self.open_dram_bus(bus,1){return 0xff;}
        if let Some(at)=self.window(index){return self.planar.as_deref().unwrap().read(at);}
        if let Some(off)=self.svga_window(index){return self.svga.as_deref().unwrap().read_at(off);}
        if paged{self.byte(index)}else{self.data[index]}
    }
    fn store_bus_byte(&mut self,bus:u32,byte:u8,allow_planar:bool){
        if let Some(off)=self.svga_lfb(bus){
            let changed=self.video_watch.is_some().then(||self.svga.as_deref().unwrap().read_at(off)!=byte);
            if let Some(c)=changed{self.note_video_write(0xa0000,Some(c));}
            self.bump_video();
            self.svga.as_deref_mut().unwrap().write_at(off,byte);
            return;
        }
        if self.dine_mmio_span(bus,1).is_some()||self.open_dram_bus(bus,1){return;}
        if let Some((dev,off))=self.mmio_span(bus,1){
            dev.lock().unwrap().mmio_write(off,1,u32::from(byte),&self.data);
            return;
        }
        let index=bus as usize;
        if allow_planar{
            if let Some(at)=self.window(index){
                self.note_video_write(index,None);
                self.trace_planar_write(at,byte);
                self.bump_video();
                self.planar.as_deref_mut().unwrap().write(at,byte);
                return;
            }
        }
        if let Some(off)=self.svga_window(index){
            let changed=self.video_watch.is_some().then(||self.svga.as_deref().unwrap().read_at(off)!=byte);
            if let Some(c)=changed{self.note_video_write(index,Some(c));}
            self.bump_video();
            self.svga.as_deref_mut().unwrap().write_at(off,byte);
            return;
        }
        if !self.in_rom(index){
            if (0xa0000..0xc0000).contains(&index){self.bump_video();}
            self.note_video_write(index,Some(self.data[index]!=byte));
            if let Some(w)=self.text_watch.as_mut(){w.write(index,self.data[index],byte);}
            self.code_watch.write(index,1);
            self.data[index]=byte;
            self.table_write(index);
        }
    }
    /// Read one byte for a bus master (DMA), bypassing CPU page translation.
    /// Keep the existing physical bus/A20 policy, including device windows,
    /// without changing the CPU paging context or invalidating its TLB.
    /// Pending hardware page-table accessed/dirty marks remain visible.
    pub fn load_physical_byte(&self,address:u32)->Result<u8,AccessFault>{
        let bus=self.physical_address(address);
        if self.svga_lfb(bus).is_none(){
            self.range(bus,1,false).map_err(|_|AccessFault::bus(address,1,false))?;
        }
        Ok(self.load_bus_byte(bus,true))
    }
    pub fn load(&self,address:u32,width:MemWidth)->Result<u32,AccessFault> {
        let bytes=width.bytes()as usize;
        if self.paging.get().is_some(){
            // Same-page fast path: one TLB lookup instead of 2*bytes lookups.
            if self.a20_enabled&&(address&0xfff)+bytes as u32<=0x1000{
                let bus=self.locate(address,false)?;
                let index=bus as usize;
                if index<self.data.len(){
                    if let Some(end)=index.checked_add(bytes){
                        if end<=self.data.len()
                            &&!(0xa0000..0xc0000).contains(&index)
                            &&!self.has_marks.get()
                        {
                            let s=&self.data[index..end];
                            return Ok(match width{
                                MemWidth::Byte=>u32::from(s[0]),
                                MemWidth::Word=>u32::from(u16::from_le_bytes([s[0],s[1]])),
                                MemWidth::Dword=>u32::from_le_bytes([s[0],s[1],s[2],s[3]]),
                            });
                        }
                    }
                }else if let Some(off)=self.svga_lfb_span(bus,bytes){
                    let v=&self.svga.as_deref().unwrap().bytes()[off..off+bytes];
                    return Ok(match width{
                        MemWidth::Byte=>u32::from(v[0]),
                        MemWidth::Word=>u32::from(u16::from_le_bytes([v[0],v[1]])),
                        MemWidth::Dword=>u32::from_le_bytes([v[0],v[1],v[2],v[3]]),
                    });
                }else if let Some(off)=self.dine_mmio_span(bus,bytes){
                    return Ok(self.dine_2d.as_deref().unwrap().read(off,width.bytes()));
                }else if let Some((dev,off))=self.mmio_span(bus,bytes){
                    return Ok(dev.lock().unwrap().mmio_read(off,width.bytes()));
                }
            }
            self.check_bus(address,bytes,false)?;
            let mut value=0u32;
            for shift in 0..bytes{
                let bus=self.locate(address+shift as u32,false)?;
                value|=u32::from(self.load_bus_byte(bus,true))<<(shift*8);
            }
            return Ok(value);
        }
        self.check_bus(address,bytes,false)?;
        let mut value=0u32;
        if let Some(offset)=self.alias(address,bytes){
            let p=self.planar.as_deref().unwrap();let ps=p.plane_size();
            for shift in 0..bytes{let at=offset+shift;value|=u32::from(p.peek(at/ps,at%ps))<<(shift*8);}
            return Ok(value);
        }
        if self.a20_enabled||bytes<=0x100000-(address as usize&0xfffff){
            let phys=self.physical_address(address);
            if let Some(off)=self.dine_mmio_span(phys,bytes){
                return Ok(self.dine_2d.as_deref().unwrap().read(off,width.bytes()));
            }
            if let Some((dev,off))=self.mmio_span(phys,bytes){
                return Ok(dev.lock().unwrap().mmio_read(off,width.bytes()));
            }
        }
        for shift in 0..bytes {
            let bus=self.physical_address(address+shift as u32);
            value|=u32::from(self.load_bus_byte(bus,false))<<(shift*8);
        }
        Ok(value)
    }
    /// Loads as `load` does, then overlays bytes of stores this instruction
    /// has staged but not committed, in staging order, so a later read in the
    /// same instruction sees its earlier writes (ENTER reads frame pointers
    /// it may just have pushed).
    pub fn load_staged(&self,address:u32,width:MemWidth,staged:&[Option<(u32,MemWidth,u32)>],extra:&[(u32,MemWidth,u32)])->Result<u32,AccessFault> {
        let mut value=self.load(address,width)?;
        let bytes=width.bytes()as u32;
        for &(at,w,v) in staged.iter().flatten().chain(extra.iter()){
            for b in 0..w.bytes()as u32{
                let Ok(phys)=self.locate(at.wrapping_add(b),true) else{continue;};
                for i in 0..bytes{
                    if self.locate(address.wrapping_add(i),false).ok()==Some(phys){value=(value&!(0xff<<(i*8)))|(((v>>(b*8))&0xff)<<(i*8));}
                }
            }
        }
        Ok(value)
    }
    pub fn store(&mut self,address:u32,width:MemWidth,value:u32)->Result<(),AccessFault> {
        if self.has_marks.get(){self.settle();}
        let bytes=width.bytes()as usize;
        if self.paging.get().is_some(){
            // Same-page fast path: one TLB lookup and one slice write for ordinary
            // RAM or SVGA LFB.
            if self.a20_enabled&&(address&0xfff)+bytes as u32<=0x1000{
                let bus=self.locate(address,true)?;
                let index=bus as usize;
                if index<self.data.len(){
                    if let Some(end)=index.checked_add(bytes){
                        if end<=self.data.len()
                            &&!(0xa0000..0xc0000).contains(&index)
                            &&self.text_watch.is_none()
                            &&self.video_watch.is_none()
                            &&(index>=self.readonly_end||self.readonly.iter().all(|r|end<=r.start||index>=r.end))
                            &&(index>=0x10_0000||self.rom.iter().all(|r|end<=r.start||index>=r.end))
                        {
                            let s=&mut self.data[index..end];
                            match width{
                                MemWidth::Byte=>s[0]=value as u8,
                                MemWidth::Word=>s.copy_from_slice(&(value as u16).to_le_bytes()),
                                MemWidth::Dword=>s.copy_from_slice(&value.to_le_bytes()),
                            }
                            self.code_watch.write(index,bytes);
                            self.table_write(index);
                            if self.has_marks.get(){self.settle();}
                            return Ok(());
                        }
                    }
                }else if let Some(off)=self.svga_lfb_span(bus,bytes){
                    if self.video_watch.is_none(){
                        self.bump_video();
                        let v=self.svga.as_deref_mut().unwrap().write_slice_mut(off,bytes).unwrap();
                        match width{
                            MemWidth::Byte=>v[0]=value as u8,
                            MemWidth::Word=>v.copy_from_slice(&(value as u16).to_le_bytes()),
                            MemWidth::Dword=>v.copy_from_slice(&value.to_le_bytes()),
                        }
                        if self.has_marks.get(){self.settle();}
                        return Ok(());
                    }
                }else if let Some(off)=self.dine_mmio_span(bus,bytes){
                    let mut changed=false;
                    if let (Some(d),Some(svga))=(self.dine_2d.as_deref_mut(),self.svga.as_deref_mut()){
                        changed=d.write(off,width.bytes(),value,svga);
                    }
                    if changed{self.bump_video();}
                    if self.has_marks.get(){self.settle();}
                    return Ok(());
                }else if let Some((dev,off))=self.mmio_span(bus,bytes){
                    dev.lock().unwrap().mmio_write(off,width.bytes(),value,&self.data);
                    if self.has_marks.get(){self.settle();}
                    return Ok(());
                }
            }
            self.check_bus(address,bytes,true)?;
            for shift in 0..bytes{
                let bus=self.locate(address+shift as u32,true)?;
                self.store_bus_byte(bus,(value>>(shift*8)) as u8,true);
            }
            if self.has_marks.get(){self.settle();}
            return Ok(());
        }
        self.check_bus(address,bytes,true)?;
        if let Some(offset)=self.alias(address,bytes){
            self.write_plane_alias(offset,bytes,value);
            return Ok(());
        }
        if self.a20_enabled||bytes<=0x100000-(address as usize&0xfffff){
            let phys=self.physical_address(address);
            if let Some(off)=self.dine_mmio_span(phys,bytes){
                let mut changed=false;
                if let (Some(d),Some(svga))=(self.dine_2d.as_deref_mut(),self.svga.as_deref_mut()){
                    changed=d.write(off,width.bytes(),value,svga);
                }
                if changed{self.bump_video();}
                return Ok(());
            }
            if let Some((dev,off))=self.mmio_span(phys,bytes){
                dev.lock().unwrap().mmio_write(off,width.bytes(),value,&self.data);
                return Ok(());
            }
        }
        for shift in 0..bytes {
            let bus=self.physical_address(address+shift as u32);
            self.store_bus_byte(bus,(value>>(shift*8)) as u8,true);
        }
        Ok(())
    }
    /// Bulk forward `REP STOS` within a single 4 KiB page (RAM, linear VRAM or planar STOSB).
    /// Returns the number of elements stored (0 if the caller should fall back to
    /// element-by-element execution for faults, watches, ROM/readonly, or page edges).
    pub fn bulk_stos(&mut self,dst_linear:u32,elem_bytes:usize,value:u32,max_count:usize)->usize{
        if max_count==0||!self.a20_enabled||self.planar_trace.is_some()
            ||self.text_watch.is_some()||self.video_watch.is_some()
        {
            return 0;
        }
        let page_rem=0x1000usize-(dst_linear as usize&0xfff);
        let count=(page_rem/elem_bytes).min(max_count);
        if count==0{return 0;}
        let n_bytes=count*elem_bytes;
        if self.has_marks.get(){self.settle();}
        let Ok(bus)=self.locate(dst_linear,true) else{return 0;};
        // Both apertures and bank boundaries are page aligned. Classify
        // physical addresses after translation, even for paged aliases.
        if let Some(off)=self.window(bus as usize){
            if elem_bytes!=1 || self.range(bus,n_bytes,true).is_err(){return 0;}
            let ok=self.planar.as_deref_mut().unwrap().fill_bytes(off,value as u8,n_bytes);
            if ok{self.bump_video();if self.has_marks.get(){self.settle();}}
            return if ok{count}else{0};
        }
        if self.svga_window(bus as usize).is_some(){return 0;}
        let fill=|slice:&mut [u8]|match elem_bytes{
            1=>slice.fill(value as u8),
            2=>{let b=(value as u16).to_le_bytes();for c in slice.chunks_exact_mut(2){c.copy_from_slice(&b);}},
            _=>{let b=value.to_le_bytes();for c in slice.chunks_exact_mut(4){c.copy_from_slice(&b);}},
        };
        if let Some(off)=self.svga_lfb_span(bus,n_bytes){
            self.bump_video();
            fill(self.svga.as_deref_mut().unwrap().write_slice_mut(off,n_bytes).unwrap());
            self.video_gen.traffic.fill+=n_bytes as u64;
            if self.has_marks.get(){self.settle();}
            return count;
        }
        let index=bus as usize;
        let Some(end)=index.checked_add(n_bytes) else{return 0;};
        if end>self.data.len()
            ||(index<self.readonly_end&&self.readonly.iter().any(|r|index<r.end&&end>r.start))
            ||(index<0x10_0000&&self.rom.iter().any(|r|index<r.end&&end>r.start))
        {
            return 0;
        }
        fill(&mut self.data[index..end]);
        if index<0xc0000&&end>0xa0000{self.bump_video();}
        self.code_watch.write(index,n_bytes);
        self.table_write(index);
        if self.has_marks.get(){self.settle();}
        count
    }
    /// Bulk forward `REP MOVS` within a single 4 KiB page on both source and destination
    /// (RAM, linear VRAM, or planar latch MOVSB). Returns elements copied (0 to fall back).
    pub fn bulk_movs(&mut self,dst_linear:u32,src_linear:u32,elem_bytes:usize,max_count:usize)->usize{
        if max_count==0||!self.a20_enabled||self.planar_trace.is_some()
            ||self.text_watch.is_some()||self.video_watch.is_some()
        {
            return 0;
        }
        let dst_rem=0x1000usize-(dst_linear as usize&0xfff);
        let src_rem=0x1000usize-(src_linear as usize&0xfff);
        let count=(dst_rem.min(src_rem)/elem_bytes).min(max_count);
        if count==0{return 0;}
        let n_bytes=count*elem_bytes;
        if self.has_marks.get(){self.settle();}
        let Ok(src_bus)=self.locate(src_linear,false) else{return 0;};
        let Ok(dst_bus)=self.locate(dst_linear,true) else{return 0;};
        if self.has_marks.get(){self.settle();}
        let src=src_bus as usize;
        let dst=dst_bus as usize;
        match (self.window(src),self.window(dst)){
            (Some(from),Some(to)) if elem_bytes==1 && self.range(src_bus,n_bytes,false).is_ok()
                && self.range(dst_bus,n_bytes,true).is_ok()=>{
                let ok=self.planar.as_deref_mut().unwrap().copy_latched(from,to,n_bytes);
                if ok{self.bump_video();}
                return if ok{count}else{0};
            }
            (None,None)=>{},
            _=>return 0,
        }
        if self.svga_window(src).is_some()||self.svga_window(dst).is_some(){return 0;}
        let src_lfb=self.svga_lfb_span(src_bus,n_bytes);
        let dst_lfb=self.svga_lfb_span(dst_bus,n_bytes);
        match (src_lfb,dst_lfb){
            (None,Some(doff))=>{
                let si=src_bus as usize;
                let Some(se)=si.checked_add(n_bytes) else{return 0;};
                if se>self.data.len(){return 0;}
                // Shadow framebuffers can upload the same scanlines repeatedly.
                // Compare after both translations so access checks and page
                // bookkeeping still happen. Avoid a comparison for short runs.
                if n_bytes>=64 && self.svga.as_deref().unwrap().bytes()[doff..doff+n_bytes]==self.data[si..se]{
                    self.video_gen.traffic.skipped_upload+=n_bytes as u64;
                    return count;
                }
                self.bump_video();
                let vram=self.svga.as_deref_mut().unwrap().write_slice_mut(doff,n_bytes).unwrap();
                vram.copy_from_slice(&self.data[si..se]);
                self.video_gen.traffic.upload+=n_bytes as u64;
                count
            },
            (Some(soff),None)=>{
                let di=dst_bus as usize;
                let Some(de)=di.checked_add(n_bytes) else{return 0;};
                if de>self.data.len()
                    ||self.readonly.iter().any(|r|di<r.end&&de>r.start)
                    ||(di<0x10_0000&&self.rom.iter().any(|r|di<r.end&&de>r.start))
                {
                    return 0;
                }
                let vram=self.svga.as_deref().unwrap().bytes();
                self.data[di..de].copy_from_slice(&vram[soff..soff+n_bytes]);
                self.video_gen.traffic.readback+=n_bytes as u64;
                if di<0xc0000&&de>0xa0000{self.bump_video();}
                self.code_watch.write(di,n_bytes);
                self.table_write(di);
                count
            },
            (Some(soff),Some(doff))=>{
                // Forward MOVS can scroll towards lower addresses with memmove.
                // Higher overlapping destinations need sequential propagation.
                if soff<doff&&doff<soff+n_bytes{return 0;}
                if soff==doff{return count;}
                self.bump_video();
                self.svga.as_deref_mut().unwrap().copy_within(soff..soff+n_bytes,doff);
                self.video_gen.traffic.copy+=n_bytes as u64;
                count
            },
            (None,None)=>{
                let (si,di)=(src_bus as usize,dst_bus as usize);
                let (Some(se),Some(de))=(si.checked_add(n_bytes),di.checked_add(n_bytes)) else{return 0;};
                if se>self.data.len()||de>self.data.len()
                    ||self.readonly.iter().any(|r|di<r.end&&de>r.start)
                    ||(di<0x10_0000&&self.rom.iter().any(|r|di<r.end&&de>r.start))
                {
                    return 0;
                }
                // Overlapping forward copy where dst > src has element-wise semantics.
                if di>si&&di<se{return 0;}
                self.data.copy_within(si..se,di);
                if di<0xc0000&&de>0xa0000{self.bump_video();}
                self.code_watch.write(di,n_bytes);
                self.table_write(di);
                count
            },
        }
    }
    // Debugger bulk writes have the same full-range permission check.
    pub fn write_bytes(&mut self,address:u32,data:&[u8])->Result<(),AccessFault> {
        self.settle();
        self.check_bus(address,data.len(),true)?;
        if self.paging.get().is_some(){
            for (i,&b) in data.iter().enumerate(){
                let bus=self.locate(address+i as u32,true)?;
                self.store_bus_byte(bus,b,false);
            }
            self.settle();
            return Ok(());
        }
        let mut done=0;
        while done<data.len(){
            let guest=address+done as u32;
            let chunk=if self.a20_enabled{data.len()-done}else{(data.len()-done).min(0x100000-(guest as usize&0xfffff))};
            for i in 0..chunk{
                let bus=self.physical_address(guest+i as u32);
                self.store_bus_byte(bus,data[done+i],false);
            }
            done+=chunk;
        }
        Ok(())
    }
}

// Standalone instruction checks embed the code above the first test module.
// The VM snapshot codec depends on the full machine.
#[cfg(test)]
#[path = "../../../tests/unit/memory.rs"]
mod tests;

impl Ram {
    pub(crate) fn save_state<W: std::io::Write>(&mut self, w: &mut crate::savestate::Writer<W>) -> Result<(), String> {
        self.settle();
        w.write_sparse_pages(&self.data)?;
        w.write_u32(self.readonly.len() as u32)?;
        for r in &self.readonly {
            w.write_u64(r.start as u64)?;
            w.write_u64(r.end as u64)?;
        }
        w.write_u64(self.readonly_end as u64)?;
        w.write_u32(self.rom.len() as u32)?;
        for r in &self.rom {
            w.write_u64(r.start as u64)?;
            w.write_u64(r.end as u64)?;
        }
        w.write_bool(self.a20_enabled)?;
        w.write_bool(self.pc_high_pci_reads)?;
        match &self.planar {
            None => w.write_bool(false)?,
            Some(p) => { w.write_bool(true)?; crate::savestate::save_planar(p, w)?; }
        }
        match &self.svga {
            None => w.write_bool(false)?,
            Some(s) => { w.write_bool(true)?; crate::savestate::save_svga(s, w)?; }
        }
        w.write_opt_u32(self.lfb_base)?;
        crate::savestate::save_paging(self.paging.get(), w)
    }
    pub(crate) fn load_state<R: std::io::Read>(r: &mut crate::savestate::Reader<R>) -> Result<Self, String> {
        let data = r.read_sparse_pages(crate::savestate::MAX_RAM_BYTES)?;
        let len = data.len();
        let n_ro = r.read_u32()? as usize;
        if n_ro > 4096 { return Err("too many readonly ranges in save-state".into()); }
        let mut readonly = Vec::with_capacity(n_ro);
        for _ in 0..n_ro {
            let start = usize::try_from(r.read_u64()?).map_err(|_| "readonly range start overflow")?;
            let end = usize::try_from(r.read_u64()?).map_err(|_| "readonly range end overflow")?;
            if start > end || end > len { return Err("readonly range outside RAM in save-state".into()); }
            readonly.push(start..end);
        }
        let readonly_end = usize::try_from(r.read_u64()?).map_err(|_| "readonly_end overflow")?;
        if readonly_end > len { return Err("readonly_end outside RAM in save-state".into()); }
        let n_rom = r.read_u32()? as usize;
        if n_rom > 4096 { return Err("too many rom ranges in save-state".into()); }
        let mut rom = Vec::with_capacity(n_rom);
        for _ in 0..n_rom {
            let start = usize::try_from(r.read_u64()?).map_err(|_| "rom range start overflow")?;
            let end = usize::try_from(r.read_u64()?).map_err(|_| "rom range end overflow")?;
            if start > end || end > len { return Err("rom range outside RAM in save-state".into()); }
            rom.push(start..end);
        }
        let a20_enabled = r.read_bool()?;
        let pc_high_pci_reads = r.read_bool()?;
        let planar = if r.read_bool()? { Some(Box::new(crate::savestate::load_planar(r)?)) } else { None };
        let svga = if r.read_bool()? { Some(Box::new(crate::savestate::load_svga(r)?)) } else { None };
        let lfb_base = r.read_opt_u32()?;
        let paging = crate::savestate::load_paging(r)?;
        Ok(Self {
            data,
            readonly,
            readonly_end,
            rom,
            a20_enabled,
            pc_high_pci_reads,
            planar,
            svga,
            lfb_base,
            dine_2d: None,
            mmio: None,
            video_gen: VideoGen{generation:1,..Default::default()},
            paging: std::cell::Cell::new(paging),
            micro_tlb: Default::default(),
            marks: Default::default(),
            has_marks: std::cell::Cell::new(false),
            tlb: std::cell::RefCell::new(Tlb::new(len)),
            code_watch: CodeWatch::new(len),
            text_watch: None,
            video_watch: None,
            planar_trace: None,
            code_origins: Default::default(),
        })
    }
}

#[cfg(test)]
mod micro_tlb_tests {
    use super::*;

    #[test]
    fn micro_tlb_caches_translation_and_invalidates_on_paging_and_table_write() {
        let mut ram = Ram::new(0x10000);
        // Page directory at 0x1000, PDE[0] -> page table at 0x2000 (present + writable + accessed)
        let pde0: u32 = 0x2023;
        ram.data[0x1000..0x1004].copy_from_slice(&pde0.to_le_bytes());
        // PTE[2] (linear 0x2000) -> identity frame 0x2000 so stores into the page table succeed
        let pte2: u32 = 0x2023;
        ram.data[0x2008..0x200C].copy_from_slice(&pte2.to_le_bytes());
        // PTE[4] (linear 0x4000) -> physical frame 0x5000 (present + writable + accessed)
        let pte4_initial: u32 = 0x5023;
        ram.data[0x2010..0x2014].copy_from_slice(&pte4_initial.to_le_bytes());

        ram.set_paging(Some(Paging { directory: 0x1000, user: false, wp: false }));
        // First walk populates Tlb; second access on same page hits Tlb and populates MicroTlb; third hits MicroTlb.
        assert_eq!(ram.translate(0x4123, false).unwrap(), 0x5123);
        assert_eq!(ram.translate(0x4456, false).unwrap(), 0x5456);
        assert!(ram.micro_tlb.get(4).is_some());
        assert_eq!(ram.translate(0x4789, false).unwrap(), 0x5789);

        // Changing page directory flushes MicroTlb
        ram.set_paging(Some(Paging { directory: 0x1800, user: false, wp: false }));
        assert!(ram.micro_tlb.get(4).is_none());

        // Re-enable paging on 0x1000, populate MicroTlb, then overwrite PTE[4] -> frame 0x6000
        ram.set_paging(Some(Paging { directory: 0x1000, user: false, wp: false }));
        assert_eq!(ram.translate(0x4010, false).unwrap(), 0x5010);
        assert_eq!(ram.translate(0x4020, false).unwrap(), 0x5020);
        assert!(ram.micro_tlb.get(4).is_some());

        let pte4_updated: u32 = 0x6023;
        ram.store(0x2010, MemWidth::Dword, pte4_updated).unwrap();
        assert!(ram.micro_tlb.get(4).is_none());
        assert_eq!(ram.translate(0x4010, false).unwrap(), 0x6010);
    }

    #[test]
    fn fast_conventional_limit_clamps_below_readonly_rom_and_paging() {
        let mut ram = Ram::new(1024 * 1024);
        assert_eq!(ram.fast_conventional_limit(), 0xa0000);
        let (_, _, lim) = ram.fast_conventional_mut();
        assert_eq!(lim, 0xa0000);

        ram.protect(0x50000, 0x1000).unwrap();
        assert_eq!(ram.fast_conventional_limit(), 0x50000);

        ram.rom(0x20000, 0x100).unwrap();
        assert_eq!(ram.fast_conventional_limit(), 0x20000);

        ram.set_paging(Some(Paging { directory: 0x1000, user: false, wp: false }));
        assert_eq!(ram.fast_conventional_limit(), 0);
    }

    #[test]
    fn tlb_tracks_and_flushes_page_tables_above_16_mib_and_resize_checks_bounds() {
        let mut ram = Ram::new(32 << 20);
        assert!(ram.resize(64 << 20).is_ok());
        assert_eq!(ram.bytes().len(), 64 << 20);
        // Put page directory and page table above 16 MiB (at 20 MiB and 20 MiB + 4 KiB).
        let pd = 0x0140_0000u32;
        let pt = 0x0140_1000u32;
        ram.store(pd, MemWidth::Dword, pt | 0x23).unwrap();
        ram.store(pd + (pt >> 22) * 4, MemWidth::Dword, pt | 0x23).unwrap();
        // Identity map the page table itself and map linear 0x4000 -> physical 0x0150_0000.
        ram.store(pt + ((pt >> 12) & 0x3ff) * 4, MemWidth::Dword, pt | 0x23).unwrap();
        ram.store(pt + 4 * 4, MemWidth::Dword, 0x0150_0023).unwrap();

        ram.set_paging(Some(Paging { directory: pd, user: false, wp: false }));
        assert_eq!(ram.translate(0x4123, false).unwrap(), 0x0150_0123);
        assert!(ram.tlb_contains(0x4123), "TLB should track tables above 16 MiB");

        // Writing into the page-table frame at 20 MiB must flush the TLB.
        ram.store(pt + 4 * 4, MemWidth::Dword, 0x0160_0023).unwrap();
        assert!(!ram.tlb_contains(0x4123), "TLB should flush when table above 16 MiB changes");
        assert_eq!(ram.translate(0x4123, false).unwrap(), 0x0160_0123);

        // Resizing below a ROM range is refused.
        ram.set_paging(None);
        ram.rom(0x0200_0000, 0x1000).unwrap();
        assert!(ram.resize(16 << 20).is_err());
    }

    #[test]
    fn diagnostic_ram_read_does_not_mark_pages_or_populate_tlb(){
        let mut ram=Ram::new(0x10000);
        ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
        ram.store(0x200c,MemWidth::Dword,0x5007).unwrap();
        ram.store(0x2010,MemWidth::Dword,0x6003).unwrap();
        ram.store(0x5000,MemWidth::Byte,0x5a).unwrap();
        ram.set_paging(Some(Paging{directory:0x1000,user:true,wp:true}));
        assert_eq!(ram.diagnostic_ram_byte(0x3000),Some(0x5a));
        assert_eq!(ram.diagnostic_ram_byte(0x4000),None);
        assert_eq!(ram.diagnostic_ram_byte(0x7000),None);
        assert!(!ram.tlb_contains(0x3000));
        assert!(!ram.has_marks.get());
        assert_eq!(ram.entry(0x1000,0,false).unwrap(),0x2007);
        assert_eq!(ram.entry(0x200c,0,false).unwrap(),0x5007);
        assert_eq!(ram.load(0x3000,MemWidth::Byte).unwrap(),0x5a);
        assert!(ram.tlb_contains(0x3000));
        let marks=ram.marks.borrow().clone();
        assert_eq!(ram.diagnostic_ram_byte(0x3000),Some(0x5a));
        assert_eq!(*ram.marks.borrow(),marks);
    }

    #[test]
    fn pc_high_pci_reads_only_supplies_cpu_reads_after_translation(){
        let mut ram=Ram::new(0x10000);
        let at=0xff80_3210;
        assert!(ram.load(at,MemWidth::Dword).is_err());
        ram.enable_pc_high_pci_reads();
        assert_eq!(ram.load(at,MemWidth::Dword).unwrap(),u32::MAX);
        assert_eq!(ram.load(0xff00_0000,MemWidth::Byte).unwrap(),255);
        assert_eq!(ram.load(0xffdf_fffe,MemWidth::Word).unwrap(),65535);
        assert!(ram.load(u32::MAX,MemWidth::Word).is_err());
        assert!(ram.load(0xfeef_ffff,MemWidth::Byte).is_err());
        assert!(ram.load(0xffdf_ffff,MemWidth::Word).is_err());
        assert!(ram.load(0xffe0_0000,MemWidth::Byte).is_err());
        assert!(ram.load_physical_byte(at).is_err());
        assert!(ram.store(at,MemWidth::Dword,0).is_err());
        ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
        ram.store(0x2004,MemWidth::Dword,0xff80_3007).unwrap();
        ram.set_paging(Some(Paging{directory:0x1000,user:true,wp:true}));
        assert_eq!(ram.load(0x1210,MemWidth::Dword).unwrap(),u32::MAX);
        assert!(ram.load(at,MemWidth::Byte).unwrap_err().page.is_some());
        assert_eq!(ram.load(0x1fff,MemWidth::Word).unwrap_err().address,0x2000);
        assert!(ram.store(0x1210,MemWidth::Byte,0).is_err());
    }

    #[test]
    fn pc_open_dram_bus_returns_ones_and_drops_writes_above_installed_ram(){
        let mut ram=Ram::new(0x10000);
        assert!(ram.load(0x10000,MemWidth::Dword).is_err());
        assert!(ram.store(0x10000,MemWidth::Dword,0x1234_5678).is_err());

        ram.enable_pc_high_pci_reads();
        ram.store(0x0000,MemWidth::Dword,0x1122_3344).unwrap();
        ram.store(0xfffc,MemWidth::Dword,0x5566_7788).unwrap();
        assert_eq!(ram.load(0x10000,MemWidth::Byte).unwrap(),0xff);
        assert_eq!(ram.load(0x10000,MemWidth::Word).unwrap(),0xffff);
        assert_eq!(ram.load(0x10000,MemWidth::Dword).unwrap(),u32::MAX);
        ram.store(0x10000,MemWidth::Dword,0xdead_beef).unwrap();
        assert_eq!(ram.load(0x10000,MemWidth::Dword).unwrap(),u32::MAX);
        assert_eq!(ram.load(0x0000,MemWidth::Dword).unwrap(),0x1122_3344);
        assert_eq!(ram.load(0xfffc,MemWidth::Dword).unwrap(),0x5566_7788);

        // Paged top-of-RAM probe (mirrors OS probing the page immediately above installed RAM).
        ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
        ram.store(0x2000+0x20*4,MemWidth::Dword,0xf007).unwrap();
        ram.store(0x2000+0x21*4,MemWidth::Dword,0x10007).unwrap();
        ram.store(0xf000,MemWidth::Dword,0x00c9_0f9e).unwrap();
        ram.set_paging(Some(Paging{directory:0x1000,user:false,wp:false}));
        assert_eq!(ram.load(0x20000,MemWidth::Dword).unwrap(),0x00c9_0f9e);
        assert_eq!(ram.load(0x21000,MemWidth::Dword).unwrap(),u32::MAX);
        ram.store(0x21000,MemWidth::Dword,0xabcd_ef01).unwrap();
        assert_eq!(ram.load(0x21000,MemWidth::Dword).unwrap(),u32::MAX);
        assert_eq!(ram.load(0x20000,MemWidth::Dword).unwrap(),0x00c9_0f9e);

        // Boundary at 3 GiB PCI MMIO window and strict physical DMA reads.
        ram.set_paging(None);
        assert_eq!(ram.load(0xbfff_fffc,MemWidth::Dword).unwrap(),u32::MAX);
        assert!(ram.load(0xc000_0000,MemWidth::Byte).is_err());
        assert!(ram.load_physical_byte(0x10000).is_err());
    }

    #[test]
    fn physical_byte_reads_bypass_paging_without_changing_cached_translation(){
        let mut ram=Ram::new(0x10000);
        ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
        ram.store(0x200c,MemWidth::Dword,0x5007).unwrap();
        ram.store(0x3000,MemWidth::Byte,0x12).unwrap();
        ram.store(0x4000,MemWidth::Byte,0x34).unwrap();
        ram.store(0x5000,MemWidth::Byte,0x56).unwrap();
        let paging=Some(Paging{directory:0x1000,user:true,wp:true});
        ram.set_paging(paging);
        assert_eq!(ram.load(0x3000,MemWidth::Byte).unwrap(),0x56);
        assert!(ram.tlb_contains(0x3000));
        assert_eq!(ram.load_physical_byte(0x3000).unwrap(),0x12);
        // No PTE for 4000h, but the bus master can still read its physical RAM.
        assert_eq!(ram.load_physical_byte(0x4000).unwrap(),0x34);
        assert_eq!(ram.load_physical_byte(0x200c).unwrap()&0x20,0x20);
        assert_eq!(ram.paging.get(),paging);
        assert!(ram.tlb_contains(0x3000));
        assert_eq!(ram.load(0x3000,MemWidth::Byte).unwrap(),0x56);
        assert!(ram.load(0x4000,MemWidth::Byte).unwrap_err().page.is_some());
        assert_eq!(ram.load_physical_byte(0x10000).unwrap_err().page,None);
    }

    #[test]
    fn unchanged_active_paging_settles_marks_and_preserves_tlb() {
        let mut ram = Ram::new(0x10000);
        ram.store(0x1000, MemWidth::Dword, 0x2007).unwrap();
        ram.store(0x200c, MemWidth::Dword, 0x3007).unwrap();
        let paging = Some(Paging { directory: 0x1000, user: false, wp: false });
        ram.set_paging(paging);
        assert_eq!(ram.translate(0x3000, true).unwrap(), 0x3000);
        assert!(ram.has_marks.get());
        let epoch = ram.micro_tlb.epoch.get();
        ram.set_paging(paging);
        assert!(!ram.has_marks.get());
        assert_eq!(ram.micro_tlb.epoch.get(), epoch);
        ram.host_access();
        assert_eq!(ram.load(0x1000, MemWidth::Dword).unwrap() & 0x20, 0x20);
        assert_eq!(ram.load(0x200c, MemWidth::Dword).unwrap() & 0x60, 0x60);
        ram.set_paging(None);
        assert_ne!(ram.micro_tlb.epoch.get(), epoch);
    }

    #[test]
    fn code_unchanged_sync_and_stamp_intact_and_same_page_readonly_boundary() {
        let mut ram = Ram::new(0x1_0000);
        ram.store(0x1000, MemWidth::Dword, 0x2027).unwrap();
        ram.store(0x2000 + 3 * 4, MemWidth::Dword, 0x3027).unwrap();
        ram.store(0x2000 + 4 * 4, MemWidth::Dword, 0x4027).unwrap();
        // Watch a non-paged code line, then trigger an epoch bump via set_paging.
        let unpaged = ram.watch_code(0x5000, 4).unwrap();
        ram.set_paging(Some(Paging { directory: 0x1000, user: false, wp: false }));
        let mut paged = ram.watch_code(0x3000, 4).unwrap();
        assert!(ram.stamp_intact(unpaged));
        assert!(ram.stamp_intact(paged));

        // Bumping CR3 invalidates paged stamp_intact until code_unchanged_sync verifies and refreshes epoch.
        ram.set_paging(Some(Paging { directory: 0x1800, user: false, wp: false }));
        ram.set_paging(Some(Paging { directory: 0x1000, user: false, wp: false }));
        assert!(!ram.stamp_intact(paged));
        assert!(ram.code_unchanged_sync(&mut paged, 0x3000, 4));
        assert!(ram.stamp_intact(paged));

        // Same-line code store invalidates stamp_intact immediately.
        ram.store(0x3008, MemWidth::Byte, 0x90).unwrap();
        assert!(!ram.stamp_intact(paged));

        // Protecting a single interior byte inside a 4-byte dword span still causes check_write to fail.
        ram.protect(0x4002, 1).unwrap();
        let err = ram.check_write(0x4000, MemWidth::Dword).unwrap_err();
        assert!(err.write);
        assert!(ram.check_write(0x4004, MemWidth::Dword).is_ok());
    }
}
#[cfg(test)]
mod planar_bulk_tests {
    use super::*;
    use crate::vga_planar::{Planar, WINDOW};
    fn fixture()->Ram{
        let mut r=Ram::new(0x100000);
        let mut v=Planar::new();
        for n in 0..4{
            for i in 0..8192{v.poke(n,i,(i*7+n*53) as u8);}
        }
        v.read(51);
        r.set_planar(Some(v));
        r
    }
    #[test]
    fn planar_blit_matches_each_byte_and_final_latches(){
        for mask in [0,1,5,10,15]{
            let mut r=fixture();
            let v=r.planar_mut().unwrap();
            v.gc[5]=9;v.seq[2]=mask;
            let mut reference=v.clone();
            for (src,dst) in [(7,500),(540,503),(100,100)]{
                for i in 0..160{let b=reference.read(src+i);reference.write(dst+i,b);}
                assert_eq!(r.bulk_movs(WINDOW+dst as u32,WINDOW+src as u32,1,160),160);
                assert_eq!(r.planar().unwrap(),&reference);
            }
            assert_eq!(r.bulk_movs(WINDOW+1,WINDOW,1,100),0);
            assert_eq!(r.bulk_movs(WINDOW+512,WINDOW,2,100),0);
            assert_eq!(r.bulk_movs(WINDOW+512,0x500,1,100),0);
            assert_eq!(r.planar().unwrap(),&reference);
        }
    }
    #[test]
    fn planar_fill_matches_masked_logical_modes_and_respects_page_end(){
        for mode in 0..4{
            let mut r=fixture();
            let v=r.planar_mut().unwrap();
            v.gc[5]=mode;v.gc[0]=5;v.gc[1]=7;v.gc[3]=0x1b;v.gc[8]=0x56;v.seq[2]=13;
            let mut reference=v.clone();
            for i in 3950..4096{reference.write(i,0x7d);}
            assert_eq!(r.bulk_stos(WINDOW+3950,1,0x7d,500),146);
            assert_eq!(r.planar().unwrap(),&reference);
            r.start_planar_trace(vec![],(0,1));
            assert_eq!(r.bulk_stos(WINDOW,1,0,100),0);
            r.stop_planar_trace();
            r.planar_mut().unwrap().seq[4]|=8;
            assert_eq!(r.bulk_stos(WINDOW,1,0,100),0);
        }
    }
    #[test]
    fn paged_planar_aliases_protection_and_banked_lfb(){
        let mut r=fixture();
        r.planar_mut().unwrap().gc[5]=1;
        r.store(0x1000,MemWidth::Dword,0x2003).unwrap();
        r.store(0x2080,MemWidth::Dword,WINDOW|3).unwrap();
        r.store(0x2084,MemWidth::Dword,(WINDOW+4096)|3).unwrap();
        r.store(0x2088,MemWidth::Dword,0x8003).unwrap();
        r.set_paging(Some(Paging{directory:0x1000,user:false,wp:true}));
        assert_eq!(r.bulk_movs(0x21000,0x20003,1,80),80);
        for n in 0..4{
            let plane=r.planar().unwrap().plane(n);
            assert_eq!(&plane[4096..4176],&plane[3..83]);
        }
        assert_eq!(r.bulk_stos(0x22000,4,0xaabbccdd,4),4);
        assert_eq!(r.load(0x2200c,MemWidth::Dword).unwrap(),0xaabbccdd);
        assert_eq!(r.bulk_movs(0x23000,0x20000,1,80),0);
        r.set_paging(None);
        r.protect(WINDOW+4096+30,1).unwrap();
        assert_eq!(r.bulk_movs(WINDOW+4096,WINDOW,1,80),0);
        assert_eq!(r.bulk_stos(WINDOW+4096,1,0,80),0);
        r.set_planar(None);
        r.set_svga(Some(Default::default()));
        let base=super::super::svga_vram::LFB_BASE;
        assert_eq!(r.bulk_stos(base,4,0x12345678,32),32);
        assert_eq!(r.bulk_movs(base+256,base,4,32),32);
        assert_eq!(r.load(WINDOW+256,MemWidth::Dword).unwrap(),0x12345678);
    }
    #[test]
    fn banked_window_never_falls_through_to_ram(){
        let mut r=Ram::new(0x100000);
        r.set_svga(Some(Default::default()));
        assert_eq!(r.bulk_stos(WINDOW,1,1,128),0);
        assert_eq!(r.bulk_movs(4096,WINDOW,1,128),0);
        assert_eq!(r.bulk_movs(WINDOW,4096,1,128),0);
        assert_eq!(r.bulk_stos(4096,1,0x58,128),128);
        assert_eq!(r.bulk_movs(8192,4096,1,128),128);
        assert_eq!(r.load(8192,MemWidth::Byte).unwrap(),0x58);
    }
    #[test]
    #[ignore="manual release microbenchmark"]
    fn planar_blit_timing(){
        let mut r=fixture();
        r.planar_mut().unwrap().gc[5]=1;
        for bulk in [false,true]{
            let start=std::time::Instant::now();
            for i in 0..50000 {
                let src=WINDOW+(i%32)*80;
                if bulk{assert_eq!(r.bulk_movs(WINDOW+4096,src,1,80),80);}
                else{for j in 0..80{
                    let b=r.load(src+j,MemWidth::Byte).unwrap();
                    r.store(WINDOW+4096+j,MemWidth::Byte,b).unwrap();
                }}
                std::hint::black_box(&r);
            }
            eprintln!("50k VGA scanlines, bulk={bulk}: {:?}",start.elapsed());
        }
    }
    #[test]
    fn mmio_device_preserves_access_width_and_unmaps_cleanly(){
        struct LogDev{
            reads:Vec<(u32,u8)>,
            writes:Vec<(u32,u8,u32,u8)>,
        }
        impl MmioDevice for LogDev{
            fn mmio_read(&mut self,offset:u32,width:u8)->u32{
                self.reads.push((offset,width));
                match width{1=>0xab,2=>0xcdef,_=>0x1234_5678}
            }
            fn mmio_write(&mut self,offset:u32,width:u8,value:u32,phys_ram:&[u8]){
                self.writes.push((offset,width,value,phys_ram[0]));
            }
        }
        let dev=std::sync::Arc::new(std::sync::Mutex::new(LogDev{reads:Vec::new(),writes:Vec::new()}));
        let mut ram=Ram::new(0x10000);
        ram.store(0,MemWidth::Byte,0x7e).unwrap();
        let base=0xfeb0_0000u32;
        let mmio_dev:std::sync::Arc<std::sync::Mutex<dyn MmioDevice + Send>>=dev.clone();
        ram.map_mmio(Some((base,0x100,mmio_dev)));
        // Unpaged byte/word/dword preserve exact width and expose phys_ram.
        assert_eq!(ram.load(base+0x00,MemWidth::Byte).unwrap(),0xab);
        assert_eq!(ram.load(base+0x3e,MemWidth::Word).unwrap(),0xcdef);
        assert_eq!(ram.load(base+0x10,MemWidth::Dword).unwrap(),0x1234_5678);
        ram.store(base+0x37,MemWidth::Byte,0x0c).unwrap();
        ram.store(base+0x3e,MemWidth::Word,0x0005).unwrap();
        ram.store(base+0x10,MemWidth::Dword,0x0000_003c).unwrap();
        assert!(ram.load(base+0xff,MemWidth::Word).is_err());
        assert!(ram.store(base+0x100,MemWidth::Byte,0).is_err());
        // Paged same-page fast path preserves exact width.
        ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
        ram.store(0x200c,MemWidth::Dword,base|0x07).unwrap();
        ram.set_paging(Some(Paging{directory:0x1000,user:true,wp:true}));
        assert_eq!(ram.load(0x303e,MemWidth::Word).unwrap(),0xcdef);
        ram.store(0x3010,MemWidth::Dword,0xdead_beef).unwrap();
        ram.set_paging(None);
        {
            let d=dev.lock().unwrap();
            assert_eq!(d.reads,[(0x00,1),(0x3e,2),(0x10,4),(0x3e,2)]);
            assert_eq!(d.writes,[(0x37,1,0x0c,0x7e),(0x3e,2,0x0005,0x7e),(0x10,4,0x3c,0x7e),(0x10,4,0xdead_beef,0x7e)]);
        }
        // Unmapping restores bus faults.
        ram.map_mmio(None);
        assert!(ram.load(base,MemWidth::Byte).is_err());
        assert!(ram.store(base,MemWidth::Byte,0).is_err());
    }
    #[test]
    fn shadow_upload_skips_equal_rows_and_detects_last_pixel(){
        let mut ram=Ram::new(0x10_0000);
        ram.set_svga(Some(super::super::svga_vram::SvgaVram::new()));
        let lfb=super::super::svga_vram::LFB_BASE;
        let _=ram.svga().unwrap().take_dirty_range();
        ram.store(0x2000,MemWidth::Dword,123).unwrap();
        assert_eq!(ram.bulk_movs(lfb,0x2000,4,1024),1024);
        assert_eq!(ram.svga().unwrap().take_dirty_range(),Some((0,4096)));
        let generation=ram.video_generation();
        assert_eq!(ram.bulk_movs(lfb,0x2000,4,1024),1024);
        assert_eq!(ram.video_generation(),generation);
        assert_eq!(ram.svga().unwrap().take_dirty_range(),None);
        ram.store(0x2fff,MemWidth::Byte,99).unwrap();
        assert_eq!(ram.bulk_movs(lfb,0x2000,4,1024),1024);
        assert_eq!(ram.svga().unwrap().bytes()[4095],99);
        assert!(ram.video_generation()>generation);
        assert_eq!(ram.svga().unwrap().take_dirty_range(),Some((0,4096)));
    }
    #[test]
    fn bulk_lfb_traffic_counts_completed_bytes_only(){
        let mut ram=Ram::new(0x10_0000);
        ram.set_svga(Some(super::super::svga_vram::SvgaVram::new()));
        let lfb=super::super::svga_vram::LFB_BASE;
        let before=ram.clone();
        assert_eq!(ram.bulk_movs(lfb,0x2000,4,16),16);
        assert_eq!(ram.lfb_traffic().skipped_upload,64);
        assert_eq!(ram,before);
        assert_eq!(ram.bulk_stos(lfb,4,1,16),16);
        assert_eq!(ram.bulk_movs(0x2ff0,lfb,4,16),4);
        assert_eq!(ram.bulk_movs(lfb+128,0x2ff0,4,4),4);
        assert_eq!(ram.bulk_movs(lfb+256,lfb,2,16),16);
        assert_eq!(ram.bulk_movs(lfb+4,lfb,4,16),0);
        assert_eq!(ram.bulk_movs(lfb,lfb,4,16),16);
        let t=ram.lfb_traffic();
        assert_eq!((t.fill,t.readback,t.upload,t.copy,t.skipped_upload),(64,16,16,32,64));
    }
    #[test]
    fn lfb_scroll_forward_only_batches_safe_overlap(){
        let mut ram=Ram::new(0x10_0000);
        ram.set_svga(Some(super::super::svga_vram::SvgaVram::new()));
        let lfb=super::super::svga_vram::LFB_BASE;
        for i in 0..128u32{ram.store(lfb+i,MemWidth::Byte,i).unwrap();}
        let _=ram.svga().unwrap().take_dirty_range();
        assert_eq!(ram.bulk_movs(lfb,lfb+16,4,24),24);
        assert_eq!(&ram.svga().unwrap().bytes()[..96],&(16..112u8).collect::<Vec<_>>()[..]);
        assert_eq!(ram.svga().unwrap().take_dirty_range(),Some((0,96)));
        assert_eq!(ram.bulk_movs(lfb+16,lfb,4,24),0);
        assert_eq!(ram.bulk_movs(lfb,lfb,4,24),24);
        assert_eq!(ram.svga().unwrap().take_dirty_range(),None);
    }
    #[test]
    fn video_generation_tracks_vram_only_and_ignores_eq(){
        let mut ram=Ram::new(0x10_0000);
        ram.set_svga(Some(super::super::svga_vram::SvgaVram::new()));
        let base_ram=ram.clone();
        let g0=ram.video_generation();
        // Ordinary RAM write outside A0000h..BFFFFh must not bump video_gen.
        ram.store(0x2000,MemWidth::Dword,0x1234_5678).unwrap();
        assert_eq!(ram.video_generation(),g0);
        // Video aperture write bumps video_gen.
        ram.store(0xb8000,MemWidth::Word,0x0741).unwrap();
        let g1=ram.video_generation();
        assert!(g1>g0);
        // SVGA LFB write and bulk_stos bump video_gen and record tight dirty ranges.
        let lfb=super::super::svga_vram::LFB_BASE;
        let _=ram.svga().unwrap().take_dirty_range();
        ram.store(lfb+4,MemWidth::Dword,0x00ff_00ff).unwrap();
        let g2=ram.video_generation();
        assert!(g2>g1);
        assert_eq!(ram.svga().unwrap().take_dirty_range(),Some((4,8)));
        assert_eq!(ram.bulk_stos(lfb+16,4,0,8),8);
        let g3=ram.video_generation();
        assert!(g3>g2);
        assert_eq!(ram.svga().unwrap().take_dirty_range(),Some((16,48)));
        assert_eq!(ram.bulk_movs(lfb+64,0x2000,4,4),4);
        assert_eq!(ram.svga().unwrap().take_dirty_range(),Some((64,80)));
        assert_eq!(ram.bulk_movs(lfb+128,lfb+64,4,4),4);
        assert_eq!(ram.svga().unwrap().take_dirty_range(),Some((128,144)));
        // Planar write bumps video_gen.
        ram.set_svga(None);
        ram.set_planar(Some(super::super::vga_planar::Planar::new()));
        let g4=ram.video_generation();
        assert!(g4>g3);
        ram.store(WINDOW,MemWidth::Byte,0xff).unwrap();
        assert!(ram.video_generation()>g4);
        // Equality ignores video_gen so structural comparisons stay unchanged.
        let mut a=Ram::new(0x1000);
        let b=a.clone();
        a.bump_video();
        assert_ne!(a.video_generation(),b.video_generation());
        assert_eq!(a,b);
        assert_ne!(ram,base_ram);
    }
    #[test]
    fn large_tlb_holds_over_256_pages_and_invalidates_cleanly(){
        // 512 distinct 4 KiB pages (2 MiB) plus page directory/table pages.
        let mut ram=Ram::new(0x21_0000);
        let pd=0x1000u32;
        let pt=0x2000u32;
        let pages=512u32;
        ram.store(pd,MemWidth::Dword,pt|0x07).unwrap();
        for p in 0..pages{
            let frame=(0x10000+p*0x1000)|0x07;
            ram.store(pt+p*4,MemWidth::Dword,frame).unwrap();
        }
        ram.set_paging(Some(Paging{directory:pd,user:true,wp:true}));
        for p in 0..pages{
            let lin=p*0x1000;
            assert_eq!(ram.translate(lin,false).unwrap(),0x10000+p*0x1000);
        }
        for p in 0..pages{
            assert!(ram.tlb_contains(p*0x1000),"page {p} evicted early");
        }
        // invlpg drops only the targeted page.
        ram.invlpg(100*0x1000);
        assert!(!ram.tlb_contains(100*0x1000));
        assert!(ram.tlb_contains(99*0x1000));
        assert!(ram.tlb_contains(101*0x1000));
        // Writing to a page-table frame flushes the whole TLB.
        ram.settle();
        ram.physical(|r|r.store(pt+4,MemWidth::Dword,0x10000|0x07).unwrap());
        assert!(!ram.tlb_contains(0));
        assert!(!ram.tlb_contains(99*0x1000));
        // Repopulate and verify CR3 switch flushes the TLB.
        assert_eq!(ram.translate(0,false).unwrap(),0x10000);
        assert!(ram.tlb_contains(0));
        ram.set_paging(Some(Paging{directory:0x3000,user:true,wp:true}));
        assert!(!ram.tlb_contains(0));
    }
}
