//! Disk images attached to the machine as drive media: the diskettes the
//! diskette controller reads and the fixed disks behind the AT controller.
//! The BIOS (INT 13h, bios/disk.rs) reads the same images.
use crate::storage::{FileStorage,Storage};
use std::time::{Duration,Instant};

// Only synchronous file-backed image operations on the monitored thread.
// Scoping this to a run slice excludes snapshots and host disk inspection.
thread_local! {
    static FILE_TIME:std::cell::Cell<Option<Duration>>=const{std::cell::Cell::new(None)};
}
pub fn measure_file_io<T>(run:impl FnOnce()->T)->(T,Duration){
    struct Restore(Option<Duration>);
    impl Drop for Restore{
        fn drop(&mut self){FILE_TIME.set(self.0);}
    }
    let _restore=Restore(FILE_TIME.replace(Some(Duration::ZERO)));
    let result=run();
    (result,FILE_TIME.get().unwrap_or_default())
}
fn file_io<T>(op:impl FnOnce()->T)->T{
    let Some(total)=FILE_TIME.get() else{return op()};
    let start=Instant::now();
    let result=op();
    FILE_TIME.set(Some(total+start.elapsed()));
    result
}

/// El Torito boot entry parsed from an ISO 9660 boot catalog.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct ElTorito{pub load_lba:u32,pub sector_count:u16,pub load_segment:u16,pub media_type:u8}

#[derive(Clone,Debug)]
pub struct Disk{pub data:Vec<u8>,pub cylinders:u32,pub heads:u32,pub sectors:u32,
    /// Bytes per sector (512 for floppy/fixed disks, 2048 for ISO 9660 CD-ROMs).
    pub sector_size:u32,
    /// Present only when this CD is being used for El Torito boot.
    pub el_torito:Option<ElTorito>,
    /// The file a writable disk came from: written sectors go back to it.
    pub file:Option<std::path::PathBuf>,
    /// Open random-access file, shared by machine clones. Clones of a
    /// writable file-backed disk intentionally see the same persistent bytes.
    backing:Option<std::sync::Arc<std::sync::Mutex<FileStorage>>>,
    /// Length is captured when the file is attached; it never grows on write.
    file_len:Option<u64>,
    /// Guest transfers since attachment. Host inspection does not count.
    pub bytes_read:u64,pub bytes_written:u64}
impl Disk{
    /// True when `data` carries an ISO 9660 Primary Volume Descriptor (`CD001`) at LBA 16.
    pub fn is_iso(data:&[u8])->bool{
        data.len()>=18*2048&&&data[16*2048+1..16*2048+6]==b"CD001"
    }
    /// Attach an ISO as data even if it also contains a boot catalog.
    pub fn data_cdrom(data:Vec<u8>)->Result<Self,String>{
        if !Self::is_iso(&data){return Err("image is not an ISO 9660 CD-ROM".into());}
        if data.len()%2048!=0{return Err("CD-ROM image has an incomplete 2048-byte sector".into());}
        Ok(Self::cd_media(data,None))
    }
    fn cd_media(data:Vec<u8>,el_torito:Option<ElTorito>)->Self{
        Self{data,cylinders:1,heads:1,sectors:1,sector_size:2048,el_torito,
            file:None,backing:None,file_len:None,bytes_read:0,bytes_written:0}
    }
    /// A bootable El Torito CD-ROM image (2048-byte sectors, BIOS drive E0h).
    pub fn cdrom(data:Vec<u8>)->Result<Self,String>{
        if !Self::is_iso(&data){return Err("image is not an ISO 9660 CD-ROM".into());}
        let br=&data[17*2048..18*2048];
        if br[0]!=0||&br[1..6]!=b"CD001"||&br[7..30]!=b"EL TORITO SPECIFICATION"{
            return Err("ISO 9660 image has no El Torito boot record at LBA 17".into());
        }
        let cat_lba=u32::from_le_bytes([br[71],br[72],br[73],br[74]]) as usize;
        let cat_off=cat_lba.checked_mul(2048).ok_or("El Torito catalog LBA overflow")?;
        let cat=data.get(cat_off..cat_off+64).ok_or("El Torito boot catalog outside image")?;
        if cat[0]!=1||cat[30]!=0x55||cat[31]!=0xaa{return Err("invalid El Torito validation entry".into());}
        if cat[32]!=0x88{return Err("El Torito initial entry is not bootable".into());}
        let media_type=cat[33]&0x0f;
        if media_type>3{return Err(format!("El Torito media type {media_type} is not supported (hard-disk emulation unavailable)"));}
        let load_segment=u16::from_le_bytes([cat[34],cat[35]]);
        let sector_count=u16::from_le_bytes([cat[38],cat[39]]);
        let load_lba=u32::from_le_bytes([cat[40],cat[41],cat[42],cat[43]]);
        let boot_start=(load_lba as usize).checked_mul(2048).ok_or("El Torito load LBA overflow")?;
        let boot_bytes=match media_type{1=>1_228_800,2=>1_474_560,3=>2_949_120,_=>usize::from(sector_count.max(1))*512};
        if boot_start.checked_add(boot_bytes).is_none_or(|end|end>data.len()){
            return Err("El Torito boot image extends past end of ISO".into());
        }
        Ok(Self::cd_media(data,Some(ElTorito{load_lba,sector_count,load_segment,media_type})))
    }
    /// Extract a floppy-emulation image, keeping the original ISO available.
    pub fn boot_floppy(&self)->Result<Option<Self>,String>{
        let Some(et)=self.el_torito else{return Ok(None);};
        let size=match et.media_type{1=>1_228_800,2=>1_474_560,3=>2_949_120,_=>return Ok(None)};
        let start=(et.load_lba as usize).checked_mul(2048).ok_or("El Torito load LBA overflow")?;
        let end=start.checked_add(size).ok_or("El Torito floppy size overflow")?;
        let bytes=self.data.get(start..end).ok_or("El Torito floppy extends past end of ISO")?;
        Ok(Some(Self::floppy(bytes.to_vec())?))
    }
    fn floppy_format(len:u64)->Result<(u32,u32,u32),String>{
        Ok(match len{
            163_840=>(40,1,8),184_320=>(40,1,9),327_680=>(40,2,8),368_640=>(40,2,9),
            737_280=>(80,2,9),1_228_800=>(80,2,15),1_474_560=>(80,2,18),2_949_120=>(80,2,36),
            n=>return Err(format!("{n} bytes is not a PC floppy image size (160K-2.88M)")),
        })
    }
    /// A floppy image, its geometry from its size (the PC formats).
    pub fn floppy(data:Vec<u8>)->Result<Self,String>{
        let (cylinders,heads,sectors)=Self::floppy_format(data.len() as u64)?;
        Ok(Self{data,cylinders,heads,sectors,sector_size:512,el_torito:None,file:None,backing:None,file_len:None,bytes_read:0,bytes_written:0})
    }
    /// Reopen existing writable media without truncating or copying it.
    pub fn floppy_file(path:&std::path::Path)->Result<Self,String>{
        let backing=FileStorage::open(path,true).map_err(|e|format!("{}: {e}",path.display()))?;
        let len=backing.len();
        let (cylinders,heads,sectors)=Self::floppy_format(len)?;
        Ok(Self{data:Vec::new(),cylinders,heads,sectors,sector_size:512,
            el_torito:None,file:Some(path.to_owned()),file_len:Some(len),
            backing:Some(std::sync::Arc::new(std::sync::Mutex::new(backing))),
            bytes_read:0,bytes_written:0})
    }
    /// Create exclusively and retain the same handle for guest sector writes.
    pub fn create_floppy(path:&std::path::Path,data:Vec<u8>)->Result<Self,String>{
        use std::io::Write;
        let mut disk=Self::floppy(data)?;
        let mut file=std::fs::OpenOptions::new().read(true).write(true).create_new(true)
            .open(path).map_err(|e|format!("{}: {e}",path.display()))?;
        let backing=file.write_all(&disk.data).and_then(|_|FileStorage::from_file(file,true))
            .map_err(|e|{
                let _=std::fs::remove_file(path);
                format!("{}: {e}",path.display())
            })?;
        disk.data=Vec::new();
        disk.file_len=Some(backing.len());
        disk.file=Some(path.to_owned());
        disk.backing=Some(std::sync::Arc::new(std::sync::Mutex::new(backing)));
        Ok(disk)
    }
    /// A fixed-disk image: 16 heads and 63 sectors per track (what the AT
    /// controller's CHS addressing reaches) and as many whole cylinders as
    /// the image holds, up to 16383 (about 7.8 GiB). The image is held in
    /// memory. INT 13h of a disk over 1024 cylinders is translated, see
    /// `bios_geometry`, and reaches all of it through its extensions.
    pub fn fixed(data:Vec<u8>)->Result<Self,String>{
        let cylinders=(data.len()/(16*63*512)) as u32;
        if cylinders==0||cylinders>16383{return Err(format!("{} bytes is not a fixed-disk image of 1-16383 cylinders (16 heads, 63 sectors)",data.len()));}
        Ok(Self{data,cylinders,heads:16,sectors:63,sector_size:512,el_torito:None,file:None,backing:None,file_len:None,bytes_read:0,bytes_written:0})
    }
    /// Attach an existing, writable fixed-disk image without copying it to
    /// memory. Host writes are immediately visible to another machine clone
    /// because both share the same open backing file. An external writer must
    /// not change or resize the mounted image during emulation.
    pub fn fixed_file(path:&std::path::Path)->Result<Self,String>{
        Self::open_fixed(path,false)
    }
    pub fn default_cow_path(path:&std::path::Path)->std::path::PathBuf{
        let mut s=path.as_os_str().to_os_string();
        s.push(".pilcow");
        std::path::PathBuf::from(s)
    }
    pub fn open_fixed_journaled(path:&std::path::Path,journal_path:&std::path::Path)->Result<(Self,crate::cow_journal::CowRecoveryReport),String>{
        let (backing,report)=FileStorage::fixed_journaled(path,journal_path)
            .map_err(|e|format!("cannot open or lock {} with journal {}: {e}",path.display(),journal_path.display()))?;
        let len=backing.len();
        let total_sectors=len/512;
        let whole_cylinders=len/(16*63*512);
        if whole_cylinders==0||total_sectors>crate::storage::MAX_LBA28_SECTORS{
            return Err(format!("{len} bytes is not a fixed-disk image (minimum 1 cylinder, maximum 128 GiB LBA28)"));
        }
        let cylinders=whole_cylinders.min(16383) as u32;
        Ok((Self{data:Vec::new(),cylinders,heads:16,sectors:63,
            sector_size:512,el_torito:None,file:Some(path.to_path_buf()),
            backing:Some(std::sync::Arc::new(std::sync::Mutex::new(backing))),
            file_len:Some(len),bytes_read:0,bytes_written:0},report))
    }
    pub fn open_fixed(path:&std::path::Path,cow:bool)->Result<Self,String>{
        let backing=FileStorage::fixed(path,cow).map_err(|e|format!("cannot open or lock {}: {e}",path.display()))?;
        let len=backing.len();
        let total_sectors=len/512;
        let whole_cylinders=len/(16*63*512);
        if whole_cylinders==0||total_sectors>crate::storage::MAX_LBA28_SECTORS{
            return Err(format!("{len} bytes is not a fixed-disk image (minimum 1 cylinder, maximum 128 GiB LBA28)"));
        }
        let cylinders=whole_cylinders.min(16383) as u32;
        Ok(Self{data:Vec::new(),cylinders,heads:16,sectors:63,
            sector_size:512,el_torito:None,file:Some(path.to_path_buf()),
            backing:Some(std::sync::Arc::new(std::sync::Mutex::new(backing))),
            file_len:Some(len),bytes_read:0,bytes_written:0})
    }
    pub fn byte_len(&self)->u64{self.file_len.unwrap_or(self.data.len() as u64)}
    /// Read one or more complete sectors with bounded, checked offsets. The
    /// returned bytes are owned: no device retains a borrowed file buffer.
    pub fn read(&self,lba:u32,count:u32)->Result<Vec<u8>,String>{
        let at=u64::from(lba)*u64::from(self.sector_size);
        let size=u64::from(count)*u64::from(self.sector_size);
        if at.checked_add(size).is_none_or(|end|end>self.byte_len()){
            return Err("sector outside the image".into());
        }
        let size=usize::try_from(size).map_err(|_|"sector transfer too large")?;
        let mut bytes=vec![0;size];
        self.read_into(at,&mut bytes)?;
        Ok(bytes)
    }
    /// Read directly into the ATA transfer buffer, using the same backing
    /// (including COW overlays) and timing accounting as owned reads.
    pub(crate) fn read_ata_sector(&self,lba:u32,bytes:&mut [u8;512])->Result<(),String>{
        if self.sector_size!=512||lba>=self.total(){return Err("sector outside the image".into());}
        self.read_into(u64::from(lba)*512,bytes)
    }
    fn read_into(&self,at:u64,bytes:&mut [u8])->Result<(),String>{
        if let Some(backing)=&self.backing{
            file_io(||{
                let file=backing.lock().map_err(|_|"disk backing lock poisoned")?;
                file.read_at(at,bytes).map_err(|e|format!("disk image read: {e}"))
            })?;
        }else{
            let start=usize::try_from(at).map_err(|_|"disk offset too large")?;
            bytes.copy_from_slice(&self.data[start..start+bytes.len()]);
        }
        Ok(())
    }
    /// Write whole sectors at the requested LBA. File-backed images are
    /// updated in place without keeping a second, stale memory copy.
    pub fn write(&mut self,lba:u32,bytes:&[u8])->Result<(),String>{
        if self.sector_size==2048{return Err("CD-ROM media is read-only".into());}
        if bytes.len()%self.sector_size as usize!=0{
            return Err("disk write must contain complete sectors".into());
        }
        let at=u64::from(lba)*u64::from(self.sector_size);
        if at.checked_add(bytes.len() as u64).is_none_or(|end|end>self.byte_len()){
            return Err("sector outside the image".into());
        }
        if let Some(backing)=&self.backing{
            file_io(||{
                let mut file=backing.lock().map_err(|_|"disk backing lock poisoned")?;
                file.write_at(at,bytes).map_err(|e|format!("disk image write: {e}"))
            })?;
        }else{
            let start=usize::try_from(at).map_err(|_|"disk offset too large")?;
            self.data[start..start+bytes.len()].copy_from_slice(bytes);
        }
        self.bytes_written+=bytes.len() as u64;
        Ok(())
    }
    pub fn geometry(&self)->(u32,u32,u32){(self.cylinders,self.heads,self.sectors)}
    /// The CMOS drive type of a floppy (register 10h): 1 360K, 2 1.2M,
    /// 3 720K, 4 1.44M, 5 2.88M.
    pub fn cmos_type(&self)->u8{
        match (self.cylinders,self.sectors){(40,_)=>1,(80,15)=>2,(80,9)=>3,(80,18)=>4,(80,36)=>5,_=>0}
    }
    /// The geometry INT 13h reports and its CHS calls use: the disk's own
    /// up to 1024 cylinders, else the usual translation: the head count
    /// doubles (32, 64, 128, at last 255) until the cylinders fit in 1024,
    /// with 63 sectors a track (a disk beyond that is reached through the
    /// extensions).
    pub fn bios_geometry(&self)->(u32,u32,u32){
        if self.cylinders<=1024{return self.geometry();}
        let heads=[32,64,128,255].into_iter().find(|h|self.total()/(h*63)<=1024).unwrap_or(255);
        ((self.total()/(heads*63)).min(1024),heads,63)
    }
    pub fn lba(&self,cylinder:u32,head:u32,sector:u32)->Option<u32>{
        let (cylinders,heads,sectors)=self.bios_geometry();
        (cylinder<cylinders&&head<heads&&(1..=sectors).contains(&sector))
            .then(||(cylinder*heads+head)*sectors+sector-1)
    }
    pub fn total(&self)->u32{(self.byte_len()/u64::from(self.sector_size)) as u32}
    pub fn flush(&mut self)->Result<(),String>{
        if let Some(backing)=&self.backing{
            backing.lock().map_err(|_|"disk lock poisoned".to_string())?.flush().map_err(|e|format!("disk flush: {e}"))?;
        }
        Ok(())
    }
    pub fn base_fingerprint(&self)->Result<u64,String>{
        if let Some(backing)=&self.backing{
            backing.lock().map_err(|_|"disk lock poisoned".to_string())?.base_fingerprint().map_err(|e|format!("disk fingerprint: {e}"))
        }else{
            Ok(crate::storage::memory_fingerprint(&self.data))
        }
    }
    pub fn is_file_backed(&self)->bool{self.backing.is_some()}
    pub fn overlay_entries(&self)->Option<Vec<(u64,[u8;512])>>{
        let backing=self.backing.as_ref()?;
        backing.lock().ok()?.overlay_entries()
    }
    pub(crate) fn lock_storage(&self)->Result<std::sync::MutexGuard<'_, FileStorage>,String>{
        self.backing.as_ref().ok_or("expected a file-backed disk")?
            .try_lock().map_err(|_|"disk is busy or unavailable".to_string())
    }
}

/// The BIOS drives: floppies 00h and 01h, fixed disks 80h and 81h (the
/// master and slave on the AT controller), and CD-ROM E0h.
#[derive(Clone,Debug,Default)]
pub struct Disks{pub floppy:[Option<Disk>;2],pub fixed:[Option<Disk>;2],pub cdrom:Option<Disk>,
    /// Each diskette drive's change line: set when another disk goes in,
    /// cleared by a step of the head (a seek or recalibrate) or by the
    /// BIOS's change check.
    pub changed:[bool;2]}
impl Disks{
    pub fn is_empty(&self)->bool{self.floppy.iter().all(Option::is_none)&&self.fixed.iter().all(Option::is_none)&&self.cdrom.is_none()}
    pub fn attach(&mut self,drive:u8,disk:Disk)->Result<(),String>{
        match drive{
            0|1=>self.floppy[usize::from(drive)]=Some(disk),0x80=>self.fixed[0]=Some(disk),
            0x81 if self.fixed[0].is_some()=>self.fixed[1]=Some(disk),
            0x81=>return Err("fixed disk 81h needs a disk 80h".into()),
            0xe0=>self.cdrom=Some(disk),
            _=>return Err(format!("BIOS drive {drive:02x}h: only 00h, 01h, 80h, 81h and E0h")),
        }
        Ok(())
    }
    pub fn get(&self,drive:u8)->Option<&Disk>{match drive{0|1=>self.floppy[usize::from(drive)].as_ref(),0x80|0x81=>self.fixed[usize::from(drive&1)].as_ref(),0xe0=>self.cdrom.as_ref(),_=>None}}
    pub fn get_mut(&mut self,drive:u8)->Option<&mut Disk>{match drive{0|1=>self.floppy[usize::from(drive)].as_mut(),0x80|0x81=>self.fixed[usize::from(drive&1)].as_mut(),0xe0=>self.cdrom.as_mut(),_=>None}}
    /// Put another diskette of the same format into drive 00h or 01h (the
    /// drive type in CMOS stays). Its change line goes active.
    pub fn change_floppy(&mut self,drive:u8,disk:Disk)->Result<(),String>{
        let slot=self.floppy.get_mut(usize::from(drive)).ok_or_else(||format!("BIOS drive {drive:02x}h is not a diskette drive"))?;
        let old=slot.as_ref().ok_or_else(||format!("there is no diskette drive {drive:02x}h"))?;
        if old.geometry()!=disk.geometry(){return Err(format!("the new diskette is {}K, the drive's is {}K",disk.byte_len()/1024,old.byte_len()/1024));}
        *slot=Some(disk);self.changed[usize::from(drive)]=true;Ok(())
    }
    /// The drive's change line (a diskette went in since the last step).
    pub fn changed(&self,drive:u8)->bool{drive<2&&self.changed[usize::from(drive)]}
    /// A step of the head with a diskette in the drive clears its change line.
    pub fn stepped(&mut self,drive:u8){if self.has_floppy(drive){self.changed[usize::from(drive)]=false;}}
    /// CMOS register 10h: drive A: type in the high nibble, B: in the low.
    pub fn cmos_floppy_types(&self)->u8{
        let t=|d:&Option<Disk>|d.as_ref().map_or(0,Disk::cmos_type);
        t(&self.floppy[0])<<4|t(&self.floppy[1])
    }
    /// The number of floppy drives, for the equipment word.
    pub fn floppies(&self)->u16{self.floppy.iter().filter(|d|d.is_some()).count() as u16}
    pub fn has_floppy(&self,drive:u8)->bool{drive<2&&self.floppy[usize::from(drive)].is_some()}
    /// Cylinders, heads and sectors per track of a diskette drive's image.
    pub fn floppy_geometry(&self,drive:u8)->Option<(u32,u32,u32)>{
        let d=if drive<2{self.floppy[usize::from(drive)].as_ref()}else{None}?;Some((d.cylinders,d.heads,d.sectors))
    }
    pub fn write_sector(&mut self,drive:u8,lba:u32,data:&[u8])->Result<(),String>{
        let sector=data.get(..512).ok_or("short disk sector write")?;
        self.get_mut(drive).ok_or("no disk in the drive")?.write(lba,sector)
    }
    /// The first fixed disk (80h), when one is attached.
    pub fn fixed(&self)->Option<&Disk>{self.fixed[0].as_ref()}
    /// Fixed disk 0 (80h, master) or 1 (81h, slave), when attached.
    pub fn fixed_unit(&self,unit:u8)->Option<&Disk>{self.fixed.get(usize::from(unit))?.as_ref()}
    /// The number of fixed disks, for 0040:0075 and INT 13h AH=08h.
    pub fn fixed_count(&self)->u8{self.fixed.iter().filter(|d|d.is_some()).count() as u8}
    /// Fallible read for BIOS and hardware controllers, retaining host I/O
    /// errors instead of confusing them with a missing sector.
    pub fn read_sector(&self,drive:u8,lba:u32)->Result<Vec<u8>,String>{
        self.get(drive).ok_or("no disk in the drive")?.read(lba,1)
    }
    /// Compatibility lookup for diagnostics and existing tests.
    pub fn sector(&self,drive:u8,lba:u32)->Option<Vec<u8>>{
        self.read_sector(drive,lba).ok()
    }
}



#[cfg(test)]
mod file_backed_tests {
    use super::*;
    use std::io::{Read,Seek,SeekFrom,Write};
    #[test]
    fn file_timing_is_scoped_to_the_monitored_run(){
        assert_eq!(FILE_TIME.get(),None);
        let (value,elapsed)=measure_file_io(||{
            assert_eq!(FILE_TIME.get(),Some(Duration::ZERO));
            file_io(||{
                std::thread::sleep(Duration::from_millis(2));
                42
            })
        });
        assert_eq!(value,42);
        assert!(elapsed>=Duration::from_millis(1));
        assert_eq!(FILE_TIME.get(),None);
        assert_eq!(measure_file_io(||()).1,Duration::ZERO);
    }
    #[test]
    fn large_fixed_disk_is_lazy_persistent_and_shared_by_clones() {
        let path=std::env::temp_dir().join(format!(
            "pil-fixed-file-{}-{:?}.img",std::process::id(),std::thread::current().id()));
        let mut file=std::fs::OpenOptions::new().read(true).write(true).create_new(true)
            .open(&path).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
        let _cleanup=Cleanup(path.clone());
        let len=504*1024*1024u64;
        file.set_len(len).unwrap();
        file.seek(SeekFrom::Start(510)).unwrap();
        file.write_all(&[0x55,0xaa]).unwrap();drop(file);
        let mut a=Disk::open_fixed(&path,true).unwrap();
        let b=Disk::open_fixed(&path,true).unwrap();
        assert!(Disk::fixed_file(&path).is_err());
        a.write(1,&[42;1024]).unwrap();
        a.write(2,&[17;512]).unwrap();
        let mixed=a.clone().read(0,4).unwrap();
        assert_eq!(&mixed[510..512],&[0x55,0xaa]);
        assert_eq!(&mixed[512..1024],&[42;512]);
        assert_eq!(&mixed[1024..1536],&[17;512]);
        assert_eq!(&mixed[1536..],&[0;512]);
        assert_eq!(b.read(1,2).unwrap(),vec![0;1024]);
        drop(a);drop(b);
        let mut disk=Disk::fixed_file(&path).unwrap();
        assert_eq!(disk.read(1,2).unwrap(),vec![0;1024]);
        assert!(Disk::open_fixed(&path,true).is_err());
        assert!(disk.data.is_empty(),"the 504 MiB image must not be copied into RAM");
        assert_eq!(disk.total(),(len/512) as u32);
        assert_eq!(&disk.read(0,1).unwrap()[510..],[0x55,0xaa]);
        assert!(disk.read(disk.total(),1).is_err());
        assert!(disk.write(disk.total(),&[1;512]).is_err());
        assert!(disk.write(0,&[1;511]).is_err());
        let mut clone=disk.clone();
        disk.write(63,&[0x5a;512]).unwrap();
        assert_eq!(clone.read(63,1).unwrap(),vec![0x5a;512]);
        clone.write(64,&[0xa6;512]).unwrap();
        assert_eq!(disk.read(64,1).unwrap(),vec![0xa6;512]);
        let mut sector=[0;512];
        disk.read_ata_sector(64,&mut sector).unwrap();
        assert_eq!(sector,[0xa6;512]);
        drop(clone);drop(disk);
        let mut file=std::fs::File::open(&path).unwrap();
        file.seek(SeekFrom::Start(64*512)).unwrap();
        let mut verify=[0;512];file.read_exact(&mut verify).unwrap();
        assert_eq!(verify,[0xa6;512]);
        drop(file);
        assert_eq!(std::fs::metadata(&path).unwrap().len(),len);
    }
    #[test]
    fn ata_buffer_reads_reuse_storage_and_check_bounds(){
        let mut disk=Disk::fixed(vec![0;16*63*512]).unwrap();
        let last=disk.total()-1;
        disk.write(last,&[0x76;512]).unwrap();
        let mut sector=[0;512];
        disk.read_ata_sector(last,&mut sector).unwrap();
        assert_eq!(sector,[0x76;512]);
        assert!(disk.read_ata_sector(last+1,&mut sector).is_err());
        assert_eq!(sector,[0x76;512]);
        disk.read_ata_sector(0,&mut sector).unwrap();
        assert_eq!(sector,[0;512]);
    }
    #[test]
    fn memory_backed_fixed_disks_clone_independently() {
        let mut disk=Disk::fixed(vec![0;16*63*512]).unwrap();
        let copy=disk.clone();
        disk.write(0,&[0x44;512]).unwrap();
        assert_eq!(copy.read(0,1).unwrap(),vec![0;512]);
        assert_eq!(disk.read(0,1).unwrap(),vec![0x44;512]);
    }
    #[test]
    fn eight_gib_sparse_vmdk_opens_above_chs_cap_with_cow() {
        let path=std::env::temp_dir().join(format!(
            "pil-vmdk-8g-{}-{:?}.vmdk",std::process::id(),std::thread::current().id()));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
        let _cleanup=Cleanup(path.clone());
        let capacity=16_777_216u64; // 8.00 GiB
        let grain_size=128u64;
        let high_lba=16_600_000u64;
        let mut mbr=[0u8;512];mbr[510..].copy_from_slice(&[0x55,0xaa]);
        let mut high_grain=vec![0u8;(grain_size*512) as usize];
        let in_high=((high_lba%grain_size)*512) as usize;
        high_grain[in_high..in_high+4].copy_from_slice(b"HIGH");
        crate::storage::write_synthetic_vmdk(
            &path,capacity,grain_size,512,0,None,&[(0,&mbr),(high_lba/grain_size,&high_grain)]);
        let host_before=std::fs::read(&path).unwrap();

        let mut disk=Disk::open_fixed(&path,true).unwrap();
        assert_eq!(disk.geometry(),(16383,16,63));
        assert_eq!(disk.total(),16_777_216);
        assert_eq!(disk.bios_geometry(),(1024,255,63));
        assert_eq!(&disk.read(0,1).unwrap()[510..],[0x55,0xaa]);
        assert_eq!(&disk.read(high_lba as u32,1).unwrap()[..4],b"HIGH");
        disk.write(high_lba as u32,&[0x77;512]).unwrap();
        assert_eq!(disk.read(high_lba as u32,1).unwrap(),vec![0x77;512]);
        drop(disk);
        assert_eq!(std::fs::read(&path).unwrap(),host_before);
    }
}

#[cfg(test)]
mod el_torito_tests{
    use super::*;
    fn iso(media:u8,size:usize)->Vec<u8>{
        let mut bytes=vec![0;20*2048+size];
        bytes[16*2048+1..16*2048+6].copy_from_slice(b"CD001");
        let br=&mut bytes[17*2048..18*2048];
        br[1..6].copy_from_slice(b"CD001");
        br[7..30].copy_from_slice(b"EL TORITO SPECIFICATION");
        br[71..75].copy_from_slice(&19u32.to_le_bytes());
        let cat=&mut bytes[19*2048..20*2048];
        cat[0]=1;cat[30]=0x55;cat[31]=0xaa;cat[32]=0x88;cat[33]=media;
        cat[38..40].copy_from_slice(&1u16.to_le_bytes());
        cat[40..44].copy_from_slice(&20u32.to_le_bytes());
        if size>=512{bytes[20*2048]=0xfa;bytes[20*2048+511]=0xaa;}
        bytes
    }
    #[test]
    fn floppy_emulation_uses_full_image_not_catalog_load_count(){
        for (media,size,sectors) in [(1,1_228_800,15),(2,1_474_560,18),(3,2_949_120,36)]{
            let cd=Disk::cdrom(iso(media,size)).unwrap();
            let floppy=cd.boot_floppy().unwrap().unwrap();
            assert_eq!(floppy.geometry(),(80,2,sectors));
            assert_eq!(floppy.data.len(),size);
            assert_eq!(floppy.data[0],0xfa);
            assert_eq!(cd.sector_size,2048);
            assert_eq!(cd.data.len(),20*2048+size);
        }
    }
    #[test]
    fn no_emulation_and_invalid_floppy_images(){
        assert!(Disk::cdrom(iso(0,512)).unwrap().boot_floppy().unwrap().is_none());
        assert!(Disk::cdrom(iso(2,512)).is_err());
        assert!(Disk::cdrom(iso(4,512)).is_err());
    }
}
