//! One complete CSV row per monitor update, visible to readers during the run.
use super::{DiskSample, PerfRates};
use crate::dine_surface::PresentSnapshot;
use std::io::{self, Write};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const HEADER: &str = "elapsed_s,interval_s,msteps_s,avg_msteps_s,run_pct,file_pct,draw_pct,cap_pct,wait_pct,other_pct,hd0_read,hd0_write,hd1_read,hd1_write,cd_read,cd_write,native_pct,block_pct,ins_block,blocks_run,decode_pct,cs_ip,window_frames,window_fps,skipped_frames,frame_bytes,convert_ms,submit_ms,input_samples,input_mean_ms,input_max_ms,presented_frames,dropped_frames,present_ms,dirty_rows,total_rows,dirty_pct,lfb_fill_bytes,lfb_copy_bytes,lfb_upload_bytes,lfb_skipped_upload_bytes,lfb_readback_bytes,ps2_irq12,com1_irq4\n";

#[derive(Default)]
pub(super) struct Display {
    pub frames: u64,
    pub skipped: u64,
    pub bytes: u64,
    pub convert: Duration,
    pub submit: Duration,
    pub presented_frames: u64,
    pub dropped_frames: u64,
    pub present: Duration,
    pub dirty_rows: u64,
    pub total_rows: u64,
    samples: u64,
    delay: Duration,
    longest: Duration,
}

impl Display {
    pub(super) fn input_summary(&self) -> String {
        if self.samples == 0 {
            return "Input --".into();
        }
        format!("Input {:.1}/{:.1} ms avg/max", self.delay.as_secs_f64() * 1000.0 / self.samples as f64,
                self.longest.as_secs_f64() * 1000.0)
    }
}

#[derive(Default)]
pub(super) struct Monitor {
    pub totals: Display,
    pending: Option<Instant>,
}

impl Monitor {
    // Keep the oldest input in a burst, even across a CSV boundary.
    pub fn input(&mut self, now: Instant) {
        self.pending.get_or_insert(now);
    }

    pub fn merge_present(&mut self, snapshot: PresentSnapshot) {
        let d = &mut self.totals;
        d.presented_frames += snapshot.presented_frames;
        d.dropped_frames += snapshot.dropped_frames;
        d.present += snapshot.present_time;
    }

    #[cfg(any(windows, all(unix, feature = "x11"), test))]
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn submitted(&mut self, bytes: usize, start: Instant, end: Instant) {
        self.submitted_rows(bytes, 0, 0, start, end);
    }

    #[cfg(any(windows, all(unix, feature = "x11"), test))]
    pub fn submitted_rows(
        &mut self,
        bytes: usize,
        dirty_rows: usize,
        total_rows: usize,
        start: Instant,
        end: Instant,
    ) {
        let d = &mut self.totals;
        d.frames += 1;
        d.bytes += bytes as u64;
        d.dirty_rows += dirty_rows as u64;
        d.total_rows += total_rows as u64;
        d.submit += end.duration_since(start);
        if let Some(input) = self.pending.take() {
            let delay = end.saturating_duration_since(input);
            d.samples += 1;
            d.delay += delay;
            d.longest = d.longest.max(delay);
        }
    }
}

pub(super) struct Log {
    file: std::fs::File,
    path: std::path::PathBuf,
    start: Instant,
}

impl Log {
    pub(super) fn open(start: Instant) -> io::Result<Self> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        let path = std::env::current_dir()?.join(format!("PILdos-perf-{stamp}-{}.csv", std::process::id()));
        let mut file = std::fs::OpenOptions::new().create_new(true).write(true).open(&path)?;
        file.write_all(HEADER.as_bytes())?;
        Ok(Self { file, path, start })
    }

    pub(super) fn message(&self, action: &str) -> String {
        let msg = format!("{action} {}", self.path.display());
        eprintln!("{msg}");
        msg
    }

    pub(super) fn record(&mut self, now: Instant, sample: &Interval<'_>) -> io::Result<()> {
        self.file.write_all(sample.row(now.duration_since(self.start)).as_bytes())
    }
}

pub(super) struct Interval<'a> {
    pub elapsed: Duration,
    pub rate: &'a PerfRates,
    pub speed: f64,
    pub percentages: [f64; 6],
    pub disks: (DiskSample, DiskSample),
    pub guest: ([u64; 7], [u64; 7]),
    pub display: Display,
    pub pc: (u16, u32),
}

impl Interval<'_> {
    fn row(&self, since_start: Duration) -> String {
        use std::fmt::Write;
        let dt = self.elapsed.as_secs_f64();
        let r = self.rate;
        let mut row = format!("{:.6},{dt:.6},{:.6},{:.6}", since_start.as_secs_f64(),
            r.step_delta as f64 / dt / 1e6, self.speed / 1e6);
        for value in self.percentages {
            write!(row, ",{value:.3}").unwrap();
        }
        for (now, before) in self.disks.0.into_iter().zip(self.disks.1) {
            if let (Some((a,b)), Some((x,y))) = (now,before) {
                write!(row, ",{},{}", a.saturating_sub(x), b.saturating_sub(y)).unwrap();
            } else {
                row.push_str(",,");
            }
        }
        for value in [r.native,r.block_share,r.block_length,r.chain_length,r.cache] {
            row.push(',');
            if let Some(v) = value { write!(row, "{v:.3}").unwrap(); }
        }
        write!(row, ",{:04X}:{:08X}", self.pc.0,self.pc.1).unwrap();
        let d = &self.display;
        let ms = |v: Duration| v.as_secs_f64() * 1000.0;
        write!(row, ",{},{:.3},{},{},{:.3},{:.3},{}", d.frames, d.frames as f64 / dt,
               d.skipped, d.bytes, ms(d.convert), ms(d.submit), d.samples).unwrap();
        if d.samples == 0 {
            row.push_str(",,");
        } else {
            write!(row, ",{:.3},{:.3}", ms(d.delay) / d.samples as f64, ms(d.longest)).unwrap();
        }
        write!(
            row,
            ",{},{},{:.3},{},{},",
            d.presented_frames,
            d.dropped_frames,
            ms(d.present),
            d.dirty_rows,
            d.total_rows,
        )
        .unwrap();
        if d.total_rows > 0 {
            write!(row, "{:.2}", d.dirty_rows as f64 * 100.0 / d.total_rows as f64).unwrap();
        }
        for (now, before) in self.guest.0.into_iter().zip(self.guest.1) {
            write!(row, ",{}", now.saturating_sub(before)).unwrap();
        }
        row.push('\n');
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn csv_uses_interval_bytes_and_keeps_empty_columns() {
        let rate=PerfRates{step_delta:3_000_000,native:Some(100.),cache:None,block_share:None,block_length:None,chain_length:None};
        let sample=Interval{elapsed:Duration::from_secs(2),rate:&rate,speed:2e6,
            percentages:[80.,10.,5.,0.,0.,5.],
            disks:([Some((512,1024)),None,Some((2048,0))],[Some((0,512)),None,Some((0,0))]),
            guest:([101,52,33,24,15,12,1],[1,2,3,4,5,6,2]),
            display:Display::default(),pc:(1,42)};
        let row=sample.row(Duration::from_secs(4));
        assert_eq!(row.split(',').count(),HEADER.split(',').count());
        assert!(row.starts_with("4.000000,2.000000,1.500000,2.000000,"));
        assert!(row.ends_with(",512,512,,,2048,0,100.000,,,,,0001:0000002A,0,0.000,0,0,0.000,0.000,0,,,0,0,0.000,0,0,,100,50,30,20,10,6,0\n"));
    }

    #[test]
    fn csv_records_presenter_time_drops_and_dirty_row_ratio() {
        let mut monitor = Monitor::default();
        let t = Instant::now();
        let ms = Duration::from_millis;
        monitor.submitted_rows(1_228_800, 120, 480, t, t + ms(1));
        monitor.submitted_rows(1_228_800, 120, 480, t + ms(2), t + ms(3));
        monitor.merge_present(PresentSnapshot {
            presented_frames: 1,
            dropped_frames: 1,
            present_time: ms(4),
        });
        let rate = PerfRates {
            step_delta: 1_000_000,
            native: Some(100.),
            cache: None,
            block_share: None,
            block_length: None,
            chain_length: None,
        };
        let sample = Interval {
            elapsed: Duration::from_secs(1),
            rate: &rate,
            speed: 1e6,
            percentages: [80., 5., 5., 0., 5., 5.],
            guest: ([0; 7], [0; 7]),
            disks: ([None, None, None], [None, None, None]),
            display: std::mem::take(&mut monitor.totals),
            pc: (1, 0),
        };
        let row = sample.row(Duration::from_secs(1));
        assert_eq!(row.split(',').count(), HEADER.split(',').count());
        assert!(row.ends_with(",1,1,4.000,240,960,25.00,0,0,0,0,0,0,0\n"), "row={row}");
    }

    #[test]
    fn input_waits_for_submission_across_skips_and_intervals() {
        let mut monitor = Monitor::default();
        let t = Instant::now();
        let ms = Duration::from_millis;
        monitor.input(t);
        monitor.input(t + ms(3));
        monitor.totals.skipped += 1;
        let first = std::mem::take(&mut monitor.totals);
        assert_eq!(first.input_summary(), "Input --");
        assert_eq!((first.skipped, first.samples), (1, 0));
        monitor.submitted(400, t + ms(10), t + ms(12));
        monitor.submitted(400, t + ms(15), t + ms(16));
        monitor.input(t + ms(20));
        monitor.submitted(400, t + ms(21), t + ms(24));
        let d = monitor.totals;
        assert_eq!(d.input_summary(), "Input 8.0/12.0 ms avg/max");
        assert_eq!((d.frames, d.bytes, d.samples), (3, 1200, 2));
        assert_eq!((d.submit, d.delay, d.longest), (ms(6), ms(16), ms(12)));
    }
}
