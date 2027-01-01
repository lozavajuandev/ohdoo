fn main() {
    // Declaring the commands turns them into permissions: a page can only call
    // the ones that a capability grants to it.
    let manifest = tauri_build::AppManifest::new().commands(&[
        "ui_state",
        "ui_add_instance",
        "ui_remove_instance",
        "ui_change_instance",
        "ui_move_instance",
        "ui_open_tab",
        "ui_activate_tab",
        "ui_close_tab",
        "ui_renew_tab",
        "ui_move_tab",
        "ui_show_tab_menu",
        "ui_reopen_tab",
        "ui_show",
        "ui_find_in_page",
        "ui_stop_finding",
        "ui_open_favorite",
        "ui_remove_favorite",
        "ui_read_record",
        "ui_copy_for_agent",
        "ui_show_download",
        "ui_set_developer_mode",
        "ui_set_preferences",
        "ui_reveal_tabs",
        "bridge_notify",
        "bridge_open",
        "bridge_focus",
        "bridge_print",
        "shortcut",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("failed to prepare the app");
}
