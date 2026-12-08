//! Bounded decoded-instruction/PIL cache. Guest execution still interprets tokens.
use std::collections::BTreeMap;
use std::rc::Rc;
use super::guest::{Decoded,GuestError,Image};
use super::memory::Ram;

/// Decoded instructions kept. A large interpreter loop can run several
/// thousand distinct instructions; with 256 the cache emptied itself every
/// few hundred steps and nearly every step recompiled PIL.
pub const CAPACITY:usize=8192;
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub struct Stats {pub hits:u64,pub misses:u64,pub invalidations:u64,pub evictions:u64}
#[derive(Clone,Debug)]
struct Entry {image:Image,signature:[u8;15],decoded:Rc<Decoded>,code_stamp:Option<super::memory::CodeStamp>}
impl Entry {
    fn unchanged(&self,image:&Image,ram:&Ram,eip:u32)->bool{
        self.code_stamp.is_some_and(|stamp|image.segments[1].base.checked_add(eip).is_some_and(|at|ram.code_unchanged(stamp,at,self.decoded.length as usize)))
    }
}
const VARIANTS:usize=4;
#[derive(Clone,Debug)]
pub struct DecodeCache {enabled:bool,capacity:usize,entries:BTreeMap<u32,Vec<Entry>>,fast:Box<[Option<(u32,Entry)>]>,stats:Stats}
impl Default for DecodeCache {
    fn default()->Self {Self{enabled:true,capacity:CAPACITY,entries:BTreeMap::new(),fast:(0..CAPACITY).map(|_|None).collect(),stats:Stats::default()}}
}
fn same_bucket_slot(a:&Image,b:&Image)->bool{
    if a.real_mode && b.real_mode {return true;}
    !a.real_mode && !b.real_mode && a.selectors==b.selectors && a.paging==b.paging && (!a.paging || a.controls[1]==b.controls[1])
}
impl DecodeCache {
    /// A smaller cache, so tests can fill one with a small image.
    #[cfg(any(test,feature="test-support"))]
    pub fn with_capacity(capacity:usize)->Self{Self{capacity:capacity.clamp(1,CAPACITY),..Self::default()}}
    pub fn enabled(&self)->bool {self.enabled}
    pub fn stats(&self)->Stats {self.stats}
    pub fn clear(&mut self) {self.entries.clear();self.fast.fill(None);self.stats=Stats::default();}
    pub fn set_enabled(&mut self,enabled:bool) {self.enabled=enabled;self.clear();}
    pub fn summary(&self)->String {
        format!("cache={} entries={}/{} hits={} misses={} invalidations={} evictions={}",if self.enabled{"on"}else{"off"},self.entries.len(),self.capacity,self.stats.hits,self.stats.misses,self.stats.invalidations,self.stats.evictions)
    }
    pub fn fetch(&mut self,image:&Image,ram:&Ram,eip:u32)->Result<Rc<Decoded>,GuestError> {
        if !self.enabled {return image.decode(ram,eip).map(Rc::new);}
        let tag=(u32::from(image.selectors[1])<<4)^u32::from(image.selectors[5])^(if image.paging{image.controls[1]}else{0});
        let slot=(((eip^(eip>>8))^tag) as usize)&(CAPACITY-1);
        if let Some((cached_eip,entry))=&self.fast[slot] {
            if *cached_eip==eip && entry.image.same_code_context(image) {
                if entry.unchanged(image,ram,eip){self.stats.hits+=1;return Ok(Rc::clone(&entry.decoded));}
                if let Ok(signature)=image.fetch_signature(ram,eip,entry.decoded.length) {
                    if signature==entry.signature {
                        // A write reached the instruction's line but left
                        // its bytes: trust them again from here.
                        let decoded=Rc::clone(&entry.decoded);let length=entry.decoded.length as usize;
                        let stamp=image.segments[1].base.checked_add(eip).and_then(|at|ram.watch_code(at,length));
                        if let Some((_,entry))=&mut self.fast[slot]{entry.code_stamp=stamp;}
                        if let Some(bucket)=self.entries.get_mut(&eip){
                            if let Some(e)=bucket.iter_mut().find(|e|e.image.same_code_context(image)){e.code_stamp=stamp;}
                        }
                        self.stats.hits+=1;return Ok(decoded);
                    }
                }
            }
        }
        if let Some(bucket)=self.entries.get_mut(&eip) {
            for idx in 0..bucket.len() {
                if bucket[idx].image.same_code_context(image) {
                    if bucket[idx].unchanged(image,ram,eip){
                        let e=bucket[idx].clone();
                        self.fast[slot]=Some((eip,e.clone()));self.stats.hits+=1;return Ok(Rc::clone(&e.decoded));
                    }
                    // A write reached the instruction's line: compare its bytes,
                    // and trust them again from here if they are the same.
                    match image.fetch_signature(ram,eip,bucket[idx].decoded.length) {
                        Ok(signature) if signature==bucket[idx].signature=>{
                            let length=bucket[idx].decoded.length as usize;
                            let stamp=image.segments[1].base.checked_add(eip).and_then(|at|ram.watch_code(at,length));
                            bucket[idx].code_stamp=stamp;
                            let e=bucket[idx].clone();
                            self.fast[slot]=Some((eip,e.clone()));
                            self.stats.hits+=1;return Ok(Rc::clone(&e.decoded));
                        }
                        Err(error)=>{
                            if !image.paging || bucket[idx].image.controls[1]==image.controls[1] {
                                if self.fast[slot].as_ref().is_some_and(|(k,e)|*k==eip&&same_bucket_slot(&e.image,image)){self.fast[slot]=None;}
                                bucket.remove(idx);
                                if bucket.is_empty(){self.entries.remove(&eip);}
                                self.stats.invalidations+=1;
                                return Err(error);
                            }
                        }
                        _=>{}
                    }
                }
            }
            if let Some(idx)=bucket.iter().position(|e|same_bucket_slot(&e.image,image)) {
                if self.fast[slot].as_ref().is_some_and(|(k,e)|*k==eip&&same_bucket_slot(&e.image,image)){self.fast[slot]=None;}
                bucket.remove(idx);
                if bucket.is_empty(){self.entries.remove(&eip);}
                self.stats.invalidations+=1;
            }
        }
        self.stats.misses+=1;
        let decoded=Rc::new(image.decode(ram,eip)?);
        let signature=image.fetch_signature(ram,eip,decoded.length)?;
        if !self.entries.contains_key(&eip) && self.entries.len()>=self.capacity {
            self.stats.evictions+=self.entries.len() as u64;self.entries.clear();self.fast.fill(None);
        }
        let code_stamp=image.segments[1].base.checked_add(eip).and_then(|at|ram.watch_code(at,decoded.length as usize));
        let entry=Entry{image:image.clone(),signature,decoded:Rc::clone(&decoded),code_stamp};
        self.fast[slot]=Some((eip,entry.clone()));
        let bucket=self.entries.entry(eip).or_default();
        if bucket.len()>=VARIANTS{bucket.pop();}
        bucket.insert(0,entry);
        Ok(decoded)
    }
}
#[cfg(test)]
#[path="../../../tests/unit/cache.rs"]
mod tests;
