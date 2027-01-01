//! Checks against a disposable Odoo. See `dev/compose.yaml`.

use std::{thread, time::Duration};

use client_core::{DeveloperMode, InstanceId, TabId};
use serde_json::Value;
use tauri::{AppHandle, Manager};

use super::{Events, Outcome, Page, Report, downloaded, instance, same, text, wait, watcher};
use crate::{
    shell::{self, Shell},
    tab_menu::{Entry, run as choose},
};

const SERVICES: &str = "const services = odoo.__WOWL_DEBUG__.root.env.services;";

fn sign_in(app: &AppHandle, home: &str, database: &str, user: &str) -> Outcome<(InstanceId, Page)> {
    let id = instance(app, user, home)?;
    let page = Page::open(app, id, &format!("{home}/web/login"))?;
    page.run(&format!(
        "const answer = await fetch('/web/session/authenticate', {{
            method: 'POST', headers: {{ 'Content-Type': 'application/json' }},
            body: JSON.stringify({{ jsonrpc: '2.0', params: {{ db: '{database}', login: '{user}', password: '{user}' }} }}),
         }});
         const {{ error }} = await answer.json();
         if (error) throw new Error(error.data.message);"
    ))?;
    page.js("location.href = '/odoo'; 0")?;
    started(&page)?;
    Ok((id, page))
}

fn started(page: &Page) -> Outcome {
    wait("Odoo to start", || {
        let ready = "Boolean(document.querySelector('.o_main_navbar') && odoo.__WOWL_DEBUG__?.root?.env?.services?.action)";
        (page.js(ready) == Ok(true.into())).then_some(())
    })
}

pub fn run(app: &AppHandle, report: &mut Report, target: &str) -> Outcome {
    let (home, database) = target.split_once(',').ok_or("use address,database")?;
    let notified = Events::of(app, "notified");

    let (admin_id, admin) = sign_in(app, home, database, "admin")?;
    let (demo_id, demo) = sign_in(app, home, database, "demo")?;
    let version = admin.js("odoo.info?.server_version ?? ''")?;
    println!("      Odoo {version} on {home}");

    report.add("two people are signed in to one server at once", {
        let who = |page: &Page| {
            page.run(
                "const answer = await fetch('/web/session/get_session_info', {
                    method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}',
                 });
                 return (await answer.json()).result.username",
            )
        };
        who(&admin)
            .and_then(|user| same(user, "admin".into()))
            .and(who(&demo).and_then(|user| same(user, "demo".into())))
    });

    report.add("a new contact is written and saved", {
        let form = Page::open(app, admin_id, &format!("{home}/odoo/contacts/new"))?;
        started(&form)?;
        form.run(
            "const find = async (selector) => {
                for (let i = 0; i < 100; i++) {
                    const found = document.querySelector(selector);
                    if (found) return found;
                    await new Promise((r) => setTimeout(r, 100));
                }
                throw new Error('missing ' + selector);
             };
             const name = await find('.o_form_view .o_field_widget[name=name] :is(input, textarea)');
             name.focus();
             document.execCommand('insertText', false, 'Señal de prueba ñ');
             (await find('.o_form_button_save')).click();",
        )
        .and_then(|_| {
            wait("the contact on the server", || {
                let found = form.run(&format!("{SERVICES} return services.orm.searchCount('res.partner', [['name', '=', 'Señal de prueba ñ']])"));
                found.ok()?.as_u64().filter(|count| *count > 0)
            })
        })
        .map(|_| ())
    });

    report.add("an order is the same for two people of one database", {
        one_order(app, admin_id, demo_id, &admin)
    });

    #[cfg(unix)]
    report.add("an AI agent uses every tool", {
        super::agents::tools(app, admin_id, demo_id)
    });

    report.add("the developer mode keeps what was being written", {
        developer_mode(app, admin_id, home, &admin)
    });

    report.add("an order is downloaded as PDF", {
        admin.activate()?;
        admin.run(&format!(
            "{SERVICES}
             const [order] = await services.orm.searchRead('sale.order', [], ['name'], {{ limit: 1 }});
             await services.action.doAction({{
                 type: 'ir.actions.report', report_type: 'qweb-pdf', report_name: 'sale.report_saleorder',
                 name: 'order', context: {{ active_ids: [order.id], active_model: 'sale.order' }},
             }});"
        ))
        .and_then(|_| newest_pdf())
    });

    report.add("reloading keeps what was being written", {
        let name = format!("A medias {}", std::process::id());
        let form = Page::open(app, admin_id, &format!("{home}/odoo/contacts/new"))?;
        started(&form)?;
        const FIELD: &str = "document.querySelector('.o_form_view .o_field_widget[name=name] :is(input, textarea)')";
        wait("the form", || {
            (form.js(&format!("Boolean({FIELD})")) == Ok(true.into())).then_some(())
        })?;
        form.js(&format!("{FIELD}.focus(); document.execCommand('insertText', false, '{name}'); 0"))?;
        form.webview.reload().map_err(text)?;
        wait("the contact on the server", || {
            let found = admin.run(&format!("{SERVICES} return services.orm.searchCount('res.partner', [['name', '=', '{name}']])"));
            found.ok()?.as_u64().filter(|count| *count == 1)
        })
        .map(|_| ())
    });

    report.add("an action that opens a window becomes a tab, without a popup warning", {
        let count = || app.state::<Shell>().snapshot().tabs.len();
        let before = count();
        admin.run(&format!(
            "{SERVICES} await services.action.doAction({{ type: 'ir.actions.act_url', url: '/odoo/contacts', target: 'new' }});
             await new Promise((r) => setTimeout(r, 300));
             return document.querySelectorAll('.o_notification').length"
        ))
        .and_then(|warnings| same(warnings, 0.into()))
        .and_then(|()| wait("the tab", || (count() == before + 1).then_some(())))
    });

    // The admin tabs are behind this one from here on.
    demo.activate()?;
    // Odoo delivers recent messages again on connection, so each run needs its own.
    let hello = format!("hola desde demo {}", std::process::id());
    report.add("a chat message reaches a tab in the background", {
        thread::sleep(Duration::from_secs(5));
        let hidden = admin.js("document.visibilityState")?;
        say(&demo, &hello)
            .and_then(|()| same(hidden, "hidden".into()))
            .and_then(|()| wait("the notification", || notified.find("body", &hello)))
            .and_then(|_| {
                thread::sleep(Duration::from_secs(2));
                let all = notified.all();
                let shown = all.iter().filter(|n| n["body"] == hello.as_str()).count();
                same(shown, 1)
            })
    });

    // Only one tab of admin is left from here on, and it sleeps.
    let others = app.state::<Shell>().snapshot().tabs.into_iter();
    let others = others.filter(|tab| tab.instance == admin_id && tab.id != admin.tab);
    let others: Vec<TabId> = others.map(|tab| tab.id).collect();
    shell::close_tabs(app, &others).map_err(text)?;
    report.add(
        "a chat message for someone whose tabs all sleep arrives through the watcher, and counts as unread",
        while_shown(app, admin_id, admin.tab, &demo, &notified),
    );
    #[cfg(target_os = "macos")]
    report.add(
        "the same with a watcher that loads while the app is hidden",
        while_hidden(app, admin_id, admin.tab, &demo, &notified),
    );
    Ok(())
}

/// Writes to admin in the chat, as whoever is signed in to a page.
fn say(from: &Page, message: &str) -> Outcome {
    from.run(&format!(
        "{SERVICES}
         const [user] = await services.orm.searchRead('res.users', [['login', '=', 'admin']], ['id']);
         const chat = await services['mail.store'].getChat({{ userId: user.id }});
         await (chat.thread ?? chat).post('{message}');"
    ))
    .map(|_| ())
}

/// Puts the only tab of admin to sleep and writes to them. `how` names the case
/// in what the run prints: what the watcher weighs and whether Odoo drew in it.
fn through_the_watcher(
    app: &AppHandle,
    admin: InstanceId,
    tab: TabId,
    from: &Page,
    notified: &Events,
    how: &str,
) -> Outcome {
    let shell = app.state::<Shell>();
    tauri::async_runtime::block_on(choose(app, Entry::Sleep, tab)).map_err(text)?;
    let watcher = watcher(app, admin, tab)?;
    // Like a tab, it needs a moment to connect.
    thread::sleep(Duration::from_secs(8));
    watcher.js(
        "{ const play = HTMLMediaElement.prototype.play;
           HTMLMediaElement.prototype.play = function () {
               const played = play.call(this);
               window.__sound = 'asked';
               played.then(() => (window.__sound = 'played'), (error) => (window.__sound = error.name));
               return played;
           }; 0 }",
    )?;
    // The app looks after it every minute, and a page of Odoo stays.
    watcher.js("window.__old = true; 0")?;
    super::tend(app, u64::MAX, Duration::ZERO);
    let kept = super::watcher(app, admin, tab)?.js("window.__old")?;
    same(kept, true.into()).map_err(|error| format!("it got another page: {error}"))?;
    let message = format!("para quien duerme {} {how}", std::process::id());
    say(from, &message)?;
    let heard = wait("the notification", || notified.find("body", &message));
    let counted = heard.and_then(|heard| {
        let of = serde_json::to_value(admin).map_err(text)?;
        same((&heard["tab"], &heard["instance"]), (&Value::Null, &of))?;
        wait("the unread count", || {
            let unread = shell.snapshot().unread;
            unread.get(&admin).filter(|count| **count > 0).copied()
        })
    });
    // The sound starts a moment after it is asked for.
    let _ = wait("the sound", || {
        (watcher.js("window.__sound ?? 'none'").ok()? != "asked").then_some(())
    });
    let state = watcher.js(
        "[document.visibilityState, 'drew: ' + Boolean(window.odoo?.__WOWL_DEBUG__), document.title,
          document.getElementsByTagName('*').length + ' elements', 'sound: ' + (window.__sound ?? 'none')].join(', ')",
    );
    let state = state.as_ref().ok().and_then(Value::as_str);
    #[cfg(target_os = "macos")]
    let weight = super::footprint(&watcher.webview)
        .map_or_else(String::new, |bytes| format!("{} MB, ", bytes >> 20));
    #[cfg(not(target_os = "macos"))]
    let weight = String::new();
    println!(
        "      the watcher, {how}: {weight}{}",
        state.unwrap_or("no answer")
    );
    counted.map(|_| ())
}

fn while_shown(
    app: &AppHandle,
    admin: InstanceId,
    tab: TabId,
    from: &Page,
    notified: &Events,
) -> Outcome {
    // In front its pages draw, which a locked screen does not let them. The
    // message has to arrive anyway, and the run prints how the page was.
    #[cfg(target_os = "macos")]
    let _ = super::to_the_front(app);
    through_the_watcher(app, admin, tab, from, notified, "app shown")
}

/// The window is often out of sight when a tab goes to sleep by itself, and there
/// WebKit never draws a page that loads.
#[cfg(target_os = "macos")]
fn while_hidden(
    app: &AppHandle,
    admin: InstanceId,
    tab: TabId,
    from: &Page,
    notified: &Events,
) -> Outcome {
    let window = app.get_window(shell::WINDOW).ok_or("no window")?;
    // The watcher of before goes, and the next one loads with the app hidden.
    super::in_front(app, tab)?;
    from.activate()?;
    // The same request that the close button makes.
    window.close().map_err(text)?;
    wait("the app to hide", || {
        (super::hidden(app) == Some(true)).then_some(())
    })?;
    let outcome = through_the_watcher(app, admin, tab, from, notified, "app hidden");
    let still = super::hidden(app);
    shell::come_forward(app).map_err(text)?;
    wait("the app to come back", || {
        (super::hidden(app) == Some(false)).then_some(())
    })?;
    outcome.and(same(still, Some(true)))
}

fn one_order(app: &AppHandle, first: InstanceId, second: InstanceId, page: &Page) -> Outcome {
    use crate::reader;
    use client_core::record::{Cell, Of, Shown};

    let id = page.run(&format!(
        "{SERVICES} return (await services.orm.search('sale.order', [], {{ limit: 1 }}))[0]"
    ))?;
    let record = Shown {
        of: Of::Action("sales".into()),
        id: id.as_u64().ok_or("no orders")?,
    };
    let sheet = tauri::async_runtime::block_on(reader::compare(app, first, &record, Some(second)))
        .map_err(|error| format!("{error:?}"))?;
    same(sheet.model.as_str(), "sale.order")?;
    same(sheet.same, Some(true))?;
    let customer = sheet.lines.iter().find(|line| line.name == "partner_id");
    let named = customer.is_some_and(|line| match &line.left {
        Cell::Records { items, .. } => items.iter().all(|item| !item.name.is_empty()),
        _ => false,
    });
    same(named, true)?;
    // One of them may see less, but not something else.
    let other: Vec<_> = sheet
        .lines
        .iter()
        .filter(|line| line.differs && line.right != Some(Cell::Missing))
        .map(|line| line.name.clone())
        .collect();
    println!("      {} fields of an order", sheet.lines.len());
    same(other, Vec::new())
}

/// Changes the mode with a half-written contact on the screen.
fn developer_mode(app: &AppHandle, id: InstanceId, home: &str, other: &Page) -> Outcome {
    let form = Page::open(app, id, &format!("{home}/odoo/contacts/new"))?;
    started(&form)?;
    let shell = app.state::<Shell>();
    let becomes = |page: &Page, expected| {
        let mode = || {
            let tabs = shell.snapshot().tabs;
            let tab = tabs.iter().find(|tab| tab.id == page.tab);
            tab.and_then(|tab| tab.developer_mode)
        };
        wait("the mode to change", || {
            (mode() == Some(expected)).then_some(())
        })
        .map_err(|error| format!("{error} to {expected:?}: {:?}", mode()))?;
        started(page)
    };
    becomes(&form, DeveloperMode::Off)?;
    let name = format!("A medias {}", std::process::id());
    wait("the form", || {
        let field = "Boolean(document.querySelector('.o_form_view .o_field_widget[name=name] :is(input, textarea)'))";
        (form.js(field) == Ok(true.into())).then_some(())
    })?;
    form.js(&format!(
        "document.querySelector('.o_form_view .o_field_widget[name=name] :is(input, textarea)').focus();
         document.execCommand('insertText', false, '{name}'); 0"
    ))?;
    shell::set_developer_mode(app, None).map_err(text)?;
    becomes(&form, DeveloperMode::On)?;
    wait("the menu of the developer mode", || {
        (form.js("Boolean(document.querySelector('.o_debug_manager'))") == Ok(true.into()))
            .then_some(())
    })?;
    wait("the contact on the server", || {
        let found = other.run(&format!(
            "{SERVICES} return services.orm.searchCount('res.partner', [['name', '=', '{name}']])"
        ));
        found.ok()?.as_u64().filter(|count| *count == 1)
    })?;
    // Odoo 18 and 19 ask before leaving a new form, even an empty one, so the rest
    // is on a list. Its address says nothing: the server remembers the mode.
    let list = Page::open(app, id, &format!("{home}/odoo/contacts"))?;
    becomes(&list, DeveloperMode::On)?;
    shell::set_developer_mode(app, Some(DeveloperMode::Assets)).map_err(text)?;
    becomes(&list, DeveloperMode::Assets)?;
    shell::set_developer_mode(app, None).map_err(text)?;
    becomes(&list, DeveloperMode::Off)?;
    shell::close_tab(app, list.tab).map_err(text)?;
    shell::close_tab(app, form.tab).map_err(text)
}

fn newest_pdf() -> Outcome {
    let name = wait("the PDF", || {
        let files = std::fs::read_dir(super::downloads()).ok()?.flatten();
        files
            .map(|file| file.file_name().to_string_lossy().into_owned())
            .find(|name| name.ends_with(".pdf"))
    })?;
    downloaded(&name, b"%PDF-")
}
