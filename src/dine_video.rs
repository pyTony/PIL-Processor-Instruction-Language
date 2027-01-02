//! Optional loopback I420 source for a guest-owned overlay. The console polls
//! once per display tick. No blocking reads, worker threads or queued frames.
use crate::dine_surface::{VideoFormat, VideoOverlay};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

const HEADER: usize = 20;
const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(crate) struct DirectVideo {
    listener: Option<TcpListener>,
    peer: Option<Peer>,
    sequence: u64,
}

struct Peer {
    socket: TcpStream,
    input: Vec<u8>,
    used: usize,
    pending_ack: bool,
    last: Instant,
    token: Option<[u8; 16]>,
    frame: Option<(usize, usize, Vec<u8>)>,
}

fn dimensions(header: &[u8]) -> io::Result<(usize, usize)> {
    let w = u16::from_le_bytes([header[16], header[17]]) as usize;
    let h = u16::from_le_bytes([header[18], header[19]]) as usize;
    if !header.starts_with(b"DV01")
        || w > 1280
        || h > 720
        || w % 2 + h % 2 != 0
        || (w == 0) != (h == 0)
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok((w, h))
}

impl Peer {
    fn poll(&mut self) -> io::Result<bool> {
        if self.last.elapsed() > TIMEOUT {
            return Err(io::ErrorKind::TimedOut.into());
        }
        // One probe (0 x 0), then one frame per acknowledgement.
        while self.used < self.input.len() {
            match self.socket.read(&mut self.input[self.used..]) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.used += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                Err(e) => return Err(e),
            }
            if self.used == HEADER {
                let (w, h) = dimensions(&self.input)?;
                let token: [u8; 16] = self.input[..16].try_into().unwrap();
                if (w == 0 && self.token.is_some()) || (w != 0 && self.token != Some(token)) {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                self.input.resize(HEADER + w * h * 3 / 2, 0);
            }
        }
        let (w, h) = dimensions(&self.input)?;
        if w == 0 {
            self.token = Some(self.input[..16].try_into().unwrap());
        } else {
            self.frame = Some((w, h, self.input.split_off(HEADER)));
        }
        self.pending_ack = true;
        self.used = 0;
        self.last = Instant::now();
        Ok(true)
    }
}

impl DirectVideo {
    #[cfg(any(windows, all(unix, feature = "x11")))]
    pub(crate) fn from_env() -> Self {
        let Ok(value) = std::env::var("DINE_VIDEO_PORT") else {
            return Self::default();
        };
        let listener = value
            .parse::<u16>()
            .ok()
            .filter(|p| *p != 0)
            .and_then(|port| {
                let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).ok()?;
                socket.set_nonblocking(true).ok()?;
                Some(socket)
            });
        if listener.is_none() {
            eprintln!("Dine direct video unavailable, keeping guest overlays");
        }
        Self {
            listener,
            ..Self::default()
        }
    }

    /// A frame or disconnect must bypass the unchanged-desktop fast path.
    pub(crate) fn poll(&mut self) -> bool {
        let Some(listener) = &self.listener else {
            return false;
        };
        if self.peer.is_none() {
            let Ok((socket, _)) = listener.accept() else {
                return false;
            };
            if socket.set_nonblocking(true).is_err() {
                return false;
            }
            self.peer = Some(Peer {
                socket,
                input: vec![0; HEADER],
                used: 0,
                pending_ack: false,
                last: Instant::now(),
                token: None,
                frame: None,
            });
        }
        match self.peer.as_mut().unwrap().poll() {
            Ok(false) => false,
            Ok(true) => {
                self.sequence = self.sequence.wrapping_add(1);
                true
            }
            Err(_) => {
                self.peer = None;
                true
            }
        }
    }

    pub(crate) fn apply(&mut self, overlay: Option<&mut VideoOverlay>) {
        let (Some(peer), Some(ov)) = (&mut self.peer, overlay) else {
            return;
        };
        let Some(token) = peer.token else { return };
        if !matches!(ov.format, VideoFormat::I420 | VideoFormat::KeyedI420) || !ov.data.ends_with(&token) {
            return;
        }
        // Never acknowledge a different guest or a hidden/cleared surface.
        if peer.pending_ack {
            if peer.socket.write_all(b"+").is_err() {
                self.peer = None;
                return;
            }
            peer.pending_ack = false;
        }
        if let Some((w, h, data)) = &peer.frame {
            ov.src_w = *w;
            ov.src_h = *h;
            ov.data.clone_from(data);
            ov.generation = self.sequence | (1 << 63);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    fn tick(video: &mut DirectVideo) {
        let start = Instant::now();
        while !video.poll() {
            assert!(start.elapsed() < Duration::from_secs(2));
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn loopback_requires_visible_matching_overlay_and_whole_frames() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        client.set_nodelay(true).unwrap();
        let mut video = DirectVideo {
            listener: Some(listener),
            ..Default::default()
        };
        let token = b"DV01abcdefghijkl";
        client.write_all(token).unwrap();
        assert!(!video.poll());
        client.write_all(&[0; 4]).unwrap();
        tick(&mut video);
        let mut ov = VideoOverlay {
            format: VideoFormat::I420,
            src_w: 4,
            src_h: 4,
            dst_x: 10,
            dst_y: 20,
            dst_w: 80,
            dst_h: 60,
            data: vec![128; 24],
            generation: 1,
        };
        video.apply(None);
        video.apply(Some(&mut ov));
        client.set_nonblocking(true).unwrap();
        let mut ack = [0];
        assert_eq!(
            client.read(&mut ack).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        client.set_nonblocking(false).unwrap();
        ov.data[8..].copy_from_slice(token);
        let mut preview = ov.clone();
        video.apply(Some(&mut ov));
        client.read_exact(&mut ack).unwrap();
        assert_eq!(ack, *b"+");
        assert_eq!(ov, preview);
        for value in [42, 88] {
            client.write_all(token).unwrap();
            client.write_all(&[2, 0, 2, 0, value]).unwrap();
            assert!(!video.poll());
            client.write_all(&[value; 5]).unwrap();
            tick(&mut video);
            let mut next = preview.clone();
            if value == 88 {
                next.format = VideoFormat::KeyedI420;
            }
            let format = next.format;
            video.apply(Some(&mut next));
            client.read_exact(&mut ack).unwrap();
            assert_eq!(next.format, format);
            assert_eq!(next.data, vec![value; 6]);
            assert_eq!((next.src_w, next.src_h), (2, 2));
            assert_ne!(next.generation, ov.generation);
            assert_eq!(
                (next.dst_x, next.dst_y, next.dst_w, next.dst_h),
                (10, 20, 80, 60)
            );
            ov = next;
        }
        drop(client);
        tick(&mut video);
        video.apply(Some(&mut preview));
        assert_eq!(preview.generation, 1);
    }

    #[test]
    fn bounded_even_i420_only() {
        let mut header = *b"DV01abcdefghijkl0000";
        for (w, h, ok) in [
            (0u16, 0u16, true),
            (1280, 720, true),
            (1282, 720, false),
            (1280, 722, false),
            (0, 2, false),
            (7, 8, false),
            (8, 7, false),
        ] {
            header[16..18].copy_from_slice(&w.to_le_bytes());
            header[18..].copy_from_slice(&h.to_le_bytes());
            assert_eq!(dimensions(&header).is_ok(), ok);
        }
    }
}
