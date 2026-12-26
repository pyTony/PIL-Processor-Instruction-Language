# Credits and provenance

PIL and Dine (including the `.pil` ISA descriptions, CPU core, PC devices, BIOS, OS compatibility layers, and tooling) were developed for this project with AI assistance.

- **No third-party OS media, ROMs, BIOS images, or proprietary DLLs are bundled.** Supply your own images and software locally.
- **No project-wide distribution license has been selected yet.**
- **External crate dependencies:** locked in `Cargo.lock` (`crossterm` for terminal I/O; optional `x11rb` for the X11 window backend on Linux/Termux).
- **Architecture references:** Intel 80386/IA-32 Programmer's Reference Manuals, OSDev/FreeDOS documentation, Microsoft PE/COFF and FAT specifications, Linux i386 `int 0x80` ABI documentation, and Zilog Z80/Z180 documentation. Reference-only use; no manual text or third-party emulator source is imported.
- **Delivery integrity:** `DELIVERY.json` records the exact `dev` source commit and version for this `main` export, and `SHA256SUMS` records the SHA-256 hash of every exported file.

Detailed historical documentation, development logs, design plans, verification suites, and third-party acknowledgments are archived on the [`dev` branch](https://github.com/pyTony/PIL-Processor-Instruction-Language/tree/dev) under `docs/history/archive/`.
