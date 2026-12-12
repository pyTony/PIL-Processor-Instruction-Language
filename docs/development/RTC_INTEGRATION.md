# RTC interrupt integration — 12 December 2026

The shared RTC now connects to the execution loop and CMOS ports. It supports
Status A rate selection, Status B PIE/UIE/SQWE, periodic/update-ended flags,
Status C read-to-clear and slave PIC line 0 (IRQ8). Enabling an already latched
PF/UF asserts IRQF; disabling its enables releases IRQF without clearing PF/UF.
SET clears UIE. These register rules follow the
[MC146818A datasheet, registers B/C](https://www.scs.stanford.edu/23wi-cs212/pintos/specs/mc146818a.pdf#page=15).

The DOS/boot execution loop polls RTC at its existing 256-step timer boundaries
and while halted. Native blocks and REP batches already stop at these boundaries.
The RTC shares the DSP's monotonic PIT-clock sample. A cached PIT deadline skips
wide event arithmetic until an event is due; there is no RTC tick per instruction.
Clocked CMOS data accesses also synchronize events before reads or writes.
Guest reads of CMOS 0Ch clear flags and release the RTC pin; PIC acknowledgement
and EOI remain independent. IRQ8 delivery respects IF, STI/SS shadows, PIC masks,
priority and in-service bits, uses the configured slave vector and goes through
the same real/protected interrupt delivery as other hardware IRQs. An enabled RTC
also lets host-clock HLT sleep until a hardware interrupt wakes the CPU.

Clockless sessions retain deterministic poll ticks (1024 polls per synthetic
second; periodic rates above 1024 Hz coalesce to one event per poll). They are
not wall-clock timing. Host-clock late samples coalesce elapsed events into the
single hardware flag/request latch. UIP timing, alarm interrupts, binary/12-hour
clock modes and a physical SQW output remain unsupported. Raw ROM execution
retains its existing separate execution policy.

Original tests cover the exact deadlines, rate/divider changes, latched enables,
CMOS clearing, independent PIC acknowledgement, repeated guest IRQ handlers,
IF/masks/shadows, update-ended wakeup, HLT, delivery faults and a remapped
protected-mode IDT frame/IRETD. Local Windows full workspace library tests passed
1,296 tests (2 ignored) on upstream dev including the absent-printer fix.
No guest OS boot or performance improvement is inferred from those tests.
