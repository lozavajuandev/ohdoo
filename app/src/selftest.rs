//! Phase 0 evidence. Opens the real app with two instances and five tabs,
//! drives it, prints one line per check and exits with 1 if any fails.
//!
//! `cargo run -p ohdoo --features selftest`
//!
//! With `SELFTEST_ODOO=http://localhost:8069,database` it also checks a real,
//! disposable Odoo that has the Contacts and Discuss apps and the users
//! `admin` and `demo` with their default passwords. It writes to that database.

#[cfg(unix)]
mod agents;
mod odoo;
mod server;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use client_core::{Instance, InstanceId, TabId, parse_address};
use serde_json::Value;
use tauri::{AppHandle, Listener, Manager, Webview};

use crate::shell::{self, Shell, View};

const PATIENCE: Duration = Duration::from_secs(20);

/// The keyboard checks need an unlocked screen.
const NOT_IN_FRONT: &str = "the app could not come to the front";

fn must_run_everything() -> bool {
    std::env::var_os("SELFTEST_STRICT").is_some()
}

type Outcome<T = ()> = Result<T, String>;

pub fn redirect_download(destination: &mut PathBuf) {
    if let Some(name) = destination.file_name() {
        *destination = downloads().join(name);
    }
}

fn downloads() -> PathBuf {
    std::env::temp_dir().join(format!("client-selftest-{}", std::process::id()))
}

pub fn start(app: AppHandle) {
    thread::spawn(move || {
        let mut report = Report::default();
        let _ = std::fs::create_dir_all(downloads());
        let run = match std::env::var("SELFTEST_ODOO") {
            Ok(target) => odoo::run(&app, &mut report, &target),
            Err(_) => local_pages(&app, &mut report),
        };
        if let Err(error) = run {
            report.add("the run finished", Err(error));
        }
        for instance in own_instances(&app) {
            report.add(
                "removing an instance deletes its profile",
                removing(&app, instance),
            );
        }
        let _ = std::fs::remove_dir_all(downloads());
        println!(
            "{} passed, {} failed, {} skipped",
            report.passed, report.failed, report.skipped
        );
        std::process::exit(i32::from(report.failed > 0));
    });
}

/// Removes an instance and looks for what it kept on disk.
fn removing(app: &AppHandle, instance: InstanceId) -> Outcome {
    tauri::async_runtime::block_on(async {
        shell::remove_instance(app, instance).await.map_err(text)?;
        let left = shell::profiles(app).await.unwrap_or_default();
        if !left.contains(&instance) {
            return Ok(());
        }
        // Still in use: the next start deletes it. It must be empty.
        #[cfg(target_os = "macos")]
        return same(
            crate::macos::sites_with_data(app, instance)
                .await
                .map_err(text)?,
            0,
        );
        #[cfg(not(target_os = "macos"))]
        Err("the profile is still there".into())
    })
}

const PREFIX: &str = "selftest ";

fn own_instances(app: &AppHandle) -> Vec<InstanceId> {
    let snapshot = app.state::<Shell>().snapshot();
    let instances = snapshot.instances.iter();
    let own = instances.filter(|instance| instance.name.starts_with(PREFIX));
    own.map(|instance| instance.id).collect()
}

#[derive(Default)]
pub struct Report {
    passed: u32,
    failed: u32,
    skipped: u32,
}

impl Report {
    pub fn add(&mut self, name: &str, outcome: Outcome) {
        match outcome {
            // Says so out loud: a check that did not run proves nothing.
            Err(error) if error == NOT_IN_FRONT && !must_run_everything() => {
                self.skipped += 1;
                println!("SKIP  {name}: {error}");
            }
            Ok(()) => {
                self.passed += 1;
                println!("ok    {name}");
            }
            Err(error) => {
                self.failed += 1;
                println!("FAIL  {name}: {error}");
            }
        }
    }
}

pub fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub fn same<T: PartialEq + std::fmt::Debug>(actual: T, expected: T) -> Outcome {
    if actual == expected {
        Ok(())
    } else {
        Err(format!("expected {expected:?}, got {actual:?}"))
    }
}

pub fn wait<T>(what: &str, mut probe: impl FnMut() -> Option<T>) -> Outcome<T> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(value) = probe() {
            return Ok(value);
        }
        if Instant::now() > deadline {
            return Err(format!("timed out: {what}"));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub struct Page {
    app: AppHandle,
    pub tab: TabId,
    webview: Webview,
}

impl Page {
    pub fn open(app: &AppHandle, instance: InstanceId, url: &str) -> Outcome<Self> {
        let tab = shell::open_tab(app, instance, url.parse().map_err(text)?)
            .map_err(text)?
            .ok_or("unknown instance")?;
        let webview = shell::active_webview(app).ok_or("the tab has no webview")?;
        #[cfg(target_os = "macos")]
        webview
            .with_webview(|platform| crate::macos::draw_while_covered(&platform))
            .map_err(text)?;
        let page = Self {
            app: app.clone(),
            tab,
            webview,
        };
        page.ready()?;
        Ok(page)
    }

    pub fn ready(&self) -> Outcome {
        wait("the page to load", || {
            (self.js("document.readyState === 'complete' && location.protocol !== 'about:'")
                == Ok(Value::Bool(true)))
            .then_some(())
        })
    }

    /// Evaluates an expression that is not a promise.
    pub fn js(&self, expression: &str) -> Outcome<Value> {
        let (sender, receiver) = mpsc::channel();
        self.webview
            .eval_with_callback(expression, move |result| {
                let _ = sender.send(result);
            })
            .map_err(text)?;
        let json = receiver.recv_timeout(PATIENCE).map_err(text)?;
        Ok(serde_json::from_str(&json).unwrap_or(Value::Null))
    }

    /// Runs the body of an async function and returns its result.
    pub fn run(&self, body: &str) -> Outcome<Value> {
        self.js(&format!(
            "window.__done = null; (async () => {{ {body} }})().then(
                (value) => (window.__done = {{ value: value ?? null }}),
                (error) => (window.__done = {{ error: String(error?.message ?? error) }}),
            ); 0"
        ))?;
        let done = wait("the script to finish", || {
            self.js("window.__done").ok().filter(|done| !done.is_null())
        })?;
        match done.get("error") {
            Some(error) => Err(error.to_string()),
            None => Ok(done["value"].clone()),
        }
    }

    pub fn activate(&self) -> Outcome {
        shell::activate_tab(&self.app, self.tab).map_err(text)
    }

    /// As a click in the page does, which nobody tells the app about.
    fn give_keyboard(&self) {
        let _ = self.webview.window().set_focus();
        let _ = self.webview.set_focus();
    }

    /// Goes to a page in sight, which makes its tab the active one.
    fn go_to(&self) -> Outcome {
        wait("the page with the keyboard to be the active one", || {
            if self.app.state::<Shell>().snapshot().active == Some(self.tab) {
                return Some(());
            }
            self.give_keyboard();
            thread::sleep(Duration::from_millis(250));
            None
        })
    }

    #[cfg(not(target_os = "macos"))]
    fn take_keyboard(&self) -> Outcome {
        wait("the page to have the keyboard", || {
            if self.js("document.hasFocus()") == Ok(Value::Bool(true)) {
                return Some(());
            }
            self.give_keyboard();
            thread::sleep(Duration::from_millis(250));
            None
        })
    }

    /// Another program sends the key, and on Windows our window does not always
    /// get the keyboard back in time. A key that never arrived is pressed again;
    /// the error says which ones did arrive.
    #[cfg(not(target_os = "macos"))]
    fn press_until(
        &self,
        what: &str,
        linux: &str,
        windows: &str,
        done: impl Fn() -> bool,
    ) -> Outcome {
        self.js("window.__seen = []; addEventListener('keydown',
                 (e) => window.__seen.push([e.key, e.ctrlKey, e.shiftKey]), true); 0")?;
        for _ in 0..4 {
            self.take_keyboard()?;
            press_keys(linux, windows)?;
            let deadline = Instant::now() + Duration::from_secs(4);
            while Instant::now() < deadline {
                if done() {
                    return Ok(());
                }
                thread::sleep(Duration::from_millis(50));
            }
            if self.js("window.__seen.length")? != 0 {
                break;
            }
        }
        let seen = self.js("JSON.stringify([document.hasFocus(), window.__seen])");
        Err(format!("timed out: {what}; focus and keys: {seen:?}"))
    }

    /// The keyboard checks mean nothing unless the app is in front.
    #[cfg(target_os = "macos")]
    pub fn press(&self, keys: &'static [crate::macos::Key]) -> Outcome {
        to_the_front(&self.app)?;
        for key in keys {
            self.app
                .run_on_main_thread(move || crate::macos::press(key))
                .map_err(text)?;
            thread::sleep(Duration::from_millis(40));
        }
        Ok(())
    }
}

/// Collects the payloads of an app event.
#[derive(Clone, Default)]
pub struct Events(Arc<Mutex<Vec<Value>>>);

impl Events {
    pub fn of(app: &AppHandle, name: &str) -> Self {
        let events = Self::default();
        let sink = events.clone();
        app.listen_any(name, move |event| {
            let payload = serde_json::from_str(event.payload()).unwrap_or(Value::Null);
            sink.all().push(payload);
        });
        events
    }

    pub fn all(&self) -> std::sync::MutexGuard<'_, Vec<Value>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn find(&self, field: &str, text: &str) -> Option<Value> {
        let all = self.all();
        let matches = |value: &&Value| {
            let value = if field.is_empty() {
                value
            } else {
                &value[field]
            };
            value.as_str().is_some_and(|value| value.contains(text))
        };
        all.iter().find(matches).cloned()
    }
}

pub fn instance(app: &AppHandle, name: &str, address: &str) -> Outcome<InstanceId> {
    let address = parse_address(address).map_err(|error| format!("{error:?}"))?;
    let instance = Instance::new(&format!("{PREFIX}{name}"), address);
    let id = instance.id;
    shell::add_instance(app, instance).map_err(text)?;
    Ok(id)
}

pub fn downloaded(name: &str, starts_with: &[u8]) -> Outcome {
    let path = downloads().join(name);
    let read = |path: &Path| std::fs::read(path).ok().filter(|bytes| !bytes.is_empty());
    let bytes = wait("the file to arrive", || read(&path))?;
    if bytes.starts_with(starts_with) {
        Ok(())
    } else {
        Err(format!("{name} has the wrong content"))
    }
}

fn local_pages(app: &AppHandle, report: &mut Report) -> Outcome {
    let port = server::start().map_err(text)?;
    let home = format!("http://localhost:{port}");
    // Another origin on the same server plays the part of the outside web.
    let outside = format!("http://127.0.0.1:{port}");
    let external = Events::of(app, "opened-externally");
    let notified = Events::of(app, "notified");

    let first = instance(app, "one", &home)?;
    let second = instance(app, "two", &home)?;
    let a1 = Page::open(app, first, &format!("{home}/login?user=alice"))?;
    let b1 = Page::open(app, second, &format!("{home}/login?user=bob"))?;
    let a2 = Page::open(app, first, &format!("{home}/"))?;
    let b2 = Page::open(app, second, &format!("{home}/"))?;
    let a3 = Page::open(app, first, &format!("{home}/"))?;

    report.add("tabs and page fit in the window in every arrangement", {
        arrangements(app, &a3)
    });
    report.add("the tabs have room for the title of their page", {
        readable_tabs(app, &a3)
    });

    let who = "return (await fetch('/whoami')).text()";
    report.add("tabs of one instance share the session", {
        a2.run(who).and_then(|user| same(user, "user=alice".into()))
    });
    report.add("instances on the same address keep separate sessions", {
        let one = a1.run(who).and_then(|user| same(user, "user=alice".into()));
        let two = b2.run(who).and_then(|user| same(user, "user=bob".into()));
        one.and(two)
    });
    report.add("instances keep separate local storage", {
        a1.js("localStorage.setItem('k', 'alice'); 0")?;
        // Another process holds the other tab, so the value takes a moment.
        wait("the value in the other tab", || {
            (a2.js("localStorage.getItem('k')") == Ok("alice".into())).then_some(())
        })
        .and_then(|()| b1.js("localStorage.getItem('k')"))
        .and_then(|value| same(value, Value::Null))
    });

    report.add("the developer mode of Odoo turns on and off", {
        developer_mode(app, first, &home, &a3)
    });

    #[cfg(target_os = "macos")]
    report.add(
        "the box to find a text is made the first time somebody asks, ready to type in",
        first_box(app, &a3),
    );
    report.add("a text is found in the page, and in its fields", {
        finding(app, first, &home)
    });
    a3.activate()?;
    report.add(
        "an instance gets another name, color, place and sign-in site",
        {
            let spare = Page::open(app, second, &format!("{home}/spare"))?;
            let outcome = editing(app, second, &spare);
            shell::close_tab(app, spare.tab).map_err(text)?;
            outcome
        },
    );
    a3.activate()?;
    report.add("a page opens in another account, without its token", {
        in_another_account(app, first, second, &home)
    });
    a3.activate()?;
    report.add("the fields of a record show next to another account's", {
        comparing(app, first, second, &home)
    });
    #[cfg(unix)]
    report.add(
        "an AI agent reads what the person shares and nothing else",
        {
            agents::permission(app, first, second).and_then(|()| {
                let interface = Page {
                    app: app.clone(),
                    tab: a3.tab,
                    webview: app.get_webview(shell::UI).ok_or("no interface")?,
                };
                agents::on_screen(app, &interface)
            })
        },
    );
    a3.activate()?;
    report.add("a favorite opens its page again", {
        favorites(app, first, &home)
    });
    a3.activate()?;
    report.add("the pages of production and test show what they are", {
        marking(app, first, &home, &b2)
    });
    a3.activate()?;
    #[cfg(target_os = "macos")]
    report.add("the menu speaks the language of the interface", {
        menu_language(app, &a3)
    });
    report.add("back and forward go through the screens of a page", {
        travelling(app, first, &home)
    });
    a3.activate()?;
    report.add("the zoom is of the whole instance and of no other", {
        zooming(app, first, &home, [&a2, &a3], &b2)
    });

    report.add("a page cannot call the commands of the interface", {
        allowed(&a3, OF_THE_INTERFACE).and_then(|allowed| same(allowed, "".into()))
    });

    report.add("a page notification becomes a system one", {
        a3.run(
            "const { state } = await navigator.permissions.query({ name: 'notifications' });
             new Notification('New message', { body: 'from alice' });
             return [Notification.permission, state].join()",
        )
        .and_then(|permission| same(permission, "granted,granted".into()))
        .and_then(|()| wait("the notification", || notified.find("body", "from alice")))
        .map(|_| ())
    });
    report.add("a page cannot flood notifications", {
        a2.js("for (let i = 0; i < 50; i++) new Notification('x', { body: 'flood' }); 0")?;
        thread::sleep(Duration::from_millis(700));
        let shown = notified
            .all()
            .iter()
            .filter(|n| n["body"] == "flood")
            .count();
        if shown > 0 && shown <= 6 {
            Ok(())
        } else {
            Err(format!("{shown} were shown"))
        }
    });

    report.add("a page can save its work before it goes away", leaving(&a2));
    report.add("a hard reload brings what the page had kept again", {
        reloading(app, first, &home)
    });
    a3.activate()?;
    report.add("window.open makes a tab and returns a window", {
        let before = app.state::<Shell>().snapshot().tabs.len();
        a3.js("{ const w = window.open('/popup', '_blank'); Boolean(w && !w.closed) }")
            .and_then(|opened| same(opened, true.into()))
            .and_then(|()| {
                wait("the tab", || {
                    let tabs = app.state::<Shell>().snapshot().tabs;
                    (tabs.len() == before + 1 && tabs.iter().any(|t| t.url.path() == "/popup"))
                        .then_some(())
                })
            })
    });
    a3.activate()?;
    report.add("a blank-target link makes a tab", blank_link(app, &a3));

    a3.activate()?;
    report.add("an embedded frame from another site loads in place", {
        let frame = format!(
            "const frame = document.createElement('iframe');
             const loaded = new Promise((resolve) => addEventListener('message', (e) => resolve(e.data)));
             frame.src = '{outside}/embedded';
             document.body.append(frame);
             return Promise.race([loaded, new Promise((r) => setTimeout(r, 5000, 'no answer'))])"
        );
        a3.run(&frame)
            .and_then(|answer| same(answer, "embedded ran without bridge".into()))
            .and_then(|()| match external.find("", "embedded") {
                Some(_) => Err("it also opened the browser".into()),
                None => Ok(()),
            })
    });
    report.add(
        "leaving the instance opens the browser and keeps the page",
        {
            a3.js(&format!("location.href = '{outside}/outside'; 0"))?;
            wait("the browser", || external.find("", "/outside"))
                .and_then(|_| {
                    thread::sleep(Duration::from_millis(500));
                    a3.ready()
                })
                .and_then(|()| a3.js("location.origin"))
                .and_then(|origin| same(origin, home.clone().into()))
        },
    );

    report.add("a PDF attachment is saved", {
        a3.js("document.getElementById('pdf').click(); 0")?;
        downloaded("report.pdf", b"%PDF-")
    });
    report.add("a file built by the page is saved, as Odoo does", {
        a3.js("{ const link = document.createElement('a');
               link.href = URL.createObjectURL(new Blob(['a,b'], { type: 'text/csv' }));
               link.download = 'export.csv'; document.body.append(link); link.click(); 0 }")?;
        downloaded("export.csv", b"a,b")
    });

    report.add(
        "a tab opened only for a file closes by itself",
        only_for_a_file(app, &a3),
    );
    a3.activate()?;

    #[cfg(target_os = "macos")]
    report.add("arrow keys only move the cursor", typing(&a3));
    #[cfg(target_os = "macos")]
    report.add(
        "Cmd+K and Cmd+S are for Odoo, Cmd+Shift+S is ours",
        command_keys(&a3),
    );
    #[cfg(not(target_os = "macos"))]
    report.add("shortcuts work on a page and on our interface", {
        shortcuts(app, &a3)
    });
    a3.activate()?;
    report.add("a click on a notification goes to its tab", {
        notification_click(app, &a2, &b2)
    });
    a3.activate()?;
    report.add(
        "idle tabs sleep, except the needed ones",
        sleeping(app, &a2),
    );
    report.add(
        "two tabs show side by side, and the one in use is the active one",
        { side_by_side(app, first, second, &home) },
    );
    report.add(
        "going to the page at the side makes its tab the active one",
        { side_with_the_keyboard(app, first, second, &home) },
    );
    // Those two put the other tabs to sleep, and with them their pages.
    let a3 = Page::open(app, first, &format!("{home}/"))?;
    #[cfg(target_os = "macos")]
    {
        let heavy = Page::open(app, first, &format!("{home}/heavy"))?;
        let light = Page::open(app, first, &format!("{home}/light"))?;
        report.add("the app knows how much memory a page takes", {
            weighing(app, &heavy, &light)
        });
        a3.activate()?;
        report.add(
            "a heavy page out of sight sleeps, and a light one stays awake",
            {
                rest_heavy_now(app);
                let left = awake(app);
                same(
                    [heavy.tab, light.tab].map(|tab| left.contains(&tab)),
                    [false, true],
                )
            },
        );
        report.add(
            "the mark of a heavy tab loads its page again and frees its memory",
            renewing(app, heavy.tab),
        );
        a3.activate()?;
        shell::close_tabs(app, &[heavy.tab, light.tab]).map_err(text)?;
        report.add(
            "pages that take too much together sleep, the most forgotten first, until the rest fits",
            {
                let old = Page::open(app, first, &format!("{home}/old"))?;
                let new = Page::open(app, first, &format!("{home}/new"))?;
                let outcome = fitting(app, [&old, &new], &a3);
                shell::close_tabs(app, &[old.tab, new.tab]).map_err(text)?;
                outcome
            },
        );
        report.add("the app knows how short of memory the system is", {
            match crate::macos::memory_pressure() {
                Some(1 | 2 | 4) => Ok(()),
                level => Err(format!("the system says {level:?}")),
            }
        });
    }
    // A third account with one tab, which sleeps and wakes.
    let third = instance(app, "three", &home)?;
    let lone = Page::open(app, third, &format!("{home}/login?user=carol"))?.tab;
    #[cfg(target_os = "macos")]
    report.add(
        "a heavy page sleeps even as the last one of its instance, and a watcher takes its place",
        resting_alone(app, lone, third, &a3),
    );
    #[cfg(target_os = "macos")]
    report.add(
        "a heavy page in front sleeps once nobody sees the window",
        resting_unseen(app, lone, third),
    );
    #[cfg(target_os = "macos")]
    report.add(
        "a tab that slept in front wakes by itself when the window comes back",
        waking_seen(app, lone, third),
    );
    #[cfg(target_os = "macos")]
    report.add(
        "the app knows whether anybody can see its window, and a heavy page stays while they can",
        seeing(app, lone),
    );
    a3.activate()?;
    report.add(
        "the last tab of an instance sleeps if the person asks, and a watcher takes its place",
        resting_when_asked(app, lone, third, &a3),
    );
    report.add(
        "the title of a watcher counts as unread for its instance",
        counting_for_the_watcher(app, lone, third),
    );
    report.add(
        "a watcher cannot call the commands of a tab nor of the interface",
        watcher(app, third, lone).and_then(|watcher| {
            let calls = format!("{OF_THE_INTERFACE}{OF_A_TAB}");
            allowed(&watcher, &calls).and_then(|allowed| same(allowed, "".into()))
        }),
    );
    report.add(
        "a watcher stays in its instance and opens nothing",
        confining_the_watcher(app, lone, third, (&home, &outside), &external),
    );
    #[cfg(target_os = "macos")]
    report.add(
        "a watcher that gets heavy gets another page",
        renewing_the_watcher(app, lone, third),
    );
    report.add(
        "a watcher that shows no page of Odoo gets another one",
        reviving_the_watcher(app, lone, third),
    );
    report.add(
        "a notification of a watcher is of its instance, and it cannot flood",
        hearing_the_watcher(app, lone, third, &notified),
    );
    report.add(
        "a click on the notification of a watcher wakes a tab of its instance, and the watcher goes",
        answering_the_watcher(app, lone, third),
    );
    a3.activate()?;
    report.add(
        "removing an instance removes its watcher",
        removing_the_watched(app, lone, third),
    );
    #[cfg(target_os = "macos")]
    report.add("closing the window keeps the app and its pages", {
        closing_the_window(app, &a3)
    });
    report.add("the menu of a tab copies the address it shows", {
        copying(app, &a3, &home)
    });
    report.add("the next start brings the tabs back", restoring(app));
    report.add("a link from outside opens its page", links(app, &home));
    report.add("a new tab asks which of several instances", choosing(app));
    report.add("a web link opens here only if it is of an instance", {
        web_links(app, &home, &external)
    });
    // It closes the tabs of the checks above, so it goes last.
    report.add("the menu of a tab spares pins and unsaved work", {
        tab_options(app, first, &home)
    });
    Ok(())
}

/// What only our interface may call, and what the plugins offer to whoever is
/// allowed.
const OF_THE_INTERFACE: &str = "
    ['ui_state', {}],
    ['ui_add_instance', { name: 'x', address: 'x.test' }],
    ['ui_change_instance', { instance: 'x', changes: { name: 'x', color: 0, kind: 'test', sign_in_hosts: '', agents: true } }],
    ['ui_copy_for_agent', { how: 'command' }],
    ['ui_find_in_page', { text: 'x', step: 0 }],
    ['ui_renew_tab', { tab: 1 }],
    ['ui_read_record', { instance: 'x', record: { of: { model: 'res.users' }, id: 1 }, with: null }],
    ['plugin:event|listen', { event: 'state', target: { kind: 'Any' }, handler: 1 }],
    ['plugin:opener|open_url', { url: 'https://x.test' }],
    ['plugin:notification|notify', { options: { title: 'x' } }],";

/// What the page of a tab may call besides a notification.
const OF_A_TAB: &str = "
    ['bridge_open', { url: location.origin + '/opened' }],
    ['bridge_focus', {}],
    ['bridge_print', {}],
    ['shortcut', { action: 'new-tab' }],";

/// Calls each command from a page and says which ones went through.
fn allowed(page: &Page, calls: &str) -> Outcome<Value> {
    page.run(&format!(
        "const allowed = [];
         for (const [command, args] of [{calls}]) {{
             await __TAURI_INTERNALS__.invoke(command, args).then(() => allowed.push(command), () => {{}});
         }}
         return allowed.join()"
    ))
}

fn developer_mode(app: &AppHandle, instance: InstanceId, home: &str, other: &Page) -> Outcome {
    let shell = app.state::<Shell>();
    let page = Page::open(app, instance, &format!("{home}/odoo?view=list#record"))?;
    let interface = Page {
        app: app.clone(),
        tab: page.tab,
        webview: app.get_webview(shell::UI).ok_or("no interface")?,
    };
    let shows = |mode: &str, debug: &str, query: &str| {
        let mut seen = (Value::Null, Value::Null);
        wait("the mode to change", || {
            seen = (
                interface
                    .js(
                        "{ const { hidden, dataset } = document.querySelector('#developer');
                              hidden ? 'hidden' : dataset.mode }",
                    )
                    .ok()?,
                page.js("[odoo.debug, location.search, location.hash].join(' ')")
                    .ok()?,
            );
            let expected = format!("{debug} {query} #record");
            (seen.0 == mode && seen.1 == expected.as_str()).then_some(())
        })
        .map_err(|error| format!("{error} to {mode}: {seen:?}"))
    };
    let press = |event: &str| {
        interface.js(&format!(
            "document.querySelector('#developer').dispatchEvent(new MouseEvent('{event}')); 0"
        ))
    };
    shows("off", "", "?view=list")?;
    press("click")?;
    shows("on", "1", "?view=list&debug=1")?;
    press("click")?;
    shows("off", "", "?view=list&debug=0")?;
    for event in ["click", "click", "dblclick"] {
        press(event)?;
    }
    shows("assets", "assets", "?view=list&debug=assets")?;
    shell::set_developer_mode(app, None).map_err(text)?;
    shows("off", "", "?view=list&debug=0")?;

    // The button goes away on a page that is not of Odoo, and nothing happens there.
    other.activate()?;
    wait("the button to go away", || {
        (interface.js("document.querySelector('#developer').hidden") == Ok(true.into()))
            .then_some(())
    })?;
    shell::set_developer_mode(app, None).map_err(text)?;
    thread::sleep(Duration::from_millis(300));
    same(other.js("location.search")?, "".into())?;
    let before = shell.snapshot().tabs.len();
    shell::close_tab(app, page.tab).map_err(text)?;
    same(shell.snapshot().tabs.len(), before - 1)?;
    other.activate()
}

/// The box to find a text is a webview like a page, and most days nobody asks
/// for it. The first time it comes as it does every other time.
#[cfg(target_os = "macos")]
fn first_box(app: &AppHandle, page: &Page) -> Outcome {
    if app.get_webview(shell::SEEKER).is_some() {
        return Err("the box is there before anybody asked for it".into());
    }
    page.activate()?;
    shell::find_in_page(app).map_err(text)?;
    box_is_over(app, page, true)?;
    let the_box = Page {
        app: app.clone(),
        tab: page.tab,
        webview: app.get_webview(shell::SEEKER).ok_or("no box")?,
    };
    wait("the field of the box to be ready to type in", || {
        // Also false while the box still loads and has no field.
        let field = "document.activeElement?.matches('#seek input') ?? false";
        (the_box.js(field) == Ok(true.into())).then_some(())
    })?;
    tauri::async_runtime::block_on(shell::stop_finding(app)).map_err(text)?;
    box_is_over(app, page, false)
}

/// Looks for a text the way the interface does, from its own field.
fn finding(app: &AppHandle, instance: InstanceId, home: &str) -> Outcome {
    let shell = app.state::<Shell>();
    let page = Page::open(app, instance, &format!("{home}/finding"))?;
    let interface = Page {
        app: app.clone(),
        tab: page.tab,
        webview: app.get_webview(shell::SEEKER).ok_or("no box")?,
    };
    // As in a form of Odoo: labels, fields, a bold word and what nobody sees.
    page.js("document.body.innerHTML = `
            <p>N\u{f3}mina de <b>enero</b></p><p hidden>nomina</p>
            <div style='display: contents'><span>La NOMINA\n   de</span> febrero</div>
            <input id='name' value='Nomina 7'><input type='password' value='nomina'>
            <script type='text/plain'>nomina</script>
            <div id='box' style='height: 200px; overflow: auto'>
                <p style='height: 3000px'>x</p><p id='last'>nomina</p></div>
            <p>nomi</p><p>na</p>`; 0")?;
    let count = |expected: &str| {
        let mut seen = Value::Null;
        wait("the count", || {
            seen = interface
                .js("document.querySelector('#seek output').textContent")
                .ok()?;
            (seen == expected).then_some(())
        })
        .map_err(|error| format!("{error} {expected}: {seen}"))
    };
    let look_for = |text: &str| {
        interface.js(&format!(
            "{{ const field = document.querySelector('#seek input'); field.value = '{text}';
                field.dispatchEvent(new Event('input')); 0 }}"
        ))
    };
    let key = |options: &str| {
        interface.js(&format!(
            "document.querySelector('#seek input').dispatchEvent(new KeyboardEvent('keydown',
                {{ bubbles: true, cancelable: true, {options} }})); 0"
        ))
    };
    let marked = || page.js("document.querySelectorAll('[data-ohdoo-match]').length");

    // Nothing else moves, so hidden tabs stay hidden.
    let before = shell.snapshot().preferences;
    for tabs_side in [client_core::TabsSide::Left, client_core::TabsSide::Top] {
        let hidden = client_core::Preferences {
            tabs_hidden: true,
            tabs_side,
        };
        shell::set_preferences(app, hidden, false).map_err(text)?;
        thread::sleep(client_core::GLIDE * 2);
        let around = || -> Outcome<_> {
            let ui = app.get_webview(shell::UI).ok_or("no interface")?;
            Ok([area_of(&ui)?, area_of(&page.webview)?])
        };
        let placed = around()?;
        shell::find_in_page(app).map_err(text)?;
        box_is_over(app, &page, true)?;
        thread::sleep(client_core::GLIDE * 2);
        same(around()?, placed)?;
        same(shell.snapshot().revealed, false)?;
        // Tabs that come out on top do not cover it.
        shell::reveal_tabs(app, true).map_err(text)?;
        thread::sleep(client_core::GLIDE * 2);
        box_is_over(app, &page, true)?;
        shell::reveal_tabs(app, false).map_err(text)?;
        thread::sleep(client_core::GLIDE * 2);
        same(around()?, placed)?;
    }

    look_for("nomina")?;
    count("1/4")?;
    same(marked()?, 1.into())?;
    // Someone types fast: the marks are of the last text, not of the slowest.
    for _ in 0..10 {
        look_for("nothing like it")?;
        look_for("nomina")?;
        thread::sleep(Duration::from_millis(100));
        same(marked()?, 1.into())?;
    }
    look_for("n\u{f3}mina  de")?;
    count("1/2")?;
    look_for("de enero")?;
    count("1/1")?;
    look_for("nomina")?;
    count("1/4")?;
    // Back from the first one goes to the last, which has to come into sight.
    key("key: 'Enter', shiftKey: true")?;
    count("4/4")?;
    same(
        page.js("{ const [one, box] = ['last', 'box'].map((id) => document.getElementById(id).getBoundingClientRect());
                   one.top >= box.top && one.bottom <= box.bottom }")?,
        true.into(),
    )?;
    interface.js("document.querySelector('#seek').requestSubmit(); 0")?;
    count("1/4")?;
    picture(app, "finding")?;
    let none = interface.js("document.documentElement.lang === 'es' ? 'Ninguna' : 'None'")?;
    look_for("nothing like it")?;
    count(none.as_str().unwrap_or_default())?;

    look_for("nomina")?;
    count("1/4")?;
    key("key: 'Escape'")?;
    box_is_over(app, &page, false)?;
    same(marked()?, 0.into())?;
    shell::set_preferences(app, before, false).map_err(text)?;
    shell::close_tab(app, page.tab).map_err(text)
}

/// Where a webview is in the window, in logical pixels.
fn area_of(webview: &Webview) -> Outcome<client_core::Area> {
    let bounds = webview.bounds().map_err(text)?;
    let scale = webview.window().scale_factor().map_err(text)?;
    let position = bounds.position.to_logical::<f64>(scale);
    let size = bounds.size.to_logical::<f64>(scale);
    Ok(client_core::Area {
        x: position.x.round(),
        y: position.y.round(),
        width: size.width.round(),
        height: size.height.round(),
    })
}

/// Whether the box to find a text lies over a page, in its corner, and gets the
/// clicks there. When it goes, the page gets them.
fn box_is_over(app: &AppHandle, page: &Page, expected: bool) -> Outcome {
    let shell = app.state::<Shell>();
    let seeker = app.get_webview(shell::SEEKER).ok_or("no box")?;
    let mut seen = String::new();
    wait("the box to come or go", || {
        let snapshot = shell.snapshot();
        let areas = shell::areas(&page.webview.window(), &snapshot).ok()?;
        let should = shell::seeker_area(&snapshot, areas);
        let is = area_of(&seeker).ok()?;
        let clicks = gets_a_click(&seeker, page, is);
        seen = format!("should be at {should:?}, is at {is:?}, clicks: {clicks:?}");
        let there = should.is_some_and(|should| {
            let off = [should.x - is.x, should.y - is.y, should.width - is.width];
            off.iter().all(|distance| distance.abs() <= 1.0)
        });
        let active = snapshot.active == Some(page.tab);
        (clicks == Ok(expected) && (!expected || (there && active))).then_some(())
    })
    .map_err(|error| format!("{error}: {seen}"))
}

/// Whether the view under a point of the window is the box.
#[cfg(target_os = "macos")]
fn gets_a_click(seeker: &Webview, _page: &Page, _area: client_core::Area) -> Outcome<bool> {
    let (sender, receiver) = mpsc::channel();
    let look = move |platform| {
        let _ = sender.send(crate::macos::takes_clicks(&platform));
    };
    seeker.with_webview(look).map_err(text)?;
    receiver.recv_timeout(PATIENCE).map_err(text)
}

/// Clicks with the real mouse in the middle of the box and says who got it.
#[cfg(not(target_os = "macos"))]
fn gets_a_click(seeker: &Webview, page: &Page, area: client_core::Area) -> Outcome<bool> {
    let the_box = Page {
        app: page.app.clone(),
        tab: page.tab,
        webview: seeker.clone(),
    };
    for one in [&the_box, page] {
        one.js("window.__clicks ??= (addEventListener('pointerdown', () => window.__clicks++, true), 0);
                window.__clicks = 0; 0")?;
    }
    let window = seeker.window();
    let scale = window.scale_factor().map_err(text)?;
    let origin = window.inner_position().map_err(text)?;
    let at = |start: i32, along: f64| start + (along * scale) as i32;
    click(
        at(origin.x, area.x + area.width / 3.0),
        at(origin.y, area.y + area.height / 2.0),
    )?;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        for (one, is_box) in [(&the_box, true), (page, false)] {
            if one.js("window.__clicks")? != 0 {
                return Ok(is_box);
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("nobody got the click".into())
}

/// Presses a key of the menu, or runs what it does where there is no menu.
fn menu_key(app: &AppHandle, _key: &'static str, _shift: bool, _action: &str) -> Outcome {
    #[cfg(target_os = "macos")]
    {
        let (sender, receiver) = mpsc::channel();
        app.run_on_main_thread(move || {
            let _ = sender.send(crate::macos::press_on_menu(_key, _shift));
        })
        .map_err(text)?;
        same(receiver.recv_timeout(PATIENCE).map_err(text)?, true)
            .map_err(|_| format!("no item of the menu answers to {_key}"))
    }
    #[cfg(not(target_os = "macos"))]
    crate::actions::by_name(app, _action).map_err(text)
}

/// With the form that a person uses. The session of the instance stays.
fn editing(app: &AppHandle, instance: InstanceId, page: &Page) -> Outcome {
    let shell = app.state::<Shell>();
    let interface = Page {
        app: app.clone(),
        tab: page.tab,
        webview: app.get_webview(shell::UI).ok_or("no interface")?,
    };
    let place = || {
        let instances = shell.snapshot().instances;
        instances.iter().position(|one| one.id == instance)
    };
    let at = place().ok_or("no instance")?;
    let in_row = |script: &str| {
        interface.js(&format!(
            "{{ const row = document.querySelectorAll('#instances > li')[{at}]; {script}; 0 }}"
        ))
    };
    shell::show(app, View::Instances).map_err(text)?;
    wait("the list", || {
        (interface
            .js("document.querySelectorAll('#instances > li').length")
            .ok()?
            == shell.snapshot().instances.len())
        .then_some(())
    })?;
    in_row("row.querySelector('.remove').click()")?;
    in_row(&format!(
        "const form = row.querySelector('form'); form.elements.name.value = '{PREFIX}renamed';
         form.elements.color.value = '5'; form.requestSubmit()"
    ))?;
    wait("the change", || {
        let changed = shell.instance(instance)?;
        (changed.name == format!("{PREFIX}renamed") && changed.color == Some(5)).then_some(())
    })?;
    wait("the form to close", || {
        let closed = interface.js("document.querySelector('#instances form') === null");
        (closed == Ok(true.into())).then_some(())
    })?;
    page.run("return (await fetch('/whoami')).text()")
        .and_then(|user| same(user, "user=bob".into()))?;

    // A mistake says so and changes nothing; then it is fixed in the same form.
    in_row("row.querySelector('.remove').click()")?;
    in_row(
        "const form = row.querySelector('form'); form.elements.name.value = 'no';
         form.elements.hosts.value = '*.example.com'; form.requestSubmit()",
    )?;
    wait("the error", || {
        let error = format!(
            "document.querySelectorAll('#instances > li')[{at}].querySelector('form > p').textContent !== ''"
        );
        (interface.js(&error) == Ok(true.into())).then_some(())
    })?;
    same(
        shell.instance(instance).map(|one| one.name),
        Some(format!("{PREFIX}renamed")),
    )?;

    // The tabs that are already open let the new site in.
    let external = Events::of(app, "opened-externally");
    let site = "sign-in.invalid";
    page.js(&format!("location.href = 'https://{site}/before'; 0"))?;
    wait("the browser", || external.find("", "/before"))?;
    in_row(&format!(
        "const form = row.querySelector('form'); form.elements.name.value = '{PREFIX}renamed';
         form.elements.hosts.value = 'https://{site}/login'; form.requestSubmit()"
    ))?;
    wait("the site", || {
        let hosts = shell.instance(instance)?.sign_in_hosts;
        (hosts.iter().eq([site])).then_some(())
    })?;
    page.js(&format!("location.href = 'https://{site}/after'; 0"))?;
    thread::sleep(Duration::from_millis(700));
    same(external.find("", "/after"), None)?;

    in_row("row.querySelector('.remove').click()")?;
    in_row("row.querySelector('form > div > button').click()")?;
    wait("the new place", || (place() == Some(at - 1)).then_some(()))
}

fn in_another_account(app: &AppHandle, from: InstanceId, to: InstanceId, home: &str) -> Outcome {
    use crate::tab_menu::{Entry, run};
    let shell = app.state::<Shell>();
    let source = Page::open(
        app,
        from,
        &format!("{home}/odoo/sales/7?access_token=secret"),
    )?;
    tauri::async_runtime::block_on(run(app, Entry::OpenIn(to), source.tab)).map_err(text)?;
    let now = shell.snapshot();
    let at = |id: Option<TabId>| now.tabs.iter().position(|tab| Some(tab.id) == id);
    same(at(now.active), at(Some(source.tab)).map(|at| at + 1))?;
    let copy = Page {
        app: app.clone(),
        tab: now.active.ok_or("no tab")?,
        webview: shell::active_webview(app).ok_or("no page")?,
    };
    copy.ready()?;
    same(
        copy.js("location.href")?,
        format!("{home}/odoo/sales/7").into(),
    )?;
    copy.run("return (await fetch('/whoami')).text()")
        .and_then(|user| same(user, "user=bob".into()))?;
    shell::close_tabs(app, &[source.tab, copy.tab]).map_err(text)
}

/// Alice's order next to Bob's, from the menu of the tab to the screen.
fn comparing(app: &AppHandle, first: InstanceId, second: InstanceId, home: &str) -> Outcome {
    use crate::{
        reader::{self, Failure, Refusal},
        tab_menu::{Entry, run},
    };
    use client_core::record::{Of, Shown};
    use tauri::async_runtime::block_on;

    let shell = app.state::<Shell>();
    let page = Page::open(app, first, &format!("{home}/odoo/sales/7"))?;
    let on_screen = |label: String| -> Outcome<Page> {
        Ok(Page {
            app: app.clone(),
            tab: page.tab,
            webview: app.get_webview(&label).ok_or("no such view")?,
        })
    };
    let interface = on_screen(shell::UI.into())?;
    let rows = || {
        interface.js(
            "[...document.querySelectorAll('#record:not([hidden]) tbody tr')]
             .map((row) => [...row.cells].map((cell) => cell.innerText.replace(/\\s+/g, ' ').trim()).join('|')).join('\\n')",
        )
    };
    let shows = |what: &str, expected: &str| {
        let mut seen = Ok(Value::Null);
        wait(what, || {
            seen = rows();
            (seen == Ok(expected.into())).then_some(())
        })
        .map_err(|error| format!("{error}; {seen:?}"))
    };
    block_on(run(app, Entry::CompareWith(second), page.tab)).map_err(text)?;
    same(shell.snapshot().view, View::Record)?;
    // The text of the other person stays text.
    let lines = "Lines order_line one2many · sale.order.line|Desk Lamp|Desk Lamp";
    let note = "Note note text|—|<b id=injected>call</b>";
    shows("what differs", &format!("{lines}\n{note}"))?;
    same(
        interface.js("[...document.querySelectorAll('#record [data-alone]')].map((one) => one.textContent).join()")?,
        "Lamp,Lamp".into(),
    )?;
    interface.js("document.querySelector('#record [type=checkbox]').click(); 0")?;
    let name = "Reference name char|S00007|S00007";
    shows("every field", &format!("{lines}\n{note}\n{name}"))?;

    // The page that asks may do nothing here, and it is no tab.
    let asks = on_screen(reader::label(first))?;
    asks.run(
        "const answer = await window.__TAURI_INTERNALS__?.invoke('ui_state').then(() => 'open', () => 'closed');
         return [location.pathname, answer ?? 'closed'].join()",
    )
    .and_then(|answer| same(answer, "/web/health,closed".into()))?;
    asks.js("location.href = '/login?user=mallory'; 0")?;
    thread::sleep(Duration::from_millis(300));
    same(asks.js("location.pathname")?, "/web/health".into())?;

    menu_key(app, "I", true, "inspect")?;
    wait("the page", || {
        (shell.snapshot().view == View::Page).then_some(())
    })?;
    menu_key(app, "I", true, "inspect")?;
    shows(
        "the fields alone",
        "Lines order_line one2many · sale.order.line|Desk Lamp\nNote note text|—\nReference name char|S00007",
    )?;

    // One that is not there, a screen without records and nobody signed in.
    let ask = |of: Of, id, instance| {
        let record = Shown { of, id };
        block_on(reader::compare(app, instance, &record, None))
    };
    let missing = ask(Of::Model("sale.order".into()), 8, first).map_err(|e| format!("{e:?}"))?;
    same((missing.left, missing.lines.len()), (None, 0))?;
    same(ask(Of::Action("discuss".into()), 7, first).is_err(), true)?;
    let third = instance(app, "three", home)?;
    let refusal = Refusal::SignedOut;
    same(
        ask(Of::Action("sales".into()), 7, third),
        Err(Failure {
            instance: third,
            refusal,
        }),
    )?;
    block_on(shell::remove_instance(app, third)).map_err(text)?;
    same(app.get_webview(&reader::label(third)).is_none(), true)?;
    shell::close_tab(app, page.tab).map_err(text)
}

fn favorites(app: &AppHandle, instance: InstanceId, home: &str) -> Outcome {
    let shell = app.state::<Shell>();
    let own = || {
        let favorites = shell.snapshot().favorites;
        let own = favorites.iter().filter(|one| one.instance == instance);
        own.map(|one| (one.title.clone(), one.url.path().to_owned()))
            .collect::<Vec<_>>()
    };
    let page = Page::open(app, instance, &format!("{home}/odoo/sales"))?;
    // As Odoo does: the title and the address change and no page loads.
    page.js("document.title = '(2) Late orders'; history.pushState(null, '', '/odoo/late'); 0")?;
    wait("the title", || {
        let tabs = shell.snapshot().tabs;
        tabs.iter()
            .find(|tab| tab.title == "(2) Late orders")
            .map(|_| ())
    })?;
    menu_key(app, "d", false, "favorite")?;
    let late = ("Late orders".to_owned(), "/odoo/late".to_owned());
    wait("the favorite", || (own() == [late.clone()]).then_some(()))?;
    same(shell.snapshot().starred.contains(&page.tab), true)?;
    shell::close_tab(app, page.tab).map_err(text)?;

    let interface = Page {
        app: app.clone(),
        tab: page.tab,
        webview: app.get_webview(shell::UI).ok_or("no interface")?,
    };
    let choose = |what: &str| {
        shell::show(app, View::Finder).map_err(text)?;
        wait("the finder", || {
            (interface.js("!document.querySelector('#finder').hidden") == Ok(true.into()))
                .then_some(())
        })?;
        wait("the favorite in the finder", || {
            let script = format!(
                "{{ const row = [...document.querySelectorAll('#found li')].find((row) =>
                       row.querySelector('.close') && row.textContent.includes('Late orders'));
                   row?.{what}; Boolean(row) }}"
            );
            (interface.js(&script) == Ok(true.into())).then_some(())
        })
    };
    let shown = || {
        let now = shell.snapshot();
        let active = now.tabs.iter().find(|tab| Some(tab.id) == now.active);
        (
            now.view,
            active.map(|tab| (tab.id, tab.url.path().to_owned())),
        )
    };
    let before = shell.snapshot().tabs.len();
    choose("click()")?;
    let opened = wait("the page", || match shown() {
        (View::Page, Some((tab, path))) if path == "/odoo/late" => Some(tab),
        _ => None,
    })?;
    same(shell.snapshot().tabs.len(), before + 1)?;
    // Again goes to the same tab.
    choose("click()")?;
    wait("the page again", || {
        (shown() == (View::Page, Some((opened, "/odoo/late".into())))).then_some(())
    })?;
    same(shell.snapshot().tabs.len(), before + 1)?;
    choose("querySelector('.close').click()")?;
    wait("it to go", || own().is_empty().then_some(()))?;
    shell::close_tab(app, opened).map_err(text)
}

fn side_by_side(app: &AppHandle, first: InstanceId, second: InstanceId, home: &str) -> Outcome {
    use crate::tab_menu::{Entry, run};
    let shell = app.state::<Shell>();
    let window = app.get_window(shell::WINDOW).ok_or("no window")?;
    let third = Page::open(app, first, &format!("{home}/third"))?;
    let right = Page::open(app, second, &format!("{home}/right"))?;
    let left = Page::open(app, first, &format!("{home}/left"))?;
    let fits = |expected: &[&Page]| -> Outcome {
        let snapshot = shell.snapshot();
        let (_, area) = shell::areas(&window, &snapshot).map_err(text)?;
        let panes = shell::panes(&snapshot, area);
        same(
            panes.iter().map(|(tab, _)| *tab).collect::<Vec<_>>(),
            expected.iter().map(|page| page.tab).collect(),
        )?;
        for (page, (_, area)) in expected.iter().zip(panes) {
            let mut seen = Value::Null;
            wait("the page to fit", || {
                seen = page.js("[innerWidth, document.visibilityState]").ok()?;
                ((seen[0].as_f64()? - area.width).abs() <= 1.5).then_some(())
            })
            .map_err(|error| format!("{error}: {seen}, expected {area:?}"))?;
        }
        Ok(())
    };

    fits(&[&left])?;
    tauri::async_runtime::block_on(run(app, Entry::Beside, right.tab)).map_err(text)?;
    fits(&[&left, &right])?;
    same(shell.snapshot().active, Some(left.tab))?;
    picture(app, "side-by-side")?;

    // The page says that it has the keyboard, and one out of sight says it in vain.
    right.go_to()?;
    third.js("dispatchEvent(new Event('focus')); 0")?;
    thread::sleep(Duration::from_millis(300));
    same(shell.snapshot().active, Some(right.tab))?;
    fits(&[&left, &right])?;

    // The box to find a text is over its own page, and goes when the person leaves it.
    shell::find_in_page(app).map_err(text)?;
    box_is_over(app, &right, true)?;
    left.go_to()?;
    same(shell.snapshot().finding, None)?;
    box_is_over(app, &right, false)?;
    left.go_to()?;
    shell::find_in_page(app).map_err(text)?;
    box_is_over(app, &left, true)?;
    picture(app, "finding-beside")?;
    tauri::async_runtime::block_on(shell::stop_finding(app)).map_err(text)?;
    box_is_over(app, &left, false)?;
    right.activate()?;

    // Neither of them sleeps, and they come back together.
    rest_now(app);
    let now = awake(app);
    same(
        [left.tab, right.tab].map(|tab| now.contains(&tab)),
        [true; 2],
    )?;
    third.activate()?;
    same(shell.snapshot().in_sight, vec![third.tab])?;
    left.activate()?;
    fits(&[&left, &right])?;
    menu_key(app, "L", true, "side-by-side")?;
    wait("one alone", || {
        (shell.snapshot().in_sight == [left.tab]).then_some(())
    })?;
    fits(&[&left])?;
    shell::show_beside(app, right.tab).map_err(text)?;
    shell::close_tab(app, left.tab).map_err(text)?;
    same(shell.snapshot().active, Some(right.tab))?;
    fits(&[&right])?;
    shell::close_tabs(app, &[right.tab, third.tab]).map_err(text)
}

fn side_with_the_keyboard(
    app: &AppHandle,
    first: InstanceId,
    second: InstanceId,
    home: &str,
) -> Outcome {
    let shell = app.state::<Shell>();
    let right = Page::open(app, second, &format!("{home}/right"))?;
    let left = Page::open(app, first, &format!("{home}/left"))?;
    shell::show_beside(app, right.tab).map_err(text)?;
    right.go_to()?;

    // The other one is busy while the person passes through it, from before or
    // from then on, and says it too late.
    for busy in [
        "setTimeout(work)",
        "addEventListener('focus', work, { once: true })",
    ] {
        left.js(&format!(
            "{{ const work = () => {{ const end = Date.now() + 700; while (Date.now() < end); }};
                {busy}; 0 }}"
        ))?;
        thread::sleep(Duration::from_millis(50));
        left.give_keyboard();
        thread::sleep(Duration::from_millis(100));
        right.give_keyboard();
        left.js("0")?;
        thread::sleep(Duration::from_millis(300));
        same(shell.snapshot().active, Some(right.tab))
            .map_err(|error| format!("{busy}: {error}"))?;
    }

    // The keyboard comes back to where it was, which can be a part of the page.
    left.go_to()?;
    left.run(
        "const part = document.createElement('iframe'); part.src = '/part';
         const loaded = new Promise((done) => (part.onload = done));
         document.body.append(part); await loaded; part.contentWindow.focus()",
    )?;
    right.go_to()?;
    left.go_to()?;
    shell::close_tabs(app, &[right.tab, left.tab]).map_err(text)
}

fn marking(app: &AppHandle, instance: InstanceId, home: &str, other: &Page) -> Outcome {
    use client_core::{Changes, Kind};
    let shell = app.state::<Shell>();
    let page = Page::open(app, instance, &format!("{home}/marked"))?;
    let set = |kind: Kind| {
        let now = shell.instance(instance).ok_or("no instance")?;
        let changes = Changes {
            name: now.name,
            color: now.color.unwrap_or_default(),
            kind,
            sign_in_hosts: String::new(),
            agents: now.agents,
        };
        shell::change_instance(app, instance, &changes)
            .map_err(text)?
            .map_err(|error| format!("{error:?}"))
    };
    let line = |page: &Page| {
        page.js(
            "{ const line = document.querySelector('ohdoo-kind');
               const box = line?.getBoundingClientRect();
               line ? [getComputedStyle(line).backgroundColor, box.top, box.left, box.height, box.width === innerWidth,
                       document.elementFromPoint(20, 1) === line].join() : 'none' }",
        )
    };
    let shows = |expected: &str| {
        let mut seen = Value::Null;
        wait("the line", || {
            seen = line(&page).ok()?;
            (seen == expected).then_some(())
        })
        .map_err(|error| format!("{error} {expected}: {seen}"))
    };
    let production = "rgb(217, 45, 32),0,0,4,true,false";
    shows("none")?;
    set(Kind::Production)?;
    shows(production)?;
    same(line(other)?, "none".into())?;
    // Also in the next document, and in a new tab.
    page.js("window.__old = true; location.href = '/another'; 0")?;
    wait("the other page", || {
        (page.js("!window.__old && document.readyState") == Ok("complete".into())).then_some(())
    })?;
    shows(production)?;
    let new = Page::open(app, instance, &format!("{home}/new"))?;
    wait("the line in a new tab", || {
        (line(&new) == Ok(production.into())).then_some(())
    })?;
    shell::close_tab(app, new.tab).map_err(text)?;
    set(Kind::Test)?;
    shows("rgb(21, 112, 205),0,0,4,true,false")?;
    set(Kind::Unmarked)?;
    shows("none")?;
    shell::close_tab(app, page.tab).map_err(text)
}

#[cfg(target_os = "macos")]
fn menu_language(app: &AppHandle, page: &Page) -> Outcome {
    let interface = Page {
        app: app.clone(),
        tab: page.tab,
        webview: app.get_webview(shell::UI).ok_or("no interface")?,
    };
    let (sender, receiver) = mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = sender.send(crate::macos::menu_texts());
    })
    .map_err(text)?;
    let texts = receiver.recv_timeout(PATIENCE).map_err(text)?;
    let has = |wanted: &str| texts.iter().any(|text| text == wanted);
    let (ours, foreign) = if interface.js("document.documentElement.lang")? == "es" {
        ("Archivo", "File")
    } else {
        ("File", "Archivo")
    };
    if has(ours) && !has(foreign) {
        Ok(())
    } else {
        Err(format!("{texts:?}"))
    }
}

fn travelling(app: &AppHandle, instance: InstanceId, home: &str) -> Outcome {
    let page = Page::open(app, instance, &format!("{home}/odoo/sales"))?;
    // As Odoo does: the address changes and no page loads.
    page.js("window.__kept = true; history.pushState(null, '', '/odoo/sales/7'); 0")?;
    let shows = |path: &str| {
        wait("the screen", || {
            (page.js("window.__kept && location.pathname") == Ok(path.into())).then_some(())
        })
        .map_err(|error| format!("{error} {path}: {:?}", page.js("location.href")))
    };
    shows("/odoo/sales/7")?;
    menu_key(app, "[", false, "back")?;
    shows("/odoo/sales")?;
    menu_key(app, "]", false, "forward")?;
    shows("/odoo/sales/7")?;
    // Also to another document.
    page.js("location.href = '/odoo/invoices'; 0")?;
    wait("the other page", || {
        (page.js("!window.__kept && document.readyState") == Ok("complete".into())).then_some(())
    })?;
    menu_key(app, "[", false, "back")?;
    wait("the page before", || {
        (page.js("location.pathname") == Ok("/odoo/sales/7".into())).then_some(())
    })?;
    shell::close_tab(app, page.tab).map_err(text)
}

fn zooming(
    app: &AppHandle,
    instance: InstanceId,
    home: &str,
    same_instance: [&Page; 2],
    other: &Page,
) -> Outcome {
    // A larger page has room for fewer of its own pixels.
    let width = |page: &Page| {
        page.js("innerWidth")
            .map(|width| width.as_f64().unwrap_or(0.0))
    };
    let [in_back, active] = same_instance;
    let before = (width(active)?, width(in_back)?, width(other)?);
    let shows = |page: &Page, before: f64, zoom: f64| {
        let mut now = 0.0;
        wait("the zoom", || {
            now = width(page).ok()?;
            ((now - before / zoom).abs() <= 2.0).then_some(())
        })
        .map_err(|error| format!("{error} {zoom}: {before} became {now}"))
    };
    active.activate()?;
    menu_key(app, "+", false, "zoom-in")?;
    shows(active, before.0, 1.1)?;
    menu_key(app, "+", true, "zoom-in")?;
    shows(active, before.0, 1.25)?;
    menu_key(app, "=", false, "zoom-in")?;
    shows(active, before.0, 1.5)?;
    shows(in_back, before.1, 1.5)?;
    shows(other, before.2, 1.0)?;
    let new = Page::open(app, instance, &format!("{home}/zoomed"))?;
    shows(&new, before.0, 1.5)?;
    shell::close_tab(app, new.tab).map_err(text)?;
    active.activate()?;
    menu_key(app, "-", false, "zoom-out")?;
    shows(active, before.0, 1.25)?;
    menu_key(app, "0", false, "zoom-reset")?;
    shows(active, before.0, 1.0)
}

fn only_for_a_file(app: &AppHandle, page: &Page) -> Outcome {
    let shell = app.state::<Shell>();
    let all_saved = |count: usize| {
        wait("the files", || {
            let downloads = serde_json::to_value(shell.snapshot().downloads).ok()?;
            let downloads = downloads.as_array()?;
            let saved = downloads.iter().all(|one| one["status"] == "done");
            (saved && downloads.len() == count).then_some(())
        })
        .map_err(|error| format!("{error}; {:?}", shell.snapshot().downloads))
    };
    let before = shell.snapshot().tabs.len();
    all_saved(2)?;
    // WebKit does not write over a file, and here nobody picks another name.
    std::fs::remove_file(downloads().join("report.pdf")).map_err(text)?;
    page.js("window.open('/report.pdf?again'); 0")?;
    all_saved(3)?;
    wait("the tab to close", || {
        (shell.snapshot().tabs.len() == before).then_some(())
    })
}

/// Odoo saves the record being edited on `beforeunload`.
fn leaving(page: &Page) -> Outcome {
    let saves = |way: &str, leave: &dyn Fn() -> Outcome| {
        page.js("localStorage.removeItem('saved'); window.__old = true;
                 addEventListener('beforeunload', () => localStorage.setItem('saved', 'yes')); 0")?;
        leave()?;
        wait("the new page", || {
            (page.js("!window.__old && document.readyState === 'complete'") == Ok(true.into()))
                .then_some(())
        })?;
        page.js("localStorage.getItem('saved')")
            .and_then(|saved| same(saved, "yes".into()))
            .map_err(|error| format!("{way}: {error}"))
    };
    saves("our reload", &|| page.webview.reload().map_err(text))?;
    saves("a link", &|| {
        page.js("location.href = '/?left'; 0").map(|_| ())
    })?;

    // A page that could not save asks first, and here the answer is to stay.
    #[cfg(target_os = "macos")]
    {
        page.js("window.__old = true; window.__unsaved = true;
             addEventListener('beforeunload', (e) => { if (window.__unsaved) e.preventDefault(); });
             document.getElementById('input').focus();
             document.execCommand('insertText', false, 'x'); 0")?;
        page.webview.reload().map_err(text)?;
        thread::sleep(Duration::from_millis(700));
        same(page.js("window.__old ?? false")?, true.into())
            .map_err(|error| format!("it left without asking: {error}"))?;
        page.js("window.__unsaved = false; 0")?;
    }
    Ok(())
}

/// With the keys that a person uses. The engine keeps files such as the code of
/// Odoo, and the next pages use that copy.
fn reloading(app: &AppHandle, instance: InstanceId, home: &str) -> Outcome {
    let page = Page::open(app, instance, &format!("{home}/kept"))?;
    let reload = |key, shift, action| {
        page.js("window.__old = true; localStorage.removeItem('saved');
                 addEventListener('beforeunload', () => localStorage.setItem('saved', 'yes')); 0")?;
        menu_key(app, key, shift, action)?;
        wait("the new page", || {
            (page.js("!window.__old && document.readyState === 'complete'") == Ok(true.into()))
                .then_some(())
        })
        .map_err(|error| format!("{action}: {error}"))?;
        same(page.js("localStorage.getItem('saved')")?, "yes".into())
            .map_err(|error| format!("{action} did not let the page save: {error}"))
    };
    let in_another_tab = |name| {
        let other = Page::open(app, instance, &format!("{home}/kept?{name}"))?;
        let copy = other.js("copy")?;
        shell::close_tab(app, other.tab).map_err(text)?;
        page.activate().map(|()| copy)
    };
    reload("r", false, "reload")?;
    let before = page.js("copy")?;
    same(in_another_tab("before")?, before.clone())?;
    reload("R", true, "hard-reload")?;
    let after = page.js("copy")?;
    if after == before {
        return Err(format!("the page still has copy {before}"));
    }
    same(in_another_tab("after")?, after)?;
    shell::close_tab(app, page.tab).map_err(text)
}

fn awake(app: &AppHandle) -> Vec<TabId> {
    let tabs = app.state::<Shell>().snapshot().tabs;
    let awake = tabs.iter().filter(|tab| !tab.asleep);
    awake.map(|tab| tab.id).collect()
}

fn rest_now(app: &AppHandle) {
    tauri::async_runtime::block_on(shell::rest(app, Duration::ZERO));
}

fn sleeping(app: &AppHandle, page: &Page) -> Outcome {
    let shell = app.state::<Shell>();
    let before = shell.snapshot();
    let webviews = app.webviews().len();
    page.js(
        "{ const field = document.createElement('textarea'); field.className = 'o-mail-Composer-input';
           field.value = 'half a message'; document.body.append(field); 0 }",
    )?;
    rest_now(app);
    let left = awake(app);
    if !left.contains(&page.tab) {
        return Err("a tab with a half-written message went to sleep".into());
    }
    // The active one, the one with the message and one of the other instance.
    same(left.len(), 3)?;
    wait("the pages to close", || {
        (app.webviews().len() == webviews - (before.tabs.len() - 3)).then_some(())
    })?;

    page.js("document.querySelector('.o-mail-Composer-input').remove(); 0")?;
    rest_now(app);
    same(awake(app).contains(&page.tab), false)?;
    page.activate()?;
    let webview = shell::active_webview(app).ok_or("the tab did not wake")?;
    let woken = Page {
        app: app.clone(),
        tab: page.tab,
        webview,
    };
    woken.ready()?;
    woken
        .run("return (await fetch('/whoami')).text()")
        .and_then(|user| same(user, "user=alice".into()))
}

/// Between what a made-up page weighs and what it weighs with `BALLAST`.
#[cfg(target_os = "macos")]
const CEILING: u64 = 200 << 20;

/// Some 370 MB of what fills a page of Odoo: objects and texts that stay.
#[cfg(target_os = "macos")]
const BALLAST: &str = "window.ballast = Array.from({ length: 3e6 },
    (_, i) => ({ i, text: 'row ' + i + ' of a made-up list' })); 0";

#[cfg(target_os = "macos")]
fn weight(app: &AppHandle, tab: TabId) -> Outcome<u64> {
    let weight = tauri::async_runtime::block_on(shell::weight(app, tab));
    weight.ok_or_else(|| "nobody says how much the page takes".into())
}

/// How many bytes a page that is not of a tab takes.
#[cfg(target_os = "macos")]
fn footprint(webview: &Webview) -> Option<u64> {
    let (sender, receiver) = mpsc::channel();
    let weigh = move |platform| {
        let _ = sender.send(crate::macos::footprint(&platform));
    };
    webview.with_webview(weigh).ok()?;
    receiver.recv_timeout(PATIENCE).ok().flatten()
}

/// Makes a page heavy and returns what it weighs then.
#[cfg(target_os = "macos")]
fn load(app: &AppHandle, page: &Page) -> Outcome<u64> {
    page.js(BALLAST)?;
    wait("the page to be heavy", || {
        weight(app, page.tab).ok().filter(|now| *now >= CEILING)
    })
}

#[cfg(target_os = "macos")]
fn rest_heavy_now(app: &AppHandle) {
    // Whatever covers the window of the test, the page in sight stays.
    let (grace, away) = (Duration::ZERO, Duration::MAX);
    tauri::async_runtime::block_on(shell::rest_heavy(app, CEILING, grace, away));
}

/// Leaves the first page heavy. Each one has its own process, so the other stays light.
#[cfg(target_os = "macos")]
fn weighing(app: &AppHandle, heavy: &Page, light: &Page) -> Outcome {
    let before = weight(app, heavy.tab)?;
    load(app, heavy)?;
    let other = weight(app, light.tab)?;
    if before == 0 || before >= CEILING || other >= CEILING {
        return Err(format!("two small pages take {before} and {other} bytes"));
    }
    Ok(())
}

/// A heavy page in sight stays, and its tab offers to load it again. That gives
/// it a new process: the engine keeps the memory of a page that only reloads.
#[cfg(target_os = "macos")]
fn renewing(app: &AppHandle, tab: TabId) -> Outcome {
    let in_front = || {
        let webview = shell::active_webview(app).ok_or("the tab has no page")?;
        let app = app.clone();
        Ok::<_, String>(Page { app, tab, webview })
    };
    shell::activate_tab(app, tab).map_err(text)?;
    let page = in_front()?;
    page.ready()?;

    // One with a half-written message only reloads, which lets it save.
    page.js(
        "{ const field = document.createElement('textarea'); field.className = 'o-mail-Composer-input';
           field.value = 'half a message'; document.body.append(field); window.__old = true;
           localStorage.removeItem('saved');
           addEventListener('beforeunload', () => localStorage.setItem('saved', 'yes')); 0 }",
    )?;
    tauri::async_runtime::block_on(shell::renew(app, tab)).map_err(text)?;
    wait("the same page to load again", || {
        (page.js("!window.__old && document.readyState === 'complete'") == Ok(true.into()))
            .then_some(())
    })?;
    same(page.js("localStorage.getItem('saved')")?, "yes".into())?;

    let loaded = load(app, &page)?;
    rest_heavy_now(app);
    same(awake(app).contains(&tab), true)?;

    let interface = Page {
        app: app.clone(),
        tab,
        webview: app.get_webview(shell::UI).ok_or("no interface")?,
    };
    let mark = "document.querySelector('.tab[data-active] > .heavy')";
    let says = wait("the mark on the tab", || {
        let title = interface.js(&format!("{mark}?.title ?? null")).ok()?;
        title.as_str().map(str::to_owned)
    })?;
    if !says.contains(" GB ") {
        return Err(format!("the mark says {says:?}"));
    }
    picture(app, "heavy")?;
    interface.js(&format!("{mark}.click(); 0"))?;
    let renewed = wait("another page for the tab", || {
        in_front()
            .ok()
            .filter(|new| new.webview.label() != page.webview.label())
    })?;
    renewed.ready()?;
    let now = weight(app, tab)?;
    if now > loaded / 2 {
        return Err(format!("it took {loaded} bytes, and now {now}"));
    }
    wait("the mark to go", || {
        (interface.js(&format!("{mark} === null")) == Ok(true.into())).then_some(())
    })
}

/// Brings the app to the front and waits until it is there. Behind another app
/// it gets no keys, and its pages do not draw.
#[cfg(target_os = "macos")]
fn to_the_front(app: &AppHandle) -> Outcome {
    wait("the app to be in front", || {
        let (sender, receiver) = mpsc::channel();
        let check = move || {
            let front = crate::macos::is_in_front();
            if !front {
                crate::macos::come_to_front();
            }
            let _ = sender.send(front);
        };
        app.run_on_main_thread(check).ok()?;
        receiver.recv_timeout(PATIENCE).ok()?.then_some(())
    })
    .map_err(|_| NOT_IN_FRONT.into())
}

/// The page of a tab that has just come to the front, once it loads.
fn in_front(app: &AppHandle, tab: TabId) -> Outcome<Page> {
    shell::activate_tab(app, tab).map_err(text)?;
    let webview = shell::active_webview(app).ok_or("the tab has no page")?;
    let app = app.clone();
    let page = Page { app, tab, webview };
    page.ready()?;
    Ok(page)
}

/// The page that listens for an instance whose tabs all sleep, once it loads.
/// `tab` is any tab: a watcher has none.
fn watcher(app: &AppHandle, instance: InstanceId, tab: TabId) -> Outcome<Page> {
    let label = shell::watcher_label(instance);
    let webview = wait("the watcher", || app.get_webview(&label))?;
    let app = app.clone();
    let page = Page { app, tab, webview };
    page.ready()?;
    Ok(page)
}

fn has_watcher(app: &AppHandle, instance: InstanceId) -> bool {
    app.get_webview(&shell::watcher_label(instance)).is_some()
}

/// A tab that is the only one of its instance is asleep, and a page that nobody
/// sees listens in its place: the client of the instance, with its session.
fn watched(app: &AppHandle, tab: TabId, instance: InstanceId, front: &Page) -> Outcome {
    same(awake(app).contains(&tab), false)?;
    let watcher = watcher(app, instance, tab)?;
    same(watcher.js("location.pathname")?, "/web".into())?;
    let user = watcher.run("return (await fetch('/whoami')).text()")?;
    same(user, "user=carol".into())?;
    // Putting everything in place leaves it where it was.
    front.activate()?;
    let area = area_of(&watcher.webview)?;
    if area.x + area.width > 0.0 {
        return Err(format!("the watcher is in sight, at {area:?}"));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn resting_alone(app: &AppHandle, tab: TabId, instance: InstanceId, front: &Page) -> Outcome {
    let page = in_front(app, tab)?;
    load(app, &page)?;
    // In sight it stays, and so does a light one: see `sleeping`.
    rest_heavy_now(app);
    same(awake(app).contains(&tab), true)?;
    same(has_watcher(app, instance), false)?;
    front.activate()?;
    rest_heavy_now(app);
    watched(app, tab, instance, front)?;
    // The tab wakes, and nobody else has to listen.
    in_front(app, tab)?;
    wait("the watcher to go", || {
        (!has_watcher(app, instance)).then_some(())
    })
}

/// Puts the heavy pages to sleep as the app does once nobody has seen the window
/// for some minutes, which for the test is at once.
#[cfg(target_os = "macos")]
fn rest_unseen(app: &AppHandle) {
    let now = Duration::ZERO;
    tauri::async_runtime::block_on(shell::rest_heavy(app, CEILING, now, now));
}

/// Nobody looks at the page in front either while the app is hidden, its window is
/// minimized or covered, or the screen is locked. This leaves the app hidden.
#[cfg(target_os = "macos")]
fn resting_unseen(app: &AppHandle, tab: TabId, instance: InstanceId) -> Outcome {
    let shell = app.state::<Shell>();
    let window = app.get_window(shell::WINDOW).ok_or("no window")?;
    let is_awake = || awake(app).contains(&tab);
    let page = in_front(app, tab)?;
    load(app, &page)?;
    // The same request that the close button makes, which hides the app.
    window.close().map_err(text)?;
    wait("the window to be out of sight", || shell.unseen().map(drop))?;
    let since = Instant::now();
    rest_unseen(app);
    same((is_awake(), shell.snapshot().active), (false, Some(tab)))?;
    wait("a watcher in its place", || {
        has_watcher(app, instance).then_some(())
    })?;

    // The system uncovers a hidden app to hand it a link for the browser, and the
    // app hides again. Nobody saw the window then, and the tab sleeps on. The test
    // says what the system says of the window, which shows nothing under a locked
    // screen: `seeing` checks that the system says it.
    shell::come_forward(app).map_err(text)?;
    wait("the app to come back", || {
        (hidden(app) == Some(false)).then_some(())
    })?;
    let link = "https://elsewhere.test/while-hidden";
    shell::set_seen(app, true);
    shell::follow_link(app, &link.parse().map_err(text)?).map_err(text)?;
    shell::set_seen(app, false);
    wait("the app to hide again", || {
        (hidden(app) == Some(true)).then_some(())
    })?;
    thread::sleep(Duration::from_millis(1500));
    same(is_awake(), false)?;
    let (hidden_for, unseen) = (since.elapsed(), shell.unseen());
    if unseen < Some(hidden_for) {
        return Err(format!(
            "out of sight for {unseen:?}, after {hidden_for:?} hidden"
        ));
    }
    Ok(())
}

/// The person comes back to a window whose tab in front went to sleep, and its
/// page loads without a click.
#[cfg(target_os = "macos")]
fn waking_seen(app: &AppHandle, tab: TabId, instance: InstanceId) -> Outcome {
    shell::come_forward(app).map_err(text)?;
    // As in `resting_unseen`, the test says it too.
    shell::set_seen(app, true);
    let woken = wait("the tab to wake by itself", || {
        let page = awake(app)
            .contains(&tab)
            .then(|| shell::active_webview(app));
        page.flatten().map(drop)
    });
    // Whatever happened, the checks that follow need its page.
    let page = in_front(app, tab)?;
    woken?;
    wait("the watcher to go", || {
        (!has_watcher(app, instance)).then_some(())
    })?;
    // Another page, which has piled up nothing yet.
    same(page.js("typeof window.ballast")?, "undefined".into())
}

/// Only the system knows whether anybody can see the window, and nobody can while
/// the app is hidden. While somebody can, the page in front stays however heavy.
#[cfg(target_os = "macos")]
fn seeing(app: &AppHandle, tab: TabId) -> Outcome {
    let shell = app.state::<Shell>();
    let window = app.get_window(shell::WINDOW).ok_or("no window")?;
    let in_sight = || {
        to_the_front(app)?;
        wait("the window to be in sight", || {
            shell.unseen().is_none().then_some(())
        })
    };
    let page = in_front(app, tab)?;
    in_sight()?;
    load(app, &page)?;
    rest_unseen(app);
    same(awake(app).contains(&tab), true)?;
    // The same request that the close button makes, which hides the app.
    window.close().map_err(text)?;
    wait("the window to be out of sight", || shell.unseen().map(drop))?;
    shell::come_forward(app).map_err(text)?;
    in_sight()
}

/// What the pages of the tabs and of the watchers take together.
#[cfg(target_os = "macos")]
fn taken(app: &AppHandle) -> u64 {
    let tabs = awake(app).into_iter();
    let tabs = tabs.filter_map(|tab| weight(app, tab).ok());
    let instances = app.state::<Shell>().snapshot().instances;
    let watchers = instances.iter().filter_map(|one| {
        let watcher = app.get_webview(&shell::watcher_label(one.id))?;
        footprint(&watcher)
    });
    tabs.chain(watchers).sum()
}

/// Several pages of a middle size take more than a heavy one. The two that come
/// in are loaded, and are the ones that nobody has looked at for longest.
#[cfg(target_os = "macos")]
fn fitting(app: &AppHandle, [old, new]: [&Page; 2], front: &Page) -> Outcome {
    // At once, for the test. Whatever covers its window, the page in sight stays.
    let fit = |budget| {
        let (grace, away) = (Duration::ZERO, Duration::MAX);
        tauri::async_runtime::block_on(shell::rest_to_fit(app, budget, grace, away));
    };
    let stay = || {
        let left = awake(app);
        [old.tab, new.tab, front.tab].map(|tab| left.contains(&tab))
    };
    load(app, old)?;
    load(app, new)?;
    // The pages of the other checks were looked at after these two.
    for tab in awake(app) {
        if tab != old.tab && tab != new.tab {
            shell::activate_tab(app, tab).map_err(text)?;
        }
    }
    front.activate()?;

    // Room for all but half of the oldest: it goes, and then the rest fits.
    fit(taken(app).saturating_sub(weight(app, old.tab)? / 2));
    same(stay(), [false, true, true])?;
    // With room for nothing, as when the system runs short of memory, everything
    // out of sight goes. The watchers and the page in sight stay.
    fit(0);
    same(stay(), [false, false, true])
}

fn resting_when_asked(app: &AppHandle, tab: TabId, instance: InstanceId, front: &Page) -> Outcome {
    use crate::tab_menu::{Entry, run};
    same(awake(app).contains(&tab), true)?;
    same(has_watcher(app, instance), false)?;
    tauri::async_runtime::block_on(run(app, Entry::Sleep, tab)).map_err(text)?;
    watched(app, tab, instance, front)
}

fn counting_for_the_watcher(app: &AppHandle, tab: TabId, instance: InstanceId) -> Outcome {
    let shell = app.state::<Shell>();
    watcher(app, instance, tab)?.js("document.title = '(4) Inbox'; 0")?;
    wait("the number on the icon", || {
        (shell.badge() == 4).then_some(())
    })?;
    let unread = shell.snapshot().unread;
    same(unread.into_iter().collect::<Vec<_>>(), vec![(instance, 4)])
}

/// Nobody looks at a watcher, so it has nothing to lose with another page.
#[cfg(target_os = "macos")]
fn renewing_the_watcher(app: &AppHandle, tab: TabId, instance: InstanceId) -> Outcome {
    let shell = app.state::<Shell>();
    // Only what it weighs counts here.
    let tend = || tend(app, CEILING, Duration::MAX);
    let old = watcher(app, instance, tab)?;
    old.js("window.__old = true; 0")?;
    tend();
    same(
        watcher(app, instance, tab)?.js("window.__old")?,
        true.into(),
    )?;
    old.js(BALLAST)?;
    wait("another page for the watcher", || {
        tend();
        let new = watcher(app, instance, tab).ok()?;
        (new.js("window.__old") == Ok(Value::Null)).then_some(())
    })?;
    // What the old page counted went with it.
    wait("the number to go away", || {
        (shell.badge() == 0).then_some(())
    })
}

/// Looks after the watchers as the app does every minute: one of `ceiling` bytes
/// or more gets another page, and so does one that has had `settle` to load and
/// shows no page of Odoo.
fn tend(app: &AppHandle, ceiling: u64, settle: Duration) {
    tauri::async_runtime::block_on(shell::tend_watchers(app, ceiling, settle));
}

/// The server or the network can fail a watcher, and nobody is there to load it
/// again as with a tab.
fn reviving_the_watcher(app: &AppHandle, tab: TabId, instance: InstanceId) -> Outcome {
    let tend = || tend(app, u64::MAX, Duration::ZERO);
    let old = watcher(app, instance, tab)?;
    old.js("window.__old = true; 0")?;
    // A page of Odoo stays, however long it has been there.
    tend();
    same(
        watcher(app, instance, tab)?.js("window.__old")?,
        true.into(),
    )?;
    // What a proxy answers while the server is down.
    old.js("location.replace('/down'); 0")?;
    wait("the answer of the proxy", || {
        (old.js("location.pathname") == Ok("/down".into())).then_some(())
    })?;
    tend();
    wait("another page for the watcher", || {
        let new = watcher(app, instance, tab).ok()?;
        (new.js("location.pathname") == Ok("/web".into())).then_some(())
    })
}

/// Nobody sees a watcher: it goes nowhere else and opens nothing, here or in the
/// browser.
fn confining_the_watcher(
    app: &AppHandle,
    tab: TabId,
    instance: InstanceId,
    (home, outside): (&str, &str),
    external: &Events,
) -> Outcome {
    let shell = app.state::<Shell>();
    let watcher = watcher(app, instance, tab)?;
    let tabs = shell.snapshot().tabs.len();
    watcher.js(&format!(
        "window.__old = true;
         try {{ window.open('/opened'); window.open('{outside}/opened'); }} catch {{}}
         location.href = '{outside}/left'; 0"
    ))?;
    thread::sleep(Duration::from_millis(700));
    same(
        watcher.js("window.__old === true && location.origin")?,
        home.into(),
    )?;
    same(shell.snapshot().tabs.len(), tabs)?;
    let opened = ["/opened", "/left"].map(|path| external.find("", path));
    same(opened, [None, None])
}

fn hearing_the_watcher(
    app: &AppHandle,
    tab: TabId,
    instance: InstanceId,
    notified: &Events,
) -> Outcome {
    let watcher = watcher(app, instance, tab)?;
    watcher.js("new Notification('New message', { body: 'for carol' }); 0")?;
    let heard = wait("the notification", || notified.find("body", "for carol"))?;
    let of = serde_json::to_value(instance).map_err(text)?;
    same((&heard["tab"], &heard["instance"]), (&Value::Null, &of))?;
    watcher
        .js("for (let i = 0; i < 50; i++) new Notification('x', { body: 'more for carol' }); 0")?;
    thread::sleep(Duration::from_millis(700));
    let all = notified.all();
    let shown = all.iter().filter(|n| n["body"] == "more for carol");
    match shown.count() {
        1..=6 => Ok(()),
        shown => Err(format!("{shown} were shown")),
    }
}

fn answering_the_watcher(app: &AppHandle, tab: TabId, instance: InstanceId) -> Outcome {
    let shell = app.state::<Shell>();
    watcher(app, instance, tab)?.js("document.title = '(2) Inbox'; 0")?;
    wait("the number on the icon", || {
        (shell.badge() == 2).then_some(())
    })?;
    let sent = shell.last_notice().ok_or("no notification")?;
    shell::answer_notification(app, sent).map_err(text)?;
    same(shell.snapshot().active, Some(tab))?;
    same(awake(app).contains(&tab), true)?;
    wait("the watcher to go", || {
        (!has_watcher(app, instance)).then_some(())
    })?;
    // And what it counted with it: the tab says its own number now.
    wait("the number to go away", || {
        (shell.badge() == 0).then_some(())
    })?;
    in_front(app, tab).map(|_| ())
}

fn removing_the_watched(app: &AppHandle, tab: TabId, instance: InstanceId) -> Outcome {
    use crate::tab_menu::{Entry, run};
    tauri::async_runtime::block_on(run(app, Entry::Sleep, tab)).map_err(text)?;
    watcher(app, instance, tab)?;
    removing(app, instance)?;
    same(has_watcher(app, instance), false)
}

fn restoring(app: &AppHandle) -> Outcome {
    let shell = app.state::<Shell>();
    let saved = shell.session();
    let open: Vec<TabId> = shell.snapshot().tabs.iter().map(|tab| tab.id).collect();
    shell::close_tabs(app, &open).map_err(text)?;
    same(shell.snapshot().tabs.len(), 0)?;
    shell::restore(app, saved.clone()).map_err(text)?;
    same(shell.session(), saved)?;
    // The active one and one that receives the messages of the other instance.
    same(awake(app).len(), 2)?;
    let webview = shell::active_webview(app).ok_or("no page")?;
    let tab = shell.snapshot().active.ok_or("no tab")?;
    let app = app.clone();
    Page { app, tab, webview }.ready()
}

/// Whether the app is hidden, as after Cmd+H.
#[cfg(target_os = "macos")]
fn hidden(app: &AppHandle) -> Option<bool> {
    let (sender, receiver) = mpsc::channel();
    let check = move || {
        let _ = sender.send(crate::macos::is_hidden());
    };
    app.run_on_main_thread(check).ok()?;
    receiver.recv_timeout(PATIENCE).ok()
}

/// Without this the close button ends the app, and its messages stop arriving.
#[cfg(target_os = "macos")]
fn closing_the_window(app: &AppHandle, page: &Page) -> Outcome {
    let shell = app.state::<Shell>();
    let window = app.get_window(shell::WINDOW).ok_or("no window")?;
    let hidden = || hidden(app);
    let before = shell.session();
    page.js("window.__kept = 'kept'; 0")?;
    for _ in 0..3 {
        // The same request that the close button makes.
        window.close().map_err(text)?;
        wait("the app to hide", || (hidden() == Some(true)).then_some(()))?;
        same(page.js("window.__kept")?, "kept".into())?;
        shell::come_forward(app).map_err(text)?;
        wait("the app to come back", || {
            (hidden() == Some(false)).then_some(())
        })?;
    }
    same(page.js("window.__kept")?, "kept".into())?;
    same(shell.session(), before)
}

fn copying(app: &AppHandle, page: &Page, home: &str) -> Outcome {
    use crate::tab_menu::{Entry, run, with_clipboard};
    let read = || with_clipboard(app, arboard::Clipboard::get_text).ok();
    let before = read();
    // As Odoo does: the address changes and no page loads.
    page.js("history.pushState(null, '', '/odoo/sales/7?debug=1#x'); 0")?;
    let copied = |tab: TabId, expected: &str| {
        tauri::async_runtime::block_on(run(app, Entry::CopyUrl, tab)).map_err(text)?;
        wait("the address in the clipboard", || {
            (read().as_deref() == Some(expected)).then_some(())
        })
        .map_err(|error| format!("{error} {expected}, got {:?}", read()))
    };
    let shown = copied(page.tab, &format!("{home}/odoo/sales/7?debug=1#x"));

    // A tab without a page gives the address it would load.
    let tabs = app.state::<Shell>().snapshot().tabs;
    let asleep = tabs.iter().find(|tab| tab.asleep).ok_or("none asleep")?;
    let kept = copied(asleep.id, asleep.url.as_str());
    if let Some(before) = before {
        let _ = with_clipboard(app, |clipboard| clipboard.set_text(before));
    }
    shown.and(kept)
}

/// Here there are always two instances or more. One alone is in `crates/core`.
fn choosing(app: &AppHandle) -> Outcome {
    let shell = app.state::<Shell>();
    let before = shell.snapshot().tabs.len();
    shell::new_tab(app).map_err(text)?;
    let snapshot = shell.snapshot();
    shell::show(app, View::Page).map_err(text)?;
    same(snapshot.tabs.len(), before)?;
    same(snapshot.view, View::Instances)
}

fn links(app: &AppHandle, home: &str) -> Outcome {
    let shell = app.state::<Shell>();
    let before = shell.snapshot().tabs.len();
    let follow = |page: &str| {
        let mut link = url::Url::parse("ohdoo://open").map_err(text)?;
        link.query_pairs_mut().append_pair("url", page);
        shell::follow_link(app, &link).map_err(text)
    };
    let linked = format!("{home}/linked");
    follow(&linked)?;
    same(shell.snapshot().tabs.len(), before + 1)?;
    // The same page again goes to its tab, and a foreign one opens nothing.
    follow(&linked)?;
    follow("https://elsewhere.test/")?;
    same(shell.snapshot().tabs.len(), before + 1)?;
    same(shell.snapshot().view, View::Instances)
}

fn tab_options(app: &AppHandle, instance: InstanceId, home: &str) -> Outcome {
    use crate::tab_menu::{Entry, run};
    let shell = app.state::<Shell>();
    let choose = |entry: Entry, tab: TabId| {
        tauri::async_runtime::block_on(run(app, entry, tab)).map_err(text)
    };
    let order = || -> Vec<TabId> { shell.snapshot().tabs.iter().map(|tab| tab.id).collect() };

    let pinned = Page::open(app, instance, &format!("{home}/pinned"))?;
    choose(Entry::Pin, pinned.tab)?;
    same(order().first(), Some(&pinned.tab))?;

    let source = Page::open(app, instance, &format!("{home}/draft"))?;
    choose(Entry::Duplicate, source.tab)?;
    let now = shell.snapshot();
    let at = |id: Option<TabId>| now.tabs.iter().position(|tab| Some(tab.id) == id);
    same(at(now.active), at(Some(source.tab)).map(|at| at + 1))?;
    same(
        shell::address(app, now.active.ok_or("no copy")?),
        Some(format!("{home}/draft").parse().map_err(text)?),
    )?;
    // A page that is still loading counts as busy, and closing the others spares it.
    let copy = Page {
        app: app.clone(),
        tab: now.active.ok_or("no copy")?,
        webview: shell::active_webview(app).ok_or("the copy has no webview")?,
    };
    copy.ready()?;

    source.js(
        "{ const field = document.createElement('textarea'); field.className = 'o-mail-Composer-input';
           field.value = 'half a message'; document.body.append(field); 0 }",
    )?;
    let last = Page::open(app, instance, &format!("{home}/last"))?;
    choose(Entry::CloseOthers, last.tab)?;
    // The copy had nothing to lose.
    let mut left = order();
    left.sort_by_key(|id| {
        [pinned.tab, source.tab, last.tab]
            .iter()
            .position(|one| one == id)
    });
    same(left, vec![pinned.tab, source.tab, last.tab])?;
    same(shell.snapshot().active, Some(last.tab))?;

    choose(Entry::Sleep, source.tab)?;
    same(awake(app).contains(&source.tab), true)?;
    same(
        source.js("document.querySelector('.o-mail-Composer-input').value")?,
        "half a message".into(),
    )?;
    source.js("document.querySelector('.o-mail-Composer-input').remove(); 0")?;
    choose(Entry::Sleep, source.tab)?;
    same(awake(app).contains(&source.tab), false)?;

    // The active one leaves its place to the one that is awake.
    choose(Entry::Sleep, last.tab)?;
    same(shell.snapshot().active, Some(pinned.tab))?;
    same(awake(app), vec![pinned.tab])?;
    // Putting the others to sleep spares the pinned one.
    choose(Entry::SleepOthers, last.tab)?;
    same(awake(app).contains(&pinned.tab), true)?;

    choose(Entry::Close, pinned.tab)?;
    choose(Entry::Reopen, last.tab)?;
    let now = shell.snapshot();
    let back = now.tabs.first().ok_or("no tabs")?;
    same((back.pinned, back.url.path()), (true, "/pinned"))
}

/// What the system sends when the app is the default browser.
fn web_links(app: &AppHandle, home: &str, external: &Events) -> Outcome {
    let shell = app.state::<Shell>();
    let follow = |link: &str| {
        let link = link.parse().map_err(text)?;
        shell::follow_link(app, &link).map_err(text)
    };
    let before = shell.snapshot().tabs.len();
    follow(&format!("{home}/from-the-chat"))?;
    let now = shell.snapshot();
    same(now.tabs.len(), before + 1)?;
    same(now.view, View::Page)?;
    let active = now.tabs.iter().find(|tab| Some(tab.id) == now.active);
    same(active.map(|tab| tab.url.path()), Some("/from-the-chat"))?;

    let with_password = home.replace("://", "://me:secret@");
    for link in ["https://elsewhere.test/web-link", &with_password] {
        follow(link)?;
        wait("the browser", || external.find("", link))?;
    }
    let after = shell.snapshot();
    same((after.tabs.len(), after.active), (before + 1, now.active))
}

fn notification_click(app: &AppHandle, page: &Page, other: &Page) -> Outcome {
    let shell = app.state::<Shell>();
    let instance = shell
        .snapshot()
        .tabs
        .iter()
        .find(|tab| tab.id == page.tab)
        .map(|tab| tab.instance);
    let sent = shell::note(app, Some(page.tab), instance.ok_or("no tab")?);
    other.activate()?;
    shell::answer_notification(app, sent).map_err(text)?;
    same(shell.snapshot().active, Some(page.tab))?;
    // The number of unread messages comes from the title.
    page.js("document.title = '(4) Inbox'; 0")?;
    wait("the number on the icon", || {
        (shell.badge() == 4).then_some(())
    })?;
    let unread = shell.snapshot().unread;
    same(
        unread.into_iter().collect::<Vec<_>>(),
        vec![(instance.ok_or("no tab")?, 4)],
    )?;
    page.js("document.title = 'Inbox'; 0")?;
    wait("the number to go away", || {
        (shell.badge() == 0).then_some(())
    })
}

#[cfg(target_os = "macos")]
fn typing(page: &Page) -> Outcome {
    use crate::macos::Key;
    for field in ["input", "textarea", "editable"] {
        page.js(&format!("document.getElementById('{field}').focus(); 0"))?;
        // The edges matter: there the field does not use the arrow itself.
        page.press(&[
            Key::LEFT,
            Key::A,
            Key::RIGHT,
            Key::RIGHT,
            Key::DOWN,
            Key::B,
            Key::LEFT,
            Key::LEFT,
            Key::LEFT,
            Key::UP,
            Key::A,
            Key::RIGHT,
            Key::RIGHT,
            Key::RIGHT,
            Key::RIGHT,
        ])?;
        thread::sleep(Duration::from_millis(200));
        let value = page.js(&format!(
            "{{ const f = document.getElementById('{field}'); f.value ?? f.textContent }}"
        ))?;
        same(value, "aab".into()).map_err(|error| format!("{field}: {error}"))?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn command_keys(page: &Page) -> Outcome {
    use crate::macos::Key;
    let shell = page.app.state::<Shell>();
    let hidden = || shell.snapshot().preferences.tabs_hidden;
    let before = hidden();
    page.js("window.__keys = []; addEventListener('keydown', (e) => {
             if (e.metaKey) window.__keys.push((e.shiftKey ? 'Shift+' : '') + e.key.toLowerCase());
         }); 0")?;
    page.press(&[Key::COMMAND_K, Key::COMMAND_S])?;
    thread::sleep(Duration::from_millis(300));
    same(page.js("window.__keys.join()")?, "k,s".into())?;
    same((hidden(), shell.snapshot().view), (before, View::Page))?;
    // With Shift it is ours, and the page does not see it.
    page.press(&[Key::COMMAND_SHIFT_S])?;
    wait("the tabs to change", || (hidden() != before).then_some(()))?;
    page.press(&[Key::COMMAND_SHIFT_S])?;
    wait("the tabs to change back", || {
        (hidden() == before).then_some(())
    })?;
    page.press(&[Key::COMMAND_SHIFT_K])?;
    wait("the finder", || {
        (shell.snapshot().view == View::Finder).then_some(())
    })?;
    page.activate()?;
    same(page.js("window.__keys.join()")?, "k,s".into())
}

/// Presses Ctrl+Shift+K on an Odoo page, and again on our own interface with
/// Ctrl+J, then checks that a page cannot press keys by itself.
#[cfg(not(target_os = "macos"))]
fn shortcuts(app: &AppHandle, page: &Page) -> Outcome {
    let shell = app.state::<Shell>();
    page.js("for (const target of [window, document.body])
             target.dispatchEvent(new KeyboardEvent('keydown',
                 { code: 'KeyK', key: 'K', ctrlKey: true, shiftKey: true, bubbles: true })); 0")?;
    thread::sleep(Duration::from_millis(300));
    same(shell.snapshot().view, View::Page)?;
    let view = || shell.snapshot().view;
    page.press_until("the finder", "ctrl+shift+k", "^+k", || {
        view() == View::Finder
    })?;
    let interface = Page {
        app: app.clone(),
        tab: page.tab,
        webview: app.get_webview(shell::UI).ok_or("no interface")?,
    };
    interface.press_until("the downloads", "ctrl+j", "^j", || {
        view() == View::Downloads
    })
}

fn blank_link(app: &AppHandle, page: &Page) -> Outcome {
    // Engines ignore the click unless a person made it, hence the key.
    page.js(
        "window.__seen = []; document.getElementById('blank').focus();
         for (const type of ['keydown', 'click'])
             addEventListener(type, (e) => window.__seen.push(`${type} ${e.key ?? ''}`), true); 0",
    )?;
    #[cfg(target_os = "macos")]
    page.press(&[crate::macos::Key::ENTER])?;
    let opened = || {
        let tabs = app.state::<Shell>().snapshot().tabs;
        tabs.iter().any(|t| t.url.path() == "/blank")
    };
    #[cfg(not(target_os = "macos"))]
    page.press_until("the tab", "Return", "{ENTER}", opened)?;
    wait("the tab", || opened().then_some(())).map_err(|error| {
        // Tells a key that never arrived from a link that did nothing.
        let seen = page.js("JSON.stringify([document.hasFocus(), window.__seen])");
        format!("{error}; focus and events: {seen:?}")
    })
}

/// Clicks with the real mouse at a point of the screen.
#[cfg(not(target_os = "macos"))]
fn click(x: i32, y: i32) -> Outcome {
    #[cfg(target_os = "linux")]
    let (program, arguments) = (
        "xdotool",
        ["mousemove", &x.to_string(), &y.to_string(), "click", "1"].map(String::from),
    );
    #[cfg(windows)]
    let (program, arguments) = (
        "powershell",
        [
            "-Command".to_owned(),
            format!(
                "$s = New-Object -ComObject WScript.Shell; $null = $s.AppActivate({});
                 Add-Type -Name Mouse -Namespace Test -MemberDefinition '
                     [DllImport(\"user32.dll\")] public static extern bool SetCursorPos(int x, int y);
                     [DllImport(\"user32.dll\")] public static extern void mouse_event(int what, int x, int y, int data, int extra);';
                 $null = [Test.Mouse]::SetCursorPos({x}, {y}); Start-Sleep -Milliseconds 100;
                 [Test.Mouse]::mouse_event(2, 0, 0, 0, 0); [Test.Mouse]::mouse_event(4, 0, 0, 0, 0)",
                std::process::id()
            ),
        ],
    );
    let status = std::process::Command::new(program)
        .args(arguments)
        .status()
        .map_err(|error| format!("{program}: {error}"))?;
    same(status.success(), true)
}

/// Types on the real keyboard queue: whatever window is in front receives it.
#[cfg(not(target_os = "macos"))]
fn press_keys(_linux: &str, _windows: &str) -> Outcome {
    thread::sleep(Duration::from_millis(500));
    #[cfg(target_os = "linux")]
    let command = ("xdotool", ["key", _linux]);
    // Windows does not let a program take the front by itself.
    #[cfg(windows)]
    let script = format!(
        "$s = New-Object -ComObject WScript.Shell; $s.AppActivate({}); Start-Sleep -Milliseconds 500; $s.SendKeys('{}')",
        std::process::id(),
        _windows
    );
    #[cfg(windows)]
    let command = ("powershell", ["-Command", script.as_str()]);
    let status = std::process::Command::new(command.0)
        .args(command.1)
        .status()
        .map_err(|error| format!("{}: {error}", command.0))?;
    same(status.success(), true)
}

/// Short titles must not make the tabs narrow, and when there is no room for all
/// of them the active one has to be in sight.
fn readable_tabs(app: &AppHandle, page: &Page) -> Outcome {
    const READABLE: f64 = 120.0;
    let interface = Page {
        app: app.clone(),
        tab: page.tab,
        webview: app.get_webview(shell::UI).ok_or("no interface")?,
    };
    let measure = || {
        interface.js("{ const box = (one) => one.getBoundingClientRect();
            const strip = box(document.querySelector('#tabs'));
            const active = box(document.querySelector('.tab[data-active]'));
            const widths = [...document.querySelectorAll('.tab')].map((tab) => box(tab).width);
            ({ narrowest: Math.min(...widths),
               inSight: active.left >= strip.left - 1 && active.right <= strip.right + 1 }) }")
    };
    let mut seen = Value::Null;
    wait("the tabs to be readable", || {
        seen = measure().ok()?;
        (seen["narrowest"].as_f64()? >= READABLE && seen["inSight"] == true).then_some(())
    })
    .map_err(|error| format!("{error}; {seen}"))
}

/// Saves what the window shows when `SELFTEST_PICTURES` names a folder.
fn picture(_app: &AppHandle, _name: &str) -> Outcome {
    #[cfg(target_os = "macos")]
    if let Some(folder) = std::env::var_os("SELFTEST_PICTURES") {
        let file = PathBuf::from(folder).join(format!("{_name}.png"));
        let (sender, receiver) = mpsc::channel();
        thread::sleep(Duration::from_millis(600));
        let take = move || {
            let _ = sender.send(crate::macos::picture(&file));
        };
        _app.run_on_main_thread(take).map_err(text)?;
        receiver.recv_timeout(PATIENCE).map_err(text)?;
    }
    Ok(())
}

/// Compares where the webviews are with what `layout.rs` says, and saves a
/// picture of each arrangement when `SELFTEST_PICTURES` names a folder.
fn arrangements(app: &AppHandle, page: &Page) -> Outcome {
    use client_core::{Preferences, TabsSide};

    let before = app.state::<Shell>().snapshot().preferences;
    let window = app.get_window(shell::WINDOW).ok_or("no window")?;
    let ui = app.get_webview(shell::UI).ok_or("no interface")?;
    let mut outcome = Ok(());
    for (name, side, hidden, revealed, home) in [
        ("top", TabsSide::Top, false, false, false),
        ("left", TabsSide::Left, false, false, false),
        ("left-hidden", TabsSide::Left, true, false, false),
        ("left-revealed", TabsSide::Left, true, true, false),
        ("top-hidden", TabsSide::Top, true, false, false),
        ("top-revealed", TabsSide::Top, true, true, false),
        ("home-top", TabsSide::Top, false, false, true),
        ("home-left", TabsSide::Left, false, false, true),
    ] {
        let preferences = Preferences {
            tabs_side: side,
            tabs_hidden: hidden,
        };
        shell::show(app, if home { View::Instances } else { View::Page }).map_err(text)?;
        shell::set_preferences(app, preferences, revealed).map_err(text)?;
        thread::sleep(Duration::from_millis(400));
        picture(app, name)?;

        let (ui_area, page_area) =
            shell::areas(&window, &app.state::<Shell>().snapshot()).map_err(text)?;
        let mut expected = vec![(&ui, ui_area)];
        if !home {
            expected.push((&page.webview, page_area));
        }
        let scale = window.scale_factor().map_err(text)?;
        for (webview, area) in expected {
            let bounds = webview.bounds().map_err(text)?;
            let position = bounds.position.to_logical::<f64>(scale);
            let size = bounds.size.to_logical::<f64>(scale);
            let off = [
                position.x - area.x,
                position.y - area.y,
                size.width - area.width,
                size.height - area.height,
            ];
            if off.iter().any(|distance| distance.abs() > 1.0) {
                outcome = Err(format!("{name}, {}: off by {off:?}", webview.label()));
            }
            #[cfg(target_os = "macos")]
            {
                let (sender, receiver) = mpsc::channel();
                webview
                    .with_webview(move |platform| {
                        let _ = sender.send(crate::macos::covered_top(&platform));
                    })
                    .map_err(text)?;
                let covered = receiver.recv_timeout(PATIENCE).map_err(text)?;
                if covered != 0.0 {
                    outcome = Err(format!(
                        "{name}, {}: the title bar covers {covered}px",
                        webview.label()
                    ));
                }
            }
        }
    }
    shell::set_preferences(app, before, false).map_err(text)?;
    page.activate()?;
    outcome
}
