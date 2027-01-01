# Debugging and profiling

The diagnostic switches `--profile`, `--stop-log` and `--ignore-unassigned-out` require the
`development` feature, enabled by default on dev and omitted from runtime exports.

Runtime diagnostics, host profiling, and port-compatibility flags across PIL
and Dine sessions.

## Runtime debugger (`--pildos` / host window)

Available from the host **Diagnostics** menu (Shift+Enter or F10 depending on
frontend) for COM, EXE, and self-unpacking programs using runtime CS:IP rather
than static file offsets:

- **Pause / resume guest execution** (`Ctrl+Shift+F12` on Windows): stops
  execution between bounded slices without altering CPU/DOS state while keeping
  the host window responsive.
- **Dispatch history (256-entry ring):** records the last 256 dispatched
  instructions (`CS:IP`, bytes, registers, flags). **Save live guest snapshot**
  appends JSON to `PILdos-snapshots.jsonl` with the last 16 dispatches and VGA
  register state. Disabling the ring restores uninstrumented native blocks.
- **Text video-memory write watch:** watches `B0000h–BFFFFh` (MDA/CGA/VGA text
  pages) in a 2,048-event ring (`physical addr`, `prev`, `new`, runtime
  `CS:IP`), exported as `text_write_watch` in `PILdos-snapshots.jsonl`. Runs
  per-instruction dispatch while active (blocks restored when disabled).
- **BIOS/DOS service trace:** records the last 256 Dine-handled `INT 10h`,
  `INT 16h`, and `INT 21h` calls (`CS:IP`, vector, input `AX/BX/CX/DX/DS/ES`,
  result `AX/CF`, video mode) as `service_trace` in snapshots. Guest-hooked
  vectors are excluded; does **not** disable native blocks.
- **Limitations:** No reverse debugging, CS:IP breakpoints, I/O watchpoints, or
  symbolic addresses; host pause takes effect at slice boundaries.

## Opt-in pre-dispatch history (`PIL_DOS_HISTORY`)

Delivered non-page-fault exceptions now retain a `pre_fault` object in the
stop log before the handler changes the machine. It contains the CS cache,
VM86 state and a bounded stack sample (no page walks; absent when paging is
on). With dispatch history enabled, it also retains up to 32 preceding
dispatches and the existing bounded mode/interrupt and far-CS rings. The
first record per vector/CS:EIP survives later ring rollover. VM86 transitions
are recorded even if the CS selector and machine-status word do not change.
History records materialized flags; instruction windows are not proof of
retirement. Live snapshots preserve the current history setting. For a bounded
trace use **Diagnostics > Sample next guest slice**. It records at most 256
steps in a timestamped JSONL file and restores normal execution automatically. Enable history before the fault to
capture its predecessor. These changes do not alter instruction semantics.

Set `PIL_DOS_HISTORY=N` (`0..256`, capped at 256) before launching to record up
to `N` **pre-dispatch** snapshots (`recent_dispatches`: sequence, `CS:EIP`, up
to 8 bytes, GPRs, selectors, `EFLAGS`, `MSW`) in `PILdos-stops.jsonl` on an
abnormal stop:

```powershell
$env:PIL_DOS_HISTORY = '64'
.\target\release\pil.exe --pildos
```

Bypasses multi-instruction native/code-cache blocks while enabled, so leave it
unset for normal runs and benchmarks.

## Host profiling and stop logs

Enable JSON host profiling with `--profile PATH` (leading switch before
`--dos-probe` or `tools/dos_terminal.py`, or `Session(profile=...)`):

```powershell
cargo run --release --locked -- --profile profile.json --dos-probe --steps 100000 images/FD14LITE.img::COMMAND.COM
python tools/dos_terminal.py --profile profile.json --mount driveD --args "/K D:\AUTOEXEC.BAT" images/FD14LITE.img::COMMAND.COM
```

Close the terminal cleanly so the final JSON is written (elapsed host ns,
overlapping inclusive phase timings/counts, and execution-attempt counts for
the first 4,096 distinct `CS:IP` pairs; do not sum overlapping phases, and do
not benchmark with profiling enabled). `tools/dos_terminal.py` also appends
deduplicated stop snapshots to `PILdos-stops.jsonl` (override with
`--stop-log PATH`).

## Diagnosing a protected-mode selector fault

For a delivered `#GP` that names a GDT or LDT entry, check the exception
record in `PILdos-stops.jsonl`. In protected mode with paging off, PIL records
`selector_fault` before the guest handler changes the stack. For a failing
`POP DS`, the first of up to eight `stack_words` is the candidate selector,
including the two privilege bits missing from the error code. The register
dump still shows the previous DS. `stack_32` indicates whether ESP or SP
addresses the stack.

Compare `index * 8 + 7` with the inclusive table `limit`. An unavailable
table or out-of-range entry gives `entry_addressable: false`. When available,
`descriptor_bytes` contains eight decimal bytes in memory order. Check byte
5 for type and privilege against `cpl` and the selector. Samples come from
RAM backing storage only, without device reads. Review stack data before
sharing a log. The extra fields are omitted for virtual-8086 mode, paging,
IDT errors and faults without a selector.

## Unassigned I/O writes

`--ignore-unassigned-out` (placed before `--pildos` or passed through
`tools/dos_terminal.py`) logs and ignores writes to ports outside the known-PC
device catalog in `crates/pil-pc/src/ports.rs` (reported once per port with
width, value, and `CS:IP`). Known devices (DMA, PIC, PIT, keyboard, CMOS/A20,
coprocessor control, ATA/floppy, game port, Sound Blaster, parallel/serial,
and video) keep strict unsupported-operation checks; `IN` behavior is unchanged.
