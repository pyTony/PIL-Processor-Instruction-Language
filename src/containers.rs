//! Read-only FAT16 and ZIP imports with bounded expansion and safe new-directory extraction.
use std::{collections::BTreeSet,fmt::Write as _,io::Read,path::{Path,PathBuf}};
pub const MAX_ENTRY:usize=16*1024*1024;
const MAX_INPUT:usize=64*1024*1024;
const MAX_TOTAL:usize=128*1024*1024;
const MAX_FILES:usize=8192;
#[derive(Clone,Debug)]
pub struct Entry{pub path:String,pub bytes:Vec<u8>}
#[derive(Debug)]
pub struct Archive{pub files:Vec<Entry>,pub notes:Vec<String>,total:usize,names:BTreeSet<String>}
impl Archive{
    fn new()->Self{Self{files:Vec::new(),notes:Vec::new(),total:0,names:BTreeSet::new()}}
    fn add(&mut self,path:String,bytes:Vec<u8>)->Result<(),String>{
        let path=safe_name(&path)?;
        if bytes.len()>MAX_ENTRY||self.total+bytes.len()>MAX_TOTAL||self.files.len()>=MAX_FILES{return Err("container expansion exceeds entry/total/file limits".into());}
        if !self.names.insert(path.to_ascii_lowercase()){return Err(format!("duplicate/case-aliased container path: {path}"));}
        self.total+=bytes.len();self.files.push(Entry{path,bytes});Ok(())
    }
}
fn u16(b:&[u8],at:usize)->Result<u16,String>{let s=b.get(at..at+2).ok_or("truncated container word")?;Ok(u16::from_le_bytes(s.try_into().unwrap()))}
fn u32(b:&[u8],at:usize)->Result<u32,String>{let s=b.get(at..at+4).ok_or("truncated container dword")?;Ok(u32::from_le_bytes(s.try_into().unwrap()))}
fn range(b:&[u8],at:usize,n:usize)->Result<&[u8],String>{b.get(at..at.checked_add(n).ok_or("container offset overflow")?).ok_or_else(||"container span outside file".into())}
pub(crate) fn device_name(part:&str)->bool{
    let device=part.split('.').next().unwrap_or("").trim_end_matches(' ').to_ascii_uppercase();
    ["CON","PRN","AUX","NUL"].contains(&device.as_str())||(device.len()==4&&(device.as_bytes().starts_with(b"COM")||device.as_bytes().starts_with(b"LPT"))&&matches!(device.as_bytes()[3],b'1'..=b'9'))
}

pub(crate) fn safe_name(name:&str)->Result<String,String>{
    let s=name.replace('\\',"/");
    if s.is_empty()||s.starts_with('/')||s.len()>1024{return Err("invalid container path".into());}
    for part in s.split('/'){
        if part.is_empty()||part=="."||part==".."||(part.ends_with('.')||part.ends_with(' '))||part.chars().any(|c|c.is_control()||"<>:\"|?*".contains(c))||device_name(part){
            return Err(format!("unsafe/unsupported container path: {name:?}"));
        }
    }Ok(s)
}
pub fn crc32(data:&[u8])->u32{let mut crc=!0u32;for &b in data{crc^=u32::from(b);for _ in 0..8{crc=(crc>>1)^if crc&1!=0{0xedb88320}else{0};}}!crc}
fn zip(data:&[u8])->Result<Archive,String>{
    if data.len()<22{return Err("truncated ZIP".into());}
    let eocd=(data.len().saturating_sub(65557)..=data.len()-22).rev().find(|&n|data[n..].starts_with(b"PK\x05\x06")&&u16(data,n+20).is_ok_and(|c|n+22+usize::from(c)==data.len())).ok_or("ZIP end directory missing")?;
    if u16(data,eocd+4)?!=0||u16(data,eocd+6)?!=0||u16(data,eocd+8)?!=u16(data,eocd+10)?{return Err("multi-disk ZIP is not supported".into());}
    let count=usize::from(u16(data,eocd+10)?);let length=u32(data,eocd+12)?as usize;let start=u32(data,eocd+16)?as usize;
    if count>=65535||count>MAX_FILES||start.checked_add(length)!=Some(eocd){return Err("ZIP64/nonstandard directory layout is not supported".into());}
    let mut at=start;let mut archive=Archive::new();
    for _ in 0..count{
        if !range(data,at,46)?.starts_with(b"PK\x01\x02"){return Err("invalid ZIP central record".into());}
        let flags=u16(data,at+8)?;let method=u16(data,at+10)?;let crc=u32(data,at+16)?;
        let compressed=u32(data,at+20)?as usize;let size=u32(data,at+24)?as usize;
        let n=usize::from(u16(data,at+28)?);let extra=usize::from(u16(data,at+30)?);let comment=usize::from(u16(data,at+32)?);
        if flags&1!=0||flags&0x40!=0{return Err("encrypted ZIP is not supported".into());}
        if u16(data,at+34)?!=0||compressed==u32::MAX as usize||size==u32::MAX as usize{return Err("ZIP64/multi-disk entry is not supported".into());}
        if (u32(data,at+38)?>>16)&0xf000==0xa000{return Err("ZIP symbolic links are not extracted".into());}
        let namebytes=range(data,at+46,n)?;
        if flags&0x800==0&&!namebytes.is_ascii(){return Err("non-ASCII legacy ZIP filenames are not supported".into());}
        let name=std::str::from_utf8(namebytes).map_err(|_|"invalid ZIP UTF8 filename")?;
        let local=u32(data,at+42)?as usize;at=at.checked_add(46+n+extra+comment).ok_or("ZIP directory overflow")?;
        if at>eocd{return Err("ZIP central directory crosses boundary".into());}
        if name.ends_with('/')||name.ends_with('\\'){safe_name(name.trim_end_matches(|c|c=='/'||c=='\\'))?;continue;}
        let name=safe_name(name)?;
        if size>MAX_ENTRY||archive.total+size>MAX_TOTAL{return Err("ZIP expansion limit exceeded".into());}
        if !range(data,local,30)?.starts_with(b"PK\x03\x04")||u16(data,local+6)?!=flags||u16(data,local+8)?!=method{return Err("ZIP local/central header mismatch".into());}
        let ln=usize::from(u16(data,local+26)?);let le=usize::from(u16(data,local+28)?);
        if range(data,local+30,ln)?!=namebytes{return Err("ZIP local/central filename mismatch".into());}
        if flags&8==0&&(u32(data,local+14)?!=crc||u32(data,local+18)?as usize!=compressed||u32(data,local+22)?as usize!=size){return Err("ZIP local/central size or CRC mismatch".into());}
        let payload=local.checked_add(30+ln+le).ok_or("ZIP local offset overflow")?;
        if payload.checked_add(compressed).is_none_or(|end|end>start){return Err("ZIP payload crosses directory boundary".into());}
        let input=range(data,payload,compressed)?;
        let bytes=match method{0=>{if compressed!=size{return Err("ZIP stored-size mismatch".into());}input.to_vec()},8=>super::inflate::decode(input,size)?,_=>return Err(format!("ZIP compression method {method} is unsupported (use stored/deflate)"))};
        if crc32(&bytes)!=crc{return Err(format!("ZIP CRC32 mismatch: {name}"));}archive.add(name,bytes)?;
    }
    if at!=eocd{return Err("ZIP central directory size mismatch".into());}Ok(archive)
}
// Borrowed slice adapter keeps archive imports zero-copy at the input boundary.
use pil_pc::storage::Storage;
struct SliceStorage<'a>(&'a [u8]);
impl Storage for SliceStorage<'_>{
    fn len(&self)->u64{self.0.len() as u64}
    fn read_at(&self,offset:u64,buf:&mut[u8])->std::io::Result<()>{
        let at=usize::try_from(offset).map_err(|_|std::io::ErrorKind::InvalidInput)?;
        let bytes=at.checked_add(buf.len()).and_then(|end|self.0.get(at..end)).ok_or(std::io::ErrorKind::UnexpectedEof)?;
        buf.copy_from_slice(bytes);Ok(())
    }
    fn write_at(&mut self,_:u64,_:&[u8])->std::io::Result<()>{Err(std::io::ErrorKind::PermissionDenied.into())}
    fn flush(&mut self)->std::io::Result<()>{Ok(())}
}
fn storage_range(data:&dyn Storage,at:usize,n:usize)->Result<Vec<u8>,String>{
    let end=at.checked_add(n).ok_or("container offset overflow")?;
    if end as u64>data.len(){return Err("container span outside file".into());}
    let mut bytes=vec![0;n];data.read_at(at as u64,&mut bytes).map_err(|e|e.to_string())?;Ok(bytes)
}
fn vfat_checksum(short_raw:&[u8;11])->u8{
    short_raw.iter().fold(0u8,|sum,&b|sum.rotate_right(1).wrapping_add(b))
}
#[derive(Default)]
struct VfatLfn{expected_seq:u8,checksum:u8,chunks:Vec<(u8,[u16;13])>}
impl VfatLfn{
    fn reset(&mut self){self.expected_seq=0;self.checksum=0;self.chunks.clear();}
    fn push(&mut self,e:&[u8]){
        if e[11]&0x3f!=0x0f||e[12]!=0||e[26]!=0||e[27]!=0{self.reset();return;}
        let ord=e[0];let seq=ord&0x1f;let last=ord&0x40!=0;
        if !(1..=20).contains(&seq){self.reset();return;}
        if last{
            self.reset();
            self.checksum=e[13];
            self.expected_seq=seq;
        }else if self.expected_seq==0||seq!=self.expected_seq||e[13]!=self.checksum{
            self.reset();return;
        }
        let mut units=[0u16;13];
        let mut at=0;
        for span in [1..11,14..26,28..32]{
            for pair in e[span].chunks_exact(2){
                units[at]=u16::from_le_bytes([pair[0],pair[1]]);at+=1;
            }
        }
        self.chunks.push((seq,units));
        self.expected_seq=seq-1;
    }
    fn take(&mut self,short_raw:&[u8;11])->Option<String>{
        if self.chunks.is_empty()||self.expected_seq!=0||self.checksum!=vfat_checksum(short_raw){
            self.reset();return None;
        }
        let mut chunks=std::mem::take(&mut self.chunks);
        self.reset();
        chunks.sort_by_key(|(seq,_)|*seq);
        let mut utf16=Vec::with_capacity(chunks.len()*13);
        'outer: for (_,units) in chunks{
            for u in units{
                if u==0{break 'outer;}
                utf16.push(u);
            }
        }
        while utf16.last()==Some(&0xffff){utf16.pop();}
        let name=String::from_utf16(&utf16).ok()?;
        let name=name.trim_end_matches([' ','.']).to_string();
        if name.is_empty()||matches!(name.as_str(),"."|"..")||name.contains('/')||name.contains('\\'){
            return None;
        }
        Some(name)
    }
}
fn short_display(raw:&[u8;11])->Option<String>{
    if !raw.is_ascii(){return None;}
    let base=std::str::from_utf8(&raw[..8]).ok()?.trim_end();
    let ext=std::str::from_utf8(&raw[8..11]).ok()?.trim_end();
    if base=="."||base==".."{return None;}
    Some(if ext.is_empty(){base.to_string()}else{format!("{base}.{ext}")})
}
struct Fat<'a>{data:&'a dyn Storage,fat:Vec<u8>,cluster_base:usize,unit:usize,clusters:usize,fat16:bool,dirs:BTreeSet<usize>,archive:Archive}
impl Fat<'_>{
    fn chain(&self,c:usize)->Result<Vec<u8>,String>{self.limited_chain(c,MAX_ENTRY)}
    fn limited_chain(&self,mut c:usize,limit:usize)->Result<Vec<u8>,String>{
        let mut seen=BTreeSet::new();let mut out=Vec::new();
        let eoc=if self.fat16{0xfff8}else{0xff8};
        while c<eoc{
            if c<2||c>=self.clusters+2||!seen.insert(c){return Err("invalid/looped FAT16 cluster chain".into());}
            if out.len()+self.unit>limit{return Err("FAT16 chain exceeds entry limit".into());}
            let start=out.len();out.resize(start+self.unit,0);self.data.read_at((self.cluster_base+(c-2)*self.unit) as u64,&mut out[start..]).map_err(|e|e.to_string())?;
            c=if self.fat16{usize::from(u16(&self.fat,c*2)?)}else{let w=u16(&self.fat,c+c/2)?;usize::from(if c&1!=0{w>>4}else{w&0x0fff})};
        }Ok(out)
    }
    fn walk(&mut self,raw:&[u8],prefix:&str,depth:usize)->Result<(),String>{
        if depth>32{return Err("FAT16 directory depth limit exceeded".into());}
        let mut lfn=VfatLfn::default();
        for e in raw.chunks_exact(32){
            if e[0]==0{break;}
            if e[0]==0xe5{lfn.reset();continue;}
            if e[11]&0x3f==0x0f{lfn.push(e);continue;}
            if e[11]&8!=0{lfn.reset();continue;}
            let mut short_raw=[0u8;11];short_raw.copy_from_slice(&e[..11]);
            let long_name=lfn.take(&short_raw);
            if short_raw[0]==5{short_raw[0]=0xe5;}
            if short_raw[0]==b'.'{continue;}
            let name=match long_name.filter(|n|safe_name(n).is_ok()){
                Some(long)=>long,
                None=>short_display(&short_raw).ok_or("non-ASCII FAT short names are not supported")?,
            };
            let path=safe_name(&format!("{prefix}{name}"))?;
            let cluster=usize::from(u16(e,26)?);let size=u32(e,28)?as usize;
            if e[11]&16!=0{
                if self.dirs.len()>=MAX_FILES||!self.dirs.insert(cluster){return Err("FAT16 directory loop/count limit".into());}
                let contents=self.chain(cluster)?;self.walk(&contents,&format!("{path}/"),depth+1)?;
            }else{
                if size>MAX_ENTRY{return Err("FAT16 file exceeds entry limit".into());}
                let mut bytes=if cluster==0&&size==0{Vec::new()}else{self.chain(cluster)?};
                if bytes.len()<size{return Err("FAT16 chain shorter than directory size".into());}bytes.truncate(size);self.archive.add(path,bytes)?;
            }
        }Ok(())
    }
}
/// A FAT12 or FAT16 volume's metadata: the walker over its clusters, the root
/// directory span and the volume's offset in the image.
fn fat_volume(data:&dyn Storage)->Result<(Fat<'_>,usize,usize,usize),String>{
    let header=storage_range(data,0,512)?;let header=header.as_slice();
    let superfloppy=u16(header,11)?==512&&u16(header,17)?!=0&&u16(header,22)?!=0;
    let floppy_bpb=superfloppy&&matches!(header.first(),Some(0xeb|0xe9))&&matches!(header.get(21),Some(0xf0|0xf8..=0xff));
    if range(header,510,2)?!=b"\x55\xaa"&&!floppy_bpb{return Err("image has no DOS boot signature".into());}
    let mut base=0;let mut partition_end=usize::try_from(data.len()).map_err(|_|"image too large for host")?;
    // A valid FAT12/FAT16 superfloppy BPB has no partition table requirement.
    if !superfloppy{
        let mut found=None;
        for i in 0..4{let e=range(header,446+i*16,16)?;if matches!(e[4],1|4|6|0x0e){let start=(u32(e,8)?as usize).checked_mul(512).ok_or("partition start overflow")?;let bytes=(u32(e,12)?as usize).checked_mul(512).ok_or("partition size overflow")?;found=Some((start,start.checked_add(bytes).ok_or("partition overflow")?));break;}}
        let(s,end)=found.ok_or("no supported FAT12/FAT16 partition;FAT32/ISO are not implemented")?;base=s;partition_end=end;
        if partition_end as u64>data.len(){return Err("FAT16 partition extends beyond image".into());}
    }
    let boot=storage_range(data,base,512)?;let b=boot.as_slice();if (b[510..512]!=[0x55,0xaa]&&!floppy_bpb)||u16(b,11)?!=512{return Err("invalid FAT16 boot sector".into());}
    let unit=usize::from(b[13])*512;let reserved=usize::from(u16(b,14)?);let nf=usize::from(b[16]);let roots=usize::from(u16(b,17)?);let spf=usize::from(u16(b,22)?);
    let total=if u16(b,19)?==0{u32(b,32)?as usize}else{usize::from(u16(b,19)?)};
    if unit==0||!unit.is_power_of_two()||unit>65536||reserved==0||!(1..=2).contains(&nf)||roots==0||spf==0{return Err("invalid/unsupported FAT16 BPB".into());}
    let volume_end=base.checked_add(total.checked_mul(512).ok_or("FAT size overflow")?).ok_or("FAT volume overflow")?;
    if volume_end>partition_end{return Err("FAT16 volume extends beyond partition".into());}
    let fat_start=base.checked_add(reserved*512).ok_or("FAT offset overflow")?;let fat_end=fat_start.checked_add(nf*spf*512).ok_or("FAT offset overflow")?;
    if fat_end>volume_end{return Err("FAT metadata exceeds volume".into());}
    let fat=storage_range(data,fat_start,spf*512)?;
    if nf==2&&fat!=storage_range(data,fat_start+spf*512,spf*512)?{return Err("FAT16 copies disagree".into());}
    let root_start=fat_start+nf*spf*512;let root_bytes=((roots*32+511)/512)*512;let cluster_base=root_start.checked_add(root_bytes).ok_or("root offset overflow")?;
    let clusters=volume_end.checked_sub(cluster_base).ok_or("FAT16 metadata exceeds volume")?/unit;
    let fat16=if (1..4085).contains(&clusters)&&fat.len()>=((clusters+2)*3).div_ceil(2){false}
        else if (4085..65525).contains(&clusters)&&fat.len()/2>=clusters+2{true}
        else{return Err("not a valid FAT12/FAT16 cluster layout".into());};
    Ok((Fat{data,fat,cluster_base,unit,clusters,fat16,dirs:BTreeSet::new(),archive:Archive::new()},root_start,roots*32,base))
}
fn fat16(data:&[u8])->Result<Archive,String>{
    let storage=SliceStorage(data);let(mut fs,root_start,root_len,base)=fat_volume(&storage)?;
    fs.walk(&storage_range(&storage,root_start,root_len)?,"",0)?;fs.archive.notes.push(format!("FAT16 volume at LBA {}; {} files before package expansion",base/512,fs.archive.files.len()));Ok(fs.archive)
}
/// One directory entry of a FAT volume as DOS returns it from a search.
#[derive(Clone,Debug)]
pub struct FatEntry{pub name:[u8;11],pub long_name:Option<String>,pub attr:u8,pub time:u16,pub date:u16,pub size:u32,pub node:FatNode}
/// A subdirectory (index into `FatTree::dirs`) or a file (into `FatTree::files`).
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum FatNode{Dir(usize),File(usize)}
/// A FAT16 volume's directories (the root first), file contents, volume
/// label, cluster size in sectors and cluster count. `.` and `..` are left out.
#[derive(Debug)]
pub struct FatTree{lazy:Option<LazyFat>,pub dirs:Vec<Vec<FatEntry>>,pub files:Vec<std::sync::Arc<Vec<u8>>>,pub label:Option<[u8;11]>,pub sectors_per_cluster:u16,pub clusters:u16,pub media_descriptor:u8}
#[derive(Debug)]
struct LazyFat {
    storage:pil_pc::storage::FileStorage,
    fat:Vec<u8>,cluster_base:usize,unit:usize,clusters:usize,fat16:bool,
    entries:Vec<(usize,u32)>,
}
impl FatTree{
    /// Construct a fully memory-backed tree, for existing test fixtures and
    /// callers that already own validated FAT directory entries and bytes.
    /// Unlike a mounted image it never performs host disk I/O.
    #[cfg(test)]
    pub(crate) fn from_memory(
        dirs:Vec<Vec<FatEntry>>,files:Vec<std::sync::Arc<Vec<u8>>>,
        label:Option<[u8;11]>,sectors_per_cluster:u16,clusters:u16,
    )->Self {
        Self{lazy:None,dirs,files,label,sectors_per_cluster,clusters,media_descriptor:0xf8}
    }
    /// Mounted images load only the requested file, within the per-file budget.
    pub(crate) fn file(&self,index:usize)->Result<std::sync::Arc<Vec<u8>>,String>{
        if let Some(lazy)=&self.lazy{
            let &(cluster,size)=lazy.entries.get(index).ok_or("missing FAT file data")?;
            if size as usize>MAX_ENTRY{return Err("FAT file exceeds entry limit".into());}
            let fs=Fat{data:&lazy.storage,fat:lazy.fat.clone(),cluster_base:lazy.cluster_base,unit:lazy.unit,clusters:lazy.clusters,fat16:lazy.fat16,dirs:BTreeSet::new(),archive:Archive::new()};
            let mut bytes=if cluster==0&&size==0{Vec::new()}else{fs.chain(cluster)?};
            if bytes.len()<size as usize{return Err("FAT chain shorter than directory size".into());}
            bytes.truncate(size as usize);return Ok(std::sync::Arc::new(bytes));
        }
        self.files.get(index).cloned().ok_or_else(||"missing FAT file data".into())
    }
    /// Whether any directory entry in the mounted tree carries a VFAT long name.
    pub fn has_lfn(&self)->bool{
        self.dirs.iter().any(|dir|dir.iter().any(|e|e.long_name.is_some()))
    }
    /// Read from an already-validated mounted tree without reopening the image.
    pub(crate) fn read_entry(&self,path:&str)->Result<std::sync::Arc<Vec<u8>>,String>{
        let path=safe_name(path)?;
        let mut parts=path.split('/').peekable();let mut directory=0;
        while let Some(part)=parts.next(){
            let entry=self.dirs.get(directory).and_then(|entries|entries.iter().find(|entry|{
                let base=String::from_utf8_lossy(&entry.name[..8]);
                let ext=String::from_utf8_lossy(&entry.name[8..]);
                let name=if ext.trim_end().is_empty(){base.trim_end().to_string()}else{format!("{}.{}",base.trim_end(),ext.trim_end())};
                name.eq_ignore_ascii_case(part)||entry.long_name.as_deref().is_some_and(|l|l.eq_ignore_ascii_case(part))
            })).ok_or_else(||format!("file not found in container: {path}"))?;
            match entry.node{
                FatNode::Dir(child) if parts.peek().is_some()=>directory=child,
                FatNode::File(index) if parts.peek().is_none()=>return self.file(index),
                _=>return Err(format!("not a file in container: {path}")),
            }
        }
        Err(format!("file not found in container: {path}"))
    }
}
pub fn fat16_tree(data:&[u8])->Result<FatTree,String>{
    fat_tree_with_limits(data,MAX_ENTRY,MAX_TOTAL)
}
/// Folder disks have a separate file budget. Keep ordinary image and
/// archive imports at their original expansion limits.
pub(crate) fn fat_tree_with_limits(data:&[u8],file_limit:usize,total_limit:usize)->Result<FatTree,String>{
    let storage=SliceStorage(data);fat_tree_from_storage(&storage,file_limit,total_limit)
}
/// Bounded eager tree import over random-access storage; lazy mounting follows separately.
pub(crate) fn fat_tree_from_storage(data:&dyn Storage,file_limit:usize,total_limit:usize)->Result<FatTree,String>{
    build_tree(data,file_limit,total_limit,None)
}
/// Open a read-only mounted image without reading its file payloads.
pub(crate) fn mount_fat(path:&Path)->Result<FatTree,String>{
    let storage=pil_pc::storage::FileStorage::open(path,false).map_err(|e|e.to_string())?;
    let mut entries=Vec::new();
    let mut tree=build_tree(&storage,MAX_ENTRY,MAX_TOTAL,Some(&mut entries))?;
    let(fs,_,_,_)=fat_volume(&storage)?;
    let (fat,cluster_base,unit,clusters,fat16)=(fs.fat,fs.cluster_base,fs.unit,fs.clusters,fs.fat16);
    tree.lazy=Some(LazyFat{storage,fat,cluster_base,unit,clusters,fat16,entries});Ok(tree)
}
fn build_tree(data:&dyn Storage,file_limit:usize,total_limit:usize,mut lazy:Option<&mut Vec<(usize,u32)>>)->Result<FatTree,String>{
    let(fs,root_start,root_len,_)=fat_volume(data)?;
    let mut tree=FatTree{lazy:None,dirs:Vec::new(),files:Vec::new(),label:None,sectors_per_cluster:(fs.unit/512)as u16,clusters:fs.clusters.min(0xffff)as u16,media_descriptor:fs.fat[0]};
    let(mut pending,mut seen,mut total)=(vec![(storage_range(data,root_start,root_len)?,0usize)],BTreeSet::new(),0usize);
    tree.dirs.push(Vec::new());
    while let Some((raw,index))=pending.pop(){
        let mut lfn=VfatLfn::default();
        for e in raw.chunks_exact(32){
            if e[0]==0{break;}
            if e[0]==0xe5{lfn.reset();continue;}
            if e[11]&0x3f==0x0f{lfn.push(e);continue;}
            let mut short_raw=[0u8;11];short_raw.copy_from_slice(&e[..11]);
            let long_name=lfn.take(&short_raw);
            let mut name=short_raw;if name[0]==5{name[0]=0xe5;}
            if e[11]&8!=0{if index==0&&tree.label.is_none(){tree.label=Some(name);}continue;}
            if name[0]==b'.'{continue;}
            let(attr,time,date,cluster,size)=(e[11],u16(e,22)?,u16(e,24)?,usize::from(u16(e,26)?),u32(e,28)?);
            let node=if attr&16!=0{
                if tree.dirs.len()>=MAX_FILES||!seen.insert(cluster){return Err("FAT16 directory loop/count limit".into());}
                tree.dirs.push(Vec::new());pending.push((fs.chain(cluster)?,tree.dirs.len()-1));FatNode::Dir(tree.dirs.len()-1)
            }else if let Some(entries)=lazy.as_deref_mut(){
                if entries.len()>=MAX_FILES{return Err("FAT file count limit".into());}
                entries.push((cluster,size));FatNode::File(entries.len()-1)
            }else{
                if size as usize>file_limit||tree.files.len()>=MAX_FILES{return Err("FAT16 file exceeds entry/count limit".into());}
                let mut bytes=if cluster==0&&size==0{Vec::new()}else{fs.limited_chain(cluster,file_limit)?};
                if bytes.len()<size as usize{return Err("FAT16 chain shorter than directory size".into());}bytes.truncate(size as usize);
                total+=bytes.len();if total>total_limit{return Err("FAT16 volume exceeds total size limit".into());}
                tree.files.push(std::sync::Arc::new(bytes));FatNode::File(tree.files.len()-1)
            };
            tree.dirs[index].push(FatEntry{name,long_name,attr,time,date,size:if attr&16!=0{0}else{size},node});
        }
    }
    Ok(tree)
}
/// Reads an image file whole, within the container input limit.
pub fn read_image(path:&Path)->Result<Vec<u8>,String>{
    let file=std::fs::File::open(path).map_err(|e|e.to_string())?;let mut data=Vec::new();file.take((MAX_INPUT+1)as u64).read_to_end(&mut data).map_err(|e|e.to_string())?;
    if data.len()>MAX_INPUT{return Err("container exceeds 64 MiB input limit".into());}Ok(data)
}
pub fn parse(data:&[u8],is_zip:bool)->Result<Archive,String>{
    if data.len()>MAX_INPUT{return Err("container exceeds 64 MiB input limit".into());}
    let mut archive=if is_zip{zip(data)?}else{fat16(data)?};
    // Exactly one nested package level. Keep original ZIP bytes as well.
    let originals=archive.files.len();
    for i in 0..originals{if !archive.files[i].path.to_ascii_lowercase().ends_with(".zip"){continue;}
        match zip(&archive.files[i].bytes){
            Ok(nested)=>{let prefix=format!("{}.contents/",archive.files[i].path);for e in nested.files{archive.add(format!("{prefix}{}",e.path),e.bytes)?;}},
            Err(e)=>archive.notes.push(format!("ZIP package not expanded:{}:{e}",archive.files[i].path)),
        }
    }Ok(archive)
}
pub fn open(path:&Path)->Result<Option<Archive>,String>{
    let ext=path.extension().and_then(|x|x.to_str()).unwrap_or("").to_ascii_lowercase();
    if !["img","ima","zip"].contains(&ext.as_str()){return Ok(None);}
    let file=std::fs::File::open(path).map_err(|e|e.to_string())?;let mut data=Vec::new();file.take((MAX_INPUT+1)as u64).read_to_end(&mut data).map_err(|e|e.to_string())?;
    parse(&data,ext=="zip").map(Some)
}
pub fn executable(path:&str)->bool{let lower=path.to_ascii_lowercase();lower.ends_with(".com")||lower.ends_with(".exe")}
pub fn split_container_path(path:&str)->Option<(&str,&str)>{
    let mut parts=path.splitn(2,"::");
    let container=parts.next()?;let inner=parts.next()?;
    if inner.is_empty(){return None;}Some((container,inner))
}
pub fn read_entry(container:&Path,inner_path:&str)->Result<Vec<u8>,String>{
    // Keep nested archive support for ordinary inputs. Larger FAT images
    // use the same read-only, on-demand file access as mounted DOS drives.
    if container.extension().and_then(|e|e.to_str()).is_some_and(|e|
        e.eq_ignore_ascii_case("img")||e.eq_ignore_ascii_case("ima"))
        &&container.metadata().map_err(|e|e.to_string())?.len()>MAX_INPUT as u64{
        let bytes=mount_fat(container)?.read_entry(inner_path)?;
        return Ok(std::sync::Arc::unwrap_or_clone(bytes));
    }
    let a=open(container)?.ok_or("use .img/.ima FAT16 image or .zip archive")?;
    let target=safe_name(inner_path)?;
    for e in a.files{
        if e.path.eq_ignore_ascii_case(&target){return Ok(e.bytes);}
    }
    // For FAT images, fall back to tree lookup so 8.3 aliases still resolve when VFAT LFNs are present.
    if container.extension().and_then(|e|e.to_str()).is_some_and(|e|
        e.eq_ignore_ascii_case("img")||e.eq_ignore_ascii_case("ima")){
        let data=read_image(container)?;
        if let Ok(bytes)=fat16_tree(&data).and_then(|t|t.read_entry(inner_path)){
            return Ok(std::sync::Arc::unwrap_or_clone(bytes));
        }
    }
    Err(format!("file not found in container: {inner_path}"))
}
pub fn listing(path:&Path)->Result<String,String>{listing_filtered(path,true)}
pub fn listing_all(path:&Path)->Result<String,String>{listing_filtered(path,false)}
fn listing_filtered(path:&Path,exec_only:bool)->Result<String,String>{
    let a=open(path)?.ok_or("use .img/.ima FAT16 image or .zip archive")?;let mut s=String::new();
    for n in &a.notes{writeln!(s,"NOTE {n}").unwrap();}
    writeln!(s,"CONTAINER {}: {} files, {} executable candidates",path.display(),a.files.len(),a.files.iter().filter(|e|executable(&e.path)).count()).unwrap();
    for e in &a.files{if !exec_only||executable(&e.path){writeln!(s,"{:>9} {}",e.bytes.len(),e.path).unwrap();}}Ok(s)
}
pub fn extract(path:&Path,destination:&Path)->Result<String,String>{
    let a=open(path)?.ok_or("use .img/.ima FAT16 image or .zip archive")?;
    // Validate file/directory prefix conflicts before creating anything.
    for e in &a.files{let mut p=PathBuf::from(&e.path);while p.pop(){if a.names.contains(&p.to_string_lossy().replace('\\',"/").to_ascii_lowercase()){return Err("container file/directory conflict".into());}}}
    std::fs::create_dir(destination).map_err(|e|format!("extraction requires a new destination directory:{e}"))?;
    for e in &a.files{let target=destination.join(&e.path);if let Some(parent)=target.parent(){std::fs::create_dir_all(parent).map_err(|e|e.to_string())?;}
        use std::io::Write;let mut file=std::fs::OpenOptions::new().write(true).create_new(true).open(&target).map_err(|e|e.to_string())?;file.write_all(&e.bytes).map_err(|e|e.to_string())?;}
    let mut s=format!("Extracted {} files to {} (original paths;ZIP packages under .zip.contents)\n",a.files.len(),destination.display());for n in a.notes{writeln!(s,"NOTE {n}").unwrap();}Ok(s)
}
/// Copy the visible FAT directory tree to a new host directory for writable DOS access.
/// This deliberately does not expand ZIP files or recreate disk-level metadata.
pub fn extract_drive(path:&Path,destination:&Path)->Result<String,String>{
    let data=read_image(path)?;
    let tree=fat16_tree(&data)?;
    let mut paths=Vec::new();
    let mut seen=BTreeSet::new();
    let mut pending=vec![(0usize,String::new())];
    while let Some((index,prefix))=pending.pop(){
        for entry in &tree.dirs[index]{
            let name=match entry.long_name.as_deref().filter(|n|!n.contains('/')&&!n.contains('\\')&&safe_name(n).is_ok()){
                Some(long)=>long.to_string(),
                None=>{
                    if !entry.name.is_ascii(){return Err("non-ASCII FAT short names cannot be copied to a host drive".into());}
                    let base=std::str::from_utf8(&entry.name[..8]).unwrap().trim_end();
                    let ext=std::str::from_utf8(&entry.name[8..]).unwrap().trim_end();
                    let short=if ext.is_empty(){base.to_string()}else{format!("{base}.{ext}")};
                    if short.contains('/')||short.contains('\\'){return Err("invalid FAT short name".into());}
                    safe_name(&short)?
                }
            };
            let relative=if prefix.is_empty(){name}else{format!("{prefix}/{name}")};
            safe_name(&relative)?;
            if !seen.insert(relative.to_ascii_lowercase()){return Err(format!("duplicate/case-aliased FAT path: {relative}"));}
            paths.push((relative.clone(),entry.node));
            if let FatNode::Dir(child)=entry.node{pending.push((child,relative));}
        }
    }
    // Parents precede children: entries are added before their directories are visited.
    std::fs::create_dir(destination).map_err(|e|format!("drive import requires a new directory {}: {e}",destination.display()))?;
    for (relative,node) in &paths{
        let target=destination.join(relative);
        let result=match node{
            FatNode::Dir(_)=>std::fs::create_dir(&target),
            FatNode::File(i)=>{
                use std::io::Write;
                std::fs::OpenOptions::new().write(true).create_new(true).open(&target).and_then(|mut f|f.write_all(&tree.files[*i]))
            },
        };
        result.map_err(|e|format!("drive import failed at {}: {e}; the incomplete destination must be removed before retrying",target.display()))?;
    }
    Ok(format!("Copied FAT files to {} (original image unchanged)",destination.display()))
}
/// A stable host-folder name that distinguishes images with the same label.
pub fn drive_image_name(path:&Path)->Result<String,String>{
    let data=read_image(path)?;
    let tree=fat16_tree(&data)?;
    let label=tree.label.as_ref().and_then(|n|std::str::from_utf8(n).ok()).map(str::trim)
        .filter(|s|!s.is_empty()).or_else(||path.file_stem().and_then(|s|s.to_str())).unwrap_or("disk");
    let label:String=label.chars().take(32).map(|c|if c.is_ascii_alphanumeric()||c=='-'||c=='_'{c}else{'_'}).collect();
    let label=if label.is_empty(){"disk"}else{&label};
    Ok(format!("{label}-{:08x}",crc32(&data)))
}
#[cfg(test)]
#[path="../tests/unit/containers.rs"]
mod tests;

#[cfg(test)]
mod storage_tests {
    use super::*;
    use std::cell::Cell;
    struct SparseFat { read_bytes: Cell<usize> }
    impl Storage for SparseFat {
        fn len(&self)->u64 { 504*1024*1024 }
        fn read_at(&self,offset:u64,buf:&mut[u8])->std::io::Result<()> {
            self.read_bytes.set(self.read_bytes.get()+buf.len());
            buf.fill(0);
            match offset {
                0 => {
                    buf[450]=6;
                    buf[454..458].copy_from_slice(&63u32.to_le_bytes());
                    buf[458..462].copy_from_slice(&1032129u32.to_le_bytes());
                    buf[510..512].copy_from_slice(&[0x55,0xaa]);
                }
                32256 => {
                    buf[11..13].copy_from_slice(&512u16.to_le_bytes());
                    buf[13]=16;buf[14]=1;buf[16]=2;
                    buf[17..19].copy_from_slice(&512u16.to_le_bytes());
                    buf[21]=0xf8;
                    buf[22..24].copy_from_slice(&252u16.to_le_bytes());
                    buf[32..36].copy_from_slice(&1032129u32.to_le_bytes());
                    buf[510..512].copy_from_slice(&[0x55,0xaa]);
                }
                32768 | 161792 => {
                    buf[..6].copy_from_slice(&[0xf8,0xff,0xff,0xff,0xff,0xff]);
                }
                290816 => {
                    buf[..11].copy_from_slice(b"HELLO   COM");
                    buf[11]=0x20;buf[26]=2;buf[28]=1;
                }
                307200 => {buf[0]=0xc3;}
                _ => return Err(std::io::ErrorKind::InvalidInput.into()),
            }
            Ok(())
        }
        fn write_at(&mut self,_:u64,_:&[u8])->std::io::Result<()> {Err(std::io::ErrorKind::PermissionDenied.into())}
        fn flush(&mut self)->std::io::Result<()> {Ok(())}
    }
    #[test]
    fn large_fat16_reads_only_metadata_and_used_clusters() {
        let disk=SparseFat{read_bytes:Cell::new(0)};
        let tree=fat_tree_from_storage(&disk,MAX_ENTRY,MAX_TOTAL).unwrap();
        assert_eq!(tree.sectors_per_cluster,16);
        assert_eq!(tree.read_entry("HELLO.COM").unwrap().as_slice(), &[0xc3]);
        assert!(disk.read_bytes.get()<300*1024);
    }
    #[test]
    fn large_file_mount_defers_payloads() {
        use std::io::{Seek,SeekFrom,Write};
        let path=std::env::temp_dir().join(format!("pil-lazy-fat-{}-{:?}.img",std::process::id(),std::thread::current().id()));
        let mut file=std::fs::OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
        let _cleanup=Cleanup(path.clone());
        let disk=SparseFat{read_bytes:Cell::new(0)};
        file.set_len(disk.len()).unwrap();
        for (offset,len) in [(0,512),(32256,512),(32768,129024),(161792,129024),(290816,16384),(307200,8192)] {
            let mut bytes=vec![0;len];disk.read_at(offset,&mut bytes).unwrap();
            file.seek(SeekFrom::Start(offset)).unwrap();file.write_all(&bytes).unwrap();
        }
        drop(file);
        let tree=mount_fat(&path).unwrap();
        assert!(tree.files.is_empty());
        assert_eq!(tree.dirs[0][0].size,1);
        assert_eq!(tree.read_entry("HELLO.COM").unwrap().as_slice(),&[0xc3]);
        assert!(read_image(&path).is_err());
        assert_eq!(read_entry(&path,"hello.com").unwrap(),[0xc3]);
        assert!(read_entry(&path,"../hello.com").is_err());
    }

}
