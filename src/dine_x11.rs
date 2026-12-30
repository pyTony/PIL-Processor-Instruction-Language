//! X11 window for Dine on Linux and Termux:X11, the counterpart of the Win32
//! window in `dine_window`. It takes the same `Frame` pictures and sends the
//! same `Input` events, so `--dos-console --window` runs the same console loop
//! for a DOS program and for a booted Linux (text screen, VGA graphics modes,
//! keyboard edges with scan codes, mouse). Built with `--features x11`; a
//! pure Rust X11 client (x11rb), no libX11.
//!
//! One thread reads X events and sends `Input` (keys through
//! `dine_x11_keys`), and a dedicated presenter thread renders frames from a
//! non-blocking mailbox (`FrameMailbox`) so the CPU emulation thread never
//! stalls on OpenGL swaps or software X11 blits.
use crate::dine_gl::{parse_video_backend, GlPresenter, VideoBackend};
use crate::dine_surface::{DirtyRegion, FrameMailbox, MailboxFrame, PresentSnapshot, RecycledSurfaceBuffer, Surface, SurfaceKey};
use crate::dine_window::{border_rects, AutoSize, current_view as view, free_scaling, Frame, Input, MenuGroups};
use crate::dine_x11_keys::{self as keys,Keymap};
use crate::dine_x11_menu::{Action as MenuAction,PopupMenu,Rect};
use std::ffi::{c_char, c_int, c_ulong, c_void, CString};
use std::io::Write as _;
use std::ptr;
use std::sync::atomic::{AtomicBool,Ordering};
use std::sync::{mpsc,Arc,Mutex};
use std::thread;
use std::time::{Duration,Instant};
use x11rb::connection::{Connection,RequestConnection};
use x11rb::protocol::xkb::{self,ConnectionExt as _};
use x11rb::protocol::xproto::{self as x,ConnectionExt as _};
use x11rb::protocol::Event as XEvent;
use x11rb::rust_connection::{DefaultStream,RustConnection};
use x11rb::wrapper::ConnectionExt as _;
use x11rb::CURRENT_TIME;

fn debug_log(message: &str) {
    let Some(path) = std::env::var_os("DINE_VIDEO_LOG") else { return; };
    if path.is_empty() { return; }
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let line = format!("{ms} pid={} {message}\n", std::process::id());
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(std::path::Path::new(&path))
        .and_then(|mut f| f.write_all(line.as_bytes()));
}

/// Optional dynamic GLX loader (zero new crates, zero link-time libX11/libGL deps).
mod glx {
    use super::*;

    const RTLD_LAZY: c_int = 1;
    const RTLD_LOCAL: c_int = 0;

    const GLX_RGBA: c_int = 4;
    const GLX_DOUBLEBUFFER: c_int = 5;
    const GLX_RED_SIZE: c_int = 8;
    const GLX_GREEN_SIZE: c_int = 9;
    const GLX_BLUE_SIZE: c_int = 10;

    #[cfg_attr(any(target_os = "linux", target_os = "android"), link(name = "dl"))]
    extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    pub(super) struct XVisualInfo {
        pub(super) visual: *mut c_void,
        pub(super) visualid: c_ulong,
        pub(super) screen: c_int,
        pub(super) depth: c_int,
        pub(super) class: c_int,
        pub(super) red_mask: c_ulong,
        pub(super) green_mask: c_ulong,
        pub(super) blue_mask: c_ulong,
        pub(super) colormap_size: c_int,
        pub(super) bits_per_rgb: c_int,
    }

    type FnXOpenDisplay = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type FnXCloseDisplay = unsafe extern "C" fn(*mut c_void) -> c_int;
    type FnXFree = unsafe extern "C" fn(*mut c_void) -> c_int;
    type FnXSync = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
    type FnGlxChooseVisual = unsafe extern "C" fn(*mut c_void, c_int, *const c_int) -> *mut XVisualInfo;
    type FnGlxCreateContext = unsafe extern "C" fn(*mut c_void, *mut XVisualInfo, *mut c_void, c_int) -> *mut c_void;
    type FnGlxDestroyContext = unsafe extern "C" fn(*mut c_void, *mut c_void);
    type FnGlxMakeCurrent = unsafe extern "C" fn(*mut c_void, c_ulong, *mut c_void) -> c_int;
    type FnGlxSwapBuffers = unsafe extern "C" fn(*mut c_void, c_ulong);
    type FnGlxGetProcAddress = unsafe extern "C" fn(*const u8) -> *mut c_void;

    unsafe fn sym<T: Copy>(lib: *mut c_void, name: &str) -> Option<T> {
        let cname = CString::new(name).ok()?;
        let ptr = dlsym(lib, cname.as_ptr());
        if ptr.is_null() {
            return None;
        }
        Some(std::mem::transmute_copy::<*mut c_void, T>(&ptr))
    }

    pub(super) struct Probe {
        libx11: *mut c_void,
        libgl: *mut c_void,
        dpy: *mut c_void,
        vis: *mut XVisualInfo,
        x_close_display: FnXCloseDisplay,
        x_free: FnXFree,
        x_sync: FnXSync,
        glx_create_context: FnGlxCreateContext,
        glx_destroy_context: FnGlxDestroyContext,
        glx_make_current: FnGlxMakeCurrent,
        glx_swap_buffers: FnGlxSwapBuffers,
        glx_get_proc_address: FnGlxGetProcAddress,
        pub(super) visualid: u32,
        pub(super) depth: u8,
    }

    impl Probe {
        pub(super) fn visual_info(
            screen: &x::Screen,
            screen_number: usize,
        ) -> Result<Self, String> {
            let setting = std::env::var("DINE_VIDEO_BACKEND").ok();
            if parse_video_backend(setting.as_deref()) == VideoBackend::Gdi {
                return Err("disabled by DINE_VIDEO_BACKEND=gdi".into());
            }
            unsafe {
                let libx11 = dlopen(c"libX11.so.6".as_ptr(), RTLD_LAZY | RTLD_LOCAL);
                if libx11.is_null() {
                    return Err("libX11.so.6 unavailable".into());
                }
                let libgl = dlopen(c"libGL.so.1".as_ptr(), RTLD_LAZY | RTLD_LOCAL);
                if libgl.is_null() {
                    let _ = dlclose(libx11);
                    return Err("libGL.so.1 unavailable".into());
                }
                let cleanup = || {
                    let _ = dlclose(libgl);
                    let _ = dlclose(libx11);
                };
                let (Some(x_open_display), Some(x_close_display), Some(x_free), Some(x_sync)) = (
                    sym::<FnXOpenDisplay>(libx11, "XOpenDisplay"),
                    sym::<FnXCloseDisplay>(libx11, "XCloseDisplay"),
                    sym::<FnXFree>(libx11, "XFree"),
                    sym::<FnXSync>(libx11, "XSync"),
                ) else {
                    cleanup();
                    return Err("missing required libX11 symbols".into());
                };
                let (
                    Some(glx_choose_visual),
                    Some(glx_create_context),
                    Some(glx_destroy_context),
                    Some(glx_make_current),
                    Some(glx_swap_buffers),
                    Some(glx_get_proc_address),
                ) = (
                    sym::<FnGlxChooseVisual>(libgl, "glXChooseVisual"),
                    sym::<FnGlxCreateContext>(libgl, "glXCreateContext"),
                    sym::<FnGlxDestroyContext>(libgl, "glXDestroyContext"),
                    sym::<FnGlxMakeCurrent>(libgl, "glXMakeCurrent"),
                    sym::<FnGlxSwapBuffers>(libgl, "glXSwapBuffers"),
                    sym::<FnGlxGetProcAddress>(libgl, "glXGetProcAddressARB")
                        .or_else(|| sym::<FnGlxGetProcAddress>(libgl, "glXGetProcAddress")),
                ) else {
                    cleanup();
                    return Err("missing required GLX symbols".into());
                };
                let disp_name = std::env::var("DISPLAY")
                    .ok()
                    .filter(|d| !d.is_empty())
                    .unwrap_or_else(|| ":0".into());
                let cdisp = CString::new(disp_name).map_err(|_| {
                    cleanup();
                    "DISPLAY contains NUL".to_string()
                })?;
                let dpy = x_open_display(cdisp.as_ptr());
                if dpy.is_null() {
                    cleanup();
                    return Err("XOpenDisplay returned null".into());
                }
                let attrs: [c_int; 9] = [
                    GLX_RGBA,
                    GLX_DOUBLEBUFFER,
                    GLX_RED_SIZE, 8,
                    GLX_GREEN_SIZE, 8,
                    GLX_BLUE_SIZE, 8,
                    0,
                ];
                let vis = glx_choose_visual(dpy, screen_number as c_int, attrs.as_ptr());
                if vis.is_null() {
                    let _ = x_close_display(dpy);
                    cleanup();
                    return Err("glXChooseVisual returned null".into());
                }
                let info = *vis;
                let visualid = info.visualid as u32;
                let depth = info.depth as u8;
                let valid = (depth == 24 || depth == 32)
                    && screen
                        .allowed_depths
                        .iter()
                        .filter(|d| d.depth == depth)
                        .flat_map(|d| d.visuals.iter())
                        .any(|v| v.visual_id == visualid && v.red_mask != 0);
                if !valid {
                    let _ = x_free(vis.cast());
                    let _ = x_close_display(dpy);
                    cleanup();
                    return Err(format!("GLX visual {visualid:#x} (depth {depth}) is not 24/32-bit TrueColor"));
                }
                Ok(Self {
                    libx11,
                    libgl,
                    dpy,
                    vis,
                    x_close_display,
                    x_free,
                    x_sync,
                    glx_create_context,
                    glx_destroy_context,
                    glx_make_current,
                    glx_swap_buffers,
                    glx_get_proc_address,
                    visualid,
                    depth,
                })
            }
        }
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            unsafe {
                if !self.vis.is_null() {
                    let _ = (self.x_free)(self.vis.cast());
                    self.vis = ptr::null_mut();
                }
                if !self.dpy.is_null() {
                    let _ = (self.x_close_display)(self.dpy);
                    self.dpy = ptr::null_mut();
                }
                if !self.libgl.is_null() {
                    let _ = dlclose(self.libgl);
                    self.libgl = ptr::null_mut();
                }
                if !self.libx11.is_null() {
                    let _ = dlclose(self.libx11);
                    self.libx11 = ptr::null_mut();
                }
            }
        }
    }

    pub(super) struct GlxState {
        libx11: *mut c_void,
        libgl: *mut c_void,
        dpy: *mut c_void,
        ctx: *mut c_void,
        win: c_ulong,
        x_close_display: FnXCloseDisplay,
        x_sync: FnXSync,
        glx_destroy_context: FnGlxDestroyContext,
        glx_make_current: FnGlxMakeCurrent,
        glx_swap_buffers: FnGlxSwapBuffers,
        presenter: GlPresenter,
        bound: bool,
    }

    // Safety: created unbound on the opening thread, then moved exclusively to
    // the dedicated X11 presenter thread which binds, uses, and drops it.
    unsafe impl Send for GlxState {}

    impl GlxState {
        pub(super) fn create(mut probe: Probe, win: x::Window) -> Result<Self, String> {
            unsafe {
                let ctx = (probe.glx_create_context)(probe.dpy, probe.vis, ptr::null_mut(), 1);
                let _ = (probe.x_free)(probe.vis.cast());
                probe.vis = ptr::null_mut();
                if ctx.is_null() {
                    return Err("glXCreateContext returned null".into());
                }
                let xwin = c_ulong::from(win);
                if (probe.glx_make_current)(probe.dpy, xwin, ctx) == 0 {
                    (probe.glx_destroy_context)(probe.dpy, ctx);
                    return Err("glXMakeCurrent failed".into());
                }
                // Best-effort disable vsync so host presentation does not stall emulation.
                let ext = (probe.glx_get_proc_address)(b"glXSwapIntervalEXT\0".as_ptr());
                if !ext.is_null() {
                    let f: unsafe extern "C" fn(*mut c_void, c_ulong, c_int) = std::mem::transmute(ext);
                    f(probe.dpy, xwin, 0);
                } else {
                    let mesa = (probe.glx_get_proc_address)(b"glXSwapIntervalMESA\0".as_ptr());
                    if !mesa.is_null() {
                        let f: unsafe extern "C" fn(c_int) -> c_int = std::mem::transmute(mesa);
                        let _ = f(0);
                    } else {
                        let sgi = (probe.glx_get_proc_address)(b"glXSwapIntervalSGI\0".as_ptr());
                        if !sgi.is_null() {
                            let f: unsafe extern "C" fn(c_int) -> c_int = std::mem::transmute(sgi);
                            let _ = f(0);
                        }
                    }
                }
                let libgl = probe.libgl;
                let get_proc = probe.glx_get_proc_address;
                let presenter = match GlPresenter::new(|name| {
                    let Ok(cname) = CString::new(name) else { return ptr::null(); };
                    let p = get_proc(cname.as_ptr().cast::<u8>());
                    if !p.is_null() {
                        return p;
                    }
                    dlsym(libgl, cname.as_ptr())
                }) {
                    Ok(p) => p,
                    Err(err) => {
                        let _ = (probe.glx_make_current)(probe.dpy, 0, ptr::null_mut());
                        (probe.glx_destroy_context)(probe.dpy, ctx);
                        return Err(err);
                    }
                };
                let _ = (probe.glx_make_current)(probe.dpy, 0, ptr::null_mut());
                let (version, renderer) = presenter.info();
                debug_log(&format!("GLX initialized: {version} / {renderer}"));
                let state = Self {
                    libx11: probe.libx11,
                    libgl: probe.libgl,
                    dpy: probe.dpy,
                    ctx,
                    win: xwin,
                    x_close_display: probe.x_close_display,
                    x_sync: probe.x_sync,
                    glx_destroy_context: probe.glx_destroy_context,
                    glx_make_current: probe.glx_make_current,
                    glx_swap_buffers: probe.glx_swap_buffers,
                    presenter,
                    bound: false,
                };
                // Transfer ownership out of Probe so its Drop does not close handles.
                probe.dpy = ptr::null_mut();
                probe.libgl = ptr::null_mut();
                probe.libx11 = ptr::null_mut();
                Ok(state)
            }
        }

        pub(super) fn present(
            &mut self,
            stored: &mut MailboxFrame,
            cw: i32,
            ch: i32,
            vx: i32,
            vy: i32,
            vw: i32,
            vh: i32,
            free: bool,
        ) -> bool {
            unsafe {
                if !self.bound {
                    if (self.glx_make_current)(self.dpy, self.win, self.ctx) == 0 {
                        return false;
                    }
                    self.bound = true;
                }
                let ok = match stored {
                    MailboxFrame::Rgb32 { width, height, pixels, dirty } => {
                        self.presenter.present_rgb32(
                            *width, *height, pixels, *dirty,
                            cw, ch, vx, vy, vw, vh, free,
                        )
                    }
                    MailboxFrame::Surface { surface, .. } => {
                        self.presenter.present_surface(surface, cw, ch, vx, vy, vw, vh, free)
                    }
                };
                if ok {
                    (self.glx_swap_buffers)(self.dpy, self.win);
                    stored.clear_dirty();
                }
                ok
            }
        }

        pub(super) fn sync(&self) {
            unsafe {
                let _ = (self.x_sync)(self.dpy, 0);
            }
        }
    }

    impl Drop for GlxState {
        fn drop(&mut self) {
            unsafe {
                if self.bound || (self.glx_make_current)(self.dpy, self.win, self.ctx) != 0 {
                    self.presenter.destroy();
                    let _ = (self.glx_make_current)(self.dpy, 0, ptr::null_mut());
                    self.bound = false;
                }
                (self.glx_destroy_context)(self.dpy, self.ctx);
                let _ = (self.x_close_display)(self.dpy);
                let _ = dlclose(self.libgl);
                let _ = dlclose(self.libx11);
            }
        }
    }
}

/// The display's number and screen from `DISPLAY` (":0", ":1.0"), `:0` when
/// it is not set: Termux:X11 is display 0.
fn display_number()->(String,usize){
    let name=std::env::var("DISPLAY").ok().filter(|d|!d.is_empty()).unwrap_or_else(||":0".into());
    let tail=name.rsplit(':').next().unwrap_or("0");
    let mut parts=tail.split('.');
    let number=parts.next().unwrap_or("0").to_string();
    let screen=parts.next().and_then(|s|s.parse().ok()).unwrap_or(0);
    (number,screen)
}

/// Connect to the X server. Termux has no /tmp: its X server's socket is in
/// `$TMPDIR` (or `$PREFIX/tmp`), which a stock X11 client does not look in.
fn connect()->Result<(RustConnection,usize),String>{
    let first=match RustConnection::connect(None){Ok(c)=>return Ok(c),Err(e)=>e.to_string()};
    let (number,screen)=display_number();
    let mut dirs=Vec::new();
    for var in ["TMPDIR","XDG_RUNTIME_DIR"]{if let Ok(d)=std::env::var(var){dirs.push(std::path::PathBuf::from(d));}}
    if let Ok(prefix)=std::env::var("PREFIX"){dirs.push(std::path::Path::new(&prefix).join("tmp"));}
    for dir in dirs{
        let socket=dir.join(".X11-unix").join(format!("X{number}"));
        let Ok(stream)=std::os::unix::net::UnixStream::connect(&socket) else{continue;};
        let Ok((stream,_))=DefaultStream::from_unix_stream(stream) else{continue;};
        if let Ok(c)=RustConnection::connect_to_stream(stream,screen){return Ok((c,screen));}
    }
    Err(format!("cannot connect to the X display ({}): {first}. Start an X server first (Termux: termux-x11 :0, then export DISPLAY=:0).",
        std::env::var("DISPLAY").unwrap_or_else(|_|"DISPLAY not set".into())))
}

/// Whether an X server can be reached, for a clear error before the console
/// starts.
pub(crate) fn check()->Result<(),String>{connect().map(|_|())}

/// How the server wants a 32-bit pixel: the colour masks and byte order.
#[derive(Clone,Copy,Debug)]
struct Format{red:u32,green:u32,blue:u32,msb_first:bool}
impl Format{
    fn channel(mask:u32,value:u32)->u32{
        let shift=mask.trailing_zeros().min(31);
        let bits=(mask>>shift).count_ones().min(8);
        ((value&0xff)>>(8-bits))<<shift
    }
    /// A 0x00RRGGBB host pixel as the server's pixel value.
    fn pack(&self,pixel:u32)->u32{
        Self::channel(self.red,pixel>>16)|Self::channel(self.green,pixel>>8)|Self::channel(self.blue,pixel)
    }
}

struct Shared{
    conn:RustConnection,
    win:x::Window,
    colormap:Option<x::Colormap>,
    gc:x::Gcontext,
    blank:x::Cursor,
    format:Format,
    max_bytes:usize,
    wake:x::Atom,
    net_wm_name:x::Atom,
    utf8:x::Atom,
    mailbox:Arc<FrameMailbox>,
    glx_reported:AtomicBool,
    room:(i32,i32),
    auto_size:Mutex<AutoSize>,
    /// The window's client size.
    client:Mutex<(i32,i32)>,
    last_view:Mutex<Option<(i32,i32,i32,i32)>>,
    last_pointer:Mutex<(i32,i32)>,
    menu:Mutex<Option<PopupMenu>>,
    font:Vec<u8>,
    closed:AtomicBool,
    stop:AtomicBool,
    hidden:AtomicBool,
    keymap:Mutex<Keymap>,
}

impl Shared{
    fn load_keymap(&self){
        let setup=self.conn.setup();
        let (min,max)=(setup.min_keycode,setup.max_keycode);
        let Ok(cookie)=self.conn.get_keyboard_mapping(min,max-min+1) else{return;};
        let Ok(reply)=cookie.reply() else{return;};
        if let Ok(mut map)=self.keymap.lock(){
            *map=Keymap{min,per:usize::from(reply.keysyms_per_keycode),syms:reply.keysyms};
        }
    }
    /// The picture's place in the window, from the current frame.
    fn picture(&self)->(i32,i32,i32,i32){
        let (cw,ch)=self.client.lock().map_or((0,0),|c|*c);
        match self.mailbox.dims(){Some((fw,fh))=>view(cw,ch,fw,fh),None=>(0,0,cw,ch)}
    }
    fn apply_cursor(&self){
        let menu_open=self.menu.lock().ok().is_some_and(|m|m.is_some());
        let cursor=if !menu_open&&self.hidden.load(Ordering::Acquire){self.blank}else{x11rb::NONE};
        let _=self.conn.change_window_attributes(self.win,&x::ChangeWindowAttributesAux::new().cursor(cursor));
        let _=self.conn.flush();
    }
    fn put_rgb(&self,rect:Rect,pixels:&[u32])->bool{
        if rect.w<=0||rect.h<=0||pixels.len()<(rect.w*rect.h) as usize{return true;}
        let stride=rect.w as usize*4;
        let rows=((self.max_bytes.saturating_sub(64))/stride.max(1)).clamp(1,rect.h as usize);
        let mut y=0;
        while y<rect.h{
            let band=rows.min((rect.h-y) as usize);
            let mut data=Vec::with_capacity(band*stride);
            for row in 0..band{
                let start=(y as usize+row)*rect.w as usize;
                for &pixel in &pixels[start..start+rect.w as usize]{
                    let value=self.format.pack(pixel);
                    data.extend_from_slice(&if self.format.msb_first{value.to_be_bytes()}else{value.to_le_bytes()});
                }
            }
            if self.conn.put_image(x::ImageFormat::Z_PIXMAP,self.win,self.gc,rect.w as u16,band as u16,rect.x as i16,(rect.y+y) as i16,0,24,&data).is_err(){
                self.closed.store(true,Ordering::Release);
                return false;
            }
            y+=band as i32;
        }
        true
    }
    /// Draw the presenter-owned active frame: OpenGL (GLX) when available,
    /// otherwise software nearest-neighbour scaling via x11rb `put_image`,
    /// clearing borders whenever the picture rectangle shrinks or moves, plus
    /// any open popup menu. Runs exclusively on the `dine-x11-present` thread.
    fn draw_frame(&self,active:&mut Option<MailboxFrame>,glx:&mut Option<glx::GlxState>,clear_borders:bool){
        if self.closed.load(Ordering::Acquire){return;}
        let (cw,ch)=self.client.lock().map_or((0,0),|c|*c);
        let menu=self.menu.lock().ok().and_then(|m|m.clone());
        let mut presented_gl=false;
        let present_start=Instant::now();
        let mut did_present=false;
        if let Some(stored)=active.as_mut(){
            let (fw,fh)=stored.dims();
            if fw>0&&fh>0{
                let (vx,vy,vw,vh)=view(cw,ch,fw,fh);
                let mut view_changed=false;
                if let Ok(mut prev)=self.last_view.lock(){
                    view_changed=*prev!=Some((vx,vy,vw,vh));
                    *prev=Some((vx,vy,vw,vh));
                }
                if let Some(glx_state)=glx.as_mut(){
                    if glx_state.present(stored,cw,ch,vx,vy,vw,vh,free_scaling()){
                        if menu.is_some(){glx_state.sync();}
                        presented_gl=true;
                        did_present=true;
                        if !self.glx_reported.swap(true,Ordering::AcqRel){
                            debug_log(&format!("first OpenGL (GLX) frame; client={cw}x{ch}; scanout={fw}x{fh}"));
                        }
                    }
                }
                if !presented_gl{
                    if clear_borders||view_changed{
                        for (bx,by,bw,bh) in border_rects(cw,ch,vx,vy,vw,vh){
                            let _=self.conn.clear_area(false,self.win,bx as i16,by as i16,bw as u16,bh as u16);
                        }
                    }
                    if vw>0&&vh>0{
                        let converted;
                        let pixels:&[u32]=match stored{
                            MailboxFrame::Rgb32{pixels,..}=>pixels,
                            MailboxFrame::Surface{surface,..}=>{
                                converted=surface.to_rgb32();
                                &converted
                            }
                        };
                        if pixels.len()>=(fw*fh) as usize{
                            let packed:Vec<u32>=pixels.iter().map(|&p|self.format.pack(p)).collect();
                            let columns:Vec<usize>=(0..vw).map(|x|(i64::from(x)*i64::from(fw)/i64::from(vw)) as usize).collect();
                            let stride=vw as usize*4;
                            let rows=((self.max_bytes.saturating_sub(64))/stride.max(1)).clamp(1,vh as usize);
                            let mut y=0;
                            while y<vh{
                                let band=rows.min((vh-y) as usize);
                                let mut data=Vec::with_capacity(band*stride);
                                for row in 0..band{
                                    let sy=(i64::from(y)+row as i64)*i64::from(fh)/i64::from(vh);
                                    let source=&packed[sy as usize*fw as usize..][..fw as usize];
                                    for &c in &columns{
                                        let value=source[c];
                                        data.extend_from_slice(&if self.format.msb_first{value.to_be_bytes()}else{value.to_le_bytes()});
                                    }
                                }
                                let sent=self.conn.put_image(x::ImageFormat::Z_PIXMAP,self.win,self.gc,vw as u16,band as u16,vx as i16,(vy+y) as i16,0,24,&data);
                                if sent.is_err(){self.closed.store(true,Ordering::Release);return;}
                                y+=band as i32;
                            }
                            stored.clear_dirty();
                            did_present=true;
                        }
                    }
                }
            }
        }
        if let Some(menu)=menu{
            for (rect,pixels) in menu.render_panels(&self.font){
                if !self.put_rgb(rect,&pixels){return;}
            }
        }
        let _=self.conn.flush();
        if did_present{
            self.mailbox.record_present(present_start.elapsed());
        }
    }
    fn set_title(&self,text:&str){
        let _=self.conn.change_property8(x::PropMode::REPLACE,self.win,x::AtomEnum::WM_NAME,x::AtomEnum::STRING,text.as_bytes());
        let _=self.conn.change_property8(x::PropMode::REPLACE,self.win,self.net_wm_name,self.utf8,text.as_bytes());
        let _=self.conn.flush();
    }
    fn focus(&self){
        let _=self.conn.set_input_focus(x::InputFocus::PARENT,self.win,CURRENT_TIME);
        let _=self.conn.flush();
    }
}

fn atom(conn:&RustConnection,name:&str)->Result<x::Atom,String>{
    conn.intern_atom(false,name.as_bytes()).map_err(|e|e.to_string())?.reply().map(|r|r.atom).map_err(|e|e.to_string())
}

/// Create and map the window, sized to a whole number of times the first
/// picture.
fn open(title:&str,frame_w:i32,frame_h:i32,mailbox:Arc<FrameMailbox>)->Result<(Arc<Shared>,Option<glx::GlxState>),String>{
    let (conn,screen_number)=connect()?;
    let setup=conn.setup();
    let screen=setup.roots.get(screen_number).ok_or("the X server has no such screen")?;
    let probe=match glx::Probe::visual_info(screen,screen_number){
        Ok(p)=>Some(p),
        Err(reason)=>{
            debug_log(&format!("GLX unavailable, using software X11: {reason}"));
            None
        }
    };
    let (win_depth,win_visual)=match probe.as_ref(){
        Some(p)=>(p.depth,p.visualid),
        None=>(screen.root_depth,screen.root_visual),
    };
    let visual=screen.allowed_depths.iter().filter(|d|d.depth==win_depth).flat_map(|d|d.visuals.iter())
        .find(|v|v.visual_id==win_visual).ok_or("the X server's root visual is unknown")?;
    let bits=setup.pixmap_formats.iter().find(|f|f.depth==win_depth).map_or(0,|f|f.bits_per_pixel);
    if bits!=32||visual.red_mask==0{return Err(format!("the X server's pixel format ({win_depth} bits deep, {bits} per pixel) is not supported; a 24-bit TrueColor screen is needed"));}
    let format=Format{red:visual.red_mask,green:visual.green_mask,blue:visual.blue_mask,msb_first:setup.image_byte_order==x::ImageOrder::MSB_FIRST};
    let setting=std::env::var("DINE_WINDOW_SCALE").ok();
    let room=(i32::from(screen.width_in_pixels)-16,i32::from(screen.height_in_pixels)-48);
    let size=AutoSize::new((frame_w,frame_h),room,setting.as_deref());
    let (width,height)=size.client;
    let win=conn.generate_id().map_err(|e|e.to_string())?;
    let events=x::EventMask::KEY_PRESS|x::EventMask::KEY_RELEASE|x::EventMask::BUTTON_PRESS|x::EventMask::BUTTON_RELEASE
        |x::EventMask::POINTER_MOTION|x::EventMask::EXPOSURE|x::EventMask::STRUCTURE_NOTIFY|x::EventMask::FOCUS_CHANGE|x::EventMask::KEYMAP_STATE;
    let mut colormap=None;
    let mut aux=x::CreateWindowAux::new().background_pixel(screen.black_pixel).event_mask(events);
    if win_visual!=screen.root_visual{
        let cmap=conn.generate_id().map_err(|e|e.to_string())?;
        conn.create_colormap(x::ColormapAlloc::NONE,cmap,screen.root,win_visual).map_err(|e|e.to_string())?;
        colormap=Some(cmap);
        aux=aux.border_pixel(0).colormap(cmap);
    }
    conn.create_window(win_depth,win,screen.root,0,0,width as u16,height as u16,0,x::WindowClass::INPUT_OUTPUT,win_visual,&aux).map_err(|e|e.to_string())?;
    let gc=conn.generate_id().map_err(|e|e.to_string())?;
    conn.create_gc(gc,win,&x::CreateGCAux::new()).map_err(|e|e.to_string())?;
    // A pointer with no shape, for programs that draw their own.
    let pixmap=conn.generate_id().map_err(|e|e.to_string())?;
    let blank=conn.generate_id().map_err(|e|e.to_string())?;
    conn.create_pixmap(1,pixmap,win,1,1).map_err(|e|e.to_string())?;
    conn.create_cursor(blank,pixmap,pixmap,0,0,0,0,0,0,0,0).map_err(|e|e.to_string())?;
    conn.free_pixmap(pixmap).map_err(|e|e.to_string())?;
    let protocols=atom(&conn,"WM_PROTOCOLS")?;
    let delete=atom(&conn,"WM_DELETE_WINDOW")?;
    let net_wm_name=atom(&conn,"_NET_WM_NAME")?;
    let utf8=atom(&conn,"UTF8_STRING")?;
    let wake=atom(&conn,"PIL_WAKE")?;
    conn.change_property32(x::PropMode::REPLACE,win,protocols,x::AtomEnum::ATOM,&[delete]).map_err(|e|e.to_string())?;
    conn.change_property8(x::PropMode::REPLACE,win,x::AtomEnum::WM_CLASS,x::AtomEnum::STRING,b"pil\0Dine\0").map_err(|e|e.to_string())?;
    // A held key then arrives as repeated presses with no releases between
    // (a PC's typematic), not as release/press pairs the console would take
    // for a key bouncing. Without the XKB extension the pairs are joined
    // below by their time stamp, which is less certain.
    if let Ok(cookie)=conn.xkb_use_extension(1,0){
        if cookie.reply().is_ok_and(|r|r.supported){
            let flag=xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT;
            let none=xkb::BoolCtrl::from(0u32);
            if let Ok(cookie)=conn.xkb_per_client_flags(xkb::ID::USE_CORE_KBD.into(),flag,flag,none,none,none){let _=cookie.reply();}
        }
    }
    // Ensure the X server has processed window creation before Xlib/GLX binds it.
    let _=conn.sync();
    let glx=probe.and_then(|p|match glx::GlxState::create(p,win){
        Ok(state)=>Some(state),
        Err(reason)=>{
            debug_log(&format!("GLX init failed, using software X11: {reason}"));
            None
        }
    });
    let max_bytes=conn.maximum_request_bytes().min(1<<20);
    let font=crate::bios::rom_font::font().unwrap_or_else(|_|vec![0;256*crate::bios::rom_font::CELL_HEIGHT]);
    let shared=Arc::new(Shared{conn,win,colormap,gc,blank,format,max_bytes,wake,net_wm_name,utf8,
        room,auto_size:Mutex::new(size),mailbox,glx_reported:AtomicBool::new(false),
        client:Mutex::new((width,height)),last_view:Mutex::new(None),
        last_pointer:Mutex::new((24,24)),menu:Mutex::new(None),font,
        closed:AtomicBool::new(false),stop:AtomicBool::new(false),hidden:AtomicBool::new(false),keymap:Mutex::new(Keymap::default())});
    shared.set_title(title);
    shared.load_keymap();
    shared.conn.map_window(win).map_err(|e|e.to_string())?;
    shared.conn.flush().map_err(|e|e.to_string())?;
    Ok((shared,glx))
}

/// Dedicated X11 presenter thread: owns the active frame and GLX context so
/// guest CPU execution and X11 input handling never stall on blits or swaps.
fn presenter_loop(shared:Arc<Shared>,mut glx:Option<glx::GlxState>){
    let mut active:Option<MailboxFrame>=None;
    while let Some((incoming,clear_borders))=shared.mailbox.wait_work(){
        if let Some(next)=incoming{
            let dims=next.dims();
            if let (Ok(mut size),Ok(client))=(shared.auto_size.lock(),shared.client.lock()){
                if size.changed(dims,*client){
                    let setting=std::env::var("DINE_WINDOW_SCALE").ok();
                    let next_size=AutoSize::new(dims,shared.room,setting.as_deref());
                    let config=x::ConfigureWindowAux::new()
                        .width(next_size.client.0 as u32)
                        .height(next_size.client.1 as u32);
                    if shared.conn.configure_window(shared.win,&config).is_ok(){*size=next_size;}
                }
            }
            shared.mailbox.swap_active(&mut active,next);
        }
        shared.draw_frame(&mut active,&mut glx,clear_borders);
    }
    if let Some(old)=active.take(){
        shared.mailbox.recycle_frame(old);
    }
    drop(glx);
}

/// X events to console input, until the window is closed or dropped.
fn events(shared:&Arc<Shared>,input:&Mutex<Option<mpsc::Sender<Input>>>){
    let send=|i:Input|{if let Ok(g)=input.lock(){if let Some(tx)=g.as_ref(){let _=tx.send(i);}}};
    let close_menu=|id:u16|{
        if let Ok(mut m)=shared.menu.lock(){*m=None;}
        shared.apply_cursor();
        shared.mailbox.request_redraw(true);
        send(Input::Menu{id});
    };
    let mut buttons:u16=0;
    let mut focused=false;
    let mut queued:Option<XEvent>=None;
    let protocols=atom(&shared.conn,"WM_PROTOCOLS").unwrap_or(0);
    loop{
        let event=match queued.take(){
            Some(e)=>e,
            None=>match shared.conn.wait_for_event(){Ok(e)=>e,Err(_)=>{shared.closed.store(true,Ordering::Release);send(Input::FocusLost);return;}},
        };
        if shared.stop.load(Ordering::Acquire){return;}
        match event{
            XEvent::Expose(e)=>{
                if !focused{focused=true;shared.focus();}
                if e.count==0{shared.mailbox.request_redraw(true);}
            },
            XEvent::ConfigureNotify(e)=>{
                let size=(i32::from(e.width),i32::from(e.height));
                let changed=shared.client.lock().map(|mut c|{let old=*c;*c=size;old!=size}).unwrap_or(false);
                if changed{
                    if let Ok(mut prev)=shared.last_view.lock(){*prev=None;}
                    if let Ok(mut m)=shared.menu.lock(){if let Some(menu)=m.as_mut(){menu.resize(size);}}
                    let _=shared.conn.clear_area(false,shared.win,0,0,0,0);
                    shared.mailbox.request_redraw(true);
                }
            },
            XEvent::MappingNotify(_)=>shared.load_keymap(),
            XEvent::KeyPress(k)=>{
                let info=keys::translate(&shared.keymap.lock().map(|m|m.clone()).unwrap_or_default(),k.detail,k.state.into());
                let action=shared.menu.lock().ok().and_then(|mut m|m.as_mut().map(|menu|menu.key(info.vk)));
                if let Some(action)=action{
                    match action{
                        MenuAction::Stay=>{},
                        MenuAction::Redraw=>shared.mailbox.request_redraw(false),
                        MenuAction::Choose(id)=>close_menu(id),
                        MenuAction::Cancel=>close_menu(0),
                    }
                    continue;
                }
                if info.scan==0{continue;}
                if info.vk!=0x90{send(Input::NumLock(u16::from(k.state)&keys::NUM_LOCK!=0));}
                if info.vk!=0x14{send(Input::CapsLock(u16::from(k.state)&keys::LOCK!=0));}
                send(Input::Physical{vk:info.vk,scan:info.scan,extended:info.extended,down:true,repeat:1,shift:info.shift,ctrl:info.ctrl,alt:info.alt});
                if info.dead{send(Input::DeadKey);}
                else if let Some(ch)=info.text{send(Input::Text{scan:info.scan,extended:info.extended,ch,shift:info.shift,ctrl:info.ctrl,alt:info.alt});}
            },
            XEvent::KeyRelease(k)=>{
                if shared.menu.lock().ok().is_some_and(|m|m.is_some()){continue;}
                // The server repeats a held key as a release followed by a
                // press with the same time: that is one held key, not two.
                match shared.conn.poll_for_event(){
                    Ok(Some(XEvent::KeyPress(p)))if p.detail==k.detail&&p.time==k.time=>{queued=Some(XEvent::KeyPress(p));continue;},
                    Ok(Some(other))=>queued=Some(other),
                    _=>{},
                }
                let info=keys::translate(&shared.keymap.lock().map(|m|m.clone()).unwrap_or_default(),k.detail,k.state.into());
                if info.scan==0{continue;}
                send(Input::NumLock(u16::from(k.state)&keys::NUM_LOCK!=0));
                send(Input::CapsLock(u16::from(k.state)&keys::LOCK!=0));
                send(Input::Physical{vk:info.vk,scan:info.scan,extended:info.extended,down:false,repeat:1,shift:info.shift,ctrl:info.ctrl,alt:info.alt});
            },
            XEvent::FocusOut(_)=>{
                if shared.menu.lock().ok().is_some_and(|m|m.is_some()){close_menu(0);}
                send(Input::FocusLost);
            },
            XEvent::ButtonPress(b)|XEvent::ButtonRelease(b)=>{
                send(Input::NumLock(u16::from(b.state)&keys::NUM_LOCK!=0));
                send(Input::CapsLock(u16::from(b.state)&keys::LOCK!=0));
                if let Ok(mut p)=shared.last_pointer.lock(){*p=(i32::from(b.event_x),i32::from(b.event_y));}
                let down=matches!(event_kind(&b),Kind::Press);
                let action=shared.menu.lock().ok().and_then(|mut m|m.as_mut().map(|menu|if down{menu.pointer_press(i32::from(b.event_x),i32::from(b.event_y),b.detail)}else{MenuAction::Stay}));
                if let Some(action)=action{
                    match action{
                        MenuAction::Stay=>{},
                        MenuAction::Redraw=>shared.mailbox.request_redraw(false),
                        MenuAction::Choose(id)=>close_menu(id),
                        MenuAction::Cancel=>close_menu(0),
                    }
                    continue;
                }
                let bit=match b.detail{1=>1,3=>2,2=>4,_=>0};
                if bit!=0{if down{buttons|=bit;shared.focus();}else{buttons&=!bit;}}
                else{continue;}
                let (px,py,pw,ph)=shared.picture();
                send(Input::Mouse{x:i32::from(b.event_x)-px,y:i32::from(b.event_y)-py,width:pw,height:ph,buttons,shift:u16::from(b.state)&keys::SHIFT!=0,raw_deltas:false});
            },
            XEvent::MotionNotify(m)=>{
                if let Ok(mut p)=shared.last_pointer.lock(){*p=(i32::from(m.event_x),i32::from(m.event_y));}
                let action=shared.menu.lock().ok().and_then(|mut g|g.as_mut().map(|menu|menu.pointer_move(i32::from(m.event_x),i32::from(m.event_y))));
                if let Some(action)=action{
                    match action{
                        MenuAction::Redraw=>shared.mailbox.request_redraw(false),
                        MenuAction::Stay|MenuAction::Choose(_)|MenuAction::Cancel=>{},
                    }
                    continue;
                }
                let (px,py,pw,ph)=shared.picture();
                send(Input::Mouse{x:i32::from(m.event_x)-px,y:i32::from(m.event_y)-py,width:pw,height:ph,buttons,shift:u16::from(m.state)&keys::SHIFT!=0,raw_deltas:false});
            },
            XEvent::ClientMessage(c)=>{
                if c.type_==protocols&&c.format==32{
                    if shared.menu.lock().ok().is_some_and(|m|m.is_some()){close_menu(0);}
                    send(Input::FocusLost);
                    shared.closed.store(true,Ordering::Release);
                    return;
                }
            },
            XEvent::DestroyNotify(_)=>{
                if shared.menu.lock().ok().is_some_and(|m|m.is_some()){close_menu(0);}
                shared.closed.store(true,Ordering::Release);send(Input::FocusLost);return;
            },
            _=>{},
        }
    }
}

/// X reports a button press and release with the same event structure; the
/// kind is the event it arrived as.
enum Kind{Press,Release}
fn event_kind(b:&x::ButtonPressEvent)->Kind{
    if b.response_type&0x7f==x::BUTTON_RELEASE_EVENT{Kind::Release}else{Kind::Press}
}

/// A window with the same surface as the Win32 one.
pub(crate) struct Window{
    title:Mutex<String>,
    input:Arc<Mutex<Option<mpsc::Sender<Input>>>>,
    mailbox:Arc<FrameMailbox>,
    shared:Option<Arc<Shared>>,
    worker:Option<thread::JoinHandle<()>>,
    presenter:Option<thread::JoinHandle<()>>,
    failed:bool,
}

impl Window{
    /// A window that takes keyboard and mouse input and sends it to `input`;
    /// it opens at the first picture.
    pub(crate) fn interactive(title:&str,input:mpsc::Sender<Input>)->Self{
        Self{
            title:Mutex::new(title.into()),
            input:Arc::new(Mutex::new(Some(input))),
            mailbox:Arc::new(FrameMailbox::new()),
            shared:None,
            worker:None,
            presenter:None,
            failed:false,
        }
    }
    pub(crate) fn no_frame(&mut self){}
    pub(crate) fn defer_close(&self,_defer:bool){}
    pub(crate) fn close_now(&self){}
    pub(crate) fn closed(&self)->bool{self.shared.as_ref().is_some_and(|s|s.closed.load(Ordering::Acquire))}
    /// Hide the host pointer over the window, or show it again.
    pub(crate) fn hide_pointer(&self,hidden:bool){
        let Some(s)=self.shared.as_ref() else{return;};
        if s.hidden.swap(hidden,Ordering::AcqRel)==hidden{return;}
        s.apply_cursor();
    }
    /// Pointer confinement is implemented on Win32; X11 keeps host pointer free.
    pub(crate) fn confine_pointer(&self,_confined:bool){}
    /// Display a host popup over the window; IDs belong to the caller.
    pub(crate) fn set_scaling(&self,free:bool){
        crate::dine_window::set_free_scaling(free);
        if let Some(s)=self.shared.as_ref(){s.mailbox.request_redraw(true);}
    }
    pub(crate) fn popup(&self,groups:MenuGroups){
        if let Ok(g)=self.input.lock(){if let Some(tx)=g.as_ref(){let _=tx.send(Input::FocusLost);}}
        let Some(s)=self.shared.as_ref() else{
            if let Ok(g)=self.input.lock(){if let Some(tx)=g.as_ref(){let _=tx.send(Input::Menu{id:0});}}
            return;
        };
        let client=s.client.lock().map_or((640,400),|c|*c);
        let anchor=s.last_pointer.lock().map_or((24,24),|p|*p);
        let Some(menu)=PopupMenu::open(groups,anchor,client) else{
            if let Ok(g)=self.input.lock(){if let Some(tx)=g.as_ref(){let _=tx.send(Input::Menu{id:0});}}
            return;
        };
        if let Ok(mut slot)=s.menu.lock(){*slot=Some(menu);}
        s.apply_cursor();
        s.mailbox.request_redraw(true);
    }
    pub(crate) fn title(&self,text:&str){
        if let Ok(mut slot)=self.title.lock(){*slot=text.into();}
        if let Some(s)=self.shared.as_ref(){s.set_title(text);}
    }
    pub(crate) fn take_surface_buffer(&self,key:SurfaceKey,dirty:DirtyRegion,total_bytes:usize,force_full:bool)->RecycledSurfaceBuffer{
        self.mailbox.take_surface_buffer(key,dirty,total_bytes,force_full)
    }
    pub(crate) fn take_rgb_buffer(&self)->Vec<u32>{
        self.mailbox.take_rgb_buffer()
    }
    pub(crate) fn take_present_stats(&self)->PresentSnapshot{
        self.mailbox.take_stats()
    }
    pub(crate) fn present(&mut self,frame:Frame){
        self.present_stored(MailboxFrame::Rgb32{width:frame.width,height:frame.height,pixels:frame.pixels,dirty:true});
    }
    pub(crate) fn present_surface_keyed(&mut self,surface:Surface,key:Option<SurfaceKey>){
        self.present_stored(MailboxFrame::Surface{surface,key,seq:0});
    }
    #[allow(dead_code)]
    pub(crate) fn present_surface(&mut self,surface:Surface){
        self.present_surface_keyed(surface,None);
    }
    fn present_stored(&mut self,stored:MailboxFrame){
        if self.failed{return;}
        let dims=stored.dims();
        if self.shared.is_none(){
            let title=self.title.lock().map_or_else(|_|"PIL console".into(),|t|t.clone());
            match open(&title,dims.0,dims.1,Arc::clone(&self.mailbox)){
                Ok((shared,glx))=>{
                    let (s_ev,input)=(Arc::clone(&shared),Arc::clone(&self.input));
                    let ev_worker=match thread::Builder::new().name("dine-x11".into()).spawn(move||events(&s_ev,&input)){
                        Ok(worker)=>worker,
                        Err(e)=>{eprintln!("Dine window: cannot start the X event thread: {e}");self.failed=true;return;},
                    };
                    let s_pr=Arc::clone(&shared);
                    let pr_worker=match thread::Builder::new().name("dine-x11-present".into()).spawn(move||presenter_loop(s_pr,glx)){
                        Ok(worker)=>worker,
                        Err(e)=>{
                            eprintln!("Dine window: cannot start the X presenter thread: {e}");
                            shared.stop.store(true,Ordering::Release);
                            let wake=x::ClientMessageEvent::new(32,shared.win,shared.wake,[0u32;5]);
                            let _=shared.conn.send_event(false,shared.win,x::EventMask::NO_EVENT,wake);
                            let _=shared.conn.flush();
                            let _=ev_worker.join();
                            self.failed=true;
                            return;
                        }
                    };
                    self.worker=Some(ev_worker);
                    self.presenter=Some(pr_worker);
                    self.shared=Some(shared);
                },
                Err(e)=>{eprintln!("Dine window: {e}");self.failed=true;return;},
            }
        }
        self.mailbox.submit(stored);
    }
}

impl Drop for Window{
    fn drop(&mut self){
        self.mailbox.stop();
        let Some(s)=self.shared.take() else{return;};
        s.stop.store(true,Ordering::Release);
        // Wake the event thread, which is waiting for the next X event.
        let wake=x::ClientMessageEvent::new(32,s.win,s.wake,[0u32;5]);
        let _=s.conn.send_event(false,s.win,x::EventMask::NO_EVENT,wake);
        let _=s.conn.flush();
        if let Some(presenter)=self.presenter.take(){let _=presenter.join();}
        if let Some(worker)=self.worker.take(){let _=worker.join();}
        let _=s.conn.destroy_window(s.win);
        if let Some(cmap)=s.colormap{let _=s.conn.free_colormap(cmap);}
        let _=s.conn.flush();
    }
}

/// Run `program` with `args`, bytes to its stdin when `input` is given, and
/// return its stdout; none when it is missing, fails or takes over 2 seconds.
/// Writes attach `stdout` to `/dev/null`: clipboard daemons (`xclip`,
/// `wl-copy`, `xsel`) fork a background holder that would keep a piped stdout
/// open until another client takes the selection.
fn tool(program:&str,args:&[&str],input:Option<&[u8]>)->Option<String>{
    use std::process::{Command,Stdio};
    let writing=input.is_some();
    let mut child=Command::new(program).args(args)
        .stdin(if writing{Stdio::piped()}else{Stdio::null()})
        .stdout(if writing{Stdio::null()}else{Stdio::piped()})
        .stderr(Stdio::null()).spawn().ok()?;
    if let Some(input)=input{
        let mut stdin=child.stdin.take()?;
        let data=input.to_vec();
        // A thread, so a tool that does not read cannot stall the console.
        thread::spawn(move||{let _=stdin.write_all(&data);});
    }
    let rx=if writing{None}else{
        let mut out=child.stdout.take()?;
        let (tx,rx)=mpsc::channel();
        thread::spawn(move||{let mut s=String::new();let _=std::io::Read::read_to_string(&mut out,&mut s);let _=tx.send(s);});
        Some(rx)
    };
    let started=Instant::now();
    loop{
        match child.try_wait(){
            Ok(Some(status))=>return if status.success(){
                match rx{
                    Some(rx)=>rx.recv_timeout(Duration::from_secs(2)).ok(),
                    None=>Some(String::new()),
                }
            }else{None},
            Ok(None) if started.elapsed()<Duration::from_secs(2)=>thread::sleep(Duration::from_millis(10)),
            _=>{let _=child.kill();let _=child.wait();return None;},
        }
    }
}

/// Put `text` on the host clipboard with the first tool that takes it:
/// Termux:API, Wayland or X11 helpers. Returns whether one did.
pub(crate) fn set_clipboard(text:&str)->bool{
    let bytes=text.as_bytes();
    tool("termux-clipboard-set",&[],Some(bytes)).is_some()
        ||tool("wl-copy",&[],Some(bytes)).is_some()
        ||tool("xclip",&["-selection","clipboard"],Some(bytes)).is_some()
        ||tool("xsel",&["--clipboard","--input"],Some(bytes)).is_some()
}

/// Put a Windows BMP image onto the Wayland or X11 clipboard.
pub(crate) fn set_clipboard_bmp(bmp:&[u8])->bool{
    tool("wl-copy",&["--type","image/bmp"],Some(bmp)).is_some()
        ||tool("xclip",&["-selection","clipboard","-t","image/bmp"],Some(bmp)).is_some()
}

/// The host clipboard's text, from the same tools.
pub(crate) fn clipboard()->Option<String>{
    tool("termux-clipboard-get",&[],None)
        .or_else(||tool("wl-paste",&["--no-newline"],None))
        .or_else(||tool("xclip",&["-selection","clipboard","-o"],None))
        .or_else(||tool("xsel",&["--clipboard","--output"],None))
}

#[cfg(test)]
mod tests{
    use super::*;

    #[test]
    fn pixels_are_packed_by_the_servers_masks(){
        let rgb=Format{red:0xff0000,green:0x00ff00,blue:0x0000ff,msb_first:false};
        assert_eq!(rgb.pack(0x00123456),0x00123456);
        let bgr=Format{red:0x0000ff,green:0x00ff00,blue:0xff0000,msb_first:false};
        assert_eq!(bgr.pack(0x00123456),0x00563412);
        // A 5-6-5 screen keeps the top bits of each channel.
        let low=Format{red:0xf800,green:0x07e0,blue:0x001f,msb_first:false};
        assert_eq!(low.pack(0x00ffffff),0xffff);
        assert_eq!(low.pack(0),0);
    }

    #[test]
    fn the_display_comes_from_display_with_display_zero_as_default(){
        // Parsing only; the environment is left alone.
        let parse=|name:&str|{let tail=name.rsplit(':').next().unwrap_or("0");let mut p=tail.split('.');(p.next().unwrap_or("0").to_string(),p.next().and_then(|s|s.parse::<usize>().ok()).unwrap_or(0))};
        assert_eq!(parse(":0"),("0".to_string(),0));
        assert_eq!(parse(":3.1"),("3".to_string(),1));
        assert_eq!(parse("localhost:10.0"),("10".to_string(),0));
    }

    #[test]
    fn tool_write_does_not_hang_when_child_spawns_background_holder(){
        let started=Instant::now();
        assert!(tool("sh",&["-c","cat >/dev/null; sleep 5 &"],Some(b"hello")).is_some());
        assert!(started.elapsed()<Duration::from_secs(2));
    }

    #[test]
    fn stored_frame_merges_surface_dirty_regions_and_clears_dirty(){
        let mk=|dirty|MailboxFrame::Surface{
            surface:Surface{
                width:4,height:4,stride:16,
                format:crate::dine_surface::PixelFormat::Bgrx8888,
                pixels:vec![0;64],dirty,overlay:None,
            },
            key:None,
            seq:0,
        };
        let mb=FrameMailbox::new();
        let mut active=None;
        mb.swap_active(&mut active,mk(DirtyRegion::Rows{first:1,count:1}));
        mb.swap_active(&mut active,mk(DirtyRegion::Rows{first:3,count:1}));
        match active.as_ref().unwrap(){
            MailboxFrame::Surface{surface,..}=>assert_eq!(surface.dirty,DirtyRegion::Rows{first:1,count:3}),
            _=>panic!("expected surface"),
        }
        active.as_mut().unwrap().clear_dirty();
        match active.as_ref().unwrap(){
            MailboxFrame::Surface{surface,..}=>assert_eq!(surface.dirty,DirtyRegion::None),
            _=>panic!("expected surface"),
        }
        mb.swap_active(&mut active,MailboxFrame::Rgb32{width:4,height:4,pixels:vec![0;16],dirty:true});
        mb.swap_active(&mut active,mk(DirtyRegion::Rows{first:1,count:1}));
        match active.as_ref().unwrap(){
            MailboxFrame::Surface{surface,..}=>assert_eq!(surface.dirty,DirtyRegion::Full),
            _=>panic!("expected surface"),
        }
    }

    #[test]
    fn xvisual_info_layout_matches_xlib_abi(){
        assert_eq!(std::mem::size_of::<glx::XVisualInfo>(),
            std::mem::size_of::<*mut c_void>() + 4 * std::mem::size_of::<c_ulong>() + 5 * std::mem::size_of::<c_int>()
            + if std::mem::size_of::<c_ulong>() == 8 { 4 } else { 0 });
    }
}
