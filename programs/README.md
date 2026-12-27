# Running the examples

Run these commands from the repository root with Rust, Cargo and Python 3.
Use `python3` if that is how your system names Python.

## DOS programs

The files in [dos/fixtures](dos/fixtures/) ending in `.com.hex` or `.exe.hex` contain complete
programs as pairs of hexadecimal digits. Each EXE includes its MZ header.
[unhex.py](unhex.py) decodes the bytes and refuses to replace an existing file.
Reuse the decoded files for later runs, or choose new output names after edits.

```sh
cargo build --locked -p pil --bins
python programs/unhex.py programs/dos/fixtures/hello.com.hex target/hello.com
python programs/unhex.py programs/dos/fixtures/hello.exe.hex target/hello.exe
cargo run --locked -p pil -- --dos-probe target/hello.com target/hello.exe
```

Both programs print `Hello, DOS!` and exit with code 0. The probe should
report `SUMMARY imported=2/2 exited=2`.

To see the 128 × 128 VGA image on Windows, run the following and press a key
to exit. On Linux with X11, add `--features x11` before Cargo's `--` separator.

```sh
python programs/unhex.py programs/dos/fixtures/mandel13.com.hex target/mandel13.com
cargo run --locked -p pil -- --dos-console --window target/mandel13.com
```

The [8 × 8 fixture](dos/fixtures/mandel13-small.com.hex) lets a test check every
pixel quickly. Run it with `cargo test -p pil mandelbrot_guest_writes_pixels`.

## Monitor programs

[loop.hex](loop.hex), [factorials.hex](factorials.hex), [selftest.hex](selftest.hex)
and [hello.hex](hello.hex) run in the monitor. The monitor uses different
I/O from DOS. The [Mandelbrot template](mandelbrot.hex) uses little-endian
32-bit parameters for the image size, iteration limit and Q12 coordinate step.
Cargo includes these text files at build time. Run Cargo again after edits.

```sh
cargo run --locked -p pil -- --selftest
cargo run --locked -p pil -- --mandelbrot 32 16
cargo run --locked -p pil -- --compare-mandelbrot 32 16
```

The renderer writes BMP, PGM and a report under `target/mandelbrot/32x32-i16/`.

## Archives and disk images

Use the separate `pil-files` executable built alongside `pil`. Substitute your
archive name and choose a new destination directory.

```sh
cargo run --locked -p pil --bin pil-files -- --help
cargo run --locked -p pil --bin pil-files -- --dos-list --all sample.zip
cargo run --locked -p pil --bin pil-files -- --dos-extract sample.zip unpacked
```

## Tests and benchmarks

```sh
cargo test --locked -p pil --lib
cargo test --locked -p pil --lib backend_proof_ -- --ignored
cargo test --locked -p pil --lib benchmark_ -- --ignored
cargo bench --locked -p pil --bench execution -- interpreter 10000 5
cargo bench --locked -p pil --bench execution -- interpreter 10000 5 --uncached
cargo bench --locked -p pil --bench execution -- cpu 10000 5
cargo bench --locked -p pil --bench execution -- compare 10000 5
```

The benchmark arguments are iterations and measured samples. The comparison
checks the full traces before timing. For generated source inspection,
`python tools/bench_native_codegen.py --emit-only` uses [native_loop.rs](native_loop.rs).
On Termux, `sh tools/native_android_proof.sh --emit` uses [native_suite.rs](native_suite.rs).

For exhaustive CPU and backend tests, set `$env:PIL_FULL_TESTS='1'` in
PowerShell or `export PIL_FULL_TESTS=1` in a POSIX shell before the test
commands. Set it to `0` to return to the shorter runs. CI selects exhaustive
coverage when the root package version changes or a full run is requested.
