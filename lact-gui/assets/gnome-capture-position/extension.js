// SPDX-License-Identifier: MIT
import GLib from 'gi://GLib';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const APP_ID = 'io.github.HawkofLight.EmberGPU';
const TITLE = 'Captura rápida';
const BOTTOM_MARGIN = 56;

function isCapturePanel(window) {
    return window?.get_title() === TITLE &&
        [window.get_sandboxed_app_id(), window.get_gtk_application_id(), window.get_wm_class()]
            .includes(APP_ID);
}

export default class CapturePosition extends Extension {
    enable() {
        this._pending = new Map();
        this._signals = ['map', 'size-changed'].map(signal =>
            global.window_manager.connect(signal, (_wm, actor) => this._queue(actor.meta_window)));
        for (const actor of global.get_window_actors())
            this._queue(actor.meta_window);
    }

    disable() {
        for (const signal of this._signals)
            global.window_manager.disconnect(signal);
        for (const source of this._pending.values())
            GLib.Source.remove(source);
        this._pending.clear();
    }

    _queue(window) {
        if (!isCapturePanel(window) || this._pending.has(window))
            return;
        const source = GLib.idle_add(GLib.PRIORITY_DEFAULT_IDLE, () => {
            this._pending.delete(window);
            if (window.get_compositor_private() && isCapturePanel(window))
                this._place(window);
            return GLib.SOURCE_REMOVE;
        });
        this._pending.set(window, source);
    }

    _place(window) {
        const monitor = Main.layoutManager.primaryMonitor;
        if (!monitor)
            return;
        const area = window.get_work_area_for_monitor(monitor.index);
        const frame = window.get_frame_rect();
        if (frame.width <= 0 || frame.height <= 0)
            return;
        const center = monitor.x + (monitor.width - frame.width) / 2;
        const maxX = Math.max(area.x, area.x + area.width - frame.width);
        const x = Math.round(Math.max(area.x, Math.min(center, maxX)));
        const bottom = Math.min(monitor.y + monitor.height - BOTTOM_MARGIN, area.y + area.height);
        const y = Math.max(area.y, bottom - frame.height);
        if (frame.x === x && frame.y === y)
            return;
        window.move_frame(false, x, y);
        const placed = window.get_frame_rect();
        console.info(`[Adrenalina Capture Position] panel=${placed.x},${placed.y} ${placed.width}×${placed.height}; target=${x},${y}; monitor=${monitor.width}×${monitor.height}`);
    }
}
