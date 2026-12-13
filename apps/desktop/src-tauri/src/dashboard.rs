//! The dashboard: a normal decorated window with a taskbar entry, created on
//! demand from its `tauri.conf.json` entry (`"create": false`). Closing it hides
//! it, and its WebView is destroyed 15 s later unless it is opened again, the
//! same memory policy as the Island.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tauri::{Emitter, Manager};

pub(crate) const LABEL: &str = "dashboard";
const RELEASE_AFTER_CLOSE: Duration = Duration::from_secs(15);
/// The pages `open` accepts; anything else opens the dashboard where it was.
pub(crate) const PAGES: [&str; 8] = [
    "all",
    "favorites",
    "recent",
    "jobs",
    "pipelines",
    "plugins",
    "engines",
    "settings",
];

/// True once the dashboard's page has registered its listeners.
static READY: AtomicBool = AtomicBool::new(false);
/// Bumped on every open, so a release timer from an earlier close gives way.
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// The page asked for before the WebView was ready.
static PENDING_PAGE: Mutex<Option<String>> = Mutex::new(None);

/// Opens (or focuses) the dashboard, on `page` when one is given.
pub(crate) fn open(app: &tauri::AppHandle, page: Option<&str>) {
    // "about" is Settings scrolled to About (tray: Troubleshooting › About); it isn't a page of its own.
    let page = page
        .filter(|page| PAGES.contains(page) || *page == "about")
        .map(str::to_owned);
    let handle = app.clone();
    log_line!("Arcade Box dashboard: open requested");
    crate::later_on_main_thread(app, move || {
        // Hide the always-on-top Island so it doesn't cover the Dashboard title bar.
        if let Some(island) = handle.get_webview_window("island") {
            if island.is_visible().unwrap_or(false) {
                crate::island::request_hide_island(&island, crate::island::ISLAND_IDLE_RELEASE);
            }
        }
        let Some(window) = window(&handle) else {
            return;
        };
        GENERATION.fetch_add(1, Ordering::SeqCst);
        if let Some(page) = page {
            if READY.load(Ordering::SeqCst) {
                let _ = window.emit_to(LABEL, "arcade://dashboard-page", page);
            } else {
                *PENDING_PAGE
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(page);
            }
        }
        let _ = window.unminimize();
        if let Err(error) = window.show() {
            log_line!("Arcade Box dashboard: could not show: {error}");
        }
        let _ = window.set_focus();
        log_line!("Arcade Box dashboard: shown");
    });
}

/// The existing dashboard, or a new one. Must run on the main thread.
fn window(app: &tauri::AppHandle) -> Option<tauri::WebviewWindow> {
    if let Some(window) = app.get_webview_window(LABEL) {
        return Some(window);
    }
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == LABEL)?
        .clone();
    READY.store(false, Ordering::SeqCst);
    let mut config = config;
    // The size you left it at. Only the size: a new window is centred, so it never opens off screen.
    if let Some((width, height)) = saved_size(app) {
        config.width = width.max(config.min_width.unwrap_or(0.0));
        config.height = height.max(config.min_height.unwrap_or(0.0));
    }
    crate::material::prepare(app, &mut config);
    log_line!("Arcade Box dashboard: creating its WebView");
    let window = match tauri::WebviewWindowBuilder::from_config(app, &config)
        .map(crate::in_box_folder)
        .and_then(tauri::WebviewWindowBuilder::build)
    {
        Ok(window) => window,
        Err(error) => {
            log_line!("Could not create the Arcade Box dashboard: {error}");
            return None;
        }
    };
    if let Some(runtime) = app.try_state::<std::sync::Arc<arcade_core::Arcade>>() {
        if let Ok(Some(theme)) = runtime.storage().setting("theme") {
            let native_theme = match theme.as_str() {
                "light" => Some(tauri::Theme::Light),
                "dark" => Some(tauri::Theme::Dark),
                _ => None,
            };
            let _ = window.set_theme(native_theme);
        }
    }
    #[cfg(target_os = "linux")]
    if let Err(error) = crate::release_webview_ipc_on_destroy(&window) {
        eprintln!("Could not attach dashboard WebView cleanup: {error}");
    }
    let closing = window.clone();
    window.on_window_event(move |event| match event {
        tauri::WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            save_size(&closing);
            let _ = closing.hide();
            schedule_release(&closing);
        }
        tauri::WindowEvent::Destroyed => READY.store(false, Ordering::SeqCst),
        _ => {}
    });
    Some(window)
}

const SIZE_SETTING: &str = "dashboard_size";

fn saved_size(app: &tauri::AppHandle) -> Option<(f64, f64)> {
    let runtime = app.try_state::<std::sync::Arc<arcade_core::Arcade>>()?;
    parse_size(&runtime.storage().setting(SIZE_SETTING).ok()??)
}

fn save_size(window: &tauri::WebviewWindow) {
    if window.is_maximized().unwrap_or(false) || window.is_minimized().unwrap_or(false) {
        return;
    }
    let (Ok(size), Ok(scale)) = (window.inner_size(), window.scale_factor()) else {
        return;
    };
    let size = size.to_logical::<f64>(scale);
    if let Some(runtime) = window.try_state::<std::sync::Arc<arcade_core::Arcade>>() {
        let _ = runtime.storage().set_setting(
            SIZE_SETTING,
            &format!("{}x{}", size.width.round(), size.height.round()),
        );
    }
}

/// "1200x800" → (1200, 800), within what a screen can show.
fn parse_size(text: &str) -> Option<(f64, f64)> {
    let (width, height) = text.split_once('x')?;
    let (width, height) = (width.parse::<f64>().ok()?, height.parse::<f64>().ok()?);
    ((200.0..=8000.0).contains(&width) && (200.0..=8000.0).contains(&height))
        .then_some((width, height))
}

/// Destroys the hidden dashboard after `RELEASE_AFTER_CLOSE` unless it was
/// opened again in the meantime.
fn schedule_release(window: &tauri::WebviewWindow) {
    let generation = GENERATION.load(Ordering::SeqCst);
    let window = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(RELEASE_AFTER_CLOSE);
        if GENERATION.load(Ordering::SeqCst) != generation || window.is_visible().unwrap_or(false) {
            return;
        }
        let target = window.clone();
        let _ = window.run_on_main_thread(move || {
            if GENERATION.load(Ordering::SeqCst) == generation {
                let _ = target.destroy();
            }
        });
    });
}

/// The dashboard page is listening: deliver a page asked for before it loaded.
#[tauri::command]
pub(crate) fn dashboard_ready(window: tauri::WebviewWindow) {
    READY.store(true, Ordering::SeqCst);
    log_line!("Arcade Box dashboard: page ready");
    let pending = PENDING_PAGE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(page) = pending {
        let _ = window.emit_to(LABEL, "arcade://dashboard-page", page);
    }
}

#[tauri::command]
pub(crate) async fn open_dashboard(app: tauri::AppHandle, page: Option<String>) {
    open(&app, page.as_deref());
}

/// The Tools page's "Open Island".
#[tauri::command]
pub(crate) async fn open_island(app: tauri::AppHandle) {
    crate::with_island(&app, crate::show_island);
}

/// A tool card or a job result in the dashboard opens that tool in the Island.
#[tauri::command]
pub(crate) async fn open_tool_in_island(app: tauri::AppHandle, tool: String, job: Option<String>) {
    crate::open_island_tool(&app, serde_json::json!({ "tool": tool, "job": job }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_size_must_be_one_a_screen_can_show() {
        assert_eq!(parse_size("1200x800"), Some((1200.0, 800.0)));
        assert_eq!(parse_size("10x800"), None);
        assert_eq!(parse_size("wide"), None);
    }
}
