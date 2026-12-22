// Finds a text in the page. The app runs it with the text and a step: 0 looks
// for it, 1 and -1 go to the next and to the previous match. An empty text takes
// the marks away. Returns the place of the current match, from 1, and how many
// there are.
(text, step) => {
    "use strict";
    const MOST = 999;
    const ALL = "ohdoo-matches";
    const CURRENT = "ohdoo-match";
    const FIELD = "data-ohdoo-match";
    const SKIPPED = "script, style, noscript, template, svg, iframe, object, video, audio";
    const VALUES = "input, textarea, select";
    // Never a password, and nothing that shows no text.
    const SILENT = "[type=password], [type=hidden], [type=checkbox], [type=radio], [type=file], [type=color], [type=range], [type=image]";
    const memory = (window[Symbol.for("ohdoo.find")] ??= { text: "", at: 0, sheet: null });

    // Lowercase, without accents and with single spaces, plus where each letter
    // came from.
    const plain = (string, add) => {
        let end = 0;
        for (const char of string) {
            const start = end;
            end += char.length;
            if (/\s/.test(char)) add(" ", start, end);
            else if (char < "\x80") add(char.toLowerCase(), start, end);
            else for (const one of char.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase()) add(one, start, end);
        }
    };
    const flat = (string) => {
        let result = "";
        plain(string, (char) => {
            if (char !== " " || !result.endsWith(" ")) result += char;
        });
        return result;
    };

    const visible = (element) =>
        element.checkVisibility?.({ visibilityProperty: true, checkVisibilityCSS: true }) ??
        (element.getClientRects().length > 0 && getComputedStyle(element).visibility !== "hidden");
    // The box a text flows in: a match can cross a bold word but not two cells.
    const boxes = new Map();
    const boxOf = (element) => {
        if (!element) return null;
        if (!boxes.has(element)) {
            const { display } = getComputedStyle(element);
            const flows = ["inline", "contents"].includes(display);
            boxes.set(element, flows ? boxOf(element.parentElement) : visible(element) ? element : null);
        }
        return boxes.get(element);
    };

    const search = (wanted) => {
        const matches = [];
        let run = { text: "", from: [], box: null };
        const flush = () => {
            for (let at = run.text.indexOf(wanted); at >= 0 && matches.length < MOST; ) {
                const range = document.createRange();
                const [first, last] = [run.from[at], run.from[at + wanted.length - 1]];
                range.setStart(first.node, first.start);
                range.setEnd(last.node, last.end);
                matches.push({ range });
                at = run.text.indexOf(wanted, at + wanted.length);
            }
            run = { text: "", from: [], box: null };
        };
        const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT, (node) =>
            node.parentElement?.matches(VALUES) || (node.matches?.(SKIPPED) ?? false)
                ? NodeFilter.FILTER_REJECT
                : NodeFilter.FILTER_ACCEPT,
        );
        for (let node = walker.nextNode(); node && matches.length < MOST; node = walker.nextNode()) {
            if (node.nodeType === Node.TEXT_NODE) {
                const box = boxOf(node.parentElement);
                if (!box) continue;
                if (box !== run.box) flush();
                run.box = box;
                plain(node.data, (char, start, end) => {
                    if (char === " " && run.text.endsWith(" ")) return;
                    run.text += char;
                    run.from.push({ node, start, end });
                });
            } else if (node.matches(VALUES)) {
                flush();
                const value = node.matches("select") ? node.selectedOptions[0]?.text ?? "" : node.value;
                if (!node.matches(SILENT) && flat(value).includes(wanted) && visible(node)) matches.push({ field: node });
            } else if (node.matches("br")) {
                flush();
            }
        }
        flush();
        return matches;
    };

    const place = ({ range, field }) => (range ?? field).getBoundingClientRect();
    // `scrollIntoView` would go to the start of a long text, not to the match.
    const reveal = (match) => {
        const start = match.field ?? match.range.startContainer.parentElement;
        for (let box = start; box; box = box.parentElement) {
            const root = box === document.scrollingElement;
            if (!root && !/auto|scroll/.test(getComputedStyle(box).overflow)) continue;
            const frame = root ? { top: 0, left: 0, bottom: innerHeight, right: innerWidth } : box.getBoundingClientRect();
            const here = place(match);
            // The header of a list stays over its first rows.
            const covered = Math.min(60, (frame.bottom - frame.top) / 4);
            if (here.top < frame.top + covered || here.bottom > frame.bottom) {
                box.scrollTop += (here.top + here.bottom - frame.top - frame.bottom) / 2;
            }
            if (here.left < frame.left || here.right > frame.right) {
                box.scrollLeft += (here.left + here.right - frame.left - frame.right) / 2;
            }
        }
    };

    const marks = globalThis.CSS?.highlights;
    for (const field of document.querySelectorAll(`[${FIELD}]`)) field.removeAttribute(FIELD);
    marks?.delete(ALL);
    marks?.delete(CURRENT);

    const wanted = flat(text).trim();
    const matches = wanted && document.body ? search(wanted) : [];
    if (!matches.length) {
        memory.text = wanted;
        return { at: 0, of: 0 };
    }
    if (memory.text !== wanted) {
        // The first one from what the person is looking at.
        const inSight = matches.findIndex((match) => place(match).bottom > 0);
        memory.at = Math.max(0, inSight);
        memory.text = wanted;
    } else {
        memory.at = (((memory.at + step) % matches.length) + matches.length) % matches.length;
    }

    if (!memory.sheet) {
        memory.sheet = new CSSStyleSheet();
        memory.sheet.replaceSync(`
            ::highlight(${ALL}) { background-color: #ffe27a; color: #000; }
            ::highlight(${CURRENT}) { background-color: #ff8f1f; color: #000; }
            [${FIELD}] { outline: 2px solid #ffe27a !important; }
            [${FIELD}="current"] { outline-color: #ff8f1f !important; }`);
    }
    if (!document.adoptedStyleSheets.includes(memory.sheet)) {
        document.adoptedStyleSheets = [...document.adoptedStyleSheets, memory.sheet];
    }
    const current = matches[memory.at];
    for (const { field } of matches) field?.setAttribute(FIELD, field === current.field ? "current" : "");
    if (marks) {
        marks.set(ALL, new Highlight(...matches.flatMap(({ range }) => range ?? [])));
        if (current.range) {
            const mark = new Highlight(current.range);
            mark.priority = 1;
            marks.set(CURRENT, mark);
        }
    } else if (current.range) {
        // macOS 14 before 14.2 has no marks of this kind.
        getSelection().removeAllRanges();
        getSelection().addRange(current.range);
    }
    reveal(current);
    return { at: memory.at + 1, of: matches.length };
}
