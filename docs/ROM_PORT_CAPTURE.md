# ROM OUT-port capture and 80386 validation

PIL's headless ROM runner can save the raw bytes written by the guest to a
specified 16-bit I/O port. Capture is optional and passive: it does not
replace the port's normal emulated device behaviour. Existing ROM runs and
the E9h debug-port stdout stream behave as before.

```powershell
.\target\release\pil.exe --run-rom .\test386.asm\test386.bin --steps 100000000 `
    --capture-port 0xE9 --capture-file .\test386-EE-output.txt
```

The capture file is written with a buffer and flushed even if the ROM stops
with a monitor error or runs out of budget. Only **byte-sized OUT**
instructions are recorded; IN instructions and port writes of other widths
are not recorded. The output is raw bytes without PIL's ROM report, diagnostic
POST messages or other host output. The path **must not exist**: PIL refuses
to overwrite an existing capture or reference file. Remove or rename a
previous run's output before retrying. `--capture-port` and `--capture-file`
must be supplied together. Capture is scoped to the current ROM run and does
not affect a DOS session or a different thread.

## test386.asm EE reference comparison

The upstream `test386.asm` ROM emits POST diagnostics to the configured
`POST_PORT`. Its POST `EEh` stage **does not assert arithmetic correctness**:
you must compare its ASCII output to the upstream reference separately.

In `test386.asm/src/configuration.asm`, use:

```asm
POST_PORT equ 0x190
OUT_PORT equ 0xE9
LPT_PORT equ 0
COM_PORT equ 0
ROM128 equ 1
TEST_UNDEF equ 0
CPU_FAMILY equ 3
```

Rebuild after changing `OUT_PORT`. The user-tested Windows configuration
builds the upstream ROM with NASM under WSL:

```powershell
Push-Location .\test386.asm
wsl make
Pop-Location
cargo build --release --locked
.\target\release\pil.exe --run-rom .\test386.asm\test386.bin --steps 100000000 `
    --capture-port 0xE9 --capture-file .\test386-EE-output.txt
wsl diff --strip-trailing-cr -u test386.asm/test386-EE-reference.txt test386-EE-output.txt
$LASTEXITCODE  # 0 = identical after ignoring CRLF differences
```

A clean reference comparison is a separate acceptance criterion from POST
`FFh`. If a run stops at its final `HLT` with IF=0 after POST `FFh`,
that is the ROM's terminal halt, **not** by itself a CPU test failure.
Keep the original output file and the exact binary hash with the validation
record.

## Recorded baseline before adding capture

The 15 December 2026 manual run reached all POST stages up to `FFh`,
executing **76,119,674 guest instructions** in **76,135,800 PIL steps**.
The host monitor stopped at the ROM's final `HLT`. This was a completion
result, not a reference comparison:

| Item | Status |
| --- | --- |
| 80386 extended 128 KiB ROM reaches POST FFh | Verified in manual run |
| 80386 EE ASCII arithmetic/flags reference equality | **PASS**, 16 Dec 2026: `diff --strip-trailing-cr -u` exit code `0`, corrected ROM SHA-256 recorded below |
| 486-specific instructions/privilege semantics | Not covered by this run |
| x87 floating-point instruction accuracy and exceptions | Not covered by this run |

The operator reported `ROM128=1`, `TEST_UNDEF=0`, `LPT_PORT=0`,
`COM_PORT=0`, and `OUT_PORT=0` for that run, so there was **no EE ASCII
capture** in the successful baseline.

| Revision | Identifier reported by operator |
| --- | --- |
| PIL dev HEAD, 16 December 2026 | `541debcf9476a2c32b0af7346f29e90a70430e81` |
| test386.asm HEAD | `cfd052d1e64d5375dea5a681c1eadeed64ceda2c` |
| test386.bin SHA-256, with `OUT_PORT=0` | `2BBE69EB201CE9E2085A7D7F72573F9BCF29B13AD6B8FD8EE44B356128CA499D` |

**Do not reuse the old binary hash** after changing `OUT_PORT` and
rebuilding. Record the new hash alongside EE comparison output.

## 16 December 2026: operator-reported EE comparison

The first capture contained only 33 bytes because the configuration had
`POST_PORT=0xE9` and `OUT_PORT=0`. That captured binary POST-stage codes,
not the EE arithmetic text. The operator then corrected the assignments,
rebuilt the ROM, and ran:

```powershell
wsl diff --strip-trailing-cr -u `
    test386.asm/test386-EE-reference.txt `
    test386-EE-output.txt
```

The operator repeated the comparison and recorded **`$LASTEXITCODE = 0`**
with no diff output. This establishes that the captured ASCII arithmetic
and status-flag results **match the upstream EE reference after CRLF
normalization** for the configured 80386 test vectors.

Corrected ROM `test386.bin` SHA-256 (16 December 2026):

```
28035E594CA78009CD4C12F34ECE1C7C81B7857E0EBD539EC5A071163FB0EA21
```

This hash identifies the binary with `POST_PORT=0x190` and
`OUT_PORT=0xE9` used for the successful EE comparison, as reported by the
operator. The capture file's own hash and the corrected run's POST trace
were not recorded in the supplied terminal output.

The earlier recorded **76,119,674 instruction** POST-`FFh` completion
used the different `OUT_PORT=0` ROM image. Do not combine its instruction
count or hash with the corrected build without a new log.

This result does **not** certify all 80386 instructions or all possible
operands, and is not evidence for 486-only extensions or x87 correctness.
