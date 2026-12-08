//! CP/M console abstraction, ISO 646-FI / CP437 character sets, and editing keymaps.
use std::collections::VecDeque;

pub const QUIT_KEY: u8 = 0x1d; // Ctrl-]

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Charset {
    #[default]
    Ascii,
    Fi,
    Cp437,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BackspaceMode {
    #[default]
    Bs,
    Del,
}

impl BackspaceMode {
    pub fn byte(self) -> u8 {
        match self {
            Self::Bs => 0x08,
            Self::Del => 0x7f,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum KeymapMode {
    #[default]
    Auto,
    Ws,
    Bbc,
    Bbc3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecialKey {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
    Insert,
}

pub const CP437_HIGH: [char; 128] = [
    '\u{00c7}', '\u{00fc}', '\u{00e9}', '\u{00e2}', '\u{00e4}', '\u{00e0}', '\u{00e5}', '\u{00e7}',
    '\u{00ea}', '\u{00eb}', '\u{00e8}', '\u{00ef}', '\u{00ee}', '\u{00ec}', '\u{00c4}', '\u{00c5}',
    '\u{00c9}', '\u{00e6}', '\u{00c6}', '\u{00f4}', '\u{00f6}', '\u{00f2}', '\u{00fb}', '\u{00f9}',
    '\u{00ff}', '\u{00d6}', '\u{00dc}', '\u{00a2}', '\u{00a3}', '\u{00a5}', '\u{20a7}', '\u{0192}',
    '\u{00e1}', '\u{00ed}', '\u{00f3}', '\u{00fa}', '\u{00f1}', '\u{00d1}', '\u{00aa}', '\u{00ba}',
    '\u{00bf}', '\u{2310}', '\u{00ac}', '\u{00bd}', '\u{00bc}', '\u{00a1}', '\u{00ab}', '\u{00bb}',
    '\u{2591}', '\u{2592}', '\u{2593}', '\u{2502}', '\u{2524}', '\u{2561}', '\u{2562}', '\u{2556}',
    '\u{2555}', '\u{2563}', '\u{2551}', '\u{2557}', '\u{255d}', '\u{255c}', '\u{255b}', '\u{2510}',
    '\u{2514}', '\u{2534}', '\u{252c}', '\u{251c}', '\u{2500}', '\u{253c}', '\u{255e}', '\u{255f}',
    '\u{255a}', '\u{2554}', '\u{2569}', '\u{2566}', '\u{2560}', '\u{2550}', '\u{256c}', '\u{2567}',
    '\u{2568}', '\u{2564}', '\u{2565}', '\u{2559}', '\u{2558}', '\u{2552}', '\u{2553}', '\u{256b}',
    '\u{256a}', '\u{2518}', '\u{250c}', '\u{2588}', '\u{2584}', '\u{258c}', '\u{2590}', '\u{2580}',
    '\u{03b1}', '\u{00df}', '\u{0393}', '\u{03c0}', '\u{03a3}', '\u{03c3}', '\u{00b5}', '\u{03c4}',
    '\u{03a6}', '\u{0398}', '\u{03a9}', '\u{03b4}', '\u{221e}', '\u{03c6}', '\u{03b5}', '\u{2229}',
    '\u{2261}', '\u{00b1}', '\u{2265}', '\u{2264}', '\u{2320}', '\u{2321}', '\u{00f7}', '\u{2248}',
    '\u{00b0}', '\u{2219}', '\u{00b7}', '\u{221a}', '\u{207f}', '\u{00b2}', '\u{25a0}', '\u{00a0}',
];

pub fn translate_output_byte(b: u8, mask: u8, charset: Charset, esc_state: &mut u8) -> char {
    let masked = b & mask;
    match *esc_state {
        0 => {
            if masked == 0x1b {
                *esc_state = 1;
                return '\x1b';
            }
            match charset {
                Charset::Fi => match masked {
                    0x5b => '\u{00c4}', // Ä
                    0x5c => '\u{00d6}', // Ö
                    0x5d => '\u{00c5}', // Å
                    0x7b => '\u{00e4}', // ä
                    0x7c => '\u{00f6}', // ö
                    0x7d => '\u{00e5}', // å
                    _ => char::from(masked),
                },
                Charset::Cp437 if masked >= 0x80 => CP437_HIGH[(masked - 0x80) as usize],
                _ => char::from(masked),
            }
        }
        1 => {
            *esc_state = if masked == b'[' { 2 } else { 0 };
            char::from(masked)
        }
        _ => {
            if (0x40..=0x7e).contains(&masked) {
                *esc_state = 0;
            }
            char::from(masked)
        }
    }
}

pub fn map_input_char(ch: char, charset: Charset) -> u8 {
    match charset {
        Charset::Fi => match ch {
            '\u{00e4}' => return 0x7b,
            '\u{00f6}' => return 0x7c,
            '\u{00e5}' => return 0x7d,
            '\u{00c4}' => return 0x5b,
            '\u{00d6}' => return 0x5c,
            '\u{00c5}' => return 0x5d,
            _ => {}
        },
        Charset::Cp437 => {
            if let Some(pos) = CP437_HIGH.iter().position(|&c| c == ch) {
                return 0x80 + pos as u8;
            }
        }
        Charset::Ascii => {}
    }
    let cp = ch as u32;
    if cp <= 0xff {
        cp as u8
    } else {
        b'?'
    }
}

pub fn keymap_bytes(mode: KeymapMode, key: SpecialKey) -> &'static [u8] {
    match mode {
        KeymapMode::Bbc3 => &[],
        KeymapMode::Bbc => match key {
            SpecialKey::Up => &[0x07],
            SpecialKey::Down => &[0x0f],
            SpecialKey::Left => &[0x0a],
            SpecialKey::Right => &[0x0c],
            SpecialKey::Home => &[0x06],
            SpecialKey::End => &[0x0e],
            SpecialKey::Delete => &[0x12],
            SpecialKey::Insert => &[0x11],
            SpecialKey::PageUp | SpecialKey::PageDown => &[],
        },
        KeymapMode::Auto | KeymapMode::Ws => match key {
            SpecialKey::Up => &[0x05],
            SpecialKey::Down => &[0x18],
            SpecialKey::Left => &[0x13],
            SpecialKey::Right => &[0x04],
            SpecialKey::Home => &[0x11, 0x13],
            SpecialKey::End => &[0x11, 0x04],
            SpecialKey::PageUp => &[0x12],
            SpecialKey::PageDown => &[0x03],
            SpecialKey::Delete => &[0x07],
            SpecialKey::Insert => &[0x16],
        },
    }
}

pub trait CpmConsole {
    fn write_byte(&mut self, b: u8);
    fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_byte(b);
        }
    }
    fn write_str(&mut self, s: &str) {
        let cs = self.charset();
        for ch in s.chars() {
            self.write_byte(map_input_char(ch, cs));
        }
    }
    fn flush(&mut self) {}
    fn has_input(&mut self) -> bool;
    fn read_byte(&mut self) -> Option<u8>;
    fn read_line(&mut self, max_len: usize, echo: bool) -> Option<Vec<u8>> {
        read_edited_line(self, max_len, echo, None)
    }
    fn set_mask(&mut self, mask: u8);
    fn mask(&self) -> u8;
    fn charset(&self) -> Charset {
        Charset::Ascii
    }
    fn set_charset(&mut self, _charset: Charset) {}
    fn set_keymap(&mut self, _mode: KeymapMode) {}
    fn set_backspace(&mut self, _mode: BackspaceMode) {}
    fn is_tty(&self) -> bool {
        false
    }
    fn take_quit(&mut self) -> bool {
        false
    }
    fn idle_secs(&self) -> f64 {
        0.0
    }
    fn reset_idle(&mut self) {}
    fn as_memory(&self) -> Option<&MemoryConsole> {
        None
    }
    fn as_memory_mut(&mut self) -> Option<&mut MemoryConsole> {
        None
    }
}

#[derive(Clone, Debug)]
pub struct MemoryConsole {
    pub output: Vec<u8>,
    pub input: VecDeque<u8>,
    pub mask: u8,
    pub charset: Charset,
    pub keymap: KeymapMode,
    pub backspace: BackspaceMode,
    pub quit: bool,
    esc_state: u8,
}

impl Default for MemoryConsole {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryConsole {
    pub fn new() -> Self {
        Self {
            output: Vec::new(),
            input: VecDeque::new(),
            mask: 0xff,
            charset: Charset::Ascii,
            keymap: KeymapMode::Ws,
            backspace: BackspaceMode::Bs,
            quit: false,
            esc_state: 0,
        }
    }

    pub fn translated_output(&self) -> String {
        let mut esc = 0u8;
        self.output
            .iter()
            .map(|&b| translate_output_byte(b, self.mask, self.charset, &mut esc))
            .collect()
    }
}

impl CpmConsole for MemoryConsole {
    fn write_byte(&mut self, b: u8) {
        let masked = b & self.mask;
        let _ = translate_output_byte(masked, self.mask, self.charset, &mut self.esc_state);
        self.output.push(masked);
    }

    fn has_input(&mut self) -> bool {
        !self.input.is_empty()
    }

    fn read_byte(&mut self) -> Option<u8> {
        self.input.pop_front()
    }

    fn set_mask(&mut self, mask: u8) {
        self.mask = mask;
    }

    fn mask(&self) -> u8 {
        self.mask
    }

    fn charset(&self) -> Charset {
        self.charset
    }

    fn set_charset(&mut self, charset: Charset) {
        self.charset = charset;
        self.mask = if charset == Charset::Fi { 0x7f } else { 0xff };
    }

    fn set_keymap(&mut self, mode: KeymapMode) {
        self.keymap = mode;
    }

    fn set_backspace(&mut self, mode: BackspaceMode) {
        self.backspace = mode;
    }

    fn take_quit(&mut self) -> bool {
        let q = self.quit;
        self.quit = false;
        q
    }

    fn as_memory(&self) -> Option<&MemoryConsole> {
        Some(self)
    }

    fn as_memory_mut(&mut self) -> Option<&mut MemoryConsole> {
        Some(self)
    }
}

fn redraw_line_tail<C: CpmConsole + ?Sized>(con: &mut C, buf: &[u8], pos: usize, old_len: usize) {
    con.write_bytes(&buf[pos..]);
    let extra = old_len.saturating_sub(buf.len());
    for _ in 0..extra {
        con.write_byte(b' ');
    }
    for _ in 0..(buf.len() + extra).saturating_sub(pos) {
        con.write_byte(0x08);
    }
    con.flush();
}

fn replace_edited_line<C: CpmConsole + ?Sized>(
    con: &mut C,
    buf: &mut Vec<u8>,
    pos: &mut usize,
    next: Vec<u8>,
) {
    for _ in 0..*pos {
        con.write_byte(0x08);
    }
    let old = buf.len();
    *buf = next;
    con.write_bytes(buf);
    let gap = old.saturating_sub(buf.len());
    for _ in 0..gap {
        con.write_byte(b' ');
    }
    for _ in 0..gap {
        con.write_byte(0x08);
    }
    *pos = buf.len();
    con.flush();
}

/// Interactive line editor supporting Left/Right (`^S`/`^D`), Home/End (`^QS`/`^QD` and `^A`),
/// Delete (`^G`), Backspace, Clear (`^U`/`^X`), and optional Up/Down (`^E`/`^X`) history recall.
pub fn read_edited_line<C: CpmConsole + ?Sized>(
    con: &mut C,
    max_len: usize,
    echo: bool,
    mut history: Option<&mut Vec<String>>,
) -> Option<Vec<u8>> {
    let mut buf: Vec<u8> = Vec::new();
    let mut fresh: Vec<u8> = Vec::new();
    let mut pos = 0usize;
    let mut hist_idx = history.as_ref().map_or(0, |h| h.len());
    loop {
        let Some(ch) = con.read_byte() else {
            return if buf.is_empty() { None } else { Some(buf) };
        };
        if con.take_quit() {
            return None;
        }
        match ch {
            0x0d | 0x0a => {
                if echo {
                    con.write_bytes(b"\r\n");
                    con.flush();
                }
                if let Some(hist) = history.as_deref_mut() {
                    let text: String = buf.iter().map(|&b| char::from(b)).collect();
                    if !text.trim().is_empty() && hist.last() != Some(&text) {
                        hist.push(text);
                    }
                }
                return Some(buf);
            }
            0x08 | 0x7f => {
                if pos > 0 {
                    let old = buf.len();
                    pos -= 1;
                    buf.remove(pos);
                    if echo {
                        con.write_byte(0x08);
                        redraw_line_tail(con, &buf, pos, old);
                    }
                }
            }
            0x07 => {
                if pos < buf.len() {
                    let old = buf.len();
                    buf.remove(pos);
                    if echo {
                        redraw_line_tail(con, &buf, pos, old);
                    }
                }
            }
            0x13 => {
                if pos > 0 {
                    pos -= 1;
                    if echo {
                        con.write_byte(0x08);
                        con.flush();
                    }
                }
            }
            0x04 => {
                if pos < buf.len() {
                    let b = buf[pos];
                    pos += 1;
                    if echo {
                        con.write_byte(b);
                        con.flush();
                    }
                }
            }
            0x01 => {
                if echo && pos > 0 {
                    for _ in 0..pos {
                        con.write_byte(0x08);
                    }
                    con.flush();
                }
                pos = 0;
            }
            0x11 => {
                if let Some(k) = con.read_byte() {
                    match k {
                        0x13 | b's' | b'S' => {
                            if echo && pos > 0 {
                                for _ in 0..pos {
                                    con.write_byte(0x08);
                                }
                                con.flush();
                            }
                            pos = 0;
                        }
                        0x04 | b'd' | b'D' => {
                            if echo && pos < buf.len() {
                                con.write_bytes(&buf[pos..]);
                                con.flush();
                            }
                            pos = buf.len();
                        }
                        _ => {}
                    }
                }
            }
            0x05 if echo => {
                if let Some(hist) = history.as_deref() {
                    if !hist.is_empty() && hist_idx > 0 {
                        if hist_idx == hist.len() {
                            fresh = buf.clone();
                        }
                        hist_idx -= 1;
                        let slice = hist[hist_idx].as_bytes();
                        let next = slice[..slice.len().min(max_len)].to_vec();
                        replace_edited_line(con, &mut buf, &mut pos, next);
                    }
                }
            }
            0x18 if echo => {
                if let Some(hist) = history.as_deref() {
                    if hist_idx < hist.len() {
                        hist_idx += 1;
                        let next = if hist_idx < hist.len() {
                            let slice = hist[hist_idx].as_bytes();
                            slice[..slice.len().min(max_len)].to_vec()
                        } else {
                            fresh.clone()
                        };
                        replace_edited_line(con, &mut buf, &mut pos, next);
                    }
                } else {
                    replace_edited_line(con, &mut buf, &mut pos, Vec::new());
                }
            }
            0x15 | 0x18 => {
                if echo {
                    replace_edited_line(con, &mut buf, &mut pos, Vec::new());
                } else {
                    buf.clear();
                    pos = 0;
                }
            }
            _ => {
                if buf.len() < max_len && ch >= 0x20 {
                    let old = buf.len();
                    buf.insert(pos, ch);
                    pos += 1;
                    if echo {
                        con.write_byte(ch);
                        if pos < buf.len() {
                            redraw_line_tail(con, &buf, pos, old + 1);
                        } else {
                            con.flush();
                        }
                    }
                }
            }
        }
    }
}
