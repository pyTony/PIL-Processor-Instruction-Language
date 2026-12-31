# Moving guest services to Dine incrementally

## 1. Discover the interface (implemented)

Keep a booted OS in charge of its processes, drivers and user interface.
Guest additions may ask which operations Dine can perform. The default
path remains ordinary guest execution. Discovery alone enables no service,
adds no device to Device Manager and changes no save-state fields.

Use the existing synthetic VGA function (vendor FFFE, device 5049).
Check PCI status bit 4, follow the capability list from config offset 34h
and find vendor capability 09h with signature DINE. Bound traversal to 48
aligned entries within 40h..FCh and check the payload fits. The first
implementation uses offset 40h. The discovery header is read-only. Fields are little-endian.

| Relative offset | Bytes | Meaning |
|---|---:|---|
| 00h | 1 | Vendor capability ID 09h |
| 01h | 1 | Next capability pointer; zero terminates the list |
| 02h | 1 | Length including header, 64 for ABI 1.3 |
| 03h | 1 | Reserved, zero |
| 04h | 4 | ASCII DINE |
| 08h | 4 | Major in high word, minor in low word (e.g. 00010003h for 1.3, 00010004h for 1.4) |
| 0Ch | 4 | Features: bit 0 display queries, bit 1 indexed fill, bit 2 multi-bpp fill (8/16/32), bit 3 `COPY_RECT`, bit 4 MMIO aperture, bit 5 YUV overlay (ABI 1.4) |
| 3Ch | 4 | Read-only physical base of the 4 KiB MMIO 2D command aperture (`E1000000h`, ABI 1.3) |

A guest must ignore unknown feature bits. An absent, truncated or
incompatible interface leaves guest drivers in control. No guest pointers,
DMA, new ports, IRQs, file access or clipboard access are involved.
The VGA location is a discovery anchor for the prototype. If another
graphics adapter replaces it, design independent discovery before switching.

## 2. Measure display work (implemented)

Use the [console monitor and CSV graph](../DOS_CONSOLE.md#save-and-graph-a-performance-run)
for Windows or X11. Record idle desktop, scrolling and dragging at fixed
guest resolution, CPU speed and host window size. Compare the same activity
over equal intervals. Check frame submissions, unchanged skips, RGB bytes, conversion/submission
costs, presenter counts/time and dirty rows when reported. Input bursts are
timed until the next submission; these are instrumentation metrics, not
physical display latency or proof of guest causality.
The CSV reports interval means and maxima, so individual-event percentiles
would require additional instrumentation.

## 3. Display query protocol (implemented)

After confirming ABI major 1, minor at least 1, feature bit 0 and length at least 48, write one
aligned dword to the request register. A write opts into one synchronous
query. No display state or guest memory is modified by the request.

| Relative offset | Dword contents |
|---|---|
| 10h | Request, nonzero 16-bit ID in bits 31..16, protocol 01h in bits 15..8, query opcode 01h in bits 7..0. Reads return zero. |
| 14h | Echoed ID in high word. Low word 0 means no reply, 1 active VBE, 2 no VBE, 3 invalid ID, protocol or opcode. |
| 18h | Mode in low word, bits per pixel in bits 23..16 and linear flag in bit 24. Without VBE only the VGA mode is supplied. |
| 1Ch | Width in low word and height in high word, in pixels |
| 20h | Bytes per scanline |
| 24h | Visible origin X in low word and Y in high word |
| 28h, 2Ch | Low and high halves of the VGA mode-set counter |

Serialize access to this single mailbox. Match the ID and status before
using a result. Partial writes and writes to reply fields are ignored.
An invalid request replaces the previous reply and clears the payload.
Reset and state restore invalidate the reply. Repeat the query after
either event or a display change. The counter tracks mode sets only.
Changes to pitch or display start can occur independently.

## 4. Submit a solid rectangle (implemented)

For ABI major 1, minor at least 2, require both feature bits and at least
60 bytes. Keep the mailbox serialized across the entire sequence. Query
the layout and require status 1 and an 8-bit indexed VBE mode. With PCI
memory decoding enabled, write three aligned dwords relative to the
capability. These argument registers read as zero.

| Offset | Low word | High word |
|---|---|---|
| 30h | X relative to visible origin | Y relative to visible origin |
| 34h | Width in pixels | Height in pixels |
| 38h | Palette index 0–255 | Zero |

Submit `(query_id << 16) | 0x0102` at 10h. Read 14h and match the query ID.
Status 4 means the host filled the rectangle in canonical SVGA memory and
marked the display changed. Status 3 means no pixels changed and the guest
can draw in software. Never retry blindly after an ambiguous reply.
The host checks the current layout and mode counter against the query,
requires a nonempty rectangle entirely inside the visible area and checks
the pitch and backing store before writing. There is no clipping or DMA.

Every request consumes the staged arguments. Query again before each fill.
Reset and state restore discard pending arguments and replies. Saved VRAM
retains completed pixels. The host uses CPU row fills. Existing OS drivers
continue their usual drawing until a guest explicitly uses this protocol.

## 5. Multi-bpp fills, screen copies and MMIO aperture (ABI 1.3, implemented)

ABI 1.3 extends `FILL_RECT` (PCI opcode `0102h`) to 8-bpp `Indexed8`, 16-bpp
`Rgb565` and 32-bpp `Xrgb8888`, adds overlap-safe screen-to-screen `COPY_RECT`
(PCI opcode `0103h` with `30h` = destination X/Y, `34h` = width/height, `38h` =
source X/Y), and exposes a transient 4 KiB MMIO command aperture at
`E1000000h` (read-only at capability offset `3Ch`, PCI config `7Ch`).

Aligned 32-bit little-endian MMIO registers (active while PCI memory decoding
is enabled and an SVGA mode is configured):

| Offset | Access | Contents |
|---|---|---|
| `00h` | RO | Magic `DINE` (`454E4944h`) |
| `04h` | RO | ABI version (e.g. `00010003h` for ABI 1.3, `00010004h` for ABI 1.4) |
| `08h` | RO | Feature bits (`0000001Fh` for 1.3, `0000003Fh` for 1.4) |
| `0Ch` | RO | Last status (`0` idle, `1` completed, `2` rejected) |
| `10h` | RO | Mode (lo16), bpp (23..16), linear (bit 24), active (bit 25) |
| `14h` | RO | Width (lo16), height (hi16) |
| `18h` | RO | Bytes per scanline |
| `1Ch` | RO | Visible origin X (lo16), Y (hi16) |
| `20h`, `24h` | RO | VGA mode-set counter (low and high dwords) |
| `30h` | RW | `dst_xy`: destination X (lo16), Y (hi16) |
| `34h` | RW | `wh`: width (lo16), height (hi16) |
| `38h` | RW | `src_xy`: source X (lo16), Y (hi16) |
| `3Ch` | RW | `color`: 8/16/32-bpp pixel value |
| `40h` | WO | Doorbell (`1` = `FILL_RECT`, `2` = `COPY_RECT`, `3` = `SET_OVERLAY`, `4` = `CLEAR_OVERLAY`); consumes staged args |
| `44h` | RW | `OV_SRC_OFF` (byte offset of YUV frame inside SVGA VRAM) |
| `48h` | RW | `OV_SRC_WH` (`(src_h << 16) \| src_w`, even width; planar formats also require even height) |
| `4Ch` | RW | `OV_DST_XY` (`(dst_y << 16) \| dst_x`, visible screen coords) |
| `50h` | RW | `OV_DST_WH` (`(dst_h << 16) \| dst_w`, non-zero) |
| `54h` | RW | `OV_FORMAT` (`1` = `I420`, `2` = `YV12`, `3` = `YUY2`) |

Dine ABI **1.4** (`0x0001_0004`, feature mask `0x3F`) adds bit 5 (`0x20`) for
the hardware-composited YUV video overlay described in the
[GPU display plan](GPU_DISPLAY_PLAN.md). `OP_SET_OVERLAY` validates active mode,
destination bounds within visible width/height, format tag, and VRAM source
bounds before latching the transient overlay slot. `OP_CLEAR_OVERLAY` removes
it immediately and bumps the display generation counter.

No extra PCI BARs or save-state fields are added; transient registers and any
active overlay slot clear on reset and state restore while saved VRAM retains
completed pixels.

### Verify with a disposable boot image

The dev checkout includes both probe binaries. From the project root
in PowerShell, test without attaching an installed disk.

```powershell
cargo build --release --locked
.\target\release\pil.exe --boot-probe .\images\probe.img --steps 5000
```

On Termux, Linux or Windows, run `cargo probe` from the dev checkout
root for a compact build and test in one command.

To regenerate both binaries with GNU x86 binutils, run
`sh programs/dine/build.sh`. Only intermediate objects go to `target/dine`.
Run `cargo test --locked -p pil-bios --lib` for PCI regression coverage.

The boot probe selects VBE 101h, checks the query, fills a 2×2 square
and reads both rows and adjacent guard pixels through bank zero. It returns
to text mode and prints `DINE 1.2 - VBE fill OK` on success. A budget stop
is normal because the boot sector idles after printing. Older ABIs report
`Unsupported`. No hard disk is required.

The same source builds `programs/dine/DINE.COM` for DOS booted on a 386+
with PCI BIOS. Run it at a real-mode prompt. Standalone DOS sessions or
Windows DOS boxes can hide the PCI BIOS. The boot image is the reference
test. The Rust suite also checks CF8h/CFCh, subword reads, write protection
and reset. The guest probe uses PCI BIOS INT 1Ah. DINE.COM leaves the
current mode alone and reports whether a VBE mode is active.

## Guest integration and follow-up

The original Win95/98 [DINE.DRV](../../programs/win95/dine_drv/README.md)
and [PIL Browser](../../programs/local_browser/README.md) exercise the
Dine 2D and video APIs. Use the feature query rather than assuming an
ABI from the build date. Validate eligible calls and their fallback in
disposable guest images; compare identical workloads with the services
on and off. ReactOS and Linux can use separate adapters against the same
protocol; their integration is not established by the Win95 results.

- **Share the backend with application mode.** Route compatible GDI
   operations from standalone PE applications to the same primitives.
   Keep HWNDs, callback dispatch and message ownership within one runtime.
   Only move a group of APIs together once shared state and fallback
   semantics have tests. GPU backing can follow measured demand.

For the staged OS-agnostic OpenGL presenter, custom Windows 95 `DINE.DRV`,
YUV video playback and 3D acceleration roadmap, see the
[GPU display plan](GPU_DISPLAY_PLAN.md).
