//! Dine's drives: a FAT16 image, read-only, a host folder, which DOS can
//! write (create, write, delete, rename, make and remove directories reach
//! the host folder itself), and Z:, a drive held in memory for the session.
//! C: is the first image or folder; with none, A: is an empty drive. Host names that are
//! not valid 8.3 names get BASIS~N aliases per directory, the way a DOS 7
//! volume shows them to DOS 6, while INT 21h AH=71h (`dos_lfn`) serves long
//! names when a host folder is mounted.
//! Symbolic links in a host folder are not followed.
use super::*;
use super::services::jft;
use crate::containers::{FatNode,FatTree};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime,UNIX_EPOCH};
/// Host entries one directory may show, and files AH36 walks.
const MAX_ENTRIES:usize=4096;
/// Searches kept for AH4F; the oldest slot is reused after that.
const MAX_SEARCHES:usize=64;
/// Largest host file AH3D reads into memory.
const MAX_OPEN:u64=256*1024*1024;
/// LASTDRIVE: AH0E reports drives A: to E:, as FreeDOS does by default.
const LAST_DRIVE:u8=5;
pub(super) type Name=[u8;11];
/// Bytes the memory drive holds, in 2 KiB clusters.
const MEMORY_BYTES:u32=32*1024*1024;
const MEMORY_CLUSTER:u32=2048;
/// What a drive shows: nothing, a host folder, a FAT16 image, or files held
/// in memory (always Z:).
#[derive(Clone,Debug)]
pub enum Source{Empty,Host(PathBuf),Image(Arc<FatTree>),Memory(MemDir)}
/// A directory of the memory drive, by 8.3 name in name order.
#[derive(Clone,Debug,Default)]
pub struct MemDir{entries:std::collections::BTreeMap<Name,MemNode>}
#[derive(Clone,Debug)]
enum MemNode{File{data:Arc<Vec<u8>>,time:u16,date:u16},Dir{dir:MemDir,time:u16,date:u16}}
impl MemDir{
    fn node(&self,path:&[Name])->Option<&MemNode>{
        let(last,parent)=path.split_last()?;
        self.dir(parent)?.entries.get(last)
    }
    fn dir(&self,path:&[Name])->Option<&MemDir>{
        let Some((first,rest))=path.split_first()else{return Some(self)};
        match self.entries.get(first)?{MemNode::Dir{dir,..}=>dir.dir(rest),MemNode::File{..}=>None}
    }
    fn dir_mut(&mut self,path:&[Name])->Option<&mut MemDir>{
        let Some((first,rest))=path.split_first()else{return Some(self)};
        match self.entries.get_mut(first)?{MemNode::Dir{dir,..}=>dir.dir_mut(rest),MemNode::File{..}=>None}
    }
    /// Clusters the files take, directories none.
    fn clusters(&self)->u32{
        self.entries.values().map(|n|match n{MemNode::File{data,..}=>(data.len()as u32).div_ceil(MEMORY_CLUSTER),MemNode::Dir{dir,..}=>dir.clusters()}).sum()
    }
}
/// Where a file or directory DOS can change lies: a host path, or a path on
/// the memory drive (list index).
#[derive(Clone,Debug,PartialEq)]
pub(super) enum Loc{Host(PathBuf),Memory(usize,Vec<Name>)}
#[derive(Clone,Debug)]
pub(super) struct Drive{pub(super) letter:u8,pub(super) source:Source,pub(super) cwd:Vec<Name>}
#[derive(Clone,Debug)]
pub struct Drives{
    pub(super) list:Vec<Drive>,pub(super) current:usize,
    pub(super) files:Vec<OpenFile>,searches:Vec<Search>,next_search:usize,
    pub(super) lfn_searches:Vec<Option<super::lfn::LfnSearch>>,
}
#[derive(Clone,Debug)]
/// An open file by its system file number (the JFT entry), which handles
/// duplicated with AH45/46 share with their position.
/// `data` is the whole file; a host or memory file (`loc`) opened for
/// writing is written through at each AH40. `mode` is the AH3D access mode:
/// 0 read, 1 write, 2 both. `stamp` is the time and date an image file shows.
pub(super) struct OpenFile{pub(super) sft:u8,pub(super) data:Arc<Vec<u8>>,pub(super) pos:u32,pub(super) drive:u8,pub(super) loc:Option<Loc>,pub(super) mode:u8,pub(super) written:bool,pub(super) stamp:(u16,u16)}
/// An AH4E search: drive, directory and the sort key (host name bytes or
/// 8.3 name) last found there, so AH4F goes on after it when files were
/// deleted or made in between.
#[derive(Clone,Debug)]
struct Search{drive:usize,path:Vec<Name>,last:Option<Vec<u8>>}
/// A directory on some drive.
#[derive(Clone,Debug)]
pub(super) enum Dir{Empty,Host(PathBuf),Image(usize),Memory(Vec<Name>)}
#[derive(Clone,Debug)]
pub(super) enum Node{Host(PathBuf),Image(FatNode),Memory(Vec<Name>)}
#[derive(Clone,Debug)]
pub(super) struct Entry{pub(super) name:Name,pub(super) long_name:Option<String>,pub(super) attr:u8,pub(super) size:u32,pub(super) time:u16,pub(super) date:u16,pub(super) node:Node}
impl Entry{
    pub(super) fn dir(&self)->Option<Dir>{
        if self.attr&0x10==0{return None;}
        match &self.node{Node::Host(path)=>Some(Dir::Host(path.clone())),Node::Image(FatNode::Dir(i))=>Some(Dir::Image(*i)),Node::Image(FatNode::File(_))=>None,Node::Memory(path)=>Some(Dir::Memory(path.clone()))}
    }
    /// Where DOS can change this entry, on drive `drive`; None on an image.
    pub(super) fn loc(&self,drive:usize)->Option<Loc>{
        match &self.node{Node::Host(path)=>Some(Loc::Host(path.clone())),Node::Memory(path)=>Some(Loc::Memory(drive,path.clone())),Node::Image(_)=>None}
    }
    /// The order key AH4F resumes by: host name bytes, or the 8.3 name in memory.
    fn key(&self)->Option<Vec<u8>>{
        match &self.node{Node::Host(path)=>path.file_name().map(|n|n.as_encoded_bytes().to_vec()),Node::Memory(path)=>path.last().map(|n|n.to_vec()),Node::Image(_)=>None}
    }
}
impl Drives{
    /// Images and folders in letter order from C:, or an empty A: when there
    /// are none; a memory drive is Z:.
    pub fn new(sources:Vec<Source>)->Self{
        let(memory,disks):(Vec<_>,Vec<_>)=sources.into_iter().partition(|s|matches!(s,Source::Memory(_)));
        let mut list:Vec<Drive>=if disks.is_empty(){vec![Drive{letter:b'A',source:Source::Empty,cwd:Vec::new()}]}
            else{disks.into_iter().zip(b'C'..).map(|(source,letter)|Drive{letter,source,cwd:Vec::new()}).collect()};
        list.extend(memory.into_iter().take(1).map(|source|Drive{letter:b'Z',source,cwd:Vec::new()}));
        Self{list,current:0,files:Vec::new(),searches:Vec::new(),next_search:0,lfn_searches:Vec::new()}
    }
    pub(super) fn lfn_available(&self)->bool{
        self.list.iter().any(|d|{
            matches!(d.source,Source::Host(_))
                || matches!(&d.source,Source::Image(tree) if tree.has_lfn())
        })
    }
    /// The default drive's letter.
    pub fn letter(&self)->u8{self.list[self.current].letter}
    /// The first drive's letter, which Dine reports as the boot drive.
    pub fn first_letter(&self)->u8{self.list[0].letter}
    pub(crate) fn is_mounted(&self,letter:u8)->bool{
        self.list.iter().any(|d|d.letter==letter&&!matches!(d.source,Source::Empty))
    }
    /// Select a mounted default drive before guest execution starts.
    pub(crate) fn select_default(&mut self,letter:u8)->Result<(),String>{
        self.current=self.list.iter().position(|d|d.letter==letter).ok_or("default drive is not mounted")?;Ok(())
    }
    /// Handles AH3D opened that are still open.
    #[allow(dead_code)]
    pub fn open_files(&self)->usize{self.files.len()}
    /// The letter of the memory drive, if there is one.
    pub fn memory_letter(&self)->Option<u8>{self.list.iter().find(|d|matches!(d.source,Source::Memory(_))).map(|d|d.letter)}
    fn memory(&self,drive:usize)->Option<&MemDir>{match &self.list.get(drive)?.source{Source::Memory(m)=>Some(m),_=>None}}
    fn memory_mut(&mut self,drive:usize)->Option<&mut MemDir>{match &mut self.list.get_mut(drive)?.source{Source::Memory(m)=>Some(m),_=>None}}
    /// The drive with DOS number `n` (0 default, 1 A:), as a list index.
    pub(super) fn number(&self,n:u8)->Option<usize>{
        if n==0{return Some(self.current);}
        self.list.iter().position(|d|d.letter-b'A'+1==n)
    }
    /// Mounts or replaces drive `letter` (`A`..`E`) with `source`.
    pub fn mount(&mut self,letter:u8,source:Source)->Result<(),String>{
        let letter=letter.to_ascii_uppercase();
        if !(b'A'..=b'E').contains(&letter){return Err("drive must be A:..E:".into());}
        if let Source::Host(root)=&source{if !root.is_dir(){return Err(format!("mount {} is not a folder",root.display()));}}
        if self.files.iter().any(|f|f.drive==letter){return Err(format!("drive {}: has open files",char::from(letter)));}
        if let Some(i)=self.list.iter().position(|d|d.letter==letter){
            self.list[i].source=source;self.list[i].cwd.clear();
            for s in &mut self.searches{if s.drive==i{s.drive=usize::MAX;}}
            for s in &mut self.lfn_searches{if s.as_ref().is_some_and(|x|x.drive==i){*s=None;}}
        }else{
            self.list.push(Drive{letter,source,cwd:Vec::new()});
        }
        Ok(())
    }
    /// Unmounts drive `letter` (`A`..`E`), resetting to the boot drive if it was current.
    pub fn unmount(&mut self,letter:u8)->Result<(),String>{
        let letter=letter.to_ascii_uppercase();
        if !(b'A'..=b'E').contains(&letter){return Err("drive must be A:..E:".into());}
        let Some(i)=self.list.iter().position(|d|d.letter==letter)else{return Err(format!("drive {}: is not mounted",char::from(letter)))};
        if self.files.iter().any(|f|f.drive==letter){return Err(format!("drive {}: has open files",char::from(letter)));}
        if i==0{
            if letter!=b'A'{return Err(format!("cannot unmount boot drive {}:",char::from(letter)));}
            if matches!(self.list[0].source,Source::Empty){return Err("drive A: is not mounted".into());}
            self.list[0].source=Source::Empty;self.list[0].cwd.clear();
            for s in &mut self.searches{if s.drive==0{s.drive=usize::MAX;}}
            for s in &mut self.lfn_searches{if s.as_ref().is_some_and(|x|x.drive==0){*s=None;}}
            return Ok(());
        }
        self.list.remove(i);
        if self.current==i{self.current=0;}else if self.current>i{self.current-=1;}
        for s in &mut self.searches{if s.drive==i{s.drive=usize::MAX;}else if s.drive!=usize::MAX&&s.drive>i{s.drive-=1;}}
        for slot in &mut self.lfn_searches{
            match slot{Some(s) if s.drive==i=>*slot=None,Some(s) if s.drive>i=>s.drive-=1,_=>{}}
        }
        for f in &mut self.files{if let Some(Loc::Memory(d,_))=&mut f.loc{if *d>i{*d-=1;}}}
        Ok(())
    }
}
pub(super) fn ok(p:&mut Loaded){p.cpu.eflags&=!1;p.cpu.undefined_flags&=!1;}
pub(super) fn fail(p:&mut Loaded,code:u16){p.cpu.regs[0]=(p.cpu.regs[0]&0xffff0000)|u32::from(code);p.cpu.eflags|=1;p.cpu.undefined_flags&=!1;}
pub(super) fn set_ax(p:&mut Loaded,ax:u32){p.cpu.regs[0]=(p.cpu.regs[0]&0xffff0000)|(ax&0xffff);}
fn ds()->SegmentRegister{SegmentRegister::Ds}
/// ASCIIZ path at DS:offset, at most 128 bytes before the NUL.
pub(super) fn asciiz(p:&Loaded,offset:u32)->Result<Vec<u8>,String>{asciiz_in(p,ds(),offset)}
pub(super) fn asciiz_in(p:&Loaded,segment:SegmentRegister,offset:u32)->Result<Vec<u8>,String>{
    let context=MemoryContext{segment,cache:p.image.segments[segment.index()]};
    let mut path=Vec::new();
    for i in 0..128u32{
        let Some(at)=offset.checked_add(i).filter(|&a|a<=0xffff)else{return Err("DOS path exceeds segment end before NUL terminator".into());};
        let addr=context.translate(at,MemWidth::Byte,false,p.cpu.eip).map_err(|e|format!("DOS path access: {e:?}"))?;
        let b=p.ram.load(addr,MemWidth::Byte).map_err(|e|format!("DOS path RAM access: {e:?}"))?as u8;
        if b==0{return Ok(path);}
        path.push(b);
    }
    Err("DOS path has no NUL terminator within 128 bytes".into())
}
/// Writes `bytes` at DS:offset after checking every byte can be written.
pub(super) fn store_ds(p:&mut Loaded,offset:u32,bytes:&[u8])->Result<(),String>{store(p,ds(),offset,bytes)}
pub(super) fn store(p:&mut Loaded,segment:SegmentRegister,offset:u32,bytes:&[u8])->Result<(),String>{
    if offset as usize+bytes.len()>0x10000{return Err("DOS buffer exceeds segment end".into());}
    let context=MemoryContext{segment,cache:p.image.segments[segment.index()]};
    let mut addrs=Vec::with_capacity(bytes.len());
    for n in 0..bytes.len()as u32{
        let addr=context.translate(offset+n,MemWidth::Byte,true,p.cpu.eip).map_err(|e|format!("DOS buffer access: {e:?}"))?;
        p.ram.check_write(addr,MemWidth::Byte).map_err(|e|format!("DOS buffer RAM access: {e:?}"))?;addrs.push(addr);
    }
    for(addr,&b)in addrs.into_iter().zip(bytes){p.ram.store(addr,MemWidth::Byte,u32::from(b)).map_err(|e|format!("DOS buffer RAM access: {e:?}"))?;}
    Ok(())
}
fn dta_write(p:&mut Loaded,at:u32,bytes:&[u8])->Result<(),String>{
    let(segment,offset)=p.dos.dta;
    if u32::from(offset)+at+bytes.len()as u32>0x10000{return Err("DOS DTA exceeds segment end".into());}
    let base=u32::from(segment)*16+u32::from(offset)+at;
    for n in 0..bytes.len()as u32{p.ram.check_write(base+n,MemWidth::Byte).map_err(|e|format!("DOS DTA write: {e:?}"))?;}
    p.ram.write_bytes(base,bytes).map_err(|e|format!("DOS DTA write: {e:?}"))
}
fn dta_read(p:&Loaded,at:u32,n:u32)->Result<Vec<u8>,String>{
    let(segment,offset)=p.dos.dta;
    if u32::from(offset)+at+n>0x10000{return Err("DOS DTA exceeds segment end".into());}
    let base=u32::from(segment)*16+u32::from(offset)+at;
    (0..n).map(|i|p.ram.load(base+i,MemWidth::Byte).map(|b|b as u8).map_err(|e|format!("DOS DTA read: {e:?}"))).collect()
}
fn valid(c:u8)->bool{c.is_ascii_alphanumeric()||b"!#$%&'()-@^_`{}~".contains(&c)}
/// A component in the 11-byte directory form DOS compares: upper case, the name
/// cut to 8 and the extension to 3, `*` filling the rest of its field with `?`.
pub(super) fn fcb(component:&[u8])->Name{
    let mut name=[b' ';11];
    if component==b"."||component==b".."{name[..component.len()].copy_from_slice(component);return name;}
    let(base,ext)=match component.iter().position(|&c|c==b'.'){Some(i)=>(&component[..i],&component[i+1..]),None=>(component,&[][..])};
    for(field,start,width)in [(base,0,8),(ext,8,3)]{
        for(i,&c)in field.iter().take(width).enumerate(){
            if c==b'*'{name[start+i..start+width].fill(b'?');break;}
            name[start+i]=c.to_ascii_uppercase();
        }
    }
    name
}
/// `NAME.EXT` as DOS prints and returns it.
pub(super) fn display(name:&Name)->Vec<u8>{
    let mut out:Vec<u8>=name[..8].iter().copied().filter(|&c|c!=b' ').collect();
    let ext:Vec<u8>=name[8..].iter().copied().filter(|&c|c!=b' ').collect();
    if !ext.is_empty(){out.push(b'.');out.extend(ext);}
    out
}
/// Host name already a valid 8.3 name, in upper case.
pub(super) fn short(host:&str)->Option<Name>{
    let bytes=host.as_bytes();
    let(base,ext)=match bytes.iter().position(|&c|c==b'.'){Some(i)=>(&bytes[..i],&bytes[i+1..]),None=>(bytes,&[][..])};
    let fits=(1..=8).contains(&base.len())&&ext.len()<=3&&base.iter().chain(ext).all(|&c|valid(c));
    (fits&&!(bytes.ends_with(b".")&&ext.is_empty())).then(||fcb(&bytes.to_ascii_uppercase()))
}
/// BASIS~N alias: leading dots and spaces dropped, other characters DOS cannot
/// hold become `_`, the base cut to make room for ~N, the extension to 3.
pub(super) fn alias(host:&str,taken:&std::collections::BTreeSet<Name>)->Option<Name>{
    let clean=|part:&str|->Vec<u8>{part.chars().filter(|&c|c!=' '&&c!='.').map(|c|if c.is_ascii()&&valid(c as u8){c.to_ascii_uppercase()as u8}else{b'_'}).collect()};
    let trimmed=host.trim_start_matches('.');
    let(base,ext)=match trimmed.rfind('.'){Some(i)=>(&trimmed[..i],&trimmed[i+1..]),None=>(trimmed,"")};
    let(mut base,mut ext)=(clean(base),clean(ext));
    if base.is_empty(){base=b"_".to_vec();}ext.truncate(3);
    for n in 1..1_000_000u32{
        let tail=format!("~{n}");let mut name=base.clone();name.truncate(8-tail.len());name.extend(tail.bytes());
        if !ext.is_empty(){name.push(b'.');name.extend(&ext);}
        let candidate=fcb(&name);
        if !taken.contains(&candidate){return Some(candidate);}
    }
    None
}
/// The host time of a DOS packed time and date, the inverse of `stamp`.
pub(super) fn unstamp(time:u16,date:u16)->SystemTime{
    let(year,month,day)=(i64::from(date>>9)+1980,i64::from(date>>5&15).clamp(1,12),i64::from(date&31).max(1));
    // A civil date to days since 1970-01-01 (H. Hinnant's algorithm).
    let y=year-i64::from(month<=2);let era=y/400;let yoe=y-era*400;
    let doy=(153*(if month>2{month-3}else{month+9})+2)/5+day-1;let doe=yoe*365+yoe/4-yoe/100+doy;
    let days=era*146_097+doe-719_468;
    let secs=u64::from(time>>11)*3600+u64::from(time>>5&63)*60+u64::from(time&31)*2;
    UNIX_EPOCH+std::time::Duration::from_secs(days as u64*86400+secs)
}
/// DOS packed time and date of a host modification time (UTC), held to 1980..2107.
pub(super) fn stamp(modified:Option<SystemTime>)->(u16,u16){
    let secs=modified.and_then(|t|t.duration_since(UNIX_EPOCH).ok()).map_or(0,|d|d.as_secs()).clamp(315_532_800,4_354_819_198);
    let(days,rest)=((secs/86400)as i64,secs%86400);
    // Days since 1970-01-01 to a civil date (H. Hinnant's algorithm).
    let z=days+719_468;let era=z/146_097;let doe=z-era*146_097;
    let yoe=(doe-doe/1460+doe/36_524-doe/146_096)/365;let doy=doe-(365*yoe+yoe/4-yoe/100);
    let mp=(5*doy+2)/153;let day=doy-(153*mp+2)/5+1;let month=if mp<10{mp+3}else{mp-9};
    let year=yoe+era*400+i64::from(month<=2);
    let time=(rest/3600)<<11|(rest%3600/60)<<5|(rest%60)/2;
    (time as u16,((year-1980)<<9|month<<5|day)as u16)
}
/// One host directory as DOS sees it, sorted by host name.
pub(super) fn host_listing(dir:&Path)->Result<Vec<Entry>,u16>{
    let mut hosts=Vec::new();
    for item in std::fs::read_dir(dir).map_err(|_|3u16)?{
        let Ok(item)=item else{continue};
        let Ok(meta)=std::fs::symlink_metadata(item.path())else{continue};
        if !(meta.is_file()||meta.is_dir()){continue;}
        let Some(name)=item.file_name().to_str().map(str::to_owned)else{continue};
        hosts.push((name,item.path(),meta));
        if hosts.len()>16*MAX_ENTRIES{break;}
    }
    hosts.sort_by(|a,b|a.0.cmp(&b.0));hosts.truncate(MAX_ENTRIES);
    let mut taken=std::collections::BTreeSet::new();
    let mut names:Vec<Option<Name>>=hosts.iter().map(|(name,..)|short(name).filter(|n|taken.insert(*n))).collect();
    for(slot,(name,..))in names.iter_mut().zip(&hosts){
        if slot.is_none(){*slot=alias(name,&taken);if let Some(n)=slot{taken.insert(*n);}}
    }
    Ok(hosts.into_iter().zip(names).filter_map(|((long,host,meta),name)|{
        let(time,date)=stamp(meta.modified().ok());
        Some(Entry{name:name?,long_name:Some(long),attr:if meta.is_dir(){0x10}else{0x20},size:if meta.is_dir(){0}else{meta.len().min(u64::from(u32::MAX))as u32},time,date,node:Node::Host(host)})
    }).collect())
}
pub(super) fn listing(d:&Drive,dir:&Dir)->Result<Vec<Entry>,u16>{
    match(dir,&d.source){
        (Dir::Host(path),_)=>host_listing(path),
        (Dir::Image(i),Source::Image(tree))=>Ok(tree.dirs.get(*i).ok_or(3u16)?.iter().map(|e|Entry{name:e.name,long_name:e.long_name.clone(),attr:e.attr,size:e.size,time:e.time,date:e.date,node:Node::Image(e.node)}).collect()),
        (Dir::Memory(path),Source::Memory(m))=>Ok(m.dir(path).ok_or(3u16)?.entries.iter().map(|(name,node)|{
            let mut full=path.clone();full.push(*name);
            let(attr,size,time,date)=match node{MemNode::File{data,time,date}=>(0x20,data.len()as u32,*time,*date),MemNode::Dir{time,date,..}=>(0x10,0,*time,*date)};
            Entry{name:*name,long_name:None,attr,size,time,date,node:Node::Memory(full)}
        }).collect()),
        _=>Ok(Vec::new()),
    }
}
/// Translate one literal host filename in the currently mounted host folder
/// to the same stable-in-this-listing 8.3 spelling DOS services will use.
/// The host filename itself is never renamed or copied. A missing entry,
/// symlink, path with separators, or non-host drive is left unresolved.
///
/// The alias is advisory for the current directory snapshot. File creation,
/// deletion or a new colliding host name can change dynamically generated
/// BASIS~N aliases, so callers should not cache them across directory changes.
impl Drives {
    /// The mounted host drive holding `folder` and the folder's 8.3 path
    /// components on it, as DOS lists them (aliases for long names). None
    /// when no host drive contains it or a component has no DOS name.
    #[cfg(any(feature = "dine-library",test))]
    pub(crate) fn host_location(&self,folder:&Path)->Option<(u8,Vec<Name>)>{
        let folder=std::fs::canonicalize(folder).ok()?;
        // Deepest root first, so a drive inside another drive's folder wins.
        let mut roots:Vec<(u8,PathBuf)>=self.list.iter().filter_map(|d|match &d.source{
            Source::Host(root)=>std::fs::canonicalize(root).ok().map(|r|(d.letter,r)),_=>None}).collect();
        roots.sort_by_key(|(_,r)|std::cmp::Reverse(r.components().count()));
        for(letter,root)in roots{
            let Ok(rest)=folder.strip_prefix(&root)else{continue};
            let mut dir=root.clone();let mut path=Vec::new();
            for part in rest.components(){
                let entries=host_listing(&dir).ok()?;
                let entry=entries.into_iter().find(|e|e.attr&0x10!=0&&match &e.node{
                    Node::Host(p)=>p.file_name()==Some(part.as_os_str()),_=>false})?;
                path.push(entry.name);dir=dir.join(part);
            }
            return Some((letter,path));
        }
        None
    }
    /// Make `letter` the default drive with `path` (from host_location) as
    /// its current directory, before guest execution starts.
    #[cfg(any(feature = "dine-library",test))]
    pub(crate) fn select_directory(&mut self,letter:u8,path:Vec<Name>)->Result<(),String>{
        self.select_default(letter)?;
        self.list[self.current].cwd=path;Ok(())
    }
    /// `X:\DIR\SUB\` for a host_location result.
    #[cfg(any(feature = "dine-library",test))]
    pub(crate) fn dos_directory(letter:u8,path:&[Name])->Vec<u8>{
        let mut out=vec![letter,b':',b'\\'];
        for name in path{out.extend(display(name));out.push(b'\\');}
        out
    }
    /// A letter A:..E: with nothing mounted, from E: down.
    #[cfg(any(feature = "dine-library",test))]
    pub(crate) fn free_letter(&self)->Option<u8>{
        (b'A'..=b'E').rev().find(|&l|!self.list.iter().any(|d|d.letter==l))
    }
    #[cfg(any(feature = "dine-library",test))]
    pub(crate) fn host_argument_alias(&self,host_name:&str)->Result<Option<String>,String>{
        let Some(drive)=self.list.get(self.current)else{return Ok(None);};
        let Source::Host(root)=&drive.source else{return Ok(None)};
        if host_name.is_empty()||host_name=="."||host_name==".."||
           host_name.contains('/')||host_name.contains('\\'){return Ok(None);}
        let entries=host_listing(root).map_err(|code|format!("Dine host directory listing failed: DOS error {code}"))?;
        for entry in entries {
            if let Node::Host(path)=&entry.node{
                if path.file_name().and_then(|n|n.to_str())==Some(host_name){
                    return String::from_utf8(display(&entry.name))
                        .map(Some).map_err(|e|format!("non-ASCII DOS alias: {e}"));
                }
            }
        }
        Ok(None)
    }
}
/// The drive (list index) and absolute 8.3 components of a guest path;
/// `Err(3)` for a drive that does not exist or `..` above the root.
pub(super) fn components(d:&Drives,raw:&[u8])->Result<(usize,Vec<Name>),u16>{
    let mut rest=raw;let mut drive=d.current;
    if rest.len()>=2&&rest[1]==b':'{
        drive=d.list.iter().position(|x|rest[0].eq_ignore_ascii_case(&x.letter)).ok_or(3u16)?;
        rest=&rest[2..];
    }
    let mut path=if rest.first().is_some_and(|&c|c==b'\\'||c==b'/'){Vec::new()}else{d.list[drive].cwd.clone()};
    for part in rest.split(|&c|c==b'\\'||c==b'/'){
        match part{b""|b"."=>{},b".."=>{if path.pop().is_none(){return Err(3);}},part=>path.push(fcb(part))}
    }
    Ok((drive,path))
}
/// The directory an absolute component list names, with its own time and
/// date (01-01-1980 for the root), or `Err(3)`.
pub(super) fn dir_of(d:&Drive,path:&[Name])->Result<(Dir,u16,u16),u16>{
    let mut dir=match &d.source{Source::Empty=>Dir::Empty,Source::Host(root)=>Dir::Host(root.clone()),Source::Image(_)=>Dir::Image(0),Source::Memory(_)=>Dir::Memory(Vec::new())};
    let mut stamp=(0,0x21);
    for name in path{
        let entry=listing(d,&dir)?.into_iter().find(|e|&e.name==name).ok_or(3u16)?;
        dir=entry.dir().ok_or(3u16)?;stamp=(entry.time,entry.date);
    }
    Ok((dir,stamp.0,stamp.1))
}
/// The entry a path names: Err(3) if its directory is missing, Err(2) if it is.
fn lookup(d:&Drives,raw:&[u8])->Result<(usize,Entry),u16>{
    let(drive,path)=components(d,raw)?;
    let Some((last,parent))=path.split_last()else{return Err(3)};
    if last.contains(&b'?'){return Err(2);}
    let(dir,..)=dir_of(&d.list[drive],parent)?;
    listing(&d.list[drive],&dir)?.into_iter().find(|e|&e.name==last).map(|e|(drive,e)).ok_or(2)
}
fn matches(pattern:&Name,name:&Name)->bool{pattern.iter().zip(name).all(|(&p,&c)|p==b'?'||p==c)}
/// Fills the DTA from search state and a found entry.
fn found(p:&mut Loaded,state:&[u8],next:usize,entry:&Entry,name:&[u8])->Result<(),String>{
    let mut out=[0u8;0x2b];out[..0x15].copy_from_slice(state);
    out[13..15].copy_from_slice(&(next.min(0xffff)as u16).to_le_bytes());
    out[0x15]=entry.attr;out[0x16..0x18].copy_from_slice(&entry.time.to_le_bytes());out[0x18..0x1a].copy_from_slice(&entry.date.to_le_bytes());
    out[0x1a..0x1e].copy_from_slice(&entry.size.to_le_bytes());out[0x1e..0x1e+name.len()].copy_from_slice(name);
    dta_write(p,0,&out)?;ok(p);Ok(())
}
/// DTA reserved bytes: 00 drive number, 01..0C pattern, 0C attribute, 0D next
/// entry, 0F search slot.
fn find_next(p:&mut Loaded)->Result<(),String>{
    let state=dta_read(p,0,0x15)?;
    let pattern:Name=state[1..12].try_into().unwrap();let attr=state[12];
    let next=usize::from(u16::from_le_bytes([state[13],state[14]]));let slot=usize::from(u16::from_le_bytes([state[15],state[16]]));
    let Some(Search{drive,path,last})=p.dos.drive.searches.get(slot).cloned().filter(|s|p.dos.drive.list.get(s.drive).is_some_and(|d|d.letter-b'A'+1==state[0]))else{fail(p,0x12);return Ok(())};
    let d=&p.dos.drive.list[drive];
    let entries=match dir_of(d,&path){
        Ok((dir,time,date))=>{
            let mut all=Vec::new();
            if !path.is_empty(){for dots in [&b"."[..],b".."]{all.push(Entry{name:fcb(dots),long_name:None,attr:0x10,size:0,time,date,node:Node::Host(PathBuf::new())});}}
            all.extend(listing(d,&dir).unwrap_or_default());
            all
        },
        Err(_)=>Vec::new(),
    };
    // A host or memory directory may have changed since the last find: go
    // on after the entry found last, as a FAT slot would stay where it was.
    let next=match &last{Some(last)=>entries.iter().position(|e|e.key().is_some_and(|n|n>*last)).unwrap_or(entries.len()),None=>next};
    for(i,entry)in entries.iter().enumerate().skip(next){
        // Hidden, system and directory entries need their bit in the search
        // attribute; the volume label is found only by a label search.
        if entry.attr&0x16&!attr!=0||!matches(&pattern,&entry.name){continue;}
        p.dos.drive.searches[slot].last=entry.key();
        return found(p,&state,i+1,entry,&display(&entry.name));
    }
    fail(p,0x12);Ok(())
}
fn path_bytes(p:&Loaded,offset:u32)->Result<Vec<u8>,String>{
    if p.dos.drive.lfn_available(){super::lfn::lfn_asciiz(p,ds(),offset)}else{asciiz(p,offset)}
}
fn find_first(p:&mut Loaded)->Result<(),String>{
    let raw=path_bytes(p,p.cpu.regs[2]&0xffff)?;let attr=p.cpu.regs[1]as u8;
    let(drive,parent,pattern)=match components(&p.dos.drive,&raw).and_then(|(drive,path)|{
        let(pattern,parent)=path.split_last().ok_or(3u16)?;
        dir_of(&p.dos.drive.list[drive],parent)?;
        Ok((drive,parent.to_vec(),*pattern))
    }){
        Ok(found)=>found,
        Err(code) if p.dos.drive.lfn_available()=>{
            let Ok((resolved,last))=super::lfn::resolve_lfn_find_parent(&p.dos.drive,&raw)else{fail(p,code);return Ok(())};
            let pat=if last.contains(&b'*')||last.contains(&b'?'){
                fcb(last)
            }else{
                let decoded=crate::dos_encoding::decode(last);
                match listing(&p.dos.drive.list[resolved.drive],&resolved.dir).ok().and_then(|entries|super::lfn::find_lfn_entry(&entries,&decoded).map(|e|e.name)){
                    Some(name)=>name,
                    None=>fcb(last),
                }
            };
            (resolved.drive,resolved.dos_path,pat)
        }
        Err(code)=>{fail(p,code);return Ok(())}
    };
    let mut state=[0u8;0x15];state[0]=p.dos.drive.list[drive].letter-b'A'+1;state[1..12].copy_from_slice(&pattern);state[12]=attr;
    if attr==0x08{
        // A label-only search finds the volume label, as 11 characters with
        // a dot after the eighth, like MS-DOS and FreeDOS.
        let label=match &p.dos.drive.list[drive].source{Source::Image(tree)=>tree.label,_=>None};
        let Some(label)=label else{fail(p,0x12);return Ok(())};
        let mut name=label[..8].to_vec();if label[8..].iter().any(|&c|c!=b' '){name.push(b'.');name.extend(&label[8..]);}
        while name.last()==Some(&b' '){name.pop();}
        let entry=Entry{name:label,long_name:None,attr:0x08,size:0,time:0,date:0x21,node:Node::Host(PathBuf::new())};
        state[13..15].copy_from_slice(&0xffffu16.to_le_bytes());
        return found(p,&state,0xffff,&entry,&name);
    }
    let slot=p.dos.drive.next_search;p.dos.drive.next_search=(slot+1)%MAX_SEARCHES;
    let search=Search{drive,path:parent,last:None};
    if slot<p.dos.drive.searches.len(){p.dos.drive.searches[slot]=search;}else{p.dos.drive.searches.push(search);}
    state[15..17].copy_from_slice(&(slot as u16).to_le_bytes());
    dta_write(p,0,&state)?;
    find_next(p)
}
/// Clusters (512 bytes) the mounted files fill, walking at most MAX_ENTRIES entries.
fn used_clusters(root:&Path)->u32{
    let(mut stack,mut seen,mut clusters)=(vec![root.to_path_buf()],0usize,0u64);
    while let Some(dir)=stack.pop(){
        let Ok(items)=std::fs::read_dir(&dir)else{continue};
        for item in items.flatten(){
            seen+=1;if seen>MAX_ENTRIES{return clusters.min(0xffff)as u32;}
            let Ok(meta)=std::fs::symlink_metadata(item.path())else{continue};
            if meta.is_dir(){stack.push(item.path());}else if meta.is_file(){clusters+=meta.len().div_ceil(512);}
        }
    }
    clusters.min(0xffff)as u32
}
pub(super) fn read_entry(d:&Drive,entry:&Entry)->Result<Arc<Vec<u8>>,String>{
    match(&entry.node,&d.source){
        (Node::Image(FatNode::File(i)),Source::Image(tree))=>tree.file(*i),
        (Node::Host(path),_)=>{
            let file=std::fs::File::open(path).map_err(|e|format!("DOS open of host file: {e}"))?;
            let mut data=Vec::new();file.take(MAX_OPEN+1).read_to_end(&mut data).map_err(|e|format!("DOS read of host file: {e}"))?;
            if data.len()as u64>MAX_OPEN{return Err("DOS open of a host file over 256 MiB is not modelled".into());}
            Ok(Arc::new(data))
        },
        (Node::Memory(path),Source::Memory(m))=>match m.node(path){Some(MemNode::File{data,..})=>Ok(data.clone()),_=>Err("DOS open of a missing memory file".into())},
        _=>Err("DOS open of a directory entry that is not a file".into()),
    }
}
/// System file number of the NUL device: writes are taken and dropped,
/// reads find end of file at once. Files take the numbers above it.
pub(super) const NUL:u8=5;
fn open(p:&mut Loaded)->Result<(),String>{
    let mode=(p.cpu.regs[0]&7)as u8;
    if mode>2{fail(p,0x0c);return Ok(());}
    let raw=asciiz(p,p.cpu.regs[2]&0xffff)?;
    // NUL, in any directory and with any extension, is the device (FreeDOS).
    if aux_device::device_name(&raw,b"NUL"){return device(p,NUL);}
    if aux_device::is_device(p,&raw){return device(p,3);}
    // CON opens the console, as handles 0..2 hold it (CTTY CON).
    if p.com1.is_some()&&aux_device::device_name(&raw,b"CON"){return device(p,1);}
    let own=!raw.is_empty()&&base_name(&raw)==p.dos.own_name;
    let(data,drive,loc,stamp)=if own{
        // The program's own file opens by its name from any directory.
        if mode!=0{return Err("opening the program file for writing is not modelled".into());}
        if p.dos.own_file.is_empty(){fail(p,2);return Ok(());}
        (p.dos.own_file.clone(),p.dos.drive.letter(),None,(0,0x21))
    }else{
        if raw.is_empty(){fail(p,3);return Ok(());}
        match lookup(&p.dos.drive,&raw){
            Err(code)=>{fail(p,code);return Ok(());},
            Ok((_,entry)) if entry.attr&0x18!=0=>{fail(p,5);return Ok(());},
            // Writing needs a host or memory file without the read-only attribute.
            Ok((_,Entry{node:Node::Image(_),..})) if mode!=0=>{fail(p,5);return Ok(());},
            Ok((_,entry)) if mode!=0&&entry.attr&1!=0=>{fail(p,5);return Ok(());},
            Ok((drive,entry))=>(read_entry(&p.dos.drive.list[drive],&entry)?,p.dos.drive.list[drive].letter,entry.loc(drive),(entry.time,entry.date)),
        }
    };
    install(p,OpenFile{sft:0,data,pos:0,drive,loc,mode,written:false,stamp})
}
/// Gives a device (system file 0..4) the lowest free handle, as opening a
/// device name does; error 4 when none is free.
pub(super) fn device(p:&mut Loaded,sft:u8)->Result<(),String>{
    let limit=p.ram.load(u32::from(p.dos.psp)*16+0x32,MemWidth::Word).map_err(|e|format!("DOS JFT size read: {e:?}"))?.min(20)as u16;
    let Some(handle)=(0..limit).find(|&h|p.dos.open_handles&(1<<h)==0)else{fail(p,4);return Ok(())};
    p.ram.store(jft(p,handle)?,MemWidth::Byte,u32::from(sft)).map_err(|e|format!("DOS open JFT write: {e:?}"))?;
    p.dos.open_handles|=1<<handle;set_ax(p,u32::from(handle));ok(p);Ok(())
}
/// Gives an open file the lowest free handle and system file number, and
/// returns the handle in AX; error 4 when either runs out.
pub(super) fn install(p:&mut Loaded,mut file:OpenFile)->Result<(),String>{
    let limit=p.ram.load(u32::from(p.dos.psp)*16+0x32,MemWidth::Word).map_err(|e|format!("DOS JFT size read: {e:?}"))?.min(20)as u16;
    // A shell redirects by closing handle 0 or 1 and opening: the file takes it.
    let Some(handle)=(0..limit).find(|&h|p.dos.open_handles&(1<<h)==0)else{fail(p,4);return Ok(())};
    // System file numbers 0..5 are the devices; files take the lowest free one above.
    let Some(sft)=(NUL+1..=0xfeu8).find(|n|!p.dos.drive.files.iter().any(|f|f.sft==*n))else{fail(p,4);return Ok(())};
    p.ram.store(jft(p,handle)?,MemWidth::Byte,u32::from(sft)).map_err(|e|format!("DOS open JFT write: {e:?}"))?;
    file.sft=sft;p.dos.open_handles|=1<<handle;p.dos.drive.files.push(file);
    set_ax(p,u32::from(handle));ok(p);Ok(())
}
/// Where a new entry would go: drive, the place it would take, its 8.3 name
/// and the entry already there. Error 3 for a missing directory or a name
/// DOS cannot hold, 5 on a drive DOS cannot write.
fn place(d:&Drives,raw:&[u8])->Result<(usize,Loc,Name,Option<Entry>),u16>{
    let(drive,path)=components(d,raw)?;
    let Some((last,parent))=path.split_last()else{return Err(3)};
    if last[0]==b' '||last[0]==b'.'||!last.iter().all(|&c|c==b' '||valid(c)){return Err(3);}
    let(dir,..)=dir_of(&d.list[drive],parent)?;
    let loc=match &dir{Dir::Host(folder)=>Loc::Host(folder.join(host_name(last))),Dir::Memory(_)=>Loc::Memory(drive,path.clone()),_=>return Err(5)};
    let existing=listing(&d.list[drive],&dir)?.into_iter().find(|e|&e.name==last);
    Ok((drive,loc,*last,existing))
}
/// The host file name DOS makes for an 8.3 name: `NAME.EXT` in upper case.
fn host_name(name:&Name)->String{display(name).into_iter().map(char::from).collect()}
/// The time and date to stamp a memory entry with now.
fn now()->(u16,u16){stamp(Some(SystemTime::now()))}
/// Changes to a place on a host folder or the memory drive, failing with a
/// DOS error code.
impl Drives{
    /// The memory directory holding `path`, and `path`'s last name.
    fn memory_parent(&mut self,drive:usize,path:&[Name])->Result<(&mut MemDir,Name),u16>{
        let(last,parent)=path.split_last().ok_or(5u16)?;
        Ok((self.memory_mut(drive).and_then(|m|m.dir_mut(parent)).ok_or(3u16)?,*last))
    }
    /// Creates a file, or empties the one there.
    pub(super) fn make_file(&mut self,loc:&Loc)->Result<(),u16>{
        match loc{
            Loc::Host(path)=>std::fs::File::create(path).map(|_|()).map_err(|_|5),
            Loc::Memory(drive,path)=>{let(dir,name)=self.memory_parent(*drive,path)?;let(time,date)=now();dir.entries.insert(name,MemNode::File{data:Arc::new(Vec::new()),time,date});Ok(())},
        }
    }
    pub(super) fn make_dir(&mut self,loc:&Loc)->Result<(),u16>{
        match loc{
            Loc::Host(path)=>std::fs::create_dir(path).map_err(|_|5),
            Loc::Memory(drive,path)=>{let(dir,name)=self.memory_parent(*drive,path)?;let(time,date)=now();dir.entries.insert(name,MemNode::Dir{dir:MemDir::default(),time,date});Ok(())},
        }
    }
    /// Removes a file, or an empty directory (error 5 if it is not empty).
    pub(super) fn remove(&mut self,loc:&Loc,directory:bool)->Result<(),u16>{
        match loc{
            Loc::Host(path)=>if directory{std::fs::remove_dir(path)}else{std::fs::remove_file(path)}.map_err(|_|5),
            Loc::Memory(drive,path)=>{
                let(dir,name)=self.memory_parent(*drive,path)?;
                if matches!(dir.entries.get(&name),Some(MemNode::Dir{dir,..}) if !dir.entries.is_empty()){return Err(5);}
                dir.entries.remove(&name).map(|_|()).ok_or(2)
            },
        }
    }
    pub(super) fn rename(&mut self,from:&Loc,to:&Loc)->Result<(),u16>{
        match(from,to){
            (Loc::Host(from),Loc::Host(to))=>std::fs::rename(from,to).map_err(|_|5),
            (Loc::Memory(drive,from),Loc::Memory(_,to))=>{
                // A directory cannot move into itself.
                if to.starts_with(from){return Err(5);}
                let(dir,name)=self.memory_parent(*drive,from)?;let node=dir.entries.remove(&name).ok_or(2u16)?;
                match self.memory_parent(*drive,to){
                    Ok((dir,name))=>{dir.entries.insert(name,node);Ok(())},
                    Err(code)=>{let(dir,name)=self.memory_parent(*drive,from)?;dir.entries.insert(name,node);Err(code)},
                }
            },
            _=>Err(0x11),
        }
    }
    pub(super) fn time(&self,loc:&Loc)->Option<(u16,u16)>{
        match loc{
            Loc::Host(path)=>Some(stamp(std::fs::metadata(path).and_then(|m|m.modified()).ok())),
            Loc::Memory(drive,path)=>match self.memory(*drive)?.node(path)?{MemNode::File{time,date,..}|MemNode::Dir{time,date,..}=>Some((*time,*date))},
        }
    }
    pub(super) fn set_time(&mut self,loc:&Loc,when:(u16,u16))->Result<(),u16>{
        match loc{
            Loc::Host(path)=>std::fs::OpenOptions::new().write(true).open(path).and_then(|f|f.set_modified(unstamp(when.0,when.1))).map_err(|_|5),
            Loc::Memory(drive,path)=>{
                let(dir,name)=self.memory_parent(*drive,path)?;
                match dir.entries.get_mut(&name){Some(MemNode::File{time,date,..})=>{(*time,*date)=when;Ok(())},_=>Err(5)}
            },
        }
    }
}
/// AH3C creates or truncates, AH5B creates only a new file (error 50h if it
/// exists), AH5A makes a new file with a unique name it appends to the path.
/// The attribute in CX is not kept; the handle reads and writes.
fn create(p:&mut Loaded,ah:u8)->Result<(),String>{
    let dx=p.cpu.regs[2]&0xffff;
    let mut raw=asciiz(p,dx)?;
    if raw.is_empty(){fail(p,3);return Ok(());}
    // Creating a device name opens the device (AH5Bh fails: it exists).
    if ah!=0x5a&&aux_device::is_device(p,&raw){if ah==0x5b{fail(p,0x50);return Ok(());}return device(p,3);}
    if ah!=0x5a&&aux_device::device_name(&raw,b"NUL"){if ah==0x5b{fail(p,0x50);return Ok(());}return device(p,NUL);}
    if ah==0x5a{
        if !matches!(raw.last(),Some(b'\\'|b'/'|b':')){raw.push(b'\\');}
        let(drive,path)=match components(&p.dos.drive,&raw){Ok(found)=>found,Err(code)=>{fail(p,code);return Ok(())}};
        let dir=match dir_of(&p.dos.drive.list[drive],&path){Ok((dir@(Dir::Host(_)|Dir::Memory(_)),..))=>dir,Ok(_)=>{fail(p,5);return Ok(())},Err(code)=>{fail(p,code);return Ok(())}};
        let taken:std::collections::BTreeSet<Name>=match listing(&p.dos.drive.list[drive],&dir){Ok(list)=>list.iter().map(|e|e.name).collect(),Err(code)=>{fail(p,code);return Ok(())}};
        let seed=SystemTime::now().duration_since(UNIX_EPOCH).map_or(0,|d|d.subsec_nanos()^d.as_secs()as u32);
        let Some(name)=(0..0x10000u32).map(|n|fcb(format!("{:08X}",seed.wrapping_add(n)).as_bytes())).find(|n|!taken.contains(n))else{fail(p,5);return Ok(())};
        raw.extend(display(&name));
        let mut stored=raw.clone();stored.push(0);store_ds(p,dx,&stored)?;
    }
    let(drive,new,_,existing)=match place(&p.dos.drive,&raw){Ok(found)=>found,Err(code)=>{fail(p,code);return Ok(())}};
    let loc=match existing{
        Some(_) if ah!=0x3c=>{fail(p,0x50);return Ok(());},
        Some(entry) if entry.attr&0x19!=0=>{fail(p,5);return Ok(());},
        Some(entry)=>entry.loc(drive).unwrap_or(new),
        None=>new,
    };
    if let Err(code)=p.dos.drive.make_file(&loc){fail(p,code);return Ok(());}
    let letter=p.dos.drive.list[drive].letter;
    install(p,OpenFile{sft:0,data:Arc::new(Vec::new()),pos:0,drive:letter,loc:Some(loc),mode:2,written:false,stamp:(0,0x21)})
}
/// AH40 to a file: CX bytes at the file position, written through to the
/// host or memory file; CX=0 truncates or extends the file to the position.
/// Returns the bytes written, 0 when the memory drive has no room; error 5
/// on a handle opened for reading.
pub(super) fn write(p:&mut Loaded,sft:u8,bytes:&[u8])->Result<Result<u32,u16>,String>{
    use std::io::{Seek,SeekFrom,Write};
    let Some(i)=p.dos.drive.files.iter().position(|f|f.sft==sft)else{return Ok(Err(6))};
    let file=&p.dos.drive.files[i];
    let Some(loc)=file.loc.clone().filter(|_|file.mode!=0)else{return Ok(Err(5))};
    let pos=file.pos as usize;let end=pos+bytes.len();
    if end as u64>MAX_OPEN{return Err("DOS write past 256 MiB in a file is not modelled".into());}
    let length=if bytes.is_empty(){pos}else{file.data.len().max(end)};
    match &loc{
        Loc::Host(host)=>{
            let mut out=std::fs::OpenOptions::new().write(true).open(host).map_err(|e|format!("DOS write to host file: {e}"))?;
            if bytes.is_empty(){out.set_len(pos as u64)}else{out.seek(SeekFrom::Start(pos as u64)).and_then(|_|out.write_all(bytes))}.map_err(|e|format!("DOS write to host file: {e}"))?;
        },
        Loc::Memory(drive,_)=>{
            // The drive is full: nothing is written, as DOS reports a full disk.
            let used=p.dos.drive.memory(*drive).map_or(0,MemDir::clusters);
            let clusters=|n:usize|(n as u32).div_ceil(MEMORY_CLUSTER);
            if used.saturating_sub(clusters(file.data.len()))+clusters(length)>MEMORY_BYTES/MEMORY_CLUSTER{return Ok(Ok(0));}
        },
    }
    let file=&mut p.dos.drive.files[i];
    let data=Arc::make_mut(&mut file.data);
    data.resize(length,0);data[pos..end].copy_from_slice(bytes);
    file.pos=end as u32;file.written=true;let data=file.data.clone();
    for other in &mut p.dos.drive.files{
        if other.sft!=sft&&other.loc.as_ref()==Some(&loc){other.data=data.clone();}
    }
    if let Loc::Memory(drive,path)=&loc{
        let(dir,name)=p.dos.drive.memory_parent(*drive,path).map_err(|_|"DOS write to a memory file that was removed is not modelled".to_string())?;
        let(time,date)=now();dir.entries.insert(name,MemNode::File{data,time,date});
    }
    Ok(Ok(bytes.len()as u32))
}
/// The open file standard output (handle 1) refers to, when it is a file.
pub(super) fn redirected_output(p:&Loaded)->Result<Option<u8>,String>{
    Ok(system_file(p,1)?.filter(|&sft|sft>NUL&&p.dos.drive.files.iter().any(|f|f.sft==sft)))
}
/// AH41 deletes a file, AH56 renames a file or directory (DS:DX to ES:DI on
/// the same drive), AH39 makes and AH3A removes an empty directory.
fn change(p:&mut Loaded,ah:u8)->Result<(),String>{
    let raw=path_bytes(p,p.cpu.regs[2]&0xffff)?;
    if raw.is_empty(){fail(p,3);return Ok(());}
    let result=match ah{
        0x39=>{
            let classic_83=p.dos.drive.lfn_available() && {
                let rest=if raw.len()>=2&&raw[1]==b':'{&raw[2..]}else{&raw[..]};
                let last=rest.split(|&c|c==b'\\'||c==b'/').rfind(|s|!s.is_empty()).unwrap_or(&[]);
                short(&crate::dos_encoding::decode(last)).is_some()
            };
            if !p.dos.drive.lfn_available()||classic_83{
                match place(&p.dos.drive,&raw){
                    Ok((_,loc,_,existing))=>{
                        if existing.is_some(){Err(5)}else{p.dos.drive.make_dir(&loc)}
                    }
                    Err(code) if p.dos.drive.lfn_available()=>super::lfn::place_lfn(&p.dos.drive,&raw).and_then(|(_,loc,existing)|{
                        if existing.is_some(){return Err(5);}
                        p.dos.drive.make_dir(&loc)
                    }).map_err(|_|code),
                    Err(code)=>Err(code),
                }
            }else{
                super::lfn::place_lfn(&p.dos.drive,&raw).and_then(|(_,loc,existing)|{
                    if existing.is_some(){return Err(5);}
                    p.dos.drive.make_dir(&loc)
                })
            }
        }
        0x3a=>{
            let classic=lookup(&p.dos.drive,&raw).and_then(|(drive,entry)|{
                let loc=entry.loc(drive).filter(|_|entry.attr&0x10!=0).ok_or(5u16)?;
                let(_,names)=components(&p.dos.drive,&raw)?;
                if p.dos.drive.list[drive].cwd.starts_with(&names){return Err(0x10);}
                p.dos.drive.remove(&loc,true)
            });
            match classic{
                Err(2|3) if p.dos.drive.lfn_available()=>{
                    super::lfn::lookup_lfn(&p.dos.drive,&raw).and_then(|(drive,mut parent,entry)|{
                        let loc=entry.loc(drive).filter(|_|entry.attr&0x10!=0).ok_or(5u16)?;
                        parent.dos_path.push(entry.name);
                        if p.dos.drive.list[drive].cwd.starts_with(&parent.dos_path){return Err(0x10);}
                        p.dos.drive.remove(&loc,true)
                    })
                }
                other=>other,
            }
        }
        0x41=>lookup(&p.dos.drive,&raw).and_then(|(drive,entry)|{
            let loc=entry.loc(drive).filter(|_|entry.attr&0x19==0).ok_or(5u16)?;
            p.dos.drive.remove(&loc,false)
        }),
        _=>{
            let to=asciiz_in(p,SegmentRegister::Es,p.cpu.regs[7]&0xffff)?;
            lookup(&p.dos.drive,&raw).and_then(|(drive,entry)|{
                let from=entry.loc(drive).filter(|_|entry.attr&0x0d==0).ok_or(5u16)?;
                let(to_drive,to,_,existing)=place(&p.dos.drive,&to)?;
                if to_drive!=drive{return Err(0x11);}
                if existing.is_some(){return Err(5);}
                p.dos.drive.rename(&from,&to)
            })
        },
    };
    match result{Ok(())=>ok(p),Err(code)=>fail(p,code)}
    Ok(())
}
fn open_file(p:&mut Loaded,service:&str)->Result<Option<usize>,String>{
    let handle=(p.cpu.regs[3]&0xffff)as u16;
    let Some(sft)=system_file(p,handle)? else{fail(p,6);return Ok(None)};
    if let Some(i)=p.dos.drive.files.iter().position(|f|f.sft==sft){return Ok(Some(i));}
    if sft<=NUL{return Err(format!("DOS {service} handle {handle} (device {sft}) is not modelled"));}
    fail(p,6);Ok(None)
}
/// The file an EXEC path names and its full path (`C:\DIR\NAME.EXT`), or a
/// DOS error: 2 or 3 when it is missing, 5 for a directory or label.
pub(super) fn program(p:&Loaded,raw:&[u8])->Result<Result<(Arc<Vec<u8>>,Vec<u8>),u16>,String>{
    let(drive,path)=match components(&p.dos.drive,raw){Ok(found)=>found,Err(code)=>return Ok(Err(code))};
    let entry=match lookup(&p.dos.drive,raw){Ok((_,entry))=>entry,Err(code)=>return Ok(Err(code))};
    if entry.attr&0x18!=0{return Ok(Err(5));}
    let mut full=vec![p.dos.drive.list[drive].letter,b':',b'\\'];full.extend(path.iter().map(display).collect::<Vec<_>>().join(&b'\\'));
    Ok(Ok((read_entry(&p.dos.drive.list[drive],&entry)?,full)))
}
/// The system file number behind an open handle of the running program.
pub(super) fn system_file(p:&Loaded,handle:u16)->Result<Option<u8>,String>{
    if handle>=20||p.dos.open_handles&(1<<handle)==0{return Ok(None);}
    p.ram.load(jft(p,handle)?,MemWidth::Byte).map(|b|Some(b as u8)).map_err(|e|format!("DOS JFT read: {e:?}"))
}
/// Drops the files no handle refers to any more, in the running program or
/// in the parents waiting for it, as DOS frees an SFT entry at count zero.
pub(super) fn drop_unreferenced(p:&mut Loaded)->Result<(),String>{
    let mut live=std::collections::BTreeSet::new();
    for(psp,handles)in exec::chain(p){
        let base=u32::from(psp)*16;let word=|at|p.ram.load(at,MemWidth::Word).map_err(|e|format!("DOS JFT pointer read: {e:?}"));
        let table=word(base+0x36)?*16+word(base+0x34)?;
        for h in (0..20).filter(|h|handles&(1<<h)!=0){live.insert(p.ram.load(table+h,MemWidth::Byte).map_err(|e|format!("DOS JFT read: {e:?}"))?as u8);}
    }
    p.dos.drive.files.retain(|f|live.contains(&f.sft));Ok(())
}
/// AH45 duplicates BX into the lowest free handle; AH46 makes CX refer to
/// BX's file, closing CX first. Both handles then share the file position.
fn duplicate(p:&mut Loaded,ah:u8)->Result<(),String>{
    let from=(p.cpu.regs[3]&0xffff)as u16;
    let Some(sft)=system_file(p,from)? else{fail(p,6);return Ok(())};
    let limit=p.ram.load(u32::from(p.dos.psp)*16+0x32,MemWidth::Word).map_err(|e|format!("DOS JFT size read: {e:?}"))?.min(20)as u16;
    let to=if ah==0x45{
        let Some(to)=(0..limit).find(|&h|p.dos.open_handles&(1<<h)==0)else{fail(p,4);return Ok(())};to
    }else{
        let to=(p.cpu.regs[1]&0xffff)as u16;
        if to>=limit{fail(p,6);return Ok(());}
        to
    };
    p.ram.store(jft(p,to)?,MemWidth::Byte,u32::from(sft)).map_err(|e|format!("DOS duplicate JFT write: {e:?}"))?;
    p.dos.open_handles|=1<<to;drop_unreferenced(p)?;
    if ah==0x45{set_ax(p,u32::from(to));}
    ok(p);Ok(())
}
/// AH29 parses the name at DS:SI into the FCB at ES:DI, after FreeDOS
/// FcbParseFname: AL bit 0 skips leading separators, bit 1 keeps the drive
/// byte, bits 2 and 3 keep the name and extension when none is given. AL
/// returns 0, 1 (wildcards) or FFh (no such drive); SI points past the name.
fn parse_name(p:&mut Loaded)->Result<(),String>{
    let mode=p.cpu.regs[0]as u8;
    let si=p.cpu.regs[6]&0xffff;
    let context=MemoryContext{segment:ds(),cache:p.image.segments[ds().index()]};
    let mut text=Vec::new();
    for n in 0..128u32{
        if si+n>0xffff{break;}
        let addr=context.translate(si+n,MemWidth::Byte,false,p.cpu.eip).map_err(|e|format!("DOS parse name access: {e:?}"))?;
        let b=p.ram.load(addr,MemWidth::Byte).map_err(|e|format!("DOS parse name read: {e:?}"))?as u8;
        text.push(b);if b==0{break;}
    }
    text.push(0);
    let at=|i:usize|text.get(i).copied().unwrap_or(0);
    let field_sep=|c:u8|c<=b' '||b"/\\\"[]<>|.:;,=+\t".contains(&c);
    let mut i=0;
    if mode&1!=0{while at(i)!=0&&b":;,=+ \t".contains(&at(i)){i+=1;}}
    while matches!(at(i),b' '|b'\t'){i+=1;}
    let es=SegmentRegister::Es;
    let fcb_at=MemoryContext{segment:es,cache:p.image.segments[es.index()]};
    let di=p.cpu.regs[7]&0xffff;
    let mut fcb=[0u8;16];
    for(n,b)in fcb.iter_mut().enumerate(){
        if di+n as u32>0xffff{return Err("DOS parse name FCB exceeds segment end".into());}
        let addr=fcb_at.translate(di+n as u32,MemWidth::Byte,false,p.cpu.eip).map_err(|e|format!("DOS parse name FCB access: {e:?}"))?;
        *b=p.ram.load(addr,MemWidth::Byte).map_err(|e|format!("DOS parse name FCB read: {e:?}"))?as u8;
    }
    let mut bad_drive=false;
    if !field_sep(at(i))&&at(i+1)==b':'{
        let drive=nls::upper(at(i)).wrapping_sub(b'A');
        bad_drive=p.dos.drive.number(drive.wrapping_add(1)).is_none()||drive>25;
        fcb[0]=drive.wrapping_add(1);i+=2;
    }else if mode&2==0{fcb[0]=0;}
    fcb[12..16].fill(0);
    if mode&4==0{fcb[1..9].fill(b' ');}
    if mode&8==0{fcb[9..12].fill(b' ');}
    let mut wild=false;
    if at(i)==b'.'{
        fcb[1]=b'.';i+=1;
        if at(i)==b'.'{fcb[2]=b'.';i+=1;}
        mode_result(p,0);
    }else{
        let mut field=|i:&mut usize,start:usize,width:usize,fcb:&mut [u8;16]|{
            let(mut n,mut fill)=(0,b' ');
            while at(*i)!=0&&!field_sep(at(*i))&&n<width{
                if at(*i)==b'*'{wild=true;fill=b'?';*i+=1;break;}
                if at(*i)==b'?'{wild=true;}
                fcb[start+n]=nls::upper(at(*i));*i+=1;n+=1;
            }
            fcb[start+n..start+width].fill(fill);
        };
        field(&mut i,1,8,&mut fcb);
        if at(i)==b'.'{i+=1;field(&mut i,9,3,&mut fcb);}
        mode_result(p,if bad_drive{0xff}else if wild{1}else{0});
    }
    let addrs=(0..16u32).map(|n|fcb_at.translate(di+n,MemWidth::Byte,true,p.cpu.eip).map_err(|e|format!("DOS parse name FCB access: {e:?}"))).collect::<Result<Vec<_>,_>>()?;
    for &a in &addrs{p.ram.check_write(a,MemWidth::Byte).map_err(|e|format!("DOS parse name FCB write: {e:?}"))?;}
    for(a,&b)in addrs.into_iter().zip(&fcb){p.ram.store(a,MemWidth::Byte,u32::from(b)).map_err(|e|format!("DOS parse name FCB write: {e:?}"))?;}
    p.cpu.regs[6]=(p.cpu.regs[6]&0xffff0000)|((si+i as u32)&0xffff);
    Ok(())
}
fn mode_result(p:&mut Loaded,al:u8){p.cpu.regs[0]=(p.cpu.regs[0]&!255)|u32::from(al);}
/// DOSDATA between the NLS tables and the CON line buffer. Each drive
/// has its own byte so earlier DS:BX pointers survive subsequent queries.
const MEDIA_BASE:u16=0x0280;
/// AH1B/1C return the same geometry as AH36 but supply a media descriptor
/// pointer instead of the free cluster count. None of these calls uses CF.
fn allocation_info(p:&mut Loaded,ah:u8,dl:u8)->Result<(),String>{
    let number=if ah==0x1b{0}else{dl};
    let Some(index)=p.dos.drive.number(number) else{
        if ah==0x36{set_ax(p,0xffff);}else{mode_result(p,0xff);}
        return Ok(());
    };
    let drive=&p.dos.drive.list[index];
    let (per_cluster,clusters,media)=match &drive.source{
        Source::Image(tree)=>(u32::from(tree.sectors_per_cluster),u32::from(tree.clusters),tree.media_descriptor),
        Source::Host(_)=>(1,0xffff,0xf8),
        Source::Memory(_)=>(MEMORY_CLUSTER/512,MEMORY_BYTES/MEMORY_CLUSTER,0xf8),
        Source::Empty=>(1,0,0xf0),
    };
    let bx=if ah==0x36{
        // Only a free-space query needs the bounded host directory walk.
        let free=match &drive.source{
            Source::Image(_)|Source::Empty=>0,
            Source::Host(root)=>clusters-used_clusters(root).min(0x7fff),
            Source::Memory(m)=>clusters.saturating_sub(m.clusters()),
        };
        set_ax(p,per_cluster);
        free
    }else{
        let offset=MEDIA_BASE+u16::from(drive.letter-b'A');
        p.ram.store(u32::from(DOSDATA)*16+u32::from(offset),MemWidth::Byte,u32::from(media))
            .map_err(|e|format!("DOS media descriptor: {e:?}"))?;
        let ds=ds().index();
        p.selectors[ds]=DOSDATA;
        p.image.selectors[ds]=DOSDATA;
        p.image.segments[ds]=p.image.segments[ds].real_mode_reload(DOSDATA);
        mode_result(p,per_cluster as u8);
        u32::from(offset)
    };
    p.cpu.regs[3]=(p.cpu.regs[3]&0xffff0000)|bx;
    p.cpu.regs[1]=(p.cpu.regs[1]&0xffff0000)|512;
    p.cpu.regs[2]=(p.cpu.regs[2]&0xffff0000)|clusters;
    Ok(())
}
pub(super) fn service(p:&mut Loaded,ah:u8)->Result<(),String>{
    let al=p.cpu.regs[0]as u8;let dl=p.cpu.regs[2]as u8;
    match ah{
        0x0e=>{
            // DL=0 is A:. A drive that does not exist leaves the current one.
            if let Some(i)=p.dos.drive.list.iter().position(|d|d.letter-b'A'==dl){p.dos.drive.current=i;}
            p.cpu.regs[0]=(p.cpu.regs[0]&!255)|u32::from(LAST_DRIVE.max(p.dos.drive.list.iter().map(|d|d.letter-b'A'+1).max().unwrap_or(0)));
        },
        0x29=>parse_name(p)?,
        0x45|0x46=>duplicate(p,ah)?,
        0x19=>p.cpu.regs[0]=(p.cpu.regs[0]&!255)|u32::from(p.dos.drive.letter()-b'A'),
        0x1b|0x1c|0x36=>allocation_info(p,ah,dl)?,
        0x47=>{
            let Some(drive)=p.dos.drive.number(dl)else{fail(p,0x0f);return Ok(())};
            let mut text=p.dos.drive.list[drive].cwd.iter().map(display).collect::<Vec<_>>().join(&b'\\');text.push(0);
            store_ds(p,p.cpu.regs[6]&0xffff,&text)?;set_ax(p,0x0100);ok(p);
        },
        0x3b=>{
            let raw=path_bytes(p,p.cpu.regs[2]&0xffff)?;
            if raw.is_empty(){fail(p,3);return Ok(());}
            let resolved=if p.dos.drive.lfn_available(){
                super::lfn::resolve_lfn_dir(&p.dos.drive,&raw).map(|r|(r.drive,r.dos_path)).ok()
            }else{None};
            let target=resolved.or_else(||{
                components(&p.dos.drive,&raw).and_then(|(drive,path)|dir_of(&p.dos.drive.list[drive],&path).map(|_|(drive,path))).ok()
            });
            match target{
                Some((drive,path))=>{p.dos.drive.list[drive].cwd=path;ok(p);},
                None=>fail(p,3),
            }
        },
        0x43=>{
            let raw=path_bytes(p,p.cpu.regs[2]&0xffff)?;
            // The program's own file answers by name, as AH3D opens it.
            let own=!raw.is_empty()&&base_name(&raw)==p.dos.own_name;
            let found=if own{Ok(0x20)}else if raw.is_empty(){Err(3)}else{
                let classic=match components(&p.dos.drive,&raw){
                    Ok((_,path)) if path.is_empty()=>Ok(0x10),
                    _=>lookup(&p.dos.drive,&raw).map(|(_,e)|e.attr),
                };
                match classic{
                    Err(2|3) if p.dos.drive.lfn_available()=>{
                        if super::lfn::resolve_lfn_dir(&p.dos.drive,&raw).is_ok(){Ok(0x10)}
                        else{super::lfn::lookup_lfn(&p.dos.drive,&raw).map(|(_,_,e)|e.attr)}
                    }
                    other=>other,
                }
            };
            match(al,found){
                (0,Ok(attr))=>{p.cpu.regs[1]=(p.cpu.regs[1]&0xffff0000)|u32::from(attr);ok(p);},
                (0,Err(code))=>fail(p,code),
                // Setting attributes is not modelled: access denied.
                (1,_)=>fail(p,5),
                _=>fail(p,1),
            }
        },
        0x3d=>open(p)?,
        0x3f if system_file(p,(p.cpu.regs[3]&0xffff)as u16)?==Some(NUL)=>{set_ax(p,0);ok(p);},
        0x3f=>{
            let Some(i)=open_file(p,"read from")? else{return Ok(())};
            if p.dos.drive.files[i].mode==1{fail(p,5);return Ok(());}
            let offset=p.cpu.regs[2]&0xffff;let wanted=p.cpu.regs[1]&0xffff;
            let file=&p.dos.drive.files[i];let start=(file.pos as usize).min(file.data.len());
            let count=(wanted as usize).min(file.data.len()-start);let bytes=file.data[start..start+count].to_vec();
            let resource_identity=Arc::as_ptr(&file.data)as usize;
            // A short read only touches the bytes returned, not the entire
            // requested buffer. Large CX probes are common in DOS loaders.
            if offset+count as u32>0x10000{fail(p,5);return Ok(());}
            store_ds(p,offset,&bytes)?;
            p.ram.resource_read(resource_identity,p.image.segments[ds().index()].base.wrapping_add(offset),start as u32,count);
            p.dos.drive.files[i].pos+=count as u32;set_ax(p,count as u32);ok(p);
        },
        0x42=>{
            let handle=(p.cpu.regs[3]&0xffff)as u16;
            if let Some(sft)=system_file(p,handle)?{
                if sft<=NUL{set_ax(p,0);p.cpu.regs[2]&=0xffff0000;ok(p);return Ok(());}
            }
            let Some(i)=open_file(p,"seek on")? else{return Ok(())};
            let distance=i64::from(((p.cpu.regs[1]&0xffff)<<16|(p.cpu.regs[2]&0xffff))as i32);
            let file=&p.dos.drive.files[i];
            let origin=match al{0=>0,1=>i64::from(file.pos),2=>file.data.len()as i64,_=>{fail(p,1);return Ok(())}};
            let target=origin+distance;
            if !(0..=i64::from(u32::MAX)).contains(&target){return Err("DOS seek before the start of the file is not modelled".into());}
            p.dos.drive.files[i].pos=target as u32;
            set_ax(p,target as u32);p.cpu.regs[2]=(p.cpu.regs[2]&0xffff0000)|(target as u32>>16);ok(p);
        },
        0x3e=>{
            let handle=(p.cpu.regs[3]&0xffff)as u16;
            if handle<20&&(p.dos.open_handles&(1u32<<handle))!=0{
                p.ram.store(jft(p,handle)?,MemWidth::Byte,0xff).map_err(|e|format!("DOS close JFT write: {e:?}"))?;
                p.dos.open_handles&=!(1u32<<handle);drop_unreferenced(p)?;ok(p);
            }else{fail(p,6);}
        },
        0x44 if matches!(al,6|7)=>{
            // IOCTL input/output status: do not consume input or move the
            // shared file position. Disk output is always reported ready.
            let handle=(p.cpu.regs[3]&0xffff)as u16;
            let Some(sft)=system_file(p,handle)? else{fail(p,6);return Ok(())};
            let ready=match sft{
                0..=2 if al==6=>!p.dos.con_pending.is_empty()||console::dos_available(p)?,
                0..=2=>true,
                // NUL has no input buffer: a read completes immediately at EOF.
                NUL=>true,
                3 if p.com1.is_some()=>al==7||!p.com1.as_ref().unwrap().rx.is_empty(),
                3|4=>return Err(format!("DOS IOCTL status on handle {handle} (device {sft}) is not modelled")),
                _=>match p.dos.drive.files.iter().find(|f|f.sft==sft){
                    Some(f)=>al==7||f.mode==1||(f.pos as usize)<f.data.len(),
                    None=>{fail(p,6);return Ok(())},
                },
            };
            p.cpu.regs[0]=(p.cpu.regs[0]&!255)|if ready{0xff}else{0};ok(p);
        },
        0x44 if al==8=>{
            // DOS 3+: query the logical device, not whether media is
            // currently inserted. Dine models A:/B: as removable slots;
            // other logical drives are fixed, regardless of backing file.
            let Some(index)=p.dos.drive.number(p.cpu.regs[3]as u8)else{fail(p,15);return Ok(())};
            let fixed=!matches!(p.dos.drive.list[index].letter,b'A'|b'B');
            set_ax(p,u32::from(fixed));ok(p);
        },
        0x44 if al==9=>{
            // AL=09 is the drive remote: no drive is a network or SUBST drive,
            // and none has a block device header whose attributes to report,
            // so DX=0 (local, not substituted). Unknown drive: error 15.
            let Some(_)=p.dos.drive.number(p.cpu.regs[3]as u8)else{fail(p,0x0f);return Ok(())};
            p.cpu.regs[2]&=0xffff0000;ok(p);
        },
        0x44 if al==0x0e=>{
            if p.dos.drive.number(p.cpu.regs[3]as u8).is_none(){fail(p,15);}
            else{p.cpu.regs[0]&=!255;ok(p);}
        },
        0x44 if al==0x0d=>{
            let drive=p.cpu.regs[3]as u8;
            if p.dos.drive.number(drive).is_none(){fail(p,15);}
            else if p.cpu.regs[1]as u16==0x0867{
                let offset=p.cpu.regs[2]&0xffff;
                if offset==0xffff{return Err("DOS IOCTL parameter block exceeds segment end".into());}
                store_ds(p,offset+1,&[1])?;ok(p);
            }else{fail(p,1);}
        },
        0x44 if al==1=>{
            // CON and attached AUX setters are dispatched before this
            // fallback. Reject the remaining cases as DOS errors, not stops.
            let handle=p.cpu.regs[3]as u16;
            let code=match system_file(p,handle)?{
                Some(3|4|NUL) if p.cpu.regs[2]&0xff00!=0=>0x0d, // invalid device data
                Some(3|4|NUL)=>1, // no mutable device state for these devices
                Some(sft) if p.dos.drive.files.iter().any(|f|f.sft==sft)=>1, // not a character device
                _=>6, // invalid or closed handle
            };
            fail(p,code);
        },
        0x44=>{
            // AL=00 device information: CON for 0..2, AUX/PRN for 3..4, with
            // bit 6 (not at end of input) set as FreeDOS opens devices, and a
            // file's drive, bit 6 set until it is written.
            let info=match system_file(p,(p.cpu.regs[3]&0xffff)as u16)?{
                Some(sft @ 0..=2)=>Some(u32::from(p.dos.con_info[sft as usize])),
                // NUL: a character device (bit 7) that is the NUL device (bit 2).
                Some(NUL)=>Some(0xc4),Some(3) if p.com1.is_some()=>p.com1.as_ref().map(|s|u32::from(s.info)),Some(3|4)=>Some(0xc0),
                Some(sft)=>p.dos.drive.files.iter().find(|f|f.sft==sft).map(|f|if f.written{0}else{0x40}|u32::from(f.drive-b'A')),
                None=>None,
            };
            match info{Some(info)=>{p.cpu.regs[2]=(p.cpu.regs[2]&0xffff0000)|info;ok(p);},None=>fail(p,6)}
        },
        0x4e=>find_first(p)?,
        0x4f=>find_next(p)?,
        0x3c|0x5a|0x5b=>create(p,ah)?,
        0x57=>{
            // File time and date: AL=00 gets them into CX and DX, AL=01 sets
            // the host file's modification time. Image files cannot change.
            let Some(i)=open_file(p,"time and date of")? else{return Ok(())};
            let file=&p.dos.drive.files[i];
            match al{
                0=>{
                    let(time,date)=file.loc.as_ref().and_then(|loc|p.dos.drive.time(loc)).unwrap_or(file.stamp);
                    p.cpu.regs[1]=(p.cpu.regs[1]&0xffff0000)|u32::from(time);p.cpu.regs[2]=(p.cpu.regs[2]&0xffff0000)|u32::from(date);ok(p);
                },
                1=>{
                    let when=(p.cpu.regs[1]as u16,p.cpu.regs[2]as u16);
                    match file.loc.clone(){Some(loc)=>match p.dos.drive.set_time(&loc,when){Ok(())=>ok(p),Err(code)=>fail(p,code)},None=>fail(p,5)}
                },
                _=>fail(p,1),
            }
        },
        0x60=>{
            // Truename: the full path of DS:SI at ES:DI, upper case, with `.`
            // and `..` resolved and `*` as `?`, whether or not it exists.
            let raw=asciiz(p,p.cpu.regs[6]&0xffff)?;
            if raw.len()>=2&&raw[1]==b':'&&!p.dos.drive.list.iter().any(|d|raw[0].eq_ignore_ascii_case(&d.letter)){fail(p,0x0f);return Ok(());}
            let(drive,path)=match components(&p.dos.drive,&raw){Ok(found)=>found,Err(code)=>{fail(p,code);return Ok(())}};
            if raw.is_empty(){fail(p,3);return Ok(());}
            let mut full=vec![p.dos.drive.list[drive].letter,b':',b'\\'];full.extend(path.iter().map(display).collect::<Vec<_>>().join(&b'\\'));full.push(0);
            if full.len()>128{fail(p,3);return Ok(());}
            store(p,SegmentRegister::Es,p.cpu.regs[7]&0xffff,&full)?;ok(p);
        },
        0x39|0x3a|0x41|0x56=>change(p,ah)?,
        // No media ID (AX=6900h/6901h): invalid function.
        0x69=>fail(p,1),
        // No FAT32 extensions: AL=00h, CF=1, as for AH71.
        0x73=>{p.cpu.regs[0]&=!255;p.cpu.eflags|=1;p.cpu.undefined_flags&=!1;},
        _=>return Err(format!("DOS file service AH{ah:02x} has no handler")),
    }
    Ok(())
}
#[cfg(test)]
pub(super) mod probe{
    pub(in crate::dos) use super::{alias,display,fcb,short,stamp};
}
