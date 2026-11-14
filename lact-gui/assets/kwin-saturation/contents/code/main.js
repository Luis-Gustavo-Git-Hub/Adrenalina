var currentSaturation = Number(readConfig("Saturation", 1.0));
var activeWindows = [];

function findEntry(window) {
    for (var i = 0; i < activeWindows.length; i++) {
        if (activeWindows[i].window === window) {
            return i;
        }
    }
    return -1;
}

function applyToWindow(window) {
    if (!window) {
        return;
    }

    var index = findEntry(window);
    if (index >= 0) {
        effect.cancel(activeWindows[index].animationId);
        activeWindows.splice(index, 1);
    }

    var animationId = effect.set(
        window,
        Effect.Saturation,
        1,
        currentSaturation,
        1.0,
        0,
        QEasingCurve.Linear,
        0,
        false,
        true
    );
    activeWindows.push({ window: window, animationId: animationId });
}

function applyToAllWindows() {
    var windows = effects.stackingOrder;
    for (var i = 0; i < windows.length; i++) {
        applyToWindow(windows[i]);
    }
}

function removeWindow(window) {
    var index = findEntry(window);
    if (index >= 0) {
        effect.cancel(activeWindows[index].animationId);
        activeWindows.splice(index, 1);
    }
}

function reloadSaturation() {
    var value = Number(readConfig("Saturation", 1.0));
    if (!isFinite(value)) {
        value = 1.0;
    }
    currentSaturation = Math.max(0.0, Math.min(2.0, value));
    applyToAllWindows();
}

effects.windowAdded.connect(applyToWindow);
effects.windowClosed.connect(removeWindow);
effect.configChanged.connect(reloadSaturation);
applyToAllWindows();
