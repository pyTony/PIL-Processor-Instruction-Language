#!/bin/sh
set -eu
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/.." && pwd)

if command -v python3 >/dev/null 2>&1 && python3 -c "import tkinter" >/dev/null 2>&1; then
    exec python3 "$HERE/pil_launcher.py" "$@"
fi

if [ -x "$ROOT/target/release/pil" ]; then
    exec "$ROOT/target/release/pil" --launcher "$@"
fi

if [ -x "$ROOT/target/debug/pil" ]; then
    exec "$ROOT/target/debug/pil" --launcher "$@"
fi

echo "Neither Python 3 (with Tk) nor a built PIL engine was found in $ROOT." >&2
echo "Install Rust and run: cargo build --release --locked" >&2
echo "Or install Python 3.10+ with Tk for the graphical launcher and installer." >&2
exit 1
