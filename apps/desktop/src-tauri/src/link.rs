//! Arcade Link: Box's presence among the other Arcade apps.
//!
//! The resident desktop process writes Box's manifest and listens on its
//! endpoint from a background thread after setup, so startup never waits.
//! Tool requests run through the same job manager as the Island (they show
//! up in Background jobs); `box.open` opens the Island pre-filled.
//! With "Connect with other Arcade apps" off, the manifest has no actions
//! and nothing listens.

use std::collections::{HashMap, VecDeque};
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicU8, Ordering},
};

use crate::portable_settings;
use arcade_contract::ToolResult;
use arcade_core::Arcade;
use arcade_core::jobs::{JobManager, JobSnapshot, JobStatus};
use arcade_core::link::{self as core_link, LinkSettings, Prepared, ProviderCache, consumer};
use arcade_link::manifest::{Docs, ManifestAdditions, ManifestDocument, MenuItem, MenuKind};
use arcade_link::server::{Handler, InvokeContext, Job, Reply};
use arcade_link::{Action, Content, InvokeRequest, InvokeResult, LinkError, Locations, Presence};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

/// The shortcut Box uses now, for clash warnings in other apps.
pub fn effective_shortcut(runtime: &Arcade) -> String {
    let saved = runtime
        .storage()
        .setting("global_shortcut")
        .ok()
        .flatten()
        .unwrap_or_else(|| crate::shortcut_syntax::DEFAULT.into());
    crate::shortcut_syntax::saved_trigger(&saved)
        .unwrap_or_else(|_| crate::shortcut_syntax::DEFAULT.into())
}

/// Box's data folder (`arcade/box`, see `arcade_core::dirs`).
pub fn data_dir() -> Option<std::path::PathBuf> {
    arcade_core::dirs::data_dir()
}

pub const OPEN_PIPELINES_MENU_ID: &str = "open-pipelines";

fn menu_items() -> Vec<MenuItem> {
    vec![MenuItem {
        id: OPEN_PIPELINES_MENU_ID.into(),
        title: "Open flows".into(),
        kind: MenuKind::Action,
        checked: None,
        enabled: true,
        effects: vec!["opens-ui".into()],
    }]
}

fn install_method() -> arcade_link::receipt::InstallMethod {
    let Ok(environment) = arcade_link::install::Environment::discover() else {
        return arcade_link::receipt::InstallMethod::Manual;
    };
    let Ok(runtime) = arcade_link::install::Runtime::discover() else {
        return arcade_link::receipt::InstallMethod::Manual;
    };
    if runtime.dev_build || arcade_link::install::is_dev_build(&runtime.running_from()) {
        return arcade_link::receipt::InstallMethod::Dev;
    }
    environment
        .receipts()
        .read("arcade.box")
        .ok()
        .flatten()
        .map(|receipt| receipt.method)
        .unwrap_or(arcade_link::receipt::InstallMethod::Manual)
}

fn build_document(runtime: &Arcade) -> ManifestDocument {
    let mut manifest = core_link::manifest(
        &LinkSettings::load(runtime),
        &arcade_link::manifest::current_executable(),
        env!("CARGO_PKG_VERSION"),
        Some(&effective_shortcut(runtime)),
        &runtime.list_tools(),
        core_link::load_provider_cache(runtime).as_ref(),
    );
    if manifest.settings.link_enabled {
        manifest.actions.extend(core_link::pipeline_actions(
            runtime,
            core_link::load_provider_cache(runtime).as_ref(),
        ));
    }
    let search = core_link::search_provider(&LinkSettings::load(runtime));
    ManifestDocument {
        manifest,
        additions: ManifestAdditions {
            menu: menu_items(),
            events: core_link::events(),
            search,
            logs: None,
            docs: Some(Docs {
                version: env!("CARGO_PKG_VERSION").into(),
            }),
            install: Some(install_method()),
            ..Default::default()
        },
    }
}

/// `--arcade-manifest`: the manifest from the saved settings. Doesn't create
/// Box's database if it doesn't exist yet.
pub fn print_manifest() {
    let db = data_dir().map(|d| d.join("arcade.sqlite3"));
    let document = match db
        .filter(|p| p.is_file())
        .and_then(|p| Arcade::open(&p).ok())
    {
        Some(runtime) => build_document(&runtime),
        None => ManifestDocument {
            manifest: core_link::manifest(
                &LinkSettings::default(),
                &arcade_link::manifest::current_executable(),
                env!("CARGO_PKG_VERSION"),
                Some(crate::shortcut_syntax::DEFAULT),
                &[],
                None,
            ),
            additions: ManifestAdditions {
                menu: menu_items(),
                events: core_link::events(),
                docs: Some(Docs {
                    version: env!("CARGO_PKG_VERSION").into(),
                }),
                install: Some(install_method()),
                ..Default::default()
            },
        },
    };
    println!("{}", document.to_json());
}

/// `--arcade-invoke`: one request on stdin, no UI, tray, shortcut or listener.
pub fn serve_oneshot() -> i32 {
    let dir = match arcade_core::dirs::prepare() {
        Ok((dir, migration)) => {
            for line in arcade_core::dirs::describe(&migration) {
                eprintln!("{line}");
            }
            dir
        }
        Err(error) => {
            eprintln!("Arcade Box: {error}");
            return 1;
        }
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return 1;
    }
    match Arcade::open(&dir.join("arcade.sqlite3")) {
        Ok(runtime) => arcade_link::oneshot::serve(&core_link::OneshotHandler {
            runtime: Arc::new(runtime),
        }),
        Err(error) => {
            eprintln!("Arcade Box: {error}");
            1
        }
    }
}

/// The Island, opened from another app with its input attached.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LinkOpen {
    source: String,
    tool: Option<String>,
    files: Vec<arcade_core::grants::SelectedFile>,
    text: Option<String>,
    options: serde_json::Map<String, serde_json::Value>,
}

struct LinkJob {
    job: Job,
    prepared: Prepared,
}

/// Link requests in flight, by Box job ID. Updates that arrive before a job
/// is registered (a very fast tool) wait in `early`.
#[derive(Default)]
struct Jobs {
    running: HashMap<String, LinkJob>,
    early: VecDeque<JobSnapshot>,
}

fn jobs() -> &'static Mutex<Jobs> {
    static JOBS: OnceLock<Mutex<Jobs>> = OnceLock::new();
    JOBS.get_or_init(Default::default)
}

fn terminal(status: JobStatus) -> bool {
    matches!(
        status,
        JobStatus::Succeeded | JobStatus::Failed | JobStatus::Cancelled | JobStatus::Interrupted
    )
}

fn finish(app: &AppHandle, link_job: LinkJob, snapshot: &JobSnapshot) {
    let runtime = app.state::<Arc<Arcade>>().inner().clone();
    link_job.prepared.release(&runtime);
    let outcome: Result<InvokeResult, LinkError> = match snapshot.status {
        JobStatus::Succeeded => match &snapshot.result {
            Some(result) => core_link::result_to_link(&runtime, result),
            None => Err(LinkError::internal("the job finished without a result")),
        },
        JobStatus::Cancelled => Err(LinkError::cancelled()),
        _ => {
            let message = snapshot
                .result
                .as_ref()
                .and_then(|r| r.message.clone())
                .or_else(|| snapshot.message.clone())
                .unwrap_or_else(|| "the job failed".into());
            Err(LinkError::internal(message.clone()).with_reason(message))
        }
    };
    link_job.job.finish(outcome);
}

/// Called for every job update (from the job manager's update handler).
pub fn job_update(app: &AppHandle, snapshot: &JobSnapshot) {
    let done = {
        let mut state = jobs().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(link_job) = state.running.get(&snapshot.id) {
            if terminal(snapshot.status) {
                state.running.remove(&snapshot.id)
            } else {
                link_job.job.progress(
                    snapshot.progress.map(|p| p as f32),
                    snapshot.message.as_deref().unwrap_or("Working"),
                );
                None
            }
        } else {
            if terminal(snapshot.status) {
                state.early.push_back(snapshot.clone());
                while state.early.len() > 32 {
                    state.early.pop_front();
                }
            }
            None
        }
    };
    if let Some(link_job) = done {
        finish(app, link_job, snapshot);
        crate::memory::trim_if_hidden(app);
    }
}

struct BoxHandler {
    app: AppHandle,
}

impl BoxHandler {
    fn runtime(&self) -> Arc<Arcade> {
        self.app.state::<Arc<Arcade>>().inner().clone()
    }

    fn open(&self, request: InvokeRequest, peer: &str) -> Result<Reply, LinkError> {
        let runtime = self.runtime();
        let mut open = LinkOpen {
            source: peer.to_string(),
            tool: request
                .options
                .get("tool")
                .and_then(serde_json::Value::as_str)
                .map(String::from),
            files: Vec::new(),
            text: None,
            options: request
                .options
                .get("options")
                .and_then(serde_json::Value::as_object)
                .cloned()
                .unwrap_or_default(),
        };
        for input in &request.inputs {
            match arcade_link::content::family(&input.kind) {
                // The user picked these in another app: the same as choosing
                // them in Box's file dialog.
                "file" => {
                    for path in input.all_paths() {
                        let selected = runtime
                            .grants()
                            .grant(std::path::Path::new(path))
                            .map_err(|e| LinkError::unsupported(format!("{path}: {e}")))?;
                        open.files.push(selected);
                    }
                }
                "folder" => {}
                _ => {
                    open.text = arcade_link::handoff::read_text(input)
                        .ok()
                        .or_else(|| input.data.as_ref().map(|d| d.to_string()))
                }
            }
        }
        let open =
            serde_json::to_value(open).map_err(|error| LinkError::internal(error.to_string()))?;
        crate::open_link_request(&self.app, open);
        Ok(Reply::Done(InvokeResult::message("Opened in Arcade Box")))
    }
}

impl Handler for BoxHandler {
    fn methods(&self) -> Vec<String> {
        [
            arcade_link::wire::method::APP_SETTINGS,
            arcade_link::wire::method::APP_RESTART,
            arcade_link::wire::method::APP_MENU,
            arcade_link::wire::method::APP_MENU_INVOKE,
            arcade_link::wire::method::APP_SHORTCUTS_SET,
            arcade_link::wire::method::APP_SETTINGS_EXPORT,
            arcade_link::wire::method::APP_SETTINGS_IMPORT,
            arcade_link::wire::method::SEARCH_QUERY,
            arcade_link::wire::method::SEARCH_RUN,
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    }

    fn settings(&self) -> Result<(), LinkError> {
        crate::open_settings(&self.app);
        Ok(())
    }

    fn restart_ready(&self, mode: &str) -> Result<(), LinkError> {
        if mode != "force"
            && self
                .app
                .state::<JobManager>()
                .list()
                .iter()
                .any(|job| !terminal(job.status))
        {
            return Err(LinkError::busy());
        }
        Ok(())
    }

    fn restart(&self, _mode: &str) -> Result<(), LinkError> {
        crate::restart(&self.app);
        Ok(())
    }

    fn menu(&self) -> Result<Vec<MenuItem>, LinkError> {
        Ok(menu_items())
    }

    fn menu_invoke(&self, id: &str) -> Result<(), LinkError> {
        if id != OPEN_PIPELINES_MENU_ID {
            return Err(LinkError::denied("unknown menu item"));
        }
        crate::open_pipelines(&self.app);
        Ok(())
    }

    fn shortcuts_set(
        &self,
        id: &str,
        accelerator: &str,
    ) -> Result<arcade_link::app::ShortcutSetResult, LinkError> {
        if id != "island" {
            return Err(LinkError::denied("unknown shortcut id"));
        }
        // Link 1.4: an empty accelerator clears the binding ("Take it from Box").
        let shortcut = crate::shortcut_syntax::saved_trigger(accelerator)
            .map_err(|error| LinkError::denied(&error))?;
        let _change = HUB_SETTINGS_CHANGE
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let runtime = self.runtime();
        let old = effective_shortcut(&runtime);
        let result = crate::set_shortcut_from_link(&self.app, shortcut.clone())?;
        runtime
            .storage()
            .set_setting("global_shortcut", &shortcut)
            .map_err(|error| LinkError::unavailable(error.to_string()))?;
        if let Err(error) = publish_document(&runtime) {
            let _ = runtime.storage().set_setting("global_shortcut", &old);
            let _ = crate::set_shortcut_from_link(&self.app, old);
            let _ = publish_document(&runtime);
            return Err(error);
        }
        Ok(result)
    }

    fn settings_export(&self) -> Result<Vec<Content>, LinkError> {
        portable_settings::export_file(&self.runtime(), &Locations::discover())
    }

    fn settings_import(
        &self,
        inputs: &[Content],
    ) -> Result<arcade_link::app::ImportResult, LinkError> {
        let runtime = self.runtime();
        let next = portable_settings::read_import(inputs, &runtime)?;
        let _change = HUB_SETTINGS_CHANGE
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let old = portable_settings::PortableSettings::export(&runtime)?;
        let data_dir = data_dir()
            .ok_or_else(|| LinkError::unavailable("application data directory is unavailable"))?;
        let backup = portable_settings::write_backup(&old, &data_dir)?;
        crate::set_shortcut_from_link(&self.app, next.preferences.global_shortcut.clone())?;
        let (pipelines, settings) = next.storage_rows()?;
        if let Err(error) =
            runtime
                .storage()
                .replace_portable_settings(&next.favorites, &pipelines, &settings)
        {
            let _ =
                crate::set_shortcut_from_link(&self.app, old.preferences.global_shortcut.clone());
            return Err(LinkError::unavailable(error.to_string()));
        }
        if let Err(error) = runtime
            .refresh_pipeline_catalog()
            .map_err(|e| LinkError::unavailable(e.to_string()))
            .and_then(|_| publish_document(&runtime))
        {
            if let Ok((old_pipelines, old_settings)) = old.storage_rows() {
                let _ = runtime.storage().replace_portable_settings(
                    &old.favorites,
                    &old_pipelines,
                    &old_settings,
                );
            }
            let _ = runtime.refresh_pipeline_catalog();
            let _ =
                crate::set_shortcut_from_link(&self.app, old.preferences.global_shortcut.clone());
            let _ = publish_document(&runtime);
            return Err(LinkError::unavailable(format!(
                "couldn't publish imported settings; backup saved at {}: {error}",
                backup.display()
            )));
        }
        let _ = self.app.emit("arcade://settings-imported", ());
        Ok(arcade_link::app::ImportResult {
            imported: true,
            restart_required: false,
        })
    }

    fn describe(&self) -> Vec<Action> {
        build_document(&self.runtime()).manifest.actions
    }

    /// Link 1.4: Box's tools as rows in Arcade Find (the Island's own ranking, aliases first).
    fn search_query(
        &self,
        query: &arcade_link::search::SearchQuery,
    ) -> Result<Vec<arcade_link::search::SearchItem>, LinkError> {
        let params =
            serde_json::to_value(query).map_err(|error| LinkError::internal(error.to_string()))?;
        let answer = arcade_core::search_provider::query(&self.runtime(), &params);
        Ok(answer["items"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| serde_json::from_value(item.clone()).ok())
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Link 1.4: a pick in Find. The tool is looked up again; both actions open it in the Island, where a tool
    /// that needs nothing runs at once (the "run" action is offered only for those).
    fn search_run(
        &self,
        request: &arcade_link::search::SearchRunRequest,
    ) -> Result<arcade_link::search::SearchRunReply, LinkError> {
        let params = serde_json::json!({
            "item": request.item,
            "action": request.action,
            "context": {"source": request.context.source, "interactive": request.context.interactive},
        });
        let runtime = self.runtime();
        let tool_id = match arcade_core::search_provider::plan_run(&runtime, &params)? {
            arcade_core::search_provider::RunPlan::Open { tool_id } => tool_id,
            arcade_core::search_provider::RunPlan::Run(run) => run.tool_id,
        };
        let open = LinkOpen {
            source: request.context.source.clone(),
            tool: Some(tool_id),
            files: Vec::new(),
            text: None,
            options: Default::default(),
        };
        let open =
            serde_json::to_value(open).map_err(|error| LinkError::internal(error.to_string()))?;
        crate::open_link_request(&self.app, open);
        Ok(arcade_link::search::SearchRunReply::Done)
    }

    fn invoke(&self, request: InvokeRequest, ctx: &InvokeContext) -> Result<Reply, LinkError> {
        let request = core_link::pipeline_request(request);
        if request.action == "box.open" {
            return self.open(request, &ctx.peer().id);
        }
        // Answered at once, without a job: the browser shows it as a menu title.
        if request.action == core_link::ANSWER_ACTION {
            return core_link::answer(&request).map(Reply::Done);
        }
        let runtime = self.runtime();
        if request.action == "box.pipelines" {
            return core_link::pipelines_result(&runtime).map(Reply::Done);
        }
        let tools = runtime.list_tools();
        let cache = core_link::load_provider_cache(&runtime);
        let (tool, options) = if request.action == "box.pipeline.run" {
            (
                core_link::resolve_pipeline(&runtime, &tools, &request, cache.as_ref())?,
                Default::default(),
            )
        } else {
            core_link::resolve_action(&tools, &request)?
        };
        if let Some(action) = core_link::actions(std::slice::from_ref(tool), cache.as_ref())
            .into_iter()
            .find(|a| !a.available)
        {
            return Err(LinkError::unavailable(action.reason.unwrap_or_default()));
        }
        let prepared = core_link::prepare(&runtime, tool, options, &request.inputs)?;
        let manager = self.app.state::<JobManager>();
        let snapshot = match manager.submit(prepared.request.clone()) {
            Ok(s) => s,
            Err(e) => {
                prepared.release(&runtime);
                return Err(match e {
                    arcade_core::jobs::JobError::QueueFull => LinkError::busy(),
                    other => LinkError::internal(other.to_string()),
                });
            }
        };
        let job = ctx.start_job();
        job.progress(None, &format!("Running {}", tool.name));
        let ticket = job.ticket();
        let app = self.app.clone();
        let box_id = snapshot.id.clone();
        job.on_cancel(move || {
            // Runs on the Link connection thread. JobManager::cancel releases
            // its state lock before re-entering Box's job_update callback.
            let _ = app.state::<JobManager>().cancel(&box_id);
        });
        let early = {
            let mut state = jobs().lock().unwrap_or_else(|e| e.into_inner());
            let early = state
                .early
                .iter()
                .position(|s| s.id == snapshot.id)
                .and_then(|i| state.early.remove(i));
            if early.is_none() {
                state
                    .running
                    .insert(snapshot.id.clone(), LinkJob { job, prepared });
                return Ok(Reply::Job(ticket));
            }
            (early, LinkJob { job, prepared })
        };
        if let (Some(snapshot), link_job) = early {
            finish(&self.app, link_job, &snapshot);
        }
        Ok(Reply::Job(ticket))
    }

    fn status(&self) -> serde_json::Value {
        let mode = if std::env::args().any(|arg| arg == "--background") {
            "background"
        } else {
            "foreground"
        };
        serde_json::json!({ "mode": mode, "jobs": self.app.state::<JobManager>().list().iter().filter(|j| !terminal(j.status)).count(), "tray": tray_state(), "firstFrameMs": crate::island::first_frame_json() })
    }

    fn activate(&self) -> Result<(), LinkError> {
        crate::open_island(&self.app);
        Ok(())
    }

    fn quit(&self) -> Result<(), LinkError> {
        self.app.exit(0);
        Ok(())
    }
}

static PRESENCE: OnceLock<Mutex<Option<Arc<Presence>>>> = OnceLock::new();
static HUB_SETTINGS_CHANGE: Mutex<()> = Mutex::new(());
static TRAY_STATE: AtomicU8 = AtomicU8::new(0);

pub fn set_tray_state(state: arcade_link::trayhost::TrayState) {
    TRAY_STATE.store(
        match state {
            arcade_link::trayhost::TrayState::None => 0,
            arcade_link::trayhost::TrayState::Own => 1,
            arcade_link::trayhost::TrayState::Hosted => 2,
        },
        Ordering::Release,
    );
}

pub(crate) fn settings_change_lock() -> std::sync::MutexGuard<'static, ()> {
    HUB_SETTINGS_CHANGE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

fn tray_state() -> &'static str {
    match TRAY_STATE.load(Ordering::Acquire) {
        1 => "own",
        2 => "hosted",
        _ => "none",
    }
}

/// Link 1.4 `shortcut.used`: Box's own global shortcut fired (Tools' tour waits for it). Nothing happens while
/// Link is off or no one subscribed.
pub fn publish_shortcut_used() {
    if let Some(presence) = slot().lock().unwrap_or_else(|e| e.into_inner()).clone() {
        presence.publish_event(
            arcade_link::manifest::events::SHORTCUT_USED,
            serde_json::json!({ "text": "island" }),
        );
    }
}

fn slot() -> &'static Mutex<Option<Arc<Presence>>> {
    PRESENCE.get_or_init(|| Mutex::new(None))
}

/// Publish and verify the current schema-1 document. Link's Presence update
/// intentionally returns (), so callers that persist shortcut settings must
/// compare the written manifest before reporting success.
fn publish_document(runtime: &Arcade) -> Result<(), LinkError> {
    let document = build_document(runtime);
    let locations = Locations::discover();
    if let Some(presence) = slot().lock().unwrap_or_else(|e| e.into_inner()).clone() {
        presence.update_document(document.clone());
    } else {
        arcade_link::manifest::write_document(&locations, &document)
            .map_err(|error| LinkError::unavailable(error.to_string()))?;
    }
    let text = std::fs::read_to_string(locations.manifest("arcade.box"))
        .map_err(|error| LinkError::unavailable(error.to_string()))?;
    let mut written = ManifestDocument::from_json(&text).map_err(LinkError::unavailable)?;
    written.manifest.written_at = document.manifest.written_at.clone();
    if written != document {
        return Err(LinkError::unavailable(
            "couldn't publish settings in the manifest",
        ));
    }
    Ok(())
}

pub(crate) fn publish_settings(runtime: &Arc<Arcade>) -> Result<(), LinkError> {
    publish_document(runtime)
}

/// Re-checks providers and rewrites the manifest if availability changed.
/// `full` re-checks every provider; otherwise only those last seen missing.
fn reprobe(runtime: &Arcade, full: bool) {
    let mut cache: ProviderCache = match core_link::load_provider_cache(runtime) {
        Some(previous) if !full => core_link::probe_missing_providers(&previous),
        _ => core_link::probe_providers(),
    };
    cache.extend(core_link::peer_provider_cache(runtime));
    if core_link::save_provider_cache(runtime, &cache)
        && slot().lock().unwrap_or_else(|e| e.into_inner()).is_some()
    {
        let _ = publish_document(runtime);
    }
}

/// Starts Box's presence on a background thread, then re-checks providers
/// (they may have been installed since the last run).
pub fn start(app: &AppHandle) {
    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("box-link".into())
        .spawn(move || {
            let Some(runtime) = app.try_state::<Arc<Arcade>>().map(|r| r.inner().clone()) else {
                return;
            };
            let p = Presence::start_document(
                Locations::discover(),
                build_document(&runtime),
                Arc::new(BoxHandler { app: app.clone() }),
            );
            if let Some(e) = p.last_error() {
                eprintln!("Arcade Link: {e}");
            }
            *slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(p));
            let watched_app = app.clone();
            let watched_runtime = runtime.clone();
            consumer::registry(&runtime).watch(move |_| {
                let _ = watched_runtime.refresh_pipeline_catalog();
                core_link::refresh_peer_providers(&watched_runtime);
                if slot().lock().unwrap_or_else(|e| e.into_inner()).is_some() {
                    let _ = publish_document(&watched_runtime);
                }
                let _ = watched_app.emit("arcade://link-changed", ());
            });
            let _ = runtime.refresh_pipeline_catalog();
            let _ = publish_document(&runtime);
            let _ = app.emit("arcade://link-changed", ());
            reprobe(&runtime, false);
        });
}

/// Rewrites the manifest after a change (shortcut, Link settings).
pub fn refresh(app: &AppHandle) {
    let Some(runtime) = app.try_state::<Arc<Arcade>>().map(|r| r.inner().clone()) else {
        return;
    };
    if slot().lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        std::thread::spawn(move || {
            let _ = publish_document(&runtime);
        });
    }
}

/// After the Engines page probed providers: update the cache and manifest.
pub fn providers_checked(app: &AppHandle) {
    let Some(runtime) = app.try_state::<Arc<Arcade>>().map(|r| r.inner().clone()) else {
        return;
    };
    std::thread::spawn(move || reprobe(&runtime, true));
}

/// Stops listening and removes the endpoint file (the manifest stays).
pub fn stop() {
    if let Some(p) = slot().lock().unwrap_or_else(|e| e.into_inner()).take() {
        p.stop();
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedApp {
    id: String,
    name: String,
    state: String,
    version: Option<String>,
    enabled: bool,
    pitch: String,
    endpoint: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedApps {
    settings: LinkSettings,
    apps: Vec<ConnectedApp>,
    registry_path: String,
    endpoint_state: String,
    last_error: Option<String>,
}

/// What Box and `peer` do together, for Settings › Connected apps.
fn together(peer: &str) -> &'static str {
    use arcade_link::ids;
    match peer {
        ids::LENS => "Select the area for Box's screen tools, and recognize captures.",
        ids::LOOK => "Preview files and results.",
        ids::CLIPBOARD => "Open your copy history, and send results to your devices.",
        ids::SHELF => "Keep results on a shelf.",
        ids::WHEEL => "Add tools, presets and flows to the wheel.",
        ids::FIND => "Run tools and flows on files from your search.",
        ids::TOOLS => "Manage Box's updates and shortcuts.",
        _ => arcade_link::manifest::peer_description(ids::BOX, peer),
    }
}

#[tauri::command(async)]
pub fn connected_apps(runtime: tauri::State<'_, Arc<Arcade>>) -> ConnectedApps {
    let locations = Locations::discover();
    let registry = consumer::registry(&runtime);
    registry.refresh();
    let snapshot = registry.snapshot();
    let settings = LinkSettings::load(&runtime);
    let apps = arcade_link::ids::APPS
        .into_iter()
        .chain(std::iter::once(arcade_link::ids::TOOLS))
        .filter(|id| *id != arcade_link::ids::BOX)
        .map(|id| {
            let (state, version) =
                match arcade_link::client::app_state(&locations, &snapshot, id, &consumer::me()) {
                    arcade_link::AppState::Running { version } => ("Running", Some(version)),
                    arcade_link::AppState::Installed { version } => ("Installed", Some(version)),
                    arcade_link::AppState::NotInstalled => ("Not installed", None),
                };
            ConnectedApp {
                id: id.into(),
                name: arcade_link::manifest::app_name(id).into(),
                state: state.into(),
                version,
                enabled: !settings.disabled_peers.iter().any(|p| p == id),
                pitch: together(id).into(),
                endpoint: locations.endpoint(id).display().to_string(),
            }
        })
        .collect();
    let p = slot().lock().unwrap_or_else(|e| e.into_inner()).clone();
    ConnectedApps {
        settings: settings.clone(),
        apps,
        registry_path: locations.registry.display().to_string(),
        endpoint_state: if !settings.enabled {
            "Disabled"
        } else if p.as_ref().is_some_and(|p| p.last_error().is_none()) {
            "Listening"
        } else {
            "Unavailable"
        }
        .into(),
        last_error: p.and_then(|p| p.last_error()).map(|e| e.to_string()),
    }
}

#[tauri::command(async)]
pub fn set_link_settings(
    settings: LinkSettings,
    app: AppHandle,
    runtime: tauri::State<'_, Arc<Arcade>>,
) -> Result<(), String> {
    if settings.disabled_peers.iter().any(|id| {
        (!arcade_link::ids::APPS.contains(&id.as_str()) && id != arcade_link::ids::TOOLS)
            || id == arcade_link::ids::BOX
    }) {
        return Err("Unknown Arcade app".into());
    }
    settings.save(&runtime)?;
    if let Some(watcher) = app.try_state::<arcade_link::trayhost::TrayHostWatcher>() {
        watcher.set_link_enabled(settings.enabled);
    }
    core_link::refresh_peer_providers(&runtime);
    if slot().lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        let _ = publish_document(&runtime);
    }
    let _ = app.emit("arcade://link-changed", ());
    Ok(())
}

#[tauri::command(async)]
pub fn get_connected_app(
    id: String,
    app: AppHandle,
    runtime: tauri::State<'_, Arc<Arcade>>,
) -> Result<(), String> {
    if !arcade_link::ids::APPS.contains(&id.as_str())
        && id != arcade_link::ids::TOOLS
        && id != arcade_core::control::CONTROL
    {
        return Err("Unknown Arcade app".into());
    }
    if consumer::peer_action(&runtime, arcade_link::ids::TOOLS, "tools.install").is_some() {
        consumer::invoke(
            &runtime,
            arcade_link::ids::TOOLS,
            InvokeRequest::new("tools.install", arcade_link::ids::BOX)
                .options(serde_json::json!({"app":id})),
            &std::sync::atomic::AtomicBool::new(false),
        )
        .map_err(|e| e.user_message("Arcade Tools"))?;
        Ok(())
    } else {
        use tauri_plugin_opener::OpenerExt;
        app.opener()
            .open_url(arcade_link::manifest::releases_url(&id), None::<&str>)
            .map_err(|e| e.to_string())
    }
}

#[tauri::command(async)]
pub fn result_link_actions(
    outputs: Vec<arcade_contract::ToolValue>,
    tool_id: String,
    preset: Option<String>,
    runtime: tauri::State<'_, Arc<Arcade>>,
) -> Result<Vec<consumer::ResultOffer>, String> {
    let tool = runtime
        .list_tools()
        .into_iter()
        .find(|t| t.id == tool_id)
        .ok_or("Unknown tool")?;
    consumer::result_offers(
        &runtime,
        &Locations::discover(),
        &outputs,
        &tool,
        preset.as_deref(),
    )
    .map_err(|e| e.user_message("Arcade Box"))
}

#[tauri::command(async)]
pub fn invoke_result_link_action(
    request_id: String,
    key: String,
    outputs: Vec<arcade_contract::ToolValue>,
    tool_id: String,
    preset: Option<String>,
    runtime: tauri::State<'_, Arc<Arcade>>,
) -> Result<InvokeResult, String> {
    let tool = runtime
        .list_tools()
        .into_iter()
        .find(|t| t.id == tool_id)
        .ok_or("Unknown tool")?;
    let (.., app, request) = consumer::result_requests(
        &runtime,
        &Locations::discover(),
        &outputs,
        &tool,
        preset.as_deref(),
    )
    .map_err(|e| e.user_message("Arcade Box"))?
    .into_iter()
    .find(|(k, _, _)| k == &key)
    .ok_or("Unknown result action")?;
    let active = OutboundRequest::begin(request_id)?;
    let result = consumer::invoke(&runtime, &app, request, &active.cancelled);
    result.map_err(|e| e.user_message(arcade_link::manifest::app_name(&app)))
}

fn outbound_requests() -> &'static Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>> {
    static REQUESTS: OnceLock<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>> =
        OnceLock::new();
    REQUESTS.get_or_init(Default::default)
}

#[tauri::command(async)]
pub fn cancel_result_link_action(request_id: String) {
    if let Some(cancelled) = outbound_requests()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&request_id)
    {
        cancelled.store(true, std::sync::atomic::Ordering::Release);
    }
}

/// A cancellation flag shared by peer jobs and their frontend invocation.
pub struct OutboundRequest {
    id: String,
    pub cancelled: Arc<std::sync::atomic::AtomicBool>,
}

impl OutboundRequest {
    pub fn begin(id: String) -> Result<Self, String> {
        if id.is_empty() || id.len() > 80 {
            return Err("Invalid action request".into());
        }
        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut requests = outbound_requests()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if requests.len() >= 32 || requests.contains_key(&id) {
            return Err("Another action is already using this request".into());
        }
        requests.insert(id.clone(), cancelled.clone());
        Ok(Self { id, cancelled })
    }
}

impl Drop for OutboundRequest {
    fn drop(&mut self) {
        outbound_requests()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlapState {
    lens_capture: bool,
    lens_actions: bool,
    clipboard_pick: bool,
    /// Arcade Control is installed: Process Finder, System Information and Folder Size Analyzer open it.
    control: bool,
}

#[tauri::command(async)]
pub fn overlap_state(runtime: tauri::State<'_, Arc<Arcade>>) -> OverlapState {
    OverlapState {
        lens_capture: consumer::peer_action(&runtime, arcade_link::ids::LENS, "lens.capture")
            .is_some(),
        lens_actions: consumer::peer_action(
            &runtime,
            arcade_link::ids::LENS,
            "lens.capture_and_act",
        )
        .is_some(),
        clipboard_pick: consumer::peer_action(
            &runtime,
            arcade_link::ids::CLIPBOARD,
            "clipboard.pick",
        )
        .is_some(),
        control: consumer::peer_action(
            &runtime,
            arcade_core::control::CONTROL,
            "control.processes",
        )
        .is_some(),
    }
}

#[tauri::command(async)]
pub fn shortcut_owner(
    accelerator: String,
    runtime: tauri::State<'_, Arc<Arcade>>,
) -> Option<String> {
    consumer::registry(&runtime).with(|r| r.shortcut_owner(arcade_link::ids::BOX, &accelerator))
}

#[tauri::command(async)]
pub fn pick_peer_clipboard(
    request_id: String,
    app: AppHandle,
    runtime: tauri::State<'_, Arc<Arcade>>,
) -> Result<ToolResult, String> {
    let request = OutboundRequest::begin(request_id)?;
    let window = app.get_webview_window("island");
    if let Some(window) = &window {
        let _ = window.hide();
    }
    // One verb per app: Clipboard History opens Arcade Clipboard's own window. Its picker (below) is the fallback
    // for a Clipboard that can't show its window over Link.
    match arcade_core::owners::open_in_clipboard(&runtime) {
        Some(Ok(arcade_core::owners::Handoff::Opened(result))) => {
            if let Some(window) = &window {
                crate::island::finish_handed_over(window);
            }
            return Ok(result);
        }
        Some(Err(error)) => {
            if let Some(window) = window {
                let _ = window.show();
                let _ = window.set_focus();
            }
            return Err(error);
        }
        Some(Ok(arcade_core::owners::Handoff::Fallback)) | None => {}
    }
    let result = consumer::pick_clipboard(&runtime, &request.cancelled);
    if let Some(window) = window {
        let _ = window.show();
        let _ = window.set_focus();
    }
    result
}

#[tauri::command(async)]
pub fn pipeline_link_actions(runtime: tauri::State<'_, Arc<Arcade>>) -> Vec<serde_json::Value> {
    let settings = LinkSettings::load(&runtime);
    consumer::registry(&runtime).with(|registry| registry.apps().iter().filter(|manifest| manifest.id != arcade_link::ids::BOX && manifest.settings.link_enabled && settings.uses(&manifest.id)).flat_map(|manifest| {
        manifest.actions.iter().filter(|action| action.available && action.on_this_platform()).map(|action| serde_json::json!({
            "app":manifest.id,"name":manifest.name,"action":action.id,"title":action.title,"version":action.version,
            "accepts":action.accepts,"produces":action.produces,"effects":action.effects,"interactive":action.interactive
        })).collect::<Vec<_>>()
    }).collect())
}

#[cfg(test)]
mod connected_tests {
    use super::*;

    #[test]
    fn every_app_says_what_it_does_with_box() {
        for id in arcade_link::ids::APPS
            .iter()
            .filter(|id| **id != arcade_link::ids::BOX)
        {
            assert!(!together(id).is_empty(), "{id}");
            assert_ne!(together(id), arcade_link::manifest::app_pitch(id), "{id}");
        }
    }
}
