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
