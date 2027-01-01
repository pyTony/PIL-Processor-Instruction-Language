# PIL and Dine: modular structure and current boundaries

PIL already has a useful separation between guest instruction semantics and
the host running them. The i386 descriptions in `isa/i386/` feed the Rust
execution machinery; the interpreter and the offline generated-Rust backend
do not need the host CPU to be an i386. They depend on Rust's supported target
and the surrounding host facilities. The generated backend is currently an
offline proof for fixed images, not a general DOS JIT. Host-specific oracle and
platform integration are separate concerns; portability to every Rust target
or identical support for every backend is not implied.

The root package builds the `pil` executable and the `dine` library.
Direct DOS sessions use host-implemented DOS services. A booted PC executes
the guest kernel on the shared machine. Direct Linux and Win32 application
loading uses a separate [user-mode boundary](../NATIVE_APPLICATIONS.md).

| Responsibility | Current code |
| --- | --- |
| Session state, COM/MZ loading, the execution loop | `src/dos.rs` (`Loaded` = `pc::Machine<dos::Dos>`) |
| The machine (crate `pil-pc`, module `pc`): `pc::Machine<F>` (CPU, RAM, devices, disks, history) and the `Firmware` trait | `crates/pil-pc/src/lib.rs` |
| PC devices: PIC, PIT, CMOS/RTC, speaker, 8042, UART, Sound Blaster, VGA registers, diskette and AT disk controllers, disk images | `crates/pil-pc/src/` |
| BIOS (crate `pil-bios`, module `bios`): INT 08h/09h/10h/11h/12h/13h/14h/15h/16h/18h/19h/1Ah/1Ch, ROM fonts and parameter tables, vector entries, booting a disk sector (`Machine<Bios>`) | `crates/pil-bios/src/` |
| Dine's DOS: INT 21h/2Fh dispatch, CON/ANSI character I/O, files and LFN, memory blocks, EXEC, XMS, INT 33h driver, NLS, Ctrl-Break | `src/dos/` |
| Host front ends: session protocol, boot probe and folder disk, console window and terminal, setup screen, configuration, audio, media catalog | `src/host/` |
| CPU core (crate `pil-cpu`): PIL parser, interpreter and emitter, decoder, memory and paging, segments, privilege and tasks, 80387, decode cache, precompiled forms, run-time blocks | `crates/pil-cpu/src/`, `isa/i386/` |
| ISA-independent parser, verifier, interpreter and Rust emitter | `crates/pil-ir/src/` |
| Z80 CPU, bus, CP/M and console using `pil-ir` | `crates/pil-z80/src/` |
| ELF32 and PE32 loading, native application formats and dispatch | `src/linux_elf.rs`, `src/win32_pe.rs`, `src/native_application.rs` |

## Integration boundaries

The shared Rust machine replaced the [Tiny386 adapter proposal](../history/plans/tiny386-adapter.md).
`pil-pc` depends on `pil-cpu`. The BIOS crate uses both. The machine calls
the `Firmware` trait for firmware-specific behavior. Dine still coordinates
execution, device events and BIOS dispatch in `src/dos.rs`. The standalone
BIOS implements the same trait for booted machines. See [PC devices](PC_DEVICES.md).

The x86 implementation retains its own PIL parser and execution machinery.
The Z80 implementation exercises the separate ISA-independent core.
[CP/M support](../Z80_CPM.md) does not imply a Z80 `PILIMG02` loader.

The [workspace manifest](../../Cargo.toml) enables `dine-library` and
`development` by default. Runtime exports omit the development harness.
Native terminal, Win32 and optional X11 frontends work without Python.
The [console guide](../DOS_CONSOLE.md) also covers the optional Tk frontend.

## Future hybrid OS boundary

The [hybrid OS and shared storage plan](HYBRID_OS_PLAN.md) describes a persistent
Dine instance hosting the original guest OS and both translated and interpreted
code. Guest memory, CPU context, kernel services and storage remain authoritative;
standalone native launchers do not yet attach to a running booted machine.
