// Windows and Linux only: there the page gets the keyboard and no menu sees it.
// On macOS the menu does this. Runs in Odoo pages and in our own interface.
(() => {
    "use strict";
    if (window.top !== window) {
        return;
    }
    const ACTIONS = {
        "Ctrl+T": "new-tab",
        "Ctrl+W": "close-tab",
        "Ctrl+R": "reload",
        "F5": "reload",
        "Ctrl+Shift+R": "hard-reload",
        "Alt+ArrowLeft": "back",
        "Alt+ArrowRight": "forward",
        "Ctrl++": "zoom-in",
        "Ctrl+Shift++": "zoom-in",
        "Ctrl+=": "zoom-in",
        "Ctrl+-": "zoom-out",
        "Ctrl+0": "zoom-reset",
        "Ctrl+Tab": "next-tab",
        "Ctrl+Shift+Tab": "previous-tab",
        "Ctrl+Shift+T": "reopen-tab",
        "Ctrl+Shift+K": "find",
        "Ctrl+F": "find-in-page",
        "Ctrl+D": "favorite",
        "Ctrl+Shift+D": "developer-mode",
        "Ctrl+Shift+I": "inspect",
        "Ctrl+Shift+S": "hide-tabs",
        "Ctrl+Shift+E": "move-tabs",
        "Ctrl+Shift+L": "side-by-side",
        "Ctrl+Shift+PageUp": "tab-back",
        "Ctrl+Shift+PageDown": "tab-forward",
        "Ctrl+J": "downloads",
    };
    // The letter on the key, since layouts move them around. Where the layout has
    // other letters, such as Cyrillic, the place of the key on a US keyboard.
    const name = ({ key, code }) => {
        if (/^[a-z]$/i.test(key)) return key.toUpperCase();
        // Each layout has these somewhere else, and the number pad has them too.
        if (/^[-+=0]$/.test(key)) return key;
        return key.length > 1 ? key : code.replace(/^Key/, "");
    };
    const internals = window.__TAURI_INTERNALS__;
    addEventListener(
        "keydown",
        (event) => {
            // AltGr types characters, and Windows reports it as Ctrl+Alt.
            if (!event.isTrusted || event.metaKey || event.getModifierState("AltGraph")) {
                return;
            }
            const keys = [event.ctrlKey && "Ctrl", event.altKey && "Alt", event.shiftKey && "Shift", name(event)];
            const action = ACTIONS[keys.filter(Boolean).join("+")];
            if (action) {
                event.preventDefault();
                event.stopImmediatePropagation();
                internals.invoke("shortcut", { action }).catch((error) => console.warn(action, error));
            }
        },
        true,
    );
})();
