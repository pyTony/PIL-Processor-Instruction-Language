//! The AT hard-disk controller (WD1003 / ATA task file) at 1F0h-1F7h and
//! 3F6h with IRQ14, for an operating system that drives the disk itself
//! (Dine's DOS uses its own drives; a booted loader uses INT 13h). Only a
//! booted machine with a fixed disk has it; elsewhere the ports stay an
//! open bus. The master on the primary channel is BIOS drive 80h's image
//! (`bios_disk`), the slave drive 81h's when there is one. Both drives
//! take every task-file write, as on the cable; the drive bit (bit 4 of
//! the drive/head register) says which one answers reads and commands.
//! An absent slave reads 0 and ignores commands.
//!
//! Commands complete at once: data is ready (DRQ) and IRQ14 raised as soon
//! as the command byte is written. Commands follow ATA-1 (X3.221-1994):
//! recalibrate (1xh), read sectors (20h-23h), write sectors (30h-33h),
//! read verify (40h, 41h), seek (7xh), execute diagnostics (90h),
//! initialize drive parameters (91h), identify drive (ECh), and the power
//! and set-features commands (E0h-E6h, EFh) with no effect. Others are
//! aborted (status ERR, error ABRT). CHS addresses use the geometry set by
//! 91h (else the image's); bit 6 of the drive/head register selects LBA.
use super::*;
#[path="atapi.rs"]
mod atapi;

const BUSY:u8=0x80;const READY:u8=0x40;const SEEK:u8=0x10;const DRQ:u8=0x08;const ERR:u8=0x01;
/// Error register bits: ID not found, command aborted.
const IDNF:u8=0x10;const ABRT:u8=0x04;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Transfer{None,Read{left:u32},Write{left:u32},Identify}

#[derive(Clone,Debug)]
pub struct Ata{
    activity:[CommandActivity;2],
    secondary:Option<Box<atapi::Cdrom>>,
    error:u8,count:u8,sector:u8,cylinder:u16,head:u8,status:u8,control:u8,
    buffer:Box<[u8;512]>,at:usize,transfer:Transfer,
    /// Heads and sectors per track from INITIALIZE DRIVE PARAMETERS, per
    /// drive (master, slave).
    geometry:[Option<(u32,u32)>;2],
}
impl Default for Ata{
    fn default()->Self{Self{activity:Default::default(),secondary:None,error:1,count:1,sector:1,cylinder:0,head:0,status:READY|SEEK,control:0,buffer:Box::new([0;512]),at:0,transfer:Transfer::None,geometry:[None;2]}}
}

/// Counts direct task-file commands independently of BIOS disk transfers.
#[derive(Clone,Copy,Debug,Default)]
pub struct CommandActivity{
    pub commands:u64,pub identifies:u64,pub reads:u64,pub writes:u64,
    pub failures:u64,pub last_command:Option<u8>,pub last_failure:Option<(u8,u8)>,
}
impl Ata{
    pub(crate) fn save_state<W:std::io::Write>(&self,w:&mut pil_cpu::savestate::Writer<W>)->Result<(),String>{
        for a in &self.activity{
            w.write_u64(a.commands)?;w.write_u64(a.identifies)?;w.write_u64(a.reads)?;w.write_u64(a.writes)?;
            w.write_u64(a.failures)?;w.write_opt_u8(a.last_command)?;
            match a.last_failure{None=>w.write_bool(false)?,Some((x,y))=>{w.write_bool(true)?;w.write_u8(x)?;w.write_u8(y)?;}}
        }
        match &self.secondary{None=>w.write_bool(false)?,Some(cd)=>{w.write_bool(true)?;cd.save_state(w)?;}}
        w.write_u8(self.error)?;w.write_u8(self.count)?;w.write_u8(self.sector)?;
        w.write_u16(self.cylinder)?;w.write_u8(self.head)?;w.write_u8(self.status)?;w.write_u8(self.control)?;
        w.write_raw(self.buffer.as_ref())?;
        w.write_u64(self.at as u64)?;
        match self.transfer{
            Transfer::None=>w.write_u8(0)?,
            Transfer::Read{left}=>{w.write_u8(1)?;w.write_u32(left)?;},
            Transfer::Write{left}=>{w.write_u8(2)?;w.write_u32(left)?;},
            Transfer::Identify=>w.write_u8(3)?,
        }
        for g in &self.geometry{
            match g{None=>w.write_bool(false)?,Some((h,s))=>{w.write_bool(true)?;w.write_u32(*h)?;w.write_u32(*s)?;}}
        }
        Ok(())
    }
    pub(crate) fn load_state<R:std::io::Read>(r:&mut pil_cpu::savestate::Reader<R>)->Result<Self,String>{
        let mut activity=[CommandActivity::default();2];
        for a in &mut activity{
            a.commands=r.read_u64()?;a.identifies=r.read_u64()?;a.reads=r.read_u64()?;a.writes=r.read_u64()?;
            a.failures=r.read_u64()?;a.last_command=r.read_opt_u8()?;
            a.last_failure=if r.read_bool()?{Some((r.read_u8()?,r.read_u8()?))}else{None};
        }
        let secondary=if r.read_bool()?{Some(Box::new(atapi::Cdrom::load_state(r)?))}else{None};
        let error=r.read_u8()?;let count=r.read_u8()?;let sector=r.read_u8()?;
        let cylinder=r.read_u16()?;let head=r.read_u8()?;let status=r.read_u8()?;let control=r.read_u8()?;
        let mut buffer=Box::new([0u8;512]);r.read_raw(buffer.as_mut())?;
        let at=usize::try_from(r.read_u64()?).map_err(|_|"ATA buffer index overflow")?;
        if at>512 || at%2!=0 || (at==512 && status&DRQ!=0){return Err("ATA buffer index out of range in save-state".into());}
        let transfer=match r.read_u8()?{
            0=>Transfer::None,1=>Transfer::Read{left:r.read_u32()?},
            2=>Transfer::Write{left:r.read_u32()?},3=>Transfer::Identify,
            v=>return Err(format!("invalid ATA transfer tag {v}")),
        };
        let mut geometry=[None;2];
        for g in &mut geometry{
            *g=if r.read_bool()?{Some((r.read_u32()?,r.read_u32()?))}else{None};
        }
        Ok(Self{activity,secondary,error,count,sector,cylinder,head,status,control,buffer,at,transfer,geometry})
    }
    pub fn task_file_idle(&self)->bool{self.status&(BUSY|DRQ)==0}
    /// Can firmware program a BIOS CHS address without interrupting a
    /// transfer or using a different drive geometry?
    pub fn accepts_chs(&self,unit:usize,heads:u32,sectors:u32)->bool{
        self.task_file_idle() && heads<=16
            && self.geometry.get(unit).is_some_and(|g|g.is_none_or(|v|v==(heads,sectors)))
    }

    pub fn activity(&self)->&[CommandActivity;2]{&self.activity}

    pub fn enable_secondary(&mut self){
        self.secondary.get_or_insert_with(Default::default);
    }
    pub fn has_secondary(&self)->bool{self.secondary.is_some()}
    pub fn notify_cdrom_changed(&mut self){
        self.secondary.get_or_insert_with(Default::default).media_changed();
    }
    pub fn notify_cdrom_ejected(&mut self){
        if let Some(cd)=&mut self.secondary{cd.media_ejected();}
    }

    /// Port I/O for the controller; None for other ports or without a disk.
    /// `word` is a 16-bit access, valid at the data port only.
    pub fn io<F>(p:&mut Machine<F>,port:u16,input:bool,word:bool,value:u16)->Result<Option<u16>,String>{
        if matches!(port,0x170..=0x177|0x376){
            if p.disks.cdrom.is_none() && p.ata.secondary.is_none(){return Ok(None);}
            let drive=p.ata.secondary.get_or_insert_with(Default::default);
            return Ok(Some(drive.io(port,input,word,value,p.disks.cdrom.as_mut(),&mut p.speaker.pic)));
        }
        if p.disks.fixed().is_none()||!matches!(port,0x1f0..=0x1f7|0x3f6){return Ok(None);}
        if word!=(port==0x1f0){return Err(format!("{} ATA access to port {port:03X}h is not modelled",if word{"word"}else{"byte"}));}
        // An absent slave's registers read 0 and it ignores commands.
        let slave=p.ata.head&0x10!=0&&p.disks.fixed_unit(1).is_none();
        Ok(Some(match(port,input){
            (0x1f0,true)=>data_in(p)?,
            (0x1f0,false)=>{data_out(p,value)?;0},
            (0x1f1,true)=>if slave{0}else{u16::from(p.ata.error)},
            (0x1f2,true)=>u16::from(p.ata.count),
            (0x1f3,true)=>u16::from(p.ata.sector),
            (0x1f4,true)=>u16::from(p.ata.cylinder as u8),
            (0x1f5,true)=>p.ata.cylinder>>8,
            (0x1f6,true)=>u16::from(p.ata.head|0xa0),
            // Reading the status register clears INTRQ; the 8259A has
            // latched its edge already.
            (0x1f7|0x3f6,true)=>if slave{0}else{u16::from(p.ata.status)},
            (0x1f1,false)=>0, // features / write precompensation
            (0x1f2,false)=>{p.ata.count=value as u8;0},
            (0x1f3,false)=>{p.ata.sector=value as u8;0},
            (0x1f4,false)=>{p.ata.cylinder=p.ata.cylinder&0xff00|value&0xff;0},
            (0x1f5,false)=>{p.ata.cylinder=p.ata.cylinder&0x00ff|(value&0xff)<<8;0},
            (0x1f6,false)=>{p.ata.head=value as u8;0},
            (0x1f7,false)=>{if !slave{command(p,value as u8)?;}0},
            (0x3f6,false)=>{control(&mut p.ata,value as u8);0},
            _=>unreachable!(),
        }))
    }
    pub fn diagnostic(&self)->((u8,u8,u8,u8,&'static str),Option<(u8,u8,u8,u8,u8,bool,&'static str)>){
        let transfer=match self.transfer{
            Transfer::None=>"none",
            Transfer::Read{..}=>"read",
            Transfer::Write{..}=>"write",
            Transfer::Identify=>"identify",
        };
        ((self.status,self.error,self.control,self.head,transfer),self.secondary.as_deref().map(atapi::Cdrom::diagnostic))
    }
}

/// Device control: bit 2 holds the controller in reset (SRST), bit 1 masks
/// INTRQ (nIEN). Leaving reset ends any command and reports diagnostics
/// passed (error 01h) with the task file at its reset values.
fn control(a:&mut Ata,value:u8){
    let was=a.control;a.control=value;
    if value&4!=0{a.status=BUSY;a.transfer=Transfer::None;}
    else if was&4!=0{
        *a=Ata{activity:a.activity,control:value,geometry:a.geometry,secondary:a.secondary.take(),..Ata::default()};
    }
}

fn interrupt<F>(p:&mut Machine<F>){if p.ata.control&2==0{p.speaker.pic.raise_slave(6);}}

/// Total addressable LBA28 sectors for a fixed disk. Disks larger than the
/// 16383*16*63 CHS ceiling expose their full LBA28 sector count (up to 128 GiB).
fn total_sectors(d:&crate::disks::Disk)->u32{
    let chs=d.cylinders*d.heads*d.sectors;
    if d.cylinders==16383&&d.total()>chs{d.total().min(0x0fff_ffff)}else{chs}
}
/// The selected drive: 0 master, 1 slave.
fn unit<F>(p:&Machine<F>)->u8{p.ata.head>>4&1}
/// Heads and sectors per track for CHS addresses, and the image's sectors,
/// of the selected drive.
fn layout<F>(p:&Machine<F>)->(u32,u32,u32){
    let Some(d)=p.disks.fixed_unit(unit(p)) else{return (1,1,0);};
    let (_,h,s)=d.geometry();
    let (heads,sectors)=p.ata.geometry[usize::from(unit(p))].unwrap_or((h,s));
    (heads,sectors,total_sectors(d))
}
/// The sector the task file addresses, if the disk has it.
fn target<F>(p:&Machine<F>)->Option<u32>{
    let a=&p.ata;let(heads,sectors,total)=layout(p);
    let lba=if a.head&0x40!=0{u32::from(a.head&0x0f)<<24|u32::from(a.cylinder)<<8|u32::from(a.sector)}else{
        let(h,s)=(u32::from(a.head&0x0f),u32::from(a.sector));
        if h>=heads||s==0||s>sectors{return None;}
        (u32::from(a.cylinder)*heads+h)*sectors+s-1
    };
    (lba<total).then_some(lba)
}
/// Move the task file on to the next sector.
fn advance<F>(p:&mut Machine<F>){
    let(heads,sectors,_)=layout(p);let a=&mut p.ata;
    a.count=a.count.wrapping_sub(1);
    if a.head&0x40!=0{
        let lba=(u32::from(a.head&0x0f)<<24|u32::from(a.cylinder)<<8|u32::from(a.sector))+1;
        a.sector=lba as u8;a.cylinder=(lba>>8) as u16;a.head=a.head&0xf0|(lba>>24&0x0f) as u8;
    }else if u32::from(a.sector)<sectors{a.sector+=1;}
    else{
        a.sector=1;
        if u32::from(a.head&0x0f)+1<heads{a.head+=1;}else{a.head&=0xf0;a.cylinder=a.cylinder.wrapping_add(1);}
    }
}
fn fail<F>(p:&mut Machine<F>,error:u8){
    let drive=usize::from(unit(p));
    let stats=&mut p.ata.activity[drive];
    stats.failures+=1;
    stats.last_failure=stats.last_command.map(|cmd|(cmd,error));
    p.ata.error=error;p.ata.status=READY|SEEK|ERR;p.ata.transfer=Transfer::None;interrupt(p);}
fn done<F>(p:&mut Machine<F>){p.ata.status=READY|SEEK;p.ata.transfer=Transfer::None;interrupt(p);}
/// Load the addressed sector for the host to read, and announce it.
fn load_sector<F>(p:&mut Machine<F>,left:u32)->Result<(),String>{
    let Some(lba)=target(p)else{fail(p,IDNF);return Ok(())};
    // `target` keeps LBAs inside the whole cylinders the image holds.
    let drive=0x80|unit(p);
    let disk=p.disks.get_mut(drive).ok_or("no disk in the drive")?;
    disk.read_ata_sector(lba,&mut p.ata.buffer)?;
    disk.bytes_read+=512;
    p.ata.at=0;
    p.ata.transfer=Transfer::Read{left};p.ata.status=READY|SEEK|DRQ;interrupt(p);Ok(())
}

fn command<F>(p:&mut Machine<F>,cmd:u8)->Result<(),String>{
    if p.ata.control&4!=0{return Ok(());}
    let drive=usize::from(unit(p));
    let stats=&mut p.ata.activity[drive];
    stats.commands+=1;
    stats.last_command=Some(cmd);
    match cmd{
        0xec=>stats.identifies+=1,
        0x20..=0x23=>stats.reads+=1,
        0x30..=0x33=>stats.writes+=1,
        _=>{},
    }
    p.ata.error=0;
    let count=if p.ata.count==0{256}else{u32::from(p.ata.count)};
    match cmd{
        0x10..=0x1f=>{p.ata.cylinder=0;done(p);},
        0x20..=0x23=>load_sector(p,count)?,
        0x30..=0x33=>{
            if target(p).is_none(){fail(p,IDNF);return Ok(());}
            // The host writes the first sector without waiting for IRQ14.
            p.ata.at=0;p.ata.transfer=Transfer::Write{left:count};p.ata.status=READY|SEEK|DRQ;
        },
        0x40|0x41|0x70..=0x7f=>if target(p).is_some(){done(p)}else{fail(p,IDNF)},
        0x90=>{p.ata.error=1;done(p);},
        0x91=>{p.ata.geometry[usize::from(unit(p))]=Some((u32::from(p.ata.head&0x0f)+1,u32::from(p.ata.count)));done(p);},
        0xec=>{
            identify(p);p.ata.at=0;p.ata.transfer=Transfer::Identify;p.ata.status=READY|SEEK|DRQ;interrupt(p);
        },
        0xe0..=0xe6|0xef=>done(p),
        _=>fail(p,ABRT),
    }
    Ok(())
}

fn data_in<F>(p:&mut Machine<F>)->Result<u16,String>{
    if p.ata.status&DRQ==0||!matches!(p.ata.transfer,Transfer::Read{..}|Transfer::Identify){return Ok(0xffff);}
    let a=&mut p.ata;let v=u16::from_le_bytes([a.buffer[a.at],a.buffer[a.at+1]]);a.at+=2;
    if a.at==512{
        match a.transfer{
            Transfer::Read{left} if left>1=>{advance(p);load_sector(p,left-1)?;},
            Transfer::Read{..}=>{p.ata.status=READY|SEEK;p.ata.transfer=Transfer::None;p.ata.count=p.ata.count.wrapping_sub(1);},
            _=>{p.ata.status=READY|SEEK;p.ata.transfer=Transfer::None;},
        }
    }
    Ok(v)
}

fn data_out<F>(p:&mut Machine<F>,value:u16)->Result<(),String>{
    let Transfer::Write{left}=p.ata.transfer else{return Ok(())};
    if p.ata.status&DRQ==0{return Ok(());}
    let a=&mut p.ata;a.buffer[a.at..a.at+2].copy_from_slice(&value.to_le_bytes());a.at+=2;
    if a.at<512{return Ok(());}
    let Some(lba)=target(p)else{fail(p,IDNF);return Ok(())};
    let data=*p.ata.buffer;
    p.disks.write_sector(0x80|unit(p),lba,&data)?;
    if left>1{
        advance(p);
        if target(p).is_none(){fail(p,IDNF);return Ok(());}
        p.ata.at=0;p.ata.transfer=Transfer::Write{left:left-1};p.ata.status=READY|SEEK|DRQ;interrupt(p);
    }else{p.ata.count=p.ata.count.wrapping_sub(1);done(p);}
    Ok(())
}

/// IDENTIFY DRIVE data (ATA-1 word layout): fixed drive, the image's
/// geometry, serial, firmware and model strings (byte pairs swapped), LBA
/// supported, no READ/WRITE MULTIPLE, current geometry and capacity.
fn identify<F>(p:&mut Machine<F>){
    let (c,h,s,total)=p.disks.fixed_unit(unit(p)).map_or((0,1,1,0),|d|{
        let (c,h,s)=d.geometry();
        (c,h,s,total_sectors(d))
    });
    let (ch,cs)=p.ata.geometry[usize::from(unit(p))].unwrap_or((h,s));
    let mut w=[0u16;256];
    w[0]=0x0040;w[1]=c as u16;w[3]=h as u16;w[4]=(512*s) as u16;w[5]=512;w[6]=s as u16;
    let text=|w:&mut [u16;256],at:usize,len:usize,t:&str|{
        let b:Vec<u8>=t.bytes().chain(std::iter::repeat(b' ')).take(len*2).collect();
        for i in 0..len{w[at+i]=u16::from(b[2*i])<<8|u16::from(b[2*i+1]);}
    };
    text(&mut w,10,10,"PIL0001");text(&mut w,23,4,"1.0");text(&mut w,27,20,"PIL AT FIXED DISK");
    w[20]=3;w[21]=1;w[49]=0x0200;w[51]=0x0200;w[53]=1;
    let current_cyl=if c==16383&&total>c*h*s{(total/(ch*cs).max(1)).min(16383)}else{(total/(ch*cs).max(1)).min(65535)};
    w[54]=current_cyl as u16;w[55]=ch as u16;w[56]=cs as u16;
    let cap=current_cyl*ch*cs;w[57]=cap as u16;w[58]=(cap>>16) as u16;
    w[60]=total as u16;w[61]=(total>>16) as u16;
    for (i,v) in w.iter().enumerate(){p.ata.buffer[2*i..2*i+2].copy_from_slice(&v.to_le_bytes());}
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::disks::Disk;

    #[test]
    fn lba28_identify_and_rw_above_chs_ceiling(){
        let path=std::env::temp_dir().join(format!(
            "pil-ata-lba28-{}-{:?}.vmdk",std::process::id(),std::thread::current().id()));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup{fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
        let _cleanup=Cleanup(path.clone());
        let capacity=16_777_216u64; // 8.00 GiB
        let grain_size=128u64;
        let high_lba=16_600_000u32;
        let mut high_grain=vec![0u8;(grain_size*512) as usize];
        let in_high=((u64::from(high_lba)%grain_size)*512) as usize;
        high_grain[in_high..in_high+4].copy_from_slice(&[0x34,0x12,0x78,0x56]);
        crate::storage::write_synthetic_vmdk(
            &path,capacity,grain_size,512,0,None,&[(u64::from(high_lba)/grain_size,&high_grain)]);
        let mut disks=disks::Disks::default();
        disks.attach(0x80,Disk::open_fixed(&path,true).unwrap()).unwrap();
        let (image,ram)=Image::load(&[0xf4]).unwrap();
        let mut p=Machine{
            dos:(),cpu:Cpu::default(),ram,image,
            selectors:[0;6],timer_ticks:0,timer_tick_adjust:0,
            speaker:ports::Speaker::default(),sb:soundblaster::SoundBlaster::default(),
            clock_offset:None,cmos_index:0,cmos_shutdown:0,rtc:rtc::Rtc::default(),
            com1:None,cache:crate::cache::DecodeCache::default(),rom_mode:false,
            fpu:crate::fpu::Fpu::default(),vga:vga::Vga::default(),blocks:Default::default(),
            history:history::History::default(),services_trace:history::ServiceTrace::default(),
            transitions:history::TransitionRing::default(),disks,booted:true,
            fdc:fdc::Fdc::default(),ata:Ata::default(),halted:false,nic:None,
        };
        let out=|p:&mut Machine<()>,port,val|Ata::io(p,port,false,false,u16::from(val)).unwrap().unwrap();
        let word_in=|p:&mut Machine<()>|Ata::io(p,0x1f0,true,true,0).unwrap().unwrap();
        let word_out=|p:&mut Machine<()>,v|Ata::io(p,0x1f0,false,true,v).unwrap().unwrap();

        // IDENTIFY reports 16383 CHS cylinders and full 16,777,216 LBA28 sectors.
        out(&mut p,0x1f6,0xa0);
        out(&mut p,0x1f7,0xec);
        let words:Vec<u16>=(0..256).map(|_|word_in(&mut p)).collect();
        assert_eq!(words[1],16383);
        let lba_total=u32::from(words[60])|u32::from(words[61])<<16;
        assert_eq!(lba_total,16_777_216);

        // LBA28 read at high_lba (>7.87 GiB).
        out(&mut p,0x1f2,1);
        out(&mut p,0x1f3,high_lba as u8);
        out(&mut p,0x1f4,(high_lba>>8) as u8);
        out(&mut p,0x1f5,(high_lba>>16) as u8);
        out(&mut p,0x1f6,0xe0|((high_lba>>24)&0x0f) as u8);
        out(&mut p,0x1f7,0x20);
        let r0=word_in(&mut p);
        let r1=word_in(&mut p);
        assert_eq!((r0,r1),(0x1234,0x5678));
        for _ in 2..256{let _=word_in(&mut p);}

        // LBA28 write + readback at high_lba+1 (COW overlay).
        let target=high_lba+1;
        out(&mut p,0x1f2,1);
        out(&mut p,0x1f3,target as u8);
        out(&mut p,0x1f4,(target>>8) as u8);
        out(&mut p,0x1f5,(target>>16) as u8);
        out(&mut p,0x1f6,0xe0|((target>>24)&0x0f) as u8);
        out(&mut p,0x1f7,0x30);
        for i in 0..256u16{word_out(&mut p,0xa500|i);}
        out(&mut p,0x1f2,1);
        out(&mut p,0x1f7,0x20);
        assert_eq!(word_in(&mut p),0xa500);
        assert_eq!(word_in(&mut p),0xa501);
        for _ in 2..256{let _=word_in(&mut p);}
    }
}

