#!/bin/bash
# Gamescope and its supporting files are shipped with Adrenalina. Steam's
# Pressure Vessel resets the display variables of the outer Flatpak launcher,
# so for Steam games Gamescope must be started *inside* the game's runtime.
config_dir=${0%/*}
runtime="$config_dir/embergamescope-runtime-3.16.31-r3"
mangohud_runtime="$config_dir/embermangohud-runtime-v0.8.4-multiarch"
log_file="$config_dir/embergamescope-launch.log"
mangoapp_enabled=0
mangoapp_env=()
mangoapp_helper_dir=
if [[ ${MANGOHUD-} == 1 ]]; then
    mangoapp_enabled=1
    # MangoApp is started explicitly with --mangoapp. Keep the implicit
    # Vulkan layer disabled in Gamescope itself and in the game process.
    mangoapp_env+=(MANGOHUD=0)
fi
[[ -z ${MANGOHUD_CONFIG-} ]] || mangoapp_env+=("MANGOHUD_CONFIG=$MANGOHUD_CONFIG")
[[ -z ${MANGOHUD_CONFIGFILE-} ]] || mangoapp_env+=("MANGOHUD_CONFIGFILE=$MANGOHUD_CONFIGFILE")
[[ -z ${MANGOHUD_LOG_LEVEL-} ]] || mangoapp_env+=("MANGOHUD_LOG_LEVEL=$MANGOHUD_LOG_LEVEL")

if [[ ${ADRENALINA_GAMESCOPE_SESSION-} != 1 ]] && [ ! -x "$runtime/bin/gamescope-brokey" ]; then
    printf 'Adrenalina: Gamescope não está disponível em %s\n' "$runtime" >&2
    exit 127
fi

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
has_mangoapp_config_file() {
    local assignment
    for assignment in "${mangoapp_env[@]}"; do
        [[ $assignment == MANGOHUD_CONFIGFILE=* ]] && return 0
    done
    return 1
}
cleanup_mangoapp_helper() {
    [[ -z $mangoapp_helper_dir ]] || rm -rf -- "$mangoapp_helper_dir" 2>/dev/null || true
}
trap cleanup_mangoapp_helper EXIT
prepare_mangoapp_helper() {
    mangoapp_helper_dir=$(mktemp -d "$config_dir/.ember-mangoapp.XXXXXX" 2>/dev/null) || return 1
    cat > "$mangoapp_helper_dir/mangoapp" <<'MANGOAPP_WRAPPER'
#!/bin/sh
helper_dir=${0%/*}
config_dir=${helper_dir%/*}
runtime="$config_dir/embermangohud-runtime-v0.8.4-multiarch"
if [ ! -x "$runtime/bin/mangoapp" ]; then
    printf 'Adrenalina: MangoApp não está disponível em %s\n' "$runtime/bin/mangoapp" >&2
    exit 127
fi
export LD_LIBRARY_PATH="$runtime/lib/x86_64-linux-gnu:$runtime/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
exec "$runtime/bin/mangoapp" "$@"
MANGOAPP_WRAPPER
    chmod 755 "$mangoapp_helper_dir/mangoapp" || {
        cleanup_mangoapp_helper
        mangoapp_helper_dir=
        return 1
    }
}
disable_missing_mangoapp() {
    log_line "Adrenalina: MangoApp indisponível; iniciando o jogo sem o overlay MangoHud. Verifique o pacote privado em $mangohud_runtime."
    mangoapp_enabled=0
    mangoapp_env=()
    MANGOHUD=0
}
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
version_output=$("$runtime/bin/gamescope-brokey" --version 2>&1 || true)
log_line "Adrenalina: Gamescope ${version_output//$'\n'/ }"
log_line "Adrenalina: sessão=${XDG_SESSION_TYPE:-desconhecida}; DISPLAY=${DISPLAY:-indisponível}; WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-indisponível}"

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

# The full-Steam Gamescope path already owns the compositor. Steam still uses
# the per-game launch options saved by Adrenalina, so bypass only this nested
# compositor wrapper and execute the Pressure Vessel command with its original
# game-layer environment intact.
if [[ ${ADRENALINA_GAMESCOPE_SESSION-} == 1 ]]; then
    if ((${#command_args[@]})); then
        log_line 'Adrenalina: Steam inteira já está em Gamescope; evitando um compositor aninhado.'
        exec "${command_args[@]}"
    fi
    log_line 'Adrenalina: sessão Steam em Gamescope recebeu um comando de jogo vazio.'
    exit 64
fi

# The wrapper accepts `-W auto -H auto` and resolves the output at launch time.
# For SDL/X11, resolve the selected XWayland connector. Wayland uses the active
# physical mode reported by Mutter, with the captured monitor size as fallback.
fallback_output=
output_auto=0
backend_requested=auto
filtered_args=()
for ((i = 0; i < ${#gamescope_args[@]}; i++)); do
    case ${gamescope_args[i]} in
        -W)
            if [[ ${gamescope_args[i+1]-} == auto ]]; then output_auto=1; fi
            filtered_args+=("${gamescope_args[i]}" "${gamescope_args[i+1]-}")
            ((i += 1))
            ;;
        -H)
            if [[ ${gamescope_args[i+1]-} == auto ]]; then output_auto=1; fi
            filtered_args+=("${gamescope_args[i]}" "${gamescope_args[i+1]-}")
            ((i += 1))
            ;;
        --ember-output-fallback)
            fallback_output=${gamescope_args[i+1]-}
            ((i += 1))
            ;;
        --backend)
            backend_requested=${gamescope_args[i+1]-auto}
            filtered_args+=("${gamescope_args[i]}" "$backend_requested")
            ((i += 1))
            ;;
        *) filtered_args+=("${gamescope_args[i]}") ;;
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
backend_effective=$backend_requested
selected_display=0
for ((arg_index = 0; arg_index < ${#gamescope_args[@]}; arg_index++)); do
    if [[ ${gamescope_args[arg_index]} == --display-index ]]; then
        selected_display=${gamescope_args[arg_index+1]-0}
        break
    fi
done
if [[ $backend_requested == wayland && $wayland_available == 0 ]]; then
    log_line "Adrenalina: socket Wayland indisponível no sandbox; usando backend SDL/X11."
    backend_effective=sdl
    filtered_args=()
    skip_backend_value=0
    for argument in "${gamescope_args[@]}"; do
        if ((skip_backend_value)); then skip_backend_value=0; continue; fi
        if [[ $argument == --backend ]]; then skip_backend_value=1; continue; fi
        filtered_args+=("$argument")
    done
    filtered_args+=(--backend sdl)
    gamescope_args=("${filtered_args[@]}")
elif [[ $backend_requested == auto ]]; then
    # Steam's Pressure Vessel path retains its previously tested X11 backend
    # until the matrix validates Wayland inside that sandbox.
    if [[ ${FLATPAK_ID-} == com.valvesoftware.Steam ]]; then
        backend_effective=sdl
    elif ((wayland_available)); then
        backend_effective=wayland
    elif [[ -n ${DISPLAY-} ]]; then
        backend_effective=sdl
    else
        backend_effective=desconhecido
    fi
fi
if [[ $backend_effective == sdl ]]; then
    export SDL_VIDEODRIVER=x11 PROTON_ENABLE_WAYLAND=0
elif [[ $backend_effective == wayland ]]; then
    unset SDL_VIDEODRIVER
    export PROTON_ENABLE_WAYLAND=0
fi

if ((output_auto)); then
    live_output=
    if [[ $backend_effective == sdl || $backend_effective == auto || $backend_effective == desconhecido ]]; then
        live_output=$(xrandr_output_geometry "$selected_display" || true)
        [[ -z $live_output ]] || log_line "Adrenalina: monitor XWayland de índice $selected_display detectado em $live_output."
    elif [[ $backend_effective == wayland ]] && command -v gdbus >/dev/null 2>&1; then
        # The nested monitor tuple contains the active mode identifier (WxH@Hz).
        # If Mutter is not reachable from Pressure Vessel, the physical size
        # sampled by the GTK page remains the safe fallback.
        state=$(gdbus call --session --dest org.gnome.Mutter.DisplayConfig \
            --object-path /org/gnome/Mutter/DisplayConfig \
            --method org.gnome.Mutter.DisplayConfig.GetCurrentState 2>/dev/null || true)
        # Match only an active mode record. GetCurrentState includes every
        # supported mode for every display; taking the last resolution string
        # can select a non-current mode and make the nested window oversized.
        active_modes=$(printf '%s' "$state" | grep -oE \
            "'([0-9]{3,5})x([0-9]{3,5})@[0-9.eE+-]+'[[:space:]]*,[[:space:]]*[0-9]+,[[:space:]]*[0-9]+,[[:space:]]*[0-9.eE+-]+,[[:space:]]*[0-9.eE+-]+,[[:space:]]*\\[[^]]*\\],[[:space:]]*\\{[^}]*'is-current':[[:space:]]*<true>[^}]*\\}" \
            | sed -nE "s/^'([0-9]{3,5})x([0-9]{3,5})@.*/\\1x\\2/p")
        mode=$(printf '%s\n' "$active_modes" | sed -n "$((selected_display + 1))p")
        if [[ -z $mode && $selected_display != 0 ]]; then
            log_line "Adrenalina: o índice de monitor $selected_display não corresponde à ordem de Mutter; usando o primeiro modo ativo."
            mode=$(printf '%s\n' "$active_modes" | head -n 1)
        fi
        [[ -z $mode ]] || live_output=$mode
    fi
    resolved_output=$live_output
    if [[ ! $resolved_output =~ ^[0-9]{3,5}x[0-9]{3,5}$ ]]; then resolved_output=$fallback_output; fi
    if [[ ! $resolved_output =~ ^[0-9]{3,5}x[0-9]{3,5}$ ]]; then
        log_line "Adrenalina: não foi possível detectar a saída automaticamente; usando 1920x1080."
        resolved_output=1920x1080
    fi
    output_width=${resolved_output%x*}
    output_height=${resolved_output#*x}
    if ((output_width < 320 || output_width > 16384 || output_height < 320 || output_height > 16384)); then
        log_line "Adrenalina: geometria detectada fora dos limites; mantendo a saída salva."
        output_width=${fallback_output%x*}
        output_height=${fallback_output#*x}
    fi
    for ((i = 0; i < ${#gamescope_args[@]}; i++)); do
        case ${gamescope_args[i]} in
            -W) gamescope_args[i+1]=$output_width; ((i += 1)) ;;
            -H) gamescope_args[i+1]=$output_height; ((i += 1)) ;;
        esac
    done
    log_line "Adrenalina: saída resolvida em ${output_width}x${output_height} (${backend_effective}); saída ao vivo=${live_output:-indisponível}."
fi
log_line "Adrenalina: backend=${backend_effective}; driver SDL=${SDL_VIDEODRIVER:-não usado}; DISPLAY=${DISPLAY:-indisponível}; WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-indisponível}; argumentos Gamescope=${gamescope_args[*]}"

if [[ ${FLATPAK_ID-} == com.valvesoftware.Steam && ${#command_args[@]} -gt 0 ]]; then
    # Vulkan layer settings belong to the game. Passing ENABLE_VKBASALT to
    # Gamescope can make its own vkCreateInstance fail before the game starts.
    vkb_env=()
    for name in ENABLE_VKBASALT VKBASALT_CONFIG_FILE VKBASALT_LOG_FILE VKBASALT_LOG_LEVEL VK_ADD_IMPLICIT_LAYER_PATH; do
        if [[ -v $name ]]; then
            vkb_env+=("$name=${!name}")
        fi
    done
    entry=-1
    for i in "${!command_args[@]}"; do
        if [[ ${command_args[i]} == *_v2-entry-point ]]; then
            entry=$i
            break
        fi
    done

    if ((entry >= 0)); then
        delimiter=-1
        for ((i = entry + 1; i < ${#command_args[@]}; i++)); do
            if [[ ${command_args[i]} == -- ]]; then
                delimiter=$i
                break
            fi
        done

        if ((delimiter >= 0 && delimiter + 1 < ${#command_args[@]})); then
            # MangoHud must be hosted by Gamescope's mangoapp process. Keep
            # its settings on the compositor side and apply other variables
            # only to the game command inside Pressure Vessel.
            game_env=("${vkb_env[@]}")
            game_helper=
            consumed=0
            if [[ ${command_args[0]-} == env ]]; then
                consumed=1
                while ((consumed < ${#command_args[@]})) && [[ ${command_args[consumed]} == *=* ]]; do
                    assignment=${command_args[consumed]}
                    case $assignment in
                        MANGOHUD=1)
                            mangoapp_enabled=1
                            mangoapp_env+=(MANGOHUD=0)
                            ;;
                        MANGOHUD_CONFIG=*|MANGOHUD_CONFIGFILE=*|MANGOHUD_LOG_LEVEL=*)
                            mangoapp_env+=("$assignment")
                            ;;
                        *) game_env+=("$assignment") ;;
                    esac
                    ((consumed += 1))
                done
                if [[ ${command_args[consumed]-} == */MangoHud/emberhud || ${command_args[consumed]-} == mangohud ]]; then
                    game_helper=${command_args[consumed]}
                    ((consumed += 1))
                fi
            elif [[ ${command_args[0]-} == */MangoHud/emberhud || ${command_args[0]-} == mangohud ]]; then
                game_helper=${command_args[0]}
                consumed=1
            fi
            if ((consumed > 0)); then
                command_args=("${command_args[@]:consumed}")
            fi

            entry=-1
            for i in "${!command_args[@]}"; do
                if [[ ${command_args[i]} == *_v2-entry-point ]]; then
                    entry=$i
                    break
                fi
            done
            delimiter=-1
            if ((entry >= 0)); then
                for ((i = entry + 1; i < ${#command_args[@]}; i++)); do
                    if [[ ${command_args[i]} == -- ]]; then
                        delimiter=$i
                        break
                    fi
                done
            fi
        fi

        if ((entry >= 0 && delimiter >= 0 && delimiter + 1 < ${#command_args[@]})); then
            if ((mangoapp_enabled)); then
                if [[ ! -x "$mangohud_runtime/bin/mangoapp" ]] || ! prepare_mangoapp_helper; then
                    disable_missing_mangoapp
                else
                    mangoapp_env+=("PATH=$mangoapp_helper_dir:$mangohud_runtime/bin:$runtime/bin:$PATH")
                    if ! has_mangoapp_config_file; then
                        mangoapp_env+=("MANGOHUD_CONFIGFILE=$config_dir/MangoHud.conf")
                    fi
                fi
            fi
            prefix=("${command_args[@]:0:delimiter}")
            game=("${command_args[@]:delimiter+1}")
            if ((${#game_env[@]} > 0)); then
                inner_command=(env "${game_env[@]}")
                game=("${inner_command[@]}" "${game[@]}")
            fi
            if ((mangoapp_enabled)); then
                [[ " ${gamescope_args[*]} " == *" --mangoapp "* ]] || gamescope_args+=(--mangoapp)
                game=(env -u MANGOHUD_CONFIG -u MANGOHUD_CONFIGFILE -u MANGOHUD_LOG_LEVEL MANGOHUD=0 "${game[@]}")
            fi
            game_log_name=
            game_executable_path=
            for argument in "${game[@]}"; do
                candidate=${argument##*/}
                case $candidate in
                    *.exe|*.x86_64|*.x86|*.bin)
                        game_log_name=$candidate
                        game_executable_path=$argument
                        ;;
                esac
            done
            game_title=${game_log_name%.*}
            steam_app_id=
            for argument in "${command_args[@]:0:entry}"; do
                case $argument in AppId=[0-9]*) steam_app_id=${argument#AppId=}; break ;; esac
            done
            if [[ -n $steam_app_id && $game_executable_path == */steamapps/common/* ]]; then
                steamapps_dir=${game_executable_path%%/common/*}
                manifest="$steamapps_dir/appmanifest_${steam_app_id}.acf"
                if [[ -r $manifest ]]; then
                    manifest_title=$(sed -n 's/^[[:space:]]*"name"[[:space:]]*"\([^"]*\)".*/\1/p' "$manifest" | head -n 1)
                    [[ -z $manifest_title ]] || game_title=$manifest_title
                fi
            fi
            mango_log_dir="$HOME/mangologs"
            mango_log_started=$(date +%s)
            pressure_vessel_root=${command_args[entry]%/*}
            if [[ $backend_effective == wayland ]]; then
                socket_in_pv=$(
                    "${prefix[@]}" -- /bin/sh -c 'test -S "$1" && printf yes' sh "$wayland_socket" 2>/dev/null || true
                )
                if [[ $socket_in_pv != yes ]]; then
                    log_line "Adrenalina: o socket Wayland não está visível dentro do Pressure Vessel; usando SDL/X11."
                    backend_effective=sdl
                    for ((arg_index = 0; arg_index < ${#gamescope_args[@]}; arg_index++)); do
                        if [[ ${gamescope_args[arg_index]} == --backend ]]; then
                            gamescope_args[arg_index+1]=sdl
                            break
                        fi
                    done
                    export SDL_VIDEODRIVER=x11 PROTON_ENABLE_WAYLAND=0
                    if command -v xrandr >/dev/null 2>&1; then
                        x11_output=$(xrandr_output_geometry "$selected_display" || true)
                        if [[ $x11_output =~ ^[0-9]{3,5}x[0-9]{3,5}$ ]]; then
                            output_width=${x11_output%x*}
                            output_height=${x11_output#*x}
                            for ((arg_index = 0; arg_index < ${#gamescope_args[@]}; arg_index++)); do
                                case ${gamescope_args[arg_index]} in
                                    -W) gamescope_args[arg_index+1]=$output_width; ((arg_index += 1)) ;;
                                    -H) gamescope_args[arg_index+1]=$output_height; ((arg_index += 1)) ;;
                                esac
                            done
                            log_line "Adrenalina: saída XWayland do monitor $selected_display após fallback=${output_width}x${output_height}."
                        fi
                    fi
                fi
            fi
            export LD_LIBRARY_PATH="$runtime/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
            export PATH="$runtime/bin:$PATH"
            export XDG_DATA_DIRS="$runtime/share${XDG_DATA_DIRS:+:$XDG_DATA_DIRS}"
            export WLR_XWAYLAND="$runtime/bin/Xwayland"
            log_line "Adrenalina: Gamescope dentro do Steam Runtime; runtime=${command_args[entry]}; args=${gamescope_args[*]}"
            # Pressure Vessel creates its writable /usr override dynamically.
            # Wait for that filesystem event (up to 60 s) before Gamescope
            # starts; the helper uses inotify rather than a fixed sleep loop.
            xkb_timeout=${EMBERGPU_XKBCOMP_TIMEOUT:-60}
            if [[ ! $xkb_timeout =~ ^[0-9]{1,3}$ ]] || ((xkb_timeout < 1 || xkb_timeout > 600)); then
                xkb_timeout=60
            fi
            if [[ -x $runtime/bin/ember-inotify-wait ]]; then
                if "$runtime/bin/ember-inotify-wait" "$pressure_vessel_root" "$xkb_timeout" \
                    >/dev/null 2>>"$log_file"; then
                    staged_xkbcomp=0
                    for bin in "$pressure_vessel_root"/var/tmp-*/usr/bin; do
                        [[ -d $bin ]] || continue
                        if [[ ! -f $bin/xkbcomp ]] || ! cmp -s "$runtime/bin/xkbcomp" "$bin/xkbcomp"; then
                            if cp "$runtime/bin/xkbcomp" "$bin/xkbcomp" 2>/dev/null; then
                                chmod 755 "$bin/xkbcomp" 2>/dev/null || true
                                staged_xkbcomp=1
                            fi
                        fi
                    done
                    if ((staged_xkbcomp)); then
                        log_line "Adrenalina: xkbcomp copiado após evento do Pressure Vessel (limite=${xkb_timeout}s)."
                    else
                        log_line "Adrenalina: Pressure Vessel estava pronto; xkbcomp já existia (limite=${xkb_timeout}s)."
                    fi
                else
                    log_line "Adrenalina: tempo limite de ${xkb_timeout}s esperando o diretório xkbcomp; iniciando Gamescope mesmo assim."
                fi
            else
                log_line "Adrenalina: helper inotify ausente; xkbcomp não foi copiado para o Pressure Vessel."
            fi
            pv_command=(/bin/sh -c '
                runtime=$1
                log_file=$2
                backend=$3
                shift 3
                export LD_LIBRARY_PATH="$runtime/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
                export PATH="$runtime/bin:$PATH"
                export XDG_DATA_DIRS="$runtime/share${XDG_DATA_DIRS:+:$XDG_DATA_DIRS}"
                export WLR_XWAYLAND="$runtime/bin/Xwayland"
                # Pressure Vessel exports VK_DRIVER_FILES for current Vulkan
                # loaders. The bundled Gamescope loader may be older and only
                # read VK_ICD_FILENAMES, so provide the equivalent alias.
                unset ENABLE_VKBASALT VKBASALT_CONFIG_FILE VKBASALT_LOG_FILE VKBASALT_LOG_LEVEL VK_ADD_IMPLICIT_LAYER_PATH
                # Pressure Vessel lists both 64-bit and 32-bit ICD manifests.
                # Gamescope is 64-bit; exposing the i686 manifests can make
                # older Vulkan loaders fail vkCreateInstance with -9.
                icd_candidates=${VK_DRIVER_FILES:-${VK_ICD_FILENAMES-}}
                icd_list=
                old_ifs=$IFS
                IFS=:
                # Use one hardware ICD for the compositor. Some older bundled
                # loaders fail when the full multi-architecture
                # list (including virtual/software ICDs) is passed through.
                for preferred in radeon nvidia intel_icd intel_hasvk nouveau virtio lvp; do
                    for icd in $icd_candidates; do
                        case $icd in
                            *"/$preferred"*.x86_64.json) icd_list=$icd; break ;;
                        esac
                    done
                    [ -n "$icd_list" ] && break
                done
                IFS=$old_ifs
                if [ -n "$icd_list" ]; then
                    export VK_ICD_FILENAMES=$icd_list
                    # Newer loaders prefer VK_DRIVER_FILES over the legacy
                    # VK_ICD_FILENAMES variable, so sanitize both variables.
                    export VK_DRIVER_FILES=$icd_list
                fi
                if [ "$backend" = sdl ]; then
                    export PROTON_ENABLE_WAYLAND=0 SDL_VIDEODRIVER=x11
                else
                    export PROTON_ENABLE_WAYLAND=0
                    unset SDL_VIDEODRIVER
                fi
                exec "$runtime/bin/gamescope-brokey" "$@"
            ' adrenalina-gamescope "$runtime" "$log_file" "$backend_effective" "${gamescope_args[@]}" -- "${game[@]}")
            if ((mangoapp_enabled)); then
                pv_command=(env "${mangoapp_env[@]}" "${pv_command[@]}")
            fi
            if run_logged "${prefix[@]}" -- "${pv_command[@]}"; then result=0; else result=$?; fi
            log_line "Adrenalina: Gamescope terminou com código $result."
            if ((mangoapp_enabled)) && [[ -n $game_title ]]; then
                safe_game_name=$(printf '%s' "$game_title" | LC_ALL=C sed 's/[^A-Za-z0-9._-]/_/g')
                for mango_log in "$mango_log_dir"/mangoapp_*.csv; do
                    [[ -f $mango_log ]] || continue
                    modified=$(stat -c %Y "$mango_log" 2>/dev/null || printf 0)
                    ((modified >= mango_log_started)) || continue
                    target="$mango_log_dir/${safe_game_name}_${mango_log##*/mangoapp_}"
                    if [[ ! -e $target ]] && mv -- "$mango_log" "$target" 2>/dev/null; then
            log_line "Adrenalina: sessão MangoApp associada a $game_title"
                    fi
                done
            fi
            exit "$result"
        fi
    fi
fi

# If a Steam update changes its private Pressure Vessel entry point, make this
# one launch usable without Gamescope rather than blocking the game entirely.
if [[ ${FLATPAK_ID-} == com.valvesoftware.Steam ]]; then
    for argument in "${command_args[@]}"; do
        case $argument in
            *pressure-vessel*|*/SteamLinuxRuntime*/*)
                log_line 'Adrenalina: formato do Steam Runtime não reconhecido; este lançamento seguirá sem Gamescope.'
                if command -v notify-send >/dev/null 2>&1; then
                    notify-send --app-name=Adrenalina 'Gamescope ignorado nesta execução' \
                        'A estrutura do Steam Runtime mudou. O jogo será iniciado sem Gamescope; atualize o Adrenalina para reativá-lo.' \
                        >/dev/null 2>&1 &
                fi
                exec "${command_args[@]}"
                ;;
        esac
    done
fi

# Commands without Pressure Vessel still keep post-processing on the game
# and MangoApp on the compositor. Never inject vkBasalt into Gamescope itself.
game_env=()
if [[ ${command_args[0]-} == env ]]; then
    consumed=1
    while ((consumed < ${#command_args[@]})) && [[ ${command_args[consumed]} == *=* ]]; do
        assignment=${command_args[consumed]}
        case $assignment in
            MANGOHUD=1) mangoapp_enabled=1 ;;
            MANGOHUD_CONFIG=*|MANGOHUD_CONFIGFILE=*|MANGOHUD_LOG_LEVEL=*) mangoapp_env+=("$assignment") ;;
            *) game_env+=("$assignment") ;;
        esac
        ((consumed += 1))
    done
    command_args=("${command_args[@]:consumed}")
fi
for name in ENABLE_VKBASALT VKBASALT_CONFIG_FILE VKBASALT_LOG_FILE VKBASALT_LOG_LEVEL VK_ADD_IMPLICIT_LAYER_PATH; do
    if [[ -v $name ]]; then game_env+=("$name=${!name}"); unset "$name"; fi
done
if ((${#game_env[@]})); then command_args=(env "${game_env[@]}" "${command_args[@]}"); fi
if ((mangoapp_enabled)); then
    if [[ ! -x "$mangohud_runtime/bin/mangoapp" ]] || ! prepare_mangoapp_helper; then
        disable_missing_mangoapp
    else
        [[ " ${gamescope_args[*]} " == *" --mangoapp "* ]] || gamescope_args+=(--mangoapp)
        mangoapp_env+=(MANGOHUD=0 "PATH=$mangoapp_helper_dir:$mangohud_runtime/bin:$runtime/bin:$PATH")
        if ! has_mangoapp_config_file; then
            mangoapp_env+=("MANGOHUD_CONFIGFILE=$config_dir/MangoHud.conf")
        fi
        command_args=(env -u MANGOHUD_CONFIG -u MANGOHUD_CONFIGFILE -u MANGOHUD_LOG_LEVEL MANGOHUD=0 "${command_args[@]}")
    fi
fi
export LD_LIBRARY_PATH="$runtime/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export PATH="$runtime/bin:$PATH"
export XDG_DATA_DIRS="$runtime/share${XDG_DATA_DIRS:+:$XDG_DATA_DIRS}"
export WLR_XWAYLAND="$runtime/bin/Xwayland"
log_line "Adrenalina: iniciando Gamescope pelo launcher do jogo: ${gamescope_args[*]} -- ${command_args[*]}"
if run_logged env "${mangoapp_env[@]}" "$runtime/bin/gamescope-brokey" "${gamescope_args[@]}" -- "${command_args[@]}"; then
    result=0
else
    result=$?
fi
log_line "Adrenalina: Gamescope terminou com código $result."
exit "$result"
