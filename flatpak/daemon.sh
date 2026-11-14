#!/usr/bin/env bash
set -euo pipefail

FLATPAK_BIN_DIR=$(dirname "$0")
FLATBOX_BIN="${FLATPAK_BIN_DIR}/flatbox"
LACT_HEADLESS_BIN="/app/bin/lact-headless"
if [[ -z "${FLATPAK_INSTALL_USER:-}" || -z "${FLATPAK_INSTALL_PATH:-}" ]]; then
    echo "Flatpak daemon service is missing its installation environment." >&2
    exit 2
fi

export LACT_DAEMON_SOCKET_PATH="/run/host/root/run/lactd.sock"
export LACT_DAEMON_CONFIG_DIR="/run/host/root/etc/lact"

exec "$FLATBOX_BIN" run \
    --flatpak-install-path "$FLATPAK_INSTALL_PATH" \
    --app io.github.HawkofLight.EmberGPU \
    --apparmor-unconfined \
    -- "$LACT_HEADLESS_BIN" daemon
