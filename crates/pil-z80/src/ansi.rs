//! Fixed-width ANSI/VT terminal screen buffer and differential renderer.
//!
//! Renders 80x25 (configurable) ANSI streams to an off-screen cell grid and emits
//! minimal cursor-addressed VT updates so host terminal width differences do not
//! misalign wrapping or cursor movement.

use std::fmt::Write as _;

pub const DEFAULT_COLS: usize = 80;
pub const DEFAULT_ROWS: usize = 25;

#[derive(Clone, Debug, PartialEq, Eq)]
struct SgrState {
    bold: bool,
    blink: bool,
    reverse: bool,
    fg: Option<u8>,
    bg: Option<u8>,
}

impl SgrState {
    fn reset(&mut self) {
        self.bold = false;
        self.blink = false;
        self.reverse = false;
        self.fg = None;
        self.bg = None;
    }

    fn format_attr(&self) -> String {
        let mut parts = Vec::with_capacity(5);
        if self.bold {
            parts.push("1".to_string());
        }
        if self.blink {
            parts.push("5".to_string());
        }
        if self.reverse {
            parts.push("7".to_string());
        }
        if let Some(fg) = self.fg {
            parts.push(fg.to_string());
        }
        if let Some(bg) = self.bg {
            parts.push(bg.to_string());
        }
        parts.join(";")
    }

    fn apply_params(&mut self, params: &[u16]) {
        let slice = if params.is_empty() { &[0][..] } else { params };
        for &n in slice {
            match n {
                0 => self.reset(),
                1 => self.bold = true,
                22 => self.bold = false,
                5 => self.blink = true,
                25 => self.blink = false,
                7 => self.reverse = true,
                27 => self.reverse = false,
                30..=37 | 90..=97 => self.fg = Some(n as u8),
                39 => self.fg = None,
                40..=47 | 100..=107 => self.bg = Some(n as u8),
                49 => self.bg = None,
                _ => {}
            }
        }
    }
}

/// Off-screen ANSI terminal grid with incremental differential rendering.
#[derive(Clone, Debug)]
pub struct AnsiScreen {
    cols: usize,
    rows: usize,
    cells: Vec<Vec<(u8, String)>>,
    shown: Vec<Vec<(u8, String)>>,
    term_attr: Option<String>,
    x: usize,
    y: usize,
    sgr: SgrState,
    pending: Vec<u8>,
    saved: (usize, usize),
}

impl Default for AnsiScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl AnsiScreen {
    /// Create an 80x25 ANSI screen matching standard CP/M / BBS dimensions.
    pub fn new() -> Self {
        Self::with_size(DEFAULT_COLS, DEFAULT_ROWS)
    }

    /// Create an ANSI screen with explicit `cols` and `rows` dimensions.
    pub fn with_size(cols: usize, rows: usize) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let blank = || vec![vec![(b' ', String::new()); cols]; rows];
        Self {
            cols,
            rows,
            cells: blank(),
            shown: blank(),
            term_attr: None,
            x: 0,
            y: 0,
            sgr: SgrState {
                bold: false,
                blink: false,
                reverse: false,
                fg: None,
                bg: None,
            },
            pending: Vec::new(),
            saved: (0, 0),
        }
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn cursor(&self) -> (usize, usize) {
        (self.x, self.y)
    }

    pub fn cell(&self, row: usize, col: usize) -> Option<(u8, &str)> {
        self.cells
            .get(row)
            .and_then(|r| r.get(col))
            .map(|(ch, attr)| (*ch, attr.as_str()))
    }

    fn scroll(&mut self) {
        self.cells.remove(0);
        self.cells.push(vec![(b' ', String::new()); self.cols]);
        self.y = self.rows - 1;
    }

    fn apply_csi(&mut self, final_byte: u8, params: &[u16]) {
        let first = params.first().copied().unwrap_or(0);
        let step = usize::from(if first == 0 { 1 } else { first });
        match final_byte {
            b'H' | b'f' => {
                let r = params.first().copied().unwrap_or(1).max(1) as usize;
                let c = params.get(1).copied().unwrap_or(1).max(1) as usize;
                self.y = r.min(self.rows) - 1;
                self.x = c.min(self.cols) - 1;
            }
            b'A' => self.y = self.y.saturating_sub(step),
            b'B' => self.y = (self.y + step).min(self.rows - 1),
            b'C' => self.x = (self.x + step).min(self.cols - 1),
            b'D' => self.x = self.x.saturating_sub(step),
            b'J' if first == 2 => {
                for row in &mut self.cells {
                    for cell in row.iter_mut() {
                        *cell = (b' ', String::new());
                    }
                }
                self.x = 0;
                self.y = 0;
            }
            b'K' => {
                let attr = self.sgr.format_attr();
                for col in self.x..self.cols {
                    self.cells[self.y][col] = (b' ', attr.clone());
                }
            }
            b'm' => self.sgr.apply_params(params),
            b's' => self.saved = (self.x, self.y),
            b'u' => {
                let (sx, sy) = self.saved;
                self.x = sx.min(self.cols - 1);
                self.y = sy.min(self.rows - 1);
            }
            _ => {}
        }
    }

    /// Feed raw terminal bytes into the virtual 80x25 screen.
    pub fn feed(&mut self, chunk: &[u8]) {
        let data = if self.pending.is_empty() {
            chunk.to_vec()
        } else {
            let mut combined = std::mem::take(&mut self.pending);
            combined.extend_from_slice(chunk);
            combined
        };

        let mut i = 0;
        let n = data.len();
        while i < n {
            let c = data[i];
            if c == 0x1b {
                if i + 1 >= n {
                    self.pending.extend_from_slice(&data[i..]);
                    break;
                }
                if data[i + 1] != b'[' {
                    i += 2;
                    continue;
                }
                let mut j = i + 2;
                while j < n && (0x30..=0x3f).contains(&data[j]) {
                    j += 1;
                }
                if j >= n {
                    self.pending.extend_from_slice(&data[i..]);
                    break;
                }
                let raw_body = String::from_utf8_lossy(&data[i + 2..j]);
                let body = raw_body.trim_start_matches(['?', '=', '<', '>']);
                let params: Vec<u16> = if body.is_empty() {
                    Vec::new()
                } else {
                    body.split(';')
                        .map(|p| p.parse::<u16>().unwrap_or(0))
                        .collect()
                };
                self.apply_csi(data[j], &params);
                i = j + 1;
                continue;
            }

            i += 1;
            match c {
                b'\r' => self.x = 0,
                b'\n' => {
                    self.y += 1;
                    if self.y >= self.rows {
                        self.scroll();
                    }
                }
                0x08 => self.x = self.x.saturating_sub(1),
                0x09 => self.x = ((self.x / 8 + 1) * 8).min(self.cols - 1),
                0x07 | 0x00 => {}
                _ => {
                    let attr = self.sgr.format_attr();
                    self.cells[self.y][self.x] = (c, attr);
                    self.x += 1;
                    if self.x >= self.cols {
                        self.x = 0;
                        self.y += 1;
                        if self.y >= self.rows {
                            self.scroll();
                        }
                    }
                }
            }
        }
    }

    /// Emit minimal VT/ANSI escape bytes updating changed cells on the host terminal.
    pub fn render(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut last = self.term_attr.take();
        let mut pos_buf = String::new();

        for y in 0..self.rows {
            let mut x = 0;
            while x < self.cols {
                let is_bottom_right = y == self.rows - 1 && x == self.cols - 1;
                if is_bottom_right || self.cells[y][x] == self.shown[y][x] {
                    x += 1;
                    continue;
                }
                pos_buf.clear();
                let _ = write!(&mut pos_buf, "\x1b[{};{}H", y + 1, x + 1);
                out.extend_from_slice(pos_buf.as_bytes());
                while x < self.cols && self.cells[y][x] != self.shown[y][x] {
                    if y == self.rows - 1 && x == self.cols - 1 {
                        break;
                    }
                    let (ch, ref attr) = self.cells[y][x];
                    if last.as_deref() != Some(attr.as_str()) {
                        if attr.is_empty() {
                            out.extend_from_slice(b"\x1b[0m");
                        } else {
                            out.extend_from_slice(b"\x1b[0;");
                            out.extend_from_slice(attr.as_bytes());
                            out.push(b'm');
                        }
                        last = Some(attr.clone());
                    }
                    out.push(ch);
                    self.shown[y][x] = self.cells[y][x].clone();
                    x += 1;
                }
            }
        }

        self.term_attr = last;
        out
    }
}
