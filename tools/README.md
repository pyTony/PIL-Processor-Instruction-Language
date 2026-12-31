# PIL tools

Start with **launcher/PILlauncher.cmd** on Windows or
**python launcher/pil_launcher.py** from the repository root. For a first build, use **build.ps1** in PowerShell
or **build.sh** in a POSIX shell.

Standalone checks live in [tests/integration](../tests/integration/).
The [CI tests](../tests/ci/) cover automation and the [GUI tests](../tests/gui/)
cover frontends. See the [tools audit](../docs/development/TOOLS_AUDIT.md)
for cleanup decisions.

## Launch and manage guests

| File | Purpose |
| --- | --- |
| `PILlauncher.cmd`, `pil_launcher.py` | Compatibility entry points forwarding to the canonical [launcher directory](../launcher/README.md). |
| `pil_launch_settings.py` | Read tile defaults, validate one-time hardware and drive choices, and start the optional browser proxy. |
| `pil_snapshots.py` | Read saved media metadata for the launcher. PIL restores the machine state. |
| `PILdos.vbs`, `PILdos.sh` | Start PIL DOS setup on Windows or Linux and Termux. |
| `PILboot.vbs`, `PILboot.sh` | Boot an OS image in the native console with the supplied boot options. |
| `PILmedia.cmd`, `PILmedia.vbs` | Open the native software catalog on Windows. The VBS wrapper hides the host console. |
| `PILimages.cmd` | Open the disk browser with the FreeDOS Lite command interpreter. |
| `freedos.cmd` | Start a FreeDOS session in the Python terminal on Windows. |
| `dos_terminal.py` | Display a DOS session in Tk and provide the Python session API used by scripts. |
| `termux_web.py`, `termux_web.html` | Serve and display the local browser frontend for Android and Termux. |
| `download_software.py` | Download catalog entries and optionally unpack them. |
| `install_env.py` | Inspect installation media, install guest environments and verify the resulting files. |

## Build, debug and clean

| File | Purpose |
| --- | --- |
| `build.ps1`, `build.sh` | Build PIL in debug or release mode with Cargo. |
| `build_termux.sh` | Build on memory-constrained Android devices through Termux. |
| `PILbuild.cmd`, `runtime_startup.py` | Check whether the CLI or Dine library needs rebuilding before startup. |
| `PILclean.cmd`, `clean_runtime.py` | Remove stale builds, synchronize Dine libraries and manage PATH. Preview with `PILclean --dry-run`. |
| `compile-dos.cmd`, `compile-dos.sh`, `build_dine.py` | Bundle guest bytes in a small launcher that uses the shared Dine library. |
| `pilc.cmd`, `compile_application.py` | Compile DOS COM/MZ, static Linux i386 ELF32 or Win32 x86 PE32 applications against the shared runtime. See [supported formats](../docs/NATIVE_APPLICATIONS.md). |
| `debug.ps1`, `debug.sh` | Build PIL and start or check the debugger frontend. |
| `pil_debugger.py` | Inspect execution through the Tk interface to PIL's debugger service. |

## Create desktop shortcuts

| File | Purpose |
| --- | --- |
| `makeshortcut.py` | Create the PIL DOS setup shortcut. |
| `makecpmshortcut.py` | Locate CP/M media and create a shortcut to the interactive shell. |
| `make_os_shortcuts.py` | Discover OS images and create boot shortcuts with optional custom disk pairs. |
| `make_retro_shortcut.py` | Create a shortcut to the Retro software browser. |
| `PILdos.ico`, `PILdos.png`, `PILcpm.ico`, `PILcpm.png` | DOS and CP/M shortcut icons. |
| `PILkolibri.ico`, `PILkolibri.png`, `PILlinux.ico`, `PILlinux.png` | KolibriOS and Linux shortcut icons. |

## Measure performance

| File | Purpose |
| --- | --- |
| `bench.ps1`, `bench.sh` | Time interpreter runs with or without the decode cache. |
| `compare.ps1`, `compare.sh` | Compare execution backends over repeated benchmark runs. |
| `bench_native_application.py` | Time a DOS program under Dine and its native application build. |
| `bench_native_codegen.py` | Measure generated loop performance at different Rust optimization levels. |
| `mandelbrot.ps1`, `mandelbrot.sh` | Render Mandelbrot images and optionally compare backend output. |
| `native_android_proof.sh` | Emit, build and run the native code demonstration on ARM64 Android. |
| `plot_perf.py` | Turn a console performance CSV into an SVG chart. |

## Generate guest fixtures

| File | Purpose |
| --- | --- |
| `dos_fixture.py` | Assemble bytes, resolve labels and produce matching NASM text for DOS examples. |
| `build_ansi_mandel.py` | Generate the ANSI Mandelbrot COM program. |
| `build_hello.py` | Generate the monitor hello program that writes to port E9h. |
| `build_mz_demo.py` | Generate a relocated MZ executable that demonstrates command arguments. |
| `build_numeric.py` | Generate integer arithmetic examples for the monitor. |
| `build_recursive_fib.py` | Generate the recursive Fibonacci COM program and NASM source. |
| `build_selftest.py` | Reproduce the monitor self-test image. |
| `dos_program_versions.py` | Maintain the hash list used to identify versions of bundled DOS programs. |

## Check and deliver builds

| File | Purpose |
| --- | --- |
| `check_build_warnings.py` | Run Cargo and fail on compiler warnings. |
| `check_layers.py` | Check dependency boundaries between machine, BIOS and higher layers. |
| `check_portable_paths.py` | Find machine-specific host paths in project files. |
| `check_program_specific.py`, `program_specific_allow.txt` | Check that shared code stays guest-independent and document permitted interface names. |
| `ci_changes.py` | Select CI jobs from changed paths. |
| `ci_report.py` | Summarize GitHub Actions step results. |
| `update_sha256sums.py` | Generate or check the tracked-file checksum manifest. |
| `export_runtime.py` | Produce the runtime source tree for delivery. |
| `runtime_filter/src/main.rs` | Strip development-only Rust items during export. |
| `runtime_filter/Cargo.toml`, `runtime_filter/Cargo.lock` | Define the Rust filter package and pin its dependencies. |
| `package.py` | Package a native release with user documentation. |
| `verify_runtime.py` | Check exported source and native packages using disposable guests. Both delivery commands import this module. |

## Build an MCC Linux guest

For an [installed MCC system](../docs/BOOT.md), choose **MCC Linux 1.0**
in PIL Launcher. It loads the kernel from `images/mcc-1.0/nocdboot`
and attaches `images/mcc-1.0/hd40.img` as the writable hard disk.
At `boot:` enter `ro root=301`, then log in as `root`.

The [mcc](mcc/) directory contains a Termux build script, guest commands
and input sequences for the boot probe.

| File | Purpose |
| --- | --- |
| `mcc/build-termux.sh` | Build and exercise an MCC Interim Linux disk image. |
| `mcc/install.txt` | Install MCC onto an empty guest disk. |
| `mcc/gcc.txt` | Install GCC 2.5.8 in the guest. |
| `mcc/mandel.txt` | Compile and time the Mandelbrot program. |
| `mcc/ustar_repack.py` | Repack archives for the guest's older extraction tools. |
| `mcc/svgabld.sh`, `mcc/svgalib.txt` | Build svgalib and its graphics programs in the guest. |
| `mcc/vgatest.txt` | Exercise two VGA modes and capture their output. |
| `mcc/vgamand.txt` | Time VGA Mandelbrot rendering in both modes. |
