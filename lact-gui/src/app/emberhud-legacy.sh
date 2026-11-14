#!/bin/sh
# EmberGPU launcher: delegate Vulkan and OpenGL injection to upstream MangoHud.
config_dir=${0%/*}
if [ -f "$config_dir/MangoHud.conf" ]; then
    export MANGOHUD_CONFIGFILE="$config_dir/MangoHud.conf"
fi
runner=$(command -v mangohud 2>/dev/null || true)
if [ -z "$runner" ]; then
    for candidate in /usr/lib/extensions/vulkan/MangoHud/bin/mangohud /app/utils/bin/mangohud; do
        if [ -x "$candidate" ]; then
            runner=$candidate
            break
        fi
    done
fi
if [ -n "$runner" ]; then
    printf 'EmberGPU: runner=%s; config=%s\n' "$runner" "${MANGOHUD_CONFIGFILE-}" > "$config_dir/emberhud-launch.log" 2>/dev/null || true
    exec "$runner" "$@"
fi
printf 'EmberGPU: MangoHud launcher not found; FPS measurement unavailable.\n' > "$config_dir/emberhud-launch.log" 2>/dev/null || true
printf 'EmberGPU: MangoHud launcher not found; FPS measurement unavailable.\n' >&2
exec "$@"
