//! What the menu of macOS and the shortcuts of Windows and Linux do.

use client_core::{TabsSide, Zoom};
use serde::Deserialize;
use tauri::{AppHandle, Manager, Webview};

use crate::{
    bridge,
    shell::{self, Request, Shell, View},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    NewTab,
    ReopenTab,
    CloseTab,
    NextTab,
    PreviousTab,
    TabBack,
    TabForward,
    SideBySide,
    Find,
    FindInPage,
    Favorite,
    Inspect,
    Reload,
    HardReload,
    Back,
    Forward,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    DeveloperMode,
    HideTabs,
    MoveTabs,
    Downloads,
    #[cfg(target_os = "macos")]
    MenuBar,
    #[cfg(target_os = "macos")]
    OpenAtLogin,
}

#[cfg(target_os = "macos")]
pub fn from_menu(app: &AppHandle, id: &str) {
    if let Ok(action) = serde_json::from_value(id.into()) {
        // Bringing a tab to the front may load it, which the main thread cannot.
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || run(&app, action));
    }
}

/// What the self-test uses where there is no menu to press a key on.
#[cfg(all(feature = "selftest", not(target_os = "macos")))]
pub fn by_name(app: &AppHandle, name: &str) -> tauri::Result<()> {
    let action = serde_json::from_value(name.into())?;
    run(app, action)
}

/// The only command that both our interface and the Odoo pages can call. A page
/// could call it without anyone pressing a key; the worst it can do is move
/// around the tabs, so it only has a limit.
#[tauri::command]
pub async fn shortcut(webview: Webview, action: Action) -> Result<(), String> {
    if ![shell::UI, shell::SEEKER].contains(&webview.label()) {
        bridge::sender(&webview, Request::Shortcut)?;
    }
    run(webview.app_handle(), action).map_err(|error| error.to_string())
}

fn run(app: &AppHandle, action: Action) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    let preferences = shell.snapshot().preferences;
    match action {
        Action::NewTab => shell::new_tab(app),
        Action::Find => shell::show(app, View::Finder),
        Action::FindInPage => shell::find_in_page(app),
        Action::Downloads => shell::show(app, View::Downloads),
        Action::Favorite => match shell.active_tab() {
            Some(tab) => shell::toggle_favorite(app, tab),
            None => Ok(()),
        },
        // Again goes back to the page.
        Action::Inspect if shell.snapshot().view == View::Record => shell::show(app, View::Page),
        Action::Inspect => match shell.active_tab() {
            Some(tab) => shell::inspect(app, tab, None),
            None => Ok(()),
        },
        Action::ReopenTab => shell::reopen_tab(app, 0),
        Action::CloseTab => match shell.active_tab() {
            Some(tab) => shell::close_tab(app, tab),
            None => Ok(()),
        },
        Action::NextTab => shell::activate_neighbour(app, 1),
        Action::PreviousTab => shell::activate_neighbour(app, -1),
        Action::TabBack => {
            shell::shift_tab(app, -1);
            Ok(())
        }
        Action::TabForward => {
            shell::shift_tab(app, 1);
            Ok(())
        }
        Action::SideBySide => shell::toggle_beside(app),
        Action::Reload => shell::active_webview(app).map_or(Ok(()), |webview| webview.reload()),
        Action::HardReload => shell::hard_reload(app),
        Action::Back => shell::travel(app, -1),
        Action::Forward => shell::travel(app, 1),
        Action::ZoomIn => shell::set_zoom(app, Zoom::larger),
        Action::ZoomOut => shell::set_zoom(app, Zoom::smaller),
        Action::ZoomReset => shell::set_zoom(app, |_| Zoom::default()),
        Action::DeveloperMode => shell::set_developer_mode(app, None),
        Action::HideTabs => {
            let tabs_hidden = !preferences.tabs_hidden;
            let preferences = client_core::Preferences {
                tabs_hidden,
                ..preferences
            };
            shell::set_preferences(app, preferences, false)
        }
        Action::MoveTabs => {
            let tabs_side = match preferences.tabs_side {
                TabsSide::Top => TabsSide::Left,
                TabsSide::Left => TabsSide::Top,
            };
            let preferences = client_core::Preferences {
                tabs_side,
                ..preferences
            };
            shell::set_preferences(app, preferences, false)
        }
        #[cfg(target_os = "macos")]
        Action::MenuBar => crate::menu_bar::toggle(app),
        #[cfg(target_os = "macos")]
        Action::OpenAtLogin => crate::menu_bar::toggle_login(app),
    }
}

/// Checks that every entry of the menu and of `shortcuts.js` has an action.
#[cfg(test)]
mod tests {
    use super::Action;

    #[test]
    fn every_shortcut_has_an_action() {
        let script = include_str!("../../bridge/shortcuts.js");
        let menu = include_str!("macos.rs");
        let in_script = script
            .lines()
            .filter_map(|line| line.trim().strip_suffix("\",")?.split_once("\": \""))
            .map(|(_, name)| name);
        let in_menu = menu
            .split("item(")
            .skip(1)
            .filter_map(|text| text.trim_start().strip_prefix('"')?.split_once('"'))
            .map(|(name, _)| name);
        let mut seen = 0;
        for name in in_script.chain(in_menu) {
            let action = serde_json::from_value::<Action>(name.into());
            assert!(action.is_ok(), "{name}");
            seen += 1;
        }
        assert_eq!(seen, 26 + 24);
    }
}
