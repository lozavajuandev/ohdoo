// Asks Odoo for some records from a page that shows nothing, with the session of the
// person. The app chooses every request, and `app/src/reader.rs` only makes ones that
// read. The answers wait here under a number until the app picks them up: not every
// engine waits for a promise.
(ticket, requests, patience) => {
    "use strict";
    const desk = (window[Symbol.for("ohdoo.reads")] ??= new Map());
    const signal = AbortSignal.timeout(patience);
    const ask = async ({ path, params }) => {
        let answer;
        try {
            answer = await fetch(path, {
                method: "POST",
                headers: { "Content-Type": "application/json" },
                body: JSON.stringify({ jsonrpc: "2.0", method: "call", id: ticket, params }),
                signal,
            });
        } catch (error) {
            return { failed: error?.name === "TimeoutError" ? "late" : "unreachable" };
        }
        try {
            const { result, error } = await answer.json();
            if (!error) return { result: result ?? null };
            // 100 is the code of a session that is over.
            if (error.code === 100) return { failed: "signed_out" };
            return { failed: "refused", message: String(error.data?.message || error.message || "") };
        } catch {
            return { failed: "unreachable" };
        }
    };
    Promise.all(requests.map(ask)).then((answers) => desk.set(ticket, JSON.stringify(answers)));
    return true;
}
