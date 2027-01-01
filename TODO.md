# Current TODO

[Recently completed](RECENT.md) · [Open issues](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues?q=is%3Aissue+is%3Aopen) · [Documentation](docs/README.md)

## Guest compatibility

- [ ] **Windows 95 OSR2** — Setup and the desktop have been [demonstrated](docs/history/plans/486DX_SVGA_WINDOWS_PLAN.md). On a disposable writable installed disk, save a test file and verify its contents across orderly shutdown, a cold HDD boot and warm restart. [#411](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/411)
- [ ] **ReactOS** — [#564](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/564) reports an installed-HDD desktop and working mouse motion. Complete the separate LiveCD milestone: verify keyboard, mouse, basic redraw, command prompt and CD-ROM file access on the identified build. [#510](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/510)
- [ ] **BIOS** — Known absent firmware probes already return specific unsupported results, including VM86 handling. Finish diagnostic/strict-mode policy, protected-selector boundary tests and guest retests. [#414](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/414)
- [ ] **Mouse** — Exclusive automatic routing fixed duplicate delivery in [#564](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/564). Add explicit COM1 / PS/2 / no mouse hardware selection to startup and the host menu, applied on controlled guest restart. [#412](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/412)

## PILdos

- [ ] Retest ordinary typing, arrow repeat and paste in FreeDOS EDIT against Turbo Pascal and FreeCOM on the same release build, without profiling/history. Investigate only if the latency is still reproducible. [#214](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/214)
- [ ] Consolidate the DOS/BIOS service inventory and outstanding regression evidence, linking existing documentation/tests. Historical DOOM/3DBench clean exits are already [documented](docs/development/DOS_GAMES.md); confirm current-build results separately. [#143](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/143)

## Performance

The cache, graphics, polling and block changes are recorded in
[development status](docs/development/STATUS.md) and [recent merges](RECENT.md).
Native-format scanout, WGL/GLX presentation, an asynchronous presenter mailbox
and VRAM dirty tracking are implemented. The CPU still copies dirty VRAM and
software fallback paths remain; this is not a claim that every graphics cost
has been eliminated.

- [x] Implement native-format scanout and GPU/window-thread presentation for supported VBE surfaces (Stage 1: #601, #603, #611, #635, #637).
- [x] Implement the baseline original DINE.DRV, multi-bpp 2D operations and YUV video overlay (Stages 2/3: #612, #613, #617, #629, #614, #632, #633).
- [ ] Measure and validate the implemented display pipeline on Windows and Linux/Termux:X11, including software fallback, idle/scroll/drag/video workloads, input latency, audio continuity, present/drop counts and dirty-row ratios. Use comparable CSV intervals; see the [GPU display plan](docs/development/GPU_DISPLAY_PLAN.md).
- [ ] Profile NAT and audio polling separately; move remaining expensive work to helper threads only when measurements justify it.
- [ ] Stage 4: define and validate the bounded guest 3D protocol and host implementation; do not assume the previous 2D/video stages establish 3D compatibility.
- [ ] Longer term, compile hot PIL blocks in the background while precompiled forms continue to run. See the [block compiler plan](docs/development/BLOCK_COMPILER.md).

## Development plans

The workspace version is defined in [Cargo.toml](Cargo.toml). The [archived roadmap](docs/history/plans/ROADMAP_0_40.md)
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

- [Hybrid OS and shared storage](docs/development/HYBRID_OS_PLAN.md) defines
  a persistent guest execution instance, native/interpreted transitions and
  guest-coordinated shared-folder synchronization.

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
