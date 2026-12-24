// The fields of a record, alone or next to those of the same one in another account.
const { invoke } = window.__TAURI_INTERNALS__;

/** Odoo writes the time in UTC and without saying so. */
const moment = (written, language) => {
    const date = new Date(`${written.replace(" ", "T")}Z`);
    return Number.isNaN(date.valueOf()) ? written : date.toLocaleString(language, { dateStyle: "medium", timeStyle: "short" });
};
const plain = (string) => string.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
const element = (name, words = "", className = "") => {
    const created = document.createElement(name);
    created.textContent = words;
    if (className) created.className = className;
    return created;
};

export function recordView({ language, text, button, kindName }) {
    const words = text.record;
    const view = document.querySelector("#record");
    const $ = (selector) => view.querySelector(selector);
    const [others, filter, only] = [$("select"), $("input:not([type])"), $("[type=checkbox]")];

    let instances = [];
    const named = (id) => instances.find((one) => one.id === id);
    /** What the person asked last, which changes when they ask again. */
    let asked = null;
    /** What shows now, and what it was opened from. */
    let current = null;
    let before = [];
    let sheet = null;
    let turn = 0;

    async function read() {
        const mine = ++turn;
        const { instance, record, with: other } = current;
        sheet = null;
        drawAll(words.reading);
        try {
            const found = await invoke("ui_read_record", { instance, record, with: other });
            if (mine !== turn) return;
            sheet = found;
            only.checked = other !== null && sheet.lines.some(({ differs }) => differs);
            drawAll();
        } catch (failure) {
            if (mine === turn) drawFailure(failure);
        }
    }

    function drawFailure({ instance, failed, message }) {
        const name = named(instance)?.name ?? "";
        const say = words[failed];
        drawAll(say ? say(name, message) : String(failed));
        if (failed === "signed_out") {
            $(".notice").append(" ", button("link", words.signIn(name), () => invoke("ui_open_tab", { instance })));
        }
    }

    function notice() {
        if (!sheet) return "";
        const { left, right, same, lines } = sheet;
        if (!left) return words.notThere(named(current.instance)?.name ?? "");
        if (current.with === null) return "";
        if (!right) return words.notThere(named(current.with)?.name ?? "");
        const count = lines.filter(({ differs }) => differs).length;
        const says = count ? words.differing(count, lines.length) : words.equal;
        return same ? says : `${words.another} ${says}`;
    }

    function go(record) {
        before.push(current);
        current = { ...current, record };
        filter.value = "";
        view.scrollTop = 0;
        read();
    }

    function column(id, heading) {
        const instance = named(id);
        const cell = element("th", instance?.name);
        cell.dataset.instance = instance?.color;
        cell.scope = "col";
        if (kindName(instance)) {
            const kind = element("mark", kindName(instance));
            kind.dataset.kind = instance.kind;
            cell.append(kind);
        }
        if (heading?.written) cell.append(element("small", words.written(moment(heading.written, language))));
        return cell;
    }

    function value(cell, line) {
        const place = element("td");
        if (cell === "missing" || cell === "empty") {
            place.append(element("span", cell === "empty" ? "—" : words.missing, "quiet"));
        } else if ("flag" in cell) {
            place.textContent = cell.flag ? words.yes : words.no;
        } else if ("text" in cell) {
            const written = line.kind === "datetime" ? moment(cell.text, language) : cell.text;
            place.append(element("div", written, "written"));
        } else {
            const list = element("div", "", "written");
            for (const { id, name, alone } of cell.records.items) {
                const open = button("item", name || `#${id}`, () => go({ of: { model: line.relation }, id }));
                open.title = `${words.open(name || `#${id}`)}\n${line.relation}, ${id}`;
                open.toggleAttribute("data-alone", alone && line.differs);
                list.append(open);
            }
            if (cell.records.more) list.append(element("small", words.more(cell.records.more), "quiet"));
            place.append(list);
        }
        return place;
    }

    function row(line) {
        const element_ = element("tr");
        element_.toggleAttribute("data-differs", line.differs);
        const name = element("th", line.label);
        name.scope = "row";
        name.append(element("br"), element("code", line.name), " ", element("small", line.relation ? `${line.kind} · ${line.relation}` : line.kind));
        element_.append(name, value(line.left, line));
        if (line.right !== null) element_.append(value(line.right, line));
        return element_;
    }

    function drawLines() {
        const wanted = plain(filter.value).split(/\s+/).filter(Boolean);
        const comparing = current?.with !== null;
        const lines = (sheet?.lines ?? []).filter((line) => {
            const all = plain(`${line.label} ${line.name} ${line.kind} ${line.relation ?? ""}`);
            return (line.differs || !comparing || !only.checked) && wanted.every((word) => all.includes(word));
        });
        $("tbody").replaceChildren(...lines.map(row));
        $("table").hidden = lines.length === 0;
    }

    function drawAll(message) {
        const heading = sheet?.left ?? sheet?.right;
        $("h1").textContent = heading?.name || (sheet ? `#${sheet.id}` : "");
        $(".about").textContent = sheet ? `${sheet.model}, ${sheet.id}` : "";
        $("nav button").textContent = before.length ? words.backTo(before.at(-1).name) : words.back;
        const { instance, with: other = null } = current ?? {};
        const choices = instances.filter(({ id }) => id !== instance).map(({ id, name }) => new Option(name, id));
        others.replaceChildren(new Option(text.nobody, ""), ...choices);
        others.value = other ?? "";
        $("form").hidden = !current;
        others.closest("label").hidden = choices.length === 0;
        only.closest("label").hidden = other === null;
        const columns = [element("th", words.field), column(instance, sheet?.left)];
        if (other !== null) columns.push(column(other, sheet?.right));
        $("thead tr").replaceChildren(...columns);
        view.toggleAttribute("data-both", other !== null);
        $(".notice").textContent = message ?? notice();
        $("p.quiet").hidden = !sheet;
        if (current && heading) current.name = heading.name;
        drawLines();
    }

    others.addEventListener("change", () => {
        current = { ...current, with: others.value || null };
        read();
    });
    filter.addEventListener("input", drawLines);
    only.addEventListener("change", drawLines);
    $("form").addEventListener("submit", (event) => event.preventDefault());
    $("nav button").addEventListener("click", () => {
        if (!before.length) return invoke("ui_show", { view: "page" });
        // The account to compare with stays the one they chose last.
        current = { ...before.pop(), with: current.with };
        read();
    });

    /** Draws only when the person asks, not each time a tab changes its title. */
    return (state) => {
        view.hidden = state.view !== "record";
        instances = state.instances;
        const { inspected } = state;
        if (view.hidden || !inspected || inspected.ask === asked) return;
        asked = inspected.ask;
        before = [];
        filter.value = "";
        view.scrollTop = 0;
        current = inspected.record && { instance: inspected.instance, record: inspected.record, with: inspected.with };
        if (current) read();
        else {
            turn += 1;
            sheet = null;
            drawAll(words.none);
        }
    };
}
