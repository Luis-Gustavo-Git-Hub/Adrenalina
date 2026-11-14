#!/usr/bin/env bash
set -euo pipefail

APP_ID="io.github.HawkofLight.EmberGPU"
INFO_FILE="${FLATPAK_INFO_FILE:-/.flatpak-info}"

if [[ ! -r "$INFO_FILE" || "${FLATPAK_ID:-}" != "$APP_ID" ]]; then
    echo "This installer must run from the Adrenalina Flatpak." >&2
    exit 2
fi

APP_PATH=$(sed -n 's/^app-path=//p' "$INFO_FILE" | head -n 1)
APP_COMMIT=$(sed -n 's/^app-commit=//p' "$INFO_FILE" | head -n 1)
if [[ -z "$APP_PATH" || -z "$APP_COMMIT" ]]; then
    echo "Could not resolve the installed Flatpak location." >&2
    exit 2
fi

if [[ "$APP_PATH" == *"/$APP_COMMIT/"* ]]; then
    ACTIVE_APP_PATH="${APP_PATH/"/$APP_COMMIT/"/\/active\/}"
elif [[ "$APP_PATH" == */active || "$APP_PATH" == */active/files ]]; then
    ACTIVE_APP_PATH="$APP_PATH"
else
    echo "Flatpak app-path does not identify an active or committed deployment." >&2
    exit 2
fi
# lactd runs with elevated host privileges. Only a system Flatpak deployment,
# owned by root and outside the installing user's writable home, is safe to
# execute from a system service.
case "$APP_PATH" in
    "/var/lib/flatpak/app/${APP_ID}/"*) ;;
    *)
        echo "For segurança, o daemon de sistema exige a instalação Flatpak do sistema (/var/lib/flatpak). Esta cópia é de usuário e pode ser modificada pelo usuário; instale o Adrenalina com 'flatpak install --system' e tente novamente." >&2
        exit 3
        ;;
esac
DAEMON_SCRIPT="${ACTIVE_APP_PATH}/bin/daemon.sh"
INSTALL_ROOT="/var/lib/flatpak"
if ! flatpak-spawn --host sh -c '[ "$(stat -c %u "$1")" = 0 ]' sh "$APP_PATH"; then
    echo "A implantação Flatpak não pertence ao root; recusando iniciar código de usuário como root." >&2
    exit 3
fi

INSTALL_USER=$(id -un)
if [[ ! "$INSTALL_USER" =~ ^[a-zA-Z0-9_.-]+$ ]]; then
    echo "Unsupported account name; refusing to write a system service." >&2
    exit 2
fi

if ! flatpak-spawn --host sh -c 'command -v pkexec >/dev/null 2>&1'; then
    echo "Polkit pkexec is unavailable on the host. Install/configure Polkit and try again." >&2
    exit 3
fi
if ! flatpak-spawn --host systemctl --version >/dev/null 2>&1; then
    echo "The host does not provide systemd; this installer requires a systemd service manager." >&2
    exit 3
fi
if ! flatpak-spawn --host test -d /run/systemd/system; then
    echo "Systemd is not the active service manager. Configure the headless daemon with your distribution's init system; monitoring remains available." >&2
    exit 3
fi
HOST_BASH=$(flatpak-spawn --host sh -c 'command -v bash' 2>/dev/null || true)
if [[ -z "$HOST_BASH" ]]; then
    echo "Bash is unavailable on the host; install Bash and try again." >&2
    exit 3
fi
if ! flatpak-spawn --host systemctl cat lactd.service >/dev/null 2>&1; then
    :
else
    echo "A lactd.service already exists. It was left unchanged; start or manage the existing service instead." >&2
    exit 4
fi

if [[ "${1:-}" == --check ]]; then
    echo "Systemd, Polkit and Bash are available on the host."
    exit 0
fi

flatpak-spawn --host pkexec sh -c '
    set -eu
    install_user=$1
    install_root=$2
    daemon_script=$3
    host_bash=$4
    if systemctl cat lactd.service >/dev/null 2>&1; then
        echo "A lactd.service appeared during setup; it was not replaced." >&2
        exit 4
    fi
    unit_tmp=$(mktemp /etc/systemd/system/.lactd.service.XXXXXX)
    trap "rm -f \"$unit_tmp\"" EXIT
    {
        printf "[Unit]\nDescription=LACT GPU daemon (EmberGPU)\nAfter=multi-user.target\n\n[Service]\n"
        printf "Environment=FLATPAK_INSTALL_USER=%s\n" "$install_user"
        printf "Environment=FLATPAK_INSTALL_PATH=%s\n" "$install_root"
        printf "ExecStart=%s %s\nNice=-10\nRestart=on-failure\nRestartSec=2\n\n[Install]\nWantedBy=multi-user.target\n" "$host_bash" "$daemon_script"
    } > "$unit_tmp"
    chown root:root "$unit_tmp"
    chmod 0644 "$unit_tmp"
    mv -n "$unit_tmp" /etc/systemd/system/lactd.service
    systemctl daemon-reload
    if ! systemctl enable --now lactd.service; then
        systemctl status --no-pager --full lactd.service >&2 || true
        systemctl disable --now lactd.service >/dev/null 2>&1 || true
        rm -f /etc/systemd/system/lactd.service
        systemctl daemon-reload || true
        exit 5
    fi
    ready=0
    attempts=0
    while [ "$attempts" -lt 40 ]; do
        if systemctl is-active --quiet lactd.service && [ -S /run/lactd.sock ]; then
            ready=1
            break
        fi
        if systemctl is-failed --quiet lactd.service; then break; fi
        attempts=$((attempts + 1))
        sleep 0.25
    done
    if [ "$ready" -ne 1 ]; then
        systemctl status --no-pager --full lactd.service >&2 || true
        systemctl disable --now lactd.service >/dev/null 2>&1 || true
        rm -f /etc/systemd/system/lactd.service
        systemctl daemon-reload || true
        exit 6
    fi
' sh "$INSTALL_USER" "$INSTALL_ROOT" "$DAEMON_SCRIPT" "$HOST_BASH"

echo "The headless LACT daemon was installed and started from the Adrenalina Flatpak."
