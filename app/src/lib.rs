mod actions;
#[cfg(unix)]
mod agents;
mod bridge;
#[cfg(target_os = "macos")]
#[cfg_attr(feature = "selftest", allow(dead_code))]
mod browser;
mod commands;
mod downloads;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod menu_bar;
mod reader;
#[cfg(unix)]
mod relay;
#[cfg(feature = "selftest")]
mod selftest;
mod shell;
mod store;
mod tab_menu;

use client_core::is_web_link;
use tauri::{AppHandle, Manager, RunEvent};
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_notification::NotificationExt;

/// Links and clicks on notifications, which arrive from outside the window.
fn listen(app: &AppHandle) -> tauri::Result<()> {
    // Without an installer nobody has told the system about our links.
    #[cfg(all(
        debug_assertions,
        not(feature = "selftest"),
        any(windows, target_os = "linux")
    ))]
    let _ = app.deep_link().register_all();

    let follow = |app: &AppHandle, links: Vec<url::Url>| {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let (web, ours): (Vec<_>, Vec<_>) = links.into_iter().partition(is_web_link);
            // One link of ours, one tab: a page cannot open many at once. Web links
            // come from programs, and losing one would be worse.
            for link in web.iter().chain(ours.first()) {
                let _ = shell::follow_link(&app, link);
            }
        });
    };
    if let Ok(Some(links)) = app.deep_link().get_current() {
        follow(app, links);
    }
    let handle = app.clone();
    app.deep_link()
        .on_open_url(move |event| follow(&handle, event.urls()));

    let handle = app.clone();
    let _ = app.notification().on_action(move |action| {
        let id = action.notification().map(|notification| notification.id());
        let Some(id) = id.filter(|_| action.action_id() == "tap") else {
            return;
        };
        let app = handle.clone();
        tauri::async_runtime::spawn_blocking(move || shell::answer_notification(&app, id));
    });
    Ok(())
}

/// What `ohdoo mcp` does, instead of opening the app.
pub fn relay() -> std::process::ExitCode {
    #[cfg(unix)]
    return relay::run();
    #[cfg(not(unix))]
    {
        eprintln!("Ohdoo does not connect with AI agents on Windows yet.");
        std::process::ExitCode::FAILURE
    }
}

pub fn run() {
    let builder = tauri::Builder::default();
    // A link starts a second copy there, which hands it to this one and leaves.
    // It has to be the first plugin. macOS does this by itself.
    #[cfg(not(any(target_os = "macos", feature = "selftest")))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
        let _ = shell::come_forward(app);
    }));
    let builder = builder
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_notification::init())
        // By default it catches clicks on new-window links in every page and sends
        // them to a command that pages may not call, so the link does nothing.
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            commands::ui_state,
            commands::ui_add_instance,
            commands::ui_remove_instance,
            commands::ui_change_instance,
            commands::ui_move_instance,
            commands::ui_open_tab,
            commands::ui_activate_tab,
            commands::ui_close_tab,
            commands::ui_move_tab,
            commands::ui_show_tab_menu,
            commands::ui_reopen_tab,
            commands::ui_show,
            commands::ui_find_in_page,
            commands::ui_stop_finding,
            commands::ui_open_favorite,
            commands::ui_remove_favorite,
            commands::ui_read_record,
            commands::ui_copy_for_agent,
            commands::ui_show_download,
            commands::ui_set_developer_mode,
            commands::ui_set_preferences,
            commands::ui_reveal_tabs,
            bridge::bridge_notify,
            bridge::bridge_open,
            bridge::bridge_focus,
            bridge::bridge_print,
            actions::shortcut,
        ])
        .manage(tab_menu::TabMenu::default())
        .on_menu_event(|app, event| tab_menu::chosen(app, event.id().as_ref()))
        .setup(|app| {
            #[cfg(unix)]
            app.manage(agents::Agents::default());
            shell::start(app.handle())?;
            #[cfg(all(target_os = "macos", not(feature = "selftest")))]
            browser::remember(app.handle());
            listen(app.handle())?;
            #[cfg(feature = "selftest")]
            selftest::start(app.handle().clone());
            Ok(())
        });
    #[cfg(target_os = "macos")]
    let builder = builder
        .manage(menu_bar::MenuBar::default())
        .menu(macos::menu)
        .on_menu_event(|app, event| {
            actions::from_menu(app, event.id().as_ref());
            menu_bar::chosen(app, event.id().as_ref());
        });

    builder
        .build(tauri::generate_context!())
        .expect("the app could not start")
        .run(|app, event| {
            // A click on its icon, or opening it again, brings the window back.
            #[cfg(target_os = "macos")]
            if matches!(event, RunEvent::Reopen { .. }) {
                let _ = shell::come_forward(app);
            }
            if matches!(event, RunEvent::Exit) {
                app.state::<shell::Shell>().save_session();
                tab_menu::leave(app);
            }
        });
}
