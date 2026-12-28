# Current TODO

[Recently completed](RECENT.md) · [Open issues](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues?q=is%3Aissue+is%3Aopen) · [Documentation](docs/README.md)

## Guest compatibility

- [ ] **Windows 95 OSR2** — Save a file, shut down, cold boot from the installed disk and verify the file survives. Setup and the desktop have already been [demonstrated](docs/history/plans/486DX_SVGA_WINDOWS_PLAN.md). [#411](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/411)
- [ ] **ReactOS** — Boot the LiveCD and verify keyboard and mouse interaction on the desktop. [#510](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/510)
- [ ] **BIOS** — Warn and return an unsupported result for probes of absent optional firmware. [#414](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/414)
- [ ] **Mouse** — Let the host menu select COM1, PS/2 or no mouse and apply the selection on guest restart. [#412](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/412)

## PILdos

- [ ] Compare typing latency in FreeDOS EDIT and the Turbo Pascal IDE. [#214](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/214)
- [ ] Coordinate the DOS service inventory, documentation and regression tests. [#143](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/143)

## Performance

The cache, graphics, polling and block changes are recorded in
[development status](docs/development/STATUS.md). Measure frame conversion,
scaling and network/audio polling separately before moving work off the
execution thread. Compare the same guest interval and check input latency,
audio continuity and frame contents.

- [ ] Move framebuffer conversion and scaling to the window thread / GPU. See the [GPU display plan](docs/development/GPU_DISPLAY_PLAN.md).
- [ ] Move NAT and audio polling to helper threads.
- [ ] Longer term, compile hot PIL blocks in the background while precompiled forms continue to run. See the [block compiler plan](docs/development/BLOCK_COMPILER.md).

## Development plans

The workspace is at `0.51.0-alpha.1`. The [archived roadmap](docs/history/plans/ROADMAP_0_40.md)
keeps the original release goals, issue list and longer-term proposals.

- [GPU display plan](docs/development/GPU_DISPLAY_PLAN.md) covers OS-agnostic
  OpenGL 2D scanout, Win95 `DINE.DRV`, YUV video playback and 3D acceleration.
- [PC validation](docs/development/PC_VALIDATION.md) covers booted Linux and
  Windows guests, PCI resource discovery, graphics, persistence and restart.
- [Cross-OS native targets](docs/development/CROSS_OS_NATIVE_TARGETS_PLAN.md)
  covers direct guest applications. Start with dynamic ELF32 loading and
  missing PE32 imports identified by small test programs.
- [Host CPU oracle](docs/development/HOST_CPU_ORACLE.md) describes the
  remaining differential testing work for post-486 forms. Compare registers,
  defined flags and modified memory against the shared CPU implementation.
- [Block compiler](docs/development/BLOCK_COMPILER.md) follow-up work includes
  side exits across stores and branches. Check fault state and event deadlines
  against scalar execution before measuring throughput.
- [Z80 and CP/M](docs/Z80_CPM.md) already exercise a second ISA through
  `pil-ir`. Track CPU conformance separately from the proposed application
  wrapper integration.

## Release goals

The proposed 0.90 gate covers cross-backend and guest validation, packaging
and a freeze of the language, CLI, configuration, file formats and Dine ABI.
The 1.0 goal adds compatibility guarantees after a stable testing period.

## Standing rules

- PIL and Dine are always program-independent libraries, used the same way
  everywhere. No tool, build step, or CI job may produce an engine, backend,
  Dine library, or translator for one guest program
  (`tools/check_program_specific.py`). `Dine_<program>` launchers carry only a
  loader and the guest bytes.
- Keep paths portable everywhere (`tools/check_portable_paths.py --self-test`)
  and keep the `386` CPU profile as the strict default.
