//! Bounded, opt-in observation of guest VGA register writes.
//! Samples only modeled register state, with no device reads or paging.
use super::vga::Vga;
use std::collections::VecDeque;

const FIRST:usize=256;
const LAST:usize=1024;

#[derive(Clone,Debug,PartialEq,Eq)]
pub(super) struct Registers{
    seq:[u8;5],gc:[u8;9],attr:[u8;21],crtc:[u8;25],color_io:bool,
}
impl Registers{
    pub(super) fn capture(v:&Vga)->Self{
        Self{seq:v.idle.seq,gc:v.idle.gc,attr:v.attr,crtc:*v.crtc(),color_io:v.color_io()}
    }
    fn changes(&self,after:&Self)->String{
        let mut changes=Vec::new();
        for (bank,before,after) in [
            ("seq",&self.seq[..],&after.seq[..]),
            ("gc",&self.gc[..],&after.gc[..]),
            ("attr",&self.attr[..],&after.attr[..]),
            ("crtc",&self.crtc[..],&after.crtc[..]),
        ]{
            for (index,(&old,&new)) in before.iter().zip(after).enumerate(){
                if old!=new{
                    changes.push(format!(r#"{{"bank":"{bank}","index":{index},"old":{old},"new":{new}}}"#));
                }
            }
        }
        if self.color_io!=after.color_io{
            changes.push(format!(r#"{{"bank":"misc_color_io","index":0,"old":{},"new":{}}}"#,u8::from(self.color_io),u8::from(after.color_io)));
        }
        changes.join(",")
    }
}

#[derive(Clone,Debug,Default)]
pub(super) struct Trace{total:u64,first:Vec<String>,last:VecDeque<String>}
impl Trace{
    pub(super) fn record(&mut self,cs:u16,eip:u32,vm86:bool,cr3:u32,port:u16,width:u8,value:u32,mode_sets:u64,before:Registers,after:Registers){
        if before==after{return;}
        self.total+=1;
        let changes=before.changes(&after);
        let entry=format!(r#"{{"sequence":{},"cs":{cs},"eip":{eip},"vm86":{vm86},"cr3":{cr3},"port":{port},"width":{width},"value":{value},"mode_sets":{mode_sets},"changes":[{changes}]}}"#,self.total);
        if self.first.len()<FIRST{self.first.push(entry.clone());}
        if self.last.len()==LAST{self.last.pop_front();}
        self.last.push_back(entry);
    }
    pub(super) fn json(&self)->String{
        format!(r#"{{"enabled":true,"total":{},"first":[{}],"last":[{}]}}"#,self.total,self.first.join(","),self.last.iter().map(String::as_str).collect::<Vec<_>>().join(","))
    }
}
