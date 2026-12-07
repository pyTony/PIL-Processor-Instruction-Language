//! Portable interactive CP/M 2.2 CLI runner for `pil-z80`, supporting live
//! raw terminal I/O, piped stdin, host drive folders, user areas, and the CCP shell.
use std::collections::VecDeque;
use std::env;
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal;

use pil_z80::console::{
    keymap_bytes, map_input_char, translate_output_byte, BackspaceMode, Charset, CpmConsole,
    KeymapMode, SpecialKey,
};
use pil_z80::cpm::{CpmMachine, StopReason};
use pil_z80::cpu::CpuModel;
use pil_z80::shell::{print_summary, CpmShell};

#[cfg(windows)]
fn enable_windows_vt() {
    const STD_OUTPUT_HANDLE: i32 = -11;
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;
    extern "system" {
        fn GetStdHandle(n_std_handle: i32) -> isize;
        fn GetConsoleMode(h_console_handle: isize, lp_mode: *mut u32) -> i32;
        fn SetConsoleMode(h_console_handle: isize, dw_mode: u32) -> i32;
    }
    unsafe {
        let handle = GetStdHandle(STD_OUTPUT_HANDLE);
        if handle == 0 || handle == -1 {
            return;
        }
        let mut mode = 0u32;
        if GetConsoleMode(handle, &mut mode) != 0 {
            let _ = SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
        }
    }
}

#[cfg(not(windows))]
fn enable_windows_vt() {}

struct RawModeGuard(bool);

impl RawModeGuard {
    fn acquire(tty: bool) -> Self {
        if tty && terminal::enable_raw_mode().is_ok() {
            Self(true)
        } else {
            Self(false)
        }
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        if self.0 {
            let _ = terminal::disable_raw_mode();
        }
    }
}

struct HostConsole {
    is_tty: bool,
    _raw_guard: RawModeGuard,
    charset: Charset,
    backspace: BackspaceMode,
    keymap: KeymapMode,
    mask: u8,
    esc_state: u8,
    buf: VecDeque<u8>,
    pipe_eof: bool,
    eof_reads: usize,
    quit: bool,
    idle_secs: f64,
    last_poll: Option<Instant>,
    history: Vec<String>,
    out_buf: String,
}

impl HostConsole {
    fn new(charset: Charset, backspace: BackspaceMode) -> Self {
        let is_tty = io::stdin().is_terminal() && io::stdout().is_terminal();
        if is_tty {
            enable_windows_vt();
        }
        let raw_guard = RawModeGuard::acquire(is_tty);
        Self {
            is_tty,
            _raw_guard: raw_guard,
            charset,
            backspace,
            keymap: KeymapMode::Ws,
            mask: if charset == Charset::Cp437 { 0xff } else { 0x7f },
            esc_state: 0,
            buf: VecDeque::new(),
            pipe_eof: false,
            eof_reads: 0,
            quit: false,
            idle_secs: 0.0,
            last_poll: None,
            history: Vec::new(),
            out_buf: String::new(),
        }
    }

    fn effective_backspace(&self) -> u8 {
        if self.keymap == KeymapMode::Bbc3 {
            0x7f
        } else {
            self.backspace.byte()
        }
    }

    fn push_key_event(&mut self, ev: KeyEvent) {
        if ev.kind != KeyEventKind::Press {
            return;
        }
        let ctrl = ev.modifiers.contains(KeyModifiers::CONTROL);
        match ev.code {
            KeyCode::F(12) => {
                self.quit = true;
            }
            KeyCode::Char(']') if ctrl => {
                self.quit = true;
            }
            KeyCode::Char(c) if ctrl => {
                let lower = c.to_ascii_lowercase();
                if lower.is_ascii_lowercase() {
                    self.buf.push_back((lower as u8) - b'a' + 1);
                } else if c == '[' {
                    self.buf.push_back(0x1b);
                } else if c == '\\' {
                    self.buf.push_back(0x1c);
                } else if c == '^' {
                    self.buf.push_back(0x1e);
                } else if c == '_' {
                    self.buf.push_back(0x1f);
                }
            }
            KeyCode::Char(c) => {
                self.buf.push_back(map_input_char(c, self.charset));
            }
            KeyCode::Enter => self.buf.push_back(0x0d),
            KeyCode::Tab => self.buf.push_back(0x09),
            KeyCode::Esc => self.buf.push_back(0x1b),
            KeyCode::Backspace => self.buf.push_back(self.effective_backspace()),
            KeyCode::Up => self.buf.extend(keymap_bytes(self.keymap, SpecialKey::Up)),
            KeyCode::Down => self.buf.extend(keymap_bytes(self.keymap, SpecialKey::Down)),
            KeyCode::Left => self.buf.extend(keymap_bytes(self.keymap, SpecialKey::Left)),
            KeyCode::Right => self.buf.extend(keymap_bytes(self.keymap, SpecialKey::Right)),
            KeyCode::Home => self.buf.extend(keymap_bytes(self.keymap, SpecialKey::Home)),
            KeyCode::End => self.buf.extend(keymap_bytes(self.keymap, SpecialKey::End)),
            KeyCode::PageUp => self.buf.extend(keymap_bytes(self.keymap, SpecialKey::PageUp)),
            KeyCode::PageDown => self.buf.extend(keymap_bytes(self.keymap, SpecialKey::PageDown)),
            KeyCode::Delete => self.buf.extend(keymap_bytes(self.keymap, SpecialKey::Delete)),
            KeyCode::Insert => self.buf.extend(keymap_bytes(self.keymap, SpecialKey::Insert)),
            _ => {}
        }
    }

    fn poll_tty(&mut self, timeout: Duration) {
        if !self.is_tty {
            return;
        }
        while let Ok(true) = event::poll(timeout) {
            match event::read() {
                Ok(Event::Key(ev)) => self.push_key_event(ev),
                Ok(_) => {}
                Err(_) => break,
            }
            if !self.buf.is_empty() || self.quit {
                break;
            }
        }
    }

    fn fill_pipe(&mut self) -> bool {
        if self.pipe_eof {
            return false;
        }
        let mut raw = [0u8; 256];
        let mut stdin = io::stdin().lock();
        match stdin.read(&mut raw) {
            Ok(0) | Err(_) => {
                self.pipe_eof = true;
                false
            }
            Ok(n) => {
                let text = String::from_utf8_lossy(&raw[..n]);
                for ch in text.chars() {
                    if ch == '\n' {
                        self.buf.push_back(0x0d);
                    } else if ch != '\r' && ch != '\u{feff}' {
                        self.buf.push_back(map_input_char(ch, self.charset));
                    }
                }
                !self.buf.is_empty()
            }
        }
    }

    fn redraw_line_tail(&mut self, buf: &[u8], pos: usize, old_len: usize) {
        self.write_bytes(&buf[pos..]);
        let extra = old_len.saturating_sub(buf.len());
        for _ in 0..extra {
            self.write_byte(b' ');
        }
        for _ in 0..(buf.len() + extra).saturating_sub(pos) {
            self.write_byte(0x08);
        }
        self.flush();
    }

    fn replace_edited_line(&mut self, buf: &mut Vec<u8>, pos: &mut usize, next: Vec<u8>) {
        for _ in 0..*pos {
            self.write_byte(0x08);
        }
        let old = buf.len();
        *buf = next;
        self.write_bytes(buf);
        let gap = old.saturating_sub(buf.len());
        for _ in 0..gap {
            self.write_byte(b' ');
        }
        for _ in 0..gap {
            self.write_byte(0x08);
        }
        *pos = buf.len();
        self.flush();
    }
}

impl CpmConsole for HostConsole {
    fn write_byte(&mut self, b: u8) {
        let ch = translate_output_byte(b, self.mask, self.charset, &mut self.esc_state);
        self.out_buf.push(ch);
        if self.esc_state == 0 {
            self.flush();
        }
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            let ch = translate_output_byte(b, self.mask, self.charset, &mut self.esc_state);
            self.out_buf.push(ch);
        }
        if self.esc_state == 0 {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if !self.out_buf.is_empty() {
            let mut stdout = io::stdout().lock();
            let _ = stdout.write_all(self.out_buf.as_bytes());
            let _ = stdout.flush();
            self.out_buf.clear();
        } else {
            let _ = io::stdout().flush();
        }
    }

    fn has_input(&mut self) -> bool {
        if !self.buf.is_empty() {
            return true;
        }
        if !self.is_tty {
            return false;
        }
        let now = Instant::now();
        if let Some(prev) = self.last_poll {
            if now.duration_since(prev) < Duration::from_millis(1) {
                return false;
            }
        }
        self.last_poll = Some(now);
        self.poll_tty(Duration::ZERO);
        !self.buf.is_empty()
    }

    fn read_byte(&mut self) -> Option<u8> {
        if let Some(b) = self.buf.pop_front() {
            return Some(b);
        }
        self.flush();
        let started = Instant::now();
        if self.is_tty {
            while self.buf.is_empty() && !self.quit {
                self.poll_tty(Duration::from_millis(50));
            }
            self.idle_secs += started.elapsed().as_secs_f64();
            return if self.quit { None } else { self.buf.pop_front() };
        }
        let ok = self.fill_pipe();
        self.idle_secs += started.elapsed().as_secs_f64();
        if ok {
            self.eof_reads = 0;
            self.buf.pop_front()
        } else {
            self.eof_reads += 1;
            if self.eof_reads > 50 {
                self.quit = true;
            }
            None
        }
    }

    fn read_line(&mut self, max_len: usize, echo: bool) -> Option<Vec<u8>> {
        if !self.is_tty {
            let mut buf = Vec::new();
            loop {
                let Some(b) = self.read_byte() else {
                    return if buf.is_empty() { None } else { Some(buf) };
                };
                if b == 0x0d || b == 0x0a {
                    return Some(buf);
                }
                if buf.len() < max_len && b >= 0x20 {
                    buf.push(b);
                }
            }
        }

        let mut buf: Vec<u8> = Vec::new();
        let mut pos = 0usize;
        let mut hist_idx = self.history.len();
        let saved_keymap = self.keymap;
        loop {
            let Some(ch) = self.read_byte() else {
                return None;
            };
            if self.quit {
                return None;
            }
            match ch {
                0x0d | 0x0a => {
                    if echo {
                        self.write_str("\r\n");
                        self.flush();
                    }
                    let text: String = buf.iter().map(|&b| char::from(b)).collect();
                    if !text.trim().is_empty() {
                        self.history.push(text);
                    }
                    self.keymap = saved_keymap;
                    return Some(buf);
                }
                0x08 | 0x7f => {
                    if pos > 0 {
                        let old = buf.len();
                        pos -= 1;
                        buf.remove(pos);
                        if echo {
                            self.write_byte(0x08);
                            self.redraw_line_tail(&buf, pos, old);
                        }
                    }
                }
                0x07 => {
                    if pos < buf.len() {
                        let old = buf.len();
                        buf.remove(pos);
                        if echo {
                            self.redraw_line_tail(&buf, pos, old);
                        }
                    }
                }
                0x13 => {
                    if pos > 0 {
                        pos -= 1;
                        if echo {
                            self.write_byte(0x08);
                            self.flush();
                        }
                    }
                }
                0x04 => {
                    if pos < buf.len() {
                        let b = buf[pos];
                        pos += 1;
                        if echo {
                            self.write_byte(b);
                            self.flush();
                        }
                    }
                }
                0x11 => {
                    if let Some(k) = self.read_byte() {
                        match k {
                            0x13 | b's' | b'S' => {
                                if echo {
                                    for _ in 0..pos {
                                        self.write_byte(0x08);
                                    }
                                    self.flush();
                                }
                                pos = 0;
                            }
                            0x04 | b'd' | b'D' => {
                                if echo && pos < buf.len() {
                                    self.write_bytes(&buf[pos..]);
                                    self.flush();
                                }
                                pos = buf.len();
                            }
                            _ => {}
                        }
                    }
                }
                0x05 if echo && !self.history.is_empty() && hist_idx > 0 => {
                    hist_idx -= 1;
                    let slice = self.history[hist_idx].as_bytes();
                    let next = slice[..slice.len().min(max_len)].to_vec();
                    self.replace_edited_line(&mut buf, &mut pos, next);
                }
                0x18 if echo && hist_idx + 1 < self.history.len() => {
                    hist_idx += 1;
                    let slice = self.history[hist_idx].as_bytes();
                    let next = slice[..slice.len().min(max_len)].to_vec();
                    self.replace_edited_line(&mut buf, &mut pos, next);
                }
                0x15 | 0x18 => {
                    if echo {
                        self.replace_edited_line(&mut buf, &mut pos, Vec::new());
                    } else {
                        buf.clear();
                        pos = 0;
                    }
                }
                _ => {
                    if buf.len() < max_len && ch >= 0x20 {
                        let old = buf.len();
                        buf.insert(pos, ch);
                        if echo {
                            self.write_byte(ch);
                            pos += 1;
                            if pos < buf.len() {
                                self.redraw_line_tail(&buf, pos, old + 1);
                            } else {
                                self.flush();
                            }
                        } else {
                            pos += 1;
                        }
                    }
                }
            }
        }
    }

    fn set_mask(&mut self, mask: u8) {
        self.mask = mask;
    }

    fn mask(&self) -> u8 {
        self.mask
    }

    fn set_keymap(&mut self, mode: KeymapMode) {
        self.keymap = mode;
    }

    fn set_backspace(&mut self, mode: BackspaceMode) {
        self.backspace = mode;
    }

    fn is_tty(&self) -> bool {
        self.is_tty
    }

    fn take_quit(&mut self) -> bool {
        let q = self.quit;
        self.quit = false;
        q
    }

    fn idle_secs(&self) -> f64 {
        self.idle_secs
    }

    fn reset_idle(&mut self) {
        self.idle_secs = 0.0;
    }
}

fn parse_drive_arg(spec: &str) -> Result<(u8, PathBuf), String> {
    let (lhs, rhs) = spec.split_once('=').ok_or("--drive expects LETTER=PATH")?;
    let trimmed = lhs.trim().trim_end_matches(':');
    if trimmed.len() != 1 {
        return Err("--drive expects single drive letter A..P".into());
    }
    let ch = trimmed.as_bytes()[0].to_ascii_uppercase();
    if !(b'A'..=b'P').contains(&ch) || rhs.is_empty() {
        return Err("--drive expects LETTER=PATH with drive A..P".into());
    }
    Ok((ch - b'A', PathBuf::from(rhs)))
}

fn locate_program_drive_user(
    machine: &mut CpmMachine,
    prog: &str,
) -> Result<(u8, u8), String> {
    let abs_prog = fs::canonicalize(prog).unwrap_or_else(|_| PathBuf::from(prog));
    let pdir = abs_prog
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();

    for idx in 0..16u8 {
        let Some(base) = machine.drives[usize::from(idx)].as_ref() else {
            continue;
        };
        let abs_base = fs::canonicalize(base).unwrap_or_else(|_| base.clone());
        if pdir == abs_base {
            return Ok((idx, 0));
        }
        if let (Some(parent), Some(tail)) = (pdir.parent(), pdir.file_name().and_then(|s| s.to_str())) {
            if parent == abs_base && abs_base.join("0").is_dir() {
                if let Ok(u) = tail.parse::<u8>() {
                    if u < 16 {
                        return Ok((idx, u));
                    }
                }
            }
        }
    }

    for idx in 0..16u8 {
        if machine.drives[usize::from(idx)].is_none() {
            machine.mount_drive(idx, &pdir)?;
            return Ok((idx, 0));
        }
    }
    Ok((0, 0))
}

fn main() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let mut dir: Option<PathBuf> = None;
    let mut disk_root: Option<PathBuf> = None;
    let mut drive_mounts: Vec<(u8, PathBuf)> = Vec::new();
    let mut charset = Charset::Ascii;
    let mut backspace = BackspaceMode::Bs;
    let mut startup: Option<PathBuf> = None;
    let mut color_mode = "auto".to_string();
    let mut cpu_model = CpuModel::Z80;
    let mut command_line: Option<String> = None;
    let mut show_time = false;
    let mut speed_mhz: Option<f64> = None;
    let mut ref_mhz = 4.0f64;
    let mut max_steps = 10_000_000_000u64;
    let mut program: Option<String> = None;
    let mut prog_args: Vec<String> = Vec::new();

    while let Some(arg) = args.next() {
        if program.is_some() {
            prog_args.push(arg);
            continue;
        }
        match arg.as_str() {
            "--dir" | "-dir" => {
                dir = Some(PathBuf::from(args.next().ok_or("--dir needs a path")?));
            }
            "--disk" | "-disk" => {
                disk_root = Some(PathBuf::from(args.next().ok_or("--disk needs a path")?));
            }
            "--drive" | "-drive" => {
                let spec = args.next().ok_or("--drive needs LETTER=PATH")?;
                drive_mounts.push(parse_drive_arg(&spec)?);
            }
            "--charset" | "-charset" => {
                let val = args.next().ok_or("--charset needs fi or cp437")?;
                charset = match val.as_str() {
                    "fi" => Charset::Fi,
                    "cp437" => Charset::Cp437,
                    _ => return Err("unknown --charset (expected fi or cp437)".into()),
                };
            }
            "--backspace" | "-backspace" => {
                let val = args.next().ok_or("--backspace needs bs or del")?;
                backspace = match val.as_str() {
                    "bs" => BackspaceMode::Bs,
                    "del" => BackspaceMode::Del,
                    _ => return Err("unknown --backspace (expected bs or del)".into()),
                };
            }
            "--startup" | "-startup" => {
                startup = Some(PathBuf::from(args.next().ok_or("--startup needs a file")?));
            }
            "--color" | "-color" => {
                color_mode = args.next().ok_or("--color needs auto, on, or off")?;
            }
            "--cpu" | "-cpu" => {
                let val = args.next().ok_or("--cpu needs z80 or z180")?;
                cpu_model = match val.to_ascii_lowercase().as_str() {
                    "z80" => CpuModel::Z80,
                    "z180" => CpuModel::Z180,
                    _ => return Err("unknown --cpu (expected z80 or z180)".into()),
                };
            }
            "-c" | "--command" => {
                command_line = Some(args.next().ok_or("-c needs a command string")?);
            }
            "--time" | "-time" => show_time = true,
            "--speed" | "-speed" => {
                let val = args.next().ok_or("--speed needs MHz or full")?;
                if val.eq_ignore_ascii_case("full") {
                    speed_mhz = None;
                } else {
                    let mhz: f64 = val.parse().map_err(|e| format!("bad --speed: {e}"))?;
                    speed_mhz = Some(mhz);
                }
            }
            "--mhz" | "-mhz" => {
                let val = args.next().ok_or("--mhz needs a number")?;
                ref_mhz = val.parse().map_err(|e| format!("bad --mhz: {e}"))?;
            }
            "--max-steps" => {
                max_steps = args
                    .next()
                    .ok_or("--max-steps needs an integer")?
                    .parse()
                    .map_err(|e| format!("bad --max-steps: {e}"))?;
            }
            "--help" | "-h" => {
                println!(
                    "Usage: pil_cpm [OPTIONS] [PROGRAM [ARGS...]]\n\
                     \n\
                     Omit PROGRAM to open the interactive CP/M 2.2 shell.\n\
                     Options:\n\
                       --dir DIR           Host directory for drive A:\n\
                       --disk DIR          Directory with A..P subfolders (default ./disks)\n\
                       --drive X=DIR       Map drive letter X (A..P) to DIR\n\
                       --charset fi|cp437  7-bit ISO 646-FI or CP437 output mapping\n\
                       --backspace bs|del  Backspace sends ^H (bs) or 7Fh (del)\n\
                       --startup FILE      Run startup commands before prompt\n\
                       --color auto|on|off ANSI colour in shell output\n\
                       --cpu z80|z180      CPU model (z180 adds MLT/TST/IN0/OUT0/SLP/MMU)\n\
                       -c, --command CMDS  Run semicolon-separated shell commands and exit\n\
                       --time              Print run timing after each program\n\
                       --speed MHz|full    Throttle Z80 clock speed\n\
                       --mhz MHz           Reference clock for timing (default 4.0)\n\
                       --max-steps N       Instruction limit per run"
                );
                return Ok(());
            }
            _ => program = Some(arg),
        }
    }

    if disk_root.is_none() && dir.is_none() && drive_mounts.is_empty() && program.is_none() {
        let default_disks = Path::new("disks");
        if default_disks.is_dir() {
            disk_root = Some(default_disks.to_path_buf());
        } else {
            dir = Some(PathBuf::from("."));
        }
    }

    let console = Box::new(HostConsole::new(charset, backspace));
    let mut machine = CpmMachine::with_console(console);
    machine.set_cpu_model(cpu_model);
    machine.speed_mhz = speed_mhz;
    machine.ref_mhz = ref_mhz;

    if let Some(root) = disk_root {
        machine.mount_disk_root(root)?;
    }
    if let Some(d) = dir {
        machine.mount_drive(0, d)?;
    }
    for (idx, path) in drive_mounts {
        machine.mount_drive(idx, path)?;
    }
    if machine.drives.iter().all(|d| d.is_none()) && program.is_none() {
        machine.mount_drive(0, ".")?;
    }

    let mut start_drive = 0u8;
    let mut start_user = 0u8;
    if let Some(ref prog) = program {
        let (d, u) = locate_program_drive_user(&mut machine, prog)?;
        start_drive = d;
        start_user = u;
    }
    machine.select_drive(start_drive);
    machine.set_user(start_user);

    let color = match color_mode.as_str() {
        "on" => true,
        "off" => false,
        _ => env::var_os("NO_COLOR").is_none() && io::stdout().is_terminal(),
    };

    if let Some(prog) = program {
        let stem = Path::new(&prog)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_uppercase();
        if stem.starts_with("BBC") {
            machine.console.set_keymap(KeymapMode::Bbc);
        } else {
            machine.console.set_keymap(KeymapMode::Ws);
        }
        machine.load_host_command(&prog, &prog_args.join(" "))?;
        let summary = machine.run(max_steps);
        if show_time || summary.reason != StopReason::WarmBoot {
            print_summary(&summary, ref_mhz);
        }
        return Ok(());
    }

    let mut shell = CpmShell::new(machine);
    shell.timing = show_time;
    shell.color = color;
    shell.startup = startup;
    shell.max_steps = max_steps;

    if let Some(cmds) = command_line {
        shell.run_line(&cmds);
        shell.machine.console.write_str("\r\n");
        shell.machine.console.flush();
    } else {
        shell.run_shell();
    }
    Ok(())
}
