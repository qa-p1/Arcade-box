//! Undo for a finished job (the result card's Undo): remove the files the job just wrote.
//!
//! Box never overwrites (every output is a new file), so undoing a job is removing its outputs. Only files named
//! by the job's own result are touched, only while their grant still matches the file Box wrote, and only files
//! last changed after the job started: an input, or anything older than the job, is never removed. Folders,
//! text results and results another app handled have nothing to undo.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use arcade_contract::{ResultStatus, ToolResult, ValueKind};

use crate::Arcade;

/// A file's clock and SQLite's whole seconds may disagree by this much.
const SLACK: Duration = Duration::from_secs(2);

/// `YYYY-MM-DD HH:MM:SS` (SQLite's `CURRENT_TIMESTAMP`, UTC) or RFC 3339 with `T` and `Z`, to a time.
pub fn parse_utc(text: &str) -> Option<SystemTime> {
    let text = text.trim().trim_end_matches('Z');
    let (date, time) = text.split_once([' ', 'T'])?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (year, month, day) = (d.next()??, d.next()??, d.next()??);
    let time = time.split(['.', '+']).next()?;
    let mut t = time.split(':').map(|p| p.parse::<i64>().ok());
    let (hour, minute, second) = (t.next()??, t.next()??, t.next().flatten().unwrap_or(0));
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    u64::try_from(seconds)
        .ok()
        .map(|s| UNIX_EPOCH + Duration::from_secs(s))
}

/// The files a finished job's Undo would remove: its own new files, still as Box wrote them.
pub fn undoable_outputs(
    runtime: &Arcade,
    result: &ToolResult,
    started: SystemTime,
) -> Vec<(String, std::path::PathBuf)> {
    if result.status != ResultStatus::Success
        || result.metadata.get("handedOver") == Some(&serde_json::json!(true))
    {
        return Vec::new();
    }
    let since = started.checked_sub(SLACK).unwrap_or(UNIX_EPOCH);
    result
        .outputs
        .iter()
        .filter(|output| {
            matches!(output.kind, ValueKind::Artifact | ValueKind::File)
                && output.mime != "folder/reference"
        })
        .filter_map(|output| {
            let path = runtime.grants().resolve(&output.value).ok()?;
            let metadata = std::fs::symlink_metadata(&path).ok()?;
            let written = metadata.modified().ok()?;
            (metadata.is_file() && written >= since).then(|| (output.value.clone(), path))
        })
        .collect()
}

/// Removes what [`undoable_outputs`] names; how many files went. Nothing is removed unless every output can be.
pub fn undo_outputs(
    runtime: &Arcade,
    result: &ToolResult,
    started: SystemTime,
) -> Result<usize, String> {
    let files = undoable_outputs(runtime, result, started);
    if files.is_empty() {
        return Err("There's nothing to undo for this result.".into());
    }
    let artifacts = result
        .outputs
        .iter()
        .filter(|o| matches!(o.kind, ValueKind::Artifact | ValueKind::File) && o.mime != "folder/reference")
        .count();
    if files.len() != artifacts {
        return Err("Some of this result's files changed since it finished, so nothing was removed.".into());
    }
    for (token, path) in &files {
        std::fs::remove_file(path).map_err(|e| format!("Couldn't remove {}: {e}", path.display()))?;
        runtime.grants().revoke(token);
    }
    Ok(files.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_contract::ToolValue;
    use std::collections::BTreeMap;

    fn result_with(outputs: Vec<ToolValue>) -> ToolResult {
        ToolResult {
            tool_id: "arcade.image.convert".into(),
            status: ResultStatus::Success,
            outputs,
            message: None,
            warnings: vec![],
            metadata: BTreeMap::new(),
        }
    }

    #[test]
    fn parses_sqlite_and_rfc3339_times() {
        let epoch = parse_utc("1970-01-01 00:00:00").unwrap();
        assert_eq!(epoch, UNIX_EPOCH);
        let a = parse_utc("2026-12-12 09:42:24").unwrap();
        let b = parse_utc("2026-12-12T09:42:24Z").unwrap();
        assert_eq!(a, b);
        assert_eq!(
            a.duration_since(UNIX_EPOCH).unwrap().as_secs(),
            1_797_068_544
        );
        assert!(parse_utc("yesterday").is_none());
        assert!(parse_utc("2026-13-01 00:00:00").is_none());
    }

    #[test]
    fn undo_removes_the_new_output_and_never_an_older_file() {
        let runtime = Arcade::in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("photo.png");
        std::fs::write(&input, b"input").unwrap();
        let output = dir.path().join("photo.webp");
        std::fs::write(&output, b"output").unwrap();
        let out = runtime.grants().grant(&output).unwrap();
        let inp = runtime.grants().grant(&input).unwrap();

        // A job that "started" after both files were written can't remove them.
        let later = SystemTime::now() + Duration::from_secs(60);
        let result = result_with(vec![out.as_tool_value()]);
        assert!(undoable_outputs(&runtime, &result, later).is_empty());
        assert!(undo_outputs(&runtime, &result, later).is_err());
        assert!(output.exists());

        let started = SystemTime::now() - Duration::from_secs(30);
        assert_eq!(undo_outputs(&runtime, &result, started).unwrap(), 1);
        assert!(!output.exists());
        assert!(input.exists());
        // Its grant went with it.
        assert!(runtime.grants().resolve(&out.token).is_err());
        assert!(runtime.grants().resolve(&inp.token).is_ok());
    }

    #[test]
    fn nothing_to_undo_for_text_handed_over_or_changed_results() {
        let runtime = Arcade::in_memory().unwrap();
        let started = SystemTime::now() - Duration::from_secs(30);
        let text = result_with(vec![ToolValue::text("hello", "text/plain")]);
        assert!(undo_outputs(&runtime, &text, started).is_err());

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("out.txt");
        std::fs::write(&file, b"x").unwrap();
        let grant = runtime.grants().grant(&file).unwrap();
        let mut handed = result_with(vec![grant.as_tool_value()]);
        handed
            .metadata
            .insert("handedOver".into(), serde_json::json!(true));
        assert!(undoable_outputs(&runtime, &handed, started).is_empty());

        // The user changed the file after the job: its grant no longer matches, so it stays.
        std::fs::write(&file, b"edited by the user").unwrap();
        let changed = result_with(vec![grant.as_tool_value()]);
        assert!(undo_outputs(&runtime, &changed, started).is_err());
        assert!(file.exists());
    }
}
