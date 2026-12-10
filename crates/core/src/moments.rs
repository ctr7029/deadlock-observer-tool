//! Turns a timeline's flat events into scored **moments**: the things worth a camera.
//!
//! Fights are clusters of hero-vs-hero damage and kills that are close in time and
//! space. Objective pushes, mid boss attempts and rejuvenator pickups are attached to
//! the fight they happen in, or become moments of their own.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use dlobs_timeline::{EventKind, ObjectiveKind, PlayerIx, Timeline};
use serde::{Deserialize, Serialize};

use crate::scoring::ScoringConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MomentKind {
    Fight,
    Pick,
    Objective,
    MidBoss,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Moment {
    pub id: u32,
    pub kind: MomentKind,
    /// First hostile contact.
    pub start_tick: i32,
    /// The most important instant: first kill, objective death, or peak damage.
    pub peak_tick: i32,
    pub end_tick: i32,
    pub x: f32,
    pub y: f32,
    /// 0 to 100.
    pub score: f32,
    /// The largest contributions to the score, most important first.
    pub reasons: Vec<String>,
    pub title: String,
    pub place: String,
    pub participants: Vec<PlayerIx>,
    pub kills: u32,
    /// The hero expected to be most central: the suggested camera target.
    pub focus: Option<PlayerIx>,
}

#[derive(Debug, Clone)]
struct KillInfo {
    tick: i32,
    victim: PlayerIx,
    killer: Option<PlayerIx>,
    assisters: Vec<PlayerIx>,
    bounty: i32,
    first_blood: bool,
}

#[derive(Debug, Default)]
struct Cluster {
    start: i32,
    last: i32,
    sum_x: f64,
    sum_y: f64,
    points: f64,
    dealt: BTreeMap<PlayerIx, i64>,
    taken: BTreeMap<PlayerIx, i64>,
    kills: Vec<KillInfo>,
    damage: i64,
    peak_bucket: (i32, i64),
    current_bucket: (i32, i64),
    ults: u32,
    objective_notes: Vec<(f32, String)>,
    objective_peak: Option<i32>,
    midboss: bool,
}

impl Cluster {
    fn center(&self) -> (f32, f32) {
        if self.points == 0.0 {
            return (0.0, 0.0);
        }
        (
            (self.sum_x / self.points) as f32,
            (self.sum_y / self.points) as f32,
        )
    }

    fn add_point(&mut self, tick: i32, x: f32, y: f32, weight: f64) {
        if self.points == 0.0 {
            self.start = tick;
        }
        self.last = self.last.max(tick);
        self.sum_x += f64::from(x) * weight;
        self.sum_y += f64::from(y) * weight;
        self.points += weight;
    }

    fn participants(&self) -> BTreeSet<PlayerIx> {
        let mut set: BTreeSet<PlayerIx> = self
            .dealt
            .keys()
            .chain(self.taken.keys())
            .copied()
            .collect();
        for kill in &self.kills {
            set.insert(kill.victim);
            set.extend(kill.killer);
        }
        set
    }
}

/// Damage to one objective with no long gaps: a push.
#[derive(Debug)]
struct Push {
    objective: u16,
    start: i32,
    end: i32,
    amount: i64,
    attackers: BTreeSet<PlayerIx>,
    killed_tick: Option<i32>,
    killer: Option<PlayerIx>,
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// A short human label for a map position.
///
/// Team 2 (Hidden King) defends the negative-y half, team 3 (Archmother) the positive.
pub fn place_name(timeline: &Timeline, x: f32, y: f32) -> String {
    if distance((x, y), (0.0, 0.0)) < 1500.0 {
        return "mid boss pit".to_string();
    }
    let nearest = timeline
        .objectives
        .iter()
        .filter(|o| o.kind != ObjectiveKind::MidBoss)
        .map(|o| (distance((x, y), (o.x, o.y)), o))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((dist, objective)) = nearest
        && dist < 1800.0
    {
        return format!("{} {}", team_short(objective.team), objective.kind.label());
    }
    let lane = if x < -3000.0 {
        "west lane"
    } else if x > 3000.0 {
        "east lane"
    } else {
        "mid lane"
    };
    let side = if y < -2500.0 {
        ", Hidden King side"
    } else if y > 2500.0 {
        ", Archmother side"
    } else {
        ""
    };
    format!("{lane}{side}")
}

pub fn team_short(team: u8) -> &'static str {
    match team {
        2 => "Hidden King",
        3 => "Archmother",
        _ => "neutral",
    }
}

struct Builder<'a> {
    timeline: &'a Timeline,
    config: &'a ScoringConfig,
    rate: f32,
}

impl<'a> Builder<'a> {
    fn ticks(&self, seconds: f32) -> i32 {
        (seconds * self.rate) as i32
    }

    fn team(&self, player: PlayerIx) -> u8 {
        self.timeline
            .players
            .get(player as usize)
            .map_or(0, |p| p.team)
    }

    fn hero(&self, player: PlayerIx) -> &str {
        self.timeline
            .players
            .get(player as usize)
            .map_or("?", |p| p.hero.as_str())
    }

    fn sample<T: Copy + Default>(
        &self,
        tick: i32,
        pick: impl Fn(&dlobs_timeline::PlayerSamples) -> &Vec<T>,
        player: PlayerIx,
    ) -> T {
        let Some(index) = self.timeline.sample_index(tick) else {
            return T::default();
        };
        self.timeline
            .samples
            .players
            .get(player as usize)
            .and_then(|samples| pick(samples).get(index).copied())
            .unwrap_or_default()
    }

    /// Team 2's net worth lead over team 3, and both teams' total.
    fn net_worth(&self, tick: i32) -> (i64, i64) {
        let mut lead = 0i64;
        let mut total = 0i64;
        for ix in 0..self.timeline.players.len() as PlayerIx {
            let worth = i64::from(self.sample(tick, |s| &s.net_worth, ix));
            total += worth;
            lead += if self.team(ix) == 2 { worth } else { -worth };
        }
        (lead, total)
    }

    fn cluster_fights(&self) -> Vec<Cluster> {
        let radius = self.config.fight_radius;
        let gap = self.ticks(self.config.fight_gap_seconds);
        let mut finished: Vec<Cluster> = Vec::new();
        let mut active: Vec<Cluster> = Vec::new();

        for event in &self.timeline.events {
            let (x, y) = match &event.kind {
                EventKind::Damage { x, y, .. } | EventKind::Kill { x, y, .. } => (*x, *y),
                _ => continue,
            };
            let tick = event.tick;
            // Retire fights that have gone quiet.
            let (still, done): (Vec<_>, Vec<_>) =
                active.into_iter().partition(|c| tick - c.last <= gap);
            active = still;
            finished.extend(done);

            let nearest = active
                .iter_mut()
                .map(|c| (distance(c.center(), (x, y)), c))
                .filter(|(d, _)| *d < radius)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, c)| c);
            let cluster = match nearest {
                Some(c) => c,
                None => {
                    active.push(Cluster::default());
                    active.last_mut().expect("just pushed")
                }
            };
            match &event.kind {
                EventKind::Damage {
                    attacker,
                    victim,
                    amount,
                    ..
                } => {
                    let amount = i64::from(*amount);
                    cluster.add_point(tick, x, y, 1.0);
                    *cluster.dealt.entry(*attacker).or_default() += amount;
                    *cluster.taken.entry(*victim).or_default() += amount;
                    cluster.damage += amount;
                    if cluster.current_bucket.0 == tick {
                        cluster.current_bucket.1 += amount;
                    } else {
                        cluster.current_bucket = (tick, amount);
                    }
                    if cluster.current_bucket.1 > cluster.peak_bucket.1 {
                        cluster.peak_bucket = cluster.current_bucket;
                    }
                }
                EventKind::Kill {
                    victim,
                    killer,
                    assisters,
                    bounty,
                    first_blood,
                    ..
                } => {
                    cluster.add_point(tick, x, y, 4.0);
                    cluster.kills.push(KillInfo {
                        tick,
                        victim: *victim,
                        killer: *killer,
                        assisters: assisters.clone(),
                        bounty: *bounty,
                        first_blood: *first_blood,
                    });
                }
                _ => {}
            }
        }
        finished.extend(active);
        finished.retain(|c| self.is_real_fight(c));
        finished.sort_by_key(|c| c.start);
        finished
    }

    /// Combined maximum health of the heroes involved, at the start of the fight.
    fn health_pool(&self, cluster: &Cluster) -> i64 {
        cluster
            .participants()
            .iter()
            .map(|&p| i64::from(self.sample(cluster.start, |s| &s.max_health, p)))
            .sum::<i64>()
            .max(1)
    }

    fn is_real_fight(&self, cluster: &Cluster) -> bool {
        if !cluster.kills.is_empty() {
            return true;
        }
        let participants = cluster.participants();
        let on_team = |team| {
            participants
                .iter()
                .filter(|&&p| self.team(p) == team)
                .count()
        };
        let intensity = cluster.damage as f32 / self.health_pool(cluster) as f32;
        on_team(2) >= 2 && on_team(3) >= 2 && intensity >= self.config.min_fight_intensity
    }

    fn collect_pushes(&self) -> Vec<Push> {
        let gap = self.ticks(self.config.push_gap_seconds);
        let mut pushes: Vec<Push> = Vec::new();
        let mut open: HashMap<u16, usize> = HashMap::new();
        for event in &self.timeline.events {
            match &event.kind {
                EventKind::ObjectiveDamage {
                    objective,
                    amount,
                    attackers,
                } => {
                    let reuse = open.get(objective).copied().filter(|&ix| {
                        event.tick - pushes[ix].end <= gap && pushes[ix].killed_tick.is_none()
                    });
                    let ix = match reuse {
                        Some(ix) => ix,
                        None => {
                            pushes.push(Push {
                                objective: *objective,
                                start: event.tick,
                                end: event.tick,
                                amount: 0,
                                attackers: BTreeSet::new(),
                                killed_tick: None,
                                killer: None,
                            });
                            open.insert(*objective, pushes.len() - 1);
                            pushes.len() - 1
                        }
                    };
                    let push = &mut pushes[ix];
                    push.end = event.tick;
                    push.amount += i64::from(*amount);
                    push.attackers.extend(attackers.iter().copied());
                }
                EventKind::ObjectiveKilled {
                    objective, killer, ..
                } => {
                    let reuse = open.get(objective).copied().filter(|&ix| {
                        event.tick - pushes[ix].end <= gap && pushes[ix].killed_tick.is_none()
                    });
                    let ix = match reuse {
                        Some(ix) => ix,
                        None => {
                            // Killed without hero damage first, e.g. by troopers.
                            pushes.push(Push {
                                objective: *objective,
                                start: event.tick,
                                end: event.tick,
                                amount: 0,
                                attackers: BTreeSet::new(),
                                killed_tick: None,
                                killer: None,
                            });
                            pushes.len() - 1
                        }
                    };
                    let push = &mut pushes[ix];
                    push.end = event.tick;
                    push.killed_tick = Some(event.tick);
                    push.killer = *killer;
                    open.remove(objective);
                }
                _ => {}
            }
        }
        pushes
    }

    /// Points and a reason for an objective push, or `None` if it is not worth mentioning.
    fn push_value(&self, push: &Push) -> Option<(f32, String)> {
        let objective = self.timeline.objectives.get(push.objective as usize)?;
        let weights = &self.config.weights;
        let label = objective.kind.label();
        if push.killed_tick.is_some() {
            let points = match objective.kind {
                ObjectiveKind::Guardian => weights.guardian_falls,
                ObjectiveKind::Walker => weights.walker_falls,
                ObjectiveKind::BaseGuardian => weights.base_guardian_falls,
                ObjectiveKind::Shrine => weights.shrine_falls,
                ObjectiveKind::Patron => weights.patron_phase,
                ObjectiveKind::MidBoss => weights.midboss_kill,
            };
            let reason = match objective.kind {
                ObjectiveKind::Patron => "patron breaks".to_string(),
                ObjectiveKind::MidBoss => "mid boss dies".to_string(),
                _ => format!("{label} falls"),
            };
            return Some((points, reason));
        }
        let fraction = push.amount as f32 / objective.max_health.max(1) as f32;
        (fraction >= self.config.min_push_fraction).then(|| {
            (
                weights.objective_pressure * fraction.min(1.0),
                format!("{label} under attack"),
            )
        })
    }

    fn build(&self) -> Vec<Moment> {
        let mut clusters = self.cluster_fights();
        let pushes = self.collect_pushes();
        let slack = self.ticks(5.0);
        let reach = self.config.fight_radius * 1.2;

        // Ultimates cast by someone in the fight, during it.
        let lead_in = self.ticks(3.0);
        for event in &self.timeline.events {
            if let EventKind::UltCast { player, .. } = event.kind {
                for cluster in &mut clusters {
                    if event.tick >= cluster.start - lead_in
                        && event.tick <= cluster.last
                        && cluster.participants().contains(&player)
                    {
                        cluster.ults += 1;
                        break;
                    }
                }
            }
        }

        // Attach each push to the fight it happens in; the rest stand alone.
        let mut lone_pushes = Vec::new();
        for push in pushes {
            let Some(objective) = self.timeline.objectives.get(push.objective as usize) else {
                continue;
            };
            let position = (objective.x, objective.y);
            let host = clusters
                .iter_mut()
                .filter(|c| push.start <= c.last + slack && push.end >= c.start - slack)
                .filter(|c| distance(c.center(), position) < reach)
                .max_by_key(|c| c.damage);
            match (host, self.push_value(&push)) {
                (Some(cluster), Some(note)) => {
                    cluster.last = cluster.last.max(push.end);
                    cluster.objective_peak = cluster.objective_peak.or(push.killed_tick);
                    cluster.midboss |=
                        objective.kind == ObjectiveKind::MidBoss && push.killed_tick.is_some();
                    cluster.objective_notes.push(note);
                }
                (Some(_), None) => {}
                (None, _) => lone_pushes.push(push),
            }
        }

        let mut moments: Vec<Moment> = clusters.iter().map(|c| self.fight_moment(c)).collect();
        moments.extend(lone_pushes.iter().filter_map(|p| self.push_moment(p)));
        self.apply_game_over(&mut moments);

        moments.retain(|m| m.score > 0.0);
        moments.sort_by_key(|m| (m.start_tick, m.peak_tick));
        for (id, moment) in moments.iter_mut().enumerate() {
            moment.id = id as u32;
        }
        moments
    }

    /// Kills by `player` since their previous death, counted just before `tick`.
    fn streak_before(&self, player: PlayerIx, tick: i32) -> u32 {
        let mut streak = 0;
        for event in &self.timeline.events {
            if event.tick >= tick {
                break;
            }
            if let EventKind::Kill { victim, killer, .. } = &event.kind {
                if *victim == player {
                    streak = 0;
                } else if *killer == Some(player) {
                    streak += 1;
                }
            }
        }
        streak
    }

    fn rejuv_steal_after(&self, tick: i32) -> bool {
        let window = self.ticks(60.0);
        self.timeline.events.iter().any(|event| {
            event.tick >= tick
                && event.tick <= tick + window
                && matches!(event.kind, EventKind::RejuvPickup { team, killing_team, .. } if team != killing_team)
        })
    }

    /// Multiplier for game phase and for a rejuvenator being in play.
    fn context_multiplier(&self, tick: i32, players: &BTreeSet<PlayerIx>) -> f32 {
        let weights = &self.config.weights;
        let minutes = self.timeline.match_seconds(tick) / 60.0;
        let mut multiplier = if minutes < 10.0 {
            weights.early_game_multiplier
        } else if minutes >= 30.0 {
            weights.late_game_multiplier
        } else {
            1.0
        };
        if players
            .iter()
            .any(|&p| self.sample(tick, |s| &s.rejuv, p) == 1)
        {
            multiplier *= weights.rejuv_multiplier;
        }
        multiplier
    }

    fn fight_moment(&self, cluster: &Cluster) -> Moment {
        let weights = &self.config.weights;
        let participants = cluster.participants();
        let mut parts: Vec<(f32, String)> = Vec::new();

        let kills = cluster.kills.len() as u32;
        if kills > 0 {
            let label = if kills == 1 {
                "1 kill".to_string()
            } else {
                format!("{kills} kills")
            };
            parts.push((weights.kill * kills as f32, label));
        }
        let mut by_killer: BTreeMap<PlayerIx, u32> = BTreeMap::new();
        for kill in &cluster.kills {
            if let Some(killer) = kill.killer {
                *by_killer.entry(killer).or_default() += 1;
            }
        }
        if let Some((&killer, &count)) = by_killer.iter().max_by_key(|(_, count)| **count)
            && count > 2
        {
            parts.push((
                weights.multi_kill * (count - 2) as f32,
                format!("{} takes {count}", self.hero(killer)),
            ));
        }
        if participants.len() > 4 {
            let extra = (participants.len() - 4) as f32;
            parts.push((
                weights.participant * extra,
                format!("{} heroes involved", participants.len()),
            ));
        }
        let intensity = cluster.damage as f32 / self.health_pool(cluster) as f32;
        parts.push((
            weights.intensity * intensity.min(1.0),
            "heavy trading".to_string(),
        ));

        let bounty: i32 = cluster.kills.iter().map(|k| k.bounty).sum();
        let (lead_before, total_worth) = self.net_worth(cluster.start);
        if bounty > 0 && !self.timeline.players.is_empty() {
            let average = (total_worth as f32 / self.timeline.players.len() as f32).max(1.0);
            let points = (weights.bounty * 4.0 * bounty as f32 / average).min(weights.bounty);
            parts.push((points, format!("{bounty} souls in bounties")));
        }
        let longest_streak = cluster
            .kills
            .iter()
            .map(|kill| (self.streak_before(kill.victim, kill.tick), kill.victim))
            .max();
        if let Some((streak, victim)) = longest_streak
            && streak >= self.config.shutdown_streak
        {
            parts.push((
                weights.shutdown,
                format!("ends {}'s {streak}-streak", self.hero(victim)),
            ));
        }
        if cluster.kills.iter().any(|k| k.first_blood) {
            parts.push((weights.first_blood, "first blood".to_string()));
        }
        if cluster.ults > 0 {
            let points = (weights.ultimate * cluster.ults as f32).min(weights.ultimate_cap);
            let label = if cluster.ults == 1 {
                "1 ultimate".to_string()
            } else {
                format!("{} ultimates", cluster.ults)
            };
            parts.push((points, label));
        }
        parts.extend(cluster.objective_notes.iter().cloned());
        if cluster.midboss && self.rejuv_steal_after(cluster.objective_peak.unwrap_or(cluster.last))
        {
            parts.push((weights.rejuv_steal, "rejuvenator stolen".to_string()));
        }
        let (lead_after, _) = self.net_worth(cluster.last + self.ticks(5.0));
        let swing = (lead_after - lead_before).abs() as f32;
        if total_worth > 0 {
            let points = (weights.swing * swing / (0.05 * total_worth as f32)).min(weights.swing);
            if points >= 3.0 {
                parts.push((points, format!("{}k soul swing", (swing / 1000.0).round())));
            }
        }
        let close_calls = participants
            .iter()
            .filter(|&&p| {
                cluster.taken.contains_key(&p) && self.survived_low(p, cluster.start, cluster.last)
            })
            .count();
        if close_calls > 0 {
            let label = if close_calls == 1 {
                "a close escape".to_string()
            } else {
                format!("{close_calls} close escapes")
            };
            parts.push((weights.close_call * close_calls as f32, label));
        }

        let (x, y) = cluster.center();
        let on_team = |team| {
            participants
                .iter()
                .filter(|&&p| self.team(p) == team)
                .count()
        };
        let is_pick = kills >= 1 && participants.len() <= 3 && cluster.objective_notes.is_empty();
        let (kind, title) = if cluster.midboss {
            (
                MomentKind::MidBoss,
                format!("Mid boss · {}v{}", on_team(2), on_team(3)),
            )
        } else if is_pick {
            let kill = &cluster.kills[0];
            let killer = kill.killer.map_or("?", |k| self.hero(k));
            (
                MomentKind::Pick,
                format!("Pick · {killer} on {}", self.hero(kill.victim)),
            )
        } else {
            (
                MomentKind::Fight,
                format!("Fight · {}v{}", on_team(2), on_team(3)),
            )
        };
        let peak_tick = cluster
            .kills
            .first()
            .map(|k| k.tick)
            .or(cluster.objective_peak)
            .unwrap_or(cluster.peak_bucket.0)
            .clamp(cluster.start, cluster.last);

        let focus = self.pick_focus(cluster, &participants);

        let multiplier = self.context_multiplier(cluster.start, &participants);
        let (score, reasons) = finish_score(parts, multiplier);
        Moment {
            id: 0,
            kind,
            start_tick: cluster.start,
            peak_tick,
            end_tick: cluster.last,
            x,
            y,
            score,
            reasons,
            title,
            place: place_name(self.timeline, x, y),
            participants: participants.into_iter().collect(),
            kills,
            focus,
        }
    }

    /// The hero to put the camera on: whoever does the damage and gets the kills,
    /// preferring heroes who survive. Dying early costs the most, because the rest of
    /// the fight would be watched from a death screen.
    fn pick_focus(&self, cluster: &Cluster, participants: &BTreeSet<PlayerIx>) -> Option<PlayerIx> {
        let weights = &self.config.focus;
        let total_damage = cluster.damage.max(1) as f32;
        let span = (cluster.last - cluster.start).max(1) as f32;
        participants
            .iter()
            .map(|&player| {
                let dealt = cluster.dealt.get(&player).copied().unwrap_or(0) as f32;
                let kills = cluster.kills.iter().filter(|k| k.killer == Some(player));
                let assists = cluster
                    .kills
                    .iter()
                    .filter(|k| k.assisters.contains(&player));
                let mut value = weights.damage_share * dealt / total_damage
                    + weights.kill * kills.count() as f32
                    + weights.assist * assists.count() as f32;
                if let Some(death) = cluster.kills.iter().find(|k| k.victim == player) {
                    let fight_left = (cluster.last - death.tick).max(0) as f32 / span;
                    value -= weights.death + weights.early_death * fight_left;
                }
                (value, player)
            })
            // On a tie, the lower player index, so the choice is stable.
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
            .map(|(_, player)| player)
    }

    /// Dropped below 10% health during the window and was alive at the end of it.
    fn survived_low(&self, player: PlayerIx, start: i32, end: i32) -> bool {
        let Some(samples) = self.timeline.samples.players.get(player as usize) else {
            return false;
        };
        let (Some(first), Some(last)) = (
            self.timeline.sample_index(start),
            self.timeline.sample_index(end),
        ) else {
            return false;
        };
        let was_low = (first..=last).any(|i| {
            let max = samples.max_health.get(i).copied().unwrap_or(0);
            let health = samples.health.get(i).copied().unwrap_or(0);
            samples.alive.get(i) == Some(&1) && max > 0 && health > 0 && health * 10 < max
        });
        let after = (last + 8).min(samples.alive.len().saturating_sub(1));
        was_low && (last..=after).all(|i| samples.alive.get(i) == Some(&1))
    }

    fn push_moment(&self, push: &Push) -> Option<Moment> {
        let objective = self.timeline.objectives.get(push.objective as usize)?;
        let (points, reason) = self.push_value(push)?;
        let weights = &self.config.weights;
        let mut parts = vec![(points, reason)];
        let is_midboss = objective.kind == ObjectiveKind::MidBoss;
        if is_midboss
            && push
                .killed_tick
                .is_some_and(|tick| self.rejuv_steal_after(tick))
        {
            parts.push((weights.rejuv_steal, "rejuvenator stolen".to_string()));
        }
        if push.attackers.len() >= 4 {
            parts.push((
                weights.participant * (push.attackers.len() - 3) as f32,
                format!("{} heroes committed", push.attackers.len()),
            ));
        }
        let title = match (objective.kind, push.killed_tick.is_some()) {
            (ObjectiveKind::MidBoss, true) => "Mid boss falls".to_string(),
            (ObjectiveKind::MidBoss, false) => "Mid boss attempt".to_string(),
            (kind, true) => format!("{} {} falls", team_short(objective.team), kind.label()),
            (kind, false) => format!(
                "{} {} under attack",
                team_short(objective.team),
                kind.label()
            ),
        };
        let multiplier = self.context_multiplier(push.start, &push.attackers);
        let (score, reasons) = finish_score(parts, multiplier);
        Some(Moment {
            id: 0,
            kind: if is_midboss {
                MomentKind::MidBoss
            } else {
                MomentKind::Objective
            },
            start_tick: push.start,
            peak_tick: push.killed_tick.unwrap_or(push.end),
            end_tick: push.end,
            x: objective.x,
            y: objective.y,
            score,
            reasons,
            title,
            place: place_name(self.timeline, objective.x, objective.y),
            participants: push.attackers.iter().copied().collect(),
            kills: 0,
            focus: push
                .killer
                .or_else(|| push.attackers.iter().next().copied()),
        })
    }

    /// The match-ending moment gets the largest single bonus.
    fn apply_game_over(&self, moments: &mut [Moment]) {
        let Some(game_over) = self.timeline.meta.game_over_tick else {
            return;
        };
        let window = self.ticks(15.0);
        let last = moments
            .iter_mut()
            .filter(|m| m.end_tick >= game_over - window && m.start_tick <= game_over)
            .max_by(|a, b| a.score.total_cmp(&b.score));
        if let Some(moment) = last {
            moment.score = saturate(unsaturate(moment.score) + self.config.weights.game_ending);
            moment.end_tick = moment.end_tick.max(game_over);
            moment.reasons.insert(0, "ends the game".to_string());
            moment.reasons.truncate(3);
        }
    }
}

/// Sum the parts, apply the multiplier, and keep the top three reasons.
fn finish_score(mut parts: Vec<(f32, String)>, multiplier: f32) -> (f32, Vec<String>) {
    let total: f32 = parts.iter().map(|(points, _)| points).sum();
    parts.sort_by(|a, b| b.0.total_cmp(&a.0));
    let reasons = parts
        .into_iter()
        .filter(|(points, _)| *points >= 3.0)
        .take(3)
        .map(|(_, r)| r)
        .collect();
    (saturate(total * multiplier), reasons)
}

/// Raw points at which a score reaches about 63.
const SCORE_SCALE: f32 = 80.0;

/// Squash raw points into 0..100 without a hard cap, so the biggest moments still rank.
fn saturate(raw: f32) -> f32 {
    100.0 * (1.0 - (-raw.max(0.0) / SCORE_SCALE).exp())
}

fn unsaturate(score: f32) -> f32 {
    -SCORE_SCALE * (1.0 - (score / 100.0).clamp(0.0, 0.9999)).ln()
}

/// Build every moment in a replay, sorted by start tick, with ids equal to their index.
pub fn build_moments(timeline: &Timeline, config: &ScoringConfig) -> Vec<Moment> {
    Builder {
        timeline,
        config,
        rate: timeline.meta.tick_rate.max(1) as f32,
    }
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dlobs_timeline::{Event, Meta, Objective, Player, PlayerSamples, SCHEMA_VERSION, Samples};

    fn player(team: u8, hero: &str) -> Player {
        Player {
            name: hero.to_lowercase(),
            hero_id: 0,
            hero: hero.into(),
            team,
            lane: 1,
        }
    }

    /// Four heroes, 2v2, with flat 1000 health and no net worth movement.
    fn timeline(events: Vec<Event>, objectives: Vec<Objective>) -> Timeline {
        let ticks: Vec<i32> = (0..400).map(|i| i * 16).collect();
        let column = |value: i32| vec![value; ticks.len()];
        let players = vec![
            player(2, "Abrams"),
            player(2, "Bebop"),
            player(3, "Haze"),
            player(3, "Kelvin"),
        ];
        let samples = players
            .iter()
            .map(|_| PlayerSamples {
                x: column(0),
                y: column(0),
                health: column(1000),
                max_health: column(1000),
                net_worth: column(5000),
                alive: vec![1; ticks.len()],
                rejuv: vec![0; ticks.len()],
            })
            .collect();
        Timeline {
            schema: SCHEMA_VERSION,
            meta: Meta {
                match_id: 1,
                map: "test".into(),
                build: 0,
                tick_rate: 64,
                total_ticks: 6400,
                game_start_tick: 0,
                game_over_tick: None,
                winning_team: None,
                server_tick_offset: 0,
                extractor: "test".into(),
                parser: "test".into(),
            },
            players,
            pauses: vec![],
            events,
            objectives,
            samples: Samples {
                interval: 16,
                ticks,
                players: samples,
            },
        }
    }

    fn damage(tick: i32, attacker: PlayerIx, victim: PlayerIx, amount: i32, x: f32) -> Event {
        Event {
            tick,
            kind: EventKind::Damage {
                attacker,
                victim,
                amount,
                x,
                y: 4000.0,
            },
        }
    }

    fn kill(tick: i32, killer: PlayerIx, victim: PlayerIx, x: f32) -> Event {
        Event {
            tick,
            kind: EventKind::Kill {
                victim,
                killer: Some(killer),
                assisters: vec![],
                x,
                y: 4000.0,
                bounty: 400,
                first_blood: false,
            },
        }
    }

    #[test]
    fn damage_and_kills_close_in_time_and_space_are_one_fight() {
        let events = vec![
            damage(1000, 0, 2, 300, 5000.0),
            damage(1064, 2, 0, 250, 5100.0),
            damage(1128, 1, 3, 300, 5200.0),
            kill(1200, 0, 2, 5100.0),
            kill(1300, 1, 3, 5300.0),
        ];
        let moments = build_moments(&timeline(events, vec![]), &ScoringConfig::default());
        assert_eq!(moments.len(), 1);
        let fight = &moments[0];
        assert_eq!(fight.kind, MomentKind::Fight);
        assert_eq!(
            (fight.start_tick, fight.peak_tick, fight.end_tick),
            (1000, 1200, 1300)
        );
        assert_eq!(fight.kills, 2);
        assert_eq!(fight.participants, vec![0, 1, 2, 3]);
        assert_eq!(fight.title, "Fight · 2v2");
    }

    #[test]
    fn a_long_gap_or_a_long_distance_splits_fights() {
        let gap = vec![kill(1000, 0, 2, 5000.0), kill(1000 + 64 * 7, 1, 3, 5000.0)];
        assert_eq!(
            build_moments(&timeline(gap, vec![]), &ScoringConfig::default()).len(),
            2
        );
        let far = vec![kill(1000, 0, 2, -6000.0), kill(1010, 1, 3, 6000.0)];
        let moments = build_moments(&timeline(far, vec![]), &ScoringConfig::default());
        assert_eq!(moments.len(), 2);
        assert!(moments.iter().all(|m| m.kind == MomentKind::Pick));
    }

    #[test]
    fn the_hero_to_watch_is_the_one_who_kills_and_lives_not_the_one_who_dies() {
        // Haze (2) trades the most damage of anyone, then dies early. Abrams (0) kills her.
        let events = vec![
            damage(1000, 2, 0, 500, 5000.0),
            damage(1010, 0, 2, 300, 5000.0),
            damage(1020, 1, 2, 300, 5000.0),
            kill(1100, 0, 2, 5000.0),
            damage(1200, 3, 1, 200, 5000.0),
            damage(1300, 1, 3, 100, 5000.0),
        ];
        let moments = build_moments(&timeline(events, vec![]), &ScoringConfig::default());
        assert_eq!(moments.len(), 1);
        assert_eq!(moments[0].focus, Some(0));
    }

    #[test]
    fn a_hero_who_wins_the_fight_and_dies_at_the_very_end_is_still_worth_watching() {
        let events = vec![
            damage(1000, 0, 2, 600, 5000.0),
            kill(1100, 0, 2, 5000.0),
            damage(1200, 0, 3, 600, 5000.0),
            kill(1300, 0, 3, 5000.0),
            // A parting shot from a third enemy is not modelled here: Abrams simply dies last.
            Event {
                tick: 1400,
                kind: EventKind::Kill {
                    victim: 0,
                    killer: None,
                    assisters: vec![],
                    x: 5000.0,
                    y: 4000.0,
                    bounty: 0,
                    first_blood: false,
                },
            },
        ];
        let moments = build_moments(&timeline(events, vec![]), &ScoringConfig::default());
        assert_eq!(moments[0].focus, Some(0));
    }

    #[test]
    fn poke_without_a_kill_is_not_a_moment() {
        let events = vec![
            damage(1000, 0, 2, 80, 5000.0),
            damage(1040, 2, 0, 60, 5000.0),
        ];
        assert!(build_moments(&timeline(events, vec![]), &ScoringConfig::default()).is_empty());
    }

    #[test]
    fn an_objective_dying_in_a_fight_raises_its_score_and_a_lone_one_stands_alone() {
        let walker = Objective {
            kind: ObjectiveKind::Walker,
            team: 3,
            lane: 1,
            x: 5000.0,
            y: 4500.0,
            spawn_tick: 0,
            killed_tick: Some(1250),
            health: vec![],
            max_health: 8000,
        };
        let fight = vec![damage(1000, 0, 2, 300, 5000.0), kill(1200, 0, 2, 5100.0)];
        let plain = build_moments(
            &timeline(fight.clone(), vec![walker.clone()]),
            &ScoringConfig::default(),
        );

        let mut with_walker = fight;
        with_walker.push(Event {
            tick: 1250,
            kind: EventKind::ObjectiveKilled {
                objective: 0,
                killer: Some(0),
                gold: 0,
            },
        });
        let pushed = build_moments(
            &timeline(with_walker, vec![walker.clone()]),
            &ScoringConfig::default(),
        );
        assert_eq!(pushed.len(), 1);
        assert!(pushed[0].score > plain[0].score);
        assert!(pushed[0].reasons.contains(&"walker falls".to_string()));

        let lone = vec![Event {
            tick: 3000,
            kind: EventKind::ObjectiveKilled {
                objective: 0,
                killer: None,
                gold: 0,
            },
        }];
        let moments = build_moments(&timeline(lone, vec![walker]), &ScoringConfig::default());
        assert_eq!(moments.len(), 1);
        assert_eq!(moments[0].kind, MomentKind::Objective);
        assert_eq!(moments[0].title, "Archmother walker falls");
    }

    #[test]
    fn scores_stay_ordered_and_below_100() {
        assert!(saturate(400.0) > saturate(200.0));
        assert!(saturate(10_000.0) <= 100.0);
        assert!((unsaturate(saturate(60.0)) - 60.0).abs() < 0.01);
    }
}
