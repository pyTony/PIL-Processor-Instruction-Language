//! Native host file/folder dialogs; no guest memory or guest input involved.
use std::{ffi::c_void,path::PathBuf,ptr};
type Handle=*mut c_void;
#[repr(C)]
struct OpenFile{
    size:u32,owner:Handle,instance:Handle,filter:*const u16,custom:*mut u16,
    max_custom:u32,filter_index:u32,file:*mut u16,max_file:u32,
    file_title:*mut u16,max_title:u32,initial:*const u16,title:*const u16,
    flags:u32,file_offset:u16,extension_offset:u16,default_extension:*const u16,
    data:isize,hook:usize,template:*const u16,reserved:*mut c_void,reserved_num:u32,flags_ex:u32,
}
#[link(name="comdlg32")]
extern "system"{fn GetOpenFileNameW(info:*mut OpenFile)->i32;fn GetSaveFileNameW(info:*mut OpenFile)->i32;fn CommDlgExtendedError()->u32;}
#[repr(C)]
struct Browse{owner:Handle,root:*const c_void,display:*mut u16,title:*const u16,flags:u32,callback:usize,data:isize,image:i32}
#[link(name="shell32")]
extern "system"{fn SHBrowseForFolderW(info:*const Browse)->*mut c_void;fn SHGetPathFromIDListW(id:*const c_void,path:*mut u16)->i32;}
#[link(name="ole32")]
extern "system"{fn CoInitializeEx(reserved:*mut c_void,mode:u32)->i32;fn CoUninitialize();fn CoTaskMemFree(memory:*mut c_void);}
#[link(name="user32")]
extern "system"{fn MessageBoxW(owner:Handle,text:*const u16,caption:*const u16,kind:u32)->i32;}

pub(super) enum CloseChoice{SaveAndClose,DiscardAndClose,Cancel}

pub(super) fn close_prompt_text(path:&std::path::Path,exists:bool)->String{
    let name=path.file_name().and_then(|n|n.to_str()).unwrap_or("PILstate.pilstate");
    if exists{
        format!("Update snapshot '{name}' before closing?\n\nYes: Update snapshot and close\nNo: Discard changes and close\nCancel: Keep running\n\nTip: Use Menu -> State -> Save state as... to save under a new name.")
    }else{
        format!("Save a snapshot to '{name}' before closing?\n\nYes: Save snapshot and close\nNo: Discard changes and close\nCancel: Keep running\n\nTip: Use Menu -> State -> Save state as... to choose a different file.")
    }
}

pub(super) fn confirm_close_snapshot(path:&std::path::Path,exists:bool)->CloseChoice{
    const MB_YESNOCANCEL:u32=0x0000_0003;
    const MB_ICONQUESTION:u32=0x0000_0020;
    const MB_SETFOREGROUND:u32=0x0001_0000;
    const IDYES:i32=6;
    const IDNO:i32=7;
    let text:Vec<u16>=close_prompt_text(path,exists).encode_utf16().chain(Some(0)).collect();
    let caption:Vec<u16>="Close PIL session\0".encode_utf16().collect();
    // Pass null owner to avoid cross-thread modal deadlock with the dine-vga window thread.
    match unsafe{MessageBoxW(ptr::null_mut(),text.as_ptr(),caption.as_ptr(),MB_YESNOCANCEL|MB_ICONQUESTION|MB_SETFOREGROUND)}{
        IDYES=>CloseChoice::SaveAndClose,
        IDNO=>CloseChoice::DiscardAndClose,
        _=>CloseChoice::Cancel,
    }
}

pub(super) fn show_error(title:&str,message:&str){
    const MB_OK:u32=0x0000_0000;
    const MB_ICONERROR:u32=0x0000_0010;
    const MB_SETFOREGROUND:u32=0x0001_0000;
    let text:Vec<u16>=message.encode_utf16().chain(Some(0)).collect();
    let caption:Vec<u16>=title.encode_utf16().chain(Some(0)).collect();
    unsafe{MessageBoxW(ptr::null_mut(),text.as_ptr(),caption.as_ptr(),MB_OK|MB_ICONERROR|MB_SETFOREGROUND);}
}

fn path(buffer:&[u16])->PathBuf{
    use std::os::windows::ffi::OsStringExt;
    std::ffi::OsString::from_wide(&buffer[..buffer.iter().position(|&c|c==0).unwrap_or(buffer.len())]).into()
}
pub(super) fn file(manifest:bool)->Result<Option<PathBuf>,String>{
    let filter=if manifest{"Disk-set manifests\0*.lst;*.txt\0All files\0*.*\0\0"}else{"DOS media\0*.img;*.ima;*.lst\0All files\0*.*\0\0"};
    let title=if manifest{"Select ordered disk-set manifest"}else{"Mount read-only disk image"};
    choose_file(filter,title,false).map(|selection|selection.map(|(path,_)|path))
}
pub(super) fn save_state()->Result<Option<PathBuf>,String>{
    let filter="PIL VM state (*.pilstate)\0*.pilstate\0All files\0*.*\0\0";
    choose_file_ext(filter,"Save VM state",true,"pilstate").map(|s|s.map(|(path,_)|path))
}
pub(super) fn load_state()->Result<Option<PathBuf>,String>{
    let filter="PIL VM state (*.pilstate)\0*.pilstate\0All files\0*.*\0\0";
    choose_file_ext(filter,"Load VM state",false,"pilstate").map(|s|s.map(|(path,_)|path))
}
pub(super) fn cdrom()->Result<Option<PathBuf>,String>{
    let filter="CD-ROM images (*.iso)\0*.iso\0All files\0*.*\0\0";
    choose_file_ext(filter,"Mount CD-ROM image",false,"iso").map(|s|s.map(|(path,_)|path))
}
/// Choose an existing host path for the configuration editor.
pub(crate) fn config_file(key:&str)->Result<Option<PathBuf>,String>{
    let filter=match key{
        "program"=>"DOS programs and images\0*.com;*.exe;*.img;*.ima\0All files\0*.*\0\0",
        "engine"=>"Executables\0*.exe\0All files\0*.*\0\0",
        "load_state"=>"Saved machines\0*.pilstate\0All files\0*.*\0\0",
        "diskset_a"|"diskset_b"=>"Disk lists\0*.lst;*.txt\0All files\0*.*\0\0",
        "cdrom"=>"CD-ROM images\0*.iso\0All files\0*.*\0\0",
        "boot_hd"=>"Fixed disk images\0*.img;*.ima;*.vmdk\0All files\0*.*\0\0",
        _=>"Disk images\0*.img;*.ima\0All files\0*.*\0\0",
    };
    choose_file(filter,"Select configuration file path",false).map(|selection|selection.map(|(path,_)|path))
}
pub(super) fn new_floppy(drive:u8)->Result<Option<(PathBuf,u16)>,String>{
    use crate::dos::session::blank_floppy::FORMATS;
    let mut filter=String::new();
    for size in FORMATS{
        filter.push_str(&format!("{size} KiB FAT12 (*.img, *.ima)\0*.img;*.ima\0"));
    }
    filter.push('\0');
    let title=format!("Create blank floppy in {}: - choose capacity under Save as type",char::from(drive));
    let Some((path,index))=choose_file(&filter,&title,true)? else{return Ok(None)};
    let size=FORMATS.get(index.wrapping_sub(1) as usize).ok_or("Invalid floppy format")?;
    Ok(Some((path,*size)))
}
fn choose_file(filter:&str,title:&str,save:bool)->Result<Option<(PathBuf,u32)>,String>{
    choose_file_ext(filter,title,save,"img")
}
fn choose_file_ext(filter:&str,title:&str,save:bool,default_ext:&str)->Result<Option<(PathBuf,u32)>,String>{
    let filter:Vec<u16>=filter.encode_utf16().collect();
    let title:Vec<u16>=title.encode_utf16().chain(Some(0)).collect();
    let mut buffer=vec![0u16;32768];
    let mut info:OpenFile=unsafe{std::mem::zeroed()};
    info.size=std::mem::size_of::<OpenFile>() as u32;info.filter=filter.as_ptr();
    info.file=buffer.as_mut_ptr();info.max_file=buffer.len() as u32;info.title=title.as_ptr();
    // Resolve at runtime: never embed the developer's checkout directory.
    let initial=std::path::Path::new("images").canonicalize().ok();
    let initial:Option<Vec<u16>>=initial.as_ref().map(|p|{
        use std::os::windows::ffi::OsStrExt;
        p.as_os_str().encode_wide().chain(Some(0)).collect()
    });
    if let Some(initial)=initial.as_ref(){info.initial=initial.as_ptr();}
    // Existing parent, no process directory changes. The creator enforces
    // exclusive creation. Disable the Save dialog's own test-file creation.
    info.flags=0x800|0x8|0x80000;
    info.filter_index=1;
    let extension:Vec<u16>=default_ext.encode_utf16().chain(Some(0)).collect();
    let ok=if save{
        info.flags|=0x10000;
        info.default_extension=extension.as_ptr();
        unsafe{GetSaveFileNameW(&mut info)}
    }else{
        info.flags|=0x1000;
        unsafe{GetOpenFileNameW(&mut info)}
    };
    if ok!=0{return Ok(Some((path(&buffer),info.filter_index)));}
    let error=unsafe{CommDlgExtendedError()};
    if error==0{Ok(None)}else{Err(format!("file dialog failed: {error:08X}"))}
}
pub(crate) fn folder()->Result<Option<PathBuf>,String>{
    let result=unsafe{CoInitializeEx(ptr::null_mut(),2)};
    if result<0{return Err(format!("folder dialog initialization failed: {result:08X}"));}
    let mut display=vec![0u16;260];let mut buffer=vec![0u16;260];
    let title:Vec<u16>="Mount writable DOS folder\0".encode_utf16().collect();
    // BIF_EDITBOX (10h) makes it possible to paste a host-folder path.
    let info=Browse{owner:ptr::null_mut(),root:ptr::null(),display:display.as_mut_ptr(),title:title.as_ptr(),flags:0x1|0x10|0x40,callback:0,data:0,image:0};
    let id=unsafe{SHBrowseForFolderW(&info)};
    let chosen=if id.is_null(){Ok(None)}else{
        let ok=unsafe{SHGetPathFromIDListW(id,buffer.as_mut_ptr())};
        unsafe{CoTaskMemFree(id)};
        if ok!=0{Ok(Some(path(&buffer)))}else{Err("selected folder has no filesystem path".into())}
    };
    unsafe{CoUninitialize()};chosen
}
