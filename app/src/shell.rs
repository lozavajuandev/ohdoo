//! The window and its webviews: one for our interface and one per tab.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use client_core::{
    AddressError, Area, Changes, Cover, Decision, DeveloperMode, EDGE, Favorite, Favorites, Frame,
    GLIDE, Instance, InstanceId, Keeps, Kind, Preferences, RateLimiter, Rest, SEEK, SavedTab,
    Session, Tab, TabId, Tabs, Zoom,
    agents::Log,
    arrange, corner, decide, for_new_tab, give_colors, glide, has_credentials, is_inside,
    is_openable_externally, is_web_link, linked_page, move_instance, plain_title,
    record::{self, Shown},
    wants_tabs, watches_cursor,
};
use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Rect, Webview, WebviewBuilder,
    WebviewUrl, Window, WindowEvent,
    ipc::CapabilityBuilder,
    webview::{
        DownloadEvent, NewWindowResponse, PageLoadEvent, PermissionKind, PermissionResponse,
    },
    window::WindowBuilder,
};
use tokio::sync::{Notify, oneshot};
use url::Url;

use crate::{downloads::Downloads, reader, store};

pub const WINDOW: &str = "main";
pub const UI: &str = "ui";
/// The box to find a text, which lies over the page.
pub const SEEKER: &str = "seek";
/// Elsewhere a page is always above our interface, so it makes room instead.
const FLOATING: bool = cfg!(target_os = "macos");
const BRIDGE: &str = include_str!("../../bridge/bridge.js");
#[cfg(not(target_os = "macos"))]
const SHORTCUTS: &str = include_str!("../../bridge/shortcuts.js");
#[cfg(windows)]
const HARD_RELOAD: &str = include_str!("../../bridge/hard-reload.js");
/// Asks a page whether closing it would lose something.
const BUSY: &str = include_str!("../../bridge/busy.js");
/// Finds a text in a page and marks it.
const FIND: &str = include_str!("../../bridge/find.js");
/// Draws the kind of its instance on a page.
const MARK: &str = include_str!("../../bridge/mark.js");
/// How long a page has to say whether it would lose something.
const PATIENCE: Duration = Duration::from_secs(5);
/// What `web.layout` of Odoo leaves in every page it makes.
const DEVELOPER_MODE: &str = "typeof window.odoo?.debug === 'string' ? odoo.debug : null";
/// Whether a page is one of Odoo, by the same sign. What a proxy answers while the
/// server is down is not, and neither is a page that never loaded.
const OF_ODOO: &str = "typeof window.odoo?.debug === 'string'";

const SLEEP_AFTER: Duration = Duration::from_secs(15 * 60);
/// A page that takes this many bytes of memory is heavy, and does not wait that long.
const HEAVY: u64 = 700 * 1024 * 1024;
/// Long enough to go to another tab and come back without finding it asleep.
const HEAVY_SLEEP_AFTER: Duration = Duration::from_secs(60);
/// How many bytes all the pages may take together: with the rest of the app that
/// is about one gigabyte.
const BUDGET: u64 = 700 * 1024 * 1024;
/// When they take more, the tabs that nobody has looked at for this long go.
const BUDGET_GRACE: Duration = Duration::from_secs(5 * 60);
/// About what a watcher takes: from 90 to 160 MB with Odoo 19. The last page of
/// an instance gives back that much less, because a watcher listens in its place.
const WATCHER_TAKES: u64 = 150 * 1024 * 1024;
/// Once nobody has seen the window for this long, nobody is looking at the tabs in
/// sight either, and they can go like the others to free memory.
const AWAY: Duration = Duration::from_secs(5 * 60);
/// How large a watcher is, whatever the window measures. Odoo sends no
/// notification from a page as narrow as a phone.
const WATCHER: (f64, f64) = (1024.0, 768.0);
/// Where a watcher listens: the client of Odoo in every version. The root of an
/// instance can be its website, and no message arrives there.
const WATCHED: &str = "web";
/// How long a watcher has to load before anybody asks whether it did.
const WATCHER_SETTLE: Duration = Duration::from_secs(60);
/// About one screen refresh.
const FRAME: Duration = Duration::from_millis(16);
/// Where the app watches the cursor, hidden tabs leave nothing in sight and
/// the page takes the whole window. WebKitGTK on Wayland cannot tell where the
/// cursor is, so on Linux an edge of them stays for the mouse to touch.
const WATCH_CURSOR: bool = cfg!(not(target_os = "linux"));
const HIDDEN_EDGE: f64 = if WATCH_CURSOR { 0.0 } else { EDGE };
/// How often to look where the cursor is while the tabs are hidden.
const WATCH: Duration = Duration::from_millis(40);
/// How long to wait at most while there is nothing to look for. Whatever changes
/// that says so, and this is for the day that something forgets: without the tabs
/// the person has little else to bring them out with.
const WATCH_AGAIN: Duration = Duration::from_secs(5);
/// A cursor that slips off the tabs for less than this does not hide them.
const LEAVE: Duration = Duration::from_millis(300);

pub struct Shell {
    state: Mutex<State>,
    pub folder: PathBuf,
    changed: Notify,
    /// Wakes whoever watches the cursor: the tabs, what is in front or who has the
    /// keyboard may be different now.
    look: Notify,
    /// Held by whoever puts the watchers in order: two at once would give an
    /// instance two of them.
    watching: Mutex<()>,
    /// Held by whoever makes the box to find a text: two at once would make two.
    seeking: Mutex<()>,
}

/// What the window shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    /// The active tab, or the instances when there is none.
    #[default]
    Page,
    Instances,
    Downloads,
    Finder,
    /// The fields of a record, alone or next to those of its copy.
    Record,
}

/// The record that the person asked about.
#[derive(Clone, Debug, Serialize)]
pub struct Inspected {
    pub instance: InstanceId,
    /// `None` if the page showed none.
    pub record: Option<Shown>,
    /// The instance to compare it with.
    pub with: Option<InstanceId>,
    /// Changes each time, so that asking again reads it again.
    pub ask: u32,
}

#[derive(Default)]
struct State {
    instances: Vec<Instance>,
    tabs: Tabs,
    view: View,
    downloads: Downloads,
    favorites: Favorites,
    preferences: Preferences,
    /// Hidden tabs are out because the mouse is on them.
    revealed: bool,
    window_buttons: bool,
    /// The tab whose page the person is looking for a text in.
    finding: Option<TabId>,
    /// How many times they asked to, so that asking again goes back to the field.
    finds: u32,
    inspected: Option<Inspected>,
    /// How many times a page in sight said that it got the keyboard.
    arrivals: u32,
    /// Where our interface and the page were put last, in that order.
    placed: Option<(Area, Area)>,
    /// Set while they move from there to where they go.
    glide: Option<Glide>,
    limits: HashMap<TabId, Limits>,
    /// Tabs that have not shown any page yet.
    blank: HashSet<TabId>,
    /// The instances whose tabs all sleep, each with the page that listens for it.
    watchers: BTreeMap<InstanceId, Watcher>,
    /// While the tabs of the last run come back. Until one of each instance wakes,
    /// they all look as if nobody listened for them.
    restoring: bool,
    /// Which tab each notification came from, the latest last. A watcher has none.
    notices: VecDeque<(i32, Option<TabId>, InstanceId)>,
    badge: u32,
    agents: Agents,
    /// Since when nobody can see the window: the app is hidden, the window is
    /// minimized or covered, or the screen is locked. Only macOS says it, so
    /// elsewhere somebody always can.
    unseen: Option<Instant>,
    #[cfg(target_os = "macos")]
    hidden: Hidden,
}

/// What the person sees of the AI agents they connected.
#[derive(Clone, Default, Serialize)]
pub struct Agents {
    asked: Log<InstanceId>,
    /// The app could not make the socket where they ask.
    out: bool,
}

/// How long after the system uncovers the hidden app the link may follow.
#[cfg(target_os = "macos")]
const UNCOVERED: Duration = Duration::from_secs(1);

/// Whether the person hid the app. The system uncovers it to hand over a link,
/// which looks the same as the person coming back, only that the link follows.
#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, Default)]
enum Hidden {
    #[default]
    No,
    Yes,
    Until(Instant),
}

#[cfg(target_os = "macos")]
impl Hidden {
    fn uncover(&mut self, now: Instant) {
        if matches!(self, Self::Yes) {
            *self = Self::Until(now);
        }
    }

    fn was_until(self, now: Instant) -> bool {
        match self {
            Self::No => false,
            Self::Yes => true,
            Self::Until(then) => now.duration_since(then) < UNCOVERED,
        }
    }
}

#[derive(Clone, Copy)]
struct Glide {
    from: (Area, Area),
    started: Instant,
}

struct Limits {
    notify: RateLimiter,
    open: RateLimiter,
    focus: RateLimiter,
    shortcut: RateLimiter,
}

/// A page of Odoo out of sight, which receives the messages of an instance
/// while none of its tabs has a page to do it.
struct Watcher {
    /// What its page says in its title, where Odoo counts the unread messages.
    title: String,
    notify: RateLimiter,
    /// When it got its page.
    since: Instant,
}

/// Why a page closes and leaves its tab asleep.
#[derive(Clone, Copy)]
enum Why {
    /// The person wants it.
    Asked,
    /// Nobody has looked at it for this long.
    Idle(Duration),
    /// The pages take too much memory, and nobody has looked at it for `grace`.
    /// Once nobody has seen the window for `away`, a tab in sight goes too.
    Memory { grace: Duration, away: Duration },
}

/// How often a page may show a notification, be it of a tab or a watcher.
fn notify_limit() -> RateLimiter {
    RateLimiter::new(5, Duration::from_secs(2))
}

#[derive(Clone, Copy)]
pub enum Request {
    Notify,
    Open,
    Focus,
    Shortcut,
}

#[derive(Clone, Serialize)]
pub struct Snapshot {
    pub instances: Vec<Instance>,
    /// Unread messages of the instances that have any.
    pub unread: BTreeMap<InstanceId, u32>,
    pub tabs: Vec<Tab>,
    pub active: Option<TabId>,
    /// The tabs whose page shows, from left to right: the active one, alone or with
    /// the one at its side.
    pub in_sight: Vec<TabId>,
    /// All tabs, the last one used first.
    pub recent: Vec<TabId>,
    pub closed: Vec<SavedTab>,
    pub favorites: Vec<Favorite>,
    /// The tabs that show one of them.
    pub starred: Vec<TabId>,
    pub view: View,
    pub downloads: Downloads,
    pub preferences: Preferences,
    /// Hidden tabs are out because the mouse is on them.
    pub revealed: bool,
    /// Set while the box to find a text shows. It changes when the person asks for
    /// it again.
    pub finding: Option<u32>,
    pub inspected: Option<Inspected>,
    /// `None` where they cannot connect.
    pub agents: Option<Agents>,
    /// The window buttons of macOS sit on top of our interface.
    pub window_buttons: bool,
}

impl State {
    fn favorite_of(&self, tab: &Tab) -> bool {
        let mut favorites = self.favorites.list().iter();
        favorites.any(|one| one.is(tab.instance, &tab.url))
    }

    /// What each watcher says in its title.
    fn heard(&self) -> impl Iterator<Item = (InstanceId, &str)> {
        let watchers = self.watchers.iter();
        watchers.map(|(instance, watcher)| (*instance, watcher.title.as_str()))
    }

    /// Whether the window went out of sight again. It had been out of sight since
    /// `since` when it showed for a moment that nobody saw, so the time goes on
    /// counting from then.
    #[cfg(target_os = "macos")]
    fn was_a_glimpse(&mut self, since: Instant) -> bool {
        let Some(again) = &mut self.unseen else {
            return false;
        };
        // The oldest one, when two links come one right after the other.
        *again = since.min(*again);
        true
    }

    /// What keeps a tab awake now, when that is why it would sleep.
    fn keeps(&self, why: Why) -> Keeps {
        match why {
            Why::Asked => Keeps::Sight,
            Why::Idle(_) => Keeps::SightOrInstance,
            Why::Memory { away, .. } => {
                let unseen = self.unseen.is_some_and(|since| since.elapsed() >= away);
                if unseen { Keeps::Nothing } else { Keeps::Sight }
            }
        }
    }

    /// The tabs that may sleep now for this reason, the most forgotten first. The
    /// person names the one they want, so none goes by itself for that.
    fn idle(&self, why: Why) -> Vec<TabId> {
        let limit = match why {
            Why::Asked => return Vec::new(),
            Why::Idle(limit) => limit,
            Why::Memory { grace, .. } => grace,
        };
        self.tabs.idle(Instant::now(), limit, self.keeps(why))
    }

    /// Whether a tab may still sleep for this reason. Its page took a while to say
    /// whether it would lose something, and the person may have come back to the
    /// window, gone to the tab or pinned it meanwhile.
    fn may_sleep(&self, id: TabId, why: Why) -> bool {
        matches!(why, Why::Asked) || self.idle(why).contains(&id)
    }
}

impl Shell {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn snapshot(&self) -> Snapshot {
        let state = self.lock();
        let active = state.tabs.active();
        let finding = active.is_some() && state.finding == active && state.view == View::Page;
        Snapshot {
            instances: state.instances.clone(),
            unread: state.tabs.unread_by_instance(state.heard()),
            tabs: state.tabs.list().to_vec(),
            active,
            in_sight: state.tabs.in_sight(),
            recent: state.tabs.recent(),
            closed: state.tabs.closed().cloned().collect(),
            favorites: state.favorites.list().to_vec(),
            starred: {
                let tabs = state.tabs.list().iter();
                let starred = tabs.filter(|tab| state.favorite_of(tab));
                starred.map(|tab| tab.id).collect()
            },
            view: match state.view {
                View::Page if active.is_none() => View::Instances,
                view => view,
            },
            downloads: state.downloads.clone(),
            preferences: state.preferences,
            revealed: state.revealed,
            finding: finding.then_some(state.finds),
            inspected: state.inspected.clone(),
            agents: cfg!(unix).then(|| state.agents.clone()),
            window_buttons: state.window_buttons,
        }
    }

    fn save_instances(&self, state: &State) -> std::io::Result<()> {
        store::save(&self.folder.join("instances.json"), &state.instances)
    }

    fn save_favorites(&self, state: &State) -> std::io::Result<()> {
        store::save(&self.folder.join("favorites.json"), &state.favorites)
    }

    pub fn session(&self) -> Session {
        self.lock().tabs.session()
    }

    /// The addresses may contain access tokens, like a browser's own history.
    pub fn save_session(&self) {
        // The self-test shares the folder with the app of whoever runs it.
        if cfg!(not(feature = "selftest")) {
            let _ = store::save(&self.folder.join("session.json"), &self.session());
        }
    }

    #[cfg(feature = "selftest")]
    pub fn badge(&self) -> u32 {
        self.lock().badge
    }

    /// The number of the notification that came last.
    #[cfg(feature = "selftest")]
    pub fn last_notice(&self) -> Option<i32> {
        self.lock().notices.back().map(|(id, ..)| *id)
    }

    /// For how long nobody has seen the window, if nobody can now.
    #[cfg(all(feature = "selftest", target_os = "macos"))]
    pub fn unseen(&self) -> Option<Duration> {
        self.lock().unseen.map(|since| since.elapsed())
    }

    /// The file of a finished download.
    pub fn downloaded_file(&self, id: u32) -> Option<PathBuf> {
        self.lock().downloads.file(id)
    }

    pub fn instance(&self, id: InstanceId) -> Option<Instance> {
        let state = self.lock();
        state.instances.iter().find(|i| i.id == id).cloned()
    }

    pub fn tab_of(&self, label: &str) -> Option<(TabId, Instance)> {
        let state = self.lock();
        let tab = state
            .tabs
            .list()
            .iter()
            .find(|tab| tab_label(tab) == label)?;
        let instance = state.instances.iter().find(|i| i.id == tab.instance)?;
        Some((tab.id, instance.clone()))
    }

    /// The instance that a watcher listens for, if the label is of one that we
    /// opened and still want.
    pub fn watched_by(&self, label: &str) -> Option<Instance> {
        let state = self.lock();
        let mut watched = state.watchers.keys();
        let id = watched.find(|id| watcher_label(**id) == label)?;
        state.instances.iter().find(|one| one.id == *id).cloned()
    }

    /// Whether the watcher of an instance may show one more notification.
    pub fn lets_watcher_notify(&self, instance: InstanceId) -> bool {
        let mut state = self.lock();
        let watcher = state.watchers.get_mut(&instance);
        watcher.is_some_and(|watcher| watcher.notify.allow(Instant::now()))
    }

    pub fn allows(&self, tab: TabId, request: Request) -> bool {
        let mut state = self.lock();
        let limits = state.limits.entry(tab).or_insert_with(|| Limits {
            notify: notify_limit(),
            open: RateLimiter::new(5, Duration::from_secs(1)),
            focus: RateLimiter::new(20, Duration::from_millis(50)),
            // Holding Ctrl+Tab repeats the key.
            shortcut: RateLimiter::new(20, Duration::from_millis(50)),
        });
        match request {
            Request::Notify => &mut limits.notify,
            Request::Open => &mut limits.open,
            Request::Focus => &mut limits.focus,
            Request::Shortcut => &mut limits.shortcut,
        }
        .allow(Instant::now())
    }

    /// Whether a tab can sleep, and whether closing the others or the ones after
    /// it would do something.
    pub fn menu_state(&self, id: TabId) -> (Rest, bool, bool) {
        let tabs = &self.lock().tabs;
        let some = |after| !tabs.closable(id, after).is_empty();
        (tabs.rest(id), some(false), some(true))
    }

    pub fn active_tab(&self) -> Option<TabId> {
        self.lock().tabs.active()
    }
}

fn tab_label(tab: &Tab) -> String {
    format!("tab-{}-{}-{}", tab.instance, tab.id, tab.page)
}

pub fn watcher_label(instance: InstanceId) -> String {
    // Not `tab-…`: those may call more of the app.
    format!("watch-{instance}")
}

pub fn start(app: &AppHandle) -> tauri::Result<()> {
    let folder = app.path().app_config_dir()?;
    let mut instances: Vec<Instance> = store::load(&folder.join("instances.json"))?;
    give_colors(&mut instances);
    // Damaged preferences are not worth refusing to start.
    let preferences = store::load(&folder.join("preferences.json")).unwrap_or_default();
    let mut favorites: Favorites = store::load(&folder.join("favorites.json")).unwrap_or_default();
    favorites.keep(&instances);
    for instance in &instances {
        grant_bridge(app, instance)?;
    }
    app.manage(Shell {
        state: Mutex::new(State {
            instances,
            favorites,
            preferences,
            ..State::default()
        }),
        folder,
        changed: Notify::new(),
        look: Notify::new(),
        watching: Mutex::new(()),
        seeking: Mutex::new(()),
    });

    tauri::async_runtime::spawn(forget_orphans(app.clone()));
    tauri::async_runtime::spawn(keep_session(app.clone()));
    // The self-test rests the tabs by itself, with its own limits, and the ones of
    // every day would undo what it measures.
    if cfg!(not(feature = "selftest")) {
        tauri::async_runtime::spawn(rest_idle_tabs(app.clone()));
    }
    app.manage(reader::Readers::default());
    tauri::async_runtime::spawn(reader::tidy(app.clone()));
    #[cfg(unix)]
    crate::agents::update(app);
    // The self-test brings the tabs out by itself, with the cursor anywhere,
    // and the watcher would hide them while it measures.
    if WATCH_CURSOR && cfg!(not(feature = "selftest")) {
        tauri::async_runtime::spawn(watch_cursor(app.clone()));
    }

    // On macOS the content reaches the top edge and the tabs share the title bar.
    let configs = &app.config().app.windows;
    let config = configs.first().ok_or(tauri::Error::WindowNotFound)?;
    let window = WindowBuilder::from_config(app, config)?;
    // Nobody asked for the window yet when the session of the person starts.
    #[cfg(target_os = "macos")]
    let quiet = crate::macos::started_at_login();
    #[cfg(target_os = "macos")]
    let window = window.visible(!quiet);
    let window = window.build()?;
    let ui = window.add_child(
        own_webview(UI, "index.html"),
        LogicalPosition::new(0.0, 0.0),
        LogicalSize::new(1280.0, 800.0),
    )?;
    // Only macOS waits for somebody to ask for the box to find a text. There it
    // takes a moment to make; elsewhere nobody has measured it, and what the person
    // types meanwhile would go to the page.
    #[cfg(not(target_os = "macos"))]
    seeker(app)?.hide()?;
    #[cfg(target_os = "macos")]
    {
        ui.with_webview(|platform| crate::macos::install(&platform))?;
        let handle = app.clone();
        crate::macos::watch_sight(&window, move |seen| set_seen(&handle, seen));
    }
    let _ = &ui;

    let handle = app.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
            let _ = place_all(&handle);
        }
        // Tauri ends the app with its last window, and the messages of Odoo with
        // it. On macOS closing a window leaves the app running; Cmd+Q ends it.
        // Hiding the app, not the window, lets the Dock and Cmd+Tab bring it back.
        #[cfg(target_os = "macos")]
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            let _ = hide(&handle);
        }
        WindowEvent::Focused(_focused) => {
            let shell = handle.state::<Shell>();
            // Hidden tabs come out only in the window that has the keyboard.
            shell.look.notify_one();
            #[cfg(target_os = "macos")]
            match _focused {
                true => shell.lock().hidden.uncover(Instant::now()),
                false => notice_hiding(&handle),
            }
        }
        _ => {}
    });
    layout(app)?;
    #[cfg(target_os = "macos")]
    {
        crate::macos::check_login(app);
        if quiet {
            hide(app)?;
            // A hidden app keeps its windows out of sight, and they come back with it,
            // from the Dock or with Cmd+Tab.
            window.show()?;
        }
    }

    #[cfg(not(feature = "selftest"))]
    {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let file = app.state::<Shell>().folder.join("session.json");
            restore(&app, store::load(&file).unwrap_or_default())
        });
    }
    Ok(())
}

/// A webview with a page of ours, which goes nowhere else.
fn own_webview(label: &str, page: &str) -> WebviewBuilder<tauri::Wry> {
    let builder = WebviewBuilder::new(label, WebviewUrl::App(page.into()))
        .accept_first_mouse(true)
        .on_navigation(|url| url.scheme() == "tauri" || url.host_str() == Some("tauri.localhost"));
    #[cfg(not(target_os = "macos"))]
    let builder = builder.initialization_script(SHORTCUTS);
    builder
}

/// Brings back the tabs of an earlier run. Only the active one loads, plus one
/// for each other instance so that its messages arrive.
pub fn restore(app: &AppHandle, session: Session) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    {
        let mut state = shell.lock();
        let State {
            tabs,
            instances,
            restoring,
            ..
        } = &mut *state;
        tabs.restore(session, instances);
        // A link can open a tab in the meantime, and would give a watcher to each
        // instance that still waits for its turn.
        *restoring = true;
    }
    let woken = wake_restored(app);
    shell.lock().restoring = false;
    keep_watch(app);
    woken?;
    layout(app)
}

fn wake_restored(app: &AppHandle) -> tauri::Result<()> {
    wake_in_sight(app)?;
    layout(app)?;
    let unattended = app.state::<Shell>().lock().tabs.unattended();
    for tab in unattended {
        wake(app, tab)?;
    }
    Ok(())
}

/// Writes the session a moment after it changes, not on every change.
async fn keep_session(app: AppHandle) {
    let shell = app.state::<Shell>();
    let mut saved = None;
    loop {
        shell.changed.notified().await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let session = shell.session();
        if saved.as_ref() != Some(&session) {
            shell.save_session();
            saved = Some(session);
        }
    }
}

/// Brings hidden tabs out when the cursor touches the edge of the window, and
/// hides them again when it leaves them. Our interface also hides them when
/// the mouse leaves it, but nothing of it is in sight to bring them out. While
/// there is nothing to look for, it waits until something changes and hardly
/// looks.
async fn watch_cursor(app: AppHandle) {
    let shell = app.state::<Shell>();
    let mut away_since = None;
    loop {
        let (preferences, page, revealed) = {
            let state = shell.lock();
            let page = state.view == View::Page && state.tabs.active().is_some();
            (state.preferences, page, state.revealed)
        };
        let window = window(&app).ok();
        let focused = || {
            let window = window.as_ref();
            window.is_some_and(|window| window.is_focused().unwrap_or(false))
        };
        if !watches_cursor(preferences.tabs_hidden, page, revealed, focused) {
            away_since = None;
            let _ = tokio::time::timeout(WATCH_AGAIN, shell.look.notified()).await;
            continue;
        }
        let at = window.and_then(|window| cursor(&window).ok().flatten());
        let wanted = wants_tabs(preferences.tabs_side, revealed, at);
        if !revealed {
            if wanted {
                let _ = reveal_tabs(&app, true);
            }
        } else if wanted {
            away_since = None;
        } else if away_since.get_or_insert_with(Instant::now).elapsed() >= LEAVE {
            away_since = None;
            let _ = reveal_tabs(&app, false);
        }
        tokio::time::sleep(WATCH).await;
    }
}

/// Where the cursor is in the window, in logical pixels, or `None` outside it.
fn cursor(window: &Window) -> tauri::Result<Option<(f64, f64)>> {
    let scale = window.scale_factor()?;
    let cursor = window.cursor_position()?;
    let origin = window.inner_position()?;
    let size = window.inner_size()?;
    let x = cursor.x - f64::from(origin.x);
    let y = cursor.y - f64::from(origin.y);
    let inside =
        (0.0..f64::from(size.width)).contains(&x) && (0.0..f64::from(size.height)).contains(&y);
    Ok(inside.then_some((x / scale, y / scale)))
}

async fn rest_idle_tabs(app: AppHandle) {
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        rest(&app, SLEEP_AFTER).await;
        rest_heavy(&app, HEAVY, HEAVY_SLEEP_AFTER, AWAY).await;
        let (budget, grace) = allowance(memory_pressure());
        rest_to_fit(&app, budget, grace, AWAY).await;
        tend_watchers(&app, HEAVY, WATCHER_SETTLE).await;
    }
}

/// How many bytes the pages may take together, and how long a tab must have been
/// out of sight to go when they take more. A system that runs short of memory
/// needs all that the pages can give back, and sooner when it is critical, at 4,
/// than when it only warns, at 2: many computers warn for hours.
fn allowance(pressure: i32) -> (u64, Duration) {
    match pressure {
        4.. => (0, HEAVY_SLEEP_AFTER),
        2.. => (0, BUDGET_GRACE),
        _ => (BUDGET, BUDGET_GRACE),
    }
}

/// How short of memory the system says it runs, 1 being not at all.
#[cfg(target_os = "macos")]
fn memory_pressure() -> i32 {
    crate::macos::memory_pressure().unwrap_or(1)
}

/// Only macOS weighs the pages, so elsewhere there is nothing to give back.
#[cfg(not(target_os = "macos"))]
fn memory_pressure() -> i32 {
    1
}

/// Closes the pages nobody has looked at for `limit`. Their tabs stay.
pub async fn rest(app: &AppHandle, limit: Duration) {
    let why = Why::Idle(limit);
    let idle = app.state::<Shell>().lock().idle(why);
    rest_tabs(app, idle, why).await;
}

/// Weighs the pages and closes the ones of `ceiling` bytes or more that nobody has
/// looked at for `grace`: one of them can take more memory than all the others
/// together. A heavy one that stays says so on its tab. Once nobody has seen the
/// window for `away`, the one in sight goes too.
pub async fn rest_heavy(app: &AppHandle, ceiling: u64, grace: Duration, away: Duration) {
    let why = Why::Memory { grace, away };
    let weights = weights(app).await;
    let (marked, heavy) = {
        let shell = app.state::<Shell>();
        let mut state = shell.lock();
        let marked = state.tabs.weigh(&weights, ceiling);
        let keeps = state.keeps(why);
        (marked, state.tabs.heavy(Instant::now(), grace, keeps))
    };
    // Not every minute: only when a tab has something else to show.
    if marked {
        changed(app);
    }
    rest_tabs(app, heavy, why).await;
}

/// Closes the pages that nobody has looked at for `grace`, the most forgotten
/// first, until the pages of the tabs and of the watchers take `budget` bytes or
/// less together: several of a middle size add up to more than a heavy one. The
/// last page of an instance goes at the end and only if it is large, because its
/// watcher takes back part of what it frees. Once nobody has seen the window for
/// `away`, the ones in sight are as any other.
pub async fn rest_to_fit(app: &AppHandle, budget: u64, grace: Duration, away: Duration) {
    let why = Why::Memory { grace, away };
    let weights = weights(app).await;
    let tabs = weights
        .values()
        .fold(0_u64, |sum, one| sum.saturating_add(*one));
    let mut taken = tabs.saturating_add(watchers_weight(app).await);
    let idle = app.state::<Shell>().lock().idle(why);
    // First the ones that leave another page of their instance awake.
    for last in [false, true] {
        for id in &idle {
            if taken <= budget {
                return;
            }
            // A page that nobody could weigh gives nothing back that counts here.
            let Some(weight) = weights.get(id) else {
                continue;
            };
            // As it is now: the one before may have left this one alone.
            let is_last = app.state::<Shell>().lock().tabs.is_last_awake(*id);
            let Some(freed) = freed(*weight, is_last).filter(|_| is_last == last) else {
                continue;
            };
            if rest_tab(app, *id, why).await {
                // Weighing again would count a page that is still closing.
                taken = taken.saturating_sub(freed);
            }
        }
    }
}

/// How many bytes a page of this weight gives back when its tab goes to sleep, or
/// `None` when that is not worth loading it again later. The last page of an
/// instance leaves a watcher in its place, so it has to take twice what one does.
fn freed(weight: u64, last: bool) -> Option<u64> {
    if !last {
        return Some(weight);
    }
    let freed = weight.saturating_sub(WATCHER_TAKES);
    (freed >= WATCHER_TAKES).then_some(freed)
}

/// Gives another page to the watchers that take `ceiling` bytes or more, and to
/// the ones that have had `settle` to load and still show no page of Odoo: the
/// server or the network failed them, and nobody is there to load them again as
/// with a tab. Nobody looks at them either, so they have nothing to lose.
pub async fn tend_watchers(app: &AppHandle, ceiling: u64, settle: Duration) {
    let watched: Vec<(InstanceId, bool)> = {
        let shell = app.state::<Shell>();
        let state = shell.lock();
        let now = Instant::now();
        let settled = |watcher: &Watcher| now.duration_since(watcher.since) >= settle;
        let watchers = state.watchers.iter();
        watchers.map(|(id, one)| (*id, settled(one))).collect()
    };
    let mut spent = Vec::new();
    for (instance, settled) in watched {
        let lost = match app.get_webview(&watcher_label(instance)) {
            Some(page) => {
                let weight = footprint(&page).await;
                let heavy = weight.is_some_and(|weight| weight >= ceiling);
                heavy || (settled && !is_of_odoo(&page).await)
            }
            // A new one gets its page a moment after its place here.
            None => settled,
        };
        if lost {
            spent.push(instance);
        }
    }
    // Also when none is: one that could not open before gets another chance.
    watch(app, &spent);
}

async fn is_of_odoo(page: &Webview) -> bool {
    ask(page, OF_ODOO, PATIENCE).await.as_deref() == Some("true")
}

/// How many bytes the page of each awake tab takes, where the system says it.
async fn weights(app: &AppHandle) -> HashMap<TabId, u64> {
    let awake: Vec<TabId> = {
        let shell = app.state::<Shell>();
        let state = shell.lock();
        let awake = state.tabs.list().iter().filter(|tab| !tab.asleep);
        awake.map(|tab| tab.id).collect()
    };
    let mut weights = HashMap::new();
    for id in awake {
        if let Some(weight) = weight(app, id).await {
            weights.insert(id, weight);
        }
    }
    weights
}

/// How many bytes the watchers take together.
async fn watchers_weight(app: &AppHandle) -> u64 {
    let watched: Vec<InstanceId> = {
        let shell = app.state::<Shell>();
        let state = shell.lock();
        state.watchers.keys().copied().collect()
    };
    let mut weight = 0_u64;
    for instance in watched {
        if let Some(page) = app.get_webview(&watcher_label(instance)) {
            weight = weight.saturating_add(footprint(&page).await.unwrap_or(0));
        }
    }
    weight
}

/// How many bytes the page of a tab takes.
pub async fn weight(app: &AppHandle, id: TabId) -> Option<u64> {
    footprint(&page_of(app, id)?).await
}

/// How many bytes a page takes.
#[cfg(target_os = "macos")]
async fn footprint(page: &Webview) -> Option<u64> {
    let (sender, receiver) = oneshot::channel();
    let asked = page.with_webview(move |platform| {
        let _ = sender.send(crate::macos::footprint(&platform));
    });
    asked.ok()?;
    receiver.await.ok().flatten()
}

/// Only macOS says it for now, so elsewhere no page is ever heavy.
#[cfg(not(target_os = "macos"))]
async fn footprint(_page: &Webview) -> Option<u64> {
    None
}

/// Closes the pages of these tabs, except the ones that would lose something.
async fn rest_tabs(app: &AppHandle, tabs: Vec<TabId>, why: Why) {
    for id in tabs {
        rest_tab(app, id, why).await;
    }
}

/// Closes the page of a tab, unless it would lose something. Says whether it did.
async fn rest_tab(app: &AppHandle, id: TabId, why: Why) -> bool {
    let webview = {
        let shell = app.state::<Shell>();
        let state = shell.lock();
        if state.downloads.is_running(id) {
            return false;
        }
        let tab = state.tabs.get(id);
        tab.and_then(|tab| app.get_webview(&tab_label(tab)))
    };
    let Some(webview) = webview else { return false };
    !is_busy(&webview, PATIENCE).await && put_to_sleep(app, id, &webview, why)
}

/// Says whether the tab went to sleep. What keeps it awake is looked at here, at
/// the last moment: its page took a while to say whether it would lose something,
/// and the person may have come back meanwhile.
fn put_to_sleep(app: &AppHandle, id: TabId, webview: &Webview, why: Why) -> bool {
    // Odoo changes the address without loading a page.
    update_tab(app, id, None, webview.url().ok());
    let shell = app.state::<Shell>();
    let mut state = shell.lock();
    let keeps = state.keeps(why);
    // The tab may have got another page while this one answered.
    let free = has_page(&state, id, webview) && state.may_sleep(id, why);
    let slept = free && state.tabs.sleep(id, keeps).is_some();
    if slept {
        // The marks go with the page.
        let found = state.finding.take_if(|finding| *finding == id);
        drop(state);
        let _ = webview.close();
        changed(app);
        if found.is_some() {
            // The box to find a text has no page to look in. A tab in sight can
            // sleep with it open, once nobody sees the window.
            let _ = place_seeker(app);
        }
        keep_watch(app);
    }
    slept
}

/// Whether this is still the page of the tab.
fn has_page(state: &State, id: TabId, webview: &Webview) -> bool {
    let tab = state.tabs.get(id);
    tab.is_some_and(|tab| tab_label(tab) == webview.label())
}

/// The page of a tab, if it has one.
fn page_of(app: &AppHandle, id: TabId) -> Option<Webview> {
    let shell = app.state::<Shell>();
    let state = shell.lock();
    app.get_webview(&tab_label(state.tabs.get(id)?))
}

/// Whether the page of a tab would lose something. For the menu, which cannot
/// wait long for a page that does not answer.
pub async fn has_unsaved(app: &AppHandle, id: TabId) -> bool {
    would_lose(app, id, Duration::from_millis(400)).await
}

async fn would_lose(app: &AppHandle, id: TabId, patience: Duration) -> bool {
    if app.state::<Shell>().lock().downloads.is_running(id) {
        return true;
    }
    match page_of(app, id) {
        Some(webview) => is_busy(&webview, patience).await,
        None => false,
    }
}

/// When the person asks. The active tab first leaves its place to another one.
pub async fn sleep(app: &AppHandle, id: TabId) -> tauri::Result<()> {
    if would_lose(app, id, PATIENCE).await {
        return Ok(());
    }
    let shell = app.state::<Shell>();
    let rest = shell.lock().tabs.rest(id);
    let Rest::Free(next) = rest else {
        return Ok(());
    };
    if let Some(next) = next {
        activate_tab(app, next)?;
    }
    if shell.lock().tabs.is_paired(id) {
        separate(app)?;
    }
    if let Some(webview) = page_of(app, id) {
        put_to_sleep(app, id, &webview, Why::Asked);
    }
    Ok(())
}

/// Leaves one tab in front and the rest asleep, except the pinned ones, those
/// that would lose something and the last light page of each instance.
pub async fn sleep_others(app: &AppHandle, id: TabId) -> tauri::Result<()> {
    activate_tab(app, id)?;
    rest(app, Duration::ZERO).await;
    Ok(())
}

/// Closes the other tabs, or the ones `after` this one. The pinned ones and those
/// that would lose something stay.
pub async fn close_around(app: &AppHandle, id: TabId, after: bool) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    let mut closable = shell.lock().tabs.closable(id, after);
    let mut unsaved = Vec::new();
    for tab in &closable {
        if would_lose(app, *tab, PATIENCE).await {
            unsaved.push(*tab);
        }
    }
    closable.retain(|tab| !unsaved.contains(tab));
    if shell
        .active_tab()
        .is_some_and(|tab| closable.contains(&tab))
    {
        activate_tab(app, id)?;
    }
    close_tabs(app, &closable)
}

/// A page that does not answer counts as busy.
async fn is_busy(webview: &Webview, patience: Duration) -> bool {
    ask(webview, BUSY, patience).await.as_deref() != Some("false")
}

/// What a script gives in a page, as JSON, or `None` if it does not answer.
pub async fn ask(webview: &Webview, script: &str, patience: Duration) -> Option<String> {
    let (sender, receiver) = oneshot::channel();
    let sender = Mutex::new(Some(sender));
    let asked = webview.eval_with_callback(script, move |answer| {
        let sender = sender.lock().ok().and_then(|mut sender| sender.take());
        if let Some(sender) = sender {
            let _ = sender.send(answer);
        }
    });
    asked.ok()?;
    tokio::time::timeout(patience, receiver).await.ok()?.ok()
}

/// Which match is in front, from 1, and how many there are. The page says so,
/// and we only show the numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub at: u32,
    pub of: u32,
}

/// Shows the box to find a text over the active page, or goes back to it. Nothing
/// else moves. Not for the main thread: on macOS the first time makes the box.
pub fn find_in_page(app: &AppHandle) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    let shows = shell.snapshot().finding.is_some();
    {
        let mut state = shell.lock();
        let Some(active) = state.tabs.active().filter(|_| state.view == View::Page) else {
            return Ok(());
        };
        state.finding = Some(active);
        state.finds = state.finds.wrapping_add(1);
    }
    // Without a box nobody is looking for anything.
    let seeker = seeker(app).inspect_err(|_| shell.lock().finding = None)?;
    // On macOS the pages stay behind, and GTK raises what it shows. On Windows what the
    // window got last is on top. That can be a page, so the window gets the box again.
    if cfg!(windows) && !shows {
        seeker.reparent(&window(app)?)?;
    }
    place_seeker(app)?;
    focus_front(app)
}

/// The box to find a text, made if it is not there yet, and then it stays. On
/// macOS that is the first time somebody asks for it: it takes a process of the
/// engine like a page, and most days nobody asks. Not for the main thread once
/// the app runs.
fn seeker(app: &AppHandle) -> tauri::Result<Webview> {
    let shell = app.state::<Shell>();
    let _turn = shell.seeking.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(seeker) = app.get_webview(SEEKER) {
        return Ok(seeker);
    }
    let seeker = window(app)?.add_child(
        own_webview(SEEKER, "seek.html").focused(false),
        // Next to the window, until it is put in its place.
        LogicalPosition::new(-SEEK.0, 0.0),
        LogicalSize::new(SEEK.0, SEEK.1),
    )?;
    #[cfg(target_os = "macos")]
    seeker.with_webview(|platform| crate::macos::round_corners(&platform))?;
    Ok(seeker)
}

/// Marks a text in the active page. The step is 0 to look for it, and 1 or -1 to
/// go to the next match or to the one before.
pub async fn find_text(app: &AppHandle, text: &str, step: i8) -> Found {
    let Some(webview) = active_webview(app) else {
        return Found::default();
    };
    let text = serde_json::Value::from(text);
    let script = format!("({FIND})({text}, {})", step.signum());
    let answer = ask(&webview, &script, PATIENCE).await;
    let found = answer.and_then(|answer| serde_json::from_str(&answer).ok());
    found.unwrap_or_default()
}

/// Takes the box and the marks away and goes back to the page.
pub async fn stop_finding(app: &AppHandle) -> tauri::Result<()> {
    find_text(app, "", 0).await;
    app.state::<Shell>().lock().finding = None;
    place_seeker(app)?;
    focus_front(app)
}

/// Lets the pages of one instance, in their own tabs, call the bridge commands.
/// Its watcher only listens, so it may say that a message arrived and nothing else.
fn grant_bridge(app: &AppHandle, instance: &Instance) -> tauri::Result<()> {
    let capability = CapabilityBuilder::new(format!("bridge-{}", instance.id))
        .local(false)
        .remote(format!("{}*", instance.address))
        .webview(format!("tab-{}-*", instance.id))
        .permission("allow-bridge-notify")
        .permission("allow-bridge-open")
        .permission("allow-bridge-focus")
        .permission("allow-bridge-print");
    #[cfg(not(target_os = "macos"))]
    let capability = capability.permission("allow-shortcut");
    app.add_capability(capability)?;
    let watcher = CapabilityBuilder::new(format!("watch-{}", instance.id))
        .local(false)
        .remote(format!("{}*", instance.address))
        .webview(watcher_label(instance.id))
        .permission("allow-bridge-notify");
    app.add_capability(watcher)
}

pub fn add_instance(app: &AppHandle, instance: Instance) -> tauri::Result<()> {
    grant_bridge(app, &instance)?;
    let shell = app.state::<Shell>();
    let mut state = shell.lock();
    state.instances.push(instance);
    give_colors(&mut state.instances);
    shell.save_instances(&state)?;
    drop(state);
    changed(app);
    Ok(())
}

/// The inner error is of what the person wrote, and then nothing changes.
pub fn change_instance(
    app: &AppHandle,
    id: InstanceId,
    changes: &Changes,
) -> tauri::Result<Result<(), AddressError>> {
    let shell = app.state::<Shell>();
    {
        let mut state = shell.lock();
        let Some(instance) = state.instances.iter_mut().find(|one| one.id == id) else {
            return Ok(Ok(()));
        };
        if let Err(error) = instance.change(changes) {
            return Ok(Err(error));
        }
        shell.save_instances(&state)?;
    }
    for tab in shell.snapshot().tabs {
        if tab.instance == id
            && let Some(webview) = app.get_webview(&tab_label(&tab))
        {
            mark(&webview, id);
        }
    }
    #[cfg(unix)]
    crate::agents::update(app);
    changed(app);
    Ok(Ok(()))
}

/// Each new document of a page needs its mark again.
fn mark(webview: &Webview, id: InstanceId) {
    let Some(instance) = webview.state::<Shell>().instance(id) else {
        return;
    };
    // Not on the page of a sign-in provider, which is not the company.
    let ours = webview.url().is_ok_and(|url| instance.owns(&url));
    let kind = if ours { instance.kind } else { Kind::Unmarked };
    if let Ok(kind) = serde_json::to_string(&kind) {
        let _ = webview.eval(format!("({MARK})({kind})"));
    }
}

#[cfg(unix)]
pub fn note_agent(app: &AppHandle, entry: client_core::agents::Entry<InstanceId>) {
    app.state::<Shell>().lock().agents.asked.note(entry);
    changed(app);
}

#[cfg(unix)]
pub fn set_agents_out(app: &AppHandle, out: bool) {
    app.state::<Shell>().lock().agents.out = out;
    changed(app);
}

pub fn reorder_instance(app: &AppHandle, id: InstanceId, position: usize) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    {
        let mut state = shell.lock();
        move_instance(&mut state.instances, id, position);
        shell.save_instances(&state)?;
    }
    changed(app);
    Ok(())
}

/// Closes its tabs, forgets it and deletes its cookies and cached data.
pub async fn remove_instance(app: &AppHandle, id: InstanceId) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    let open: Vec<TabId> = {
        let state = shell.lock();
        let tabs = state.tabs.list().iter();
        tabs.filter(|tab| tab.instance == id)
            .map(|tab| tab.id)
            .collect()
    };
    // The profile can stay on disk until the next start, so sign out first. Here
    // that takes an open page of the instance, which can be its watcher; macOS does
    // it further down.
    #[cfg(windows)]
    {
        let label = {
            let state = shell.lock();
            let mut tabs = state.tabs.list().iter();
            let awake = tabs.find(|tab| tab.instance == id && !tab.asleep);
            let watcher = || state.watchers.contains_key(&id).then(|| watcher_label(id));
            awake.map(tab_label).or_else(watcher)
        };
        if let Some(webview) = label.and_then(|label| app.get_webview(&label)) {
            webview.clear_all_browsing_data()?;
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
    close_tabs(app, &open)?;
    {
        let mut state = shell.lock();
        state.instances.retain(|instance| instance.id != id);
        state.tabs.forget_closed(id);
        let State {
            favorites,
            instances,
            ..
        } = &mut *state;
        favorites.keep(instances);
        shell.save_favorites(&state)?;
        shell.save_instances(&state)?;
    }
    #[cfg(unix)]
    crate::agents::update(app);
    changed(app);
    reader::close(app, id);
    // Odoo's service worker can keep the profile in use long after its tabs are
    // gone, so sign out first. `forget_orphans` removes what is left, an empty
    // profile, the next time the app starts.
    // Windows lets go of it some seconds after the last page closes.
    let attempts = if cfg!(windows) { 60 } else { 6 };
    for _ in 0..attempts {
        // Each time: what a page was still saving when it closed gets there later.
        #[cfg(target_os = "macos")]
        crate::macos::empty_profile(app, id).await?;
        if delete_profile(app, id).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Ok(())
}

/// Deletes the cookies and data of instances that are no longer in the list.
async fn forget_orphans(app: AppHandle) {
    let Ok(profiles) = profiles(&app).await else {
        return;
    };
    for id in profiles {
        if app.state::<Shell>().instance(id).is_none() {
            let _ = delete_profile(&app, id).await;
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub async fn profiles(app: &AppHandle) -> tauri::Result<Vec<InstanceId>> {
    let profiles = app.fetch_profile_identifiers().await?;
    Ok(profiles.into_iter().map(InstanceId::from_bytes).collect())
}

#[cfg(not(target_os = "linux"))]
async fn delete_profile(app: &AppHandle, id: InstanceId) -> tauri::Result<()> {
    app.remove_profile(id.as_bytes()).await
}

// WebKitGTK has no named profiles, so each instance gets its own folder.
#[cfg(target_os = "linux")]
fn profiles_folder(app: &AppHandle) -> tauri::Result<PathBuf> {
    Ok(app.path().app_local_data_dir()?.join("profiles"))
}

#[cfg(target_os = "linux")]
pub async fn profiles(app: &AppHandle) -> tauri::Result<Vec<InstanceId>> {
    let names = std::fs::read_dir(profiles_folder(app)?)?.flatten();
    let names = names.map(|entry| entry.file_name().to_string_lossy().into_owned());
    Ok(names.filter_map(|name| name.parse().ok()).collect())
}

#[cfg(target_os = "linux")]
async fn delete_profile(app: &AppHandle, id: InstanceId) -> tauri::Result<()> {
    Ok(std::fs::remove_dir_all(
        profiles_folder(app)?.join(id.to_string()),
    )?)
}

/// Must not run on the main thread: creating a webview there deadlocks Windows.
pub fn open_tab(app: &AppHandle, instance: InstanceId, url: Url) -> tauri::Result<Option<TabId>> {
    let shell = app.state::<Shell>();
    let Some(instance) = shell.instance(instance) else {
        return Ok(None);
    };
    let tab = {
        let mut state = shell.lock();
        state.view = View::Page;
        let id = state.tabs.open(instance.id, url);
        state.blank.insert(id);
        state.tabs.get(id).cloned()
    };
    let Some(tab) = tab else { return Ok(None) };
    if let Err(error) = add_page(app, &instance, &tab) {
        shell.lock().tabs.close(tab.id);
        changed(app);
        return Err(error);
    }
    layout(app)?;
    keep_watch(app);
    Ok(Some(tab.id))
}

/// Opens the only instance, or shows the instances to choose one. Not for the
/// main thread either.
pub fn new_tab(app: &AppHandle) -> tauri::Result<()> {
    let only = {
        let state = app.state::<Shell>();
        let state = state.lock();
        for_new_tab(&state.instances).map(|one| (one.id, one.address.clone()))
    };
    match only {
        Some((instance, address)) => open_tab(app, instance, address).map(drop),
        None => show(app, View::Instances),
    }
}

/// Loads the page of a sleeping tab. Not for the main thread either.
fn wake(app: &AppHandle, id: TabId) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    let woken = {
        let mut state = shell.lock();
        if !state.tabs.wake(id) {
            return Ok(());
        }
        let tab = state.tabs.get(id).cloned();
        tab.and_then(|tab| {
            let instance = state.instances.iter().find(|i| i.id == tab.instance)?;
            Some((instance.clone(), tab))
        })
    };
    let Some((instance, tab)) = woken else {
        return Ok(());
    };
    add_page(app, &instance, &tab)
}

fn add_page(app: &AppHandle, instance: &Instance, tab: &Tab) -> tauri::Result<()> {
    let window = window(app)?;
    let snapshot = app.state::<Shell>().snapshot();
    let (_, area) = areas(&window, &snapshot)?;
    // A tab that wakes in the background must not flash over the active one.
    let mut panes = panes(&snapshot, area).into_iter();
    let pane = panes.find(|(id, _)| *id == tab.id);
    let area = pane.map_or(
        Area {
            x: -area.width,
            ..area
        },
        |(_, area)| area,
    );
    let webview = window.add_child(
        tab_webview(app, instance, tab)?,
        LogicalPosition::new(area.x, area.y),
        LogicalSize::new(area.width, area.height),
    )?;
    #[cfg(target_os = "macos")]
    webview.with_webview(|platform| {
        crate::macos::send_to_back(&platform);
        crate::macos::swipe_through_history(&platform);
    })?;
    webview.set_zoom(instance.zoom.factor())
}

/// Loads the tabs in sight that were asleep and puts everything in place. Tabs
/// wake and close through here, so the watchers follow.
fn show_active(app: &AppHandle) -> tauri::Result<()> {
    wake_in_sight(app)?;
    layout(app)?;
    keep_watch(app);
    Ok(())
}

fn wake_in_sight(app: &AppHandle) -> tauri::Result<()> {
    let in_sight = app.state::<Shell>().lock().tabs.in_sight();
    for tab in in_sight {
        wake(app, tab)?;
    }
    Ok(())
}

/// Gives a watcher to each instance whose tabs all sleep and takes it from the
/// others, so that their messages keep arriving. Call it whenever that may have
/// changed, but not on the main thread: it may load a page.
pub fn keep_watch(app: &AppHandle) {
    watch(app, &[]);
}

/// Like `keep_watch`. The `spent` ones get another page whatever they have.
fn watch(app: &AppHandle, spent: &[InstanceId]) {
    let shell = app.state::<Shell>();
    let _turn = shell
        .watching
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let (gone, new) = {
        let mut state = shell.lock();
        if state.restoring {
            return;
        }
        let wanted = state.tabs.watched();
        let watched = state.watchers.keys().copied();
        let gone: Vec<InstanceId> = watched
            .filter(|id| !wanted.contains(id) || spent.contains(id))
            .collect();
        state.watchers.retain(|id, _| !gone.contains(id));
        let instances = state.instances.iter();
        let new: Vec<Instance> = instances
            .filter(|one| wanted.contains(&one.id) && !state.watchers.contains_key(&one.id))
            .cloned()
            .collect();
        for instance in &new {
            let watcher = Watcher {
                title: String::new(),
                notify: notify_limit(),
                since: Instant::now(),
            };
            state.watchers.insert(instance.id, watcher);
        }
        (gone, new)
    };
    for id in &gone {
        if let Some(page) = app.get_webview(&watcher_label(*id)) {
            let _ = page.close();
        }
    }
    for instance in &new {
        // The next time asks for it again.
        if add_watcher(app, instance).is_err() {
            shell.lock().watchers.remove(&instance.id);
        }
    }
    // What a watcher counted goes with it.
    if !gone.is_empty() {
        changed(app);
    }
}

fn add_watcher(app: &AppHandle, instance: &Instance) -> tauri::Result<()> {
    let (width, height) = WATCHER;
    let webview = window(app)?.add_child(
        watcher_webview(app, instance)?,
        // Next to the window, like the tabs that wait in the background. Nothing
        // moves it from there.
        LogicalPosition::new(-width, 0.0),
        LogicalSize::new(width, height),
    )?;
    #[cfg(target_os = "macos")]
    webview.with_webview(|platform| crate::macos::send_to_back(&platform))?;
    let _ = &webview;
    Ok(())
}

/// The client of Odoo of an instance, with its session and the bridge that turns
/// the notifications of Odoo into ours. It is a page of Odoo, so as hostile as a tab,
/// and nobody sees it: it stays in its instance, opens nothing, saves nothing and
/// gets no permission.
fn watcher_webview(
    app: &AppHandle,
    instance: &Instance,
) -> tauri::Result<WebviewBuilder<tauri::Wry>> {
    let id = instance.id;
    let origin = instance.address.origin().ascii_serialization();
    let client = instance.address.join(WATCHED);
    let home = WebviewUrl::External(client.unwrap_or_else(|_| instance.address.clone()));
    let builder = WebviewBuilder::new(watcher_label(id), home)
        .initialization_script(BRIDGE.replace("__INSTANCE_ORIGIN__", &origin))
        .focused(false);
    let builder = with_profile(app, builder, instance)?;
    // The address of an instance never changes.
    let owner = instance.clone();
    Ok(builder
        .on_navigation(move |url| is_inside(&owner, url))
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_download(|_, _| false)
        .on_document_title_changed(move |webview, title| {
            let shell = webview.state::<Shell>();
            let known = shell
                .lock()
                .watchers
                .get_mut(&id)
                .map(|one| one.title = title);
            if known.is_some() {
                changed(webview.app_handle());
            }
        })
        .on_permission_request(|_, kind| match kind {
            // The sound of a message. Only WebView2 asks; elsewhere it is a setting
            // of the engine, which is on.
            PermissionKind::Autoplay => PermissionResponse::Allow,
            _ => PermissionResponse::Deny,
        }))
}

fn tab_webview(
    app: &AppHandle,
    instance: &Instance,
    tab: &Tab,
) -> tauri::Result<WebviewBuilder<tauri::Wry>> {
    let id = tab.id;
    let origin = instance.address.origin().ascii_serialization();
    let builder = WebviewBuilder::new(tab_label(tab), WebviewUrl::External(tab.url.clone()))
        .initialization_script(BRIDGE.replace("__INSTANCE_ORIGIN__", &origin))
        .disable_drag_drop_handler();
    #[cfg(not(target_os = "macos"))]
    let builder = builder.initialization_script(SHORTCUTS);
    let builder = with_profile(app, builder, instance)?;

    let handle = app.clone();
    let owner = instance.id;
    let builder =
        builder.on_navigation(
            move |url| match judge(&handle, owner, url, navigating_frame()) {
                Decision::Allow => true,
                Decision::OpenExternally => {
                    if handle.state::<Shell>().allows(id, Request::Open) {
                        open_externally(&handle, url);
                    }
                    false
                }
                Decision::Block => false,
            },
        );
    let owner = instance.id;
    let builder = builder.on_page_load(move |webview, payload| {
        if payload.event() == PageLoadEvent::Started {
            webview.state::<Shell>().lock().blank.remove(&id);
            arrived(&webview, owner, id, payload.url());
        } else {
            read_developer_mode(&webview, id);
        }
        mark(&webview, owner);
    });

    // Links with `target="_blank"`. `window.open` goes through the bridge.
    let handle = app.clone();
    let owner = instance.clone();
    let builder = builder.on_new_window(move |url, _| {
        if handle.state::<Shell>().allows(id, Request::Open) {
            if owner.owns(&url) && url.scheme() != "blob" {
                let (handle, instance) = (handle.clone(), owner.id);
                tauri::async_runtime::spawn_blocking(move || open_tab(&handle, instance, url));
            } else {
                open_externally(&handle, &url);
            }
        }
        NewWindowResponse::Deny
    });

    Ok(builder
        .on_document_title_changed(move |webview, title| {
            let url = webview.url().ok();
            update_tab(webview.app_handle(), id, Some(title), url);
            // Long before the page finishes: with the assets it can take a minute.
            read_developer_mode(&webview, id);
        })
        .on_download(move |webview, event| {
            download(webview.app_handle(), id, event);
            true
        })
        .on_permission_request(|_, kind| match kind {
            // The system asks the person before it gives access.
            PermissionKind::Microphone
            | PermissionKind::Camera
            | PermissionKind::DisplayCapture
            | PermissionKind::Geolocation
            | PermissionKind::ClipboardRead => PermissionResponse::Default,
            // Odoo builds a report first and saves it later, so to the engine the
            // second one looks automatic. Autoplay is the sound of a message.
            PermissionKind::AutomaticDownloads | PermissionKind::Autoplay => {
                PermissionResponse::Allow
            }
            _ => PermissionResponse::Deny,
        }))
}

/// Gives a page the session of an instance, which its pages share and no other has.
pub fn with_profile(
    app: &AppHandle,
    builder: WebviewBuilder<tauri::Wry>,
    instance: &Instance,
) -> tauri::Result<WebviewBuilder<tauri::Wry>> {
    // WebKit leaves the browser's name out of embedded views, and Odoo looks for
    // it to turn on its fixes for Safari's engine. We add our own name as well.
    #[cfg(target_os = "macos")]
    let builder = builder.user_agent(concat!(
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 ",
        "(KHTML, like Gecko) Version/17.0 Safari/605.1.15 Ohdoo/",
        env!("CARGO_PKG_VERSION"),
    ));
    #[cfg(not(target_os = "linux"))]
    let (builder, _) = (builder.profile_identifier(instance.id.as_bytes()), app);
    #[cfg(target_os = "linux")]
    let builder = builder.data_directory(profiles_folder(app)?.join(instance.id.to_string()));
    Ok(builder)
}

fn download(app: &AppHandle, tab: TabId, event: DownloadEvent<'_>) {
    let shell = app.state::<Shell>();
    match event {
        DownloadEvent::Requested { url, destination } => {
            #[cfg(feature = "selftest")]
            crate::selftest::redirect_download(destination);
            shell.lock().downloads.start(tab, url, destination);
        }
        DownloadEvent::Finished { url, path, success } => {
            let mut state = shell.lock();
            state.downloads.finish(tab, &url, path, success);
            // The tab was only opened for the file, so nothing is left in it.
            let spent = state.blank.contains(&tab) && !state.downloads.is_running(tab);
            drop(state);
            if spent {
                let app = app.clone();
                tauri::async_runtime::spawn_blocking(move || close_tab(&app, tab));
            }
        }
        _ => {}
    }
    changed(app);
}

/// Engines that do not tell frames apart are treated as embedded; `arrived`
/// then checks the main frame once its address is known.
fn navigating_frame() -> Frame {
    #[cfg(target_os = "macos")]
    return crate::macos::navigating_frame().unwrap_or(Frame::Embedded);
    // WebView2 reports main frame navigations only.
    #[cfg(windows)]
    return Frame::Main;
    #[cfg(not(any(target_os = "macos", windows)))]
    return Frame::Embedded;
}

/// Asks what the instance allows now: the person can add a sign-in site while its
/// tabs are open.
fn judge(app: &AppHandle, instance: InstanceId, url: &Url, frame: Frame) -> Decision {
    let instance = app.state::<Shell>().instance(instance);
    instance.map_or(Decision::Block, |instance| decide(&instance, url, frame))
}

/// A document replaced the page of a tab.
fn arrived(webview: &Webview, instance: InstanceId, id: TabId, url: &Url) {
    let app = webview.app_handle();
    if judge(app, instance, url, Frame::Main) == Decision::Allow {
        update_tab(app, id, None, Some(url.clone()));
        return;
    }
    let back = app
        .state::<Shell>()
        .lock()
        .tabs
        .get(id)
        .map(|tab| tab.url.clone());
    if let Some(back) = back {
        let _ = webview.navigate(back);
    }
    if app.state::<Shell>().allows(id, Request::Open) {
        open_externally(app, url);
    }
}

fn update_tab(app: &AppHandle, id: TabId, title: Option<String>, url: Option<Url>) {
    let shell = app.state::<Shell>();
    let mut state = shell.lock();
    let Some(tab) = state.tabs.get_mut(id) else {
        return;
    };
    if let Some(title) = title {
        tab.title = title;
    }
    if let Some(url) = url.filter(|url| matches!(url.scheme(), "http" | "https")) {
        tab.url = url;
    }
    drop(state);
    changed(app);
}

/// The page decides what it answers, so this only lights a button.
fn read_developer_mode(webview: &Webview, id: TabId) {
    let app = webview.app_handle().clone();
    let _ = webview.eval_with_callback(DEVELOPER_MODE, move |answer| {
        let debug: Option<String> = serde_json::from_str(&answer).unwrap_or_default();
        let mode = debug.map(|debug| DeveloperMode::of_page(&debug));
        if let Some(tab) = app.state::<Shell>().lock().tabs.get_mut(id) {
            tab.developer_mode = mode;
        }
        changed(&app);
    });
}

/// Loads the active page again in another mode. `None` turns it on or off.
pub fn set_developer_mode(app: &AppHandle, mode: Option<DeveloperMode>) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    let current = {
        let state = shell.lock();
        let tab = state.tabs.active().and_then(|id| state.tabs.get(id));
        tab.and_then(|tab| tab.developer_mode)
    };
    let (Some(current), Some(webview)) = (current, active_webview(app)) else {
        return Ok(());
    };
    let page = webview.url()?;
    let address = mode.unwrap_or(current.toggled()).address(&page);
    if address == page {
        // Another tab changed the mode; with a `#` the engine would stay put.
        return webview.reload();
    }
    // From the page itself, as Odoo does, so that it saves what is being edited.
    let address = serde_json::Value::from(address.as_str());
    webview.eval(format!("location.assign({address})"))
}

/// Goes back or forward in the history of the active page. Odoo writes there each
/// screen it shows, so this does what the browser's own buttons do.
pub fn travel(app: &AppHandle, offset: i32) -> tauri::Result<()> {
    if app.state::<Shell>().snapshot().view != View::Page {
        return Ok(());
    }
    active_webview(app).map_or(Ok(()), |webview| {
        webview.eval(format!("history.go({offset})"))
    })
}

/// Changes how large the pages of the active instance look, all of them at once.
pub fn set_zoom(app: &AppHandle, change: impl Fn(Zoom) -> Zoom) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    let (zoom, labels) = {
        let mut state = shell.lock();
        let active = state.tabs.active().and_then(|id| state.tabs.get(id));
        let Some(id) = active.map(|tab| tab.instance) else {
            return Ok(());
        };
        let instance = state.instances.iter_mut().find(|one| one.id == id);
        let Some(instance) = instance else {
            return Ok(());
        };
        instance.zoom = change(instance.zoom);
        let zoom = instance.zoom;
        shell.save_instances(&state)?;
        let tabs = state.tabs.list().iter().filter(|tab| tab.instance == id);
        (zoom, tabs.map(tab_label).collect::<Vec<_>>())
    };
    for webview in labels.iter().filter_map(|label| app.get_webview(label)) {
        webview.set_zoom(zoom.factor())?;
    }
    changed(app);
    Ok(())
}

pub fn open_externally(app: &AppHandle, url: &Url) {
    if !is_openable_externally(url) {
        return;
    }
    #[cfg(feature = "selftest")]
    let _ = app.emit("opened-externally", url);
    #[cfg(not(feature = "selftest"))]
    {
        use tauri_plugin_opener::OpenerExt;
        #[cfg(target_os = "macos")]
        let browser = is_web_link(url)
            .then(|| crate::browser::instead_of_us(app))
            .flatten();
        #[cfg(not(target_os = "macos"))]
        let browser = None::<String>;
        let _ = app.opener().open_url(url.as_str(), browser);
    }
}

/// This and everything below that can bring a tab to the front may load a page,
/// so none of it is for the main thread.
pub fn activate_tab(app: &AppHandle, id: TabId) -> tauri::Result<()> {
    {
        let shell = app.state::<Shell>();
        let mut state = shell.lock();
        if !state.tabs.activate(id) {
            return Ok(());
        }
        state.view = View::Page;
    }
    show_active(app)
}

/// Shows a tab on the right of the active one.
pub fn show_beside(app: &AppHandle, id: TabId) -> tauri::Result<()> {
    {
        let shell = app.state::<Shell>();
        let mut state = shell.lock();
        state.tabs.pair_with_active(id);
        state.view = View::Page;
    }
    show_active(app)
}

/// Leaves the active tab alone. The other one keeps its page.
pub fn separate(app: &AppHandle) -> tauri::Result<()> {
    app.state::<Shell>().lock().tabs.separate();
    layout(app)
}

/// Shows the tab used before this one at its side, or leaves this one alone.
pub fn toggle_beside(app: &AppHandle) -> tauri::Result<()> {
    let (paired, last) = {
        let shell = app.state::<Shell>();
        let state = shell.lock();
        let recent = state.tabs.recent();
        (state.tabs.in_sight().len() > 1, recent.get(1).copied())
    };
    match last {
        _ if paired => separate(app),
        Some(last) => show_beside(app, last),
        None => Ok(()),
    }
}

/// The person went to the page of one of the two tabs side by side, so the keys
/// and the buttons are for that one now. It already has the keyboard.
pub async fn focused(app: &AppHandle, id: TabId) -> tauri::Result<()> {
    const HERE: &str = "window[Symbol.for('ohdoo.here')] === true";
    let shell = app.state::<Shell>();
    {
        let mut state = shell.lock();
        // A page out of sight must not come forward by itself.
        if !state.tabs.in_sight().contains(&id) {
            return Ok(());
        }
        state.arrivals = state.arrivals.wrapping_add(1);
        if state.tabs.active() == Some(id) {
            return Ok(());
        }
    }
    let Some(page) = page_of(app, id) else {
        return Ok(());
    };
    // A busy page says it late, when the keyboard may have gone on. By the time it
    // answers it knows, unless that happened after we asked. Then the other page
    // has said that it has it, and we ask again.
    let looked_in = loop {
        let arrivals = shell.lock().arrivals;
        if ask(&page, HERE, PATIENCE).await.as_deref() != Some("true") {
            return Ok(());
        }
        let mut state = shell.lock();
        if !state.tabs.in_sight().contains(&id) {
            return Ok(());
        }
        if state.arrivals == arrivals {
            state.tabs.activate(id);
            break state.finding.take();
        }
    };
    // The box to find a text was for the other page.
    if let Some(tab) = looked_in {
        if let Some(webview) = page_of(app, tab) {
            webview.eval(format!("({FIND})(\"\", 0)"))?;
        }
        return place_seeker(app);
    }
    changed(app);
    Ok(())
}

pub fn activate_neighbour(app: &AppHandle, offset: isize) -> tauri::Result<()> {
    {
        let shell = app.state::<Shell>();
        let mut state = shell.lock();
        if let Some(id) = state.tabs.neighbour(offset) {
            state.tabs.activate(id);
            state.view = View::Page;
        }
    }
    show_active(app)
}

/// The address a tab shows now. Odoo changes it without loading a page, so the
/// one we keep can be behind. Not for the main thread.
pub fn address(app: &AppHandle, id: TabId) -> Option<Url> {
    let kept = app.state::<Shell>().lock().tabs.get(id)?.url.clone();
    let shown = page_of(app, id).and_then(|webview| webview.url().ok());
    Some(shown.filter(is_web_link).unwrap_or(kept))
}

pub fn reload(app: &AppHandle, id: TabId) -> tauri::Result<()> {
    page_of(app, id).map_or(Ok(()), |webview| webview.reload())
}

/// Loads the page of a tab again in a new process of the engine. A reload keeps
/// the process, which does not give back the memory that the page took. A page
/// that says it would lose something only reloads, so that it can save. One that
/// does not answer has hung, and the person asked. Not for the main thread.
pub async fn renew(app: &AppHandle, id: TabId) -> tauri::Result<()> {
    let Some(old) = page_of(app, id) else {
        return Ok(());
    };
    let shell = app.state::<Shell>();
    let saving = shell.lock().downloads.is_running(id);
    if saving || ask(&old, BUSY, PATIENCE).await.as_deref() == Some("true") {
        return old.reload();
    }
    // Odoo changes the address without loading a page.
    update_tab(app, id, None, old.url().ok());
    let renewed = {
        let mut state = shell.lock();
        let instance = state.tabs.get(id).map(|tab| tab.instance);
        let instance = instance.and_then(|id| state.instances.iter().find(|i| i.id == id));
        let instance = instance.cloned();
        // Two clicks in a row ask twice, and only one of them finds this page.
        let tab = instance.as_ref().filter(|_| has_page(&state, id, &old));
        let tab = tab.and_then(|_| state.tabs.renew(id));
        if tab.is_some() {
            // The marks go with the page.
            state.finding.take_if(|finding| *finding == id);
        }
        tab.zip(instance)
    };
    let Some((tab, instance)) = renewed else {
        return Ok(());
    };
    let _ = old.close();
    if let Err(error) = add_page(app, &instance, &tab) {
        // Without a page it is asleep, and the next click loads it.
        if let Some(tab) = shell.lock().tabs.get_mut(id) {
            tab.asleep = true;
        }
        changed(app);
        keep_watch(app);
        return Err(error);
    }
    layout(app)
}

/// Loads the active page again and asks the server for its files too, instead of
/// using the copies that the engine keeps.
pub fn hard_reload(app: &AppHandle) -> tauri::Result<()> {
    let Some(webview) = active_webview(app) else {
        return Ok(());
    };
    #[cfg(target_os = "macos")]
    return webview.with_webview(|platform| crate::macos::reload_from_origin(&platform));
    #[cfg(target_os = "linux")]
    return webview.with_webview(|platform| {
        webkit2gtk::WebViewExt::reload_bypass_cache(&platform.inner());
    });
    #[cfg(windows)]
    webview.eval(HARD_RELOAD)
}

/// Opens the same page in another tab, next to the first one.
pub fn duplicate(app: &AppHandle, id: TabId) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    let instance = shell.lock().tabs.get(id).map(|tab| tab.instance);
    let (Some(instance), Some(address)) = (instance, address(app, id)) else {
        return Ok(());
    };
    open_next_to(app, id, instance, address)
}

/// Opens the page of a tab in another instance, next to it.
pub fn open_in(app: &AppHandle, id: TabId, other: InstanceId) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    let owner = shell.lock().tabs.get(id).map(|tab| tab.instance);
    let owner = owner.and_then(|owner| shell.instance(owner));
    let (Some(owner), Some(other), Some(page)) = (owner, shell.instance(other), address(app, id))
    else {
        return Ok(());
    };
    let page = if owner.owns(&page) {
        other.counterpart(&page)
    } else {
        other.address.clone()
    };
    open_next_to(app, id, other.id, page)
}

fn open_next_to(
    app: &AppHandle,
    id: TabId,
    instance: InstanceId,
    address: Url,
) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    if let Some(copy) = open_tab(app, instance, address)? {
        let mut state = shell.lock();
        // Without the copy, which is what `move_to` counts.
        let mut tabs = state.tabs.list().iter().filter(|tab| tab.id != copy);
        if let Some(at) = tabs.position(|tab| tab.id == id) {
            state.tabs.move_to(copy, at + 1);
        }
        drop(state);
        changed(app);
    }
    Ok(())
}

/// Adds the page of a tab to the favorites, or takes it out. Not for the main
/// thread.
pub fn toggle_favorite(app: &AppHandle, id: TabId) -> tauri::Result<()> {
    let Some(page) = address(app, id) else {
        return Ok(());
    };
    let shell = app.state::<Shell>();
    {
        let mut state = shell.lock();
        let State {
            tabs,
            favorites,
            instances,
            ..
        } = &mut *state;
        let Some(tab) = tabs.get_mut(id) else {
            return Ok(());
        };
        favorites.toggle(tab.instance, plain_title(&tab.title), &page);
        // Nor the page of a sign-in provider, which leads nowhere by itself.
        favorites.keep(instances);
        tab.url = page;
        shell.save_favorites(&state)?;
    }
    changed(app);
    Ok(())
}

pub fn remove_favorite(app: &AppHandle, place: usize) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    {
        let mut state = shell.lock();
        state.favorites.remove(place);
        shell.save_favorites(&state)?;
    }
    changed(app);
    Ok(())
}

/// Goes to the tab that shows a favorite, or opens one.
pub fn open_favorite(app: &AppHandle, place: usize) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    let (favorite, open) = {
        let state = shell.lock();
        let Some(favorite) = state.favorites.list().get(place).cloned() else {
            return Ok(());
        };
        let mut tabs = state.tabs.list().iter();
        let open = tabs.find(|tab| favorite.is(tab.instance, &tab.url));
        (favorite, open.map(|tab| tab.id))
    };
    match open {
        Some(tab) => activate_tab(app, tab),
        None => open_tab(app, favorite.instance, favorite.url).map(|_| ()),
    }
}

/// Shows the fields of the record in a tab, next to those of the same one in another
/// instance if there is one to compare with. Not for the main thread.
pub fn inspect(app: &AppHandle, id: TabId, with: Option<InstanceId>) -> tauri::Result<()> {
    let page = address(app, id);
    {
        let shell = app.state::<Shell>();
        let mut state = shell.lock();
        let Some(instance) = state.tabs.get(id).map(|tab| tab.instance) else {
            return Ok(());
        };
        let ask = state.inspected.as_ref().map_or(0, |before| before.ask);
        state.inspected = Some(Inspected {
            instance,
            record: page.as_ref().and_then(record::shown),
            with,
            ask: ask.wrapping_add(1),
        });
    }
    show(app, View::Record)
}

pub fn pin(app: &AppHandle, id: TabId, pinned: bool) {
    app.state::<Shell>().lock().tabs.pin(id, pinned);
    changed(app);
}

pub fn move_tab(app: &AppHandle, id: TabId, position: usize) {
    app.state::<Shell>().lock().tabs.move_to(id, position);
    changed(app);
}

pub fn shift_tab(app: &AppHandle, offset: isize) {
    app.state::<Shell>().lock().tabs.shift_active(offset);
    changed(app);
}

pub fn close_tab(app: &AppHandle, id: TabId) -> tauri::Result<()> {
    close_tabs(app, &[id])
}

/// All at once, so that none of them wakes when the one before it closes.
pub fn close_tabs(app: &AppHandle, ids: &[TabId]) -> tauri::Result<()> {
    let closed: Vec<Tab> = {
        let shell = app.state::<Shell>();
        let mut state = shell.lock();
        let close = |id: &TabId| {
            state.limits.remove(id);
            state.blank.remove(id);
            state.downloads.abandon(*id);
            state.tabs.close(*id)
        };
        ids.iter().filter_map(close).collect()
    };
    for tab in closed {
        if let Some(webview) = app.get_webview(&tab_label(&tab)) {
            webview.close()?;
        }
    }
    show_active(app)
}

/// `place` counts from the last one closed.
pub fn reopen_tab(app: &AppHandle, place: usize) -> tauri::Result<()> {
    let closed = app.state::<Shell>().lock().tabs.take_closed(place);
    if let Some(tab) = closed
        && let Some(id) = open_tab(app, tab.instance, tab.url)?
        && tab.pinned
    {
        pin(app, id, true);
    }
    Ok(())
}

/// Opens what an `ohdoo://` link names, if it is part of an instance. Otherwise
/// it shows the instances and says nothing about the address: whoever made the
/// link could use that to suggest a false one.
pub fn follow_link(app: &AppHandle, link: &Url) -> tauri::Result<()> {
    if is_web_link(link) {
        return follow_web_link(app, link);
    }
    come_forward(app)?;
    match linked_page(link) {
        Some(page) if !open_page(app, &page)? => show(app, View::Instances),
        _ => Ok(()),
    }
}

/// As the default browser we get the links of every program. We keep the ones of
/// an instance, and the rest goes to the browser without bothering anyone.
fn follow_web_link(app: &AppHandle, link: &Url) -> tauri::Result<()> {
    if !has_credentials(link) && open_page(app, link)? {
        return come_forward(app);
    }
    // The system uncovers us to hand over the link; go back before the browser
    // comes, so that it is the one left in front.
    #[cfg(target_os = "macos")]
    if app.state::<Shell>().lock().hidden.was_until(Instant::now()) {
        hide(app)?;
    }
    open_externally(app, link);
    Ok(())
}

/// Goes to the tab of a page or opens one. `false` if it is of no instance.
fn open_page(app: &AppHandle, page: &Url) -> tauri::Result<bool> {
    let shell = app.state::<Shell>();
    let (open, owner) = {
        let state = shell.lock();
        let open = state.tabs.list().iter().find(|tab| tab.url == *page);
        // Two accounts on one server: the one in use goes first.
        let active = state.tabs.active().and_then(|id| state.tabs.get(id));
        let active = active.map(|tab| tab.instance);
        let mut owners = state.instances.iter().filter(|one| one.owns(page));
        let first = owners.clone().next();
        let owner = owners.find(|one| Some(one.id) == active).or(first);
        (open.map(|tab| tab.id), owner.map(|one| one.id))
    };
    match (open, owner) {
        (Some(tab), _) => activate_tab(app, tab)?,
        (None, Some(owner)) => {
            open_tab(app, owner, page.clone())?;
        }
        (None, None) => return Ok(false),
    }
    Ok(true)
}

/// Remembers who sent a notification and returns a number for it. A watcher has
/// no tab.
pub fn note(app: &AppHandle, tab: Option<TabId>, instance: InstanceId) -> i32 {
    let shell = app.state::<Shell>();
    let mut state = shell.lock();
    let id = state
        .notices
        .back()
        .map_or(1, |(last, ..)| last.wrapping_add(1));
    state.notices.push_back((id, tab, instance));
    if state.notices.len() > 100 {
        state.notices.pop_front();
    }
    id
}

/// Goes to the tab a notification came from, or to another one of its instance
/// if it was closed or a watcher sent it.
pub fn answer_notification(app: &AppHandle, notification: i32) -> tauri::Result<()> {
    come_forward(app)?;
    let target = {
        let shell = app.state::<Shell>();
        let state = shell.lock();
        let notices = state.notices.iter();
        let notice = notices.rev().find(|(id, ..)| *id == notification);
        notice.and_then(|(_, tab, instance)| {
            let tabs = state.tabs.list();
            let same = tabs.iter().find(|one| Some(one.id) == *tab);
            let other = || tabs.iter().find(|one| one.instance == *instance);
            same.or_else(other).map(|tab| tab.id)
        })
    };
    target.map_or(Ok(()), |tab| activate_tab(app, tab))
}

/// The system says whether the person can see the window. When they can again, the
/// tabs in sight that went to sleep meanwhile wake by themselves, without a click.
#[cfg(target_os = "macos")]
pub fn set_seen(app: &AppHandle, seen: bool) {
    let shell = app.state::<Shell>();
    let now = Instant::now();
    let (since, uncovered) = {
        let mut state = shell.lock();
        if !seen {
            state.unseen.get_or_insert(now);
            return;
        }
        (state.unseen.take(), state.hidden.was_until(now))
    };
    // It was in sight already.
    let Some(since) = since else { return };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // The system uncovers a hidden app to hand it a link, and the app hides again
        // if the link is for the browser. Nobody saw the window then, so it waits to
        // know: the tabs stay asleep, and the time out of sight goes on counting.
        if uncovered {
            tokio::time::sleep(UNCOVERED).await;
            if app.state::<Shell>().lock().was_a_glimpse(since) {
                return;
            }
        }
        if sleeps_in_sight(&app.state::<Shell>().lock()) {
            // Loading a page is not for the main thread, where the system says this.
            tauri::async_runtime::spawn_blocking(move || show_active(&app));
        }
    });
}

/// Whether a tab in sight has no page.
#[cfg(target_os = "macos")]
fn sleeps_in_sight(state: &State) -> bool {
    let asleep = |id: &TabId| state.tabs.get(*id).is_some_and(|tab| tab.asleep);
    state.tabs.in_sight().iter().any(asleep)
}

/// Cmd+H does not ask us. The window loses the keyboard a little before the app
/// counts as hidden, so this looks from the next turn of the main thread.
#[cfg(target_os = "macos")]
fn notice_hiding(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let handle = app.clone();
        app.run_on_main_thread(move || {
            if crate::macos::is_hidden() {
                handle.state::<Shell>().lock().hidden = Hidden::Yes;
            }
        })
    });
}

#[cfg(target_os = "macos")]
fn hide(app: &AppHandle) -> tauri::Result<()> {
    app.state::<Shell>().lock().hidden = Hidden::Yes;
    app.hide()
}

pub fn come_forward(app: &AppHandle) -> tauri::Result<()> {
    let window = window(app)?;
    window.unminimize()?;
    window.show()?;
    window.set_focus()
}

pub fn show(app: &AppHandle, view: View) -> tauri::Result<()> {
    app.state::<Shell>().lock().view = view;
    layout(app)
}

/// `revealed` says whether the mouse is on the tabs, which keeps them out.
pub fn set_preferences(
    app: &AppHandle,
    preferences: Preferences,
    revealed: bool,
) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    let same_side = {
        let mut state = shell.lock();
        let same_side = state.preferences.tabs_side == preferences.tabs_side;
        state.preferences = preferences;
        state.revealed = revealed && preferences.tabs_hidden;
        same_side
    };
    store::save(&shell.folder.join("preferences.json"), &preferences)?;
    if same_side {
        glide_all(app)
    } else {
        place_all(app)
    }
}

pub fn reveal_tabs(app: &AppHandle, visible: bool) -> tauri::Result<()> {
    {
        let shell = app.state::<Shell>();
        let mut state = shell.lock();
        let revealed = visible && state.preferences.tabs_hidden;
        if state.revealed == revealed {
            return Ok(());
        }
        state.revealed = revealed;
    }
    glide_all(app)
}

pub fn active_webview(app: &AppHandle) -> Option<Webview> {
    let shell = app.state::<Shell>();
    let state = shell.lock();
    let tab = state.tabs.get(state.tabs.active()?)?;
    app.get_webview(&tab_label(tab))
}

pub fn window(app: &AppHandle) -> tauri::Result<Window> {
    app.get_window(WINDOW).ok_or(tauri::Error::WindowNotFound)
}

/// Our interface and the page, in that order.
pub fn areas(window: &Window, snapshot: &Snapshot) -> tauri::Result<(Area, Area)> {
    let size: LogicalSize<f64> = window.inner_size()?.to_logical(window.scale_factor()?);
    let cover = if snapshot.view == View::Page {
        Cover::Page {
            revealed: snapshot.revealed,
        }
    } else {
        Cover::Full
    };
    Ok(arrange(
        (size.width, size.height),
        snapshot.preferences,
        cover,
        FLOATING,
        HIDDEN_EDGE,
    ))
}

/// Which tabs share the area of the page, and what each one takes.
pub fn panes(snapshot: &Snapshot, page: Area) -> Vec<(TabId, Area)> {
    match snapshot.in_sight[..] {
        [left, right] => {
            let [first, second] = page.halves();
            vec![(left, first), (right, second)]
        }
        _ => snapshot.active.into_iter().map(|tab| (tab, page)).collect(),
    }
}

fn place(webview: &Webview, area: Area) -> tauri::Result<()> {
    webview.set_bounds(Rect {
        position: LogicalPosition::new(area.x, area.y).into(),
        size: LogicalSize::new(area.width, area.height).into(),
    })?;
    #[cfg(target_os = "macos")]
    webview.with_webview(|platform| crate::macos::fill_title_bar(&platform))?;
    Ok(())
}

/// Puts everything in place and gives the keyboard to whatever is in front.
fn layout(app: &AppHandle) -> tauri::Result<()> {
    place_all(app)?;
    focus_front(app)
}

fn focus_front(app: &AppHandle) -> tauri::Result<()> {
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let snapshot = handle.state::<Shell>().snapshot();
        let front = match snapshot.view {
            View::Page if snapshot.finding.is_some() => handle.get_webview(SEEKER),
            View::Page => active_webview(&handle),
            _ => handle.get_webview(UI),
        };
        if let Some(webview) = front {
            let _ = webview.set_focus();
        }
    })
}

/// Where the box to find a text goes, while it shows.
pub fn seeker_area(snapshot: &Snapshot, (interface, page): (Area, Area)) -> Option<Area> {
    snapshot.finding?;
    let mut panes = panes(snapshot, page).into_iter();
    let (_, pane) = panes.find(|(tab, _)| Some(*tab) == snapshot.active)?;
    Some(corner(pane, interface, snapshot.preferences.tabs_side))
}

/// Shows, moves or hides the box to find a text and leaves the rest where it is,
/// also halfway through a glide.
fn place_seeker(app: &AppHandle) -> tauri::Result<()> {
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let _ = place_seeker_now(&handle);
        changed(&handle);
    })
}

fn place_seeker_now(app: &AppHandle) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    let snapshot = shell.snapshot();
    let placed = shell.lock().placed;
    let area = placed.and_then(|placed| seeker_area(&snapshot, placed));
    let Some(webview) = app.get_webview(SEEKER) else {
        return Ok(());
    };
    match area {
        Some(area) => {
            place(&webview, area)?;
            webview.show()
        }
        None => webview.hide(),
    }
}

/// Runs on the main thread, one at a time, so that the last change wins. It
/// stops a glide halfway.
fn place_all(app: &AppHandle) -> tauri::Result<()> {
    let handle = app.clone();
    app.run_on_main_thread(move || {
        handle.state::<Shell>().lock().glide = None;
        let _ = place_now(&handle);
        changed(&handle);
    })
}

/// Like `place_all`, but the tabs and the page move there a step each frame:
/// in one jump the eye loses where they went. It starts from wherever they
/// are, also halfway through another glide.
fn glide_all(app: &AppHandle) -> tauri::Result<()> {
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let shell = handle.state::<Shell>();
        let in_front = shell.lock().view == View::Page;
        let placed = shell.lock().placed;
        let (Some(from), true) = (placed, in_front) else {
            shell.lock().glide = None;
            let _ = place_now(&handle);
            changed(&handle);
            return;
        };
        let started = Instant::now();
        shell.lock().glide = Some(Glide { from, started });
        // At once, so that they come with the tabs and leave with them rather
        // than float over the page while the tabs move.
        #[cfg(target_os = "macos")]
        if let Ok(window) = window(&handle) {
            let snapshot = shell.snapshot();
            let visible = snapshot.revealed || !snapshot.preferences.tabs_hidden;
            let _ = crate::macos::show_window_buttons(&window, visible);
        }
        changed(&handle);
    })?;
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let end = Instant::now() + GLIDE + FRAME * 4;
        while Instant::now() < end {
            tokio::time::sleep(FRAME).await;
            let app = handle.clone();
            let _ = handle.run_on_main_thread(move || {
                let _ = glide_step(&app);
            });
        }
    });
    Ok(())
}

/// One frame of a glide; the last one puts everything in its place.
fn glide_step(app: &AppHandle) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    let Some(Glide { from, started }) = shell.lock().glide else {
        return Ok(());
    };
    let progress = glide(started.elapsed());
    if progress >= 1.0 {
        shell.lock().glide = None;
        place_now(app)?;
        changed(app);
        return Ok(());
    }
    let window = window(app)?;
    let snapshot = shell.snapshot();
    let (interface, page) = areas(&window, &snapshot)?;
    let now = (
        from.0.toward(interface, progress),
        from.1.toward(page, progress),
    );
    if let Some(ui) = app.get_webview(UI) {
        place(&ui, now.0)?;
    }
    for (tab, area) in panes(&snapshot, now.1) {
        if let Some(webview) = page_of(app, tab) {
            place(&webview, area)?;
        }
    }
    if let (Some(area), Some(webview)) = (seeker_area(&snapshot, now), app.get_webview(SEEKER)) {
        place(&webview, area)?;
    }
    shell.lock().placed = Some(now);
    Ok(())
}

/// Puts our interface and the tabs in sight in place and hides the other tabs.
fn place_now(app: &AppHandle) -> tauri::Result<()> {
    let window = window(app)?;
    let shell = app.state::<Shell>();
    let snapshot = shell.snapshot();
    let (interface, page) = areas(&window, &snapshot)?;
    let page_in_front = snapshot.view == View::Page;

    #[cfg(target_os = "macos")]
    {
        let visible = !page_in_front || snapshot.revealed || !snapshot.preferences.tabs_hidden;
        crate::macos::show_window_buttons(&window, visible)?;
        // Also while the buttons are hidden: only the edge of the tabs is in sight
        // then, and making room as they glide out would jump.
        shell.lock().window_buttons = !window.is_fullscreen()?;
    }
    if let Some(ui) = app.get_webview(UI) {
        place(&ui, interface)?;
    }
    let panes = panes(&snapshot, page);
    for tab in &snapshot.tabs {
        let Some(webview) = app.get_webview(&tab_label(tab)) else {
            continue;
        };
        let pane = panes.iter().find(|(id, _)| *id == tab.id && page_in_front);
        if let Some((_, area)) = pane {
            place(&webview, *area)?;
            webview.show()?;
        } else {
            webview.hide()?;
        }
    }
    shell.lock().placed = Some((interface, page));
    place_seeker_now(app)
}

fn changed(app: &AppHandle) {
    let shell = app.state::<Shell>();
    shell.changed.notify_one();
    shell.look.notify_one();
    let unread = {
        let mut state = shell.lock();
        let unread = state.tabs.unread(state.heard());
        (std::mem::replace(&mut state.badge, unread) != unread).then_some(unread)
    };
    // Windows has no number for the icon, and there this does nothing.
    if let (Some(unread), Ok(window)) = (unread, window(app)) {
        let _ = window.set_badge_count((unread > 0).then_some(unread.into()));
    }
    let snapshot = shell.snapshot();
    let _ = app.emit_to(SEEKER, "finding", snapshot.finding);
    let _ = app.emit_to(UI, "state", snapshot);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_in_sight_sleeps_only_for_memory_and_once_nobody_sees_the_window() {
        let (now, never) = (Duration::ZERO, Duration::MAX);
        let mut state = State::default();
        let memory = |away| Why::Memory { grace: now, away };
        assert_eq!(state.keeps(memory(now)), Keeps::Sight);
        state.unseen = Some(Instant::now());
        assert_eq!(state.keeps(memory(now)), Keeps::Nothing);
        // Not yet for long enough.
        assert_eq!(state.keeps(memory(never)), Keeps::Sight);
        // The person and the passing of time leave the tabs in sight alone.
        assert_eq!(state.keeps(Why::Asked), Keeps::Sight);
        assert_eq!(state.keeps(Why::Idle(now)), Keeps::SightOrInstance);
    }

    #[test]
    fn a_tab_that_the_person_went_to_or_pinned_meanwhile_stays_awake() {
        let (now, never) = (Duration::ZERO, Duration::MAX);
        let memory = |grace| Why::Memory { grace, away: never };
        let mut state = State::default();
        let address = Url::parse("https://a.test/").unwrap();
        let instance = InstanceId::random();
        let [first, second] = [(); 2].map(|()| state.tabs.open(instance, address.clone()));
        state.tabs.activate(second);
        assert!(state.may_sleep(first, memory(now)));
        assert!(state.may_sleep(first, Why::Idle(now)));
        // It has not been out of sight for long enough.
        assert!(!state.may_sleep(first, memory(never)));
        assert!(!state.may_sleep(first, Why::Idle(never)));
        // The person went to it.
        state.tabs.activate(first);
        assert!(!state.may_sleep(first, memory(now)));
        // The person pinned it, and only they send it to sleep then.
        state.tabs.activate(second);
        state.tabs.pin(first, true);
        assert!(!state.may_sleep(first, memory(now)));
        assert!(!state.may_sleep(first, Why::Idle(now)));
        assert!(state.may_sleep(first, Why::Asked));
    }

    #[test]
    fn the_last_page_of_an_instance_goes_only_if_it_frees_more_than_its_watcher_takes() {
        let megabytes = |count: u64| count << 20;
        // With another page of its instance awake, all of it comes back.
        assert_eq!(freed(megabytes(200), false), Some(megabytes(200)));
        assert_eq!(freed(megabytes(200), true), None);
        assert_eq!(freed(megabytes(299), true), None);
        assert_eq!(freed(megabytes(300), true), Some(megabytes(150)));
        assert_eq!(freed(megabytes(1400), true), Some(megabytes(1250)));
    }

    #[test]
    fn a_system_short_of_memory_takes_all_the_pages_and_sooner_when_it_is_critical() {
        assert_eq!(allowance(1), (BUDGET, BUDGET_GRACE));
        assert_eq!(allowance(2), (0, BUDGET_GRACE));
        assert_eq!(allowance(4), (0, HEAVY_SLEEP_AFTER));
        // A level that the system does not have today counts as the one below it.
        assert_eq!(allowance(3), (0, BUDGET_GRACE));
        assert_eq!(allowance(0), (BUDGET, BUDGET_GRACE));
        assert!(HEAVY_SLEEP_AFTER < BUDGET_GRACE);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_glimpse_of_the_window_does_not_count_as_seeing_it() {
        let hidden = Instant::now();
        let [first, second, third] = [1, 2, 3].map(|seconds| hidden + Duration::from_secs(seconds));
        let mut state = State::default();
        // It stayed in sight: the person came back.
        assert!(!state.was_a_glimpse(hidden));
        assert_eq!(state.unseen, None);
        // It went again, and the time out of sight counts from before.
        state.unseen = Some(first);
        assert!(state.was_a_glimpse(hidden));
        assert_eq!(state.unseen, Some(hidden));
        // Two links, one right after the other: each glimpse ends with the window out
        // of sight since the one before, and the oldest time is the one that counts.
        state.unseen = Some(third);
        assert!(state.was_a_glimpse(hidden));
        assert!(state.was_a_glimpse(second));
        assert_eq!(state.unseen, Some(hidden));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn only_a_link_right_after_uncovering_hides_again() {
        let start = Instant::now();
        let mut hidden = Hidden::No;
        hidden.uncover(start);
        assert!(!hidden.was_until(start));
        hidden = Hidden::Yes;
        assert!(hidden.was_until(start));
        hidden.uncover(start);
        assert!(hidden.was_until(start + Duration::from_millis(300)));
        // The person came back and is working.
        hidden.uncover(start + Duration::from_secs(5));
        assert!(!hidden.was_until(start + Duration::from_secs(5)));
    }
}
