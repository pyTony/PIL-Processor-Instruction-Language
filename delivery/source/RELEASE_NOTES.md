# PIL 0.51.0-alpha.1

Development milestone, 18 December 2026

## Windowed MS-DOS Prompt in Windows 95 OSR2

The shared BIOS runs VGA mode, cursor and page changes through ROM code
so a virtual-8086 monitor can intercept the port writes. Blocking keyboard
reads wait in guest code. Text services check for guest page faults before
modifying video memory.

In a local boot test with the `686` CPU profile, a windowed MS-DOS Prompt
opened at startup. `echo test` printed `test`, `ver` reported 4.00.1111 and
`exit` returned to the desktop. This test did not cover full-screen DOS or
the 486DX profile.

## Runtime packaging

The debugger opens without a built-in program. Supply a path with
`pil --repl --load PATH`, or use `pil --debug-service --dos PROGRAM` for DOS.
Build scripts no longer generate sample binaries. Demos, benchmark drivers,
test commands and verification suites remain available in the development tree.

## Other changes since 0.50

- Booted folder disks expose VFAT long names alongside DOS short names.
- BIOS text output uses the active page geometry in extended text modes.
- Sound Blaster 16 emulation handles optional ASP probes and DMA starts
  while the channel is masked.

# PIL 0.50.0-alpha.1

Development milestone, 15 December 2026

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

# PIL 0.40.0-alpha.1

Development milestone — 14 December 2026

- Tiny Core Linux reached a shell in a guest boot test. Windows 95 Setup
  remains under investigation. The full 486DX platform milestone is open.
- Release the mouse with the Menu key and use Shift-drag to select text.
  Toggle scrolling VGA text capture with Ctrl+Shift+F11 or the console menu.
- Protected-mode selector faults can now include descriptor and stack
  details in the stop log when paging is off.

# PIL 0.38.0-alpha.1

Runtime refresh — 12 December 2026:

- Keep El Torito media available as a read-only ATAPI CD-ROM on secondary
  IDE with IRQ15. The primary channel still holds up to two fixed disks.
- Use an explicit `--config FILE` with a single fixed disk to share the
  configured D folder as the second disk. `--hd-folder` overrides it.
  The host menu can change this folder by restarting the guest. Save work
  first. Guest file changes are copied back when the session closes.
- Allow up to 64 MiB per file and 384 MiB total on booted folder disks.
  Archive and DOS image import limits stay unchanged.
- Support BIOS device busy and completion notifications, VGA 8×16 text
  font reload and session-local CMOS setup RAM. The AT-compatible ROM
  advertises a 1989 date independently of the RTC year. The BIOS also
  reports absent ROM compression and extended keyboard services.
- Return CF=1/AH=86h for the unavailable INT 15h/AH=41h external-event wait
  service, preserving caller state and allowing optional probes to continue.
- Connect programmable RTC periodic/update-ended interrupts to CMOS and IRQ8.
  Status C reads clear its flags. RTC scheduling shares the existing bounded
  timer polls and skips event calculations before the cached deadline.
- Preserve PIC masks, interrupt shadows and remapped real/protected interrupt
  delivery, including waking a halted CPU from RTC interrupts.
- Include upstream BIOS responses for absent serial and parallel printer ports,
  so standard hardware probes return status instead of stopping the session.
- Refresh the complete portable runtime from the source commit recorded in
  `DELIVERY.json`; development tests and historical reports remain on `dev`.

- Refresh the runtime from current development, including the shared Rust DOS
  console, shared precompiled instruction forms and subsequent CPU/DOS fixes.
- Run DOS with `pil --dos-text`, using configured startup and BIOS keys without
  Python. The existing screen/ANSI driver and Windows graphics window are reused.
- Share terminal/transcript I/O with Dine. Typed lines reach DOS as CP437 keys;
  redirected EOF and input limits are explicit, and guest exit status is returned.
- Include the Rust `--pildos` configuration editor and launcher, using the same
  parser as the console and preserving existing configuration formatting.
- Add Python-free `--rust-text` shortcut routes. Legacy Python GUI/COM1 tools
  remain optional; building/running the Rust executable does not invoke Python.
- Remove local host paths from published examples and records. The development
  tree checks portable paths in code and documentation on each CI run.
- Local Windows validation: 833 Rust tests (2 existing ignored), 86 frontend
  tests, 11 BIOS console fixtures, Dine C ABI checks and redirected I/O checks.
  Hosted checks are reported on the linked source PR; pending checks are not
  represented as completed release evidence.

Transcript mode does not capture BIOS/direct-VRAM drawings or graphics. Custom
fonts, blink, speaker sound and reliable held-key state remain limited. COM1-only
and TCP console use the optional Python frontend. See [Rust DOS console](DOS_CONSOLE.md).

# PIL 0.37.0-alpha.2

- Fix Doom shutdown with BIOS RTC time/date reads (INT1A AH02/AH04), using
  one coherent session-clock sample and preserving unrelated state.
- Send separate physical key-down/key-up events to guest keyboard handlers;
  3DBench can observe ESC held down and return to DOS. Console input and
  older engines retain the existing key protocol. Focus loss releases keys.
- Verified both programs return to a FreeCOM prompt; 685 Rust and 37
  frontend tests pass. Third-party game assets are not distributed.

# PIL 0.37.0-alpha.1

DOS Doom and Superscape 3DBench now render through the ordinary release
interpreter. No shadow programs or game assets are included.

- Check AH3F short-read bounds against the bytes returned.
- Supply 16 MiB physical RAM (15 MiB extended) with coherent AH88/CMOS
  reporting; retain the 640 KiB DOS arena and initial disabled A20.
- Deliver protected-mode timer/keyboard IRQs through the IDT, keeping
  PIC masks, instruction shadows and EOI; handle prefixed word port I/O.
- Support 320x200 unchained VGA planes, plane masks and page starts.
- Reject absent DOS-extender probes without claiming a resident driver.
- Probe ENTER's final stack-pointer byte for write access before commit.

Local Windows release: changing Doom gameplay and an ESC-opened menu;
3DBench renders its scene and displays a score. No completed Doom timedemo
score, sound output, full test386 ROM pass or task switching is claimed.
See [DOS games](DOS_GAMES.md) for reproduction and current limits.

# PIL 0.35.0-alpha.1

## 0.35: Unsigned division (DIV) and foundational BIOS / DOS service shims

### Unsigned Division (DIV F6/F7 /6)
- Supported at all operand widths (8-bit, 16-bit, and 32-bit with 66h prefix) for both register and memory addressing modes.
- PIL tokens expanded with binary `div` and `rem` operations.
- Exact divide-by-zero and quotient-overflow bounds checking.
- Undefined arithmetic flags (CF, OF, SF, ZF, AF, PF) follow Intel SDM classification.

### Expanded DOS / BIOS probe services
- **BIOS Video (INT 10h):** Added AH=08h (read character and attribute) and AH=03h (read cursor position and scanlines).
- **BIOS Equipment & Memory (INT 11h, INT 12h):** Returns standard PC equipment list word with pointing device flag, and 640 KB conventional memory size.
- **BIOS System Timer (INT 1Ah):** Added AH=00h deterministic monotonically advancing tick counter synchronized with BDA `0x046C` and midnight rollover `0x0470` (`1,573,040` ticks/day).
- **DOS File API (INT 21h):** Added bounded path/mode-validated failure shim for AH=3Dh (validates access mode `0..=2` and readable ASCIIZ path at `DS:DX` before returning `CF=1, AX=0x0002`/`0x0003`) and PSP-tracked handle close for AH=3Eh (tracks standard handles `0..=4` in `PSP:0018..002B`, returning `CF=1, AX=0x0006` on invalid or already-closed handles).
- **Probe report interpretation:** Clean probe exits increased from 11 to 14 under these bounded shim contracts, FreeCOM shells advance past timer/handle initialization loops, and `MEMSTAT` computes and displays formatted decimal output.

### Interactive Debugger & GUI Enhancements
- **PIL token stepping (`pilstep` / `ps` / `Step PIL F8`):** Step individual PIL tokens within the current guest instruction, inspecting live intermediate values and staged effects before atomic retirement.
- **Affected memory cell highlighting:** Resolves and highlights the exact memory cell (`1`, `2`, `4`, or `6` bytes) read or written by the instruction in both hex and ASCII columns, displaying width-matched hex, decimal, raw bytes, and character representations.
- **Container browser & bounded `.hex` loader:** Non-blocking background browsing/probing of `.img`/`.ima`/`.zip` containers and early-bounded `.hex` and `.bin` program loading.

# PIL 0.34.0-alpha.1

- Add bounded DOS INT21/AH02 character output. Preserve flags and registers
  except AL; return the emitted byte, or20h for a tab. Expand tabs to the next
  eight-column stop derived from captured output. Check the entire expansion
  against the16KiB cap before changing output or AL. No keyboard/break checks,
  redirection, text-screen model or BIOS services are added.
- Add INT21/AX3700 switch-character query: AL=0, DL='/', preserving upper
  register bits and flags. This fixed DOS6.22 compatibility profile rejects
  unsupported AH37 subfunctions instead of claiming a mutable DOS setting.
- Add real-mode LES C4 r16,m16:16 and r32,m16:32 through shared PIL. Address
  and operand sizes are independent. Check the full pointer span and read both
  fields through the incoming source segment before committing the GPR and ES
  selector/cache. Read or segment faults preserve CPU, RAM and machine markers.
  Protected/V86 loads and LDS/LFS/LGS/LSS remain separate.
- Report headers now identify the runtime version and per-program step budget.
  Nine new expected-state tests and14 backend cases. Windows/Linux CI40624671136
  passed328 Rust tests,199 full-state cases (7,330,906 matching trace bytes),
  standalone runtime/native packages and full256x256 Mandelbrot comparisons.
- Targets the user's100000-step v0.33 report: AH02(20), AH37(16), LES(6).
  No new full FreeDOS-image, ARM or legacy real-mode hardware run is claimed.

# PIL 0.33.0-alpha.1

- Add DOS INT21/AH25 and AH35 using the physical RAM interrupt-vector table.
  AH25 stores DS:DX; AH35 returns ES:BX and updates the ES cache. Preserve flags
  and upper register halves. Check the complete four-byte access before effects.
  Initial vectors are zero; no kernel handlers or CPU interrupt delivery added.
- Add ordinary-RAM memory XCHG86/87 at8/16/32 bits through shared PIL tokens.
  Address and source use incoming registers, including overlapping BX/BH and
  ESP addressing. Segment/address sizes remain independent. Faults commit no
  RAM/register/retirement effects. Explicit LOCK is accepted for memory XCHG;
  register LOCK and other LOCK instructions remain rejected. The transaction
  is indivisible in the single-executor RAM model; no MMIO/DMA/bus simulation.
- Add seven expected-state tests and ten interpreter/generated backend cases.
  Hosted Windows/Linux CI40621030314 passed319 Rust tests,185 full-state cases
  (7,224,306 matching trace bytes), standalone runtime/native-package checks and
  full256x256 Mandelbrot comparisons on both hosts.
- This increment targets the reported AH35 blockers (26 programs), FreeCom AH25
  and GREP memory XCHG. No new full FreeDOS-image, ARM or legacy hardware run.
  The separate v0.32 10000-step report exhausts FreeCom's budget before far CALL;
  it must not be compared directly with the earlier100000-step measurements.

# PIL 0.32.0-alpha.1

- Add real-mode far CALL: immediate 9A and memory FF /3, 16/32 operand sizes,
  independent 16/32 pointer addressing and SS stack sizes. Read the complete
  pointer before staging CS and return IP/EIP; keep loaded physical fetch bounds.
- Allow at most two ordered staged PIL RAM writes. Validate both before any
  commit; later memory, target or binding faults cancel the entire instruction.
  Loads after the first staged write remain rejected.
- Use a bounded contiguous return frame, matching the existing RETF profile.
  The wide CS slot is deterministically zero-padded, as with segment PUSH.
  No legacy hardware padding, split-frame wrap or shutdown behavior is claimed.
- Windows/Linux CI 40590192023: 312 tests per host and 175 full-state
  cases (7,147,554 matching trace bytes), standalone 110-file runtime, native
  packages and full Mandelbrot checks passed. Local Windows also passed.
  Nine new expected-state tests and fifteen backend cases cover this change.
- Actual FD14LITE.img at 100000 steps: all sixteen FreeCom FF /3 blockers reach
  DOS AH=25; GREP passes 9A and reaches memory XCHG (87). Imports remain 151/156,
  exits six; first missing-encoding programs fall from 21 to five.
- Protected/V86 calls, descriptor gates/tasks and exception delivery remain
  outside this increment. No new ARM or legacy real-mode hardware run claimed.

# PIL 0.31.0-alpha.1

- Add memory PUSH (FF /6) word/dword forms through shared PIL effects.
  Read the source with incoming registers; then decrement SP/ESP and store
  through SS. Operand, address and SS sizes are independent.
- Preserve flags and upper ESP bits on 16-bit stack updates; check full source
  and destination spans before committing the stack write or register effects.
- Add six expected-state tests and eleven full-state backend cases for mixed
  sizes, ESP/SIB addressing, segment overrides, overlap, read-only sources,
  bounds/protection faults and stack wrapping.
- Windows/Linux CI 40587290825: 303 tests per host, 160 full-state
  backend cases (6,951,410 matching trace bytes), standalone 109-file export,
  native package and full Mandelbrot checks passed. Local Windows also passed.
- Actual FD14LITE.img probe at 100000 steps: all sixteen FreeCom memory PUSH
  blockers advanced to FF /3 far CALL, twelve bytes later in each program.
  Summary remains 151/156 imported and six exited. FF totals alone do not
  identify the unsupported group extension.
- No new legacy real-mode hardware or ARM run is claimed.

# PIL 0.30.0-alpha.1

- Add memory POP (8F /0) with independent SS reads and destination addresses
  evaluated after SP/ESP advances. Operand, address and SS sizes are independent;
  faults commit no SP or store effects. The family-specific 16-bit SP wrap case
  with an ESP-based address is rejected pending legacy 386 hardware evidence.
- Add SMSW (0F 01 /4) word register/memory forms and explicit traced MSW state.
  PE follows normalized mode. Initial ET=1 is a declared profile choice.
  Wide register forms and CR0/LMSW writes remain separate work.
- Add DOS INT 21/AH=30 with a declared 6.22 compatibility profile in PSP:0040,
  OEM FF or non-ROM flags, zero serial and preserved upper register halves/flags.
  Other unimplemented services still stop.
- Windows/Linux CI 40582461490: 297 tests and 149 full-state backend cases
  (6,870,394 matching trace bytes), standalone runtime and package checks.
  Twelve new expected-state tests and fourteen backend cases cover this change.
- No new full FreeDOS image, ARM or legacy real-mode hardware run is claimed.

# PIL 0.29.0-alpha.1

- Add real-mode CB/CA RETF16/32 with independent SS sizes and byte cleanup.
- Restore CS selector/cache,IP and SP together;check the complete frame and
  new code limit before commit. Protected/V86 returns remain unsupported.
- Anchor imported fetch windows to physical addresses across CS changes.
  Generated fixed-image dispatch uses physical addresses and live logical IP.
- Local Windows:285 tests passed;135 full-state backend cases include RETF,
  CS aliases,branching/data access after return and precise failure states.
- No new real-mode hardware/ARM/full FreeDOS image run is claimed.

# PIL 0.28.0-alpha.2

- Correct ordinary real-mode CS data permissions in monitor and COM/MZ loaders.
  CS overrides may write data/code; protected Code caches still reject stores.
- Preserve segment limits, RAM protection and loaded-image fetch boundaries.
  Cached modified instruction bytes are decoded again before reuse; the fixed
  compiled-image backend still stops at a changed-code guard.
- Add COM/MZ self-modifying execution, cached instruction invalidation and wider
  independent SETcc condition/addressing checks. Local Windows: 277 tests passed;
  121 interpreter/generated full-state cases matched 6,594,404 trace bytes.
- This increment does not claim a new full FreeDOS-image or ARM execution run.

# PIL 0.28.0-alpha.1

- Add CMPS/SCAS8/16/32 and F3 REPE/F2 REPNE with new-ZF termination,count-zero
  guard and bounded element steps. Keep operand/address sizes independent.
- Add generic entry-flag checkpoint/recovery across partial repeats;faults retain
  prior count/pointer progress and restore original EFLAGS/undefined metadata.
- Include checkpoint state in full traces;debugger/DOS paths retain fault updates.
- Add byte memory destinations to SETcc via existing shared select/store effects.
- Windows/Linux CI40562311100:273 tests,118 backend cases (6,577,356 trace bytes),
  existing340,920 native overlap cases,full Mandelbrot and105-file package checks.
- No new ARM/hardware-oracle run. Memory PUSH/POP,SMSW,interrupt delivery and
  full prefix/mode/encoding audit remain separate work.

# PIL 0.27.0-alpha.1

- Add LEAVE16/32 through shared PIL stack load/frame effects; keep SS and
  operand sizes independent,including stack rebinding after segment loads.
- Add bounded DOS INT21/AH48 allocate,49 free and4A resize with visible MCB
  headers,first-fit reuse/coalescing,CF/error results and ownership extent reporting.
- Separate physical640KiB RAM from initial/current program allocation; keep
  loaded-code fetch bounds. Precheck all MCB writes before service commit.
- Windows/Linux CI40536350302:265 tests,103 backend cases (6,089,907 trace bytes),
  existing340,920 native overlap cases,full Mandelbrot and103-file package checks.
- No new ARM/hardware-oracle run. ENTER,full DOS kernel,UMB/EXEC/TSR,interrupt
  delivery and copied-code fetch/real-mode CS-write model work remain separate.

# PIL 0.26.0-alpha.1

- Add real-mode CLI/STI and PUSHF/POPF16/32 with 386 visible/write masks.
- Track STI delay separately from SS; include it in full machine traces and
  retire it across PIL, monitor I/O and DOS calls while retaining REP progress.
- Add JCXZ/JECXZ: address-size count, operand-size target, signed rel8.
- Preserve state on stack/target faults; reject protected/V86 flag contexts.
- Windows/Linux CI40527735310:252 tests and96 backend cases (6,026,172 trace bytes),
  existing340,920 native overlap cases,full Mandelbrot and101-file package checks.
- No new ARM/hardware-oracle run; no interrupt delivery or stack shutdown model.

# PIL 0.25.0-alpha.1

- Add near relative/register/memory CALL and RET with optional immediate byte cleanup.
- Add MOVS/STOS/LODS8/16/32, independent address sizes, DF and segment rules.
- Add F3 REP with bounded element steps, zero-count guard and fault restart.
- Share per-access segment memory, guarded retirement and resume effects across
  the interpreter and generated Rust. Prior REP elements remain committed.
- DOS step budgets include REP elements; completed counts full instructions.
- Windows/Linux CI40511872914:243 tests,84 backend cases (5,816,602 bytes),existing
  340,920 native overlap cases,full Mandelbrot and96-file package checks.
- No new ARM/new-instruction hardware run. Far calls,CMPS/SCAS/F2,interrupt
  delivery and memory PUSH/POP remain separate work.

# PIL 0.24.0-alpha.1

- Add A0..A3 direct-offset accumulator MOV and C6/C7 /0 immediate destinations.
- Reuse shared PIL memory/register effects;keep operand/address sizes independent.
- Check high-byte destinations,SIB/SS defaults,segment overrides,limits,readonly
  memory and truncated encodings without partial state updates.
- Remove three normal-build warnings reported on Termux.
- Windows/Linux CI40500511068 passed235 tests and67 backend cases (5,417,290 bytes),
  existing340,920 native cases,full Mandelbrot and91-file package checks.
- Memory stack operands,CALL/RET and strings/REP remain separate work.

# PIL 0.23.0-alpha.1

- Add shared PIL selector snapshots and staged real-mode segment-cache loads.
- Add MOV8C/8E register/word-memory and POP ES/SS/DS/FS/GS; POP uses old SS state.
- Record SS inhibition state across successful retirements,including DOS bridges;
  no external interrupt/NMI/debug delivery or protected segment loads is claimed.
- Compiled runners use runtime caches/selectors and choose the current SS-size variant.
- Full traces include segment state;debugger reset restores the initial image context.
- Reject MOVr32,Sreg pending legacy undefined-upper-half policy.
- Windows/Linux CI40498283191 passed231 tests,62 backend cases (5,336,578 bytes),
  existing340,920 native overlap cases,full Mandelbrot and91-file package checks.
- Actual FreeDOS image:segment MOV/POP blockers gone;JEMFBHLP and MOVEXBDA usage
  paths print and exit0. These are not driver/device execution successes.

# PIL 0.22.0-alpha.1

- Add snapshot GPR reads and ordered staged GPR writes to PIL and both backends.
- Add register PUSH/POP (50..5F,FF/6,8F/0),immediate PUSH (68,6A),and all six
  segment PUSH forms,using explicit visible selectors and SS stack-size state.
- Preserve flags,handle SP/ESP aliases,and retain CPU/RAM state on access faults.
- Cache identity includes selectors and SS attributes;implicit stack accesses use SS.
- Windows/Linux CI40487360431 passed223 tests and56 full-state backend cases,
  5,133,394 trace bytes,full Mandelbrot and standalone/native-package checks.
- Existing340,920 native CPU cases remain green;these are not new stack hardware cases.
- Memory stack forms,segment POP/MOV,CALL/RET and interrupts remain separate work.

# PIL 0.21.0-alpha.1

- Add CLD/STD through shared PIL descriptions and explicit DF (EFLAGS bit 10).
- Preserve all other flags, registers and markers; define DF and clear its marker.
- Add independent full-state, generated Rust, decoder and ABI-safe hardware tests.
- Windows/Linux CI40476098533 passed215 tests,50 backend cases (5,008,114 trace bytes),
  98,304 independent Python direction cases and existing340,920 native overlap cases.
- Full Mandelbrot, standalone source and native-package checks passed on both hosts.
- Ignore local images/ in source deliveries; refresh the ISA TODO baseline.
- No string instructions, stack support or interrupt control added by this slice.

# PIL 0.20.0-alpha.1

- Read FAT16 images and ZIP stored/deflate packages without new runtime dependencies.
- List/extract files and directly probe executable candidates plus one package level.
- Deduplicate identical container programs;validate CRC,chains,paths and bounded expansion.
- Add synthetic FAT/ZIP,independent zlib vectors and CLI/package interoperability checks.
- Windows/Linux CI40470152015 passed210 tests and CLI/package checks.
- Actual supplied FreeDOS image extracted byte-identically;151 DOS programs imported.
- Correct wrapped MZ CS/SS relocation before physical entry/stack validation.

# PIL 0.19.0-alpha.1

- Add bounded COM and MZ EXE import with relocations and minimal PSP/entry state.
- Add DOS hello fixtures and explicit print/exit host service bridges.
- Report first CPU encoding versus DOS-service blockers and reached instruction mix.
- Add isolated REPL probing, malformed-input and independent CLI checks.
- Windows/Linux CI40460972486 passed200 tests,independent DOS CLI checks,
  both hello formats from standalone/native packages,and all existing regressions.

# PIL 0.18.0-alpha.1

- Add LAHF/SAHF through shared PIL descriptions and implicit AH bindings.
- Preserve untouched state and handle status-byte fixed bits and metadata.
- Extend independent, generated-Rust and CPUID-gated native CPU checks.
- Include the current PIL reference in runtime sources and native packages.
- Windows/Linux CI40446250754 passed188 tests and340,920 native CPU cases
  per host;49 full-state backend cases,full256x256 Mandelbrot and package checks passed.

# PIL 0.17.0-alpha.2

- Add CMC (F5) through shared PIL semantics and binary decoding.
- Preserve untouched state; document concrete incoming-CF metadata policy.
- Add prefix/fetch-fault, generated-Rust and native CPU oracle coverage.
- Windows/Linux CI40443065185 passed184 tests and332,728 native CPU cases per host;
  all48 backend cases and full256x256 Mandelbrot comparisons passed.

# PIL 0.17.0-alpha.1

- Add register XCHG8/16/32 and accumulator exchange forms.
- Extend PIL with staged write src and write_if src; reads remain snapshots.
- Reject conflicting overlapping writes before any memory or CPU commit.
- Expand compiled full-state proof to48 cases.
- Memory XCHG/LOCK,multiple implicit registers and multiple RAM stores remain planned.

# PIL 0.16.0-alpha.1

- Add ROL/ROR8/16/32 with count1,CL,imm8 and register/memory destinations.
- Add CLC/STC; preserve untouched registers,flags and undefined markers.
- Express all semantics in PIL; retain zero/full-turn flag and precise RMW-fault rules.
- Expand compiled full-state proof to45 cases.
- RCL/RCR,CMC and double shifts remain outside this increment.

# PIL 0.15.0-alpha.3

- Accept16-to16 MOVSX/MOVZX register and memory sources using existing PIL conversions.
- Add demo extensions with a built-in checker and readable instruction listing.
- Preserve upper register halves, flags, word-source access checks and precise faults.
- Expand compiled proof to39 cases and independent extension/address checks to263,190.

# PIL 0.15.0-alpha.2

- Report when the current program has no built-in check, with supported images.
- Keep specific verification failures for supported but unfinished programs.
- Explain runtime/dev automated-test placement in the runtime README.
- Clarify assignment/conditional formatting in the debugger.

# PIL 0.15.0-alpha.1


- Add MOVZX/MOVSX byte-to16/32 and word-to32, register/memory sources.
- Add CBW/CWDE, CWD/CDQ and LEA with independent operand/address sizes.
- Preserve flags and source-width memory checks; LEA never accesses data memory.
- Permit independently typed source bindings in PIL and generated functions.
- Expand compiled per-instruction proof to34 cases and add exhaustive extensions.

# PIL 0.14.0-alpha.2

- Compare full-size Mandelbrot generated Rust and cached PIL interpreter.
- Gate comparison with the existing 26-case per-instruction verifier.
- Check every pixel, full state at serial drain/halt boundaries and step/retry counts.
- Add -Compare / --compare to render helpers; retain byte guards and black_box.
- Report single-run timing scope and preserve pixel/state/source artifacts.

# PIL 0.14.0-alpha.1

- Add original Q12 Mandelbrot guest and independent reference checking.
- Stream pixels through mock serial; save BMP/PGM, guest binary and report.
- Add release render helpers; support256x256 and small debugger demo.
- Decode near Jcc and short/near relative JMP using existing PIL flow effects.
- Expand compiled full-state proof to26 cases including tiny image and faults.
- Add independent Python raster/BMP checks and full-size hosted render checks.

# PIL 0.13.0-alpha.3

- Show encoded bytes, registers/immediates, memory operands and branch targets.
- Add bounded list COUNT / list ADDRESS COUNT; mark current EIP.
- Make original numeric fixture listings use real register names.
- Preserve live-byte decoding and read-only inspection behavior.

# PIL 0.13.0-alpha.2

- Add mem8/mem16/mem32 typed debugger dumps with printable ASCII.
- Support little-endian grouping, unaligned reads and optional unsigned decimal.
- Validate full ranges/counts and retain the original mem command format.

# PIL 0.13.0-alpha.1

- Add generic total shifts, unsigned comparison and conditional flag effects.
- Decode SHL/SAL, SHR, SAR8/16/32: count1, CL and imm8, register/memory.
- Preserve flags and undefined markers at masked zero; classify undefined flags.
- Expand full-state verification to23 cases, including protected zero-count RMW.
- Include signed IMUL from0.12 and a prominent post-build debugger quick start.

# PIL 0.12.0-alpha.1

- Add generic signed extension and modular multiplication PIL operations.
- Add signed IMUL16/32, 0F AF plus 69/6B immediate forms and memory sources.
- Define CF/OF overflow and undefined PF/AF/ZF/SF in the description.
- Expand compiled/interpreted verification to eighteen full-state cases.
- Test generic operation widths through64 bits and signed product edge cases.
- Document Windows PC comparison and separate Windows/WSL target directories.

# PIL 0.11.0-alpha.1

- Add OR, XOR, TEST, NOT, NEG, INC, DEC and NOP descriptions and binary decoding.
- Support both register/memory directions for all eight binary ALU operations.
- Add accumulator immediates and 80/81/83 immediate groups with sign extension.
- Add unary memory/register and TEST immediate forms at 8/16/32 bits.
- Expand compiled/interpreted verification to fourteen full-state cases.
- Preserve precise flag metadata and fault-before-retirement behavior.

# PIL 0.10.0-alpha.2

- Verifier failures identify case, step, instruction EIP and the differing CPU,
  stop metadata, RAM or serial field.
- Truncated or malformed traces fail verification; both trace files are retained
  on a mismatch under the reported artifacts directory.
- The decoder and execution engines have the same guest instruction coverage.

# PIL 0.10.0-alpha.1

First alpha candidate of the PIL host execution proof. See FEATURE_MATRIX.md
for implemented subsets and planned work; this release does not boot a PC OS.

- Add an offline compiled Rust guest runner generated from the same validated PIL.
- Compare complete instruction traces across nine success/fault/wait cases.
- Gate timings with --verify-backends, then compare generated Rust/interpreter.
- Add a direct x86-64 PC arithmetic baseline via --cpu-bench.
- Add source/native artifact output and Linux/Windows comparison helper scripts.
- Document shared Windows/WSL source folders with separate build directories.
- Preserve the cached interpreter as the interactive debugger engine.

Native comparison requires rustc. Normal packaged debugger use does not.
Compilation and process startup are excluded from native sample timings; guards
and black_box per step are included. Native speed on the phone is not yet known.
No JIT, arbitrary compiled binary execution, OS boot or ESP32 firmware is added.

# PIL 0.9.0

- Cache decoded binary instructions and their compiled PIL descriptions.
- Revalidate bytes and segment context before reuse, including guest code writes.
- Add cache stats/on/off/clear commands and uncached benchmark comparisons.
- Preserve precise stops, current memory permissions and runtime register values.
- Keep execution in the token interpreter; generated Rust remains a separate API.

Cached samples start with an empty cache. No simulated cycle model or JIT is
introduced. See DEBUGGER.md for timing scope and cache controls.

# PIL 0.8.0

- Add real guest programs computing 1!..12! and a 65,536-iteration integer loop.
- Check every factorial RAM result and final loop registers/flags.
- Add time, bench and stress commands with bounded counts and fresh-state samples.
- Add release benchmark helper scripts for Termux/Linux and Windows.
- Include numeric binaries/listings in source builds and native deliveries.

Timing measures host interpreter throughput including decoding and PIL
compilation; it does not estimate original 386 clock cycles. Mandelbrot and
floating-point arithmetic are not included in this version.

# PIL 0.7.1

Add `demo hello`, a 57-byte guest Hello-world program with no input required.
Build scripts also write hello.bin. Successful serial output appears in the
debugger console and is available through serial tx.

# PIL 0.7.0

- Run an included 204-byte 386 guest program in the interactive debugger.
- Inspect registers, flags, RAM, instruction listings and breakpoints.
- See serial output directly in the console; inject input with serial rx.
- Use 16/32-bit effective addresses, segment overrides and segment bounds checks.
- Build/run with the supplied Termux/Linux and Windows scripts.
- Generate Rust source from embedded PIL descriptions with --emit-rust.

The program checks arithmetic/flags, conditional flow, register views, segmented
memory and mock serial. Expected success is DX=600D and TX=41. This verifies
the supported execution path; the debugger's instruction profile is limited.
See DEBUGGER.md for exact encodings and limitations.

This prototype does not boot an operating system or provide PC hardware yet.
