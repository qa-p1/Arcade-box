//! Flows that start when another Arcade app announces something (Link `app.event`), such as Lens capturing text
//! or Shelf getting a file. One listener per app, alive while a flow that is on waits for that app; it
//! reconnects when the app starts again.

use crate::flows::{FlowSettings, Trigger};
use arcade_contract::ToolValue;
use arcade_core::Arcade;
use arcade_link::{Locations, client::Client, error::ErrorCode, wire::method};
use std::{
    collections::HashSet,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tauri::Manager;

/// (flow id, app id, event id) for every flow that is on and waits for another app.
fn wanted() -> &'static Mutex<Vec<(String, String, String)>> {
    static WANTED: OnceLock<Mutex<Vec<(String, String, String)>>> = OnceLock::new();
    WANTED.get_or_init(Mutex::default)
}

/// Apps with a listener running.
fn listening() -> &'static Mutex<HashSet<String>> {
    static LISTENING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    LISTENING.get_or_init(Mutex::default)
}

/// Follows the flows that are on: starts a listener for each app one of them waits for. A listener whose app
/// no flow waits for any more stops by itself.
pub(crate) fn follow(app: &tauri::AppHandle, flows: &[(String, FlowSettings)]) {
    let list: Vec<(String, String, String)> = flows
        .iter()
        .filter_map(|(id, flow)| match &flow.trigger {
            Trigger::AppEvent { app, event, .. } => Some((id.clone(), app.clone(), event.clone())),
            _ => None,
        })
        .collect();
    let apps: HashSet<String> = list.iter().map(|(_, app, _)| app.clone()).collect();
    *wanted().lock().unwrap_or_else(|e| e.into_inner()) = list;
    let mut running = listening().lock().unwrap_or_else(|e| e.into_inner());
    for app_id in apps {
        if running.insert(app_id.clone()) {
            let handle = app.clone();
            let listener = app_id.clone();
            let started = std::thread::Builder::new()
                .name(format!("arcade-flow-events-{app_id}"))
                .spawn(move || listen(handle, listener));
            if started.is_err() {
                // Tried again at the next reload.
                running.remove(&app_id);
            }
        }
    }
}

fn still_wanted(app_id: &str) -> bool {
    let wanted = wanted()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|(_, app, _)| app == app_id);
    if !wanted {
        listening()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(app_id);
    }
    wanted
}

fn listen(handle: tauri::AppHandle, app_id: String) {
    let me = arcade_core::link::consumer::me();
    while still_wanted(&app_id) {
        let Ok(mut client) = Client::connect(&Locations::discover(), &app_id, &me) else {
            // Not running: look again in a while, in short steps so switching the flow off is quick.
            for _ in 0..10 {
                std::thread::sleep(Duration::from_secs(1));
                if !still_wanted(&app_id) {
                    return;
                }
            }
            continue;
        };
        if client.subscribe(&[method::APP_EVENT]).is_err() {
            std::thread::sleep(Duration::from_secs(10));
            continue;
        }
        loop {
            if !still_wanted(&app_id) {
                return;
            }
            match client.next_notification(Some(Duration::from_secs(2))) {
                Ok(message) if message.method.as_deref() == Some(method::APP_EVENT) => {
                    let params = message.params();
                    if params["app"].as_str() == Some(app_id.as_str())
                        && let Some(event) = params["event"].as_str()
                    {
                        deliver(&handle, &app_id, event, &params["data"]);
                    }
                }
                Ok(_) => {}
                Err(error) if error.code == ErrorCode::Timeout => {}
                // The app closed: wait for it to start again.
                Err(_) => break,
            }
        }
    }
}

/// Starts every flow waiting for `event` from `app_id`, with what the event made as its input.
fn deliver(handle: &tauri::AppHandle, app_id: &str, event: &str, data: &serde_json::Value) {
    let flows: Vec<String> = wanted()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|(_, app, wanted_event)| app == app_id && wanted_event == event)
        .map(|(id, _, _)| id.clone())
        .collect();
    if flows.is_empty() {
        return;
    }
    let Some(runtime) = handle.try_state::<Arc<Arcade>>() else {
        return;
    };
    let inputs = inputs(&runtime, data);
    for id in flows {
        crate::flows::start_run(handle, id, inputs.clone(), "app-event");
    }
}

/// An event's `data` as flow inputs: its files (granted like files Box was given), else its link or text.
fn inputs(runtime: &Arcade, data: &serde_json::Value) -> Vec<ToolValue> {
    let files: Vec<ToolValue> = data["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .take(64)
        .filter_map(|path| runtime.grants().grant(std::path::Path::new(path)).ok())
        .map(|file| file.as_tool_value())
        .collect();
    if !files.is_empty() {
        return files;
    }
    if let Some(url) = data["url"].as_str() {
        return vec![ToolValue {
            kind: arcade_contract::ValueKind::Url,
            ..ToolValue::text(url, "text/uri-list")
        }];
    }
    match data["text"].as_str() {
        Some(text) if text.len() <= 1024 * 1024 => vec![ToolValue::text(text, "text/plain")],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_gives_its_files_first_then_its_link_or_text() {
        let runtime = Arcade::in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shot.png");
        std::fs::write(&file, b"png").unwrap();
        let from_files = inputs(
            &runtime,
            &serde_json::json!({"files": [file.to_string_lossy()], "text": "ignored"}),
        );
        assert_eq!(from_files.len(), 1);
        assert_eq!(from_files[0].kind, arcade_contract::ValueKind::Artifact);
        let text = inputs(&runtime, &serde_json::json!({"text": "hello"}));
        assert_eq!(text[0].value, "hello");
        assert!(inputs(&runtime, &serde_json::json!({})).is_empty());
    }
}

/// One thing another app announces, for the flow editor's "When another app…" trigger.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AvailableEvent {
    app: String,
    app_name: String,
    event: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    gives: Option<String>,
}

/// The events of the connected apps, from their Link manifests.
#[tauri::command(async)]
pub(crate) fn available_app_events(runtime: tauri::State<'_, Arc<Arcade>>) -> Vec<AvailableEvent> {
    let registry = arcade_core::link::consumer::registry(&runtime);
    registry.refresh();
    registry.with(|registry| {
        registry
            .apps()
            .iter()
            .filter(|manifest| manifest.id != arcade_link::ids::BOX)
            .flat_map(|manifest| {
                registry
                    .additions(&manifest.id)
                    .map(|additions| additions.events.clone())
                    .unwrap_or_default()
                    .into_iter()
                    .map(|event| AvailableEvent {
                        app: manifest.id.clone(),
                        app_name: manifest.name.clone(),
                        event: event.id,
                        title: event.title,
                        gives: event.gives,
                    })
            })
            .collect()
    })
}
