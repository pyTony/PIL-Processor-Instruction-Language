#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
sh tools/build.sh >&2
build_root=${CARGO_TARGET_DIR:-target}
case "${1:-}" in
  --check) echo quit | "$build_root/debug/pil" --repl ;;
  '') exec "$build_root/debug/pil" --repl ;;
  *) exec "$build_root/debug/pil" --repl --load "$1" ;;
esac
