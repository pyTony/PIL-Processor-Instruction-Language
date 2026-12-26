# Install two DOS and two Win32 programs as host applications

These examples use the repository's DOS factorial and recursive Fibonacci
programs and two original Win32 console filters. UPPER converts ASCII lowercase
letters to uppercase. ROT13 rotates ASCII letters by 13 places. Both read
standard input until EOF and preserve nonletter bytes.

## Build and install

Use the dev checkout on x86-64 Linux with Rust, Python 3, a C linker and GNU
binutils. Confirm that `ld -V` includes `i386pe`. Run from the repository root
with a fresh output directory. The compact profile reduces build space.

```sh
set -eu
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked --package pil --features compact-interpreter
sh programs/win95/filters/build.sh
dest="$PWD/../native-apps"
for input in programs/dos/FACTOR.COM programs/dos/RECURFIB.COM target/filters/UPPER.EXE target/filters/ROT13.EXE; do
    python3 tools/compile_application.py --pil --engine target/debug/pil \
        --runtime target/debug/libdine.so --output-dir "$dest" "$input"
done
cd "$dest"
```

The assembler and linker produce two 32-bit Windows console executables
targeting subsystem 4.0 with KERNEL32 imports. The PIL compiler translates
guest blocks to Rust and invokes rustc for the host. Keep all four
`Native_*` executables beside the single `libdine.so`. The JSON records
identify inputs and hashes. The original guest files are unnecessary at
launch. Dine still supplies OS services and fallback execution, so these
runs do not establish complete native instruction coverage.

## Check the installation

Run inside the installation directory. The observed Linux results are shown
in comments.

```sh
./Native_FACTOR 5 | tail -1       # 5! = 120
./Native_RECURFIB 10 | tail -1    # 10 = 55
echo 'Hello PiL!' | ./Native_UPPER  # HELLO PIL!
echo 'Hello PiL!' | ./Native_ROT13  # Uryyb CvY!
```

Both filters also passed byte comparisons with 0, 1, 1024 and 3100 bytes of
ASCII input. These checks exercised PIL on Linux. Windows 95 itself and
Android were not tested. For a Windows 95 guest test use the two original
EXEs from `target/filters` with redirected input. For another host, rebuild
the native apps and Dine for that host. To uninstall, remove the dedicated
installation directory after checking it contains no unrelated files.
