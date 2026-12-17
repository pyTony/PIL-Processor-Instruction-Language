//! Standard PC FAT12 formats. The first entry is the Save dialog default.
use super::{Session,Source,disks::Disk};
use std::path::Path;

pub const FORMATS:&[u16]=&[1440,720,1200,360,2880,320,180,160];

fn formatted(kib:u16)->Result<Vec<u8>,String>{
    let (cluster,roots,fat,media):(u8,u16,u16,u8)=match kib{
        1440=>(1,224,9,0xf0),
        720=>(2,112,3,0xf9),
        1200=>(1,224,7,0xf9),
        360=>(2,112,2,0xfd),
        2880=>(2,240,9,0xf0),
        320=>(2,112,1,0xff),
        180=>(1,64,2,0xfc),
        160=>(1,64,1,0xfe),
        _=>return Err(format!("Choose a floppy size in KiB from {FORMATS:?}")),
    };
    let disk=Disk::floppy(vec![0;usize::from(kib)*1024])?;
    let mut b=disk.data;
    b[..11].copy_from_slice(b"\xeb\x3c\x90PIL 1.0 ");
    b[11..13].copy_from_slice(&512u16.to_le_bytes());
    b[13]=cluster;
    b[14]=1; // reserved sector
    b[16]=2; // FAT copies
    b[17..19].copy_from_slice(&roots.to_le_bytes());
    b[19..21].copy_from_slice(&(kib*2).to_le_bytes());
    b[21]=media;
    b[22..24].copy_from_slice(&fat.to_le_bytes());
    b[24]=disk.sectors as u8;
    b[26]=disk.heads as u8;
    b[38]=0x29;
    let serial=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u32;
    b[39..43].copy_from_slice(&serial.to_le_bytes());
    b[43..62].copy_from_slice(b"NO NAME    FAT12   ");
    b[62..64].copy_from_slice(&[0xcd,0x18]); // no operating system
    b[510..512].copy_from_slice(&[0x55,0xaa]);
    for start in [512,512*(1+usize::from(fat))]{
        b[start..start+3].copy_from_slice(&[media,0xff,0xff]);
    }
    Ok(b)
}

impl Session{
    pub(crate) fn new_floppy(&mut self,letter:u8,path:&Path,kib:u16)->Result<String,String>{
        if !matches!(letter,b'A'|b'B'){return Err("Choose drive A: or B:".into());}
        if !path.extension().and_then(|e|e.to_str()).is_some_and(|e|e.eq_ignore_ascii_case("img")||e.eq_ignore_ascii_case("ima")){
            return Err("Choose a new .img or .ima filename".into());
        }
        let p=self.loaded.as_mut().ok_or("session state lost")?;
        let data=formatted(kib)?;
        let disk=Disk::create_floppy(path,data)?;
        let result=if p.booted{
            crate::bios::disk::set_floppy(p,letter-b'A',Some(disk))
        }else{
            drop(disk);
            crate::containers::mount_fat(path).and_then(|tree|p.dos.drive.mount(letter,Source::Image(std::sync::Arc::new(tree))))
        };
        if let Err(e)=result{
            let _=std::fs::remove_file(path);
            return Err(e);
        }
        self.disk_sets.remove(&letter);
        let mode=if p.booted{"writable"}else{"read-only"};
        Ok(format!("{}: {kib} KiB FAT12 ({mode}) {}",char::from(letter),path.display()))
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::dos::MemWidth;

    #[test]
    fn floppy_formats_have_matching_geometry_and_empty_fat12(){
        for &size in FORMATS{
            let b=formatted(size).unwrap();
            assert_eq!(b.len(),usize::from(size)*1024);
            assert_eq!(u16::from_le_bytes([b[19],b[20]]),size*2);
            assert_eq!(&b[512..515],&[b[21],255,255]);
            let tree=crate::containers::fat16_tree(&b).unwrap();
            assert!(tree.files.is_empty()&&tree.dirs[0].is_empty());
            let (s,h)=(b[24],b[26]);
            let disk=Disk::floppy(b).unwrap();
            assert_eq!((disk.sectors,disk.heads),(u32::from(s),u32::from(h)));
        }
        assert!(formatted(0).is_err());
    }

    #[test]
    fn new_floppy_after_hard_disk_boot_persists_and_never_overwrites(){
        let mut hd=vec![0;16*63*512];
        hd[510..512].copy_from_slice(&[0x55,0xaa]);
        let mut session=Session::new(crate::dos::boot::boot(&hd,0x80).unwrap());
        let root=std::env::temp_dir().join(format!("pil-floppy-{}",std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let a=root.join("first disk.img");
        let b=root.join("second.IMA");
        session.new_floppy(b'A',&a,720).unwrap();
        session.new_floppy(b'B',&b,1440).unwrap();
        let p=session.machine_mut().unwrap();
        assert_eq!(p.disks.cmos_floppy_types(),0x34);
        assert_eq!(p.ram.load(0x410,MemWidth::Word).unwrap()&0xc1,0x41);
        assert!(p.disks.changed(0)&&p.disks.changed(1));
        // BIOS write of one sector at cylinder 5, head 1, sector 2 (LBA 100).
        p.ram.write_bytes(0x6000,&[0x42;512]).unwrap();
        p.cpu.regs[..4].copy_from_slice(&[0x0301,0x0502,0x0100,0x6000]);
        crate::bios::disk::int13(p).unwrap();
        assert_eq!(p.cpu.eflags&1,0);
        assert!(session.new_floppy(b'B',&a,360).is_err());
        assert_eq!(session.machine().unwrap().disks.cmos_floppy_types(),0x34);
        session.unmount_media(b'A').unwrap();
        session.unmount_media(b'B').unwrap();
        assert_eq!(session.machine().unwrap().disks.floppies(),0);
        assert_eq!(&std::fs::read(&a).unwrap()[51200..51712],&[0x42;512]);
        // Remount through the existing-image menu and verify both the
        // physical disk and subsequent guest writes survive another eject.
        session.floppy_media(b'A',&a).unwrap();
        let p=session.machine_mut().unwrap();
        assert_eq!(p.disks.cmos_floppy_types(),0x30);
        assert!(p.disks.changed(0));
        assert_eq!(p.disks.read_sector(0,100).unwrap(),vec![0x42;512]);
        assert_eq!(p.disks.get(0).unwrap().file.as_deref(),Some(a.as_path()));
        p.ram.write_bytes(0x6000,&[0x63;512]).unwrap();
        p.cpu.regs[..4].copy_from_slice(&[0x0301,0x0502,0x0100,0x6000]);
        crate::bios::disk::int13(p).unwrap();
        assert_eq!(p.cpu.eflags&1,0);
        // Bad replacement must leave the working disk mounted.
        let bad=root.join("bad.img");
        std::fs::write(&bad,b"invalid geometry").unwrap();
        assert!(session.floppy_media(b'A',&bad).is_err());
        assert_eq!(session.machine().unwrap().disks.read_sector(0,100).unwrap(),vec![0x63;512]);
        session.unmount_media(b'A').unwrap();
        assert_eq!(&std::fs::read(&a).unwrap()[51200..51712],&[0x63;512]);
        session.mount_media(b'A',a.to_str().unwrap()).unwrap();
        assert_eq!(session.machine().unwrap().disks.read_sector(0,100).unwrap(),vec![0x63;512]);
        session.unmount_media(b'A').unwrap();
        let mut dos=Session::new(crate::dos::load(&[0xc3],"floppy.com").unwrap());
        let c=root.join("direct.img");
        dos.new_floppy(b'B',&c,360).unwrap();
        assert!(dos.machine().unwrap().dos.drive.is_mounted(b'B'));
        dos.unmount_media(b'B').unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
