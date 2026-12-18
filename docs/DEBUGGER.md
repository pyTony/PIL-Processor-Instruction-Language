# Debugging a program

Run `pil --repl --load PATH` to load a raw binary or a hexadecimal text file.
Use `pil --repl` to start without a program and enter `load PATH` later.
The source launchers `sh tools/debug.sh PATH` and `./tools/debug.ps1 PATH`
build PIL before opening the file. The native package provides `debug.sh`
and `debug.ps1` beside the executable.

For a DOS COM or MZ executable, choose **Open program** in the Python debugger
or use `pil --debug-service --dos PATH` for the line-oriented JSON service.
The service also accepts `--load PATH` for raw input. DOS programs run with
the DOS loader, their own PSP, and the shared BIOS and device services.

## First session

Load a raw program and enter the following commands one at a time.

```text
list
regs
pil
step
regs
```

Use `break ADDRESS` with an instruction boundary from `list`, then `run 1000`.
Continuing skips the current breakpoint once. `reset` restores the initial
program and keeps breakpoints. The raw monitor loads at offset 0x100 in
4096 bytes of RAM. Its default address and operand sizes are 16 bits.
IN and OUT on port 0xe9 use the serial queues. HLT stops the monitor.

## Commands

| Command | Purpose |
|---|---|
| help | List commands |
| load PATH | Load a raw binary or `.hex` file, 1..3840 guest bytes; paths contain no spaces in the REPL |
| list [COUNT] / list ADDRESS COUNT | Show bytes, operands and branch targets; default16, max256; * marks EIP |
| pil | Show current instruction's PIL token translation, stepped token values, and affected memory cell |
| step / s | Execute one instruction, ignoring its breakpoint |
| pilstep / ps | Step one PIL token within the current instruction, retiring on the final token |
| run [N] / continue [N] / c [N] | Run up to N completed steps; default 100, maximum 10,000 |
| regs / flags / eip | Inspect state; ? marks undefined flag results |
| set eax VALUE, etc. | Set a 32-bit general register, eip or eflags |
| break ADDRESS / delete ADDRESS / breaks | Set/remove/list breakpoints |
| reset | Restore initial CPU/RAM, clear serial queues/history; retain breakpoints |
| mem ADDRESS [COUNT] | Inspect 1..256 bytes, default 16 |
| mem8 / mem16 / mem32 ADDRESS [COUNT] [hex/dec] | Dump 8/16/32-bit values plus printable ASCII; count is values |
| poke ADDRESS HEX... | Write 1..256 bytes after checking the entire chunk |
| protect ADDRESS COUNT | Make a RAM interval read-only until reset |
| serial status | Show RX/TX queue state |
| serial rx HEX... | Queue guest input, for example 41 00 ff |
| serial tx | Drain output bytes as hex |
| serial clear | Clear RX and TX queues |
| quit / exit | Leave the debugger |

Numbers use decimal or 0x hexadecimal. Serial and poke byte tokens use
hexadecimal. Register names for `set` are case-insensitive.
