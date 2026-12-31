# PIL reference — implemented language

For the ISA-independent parser and its Z80 consumer, see [pil-ir](../crates/pil-ir/src/lib.rs) and [Z80 and CP/M](Z80_CPM.md).

[All PIL documentation](https://github.com/pyTony/PIL-Processor-Instruction-Language/blob/dev/docs/README.md)

This reference covers the x86 PIL grammar,
checked against the parser, interpreter and Rust emitter in
[crates/pil-cpu/src/lib.rs](https://github.com/pyTony/PIL-Processor-Instruction-Language/blob/dev/crates/pil-cpu/src/lib.rs).
The [original v0.1 proposal](https://github.com/pyTony/PIL-Processor-Instruction-Language/blob/dev/docs/history/plans/processor_instruction_language_v01.md)
is a separate design document. Its architecture declarations, encoding DSL,
effect graphs, helpers and restart checkpoints are not executable syntax.

## Source, values and bindings

There is one statement per line. Whitespace separates fields; `#` starts a
comment. Names are case-sensitive SSA values: define each name once, before
use. Statement names are lowercase; flag names are uppercase. Numeric constants
are unsigned decimal or lowercase `0x` hexadecimal and must fit their widths.

Values have widths from 1 through 64 bits. Predicates are `bv<1>` values, not a
separate Boolean type. Arithmetic wraps at the result width. Binary arithmetic
and bitwise inputs must have equal widths; there are no implicit conversions.
Instruction operand width is independently restricted to 8, 16 or 32 bits.

The `dst` binding always has the instruction operand width. The `src` binding
has one independently inferred width, 8/16/32, shared by **all source reads and
writes**, including conditional writes. If no statement reads or writes `src`,
its width defaults to the instruction operand width. Even unused or inactive
bindings must be valid at execution time.

Interpreter bindings are register views `(register, low, width)`: register index
0..7, the compiled width, and a slice fitting in 32 bits. A write merges its
slice and preserves the other bits. Generated APIs take `(register, low)` and
use widths fixed at compilation. Decoder-selected x86 aliases are a separate
layer; the language does not declare architectural registers by name.

Instruction templates are expanded before compilation: `$W` is operand width,
`$EXT` is width+1, `$SIGN` is width-1 and `$DOUBLE` is twice operand width.
They are textual substitutions, not grammar expressions. Conditions are composed
from `conditions.pil` and `setcc.pil`/`jcc.pil`; no general `include` directive exists.

## Pure values

| Statement | Type and behavior |
|---|---|
| `const out WIDTH NUMBER` | Define a fitting unsigned constant, width 1..64 |
| `read out dst WIDTH` | Snapshot of incoming destination; WIDTH must equal operand width |
| `read out src WIDTH` | Snapshot of incoming source; infers/validates source width |
| `read_flag out FLAG` | Incoming concrete CF/PF/AF/ZF/SF/DF/OF as `bv<1>` |
| `zext out input WIDTH` | Equal-width copy or zero extension |
| `sext out input WIDTH` | Equal-width copy or sign extension |
| `trunc out input WIDTH` | Equal-width copy or narrowing |
| `add/sub/mul/xor/and/or out left right` | Equal-width operands; result has that width |
| `div out left right` | Unsigned integer division (`left / right`, yielding 0 if divisor is zero) |
| `rem out left right` | Unsigned integer remainder (`left % right`, yielding 0 if divisor is zero) |
| `not out input` | Bitwise complement at input width |
| `shl/lshr/ashr out input count` | Total shift; count can have any valid bit-vector width |
| `ult out left right` | Unsigned comparison of equal-width values; `bv<1>` result |
| `bit out input INDEX` | Extract one bit; unsigned index must be below input width |
| `zero out input` | `bv<1>` result of equality to zero |
| `parity out input` | Even parity of low byte; input must be at least 8 bits |
| `select out predicate yes no` | `bv<1>` predicate and equal-width arms |

A shift by a count at least as large as the input width returns zero for
`shl`/`lshr`, or repeated sign bits for `ashr`. Counts are not implicitly masked
or reduced modulo the host word width. x86 count rules belong in descriptions.

All reads of registers, flags and EIP see incoming state, even after staged
writes. `select` selects already-computed values; it does not suppress an
earlier load, fault or calculation. `write_if` only suppresses its register write.

## Register and flag effects

| Statement | Effect |
|---|---|
| `write dst input` | Stage destination-width register write |
| `write_if dst input predicate` | Stage write only when `bv<1>` predicate is one |
| `write src input` | Stage source write; input infers/validates source width |
| `write_if src input predicate` | Conditional source write; same static width rule |
| `flag FLAG input` | Stage a defined flag bit; input must be `bv<1>` |
| `flag_if FLAG value defined active` | Three `bv<1>` inputs; behavior below |
| `preserve_flag FLAG` | Preserve concrete bit and diagnostic marker |
| `preserve_flags all` | Classify all six arithmetic flags as preserved |
| `preserve_flags remaining` | Preserve arithmetic flags not yet classified |
| `undef_flag FLAG` | Stage concrete zero and set diagnostic undefined marker |
| `require_width WIDTH` | Compile-time operand-width restriction; numeric width or `16_or_32` |
| `retire` | Commit staged effects and the next EIP |

Each CF/PF/AF/ZF/SF/OF must be classified exactly once. Missing or duplicate
classifications fail compilation. Put `preserve_flags remaining` after explicit
classifications. DF (bit 10) may additionally be read, defined, preserved or
marked undefined explicitly; duplicate classifications are rejected. The `all`
and `remaining` masks still cover the six arithmetic flags only. Unmentioned DF
and other EFLAGS bits are automatically preserved. IF and privileged system
flags cannot currently be modified. CLD/STD define DF as zero/one using ordinary
PIL flag writes and clear only its diagnostic undefined marker.

| `active` | `defined` | `flag_if` behavior |
|---|---|---|
| 0 | Either | Preserve incoming flag and marker |
| 1 | 1 | Write `value`; clear its marker |
| 1 | 0 | Write zero; set its marker |

At most one write statement per binding is allowed, even with a false
predicate. Both bindings can target the same physical register. At retirement,
active overlapping writes must agree on their shared bits or execution returns
`InvalidBinding` before committing CPU or RAM changes. Disjoint slices such as
AL and AH and agreeing self-aliases are supported. This is two binding writes,
not arbitrary implicit-register effects.

Exactly one final `retire` is required. No statements may follow it; comments
and blank lines are allowed. Compiler statement diagnostics include one-based
source line numbers; final missing-retire/flag-coverage checks are program-wide.

## Undefined-flag policy

`Cpu.undefined_flags` is diagnostic state. Undefined outputs choose deterministic
zero and set a marker; defined writes clear the corresponding marker; preserved
flags retain both bit and marker. Comparisons with hardware exclude only the
architecturally undefined outputs, using independent masks.

`read_flag` reads the concrete bit even if marked undefined. The language does
not propagate symbolic uncertainty through computations or register values.
For example ADC/SBB and CMC consume the concrete carry; a defined output clears
its marker. Undefined flags are not Rust UB, compiler poison, guest exceptions
or reasons to discard subsequent instructions.

## Flow context

| Statement | Type and behavior |
|---|---|
| `read_ip out current WIDTH` | Incoming EIP truncated/extended as an unsigned bit vector, width 1..64 |
| `read_ip out next WIDTH` | Caller-supplied fall-through EIP at width 1..64 |
| `read_disp out WIDTH` | Signed displacement bit pattern at the 16/32-bit operand width |
| `branch_if target predicate` | Stage `bv<32>` target when `bv<1>` predicate is one |

`FlowContext` supplies `next_eip`, signed `displacement`, `displacement_bits`
and inclusive `code_limit`. A program reading displacement requires bits=8 or
the operand width and a value fitting that signed width. Without `read_disp`,
displacement fields are not validated or used. `branch_if` is restricted to
16/32-bit instruction operand widths and occurs at most once.

A taken branch checks its supplied 32-bit target against `code_limit`, returning
`GeneralProtection { eip: original_eip, error_code: 0 }` on failure. Truncation
and relative-address arithmetic are explicit in Jcc/JMP descriptions, not an
implicit behavior of `branch_if`. A false predicate skips target validation.
Ordinary retirement uses `next_eip`; it does not itself validate instruction
fetch or the fall-through limit. The monitor performs CS fetch checks separately.

## RAM and segmentation

| Statement | Type and behavior |
|---|---|
| `read_address out` | Caller-supplied address/offset as `bv<32>` |
| `load out address WIDTH` | 8/16/32-bit little-endian RAM read; address must be `bv<32>` |
| `store address input` | Stage an 8/16/32-bit RAM store (at most 33), width inferred from input |
| `store_if address input predicate` | Same, only when the `bv<1>` predicate is one; otherwise no translation, write check or store |

Any of these statements, including `read_address` alone, requires a RAM-capable
execution API. Multiple loads are allowed, with at most 33 stores. A plain `load`
may not follow a store; a `load_segment` may, and sees the bytes of the stores
staged before it (store forwarding). Checks occur in token order. A store checks permission before
being staged and is published at retirement before infallible CPU-state commits.
Later faults and overlap conflicts cancel the staged store and CPU effects.
Unaligned RAM accesses are supported.

Flat execution uses linear RAM addresses. Segmented execution resolves a
supplied `AddressContext` from incoming registers, then translates each load or
store with its actual width and direction. `read_address` returns the resolved
effective offset. Address-size wrapping, default DS/SS choice and segment
overrides are handled by the shared address module. Limits are inclusive expanded
byte limits; expand-down segments exclude the limit and use B for the upper bound.
Multi-byte spans do not wrap at the offset limit; base+offset wraps to 32 bits.

Segmentation failures report `GeneralProtection(0)` or `StackSegment(0)` at the
source EIP. Invalid supplied bindings/cache context are caller errors.
`MemoryAccess` reports EIP, address, byte count and direction for RAM bounds or
host-defined read-only protection. With CR0.PG set, RAM walks the 386 page
tables on every access, and a missing or protected page is `PageFault` with
the linear address and the 386 error code; the runner writes CR2 and
delivers it through the IDT. A descriptor that is not present is
`SegmentNotPresent` (#NP) with its selector as error code. Device/MMIO side
effects, more than two stores, LOCK and REP checkpoints need a future effect contract;
this staging model is not universal transactional rollback.

## Execution APIs and emitted Rust

| Interpreter | Generated API | Context |
|---|---|---|
| `execute` | `execute_with_metadata` | Register/flag programs; rejects explicit flow or RAM tokens |
| `execute_flow` | `execute_with_flow` | Supplied flow context; no RAM tokens |
| `execute_memory` | `execute_with_memory` | Flow plus flat RAM and supplied address |
| `execute_segmented` | `execute_with_segments` | Flow plus RAM and decoded address/segment context |

The interpreter `execute` preserves incoming EIP. Generated
`execute_with_metadata` has no EIP parameter and uses a private zero-initialized
EIP. Generated compatibility `execute` also initializes/discards the undefined
mask; use metadata/stateful APIs to inspect flags across instructions.

The monitor has binary fetching/decoding, normalized segment caches, a decoded
instruction cache, mock serial I/O and a debugger. Those are separate from PIL
syntax. `--emit-rust` emits standalone Rust source, compiled offline with rustc;
it is not a JIT. Tests and independent oracles live on `dev`; runtime `main`
contains buildable source and embedded descriptions without development tests.

```sh
cargo run -- --emit-rust 8 setl > setl.rs
rustc --edition=2021 --crate-type=lib setl.rs
cargo run -- --emit-rust 32 and > and32.rs
# Development checkout:
python tests/integration/verify_descriptions.py
python tests/integration/verify_flow.py
python tests/integration/verify_host_cpu.py
```

## Example: exchanging two incoming bindings

```text
read a dst $W
read b src $W
write dst b
write src a
preserve_flags all
retire
```

Instantiated for 8/16/32 bits, this is `xchg.pil`. The x86 decoder supplies
register aliases and legal encodings. `xchg_ram.pil` snapshots the address and
register, loads RAM, stages one store and writes the old RAM value to the
register. All effects commit together after checks; ordinary RAM transactions
are indivisible in this single-executor model. No MMIO or concurrent bus
master is modeled. Explicit LOCK is admitted for memory XCHG only. Other
instruction-family details and demos are in the debugger guide and feature
matrix; grammar support alone does not imply complete 386 instruction coverage.

## LAHF and SAHF descriptions (0.18 alpha)

`lahf` and `sahf` require 8-bit bindings. The decoder binds AH for opcodes
9F/9E, independently of operand/address-size prefixes. LAHF uses read_flag,
zero extension, shifts and OR to write `SF:ZF:0:AF:0:PF:1:CF` into AH, while
preserving all flags and markers. SAHF reads AH and defines CF/PF/AF/ZF/SF;
it clears their markers and preserves OF and all other flags/markers.
LAHF copies concrete input bits without propagating diagnostic taint to AH.
SAHF ignores AH bits1/3/5 and does not normalize unrelated supplied EFLAGS bits.
Neither description adds a new semantic token or backend-specific handler.

## Named general-register effects and initial stack forms

`read_gpr out INDEX WIDTH` reads an incoming GPR (0..7 in EAX..EDI order)
as bv16/bv32. `write_gpr INDEX value` stages a low16/full32 write. Reads always
see incoming state; named writes commit in source order, so a later overlapping
write overrides the earlier one. Mixing named writes with bound dst/src writes
is rejected. All memory checks and the staged RAM writes precede register
commit. This is a RAM-only precise-commit contract, not ordered MMIO or arbitrary multi-store.

PUSH/POP register and PUSH imm16/32/sign-extended imm8 use these effects. Stack
address width comes from SS.big, separately from operand width (66). Address-size
and segment overrides do not redirect the implicit SS access. PUSH SP/ESP reads
the original register; POP SP/ESP increments the stack pointer before writing
the popped operand. A multi-byte access crossing the segment end faults rather
than wrapping each byte. Initial segment PUSH ES/CS/SS/DS/FS/GS reads explicit visible
selectors supplied by the loader, not inferred hidden-cache bases. Cache identity
includes those selectors and the SS attributes. Memory stack operands and
CALL/RET remain follow-up work. Real-mode segment POP and SS inhibition state
are implemented through the mutable segment-state API below; interrupt delivery
remains separate.

The `push`/`pop` example templates use a word stack and EAX/AX destination by
default with --emit-rust. The decoder substitutes the actual SS size/register.

Register aliases FF /6 and 8F /0 share the same PUSH/POP descriptions.

## Mutable segment state

`read_segment out INDEX` snapshots a visible selector (ES,CS,SS,DS,FS,GS =0..5)
as bv16. `write_segment INDEX value` stages one bv16 non-CS selector load and
commits it with the GPR and memory effects. Both backends call the shared
`SegmentState::load_segment` (crates/pil-cpu/src/address.rs):
- In real mode only the base changes (selector * 16). The limit and
  attributes stay, so limits loaded in protected mode survive the return to
  real mode ("unreal mode"). CS gets the ordinary real-mode cache.
- In protected mode the 8-byte GDT entry is read at GDTR base + index * 8 and
  checked as the 386 does. A null selector loads into DS, ES, FS and GS (a
  later access is #GP(0)); in SS or CS it is #GP(0). Data registers need a
  data or readable code segment with RPL and CPL not above DPL (conforming
  code excepted); SS needs a writable data segment with RPL = DPL = CPL. A
  selector past its table's limit, a system descriptor or a TI=1 selector
  with no LDT loaded is #GP(selector). TI=1 selectors read the LDT that LLDT
  loaded; entry 0 of an LDT is an ordinary descriptor. Not present is #NP (vector 11), or #SS(selector)
  for SS. The load stages one more byte store that sets the descriptor's
  accessed bit.
Use execute_machine / emitted execute_with_machine with SegmentState; contextless
wrappers reject these tokens.

### Descriptor tables, LDTR and TR

SegmentState holds `ldt_tr`: LDTR (0) and TR (1), each a visible selector
with the hidden base, limit and descriptor type. Both are part of traces.
- `read_table LIMIT BASE T` reads GDTR (0) or IDTR (1) as bv16 and bv32 for
  SGDT and SIDT (isa/i386/store_table.pil). They store the limit word and then
  the whole base dword, also with a 16-bit operand (Intel leaves the top byte
  undefined; this follows Bochs). Any privilege level, real mode included.
- `read_system OUT T` reads the LDTR (0) or TR (1) selector as bv16 for SLDT
  and STR (store_system.pil). A 32-bit register gets it zero-extended; memory
  gets a word.
- `load_system T SELECTOR` stages LLDT (0) or LTR (1) through the shared
  `SegmentState::load_system` (load_system.pil). The selector must name a GDT
  entry: an LDT (type 2) for LLDT, an available TSS (type 1 or 9) for LTR.
  Otherwise #GP(selector); not present is #NP. A null selector empties LDTR
  and is #GP(0) for LTR. LTR stages one byte store that marks the TSS busy.
- `read_descriptor RAW FOUND SELECTOR` reads the raw bv64 descriptor and a
  bv1 that is 0 for a null selector or one past its table's limit (no
  fault). `read_cpl OUT` gives the CPL as bv8. LAR, LSL, VERR and VERW check
  the type and privilege in PIL with these (descriptor_rights.pil followed by
  lar.pil, lsl.pil, verr.pil or verw.pil) and set only ZF. The present bit
  is not checked.
- `require_protected_mode` stops (InvalidContext) in real mode or V86 mode.
  The decoder refuses the 0F00 group, LAR, LSL and ARPL in real mode, where
  they are #UD.
- ARPL (arpl.pil) is plain PIL; a memory destination is written with
  `store_if` only when the RPL changes, as on the 386, so an unchanged
  selector in a read-only segment does not fault.
LLDT and LTR also use `require_ring0`, which is #GP(0) above CPL 0.

MOV8C/8E supports register and word-memory transfers; operand-prefix66 does not
widen memory accesses. MOV r32,Sreg is rejected pending legacy upper-half policy.
POP ES/SS/DS/FS/GS reads through old SS using the original stack-address width,
then commits pointer and segment state together. SS loads set ss_shadow=1;only
successful following retirement clears it. This records the boundary inhibition
state;external interrupt/NMI/debug delivery is still not implemented.

Backend trace records now include a fourth, length-prefixed segment-state section
with selectors,cache attributes,mode and SS shadow. Compiled fixed-image runners
use runtime caches and choose the stack-size variant at each stack instruction.
References: Intel386 [MOV](https://pdos.csail.mit.edu/6.828/2012/readings/i386/MOV.htm),
[POP](https://pdos.csail.mit.edu/6.828/2017/readings/i386/POP.htm),and
[SS inhibition](https://pdos.csail.mit.edu/6.828/2004/readings/i386/s09_02.htm).

## Privilege levels: far transfers, IOPL and I/O permission (increment 5)

These tokens hand the descriptor and stack rules to the shared Rust in
crates/pil-cpu/src/privilege.rs, which both backends embed. Each only reads and checks;
the transfer it returns is applied when the instruction retires.
- `far_jump SELECTOR OFFSET` (jmp_far.pil): a code segment at CPL
  (conforming with DPL <= CPL, or nonconforming with RPL <= CPL and DPL =
  CPL), or a 286/386 call gate (gate DPL >= CPL and >= RPL, present) to a
  conforming segment or a nonconforming one at CPL. Otherwise
  #GP(selector) or #NP(selector); an offset past the new limit is #GP(0).
- `far_call SELECTOR OFFSET` (call_far.pil) must precede every effect. For
  a code segment it stages CS and EIP and the description then pushes the
  return address at the operand size. For a call gate it does the whole
  transfer and ends the instruction: pushes at the gate's size, on the
  current stack for a conforming target or one at CPL, else on the stack
  for the target's DPL from the TSS, with the old SS and ESP and the gate's
  parameter count of words or dwords copied from the old stack first.
- `far_return SELECTOR OFFSET OUTER BYTES CLEANUP` (retf.pil,
  iret_protected.pil): OUTER is the bv32 stack offset past the popped
  frame and the RETF imm16, BYTES the slot size. The return CS must have
  RPL >= CPL (conforming: DPL <= RPL; nonconforming: DPL = RPL). RPL = CPL
  sets ESP to OUTER. RPL > CPL pops ESP and SS from OUTER (SS: writable
  data, RPL and DPL equal to the new CPL, #GP(selector) or #SS(selector)),
  adds CLEANUP to the new ESP, and nulls ES, DS, FS and GS where they hold
  a data or nonconforming code segment more privileged than the new CPL.
  It writes ESP itself, so the description may not. An optional sixth
  operand, a bv1 (iret_protected.pil), asks for the return to
  virtual-8086 mode: when it is 1 at CPL 0, ESP, SS, ES, DS, FS and GS are
  popped as dwords from OUTER, every segment register gets its V86 cache
  and EIP must be within FFFFh. The description sets VM itself
  (`flag VM`).
- Task switches (crates/pil-cpu/src/task.rs, embedded next to privilege.rs): `far_jump`
  and `far_call` to an available TSS descriptor or a task gate (DPL >= CPL
  and >= RPL, else #GP(selector); a gate that is not present is #NP) switch
  tasks instead of loading CS. The old task's EIP, EFLAGS, general
  registers and selectors go to its TSS (386 or 286 layout); JMP clears
  its busy bit, CALL writes the back link in the new TSS and sets NT; the
  new task's registers, EFLAGS, EIP, LDTR, segment registers and (from a
  386 TSS while paging is on) CR3 are loaded, TR takes the new TSS, which
  is marked busy, and CR0.TS is set. Faults on the new TSS are #GP (busy
  or not a TSS), #NP or #TS (limit below 67h or 2Bh, a bad LDT or segment
  register of the new task).
- `task_return_if PREDICATE` (iret_protected.pil) must precede every load
  and effect. When the bv1 predicate is one (NT set) the whole instruction
  is a return to the task in the current TSS's back link: that TSS must be
  busy (#TS otherwise), the old one is stored with NT clear and marked
  available, and nothing else in the description runs. When it is zero
  nothing happens.
- `require_iopl` (CLI, STI): #GP(0) in protected mode when CPL > IOPL
  (so in virtual-8086 mode, CPL 3, unless IOPL is 3).
- `check_io PORT BYTES` (IN, OUT, INS, OUTS): in protected mode with CPL >
  IOPL, and always in virtual-8086 mode, every port's bit in the 386 TSS
  I/O bitmap must be clear; a 286 TSS or a bit past the TSS limit is
  #GP(0).
- POPF (popf.pil) changes IOPL only at CPL 0 and IF only where CPL <= IOPL,
  without a fault, as IRET does. PUSHF and POPF work at any CPL; in
  virtual-8086 mode they, and IRET (iret.pil), need IOPL 3 and are
  otherwise #GP(0) (`raise_unless ... 13`).
- HLT above CPL 0 decodes to `require_ring0`, so it is #GP(0).

Virtual-8086 mode (increment 6) is protected mode with a V86 CS cache
(`SegmentCache::v86`: base selector*16, limit FFFFh, DPL 3) and EFLAGS.VM
set; `SegmentState::v86` reads it and CPL is 3. Segment loads make V86
caches, far JMP/CALL/RETF and IRET behave as in real mode, the decoder
treats ARPL, LAR, LSL and the 0F00 group as in real mode, and `flag VM` is
the one PIL write of VM. INT n, INT3 and INTO need IOPL 3 (else #GP(0));
interrupts and exceptions go through the IDT to a nonconforming ring 0
handler only (else #GP(selector)), on the TSS ring 0 stack with GS, FS, DS
and ES pushed before SS, ESP, EFLAGS, CS and EIP, and with those four
registers nulled as VM clears (crates/pil-cpu/src/interrupt.rs).

Descriptor tables, the TSS and an inner-level stack are read and written at
supervisor level whatever the CPL (`Ram::as_level`, `Ram::store_as`). A
segment load's accessed-bit store is still made at the current level.

## Direct-offset and immediate MOV forms (0.24)

A0/A1 load AL/AX/EAX from a direct offset;A2/A3 store the accumulator. Address
width (67) controls only encoded offset size,independently of operand width (66).
DS is the default and segment overrides apply;loaded-cache limits still apply
when the offset is32 bits. C6/C7 /0 writes an immediate to register or memory,
including high-byte registers and existing16/32-bit ModRM/SIB forms. Other group
extensions are rejected. These decode into existing PIL constant/load/store/write
operations;flags and markers remain intact and stores commit after checks.

## Near procedures and restartable string elements

`load_segment out SEG offset WIDTH` and `store_segment SEG offset value` use
explicit loaded caches per access (0..5 =ES,CS,SS,DS,FS,GS). Offsets are bv32;
widths8/16/32;at most 33 ordered staged stores are allowed. Source reads precede the store and
all effects of a faulting element remain uncommitted. Requires machine context.
Named GPR reads/writes now also admit low8 values for AL string operations.

Near CALL E8/FF2 and RET C3/C2 use shared descriptions and independent operand/
SS sizes. Indirect targets snapshot the old register/memory value;RET cleanup
is an unsigned imm16 byte count. Far/privilege transfers are not admitted.

MOVS/STOS/LODS support8/16/32-bit elements and independent16/32-bit addresses.
DS (or source override) and fixed ES destination are separate accesses;DF controls
pointer direction. F3 REP commits one element per execution step. `retire_if bv1`
provides an effect-free early retirement guard;the compiler rejects earlier
writes/branches before it. `resume_if bv1` commits partial progress while keeping
the original EIP;it cannot be combined with another branch/resume effect.
SS shadow is retained during partial progress and retired only on completion.
Fault retry uses updated pointers/count without replaying committed elements.
REP with zero count touches no data memory. F2/CMPS/SCAS/port strings remain out.

Debugger steps and backend checkpoints now include REP element boundaries.
DOS `--steps` counts bounded execution steps;`completed` counts fully retired
instructions,while `PIL` includes element steps. Mix reports list REP element
counts separately. These counts are not whole-program instruction coverage.
The fixed-image generated runner retains its byte guards;self-modifying-code
fallback and interrupt delivery remain separate work. `--emit-rust` accepts
call,ret,movs,stos,lods,rep_movs,rep_stos,rep_lods with default word stack/address
profiles;the decoder binds the actual profiles and source segment.

## Real-mode flags and counter branches (0.26 implementation)

`read_flags out` snapshots bv32 EFLAGS; `require_real_mode` requires supplied
machine state with real_mode=true and VM clear, otherwise InvalidContext before
commit. `require_ring0` requires CPL 0 (real mode, or protected mode with a
CS cache of DPL 0): above it, V86 mode included, it is #GP(0).
LGDT/LIDT, LLDT/LTR, MOV CRn and HLT use it; CLI and STI use `require_iopl`,
and PUSHF, POPF and the far transfers follow the privilege rules above. `interrupt_shadow_if bv1` stages one STI-delay effect, set after full
retirement when true. It cannot precede an early retire guard. Shadows are
separate SS/STI state, included in full traces; partial REP and faults retain
both, and full PIL, monitor-I/O and DOS-bridge retirements advance both.

FA/FB implement real-mode CLI/STI. IF becomes defined while other flags/markers
stay unchanged. STI requests delay only if incoming IF was clear, so consecutive
STI does not extend it. This is bookkeeping, not interrupt/exception/NMI delivery
or protected/V86 privilege modeling. These modes are explicitly rejected.

9C/9D implement real-mode PUSHF/POPF and 66 PUSHFD/POPFD. SS size controls stack
offset and operand size controls slot bytes. PUSH images include documented
386 bits0,2,4,6..14 and fixed bit1; RF/VM and reserved bits are excluded. POP
restores mask0x7fd5 and defines those bits; RF/VM and internal reserved bits /
markers stay unchanged. POP does not create STI delay. Stack failures preserve
all pending CPU/RAM/machine effects; legacy shutdown/double-fault delivery is
not modeled and existing normalized stack errors remain.

E3 JCXZ/JECXZ reads CX/ECX according to address size (67). Operand size (66)
controls target wrapping; signed displacement is always8 bits. Counter,flags
and markers are preserved. Only taken branches validate target against CS.limit.

## LEAVE (0.27 implementation)

C9 copies BP/EBP into SP/ESP according to SS stack-address size,then loads the
saved BP/EBP according to operand size. Address prefix67 and segment overrides
do not redirect the stack. The shared PIL snapshot/load/named-write effects
commit the frame teardown only after a valid read; faults preserve all pending
register/flag/memory/shadow state. Flags and undefined markers are preserved.
The generated runner now dispatches alternative SS sizes for named SP writes
as well as reads,covering LEAVE after a segment load. ENTER remains unsupported.

## Comparison strings and memory SETcc (0.28 implementation)

CMPS/SCAS8/16/32 use independent address16/32,DF,source segment override for
CMPS and fixed ES destination. CMP subtraction effects define six arithmetic
flags; pointers advance only on success. F3 REPE and F2 REPNE test the newly
computed ZF after each element,not incoming ZF. Count zero avoids data access.
Each element consumes a budget step;full retirement occurs on count exhaustion
or failed ZF repeat condition. Movement-string F2 remains rejected.

`checkpoint_flags` is a first-operation generic machine effect. Machine-backed
execution remembers entry EIP/EFLAGS/undefined metadata across partial resumes;
it is included in traces and ends the run-time blocks. A fault in a later
element clears it and keeps the flags of the elements already compared, with
their count/pointer progress: the 386 pushes those flags in the #GP/#SS frame
(SingleStepTests/80386, 20 November 2026). The current Intel SDM (REP)
describes restoring the entry EFLAGS instead; until then PIL did so. Full retirement
clears it. Normal single-element CMPS/SCAS faults retain incoming state.

`effects_before_fault` (first operation, after `checkpoint_flags` if any): when
a `load`, `load_segment`, `store` or `store_segment` fails its segment or RAM
check (not `check_write_segment`), the stores staged so far and
the `write_gpr` effects of earlier tokens are made, in token order, before the
fault is returned. Other effects (bound writes, flags, EIP, segments) are not.
PUSHA/PUSHAD stage their slots from the lowest address (DI) upwards and POPA/
POPAD write each register as its slot is read, so a slot that crosses the end
of a 16-bit stack (or the SS limit) leaves the earlier slots or registers
changed and SP/ESP unchanged, as the 386 does (SingleStepTests/80386 6660, 61,
6661). ENTER with a nesting level writes BP and the copied frame pointers
pushed before a copy whose read faults (C8, 66C8). Without the token every
fault leaves memory and registers unchanged.

SETcc may now store one byte to ordinary ModRM/SIB memory,using existing PIL
conditional selection/store effects. A false predicate still stores zero and
checks permissions. Flags/markers/registers are unchanged; /0 profile restriction
and existing normalized segment/memory checks remain.

Reference: [Intel REP instruction semantics](https://www.intel.com/content/dam/www/public/us/en/documents/manuals/64-ia-32-architectures-software-developer-vol-2b-manual.pdf) (it describes entry-EFLAGS recovery for faulting REPE/REPNE CMPS/SCAS, which the 386 does not do, see above); legacy386 REP pseudocode has inverted stop-condition typos,so use its detailed step6 description for ZF termination.

## Real-mode far return and checked frame spans (0.29)

`check_segment SEG OFFSET BYTES` checks a positive literal byte span through
an incoming segment cache without reading memory. OFFSET is bv64 to reject
wraparound before narrowing to a32-bit address. SS violations use the existing
StackSegment model error; it does not deliver a guest exception frame.
`check_write_segment SEG OFFSET WIDTH` checks write permission through the
incoming segment cache and RAM/page tables, without storing or staging bytes.
OFFSET is bv32; WIDTH is 8, 16 or 32. It requires machine and memory context
and reports SS/GP/page faults as an ordinary write would. ENTER uses a byte
probe at the final SP after checking its frame pushes.

`far_branch SELECTOR OFFSET` stages a CS cache/selector and EIP update.
SELECTOR is bv16,OFFSET bv32. In real mode the new cache is the ordinary one
(limit FFFFh). In protected mode the code descriptor is read and checked by
`load_segment` (same privilege only: a conforming segment with DPL <= CPL, or
a non-conforming one with DPL = CPL and RPL <= CPL; the new selector's RPL is
CPL). Gates, TSS descriptors and RPL above CPL (a return to an outer level)
stop with InvalidContext, because they are not modelled yet. The effect
loads a V86 cache in virtual-8086 mode; an offset beyond the new limit is #GP(0).
It cannot mix with another segment update or branch. Changes commit at retire.

Original retf.pil uses these effects plus ordered SS loads and named SP writes.
CB and CA imm16 accept operand16/32 independently of SS size;the second slot
has the operand width and only its low16 selector bits are used. Cleanup is an
unsigned byte count. Both complete slots are range-checked before reading.
Flags/undefined markers stay intact;all new CPU/CS/SP effects cancel on a fault.

Image fetch bounds are anchored to the initial physical code window,not the
current logical offsets. CS aliases inside that window work after RETF;copied
code outside it remains rejected. Fixed generated images dispatch by physical
instruction address,with live logical next-IP/code limits and byte guards.
They do not gain dynamic compilation of unknown or changed instruction bytes.
Reference: [Intel80386 RET semantics](https://pdos.csail.mit.edu/6.828/2018/readings/i386/RET.htm).

## Post-update address expressions and machine status (0.30)

`read_address_after OUT REG VALUE` evaluates the supplied decoded effective
address with one bv32 GPR replaced by VALUE. Other registers are incoming
snapshots;the original expression still selects the same segment. It does not
commit a register change. Memory POP uses the post-pop ESP for its destination
and explicit SS loads at the incoming SP for its source. The complete
instruction commits at retire. A failed load,address check or store preserves
CPU/RAM/segment state. `require PREDICATE` rejects a false bv1 condition with
InvalidContext;POP uses it to reject the documented processor-family-specific
16-bit SP wrap case for ESP-based32-bit destination addressing.

`raise_unless PREDICATE VECTOR` is the architectural counterpart: a false bv1
predicate stops the instruction with `ExecError::Exception{eip,vector}` and
commits nothing, like every other fault. Vectors 0 (#DE), 5 (#BR) and 13
(#GP(0), as `ExecError::GeneralProtection` with error code 0) are
accepted; PUSHF, POPF and IRET use 13 for the V86 IOPL rule; DIV, IDIV and AAM use 0 for a zero divisor or a quotient that does
not fit, and BOUND uses 5 for an index outside its bounds. The
runner, not PIL, then delivers the exception (`crates/pil-cpu/src/interrupt.rs`): in real
mode through the IDTR table with FLAGS, CS and the faulting IP pushed, so the
handler's IRET restarts the instruction. #GP and #SS faults from segment
limit checks are delivered the same way (vectors 0Dh and 0Ch). In protected
mode the runner uses the IDT: a 286 or 386 interrupt or trap gate to a code
segment at the current level (or a conforming one), with EFLAGS, CS, EIP
and the error code pushed as words or dwords by gate size, and #DF or a
shutdown for faults during delivery. Protected-mode IRET is
isa/i386/iret_protected.pil: the same-level return, with IOPL changed only
at CPL 0 and IF only where CPL is at most IOPL.

`read_msw OUT` reads the explicit bv16 machine-status profile. MSW is retained
in Image/SegmentState and traces;PE is derived from the normalized real_mode
state. The monitor/DOS profile initializes the other bits to0010h (ET=1).
`read_msw32 OUT` reads the same status as bv32 with the modeled CR0.PG bit
in bit 31. SMSW with a 32-bit register chooses this concrete value for the
architecturally undefined upper 16 bits; word and memory forms remain bv16.
This is explicit profile configuration,not a claim about hardware reset or an
implemented FPU. SMSW stores exactly a word and preserves flags/markers.
SMSW r32 (66h with a register) writes all of CR0, PG included; 66-prefixed memory forms still write a word. LMSW,UMIP and
privilege transitions remain unimplemented. See the bounded control-register
profile below for CR0 writes.

References: Intel80386
[POP](https://pdos.csail.mit.edu/6.828/2018/readings/i386/POP.htm) and
[SMSW](https://pdos.csail.mit.edu/6.828/2018/readings/i386/SMSW.htm).

### Memory PUSH profile

The `push_memory` description implements FF /6 at 16/32 operand widths.
`read_address` and `load` read the source using the incoming address registers
and selected source segment; `store_segment 2` stages the stack write through
SS after decrementing the stack-size view of SP/ESP. No new semantic token is
required. Stores, register effects and retirement markers commit together only
after validation. A source segment override never redirects the stack store.

### Two-store and far CALL profile (0.32)

A program may stage at most 33 `store`/`store_segment` effects in total (PUSHA/PUSHAD uses eight; ENTER
with nesting level 31 uses 33). The interpreter keeps the first eight on the stack and spills the rest;
generated Rust sizes its store array to the program.
Plain `load` statements must precede the first store; `load_segment` may follow one and reads the staged bytes. Each store checks its full destination
before staging; retirement commits writes in program order only after all
instruction checks pass. Overlapping stores use the later store's bytes.
This is bounded ordinary RAM support, not MMIO or bus-atomic behavior.

`call_far` uses pointer loads, `far_call`, then two SS stores. Memory pointers contain an operand-sized offset plus a 16-bit
selector, even with a 32-bit operand size. The return frame has two operand-sized
slots, with CS above IP/EIP and a deterministic zero upper half for the wide CS
slot. SS size is independent. A contiguous full-frame check matches RETF;
split frames across stack wrap and hardware shutdown/exception delivery remain
outside this prototype. In V86 mode the call is the real-mode one.

## LES composition (0.34)

`les.pil` composes read_address, two per-field check_segment checks, two
loads, one bound GPR write and write_segment (ES, DS, SS, FS or GS). No instruction-specific
interpreter/emitter operation is introduced. The full pointer span is checked
before reading; any second-field fault prevents both staged register effects.

### Real-mode control-register profile

`read_control OUT REGISTER` reads bv32 CR0, CR2 or CR3. `write_control REGISTER
VALUE` stages one bv32 control-register write until retirement. Registers are
numbered 0, 2 and 3 for CR0, CR2 and CR3, and 8-15 for the debug registers
DR0-DR7 (MOV 0F21/0F23); other numbers and non-bv32 write values are rejected
by the PIL compiler. DR4 and DR5 reach DR6 and DR7. Writing DR7 with a
breakpoint enable (L0-G3) or GD set stops with UnsupportedControl, because
breakpoints are not modelled; other debug-register values are stored as
written. Both need CPL 0 (#GP(0) above it and in virtual-8086 mode). Incoming state is read even after a staged write, matching
other PIL effects. Missing machine state is an InvalidContext diagnostic.

The 80386 MOV forms 0F20/0F22 always transfer full 32-bit GPRs, independently
of operand/address-size prefixes. This profile accepts only register ModR/M
forms; reserved control registers, LOCK and REP are rejected. Following the
1986 Intel PRM, six arithmetic flags become undefined; PIL's concrete
undefined-flag policy clears their bits and marks them undefined. Other flags
and metadata are preserved. This is distinct from later x86 flag policies.

CR0 shares the existing MSW storage used by SMSW and FPU EM/TS checks. CR2 and
CR3 are additional machine state, included in image/cache identities, binary
backend traces and stop-log `control_registers` (ordered CR0, CR2, CR3).
They survive DOS EXEC/return as CPU state. CR2 accepts all 32 bits; CR3 accepts
aligned 4 KiB directory bases. Nonzero reserved low CR3 bits are an explicit
UnsupportedControl profile stop, not a hardware #UD or #GP claim.

CR0 writes can change PE, MP, EM, TS and ET. Setting PE enters protected
mode with every segment cache unchanged (CS keeps its real-mode cache until
a far transfer loads a descriptor); clearing it returns to real mode with the
caches kept as well. LMSW can set PE but not clear it, and keeps PG. MOV
CR0 sets and clears PG; RAM translates paged accesses through the directory
at CR3, using a translation cache (TLB) with guarded invalidation. Other
unsupported bit requests stop before any state commits. PG=1 with PE=0
produces GeneralProtection. Control-register access from V86 mode or at
CPL above 0 produces GeneralProtection. Recognizing a page fault records
its faulting linear address in CR2. See the
[CPU memory implementation](../crates/pil-cpu/src/memory.rs) and
[interrupt delivery](../crates/pil-cpu/src/interrupt.rs) for exact semantics.

Reference: Intel 80386 PRM
[MOV special registers](https://people.freebsd.org/~jhb/386htm/MOVRS.htm),
[system registers](https://www.ardent-tool.com/CPU/docs/Intel/386/manuals/prref386/s04_01.htm).
