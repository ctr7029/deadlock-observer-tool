//! The tool's model of where the replay viewer currently is.
//!
//! The clock free-runs from its last **anchor** (a moment at which the true demo
//! tick was learned). Callers pass the current time in seconds from any monotonic
//! source, which keeps this module testable.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorSource {
    /// Nothing has set the position yet.
    None,
    /// The observer pressed a sync or nudge key.
    Manual,
    /// A demo tick read from the game's console log.
    ConsoleLog,
    /// The tool itself asked for a seek to a known tick.
    Jump,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncState {
    /// An automatic anchor arrived recently.
    Locked,
    /// Running from an old or manual anchor.
    FreeRunning,
    /// Never anchored.
    Lost,
}

/// Automatic anchors older than this no longer count as locked.
const LOCK_SECONDS: f64 = 30.0;

#[derive(Debug, Clone)]
pub struct PlaybackClock {
    tick_rate: f64,
    total_ticks: f64,
    anchor_tick: f64,
    anchor_time: f64,
    timescale: f64,
    paused: bool,
    source: AnchorSource,
}

impl PlaybackClock {
    pub fn new(tick_rate: u32, total_ticks: i32) -> Self {
        Self {
            tick_rate: f64::from(tick_rate.max(1)),
            total_ticks: f64::from(total_ticks.max(0)),
            anchor_tick: 0.0,
            anchor_time: 0.0,
            timescale: 1.0,
            paused: true,
            source: AnchorSource::None,
        }
    }

    /// The estimated demo tick at `now`.
    pub fn tick_at(&self, now: f64) -> f64 {
        let elapsed = if self.paused {
            0.0
        } else {
            (now - self.anchor_time).max(0.0)
        };
        (self.anchor_tick + elapsed * self.tick_rate * self.timescale).clamp(0.0, self.total_ticks)
    }

    /// Re-base the clock on its current estimate, so a rate change does not move it.
    fn rebase(&mut self, now: f64) {
        self.anchor_tick = self.tick_at(now);
        self.anchor_time = now;
    }

    /// The viewer is known to be at `tick` right now.
    pub fn anchor(&mut self, tick: f64, now: f64, source: AnchorSource) {
        self.anchor_tick = tick.clamp(0.0, self.total_ticks);
        self.anchor_time = now;
        self.source = source;
    }

    pub fn set_paused(&mut self, paused: bool, now: f64) {
        self.rebase(now);
        self.paused = paused;
    }

    pub fn toggle_paused(&mut self, now: f64) {
        self.set_paused(!self.paused, now);
    }

    pub fn set_timescale(&mut self, timescale: f64, now: f64) {
        self.rebase(now);
        self.timescale = timescale.clamp(0.1, 16.0);
    }

    /// Shift the estimate by `seconds` of replay time.
    pub fn nudge(&mut self, seconds: f64, now: f64) {
        let tick = self.tick_at(now) + seconds * self.tick_rate;
        self.anchor(tick, now, AnchorSource::Manual);
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn timescale(&self) -> f64 {
        self.timescale
    }

    pub fn source(&self) -> AnchorSource {
        self.source
    }

    /// Seconds since the last anchor.
    pub fn anchor_age(&self, now: f64) -> f64 {
        (now - self.anchor_time).max(0.0)
    }

    pub fn sync_state(&self, now: f64) -> SyncState {
        match self.source {
            AnchorSource::None => SyncState::Lost,
            AnchorSource::ConsoleLog | AnchorSource::Jump
                if self.anchor_age(now) <= LOCK_SECONDS =>
            {
                SyncState::Locked
            }
            _ => SyncState::FreeRunning,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_runs_at_the_tick_rate_and_timescale() {
        let mut clock = PlaybackClock::new(64, 100_000);
        clock.anchor(1000.0, 10.0, AnchorSource::Manual);
        clock.set_paused(false, 10.0);
        assert_eq!(clock.tick_at(11.0), 1064.0);
        clock.set_timescale(2.0, 11.0);
        assert_eq!(clock.tick_at(12.0), 1064.0 + 128.0);
    }

    #[test]
    fn pausing_freezes_and_resuming_continues() {
        let mut clock = PlaybackClock::new(64, 100_000);
        clock.anchor(0.0, 0.0, AnchorSource::Manual);
        clock.set_paused(false, 0.0);
        clock.set_paused(true, 5.0);
        assert_eq!(clock.tick_at(60.0), 320.0);
        clock.set_paused(false, 60.0);
        assert_eq!(clock.tick_at(61.0), 384.0);
    }

    #[test]
    fn nudge_shifts_by_replay_seconds_and_clamps_to_the_replay() {
        let mut clock = PlaybackClock::new(64, 1000);
        clock.anchor(500.0, 0.0, AnchorSource::ConsoleLog);
        clock.nudge(-0.25, 0.0);
        assert_eq!(clock.tick_at(0.0), 484.0);
        clock.nudge(100.0, 0.0);
        assert_eq!(clock.tick_at(0.0), 1000.0);
    }

    #[test]
    fn sync_state_reflects_source_and_age() {
        let mut clock = PlaybackClock::new(64, 1000);
        assert_eq!(clock.sync_state(0.0), SyncState::Lost);
        clock.anchor(10.0, 0.0, AnchorSource::ConsoleLog);
        assert_eq!(clock.sync_state(5.0), SyncState::Locked);
        assert_eq!(clock.sync_state(31.0), SyncState::FreeRunning);
        clock.anchor(10.0, 40.0, AnchorSource::Manual);
        assert_eq!(clock.sync_state(40.0), SyncState::FreeRunning);
    }
}
