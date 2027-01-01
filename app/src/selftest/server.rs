//! Just enough HTTP for the local pages.

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::atomic::{AtomicU32, Ordering},
    thread,
};

use serde_json::{Value, json};

const HOME: &str = r#"<!doctype html><meta charset="utf-8"><title>Home</title>
<input id="input"><textarea id="textarea"></textarea><div id="editable" contenteditable></div>
<a id="pdf" href="/report.pdf">pdf</a> <a id="blank" href="/blank" target="_blank">blank</a>"#;

const EMBEDDED: &str = r#"<!doctype html><script>
parent.postMessage("embedded ran " + (String(window.Notification).includes("bridge_notify") ? "with" : "without") + " bridge", "*");
</script>"#;

/// How many times somebody asked for `/kept.js`.
static ASKED: AtomicU32 = AtomicU32::new(0);

pub fn start() -> io::Result<u16> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            thread::spawn(move || answer(stream));
        }
    });
    Ok(port)
}

fn answer(mut stream: TcpStream) -> io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let mut cookie = String::new();
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("cookie") {
            cookie = value.trim().to_owned();
        } else if name.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut sent = Vec::new();
    reader.take(length).read_to_end(&mut sent)?;
    let target = request.split(' ').nth(1).unwrap_or("/");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let (headers, body) = match path {
        "/login" => (
            format!("Content-Type: text/html\r\nSet-Cookie: {query}; Path=/; HttpOnly"),
            HOME.to_owned(),
        ),
        // Like Odoo: the address sets the mode and the session remembers it.
        "/odoo" => {
            let debug = query.split('&').find_map(|one| one.strip_prefix("debug="));
            let remembered = cookie.split("; ").find_map(|one| one.strip_prefix("debug="));
            let debug = debug.or(remembered).unwrap_or_default().to_owned();
            let mode = if debug == "0" { "" } else { &debug };
            (
                format!("Content-Type: text/html\r\nSet-Cookie: debug={debug}; Path=/odoo"),
                format!("<script>var odoo = {{ debug: '{mode}' }};</script>{HOME}"),
            )
        }
        // The client of Odoo, where a watcher listens, with what Odoo leaves in
        // every page it makes.
        "/web" => (
            "Content-Type: text/html".into(),
            format!("<script>var odoo = {{ debug: '' }};</script>{HOME}"),
        ),
        "/kept" => (
            "Content-Type: text/html\r\nCache-Control: no-cache".into(),
            format!("<script src=\"/kept.js\"></script>{HOME}"),
        ),
        // Like the code of Odoo: the engine may keep it for a year without asking.
        "/kept.js" => (
            "Content-Type: text/javascript\r\nCache-Control: public, max-age=31536000, immutable"
                .into(),
            format!("var copy = {};", ASKED.fetch_add(1, Ordering::Relaxed)),
        ),
        "/whoami" => ("Content-Type: text/plain".into(), cookie),
        "/embedded" => ("Content-Type: text/html".into(), EMBEDDED.into()),
        "/report.pdf" | "/report.pdf?again" => (
            "Content-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"report.pdf\"".into(),
            "%PDF-1.4\n%%EOF\n".into(),
        ),
        "/web/health" => (
            "Content-Type: application/json".into(),
            r#"{"status": "pass"}"#.into(),
        ),
        path if path.starts_with("/web/action/") || path.starts_with("/web/session/") || path.starts_with("/web/dataset/") => {
            let user = cookie.split("; ").find_map(|one| one.strip_prefix("user="));
            let params = serde_json::from_slice::<Value>(&sent).unwrap_or_default()["params"].take();
            let answer = user.map_or_else(
                || json!({ "error": { "code": 100, "message": "Odoo Session Expired" } }),
                |user| records(user, path, &params),
            );
            ("Content-Type: application/json".into(), answer.to_string())
        }
        _ => ("Content-Type: text/html".into(), HOME.into()),
    };
    write!(
        stream,
        "HTTP/1.1 200 OK\r\n{headers}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// One order, as each person has it: Bob changed the note and a line of his copy.
fn records(user: &str, path: &str, params: &Value) -> Value {
    let bob = user == "bob";
    let changed = if bob {
        "2026-02-01 08:00:00"
    } else {
        "2026-01-02 10:00:00"
    };
    let field = |kind: &str, label: &str| json!({ "type": kind, "string": label, "store": true });
    let result = match path {
        "/web/session/get_session_info" => json!({ "uid": 2, "user_context": { "lang": "en_US" } }),
        "/web/action/load" if params["action_id"] == "sales" => {
            json!({ "res_model": "sale.order" })
        }
        "/web/dataset/call_kw/sale.order/fields_get" => json!({
            "display_name": field("char", "Display Name"), "create_date": field("datetime", "Created on"),
            "write_date": field("datetime", "Last Updated on"), "name": field("char", "Reference"),
            "note": field("text", "Note"), "access_token": field("char", "Token"),
            "order_line": { "type": "one2many", "string": "Lines", "store": true, "relation": "sale.order.line" },
        }),
        "/web/dataset/call_kw/sale.order/search_read"
            if params["args"][0][0][2]
                .as_array()
                .is_some_and(|ids| ids.contains(&json!(7))) =>
        {
            let mut order = json!({
                "id": 7, "display_name": "S00007", "create_date": "2026-01-02 10:00:00", "write_date": changed,
                "name": "S00007", "note": if bob { "<b id=injected>call</b>" } else { "" },
                "access_token": "secret", "order_line": [10, 11],
            });
            // Like Odoo, only what was asked for, plus the number.
            let fields = params["kwargs"]["fields"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if let Some(order) = order.as_object_mut() {
                order.retain(|name, _| name == "id" || fields.iter().any(|field| field == name));
            }
            json!([order])
        }
        "/web/dataset/call_kw/sale.order/search_read" => json!([]),
        "/web/dataset/call_kw/sale.order.line/search_read" => json!([
            { "id": 10, "display_name": "Desk", "write_date": "2026-01-02 10:00:00" },
            { "id": 11, "display_name": "Lamp", "write_date": changed },
        ]),
        _ => return json!({ "error": { "code": 0, "data": { "message": format!("no {path}") } } }),
    };
    json!({ "result": result })
}
