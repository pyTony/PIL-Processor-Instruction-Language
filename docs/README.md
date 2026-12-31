# PIL documentation overview

[Current TODO](../TODO.md) · [Recently completed](../RECENT.md)

- **Run PIL** — [Quick start](../README.md#quick-start), [guest environments](GUEST_ENVIRONMENTS.md), [Markdown viewer](../programs/mdview/README.md)
- **Write and debug programs** — [Language](LANGUAGE.md), [debugger](DEBUGGER.md), [examples](#executable-examples-and-implementation)
- **Develop PIL** — [Plans and verification](#development-plans-and-verification), [PC devices](development/PC_DEVICES.md), [Dine guest services](development/DINE_GUEST_SERVICES.md), [CI](development/CI.md)
- **Look up past work** — [Milestones](history/MILESTONES.md), [previous roadmap](history/plans/ROADMAP_0_40.md), [archives](#history-sources-and-handoff)

Start here to find the language specification, executable examples, user guides
and development plans. The complete documentation lives on the
[dev branch](https://github.com/pyTony/PIL-Processor-Instruction-Language/tree/dev).
The [main branch](https://github.com/pyTony/PIL-Processor-Instruction-Language/tree/main) is a separate
runtime delivery and contains a smaller set of user documentation.

## Current guides and plans

- [Active roadmap](../TODO.md), [PC validation](development/PC_VALIDATION.md)
  and [cross-OS native targets](development/CROSS_OS_NATIVE_TARGETS_PLAN.md)
- [Machine architecture](development/DINE_ARCHITECTURE.md), [block compiler](development/BLOCK_COMPILER.md)
  and [prepared native applications](NATIVE_APPLICATIONS.md)
- [Booting a PC](BOOT.md), [PC devices](development/PC_DEVICES.md), [Dine guest services](development/DINE_GUEST_SERVICES.md),
  [GPU display plan](development/GPU_DISPLAY_PLAN.md), [PCI audio](PCI_AUDIO.md) and [RTL8139 diagnostics](RTL8139_TRACE.md)
- [Archived plans and their replacements](history/plans/README.md)

For DOS startup, drive mounts and command-line overrides, see
[DOS environment configuration](DOS_CONFIG.md).

For the opt-in `--mouse` DOS INT 33h driver, native and optional Tk frontend
input, limitations, and regression checks, see
[DOS mouse support](DOS_MOUSE.md).

To run a DOS session in the `pil` process, with its own keyboard and
screen (the host terminal, Win32 or X11) and no Python, see
[DOS console in Rust](DOS_CONSOLE.md).

PIL and Dine are **program-independent libraries**, used the same way for
every program. The per-program builds (shadow engines, standalone
translation) were removed on 13 November 2026;
the shared implementation is described in
[Block compiler](development/BLOCK_COMPILER.md). Their old documents are in
[history/precompiled](history/precompiled/).
[Dine executables](DINE_EXECUTABLES.md) are small launchers that carry one
guest program and load the shared dine library.

## Development version and scope

The version for a checkout is defined in [`Cargo.toml`](../Cargo.toml).
PIL and Dine run DOS COM/MZ executables
through a shared Rust DOS/BIOS runtime. PIL also boots PC images, runs
supported i386 ELF32 and PE32 applications directly, and includes a Z80
and CP/M workspace crate. See the [usage guide](../delivery/source/USAGE.md)
and [development status](development/STATUS.md) for scope and limitations.

## What PIL does

PIL describes an instruction as typed bit-vector calculations and explicit
register, flag, memory and control-flow effects. The prototype validates these
statements, interprets them, or emits Rust source for offline compilation.
Both backends share the instruction descriptions. The binary decoder supplies
operands and context; devices and the surrounding PC platform are separate.

## Start with these

| Your question | Read this |
|---|---|
| What syntax and behavior are implemented? | [PIL language reference](LANGUAGE.md) — current grammar, types, bindings, flags, memory, retirement and execution APIs |
| What does actual PIL look like? | [Executable instruction descriptions](../isa/i386/) — the `.pil` files embedded by the runtime |
| How do I build and run the project? | [Project README](../README.md) and [debugger guide](DEBUGGER.md) |
| Where do my own DOS programs go (drive D:)? | [Drive D: guide](DRIVE_D.md) |
| Where can I download software for a new installation? | [Software downloads](SOFTWARE_DOWNLOADS.md) — DOS, CP/M, KolibriOS, ReactOS and historical DOS; shared folders and existing CP/M disks |
| How do I run the Z80 canary and CP/M 2.2 tests on another machine? | [Z80 canary and CP/M 2.2 testing](Z80_CPM.md) — standalone `pil-ir`/`pil-z80` tests, fresh disk setup, `ZEXDOC`/`ZEXALL`, and Z180 status |
| Which x86 instructions and emulator features work? | [Delivery feature matrix](history/archive/delivery_source/FEATURE_MATRIX.md) and the instruction-profile sections of the [debugger guide](DEBUGGER.md) |
| What is the larger design? | [Original language design proposal](history/plans/processor_instruction_language_v01.md) — architectural goals and proposed syntax, including features not implemented |

The language reference describes the x86 parser. The original proposal and
delivery feature matrix are historical snapshots.

## Executable examples and implementation

| Source | What to inspect |
|---|---|
| [ADD](../isa/i386/add.pil) | Widened arithmetic and explicit flag calculations |
| [ADC](../isa/i386/adc.pil) | Reading incoming carry |
| [XCHG](../isa/i386/xchg.pil), [memory XCHG](../isa/i386/xchg_ram.pil) | Register snapshots and transactional RAM/register exchange |
| [LAHF](../isa/i386/lahf.pil), [SAHF](../isa/i386/sahf.pil) | Packing status flags into AH and partial flag writes |
| [CMC](../isa/i386/cmc.pil) | Concrete carry input and a defined flag write |
| [SHL](../isa/i386/shl.pil) | Explicit count masking and conditional flag effects |
| [LES](../isa/i386/les.pil) | Full pointer reads and joint GPR/ES effects |
| [Memory ADD](../isa/i386/add_ram.pil) | Load, calculate and stage a store |
| [Conditions](../isa/i386/conditions.pil), [SETcc](../isa/i386/setcc.pil), [Jcc](../isa/i386/jcc.pil) | Composed predicates, conditional results and branches |
| [Parser, interpreter and Rust emitter](../crates/pil-cpu/src/lib.rs) | Implemented token validation and both execution paths |
| [Binary decoder](../crates/pil-cpu/src/guest.rs) | Encodings, operands and decoded instruction context |
| [Address/segment support](../crates/pil-cpu/src/address.rs), [RAM](../crates/pil-cpu/src/memory.rs), [flow context](../crates/pil-cpu/src/flow.rs) | Shared access checks, memory model and error/context types |
| [Compiled backend verifier](../src/native.rs), [unit tests](../tests/unit/), [verification tools](../tools/) | Full-state comparisons and independent checks |

## Using and delivering the emulator

| Document | Purpose |
|---|---|
| [FAT12, FAT16 and ZIP containers](CONTAINERS.md) | Open FreeDOS images, expand packages, list/extract files and feed the DOS probe |
| [DOS COM/EXE probe](DOS_PROBE.md) | Import DOS executables, run original hello examples and rank first instruction/service blockers |
| [Block compiler](development/BLOCK_COMPILER.md) | Shared execution, guard checks and application boundaries |
| [Debugger guide](DEBUGGER.md) | Launchers, commands, demos, memory inspection, serial, comparisons and supported instruction forms |
| [Feature matrix](history/archive/delivery_source/FEATURE_MATRIX.md) | Supported, partial and planned delivery features (archived) |
| [Release notes](history/archive/delivery_source/RELEASE_NOTES.md) | User-facing changes by delivered version (archived) |
| [Guest environments](GUEST_ENVIRONMENTS.md) | Extracting portable Tiny Linux and Win95 target-side environments |
| [Cross-OS native targets plan](development/CROSS_OS_NATIVE_TARGETS_PLAN.md) | Dynamic ELF32, Win32 and Termux packaging |
| [Native package guide](../delivery/README.md) | Running packaged binaries and their launchers |
| [Runtime-source README](../delivery/source/README.md) | Documentation prepared for the exported source delivery |
| [GitHub and delivery workflow](GITHUB.md) | dev/main separation, runtime exports and contribution procedures |

## Development plans and verification

| Document | Purpose |
|---|---|
| [Active TODO](../TODO.md) | Current work and release goals |
| [Development status](development/STATUS.md) | Recent work log, verification evidence, and continuation notes (newest first) |
| [Dine architecture](development/DINE_ARCHITECTURE.md) | `pil-cpu`, `pil-pc`, `pil-bios`, and DOS boundaries |
| [PC validation](development/PC_VALIDATION.md) | Linux and Windows boot, device and display checks |
| [Graphics compatibility](development/GRAPHICS_COMPATIBILITY.md) | DOS and Windows driver tests |
| [Dine guest services](development/DINE_GUEST_SERVICES.md) | PCI discovery, display queries and indexed solid fills (ABI 1.0–1.2) |
| [GPU display plan](development/GPU_DISPLAY_PLAN.md) | OS-agnostic OpenGL 2D, Win95 `DINE.DRV`, video playback and 3D roadmap |
| [RTC integration](development/RTC_INTEGRATION.md) | Alarm matching, interrupt delivery and polling |
| [Block compiler](development/BLOCK_COMPILER.md) | Precompiled forms, run-time blocks, compact/common builds, and native app boundaries |
| [PC devices](development/PC_DEVICES.md) | VGA/VBE 2.0 SVGA, PIT channel 0, and Sound Blaster 2.0 device profiles |
| [Debugging and profiling](development/DEBUGGING_AND_PROFILING.md) | Runtime debugger, `PIL_DOS_HISTORY`, host profiling, and `--ignore-unassigned-out` |
| [External test suites](development/EXTERNAL_TEST_SUITES.md) | `SingleStepTests/80386`, `test386.asm`, and DOSBox-X comparison summary |
| [Host CPU oracle](development/HOST_CPU_ORACLE.md) | Native x86-64 hardware comparisons, flag policies, and planned v2 trampoline |
| [Modular CI](development/CI.md) | Affected-path CI routing and check jobs |
| [DOS games](development/DOS_GAMES.md) | Bounded DOS game compatibility notes (exported to `docs/DOS_GAMES.md`) |

## History, sources and handoff

| Document | Purpose |
|---|---|
| [Archived plans](history/plans/README.md) | Original proposals and replacement documents |
| [Archived status log](history/STATUS_2026-10_to_2026-11-21.md) | Older `STATUS.md` entries from October through 21 November 2026 |
| [Archived development docs](history/development/) | Completed phase notes, dated investigations, FreeDOS/benchmark reports, and early plans (e.g. `ISA_COMPLETION_PLAN.md`, `ISA_BACKLOG.json`, `X86_64_VERIFICATION_PLAN.md`, `FREEDOS_PROBE_RESULTS.md`, `IDE_PLAN.md`, `IO_SERVICE_AND_DEBUGGER_DESIGN.md`) |
| [Archived precompiled docs](history/precompiled/) | Removed per-program compiler docs and design references (`NATIVE_DOS_ARCHITECTURE.md`, `COMPILER_REUSE.md`, `BLOCK_EXECUTION_UPGRADE.md`) |
| [Changelog](history/archive/CHANGELOG.md) | Development changes by version |
| [Revision history](history/archive/REVISION_HISTORY.md) | Detailed changes, verification evidence and user-reported results |
| [Machine-readable revision history](history/archive/revision_history.json) | Structured releases, checks and measurements |
| [References and credits](REFERENCES_AND_CREDITS.md) | Manuals, attribution, third-party material and licensing findings |
| [Source checksums](SHA256SUMS) | Generated integrity manifest; regenerate/check it for the checked-out tree using `python tools/update_sha256sums.py` / `--check`. |
| [Historical v0.4 README](history/v04_README.md) | Archived milestone snapshot; not the current reference |
| [Repository guidance](../AGENTS.md) and [continuation guide](../CLAUDE.md) | Stable working rules and pointers to active status |
| [AGENTS handoff archive](history/archive/AGENTS_HANDOFF.md) and [Claude handoff archive](history/archive/CLAUDE_HANDOFF.md) | Historical continuation snapshots; not current instructions |

Use the current language reference and executable sources for exact behavior.
Consult release-specific evidence for what was tested: a passing backend
comparison does not by itself establish full 386 or operating-system compatibility.
