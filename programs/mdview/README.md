# MDView for DOS and Windows 95

Copy the guest files and README.MD into one directory. All three readers
open README.MD by default or accept one filename. Use a short DOS name.

- DOS 386 or later: `MDVIEW.COM README.MD | MORE` for one screen at a time.
- Windows 95 console: `MDTEXT.EXE README.MD | MORE`.
- Windows 95 desktop: open `MDWIN.EXE` with that directory as the working
  directory, or pass a filename. The frame title should read
  **PIL Markdown Viewer**. The read-only EDIT child holds the document.
  Check resizing, Page Down, Ctrl+Home, selection and closing in a guest.

The shared viewer handles a small Markdown subset. It underlines ATX
headings, removes double-star emphasis markers, displays link labels,
skips image-only HTML table rows, preserves fenced code and wraps at 76 columns. It does not navigate links,
render images or implement full CommonMark. Use ASCII text without embedded
NULs. Non-ASCII characters generally become question marks. Input is limited
to 16 KiB, with up to 29,998 output bytes including CRLF. Split larger
manuals into chapters. The renderer is freestanding C to fit a DOS COM
segment without a heap or C runtime.

## Reproduce from the dev checkout

Use x86-64 Linux, GCC with -m16 and -m32, GNU binutils with i386pe support,
Python 3 and Rust. From the repository root, start with a fresh target/readers
directory. Build the guests, then two native applications sharing Dine.

```sh
set -eu
python3 programs/mdview/build.py
cp README.md target/mdview/README.MD
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked --package pil --features compact-interpreter
for guest in MDVIEW.COM MDTEXT.EXE; do
    python3 tools/compile_application.py --pil --engine target/debug/pil \
        --runtime target/debug/libdine.so --output-dir target/readers "target/mdview/$guest"
done
python3 programs/mdview/check.py
target/readers/Native_MDVIEW README.md
target/readers/Native_MDTEXT README.md
```

Keep libdine.so beside both native programs. Run from the document directory
so the DOS host mount sees the input. The Linux native binaries are specific
to the host architecture. For the DOS guest test use the following command
from target/mdview.

```sh
../debug/pil --dos-text --plain --mount . MDVIEW.COM
```

The PE console run and both Linux native readers produced identical README
output. The comparison also covers CRLF, inline formatting, fenced code,
empty input and oversized input. MDWIN targets Windows subsystem 4.0 and
requires USER32 calls beyond PIL's current native PE support. The original
Windows 95 run displayed the README but repeated its contents in the
caption. The revised frame still needs a Windows 95 guest retest.
