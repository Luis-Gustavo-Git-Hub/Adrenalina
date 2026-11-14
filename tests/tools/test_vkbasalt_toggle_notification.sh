#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

config_dir="$tmp/MangoHud"
runtime="$config_dir/embermangohud-runtime-v0.8.4/bin"
mock_bin="$tmp/mock-bin"
mkdir -p "$runtime" "$mock_bin"
cp "$root/lact-gui/src/app/emberhud.sh" "$config_dir/emberhud"
chmod +x "$config_dir/emberhud"

cat > "$runtime/mangohud" <<'RUNNER'
#!/bin/sh
printf 'vkBasalt info: effects toggled off\n' >> "$VKBASALT_LOG_FILE"
sleep 0.35
printf 'vkBasalt info: effects toggled on\n' >> "$VKBASALT_LOG_FILE"
sleep 0.35
RUNNER
chmod +x "$runtime/mangohud"

cat > "$mock_bin/notify-send" <<'NOTIFY'
#!/bin/sh
printf '%s\n' "$*" >> "$NOTIFY_CAPTURE"
NOTIFY
chmod +x "$mock_bin/notify-send"

log_file="$tmp/vkBasalt.log"
capture="$tmp/notifications.log"
PATH="$mock_bin:$PATH" \
ENABLE_VKBASALT=1 \
VKBASALT_LOG_FILE="$log_file" \
NOTIFY_CAPTURE="$capture" \
    "$config_dir/emberhud" true

grep -q 'vkBasalt desativado' "$capture"
grep -q 'vkBasalt ativado' "$capture"
echo 'vkBasalt toggle notification test: OK'
