//! Box as a live search provider (Link 1.4 "one front door"): Arcade Find lists Box's tools next to files.
//!
//! The manifest declares `search: {mode: "live", title: "Tools", kinds: ["tool"]}`; `search.query` answers from
//! the same ranking as the Island (custom aliases first, then name, words, picks and frecency) within
//! [`QUERY_BUDGET`]; `search.run` looks the tool up again in the current catalog, never trusting the caller's copy,
//! and opens it in the Island (the default action) or, for a tool that is safe to run in one click, runs it.
//!
//! Nothing here depends on Find: Box works the same alone. Rows carry no user content, only tool names and
//! descriptions, and nothing a caller sends is stored.

use std::time::Duration;

use arcade_contract::{ImplementationStatus, PrivacyClass, ToolManifest, ToolRequest};
use arcade_link::{ErrorCode, LinkError};
use serde_json::{Value, json};

use crate::Arcade;

/// How long `search.query` may take (callers give up at 120 ms).
pub const QUERY_BUDGET: Duration = Duration::from_millis(80);
/// Rows when the caller gives no limit, and the most it may ask for.
pub const DEFAULT_LIMIT: usize = 8;
pub const MAX_LIMIT: usize = 20;
/// Link's methods (SPEC §4.5, Link 1.4).
pub const METHOD_QUERY: &str = "search.query";
pub const METHOD_RUN: &str = "search.run";
/// The action ids on Box's rows.
pub const ACTION_OPEN: &str = "open";
pub const ACTION_RUN: &str = "run";
/// A subtitle is a line, not the tool's documentation.
const SUBTITLE_CHARS: usize = 120;
/// Tools whose page is the point (a running timer): opening them is the only action, even with nothing to choose.
const PAGE_TOOLS: &[&str] = &["arcade.utility.timer"];

/// The manifest's `search` field.
pub fn declaration() -> Value {
    json!({"mode": "live", "title": "Tools", "kinds": ["tool"]})
}

/// A tool that runs as it is, with no input, no choices, nothing written and nothing sent: picking its row in
/// another app may run it instead of opening it.
pub fn one_click_safe(tool: &ToolManifest) -> bool {
    tool.status == ImplementationStatus::Implemented
        && tool.inputs.is_empty()
        && tool.ui.as_ref().is_none_or(|ui| ui.controls.is_empty())
        && tool.privacy_class == PrivacyClass::Local
        && crate::link::effects(tool).is_empty()
        && !PAGE_TOOLS.contains(&tool.id.as_str())
        && crate::owners::owner(&tool.id).is_none()
        && !tool.id.starts_with("arcade.screen.")
        && !tool.id.starts_with("arcade.system.")
        && !tool.id.starts_with("arcade.pipeline.")
}

fn subtitle(description: &str) -> String {
    let line = description.lines().next().unwrap_or_default().trim();
    if line.chars().count() <= SUBTITLE_CHARS {
        return line.to_string();
    }
    let cut: String = line.chars().take(SUBTITLE_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

/// One SearchItem for a tool, `position` places from the top of Box's own ranking.
pub fn item(tool: &ToolManifest, position: usize, aliases: &[String]) -> Value {
    let mut actions = vec![json!({
        "id": ACTION_OPEN, "title": "Open in Arcade Box", "default": true, "effects": ["opens-ui"]
    })];
    if one_click_safe(tool) {
        actions.push(json!({"id": ACTION_RUN, "title": "Run", "effects": []}));
    }
    let mut item = json!({
        "id": tool.id,
        "title": tool.name,
        "subtitle": subtitle(&tool.description),
        "kind": "tool",
        // Box's own order, as a score: the first row 100, then down in steps, never below 1.
        "score": 100usize.saturating_sub(position * 4).max(1),
        "actions": actions,
    });
    if !tool.aliases.is_empty() {
        item["keywords"] = json!(tool.aliases);
    }
    if !aliases.is_empty() {
        item["aliases"] = json!(aliases);
    }
    item
}

/// `search.query`: `{query, limit?}` → `{items}`. An empty query lists nothing (Find shows its own start page).
pub fn query(runtime: &Arcade, params: &Value) -> Value {
    let text = params
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_LIMIT, |l| (l as usize).clamp(1, MAX_LIMIT));
    if text.is_empty() || text.chars().count() > 200 {
        return json!({"items": []});
    }
    let aliases = runtime.storage().aliases_by_tool().unwrap_or_default();
    let items: Vec<Value> = runtime
        .search_tools(text)
        .iter()
        .filter(|tool| tool.status == ImplementationStatus::Implemented)
        .take(limit)
        .enumerate()
        .map(|(position, tool)| {
            item(
                tool,
                position,
                aliases.get(&tool.id).map(Vec::as_slice).unwrap_or_default(),
            )
        })
        .collect();
    json!({ "items": items })
}

/// What a `search.run` does, after Box checked it again.
#[derive(Debug)]
pub enum RunPlan {
    /// Open the tool in the Island.
    Open { tool_id: String },
    /// Run it as it is (only [`one_click_safe`] tools).
    Run(ToolRequest),
}

/// `search.run`: `{item, action, context: {interactive: true, …}}`. The item may be the caller's copy of the row
/// or its id; only the id is read, and the tool is looked up in the current catalog. An unknown tool or action is
/// `not_found`; a caller that isn't acting for the user's pick is denied (it would open a window).
pub fn plan_run(runtime: &Arcade, params: &Value) -> Result<RunPlan, LinkError> {
    let id = match params.get("item") {
        Some(Value::String(id)) => id.as_str(),
        Some(item) => item.get("id").and_then(Value::as_str).unwrap_or_default(),
        None => "",
    };
    let action = params
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or(ACTION_OPEN);
    let interactive = params
        .pointer("/context/interactive")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !interactive {
        return Err(LinkError::denied("interactive_required"));
    }
    let tool = runtime
        .list_tools()
        .into_iter()
        .find(|tool| tool.id == id && tool.status == ImplementationStatus::Implemented)
        .ok_or_else(not_found)?;
    match action {
        ACTION_OPEN => Ok(RunPlan::Open { tool_id: tool.id }),
        ACTION_RUN if one_click_safe(&tool) => Ok(RunPlan::Run(ToolRequest {
            tool_id: tool.id,
            inputs: vec![],
            options: json!({}),
        })),
        _ => Err(not_found()),
    }
}

/// Link 1.4's `not_found` (an `internal` error with reason `not_found` on Link 1.2's wire).
fn not_found() -> LinkError {
    LinkError::new(ErrorCode::Internal, "Arcade Box has no such tool").with_reason("not_found")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(answer: &Value) -> Vec<String> {
        answer["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn declares_a_live_tools_provider() {
        assert_eq!(
            declaration(),
            json!({"mode": "live", "title": "Tools", "kinds": ["tool"]})
        );
    }

    #[test]
    fn answers_from_the_island_ranking_with_valid_items() {
        let runtime = Arcade::in_memory().unwrap();
        let answer = query(
            &runtime,
            &json!({"query": "merge pdf", "context": {"source": "arcade.find"}}),
        );
        let items = answer["items"].as_array().unwrap();
        assert!(!items.is_empty() && items.len() <= DEFAULT_LIMIT);
        assert_eq!(ids(&answer)[0], runtime.search_tools("merge pdf")[0].id);
        for (position, item) in items.iter().enumerate() {
            assert_eq!(item["kind"], "tool");
            assert!(!item["title"].as_str().unwrap().is_empty());
            let score = item["score"].as_u64().unwrap();
            assert!((1..=100).contains(&score));
            if position > 0 {
                assert!(score <= items[position - 1]["score"].as_u64().unwrap());
            }
            let actions = item["actions"].as_array().unwrap();
            assert_eq!(actions[0]["id"], ACTION_OPEN);
            assert_eq!(actions[0]["default"], true);
            assert!(item["subtitle"].as_str().unwrap().chars().count() <= SUBTITLE_CHARS);
        }
    }

    #[test]
    fn limits_and_empty_queries() {
        let runtime = Arcade::in_memory().unwrap();
        assert_eq!(
            query(&runtime, &json!({"query": "  "})),
            json!({"items": []})
        );
        assert_eq!(query(&runtime, &json!({})), json!({"items": []}));
        let many = query(&runtime, &json!({"query": "e", "limit": 500}));
        assert!(many["items"].as_array().unwrap().len() <= MAX_LIMIT);
        let one = query(&runtime, &json!({"query": "image", "limit": 1}));
        assert_eq!(one["items"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_custom_alias_comes_first_and_travels_with_the_row() {
        let runtime = Arcade::in_memory().unwrap();
        runtime
            .storage()
            .set_alias("zz", "arcade.text.case")
            .unwrap();
        let answer = query(&runtime, &json!({"query": "zz"}));
        assert_eq!(ids(&answer)[0], "arcade.text.case");
        assert_eq!(answer["items"][0]["aliases"], json!(["zz"]));
    }

    #[test]
    fn answers_well_inside_the_budget() {
        let runtime = Arcade::in_memory().unwrap();
        let _ = query(&runtime, &json!({"query": "warm up"}));
        let mut times: Vec<Duration> = ["compress video", "pdf", "qr code", "json"]
            .iter()
            .map(|q| {
                let start = std::time::Instant::now();
                let _ = query(&runtime, &json!({ "query": q }));
                start.elapsed()
            })
            .collect();
        times.sort();
        // The median, so one scheduler hiccup on a busy CI runner doesn't fail the build.
        assert!(times[times.len() / 2] < QUERY_BUDGET, "{times:?}");
    }

    #[test]
    fn run_looks_the_tool_up_again_and_opens_it() {
        let runtime = Arcade::in_memory().unwrap();
        let pick = json!({"item": {"id": "arcade.text.case", "title": "anything the caller says"},
            "action": "open", "context": {"source": "arcade.find", "interactive": true, "reason": "user-pick"}});
        assert!(matches!(
            plan_run(&runtime, &pick).unwrap(),
            RunPlan::Open { tool_id } if tool_id == "arcade.text.case"
        ));
        let by_id =
            json!({"item": "arcade.text.case", "action": "open", "context": {"interactive": true}});
        assert!(plan_run(&runtime, &by_id).is_ok());
    }

    #[test]
    fn run_refuses_unknown_tools_actions_and_background_callers() {
        let runtime = Arcade::in_memory().unwrap();
        let unknown = json!({"item": {"id": "arcade.nope"}, "action": "open", "context": {"interactive": true}});
        let error = plan_run(&runtime, &unknown).unwrap_err();
        assert_eq!(error.reason.as_deref(), Some("not_found"));
        let bad_action = json!({"item": "arcade.text.case", "action": "delete", "context": {"interactive": true}});
        assert_eq!(
            plan_run(&runtime, &bad_action)
                .unwrap_err()
                .reason
                .as_deref(),
            Some("not_found")
        );
        // A tool with choices opens; it never runs from another app.
        let run =
            json!({"item": "arcade.text.case", "action": "run", "context": {"interactive": true}});
        assert!(plan_run(&runtime, &run).is_err());
        let background = json!({"item": "arcade.text.case", "action": "open", "context": {}});
        assert_eq!(
            plan_run(&runtime, &background).unwrap_err().code,
            ErrorCode::Denied
        );
    }

    #[test]
    fn only_input_free_local_choice_free_tools_run_in_one_click() {
        let runtime = Arcade::in_memory().unwrap();
        for tool in runtime.list_tools() {
            if one_click_safe(&tool) {
                assert!(tool.inputs.is_empty(), "{}", tool.id);
                assert_eq!(tool.privacy_class, PrivacyClass::Local, "{}", tool.id);
                assert!(crate::link::effects(&tool).is_empty(), "{}", tool.id);
            }
        }
        let timer = runtime
            .list_tools()
            .into_iter()
            .find(|t| t.id == "arcade.utility.timer")
            .unwrap();
        assert!(!one_click_safe(&timer));
    }
}
