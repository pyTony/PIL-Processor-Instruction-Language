use crate::{
    chrome::Chrome,
    frames::{i420, size, words},
    packet, Rect, Result,
};
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpStream},
    time::{Duration, Instant},
};

struct Direct {
    stream: TcpStream,
    marker: [u8; 16],
    sent: Instant,
    level: usize,
    score: i32,
}
#[derive(Default)]
pub struct Video {
    direct: Option<Direct>,
    disabled: bool,
    rect: Option<Rect>,
}
impl Video {
    pub fn active(&self) -> Option<Rect> {
        self.rect
    }
    pub fn direct(&self) -> bool {
        self.direct.is_some()
    }
    pub fn clear(&mut self, out: &mut impl Write) -> Result<()> {
        if self.rect.take().is_some() {
            packet(out, 16, &[])?;
        }
        self.direct = None;
        Ok(())
    }
    pub fn render(
        &mut self,
        out: &mut impl Write,
        c: &mut Chrome,
        r: Rect,
        period: Duration,
    ) -> Result<bool> {
        let changed = self.rect != Some(r);
        if changed {
            self.clear(out)?;
            self.rect = Some(r);
            if !self.disabled {
                if let Some(port) = std::env::var("DINE_VIDEO_PORT")
                    .ok()
                    .and_then(|v| v.parse::<u16>().ok())
                    .filter(|p| *p > 0)
                {
                    match Direct::open(port) {
                        Ok(mut d) => {
                            let mut preview = overlay(c, r, (160, 120))?;
                            let end = preview.len();
                            preview[end - 16..].copy_from_slice(&d.marker);
                            packet(out, 15, &preview)?;
                            d.sent = Instant::now();
                            self.direct = Some(d);
                            return Ok(false);
                        }
                        Err(e) => {
                            eprintln!("Direct video unavailable: {e}");
                            self.disabled = true;
                        }
                    }
                }
            }
        }
        if let Some(d) = &mut self.direct {
            match d.frame(c, r, period) {
                Ok(sent) => return Ok(sent),
                Err(e) => {
                    eprintln!("Switching to guest video: {e}");
                    self.direct = None;
                    self.disabled = true;
                }
            }
        }
        packet(out, 15, &overlay(c, r, (416, 312))?)?;
        Ok(true)
    }
}

fn overlay(c: &mut Chrome, r: Rect, cap: (u16, u16)) -> Result<Vec<u8>> {
    let [sw, sh] = size(r, cap);
    let mut payload = words(&r);
    payload.extend(words(&[sw, sh]));
    payload.extend([1, 0]);
    payload.extend(i420(c.capture(Some((r, sw)))?, [sw, sh]));
    Ok(payload)
}

impl Direct {
    fn open(port: u16) -> Result<Self> {
        let mut stream = TcpStream::connect_timeout(
            &(Ipv4Addr::LOCALHOST, port).into(),
            Duration::from_millis(150),
        )?;
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(Duration::from_millis(150)))?;
        let mut marker = [0; 16];
        marker[..4].copy_from_slice(b"DV01");
        getrandom::fill(&mut marker[4..]).map_err(|_| "random source unavailable")?;
        stream.write_all(&marker)?;
        stream.write_all(&[0; 4])?;
        Ok(Self {
            stream,
            marker,
            sent: Instant::now(),
            level: 2,
            score: 0,
        })
    }
    fn frame(&mut self, c: &mut Chrome, r: Rect, period: Duration) -> Result<bool> {
        let mut ack = [0];
        self.stream.set_nonblocking(true)?;
        let result = self.stream.read(&mut ack);
        self.stream.set_nonblocking(false)?;
        match result {
            Ok(1) if ack == *b"+" => {}
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock
                    && self.sent.elapsed() < Duration::from_secs(2) =>
            {
                return Ok(false)
            }
            _ => return Err("missing direct video acknowledgement".into()),
        }
        let start = Instant::now();
        let dims = size(r, [(640, 360), (960, 540), (1280, 720)][self.level]);
        let frame = i420(c.capture(Some((r, dims[0])))?, dims);
        self.stream.write_all(&self.marker)?;
        self.stream.write_all(&words(&dims))?;
        self.stream.write_all(&frame)?;
        self.sent = Instant::now();
        self.score = if start.elapsed() > period {
            self.score.min(0) - 1
        } else if start.elapsed() < period * 3 / 4 {
            self.score.max(0) + 1
        } else {
            0
        };
        if self.score <= -3 {
            self.level = self.level.saturating_sub(1);
            self.score = 0;
        }
        if self.score >= 45 {
            self.level = (self.level + 1).min(2);
            self.score = 0;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_probe_uses_per_connection_marker() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut previous = None;
        for _ in 0..2 {
            let d = Direct::open(listener.local_addr().unwrap().port()).unwrap();
            let (mut peer, _) = listener.accept().unwrap();
            peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut probe = [0; 20];
            peer.read_exact(&mut probe).unwrap();
            assert_eq!(&probe[..4], b"DV01");
            assert_eq!(&probe[..16], &d.marker);
            assert_eq!(&probe[16..], &[0; 4]);
            assert_ne!(previous, Some(d.marker));
            previous = Some(d.marker);
        }
    }
}
