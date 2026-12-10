//! Replay extractor: turns a Deadlock `.dem` into a [`Timeline`] in one pass.
//!
//! This is the only crate that knows about a demo parser (boon). Everything it
//! learns goes into the timeline file; nothing downstream touches the replay.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context as _, Result};
use boon::{Context, Entity, GameEvent, Parser, Serializer, protobuf_handle_index, world_position};
use boon_proto::proto as pb;
use dlobs_timeline::{
    Event, EventKind, Meta, Objective, ObjectiveKind, Player, PlayerIx, PlayerSamples,
    SCHEMA_VERSION, Samples, Timeline,
};
use prost::Message;

/// Ticks between player-state samples (4 Hz at 64 ticks/s).
pub const SAMPLE_INTERVAL: i32 = 16;

/// Name and version written into every timeline; a cached timeline from another version is stale.
pub fn extractor_id() -> String {
    format!("dlobs-extract {}", env!("CARGO_PKG_VERSION"))
}
/// Hero damage is summed over buckets this long.
const DAMAGE_BUCKET: i32 = 16;
/// Objective damage is summed over buckets this long.
const OBJECTIVE_BUCKET: i32 = 64;
/// How often the entity list is rescanned for new controllers, pawns and objectives.
const RESCAN_INTERVAL: i32 = 32;

const PAWN: &str = "CCitadelPlayerPawn";
const CONTROLLER: &str = "CCitadelPlayerController";
const GAME_RULES: &str = "CCitadelGameRulesProxy";

/// Entity classes for objectives. Guardian and base-guardian naming is inferred
/// from class names, counts and lane positions (see SPEC.md).
const OBJECTIVE_CLASSES: &[(&str, ObjectiveKind)] = &[
    ("CNPC_TrooperBoss", ObjectiveKind::Guardian),
    ("CNPC_Boss_Tier2", ObjectiveKind::Walker),
    ("CNPC_BarrackBoss", ObjectiveKind::BaseGuardian),
    ("CCitadel_Destroyable_Building", ObjectiveKind::Shrine),
    ("CNPC_Boss_Tier3", ObjectiveKind::Patron),
    ("CNPC_MidBoss", ObjectiveKind::MidBoss),
];

// `victim_class` / `attacker_class` values in damage messages.
const CLASS_HERO: u32 = 1;

const MSG_DAMAGE: u32 = pb::CitadelUserMessageIds::KEUserMsgDamage as u32;
const MSG_HERO_KILLED: u32 = pb::CitadelUserMessageIds::KEUserMsgHeroKilled as u32;
const MSG_GAME_OVER: u32 = pb::CitadelUserMessageIds::KEUserMsgGameOver as u32;
const MSG_BOSS_KILLED: u32 = pb::CitadelUserMessageIds::KEUserMsgBossKilled as u32;
const MSG_MID_BOSS_SPAWNED: u32 = pb::CitadelUserMessageIds::KEUserMsgMidBossSpawned as u32;
const MSG_REJUV_STATUS: u32 = pb::CitadelUserMessageIds::KEUserMsgRejuvStatus as u32;
const MSG_KILL_STREAK: u32 = pb::CitadelUserMessageIds::KEUserMsgKillStreak as u32;
const MSG_TEAM_MSG: u32 = pb::CitadelUserMessageIds::KEUserMsgTeamMsg as u32;
const MSG_PLAYER_RESPAWNED: u32 = pb::CitadelUserMessageIds::KEUserMsgPlayerRespawned as u32;

// `RejuvStatus.event_type` values seen in replays. Meanings are inferred.
const REJUV_PICKED_UP: i32 = 4;
const REJUV_ENDED: i32 = 6;

// `TeamMsg.event_type` values seen in replays. Meanings are inferred.
const TEAM_MSG_URN_PICKUP: i32 = 1;
const TEAM_MSG_URN_RETURNED: i32 = 2;
const TEAM_MSG_RIFT_CAPTURED: i32 = 3;

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Skip the hero-name catalog (which boon may download on first use) and label heroes by id.
    pub no_catalog: bool,
}

/// Field keys, resolved once the serializers are known.
#[derive(Default)]
struct Keys {
    resolved: bool,
    pawn_cell: [Option<u64>; 3],
    pawn_offset: [Option<u64>; 3],
    pawn_health: Option<u64>,
    ctrl_team: Option<u64>,
    ctrl_name: Option<u64>,
    ctrl_hero: Option<u64>,
    ctrl_pawn: Option<u64>,
    ctrl_lane: Option<u64>,
    ctrl_alive: Option<u64>,
    ctrl_max_health: Option<u64>,
    ctrl_net_worth: Option<u64>,
    ctrl_rejuv: Option<u64>,
    ctrl_ult_start: Option<u64>,
    ctrl_ult_end: Option<u64>,
    rules_paused: Option<u64>,
    rules_start_time: Option<u64>,
}

struct ObjectiveKeys {
    cell: [Option<u64>; 3],
    offset: [Option<u64>; 3],
    health: Option<u64>,
    max_health: Option<u64>,
    team: Option<u64>,
    lane: Option<u64>,
}

fn position_keys(s: &Serializer) -> ([Option<u64>; 3], [Option<u64>; 3]) {
    const ORIGIN: &str = "CBodyComponent.m_skeletonInstance.m_vecOrigin";
    let key = |field: &str| s.resolve_field_key(&format!("{ORIGIN}.{field}"));
    (
        [key("m_cellX"), key("m_cellY"), key("m_cellZ")],
        [key("m_vecX"), key("m_vecY"), key("m_vecZ")],
    )
}

struct PlayerState {
    controller: i32,
    pawn: Option<i32>,
    info: Player,
    ult_start: f32,
    ult_end: f32,
    last_pos: [f32; 2],
    samples: PlayerSamples,
}

struct TrackedObjective {
    entity: i32,
    serial: u32,
    class: usize,
    last_health: i32,
    objective: Objective,
}

#[derive(Default)]
struct HeroDamage {
    amount: i32,
    x: f32,
    y: f32,
}

#[derive(Default)]
struct ObjectiveHits {
    amount: i32,
    attackers: Vec<PlayerIx>,
}

struct Extractor {
    keys: Keys,
    objective_keys: Vec<Option<ObjectiveKeys>>,
    players: Vec<PlayerState>,
    pawn_to_player: HashMap<i32, PlayerIx>,
    controller_to_player: HashMap<i32, PlayerIx>,
    objectives: Vec<TrackedObjective>,
    objective_by_entity: HashMap<i32, u16>,
    rules_entity: Option<i32>,
    events: Vec<Event>,
    pauses: Vec<[i32; 2]>,
    pause_start: Option<i32>,
    paused_ticks: i32,
    server_tick_offset: Option<i32>,
    game_start_time: f32,
    game_over_tick: Option<i32>,
    winning_team: Option<u8>,
    sample_ticks: Vec<i32>,
    next_sample: i32,
    next_rescan: i32,
    hero_bucket: i32,
    hero_damage: HashMap<(PlayerIx, PlayerIx), HeroDamage>,
    objective_bucket: i32,
    objective_damage: HashMap<u16, ObjectiveHits>,
    last_tick: i32,
    tick_rate: f32,
}

impl Extractor {
    fn new() -> Self {
        Self {
            keys: Keys::default(),
            objective_keys: Vec::new(),
            players: Vec::new(),
            pawn_to_player: HashMap::new(),
            controller_to_player: HashMap::new(),
            objectives: Vec::new(),
            objective_by_entity: HashMap::new(),
            rules_entity: None,
            events: Vec::new(),
            pauses: Vec::new(),
            pause_start: None,
            paused_ticks: 0,
            server_tick_offset: None,
            game_start_time: 0.0,
            game_over_tick: None,
            winning_team: None,
            sample_ticks: Vec::new(),
            next_sample: 0,
            next_rescan: 0,
            hero_bucket: 0,
            hero_damage: HashMap::new(),
            objective_bucket: 0,
            objective_damage: HashMap::new(),
            last_tick: 0,
            tick_rate: 64.0,
        }
    }

    fn resolve_keys(&mut self, ctx: &Context) {
        let serializers = ctx.serializers();
        let (Some(pawn), Some(ctrl)) = (serializers.get(PAWN), serializers.get(CONTROLLER)) else {
            return;
        };
        let (cell, offset) = position_keys(pawn);
        let data = |field: &str| ctrl.resolve_field_key(&format!("m_PlayerDataGlobal.{field}"));
        let rules = serializers.get(GAME_RULES);
        self.keys = Keys {
            resolved: true,
            pawn_cell: cell,
            pawn_offset: offset,
            pawn_health: pawn.resolve_field_key("m_iHealth"),
            ctrl_team: ctrl.resolve_field_key("m_iTeamNum"),
            ctrl_name: ctrl.resolve_field_key("m_iszPlayerName"),
            ctrl_hero: data("m_nHeroID"),
            ctrl_pawn: ctrl.resolve_field_key("m_hHeroPawn"),
            ctrl_lane: ctrl.resolve_field_key("m_nAssignedLane"),
            ctrl_alive: data("m_bAlive"),
            ctrl_max_health: data("m_iHealthMax"),
            ctrl_net_worth: data("m_iGoldNetWorth"),
            ctrl_rejuv: data("m_bHasRejuvenator"),
            ctrl_ult_start: data("m_flUltimateCooldownStart"),
            ctrl_ult_end: data("m_flUltimateCooldownEnd"),
            rules_paused: rules.and_then(|s| s.resolve_field_key("m_pGameRules.m_bGamePaused")),
            rules_start_time: rules
                .and_then(|s| s.resolve_field_key("m_pGameRules.m_flGameStartTime")),
        };
        self.objective_keys = OBJECTIVE_CLASSES
            .iter()
            .map(|(class, _)| {
                serializers.get(class).map(|s| {
                    let (cell, offset) = position_keys(s);
                    ObjectiveKeys {
                        cell,
                        offset,
                        health: s.resolve_field_key("m_iHealth"),
                        max_health: s.resolve_field_key("m_iMaxHealth"),
                        team: s.resolve_field_key("m_iTeamNum"),
                        lane: s.resolve_field_key("m_iLane"),
                    }
                })
            })
            .collect();
    }

    /// Engine game time at `tick`: server time with recorded pauses removed.
    fn engine_time(&self, tick: i32) -> Option<f32> {
        let offset = self.server_tick_offset?;
        Some((tick + offset - self.paused_ticks) as f32 / self.tick_rate)
    }

    fn pawn_position(&self, pawn: &Entity) -> [f32; 2] {
        let [x, y, _] = world_position(pawn, self.keys.pawn_cell, self.keys.pawn_offset);
        [x, y]
    }

    /// Find controllers, pawns, objectives and the game rules entity.
    fn rescan(&mut self, ctx: &Context, tick: i32) {
        for (index, entity) in ctx.entities().iter() {
            let class = entity.class_name.as_ref();
            if class == CONTROLLER {
                self.see_controller(ctx, index, entity);
            } else if class == GAME_RULES {
                self.rules_entity = Some(index);
            } else if let Some(class_ix) = OBJECTIVE_CLASSES.iter().position(|(c, _)| *c == class) {
                self.see_objective(index, entity, class_ix, tick);
            }
        }
    }

    fn see_controller(&mut self, ctx: &Context, index: i32, controller: &Entity) {
        let team = controller.get_i64(self.keys.ctrl_team);
        let hero_id = controller.get_i64(self.keys.ctrl_hero);
        if !(2..=3).contains(&team) || hero_id <= 0 {
            return; // spectators, SourceTV, players who have not picked yet
        }
        let player_ix = match self.controller_to_player.get(&index) {
            Some(&ix) => ix,
            None => {
                let ix = self.players.len() as PlayerIx;
                let sample_count = self.sample_ticks.len();
                let name = controller
                    .get_string(self.keys.ctrl_name)
                    .unwrap_or_else(|| format!("Player {}", ix + 1));
                self.players.push(PlayerState {
                    controller: index,
                    pawn: None,
                    info: Player {
                        name,
                        hero_id: hero_id as u32,
                        hero: format!("Hero {hero_id}"),
                        team: team as u8,
                        lane: controller.get_i64(self.keys.ctrl_lane) as i32,
                    },
                    ult_start: 0.0,
                    ult_end: 0.0,
                    last_pos: [0.0, 0.0],
                    samples: PlayerSamples {
                        x: vec![0; sample_count],
                        y: vec![0; sample_count],
                        health: vec![0; sample_count],
                        max_health: vec![0; sample_count],
                        net_worth: vec![0; sample_count],
                        alive: vec![0; sample_count],
                        rejuv: vec![0; sample_count],
                    },
                });
                self.controller_to_player.insert(index, ix);
                ix
            }
        };
        let pawn = controller
            .get_handle(self.keys.ctrl_pawn)
            .and_then(|handle| ctx.entities().get_by_handle(handle))
            .filter(|entity| entity.class_name.as_ref() == PAWN)
            .map(|entity| entity.index);
        let player = &mut self.players[player_ix as usize];
        player.info.hero_id = hero_id as u32;
        if let Some(pawn) = pawn
            && player.pawn != Some(pawn)
        {
            player.pawn = Some(pawn);
            self.pawn_to_player.insert(pawn, player_ix);
        }
    }

    fn see_objective(&mut self, index: i32, entity: &Entity, class_ix: usize, tick: i32) {
        if let Some(&ix) = self.objective_by_entity.get(&index)
            && self.objectives[ix as usize].serial == entity.serial
        {
            return;
        }
        let Some(keys) = self.objective_keys.get(class_ix).and_then(Option::as_ref) else {
            return;
        };
        let [x, y, _] = world_position(entity, keys.cell, keys.offset);
        let health = entity.get_i64(keys.health) as i32;
        let ix = self.objectives.len() as u16;
        self.objectives.push(TrackedObjective {
            entity: index,
            serial: entity.serial,
            class: class_ix,
            last_health: health,
            objective: Objective {
                kind: OBJECTIVE_CLASSES[class_ix].1,
                team: entity.get_i64(keys.team) as u8,
                lane: entity.get_i64(keys.lane) as i32,
                x,
                y,
                spawn_tick: tick,
                killed_tick: None,
                health: vec![[tick, health]],
                max_health: entity.get_i64(keys.max_health) as i32,
            },
        });
        self.objective_by_entity.insert(index, ix);
    }

    fn player_for_pawn(&self, entity_index: Option<i32>) -> Option<PlayerIx> {
        self.pawn_to_player.get(&entity_index?).copied()
    }

    fn player_for_pawn_handle(&self, handle: Option<u32>) -> Option<PlayerIx> {
        self.player_for_pawn(protobuf_handle_index(handle))
    }

    fn push(&mut self, tick: i32, kind: EventKind) {
        self.events.push(Event { tick, kind });
    }

    fn on_tick(&mut self, ctx: &Context, events: &[GameEvent]) {
        let tick = ctx.tick();
        self.last_tick = tick;
        if ctx.tick_interval() > 0.0 {
            self.tick_rate = (1.0 / ctx.tick_interval()).round();
        }
        if !self.keys.resolved {
            self.resolve_keys(ctx);
            if !self.keys.resolved {
                return;
            }
        }
        if tick >= self.next_rescan {
            self.rescan(ctx, tick);
            self.next_rescan = tick + RESCAN_INTERVAL;
        }

        self.track_game_rules(ctx, tick);
        self.flush_damage(tick, false);

        // Messages can reference an entity that appeared since the last rescan.
        let needs_fresh_entities = events.iter().any(|event| {
            matches!(
                event.msg_type,
                MSG_HERO_KILLED | MSG_BOSS_KILLED | MSG_REJUV_STATUS | MSG_TEAM_MSG
            )
        });
        if needs_fresh_entities && self.next_rescan != tick + RESCAN_INTERVAL {
            self.rescan(ctx, tick);
        }
        for event in events {
            self.on_message(ctx, tick, event);
        }

        self.track_ultimates(ctx, tick);
        if tick >= self.next_sample {
            self.sample(ctx, tick);
            self.next_sample = tick - tick.rem_euclid(SAMPLE_INTERVAL) + SAMPLE_INTERVAL;
        }
    }

    fn track_game_rules(&mut self, ctx: &Context, tick: i32) {
        let Some(rules) = self.rules_entity.and_then(|ix| ctx.entities().get(ix)) else {
            return;
        };
        let start_time = rules.get_f32(self.keys.rules_start_time);
        if start_time > 0.0 {
            self.game_start_time = start_time;
        }
        let paused = rules.get_bool(self.keys.rules_paused);
        match (paused, self.pause_start) {
            (true, None) => self.pause_start = Some(tick),
            (true, Some(_)) => self.paused_ticks += 1,
            (false, Some(start)) => {
                self.pauses.push([start, tick]);
                self.pause_start = None;
            }
            (false, None) => {}
        }
    }

    fn on_message(&mut self, ctx: &Context, tick: i32, event: &GameEvent) {
        let payload = event.payload.as_slice();
        match event.msg_type {
            MSG_DAMAGE => {
                if let Ok(msg) = pb::CCitadelUserMessageDamage::decode(payload) {
                    self.on_damage(ctx, tick, &msg);
                }
            }
            MSG_HERO_KILLED => {
                let Ok(msg) = pb::CCitadelUserMsgHeroKilled::decode(payload) else {
                    return;
                };
                let Some(victim) = self.player_for_pawn(msg.entindex_victim) else {
                    return;
                };
                let killer = self
                    .player_for_pawn(msg.entindex_scorer)
                    .or_else(|| self.player_for_pawn(msg.entindex_attacker));
                let assisters = msg
                    .entindex_assisters
                    .iter()
                    .filter_map(|&ix| self.player_for_pawn(Some(ix)))
                    .collect();
                let [x, y] = msg
                    .entindex_victim
                    .and_then(|ix| ctx.entities().get(ix))
                    .map(|pawn| self.pawn_position(pawn))
                    .unwrap_or(self.players[victim as usize].last_pos);
                self.push(
                    tick,
                    EventKind::Kill {
                        victim,
                        killer,
                        assisters,
                        x,
                        y,
                        bounty: msg.killfeed_gold.unwrap_or(0),
                        first_blood: msg.first_blood.unwrap_or(false),
                    },
                );
            }
            MSG_BOSS_KILLED => {
                let Ok(msg) = pb::CCitadelUserMsgBossKilled::decode(payload) else {
                    return;
                };
                let Some(&objective) = protobuf_handle_index(msg.entity_killed)
                    .and_then(|ix| self.objective_by_entity.get(&ix))
                else {
                    return;
                };
                let tracked = &mut self.objectives[objective as usize];
                // A patron "dies" once per phase; keep the first kill tick for everything else.
                if tracked.objective.killed_tick.is_none()
                    && tracked.objective.kind != ObjectiveKind::Patron
                {
                    tracked.objective.killed_tick = Some(tick);
                }
                let killer = self.player_for_pawn_handle(msg.entity_killer);
                self.push(
                    tick,
                    EventKind::ObjectiveKilled {
                        objective,
                        killer,
                        gold: msg.killfeed_gold.unwrap_or(0),
                    },
                );
            }
            MSG_MID_BOSS_SPAWNED => self.push(tick, EventKind::MidbossSpawn),
            MSG_REJUV_STATUS => {
                let Ok(msg) = pb::CCitadelUserMsgRejuvStatus::decode(payload) else {
                    return;
                };
                let Some(player) = self.player_for_pawn_handle(msg.player_pawn) else {
                    return;
                };
                match msg.event_type.unwrap_or(0) {
                    REJUV_PICKED_UP => self.push(
                        tick,
                        EventKind::RejuvPickup {
                            player,
                            team: msg.user_team.unwrap_or(0) as u8,
                            killing_team: msg.killing_team.unwrap_or(0) as u8,
                        },
                    ),
                    REJUV_ENDED => self.push(tick, EventKind::RejuvEnd { player }),
                    _ => {}
                }
            }
            MSG_KILL_STREAK => {
                let Ok(msg) = pb::CCitadelUserMsgKillStreak::decode(payload) else {
                    return;
                };
                if msg.streak_ended.unwrap_or(false)
                    && let Some(player) = self.player_for_pawn_handle(msg.player_pawn)
                {
                    self.push(tick, EventKind::StreakEnded { player });
                }
            }
            MSG_TEAM_MSG => {
                let Ok(msg) = pb::CCitadelUserMsgTeamMsg::decode(payload) else {
                    return;
                };
                let team = msg.team_number.unwrap_or(0) as u8;
                let gold = msg.killfeed_gold.unwrap_or(0);
                let player = protobuf_handle_index(msg.player_controller)
                    .and_then(|ix| self.controller_to_player.get(&ix).copied());
                match msg.event_type.unwrap_or(0) {
                    TEAM_MSG_URN_PICKUP => self.push(tick, EventKind::UrnPickup { player, team }),
                    TEAM_MSG_URN_RETURNED => {
                        self.push(tick, EventKind::UrnReturned { player, team, gold })
                    }
                    TEAM_MSG_RIFT_CAPTURED => {
                        self.push(tick, EventKind::RiftCaptured { team, gold })
                    }
                    _ => {}
                }
            }
            MSG_PLAYER_RESPAWNED => {
                let Ok(msg) = pb::CCitadelUserMsgPlayerRespawned::decode(payload) else {
                    return;
                };
                if let Some(player) = self.player_for_pawn_handle(msg.player_pawn) {
                    self.push(tick, EventKind::Respawn { player });
                }
            }
            MSG_GAME_OVER => {
                let Ok(msg) = pb::CCitadelUserMessageGameOver::decode(payload) else {
                    return;
                };
                let winning_team = msg.winning_team.unwrap_or(0) as u8;
                self.game_over_tick = Some(tick);
                self.winning_team = Some(winning_team);
                self.push(tick, EventKind::GameOver { winning_team });
            }
            _ => {}
        }
    }

    fn on_damage(&mut self, ctx: &Context, tick: i32, msg: &pb::CCitadelUserMessageDamage) {
        if self.server_tick_offset.is_none()
            && let Some(server_tick) = msg.server_tick
        {
            self.server_tick_offset = Some(server_tick - tick);
        }
        let amount = msg.damage.unwrap_or(0);
        if amount <= 0 || msg.attacker_class != Some(CLASS_HERO) {
            return;
        }
        let Some(attacker) = self.player_for_pawn(msg.entindex_attacker) else {
            return;
        };

        if msg.victim_class == Some(CLASS_HERO) {
            let Some(victim) = self.player_for_pawn(msg.entindex_victim) else {
                return;
            };
            if victim == attacker {
                return;
            }
            let [x, y] = msg
                .entindex_victim
                .and_then(|ix| ctx.entities().get(ix))
                .map(|pawn| self.pawn_position(pawn))
                .unwrap_or(self.players[victim as usize].last_pos);
            let entry = self.hero_damage.entry((attacker, victim)).or_default();
            entry.amount += amount;
            entry.x = x;
            entry.y = y;
        } else if let Some(&objective) = msg
            .entindex_victim
            .and_then(|ix| self.objective_by_entity.get(&ix))
        {
            let entry = self.objective_damage.entry(objective).or_default();
            entry.amount += amount;
            if !entry.attackers.contains(&attacker) {
                entry.attackers.push(attacker);
            }
        }
    }

    /// Emit summed damage for buckets that have ended (or all of it when `force`).
    fn flush_damage(&mut self, tick: i32, force: bool) {
        let hero_bucket = tick.div_euclid(DAMAGE_BUCKET);
        if force || hero_bucket != self.hero_bucket {
            let stamp = self.hero_bucket * DAMAGE_BUCKET;
            let mut pairs: Vec<_> = self.hero_damage.drain().collect();
            pairs.sort_by_key(|(pair, _)| *pair);
            for ((attacker, victim), damage) in pairs {
                self.events.push(Event {
                    tick: stamp,
                    kind: EventKind::Damage {
                        attacker,
                        victim,
                        amount: damage.amount,
                        x: damage.x,
                        y: damage.y,
                    },
                });
            }
            self.hero_bucket = hero_bucket;
        }
        let objective_bucket = tick.div_euclid(OBJECTIVE_BUCKET);
        if force || objective_bucket != self.objective_bucket {
            let stamp = self.objective_bucket * OBJECTIVE_BUCKET;
            let mut hits: Vec<_> = self.objective_damage.drain().collect();
            hits.sort_by_key(|(objective, _)| *objective);
            for (objective, mut hit) in hits {
                hit.attackers.sort_unstable();
                self.events.push(Event {
                    tick: stamp,
                    kind: EventKind::ObjectiveDamage {
                        objective,
                        amount: hit.amount,
                        attackers: hit.attackers,
                    },
                });
            }
            self.objective_bucket = objective_bucket;
        }
    }

    /// An ultimate cast shows up as its cooldown window being rewritten to start "now".
    /// Cooldown-reduction effects rewrite the same fields with a start in the past,
    /// which is what the engine-time check filters out.
    fn track_ultimates(&mut self, ctx: &Context, tick: i32) {
        let Some(now) = self.engine_time(tick) else {
            return;
        };
        for ix in 0..self.players.len() {
            let Some(controller) = ctx.entities().get(self.players[ix].controller) else {
                continue;
            };
            let start = controller.get_f32(self.keys.ctrl_ult_start);
            let end = controller.get_f32(self.keys.ctrl_ult_end);
            let player = &mut self.players[ix];
            if start == player.ult_start && end == player.ult_end {
                continue;
            }
            player.ult_start = start;
            player.ult_end = end;
            // Which of the two fields holds the start differs between builds; take the earlier.
            let (begins, ends) = if start <= end {
                (start, end)
            } else {
                (end, start)
            };
            if ends - begins > 1.0 && (begins - now).abs() <= 0.5 {
                let [x, y] = player.last_pos;
                self.push(
                    tick,
                    EventKind::UltCast {
                        player: ix as PlayerIx,
                        x,
                        y,
                    },
                );
            }
        }
    }

    fn sample(&mut self, ctx: &Context, tick: i32) {
        self.sample_ticks.push(tick);
        for ix in 0..self.players.len() {
            let controller = ctx.entities().get(self.players[ix].controller);
            let pawn = self.players[ix].pawn.and_then(|p| ctx.entities().get(p));
            let position = pawn.map(|p| self.pawn_position(p));
            let health = pawn.map_or(0, |p| p.get_i64(self.keys.pawn_health) as i32);
            let keys = &self.keys;
            let player = &mut self.players[ix];
            if let Some(position) = position {
                player.last_pos = position;
            }
            let samples = &mut player.samples;
            samples.x.push(player.last_pos[0].round() as i32);
            samples.y.push(player.last_pos[1].round() as i32);
            match controller {
                Some(c) => {
                    let alive = c.get_bool(keys.ctrl_alive);
                    samples.health.push(if alive { health } else { 0 });
                    samples
                        .max_health
                        .push(c.get_i64(keys.ctrl_max_health) as i32);
                    samples
                        .net_worth
                        .push(c.get_i64(keys.ctrl_net_worth) as i32);
                    samples.alive.push(u8::from(alive));
                    samples.rejuv.push(u8::from(c.get_bool(keys.ctrl_rejuv)));
                }
                None => {
                    // Player left: hold the last known values.
                    samples.health.push(0);
                    samples
                        .max_health
                        .push(samples.max_health.last().copied().unwrap_or(0));
                    samples
                        .net_worth
                        .push(samples.net_worth.last().copied().unwrap_or(0));
                    samples.alive.push(0);
                    samples.rejuv.push(0);
                }
            }
        }
        for tracked in &mut self.objectives {
            if tracked.objective.killed_tick.is_some() {
                continue;
            }
            let Some(entity) = ctx
                .entities()
                .get(tracked.entity)
                .filter(|entity| entity.serial == tracked.serial)
            else {
                continue;
            };
            let Some(keys) = self.objective_keys[tracked.class].as_ref() else {
                continue;
            };
            let health = entity.get_i64(keys.health) as i32;
            let max_health = entity.get_i64(keys.max_health) as i32;
            tracked.objective.max_health = tracked.objective.max_health.max(max_health);
            if health != tracked.last_health {
                tracked.last_health = health;
                tracked.objective.health.push([tick, health]);
            }
        }
    }

    fn finish(
        mut self,
        header: &pb::CDemoFileHeader,
        match_id: u64,
        hero_names: &HashMap<u32, String>,
    ) -> Timeline {
        self.flush_damage(self.last_tick, true);
        if let Some(start) = self.pause_start {
            self.pauses.push([start, self.last_tick]);
        }
        self.events.sort_by_key(|event| event.tick);

        let offset = self.server_tick_offset.unwrap_or(0);
        // The start time is engine time; no pause can precede the start of the match.
        let game_start_tick = if self.game_start_time > 0.0 && self.server_tick_offset.is_some() {
            ((self.game_start_time * self.tick_rate).round() as i32 - offset).max(0)
        } else {
            0
        };

        let mut players = Vec::with_capacity(self.players.len());
        let mut samples = Vec::with_capacity(self.players.len());
        for mut state in self.players {
            if let Some(name) = hero_names.get(&state.info.hero_id) {
                state.info.hero = name.clone();
            }
            players.push(state.info);
            samples.push(state.samples);
        }

        Timeline {
            schema: SCHEMA_VERSION,
            meta: Meta {
                match_id,
                map: header.map_name.clone().unwrap_or_default(),
                build: header.build_num.unwrap_or(0),
                tick_rate: self.tick_rate as u32,
                total_ticks: self.last_tick,
                game_start_tick,
                game_over_tick: self.game_over_tick,
                winning_team: self.winning_team,
                server_tick_offset: offset,
                extractor: extractor_id(),
                parser: "boon-deadlock 0.19".to_string(),
            },
            players,
            pauses: self.pauses,
            events: self.events,
            objectives: self.objectives.into_iter().map(|t| t.objective).collect(),
            samples: Samples {
                interval: SAMPLE_INTERVAL,
                ticks: self.sample_ticks,
                players: samples,
            },
        }
    }
}

/// Parse a replay into a timeline.
pub fn extract(path: &Path, options: &Options) -> Result<Timeline> {
    let parser = Parser::from_file(path).with_context(|| format!("opening {}", path.display()))?;
    let header = parser.file_header().context("reading the demo header")?;

    let mut classes: HashSet<&str> = [PAWN, CONTROLLER, GAME_RULES].into_iter().collect();
    classes.extend(OBJECTIVE_CLASSES.iter().map(|(class, _)| *class));
    let messages: HashSet<u32> = [
        MSG_DAMAGE,
        MSG_HERO_KILLED,
        MSG_GAME_OVER,
        MSG_BOSS_KILLED,
        MSG_MID_BOSS_SPAWNED,
        MSG_REJUV_STATUS,
        MSG_KILL_STREAK,
        MSG_TEAM_MSG,
        MSG_PLAYER_RESPAWNED,
    ]
    .into_iter()
    .collect();

    let mut extractor = Extractor::new();
    parser
        .run_to_end_with_event_types_filtered(&classes, &messages, |ctx, events| {
            extractor.on_tick(ctx, events)
        })
        .context("parsing the demo")?;

    let mut hero_names = HashMap::new();
    if !options.no_catalog {
        // Best effort: without the catalog heroes are labelled by id.
        if let Ok(names) = boon::CatalogNames::load(None) {
            for player in &extractor.players {
                let id = player.info.hero_id;
                hero_names.insert(id, names.hero_name(i64::from(id)).to_string());
            }
        }
    }

    // Valve names replay files after the match id.
    let match_id = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| stem.parse().ok())
        .unwrap_or(0);

    Ok(extractor.finish(&header, match_id, &hero_names))
}
