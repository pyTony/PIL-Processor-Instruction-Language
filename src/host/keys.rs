//! Native input state machine, independent of Win32 calls and testable on any host.
//! Physical identity survives layout/Shift changes. Text supplies the BIOS word;
//! it never creates a second IRQ make. Terminal taps and paste remain separate.
use super::{Event,Key,Mods,window_event,windows_key};
use crate::dine_window::Input;

#[derive(Default)]
pub(super) struct WindowKeys{
    held:Vec<(u8,bool)>,
    capture_key_down:bool,
    delivered:Vec<(u8,bool)>,
    // TranslateMessage follows a printable down with Text or DeadKey. Wait
    // for that translation so a chained BIOS handler receives the right word.
    // The third field records whether the physical press was an auto-repeat.
    pending:Option<(u8,bool,bool)>,
    // Track the most recent translated character per physical key so coalesced
    // repeat characters are tagged as repeats without misclassifying distinct
    // multi-character fallbacks (such as an uncomposed dead key).
    last_text:Option<((u8,bool),char)>,
    // Alt+letters, modified Tab and Alt+Esc must not depend on translated text.
    // Suppress any subsequent WM_CHAR/WM_SYSCHAR for those physical presses.
    physical_text_keys:Vec<(u8,bool)>,
}
fn edge(scan:u8,extended:bool,down:bool,repeat:bool,key:Option<(Key,Mods)>)->Event{
    Event::NativeKey{scan,extended,down,repeat,key}
}
impl WindowKeys{
    fn flush(&mut self,out:&mut Vec<Event>){
        if let Some((scan,extended,repeat))=self.pending.take(){out.push(edge(scan,extended,true,repeat,None));}
    }
    pub(super) fn input(&mut self,input:Input)->Vec<Event>{
        let mut out=Vec::new();
        match input{
            Input::Physical{vk,scan,extended,down,repeat,shift,ctrl,alt}=>{
                self.flush(&mut out);
                // Win32 sets KF_EXTENDED (bit 24) on VK_NUMLOCK (0x90, scan 0x45),
                // whereas PC/AT Set 1 NumLock is non-extended 45h/C5h.
                let extended=extended&&vk!=0x90;
                let id=(scan,extended);
                if vk==0x7a&&!down{self.capture_key_down=false;}
                if !down{
                    self.physical_text_keys.retain(|k|*k!=id);
                    if self.last_text.is_some_and(|(last_id,_)|last_id==id){self.last_text=None;}
                    if let Some(at)=self.held.iter().position(|k|*k==id){
                        self.held.remove(at);out.push(edge(scan,extended,false,false,None));
                    }
                }else if vk==0x7a&&(self.capture_key_down||ctrl&&shift&&!alt)&&!self.held.contains(&id){
                    if !self.capture_key_down{out.push(Event::Key(Key::F(11),Mods{shift,ctrl,alt}));}
                    self.capture_key_down=true;
                }else if scan!=0{
                    let m=Mods{shift,ctrl,alt};
                    // Host shortcuts never acquire a guest-held key. Their
                    // release is ignored, even if modifiers change first.
                    let mapped=window_event(Input::Key{vk,shift,ctrl,alt});
                    let shortcut=match mapped{
                        Some(Event::Key(Key::F(1..=4),_)) if ctrl&&shift&&!alt=>mapped,
                        Some(Event::Key(..))|None=>None,
                        other=>other,
                    };
                    if let Some(event)=shortcut{
                        if self.delivered.contains(&id){out.push(edge(scan,extended,false,false,None));}
                        if self.last_text.is_some_and(|(last_id,_)|last_id==id){self.last_text=None;}
                        self.held.retain(|k|*k!=id);
                        out.push(event);
                    }else{
                        // Alt+F4 is a guest chord, like other Alt+function keys.
                        // Pause's E1 sequence is not represented here. The
                        // enhanced Windows keys use ordinary E0 make/break.
                        if vk!=0x13{
                            let already_held=self.held.contains(&id);
                            if !already_held{self.held.push(id);}
                            if matches!(vk,0x5b|0x5c){
                                out.push(edge(scan,extended,true,already_held,None));
                            }else if vk==0x09&&(ctrl||alt)||vk==0x1b&&alt&&!ctrl{
                                if !self.physical_text_keys.contains(&id){self.physical_text_keys.push(id);}
                                let key=if vk==0x09{Key::Tab}else{Key::Escape};
                                for i in 0..repeat.max(1){out.push(edge(scan,extended,true,already_held||i>0,Some((key,m))));}
                            }else if alt&&!ctrl&&(0x41..=0x5a).contains(&vk){
                                // BIOS Alt+letter is scan:00h; in particular Alt+F
                                // must reach the guest even when WM_SYSCHAR is consumed
                                // by Windows system-menu processing. WM_SYSCHAR,
                                // if received, must not produce another make.
                                if !self.physical_text_keys.contains(&id){self.physical_text_keys.push(id);}
                                let key=(Key::Char(char::from(vk as u8)),m);
                                for i in 0..repeat.max(1){out.push(edge(scan,extended,true,already_held||i>0,Some(key)));}
                            }else if let Some(Event::Key(k,_))=windows_key(vk){
                                for i in 0..repeat.max(1){out.push(edge(scan,extended,true,already_held||i>0,Some((k,m))));}
                            }else if matches!(vk,0x10..=0x12|0xa0..=0xa5|0x14|0x90|0x91){out.push(edge(scan,extended,true,already_held,None));}
                            else{self.pending=Some((scan,extended,already_held));}
                        }
                    }
                }
            },
            Input::Text{scan,extended,ch,shift,ctrl,alt}=>{
                let id=(scan,extended);
                let is_repeat=if let Some((_,_,rep))=self.pending.filter(|(ps,pe,_)|(*ps,*pe)==id){
                    self.pending=None;
                    rep
                }else{
                    self.flush(&mut out);
                    self.last_text==Some((id,ch))
                };
                // Ignore queued text after focus loss; it must not re-press a key.
                if self.held.contains(&id)&&!self.physical_text_keys.contains(&id){
                    match window_event(Input::Char{ch,shift,ctrl,alt}){
                        Some(Event::Key(k,m))=>{
                            self.last_text=Some((id,ch));
                            out.push(edge(scan,extended,true,is_repeat,Some((k,m))));
                        },
                        Some(event)=>{
                            if self.delivered.contains(&id){out.push(edge(scan,extended,false,false,None));}
                            if self.last_text.is_some_and(|(last_id,_)|last_id==id){self.last_text=None;}
                            self.held.retain(|k|*k!=id);out.push(event);
                        },
                        None=>{
                            self.last_text=Some((id,ch));
                            out.push(edge(scan,extended,true,is_repeat,None));
                        },
                    }
                }
            },
            Input::FocusLost=>{
                self.capture_key_down=false;
                self.flush(&mut out);
                self.physical_text_keys.clear();
                self.last_text=None;
                for (scan,extended) in self.held.drain(..){out.push(edge(scan,extended,false,false,None));}
            },
            Input::DeadKey=>self.flush(&mut out),
            other=>{if let Some(event)=window_event(other){out.push(event);}},
        }
        for event in &out{
            if let Event::NativeKey{scan,extended,down,..}=*event{
                let id=(scan,extended);
                self.delivered.retain(|k|*k!=id);
                if down{self.delivered.push(id);}
            }
        }
        out
    }
}
