//! YM3812 (OPL2) FM synthesizer and timers for AdLib / Sound Blaster 2.0.
use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use super::ports::PIT_HZ;

pub const OPL_RATE: u32 = 22_050;
const OPL2_CLOCK: f32 = 49_716.0; // 3.579545 MHz / 72
const T1_TICKS: u64 = (PIT_HZ as u64 * 80) / 1_000_000;  // ~95 PIT ticks (80 us)
const T2_TICKS: u64 = (PIT_HZ as u64 * 320) / 1_000_000; // ~382 PIT ticks (320 us)
const MAX_QUEUED_SAMPLES: usize = OPL_RATE as usize / 2;

const MULT_TABLE: [f32; 16] = [
    0.5, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0,
    8.0, 9.0, 10.0, 10.0, 12.0, 12.0, 15.0, 15.0,
];
const MOD_SLOTS: [usize; 9] = [0x00, 0x01, 0x02, 0x08, 0x09, 0x0A, 0x10, 0x11, 0x12];

#[derive(Clone, Copy, Debug, PartialEq)]
enum EnvState { Off, Attack, Decay, Sustain, Release }

#[derive(Clone, Copy, Debug)]
struct Operator {
    mult: u8,
    eg_type: bool,
    total_level: u8,
    attack: u8,
    decay: u8,
    sustain: u8,
    release: u8,
    waveform: u8,
    phase: f32,
    env_state: EnvState,
    env_level: f32,
    prev_out: [f32; 2],
}

impl Default for Operator {
    fn default() -> Self {
        Self {
            mult: 0, eg_type: false, total_level: 0x3F,
            attack: 0, decay: 0, sustain: 0, release: 0, waveform: 0,
            phase: 0.0, env_state: EnvState::Off, env_level: 0.0, prev_out: [0.0; 2],
        }
    }
}

impl Operator {
    fn key_on(&mut self) {
        self.phase = 0.0;
        self.env_state = EnvState::Attack;
    }
    fn key_off(&mut self) {
        if self.env_state != EnvState::Off {
            self.env_state = EnvState::Release;
        }
    }
    fn step_envelope(&mut self) -> f32 {
        let sr = OPL_RATE as f32;
        let rate_step = |r: u8, base_sec: f32| -> f32 {
            if r == 0 { return 0.0; }
            let secs = base_sec / (1u32 << (r.min(15) / 2)) as f32;
            1.0 / (secs.max(0.001) * sr)
        };
        let sustain_lvl = 1.0 - (self.sustain as f32 / 15.0);
        match self.env_state {
            EnvState::Off => self.env_level = 0.0,
            EnvState::Attack => {
                self.env_level += rate_step(self.attack, 1.2);
                if self.env_level >= 1.0 {
                    self.env_level = 1.0;
                    self.env_state = EnvState::Decay;
                }
            }
            EnvState::Decay => {
                self.env_level -= rate_step(self.decay, 4.0);
                if self.env_level <= sustain_lvl {
                    self.env_level = sustain_lvl;
                    self.env_state = if self.eg_type { EnvState::Sustain } else { EnvState::Release };
                }
            }
            EnvState::Sustain => self.env_level = sustain_lvl,
            EnvState::Release => {
                self.env_level -= rate_step(self.release, 4.0);
                if self.env_level <= 0.0 {
                    self.env_level = 0.0;
                    self.env_state = EnvState::Off;
                }
            }
        }
        let atten = 10.0_f32.powf(-(self.total_level as f32 * 0.75) / 20.0);
        self.env_level * atten
    }
    fn eval_wave(&self, phase_rad: f32, wf_en: bool) -> f32 {
        let p = phase_rad.rem_euclid(TAU);
        match if wf_en { self.waveform & 3 } else { 0 } {
            0 => p.sin(),
            1 => if p < PI { p.sin() } else { 0.0 },
            2 => p.sin().abs(),
            3 => {
                let q = p % PI;
                if q < FRAC_PI_2 { q.sin() } else { 0.0 }
            }
            _ => 0.0,
        }
    }
    fn sample(&mut self, base_freq: f32, phase_mod: f32, wf_en: bool) -> f32 {
        let amp = self.step_envelope();
        let freq = base_freq * MULT_TABLE[(self.mult & 0x0F) as usize];
        self.phase = (self.phase + TAU * freq / OPL_RATE as f32).rem_euclid(TAU);
        let out = self.eval_wave(self.phase + phase_mod, wf_en) * amp;
        self.prev_out[1] = self.prev_out[0];
        self.prev_out[0] = out;
        out
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Channel {
    f_num: u16,
    block: u8,
    key_on: bool,
    feedback: u8,
    additive: bool,
}

#[derive(Clone, Debug)]
pub struct Opl2 {
    reg_index: u8,
    waveform_enable: bool,
    t1_preset: u8,
    t2_preset: u8,
    t1_rem: Option<u64>,
    t2_rem: Option<u64>,
    t1_masked: bool,
    t2_masked: bool,
    status: u8,
    ops: [Operator; 0x16],
    channels: [Channel; 9],
    last_now: u64,
    sample_rem: u64,
    samples: VecDeque<i16>,
}

impl Default for Opl2 {
    fn default() -> Self {
        Self {
            reg_index: 0, waveform_enable: false,
            t1_preset: 0, t2_preset: 0,
            t1_rem: None, t2_rem: None,
            t1_masked: false, t2_masked: false,
            status: 0,
            ops: [Operator::default(); 0x16],
            channels: [Channel::default(); 9],
            last_now: 0, sample_rem: 0,
            samples: VecDeque::new(),
        }
    }
}

impl Opl2 {
    pub(crate) fn save_state<W: std::io::Write>(&self, w: &mut pil_cpu::savestate::Writer<W>) -> Result<(), String> {
        w.write_u8(self.reg_index)?;
        w.write_bool(self.waveform_enable)?;
        w.write_u8(self.t1_preset)?;
        w.write_u8(self.t2_preset)?;
        w.write_opt_u64(self.t1_rem)?;
        w.write_opt_u64(self.t2_rem)?;
        w.write_bool(self.t1_masked)?;
        w.write_bool(self.t2_masked)?;
        w.write_u8(self.status)?;
        for op in &self.ops {
            w.write_u8(op.mult)?;
            w.write_bool(op.eg_type)?;
            w.write_u8(op.total_level)?;
            w.write_u8(op.attack)?;
            w.write_u8(op.decay)?;
            w.write_u8(op.sustain)?;
            w.write_u8(op.release)?;
            w.write_u8(op.waveform)?;
            w.write_f32(op.phase)?;
            w.write_u8(match op.env_state {
                EnvState::Off => 0,
                EnvState::Attack => 1,
                EnvState::Decay => 2,
                EnvState::Sustain => 3,
                EnvState::Release => 4,
            })?;
            w.write_f32(op.env_level)?;
            w.write_f32(op.prev_out[0])?;
            w.write_f32(op.prev_out[1])?;
        }
        for ch in &self.channels {
            w.write_u16(ch.f_num)?;
            w.write_u8(ch.block)?;
            w.write_bool(ch.key_on)?;
            w.write_u8(ch.feedback)?;
            w.write_bool(ch.additive)?;
        }
        w.write_u64(self.last_now)?;
        w.write_u64(self.sample_rem)
    }

    pub(crate) fn load_state<R: std::io::Read>(r: &mut pil_cpu::savestate::Reader<R>) -> Result<Self, String> {
        let reg_index = r.read_u8()?;
        let waveform_enable = r.read_bool()?;
        let t1_preset = r.read_u8()?;
        let t2_preset = r.read_u8()?;
        let t1_rem = r.read_opt_u64()?;
        let t2_rem = r.read_opt_u64()?;
        let t1_masked = r.read_bool()?;
        let t2_masked = r.read_bool()?;
        let status = r.read_u8()?;
        let mut ops = [Operator::default(); 0x16];
        for op in &mut ops {
            op.mult = r.read_u8()?;
            op.eg_type = r.read_bool()?;
            op.total_level = r.read_u8()?;
            op.attack = r.read_u8()?;
            op.decay = r.read_u8()?;
            op.sustain = r.read_u8()?;
            op.release = r.read_u8()?;
            op.waveform = r.read_u8()?;
            op.phase = r.read_f32()?;
            op.env_state = match r.read_u8()? {
                0 => EnvState::Off,
                1 => EnvState::Attack,
                2 => EnvState::Decay,
                3 => EnvState::Sustain,
                4 => EnvState::Release,
                v => return Err(format!("invalid OPL2 env state {v}")),
            };
            op.env_level = r.read_f32()?;
            op.prev_out = [r.read_f32()?, r.read_f32()?];
        }
        let mut channels = [Channel::default(); 9];
        for ch in &mut channels {
            ch.f_num = r.read_u16()?;
            ch.block = r.read_u8()?;
            ch.key_on = r.read_bool()?;
            ch.feedback = r.read_u8()?;
            ch.additive = r.read_bool()?;
        }
        Ok(Self {
            reg_index,
            waveform_enable,
            t1_preset,
            t2_preset,
            t1_rem,
            t2_rem,
            t1_masked,
            t2_masked,
            status,
            ops,
            channels,
            last_now: r.read_u64()?,
            sample_rem: r.read_u64()?,
            samples: VecDeque::new(),
        })
    }

    fn advance_timers(&mut self, ticks: u64) {
        if let Some(rem) = self.t1_rem {
            if ticks >= rem {
                if !self.t1_masked { self.status |= 0xC0; }
                self.t1_rem = None;
            } else {
                self.t1_rem = Some(rem - ticks);
            }
        }
        if let Some(rem) = self.t2_rem {
            if ticks >= rem {
                if !self.t2_masked { self.status |= 0xA0; }
                self.t2_rem = None;
            } else {
                self.t2_rem = Some(rem - ticks);
            }
        }
    }

    pub fn tick(&mut self, now: u64) {
        let elapsed = now.saturating_sub(self.last_now);
        self.last_now = now;
        if elapsed == 0 { return; }
        self.advance_timers(elapsed);

        let active = self.ops.iter().any(|op| op.env_state != EnvState::Off);
        if !active {
            self.sample_rem = 0;
            return;
        }
        let num = self.sample_rem.saturating_add(elapsed.saturating_mul(u64::from(OPL_RATE)));
        let count = (num / u64::from(PIT_HZ)).min(OPL_RATE as u64 / 4) as usize;
        self.sample_rem = num % u64::from(PIT_HZ);
        for _ in 0..count {
            let s = self.next_sample();
            if self.samples.len() == MAX_QUEUED_SAMPLES {
                self.samples.pop_front();
            }
            self.samples.push_back(s);
        }
    }

    pub fn read_status(&mut self, now: u64) -> u8 {
        let elapsed = now.saturating_sub(self.last_now);
        self.tick(now);
        // One ISA I/O read of 388h takes ~1.5 us (~2 PIT ticks).
        if elapsed < 2 {
            self.advance_timers(2 - elapsed);
        }
        self.status
    }

    pub fn write_index(&mut self, val: u8) {
        self.reg_index = val;
    }

    pub fn write_data(&mut self, val: u8, now: u64) {
        self.tick(now);
        match self.reg_index {
            0x01 => self.waveform_enable = (val & 0x20) != 0,
            0x02 => self.t1_preset = val,
            0x03 => self.t2_preset = val,
            0x04 => {
                if (val & 0x80) != 0 {
                    self.status = 0;
                } else {
                    self.t1_masked = (val & 0x40) != 0;
                    self.t2_masked = (val & 0x20) != 0;
                    if self.t1_masked { self.status &= !0x40; }
                    if self.t2_masked { self.status &= !0x20; }
                    if (val & 0x01) != 0 {
                        if self.t1_rem.is_none() {
                            let ticks = (256u64 - u64::from(self.t1_preset)) * T1_TICKS;
                            self.t1_rem = Some(ticks.max(1));
                        }
                    } else {
                        self.t1_rem = None;
                    }
                    if (val & 0x02) != 0 {
                        if self.t2_rem.is_none() {
                            let ticks = (256u64 - u64::from(self.t2_preset)) * T2_TICKS;
                            self.t2_rem = Some(ticks.max(1));
                        }
                    } else {
                        self.t2_rem = None;
                    }
                }
            }
            0x20..=0x35 => {
                let s = (self.reg_index - 0x20) as usize;
                self.ops[s].eg_type = (val & 0x20) != 0;
                self.ops[s].mult = val & 0x0F;
            }
            0x40..=0x55 => self.ops[(self.reg_index - 0x40) as usize].total_level = val & 0x3F,
            0x60..=0x75 => {
                let s = (self.reg_index - 0x60) as usize;
                self.ops[s].attack = (val >> 4) & 0x0F;
                self.ops[s].decay = val & 0x0F;
            }
            0x80..=0x95 => {
                let s = (self.reg_index - 0x80) as usize;
                self.ops[s].sustain = (val >> 4) & 0x0F;
                self.ops[s].release = val & 0x0F;
            }
            0xA0..=0xA8 => {
                let ch = (self.reg_index - 0xA0) as usize;
                self.channels[ch].f_num = (self.channels[ch].f_num & 0x0300) | u16::from(val);
            }
            0xB0..=0xB8 => {
                let ch = (self.reg_index - 0xB0) as usize;
                self.channels[ch].f_num = (self.channels[ch].f_num & 0x00FF) | (u16::from(val & 0x03) << 8);
                self.channels[ch].block = (val >> 2) & 0x07;
                let new_key = (val & 0x20) != 0;
                let m = MOD_SLOTS[ch];
                let c = m + 3;
                if new_key && !self.channels[ch].key_on {
                    self.ops[m].key_on();
                    self.ops[c].key_on();
                } else if !new_key && self.channels[ch].key_on {
                    self.ops[m].key_off();
                    self.ops[c].key_off();
                }
                self.channels[ch].key_on = new_key;
            }
            0xC0..=0xC8 => {
                let ch = (self.reg_index - 0xC0) as usize;
                self.channels[ch].feedback = (val >> 1) & 0x07;
                self.channels[ch].additive = (val & 0x01) != 0;
            }
            0xE0..=0xF5 => self.ops[(self.reg_index - 0xE0) as usize].waveform = val & 0x03,
            _ => {}
        }
    }

    fn next_sample(&mut self) -> i16 {
        let wf = self.waveform_enable;
        let mut mix = 0.0_f32;
        for ch in 0..9 {
            let c = self.channels[ch];
            let m = MOD_SLOTS[ch];
            let car = m + 3;
            if self.ops[m].env_state == EnvState::Off && self.ops[car].env_state == EnvState::Off {
                continue;
            }
            let freq = (c.f_num as f32 * OPL2_CLOCK) / (1u32 << (20 - c.block)) as f32;
            let fb = if c.feedback > 0 {
                let prev = 0.5 * (self.ops[m].prev_out[0] + self.ops[m].prev_out[1]);
                prev * (1u32 << c.feedback) as f32 * 0.0625 * TAU
            } else {
                0.0
            };
            let mod_out = self.ops[m].sample(freq, fb, wf);
            let out = if c.additive {
                (mod_out + self.ops[car].sample(freq, 0.0, wf)) * 0.5
            } else {
                self.ops[car].sample(freq, mod_out * 2.0 * TAU, wf)
            };
            mix += out;
        }
        ((mix * 0.25).clamp(-1.0, 1.0) * 32767.0) as i16
    }

    pub fn take_samples(&mut self) -> Vec<i16> {
        self.samples.drain(..).collect()
    }
}
