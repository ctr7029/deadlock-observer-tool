//! Deadlock Observer Tool: desktop app backend.
//!
//! Owns the loaded replay, the playback clock and the scheduler. The window polls
//! [`poll`] for a snapshot and sends [`Action`]s; global hotkeys send the same actions,
//! so the tool can be driven while the game has focus.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod console;
mod hotkeys;
mod replay;

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

use dlobs_core::{AnchorSource, Card, Moment, PlaybackClock, Scheduler, SyncState};
use dlobs_timeline::Timeline;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;

/// Playback speeds the speed keys step through.
const SPEEDS: [f64; 7] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0];
/// A jump lands this long before the moment's cue, so there is time to move the camera.
const JUMP_LEAD_SECONDS: f64 = 2.0;

pub struct Session {
    pub timeline: Timeline,
    pub moments: Vec<Moment>,
    pub clock: PlaybackClock,
    pub scheduler: Scheduler,
}

pub struct AppState {
    started: Instant,
    pub session: Mutex<Option<Session>>,
    /// Match clock, in seconds, that the sync key anchors to.
    sync_seconds: Mutex<f64>,
    pub console: Mutex<Option<console::Tail>>,
    pub hotkeys: Mutex<Vec<hotkeys::HotkeyInfo>>,
}

impl AppState {
    /// Monotonic seconds since the app started.
    pub fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JumpTarget {
    Primary,
    Next,
    Previous,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    TogglePause,
    /// Shift the clock by this many seconds of replay time.
    Nudge {
        seconds: f64,
    },
    SpeedStep {
        up: bool,
    },
    SetSpeed {
        speed: f64,
    },
    /// "The replay is at the sync clock right now."
    Sync,
    /// Set the sync clock (match seconds) and anchor to it.
    SyncAt {
        seconds: f64,
    },
    /// Set the sync clock without anchoring.
    SetSyncClock {
        seconds: f64,
    },
    /// Move the tool's clock to a demo tick.
    Seek {
        tick: f64,
    },
    Jump {
        target: JumpTarget,
    },
    JumpTo {
        moment: u32,
    },
    Pin,
    Dismiss,
    Horizon {
        delta: f32,
    },
}

#[derive(Serialize)]
struct Snapshot {
    tick: f64,
    paused: bool,
    timescale: f64,
    sync: SyncState,
    source: AnchorSource,
    anchor_age: f64,
    horizon_seconds: f32,
    preroll_seconds: f32,
    floor_score: f32,
    sync_seconds: f64,
    cards: Vec<Card>,
    more: usize,
    console_log: Option<String>,
}

/// The tick a jump to `moment` should land on.
fn jump_tick(session: &Session, moment: &Moment) -> f64 {
    let rate = f64::from(session.timeline.meta.tick_rate.max(1));
    let lead = f64::from(session.scheduler.preroll_seconds) + JUMP_LEAD_SECONDS;
    (f64::from(moment.start_tick) - lead * rate).max(0.0)
}

fn find_jump_target(session: &Session, target: JumpTarget, tick: f64) -> Option<&Moment> {
    let rate = f64::from(session.timeline.meta.tick_rate.max(1));
    let floor = session.scheduler.floor_score;
    let mut worthy = session.moments.iter().filter(|m| m.score >= floor);
    match target {
        JumpTarget::Primary => session
            .scheduler
            .primary()
            .and_then(|id| session.moments.get(id as usize))
            .or_else(|| worthy.find(|m| jump_tick(session, m) > tick + rate)),
        JumpTarget::Next => worthy.find(|m| jump_tick(session, m) > tick + rate),
        JumpTarget::Previous => worthy
            .filter(|m| jump_tick(session, m) < tick - rate)
            .last(),
    }
}

/// Move the tool's clock to just before `moment` and put the matching console command
/// on the clipboard. The tool cannot seek the game itself.
fn jump(app: &AppHandle, session: &mut Session, moment_id: u32, now: f64) -> Option<String> {
    let moment = session.moments.get(moment_id as usize)?.clone();
    let tick = jump_tick(session, &moment).round();
    session.clock.anchor(tick, now, AnchorSource::Manual);
    let command = format!("demo_gototick {}", tick as i64);
    let copied = app.clipboard().write_text(command.clone()).is_ok();
    let clock = session.timeline.match_clock(moment.start_tick);
    Some(if copied {
        format!(
            "{} at {clock}: `{command}` copied. Paste it in the game console.",
            moment.title
        )
    } else {
        format!(
            "{} at {clock}: run `{command}` in the game console.",
            moment.title
        )
    })
}

/// Apply an action from the window or a hotkey. Returns a message worth showing.
pub fn apply(app: &AppHandle, action: Action) -> Option<String> {
    let state = app.state::<AppState>();
    let now = state.now();
    let mut guard = state.session.lock().ok()?;
    let session = guard.as_mut()?;
    let tick = session.clock.tick_at(now);
    match action {
        Action::TogglePause => session.clock.toggle_paused(now),
        Action::Nudge { seconds } => session.clock.nudge(seconds, now),
        Action::SpeedStep { up } => {
            let current = session.clock.timescale();
            let next = if up {
                SPEEDS.iter().copied().find(|s| *s > current + 1e-6)
            } else {
                SPEEDS.iter().copied().rev().find(|s| *s < current - 1e-6)
            };
            if let Some(speed) = next {
                session.clock.set_timescale(speed, now);
                return Some(format!("Speed {speed}×"));
            }
        }
        Action::SetSpeed { speed } => session.clock.set_timescale(speed, now),
        Action::Sync | Action::SyncAt { .. } => {
            let mut sync_seconds = state.sync_seconds.lock().ok()?;
            if let Action::SyncAt { seconds } = action {
                *sync_seconds = seconds;
            }
            let tick = session.timeline.tick_at_match_seconds(*sync_seconds);
            session
                .clock
                .anchor(f64::from(tick), now, AnchorSource::Manual);
            session.clock.set_paused(false, now);
            session.scheduler.reset();
            return Some(format!("Synced at {}", session.timeline.match_clock(tick)));
        }
        Action::SetSyncClock { seconds } => *state.sync_seconds.lock().ok()? = seconds,
        Action::Seek { tick } => {
            session.clock.anchor(tick, now, AnchorSource::Manual);
            session.scheduler.reset();
        }
        Action::Jump { target } => {
            let id = find_jump_target(session, target, tick).map(|m| m.id)?;
            return jump(app, session, id, now);
        }
        Action::JumpTo { moment } => return jump(app, session, moment, now),
        Action::Pin => session.scheduler.toggle_pin(),
        Action::Dismiss => session.scheduler.dismiss_primary(),
        Action::Horizon { delta } => {
            session.scheduler.adjust_horizon(delta);
            return Some(format!(
                "Warning {} s ahead",
                session.scheduler.horizon_seconds
            ));
        }
    }
    None
}

#[tauri::command]
fn act(app: AppHandle, action: Action) -> Option<String> {
    apply(&app, action)
}

#[tauri::command]
fn poll(state: State<'_, AppState>) -> Option<Snapshot> {
    let now = state.now();
    let mut guard = state.session.lock().ok()?;
    let session = guard.as_mut()?;
    let tick = session.clock.tick_at(now);
    let schedule = session.scheduler.update(
        &session.moments,
        tick,
        session.timeline.meta.tick_rate,
        session.clock.timescale(),
    );
    Some(Snapshot {
        tick,
        paused: session.clock.paused(),
        timescale: session.clock.timescale(),
        sync: session.clock.sync_state(now),
        source: session.clock.source(),
        anchor_age: session.clock.anchor_age(now),
        horizon_seconds: session.scheduler.horizon_seconds,
        preroll_seconds: session.scheduler.preroll_seconds,
        floor_score: session.scheduler.floor_score,
        sync_seconds: state.sync_seconds.lock().map(|s| *s).unwrap_or(0.0),
        cards: schedule.cards,
        more: schedule.more,
        console_log: state
            .console
            .lock()
            .ok()
            .and_then(|tail| tail.as_ref().map(|t| t.path.display().to_string())),
    })
}

#[derive(Serialize)]
struct ReplayView {
    path: String,
    from_cache: bool,
    timeline: Timeline,
    moments: Vec<Moment>,
}

#[tauri::command]
async fn open_replay(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<ReplayView, String> {
    let cache_dir = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("timelines");
    let source = PathBuf::from(&path);
    let loaded = tauri::async_runtime::spawn_blocking(move || replay::load(&source, &cache_dir))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))?;

    let view = ReplayView {
        path,
        from_cache: loaded.from_cache,
        timeline: loaded.timeline.clone(),
        moments: loaded.moments.clone(),
    };
    let meta = &loaded.timeline.meta;
    let clock = PlaybackClock::new(meta.tick_rate, meta.total_ticks);
    *state.session.lock().map_err(|e| e.to_string())? = Some(Session {
        timeline: loaded.timeline,
        moments: loaded.moments,
        clock,
        scheduler: Scheduler::default(),
    });
    *state.sync_seconds.lock().map_err(|e| e.to_string())? = 0.0;
    Ok(view)
}

/// Start or stop following the game's console log (experimental).
#[tauri::command]
fn set_console_log(state: State<'_, AppState>, path: Option<String>) -> Result<(), String> {
    let tail = path
        .map(|p| console::Tail::start_at_end(PathBuf::from(p)))
        .transpose()
        .map_err(|e| format!("{e:#}"))?;
    *state.console.lock().map_err(|e| e.to_string())? = tail;
    Ok(())
}

#[tauri::command]
fn hotkeys(state: State<'_, AppState>) -> Vec<hotkeys::HotkeyInfo> {
    state.hotkeys.lock().map(|h| h.clone()).unwrap_or_default()
}

#[derive(Serialize, Default)]
struct Startup {
    /// A replay given on the command line.
    path: Option<String>,
    /// `--at m:ss`: start synced and playing at this match clock.
    at_seconds: Option<f64>,
}

fn parse_clock(text: &str) -> Option<f64> {
    let mut seconds = 0.0;
    for part in text.split(':') {
        seconds = seconds * 60.0 + part.trim().parse::<f64>().ok()?;
    }
    Some(seconds)
}

#[tauri::command]
fn startup() -> Startup {
    let mut startup = Startup::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--at" {
            startup.at_seconds = args.next().as_deref().and_then(parse_clock);
        } else if !arg.starts_with('-') && startup.path.is_none() {
            startup.path = Some(arg);
        }
    }
    startup
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(AppState {
            started: Instant::now(),
            session: Mutex::new(None),
            sync_seconds: Mutex::new(0.0),
            console: Mutex::new(None),
            hotkeys: Mutex::new(Vec::new()),
        })
        .setup(|app| {
            hotkeys::install(app.handle())?;
            console::spawn(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            act,
            poll,
            open_replay,
            set_console_log,
            hotkeys,
            startup
        ])
        .run(tauri::generate_context!())
        .expect("error while running the Deadlock Observer Tool");
}

/// Show a short message in the window (used by hotkeys, which have no return path).
pub fn toast(app: &AppHandle, message: String) {
    let _ = app.emit("toast", message);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clocks_parse_as_minutes_and_seconds() {
        assert_eq!(parse_clock("26:40"), Some(1600.0));
        assert_eq!(parse_clock("90"), Some(90.0));
        assert_eq!(parse_clock("1:02:03"), Some(3723.0));
        assert_eq!(parse_clock("soon"), None);
    }
}
