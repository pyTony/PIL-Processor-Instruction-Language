//! Mixed PCM + OPL2 FM playback for the DOS Sound Blaster through the existing
//! host audio backend. The guest never waits for an audio program or device.
use std::collections::VecDeque;
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::time::Instant;
use super::super::soundblaster::SoundBlaster;
use super::audio;

const OUT_RATE: u32 = 22_050;

enum Msg {
    Pcm(u32, Vec<i16>),
    Opl(Vec<i16>),
}

pub(crate) struct Sound {
    tx: Option<SyncSender<Msg>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Sound {
    /// speaker_volume=0 mutes both sound devices. Since the PC speaker's
    /// default 5% is intentionally quiet, scale the digital output higher.
    pub(crate) fn host(speaker_volume: u8) -> Self {
        if speaker_volume == 0 {
            return Self { tx: None, worker: None };
        }
        let volume = (u16::from(speaker_volume) * 10).min(100) as u8;
        let (tx, rx) = mpsc::sync_channel(16);
        let worker = std::thread::Builder::new()
            .name("sound-blaster-pcm".into())
            .spawn(move || play(rx, volume))
            .ok();
        Self { tx: worker.as_ref().map(|_| tx), worker }
    }

    /// Drain PCM and OPL2 FM independently of the host's sound support.
    pub(crate) fn take(&mut self, sb: &mut SoundBlaster) {
        for (rate, samples) in sb.take_pcm() {
            if rate > 0 && !samples.is_empty() {
                self.send(Msg::Pcm(rate, samples));
            }
        }
        let (_, opl) = sb.take_opl();
        if !opl.is_empty() {
            self.send(Msg::Opl(opl));
        }
    }

    pub(crate) fn ac97(&mut self, mono: Vec<i16>) {
        if !mono.is_empty() {
            self.send(Msg::Pcm(48_000, mono));
        }
    }

    fn send(&mut self, msg: Msg) {
        if let Some(tx) = &self.tx {
            match tx.try_send(msg) {
                Ok(()) | Err(TrySendError::Full(_)) => {}
                Err(TrySendError::Disconnected(_)) => { self.tx = None; }
            }
        }
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn resample_to_out(rate: u32, src: &[i16], dst: &mut VecDeque<i16>) {
    if rate == OUT_RATE {
        dst.extend(src.iter().copied());
        return;
    }
    let out_len = ((src.len() as u64 * u64::from(OUT_RATE)) / u64::from(rate)).max(1) as usize;
    for i in 0..out_len {
        let pos = (i as f64) * (f64::from(rate) / f64::from(OUT_RATE));
        let idx = (pos as usize).min(src.len() - 1);
        let next = (idx + 1).min(src.len() - 1);
        let frac = pos - idx as f64;
        let s = f64::from(src[idx]) * (1.0 - frac) + f64::from(src[next]) * frac;
        dst.push_back(s.round().clamp(-32768.0, 32767.0) as i16);
    }
}

fn backlog_allows(played: u64, submitted: &mut u64, max_ahead: u64) -> bool {
    if *submitted < played {
        *submitted = played;
    }
    *submitted <= played.saturating_add(max_ahead)
}

fn play(rx: mpsc::Receiver<Msg>, volume: u8) {
    let mut output: Option<Box<dyn audio::Output>> = None;
    let mut since = Instant::now();
    let mut submitted = 0u64;
    let mut pcm_q: VecDeque<i16> = VecDeque::new();
    let mut opl_q: VecDeque<i16> = VecDeque::new();

    while let Ok(first) = rx.recv() {
        let mut handle = |msg: Msg| match msg {
            Msg::Pcm(rate, s) => resample_to_out(rate, &s, &mut pcm_q),
            Msg::Opl(s) => opl_q.extend(s),
        };
        handle(first);
        while let Ok(more) = rx.try_recv() {
            handle(more);
        }

        // Mix whatever is available; if both streams are active, align them.
        let n = if !pcm_q.is_empty() && !opl_q.is_empty() {
            pcm_q.len().min(opl_q.len())
        } else {
            pcm_q.len().max(opl_q.len())
        };
        if n == 0 {
            continue;
        }

        let mut mixed = Vec::with_capacity(n);
        for _ in 0..n {
            let p = i32::from(pcm_q.pop_front().unwrap_or(0));
            let o = i32::from(opl_q.pop_front().unwrap_or(0));
            let s = ((p + o) * i32::from(volume) / 100).clamp(-32768, 32767) as i16;
            mixed.push(s);
        }

        // Bound queued duration so waveOut never grows indefinitely.
        let played = (since.elapsed().as_secs_f64() * f64::from(OUT_RATE)) as u64;
        if !backlog_allows(played, &mut submitted, u64::from(OUT_RATE) / 2) {
            continue;
        }
        if output.is_none() {
            output = audio::open(OUT_RATE);
            since = Instant::now();
            submitted = 0;
        }
        let Some(out) = output.as_mut() else { continue };
        if !out.write(&mixed) {
            output = None;
            continue;
        }
        submitted = submitted.saturating_add(mixed.len() as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backlog_resets_after_idle_and_caps_bursts() {
        let max_ahead = u64::from(OUT_RATE) / 2;
        let mut submitted = 100u64;
        // After idle silence, played advances far past submitted.
        assert!(backlog_allows(50_000, &mut submitted, max_ahead));
        assert_eq!(submitted, 50_000);
        // Subsequent bursts are capped relative to the current played position.
        submitted = submitted.saturating_add(max_ahead);
        assert!(backlog_allows(50_000, &mut submitted, max_ahead));
        submitted = submitted.saturating_add(1);
        assert!(!backlog_allows(50_000, &mut submitted, max_ahead));
    }
}