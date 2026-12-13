//! Arcade Link: Arcade Box's manifest, its actions and how Link requests run.
//!
//! Box is the ecosystem's transform engine. Every implemented tool is
//! exposed as `box:<tool-id>`, every preset as `box:<tool-id>#<preset>`.
//! The manifest is built from the embedded catalog and a cached provider
//! probe, so readers never trigger probes.
//!
//! A path that arrives over the Link counts as user-selected **for that job
//! only** (a delegated selection grant): it is canonicalized and checked like
//! a dialog selection by [`crate::grants::FileGrants::grant`], and the grant
//! is revoked when the job ends. Outputs follow Box's rule: new files in
//! Box's own artifact folder, never an overwrite.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use arcade_contract::{
    ImplementationStatus, PrivacyClass, ResultStatus, ToolManifest, ToolRequest, ToolResult,
    ToolValue, ValueKind,
};
use arcade_link::server::{Handler, InvokeContext, Reply};
use arcade_link::{Action, Content, InvokeRequest, InvokeResult, LinkError, Manifest, ids};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::Arcade;
use crate::pipeline::{InputSource, Pipeline, is_logic};
use crate::provider;

pub mod consumer;

/// Storage keys for the Connected apps settings and the provider cache.
pub const SETTING_ENABLED: &str = "link_enabled";
pub const SETTING_DISABLED_PEERS: &str = "link_disabled_peers";
pub const SETTING_PROVIDER_CACHE: &str = "link_provider_cache";

/// "Connect with other Arcade apps" and the per-app toggles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkSettings {
    pub enabled: bool,
    pub disabled_peers: Vec<String>,
}

impl Default for LinkSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            disabled_peers: Vec::new(),
        }
    }
}

impl LinkSettings {
    pub fn load(runtime: &Arcade) -> Self {
        let storage = runtime.storage();
        Self {
            enabled: storage
                .setting(SETTING_ENABLED)
                .ok()
                .flatten()
                .is_none_or(|v| v != "false"),
            disabled_peers: stored_disabled_peers(storage)
                .and_then(Result::ok)
                .unwrap_or_default(),
        }
    }

    pub fn save(&self, runtime: &Arcade) -> Result<(), String> {
        let storage = runtime.storage();
        storage
            .set_setting(SETTING_ENABLED, if self.enabled { "true" } else { "false" })
            .map_err(|e| e.to_string())?;
        // FS-2: a stored list Box cannot read is the person's data (a newer Box may have written it). While
        // there is nothing to replace it with, leave it as it is; any peer the person turns off writes a list.
        if self.disabled_peers.is_empty() && matches!(stored_disabled_peers(storage), Some(Err(())))
        {
            return Ok(());
        }
        storage
            .set_setting(
                SETTING_DISABLED_PEERS,
                &serde_json::to_string(&self.disabled_peers).unwrap_or_else(|_| "[]".into()),
            )
            .map_err(|e| e.to_string())
    }

    /// Whether entries from `peer` may appear in Box.
    pub fn uses(&self, peer: &str) -> bool {
        self.enabled && !self.disabled_peers.iter().any(|p| p == peer)
    }
}

// ---- Provider cache ----------------------------------------------------------

/// The stored disabled-peers list: `None` when unset, `Err` when the stored value cannot be read. The first
/// unreadable read logs one line; the value itself is left in the table.
fn stored_disabled_peers(storage: &crate::storage::Storage) -> Option<Result<Vec<String>, ()>> {
    static REPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let raw = storage.setting(SETTING_DISABLED_PEERS).ok().flatten()?;
    Some(serde_json::from_str(&raw).map_err(|_| {
        if !REPORTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            eprintln!(
                "link: the saved list of turned-off apps could not be read; keeping it as it is and treating no app as turned off"
            );
        }
    }))
}

/// Whether one catalog provider (`media.ffmpeg`, `image.vips`, …) is usable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderState {
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

pub type ProviderCache = BTreeMap<String, ProviderState>;

/// Built-in capabilities that need nothing installed.
fn builtin_provider(id: &str) -> bool {
    [
        "core.",
        "barcode.",
        "crypto.",
        "platform.",
        "network.",
        "currency.",
    ]
    .iter()
    .any(|prefix| id.starts_with(prefix))
        || matches!(
            id,
            "pdf.create" | "pdf.attachments" | "pdf.text" | "pdf.images"
        )
}

fn state(found: bool, missing: &str) -> ProviderState {
    ProviderState {
        available: found,
        reason: (!found).then(|| missing.to_string()),
    }
}

/// The external providers Box knows how to check.
const PROBED: &[&str] = &[
    "media.ffmpeg",
    "media.probe",
    "image.vips",
    "pdf.qpdf",
    "pdf.info",
    "pdf.render",
    "pdf.ghostscript",
    "ocr.tesseract",
    "audio.system-speech",
    "web.browser",
    "image.imagemagick",
    "image.model.background-removal",
    "image.model.upscale",
    "web.yt-dlp",
    "media.ytdlp",
    "network.curl",
];

/// Checks one provider; `None` if Box can't check it. Slow (runs the tool's
/// `--version`): never on a UI thread.
fn probe_one(id: &str) -> Option<ProviderState> {
    let compatible = |list: Vec<provider::ProviderInfo>| list.iter().any(|p| p.compatible);
    Some(match id {
        "media.ffmpeg" | "media.probe" => state(
            compatible(provider::discover_ffmpeg(None)),
            "FFmpeg isn't installed",
        ),
        "image.vips" => state(
            compatible(provider::discover_vips(None)),
            "libvips isn't installed",
        ),
        "pdf.qpdf" => state(
            compatible(provider::discover_qpdf(None)),
            "qpdf isn't installed",
        ),
        "pdf.info" | "pdf.render" => state(
            compatible(provider::discover_poppler()),
            "Poppler isn't installed",
        ),
        "pdf.ghostscript" => state(
            provider::find_system_executable("gs").is_some(),
            "Ghostscript isn't installed",
        ),
        "ocr.tesseract" => state(
            compatible(provider::discover_tesseract()),
            "Tesseract isn't installed",
        ),
        "audio.system-speech" => state(
            crate::media::system_speech().is_some(),
            "No system voice was found (on Linux, install espeak-ng)",
        ),
        "web.browser" => state(crate::web::browser_available(), "No web browser was found"),
        "image.imagemagick" => state(
            crate::magick::Magick::discover().is_ok(),
            "ImageMagick 7 isn't installed",
        ),
        "image.model.background-removal" => state(
            !provider::discover_background_removal_models().is_empty(),
            "the background removal model isn't installed",
        ),
        "image.model.upscale" => state(
            !provider::discover_upscale_models().is_empty(),
            "the upscaling model isn't installed",
        ),
        "web.yt-dlp" | "media.ytdlp" => state(
            compatible(provider::discover_ytdlp()),
            "yt-dlp isn't installed",
        ),
        "network.curl" => state(
            compatible(provider::discover_curl()),
            "curl isn't installed",
        ),
        _ => return None,
    })
}

/// Probes every provider Box knows how to check. Call it off the UI thread
/// and cache the result.
pub fn probe_providers() -> ProviderCache {
    let mut cache = ProviderCache::new();
    for id in PROBED {
        if let Some(s) = probe_one(id) {
            cache.insert((*id).to_string(), s);
        }
    }
    cache
}

/// Startup check: keeps providers `previous` saw available and probes only
/// the rest (they may have been installed since). Running every tool's
/// `--version` at each launch
/// made startup heavy; the Engines page still re-checks everything.
pub fn probe_missing_providers(previous: &ProviderCache) -> ProviderCache {
    let mut cache = ProviderCache::new();
    for id in PROBED {
        match previous.get(*id) {
            Some(known) if known.available => {
                cache.insert((*id).to_string(), known.clone());
            }
            _ => {
                if let Some(s) = probe_one(id) {
                    cache.insert((*id).to_string(), s);
                }
            }
        }
    }
    cache
}

/// Probes only the providers `tool` needs (one-shot mode has no cache).
pub(crate) fn probe_for(runtime: &Arcade, tool: &ToolManifest) -> ProviderCache {
    let mut cache: ProviderCache = tool
        .providers
        .iter()
        .filter(|id| !builtin_provider(id))
        .filter_map(|id| probe_one(id).map(|s| (id.clone(), s)))
        .collect();
    cache.extend(peer_provider_cache(runtime));
    cache
}

pub fn peer_provider_cache(runtime: &Arcade) -> ProviderCache {
    [
        ("ocr.lens", "lens.recognize"),
        ("screen.select.lens", "lens.capture"),
    ]
    .into_iter()
    .map(|(id, action)| {
        (
            id.into(),
            state(
                consumer::peer_action(runtime, ids::LENS, action).is_some(),
                "Arcade Lens isn't available",
            ),
        )
    })
    .collect()
}

pub fn refresh_peer_providers(runtime: &Arcade) -> bool {
    let mut cache = load_provider_cache(runtime).unwrap_or_default();
    cache.extend(peer_provider_cache(runtime));
    save_provider_cache(runtime, &cache)
}

// A rebuildable cache (probed again at startup): an unreadable value is safe to treat as empty.
pub fn load_provider_cache(runtime: &Arcade) -> Option<ProviderCache> {
    runtime
        .storage()
        .setting(SETTING_PROVIDER_CACHE)
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_str(&v).ok())
}

/// Saves `cache`; returns whether it differs from the saved one.
pub fn save_provider_cache(runtime: &Arcade, cache: &ProviderCache) -> bool {
    if load_provider_cache(runtime).as_ref() == Some(cache) {
        return false;
    }
    let _ = runtime.storage().set_setting(
        SETTING_PROVIDER_CACHE,
        &serde_json::to_string(cache).unwrap_or_default(),
    );
    true
}

/// Why `tool` can't run here, from the cache. Providers Box can't check are
/// treated as missing, so a peer never shows an entry that would fail.
pub(crate) fn missing_provider(
    tool: &ToolManifest,
    cache: Option<&ProviderCache>,
) -> Option<String> {
    for id in &tool.providers {
        if builtin_provider(id) {
            continue;
        }
        // Lens can stand in for Tesseract, except to build a PDF text layer.
        if id == "ocr.tesseract"
            && tool.id != "arcade.pdf.ocr"
            && cache
                .and_then(|c| c.get("ocr.lens"))
                .is_some_and(|s| s.available)
        {
            continue;
        }
        match cache.and_then(|c| c.get(id)) {
            Some(s) if s.available => {}
            Some(s) => {
                return Some(
                    s.reason
                        .clone()
                        .unwrap_or_else(|| format!("{id} is missing")),
                );
            }
            None if cache.is_none() => {
                return Some("Arcade Box is still checking its engines".into());
            }
            None => return Some(format!("Arcade Box can't use {id} through other apps")),
        }
    }
    None
}

// ---- Types -------------------------------------------------------------------

/// The Link accept patterns for one of Box's input types. Box's own
/// screen and clipboard inputs aren't offered to peers (Lens and Clipboard
/// own those verbs).
fn link_accepts_one(box_type: &str) -> Vec<&'static str> {
    let array = box_type.ends_with("[]");
    let base = box_type.trim_end_matches("[]");
    let single: &[&'static str] = match base {
        "text/plain" | "text/markdown" | "network/host" | "network/ip" | "rows/csv" => {
            &["text/plain"]
        }
        "text/csv" => &["text/plain"],
        "text/url" | "network/url" => &["text/url"],
        "folder/reference" => &["folder/reference"],
        "file/image" => &["file/image"],
        "file/svg" => &["file/svg"],
        "file/video" => &["file/video"],
        "file/audio" => &["file/audio"],
        "file/pdf" => &["file/pdf"],
        "file/document" => &["file/document"],
        "file/spreadsheet" => &["file/spreadsheet"],
        // Link 1.1 knows these exactly (a .tsv is a file/csv too); older callers send the broader type, which a
        // refined pattern doesn't take, so Box still checks what arrives.
        "file/csv" | "file/tsv" => &["file/csv"],
        "file/json" => &["file/json"],
        "file/subtitle" => &["file/subtitle"],
        "file/media" => &["file/video", "file/audio"],
        "file/any" => &["file/any"],
        s if s.starts_with("structured/") => return vec![leak_structured(s, array)],
        _ => &[],
    };
    single
        .iter()
        .map(|t| if array { array_of(t) } else { *t })
        .collect()
}

fn array_of(t: &'static str) -> &'static str {
    match t {
        "file/image" => "file/image[]",
        "file/video" => "file/video[]",
        "file/audio" => "file/audio[]",
        "file/pdf" => "file/pdf[]",
        "file/document" => "file/document[]",
        "file/spreadsheet" => "file/spreadsheet[]",
        "file/code" => "file/code[]",
        "file/csv" => "file/csv[]",
        "file/json" => "file/json[]",
        "file/svg" => "file/svg[]",
        "file/subtitle" => "file/subtitle[]",
        "file/any" => "file/any[]",
        // Text and folders travel one at a time.
        other => other,
    }
}

fn leak_structured(s: &str, _array: bool) -> &'static str {
    match s {
        "structured/json" => "structured/json",
        "structured/yaml" => "structured/yaml",
        "structured/toml" => "structured/toml",
        "structured/xml" => "structured/xml",
        "structured/datetime" => "structured/datetime",
        "structured/quantity" => "structured/quantity",
        "structured/currency-amount" => "structured/currency-amount",
        "structured/time-zones" => "structured/time-zones",
        "structured/qr-payload" => "structured/qr-payload",
        "structured/regex-query" => "structured/regex-query",
        _ => "structured/*",
    }
}

/// The Link accept patterns for a tool.
pub fn link_accepts(tool: &ToolManifest) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in &tool.inputs {
        for a in link_accepts_one(t) {
            if !out.iter().any(|x| x == a) {
                out.push(a.to_string());
            }
        }
    }
    out
}

/// The Link type of one of Box's output types.
pub(crate) fn link_type_of_output(box_type: &str) -> String {
    let base = box_type.trim_end_matches("[]");
    match base {
        "rows/csv" | "network/host" | "network/ip" => "text/plain".into(),
        "network/url" => "text/url".into(),
        "file/tsv" => "file/csv".into(),
        "file/media" | "file/octet-stream" => "file/any".into(),
        other => other.to_string(),
    }
}

pub(crate) fn effects(tool: &ToolManifest) -> Vec<String> {
    let mut e = Vec::new();
    if tool
        .permissions
        .pointer("/filesystem/write")
        .and_then(Value::as_str)
        == Some("user-selected")
        || tool.outputs.iter().any(|o| o.starts_with("file/"))
    {
        e.push("writes-files".to_string());
    }
    if matches!(
        tool.permissions.pointer("/network").and_then(Value::as_str),
        Some("required" | "optional")
    ) {
        e.push("network".to_string());
    }
    if tool.privacy_class == PrivacyClass::Cloud {
        e.push("uploads-content".to_string());
    }
    e
}

fn privacy(tool: &ToolManifest) -> &'static str {
    match tool.privacy_class {
        PrivacyClass::Local => "local",
        PrivacyClass::Network => "network",
        PrivacyClass::Cloud => "cloud",
    }
}

fn platforms(tool: &ToolManifest) -> Vec<String> {
    let usable = |key: &str| {
        tool.platforms
            .get(key)
            .is_none_or(|s| !matches!(s.as_str(), "planned" | "unsupported"))
    };
    let mut p = Vec::new();
    if usable("x11") || usable("wayland") {
        p.push("linux".to_string());
    }
    if usable("windows") {
        p.push("windows".to_string());
    }
    if usable("macos") {
        p.push("macos".to_string());
    }
    p
}

fn verb(tool: &ToolManifest) -> String {
    tool.id
        .rsplit('.')
        .next()
        .and_then(|s| s.split('-').next())
        .unwrap_or("run")
        .to_string()
}

// ---- Link 1.1 card fields -------------------------------------------------------------------------------------

/// The tool's form as the card's `options` (Link takes Box's form format as is). A preset's options become the
/// defaults, so running the preset from a menu with the form's defaults does what the preset says.
fn options_form(
    tool: &ToolManifest,
    preset: Option<&serde_json::Map<String, Value>>,
) -> Option<arcade_link::form::Form> {
    let mut form = serde_json::to_value(tool.ui.as_ref()?).ok()?;
    if let (Some(values), Some(controls)) = (
        preset,
        form.get_mut("controls").and_then(Value::as_array_mut),
    ) {
        for control in controls {
            let value = control
                .get("key")
                .and_then(Value::as_str)
                .and_then(|key| values.get(key))
                .cloned();
            if let Some(value) = value {
                control["default"] = value;
            }
        }
    }
    serde_json::from_value(form).ok()
}

/// The Arcade engine (Tools' Engines page, `engine:<id>`) behind a provider, for providers someone can install.
fn engine_of(provider: &str) -> Option<&'static str> {
    Some(match provider {
        "media.ffmpeg" | "media.probe" => "ffmpeg",
        "image.vips" => "libvips",
        "image.imagemagick" => "imagemagick",
        "pdf.qpdf" => "qpdf",
        "pdf.info" | "pdf.render" => "poppler",
        "pdf.ghostscript" => "ghostscript",
        "ocr.tesseract" => "tesseract",
        "media.ytdlp" | "web.yt-dlp" => "yt-dlp",
        _ => return None,
    })
}

/// What the tool needs that may be missing, so callers can offer "Install …" instead of hiding it.
fn requires(tool: &ToolManifest) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for provider in &tool.providers {
        // Arcade Lens reads text for Box too, except to build a PDF's text layer (see `missing_provider`).
        if provider == "ocr.tesseract" && tool.id != "arcade.pdf.ocr" {
            continue;
        }
        if let Some(engine) = engine_of(provider) {
            let need = format!("engine:{engine}");
            if !out.contains(&need) {
                out.push(need);
            }
        }
    }
    out
}

/// Where results go: beside the input for files made from files, Downloads for files fetched from the web, none for
/// answers (text and data the caller shows).
fn output(tool: &ToolManifest) -> &'static str {
    use arcade_link::manifest::output;
    if !tool.outputs.iter().any(|o| o.starts_with("file/")) {
        output::NONE
    } else if tool
        .inputs
        .iter()
        .all(|i| matches!(i.trim_end_matches("[]"), "network/url" | "text/url"))
        && !tool.inputs.is_empty()
    {
        output::DOWNLOADS
    } else {
        output::BESIDE
    }
}

/// A shared name for jobs another Arcade app also does, so a caller shows both until the user picks one.
fn job(tool: &ToolManifest) -> Option<String> {
    Some(
        match tool.id.as_str() {
            "arcade.image.ocr" => "image.read-text",
            "arcade.barcode.decode" => "image.read-code",
            _ => return None,
        }
        .into(),
    )
}

/// How strongly Box suggests the action for each type it takes (0–100): every tool gets a rank, featured types
/// (`link.featuredFor`) higher, and a preset (one click, the common case) above its tool's form.
fn rank(tool: &ToolManifest, accepts: &[String], preset: bool) -> BTreeMap<String, u8> {
    let featured = tool
        .link
        .as_ref()
        .map(|l| l.featured_for.as_slice())
        .unwrap_or_default();
    accepts
        .iter()
        .map(|t| {
            let is_featured = featured.iter().any(|f| {
                arcade_link::content::type_matches(f, t) || arcade_link::content::type_matches(t, f)
            });
            let value = match (is_featured, preset) {
                (true, true) => 70,
                (true, false) => 50,
                (false, true) => 45,
                (false, false) => 30,
            };
            (t.clone(), value)
        })
        .collect()
}

/// Every action Box offers peers, from the catalog and the provider cache.
pub fn actions(tools: &[ToolManifest], cache: Option<&ProviderCache>) -> Vec<Action> {
    let mut out = Vec::new();
    for tool in tools {
        // Screen tools own a live picker and cannot be run as peer actions.
        if tool.status != ImplementationStatus::Implemented
            || tool.id.starts_with("arcade.pipeline.")
            || tool.id.starts_with("arcade.screen.")
            || tool.execution.get("runtime").and_then(Value::as_str) == Some("wasm")
        {
            continue;
        }
        let accepts = link_accepts(tool);
        // Tools whose only inputs are Box's screen or clipboard sources stay in Box.
        if accepts.is_empty() && !tool.inputs.is_empty() {
            continue;
        }
        let mut base = Action::new(&format!("box:{}", tool.id), &tool.name, &verb(tool));
        base.accepts = accepts;
        base.produces = tool
            .outputs
            .iter()
            .map(|o| link_type_of_output(o))
            .collect();
        base.effects = effects(tool);
        base.privacy = privacy(tool).into();
        base.platforms = platforms(tool);
        base.group = Some(tool.category.clone());
        base.options = options_form(tool, None);
        base.keywords = tool.aliases.clone();
        base.requires = requires(tool);
        base.output = Some(output(tool).into());
        base.max_items = tool.ui.as_ref().and_then(|ui| ui.input.max_items);
        base.job = job(tool);
        base.rank = rank(tool, &base.accepts, false);
        // A tool with nothing to choose runs as is; the rest open their form (their presets are the one-click
        // entries).
        base.one_click = tool.ui.as_ref().is_none_or(|ui| ui.controls.is_empty());
        if let Some(reason) = missing_provider(tool, cache) {
            base.available = false;
            base.reason = Some(reason);
        }
        add_media_surfaces(&tool.id, &mut base);
        let featured = tool
            .link
            .as_ref()
            .map(|l| l.featured_for.clone())
            .unwrap_or_default();
        for preset in &tool.presets {
            let mut a = base.clone();
            a.id = format!("box:{}#{}", tool.id, preset.id);
            a.title = preset.name.clone();
            a.preset = Some(preset.id.clone());
            a.featured_for = featured.clone();
            a.options = options_form(tool, Some(&preset.options));
            a.rank = rank(tool, &a.accepts, true);
            a.one_click = true;
            out.push(a);
        }
        out.push(base);
    }
    out.push(open_action());
    out.push(answer_action());
    out
}

/// The link tools that work on a page's video or audio are also offered when a video or audio element is
/// right-clicked in the browser, not only on links and pages.
fn add_media_surfaces(tool_id: &str, action: &mut Action) {
    use arcade_link::manifest::surface;
    let extra: &[&str] = match tool_id {
        "arcade.web.downloader" | "arcade.web.transcript" => {
            &[surface::BROWSER_VIDEO, surface::BROWSER_AUDIO]
        }
        "arcade.web.thumbnail" => &[surface::BROWSER_VIDEO],
        _ => return,
    };
    let mut surfaces: Vec<String> = action.surfaces().into_iter().map(str::to_owned).collect();
    for name in extra {
        if !surfaces.iter().any(|known| known == name) {
            surfaces.push((*name).to_owned());
        }
    }
    action.surfaces = surfaces;
}

/// The quick answer on selected text (Link `live`): the browser extension shows it as the menu title.
pub const ANSWER_ACTION: &str = "box.answer";

/// `box.answer`: "5 mi" → "5 mi = 8.05 km", from Box's converters. Kept out of menus (`internal`); callers find it
/// by `live`.
pub fn answer_action() -> Action {
    let mut action = Action::new(ANSWER_ACTION, "Quick answer", "answer")
        .accepts(&["text/plain"])
        .produces(&["text/plain"]);
    // Currency rates come from the network (kept for six hours).
    action.privacy = "network".into();
    action.surfaces = vec!["internal".into()];
    action.live = true;
    action
}

/// Runs `box.answer` on the request's text.
pub fn answer(request: &InvokeRequest) -> Result<InvokeResult, LinkError> {
    let text = request
        .inputs
        .first()
        .and_then(|c| c.text.as_deref())
        .ok_or_else(|| {
            LinkError::new(
                arcade_link::ErrorCode::UnsupportedInput,
                "Quick answers need text",
            )
        })?;
    let cancelled = std::sync::atomic::AtomicBool::new(false);
    crate::converter_tools::quick_answer(text, &cancelled)
        .map(InvokeResult::message)
        .map_err(|e| LinkError::new(arcade_link::ErrorCode::UnsupportedInput, e))
}

/// "More in Arcade Box…": the Island, pre-filled with the input. Ranked just below featured presets, so a caller
/// that shows a few Box actions keeps the way to the rest.
pub fn open_action() -> Action {
    let mut action = Action::new("box.open", "More in Arcade Box…", "open")
        .accepts(&[
            "file/*",
            "file/*[]",
            "folder/reference",
            "text/*",
            "structured/*",
        ])
        .effects(&["opens-ui"])
        .interactive(true);
    action.rank = action.accepts.iter().map(|t| (t.clone(), 65)).collect();
    action
}

/// SPEC §5.4: a saved pipeline reference, independent of the node runtime.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineOffer {
    pub id: String,
    pub name: String,
    pub version: u32,
    pub accepts: Vec<String>,
    pub produces: Vec<String>,
    pub effects: Vec<String>,
    pub interactive: bool,
}

fn catalog_tool<'a>(tools: &'a [ToolManifest], id: &str) -> Result<&'a ToolManifest, LinkError> {
    tools
        .iter()
        .find(|t| t.id == id)
        .ok_or_else(|| LinkError::unavailable(format!("Arcade Box has no tool {id}")))
}

fn pipeline_offer(
    runtime: &Arcade,
    pipeline: &Pipeline,
    cache: Option<&ProviderCache>,
) -> Result<PipelineOffer, LinkError> {
    let order = pipeline
        .validate(runtime)
        .map_err(|e| LinkError::unavailable(e.to_string()))?;
    let first = order
        .first()
        .ok_or_else(|| LinkError::unavailable("the pipeline has no stages"))?;
    let tools = runtime.list_tools();
    let first_info = first
        .describe(runtime)
        .map_err(|e| LinkError::unavailable(e.to_string()))?;
    let mut offer = PipelineOffer {
        id: pipeline.id.clone(),
        name: pipeline.name.clone(),
        version: pipeline.version,
        accepts: if first
            .inputs
            .iter()
            .any(|i| matches!(i, InputSource::External { .. }))
        {
            if first.link.is_some() {
                first_info.inputs.clone()
            } else if is_logic(&first.tool_id) {
                // A flow that starts with a logic block (If, Save…) takes what its first tool takes.
                order
                    .iter()
                    .find(|node| node.link.is_some() || !is_logic(&node.tool_id))
                    .map(|node| match &node.link {
                        Some(_) => node
                            .describe(runtime)
                            .map(|info| info.inputs)
                            .unwrap_or_default(),
                        None => tools
                            .iter()
                            .find(|t| t.id == node.tool_id)
                            .map(link_accepts)
                            .unwrap_or_default(),
                    })
                    .unwrap_or_default()
            } else {
                link_accepts(catalog_tool(&tools, &first.tool_id)?)
            }
        } else {
            Vec::new()
        },
        produces: Vec::new(),
        effects: pipeline
            .effects(runtime)
            .map_err(|e| LinkError::unavailable(e.to_string()))?,
        interactive: first_info.interactive,
    };
    for node in order {
        // Logic blocks (If, Wait, Merge, Save, Move, Notify…) run inside Box and aren't catalog tools.
        if node.link.is_none() && !is_logic(&node.tool_id) {
            let tool = catalog_tool(&tools, &node.tool_id)?;
            if tool.status != ImplementationStatus::Implemented
                || tool.execution.get("runtime").and_then(Value::as_str) == Some("wasm")
                || (!tool.inputs.is_empty() && link_accepts(tool).is_empty())
            {
                return Err(LinkError::unavailable(format!(
                    "{} can't run through other apps",
                    tool.name
                )));
            }
            if let Some(reason) = missing_provider(tool, cache) {
                return Err(LinkError::unavailable(reason));
            }
        }
        if pipeline.output_nodes.contains(&node.id) {
            for output in node
                .describe(runtime)
                .map_err(|e| LinkError::unavailable(e.to_string()))?
                .outputs
            {
                // A logic block passes on whatever reaches it ("*"), which isn't a Link type: a flow that ends in
                // Save or Notify hands nothing back to the caller.
                if output == "*" {
                    continue;
                }
                let kind = link_type_of_output(&output);
                if !offer.produces.contains(&kind) {
                    offer.produces.push(kind);
                }
            }
        }
    }
    Ok(offer)
}

/// Only runnable pipelines are offered; callers never get a broken entry.
pub fn pipelines(
    runtime: &Arcade,
    cache: Option<&ProviderCache>,
) -> Result<Vec<PipelineOffer>, LinkError> {
    Ok(runtime
        .list_pipelines()
        .map_err(|e| LinkError::internal(e.to_string()))?
        .iter()
        .filter_map(|p| pipeline_offer(runtime, p, cache).ok())
        .collect())
}

pub fn pipeline_actions(runtime: &Arcade, cache: Option<&ProviderCache>) -> Vec<Action> {
    let offers = pipelines(runtime, cache).unwrap_or_default();
    let mut list =
        Action::new("box.pipelines", "Saved pipelines", "list").produces(&["structured/pipelines"]);
    let mut run = Action::new("box.pipeline.run", "Run a saved pipeline", "run");
    for offer in &offers {
        for (target, values) in [
            (&mut run.accepts, &offer.accepts),
            (&mut run.produces, &offer.produces),
            (&mut run.effects, &offer.effects),
        ] {
            for value in values {
                if !target.contains(value) {
                    target.push(value.clone());
                }
            }
        }
        run.interactive |= offer.interactive;
    }
    if offers.is_empty() {
        run.available = false;
        run.reason = Some("No saved pipelines are available".into());
    }
    // The list and the generic runner are for callers that store a pipeline by id (Wheel slots, Box's own
    // peers): no menu, palette or extension offers them, since a pipeline is chosen through its own action.
    for action in [&mut list, &mut run] {
        action.surfaces = vec!["internal".into()];
    }
    let tools = runtime.list_tools();
    let mut out = vec![list, run];
    // Each saved pipeline is also an action of its own, so menus and the extension list it by name.
    for offer in &offers {
        let mut action = Action::new(
            &format!("{PIPELINE_ACTION}{}", offer.id),
            &offer.name,
            "run",
        );
        action.accepts = offer.accepts.clone();
        action.produces = offer.produces.clone();
        action.effects = offer.effects.clone();
        action.interactive = offer.interactive;
        action.group = Some("Pipelines".into());
        // Its form describes what it takes; a pipeline runs with the settings saved in it.
        action.options = tools
            .iter()
            .find(|t| t.id == format!("arcade.pipeline.{}", offer.id))
            .and_then(|tool| options_form(tool, None));
        action.output = Some(arcade_link::manifest::output::BESIDE.into());
        action.one_click = true;
        out.push(action);
    }
    out
}

/// The prefix of a saved pipeline's own action (`box.pipeline:<id>`).
pub const PIPELINE_ACTION: &str = "box.pipeline:";

/// A saved pipeline's own action as the `box.pipeline.run` request it stands for; other requests unchanged.
pub fn pipeline_request(request: InvokeRequest) -> InvokeRequest {
    let Some(id) = request
        .action
        .strip_prefix(PIPELINE_ACTION)
        .map(str::to_owned)
    else {
        return request;
    };
    let mut options = request.options.as_object().cloned().unwrap_or_default();
    options.insert("pipeline".into(), Value::String(id));
    InvokeRequest {
        action: "box.pipeline.run".into(),
        options: Value::Object(options),
        ..request
    }
}

/// Resolve the stable pipeline action to its existing saved-tool executor.
pub fn resolve_pipeline<'a>(
    runtime: &Arcade,
    tools: &'a [ToolManifest],
    request: &InvokeRequest,
    cache: Option<&ProviderCache>,
) -> Result<&'a ToolManifest, LinkError> {
    let id = request
        .options
        .get("pipeline")
        .and_then(Value::as_str)
        .ok_or_else(|| LinkError::unsupported("Choose a pipeline with options.pipeline"))?;
    let pipeline = runtime
        .list_pipelines()
        .map_err(|e| LinkError::internal(e.to_string()))?
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| LinkError::unavailable(format!("pipeline {id} does not exist")))?;
    let offer = pipeline_offer(runtime, &pipeline, cache)?;
    if offer.interactive && !request.context.interactive {
        return Err(LinkError::denied(
            "This pipeline needs an interactive caller",
        ));
    }
    tools
        .iter()
        .find(|t| t.id == format!("arcade.pipeline.{id}"))
        .ok_or_else(|| LinkError::unavailable(format!("pipeline {id} does not exist")))
}

pub fn pipelines_result(runtime: &Arcade) -> Result<InvokeResult, LinkError> {
    let offers = pipelines(runtime, load_provider_cache(runtime).as_ref())?;
    Ok(InvokeResult {
        outputs: vec![Content::structured("pipelines", json!(offers))],
        ..Default::default()
    })
}

/// Link 1.4: Box's tools as rows in Arcade Find (a live provider), while Link is on.
pub fn search_provider(settings: &LinkSettings) -> Option<arcade_link::search::SearchProvider> {
    settings
        .enabled
        .then(|| arcade_link::search::SearchProvider::live("Tools", &["tool"]))
}

/// Link 1.4: the events Box announces; `shortcut.used` is what Arcade Tools' tour waits for.
pub fn events() -> Vec<arcade_link::manifest::EventInfo> {
    vec![arcade_link::manifest::EventInfo::shortcut_used(
        "Arcade Box",
    )]
}

/// Box's manifest. `executable` is the desktop app, which also serves
/// one-shot requests (`--arcade-invoke`) without starting its UI.
pub fn manifest(
    settings: &LinkSettings,
    executable: &str,
    version: &str,
    shortcut: Option<&str>,
    tools: &[ToolManifest],
    cache: Option<&ProviderCache>,
) -> Manifest {
    let mut m = Manifest::new(ids::BOX, version, executable);
    m.launch.background = vec!["--background".into()];
    m.launch.invoke = Some(vec![arcade_link::oneshot::FLAG.into()]);
    if let Some(s) = shortcut {
        m.shortcuts.push(arcade_link::manifest::Shortcut {
            id: "island".into(),
            accelerator: s.into(),
        });
    }
    m.settings.link_enabled = settings.enabled;
    m.actions = if settings.enabled {
        actions(tools, cache)
    } else {
        Vec::new()
    };
    m
}

// ---- Running requests ----------------------------------------------------------

/// The tool and preset an action ID names (`box:<tool>` + optional preset).
pub fn resolve_action<'a>(
    tools: &'a [ToolManifest],
    request: &InvokeRequest,
) -> Result<(&'a ToolManifest, Map<String, Value>), LinkError> {
    let id = request
        .action
        .strip_prefix("box:")
        .unwrap_or(&request.action);
    let (tool_id, inline_preset) = match id.split_once('#') {
        Some((t, p)) => (t, Some(p)),
        None => (id, None),
    };
    let tool = tools
        .iter()
        .find(|t| t.id == tool_id && t.status == ImplementationStatus::Implemented)
        .ok_or_else(|| LinkError::unavailable(format!("Arcade Box has no tool {tool_id}")))?;
    let mut options = Map::new();
    if let Some(p) = request.preset.as_deref().or(inline_preset) {
        let preset = tool
            .preset(p)
            .ok_or_else(|| LinkError::unavailable(format!("{} has no preset {p}", tool.name)))?;
        options.extend(preset.options.clone());
    }
    // Callers may adjust options the tool's form exposes, nothing else.
    if let Value::Object(extra) = &request.options {
        let known: Vec<&str> = tool
            .ui
            .as_ref()
            .map(|ui| ui.controls.iter().map(|c| c.key.as_str()).collect())
            .unwrap_or_default();
        for (k, v) in extra {
            if known.contains(&k.as_str()) {
                options.insert(k.clone(), v.clone());
            }
        }
    }
    Ok((tool, options))
}

/// A tool request built from a Link request, with the delegated grants it
/// holds. Call [`Prepared::release`] when the job ends.
pub struct Prepared {
    pub request: ToolRequest,
    file_grants: Vec<String>,
    folder_grants: Vec<String>,
    /// Box-owned copies of handoff inputs, removed when the job ends.
    copies: Vec<std::path::PathBuf>,
}

impl Prepared {
    /// Ends the delegated grants (the selection was for this job only).
    pub fn release(&self, runtime: &Arcade) {
        for token in &self.file_grants {
            runtime.grants().revoke(token);
        }
        for token in &self.folder_grants {
            runtime.grants().revoke_input_directory(token);
        }
        for copy in &self.copies {
            let _ = std::fs::remove_file(copy);
        }
    }
}

fn text_mime(tool: &ToolManifest, link_type: &str) -> String {
    let declared: Vec<&str> = tool
        .inputs
        .iter()
        .map(|t| t.trim_end_matches("[]"))
        .collect();
    let wanted = if link_type.starts_with("structured/") && declared.contains(&link_type) {
        link_type.to_string()
    } else if link_type == "text/url" {
        declared
            .iter()
            .find(|t| matches!(**t, "text/url" | "network/url"))
            .map(|t| t.to_string())
            .unwrap_or_default()
    } else {
        String::new()
    };
    if !wanted.is_empty() {
        return wanted;
    }
    declared
        .iter()
        .find(|t| {
            ["text/", "network/", "structured/", "rows/"]
                .iter()
                .any(|p| t.starts_with(p))
        })
        .map(|t| t.to_string())
        .unwrap_or_else(|| "text/plain".into())
}

/// Converts a Link request into a tool request. File and folder paths become
/// delegated, job-scoped grants; text arrives inline or via a handoff file.
pub fn prepare(
    runtime: &Arcade,
    tool: &ToolManifest,
    options: Map<String, Value>,
    inputs: &[Content],
) -> Result<Prepared, LinkError> {
    let accepts = link_accepts(tool);
    let mut prepared = Prepared {
        request: ToolRequest {
            tool_id: tool.id.clone(),
            inputs: Vec::new(),
            options: Value::Object(options),
        },
        file_grants: Vec::new(),
        folder_grants: Vec::new(),
        copies: Vec::new(),
    };
    let handoff_root = arcade_link::Locations::discover().handoff;
    for input in inputs {
        if !arcade_link::content::accepts_content(&accepts, input) {
            prepared.release(runtime);
            return Err(LinkError::unsupported(format!(
                "{} doesn't take {}",
                tool.name, input.kind
            )));
        }
        let fail = |prepared: &Prepared, e: String| {
            prepared.release(runtime);
            LinkError::unsupported(e)
        };
        match arcade_link::content::family(&input.kind) {
            "file" => {
                for path in input.all_paths() {
                    // Handoff files belong to the caller, who deletes their
                    // folder when the job ends; tools that write beside their
                    // input must not write there. Work on a Box-owned copy.
                    let source = std::path::Path::new(path);
                    let path_buf;
                    let path = if source.starts_with(&handoff_root) {
                        match copy_handoff_input(runtime, source) {
                            Ok(copy) => {
                                prepared.copies.push(copy.clone());
                                path_buf = copy;
                                path_buf.as_path()
                            }
                            Err(e) => return Err(fail(&prepared, format!("{path}: {e}"))),
                        }
                    } else {
                        source
                    };
                    match runtime.grants().grant(path) {
                        Ok(selected) => {
                            prepared.file_grants.push(selected.token.clone());
                            prepared.request.inputs.push(selected.as_tool_value());
                        }
                        Err(e) => {
                            return Err(fail(&prepared, format!("{}: {e}", path.display())));
                        }
                    }
                }
            }
            "folder" => {
                let path = input.path.as_deref().unwrap_or_default();
                match runtime
                    .grants()
                    .grant_input_directory(std::path::Path::new(path))
                {
                    Ok(folder) => {
                        prepared.folder_grants.push(folder.token.clone());
                        prepared.request.inputs.push(ToolValue {
                            kind: ValueKind::Artifact,
                            value: folder.token,
                            mime: "folder/reference".into(),
                        });
                    }
                    Err(e) => return Err(fail(&prepared, format!("{path}: {e}"))),
                }
            }
            _ => {
                let text = match &input.data {
                    Some(data) if input.text.is_none() => data.to_string(),
                    _ => arcade_link::handoff::read_text(input)
                        .map_err(|e| fail(&prepared, e.to_string()))?,
                };
                prepared
                    .request
                    .inputs
                    .push(ToolValue::text(text, text_mime(tool, &input.kind)));
            }
        }
    }
    Ok(prepared)
}

/// Copies a handoff file into `<artifacts>/link-inputs/<random>/<name>`.
fn copy_handoff_input(
    runtime: &Arcade,
    source: &std::path::Path,
) -> std::io::Result<std::path::PathBuf> {
    let dir = runtime
        .artifact_staging_root()
        .join("link-inputs")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir)?;
    let name = source
        .file_name()
        .ok_or_else(|| std::io::Error::other("handoff file has no name"))?;
    let copy = dir.join(name);
    std::fs::copy(source, &copy)?;
    Ok(copy)
}

/// The Link view of a finished tool run.
pub fn result_to_link(runtime: &Arcade, result: &ToolResult) -> Result<InvokeResult, LinkError> {
    if result.status == ResultStatus::Error {
        let message = result
            .message
            .clone()
            .unwrap_or_else(|| "the tool failed".into());
        return Err(
            LinkError::new(arcade_link::ErrorCode::Internal, message.clone()).with_reason(message),
        );
    }
    let mut outputs = Vec::new();
    for output in &result.outputs {
        match output.kind {
            ValueKind::Artifact | ValueKind::File => {
                let path = if output.kind == ValueKind::Artifact {
                    runtime
                        .grants()
                        .resolve(&output.value)
                        .map_err(|e| LinkError::internal(e.to_string()))?
                } else {
                    output.value.clone().into()
                };
                let mut c = Content::file(&path);
                c.owner = Some(ids::BOX.into());
                outputs.push(c);
            }
            ValueKind::Url => outputs.push(Content::url(&output.value)),
            ValueKind::Text => {
                let kind = link_type_of_output(&output.mime);
                let mut c = Content::text(&kind, &output.value);
                if kind.starts_with("structured/") {
                    c.data = serde_json::from_str(&output.value).ok();
                }
                outputs.push(c);
            }
        }
    }
    let data = (!result.metadata.is_empty()).then(|| json!(result.metadata));
    Ok(InvokeResult {
        outputs,
        message: result.message.clone(),
        data,
    })
}

/// Runs a Link request synchronously (one-shot mode and short resident calls).
pub fn run_blocking(
    runtime: &Arcade,
    request: &InvokeRequest,
    cancelled: &AtomicBool,
) -> Result<InvokeResult, LinkError> {
    if !LinkSettings::load(runtime).enabled {
        return Err(LinkError::denied(arcade_link::error::reason::DISABLED));
    }
    let tools = runtime.list_tools();
    let request = &pipeline_request(request.clone());
    if request.action == "box.pipelines" {
        return pipelines_result(runtime);
    }
    let (tool, options) = if request.action == "box.pipeline.run" {
        let mut cache = load_provider_cache(runtime).unwrap_or_default();
        let id = request
            .options
            .get("pipeline")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if let Some(p) = runtime
            .list_pipelines()
            .map_err(|e| LinkError::internal(e.to_string()))?
            .iter()
            .find(|p| p.id == id)
        {
            for node in &p.nodes {
                if let Some(tool) = tools.iter().find(|t| t.id == node.tool_id) {
                    cache.extend(probe_for(runtime, tool));
                }
            }
        }
        (
            resolve_pipeline(runtime, &tools, request, Some(&cache))?,
            Map::new(),
        )
    } else {
        resolve_action(&tools, request)?
    };
    if let Some(reason) = missing_provider(tool, Some(&probe_for(runtime, tool))) {
        return Err(LinkError::unavailable(reason));
    }
    let prepared = prepare(runtime, tool, options, &request.inputs)?;
    let outcome = runtime.run_tool_with_cancel(prepared.request.clone(), cancelled);
    prepared.release(runtime);
    let result =
        outcome.map_err(|e| LinkError::internal(e.to_string()).with_reason(e.to_string()))?;
    result_to_link(runtime, &result)
}

/// One-shot mode (`--arcade-invoke`): runs tools without any UI.
pub struct OneshotHandler {
    pub runtime: Arc<Arcade>,
}

impl Handler for OneshotHandler {
    fn describe(&self) -> Vec<Action> {
        if !LinkSettings::load(&self.runtime).enabled {
            return Vec::new();
        }
        let mut all = actions(
            &self.runtime.list_tools(),
            load_provider_cache(&self.runtime).as_ref(),
        );
        all.extend(pipeline_actions(
            &self.runtime,
            load_provider_cache(&self.runtime).as_ref(),
        ));
        all
    }

    fn invoke(&self, request: InvokeRequest, ctx: &InvokeContext) -> Result<Reply, LinkError> {
        let request = pipeline_request(request);
        if request.action == "box.open" {
            return Err(LinkError::unavailable("Arcade Box isn't running"));
        }
        if request.action == ANSWER_ACTION {
            return answer(&request).map(Reply::Done);
        }
        if request.action == "box.pipeline.run" {
            let id = request
                .options
                .get("pipeline")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if self
                .runtime
                .list_pipelines()
                .map_err(|e| LinkError::internal(e.to_string()))?
                .iter()
                .find(|p| p.id == id)
                .is_some_and(|p| {
                    p.validate(&self.runtime)
                        .ok()
                        .and_then(|order| {
                            order.first().and_then(|n| n.describe(&self.runtime).ok())
                        })
                        .is_some_and(|info| info.interactive)
                })
            {
                return Err(LinkError::denied(
                    "An interactive pipeline needs the resident Arcade Box",
                ));
            }
        }
        let job = ctx.start_job();
        let ticket = job.ticket();
        job.progress(None, "Running in Arcade Box");
        job.finish(run_blocking(
            &self.runtime,
            &request,
            &AtomicBool::new(false),
        ));
        Ok(Reply::Job(ticket))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cards() -> Vec<Action> {
        let catalog = crate::catalog::builtin_catalog().unwrap();
        // Everything available, so the cards are what a fully set-up Box publishes.
        let cache: ProviderCache = PROBED
            .iter()
            .chain(["ocr.lens"].iter())
            .map(|id| {
                (
                    id.to_string(),
                    ProviderState {
                        available: true,
                        reason: None,
                    },
                )
            })
            .collect();
        actions(&catalog.tools, Some(&cache))
    }

    fn card<'a>(cards: &'a [Action], id: &str) -> &'a Action {
        cards
            .iter()
            .find(|a| a.id == id)
            .unwrap_or_else(|| panic!("no card {id}"))
    }

    #[test]
    fn every_card_reads_back_whole_through_link_with_its_form_and_a_rank() {
        let catalog = crate::catalog::builtin_catalog().unwrap();
        let cards = cards();
        for action in cards.iter().filter(|a| a.id.starts_with("box:")) {
            // Link reads a malformed optional field as absent: a form that didn't convert would vanish here.
            let read: Action =
                serde_json::from_value(serde_json::to_value(action).unwrap()).unwrap();
            assert_eq!(
                &read, action,
                "{} changes on the way through Link",
                action.id
            );
            let tool_id = action.id["box:".len()..].split('#').next().unwrap();
            let tool = catalog.tools.iter().find(|t| t.id == tool_id).unwrap();
            assert_eq!(
                read.options.is_some(),
                tool.ui.is_some(),
                "{}: form",
                action.id
            );
            // Every tool that takes something is ranked for each type it takes (not only the featured ones).
            assert_eq!(
                read.rank.len(),
                read.accepts.len(),
                "{}: rank {:?}",
                action.id,
                read.rank
            );
            assert!(read.output.is_some(), "{}: output", action.id);
        }
        assert!(cards.iter().filter(|a| a.id.starts_with("box:")).count() > 80);
    }

    /// Tools Box keeps to itself, and why.
    const KEPT_IN_BOX: &[(&str, &str)] = &[
        ("arcade.screen.screenshot", "owns a live screen picker"),
        ("arcade.screen.recorder", "owns a live screen picker"),
        ("arcade.screen.ocr", "owns a live screen picker"),
        ("arcade.screen.qr", "owns a live screen picker"),
        ("arcade.screen.color", "owns a live screen picker"),
        ("arcade.screen.ruler", "owns a live screen picker"),
        ("arcade.screen.pin", "owns a live screen picker"),
        (
            "arcade.system.clipboard-history",
            "your private clipboard store, opted into in Box",
        ),
        (
            "arcade.system.paste-plain",
            "pastes into the app that was in front of Box",
        ),
    ];

    #[test]
    fn every_new_tool_reaches_other_apps_unless_listed_here() {
        // Box builds its Link actions from its catalog when it starts, so a new tool appears in Find, Wheel, file
        // menus and the browser extension without their releasing anything. A tool whose inputs other apps can't
        // send is dropped quietly, so each one Box keeps to itself is named here: adding a tool fails this test
        // until it is either offered or listed with its reason.
        let catalog = crate::catalog::builtin_catalog().unwrap();
        let offered: std::collections::BTreeSet<String> = cards()
            .iter()
            .filter_map(|a| a.id.strip_prefix("box:"))
            .map(|id| id.split('#').next().unwrap().to_string())
            .collect();
        let kept: std::collections::BTreeSet<&str> = catalog
            .tools
            .iter()
            .filter(|t| t.status == ImplementationStatus::Implemented && !offered.contains(&t.id))
            .map(|t| t.id.as_str())
            .collect();
        let expected: std::collections::BTreeSet<&str> =
            KEPT_IN_BOX.iter().map(|(id, _)| *id).collect();
        assert_eq!(
            kept, expected,
            "a tool other apps don't get must be listed in KEPT_IN_BOX with its reason (or made shareable)"
        );
    }

    #[test]
    fn media_link_tools_are_offered_on_browser_video_and_audio() {
        use arcade_link::manifest::surface;
        let cards = cards();
        for (id, audio) in [
            ("box:arcade.web.downloader", true),
            ("box:arcade.web.transcript", true),
            ("box:arcade.web.thumbnail", false),
        ] {
            let action = card(&cards, id);
            let surfaces = action.surfaces();
            assert!(
                surfaces.contains(&surface::BROWSER_VIDEO),
                "{id}: {surfaces:?}"
            );
            assert_eq!(
                surfaces.contains(&surface::BROWSER_AUDIO),
                audio,
                "{id}: {surfaces:?}"
            );
            // The link and page entries stay.
            assert!(
                surfaces.contains(&surface::BROWSER_LINK),
                "{id}: {surfaces:?}"
            );
            assert!(surfaces.contains(&surface::PALETTE), "{id}: {surfaces:?}");
        }
        // Presets carry the same surfaces as their tool.
        for action in cards
            .iter()
            .filter(|a| a.id.starts_with("box:arcade.web.downloader#"))
        {
            assert!(
                action.surfaces().contains(&surface::BROWSER_VIDEO),
                "{}",
                action.id
            );
        }
        assert!(card(&cards, "box:arcade.web.snapshot").surfaces.is_empty());
    }

    #[test]
    fn a_preset_runs_in_one_click_with_its_options_as_the_form_defaults() {
        let cards = cards();
        let webp = card(&cards, "box:arcade.image.convert#webp");
        assert!(webp.is_one_click());
        let defaults: BTreeMap<_, _> = webp
            .options
            .as_ref()
            .unwrap()
            .controls
            .iter()
            .map(|c| (c.key.as_str(), c.default.clone()))
            .collect();
        assert_eq!(defaults["format"], Some(json!("webp")));
        let png = card(&cards, "box:arcade.image.convert#png");
        assert_eq!(
            png.options
                .as_ref()
                .unwrap()
                .controls
                .iter()
                .find(|c| c.key == "format")
                .unwrap()
                .default,
            Some(json!("png"))
        );
        // The tool itself opens its form; a featured preset outranks it.
        let form = card(&cards, "box:arcade.image.convert");
        assert!(!form.is_one_click());
        assert!(webp.rank_for("file/image") > form.rank_for("file/image"));
        assert_eq!(webp.requires, ["engine:libvips"]);
        assert_eq!(webp.output.as_deref(), Some("beside"));
        assert!(webp.keywords.iter().any(|k| k == "heic to jpg"));
    }

    #[test]
    fn cards_name_exact_types_engines_jobs_and_where_results_go() {
        let cards = cards();
        assert!(
            card(&cards, "box:arcade.video.subtitles")
                .accepts
                .iter()
                .any(|t| t == "file/subtitle")
        );
        assert!(
            card(&cards, "box:arcade.text.csv")
                .accepts
                .iter()
                .any(|t| t == "file/csv")
        );
        assert!(
            card(&cards, "box:arcade.text.csv")
                .accepts
                .iter()
                .any(|t| t == "file/json")
        );
        assert!(
            card(&cards, "box:arcade.image.convert")
                .accepts
                .iter()
                .any(|t| t == "file/svg")
        );
        assert_eq!(
            card(&cards, "box:arcade.web.downloader").output.as_deref(),
            Some("downloads")
        );
        assert_eq!(
            card(&cards, "box:arcade.text.statistics").output.as_deref(),
            Some("none")
        );
        assert_eq!(
            card(&cards, "box:arcade.video.compress").requires,
            ["engine:ffmpeg"]
        );
        // Lens reads text for Box, so image OCR needs no engine; a PDF's text layer needs Tesseract.
        let ocr = card(&cards, "box:arcade.image.ocr");
        assert!(ocr.requires.is_empty());
        assert_eq!(ocr.job.as_deref(), Some("image.read-text"));
        assert_eq!(
            card(&cards, "box:arcade.pdf.ocr").requires,
            ["engine:tesseract", "engine:poppler", "engine:qpdf"]
        );
        assert_eq!(card(&cards, "box:arcade.pdf.merge").max_items, Some(128));
    }

    #[test]
    fn startup_keeps_available_providers_without_reprobing() {
        // An id cached as available is kept as is (probing it would run the
        // tool); the reason text proves it wasn't re-checked.
        let mut previous = ProviderCache::new();
        let kept = ProviderState {
            available: true,
            reason: Some("cached".into()),
        };
        previous.insert("pdf.ghostscript".into(), kept.clone());
        let cache = probe_missing_providers(&previous);
        assert_eq!(cache.get("pdf.ghostscript"), Some(&kept));
        assert!(PROBED.iter().all(|id| cache.contains_key(*id)));
    }

    #[test]
    fn an_unreadable_disabled_peers_value_is_kept_until_the_person_changes_it() {
        let (_dir, runtime) = runtime();
        let garbage = r#"{"newer":["arcade.clipboard"]}"#;
        runtime
            .storage()
            .set_setting(SETTING_DISABLED_PEERS, garbage)
            .unwrap();
        let mut settings = LinkSettings::load(&runtime);
        assert!(settings.disabled_peers.is_empty());
        // Turning the whole feature off rewrites the other setting, not the list.
        settings.enabled = false;
        settings.save(&runtime).unwrap();
        assert_eq!(
            runtime
                .storage()
                .setting(SETTING_DISABLED_PEERS)
                .unwrap()
                .as_deref(),
            Some(garbage)
        );
        assert!(!LinkSettings::load(&runtime).enabled);
        // Turning an app off is the person's change: it replaces the value.
        settings.disabled_peers = vec!["arcade.clipboard".into()];
        settings.save(&runtime).unwrap();
        assert_eq!(
            LinkSettings::load(&runtime).disabled_peers,
            vec!["arcade.clipboard".to_string()]
        );
    }

    fn runtime() -> (tempfile::TempDir, Arcade) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = Arcade::open(&dir.path().join("arcade.sqlite3")).unwrap();
        (dir, runtime)
    }

    #[test]
    fn presets_become_actions_and_screen_tools_stay_in_box() {
        let (_dir, runtime) = runtime();
        let tools = runtime.list_tools();
        let all = actions(&tools, Some(&ProviderCache::new()));
        let webp = all
            .iter()
            .find(|a| a.id == "box:arcade.image.convert#webp")
            .unwrap();
        assert_eq!(webp.title, "Convert to WebP");
        assert_eq!(webp.preset.as_deref(), Some("webp"));
        assert_eq!(webp.featured_for, vec!["file/image".to_string()]);
        assert!(webp.accepts.contains(&"file/image".to_string()));
        // vips isn't in the (empty) cache: shown as unavailable, with a reason.
        assert!(!webp.available && webp.reason.is_some());
        assert!(all.iter().any(|a| a.id == "box.open" && a.interactive));
        let quick = all
            .iter()
            .find(|a| a.id == ANSWER_ACTION)
            .expect("the quick answer is on the card");
        assert!(quick.is_live(), "{quick:?}");
        assert!(
            !quick
                .surfaces()
                .iter()
                .any(|s| arcade_link::manifest::surface::ALL.contains(s)),
            "kept out of menus: {:?}",
            quick.surfaces()
        );
        assert!(!all.iter().any(|a| a.id.starts_with("box:arcade.screen.")));
        let json = all
            .iter()
            .find(|a| a.id == "box:arcade.text.structured#format-json")
            .unwrap();
        assert!(json.available, "built-in tools need no provider");
    }

    #[test]
    fn text_presets_run_and_paths_are_granted_for_the_job_only() {
        let (dir, runtime) = runtime();
        let request = InvokeRequest::new("box:arcade.text.structured", "arcade.test")
            .preset(Some("format-json"))
            .input(Content::plain("{\"a\":1}"));
        let r = run_blocking(&runtime, &request, &AtomicBool::new(false)).unwrap();
        assert!(
            r.outputs[0]
                .text
                .as_deref()
                .unwrap()
                .contains("\n  \"a\": 1")
        );

        let file = dir.path().join("notes.txt");
        std::fs::write(&file, "x").unwrap();
        let tools = runtime.list_tools();
        let tool = tools
            .iter()
            .find(|t| t.id == "arcade.developer.hash")
            .unwrap();
        if link_accepts(tool).iter().any(|a| a.starts_with("file/")) {
            let prepared = prepare(&runtime, tool, Map::new(), &[Content::file(&file)]).unwrap();
            let token = prepared.request.inputs[0].value.clone();
            assert!(runtime.grants().resolve(&token).is_ok());
            prepared.release(&runtime);
            assert!(
                runtime.grants().resolve(&token).is_err(),
                "the grant ends with the job"
            );
        }
        let wrong = InvokeRequest::new("box:arcade.image.convert", "arcade.test")
            .preset(Some("webp"))
            .input(Content::plain("not an image"));
        let tools = runtime.list_tools();
        let (tool, options) = resolve_action(&tools, &wrong).unwrap();
        assert_eq!(
            prepare(&runtime, tool, options, &wrong.inputs)
                .err()
                .unwrap()
                .code,
            arcade_link::ErrorCode::UnsupportedInput
        );
    }

    #[test]
    fn unknown_options_are_dropped() {
        let (_dir, runtime) = runtime();
        let tools = runtime.list_tools();
        let req = InvokeRequest::new("box:arcade.image.convert#png", "t")
            .options(json!({"quality": 50, "evil": "x"}));
        let (_, options) = resolve_action(&tools, &req).unwrap();
        assert_eq!(options.get("format"), Some(&json!("png")));
        assert_eq!(options.get("quality"), Some(&json!(50)));
        assert!(!options.contains_key("evil"));
    }

    #[test]
    fn delegated_image_grants_are_revoked_on_success_and_rejected_input() {
        let (dir, runtime) = runtime();
        let path = dir.path().join("outside.png");
        image::RgbImage::new(2, 2).save(&path).unwrap();
        let tools = runtime.list_tools();
        let tool = tools
            .iter()
            .find(|t| t.id == "arcade.image.convert")
            .unwrap();
        let prepared = prepare(&runtime, tool, Map::new(), &[Content::file(&path)]).unwrap();
        let token = prepared.request.inputs[0].value.clone();
        // Grants hold canonical paths (macOS: /var is /private/var).
        assert_eq!(
            runtime.grants().resolve(&token).unwrap(),
            path.canonicalize().unwrap()
        );
        prepared.release(&runtime);
        assert!(runtime.grants().resolve(&token).is_err());
        assert!(
            prepare(
                &runtime,
                tool,
                Map::new(),
                &[Content::file(&path), Content::plain("wrong")]
            )
            .is_err()
        );
    }

    #[test]
    fn flows_with_logic_blocks_are_offered_to_other_apps() {
        // If, Save and the other logic blocks aren't catalog tools; a flow that uses them must still be an action
        // (it once panicked looking them up) and never advertise their "*" output as a content type.
        let (_dir, runtime) = runtime();
        let folder = tempfile::tempdir().unwrap();
        runtime.save_pipeline(serde_json::from_value(json!({
            "id": "urgent", "name": "Shout urgent notes", "version": 1,
            "nodes": [
                {"id":"check", "toolId":"flow.if", "inputs":[{"kind":"external", "index":0}],
                 "options":{"test":{"field":"text","op":"contains","value":"urgent"}}},
                {"id":"upper", "toolId":"arcade.text.case", "inputs":[{"kind":"node", "nodeId":"check", "outputIndex":0}],
                 "options":{"mode":"upper"}},
                {"id":"keep", "toolId":"flow.save", "inputs":[{"kind":"node", "nodeId":"upper", "outputIndex":0}],
                 "options":{"folder": folder.path()}}
            ], "outputNodes":["keep"]
        })).unwrap()).unwrap();
        let offer = pipelines(&runtime, Some(&ProviderCache::new()))
            .unwrap()
            .into_iter()
            .find(|p| p.id == "urgent")
            .expect("the flow is offered");
        assert_eq!(offer.accepts, vec!["text/plain"]);
        assert!(offer.produces.is_empty(), "{:?}", offer.produces);
        let actions = pipeline_actions(&runtime, Some(&ProviderCache::new()));
        let own = actions
            .iter()
            .find(|a| a.id == "box.pipeline:urgent")
            .expect("its own action");
        assert!(own.produces.iter().all(|p| p != "*"));
        assert!(own.accepts.iter().all(|p| p != "*"));
    }

    #[test]
    fn saved_pipeline_contract_runs_and_reports_node_effects() {
        let (_dir, runtime) = runtime();
        runtime.save_pipeline(serde_json::from_value(json!({
            "id": "upper-clean", "name": "Upper and clean", "version": 1,
            "nodes": [
                {"id":"upper", "toolId":"arcade.text.case", "inputs":[{"kind":"external", "index":0}], "options":{"mode":"upper"}},
                {"id":"clean", "toolId":"arcade.text.clean", "inputs":[{"kind":"node", "nodeId":"upper", "outputIndex":0}], "options":{"trim":true}}
            ], "outputNodes":["clean"]
        })).unwrap()).unwrap();
        let offer = pipelines(&runtime, Some(&ProviderCache::new()))
            .unwrap()
            .remove(0);
        assert_eq!(
            json!(offer),
            json!({"id":"upper-clean", "name":"Upper and clean", "version":1,
            "accepts":["text/plain"], "produces":["text/plain"], "effects":[], "interactive":false})
        );
        let list = run_blocking(
            &runtime,
            &InvokeRequest::new("box.pipelines", "t"),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(list.outputs[0].kind, "structured/pipelines");
        assert!(list.outputs[0].data.as_ref().unwrap().is_array());
        let request = InvokeRequest::new("box.pipeline.run", "t")
            .options(json!({"pipeline":"upper-clean"}))
            .input(Content::plain("  hello  "));
        let result = run_blocking(&runtime, &request, &AtomicBool::new(false)).unwrap();
        assert_eq!(result.outputs[0].text.as_deref(), Some("HELLO"));
        assert!(run_blocking(&runtime, &request, &AtomicBool::new(true)).is_err());
        assert!(
            run_blocking(
                &runtime,
                &InvokeRequest::new("box.pipeline.run", "t").preset(Some("upper-clean")),
                &AtomicBool::new(false)
            )
            .is_err()
        );
        assert!(
            run_blocking(
                &runtime,
                &InvokeRequest::new("box.pipeline.run", "t").options(json!({"pipeline":"missing"})),
                &AtomicBool::new(false)
            )
            .is_err()
        );

        runtime.save_pipeline(serde_json::from_value(json!({
            "id":"image-webp", "name":"WebP image", "version":1,
            "nodes":[{"id":"convert", "toolId":"arcade.image.convert", "inputs":[{"kind":"external", "index":0}], "options":{"format":"webp"}}],
            "outputNodes":["convert"]
        })).unwrap()).unwrap();
        assert_eq!(
            pipelines(&runtime, Some(&ProviderCache::new()))
                .unwrap()
                .len(),
            1,
            "missing providers aren't offered"
        );
        let mut cache = ProviderCache::new();
        cache.insert("image.vips".into(), state(true, ""));
        let offer = pipelines(&runtime, Some(&cache))
            .unwrap()
            .into_iter()
            .find(|p| p.id == "image-webp")
            .unwrap();
        assert_eq!(offer.effects, vec!["writes-files"]);
        let all = pipeline_actions(&runtime, Some(&cache));
        assert!(all[1].effects.contains(&"writes-files".into()));
        // Each runnable pipeline is its own action too, and runs as `box.pipeline.run`.
        let own = all
            .iter()
            .find(|a| a.id == "box.pipeline:image-webp")
            .expect("the pipeline's own action");
        assert_eq!(own.title, offer.name);
        assert_eq!(own.accepts, offer.accepts);
        assert_eq!(own.group.as_deref(), Some("Pipelines"));
        // Only the per-pipeline actions reach menus; the list and the generic runner are offered nowhere.
        for generic in &all[..2] {
            for surface in [
                "file-menu",
                "palette",
                "browser-selection",
                "browser-download",
            ] {
                assert!(!generic.on_surface(surface), "{} on {surface}", generic.id);
            }
        }
        assert!(own.on_surface("file-menu") && own.on_surface("palette"));
        let routed = pipeline_request(
            InvokeRequest::new("box.pipeline:image-webp", "t").options(json!({"x": 1})),
        );
        assert_eq!(routed.action, "box.pipeline.run");
        assert_eq!(routed.options, json!({"x": 1, "pipeline": "image-webp"}));
        assert_eq!(
            pipeline_request(InvokeRequest::new("box:arcade.image.convert", "t")).action,
            "box:arcade.image.convert"
        );
        runtime.delete_pipeline("upper-clean").unwrap();
        runtime.delete_pipeline("image-webp").unwrap();
        assert!(!pipeline_actions(&runtime, Some(&cache))[1].available);
    }
}
