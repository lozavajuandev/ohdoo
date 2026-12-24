// The box to find a text in the page. It is a small view of its own over the page, so
// that nothing else moves when it comes.
const { invoke, transformCallback } = window.__TAURI_INTERNALS__;

const TEXT = {
    en: { seek: "Find in the page", before: "Previous match", after: "Next match", enough: "Stop finding", none: "None" },
    es: {
        seek: "Buscar en la página", before: "Coincidencia anterior", after: "Coincidencia siguiente",
        enough: "Dejar de buscar", none: "Ninguna",
    },
};
const language = navigator.language.startsWith("es") ? "es" : "en";
const text = TEXT[language];
const $ = (selector) => document.querySelector(selector);
const field = $("#seek input");

document.documentElement.lang = language;
// Only there the app cuts the corners of the view.
document.documentElement.toggleAttribute("data-round", navigator.platform.startsWith("Mac"));
field.placeholder = field.ariaLabel = text.seek;
for (const id of ["before", "after", "enough"]) $(`#${id}`).title = $(`#${id}`).ariaLabel = text[id];

/** The number changes when the person asks for the box again, which goes back to it. */
let asked = null;
function draw(finding) {
    if (finding === asked) return;
    asked = finding;
    if (finding === null) return;
    field.focus();
    field.select();
    seek(0);
}

let latest = 0;
// One after the other: a search that ended out of turn would leave the marks of an
// older text, or bring them back after the end.
let searches = Promise.resolve();
const inTurn = (job) => (searches = searches.then(job).catch((error) => console.warn(error)));
function seek(step) {
    const turn = ++latest;
    inTurn(async () => {
        // Someone who types fast waits for the last letter only.
        if (turn !== latest && !step) return;
        const wanted = field.value;
        const { at, of } = await invoke("ui_find_in_page", { text: wanted, step });
        if (turn !== latest) return;
        const output = $("#seek output");
        const found = of ? `${at}/${of >= 999 ? "999+" : of}` : text.none;
        output.textContent = wanted.trim() ? found : "";
        output.toggleAttribute("data-none", !of);
    });
}
function stop() {
    latest++;
    inTurn(() => invoke("ui_stop_finding"));
}

field.addEventListener("input", () => seek(0));
$("#seek").addEventListener("submit", (event) => {
    event.preventDefault();
    seek(1);
});
$("#before").addEventListener("click", () => seek(-1));
$("#enough").addEventListener("click", stop);
addEventListener("keydown", (event) => {
    if (event.isComposing) return;
    if (event.key === "Escape") stop();
    else if (event.key === "Enter" && event.shiftKey && event.target === field) seek(-1);
    else return;
    event.preventDefault();
});

await invoke("plugin:event|listen", {
    event: "finding",
    target: { kind: "Any" },
    handler: transformCallback(({ payload }) => draw(payload)),
});
draw((await invoke("ui_state")).finding);
