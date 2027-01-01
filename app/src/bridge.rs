//! The commands an Odoo page can call, besides the shortcuts in `actions.rs`. Treat every argument as hostile:
//! the page may run third-party code.

use client_core::{Decision, Frame, Instance, InstanceId, TabId, decide};
use serde::Serialize;
use tauri::{Emitter, Manager, Webview};
use tauri_plugin_notification::NotificationExt;
use url::Url;

use crate::shell::{self, Request, Shell};

const MAX_TITLE: usize = 120;
const MAX_BODY: usize = 350;

#[derive(Clone, Serialize)]
pub struct Notified {
    /// None when the watcher of the instance heard it.
    pub tab: Option<TabId>,
    pub instance: InstanceId,
    pub title: String,
    pub body: String,
}

#[tauri::command]
pub async fn bridge_notify(webview: Webview, title: String, body: String) -> Result<(), String> {
    let (tab, instance) = notifier(&webview)?;
    let title = clean(&title, MAX_TITLE);
    let body = clean(&body, MAX_BODY);
    let app = webview.app_handle();
    let _ = app.emit_to(
        shell::UI,
        "notified",
        Notified {
            tab,
            instance: instance.id,
            title: title.clone(),
            body: body.clone(),
        },
    );
    app.notification()
        .builder()
        .id(shell::note(app, tab, instance.id))
        // The instance name says who is talking; the page cannot hide it.
        .title(format!("{title} · {}", instance.name))
        .body(body)
        .show()
        .map_err(|error| error.to_string())
}

/// Replaces `window.open`: another page of the instance becomes a tab, the rest
/// goes to the browser.
#[tauri::command]
pub async fn bridge_open(webview: Webview, url: Url) -> Result<(), String> {
    let (_, instance) = sender(&webview, Request::Open)?;
    let app = webview.app_handle();
    match decide(&instance, &url, Frame::Main) {
        Decision::Allow if instance.owns(&url) => shell::open_tab(app, instance.id, url)
            .map(|_| ())
            .map_err(|error| error.to_string()),
        Decision::Allow | Decision::OpenExternally => {
            shell::open_externally(app, &url);
            Ok(())
        }
        Decision::Block => Err("blocked".into()),
    }
}

/// The page got the keyboard. With two tabs side by side, that makes it the active
/// one; the worst a page can do by lying is that, to its own neighbour.
#[tauri::command]
pub async fn bridge_focus(webview: Webview) -> Result<(), String> {
    let (tab, _) = sender(&webview, Request::Focus)?;
    let done = shell::focused(webview.app_handle(), tab).await;
    done.map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn bridge_print(webview: Webview) -> Result<(), String> {
    sender(&webview, Request::Open)?;
    webview.print().map_err(|error| error.to_string())
}

/// Who is calling, checked against our own records rather than the page's word.
pub fn sender(webview: &Webview, request: Request) -> Result<(TabId, Instance), String> {
    let shell = webview.state::<Shell>();
    let (tab, instance) = shell.tab_of(webview.label()).ok_or("not a tab")?;
    at_home(webview, &instance)?;
    if !shell.allows(tab, request) {
        return Err("too many requests".into());
    }
    Ok((tab, instance))
}

/// The same for a notification, the one thing that the watcher of an instance
/// may send too. That one has no tab.
fn notifier(webview: &Webview) -> Result<(Option<TabId>, Instance), String> {
    let shell = webview.state::<Shell>();
    let Some(instance) = shell.watched_by(webview.label()) else {
        let (tab, instance) = sender(webview, Request::Notify)?;
        return Ok((Some(tab), instance));
    };
    at_home(webview, &instance)?;
    if !shell.lets_watcher_notify(instance.id) {
        return Err("too many requests".into());
    }
    Ok((None, instance))
}

/// A page that went elsewhere, to sign in for example, does not speak for the
/// instance.
fn at_home(webview: &Webview, instance: &Instance) -> Result<(), String> {
    let url = webview.url().map_err(|error| error.to_string())?;
    if instance.owns(&url) {
        Ok(())
    } else {
        Err("the page is not part of the instance".into())
    }
}

fn clean(text: &str, max: usize) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect();
    text.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::clean;

    #[test]
    fn cleans_text_from_the_page() {
        assert_eq!(clean(" a\nb\u{7}c ", 10), "a b c");
        assert_eq!(clean("ñandú", 3), "ñan");
    }
}
