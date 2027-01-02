#!/usr/bin/env python3
"""Host-side headless Chromium bridge for the PIL local guest browser.

Renders modern HTTPS/JS web pages on the host via Chrome/Edge DevTools Protocol
(CDP) and streams dirty 64x64 top-down 24-bit BGR tiles plus vertical scroll
hints over TCP to a tiny Win95-compatible client (`pilbrow.exe`).

Uses only the Python standard library and Pillow (no Playwright/websockets).
"""

from __future__ import annotations

import argparse
import base64
import functools
import hashlib
import http.server
import io
import json
import math
import os
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
import urllib.request
from typing import Any

try:
    from PIL import Image
except ImportError:  # pragma: no cover - optional for stdlib unit tests
    Image = None  # type: ignore[assignment]

# Binary protocol opcodes (little-endian '<II' header: opcode, payload_len)
OP_HELLO = 1      # C->H: u16 w, u16 h, u16 bpp, u16 reserved
OP_RESIZE = 2     # C->H: u16 w, u16 h
OP_NAV = 3        # C->H: utf-8 url
OP_ACTION = 4     # C->H: u8 act (1=back, 2=fwd, 3=reload, 4=stop, 5=pgup, 6=pgdn)
OP_MOUSE = 5      # C->H: u8 kind, u8 btn, i16 x, i16 y, i16 delta
OP_KEY = 6        # C->H: u8 kind, u16 vk, u16 ch

OP_SCROLL = 10    # H->C: i16 dy, u16 reserved
OP_TILE = 11      # H->C: u16 x, u16 y, u16 w, u16 h + raw top-down BGR bytes
OP_FILL = 12      # H->C: u16 x, u16 y, u16 w, u16 h, u8 b, u8 g, u8 r, u8 pad
OP_COMMIT = 13    # H->C: empty
OP_META = 14      # H->C: u8 kind (1=url, 2=title, 3=status) + text bytes
OP_OVERLAY = 15   # H->C: u16 dx,dy,dw,dh,sw,sh, u8 fmt,rsv + raw I420 bytes
OP_OVERLAY_CLEAR = 16  # H->C: empty

HELLO_FLAG_OVERLAY = 0x0001
OVERLAY_FMT_I420 = 1
OVERLAY_MAX_W = 416
OVERLAY_MAX_H = 312
OVERLAY_MAX_BYTES = 262144  # Matches pilbrow.pas OV_BUF_MAX (256 KiB).
OVERLAY_MIN_W = 160
OVERLAY_MIN_H = 120
OVERLAY_MUTED_MIN_W = 400
OVERLAY_MUTED_MIN_H = 225
OVERLAY_HDR_FMT = "<HHHHHHBB"  # 14 bytes

TILE_SIZE = 64

# Map common Win32 virtual-key codes to CDP (key, code, windowsVirtualKeyCode).
VK_MAP: dict[int, tuple[str, str]] = {
    0x08: ("Backspace", "Backspace"),
    0x09: ("Tab", "Tab"),
    0x0D: ("Enter", "Enter"),
    0x1B: ("Escape", "Escape"),
    0x20: (" ", "Space"),
    0x21: ("PageUp", "PageUp"),
    0x22: ("PageDown", "PageDown"),
    0x23: ("End", "End"),
    0x24: ("Home", "Home"),
    0x25: ("ArrowLeft", "ArrowLeft"),
    0x26: ("ArrowUp", "ArrowUp"),
    0x27: ("ArrowRight", "ArrowRight"),
    0x28: ("ArrowDown", "ArrowDown"),
    0x2D: ("Insert", "Insert"),
    0x2E: ("Delete", "Delete"),
    0x70: ("F1", "F1"),
    0x71: ("F2", "F2"),
    0x72: ("F3", "F3"),
    0x73: ("F4", "F4"),
    0x74: ("F5", "F5"),
}


def find_browser(explicit: str | None) -> str:
    if explicit:
        if os.path.isfile(explicit):
            return explicit
        raise FileNotFoundError(f"Browser not found at {explicit}")
    for name in ("google-chrome", "chromium", "chromium-browser", "chrome", "msedge"):
        found = shutil.which(name)
        if found:
            return found
    candidates: list[str] = []
    for var in ("PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"):
        base = os.environ.get(var)
        if not base:
            continue
        candidates.append(os.path.join(base, "Google", "Chrome", "Application", "chrome.exe"))
        candidates.append(os.path.join(base, "Microsoft", "Edge", "Application", "msedge.exe"))
    for path in candidates:
        if os.path.isfile(path):
            return path
    raise FileNotFoundError("Could not find Chrome or Edge. Pass --chrome <path>.")


def local_ipv4_addresses() -> list[str]:
    ips: list[str] = []
    try:
        for info in socket.getaddrinfo(socket.gethostname(), None, socket.AF_INET):
            ip = info[4][0]
            if not ip.startswith("127.") and not ip.startswith("169.254.") and ip not in ips:
                ips.append(ip)
    except OSError:
        pass
    if not ips:
        try:
            probe = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            probe.connect(("1.1.1.1", 53))
            ip = probe.getsockname()[0]
            probe.close()
            if not ip.startswith("127."):
                ips.append(ip)
        except OSError:
            pass
    return ips


def encode_ansi_title(title: str, limit: int = 200) -> bytes:
    """Encode a page title as Windows-1252 for Win95 SetWindowTextA."""
    cleaned = title.replace("\u00ad", "")
    return cleaned.encode("cp1252", errors="replace")[:limit]


def clamp_video_rect(
    rect: tuple[int, int, int, int] | list[int] | None,
    vp_w: int,
    vp_h: int,
) -> tuple[int, int, int, int] | None:
    """Clamp a video rectangle to the viewport; return None if too small."""
    if rect is None or len(rect) != 4:
        return None
    x, y, w, h = (int(v) for v in rect)
    x0 = max(0, x)
    y0 = max(0, y)
    x1 = min(int(vp_w), x + w)
    y1 = min(int(vp_h), y + h)
    cw = x1 - x0
    ch = y1 - y0
    if cw < 64 or ch < 48:
        return None
    return (x0, y0, cw, ch)


def select_overlay_video(
    info: tuple[int, int, int, int] | tuple[int, int, int, int, bool] | list[Any] | None,
    vp_w: int,
    vp_h: int,
) -> tuple[int, int, int, int] | None:
    """Filter and clamp a candidate video rect for Stage 3 overlay playback.

    Rejects off-screen clips, tiny elements, and small muted hover-previews
    in video feeds so browsing and scrolling stay responsive.
    """
    if info is None or len(info) not in (4, 5):
        return None
    x, y, w, h = (int(v) for v in info[:4])
    muted = bool(info[4]) if len(info) == 5 else False
    if w < OVERLAY_MIN_W or h < OVERLAY_MIN_H:
        return None
    if muted and (w < OVERLAY_MUTED_MIN_W or h < OVERLAY_MUTED_MIN_H):
        return None
    clamped = clamp_video_rect((x, y, w, h), vp_w, vp_h)
    if clamped is None:
        return None
    if clamped[2] < OVERLAY_MIN_W or clamped[3] < OVERLAY_MIN_H:
        return None
    return clamped


def compute_overlay_src_size(
    dst_w: int,
    dst_h: int,
    max_w: int = OVERLAY_MAX_W,
    max_h: int = OVERLAY_MAX_H,
    max_bytes: int = OVERLAY_MAX_BYTES,
) -> tuple[int, int]:
    """Scale (dst_w, dst_h) down to fit (max_w, max_h) and I420 byte budget."""
    dw = max(2, int(dst_w))
    dh = max(2, int(dst_h))
    scale = min(1.0, max_w / dw, max_h / dh)
    sw = max(2, int(dw * scale) & ~1)
    sh = max(2, int(dh * scale) & ~1)
    if max_bytes > 0 and (sw * sh * 3) // 2 > max_bytes:
        fit = math.sqrt((max_bytes * 2) / (3 * sw * sh))
        sw = max(2, int(sw * fit) & ~1)
        sh = max(2, int(sh * fit) & ~1)
        while (sw * sh * 3) // 2 > max_bytes and (sw > 2 or sh > 2):
            if sw >= sh and sw > 2:
                sw -= 2
            elif sh > 2:
                sh -= 2
            else:
                break
    return (sw, sh)


def tile_covered_by_rect(
    tx: int,
    ty: int,
    tw: int,
    th: int,
    rect: tuple[int, int, int, int],
) -> bool:
    """Return True when a tile lies completely inside an active video rect."""
    rx, ry, rw, rh = rect
    return tx >= rx and ty >= ry and (tx + tw) <= (rx + rw) and (ty + th) <= (ry + rh)


_Y_LIMITED_LUT = [round(16 + (v * 219) / 255) for v in range(256)]
_UV_LIMITED_LUT = [round(128 + ((v - 128) * 224) / 255) for v in range(256)]


def image_to_i420(img: Any, src_w: int, src_h: int) -> bytes:
    """Convert a PIL image to limited-range BT.601 planar I420 (Y, U, V)."""
    if img.size != (src_w, src_h):
        img = img.resize((src_w, src_h), Image.Resampling.LANCZOS)
    ycbcr = img.convert("YCbCr")
    y_plane, u_plane, v_plane = ycbcr.split()
    uv_size = (src_w // 2, src_h // 2)
    y_lim = y_plane.point(_Y_LIMITED_LUT)
    u_small = u_plane.resize(uv_size, Image.Resampling.BILINEAR).point(_UV_LIMITED_LUT)
    v_small = v_plane.resize(uv_size, Image.Resampling.BILINEAR).point(_UV_LIMITED_LUT)
    return y_lim.tobytes() + u_small.tobytes() + v_small.tobytes()


def parse_byte_range(header: str | None, file_size: int) -> tuple[int, int] | None:
    """Parse a single HTTP Range header (`bytes=...`) against `file_size`."""
    if not header or file_size <= 0:
        return None
    text = header.strip()
    if not text.lower().startswith("bytes="):
        return None
    spec = text[6:].strip()
    if not spec or "," in spec or "-" not in spec:
        return None
    start_s, end_s = spec.split("-", 1)
    start_s = start_s.strip()
    end_s = end_s.strip()
    try:
        if not start_s:
            if not end_s:
                return None
            suffix = int(end_s)
            if suffix <= 0:
                return None
            start = max(0, file_size - suffix)
            end = file_size - 1
        else:
            start = int(start_s)
            end = int(end_s) if end_s else file_size - 1
            if start < 0 or start >= file_size or end < start:
                return None
            end = min(end, file_size - 1)
    except ValueError:
        return None
    return (start, end)


class RangeHTTPRequestHandler(http.server.SimpleHTTPRequestHandler):
    """Static file handler supporting HTTP byte-range seeking on 127.0.0.1."""

    _range_remaining: int | None = None

    def log_message(self, format: str, *args: Any) -> None:
        pass

    def send_head(self) -> Any:
        path = self.translate_path(self.path)
        if os.path.isdir(path) or not os.path.isfile(path):
            self._range_remaining = None
            return super().send_head()
        ctype = self.guess_type(path)
        try:
            f = open(path, "rb")
        except OSError:
            self.send_error(404, "File not found")
            return None
        try:
            fs = os.fstat(f.fileno())
            file_size = fs.st_size
            range_hdr = self.headers.get("Range")
            if range_hdr is not None:
                parsed = parse_byte_range(range_hdr, file_size)
                if parsed is None:
                    f.close()
                    self.send_response(416, "Requested Range Not Satisfiable")
                    self.send_header("Content-Range", f"bytes */{file_size}")
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    self._range_remaining = None
                    return None
                start, end = parsed
                length = end - start + 1
                self.send_response(206, "Partial Content")
                self.send_header("Content-Type", ctype)
                self.send_header("Accept-Ranges", "bytes")
                self.send_header("Content-Range", f"bytes {start}-{end}/{file_size}")
                self.send_header("Content-Length", str(length))
                self.send_header("Last-Modified", self.date_time_string(fs.st_mtime))
                self.end_headers()
                f.seek(start)
                self._range_remaining = length
                return f
            self.send_response(200)
            self.send_header("Content-Type", ctype)
            self.send_header("Accept-Ranges", "bytes")
            self.send_header("Content-Length", str(file_size))
            self.send_header("Last-Modified", self.date_time_string(fs.st_mtime))
            self.end_headers()
            self._range_remaining = None
            return f
        except Exception:
            f.close()
            raise

    def copyfile(self, source: Any, outputfile: Any) -> None:
        remaining = self._range_remaining
        if remaining is None:
            try:
                super().copyfile(source, outputfile)
            except (BrokenPipeError, ConnectionResetError):
                pass
            return
        try:
            while remaining > 0:
                chunk = source.read(min(65536, remaining))
                if not chunk:
                    break
                outputfile.write(chunk)
                remaining -= len(chunk)
        except (BrokenPipeError, ConnectionResetError):
            pass


def start_local_media_server(directory: str) -> tuple[http.server.ThreadingHTTPServer, str]:
    """Start a localhost-only HTTP server with byte-range seeking for `directory`."""
    abs_dir = os.path.abspath(directory)
    if not os.path.isdir(abs_dir):
        raise FileNotFoundError(f"Directory not found: {directory}")
    handler = functools.partial(RangeHTTPRequestHandler, directory=abs_dir)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    server.daemon_threads = True
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, f"http://127.0.0.1:{port}/"


def normalize_url(text: str) -> str:
    url = text.strip()
    if not url:
        return "about:blank"
    lower = url.lower()
    if lower.startswith(("http://", "https://", "about:", "data:")):
        return url
    if " " not in url and ("." in url or lower.startswith("localhost")):
        return "https://" + url
    return "https://duckduckgo.com/?q=" + urllib.parse.quote_plus(url)


def recv_exact(sock: socket.socket, n: int) -> bytes:
    buf = bytearray()
    while len(buf) < n:
        chunk = sock.recv(n - len(buf))
        if not chunk:
            raise ConnectionError("socket closed")
        buf.extend(chunk)
    return bytes(buf)


class SimpleWebSocket:
    """Minimal RFC-6455 client for localhost CDP connections (text frames)."""

    def __init__(self, url: str, timeout: float = 15.0) -> None:
        parsed = urllib.parse.urlparse(url)
        host = parsed.hostname or "127.0.0.1"
        port = parsed.port or 80
        path = parsed.path or "/"
        if parsed.query:
            path += "?" + parsed.query
        self.sock = socket.create_connection((host, port), timeout=timeout)
        self.sock.settimeout(timeout)
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        req = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {host}:{port}\r\n"
            f"Upgrade: websocket\r\n"
            f"Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            f"Sec-WebSocket-Version: 13\r\n\r\n"
        )
        self.sock.sendall(req.encode("ascii"))
        header = bytearray()
        while b"\r\n\r\n" not in header:
            chunk = self.sock.recv(1024)
            if not chunk:
                raise ConnectionError("CDP WebSocket handshake closed")
            header.extend(chunk)
        head_bytes, rest = bytes(header).split(b"\r\n\r\n", 1)
        head_text = head_bytes.decode("latin1")
        if " 101 " not in head_text.splitlines()[0]:
            raise RuntimeError(f"CDP WebSocket handshake failed: {head_text.splitlines()[0]}")
        expected = base64.b64encode(
            hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode("ascii")).digest()
        ).decode("ascii")
        if expected.lower() not in head_text.lower():
            raise RuntimeError("CDP WebSocket accept key mismatch")
        self._buf = bytearray(rest)
        self._lock = threading.Lock()

    def _read_bytes(self, n: int) -> bytes:
        while len(self._buf) < n:
            chunk = self.sock.recv(65536)
            if not chunk:
                raise ConnectionError("CDP WebSocket closed")
            self._buf.extend(chunk)
        out = bytes(self._buf[:n])
        del self._buf[:n]
        return out

    def send_text(self, text: str) -> None:
        payload = text.encode("utf-8")
        mask = os.urandom(4)
        frame = bytearray([0x81])
        length = len(payload)
        if length < 126:
            frame.append(0x80 | length)
        elif length < 65536:
            frame.append(0x80 | 126)
            frame.extend(struct.pack("!H", length))
        else:
            frame.append(0x80 | 127)
            frame.extend(struct.pack("!Q", length))
        frame.extend(mask)
        frame.extend(b ^ mask[i & 3] for i, b in enumerate(payload))
        with self._lock:
            self.sock.sendall(frame)

    def _send_pong(self, payload: bytes) -> None:
        mask = os.urandom(4)
        frame = bytearray([0x8A, 0x80 | len(payload)])
        frame.extend(mask)
        frame.extend(b ^ mask[i & 3] for i, b in enumerate(payload))
        with self._lock:
            self.sock.sendall(frame)

    def recv_text(self) -> str:
        fragments: list[bytes] = []
        while True:
            b0, b1 = self._read_bytes(2)
            fin = (b0 & 0x80) != 0
            op = b0 & 0x0F
            masked = (b1 & 0x80) != 0
            length = b1 & 0x7F
            if length == 126:
                length = struct.unpack("!H", self._read_bytes(2))[0]
            elif length == 127:
                length = struct.unpack("!Q", self._read_bytes(8))[0]
            mask = self._read_bytes(4) if masked else b""
            data = self._read_bytes(length) if length else b""
            if masked:
                data = bytes(b ^ mask[i & 3] for i, b in enumerate(data))
            if op == 8:
                raise ConnectionError("CDP WebSocket closed by server")
            if op == 9:
                self._send_pong(data[:125])
                continue
            if op == 10:
                continue
            if op in (0, 1, 2):
                fragments.append(data)
                if fin:
                    return b"".join(fragments).decode("utf-8", errors="replace")

    def close(self) -> None:
        try:
            self.sock.close()
        except OSError:
            pass


def build_browser_args(
    browser_path: str,
    width: int,
    height: int,
    debug_port: int,
    user_data: str,
    start_url: str,
    mute_audio: bool = False,
    disable_gpu: bool = False,
) -> list[str]:
    """Build Chromium command-line flags for headless CDP browsing."""
    args = [
        browser_path,
        "--headless=new",
        "--disable-dev-shm-usage",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-background-networking",
        "--disable-sync",
        "--disable-extensions",
        "--autoplay-policy=no-user-gesture-required",
    ]
    if disable_gpu:
        args.append("--disable-gpu")
    if mute_audio:
        args.append("--mute-audio")
    args.extend(
        [
            f"--window-size={width},{height}",
            f"--remote-debugging-port={debug_port}",
            f"--user-data-dir={user_data}",
            start_url,
        ]
    )
    return args


class CdpBrowser:
    """Controls a single headless Chromium page via CDP over WebSocket."""

    def __init__(
        self,
        browser_path: str,
        width: int,
        height: int,
        initial_url: str,
        mute_audio: bool = False,
        disable_gpu: bool = False,
    ) -> None:
        self.user_data = tempfile.mkdtemp(prefix="pil_local_browser_")
        self.proc: subprocess.Popen[bytes] | None = None
        self.ws: SimpleWebSocket | None = None
        self._lock = threading.Lock()
        self._next_id = 1
        self._closed = False

        # Pick an ephemeral localhost port for CDP.
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
            s.bind(("127.0.0.1", 0))
            debug_port = s.getsockname()[1]

        start_url = normalize_url(initial_url) if initial_url else "about:blank"
        args = build_browser_args(
            browser_path,
            width,
            height,
            debug_port,
            self.user_data,
            start_url,
            mute_audio=mute_audio,
            disable_gpu=disable_gpu,
        )
        self.proc = subprocess.Popen(
            args,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        try:
            ws_url = self._wait_for_page_ws(debug_port)
            self.ws = SimpleWebSocket(ws_url, timeout=15.0)
            self.call("Page.enable")
            self.call("Page.bringToFront")
            self.set_viewport(width, height)
        except Exception:
            self.close()
            raise

    def _wait_for_page_ws(self, port: int) -> str:
        deadline = time.monotonic() + 15.0
        list_url = f"http://127.0.0.1:{port}/json/list"
        while time.monotonic() < deadline:
            try:
                with urllib.request.urlopen(list_url, timeout=1.0) as resp:
                    tabs = json.loads(resp.read().decode("utf-8"))
                for tab in tabs:
                    url = str(tab.get("url", ""))
                    if (
                        tab.get("type") == "page"
                        and not url.startswith("chrome://")
                        and tab.get("webSocketDebuggerUrl")
                    ):
                        return str(tab["webSocketDebuggerUrl"])
            except Exception:
                pass
            time.sleep(0.15)
        raise TimeoutError("Timed out waiting for headless browser CDP endpoint")

    def call(self, method: str, params: dict[str, Any] | None = None) -> dict[str, Any]:
        with self._lock:
            if self._closed or self.ws is None:
                raise ConnectionError("CDP session closed")
            req_id = self._next_id
            self._next_id += 1
            msg = json.dumps({"id": req_id, "method": method, "params": params or {}})
            self.ws.send_text(msg)
            while True:
                raw = self.ws.recv_text()
                obj = json.loads(raw)
                if obj.get("id") == req_id:
                    if "error" in obj:
                        raise RuntimeError(f"CDP {method}: {obj['error']}")
                    return obj.get("result", {})

    def set_viewport(self, width: int, height: int) -> None:
        w = max(160, min(1600, int(width)))
        h = max(120, min(1200, int(height)))
        self.call(
            "Emulation.setDeviceMetricsOverride",
            {
                "width": w,
                "height": h,
                "deviceScaleFactor": 1,
                "mobile": False,
                "screenWidth": w,
                "screenHeight": h,
            },
        )

    def navigate(self, url: str) -> None:
        self.call("Page.navigate", {"url": normalize_url(url)})

    def history_step(self, delta: int) -> None:
        hist = self.call("Page.getNavigationHistory")
        idx = int(hist.get("currentIndex", 0)) + delta
        entries = hist.get("entries", [])
        if 0 <= idx < len(entries):
            self.call("Page.navigateToHistoryEntry", {"entryId": entries[idx]["id"]})

    def reload(self) -> None:
        self.call("Page.reload")

    def stop(self) -> None:
        self.call("Page.stopLoading")

    def get_meta(self) -> tuple[str, str]:
        url, title, _ = self.get_meta_and_video()
        return url, title

    def get_meta_and_video(self) -> tuple[str, str, tuple[int, int, int, int, bool] | None]:
        expr = (
            "(() => {"
            " let best = null, bestArea = 0;"
            " for (const v of document.querySelectorAll('video')) {"
            "  if (v.paused || v.ended || v.readyState < 2) continue;"
            "  const r = v.getBoundingClientRect();"
            "  if (r.width < 160 || r.height < 120) continue;"
            "  if (r.bottom <= 0 || r.right <= 0 || r.top >= window.innerHeight || r.left >= window.innerWidth) continue;"
            "  if (v.muted && (r.width < 400 || r.height < 225)) continue;"
            "  const a = r.width * r.height;"
            "  if (a > bestArea) {"
            "   bestArea = a;"
            "   best = [Math.round(r.left), Math.round(r.top), Math.round(r.width), Math.round(r.height), Boolean(v.muted)];"
            "  }"
            " }"
            " return JSON.stringify([location.href || '', document.title || '', best]);"
            "})()"
        )
        res = self.call("Runtime.evaluate", {"expression": expr, "returnByValue": True})
        val = res.get("result", {}).get("value")
        if isinstance(val, str):
            try:
                url, title, vrect = json.loads(val)
                if isinstance(vrect, list) and len(vrect) in (4, 5):
                    muted = bool(vrect[4]) if len(vrect) == 5 else False
                    rect: tuple[int, int, int, int, bool] | None = (
                        int(vrect[0]),
                        int(vrect[1]),
                        int(vrect[2]),
                        int(vrect[3]),
                        muted,
                    )
                else:
                    rect = None
                return str(url), str(title), rect
            except (ValueError, TypeError):
                pass
        return "", "", None

    def capture_video_i420(self, vx: int, vy: int, vw: int, vh: int, src_w: int, src_h: int) -> bytes:
        res = self.call(
            "Page.captureScreenshot",
            {
                "format": "jpeg",
                "quality": 90,
                "optimizeForSpeed": True,
                "fromSurface": True,
                "clip": {
                    "x": vx,
                    "y": vy,
                    "width": vw,
                    "height": vh,
                    "scale": max(0.05, src_w / max(1, vw)),
                },
            },
        )
        data = base64.b64decode(res["data"])
        img = Image.open(io.BytesIO(data))
        return image_to_i420(img, src_w, src_h)

    def mouse(self, kind: int, btn: int, x: int, y: int, delta: int) -> None:
        button_map = {1: "left", 2: "right", 3: "middle"}
        button = button_map.get(btn, "none")
        if kind == 0:
            self.call("Input.dispatchMouseEvent", {"type": "mouseMoved", "x": x, "y": y})
        elif kind == 1:
            self.call(
                "Input.dispatchMouseEvent",
                {"type": "mousePressed", "x": x, "y": y, "button": button, "clickCount": 1},
            )
        elif kind == 2:
            self.call(
                "Input.dispatchMouseEvent",
                {"type": "mouseReleased", "x": x, "y": y, "button": button, "clickCount": 1},
            )
        elif kind == 3:
            # Win32 wheel delta is positive for scroll up; CDP deltaY is negative for up.
            dy = -int(delta) if delta != 0 else 120
            self.call(
                "Input.dispatchMouseEvent",
                {"type": "mouseWheel", "x": x, "y": y, "deltaX": 0, "deltaY": dy},
            )

    def key(self, kind: int, vk: int, ch: int) -> None:
        if kind == 3 and 0x20 <= ch <= 0x7E:
            self.call("Input.dispatchKeyEvent", {"type": "char", "text": chr(ch)})
            return
        if kind not in (1, 2):
            return
        ev_type = "keyDown" if kind == 1 else "keyUp"
        if vk in VK_MAP:
            key_name, code_name = VK_MAP[vk]
            params: dict[str, Any] = {
                "type": ev_type,
                "key": key_name,
                "code": code_name,
                "windowsVirtualKeyCode": vk,
                "nativeVirtualKeyCode": vk,
            }
            if kind == 1 and vk == 0x0D:
                params["text"] = "\r"
            self.call("Input.dispatchKeyEvent", params)
        elif 0x30 <= vk <= 0x5A:
            c = chr(vk).lower()
            code_name = f"Digit{c}" if c.isdigit() else f"Key{c.upper()}"
            self.call(
                "Input.dispatchKeyEvent",
                {
                    "type": ev_type,
                    "key": c,
                    "code": code_name,
                    "windowsVirtualKeyCode": vk,
                    "nativeVirtualKeyCode": vk,
                },
            )

    def capture_bgr(self, width: int, height: int) -> bytes:
        res = self.call("Page.captureScreenshot", {"format": "png", "fromSurface": True})
        data = base64.b64decode(res["data"])
        img = Image.open(io.BytesIO(data)).convert("RGB")
        if img.size != (width, height):
            img = img.crop((0, 0, width, height))
        return img.tobytes("raw", "BGR")

    def close(self) -> None:
        with self._lock:
            if self._closed:
                return
            self._closed = True
            ws = self.ws
            self.ws = None
        if ws is not None:
            ws.close()
        if self.proc is not None:
            try:
                self.proc.terminate()
                self.proc.wait(timeout=3.0)
            except Exception:
                try:
                    self.proc.kill()
                    self.proc.wait(timeout=2.0)
                except Exception:
                    pass
            self.proc = None
        shutil.rmtree(self.user_data, ignore_errors=True)


def row_hashes(buf: bytes, width: int, height: int) -> list[int]:
    stride = width * 3
    # Exclude the rightmost 24 px so a moving scrollbar thumb does not
    # invalidate exact row matching during vertical scrolling.
    trim = min(24, width // 8) * 3
    return [hash(buf[y * stride : (y + 1) * stride - trim]) for y in range(height)]


def detect_vertical_scroll(
    prev_rows: list[int],
    curr_rows: list[int],
    height: int,
) -> int:
    """Return vertical shift `dy` (negative moves existing pixels up) or 0."""
    if height < 48 or len(prev_rows) != height or len(curr_rows) != height:
        return 0
    # Sample a few rows in the middle of the current viewport and look for a
    # consistent vertical displacement with high match ratio.
    index: dict[int, list[int]] = {}
    for y in range(height):
        h = prev_rows[y]
        bucket = index.get(h)
        if bucket is None:
            index[h] = [y]
        elif len(bucket) < 4:
            bucket.append(y)

    votes: dict[int, int] = {}
    step = max(1, height // 24)
    for y_cur in range(height // 6, (height * 5) // 6, step):
        h = curr_rows[y_cur]
        matches = index.get(h)
        if not matches:
            continue
        for y_prev in matches:
            dy = y_cur - y_prev
            if dy != 0 and abs(dy) < (height * 3) // 4:
                votes[dy] = votes.get(dy, 0) + 1
    if not votes:
        return 0
    best_dy, best_count = max(votes.items(), key=lambda kv: kv[1])
    if best_count < 4:
        return 0
    # Verify overlap ratio so random solid-color rows never trigger false scrolls.
    if best_dy < 0:
        overlap = height + best_dy
        matches = sum(1 for y in range(overlap) if curr_rows[y] == prev_rows[y - best_dy])
    else:
        overlap = height - best_dy
        matches = sum(1 for y in range(best_dy, height) if curr_rows[y] == prev_rows[y - best_dy])
    if overlap <= 0 or matches * 10 < overlap * 7:
        return 0
    return best_dy


def shift_buffer_vertical(buf: bytes, width: int, height: int, dy: int) -> bytes:
    stride = width * 3
    out = bytearray(len(buf))
    if dy < 0:
        shift = -dy
        if shift < height:
            out[: (height - shift) * stride] = buf[shift * stride :]
    elif dy > 0:
        if dy < height:
            out[dy * stride :] = buf[: (height - dy) * stride]
    return bytes(out)


def extract_tile(buf: bytes, stride: int, x: int, y: int, tw: int, th: int) -> bytes:
    row_bytes = tw * 3
    if tw * 3 == stride:
        start = y * stride
        return buf[start : start + th * stride]
    out = bytearray(th * row_bytes)
    x_off = x * 3
    for row in range(th):
        src = (y + row) * stride + x_off
        dst = row * row_bytes
        out[dst : dst + row_bytes] = buf[src : src + row_bytes]
    return bytes(out)


def send_packet(sock: socket.socket, send_lock: threading.Lock, op: int, payload: bytes = b"") -> None:
    hdr = struct.pack("<II", op, len(payload))
    with send_lock:
        sock.sendall(hdr + payload)


def is_uniform_tile(tile: bytes) -> tuple[int, int, int] | None:
    if len(tile) < 3:
        return None
    pixel = tile[:3]
    if pixel * (len(tile) // 3) == tile:
        return pixel[0], pixel[1], pixel[2]
    return None


def video_port() -> int:
    try:
        port = int(os.environ.get("DINE_VIDEO_PORT", "0"))
        return port if 0 < port <= 65535 else 0
    except ValueError:
        return 0


class DirectVideo:
    """One local connection per visible rectangle. Never queue stale captures."""

    sizes = ((640, 360), (960, 540), (1280, 720))

    def __init__(self, port: int, fps: float) -> None:
        self.port = port
        self.period = 1 / max(1.0, fps)
        self.sock: socket.socket | None = None
        self.rect: tuple[int, int, int, int] | None = None
        self.level = 2
        self.score = 0
        self.waiting = 0.0
        self.retry = False
        self.announced = False
        self.token = b""

    def close(self) -> None:
        if self.sock is not None:
            self.sock.close()
            self.sock = None
        self.rect = None
        self.announced = False

    def adapt(self, elapsed: float) -> None:
        # Three late frames lower the cap. Require sustained headroom to raise it.
        if elapsed > self.period:
            self.score = min(0, self.score) - 1
        elif elapsed < self.period * 0.75:
            self.score = max(0, self.score) + 1
        else:
            self.score = 0
        if self.score <= -3:
            self.level = max(0, self.level - 1)
            self.score = 0
        elif self.score >= 45:
            self.level = min(len(self.sizes) - 1, self.level + 1)
            self.score = 0

    def step(self, browser: CdpBrowser, rect: tuple[int, int, int, int]) -> bytes | None:
        """Return a guest preview, b'' for local delivery or None for Stage 3."""
        self.retry = False
        if not self.port:
            return None
        if self.rect != rect:
            self.close()
        try:
            if self.sock is None:
                self.sock = socket.create_connection(("127.0.0.1", self.port), timeout=0.15)
                self.sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                self.rect = rect
                self.token = b"DV01" + os.urandom(12)
                sw, sh = compute_overlay_src_size(*rect[2:], 160, 120)
                preview = browser.capture_video_i420(*rect, sw, sh)
                self.sock.sendall(self.token + bytes(4))
                self.waiting = time.monotonic()
                header = struct.pack(OVERLAY_HDR_FMT, *rect, sw, sh, OVERLAY_FMT_I420, 0)
                return header + preview[:-16] + self.token

            if self.waiting:
                if time.monotonic() - self.waiting > 2:
                    raise TimeoutError("overlay acknowledgement timed out")
                self.sock.setblocking(False)
                try:
                    if self.sock.recv(1) != b"+":
                        raise ConnectionError("overlay disconnected")
                except BlockingIOError:
                    # Poll again soon if capture used the whole frame budget.
                    # Waiting an extra frame here halves throughput near the cap.
                    self.retry = True
                    if time.monotonic() - self.waiting >= self.period:
                        self.adapt(self.period * 2)
                    return b""
                finally:
                    self.sock.settimeout(0.15)
                self.waiting = 0.0

            sw, sh = compute_overlay_src_size(*rect[2:], *self.sizes[self.level], max_bytes=0)
            if not self.announced:
                print(f"[browser] direct video active, source {sw}x{sh}", flush=True)
                self.announced = True
            start = time.monotonic()
            pixels = browser.capture_video_i420(*rect, sw, sh)
            self.sock.sendall(self.token + struct.pack("<HH", sw, sh) + pixels)
            self.waiting = time.monotonic()
            self.adapt(self.waiting - start)
            return b""
        except OSError as exc:
            print(f"[browser] direct video unavailable ({exc}), using guest uploads", flush=True)
            self.close()
            self.port = 0
            return None


def serve_client(
    conn: socket.socket,
    addr: tuple[str, int],
    browser_path: str,
    initial_url: str,
    max_fps: float,
    video_fps: float | None = None,
    mute_audio: bool = False,
    overlay_max_w: int = OVERLAY_MAX_W,
    overlay_max_h: int = OVERLAY_MAX_H,
    disable_gpu: bool = False,
) -> None:
    print(f"[browser] client connected from {addr[0]}:{addr[1]}", flush=True)
    conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    try:
        conn.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 262144)
    except OSError:
        pass
    send_lock = threading.Lock()
    state_lock = threading.Lock()
    stop_event = threading.Event()
    active_until = [time.monotonic() + 4.0]
    viewport = [800, 520]
    overlay_enabled = [False]
    hello_event = threading.Event()
    browser_holder: list[CdpBrowser | None] = [None]
    pending_resize: list[tuple[int, int] | None] = [None]
    force_full = [True]
    clear_overlay = [False]

    def bump_activity(seconds: float = 2.5, full: bool = False, clear_ov: bool = False) -> None:
        with state_lock:
            active_until[0] = max(active_until[0], time.monotonic() + seconds)
            if full:
                force_full[0] = True
            if clear_ov:
                clear_overlay[0] = True

    def reader() -> None:
        try:
            while not stop_event.is_set():
                op, length = struct.unpack("<II", recv_exact(conn, 8))
                if length > 64 * 1024:
                    raise ValueError(f"packet too large: {length}")
                payload = recv_exact(conn, length) if length else b""
                if op == OP_HELLO and length >= 8:
                    w, h, _bpp, flags = struct.unpack("<HHHH", payload[:8])
                    with state_lock:
                        viewport[0] = max(160, min(1600, w))
                        viewport[1] = max(120, min(1200, h))
                        overlay_enabled[0] = bool(flags & HELLO_FLAG_OVERLAY)
                    hello_event.set()
                    bump_activity(5.0, full=True)
                    continue
                browser = browser_holder[0]
                if browser is None:
                    continue
                if op == OP_RESIZE and length >= 4:
                    w, h = struct.unpack("<HH", payload[:4])
                    w = max(160, min(1600, w))
                    h = max(120, min(1200, h))
                    with state_lock:
                        pending_resize[0] = (w, h)
                    bump_activity(2.5)
                elif op == OP_NAV and length > 0:
                    url = payload.decode("utf-8", errors="replace").strip("\x00 ")
                    print(f"[browser] navigate -> {url}", flush=True)
                    browser.navigate(url)
                    bump_activity(5.0, full=True, clear_ov=True)
                elif op == OP_ACTION and length >= 1:
                    act = payload[0]
                    if act == 1:
                        browser.history_step(-1)
                    elif act == 2:
                        browser.history_step(1)
                    elif act == 3:
                        browser.reload()
                    elif act == 4:
                        browser.stop()
                    elif act == 5:
                        with state_lock:
                            w, h = viewport
                        step = min(240, max(120, h // 2))
                        browser.mouse(3, 0, w // 2, h // 2, step)
                    elif act == 6:
                        with state_lock:
                            w, h = viewport
                        step = min(240, max(120, h // 2))
                        browser.mouse(3, 0, w // 2, h // 2, -step)
                    bump_activity(3.5, full=True, clear_ov=True)
                elif op == OP_MOUSE and length >= 8:
                    kind, btn, x, y, delta = struct.unpack("<BBhhh", payload[:8])
                    browser.mouse(kind, btn, x, y, delta)
                    if kind == 3:
                        bump_activity(2.5, full=True, clear_ov=True)
                    elif kind != 0:
                        bump_activity(2.5, full=True)
                elif op == OP_KEY and length >= 5:
                    kind, vk, ch = struct.unpack("<BHH", payload[:5])
                    browser.key(kind, vk, ch)
                    bump_activity(2.5, full=True)
        except Exception as exc:
            if not stop_event.is_set():
                print(f"[browser] reader ended: {exc}", flush=True)
        finally:
            stop_event.set()
            hello_event.set()

    reader_thread = threading.Thread(target=reader, daemon=True)
    reader_thread.start()

    browser: CdpBrowser | None = None
    direct = DirectVideo(video_port(), 30.0 if video_fps is None else video_fps)
    try:
        if not hello_event.wait(timeout=10.0):
            print("[browser] client did not send HELLO in time", flush=True)
            return
        if stop_event.is_set():
            return  # A launcher readiness check closes without sending HELLO.
        with state_lock:
            w, h = viewport
        print(f"[browser] launching headless browser {w}x{h} -> {initial_url}", flush=True)
        send_packet(conn, send_lock, OP_META, b"\x03Starting host browser...")
        browser = CdpBrowser(
            browser_path, w, h, initial_url, mute_audio=mute_audio, disable_gpu=disable_gpu
        )
        browser_holder[0] = browser

        prev_buf: bytes | None = None
        prev_rows: list[int] = []
        last_url = ""
        last_title = ""
        last_meta_poll = 0.0
        last_full_capture = 0.0
        active_video: tuple[int, int, int, int] | None = None
        min_frame_dt = 1.0 / max(1.0, max_fps)
        min_video_dt = 1.0 / max(1.0, 18.0 if video_fps is None else video_fps)
        with state_lock:
            use_overlay = overlay_enabled[0]
        if use_overlay:
            print("[browser] client supports Dine Stage 3 YUV video overlay", flush=True)

        while not stop_event.is_set():
            t0 = time.monotonic()
            with state_lock:
                resize = pending_resize[0]
                if resize is not None:
                    pending_resize[0] = None
                    w, h = resize
                    viewport[0], viewport[1] = w, h
                want_full = force_full[0] or prev_buf is None
                force_full[0] = False
                do_clear = clear_overlay[0]
                clear_overlay[0] = False
            if do_clear and active_video is not None:
                direct.close()
                send_packet(conn, send_lock, OP_OVERLAY_CLEAR)
                active_video = None
                want_full = True
                last_meta_poll = 0.0
            if resize is not None:
                browser.set_viewport(w, h)
                prev_buf = None
                prev_rows = []
                want_full = True
                if active_video is not None:
                    direct.close()
                    send_packet(conn, send_lock, OP_OVERLAY_CLEAR)
                    active_video = None

            if use_overlay and active_video is not None and not want_full and (t0 - last_full_capture) < 2.0:
                try:
                    packet = direct.step(browser, active_video)
                    if packet is None:
                        sw, sh = compute_overlay_src_size(*active_video[2:], overlay_max_w, overlay_max_h)
                        hdr = struct.pack(OVERLAY_HDR_FMT, *active_video, sw, sh, OVERLAY_FMT_I420, 0)
                        packet = hdr + browser.capture_video_i420(*active_video, sw, sh)
                    if packet:
                        send_packet(conn, send_lock, OP_OVERLAY, packet)
                except Exception as exc:
                    if stop_event.is_set():
                        break
                    direct.close()
                    print(f"[browser] overlay capture warning: {exc}", flush=True)
            else:
                try:
                    curr_buf = browser.capture_bgr(w, h)
                except Exception as exc:
                    if stop_event.is_set():
                        break
                    print(f"[browser] capture warning: {exc}", flush=True)
                    time.sleep(0.2)
                    continue

                if len(curr_buf) != w * h * 3:
                    time.sleep(0.1)
                    continue

                last_full_capture = time.monotonic()
                curr_rows = row_hashes(curr_buf, w, h)
                dirty = False
                if prev_buf is not None and len(prev_buf) == len(curr_buf):
                    dy = detect_vertical_scroll(prev_rows, curr_rows, h)
                    if dy != 0:
                        send_packet(conn, send_lock, OP_SCROLL, struct.pack("<hH", dy, 0))
                        prev_buf = shift_buffer_vertical(prev_buf, w, h, dy)
                        dirty = True

                skip_rect = active_video if (use_overlay and prev_buf is not None) else None
                stride = w * 3
                tiles_sent = 0
                for ty in range(0, h, TILE_SIZE):
                    th = min(TILE_SIZE, h - ty)
                    for tx in range(0, w, TILE_SIZE):
                        tw = min(TILE_SIZE, w - tx)
                        if skip_rect is not None and tile_covered_by_rect(tx, ty, tw, th, skip_rect):
                            continue
                        curr_tile = extract_tile(curr_buf, stride, tx, ty, tw, th)
                        if prev_buf is not None:
                            prev_tile = extract_tile(prev_buf, stride, tx, ty, tw, th)
                            if curr_tile == prev_tile:
                                continue
                        solid = is_uniform_tile(curr_tile)
                        if solid is not None:
                            b, g, r = solid
                            send_packet(conn, send_lock, OP_FILL, struct.pack("<HHHHBBBB", tx, ty, tw, th, b, g, r, 0))
                        else:
                            hdr = struct.pack("<HHHH", tx, ty, tw, th)
                            send_packet(conn, send_lock, OP_TILE, hdr + curr_tile)
                        tiles_sent += 1
                        dirty = True

                if dirty:
                    send_packet(conn, send_lock, OP_COMMIT)
                    prev_buf = curr_buf
                    prev_rows = curr_rows
                    if tiles_sent > 0:
                        bump_activity(0.8)

            now = time.monotonic()
            if now - last_meta_poll >= (0.35 if use_overlay else 0.6):
                last_meta_poll = now
                try:
                    url, title, raw_video = browser.get_meta_and_video()
                    if url and url != last_url:
                        last_url = url
                        send_packet(conn, send_lock, OP_META, b"\x01" + url.encode("utf-8", errors="replace")[:512])
                    if title and title != last_title:
                        last_title = title
                        send_packet(conn, send_lock, OP_META, b"\x02" + encode_ansi_title(title, 200))
                    if use_overlay:
                        clamped = select_overlay_video(raw_video, w, h)
                        if clamped is None and active_video is not None:
                            send_packet(conn, send_lock, OP_OVERLAY_CLEAR)
                        if clamped != active_video:
                            direct.close()
                        active_video = clamped
                except Exception:
                    pass

            with state_lock:
                is_active = time.monotonic() < active_until[0]
            if use_overlay and active_video is not None:
                target_dt = direct.period if direct.sock is not None else min_video_dt
                if direct.sock is not None and direct.retry:
                    target_dt = min(target_dt, 0.006)
            else:
                target_dt = min_frame_dt if is_active else 0.5
            elapsed = time.monotonic() - t0
            sleep_s = target_dt - elapsed
            if sleep_s > 0:
                stop_event.wait(sleep_s)
    except Exception as exc:
        print(f"[browser] session error: {exc}", flush=True)
    finally:
        stop_event.set()
        direct.close()
        if browser is not None:
            browser.close()
        try:
            conn.close()
        except OSError:
            pass
        print(f"[browser] client disconnected from {addr[0]}:{addr[1]}", flush=True)


def main() -> int:
    parser = argparse.ArgumentParser(description="Host headless Chrome bridge for PIL local guest browser.")
    parser.add_argument("--bind", default="0.0.0.0", help="Listen address (default: 0.0.0.0)")
    parser.add_argument("--port", type=int, default=8765, help="Listen TCP port (default: 8765)")
    parser.add_argument(
        "--url",
        default=None,
        help="Initial URL to open (default: https://example.com, or the --serve-dir URL)",
    )
    parser.add_argument(
        "--serve-dir",
        default=None,
        help="Serve a local directory over 127.0.0.1 HTTP with byte-range seeking for local video files",
    )
    parser.add_argument("--chrome", default=None, help="Explicit path to Chrome/Edge executable")
    parser.add_argument("--fps", type=float, default=8.0, help="Maximum active capture rate (default: 8)")
    parser.add_argument("--video-fps", type=float, default=None, help="Maximum overlay FPS (default: 18 guest, 30 direct)")
    parser.add_argument(
        "--overlay-max-w",
        type=int,
        default=OVERLAY_MAX_W,
        help="Maximum video overlay width before guest scaling (default: 416)",
    )
    parser.add_argument(
        "--overlay-max-h",
        type=int,
        default=OVERLAY_MAX_H,
        help="Maximum video overlay height before guest scaling (default: 312)",
    )
    parser.add_argument("--mute-audio", action="store_true", help="Mute headless browser audio (unmuted by default)")
    parser.add_argument(
        "--disable-gpu",
        action="store_true",
        help="Disable Chromium GPU acceleration (software rendering fallback)",
    )
    args = parser.parse_args()

    if Image is None:
        raise RuntimeError("Pillow is required: pip install pillow")
    browser_path = find_browser(args.chrome)
    media_server: http.server.ThreadingHTTPServer | None = None
    initial_url = args.url or "https://example.com"
    if args.serve_dir:
        media_server, media_url = start_local_media_server(args.serve_dir)
        print(f"[browser] serving local files at {media_url}", flush=True)
        if not args.url:
            initial_url = media_url
    server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    server.bind((args.bind, args.port))
    server.listen(4)
    print(f"[browser] using: {browser_path}", flush=True)
    print(f"[browser] listening on {args.bind}:{args.port}", flush=True)
    local_ips = local_ipv4_addresses()
    allowed_peers = {"127.0.0.1", *local_ips}
    for ip in local_ips:
        print(f"[browser] guest launch command: PILBROW.EXE {ip}:{args.port}", flush=True)
    try:
        while True:
            conn, addr = server.accept()
            # PIL's NAT opens the connection on this host. Other LAN clients
            # must not be able to drive a browser on the user's machine.
            if addr[0] not in allowed_peers:
                conn.close()
                continue
            t = threading.Thread(
                target=serve_client,
                args=(
                    conn,
                    addr,
                    browser_path,
                    initial_url,
                    args.fps,
                    args.video_fps,
                    args.mute_audio,
                    args.overlay_max_w,
                    args.overlay_max_h,
                    args.disable_gpu,
                ),
                daemon=True,
            )
            t.start()
    except KeyboardInterrupt:
        print("\n[browser] stopping.", flush=True)
    finally:
        server.close()
        if media_server is not None:
            media_server.shutdown()
            media_server.server_close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
