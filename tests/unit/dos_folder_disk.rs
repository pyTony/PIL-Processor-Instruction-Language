use super::*;

fn scratch(tag:&str)->PathBuf{
    let dir=std::env::temp_dir().join(format!("pil-folder-test-{tag}-{}",std::process::id()));
    let _=std::fs::remove_dir_all(&dir);std::fs::create_dir_all(&dir).unwrap();dir
}

/// Put `bytes` at `path` in the volume by rewriting its FAT directory entry
/// and clusters the way a guest would, using only the layout read here.
struct Volume{image:Vec<u8>,base:usize,unit:usize,fat:usize,fat_sectors:usize,root:usize,data:usize}
impl Volume{
    fn new(image:Vec<u8>)->Self{
        let base=u32::from_le_bytes(image[454..458].try_into().unwrap()) as usize*512;
        let b=&image[base..base+512];
        let unit=usize::from(b[13])*512;let fat=base+512*usize::from(u16::from_le_bytes([b[14],b[15]]));
        let fat_sectors=usize::from(u16::from_le_bytes([b[22],b[23]]));
        let root=fat+2*fat_sectors*512;let data=root+usize::from(u16::from_le_bytes([b[17],b[18]]))*32;
        Self{image,base,unit,fat,fat_sectors,root,data}
    }
    fn fat_get(&self,c:usize)->u16{u16::from_le_bytes([self.image[self.fat+2*c],self.image[self.fat+2*c+1]])}
    fn fat_set(&mut self,c:usize,v:u16){for copy in 0..2{let at=self.fat+copy*self.fat_sectors*512+2*c;self.image[at..at+2].copy_from_slice(&v.to_le_bytes());}}
    fn free(&self)->usize{(2..).find(|&c|self.fat_get(c)==0).unwrap()}
    /// Write a new or replaced file of one cluster in the root directory.
    fn put_root(&mut self,name:&[u8;11],bytes:&[u8]){
        assert!(bytes.len()<=self.unit);
        let c=self.free();self.fat_set(c,0xffff);
        let at=self.data+(c-2)*self.unit;self.image[at..at+bytes.len()].copy_from_slice(bytes);
        let mut slot=None;
        for i in 0..512{let e=self.root+i*32;if &self.image[e..e+11]==name||(slot.is_none()&&matches!(self.image[e],0|0xe5)){slot=Some(e);if &self.image[e..e+11]==name{break;}}}
        let e=slot.unwrap();self.image[e..e+11].copy_from_slice(name);self.image[e+11]=0x20;
        self.image[e+26..e+28].copy_from_slice(&(c as u16).to_le_bytes());self.image[e+28..e+32].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    }
    fn delete_root(&mut self,name:&[u8;11]){
        for i in 0..512{let e=self.root+i*32;if &self.image[e..e+11]==name{self.image[e]=0xe5;}}
    }
}

#[test]
fn folder_becomes_a_partitioned_fat16_disk(){
    let dir=scratch("layout");
    std::fs::write(dir.join("HELLO.TXT"),b"hello\n").unwrap();
    std::fs::write(dir.join("mandel.c"),b"int main(){return 0;}\n").unwrap();
    std::fs::write(dir.join("a long name.text"),vec![7u8;5000]).unwrap();
    std::fs::create_dir(dir.join("src")).unwrap();
    std::fs::write(dir.join("src").join("x.s"),b"ret\n").unwrap();
    std::fs::write(dir.join("empty"),b"").unwrap();
    let built=build(&dir).unwrap();
    let image=&built.image;
    // 65 whole cylinders of 16 heads and 63 sectors.
    assert_eq!(image.len(),65*16*63*512);
    // MBR: one FAT16 partition from LBA 63 (CHS 0/1/1), signature.
    assert_eq!(&image[510..512],&[0x55,0xaa]);
    assert_eq!(&image[446..450],&[0x00,0x01,0x01,0x00]);
    assert_eq!(image[450],0x04);
    assert_eq!(u32::from_le_bytes(image[454..458].try_into().unwrap()),63);
    assert_eq!(u32::from_le_bytes(image[458..462].try_into().unwrap()) as usize,image.len()/512-63);
    // The partition's BPB.
    let b=&image[63*512..64*512];
    assert_eq!(&b[54..62],b"FAT16   ");assert_eq!(u16::from_le_bytes([b[11],b[12]]),512);
    assert_eq!(u32::from_le_bytes(b[28..32].try_into().unwrap()),63);
    // The container reader decodes VFAT long names (and keeps exact 8.3 names when none exist).
    let archive=crate::containers::parse(image,false).unwrap();
    let mut names:Vec<(&str,usize)>=archive.files.iter().map(|f|(f.path.as_str(),f.bytes.len())).collect();names.sort();
    assert_eq!(names,vec![("HELLO.TXT",6),("a long name.text",5000),("empty",0),("mandel.c",22),("src/x.s",4)]);
    assert_eq!(archive.files.iter().find(|f|f.path=="HELLO.TXT").unwrap().bytes,b"hello\n");
    // Nothing to copy back from an untouched disk.
    assert_eq!(write_back(image,&built.snapshot).unwrap(),"0 changed and 0 new files copied back, 0 new directories");
    assert_eq!(std::fs::read(dir.join("HELLO.TXT")).unwrap(),b"hello\n");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn guest_changes_go_back_to_the_folder(){
    let dir=scratch("back");
    std::fs::write(dir.join("keep.txt"),b"same").unwrap();
    std::fs::write(dir.join("edit.txt"),b"old").unwrap();
    std::fs::write(dir.join("race.txt"),b"old").unwrap();
    std::fs::write(dir.join("gone.txt"),b"bye").unwrap();
    let built=build(&dir).unwrap();
    let mut v=Volume::new(built.image);
    assert!(v.base>0);
    v.put_root(b"EDIT    TXT",b"new contents");
    v.put_root(b"RACE    TXT",b"guest");
    v.put_root(b"MANDEL  C  ",b"int main(){}\n");
    v.delete_root(b"GONE    TXT");
    // The host changes race.txt during the run: the guest's copy loses.
    std::fs::write(dir.join("race.txt"),b"host").unwrap();
    let report=write_back(&v.image,&built.snapshot).unwrap();
    assert!(report.starts_with("1 changed and 1 new files copied back, 0 new directories; 1 files deleted on the disk stay in the folder; changed on the host during the run, not overwritten: "),"{report}");
    assert!(report.ends_with("race.txt"),"{report}");
    assert_eq!(std::fs::read(dir.join("edit.txt")).unwrap(),b"new contents");
    assert_eq!(std::fs::read(dir.join("mandel.c")).unwrap(),b"int main(){}\n");
    assert_eq!(std::fs::read(dir.join("race.txt")).unwrap(),b"host");
    assert_eq!(std::fs::read(dir.join("keep.txt")).unwrap(),b"same");
    assert_eq!(std::fs::read(dir.join("gone.txt")).unwrap(),b"bye");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_broken_volume_is_reported_and_the_image_kept(){
    let dir=scratch("broken");
    std::fs::write(dir.join("a.txt"),b"a").unwrap();
    let(disk,_)=FolderDisk::create(&dir).unwrap();
    let mut image=std::fs::read(&disk.image).unwrap();
    image[63*512+510]=0;image[63*512+11]=0; // the guest wrecked the boot sector
    std::fs::write(&disk.image,&image).unwrap();
    let path=disk.image.clone();
    let e=disk.finish().unwrap_err();
    assert!(e.contains("cannot be read back")&&e.contains("stays at"),"{e}");
    assert!(path.exists());std::fs::remove_file(path).unwrap();
    // A good run removes its image.
    let(disk,_)=FolderDisk::create(&dir).unwrap();let path=disk.image.clone();
    disk.finish().unwrap();assert!(!path.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn not_a_folder_or_too_many_root_entries(){
    let dir=scratch("limits");
    let file=dir.join("f");std::fs::write(&file,b"x").unwrap();
    assert!(build(&file).unwrap_err().contains("not a directory"));
    for i in 0..512{std::fs::write(dir.join(format!("f{i}")),b"").unwrap();}
    assert!(build(&dir).unwrap_err().contains("root directory holds 511"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn folder_disk_large_files_round_trip_without_relaxing_import_limits(){
    let dir=scratch("large");
    let file=std::fs::File::create(dir.join("big.bin")).unwrap();
    file.set_len(crate::containers::MAX_ENTRY as u64+1).unwrap();drop(file);
    let built=build(&dir).unwrap();
    assert!(crate::containers::fat16_tree(&built.image).is_err());
    assert_eq!(write_back(&built.image,&built.snapshot).unwrap(),"0 changed and 0 new files copied back, 0 new directories");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn boot_folder_menu_queues_restart_only_for_a_valid_change(){
    use crate::dos::session::{FolderMenu,Session};
    let dir=scratch("menu");
    let mut session=Session::new(crate::dos::load(&[0xf4],"media.com").unwrap());
    assert!(session.change_boot_folder(Some(dir.clone())).is_err());
    session.folder_menu=FolderMenu::Available;
    assert!(session.change_boot_folder(None).is_err());
    assert!(session.change_boot_folder(Some(dir.join("missing"))).is_err());
    session.change_boot_folder(Some(dir.clone())).unwrap();
    assert!(matches!(&session.folder_menu,FolderMenu::Restart(Some(path)) if *path==dir));
    session.folder_menu=FolderMenu::Mounted;
    session.change_boot_folder(None).unwrap();
    assert!(matches!(session.folder_menu,FolderMenu::Restart(None)));
    std::fs::remove_dir(&dir).unwrap();
}

#[test]
fn guest_reserved_device_name_does_not_block_safe_files_and_keeps_recovery_image(){
    let dir=scratch("guest-device");
    let (disk,_)=FolderDisk::create(&dir).unwrap();
    let path=disk.image.clone();
    let mut volume=Volume::new(std::fs::read(&path).unwrap());
    // Simulate an OS writing a printer pseudo-file followed by a real file.
    volume.put_root(b"LPT1       ",b"printer data must remain only on guest disk");
    volume.put_root(b"SAFE    TXT",b"saved");
    std::fs::write(&path,&volume.image).unwrap();
    let report=disk.finish().unwrap();
    assert!(report.contains("LPT1")&&report.contains("reserved DOS device"),"{report}");
    assert!(report.contains("temporary disk image kept at"),"{report}");
    assert_eq!(std::fs::read(dir.join("safe.txt")).unwrap(),b"saved");
    let names:Vec<_>=std::fs::read_dir(&dir).unwrap().map(|e|e.unwrap().file_name()).collect();
    assert!(names.iter().all(|n|!n.to_string_lossy().eq_ignore_ascii_case("LPT1")));
    assert!(path.exists(),"guest-only reserved entries require a recovery image");
    let bytes=std::fs::read(&path).unwrap();
    let tree=crate::containers::fat_tree_with_limits(&bytes,MAX_FILE,MAX_TOTAL).unwrap();
    let lpt=tree.dirs[0].iter().find(|e|e.name==*b"LPT1       ").unwrap();
    let crate::containers::FatNode::File(index)=lpt.node else{panic!("LPT1 file lost");};
    assert_eq!(&tree.files[index][..],b"printer data must remain only on guest disk");
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn folder_device_names_are_reserved_in_both_directions(){
    for name in ["LPT1","lpt9.prn","Com2","con.txt","NUL","aux","PRN .txt"]{
        assert!(crate::containers::device_name(name));
        assert!(crate::containers::safe_name(name).is_err());
    }
    let dir=scratch("reserved");
    std::fs::write(dir.join("lpt10.txt"),b"ordinary").unwrap();
    // Only create literal device names on hosts where these are ordinary files.
    #[cfg(unix)]{
        std::fs::write(dir.join("LPT1"),b"").unwrap();
        std::fs::create_dir(dir.join("com2.log")).unwrap();
    }
    let built=build(&dir).unwrap();
    #[cfg(unix)] assert_eq!(built.notes.len(),2);
    assert_eq!(built.snapshot.files.len(),1);
    let mut volume=Volume::new(built.image);
    volume.put_root(b"LPT10   TXT",b"edited");
    assert!(write_back(&volume.image,&built.snapshot).unwrap().starts_with("1 changed"));
    assert_eq!(std::fs::read(dir.join("lpt10.txt")).unwrap(),b"edited");
    volume.put_root(b"LPT1       ",b"guest");
    let report=write_back(&volume.image,&built.snapshot).unwrap();
    assert!(report.contains("skipped 1 reserved DOS device path(s)")&&report.contains("LPT1"),"{report}");
    assert_eq!(std::fs::read(dir.join("lpt10.txt")).unwrap(),b"edited");
    // A FAT entry representing a DOS device must never be materialized as
    // a host path, even if the guest writes bytes to it.
    // Do not probe a reserved device path on Windows; directory enumeration
    // is the only safe way to prove a new device-named host file was not made.
    std::fs::remove_dir_all(dir).unwrap();
}

/// Read the VFAT slots immediately preceding an 8.3 entry, as a guest would.
fn visible_name(raw:&[u8],alias:&Name)->String{
    let i=raw.chunks_exact(32).position(|e|e[11]!=15 && &e[..11]==alias).unwrap();
    let sum=alias.iter().fold(0u16,|s,&b|(((s&1)<<7)+(s>>1)+u16::from(b))&255);
    let mut units=Vec::new();
    for (index,e) in raw[..i*32].rchunks_exact(32).enumerate(){
        assert_eq!(e[0]&0x3f,(index+1) as u8);
        assert_eq!(&e[11..14],&[15,0,sum as u8]);
        assert_eq!(&e[26..28],&[0,0]);
        for field in [&e[1..11],&e[14..26],&e[28..32]]{
            units.extend(field.chunks_exact(2).map(|p|u16::from_le_bytes([p[0],p[1]])));
        }
        if e[0]&0x40!=0{
            if let Some(end)=units.iter().position(|&x|x==0){
                assert!(units[end+1..].iter().all(|&x|x==0xffff));
                units.truncate(end);
            }
            return String::from_utf16(&units).unwrap();
        }
    }
    panic!("missing VFAT name");
}

#[test]
fn folder_disk_vfat_names_keep_dos_aliases_and_write_back(){
    let dir=scratch("vfat");
    let file=dir.join("Sample report.txt");
    // Reserve this name before the host can assign it as an NTFS alias.
    std::fs::write(dir.join("SAMPLE~1.TXT"),b"reserved").unwrap();
    std::fs::write(&file,b"old").unwrap();
    let sub=dir.join("Mixed Folder");
    std::fs::create_dir(&sub).unwrap();
    for i in 0..20{
        std::fs::write(sub.join(format!("{i:02} pitkä tiedosto.txt")),[i as u8]).unwrap();
    }
    let built=build(&dir).unwrap();
    let mut v=Volume::new(built.image);
    let root=&v.image[v.root..v.data];
    assert_eq!(visible_name(root,b"SAMPLE~2TXT"),"Sample report.txt");
    assert_eq!(visible_name(root,b"MIXEDF~1   "),"Mixed Folder");
    let e=root.chunks_exact(32).find(|e|e[11]==0x10).unwrap();
    let c=usize::from(u16::from_le_bytes([e[26],e[27]]));
    assert_eq!(v.fat_get(c),c as u16+1);
    let at=v.data+(c-2)*v.unit;
    assert_eq!(visible_name(&v.image[at..at+62*32],b"19PITK~1TXT"),"19 pitkä tiedosto.txt");
    v.put_root(b"SAMPLE~2TXT",b"new");
    assert!(write_back(&v.image,&built.snapshot).unwrap().starts_with("1 changed and 0 new"));
    assert_eq!(std::fs::read(file).unwrap(),b"new");
    assert_eq!(std::fs::read(dir.join("SAMPLE~1.TXT")).unwrap(),b"reserved");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn vfat_slots_handle_exact_lengths_and_split_utf16(){
    for name in ["a".repeat(13),"a".repeat(26),"a".repeat(255),format!("{}🚀","a".repeat(12))]{
        let units:Vec<_>=name.encode_utf16().collect();
        let alias=b"LONGNA~1TXT";
        let mut slots=Vec::new();
        append_long_name(&mut slots,&units,alias);
        assert_eq!(slots.len(),units.len().div_ceil(13));
        slots.push(entry(alias,0x20,0,0,0,0));
        assert_eq!(visible_name(&slots.concat(),alias),name);
    }
}

#[test]
fn build_with_cylinders_keeps_exact_snapshot_geometry_and_rejects_overflow(){
    let dir=scratch("exact-cyls");
    std::fs::write(dir.join("small.txt"),b"hello").unwrap();
    let expected_bytes=70*CYLINDER*SECTOR;
    let first=build_with_cylinders(&dir,Some(70)).unwrap();
    assert_eq!(first.image.len(),expected_bytes);

    std::fs::write(dir.join("added.bin"),vec![0x5au8;2*1024*1024]).unwrap();
    let second=build_with_cylinders(&dir,Some(70)).unwrap();
    assert_eq!(second.image.len(),expected_bytes);
    assert_eq!(
        write_back(&second.image,&second.snapshot).unwrap(),
        "0 changed and 0 new files copied back, 0 new directories"
    );

    std::fs::write(dir.join("too_big.bin"),vec![0x33u8;3*1024*1024]).unwrap();
    let err=build_with_cylinders(&dir,Some(5)).unwrap_err();
    assert!(err.contains("no longer fit the snapshot's 5-cylinder"),"{err}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn folder_watch_detects_host_changes_without_touching_guest_disk(){
    use std::time::Duration;
    let dir=scratch("watch");
    let file=dir.join("old.txt");
    std::fs::write(&file,b"old").unwrap();
    let (disk,_)=FolderDisk::create(&dir).unwrap();
    let baseline=host_inventory(&dir).unwrap();
    let original=std::fs::read(&disk.image).unwrap();
    let(tx,rx)=std::sync::mpsc::channel();
    let observer=FolderWatch::start(dir.clone(),baseline.clone(),Duration::from_millis(10),
        move|result|{tx.send(result).unwrap();}).unwrap();
    std::fs::write(&file,b"host edit").unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(),Ok(()));
    drop(observer);
    assert_ne!(host_inventory(&dir).unwrap(),baseline);
    let after=host_inventory(&dir).unwrap();
    std::fs::rename(&file,dir.join("renamed.txt")).unwrap();
    assert_ne!(host_inventory(&dir).unwrap(),after);
    assert_eq!(std::fs::read(&disk.image).unwrap(),original);
    // The following fresh disk (after the original session finishes) sees
    // the host rename. The mounted image was never refreshed in place.
    disk.finish().unwrap();
    let fresh=build(&dir).unwrap();
    assert!(fresh.snapshot.files.values().any(|(path,_,_)|path.ends_with("renamed.txt")));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn folder_conflict_retains_guest_recovery_image(){
    let dir=scratch("conflict-recovery");
    let file=dir.join("edit.txt");
    std::fs::write(&file,b"original").unwrap();
    let(disk,_)=FolderDisk::create(&dir).unwrap();
    let path=disk.image.clone();
    let mut volume=Volume::new(std::fs::read(&path).unwrap());
    volume.put_root(b"EDIT    TXT",b"guest edit");
    volume.put_root(b"NEW     TXT",b"new guest file");
    std::fs::write(&path,&volume.image).unwrap();
    std::fs::write(&file,b"host edit").unwrap();
    let report=disk.finish().unwrap();
    assert!(report.contains("not overwritten")&&report.contains("temporary disk image kept at"),"{report}");
    assert_eq!(std::fs::read(&file).unwrap(),b"host edit");
    assert_eq!(std::fs::read(dir.join("new.txt")).unwrap(),b"new guest file");
    assert_eq!(std::fs::read(&path).unwrap(),volume.image);
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}
