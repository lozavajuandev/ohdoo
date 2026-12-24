// Draws a line on the top edge of a page, so that nobody takes the real company
// for the copy they practice on. It is thin enough to lie on the empty edge of
// the bar of Odoo, lets every click through and is not printed. Without a kind it
// takes the line away. Any script of the page can remove it: it is a reminder and
// protects nothing.
(kind) => {
    "use strict";
    const NAME = "ohdoo-kind";
    const COLORS = { production: "#d92d20", test: "#1570cd" };
    const memory = Symbol.for("ohdoo.kind");
    const old = document.querySelector(NAME);
    if (!COLORS[kind]) {
        old?.remove();
        return;
    }
    if (!window[memory]) {
        window[memory] = new CSSStyleSheet();
        window[memory].replaceSync(`
            ${NAME} { all: initial; position: fixed; inset: 0 0 auto; height: 4px; z-index: 2147483647; pointer-events: none; }
            ${Object.entries(COLORS).map(([one, color]) => `${NAME}[of="${one}"] { background: ${color}; }`).join("\n")}
            @media print { ${NAME} { display: none; } }`);
    }
    if (!document.adoptedStyleSheets.includes(window[memory])) {
        document.adoptedStyleSheets = [...document.adoptedStyleSheets, window[memory]];
    }
    const line = old ?? document.createElement(NAME);
    line.setAttribute("of", kind);
    line.setAttribute("aria-hidden", "true");
    if (!old) document.documentElement.append(line);
}
