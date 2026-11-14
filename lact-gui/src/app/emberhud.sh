#!/bin/bash
# Adrenalina launcher: delegate Vulkan and OpenGL injection to upstream MangoHud.
config_dir=${0%/*}
if [ -z "${MANGOHUD_CONFIGFILE-}" ] && [ -f "$config_dir/MangoHud.conf" ]; then
    export MANGOHUD_CONFIGFILE="$config_dir/MangoHud.conf"
fi
runner="$config_dir/embermangohud-runtime-v0.8.4-multiarch/bin/mangohud"
if [ ! -x "$runner" ]; then
    runner=$(command -v mangohud 2>/dev/null || true)
fi
if [ -z "$runner" ]; then
    for candidate in /usr/lib/extensions/vulkan/MangoHud/bin/mangohud /app/utils/bin/mangohud; do
        if [ -x "$candidate" ]; then
            runner=$candidate
            break
        fi
    done
fi
if [ -n "$runner" ]; then
    printf 'Adrenalina: runner=%s; config=%s\n' "$runner" "${MANGOHUD_CONFIGFILE-}" > "$config_dir/emberhud-launch.log" 2>/dev/null || true
else
    if [ "${MANGOHUD-}" = 1 ]; then
        printf 'Adrenalina: MangoHud launcher not found; FPS measurement unavailable.\n' > "$config_dir/emberhud-launch.log" 2>/dev/null || true
        printf 'Adrenalina: MangoHud launcher not found; FPS measurement unavailable.\n' >&2
    else
        printf 'Adrenalina: helper de lançamento ativo para vkBasalt.\n' > "$config_dir/emberhud-launch.log" 2>/dev/null || true
    fi
fi

run_game() {
    if [ "${MANGOHUD-}" = 1 ] && [ -n "$runner" ]; then
        "$runner" "$@"
    else
        "$@"
    fi
}

# Steam Flatpak's Pressure Vessel sanitizes several Vulkan variables inherited
# from Launch Options. Re-apply vkBasalt's settings to the game command *inside*
# the container. Proton's native Wayland driver does not expose the X11 key
# polling used by vkBasalt's Home toggle, so keep Proton on XWayland for this
# game when vkBasalt is enabled.
if [[ ${FLATPAK_ID-} == com.valvesoftware.Steam && ${ENABLE_VKBASALT-} == 1 ]]; then
    steam_args=("$@")
    entry=-1
    for i in "${!steam_args[@]}"; do
        if [[ ${steam_args[i]} == *_v2-entry-point ]]; then
            entry=$i
            break
        fi
    done
    if ((entry >= 0)); then
        delimiter=-1
        for ((i = entry + 1; i < ${#steam_args[@]}; i++)); do
            if [[ ${steam_args[i]} == -- ]]; then
                delimiter=$i
                break
            fi
        done
        if ((delimiter >= 0 && delimiter + 1 < ${#steam_args[@]})); then
            prefix=("${steam_args[@]:0:delimiter+1}")
            game=("${steam_args[@]:delimiter+1}")
            game_env=(ENABLE_VKBASALT=1 PROTON_ENABLE_WAYLAND=0)
            for name in VKBASALT_CONFIG_FILE VKBASALT_LOG_FILE VKBASALT_LOG_LEVEL VK_ADD_IMPLICIT_LAYER_PATH; do
                if [[ -n ${!name-} ]]; then
                    game_env+=("$name=${!name}")
                fi
            done
            set -- "${prefix[@]}" env "${game_env[@]}" "${game[@]}"
            printf 'Adrenalina: vkBasalt injetado dentro do Steam Runtime; Proton em XWayland para o atalho Home.\n' \
                >> "$config_dir/emberhud-launch.log" 2>/dev/null || true
        fi
    fi
fi

# vkBasalt logs Home toggles. Watch that game-specific log and show a short
# desktop toast so the player can tell whether the effects are active.
if [ "${ENABLE_VKBASALT-}" = 1 ] \
    && [ -n "${VKBASALT_LOG_FILE-}" ] \
    && command -v notify-send >/dev/null 2>&1; then
    log_file=$VKBASALT_LOG_FILE
    initial_lines=0
    if [ -r "$log_file" ]; then
        initial_lines=$(wc -l < "$log_file" 2>/dev/null | tr -d '[:space:]')
        [ -n "$initial_lines" ] || initial_lines=0
    fi
    run_game "$@" &
    game_pid=$!
    (
        last_lines=$initial_lines
        while kill -0 "$game_pid" 2>/dev/null; do
            if [ -r "$log_file" ]; then
                current_lines=$(wc -l < "$log_file" 2>/dev/null | tr -d '[:space:]')
                [ -n "$current_lines" ] || current_lines=$last_lines
                if [ "$current_lines" -lt "$last_lines" ]; then
                    last_lines=0
                fi
                if [ "$current_lines" -gt "$last_lines" ]; then
                    new_lines=$(tail -n "+$((last_lines + 1))" "$log_file" 2>/dev/null || true)
                    printf '%s\n' "$new_lines" | while IFS= read -r line; do
                        case $line in
                            *"effects toggled on"*)
                                notify-send -a Adrenalina -t 1800 \
                                    -h string:x-canonical-private-synchronous:vkbasalt-toggle \
                                    'vkBasalt ativado' 'Efeitos ligados · Home desliga' >/dev/null 2>&1 || true
                                ;;
                            *"effects toggled off"*)
                                notify-send -a Adrenalina -t 1800 \
                                    -h string:x-canonical-private-synchronous:vkbasalt-toggle \
                                    'vkBasalt desativado' 'Efeitos desligados · Home liga' >/dev/null 2>&1 || true
                                ;;
                        esac
                    done
                    last_lines=$current_lines
                fi
            fi
            sleep 0.2
        done
    ) &
    notify_pid=$!
    wait "$game_pid"
    game_status=$?
    wait "$notify_pid" 2>/dev/null || true
    exit "$game_status"
fi

run_game "$@"
