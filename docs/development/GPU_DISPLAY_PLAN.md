# OS-agnostic GPU display plan (2D, video and 3D)

This plan describes the staged transition from CPU framebuffer conversion
and software blitting to a shared, OS-agnostic GPU pipeline backed
by [Dine guest services](DINE_GUEST_SERVICES.md). Each stage is independently
testable and keeps the existing software path as an automatic fallback.

## Implementation status — 31 December 2026

The stage descriptions below preserve the original design intent; use this
status table and [current TODO](../../TODO.md) for the remaining work. Merged
implementation and reported verification are not an end-to-end performance
or compatibility guarantee.

| Stage | Implemented on dev | Validation / remaining work |
| --- | --- | --- |
| 1A/1B — Native surfaces and presenter | [#601](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/601), [#603](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/603), [#611](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/611); WGL/GLX, native indexed/RGB565/BGRX surfaces, software fallback | Compare identical Windows and Linux/Termux:X11 workloads and check fallback, scaling and frame contents. |
| 1 follow-up — Off-thread present and dirty tracking | [#635](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/635), [#637](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/637); nonblocking mailbox, recycled surface buffers, presenter timing and 4 KiB dirty-page tracking | Measure CPU copy/submit time, present time, dropped frames, dirty spans, input latency and audio continuity. |
| 2 — Guest DINE.DRV / Dine 2D | [#612](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/612), [#613](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/613), [#617](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/617), [#629](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/629); ABI 1.3 multi-bpp rectangle operations and original display driver, PR-reported mode/depth verification | Recheck actual guest driver operation, acceleration vs pass-through, window drags/scrolling, drawing correctness, software rollback and performance. |
| 3 — GPU video overlay | [#614](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/614), [#632](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/632), [#633](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/633), [#634](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/634); ABI 1.4 I420/YV12/YUY2 overlays, browser integration and reserved overlay VRAM | Compare playback quality/rate, CPU/network overhead, mode switches, overlay removal and GDI/software fallback. General guest media-player/DirectDraw support is not established by PIL Browser. |
| 4 — 3D | Design stage | Define the neutral bounded command stream and validate it before implementing guest/host integration. |

The CPU thread still copies dirty guest bytes where needed; legacy/unsupported
pixel formats may require software conversion. Do not equate merged OpenGL
support or a live screenshot with measured acceleration across every guest.

## Goals and design rules

- **No extra emulation-side conversions.** Keep `SvgaVram` in the guest's
  native pixel format instead of allocating a `Vec<u32>` and converting pixels
  on the emulation thread. Avoid modeling large legacy vendor register state
  machines for 2D or video when a direct Dine primitive is simpler and faster.
- **OS-agnostic host and guest boundaries.** Use OpenGL on the host (thin WGL
  on Windows, GLX on Linux/X11, no new Rust crates) instead of coupling core
  presentation to DirectX. Keep Dine 2D, video and 3D protocols neutral to the
  guest OS so Windows 95, DOS, Linux and ReactOS share the same host backend.
- **Program independence.** PIL and Dine remain program-independent libraries.
  No driver hook, shader or optimization may special-case a guest application.
- **Measured progress.** Compare every stage against the previous baseline on
  identical disposable (`--cow`) workloads using the
  [console monitor and CSV graph](../DOS_CONSOLE.md#save-and-graph-a-performance-run).

## Stage 1 — Native-format scanout and OpenGL 2D presenter

Eliminates CPU format conversion in `desktop_vbe_frame` (`src/dos.rs`) and
software `StretchDIBits` scaling (`src/dine_window.rs`) for every existing VBE
guest, without modifying guest disk images.

- Track dirty rectangles/bounds in `SvgaVram` (`crates/pil-cpu/src/svga_vram.rs`).
- Add a shared OpenGL presenter module (`src/dine_gl.rs`) with thin platform
  context setup in `src/dine_window.rs` (WGL) and `src/dine_x11.rs` (GLX).
- Upload raw guest surfaces directly via `glTexSubImage2D` using a generic
  `SurfaceFormat`:
  - `Xrgb8888` → `GL_BGRA` (no CPU byte swap)
  - `Rgb565` → `GL_RGB565` (no CPU unpacking)
  - `Indexed8` → 1-byte `GL_R8` texture plus a 256-color palette texture,
    resolved in the fragment shader (4× less upload bandwidth)
- Keep GDI/X11 software scanout as automatic fallback when OpenGL is
  unavailable, and keep raw RGB export for BMP capture and Dine Display.

## Stage 2 — Baseline custom Win95 `DINE.DRV` and Dine 2D

Provides a zero-regression custom guest driver before accelerating operations.
See [Dine guest services](DINE_GUEST_SERVICES.md) for the ABI 1.0–1.2 protocol
already implemented and [graphics compatibility](GRAPHICS_COMPATIBILITY.md) for
mode and VRAM policy.

- **2a. Pass-through baseline:** Build a minimal, original 16-bit NE display
  driver (`DINE.DRV` + `DINE.INF`) over the VBE linear framebuffer that
  forwards GDI entry points to Windows 95's built-in `DIBENG.DLL`. Verify no
  performance loss, full 2D GDI compatibility and clean `--cow` rollback.
- **2b. Hook Dine 1.2 fills:** Route eligible indexed solid fills (`PATCOPY`,
  `BLACKNESS`, `WHITENESS`) to the implemented Dine 1.2 `FILL_RECT` operation,
  falling back immediately to `DIBENG` for unsupported calls.
- **2c. Extend Dine 2D (1.3+):** Add 16/32-bpp `FILL_RECT`, screen-to-screen
  `COPY_RECT` (`SRCCOPY` for window drags and scrolling), and an MMIO command
  submission window or ring to avoid repeated PCI `CF8h`/`CFCh` traps.

## Stage 3 — Video playback (browsers and media players)

Reuses the Stage 1 OpenGL presenter to eliminate CPU YUV→RGB conversion and
software scaling for decoded video inside guest browsers and media players.

- Extend `SurfaceFormat` with GPU YUV→RGB shaders: planar `I420`/`YV12`
  (`Y`, `U`, `V` as `GL_R8` textures) and packed `YUY2`.
- Support an optional GPU-composited, scaled video overlay rectangle placed
  over the desktop texture.
- Expose an OS-agnostic Dine video-surface submission primitive (and optional
  DirectDraw YUV overlay hook in `DINE.DRV` later) so decoded frames upload
  directly with zero CPU color conversion or scaling.

## Stage 4 — 3D acceleration in the shared OpenGL context

3D is where GPU acceleration is most visible. Because Stage 1 already owns an
OS-agnostic host OpenGL context and Stage 2 provides a custom guest driver, 3D
renders straight onto the host GPU with no CPU framebuffer readback and no
DirectX lock-in.

- **Primary OS-agnostic path:** Guest OpenGL forwarding (for example, a Win95
  OpenGL ICD advertised by `DINE.DRV` via `ExtEscape(OPENGL_GETINFO)`, or a
  Linux guest adapter) over a bounded Dine 3D command stream into the shared
  OpenGL context.
- **Optional retro path:** A standalone Voodoo 1 (`SST-1`) PCI device for
  legacy Glide games, sharing the same host OpenGL context and independent of
  `DINE.DRV`.

## Verification and rollback

- Keep the software GDI/X11 presenter selectable and exercised in tests.
- Unit-test dirty-region tracking, surface bounds, palette/YUV shader inputs
  and every Dine command validation rule before hooking a guest driver.
- Keep guest driver experiments on disposable `--cow` overlays until idle,
  scrolling, window-drag and video/3D workloads are verified with CSV logs and
  screenshots against the software baseline.

## ReactOS and Tiny Core desktop performance

Use stock VBE first. Compare identical guest snapshots and display modes on
both builds. Time a cold and warm application launch separately, from input
to first usable window. Then repeat scroll, drag and idle intervals. Record
host disk time, guest instructions, frame submissions, dirty rows and input
delay. Check pixels after each operation. Keep history and profiling settings
identical. An installed HDD exercises ATA reads. LiveCD reads through ATAPI
need separate measurements. The framebuffer optimizations apply to forward
REP MOVS into the linear aperture, including shadow framebuffer uploads.
Measure changed as well as identical frames to capture comparison cost.

Use the [console performance CSV](../DOS_CONSOLE.md) with dispatch history off.
Compare bulk LFB screen copies and fills against uploads, skipped uploads
and readbacks for the same drag. Check PS/2 IRQ12 and COM1 IRQ4 delivery
alongside input delay and dirty rows. Zero bulk traffic during visible redraw
is a reason to investigate scalar drawing or fallback paths. Verify pixels
and cursor behavior before interpreting higher transfer rates as a speedup.

### ReactOS accelerated driver proposal

The Win9x DINE.DRV is a 16-bit DIBENG minidriver. ReactOS needs a separate
NT display driver and video miniport integration. Start from the interfaces
illustrated by upstream [framebuf](https://github.com/reactos/reactos/tree/master/win32ss/drivers/displays/framebuf)
and [VBEMP](https://github.com/reactos/reactos/tree/master/win32ss/drivers/miniport/vbe)
for the selected ReactOS release. Keep a working stock VBE boot option.

1. Establish framebuffer-only mode setup and teardown first. Have the
   miniport validate the PCI identity, assigned resources, ABI and capabilities
   before exposing bounded Dine operations. Avoid hardcoded host addresses.
2. Hook DrvCopyBits and DrvBitBlt on the primary surface. Start with
   unclipped same-format screen copies and solid fills. Validate pitch,
   bounds, overlap, cursor exclusion and completion before returning success.
   Delegate unsupported operations to EngCopyBits or EngBitBlt. Verify that
   CPU reads see completed writes and that mode changes invalidate old mappings.
3. Test fallback with the device disabled and compare accelerated pixels
   against software rendering before measuring guest UI latency. Tiny Core
   Xvesa can use the shared linear framebuffer improvements independently.

### ReactOS framebuffer experiment

The [i386 source kit](../../programs/reactos/README.md) stages a 32-bit
DrvBitBlt hook for stock VBEMP using forward REP operations. Validate this
baseline in a disposable ReactOS build before adding the PCI/MMIO path.
The miniport resource checks and direct hardware commands remain pending.
