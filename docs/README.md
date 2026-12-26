# PIL documentation overview

Start here to find the language specification, executable examples, user guides
and development plans. The complete documentation lives on the
[dev branch](https://github.com/pyTony/PIL-Processor-Instruction-Language/tree/dev).
The [main branch](https://github.com/pyTony/PIL-Processor-Instruction-Language/tree/main) is a separate
runtime delivery and contains a smaller set of user documentation.

For DOS startup, drive mounts and command-line overrides, see
[DOS environment configuration](DOS_CONFIG.md).

For the experimental `--mouse` DOS INT 33h polling driver, Tk pointer
mapping, limitations, and regression checks, see
[DOS mouse support](DOS_MOUSE.md).

To run a DOS session in the `pil` process, with its own keyboard and
screen (the host terminal, or a window on Windows) and no Python, see
[DOS console in Rust](DOS_CONSOLE.md).

PIL and Dine are **program-independent libraries**, used the same way for
every program. The per-program builds (shadow engines, standalone
translation) were removed on 13 November 2026;
what was kept for a later in-engine block compiler is described in
[Block compiler](development/BLOCK_COMPILER.md). Their old documents are in
[history/precompiled](history/precompiled/).
[Dine executables](DINE_EXECUTABLES.md) are small launchers that carry one
guest program and load the shared dine library.

## Current development version: 0.51.0-alpha.1

The `dev` branch reports version **0.51.0-alpha.1** in
[`Cargo.toml`](../Cargo.toml). PIL and Dine run DOS COM/MZ executables
through a shared Rust DOS/BIOS runtime with console and graphics, mounted
drives, and selected PC-compatible devices. The emulator remains a
bounded compatibility environment, not a complete PC or DOS kernel.
For commands and current limits see the [project README](../README.md),
[Rust DOS console](DOS_CONSOLE.md), [DOS configuration](DOS_CONFIG.md),
and [delivery feature matrix](history/archive/delivery_source/FEATURE_MATRIX.md).
The `dev` tree and exported `main` runtime remain separate.

## Historical development increments

The entries below record earlier milestones, not the current project status.

### 0.34.0-alpha.1

AH02 character capture, AX3700 switch query and real-mode LES are implemented;
Windows/Linux CI40624671136 passed328 tests and199 backend cases. Reports now identify version and step budget.
See [current status](development/STATUS.md) and the
[feature matrix](history/archive/delivery_source/FEATURE_MATRIX.md) for contracts and limits.

## Previous delivery: 0.33.0-alpha.1

[PR38](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/38) adds DOS AH25/35 vector
services and ordinary-RAM memory XCHG86/87, including explicit memory LOCK.
[Windows/Linux CI40621030314](https://github.com/pyTony/PIL-Processor-Instruction-Language/actions/runs/40621030314)
passed319 Rust tests,185 full-state cases (7,224,306 trace bytes), standalone
build/package checks and full Mandelbrot comparisons. No new full FreeDOS-image,
ARM or legacy hardware run is claimed. Details: [current status](development/STATUS.md),
[DOS service contracts](DOS_PROBE.md), [feature matrix](history/archive/delivery_source/FEATURE_MATRIX.md).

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
| What is the larger design? | [Original language design proposal](design/processor_instruction_language_v01.md) — architectural goals and proposed syntax, including features not implemented |

The **language reference** defines what the current parser accepts. The
**design proposal** describes a broader future system. The **feature matrix**
describes the delivered emulator subset. These documents answer different
questions; proposed syntax and plans are not implementation claims.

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
| [FAT16 and ZIP containers](CONTAINERS.md) | Open FreeDOS images,expand packages,list/extract files and feed the DOS probe |
| [DOS COM/EXE probe](DOS_PROBE.md) | Import DOS executables, run original hello examples and rank first instruction/service blockers |
| [Block compiler](development/BLOCK_COMPILER.md) | What was kept of the precompilers, the full blocks design status and the integration route |
| [Debugger guide](DEBUGGER.md) | Launchers, commands, demos, memory inspection, serial, comparisons and supported instruction forms |
| [Feature matrix](history/archive/delivery_source/FEATURE_MATRIX.md) | Supported, partial and planned delivery features (archived) |
| [Release notes](history/archive/delivery_source/RELEASE_NOTES.md) | User-facing changes by delivered version (archived) |
| [Guest environments](GUEST_ENVIRONMENTS.md) | Extracting portable Tiny Linux and Win95 target-side environments |
| [Cross-OS native targets plan](development/CROSS_OS_NATIVE_TARGETS_PLAN.md) | Roadmap for dynamic ELF32, Win32, Win16, Termux, and standalone Android |
| [Native package guide](../delivery/README.md) | Running packaged binaries and their launchers |
| [Runtime-source README](../delivery/source/README.md) | Documentation prepared for the exported source delivery |
| [GitHub and delivery workflow](GITHUB.md) | dev/main separation, runtime exports and contribution procedures |

## Development plans and verification

| Document | Purpose |
|---|---|
| [Active TODO](../TODO.md) | `0.40`/`0.90`/`1.00` milestones, staged branches, and post-486 roadmap |
| [Development status](development/STATUS.md) | Recent work log, verification evidence, and continuation notes (newest first) |
| [Dine architecture](development/DINE_ARCHITECTURE.md) | `pil-cpu`, `pil-pc`, `pil-bios`, and DOS boundaries |
| [486DX, SVGA, and Windows plan](development/486DX_SVGA_WINDOWS_PLAN.md) | 486DX CPU profile, SVGA graphics, and protected-mode Windows roadmap |
| [Linux boot plan](development/LINUX_BOOT_PLAN.md) | PC machine layer, MCC Interim Linux, and Microcore / Tiny Core targets |
| [OS compatibility targets](development/OS_COMPATIBILITY_TARGETS.md) | Later Windows editions and machine requirements; not current boot support |
| [Block compiler](development/BLOCK_COMPILER.md) | Precompiled forms, run-time blocks, compact/common builds, and native app boundaries |
| [PC devices](development/PC_DEVICES.md) | VGA/VBE 2.0 SVGA, PIT channel 0, and Sound Blaster 2.0 device profiles |
| [Debugging and profiling](development/DEBUGGING_AND_PROFILING.md) | Runtime debugger, `PIL_DOS_HISTORY`, host profiling, and `--ignore-unassigned-out` |
| [External test suites](development/EXTERNAL_TEST_SUITES.md) | `SingleStepTests/80386`, `test386.asm`, and DOSBox-X comparison summary |
| [Host CPU oracle](development/HOST_CPU_ORACLE.md) | Native x86-64 hardware comparisons, flag policies, and planned v2 trampoline |
| [Modular CI](development/CI.md) | Affected-path CI routing and check jobs |
| [DOS games](development/DOS_GAMES.md) | Bounded DOS game compatibility notes (exported to `docs/DOS_GAMES.md`) |
| [Roadmap](history/archive/ROADMAP.md) | Runtime delivery policy and historical planning notes |
| [Tiny386 adapter plan](platform/tiny386-adapter.md) | Proposed device/platform boundary and reuse considerations |

## History, sources and handoff

| Document | Purpose |
|---|---|
| [Archived status log](history/STATUS_2026-10_to_2026-11-21.md) | Older `STATUS.md` entries from October through 21 November 2026 |
| [Archived development docs](history/development/) | Completed phase notes, dated investigations, FreeDOS/benchmark reports, and early plans (e.g. `ISA_COMPLETION_PLAN.md`, `ISA_BACKLOG.json`, `X86_64_VERIFICATION_PLAN.md`, `FREEDOS_PROBE_RESULTS.md`, `IDE_PLAN.md`, `IO_SERVICE_AND_DEBUGGER_DESIGN.md`) |
| [Archived precompiled docs](history/precompiled/) | Removed per-program compiler docs and design references (`NATIVE_DOS_ARCHITECTURE.md`, `COMPILER_REUSE.md`, `BLOCK_EXECUTION_UPGRADE.md`) |
| [Changelog](history/archive/CHANGELOG.md) | Development changes by version |
| [Revision history](history/archive/REVISION_HISTORY.md) | Detailed changes, verification evidence and user-reported results |
| [Machine-readable revision history](history/archive/revision_history.json) | Structured releases, checks and measurements |
| [References and credits](REFERENCES_AND_CREDITS.md) | Manuals, attribution, third-party material and licensing findings |
| [Source checksums](SHA256SUMS) | Integrity manifest for tracked project sources and documentation |
| [Historical v0.4 README](history/v04_README.md) | Archived milestone snapshot; not the current reference |
| [Continuation handoff](../CLAUDE.md) | Working notes for resuming development; older entries retain their historical context |

Use the current language reference and executable sources for exact behavior.
Consult release-specific evidence for what was tested: a passing backend
comparison does not by itself establish full 386 or operating-system compatibility.

## Windows 95 OSR2 MS-DOS Prompt (18 December 2026)

The [platform plan](development/486DX_SVGA_WINDOWS_PLAN.md) records the
windowed command prompt test. See [PC devices](development/PC_DEVICES.md)
for the BIOS interrupt and VGA implementation.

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
