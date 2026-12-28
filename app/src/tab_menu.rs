//! The menu of a tab, on the second button of the mouse. It belongs to the
//! system, because the window is often cut to the size of the tabs and would
//! cut a menu of our own as well.

use std::sync::{Mutex, PoisonError};

use client_core::{InstanceId, Rest, TabId, TabsSide, record};
use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Manager, Wry,
    menu::{ContextMenu, Menu, MenuBuilder, MenuItem, MenuItemBuilder, SubmenuBuilder},
};

use crate::shell::{self, Shell};

#[derive(Default)]
pub struct TabMenu {
    /// Some systems forget the menu they are showing if we do.
    shown: Mutex<Option<Menu<Wry>>>,
    /// On Linux the text is gone as soon as nobody holds this.
    clipboard: Mutex<Option<arboard::Clipboard>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Entry {
    Reload,
    Duplicate,
    OpenIn(InstanceId),
    Inspect,
    CompareWith(InstanceId),
    CopyUrl,
    Browser,
    Beside,
    Separate,
    Star,
    Pin,
    Unpin,
    Sleep,
    SleepOthers,
    Close,
    CloseOthers,
    CloseAfter,
    Reopen,
}

/// The texts, which the interface translates.
#[derive(Debug, Deserialize)]
pub struct Labels {
    reload: String,
    duplicate: String,
    open_in: String,
    inspect: String,
    compare: String,
    copy_url: String,
    browser: String,
    beside: String,
    separate: String,
    star: String,
    unstar: String,
    pin: String,
    unpin: String,
    sleep: String,
    sleep_unsaved: String,
    sleep_needed: String,
    sleep_others: String,
    close: String,
    close_others: String,
    close_right: String,
    close_below: String,
    reopen: String,
}

const PREFIX: &str = "tab ";

fn name(entry: Entry, tab: TabId) -> Option<String> {
    Some(format!(
        "{PREFIX}{}",
        serde_json::to_string(&(entry, tab)).ok()?
    ))
}

fn read(name: &str) -> Option<(Entry, TabId)> {
    serde_json::from_str(name.strip_prefix(PREFIX)?).ok()
}

pub async fn show(app: &AppHandle, id: TabId, text: Labels) -> tauri::Result<()> {
    // An entry that would do nothing is gray, and one that would lose something
    // says why it is.
    let unsaved = shell::has_unsaved(app, id).await;
    let shell = app.state::<Shell>();
    let snapshot = shell.snapshot();
    let Some(tab) = snapshot.tabs.iter().find(|tab| tab.id == id) else {
        return Ok(());
    };
    let (rest, others, after) = shell.menu_state(id);
    let can_rest = matches!(rest, Rest::Free(_)) && !unsaved;
    let sleep = match rest {
        Rest::Needed => &text.sleep_needed,
        Rest::Free(_) if unsaved => &text.sleep_unsaved,
        _ => &text.sleep,
    };
    let (pin, pin_text) = if tab.pinned {
        (Entry::Unpin, &text.unpin)
    } else {
        (Entry::Pin, &text.pin)
    };
    let paired = snapshot.in_sight.len() > 1 && snapshot.in_sight.contains(&id);
    let (beside, beside_text) = if paired {
        (Entry::Separate, &text.separate)
    } else {
        (Entry::Beside, &text.beside)
    };
    let star = if snapshot.starred.contains(&id) {
        &text.unstar
    } else {
        &text.star
    };
    let close_after = match snapshot.preferences.tabs_side {
        TabsSide::Top => &text.close_right,
        TabsSide::Left => &text.close_below,
    };
    let item = |entry: Entry, text: &str, enabled: bool| -> tauri::Result<MenuItem<Wry>> {
        MenuItemBuilder::with_id(name(entry, id).unwrap_or_default(), text)
            .enabled(enabled)
            .build(app)
    };
    let has_record = shell::address(app, id).is_some_and(|page| record::shown(&page).is_some());
    let mut open_in = SubmenuBuilder::new(app, &text.open_in);
    let mut compare = SubmenuBuilder::new(app, &text.compare).enabled(has_record);
    let others_to_open = snapshot
        .instances
        .iter()
        .filter(|one| one.id != tab.instance);
    for instance in others_to_open {
        // One `&` alone marks the letter that chooses the entry.
        let name = instance.name.replace('&', "&&");
        open_in = open_in.item(&item(Entry::OpenIn(instance.id), &name, true)?);
        compare = compare.item(&item(Entry::CompareWith(instance.id), &name, has_record)?);
    }
    let menu = MenuBuilder::new(app)
        // The first one opens under the mouse, so a slip there must do no harm.
        .item(&item(Entry::CopyUrl, &text.copy_url, true)?)
        .item(&item(Entry::Browser, &text.browser, true)?)
        .item(&item(Entry::Duplicate, &text.duplicate, true)?);
    let menu = if snapshot.instances.len() > 1 {
        menu.item(&open_in.build()?)
    } else {
        menu
    };
    let menu = menu
        .item(&item(Entry::Reload, &text.reload, !tab.asleep)?)
        .separator()
        .item(&item(Entry::Inspect, &text.inspect, has_record)?);
    let menu = if snapshot.instances.len() > 1 {
        menu.item(&compare.build()?)
    } else {
        menu
    };
    let menu = menu
        .separator()
        .item(&item(
            beside,
            beside_text,
            paired || snapshot.active != Some(id),
        )?)
        .item(&item(Entry::Star, star, true)?)
        .item(&item(pin, pin_text, true)?)
        .item(&item(Entry::Sleep, sleep, can_rest)?)
        .item(&item(
            Entry::SleepOthers,
            &text.sleep_others,
            snapshot.tabs.len() > 1,
        )?)
        .separator()
        .item(&item(Entry::Close, &text.close, true)?)
        .item(&item(Entry::CloseOthers, &text.close_others, others)?)
        .item(&item(Entry::CloseAfter, close_after, after)?)
        .separator()
        .item(&item(
            Entry::Reopen,
            &text.reopen,
            !snapshot.closed.is_empty(),
        )?)
        .build()?;

    let window = app
        .get_window(shell::WINDOW)
        .ok_or(tauri::Error::WindowNotFound)?;
    let app = app.clone();
    // On macOS this waits there until the menu closes.
    app.clone().run_on_main_thread(move || {
        let state = app.state::<TabMenu>();
        let before = state
            .shown
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(menu.clone());
        drop(before);
        let _ = menu.popup(window);
    })
}

/// Gets the entries of every menu and only answers to its own.
pub fn chosen(app: &AppHandle, entry: &str) {
    if let Some((entry, tab)) = read(entry) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move { run(&app, entry, tab).await });
    }
}

pub async fn run(app: &AppHandle, entry: Entry, tab: TabId) -> tauri::Result<()> {
    match entry {
        Entry::Reload => shell::reload(app, tab),
        Entry::Duplicate => shell::duplicate(app, tab),
        Entry::OpenIn(instance) => shell::open_in(app, tab, instance),
        Entry::Inspect => shell::inspect(app, tab, None),
        Entry::CompareWith(instance) => shell::inspect(app, tab, Some(instance)),
        Entry::CopyUrl => {
            let _ = copy_address(app, tab);
            Ok(())
        }
        Entry::Browser => {
            if let Some(address) = shell::address(app, tab) {
                shell::open_externally(app, &address);
            }
            Ok(())
        }
        Entry::Beside => shell::show_beside(app, tab),
        Entry::Separate => shell::separate(app),
        Entry::Star => shell::toggle_favorite(app, tab),
        Entry::Pin => {
            shell::pin(app, tab, true);
            Ok(())
        }
        Entry::Unpin => {
            shell::pin(app, tab, false);
            Ok(())
        }
        Entry::Sleep => shell::sleep(app, tab).await,
        Entry::SleepOthers => shell::sleep_others(app, tab).await,
        Entry::Close => shell::close_tab(app, tab),
        Entry::CloseOthers => shell::close_around(app, tab, false).await,
        Entry::CloseAfter => shell::close_around(app, tab, true).await,
        Entry::Reopen => shell::reopen_tab(app, 0),
    }
}

fn copy_address(app: &AppHandle, tab: TabId) -> Result<(), arboard::Error> {
    let Some(address) = shell::address(app, tab) else {
        return Ok(());
    };
    with_clipboard(app, |clipboard| clipboard.set_text(String::from(address)))
}

pub fn with_clipboard<T>(
    app: &AppHandle,
    action: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
) -> Result<T, arboard::Error> {
    let state = app.state::<TabMenu>();
    let mut clipboard = state
        .clipboard
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut open = match clipboard.take() {
        Some(open) => open,
        None => arboard::Clipboard::new()?,
    };
    let result = action(&mut open);
    *clipboard = Some(open);
    result
}

/// Leaves the text to the clipboard manager of the system, on Linux.
pub fn leave(app: &AppHandle) {
    let state = app.state::<TabMenu>();
    let mut clipboard = state
        .clipboard
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    drop(clipboard.take());
}

#[cfg(test)]
mod tests {
    use super::{Entry, Labels, name, read};

    #[test]
    fn reads_its_own_entries_only() {
        let tab = serde_json::from_str("7").unwrap();
        let entry = name(Entry::CopyUrl, tab).unwrap();
        assert_eq!(read(&entry), Some((Entry::CopyUrl, tab)));
        let other = Entry::OpenIn(client_core::InstanceId::random());
        assert_eq!(read(&name(other, tab).unwrap()), Some((other, tab)));
        for other in ["close-tab", "", "tab ", "tab [\"erase\",7]"] {
            assert_eq!(read(other), None, "{other}");
        }
    }

    #[test]
    fn every_language_has_all_the_texts() {
        let script = include_str!("../../ui/main.js");
        let menus = script.split("menu: {").skip(1);
        let menus: Vec<_> = menus.filter_map(|rest| rest.split_once('}')).collect();
        assert_eq!(menus.len(), 2);
        for (menu, _) in menus {
            let texts: serde_json::Map<_, _> = menu
                .split("\",")
                .filter_map(|entry| entry.split_once(": \""))
                .map(|(name, text)| (name.trim().to_owned(), text.trim_end_matches('"').into()))
                .collect();
            let labels = serde_json::from_value::<Labels>(texts.into());
            assert!(labels.is_ok(), "{labels:?}");
        }
    }
}
