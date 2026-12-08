#!/bin/sh
# Linux / X11 / Termux-x11 counterpart of PILboot.vbs.
# Starts pil --dos-console --window with the arguments passed to this script
# (for example: --boot images/... --cpu 686 --ram 128 --net).
# PILDOS_ENGINE chooses the pil executable.
cd "$(dirname "$0")/.." || exit 1

engine=${PILDOS_ENGINE:-}
if [ -z "$engine" ]; then
    for candidate in ./target/release/pil ./target/debug/pil ./pil; do
        if [ -x "$candidate" ]; then engine=$candidate; break; fi
    done
fi

if [ -z "$engine" ] || [ ! -x "$engine" ]; then
    echo "No PIL engine in $(pwd). Run: cargo build --release --locked" >&2
    exit 1
fi

exec "$engine" --dos-console --window "$@"
