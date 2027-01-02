//! Exercise the real executable and a disposable Chromium profile. Only the
//! local fixture page knows whether its synthetic cookie was returned.
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

fn session(home: &Path, url: &str, persistent: bool) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pil-browser"));
    cmd.args([
        "--bind",
        "127.0.0.1",
        "--port",
        "0",
        "--url",
        url,
        "--once",
        "--chrome",
    ])
    .arg(std::env::var_os("PIL_TEST_CHROME").expect("set PIL_TEST_CHROME to the Chrome executable"))
    .env("HOME", home)
    .env("LOCALAPPDATA", home)
    .env_remove("DINE_VIDEO_PORT")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped());
    if persistent {
        cmd.arg("--profile");
    }
    let mut child = cmd.spawn().unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let addr = line.split_whitespace().nth(2).unwrap();
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    stream
        .write_all(&[1, 0, 0, 0, 8, 0, 0, 0, 64, 1, 240, 0, 24, 0, 0, 0])
        .unwrap();
    if persistent {
        child.stdin.take().unwrap().write_all(b"yes\n").unwrap();
    }
    let mut title = String::new();
    for _ in 0..256 {
        let mut h = [0; 8];
        stream.read_exact(&mut h).unwrap();
        let len = u32::from_le_bytes(h[4..].try_into().unwrap()) as usize;
        let mut payload = vec![0; len];
        stream.read_exact(&mut payload).unwrap();
        if h[0] == 14 && payload[0] == 2 {
            title = String::from_utf8(payload[1..].to_vec()).unwrap();
            if matches!(title.as_str(), "fresh" | "returning") {
                break;
            }
        }
    }
    drop(stream);
    assert!(child.wait().unwrap().success());
    title
}

#[test]
#[ignore = "requires PIL_TEST_CHROME"]
fn cookie_survives_only_with_opt_in() {
    let home = tempfile::tempdir().unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", server.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut conn in server.incoming().flatten() {
            std::thread::spawn(move || {
                conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut known = false;
                for line in BufReader::new(&conn).lines().map_while(Result::ok) {
                    if line.is_empty() {
                        break;
                    }
                    if line == "Cookie: fixture=1" {
                        known = true;
                    }
                }
                let title = if known { "returning" } else { "fresh" };
                let _=write!(conn,"HTTP/1.1 200 OK\r\nConnection: close\r\nCache-Control: no-store\r\nContent-Type: text/html\r\nSet-Cookie: fixture=1; Max-Age=600; Path=/\r\n\r\n<title>{title}</title>");
            });
        }
    });
    assert_eq!(session(home.path(), &url, true), "fresh");
    assert_eq!(session(home.path(), &url, true), "returning");
    assert_eq!(session(home.path(), &url, false), "fresh");
}
