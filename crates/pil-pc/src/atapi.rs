//! Secondary IDE master, read-only 2048-byte CD-ROM. SFF-8020i packet PIO.
//! The transfer cursor borrows ISO bytes only during each port access.
use super::{ABRT,BUSY,DRQ,ERR,READY};
use crate::ports::pic::Pair;
use crate::disks::Disk;

#[derive(Clone,Debug,PartialEq,Eq)]
enum Phase { Idle, Packet, Identify, Reply, Disc }

#[derive(Clone,Debug)]
pub(super) struct Cdrom {
    error:u8, features:u8, reason:u8, sector:u8, count:u16, head:u8, control:u8,
    status:u8, sense:(u8,u8), phase:Phase, limit:usize,
    // Device interrupt latch, distinct from the edge latched by the PIC.
    irq_pending:bool,
    // Transient media-change flag (derived from sense key 6 on snapshot restore
    // so PILSTAT1 v1 stays unchanged).
    unit_attention:bool,
    pos:usize, end:usize, phase_end:usize, buf:[u8;512],
}
impl Default for Cdrom {
    fn default()->Self {
        Self{error:1,features:0,reason:1,sector:1,count:0xeb14,head:0xa0,control:0,
            status:0,sense:(0,0),phase:Phase::Idle,limit:0,irq_pending:false,
            unit_attention:false,pos:0,end:0,phase_end:0,buf:[0;512]}
    }
}

impl Cdrom {
    pub(super) fn save_state<W:std::io::Write>(&self,w:&mut pil_cpu::savestate::Writer<W>)->Result<(),String>{
        w.write_u8(self.error)?;w.write_u8(self.features)?;w.write_u8(self.reason)?;
        w.write_u8(self.sector)?;w.write_u16(self.count)?;w.write_u8(self.head)?;
        w.write_u8(self.control)?;w.write_u8(self.status)?;
        w.write_u8(self.sense.0)?;w.write_u8(self.sense.1)?;
        w.write_u8(match self.phase{Phase::Idle=>0,Phase::Packet=>1,Phase::Identify=>2,Phase::Reply=>3,Phase::Disc=>4})?;
        w.write_u64(self.limit as u64)?;w.write_bool(self.irq_pending)?;
        w.write_u64(self.pos as u64)?;w.write_u64(self.end as u64)?;w.write_u64(self.phase_end as u64)?;
        w.write_raw(&self.buf)
    }
    pub(super) fn load_state<R:std::io::Read>(r:&mut pil_cpu::savestate::Reader<R>)->Result<Self,String>{
        let error=r.read_u8()?;let features=r.read_u8()?;let reason=r.read_u8()?;
        let sector=r.read_u8()?;let count=r.read_u16()?;let head=r.read_u8()?;
        let control=r.read_u8()?;let status=r.read_u8()?;
        let sense=(r.read_u8()?,r.read_u8()?);
        let phase=match r.read_u8()?{0=>Phase::Idle,1=>Phase::Packet,2=>Phase::Identify,3=>Phase::Reply,4=>Phase::Disc,v=>return Err(format!("invalid ATAPI phase {v}"))};
        let limit=usize::try_from(r.read_u64()?).map_err(|_|"ATAPI limit overflow")?;
        let irq_pending=r.read_bool()?;
        let pos=usize::try_from(r.read_u64()?).map_err(|_|"ATAPI pos overflow")?;
        let end=usize::try_from(r.read_u64()?).map_err(|_|"ATAPI end overflow")?;
        let phase_end=usize::try_from(r.read_u64()?).map_err(|_|"ATAPI phase_end overflow")?;
        let mut buf=[0u8;512];r.read_raw(&mut buf)?;
        let valid=match phase{
            Phase::Idle=>true,
            Phase::Packet=>pos<12 && pos%2==0,
            Phase::Identify=>pos<phase_end && phase_end==512,
            Phase::Reply|Phase::Disc=>pos<phase_end && phase_end<=end && limit>0
                && (phase==Phase::Disc || end<=buf.len()),
        };
        if !valid{return Err("invalid ATAPI transfer bounds in save-state".into());}
        Ok(Self{error,features,reason,sector,count,head,control,status,sense,phase,limit,irq_pending,unit_attention:sense.0==6,pos,end,phase_end,buf})
    }
    pub(super) fn media_changed(&mut self) {
        if matches!(self.phase,Phase::Disc) {
            self.phase=Phase::Idle; self.pos=0; self.end=0; self.phase_end=0;
            self.status=READY;
        }
        self.sense=(6,0x28);
        self.unit_attention=true;
    }
    pub(super) fn media_ejected(&mut self) {
        if matches!(self.phase,Phase::Disc) {
            self.phase=Phase::Idle; self.pos=0; self.end=0; self.phase_end=0;
            self.status=READY;
        }
        self.sense=(2,0x3a);
        self.unit_attention=false;
    }
    pub(super) fn io(&mut self,port:u16,input:bool,word:bool,value:u16,cd:Option<&mut Disk>,pic:&mut Pair)->u16 {
        let v=value as u8;
        if port==0x376 && !input {
            let was=self.intrq();
            if v&4!=0 { self.status=BUSY; self.phase=Phase::Idle; self.irq_pending=false; }
            else if self.control&4!=0 { *self=Self::default(); }
            self.control=v;
            self.raise_edge(was,pic);
            return 0;
        }
        if port==0x176 && !input {
            let was=self.intrq();
            self.head=v|0xa0;
            self.raise_edge(was,pic);
            return 0;
        }
        if self.head&0x10!=0 { return 0; }
        if port==0x170 {
            if !word { return 0xff; }
            if input { return self.read(cd,pic); }
            if self.phase==Phase::Packet {
                self.buf[self.pos..self.pos+2].copy_from_slice(&value.to_le_bytes());
                self.pos+=2;
                if self.pos==12 { self.packet(cd.as_deref().map(|d|d.data.len()/2048),pic); }
            }
            return 0;
        }
        if input {
            // Main status acknowledges the device; alternate status does not.
            // Neither can withdraw an edge already latched in the 8259A.
            if port==0x177 { self.irq_pending=false; }
            return u16::from(match port {
                0x171=>self.error,0x172=>self.reason,0x173=>self.sector,
                0x174=>self.count as u8,0x175=>(self.count>>8) as u8,
                0x176=>self.head,_=>self.status,
            });
        }
        if self.control&4==0 {
            match port {
                0x171=>self.features=v,0x172=>self.reason=v,0x173=>self.sector=v,
                0x174=>self.count=(self.count&0xff00)|u16::from(v),
                0x175=>self.count=(self.count&255)|u16::from(v)<<8,
                0x177=>self.command(v,pic),_=>{},
            }
        }
        0
    }

    // ATA/ATAPI-6 interrupt pending state: nIEN and drive selection gate
    // INTRQ, not the underlying pending event. An already-high line cannot
    // produce another rising edge until status, reset, or gating lowers it.
    fn intrq(&self)->bool {
        self.irq_pending && self.control&6==0 && self.head&0x10==0
    }

    fn raise_edge(&self,was:bool,pic:&mut Pair) {
        if !was && self.intrq() { pic.raise_slave(7); }
    }

    fn irq(&mut self,pic:&mut Pair) {
        let was=self.intrq();
        self.irq_pending=true;
        self.raise_edge(was,pic);
    }

    fn command(&mut self,op:u8,pic:&mut Pair) {
        // A new command also clears the previous device interrupt.
        self.irq_pending=false;
        self.phase=Phase::Idle;
        self.pos=0;
        self.error=0;
        match op {
            0x08|0x90=>{
                *self=Self{control:self.control,..Self::default()};
                if op==0x90 { self.irq(pic); }
            }
            0xa1=>{
                self.buf.fill(0);
                // Removable CD, 12-byte command, polled packet DRQ.
                self.buf[..2].copy_from_slice(&0x8580u16.to_le_bytes());
                self.buf[20..94].fill(b' ');
                self.buf[20..27].copy_from_slice(b"PIL0002");
                self.buf[46..49].copy_from_slice(b"1.0");
                self.buf[54..70].copy_from_slice(b"PIL ATAPI CD-ROM");
                for pair in self.buf[20..94].chunks_exact_mut(2) { pair.swap(0,1); }
                self.buf[99]=2; // LBA
                self.phase=Phase::Identify;
                self.phase_end=512;
                self.status=READY|DRQ;
                self.irq(pic);
            }
            0xa0 if self.features&3==0 && self.count!=1=>{
                self.limit=if self.count==0 { 65536 } else { usize::from(self.count&!1) };
                self.phase=Phase::Packet;
                self.reason=1;
                self.status=READY|DRQ;
            }
            0xef if self.features==3=>{ self.status=READY; self.irq(pic); }
            _=>{
                if matches!(op,0x20|0x21|0xec) { self.reason=1; self.sector=1; self.count=0xeb14; }
                self.error=ABRT;
                self.status=READY|ERR;
                self.irq(pic);
            }
        }
    }

    fn finish(&mut self,pic:&mut Pair) {
        self.phase=Phase::Idle;
        self.reason=3;
        self.status=if self.error==0 { READY } else { READY|ERR };
        self.irq(pic);
    }

    fn illegal(&mut self,asc:u8,pic:&mut Pair) {
        self.sense=(5,asc);
        self.error=0x50;
        self.finish(pic);
    }

    fn not_ready(&mut self,pic:&mut Pair) {
        self.sense=(2,0x3a);
        self.error=0x20;
        self.finish(pic);
    }

    fn attention(&mut self,pic:&mut Pair) {
        self.unit_attention=false;
        self.sense=(6,0x28);
        self.error=0x60;
        self.finish(pic);
    }

    fn next(&mut self,pic:&mut Pair) {
        if self.pos==self.end { return self.finish(pic); }
        let bytes=(self.end-self.pos).min(self.limit);
        self.phase_end=self.pos+bytes;
        self.count=bytes as u16;
        self.reason=2;
        self.status=READY|DRQ;
        self.irq(pic);
    }

    fn read(&mut self,cd:Option<&mut Disk>,pic:&mut Pair)->u16 {
        let mut cd=cd;
        let bytes=match self.phase {
            Phase::Disc=>{
                let Some(disc)=cd.as_deref() else { self.not_ready(pic); return 0xffff; };
                &disc.data[..]
            },
            Phase::Reply|Phase::Identify=>&self.buf[..],
            _=>return 0xffff,
        };
        if self.phase_end>bytes.len(){
            self.illegal(0x21,pic);
            return 0xffff;
        }
        let lo=bytes[self.pos];
        let hi=if self.pos+1<self.phase_end { bytes[self.pos+1] } else { 0 };
        if self.phase==Phase::Disc {
            if let Some(disc)=cd.as_deref_mut() {
                disc.bytes_read+=(self.phase_end-self.pos).min(2) as u64;
            }
        }
        self.pos=(self.pos+2).min(self.phase_end);
        if self.pos==self.phase_end {
            if self.phase==Phase::Identify { self.phase=Phase::Idle; self.status=READY; }
            else { self.next(pic); }
        }
        u16::from_le_bytes([lo,hi])
    }

    fn packet(&mut self,blocks:Option<usize>,pic:&mut Pair) {
        let c:[u8;12]=self.buf[..12].try_into().unwrap();
        let allocation=usize::from(u16::from_be_bytes([c[7],c[8]]));
        let lba=u32::from_be_bytes([c[2],c[3],c[4],c[5]]) as usize;
        self.buf.fill(0);
        self.pos=0;
        self.phase=Phase::Reply;
        if c[0]!=0x03 && c[0]!=0x12 && self.unit_attention {
            return self.attention(pic);
        }
        let b=&mut self.buf;
        self.end=match c[0] {
            0x00=>{
                if blocks.is_none() { return self.not_ready(pic); }
                0
            }
            0x1e=>0, // PREVENT/ALLOW (fixed media)
            0x1b if c[4]&3!=2=>0, // START STOP without eject
            0x03=>{
                b[0]=0x70; b[2]=self.sense.0; b[7]=10; b[12]=self.sense.1;
                self.sense=(0,0);
                self.unit_attention=false;
                18.min(c[4] as usize)
            }
            0x12 if c[1]&1==0=>{
                b[..5].copy_from_slice(&[5,0x80,0,0x21,31]);
                b[8..36].copy_from_slice(b"PIL     ATAPI CD-ROM    1.0 ");
                36.min(c[4] as usize)
            }
            0x25=>{
                let Some(blocks)=blocks else { return self.not_ready(pic); };
                b[..4].copy_from_slice(&(blocks.saturating_sub(1) as u32).to_be_bytes());
                b[4..8].copy_from_slice(&2048u32.to_be_bytes());
                8
            }
            0x28|0xa8|0xbe=>{
                let Some(blocks)=blocks else { return self.not_ready(pic); };
                let n=match c[0] {
                    0x28=>allocation,
                    0xa8=>u32::from_be_bytes([c[6],c[7],c[8],c[9]]) as usize,
                    _ if c[9]==0x10 && c[10]==0 && matches!(c[1]&0x1c,0|8)=>
                        u32::from_be_bytes([0,c[6],c[7],c[8]]) as usize,
                    _=>return self.illegal(0x24,pic),
                };
                if n==0 { return self.finish(pic); }
                if lba>=blocks || n>blocks-lba { return self.illegal(0x21,pic); }
                self.phase=Phase::Disc;
                self.pos=lba*2048;
                (lba+n)*2048
            }
            0x2b=>{
                let Some(blocks)=blocks else { return self.not_ready(pic); };
                if lba>=blocks { return self.illegal(0x21,pic); }
                0 // SEEK
            }
            0x43=>{
                let Some(blocks)=blocks else { return self.not_ready(pic); };
                // One data track, one session and a lead-out at the end of the ISO.
                let format=if c[2]&15==0 { c[9]>>6 } else { c[2]&15 };
                if format>1 || !matches!(c[6],0|1|0xaa) { return self.illegal(0x24,pic); }
                b[2]=1; b[3]=1;
                let mut end=4;
                for (track,addr) in [(1,0),(0xaa,blocks)] {
                    if (track==1 && c[6]==0xaa && format==0) || (track==0xaa && format==1) { continue; }
                    b[end+1]=0x14; b[end+2]=track;
                    if c[1]&2!=0 {
                        let f=addr+150;
                        b[end+5]=(f/4500) as u8; b[end+6]=(f/75%60) as u8; b[end+7]=(f%75) as u8;
                    } else { b[end+4..end+8].copy_from_slice(&(addr as u32).to_be_bytes()); }
                    end+=8;
                }
                b[1]=(end-2) as u8;
                end.min(allocation)
            }
            0x5a if matches!(c[2]&63,0x2a|0x3f)=>{
                b[1]=26; b[2]=1; b[3]=0x80;
                b[8]=0x2a; b[9]=18;
                b[16..18].copy_from_slice(&706u16.to_be_bytes());
                b[22..24].copy_from_slice(&706u16.to_be_bytes());
                28.min(allocation)
            }
            _=>return self.illegal(0x20,pic),
        };
        self.next(pic);
    }

    pub(super) fn diagnostic(&self)->(u8,u8,u8,u8,u8,bool,&'static str) {
        let phase=match self.phase {
            Phase::Idle=>"idle",
            Phase::Packet=>"packet",
            Phase::Identify=>"identify",
            Phase::Reply=>"reply",
            Phase::Disc=>"disc",
        };
        (self.status,self.error,self.reason,self.control,self.head,self.irq_pending,phase)
    }
}
