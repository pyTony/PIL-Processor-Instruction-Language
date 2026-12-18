# Inspecting DOS programs

Use `pil --dos-probe --steps 100000 PROGRAM` to run a bounded probe.
Supply one or more COM or MZ program paths, disk images or ZIP archives.
Use `pil --dos-list IMAGE` to inspect container entries first.

Read the stop reason and captured output for each program. A successful
import means the loader accepted the executable. A step limit can also
indicate an input wait or a long-running program. Use `pil --dos-console`
for an interactive run or `pil --debug-service --dos PROGRAM` to inspect
the program one instruction at a time.

The final summary counts imports and exits. Programs can write directly
to video memory, so captured text can be empty even when a program draws
on the screen. See the [container guide](CONTAINERS.md) for supported formats.
