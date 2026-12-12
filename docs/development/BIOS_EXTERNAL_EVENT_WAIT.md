# Optional BIOS external-event wait — 12 December 2026

INT 15h/AH=41h is the optional Convertible/PS/2 external-event wait service.
The condition can refer to an ES:DI byte or a DX I/O port, with a BL timeout.
Support is advertised by bit 3 of the first AH=C0h feature byte
([RBIL](https://fd.lod.bz/rbil/interrup/bios/1541.html)).

The shared AT BIOS does not advertise this service or implement its waits.
Calling it now returns the AT unsupported-function response, CF=1 and AH=86h,
instead of stopping execution. AL, upper EAX, other registers, other flag bits,
RAM, RTC and segment state are preserved. CF becomes defined. No caller-supplied
memory/port operand is accessed, no timeout is scheduled and no host wait occurs.
This follows the existing BIOS profile for unavailable optional services.

Original tests check exact expected CPU state for memory/port conditions,
reserved condition bits and both incoming carry values with an invalid address
and device port. A guest fixture verifies carry propagation through INT/IRET
and continuation after the BIOS call. This is a generic BIOS response; it does
not implement an operating-system-specific boot workaround or event waiting.
