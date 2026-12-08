//! TIMEIT.EXE - Windows 11 native version of programs/dos/TIMEIT.COM.
//!
//! Runs a command through COMSPEC /C and prints the command, start time, end
//! time and elapsed time, then exits with the command's exit code.
//!
//!   TIMEIT [/K] command [arguments]
//!   TIMEIT /?
//!
//! `/K` puts an Enter key into the console keyboard buffer just before the
//! clock starts AND posts an Enter key (WM_KEYDOWN / WM_KEYUP, VK_RETURN,
//! scan code 1Ch) to any visible Win32 window opened by the timed command's
//! process tree, so both console and graphical programs that wait for a key
//! at their end finish without timing anyone's reaction.
//!
//! Zero external crates; uses Win32 APIs in kernel32.dll and user32.dll.
//!
//! Build:
//!   rustc --edition=2021 -C opt-level=3 -C strip=symbols -C panic=abort \
//!         -C lto=fat -C codegen-units=1 programs/native/timeit.rs -o timeit.exe

#![cfg(windows)]

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::ptr;

type BOOL = i32;
type DWORD = u32;
type UINT = u32;
type WORD = u16;
type WCHAR = u16;
type HANDLE = *mut core::ffi::c_void;
type HWND = *mut core::ffi::c_void;
type LPVOID = *mut core::ffi::c_void;
type LPCWSTR = *const WCHAR;
type LPWSTR = *mut WCHAR;
type WPARAM = usize;
type LPARAM = isize;

const TRUE: BOOL = 1;
const FALSE: BOOL = 0;
const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;
const STD_INPUT_HANDLE: DWORD = (-10i32) as DWORD;
const INFINITE: DWORD = 0xFFFF_FFFF;
const WAIT_TIMEOUT: DWORD = 0x0000_0102;
const CREATE_SUSPENDED: DWORD = 0x0000_0004;

const KEY_EVENT: WORD = 0x0001;
const VK_RETURN: WORD = 0x000D;
const SCAN_RETURN: WORD = 0x001C;

const WM_KEYDOWN: UINT = 0x0100;
const WM_KEYUP: UINT = 0x0101;
const LPARAM_RETURN_DOWN: LPARAM = (1usize | ((SCAN_RETURN as usize) << 16)) as LPARAM;
const LPARAM_RETURN_UP: LPARAM =
    (1usize | ((SCAN_RETURN as usize) << 16) | (1usize << 30) | (1usize << 31)) as LPARAM;

const JOB_OBJECT_BASIC_PROCESS_ID_LIST: DWORD = 3;

const LOCALE_STIME: DWORD = 0x0000_001E;
const LOCALE_SDECIMAL: DWORD = 0x0000_000E;

const CTRL_C_EVENT: DWORD = 0;
const CTRL_BREAK_EVENT: DWORD = 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct SYSTEMTIME {
    w_year: WORD,
    w_month: WORD,
    w_day_of_week: WORD,
    w_day: WORD,
    w_hour: WORD,
    w_minute: WORD,
    w_second: WORD,
    w_milliseconds: WORD,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct KEY_EVENT_RECORD {
    b_key_down: BOOL,
    w_repeat_count: WORD,
    w_virtual_key_code: WORD,
    w_virtual_scan_code: WORD,
    u_char: WCHAR,
    dw_control_key_state: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy)]
union INPUT_RECORD_EVENT {
    key_event: KEY_EVENT_RECORD,
    _pad: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct INPUT_RECORD {
    event_type: WORD,
    _pad: WORD,
    event: INPUT_RECORD_EVENT,
}

#[repr(C)]
struct STARTUPINFOW {
    cb: DWORD,
    lp_reserved: LPWSTR,
    lp_desktop: LPWSTR,
    lp_title: LPWSTR,
    dw_x: DWORD,
    dw_y: DWORD,
    dw_x_size: DWORD,
    dw_y_size: DWORD,
    dw_x_count_chars: DWORD,
    dw_y_count_chars: DWORD,
    dw_fill_attribute: DWORD,
    dw_flags: DWORD,
    w_show_window: WORD,
    cb_reserved2: WORD,
    lp_reserved2: *mut u8,
    h_std_input: HANDLE,
    h_std_output: HANDLE,
    h_std_error: HANDLE,
}

#[repr(C)]
struct PROCESS_INFORMATION {
    h_process: HANDLE,
    h_thread: HANDLE,
    dw_process_id: DWORD,
    dw_thread_id: DWORD,
}

#[repr(C)]
struct JOBOBJECT_BASIC_PROCESS_ID_LIST_BUF {
    number_of_assigned_processes: DWORD,
    number_of_process_ids_in_list: DWORD,
    process_id_list: [usize; 256],
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCommandLineW() -> LPCWSTR;
    fn GetStdHandle(n_std_handle: DWORD) -> HANDLE;
    fn GetConsoleMode(h_console_handle: HANDLE, lp_mode: *mut DWORD) -> BOOL;
    fn WriteConsoleInputW(
        h_console_input: HANDLE,
        lp_buffer: *const INPUT_RECORD,
        n_length: DWORD,
        lp_number_of_events_written: *mut DWORD,
    ) -> BOOL;
    fn PeekConsoleInputW(
        h_console_input: HANDLE,
        lp_buffer: *mut INPUT_RECORD,
        n_length: DWORD,
        lp_number_of_events_read: *mut DWORD,
    ) -> BOOL;
    fn ReadConsoleInputW(
        h_console_input: HANDLE,
        lp_buffer: *mut INPUT_RECORD,
        n_length: DWORD,
        lp_number_of_events_read: *mut DWORD,
    ) -> BOOL;
    fn GetLocalTime(lp_system_time: *mut SYSTEMTIME);
    fn QueryPerformanceCounter(lp_performance_count: *mut i64) -> BOOL;
    fn QueryPerformanceFrequency(lp_frequency: *mut i64) -> BOOL;
    fn GetLocaleInfoEx(
        lp_locale_name: LPCWSTR,
        lc_type: DWORD,
        lp_lc_data: LPWSTR,
        cch_data: i32,
    ) -> i32;
    fn CreateProcessW(
        lp_application_name: LPCWSTR,
        lp_command_line: LPWSTR,
        lp_process_attributes: LPVOID,
        lp_thread_attributes: LPVOID,
        b_inherit_handles: BOOL,
        dw_creation_flags: DWORD,
        lp_environment: LPVOID,
        lp_current_directory: LPCWSTR,
        lp_startup_info: *const STARTUPINFOW,
        lp_process_information: *mut PROCESS_INFORMATION,
    ) -> BOOL;
    fn CreateJobObjectW(lp_job_attributes: LPVOID, lp_name: LPCWSTR) -> HANDLE;
    fn AssignProcessToJobObject(h_job: HANDLE, h_process: HANDLE) -> BOOL;
    fn QueryInformationJobObject(
        h_job: HANDLE,
        job_object_information_class: DWORD,
        lp_job_object_information: LPVOID,
        cb_job_object_information_length: DWORD,
        lp_return_length: *mut DWORD,
    ) -> BOOL;
    fn ResumeThread(h_thread: HANDLE) -> DWORD;
    fn WaitForSingleObject(h_handle: HANDLE, dw_milliseconds: DWORD) -> DWORD;
    fn GetExitCodeProcess(h_process: HANDLE, lp_exit_code: *mut DWORD) -> BOOL;
    fn CloseHandle(h_object: HANDLE) -> BOOL;
    fn GetLastError() -> DWORD;
    fn SetConsoleCtrlHandler(
        handler_routine: Option<unsafe extern "system" fn(DWORD) -> BOOL>,
        add: BOOL,
    ) -> BOOL;
}

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(
        lp_enum_func: unsafe extern "system" fn(HWND, LPARAM) -> BOOL,
        l_param: LPARAM,
    ) -> BOOL;
    fn IsWindowVisible(h_wnd: HWND) -> BOOL;
    fn GetWindowThreadProcessId(h_wnd: HWND, lpdw_process_id: *mut DWORD) -> DWORD;
    fn PostMessageW(h_wnd: HWND, msg: UINT, w_param: WPARAM, l_param: LPARAM) -> BOOL;
}

unsafe extern "system" fn ctrl_handler(ctrl_type: DWORD) -> BOOL {
    if ctrl_type == CTRL_C_EVENT || ctrl_type == CTRL_BREAK_EVENT {
        // Let the child process handle Ctrl+C / Ctrl+Break while TIMEIT waits
        // so TIMEIT can still report elapsed time and the child's exit code.
        TRUE
    } else {
        FALSE
    }
}

fn wide_null(s: &str) -> Vec<WCHAR> {
    let mut v: Vec<WCHAR> = OsString::from(s).encode_wide().collect();
    v.push(0);
    v
}

fn raw_command_line() -> String {
    unsafe {
        let ptr = GetCommandLineW();
        if ptr.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let slice = core::slice::from_raw_parts(ptr, len);
        OsString::from_wide(slice).to_string_lossy().into_owned()
    }
}

/// Strips argv[0] (the executable path, quoted or unquoted) from the raw
/// Windows command line and returns the remaining tail.
fn command_tail(cmdline: &str) -> &str {
    let bytes = cmdline.as_bytes();
    let mut i = 0;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    let mut in_quotes = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            in_quotes = !in_quotes;
        } else if !in_quotes && (b == b' ' || b == b'\t') {
            break;
        }
        i += 1;
    }
    &cmdline[i..]
}

fn locale_char(lc_type: DWORD, default: char) -> char {
    let mut buf = [0u16; 16];
    let n = unsafe { GetLocaleInfoEx(ptr::null(), lc_type, buf.as_mut_ptr(), buf.len() as i32) };
    if n > 1 {
        let s = OsString::from_wide(&buf[..(n as usize - 1)]);
        if let Some(ch) = s.to_string_lossy().chars().next() {
            return ch;
        }
    }
    default
}

fn push_console_enter_key() {
    unsafe {
        let h_in = GetStdHandle(STD_INPUT_HANDLE);
        if h_in.is_null() || h_in == INVALID_HANDLE_VALUE {
            return;
        }
        let mut mode: DWORD = 0;
        if GetConsoleMode(h_in, &mut mode) == 0 {
            // Stdin is redirected (pipe/file/NUL), not a console buffer.
            return;
        }
        let records = [
            INPUT_RECORD {
                event_type: KEY_EVENT,
                _pad: 0,
                event: INPUT_RECORD_EVENT {
                    key_event: KEY_EVENT_RECORD {
                        b_key_down: TRUE,
                        w_repeat_count: 1,
                        w_virtual_key_code: VK_RETURN,
                        w_virtual_scan_code: SCAN_RETURN,
                        u_char: b'\r' as WCHAR,
                        dw_control_key_state: 0,
                    },
                },
            },
            INPUT_RECORD {
                event_type: KEY_EVENT,
                _pad: 0,
                event: INPUT_RECORD_EVENT {
                    key_event: KEY_EVENT_RECORD {
                        b_key_down: FALSE,
                        w_repeat_count: 1,
                        w_virtual_key_code: VK_RETURN,
                        w_virtual_scan_code: SCAN_RETURN,
                        u_char: b'\r' as WCHAR,
                        dw_control_key_state: 0,
                    },
                },
            },
        ];
        let mut written: DWORD = 0;
        let _ = WriteConsoleInputW(h_in, records.as_ptr(), records.len() as DWORD, &mut written);
    }
}

fn consume_unused_console_enter_key() {
    unsafe {
        let h_in = GetStdHandle(STD_INPUT_HANDLE);
        if h_in.is_null() || h_in == INVALID_HANDLE_VALUE {
            return;
        }
        let mut mode: DWORD = 0;
        if GetConsoleMode(h_in, &mut mode) == 0 {
            return;
        }
        let mut buf: [INPUT_RECORD; 2] = core::mem::zeroed();
        let mut read: DWORD = 0;
        if PeekConsoleInputW(h_in, buf.as_mut_ptr(), 2, &mut read) == 0 || read == 0 {
            return;
        }
        let is_our_enter = |rec: &INPUT_RECORD, down: BOOL| -> bool {
            rec.event_type == KEY_EVENT
                && rec.event.key_event.b_key_down == down
                && rec.event.key_event.w_virtual_key_code == VK_RETURN
                && rec.event.key_event.w_virtual_scan_code == SCAN_RETURN
        };
        let to_drop = if read >= 2 && is_our_enter(&buf[0], TRUE) && is_our_enter(&buf[1], FALSE) {
            2
        } else if is_our_enter(&buf[0], TRUE) {
            1
        } else {
            0
        };
        if to_drop > 0 {
            let mut dropped: DWORD = 0;
            let _ = ReadConsoleInputW(h_in, buf.as_mut_ptr(), to_drop, &mut dropped);
        }
    }
}

struct TrackedWindow {
    hwnd: usize,
    keyup_ticks_left: u8,
}

struct WindowKeyState<'a> {
    pids: &'a [DWORD],
    tracked: &'a mut Vec<TrackedWindow>,
}

unsafe extern "system" fn enum_windows_cb(hwnd: HWND, l_param: LPARAM) -> BOOL {
    let state = &mut *(l_param as *mut WindowKeyState);
    if IsWindowVisible(hwnd) == 0 {
        return TRUE;
    }
    let mut pid: DWORD = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid != 0 && state.pids.contains(&pid) {
        let key = hwnd as usize;
        if !state.tracked.iter().any(|w| w.hwnd == key) {
            // Post WM_KEYDOWN first, and delay WM_KEYUP by a few poll ticks so
            // the window's TranslateMessage() can generate and dispatch WM_CHAR
            // while the key is still logically held down.
            let _ = PostMessageW(hwnd, WM_KEYDOWN, VK_RETURN as WPARAM, LPARAM_RETURN_DOWN);
            state.tracked.push(TrackedWindow {
                hwnd: key,
                keyup_ticks_left: 4,
            });
        }
    }
    TRUE
}

fn query_job_pids(h_job: HANDLE, fallback_pid: DWORD, out: &mut Vec<DWORD>) {
    out.clear();
    if !h_job.is_null() {
        let mut buf = JOBOBJECT_BASIC_PROCESS_ID_LIST_BUF {
            number_of_assigned_processes: 0,
            number_of_process_ids_in_list: 0,
            process_id_list: [0; 256],
        };
        let mut ret_len: DWORD = 0;
        let ok = unsafe {
            QueryInformationJobObject(
                h_job,
                JOB_OBJECT_BASIC_PROCESS_ID_LIST,
                (&mut buf as *mut JOBOBJECT_BASIC_PROCESS_ID_LIST_BUF).cast(),
                core::mem::size_of::<JOBOBJECT_BASIC_PROCESS_ID_LIST_BUF>() as DWORD,
                &mut ret_len,
            )
        };
        if ok != 0 || buf.number_of_process_ids_in_list > 0 {
            let count = (buf.number_of_process_ids_in_list as usize)
                .min(buf.process_id_list.len());
            for &pid in &buf.process_id_list[..count] {
                out.push(pid as DWORD);
            }
        }
    }
    if !out.contains(&fallback_pid) {
        out.push(fallback_pid);
    }
}

fn post_enter_to_job_windows(
    h_job: HANDLE,
    fallback_pid: DWORD,
    tracked: &mut Vec<TrackedWindow>,
    pids: &mut Vec<DWORD>,
) {
    for w in tracked.iter_mut() {
        if w.keyup_ticks_left > 0 {
            w.keyup_ticks_left -= 1;
            if w.keyup_ticks_left == 0 {
                unsafe {
                    let _ = PostMessageW(w.hwnd as HWND, WM_KEYUP, VK_RETURN as WPARAM, LPARAM_RETURN_UP);
                }
            }
        }
    }
    query_job_pids(h_job, fallback_pid, pids);
    let mut state = WindowKeyState { pids, tracked };
    unsafe {
        let _ = EnumWindows(enum_windows_cb, (&mut state as *mut WindowKeyState) as LPARAM);
    }
}

fn local_time() -> SYSTEMTIME {
    let mut st = SYSTEMTIME {
        w_year: 0,
        w_month: 0,
        w_day_of_week: 0,
        w_day: 0,
        w_hour: 0,
        w_minute: 0,
        w_second: 0,
        w_milliseconds: 0,
    };
    unsafe {
        GetLocalTime(&mut st);
    }
    st
}

fn qpc_now() -> i64 {
    let mut v: i64 = 0;
    unsafe {
        QueryPerformanceCounter(&mut v);
    }
    v
}

fn qpc_freq() -> i64 {
    let mut f: i64 = 1;
    unsafe {
        QueryPerformanceFrequency(&mut f);
    }
    if f <= 0 { 1 } else { f }
}

fn print_usage() {
    print!(
        "Runs a command and shows how long it took.\r\n\
         \r\n\
         TIMEIT [/K] command [arguments]\r\n\
         TIMEIT /?\r\n\
         \r\n\
         \x20 /K  Put Enter in the keyboard buffer first (and post Enter to any\r\n\
         \x20     window opened by the command), so a program that waits for a\r\n\
         \x20     key at its end finishes without one.\r\n\
         \x20 /?  Show this help.\r\n\
         \r\n\
         The command runs through COMSPEC /C, so DIR and batch files work.\r\n\
         Prints the command, start, end and elapsed time; the exit code\r\n\
         is the command's, for IF ERRORLEVEL.\r\n"
    );
    let _ = io::stdout().flush();
}

fn format_hms(hours: u64, minutes: u64, seconds: u64, hundredths: u64, tsep: char, dsep: char) -> String {
    format!("{hours}{tsep}{minutes:02}{tsep}{seconds:02}{dsep}{hundredths:02}")
}

fn run_comspec(comspec: &str, command: &str, auto_key: bool) -> Result<DWORD, DWORD> {
    let is_cmd = comspec
        .rsplit(|c| c == '\\' || c == '/')
        .next()
        .map(|name| name.eq_ignore_ascii_case("cmd.exe") || name.eq_ignore_ascii_case("cmd"))
        .unwrap_or(false);

    let full_cmdline = if is_cmd {
        // /S tells cmd.exe to strip exactly one pair of outer quotes and
        // execute the inner command verbatim, preserving internal quotes.
        format!("\"{comspec}\" /S /C \"{command}\"")
    } else {
        format!("\"{comspec}\" /C {command}")
    };

    let app_w = wide_null(comspec);
    let mut cmd_w = wide_null(&full_cmdline);

    let mut si: STARTUPINFOW = unsafe { core::mem::zeroed() };
    si.cb = core::mem::size_of::<STARTUPINFOW>() as DWORD;
    let mut pi: PROCESS_INFORMATION = unsafe { core::mem::zeroed() };

    let flags = if auto_key { CREATE_SUSPENDED } else { 0 };
    let ok = unsafe {
        CreateProcessW(
            app_w.as_ptr(),
            cmd_w.as_mut_ptr(),
            ptr::null_mut(),
            ptr::null_mut(),
            TRUE,
            flags,
            ptr::null_mut(),
            ptr::null(),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        return Err(unsafe { GetLastError() });
    }

    let mut h_job: HANDLE = ptr::null_mut();
    if auto_key {
        unsafe {
            h_job = CreateJobObjectW(ptr::null_mut(), ptr::null());
            if !h_job.is_null() {
                if AssignProcessToJobObject(h_job, pi.h_process) == 0 {
                    CloseHandle(h_job);
                    h_job = ptr::null_mut();
                }
            }
            ResumeThread(pi.h_thread);
        }
    }

    unsafe {
        if auto_key {
            let mut tracked_windows: Vec<TrackedWindow> = Vec::new();
            let mut pids: Vec<DWORD> = Vec::new();
            loop {
                let w = WaitForSingleObject(pi.h_process, 10);
                if w != WAIT_TIMEOUT {
                    break;
                }
                post_enter_to_job_windows(h_job, pi.dw_process_id, &mut tracked_windows, &mut pids);
            }
            if !tracked_windows.is_empty() {
                consume_unused_console_enter_key();
            }
            if !h_job.is_null() {
                CloseHandle(h_job);
            }
        } else {
            WaitForSingleObject(pi.h_process, INFINITE);
        }
        let mut exit_code: DWORD = 0;
        GetExitCodeProcess(pi.h_process, &mut exit_code);
        CloseHandle(pi.h_thread);
        CloseHandle(pi.h_process);
        Ok(exit_code)
    }
}

fn main() {
    let raw = raw_command_line();
    let mut rest = command_tail(&raw);
    let mut auto_key = false;

    loop {
        rest = rest.trim_start_matches(|c| c == ' ' || c == '\t');
        if rest.is_empty() {
            print_usage();
            std::process::exit(1);
        }
        let bytes = rest.as_bytes();
        let is_switch_boundary = bytes.len() == 2
            || (bytes.len() > 2 && (bytes[2] == b' ' || bytes[2] == b'\t'));
        if bytes.len() >= 2 && bytes[0] == b'/' && is_switch_boundary {
            match bytes[1] {
                b'?' => {
                    print_usage();
                    std::process::exit(0);
                }
                b'k' | b'K' => {
                    auto_key = true;
                    rest = &rest[2..];
                    continue;
                }
                _ => break,
            }
        }
        break;
    }

    let command = rest.trim_end_matches(|c| c == ' ' || c == '\t');
    let comspec = match std::env::var("COMSPEC") {
        Ok(val) if !val.trim().is_empty() => val,
        _ => {
            eprintln!("TIMEIT: COMSPEC is not set");
            std::process::exit(1);
        }
    };

    let time_sep = locale_char(LOCALE_STIME, ':');
    let dec_sep = locale_char(LOCALE_SDECIMAL, '.');

    unsafe {
        let _ = SetConsoleCtrlHandler(Some(ctrl_handler), TRUE);
    }

    if auto_key {
        push_console_enter_key();
    }

    let freq = qpc_freq();
    let start_local = local_time();
    let start_qpc = qpc_now();

    let exit_code = match run_comspec(&comspec, command, auto_key) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("TIMEIT: cannot run COMSPEC, Windows error {err}");
            std::process::exit(1);
        }
    };

    let end_qpc = qpc_now();
    let end_local = local_time();

    let ticks = (end_qpc - start_qpc).max(0) as u128;
    let total_hundredths = ((ticks * 100) + (freq as u128 / 2)) / (freq as u128);
    let hundredths = (total_hundredths % 100) as u64;
    let total_secs = (total_hundredths / 100) as u64;
    let seconds = total_secs % 60;
    let total_mins = total_secs / 60;
    let minutes = total_mins % 60;
    let hours = total_mins / 60;

    let start_str = format_hms(
        start_local.w_hour as u64,
        start_local.w_minute as u64,
        start_local.w_second as u64,
        (start_local.w_milliseconds / 10) as u64,
        time_sep,
        dec_sep,
    );
    let end_str = format_hms(
        end_local.w_hour as u64,
        end_local.w_minute as u64,
        end_local.w_second as u64,
        (end_local.w_milliseconds / 10) as u64,
        time_sep,
        dec_sep,
    );
    let elapsed_str = format_hms(hours, minutes, seconds, hundredths, time_sep, dec_sep);

    print!(
        "Command  {command}\r\n\
         Start    {start_str}\r\n\
         End      {end_str}\r\n\
         Elapsed  {elapsed_str}\r\n"
    );
    let _ = io::stdout().flush();

    std::process::exit(exit_code as i32);
}
