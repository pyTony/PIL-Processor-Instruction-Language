# External 80386 validation suites

Reviewed26 October2026 following the user's suggestions. Since 31 October 2026
the SingleStepTests real-mode vectors are executed by a development-only adapter
(below); the data is fetched at a pinned revision and never committed. Existing
165-test/39-case results are original project tests, not external-suite passes.
The user's941-file/1.7-million-case figures have not been independently counted.

## Pinned references and licences

| Suite | Inspected revision | Source and licence | Intended role |
|---|---|---|---|
| [SingleStepTests/80386](https://github.com/SingleStepTests/80386) | 459d49fbe6280e9ed46fee887b58dacd9cb880ab | README,80386.csv,LICENSE; software MIT, data public domain unless otherwise noted | First independent CPU oracle |
| [barotto/test386.asm](https://github.com/barotto/test386.asm) | cfd052d1e64d5375dea5a681c1eadeed64ceda2c | README,COPYING; GPLv3-or-later per README | Later whole-machine ROM diagnostics |

Pinned licences:
https://github.com/SingleStepTests/80386/blob/459d49fbe6280e9ed46fee887b58dacd9cb880ab/LICENSE
https://github.com/barotto/test386.asm/blob/cfd052d1e64d5375dea5a681c1eadeed64ceda2c/COPYING

Retain notices for any reused MIT software. Preserve the actual suite licence
and provenance if redistributing third-party material. No project-wide licence
for PIL's own code is selected by this review. Keep the GPL test ROM as a
separate test artifact; do not copy its implementation into the core by default.

## SingleStepTests adapter: implemented 31 October 2026

`tests/unit/sst80386.rs` reads the real-mode MOO files (gzip through the
project's own DEFLATE reader), loads each case's registers, selectors and RAM
bytes into a 16 MiB host RAM, decodes one instruction with the ordinary guest
decoder and runs it through the PIL interpreter (REP repeats until retirement).
The final EIP is compared one past the result, because every capture ends after
the following HLT. Registers, selectors, CR0 MSW bits, EFLAGS (with the suite's
RM32 masks) and every listed RAM byte (written and unchanged) are compared.

Run it with `python tests/integration/verify_sst80386.py [--files 00,6601] [--no-generated]`.
The script clones the suite at the pinned revision into
`target/external-tests/SingleStepTests-80386`; nothing is committed or run by
plain `cargo test`. The report goes to `target/external-tests/sst80386/report/`
(`report.md` per file, `failures.tsv` per case with hash and bytes).

Where a network drops long git transfers (git reports `curl 56 Recv failure`
partway through the clone), add `--download`: the script then fetches only the
needed files from raw.githubusercontent.com at the pinned revision, one at a
time, resumes a cut transfer with an HTTP range request, and checks every file
against its git blob SHA-1 in `tests/integration/sst80386_manifest.txt` (941 MOO files plus
LICENSE, README.md and revocation_list.txt, taken from `git ls-tree` at
459d49fb). `--fetch-only` stops after fetching.

Tony's own Windows run (7 November 2026, dev after PR #104, files fetched
with `--download`) reported the same totals as cloud run 02: 941 files,
1,758,700 cases, interpreter pass 1,351,553 (92.1% of decoded cases), and 0
outcome disagreements for the generated backend over 2,122 compiled PIL
programs. This is Tony's report, not a CI run.

Outcomes are kept apart, and only `Pass` is a pass:
- not decoded (family from the decoder message; repeated prefixes separately),
- expected exception where PIL faulted or rejected the opcode (no delivery yet),
- EFLAGS differing only in bits PIL marks undefined (`UndefinedFlagsOnly`),
- undefined SIB forms (index 100b, nonzero scale), which the suite README says
  to filter unless emulated,
- `HltFetchFault`: the instruction completed but the injected HLT lies past
  the CS limit, so hardware took #GP fetching it,
- failures, named by the first differing field.

Generated Rust: PIL folds immediates into each program, so all cases would be
about 165,000 programs (about 1 GB of source). The adapter compiles the first
eight PIL-decoded cases per file into one runner and compares its outcome with
the interpreter's and with the hardware. Each file starts from zeroed RAM;
bytes left outside the listed addresses are counted as stray writes.

First run (local cloud session, revision 459d49fb, 941 files, 1,758,700 cases):
1,188,711 pass; 122,682 expected exceptions without delivery; 333,287 not
decoded; 93,329 undefined-flag-only; 6,023 undefined SIB; 43 HLT fetch faults;
100 monitor port operations; 1 revoked; 14,524 failures. Generated Rust ran
6,736 sampled cases with no outcome disagreement. No stray writes.

Run 02 (7 November 2026, local cloud session, same revision): exceptions are
delivered through `src/interrupt.rs` (real-mode frame through IDTR), including
#UD where the decoder rejects an opcode the hardware also rejected, and INT n,
INT3 and INTO. The generated backend is compared with the interpreter on the
state the PIL program left, before delivery. Frame FLAGS bits CF, PF, AF, ZF,
SF and OF after #DE count as undefined flags. Result: 1,351,553 pass; 291,831
not decoded; 94,258 undefined-flag-only; 6,263 undefined SIB; 43 HLT fetch
faults; 1 revoked; 14,751 failures (4,705 16-bit stack wraps now reported as
#SS, 144 IRETD/RETFD #SS where the 386 raises #GP, 9 byte IDIVs where the
386EX returns 80h without #DE). No expected exception is left undelivered.
No disagreement in 6,864 sampled generated-Rust cases.

Run 04 (7 November 2026, local cloud session, same revision) adds decoder
forms the suite exercises in real mode: repeated and multiple prefixes (the
last segment override and the last repeat prefix win), opcode 82h (alias of
80h), F6/F7 /1 (TEST), shift /6 (SAL, as SHL), SETcc with any reg field,
BSF/BSR (new isa/i386/bsf.pil and bsr.pil), BT/BTS/BTR/BTC with a register
offset into a memory bit string, and LOCK on read-modify-write memory
destinations. Result: 1,555,403 pass (+203,850); 37,545 not decoded; 142,334
undefined-flag-only (BSF, BSR and the BT family leave CF, OF, SF, AF and PF
undefined; PIL keeps them undefined); 7,823 undefined SIB; 15,400 failures.
The 649 extra failures are SHLD/SHRD cases that now decode past their
repeated prefixes and reach the known 16-bit count-above-16 refusal. The
generated runner now embeds src/vga_planar.rs (it stopped building after
the VGA planar change); 2,265 programs, 0 disagreements. Report:
sst80386-run-04.md (project files, not in git).
Tony's own Windows run on the merged #107 gave the same 1,555,403 pass and 0
generated-backend disagreements.

Run 05 (7 November 2026, local cloud session, same revision) changes these:
- 16-bit SHLD/SHRD counts above 16.
- 16-bit stack slots wrap one at a time (IRET, RETF, POPA/POPAD), and POP Sreg
  o32 reads only a word.
- POPAD on a 16-bit stack takes ESP's upper half from its slot.
- F2 STOS/LODS, FWAIT, CLTS, SALC and BOUND (#BR) are new, and so is ENTER
  with a nesting level.

Result:
- 1,582,234 pass (+26,831).
- 17,723 not decoded: IN/OUT and INS/OUTS ports, about 14,000 of them, and
  the monitor-port forms.
- 150,514 undefined-flag-only: the 8,180 16-bit SHLD/SHRD cases with a count
  above 16 now reach their undefined OF/AF.
- 7,890 undefined SIB.
- 144 failures:
  - 113 memory writes. The 386 writes some bytes before it faults, and ENTER
    reads chains that overlap its own pushes.
  - 9 byte IDIVs (386EX quirk).
  - 8 JCC EIP cases.
  - 14 others.
- 94 HLT fetch faults, 100 monitor operations and 1 revoked case.

The generated backend ran 2,274 programs with 0 disagreements. Report:
sst80386-run-05.md (project files, not in git).

Run 06 (8 November 2026, local cloud session, same revision) adds:
- Open-bus IN/OUT and INS/OUTS.
- Store forwarding, so nested ENTER reads its own pushes.
- Judged HLT cases.

Result:
- 1,600,052 pass (+17,818), with nothing left undecoded.
- 150,514 undefined-flag-only.
- 7,890 undefined SIB.
- 94 HLT fetch faults and 1 revoked case.
- 149 failures:
  - 112 memory writes the 386 makes before an #SS or #GP (partial ENTER and
    PUSHAD, and A6/A7/AE/AF with 67h).
  - 9 byte IDIVs.
  - 8 JCC EIP cases.
  - 6 IN EAX from port 1Fh, which reads 7FFFFFFFh on the 386EX.
  - 14 others.

The generated backend ran 2,306 programs with 0 disagreements. Report:
sst80386-run-06.md (project files, not in git).

Run 07 (8 November 2026, local cloud session, same revision) adds:
- Far pointers whose selector wraps to offset 0000h (LES/LDS/LSS/LFS/LGS,
  CALL/JMP FAR m16:16 and m16:32).
- Runner: a branch into its own bytes runs on to the HLT.

Result:
- 1,600,071 pass (+19).
- 130 failures:
  - 112 memory writes the 386 makes before an #SS or #GP.
  - 9 byte IDIVs where the 386EX returns AL=80h instead of #DE (rule unclear).
  - 6 port reads: IN EAX from 1Fh gives 7FFFFFFFh, IN from 21h gives
    7FFFh on the 386EX.
  - 3 POPA/POPAD cases that write registers before their #SS.

The generated backend ran 2,330 programs with 0 disagreements. Report:
sst80386-run-07.md (project files, not in git).

Run 11 (20 November 2026, local cloud session, same revision) adds:
- REPE/REPNE CMPS/SCAS keep the flags of finished elements on a fault.
- `effects_before_fault`: PUSHA/PUSHAD, POPA/POPAD and ENTER make the slots,
  registers or pushes before the one that faults.

Result:
- 1,621,459 pass.
- 15 failures: 9 byte IDIVs where the 386EX returns AL=80h instead of #DE,
  and 6 port reads (IN EAX from 1Fh, IN from 21h on the 386EX).

The generated backend ran 2,379 programs with 0 disagreements. Report:
sst80386-run-11.md (project files, not in git).

## Original plan: SingleStepTests CPU adapter

The captures use an Intel80386EX KU80C386EX33 with a16-bit external data bus.
They are useful for register/memory correctness; their cycle traces are not a
386DX timing model. Published real-mode cases assume16MiB writable RAM and
arbitrary CPU/segment state. Files use compressed MOO, not the older JSON test
layout. Revocation hashes and variant-specific undefined cases need attention.

Our4-KiB monitor, fixed entry0x100, limited prefix rules and absent guest
exception delivery prevent directly loading the suite as a monitor program.
Build a development-only one-instruction adapter rather than relocating tests
or rewriting their inputs to fit the demos. Preserve initial CS:IP, registers,
flags, segment bases/limits, all supplied bytes and expected post-state.
Use a host test memory context sized for the dataset, independently of the
small runtime monitor and eventual embedded RAM layout.

Implementation order:
1. Inspect the pinned MOO specification and parser licence before selecting or
   writing a reader. Keep external downloads/cache under target/external-tests.
   Pin revisions, archive hashes and case IDs; no moving network dependencies
   during an ordinary cargo test.
2. Admit an explicit subset of single instructions and report unsupported
   encodings, unsupported execution state, revoked cases and exception cases
   separately. Skips are not passes. Start with MOVSX/MOVZX8/16-bit sources,
   both operand widths and same-width forms; then valid-SIB LEA and ADD/SUB/CMP.
3. Run the same original input through PIL interpreter and generated Rust.
   Compare each independently with hardware register/memory expectations,
   including unchanged state and actual memory write sets. Agreement between
   our two backends alone is not external validation.
4. Derive a case-specific defined-flag mask from architectural rules and
   cross-check dataset metadata. Do not let the device under test's undefined
   mask decide what the checker ignores. Count0/1 shift flags may need stricter
   masks than opcode-wide metadata. Keep captured undefined values for diagnosis;
   our deterministic values/diagnostic markers are not hardware flag values.
5. Fail with revision/archive/case hash, bytes, initial state and first divergent
   field. Keep pass/fail/unsupported/revoked totals per opcode/prefix/model.
   Add a small pinned, licence-recorded regression selection once the adapter
   is trustworthy; keep larger runs as an optional development check.

Initially exclude cases requiring guest exception stack frames, privileged
state we do not model, unsupported prefix combinations or known undefined SIB
forms. Do not claim support for those through relocation, silent normalisation
or broad masking. Expand supported groups deliberately as the CPU grows.

## Later: test386.asm machine integration

This NASM project is a BIOS replacement, not a one-instruction data oracle.
Its README describes64/128-KiB ROMs mapped at conventional BIOS addresses and
high aliases, reset at0xFFFFFFF0, and accesses within the first1MiB. It reports
through configurable POST/LPT/COM/custom output ports. It exercises startup,
stack/CALL/RET, segment changes, real/protected modes and later system features.
Those machine facilities are not provided by our current monitor.

Keep its ROM separate from emulator implementation. Once reset/ROM mapping,
stack/control flow and the required bus I/O exist, build a pinned test ROM with
NASM and record its configuration, tool version and checksum. Capture POST and
text diagnostics. POST0xFF alone is insufficient: the0xEE arithmetic output
must also be compared with the project's reference. The README explicitly
calls the suite incomplete and says it was not tested on real hardware, so it
complements rather than replaces the hardware-derived oracle.

Credits: Daniel Balsom/GloriousCow and SingleStepTests contributors; barotto and
test386.asm contributors; PCjs/IBMulator ancestry as documented by that project.

### DOSBox-X same-binary comparison

Measured on 29 October 2026: an original self-checking DOS COM smoke fixture
(`tests/integration/verify_dosbox_cpu.py`) matched `548/548` checks against DOSBox-X. See
[DOSBOX_CPU_COMPARISON.md](../history/development/DOSBOX_CPU_COMPARISON.md)
for the detailed run record.

## Related plans

[386 completion](../history/development/ISA_COMPLETION_PLAN.md) orders the CPU/effect/system work.
[Modern CPU/x86-64 verification](../history/development/X86_64_VERIFICATION_PLAN.md) adds a parallel
oracle for defined overlapping behavior and later true64-bit operations.
It cannot replace the386-specific hardware lane. [OS targets](../history/plans/OS_COMPATIBILITY_TARGETS.md)
describe later machine milestones,not suite passes or current boot support.
