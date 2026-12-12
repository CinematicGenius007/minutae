//! Windows (main, HUD, call prompt, menu-bar panel), tray menu and global shortcuts.

// tauri-nspanel's `panel_event!` requires the explicit `-> ()` on handler signatures.
#![allow(clippy::unused_unit)]

use std::str::FromStr;

use tauri::image::Image;
use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use minutae_core::AppSettings;

use crate::dto::{self, RecordingPhase, RecordingState, ev};
use crate::state::AppState;
use crate::util;

pub const MAIN: &str = "main";
pub const HUD: &str = "hud";
pub const PROMPT: &str = "prompt";
/// macOS menu-bar panel (route `#/tray`), anchored under the tray icon.
pub const TRAY_PANEL: &str = "tray";
const TRAY_ID: &str = "minutae";
const DISMISS_DICTATION_ERROR: &str = "dismiss_dictation_error";

const HUD_SIZE: (f64, f64) = (320.0, 64.0);
const PROMPT_SIZE: (f64, f64) = (380.0, 200.0);
/// macOS island content (width, height below the notch); see `island::frame`.
#[cfg(target_os = "macos")]
const ISLAND_HUD: (f64, f64) = (440.0, 52.0);
#[cfg(target_os = "macos")]
const ISLAND_PROMPT: (f64, f64) = (420.0, 172.0);
/// How long the page's collapse animation runs before an island window is hidden.
const ISLAND_COLLAPSE: std::time::Duration = std::time::Duration::from_millis(240);
/// Width is fixed; the page reports its height via `tray_panel_resize`.
const TRAY_PANEL_WIDTH: f64 = 320.0;
const TRAY_PANEL_MAX_HEIGHT: f64 = 640.0;

#[cfg(target_os = "macos")]
tauri_nspanel::tauri_panel! {
    panel!(MinutaePanel {
        config: {
            can_become_key_window: false,
            can_become_main_window: false,
            is_floating_panel: true
        }
    })

    panel!(TrayPanel {
        config: {
            // Becomes key (still non-activating) so a click elsewhere resigns key and closes it.
            can_become_key_window: true,
            can_become_main_window: false,
            is_floating_panel: true
        }
    })

    panel_event!(TrayPanelEvents {
        window_did_resign_key(notification: &NSNotification) -> ()
    })
}

/// Create the hidden HUD and prompt windows. On macOS they become non-activating
/// `NSPanel`s so showing them never steals focus from the app you are typing in.
pub fn create_aux_windows(app: &AppHandle) -> tauri::Result<()> {
    for (label, route, (w, h)) in [(HUD, "hud", HUD_SIZE), (PROMPT, "prompt", PROMPT_SIZE)] {
        let window = WebviewWindowBuilder::new(
            app,
            label,
            WebviewUrl::App(format!("index.html#/{route}").into()),
        )
        .title("Minutae")
        .inner_size(w, h)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .focused(false)
        .focusable(false)
        .accept_first_mouse(label == HUD)
        .visible(false)
        .build()?;
        #[cfg(target_os = "macos")]
        {
            use tauri_nspanel::{CollectionBehavior, PanelLevel, StyleMask, WebviewWindowExt};
            let panel = window.to_panel::<MinutaePanel>()?;
            panel.set_level(PanelLevel::Status.value());
            // Only a natively non-activating HUD may ever take the pointer.
            match panel.add_style_mask(StyleMask::empty().nonactivating_panel().value()) {
                Ok(()) if label == HUD => app
                    .state::<AppState>()
                    .hud_interactive
                    .store(true, std::sync::atomic::Ordering::Relaxed),
                Err(e) => tracing::warn!(?e, "nonactivating panel style"),
                _ => {}
            }
            panel.set_collection_behavior(
                CollectionBehavior::new()
                    .can_join_all_spaces()
                    .full_screen_auxiliary()
                    .stationary()
                    .value(),
            );
            panel.set_hides_on_deactivate(false);
        }
        #[cfg(target_os = "linux")]
        if label == HUD {
            use gtk::prelude::*;
            let gtk_window = window.gtk_window()?;
            gtk_window.set_focus_on_map(false);
            gtk_window.set_accept_focus(false);
            gtk_window.realize();
        }
        // The HUD floats over other apps: it starts click-through everywhere.
        if label == HUD {
            set_hud_pointer(&window, false)?;
            #[cfg(target_os = "windows")]
            show_layered_hud(&window)?;
        }
    }
    #[cfg(target_os = "macos")]
    create_tray_panel(app)?;
    Ok(())
}

/// Click-through on Windows makes the window layered (`WS_EX_LAYERED`), and Windows
/// does not draw a layered window until its attributes are set. Full opacity here;
/// the page's own transparency is unaffected. Must run on the main thread, after the
/// window has been made click-through.
#[cfg(target_os = "windows")]
fn show_layered_hud(window: &tauri::WebviewWindow) -> tauri::Result<()> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{LWA_ALPHA, SetLayeredWindowAttributes};
    let hwnd = window.hwnd()?;
    // SAFETY: this is the live HUD HWND, on its UI thread.
    if unsafe { SetLayeredWindowAttributes(hwnd.0.cast(), 0, u8::MAX, LWA_ALPHA) } == 0 {
        tracing::warn!(
            error = %std::io::Error::last_os_error(),
            "HUD layered window attributes"
        );
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn create_tray_panel(app: &AppHandle) -> tauri::Result<()> {
    use tauri_nspanel::{CollectionBehavior, PanelLevel, StyleMask, WebviewWindowExt};
    let window =
        WebviewWindowBuilder::new(app, TRAY_PANEL, WebviewUrl::App("index.html#/tray".into()))
            .title("Minutae")
            .inner_size(TRAY_PANEL_WIDTH, 420.0)
            .resizable(false)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .always_on_top(true)
            .visible_on_all_workspaces(true)
            .skip_taskbar(true)
            .visible(false)
            .build()?;
    let panel = window.to_panel::<TrayPanel>()?;
    panel.set_level(PanelLevel::PopUpMenu.value());
    if let Err(e) = panel.add_style_mask(StyleMask::empty().nonactivating_panel().value()) {
        tracing::warn!(?e, "tray panel nonactivating style");
    }
    panel.set_collection_behavior(
        CollectionBehavior::new()
            .can_join_all_spaces()
            .full_screen_auxiliary()
            .transient()
            .value(),
    );
    panel.set_hides_on_deactivate(false);
    let handler = TrayPanelEvents::new();
    let a = app.clone();
    handler.window_did_resign_key(move |_| {
        tray_panel_closed_now();
        hide_tray_panel(&a)
    });
    panel.set_event_handler(Some(handler.as_ref()));
    Ok(())
}

/// When the open panel last lost focus. Pressing the menu-bar icon takes focus from the
/// panel (it hides on mouse-down), and the click arrives on mouse-up: without this the
/// click that should close the panel opens it again, so the icon seems to do nothing.
#[cfg(target_os = "macos")]
static TRAY_PANEL_CLOSED_AT: std::sync::Mutex<Option<std::time::Instant>> =
    std::sync::Mutex::new(None);

#[cfg(target_os = "macos")]
fn tray_panel_closed_now() {
    *TRAY_PANEL_CLOSED_AT
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
}

/// True if the panel closed so recently that this icon click is the one that closed it.
#[cfg(any(target_os = "macos", test))]
fn click_closed_panel(closed_at: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    closed_at
        .is_some_and(|t| now.saturating_duration_since(t) < std::time::Duration::from_millis(500))
}

/// Toggle the menu-bar panel under the tray icon. `anchor` is the icon's rect.
#[cfg(target_os = "macos")]
fn toggle_tray_panel(app: &AppHandle, anchor: tauri::Rect) {
    use tauri_nspanel::ManagerExt;
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Ok(panel) = a.get_webview_panel(TRAY_PANEL) else {
            return;
        };
        if panel.is_visible() {
            panel.hide();
            return;
        }
        let closed_at = TRAY_PANEL_CLOSED_AT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if click_closed_panel(closed_at, std::time::Instant::now()) {
            return;
        }
        if let Some(w) = a.get_webview_window(TRAY_PANEL) {
            let scale = w
                .monitor_from_point(
                    anchor.position.to_logical::<f64>(1.0).x,
                    anchor.position.to_logical::<f64>(1.0).y,
                )
                .ok()
                .flatten()
                .map(|m| m.scale_factor())
                .unwrap_or(1.0);
            let pos = anchor.position.to_logical::<f64>(scale);
            let size = anchor.size.to_logical::<f64>(scale);
            let (x, y) = tray_panel_origin(pos.x, pos.y, size.width, size.height);
            let _ = w.set_position(LogicalPosition::new(x, y));
        }
        let _ = a.emit_to(TRAY_PANEL, ev::TRAY_PANEL_SHOWN, ());
        panel.show_and_make_key();
    });
}

#[cfg(any(target_os = "macos", test))]
/// Panel origin: centred under the icon, 6 pt below the menu bar, kept on screen.
fn tray_panel_origin(icon_x: f64, icon_y: f64, icon_w: f64, icon_h: f64) -> (f64, f64) {
    let x = (icon_x + icon_w / 2.0 - TRAY_PANEL_WIDTH / 2.0).max(8.0);
    (x, icon_y + icon_h + 6.0)
}

pub fn hide_tray_panel(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        use tauri_nspanel::ManagerExt;
        let a = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Ok(p) = a.get_webview_panel(TRAY_PANEL) {
                p.hide();
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

/// The page measures itself and asks for a height (clamped).
pub fn resize_tray_panel(app: &AppHandle, height: f64) {
    if let Some(w) = app.get_webview_window(TRAY_PANEL) {
        let h = height.clamp(120.0, TRAY_PANEL_MAX_HEIGHT);
        let _ = w.set_size(LogicalSize::new(TRAY_PANEL_WIDTH, h));
    }
}

fn place(app: &AppHandle, label: &str) {
    let Some(w) = app.get_webview_window(label) else {
        return;
    };
    let monitor = app
        .get_webview_window(MAIN)
        .and_then(|m| m.current_monitor().ok().flatten())
        .or_else(|| w.primary_monitor().ok().flatten());
    let Some(m) = monitor else { return };
    let scale = m.scale_factor();
    let size = m.size().to_logical::<f64>(scale);
    let origin = m.position().to_logical::<f64>(scale);
    #[cfg(target_os = "macos")]
    if let Some(top) = crate::island::top_area(origin.x, size.width, size.height) {
        let content = if label == HUD {
            ISLAND_HUD
        } else {
            ISLAND_PROMPT
        };
        let (x, y, sw, sh) = crate::island::frame((origin.x, origin.y), size.width, top, content);
        let _ = w.set_size(LogicalSize::new(sw, sh));
        let _ = w.set_position(LogicalPosition::new(x, y));
        let _ = w.eval(crate::island::script(top));
        aux_slot(label)
            .island
            .store(true, std::sync::atomic::Ordering::Relaxed);
        return;
    }
    let (x, y) = if label == HUD {
        (
            origin.x + (size.width - HUD_SIZE.0) / 2.0,
            origin.y + size.height - HUD_SIZE.1 - 96.0,
        )
    } else {
        (
            origin.x + size.width - PROMPT_SIZE.0 - 16.0,
            origin.y + 40.0,
        )
    };
    let (sw, sh) = if label == HUD { HUD_SIZE } else { PROMPT_SIZE };
    let _ = w.set_size(LogicalSize::new(sw, sh));
    let _ = w.set_position(LogicalPosition::new(x, y));
}

/// Per-window show/hide bookkeeping: a hide that waits for the island to collapse is
/// dropped if the window was shown again meanwhile.
struct AuxSlot {
    generation: std::sync::atomic::AtomicU64,
    island: std::sync::atomic::AtomicBool,
}

static HUD_SLOT: AuxSlot = AuxSlot {
    generation: std::sync::atomic::AtomicU64::new(0),
    island: std::sync::atomic::AtomicBool::new(false),
};
static PROMPT_SLOT: AuxSlot = AuxSlot {
    generation: std::sync::atomic::AtomicU64::new(0),
    island: std::sync::atomic::AtomicBool::new(false),
};

fn aux_slot(label: &str) -> &'static AuxSlot {
    if label == HUD {
        &HUD_SLOT
    } else {
        &PROMPT_SLOT
    }
}

pub fn hud_interactive(app: &AppHandle) -> bool {
    app.state::<AppState>()
        .hud_interactive
        .load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether the HUD window takes the pointer: only where the window is natively
/// non-activating (a click cannot take focus from the app being dictated into), and
/// only while the state renders a control the user can press. Everywhere else clicks
/// pass through to the app underneath.
fn hud_accepts_pointer(non_activating: bool, hud: &minutae_dictation::HudState) -> bool {
    use minutae_dictation::HudState;
    non_activating
        && match hud {
            HudState::Error { .. } | HudState::Listening { .. } | HudState::Processing => true,
            HudState::Idle | HudState::Inserted { .. } | HudState::Copied { .. } => false,
        }
}

/// Must run on the main thread.
fn set_hud_pointer(window: &tauri::WebviewWindow, accepts: bool) -> tauri::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use gtk::prelude::*;
        // An empty input region; tao's `set_ignore_cursor_events` leaves one pixel.
        let region = (!accepts).then(gtk::cairo::Region::create);
        window
            .gtk_window()?
            .input_shape_combine_region(region.as_ref());
        Ok(())
    }
    // On Windows the HUD never accepts, so the flag never changes after creation. That
    // matters: tao would hide a window it did not show itself when its flags change.
    #[cfg(not(target_os = "linux"))]
    window.set_ignore_cursor_events(!accepts)
}

/// Apply a HUD state to its window and the tray: pointer policy first, then visibility.
pub(crate) fn present_hud(app: &AppHandle, hud: &minutae_dictation::HudState) {
    sync_tray_dictation_error(app, hud);
    let accepts = hud_accepts_pointer(hud_interactive(app), hud);
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(w) = a.get_webview_window(HUD)
            && let Err(e) = set_hud_pointer(&w, accepts)
        {
            tracing::warn!(error = %e, "HUD pointer handling");
        }
    });
    if matches!(hud, minutae_dictation::HudState::Idle) {
        hide_aux(app, HUD);
    } else {
        show_aux(app, HUD);
    }
}

/// Show an auxiliary window without activating the app.
pub fn show_aux(app: &AppHandle, label: &'static str) {
    aux_slot(label)
        .generation
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        place(&a, label);
        #[cfg(target_os = "macos")]
        {
            use tauri_nspanel::ManagerExt;
            if let Ok(p) = a.get_webview_panel(label) {
                p.order_front_regardless();
                return;
            }
        }
        if let Some(w) = a.get_webview_window(label) {
            #[cfg(target_os = "windows")]
            if label == HUD {
                use windows_sys::Win32::UI::WindowsAndMessaging::{SW_SHOWNOACTIVATE, ShowWindow};
                if let Ok(hwnd) = w.hwnd() {
                    // SAFETY: this is the live HUD HWND, on its UI thread.
                    unsafe { ShowWindow(hwnd.0.cast(), SW_SHOWNOACTIVATE) };
                    return;
                }
            }
            let _ = w.show();
        }
    });
}

pub fn hide_aux(app: &AppHandle, label: &'static str) {
    use std::sync::atomic::Ordering;
    let slot = aux_slot(label);
    let generation = slot.generation.fetch_add(1, Ordering::SeqCst) + 1;
    if slot.island.load(Ordering::Relaxed) {
        // The page collapses the island back into the notch first.
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(ISLAND_COLLAPSE).await;
            if aux_slot(label).generation.load(Ordering::SeqCst) == generation {
                hide_aux_now(&app, label);
            }
        });
        return;
    }
    hide_aux_now(app, label);
}

fn hide_aux_now(app: &AppHandle, label: &'static str) {
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        #[cfg(target_os = "macos")]
        {
            use tauri_nspanel::ManagerExt;
            if let Ok(p) = a.get_webview_panel(label) {
                p.hide();
                return;
            }
        }
        if let Some(w) = a.get_webview_window(label) {
            #[cfg(target_os = "windows")]
            if label == HUD {
                use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
                if let Ok(hwnd) = w.hwnd() {
                    // SAFETY: this is the live HUD HWND, on its UI thread.
                    unsafe { ShowWindow(hwnd.0.cast(), SW_HIDE) };
                    return;
                }
            }
            let _ = w.hide();
        }
    });
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

pub fn navigate(app: &AppHandle, route: &str) {
    show_main(app);
    let _ = app.emit_to(
        MAIN,
        ev::NAVIGATE,
        dto::Navigate {
            route: route.to_string(),
        },
    );
}

// ---- tray ----

/// Template images (monochrome, alpha only) generated from `assets/brand/tray-*.svg`:
/// the "m●" mark when idle, a filled tile with the "m" knocked out while recording.
fn tray_image(recording: bool) -> Image<'static> {
    let bytes: &'static [u8] = if recording {
        include_bytes!("../icons/tray/recording.png")
    } else {
        include_bytes!("../icons/tray/idle.png")
    };
    Image::from_bytes(bytes).expect("bundled tray PNG decodes")
}

pub fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = build_menu(app, &RecordingState::idle(true), &[])?;
    let builder = TrayIconBuilder::with_id(TRAY_ID)
        .icon(tray_image(false))
        .icon_as_template(true)
        .tooltip("Minutae")
        .menu(&menu)
        .on_menu_event(on_menu_event);
    // macOS: left click opens the menu-bar panel, right click keeps the native menu.
    // Windows/Linux keep the native menu on left click.
    #[cfg(target_os = "macos")]
    let builder = builder
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let tauri::tray::TrayIconEvent::Click {
                button: tauri::tray::MouseButton::Left,
                button_state: tauri::tray::MouseButtonState::Up,
                rect,
                ..
            } = event
            {
                toggle_tray_panel(tray.app_handle(), rect);
            }
        });
    #[cfg(not(target_os = "macos"))]
    let builder = builder.show_menu_on_left_click(true);
    builder.build(app)?;
    Ok(())
}

fn build_menu(
    app: &AppHandle,
    rec: &RecordingState,
    recent: &[(String, String)],
) -> tauri::Result<Menu<tauri::Wry>> {
    let st = app.state::<AppState>();
    let settings = st.settings();
    let record = MenuItem::with_id(app, "record", record_label(rec), true, None::<&str>)?;
    *st.tray_record_item
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(record.clone());
    let hint = MenuItem::with_id(
        app,
        "dictate_hint",
        dictate_hint(&settings, &st.shortcut_status()),
        false,
        None::<&str>,
    )?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let open = MenuItem::with_id(app, "open", "Open Minutae", true, None::<&str>)?;
    let prefs = MenuItem::with_id(app, "settings", "Settings…", true, Some("CmdOrCtrl+,"))?;
    let quit = MenuItem::with_id(app, "quit", "Quit Minutae", true, Some("CmdOrCtrl+Q"))?;
    let recent_items: Vec<MenuItem<tauri::Wry>> = recent
        .iter()
        .map(|(id, title)| {
            MenuItem::with_id(app, format!("meeting:{id}"), title, true, None::<&str>)
        })
        .collect::<tauri::Result<_>>()?;
    let recent_header =
        MenuItem::with_id(app, "recent_header", "Recent meetings", false, None::<&str>)?;
    let dismiss_error = st
        .tray_dictation_error
        .load(std::sync::atomic::Ordering::Relaxed)
        .then(|| {
            MenuItem::with_id(
                app,
                DISMISS_DICTATION_ERROR,
                "Dismiss dictation error",
                true,
                None::<&str>,
            )
        })
        .transpose()?;
    let mut items: Vec<&dyn IsMenuItem<tauri::Wry>> = vec![&record, &hint];
    if let Some(dismiss) = &dismiss_error {
        items.push(dismiss);
    }
    items.push(&sep1);
    if !recent_items.is_empty() {
        items.push(&recent_header);
        for i in &recent_items {
            items.push(i);
        }
        items.push(&sep2);
    }
    items.extend([&open as &dyn IsMenuItem<tauri::Wry>, &prefs, &sep3, &quit]);
    Menu::with_items(app, &items)
}

/// "Hold ⌥Space to dictate", or the portal's own trigger on Wayland.
fn dictate_hint(settings: &AppSettings, status: &dto::ShortcutStatus) -> String {
    let verb = if status.hold_supported == Some(false)
        || settings.dictation_mode == minutae_core::HotkeyMode::Toggle
    {
        "Press"
    } else {
        "Hold"
    };
    match status.backend {
        dto::ShortcutBackend::Native => format!(
            "{verb} {} to dictate",
            util::shortcut_label(&settings.dictation_hotkey)
        ),
        dto::ShortcutBackend::Portal => match &status.dictate_trigger {
            Some(t) => format!("{verb} {t} to dictate"),
            None => "Dictation shortcut not set".into(),
        },
        dto::ShortcutBackend::Unavailable => "Dictation shortcut unavailable".into(),
    }
}

fn record_label(rec: &RecordingState) -> String {
    match rec.phase {
        RecordingPhase::Idle => "Start recording".into(),
        RecordingPhase::Stopping => "Saving…".into(),
        RecordingPhase::Paused => {
            format!("Stop recording · paused {}", util::clock(rec.elapsed_ms))
        }
        RecordingPhase::Recording => format!("Stop recording · {}", util::clock(rec.elapsed_ms)),
    }
}

fn on_menu_event(app: &AppHandle, event: tauri::menu::MenuEvent) {
    let id = event.id().as_ref().to_string();
    match id.as_str() {
        "record" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move { crate::recording::toggle(&app).await });
        }
        DISMISS_DICTATION_ERROR => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let _ =
                    crate::dictation::hud_request(&app, crate::dictation::HudCommand::DismissError)
                        .await;
            });
        }
        "open" => show_main(app),
        "settings" => navigate(app, "/settings/general"),
        "quit" => quit(app),
        other => {
            if let Some(mid) = other.strip_prefix("meeting:") {
                navigate(app, &format!("/meetings/{mid}"));
            }
        }
    }
}

static QUITTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn is_quitting() -> bool {
    QUITTING.load(std::sync::atomic::Ordering::SeqCst)
}

/// Quit for real (tray, Cmd+Q, SIGTERM/SIGINT): stop a recording first so its audio is
/// saved, park the job queue, free the whisper models, then exit. Idempotent.
pub fn quit(app: &AppHandle) {
    shutdown(app, false);
}

/// Same graceful shutdown as [`quit`], then start again (after an update was installed).
pub fn restart(app: &AppHandle) {
    shutdown(app, true);
}

fn shutdown(app: &AppHandle, restart: bool) {
    if QUITTING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    tracing::info!("quitting");
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let st = app.state::<AppState>();
        // Waits for an in-flight stop too, so we never exit mid-stitch.
        crate::recording::stop_and_wait(&app).await;
        if let Ok(r) = st.runner() {
            // Aborts running steps; their guards raise whisper's abort flag.
            r.shutdown().await;
        }
        if let Some(c) = st.dictation.get() {
            c.cancel();
            while c.state() == minutae_dictation::DictationState::Inserting {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        }
        if let Some(h) = st.monitor.lock().unwrap_or_else(|e| e.into_inner()).take() {
            h.stop();
        }
        // Free whisper contexts before exit: ggml-metal asserts if a Metal device is
        // still referenced when static destructors run.
        let cache = st.transcribers.clone();
        let _ =
            tokio::task::spawn_blocking(move || cache.shutdown(std::time::Duration::from_secs(10)))
                .await;
        crate::dictation::release_escape(&app);
        tracing::info!(restart, "models unloaded; exiting");
        if restart {
            app.request_restart();
        } else {
            app.exit(0);
        }
    });
}

/// Called every second while recording and on state changes.
pub fn update_tray_recording(app: &AppHandle, rec: &RecordingState) {
    let st = app.state::<AppState>();
    if let Some(item) = st
        .tray_record_item
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        let _ = item.set_text(record_label(rec));
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let active = rec.phase != RecordingPhase::Idle;
        let _ = tray.set_icon(Some(tray_image(active)));
        let _ = tray.set_icon_as_template(true);
        #[cfg(target_os = "macos")]
        let _ = tray.set_title(active.then(|| util::clock(rec.elapsed_ms)));
    }
}

/// Offer a native tray action when the HUD cannot receive clicks.
fn sync_tray_dictation_error(app: &AppHandle, hud: &minutae_dictation::HudState) {
    let show = passive_dictation_error(hud_interactive(app), hud);
    let previous = app
        .state::<AppState>()
        .tray_dictation_error
        .swap(show, std::sync::atomic::Ordering::Relaxed);
    if previous != show {
        refresh_tray(app);
    }
}

fn passive_dictation_error(interactive: bool, hud: &minutae_dictation::HudState) -> bool {
    !interactive && matches!(hud, minutae_dictation::HudState::Error { .. })
}

/// Rebuild the tray menu (recent meetings, labels and dictation error action).
pub fn refresh_tray(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let st = app.state::<AppState>();
        let recent: Vec<(String, String)> = st
            .store
            .call(|s| s.list_meetings(3, 0))
            .await
            .map(|v| {
                v.into_iter()
                    .map(|i| (i.meeting.id.to_string(), i.meeting.title))
                    .collect()
            })
            .unwrap_or_default();
        let rec = crate::recording::current_state(&app).await;
        let a = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let (Some(tray), Ok(menu)) = (a.tray_by_id(TRAY_ID), build_menu(&a, &rec, &recent)) {
                let _ = tray.set_menu(Some(menu));
            }
        });
    });
}

// ---- global shortcuts ----

#[derive(Debug, Default)]
pub struct Shortcuts {
    pub record: Option<Shortcut>,
    pub dictate: Option<Shortcut>,
}

/// Replace the settings shortcuts without disturbing the active Escape binding.
/// Returns the accelerators the OS refused (e.g. another app owns them).
pub fn register_shortcuts(app: &AppHandle, settings: &AppSettings) -> Vec<String> {
    if crate::portal::use_portal() {
        // Wayland: the portal owns the keys (bound once by `portal::start`).
        return vec![];
    }
    let st = app.state::<AppState>();
    let gs = app.global_shortcut();
    let previous = {
        let s = st.shortcuts.lock().unwrap_or_else(|e| e.into_inner());
        [s.record, s.dictate]
    };
    for shortcut in previous.into_iter().flatten() {
        if let Err(e) = gs.unregister(shortcut) {
            tracing::debug!(error = %e, "unregister shortcut");
        }
    }
    let escape = crate::dictation::escape_shortcut();
    let parse = |s: &str| -> Option<Shortcut> {
        Shortcut::from_str(s)
            .map_err(|e| tracing::warn!(shortcut = s, error = %e, "invalid shortcut"))
            .ok()
            .filter(|s| *s != escape)
    };
    let record = parse(&settings.record_shortcut);
    let dictate = parse(&settings.dictation_hotkey);
    let mut failed = vec![];
    for (s, text) in [
        (record, &settings.record_shortcut),
        (dictate, &settings.dictation_hotkey),
    ] {
        let Some(s) = s else { continue };
        if let Err(e) = gs.register(s) {
            tracing::warn!(shortcut = %s, error = %e, "could not register shortcut");
            failed.push(text.clone());
        }
    }
    *st.shortcuts.lock().unwrap_or_else(|e| e.into_inner()) = Shortcuts { record, dictate };
    failed
}

/// At startup: bind through the portal on Wayland, else register with the plugin.
pub fn init_shortcuts(app: &AppHandle) {
    if crate::portal::use_portal() {
        crate::portal::start(app);
    } else {
        apply_shortcuts(app);
    }
}

/// (Re)register the record and dictation shortcuts from the current settings.
pub fn apply_shortcuts(app: &AppHandle) {
    let settings = app.state::<AppState>().settings();
    let _ = register_shortcuts(app, &settings);
}

pub fn on_shortcut(app: &AppHandle, shortcut: &Shortcut, state: ShortcutState) {
    let st = app.state::<AppState>();
    let (record, dictate) = {
        let s = st.shortcuts.lock().unwrap_or_else(|e| e.into_inner());
        (s.record.map(|r| r.id()), s.dictate.map(|d| d.id()))
    };
    if Some(shortcut.id()) == dictate {
        // Starting/stopping the mic (and stitching + reading the clip) blocks, so the
        // key events go, in order, to the dictation worker thread instead.
        let key = if state == ShortcutState::Pressed {
            crate::dictation::DictationKey::Down
        } else {
            crate::dictation::DictationKey::Up
        };
        crate::dictation::send_key(app, key);
    } else if Some(shortcut.id()) == record && state == ShortcutState::Pressed {
        let app = app.clone();
        tauri::async_runtime::spawn(async move { crate::recording::toggle(&app).await });
    }
}

#[cfg(test)]
mod tray_tests {
    #[test]
    fn passive_hud_tray_action_exists_only_while_showing_an_error() {
        use minutae_dictation::{HudFixAction, HudState};

        let error = HudState::Error {
            message: "No speech detected".into(),
            fix_action: HudFixAction::Retry,
        };
        assert!(super::passive_dictation_error(false, &error));
        assert!(!super::passive_dictation_error(true, &error));
        for state in [
            HudState::Idle,
            HudState::Processing,
            HudState::Listening {
                level: 0.0,
                hands_free: false,
                hotkey_held: true,
                app: None,
                shape: Default::default(),
            },
        ] {
            assert!(!super::passive_dictation_error(false, &state));
        }
    }

    #[test]
    fn hud_takes_the_pointer_only_for_a_control_on_a_non_activating_window() {
        use minutae_dictation::{CopyReason, HudFixAction, HudState};

        let error = HudState::Error {
            message: "No speech detected".into(),
            fix_action: HudFixAction::Retry,
        };
        let listening = HudState::Listening {
            level: 0.0,
            hands_free: false,
            hotkey_held: true,
            app: None,
            shape: Default::default(),
        };
        // An error replaced by a new dictation, then dismissed from the tray.
        let states = [
            HudState::Idle,
            listening.clone(),
            HudState::Processing,
            HudState::Inserted {
                words: 1,
                undo_available: false,
                result_id: None,
            },
            HudState::Copied {
                words: 1,
                reason: CopyReason::NoTextField,
            },
            error.clone(),
            listening,
            error,
            HudState::Idle,
        ];
        let accepts = |non_activating| {
            states
                .iter()
                .map(|hud| super::hud_accepts_pointer(non_activating, hud))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            accepts(true),
            [false, true, true, false, false, true, true, true, false]
        );
        assert_eq!(accepts(false), [false; 9]);
    }

    #[test]
    fn tray_panel_sits_centred_under_the_icon_and_on_screen() {
        assert_eq!(
            super::tray_panel_origin(1000.0, 0.0, 24.0, 24.0),
            (852.0, 30.0)
        );
        // An icon near the left edge never pushes the panel off screen.
        assert_eq!(super::tray_panel_origin(10.0, 0.0, 24.0, 24.0).0, 8.0);
    }

    #[test]
    fn icon_click_right_after_the_panel_closed_keeps_it_closed() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        assert!(super::click_closed_panel(
            Some(now - Duration::from_millis(80)),
            now
        ));
        assert!(!super::click_closed_panel(
            Some(now - Duration::from_secs(2)),
            now
        ));
        assert!(!super::click_closed_panel(None, now));
    }

    #[test]
    fn tray_images_decode_as_square_templates() {
        for recording in [false, true] {
            let img = super::tray_image(recording);
            assert_eq!((img.width(), img.height()), (64, 64));
            // Template images carry shape in alpha only.
            assert!(img.rgba().chunks(4).any(|p| p[3] > 0));
        }
    }
}
