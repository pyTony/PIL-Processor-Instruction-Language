//! MANDELG, written directly in Rust (not translated from the DOS binary).
//!
//! Mandelbrot in a resizable Win32 window, no external crates, Windows only.
//!
//!   mandelg4.exe [width height]      starting window size, default 1024 768
//!
//! The picture always fills the window with square pixels. Make the window
//! bigger and pixels are added at the edges (the scale and centre stay); make it
//! smaller and the edges are cut. If it gets too slow, r makes the picture coarser
//! (each picture pixel covers 2x2, 3x3 ... screen pixels), R makes it finer again.
//!
//! Mouse:  left click = zoom in (x3) at the click, right click = zoom out,
//!         left button drag = pan (the picture follows the mouse, only the newly
//!         uncovered strip is calculated).
//! Keys:   T true colour (smooth gradient) / classic 256-colour look
//!         C colour cycling on/off      [ ] cycling slower / faster
//!         P next colour scheme         r / R lower / higher resolution
//!         0 reset the view             Q or Esc quit
//!
//! All CPU threads are used for the calculation; the window stays responsive and
//! any click, drag, resize or key interrupts it at once.
//!
//! Depth: plain f64 until the pixel step nears f64's resolution, then
//! double-double (two f64 per number, ~106 bits) down to a pixel size of 1e-26.
//! The view centre is always kept as hi + lo, so deep zooms do not lose it.
//!
//! Drawing: 9x9 blocks, then 3x3, then single pixels; every pixel is computed
//! once with a small iteration budget. Pixels still undecided are then redone
//! with 4x the budget, again and again up to ITER_CAP, so fast pixels finish
//! first and slow ones refine the picture. Interior points are recognised by
//! the cardioid/bulb tests and by cycle detection, so they stop early.
//!
//! Each pixel stores a smooth (fractional) iteration value; colours are made from
//! it when the picture is shown, so cycling and recolouring never recalculate.
//!
//! HUD line: "Z<level>[D] B<budget> P<undecided> <time> <VGA|TC> <w>x<h>[/div] [CYC] (<cx>,<cy>)".
//!
//! Build: rustc --edition=2021 -C opt-level=3 -C strip=symbols -C panic=abort \
//!        -C lto=fat -C codegen-units=1 mandelg4.rs
#![cfg_attr(windows, windows_subsystem = "windows")]

const DEFAULT_W: usize = 1024;
const DEFAULT_H: usize = 768;
/// Black band at the top where the HUD text is drawn.
const HUD_ROWS: usize = 20;

/// Iteration budget of the first sweep; later passes multiply it by 4.
const START_BUDGET: i32 = 64;
/// Stop refining here (64 * 4^8).
const ITER_CAP: i32 = 1 << 22;
/// Pixel step below which f64 runs out of bits (about 100 ulps per pixel).
const DEEP_STEP: f64 = 1.0e-13;
/// Smallest pixel size for double-double zoom-in: about 1e6 x its rounding unit;
/// deeper, per-pixel iteration counts get noisy.
const MIN_STEP: f64 = 1.0e-26;
/// Cycle-detection tolerance (about 100x the rounding noise of each format).
const PERIOD_EPS: f64 = 1.0e-14;
const PERIOD_EPS_DD: f64 = 1.0e-29;
/// Escape radius squared. Big, so the smooth iteration value is accurate.
const BAILOUT2: f64 = 65536.0;
/// Views kept for exact zoom out (older ones fall back to a block preview).
const HISTORY_MAX: usize = 16;
/// Resolution divisors (screen pixels per picture pixel), steps of r / R.
const RES_DIVS: [usize; 6] = [1, 2, 3, 4, 6, 8];
/// Marks a result a worker never reached.
const NOT_DONE: u64 = u64::MAX;

#[derive(Clone, Copy, PartialEq)]
enum Event {
    ZoomIn(i32, i32),
    ZoomOut(i32, i32),
    DragStart,
    /// Picture moved by this many pixels (dragged right/down = positive).
    Pan(i32, i32),
    ToggleTrue,
    ToggleCycle,
    SlowerCycle,
    FasterCycle,
    NextScheme,
    /// New window client size.
    Resize(i32, i32),
    ResDown,
    ResUp,
    Reset,
    Quit,
}

// ---- double-double: value = hi + lo, |lo| <= half an ulp of hi ----
// Rust never fuses or reassociates float ops, so the error-free transforms are safe.

fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let bb = s - a;
    (s, (a - (s - bb)) + (b - bb))
}

/// Needs |a| >= |b| (or a == 0).
fn quick_two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    (s, b - (s - a))
}

fn split(a: f64) -> (f64, f64) {
    let t = 134_217_729.0 * a; // 2^27 + 1
    let hi = t - (t - a);
    (hi, a - hi)
}

/// p + e == a * b exactly (Dekker; no FMA needed).
fn two_prod(a: f64, b: f64) -> (f64, f64) {
    let p = a * b;
    let (ah, al) = split(a);
    let (bh, bl) = split(b);
    (p, ((ah * bh - p) + ah * bl + al * bh) + al * bl)
}

#[derive(Clone, Copy)]
struct Dd {
    hi: f64,
    lo: f64,
}

impl Dd {
    const ZERO: Dd = Dd { hi: 0.0, lo: 0.0 };
    fn add(self, o: Dd) -> Dd {
        let (s, e) = two_sum(self.hi, o.hi);
        let (hi, lo) = quick_two_sum(s, e + (self.lo + o.lo));
        Dd { hi, lo }
    }
    fn sub(self, o: Dd) -> Dd {
        let (s, e) = two_sum(self.hi, -o.hi);
        let (hi, lo) = quick_two_sum(s, e + (self.lo - o.lo));
        Dd { hi, lo }
    }
    fn mul(self, o: Dd) -> Dd {
        let (p, e) = two_prod(self.hi, o.hi);
        let (hi, lo) = quick_two_sum(p, e + (self.hi * o.lo + self.lo * o.hi));
        Dd { hi, lo }
    }
    fn sqr(self) -> Dd {
        let (p, e) = two_prod(self.hi, self.hi);
        let (hi, lo) = quick_two_sum(p, e + 2.0 * self.hi * self.lo);
        Dd { hi, lo }
    }
    fn mul2(self) -> Dd {
        Dd { hi: self.hi * 2.0, lo: self.lo * 2.0 }
    }
    /// self + off, for an f64 offset (pixel offsets only need relative precision).
    fn shifted(self, off: f64) -> Dd {
        let (s, e) = two_sum(self.hi, off);
        let (hi, lo) = quick_two_sum(s, e + self.lo);
        Dd { hi, lo }
    }
    fn near(self, o: Dd, eps: f64) -> bool {
        ((self.hi - o.hi) + (self.lo - o.lo)).abs() < eps
    }
}

/// Outcome of iterating one point.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Res {
    /// iteration count and smooth (fractional) iteration value
    Escaped(i32, f32),
    Inside,    // periodic orbit or main cardioid / period-2 bulb
    Undecided, // budget used up
}

impl Res {
    /// (smooth value to store: 0 = black, decided?)
    fn value(self) -> (f32, bool) {
        match self {
            Res::Escaped(_, mu) => (mu.max(0.01), true),
            Res::Inside => (0.0, true),
            Res::Undecided => (0.0, false),
        }
    }
}

/// mu = n + 1 - log2(log2|z|), for |z|^2 = m2 beyond the bailout.
fn smooth(iter: i32, m2: f64) -> f32 {
    let log2_z = 0.5 * m2.log2();
    (iter as f64 + 1.0 - log2_z.log2()) as f32
}

fn calc(px: f64, py: f64, budget: i32) -> Res {
    let xq = px - 0.25;
    let y2 = py * py;
    let q = xq * xq + y2;
    if q * (q + xq) < 0.25 * y2 {
        return Res::Inside;
    }
    let xb = px + 1.0;
    if xb * xb + y2 < 0.0625 {
        return Res::Inside;
    }
    let (mut x, mut y) = (0.0f64, 0.0f64);
    let (mut sx, mut sy) = (0.0f64, 0.0f64);
    let mut next = 8i32;
    let mut iter = 0;
    while iter < budget {
        let (xx, yy) = (x * x, y * y);
        let m2 = xx + yy;
        if m2 > BAILOUT2 {
            return Res::Escaped(iter, smooth(iter, m2));
        }
        let nx = xx - yy + px;
        y = 2.0 * x * y + py;
        x = nx;
        iter += 1;
        // Brent cycle detection: back at the saved point means inside the set.
        if (x - sx).abs() < PERIOD_EPS && (y - sy).abs() < PERIOD_EPS {
            return Res::Inside;
        }
        if iter == next {
            sx = x;
            sy = y;
            next = next.saturating_mul(2);
        }
    }
    Res::Undecided
}

fn calc_dd(cx: Dd, cy: Dd, budget: i32) -> Res {
    let (mut x, mut y) = (Dd::ZERO, Dd::ZERO);
    let (mut sx, mut sy) = (Dd::ZERO, Dd::ZERO);
    let mut next = 8i32;
    let mut iter = 0;
    while iter < budget {
        let (xx, yy) = (x.sqr(), y.sqr());
        let m2 = xx.hi + yy.hi;
        if m2 > BAILOUT2 {
            return Res::Escaped(iter, smooth(iter, m2));
        }
        let nx = xx.sub(yy).add(cx);
        y = x.mul(y).mul2().add(cy);
        x = nx;
        iter += 1;
        if x.near(sx, PERIOD_EPS_DD) && y.near(sy, PERIOD_EPS_DD) {
            return Res::Inside;
        }
        if iter == next {
            sx = x;
            sy = y;
            next = next.saturating_mul(2);
        }
    }
    Res::Undecided
}

// ---- colours ----

/// The classic 256-colour palette entry i (1..=254), 6-bit values scaled to 8 bits.
fn classic_color(i: i32) -> [u8; 3] {
    let (r, g, b) = if i < 64 {
        (0, i / 2, i)
    } else if i < 128 {
        (i - 64, 31 + (i - 64) / 2, 63)
    } else if i < 192 {
        (63, 63 - (i - 128) / 2, 63 - (i - 128))
    } else {
        (63 - (i - 192), 31 - (i - 192) / 2, 0)
    };
    let s = |v: i32| (v * 255 / 63) as u8;
    [s(r), s(g), s(b)]
}

fn rainbow_color(k: usize) -> [u8; 3] {
    let t = k as f64 / 254.0 * std::f64::consts::TAU;
    let c = |ph: f64| (127.5 + 127.5 * (t - ph).cos()) as u8;
    [c(0.0), c(2.094_395), c(4.188_790)]
}

/// Turns smooth iteration values into colours. One colour step = 1/12 iteration,
/// the classic palette's 254-entry loop; `phase` rotates it (colour cycling).
struct Shader {
    scheme: u8,
    true_color: bool,
    phase: f64,
    lut: [[u8; 3]; 254],
}

impl Shader {
    fn new() -> Self {
        let mut s = Shader { scheme: 0, true_color: false, phase: 0.0, lut: [[0; 3]; 254] };
        s.rebuild();
        s
    }
    fn rebuild(&mut self) {
        for k in 0..254 {
            self.lut[k] = if self.scheme == 0 { classic_color(k as i32 + 1) } else { rainbow_color(k) };
        }
    }
    fn shade(&self, mu: f32) -> u32 {
        if mu <= 0.0 {
            return 0xff00_0000;
        }
        if self.true_color {
            // smooth: blend the two neighbouring palette entries
            let q = (mu as f64 * 12.0 + 24.0 + self.phase).rem_euclid(254.0);
            let k = (q as usize).min(253);
            let f = q - k as f64;
            let (a, b) = (self.lut[k], self.lut[(k + 1) % 254]);
            let mix = |i: usize| (a[i] as f64 + (b[i] as f64 - a[i] as f64) * f + 0.5) as u32;
            0xff00_0000 | mix(0) << 16 | mix(1) << 8 | mix(2)
        } else {
            // classic: whole iterations, palette entry 1 + (12*iter + 24) % 254
            let k = ((mu.floor() as i64) * 12 + 24 + self.phase as i64).rem_euclid(254) as usize;
            let c = self.lut[k];
            0xff00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32
        }
    }
}

/// A finished view kept so zoom out can bring the wider region back unchanged.
/// `state` says which of its pixels are final (see App::state).
struct Saved {
    w: usize,
    h: usize,
    mu: Vec<f32>,
    state: Vec<u8>,
    cx: Dd,
    cy: Dd,
    span_x: f64,
    span_y: f64,
    zoom: i32,
    dx: f64,
    dy: f64,
}

/// Everything a worker thread needs to calculate a pixel (Copy, no references).
#[derive(Clone, Copy)]
struct View {
    deep: bool,
    budget: i32,
    xmin: f64,
    ymin: f64,
    dx: f64,
    dy: f64,
    cx: Dd,
    cy: Dd,
    half_w: i32,
    half_h: i32,
}

impl View {
    /// c = centre + pixel offset, as double-doubles. Offsets only need relative precision.
    fn coords(&self, col: i32, row: i32) -> (Dd, Dd) {
        let ox = (col - self.half_w) as f64 * self.dx;
        let oy = (row - self.half_h) as f64 * self.dy;
        (self.cx.shifted(ox), self.cy.shifted(oy))
    }
    fn res(&self, col: i32, row: i32) -> Res {
        if self.deep {
            let (cx, cy) = self.coords(col, row);
            calc_dd(cx, cy, self.budget)
        } else {
            calc(
                self.xmin + col as f64 * self.dx,
                self.ymin + row as f64 * self.dy,
                self.budget,
            )
        }
    }
}

struct App {
    /// Window client size and the resolution divisor: the picture is
    /// (client / divisor) pixels, each shown divisor x divisor screen pixels.
    client_w: usize,
    client_h: usize,
    res_idx: usize,
    threads: usize,
    /// Picture size (even numbers).
    w: usize,
    h: usize,
    history: Vec<Saved>,
    /// Smooth iteration value per pixel; 0 = black (inside, undecided, or not computed).
    mu: Vec<f32>,
    temp_mu: Vec<f32>,
    /// Per pixel: 0 = never computed (value is only a block fill),
    /// 1 = computed, undecided at the budget used, 2 = final.
    state: Vec<u8>,
    temp_state: Vec<u8>,
    argb: Vec<u32>,
    shader: Shader,
    cycling: bool,
    cycle_speed: f64, // palette steps per second
    last_cycle: std::time::Instant,
    cx: Dd,
    cy: Dd,
    span_x: f64,
    span_y: f64,
    zoom: i32,
    deep: bool,
    budget: i32,
    iter_cap: i32,
    undecided: usize,
    frame_cs: i64,
    xmin: f64,
    ymin: f64,
    dx: f64,
    dy: f64,
    pending: Option<Event>,
    last_present: std::time::Instant,
}

fn fmt_fixed(mut v: f64, decimals: usize) -> String {
    let mut s = String::new();
    if v < 0.0 {
        s.push('-');
        v = -v;
    }
    if v >= 10.0 {
        s.push_str(">9");
        return s;
    }
    let digit = |v: &mut f64| {
        let mut d = 0;
        while d < 9 && *v >= 1.0 {
            *v -= 1.0;
            d += 1;
        }
        (b'0' + d) as char
    };
    s.push(digit(&mut v));
    s.push('.');
    for _ in 0..decimals {
        v *= 10.0;
        s.push(digit(&mut v));
    }
    s
}

fn fmt_time_cs(cs: i64) -> String {
    if cs < 0 {
        "...".into()
    } else {
        format!("{}.{:02}s", cs / 100, cs % 100)
    }
}

impl App {
    fn new(client_w: usize, client_h: usize) -> Self {
        let (cw, ch) = (client_w.clamp(64, 8192), client_h.clamp(64, 8192));
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let mut a = App {
            client_w: cw,
            client_h: ch,
            res_idx: if cw * ch > 2_100_000 { 1 } else { 0 }, // huge windows start at half resolution
            threads,
            w: 0,
            h: 0,
            history: Vec::new(),
            mu: Vec::new(),
            temp_mu: Vec::new(),
            state: Vec::new(),
            temp_state: Vec::new(),
            argb: Vec::new(),
            shader: Shader::new(),
            cycling: false,
            cycle_speed: 40.0,
            last_cycle: std::time::Instant::now(),
            cx: Dd::ZERO,
            cy: Dd::ZERO,
            span_x: 0.0,
            span_y: 0.0,
            zoom: 0,
            deep: false,
            budget: START_BUDGET,
            iter_cap: ITER_CAP,
            undecided: 0,
            frame_cs: -1,
            xmin: 0.0,
            ymin: 0.0,
            dx: 0.0,
            dy: 0.0,
            pending: None,
            last_present: std::time::Instant::now(),
        };
        let (w, h) = a.grid_size();
        (a.w, a.h) = (w, h);
        a.mu = vec![0.0; w * h];
        a.temp_mu = vec![0.0; w * h];
        a.state = vec![0; w * h];
        a.temp_state = vec![0; w * h];
        a.argb = vec![0xff00_0000; w * h];
        a.reset_view();
        a
    }
    fn div(&self) -> usize {
        RES_DIVS[self.res_idx]
    }
    /// Picture size for the current window and divisor: even, at least 32.
    fn grid_size(&self) -> (usize, usize) {
        let d = self.div();
        (((self.client_w / d) & !1).max(32), ((self.client_h / d) & !1).max(32))
    }
    fn reset_view(&mut self) {
        self.cx = Dd { hi: -0.6, lo: 0.0 };
        self.cy = Dd::ZERO;
        self.span_y = 2.4;
        self.span_x = 2.4 * self.w as f64 / self.h as f64; // square pixels
        self.zoom = 0;
    }
    fn clear_picture(&mut self) {
        self.mu.fill(0.0);
        self.state.fill(0);
    }

    /// Give the picture a new size, keeping the scale (pixel size) and the centre.
    /// Pixels already calculated keep their value and state; new edges are empty.
    fn set_size(&mut self, nw: usize, nh: usize) {
        if nw == self.w && nh == self.h {
            return;
        }
        let (dx, dy) = (self.span_x / self.w as f64, self.span_y / self.h as f64);
        let (ow, oh, niw, nih) = (self.w as i32, self.h as i32, nw as i32, nh as i32);
        // the centre pixel stays the centre pixel
        let (shx, shy) = (niw / 2 - ow / 2, nih / 2 - oh / 2);
        let mut mu = vec![0.0f32; nw * nh];
        let mut st = vec![0u8; nw * nh];
        for r in 0..oh {
            let nr = r + shy;
            if nr < 0 || nr >= nih {
                continue;
            }
            for c in 0..ow {
                let nc = c + shx;
                if nc < 0 || nc >= niw {
                    continue;
                }
                mu[nr as usize * nw + nc as usize] = self.mu[r as usize * self.w + c as usize];
                st[nr as usize * nw + nc as usize] = self.state[r as usize * self.w + c as usize];
            }
        }
        self.mu = mu;
        self.state = st;
        self.temp_mu = vec![0.0; nw * nh];
        self.temp_state = vec![0; nw * nh];
        self.argb = vec![0xff00_0000; nw * nh];
        self.w = nw;
        self.h = nh;
        self.span_x = dx * nw as f64;
        self.span_y = dy * nh as f64;
    }
    /// The window changed size: add or drop pixels at the edges.
    fn resize_to(&mut self, cw: usize, ch: usize) {
        if cw < 64 || ch < 64 {
            return; // minimised
        }
        self.client_w = cw;
        self.client_h = ch;
        let (nw, nh) = self.grid_size();
        self.set_size(nw, nh);
    }
    /// r / R: coarser or finer picture for the same window and the same view.
    /// Shows the old picture rescaled until the new one is calculated.
    fn change_res(&mut self, coarser: bool) -> bool {
        let old = self.res_idx;
        if coarser && old + 1 >= RES_DIVS.len() || !coarser && old == 0 {
            return false;
        }
        self.res_idx = if coarser { old + 1 } else { old - 1 };
        let ratio = RES_DIVS[self.res_idx] as f64 / RES_DIVS[old] as f64; // new pixel / old pixel
        let (dx, dy) = (self.span_x / self.w as f64 * ratio, self.span_y / self.h as f64 * ratio);
        let (ow, oh) = (self.w as i32, self.h as i32);
        let (nw, nh) = self.grid_size();
        let mut mu = vec![0.0f32; nw * nh];
        for r in 0..nh as i32 {
            let sr = oh / 2 + ((r - nh as i32 / 2) as f64 * ratio).round() as i32;
            if sr < 0 || sr >= oh {
                continue;
            }
            for c in 0..nw as i32 {
                let sc = ow / 2 + ((c - nw as i32 / 2) as f64 * ratio).round() as i32;
                if sc >= 0 && sc < ow {
                    mu[r as usize * nw + c as usize] = self.mu[sr as usize * self.w + sc as usize];
                }
            }
        }
        self.mu = mu;
        self.state = vec![0; nw * nh];
        self.temp_mu = vec![0.0; nw * nh];
        self.temp_state = vec![0; nw * nh];
        self.argb = vec![0xff00_0000; nw * nh];
        self.w = nw;
        self.h = nh;
        self.span_x = dx * nw as f64;
        self.span_y = dy * nh as f64;
        self.present();
        true
    }

    fn hud(&self) -> String {
        let mut s = format!(
            "Z{}{} B{} P{} {} {} {}x{}",
            self.zoom,
            if self.deep { "D" } else { "" },
            self.budget,
            self.undecided,
            fmt_time_cs(self.frame_cs),
            if self.shader.true_color { "TC" } else { "VGA" },
            self.w,
            self.h
        );
        if self.div() > 1 {
            s += &format!("/{}", self.div());
        }
        if self.cycling {
            s += " CYC";
        }
        if !self.deep {
            s += &format!(" ({},{})", fmt_fixed(self.cx.hi, 3), fmt_fixed(self.cy.hi, 3));
        }
        s
    }
    /// Colour the picture and show it (also advances colour cycling).
    fn present(&mut self) {
        self.advance_cycle();
        self.last_present = std::time::Instant::now();
        let band = HUD_ROWS * self.w;
        for (i, (&m, p)) in self.mu.iter().zip(self.argb.iter_mut()).enumerate() {
            *p = if i < band { 0xff00_0000 } else { self.shader.shade(m) };
        }
        let hud = self.hud();
        host::present(&self.argb, self.w, self.h, self.div(), &hud);
    }
    fn advance_cycle(&mut self) {
        let now = std::time::Instant::now();
        if self.cycling {
            let dt = now.duration_since(self.last_cycle).as_secs_f64();
            self.shader.phase = (self.shader.phase + self.cycle_speed * dt).rem_euclid(254.0);
        }
        self.last_cycle = now;
    }
    /// Gather input; true when an action was queued that must stop the render.
    /// Colour keys are handled on the spot and never interrupt.
    fn poll(&mut self) -> bool {
        host::pump();
        if self.last_present.elapsed().as_millis() >= 40 {
            self.present();
        }
        while let Some(ev) = host::next_event() {
            match ev {
                Event::ZoomOut(..) if self.span_x >= 25.0 => continue,
                Event::ZoomIn(..) if self.dx <= MIN_STEP => continue,
                Event::ToggleTrue => {
                    self.shader.true_color = !self.shader.true_color;
                    self.present();
                    continue;
                }
                Event::ToggleCycle => {
                    self.advance_cycle();
                    self.cycling = !self.cycling;
                    continue;
                }
                Event::SlowerCycle => {
                    self.cycle_speed = (self.cycle_speed / 2.0).max(2.5);
                    continue;
                }
                Event::FasterCycle => {
                    self.cycle_speed = (self.cycle_speed * 2.0).min(1280.0);
                    continue;
                }
                Event::NextScheme => {
                    self.shader.scheme = (self.shader.scheme + 1) % 2;
                    self.shader.rebuild();
                    self.present();
                    continue;
                }
                _ => {}
            }
            self.pending = Some(ev);
            return true;
        }
        false
    }

    fn view(&self) -> View {
        View {
            deep: self.deep,
            budget: self.budget,
            xmin: self.xmin,
            ymin: self.ymin,
            dx: self.dx,
            dy: self.dy,
            cx: self.cx,
            cy: self.cy,
            half_w: self.w as i32 / 2,
            half_h: self.h as i32 / 2,
        }
    }
    #[cfg(test)]
    fn deep_coords(&self, col: i32, row: i32) -> (Dd, Dd) {
        self.view().coords(col, row)
    }
    #[cfg(test)]
    fn pixel_res(&self, col: i32, row: i32) -> Res {
        self.view().res(col, row)
    }
    /// The clicked pixel becomes the new centre (kept exactly as hi + lo).
    fn move_center(&mut self, x: i32, y: i32) {
        self.cx = self.cx.shifted((x - self.w as i32 / 2) as f64 * self.dx);
        self.cy = self.cy.shifted((y - self.h as i32 / 2) as f64 * self.dy);
    }

    /// Zoom out shrinks the old frame 3x: each new pixel stands for a 3x3 block
    /// of old pixels around (x, y). Use the most frequent value of those nine
    /// (centre wins ties) instead of recalculating it.
    fn block_value(&self, x: i32, y: i32) -> f32 {
        let (w, h) = (self.w as i32, self.h as i32);
        let mut cells = [0f32; 9];
        let mut n = 0;
        for (dy, dx) in [(0, 0), (-1, -1), (-1, 0), (-1, 1), (0, -1), (0, 1), (1, -1), (1, 0), (1, 1)] {
            let (px, py) = (x + dx, y + dy);
            if px >= 0 && px < w && py >= 0 && py < h {
                cells[n] = self.mu[py as usize * self.w + px as usize];
                n += 1;
            }
        }
        let (mut best, mut best_count) = (cells[0], 0);
        for &c in &cells[..n] {
            let count = cells[..n].iter().filter(|&&o| o == c).count();
            if count > best_count {
                (best, best_count) = (c, count);
            }
        }
        best
    }

    /// Rescaled old picture while the new one renders. Zoom out: old pixels land
    /// exactly on new pixel positions, so their state is carried along and
    /// decided ones are not recomputed. Zoom in: everything is provisional.
    fn preview_zoom(&mut self, zoom_in: bool, click_x: i32, click_y: i32) {
        let (w, h) = (self.w as i32, self.h as i32);
        for r in 0..h {
            let sy = if zoom_in {
                click_y + (r - h / 2).div_euclid(3)
            } else {
                click_y + (r - h / 2) * 3
            };
            let row = r as usize * self.w;
            if sy < 0 || sy >= h {
                self.temp_mu[row..row + self.w].fill(0.0);
                self.temp_state[row..row + self.w].fill(0);
                continue;
            }
            for c in 0..w {
                let sx = if zoom_in {
                    click_x + (c - w / 2).div_euclid(3)
                } else {
                    click_x + (c - w / 2) * 3
                };
                let i = row + c as usize;
                if sx >= 0 && sx < w {
                    let si = sy as usize * self.w + sx as usize;
                    if zoom_in {
                        self.temp_mu[i] = self.mu[si];
                        self.temp_state[i] = 0;
                    } else {
                        self.temp_mu[i] = self.block_value(sx, sy);
                        self.temp_state[i] = self.state[si];
                    }
                } else {
                    self.temp_mu[i] = 0.0;
                    self.temp_state[i] = 0;
                }
            }
        }
        std::mem::swap(&mut self.mu, &mut self.temp_mu);
        std::mem::swap(&mut self.state, &mut self.temp_state);
        self.present();
    }

    /// Fill a block with a sample's value, only where nothing is computed yet.
    fn fill_block(&mut self, r0: i32, c0: i32, s: i32, value: f32) {
        for r in r0..(r0 + s).min(self.h as i32) {
            for c in c0..(c0 + s).min(self.w as i32) {
                let i = r as usize * self.w + c as usize;
                if self.state[i] == 0 {
                    self.mu[i] = value;
                }
            }
        }
    }
    fn count_undecided(&self) -> usize {
        self.state.iter().filter(|&&s| s == 1).count()
    }

    /// Calculate the pixels `todo` (indices) on all threads. This thread keeps
    /// polling the window meanwhile. Returns one packed result per pixel
    /// (value bits << 1 | decided, or NOT_DONE if stopped before reaching it)
    /// and whether an input event stopped the batch.
    fn compute_batch(&mut self, todo: &[u32]) -> (Vec<u64>, bool) {
        use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};
        let view = self.view();
        let w = self.w;
        let n = todo.len();
        let nthreads = self.threads.min(n).max(1);
        let out: Vec<AtomicU64> = (0..n).map(|_| AtomicU64::new(NOT_DONE)).collect();
        let next = AtomicUsize::new(0);
        let stop = AtomicBool::new(false);
        let finished = AtomicUsize::new(0);
        let main = std::thread::current();
        let mut interrupted = false;
        std::thread::scope(|s| {
            for _ in 0..nthreads {
                s.spawn(|| {
                    while !stop.load(Relaxed) {
                        let k = next.fetch_add(1, Relaxed);
                        if k >= n {
                            break;
                        }
                        let i = todo[k] as usize;
                        let (value, done) = view.res((i % w) as i32, (i / w) as i32).value();
                        out[k].store(((value.to_bits() as u64) << 1) | done as u64, Relaxed);
                    }
                    if finished.fetch_add(1, AcqRel) + 1 == nthreads {
                        main.unpark();
                    }
                });
            }
            while finished.load(Acquire) < nthreads {
                if !interrupted && self.poll() {
                    interrupted = true;
                    stop.store(true, Relaxed);
                }
                std::thread::park_timeout(std::time::Duration::from_millis(4));
            }
        });
        (out.into_iter().map(|a| a.into_inner()).collect(), interrupted)
    }

    /// Calculate and apply all of `todo`, batch by batch. `step` > 1: first sweep
    /// block size (each result also fills its block). `retry`: redo of undecided
    /// pixels (only decided results are stored). `chunk` adapts so a batch takes
    /// about 10-40 ms. True when interrupted.
    fn run_todo(&mut self, todo: &[u32], step: i32, retry: bool, chunk: &mut usize) -> bool {
        let mut pos = 0;
        while pos < todo.len() {
            let end = (pos + *chunk).min(todo.len());
            let t = std::time::Instant::now();
            let (out, interrupted) = self.compute_batch(&todo[pos..end]);
            for (k, &i) in todo[pos..end].iter().enumerate() {
                if out[k] == NOT_DONE {
                    continue;
                }
                let (value, done) = (f32::from_bits((out[k] >> 1) as u32), out[k] & 1 == 1);
                let i = i as usize;
                if retry {
                    if done {
                        self.state[i] = 2;
                        self.mu[i] = value;
                    }
                } else if done {
                    self.state[i] = 2;
                    self.mu[i] = value;
                    if step > 1 {
                        self.fill_block((i / self.w) as i32, (i % self.w) as i32, step, value);
                    }
                } else {
                    // Undecided: do not paint black over the zoomed-in preview (or the
                    // old picture); the pixel keeps its current colour until it is decided.
                    self.state[i] = 1;
                }
            }
            if interrupted {
                return true;
            }
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            if ms < 10.0 {
                *chunk = (*chunk * 2).min(1 << 17);
            } else if ms > 40.0 {
                *chunk = (*chunk / 2).max(self.threads * 4);
            }
            pos = end;
        }
        false
    }

    /// first_step is the block size of the first sweep: 9, 3 or 1.
    /// Phase 1: sweeps with block size 9, 3, 1; every never-computed sample is
    ///          computed once with the small budget and fills its block.
    /// Phase 2: undecided pixels are redone with budget x4, x16, ... until none
    ///          are left or iter_cap is reached.
    fn render(&mut self, first_step: i32) {
        let (w, h) = (self.w as i32, self.h as i32);
        // span / size, not (max - min) / size: that cancels badly when deep.
        self.dx = self.span_x / self.w as f64;
        self.dy = self.span_y / self.h as f64;
        self.xmin = self.cx.hi - self.span_x * 0.5;
        self.ymin = self.cy.hi - self.span_y * 0.5;
        self.deep = self.dx < DEEP_STEP;
        self.budget = START_BUDGET;
        self.undecided = 0;

        self.frame_cs = -1;
        self.present();
        let t0 = std::time::Instant::now();
        self.pending = None;
        let mut interrupted = false;
        let mut chunk = self.threads * 64;

        let mut step = first_step;
        while step >= 1 && !interrupted {
            let mut todo = Vec::new();
            let mut r = 0;
            while r < h {
                let mut c = 0;
                while c < w {
                    let i = r as usize * self.w + c as usize;
                    if self.state[i] == 0 {
                        todo.push(i as u32);
                    }
                    c += step;
                }
                r += step;
            }
            interrupted = self.run_todo(&todo, step, false, &mut chunk);
            step = if step == 1 { 0 } else { step / 3 };
        }

        if !interrupted {
            self.undecided = self.count_undecided();
            while self.undecided > 0 && self.budget < self.iter_cap && !interrupted {
                self.budget = self.budget.saturating_mul(4);
                self.present();
                let todo: Vec<u32> = (0..self.w * self.h)
                    .filter(|&i| self.state[i] == 1)
                    .map(|i| i as u32)
                    .collect();
                interrupted = self.run_todo(&todo, 1, true, &mut chunk);
                if !interrupted {
                    self.undecided = self.count_undecided();
                }
            }
        }

        if !interrupted {
            // Finished: pixels that never got decided are drawn black.
            for i in 0..self.w * self.h {
                if self.state[i] == 1 {
                    self.mu[i] = 0.0;
                }
            }
            self.frame_cs = (t0.elapsed().as_millis() / 10) as i64;
        }
        self.present();
    }

    /// Zoom out can reuse the saved wider view if it has the same size and
    /// exactly 3x our pixel size.
    fn history_fits(&self) -> bool {
        self.history.last().map_or(false, |v| {
            v.w == self.w && v.h == self.h && (v.dx - self.dx * 3.0).abs() <= v.dx * 1e-6
        })
    }

    fn run(&mut self) {
        self.clear_picture();
        self.render(9);
        loop {
            if self.pending.is_none() {
                self.poll();
            }
            let Some(ev) = self.pending.take() else {
                if self.cycling {
                    std::thread::sleep(std::time::Duration::from_millis(8));
                } else {
                    host::wait();
                }
                continue;
            };
            match ev {
                Event::ZoomIn(..) if self.dx <= MIN_STEP => {}
                Event::ZoomIn(x, y) => {
                    self.history.push(Saved {
                        w: self.w,
                        h: self.h,
                        mu: self.mu.clone(),
                        state: self.state.clone(),
                        cx: self.cx,
                        cy: self.cy,
                        span_x: self.span_x,
                        span_y: self.span_y,
                        zoom: self.zoom,
                        dx: self.dx,
                        dy: self.dy,
                    });
                    if self.history.len() > HISTORY_MAX {
                        self.history.remove(0);
                    }
                    self.preview_zoom(true, x, y);
                    self.move_center(x, y);
                    self.span_x /= 3.0;
                    self.span_y /= 3.0;
                    self.zoom += 1;
                    self.render(3);
                }
                Event::ZoomOut(x, y) if self.history_fits() => {
                    // The wider view we zoomed in from has the scale of the new
                    // view, so its pixels (with their state) are reused, shifted
                    // so the region is centred on the click.
                    let v = self.history.pop().unwrap();
                    let (ddx, ddy) = (self.cx.sub(v.cx), self.cy.sub(v.cy));
                    let want_x = (ddx.hi + ddx.lo) + (x - self.w as i32 / 2) as f64 * self.dx;
                    let want_y = (ddy.hi + ddy.lo) + (y - self.h as i32 / 2) as f64 * self.dy;
                    let shx = (want_x / v.dx).round() as i32;
                    let shy = (want_y / v.dy).round() as i32;
                    // Snap the centre to the saved pixel grid so shifted pixels are exact.
                    self.cx = v.cx.shifted(shx as f64 * v.dx);
                    self.cy = v.cy.shifted(shy as f64 * v.dy);
                    (self.span_x, self.span_y) = (v.span_x, v.span_y);
                    self.zoom = v.zoom;
                    let (w, h) = (self.w as i32, self.h as i32);
                    self.temp_mu.fill(0.0);
                    self.temp_state.fill(0);
                    let (c0, c1) = ((-shx).max(0), (w - shx).min(w) - 1);
                    let (r0, r1) = ((-shy).max(0), (h - shy).min(h) - 1);
                    if c0 <= c1 && r0 <= r1 {
                        for r in r0..=r1 {
                            for c in c0..=c1 {
                                let di = r as usize * self.w + c as usize;
                                let si = (r + shy) as usize * self.w + (c + shx) as usize;
                                self.temp_mu[di] = v.mu[si];
                                self.temp_state[di] = v.state[si];
                            }
                        }
                    }
                    std::mem::swap(&mut self.mu, &mut self.temp_mu);
                    std::mem::swap(&mut self.state, &mut self.temp_state);
                    self.render(9);
                }
                Event::ZoomOut(x, y) => {
                    if self.span_x < 25.0 {
                        self.preview_zoom(false, x, y);
                        self.move_center(x, y);
                        self.span_x *= 3.0;
                        self.span_y *= 3.0;
                        self.zoom -= 1;
                        self.render(9);
                    }
                }
                Event::DragStart => {} // the window shows the dragged picture; wait for Pan
                Event::Pan(sx, sy) => {
                    // The picture moved by (sx, sy) whole pixels: every old pixel keeps
                    // its place in the new grid, so it keeps its value and state.
                    if sx != 0 || sy != 0 {
                        self.cx = self.cx.shifted(-(sx as f64) * self.dx);
                        self.cy = self.cy.shifted(-(sy as f64) * self.dy);
                        let (w, h) = (self.w as i32, self.h as i32);
                        self.temp_mu.fill(0.0);
                        self.temp_state.fill(0);
                        for r in sy.max(0)..(h + sy).min(h) {
                            for c in sx.max(0)..(w + sx).min(w) {
                                let di = r as usize * self.w + c as usize;
                                let si = (r - sy) as usize * self.w + (c - sx) as usize;
                                self.temp_mu[di] = self.mu[si];
                                self.temp_state[di] = self.state[si];
                            }
                        }
                        std::mem::swap(&mut self.mu, &mut self.temp_mu);
                        std::mem::swap(&mut self.state, &mut self.temp_state);
                        self.present();
                    }
                    self.render(9); // computes only what is still missing
                }
                Event::Resize(cw, ch) => {
                    self.resize_to(cw as usize, ch as usize);
                    self.render(9); // also resumes a render the event interrupted
                }
                Event::ResDown => {
                    self.change_res(true);
                    self.render(3);
                }
                Event::ResUp => {
                    self.change_res(false);
                    self.render(3);
                }
                Event::Reset => {
                    self.reset_view();
                    self.history.clear();
                    self.clear_picture();
                    self.render(9);
                }
                Event::Quit => break,
                _ => {}
            }
        }
    }
}

#[cfg(windows)]
mod host {
    use super::Event;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicI32, AtomicIsize, AtomicUsize, Ordering};
    use std::sync::Mutex;

    static HWND: AtomicIsize = AtomicIsize::new(0);
    static IMG_W: AtomicUsize = AtomicUsize::new(0);
    static IMG_H: AtomicUsize = AtomicUsize::new(0);
    /// Screen pixels per picture pixel (the resolution divisor).
    static SCALE: AtomicUsize = AtomicUsize::new(1);
    /// While dragging: how far the picture is shifted, in picture pixels.
    static OFF_X: AtomicI32 = AtomicI32::new(0);
    static OFF_Y: AtomicI32 = AtomicI32::new(0);
    static EVENTS: Mutex<VecDeque<Event>> = Mutex::new(VecDeque::new());
    static PIXELS: Mutex<(Vec<u32>, String)> = Mutex::new((Vec::new(), String::new()));

    struct Drag {
        down: bool,
        dragging: bool,
        sx: i32,
        sy: i32,
    }
    static DRAG: Mutex<Drag> = Mutex::new(Drag { down: false, dragging: false, sx: 0, sy: 0 });

    #[repr(C)]
    struct Msg {
        hwnd: isize,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: [i32; 2],
        private: u32,
    }
    #[repr(C)]
    struct WndClass {
        style: u32,
        proc_: unsafe extern "system" fn(isize, u32, usize, isize) -> isize,
        cls_extra: i32,
        wnd_extra: i32,
        instance: isize,
        icon: isize,
        cursor: isize,
        background: isize,
        menu: *const u16,
        class_name: *const u16,
    }
    #[repr(C)]
    struct PaintStruct {
        hdc: isize,
        erase: i32,
        rc: [i32; 4],
        restore: i32,
        update: i32,
        reserved: [u8; 32],
    }
    #[repr(C)]
    struct BitmapInfo {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bits: u16,
        compression: u32,
        image: u32,
        xppm: i32,
        yppm: i32,
        used: u32,
        important: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(c: *const WndClass) -> u16;
        fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: isize, menu: isize, inst: isize, param: isize) -> isize;
        fn AdjustWindowRect(rc: *mut [i32; 4], style: u32, menu: i32) -> i32;
        fn ShowWindow(h: isize, cmd: i32) -> i32;
        fn DestroyWindow(h: isize) -> i32;
        fn PeekMessageW(m: *mut Msg, h: isize, min: u32, max: u32, remove: u32) -> i32;
        fn TranslateMessage(m: *const Msg) -> i32;
        fn DispatchMessageW(m: *const Msg) -> isize;
        fn DefWindowProcW(h: isize, m: u32, w: usize, l: isize) -> isize;
        fn WaitMessage() -> i32;
        fn GetDC(h: isize) -> isize;
        fn ReleaseDC(h: isize, dc: isize) -> i32;
        fn BeginPaint(h: isize, ps: *mut PaintStruct) -> isize;
        fn EndPaint(h: isize, ps: *const PaintStruct) -> i32;
        fn GetClientRect(h: isize, rc: *mut [i32; 4]) -> i32;
        fn LoadCursorW(inst: isize, name: usize) -> isize;
        fn SetCapture(h: isize) -> isize;
        fn ReleaseCapture() -> i32;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn StretchDIBits(dc: isize, xd: i32, yd: i32, wd: i32, hd: i32, xs: i32, ys: i32, ws: i32, hs: i32, bits: *const u32, bmi: *const BitmapInfo, usage: u32, rop: u32) -> i32;
        fn PatBlt(dc: isize, x: i32, y: i32, w: i32, h: i32, rop: u32) -> i32;
        fn SetTextColor(dc: isize, c: u32) -> u32;
        fn SetBkMode(dc: isize, mode: i32) -> i32;
        fn CreateFontW(h: i32, w: i32, e: i32, o: i32, weight: i32, i: u32, u: u32, s: u32, cs: u32, op: u32, cp: u32, q: u32, pf: u32, face: *const u16) -> isize;
        fn SelectObject(dc: isize, o: isize) -> isize;
        fn DeleteObject(o: isize) -> i32;
        fn TextOutA(dc: isize, x: i32, y: i32, s: *const u8, n: i32) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> isize;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    fn client(h: isize) -> (i32, i32) {
        let mut rc = [0i32; 4];
        unsafe { GetClientRect(h, &mut rc) };
        ((rc[2] - rc[0]).max(1), (rc[3] - rc[1]).max(1))
    }
    fn image_size() -> (i32, i32) {
        (IMG_W.load(Ordering::Relaxed) as i32, IMG_H.load(Ordering::Relaxed) as i32)
    }
    fn scale() -> i32 {
        SCALE.load(Ordering::Relaxed).max(1) as i32
    }
    /// Queue an event; a newer Resize replaces an older one still waiting.
    fn push(e: Event) {
        let mut q = EVENTS.lock().unwrap();
        if let Event::Resize(..) = e {
            if let Some(Event::Resize(..)) = q.back() {
                q.pop_back();
            }
        }
        q.push_back(e);
    }

    fn paint(h: isize, dc: isize) {
        let (cw, ch) = client(h);
        let (iw, ih) = image_size();
        let sc = scale();
        // while dragging: the picture is shifted (offset is in picture pixels)
        let (ox, oy) = (OFF_X.load(Ordering::Relaxed) * sc, OFF_Y.load(Ordering::Relaxed) * sc);
        let guard = PIXELS.lock().unwrap();
        if iw == 0 || guard.0.len() != (iw * ih) as usize {
            return;
        }
        let (dw, dh) = (iw * sc, ih * sc); // picture on screen: whole-number scale, square pixels
        let bmi = BitmapInfo {
            size: 40,
            width: iw,
            height: -ih,
            planes: 1,
            bits: 32,
            compression: 0,
            image: 0,
            xppm: 0,
            yppm: 0,
            used: 0,
            important: 0,
        };
        unsafe {
            if ox != 0 || oy != 0 {
                PatBlt(dc, 0, 0, cw, ch, 0x0000_0042); // BLACKNESS: area uncovered by the drag
            } else {
                // window larger than the picture (resize in progress, odd sizes): black edges
                if cw > dw {
                    PatBlt(dc, dw, 0, cw - dw, ch, 0x0000_0042);
                }
                if ch > dh {
                    PatBlt(dc, 0, dh, cw, ch - dh, 0x0000_0042);
                }
            }
            StretchDIBits(dc, ox, oy, dw, dh, 0, 0, iw, ih, guard.0.as_ptr(), &bmi, 0, 0x00CC_0020);
            let face = wide("Courier New");
            let font = CreateFontW(-16, 0, 0, 0, 700, 0, 0, 0, 0, 0, 0, 0, 49, face.as_ptr());
            let old = SelectObject(dc, font);
            SetBkMode(dc, 1);
            SetTextColor(dc, 0x00ff_ffff);
            TextOutA(dc, 4, 2, guard.1.as_ptr(), guard.1.len() as i32);
            SelectObject(dc, old);
            DeleteObject(font);
        }
    }

    /// Show a new picture (already coloured, one ARGB u32 per pixel) and HUD text.
    pub fn present(pixels: &[u32], w: usize, hgt: usize, scale: usize, hud: &str) {
        {
            IMG_W.store(w, Ordering::Relaxed);
            IMG_H.store(hgt, Ordering::Relaxed);
            SCALE.store(scale, Ordering::Relaxed);
            let mut g = PIXELS.lock().unwrap();
            g.0.clear();
            g.0.extend_from_slice(pixels);
            g.1 = hud.to_string();
        }
        let h = HWND.load(Ordering::Relaxed);
        unsafe {
            let dc = GetDC(h);
            paint(h, dc);
            ReleaseDC(h, dc);
        }
    }

    unsafe extern "system" fn wndproc(h: isize, msg: u32, w: usize, l: isize) -> isize {
        let (mx, my) = (l as i16 as i32, (l >> 16) as i16 as i32);
        // window position -> picture pixel
        let pic = |x: i32, y: i32| -> (i32, i32) {
            let (iw, ih) = image_size();
            let sc = scale();
            ((x / sc).clamp(0, iw - 1), (y / sc).clamp(0, ih - 1))
        };
        match msg {
            0x0201 => {
                // left button down: a click zooms in on release, a drag pans
                *DRAG.lock().unwrap() = Drag { down: true, dragging: false, sx: mx, sy: my };
                SetCapture(h);
            }
            0x0200 => {
                // mouse move
                let mut start_drag = false;
                let mut offset = None;
                {
                    let mut d = DRAG.lock().unwrap();
                    if d.down && (w & 1) != 0 {
                        let (ddx, ddy) = (mx - d.sx, my - d.sy);
                        if !d.dragging && ddx.abs().max(ddy.abs()) >= 5 {
                            d.dragging = true;
                            start_drag = true;
                        }
                        if d.dragging {
                            let sc = scale();
                            offset = Some((ddx / sc, ddy / sc));
                        }
                    }
                }
                if start_drag {
                    push(Event::DragStart);
                }
                if let Some((ox, oy)) = offset {
                    OFF_X.store(ox, Ordering::Relaxed);
                    OFF_Y.store(oy, Ordering::Relaxed);
                    let dc = GetDC(h);
                    paint(h, dc);
                    ReleaseDC(h, dc);
                }
            }
            0x0202 => {
                // left button up
                let (was_down, was_drag) = {
                    let mut d = DRAG.lock().unwrap();
                    let r = (d.down, d.dragging);
                    d.down = false;
                    d.dragging = false;
                    r
                };
                if was_down {
                    ReleaseCapture();
                    if was_drag {
                        let ox = OFF_X.swap(0, Ordering::Relaxed);
                        let oy = OFF_Y.swap(0, Ordering::Relaxed);
                        push(Event::Pan(ox, oy));
                    } else {
                        let (x, y) = pic(mx, my);
                        push(Event::ZoomIn(x, y));
                    }
                }
            }
            0x0204 => {
                let (x, y) = pic(mx, my);
                push(Event::ZoomOut(x, y));
            }
            0x0102 => match w as u8 {
                27 | b'q' | b'Q' => push(Event::Quit),
                b'0' => push(Event::Reset),
                b'r' => push(Event::ResDown),
                b'R' => push(Event::ResUp),
                b't' | b'T' => push(Event::ToggleTrue),
                b'c' | b'C' => push(Event::ToggleCycle),
                b'[' => push(Event::SlowerCycle),
                b']' => push(Event::FasterCycle),
                b'p' | b'P' => push(Event::NextScheme),
                _ => {}
            },
            0x0005 => {
                // WM_SIZE: new client size (ignore minimise)
                if w != 1 {
                    push(Event::Resize((l & 0xffff) as i32, ((l >> 16) & 0xffff) as i32));
                }
            }
            0x0010 => push(Event::Quit),
            0x0014 => return 1,
            0x000F => {
                let mut ps: PaintStruct = unsafe { std::mem::zeroed() };
                let dc = BeginPaint(h, &mut ps);
                paint(h, dc);
                EndPaint(h, &ps);
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(h, msg, w, l)
    }

    /// w x h = wanted client area (the picture area) of the window.
    pub fn init(w: usize, h: usize) {
        unsafe {
            let inst = GetModuleHandleW(std::ptr::null());
            let class = wide("PilMandelgRust");
            let wc = WndClass {
                style: 0,
                proc_: wndproc,
                cls_extra: 0,
                wnd_extra: 0,
                instance: inst,
                icon: 0,
                cursor: LoadCursorW(0, 32512),
                background: 0,
                menu: std::ptr::null(),
                class_name: class.as_ptr(),
            };
            RegisterClassW(&wc);
            let style = 0x00CF_0000; // WS_OVERLAPPEDWINDOW
            let mut rc = [0, 0, w as i32, h as i32]; // client area
            AdjustWindowRect(&mut rc, style, 0);
            let title = wide("MANDELG (Rust)");
            let hw = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), style, 60, 40, rc[2] - rc[0], rc[3] - rc[1], 0, 0, inst, 0);
            HWND.store(hw, Ordering::Relaxed);
            ShowWindow(hw, 5);
        }
    }
    pub fn pump() {
        unsafe {
            let mut m: Msg = std::mem::zeroed();
            while PeekMessageW(&mut m, 0, 0, 0, 1) != 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
    pub fn wait() {
        unsafe { WaitMessage() };
    }
    pub fn next_event() -> Option<Event> {
        EVENTS.lock().unwrap().pop_front()
    }
    pub fn close() {
        unsafe { DestroyWindow(HWND.load(Ordering::Relaxed)) };
    }
}

#[cfg(not(windows))]
mod host {
    use super::Event;
    pub fn init(_: usize, _: usize) {
        eprintln!("MANDELG (Rust) currently needs Windows");
        std::process::exit(1);
    }
    pub fn present(_: &[u32], _: usize, _: usize, _: usize, _: &str) {}
    pub fn pump() {}
    pub fn wait() {}
    pub fn next_event() -> Option<Event> {
        None
    }
    pub fn close() {}
}

fn main() {
    let mut args = std::env::args().skip(1).filter_map(|a| a.parse::<usize>().ok());
    let w = args.next().unwrap_or(DEFAULT_W);
    let h = args.next().unwrap_or(DEFAULT_H);
    let mut app = App::new(w, h);
    host::init(app.client_w, app.client_h);
    app.run();
    host::close();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rnd(s: &mut u64) -> f64 {
        *s ^= *s << 13;
        *s ^= *s >> 7;
        *s ^= *s << 17;
        0.5 + (*s >> 11) as f64 / (1u64 << 53) as f64 * 1.5
    }

    #[test]
    fn two_prod_is_exact() {
        let mut s = 0x1234_5678_9abc_def1u64;
        for _ in 0..200_000 {
            let (a, b) = (rnd(&mut s) * 1e3, rnd(&mut s) * 1e-3);
            let (p, e) = two_prod(a, b);
            assert_eq!(e, a.mul_add(b, -p)); // fma gives the exact rounding error
        }
    }

    #[test]
    fn dd_square_keeps_low_bits() {
        let x = Dd { hi: 1.0, lo: 2f64.powi(-60) };
        let r = x.sqr();
        assert_eq!(r.hi, 1.0);
        assert!((r.lo - 2f64.powi(-59)).abs() < 2f64.powi(-110));
    }

    #[test]
    fn smooth_value_is_continuous_across_iterations() {
        // |z|^2 just below and just above the next iteration's value should give nearby mu
        let a = smooth(10, 70000.0);
        let b = smooth(11, 70000.0f64.powi(2));
        assert!((a - b).abs() < 0.2, "{a} {b}");
    }

    #[test]
    fn classic_mode_matches_original_palette_formula() {
        let sh = Shader::new();
        for iter in [1, 5, 77, 300, 1234] {
            let idx = 1 + ((iter * 12 + 24) % 254);
            let c = classic_color(idx);
            let want = 0xff00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
            assert_eq!(sh.shade(iter as f32 + 0.4), want);
        }
        assert_eq!(sh.shade(0.0), 0xff00_0000);
    }

    #[test]
    fn true_color_blends_and_cycles() {
        let mut sh = Shader::new();
        sh.true_color = true;
        let (a, b) = (sh.shade(100.0), sh.shade(100.04));
        assert_ne!(a, b); // sub-iteration change shows up
        let before = sh.shade(50.0);
        sh.phase = 17.0;
        assert_ne!(sh.shade(50.0), before); // cycling changes colours
        sh.phase = 254.0 % 254.0;
        assert_eq!(sh.shade(50.0), before); // full loop returns
    }

    /// Undecided pixels keep the preview colour instead of turning black.
    #[test]
    fn undecided_keeps_preview() {
        let mut a = App::new(160, 120);
        a.dx = a.span_x / a.w as f64;
        a.dy = a.span_y / a.h as f64;
        a.xmin = a.cx.hi - a.span_x * 0.5;
        a.ymin = a.cy.hi - a.span_y * 0.5;
        a.budget = 3; // far too small: most pixels stay undecided
        a.mu.fill(7.0); // stands for the zoomed-in preview
        let todo: Vec<u32> = (0..(a.w * a.h) as u32).collect();
        let mut chunk = 256;
        assert!(!a.run_todo(&todo, 1, false, &mut chunk));
        let undecided = a.state.iter().filter(|&&s| s == 1).count();
        assert!(undecided > 1000);
        for i in 0..a.w * a.h {
            if a.state[i] == 1 {
                assert_eq!(a.mu[i], 7.0);
            }
        }
    }

    /// Same pixels whatever the thread count.
    #[test]
    fn parallel_matches_serial() {
        let mut a = App::new(200, 150);
        a.threads = 1;
        a.iter_cap = 1024;
        a.render(9);
        let mut b = App::new(200, 150);
        b.threads = 6;
        b.iter_cap = 1024;
        b.render(9);
        assert!(a.mu.iter().zip(&b.mu).all(|(x, y)| x.to_bits() == y.to_bits()));
        assert_eq!(a.state, b.state);
        // and a deep view too
        for app in [&mut a, &mut b] {
            app.cx = Dd { hi: -0.743_643_887_037_158_7, lo: 1.7e-18 };
            app.cy = Dd { hi: 0.131_825_904_205_311_97, lo: -2.1e-18 };
            app.span_x = 4.0e-14;
            app.span_y = 3.0e-14;
            app.clear_picture();
            app.iter_cap = 1024;
            app.render(9);
        }
        assert!(a.deep && b.deep);
        assert!(a.mu.iter().zip(&b.mu).all(|(x, y)| x.to_bits() == y.to_bits()));
    }

    /// Growing the window adds pixels at the edges and keeps the scale and the old pixels.
    #[test]
    fn resize_keeps_scale_and_pixels() {
        let mut a = App::new(160, 120);
        a.iter_cap = 512;
        a.render(9);
        let dx = a.dx;
        a.resize_to(220, 170);
        assert_eq!((a.w, a.h), (220, 170));
        a.render(9);
        assert!((a.dx - dx).abs() < dx * 1e-12, "scale changed");
        assert!(a.state.iter().all(|&s| s != 0));
        let mut b = App::new(220, 170);
        b.iter_cap = 512;
        b.cx = a.cx;
        b.cy = a.cy;
        b.span_x = dx * 220.0;
        b.span_y = dx * 170.0;
        b.render(9);
        let diff = a.mu.iter().zip(&b.mu).enumerate()
            .filter(|(i, (x, y))| *i >= HUD_ROWS * 220 && (**x - **y).abs() > 1e-3).count();
        println!("resize: {diff} of {} differ", 220 * 170);
        assert!(diff * 200 < 220 * 170);
    }

    /// r / R: coarser/finer picture, same view (span) and square pixels.
    #[test]
    fn resolution_change_keeps_view() {
        let mut a = App::new(400, 300);
        a.iter_cap = 256;
        a.render(9);
        let (span_x, span_y, w0) = (a.span_x, a.span_y, a.w);
        assert!(a.change_res(true));
        assert_eq!((a.w, a.h), (200, 150));
        assert!((a.span_x - span_x).abs() < 1e-12 && (a.span_y - span_y).abs() < 1e-12);
        assert!(((a.span_x / a.w as f64) - (a.span_y / a.h as f64)).abs() < 1e-12); // square
        assert!(a.change_res(false));
        assert_eq!(a.w, w0);
        assert!(!a.change_res(false)); // already finest
    }

    /// Whole default-style view and a deep one: every pixel gets computed.
    #[test]
    fn render_smoke() {
        let mut app = App::new(240, 180);
        app.threads = 1;
        app.iter_cap = 4096;
        app.render(9);
        assert!(app.state.iter().all(|&s| s != 0));
        assert!(!app.deep);
        println!("default view: budget {} undecided {}", app.budget, app.undecided);

        app.cx = Dd { hi: -0.743_643_887_037_158_7, lo: 0.0 };
        app.cy = Dd { hi: 0.131_825_904_205_311_97, lo: 0.0 };
        app.span_x = 3.2e-20;
        app.span_y = 2.4e-20;
        app.clear_picture();
        app.render(9);
        assert!(app.deep);
        assert!(app.state.iter().all(|&s| s != 0));
        println!("deep view: budget {} undecided {}", app.budget, app.undecided);
    }

    /// Panning by whole pixels keeps pixel values: shifted picture == recomputed picture.
    #[test]
    fn pan_reuse_matches_recompute() {
        let mut a = App::new(160, 120);
        a.iter_cap = 1024;
        a.render(9);
        let (sx, sy) = (23i32, -17i32);
        // pan a
        a.cx = a.cx.shifted(-(sx as f64) * a.dx);
        a.cy = a.cy.shifted(-(sy as f64) * a.dy);
        let (w, h) = (a.w as i32, a.h as i32);
        let old_mu = a.mu.clone();
        let mut shifted = vec![0f32; a.w * a.h];
        for r in sy.max(0)..(h + sy).min(h) {
            for c in sx.max(0)..(w + sx).min(w) {
                shifted[r as usize * a.w + c as usize] = old_mu[(r - sy) as usize * a.w + (c - sx) as usize];
            }
        }
        // recompute the same view from scratch
        let mut b = App::new(160, 120);
        b.iter_cap = 1024;
        b.cx = a.cx;
        b.cy = a.cy;
        b.render(9);
        let mut diff = 0;
        let mut total = 0;
        for r in sy.max(0)..(h + sy).min(h) {
            for c in sx.max(0)..(w + sx).min(w) {
                let i = r as usize * a.w + c as usize;
                total += 1;
                if (shifted[i] - b.mu[i]).abs() > 1e-3 && r as usize >= HUD_ROWS {
                    diff += 1;
                }
            }
        }
        println!("pan reuse: {diff} of {total} differ");
        assert!(diff * 200 < total); // < 0.5%: only grid-rounding level differences
    }

    /// MG_DUMP=<dir>: write pictures for a visual check.
    #[test]
    fn dump_pictures() {
        let Ok(dir) = std::env::var("MG_DUMP") else { return };
        let mut app = App::new(480, 360);
        app.iter_cap = 4096;
        app.render(9);
        let write = |app: &mut App, name: &str| {
            app.present();
            let mut out = format!("P6\n{} {}\n255\n", app.w, app.h).into_bytes();
            for &p in &app.argb {
                out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
            }
            std::fs::write(format!("{dir}/{name}.ppm"), out).unwrap();
        };
        write(&mut app, "classic");
        app.shader.true_color = true;
        write(&mut app, "true");
        app.shader.scheme = 1;
        app.shader.rebuild();
        app.shader.phase = 60.0;
        write(&mut app, "rainbow_cycled");
        // zoomed-in boundary view, true colour classic scheme
        app.shader.scheme = 0;
        app.shader.rebuild();
        app.shader.phase = 0.0;
        app.cx = Dd { hi: -0.743_643_887_037_158_7, lo: 0.0 };
        app.cy = Dd { hi: 0.131_825_904_205_311_97, lo: 0.0 };
        app.span_y = 3.0e-4;
        app.span_x = app.span_y * 480.0 / 360.0;
        app.clear_picture();
        app.render(9);
        write(&mut app, "zoom");
    }

    fn code(r: Res) -> i64 {
        match r {
            Res::Escaped(i, _) => i as i64,
            Res::Inside => -1,
            Res::Undecided => -2,
        }
    }

    /// Prints per-pixel results of the deep path for an outside high-precision check.
    /// DD_CASE = "cxhi cxlo cyhi cylo step budget nx ny" (f64 values as u64 bit patterns).
    #[test]
    fn dd_dump() {
        let Ok(spec) = std::env::var("DD_CASE") else { return };
        let v: Vec<u64> = spec.split_whitespace().map(|t| t.parse().unwrap()).collect();
        let f = |i: usize| f64::from_bits(v[i]);
        let (budget, nx, ny) = (v[5] as i32, v[6] as i32, v[7] as i32);
        let mut app = App::new(240, 180);
        app.cx = Dd { hi: f(0), lo: f(1) };
        app.cy = Dd { hi: f(2), lo: f(3) };
        app.dx = f(4);
        app.dy = f(4);
        app.deep = true;
        app.budget = budget;
        for j in 0..ny {
            for i in 0..nx {
                let (col, row) = (app.w as i32 / 2 + i - nx / 2, app.h as i32 / 2 + j - ny / 2);
                let (cx, cy) = app.deep_coords(col, row);
                let res = app.pixel_res(col, row);
                let plain = calc(cx.hi, cy.hi, budget);
                println!(
                    "P {} {} {} {} {} {} {} {}",
                    i, j, code(res), code(plain),
                    cx.hi.to_bits(), cx.lo.to_bits(), cy.hi.to_bits(), cy.lo.to_bits()
                );
            }
        }
    }
}
