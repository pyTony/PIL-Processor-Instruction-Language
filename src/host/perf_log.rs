//! One complete CSV row per monitor update, visible to readers during the run.
use super::{DiskSample, PerfRates};
use std::io::{self, Write};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const HEADER: &str = "elapsed_s,interval_s,msteps_s,avg_msteps_s,run_pct,file_pct,draw_pct,cap_pct,wait_pct,other_pct,hd0_read,hd0_write,hd1_read,hd1_write,cd_read,cd_write,native_pct,block_pct,ins_block,blocks_run,decode_pct,cs_ip\n";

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
        writeln!(row, ",{:04X}:{:08X}", self.pc.0,self.pc.1).unwrap();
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
            pc:(1,42)};
        let row=sample.row(Duration::from_secs(4));
        assert_eq!(row.split(',').count(),HEADER.split(',').count());
        assert!(row.starts_with("4.000000,2.000000,1.500000,2.000000,"));
        assert!(row.ends_with(",512,512,,,2048,0,100.000,,,,,0001:0000002A\n"));
    }
}
