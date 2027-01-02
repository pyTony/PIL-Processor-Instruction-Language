//! Standalone host bridge. No emulator or Python runtime dependencies.
mod chrome;
mod frames;
mod video;
use chrome::Chrome;
use std::{
    env,
    io::{self, BufWriter, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
static STOP: AtomicBool = AtomicBool::new(false);
type Rect = [u16; 4];

struct Options {
    chrome: Option<String>,
    url: String,
    port: u16,
    bind: Ipv4Addr,
    mute: bool,
    software: bool,
    profile: bool,
    login: bool,
    trace: bool,
}

fn main() -> Result<()> {
    let mut o = Options {
        port: 8765,
        bind: Ipv4Addr::UNSPECIFIED,
        chrome: None,
        url: String::new(),
        mute: false,
        software: false,
        profile: false,
        login: false,
        trace: false,
    };
    let mut resume = false;
    let mut once = false;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or("missing argument");
        match arg.as_str() {
            "--port" => o.port = value()?.parse()?,
            "--bind" => o.bind = value()?.parse()?,
            "--url" => o.url = value()?,
            "--chrome" => o.chrome = Some(value()?),
            "--mute-audio" => o.mute = true,
            "--disable-gpu" => o.software = true,
            "--profile" => o.profile = true,
            "--video-log" => o.trace = true,
            "--resume" => resume = true,
            "--once" => once = true,
            "--host-login" => o.login = true,
            "--help" | "-h" => {
                println!("pil-browser [--bind IPv4] [--port 8765] [--url URL] [--chrome PATH] [--mute-audio] [--disable-gpu] [--video-log] [--once | --resume] [--profile | --host-login]");
                return Ok(());
            }
            _ => return Err(format!("unknown option: {arg}").into()),
        }
    }
    if o.login {
        return chrome::host_login(&o);
    }
    ctrlc::set_handler(|| STOP.store(true, Ordering::Relaxed))?;
    let listener = TcpListener::bind((o.bind, o.port))?;
    let local = if_addrs::get_if_addrs()
        .unwrap_or_else(|e| {
            eprintln!("Interface discovery failed ({e}), limiting clients to loopback");
            Vec::new()
        })
        .into_iter()
        .map(|i| i.ip())
        .collect::<Vec<_>>();
    println!(
        "Listening on {} (local clients only)",
        listener.local_addr()?
    );
    for ip in &local {
        if ip.is_ipv4() && !ip.is_loopback() {
            println!("PILBROW.EXE {ip}:{}", o.port);
        }
    }
    let mut saved: Option<(Chrome, Instant)> = None;
    // The guest protocol has no authentication. Expire unattended prompts
    // and require fresh host approval for any connection sharing state.
    let (prompt, lines) = mpsc::sync_channel::<mpsc::Sender<String>>(1);
    if resume || o.profile {
        thread::spawn(move || {
            while let Ok(reply) = lines.recv() {
                let mut answer = String::new();
                if io::stdin().read_line(&mut answer).unwrap_or(0) == 0 {
                    break;
                }
                let _ = reply.send(answer);
            }
        });
    }
    listener.set_nonblocking(true)?;
    loop {
        if STOP.load(Ordering::Relaxed) {
            return Ok(());
        }
        if saved
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed() >= Duration::from_secs(90))
        {
            saved = None;
            println!("Reconnect window expired");
        }
        let (mut client, addr) = match listener.accept() {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        if !addr.ip().is_loopback() && !local.contains(&addr.ip()) {
            continue;
        }
        if let Err(e) = configure_guest(&client) {
            eprintln!("Guest socket setup failed: {e}");
            continue;
        }
        let Ok((1, hello)) = receive(&mut client) else {
            continue;
        };
        client.set_read_timeout(None)?;
        let size = viewport(&hello);
        let overlay = word(&hello, 6) & 1 != 0;
        if o.profile || saved.is_some() {
            eprintln!(
                "Allow {addr} to control the {} browser session? Type yes to continue.",
                if o.profile { "persistent" } else { "previous" }
            );
            let (reply, answer) = mpsc::channel();
            if prompt.try_send(reply).is_err() {
                eprintln!("Host console busy or unavailable");
                continue;
            }
            let end = Instant::now() + Duration::from_secs(30);
            let approved = loop {
                if STOP.load(Ordering::Relaxed) {
                    return Ok(());
                }
                if Instant::now() >= end {
                    break false;
                }
                match answer.recv_timeout(Duration::from_millis(100)) {
                    Ok(s) => break s.trim() == "yes",
                    Err(mpsc::RecvTimeoutError::Disconnected) => break false,
                    _ => {}
                }
            };
            if !approved
                || saved
                    .as_ref()
                    .is_some_and(|(_, t)| t.elapsed() >= Duration::from_secs(90))
            {
                continue;
            }
        }
        let mut chrome = match saved.take() {
            Some((mut c, _)) => {
                if let Err(e) = c.resize(size) {
                    eprintln!("Session unavailable: {e}");
                    continue;
                }
                c
            }
            _ => match Chrome::start(&o, size) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("Browser startup failed: {e}");
                    continue;
                }
            },
        };
        let started = Instant::now();
        let result = serve(&mut client, &mut chrome, size, overlay, o.trace);
        let _ = client.shutdown(Shutdown::Both);
        if let Err(e) = result {
            eprintln!(
                "Connection ended after {:.1}s: {e}",
                started.elapsed().as_secs_f32()
            );
        }
        if once {
            return Ok(());
        }
        if resume {
            saved = Some((chrome, Instant::now()));
        }
    }
}

fn configure_guest(client: &TcpStream) -> io::Result<()> {
    // Winsock can inherit nonblocking mode from the polling listener. Both
    // the HELLO and the cloned input reader use blocking read_exact.
    client.set_nonblocking(false)?;
    client.set_nodelay(true)?;
    client.set_read_timeout(Some(Duration::from_secs(10)))?;
    client.set_write_timeout(Some(Duration::from_secs(30)))
}

fn word(p: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([p[i], p[i + 1]])
}
fn viewport(p: &[u8]) -> [u16; 2] {
    [word(p, 0).clamp(160, 1600), word(p, 2).clamp(120, 1200)]
}
fn receive(r: &mut impl Read) -> io::Result<(u32, Vec<u8>)> {
    let mut h = [0; 8];
    r.read_exact(&mut h)?;
    let op = u32::from_le_bytes(h[..4].try_into().unwrap());
    let n = u32::from_le_bytes(h[4..].try_into().unwrap());
    if !matches!(
        (op, n),
        (1, 8) | (2, 4) | (3, 1..=65536) | (4, 1) | (5, 8) | (6, 5)
    ) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid guest packet",
        ));
    }
    let mut data = vec![0; n as usize];
    r.read_exact(&mut data)?;
    Ok((op, data))
}
fn packet(w: &mut impl Write, op: u32, p: &[u8]) -> Result<()> {
    w.write_all(&op.to_le_bytes())?;
    w.write_all(&(p.len() as u32).to_le_bytes())?;
    w.write_all(p)?;
    Ok(())
}
fn metadata(w: &mut impl Write, kind: u8, s: &str) -> Result<()> {
    let mut p = vec![kind];
    if kind == 2 {
        p.extend_from_slice(&encoding_rs::WINDOWS_1252.encode(&s.replace('\u{ad}', "")).0);
    } else {
        p.extend_from_slice(s.as_bytes());
    }
    p.truncate(513);
    packet(w, 14, &p)
}

fn serve(
    client: &mut TcpStream,
    c: &mut Chrome,
    mut size: [u16; 2],
    overlay: bool,
    trace: bool,
) -> Result<()> {
    let mut input = client.try_clone()?;
    let (tx, rx) = mpsc::sync_channel(64);
    thread::spawn(move || loop {
        let event = receive(&mut input);
        let done = event.is_err();
        if tx.send(event).is_err() || done {
            break;
        }
    });
    let mut out = BufWriter::new(client);
    let mut prev = None;
    let mut video = video::Video::default();
    let mut meta = [String::new(), String::new()];
    let mut rect = None;
    let mut heartbeat = Instant::now();
    let mut report = Instant::now();
    let mut frames = 0u32;
    let mut next_meta = Instant::now();
    let mut next_desktop = Instant::now();
    let mut next = Instant::now();
    loop {
        if STOP.load(Ordering::Relaxed) {
            return Ok(());
        }
        if Instant::now() < next {
            match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(event) => {
                    let (op, p) = event?;
                    if op == 2 || op == 3 || op == 4 || (op == 5 && p[0] == 3) {
                        video.clear(&mut out)?;
                        out.flush()?;
                        rect = None;
                        prev = None;
                        next_meta = Instant::now();
                    }
                    if op == 2 {
                        size = viewport(&p);
                        c.resize(size)?;
                    } else {
                        c.input(op, &p, size)?;
                    }
                    if op != 5 || p[0] != 0 {
                        next = Instant::now();
                    }
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("input closed".into()),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        let start = Instant::now();
        if start >= next_meta {
            let m = c.metadata()?;
            if trace && report.elapsed() >= Duration::from_secs(2) {
                eprintln!(
                    "video {} | {} frames sent in {:.1}s | {}",
                    m[3],
                    frames,
                    report.elapsed().as_secs_f32(),
                    if video.direct() {
                        "direct"
                    } else if overlay {
                        "guest overlay capable"
                    } else {
                        "desktop"
                    }
                );
                frames = 0;
                report = Instant::now();
            }
            for i in 0..2 {
                if let Some(s) = m[i].as_str() {
                    if s != meta[i] {
                        metadata(&mut out, i as u8 + 1, s)?;
                        meta[i] = s.to_owned();
                    }
                }
            }
            let candidate = if overlay {
                serde_json::from_value::<Rect>(m[2].clone())
                    .ok()
                    .filter(|&[x, y, w, h]| {
                        w >= 160
                            && h >= 120
                            && x.checked_add(w).is_some_and(|r| r <= size[0])
                            && y.checked_add(h).is_some_and(|b| b <= size[1])
                    })
            } else {
                None
            };
            if candidate != rect {
                video.clear(&mut out)?;
                rect = candidate;
                prev = None;
            }
            next_meta = start + Duration::from_millis(350);
        }
        if rect.is_none() || prev.is_none() || start >= next_desktop {
            let img = c.capture(None)?;
            frames::desktop(&mut out, &mut prev, img, rect)?;
            next_desktop = start + Duration::from_secs(2);
        }
        if let Some(r) = rect {
            if video.render(&mut out, c, r, Duration::from_secs_f64(1. / 30.))? {
                frames += 1;
            }
        }
        // Unknown zero-length opcodes are ignored by legacy clients.
        if heartbeat.elapsed() >= Duration::from_secs(15) {
            packet(&mut out, 17, &[])?;
            heartbeat = Instant::now();
        }
        out.flush()?;
        let fps = if video.direct() {
            30.
        } else if video.active().is_some() {
            18.
        } else {
            8.
        };
        next = start + Duration::from_secs_f64(1. / fps);
        // Even a slow capture must yield to queued input.
        if next <= Instant::now() {
            next = Instant::now() + Duration::from_millis(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_reader_waits_for_fragmented_packets_after_hello() -> Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let mut guest = TcpStream::connect(listener.local_addr()?)?;
        let (mut client, _) = listener.accept()?;
        // Simulate Winsock inheritance on Linux as well.
        client.set_nonblocking(true)?;
        configure_guest(&client)?;
        let hello = frames::words(&[640, 480, 24, 1]);
        packet(&mut guest, 1, &hello)?;
        assert_eq!(receive(&mut client)?, (1, hello));
        client.set_read_timeout(None)?;
        let mut reader = client.try_clone()?;
        let mut bytes = Vec::new();
        packet(&mut bytes, 4, &[3])?;
        guest.write_all(&bytes[..3])?;
        let sender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            guest.write_all(&bytes[3..])
        });
        let result = receive(&mut reader);
        sender.join().unwrap()?;
        assert_eq!(result?, (4, vec![3]));
        Ok(())
    }

    use image::{Rgb, RgbImage};
    #[test]
    fn input_lengths_and_viewport_are_bounded() {
        let mut p = Vec::new();
        packet(&mut p, 1, &frames::words(&[0, 65535, 24, 1])).unwrap();
        let (op, hello) = receive(&mut &p[..]).unwrap();
        assert_eq!(op, 1);
        assert_eq!(viewport(&hello), [160, 1200]);
        for (op, len) in [(1u32, 7u32), (5, 0), (6, 2), (3, 65537), (9, 1)] {
            let mut bad = op.to_le_bytes().to_vec();
            bad.extend(len.to_le_bytes());
            assert_eq!(
                receive(&mut &bad[..]).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
    }
    #[test]
    fn bgr_tiles_fill_commit_and_unchanged_frame() {
        let mut img = RgbImage::from_pixel(66, 1, Rgb([100, 20, 3]));
        img.put_pixel(65, 0, Rgb([9, 8, 7]));
        let mut out = vec![];
        let mut prev = None;
        frames::desktop(&mut out, &mut prev, img.clone(), None).unwrap();
        assert_eq!(
            &out[..20],
            &[12, 0, 0, 0, 12, 0, 0, 0, 0, 0, 0, 0, 64, 0, 1, 0, 3, 20, 100, 0]
        );
        assert_eq!(
            &out[20..],
            &[
                11, 0, 0, 0, 14, 0, 0, 0, 64, 0, 0, 0, 2, 0, 1, 0, 3, 20, 100, 7, 8, 9, 13, 0, 0,
                0, 0, 0, 0, 0
            ]
        );
        out.clear();
        frames::desktop(&mut out, &mut prev, img, None).unwrap();
        assert!(out.is_empty());
    }
    #[test]
    fn scrolling_reuses_rows_and_redraws_exposed_edge() {
        let old = RgbImage::from_fn(64, 192, |_, y| Rgb([y as u8, 0, 0]));
        let new = RgbImage::from_fn(64, 192, |_, y| Rgb([(y + 64) as u8, 0, 0]));
        let mut out = vec![];
        frames::desktop(&mut out, &mut Some(old), new, None).unwrap();
        assert_eq!(&out[..12], &[10, 0, 0, 0, 4, 0, 0, 0, 192, 255, 0, 0]);
        assert_eq!(out.len(), 12 + 16 + 64 * 64 * 3 + 8);
    }
    #[test]
    fn overlay_size_and_limited_range() {
        assert_eq!(frames::size([0, 0, 1280, 720], (416, 312)), [416, 234]);
        for (color, y) in [(0, 16), (255, 235)] {
            let pixels = frames::i420(RgbImage::from_pixel(2, 2, Rgb([color; 3])), [2, 2]);
            assert_eq!(pixels, [y, y, y, y, 128, 128]);
        }
        assert_eq!(
            frames::i420(RgbImage::from_pixel(2, 2, Rgb([255, 0, 0])), [2, 2]),
            [82, 82, 82, 82, 90, 240]
        );
    }
    #[test]
    fn url_and_metadata_match_guest_limits() {
        assert_eq!(chrome::url("example.com"), "https://example.com");
        assert_eq!(chrome::url("a b"), "https://duckduckgo.com/?q=a%20b");
        assert!(!chrome::url("file:///example.txt").starts_with("file:"));
        let mut out = vec![];
        metadata(&mut out, 2, "ä\u{ad}ö").unwrap();
        assert_eq!(&out[8..], &[2, 228, 246]);
        out.clear();
        metadata(&mut out, 1, &"a".repeat(900)).unwrap();
        assert_eq!(out.len(), 521);
    }
}
