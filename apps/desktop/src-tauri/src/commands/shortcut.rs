//! Box's global shortcut: the native binding (or the Wayland portal's), its status and changes from the UI or Link.

use crate::*;

#[derive(Clone)]
pub(crate) struct NativeShortcutController {
    state: Arc<Mutex<NativeShortcutState>>,
}

pub(crate) struct NativeShortcutState {
    current: Option<Shortcut>,
    /// The user (or another app's "Take it from Box") cleared the shortcut.
    cleared: bool,
    message: String,
}

const CLEARED_MESSAGE: &str = "No shortcut. Record one to open the Island from anywhere.";

#[tauri::command]
pub(crate) fn shortcut_status(app: tauri::AppHandle) -> serde_json::Value {
    #[cfg(target_os = "linux")]
    if let Some(controller) = app.try_state::<wayland_shortcut::WaylandShortcutController>() {
        return serde_json::to_value(controller.status()).unwrap_or_default();
    }
    let Some(controller) = app.try_state::<NativeShortcutController>() else {
        return serde_json::json!({"backend":"native","state":"unavailable","message":"Shortcut service is unavailable","trigger_description":null});
    };
    let state = controller
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    serde_json::json!({
        "backend":"native",
        "state": if state.current.is_some() { "registered" } else if state.cleared { "cleared" } else { "unavailable" },
        "message":state.message,
        "trigger_description":state.current.as_ref().map(shortcut_label)
    })
}

/// A shortcut as people write it (`Ctrl+Alt+B`, not `control+alt+KeyB`),
/// in a form that also parses back.
pub(crate) fn shortcut_label(shortcut: &Shortcut) -> String {
    let mac = cfg!(target_os = "macos");
    let mut parts: Vec<String> = [
        (Modifiers::CONTROL, "Ctrl"),
        (Modifiers::ALT, if mac { "Option" } else { "Alt" }),
        (Modifiers::SHIFT, "Shift"),
        (Modifiers::SUPER, if mac { "Cmd" } else { "Super" }),
    ]
    .into_iter()
    .filter(|(flag, _)| shortcut.mods.contains(*flag))
    .map(|(_, name)| name.to_owned())
    .collect();
    let key = shortcut.key.to_string();
    parts.push(
        key.strip_prefix("Key")
            .or_else(|| key.strip_prefix("Digit"))
            .unwrap_or(&key)
            .to_owned(),
    );
    parts.join("+")
}

#[tauri::command]
pub(crate) fn set_shortcut(
    trigger: String,
    app: tauri::AppHandle,
    runtime: tauri::State<'_, Arc<Arcade>>,
) -> Result<serde_json::Value, String> {
    let trigger = shortcut_syntax::saved_trigger(&trigger)?;
    let _change = link::settings_change_lock();
    let previous = runtime
        .storage()
        .setting("global_shortcut")
        .ok()
        .flatten()
        .and_then(|saved| shortcut_syntax::saved_trigger(&saved).ok())
        .unwrap_or_else(|| shortcut_syntax::DEFAULT.into());
    let result = apply_shortcut_on_ui(&app, &trigger)?;
    if let Err(error) = runtime.storage().set_setting("global_shortcut", &trigger) {
        let _ = apply_shortcut_on_ui(&app, &previous);
        return Err(error.to_string());
    }
    if let Err(error) = link::publish_settings(&runtime) {
        let _ = runtime.storage().set_setting("global_shortcut", &previous);
        let _ = apply_shortcut_on_ui(&app, &previous);
        let _ = link::publish_settings(&runtime);
        return Err(error.to_string());
    }
    let status = shortcut_status(app.clone());
    let _ = app.emit("arcade://shortcut-status", status.clone());
    let _ = result;
    Ok(status)
}

pub(crate) fn manual_shortcut(hint: String) -> arcade_link::app::ShortcutSetResult {
    arcade_link::app::ShortcutSetResult {
        applied: false,
        via: arcade_link::app::ShortcutVia::Manual,
        hint: Some(hint),
    }
}

pub(crate) fn apply_shortcut_on_ui(
    app: &tauri::AppHandle,
    canonical: &str,
) -> Result<arcade_link::app::ShortcutSetResult, String> {
    #[cfg(target_os = "linux")]
    if let Some(controller) = app.try_state::<wayland_shortcut::WaylandShortcutController>() {
        if canonical.is_empty() {
            controller.set_preferred_trigger(String::new())?;
            return Ok(arcade_link::app::ShortcutSetResult {
                applied: true,
                via: arcade_link::app::ShortcutVia::Portal,
                hint: None,
            });
        }
        if canonical.contains(' ') {
            return Ok(manual_shortcut(String::from(
                "Bind `arcade-desktop --toggle` in your desktop's keyboard settings; this portal accepts one chord.",
            )));
        }
        let trigger = match shortcut_syntax::xdg_trigger(canonical) {
            Ok(trigger) => trigger,
            Err(error) => {
                return Ok(manual_shortcut(format!(
                    "{error}. Bind `arcade-desktop --toggle` in your desktop's keyboard settings."
                )));
            }
        };
        controller.set_preferred_trigger(trigger)?;
        return Ok(arcade_link::app::ShortcutSetResult {
            applied: true,
            via: arcade_link::app::ShortcutVia::Portal,
            hint: None,
        });
    }
    if canonical.is_empty() {
        if let Some(controller) = app.try_state::<NativeShortcutController>() {
            let mut state = controller
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(previous) = state.current.take() {
                let _ = app.global_shortcut().unregister(previous);
            }
            state.cleared = true;
            state.message = CLEARED_MESSAGE.into();
        }
        return Ok(arcade_link::app::ShortcutSetResult {
            applied: true,
            via: arcade_link::app::ShortcutVia::Native,
            hint: None,
        });
    }
    if canonical.contains(' ') {
        return Ok(manual_shortcut(
            "Bind `arcade-desktop --toggle` in your desktop's keyboard settings; native registration accepts one chord.".into(),
        ));
    }
    let shortcut = match canonical.parse::<Shortcut>() {
        Ok(shortcut) if !shortcut.mods.is_empty() => shortcut,
        _ => {
            return Ok(manual_shortcut(
                "Bind `arcade-desktop --toggle` in your desktop's keyboard settings.".into(),
            ));
        }
    };
    let Some(controller) = app.try_state::<NativeShortcutController>() else {
        return Ok(manual_shortcut(
            "Bind `arcade-desktop --toggle` in your desktop's keyboard settings.".into(),
        ));
    };
    let mut state = controller
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.current != Some(shortcut) {
        if let Err(error) = app.global_shortcut().register(shortcut) {
            state.message = format!("Shortcut needs manual registration: {error}");
            return Ok(manual_shortcut(
                "Bind `arcade-desktop --toggle` in your desktop's keyboard settings.".into(),
            ));
        }
        if let Some(previous) = state.current {
            let _ = app.global_shortcut().unregister(previous);
        }
        state.current = Some(shortcut);
    }
    state.cleared = false;
    state.message = "Arcade Box global shortcut is registered".into();
    Ok(arcade_link::app::ShortcutSetResult {
        applied: true,
        via: arcade_link::app::ShortcutVia::Native,
        hint: None,
    })
}

pub(crate) fn set_shortcut_from_link(
    app: &tauri::AppHandle,
    accelerator: String,
) -> Result<arcade_link::app::ShortcutSetResult, arcade_link::LinkError> {
    let canonical = shortcut_syntax::saved_trigger(&accelerator)
        .map_err(|error| arcade_link::LinkError::denied(&error))?;
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    let app_handle = app.clone();
    app.run_on_main_thread(move || {
        let result = apply_shortcut_on_ui(&app_handle, &canonical)
            .map_err(arcade_link::LinkError::unavailable);
        let _ = send.send(result);
    })
    .map_err(|error| arcade_link::LinkError::unavailable(error.to_string()))?;
    receive
        .recv()
        .map_err(|error| arcade_link::LinkError::unavailable(error.to_string()))?
}

/// `None`: the saved shortcut was cleared, so nothing is registered.
pub(crate) fn register_native_shortcut(
    app: &tauri::AppHandle,
    shortcut: Option<Shortcut>,
) -> tauri::Result<NativeShortcutController> {
    let controller = NativeShortcutController {
        state: Arc::new(Mutex::new(NativeShortcutState {
            current: None,
            cleared: shortcut.is_none(),
            message: if shortcut.is_some() {
                "Checking the global shortcut".into()
            } else {
                CLEARED_MESSAGE.into()
            },
        })),
    };
    let current = controller.state.clone();
    app.plugin(
        tauri_plugin_global_shortcut::Builder::new()
            .with_handler(move |handle, pressed, event| {
                let active = current
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .current;
                if Some(*pressed) == active && event.state() == ShortcutState::Pressed {
                    toggle_island_app(handle);
                    crate::link::publish_shortcut_used();
                }
            })
            .build(),
    )?;
    let Some(shortcut) = shortcut else {
        return Ok(controller);
    };
    let mut state = controller
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match app.global_shortcut().register(shortcut) {
        Ok(()) => {
            state.current = Some(shortcut);
            state.message = "Arcade Box global shortcut is registered".into();
        }
        Err(error) => state.message = format!("Shortcut unavailable: {error}"),
    }
    drop(state);
    Ok(controller)
}

/// What to register at start: nothing for a cleared shortcut, else the saved
/// one, or the default when it is missing or doesn't parse.
pub(crate) fn native_preference(saved: Option<&str>, default: Shortcut) -> Option<Shortcut> {
    match saved {
        Some("") => None,
        saved => Some(
            saved
                .and_then(|shortcut| shortcut.parse::<Shortcut>().ok())
                .unwrap_or(default),
        ),
    }
}

/// The one conflict the recorder shows (Link 1.4, SPEC 8.5): another Arcade
/// app's shortcut (with Take it from), a known system shortcut, or a chord
/// another program holds.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ShortcutConflictInfo {
    kind: &'static str,
    message: String,
    can_overwrite: bool,
    overwrite_label: String,
    owner_app: Option<String>,
    owner_shortcut: Option<String>,
}

fn conflict_info(conflict: arcade_link::hotkeys::Conflict) -> ShortcutConflictInfo {
    use arcade_link::hotkeys::ConflictKind;
    let can_overwrite = conflict.can_overwrite();
    let overwrite_label = conflict.overwrite_label();
    let (kind, owner_app, owner_shortcut) = match conflict.kind {
        ConflictKind::Arcade {
            app_id,
            shortcut_id,
            ..
        } => ("arcade", Some(app_id), Some(shortcut_id)),
        ConflictKind::System { .. } => ("system", None, None),
        ConflictKind::Held => ("held", None, None),
    };
    ShortcutConflictInfo {
        kind,
        message: conflict.message,
        can_overwrite,
        overwrite_label,
        owner_app,
        owner_shortcut,
    }
}

#[tauri::command(async)]
pub(crate) fn check_shortcut_conflict(
    accelerator: String,
    runtime: tauri::State<'_, Arc<Arcade>>,
) -> Option<ShortcutConflictInfo> {
    if accelerator.trim().is_empty() {
        return None;
    }
    let registry = arcade_link::Registry::load(&arcade_link::Locations::discover());
    let own = link::effective_shortcut(&runtime);
    let own: Vec<&str> = if own.is_empty() {
        vec![]
    } else {
        vec![own.as_str()]
    };
    arcade_link::hotkeys::check(Some(&registry), arcade_link::ids::BOX, &accelerator, &own)
        .map(conflict_info)
}

/// "Take it from <App>": asks the running peer to clear its binding first.
#[tauri::command(async)]
pub(crate) fn release_shortcut_owner(app_id: String, shortcut_id: String) -> Result<(), String> {
    let locations = arcade_link::Locations::discover();
    let me = arcade_link::PeerInfo {
        id: arcade_link::ids::BOX.into(),
        version: env!("CARGO_PKG_VERSION").into(),
    };
    if arcade_link::hotkeys::release_from_peer(&locations, &me, &app_id, &shortcut_id) {
        return Ok(());
    }
    let name = arcade_link::Registry::load(&locations)
        .get(&app_id)
        .map(|manifest| manifest.name.clone())
        .unwrap_or(app_id);
    Err(format!(
        "{name} didn't give up this shortcut. Change it in {name} first, or choose another."
    ))
}

#[derive(Clone, serde::Serialize)]
struct RecordPayload {
    kind: &'static str,
    value: Option<String>,
}

/// Each start is a generation; stopping (or the next start) ends the one before.
static RECORDING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Windows: Link's low-level hook records the next chord, so Win combinations,
/// Print and chords other programs hold can be picked; its steps arrive as
/// `arcade://shortcut-record`. Elsewhere returns false and the page reads keys.
#[tauri::command]
pub(crate) fn start_shortcut_recording(app: tauri::AppHandle) -> bool {
    use std::sync::atomic::Ordering;
    let generation = RECORDING.fetch_add(1, Ordering::SeqCst) + 1;
    if !cfg!(windows) {
        return false;
    }
    let (started, ready) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // The previous recording's hook may still be letting go.
        let mut hook = None;
        for _ in 0..20 {
            hook = arcade_link::hotkeys::record();
            if hook.is_some() || RECORDING.load(Ordering::SeqCst) != generation {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = started.send(hook.is_some());
        let Some(hook) = hook else { return };
        while RECORDING.load(Ordering::SeqCst) == generation {
            while let Some(event) = hook.try_next() {
                use arcade_link::hotkeys::RecordEvent as E;
                let (kind, value, done) = match event {
                    E::Held(mods) => ("held", Some(mods), false),
                    E::Chord(chord) => ("chord", Some(chord), true),
                    E::Invalid(why) => ("invalid", Some(why), false),
                    E::Cancel => ("cancel", None, true),
                    E::Clear => ("clear", None, true),
                };
                let _ = app.emit("arcade://shortcut-record", RecordPayload { kind, value });
                if done {
                    return;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    });
    ready
        .recv_timeout(std::time::Duration::from_secs(1))
        .unwrap_or(false)
}

#[tauri::command]
pub(crate) fn stop_shortcut_recording() {
    RECORDING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cleared_shortcut_registers_nothing_at_start() {
        let default = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::Space);
        assert_eq!(native_preference(Some(""), default), None);
        assert_eq!(native_preference(None, default), Some(default));
        assert_eq!(native_preference(Some("not a key"), default), Some(default));
        assert_eq!(
            native_preference(Some("Ctrl+Alt+B"), default),
            Some(Shortcut::new(
                Some(Modifiers::CONTROL | Modifiers::ALT),
                Code::KeyB
            ))
        );
    }

    #[test]
    fn an_arcade_conflict_offers_take_it_from() {
        let info = conflict_info(arcade_link::hotkeys::Conflict {
            kind: arcade_link::hotkeys::ConflictKind::Arcade {
                app_id: "arcade.shelf".into(),
                app_name: "Arcade Shelf".into(),
                shortcut_id: "show-shelf".into(),
            },
            message: "Arcade Shelf already uses Ctrl+Alt+S.".into(),
        });
        assert!(info.can_overwrite);
        assert_eq!(info.overwrite_label, "Take it from Shelf");
        assert_eq!(info.owner_app.as_deref(), Some("arcade.shelf"));
        assert_eq!(info.owner_shortcut.as_deref(), Some("show-shelf"));
        let held = conflict_info(arcade_link::hotkeys::Conflict {
            kind: arcade_link::hotkeys::ConflictKind::Held,
            message: "Another program already uses it.".into(),
        });
        assert!(!held.can_overwrite);
    }

    #[test]
    fn shortcut_labels_are_readable_and_parse_back() {
        for (shortcut, label) in [
            (
                Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyB),
                "Ctrl+Alt+B",
            ),
            (
                Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::Digit7),
                "Ctrl+Shift+7",
            ),
            (
                Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::Space),
                "Ctrl+Alt+Space",
            ),
        ] {
            if cfg!(not(target_os = "macos")) {
                assert_eq!(shortcut_label(&shortcut), label);
            }
            assert_eq!(
                shortcut_label(&shortcut).parse::<Shortcut>().unwrap(),
                shortcut
            );
        }
    }
}
