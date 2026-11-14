#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)
fixture=$(mktemp -d)
trap 'rm -rf "$fixture"' EXIT
cp "$root/flatpak/daemon.sh" "$fixture/daemon.sh"
cat > "$fixture/flatbox" <<'INNER'
#!/bin/sh
printf '%s\n' "$@" > "$LAUNCH_ARGS"
printf '%s\n' "$LACT_DAEMON_SOCKET_PATH" "$LACT_DAEMON_CONFIG_DIR" > "$LAUNCH_ENV"
INNER
chmod +x "$fixture/flatbox"
LAUNCH_ARGS="$fixture/args" LAUNCH_ENV="$fixture/env" FLATPAK_INSTALL_USER=test FLATPAK_INSTALL_PATH=/var/lib/flatpak bash "$fixture/daemon.sh"
grep -qx '/app/bin/lact-headless' "$fixture/args"
grep -qx '/run/host/root/run/lactd.sock' "$fixture/env"
grep -qx '/run/host/root/etc/lact' "$fixture/env"
if FLATPAK_INSTALL_USER= FLATPAK_INSTALL_PATH= bash "$fixture/daemon.sh" >/dev/null 2>&1; then
    echo 'launcher accepted missing installation environment' >&2
    exit 1
fi
echo 'Flatpak daemon launcher: passed'
