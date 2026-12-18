# PIL / Dine 0.51.0-alpha.1 feature matrix

This runtime is a bounded DOS compatibility environment and CPU-language proof,
not a complete PC emulator or DOS kernel. Supported subsets retain explicit
faults/stops for behavior outside their implemented scope.

| Area | Current runtime |
|---|---|
| Rust execution | Shared interpreter and program-independent precompiled instruction forms with fallback/verification infrastructure; no per-program CPU/DOS library builds |
| CPU language | Typed PIL effects, register/flag/memory operations, precise validation and Rust emission |
| x86 | Broad 16/32-bit instruction support; real/protected/V86, segmentation, paging, interrupt and task subsets; not universal ISA or OS compatibility |
| x87 | Optional 80387 subset selected with `--fpu 80387`; unsupported operations stop explicitly |
| DOS import | Bounded COM and MZ loading, relocations, PSP and executable windows |
| DOS services | Shared console, file/drive, memory, process/EXEC and compatibility service subsets |
| Storage | Configurable host-folder/image/memory drives, FAT16 and bounded ZIP stored/deflate containers; third-party images/programs are user inputs |
| BIOS/device model | Shared video/keyboard, timer/PIT/PIC, serial, RTC and related implemented services; not a full hardware machine |
| Text/ANSI | Authoritative DOS video-memory text screen and optional ANSI.SYS-style CON driver |
| Rust terminal | CP437 BIOS keys, shared screen renderer, configured startup; no Python needed |
| Redirected I/O | Bounded UTF-8 line input to CP437 keys, explicit EOF errors, escaped DOS transcript; no direct-VRAM/BIOS drawing capture |
| Windows presentation | Native text/graphics window and terminal-mode graphics window; existing CGA/EGA/VGA scanout reused |
| Mouse | Optional DOS driver and native-window mouse events; no terminal mouse capture in this route |
| Graphics limits | Custom font/palette/blink fidelity varies by frontend; no new sound or complete hardware timing claim |
| Dine library | Program-independent C ABI taking any supported guest at runtime; shared Rust I/O adapter |
| Configuration | Same `pildos.conf` startup, drives, country and Rust-console options; Rust `--pildos` editor preserves comments, ordering and line endings |
| Optional Python | Legacy Tk debugger/console and COM1/TCP routing, helpers and development tools; not required by Rust DOS execution |
| Debugging/checks | Built-in text debugger, diagnostic/probe commands, backend comparisons and original regression fixtures on dev |
| Platforms | Windows native window; other hosts terminal console. Build for the target host; cross-platform completeness is not assumed |

See [Rust DOS console](DOS_CONSOLE.md), [configuration](DOS_CONFIG.md),
[release notes](RELEASE_NOTES.md) and [debugger](DEBUGGER.md) for details.

## Windows 95 OSR2 MS-DOS Prompt (18 December 2026)

| Scenario | Local result |
|---|---|
| Windowed MS-DOS Prompt | `echo test` printed `test`, `ver` reported 4.00.1111 and `exit` returned to the desktop |
| Full-screen DOS session | Untested in this run |

## Windows 95 OSR2 milestone (15 December 2026)

User-verified on the local Windows host: Windows 95 OSR2 installation completed,
Normal Mode reached the desktop with instruction history disabled, Calculator
returned 2 for 1+1, Notepad accepted typing, and shutdown reached the
safe-to-turn-off screen. These are manual observations, not automated CI
coverage or a general Windows compatibility guarantee.

Known limitations: VGA cursor trails and bitmap corruption, defective boot-logo
display, and warm restart and file persistence not yet verified. The full
486DX platform milestone remains open. This is an alpha development milestone,
not a published runtime release. Proprietary installation media, disk images
and private diagnostic logs are not included.
