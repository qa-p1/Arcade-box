//! The system material for the Dashboard (premium plan: "per platform", STANDARD §7).
//!
//! Windows 11 draws Mica behind the Dashboard's sidebar when the user turns it on in Settings (off by default, so
//! nothing changes unless asked). The window is created transparent with the Mica effect; the page then lets the
//! sidebar show through (`.system-material`). Windows 10 has no Mica, so the switch isn't offered there: a
//! transparent window without a backdrop would show the desktop. macOS would need Tauri's private API for a
//! transparent WebView (not App Store safe), and Linux stays opaque as the standard requires; neither offers it.

use std::sync::atomic::{AtomicBool, Ordering};

/// The saved switch (`"true"` / `"false"`).
pub(crate) const PREFERENCE: &str = "system_material";

/// Whether the Dashboard that exists now was created with the material.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// What Settings shows: whether the switch is offered, its saved value, and whether the open Dashboard has it.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MaterialState {
    supported: bool,
    enabled: bool,
    active: bool,
}

#[cfg(windows)]
fn windows_build() -> Option<u32> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let key: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\0"
        .encode_utf16()
        .collect();
    let name: Vec<u16> = "CurrentBuildNumber\0".encode_utf16().collect();
    let mut buffer = [0u16; 32];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: both names are NUL-terminated and `size` is the buffer's size in bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }
    let text = String::from_utf16_lossy(&buffer);
    text.trim_end_matches('\0').trim().parse().ok()
}

/// Windows 11 (build 22000 and later) only.
pub(crate) fn supported() -> bool {
    #[cfg(windows)]
    {
        windows_build().is_some_and(|build| build >= 22_000)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn saved(app: &tauri::AppHandle) -> bool {
    use tauri::Manager;
    app.try_state::<std::sync::Arc<arcade_core::Arcade>>()
        .and_then(|runtime| runtime.storage().setting(PREFERENCE).ok().flatten())
        .is_some_and(|value| value == "true")
}

/// Sets up a new Dashboard window's config: transparent with Mica when the switch is on and supported.
pub(crate) fn prepare(app: &tauri::AppHandle, config: &mut tauri::utils::config::WindowConfig) {
    let on = supported() && saved(app);
    ACTIVE.store(on, Ordering::SeqCst);
    if on {
        config.transparent = true;
        config.window_effects = Some(tauri::utils::config::WindowEffectsConfig {
            effects: vec![tauri::utils::WindowEffect::Mica],
            state: None,
            radius: None,
            color: None,
        });
    }
}

#[tauri::command]
pub(crate) fn system_material(app: tauri::AppHandle) -> MaterialState {
    MaterialState {
        supported: supported(),
        enabled: saved(&app),
        active: ACTIVE.load(Ordering::SeqCst),
    }
}
