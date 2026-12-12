//! Disk images attached to the machine as drive media: the diskettes the
//! diskette controller reads and the fixed disks behind the AT controller.
//! The BIOS (INT 13h, bios/disk.rs) reads the same images.
/// El Torito boot entry parsed from an ISO 9660 boot catalog.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct ElTorito{pub load_lba:u32,pub sector_count:u16,pub load_segment:u16,pub media_type:u8}

#[derive(Clone,Debug)]
pub struct Disk{pub data:Vec<u8>,pub cylinders:u32,pub heads:u32,pub sectors:u32,
    /// Bytes per sector (512 for floppy/fixed disks, 2048 for ISO 9660 CD-ROMs).
    pub sector_size:u32,
    /// Present when this disk is a bootable El Torito CD-ROM image.
    pub el_torito:Option<ElTorito>,
    /// The file a fixed disk came from: written sectors go back to it.
    pub file:Option<std::path::PathBuf>,
    /// That file, opened for writing at the first write and kept open (a
    /// copy of the machine shares it).
    pub handle:Option<std::sync::Arc<std::sync::Mutex<std::fs::File>>>}
impl Disk{
    /// True when `data` carries an ISO 9660 Primary Volume Descriptor (`CD001`) at LBA 16.
    pub fn is_iso(data:&[u8])->bool{
        data.len()>=18*2048&&&data[16*2048+1..16*2048+6]==b"CD001"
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
        Ok(Self{
            data,cylinders:1,heads:1,sectors:1,sector_size:2048,
            el_torito:Some(ElTorito{load_lba,sector_count,load_segment,media_type}),
            file:None,handle:None,
        })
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
    /// A floppy image, its geometry from its size (the PC formats).
    pub fn floppy(data:Vec<u8>)->Result<Self,String>{
        let (cylinders,heads,sectors)=match data.len(){
            163_840=>(40,1,8),184_320=>(40,1,9),327_680=>(40,2,8),368_640=>(40,2,9),
            737_280=>(80,2,9),1_228_800=>(80,2,15),1_474_560=>(80,2,18),2_949_120=>(80,2,36),
            n=>return Err(format!("{n} bytes is not a PC floppy image size (160K-2.88M)")),
        };
        Ok(Self{data,cylinders,heads,sectors,sector_size:512,el_torito:None,file:None,handle:None})
    }
    /// A fixed-disk image: 16 heads and 63 sectors per track (what the AT
    /// controller's CHS addressing reaches) and as many whole cylinders as
    /// the image holds, up to 16383 (about 7.8 GiB). The image is held in
    /// memory. INT 13h of a disk over 1024 cylinders is translated, see
    /// `bios_geometry`, and reaches all of it through its extensions.
    pub fn fixed(data:Vec<u8>)->Result<Self,String>{
        let cylinders=(data.len()/(16*63*512)) as u32;
        if cylinders==0||cylinders>16383{return Err(format!("{} bytes is not a fixed-disk image of 1-16383 cylinders (16 heads, 63 sectors)",data.len()));}
        Ok(Self{data,cylinders,heads:16,sectors:63,sector_size:512,el_torito:None,file:None,handle:None})
    }
    /// A fixed disk from a file, written back to it sector by sector.
    pub fn fixed_file(path:&std::path::Path)->Result<Self,String>{
        let data=std::fs::read(path).map_err(|e|format!("{}: {e}",path.display()))?;
        Ok(Self{file:Some(path.to_path_buf()),..Self::fixed(data)?})
    }
    /// Write whole sectors from `lba` on, in memory and to the file.
    pub fn write(&mut self,lba:u32,bytes:&[u8])->Result<(),String>{
        let at=lba as usize*512;
        self.data.get_mut(at..at+bytes.len()).ok_or("sector outside the image")?.copy_from_slice(bytes);
        if let Some(path)=&self.file{
            use std::io::{Seek,SeekFrom,Write};
            let fail=|e:std::io::Error|format!("{}: {e}",path.display());
            if self.handle.is_none(){
                let f=std::fs::OpenOptions::new().write(true).open(path).map_err(fail)?;
                self.handle=Some(std::sync::Arc::new(std::sync::Mutex::new(f)));
            }
            let mut f=self.handle.as_ref().unwrap().lock().map_err(|_|format!("{}: write lock poisoned",path.display()))?;
            f.seek(SeekFrom::Start(at as u64)).map_err(fail)?;f.write_all(bytes).map_err(fail)?;
        }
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
    pub fn total(&self)->u32{(self.data.len()/(self.sector_size as usize)) as u32}
}

/// The BIOS drives: floppies 00h and 01h, fixed disks 80h and 81h (the
/// master and slave on the AT controller), and El Torito CD-ROM E0h.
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
        if old.geometry()!=disk.geometry(){return Err(format!("the new diskette is {}K, the drive's is {}K",disk.data.len()/1024,old.data.len()/1024));}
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
        self.get_mut(drive).ok_or("no disk in the drive")?.write(lba,&data[..512])
    }
    /// The first fixed disk (80h), when one is attached.
    pub fn fixed(&self)->Option<&Disk>{self.fixed[0].as_ref()}
    /// Fixed disk 0 (80h, master) or 1 (81h, slave), when attached.
    pub fn fixed_unit(&self,unit:u8)->Option<&Disk>{self.fixed.get(usize::from(unit))?.as_ref()}
    /// The number of fixed disks, for 0040:0075 and INT 13h AH=08h.
    pub fn fixed_count(&self)->u8{self.fixed.iter().filter(|d|d.is_some()).count() as u8}
    pub fn sector(&self,drive:u8,lba:u32)->Option<&[u8]>{
        let d=self.get(drive)?;d.data.get(lba as usize*512..lba as usize*512+512)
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
