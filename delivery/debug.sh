#!/bin/sh
set -eu
cd -- "$(dirname -- "$0")"
if [ "$#" -gt 0 ]; then exec ./pil --repl --load "$1"; fi
exec ./pil --repl
