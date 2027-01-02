//! `pil --dos-console`: a DOS session in this process with its own keyboard
//! and screen, for every program alike.
//!
//! DINE_TEXT=viewer serves the local display without a terminal or window. `--tty` draws the text page in the host
//! terminal with ANSI sequences and reads keys in raw mode; on Windows a
//! graphics mode opens the console window too. `--window` is a window (Win32
//! on Windows; on Linux and Termux:X11 an X11 window, `--features x11`) that
//! draws the text page at VGA resolution (dos_vga_text), the graphics
//! modes through `desktop_vga_frame`, and takes keyboard and mouse input.
//!
//! Host keys become the words the IBM BIOS stores (scan code high, ASCII
//! low) and go through the BIOS keyboard ring, or IRQ1 when the program owns
//! INT 09h, exactly as `--dos-session` keys do. Line editing and history are
//! therefore the program's own: a shell's arrows, command recall and
//! Ctrl+C work as they would on a PC. Nothing here knows which program runs.
use super::session::Session;
pub(crate) use crate::dos_config::HostPointer;
use super::*;
use std::sync::mpsc;
use std::time::{Duration,Instant};

/// A host key, before the BIOS mapping.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Key{Char(char),Enter,Backspace,Tab,Escape,Up,Down,Left,Right,Home,End,PageUp,PageDown,Insert,Delete,F(u8)}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub(crate) struct Mods{pub(crate) shift:bool,pub(crate) ctrl:bool,pub(crate) alt:bool}

/// What a front end hands the loop.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
#[cfg_attr(not(any(windows,all(unix,feature="x11"))),allow(dead_code))]
pub(crate) enum Event{
    Key(Key,Mods),
    /// Held-key auto-repeat from a terminal front end.
    KeyRepeat(Key,Mods),
    /// Physical set-1 identity plus optional layout-translated BIOS key.
    NativeKey{scan:u8,extended:bool,down:bool,repeat:bool,key:Option<(Key,Mods)>},
    /// Host NumLock toggle state reported by a window front end.
    HostNumLock(bool),
    /// Host Caps Lock toggle state reported by a window front end.
    HostCapsLock(bool),
    /// Ctrl+Break.
    Break,
    /// The pointer at a fraction of the drawn screen: x/width, y/height;
    /// `shift` when Shift is held (a drag then selects host text).
    Mouse{x:i32,y:i32,width:i32,height:i32,buttons:u16,shift:bool,raw_deltas:bool},
    /// Raw relative hardware motion from the window (continues past screen edges).
    MouseDelta{dx:i32,dy:i32,shift:bool},
    /// Ctrl+Shift+C: copy the selection, or the whole screen.
    Copy,
    /// Ctrl+Shift+V or Shift+Insert: type the host clipboard.
    Paste,
    HostMenu,
    HostCommand(u16),
    CloseRequested,
    Quit,
}

#[cfg(any(windows,all(unix,feature="x11"),test))]
#[path="keys.rs"]
mod host_keys;

/// The keys that type pasted `text`. Dine's DOS reads BIOS words; a booted
/// machine gets key presses on the guest's layout (`guest-keymap`), after
/// releases of the modifiers the paste shortcut may still hold.
fn pasted(session:&Session,text:Option<String>)->Vec<PendingKey>{
    let Some(text)=text else{return Vec::new()};
    if !session.machine().is_some_and(|p|p.booted){return select::paste_keys(&text).into_iter().map(PendingKey::from).collect();}
    let mut keys:Vec<_>=super::guest_keymap::RELEASE_MODIFIERS.into_iter()
        .map(|(scan,extended,down,word)|PendingKey::Paste{scan,extended,down,word,start:false}).collect();
    // Normalize CRLF before grouping: one character is one complete
    // modifier/make/break sequence, including any dead-key space.
    for ch in text.replace("\r\n","\n").replace('\r',"\n").chars(){
        let mut buf=[0;4];
        keys.extend(super::guest_keymap::edges(session.keymap,ch.encode_utf8(&mut buf)).into_iter().enumerate()
            .map(|(i,(scan,extended,down,word))|PendingKey::Paste{scan,extended,down,word,start:i==0}));
    }
    keys
}

/// The keys for one host key (`--tty`, the window's untranslated keys).
/// Dine's DOS takes its BIOS word; a booted machine, whose own IRQ1
/// handler reads scan codes, gets the key presses on the guest's layout
/// (Backspace as key 0Eh, not the DEL byte the terminal sent; arrows as
/// E0h keys, not ESC [ A typed as text).
fn typed(session:&Session,key:Key,mods:Mods)->Vec<PendingKey>{
    let word=bios_word(key,mods);
    if !session.machine().is_some_and(|p|p.booted){return word.into_iter().map(PendingKey::from).collect();}
    super::guest_keymap::key_edges(session.keymap,key,mods,word).into_iter()
        .map(|(scan,extended,down,word)|PendingKey::Native{scan,extended,down,word}).collect()
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum PendingKey{
    Tap(u16),
    Native{scan:u8,extended:bool,down:bool,word:Option<u16>},
    Paste{scan:u8,extended:bool,down:bool,word:Option<u16>,start:bool},
}
impl From<u16> for PendingKey{fn from(word:u16)->Self{Self::Tap(word)}}
impl PendingKey{
    fn send(self,session:&mut Session)->Result<bool,String>{
        match self{
            Self::Tap(word)=>session.key(word as u8,(word>>8)as u8),
            Self::Native{scan,extended,down,word}|Self::Paste{scan,extended,down,word,..}=>session.native_key(scan,extended,down,word),
        }
    }
}

/// Finish a partially delivered character (including its key releases).
/// Drop only unstarted clipboard characters, never physical key events.
fn cancel_paste(pending:&mut std::collections::VecDeque<PendingKey>)->usize{
    let mut leading=true;
    let mut cancelled=0;
    pending.retain(|key|match key{
        PendingKey::Paste{start,..}=>{
            if *start{leading=false;cancelled+=1;}
            leading
        }
        _=>{leading=false;true}
    });
    cancelled
}

/// Clipboard typing is paced independently of physical keys and Dine's
/// DOS clipboard. No catch-up bursts after a slow frame or paused guest.
/// Character starts wait for both a wall-clock interval and minimum guest
/// instruction progress (unless the guest is already waiting for input), with
/// a longer settle delay after Enter so the guest can process line submission.
struct PastePacer{
    interval:Duration,
    newline_interval:Duration,
    min_steps:usize,
    newline_steps:usize,
    next:Option<Instant>,
    next_steps:Option<usize>,
}
impl PastePacer{
    fn new(rate:Option<&str>)->Self{
        let cps=rate.and_then(|s|s.parse::<u32>().ok()).filter(|n|(1..=200).contains(n)).unwrap_or(15);
        let interval=Duration::from_secs_f64(1.0/f64::from(cps));
        let min_steps=if cps>15{((50_000u64*15)/u64::from(cps)).max(5_000) as usize}else{50_000};
        Self{
            interval,
            newline_interval:interval*3,
            min_steps,
            newline_steps:min_steps.saturating_mul(3),
            next:None,
            next_steps:None,
        }
    }
    fn ready(&self,key:PendingKey,now:Instant,steps:usize,guest_idle:bool)->bool{
        if !matches!(key,PendingKey::Paste{start:true,..}){return true;}
        self.next.is_none_or(|at|now>=at)
            &&(guest_idle||self.next_steps.is_none_or(|at|steps>=at))
    }
    fn sent(&mut self,key:PendingKey,now:Instant,steps:usize){
        match key{
            PendingKey::Paste{scan:0x1c,extended:false,down:false,..}=>{
                self.next=Some(now+self.newline_interval);
                self.next_steps=Some(steps.saturating_add(self.newline_steps));
            },
            PendingKey::Paste{start:true,..}=>{
                self.next=Some(now+self.interval);
                self.next_steps=Some(steps.saturating_add(self.min_steps));
            },
            _=>{},
        }
    }
}

// US-layout set 1 scan codes of the keys that type ASCII.
const ROWS:[(&str,u8);4]=[("1234567890-=",0x02),("qwertyuiop[]",0x10),("asdfghjkl;'`",0x1e),("zxcvbnm,./",0x2c)];
pub(super) const SHIFTED:&str="!@#$%^&*()_+{}:\"~<>?|";
const UNSHIFTED:&str="1234567890-=[];'`,./\\";
pub(super) fn scan_of(c:char)->Option<u8>{
    let c=c.to_ascii_lowercase();
    let c=SHIFTED.find(c).and_then(|i|UNSHIFTED[i..].chars().next()).unwrap_or(c);
    match c{'\\'=>return Some(0x2b),' '=>return Some(0x39),_=>{}}
    ROWS.iter().find_map(|(row,start)|row.find(c).map(|i|start+i as u8))
}
/// CP437 byte of a host character, for 80h-FFh and the symbols at 14h/15h.
fn cp437(c:char)->Option<u8>{
    if c.is_ascii(){return Some(c as u8);}
    let bytes=crate::dos_encoding::command_line(&c.to_string()).ok()?;
    if let [b]=bytes[..]{return Some(b);}
    match c{'¶'=>Some(0x14),'§'=>Some(0x15),_=>None}
}

/// The modifiers of a typed character. On Windows AltGr arrives as Ctrl+Alt
/// together with the character it typed (@, \, |, {, [, ], } and $ on a
/// Finnish keyboard): that character is typed plainly, as a DOS keyboard
/// driver would give it, not as a Ctrl or Alt combination. (The euro sign
/// has no code page 437 character and types nothing.)
pub(crate) fn typed_mods(c:char,m:Mods)->Mods{
    if m.ctrl&&m.alt&&!c.is_control(){Mods{ctrl:false,alt:false,..m}}else{m}
}
/// The BIOS keyboard word for a host key, as INT 16h AH=10h returns it
/// (IBM PC/AT BIOS tables), or None for keys DOS never sees.
pub(crate) fn bios_word(key:Key,m:Mods)->Option<u16>{
    let w=|scan:u8,ascii:u8|Some(u16::from(scan)<<8|u16::from(ascii));
    // (plain, Ctrl, Alt) scan codes of the keys that type nothing.
    let block=|plain:u8,ctrl:u8,alt:u8|w(if m.alt{alt}else if m.ctrl{ctrl}else{plain},0);
    match key{
        Key::Up=>block(0x48,0x8d,0x98),Key::Down=>block(0x50,0x91,0xa0),
        Key::Left=>block(0x4b,0x73,0x9b),Key::Right=>block(0x4d,0x74,0x9d),
        Key::Home=>block(0x47,0x77,0x97),Key::End=>block(0x4f,0x75,0x9f),
        Key::PageUp=>block(0x49,0x84,0x99),Key::PageDown=>block(0x51,0x76,0xa1),
        Key::Insert=>block(0x52,0x92,0xa2),Key::Delete=>block(0x53,0x93,0xa3),
        Key::Enter=>if m.alt{w(0x1c,0)}else if m.ctrl{w(0x1c,0x0a)}else{w(0x1c,0x0d)},
        Key::Backspace=>if m.alt{w(0x0e,0)}else if m.ctrl{w(0x0e,0x7f)}else{w(0x0e,0x08)},
        Key::Tab=>if m.alt{w(0xa5,0)}else if m.ctrl{w(0x94,0)}else if m.shift{w(0x0f,0)}else{w(0x0f,0x09)},
        Key::Escape=>if m.alt{w(0x01,0)}else{w(0x01,0x1b)},
        Key::F(n @ 1..=10)=>{
            let n=n-1;
            w(if m.alt{0x68+n}else if m.ctrl{0x5e+n}else if m.shift{0x54+n}else{0x3b+n},0)
        },
        Key::F(n @ 11..=12)=>{
            let n=n-11;
            w(if m.alt{0x8b+n}else if m.ctrl{0x89+n}else if m.shift{0x87+n}else{0x85+n},0)
        },
        Key::F(_)=>None,
        Key::Char(c)=>{
            if m.alt{
                // Alt with a letter or a top-row key: ASCII 0, the key's scan
                // code (78h-83h for 1-0, - and =).
                let lower=c.to_ascii_lowercase();
                if lower.is_ascii_lowercase(){return w(scan_of(lower)?,0);}
                if let Some(i)="1234567890-=".find(c){return w(0x78+i as u8,0);}
                return None;
            }
            // WM_CHAR already translates Ctrl+letter into a control byte,
            // while retaining the Ctrl modifier. Accept that byte before
            // attempting to translate an ordinary letter a second time.
            if (1..=26).contains(&(c as u32)){
                let letter=char::from(c as u8+0x60);return w(scan_of(letter)?,c as u8);
            }
            if m.ctrl{
                if c.is_ascii_alphabetic(){let l=c.to_ascii_lowercase();return w(scan_of(l)?,l as u8-0x60);}
                return match c{'['=>w(0x1a,0x1b),'\\'=>w(0x2b,0x1c),']'=>w(0x1b,0x1d),'6'|'^'=>w(0x07,0x1e),'-'|'_'=>w(0x0c,0x1f),'2'|'@'|' '=>w(0x03,0),_=>None};
            }
            let byte=cp437(c)?;
            if byte<0x20&&!matches!(byte,0x14|0x15){return None;}
            // Letters beyond ASCII take the scan code of the key they sit on
            // in the Nordic layouts; other characters get 0.
            let scan=scan_of(c).unwrap_or(match c.to_lowercase().next().unwrap_or(c){'å'=>0x1a,'ä'|'æ'=>0x28,'ö'|'ø'=>0x27,'§'|'½'=>0x29,_=>0});
            w(scan,byte)
        },
    }
}

/// A physical Alt+letter is identified by its actual set-1 scan code,
/// not by a US layout lookup. DOS INT 16h returns scan:00h for Alt+letters,
/// including on layouts where the host virtual key and physical position differ.
fn native_bios_word(scan:u8,key:Option<(Key,Mods)>)->Option<u16>{
    let (key,mods)=key?;
    match key {
        Key::Char(c) if mods.alt&&!mods.ctrl&&c.is_ascii_alphabetic()
            =>Some(u16::from(scan)<<8),
        _=>bios_word(key,mods),
    }
}

/// Terminal input in raw mode: bytes to keys. ESC alone is the Esc key only
/// after a short pause (`flush`); ESC [ and ESC O start VT sequences, ESC
/// and another key is Alt with that key. Ctrl+] (1Dh) ends the console.
#[derive(Default)]
#[cfg(test)]
#[cfg_attr(windows,allow(dead_code))]
pub(crate) struct VtParser{pending:Vec<u8>}
#[cfg(test)]
#[cfg_attr(windows,allow(dead_code))]
impl VtParser{
    pub(crate) fn feed(&mut self,byte:u8,out:&mut Vec<Event>){
        self.pending.push(byte);
        loop{
            match self.parse(){
                Parsed::Done(event,used)=>{
                    self.pending.drain(..used);
                    if let Some(event)=event{out.push(event);}
                    if self.pending.is_empty(){return;}
                },
                Parsed::More=>return,
            }
        }
    }
    /// The pause after a lone ESC (or an unfinished sequence) has passed.
    pub(crate) fn flush(&mut self,out:&mut Vec<Event>){
        if self.pending.is_empty(){return;}
        let rest=std::mem::take(&mut self.pending);
        // An unfinished ESC sequence ends as Esc and the bytes after it.
        out.push(Event::Key(Key::Escape,Mods::default()));
        for b in rest.into_iter().skip(1){self.feed(b,out);}
        if self.pending==[0x1b]{self.pending.clear();out.push(Event::Key(Key::Escape,Mods::default()));}
    }
    pub(crate) fn waiting(&self)->bool{!self.pending.is_empty()}
    fn parse(&self)->Parsed{
        let p=&self.pending;
        let plain=Mods::default();
        let key=|k:Key,m:Mods,n:usize|Parsed::Done(Some(Event::Key(k,m)),n);
        match p[0]{
            0x1b=>{
                if p.len()<2{return Parsed::More;}
                match p[1]{
                    b'['|b'O'=>self.sequence(),
                    0x1b=>Parsed::Done(Some(Event::Key(Key::Escape,plain)),1),
                    _=>{
                        // Alt with the key after ESC.
                        let inner=VtParser{pending:p[1..].to_vec()};
                        match inner.parse(){
                            Parsed::More=>Parsed::More,
                            Parsed::Done(Some(Event::Key(k,mut m)),n)=>{m.alt=true;key(k,m,n+1)},
                            Parsed::Done(e,n)=>Parsed::Done(e,n+1),
                        }
                    },
                }
            },
            0x0d|0x0a=>key(Key::Enter,plain,1),
            0x7f|0x08=>key(Key::Backspace,plain,1),
            0x09=>key(Key::Tab,plain,1),
            0x1d=>Parsed::Done(Some(Event::Quit),1),
            0x00=>key(Key::Char(' '),Mods{ctrl:true,..plain},1),
            b @ 1..=26=>key(Key::Char(char::from(b+0x60)),Mods{ctrl:true,..plain},1),
            b @ 0x1c..=0x1f=>key(Key::Char(char::from(b+0x40)),Mods{ctrl:true,..plain},1),
            b if b<0x80=>key(Key::Char(char::from(b)),plain,1),
            b=>{
                let len=if b>=0xf0{4}else if b>=0xe0{3}else if b>=0xc0{2}else{return Parsed::Done(None,1)};
                if p.len()<len{return Parsed::More;}
                match std::str::from_utf8(&p[..len]).ok().and_then(|s|s.chars().next()){
                    Some(c)=>key(Key::Char(c),plain,len),
                    None=>Parsed::Done(None,1),
                }
            },
        }
    }
    fn sequence(&self)->Parsed{
        let p=&self.pending;
        // ESC [ params final, or ESC O final.
        let Some(end)=p[2..].iter().position(|b|(0x40..=0x7e).contains(b)).map(|i|i+2) else {
            return if p.len()>16{Parsed::Done(None,p.len())}else{Parsed::More};
        };
        let params:Vec<u32>=std::str::from_utf8(&p[2..end]).unwrap_or("").split(';').map(|x|x.parse().unwrap_or(0)).collect();
        // xterm modifier parameter: 1 + Shift(1) + Alt(2) + Ctrl(4).
        let bits=params.get(1).copied().unwrap_or(1).saturating_sub(1);
        let m=Mods{shift:bits&1!=0,alt:bits&2!=0,ctrl:bits&4!=0};
        let k=match p[end]{
            b'A'=>Some(Key::Up),b'B'=>Some(Key::Down),b'C'=>Some(Key::Right),b'D'=>Some(Key::Left),
            b'H'=>Some(Key::Home),b'F'=>Some(Key::End),b'Z'=>return Parsed::Done(Some(Event::Key(Key::Tab,Mods{shift:true,..Mods::default()})),end+1),
            b'P'=>Some(Key::F(1)),b'Q'=>Some(Key::F(2)),b'R'=>Some(Key::F(3)),b'S'=>Some(Key::F(4)),
            b'~'=>match params.first().copied().unwrap_or(0){
                1|7=>Some(Key::Home),2=>Some(Key::Insert),3=>Some(Key::Delete),4|8=>Some(Key::End),
                5=>Some(Key::PageUp),6=>Some(Key::PageDown),
                n @ 11..=15=>Some(Key::F((n-10) as u8)),n @ 17..=21=>Some(Key::F((n-11) as u8)),
                23=>Some(Key::F(11)),24=>Some(Key::F(12)),_=>None,
            },
            _=>None,
        };
        Parsed::Done(k.map(|k|Event::Key(k,m)),end+1)
    }
}
#[cfg_attr(windows,allow(dead_code))]
#[cfg(test)]
enum Parsed{Done(Option<Event>,usize),More}

/// IBM PC symbols for the glyphs of 00h-1Fh and 7Fh.
// Escaped so compiler diagnostics stay ASCII (Windows CI reads them as cp1252).
const LOW:[char;32]=[' ','\u{263a}','\u{263b}','\u{2665}','\u{2666}','\u{2663}','\u{2660}','\u{2022}','\u{25d8}','\u{25cb}','\u{25d9}','\u{2642}','\u{2640}','\u{266a}','\u{266b}','\u{263c}','\u{25ba}','\u{25c4}','\u{2195}','\u{203c}','\u{b6}','\u{a7}','\u{25ac}','\u{21a8}','\u{2191}','\u{2193}','\u{2192}','\u{2190}','\u{221f}','\u{2194}','\u{25b2}','\u{25bc}'];
fn glyph(b:u8)->char{
    match b{0..=31=>LOW[usize::from(b)],0x7f=>'\u{2302}',_=>crate::dos_encoding::decode(&[b]).chars().next().unwrap_or(' ')}
}
/// CGA colour index to the ANSI colour number.
const ANSI:[u8;8]=[0,4,2,6,1,5,3,7];

/// ANSI text for the rows of `cells` that differ from `previous`, ending
/// with the cursor at its place.
pub(crate) fn ansi_frame(cells:&[u8],columns:u32,cursor:(u32,u32),cursor_visible:bool,previous:Option<&[u8]>)->String{
    let columns=columns as usize;let row_bytes=columns*2;
    let mut out=String::new();
    for row in 0..cells.len()/row_bytes{
        let line=&cells[row*row_bytes..(row+1)*row_bytes];
        if previous.and_then(|p|p.get(row*row_bytes..(row+1)*row_bytes))==Some(line){continue;}
        out.push_str(&format!("\x1b[{};1H",row+1));
        let mut attr=None;
        for cell in line.chunks(2){
            if attr!=Some(cell[1]){
                let a=cell[1];
                let fg=if a&8!=0{90}else{30}+ANSI[usize::from(a&7)];
                let bg=40+ANSI[usize::from((a>>4)&7)];
                out.push_str(&format!("\x1b[0;{fg};{bg}m"));
                attr=Some(a);
            }
            out.push(glyph(cell[0]));
        }
    }
    out.push_str(&format!("\x1b[0m\x1b[{};{}H\x1b[?25{}",cursor.0+1,cursor.1+1,if cursor_visible{'h'}else{'l'}));
    out
}

#[cfg(any(windows,all(unix,feature="x11"),test))]
pub(crate) use super::vga_text::text_pixels;
/// The BIOS cursor (0040:0050 for the page, shape at 0040:0060) on a 16-line
/// cell, or None when it is off. In a booted machine the shape is the CRTC's
/// cursor start and end registers, as the display hardware draws it.
pub(crate) fn cursor_shape(p:&Loaded)->Option<(u32,u32)>{
    let (start,end)=if p.booted{p.vga.cursor_registers()}else{
        let byte=|at|p.ram.load(at,MemWidth::Byte).ok();
        (byte(0x461)? as u8,byte(0x460)? as u8)
    };
    super::vga_text::cursor_lines(start,end)
}
pub(crate) fn graphics_mode(p:&Loaded)->bool{
    p.vga.vbe.active.is_some()||super::console::shown_mode(p).is_ok_and(|d|!matches!(d.mode&0x7f,0..=3|7))
}
fn serial_mouse_range(p:&Loaded)->(i32,i32){
    if let Some(vbe)=p.vga.vbe.active{return (i32::from(vbe.width),i32::from(vbe.height));}
    match super::console::shown_mode(p).map_or(3,|d|d.mode&0x7f){
        4|5|0x0d|0x13=>(320,200),
        6|0x0e=>(640,200),
        0x10=>(640,350),
        0x12=>(640,480),
        _=>(640,200),
    }
}
fn serial_mouse_steps(dx:i32,dy:i32,prev_btns:u16,btns:u16,raw_deltas:bool)->[Option<(i32,i32,u16)>;2]{
    if raw_deltas{
        return [(btns!=prev_btns).then_some((0,0,btns)),None];
    }
    if dx==0&&dy==0&&btns==prev_btns{return [None,None];}
    if (dx!=0||dy!=0)&&(btns&!prev_btns)!=0{
        [Some((dx,dy,prev_btns)),Some((0,0,btns))]
    }else{
        [Some((dx,dy,btns)),None]
    }
}
fn relative_mouse_active(p:&Loaded)->bool{
    p.booted&&(p.com1.as_ref().is_some_and(crate::pc::serial::Serial::mouse_active)||p.speaker.ps2_mouse_active())
}
fn serial_mouse_active(session:&Session)->bool{
    session.machine().is_some_and(relative_mouse_active)
}
#[cfg(any(windows,all(unix,feature="x11"),test))]
fn guest_mouse_visible(p:&Loaded)->bool{
    p.dos.mouse.view().visible||relative_mouse_active(p)
}

/// Options of `pil --dos-console`.
pub(crate) struct Options{pub(crate) window:bool,pub(crate) mouse:bool,pub(crate) ansi:bool,pub(crate) country:Option<u16>,pub(crate) utc_offset:Option<i64>,
    /// The host pointer over the window (Windows); the terminal ignores it.
    pub(crate) host_pointer:HostPointer,
    /// PC speaker volume 0..100, 0 silent (`speaker_volume`).
    pub(crate) speaker_volume:u8,
    /// The year the RTC runs in (`--rtc-year`), else this computer's.
    pub(crate) rtc_year:Option<u32>,
    /// The guest's keyboard layout for a paste into a booted machine
    /// (`--guest-keymap`), else US.
    pub(crate) guest_keymap:Option<super::guest_keymap::Keymap>,
    /// Optional CPU speed throttle in kHz (`--mhz`, `mhz = ...`); `None` runs at max host speed.
    pub(crate) cpu_khz:Option<u32>}

/// Run the session until the program ends, it stops, or the user quits.
/// Returns the closing text for the host terminal: when the program ended
/// or stopped, the last lines it left on the screen (the window or the
/// terminal's alternate screen is gone by then), then the closing line.
pub(crate) fn run(session:&mut Session,options:&Options,viewer:bool)->Result<String,String>{
    let (tx,rx)=mpsc::channel();
    let mut front=Front::open_console(options.window,tx,viewer)?;
    let result=run_on(session,options,&mut front,&rx);
    drop(front);
    let line=result?;
    if matches!(session.status().0,"running"|"waiting_input"){return Ok(line);}
    let tail=select::screen_text(session).map(|(columns,_,text)|last_lines(&text,columns,CLOSING_LINES)).unwrap_or_default();
    Ok(if tail.is_empty(){line}else{format!("{tail}\n{line}")})
}
/// Screen lines repeated on the host terminal when a program ends.
const CLOSING_LINES:usize=4;
/// The last `count` lines of a text grid with text on them, as host
/// text (trailing blanks and blank lines at the end left out).
pub(crate) fn last_lines(text:&[u8],columns:u32,count:usize)->String{
    let all=select::copy_text(text,columns,None);
    let lines:Vec<&str>=all.split("\r\n").collect();
    let first=lines.len().saturating_sub(count);
    lines[first..].iter().skip_while(|l|l.is_empty()).copied().collect::<Vec<_>>().join("\n")
}
/// Apply the same console settings to interactive and redirected sessions.
pub(crate) fn configure(session:&mut Session,options:&Options)->Result<(),String>{
    let offset=options.utc_offset.unwrap_or_else(local_utc_offset);
    let commands:Vec<String>=if session.restored_state{
        let need_clock=session.machine().is_some_and(|p|p.clock_offset.is_none());
        [need_clock.then(||format!("clock {offset}")),options.guest_keymap.map(|k|format!("guest-keymap {}",k.name()))]
            .into_iter().flatten().collect()
    }else{
        [Some(format!("clock {offset}")),options.country.map(|c|format!("country {c}")),
            options.rtc_year.map(|y|format!("rtc-year {y}")),options.guest_keymap.map(|k|format!("guest-keymap {}",k.name())),options.ansi.then(||"ansi on".to_string()),options.mouse.then(||"mouse on".to_string())]
            .into_iter().flatten().collect()
    };
    for command in commands{
        let (reply,_)=session.command(0,&command)?;
        if reply.contains("\"ok\":false"){return Err(format!("{command}: {reply}"));}
    }
    Ok(())
}
/// Run on the setup screen's already-open frontend.
pub(crate) fn run_on(session:&mut Session,options:&Options,front:&mut Front,rx:&mpsc::Receiver<Event>)->Result<String,String>{
    configure(session,options)?;
    if std::env::var_os("PIL_SERVICE_TRACE").is_some(){let _=session.enable_service_trace();}
    front.reset();
    #[cfg(windows)]
    crate::dine_window::Window::booted_keyboard(session.machine().is_some_and(|p|p.booted));
    let initial_disks=sample_disks(session);
    front.title(&console_title(session.machine().is_some_and(|p|p.booted),&disk_activity(initial_disks,initial_disks),None));
    front.host_pointer=options.host_pointer;
    front.cpu_khz=options.cpu_khz;
    // Changes from before this run (a setup screen, an earlier program) are not sounded.
    if let Some(p)=session.machine_mut(){p.speaker.take_sound();p.sb.take_pcm();p.speaker.pci.audio.take_pcm();}
    let mut sound=speaker::Sound::host(options.speaker_volume);
    let mut sb_sound=sb_audio::Sound::host(options.speaker_volume);
    // Opt-in raw guest diagnostics. Never redirect host or guest input, and
    // never make unavailable host logging a reason for a guest to stop.
    let mut com1_log=if std::env::var_os("PIL_COM1_LOG").is_some(){
        match serial_capture::Log::open(){
            Ok(log)=>{eprintln!("Capturing guest COM1 to {}",log.path().display());Some(log)},
            Err(e)=>{eprintln!("COM1 capture could not start: {e}");None},
        }
    }else{None};
    let result=drive(session,front,rx,&mut sound,&mut sb_sound,&mut com1_log);
    front.defer_close(false);
    // Also save bytes pending after an early error or frontend close.
    if com1_log.is_some(){let _=drain_com1(session,&mut com1_log);}
    #[cfg(windows)]
    crate::dine_window::Window::booted_keyboard(false);
    front.reset();
    result
}

/// Minimum interval between delivered host auto-repeats, matching classic
/// PC/AT typematic pacing and preventing multi-key overshoot in slower UIs.
const REPEAT_INTERVAL:Duration=Duration::from_millis(80);
#[derive(Default)]
struct RepeatPacer{last:Option<Instant>}
impl RepeatPacer{
    fn note_press(&mut self,now:Instant){self.last=Some(now);}
    fn accept(&mut self,now:Instant,pending_empty:bool,guest_busy:bool)->bool{
        if !pending_empty||guest_busy{return false;}
        if self.last.is_some_and(|t|now.saturating_duration_since(t)<REPEAT_INTERVAL){return false;}
        self.last=Some(now);
        true
    }
}

/// Approximate x86 cycles per retired instruction for MHz throttling (386 average).
const CYCLES_PER_STEP:f64=4.0;
/// Cap accumulated throttle budget so pauses, window drags or menus do not cause catch-up bursts.
const PACER_MAX_BACKLOG:Duration=Duration::from_millis(50);

pub(crate) struct CpuPacer{khz:Option<u32>,last:Instant,budget:f64}
impl CpuPacer{
    pub(crate) fn new(khz:Option<u32>,now:Instant)->Self{Self{khz,last:now,budget:0.0}}
    #[cfg(test)]
    pub(crate) fn is_throttled(&self)->bool{self.khz.is_some()}
    pub(crate) fn set_khz(&mut self,khz:Option<u32>,now:Instant){self.khz=khz;self.last=now;self.budget=0.0;}
    pub(crate) fn reset(&mut self,now:Instant){self.last=now;self.budget=0.0;}
    pub(crate) fn refill(&mut self,now:Instant){
        let Some(khz)=self.khz else{self.last=now;return;};
        let elapsed=now.saturating_duration_since(self.last).min(PACER_MAX_BACKLOG);
        self.last=now;
        let rate=(f64::from(khz)*1_000.0)/CYCLES_PER_STEP;
        let cap=rate*PACER_MAX_BACKLOG.as_secs_f64();
        self.budget=(self.budget+elapsed.as_secs_f64()*rate).min(cap);
    }
    pub(crate) fn take_slice(&self,max_slice:usize)->usize{
        if self.khz.is_none(){return max_slice;}
        (self.budget.floor().max(0.0) as usize).min(max_slice)
    }
    pub(crate) fn spend(&mut self,steps:usize){
        if self.khz.is_some(){self.budget=(self.budget-steps as f64).max(0.0);}
    }
}

pub(crate) fn format_mhz(khz:u32)->String{
    if khz%1000==0{format!("{} MHz",khz/1000)}
    else if khz%10==0{format!("{:.2} MHz",f64::from(khz)/1000.0)}
    else{format!("{:.3} MHz",f64::from(khz)/1000.0)}
}

/// Synchronizes one guest keyboard LED toggle with the host window's toggle
/// state when the guest owns IRQ1 and reports LEDs via keyboard command EDh.
struct LockSync{
    led_bit:u8,
    scan:u8,
    host:Option<bool>,
    cooldown:Option<Instant>,
    attempted:Option<(u8,bool)>,
    hold_until:Option<Instant>,
}
impl LockSync{
    const fn new(led_bit:u8,scan:u8)->Self{
        Self{led_bit,scan,host:None,cooldown:None,attempted:None,hold_until:None}
    }
    fn note_host(&mut self,on:bool){self.host=Some(on);}
    fn note_user_toggle(&mut self,now:Instant){
        self.cooldown=Some(now);
        self.attempted=None;
        self.hold_until=None;
    }
    fn sync(&mut self,session:&mut Session,now:Instant)->Result<bool,String>{
        let Some(want)=self.host else{return Ok(false);};
        let Some(p)=session.machine_mut() else{return Ok(false);};
        if !crate::pc::keyboard::hooked(p)?{return Ok(false);}
        let Some(leds)=p.speaker.kbd.leds else{return Ok(false);};
        if (leds&self.led_bit!=0)==want{
            self.attempted=None;
            self.hold_until=None;
            return Ok(false);
        }
        if self.cooldown.is_some_and(|at|now.saturating_duration_since(at)<Duration::from_millis(250)){
            return Ok(false);
        }
        if self.hold_until.is_some_and(|until|now<until){return Ok(true);}
        if self.attempted==Some((leds,want)){return Ok(false);}
        if p.speaker.kbd.pending()||p.speaker.kbd.disabled{return Ok(false);}
        if crate::pc::keyboard::tap_scan(p,self.scan)?{
            self.attempted=Some((leds,want));
            self.hold_until=Some(now+Duration::from_millis(50));
            return Ok(true);
        }
        Ok(false)
    }
}

/// Synchronizes the guest keyboard controller's NumLock state (`EDh` LED bit 1)
/// with the host window's NumLock toggle so numeric keypad keys match the host
/// state even when a booted guest starts with NumLock OFF.
struct NumLockSync(LockSync);
impl Default for NumLockSync{
    fn default()->Self{Self(LockSync::new(2,0x45))}
}
impl NumLockSync{
    fn note_host(&mut self,on:bool){self.0.note_host(on);}
    fn note_user_numlock(&mut self,now:Instant){self.0.note_user_toggle(now);}
    fn sync(&mut self,session:&mut Session,now:Instant)->Result<bool,String>{self.0.sync(session,now)}
    fn is_keypad(key:&PendingKey)->bool{
        matches!(key,PendingKey::Native{scan:0x47..=0x53,extended:false,..}|PendingKey::Paste{scan:0x47..=0x53,extended:false,..})
    }
}

/// Synchronizes the guest keyboard controller's Caps Lock state (`EDh` LED bit 2)
/// with the host window's Caps Lock toggle.
struct CapsLockSync(LockSync);
impl Default for CapsLockSync{
    fn default()->Self{Self(LockSync::new(4,0x3a))}
}
impl CapsLockSync{
    fn note_host(&mut self,on:bool){self.0.note_host(on);}
    fn note_user_capslock(&mut self,now:Instant){self.0.note_user_toggle(now);}
    fn sync(&mut self,session:&mut Session,now:Instant)->Result<bool,String>{self.0.sync(session,now)}
    fn is_affected(key:&PendingKey)->bool{
        matches!(key,PendingKey::Native{scan,..}|PendingKey::Paste{scan,..} if *scan!=0x3a)
    }
}

// Keep independent baselines so replacing one disk cannot hide another's I/O.
type DiskSample = [Option<(u64,u64)>;3];
fn sample_disks(session:&Session)->DiskSample{
    session.machine().map_or([None;3],|p|[0x80,0x81,0xe0].map(|drive|p.disks.get(drive).map(|d|(d.bytes_read,d.bytes_written))))
}
fn disk_activity(current:DiskSample,previous:DiskSample)->String{
    let mut title=String::new();
    for ((label,now),before) in ["HD0","HD1","CD"].into_iter().zip(current).zip(previous){
        let Some((reads,writes))=now else{continue};
        let (r,w)=before.unwrap_or((reads,writes));
        let activity=match (reads>r,writes>w){
            (true,true)=>"RW",(true,false)=>"R",(false,true)=>"W",(false,false)=>"-",
        };
        title.push_str(&format!(" | {label} {activity}"));
    }
    title
}
fn console_title(booted:bool,disks:&str,note:Option<&str>)->String{
    match note{
        Some(note)=>format!("{}{disks} - {note}",window_title(booted)),
        None=>format!("{}{disks}",window_title(booted)),
    }
}

/// Wall time on the console thread. File calls are nested inside run().
#[derive(Default)]
struct PerfTime{run:Duration,file:Duration,display:Duration,throttle:Duration,wait:Duration}
impl PerfTime{
    fn percentages(&self,elapsed:Duration)->[f64;6]{
        let pct=|t:Duration|100.0*t.as_secs_f64()/elapsed.as_secs_f64();
        let other=elapsed.saturating_sub(self.run+self.display+self.throttle+self.wait);
        [self.run.saturating_sub(self.file),self.file,self.display,self.throttle,self.wait,other].map(pct)
    }
    fn summary(&self,elapsed:Duration)->String{
        use std::fmt::Write;
        let mut detail=String::new();
        // Keep the title compact. The CSV retains all six unfiltered shares.
        for (name,pct) in ["run","file","draw","cap","wait","other"].into_iter().zip(self.percentages(elapsed)){
            if pct>=5.0{write!(detail," {name} {pct:.0}%").unwrap();}
        }
        detail
    }
}

/// Weight each of the last five intervals by its actual wall time.
#[derive(Default)]
struct StepHistory{intervals:std::collections::VecDeque<(u64,Duration)>}
impl StepHistory{
    fn steps_per_second(&mut self,steps:u64,elapsed:Duration)->f64{
        if self.intervals.len()==5{self.intervals.pop_front();}
        self.intervals.push_back((steps,elapsed));
        let total=self.intervals.iter().map(|(n,_)|*n).sum::<u64>();
        let time=self.intervals.iter().map(|(_,dt)|*dt).sum::<Duration>();
        total as f64/time.as_secs_f64()
    }
}

/// Host-only periodic sample. Steps include machine services; native share
/// uses only classified PIL instruction retirements, not all machine steps.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct PerfSample{guest:[u64;7],disks:DiskSample,steps:u64,native:u64,interpreted:u64,hits:u64,misses:u64,single:u64,block_steps:u64,blocks:u64,runs:u64}
#[derive(Debug,PartialEq)]
struct PerfRates{step_delta:u64,native:Option<f64>,cache:Option<f64>,block_share:Option<f64>,block_length:Option<f64>,chain_length:Option<f64>}
impl PerfSample{
    fn read(session:&Session)->Option<Self>{
        let p=session.machine()?;
        let cache=p.cache.stats();
        let disks=sample_disks(session);
        let t=p.ram.lfb_traffic();
        let guest=[t.fill,t.copy,t.upload,t.skipped_upload,t.readback,session.ps2_irq12,session.com1_irq4];
        Some(Self{guest,disks,steps:session.steps() as u64,native:p.blocks.native_instructions+p.blocks.single_instructions,
            interpreted:p.blocks.interpreted_instructions,hits:cache.hits,misses:cache.misses,
            single:p.blocks.single_instructions,block_steps:p.blocks.instructions,blocks:p.blocks.blocks,runs:p.blocks.runs})
    }
    fn rates(self,previous:Self,elapsed:Duration)->Option<PerfRates>{
        if elapsed.is_zero(){return None;}
        let steps=self.steps.checked_sub(previous.steps)?;
        let native=self.native.checked_sub(previous.native)?;
        let interpreted=self.interpreted.checked_sub(previous.interpreted)?;
        let hits=self.hits.checked_sub(previous.hits)?;
        let misses=self.misses.checked_sub(previous.misses)?;
        let ratio=|n:u64,d:u64|(d!=0).then(||100.0*n as f64/d as f64);
        let single=self.single.checked_sub(previous.single)?;
        let block_native=native.checked_sub(single)?;
        let block_steps=self.block_steps.checked_sub(previous.block_steps)?;
        let blocks=self.blocks.checked_sub(previous.blocks)?;
        let runs=self.runs.checked_sub(previous.runs)?;
        let average=|n:u64,d:u64|(d!=0).then(||n as f64/d as f64);
        Some(PerfRates{step_delta:steps,native:ratio(native,native+interpreted),
            cache:ratio(hits,hits+misses),block_share:ratio(block_native,native),
            block_length:average(block_steps,blocks),chain_length:average(blocks,runs)})
    }
}

/// Drain exactly the same UART transmit queue the console used to discard.
fn drain_com1(session:&mut Session,log:&mut Option<serial_capture::Log>)->Option<String>{
    let Some(serial)=session.machine_mut().and_then(|p|p.com1.as_mut())else{return None;};
    if serial.tx.is_empty(){return None;}
    if let Some(active)=log.as_mut(){
        if let Err(e)=active.write(&serial.tx){
            let msg=format!("COM1 capture failed for {}: {e}",active.path().display());
            eprintln!("{msg}");
            *log=None;
            serial.tx.clear();
            return Some(msg);
        }
    }
    serial.tx.clear();
    None
}

const PERF_COMMAND:u16=30;
fn startup_perf_command(value:Option<&str>)->Option<Event>{
    (value==Some("1")).then_some(Event::HostCommand(PERF_COMMAND))
}

fn drive(session:&mut Session,front:&mut Front,rx:&mpsc::Receiver<Event>,sound:&mut speaker::Sound,sb_sound:&mut sb_audio::Sound,com1_log:&mut Option<serial_capture::Log>)->Result<String,String>{
    let _timer_period=TimerPeriod::new();
    // Normal native blocks should run in sufficiently large batches to
    // preserve Mandelbrot throughput. Host input is checked at each outer
    // frame; short batches support dispatch history and scrolling text capture.
    // The target is <=100 ms pause responsiveness, not 1,024-step polling.
    const NORMAL_SLICE:usize=50_000;
    const TRACED_SLICE:usize=128;
    const FRAME:Duration=Duration::from_millis(16);
    let mut pending=std::collections::VecDeque::<PendingKey>::new();
    let mut pacer=RepeatPacer::default();
    let mut paste_pacer=PastePacer::new(std::env::var("PIL_PASTE_CPS").ok().as_deref());
    let mut cpu_pacer=CpuPacer::new(front.cpu_khz,Instant::now());
    let mut last_present=Instant::now()-Duration::from_secs(1);
    let mut note=None::<String>;
    let mut host_menu_open=false;
    let mut capture=None;
    let mut sample_pending=false;
    let mut numlock_sync=NumLockSync::default();
    let mut capslock_sync=CapsLockSync::default();
    let mut right_down=false;
    let mut last_serial_mouse:Option<(i32,i32,u16)>=None;
    // Host-side pause: never inject a guest keyboard event or retire a DOS
    // instruction while paused. Device state remains available for snapshots.
    let mut paused=false;
    let mut perf:Option<(Instant,PerfSample)>=None;
    let mut perf_log=None::<perf_log::Log>;
    let mut display=perf_log::Monitor::default();
    let mut timing=PerfTime::default();
    let mut history=StepHistory::default();
    let mut resample=false;
    const DISK_POLL:Duration=Duration::from_millis(250);
    let mut disk_at=Instant::now();
    let mut prev_disks=sample_disks(session);
    let mut disk_text=disk_activity(prev_disks,prev_disks);
    let mut last_title=String::new();
    let mut active_note:Option<(Instant,String)>=None;
    front.defer_close(session.prompt_save_on_close);
    // Reuse the manual toggle once, before the first guest slice.
    let mut startup=startup_perf_command(std::env::var("PIL_PERF_LOG").ok().as_deref());
    loop{
        // Input first: keys wait while the BIOS ring is full.
        let now=Instant::now();
        let mut events:Vec<Event>=startup.take().into_iter().chain(rx.try_iter()).collect();
        front.poll(&mut events)?;
        for event in events{
            match event{
                Event::Quit=>{trace_snapshot_at_end(session);return Ok("DOS console closed by the user".into());},
                Event::CloseRequested=>{
                    if !session.prompt_save_on_close{
                        front.close_now();
                        trace_snapshot_at_end(session);
                        return Ok("DOS console window closed".into());
                    }
                    #[cfg(windows)]
                    {
                        let target=session.state_path.clone().unwrap_or_else(||std::path::PathBuf::from("PILstate.pilstate"));
                        match media_dialog::confirm_close_snapshot(&target,target.exists()){
                            media_dialog::CloseChoice::Cancel=>{note=Some("Close cancelled".into());},
                            media_dialog::CloseChoice::DiscardAndClose=>{
                                front.close_now();
                                trace_snapshot_at_end(session);
                                return Ok("DOS console window closed".into());
                            },
                            media_dialog::CloseChoice::SaveAndClose=>{
                                let folder_path=session.boot_folder_path.clone();
                                let cd_path=session.cdrom_path.clone();
                                match super::savestate::save_session(session,&target,folder_path.as_deref(),cd_path.as_deref()){
                                    Ok(msg)=>{
                                        session.state_path=Some(target);
                                        front.close_now();
                                        trace_snapshot_at_end(session);
                                        return Ok(msg);
                                    },
                                    Err(e)=>{
                                        media_dialog::show_error("Save snapshot failed",&e);
                                        note=Some(e);
                                    },
                                }
                            },
                        }
                    }
                    #[cfg(not(windows))]
                    {
                        front.close_now();
                        trace_snapshot_at_end(session);
                        return Ok("DOS console window closed".into());
                    }
                },
                Event::Break=>{if !paused{if let Err(refused)=session.ctrl_break()?{note=Some(refused);}}}, 
                Event::Key(Key::F(11),Mods{ctrl:true,shift:true,alt:false})|Event::HostCommand(17)=>{
                    host_menu_open=false;
                    note=Some(text_capture::Capture::toggle(&mut capture,session).unwrap_or_else(|e|e));
                },
                // Ctrl+Shift+F12 is reserved for the host debugger and never
                // reaches BIOS INT 09h. Also available from the host menu.
                Event::Key(Key::F(12),mods) if mods.ctrl&&mods.shift&&!mods.alt=>{
                    paused=!paused;
                    note=Some(if paused{"DOS debugger paused (Ctrl+Shift+F12 resumes)".into()}
                        else{"DOS debugger resumed".into()});
                },
                Event::Key(Key::F(n @ 1..=4),mods) if mods.ctrl&&mods.shift&&!mods.alt=>{
                    let letter=if n%2==1{b'A'}else{b'B'};
                    note=Some(session.disk(letter,Some(if n<=2{"next"}else{"prev"})).unwrap_or_else(|e|e));
                },
                Event::KeyRepeat(Key::F(11..=12),mods)|Event::KeyRepeat(Key::F(1..=4),mods) if mods.ctrl&&mods.shift&&!mods.alt=>{},
                Event::Key(key,mods)=>{front.clear_selection();pacer.note_press(now);pending.extend(typed(session,key,mods));},
                Event::KeyRepeat(key,mods)=>{
                    front.clear_selection();
                    let keys=typed(session,key,mods);
                    let has_word=keys.iter().any(|k|matches!(k,PendingKey::Tap(_)|PendingKey::Native{word:Some(_),..}));
                    if !keys.is_empty()&&pacer.accept(now,pending.is_empty(),session.repeat_busy(has_word)){
                        pending.extend(keys);
                    }
                },
                Event::NativeKey{scan,extended,down,repeat,key}=>{
                    front.selecting.native_key(scan,down);
                    if scan==0x45&&!extended{numlock_sync.note_user_numlock(now);}
                    if scan==0x3a&&!extended{capslock_sync.note_user_capslock(now);}
                    let word=native_bios_word(scan,key);
                    if down&&repeat{
                        if pacer.accept(now,pending.is_empty(),session.repeat_busy(word.is_some())){
                            pending.push_back(PendingKey::Native{scan,extended,down,word});
                        }
                    }else{
                        if down{pacer.note_press(now);}
                        pending.push_back(PendingKey::Native{scan,extended,down,word});
                    }
                },
                Event::HostNumLock(on)=>numlock_sync.note_host(on),
                Event::HostCapsLock(on)=>capslock_sync.note_host(on),
                Event::Copy=>match front.copy(session){Ok(msg)=>note=msg,Err(e)=>note=Some(e)},
                Event::Paste=>pending.extend(pasted(session,front.paste())),
                Event::HostMenu=>{host_menu_open=front.media_menu(session,capture.is_some());},
                Event::HostCommand(id)=>{
                    host_menu_open=false;
                    if id==1{match front.copy(session){Ok(msg)=>note=msg,Err(e)=>note=Some(e)}}
                    else if id==2{pending.extend(pasted(session,front.paste()));}
                    else if id==18{
                        let count=cancel_paste(&mut pending);
                        note=Some(format!("Cancelled {count} queued paste characters"));
                    }
                    else if id==3{note=Some(save_live_snapshot(session,pending.len()).unwrap_or_else(|e|e));}
                    else if id==19{
                        if session.machine().is_some_and(|p|p.history.enabled()){
                            note=Some("Disable continuous history before sampling".into());
                        }else{
                            sample_pending=true;
                            note=Some("Sampling the next guest slice".into());
                        }
                    }
                    else if id==4{sample_pending=false;note=Some(session.disable_live_trace().map(|_|"Dispatch history disabled".to_string()).unwrap_or_else(|e|e));}
                    else if id==5{
                        paused=!paused;
                        note=Some(if paused{"Guest paused (Ctrl+Shift+F12 resumes)".into()}
                            else{"Guest resumed".into()});
                    }
                    else if id==6{sample_pending=false;note=Some(session.enable_live_trace(256).map(|_|"256-entry dispatch history enabled".to_string()).unwrap_or_else(|e|e));}
                    else if id==7{note=Some(session.start_text_write_watch().map(|_|"Text memory write watch enabled (B0000-BFFFF)".to_string()).unwrap_or_else(|e|e));}
                    else if id==8{note=Some(session.stop_text_write_watch().map(|_|"Text memory write watch disabled".to_string()).unwrap_or_else(|e|e));}
                    else if id==9{
                        let msg=if session.machine().is_some_and(|p|p.booted){"INT 10h/16h service trace enabled"}else{"INT 10h/16h/21h service trace enabled"};
                        note=Some(session.enable_service_trace().map(|_|msg.to_string()).unwrap_or_else(|e|e));
                    }
                    else if id==10{note=Some(session.disable_service_trace().map(|_|"Service trace disabled".to_string()).unwrap_or_else(|e|e));}
                    else if id==15{note=Some(session.start_planar_trace().map(|_|"Planar write trace enabled (slow; columns 6,22,38,49,65 rows 370-429)".to_string()).unwrap_or_else(|e|e));}
                    else if id==16{note=Some(session.stop_planar_trace().map(|_|"Planar write trace disabled".to_string()).unwrap_or_else(|e|e));}
                    else if id==14{note=Some(save_guest_frame(session).unwrap_or_else(|e|e));}
                    else if matches!(id,31|32){
                        #[cfg(any(windows,all(unix,feature="x11")))]
                        if let Some(w)=front.window.as_ref(){
                            w.window.set_scaling(id==31);
                            note=Some(if id==31{"Display: free scaling"}else{"Display: integer scaling"}.into());
                        }
                    }
                    else if id==PERF_COMMAND{
                        let booted=session.machine().is_some_and(|p|p.booted);
                        if perf.is_some(){
                            perf=None;
                            note=perf_log.take().map(|log|log.message("Saved"));
                            prev_disks=sample_disks(session);
                            disk_at=now;
                            disk_text=disk_activity(prev_disks,prev_disks);
                            let title=console_title(booted,&disk_text,active_note.as_ref().map(|(_,s)|s.as_str()));
                            front.title(&title);
                            last_title=title;
                        }else if let Some(sample)=PerfSample::read(session){
                            history=StepHistory::default();timing=PerfTime::default();perf=Some((now,sample));
                            front.title(&format!("{}{} | PIL performance monitor: sampling",window_title(booted),disk_activity(sample.disks,sample.disks)));
                            last_title.clear();
                            match perf_log::Log::open(now){
                                Ok(log)=>{
                                    let msg=log.message("Logging to");
                                    eprintln!("{msg}");
                                    front.title(&format!("{}{} | PIL performance monitor: sampling - {msg}",window_title(booted),disk_activity(sample.disks,sample.disks)));
                                    note=Some(msg);
                                    display=perf_log::Monitor::default();
                                    let _=front.take_present_stats();
                                    perf_log=Some(log);
                                }
                                Err(e)=>{
                                    let msg=format!("Performance CSV unavailable: {e}");
                                    eprintln!("{msg}");
                                    front.title(&format!("{}{} | PIL performance monitor: sampling - {msg}",window_title(booted),disk_activity(sample.disks,sample.disks)));
                                    note=Some(msg);
                                }
                            }
                        }
                    }
                    else if let Some(keys)=guest_shortcut(session,id){pending.extend(keys);}
                    else if let Some((mode,msg))=host_pointer_command(id){front.host_pointer=mode;note=Some(msg.into());}
                    else if let Some((keymap,msg))=guest_keymap_command(id){session.keymap=keymap;note=Some(msg.into());}
                    else if matches!(id,36|37|38|39){
                        let chosen=match id{
                            38=>{
                                #[cfg(windows)]{match media_dialog::save_state(){Ok(p)=>p,Err(e)=>{note=Some(e);None}}}
                                #[cfg(not(windows))]{None}
                            },
                            39=>{
                                #[cfg(windows)]{match media_dialog::load_state(){Ok(p)=>p,Err(e)=>{note=Some(e);None}}}
                                #[cfg(not(windows))]{None}
                            },
                            _=>Some(session.state_path.clone().unwrap_or_else(||std::path::PathBuf::from("PILstate.pilstate"))),
                        };
                        if let Some(target)=chosen{
                            if matches!(id,36|38){
                                let folder_path=session.boot_folder_path.clone();
                                let cd_path=session.cdrom_path.clone();
                                match super::savestate::save_session(session,&target,folder_path.as_deref(),cd_path.as_deref()){
                                    Ok(msg)=>{session.state_path=Some(target);note=Some(msg);},
                                    Err(e)=>note=Some(e),
                                }
                            }else{
                                let res=session.machine_mut().ok_or_else(||"session state lost".to_string())
                                    .and_then(|m|super::savestate::load_into_machine(m,&target,false));
                                match res{
                                    Ok(msg)=>{
                                        session.state_path=Some(target);
                                        session.after_state_load();
                                        pending.clear();
                                        front.previous=None;
                                        front.graphics_cache=None;
                                        prev_disks=sample_disks(session);
                                        resample=true;
                                        note=Some(msg);
                                    },
                                    Err(e)=>note=Some(e),
                                }
                            }
                        }
                    }
                    else if let Some((khz,msg))=cpu_speed_command(id){front.cpu_khz=khz;cpu_pacer.set_khz(khz,now);resample=true;note=Some(msg);}
                    else if id>=100{
                        note=front.media_command(session,id);
                        if matches!(session.folder_menu,super::session::FolderMenu::Restart(_)){
                            return Ok("Restarting guest to change the second hard disk".into());
                        }
                    }
                },
                Event::Mouse{x,y,width,height,buttons,shift,raw_deltas}=>{
                    let pressed=buttons&2!=0&&!right_down;right_down=buttons&2!=0;
                    let serial_active=serial_mouse_active(session);
                    if !serial_active{last_serial_mouse=None;}
                    let active=serial_active||session.machine().is_some_and(|p|p.dos.mouse.view().active);
                    // The right press that opens the host menu is the menu's:
                    // the selection gesture must not see it again in a move
                    // with the button still down (that pasted a second time).
                    if pressed&&(shift||!active){front.selecting.hold(buttons);last_serial_mouse=None;host_menu_open=front.media_menu(session,capture.is_some());continue;}
                    if front.selects(active,shift){
                        match front.select(session,x,y,width,height,buttons){
                            Ok(select::Gesture::Copy)=>match front.copy(session){Ok(msg)=>note=msg,Err(e)=>note=Some(e)},
                            Ok(select::Gesture::Paste)=>pending.extend(pasted(session,front.paste())),
                            Ok(select::Gesture::None)=>{},
                            Err(e)=>{front.clear_selection();note=Some(e);},
                        }
                    }else if !paused&&width>0&&height>0{
                        if serial_active{
                            let p=session.machine().ok_or("session state lost")?;
                            let (mw,mh)=serial_mouse_range(p);
                            let gx=(i64::from(x)*i64::from(mw)).div_euclid(i64::from(width)) as i32;
                            let gy=(i64::from(y)*i64::from(mh)).div_euclid(i64::from(height)) as i32;
                            let btns=buttons&7;
                            let (dx,dy,prev_btns)=last_serial_mouse.map_or((0,0,0),|(lx,ly,lb)|(gx-lx,gy-ly,lb));
                            let steps=serial_mouse_steps(dx,dy,prev_btns,btns,raw_deltas);
                            if steps[0].is_some()&&perf_log.is_some(){display.input(now);}
                            for (sx,sy,sb) in steps.into_iter().flatten(){session.serial_mouse(sx,sy,sb)?;}
                            last_serial_mouse=Some((gx,gy,btns));
                        }else{
                            let view=session.machine().map(|p|p.dos.mouse.view()).ok_or("session state lost")?;
                            let fx=(i64::from(x)*(i64::from(view.max_x)+1)).div_euclid(i64::from(width)) as i32;
                            let fy=(i64::from(y)*(i64::from(view.max_y)+1)).div_euclid(i64::from(height)) as i32;
                            if perf_log.is_some(){display.input(now);}
                            if raw_deltas{session.mouse_position(fx,fy,buttons)?;}else{session.mouse_signed(fx,fy,buttons)?;}
                        }
                    }
                },
                Event::MouseDelta{dx,dy,shift}=>{
                    if !host_menu_open&&!paused&&(dx!=0||dy!=0){
                        let serial_active=serial_mouse_active(session);
                        let active=serial_active||session.machine().is_some_and(|p|p.dos.mouse.view().active);
                        if active&&!front.selects(active,shift){
                            if perf_log.is_some(){display.input(now);}
                            if serial_active{
                                let btns=last_serial_mouse.map_or(0,|(_,_,b)|b);
                                session.serial_mouse(dx,dy,btns)?;
                            }else{
                                session.mouse_raw_delta(dx,dy)?;
                            }
                        }
                    }
                },
            }
        }
        if host_menu_open||paused{resample=true;}
        if host_menu_open{cpu_pacer.reset(Instant::now());last_serial_mouse=None;std::thread::sleep(Duration::from_millis(10));continue;}
        if paused{
            cpu_pacer.reset(Instant::now());
            last_serial_mouse=None;
            // Keep pumping host events, but do not inject queued keys, poll
            // guest DMA, or execute an instruction. Snapshot and copy still work.
            if last_present.elapsed()>=Duration::from_millis(16)||note.is_some(){
                if perf.is_none(){
                    if let Some(ref msg)=note{
                        active_note=Some((Instant::now()+Duration::from_secs(3),msg.clone()));
                        let booted=session.machine().is_some_and(|p|p.booted);
                        let title=console_title(booted,&disk_text,Some(msg));
                        if title!=last_title{front.title(&title);last_title=title;}
                    }
                }
                front.present(session,note.clone())?;
                last_present=Instant::now();
            }
            if front.closed(){trace_snapshot_at_end(session);return Ok("DOS console window closed".into());}
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        if resample{
            if perf.is_some(){
                perf=PerfSample::read(session).map(|sample|(Instant::now(),sample));
                timing=PerfTime::default();
                display=perf_log::Monitor::default();
                let _=front.take_present_stats();
            }
            history=StepHistory::default();
            resample=false;
        }
        let now=Instant::now();
        let hold_keypad=numlock_sync.sync(session,now)?;
        let hold_caps=capslock_sync.sync(session,now)?;
        let guest_idle=session.status().0=="waiting_input";
        let guest_steps=session.steps();
        let mut sent_key=false;
        while let Some(&key)=pending.front(){
            if hold_keypad&&NumLockSync::is_keypad(&key){break;}
            if hold_caps&&CapsLockSync::is_affected(&key){break;}
            let now=Instant::now();
            if !paste_pacer.ready(key,now,guest_steps,guest_idle){break;}
            if matches!(key,PendingKey::Paste{..})&&!session.paste_ready()?{break;}
            if key.send(session)?{
                if perf_log.is_some(){display.input(now);}
                pending.pop_front();
                paste_pacer.sent(key,now,guest_steps);
                sent_key=true;
            }else{break;}
        }
        // Run for about one frame (throttled when a target MHz is selected).
        let until=Instant::now()+FRAME;
        let mut throttled_sleep=false;
        loop{
            cpu_pacer.refill(Instant::now());
            let traced=session.machine().is_some_and(|p|p.history.enabled());
            // Sample scrolling text independently of the host refresh rate.
            let max_slice=if sample_pending{256}else if capture.is_some()||traced{TRACED_SLICE}else{NORMAL_SLICE};
            let slice=cpu_pacer.take_slice(max_slice);
            if slice==0{throttled_sleep=true;break;}
            let before=session.steps();
            if std::mem::take(&mut sample_pending){
                let json=session.sample_dispatches(slice,pending.len())?;
                let msg=save_dispatch_sample(&json).unwrap_or_else(|e|e);
                eprintln!("{msg}");
                note=Some(msg);
            }else if perf.is_some(){
                let start=Instant::now();
                let (result,file)=disks::measure_file_io(||session.run(slice));
                timing.run+=start.elapsed();
                timing.file+=file;
                result?;
            }else{session.run(slice)?;}
            if let Some(active)=capture.as_mut(){
                if let Err(e)=active.sample(session){capture=None;note=Some(e);}
            }
            cpu_pacer.spend(session.steps().saturating_sub(before));
            let new_ud=session.drain_new_ud();
            if !new_ud.is_empty(){
                let prog=session.machine().map_or_else(||"BOOT".into(),|p|String::from_utf8_lossy(&p.dos.own_name).into_owned());
                let mut logger=crate::dos::stoplog::Logger::new("PILdos-stops.jsonl",&prog);
                let steps=session.steps();
                for site in &new_ud{logger.record_exception(site,steps);}
            }
            // Both PC speaker and Sound Blaster PCM follow guest execution.
            if let Some(p)=session.machine_mut(){sound.take(&mut p.speaker);sb_sound.take(&mut p.sb);sb_sound.ac97(p.speaker.pci.audio.take_pcm());}
            if session.status().0!="running"||Instant::now()>=until{break;}
        }
        if let Some(msg)=drain_com1(session,com1_log){note=Some(msg);}
        if let Some((at,previous))=perf{
            let now=Instant::now();
            let elapsed=now.saturating_duration_since(at);
            if elapsed>=Duration::from_secs(1){
                if let Some(sample)=PerfSample::read(session){
                    perf=Some((now,sample));
                    let interval=std::mem::take(&mut timing);
                    display.merge_present(front.take_present_stats());
                    let totals=std::mem::take(&mut display.totals);
                    if let Some(rate)=sample.rates(previous,elapsed){
                        let speed=history.steps_per_second(rate.step_delta,elapsed);
                        if let Some(p)=session.machine(){
                            let input=totals.input_summary();
                            if let Some(log)=perf_log.as_mut(){
                                let row=perf_log::Interval{elapsed,display:totals,rate:&rate,speed,percentages:interval.percentages(elapsed),
                                    guest:(sample.guest,previous.guest),disks:(sample.disks,previous.disks),pc:(p.selectors[1],p.cpu.eip)};
                                if let Err(e)=log.record(now,&row){
                                    let msg=log.message(&format!("CSV write failed ({e}) for"));
                                    eprintln!("{msg}");
                                    note=Some(msg);
                                    perf_log=None;
                                }
                            }
                            front.title(&format!("{}{} | {:.2} Msteps/s avg | {input} |{} | {:04X}:{:08X}",
                                window_title(p.booted),disk_activity(sample.disks,previous.disks),
                                speed/1_000_000.0,interval.summary(elapsed),p.selectors[1],p.cpu.eip));
                        }
                    }else{history=StepHistory::default();}
                }
            }
        }
        let current_note=note.take();
        if perf.is_none(){
            let now=Instant::now();
            if let Some(ref msg)=current_note{
                active_note=Some((now+Duration::from_secs(3),msg.clone()));
            }else if active_note.as_ref().is_some_and(|(until,_)|now>=*until){
                active_note=None;
            }
            if now.saturating_duration_since(disk_at)>=DISK_POLL||last_title.is_empty(){
                let now_disks=sample_disks(session);
                disk_text=disk_activity(now_disks,prev_disks);
                prev_disks=now_disks;
                disk_at=now;
            }
            let booted=session.machine().is_some_and(|p|p.booted);
            let title=console_title(booted,&disk_text,active_note.as_ref().map(|(_,s)|s.as_str()));
            if title!=last_title{
                front.title(&title);
                last_title=title;
            }
        }
        let (status,detail)=session.status();
        let halted=session.machine().is_some_and(|p|p.halted);
        let waiting=status=="waiting_input";
        if (waiting&&!halted)||last_present.elapsed()>=FRAME{
            let start=perf.map(|_|Instant::now());
            front.present_monitored(session,current_note,perf_log.as_ref().map(|_|&mut display))?;
            last_present=Instant::now();
            if let Some(start)=start{timing.display+=last_present.duration_since(start);}
        }
        match status{
            "running"=>{
                if throttled_sleep{
                    let rem=until.saturating_duration_since(Instant::now());
                    if !rem.is_zero(){
                        let start=perf.map(|_|Instant::now());
                        std::thread::sleep(rem.min(Duration::from_millis(2)));
                        if let Some(start)=start{timing.throttle+=start.elapsed();}
                    }
                }
            },
            "waiting_input"=>{
                cpu_pacer.reset(Instant::now());
                // Nothing to do until a key/mouse event arrives or the host timer advances.
                if pending.is_empty()||!sent_key{
                    let wait_ms=if halted||!pending.is_empty(){2}else{10};
                    let start=perf.map(|_|Instant::now());
                    if let Ok(event)=rx.recv_timeout(Duration::from_millis(wait_ms)){front.unpoll(event);}
                    if let Some(start)=start{timing.wait+=start.elapsed();}
                }
            },
            "exit"=>{front.present(session,None)?;trace_snapshot_at_end(session);return Ok(format!("DOS program ended: {detail}"));},
            _=>{
                if hold_window_on_halt(front.has_window(),session.machine().is_some_and(|p|p.booted),status,&detail){
                    front.defer_close(false);
                    wait_halted_window(session,front,rx,com1_log,capture.is_some())?;
                }else{
                    front.present(session,None)?;
                    trace_snapshot_at_end(session);
                }
                return Ok(format!("DOS session stopped after {} steps: {detail}",session.steps()));
            },
        }
        if front.closed(){trace_snapshot_at_end(session);return Ok("DOS console window closed".into());}
    }
}

fn hold_window_on_halt(has_window:bool,booted:bool,status:&str,detail:&str)->bool{
    has_window && booted && status=="stopped" && detail.contains("HLT with IF=0")
}

/// Keep a graphical window open after a booted system halts with interrupts
/// disabled so the final screen remains visible and capturable until closed.
fn wait_halted_window(session:&mut Session,front:&mut Front,rx:&mpsc::Receiver<Event>,com1_log:&mut Option<serial_capture::Log>,capture_on:bool)->Result<(),String>{
    const BASE_TITLE:&str="PIL PC console | HALTED (IF=0) - close window to exit";
    if com1_log.is_some(){let _=drain_com1(session,com1_log);}
    front.host_pointer=HostPointer::Show;
    front.present(session,None)?;
    trace_snapshot_at_end(session);
    front.title(BASE_TITLE);
    let mut right_down=false;
    while !front.closed(){
        let mut events:Vec<Event>=rx.try_iter().collect();
        front.poll(&mut events)?;
        if events.is_empty(){
            if let Ok(event)=rx.recv_timeout(Duration::from_millis(10)){front.unpoll(event);}
            continue;
        }
        let mut note=None::<String>;
        for event in events{
            match event{
                Event::Quit=>return Ok(()),
                Event::CloseRequested=>{front.close_now();return Ok(());},
                Event::Copy|Event::HostCommand(1)=>{
                    match front.copy(session){
                        Ok(msg)=>note=msg,
                        Err(e)=>note=Some(e),
                    }
                },
                Event::HostCommand(3)=>{
                    note=Some(save_live_snapshot(session,0).unwrap_or_else(|e|e));
                },
                Event::HostCommand(14)=>{
                    note=Some(save_guest_frame(session).unwrap_or_else(|e|e));
                },
                Event::HostMenu=>{
                    let _=front.media_menu(session,capture_on);
                },
                Event::Mouse{buttons,..}=>{
                    let pressed=buttons&2!=0&&!right_down;
                    right_down=buttons&2!=0;
                    if pressed{let _=front.media_menu(session,capture_on);}
                },
                _=>{},
            }
        }
        if let Some(msg)=note{
            front.title(&format!("{BASE_TITLE} - {msg}"));
        }
    }
    Ok(())
}

#[cfg(any(unix,windows))]
#[path="viewer.rs"]
mod viewer;

/// A terminal, native window or local viewer.
pub(crate) struct Front{
    #[cfg(any(unix,windows))]
    viewer:Option<viewer::Display>,
    tty:Option<tty::Terminal>,
    #[cfg(any(windows,all(unix,feature="x11")))]
    window:Option<WindowFront>,
    #[cfg(windows)]
    window_tx:Option<mpsc::Sender<Event>>,
    held:Vec<Event>,
    previous:Option<Vec<u8>>,
    /// The cursor `present_text` last drew, to skip unchanged frames.
    previous_cursor:Option<(u32,u32)>,
    graphics_note:bool,
    /// Last ANSI graphics picture, to avoid repainting unchanged frames.
    graphics_cache:Option<String>,
    /// Host text selection in the window, and the (columns, rows) grid it
    /// was made on.
    selecting:select::Selecting,
    grid:(u32,u32),
    /// Whether the window hides the host pointer; the setup screen and
    /// `reset` go back to Show (the screen has no DOS cursor).
    host_pointer:HostPointer,
    /// Optional CPU speed throttle in kHz (`None` = max host speed).
    cpu_khz:Option<u32>,
}
impl Front{
    fn has_window(&self)->bool{
        #[cfg(any(windows,all(unix,feature="x11")))]
        {self.window.is_some()}
        #[cfg(not(any(windows,all(unix,feature="x11"))))]
        {false}
    }
}
/// Append one consistent guest-state sample; never stop or step the guest here.
/// The host input event loop invokes this between its bounded run slices.
/// PIL_SERVICE_TRACE=1 (for launches where the host menu is not at hand):
/// the INT 10h/16h/21h/2Fh trace is on from the start and a snapshot goes to
/// PILdos-snapshots.jsonl when the program ends or stops.
fn trace_snapshot_at_end(session:&mut Session){
    if std::env::var_os("PIL_SERVICE_TRACE").is_some(){
        match save_live_snapshot(session,0){Ok(m)=>eprintln!("{m}"),Err(e)=>eprintln!("PIL_SERVICE_TRACE snapshot failed: {e}")}
    }
}
/// A dependency-free, exact 24-bit Windows BMP of the emulated framebuffer,
/// with no Windows host pointer or DOS software-cursor overlay. Comparing this
/// with a screenshot of the host window distinguishes VGA corruption from
/// accidental cursor composition. Only invoked by an explicit host menu click.
pub(crate) fn guest_frame_bmp(width:usize,height:usize,pixels:&[u32])->Result<Vec<u8>,String>{
    let count=width.checked_mul(height).ok_or("BMP dimensions overflow")?;
    if width==0||height==0||count!=pixels.len()
        ||width>8192||height>8192{return Err("invalid VGA framebuffer dimensions".into());}
    let stride=width.checked_mul(3).and_then(|n|n.checked_add(3))
        .map(|n|n&!3).ok_or("BMP row stride overflow")?;
    let size=stride.checked_mul(height).and_then(|n|n.checked_add(54))
        .ok_or("BMP size overflow")?;
    if size>32*1024*1024{return Err("VGA framebuffer exceeds 32 MiB capture limit".into());}
    let mut bmp=vec![0u8;size];
    bmp[..2].copy_from_slice(b"BM");
    bmp[2..6].copy_from_slice(&(size as u32).to_le_bytes());
    bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    bmp[18..22].copy_from_slice(&(width as u32).to_le_bytes());
    bmp[22..26].copy_from_slice(&(height as u32).to_le_bytes());
    bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
    bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
    bmp[34..38].copy_from_slice(&((size-54) as u32).to_le_bytes());
    for y in 0..height{for x in 0..width{
        let pixel=pixels[(height-1-y)*width+x];
        let at=54+y*stride+x*3;
        bmp[at..at+3].copy_from_slice(&[pixel as u8,(pixel>>8)as u8,(pixel>>16)as u8]);
    }}
    Ok(bmp)
}
fn save_guest_frame(session:&Session)->Result<String,String>{
    use std::io::Write as _;
    let machine=session.machine().ok_or("session state lost")?;
    let (width,height,pixels)=crate::dos::desktop_vga_raw(machine)
        .ok_or("the guest has no VGA framebuffer to capture")?;
    let bmp=guest_frame_bmp(width,height,&pixels)?;
    let timestamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map_err(|e|e.to_string())?.as_nanos();
    let path=format!("PILdos-frame-{}-{timestamp}.bmp",std::process::id());
    let mut file=std::fs::OpenOptions::new().create_new(true).write(true).open(&path)
        .map_err(|e|format!("cannot create {path}: {e}"))?;
    file.write_all(&bmp).map_err(|e|format!("cannot write {path}: {e}"))?;
    Ok(format!("Saved raw guest framebuffer {path} ({width}x{height}, no host cursor)"))
}
fn save_live_snapshot(session:&mut Session,host_pending:usize)->Result<String,String>{
    use std::io::Write as _;
    let json=session.live_snapshot(host_pending)?;
    let path="PILdos-snapshots.jsonl";
    let mut file=std::fs::OpenOptions::new().append(true).create(true).open(path)
        .map_err(|e|format!("cannot open {path}: {e}"))?;
    writeln!(file,"{json}").map_err(|e|format!("cannot write {path}: {e}"))?;
    Ok(format!("Saved {path}"))
}
fn save_dispatch_sample(json:&str)->Result<String,String>{
    use std::io::Write as _;
    let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
    let path=format!("PILdos-sample-{stamp}-{}.jsonl",std::process::id());
    let mut file=std::fs::OpenOptions::new().create_new(true).write(true).open(&path)
        .map_err(|e|format!("cannot create {path}: {e}"))?;
    writeln!(file,"{json}").map_err(|e|format!("cannot write {path}: {e}"))?;
    Ok(format!("Saved {path}"))
}
/// A Windows or Unix path, possibly quoted.
#[cfg(any(windows,all(unix,feature="x11"),test))]
fn clipboard_mount_path(text:&str)->Result<&str,String>{
    let text=text.trim();
    let path=if text.starts_with('"')||text.ends_with('"'){
        text.strip_prefix('"').and_then(|s|s.strip_suffix('"'))
            .ok_or("clipboard path has unmatched quotation marks")?
    }else{text};
    let path=path.trim();
    if path.is_empty()||path.chars().any(char::is_control){
        return Err("clipboard must contain one existing host folder or .img/.ima path".into());
    }
    Ok(path)
}

#[cfg(any(windows,all(unix,feature="x11"),test))]
pub(crate) fn host_pointer_menu_items(current:HostPointer)->Vec<(u16,String)>{
    let label=|mode:HostPointer,text:&str|if current==mode{format!("* {text}")}else{text.into()};
    vec![
        (11,label(HostPointer::Auto,"Auto (hide while guest cursor shows)")),
        (12,label(HostPointer::Show,"Always show host pointer")),
        (13,label(HostPointer::Hide,"Always hide host pointer")),
    ]
}
pub(crate) fn host_pointer_command(id:u16)->Option<(HostPointer,&'static str)>{
    match id{
        11=>Some((HostPointer::Auto,"Host pointer: auto")),
        12=>Some((HostPointer::Show,"Host pointer: always shown")),
        13=>Some((HostPointer::Hide,"Host pointer: always hidden")),
        _=>None,
    }
}

#[cfg(any(windows,all(unix,feature="x11"),test))]
pub(crate) fn guest_keymap_menu_items(current:super::guest_keymap::Keymap)->Vec<(u16,String)>{
    use super::guest_keymap::Keymap;
    let label=|map:Keymap,text:&str|if current==map{format!("* {text}")}else{text.into()};
    vec![
        (33,label(Keymap::Us,"Paste keymap: US")),
        (34,label(Keymap::Uk,"Paste keymap: UK")),
        (35,label(Keymap::Fi,"Paste keymap: Finnish")),
    ]
}
pub(crate) fn guest_keymap_command(id:u16)->Option<(super::guest_keymap::Keymap,&'static str)>{
    use super::guest_keymap::Keymap;
    match id{
        33=>Some((Keymap::Us,"Paste keymap: US")),
        34=>Some((Keymap::Uk,"Paste keymap: UK")),
        35=>Some((Keymap::Fi,"Paste keymap: Finnish")),
        _=>None,
    }
}

const CPU_SPEED_PRESETS:&[(u16,Option<u32>,&str)]=&[
    (20,None,"Max (unlimited)"),
    (21,Some(4_770),"4.77 MHz (PC/XT)"),
    (22,Some(8_000),"8 MHz (AT)"),
    (23,Some(16_000),"16 MHz (386SX)"),
    (24,Some(33_000),"33 MHz (386DX)"),
    (25,Some(66_000),"66 MHz (486DX2)"),
];

#[cfg(any(windows,all(unix,feature="x11"),test))]
pub(crate) fn cpu_speed_menu_items(current:Option<u32>)->Vec<(u16,String)>{
    let mut items:Vec<(u16,String)>=CPU_SPEED_PRESETS.iter().map(|&(id,khz,label)|{
        (id,if current==khz{format!("* {label}")}else{label.into()})
    }).collect();
    if let Some(khz)=current{
        if !CPU_SPEED_PRESETS.iter().any(|&(_,p,_)|p==Some(khz)){
            items.push((26,format!("* {} (custom)",format_mhz(khz))));
        }
    }
    items
}

pub(crate) fn cpu_speed_command(id:u16)->Option<(Option<u32>,String)>{
    CPU_SPEED_PRESETS.iter().find(|&&(preset,_,_)|preset==id).map(|&(_,khz,_)|{
        let msg=match khz{
            None=>"CPU speed: max (unlimited)".to_string(),
            Some(k)=>format!("CPU speed: {}",format_mhz(k)),
        };
        (khz,msg)
    })
}

// Host-reserved chords go straight to the booted machine's keyboard queue.
// Opening the popup releases any physical keys before the command arrives.
const GUEST_SHORTCUTS:&[(u16,&str,Key,Mods)]={
    const ALT:Mods=Mods{shift:false,ctrl:false,alt:true};
    const SHIFT:Mods=Mods{shift:true,ctrl:false,alt:false};
    const CTRL:Mods=Mods{shift:false,ctrl:true,alt:false};
    &[
        (40,"Alt+Tab",Key::Tab,ALT),
        (41,"Alt+Shift+Tab",Key::Tab,Mods{shift:true,..ALT}),
        (42,"Alt+Esc",Key::Escape,ALT),
        (43,"Ctrl+Esc",Key::Escape,CTRL),
        (44,"Alt+Space",Key::Char(' '),ALT),
        (45,"Shift+F10",Key::F(10),SHIFT),
        (46,"Shift+Insert",Key::Insert,SHIFT),
        (47,"Alt+F4",Key::F(4),ALT),
        (48,"Ctrl+Alt+Del (may restart guest)",Key::Delete,Mods{alt:true,..CTRL}),
    ]
};

fn guest_shortcut(session:&Session,id:u16)->Option<Vec<PendingKey>>{
    let &(_,_,key,mods)=GUEST_SHORTCUTS.iter().find(|item|item.0==id)?;
    session.machine().is_some_and(|p|p.booted).then(||typed(session,key,mods))
}

fn window_title(booted:bool)->&'static str{
    if booted{"PIL PC console"}else{"Dine DOS console"}
}

impl Front{
    pub(crate) fn title(&self,title:&str){
        #[cfg(any(windows,all(unix,feature="x11")))]
        if let Some(window)=self.window.as_ref(){window.window.title(title);}
        let _=title;
    }
    #[cfg(any(windows,all(unix,feature="x11"),test))]
    fn media_menu_groups(&self,session:&Session,capturing:bool)->Vec<(String,Vec<(u16,String)>)>{
        let booted=session.machine().is_some_and(|p|p.booted);
        let mut groups=vec![("Clipboard".into(),vec![(1,"Copy".into()),(2,"Paste".into())])];
        if booted{
            groups[0].1.push((18,"Cancel paste".into()));
            groups[0].1.extend(guest_keymap_menu_items(session.keymap));
            let state_items=vec![
                (36,"Quick save state".into()), (37,"Quick load state".into()),
                #[cfg(windows)] (38,"Save state as...".into()),
                #[cfg(windows)] (39,"Load state from...".into()),
            ];
            groups.push(("State".into(),state_items));
            let items=GUEST_SHORTCUTS.iter().map(|&(id,label,_,_)|(id,label.into())).collect();
            groups.push(("Send to guest".into(),items));
        }
        #[cfg(windows)]
        {
            let drives:&[char]=if booted{&['A','B']}else{&['A','B','D','E']};
            for (index,drive) in drives.iter().enumerate(){
                let base=100+index as u16*10;
                let mut items=vec![(base+1,"Mount image...".into())];
                if !booted{items.push((base+2,"Mount folder...".into()));}
                if index<2{items.extend([(base+9,"New blank floppy...".into()),(base+3,"Open disk set...".into()),(base+4,"Next disk".into()),(base+5,"Previous disk".into()),(base+6,"Current disk".into())]);}
                items.push((base+8,"Mount clipboard path".into()));
                items.push((base+7,"Unmount".into()));
                let title=if booted{format!("Floppy {drive}")}else{format!("Drive {drive}:")};
                groups.push((title,items));
            }
        }
        #[cfg(all(unix,feature="x11"))]
        for (index,drive) in ['A','B'].iter().enumerate(){
            let base=100+index as u16*10;
            let items=vec![
                (base+9,"New blank floppy (clipboard: KiB path)".into()),
                (base+4,"Next disk".into()),
                (base+5,"Previous disk".into()),
                (base+6,"Current disk".into()),
                (base+8,"Mount clipboard path".into()),
                (base+7,"Unmount".into()),
            ];
            let title=if booted{format!("Floppy {drive}")}else{format!("Drive {drive}:")};
            groups.push((title,items));
        }
        use super::session::FolderMenu;
        if booted && session.machine().is_some_and(|p|p.ata.has_secondary()||p.disks.cdrom.is_some()){
            let mut items=Vec::new();
            #[cfg(windows)]
            items.push((141,"Mount ISO...".into()));
            items.push((148,"Mount clipboard ISO path".into()));
            items.push((147,"Eject CD-ROM".into()));
            groups.push(("CD-ROM".into(),items));
        }
        if matches!(session.folder_menu,FolderMenu::Available|FolderMenu::Mounted){
            let mut items=Vec::new();
            #[cfg(windows)]
            items.push((122,"Mount folder and restart guest...".into()));
            items.push((128,"Mount clipboard folder and restart guest".into()));
            if matches!(session.folder_menu,FolderMenu::Mounted){
                items.push((127,"Unmount folder and restart guest".into()));
            }
            groups.push(("Second hard disk (HD1)".into(),items));
        }
        groups.push(("Mouse pointer".into(),host_pointer_menu_items(self.host_pointer)));
        groups.push(("CPU speed".into(),cpu_speed_menu_items(self.cpu_khz)));
        let free=crate::dine_window::free_scaling();
        groups.push(("Display scaling".into(),vec![
            (31,if free{"* Free scaling (keep aspect ratio)"}else{"Free scaling (keep aspect ratio)"}.into()),
            (32,if !free{"* Integer scaling"}else{"Integer scaling"}.into()),
        ]));
        groups.push(("Diagnostics".into(),vec![
            (17,format!("{} text capture (Ctrl+Shift+F11)",if capturing{"Stop"}else{"Start"})),
            (3,"Save live guest snapshot".into()),
            (19,"Sample next guest slice (up to 256 steps, JSONL)".into()),
            (14,"Save raw VGA framebuffer BMP (no host cursor)".into()),
            (4,"Disable instruction history".into()),
            (5,"Pause / resume guest execution (Ctrl+Shift+F12)".into()),
            (6,"Enable 256-entry dispatch history".into()),
            (7,"Watch all text video-memory writes (off by default)".into()),
            (8,"Disable text video-memory watch".into()),
            (9,if booted{"Trace BIOS video/keyboard calls"}else{"Trace BIOS video/keyboard and DOS calls"}.into()),
            (10,if booted{"Disable BIOS service trace"}else{"Disable BIOS/DOS service trace"}.into()),
            (15,"Trace writes to planar video columns 6,22,38,49,65 (slow)".into()),
            (16,"Disable planar write trace".into()),
            (PERF_COMMAND,"Toggle live performance monitor (title + CSV)".into()),
        ]));
        groups
    }
    fn media_menu(&self,session:&Session,capturing:bool)->bool{
        let _=(session,capturing);
        #[cfg(any(windows,all(unix,feature="x11")))]
        if let Some(w)=self.window.as_ref(){
            let groups=self.media_menu_groups(session,capturing);
            w.window.popup(groups);return true;
        }
        false
    }
    fn media_command(&mut self,session:&mut Session,id:u16)->Option<String>{
        #[cfg(any(windows,all(unix,feature="x11")))]
        {
            if (140..=149).contains(&id){
                let res=match id{
                    #[cfg(windows)]
                    141=>match media_dialog::cdrom(){
                        Ok(Some(path))=>session.mount_cdrom(&path),
                        Ok(None)=>return None,
                        Err(e)=>Err(e),
                    },
                    148=>crate::dine_window::clipboard()
                        .ok_or_else(||"clipboard has no text path; copy an ISO path first".to_string())
                        .and_then(|text|{
                            let path=clipboard_mount_path(&text)?;
                            session.mount_cdrom(&crate::dos_config::host_path(path))
                        }),
                    147=>session.eject_cdrom(),
                    _=>return None,
                };
                return Some(res.unwrap_or_else(|e|e));
            }
            let drive=*b"ABDE".get(usize::from(id.saturating_sub(100)/10))?;
            let action=id%10;
            if drive==b'D' && session.machine().is_some_and(|p|p.booted){
                let selected=match action{
                    #[cfg(windows)]
                    2=>match media_dialog::folder(){Ok(Some(dir))=>Some(dir),Ok(None)=>return None,Err(e)=>return Some(e)},
                    8=>match crate::dine_window::clipboard(){
                        Some(text)=>match clipboard_mount_path(&text){Ok(path)=>Some(crate::dos_config::host_path(path)),Err(e)=>return Some(e)},
                        None=>return Some("Copy a folder path first".into()),
                    },
                    7=>None,
                    _=>return None,
                };
                return session.change_boot_folder(selected).err();
            }
            let result=match action{
                #[cfg(windows)]
                1..=3=>{
                    let chosen=if action==2{media_dialog::folder()}else{media_dialog::file(action==3)};
                    match chosen{
                        Ok(Some(path))=>{
                            if action==3{session.disk_set(drive,&path)}else if action==1&&matches!(drive,b'A'|b'B'){
                                session.floppy_media(drive,&path)
                            }else{
                                media_launch::mount_path(session,drive,&path)
                            }
                        },
                        Ok(None)=>return None,Err(e)=>Err(e),
                    }
                },
                #[cfg(not(windows))]
                1..=3=>return None,
                4=>session.disk(drive,Some("next")),5=>session.disk(drive,Some("prev")),6=>session.disk(drive,None),
                7=>session.unmount_media(drive),
                8=>crate::dine_window::clipboard().ok_or_else(||"clipboard has no text path; copy a path first".to_string())
                    .and_then(|text|{
                        let path=clipboard_mount_path(&text)?;
                        let is_image=std::path::Path::new(path).extension().and_then(|s|s.to_str())
                            .is_some_and(|s|s.eq_ignore_ascii_case("img")||s.eq_ignore_ascii_case("ima"));
                        if matches!(drive,b'A'|b'B')&&is_image{
                            session.floppy_media(drive,std::path::Path::new(path))
                        }else{media_launch::mount_path(session,drive,std::path::Path::new(path))}
                    }),
                #[cfg(windows)]
                9 if matches!(drive,b'A'|b'B')=>match media_dialog::new_floppy(drive){
                    Ok(Some((path,size)))=>session.new_floppy(drive,&path,size),
                    Ok(None)=>return None,
                    Err(e)=>Err(e),
                },
                #[cfg(all(unix,feature="x11"))]
                9 if matches!(drive,b'A'|b'B')=>crate::dine_window::clipboard()
                    .ok_or_else(||"Copy a size and filename first, e.g. 1440 disk.img".to_string())
                    .and_then(|text|{
                        let (size,name)=text.trim().split_once(' ').ok_or("Copy e.g. 1440 disk.img")?;
                        let size=size.parse().map_err(|_|"Expected a floppy size in KiB")?;
                        session.new_floppy(drive,std::path::Path::new(clipboard_mount_path(name)?),size)
                    }),
                _=>return None,
            };
            Some(result.unwrap_or_else(|e|e))
        }
        #[cfg(not(any(windows,all(unix,feature="x11"))))]
        {let _=(session,id);None}
    }
    pub(crate) fn open(window:bool,tx:mpsc::Sender<Event>)->Result<Self,String>{
        Self::open_console(window,tx,false)
    }
    fn open_console(window:bool,tx:mpsc::Sender<Event>,viewer:bool)->Result<Self,String>{
        let window=window&&!viewer;
        #[cfg(not(any(windows,all(unix,feature="x11"))))]
        if window{return Err("the DOS console window needs Windows, or Linux built with --features x11; use --tty".into());}
        #[cfg(all(unix,feature="x11"))]
        if window{crate::dine_x11::check()?;}
        let tty=if window||viewer{None}else{Some(tty::Terminal::open(tx.clone())?)};
        #[cfg(windows)]
        let (window,window_tx)=if window{(Some(WindowFront::new(tx)),None)}else if !viewer{(None,Some(tx))}else{(None,None)};
        #[cfg(all(unix,feature="x11"))]
        let window=if window{Some(WindowFront::new(tx))}else{None};
        #[cfg(not(any(windows,all(unix,feature="x11"))))]
        let _=tx;
        #[cfg(any(unix,windows))]
        let viewer=if viewer{Some(viewer::Display::open()?)}else{None};
        Ok(Self{#[cfg(any(unix,windows))]viewer,tty,#[cfg(any(windows,all(unix,feature="x11")))]window,#[cfg(windows)]window_tx,held:Vec::new(),previous:None,previous_cursor:None,graphics_note:false,graphics_cache:None,selecting:select::Selecting::default(),grid:(0,0),host_pointer:HostPointer::Show,cpu_khz:None})
    }
    pub(crate) fn poll(&mut self,events:&mut Vec<Event>)->Result<(),String>{
        events.splice(0..0,self.held.drain(..));
        #[cfg(any(unix,windows))]
        if let Some(v)=self.viewer.as_mut(){v.poll(events);}
        if let Some(t)=self.tty.as_mut(){t.poll(events)?;}
        Ok(())
    }
    fn unpoll(&mut self,event:Event){self.held.push(event);}
    /// Forget what is on the host screen, so the next frame draws it all.
    pub(crate) fn reset(&mut self){
        self.previous=None;self.previous_cursor=None;self.graphics_note=false;self.graphics_cache=None;self.held.clear();self.selecting.clear();
        self.host_pointer=HostPointer::Show;
        self.cpu_khz=None;
        #[cfg(any(windows,all(unix,feature="x11")))]
        if let Some(w)=self.window.as_mut(){w.last=None;w.window.hide_pointer(false);w.window.confine_pointer(false);}
        #[cfg(windows)]
        if let Some(w)=self.window.as_ref(){w.window.guest_system_keys(false);}
        if let Some(t)=self.tty.as_ref(){let _=t.write("\x1b[0m\x1b[2J");}
    }
    /// Show a text page that is not a DOS session's (the setup screen):
    /// 80-column character/attribute cells and the cursor, if any.
    pub(crate) fn present_text(&mut self,cells:&[u8],cursor:Option<(u32,u32)>)->Result<(),String>{
        if let Some(t)=self.tty.as_mut(){
            if self.previous.as_deref()==Some(cells)&&self.previous_cursor==cursor{return Ok(());}
            let text=ansi_frame(cells,80,cursor.unwrap_or((24,79)),cursor.is_some(),self.previous.as_deref());
            self.previous=Some(cells.to_vec());self.previous_cursor=cursor;
            return t.write(&text);
        }
        #[cfg(any(windows,all(unix,feature="x11")))]
        if let Some(w)=self.window.as_mut(){w.present_text(cells,cursor);}
        Ok(())
    }
    /// Whether a pointer event selects host text instead of reaching the
    /// program: only in the window, when the program has no mouse driver
    /// active, while Shift is held, or during a selection drag.
    fn selects(&self,active:bool,shift:bool)->bool{
        #[cfg(any(windows,all(unix,feature="x11")))]
        if self.window.is_some(){return !active||shift||self.selecting.dragging();}
        let _=(active,shift);false
    }
    /// A pointer event for the selection, on the screen's character grid.
    fn select(&mut self,session:&Session,x:i32,y:i32,width:i32,height:i32,buttons:u16)->Result<select::Gesture,String>{
        let grid=grid(session.machine().ok_or("session state lost")?)?;
        if grid!=self.grid{self.selecting.clear();self.grid=grid;}
        Ok(self.selecting.pointer(select::cell_at(x,y,width,height,grid.0,grid.1),buttons))
    }
    fn clear_selection(&mut self){self.selecting.clear();}
    /// Copy the selection, or the whole screen, to the host clipboard.
    /// Falls back to copying the raw guest framebuffer bitmap in VBE mode.
    fn copy(&mut self,session:&Session)->Result<Option<String>,String>{
        match select::copy_selection(&mut self.selecting,session){
            Ok(chosen)=>{
                #[cfg(any(windows,all(unix,feature="x11")))]
                if self.window.is_some()&&!crate::dine_window::set_clipboard(&chosen){
                    return Err("Host clipboard unavailable".into());
                }
                let _=chosen;
                Ok(Some("Copied text to clipboard".into()))
            }
            Err(text_err)=>{
                let machine=session.machine().ok_or("session state lost")?;
                if let Some((width,height,pixels))=crate::dos::desktop_vga_raw(machine){
                    let bmp=guest_frame_bmp(width,height,&pixels)?;
                    #[cfg(any(windows,all(unix,feature="x11")))]
                    if self.window.is_some()&&!crate::dine_window::set_clipboard_bmp(&bmp){
                        return Err("Host clipboard unavailable".into());
                    }
                    let _=bmp;
                    return Ok(Some(format!("Copied screen image ({width}x{height}) to clipboard")));
                }
                Err(text_err)
            }
        }
    }
    /// Copy host UI text without sending it through a DOS session.
    pub(crate) fn copy_host_text(&self,text:&str)->bool{
        #[cfg(any(windows,all(unix,feature="x11")))]
        if self.window.is_some(){return crate::dine_window::set_clipboard(text);}
        let _=text;
        false
    }
    /// The host clipboard's text, to type.
    pub(crate) fn paste(&mut self)->Option<String>{
        #[cfg(any(windows,all(unix,feature="x11")))]
        if self.window.is_some(){return crate::dine_window::clipboard();}
        None
    }
    pub(crate) fn closed(&self)->bool{
        #[cfg(any(windows,all(unix,feature="x11")))]
        if let Some(w)=self.window.as_ref(){return w.closed();}
        false
    }
    pub(crate) fn defer_close(&self,defer:bool){
        #[cfg(any(windows,all(unix,feature="x11")))]
        if let Some(w)=self.window.as_ref(){w.window.defer_close(defer);}
        let _=defer;
    }
    pub(crate) fn close_now(&self){
        #[cfg(any(windows,all(unix,feature="x11")))]
        if let Some(w)=self.window.as_ref(){w.window.close_now();}
    }
    fn take_present_stats(&self)->crate::dine_surface::PresentSnapshot{
        #[cfg(any(windows,all(unix,feature="x11")))]
        if let Some(w)=self.window.as_ref(){return w.window.take_present_stats();}
        crate::dine_surface::PresentSnapshot::default()
    }
    fn present(&mut self,session:&Session,note:Option<String>)->Result<(),String>{
        self.present_monitored(session,note,None)
    }
    fn present_monitored(&mut self,session:&Session,note:Option<String>,_monitor:Option<&mut perf_log::Monitor>)->Result<(),String>{
        let p=session.machine().ok_or("session state lost")?;
        #[cfg(any(unix,windows))]
        if let Some(v)=self.viewer.as_mut(){return v.present(session);}
        let graphics=graphics_mode(p);
        #[cfg(windows)]
        {
            // A terminal session shows graphics in a window that also takes keys.
            if graphics&&self.window.is_none(){
                if let Some(tx)=self.window_tx.take(){self.window=Some(WindowFront::new(tx));}
            }
        }
        #[cfg(any(windows,all(unix,feature="x11")))]
        {
            let grid=grid(p)?;
            if grid!=self.grid{self.selecting.clear();self.grid=grid;}
            let selection=self.selecting.selection.map(|s|(s,grid.0,grid.1));
            if let Some(w)=self.window.as_mut(){
                #[cfg(windows)]
                w.window.guest_system_keys(p.booted);
                w.window.hide_pointer(self.host_pointer.hides(guest_mouse_visible(p)));
                w.window.confine_pointer(relative_mouse_active(p));
                w.present(session,selection,_monitor)?;
            }
        }
        if let Some(t)=self.tty.as_mut(){
            if graphics{
                #[cfg(not(windows))]
                {
                    if let Some(frame)=desktop_vga_frame(p){
                        let (cols,rows)=crossterm::terminal::size().unwrap_or((80,25));
                        let picture=terminal_graphics::half_block_frame(&frame,cols,rows);
                        if !self.graphics_note || self.graphics_cache.as_deref()!=Some(picture.as_str()){
                            if !self.graphics_note{t.write("\x1b[0m\x1b[2J")?;}
                            t.write(&picture)?;
                            self.graphics_cache=Some(picture);
                        }
                        self.graphics_note=true;
                    }else if !self.graphics_note{
                        let mode=super::console::shown_mode(p).map_or(0,|d|d.mode);
                        t.write(&format!("\x1b[0m\x1b[2J\x1b[1;1HGraphics mode {mode:02X}h: scanout unavailable; keys still reach DOS."))?;
                        self.graphics_note=true;
                    }
                }
                #[cfg(windows)]
                if !self.graphics_note{
                    self.graphics_note=true;self.previous=None;
                    let mode=super::console::shown_mode(p).map_or(0,|d|d.mode);
                    t.write(&format!("\x1b[0m\x1b[2J\x1b[1;1HGraphics mode {mode:02X}h: shown in the Dine window; keys work there and here."))?;
                }
            }else{
                if self.graphics_note{t.write("\x1b[0m\x1b[2J")?;self.previous=None;}
                self.graphics_note=false;self.graphics_cache=None;
                let (cells,columns,cursor)=session.screen()?;
                let visible=cursor_shape(p).is_some();
                let text=ansi_frame(&cells,columns,cursor,visible,self.previous.as_deref());
                self.previous=Some(cells);
                t.write(&text)?;
            }
            if let Some(note)=note{t.write(&format!("\x1b[s\x1b[25;1H\x1b[0;7m {note} \x1b[0m\x1b[u"))?;}
        }
        Ok(())
    }
}

#[cfg(any(windows,unix))]
fn scan_text(session:&Session,font:&[u8],started:Instant)->Result<(usize,usize,Vec<u32>),String>{
    let p=session.machine().ok_or("session state lost")?;
    let cell_width=if p.vga.idle.seq[1]&1!=0{8}else{super::vga_text::CELL_WIDTH};
    let cell_height=(usize::from(p.vga.crtc()[9]&0x1f)+1).clamp(1,super::vga_text::CELL_HEIGHT);
    let bright_bg=p.vga.attr[16]&8==0;
    let pan_x=usize::from(p.vga.attr[0x13]&7);
    let pan_y=usize::from(p.vga.crtc()[8]&0x1f).min(cell_height.saturating_sub(1));
    let (cells,fetch_cols,columns,rows,(row,column))=session.screen_with_margin(pan_x>0,pan_y>0)?;
    let font=visible_text_font(p,font);
    // The hardware cursor blinks at about 3.75 Hz (16 frames of 60).
    let on=started.elapsed().as_millis()/267%2==0;
    let cursor=cursor_shape(p).filter(|_|on).map(|(a,b)|(row,column,a,b));
    let rgb=p.vga.planar_rgb();
    let palette:[u32;16]=std::array::from_fn(|i|{
        let [r,g,b]=rgb[i];
        (u32::from(r)<<16)|(u32::from(g)<<8)|u32::from(b)
    });
    let top=super::vga_text::text_pixels_vga_panned(&cells,fetch_cols,columns,rows,&font,cursor,cell_width,cell_height,bright_bg,&palette,pan_x,pan_y);
    // Line Compare counts physical CRTC scanlines. Do not truncate
    // odd split positions when the logical glyph rows are doubled.
    let c=p.vga.crtc();
    let lc=u32::from(c[0x18])|((u32::from(c[7])&0x10)<<4)|((u32::from(c[9])&0x40)<<3);
    let double_scan=c[9]&0x80!=0;
    let split_y=(lc+1) as usize;
    let physical_height=top.1*if double_scan{2}else{1};
    let bottom=if split_y<physical_height{
        let bot_pan_x=if p.vga.attr[16]&0x20!=0{0}else{pan_x};
        let (bcells,bfetch,bcols,brows,(brow,bcol))=session.screen_at_origin(0,bot_pan_x>0,false)?;
        let bcursor=cursor_shape(p).filter(|_|on).map(|(a,b)|(brow,bcol,a,b));
        Some(super::vga_text::text_pixels_vga_panned(&bcells,bfetch,bcols,brows,&font,bcursor,cell_width,cell_height,bright_bg,&palette,bot_pan_x,0))
    }else{None};
    Ok(super::vga_text::compose_text_scanout(top,bottom,double_scan,split_y))
}

// Programs can upload an alternate CP437 glyph set to VGA plane 2. Preserve
// the built-in ROM font for untouched glyphs: text font VRAM is initially zero.
#[cfg(any(windows,unix,test))]
pub(crate) fn visible_text_font(p:&Loaded,rom:&[u8])->Vec<u8>{
    let mut font=rom.to_vec();
    let Some(planes)=p.ram.planar().or(p.vga.font.as_ref()) else{return font;};
    let non_empty=(0..256).filter(|&g|(0..16).any(|r|planes.peek(2,g*32+r)!=0)).count();
    let full_set=non_empty>=32;
    for glyph in 0..256{
        let at=glyph*32;
        if full_set||(0..16).any(|row|planes.peek(2,at+row)!=0){
            for row in 0..16{font[glyph*16+row]=planes.peek(2,at+row);}
        }
    }
    font
}

#[cfg(any(windows,all(unix,feature="x11")))]
struct WindowFront{
    direct_video:crate::dine_video::DirectVideo,
    last_overlay:u64,
    window:crate::dine_window::Window,
    font:Vec<u8>,
    started:Instant,
    last:Option<(usize,usize,Vec<u32>)>,
    last_graphics_stamp:Option<(u64,u64,u8,Option<(u16,u16,u16,u16,u64)>)>,
    last_surface_key:Option<crate::dine_surface::SurfaceKey>,
}
#[cfg(any(windows,all(unix,feature="x11")))]
impl WindowFront{
    fn new(tx:mpsc::Sender<Event>)->Self{
        let (input,raw)=mpsc::channel::<crate::dine_window::Input>();
        // The window thread sends raw input; map it here, off the window thread.
        std::thread::Builder::new().name("dine-console-input".into()).spawn(move||{
            let mut keys=host_keys::WindowKeys::default();
            for input in raw{
                for event in keys.input(input){if tx.send(event).is_err(){return;}}
            }
        }).ok();
        let font=super::vga_text::font().unwrap_or_else(|_|vec![0;256*super::vga_text::CELL_HEIGHT]);
        Self{direct_video:crate::dine_video::DirectVideo::from_env(),last_overlay:0,window:crate::dine_window::Window::interactive("PIL console",input),font,started:Instant::now(),last:None,last_graphics_stamp:None,last_surface_key:None}
    }
    fn closed(&self)->bool{self.window.closed()}
    fn present_text(&mut self,cells:&[u8],cursor:Option<(u32,u32)>){
        let on=self.started.elapsed().as_millis()/267%2==0;
        let frame=text_pixels(cells,80,&self.font,cursor.filter(|_|on).map(|(r,c)|(r,c,13,14)));
        if self.last.as_ref()==Some(&frame){return;}
        self.last_surface_key=None;
        let mut pixels=self.window.take_rgb_buffer();
        pixels.clear();
        pixels.extend_from_slice(&frame.2);
        self.window.present(crate::dine_window::Frame{width:frame.0 as i32,height:frame.1 as i32,pixels});
        self.last=Some(frame);
    }
    fn submit(&mut self,frame:crate::dine_window::Frame,monitor:Option<&mut perf_log::Monitor>){
        let Some(m)=monitor else{return self.window.present(frame);};
        let bytes=std::mem::size_of_val(frame.pixels.as_slice());
        let rows=frame.height.max(0) as usize;
        let start=Instant::now();
        self.window.present(frame);
        m.submitted_rows(bytes,rows,rows,start,Instant::now());
    }
    fn submit_surface(&mut self,surface:crate::dine_surface::Surface,key:Option<crate::dine_surface::SurfaceKey>,monitor:Option<&mut perf_log::Monitor>){
        let Some(m)=monitor else{return self.window.present_surface_keyed(surface,key);};
        let bytes=surface.byte_len();
        let dirty_rows=surface.dirty_row_count();
        let total_rows=surface.height;
        let start=Instant::now();
        self.window.present_surface_keyed(surface,key);
        m.submitted_rows(bytes,dirty_rows,total_rows,start,Instant::now());
    }
    fn present(&mut self,session:&Session,selection:Option<(select::Selection,u32,u32)>,mut monitor:Option<&mut perf_log::Monitor>)->Result<(),String>{
        let p=session.machine().ok_or("session state lost")?;
        if graphics_mode(p){
            let stamp=crate::dos::desktop_graphics_stamp(p);
            let overlay=p.ram.svga().map_or(0,|v|v.video_overlay_generation());
            if !self.direct_video.poll()&&self.last_overlay==overlay&&self.last_graphics_stamp.as_ref()==Some(&stamp){
                if let Some(m)=monitor{m.totals.skipped+=1;}
                return Ok(());
            }
            let start=monitor.as_ref().map(|_|Instant::now());
            self.last_overlay=overlay;
            let prev_key=self.last_surface_key;
            if let Some((mut surface,key))=crate::dos::desktop_vbe_surface_with_pool(p,prev_key.is_none(),|key,dirty,total_bytes,force_full|{
                let need_full=force_full||prev_key!=Some(key);
                self.window.take_surface_buffer(key,dirty,total_bytes,need_full)
            }){
                if let (Some(m),Some(t))=(monitor.as_mut(),start){m.totals.convert+=t.elapsed();}
                if self.last_surface_key!=Some(key){
                    surface.dirty=crate::dine_surface::DirtyRegion::Full;
                    self.last_surface_key=Some(key);
                }
                self.last_graphics_stamp=Some(stamp);
                self.last=None;
                self.direct_video.apply(surface.overlay.as_mut());
                self.submit_surface(surface,Some(key),monitor);
                return Ok(());
            }
            self.last_surface_key=None;
            let Some((width,height,pixels))=desktop_vga_frame(p) else{
                self.last_graphics_stamp=None;
                self.last=None;
                self.window.no_frame();
                return Ok(());
            };
            if let (Some(m),Some(t))=(monitor.as_mut(),start){m.totals.convert+=t.elapsed();}
            self.last_graphics_stamp=Some(stamp);
            self.last=None;
            self.submit(crate::dine_window::Frame{width:width as i32,height:height as i32,pixels},monitor);
            return Ok(());
        }
        self.last_graphics_stamp=None;
        self.last_surface_key=None;
        let start=monitor.as_ref().map(|_|Instant::now());
        let mut frame=scan_text(session,&self.font,self.started)?;
        if let Some((s,columns,rows))=selection{select::highlight(&mut frame,columns,rows,s);}
        if let (Some(m),Some(t))=(monitor.as_mut(),start){m.totals.convert+=t.elapsed();}
        if self.last.as_ref()==Some(&frame){
            if let Some(m)=monitor{m.totals.skipped+=1;}
            return Ok(());
        }
        let mut pixels=self.window.take_rgb_buffer();
        pixels.clear();
        pixels.extend_from_slice(&frame.2);
        self.submit(crate::dine_window::Frame{width:frame.0 as i32,height:frame.1 as i32,pixels},monitor);
        self.last=Some(frame);
        Ok(())
    }
}
/// A window input as a console event. Ctrl+Shift+C and Ctrl+Shift+V copy
/// and paste, as Shift+Insert pastes; plain Ctrl+C and Ctrl+V reach DOS.
#[cfg(any(windows,all(unix,feature="x11"),test))]
fn window_event(input:crate::dine_window::Input)->Option<Event>{
    use crate::dine_window::Input;
    match input{
        Input::Char{ch:'\u{3}',shift:true,ctrl:true,alt:false}=>Some(Event::Copy),
        Input::Char{ch:'\u{16}',shift:true,ctrl:true,alt:false}=>Some(Event::Paste),
        Input::Char{ch:'\r'|'\n',shift:true,ctrl:true,alt:false}=>Some(Event::HostMenu),
        Input::Char{ch:'\u{1b}',shift,ctrl,alt}=>Some(Event::Key(Key::Escape,Mods{shift,ctrl,alt})),
        Input::Key{vk:0x2d,shift:true,ctrl:false,alt:false}=>Some(Event::Paste),
        // Windows context-menu key (VK_APPS), and its standard Shift+F10
        // equivalent, open the host drive controls instead of reaching DOS.
        Input::Key{vk:0x5d,..}=>Some(Event::HostMenu),
        Input::Key{vk:0x79,shift:true,ctrl:false,alt:false}=>Some(Event::HostMenu),
        // Win32 delivers these keys via WM_CHAR, not untyped WM_KEYDOWN.
        // Normalize them for both PILdos setup and guest BIOS keyboard input.
        Input::Char{ch,shift,ctrl,alt}=>{
            let key=match ch{
                '\r'|'\n'=>Key::Enter,
                '\t'=>Key::Tab,
                '\u{1b}'=>Key::Escape,
                '\u{8}'=>Key::Backspace,
                _=>Key::Char(ch),
            };
            Some(Event::Key(key,Mods{shift,ctrl,alt}))
        },
        Input::Key{vk,shift,ctrl,alt}=>windows_key(vk).map(|k|if k==Event::Break{k}else if let Event::Key(k,_)=k{Event::Key(k,Mods{shift,ctrl,alt})}else{k}),
        Input::Mouse{x,y,width,height,buttons,shift,raw_deltas}=>Some(Event::Mouse{x,y,width,height,buttons,shift,raw_deltas}),
        Input::MouseDelta{dx,dy,shift}=>Some(Event::MouseDelta{dx,dy,shift}),
        Input::Menu{id}=>Some(Event::HostCommand(id)),
        Input::CloseRequested=>Some(Event::CloseRequested),
        Input::NumLock(on)=>Some(Event::HostNumLock(on)),
        Input::CapsLock(on)=>Some(Event::HostCapsLock(on)),
        Input::Physical{..}|Input::Text{..}|Input::DeadKey|Input::FocusLost=>None,
    }
}
/// Windows virtual-key codes of the keys that type nothing.
#[cfg(any(windows,all(unix,feature="x11"),test))]
fn windows_key(vk:u16)->Option<Event>{
    let m=Mods::default();
    Some(Event::Key(match vk{
        0x03=>return Some(Event::Break),
        0x21=>Key::PageUp,0x22=>Key::PageDown,0x23=>Key::End,0x24=>Key::Home,
        0x25=>Key::Left,0x26=>Key::Up,0x27=>Key::Right,0x28=>Key::Down,
        0x2d=>Key::Insert,0x2e=>Key::Delete,
        0x70..=0x7b=>Key::F((vk-0x6f) as u8),
        _=>return None,
    },m))
}

/// Keeps Windows' 1 ms multimedia timer period active for interactive
/// console waits (`recv_timeout(2ms)`) so HLT wakeups do not stall for 15.6 ms.
#[cfg(windows)]
struct TimerPeriod(bool);
#[cfg(windows)]
impl TimerPeriod{
    fn new()->Self{
        #[link(name="winmm")]
        extern "system"{fn timeBeginPeriod(period:u32)->u32;}
        Self(unsafe{timeBeginPeriod(1)==0})
    }
}
#[cfg(windows)]
impl Drop for TimerPeriod{
    fn drop(&mut self){
        if self.0{
            #[link(name="winmm")]
            extern "system"{fn timeEndPeriod(period:u32)->u32;}
            unsafe{timeEndPeriod(1);}
        }
    }
}
#[cfg(not(windows))]
struct TimerPeriod;
#[cfg(not(windows))]
impl TimerPeriod{fn new()->Self{Self}}

/// The host's offset from UTC in seconds, for the DOS clock.
fn local_utc_offset()->i64{
    #[cfg(windows)]
    {
        #[repr(C)]
        struct TimeZone{bias:i32,standard_name:[u16;32],standard_date:[u16;8],standard_bias:i32,daylight_name:[u16;32],daylight_date:[u16;8],daylight_bias:i32}
        #[link(name="kernel32")]
        extern "system"{fn GetTimeZoneInformation(info:*mut TimeZone)->u32;}
        let mut info=std::mem::MaybeUninit::<TimeZone>::zeroed();
        let id=unsafe{GetTimeZoneInformation(info.as_mut_ptr())};
        if id==u32::MAX{return 0;}
        let info=unsafe{info.assume_init()};
        let bias=info.bias+if id==2{info.daylight_bias}else{info.standard_bias};
        -i64::from(bias)*60
    }
    #[cfg(not(windows))]
    {
        let text=std::process::Command::new("date").arg("+%z").output().ok()
            .and_then(|o|String::from_utf8(o.stdout).ok()).unwrap_or_default();
        let t=text.trim();
        if t.len()!=5{return 0;}
        let sign=if t.starts_with('-'){-1}else{1};
        let (h,m)=(t[1..3].parse::<i64>().unwrap_or(0),t[3..5].parse::<i64>().unwrap_or(0));
        sign*(h*3600+m*60)
    }
}

#[path="terminal.rs"]
mod tty;
// Only the Unix terminal draws graphics in text cells.
#[cfg(any(not(windows),test))]
#[path="terminal_graphics.rs"]
mod terminal_graphics;
#[path="speaker.rs"]
pub(crate) mod speaker;
#[path="sb_audio.rs"]
mod sb_audio;
#[path="audio.rs"]
pub(crate) mod audio;
#[path="perf_log.rs"]
mod perf_log;
#[path="serial_capture.rs"]
mod serial_capture;
#[path="text_capture.rs"]
mod text_capture;
#[path="select.rs"]
pub(crate) mod select;
#[cfg(windows)]
#[path="media_dialog.rs"]
pub(super) mod media_dialog;
#[path="media_launch.rs"]
pub(crate) mod media_launch;
#[path="catalog.rs"]
pub(crate) mod catalog;

/// The character grid of the screen shown now: (columns, rows).
fn grid(p:&Loaded)->Result<(u32,u32),String>{
    let display=super::console::shown_mode(p).map_err(|e|format!("BIOS screen size read: {e:?}"))?;
    let rows=if graphics_mode(p){display.rows}else{25};
    Ok((display.columns,rows))
}

#[cfg(test)]
#[path="../../tests/unit/host_console.rs"]
mod tests;

#[cfg(test)]
mod text_cursor_font_regressions {
    use super::*;

    #[test]
    fn user_defined_vga_glyph_replaces_rom_only_for_written_character() {
        let mut p=load(&[0xcd,0x20],"font-test.com").unwrap();
        let rom=vga_text::font().unwrap();
        let mut planes=crate::vga_planar::Planar::new();
        // DOS programs store each glyph in a 32-byte plane-2 slot.
        planes.poke(2,0xc4*32+7,0x55);
        p.vga.font=Some(planes);
        let font=visible_text_font(&p,&rom);
        assert_eq!(font[0xc4*16+7],0x55);
        assert_eq!(&font[0xb3*16..0xb3*16+16],&rom[0xb3*16..0xb3*16+16]);
    }

    #[test]
    fn trailing_speed_weights_elapsed_time_and_drops_the_oldest_interval(){
        let mut history=StepHistory::default();
        let second=Duration::from_secs(1);
        assert_eq!(history.steps_per_second(900,second),900.0);
        assert_eq!(history.steps_per_second(300,second*2),400.0);
        for _ in 0..3{history.steps_per_second(150,second);}
        assert_eq!(history.steps_per_second(0,second),125.0);
        history=StepHistory::default();
        assert_eq!(history.steps_per_second(450,second),450.0);
    }

    #[test]
    fn performance_time_counts_file_access_once_and_resets(){
        let ms=Duration::from_millis;
        let mut timing=PerfTime{run:ms(1400),file:ms(200),display:ms(300),throttle:ms(100),wait:ms(100)};
        let interval=std::mem::take(&mut timing);
        assert_eq!(interval.summary(ms(2000))," run 60% file 10% draw 15% cap 5% wait 5% other 5%");
        assert_eq!(timing.summary(ms(1000))," other 100%");
    }

    #[test]
    fn title_hides_small_shares_without_filtering_csv_values(){
        let ms=Duration::from_millis;
        let time=PerfTime{run:ms(930),file:ms(20),display:ms(50),..Default::default()};
        assert_eq!(time.summary(ms(1000))," run 91% draw 5%");
        assert_eq!(time.percentages(ms(1000))[1],2.0);
    }

    #[test]
    fn title_disk_activity_tracks_each_interval_and_omits_absent_drives(){
        let initial=[Some((512,0)),Some((0,512)),Some((0,0))];
        let busy=[Some((1024,512)),Some((0,1024)),Some((2048,0))];
        assert_eq!(disk_activity(busy,initial)," | HD0 RW | HD1 W | CD R");
        assert_eq!(disk_activity(busy,busy)," | HD0 - | HD1 - | CD -");
        assert_eq!(disk_activity([Some((1536,512)),None,Some((0,0))],busy)," | HD0 R | CD -");
        assert_eq!(disk_activity(initial,[None;3])," | HD0 - | HD1 - | CD -");
        assert_eq!(disk_activity([None;3],busy),"");
    }

    #[test]
    fn performance_sample_rates_are_interval_based(){
        let a=PerfSample{guest:[0;7],disks:[None;3],steps:100,native:10,interpreted:20,hits:30,misses:10,single:2,block_steps:8,blocks:2,runs:1};
        let b=PerfSample{guest:[0;7],disks:[None;3],steps:300,native:70,interpreted:40,hits:60,misses:20,single:22,block_steps:48,blocks:12,runs:6};
        assert_eq!(b.rates(a,Duration::from_secs(2)),Some(PerfRates{step_delta:200,native:Some(75.0),cache:Some(75.0),block_share:Some(100.0*40.0/60.0),block_length:Some(4.0),chain_length:Some(2.0)}));
        assert_eq!(a.rates(a,Duration::from_secs(1)),Some(PerfRates{step_delta:0,native:None,cache:None,block_share:None,block_length:None,chain_length:None}));
        assert_eq!(b.rates(a,Duration::ZERO),None);
        assert_eq!(a.rates(b,Duration::from_secs(1)),None);
    }

    #[test]
    fn window_title_uses_pil_pc_for_booted_and_dine_dos_for_dos() {
        assert_eq!(window_title(true), "PIL PC console");
        assert_eq!(window_title(false), "Dine DOS console");
    }

    #[test]
    fn console_title_keeps_disk_indicators_with_and_without_notes() {
        let busy=[Some((1024,0)),None,Some((0,0))];
        let prev=[Some((512,0)),None,Some((0,0))];
        let disks=disk_activity(busy,prev);
        assert_eq!(console_title(true,&disks,None),"PIL PC console | HD0 R | CD -");
        assert_eq!(console_title(false,&disks,Some("paused")),"Dine DOS console | HD0 R | CD - - paused");
        assert_eq!(console_title(true,"",Some("note")),"PIL PC console - note");
    }
}
