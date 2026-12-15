//! Box's sounds (Arcade Link SPEC §8.8): a long job starting, each step of a batch, the job finishing or failing,
//! an instant job finishing, and an undo. Link's player applies every rule (off, volume, the OS's own sound
//! settings, bursts); Box only says what happened.

use arcade_core::jobs::{JobSnapshot, JobStatus};
use arcade_link::sound::{AppOverride, Sounds};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// A job that ends sooner than this is heard once, as an instant job; a longer one is heard starting.
pub const QUICK: Duration = Duration::from_secs(1);

/// Box's own Sounds choices, kept as the `sound_enabled`, `sound_volume` and `sound_frequent` preferences.
/// `None` follows the choice made for all Arcade apps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SoundSetting {
    pub enabled: Option<bool>,
    pub volume: Option<u8>,
    pub frequent: Option<bool>,
}

impl SoundSetting {
    /// The setting from the saved preferences; a missing or unreadable value follows the suite.
    pub fn read(setting: impl Fn(&str) -> Option<String>) -> SoundSetting {
        let flag = |key: &str| match setting(key).as_deref() {
            Some("true") => Some(true),
            Some("false") => Some(false),
            _ => None,
        };
        SoundSetting {
            enabled: flag("sound_enabled"),
            volume: setting("sound_volume")
                .and_then(|v| v.parse::<u8>().ok())
                .filter(|v| *v <= 100),
            frequent: flag("sound_frequent"),
        }
    }
}

/// Whether `value` is a saved value Box accepts for the sound preference `key`.
pub fn valid_preference(key: &str, value: &str) -> bool {
    match key {
        "sound_enabled" | "sound_frequent" => matches!(value, "same" | "true" | "false"),
        "sound_volume" => value == "same" || value.parse::<u8>().is_ok_and(|v| v <= 100),
        _ => false,
    }
}

/// Box's player, started on the first sound: Box waiting in the background never loads the sound library.
#[derive(Clone)]
pub struct Player {
    cell: Arc<OnceLock<Sounds>>,
    app: Arc<Mutex<AppOverride>>,
    start: Arc<dyn Fn() -> Sounds + Send + Sync>,
}

impl Player {
    /// The player for Box, through the system's sound output; it adds Box to the Windows Sound panel when it
    /// starts.
    pub fn system(setting: &SoundSetting) -> Player {
        Player::new(
            setting,
            Arc::new(|| {
                if let Some(data) = crate::link::data_dir() {
                    let _ = arcade_link::sound::register(
                        crate::installer::ME,
                        crate::installer::NAME,
                        &data,
                    );
                }
                Sounds::start(crate::installer::ME, &arcade_link::Locations::discover())
            }),
        )
    }

    pub fn new(setting: &SoundSetting, start: Arc<dyn Fn() -> Sounds + Send + Sync>) -> Player {
        Player {
            cell: Arc::new(OnceLock::new()),
            app: Arc::new(Mutex::new(app_override(setting))),
            start,
        }
    }

    fn get(&self) -> &Sounds {
        self.cell.get_or_init(|| {
            let s = (self.start)();
            s.set_override(*self.app.lock().unwrap_or_else(|e| e.into_inner()));
            s
        })
    }

    fn play(&self, event_id: &str) {
        self.get().play(event_id);
    }

    /// Settings changed: the next sound follows the new choices.
    pub fn set(&self, setting: &SoundSetting) {
        let app = app_override(setting);
        *self.app.lock().unwrap_or_else(|e| e.into_inner()) = app;
        if let Some(s) = self.cell.get() {
            s.set_override(app);
        }
    }

    #[cfg(test)]
    pub fn started(&self) -> bool {
        self.cell.get().is_some()
    }

    #[cfg(test)]
    pub fn sync(&self) {
        if let Some(s) = self.cell.get() {
            s.sync();
        }
    }
}

/// Box's own Sounds setting as Link reads it.
pub fn app_override(s: &SoundSetting) -> AppOverride {
    AppOverride {
        enabled: s.enabled,
        volume: s.volume.map(|v| v.min(100)),
        frequent: s.frequent,
    }
}

struct Running {
    since: Instant,
    announced: bool,
    step: Option<usize>,
}

/// What each running job has been heard as, so a job is one start, its steps and one ending.
#[derive(Default)]
pub struct Moments {
    jobs: HashMap<String, Running>,
}

impl Moments {
    /// A job changed. Returns true when it has just started running, so the caller calls [`Moments::due`] once
    /// [`QUICK`] has passed.
    pub fn update(&mut self, p: &Player, job: &JobSnapshot, now: Instant) -> bool {
        let step = job.detail.as_ref().and_then(|d| d.step);
        match job.status {
            JobStatus::Queued => false,
            JobStatus::Running | JobStatus::Cancelling => {
                let new = !self.jobs.contains_key(&job.id);
                let seen = self.jobs.entry(job.id.clone()).or_insert(Running {
                    since: now,
                    announced: false,
                    step,
                });
                if job.status == JobStatus::Running
                    && step.is_some_and(|s| seen.step.is_none_or(|before| s > before))
                {
                    if seen.announced {
                        p.play("box.step");
                    } else {
                        // The first finished step is heard as the job starting.
                        seen.announced = true;
                        p.play("box.start");
                    }
                }
                seen.step = step.or(seen.step);
                new
            }
            JobStatus::Succeeded => {
                let long = self
                    .jobs
                    .remove(&job.id)
                    .is_some_and(|r| r.announced || now.duration_since(r.since) >= QUICK);
                p.play(if long { "box.done" } else { "box.quick" });
                false
            }
            JobStatus::Failed | JobStatus::Interrupted => {
                self.jobs.remove(&job.id);
                p.play("box.fail");
                false
            }
            JobStatus::Cancelled => {
                self.jobs.remove(&job.id);
                false
            }
        }
    }

    /// [`QUICK`] after a job started: a job still running is heard starting.
    pub fn due(&mut self, p: &Player, id: &str, now: Instant) {
        if let Some(seen) = self.jobs.get_mut(id)
            && !seen.announced
            && now.duration_since(seen.since) >= QUICK
        {
            seen.announced = true;
            p.play("box.start");
        }
    }
}

struct State {
    player: Player,
    moments: Mutex<Moments>,
}

static STATE: OnceLock<State> = OnceLock::new();

/// Starts Box's sounds with the saved choices; nothing loads until the first sound.
pub fn init(setting: &SoundSetting) {
    let _ = STATE.set(State {
        player: Player::system(setting),
        moments: Mutex::new(Moments::default()),
    });
}

/// The Sounds choices changed in Settings.
pub fn set(setting: &SoundSetting) {
    if let Some(state) = STATE.get() {
        state.player.set(setting);
    }
}

/// A job update from the job manager.
pub fn job_update(job: &JobSnapshot) {
    let Some(state) = STATE.get() else { return };
    let started = state
        .moments
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .update(&state.player, job, Instant::now());
    if started {
        let id = job.id.clone();
        std::thread::spawn(move || {
            std::thread::sleep(QUICK);
            if let Some(state) = STATE.get() {
                state.moments.lock().unwrap_or_else(|e| e.into_inner()).due(
                    &state.player,
                    &id,
                    Instant::now(),
                );
            }
        });
    }
}

/// A change was undone.
pub fn undone() {
    if let Some(state) = STATE.get() {
        state.player.play("box.undo");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_core::jobs::JobDetail;
    use arcade_link::sound::testing::Recorder;
    use arcade_link::sound::{Options, OsGates};

    fn player(tag: &str, setting: &SoundSetting) -> (Recorder, Player) {
        let rec = Recorder::default();
        let (r, tag) = (rec.clone(), tag.to_string());
        let p = Player::new(
            setting,
            Arc::new(move || {
                let dir =
                    std::env::temp_dir().join(format!("box-sounds-{tag}-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&dir);
                let options = Options {
                    started: Instant::now() - Duration::from_secs(5),
                    os: OsGates::default,
                    ..Options::default()
                };
                Sounds::with(
                    "arcade.box",
                    &arcade_link::Locations::under(&dir),
                    Box::new(r.clone()),
                    options,
                )
            }),
        );
        (rec, p)
    }

    fn clips(rec: &Recorder) -> Vec<String> {
        rec.events().into_iter().map(|e| e.0).collect()
    }

    fn gap() {
        std::thread::sleep(Duration::from_millis(110));
    }

    fn job(id: &str, status: JobStatus, step: Option<usize>) -> JobSnapshot {
        JobSnapshot {
            id: id.into(),
            tool_id: "tool".into(),
            status,
            progress: None,
            message: None,
            detail: step.map(|step| JobDetail {
                steps: vec!["One".into(), "Two".into(), "Three".into()],
                step: Some(step),
                ..JobDetail::default()
            }),
            result: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn batch() {
        let (rec, p) = player("batch", &SoundSetting::default());
        let mut m = Moments::default();
        let t = Instant::now();
        assert!(!m.update(&p, &job("a", JobStatus::Queued, None), t));
        assert!(m.update(&p, &job("a", JobStatus::Running, Some(0)), t));
        m.due(&p, "a", t + QUICK);
        for step in 1..=3 {
            gap();
            m.update(&p, &job("a", JobStatus::Running, Some(step)), t + QUICK * 2);
        }
        gap();
        m.update(&p, &job("a", JobStatus::Succeeded, Some(3)), t + QUICK * 3);
        p.sync();
        assert_eq!(clips(&rec), ["go", "nav", "nav", "nav", "success"]);
    }

    #[test]
    fn instant() {
        let (rec, p) = player("instant", &SoundSetting::default());
        let mut m = Moments::default();
        let t = Instant::now();
        assert!(m.update(&p, &job("a", JobStatus::Running, None), t));
        m.update(&p, &job("a", JobStatus::Succeeded, None), t + QUICK / 4);
        m.due(&p, "a", t + QUICK);
        p.sync();
        assert_eq!(clips(&rec), ["pop"], "an instant job is one sound");
    }

    #[test]
    fn a_long_job_finishes_as_done_even_before_its_timer() {
        let (rec, p) = player("late", &SoundSetting::default());
        let mut m = Moments::default();
        let t = Instant::now();
        m.update(&p, &job("a", JobStatus::Running, None), t);
        m.update(&p, &job("a", JobStatus::Succeeded, None), t + QUICK * 2);
        p.sync();
        assert_eq!(clips(&rec), ["success"]);
    }

    #[test]
    fn a_step_before_the_timer_is_the_start() {
        let (rec, p) = player("early-step", &SoundSetting::default());
        let mut m = Moments::default();
        let t = Instant::now();
        m.update(&p, &job("a", JobStatus::Running, Some(0)), t);
        m.update(&p, &job("a", JobStatus::Running, Some(1)), t);
        m.due(&p, "a", t + QUICK);
        p.sync();
        assert_eq!(clips(&rec), ["go"], "started once, not started and stepped");
    }

    #[test]
    fn broken() {
        let (rec, p) = player("broken", &SoundSetting::default());
        let mut m = Moments::default();
        let t = Instant::now();
        m.update(&p, &job("a", JobStatus::Running, None), t);
        m.due(&p, "a", t + QUICK);
        gap();
        m.update(&p, &job("a", JobStatus::Failed, None), t + QUICK * 2);
        p.sync();
        assert_eq!(clips(&rec), ["go", "error"]);
    }

    #[test]
    fn a_cancelled_job_is_silent() {
        let (rec, p) = player("cancel", &SoundSetting::default());
        let mut m = Moments::default();
        let t = Instant::now();
        m.update(&p, &job("a", JobStatus::Running, None), t);
        m.update(&p, &job("a", JobStatus::Cancelling, None), t);
        m.update(&p, &job("a", JobStatus::Cancelled, None), t);
        m.due(&p, "a", t + QUICK);
        assert!(
            !p.started(),
            "nothing to hear leaves the sound library unloaded"
        );
        let _ = rec;
    }

    #[test]
    fn undo() {
        let (rec, p) = player("undo", &SoundSetting::default());
        p.play("box.undo");
        p.sync();
        assert_eq!(clips(&rec), ["undo"]);
    }

    #[test]
    fn the_setting_applies_to_the_started_player() {
        let (rec, p) = player("setting", &SoundSetting::default());
        p.set(&SoundSetting {
            volume: Some(30),
            ..SoundSetting::default()
        });
        p.play("box.undo");
        p.sync();
        let events = rec.events();
        assert_eq!(events.len(), 1);
        assert!((events[0].1 - 0.3).abs() < 0.05, "{}", events[0].1);
        gap();
        p.set(&SoundSetting {
            enabled: Some(false),
            ..SoundSetting::default()
        });
        p.play("box.undo");
        p.sync();
        assert_eq!(rec.events().len(), 1, "off is silent");
    }

    #[test]
    fn saved_choices_and_bad_values_follow_the_suite() {
        let saved = |pairs: &'static [(&'static str, &'static str)]| {
            move |key: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| v.to_string())
            }
        };
        assert_eq!(SoundSetting::read(saved(&[])), SoundSetting::default());
        assert_eq!(
            SoundSetting::read(saved(&[
                ("sound_enabled", "false"),
                ("sound_volume", "75"),
                ("sound_frequent", "true")
            ])),
            SoundSetting {
                enabled: Some(false),
                volume: Some(75),
                frequent: Some(true)
            }
        );
        assert_eq!(
            SoundSetting::read(saved(&[
                ("sound_enabled", "same"),
                ("sound_volume", "loud"),
                ("sound_frequent", "yes")
            ])),
            SoundSetting::default()
        );
        assert_eq!(
            SoundSetting::read(saved(&[("sound_volume", "250")])).volume,
            None,
            "out of range follows the suite"
        );
        assert!(valid_preference("sound_volume", "same"));
        assert!(valid_preference("sound_volume", "100"));
        assert!(!valid_preference("sound_volume", "101"));
        assert!(!valid_preference("sound_enabled", "on"));
        assert!(!valid_preference("theme", "true"));
    }
}
