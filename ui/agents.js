/** The part of the instances view about AI agents: how to connect one, and what the
    ones that are connected asked for last. */
export function agentsView({ language, text, button }) {
    const { invoke } = window.__TAURI_INTERNALS__;
    const words = text.agents;
    const section = document.querySelector("#agents");
    const time = new Intl.DateTimeFormat(language, { hour: "2-digit", minute: "2-digit" });

    const copy = (how) => button("", words[how], async (self) => {
        await invoke("ui_copy_for_agent", { how });
        self.textContent = words.copied;
        setTimeout(() => (self.textContent = words[how]), 2000);
    });
    const title = document.createElement("h2");
    title.textContent = words.title;
    const [about, notice] = [document.createElement("p"), document.createElement("p")];
    about.textContent = words.about;
    notice.role = "status";
    const ways = document.createElement("div");
    ways.append(copy("command"), copy("config"));
    const list = document.createElement("ul");
    section.append(title, about, notice, ways, list);

    function entry(asked, instances) {
        const element = document.createElement("li");
        const what = document.createElement("strong");
        const account = instances.find(({ id }) => id === asked.account);
        const about = [asked.about, account?.name].filter(Boolean).join(" · ");
        what.textContent = [words.tools[asked.tool] ?? asked.tool, about].filter(Boolean).join(": ");
        const who = document.createElement("small");
        who.textContent = [time.format(asked.at), asked.client || words.someone, asked.failed && words.failed].filter(Boolean).join(" · ");
        element.dataset.instance = account?.color;
        element.toggleAttribute("data-failed", asked.failed);
        element.append(what, who);
        return element;
    }

    return ({ agents, instances }) => {
        // Where they cannot connect there is nothing to say.
        section.hidden = !agents || !instances.length;
        if (section.hidden) return;
        const shared = instances.some(({ agents }) => agents);
        notice.textContent = agents.out ? words.out : shared ? "" : words.first;
        ways.hidden = !shared || agents.out;
        list.replaceChildren(...agents.asked.slice(0, 8).map((asked) => entry(asked, instances)));
    };
}
