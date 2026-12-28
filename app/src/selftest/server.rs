//! Just enough HTTP for the local pages.

use std::{
    io::{self, BufRead, BufReader, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::atomic::{AtomicU32, Ordering},
    thread,
};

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
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("cookie")
        {
            cookie = value.trim().to_owned();
        }
    }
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
        _ => ("Content-Type: text/html".into(), HOME.into()),
    };
    write!(
        stream,
        "HTTP/1.1 200 OK\r\n{headers}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}
