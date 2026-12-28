# Native application checks

`tests/integration/verify_native_application.py --engine PATH --runtime PATH` builds original
COM/MZ fixtures, deletes their temporary source executable files, then runs the
native outputs against Dine. It verifies expected output and exit status, zero
interpreted instructions for these fixtures, and command-tail behavior. The
Rust tests compare CPU, segment, memory and output state after small slices,
including initial relocation, calls, REP progress and file-loaded code.

`tools/bench_native_application.py` times a native application against its
original on Dine: both run the same command line in a fresh folder with the
same files, through the same session protocol, to the program's exit. Start
up, window and key waits are left out on both sides. It reports the median
run-loop time, guest instructions, and how many retired natively.

```powershell
python tools/bench_native_application.py --original path/to/TPC.EXE --native path/to/Native_TPC.exe --support path/to/TURBO.TPL --source BIG.PAS --args BIG.PAS --runs 5
```

The local Pascal IDE acceptance test takes user-supplied binaries and libraries:

```powershell
python tests/integration/verify_turbo_pascal.py --tp-bin path/to/compiler/bin --native-executable path/to/Native_TURBO.exe
```

It creates a fresh folder containing support libraries and an original Pascal
source, with no original IDE executable. It edits and saves that source, performs
two compile/run/return cycles, checks `5050`, and requires a clean exit. Evidence
and scratch files remain under `target/pascal-acceptance/`. Third-party programs
and resources are not included in the repository or CI.
