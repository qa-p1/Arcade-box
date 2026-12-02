//! A desktop notification when a long job ends while you are not looking at Box: a download that finished
//! while you were in another app, or one that stopped. Quick jobs and jobs you watched finish stay quiet.

use arcade_core::Arcade;
use arcade_core::jobs::{JobSnapshot, JobStatus};
use regex::Regex;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tauri::Manager;
use tauri_plugin_notification::NotificationExt;

/// A job shorter than this ends while you are still waiting for it, so it gets no notification.
const WORTH_A_NOTICE: Duration = Duration::from_secs(12);

/// The page's plain-language error list (frontend/src/lib/plain-errors.json), so a notification and the job
/// card say the same thing.
fn plain_message(message: &str) -> String {
    static RULES: OnceLock<Vec<(Regex, String)>> = OnceLock::new();
    let rules = RULES.get_or_init(|| {
        #[derive(serde::Deserialize)]
        struct Rule {
            pattern: String,
            message: String,
        }
        let list: Vec<Rule> =
            serde_json::from_str(include_str!("../../frontend/src/lib/plain-errors.json"))
                .unwrap_or_default();
        list.into_iter()
            .filter_map(|rule| {
                Regex::new(&format!("(?i){}", rule.pattern))
                    .ok()
                    .map(|pattern| (pattern, rule.message))
            })
            .collect()
    });
    let text = message.trim();
    rules
        .iter()
        .find_map(|(pattern, plain)| {
            pattern
                .captures(text)
                .map(|found| plain.replace("$1", found.get(1).map_or("", |group| group.as_str())))
        })
        .unwrap_or_else(|| text.to_owned())
}

fn started() -> &'static Mutex<HashMap<String, Instant>> {
    static STARTED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    STARTED.get_or_init(Mutex::default)
}

pub(crate) fn job_update(app: &tauri::AppHandle, snapshot: &JobSnapshot) {
    let elapsed = {
        let mut started = started().lock().unwrap_or_else(|e| e.into_inner());
        match snapshot.status {
            JobStatus::Queued | JobStatus::Running | JobStatus::Cancelling => {
                started
                    .entry(snapshot.id.clone())
                    .or_insert_with(Instant::now);
                return;
            }
            _ => started.remove(&snapshot.id).map(|at| at.elapsed()),
        }
    };
    if elapsed.is_none_or(|elapsed| elapsed < WORTH_A_NOTICE) || watching(app) {
        return;
    }
    let name = app
        .try_state::<Arc<Arcade>>()
        .and_then(|runtime| {
            runtime
                .catalog()
                .tools
                .into_iter()
                .find(|tool| tool.id == snapshot.tool_id)
                .map(|tool| tool.name)
        })
        .unwrap_or_else(|| "A job".into());
    if let Some((title, body)) = notice(&name, snapshot) {
        let _ = app.notification().builder().title(title).body(body).show();
    }
}

/// Box is in front: the Island or the dashboard has focus, so the job card already says it.
fn watching(app: &tauri::AppHandle) -> bool {
    ["island", "dashboard"].iter().any(|label| {
        app.get_webview_window(label).is_some_and(|window| {
            window.is_visible().unwrap_or(false) && window.is_focused().unwrap_or(false)
        })
    })
}

/// What the notification says, or nothing for a job you stopped yourself.
fn notice(tool_name: &str, snapshot: &JobSnapshot) -> Option<(String, String)> {
    let what = snapshot
        .detail
        .as_ref()
        .and_then(|detail| detail.title.clone())
        .unwrap_or_else(|| tool_name.to_owned());
    match snapshot.status {
        JobStatus::Succeeded => Some((
            format!("{tool_name} finished"),
            format!("{what} is ready. Open Arcade Box’s Jobs to open it or show it in its folder."),
        )),
        JobStatus::Failed | JobStatus::Interrupted => Some((
            format!("{tool_name} stopped"),
            snapshot
                .message
                .as_deref()
                .or_else(|| snapshot.result.as_ref().and_then(|r| r.message.as_deref()))
                .map(plain_message)
                .unwrap_or_else(|| {
                    format!("{what} didn’t finish. Open Arcade Box’s Jobs to try again.")
                }),
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(status: JobStatus, message: Option<&str>) -> JobSnapshot {
        JobSnapshot {
            id: "j".into(),
            tool_id: "arcade.web.downloader".into(),
            status,
            progress: None,
            message: message.map(str::to_owned),
            detail: Some(arcade_core::jobs::JobDetail {
                title: Some("Trip.mp4".into()),
                ..Default::default()
            }),
            result: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn a_finished_job_names_its_file_and_a_cancelled_one_stays_quiet() {
        let (title, body) = notice("Media Downloader", &job(JobStatus::Succeeded, None)).unwrap();
        assert_eq!(title, "Media Downloader finished");
        assert!(body.starts_with("Trip.mp4 is ready"));
        assert_eq!(
            notice("Media Downloader", &job(JobStatus::Cancelled, None)),
            None
        );
    }

    #[test]
    fn every_plain_message_pattern_reads_in_rust_too() {
        let list: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../frontend/src/lib/plain-errors.json")).unwrap();
        for rule in list {
            Regex::new(&format!("(?i){}", rule["pattern"].as_str().unwrap())).unwrap();
        }
        assert_eq!(
            plain_message("No compatible Poppler provider for pdf.attachments was found"),
            "This tool needs Poppler, which is not installed. Open Engines & dependencies to add it."
        );
        assert_eq!(plain_message("  Something new  "), "Something new");
    }

    #[test]
    fn a_stopped_job_says_why_in_plain_words() {
        let (title, body) = notice(
            "Media Downloader",
            &job(
                JobStatus::Failed,
                Some("ERROR: [youtube] abc: Sign in to confirm you’re not a bot"),
            ),
        )
        .unwrap();
        assert_eq!(title, "Media Downloader stopped");
        assert!(body.contains("not a robot"), "{body}");
    }
}
