# PIL Local Guest Browser

A minimal prototype for browsing modern HTTPS/JavaScript websites from inside
a Windows 95 guest by rendering pages in headless Chrome/Edge on the host and
streaming dirty 64x64 top-down 24-bit BGR tiles plus vertical scroll hints over
TCP.

## How it works

- **Host (`host_browser.py`)**: Launches headless Chrome/Edge via the DevTools
  Protocol (stdlib WebSocket client — only Pillow is required), captures the
  viewport, detects vertical scrolling via row hashes, and emits `SCROLL`,
  solid-color `FILL`, changed 64x64 `TILE`, `COMMIT`, and `META` (URL/title)
  packets.
- **Guest (`pilbrow.pas` -> `PILBROW.EXE`)**: Freestanding Win32 GUI client
  compiled with Free Pascal (`fpc -O2 -Cn` + `ld --subsystem windows:4.0`, zero
  FPC RTL) importing only baseline Windows 95 APIs (`kernel32.dll`,
  `user32.dll`, `gdi32.dll`, `wsock32.dll`). Renders directly into a top-down
  24-bit DIBSection with zero decompression or color conversion on the guest
  CPU.

## Build the Windows 95 client

Requires 32-bit Free Pascal (`fpc.exe` and `ld.exe` on `PATH` or in `FPC_BIN`):

```powershell
.\programs\local_browser\build_win32.ps1 -OutDir drive95\BROWSER
```

## Run

In PIL Launcher choose **Windows 95 → Settings…**. Enable **Networking**
on the Hardware tab, then **Start browser proxy** under Browser proxy.
Set the start URL and port (default 8765) and choose **Start**. The launcher
waits for the server before booting. The proxy uses Pillow and Chrome or
Edge. It stays open until you close its console. The bundled
`PILBROW.EXE` can be copied into the guest's shared folder.

The server accepts connections from this computer's IPv4 addresses,
including PIL's host-side NAT. It has no client authentication. Use it
only with trusted guests. For a manual start, follow the steps below.

1. On the **host**:

   ```powershell
   python programs\local_browser\host_browser.py --port 8765 --url https://example.com
   ```

   It prints the host LAN IPv4 address(es) and the guest command line.

2. Inside **Windows 95** (booted with `--net` or `net=true`):

   ```bat
   D:\BROWSER\PILBROW.EXE <host-lan-ip>:8765
   ```

   You can also put `<host-lan-ip>:8765` on the first line of
   `D:\BROWSER\PILBROW.CFG` to connect automatically, or type `@<host-lan-ip>:8765`
   in the URL bar to switch hosts.

## Protocol summary

All frames use a little-endian 8-byte header (`uint32 opcode`, `uint32 length`):

| Direction | Opcode | Name | Payload |
| --- | --- | --- | --- |
| Client -> Host | 1 | `HELLO` | `u16 w, u16 h, u16 bpp, u16 flags` (bit 0 = Stage 3 YUV overlay supported) |
| Client -> Host | 2 | `RESIZE` | `u16 w, u16 h` |
| Client -> Host | 3 | `NAV` | UTF-8 URL or search query |
| Client -> Host | 4 | `ACTION` | `u8` (1=Back, 2=Forward, 3=Reload, 4=Stop, 5=ScrollUp, 6=ScrollDown) |
| Client -> Host | 5 | `MOUSE` | `u8 kind, u8 btn, i16 x, i16 y, i16 delta` |
| Client -> Host | 6 | `KEY` | `u8 kind, u16 vk, u16 ch` |
| Host -> Client | 10 | `SCROLL` | `i16 dy, u16 reserved` |
| Host -> Client | 11 | `TILE` | `u16 x, u16 y, u16 w, u16 h` + top-down 24-bit BGR pixels |
| Host -> Client | 12 | `FILL` | `u16 x, u16 y, u16 w, u16 h, u8 b, u8 g, u8 r, u8 pad` |
| Host -> Client | 13 | `COMMIT` | empty (invalidate and blit frame) |
| Host -> Client | 14 | `META` | `u8 kind` (1=URL, 2=Title, 3=Status) + UTF-8/CP1252 text |
| Host -> Client | 15 | `OVERLAY` | `u16 dst_x, dst_y, dst_w, dst_h, src_w, src_h, u8 fmt, u8 rsv` + raw `I420` bytes |
| Host -> Client | 16 | `OVERLAY_CLEAR` | empty (clears active Stage 3 video overlay) |

When running on `DINE.DRV` with Dine ABI 1.4 (`features & 0x20`), `PILBROW.EXE`
sets `HELLO` flag bit 0 and uploads playing `<video>` frames straight into the
host-composited YUV overlay via `ExtEscape` selectors `0x5049..=0x504C`. Adjust
the active video rate on the host with `--video-fps` (default `18`) and the
overlay source resolution cap with `--overlay-max-w` / `--overlay-max-h`
(default `416x312`, bounded to `PILBROW.EXE`'s 256 KiB overlay buffer). Small
muted hover-previews in video feeds are ignored so scrolling stays responsive,
and scrolling or navigating clears any active overlay immediately. Headless
browser audio plays on the host by default; pass `--mute-audio` to silence it.
GPU acceleration is enabled by default for smoother playback; pass
`--disable-gpu` to fall back to software rendering. To play local video files
(`.mp4`, `.webm`, etc.) with seeking and host audio, pass `--serve-dir <folder>`
to host that directory on `127.0.0.1` HTTP with byte-range (`206`) support.

Note: PIL's user-mode NAT intentionally blocks guest connections to `10.0.2.x`,
so the guest connects to the host's LAN IPv4 address (zero changes to PIL).
