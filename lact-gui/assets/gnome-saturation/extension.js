import Clutter from 'gi://Clutter';
import Cogl from 'gi://Cogl';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import GObject from 'gi://GObject';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const CONFIG_PATH = GLib.build_filenamev([
    GLib.get_user_config_dir(), 'embergpu', 'saturation-profiles.json',
]);

// GNOME 51 removed Shell.GLSLEffect and uses Clutter.ShaderEffect instead.
const USE_SHADER_EFFECT = !Shell.GLSLEffect;
const SHADER_DECLARATIONS = `${USE_SHADER_EFFECT ? 'uniform sampler2D tex;' : ''}
uniform float saturation_factor;`;
const SHADER_CODE = `${USE_SHADER_EFFECT
    ? 'cogl_color_out = cogl_color_in * texture2D (tex, vec2 (cogl_tex_coord_in[0].xy));'
    : ''}
vec3 color = cogl_color_out.rgb;
float luminance = dot(color, vec3(0.2126, 0.7152, 0.0722));
cogl_color_out.rgb = mix(vec3(luminance), color, saturation_factor);`;

let staticSnippet = null;
let SaturationEffect;

if (USE_SHADER_EFFECT) {
    SaturationEffect = GObject.registerClass(
        class EmberGpuSaturationEffect extends Clutter.ShaderEffect {
            constructor(params = {}) {
                super(params);
            }

            vfunc_get_static_snippet() {
                if (!staticSnippet) {
                    staticSnippet = Cogl.Snippet.new(
                        Cogl.SnippetHook.FRAGMENT,
                        SHADER_DECLARATIONS,
                        null
                    );
                    staticSnippet.set_replace(SHADER_CODE);
                }
                return staticSnippet;
            }

            setFactor(factor) {
                this.set_uniform_float('saturation_factor', 1, [factor]);
                this.queue_repaint();
            }
        }
    );
} else {
    SaturationEffect = GObject.registerClass(
        class EmberGpuSaturationEffect extends Shell.GLSLEffect {
            constructor(params = {}) {
                super(params);
                this._factorUniform = this.get_uniform_location('saturation_factor');
            }

            vfunc_build_pipeline() {
                const hook = Cogl.SnippetHook
                    ? Cogl.SnippetHook.FRAGMENT
                    : Shell.SnippetHook.FRAGMENT;
                this.add_glsl_snippet(hook, SHADER_DECLARATIONS, SHADER_CODE, false);
            }

            setFactor(factor) {
                this.set_uniform_float(this._factorUniform, 1, [factor]);
                this.queue_repaint();
            }
        }
    );
}

export default class EmberGpuSaturation extends Extension {
    enable() {
        this._effect = new SaturationEffect();

        // uiGroup is above the compositor's window group, so this effect is
        // rendered over normal and fullscreen windows alike.
        Main.layoutManager.uiGroup.add_effect(this._effect);

        // Prevent direct scanout from bypassing the compositor effect.
        if (Meta.disable_unredirect_for_display)
            Meta.disable_unredirect_for_display(global.display);
        else
            global.compositor.disable_unredirect();

        this._focusId = global.display.connect(
            'notify::focus-window', () => this._applyForFocus()
        );
        this._monitor = Gio.File.new_for_path(CONFIG_PATH).monitor_file(
            Gio.FileMonitorFlags.NONE, null
        );
        this._monitorId = this._monitor.connect(
            'changed', () => this._applyForFocus()
        );
        this._applyForFocus();
    }

    _readConfig() {
        try {
            const [ok, contents] = GLib.file_get_contents(CONFIG_PATH);
            if (!ok)
                return {default: 1.0, games: {}};
            return JSON.parse(new TextDecoder().decode(contents));
        } catch (_) {
            return {default: 1.0, games: {}};
        }
    }

    _steamAppId(window) {
        if (!window)
            return null;
        const pid = window.get_pid();
        if (!pid || pid <= 0)
            return null;
        try {
            const [ok, contents] = GLib.file_get_contents(`/proc/${pid}/environ`);
            if (!ok)
                return null;
            const entries = new TextDecoder().decode(contents).split('\0');
            for (const key of ['SteamAppId', 'SteamGameId', 'STEAM_COMPAT_APP_ID']) {
                const match = entries.find(entry => entry.startsWith(`${key}=`));
                const value = match?.slice(key.length + 1);
                if (value && /^\d+$/.test(value))
                    return value;
            }
        } catch (_) {
            // Some sandboxed games do not expose their environment through /proc.
        }
        return null;
    }

    _applyForFocus() {
        if (!this._effect)
            return;
        const config = this._readConfig();
        const appId = this._steamAppId(global.display.focus_window);
        const factor = appId && config.games?.[appId] !== undefined
            ? Number(config.games[appId])
            : Number(config.default ?? 1.0);
        const safeFactor = Number.isFinite(factor)
            ? Math.max(0.0, Math.min(2.0, factor))
            : 1.0;
        this._effect.setFactor(safeFactor);
    }

    disable() {
        if (this._focusId)
            global.display.disconnect(this._focusId);
        if (this._monitorId)
            this._monitor.disconnect(this._monitorId);
        this._monitor?.cancel();
        if (this._effect)
            Main.layoutManager.uiGroup.remove_effect(this._effect);
        this._effect = null;
        if (Meta.enable_unredirect_for_display)
            Meta.enable_unredirect_for_display(global.display);
        else
            global.compositor.enable_unredirect();
        this._monitor = null;
    }
}
