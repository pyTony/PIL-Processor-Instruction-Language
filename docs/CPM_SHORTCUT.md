# PIL CP/M desktop shortcut

Build the interactive CP/M runner from the repository root:

```sh
cargo build --release -p pil-z80 --example pil_cpm
```

Then create the shortcut:

```sh
python tools/makecpmshortcut.py
```

The creator checks for `target/release/examples/pil_cpm` (or the debug
counterpart) before writing shortcuts. Set `PIL_CPM_ENGINE` to use an executable
at another path.

The shortcut opens the interactive CP/M 2.2 shell and mounts the persistent
`cpm_disks` directory in the repository as its disk root. The creator initializes
`cpm_disks/A/0` if needed. Put `.COM` files in that folder to make them visible
on drive `A:`, user area 0. Additional drive folders and user areas can be
created using the layout documented in [Z80_CPM.md](Z80_CPM.md).

On Windows it creates `PIL CP-M.lnk` on the Desktop. On Linux it creates
`PIL CP/M` in the application menu and, when a Desktop folder exists, on the
Desktop. On Termux it also creates `~/.shortcuts/PIL CP-M` for Termux:Widget.

The shortcut uses the bundled PIL CP/M icon (`tools/PILcpm.ico` on Windows, `tools/PILcpm.png` on Linux and Termux).
If the repository is moved, rerun the creator to refresh its absolute paths.
