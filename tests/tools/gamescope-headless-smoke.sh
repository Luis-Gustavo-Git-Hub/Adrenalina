#!/bin/sh
set -eu

gamescope=${1:-/app/gamescope/bin/gamescope-brokey}
test -x "$gamescope" || { echo "Gamescope executable missing: $gamescope" >&2; exit 127; }

export LD_LIBRARY_PATH="$(dirname "$(dirname "$gamescope")")/lib:/app/lib:/usr/lib/sdk/llvm22/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export PATH="$(dirname "$gamescope"):$PATH"
export XDG_DATA_DIRS="$(dirname "$(dirname "$gamescope")")/share:/app/share${XDG_DATA_DIRS:+:$XDG_DATA_DIRS}"
export WLR_XWAYLAND="$(dirname "$gamescope")/Xwayland"

timeout --signal=TERM --kill-after=5s 45s \
    "$gamescope" --backend headless \
    -w 320 -h 320 -W 320 -H 320 \
    -- /usr/bin/true
