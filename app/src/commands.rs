//! Commands for our own interface. `capabilities/ui.json` grants them to the
//! `ui` webview only, and `seek.json` the few that the box to find a text needs to
//! that one. They are async because creating a webview from the main thread
//! deadlocks on Windows.

use client_core::{
    AddressError, Changes, DeveloperMode, Instance, InstanceId, Preferences, TabId,
    agents::{Setup, setup},
    parse_address,
    record::{Sheet, Shown},
};
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

use crate::{
    reader::{self, Failure},
    shell::{self, Found, Shell, Snapshot, View},
    tab_menu::{self, Labels},
};

type Reply<T = ()> = Result<T, String>;

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[tauri::command]
pub async fn ui_state(app: AppHandle) -> Snapshot {
    app.state::<Shell>().snapshot()
}

/// A code such as `insecure_http`; the interface translates it.
fn code(error: AddressError) -> String {
    serde_json::to_value(error)
        .ok()
        .and_then(|code| code.as_str().map(str::to_owned))
        .unwrap_or_default()
}

#[tauri::command]
pub async fn ui_add_instance(app: AppHandle, name: String, address: String) -> Reply {
    let address = parse_address(&address).map_err(code)?;
    let instance = Instance::new(&name, address);
    let (id, url) = (instance.id, instance.address.clone());
    shell::add_instance(&app, instance).map_err(text)?;
    shell::open_tab(&app, id, url).map_err(text)?;
    Ok(())
}

#[tauri::command]
pub async fn ui_remove_instance(app: AppHandle, instance: InstanceId) -> Reply {
    shell::remove_instance(&app, instance).await.map_err(text)
}

#[tauri::command]
pub async fn ui_change_instance(app: AppHandle, instance: InstanceId, changes: Changes) -> Reply {
    let changed = shell::change_instance(&app, instance, &changes).map_err(text)?;
    changed.map_err(code)
}

#[tauri::command]
pub async fn ui_move_instance(app: AppHandle, instance: InstanceId, position: usize) -> Reply {
    shell::reorder_instance(&app, instance, position).map_err(text)
}

#[tauri::command]
pub async fn ui_open_tab(app: AppHandle, instance: InstanceId) -> Reply {
    let address = app
        .state::<Shell>()
        .instance(instance)
        .ok_or("unknown instance")?
        .address;
    shell::open_tab(&app, instance, address).map_err(text)?;
    Ok(())
}

#[tauri::command]
pub async fn ui_activate_tab(app: AppHandle, tab: TabId) -> Reply {
    shell::activate_tab(&app, tab).map_err(text)
}

#[tauri::command]
pub async fn ui_close_tab(app: AppHandle, tab: TabId) -> Reply {
    shell::close_tab(&app, tab).map_err(text)
}

/// For the mark of a tab whose page takes too much memory.
#[tauri::command]
pub async fn ui_renew_tab(app: AppHandle, tab: TabId) -> Reply {
    shell::renew(&app, tab).await.map_err(text)
}

#[tauri::command]
pub async fn ui_reopen_tab(app: AppHandle, place: usize) -> Reply {
    shell::reopen_tab(&app, place).map_err(text)
}

#[tauri::command]
pub async fn ui_move_tab(app: AppHandle, tab: TabId, position: usize) {
    shell::move_tab(&app, tab, position);
}

#[tauri::command]
pub async fn ui_show_tab_menu(app: AppHandle, tab: TabId, labels: Labels) -> Reply {
    tab_menu::show(&app, tab, labels).await.map_err(text)
}

#[tauri::command]
pub async fn ui_show(app: AppHandle, view: View) -> Reply {
    shell::show(&app, view).map_err(text)
}

#[tauri::command]
pub async fn ui_find_in_page(app: AppHandle, text: String, step: i8) -> Found {
    shell::find_text(&app, &text, step).await
}

#[tauri::command]
pub async fn ui_stop_finding(app: AppHandle) -> Reply {
    shell::stop_finding(&app).await.map_err(text)
}

/// `place` is the one in the list of the state.
#[tauri::command]
pub async fn ui_open_favorite(app: AppHandle, place: usize) -> Reply {
    shell::open_favorite(&app, place).map_err(text)
}

#[tauri::command]
pub async fn ui_remove_favorite(app: AppHandle, place: usize) -> Reply {
    shell::remove_favorite(&app, place).map_err(text)
}

/// The fields of a record, next to those of another instance if there is one.
#[tauri::command]
pub async fn ui_read_record(
    app: AppHandle,
    instance: InstanceId,
    record: Shown,
    with: Option<InstanceId>,
) -> Result<Sheet, Failure> {
    reader::compare(&app, instance, &record, with).await
}

/// What the person pastes in their AI agent, or runs, to connect it.
#[tauri::command]
pub async fn ui_copy_for_agent(app: AppHandle, how: Setup) -> Reply {
    let program = std::env::current_exe().map_err(text)?;
    // On Linux an AppImage runs from a folder that changes each time.
    let image = std::env::var_os("APPIMAGE").filter(|_| cfg!(target_os = "linux"));
    let program = image.map_or(program, Into::into);
    let copied = setup(&program.to_string_lossy(), how);
    tab_menu::with_clipboard(&app, |clipboard| clipboard.set_text(copied)).map_err(text)
}

/// Shows the file in its folder. It never opens it: an Odoo user can attach a
/// program to a record.
#[tauri::command]
pub async fn ui_show_download(app: AppHandle, download: u32) -> Reply {
    let file = app.state::<Shell>().downloaded_file(download);
    app.opener()
        .reveal_item_in_dir(file.ok_or("unknown download")?)
        .map_err(text)
}

/// Without a mode it turns the current one on or off.
#[tauri::command]
pub async fn ui_set_developer_mode(app: AppHandle, mode: Option<DeveloperMode>) -> Reply {
    shell::set_developer_mode(&app, mode).map_err(text)
}

#[tauri::command]
pub async fn ui_set_preferences(app: AppHandle, preferences: Preferences) -> Reply {
    // Called from the tabs, so the mouse is on them.
    shell::set_preferences(&app, preferences, true).map_err(text)
}

#[tauri::command]
pub async fn ui_reveal_tabs(app: AppHandle, visible: bool) -> Reply {
    shell::reveal_tabs(&app, visible).map_err(text)
}
