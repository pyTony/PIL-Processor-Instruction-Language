//! Reusable Win32/GDI RGB framebuffer window for Dine (pil and the Dine
//! library); on Linux and Termux:X11 the window is `dine_x11` (feature `x11`).
//! No interpreter or DOS dependency.
//! `Frame` contains host RGB pixels, never guest state or pointers.

#[cfg(any(windows,all(unix,feature="x11")))]
pub(crate) struct Frame {
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) pixels: Vec<u32>,
}

/// Groups `(title, [(command_id, label)])` shown in the host popup menu.
#[cfg(any(windows,all(unix,feature="x11"),test))]
pub(crate) type MenuGroups=Vec<(String,Vec<(u16,String)>)>;

/// Input from an interactive window, before any DOS mapping: a typed
/// character, a key that types none (Windows virtual-key code), or the mouse
/// in client coordinates.
#[cfg(any(windows,all(unix,feature="x11"),test))]
#[derive(Clone,Copy,Debug)]
#[cfg_attr(not(windows),allow(dead_code))]
pub(crate) enum Input{
    Physical{vk:u16,scan:u8,extended:bool,down:bool,repeat:u16,shift:bool,ctrl:bool,alt:bool},
    Text{scan:u8,extended:bool,ch:char,shift:bool,ctrl:bool,alt:bool},
    DeadKey,
    FocusLost,
    NumLock(bool),
    CapsLock(bool),
    Char{ch:char,shift:bool,ctrl:bool,alt:bool},
    Key{vk:u16,shift:bool,ctrl:bool,alt:bool},
    Mouse{x:i32,y:i32,width:i32,height:i32,buttons:u16,shift:bool,raw_deltas:bool},
    MouseDelta{dx:i32,dy:i32,shift:bool},
    Menu{id:u16},
    CloseRequested,
}

#[cfg(windows)]
pub(crate) use self::windows::{Window,set_clipboard,set_clipboard_bmp,clipboard};
#[cfg(all(unix,feature="x11"))]
pub(crate) use crate::dine_x11::{Window,set_clipboard,set_clipboard_bmp,clipboard};

/// Shared host scaling preference. Integer scaling remains the default.
#[cfg(any(windows,all(unix,feature="x11"),test))]
static FREE_SCALING:std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(false);
#[cfg(any(windows,all(unix,feature="x11"),test))]
pub(crate) fn free_scaling()->bool{FREE_SCALING.load(std::sync::atomic::Ordering::Relaxed)}
#[cfg(any(windows,all(unix,feature="x11")))]
pub(crate) fn set_free_scaling(free:bool){FREE_SCALING.store(free,std::sync::atomic::Ordering::Relaxed);}
#[cfg(any(windows,all(unix,feature="x11")))]
pub(crate) fn current_view(cw:i32,ch:i32,fw:i32,fh:i32)->(i32,i32,i32,i32){
    scaled_view(cw,ch,fw,fh,free_scaling())
}

/// Centre the largest whole-pixel picture that fits. Shrink proportionally
/// only when even the native picture would be clipped.
#[cfg(test)]
pub(crate) fn view(client_w:i32,client_h:i32,frame_w:i32,frame_h:i32)->(i32,i32,i32,i32){
    scaled_view(client_w,client_h,frame_w,frame_h,false)
}
#[cfg_attr(not(any(windows,all(unix,feature="x11"),test)),allow(dead_code))]
fn scaled_view(client_w:i32,client_h:i32,frame_w:i32,frame_h:i32,free:bool)->(i32,i32,i32,i32){
    if client_w<=0||client_h<=0||frame_w<=0||frame_h<=0{return (0,0,client_w.max(0),client_h.max(0));}
    let (cw,ch,fw,fh)=(i64::from(client_w),i64::from(client_h),i64::from(frame_w),i64::from(frame_h));
    let (fit_w,fit_h)=if cw*fh<=ch*fw{(cw,(cw*fh/fw).max(1))}else{((ch*fw/fh).max(1),ch)};
    let scale=(cw/fw).min(ch/fh);
    let (w,h)=if !free&&scale>=1{(fw*scale,fh*scale)}else{(fit_w,fit_h)};
    (((cw-w)/2) as i32,((ch-h)/2) as i32,w as i32,h as i32)
}

/// The whole-number enlargement for a new window: `DINE_WINDOW_SCALE` (1-8)
/// when set, otherwise double pixels if they fit and native size elsewhere.
#[cfg_attr(not(any(windows,all(unix,feature="x11"))),allow(dead_code))]
pub(crate) fn initial_scale(setting:Option<&str>,room_w:i32,room_h:i32,frame_w:i32,frame_h:i32)->i32{
    if let Some(n)=setting.and_then(|s|s.trim().parse::<i32>().ok()).filter(|n|(1..=8).contains(n)){return n;}
    if frame_w<=0||frame_h<=0{return 1;}
    (room_w/frame_w).min(room_h/frame_h).clamp(1,2)
}

/// Track guest mode changes only while the host window is still at the
/// size we chose. A user resize takes precedence over automatic sizing.
#[cfg(any(windows,all(unix,feature="x11"),test))]
pub(crate) struct AutoSize{
    frame:(i32,i32),
    pub(crate) client:(i32,i32),
}
#[cfg(any(windows,all(unix,feature="x11"),test))]
impl AutoSize{
    pub(crate) fn new(frame:(i32,i32),room:(i32,i32),setting:Option<&str>)->Self{
        let scale=initial_scale(setting,room.0,room.1,frame.0,frame.1);
        let client=(frame.0.saturating_mul(scale).clamp(1,16000),frame.1.saturating_mul(scale).clamp(1,16000));
        Self{frame,client}
    }
    pub(crate) fn changed(&self,frame:(i32,i32),client:(i32,i32))->bool{
        self.frame!=frame && self.client==client && frame.0>0 && frame.1>0
    }
}

/// Non-empty border strips `(x, y, width, height)` around the centered picture
/// `(vx, vy, vw, vh)` inside a `client_w` x `client_h` window.
#[cfg(any(all(unix,feature="x11"),test))]
pub(crate) fn border_rects(client_w:i32,client_h:i32,vx:i32,vy:i32,vw:i32,vh:i32)->Vec<(i32,i32,i32,i32)>{
    let mut rects=Vec::with_capacity(4);
    if client_w<=0||client_h<=0{return rects;}
    if vw<=0||vh<=0{
        rects.push((0,0,client_w,client_h));
        return rects;
    }
    if vy>0{rects.push((0,0,client_w,vy));}
    let bottom=vy.saturating_add(vh);
    if bottom<client_h{rects.push((0,bottom,client_w,client_h-bottom));}
    if vx>0{rects.push((0,vy,vx,vh));}
    let right=vx.saturating_add(vw);
    if right<client_w{rects.push((right,vy,client_w-right,vh));}
    rects
}

// A released relative pointer still supports host gestures. Win32 drag
// capture (GetCapture) lasts through button-up even if Shift comes up first.
#[cfg(any(windows,test))]
#[derive(Debug,PartialEq,Eq)]
enum FreePointer{Host,Recapture,Ignore}
#[cfg(any(windows,test))]
fn free_pointer(press:bool,shift:bool,drag:bool)->FreePointer{
    if drag||press&&shift{FreePointer::Host}
    else if press{FreePointer::Recapture}
    else{FreePointer::Ignore}
}
#[cfg(any(windows,test))]
fn clip_within_client(clip:(i32,i32,i32,i32),client:(i32,i32,i32,i32))->bool{
    clip.2>clip.0&&clip.3>clip.1
        &&clip.0>=client.0&&clip.1>=client.1
        &&clip.2<=client.2&&clip.3<=client.3
}
#[cfg(any(windows,test))]
fn point_in_rect(point:(i32,i32),rect:(i32,i32,i32,i32))->bool{
    point.0>=rect.0&&point.0<rect.2&&point.1>=rect.1&&point.1<rect.3
}

// Host-owned mouse presses must not become guest presses on a later
// WM_MOUSEMOVE carrying the same held-button bits. An explicit new press
// also clears stale ownership when its predecessor was released outside.
#[cfg(any(windows,test))]
#[derive(Clone,Copy,Default)]
struct MouseButtonGate{blocked:u16}
#[cfg(any(windows,test))]
impl MouseButtonGate{
    fn suppress(&mut self,buttons:u16){self.blocked|=buttons&7;}
    fn filter(&mut self,buttons:u16,new_press:u16)->u16{
        self.blocked&=!new_press;
        self.blocked&=buttons;
        buttons&!self.blocked
    }
}

// Win32 emits a synthetic left-Ctrl event alongside right Alt on AltGr
// layouts. Translated-input clients want the character, not those two
// modifiers. Only suppress a recognized pair; ordinary right Alt and
// genuine Ctrl+Alt remain physical keys.
#[cfg(any(windows,test))]
#[derive(Clone,Copy,Default)]
struct AltGrFilter{fake_ctrl:bool,right_alt:bool,real_ctrl:bool}
#[cfg(any(windows,test))]
impl AltGrFilter{
    fn skip(&mut self,vk:u16,extended:bool,down:bool,paired:bool,booted:bool)->bool{
        if matches!(vk,0x11|0xa2)&&!extended{
            if down{
                if self.real_ctrl{return false;}
                if paired||self.fake_ctrl{
                    self.fake_ctrl=true;
                    if !booted{self.right_alt=true;}
                    return true;
                }
                self.real_ctrl=true;
                return false;
            }
            if self.real_ctrl{self.real_ctrl=false;return false;}
            if self.fake_ctrl{self.fake_ctrl=false;return true;}
            return false;
        }
        if !booted&&matches!(vk,0x12|0xa5)&&extended&&self.right_alt{
            if !down{self.right_alt=false;}
            return true;
        }
        false
    }
}

// Shell-reserved keys claimed by an active hardware guest. Ownership lasts
// until release, even if Alt is released first or the window loses focus.
#[cfg(any(windows,test))]
fn system_key_bit(vk:u32)->u16{
    match vk{0x5b=>1,0x5c=>2,0x09=>4,0x1b=>8,_=>0}
}
#[cfg(any(windows,test))]
fn capture_system_key(vk:u32,down:bool,alt:bool,ctrl:bool,active:bool,owned:u16)->bool{
    let bit=system_key_bit(vk);
    bit!=0&&(owned&bit!=0||down&&active&&(matches!(vk,0x5b|0x5c)||alt&&!ctrl))
}

#[cfg(any(windows,all(unix,feature="x11"),test))]
#[cfg_attr(not(test),allow(dead_code))]
pub(crate) fn merge_surface_dirty(
    prev:(usize,usize,usize,u8,crate::dine_surface::DirtyRegion),
    next:(usize,usize,usize,u8,crate::dine_surface::DirtyRegion),
)->crate::dine_surface::DirtyRegion{
    if prev.0==next.0&&prev.1==next.1&&prev.2==next.2&&prev.3==next.3{
        prev.4.merge(next.4)
    }else{
        crate::dine_surface::DirtyRegion::Full
    }
}

#[cfg(windows)]
mod windows {
    use super::{Frame,Input,MenuGroups,current_view as view,AutoSize,AltGrFilter,clip_within_client,point_in_rect,system_key_bit,capture_system_key};
    // This module is also copied into generated standalone DOS executables.
    // Keep diagnostics self-contained: standalone code has no dine_display.
    fn debug_log(message:&str) {
        let Some(path)=std::env::var_os("DINE_VIDEO_LOG") else {return;};
        if path.is_empty(){return;}
        let milliseconds=std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0,|elapsed|elapsed.as_millis());
        let line=format!("{milliseconds} pid={} {message}\n",std::process::id());
        use std::io::Write as _;
        let _=std::fs::OpenOptions::new().create(true).append(true)
            .open(std::path::Path::new(&path))
            .and_then(|mut file|file.write_all(line.as_bytes()));
    }
    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::{atomic::{AtomicBool,AtomicIsize,AtomicU16,Ordering},mpsc,Mutex,OnceLock};
    use std::thread;

    type Handle=*mut c_void;
    const WM_CLOSE:u32=0x10;
    const WM_DESTROY:u32=0x02;
    const WM_MOVE:u32=0x03;
    const WM_SIZE:u32=0x05;
    const WM_ACTIVATE:u32=0x0006;
    const WM_ACTIVATEAPP:u32=0x001c;
    const WM_CANCELMODE:u32=0x001f;
    const WM_NCLBUTTONDOWN:u32=0x00a1;
    const WM_PAINT:u32=0x0f;
    const WM_ERASEBKGND:u32=0x14;
    const WM_SETCURSOR:u32=0x20;
    const WM_MOUSEACTIVATE:u32=0x21;
    const MA_ACTIVATEANDEAT:isize=2;
    const HTCLIENT:u16=1;
    const WM_INPUT:u32=0x00ff;
    const WM_MOUSEMOVE:u32=0x0200;
    const WM_LBUTTONDOWN:u32=0x0201;
    const WM_LBUTTONUP:u32=0x0202;
    const WM_RBUTTONDOWN:u32=0x0204;
    const WM_RBUTTONUP:u32=0x0205;
    const WM_MBUTTONDOWN:u32=0x0207;
    const WM_MBUTTONUP:u32=0x0208;
    const WM_ENTERSIZEMOVE:u32=0x0231;
    const WM_EXITSIZEMOVE:u32=0x0232;
    const RID_INPUT:u32=0x1000_0003;
    const RIM_TYPEMOUSE:u32=0;
    const MOUSE_MOVE_ABSOLUTE:u16=0x0001;
    const WS_OVERLAPPEDWINDOW:u32=0x00cf0000;
    const WS_EX_NOACTIVATE:u32=0x08000000;
    const SW_SHOWNOACTIVATE:i32=4;
    const SW_SHOWNORMAL:i32=1;
    const CW_USEDEFAULT:i32=i32::MIN;
    const DIB_RGB_COLORS:u32=0;
    const SRCCOPY:u32=0x00cc0020;
    const BLACK_BRUSH:i32=4;
    const BLACKNESS:u32=0x00000042;
    const CS_VREDRAW:u32=0x0001;
    const CS_HREDRAW:u32=0x0002;
    const CS_OWNDC:u32=0x0020;
    const PFD_DOUBLEBUFFER:u32=0x0000_0001;
    const PFD_DRAW_TO_WINDOW:u32=0x0000_0004;
    const PFD_SUPPORT_OPENGL:u32=0x0000_0020;
    const PFD_TYPE_RGBA:u8=0;
    const PFD_MAIN_PLANE:u8=0;
    const SPI_GETWORKAREA:u32=0x0030;
    const ERROR_CLASS_ALREADY_EXISTS:u32=1410;

    use crate::dine_surface::{DirtyRegion,FrameMailbox,MailboxFrame,PresentSnapshot,RecycledSurfaceBuffer,SurfaceKey};
    static MAILBOX:OnceLock<FrameMailbox>=OnceLock::new();
    fn mailbox()->&'static FrameMailbox{MAILBOX.get_or_init(FrameMailbox::new)}
    static MOUSE_EVENTS:OnceLock<Mutex<VecDeque<(u16,u16,u16)>>>=OnceLock::new();
    static MOUSE_MAX_X:AtomicU16=AtomicU16::new(639);
    static MOUSE_MAX_Y:AtomicU16=AtomicU16::new(199);
    /// Hide the host pointer over the client area (the guest draws its own).
    static HIDE_POINTER:AtomicBool=AtomicBool::new(false);
    /// Whether the guest uses a relative hardware pointer (PS/2 or serial)
    /// that needs the host cursor confined to the client area while captured.
    static CONFINE_WANTED:AtomicBool=AtomicBool::new(false);
    /// True while the host cursor is clipped to the client area.
    static POINTER_CAPTURED:AtomicBool=AtomicBool::new(false);
    static RAW_RELATIVE:AtomicBool=AtomicBool::new(false);
    static SUPPRESS_RAW_INPUT:AtomicBool=AtomicBool::new(false);
    static HOST_MENU_ACTIVE:AtomicBool=AtomicBool::new(false);
    // Only the focused booted-PC console claims shell switching shortcuts.
    static GUEST_SYSTEM_KEYS:AtomicBool=AtomicBool::new(false);
    static CAPTURED_SYSTEM_KEYS:AtomicU16=AtomicU16::new(0);
    static WINDOW:AtomicIsize=AtomicIsize::new(0);
    static CLOSED:AtomicBool=AtomicBool::new(false);
    static DEFER_CLOSE:AtomicBool=AtomicBool::new(false);
    static PAINT_REPORTED:AtomicBool=AtomicBool::new(false);
    // Raw hardware guests interpret their own keyboard layout. Only the
    // translated host UI/DOS path filters Windows' AltGr modifier pair.
    static BOOTED_KEYBOARD:AtomicBool=AtomicBool::new(false);
    std::thread_local!{
        static ALTGR:std::cell::Cell<AltGrFilter>=std::cell::Cell::new(AltGrFilter::default());
        static MOUSE_GATE:std::cell::Cell<super::MouseButtonGate>=std::cell::Cell::new(super::MouseButtonGate::default());
        static WGL:std::cell::RefCell<Option<WglState>>=const{std::cell::RefCell::new(None)};
        static ACTIVE_FRAME:std::cell::RefCell<Option<MailboxFrame>>=const{std::cell::RefCell::new(None)};
    }
    /// Set for a window that takes keyboard and mouse input (the DOS console).
    static INPUT:OnceLock<Mutex<Option<mpsc::Sender<Input>>>>=OnceLock::new();
    static TITLE:OnceLock<Mutex<String>>=OnceLock::new();
    static HOST_MENU:OnceLock<Mutex<MenuGroups>>=OnceLock::new();
    const WM_HOST_MENU:u32=0x8001;
    const WM_CONFINE_POINTER:u32=0x8002;
    const WM_KEYDOWN:u32=0x100;
    const WM_KEYUP:u32=0x101;
    const WM_SYSKEYUP:u32=0x105;
    const WM_KILLFOCUS:u32=0x08;
    const WM_SETFOCUS:u32=0x07;
    const WM_DEADCHAR:u32=0x103;
    const WM_SYSDEADCHAR:u32=0x107;
    const WM_CHAR:u32=0x102;
    const WM_SYSKEYDOWN:u32=0x104;
    const WM_SYSCHAR:u32=0x106;
    const VK_SHIFT:i32=0x10;
    const VK_CONTROL:i32=0x11;
    const VK_MENU:i32=0x12;
    const VK_CAPITAL:i32=0x14;
    const VK_NUMLOCK:i32=0x90;

    fn send(input:Input)->bool{
        let Some(state)=INPUT.get() else {return false;};
        let Ok(guard)=state.lock() else {return false;};
        match guard.as_ref(){Some(tx)=>{let _=tx.send(input);true},None=>false}
    }
    fn held(vk:i32)->bool{unsafe{GetKeyState(vk)<0}}

    fn translated_modifiers()->(bool,bool){
        let filter=ALTGR.with(|s|s.get());
        if BOOTED_KEYBOARD.load(Ordering::Acquire){
            return (if filter.fake_ctrl{held(0xa3)}else{held(VK_CONTROL)},held(VK_MENU));
        }
        (if filter.fake_ctrl{held(0xa3)}else{held(VK_CONTROL)},
         if filter.right_alt{held(0xa4)}else{held(VK_MENU)})
    }
    unsafe fn altgr_pair(hwnd:Handle,vk:u16,extended:bool,down:bool)->bool{
        if !matches!(vk,0x11|0xa2)||extended||!down{return false;}
        // Inspect, but never remove, the next key-down message. Windows
        // puts synthetic left Ctrl and extended right Alt at the same time;
        // check WM_KEYDOWN and WM_SYSKEYDOWN separately so queued WM_CHAR
        // or WM_KEYUP messages from earlier keys cannot hide the pair.
        let time=GetMessageTime() as u32;
        for filter in [WM_KEYDOWN,WM_SYSKEYDOWN]{
            let mut next=std::mem::MaybeUninit::<Msg>::uninit();
            if PeekMessageW(next.as_mut_ptr(),hwnd,filter,filter,0)!=0{
                let next=next.assume_init_ref();
                if next.time==time&&matches!(next.wparam,0x12|0xa5)&&next.lparam&(1<<24)!=0{
                    return true;
                }
            }
        }
        false
    }

    #[repr(C)]
    #[derive(Default,Clone,Copy)]
    struct Point{x:i32,y:i32}
    #[repr(C)]
    #[derive(Default,Clone,Copy)]
    struct Rect{left:i32,top:i32,right:i32,bottom:i32}
    #[repr(C)]
    struct MonitorInfo{size:u32,monitor:Rect,work:Rect,flags:u32}
    #[repr(C)]
    struct Msg{
        hwnd:Handle,message:u32,wparam:usize,lparam:isize,
        time:u32,point:Point,private:u32,
    }
    #[repr(C)]
    struct WndClass{
        style:u32,
        proc:Option<unsafe extern "system" fn(Handle,u32,usize,isize)->isize>,
        class_extra:i32,window_extra:i32,
        instance:Handle,icon:Handle,cursor:Handle,
        background:Handle,menu_name:*const u16,class_name:*const u16,
    }
    #[repr(C)]
    #[derive(Default)]
    struct Paint{
        dc:Handle,erase:i32,rect:Rect,restore:i32,increment:i32,
        reserved:[u8;32],
    }
    #[repr(C)]
    struct BitmapInfoHeader{
        size:u32,width:i32,height:i32,planes:u16,bits:u16,
        compression:u32,image_size:u32,xppm:i32,yppm:i32,
        used:u32,important:u32,
    }
    #[repr(C)]
    struct BitmapInfo{header:BitmapInfoHeader,colors:[u32;1]}
    #[repr(C)]
    struct BitmapInfo256{header:BitmapInfoHeader,colors:[[u8;4];256]}
    #[repr(C)]
    struct PixelFormatDescriptor{
        size:u16,version:u16,flags:u32,pixel_type:u8,
        color_bits:u8,red_bits:u8,red_shift:u8,green_bits:u8,green_shift:u8,
        blue_bits:u8,blue_shift:u8,alpha_bits:u8,alpha_shift:u8,
        accum_bits:u8,accum_red_bits:u8,accum_green_bits:u8,accum_blue_bits:u8,accum_alpha_bits:u8,
        depth_bits:u8,stencil_bits:u8,aux_buffers:u8,layer_type:u8,reserved:u8,
        layer_mask:u32,visible_mask:u32,damage_mask:u32,
    }
    #[repr(C)]
    struct RawInputDevice{usage_page:u16,usage:u16,flags:u32,target:Handle}
    #[repr(C)]
    struct RawInputHeader{kind:u32,size:u32,device:Handle,wparam:usize}
    #[repr(C)]
    struct RawMouse{flags:u16,_pad:u16,buttons:u32,raw_buttons:u32,last_x:i32,last_y:i32,extra:u32}
    #[repr(C)]
    struct RawInputMouse{header:RawInputHeader,mouse:RawMouse}

    #[link(name="kernel32")]
    extern "system" {
        fn GetModuleHandleW(name:*const u16)->Handle;
        fn LoadLibraryW(name:*const u16)->Handle;
        fn FreeLibrary(module:Handle)->i32;
        fn GetProcAddress(module:Handle,name:*const u8)->*mut c_void;
        fn GetLastError()->u32;
        fn GlobalAlloc(flags:u32,bytes:usize)->Handle;
        fn GlobalLock(memory:Handle)->*mut c_void;
        fn GlobalUnlock(memory:Handle)->i32;
        fn GlobalFree(memory:Handle)->Handle;
        fn GlobalSize(memory:Handle)->usize;
    }
    #[link(name="user32")]
    extern "system" {
        fn RegisterClassW(class:*const WndClass)->u16;
        fn CreateWindowExW(ex:u32,class:*const u16,title:*const u16,style:u32,
            x:i32,y:i32,width:i32,height:i32,parent:Handle,menu:Handle,
            instance:Handle,param:*mut c_void)->Handle;
        fn DefWindowProcW(window:Handle,message:u32,wparam:usize,lparam:isize)->isize;
        fn DestroyWindow(window:Handle)->i32;
        fn PostQuitMessage(code:i32);
        fn GetMessageW(message:*mut Msg,window:Handle,min:u32,max:u32)->i32;
        fn SetWindowsHookExW(kind:i32,callback:Option<unsafe extern "system" fn(i32,usize,isize)->isize>,module:Handle,thread:u32)->Handle;
        fn UnhookWindowsHookEx(hook:Handle)->i32;
        fn CallNextHookEx(hook:Handle,code:i32,w:usize,l:isize)->isize;
        fn GetForegroundWindow()->Handle;
        fn TranslateMessage(message:*const Msg)->i32;
        fn DispatchMessageW(message:*const Msg)->isize;
        fn ShowWindow(window:Handle,how:i32)->i32;
        fn SetWindowPos(window:Handle,after:Handle,x:i32,y:i32,cx:i32,cy:i32,flags:u32)->i32;
        fn InvalidateRect(window:Handle,area:*const Rect,erase:i32)->i32;
        fn PostMessageW(window:Handle,message:u32,wparam:usize,lparam:isize)->i32;
        fn BeginPaint(window:Handle,paint:*mut Paint)->Handle;
        fn EndPaint(window:Handle,paint:*const Paint)->i32;
        fn GetDC(window:Handle)->Handle;
        fn ReleaseDC(window:Handle,dc:Handle)->i32;
        fn GetClientRect(window:Handle,area:*mut Rect)->i32;
        fn IsZoomed(window:Handle)->i32;
        fn IsIconic(window:Handle)->i32;
        fn MonitorFromWindow(window:Handle,flags:u32)->Handle;
        fn GetMonitorInfoW(monitor:Handle,info:*mut MonitorInfo)->i32;
        fn GetWindowRect(window:Handle,area:*mut Rect)->i32;
        fn IsWindowVisible(window:Handle)->i32;
        fn GetKeyState(key:i32)->i16;
        fn GetMessageTime()->i32;
        fn PeekMessageW(message:*mut Msg,window:Handle,min:u32,max:u32,remove:u32)->i32;
        fn GetAsyncKeyState(key:i32)->i16;
        fn GetFocus()->Handle;
        fn SetFocus(window:Handle)->Handle;
        fn SetForegroundWindow(window:Handle)->i32;
        fn LoadCursorW(instance:Handle,name:usize)->Handle;
        fn SetCursor(cursor:Handle)->Handle;
        fn ClipCursor(rect:*const Rect)->i32;
        fn GetClipCursor(rect:*mut Rect)->i32;
        fn ClientToScreen(window:Handle,point:*mut Point)->i32;
        fn AdjustWindowRectEx(area:*mut Rect,style:u32,menu:i32,ex:u32)->i32;
        fn SystemParametersInfoW(action:u32,param:u32,data:*mut c_void,ini:u32)->i32;
        fn OpenClipboard(owner:Handle)->i32;
        fn CloseClipboard()->i32;
        fn EmptyClipboard()->i32;
        fn SetClipboardData(format:u32,memory:Handle)->Handle;
        fn GetClipboardData(format:u32)->Handle;
        fn GetCapture()->Handle;
        fn SetCapture(window:Handle)->Handle;
        fn ReleaseCapture()->i32;
        fn CreatePopupMenu()->Handle;
        fn AppendMenuW(menu:Handle,flags:u32,id:usize,text:*const u16)->i32;
        fn TrackPopupMenu(menu:Handle,flags:u32,x:i32,y:i32,reserved:i32,owner:Handle,area:*const Rect)->u32;
        fn DestroyMenu(menu:Handle)->i32;
        fn GetCursorPos(point:*mut Point)->i32;
        fn SetWindowTextW(window:Handle,text:*const u16)->i32;
        fn RegisterRawInputDevices(devices:*const RawInputDevice,count:u32,size:u32)->i32;
        fn GetRawInputData(raw:Handle,command:u32,data:*mut c_void,size:*mut u32,header_size:u32)->u32;
    }
    const CF_DIB:u32=8;
    const CF_UNICODETEXT:u32=13;
    const GMEM_MOVEABLE:u32=0x0002;

    fn write_clipboard(format:u32,bytes:&[u8])->bool{
        let hwnd=WINDOW.load(Ordering::Acquire);
        if hwnd==0||bytes.is_empty(){return false;}
        unsafe{
            if OpenClipboard(hwnd as Handle)==0{return false;}
            let mut done=false;
            if EmptyClipboard()!=0{
                let memory=GlobalAlloc(GMEM_MOVEABLE,bytes.len());
                if !memory.is_null(){
                    let at=GlobalLock(memory).cast::<u8>();
                    if at.is_null(){GlobalFree(memory);}else{
                        ptr::copy_nonoverlapping(bytes.as_ptr(),at,bytes.len());
                        GlobalUnlock(memory);
                        // The clipboard owns the memory once this succeeds.
                        if SetClipboardData(format,memory).is_null(){GlobalFree(memory);}else{done=true;}
                    }
                }
            }
            CloseClipboard();
            done
        }
    }

    /// Put `text` on the Windows clipboard, owned by the window. Returns
    /// whether it got there.
    pub(crate) fn set_clipboard(text:&str)->bool{
        let wide:Vec<u16>=text.encode_utf16().chain(std::iter::once(0)).collect();
        // Safety: `wide` lives for the call and holds initialized little-endian u16 units.
        let bytes=unsafe{std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(),wide.len()*2)};
        write_clipboard(CF_UNICODETEXT,bytes)
    }
    /// Put a 24-bit Windows BMP's DIB payload (`bmp[14..]`) on the Windows clipboard.
    pub(crate) fn set_clipboard_bmp(bmp:&[u8])->bool{
        bmp.get(14..).is_some_and(|dib|write_clipboard(CF_DIB,dib))
    }
    /// The text on the Windows clipboard, if there is any.
    pub(crate) fn clipboard()->Option<String>{
        let hwnd=WINDOW.load(Ordering::Acquire);
        unsafe{
            if OpenClipboard(hwnd as Handle)==0{return None;}
            let memory=GetClipboardData(CF_UNICODETEXT);
            let text=if memory.is_null(){None}else{
                let at=GlobalLock(memory).cast::<u16>();
                if at.is_null(){None}else{
                    let units=GlobalSize(memory)/2;
                    let slice=std::slice::from_raw_parts(at,units);
                    let end=slice.iter().position(|&u|u==0).unwrap_or(units);
                    let text=String::from_utf16_lossy(&slice[..end]);
                    GlobalUnlock(memory);
                    Some(text)
                }
            };
            CloseClipboard();
            text
        }
    }
    #[link(name="gdi32")]
    extern "system" {
        fn StretchDIBits(dc:Handle,dx:i32,dy:i32,dw:i32,dh:i32,
            sx:i32,sy:i32,sw:i32,sh:i32,bits:*const c_void,
            info:*const BitmapInfo,usage:u32,rop:u32)->i32;
        fn PatBlt(dc:Handle,x:i32,y:i32,w:i32,h:i32,rop:u32)->i32;
        fn GetStockObject(object:i32)->Handle;
        fn ChoosePixelFormat(dc:Handle,pfd:*const PixelFormatDescriptor)->i32;
        fn SetPixelFormat(dc:Handle,format:i32,pfd:*const PixelFormatDescriptor)->i32;
        fn SwapBuffers(dc:Handle)->i32;
    }

    struct WglState{
        dc:Handle,
        glrc:Handle,
        opengl32:Handle,
        wgl_make_current:unsafe extern "system" fn(Handle,Handle)->i32,
        wgl_delete_context:unsafe extern "system" fn(Handle)->i32,
        presenter:crate::dine_gl::GlPresenter,
    }
    impl WglState{
        unsafe fn create(hwnd:Handle)->Result<Self,String>{
            let setting=std::env::var("DINE_VIDEO_BACKEND").ok();
            if crate::dine_gl::parse_video_backend(setting.as_deref())==crate::dine_gl::VideoBackend::Gdi{
                return Err("disabled by DINE_VIDEO_BACKEND=gdi".into());
            }
            let dc=GetDC(hwnd);
            if dc.is_null(){return Err("GetDC returned null".into());}
            let pfd=PixelFormatDescriptor{
                size:std::mem::size_of::<PixelFormatDescriptor>() as u16,
                version:1,
                flags:PFD_DRAW_TO_WINDOW|PFD_SUPPORT_OPENGL|PFD_DOUBLEBUFFER,
                pixel_type:PFD_TYPE_RGBA,
                color_bits:32,
                red_bits:0,red_shift:0,green_bits:0,green_shift:0,
                blue_bits:0,blue_shift:0,alpha_bits:0,alpha_shift:0,
                accum_bits:0,accum_red_bits:0,accum_green_bits:0,accum_blue_bits:0,accum_alpha_bits:0,
                depth_bits:0,stencil_bits:0,aux_buffers:0,layer_type:PFD_MAIN_PLANE,reserved:0,
                layer_mask:0,visible_mask:0,damage_mask:0,
            };
            let format=ChoosePixelFormat(dc,&pfd);
            if format==0{ReleaseDC(hwnd,dc);return Err("ChoosePixelFormat failed".into());}
            if SetPixelFormat(dc,format,&pfd)==0{ReleaseDC(hwnd,dc);return Err("SetPixelFormat failed".into());}
            let dll:Vec<u16>="opengl32.dll\0".encode_utf16().collect();
            let opengl32=LoadLibraryW(dll.as_ptr());
            if opengl32.is_null(){ReleaseDC(hwnd,dc);return Err("LoadLibraryW(opengl32.dll) failed".into());}
            let create_ptr=GetProcAddress(opengl32,b"wglCreateContext\0".as_ptr());
            let delete_ptr=GetProcAddress(opengl32,b"wglDeleteContext\0".as_ptr());
            let current_ptr=GetProcAddress(opengl32,b"wglMakeCurrent\0".as_ptr());
            let proc_ptr=GetProcAddress(opengl32,b"wglGetProcAddress\0".as_ptr());
            if create_ptr.is_null()||delete_ptr.is_null()||current_ptr.is_null()||proc_ptr.is_null(){
                FreeLibrary(opengl32);
                ReleaseDC(hwnd,dc);
                return Err("missing required WGL exports".into());
            }
            let wgl_create_context:unsafe extern "system" fn(Handle)->Handle=std::mem::transmute(create_ptr);
            let wgl_delete_context:unsafe extern "system" fn(Handle)->i32=std::mem::transmute(delete_ptr);
            let wgl_make_current:unsafe extern "system" fn(Handle,Handle)->i32=std::mem::transmute(current_ptr);
            let wgl_get_proc_address:unsafe extern "system" fn(*const u8)->*mut c_void=std::mem::transmute(proc_ptr);

            let glrc=wgl_create_context(dc);
            if glrc.is_null(){
                FreeLibrary(opengl32);
                ReleaseDC(hwnd,dc);
                return Err("wglCreateContext failed".into());
            }
            if wgl_make_current(dc,glrc)==0{
                wgl_delete_context(glrc);
                FreeLibrary(opengl32);
                ReleaseDC(hwnd,dc);
                return Err("wglMakeCurrent failed".into());
            }
            let swap_ext=wgl_get_proc_address(b"wglSwapIntervalEXT\0".as_ptr());
            if crate::dine_gl::wgl_proc_valid(swap_ext){
                let swap_interval:unsafe extern "system" fn(i32)->i32=std::mem::transmute(swap_ext);
                let _=swap_interval(0);
            }
            let presenter=match crate::dine_gl::GlPresenter::new(|name|{
                let Ok(cname)=std::ffi::CString::new(name) else {return ptr::null();};
                let p=wgl_get_proc_address(cname.as_ptr().cast::<u8>());
                if crate::dine_gl::wgl_proc_valid(p){
                    return p;
                }
                GetProcAddress(opengl32,cname.as_ptr().cast::<u8>())
            }){
                Ok(p)=>p,
                Err(err)=>{
                    wgl_make_current(ptr::null_mut(),ptr::null_mut());
                    wgl_delete_context(glrc);
                    FreeLibrary(opengl32);
                    ReleaseDC(hwnd,dc);
                    return Err(err);
                }
            };
            Ok(Self{dc,glrc,opengl32,wgl_make_current,wgl_delete_context,presenter})
        }
        unsafe fn destroy(mut self,hwnd:Handle){
            let _=(self.wgl_make_current)(self.dc,self.glrc);
            self.presenter.destroy();
            let _=(self.wgl_make_current)(ptr::null_mut(),ptr::null_mut());
            let _=(self.wgl_delete_context)(self.glrc);
            let _=FreeLibrary(self.opengl32);
            if !hwnd.is_null(){let _=ReleaseDC(hwnd,self.dc);}
        }
    }
    unsafe fn teardown_wgl(hwnd:Handle){
        if let Some(state)=WGL.with(|cell|cell.borrow_mut().take()){
            state.destroy(hwnd);
        }
    }

    /// The picture's place in the client area, from the current frame.
    fn frame_view(client:&Rect)->Option<(i32,i32,i32,i32)>{
        let (fw,fh)=frame_size()?;
        Some(view(client.right-client.left,client.bottom-client.top,fw,fh))
    }

    /// Update the window title bar from `TITLE`, adding the mouse-release hint
    /// while the host pointer is confined to the client area.
    unsafe fn apply_title(hwnd:Handle){
        if hwnd.is_null(){return;}
        let base=TITLE.get().and_then(|t|t.lock().ok().map(|t|t.clone()))
            .unwrap_or_else(||"Dine VGA (keyboard in terminal)".into());
        let text=if POINTER_CAPTURED.load(Ordering::Acquire){
            format!("{base} - Menu key releases mouse")
        }else{base};
        let wide:Vec<u16>=text.encode_utf16().chain(Some(0)).collect();
        SetWindowTextW(hwnd,wide.as_ptr());
    }

    unsafe fn client_screen_rect(hwnd:Handle)->Option<Rect>{
        let mut client=Rect::default();
        if GetClientRect(hwnd,&mut client)==0{return None;}
        let mut tl=Point{x:client.left,y:client.top};
        let mut br=Point{x:client.right,y:client.bottom};
        if ClientToScreen(hwnd,&mut tl)==0||ClientToScreen(hwnd,&mut br)==0||br.x<=tl.x||br.y<=tl.y{
            return None;
        }
        Some(Rect{left:tl.x,top:tl.y,right:br.x,bottom:br.y})
    }

    unsafe fn clip_intact(hwnd:Handle)->bool{
        if hwnd.is_null()||GetForegroundWindow()!=hwnd||GetFocus()!=hwnd||IsIconic(hwnd)!=0{
            return false;
        }
        let Some(screen)=client_screen_rect(hwnd) else {return false;};
        let mut clip=Rect::default();
        let mut pt=Point::default();
        if GetClipCursor(&mut clip)==0||GetCursorPos(&mut pt)==0{return false;}
        let c=(clip.left,clip.top,clip.right,clip.bottom);
        let s=(screen.left,screen.top,screen.right,screen.bottom);
        clip_within_client(c,s)&&point_in_rect((pt.x,pt.y),s)
    }

    unsafe fn sync_pointer_capture(hwnd:Handle){
        if POINTER_CAPTURED.load(Ordering::Acquire)&&!clip_intact(hwnd){
            apply_clip(hwnd,false);
        }
    }

    /// Confine or release the Windows host cursor inside the client area.
    unsafe fn apply_clip(hwnd:Handle,capture:bool){
        let want=capture
            &&!hwnd.is_null()
            &&CONFINE_WANTED.load(Ordering::Acquire)
            &&!SUPPRESS_RAW_INPUT.load(Ordering::Acquire)
            &&GetForegroundWindow()==hwnd
            &&GetFocus()==hwnd
            &&IsIconic(hwnd)==0;
        if want{
            if let Some(screen)=client_screen_rect(hwnd){
                if ClipCursor(&screen)!=0{
                    let changed=!POINTER_CAPTURED.swap(true,Ordering::AcqRel);
                    if HIDE_POINTER.load(Ordering::Acquire){SetCursor(ptr::null_mut());}
                    if changed{apply_title(hwnd);}
                    return;
                }
            }
        }
        let changed=POINTER_CAPTURED.swap(false,Ordering::AcqRel);
        ClipCursor(ptr::null());
        if changed{
            SetCursor(LoadCursorW(ptr::null_mut(),32512));
            apply_title(hwnd);
        }
    }

    #[repr(C)]
    struct LowLevelKey{vk:u32,scan:u32,flags:u32,time:u32,extra:usize}

    // WH_KEYBOARD_LL sees shell-reserved keys before ordinary window input.
    // Keep Ctrl+Esc and the secure attention sequence on the host. A captured
    // Tab/Esc release belongs to the guest even after Alt has gone up.
    unsafe extern "system" fn system_key_hook(code:i32,w:usize,l:isize)->isize{
        if code==0&&l!=0{
            let k=&*(l as *const LowLevelKey);
            let bit=system_key_bit(k.vk);
            if bit!=0&&k.flags&0x10==0{
                let down=k.flags&0x80==0;
                let hwnd=WINDOW.load(Ordering::Acquire) as Handle;
                let focused=!hwnd.is_null()&&GetForegroundWindow()==hwnd&&GetFocus()==hwnd
                    &&!SUPPRESS_RAW_INPUT.load(Ordering::Acquire);
                let owned=CAPTURED_SYSTEM_KEYS.load(Ordering::Acquire);
                let owns=owned&bit!=0;
                let active=focused&&GUEST_SYSTEM_KEYS.load(Ordering::Acquire);
                let alt=k.flags&0x20!=0;
                let ctrl=GetAsyncKeyState(VK_CONTROL)<0;
                if capture_system_key(k.vk,down,alt,ctrl,active,owned){
                    if down{CAPTURED_SYSTEM_KEYS.fetch_or(bit,Ordering::AcqRel);}
                    else{CAPTURED_SYSTEM_KEYS.fetch_and(!bit,Ordering::AcqRel);}
                    let win=matches!(k.vk,0x5b|0x5c);
                    if active&&(!down||!owns||!win&&alt&&!ctrl){
                        // Windows keys are enhanced set-1; Tab and Esc are
                        // ordinary 0F/01 make/break. Alt and Shift themselves
                        // still arrive through the normal window key path.
                        let scan=match k.vk{0x09=>0x0f,0x1b=>0x01,_=>k.vk as u8};
                        send(Input::Physical{vk:k.vk as u16,scan,extended:win,
                            down,repeat:1,shift:GetAsyncKeyState(VK_SHIFT)<0,ctrl,alt});
                    }
                    return 1;
                }
            }
        }
        CallNextHookEx(ptr::null_mut(),code,w,l)
    }

    fn mouse_press_bit(msg:u32)->u16{
        match msg{WM_LBUTTONDOWN=>1,WM_RBUTTONDOWN=>2,WM_MBUTTONDOWN=>4,_=>0}
    }
    fn suppress_mouse_buttons(buttons:u16){
        MOUSE_GATE.with(|slot|{let mut gate=slot.get();gate.suppress(buttons);slot.set(gate);});
    }
    unsafe fn held_mouse_buttons()->u16{
        u16::from(GetAsyncKeyState(1)<0)
            |(u16::from(GetAsyncKeyState(2)<0)<<1)
            |(u16::from(GetAsyncKeyState(4)<0)<<2)
    }
    unsafe extern "system" fn wndproc(hwnd:Handle,msg:u32,w:usize,l:isize)->isize{
        match msg{
            WM_CONFINE_POINTER=>{
                apply_clip(hwnd,w!=0);
                0
            },
            WM_HOST_MENU=>{
                HOST_MENU_ACTIVE.store(true,Ordering::Release);
                apply_clip(hwnd,false);
                if GetCapture()==hwnd{ReleaseCapture();}
                send(Input::FocusLost);
                SUPPRESS_RAW_INPUT.store(true,Ordering::Release);
                let menu=CreatePopupMenu();
                if menu.is_null(){HOST_MENU_ACTIVE.store(false,Ordering::Release);SUPPRESS_RAW_INPUT.store(false,Ordering::Release);send(Input::Menu{id:0});return 0;}
                if let Some(groups)=HOST_MENU.get().and_then(|m|m.lock().ok()){
                    for (title,items) in groups.iter(){
                        let sub=CreatePopupMenu();
                        if sub.is_null(){continue;}
                        for (id,label) in items{
                            let text:Vec<u16>=label.encode_utf16().chain(Some(0)).collect();
                            AppendMenuW(sub,0,usize::from(*id),text.as_ptr());
                        }
                        let title:Vec<u16>=title.encode_utf16().chain(Some(0)).collect();
                        AppendMenuW(menu,0x10,sub as usize,title.as_ptr());
                    }
                }
                let mut point=Point::default();GetCursorPos(&mut point);
                SetCursor(LoadCursorW(ptr::null_mut(),32512));
                let id=TrackPopupMenu(menu,0x100|0x2,point.x,point.y,0,hwnd,ptr::null());
                DestroyMenu(menu);
                // Menu selection may finish before the host button is up.
                suppress_mouse_buttons(held_mouse_buttons());
                HOST_MENU_ACTIVE.store(false,Ordering::Release);
                SUPPRESS_RAW_INPUT.store(false,Ordering::Release);
                send(Input::Menu{id:id as u16});0
            },
            WM_ERASEBKGND=>{
                if WGL.with(|cell|cell.borrow().is_some()){1}else{DefWindowProcW(hwnd,msg,w,l)}
            },
            WM_PAINT=>{
                let mut paint=Paint::default();
                let dc=BeginPaint(hwnd,&mut paint);
                if !dc.is_null(){
                    let mut rect=Rect::default();
                    GetClientRect(hwnd,&mut rect);
                    let (cw,ch)=(rect.right-rect.left,rect.bottom-rect.top);
                    let mb=mailbox();
                    let incoming=mb.take_pending();
                    ACTIVE_FRAME.with(|cell|{
                        let mut active=cell.borrow_mut();
                        if let Some(next)=incoming{
                            mb.swap_active(&mut active,next);
                        }
                        let Some(stored)=active.as_mut() else{return;};
                        let present_start=std::time::Instant::now();
                        let (fw,fh)=stored.dims();
                        let (x,y,w,h)=view(cw,ch,fw,fh);
                        let gl_dc=WGL.with(|cell|{
                            let mut slot=cell.borrow_mut();
                            let wgl=slot.as_mut()?;
                            let free=super::free_scaling();
                            let ok=match stored{
                                MailboxFrame::Rgb32{width,height,pixels,dirty}=>wgl.presenter.present_rgb32(
                                    *width,*height,pixels,*dirty,cw,ch,x,y,w,h,free
                                ),
                                MailboxFrame::Surface{surface,..}=>wgl.presenter.present_surface(
                                    surface,cw,ch,x,y,w,h,free
                                ),
                            };
                            if ok{
                                stored.clear_dirty();
                                Some(wgl.dc)
                            }else{
                                None
                            }
                        });
                        if let Some(swap_dc)=gl_dc{
                            SwapBuffers(swap_dc);
                            if !PAINT_REPORTED.swap(true,Ordering::AcqRel){
                                debug_log(&format!("WM_PAINT first OpenGL (WGL); client={cw}x{ch}; scanout={fw}x{fh}"));
                            }
                        }else{
                            // Black borders around a picture that does not fill the window.
                            PatBlt(dc,0,0,cw,y,BLACKNESS);
                            PatBlt(dc,0,y+h,cw,ch-y-h,BLACKNESS);
                            PatBlt(dc,0,y,x,h,BLACKNESS);
                            PatBlt(dc,x+w,y,cw-x-w,h,BLACKNESS);
                            let header=|bits:u16,used:u32|BitmapInfoHeader{
                                size:std::mem::size_of::<BitmapInfoHeader>() as u32,
                                width:fw,height:-fh,
                                planes:1,bits,compression:0,image_size:0,
                                xppm:0,yppm:0,used,important:used,
                            };
                            let drawn=match stored{
                                MailboxFrame::Rgb32{pixels,..}=>{
                                    let info=BitmapInfo{header:header(32,0),colors:[0]};
                                    StretchDIBits(dc,x,y,w,h,0,0,fw,fh,
                                        pixels.as_ptr().cast(),&info,DIB_RGB_COLORS,SRCCOPY)
                                }
                                MailboxFrame::Surface{surface,..} if surface.overlay.is_some()=>{
                                    let rgb=surface.to_rgb32();
                                    let info=BitmapInfo{header:header(32,0),colors:[0]};
                                    StretchDIBits(dc,x,y,w,h,0,0,fw,fh,
                                        rgb.as_ptr().cast(),&info,DIB_RGB_COLORS,SRCCOPY)
                                }
                                MailboxFrame::Surface{surface,..}=>match &surface.format{
                                    crate::dine_surface::PixelFormat::Bgrx8888=>{
                                        let info=BitmapInfo{header:header(32,0),colors:[0]};
                                        StretchDIBits(dc,x,y,w,h,0,0,fw,fh,
                                            surface.pixels.as_ptr().cast(),&info,DIB_RGB_COLORS,SRCCOPY)
                                    }
                                    crate::dine_surface::PixelFormat::Indexed8{palette}=>{
                                        let info=BitmapInfo256{header:header(8,256),colors:**palette};
                                        StretchDIBits(dc,x,y,w,h,0,0,fw,fh,
                                            surface.pixels.as_ptr().cast(),(&info as *const BitmapInfo256).cast(),DIB_RGB_COLORS,SRCCOPY)
                                    }
                                    crate::dine_surface::PixelFormat::Rgb565=>{
                                        let rgb=surface.to_rgb32();
                                        let info=BitmapInfo{header:header(32,0),colors:[0]};
                                        StretchDIBits(dc,x,y,w,h,0,0,fw,fh,
                                            rgb.as_ptr().cast(),&info,DIB_RGB_COLORS,SRCCOPY)
                                    }
                                }
                            };
                            stored.clear_dirty();
                            if !PAINT_REPORTED.swap(true,Ordering::AcqRel) {
                                debug_log(&format!("WM_PAINT first GDI result={drawn}; client={cw}x{ch}; scanout={fw}x{fh}"));
                            }
                        }
                        mb.record_present(present_start.elapsed());
                    });
                    EndPaint(hwnd,&paint);
                }
                0
            },
            WM_KEYDOWN|WM_SYSKEYDOWN|WM_KEYUP|WM_SYSKEYUP=>{
                let down=matches!(msg,WM_KEYDOWN|WM_SYSKEYDOWN);
                let extended=l&(1<<24)!=0;
                let booted=BOOTED_KEYBOARD.load(Ordering::Acquire);
                let paired=altgr_pair(hwnd,w as u16,extended,down);
                if ALTGR.with(|slot|{
                    let mut filter=slot.get();
                    let skip=filter.skip(w as u16,extended,down,paired,booted);
                    slot.set(filter);
                    skip
                }){return 0;}
                let (ctrl,alt)=translated_modifiers();
                if w!=VK_NUMLOCK as usize||!down{
                    send(Input::NumLock(GetKeyState(VK_NUMLOCK)&1!=0));
                }
                if w!=VK_CAPITAL as usize||!down{
                    send(Input::CapsLock(GetKeyState(VK_CAPITAL)&1!=0));
                }
                // TranslateMessage retains layout/AltGr/dead-key text. Physical
                // identity comes from lParam, never from a translated character.
                let sent=send(Input::Physical{vk:w as u16,scan:((l>>16)&0x7f)as u8,extended:l&(1<<24)!=0,
                    down,repeat:(l as u16).max(1),shift:held(VK_SHIFT),ctrl,alt});
                // Interactive keyboard messages belong to the guest, including
                // Alt+F4. Default processing would close the host window.
                // A passive display without an input consumer stays native.
                if !sent{DefWindowProcW(hwnd,msg,w,l)}else{0}
            },
            WM_MOUSEACTIVATE=>{
                // Click-to-focus belongs to the host, not to the guest.
                // Keep title-bar/resize and passive-window behavior native.
                let press=mouse_press_bit(((l as usize>>16)&0xffff)as u32);
                if l as u16==HTCLIENT&&press!=0&&INPUT.get().is_some_and(|s|
                    s.lock().is_ok_and(|g|g.is_some())){
                    suppress_mouse_buttons(press);
                    return MA_ACTIVATEANDEAT;
                }
                DefWindowProcW(hwnd,msg,w,l)
            },
            WM_SETFOCUS=>{
                send(Input::NumLock(GetKeyState(VK_NUMLOCK)&1!=0));
                send(Input::CapsLock(GetKeyState(VK_CAPITAL)&1!=0));
                DefWindowProcW(hwnd,msg,w,l)
            },
            WM_ACTIVATE=>{
                if (w&0xffff)==0{apply_clip(hwnd,false);}
                DefWindowProcW(hwnd,msg,w,l)
            },
            WM_ACTIVATEAPP=>{
                if w==0{apply_clip(hwnd,false);}
                DefWindowProcW(hwnd,msg,w,l)
            },
            WM_CANCELMODE|WM_NCLBUTTONDOWN=>{
                apply_clip(hwnd,false);
                DefWindowProcW(hwnd,msg,w,l)
            },
            WM_KILLFOCUS=>{
                ALTGR.with(|slot|slot.set(AltGrFilter::default()));
                apply_clip(hwnd,false);
                SUPPRESS_RAW_INPUT.store(false,Ordering::Release);
                send(Input::FocusLost);
                DefWindowProcW(hwnd,msg,w,l)
            },
            WM_ENTERSIZEMOVE=>{
                apply_clip(hwnd,false);
                SUPPRESS_RAW_INPUT.store(true,Ordering::Release);
                DefWindowProcW(hwnd,msg,w,l)
            },
            WM_EXITSIZEMOVE=>{
                SUPPRESS_RAW_INPUT.store(false,Ordering::Release);
                DefWindowProcW(hwnd,msg,w,l)
            },
            WM_MOVE|WM_SIZE=>{
                if POINTER_CAPTURED.load(Ordering::Acquire){apply_clip(hwnd,true);}
                DefWindowProcW(hwnd,msg,w,l)
            },
            WM_DEADCHAR|WM_SYSDEADCHAR=>{send(Input::DeadKey);0},
            WM_CHAR|WM_SYSCHAR=>{
                let Some(ch)=char::from_u32(w as u32) else {return 0;};
                let (ctrl,mut alt)=translated_modifiers();
                if msg==WM_SYSCHAR&&!ALTGR.with(|slot|slot.get().right_alt){alt=true;}
                // AltGr arrives as Ctrl+Alt with the character it typed.
                let altgr=ctrl&&alt&&!ch.is_control();
                let input=Input::Text{scan:((l>>16)&0x7f)as u8,extended:l&(1<<24)!=0,ch,shift:held(VK_SHIFT),ctrl:ctrl&&!altgr,alt:alt&&!altgr};
                let mut sent=false;
                for _ in 0..(l as u16).max(1){sent|=send(input);}
                if sent{0}else{DefWindowProcW(hwnd,msg,w,l)}
            },
            WM_INPUT=>{
                sync_pointer_capture(hwnd);
                let confined_and_free=CONFINE_WANTED.load(Ordering::Acquire)&&!POINTER_CAPTURED.load(Ordering::Acquire);
                let active_window=GetForegroundWindow()==hwnd&&GetFocus()==hwnd;
                if INPUT.get().is_some()&&active_window&&!SUPPRESS_RAW_INPUT.load(Ordering::Acquire)&&!HOST_MENU_ACTIVE.load(Ordering::Acquire)&&!confined_and_free{
                    let mut buf=[0u64;8];
                    let mut size=std::mem::size_of_val(&buf) as u32;
                    let header_size=std::mem::size_of::<RawInputHeader>() as u32;
                    let got=GetRawInputData(l as Handle,RID_INPUT,buf.as_mut_ptr().cast(),&mut size,header_size);
                    if got!=u32::MAX&&(size as usize)>=std::mem::size_of::<RawInputMouse>(){
                        let raw=&*(buf.as_ptr().cast::<RawInputMouse>());
                        if raw.header.kind==RIM_TYPEMOUSE{
                            if raw.mouse.flags&MOUSE_MOVE_ABSOLUTE==0{
                                RAW_RELATIVE.store(true,Ordering::Release);
                                if raw.mouse.last_x!=0||raw.mouse.last_y!=0{
                                    send(Input::MouseDelta{dx:raw.mouse.last_x,dy:raw.mouse.last_y,shift:held(VK_SHIFT)});
                                }
                            }else{
                                RAW_RELATIVE.store(false,Ordering::Release);
                            }
                        }
                    }
                }
                DefWindowProcW(hwnd,msg,w,l)
            },
            WM_MOUSEMOVE|WM_LBUTTONDOWN|WM_LBUTTONUP|WM_RBUTTONDOWN|WM_RBUTTONUP|WM_MBUTTONDOWN|WM_MBUTTONUP=>{
                sync_pointer_capture(hwnd);
                let mut shift=w&4!=0;
                let press_bit=mouse_press_bit(msg);
                let press=press_bit!=0;
                let physical=(w&1)as u16|((w>>1)&1)as u16*2|((w>>4)&1)as u16*4;
                if HOST_MENU_ACTIVE.load(Ordering::Acquire){
                    suppress_mouse_buttons(physical);
                    return 0;
                }
                if CONFINE_WANTED.load(Ordering::Acquire)&&!POINTER_CAPTURED.load(Ordering::Acquire){
                    match super::free_pointer(press,shift,GetCapture()==hwnd){
                        super::FreePointer::Host=>shift=true,
                        super::FreePointer::Recapture=>{
                            suppress_mouse_buttons(physical|press_bit);
                            SetFocus(hwnd);
                            apply_clip(hwnd,true);
                            return 0;
                        },
                        super::FreePointer::Ignore=>return 0,
                    }
                }
                let mut client=Rect::default();
                if GetClientRect(hwnd,&mut client)==0{return 0;}
                // The pointer relative to the picture, not to the borders around it.
                let (px,py,pw,ph)=frame_view(&client).unwrap_or((0,0,client.right,client.bottom));
                let x=i32::from(l as u16 as i16)-px;
                let y=i32::from((l>>16) as u16 as i16)-py;
                // An interactive console window maps the pointer itself.
                let buttons=MOUSE_GATE.with(|slot|{let mut gate=slot.get();let visible=gate.filter(physical,press_bit);slot.set(gate);visible});
                // Keep the pointer while a button is down, so a drag that
                // leaves the window still ends here.
                if INPUT.get().is_some(){
                    if press{SetCapture(hwnd);}
                    else if msg!=WM_MOUSEMOVE&&buttons==0{ReleaseCapture();}
                }
                if send(Input::Mouse{x,y,width:pw,height:ph,buttons,shift,raw_deltas:RAW_RELATIVE.load(Ordering::Acquire)}){return 0;}
                if pw>0 && ph>0 {
                    let max_x=i32::from(MOUSE_MAX_X.load(Ordering::Relaxed));
                    let max_y=i32::from(MOUSE_MAX_Y.load(Ordering::Relaxed));
                    let vx=((x.clamp(0,pw-1)*(max_x+1))/pw).clamp(0,max_x) as u16;
                    let vy=((y.clamp(0,ph-1)*(max_y+1))/ph).clamp(0,max_y) as u16;
                    let queue=MOUSE_EVENTS.get_or_init(||Mutex::new(VecDeque::new()));
                    if let Ok(mut guard)=queue.lock(){
                        if msg==WM_MOUSEMOVE && guard.back().is_some_and(|e|e.2==buttons) {
                            *guard.back_mut().unwrap()=(vx,vy,buttons);
                        } else {
                            if guard.len()>=64{guard.pop_front();}
                            guard.push_back((vx,vy,buttons));
                        }
                    }
                }
                0
            },
            WM_SETCURSOR=>{
                sync_pointer_capture(hwnd);
                if (l as usize&0xffff)==1 {
                    let hide=HIDE_POINTER.load(Ordering::Acquire)
                        &&(!CONFINE_WANTED.load(Ordering::Acquire)||POINTER_CAPTURED.load(Ordering::Acquire));
                    let cursor=if hide{ptr::null_mut()}else{LoadCursorW(ptr::null_mut(),32512)};
                    SetCursor(cursor);
                    1
                } else {
                    DefWindowProcW(hwnd,msg,w,l)
                }
            },
            WM_CLOSE=>{
                apply_clip(hwnd,false);
                send(Input::FocusLost);
                if DEFER_CLOSE.load(Ordering::Acquire)&&send(Input::CloseRequested){return 0;}
                DestroyWindow(hwnd);
                0
            },
            WM_DESTROY=>{
                HOST_MENU_ACTIVE.store(false,Ordering::Release);
                MOUSE_GATE.with(|slot|slot.set(super::MouseButtonGate::default()));
                debug_log("WM_DESTROY: VGA window closed");
                apply_clip(hwnd,false);
                CONFINE_WANTED.store(false,Ordering::Release);
                RAW_RELATIVE.store(false,Ordering::Release);
                SUPPRESS_RAW_INPUT.store(false,Ordering::Release);
                CLOSED.store(true,Ordering::Release);
                WINDOW.store(0,Ordering::Release);
                teardown_wgl(hwnd);
                PostQuitMessage(0);
                0
            },
            _=>DefWindowProcW(hwnd,msg,w,l),
        }
    }

    fn frame_size()->Option<(i32,i32)>{
        MAILBOX.get()?.dims()
    }

    // Only the window worker opts into physical pixels. A process embedding
    // the library keeps its DPI policy, including on older Windows versions.
    unsafe fn physical_pixels(){
        let user32:Vec<u16>="user32.dll\0".encode_utf16().collect();
        let proc=GetProcAddress(GetModuleHandleW(user32.as_ptr()),b"SetThreadDpiAwarenessContext\0".as_ptr());
        if !proc.is_null(){
            let set:unsafe extern "system" fn(isize)->isize=std::mem::transmute(proc);
            if set(-4)==0{set(-3);} // Per-monitor aware v2, then v1.
        }
    }

    unsafe fn follow_mode(hwnd:Handle,size:&mut AutoSize,setting:Option<&str>,opening:bool){
        let Some(frame)=frame_size() else{return};
        if (!opening&&size.frame==frame)||IsZoomed(hwnd)!=0||IsIconic(hwnd)!=0{return;}
        let (mut client,mut outer)=(Rect::default(),Rect::default());
        if GetClientRect(hwnd,&mut client)==0{return;}
        if !opening&&!size.changed(frame,(client.right,client.bottom)){return;}
        if GetWindowRect(hwnd,&mut outer)==0{return;}
        let dw=outer.right-outer.left-client.right;
        let dh=outer.bottom-outer.top-client.bottom;
        let mut info=MonitorInfo{size:std::mem::size_of::<MonitorInfo>() as u32,monitor:Rect::default(),work:Rect::default(),flags:0};
        if GetMonitorInfoW(MonitorFromWindow(hwnd,2),&mut info)==0{return;}
        let work=info.work;
        let next=AutoSize::new(frame,(work.right-work.left-dw,work.bottom-work.top-dh),setting);
        let (w,h)=(next.client.0+dw,next.client.1+dh);
        let x=outer.left.min(work.right-w).max(work.left);
        let y=outer.top.min(work.bottom-h).max(work.top);
        // Keep focus and stacking order. Never hold the framebuffer lock
        // across SetWindowPos, which can dispatch nested window messages.
        if SetWindowPos(hwnd,ptr::null_mut(),x,y,w,h,0x0004|0x0010)!=0{*size=next;}
    }

    fn run(ready:mpsc::Sender<isize>){
        debug_log("Win32 video worker entered");
        PAINT_REPORTED.store(false,Ordering::Release);
        unsafe{
            physical_pixels();
            let class:Vec<u16>="DineVgaFrame\0".encode_utf16().collect();
            let title=TITLE.get().and_then(|t|t.lock().ok().map(|t|t.clone()))
                .unwrap_or_else(||"Dine VGA (keyboard in terminal)".into());
            let title:Vec<u16>=title.encode_utf16().chain([0]).collect();
            let interactive=INPUT.get().is_some_and(|i|i.lock().is_ok_and(|i|i.is_some()));
            let instance=GetModuleHandleW(ptr::null());
            let descriptor=WndClass{
                style:CS_HREDRAW|CS_VREDRAW|CS_OWNDC,proc:Some(wndproc),class_extra:0,window_extra:0,
                instance,icon:ptr::null_mut(),cursor:LoadCursorW(ptr::null_mut(),32512),
                background:GetStockObject(BLACK_BRUSH),
                menu_name:ptr::null(),class_name:class.as_ptr(),
            };
            if RegisterClassW(&descriptor)==0{
                let error=GetLastError();
                if error!=ERROR_CLASS_ALREADY_EXISTS{
                    debug_log(&format!("RegisterClassW FAILED GetLastError={error}"));
                    eprintln!("Dine video: cannot register VGA window class ({error})");
                    let _=ready.send(0);
                    return;
                }
            }
            debug_log("RegisterClassW succeeded; calling CreateWindowExW (WS_EX_NOACTIVATE)");
            let ex_style=if interactive{0}else{WS_EX_NOACTIVATE};
            let frame=frame_size().unwrap_or((640,480));
            let mut decor=Rect::default();
            AdjustWindowRectEx(&mut decor,WS_OVERLAPPEDWINDOW,0,ex_style);
            let (decor_w,decor_h)=(decor.right-decor.left,decor.bottom-decor.top);
            let mut work=Rect{left:0,top:0,right:1024,bottom:768};
            SystemParametersInfoW(SPI_GETWORKAREA,0,(&mut work as *mut Rect).cast(),0);
            let setting=std::env::var("DINE_WINDOW_SCALE").ok();
            let room=(work.right-work.left-decor_w,work.bottom-work.top-decor_h);
            let mut size=AutoSize::new(frame,room,setting.as_deref());
            let (outer_w,outer_h)=(size.client.0+decor_w,size.client.1+decor_h);
            debug_log(&format!("frame {frame:?}: outer {outer_w}x{outer_h}"));
            let hwnd=CreateWindowExW(ex_style,class.as_ptr(),title.as_ptr(),
                WS_OVERLAPPEDWINDOW,CW_USEDEFAULT,CW_USEDEFAULT,outer_w,outer_h,
                ptr::null_mut(),ptr::null_mut(),instance,ptr::null_mut());
            if hwnd.is_null(){
                let error=GetLastError();
                debug_log(&format!("CreateWindowExW FAILED GetLastError={error}"));
                eprintln!("Dine video: cannot create VGA window ({error})");
                let _=ready.send(0);
                return;
            }
            debug_log(&format!("CreateWindowExW succeeded HWND={hwnd:p}"));
            match WglState::create(hwnd){
                Ok(wgl)=>{
                    let (ver,ren)=wgl.presenter.info();
                    debug_log(&format!("OpenGL (WGL) presenter active: {ver} / {ren}"));
                    WGL.with(|cell|*cell.borrow_mut()=Some(wgl));
                }
                Err(reason)=>{
                    debug_log(&format!("OpenGL (WGL) unavailable ({reason}); using GDI fallback"));
                }
            }
            CONFINE_WANTED.store(false,Ordering::Release);
            POINTER_CAPTURED.store(false,Ordering::Release);
            RAW_RELATIVE.store(false,Ordering::Release);
            SUPPRESS_RAW_INPUT.store(false,Ordering::Release);
            if interactive{
                // The actual monitor and DPI-specific borders are known now.
                follow_mode(hwnd,&mut size,setting.as_deref(),true);
                let device=RawInputDevice{usage_page:0x01,usage:0x02,flags:0,target:hwnd};
                let ok=RegisterRawInputDevices(&device,1,std::mem::size_of::<RawInputDevice>() as u32);
                debug_log(&format!("RegisterRawInputDevices mouse ok={ok}"));
            }
            CLOSED.store(false,Ordering::Release);
            WINDOW.store(hwnd as isize,Ordering::Release);
            let _=ready.send(hwnd as isize);
            let show=if interactive{SW_SHOWNORMAL}else{SW_SHOWNOACTIVATE};
            let previous_visible=ShowWindow(hwnd,show);
            // Windows replaces the first ShowWindow of a process with the
            // launcher's STARTUPINFO show mode. A launcher that hides the
            // console (PILdos.vbs: WshShell.Run with style 0) would hide
            // this window too, so show it again; only the first call is
            // replaced.
            if IsWindowVisible(hwnd)==0{ShowWindow(hwnd,show);}
            let hwnd_topmost=(-1isize) as Handle;
            let hwnd_notopmost=(-2isize) as Handle;
            let swp_flags=0x0001u32|0x0002u32|0x0010u32; // SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE
            SetWindowPos(hwnd,hwnd_topmost,0,0,0,0,swp_flags);
            SetWindowPos(hwnd,hwnd_notopmost,0,0,0,0,swp_flags);
            if interactive{
                // SetFocus only sets this thread's keyboard focus. The hidden
                // shortcut launcher can leave another process in the foreground,
                // so also request activation once when its interactive UI opens.
                let activated=SetForegroundWindow(hwnd);
                SetFocus(hwnd);
                debug_log(&format!("interactive startup foreground activation={activated}"));
            }
            let now_visible=IsWindowVisible(hwnd);
            let mut bounds=Rect::default();
            let rect_ok=GetWindowRect(hwnd,&mut bounds);
            debug_log(&format!("ShowWindow SW_SHOWNOACTIVATE: previous_visible={previous_visible} now_visible={now_visible} rect_ok={rect_ok} bounds=({},{},{},{})",
                bounds.left,bounds.top,bounds.right,bounds.bottom));
            InvalidateRect(hwnd,ptr::null(),0);
            CAPTURED_SYSTEM_KEYS.store(0,Ordering::Release);
            let hook=if interactive{
                let hook=SetWindowsHookExW(13,Some(system_key_hook),instance,0);
                if hook.is_null(){debug_log("Guest system-key capture unavailable");}
                hook
            }else{ptr::null_mut()};
            let mut msg=std::mem::MaybeUninit::<Msg>::uninit();
            loop{
                let received=GetMessageW(msg.as_mut_ptr(),ptr::null_mut(),0,0);
                if received<=0{break;}
                let message=msg.assume_init_ref();
                if interactive&&message.hwnd==hwnd&&message.message==WM_PAINT{
                    follow_mode(hwnd,&mut size,setting.as_deref(),false);
                }
                TranslateMessage(message);
                DispatchMessageW(message);
            }
            if !hook.is_null(){UnhookWindowsHookEx(hook);}
            if let Some(old)=ACTIVE_FRAME.with(|cell|cell.borrow_mut().take()){
                mailbox().recycle_frame(old);
            }
            teardown_wgl(ptr::null_mut());
            GUEST_SYSTEM_KEYS.store(false,Ordering::Release);
            CAPTURED_SYSTEM_KEYS.store(0,Ordering::Release);
            WINDOW.store(0,Ordering::Release);
        }
    }

    /// Presentation thread is independent of the DOS interpreter. Guest
    /// input remains in the native terminal; closing the window does not
    /// synthesize a DOS key or terminate the DOS process.
    pub(crate) struct Window{
        worker:Option<thread::JoinHandle<()>>,
        ready:Option<mpsc::Receiver<isize>>,
        last_had_frame:Option<bool>,
        interactive:bool,
    }
    impl Window{
        pub(crate) fn new()->Self{Self{worker:None,ready:None,last_had_frame:None,interactive:false}}
        /// Use raw physical modifiers when a booted guest owns the layout.
        pub(crate) fn booted_keyboard(booted:bool){
            BOOTED_KEYBOARD.store(booted,Ordering::Release);
        }
        /// A window that takes keyboard and mouse input and sends it to
        /// `input`. One per process, as the frame is.
        pub(crate) fn interactive(title:&str,input:mpsc::Sender<Input>)->Self{
            DEFER_CLOSE.store(false,Ordering::Release);
            if let Ok(mut slot)=INPUT.get_or_init(||Mutex::new(None)).lock(){*slot=Some(input);}
            if let Ok(mut slot)=TITLE.get_or_init(||Mutex::new(String::new())).lock(){*slot=title.into();}
            let mut window=Self::new();
            window.interactive=true;
            window
        }
        pub(crate) fn defer_close(&self,defer:bool){
            DEFER_CLOSE.store(defer,Ordering::Release);
        }
        pub(crate) fn close_now(&self){
            DEFER_CLOSE.store(false,Ordering::Release);
            let hwnd=WINDOW.load(Ordering::Acquire);
            if hwnd!=0{unsafe{PostMessageW(hwnd as Handle,WM_CLOSE,0,0);}}
        }
        fn dismiss(&mut self){
            DEFER_CLOSE.store(false,Ordering::Release);
            if let Some(worker)=self.worker.take(){
                let hwnd=self.ready.take().and_then(|rx|rx.recv().ok()).unwrap_or(0);
                if hwnd!=0 && WINDOW.load(Ordering::Acquire)==hwnd {
                    unsafe{PostMessageW(hwnd as Handle,WM_CLOSE,0,0);}
                }
                if worker.join().is_err(){
                    eprintln!("Dine video: the VGA window worker panicked");
                }
            }
            self.ready=None;
            self.last_had_frame=None;
            CLOSED.store(false,Ordering::Release);
        }
        pub(crate) fn no_frame(&mut self) {
            if !self.interactive && self.worker.is_some() {
                self.dismiss();
            }
            if self.last_had_frame!=Some(false) {
                debug_log("scanout absent: text mode or unsupported graphics BDA mode");
                self.last_had_frame=Some(false);
            }
        }
        pub(crate) fn reset_closed(&mut self){
            if !self.interactive && self.closed() {
                self.dismiss();
            }
        }
        pub(crate) fn closed(&self)->bool{self.worker.is_some()&&CLOSED.load(Ordering::Acquire)}
        pub(crate) fn set_mouse_state(&self,max_x:u16,max_y:u16,visible:bool){
            MOUSE_MAX_X.store(max_x,Ordering::Relaxed);
            MOUSE_MAX_Y.store(max_y,Ordering::Relaxed);
            HIDE_POINTER.store(visible,Ordering::Release);
        }
        /// Hide the host pointer over the client area, or show the arrow
        /// again. Takes effect at the pointer's next move over the window.
        pub(crate) fn hide_pointer(&self,hidden:bool){HIDE_POINTER.store(hidden,Ordering::Release);}
        /// Confine the host pointer to the client area when a booted guest uses
        /// a relative mouse (PS/2 or serial), so moves and clicks stay inside
        /// the window until the host menu opens or the window loses focus.
        /// Enable shell-key capture only during a booted PC session.
        pub(crate) fn guest_system_keys(&self,enabled:bool){
            GUEST_SYSTEM_KEYS.store(enabled,Ordering::Release);
        }
        pub(crate) fn confine_pointer(&self,confined:bool){
            let previous=CONFINE_WANTED.swap(confined,Ordering::AcqRel);
            if previous==confined{return;}
            let hwnd=WINDOW.load(Ordering::Acquire);
            if hwnd!=0{unsafe{PostMessageW(hwnd as Handle,WM_CONFINE_POINTER,usize::from(confined),0);}}
        }
        /// Display a host popup on the UI thread; IDs belong to the caller.
        pub(crate) fn set_scaling(&self,free:bool){
            super::set_free_scaling(free);
            let hwnd=WINDOW.load(Ordering::Acquire);
            if hwnd!=0{unsafe{InvalidateRect(hwnd as Handle,ptr::null(),0);}}
        }
        pub(crate) fn popup(&self,groups:MenuGroups){
            if let Ok(mut slot)=HOST_MENU.get_or_init(||Mutex::new(Vec::new())).lock(){*slot=groups;}
            let hwnd=WINDOW.load(Ordering::Acquire);
            if hwnd==0{send(Input::Menu{id:0});return;}
            unsafe{PostMessageW(hwnd as Handle,WM_HOST_MENU,0,0);}
        }
        pub(crate) fn title(&self,text:&str){
            if let Ok(mut slot)=TITLE.get_or_init(||Mutex::new(String::new())).lock(){*slot=text.into();}
            let hwnd=WINDOW.load(Ordering::Acquire);
            if hwnd!=0{unsafe{apply_title(hwnd as Handle);}}
        }
        pub(crate) fn drain_mouse_events(&self)->Vec<(u16,u16,u16)>{
            let Some(queue)=MOUSE_EVENTS.get() else {return Vec::new();};
            queue.lock().map_or_else(|_|Vec::new(),|mut guard|guard.drain(..).collect())
        }
        fn store_and_show(&mut self,stored:MailboxFrame){
            mailbox().submit(stored);
            if self.worker.is_none(){
                debug_log("spawning Win32 video worker");
                let(tx,rx)=mpsc::channel();
                match thread::Builder::new().name("dine-vga".into()).spawn(move||run(tx)){
                    Ok(worker)=>{self.worker=Some(worker);self.ready=Some(rx);debug_log("Win32 worker spawn succeeded");},
                    Err(e)=>{debug_log(&format!("Win32 worker spawn FAILED: {e}"));eprintln!("Dine video: cannot start display thread: {e}");},
                }
            }
            let hwnd=WINDOW.load(Ordering::Acquire);
            if hwnd!=0{
                unsafe{InvalidateRect(hwnd as Handle,ptr::null(),0);}
            }
        }
        pub(crate) fn take_surface_buffer(&self,key:SurfaceKey,dirty:DirtyRegion,total_bytes:usize,force_full:bool)->RecycledSurfaceBuffer{
            mailbox().take_surface_buffer(key,dirty,total_bytes,force_full)
        }
        pub(crate) fn take_rgb_buffer(&self)->Vec<u32>{
            mailbox().take_rgb_buffer()
        }
        pub(crate) fn take_present_stats(&self)->PresentSnapshot{
            mailbox().take_stats()
        }
        pub(crate) fn present(&mut self,frame:Frame){
            if self.last_had_frame!=Some(true) {
                debug_log(&format!("scanout ready: {}x{} RGB pixels",frame.width,frame.height));
                self.last_had_frame=Some(true);
            }
            self.store_and_show(MailboxFrame::Rgb32{width:frame.width,height:frame.height,pixels:frame.pixels,dirty:true});
        }
        pub(crate) fn present_surface_keyed(&mut self,surface:crate::dine_surface::Surface,key:Option<SurfaceKey>){
            if self.last_had_frame!=Some(true) {
                debug_log(&format!("scanout ready: {}x{} native surface (fmt={})",surface.width,surface.height,surface.format.tag()));
                self.last_had_frame=Some(true);
            }
            self.store_and_show(MailboxFrame::Surface{surface,key,seq:0});
        }
        #[allow(dead_code)]
        pub(crate) fn present_surface(&mut self,surface:crate::dine_surface::Surface){
            self.present_surface_keyed(surface,None);
        }
    }

    // A host may unload dine.dll immediately after dine_run returns.
    // The window thread MUST be stopped and joined before that happens,
    // otherwise its Win32 callback could execute unmapped DLL code.
    impl Drop for Window {
        fn drop(&mut self){
            debug_log("Win32 video owner dropped; closing worker if present");
            self.dismiss();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn free_and_integer_scaling_geometry(){
        assert_eq!(super::scaled_view(1000,700,640,480,true),(33,0,933,700));
        assert_eq!(super::scaled_view(1000,700,640,480,false),(180,110,640,480));
        assert_eq!(super::scaled_view(320,300,640,480,false),(0,30,320,240));
        assert_eq!(super::scaled_view(320,300,640,480,true),(0,30,320,240));
        assert_eq!(super::scaled_view(1280,960,640,480,true),(0,0,1280,960));
    }
    use super::{border_rects,view};

    #[test]
    fn altgr_filter_suppresses_only_paired_modifiers_and_balances_releases(){
        use super::AltGrFilter;
        for ctrl_first in [true,false]{
            let mut f=AltGrFilter::default();
            assert!(f.skip(0x11,false,true,true,false));
            assert!(f.skip(0x12,true,true,false,false));
            assert!(f.fake_ctrl&&f.right_alt);
            // The translated symbol's physical key must still be delivered.
            assert!(!f.skip(0xbb,false,true,false,false));
            if ctrl_first{
                assert!(f.skip(0x11,false,false,false,false));
                assert!(f.skip(0x12,true,false,false,false));
            }else{
                assert!(f.skip(0x12,true,false,false,false));
                assert!(f.skip(0x11,false,false,false,false));
            }
            assert!(!f.fake_ctrl&&!f.right_alt);
            // Genuine Ctrl+Alt and unpaired right Alt stay visible.
            for (vk,extended) in [(0x11,false),(0x12,false),(0x12,true),(0x11,true)]{
                assert!(!f.skip(vk,extended,true,false,false));
                assert!(!f.skip(vk,extended,false,false,false));
            }
        }
    }

    #[test]
    fn altgr_filter_booted_drops_fake_left_ctrl_and_keeps_right_alt(){
        use super::AltGrFilter;
        let mut f=AltGrFilter::default();
        assert!(f.skip(0x11,false,true,true,true));
        assert!(!f.skip(0x12,true,true,false,true));
        assert!(f.skip(0x11,false,true,false,true)); // repeat fake LCtrl
        assert!(!f.skip(0x38,false,true,false,true)); // e.g. '8' -> '['
        assert!(f.skip(0x11,false,false,false,true));
        assert!(!f.skip(0x12,true,false,false,true));
        assert!(!f.fake_ctrl&&!f.right_alt);
        // Genuine unpaired Left Ctrl and Right Alt both reach the guest.
        assert!(!f.skip(0x11,false,true,false,true));
        assert!(!f.skip(0x12,true,true,false,true));
        assert!(!f.skip(0x12,true,false,false,true));
        assert!(!f.skip(0x11,false,false,false,true));
    }

    #[test]
    fn altgr_filter_never_swallows_release_after_unsuppressed_ctrl_down(){
        use super::AltGrFilter;
        for booted in [true,false]{
            let mut f=AltGrFilter::default();
            // Unsuppressed LCtrl down (e.g. pair hidden behind queued WM_CHAR/WM_KEYUP).
            assert!(!f.skip(0x11,false,true,false,booted));
            assert!(f.real_ctrl&&!f.fake_ctrl);
            // Subsequent paired AltGr repeat must not flip fake_ctrl on.
            assert!(!f.skip(0x11,false,true,true,booted));
            assert!(f.real_ctrl&&!f.fake_ctrl);
            // The matching LCtrl release must reach the guest.
            assert!(!f.skip(0x11,false,false,false,booted));
            assert!(!f.real_ctrl&&!f.fake_ctrl);
            // Subsequent clean paired AltGr press/release is still filtered normally.
            assert!(f.skip(0x11,false,true,true,booted));
            assert!(f.fake_ctrl&&!f.real_ctrl);
            assert!(f.skip(0x11,false,false,false,booted));
            assert!(!f.fake_ctrl&&!f.real_ctrl);
        }
    }

    #[test]
    fn guest_system_key_capture_preserves_host_escape_and_key_ownership(){
        use super::{capture_system_key as capture,system_key_bit as bit};
        for vk in [0x09,0x1b]{
            assert!(capture(vk,true,true,false,true,0));
            assert!(!capture(vk,true,false,true,true,0)); // Ctrl+Esc/Tab
            assert!(!capture(vk,true,true,true,true,0)); // Ctrl+Alt
            assert!(!capture(vk,true,true,false,false,0)); // host focus
            assert!(capture(vk,false,false,false,false,bit(vk))); // release after focus/Alt loss
            assert!(!capture(vk,false,true,false,true,0)); // host-owned release
        }
        for vk in [0x5b,0x5c]{
            assert!(capture(vk,true,false,false,true,0));
            assert!(capture(vk,false,false,false,false,bit(vk)));
            assert!(!capture(vk,true,false,false,false,0));
        }
        assert!(!capture(0x2e,true,true,true,true,0)); // Ctrl+Alt+Del
        assert!(!capture(0x73,true,true,false,true,0)); // Alt+F4 normal path
    }

    #[test]
    fn host_activation_and_recapture_buttons_do_not_leak_in_motion(){
        use super::MouseButtonGate;
        for button in [1,2,4]{
            let mut gate=MouseButtonGate::default();
            gate.suppress(button);
            assert_eq!(gate.filter(button,0),0); // motion while host press held
            assert_eq!(gate.filter(button,0),0);
            let other=if button==1{2}else{1};
            assert_eq!(gate.filter(button|other,other),other);
            assert_eq!(gate.filter(other,0),other); // host button released
            assert_eq!(gate.filter(0,0),0);
            assert_eq!(gate.filter(button,button),button); // intentional click
            assert_eq!(gate.filter(0,0),0);
            gate.suppress(button);
            // The release may have happened outside the client window.
            assert_eq!(gate.filter(button,button),button);
        }
    }

    #[test]
    fn clip_within_client_rejects_unclipped_desktop_and_accepts_clamped_window(){
        use super::{clip_within_client,point_in_rect};
        let client=(100,80,900,680);
        assert!(clip_within_client(client,client));
        assert!(clip_within_client((100,80,800,600),client));
        assert!(!clip_within_client((0,0,1920,1080),client));
        assert!(!clip_within_client((100,80,100,680),client));
        assert!(!clip_within_client((100,80,900,80),client));
        assert!(!clip_within_client((900,680,100,80),client));
        assert!(point_in_rect((100,80),client));
        assert!(point_in_rect((899,679),client));
        assert!(!point_in_rect((900,679),client));
        assert!(!point_in_rect((899,680),client));
        assert!(!point_in_rect((99,80),client));
    }

    #[test]
    fn released_pointer_keeps_shift_drag_until_button_up(){
        use super::{free_pointer,FreePointer::*};
        assert_eq!(free_pointer(false,false,false),Ignore);
        assert_eq!(free_pointer(true,true,false),Host);
        assert_eq!(free_pointer(false,true,true),Host);
        assert_eq!(free_pointer(false,false,true),Host);
        assert_eq!(free_pointer(false,true,false),Ignore);
        assert_eq!(free_pointer(true,false,false),Recapture);
    }

    #[test]
    fn border_rects_cover_margins_without_overlapping_the_picture(){
        // Exact fill: no borders.
        let (vx,vy,vw,vh)=view(1440,800,720,400);
        assert!(border_rects(1440,800,vx,vy,vw,vh).is_empty());

        // A whole-pixel 640x480 image leaves four borders in a 1440x800 client.
        let (vx,vy,vw,vh)=view(1440,800,640,480);
        let rects=border_rects(1440,800,vx,vy,vw,vh);
        assert_eq!(rects.len(),4);
        let area:i64=rects.iter().map(|&(_,_,w,h)|i64::from(w)*i64::from(h)).sum::<i64>()+i64::from(vw)*i64::from(vh);
        assert_eq!(area,1440*800);

        // Centered smaller picture: all four borders, exact total area.
        let rects=border_rects(1440,800,100,80,640,400);
        assert_eq!(rects,vec![(0,0,1440,80),(0,480,1440,320),(0,80,100,400),(740,80,700,400)]);
    }

    #[test]
    fn merge_surface_dirty_merges_matching_and_upgrades_mismatched(){
        use crate::dine_surface::DirtyRegion::{Full,None,Rows};
        assert_eq!(
            super::merge_surface_dirty((640,480,2560,1,Rows{first:10,count:4}),(640,480,2560,1,Rows{first:20,count:2})),
            Rows{first:10,count:12}
        );
        assert_eq!(
            super::merge_surface_dirty((640,480,2560,1,Rows{first:10,count:4}),(640,480,2560,1,None)),
            Rows{first:10,count:4}
        );
        assert_eq!(
            super::merge_surface_dirty((640,480,2560,1,Rows{first:10,count:4}),(800,600,3200,1,Rows{first:0,count:1})),
            Full
        );
        assert_eq!(
            super::merge_surface_dirty((640,480,2560,1,None),(640,480,2560,2,Rows{first:5,count:1})),
            Full
        );
    }
}
