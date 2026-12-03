# Debugging and profiling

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

## Unassigned I/O writes

`--ignore-unassigned-out` (placed before `--pildos` or passed through
`tools/dos_terminal.py`) logs and ignores writes to ports outside the known-PC
device catalog in `crates/pil-pc/src/ports.rs` (reported once per port with
width, value, and `CS:IP`). Known devices (DMA, PIC, PIT, keyboard, CMOS/A20,
coprocessor control, ATA/floppy, game port, Sound Blaster, parallel/serial,
and video) keep strict unsupported-operation checks; `IN` behavior is unchanged.
