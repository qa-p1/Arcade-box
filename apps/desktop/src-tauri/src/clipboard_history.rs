//! Explicitly opted-in local clipboard history. Clipboard contents are stored
//! separately from tool/job history and are never copied into diagnostic logs.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::State;
use tauri_plugin_clipboard_manager::ClipboardExt;

const MAX_ITEMS: usize = 500;
/// BX1 (AUDIT/memory.md): the whole history stays in memory, and one image can be 8 MB of RGBA (10.7 MB as
/// base64), so 500 items could hold gigabytes. Past this many bytes of text and image data, the oldest unpinned
/// items go first, as they do past `MAX_ITEMS`.
const MAX_STORED_BYTES: usize = 64 * 1024 * 1024;
const MAX_PINNED: usize = 100;
const MAX_TEXT_BYTES: usize = 1024 * 1024;
const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_IMAGE_EDGE: u32 = 4096;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardHistoryItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub image_rgba_base64: Option<String>,
    #[serde(default)]
    pub image_width: Option<u32>,
    #[serde(default)]
    pub image_height: Option<u32>,
    #[serde(default)]
    pub preview: String,
    #[serde(default)]
    pub captured_at: u64,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub source_application: Option<String>,
    /// Fields a newer Box added to an item; kept so a downgrade does not lose them (FS-2).
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

/// The file's schema version. A file without the field is the v1 shape every released Box wrote.
const HISTORY_SCHEMA: u32 = 1;

fn default_schema() -> u32 {
    HISTORY_SCHEMA
}

fn default_retention_days() -> u16 {
    7
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredHistory {
    /// Never lowered on save: a file written by a newer Box keeps its number.
    #[serde(default = "default_schema")]
    schema: u32,
    #[serde(default)]
    enabled: bool,
    #[serde(default = "default_retention_days")]
    retention_days: u16,
    #[serde(default)]
    excluded_applications: Vec<String>,
    #[serde(default)]
    items: Vec<ClipboardHistoryItem>,
    /// Fields a newer Box added; kept so a downgrade does not lose them (FS-2).
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for StoredHistory {
    fn default() -> Self {
        Self {
            schema: HISTORY_SCHEMA,
            enabled: false,
            retention_days: default_retention_days(),
            excluded_applications: Vec::new(),
            items: Vec::new(),
            extra: serde_json::Map::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardHistoryStatus {
    pub enabled: bool,
    pub retention_days: u16,
    pub item_count: usize,
    pub pinned_count: usize,
    pub source_application_available: bool,
    pub excluded_applications: Vec<String>,
    pub message: &'static str,
}

#[derive(Clone)]
pub struct ClipboardHistory {
    path: PathBuf,
    inner: Arc<Mutex<StoredHistory>>,
    monitor_started: Arc<AtomicBool>,
}

impl ClipboardHistory {
    pub fn open(path: PathBuf) -> Result<Self, String> {
        let history = if path.exists() {
            let loaded = fs::read(&path)
                .map_err(|error| format!("could not read it: {error}"))
                .and_then(|bytes| {
                    serde_json::from_slice::<StoredHistory>(&bytes)
                        .map_err(|error| format!("could not decode it: {error}"))
                });
            match loaded {
                Ok(mut history) => {
                    history.schema = history.schema.max(HISTORY_SCHEMA);
                    history
                }
                Err(reason) => {
                    // Never stop Box from starting over a history file, and never delete it (FS-2).
                    set_unreadable_aside(&path, &reason);
                    StoredHistory::default()
                }
            }
        } else {
            StoredHistory::default()
        };
        let service = Self {
            path,
            inner: Arc::new(Mutex::new(history)),
            monitor_started: Arc::new(AtomicBool::new(false)),
        };
        service.expire_and_save()?;
        Ok(service)
    }

    pub fn start_monitor(&self, app: tauri::AppHandle) {
        use tauri::Manager as _;
        fn clipboard_app_present(app: &tauri::AppHandle) -> bool {
            app.try_state::<std::sync::Arc<arcade_core::Arcade>>()
                .is_some_and(|runtime| {
                    arcade_core::link::consumer::peer_action(
                        &runtime,
                        arcade_link::ids::CLIPBOARD,
                        "clipboard.pick",
                    )
                    .is_some()
                })
        }
        if self.monitor_started.swap(true, Ordering::AcqRel) {
            return;
        }
        let service = self.clone();
        let _ = std::thread::Builder::new()
            .name("arcade-clipboard-history".into())
            .spawn(move || {
                // Fingerprint of the last clipboard content seen. An unchanged
                // clipboard skips the foreground lookup, copy, and store work.
                let mut last_seen: Option<u64> = None;
                // One clipboard history per desktop: while Arcade Clipboard is
                // installed it keeps the history and Box only reads from it.
                let mut peer_checked: Option<std::time::Instant> = None;
                let mut peer_present = false;
                loop {
                    std::thread::sleep(Duration::from_millis(1200));
                    if !service.is_enabled() {
                        last_seen = None;
                        continue;
                    }
                    if peer_checked.is_none_or(|at| at.elapsed() > Duration::from_secs(30)) {
                        peer_checked = Some(std::time::Instant::now());
                        peer_present = clipboard_app_present(&app);
                    }
                    if peer_present {
                        last_seen = None;
                        continue;
                    }
                    if let Ok(text) = app.clipboard().read_text()
                        && !text.trim().is_empty()
                    {
                        let mut hasher = DefaultHasher::new();
                        "text".hash(&mut hasher);
                        text.hash(&mut hasher);
                        let fingerprint = hasher.finish();
                        if last_seen != Some(fingerprint) {
                            let source = foreground_application_name();
                            if service.capture_text(text, source).unwrap_or(false) {
                                last_seen = Some(fingerprint);
                            }
                        }
                        continue;
                    }
                    if let Ok(image) = app.clipboard().read_image() {
                        let width = image.width();
                        let height = image.height();
                        if !valid_image_dimensions(width, height) {
                            let mut hasher = DefaultHasher::new();
                            "oversized-image".hash(&mut hasher);
                            width.hash(&mut hasher);
                            height.hash(&mut hasher);
                            last_seen = Some(hasher.finish());
                            continue;
                        }
                        let mut hasher = DefaultHasher::new();
                        "image".hash(&mut hasher);
                        width.hash(&mut hasher);
                        height.hash(&mut hasher);
                        image.rgba().hash(&mut hasher);
                        let fingerprint = hasher.finish();
                        if last_seen == Some(fingerprint) {
                            continue;
                        }
                        let rgba = image.rgba().to_vec();
                        let source = foreground_application_name();
                        drop(image);
                        if service
                            .capture_image(rgba, width, height, source)
                            .unwrap_or(false)
                        {
                            last_seen = Some(fingerprint);
                        }
                    }
                }
            });
    }

    fn is_enabled(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .enabled
    }

    pub fn status(&self) -> ClipboardHistoryStatus {
        let state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ClipboardHistoryStatus {
            enabled: state.enabled,
            retention_days: state.retention_days,
            item_count: state.items.len(),
            pinned_count: state.items.iter().filter(|item| item.pinned).count(),
            source_application_available: source_application_supported(),
            excluded_applications: state.excluded_applications.clone(),
            message: if state.enabled {
                "Clipboard history is enabled. Captured content stays in its private local store."
            } else {
                "Clipboard history is off. Arcade Box will not read clipboard contents for history."
            },
        }
    }

    pub fn list(&self, query: &str) -> Vec<ClipboardHistoryItem> {
        let state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let query = query.trim().to_lowercase();
        state
            .items
            .iter()
            .filter(|item| {
                query.is_empty()
                    || item.preview.to_lowercase().contains(&query)
                    || item
                        .text
                        .as_ref()
                        .is_some_and(|text| text.to_lowercase().contains(&query))
                    || item
                        .source_application
                        .as_ref()
                        .is_some_and(|name| name.to_lowercase().contains(&query))
            })
            .cloned()
            .collect()
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<ClipboardHistoryStatus, String> {
        {
            let mut state = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.enabled = enabled;
            self.save_locked(&state)?;
        }
        Ok(self.status())
    }

    pub fn set_retention_days(
        &self,
        retention_days: u16,
    ) -> Result<ClipboardHistoryStatus, String> {
        if !matches!(retention_days, 1 | 7 | 30 | 90) {
            return Err("Choose a retention period of 1, 7, 30, or 90 days".into());
        }
        {
            let mut state = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.retention_days = retention_days;
            expire_items(&mut state);
            self.save_locked(&state)?;
        }
        Ok(self.status())
    }

    pub fn set_excluded_applications(
        &self,
        names: Vec<String>,
    ) -> Result<ClipboardHistoryStatus, String> {
        if names.len() > 64
            || names.iter().any(|name| {
                name.trim().is_empty() || name.len() > 160 || name.chars().any(char::is_control)
            })
        {
            return Err(
                "Application exclusions must be up to 64 non-empty names of 160 characters or less"
                    .into(),
            );
        }
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.excluded_applications = names
            .into_iter()
            .map(|name| name.trim().to_lowercase())
            .filter(|name| !name.is_empty())
            .collect();
        self.save_locked(&state)?;
        drop(state);
        Ok(self.status())
    }

    pub fn pin(&self, id: &str, pinned: bool) -> Result<(), String> {
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if pinned && state.items.iter().filter(|item| item.pinned).count() >= MAX_PINNED {
            return Err(format!(
                "Clipboard history can keep up to {MAX_PINNED} items pinned"
            ));
        }
        let item = state
            .items
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or("Clipboard history item was not found")?;
        item.pinned = pinned;
        self.save_locked(&state)
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous = state.items.len();
        state.items.retain(|item| item.id != id);
        if previous == state.items.len() {
            return Err("Clipboard history item was not found".into());
        }
        self.save_locked(&state)
    }

    pub fn clear(&self) -> Result<(), String> {
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.items.clear();
        self.save_locked(&state)
    }

    pub fn copy_item(&self, id: &str, app: &tauri::AppHandle) -> Result<(), String> {
        let item = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .items
            .iter()
            .find(|item| item.id == id)
            .cloned()
            .ok_or("Clipboard history item was not found")?;
        if let Some(text) = item.text {
            return app
                .clipboard()
                .write_text(text)
                .map_err(|error| error.to_string());
        }
        if item.kind == "image" {
            let width = item.image_width.ok_or("Clipboard image width is missing")?;
            let height = item
                .image_height
                .ok_or("Clipboard image height is missing")?;
            let encoded = item
                .image_rgba_base64
                .as_deref()
                .ok_or("Clipboard image pixels are missing")?;
            let rgba = STANDARD
                .decode(encoded)
                .map_err(|_| "Clipboard image data is invalid")?;
            let expected = (width as usize)
                .saturating_mul(height as usize)
                .saturating_mul(4);
            if width == 0
                || height == 0
                || width > MAX_IMAGE_EDGE
                || height > MAX_IMAGE_EDGE
                || rgba.len() != expected
                || rgba.len() > MAX_IMAGE_BYTES
            {
                return Err("Clipboard image data is outside the supported size limits".into());
            }
            let image = tauri::image::Image::new_owned(rgba, width, height);
            return app
                .clipboard()
                .write_image(&image)
                .map_err(|error| error.to_string());
        }
        Err("This clipboard item cannot be restored as text".into())
    }

    fn capture_text(
        &self,
        text: String,
        source_application: Option<String>,
    ) -> Result<bool, String> {
        if text.len() > MAX_TEXT_BYTES || is_sensitive_text(&text) {
            return Ok(true);
        }
        let mut hasher = DefaultHasher::new();
        "text".hash(&mut hasher);
        text.hash(&mut hasher);
        let id = format!("clip-{:016x}", hasher.finish());
        let source_application = source_application.map(|name| name.to_lowercase());
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.enabled || source_is_excluded(&state, source_application.as_deref()) {
            return Ok(false);
        }
        if state.items.first().is_some_and(|item| item.id == id) {
            return Ok(true);
        }
        let preview = text
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(160)
            .collect::<String>();
        let captured_at = unix_now();
        state.items.insert(
            0,
            ClipboardHistoryItem {
                id,
                kind: if is_file_reference(&text) {
                    "file"
                } else {
                    "text"
                }
                .into(),
                text: Some(text),
                image_rgba_base64: None,
                image_width: None,
                image_height: None,
                preview,
                captured_at,
                pinned: false,
                source_application,
                extra: serde_json::Map::new(),
            },
        );
        trim_history(&mut state);
        self.save_locked(&state)?;
        Ok(true)
    }

    fn capture_image(
        &self,
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        source_application: Option<String>,
    ) -> Result<bool, String> {
        let expected = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        if !valid_image_dimensions(width, height)
            || rgba.len() != expected
            || rgba.len() > MAX_IMAGE_BYTES
        {
            return Ok(true);
        }
        let mut hasher = DefaultHasher::new();
        "image".hash(&mut hasher);
        width.hash(&mut hasher);
        height.hash(&mut hasher);
        rgba.hash(&mut hasher);
        let id = format!("clip-{:016x}", hasher.finish());
        let source_application = source_application.map(|name| name.to_lowercase());
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.enabled || source_is_excluded(&state, source_application.as_deref()) {
            return Ok(false);
        }
        if state.items.first().is_some_and(|item| item.id == id) {
            return Ok(true);
        }
        state.items.insert(
            0,
            ClipboardHistoryItem {
                id,
                kind: "image".into(),
                text: None,
                image_rgba_base64: Some(STANDARD.encode(rgba)),
                image_width: Some(width),
                image_height: Some(height),
                preview: format!("Image · {width} × {height}"),
                captured_at: unix_now(),
                pinned: false,
                source_application,
                extra: serde_json::Map::new(),
            },
        );
        trim_history(&mut state);
        self.save_locked(&state)?;
        Ok(true)
    }

    fn expire_and_save(&self) -> Result<(), String> {
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        expire_items(&mut state);
        self.save_locked(&state)
    }

    fn save_locked(&self, state: &StoredHistory) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create private clipboard storage: {error}"))?;
            set_private_directory_permissions(parent)?;
        }
        let bytes = serde_json::to_vec(state).map_err(|error| error.to_string())?;
        let mut temporary = self.path.clone();
        temporary.set_extension("json.tmp");
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&temporary)
            .map_err(|error| format!("Could not save clipboard history: {error}"))?;
        file.write_all(&bytes)
            .map_err(|error| format!("Could not save clipboard history: {error}"))?;
        file.sync_all()
            .map_err(|error| format!("Could not finish saving clipboard history: {error}"))?;
        drop(file);
        set_private_file_permissions(&temporary)?;
        fs::rename(&temporary, &self.path)
            .map_err(|error| format!("Could not publish clipboard history: {error}"))
    }
}

fn source_is_excluded(state: &StoredHistory, source: Option<&str>) -> bool {
    source.is_some_and(|source| {
        let source = normalized_application_name(source);
        source.contains("arcade")
            || state.excluded_applications.iter().any(|excluded| {
                let excluded = normalized_application_name(excluded);
                !excluded.is_empty() && source.contains(&excluded)
            })
    })
}

fn normalized_application_name(name: &str) -> String {
    name.chars()
        .flat_map(char::to_lowercase)
        .filter(|character| character.is_alphanumeric())
        .collect()
}

fn is_sensitive_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "-----begin private key-----",
        "-----begin rsa private key-----",
        "-----begin ec private key-----",
        "-----begin dsa private key-----",
        "-----begin openpgp private key-----",
        "-----begin openssh private key-----",
        "-----begin encrypted private key-----",
        "authorization: bearer ",
        "authorization: basic ",
        "bearer eyj",
        "api_key=",
        "api-key=",
        "api key:",
        "access_token=",
        "refresh_token=",
        "password=",
        "password =",
        "password:",
        "password :",
        "passwd=",
        "passwd:",
        "pwd=",
        "passphrase=",
        "passphrase:",
        "client_secret=",
        "client-secret=",
        "secret_key=",
        "secret-key=",
        "api_token=",
        "private_key=",
        "aws_secret_access_key=",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn is_file_reference(text: &str) -> bool {
    let lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    !lines.is_empty() && lines.iter().all(|line| line.starts_with("file://"))
}

fn trim_history(state: &mut StoredHistory) {
    expire_items(state);
    let mut stored: usize = state.items.iter().map(stored_bytes).sum();
    while state.items.len() > MAX_ITEMS || stored > MAX_STORED_BYTES {
        let Some(index) = state.items.iter().rposition(|item| !item.pinned) else {
            break;
        };
        stored -= stored_bytes(&state.items.remove(index));
    }
}

fn stored_bytes(item: &ClipboardHistoryItem) -> usize {
    item.text.as_ref().map_or(0, String::len)
        + item.image_rgba_base64.as_ref().map_or(0, String::len)
}

fn expire_items(state: &mut StoredHistory) {
    let expiry = unix_now().saturating_sub(u64::from(state.retention_days) * 24 * 60 * 60);
    state
        .items
        .retain(|item| item.pinned || item.captured_at >= expiry);
}

/// Move a history file Box cannot read to `<name>.unreadable-<unix seconds>` so it is kept, and say so once.
fn set_unreadable_aside(path: &Path, reason: &str) {
    let mut aside = path.as_os_str().to_owned();
    aside.push(format!(".unreadable-{}", unix_now()));
    let aside = PathBuf::from(aside);
    let kept = fs::rename(path, &aside).or_else(|_| fs::copy(path, &aside).map(|_| ()));
    match kept {
        Ok(()) => eprintln!(
            "clipboard history: {reason}; kept it as {} and started with an empty history",
            aside.display()
        ),
        Err(error) => eprintln!(
            "clipboard history: {reason}; could not keep a copy ({error}); started with an empty history"
        ),
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(unix)]
fn set_private_directory_permissions(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("Could not secure clipboard storage directory: {error}"))
}

#[cfg(not(unix))]
fn set_private_directory_permissions(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn set_private_file_permissions(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("Could not secure clipboard history file: {error}"))
}

#[cfg(not(unix))]
fn set_private_file_permissions(_path: &Path) -> Result<(), String> {
    Ok(())
}

fn foreground_application_name() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        // Windows exposes the process owning the foreground window without an
        // accessibility grant. Keep the returned value to a basename only.
        return windows_foreground_application_name();
    }
    #[cfg(target_os = "macos")]
    {
        // Accessibility permissions may be required. A failed lookup leaves
        // capture active but does not apply application-name exclusions.
        return macos_frontmost_application_name();
    }
    #[cfg(target_os = "linux")]
    {
        // Wayland deliberately does not expose another application's active
        // window to ordinary clients. X11 helpers are optional and queried
        // without a shell.
        return linux_active_application_name();
    }
    #[allow(unreachable_code)]
    None
}

fn source_application_supported() -> bool {
    #[cfg(target_os = "windows")]
    {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        return true;
    }
    #[cfg(target_os = "linux")]
    {
        return !is_wayland_session()
            && std::env::var_os("DISPLAY").is_some_and(|display| !display.is_empty())
            && executable_on_path("xdotool");
    }
    #[allow(unreachable_code)]
    false
}

#[cfg(target_os = "windows")]
fn windows_foreground_application_name() -> Option<String> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        },
        UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    };
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        return None;
    }
    let mut process_id = 0;
    unsafe { GetWindowThreadProcessId(window, &mut process_id) };
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
    if process.is_null() {
        return None;
    }
    let mut buffer = vec![0u16; 32_768];
    let mut length = buffer.len() as u32;
    let success = unsafe {
        QueryFullProcessImageNameW(process as HANDLE, 0, buffer.as_mut_ptr(), &mut length)
    };
    unsafe { CloseHandle(process as HANDLE) };
    if success == 0 {
        return None;
    }
    let path = std::ffi::OsString::from_wide(&buffer[..length as usize]);
    Path::new(&path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

#[cfg(target_os = "macos")]
fn macos_frontmost_application_name() -> Option<String> {
    let output = arcade_link::process::command("osascript")
        .args(["-e", "tell application \"System Events\" to get name of first application process whose frontmost is true"])
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[cfg(target_os = "linux")]
fn linux_active_application_name() -> Option<String> {
    if is_wayland_session() {
        return None;
    }
    let output = arcade_link::process::command("xdotool")
        .args(["getwindowfocus", "getwindowpid"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let pid = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let comm_path = PathBuf::from("/proc").join(pid).join("comm");
    fs::read_to_string(comm_path)
        .ok()
        .map(|name| name.trim().to_owned())
}

#[cfg(target_os = "linux")]
fn is_wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty())
        || std::env::var("XDG_SESSION_TYPE")
            .is_ok_and(|session| session.eq_ignore_ascii_case("wayland"))
}

#[cfg(target_os = "linux")]
fn executable_on_path(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|directory| {
        let candidate = directory.join(name);
        let Ok(metadata) = candidate.metadata() else {
            return false;
        };
        if !metadata.is_file() {
            return false;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            metadata.permissions().mode() & 0o111 != 0
        }
        #[cfg(not(unix))]
        {
            true
        }
    })
}

fn valid_image_dimensions(width: u32, height: u32) -> bool {
    width > 0
        && height > 0
        && width <= MAX_IMAGE_EDGE
        && height <= MAX_IMAGE_EDGE
        && (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4)
            <= MAX_IMAGE_BYTES
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn windows_foreground_application_name() -> Option<String> {
    None
}

#[tauri::command(async)]
pub fn clipboard_history_status(history: State<'_, ClipboardHistory>) -> ClipboardHistoryStatus {
    history.status()
}

#[tauri::command(async)]
pub fn list_clipboard_history(
    query: String,
    history: State<'_, ClipboardHistory>,
) -> Vec<ClipboardHistoryItem> {
    history.list(&query)
}

#[tauri::command(async)]
pub fn set_clipboard_history_enabled(
    enabled: bool,
    history: State<'_, ClipboardHistory>,
) -> Result<ClipboardHistoryStatus, String> {
    history.set_enabled(enabled)
}

#[tauri::command(async)]
pub fn set_clipboard_history_retention(
    days: u16,
    history: State<'_, ClipboardHistory>,
) -> Result<ClipboardHistoryStatus, String> {
    history.set_retention_days(days)
}

#[tauri::command(async)]
pub fn set_clipboard_history_exclusions(
    applications: Vec<String>,
    history: State<'_, ClipboardHistory>,
) -> Result<ClipboardHistoryStatus, String> {
    history.set_excluded_applications(applications)
}

#[tauri::command(async)]
pub fn pin_clipboard_history_item(
    id: String,
    pinned: bool,
    history: State<'_, ClipboardHistory>,
) -> Result<(), String> {
    history.pin(&id, pinned)
}

#[tauri::command(async)]
pub fn delete_clipboard_history_item(
    id: String,
    history: State<'_, ClipboardHistory>,
) -> Result<(), String> {
    history.delete(&id)
}

#[tauri::command(async)]
pub fn clear_clipboard_history(history: State<'_, ClipboardHistory>) -> Result<(), String> {
    history.clear()
}

#[tauri::command(async)]
pub fn copy_clipboard_history_item(
    id: String,
    app: tauri::AppHandle,
    history: State<'_, ClipboardHistory>,
) -> Result<(), String> {
    history.copy_item(&id, &app)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BX1: images count against a byte budget, oldest unpinned first; pinned items stay.
    #[test]
    fn history_stays_within_its_byte_budget() {
        let image = |id: usize, pinned: bool| ClipboardHistoryItem {
            id: id.to_string(),
            kind: "image".into(),
            text: None,
            image_rgba_base64: Some("A".repeat(10 * 1024 * 1024)),
            image_width: Some(1),
            image_height: Some(1),
            preview: String::new(),
            captured_at: unix_now(),
            pinned,
            source_application: None,
            extra: serde_json::Map::new(),
        };
        // Newest first, as captures insert them; the oldest one is pinned.
        let mut state = StoredHistory {
            enabled: true,
            items: (0..12).rev().map(|id| image(id, id == 0)).collect(),
            ..StoredHistory::default()
        };
        trim_history(&mut state);
        let total: usize = state.items.iter().map(stored_bytes).sum();
        assert!(total <= MAX_STORED_BYTES, "{total} bytes kept");
        let ids: Vec<&str> = state.items.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids, ["11", "10", "9", "8", "7", "0"]);
    }

    #[test]
    fn clipboard_history_requires_current_explicit_opt_in_and_respects_exclusions() {
        let directory = tempfile::tempdir().unwrap();
        let history = ClipboardHistory::open(directory.path().join("history.json")).unwrap();

        assert!(
            !history
                .capture_text("captured while disabled".into(), None)
                .unwrap()
        );
        assert!(history.list("").is_empty());

        history.set_enabled(true).unwrap();
        history
            .set_excluded_applications(vec!["Password Manager".into()])
            .unwrap();
        assert!(
            !history
                .capture_text("excluded secret".into(), Some("password-manager".into()))
                .unwrap()
        );
        assert!(
            history
                .capture_text("kept text".into(), Some("text-editor".into()))
                .unwrap()
        );
        history.set_enabled(false).unwrap();
        assert!(
            !history
                .capture_text("captured during disable race".into(), None)
                .unwrap()
        );

        let items = history.list("");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].text.as_deref(), Some("kept text"));
    }

    #[test]
    fn clipboard_history_skips_sensitive_text_and_enforces_content_caps() {
        assert!(is_sensitive_text("Password: hunter2"));
        assert!(is_sensitive_text("Authorization: Bearer abc123"));
        assert!(is_sensitive_text("-----BEGIN EC PRIVATE KEY-----"));
        assert!(is_sensitive_text("-----BEGIN OPENSSH PRIVATE KEY-----"));
        assert!(!is_sensitive_text("I forgot my password yesterday"));
        assert!(is_file_reference(
            "file:///home/user/a.txt\nfile:///home/user/b.txt"
        ));
        assert!(!is_file_reference("\n  \n"));
        assert!(valid_image_dimensions(1024, 1024));
        assert!(!valid_image_dimensions(2048, 2048));
        assert!(!valid_image_dimensions(0, 1));

        let directory = tempfile::tempdir().unwrap();
        let history = ClipboardHistory::open(directory.path().join("history.json")).unwrap();
        history.set_enabled(true).unwrap();
        assert!(
            history
                .capture_text("x".repeat(MAX_TEXT_BYTES + 1), None)
                .unwrap()
        );
        assert!(history.capture_image(vec![0; 4], 2, 2, None).unwrap());
        assert!(history.list("").is_empty());
    }

    // ---- FS-2: schema version, tolerant reads, unknown fields -------------------------------------------

    /// The exact shape Box 0.1.0 through 0.4.3 wrote: no `schema` field.
    const V0_4_3_FILE: &str = r#"{"enabled":true,"retentionDays":30,"excludedApplications":["keepass"],"items":[{"id":"1700000000000-1","kind":"text","text":"hello world","imageRgbaBase64":null,"imageWidth":null,"imageHeight":null,"preview":"hello world","capturedAt":1700000000,"pinned":true,"sourceApplication":"Terminal"},{"id":"1700000001000-2","kind":"image","text":null,"imageRgbaBase64":"AAAAAP8AAAD/AAAA/w==","imageWidth":2,"imageHeight":2,"preview":"Image 2x2","capturedAt":4102444800,"pinned":false,"sourceApplication":null}]}"#;

    fn saved_json(path: &Path) -> serde_json::Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn v0_4_3_file_loads_and_round_trips() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("clipboard-history.json");
        fs::write(&path, V0_4_3_FILE).unwrap();
        let history = ClipboardHistory::open(path.clone()).unwrap();
        let status = history.status();
        assert!(status.enabled);
        assert_eq!(status.retention_days, 30);
        assert_eq!(status.excluded_applications, ["keepass"]);
        assert_eq!(status.item_count, 2);
        let items = history.list("");
        assert_eq!(items[0].text.as_deref(), Some("hello world"));
        assert!(items[0].pinned);
        assert_eq!(items[1].image_width, Some(2));
        history.set_retention_days(30).unwrap();
        let saved = saved_json(&path);
        assert_eq!(saved["schema"], 1);
        assert_eq!(saved["items"][1]["imageRgbaBase64"], "AAAAAP8AAAD/AAAA/w==");
        assert_eq!(saved["items"][0]["sourceApplication"], "Terminal");
        assert_eq!(saved["retentionDays"], 30);
    }

    #[test]
    fn unknown_fields_survive_a_save() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("clipboard-history.json");
        fs::write(
            &path,
            r#"{"schema":1,"enabled":false,"retentionDays":7,"excludedApplications":[],"items":[{"id":"a","kind":"text","text":"t","imageRgbaBase64":null,"imageWidth":null,"imageHeight":null,"preview":"t","capturedAt":4102444800,"pinned":false,"sourceApplication":null,"tags":["x"]}],"futureSetting":{"a":1}}"#,
        )
        .unwrap();
        let history = ClipboardHistory::open(path.clone()).unwrap();
        history.set_enabled(true).unwrap();
        let saved = saved_json(&path);
        assert_eq!(saved["futureSetting"], serde_json::json!({"a": 1}));
        assert_eq!(saved["items"][0]["tags"], serde_json::json!(["x"]));
        assert_eq!(saved["enabled"], true);
        // Known fields are not swallowed into the unknown map.
        assert_eq!(saved["items"][0]["text"], "t");
        assert!(saved.get("extra").is_none());
    }

    #[test]
    fn a_newer_schema_keeps_its_number() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("clipboard-history.json");
        fs::write(
            &path,
            r#"{"schema":7,"enabled":true,"retentionDays":7,"excludedApplications":[],"items":[],"newer":true}"#,
        )
        .unwrap();
        let history = ClipboardHistory::open(path.clone()).unwrap();
        history.set_retention_days(30).unwrap();
        let saved = saved_json(&path);
        assert_eq!(saved["schema"], 7);
        assert_eq!(saved["newer"], true);
        assert_eq!(saved["retentionDays"], 30);
        assert!(history.status().enabled);
    }

    #[test]
    fn an_unreadable_file_is_moved_aside_and_box_starts_empty() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("clipboard-history.json");
        fs::write(&path, b"{ this is not json").unwrap();
        let history = ClipboardHistory::open(path.clone()).unwrap();
        assert_eq!(history.status().item_count, 0);
        let aside: Vec<_> = fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("clipboard-history.json.unreadable-"))
            .collect();
        assert_eq!(aside.len(), 1, "{aside:?}");
        assert_eq!(
            fs::read(directory.path().join(&aside[0])).unwrap(),
            b"{ this is not json"
        );
        // A fresh, valid file replaces it.
        assert_eq!(saved_json(&path)["schema"], 1);
    }

    #[test]
    fn an_incompatible_newer_file_is_moved_aside_too() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("clipboard-history.json");
        fs::write(
            &path,
            r#"{"schema":9,"enabled":"sometimes","retentionDays":7,"excludedApplications":[],"items":[]}"#,
        )
        .unwrap();
        let history = ClipboardHistory::open(path).unwrap();
        assert_eq!(history.status().item_count, 0);
        let moved = fs::read_dir(directory.path())
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .contains(".unreadable-")
            })
            .count();
        assert_eq!(moved, 1);
    }

    #[test]
    fn a_file_missing_fields_loads_with_defaults() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("clipboard-history.json");
        fs::write(
            &path,
            r#"{"enabled":true,"items":[{"id":"a","kind":"text","preview":"p","capturedAt":4102444800}]}"#,
        )
        .unwrap();
        let history = ClipboardHistory::open(path.clone()).unwrap();
        let status = history.status();
        assert!(status.enabled);
        assert_eq!(status.retention_days, 7);
        assert!(status.excluded_applications.is_empty());
        let items = history.list("");
        assert_eq!(items.len(), 1);
        assert!(!items[0].pinned && items[0].text.is_none());
        assert_eq!(saved_json(&path)["schema"], 1);
    }
}
