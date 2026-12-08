//! Arcade Control took over three Box tools: Process Finder, System Information and Folder Size Analyzer.
//! Box keeps their names in its search. When Control is installed, running one from Box opens Control over Link
//! ([`open_request`], [`open`]), and Flows read the process list and system information from Control's headless
//! actions ([`headless`]). Without Control, or when it can't answer, Box's own tools run. Duplicate Finder stays in Box.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

use arcade_contract::{ResultStatus, ToolRequest, ToolResult, ToolValue, ValueKind};
use arcade_link::{Content, InvokeRequest, InvokeResult};
use serde_json::{Value, json};

use crate::Arcade;
use crate::link::consumer;

/// Arcade Control's Link id (`arcade_link::ids::CONTROL` from Link 1.3).
pub const CONTROL: &str = "arcade.control";

fn text_input(request: &ToolRequest) -> Option<String> {
    request
        .inputs
        .iter()
        .find(|input| input.kind == ValueKind::Text && input.mime.starts_with("text/"))
        .map(|input| input.value.trim().to_string())
        .filter(|text| !text.is_empty())
}

/// The Control window a tool run from Box opens instead, if Control is installed and offers it.
pub fn open_request(runtime: &Arcade, request: &ToolRequest) -> Option<InvokeRequest> {
    let invoke = match request.tool_id.as_str() {
        "arcade.system.process" => {
            let mut invoke = InvokeRequest::new("control.processes", arcade_link::ids::BOX);
            if let Some(query) = text_input(request) {
                invoke.inputs.push(Content::text("text/plain", query));
            }
            invoke
        }
        "arcade.system.system-info" => InvokeRequest::new("control.show", arcade_link::ids::BOX)
            .options(json!({"page": "system"})),
        "arcade.files.sizes" => {
            // One folder: Control's Storage opens at it. Several: Box's own analyzer sums them.
            let [input] = request.inputs.as_slice() else {
                return None;
            };
            if input.kind != ValueKind::Artifact || input.mime != "folder/reference" {
                return None;
            }
            let path = runtime.grants().input_directory_path(&input.value)?;
            let mut invoke = InvokeRequest::new("control.storage", arcade_link::ids::BOX);
            invoke.inputs.push(Content::file(&path));
            invoke
        }
        _ => return None,
    };
    consumer::peer_action(runtime, CONTROL, &invoke.action)?;
    Some(invoke)
}

/// Opens Control for a tool run from Box; the result says where it went.
pub fn open(
    runtime: &Arcade,
    tool_id: &str,
    request: InvokeRequest,
    cancelled: &AtomicBool,
) -> Result<ToolResult, String> {
    consumer::invoke(runtime, CONTROL, request, cancelled)
        .map_err(|error| error.user_message("Arcade Control"))?;
    Ok(ToolResult {
        tool_id: tool_id.into(),
        status: ResultStatus::Success,
        outputs: vec![],
        message: Some("Opened in Arcade Control".into()),
        warnings: vec![],
        metadata: BTreeMap::from([
            ("handedOver".into(), json!(true)),
            ("handedTo".into(), json!(CONTROL)),
        ]),
    })
}

/// The headless Control action behind a Box tool in Flows, and the output type Box gives.
fn headless_action(tool_id: &str) -> Option<(&'static str, &'static str)> {
    match tool_id {
        "arcade.system.process" => Some(("control.process-list", "structured/process-list")),
        "arcade.system.system-info" => Some(("control.sysinfo", "structured/system-info")),
        _ => None,
    }
}

/// Process Finder and System Information from Control's headless actions (the same JSON shape), or `None` to run
/// Box's own: Control isn't installed, is switched off in Link settings, or didn't answer.
pub fn headless(
    runtime: &Arcade,
    request: &ToolRequest,
    cancelled: &AtomicBool,
) -> Option<ToolResult> {
    let (action, mime) = headless_action(&request.tool_id)?;
    consumer::peer_action(runtime, CONTROL, action)?;
    let mut invoke = InvokeRequest::new(action, arcade_link::ids::BOX);
    if action == "control.process-list" {
        if let Some(query) = text_input(request) {
            invoke.inputs.push(Content::text("text/plain", query));
        }
    }
    let result = consumer::invoke(runtime, CONTROL, invoke, cancelled).ok()?;
    to_tool_result(&request.tool_id, mime, &result)
}

/// Control's JSON as Box's structured output.
fn to_tool_result(tool_id: &str, mime: &str, result: &InvokeResult) -> Option<ToolResult> {
    let data: Value = match &result.data {
        Some(data) => data.clone(),
        None => serde_json::from_str(result.outputs.first()?.text.as_deref()?).ok()?,
    };
    if !data.is_object() {
        return None;
    }
    Some(ToolResult {
        tool_id: tool_id.into(),
        status: ResultStatus::Success,
        outputs: vec![ToolValue::text(
            serde_json::to_string_pretty(&data).ok()?,
            mime,
        )],
        message: None,
        warnings: vec![],
        metadata: BTreeMap::from([("providedBy".into(), json!(CONTROL))]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime_with_control(actions: &[&str]) -> (tempfile::TempDir, Arcade) {
        let dir = tempfile::tempdir().unwrap();
        let locations = arcade_link::Locations::under(dir.path());
        let runtime = Arcade::in_memory().unwrap();
        let mut manifest = arcade_link::Manifest::new(
            CONTROL,
            "1.0.0",
            std::env::current_exe().unwrap().to_str().unwrap(),
        );
        for id in actions {
            let action = match *id {
                "control.processes" => arcade_link::Action::new(id, "Show running apps", "open")
                    .accepts(&["text/plain"])
                    .interactive(true),
                "control.show" => arcade_link::Action::new(id, "Show apps", "open")
                    .accepts(&["text/plain"])
                    .interactive(true),
                "control.storage" => arcade_link::Action::new(id, "Show folder sizes", "open")
                    .accepts(&["folder/reference"])
                    .interactive(true),
                _ => arcade_link::Action::new(id, "Inspect", "inspect")
                    .accepts(&["text/plain"])
                    .produces(&["application/json"]),
            };
            manifest.actions.push(action);
        }
        arcade_link::manifest::write_manifest(&locations, &manifest).unwrap();
        runtime
            .link_registry
            .set(arcade_link::SharedRegistry::load(&locations))
            .ok()
            .unwrap();
        (dir, runtime)
    }

    fn request(tool_id: &str, inputs: Vec<ToolValue>) -> ToolRequest {
        ToolRequest {
            tool_id: tool_id.into(),
            inputs,
            options: Value::Null,
        }
    }

    #[test]
    fn without_control_box_runs_its_own_tools() {
        let runtime = Arcade::in_memory().unwrap();
        let (_dir, other) = runtime_with_control(&["control.updates"]);
        for runtime in [&runtime, &other] {
            for tool in ["arcade.system.process", "arcade.system.system-info"] {
                assert!(
                    open_request(runtime, &request(tool, vec![])).is_none(),
                    "{tool}"
                );
                assert!(
                    headless(runtime, &request(tool, vec![]), &AtomicBool::new(false)).is_none(),
                    "{tool}"
                );
            }
        }
    }

    #[test]
    fn tools_open_the_matching_control_window() {
        let (_dir, runtime) =
            runtime_with_control(&["control.processes", "control.show", "control.storage"]);
        let processes = open_request(
            &runtime,
            &request(
                "arcade.system.process",
                vec![ToolValue::text("firefox", "text/plain")],
            ),
        )
        .unwrap();
        assert_eq!(processes.action, "control.processes");
        assert_eq!(processes.inputs[0].text.as_deref(), Some("firefox"));
        assert_eq!(
            open_request(&runtime, &request("arcade.system.process", vec![]))
                .unwrap()
                .inputs
                .len(),
            0
        );
        let system = open_request(&runtime, &request("arcade.system.system-info", vec![])).unwrap();
        assert_eq!(system.action, "control.show");
        assert_eq!(system.options["page"], "system");

        let folder = tempfile::tempdir().unwrap();
        let grant = runtime
            .grants()
            .grant_input_directory(folder.path())
            .unwrap();
        let sizes = open_request(
            &runtime,
            &request(
                "arcade.files.sizes",
                vec![ToolValue {
                    kind: ValueKind::Artifact,
                    value: grant.token,
                    mime: "folder/reference".into(),
                }],
            ),
        )
        .unwrap();
        assert_eq!(sizes.action, "control.storage");
        assert_eq!(sizes.inputs[0].kind, "folder/reference");
        // Duplicate Finder stays in Box.
        assert!(open_request(&runtime, &request("arcade.files.duplicates", vec![])).is_none());
    }

    #[test]
    fn control_json_becomes_box_structured_output() {
        let data = json!({"query": null, "totalMatches": 1, "listedCount": 1, "truncated": false,
            "processes": [{"pid": 7, "name": "x", "memoryBytes": 1}], "limitations": []});
        let mut result = InvokeResult::message("Processes");
        result.data = Some(data.clone());
        let tool =
            to_tool_result("arcade.system.process", "structured/process-list", &result).unwrap();
        assert_eq!(tool.outputs[0].mime, "structured/process-list");
        assert_eq!(
            serde_json::from_str::<Value>(&tool.outputs[0].value).unwrap(),
            data
        );
        let mut text_only = InvokeResult::message("System information");
        text_only.outputs = vec![Content::text(
            "application/json",
            r#"{"operatingSystem":{}}"#,
        )];
        assert!(
            to_tool_result(
                "arcade.system.system-info",
                "structured/system-info",
                &text_only
            )
            .is_some()
        );
        assert!(
            to_tool_result(
                "arcade.system.system-info",
                "structured/system-info",
                &InvokeResult::message("no")
            )
            .is_none()
        );
    }
}
