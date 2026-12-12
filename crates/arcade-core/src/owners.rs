//! One verb per app: the Box tools whose job another Arcade app owns.
//!
//! Arcade Lens owns the screen (Screenshot, Screen QR, Screen OCR, Screen Color Picker, Pin, Screen Ruler) and
//! Arcade Clipboard owns clipboard history. When the owner is installed with Link on (and the user hasn't turned it
//! off for Box), Box's entry opens the owner, exactly as Process Finder opens Arcade Control ([`crate::control`]).
//! Without the owner, or when it can't take the request, Box's own tool runs as before. Screen Recorder stays in Box:
//! Lens has no recording verb.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

use arcade_contract::{ResultStatus, ToolResult};
use arcade_link::{ErrorCode, InvokeRequest, LinkError, ids};
use serde_json::json;

use crate::Arcade;
use crate::link::consumer;

/// Lens's `lens.capture_and_act` mode for each screen tool it owns. Screenshot and Screen QR open Lens's capture
/// palette (copy, save, scan codes, pin…); Screen OCR selects and copies the text; Color Picker, Pin and Ruler open
/// Lens's own colour, pin and measure modes.
pub const LENS_MODES: &[(&str, &str)] = &[
    ("arcade.screen.screenshot", "palette"),
    ("arcade.screen.qr", "palette"),
    ("arcade.screen.ocr", "text"),
    ("arcade.screen.color", "color"),
    ("arcade.screen.pin", "pin"),
    ("arcade.screen.ruler", "measure"),
];

/// Box's Clipboard History, which Arcade Clipboard owns.
pub const CLIPBOARD_HISTORY: &str = "arcade.system.clipboard-history";

/// The Lens capture mode for a screen tool Lens owns.
pub fn lens_mode(tool_id: &str) -> Option<&'static str> {
    LENS_MODES
        .iter()
        .find(|(id, _)| *id == tool_id)
        .map(|(_, mode)| *mode)
}

/// The app that owns a Box tool's verb, if another one does.
pub fn owner(tool_id: &str) -> Option<&'static str> {
    if lens_mode(tool_id).is_some() {
        Some(ids::LENS)
    } else if tool_id == CLIPBOARD_HISTORY {
        Some(ids::CLIPBOARD)
    } else {
        None
    }
}

/// The request that opens Lens for a screen tool, if Lens is installed, enabled and offers it.
pub fn lens_request(runtime: &Arcade, tool_id: &str) -> Option<InvokeRequest> {
    let mode = lens_mode(tool_id)?;
    consumer::peer_action(runtime, ids::LENS, "lens.capture_and_act")?;
    Some(InvokeRequest::new("lens.capture_and_act", ids::BOX).options(json!({ "mode": mode })))
}

/// Arcade Clipboard is installed, enabled for Box, and can show its history.
pub fn clipboard_available(runtime: &Arcade) -> bool {
    consumer::peer_action(runtime, ids::CLIPBOARD, "clipboard.pick").is_some()
}

/// What happened when Box handed a tool to its owner.
#[derive(Debug)]
pub enum Handoff {
    /// The owner took it: Box shows this result and stays out of the way.
    Opened(ToolResult),
    /// The owner can't take this request (an older version without the mode): run Box's own tool.
    Fallback,
}

/// A result that says the tool opened in its owner app, with the owner named for the UI.
pub fn opened(tool_id: &str, app: &str, message: Option<String>) -> ToolResult {
    ToolResult {
        tool_id: tool_id.into(),
        status: ResultStatus::Success,
        outputs: vec![],
        message: Some(
            message
                .unwrap_or_else(|| format!("Opened in {}", arcade_link::manifest::app_name(app))),
        ),
        warnings: vec![],
        metadata: BTreeMap::from([
            ("handedOver".into(), json!(true)),
            ("handedTo".into(), json!(app)),
        ]),
    }
}

/// How an owner's refusal reads: an owner that is gone, can't start, or is too old to know the request falls back to
/// Box's own tool; anything else (the user cancelled, the owner failed while working) is the owner's answer.
pub fn handoff_outcome(
    tool_id: &str,
    app: &str,
    reply: Result<Option<String>, LinkError>,
) -> Result<Handoff, String> {
    match reply {
        Ok(message) => Ok(Handoff::Opened(opened(tool_id, app, message))),
        Err(error)
            if matches!(
                error.code,
                ErrorCode::UnsupportedInput
                    | ErrorCode::Unavailable
                    | ErrorCode::VersionMismatch
                    | ErrorCode::NotInstalled
                    | ErrorCode::LaunchFailed
            ) =>
        {
            Ok(Handoff::Fallback)
        }
        Err(error) => Err(error.user_message(arcade_link::manifest::app_name(app))),
    }
}

/// Opens Lens for a screen tool. `None` when Lens isn't there to take it.
pub fn open_in_lens(
    runtime: &Arcade,
    tool_id: &str,
    cancelled: &AtomicBool,
) -> Option<Result<Handoff, String>> {
    let request = lens_request(runtime, tool_id)?;
    let reply = consumer::invoke(runtime, ids::LENS, request, cancelled).map(|r| r.message);
    Some(handoff_outcome(tool_id, ids::LENS, reply))
}

/// Opens Arcade Clipboard's own window (`app.activate`, starting it when it isn't running). `None` when Clipboard
/// isn't there to take it.
pub fn open_in_clipboard(runtime: &Arcade) -> Option<Result<Handoff, String>> {
    if !clipboard_available(runtime) {
        return None;
    }
    let reply = consumer::activate(runtime, ids::CLIPBOARD).map(|()| None);
    Some(handoff_outcome(CLIPBOARD_HISTORY, ids::CLIPBOARD, reply))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime_with(app: &str, actions: &[&str]) -> (tempfile::TempDir, Arcade) {
        let dir = tempfile::tempdir().unwrap();
        let locations = arcade_link::Locations::under(dir.path());
        let runtime = Arcade::in_memory().unwrap();
        let mut manifest = arcade_link::Manifest::new(
            app,
            "1.3.0",
            std::env::current_exe().unwrap().to_str().unwrap(),
        );
        for id in actions {
            manifest.actions.push(
                arcade_link::Action::new(id, "Owner action", "capture")
                    .effects(&["opens-ui"])
                    .interactive(true),
            );
        }
        arcade_link::manifest::write_manifest(&locations, &manifest).unwrap();
        runtime
            .link_registry
            .set(arcade_link::SharedRegistry::load(&locations))
            .ok()
            .unwrap();
        (dir, runtime)
    }

    #[test]
    fn every_screen_tool_but_the_recorder_and_clipboard_history_have_an_owner() {
        for (tool, _) in LENS_MODES {
            assert_eq!(owner(tool), Some(ids::LENS), "{tool}");
        }
        assert_eq!(owner(CLIPBOARD_HISTORY), Some(ids::CLIPBOARD));
        assert_eq!(owner("arcade.screen.recorder"), None);
        assert_eq!(owner("arcade.image.convert"), None);
        assert_eq!(lens_mode("arcade.screen.ocr"), Some("text"));
        assert_eq!(lens_mode("arcade.screen.color"), Some("color"));
        assert_eq!(lens_mode("arcade.screen.pin"), Some("pin"));
        assert_eq!(lens_mode("arcade.screen.screenshot"), Some("palette"));
    }

    #[test]
    fn without_the_owner_box_keeps_its_own_tools() {
        let alone = Arcade::in_memory().unwrap();
        let (_dir, other) = runtime_with(ids::LENS, &["lens.recognize"]);
        for runtime in [&alone, &other] {
            for (tool, _) in LENS_MODES {
                assert!(lens_request(runtime, tool).is_none(), "{tool}");
                assert!(
                    open_in_lens(runtime, tool, &AtomicBool::new(false)).is_none(),
                    "{tool}"
                );
            }
            assert!(!clipboard_available(runtime));
            assert!(open_in_clipboard(runtime).is_none());
        }
    }

    #[test]
    fn with_lens_a_screen_tool_opens_its_lens_mode() {
        let (_dir, runtime) = runtime_with(ids::LENS, &["lens.capture_and_act"]);
        let request = lens_request(&runtime, "arcade.screen.ocr").unwrap();
        assert_eq!(request.action, "lens.capture_and_act");
        assert_eq!(request.options["mode"], "text");
        assert!(lens_request(&runtime, "arcade.screen.recorder").is_none());
        assert!(lens_request(&runtime, "arcade.image.convert").is_none());
    }

    #[test]
    fn switching_lens_off_for_box_keeps_box_tools() {
        let (_dir, runtime) = runtime_with(ids::LENS, &["lens.capture_and_act"]);
        let mut settings = crate::link::LinkSettings::load(&runtime);
        settings.disabled_peers.push(ids::LENS.into());
        settings.save(&runtime).unwrap();
        assert!(lens_request(&runtime, "arcade.screen.pin").is_none());
    }

    #[test]
    fn clipboard_with_its_picker_takes_clipboard_history() {
        let (_dir, runtime) = runtime_with(ids::CLIPBOARD, &["clipboard.pick"]);
        assert!(clipboard_available(&runtime));
    }

    #[test]
    fn an_owner_that_does_not_know_the_request_falls_back_to_box() {
        for error in [
            LinkError::unsupported("Unknown Lens capture mode"),
            LinkError::unavailable("no window"),
        ] {
            assert!(matches!(
                handoff_outcome("arcade.screen.ocr", ids::LENS, Err(error)),
                Ok(Handoff::Fallback)
            ));
        }
        assert!(
            handoff_outcome("arcade.screen.ocr", ids::LENS, Err(LinkError::cancelled())).is_err()
        );
        let Ok(Handoff::Opened(result)) = handoff_outcome("arcade.screen.pin", ids::LENS, Ok(None))
        else {
            panic!("expected an opened result");
        };
        assert_eq!(result.metadata["handedOver"], json!(true));
        assert_eq!(result.metadata["handedTo"], json!(ids::LENS));
        assert_eq!(result.message.as_deref(), Some("Opened in Arcade Lens"));
    }
}
