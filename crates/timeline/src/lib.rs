//! The timeline file: the contract between the replay extractor and everything else.
//!
//! One `Timeline` describes one replay. All times are **demo ticks** (ticks since the
//! start of the recording), because that is what the game's replay viewer seeks by.
//! Players are referred to by their index into [`Timeline::players`].

use serde::{Deserialize, Serialize};

/// Bumped whenever the shape of the file changes incompatibly.
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Timeline {
    pub schema: u32,
    pub meta: Meta,
    pub players: Vec<Player>,
    /// Recorded match pauses as `[start_tick, end_tick]`. Demo ticks keep counting through them.
    pub pauses: Vec<[i32; 2]>,
    /// Sorted by tick.
    pub events: Vec<Event>,
    pub objectives: Vec<Objective>,
    pub samples: Samples,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meta {
    pub match_id: u64,
    pub map: String,
    pub build: i32,
    pub tick_rate: u32,
    pub total_ticks: i32,
    /// Tick at which the match clock reads 0:00.
    pub game_start_tick: i32,
    pub game_over_tick: Option<i32>,
    pub winning_team: Option<u8>,
    /// `server_tick - demo_tick`, from damage messages. Engine game time is
    /// `(tick + offset - paused ticks so far) / tick_rate`.
    pub server_tick_offset: i32,
    pub extractor: String,
    pub parser: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Player {
    pub name: String,
    pub hero_id: u32,
    pub hero: String,
    /// 2 = Hidden King, 3 = Archmother.
    pub team: u8,
    pub lane: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub tick: i32,
    #[serde(flatten)]
    pub kind: EventKind,
}

/// Index into [`Timeline::players`].
pub type PlayerIx = u8;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventKind {
    Kill {
        victim: PlayerIx,
        /// The player credited with the kill (the message's scorer, falling back to its attacker).
        killer: Option<PlayerIx>,
        assisters: Vec<PlayerIx>,
        x: f32,
        y: f32,
        bounty: i32,
        first_blood: bool,
    },
    /// Hero-to-hero damage, summed per attacker/victim pair over a short bucket.
    Damage {
        attacker: PlayerIx,
        victim: PlayerIx,
        amount: i32,
        /// Victim position.
        x: f32,
        y: f32,
    },
    /// Damage dealt to an objective by heroes, summed over a short bucket.
    ObjectiveDamage {
        objective: u16,
        amount: i32,
        attackers: Vec<PlayerIx>,
    },
    ObjectiveKilled {
        objective: u16,
        killer: Option<PlayerIx>,
        gold: i32,
    },
    /// An ultimate went on cooldown.
    UltCast {
        player: PlayerIx,
        x: f32,
        y: f32,
    },
    StreakEnded {
        player: PlayerIx,
    },
    Respawn {
        player: PlayerIx,
    },
    MidbossSpawn,
    /// A player picked up one of the rejuvenator drops.
    RejuvPickup {
        player: PlayerIx,
        team: u8,
        killing_team: u8,
    },
    RejuvEnd {
        player: PlayerIx,
    },
    UrnPickup {
        player: Option<PlayerIx>,
        team: u8,
    },
    UrnReturned {
        player: Option<PlayerIx>,
        team: u8,
        gold: i32,
    },
    RiftCaptured {
        team: u8,
        gold: i32,
    },
    GameOver {
        winning_team: u8,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectiveKind {
    Guardian,
    Walker,
    BaseGuardian,
    Shrine,
    Patron,
    MidBoss,
}

impl ObjectiveKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Guardian => "guardian",
            Self::Walker => "walker",
            Self::BaseGuardian => "base guardian",
            Self::Shrine => "shrine",
            Self::Patron => "patron",
            Self::MidBoss => "mid boss",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Objective {
    pub kind: ObjectiveKind,
    /// Owning team; 4 for the neutral mid boss.
    pub team: u8,
    pub lane: i32,
    pub x: f32,
    pub y: f32,
    pub spawn_tick: i32,
    pub killed_tick: Option<i32>,
    /// Health changes as `[tick, health]`, thinned to at most one point per sample interval.
    pub health: Vec<[i32; 2]>,
    pub max_health: i32,
}

/// Player state sampled at a fixed interval, stored column-wise to keep the file small.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Samples {
    /// Ticks between samples.
    pub interval: i32,
    pub ticks: Vec<i32>,
    /// One entry per player, each as long as `ticks`.
    pub players: Vec<PlayerSamples>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlayerSamples {
    pub x: Vec<i32>,
    pub y: Vec<i32>,
    pub health: Vec<i32>,
    pub max_health: Vec<i32>,
    pub net_worth: Vec<i32>,
    /// 1 if alive.
    pub alive: Vec<u8>,
    /// 1 if holding the rejuvenator buff.
    pub rejuv: Vec<u8>,
}

impl Timeline {
    /// Paused ticks strictly before `tick`.
    pub fn paused_ticks_before(&self, tick: i32) -> i32 {
        self.pauses
            .iter()
            .map(|&[start, end]| (tick.min(end) - start).max(0))
            .sum()
    }

    /// Seconds on the in-game match clock at `tick` (negative before the match starts).
    pub fn match_seconds(&self, tick: i32) -> f64 {
        let start = self.meta.game_start_tick;
        let paused = self.paused_ticks_before(tick) - self.paused_ticks_before(start);
        f64::from(tick - start - paused) / f64::from(self.meta.tick_rate)
    }

    /// The demo tick at which the match clock reads `seconds`. Inverse of [`Self::match_seconds`].
    pub fn tick_at_match_seconds(&self, seconds: f64) -> i32 {
        let start = self.meta.game_start_tick;
        let mut tick = start + (seconds * f64::from(self.meta.tick_rate)).round() as i32;
        let mut pauses: Vec<[i32; 2]> = self.pauses.clone();
        pauses.sort();
        for [pause_start, pause_end] in pauses {
            // A pause that the clock has reached (after the match start) pushes the tick later.
            if pause_start >= start && pause_start < tick {
                tick += pause_end - pause_start;
            }
        }
        tick.clamp(0, self.meta.total_ticks.max(0))
    }

    /// The match clock as `m:ss`.
    pub fn match_clock(&self, tick: i32) -> String {
        let seconds = self.match_seconds(tick);
        let sign = if seconds < 0.0 { "-" } else { "" };
        let total = seconds.abs().floor() as i64;
        format!("{sign}{}:{:02}", total / 60, total % 60)
    }

    /// Index of the last sample at or before `tick`.
    pub fn sample_index(&self, tick: i32) -> Option<usize> {
        match self.samples.ticks.binary_search(&tick) {
            Ok(i) => Some(i),
            Err(0) => None,
            Err(i) => Some(i - 1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timeline_with_pause() -> Timeline {
        Timeline {
            schema: SCHEMA_VERSION,
            meta: Meta {
                match_id: 1,
                map: "start".into(),
                build: 0,
                tick_rate: 64,
                total_ticks: 10_000,
                game_start_tick: 64,
                game_over_tick: None,
                winning_team: None,
                server_tick_offset: 0,
                extractor: "test".into(),
                parser: "test".into(),
            },
            players: vec![],
            pauses: vec![[1000, 1640]],
            events: vec![],
            objectives: vec![],
            samples: Samples {
                interval: 16,
                ticks: vec![0, 16, 32],
                players: vec![],
            },
        }
    }

    #[test]
    fn match_clock_skips_recorded_pauses() {
        let t = timeline_with_pause();
        assert_eq!(t.match_clock(64), "0:00");
        assert_eq!(t.match_clock(0), "-0:01");
        assert_eq!(t.match_clock(64 + 64 * 10), "0:10");
        // Clock is frozen during the pause, and ten seconds are lost after it.
        assert_eq!(t.match_seconds(1000), t.match_seconds(1640));
        assert_eq!(t.match_seconds(1640 + 64) - t.match_seconds(1000), 1.0);
    }

    #[test]
    fn a_match_clock_reading_maps_back_to_its_tick() {
        let t = timeline_with_pause();
        for tick in [64, 500, 999, 1700, 5000] {
            assert_eq!(t.tick_at_match_seconds(t.match_seconds(tick)), tick);
        }
    }

    #[test]
    fn sample_index_finds_the_sample_at_or_before() {
        let t = timeline_with_pause();
        assert_eq!(t.sample_index(0), Some(0));
        assert_eq!(t.sample_index(20), Some(1));
        assert_eq!(t.sample_index(999), Some(2));
        assert_eq!(t.sample_index(-5), None);
    }

    #[test]
    fn events_round_trip_with_a_type_tag() {
        let event = Event {
            tick: 7,
            kind: EventKind::RiftCaptured { team: 2, gold: 100 },
        };
        let json = serde_json::to_string(&event).unwrap();
        assert_eq!(
            json,
            r#"{"tick":7,"type":"rift_captured","team":2,"gold":100}"#
        );
        let back: Event = serde_json::from_str(&json).unwrap();
        assert_eq!(back.tick, 7);
    }
}
