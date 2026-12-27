# Current TODO

[Recently completed](RECENT.md) · [Open issues](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues?q=is%3Aissue+is%3Aopen) · [Documentation](docs/README.md)

## Guest compatibility

- [ ] **Windows 95 OSR2** — Save a file, shut down, cold boot from the installed disk and verify the file survives. Setup and the desktop have already been [demonstrated](docs/development/486DX_SVGA_WINDOWS_PLAN.md). [#411](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/411)
- [ ] **ReactOS** — Boot the LiveCD and verify keyboard and mouse interaction on the desktop. [#510](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/510)
- [ ] **BIOS** — Warn and return an unsupported result for probes of absent optional firmware. [#414](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/414)
- [ ] **Mouse** — Let the host menu select COM1, PS/2 or no mouse and apply the selection on guest restart. [#412](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/412)

## PILdos

- [ ] Compare typing latency in FreeDOS EDIT and the Turbo Pascal IDE. [#214](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/214)
- [ ] Coordinate the DOS service inventory, documentation and regression tests. [#143](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/143)

## Performance

- [ ] Move framebuffer conversion and scaling to the window thread.
- [ ] Move NAT and audio polling to helper threads.
- [ ] Longer term, compile hot PIL blocks in the background while precompiled forms continue to run. See the [block compiler plan](docs/development/BLOCK_COMPILER.md).

## Further planning

See the [hardware oracle](docs/development/HOST_CPU_ORACLE.md),
[Linux boot plan](docs/development/LINUX_BOOT_PLAN.md) and
[OS compatibility targets](docs/development/OS_COMPATIBILITY_TARGETS.md).
The [previous roadmap](docs/history/TODO_through_PR_574.md) preserves the
milestones, completed baseline and longer-term proposals.

## Standing rules

- PIL and Dine are always program-independent libraries, used the same way
  everywhere. No tool, build step, or CI job may produce an engine, backend,
  Dine library, or translator for one guest program
  (`tools/check_program_specific.py`). `Dine_<program>` launchers carry only a
  loader and the guest bytes.
- Keep paths portable everywhere (`tools/check_portable_paths.py --self-test`)
  and keep the `386` CPU profile as the strict default.
