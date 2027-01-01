import { agentsView } from "./agents.js";
import { recordView } from "./record.js";

const { invoke, transformCallback } = window.__TAURI_INTERNALS__;

const TEXT = {
    en: {
        instances: "Instances", manage: "Instances: open, add or remove", add: "Add an instance", address: "Address", name: "Name (optional)",
        connect: "Connect", newTab: "New tab", close: "Close tab", remove: "Remove", sure: "Remove and sign out?",
        edit: "Edit", save: "Save", cancel: "Cancel", rename: "Name", color: "Color", up: "Move up", down: "Move down",
        unread: (count) => `${count} unread`,
        kind: "Environment", kinds: { unmarked: "Unmarked", production: "Production", test: "Test" },
        kindHint: "Production and test show a line on the top edge of every page.",
        hosts: "Sites to sign in",
        hostsHint: "Only if you sign in through another site. With Microsoft it is login.microsoftonline.com. Google does not let you sign in from an app like this one.",
        agentsRead: "AI agents can read it",
        agentsReadHint: "With your session and permissions, and without changing anything. What they read goes to the company of the agent.",
        agents: {
            title: "AI agents", about: "Connect an agent, such as Claude, Cursor or Codex, to ask about your Odoo. It can look for records, read them, add them up and compare them, only in the instances you choose.",
            first: "To start, edit an instance and turn on “AI agents can read it”.",
            out: "Ohdoo could not open the door for the agents. Close and open the app to try again.",
            command: "Copy the command for Claude Code", config: "Copy the configuration for others", copied: "Copied",
            shared: "open to agents", someone: "An agent", failed: "no answer",
            tools: {
                list_accounts: "Listed the instances", current_page: "Looked at the page in front", find_models: "Looked for a model",
                describe_model: "Read the fields", search_records: "Searched", read_records: "Read",
                group_records: "Added up", compare_record: "Compared", show_record: "Opened",
            },
        },
        left: "Tabs on the left", top: "Tabs on top", hide: "Hide the tabs", show: "Keep the tabs in sight",
        empty: "Write the address of your Odoo.", invalid: "That address is not valid.",
        insecure_http: "That address is not encrypted. Use https://, or localhost for tests.",
        has_credentials: "Remove the user and password from the address.",
        invalid_host: "Write the name of each site, such as login.microsoftonline.com.",
        downloads: "Downloads", noDownloads: "Files you save from Odoo appear here until you close the app.",
        running: "Saving…", done: "Show in folder", failed: "Not saved", asleep: "Asleep: loads when you open it",
        heavy: (gigabytes) => `This page uses ${gigabytes} GB of memory\nClick to load it again and free what it has piled up`,
        developer: {
            off: "Developer mode of Odoo: off\nClick to turn it on, double-click to load the assets too",
            on: "Developer mode of Odoo: on\nClick to turn it off, double-click to load the assets too",
            assets: "Developer mode of Odoo: on, with assets\nClick to turn it off",
        },
        find: "Find a tab, favorite or instance", nothing: "Nothing matches.", closed: "Closed", open: "New tab", favorite: "Favorite",
        compareWith: "Compare with", nobody: "No other account", filterFields: "Filter the fields", onlyDifferences: "Only what differs",
        whatItReads: "This is what each database keeps, not what you are typing. It leaves out messages, files and what Odoo works out each time. Nothing changes in Odoo.",
        record: {
            back: "Back to the page", backTo: (name) => `Back to ${name}`, reading: "Reading…", field: "Field",
            none: "This page does not show a record. Open one, such as a contact or an order, and try again.",
            equal: "Both have the same in every field.", differing: (count, all) => (count === 1 ? `1 field of ${all} differs.` : `${count} fields of ${all} differ.`),
            another: "They have the same number, but they were created at different moments. They may be two different records.",
            notThere: (name) => `${name} does not have this record, or you may not see it there.`,
            missing: "Not here", yes: "Yes", no: "No", more: (count) => `and ${count} more`, written: (when) => `Changed ${when}`,
            open: (name) => `See the fields of ${name}`,
            signed_out: (name) => `Sign in to ${name} and try again.`, signIn: (name) => `Open ${name}`,
            unreachable: (name) => `${name} did not answer.`, late: (name) => `${name} took too long to answer.`,
            refused: (name, message) => `${name} answered: ${message}`,
        },
        menu: {
            reload: "Reload", duplicate: "Duplicate", open_in: "Open in another account",
            inspect: "Fields of the record", compare: "Compare the record with",
            copy_url: "Copy URL", browser: "Open in the browser",
            beside: "Show next to the active tab", separate: "Stop showing side by side",
            star: "Add to favorites", unstar: "Remove from favorites", pin: "Pin", unpin: "Unpin", sleep: "Put to sleep", sleep_unsaved: "Cannot sleep: it has unsaved work",
            sleep_needed: "Cannot sleep: it receives your messages", sleep_others: "Put the other tabs to sleep",
            close: "Close", close_others: "Close the other tabs", close_right: "Close the tabs to the right",
            close_below: "Close the tabs below", reopen: "Reopen the last closed tab",
        },
    },
    es: {
        instances: "Instancias", manage: "Instancias: abrir, agregar o quitar", add: "Agregar una instancia", address: "Dirección", name: "Nombre (opcional)",
        connect: "Conectar", newTab: "Nueva pestaña", close: "Cerrar pestaña", remove: "Quitar", sure: "¿Quitar y cerrar sesión?",
        edit: "Editar", save: "Guardar", cancel: "Cancelar", rename: "Nombre", color: "Color", up: "Subir", down: "Bajar",
        unread: (count) => `${count} sin leer`,
        kind: "Entorno", kinds: { unmarked: "Sin marcar", production: "Producción", test: "Pruebas" },
        kindHint: "Producción y pruebas muestran una línea en el borde superior de cada página.",
        hosts: "Sitios para iniciar sesión",
        hostsHint: "Solo si inicias sesión a través de otro sitio. Con Microsoft es login.microsoftonline.com. Google no deja iniciar sesión desde una app como esta.",
        agentsRead: "Los agentes de IA pueden leerla",
        agentsReadHint: "Con tu sesión y tus permisos, y sin cambiar nada. Lo que leen llega a la empresa del agente.",
        agents: {
            title: "Agentes de IA", about: "Conecta un agente, como Claude, Cursor o Codex, para preguntarle por tu Odoo. Puede buscar registros, leerlos, sumarlos y compararlos, solo en las instancias que elijas.",
            first: "Para empezar, edita una instancia y activa «Los agentes de IA pueden leerla».",
            out: "Ohdoo no pudo abrir la puerta para los agentes. Cierra y abre la app para intentarlo de nuevo.",
            command: "Copiar el comando para Claude Code", config: "Copiar la configuración para otros", copied: "Copiado",
            shared: "abierta a los agentes", someone: "Un agente", failed: "sin respuesta",
            tools: {
                list_accounts: "Listó las instancias", current_page: "Miró la página de delante", find_models: "Buscó un modelo",
                describe_model: "Leyó los campos", search_records: "Buscó", read_records: "Leyó",
                group_records: "Sumó", compare_record: "Comparó", show_record: "Abrió",
            },
        },
        left: "Pestañas a la izquierda", top: "Pestañas arriba", hide: "Ocultar las pestañas", show: "Dejar las pestañas a la vista",
        empty: "Escribe la dirección de tu Odoo.", invalid: "Esa dirección no es válida.",
        insecure_http: "Esa dirección no va cifrada. Usa https://, o localhost para pruebas.",
        has_credentials: "Quita el usuario y la contraseña de la dirección.",
        invalid_host: "Escribe el nombre de cada sitio, como login.microsoftonline.com.",
        downloads: "Descargas", noDownloads: "Los archivos que guardes desde Odoo aparecen aquí hasta que cierres la app.",
        running: "Guardando…", done: "Ver en la carpeta", failed: "No se guardó", asleep: "Dormida: carga cuando la abras",
        heavy: (gigabytes) => `Esta página usa ${gigabytes} GB de memoria\nClic para cargarla de nuevo y liberar lo que ha acumulado`,
        developer: {
            off: "Modo desarrollador de Odoo: apagado\nClic para activarlo, doble clic para cargar también los assets",
            on: "Modo desarrollador de Odoo: activo\nClic para apagarlo, doble clic para cargar también los assets",
            assets: "Modo desarrollador de Odoo: activo, con assets\nClic para apagarlo",
        },
        find: "Buscar una pestaña, favorita o instancia", nothing: "Nada coincide.", closed: "Cerrada", open: "Nueva pestaña", favorite: "Favorita",
        compareWith: "Comparar con", nobody: "Ninguna otra cuenta", filterFields: "Filtrar los campos", onlyDifferences: "Solo lo que cambia",
        whatItReads: "Es lo que guarda cada base de datos, no lo que estés escribiendo. No incluye mensajes, archivos ni lo que Odoo calcula cada vez. No cambia nada en Odoo.",
        record: {
            back: "Volver a la página", backTo: (name) => `Volver a ${name}`, reading: "Leyendo…", field: "Campo",
            none: "Esta página no muestra un registro. Abre uno, como un contacto o un pedido, y vuelve a intentarlo.",
            equal: "Las dos tienen lo mismo en todos los campos.", differing: (count, all) => (count === 1 ? `Cambia 1 campo de ${all}.` : `Cambian ${count} campos de ${all}.`),
            another: "Tienen el mismo número, pero se crearon en momentos distintos. Pueden ser dos registros diferentes.",
            notThere: (name) => `${name} no tiene este registro, o no puedes verlo allí.`,
            missing: "No está aquí", yes: "Sí", no: "No", more: (count) => `y ${count} más`, written: (when) => `Cambió el ${when}`,
            open: (name) => `Ver los campos de ${name}`,
            signed_out: (name) => `Inicia sesión en ${name} y vuelve a intentarlo.`, signIn: (name) => `Abrir ${name}`,
            unreachable: (name) => `${name} no respondió.`, late: (name) => `${name} tardó demasiado en responder.`,
            refused: (name, message) => `${name} respondió: ${message}`,
        },
        menu: {
            reload: "Recargar", duplicate: "Duplicar", open_in: "Abrir en otra cuenta",
            inspect: "Campos del registro", compare: "Comparar el registro con",
            copy_url: "Copiar URL", browser: "Abrir en el navegador",
            beside: "Ver al lado de la pestaña activa", separate: "Dejar de ver lado a lado",
            star: "Agregar a favoritos", unstar: "Quitar de favoritos", pin: "Fijar", unpin: "Dejar de fijar", sleep: "Dormir", sleep_unsaved: "No puede dormir: tiene trabajo sin guardar",
            sleep_needed: "No puede dormir: recibe tus mensajes", sleep_others: "Dormir las demás pestañas",
            close: "Cerrar", close_others: "Cerrar las demás pestañas", close_right: "Cerrar las pestañas de la derecha",
            close_below: "Cerrar las pestañas de abajo", reopen: "Reabrir la última pestaña cerrada",
        },
    },
};
const language = navigator.language.startsWith("es") ? "es" : "en";
const text = TEXT[language];
const $ = (selector) => document.querySelector(selector);

document.documentElement.lang = language;
for (const element of document.querySelectorAll("[data-text]")) {
    element.textContent = text[element.dataset.text];
}

function button(className, label, onClick) {
    const element = document.createElement("button");
    element.type = "button";
    element.className = className;
    element.textContent = label;
    if (onClick) element.addEventListener("click", () => onClick(element));
    return element;
}

function tabElement(tab, state) {
    const instance = state.instances.find(({ id }) => id === tab.instance);
    const title = tab.title || instance?.name || tab.url;
    const element = document.createElement("div");
    element.className = "tab";
    element.dataset.instance = instance?.color;
    element.dataset.kind = instance?.kind;
    const starred = state.starred.includes(tab.id);
    element.toggleAttribute("data-starred", starred);
    element.title = [title, instance?.name, kindName(instance), starred && text.favorite, tab.asleep && text.asleep].filter(Boolean).join("\n");
    const active = tab.id === state.active && state.view === "page";
    element.toggleAttribute("data-active", active);
    const beside = !active && state.view === "page" && state.in_sight.includes(tab.id);
    element.toggleAttribute("data-beside", beside);
    element.toggleAttribute("data-asleep", tab.asleep);
    element.toggleAttribute("data-pinned", tab.pinned);
    element.addEventListener("pointerdown", (event) => startDrag(event, element, tab.id));
    const open = button("title", "", () => invoke("ui_activate_tab", { tab: tab.id }));
    const label = document.createElement("span");
    label.textContent = title;
    open.append(label);
    open.role = "tab";
    open.ariaSelected = String(active);
    const close = button("close", "×", () => invoke("ui_close_tab", { tab: tab.id }));
    close.ariaLabel = `${text.close}: ${title}`;
    // A pinned tab only closes from its menu or with the keyboard, not by a slip.
    close.hidden = tab.pinned;
    element.addEventListener("auxclick", (event) => event.button === 1 && !tab.pinned && close.click());
    element.addEventListener("contextmenu", (event) => {
        event.preventDefault();
        // The menu keeps the `pointerup`, and without it nothing would be drawn again.
        release();
        invoke("ui_show_tab_menu", { tab: tab.id, labels: text.menu });
    });
    element.append(open, close);
    if (tab.heavy) {
        // It comes in tenths of a gigabyte.
        const gigabytes = (tab.heavy / 10).toLocaleString(language, { minimumFractionDigits: 1 });
        const heavy = button("heavy", "↻", () => invoke("ui_renew_tab", { tab: tab.id }));
        describe(heavy, text.heavy(gigabytes));
        close.before(heavy);
    }
    return element;
}

/** Nothing for an instance that nobody marked. */
const kindName = (instance) => (!instance || instance.kind === "unmarked" ? "" : text.kinds[instance.kind]);

function instanceElement(instance, position, { instances: all, unread }) {
    const element = document.createElement("li");
    element.dataset.instance = instance.color;
    const open = button("open", "", () => invoke("ui_open_tab", { instance: instance.id }));
    const name = document.createElement("strong");
    name.textContent = instance.name;
    if (kindName(instance)) {
        const kind = document.createElement("mark");
        kind.dataset.kind = instance.kind;
        kind.textContent = kindName(instance);
        name.append(kind);
    }
    const address = document.createElement("small");
    address.textContent = [new URL(instance.address).host, instance.agents && text.agents.shared].filter(Boolean).join(" · ");
    open.append(name, address);
    if (unread[instance.id]) {
        const count = document.createElement("small");
        count.className = "unread";
        count.textContent = text.unread(unread[instance.id]);
        open.append(count);
    }
    // Removing deletes the session, so it takes a second click.
    const remove = button("remove", text.remove, (self) => {
        if ("sure" in self.dataset) {
            invoke("ui_remove_instance", { instance: instance.id });
        } else {
            self.dataset.sure = "";
            self.textContent = text.sure;
        }
    });
    remove.addEventListener("blur", () => {
        delete remove.dataset.sure;
        remove.textContent = text.remove;
    });
    const edit = button("remove", text.edit, () => {
        editing = editing?.id === instance.id ? null : { id: instance.id, form: editorElement(instance, position, all) };
        drawInstances();
        editing?.form.elements.name.select();
    });
    edit.ariaExpanded = String(editing?.id === instance.id);
    element.append(open, edit, remove);
    if (editing?.id === instance.id) element.append(editing.form);
    return element;
}

const COLORS = 6;
/** The instance whose form is open. */
let editing = null;
function editorElement(instance, position, all) {
    const form = document.createElement("form");
    form.className = "edit";
    const name = labelled(text.rename, document.createElement("input"));
    name.field.name = "name";
    name.field.maxLength = 60;
    name.field.autocomplete = "off";
    name.field.value = instance.name;
    const colors = document.createElement("fieldset");
    const legend = document.createElement("legend");
    legend.textContent = text.color;
    colors.append(legend);
    for (let color = 0; color < COLORS; color += 1) {
        const field = document.createElement("input");
        Object.assign(field, { type: "radio", name: "color", value: color, checked: color === instance.color });
        field.ariaLabel = `${text.color} ${color + 1}`;
        field.dataset.instance = color;
        colors.append(field);
    }
    const kind = labelled(text.kind, document.createElement("select"));
    kind.field.name = "kind";
    for (const [value, label] of Object.entries(text.kinds)) kind.field.append(new Option(label, value));
    kind.field.value = instance.kind;
    const hosts = labelled(text.hosts, document.createElement("input"));
    Object.assign(hosts.field, { name: "hosts", autocomplete: "off", autocapitalize: "off", spellcheck: false });
    hosts.field.value = instance.sign_in_hosts.join(", ");
    const agents = labelled(text.agentsRead, document.createElement("input"));
    agents.label.className = "check";
    Object.assign(agents.field, { type: "checkbox", name: "agents", checked: instance.agents });
    // Nothing to choose where they cannot connect.
    agents.label.hidden = !listed.agents;
    for (const [{ label }, words] of [[kind, text.kindHint], [hosts, text.hostsHint], [agents, text.agentsReadHint]]) {
        const hint = document.createElement("small");
        hint.textContent = words;
        label.append(hint);
    }
    const error = document.createElement("p");
    error.role = "alert";
    const save = button("save", text.save);
    save.type = "submit";
    const move = (offset) => () => {
        editing = null;
        invoke("ui_move_instance", { instance: instance.id, position: position + offset });
    };
    const up = button("", text.up, move(-1));
    up.disabled = position === 0;
    const down = button("", text.down, move(1));
    down.disabled = position === all.length - 1;
    const actions = document.createElement("div");
    actions.append(up, down, button("", text.cancel, closeEditor), save);
    form.append(name.label, colors, kind.label, hosts.label, agents.label, error, actions);
    form.addEventListener("submit", async (event) => {
        event.preventDefault();
        const { name, color, kind, hosts, agents } = form.elements;
        const changes = {
            name: name.value,
            color: Number(color.value),
            kind: kind.value,
            sign_in_hosts: hosts.value,
            agents: agents.checked,
        };
        try {
            await invoke("ui_change_instance", { instance: instance.id, changes });
            closeEditor();
        } catch (code) {
            error.textContent = text[code] ?? code;
            hosts.focus();
        }
    });
    form.addEventListener("keydown", (event) => {
        if (event.key !== "Escape" || event.isComposing) return;
        event.stopPropagation();
        closeEditor();
    });
    return form;
}

function closeEditor() {
    editing = null;
    drawInstances();
}

/** The instances and what the view says of them, as they were drawn last. */
let listed;
function drawInstances() {
    const rows = listed.instances.map((instance, position) => instanceElement(instance, position, listed));
    $("#instances").replaceChildren(...rows);
}

function labelled(name, field) {
    const label = document.createElement("label");
    const title = document.createElement("span");
    title.textContent = name;
    label.append(title, field);
    return { label, field };
}

function downloadElement(download) {
    const element = document.createElement("li");
    const name = document.createElement("strong");
    name.textContent = download.name;
    element.append(name);
    if (download.status === "done") {
        element.append(button("remove", text.done, () => invoke("ui_show_download", { download: download.id })));
    } else {
        const status = document.createElement("small");
        status.textContent = text[download.status];
        element.append(status);
    }
    return element;
}

// Lowercase and without accents, so that "nomina" finds "Nómina".
const plain = (string) => string.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();

/** What the finder offers, best first: open tabs, favorites, instances, closed tabs. */
function findable(state) {
    const item = (id, title, note, run) => {
        const instance = state.instances.find((instance) => instance.id === id);
        const { name = "", color } = instance ?? {};
        const owner = name === (title || name) ? "" : name;
        return { color, title: title || name, note: [owner, kindName(instance), note].filter(Boolean).join(" · "), run };
    };
    const tabs = state.recent.filter((id) => id !== state.active).concat(state.active ?? []);
    return [
        ...tabs.map((id) => {
            const tab = state.tabs.find((tab) => tab.id === id);
            return item(tab.instance, tab.title, "", () => invoke("ui_activate_tab", { tab: id }));
        }),
        ...state.favorites.map((favorite, position) => ({
            ...item(favorite.instance, favorite.title, text.favorite, () => invoke("ui_open_favorite", { place: position })),
            remove: () => invoke("ui_remove_favorite", { place: position }),
        })),
        ...state.instances.map(({ id, name }) =>
            item(id, name, state.unread[id] ? text.unread(state.unread[id]) : text.open, () => invoke("ui_open_tab", { instance: id }))),
        ...state.closed.map((tab, position) =>
            item(tab.instance, tab.title, text.closed, () => invoke("ui_reopen_tab", { place: position }))),
    ];
}

/** Every word has to appear; titles that start with the first one go first. */
function matching(items, query) {
    const words = plain(query).split(/\s+/).filter(Boolean);
    if (!words.length) return items;
    const rank = ({ title }) => {
        const at = plain(title).indexOf(words[0]);
        return at === 0 ? 0 : at > 0 && plain(title)[at - 1] === " " ? 1 : at > 0 ? 2 : 3;
    };
    return items
        .filter(({ title, note }) => words.every((word) => plain(`${title} ${note}`).includes(word)))
        .sort((a, b) => rank(a) - rank(b));
}

let found = [];
let chosen = 0;
function search(state) {
    found = matching(findable(state), $("#finder input").value);
    $("#finder p").hidden = found.length > 0;
    $("#found").replaceChildren(...found.map((one, position) => {
        const element = document.createElement("li");
        element.id = `found-${position}`;
        element.role = "option";
        element.dataset.instance = one.color;
        const title = document.createElement("strong");
        title.textContent = one.title;
        const note = document.createElement("small");
        note.textContent = one.note;
        element.append(title, note);
        if (one.remove) {
            const remove = button("close", "×", async () => {
                await one.remove();
                search(await invoke("ui_state"));
                $("#finder input").focus();
            });
            describe(remove, text.menu.unstar);
            remove.tabIndex = -1;
            remove.addEventListener("click", (event) => event.stopPropagation());
            element.append(remove);
        }
        element.addEventListener("click", one.run);
        return element;
    }));
    choose(0);
}
function choose(position) {
    chosen = Math.max(0, Math.min(position, found.length - 1));
    [...$("#found").children].forEach((element, at) => (element.ariaSelected = String(at === chosen)));
    const element = $("#found").children[chosen];
    $("#finder input").setAttribute("aria-activedescendant", element?.id ?? "");
    element?.scrollIntoView({ block: "nearest" });
}

function describe(element, label) {
    element.title = element.ariaLabel = label;
}

const drawAgents = agentsView({ language, text, button });
const drawRecord = recordView({ language, text, button, kindName });

let drawnInstances;
let drawnActive;
let preferences;
let shown;
let pressed = false;
let waiting;
function draw(state) {
    // Drawing replaces the tabs, which would lose a click or a drag halfway.
    if (pressed) {
        waiting = state;
        return;
    }
    preferences = state.preferences;
    const root = document.documentElement;
    root.dataset.side = preferences.tabs_side;
    root.dataset.view = state.view;
    root.toggleAttribute("data-hidden", preferences.tabs_hidden);
    root.toggleAttribute("data-window-buttons", state.window_buttons);
    describe($("#side"), preferences.tabs_side === "top" ? text.left : text.top);
    describe($("#hide"), preferences.tabs_hidden ? text.show : text.hide);
    $("#tabs").replaceChildren(...state.tabs.map((tab) => tabElement(tab, state)));
    drawDeveloperMode(state);
    // Only when it changes: a new title must not undo where the person scrolled.
    const active = `${state.active} ${state.view} ${preferences.tabs_side}`;
    if (active !== drawnActive) {
        drawnActive = active;
        $(".tab[data-active]")?.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
    $("#home").hidden = state.view !== "instances";
    $("#finder").hidden = state.view !== "finder";
    if (state.view === "finder" && shown !== "finder") {
        $("#finder input").value = "";
        $("#finder input").focus();
        search(state);
    }
    shown = state.view;
    drawRecord(state);
    $("#downloads").hidden = state.view !== "downloads";
    $("#downloads ul").replaceChildren(...state.downloads.map(downloadElement));
    $("#downloads p").hidden = state.downloads.length > 0;
    $("#saved").hidden = state.downloads.length === 0;
    $("#saved").toggleAttribute("data-running", state.downloads.some(({ status }) => status === "running"));
    $("#home h1").hidden = state.instances.length === 0;
    drawAgents(state);
    listed = { instances: state.instances, unread: state.unread, agents: Boolean(state.agents) };
    const instances = JSON.stringify(listed);
    if (instances !== drawnInstances) {
        drawnInstances = instances;
        // Someone may be writing in the form, and what changed can be the zoom.
        if (!state.instances.some(({ id }) => id === editing?.id)) editing = null;
        drawInstances();
    }
}

/** Only where the page in sight is of Odoo. */
function drawDeveloperMode(state) {
    const tab = state.view === "page" && state.tabs.find(({ id }) => id === state.active);
    const mode = tab?.developer_mode;
    const button = $("#developer");
    button.hidden = !mode;
    if (!mode) return;
    button.dataset.mode = mode;
    button.ariaPressed = String(mode !== "off");
    describe(button, text.developer[mode]);
}

addEventListener("pointerdown", () => (pressed = true), true);
// The click comes after `pointerup`.
addEventListener("pointerup", () => setTimeout(release), true);
addEventListener("pointercancel", () => setTimeout(release), true);
// Without the capture, only the window losing the keyboard arrives here.
addEventListener("blur", () => setTimeout(release));
function release() {
    pressed = false;
    if (waiting) draw(waiting);
    waiting = undefined;
}

// Dragging moves the neighbours around the tab that is held, which stays put in
// the document so that it keeps receiving the pointer.
function startDrag(down, element, tab) {
    // On macOS, Ctrl and a click open the menu.
    if (down.button !== 0 || down.ctrlKey || down.target.closest(".close, .heavy")) return;
    const along = preferences.tabs_side === "left" ? "clientY" : "clientX";
    const [start, size] = along === "clientY" ? ["top", "height"] : ["left", "width"];
    const middle = (other) => {
        const box = other.getBoundingClientRect();
        return box[start] + box[size] / 2;
    };
    let dragging = false;
    const move = (event) => {
        if (!dragging && Math.abs(event[along] - down[along]) < 6) return;
        if (!dragging) {
            dragging = true;
            element.setPointerCapture(event.pointerId);
            element.toggleAttribute("data-dragging", true);
        }
        const { previousElementSibling: before, nextElementSibling: after } = element;
        if (before && event[along] < middle(before)) element.after(before);
        else if (after && event[along] > middle(after)) element.before(after);
    };
    const end = (event) => {
        element.removeEventListener("pointermove", move);
        element.removeEventListener("pointerup", end);
        element.removeEventListener("pointercancel", end);
        if (!dragging) return;
        element.removeAttribute("data-dragging");
        element.addEventListener("click", (click) => click.stopPropagation(), { capture: true, once: true });
        if (event.type === "pointerup") {
            const position = [...element.parentNode.children].indexOf(element);
            invoke("ui_move_tab", { tab, position });
        } else {
            invoke("ui_state").then(draw);
        }
    };
    element.addEventListener("pointermove", move);
    element.addEventListener("pointerup", end);
    element.addEventListener("pointercancel", end);
}

// A mouse wheel only goes up and down, and the tabs on top go sideways.
$("#tabs").addEventListener("wheel", (event) => {
    if (preferences.tabs_side === "top" && !event.deltaX) $("#tabs").scrollLeft += event.deltaY;
}, { passive: true });

describe($("#new"), text.newTab);
describe($("#accounts"), text.manage);
describe($("#saved"), text.downloads);
describe($("#find"), text.find);
$("#finder input").placeholder = $("#finder input").ariaLabel = text.find;
$("#find").addEventListener("click", () => toggle("finder"));
// The first click waits, in case it is half of a double click: each one loads
// the page again.
let clicked;
$("#developer").addEventListener("click", () => {
    clearTimeout(clicked);
    clicked = setTimeout(() => invoke("ui_set_developer_mode", {}), 300);
});
$("#developer").addEventListener("dblclick", () => {
    clearTimeout(clicked);
    invoke("ui_set_developer_mode", { mode: "assets" });
});
$("#finder input").addEventListener("input", async () => search(await invoke("ui_state")));
$("#finder input").addEventListener("keydown", (event) => {
    if (event.isComposing) return;
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    if (step) choose(chosen + step);
    else if (event.key === "Enter") found[chosen]?.run();
    else return;
    event.preventDefault();
});
addEventListener("keydown", async (event) => {
    if (event.key !== "Escape" || shown === "page" || event.isComposing) return;
    if ((await invoke("ui_state")).tabs.length) invoke("ui_show", { view: "page" });
});
$("#saved").addEventListener("click", () => toggle("downloads"));
$("#side").addEventListener("click", () => {
    const tabs_side = preferences.tabs_side === "top" ? "left" : "top";
    invoke("ui_set_preferences", { preferences: { ...preferences, tabs_side } });
});
$("#hide").addEventListener("click", () => {
    const tabs_hidden = !preferences.tabs_hidden;
    invoke("ui_set_preferences", { preferences: { ...preferences, tabs_hidden } });
});

// Hidden tabs leave an edge of the window in sight. Touching it brings them out;
// a short wait before they leave forgives a mouse that slips.
let leaving;
document.documentElement.addEventListener("mouseenter", () => {
    clearTimeout(leaving);
    if (preferences?.tabs_hidden) invoke("ui_reveal_tabs", { visible: true });
});
document.documentElement.addEventListener("mouseleave", () => {
    clearTimeout(leaving);
    leaving = setTimeout(() => invoke("ui_reveal_tabs", { visible: false }), 300);
});
// A second click goes back to the page.
async function toggle(view) {
    const { view: shown, tabs } = await invoke("ui_state");
    invoke("ui_show", { view: shown === view && tabs.length ? "page" : view });
}
$("#accounts").addEventListener("click", () => toggle("instances"));
// With one instance the tab opens there; with more, the app asks which.
$("#new").addEventListener("click", async () => {
    const { view, tabs } = await invoke("ui_state");
    if (view === "instances" && tabs.length) invoke("ui_show", { view: "page" });
    else invoke("shortcut", { action: "new-tab" });
});

$("#add").addEventListener("submit", async (event) => {
    event.preventDefault();
    const form = event.target;
    const submit = form.querySelector(":scope > button");
    submit.disabled = true;
    $("#error").textContent = "";
    try {
        await invoke("ui_add_instance", { address: form.address.value, name: form.elements.name.value });
        form.reset();
    } catch (error) {
        $("#error").textContent = text[error] ?? error;
        form.address.focus();
    }
    submit.disabled = false;
});

await invoke("plugin:event|listen", {
    event: "state",
    target: { kind: "Any" },
    handler: transformCallback(({ payload }) => draw(payload)),
});
draw(await invoke("ui_state"));
