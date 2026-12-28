//! The icon of the app in the menu bar of macOS. It says how many messages are unread
//! and whose they are, with the window closed too.

use std::sync::{
    Mutex, PoisonError,
    atomic::{AtomicBool, Ordering},
};

use client_core::InstanceId;
use tauri::{
    AppHandle, Manager, Wry, include_image,
    menu::{CheckMenuItem, CheckMenuItemBuilder, Menu, MenuBuilder, MenuItemBuilder},
    tray::{TrayIcon, TrayIconBuilder},
};

use crate::{
    macos::{self, Login},
    shell::{self, Shell},
};

const OPEN: &str = "bar-open";
const ACCOUNT: &str = "bar-account-";
const LOGIN: &str = "bar-login";
const HIDE: &str = "bar-hide";
const QUIT: &str = "bar-quit";

#[derive(Default)]
pub struct MenuBar {
    icon: Mutex<Option<TrayIcon>>,
    /// What the icon says now. The tabs change much more often than this.
    said: Mutex<Option<Said>>,
    /// As the system said last: asking takes a moment.
    login: AtomicBool,
}

/// The two entries of the menu of the app that say how things are.
pub struct Checks {
    pub menu_bar: CheckMenuItem<Wry>,
    pub login: CheckMenuItem<Wry>,
}

#[derive(Clone, PartialEq, Eq)]
struct Said {
    accounts: Vec<(InstanceId, String, u32)>,
    login: bool,
}

impl Said {
    fn unread(&self) -> u32 {
        let accounts = self.accounts.iter();
        accounts.fold(0, |sum, (_, _, unread)| sum.saturating_add(*unread))
    }
}

/// Puts the icon there or takes it away, and brings it up to date.
pub fn update(app: &AppHandle) {
    let snapshot = app.state::<Shell>().snapshot();
    let shown = !snapshot.preferences.menu_bar_hidden;
    let accounts = snapshot.instances.into_iter();
    let accounts = accounts.map(|one| {
        let unread = snapshot.unread.get(&one.id).copied().unwrap_or_default();
        (one.id, one.name, unread)
    });
    let said = shown.then(|| Said {
        accounts: accounts.collect(),
        login: app.state::<MenuBar>().login.load(Ordering::Relaxed),
    });
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = say(&handle, said);
    });
}

/// On the main thread, as everything of the menu bar.
fn say(app: &AppHandle, now: Option<Said>) -> tauri::Result<()> {
    let bar = app.state::<MenuBar>();
    let mut said = bar.said.lock().unwrap_or_else(PoisonError::into_inner);
    let mut icon = bar.icon.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(what) = &now else {
        if let Some(icon) = icon.take() {
            app.remove_tray_by_id(icon.id());
        }
        *said = None;
        return Ok(());
    };
    if *said == now {
        return Ok(());
    }
    let menu = menu(app, what)?;
    let open = match icon.take() {
        Some(open) => {
            open.set_menu(Some(menu))?;
            open
        }
        None => TrayIconBuilder::with_id("ohdoo")
            // Black or white, as the menu bar wants it.
            .icon_templated(include_image!("icons/menu-bar.png"))
            .tooltip("Ohdoo")
            .menu(&menu)
            .build(app)?,
    };
    let unread = what.unread();
    open.set_title((unread > 0).then(|| unread.to_string()))?;
    *icon = Some(open);
    *said = now;
    Ok(())
}

fn menu(app: &AppHandle, said: &Said) -> tauri::Result<Menu<Wry>> {
    let spanish = macos::in_spanish();
    let say = |english: &'static str, other: &'static str| if spanish { other } else { english };
    let item = |id: &str, text: &str| MenuItemBuilder::with_id(id, text).build(app);
    let mut menu = MenuBuilder::new(app)
        .item(&item(OPEN, say("Open Ohdoo", "Abrir Ohdoo"))?)
        .separator();
    for (id, name, unread) in &said.accounts {
        let text = match unread {
            0 => name.clone(),
            unread => format!("{name} ({unread} {})", say("unread", "sin leer")),
        };
        // `&` would underline the letter after it.
        let text = text.replace('&', "&&");
        menu = menu.item(&item(&format!("{ACCOUNT}{id}"), &text)?);
    }
    if !said.accounts.is_empty() {
        menu = menu.separator();
    }
    let login =
        CheckMenuItemBuilder::with_id(LOGIN, say("Open at Login", "Abrir al iniciar sesión"));
    menu.item(&login.checked(said.login).build(app)?)
        .item(&item(HIDE, say("Hide This Icon", "Ocultar este icono"))?)
        .separator()
        .item(&item(QUIT, say("Quit Ohdoo", "Salir de Ohdoo"))?)
        .build()
}

/// Makes the entries of the menu of the app say how things are. A click turns the
/// check around by itself, whether or not it could be done.
pub fn check(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(checks) = handle.try_state::<Checks>() else {
            return;
        };
        let hidden = handle
            .state::<Shell>()
            .snapshot()
            .preferences
            .menu_bar_hidden;
        let _ = checks.menu_bar.set_checked(!hidden);
        let login = macos::login() == Login::On;
        let _ = checks.login.set_checked(login);
        // Its menu has the same check.
        let bar = handle.state::<MenuBar>();
        bar.login.store(login, Ordering::Relaxed);
        *bar.said.lock().unwrap_or_else(PoisonError::into_inner) = None;
        update(&handle);
    });
}

pub fn chosen(app: &AppHandle, id: &str) {
    if !id.starts_with("bar-") {
        return;
    }
    if id == QUIT {
        return app.exit(0);
    }
    // A tab may have to load, which the main thread cannot do.
    let (app, id) = (app.clone(), id.to_owned());
    tauri::async_runtime::spawn_blocking(move || match id.as_str() {
        OPEN => shell::come_forward(&app),
        LOGIN => toggle_login(&app),
        HIDE => toggle(&app),
        _ => match id.strip_prefix(ACCOUNT).map(str::parse) {
            Some(Ok(account)) => shell::go_to(&app, account),
            _ => Ok(()),
        },
    });
}

/// Shows the icon or hides it.
pub fn toggle(app: &AppHandle) -> tauri::Result<()> {
    let mut preferences = app.state::<Shell>().snapshot().preferences;
    preferences.menu_bar_hidden = !preferences.menu_bar_hidden;
    let done = shell::set_preferences(app, preferences, false);
    check(app);
    done
}

pub fn toggle_login(app: &AppHandle) -> tauri::Result<()> {
    macos::set_login(macos::login() != Login::On);
    check(app);
    Ok(())
}

/// What the icon says, if it is there: the number at its side and the unread messages of
/// each account.
#[cfg(feature = "selftest")]
pub fn said(app: &AppHandle) -> Option<(u32, Vec<(InstanceId, u32)>)> {
    let place = app.tray_by_id("ohdoo")?.rect().ok()??;
    let bar = app.state::<MenuBar>();
    let said = bar.said.lock().unwrap_or_else(PoisonError::into_inner);
    let said = said.as_ref()?;
    let accounts = said.accounts.iter().map(|(id, _, unread)| (*id, *unread));
    let wide = matches!(place.size, tauri::Size::Physical(size) if size.width > 0);
    wide.then(|| (said.unread(), accounts.collect()))
}
