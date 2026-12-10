//! Tunable numbers for clustering and interest scoring.
//!
//! These are starting values, not measurements. They are data so they can be
//! retuned (or overridden from a JSON file) without touching the logic.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScoringConfig {
    /// Map units: damage this close to a fight's centre joins it.
    pub fight_radius: f32,
    /// A fight ends after this long without nearby damage.
    pub fight_gap_seconds: f32,
    /// A killless skirmish must deal this fraction of the participants' combined max health.
    pub min_fight_intensity: f32,
    /// Objective damage with gaps shorter than this is one push.
    pub push_gap_seconds: f32,
    /// A push that does not kill must remove this fraction of the objective's max health.
    pub min_push_fraction: f32,
    /// A kill streak this long counts as a shutdown when it ends.
    pub shutdown_streak: u32,
    pub weights: Weights,
    pub focus: FocusWeights,
}

impl Default for ScoringConfig {
    fn default() -> Self {
        Self {
            fight_radius: 2500.0,
            fight_gap_seconds: 6.0,
            min_fight_intensity: 0.25,
            push_gap_seconds: 12.0,
            min_push_fraction: 0.25,
            shutdown_streak: 5,
            weights: Weights::default(),
            focus: FocusWeights::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Weights {
    pub kill: f32,
    /// Per kill beyond the second by the same hero.
    pub multi_kill: f32,
    /// Per hero beyond four.
    pub participant: f32,
    /// Maximum, reached when damage equals the participants' combined max health.
    pub intensity: f32,
    /// Maximum, reached when bounties total a quarter of the average net worth.
    pub bounty: f32,
    pub shutdown: f32,
    pub first_blood: f32,
    pub ultimate: f32,
    pub ultimate_cap: f32,
    pub guardian_falls: f32,
    pub walker_falls: f32,
    pub base_guardian_falls: f32,
    pub shrine_falls: f32,
    pub patron_phase: f32,
    pub game_ending: f32,
    pub midboss_kill: f32,
    pub rejuv_steal: f32,
    /// Maximum for an objective that is hurt but survives.
    pub objective_pressure: f32,
    /// Maximum, reached when the lead moves by 5% of all net worth.
    pub swing: f32,
    pub close_call: f32,
    pub rejuv_multiplier: f32,
    pub early_game_multiplier: f32,
    pub late_game_multiplier: f32,
}

impl Default for Weights {
    fn default() -> Self {
        Self {
            kill: 12.0,
            multi_kill: 10.0,
            participant: 3.0,
            intensity: 15.0,
            bounty: 15.0,
            shutdown: 10.0,
            first_blood: 10.0,
            ultimate: 4.0,
            ultimate_cap: 16.0,
            guardian_falls: 10.0,
            walker_falls: 20.0,
            base_guardian_falls: 15.0,
            shrine_falls: 20.0,
            patron_phase: 35.0,
            game_ending: 50.0,
            midboss_kill: 25.0,
            rejuv_steal: 20.0,
            objective_pressure: 10.0,
            swing: 20.0,
            close_call: 6.0,
            rejuv_multiplier: 1.2,
            early_game_multiplier: 0.8,
            late_game_multiplier: 1.2,
        }
    }
}

/// How the hero to watch is chosen within a fight. The highest total wins.
///
/// The aim is the hero who makes the play and lives: a camera on someone who dies
/// spends the rest of the fight on a death screen.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FocusWeights {
    /// For dealing all of the fight's hero damage; scaled by the hero's share.
    pub damage_share: f32,
    pub kill: f32,
    pub assist: f32,
    /// Subtracted if the hero dies in the fight at all.
    pub death: f32,
    /// Subtracted on top, scaled by how much of the fight was left when they died.
    pub early_death: f32,
}

impl Default for FocusWeights {
    fn default() -> Self {
        Self {
            damage_share: 2.0,
            kill: 1.0,
            assist: 0.25,
            death: 2.0,
            early_death: 2.0,
        }
    }
}
