//! Built-in CP/M 2.2 command processor (CCP) shell refactored from `z80-cpm`.
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::ansi::AnsiScreen;
use crate::console::{Charset, KeymapMode};
use crate::cpm::{find_case_insensitive, parse_path_entry, CpmMachine, CpmRunSummary, StopReason};
use crate::cpu::CpuModel;

const CTRL_Z: u8 = 0x1a;

pub struct CpmShell {
    pub machine: CpmMachine,
    pub timing: bool,
    last_summary: Option<CpmRunSummary>,
    pub color: bool,
    pub path: Vec<String>,
    pub aliases: HashMap<String, String>,
    pub keymode: KeymapMode,
    pub startup: Option<PathBuf>,
    pub max_steps: u64,
    expanding: HashSet<String>,
}

impl CpmShell {
    pub fn new(machine: CpmMachine) -> Self {
        Self {
            machine,
            timing: false,
            last_summary: None,
            color: false,
            path: vec!["$0:".into(), "A0:".into()],
            aliases: HashMap::new(),
            keymode: KeymapMode::Auto,
            startup: None,
            max_steps: 10_000_000_000,
            expanding: HashSet::new(),
        }
    }

    fn print_text(&mut self, s: &str) {
        self.machine.console.write_str(s);
        self.machine.console.flush();
    }

    fn color_text(&self, code: &str, text: &str) -> String {
        if self.color {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    pub fn run_startup(&mut self) -> bool {
        let lines = if let Some(ref path) = self.startup {
            match fs::read_to_string(path) {
                Ok(s) => s.lines().map(str::to_string).collect::<Vec<_>>(),
                Err(e) => {
                    let msg = format!("\r\nStartup file error: {e}");
                    self.print_text(&msg);
                    return true;
                }
            }
        } else if let Some(dir) = self.machine.drive_dir(0, 0) {
            if let Some(found) = find_case_insensitive(&dir, "STARTUP.CPM") {
                fs::read_to_string(found)
                    .map(|s| s.lines().map(str::to_string).collect::<Vec<_>>())
                    .unwrap_or_default()
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        for line in lines {
            if !self.run_line(&line) {
                return false;
            }
        }
        true
    }

    pub fn run_shell(&mut self) {
        let banner = format!(
            "\r\n{} - type HELP for commands",
            self.color_text("1", "CP/M 2.2 on PIL-Z80")
        );
        self.print_text(&banner);

        let outside = self.machine.drive_files_outside_user_areas();
        for (letter, names) in outside {
            let preview: Vec<_> = names.iter().take(5).cloned().collect();
            let more = if names.len() > 5 { " ..." } else { "" };
            let plural = if names.len() == 1 { "" } else { "s" };
            let msg = format!(
                "\r\n{}",
                self.color_text(
                    "31",
                    &format!(
                        "{letter}: {} file{plural} outside user-area folders, not visible: {}{more}",
                        names.len(),
                        preview.join(" ")
                    )
                )
            );
            self.print_text(&msg);
        }

        if !self.run_startup() {
            return;
        }

        loop {
            let prompt_label = format!(
                "{}{}",
                (b'A' + self.machine.current_drive) as char,
                self.machine.user
            );
            let prompt = format!("\r\n{}>", self.color_text("32", &prompt_label));
            self.print_text(&prompt);

            let Some(raw) = self.machine.console.read_line(255, true) else {
                break;
            };
            if self.machine.console.take_quit() {
                break;
            }
            let cleaned: String = raw
                .into_iter()
                .filter(|&b| b >= 0x20)
                .map(char::from)
                .collect();
            if !self.run_line(&cleaned) {
                break;
            }
        }
    }

    pub fn run_line(&mut self, line: &str) -> bool {
        let trimmed = line.trim();
        if trimmed.to_ascii_uppercase().starts_with("ALIAS") {
            return self.run_command(trimmed);
        }
        for part in trimmed.split(';') {
            if !self.run_command(part) {
                return false;
            }
        }
        true
    }

    pub fn run_command(&mut self, text: &str) -> bool {
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            return true;
        }
        let words: Vec<&str> = trimmed.split_whitespace().collect();
        let cmd_upper = words[0].to_ascii_uppercase();
        if let Some(alias_val) = self.aliases.get(&cmd_upper).cloned() {
            if !self.expanding.contains(&cmd_upper) {
                self.expanding.insert(cmd_upper.clone());
                let rest = words[1..].join(" ");
                let expanded = if rest.is_empty() {
                    alias_val
                } else {
                    format!("{alias_val} {rest}")
                };
                let cont = self.run_line(&expanded);
                self.expanding.remove(&cmd_upper);
                return cont;
            }
        }

        let args = &words[1..];
        if let Some((opt_drive, opt_user, opt_prog)) = parse_du_prefix(&cmd_upper) {
            if opt_prog.is_none() {
                if let Some(u) = opt_user {
                    if u >= 16 {
                        self.print_error("User area must be 0..15");
                        return true;
                    }
                }
                if let Some(d) = opt_drive {
                    if self.machine.drives[usize::from(d)].is_none() {
                        let ch = (b'A' + d) as char;
                        self.print_error(&format!("BDOS Err On {ch}: Select"));
                        return true;
                    }
                    self.machine.select_drive(d);
                }
                if let Some(u) = opt_user {
                    self.machine.set_user(u);
                }
                return true;
            }
            if let Some(u) = opt_user {
                if u < 16 {
                    let saved_user = self.machine.user;
                    let saved_drive = self.machine.current_drive;
                    self.machine.set_user(u);
                    let prog_spec = match opt_drive {
                        Some(d) => format!("{}:{}", (b'A' + d) as char, opt_prog.unwrap_or("")),
                        None => opt_prog.unwrap_or("").to_string(),
                    };
                    self.run_transient(&prog_spec, args);
                    self.machine.set_user(saved_user);
                    self.machine.select_drive(saved_drive);
                    return true;
                }
            }
        }

        match cmd_upper.as_str() {
            "EXIT" | "BYE" | "QUIT" => return false,
            "HELP" | "?" => self.cmd_help(args.first().copied()),
            "DIR" => self.cmd_dir(args.first().copied()),
            "ERA" if !args.is_empty() => self.cmd_era(args[0]),
            "REN" if !args.is_empty() => self.cmd_ren(args[0]),
            "COPY" | "CP" if !args.is_empty() => {
                self.cmd_copy(args[0], args.get(1).copied().unwrap_or(""))
            }
            "TYPE" if !args.is_empty() => self.cmd_type(args[0]),
            "USER" if !args.is_empty() => {
                if let Ok(u) = args[0].parse::<u8>() {
                    if u < 16 {
                        self.machine.set_user(u);
                    } else {
                        self.print_error("USER must be 0..15");
                    }
                }
            }
            "PATH" => self.cmd_path(args),
            "PLAY" => self.cmd_play(args),
            "ALIAS" => self.cmd_alias(args, trimmed.get(5..).unwrap_or("")),
            "UNALIAS" if !args.is_empty() => {
                self.aliases.remove(&args[0].to_ascii_uppercase());
            }
            "CPU" => self.cmd_cpu(args),
            "TIMING" => self.cmd_timing(args),
            "TIME" => self.cmd_time(args),
            "SPEED" => self.cmd_speed(args.first().copied()),
            "KEYMAP" => self.cmd_keymap(args.first().copied()),
            "CHARSET" => self.cmd_charset(args.first().copied()),
            _ => self.run_transient(words[0], args),
        }
        true
    }

    fn print_error(&mut self, msg: &str) {
        let formatted = format!("\r\n{}", self.color_text("31", msg));
        self.print_text(&formatted);
    }

    fn resolve_spec(&self, spec: &str) -> Result<(u8, u8, [u8; 11]), String> {
        let upper = spec.trim().to_ascii_uppercase();
        if let Some((opt_d, opt_u, opt_rest)) = parse_du_prefix(&upper) {
            let drv = opt_d.unwrap_or(self.machine.current_drive);
            if self.machine.drives[usize::from(drv)].is_none() {
                return Err(format!("BDOS Err On {}: Select", (b'A' + drv) as char));
            }
            let usr = opt_u.unwrap_or(self.machine.user);
            if usr >= 16 {
                return Err("User area must be 0..15".into());
            }
            let pat_str = match opt_rest {
                Some(r) if !r.is_empty() => r,
                _ => "*.*",
            };
            let parsed = CpmMachine::parse_fcb_bytes(pat_str);
            let mut pat = [b' '; 11];
            pat.copy_from_slice(&parsed[1..12]);
            return Ok((drv, usr, pat));
        }
        let parsed = CpmMachine::parse_fcb_bytes(&upper);
        let drv = if parsed[0] == 0 {
            self.machine.current_drive
        } else {
            parsed[0] - 1
        };
        if self.machine.drives[usize::from(drv)].is_none() {
            return Err(format!("BDOS Err On {}: Select", (b'A' + drv) as char));
        }
        let mut pat = [b' '; 11];
        pat.copy_from_slice(&parsed[1..12]);
        Ok((drv, self.machine.user, pat))
    }

    fn cmd_dir(&mut self, spec: Option<&str>) {
        let (drv, usr, pat) = match self.resolve_spec(spec.unwrap_or("*.*")) {
            Ok(v) => v,
            Err(e) => {
                self.print_error(&e);
                return;
            }
        };
        let files = self.machine.list_files(drv, usr, &pat);
        if files.is_empty() {
            self.print_error("NO FILE");
            return;
        }
        let letter = (b'A' + drv) as char;
        let mut out = String::new();
        for (i, (name, size)) in files.iter().enumerate() {
            if i % 4 == 0 {
                out.push_str(&format!("\r\n{letter}: "));
            } else {
                out.push_str(" : ");
            }
            let kb = size.div_ceil(1024);
            out.push_str(&format!("{name:<12} {kb:>4}K"));
        }
        self.print_text(&out);
    }

    fn cmd_era(&mut self, spec: &str) {
        let (drv, usr, pat) = match self.resolve_spec(spec) {
            Ok(v) => v,
            Err(e) => {
                self.print_error(&e);
                return;
            }
        };
        if self.machine.delete_matching(drv, usr, &pat) == 0 {
            self.print_error("NO FILE");
        }
    }

    fn cmd_ren(&mut self, arg: &str) {
        let Some((new_s, old_s)) = arg.split_once('=') else {
            self.print_error("Usage: REN new=old");
            return;
        };
        let (drv, usr, old_pat) = match self.resolve_spec(old_s) {
            Ok(v) => v,
            Err(e) => {
                self.print_error(&e);
                return;
            }
        };
        let (_, _, new_pat) = match self.resolve_spec(new_s) {
            Ok(v) => v,
            Err(e) => {
                self.print_error(&e);
                return;
            }
        };
        if old_pat.contains(&b'?') || new_pat.contains(&b'?') {
            self.print_error("Wildcards not allowed in REN");
            return;
        }
        let Some(dir) = self.machine.drive_dir(drv, usr) else {
            self.print_error("NO FILE");
            return;
        };
        let Some(src) = find_case_insensitive(&dir, &CpmMachine::fcb_host_name(&old_pat)) else {
            self.print_error("NO FILE");
            return;
        };
        let dst = dir.join(CpmMachine::fcb_host_name(&new_pat));
        if let Err(e) = fs::rename(src, dst) {
            self.print_error(&format!("REN failed: {e}"));
        }
    }

    fn cmd_copy(&mut self, src_spec: &str, dst_spec: &str) {
        let (src_drv, src_usr, src_pat) = match self.resolve_spec(src_spec) {
            Ok(v) => v,
            Err(e) => {
                self.print_error(&e);
                return;
            }
        };
        let Some(src_dir) = self.machine.drive_dir(src_drv, src_usr) else {
            self.print_error("NO FILE");
            return;
        };
        let matches = self.machine.list_files(src_drv, src_usr, &src_pat);
        if matches.is_empty() {
            self.print_error("NO FILE");
            return;
        }

        let (dst_drv, dst_usr, dst_pat) = if dst_spec.trim().is_empty() {
            (self.machine.current_drive, self.machine.user, None)
        } else {
            let upper = dst_spec.trim().to_ascii_uppercase();
            match parse_du_prefix(&upper) {
                Some((od, ou, rest)) => {
                    let d = od.unwrap_or(self.machine.current_drive);
                    let u = ou.unwrap_or(self.machine.user);
                    let p = rest.filter(|s| !s.is_empty()).map(|r| {
                        let parsed = CpmMachine::parse_fcb_bytes(r);
                        let mut pat = [b' '; 11];
                        pat.copy_from_slice(&parsed[1..12]);
                        pat
                    });
                    (d, u, p)
                }
                None => {
                    let parsed = CpmMachine::parse_fcb_bytes(&upper);
                    let mut pat = [b' '; 11];
                    pat.copy_from_slice(&parsed[1..12]);
                    (self.machine.current_drive, self.machine.user, Some(pat))
                }
            }
        };

        let Some(dst_dir) = self.machine.drive_dir(dst_drv, dst_usr) else {
            self.print_error("Destination drive not mounted");
            return;
        };
        let _ = fs::create_dir_all(&dst_dir);

        if matches.len() > 1 && dst_pat.is_some_and(|p| !p.contains(&b'?')) {
            self.print_error("Cannot copy multiple files to a single file name");
            return;
        }

        let mut copied = 0usize;
        for (src_name, _) in matches {
            let Some(src_path) = find_case_insensitive(&src_dir, &src_name) else {
                continue;
            };
            let Some(src_fcb11) = CpmMachine::host_name_to_fcb11(&src_name) else {
                continue;
            };
            let target_fcb11 = match dst_pat {
                None => src_fcb11,
                Some(pat) => {
                    let mut out = [b' '; 11];
                    for i in 0..11 {
                        out[i] = if pat[i] == b'?' { src_fcb11[i] } else { pat[i] };
                    }
                    out
                }
            };
            let target_name = CpmMachine::fcb_host_name(&target_fcb11);
            let dst_path = find_case_insensitive(&dst_dir, &target_name)
                .unwrap_or_else(|| dst_dir.join(&target_name));
            if same_path(&src_path, &dst_path) {
                self.print_error("SAME FILE");
                continue;
            }
            if let Err(e) = fs::copy(&src_path, &dst_path) {
                self.print_error(&format!("Copy failed: {e}"));
                return;
            }
            copied += 1;
        }
        let msg = format!("\r\n{copied} file(s) copied");
        self.print_text(&msg);
    }

    fn resolve_single_file(&mut self, spec: &str) -> Option<PathBuf> {
        let (drv, usr, pat) = match self.resolve_spec(spec) {
            Ok(v) => v,
            Err(e) => {
                self.print_error(&e);
                return None;
            }
        };
        if pat.contains(&b'?') {
            self.print_error("Ambiguous file name");
            return None;
        }
        let Some(dir) = self.machine.drive_dir(drv, usr) else {
            self.print_error("NO FILE");
            return None;
        };
        let Some(path) = find_case_insensitive(&dir, &CpmMachine::fcb_host_name(&pat)) else {
            self.print_error("NO FILE");
            return None;
        };
        Some(path)
    }

    fn cmd_type(&mut self, spec: &str) {
        let Some(path) = self.resolve_single_file(spec) else {
            return;
        };
        let Ok(bytes) = fs::read(path) else {
            self.print_error("Read failed");
            return;
        };
        self.print_text("\r\n");
        for b in bytes {
            if b == CTRL_Z {
                break;
            }
            self.machine.console.write_byte(b);
        }
        self.machine.console.flush();
    }

    fn cmd_play(&mut self, args: &[&str]) {
        if args.is_empty() {
            self.print_error("Usage: PLAY file [fps|baud] [RAW]");
            return;
        }
        let Some(path) = self.resolve_single_file(args[0]) else {
            return;
        };
        let raw = args[1..].iter().any(|a| a.eq_ignore_ascii_case("RAW"));
        let rate_args: Vec<&str> = args[1..]
            .iter()
            .copied()
            .filter(|a| !a.eq_ignore_ascii_case("RAW"))
            .collect();
        let mut rate: Option<f64> = None;
        if let Some(arg) = rate_args.first() {
            let trimmed = arg.trim_end_matches(|c: char| {
                matches!(c.to_ascii_lowercase(), 'b' | 'f' | 'p' | 's')
            });
            match trimmed.parse::<f64>() {
                Ok(v) if v > 0.0 => rate = Some(v),
                _ => {
                    self.print_error(&format!("BAD RATE {arg}"));
                    return;
                }
            }
        }
        let Ok(file_bytes) = fs::read(&path) else {
            self.print_error("Read failed");
            return;
        };
        let end = file_bytes
            .iter()
            .position(|&b| b == CTRL_Z)
            .unwrap_or(file_bytes.len());
        let stream = &file_bytes[..end];

        let rate = rate.unwrap_or_else(|| {
            if file_bytes.len() >= 128 {
                let tail = &file_bytes[file_bytes.len() - 128..];
                if tail.starts_with(b"SAUCE") && tail.get(94..96) == Some(&[1, 2]) {
                    return 57600.0;
                }
            }
            if count_ansi_frames(stream) >= 2 {
                30.0
            } else {
                9600.0
            }
        });

        let frames_mode = rate <= 240.0;
        let segs: Vec<&[u8]> = if frames_mode {
            split_ansi_frames(stream)
        } else {
            let step = ((rate / 10.0) * 0.02).max(1.0) as usize;
            stream.chunks(step).collect()
        };

        let mut screen = if frames_mode || raw {
            None
        } else {
            Some(AnsiScreen::new())
        };

        self.machine.console.write_bytes(b"\x1b[2J\x1b[H\x1b[?25l");
        self.machine.console.flush();

        let t0 = Instant::now();
        let mut sent = 0usize;
        for seg in segs {
            if let Some(scr) = screen.as_mut() {
                scr.feed(seg);
                let out = scr.render();
                if !out.is_empty() {
                    self.machine.console.write_bytes(&out);
                }
            } else {
                self.machine.console.write_bytes(seg);
            }
            self.machine.console.flush();
            sent += if frames_mode { 1 } else { seg.len() };
            let target_secs = if frames_mode {
                sent as f64 / rate
            } else {
                (sent as f64 * 10.0) / rate
            };
            let elapsed = t0.elapsed().as_secs_f64();
            if target_secs - elapsed > 0.002 {
                std::thread::sleep(Duration::from_secs_f64(target_secs - elapsed));
            }
            if self.machine.console.has_input() {
                let k = self.machine.console.read_byte();
                if matches!(k, Some(0x71 | 0x51 | 0x1b | 0x03) | None) {
                    break;
                }
            }
        }

        let tail = match screen {
            Some(scr) => format!("\x1b[0m\x1b[?25h\x1b[{};1H\r\n", scr.rows() + 1),
            None => "\x1b[0m\x1b[?25h\r\n".to_string(),
        };
        self.machine.console.write_bytes(tail.as_bytes());
        self.machine.console.flush();
    }

    fn cmd_path(&mut self, args: &[&str]) {
        if args.is_empty() {
            let p = if self.path.is_empty() {
                "(none)".to_string()
            } else {
                self.path.join(" ")
            };
            let msg = format!("\r\nPath: {p}");
            self.print_text(&msg);
            return;
        }
        if args.len() == 1 && args[0].eq_ignore_ascii_case("NONE") {
            self.path.clear();
            return;
        }
        let mut next = Vec::new();
        for a in args {
            for item in a.split(',').filter(|s| !s.is_empty()) {
                let norm = item.to_ascii_uppercase();
                let formatted = if norm.ends_with(':') {
                    norm
                } else {
                    format!("{norm}:")
                };
                if parse_path_entry(&formatted, self.machine.current_drive, self.machine.user)
                    .is_none()
                {
                    self.print_error(&format!("Bad path element {formatted}"));
                    return;
                }
                next.push(formatted);
            }
        }
        self.path = next;
    }

    fn cmd_alias(&mut self, args: &[&str], rest: &str) {
        if args.is_empty() {
            if self.aliases.is_empty() {
                self.print_text("\r\nNo aliases. ALIAS name=command text defines one.");
                return;
            }
            let mut keys: Vec<_> = self.aliases.keys().cloned().collect();
            keys.sort();
            for k in keys {
                let v = &self.aliases[&k];
                let line = format!("\r\n{} = {v}", self.color_text("36", &k));
                self.print_text(&line);
            }
            return;
        }
        let Some((lhs, rhs)) = rest.split_once('=') else {
            self.print_error("Usage: ALIAS name=command text");
            return;
        };
        let name = lhs.trim().to_ascii_uppercase();
        if name.is_empty() || name.contains(' ') {
            self.print_error("Usage: ALIAS name=command text");
            return;
        }
        let val = rhs.trim();
        if val.is_empty() {
            self.aliases.remove(&name);
        } else {
            self.aliases.insert(name, val.to_string());
        }
    }

    fn cmd_cpu(&mut self, args: &[&str]) {
        if args.len() > 1 {
            self.print_error("Usage: CPU [Z80|Z180]");
            return;
        }
        if let Some(arg) = args.first() {
            let model = match arg.to_ascii_uppercase().as_str() {
                "Z80" => CpuModel::Z80,
                "Z180" => CpuModel::Z180,
                _ => {
                    self.print_error("Usage: CPU [Z80|Z180]");
                    return;
                }
            };
            self.machine.set_cpu_model(model);
        }
        let model = match self.machine.cpu.model() {
            CpuModel::Z80 => "Z80",
            CpuModel::Z180 => "Z180",
        };
        self.print_text(&format!("\r\nCPU: {model}"));
        if self.machine.cpu.model() == CpuModel::Z180 {
            if let Some(info) = self.machine.bus.z180_mmu_info() {
                self.print_text(&format!("\r\n  {info}"));
            }
        }
    }

    fn cmd_timing(&mut self, args: &[&str]) {
        if args.len() > 1 {
            self.print_error("Usage: TIMING [ON|OFF]");
            return;
        }
        if let Some(arg) = args.first() {
            match arg.to_ascii_uppercase().as_str() {
                "ON" => self.timing = true,
                "OFF" => self.timing = false,
                _ => {
                    self.print_error("Usage: TIMING [ON|OFF]");
                    return;
                }
            }
        }
        self.print_text(&format!(
            "\r\nTiming: {}",
            if self.timing { "ON" } else { "OFF" }
        ));
    }

    fn cmd_time(&mut self, args: &[&str]) {
        if !args.is_empty() {
            self.cmd_timing(args);
            return;
        }
        if let Some(summary) = self.last_summary.as_ref() {
            let report = format_summary(summary, self.machine.ref_mhz);
            self.print_text(&format!("\r\n{report}"));
        } else {
            self.print_text("\r\nNo program timing available yet.");
        }
    }

    fn cmd_speed(&mut self, arg: Option<&str>) {
        if let Some(a) = arg {
            let up = a.to_ascii_uppercase();
            if up == "FULL" || up == "MAX" {
                self.machine.speed_mhz = None;
            } else if let Ok(mhz) = up.parse::<f64>() {
                if mhz > 0.0 {
                    self.machine.speed_mhz = Some(mhz);
                } else {
                    self.print_error("SPEED must be positive or FULL");
                    return;
                }
            } else {
                self.print_error("Usage: SPEED [MHz|FULL]");
                return;
            }
        }
        let msg = match self.machine.speed_mhz {
            Some(m) => format!("\r\nSpeed: {m:.3} MHz"),
            None => "\r\nSpeed: FULL".to_string(),
        };
        self.print_text(&msg);
    }

    fn cmd_keymap(&mut self, arg: Option<&str>) {
        if let Some(a) = arg {
            match a.to_ascii_lowercase().as_str() {
                "auto" => self.keymode = KeymapMode::Auto,
                "ws" => self.keymode = KeymapMode::Ws,
                "bbc" => self.keymode = KeymapMode::Bbc,
                "bbc3" => self.keymode = KeymapMode::Bbc3,
                _ => {
                    self.print_error("Usage: KEYMAP [AUTO|WS|BBC|BBC3]");
                    return;
                }
            }
        }
        let msg = format!("\r\nKeymap: {:?}", self.keymode);
        self.print_text(&msg);
    }

    fn cmd_charset(&mut self, arg: Option<&str>) {
        if let Some(a) = arg {
            let cs = match a.to_ascii_lowercase().as_str() {
                "ascii" | "8bit" | "latin1" => Charset::Ascii,
                "fi" | "iso646" => Charset::Fi,
                "cp437" | "437" => Charset::Cp437,
                _ => {
                    self.print_error("Usage: CHARSET [ASCII|FI|CP437]");
                    return;
                }
            };
            self.machine.console.set_charset(cs);
        }
        let msg = format!("\r\nCharset: {:?}", self.machine.console.charset());
        self.print_text(&msg);
    }

    fn cmd_help(&mut self, topic: Option<&str>) {
        if let Some(t) = topic {
            let up = t.to_ascii_uppercase();
            let text = match up.as_str() {
                "DIR" => "DIR [spec]  List files with wildcards (? and *) and optional drive/user (DIR B3:).",
                "COPY" | "CP" => "COPY src [dst]  Copy files across drives/user areas (COPY *.TXT B3:).",
                "PATH" => "PATH [list|NONE]  Search path for commands (default $0: A0:).",
                "ALIAS" => "ALIAS name=text / UNALIAS name  Define command shortcuts (; chains commands).",
                "USER" => "USER n  Switch user area 0..15 (or use B3: / 3: directly).",
                "CPU" => "CPU [Z80|Z180]  Select CPU model (Z180 includes MLT, TST, IN0/OUT0, OTIM/OTDM(R), SLP, and 1 MiB MMU).",
                "PLAY" => "PLAY file [fps|baud] [RAW]  Stream an ANSI file/animation (stops at ^Z, q or Esc).",
                "TIMING" => "TIMING [ON|OFF]  Enable or disable per-program timing summaries.",
                "TIME" => "TIME  Show the most recent program timing summary (TIME ON|OFF is a compatibility switch).",
                "SPEED" => "SPEED [MHz|FULL]  Throttle CPU to MHz or run at full host speed.",
                "KEYMAP" => "KEYMAP [AUTO|WS|BBC|BBC3]  Cursor key encoding (Ctrl+] or F12 stops).",
                "CHARSET" => "CHARSET [ASCII|FI|CP437]  Console character set (ASCII preserves 8-bit öäå; FI uses 7-bit ISO 646-FI).",
                _ => "Built-in: DIR ERA REN COPY TYPE PLAY USER PATH ALIAS UNALIAS CPU TIMING TIME SPEED KEYMAP CHARSET HELP EXIT",
            };
            self.print_text(&format!("\r\n{text}"));
            return;
        }
        self.print_text(
            "\r\nBuilt-in commands:\
             \r\n  DIR [spec]       list files            ERA spec        delete files\
             \r\n  REN new=old      rename a file         TYPE file       show a text file\
             \r\n  COPY src [dst]   copy files (CP)       USER n          switch user area\
             \r\n  PATH [list]      command search path   ALIAS n=text    short names\
             \r\n  CPU [Z80|Z180]   select CPU + 1M MMU   TIMING [ON|OFF] timing summaries\
             \r\n  TIME             show last run timing   SPEED [MHz|FULL] throttle speed\
             \r\n  KEYMAP [mode]    cursor key codes      CHARSET [mode]  console charset\
             \r\n  PLAY file [fps]  ANSI stream player    B: / B3:        switch drive/user\
             \r\n  HELP [topic]     this help (or ?)      EXIT            leave (BYE, QUIT)\
             \r\nCtrl+] or F12 stops a running program immediately.",
        );
    }

    fn run_transient(&mut self, cmd: &str, args: &[&str]) {
        let Some((path, _drv, _usr)) = self.machine.resolve_command_path(cmd, &self.path) else {
            let upper = cmd.to_ascii_uppercase();
            self.print_error(&format!("{upper}?"));
            return;
        };
        let Ok(bytes) = fs::read(&path) else {
            self.print_error("Failed to read program");
            return;
        };
        let mode = match self.keymode {
            KeymapMode::Auto => {
                let stem = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_uppercase();
                if stem.starts_with("BBC") {
                    KeymapMode::Bbc
                } else {
                    KeymapMode::Ws
                }
            }
            other => other,
        };
        self.machine.console.set_keymap(mode);

        let saved_drive = self.machine.current_drive;
        let saved_user = self.machine.user;
        if let Err(e) = self.machine.load_program(&bytes, &args.join(" ")) {
            self.print_error(&e);
            return;
        }
        let summary = self.machine.run(self.max_steps);
        self.last_summary = Some(summary.clone());
        let shell_keymap = match self.keymode {
            KeymapMode::Auto => KeymapMode::Ws,
            other => other,
        };
        self.machine.console.set_keymap(shell_keymap);
        self.machine.select_drive(saved_drive);
        self.machine.set_user(saved_user);

        if self.timing || summary.reason != StopReason::WarmBoot {
            print_summary(&summary, self.machine.ref_mhz);
        }
    }
}

pub(crate) fn format_summary(summary: &CpmRunSummary, ref_mhz: f64) -> String {
    let active = (summary.elapsed_secs - summary.idle_secs).max(0.0);
    let sim = summary.tstates as f64 / (ref_mhz * 1_000_000.0);
    let speedup = if active > 0.0 { sim / active } else { 0.0 };
    format!(
        "[{:?}] Host: {:.3}s active / {:.3}s total\n  {} instructions | {} T-states\n  Emulated: {:.2}s @ {:.3}MHz ({:.2}x real-time)",
        summary.reason,
        active,
        summary.elapsed_secs,
        summary.instructions,
        summary.tstates,
        sim,
        ref_mhz,
        speedup,
    )
}

pub fn print_summary(summary: &CpmRunSummary, ref_mhz: f64) {
    eprintln!("\n{}", format_summary(summary, ref_mhz));
}

fn parse_du_prefix(s: &str) -> Option<(Option<u8>, Option<u8>, Option<&str>)> {
    let colon = s.find(':')?;
    let lhs = &s[..colon];
    let rhs = &s[colon + 1..];
    if lhs.is_empty() {
        return None;
    }
    let bytes = lhs.as_bytes();
    let (drv, user_str) = if bytes[0].is_ascii_alphabetic() {
        let d = bytes[0].to_ascii_uppercase();
        if !(b'A'..=b'P').contains(&d) {
            return None;
        }
        (Some(d - b'A'), &lhs[1..])
    } else {
        (None, lhs)
    };
    let usr = if user_str.is_empty() {
        None
    } else if user_str.bytes().all(|b| b.is_ascii_digit()) {
        Some(user_str.parse::<u8>().ok()?)
    } else {
        return None;
    };
    let prog = if rhs.is_empty() { None } else { Some(rhs) };
    Some((drv, usr, prog))
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a == b,
    }
}

fn find_ansi_frame_starts(stream: &[u8]) -> Vec<usize> {
    let mut cuts = Vec::new();
    let mut i = 0;
    while i < stream.len() {
        if stream[i] == 0x0c {
            cuts.push(i);
            i += 1;
        } else if stream[i..].starts_with(b"\x1b[H") {
            cuts.push(i);
            i += 3;
        } else if stream[i..].starts_with(b"\x1b[1;1H") {
            cuts.push(i);
            i += 6;
        } else {
            i += 1;
        }
    }
    cuts
}

fn count_ansi_frames(stream: &[u8]) -> usize {
    find_ansi_frame_starts(stream).len()
}

fn split_ansi_frames(stream: &[u8]) -> Vec<&[u8]> {
    if stream.is_empty() {
        return Vec::new();
    }
    let cuts = find_ansi_frame_starts(stream);
    let mut segs = Vec::with_capacity(cuts.len() + 1);
    let mut start = 0;
    for cut in cuts {
        if cut > start {
            segs.push(&stream[start..cut]);
        }
        start = cut;
    }
    if start < stream.len() {
        segs.push(&stream[start..]);
    }
    segs
}
