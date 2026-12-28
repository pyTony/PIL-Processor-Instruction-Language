# Moving guest services to Dine incrementally

## 1. Discover the interface (implemented)

Keep a booted OS in charge of its processes, drivers and user interface.
Guest additions may ask which operations Dine can perform. The default
path remains ordinary guest execution. Discovery alone enables no service,
adds no device to Device Manager and changes no save-state fields.

Use the existing synthetic VGA function (vendor FFFE, device 5049).
Check PCI status bit 4, follow the capability list from config offset 34h
and find vendor capability 09h with signature DINE. Bound traversal to 48
aligned entries within 40h..FCh and check the payload fits. The first
implementation uses offset 40h. All fields are little-endian and read-only.

| Relative offset | Bytes | Meaning |
|---|---:|---|
| 00h | 1 | Vendor capability ID 09h |
| 01h | 1 | Next pointer, currently zero |
| 02h | 1 | Length including header, 16 |
| 03h | 1 | Reserved, zero |
| 04h | 4 | ASCII DINE |
| 08h | 4 | Major in high word, minor in low word, 00010000h |
| 0Ch | 4 | Available features, currently zero |

A guest must ignore unknown feature bits. An absent, truncated or
incompatible interface leaves guest drivers in control. No guest pointers,
DMA, new ports, IRQs, file access or clipboard access are involved.
The VGA location is a discovery anchor for the prototype. If another
graphics adapter replaces it, design independent discovery before switching.

### Verify with a disposable boot image

The dev checkout includes both probe binaries. From the project root
in PowerShell, test without attaching an installed disk.

```powershell
cargo build --release --locked
.\target\release\pil.exe --boot-probe .\images\probe.img --steps 5000
```

On Linux use `target/release/pil --boot-probe images/probe.img --steps 5000`.
To regenerate both binaries with GNU x86 binutils, run
`sh programs/dine/build.sh`. Only intermediate objects go to `target/dine`.
Run `cargo test --locked -p pil-bios --lib` for PCI regression coverage.

Expect `DINE 1.0 - discovery only, no services enabled`. Older PIL builds
print `DINE absent - use guest drivers`. A budget stop is normal because
the boot sector idles after printing. No hard disk is required.

The same source builds `programs/dine/DINE.COM` for DOS booted on a 386+
with PCI BIOS. Run it at a real-mode prompt. Standalone DOS sessions or
Windows DOS boxes can hide the PCI BIOS. The boot image is the reference
test. The Rust suite also checks CF8h/CFCh, subword reads, write protection
and reset. The guest probe only reads configuration through INT 1Ah.

## 2. Measure display work (implemented)

Use the [console monitor and CSV graph](../DOS_CONSOLE.md#save-and-graph-a-performance-run)
for Windows or X11. Record idle desktop, scrolling and dragging at fixed
guest resolution, CPU speed and host window size. Compare the same activity
over equal intervals. Check frame submissions, unchanged skips, RGB bytes
and conversion and submission costs. Input bursts are timed until the next
submission. This measures neither physical presentation nor guest causality.
The CSV reports interval means and maxima, so individual-event percentiles
would require additional instrumentation.

## Proposed next changes, each independently testable

3. **Prove one bounded request.** Specify an opt-in transport with a
   version, request ID, completion status and reset rules. Start with a
   synchronous query of active mode, pitch and surface generation. Use
   fixed-width fields, no host pointers. Reject malformed or stale requests
   before any side effects. Keep feature bits clear until both ends work.
4. **Accelerate one operation.** Implement solid rectangle fill on the
   active packed-pixel framebuffer in shared Rust code. Check mode, pitch,
   bounds and arithmetic overflow. Update canonical VRAM and existing
   dirty tracking. Compare every byte, including padding and guard regions,
   against software draws. Test save/restore, mode switches and disabled
   service. Retry in guest software only on an explicit no-effect response.
5. **Connect one guest.** Exercise the operation from a DOS VBE test first.
   On a disposable Win95 image add a driver adapter for eligible fills.
   Keep the original path for unsupported operations. Compare the same
   workload with the service on and off, including reboot and rollback.
   ReactOS and Linux can use separate adapters against the same protocol.
6. **Share the backend with application mode.** Route compatible GDI
   operations from standalone PE applications to the same primitives.
   Keep HWNDs, callback dispatch and message ownership within one runtime.
   Only move a group of APIs together once shared state and fallback
   semantics have tests. GPU backing can follow measured demand.
