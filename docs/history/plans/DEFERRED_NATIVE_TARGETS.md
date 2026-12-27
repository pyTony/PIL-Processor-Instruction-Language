# Deferred native targets

> **Archived 27 December 2026.** The [active cross-OS plan](../../development/CROSS_OS_NATIVE_TARGETS_PLAN.md)
> covers the current loader and packaging work.

These proposals depend on additional application interfaces, platform
integration or ISA support in the wrapper. Step numbers refer to the
original roadmap. Platform descriptions below are design goals.

### Step 3: Host-independent Win16 (`NE`) personality

- Add `src/win16_ne.rs` (`GuestOs::Win16Ne`) with a 16-bit `NE` segment loader,
  protected-mode LDT selectors, and ordinal thunks for `KERNEL`, `USER`, and
  `GDI` routed onto Dine's portable Rust Win32 + framebuffer/input layer.
- Unlike Win64-only solutions (such as WineVDM, which delegates directly to the
  host Windows OS's Win32 DLLs), this runs the same Win16 binaries — including
  legacy 16-bit installers — on Windows 11, Linux, macOS, and Android.
- Reuse optional `win16/` libraries extracted by
  `tools/install_env.py --include-win16`.

### Step 5: Standalone plain Android (`.apk`, no Termux)

Plain Android enforces SELinux/W^X (no executing arbitrary binaries from user
storage) and has no X11 server. Running without Termux requires four pieces:

1. **Shared libraries in `jniLibs/arm64-v8a/`** (plus optional `armeabi-v7a` /
   `x86_64`): cross-compiled `libdine.so` (without desktop `x11`/Win32 GDI) and
   a tiny **`libpilapp.so`** (`cdylib`) holding the AOT `run_compiled` blocks
   instead of a standalone executable.
2. **Android frontend** (counterpart to `src/dine_window.rs` and
   `src/dine_x11.rs`):
   - Video: blit Dine's RGB framebuffer to `ANativeWindow` / `SurfaceView` (or an
     OpenGL ES textured quad).
   - Input: touch-to-mouse, IME/hardware keyboard mapping, minimal overlay bar
     for `Esc`/`Ctrl`/`Alt`/keyboard toggle.
   - Audio: AAudio (or `AudioTrack`) sink for PC speaker, SB16, and `winmm`.
3. **Minimal `Activity` host** running `pil_run_application_v1` / `dine_run` on
   a background thread, unpacking bundled guest assets into `context.filesDir`
   on first launch, and pointing `PIL_WIN32_DLL_PATH` / `PIL_LINUX_SYSROOT` /
   DOS `C:` there.
4. **PC-side APK packager** combining a prebuilt shell template, `libdine.so`,
   `libpilapp.so`, and bundled app/env assets using `aapt2`/`zipalign`/
   `apksigner`.

### Step 6: Additional ISAs / OSes on the same boundary

- Extend `PILIMG02` / `pil_run_application_v1` to additional ISAs described in
  `pil-ir` (for example Z80 CP/M `.COM` applications with BDOS/BIOS in the
  shared library) without changing the host wrapper contract.
