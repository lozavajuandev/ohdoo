//! Four corrections to how Tauri behaves on macOS, plus the menu, opening at login,
//! what a page weighs and whether anybody can see the window.
//!
//! Two replace one Objective-C method and call the original, one adds a method
//! that is missing and the last changes the keys of the menu. Remove each one
//! when upstream fixes the problem; `selftest` shows whether it is still needed.
#![allow(unsafe_code)]

use std::{cell::Cell, ffi::CStr, mem, ptr, sync::OnceLock};

use block2::{Block, RcBlock};
use client_core::{Frame, InstanceId};
use objc2::{
    MainThreadMarker, ffi, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, Imp, Sel},
    sel,
};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSEvent, NSEventModifierFlags, NSMenu,
    NSView, NSWindow, NSWindowButton, NSWindowDidChangeOcclusionStateNotification,
    NSWindowOcclusionState, NSWindowOrderingMode,
};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSDate, NSEdgeInsets, NSLocale, NSNotification,
    NSNotificationCenter, NSString, NSUUID,
};
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use objc2_web_kit::{WKFrameInfo, WKNavigationAction, WKWebView, WKWebsiteDataStore};
use tauri::{
    AppHandle, Manager, Wry,
    menu::{
        AboutMetadata, CheckMenuItem, CheckMenuItemBuilder, Menu, MenuBuilder, MenuItemBuilder,
        SubmenuBuilder,
    },
    webview::PlatformWebview,
};
use tokio::sync::oneshot;

type KeyDown = unsafe extern "C-unwind" fn(&NSView, Sel, &NSEvent);
type DecidePolicy =
    unsafe extern "C-unwind" fn(&AnyObject, Sel, &WKWebView, &WKNavigationAction, *mut AnyObject);

type ConfirmLeaving = unsafe extern "C-unwind" fn(
    &AnyObject,
    Sel,
    &WKWebView,
    &NSString,
    &WKFrameInfo,
    &Block<dyn Fn(Bool)>,
);

static KEY_DOWN: OnceLock<KeyDown> = OnceLock::new();
static DECIDE_POLICY: OnceLock<DecidePolicy> = OnceLock::new();

thread_local! {
    static FRAME: Cell<Option<Frame>> = const { Cell::new(None) };
}

/// The frame of the navigation being decided. WebKit asks about every frame and
/// wry does not pass on which one it is.
pub fn navigating_frame() -> Option<Frame> {
    FRAME.get()
}

/// Call once, on the main thread, with any webview of the window.
pub fn install(webview: &PlatformWebview) {
    // Lets the self-test show that the corrections are still needed.
    #[cfg(feature = "selftest")]
    if std::env::var_os("SELFTEST_WITHOUT_CORRECTIONS").is_some() {
        return;
    }
    if let Some(main) = MainThreadMarker::new()
        && let Some(menu) = NSApplication::sharedApplication(main).mainMenu()
    {
        correct_keys(&menu);
    }
    // SAFETY: both pointers are valid during `with_webview`, which runs on the
    // main thread. The replacements have the signatures AppKit and WebKit
    // declare for these methods.
    unsafe {
        let window = &*webview.ns_window().cast::<NSWindow>();
        if let Some(view) = window.contentView() {
            let class = AnyObject::class(&view);
            let new = mem::transmute::<KeyDown, Imp>(key_down);
            if let Some(old) = replace(class, c"TaoView", sel!(keyDown:), new) {
                let _ = KEY_DOWN.set(mem::transmute::<Imp, KeyDown>(old));
            }
        }
        let view = &*webview.inner().cast::<WKWebView>();
        if let Some(delegate) = view.navigationDelegate() {
            let delegate: &AnyObject = (*delegate).as_ref();
            let method = sel!(webView:decidePolicyForNavigationAction:decisionHandler:);
            let new = mem::transmute::<DecidePolicy, Imp>(decide_policy);
            if let Some(old) = replace(delegate.class(), c"WryNavigationDelegate", method, new) {
                let _ = DECIDE_POLICY.set(mem::transmute::<Imp, DecidePolicy>(old));
            }
        }
        if let Some(delegate) = view.UIDelegate() {
            let delegate: &AnyObject = (*delegate).as_ref();
            answer_before_unload(delegate.class());
        }
    }
}

/// WebKit only sends `beforeunload` to the pages of an app that can ask the
/// person whether to leave, and wry cannot. Odoo saves the record being edited
/// on that event, so without this a reload loses it. WebKit looks for the method
/// when a webview gets its delegate: this has to run before any tab opens.
unsafe fn answer_before_unload(class: &AnyClass) {
    let method =
        sel!(_webView:runBeforeUnloadConfirmPanelWithMessage:initiatedByFrame:completionHandler:);
    // Returns nothing and takes the object, the selector, three objects and a block.
    let types = c"v@:@@@@?";
    // SAFETY: the types are the ones of `confirm_leaving`, which WebKit declares
    // in `WKUIDelegatePrivate.h`. If the class has the method, nothing changes.
    unsafe {
        let new = mem::transmute::<ConfirmLeaving, Imp>(confirm_leaving);
        ffi::class_addMethod(
            std::ptr::from_ref(class).cast_mut(),
            method,
            new,
            types.as_ptr(),
        );
    }
}

/// Only when the page asks for it: Odoo does if it could not save.
unsafe extern "C-unwind" fn confirm_leaving(
    _this: &AnyObject,
    _method: Sel,
    _webview: &WKWebView,
    _message: &NSString,
    _frame: &WKFrameInfo,
    reply: &Block<dyn Fn(Bool)>,
) {
    // Nobody is there to answer.
    if cfg!(feature = "selftest") {
        return reply.call((Bool::NO,));
    }
    let leaves = MainThreadMarker::new().is_none_or(|main| {
        let [title, text, leave, stay] = if in_spanish() {
            [
                "¿Salir de esta página?",
                "Es posible que los cambios no se hayan guardado.",
                "Salir",
                "Quedarme",
            ]
        } else {
            [
                "Leave this page?",
                "Your changes may not be saved.",
                "Leave",
                "Stay",
            ]
        };
        let alert = NSAlert::new(main);
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(text));
        alert.addButtonWithTitle(&NSString::from_str(stay));
        alert.addButtonWithTitle(&NSString::from_str(leave));
        alert.runModal() != NSAlertFirstButtonReturn
    });
    reply.call((Bool::new(leaves),));
}

/// The menu library writes every key in lowercase, and macOS then ignores Shift:
/// the item for Cmd+Shift+K would answer to Cmd+K, which belongs to Odoo.
///
/// It has no plus sign either. What it calls Cmd+Shift+= is Cmd++ here, which is
/// one key in Spanish and two in English. Cmd+= is there for those who do not
/// press Shift, as in any browser, and the menu does not show it.
fn correct_keys(menu: &NSMenu) {
    for item in menu.itemArray() {
        if let Some(menu) = item.submenu() {
            correct_keys(&menu);
        }
        let shift = NSEventModifierFlags::Shift;
        let modifiers = item.keyEquivalentModifierMask();
        let is_equals = item.keyEquivalent().to_string() == "=";
        if is_equals && modifiers.contains(shift) {
            item.setKeyEquivalent(&NSString::from_str("+"));
            item.setKeyEquivalentModifierMask(modifiers.difference(shift));
        } else if is_equals {
            item.setHidden(true);
            item.setAllowsKeyEquivalentWhenHidden(true);
        } else if modifiers.contains(shift) {
            let key = item.keyEquivalent().to_string().to_uppercase();
            item.setKeyEquivalent(&NSString::from_str(&key));
        }
    }
}

/// Returns the original implementation, or `None` if the class is not the one
/// we expect, in which case nothing changes.
unsafe fn replace(class: &AnyClass, name: &CStr, method: Sel, new: Imp) -> Option<Imp> {
    let matches = class
        .name()
        .to_bytes()
        .windows(name.count_bytes())
        .any(|w| w == name.to_bytes());
    let method = class.instance_method(method).filter(|_| matches);
    debug_assert!(method.is_some(), "{:?} changed upstream", class.name());
    method.map(|method| unsafe { method.set_implementation(new) })
}

/// A key the page did not use climbs to the window's view, which types it again
/// and leaves invisible characters in the field. Drop it there.
/// <https://github.com/tauri-apps/tauri/issues/10194>
unsafe extern "C-unwind" fn key_down(this: &NSView, method: Sel, event: &NSEvent) {
    let focused = this.window().and_then(|window| window.firstResponder());
    let is_focused = focused.is_some_and(|f| std::ptr::eq::<NSView>((&raw const *f).cast(), this));
    if is_focused && let Some(original) = KEY_DOWN.get() {
        unsafe { original(this, method, event) };
    }
}

unsafe extern "C-unwind" fn decide_policy(
    this: &AnyObject,
    method: Sel,
    webview: &WKWebView,
    action: &WKNavigationAction,
    reply: *mut AnyObject,
) {
    // No target frame means a new window, which has its own handler.
    let frame = unsafe { action.targetFrame() }.map(|frame| {
        if unsafe { frame.isMainFrame() } {
            Frame::Main
        } else {
            Frame::Embedded
        }
    });
    FRAME.set(Some(frame.unwrap_or(Frame::Main)));
    if let Some(original) = DECIDE_POLICY.get() {
        unsafe { original(this, method, webview, action, reply) };
    }
    FRAME.set(None);
}

/// Lets a webview use the space behind the title bar. WebKit would otherwise
/// push its content down by the height of the bar. Call it after every move.
pub fn fill_title_bar(webview: &PlatformWebview) {
    // SAFETY: the view is valid during `with_webview`, on the main thread.
    let view = unsafe { &*webview.inner().cast::<NSView>() };
    let inset = |top| NSEdgeInsets {
        top,
        left: 0.0,
        bottom: 0.0,
        right: 0.0,
    };
    view.setAdditionalSafeAreaInsets(inset(0.0));
    view.setAdditionalSafeAreaInsets(inset(-view.safeAreaInsets().top));
}

/// Puts a page behind our interface, so that hidden tabs can slide over it.
pub fn send_to_back(webview: &PlatformWebview) {
    // SAFETY: as above.
    let view = unsafe { &*webview.inner().cast::<NSView>() };
    if let Some(parent) = unsafe { view.superview() } {
        parent.addSubview_positioned_relativeTo(view, NSWindowOrderingMode::Below, None);
    }
}

/// The same round corners as `#seek` in `ui/style.css`. A webview without a
/// background needs a private setting of WebKit, so this cuts the view instead.
pub fn round_corners(webview: &PlatformWebview) {
    // SAFETY: the view is valid during `with_webview`, on the main thread, and every
    // layer answers both selectors with these types.
    unsafe {
        let view = &*webview.inner().cast::<NSView>();
        view.setWantsLayer(true);
        let layer: Option<Retained<AnyObject>> = msg_send![view, layer];
        if let Some(layer) = layer {
            let _: () = msg_send![&*layer, setCornerRadius: 10.0_f64];
            let _: () = msg_send![&*layer, setMasksToBounds: true];
        }
    }
}

/// Two fingers sideways go back and forward, as in Safari. The page keeps the
/// gesture where it has something to scroll that way.
pub fn swipe_through_history(webview: &PlatformWebview) {
    // SAFETY: the webview is valid during `with_webview`, on the main thread.
    unsafe {
        let view = &*webview.inner().cast::<WKWebView>();
        view.setAllowsBackForwardNavigationGestures(true);
    }
}

/// Loads the page and its files again without what WebKit kept of them.
pub fn reload_from_origin(webview: &PlatformWebview) {
    // SAFETY: the webview is valid during `with_webview`, on the main thread.
    unsafe {
        let view = &*webview.inner().cast::<WKWebView>();
        view.reloadFromOrigin();
    }
}

/// How many bytes of memory the process of a page takes, which is the number that
/// Activity Monitor shows for it. `None` if the page has no process, or if WebKit
/// no longer says which one it is: that method is private.
pub fn footprint(webview: &PlatformWebview) -> Option<u64> {
    let process = sel!(_webProcessIdentifier);
    // SAFETY: the webview is valid during `with_webview`, on the main thread, and
    // gets the selector only if it answers it: it takes nothing and returns a
    // `pid_t`. The system writes one `rusage_info_v2` where the pointer says, which
    // is what the flavor asks for and what is there. Zeros are valid in all its fields.
    unsafe {
        let view = &*webview.inner().cast::<AnyObject>();
        if !view.class().responds_to(process) {
            return None;
        }
        let pid: libc::pid_t = msg_send![view, _webProcessIdentifier];
        if pid <= 0 {
            return None;
        }
        let mut usage: libc::rusage_info_v2 = mem::zeroed();
        let read = libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&raw mut usage).cast());
        (read == 0).then_some(usage.ri_phys_footprint)
    }
}

/// How short of memory the whole system is: 1 when it has enough, 2 when it warns
/// and 4 when it is critical. `None` if the system does not say.
pub fn memory_pressure() -> Option<i32> {
    let mut level: libc::c_int = 0;
    let mut size = mem::size_of::<libc::c_int>();
    // SAFETY: the name ends in a zero, and the system writes no more than `size`
    // bytes where the first pointer says, which is the `int` that this name holds.
    // Nothing is written to the system.
    let read = unsafe {
        libc::sysctlbyname(
            c"kern.memorystatus_vm_pressure_level".as_ptr(),
            (&raw mut level).cast(),
            &raw mut size,
            ptr::null_mut(),
            0,
        )
    };
    (read == 0 && size == mem::size_of::<libc::c_int>()).then_some(level)
}

/// Tells `seen` whether the person can see any of the window, now and each time
/// that changes. They cannot while the app is hidden, the window is minimized,
/// covered by others or in another space, or the screen is locked or asleep. Call
/// it once, on the main thread, which is also where `seen` runs.
pub fn watch_sight(window: &tauri::Window, seen: impl Fn(bool) + Send + Sync + 'static) {
    // A window is for the main thread only.
    if MainThreadMarker::new().is_none() {
        return;
    }
    let Ok(window) = window.ns_window() else {
        return;
    };
    // SAFETY: the window is alive and this is the main thread.
    let window = unsafe { &*window.cast::<NSWindow>() };
    seen(is_in_sight(window));
    let changed = RcBlock::new(move |notification: ptr::NonNull<NSNotification>| {
        // SAFETY: AppKit passes a valid notification for the call.
        let window = unsafe { notification.as_ref() }.object();
        let window = window
            .as_deref()
            .and_then(AnyObject::downcast_ref::<NSWindow>);
        if let Some(window) = window {
            seen(is_in_sight(window));
        }
    });
    // SAFETY: the block takes what every notification passes and holds nothing that
    // is tied to a thread. AppKit posts this one on the main thread, and without a
    // queue the block runs right there. The center copies the block and keeps it,
    // with the observer that it returns, for as long as the app runs, and the
    // window lasts as long.
    unsafe {
        let _ = NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSWindowDidChangeOcclusionStateNotification),
            Some(window.as_ref()),
            None,
            &changed,
        );
    }
}

fn is_in_sight(window: &NSWindow) -> bool {
    let state = window.occlusionState();
    state.contains(NSWindowOcclusionState::Visible)
}

/// Hides the close, minimize and zoom buttons together with the tabs.
pub fn show_window_buttons(window: &tauri::Window, visible: bool) -> tauri::Result<()> {
    let window = window.clone();
    window.clone().run_on_main_thread(move || {
        let Ok(window) = window.ns_window() else {
            return;
        };
        // SAFETY: the window is alive and this is the main thread.
        let window = unsafe { &*window.cast::<NSWindow>() };
        for button in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            if let Some(button) = window.standardWindowButton(button) {
                button.setHidden(!visible);
            }
        }
    })
}

/// Deletes every cookie, file and worker of a profile and waits until it is done.
pub async fn empty_profile(app: &AppHandle, id: InstanceId) -> tauri::Result<()> {
    let (sender, receiver) = oneshot::channel();
    app.run_on_main_thread(move || {
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        let sender = Cell::new(Some(sender));
        let done = RcBlock::new(move || {
            if let Some(sender) = sender.take() {
                let _ = sender.send(());
            }
        });
        // SAFETY: called on the main thread, and the store copies the block.
        unsafe {
            let store = profile(id, main);
            let everything = WKWebsiteDataStore::allWebsiteDataTypes(main);
            let start = NSDate::dateWithTimeIntervalSince1970(0.0);
            store.removeDataOfTypes_modifiedSince_completionHandler(&everything, &start, &done);
        }
    })?;
    let _ = receiver.await;
    Ok(())
}

unsafe fn profile(id: InstanceId, main: MainThreadMarker) -> Retained<WKWebsiteDataStore> {
    let id = NSUUID::from_bytes(id.as_bytes());
    unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&id, main) }
}

/// How many sites still have data in a profile.
#[cfg(feature = "selftest")]
pub async fn sites_with_data(app: &AppHandle, id: InstanceId) -> tauri::Result<usize> {
    let (sender, receiver) = oneshot::channel();
    app.run_on_main_thread(move || {
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        let sender = Cell::new(Some(sender));
        let done = RcBlock::new(
            move |records: std::ptr::NonNull<
                objc2_foundation::NSArray<objc2_web_kit::WKWebsiteDataRecord>,
            >| {
                if let Some(sender) = sender.take() {
                    // SAFETY: WebKit passes a valid array for the call.
                    let _ = sender.send(unsafe { records.as_ref() }.count());
                }
            },
        );
        // SAFETY: as above.
        unsafe {
            let everything = WKWebsiteDataStore::allWebsiteDataTypes(main);
            profile(id, main).fetchDataRecordsOfTypes_completionHandler(&everything, &done);
        }
    })?;
    Ok(receiver.await.unwrap_or(usize::MAX))
}

/// Whether the person has the system in Spanish, which is what decides the
/// language of our interface too.
pub fn in_spanish() -> bool {
    NSLocale::preferredLanguages()
        .firstObject()
        .is_some_and(|language| language.to_string().starts_with("es"))
}

/// Whether the system opens the app when the person starts their session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Login {
    Off,
    On,
    /// The person turned it off in the settings of the system, and only there it
    /// comes back.
    Refused,
}

pub fn login() -> Login {
    // SAFETY: it has no conditions, and says how things are now.
    let status = unsafe { SMAppService::mainAppService().status() };
    match status {
        SMAppServiceStatus::Enabled => Login::On,
        SMAppServiceStatus::RequiresApproval => Login::Refused,
        _ => Login::Off,
    }
}

/// Where the app cannot do it, it opens the settings of the system, where the person can.
pub fn set_login(on: bool) {
    // SAFETY: as above. An app may always ask for itself.
    unsafe {
        let service = SMAppService::mainAppService();
        let done = if on {
            service.registerAndReturnError()
        } else {
            service.unregisterAndReturnError()
        };
        let expected = if on { Login::On } else { Login::Off };
        if done.is_err() || login() != expected {
            SMAppService::openSystemSettingsLoginItems();
        }
    }
}

/// Whether the system opened the app at the start of a session, and not the person. It
/// knows only while the app starts.
pub fn started_at_login() -> bool {
    const OPEN_APPLICATION: u32 = u32::from_be_bytes(*b"oapp");
    const PROPERTIES: u32 = u32::from_be_bytes(*b"prdt");
    const AT_LOGIN: u32 = u32::from_be_bytes(*b"lgit");
    let event = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent();
    event.is_some_and(|event| {
        // SAFETY: the types are the ones of the headers, where both codes are four bytes.
        let (what, why): (u32, Option<Retained<NSAppleEventDescriptor>>) = unsafe {
            (
                msg_send![&event, eventID],
                msg_send![&event, paramDescriptorForKeyword: PROPERTIES],
            )
        };
        what == OPEN_APPLICATION && why.is_some_and(|why| why.enumCodeValue() == AT_LOGIN)
    })
}

/// The entry of the menu of the app that says whether it opens at login.
struct LoginCheck(CheckMenuItem<Wry>);

/// Makes that entry say how things are. A click turns the check around by itself,
/// whether or not it could be done.
pub fn check_login(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(check) = handle.try_state::<LoginCheck>() {
            let _ = check.0.set_checked(login() == Login::On);
        }
    });
}

pub fn toggle_login(app: &AppHandle) {
    set_login(login() != Login::On);
    check_login(app);
}

pub fn menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let spanish = in_spanish();
    let say = |english: &'static str, other: &'static str| if spanish { other } else { english };
    let item = |id: &str, english, other, keys: &str| {
        MenuItemBuilder::with_id(id, say(english, other))
            .accelerator(keys)
            .build(app)
    };
    let about = AboutMetadata {
        comments: Some(
            say(
                "Not affiliated with Odoo S.A.",
                "Sin relación con Odoo S.A.",
            )
            .into(),
        ),
        ..AboutMetadata::default()
    };
    let login = say("Open at Login", "Abrir al iniciar sesión");
    // `check_login` puts the mark once the app knows.
    let login = CheckMenuItemBuilder::with_id("open-at-login", login).build(app)?;
    let program = SubmenuBuilder::new(app, "Ohdoo")
        .about_with_text(say("About Ohdoo", "Acerca de Ohdoo"), Some(about))
        .separator()
        .item(&login)
        .separator()
        .hide_with_text(say("Hide Ohdoo", "Ocultar Ohdoo"))
        .hide_others_with_text(say("Hide Others", "Ocultar otros"))
        .show_all_with_text(say("Show All", "Mostrar todo"))
        .separator()
        .quit_with_text(say("Quit Ohdoo", "Salir de Ohdoo"))
        .build()?;
    app.manage(LoginCheck(login));
    let file = SubmenuBuilder::new(app, say("File", "Archivo"))
        .item(&item("new-tab", "New Tab", "Nueva pestaña", "Cmd+T")?)
        .item(&item(
            "reopen-tab",
            "Reopen Closed Tab",
            "Reabrir la pestaña cerrada",
            "Cmd+Shift+T",
        )?)
        .item(&item(
            "find",
            "Find a Tab or Instance",
            "Buscar una pestaña o instancia",
            "Cmd+Shift+K",
        )?)
        .item(&item(
            "favorite",
            "Add or Remove Favorite",
            "Agregar o quitar de favoritos",
            "Cmd+D",
        )?)
        .separator()
        .item(&item("close-tab", "Close Tab", "Cerrar pestaña", "Cmd+W")?)
        .build()?;
    let edit = SubmenuBuilder::new(app, say("Edit", "Edición"))
        .undo_with_text(say("Undo", "Deshacer"))
        .redo_with_text(say("Redo", "Rehacer"))
        .separator()
        .cut_with_text(say("Cut", "Cortar"))
        .copy_with_text(say("Copy", "Copiar"))
        .paste_with_text(say("Paste", "Pegar"))
        .select_all_with_text(say("Select All", "Seleccionar todo"))
        .separator()
        .item(&item(
            "find-in-page",
            "Find in the Page",
            "Buscar en la página",
            "Cmd+F",
        )?)
        .build()?;
    let view = SubmenuBuilder::new(app, say("View", "Visualización"))
        .item(&item("back", "Back", "Atrás", "Cmd+[")?)
        .item(&item("forward", "Forward", "Adelante", "Cmd+]")?)
        .item(&item(
            "reload",
            "Reload Page",
            "Recargar la página",
            "Cmd+R",
        )?)
        .item(&item(
            "hard-reload",
            "Reload Page From the Server",
            "Recargar la página desde el servidor",
            "Cmd+Shift+R",
        )?)
        .item(&item(
            "developer-mode",
            "Developer Mode of Odoo",
            "Modo desarrollador de Odoo",
            "Cmd+Shift+D",
        )?)
        .item(&item(
            "inspect",
            "Fields of the Record",
            "Campos del registro",
            "Cmd+Shift+I",
        )?)
        .separator()
        .item(&item("zoom-in", "Zoom In", "Ampliar", "Cmd+Shift+=")?)
        .item(&item("zoom-in", "Zoom In", "Ampliar", "Cmd+=")?)
        .item(&item("zoom-out", "Zoom Out", "Reducir", "Cmd+-")?)
        .item(&item("zoom-reset", "Actual Size", "Tamaño real", "Cmd+0")?)
        .separator()
        .item(&item(
            "hide-tabs",
            "Hide or Show Tabs",
            "Ocultar o mostrar las pestañas",
            "Cmd+Shift+S",
        )?)
        .item(&item(
            "move-tabs",
            "Tabs on the Left or on Top",
            "Pestañas a la izquierda o arriba",
            "Cmd+Shift+E",
        )?)
        .item(&item(
            "side-by-side",
            "Two Tabs Side by Side",
            "Dos pestañas lado a lado",
            "Cmd+Shift+L",
        )?)
        .separator()
        .fullscreen_with_text(say("Full Screen", "Pantalla completa"))
        .build()?;
    let window = SubmenuBuilder::new(app, say("Window", "Ventana"))
        .minimize_with_text(say("Minimize", "Minimizar"))
        .separator()
        .item(&item(
            "next-tab",
            "Next Tab",
            "Pestaña siguiente",
            "Ctrl+Tab",
        )?)
        .item(&item(
            "previous-tab",
            "Previous Tab",
            "Pestaña anterior",
            "Ctrl+Shift+Tab",
        )?)
        .separator()
        .item(&item(
            "tab-back",
            "Move Tab Back",
            "Mover la pestaña atrás",
            "Ctrl+Shift+PageUp",
        )?)
        .item(&item(
            "tab-forward",
            "Move Tab Forward",
            "Mover la pestaña adelante",
            "Ctrl+Shift+PageDown",
        )?)
        .separator()
        .item(&item("downloads", "Downloads", "Descargas", "Cmd+Alt+L")?)
        .build()?;
    MenuBuilder::new(app)
        .items(&[&program, &file, &edit, &view, &window])
        .build()
}

/// Every text of the menu, to look for one in the wrong language.
#[cfg(feature = "selftest")]
pub fn menu_texts() -> Vec<String> {
    let menu = MainThreadMarker::new().and_then(|main| {
        let app = NSApplication::sharedApplication(main);
        app.mainMenu()
    });
    let items = menu.iter().flat_map(|menu| menu.itemArray());
    let submenus = items.filter_map(|item| item.submenu());
    submenus
        .flat_map(|menu| {
            let items = menu.itemArray().into_iter().map(|item| item.title());
            std::iter::once(menu.title()).chain(items)
        })
        .map(|title| title.to_string())
        .collect()
}

/// Presses a key with Command on the menu, which works on a locked screen too.
/// `false` if no item answers to it.
#[cfg(feature = "selftest")]
pub fn press_on_menu(key: &str, shift: bool) -> bool {
    use objc2_app_kit::NSEventType;
    use objc2_foundation::NSPoint;

    let Some(main) = MainThreadMarker::new() else {
        return false;
    };
    let mut modifiers = NSEventModifierFlags::Command;
    if shift {
        modifiers |= NSEventModifierFlags::Shift;
    }
    let key = NSString::from_str(key);
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown, NSPoint::new(0.0, 0.0), modifiers, 0.0, 0, None, &key, &key, false, 0,
    );
    let menu = NSApplication::sharedApplication(main).mainMenu();
    menu.zip(event)
        .is_some_and(|(menu, event)| menu.performKeyEquivalent(&event))
}

/// How much of the top of a page the system believes to be covered.
#[cfg(feature = "selftest")]
pub fn covered_top(webview: &PlatformWebview) -> f64 {
    // SAFETY: the view is valid during `with_webview`, on the main thread.
    let view = unsafe { &*webview.inner().cast::<NSView>() };
    view.safeAreaInsets().top
}

/// Whether a click on a view gets to it, near its top and in its middle, through
/// whatever lies over it.
#[cfg(feature = "selftest")]
pub fn takes_clicks(webview: &PlatformWebview) -> bool {
    use objc2_foundation::NSPoint;

    // SAFETY: the view is valid during `with_webview`, on the main thread.
    let view = unsafe { &*webview.inner().cast::<NSView>() };
    let window = view.window().and_then(|window| window.contentView());
    // SAFETY: the superview outlives this call: the window holds it.
    let Some(frame) = window.and_then(|content| unsafe { content.superview() }) else {
        return false;
    };
    let size = view.frame().size;
    [4.0, size.height / 2.0].into_iter().all(|from_top| {
        let y = if view.isFlipped() {
            from_top
        } else {
            size.height - from_top
        };
        let at = view.convertPoint_toView(NSPoint::new(size.width / 2.0, y), None);
        frame
            .hitTest(at)
            .is_some_and(|hit| hit.isDescendantOf(view))
    })
}

/// Saves what the window server shows of our own window, title bar included.
#[cfg(feature = "selftest")]
pub fn picture(file: &std::path::Path) -> bool {
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    #[allow(deprecated)] // Its replacement asks for permission to record the screen.
    use objc2_core_graphics::CGWindowListCreateImage;
    use objc2_core_graphics::{CGWindowImageOption, CGWindowListOption};

    let Some(main) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(main);
    let Some(window) = app.windows().firstObject() else {
        return false;
    };
    let whole = CGRect::new(
        CGPoint::new(f64::INFINITY, f64::INFINITY),
        CGSize::new(0.0, 0.0),
    );
    #[allow(deprecated)]
    let image = CGWindowListCreateImage(
        whole,
        CGWindowListOption::OptionIncludingWindow,
        window.windowNumber() as u32,
        CGWindowImageOption::BoundsIgnoreFraming,
    );
    let Some(image) = image else { return false };
    use objc2::AnyThread;
    let image = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &image);
    let empty = objc2_foundation::NSDictionary::new();
    // SAFETY: PNG needs no properties.
    let png =
        unsafe { image.representationUsingType_properties(NSBitmapImageFileType::PNG, &empty) };
    png.is_some_and(|png| std::fs::write(file, png.to_vec()).is_ok())
}

/// Draws the page even when the screen is locked or another window covers it.
/// Hidden tabs stay hidden. The setting is private to WebKit, so only the
/// self-test uses it.
#[cfg(feature = "selftest")]
pub fn draw_while_covered(webview: &PlatformWebview) {
    let setting = sel!(_setWindowOcclusionDetectionEnabled:);
    // SAFETY: the view is valid during `with_webview` and answers the selector,
    // which takes one BOOL.
    unsafe {
        let view = &*webview.inner().cast::<AnyObject>();
        if view.class().responds_to(setting) {
            let _: () = objc2::msg_send![view, _setWindowOcclusionDetectionEnabled: false];
            // WebKit only looks again when the view's visibility changes.
            let view = &*webview.inner().cast::<NSView>();
            view.setHidden(true);
            view.setHidden(false);
        }
    }
}

/// A key as the keyboard sends it: code, characters and modifiers.
#[cfg(feature = "selftest")]
pub struct Key(u16, &'static str, usize);

#[cfg(feature = "selftest")]
impl Key {
    const ARROW: usize = (1 << 21) | (1 << 23);
    pub const A: Self = Self(0, "a", 0);
    pub const B: Self = Self(11, "b", 0);
    pub const LEFT: Self = Self(123, "\u{f702}", Self::ARROW);
    pub const RIGHT: Self = Self(124, "\u{f703}", Self::ARROW);
    pub const DOWN: Self = Self(125, "\u{f701}", Self::ARROW);
    pub const UP: Self = Self(126, "\u{f700}", Self::ARROW);
    pub const ENTER: Self = Self(36, "\r", 0);
    pub const COMMAND_K: Self = Self(40, "k", 1 << 20);
    pub const COMMAND_S: Self = Self(1, "s", 1 << 20);
    pub const COMMAND_SHIFT_K: Self = Self(40, "K", (1 << 20) | (1 << 17));
    pub const COMMAND_SHIFT_S: Self = Self(1, "S", (1 << 20) | (1 << 17));
}

/// Brings the app to the front. macOS only gives a text input context to the
/// active app, and without one the stray characters never show up.
#[cfg(feature = "selftest")]
#[allow(deprecated)] // `activate` waits for the other app to yield.
pub fn come_to_front() {
    if let Some(main) = MainThreadMarker::new() {
        let app = objc2_app_kit::NSApplication::sharedApplication(main);
        app.activateIgnoringOtherApps(true);
        if let Some(window) = app.windows().firstObject() {
            window.makeKeyAndOrderFront(None);
        }
    }
}

#[cfg(feature = "selftest")]
pub fn is_in_front() -> bool {
    MainThreadMarker::new().is_some_and(|main| {
        let app = objc2_app_kit::NSApplication::sharedApplication(main);
        app.isActive() && app.keyWindow().is_some()
    })
}

pub fn is_hidden() -> bool {
    MainThreadMarker::new().is_some_and(|main| NSApplication::sharedApplication(main).isHidden())
}

/// Sends a key through the app's own event path, which needs no permission from
/// the system. Main thread only.
#[cfg(feature = "selftest")]
pub fn press(key: &Key) {
    use objc2_app_kit::NSEventType;
    use objc2_foundation::NSPoint;

    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(main);
    let Some(window) = app.windows().firstObject() else {
        return;
    };
    let text = NSString::from_str(key.1);
    for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            kind, NSPoint::new(0.0, 0.0), NSEventModifierFlags(key.2), 0.0, window.windowNumber(), None, &text, &text, false, key.0,
        );
        if let Some(event) = event {
            app.sendEvent(&event);
        }
    }
}
