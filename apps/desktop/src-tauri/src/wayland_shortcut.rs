//! Wayland global shortcut support through the XDG Desktop Portal.
//!
//! Keep this adapter separate from the Tauri global-shortcut plugin: that
//! plugin's Linux backend is X11-only. The portal may be absent on some
//! desktops, so registration outcomes are emitted for the UI to explain.

use ashpd::desktop::CreateSessionOptions;
use ashpd::desktop::global_shortcuts::{BindShortcutsOptions, GlobalShortcuts, NewShortcut};
use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender};
use futures_util::{FutureExt, StreamExt};
use serde::Serialize;
use std::{
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter};

const SHORTCUT_ID: &str = "arcade-box-toggle";
const SHORTCUT_DESCRIPTION: &str = "Show or hide Arcade Box";
pub const STATUS_EVENT: &str = "arcade://shortcut-status";
pub const ACTIVATED_EVENT: &str = "arcade://shortcut-activated";

/// A held key repeats Activated without a Deactivated in between; those repeats must not toggle the Island again.
/// A release can also be lost (BR-1: synthetic dispatch sends only Activated), so a press that comes a second after
/// the last Activated counts as new even with no release seen.
const LOST_RELEASE: Duration = Duration::from_secs(1);

#[derive(Default)]
struct PressGate {
    last_activation: Option<Instant>,
}

impl PressGate {
    /// Whether this Activated is a new press.
    fn activated(&mut self, now: Instant) -> bool {
        let new = self
            .last_activation
            .is_none_or(|last| now.saturating_duration_since(last) >= LOST_RELEASE);
        self.last_activation = Some(now);
        new
    }

    fn deactivated(&mut self) {
        self.last_activation = None;
    }
}

/// Wayland can be reported by either variable, depending on how the app was
/// launched. Prefer the display socket but retain the session type fallback.
pub fn is_wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty())
        || std::env::var("XDG_SESSION_TYPE")
            .is_ok_and(|session| session.eq_ignore_ascii_case("wayland"))
}

/// Register this process with the host portal before any other ashpd portal
/// call is made. The portal registry expects this application's desktop-file
/// ID, which matches Tauri's configured application identifier.
/// The portal has no host Registry (BR-17): it first shipped in
/// xdg-desktop-portal 1.19, and older portals (Ubuntu 24.04 has 1.18) have
/// GlobalShortcuts without it. They derive the app ID themselves, so this is
/// not a reason to give up on the shortcut.
fn registry_unavailable(error: &ashpd::Error) -> bool {
    match error {
        ashpd::Error::PortalNotFound(_) => true,
        ashpd::Error::Zbus(ashpd::zbus::Error::MethodError(name, _, _)) => matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.UnknownMethod"
                | "org.freedesktop.DBus.Error.UnknownInterface"
                | "org.freedesktop.DBus.Error.UnknownObject"
        ),
        _ => false,
    }
}

pub fn register_host_app(app: &AppHandle) -> Result<(), String> {
    let identifier = app.config().identifier.as_str();
    let app_id = ashpd::AppID::try_from(identifier)
        .map_err(|error| format!("Invalid portal application ID `{identifier}`: {error}"))?;

    tauri::async_runtime::block_on(async move {
        tokio::time::timeout(
            Duration::from_secs(3),
            ashpd::register_host_app(app_id),
        )
        .await
        .map_err(|_| "The desktop portal did not answer while registering Arcade Box".to_owned())?
        .or_else(|error| {
            if registry_unavailable(&error) {
                eprintln!("The desktop portal has no host app registry ({error}); it identifies Arcade Box itself");
                return Ok(());
            }
            // B-15: the D-Bus detail is for the log, not for people.
            eprintln!(
                "Could not register portal identity `{identifier}` (is `{identifier}.desktop` installed?): {error}"
            );
            Err("Arcade Box isn't in your app menu yet, so the desktop can't give it a shortcut. \
             Install it, open it from the app menu, then set the shortcut again."
                .to_owned())
        })
    })
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct ShortcutStatus {
    pub backend: &'static str,
    pub state: &'static str,
    pub message: String,
    pub trigger_description: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ShortcutActivation {
    pub shortcut_id: &'static str,
    /// A short-lived portal activation token, when the backend provides one.
    /// Do not persist or log this value.
    pub activation_token: Option<String>,
}

/// Cloneable in-process state for Tauri command handlers and the settings UI.
///
/// The status snapshot is retained so a frontend that mounts after startup
/// does not need to have observed the initial event.
#[derive(Clone)]
pub struct WaylandShortcutController {
    app: AppHandle,
    status: Arc<RwLock<ShortcutStatus>>,
    updates: UnboundedSender<String>,
    identity_error: Option<String>,
    preferred: Arc<RwLock<String>>,
}

impl WaylandShortcutController {
    /// Get the latest capability and registration state.
    pub fn status(&self) -> ShortcutStatus {
        self.status
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Ask the desktop portal to register a new preferred trigger.
    ///
    /// The desktop may replace the preferred trigger or decline registration.
    pub fn set_preferred_trigger(&self, preferred_trigger: String) -> Result<(), String> {
        validate_trigger(&preferred_trigger)?;
        *self
            .preferred
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = preferred_trigger.clone();
        self.publish_status("updating", "Applying the preferred global shortcut", None);
        if self.updates.unbounded_send(preferred_trigger).is_err() {
            let message = "The global shortcut worker is no longer running";
            self.publish_status("unavailable", message, None);
            return Err(message.to_owned());
        }
        Ok(())
    }

    fn publish_status(
        &self,
        state: &'static str,
        message: impl Into<String>,
        trigger_description: Option<String>,
    ) {
        let message = message.into();
        eprintln!("Arcade Box shortcut status: state={state} message={message}");
        let preferred = self
            .preferred
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let trigger_description = shown_trigger(trigger_description, &preferred);
        let status = ShortcutStatus {
            backend: "xdg-desktop-portal",
            state,
            message,
            trigger_description,
        };
        *self
            .status
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = status.clone();
        let _ = self.app.emit(STATUS_EVENT, status);
    }
}

/// The key Settings shows. Without a live trigger (no portal, or the desktop
/// declined) it is still the saved key, beside the warning: "No shortcut" is
/// only for a cleared one.
fn shown_trigger(live: Option<String>, preferred: &str) -> Option<String> {
    live.or_else(|| (!preferred.is_empty()).then(|| shown_key(preferred)))
}

/// The portal's trigger (`CTRL+ALT+space`) as Box shows keys (`Ctrl+Alt+Space`).
fn shown_key(trigger: &str) -> String {
    crate::shortcut_syntax::canonical_trigger(trigger).unwrap_or_else(|_| trigger.to_owned())
}

/// Start asynchronous Wayland registration and event handling.
///
/// The preferred trigger uses the XDG Shortcuts format, for example
/// CTRL+ALT+space. The desktop may choose a different trigger or decline it.
/// Keep the returned controller in Tauri managed state for status queries and
/// first-run shortcut customization.
pub fn start(
    app: AppHandle,
    preferred_trigger: String,
    identity_result: Result<(), String>,
) -> WaylandShortcutController {
    let (updates, receiver) = futures_channel::mpsc::unbounded();
    let controller = WaylandShortcutController {
        app,
        status: Arc::new(RwLock::new(ShortcutStatus {
            backend: "xdg-desktop-portal",
            state: "starting",
            message: "Global shortcut registration is starting".to_owned(),
            trigger_description: None,
        })),
        updates,
        identity_error: identity_result.err(),
        preferred: Arc::new(RwLock::new(preferred_trigger.clone())),
    };
    let reconnect = controller.clone();
    crate::hyprland::watch_reload(move || {
        let preferred = reconnect
            .preferred
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let _ = reconnect.set_preferred_trigger(preferred);
    });
    let worker = controller.clone();
    tauri::async_runtime::spawn(async move {
        run_controller(worker, preferred_trigger, receiver).await;
    });
    controller
}

fn validate_trigger(trigger: &str) -> Result<(), String> {
    if trigger.is_empty() {
        return Ok(());
    }
    if trigger.len() > 96 {
        return Err("Shortcut trigger is too long".into());
    }
    let parts: Vec<_> = trigger.split('+').collect();
    let valid_identifier = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    };
    let modifiers = ["CTRL", "ALT", "SHIFT", "NUM", "LOGO"];
    let valid = parts.iter().all(|part| valid_identifier(part))
        && parts[..parts.len().saturating_sub(1)]
            .iter()
            .all(|part| modifiers.contains(part));
    if valid {
        Ok(())
    } else {
        Err("Use XDG shortcut syntax such as CTRL+ALT+space".into())
    }
}

async fn run_controller(
    controller: WaylandShortcutController,
    mut preferred_trigger: String,
    mut updates: UnboundedReceiver<String>,
) {
    loop {
        if let Err(error) = validate_trigger(&preferred_trigger) {
            controller.publish_status("invalid_trigger", error, None);
            match updates.next().await {
                Some(new_trigger) => preferred_trigger = new_trigger,
                None => return,
            }
            continue;
        }
        if preferred_trigger.is_empty() {
            // Cleared: no portal session and no Hyprland bind until a new key comes.
            crate::hyprland::remove_global_binding();
            controller.publish_status(
                "cleared",
                "No shortcut. Record one to open the Island from anywhere.",
                None,
            );
            match updates.next().await {
                Some(new_trigger) => preferred_trigger = new_trigger,
                None => return,
            }
            continue;
        }
        match register_and_listen(&controller, &preferred_trigger, &mut updates).await {
            Some(new_trigger) => preferred_trigger = new_trigger,
            None => match updates.next().await {
                Some(new_trigger) => preferred_trigger = new_trigger,
                None => return,
            },
        }
    }
}

async fn register_and_listen(
    controller: &WaylandShortcutController,
    preferred_trigger: &str,
    updates: &mut UnboundedReceiver<String>,
) -> Option<String> {
    crate::hyprland::remove_global_binding();
    if let Some(error) = &controller.identity_error {
        controller.publish_status("identity_unavailable", error.clone(), None);
        return None;
    }

    controller.publish_status(
        "checking",
        "Checking the desktop's global shortcut portal",
        None,
    );

    let portal = match GlobalShortcuts::new().await {
        Ok(portal) => portal,
        Err(ashpd::Error::PortalNotFound(_)) => {
            controller.publish_status(
                "unsupported",
                "This desktop does not expose the XDG GlobalShortcuts portal",
                None,
            );
            return None;
        }
        Err(error) => {
            controller.publish_status(
                "unavailable",
                format!("Could not connect to the XDG GlobalShortcuts portal: {error}"),
                None,
            );
            return None;
        }
    };
    let mut activated = match portal.receive_activated().await {
        Ok(stream) => stream,
        Err(error) => {
            controller.publish_status(
                "error",
                format!("Could not listen for portal shortcut events: {error}"),
                None,
            );
            return None;
        }
    };

    let mut deactivated = match portal.receive_deactivated().await {
        Ok(stream) => stream,
        Err(error) => {
            controller.publish_status(
                "error",
                format!("Could not listen for shortcut releases: {error}"),
                None,
            );
            return None;
        }
    };

    let session = match portal.create_session(CreateSessionOptions::default()).await {
        Ok(session) => session,
        Err(error) => {
            controller.publish_status(
                "error",
                format!("Could not create a shortcut session: {error}"),
                None,
            );
            return None;
        }
    };

    // Session implements Serialize as its public D-Bus object path.
    let session_handle = serde_json::to_value(&session).ok();
    let own_session = session_handle
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    // Every step from here to the Island is logged: a shortcut that does
    // nothing must be traceable from Box's own log (stderr).
    eprintln!(
        "Arcade Box shortcut: portal session {}",
        own_session
            .as_deref()
            .unwrap_or("<no readable handle: no event can match>")
    );
    let mut press = PressGate::default();

    let mut shortcut = NewShortcut::new(SHORTCUT_ID, SHORTCUT_DESCRIPTION);
    if !preferred_trigger.trim().is_empty() {
        shortcut = shortcut.preferred_trigger(Some(preferred_trigger));
    }

    let request = match portal
        .bind_shortcuts(&session, &[shortcut], None, BindShortcutsOptions::default())
        .await
    {
        Ok(request) => request,
        Err(error) => {
            let _ = session.close().await;
            controller.publish_status(
                "error",
                format!("Could not request a global shortcut: {error}"),
                None,
            );
            return None;
        }
    };

    let binding = match request.response() {
        Ok(binding) => binding,
        Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => {
            let _ = session.close().await;
            controller.publish_status(
                "user_declined",
                "Global shortcut registration was declined or cancelled",
                None,
            );
            return None;
        }
        Err(ashpd::Error::Response(_)) => {
            let _ = session.close().await;
            controller.publish_status(
                "registration_rejected",
                "The desktop could not complete global shortcut registration",
                None,
            );
            return None;
        }
        Err(error) => {
            let _ = session.close().await;
            controller.publish_status(
                "error",
                format!("The desktop could not register the global shortcut: {error}"),
                None,
            );
            return None;
        }
    };

    let Some(bound_shortcut) = binding
        .shortcuts()
        .iter()
        .find(|shortcut| shortcut.id() == SHORTCUT_ID)
    else {
        let _ = session.close().await;
        controller.publish_status(
            "not_bound",
            "The desktop did not bind the requested shortcut. Check the desktop shortcut settings or choose another shortcut.",
            None,
        );
        return None;
    };
    // Some portal backends bind the requested shortcut but omit its readable
    // trigger description in the response. Keep the user's preferred trigger
    // as the fallback so compositor adapters can still install the binding.
    let portal_description = bound_shortcut.trigger_description().trim();
    let trigger_description = Some(if portal_description.is_empty() {
        shown_key(preferred_trigger)
    } else {
        portal_description.to_owned()
    });

    if crate::hyprland::is_hyprland() {
        let app_id = controller.app.config().identifier.clone();
        // trigger_description is localized, user-facing text and Hyprland's
        // portal commonly leaves it blank. Use the validated canonical key
        // submitted to BindShortcuts for the temporary compositor binding.
        if let Err(error) =
            crate::hyprland::install_global_binding(&app_id, SHORTCUT_ID, preferred_trigger)
        {
            crate::hyprland::remove_global_binding();
            let _ = session.close().await;
            controller.publish_status("hyprland_binding_unavailable", error, trigger_description);
            return None;
        }
    }

    controller.publish_status(
        "registered",
        "Arcade Box global shortcut is registered",
        trigger_description,
    );

    loop {
        let next_activation = activated.next().fuse();
        let next_release = deactivated.next().fuse();
        let next_update = updates.next().fuse();
        futures_util::pin_mut!(next_activation, next_release, next_update);
        futures_util::select! {
            event = next_activation => match event {
                Some(event) if event.shortcut_id() == SHORTCUT_ID && Some(event.session_handle().as_str()) == own_session.as_deref() => {
                    if !press.activated(Instant::now()) {
                        eprintln!("Arcade Box shortcut: Activated ignored, the key is still held");
                        continue;
                    }
                    eprintln!("Arcade Box shortcut: Activated, toggling the Island");
                    crate::link::publish_shortcut_used();
                    let activation_token = event
                        .options()
                        .get("activation_token")
                        .and_then(|value| value.try_clone().ok())
                        .and_then(|value| String::try_from(value).ok());
                    let payload = ShortcutActivation {
                        shortcut_id: SHORTCUT_ID,
                        activation_token,
                    };

                    super::with_island(&controller.app, move |window| {
                        super::toggle_island(window);
                        let _ = window.emit(ACTIVATED_EVENT, payload);
                    });
                }
                Some(event) => {
                    eprintln!(
                        "Arcade Box shortcut: Activated ignored, it is for shortcut `{}` in session {} (this session: {})",
                        event.shortcut_id(),
                        event.session_handle().as_str(),
                        own_session.as_deref().unwrap_or("<none>")
                    );
                }
                None => {
                    let _ = session.close().await;
                    crate::hyprland::remove_global_binding();
                    controller.publish_status(
                        "disconnected",
                        "The desktop shortcut event stream ended",
                        None,
                    );
                    return None;
                }
            },
            event = next_release => match event {
                Some(event) if event.shortcut_id() == SHORTCUT_ID
                    && Some(event.session_handle().as_str()) == own_session.as_deref() => {
                    press.deactivated();
                    eprintln!("Arcade Box shortcut: Deactivated");
                }
                Some(_) => {}
                None => {
                    let _ = session.close().await;
                    crate::hyprland::remove_global_binding();
                    controller.publish_status("disconnected", "The desktop shortcut event stream ended", None);
                    return None;
                }
            },
            update = next_update => match update {
                Some(new_trigger) => {
                    let _ = session.close().await;
                    return Some(new_trigger);
                }
                None => {
                    let _ = session.close().await;
                    controller.publish_status(
                        "stopped",
                        "The global shortcut worker stopped",
                        None,
                    );
                    return None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn settings_shows_the_saved_key_until_it_is_cleared() {
        assert_eq!(
            super::shown_trigger(None, "CTRL+ALT+space").as_deref(),
            Some("Ctrl+Alt+Space")
        );
        assert_eq!(super::shown_key("LOGO+ALT+k"), "Alt+Super+K");
        assert_eq!(
            super::shown_trigger(Some("Ctrl+Alt+Space".into()), "CTRL+ALT+space").as_deref(),
            Some("Ctrl+Alt+Space")
        );
        assert_eq!(super::shown_trigger(None, ""), None);
    }

    use super::*;

    fn method_error(name: &str) -> ashpd::Error {
        let message =
            ashpd::zbus::Message::method_call("/org/freedesktop/portal/desktop", "Register")
                .unwrap()
                .build(&())
                .unwrap();
        ashpd::Error::Zbus(ashpd::zbus::Error::MethodError(
            name.try_into().unwrap(),
            None,
            message,
        ))
    }

    #[test]
    fn a_portal_without_the_host_registry_still_binds_the_shortcut() {
        // BR-17: xdg-desktop-portal < 1.19 (Ubuntu 24.04) has GlobalShortcuts but no Registry.
        for error in [
            method_error("org.freedesktop.DBus.Error.UnknownMethod"),
            method_error("org.freedesktop.DBus.Error.UnknownInterface"),
            method_error("org.freedesktop.DBus.Error.UnknownObject"),
            ashpd::Error::PortalNotFound(
                "org.freedesktop.host.portal.Registry".try_into().unwrap(),
            ),
        ] {
            assert!(registry_unavailable(&error), "{error}");
        }
    }

    #[test]
    fn a_registry_that_refuses_the_app_is_still_an_error() {
        assert!(!registry_unavailable(&method_error(
            "org.freedesktop.portal.Error.Failed"
        )));
        assert!(!registry_unavailable(&method_error(
            "org.freedesktop.DBus.Error.AccessDenied"
        )));
        assert!(!registry_unavailable(&ashpd::Error::NoResponse));
    }

    #[test]
    fn a_held_key_toggles_once() {
        let start = Instant::now();
        let mut gate = PressGate::default();
        assert!(gate.activated(start));
        // Key repeat for three seconds: every 30 ms, never more than a second apart.
        for step in 1..100 {
            assert!(!gate.activated(start + Duration::from_millis(30 * step)));
        }
        gate.deactivated();
        assert!(gate.activated(start + Duration::from_secs(4)));
    }

    #[test]
    fn a_lost_release_does_not_wedge_the_shortcut() {
        let start = Instant::now();
        let mut gate = PressGate::default();
        assert!(gate.activated(start));
        // No Deactivated arrives (BR-1); the next press a second and a half later still toggles.
        assert!(gate.activated(start + Duration::from_millis(1500)));
    }
}
