# Recently completed on dev

[Current TODO](TODO.md) · [Merge history](https://github.com/pyTony/PIL-Processor-Instruction-Language/commits/dev/) · [Earlier development log](docs/development/STATUS.md)

These changes are in the development branch. The runtime on main ships separately.

## 31 December 2026

- [#642](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/642) — Ignore small muted preview videos, refresh the page on navigation/scroll and serve local video files with byte-range requests.
- [#643](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/643) — Launcher snapshot recovery actions for failing disks, shared folders and CD-ROM attachments, with explicit snapshot removal.
- [#644](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/644) — Fixed build warnings that broke CI.

## 30 December 2026

- [#635](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/635) and [#637](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/637) — Asynchronous display presenter mailbox, recycled buffers, presentation/dirty metrics and 4 KiB VRAM dirty-page tracking.
- [#632](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/632), [#633](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/633) and [#634](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/634) — Dine ABI 1.4 MMIO video-overlay commands, DINE.DRV escape interface, PIL Browser YUV pipeline and reserved off-screen overlay storage.
- [#639](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/639), [#640](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/640) and [#641](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/641) — Browser audio defaults, overlay color/sharpness improvements and reduced video transport/copy overhead.
- [#636](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/636) and [#638](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/638) — Refresh changed shared folders, discard stale snapshot overlays, permit removable-media swaps on resume and sort snapshots by saved time.
- [#630](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/630) and [#631](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/631) — Fixed Win32 AltGr release filtering and browser window-title encoding.

## 29 December 2026

- [#611](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/611) — Linux/X11 GLX presenter with software fallback.
- [#612](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/612), [#613](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/613), [#617](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/617), [#628](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/628) and [#629](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/629) — Original Windows 95 DINE.DRV with multi-bpp fill/copy MMIO, documented live boot at 1024×768 and dynamic mode/depth switching.
- [#614](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/614) — GPU YUV overlay compositing with software fallback.
- [#620](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/620), [#626](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/626) and [#627](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/627) — PnP BIOS 1.0A and more consistent real-mode/VM86 firmware and APM services; [#607](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/607) and [#610](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/610) add VM86 clock and memory queries.
- [#615](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/615) and [#616](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/616) — Open-bus behavior for absent memory and unassigned dword I/O probes.
- [#622](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/622) and [#624](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/624) — Always-present hot-swappable ATAPI CD-ROM on disk/CD-equipped booted PCs and persistent `--cow-persist` disk overlay journals.
- [#621](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/621), [#625](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/625) and [#618](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/618) — Snapshot sibling-path resolution, offline NIC resume, launcher disk-write modes and thumbnails, and launcher directory organization.
- [#608](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/608) and [#623](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/623) — Per-tile launcher settings, guest/browser bridge utilities and an interactive development timeline.

## 28 December 2026

- [#593](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/593), [#596](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/596), [#597](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/597), [#598](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/598) and [#599](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/599) — Dine Display native Android viewer (without X11), Windows viewer mode, scaling and input fixes.
- [#586](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/586), [#587](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/587), [#590](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/590) and [#592](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/592) — Bootable Dine guest discovery, VBE layout query and indexed rectangle-fill verification.
- [#600](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/600), [#601](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/601) and [#603](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/603) — GPU display plan, native-format VBE scanout and shared OpenGL/WGL presenter.
- [#602](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/602), [#604](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/604) and [#606](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/606) — PIL Launcher, read-only/COW sparse VMDK support and prompt to save a booted-machine snapshot on close.
- [#585](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/585) — IDE IRQ acknowledgements and RTL8139 timer handling, concurrent IRQ regression coverage and FreeDOS diagnostics; guest CD/DHCP retests remain necessary.
- [#591](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/591) — Lightweight CLI and Dine probe Cargo commands.
- [#605](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/605) — Recorded manual Windows 95 Python 2.0 Lispy Fibonacci benchmark baseline.

## 27 December 2026

- [#579](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/579) — Save and resume booted machines with validated disk attachments.
- [#581](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/581) — Shared host preferences, booted guest menus and AltGr handling.
- [#580](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/580) — Standalone ISA NE2000 model.
- [#576](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/576) — Added a Windows 95 shortcut, explicit mouse enable/disable flags and bootable hard disk detection.
- [#574](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/574) — User-mode NAT forwards external ICMP echo requests so guests can ping outside the virtual network.
- [#573](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/573) — ACPI now reports the PCI root bridge windows for legacy IDE and PCI device resources.
- [#572](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/572) — The CPU runs blocks from a flat instruction array, caches more address translations and adjusts polling frequency to device activity.

## 26 December 2026

- [#564](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/564) — Fixed COM1 IRQ4 interrupt storm and duplicate mouse delivery; the PR reports a successful installed ReactOS desktop and cursor movement.
- [#552](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/552) — Shared native application loader/runtime for DOS, Linux ELF32 and Win32 PE32.
- [#571](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/571) — Larger decode and block caches retain entries across address-space switches. The display skips pixel conversion when the frame is unchanged.
- [#570](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/570) — The i686 profile gained x87 conditional moves and comparisons that set integer flags.
- [#569](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/569) — Added memory-mapped RTL8139 registers, PIIX3 IDE configuration registers, console key pacing and hard disk shortcuts.
- [#568](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/568) and [#566](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/566) — Implemented RTC alarm handling and BIOS calls to set and cancel alarms.
- [#567](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/567) and [#562](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/562) — Added the [Markdown viewer](programs/mdview/README.md) for DOS and Windows 95, then added formatted text through RichEdit on Windows 95.
- [#565](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/565) — Added 32-bit ATA data transfers and fixed window handling while the CPU is halted.
