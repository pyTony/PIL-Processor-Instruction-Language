#!/bin/sh
# Linux and Android (Termux) counterpart of PILdos.vbs.
# Default: the Rust PILdos setup screen (pil --pildos) in this terminal; it
# edits pildos.conf (or PILDOS_CONFIG) and F10 starts the configured program.
# Extra arguments go to pil --pildos, e.g. a CONFIG path.
#   --rust-text ...  pil --dos-text ... instead
#   --python ...     the older Python/Tk terminal (tools/dos_terminal.py ...)
# PILDOS_ENGINE chooses the pil executable.
cd "$(dirname "$0")/.." || exit 1

engine=${PILDOS_ENGINE:-}
if [ -z "$engine" ]; then
    for candidate in ./target/release/pil ./target/debug/pil ./pil; do
        if [ -x "$candidate" ]; then engine=$candidate; break; fi
    done
fi

case "${1:-}" in
--python)
    shift
    if [ -f "${PILDOS_CONFIG:-pildos.conf}" ]; then
        exec python3 tools/dos_terminal.py "$@"
    fi
    drive=${PILDRIVE:-driveD}
    exec python3 tools/dos_terminal.py --country 358 --mount "$drive" \
        --args '/K D:\AUTOEXEC.BAT' images/FD14LITE.img::COMMAND.COM "$@"
    ;;
esac

if [ -z "$engine" ]; then engine=./target/release/pil; fi
config_arg=
if [ "${1:-}" = "--rust-text" ]; then
    prev=
    for arg in "$@"; do
        if [ "$prev" = "--config" ]; then config_arg=$arg; break; fi
        prev=$arg
    done
else
    for arg in "$@"; do
        case "$arg" in
        -*) ;;
        *) config_arg=$arg; break ;;
        esac
    done
fi
if [ -f tools/runtime_startup.py ] && command -v python3 >/dev/null 2>&1 && python3 --version >/dev/null 2>&1; then
    if [ -n "$config_arg" ]; then
        python3 tools/runtime_startup.py --engine "$engine" --config "$config_arg" || exit $?
    else
        python3 tools/runtime_startup.py --engine "$engine" || exit $?
    fi
fi
if [ ! -x "$engine" ]; then
    echo "No PIL engine in $(pwd). Run: cargo build --release --locked" >&2
    exit 1
fi
if [ "${1:-}" = "--rust-text" ]; then
    shift
    exec "$engine" --dos-text "$@"
fi
exec "$engine" --pildos "$@"
