// Runs in every Odoo page before its own code. It replaces three browser
// features that a system webview does not offer, and says when the page gets the
// keyboard, which the webview does not tell either.
(() => {
    "use strict";
    if (window.top !== window || location.origin !== "__INSTANCE_ORIGIN__") {
        return;
    }
    const internals = window.__TAURI_INTERNALS__;
    const call = (command, args) =>
        internals.invoke(command, args).catch((error) => console.warn(command, error));

    // Odoo creates `new Notification(...)` when a message arrives.
    class Notification extends EventTarget {
        static permission = "granted";
        static maxActions = 0;
        static requestPermission(callback) {
            callback?.("granted");
            return Promise.resolve("granted");
        }
        constructor(title, { body = "", icon = "", tag = "", data = null } = {}) {
            super();
            Object.assign(this, { title: String(title), body: String(body), icon, tag, data });
            call("bridge_notify", { title: this.title, body: this.body });
        }
        close() {}
    }
    Object.defineProperty(window, "Notification", { value: Notification, writable: true, configurable: true });

    const permissions = navigator.permissions;
    if (permissions) {
        const query = permissions.query.bind(permissions);
        permissions.query = (descriptor) =>
            descriptor?.name === "notifications"
                ? Promise.resolve(Object.assign(new EventTarget(), { name: "notifications", state: "granted", onchange: null }))
                : query(descriptor);
    }

    // Odoo shows "popup blocked" unless it gets a window back.
    const open = window.open.bind(window);
    window.open = (url, target, features) => {
        let destination;
        try {
            destination = new URL(url, document.baseURI);
        } catch {
            return open(url, target, features);
        }
        if (!url || !["http:", "https:"].includes(destination.protocol)) {
            return open(url, target, features);
        }
        if (["_self", "_top", "_parent"].includes(target)) {
            location.assign(destination);
            return window;
        }
        call("bridge_open", { url: destination.href });
        return { closed: false, opener: null, focus() {}, blur() {}, postMessage() {}, close() { this.closed = true; } };
    };

    // A busy page hears of the keyboard late, perhaps when the person has already
    // gone to the other page. So the app asks for `here` before it believes it.
    const here = Symbol.for("ohdoo.here");
    const came = () => {
        window[here] = true;
        call("bridge_focus");
    };
    addEventListener("focus", came);
    addEventListener("blur", () => {
        const inside = document.activeElement;
        window[here] = inside instanceof HTMLIFrameElement;
        try {
            // It went into a part of the page, which hears of the next time alone.
            if (window[here]) inside.contentWindow.addEventListener("focus", came);
        } catch {
            // Of another site, so it cannot be heard.
        }
    });

    window.print = () => void call("bridge_print");
})();
