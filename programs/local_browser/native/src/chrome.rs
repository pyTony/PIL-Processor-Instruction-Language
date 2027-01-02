use crate::{word, Options, Rect, Result, STOP};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::RgbImage;
use serde_json::{json, Value};
use std::{
    env, fs, io,
    net::TcpStream,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::atomic::Ordering,
    thread,
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket};

#[derive(Debug)]
pub struct TransientError(pub String);
impl std::fmt::Display for TransientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for TransientError {}

struct Process {
    child: Child,
    _profile: Option<tempfile::TempDir>,
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
pub struct Chrome {
    socket: WebSocket<TcpStream>,
    _process: Process,
    session: Value,
    id: u64,
}

fn executable() -> Result<PathBuf> {
    let mut paths = Vec::new();
    for var in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"] {
        if let Some(base) = env::var_os(var) {
            for exe in [
                "Microsoft/Edge/Application/msedge.exe",
                "Google/Chrome/Application/chrome.exe",
            ] {
                paths.push(PathBuf::from(&base).join(exe));
            }
        }
    }
    for dir in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
        for exe in [
            "chromium",
            "google-chrome",
            "chromium-browser",
            "microsoft-edge",
            "chrome.exe",
            "msedge.exe",
        ] {
            paths.push(dir.join(exe));
        }
    }
    paths
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| "Specify a Chrome or Edge executable with --chrome".into())
}

pub fn url(input: &str) -> String {
    let s = input.trim_matches([' ', '\0']);
    if s.is_empty() || s == "about:blank" {
        return "about:blank".into();
    }
    if s.starts_with("https://") || s.starts_with("http://") {
        return s.into();
    }
    if !s.contains(char::is_whitespace)
        && !s.contains("://")
        && (s.contains('.') || s.starts_with("localhost"))
    {
        return format!("https://{s}");
    }
    let query = s
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect::<String>();
    format!("https://duckduckgo.com/?q={query}")
}

impl Chrome {
    pub fn start(opts: &Options, size: [u16; 2]) -> Result<Self> {
        let profile = if opts.profile {
            None
        } else {
            Some(tempfile::tempdir()?)
        };
        let dir = if let Some(p) = &profile {
            p.path().to_path_buf()
        } else {
            profile_path()?
        };
        let port_file = dir.join("DevToolsActivePort");
        let previous = fs::read_to_string(&port_file).ok();
        let mut cmd = Command::new(match &opts.chrome {
            Some(p) => p.into(),
            None => executable()?,
        });
        cmd.args([
            "--headless=new",
            "--no-first-run",
            "--disable-sync",
            "--disable-extensions",
            "--disable-background-networking",
            "--disable-dev-shm-usage",
            "--autoplay-policy=no-user-gesture-required",
            "--remote-debugging-port=0",
        ]);
        if opts.mute {
            cmd.arg("--mute-audio");
        }
        if opts.software {
            cmd.arg("--disable-gpu");
        }

        let child = cmd
            .arg(format!("--user-data-dir={}", dir.display()))
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let mut process = Process {
            child,
            _profile: profile,
        };
        let start = Instant::now();
        let endpoint = loop {
            if let Some(status) = process.child.try_wait()? {
                return Err(format!("{} exited before DevTools was ready ({status}). Close any dedicated login window and check --chrome.",cmd.get_program().to_string_lossy()).into());
            }
            if start.elapsed() > Duration::from_secs(15) {
                return Err("Profile busy or Chrome startup timed out".into());
            }
            if let Ok(info) = fs::read_to_string(&port_file) {
                if Some(&info) == previous.as_ref() {
                    thread::sleep(Duration::from_millis(50));
                    continue;
                }
                let mut lines = info.lines();
                if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                    if path.starts_with("/devtools/browser/") {
                        break format!("127.0.0.1:{}{}", port.parse::<u16>()?, path);
                    }
                }
            }
            thread::sleep(Duration::from_millis(50));
        };
        let stream = TcpStream::connect(endpoint.split('/').next().unwrap())?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        let (socket, _) = tungstenite::client(format!("ws://{endpoint}"), stream)?;
        let mut c = Self {
            socket,
            _process: process,
            session: Value::Null,
            id: 0,
        };
        let target = c.call("Target.createTarget", json!({"url":"about:blank"}))?;
        c.session = c.call(
            "Target.attachToTarget",
            json!({"targetId":target["targetId"],"flatten":true}),
        )?["sessionId"]
            .take();
        c.call("Page.bringToFront", json!({}))?;
        c.resize(size)?;
        c.call("Page.navigate", json!({"url":url(&opts.url)}))?;
        Ok(c)
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.id += 1;
        let mut req = json!({"id":self.id,"method":method,"params":params});
        if !self.session.is_null() {
            req["sessionId"] = self.session.clone();
        }
        self.socket.send(Message::text(req.to_string()))?;
        let timeout = match method {
            "Page.captureScreenshot" | "Page.navigate" => Duration::from_secs(20),
            _ => Duration::from_secs(15),
        };
        let child = &mut self._process.child;
        read_response(&mut self.socket, self.id, method, timeout, || {
            if let Some(status) = child.try_wait()? {
                return Err(format!("Chrome exited ({status})").into());
            }
            Ok(())
        })
    }

    pub fn resize(&mut self, [w, h]: [u16; 2]) -> Result<()> {
        self.call("Emulation.setDeviceMetricsOverride",json!({"width":w,"height":h,"screenWidth":w,"screenHeight":h,"deviceScaleFactor":1,"mobile":false}))?;
        Ok(())
    }

    pub fn capture(&mut self, clip: Option<(Rect, u16)>) -> Result<RgbImage> {
        let params = if let Some(([x, y, w, h], sw)) = clip {
            json!({"format":"jpeg","quality":90,"optimizeForSpeed":true,"fromSurface":true,"clip":{"x":x,"y":y,"width":w,"height":h,"scale":sw as f64/w as f64}})
        } else {
            json!({"format":"png","fromSurface":true})
        };
        let v = self.call("Page.captureScreenshot", params)?;
        let bytes = STANDARD.decode(v["data"].as_str().ok_or("missing capture")?)?;
        Ok(image::load_from_memory(&bytes)?.into_rgb8())
    }

    pub fn metadata(&mut self) -> Result<Value> {
        let expr = r#"(() => {
 let rect=null,area=0,state=null,largest=0;
 for(const v of document.querySelectorAll('video')){

 const r=v.getBoundingClientRect();
 const x=Math.max(0,Math.round(r.left)),y=Math.max(0,Math.round(r.top));
 const w=Math.min(innerWidth,Math.round(r.right))-x,h=Math.min(innerHeight,Math.round(r.bottom))-y;
 if(w>0&&h>0&&w*h>largest){
 largest=w*h;
 state={time:Math.floor(v.currentTime),ready:v.readyState,network:v.networkState,paused:v.paused,ended:v.ended,error:v.error?.code||0,buffered:v.buffered.length?Math.floor(v.buffered.end(v.buffered.length-1)):0};
 }
 if(v.paused||v.ended||v.readyState<2||v.error)continue;
 if(w<160||h<120||(v.muted&&(w<400||h<225))||w*h<=area)continue;
 rect=[x,y,w,h];area=w*h;
 }
 return [location.href,document.title,rect,state];
 })()"#;
        let mut result = self.call(
            "Runtime.evaluate",
            json!({"expression":expr,"returnByValue":true}),
        )?;
        Ok(result["result"]["value"].take())
    }

    pub fn input(&mut self, op: u32, p: &[u8], [w, h]: [u16; 2]) -> Result<()> {
        match op {
            3 => {
                self.call(
                    "Page.navigate",
                    json!({"url":url(&String::from_utf8_lossy(p))}),
                )?;
            }
            4 => match p[0] {
                1 | 2 => {
                    let hist = self.call("Page.getNavigationHistory", json!({}))?;
                    let idx =
                        hist["currentIndex"].as_i64().unwrap_or(0) + if p[0] == 1 { -1 } else { 1 };
                    if let Some(id) = hist["entries"][idx as usize]["id"].as_i64() {
                        self.call("Page.navigateToHistoryEntry", json!({"entryId":id}))?;
                    }
                }
                3 => {
                    self.call("Page.reload", json!({}))?;
                }
                4 => {
                    self.call("Page.stopLoading", json!({}))?;
                }
                5 | 6 => {
                    let dy = (h as i32 / 2).clamp(120, 240) * if p[0] == 5 { -1 } else { 1 };
                    self.call(
                        "Input.dispatchMouseEvent",
                        json!({"type":"mouseWheel","x":w/2,"y":h/2,"deltaX":0,"deltaY":dy}),
                    )?;
                }
                _ => {}
            },
            5 => {
                let x = word(p, 2) as i16;
                let y = word(p, 4) as i16;
                let btn = match p[1] {
                    1 => "left",
                    2 => "right",
                    3 => "middle",
                    _ => "none",
                };
                let params = match p[0] {
                    0 => json!({"type":"mouseMoved","x":x,"y":y}),
                    1 | 2 => {
                        json!({"type":if p[0]==1{"mousePressed"}else{"mouseReleased"},"button":btn,"clickCount":1,"x":x,"y":y})
                    }
                    3 => {
                        json!({"type":"mouseWheel","x":x,"y":y,"deltaX":0,"deltaY":-(word(p,6) as i16 as i32)})
                    }
                    _ => return Ok(()),
                };
                self.call("Input.dispatchMouseEvent", params)?;
            }
            6 => {
                let vk = word(p, 1);
                let ch = word(p, 3);
                if p[0] == 3 && (32..=255).contains(&ch) {
                    let text = encoding_rs::WINDOWS_1252.decode(&[ch as u8]).0.into_owned();
                    self.call("Input.insertText", json!({"text":text}))?;
                } else if matches!(p[0], 1 | 2) {
                    let key = match vk {
                        8 => "Backspace",
                        9 => "Tab",
                        13 => "Enter",
                        27 => "Escape",
                        32 => " ",
                        33 => "PageUp",
                        34 => "PageDown",
                        35 => "End",
                        36 => "Home",
                        37 => "ArrowLeft",
                        38 => "ArrowUp",
                        39 => "ArrowRight",
                        40 => "ArrowDown",
                        46 => "Delete",
                        _ => "",
                    };
                    let mut params = json!({"type":if p[0]==1{"rawKeyDown"}else{"keyUp"},"key":key,"windowsVirtualKeyCode":vk,"nativeVirtualKeyCode":vk});
                    if vk == 13 && p[0] == 1 {
                        params["type"] = json!("keyDown");
                        params["text"] = json!("\r");
                    }
                    self.call("Input.dispatchKeyEvent", params)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

// Never attach to a user's everyday browser profile. Let the browser own
// cookies and login state. No password, cookie or token import/export.
fn profile_path() -> Result<PathBuf> {
    let root = env::var_os(if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "HOME"
    })
    .ok_or("missing user data directory")?;
    let dir = PathBuf::from(root).join(".pil-browser").join("profile");
    if !dir.is_absolute() {
        return Err("expected absolute user data directory".into());
    }
    if !dir.exists() {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(dir.join("Default"))?;
        let mut prefs = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(dir.join("Default/Preferences"))?;
        use std::io::Write;
        prefs.write_all(
            br#"{"credentials_enable_service":false,"profile":{"password_manager_enabled":false}}"#,
        )?;
    }
    Ok(dir)
}

pub fn host_login(opts: &Options) -> Result<()> {
    let path = profile_path()?;
    println!("Using a dedicated host profile. Sign in manually, decline password saving and close the browser before running --profile.");
    let status = Command::new(match &opts.chrome {
        Some(p) => PathBuf::from(p),
        None => executable()?,
    })
    .arg(format!("--user-data-dir={}", path.display()))
    .args([
        "--no-first-run",
        "--disable-sync",
        "--disable-background-mode",
        "https://www.youtube.com/",
    ])
    .status()?;
    if !status.success() {
        return Err("host browser failed".into());
    }
    Ok(())
}

fn read_response(
    socket: &mut WebSocket<TcpStream>,
    id: u64,
    method: &str,
    timeout: Duration,
    mut check_alive: impl FnMut() -> Result<()>,
) -> Result<Value> {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if STOP.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        match socket.read() {
            Ok(Message::Text(s)) => {
                let mut v: Value = serde_json::from_str(&s)?;
                if v["id"].as_u64() == Some(id) {
                    if !v["error"].is_null() {
                        return Err(Box::new(TransientError(format!(
                            "{method}: {}",
                            v["error"]
                        ))));
                    }
                    return Ok(v["result"].take());
                }
            }
            Ok(Message::Close(_)) => return Err("Chrome DevTools socket closed".into()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(ref e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut
                        | io::ErrorKind::WouldBlock
                        | io::ErrorKind::Interrupted
                ) =>
            {
                check_alive()?;
            }
            Err(e) => return Err(e.into()),
        }
    }
    check_alive()?;
    Err(Box::new(TransientError(format!("{method} timed out"))))
}

impl Drop for Chrome {
    fn drop(&mut self) {
        let _ = self.socket.send(Message::text(
            json!({"id":self.id+1,"method":"Browser.close"}).to_string(),
        ));
        for _ in 0..40 {
            if matches!(self._process.child.try_wait(), Ok(Some(_))) {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, TcpListener};

    #[test]
    fn read_response_retries_read_timeouts_and_skips_stale_ids() -> Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            ws.send(Message::text(r#"{"id":1,"result":{"ok":false}}"#))
                .unwrap();
            thread::sleep(Duration::from_millis(110));
            ws.send(Message::text(r#"{"id":2,"result":{"ok":true}}"#))
                .unwrap();
            let _ = ws.flush();
            thread::sleep(Duration::from_millis(50));
        });

        let stream = TcpStream::connect(addr)?;
        stream.set_read_timeout(Some(Duration::from_millis(40)))?;
        let (mut ws, _) = tungstenite::client(format!("ws://{addr}"), stream)?;
        let res = read_response(&mut ws, 2, "Page.captureScreenshot", Duration::from_secs(2), || {
            Ok(())
        })?;
        assert_eq!(res["ok"], json!(true));
        server.join().unwrap();
        Ok(())
    }

    #[test]
    fn read_response_classifies_timeout_as_transient_and_close_as_fatal() -> Result<()> {
        // Deadline expiration -> TransientError
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let _ws = tungstenite::accept(stream).unwrap();
            thread::sleep(Duration::from_millis(250));
        });

        let stream = TcpStream::connect(addr)?;
        stream.set_read_timeout(Some(Duration::from_millis(30)))?;
        let (mut ws, _) = tungstenite::client(format!("ws://{addr}"), stream)?;
        let err = read_response(
            &mut ws,
            1,
            "Page.captureScreenshot",
            Duration::from_millis(90),
            || Ok(()),
        )
        .unwrap_err();
        assert!(err.is::<TransientError>(), "expected TransientError, got: {err}");
        server.join().unwrap();

        // Peer close -> fatal (not TransientError)
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            let _ = ws.close(None);
            let _ = ws.flush();
        });

        let stream = TcpStream::connect(addr)?;
        stream.set_read_timeout(Some(Duration::from_millis(50)))?;
        let (mut ws, _) = tungstenite::client(format!("ws://{addr}"), stream)?;
        let err = read_response(
            &mut ws,
            1,
            "Page.captureScreenshot",
            Duration::from_secs(2),
            || Ok(()),
        )
        .unwrap_err();
        assert!(
            !err.is::<TransientError>(),
            "expected fatal error on close, got TransientError: {err}"
        );
        server.join().unwrap();
        Ok(())
    }
}
