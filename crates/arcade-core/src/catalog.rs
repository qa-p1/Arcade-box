//! The built-in tool catalog and how a request is prepared against a tool's manifest: input types it accepts,
//! the form's defaults for omitted options, and options sent as numbers.

use crate::*;
use arcade_contract::{PrivacyClass, UiInputKind};

/// The built-in tool catalog, without opening any database (fast enough for
/// `arcade-box tools --json`, which other apps call).
pub fn builtin_catalog() -> Result<Catalog, CoreError> {
    load_catalog()
}

/// Tools whose result is a fresh draw or a running view, so a new one per keystroke would be wrong.
const NOT_LIVE: &[&str] = &["arcade.utility.random", "arcade.utility.timer"];

/// A quick tool: built in, works on this device, takes typed text or nothing, gives text back, and is not a
/// screen or system action. Its page shows the result as you type ([`Arcade::preview_tool`]); the Island's
/// `page-kind.ts` uses the same rule.
pub fn is_previewable(tool: &ToolManifest) -> bool {
    tool.id.starts_with("arcade.")
        && tool.status == ImplementationStatus::Implemented
        && tool.privacy_class == PrivacyClass::Local
        && tool
            .execution
            .get("runtime")
            .and_then(serde_json::Value::as_str)
            != Some("pipeline")
        && tool
            .ui
            .as_ref()
            .is_some_and(|ui| matches!(ui.input.kind, UiInputKind::None | UiInputKind::Text))
        && !tool.outputs.is_empty()
        && tool
            .outputs
            .iter()
            .all(|output| output.starts_with("text/") || output.starts_with("structured/"))
        && !matches!(tool.category.as_str(), "System" | "Screen & Capture")
        && !NOT_LIVE.contains(&tool.id.as_str())
}

pub(crate) fn load_catalog() -> Result<Catalog, CoreError> {
    let catalog: Catalog = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../catalog/tools.json"
    )))?;
    catalog.validate()?;
    Ok(catalog)
}

pub(crate) fn input_compatible(actual: &str, declared: &str) -> bool {
    let declared = declared.strip_suffix("[]").unwrap_or(declared);
    actual == declared
        || declared == "file/any" && actual.starts_with("file/")
        || declared == "file/media" && matches!(actual, "file/video" | "file/audio")
}

/// B-23: the CLI, Link and pipelines get the same defaults as the form. An
/// option the caller leaves out takes its control's catalog default when that
/// control would be shown, exactly as the UI serializes a fresh form
/// (`serializeStandardUiOptions`), so "compress" means the same everywhere.
pub(crate) fn fill_ui_defaults(manifest: &ToolManifest, options: &mut serde_json::Value) {
    fn as_ui_string(value: &serde_json::Value) -> String {
        match value {
            serde_json::Value::String(text) => text.clone(),
            serde_json::Value::Number(_) | serde_json::Value::Bool(_) => value.to_string(),
            _ => String::new(),
        }
    }
    let Some(ui) = manifest.ui.as_ref() else {
        return;
    };
    if options.is_null() {
        *options = serde_json::json!({});
    }
    let Some(map) = options.as_object_mut() else {
        return;
    };
    let current = |map: &serde_json::Map<String, serde_json::Value>, key: &str| {
        map.get(key).map(as_ui_string).or_else(|| {
            ui.controls
                .iter()
                .find(|control| control.key == key)
                .and_then(|control| control.default.as_ref().map(as_ui_string))
        })
    };
    let mut fills = Vec::new();
    for control in &ui.controls {
        let Some(default) = control.default.as_ref() else {
            continue;
        };
        if map.contains_key(&control.key) || as_ui_string(default).is_empty() {
            continue;
        }
        let visible = match &control.show_when {
            None => true,
            Some(condition) => {
                let value = current(map, &condition.key);
                match &condition.equals {
                    Some(expected) => value.as_deref() == Some(as_ui_string(expected).as_str()),
                    None => condition
                        .one_of
                        .iter()
                        .any(|expected| value.as_deref() == Some(as_ui_string(expected).as_str())),
                }
            }
        };
        if visible {
            fills.push((control.key.clone(), default.clone()));
        }
    }
    map.extend(fills);
}

/// A text, select or password option sent as a JSON number or boolean (`--option tabs=4` over Link, a script) is
/// the same value as its text; executors read these options as strings and would otherwise ignore it (U-1).
pub(crate) fn text_options_from_numbers(manifest: &ToolManifest, options: &mut serde_json::Value) {
    use arcade_contract::UiControlKind;
    let (Some(ui), Some(map)) = (manifest.ui.as_ref(), options.as_object_mut()) else {
        return;
    };
    for control in &ui.controls {
        if matches!(
            control.kind,
            UiControlKind::Text | UiControlKind::Select | UiControlKind::Password
        ) && let Some(value) = map.get_mut(&control.key)
            && (value.is_number() || value.is_boolean())
        {
            *value = serde_json::Value::String(value.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The same list as `the live tools are the ones arcade-core runs live` in the Island's page-kind test.
    #[test]
    fn live_tools_match_the_island() {
        let catalog = builtin_catalog().unwrap();
        let mut live: Vec<&str> = catalog
            .tools
            .iter()
            .filter(|tool| is_previewable(tool))
            .map(|tool| tool.id.as_str())
            .collect();
        live.sort_unstable();
        assert_eq!(
            live,
            [
                "arcade.convert.calculator",
                "arcade.convert.color",
                "arcade.convert.date-duration",
                "arcade.convert.loan",
                "arcade.convert.percentage",
                "arcade.convert.time-zone",
                "arcade.convert.units",
                "arcade.developer.cron",
                "arcade.developer.hash",
                "arcade.developer.identifier",
                "arcade.developer.jwt",
                "arcade.developer.regex",
                "arcade.security.password",
                "arcade.text.case",
                "arcade.text.clean",
                "arcade.text.diff",
                "arcade.text.extract",
                "arcade.text.json-query",
                "arcade.text.lorem",
                "arcade.text.statistics",
                "arcade.text.structured",
                "arcade.text.template",
                "arcade.utility.emoji",
            ]
        );
    }
}

#[cfg(test)]
mod preview_tests {
    use crate::*;
    use arcade_contract::{ToolRequest, ToolValue};

    #[test]
    fn a_live_result_leaves_no_history_until_the_page_asks_and_only_quick_tools_run_live() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = Arcade::open(&dir.path().join("arcade.sqlite3")).unwrap();
        let request = |tool: &str| ToolRequest {
            tool_id: tool.into(),
            inputs: vec![ToolValue::text("hello there", "text/plain")],
            options: serde_json::json!({"mode": "upper"}),
        };
        let result = runtime
            .preview_tool(request("arcade.text.case"), false)
            .unwrap();
        assert_eq!(result.outputs[0].value, "HELLO THERE");
        assert_eq!(runtime.storage().history_count().unwrap(), 0);
        runtime
            .preview_tool(request("arcade.text.case"), true)
            .unwrap();
        assert_eq!(runtime.storage().history_count().unwrap(), 1);
        // Online, or makes files: these run as jobs.
        assert!(
            runtime
                .preview_tool(request("arcade.convert.currency"), false)
                .is_err()
        );
        assert!(
            runtime
                .preview_tool(request("arcade.barcode.qr-generate"), false)
                .is_err()
        );
    }
}
