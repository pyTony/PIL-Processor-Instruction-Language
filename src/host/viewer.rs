//! Dine Display 1.0. Only the worker touches sockets. Each authenticated
//! request carries bounded input followed by a single frame pull.
use super::{graphics_mode, scan_text, Event, Key, Mods, Session};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

const MAX_DIM: usize = 4096;
const MAX_PIXELS: usize = 4_194_304;

type Frame = (usize, usize, Vec<u32>);
type GraphicsStamp = (u64, u64, u8, Option<(u16, u16, u16, u16, u64)>);
enum FrameReply {
    Empty,
    Unchanged,
    Frame(Frame),
}
struct Request {
    input: Vec<Event>,
    fresh: bool,
    reply: SyncSender<FrameReply>,
}
pub(super) struct Display {
    requests: Receiver<Request>,
    pending: Option<(SyncSender<FrameReply>, bool)>,
    last_graphics_stamp: Option<GraphicsStamp>,
    font: Vec<u8>,
    start: Instant,
    stop: mpsc::Sender<()>,
}
impl Display {
    pub(super) fn open() -> Result<Self, String> {
        let font = crate::dos::vga_text::font()?;
        let (tx, requests) = mpsc::sync_channel(1);
        let (stop, shutdown) = mpsc::channel();
        listen(tx, shutdown).map_err(|e| format!("Dine Display: {e}"))?;
        Ok(Self {
            requests,
            pending: None,
            last_graphics_stamp: None,
            font,
            start: Instant::now(),
            stop,
        })
    }
    pub(super) fn poll(&mut self, events: &mut Vec<Event>) {
        if self.pending.is_none() {
            if let Ok(request) = self.requests.try_recv() {
                events.extend(request.input);
                self.pending = Some((request.reply, request.fresh));
            }
        }
    }
    pub(super) fn present(&mut self, session: &Session) -> Result<(), String> {
        let Some((reply, fresh)) = self.pending.take() else {
            return Ok(());
        };
        let machine = session.machine().ok_or("session state lost")?;
        let response = if graphics_mode(machine) {
            let stamp = crate::dos::desktop_graphics_stamp(machine);
            if !fresh && self.last_graphics_stamp.as_ref() == Some(&stamp) {
                FrameReply::Unchanged
            } else if let Some(frame) = crate::dos::desktop_vga_frame(machine) {
                self.last_graphics_stamp = Some(stamp);
                FrameReply::Frame(frame)
            } else {
                self.last_graphics_stamp = None;
                FrameReply::Empty
            }
        } else {
            self.last_graphics_stamp = None;
            match scan_text(session, &self.font, self.start).ok() {
                Some(frame) => FrameReply::Frame(frame),
                None => FrameReply::Empty,
            }
        };
        let _ = reply.try_send(response);
        Ok(())
    }
}
impl Drop for Display {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    }
}

fn listen(tx: SyncSender<Request>, shutdown: Receiver<()>) -> io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    let pin = format!("{:012}", random_u64()? % 1_000_000_000_000);
    eprintln!(
        "Dine Display 1.0  {}-{}",
        listener.local_addr()?.port(),
        pin
    );
    std::thread::Builder::new()
        .name("dine-display".into())
        .spawn(move || {
            while shutdown.recv_timeout(Duration::from_millis(50))
                == Err(mpsc::RecvTimeoutError::Timeout)
            {
                if let Ok((mut stream, _)) = listener.accept() {
                    let _ = serve(&mut stream, &pin, &tx);
                }
            }
        })?;
    Ok(())
}

fn random_u64() -> io::Result<u64> {
    let mut random = [0u8; 8];
    #[cfg(unix)]
    {
        std::fs::File::open("/dev/urandom")?.read_exact(&mut random)?;
    }
    #[cfg(windows)]
    {
        const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
        #[link(name = "bcrypt")]
        extern "system" {
            fn BCryptGenRandom(
                algorithm: *mut std::ffi::c_void,
                buffer: *mut u8,
                length: u32,
                flags: u32,
            ) -> i32;
        }
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                random.as_mut_ptr(),
                random.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status < 0 {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("BCryptGenRandom failed: 0x{:08x}", status as u32),
            ));
        }
    }
    Ok(u64::from_ne_bytes(random))
}

fn decode(data: [u8; 6]) -> Option<Event> {
    let [kind, flags, a, b, c, d] = data;
    if data == [3, 0, 0, 0, 0, 0] {
        return Some(Event::Quit);
    }
    let x = u16::from_be_bytes([a, b]);
    let y = u16::from_be_bytes([c, d]);
    if kind == 2 && flags <= 1 {
        return Some(Event::Mouse {
            x: x.into(),
            y: y.into(),
            width: 65536,
            height: 65536,
            buttons: flags.into(),
            shift: false,
            raw_deltas: false,
        });
    }
    if kind != 1 || flags > 7 || y != 0 {
        return None;
    }
    let key = match x {
        8 => Key::Backspace,
        9 => Key::Tab,
        13 => Key::Enter,
        27 => Key::Escape,
        32..=126 => Key::Char(x as u8 as char),
        256 => Key::Up,
        257 => Key::Down,
        258 => Key::Left,
        259 => Key::Right,
        260 => Key::Home,
        261 => Key::End,
        262 => Key::PageUp,
        263 => Key::PageDown,
        264 => Key::Insert,
        265 => Key::Delete,
        273..=284 if flags == 0 => Key::F((x - 272) as u8),
        _ => return None,
    };
    Some(Event::Key(
        key,
        Mods {
            shift: flags & 1 != 0,
            ctrl: flags & 2 != 0,
            alt: flags & 4 != 0,
        },
    ))
}

fn serve(socket: &mut TcpStream, pin: &str, tx: &SyncSender<Request>) -> io::Result<()> {
    let timeout = Some(Duration::from_secs(3));
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(timeout)?;
    socket.set_write_timeout(timeout)?;
    socket.set_nodelay(true)?;
    let mut hello = [0; 16];
    socket.read_exact(&mut hello)?;
    if hello[..4] != *b"DDS1" || &hello[4..] != pin.as_bytes() {
        return Ok(());
    }
    socket.write_all(b"DDS1")?;
    let mut previous: Option<Frame> = None;
    let mut bytes = Vec::new();
    let mut held = None;
    let result = (|| loop {
        let mut count = [0];
        socket.read_exact(&mut count)?;
        if count[0] > 32 {
            return Ok(());
        }
        let mut input = Vec::new();
        for _ in 0..count[0] {
            let mut data = [0; 6];
            socket.read_exact(&mut data)?;
            let Some(event) = decode(data) else {
                return Ok(());
            };
            input.push(event);
        }
        let (reply, rx) = mpsc::sync_channel(1);
        let mut release = held;
        for event in &input {
            if let Event::Mouse { x, y, buttons, .. } = *event {
                release = (buttons != 0).then_some(Event::Mouse {
                    x,
                    y,
                    width: 65536,
                    height: 65536,
                    buttons: 0,
                    shift: false,
                    raw_deltas: false,
                });
            }
        }
        if tx
            .send(Request {
                input,
                fresh: previous.is_none(),
                reply,
            })
            .is_err()
        {
            return Ok(());
        }
        held = release;
        let Ok(reply) = rx.recv() else { return Ok(()) };
        if let FrameReply::Frame(frame) = reply {
            let (w, h, ref pixels) = frame;
            if w > 0
                && h > 0
                && w <= MAX_DIM
                && h <= MAX_DIM
                && pixels.len() <= MAX_PIXELS
                && w * h == pixels.len()
                && previous.as_ref() != Some(&frame)
            {
                bytes.clear();
                bytes.reserve(4 + pixels.len() * 4);
                bytes.extend((w as u16).to_be_bytes());
                bytes.extend((h as u16).to_be_bytes());
                for pixel in pixels {
                    bytes.extend((pixel | 0xff00_0000).to_be_bytes());
                }
                socket.write_all(&bytes)?;
                previous = Some(frame);
                continue;
            }
        }
        socket.write_all(&[0; 4])?;
    })();
    if let Some(event) = held {
        let (reply, _) = mpsc::sync_channel(1);
        let _ = tx.send(Request {
            input: vec![event],
            fresh: false,
            reply,
        });
    }
    result
}
