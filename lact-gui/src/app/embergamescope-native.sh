#!/usr/bin/env bash
# Adrenalina: use the Gamescope and dependencies provided by the host.
set -u

config_dir=${0%/*}
log_file="$config_dir/embergamescope-launch.log"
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

gamescope_args=()
command_args=()
while (($#)); do
    if [[ $1 == -- ]]; then
        shift
        command_args=("$@")
        break
    fi
    gamescope_args+=("$1")
    shift
done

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
            filtered_args+=(--backend "$backend_requested")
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
    if [[ $WAYLAND_DISPLAY == /* ]]; then wayland_socket=$WAYLAND_DISPLAY
    elif [[ -n ${XDG_RUNTIME_DIR-} ]]; then wayland_socket="$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"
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
            log_line 'Adrenalina: socket Wayland indisponível; usando backend SDL/X11.'
        else
            backend_effective=auto
            log_line 'Adrenalina: socket Wayland indisponível e DISPLAY ausente; usando seleção automática do Gamescope.'
        fi
        ;;
    sdl) backend_effective=sdl ;;
    auto)
        if [[ ${XDG_SESSION_TYPE-} == wayland ]] && ((wayland_available)); then
            backend_effective=wayland
        elif [[ -n ${DISPLAY-} ]]; then
            backend_effective=sdl
        else
            backend_effective=auto
        fi
        ;;
    *)
        backend_effective=auto
        log_line "Adrenalina: backend inválido ($backend_requested); usando seleção automática do Gamescope."
        ;;
esac
normalized_args=()
skip_backend_value=0
for argument in "${gamescope_args[@]}"; do
    if ((skip_backend_value)); then skip_backend_value=0; continue; fi
    if [[ $argument == --backend ]]; then skip_backend_value=1; continue; fi
    normalized_args+=("$argument")
done
if [[ $backend_effective != auto ]]; then normalized_args+=(--backend "$backend_effective"); fi
gamescope_args=("${normalized_args[@]}")
if [[ $backend_effective == sdl ]]; then
    export SDL_VIDEODRIVER=x11 PROTON_ENABLE_WAYLAND=0
elif [[ $backend_effective == wayland ]]; then
    unset SDL_VIDEODRIVER
    export PROTON_ENABLE_WAYLAND=0
fi

xrandr_output_geometry() {
    local selected_index=${1:-0}
    command -v xrandr >/dev/null 2>&1 || return 1
    xrandr --query --current 2>/dev/null | awk -v selected_index="$selected_index" '
        / connected/ {
            for (i = 1; i <= NF; i++) {
                if ($i != "connected") continue
                for (j = i + 1; j <= NF; j++) {
                    if ($j ~ /^[0-9]+x[0-9]+\+[0-9]+\+[0-9]+$/) {
                        if (active_index == selected_index) {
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
    resolved_output=$live_output
    if [[ ! $resolved_output =~ ^[0-9]{3,5}x[0-9]{3,5}$ ]]; then
        resolved_output=$fallback_output
        log_line "Adrenalina: saída ao vivo indisponível; usando fallback ${resolved_output:-inválido}."
    fi
    if [[ ! $resolved_output =~ ^[0-9]{3,5}x[0-9]{3,5}$ ]]; then
        resolved_output=1920x1080
        log_line 'Adrenalina: fallback da saída inválido; usando 1920x1080.'
    fi
    output_width=${resolved_output%x*}
    output_height=${resolved_output#*x}
    if ((output_width < 320 || output_width > 16384 || output_height < 320 || output_height > 16384)); then
        log_line 'Adrenalina: geometria detectada fora dos limites; usando 1920x1080.'
        output_width=1920
        output_height=1080
    fi
    for ((index = 0; index < ${#gamescope_args[@]}; index++)); do
        case ${gamescope_args[index]} in
            -W) gamescope_args[index+1]=$output_width; ((index += 1)) ;;
            -H) gamescope_args[index+1]=$output_height; ((index += 1)) ;;
        esac
    done
    log_line "Adrenalina: saída resolvida em ${output_width}x${output_height} ($backend_effective); saída ao vivo=${live_output:-indisponível}."
fi
printf -v printable_args '%q ' "${gamescope_args[@]}"
version=$(gamescope --version 2>&1 || true)
log_line "Adrenalina: Gamescope $version"
log_line "Adrenalina: sessão=${XDG_SESSION_TYPE:-desconhecida}; backend solicitado=$backend_requested; backend=$backend_effective; driver SDL=${SDL_VIDEODRIVER:-não usado}; DISPLAY=${DISPLAY:-indisponível}; WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-indisponível}; argumentos=${printable_args% }"

if ((${#command_args[@]})); then
    if run_logged gamescope "${gamescope_args[@]}" -- "${command_args[@]}"; then result=0; else result=$?; fi
else
    if run_logged gamescope "${gamescope_args[@]}"; then result=0; else result=$?; fi
fi
log_line "Adrenalina: Gamescope encerrou com código $result."
exit "$result"
