#!/bin/bash
# Run by Adrenalina through flatpak-spawn --host. The outer Gamescope and
# private D-Bus session must be on the host so Steam's flatpak-portal can
# activate its sibling game sandbox with the Gamescope display environment.
set -u

game_uri=${1-}
output_width=${2-}
output_height=${3-}
config_dir=${0%/*}
runtime="$config_dir/embergamescope-runtime-3.16.31-r3"
log_file="$config_dir/embersteam-gamescope.log"
mkdir -p "$config_dir" 2>/dev/null || true

max_log_bytes=$((5 * 1024 * 1024))
if [[ -f $log_file ]] && (( $(stat -c %s "$log_file" 2>/dev/null || printf 0) >= max_log_bytes )); then
    rm -f "$log_file.1" 2>/dev/null || true
    mv "$log_file" "$log_file.1" 2>/dev/null || true
fi
rotate_log_if_needed() {
    local size
    [[ -f $log_file ]] || return 0
    size=$(stat -c %s "$log_file" 2>/dev/null || printf 0)
    if ((size >= max_log_bytes)); then
        rm -f "$log_file.1" 2>/dev/null || true
        mv "$log_file" "$log_file.1" 2>/dev/null || true
    fi
}
log_line() {
    local line=${1-}
    [[ -z ${HOME-} ]] || line=${line//"$HOME"/~}
    rotate_log_if_needed
    printf '[%s] %s\n' "$(date --iso-8601=seconds 2>/dev/null || date)" "$line" >> "$log_file" 2>/dev/null || true
}
run_logged() {
    set +e
    "$@" 2>&1 | while IFS= read -r line || [[ -n $line ]]; do
        [[ -z ${HOME-} ]] || line=${line//"$HOME"/~}
        rotate_log_if_needed
        printf '[%s] %s\n' "$(date --iso-8601=seconds 2>/dev/null || date)" "$line" | tee -a "$log_file"
    done
    local status=${PIPESTATUS[0]}
    return "$status"
}

case "$game_uri" in
    steam://rungameid/[0-9]*) ;;
    *) log_line 'Adrenalina: URI Steam inválida'; exit 2 ;;
esac
case "$output_width:$output_height" in
    *[!0-9:]*|:*|*:) log_line 'Adrenalina: resolução de saída inválida'; exit 2 ;;
esac
((output_width >= 320 && output_width <= 16384)) || exit 2
((output_height >= 320 && output_height <= 16384)) || exit 2
shift 3
if (($#)); then
    gamescope_args=("$@")
else
    # Compatibility for older callers that pass only URI and dimensions.
    gamescope_args=(-w "$output_width" -h "$output_height" -W "$output_width" -H "$output_height" -f)
fi

if [[ ! -x "$runtime/bin/gamescope-brokey" ]]; then
    log_line "Adrenalina: Gamescope empacotado ausente em $runtime"
    exit 127
fi
if ! command -v flatpak >/dev/null 2>&1; then
    log_line 'Adrenalina: comando flatpak não encontrado no host'
    exit 127
fi

# A portal launch sent to an existing Steam client bypasses this Gamescope
# process. Give the user time to close it, then abort instead of opening an
# empty compositor. This wrapper runs outside GTK, so the wait cannot block UI.
steam_processes=$(flatpak ps --columns=application 2>>"$log_file") || {
    log_line 'Adrenalina: não foi possível consultar os aplicativos Flatpak em execução.'
    exit 75
}
if printf '%s\n' "$steam_processes" | grep -Fxq 'com.valvesoftware.Steam'; then
    wait_timeout=${EMBERGPU_STEAM_CLOSE_TIMEOUT:-45}
    if [[ ! $wait_timeout =~ ^[0-9]{1,3}$ ]] || ((wait_timeout < 1 || wait_timeout > 300)); then
        wait_timeout=45
    fi
    log_line "Adrenalina: Steam Flatpak já está aberta; aguardando até ${wait_timeout}s para ela fechar."
    command -v notify-send >/dev/null 2>&1 && notify-send 'Adrenalina' "Feche a Steam para iniciar o jogo no Gamescope (aguardando até ${wait_timeout}s)." >/dev/null 2>&1 || true
    steam_closed=0
    for ((waited = 0; waited < wait_timeout; waited++)); do
        sleep 1
        steam_processes=$(flatpak ps --columns=application 2>>"$log_file") || {
            log_line 'Adrenalina: falha ao verificar se a Steam fechou; sessão cancelada por segurança.'
            exit 75
        }
        if ! printf '%s\n' "$steam_processes" | grep -Fxq 'com.valvesoftware.Steam'; then
            steam_closed=1
            log_line "Adrenalina: Steam Flatpak fechada após $((waited + 1))s; continuando o lançamento."
            break
        fi
    done
    if ((steam_closed == 0)); then
        log_line "Adrenalina: Steam continuou aberta após ${wait_timeout}s; jogo não iniciado."
        command -v notify-send >/dev/null 2>&1 && notify-send 'Adrenalina' 'A Steam continua aberta. Nenhum jogo foi iniciado; feche-a e tente novamente.' >/dev/null 2>&1 || true
        exit 75
    fi
fi

export LD_LIBRARY_PATH="$runtime/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export PATH="$runtime/bin:$PATH"
export XDG_DATA_DIRS="$runtime/share${XDG_DATA_DIRS:+:$XDG_DATA_DIRS}"
export WLR_XWAYLAND="$runtime/bin/Xwayland"
export ADRENALINA_GAMESCOPE_SESSION=1

# Resolve the window-system backend and output after Steam has closed. Keep
# the same profile options used by the per-game Pressure Vessel wrapper.
backend_requested=auto
backend_effective=auto
output_auto=0
fallback_output=
selected_display=0
filtered_args=()
for ((index = 0; index < ${#gamescope_args[@]}; index++)); do
    case ${gamescope_args[index]} in
        --backend)
            backend_requested=${gamescope_args[index+1]-auto}
            ((index += 1))
            ;;
        -W|-H)
            [[ ${gamescope_args[index+1]-} != auto ]] || output_auto=1
            filtered_args+=("${gamescope_args[index]}" "${gamescope_args[index+1]-}")
            ((index += 1))
            ;;
        --ember-output-fallback)
            fallback_output=${gamescope_args[index+1]-}
            ((index += 1))
            ;;
        --display-index)
            selected_display=${gamescope_args[index+1]-0}
            filtered_args+=(--display-index "$selected_display")
            ((index += 1))
            ;;
        *) filtered_args+=("${gamescope_args[index]}") ;;
    esac
done
gamescope_args=("${filtered_args[@]}")

wayland_socket=
if [[ -n ${WAYLAND_DISPLAY-} ]]; then
    if [[ $WAYLAND_DISPLAY == /* ]]; then
        wayland_socket=$WAYLAND_DISPLAY
    elif [[ -n ${XDG_RUNTIME_DIR-} ]]; then
        wayland_socket="$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"
    fi
fi
wayland_available=0
[[ -n $wayland_socket && -S $wayland_socket ]] && wayland_available=1
case $backend_requested in
    wayland)
        if ((wayland_available)); then
            backend_effective=wayland
        elif [[ -n ${DISPLAY-} ]]; then
            backend_effective=sdl
            log_line 'Adrenalina: socket Wayland indisponível no host; usando backend SDL/X11.'
        else
            backend_effective=auto
            log_line 'Adrenalina: Wayland indisponível e DISPLAY ausente; Gamescope escolherá o backend.'
        fi
        ;;
    sdl) backend_effective=sdl ;;
    auto)
        if [[ ${XDG_SESSION_TYPE-} == wayland ]] && ((wayland_available)); then
            backend_effective=wayland
        elif [[ -n ${DISPLAY-} ]]; then
            backend_effective=sdl
        fi
        ;;
    *)
        log_line "Adrenalina: backend inválido ($backend_requested); usando seleção automática do Gamescope."
        ;;
esac
normalized_args=()
skip_backend_value=0
for argument in "${gamescope_args[@]}"; do
    if ((skip_backend_value)); then
        skip_backend_value=0
        continue
    fi
    if [[ $argument == --backend ]]; then
        skip_backend_value=1
        continue
    fi
    normalized_args+=("$argument")
done
if [[ $backend_effective != auto ]]; then
    normalized_args+=(--backend "$backend_effective")
fi
gamescope_args=("${normalized_args[@]}")
if [[ $backend_effective == sdl ]]; then
    export SDL_VIDEODRIVER=x11 PROTON_ENABLE_WAYLAND=0
elif [[ $backend_effective == wayland ]]; then
    unset SDL_VIDEODRIVER
    export PROTON_ENABLE_WAYLAND=0
fi

xrandr_output_geometry() {
    local requested_index=${1:-0}
    command -v xrandr >/dev/null 2>&1 || return 1
    xrandr --query --current 2>/dev/null | awk -v requested_index="$requested_index" '
        / connected/ {
            for (i = 1; i <= NF; i++) {
                if ($i != "connected") continue
                for (j = i + 1; j <= NF; j++) {
                    if ($j ~ /^[0-9]+x[0-9]+\+[0-9]+\+[0-9]+$/) {
                        if (active_index == requested_index) {
                            split($j, mode, /x|\+/)
                            print mode[1] "x" mode[2]
                            exit
                        }
                        active_index++
                        break
                    }
                }
                break
            }
        }'
}

if ((output_auto)); then
    live_output=
    if [[ $backend_effective == sdl || $backend_effective == auto ]]; then
        live_output=$(xrandr_output_geometry "$selected_display" || true)
    elif [[ $backend_effective == wayland ]] && command -v gdbus >/dev/null 2>&1; then
        state=$(gdbus call --session --dest org.freedesktop.Mutter.DisplayConfig \
            --object-path /org/gnome/Mutter/DisplayConfig \
            --method org.freedesktop.Mutter.DisplayConfig.GetCurrentState 2>/dev/null || true)
        active_modes=$(printf '%s' "$state" | grep -oE \
            "'([0-9]{3,5})x([0-9]{3,5})@[0-9.eE+-]+'[[:space:]]*,[[:space:]]*[0-9]+,[[:space:]]*[0-9]+,[[:space:]]*[0-9.eE+-]+,[[:space:]]*[0-9.eE+-]+,[[:space:]]*\\[[^]]*\\],[[:space:]]*\\{[^}]*'is-current':[[:space:]]*<true>[^}]*\\}" \
            | sed -nE "s/^'([0-9]{3,5})x([0-9]{3,5})@.*/\\1x\\2/p")
        live_output=$(printf '%s\n' "$active_modes" | sed -n "$((selected_display + 1))p")
        if [[ -z $live_output && $selected_display != 0 ]]; then
            log_line "Adrenalina: índice de monitor $selected_display não encontrado no Mutter; usando a primeira saída ativa."
            live_output=$(printf '%s\n' "$active_modes" | head -n 1)
        fi
    fi
    if [[ ! $fallback_output =~ ^[0-9]{3,5}x[0-9]{3,5}$ ]]; then
        fallback_output="$output_width"x"$output_height"
    fi
    resolved_output=$live_output
    if [[ ! $resolved_output =~ ^[0-9]{3,5}x[0-9]{3,5}$ ]]; then
        resolved_output=$fallback_output
        log_line "Adrenalina: saída ao vivo indisponível; usando fallback $resolved_output."
    fi
    output_width=${resolved_output%x*}
    output_height=${resolved_output#*x}
    if ((output_width < 320 || output_width > 16384 || output_height < 320 || output_height > 16384)); then
        log_line 'Adrenalina: geometria detectada fora dos limites; mantendo a saída salva.'
        output_width=${fallback_output%x*}
        output_height=${fallback_output#*x}
    fi
    for ((index = 0; index < ${#gamescope_args[@]}; index++)); do
        case ${gamescope_args[index]} in
            -W) gamescope_args[index+1]=$output_width; ((index += 1)) ;;
            -H) gamescope_args[index+1]=$output_height; ((index += 1)) ;;
        esac
    done
    log_line "Adrenalina: saída resolvida em ${output_width}x${output_height} ($backend_effective); saída ao vivo=${live_output:-indisponível}."
fi

version_output=$("$runtime/bin/gamescope-brokey" --version 2>&1 || true)
log_line "Adrenalina: Gamescope ${version_output//$'\n'/ }"
log_line "Adrenalina: iniciando Steam Flatpak em sessão privada; saída=${output_width}x${output_height}; backend solicitado=$backend_requested; backend=$backend_effective; driver SDL=${SDL_VIDEODRIVER:-não usado}; sessão=${XDG_SESSION_TYPE:-desconhecida}; DISPLAY=${DISPLAY:-indisponível}; WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-indisponível}; argumentos=${gamescope_args[*]}"
log_line "Adrenalina: uri=$game_uri; comando=flatpak run com.valvesoftware.Steam -nogamepadui steam://rungameid/<id>"

# Do not pass Gamescope's --steam integration flag: that flag forces Steam into
# Big Picture. Do not pass --systemd here: the activation environment belongs
# only to this temporary bus and must not persist in systemd --user.
if run_logged dbus-run-session -- "$runtime/bin/gamescope-brokey" \
    "${gamescope_args[@]}" -- sh -c '
    log_file=$1
    shift
    dbus-update-activation-environment \
        DBUS_SESSION_BUS_ADDRESS DESKTOP_SESSION DISPLAY XAUTHORITY WAYLAND_DISPLAY \
        XDG_RUNTIME_DIR XDG_CURRENT_DESKTOP XDG_SESSION_CLASS XDG_SESSION_DESKTOP \
        XDG_SESSION_TYPE XDG_MENU_PREFIX ADRENALINA_GAMESCOPE_SESSION >> "$log_file" 2>&1 || {
        printf "Adrenalina: falha ao atualizar o ambiente do barramento D-Bus privado\n" >> "$log_file"
        exit 1
    }
    printf "Adrenalina: ambiente do barramento D-Bus privado atualizado; iniciando Steam Flatpak\n" >> "$log_file"
    exec flatpak run com.valvesoftware.Steam -nogamepadui "$@"
' sh "$log_file" "$game_uri"; then
    result=0
else
    result=$?
fi
log_line "Adrenalina: Gamescope/Steam encerrou com código $result."
exit "$result"
