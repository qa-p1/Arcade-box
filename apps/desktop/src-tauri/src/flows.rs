//! Flows: saved pipelines that start by themselves.
//!
//! A flow is a saved pipeline (with logic blocks, see `arcade_core::pipeline`) plus its settings, kept beside it in
//! the settings under `flow.<pipeline id>`: whether it is on, what starts it, where its blocks sit on the canvas and
//! its last runs. The pipeline format is unchanged, so a flow also runs from search, Wheel, Find and Link like any
//! saved pipeline.
//!
//! One thread starts the flows that are on: a new file in a watched folder (once it stops growing), a schedule in
//! local time, text copied to the clipboard, or Box starting. Runs of one flow wait for each other. A flow that starts
//! more than [`MAX_RUNS_PER_MINUTE`] times in a minute is switched off (it most likely writes into the folder it
//! watches), and files Box itself just wrote never start a flow.

use crate::*;
use arcade_core::pipeline::Pipeline;
use chrono::{Datelike, Local, NaiveTime, Timelike};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const KEY_PREFIX: &str = "flow.";
pub(crate) const MAX_RUNS_PER_MINUTE: usize = 20;
/// Runs kept in a flow's log.
const RUN_LOG: usize = 20;
/// A new file starts a flow once its size has not changed for this long (a download or copy is finished).
const SETTLE: Duration = Duration::from_secs(2);
/// Files Box wrote within this long never start a flow.
const OWN_OUTPUT_MEMORY: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FlowSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub trigger: Trigger,
    /// Where the blocks sit on the canvas; only the editor reads it.
    #[serde(default)]
    pub layout: serde_json::Value,
    /// The last runs, newest first.
    #[serde(default)]
    pub runs: Vec<FlowRun>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Trigger {
    /// Only from its Run button, search, Wheel, Find or Link.
    #[default]
    Manual,
    /// A new file in `path` (not its subfolders), optionally only names matching `pattern` such as `*.pdf`.
    Folder {
        path: String,
        #[serde(default)]
        pattern: String,
    },
    Schedule {
        every: Every,
    },
    /// Text copied to the clipboard, optionally only text containing `contains`.
    Clipboard {
        #[serde(default)]
        contains: String,
    },
    /// Once, when Box starts.
    Startup,
    /// Another Arcade app announced `event` (Link `app.event`), such as Lens capturing text.
    AppEvent {
        app: String,
        event: String,
        /// How the app names it ("Lens captures text"), kept for the flow's card.
        #[serde(default)]
        title: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "unit", rename_all = "snake_case")]
pub(crate) enum Every {
    Minutes {
        n: u32,
    },
    Hours {
        n: u32,
    },
    /// Every day at `at` ("21:00", local time).
    Day {
        at: String,
    },
    /// Every week on `day` (0 = Monday … 6 = Sunday) at `at`.
    Week {
        day: u8,
        at: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FlowRun {
    /// Seconds since 1970.
    pub at: u64,
    pub ok: bool,
    pub message: String,
    /// What started it: "folder", "schedule", "clipboard", "startup", "app-event" or "manual".
    pub trigger: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FlowEntry {
    pub pipeline: Pipeline,
    pub settings: FlowSettings,
}

fn key(id: &str) -> String {
    format!("{KEY_PREFIX}{id}")
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(crate) fn settings(runtime: &Arcade, id: &str) -> FlowSettings {
    runtime
        .storage()
        .setting(&key(id))
        .ok()
        .flatten()
        .filter(|text| !text.is_empty())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn store(runtime: &Arcade, id: &str, settings: &FlowSettings) -> Result<(), String> {
    let text = serde_json::to_string(settings).map_err(|e| e.to_string())?;
    runtime
        .storage()
        .set_setting(&key(id), &text)
        .map_err(|e| e.to_string())
}

/// Something changed: the scheduler re-reads the flows on its next tick.
static RELOAD: AtomicBool = AtomicBool::new(true);

pub(crate) fn changed() {
    RELOAD.store(true, Ordering::Relaxed);
}

/// Forgets a deleted pipeline's flow settings.
pub(crate) fn forget(runtime: &Arcade, id: &str) {
    let _ = runtime.storage().set_setting(&key(id), "");
    changed();
}

#[tauri::command(async)]
pub(crate) fn list_flows(runtime: tauri::State<'_, Arc<Arcade>>) -> Result<Vec<FlowEntry>, String> {
    Ok(runtime
        .list_pipelines()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|pipeline| FlowEntry {
            settings: settings(&runtime, &pipeline.id),
            pipeline,
        })
        .collect())
}

/// The folder a folder flow watches: a real path, since the flow outlives this run of Box.
#[tauri::command(async)]
pub(crate) fn choose_flow_folder(app: tauri::AppHandle) -> Result<Option<String>, String> {
    let Some(folder) = app.dialog().file().blocking_pick_folder() else {
        return Ok(None);
    };
    let path = folder.into_path().map_err(|error| error.to_string())?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

/// The file an "Add to a file" block writes to (made on its first run if it doesn't exist).
#[tauri::command(async)]
pub(crate) fn choose_flow_file(app: tauri::AppHandle) -> Result<Option<String>, String> {
    let Some(file) = app
        .dialog()
        .file()
        .set_file_name("flow-log.csv")
        .blocking_save_file()
    else {
        return Ok(None);
    };
    let path = file.into_path().map_err(|error| error.to_string())?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

/// Saves a flow's switch, trigger and layout. The run log stays as it is.
#[tauri::command(async)]
pub(crate) fn set_flow_settings(
    id: String,
    settings: FlowSettings,
    app: tauri::AppHandle,
    runtime: tauri::State<'_, Arc<Arcade>>,
) -> Result<FlowSettings, String> {
    if !runtime
        .list_pipelines()
        .map_err(|e| e.to_string())?
        .iter()
        .any(|pipeline| pipeline.id == id)
    {
        return Err(format!("There is no flow {id}"));
    }
    check_trigger(&settings.trigger)?;
    let mut saved = self::settings(&runtime, &id);
    // Switching a flow on is when its effects are approved: it may run with nobody watching.
    if settings.enabled && !saved.enabled {
        runtime
            .approve_pipeline_effects(&id)
            .map_err(|e| e.to_string())?;
    }
    saved.enabled = settings.enabled;
    saved.trigger = settings.trigger;
    saved.layout = settings.layout;
    store(&runtime, &id, &saved)?;
    changed();
    let _ = app.emit("arcade://flows-changed", ());
    Ok(saved)
}

fn check_trigger(trigger: &Trigger) -> Result<(), String> {
    match trigger {
        Trigger::Folder { path, .. } => {
            let path = Path::new(path);
            if !path.is_absolute() || !path.is_dir() {
                return Err("Choose a folder that exists for the flow to watch.".into());
            }
        }
        Trigger::Schedule { every } => match every {
            Every::Minutes { n } if *n == 0 || *n > 7 * 24 * 60 => {
                return Err("Every 1 to 10080 minutes.".into());
            }
            Every::Hours { n } if *n == 0 || *n > 7 * 24 => {
                return Err("Every 1 to 168 hours.".into());
            }
            Every::Day { at } | Every::Week { at, .. } if parse_time(at).is_none() => {
                return Err("Give the time as HH:MM, such as 21:00.".into());
            }
            Every::Week { day, .. } if *day > 6 => return Err("Choose a day of the week.".into()),
            _ => {}
        },
        Trigger::Manual
        | Trigger::Clipboard { .. }
        | Trigger::Startup
        | Trigger::AppEvent { .. } => {}
    }
    Ok(())
}

fn parse_time(at: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(at.trim(), "%H:%M").ok()
}

/// Whether a scheduled flow is due. `last` is its last start (seconds since 1970), `started` when the scheduler first
/// saw it on: an interval counts from the later of the two, a time of day fires once that day after the time passed.
pub(crate) fn due(
    every: &Every,
    last: Option<u64>,
    started: u64,
    now: chrono::DateTime<Local>,
) -> bool {
    let now_secs = now.timestamp().max(0) as u64;
    let since = last.unwrap_or(0).max(started);
    match every {
        Every::Minutes { n } => now_secs >= since + u64::from(*n) * 60,
        Every::Hours { n } => now_secs >= since + u64::from(*n) * 3600,
        Every::Day { at } | Every::Week { at, .. } => {
            let Some(time) = parse_time(at) else {
                return false;
            };
            if let Every::Week { day, .. } = every
                && now.weekday().num_days_from_monday() != u32::from(*day)
            {
                return false;
            }
            if now.time() < time {
                return false;
            }
            let fire = now
                .with_hour(time.hour())
                .and_then(|t| t.with_minute(time.minute()))
                .and_then(|t| t.with_second(0))
                .map_or(now_secs, |t| t.timestamp().max(0) as u64);
            // Not again today, and not a time that passed before the flow was switched on (no catch-up).
            since < fire && started <= fire
        }
    }
}

/// `*.pdf`, `invoice*`, `*report*`: `*` stands for any text, case is ignored. An empty pattern matches every name.
pub(crate) fn matches_pattern(name: &str, pattern: &str) -> bool {
    let pattern = pattern.trim().to_lowercase();
    if pattern.is_empty() || pattern == "*" {
        return true;
    }
    let name = name.to_lowercase();
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut rest = name.as_str();
    for (index, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if index == 0 {
            let Some(after) = rest.strip_prefix(part) else {
                return false;
            };
            rest = after;
        } else if index == parts.len() - 1 {
            return rest.ends_with(part);
        } else if let Some(at) = rest.find(part) {
            rest = &rest[at + part.len()..];
        } else {
            return false;
        }
    }
    parts.last().is_some_and(|last| last.is_empty()) || rest.is_empty()
}

/// Partial downloads and editor temporaries: not finished files.
fn unfinished(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.starts_with('.')
        || lower.starts_with("~$")
        || [
            ".part",
            ".crdownload",
            ".download",
            ".tmp",
            ".partial",
            ".opdownload",
        ]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
}

/// Starts of each flow in the last minute, for the loop guard.
static RECENT_STARTS: Mutex<Option<HashMap<String, VecDeque<Instant>>>> = Mutex::new(None);
/// Files Box wrote, so a flow's own results never start a flow.
static OWN_OUTPUTS: Mutex<Vec<(PathBuf, Instant)>> = Mutex::new(Vec::new());
/// One run of a flow at a time.
static RUNNING: Mutex<Option<HashMap<String, Arc<Mutex<()>>>>> = Mutex::new(None);

fn own_output(path: &Path) -> bool {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut outputs = OWN_OUTPUTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    outputs.retain(|(_, at)| at.elapsed() < OWN_OUTPUT_MEMORY);
    outputs.iter().any(|(output, _)| *output == path)
}

/// Counts a start; false when the flow started too often and was switched off.
fn allow_start(app: &tauri::AppHandle, runtime: &Arcade, id: &str) -> bool {
    let too_many = {
        let mut guard = RECENT_STARTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let starts = guard
            .get_or_insert_with(HashMap::new)
            .entry(id.to_owned())
            .or_default();
        starts.retain(|at| at.elapsed() < Duration::from_secs(60));
        starts.push_back(Instant::now());
        starts.len() > MAX_RUNS_PER_MINUTE
    };
    if too_many {
        let mut saved = settings(runtime, id);
        saved.enabled = false;
        log_run(
            &mut saved,
            false,
            format!(
                "Switched off: it started more than {MAX_RUNS_PER_MINUTE} times in a minute. Does it save into the folder it watches?"
            ),
            "guard",
        );
        let _ = store(runtime, id, &saved);
        changed();
        let _ = app.emit("arcade://flows-changed", ());
    }
    !too_many
}

fn log_run(saved: &mut FlowSettings, ok: bool, message: String, trigger: &str) {
    saved.runs.insert(
        0,
        FlowRun {
            at: now_secs(),
            ok,
            message,
            trigger: trigger.into(),
        },
    );
    saved.runs.truncate(RUN_LOG);
}

/// Runs a flow on its own thread and logs the result.
pub(crate) fn start_run(
    app: &tauri::AppHandle,
    id: String,
    inputs: Vec<ToolValue>,
    trigger: &'static str,
) {
    let app = app.clone();
    std::thread::spawn(move || {
        let runtime = app.state::<Arc<Arcade>>().inner().clone();
        if !allow_start(&app, &runtime, &id) {
            return;
        }
        let lock = RUNNING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .entry(id.clone())
            .or_default()
            .clone();
        let _one_at_a_time = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let result = runtime.run_saved_pipeline(&id, inputs, &AtomicBool::new(false));
        let (ok, message) = match &result {
            Ok(outputs) => {
                let mut written = 0;
                let mut own = OWN_OUTPUTS
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                for value in outputs.values().flatten() {
                    if let Ok(path) = runtime.grants().resolve(&value.value) {
                        own.push((path, Instant::now()));
                        written += 1;
                    }
                }
                (
                    true,
                    match written {
                        0 => "Done".to_owned(),
                        1 => "Done: 1 file".to_owned(),
                        n => format!("Done: {n} files"),
                    },
                )
            }
            Err(error) => (false, error.to_string()),
        };
        let mut saved = settings(&runtime, &id);
        log_run(&mut saved, ok, message, trigger);
        let _ = store(&runtime, &id, &saved);
        let _ = app.emit("arcade://flows-changed", ());
    });
}

/// New files waiting to stop growing: the flow they start, their last size and since when it held.
type Pending = HashMap<PathBuf, (String, u64, Instant)>;

struct Watch {
    path: PathBuf,
    _watcher: notify::RecommendedWatcher,
}

/// A flow's Notify and Open blocks.
pub(crate) fn act(
    app: &tauri::AppHandle,
    action: arcade_core::pipeline::FlowAction,
) -> Result<(), String> {
    use arcade_core::pipeline::FlowAction;
    use tauri_plugin_notification::NotificationExt;
    match action {
        FlowAction::Notify { title, message } => app
            .notification()
            .builder()
            .title(title)
            .body(message)
            .show()
            .map_err(|e| e.to_string()),
        FlowAction::Open { target } => {
            if target.starts_with("https://") || target.starts_with("http://") {
                app.opener().open_url(target, None::<&str>)
            } else if Path::new(&target).exists() {
                app.opener().open_path(target, None::<&str>)
            } else {
                return Err("Open takes a file or a web link.".into());
            }
            .map_err(|e| e.to_string())
        }
    }
}

/// Starts the scheduler. Call once, after the runtime is managed.
pub(crate) fn start(app: tauri::AppHandle) {
    std::thread::Builder::new()
        .name("arcade-flows".into())
        .spawn(move || scheduler(app))
        .ok();
}

fn scheduler(app: tauri::AppHandle) {
    let runtime = app.state::<Arc<Arcade>>().inner().clone();
    let pending: Arc<Mutex<Pending>> = Arc::default();
    let mut watches: HashMap<String, Watch> = HashMap::new();
    let mut flows: Vec<(String, FlowSettings)> = Vec::new();
    let mut first_seen: HashMap<String, u64> = HashMap::new();
    let mut clipboard_seen: Option<String> = None;
    let mut started_once: HashSet<String> = HashSet::new();
    // Last scheduled start of each flow, seeded from its run log.
    let mut last_scheduled: HashMap<String, u64> = HashMap::new();
    // Files that already started a flow, with the size and time they had then: touching a file is not a new file.
    let mut fired: HashMap<PathBuf, (u64, Option<SystemTime>)> = HashMap::new();
    let boot = Instant::now();
    let mut tick: u64 = 0;
    loop {
        std::thread::sleep(Duration::from_millis(500));
        tick += 1;
        if RELOAD.swap(false, Ordering::Relaxed) {
            flows = runtime
                .list_pipelines()
                .unwrap_or_default()
                .into_iter()
                .map(|pipeline| (pipeline.id.clone(), settings(&runtime, &pipeline.id)))
                .filter(|(_, settings)| settings.enabled)
                .collect();
            crate::flow_events::follow(&app, &flows);
            let on: HashSet<&str> = flows.iter().map(|(id, _)| id.as_str()).collect();
            first_seen.retain(|id, _| on.contains(id.as_str()));
            for (id, _) in &flows {
                first_seen.entry(id.clone()).or_insert_with(now_secs);
            }
            // Folder watchers follow the flows that are on.
            let wanted: HashMap<&str, PathBuf> = flows
                .iter()
                .filter_map(|(id, settings)| match &settings.trigger {
                    Trigger::Folder { path, .. } => Some((id.as_str(), PathBuf::from(path))),
                    _ => None,
                })
                .collect();
            watches.retain(|id, watch| wanted.get(id.as_str()) == Some(&watch.path));
            for (id, path) in wanted {
                if watches.contains_key(id) {
                    continue;
                }
                let flow = id.to_owned();
                let pending = pending.clone();
                let watcher =
                    notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                        let Ok(event) = event else { return };
                        use notify::event::{EventKind, ModifyKind};
                        if !matches!(
                            event.kind,
                            EventKind::Create(_)
                                | EventKind::Modify(
                                    ModifyKind::Data(_) | ModifyKind::Name(_) | ModifyKind::Any
                                )
                        ) {
                            return;
                        }
                        let mut pending = pending
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        for path in event.paths {
                            pending.insert(path, (flow.clone(), u64::MAX, Instant::now()));
                        }
                    });
                match watcher {
                    Ok(mut watcher) => {
                        use notify::Watcher;
                        if let Err(error) =
                            watcher.watch(&path, notify::RecursiveMode::NonRecursive)
                        {
                            eprintln!("Arcade flows: cannot watch {}: {error}", path.display());
                            continue;
                        }
                        watches.insert(
                            id.to_owned(),
                            Watch {
                                path,
                                _watcher: watcher,
                            },
                        );
                    }
                    Err(error) => eprintln!("Arcade flows: no folder watcher: {error}"),
                }
            }
        }
        // New files that stopped growing.
        let ready: Vec<(PathBuf, String)> = {
            let mut pending = pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut ready = Vec::new();
            pending.retain(|path, (flow, size, since)| {
                let Ok(meta) = std::fs::metadata(path) else {
                    return false; // gone (a temporary renamed away)
                };
                if !meta.is_file() {
                    return false;
                }
                if meta.len() != *size {
                    *size = meta.len();
                    *since = Instant::now();
                    return true;
                }
                if since.elapsed() < SETTLE {
                    return true;
                }
                ready.push((path.clone(), flow.clone()));
                false
            });
            ready
        };
        for (path, id) in ready {
            let Some((_, flow)) = flows.iter().find(|(flow, _)| *flow == id) else {
                continue;
            };
            let Trigger::Folder { pattern, .. } = &flow.trigger else {
                continue;
            };
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if unfinished(&name) || !matches_pattern(&name, pattern) || own_output(&path) {
                continue;
            }
            let stamp = std::fs::metadata(&path)
                .map_or((0, None), |meta| (meta.len(), meta.modified().ok()));
            if fired.get(&path) == Some(&stamp) {
                continue;
            }
            if fired.len() > 10_000 {
                fired.clear();
            }
            fired.insert(path.clone(), stamp);
            match runtime.grants().grant(&path) {
                Ok(file) => start_run(&app, id, vec![file.as_tool_value()], "folder"),
                Err(error) => eprintln!("Arcade flows: cannot open {}: {error}", path.display()),
            }
        }
        // Schedules, every 10 seconds.
        if tick.is_multiple_of(20) {
            let now = Local::now();
            for (id, flow) in &flows {
                let Trigger::Schedule { every } = &flow.trigger else {
                    continue;
                };
                let last = *last_scheduled.entry(id.clone()).or_insert_with(|| {
                    settings(&runtime, id)
                        .runs
                        .iter()
                        .filter(|run| run.trigger == "schedule")
                        .map(|run| run.at)
                        .max()
                        .unwrap_or(0)
                });
                if due(
                    every,
                    Some(last),
                    first_seen.get(id).copied().unwrap_or(0),
                    now,
                ) {
                    // Counted from the start, so a slow run is not started twice.
                    last_scheduled.insert(id.clone(), now_secs());
                    start_run(&app, id.clone(), vec![], "schedule");
                }
            }
        }
        // The clipboard, every second, only while a clipboard flow is on.
        let watch_clipboard = flows
            .iter()
            .any(|(_, flow)| matches!(flow.trigger, Trigger::Clipboard { .. }));
        if !watch_clipboard {
            clipboard_seen = None;
        } else if tick.is_multiple_of(2)
            && let Ok(text) = app.clipboard().read_text()
            && text.len() <= 1024 * 1024
            && clipboard_seen.as_deref() != Some(text.as_str())
        {
            // The text already there when the flow was switched on doesn't start it.
            let first = clipboard_seen.replace(text.clone()).is_none();
            if !first && !text.trim().is_empty() {
                let lower = text.to_lowercase();
                for (id, flow) in &flows {
                    if let Trigger::Clipboard { contains } = &flow.trigger
                        && (contains.is_empty() || lower.contains(&contains.to_lowercase()))
                    {
                        start_run(
                            &app,
                            id.clone(),
                            vec![ToolValue::text(&text, "text/plain")],
                            "clipboard",
                        );
                    }
                }
            }
        }
        // Startup flows, once, 5 seconds after Box starts.
        if boot.elapsed() > Duration::from_secs(5) {
            for (id, flow) in &flows {
                if flow.trigger == Trigger::Startup && started_once.insert(id.clone()) {
                    start_run(&app, id.clone(), vec![], "startup");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn patterns_match_like_a_file_manager() {
        assert!(matches_pattern("Report.PDF", "*.pdf"));
        assert!(matches_pattern("invoice-12.png", "invoice*"));
        assert!(matches_pattern("my report final.docx", "*report*"));
        assert!(matches_pattern("anything", ""));
        assert!(!matches_pattern("photo.jpg", "*.pdf"));
        assert!(!matches_pattern("pdf.txt", "*.pdf"));
        assert!(unfinished("video.mp4.crdownload"));
        assert!(unfinished(".hidden"));
        assert!(!unfinished("video.mp4"));
    }

    #[test]
    fn schedules_count_from_switch_on_and_fire_once_a_day() {
        let at = |h, m| {
            Local
                .with_ymd_and_hms(2026, 12, 2, h, m, 0)
                .single()
                .unwrap()
        };
        let on = at(8, 0).timestamp() as u64;
        let every = Every::Minutes { n: 30 };
        assert!(!due(&every, None, on, at(8, 20)));
        assert!(due(&every, None, on, at(8, 30)));
        assert!(!due(
            &every,
            Some(at(8, 30).timestamp() as u64),
            on,
            at(8, 45)
        ));
        let daily = Every::Day { at: "21:00".into() };
        assert!(!due(&daily, None, on, at(20, 59)));
        assert!(due(&daily, None, on, at(21, 0)));
        assert!(!due(
            &daily,
            Some(at(21, 0).timestamp() as u64),
            on,
            at(22, 0)
        ));
        // Switched on after today's time: no catch-up.
        assert!(!due(&daily, None, at(21, 30).timestamp() as u64, at(22, 0)));
        // 2026-12-02 is a Wednesday (2).
        assert!(due(
            &Every::Week {
                day: 2,
                at: "09:00".into()
            },
            None,
            on,
            at(9, 0)
        ));
        assert!(!due(
            &Every::Week {
                day: 3,
                at: "09:00".into()
            },
            None,
            on,
            at(9, 0)
        ));
    }
}
