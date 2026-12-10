//! Decides which moments to show as cards at a given playback position, and which
//! one is the primary recommendation.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::moments::Moment;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardState {
    Upcoming,
    Live,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Card {
    pub moment_id: u32,
    pub state: CardState,
    /// Real seconds until the camera should be there (upcoming), or replay seconds since the start (live).
    pub seconds: f32,
    pub primary: bool,
    pub pinned: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Schedule {
    /// Primary first, then by start time.
    pub cards: Vec<Card>,
    /// Qualifying moments that did not fit.
    pub more: usize,
}

#[derive(Debug, Clone)]
pub struct Scheduler {
    /// How far ahead to warn, in real seconds.
    pub horizon_seconds: f32,
    /// How early the camera should be settled before first contact, in replay seconds.
    pub preroll_seconds: f32,
    pub max_cards: usize,
    /// Moments scoring below this never get a card.
    pub floor_score: f32,
    /// A rival must beat the live primary by this factor to replace it.
    pub hysteresis: f32,
    primary: Option<u32>,
    pinned: Option<u32>,
    dismissed: HashSet<u32>,
}

impl Default for Scheduler {
    fn default() -> Self {
        Self {
            horizon_seconds: 15.0,
            preroll_seconds: 3.0,
            max_cards: 3,
            floor_score: 20.0,
            hysteresis: 1.5,
            primary: None,
            pinned: None,
            dismissed: HashSet::new(),
        }
    }
}

impl Scheduler {
    pub fn primary(&self) -> Option<u32> {
        self.primary
    }

    /// Keep the current primary until it ends. Pinning again unpins.
    pub fn toggle_pin(&mut self) {
        self.pinned = if self.pinned.is_some() {
            None
        } else {
            self.primary
        };
    }

    /// Hide the current primary for the rest of the session.
    pub fn dismiss_primary(&mut self) {
        if let Some(id) = self.primary.take() {
            self.dismissed.insert(id);
            if self.pinned == Some(id) {
                self.pinned = None;
            }
        }
    }

    pub fn reset(&mut self) {
        self.primary = None;
        self.pinned = None;
        self.dismissed.clear();
    }

    pub fn adjust_horizon(&mut self, delta_seconds: f32) {
        self.horizon_seconds = (self.horizon_seconds + delta_seconds).clamp(5.0, 60.0);
    }

    /// Cards for playback position `tick`. `moments` must be sorted by start tick.
    pub fn update(
        &mut self,
        moments: &[Moment],
        tick: f64,
        tick_rate: u32,
        timescale: f64,
    ) -> Schedule {
        let rate = f64::from(tick_rate.max(1));
        let speed = timescale.max(0.1);
        let preroll = f64::from(self.preroll_seconds) * rate;
        // The warning stays `horizon_seconds` of real time at any playback speed.
        let horizon = f64::from(self.horizon_seconds) * rate * speed;

        let visible: Vec<&Moment> = moments
            .iter()
            .filter(|m| m.score >= self.floor_score && !self.dismissed.contains(&m.id))
            .filter(|m| {
                tick <= f64::from(m.end_tick) && tick >= f64::from(m.start_tick) - preroll - horizon
            })
            .collect();
        let is_live = |m: &Moment| tick >= f64::from(m.start_tick);
        let find = |id: Option<u32>| id.and_then(|id| visible.iter().copied().find(|m| m.id == id));

        if find(self.pinned).is_none() {
            self.pinned = None;
        }
        let best_live = visible
            .iter()
            .copied()
            .filter(|m| is_live(m))
            .max_by(|a, b| a.score.total_cmp(&b.score));
        let primary = if let Some(pinned) = find(self.pinned) {
            Some(pinned)
        } else if let Some(current) = find(self.primary).filter(|m| is_live(m)) {
            // Do not pull the observer off a live moment for a marginally better one.
            match best_live {
                Some(rival) if rival.score > current.score * self.hysteresis => Some(rival),
                _ => Some(current),
            }
        } else if let Some(live) = best_live {
            Some(live)
        } else {
            // Nothing live: go to the next one, unless something much bigger overlaps it.
            let next = visible.first().copied();
            next.map(|first| {
                visible
                    .iter()
                    .copied()
                    .filter(|m| {
                        m.start_tick <= first.end_tick && m.score > first.score * self.hysteresis
                    })
                    .max_by(|a, b| a.score.total_cmp(&b.score))
                    .unwrap_or(first)
            })
        };
        self.primary = primary.map(|m| m.id);

        let mut ordered: Vec<&Moment> = Vec::with_capacity(visible.len());
        ordered.extend(primary);
        ordered.extend(
            visible
                .iter()
                .copied()
                .filter(|m| Some(m.id) != self.primary),
        );

        let more = ordered.len().saturating_sub(self.max_cards);
        let cards = ordered
            .into_iter()
            .take(self.max_cards)
            .map(|m| {
                let live = is_live(m);
                let seconds = if live {
                    (tick - f64::from(m.start_tick)) / rate
                } else {
                    ((f64::from(m.start_tick) - preroll - tick) / (rate * speed)).max(0.0)
                };
                Card {
                    moment_id: m.id,
                    state: if live {
                        CardState::Live
                    } else {
                        CardState::Upcoming
                    },
                    seconds: seconds as f32,
                    primary: Some(m.id) == self.primary,
                    pinned: Some(m.id) == self.pinned,
                }
            })
            .collect();
        Schedule { cards, more }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moments::MomentKind;

    fn moment(id: u32, start: i32, end: i32, score: f32) -> Moment {
        Moment {
            id,
            kind: MomentKind::Fight,
            start_tick: start,
            peak_tick: start,
            end_tick: end,
            x: 0.0,
            y: 0.0,
            score,
            reasons: vec![],
            title: String::new(),
            place: String::new(),
            participants: vec![],
            kills: 0,
            focus: None,
        }
    }

    const RATE: u32 = 64;

    #[test]
    fn a_moment_appears_one_horizon_before_its_cue_and_leaves_when_it_ends() {
        let moments = [moment(0, 6400, 7040, 50.0)];
        let mut scheduler = Scheduler::default();
        // Cue is 3 s before the start; the horizon is 15 s before that.
        let appears_at = 6400.0 - (3.0 + 15.0) * 64.0;
        assert!(
            scheduler
                .update(&moments, appears_at - 1.0, RATE, 1.0)
                .cards
                .is_empty()
        );
        let schedule = scheduler.update(&moments, appears_at, RATE, 1.0);
        assert_eq!(schedule.cards[0].state, CardState::Upcoming);
        assert_eq!(schedule.cards[0].seconds, 15.0);
        assert_eq!(
            scheduler.update(&moments, 6500.0, RATE, 1.0).cards[0].state,
            CardState::Live
        );
        assert!(
            scheduler
                .update(&moments, 7041.0, RATE, 1.0)
                .cards
                .is_empty()
        );
    }

    #[test]
    fn the_warning_is_the_same_real_time_at_double_speed() {
        let moments = [moment(0, 6400, 7040, 50.0)];
        let mut scheduler = Scheduler::default();
        let appears_at = 6400.0 - 3.0 * 64.0 - 15.0 * 64.0 * 2.0;
        assert!(
            scheduler
                .update(&moments, appears_at - 1.0, RATE, 2.0)
                .cards
                .is_empty()
        );
        assert_eq!(
            scheduler.update(&moments, appears_at, RATE, 2.0).cards[0].seconds,
            15.0
        );
    }

    #[test]
    fn low_scores_and_dismissed_moments_get_no_card() {
        let moments = [moment(0, 1000, 2000, 10.0), moment(1, 1000, 2000, 40.0)];
        let mut scheduler = Scheduler::default();
        let schedule = scheduler.update(&moments, 1500.0, RATE, 1.0);
        assert_eq!(schedule.cards.len(), 1);
        assert_eq!(schedule.cards[0].moment_id, 1);
        scheduler.dismiss_primary();
        assert!(
            scheduler
                .update(&moments, 1500.0, RATE, 1.0)
                .cards
                .is_empty()
        );
    }

    #[test]
    fn a_live_primary_is_only_replaced_by_a_clearly_better_moment() {
        let moments = [
            moment(0, 1000, 5000, 40.0),
            moment(1, 2000, 5000, 55.0),
            moment(2, 3000, 5000, 90.0),
        ];
        let mut scheduler = Scheduler::default();
        scheduler.update(&moments, 1500.0, RATE, 1.0);
        assert_eq!(scheduler.primary(), Some(0));
        scheduler.update(&moments, 2500.0, RATE, 1.0);
        assert_eq!(scheduler.primary(), Some(0), "55 is not 1.5x of 40");
        scheduler.update(&moments, 3500.0, RATE, 1.0);
        assert_eq!(scheduler.primary(), Some(2));
    }

    #[test]
    fn pinning_holds_the_primary_against_a_better_rival() {
        let moments = [moment(0, 1000, 5000, 30.0), moment(1, 2000, 5000, 95.0)];
        let mut scheduler = Scheduler::default();
        scheduler.update(&moments, 1500.0, RATE, 1.0);
        scheduler.toggle_pin();
        let schedule = scheduler.update(&moments, 2500.0, RATE, 1.0);
        assert_eq!(scheduler.primary(), Some(0));
        assert!(schedule.cards[0].pinned);
    }

    #[test]
    fn extra_moments_are_counted_not_shown() {
        let moments: Vec<Moment> = (0..5)
            .map(|id| moment(id, 1000, 2000, 30.0 + id as f32))
            .collect();
        let mut scheduler = Scheduler::default();
        let schedule = scheduler.update(&moments, 1500.0, RATE, 1.0);
        assert_eq!(schedule.cards.len(), 3);
        assert_eq!(schedule.more, 2);
        assert!(schedule.cards[0].primary);
    }
}
