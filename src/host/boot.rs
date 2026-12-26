//! Booting a disk image on the host session and running headless boot probes.
//! BIOS POST, IVT setup, parameter tables and sector bootstrap live in
//! `crate::bios::boot`.
use super::*;


/// The console and headless probe share a single secondary IDE master.
pub(crate) fn cdrom_arg<'a>(slot:&mut Option<&'a str>,value:Option<&'a String>)->Result<(),String>{
    if slot.is_some(){return Err("only one --cdrom image is supported".into());}
    let path=value.filter(|s|!s.is_empty()&&!s.starts_with("--")).ok_or("--cdrom takes an ISO image")?;
    *slot=Some(path);
    Ok(())
}


pub(crate) fn boot_with_overlay(image:&str,drive:u8,hard_disk:Option<&str>,folder:Option<&std::path::Path>,cdrom:Option<&str>,cow:bool)->Result<Loaded,String>{
    let mut fixed:Vec<&std::path::Path>=Vec::new();
    if drive==0x80{fixed.push(std::path::Path::new(image));}
    if let Some(disk)=hard_disk{fixed.push(std::path::Path::new(disk));}
    if let Some(folder)=folder{fixed.push(folder);}
    if fixed.len()>2{return Err("the AT controller takes two fixed disks (the boot disk, --hd-image, --hd-folder)".into());}
    let read=|path:&str|std::fs::read(path).map_err(|e|format!("{path}: {e}"));
    let (floppy,cd,drive)=if drive==0x80{
        (None,None,drive)
    }else{
        let bytes=read(image)?;
        if disks::Disk::is_iso(&bytes){
            if cdrom.is_some(){return Err("--cdrom cannot be combined with booting an ISO".into());}
            (None,Some(disks::Disk::cdrom(bytes)?),0xe0)
        }else{
            (Some((0,disks::Disk::floppy(bytes)?)),None,0)
        }
    };
    let cd=if let Some(path)=cdrom{
        Some(disks::Disk::data_cdrom(read(path)?).map_err(|e|format!("--cdrom {path}: {e}"))?)
    }else{cd};
    let fixed=fixed.into_iter().map(|path|disks::Disk::open_fixed(path,cow)).collect::<Result<Vec<_>,_>>()?;
    start(floppy,fixed,cd,drive)
}
fn start(floppy:Option<(u8,disks::Disk)>,fixed:Vec<disks::Disk>,cd:Option<disks::Disk>,drive:u8)->Result<Loaded,String>{
    let mut p=load(&[0xf4],"BOOT")?;
    p.select_xms(false)?;
    crate::bios::boot::setup_boot_with_cdrom(&mut p,floppy,fixed,cd,drive)?;
    Ok(p)
}


/// A diskette image of `size` bytes holding a ustar archive of `files`
/// (each stored under its own file name, mode 0644, owner root), as
/// `tar cf /dev/fd0` writes one; the rest of the diskette is zeros. A
/// system without a file system for the diskette reads it with
/// `cpio -i -H ustar </dev/fd0`.
pub fn tar_floppy(files:&[String],size:usize)->Result<Vec<u8>,String>{
    let mut out=Vec::new();
    for file in files{
        let data=std::fs::read(file).map_err(|e|format!("{file}: {e}"))?;
        let name=std::path::Path::new(file).file_name().and_then(|n|n.to_str()).ok_or_else(||format!("{file}: no file name"))?;
        if name.len()>99||!name.is_ascii(){return Err(format!("{name}: a ustar name holds up to 99 ASCII characters"));}
        let mut h=[0u8;512];
        let field=|h:&mut [u8;512],at:usize,text:&[u8]|h[at..at+text.len()].copy_from_slice(text);
        field(&mut h,0,name.as_bytes());
        field(&mut h,100,b"0000644\0");field(&mut h,108,b"0000000\0");field(&mut h,116,b"0000000\0");
        field(&mut h,124,format!("{:011o}\0",data.len()).as_bytes());
        // 1 January 1994, 00:00 UTC.
        field(&mut h,136,format!("{:011o}\0",757_382_400u32).as_bytes());
        field(&mut h,148,b"        ");h[156]=b'0';
        field(&mut h,257,b"ustar\0");field(&mut h,263,b"00");field(&mut h,265,b"root");field(&mut h,297,b"root");
        let sum:u32=h.iter().map(|&b|u32::from(b)).sum();
        field(&mut h,148,format!("{sum:06o}\0 ").as_bytes());
        out.extend_from_slice(&h);out.extend_from_slice(&data);
        out.resize(out.len().div_ceil(512)*512,0);
    }
    out.resize(out.len()+1024,0);
    if out.len()>size{return Err(format!("the archive takes {} bytes; the diskette holds {size}",out.len()));}
    out.resize(size,0);
    Ok(out)
}
