# Deadlock Observer Tool — Spec

Status: draft 2, 2026-12-02. The extractor, core and a first desktop app are built (v0.1, see §0); in-game sync is still untested.

An open source companion for people observing Deadlock replays. It parses the replay `.dem` ahead of time and shows what is about to happen roughly X seconds before the observer's playback position reaches it, so the camera is already on the fight when it starts.

Throughout this document, claims are tagged by how they were established:

- **[measured]** — run against the sample replay `147312234.dem` in this repo (615 MB, 57:23, 6v6, 64 ticks/s, 220,388 ticks).
- **[inferred]** — deduced from measured data but not confirmed in the game's replay viewer.
- **[untested]** — a design assumption that still needs a spike.

---

## 0. What v0.1 implements

The rest of this document is the design. This section records what exists in the repository and where it differs.

| Part | State in v0.1 |
|---|---|
| Extractor (§7) | Built in Rust on the `boon-deadlock` crate (`crates/extract`). One pass, about 6 s for the 615 MB sample. Fills the raw-only fields the Python spike could not: guardians, bounty, first blood, kill scorer, objective killer, rejuvenator, urn and rift events. Golden test on the sample. |
| Timeline file (§7.2) | `crates/timeline`, schema 1. Plain JSON (about 6 MB for the sample), not compressed. Cached per replay by file name, size and modified time rather than by content hash. |
| Moments and scoring (§5) | `crates/core`. Implemented as specified, with one change: the raw point total is squashed with `100 × (1 − e^(−raw/80))` instead of being clamped at 100, because ten moments in the sample tied at the cap. Chained-moment hints (§5.4) are not built. |
| Playback clock and scheduler (§4, §5.4) | `crates/core`. Manual anchors, pause, timescale, nudge, pin, dismiss, hysteresis. |
| Sync adapters (§4.3) | Manual sync only is usable. A console-log tail is implemented from the engine's format strings and is **[untested]**. The tool does not send `demo_gototick` itself: a jump moves the tool's clock and copies the command to the clipboard. No screen reading. |
| UI (§6) | Tauri 2 window: cards, full-match timeline, schematic minimap, all-moments list, compact always-on-top mode. Not built: the zoomed timeline strip, the net-worth graph, minimap ghosts at +X s, spoiler levels, hero portraits, spectator-key hints, rebindable hotkeys. |
| Stack (§7.3) | As planned, except the UI is plain TypeScript with no framework (the window is small enough not to need one), and the window polls the backend at 10 Hz and interpolates, instead of receiving a 30 Hz stream. |

Checked on the sample: 76 kills, 34 objective kills, every player's kills and deaths equal to the scoreboard, 83 moments of which 75 clear the card floor. The app was launched on the sample and its cards, timeline and minimap observed running through a fight; its hotkeys and buttons have not been exercised by hand. Not checked: anything that needs the game running (§10, questions 1 and 2), and whether the ranking matches an observer's judgement (question 10).

---

## 1. Goals and non-goals

### Goals

1. Parse a Deadlock replay once and build a complete, tick-stamped timeline of everything worth pointing a camera at.
2. During playback, show upcoming moments X seconds early (X configurable, default 15 s), ranked so the observer knows which of several simultaneous things to watch.
3. Stay in sync with the game's replay position through play, pause, speed changes and seeks, with a visible indication of how trustworthy the sync currently is.
4. Stay out of the way: a second-monitor or always-on-top window driven by global hotkeys, usable without alt-tabbing out of the game.
5. Run entirely locally. No account, no upload, no telemetry.
6. Be easy to keep working across game patches: one isolated parsing layer, a versioned intermediate file, and golden tests on real replays.

### Non-goals

- **Live matches.** A live game has no future to read. (Delayed HTTP broadcasts are an open question, not a v1 goal.)
- **Automatic camera control or directing.** The tool advises; the observer drives. A "jump to this moment" helper is in scope, auto-switching cameras is not.
- **Reading or writing game memory, injecting into the game process, or modifying game files.** Sync uses only what the game exposes on purpose (console, log file, screen).
- **Stats site / post-match analytics.** Parsers like boon already do that well.
- **Editing or cutting replays, video capture, OBS integration.** Possible later; not this project's core.
- **Games other than Deadlock.**

---

## 2. Parser evaluation and decision

Five existing parsers were evaluated on 2026-12-02. Two were run against the sample; three were assessed from their repositories only (no Rust toolchain or .NET SDK on this machine).

| Parser | Language | License | Last release / push | Level | Ran on sample? | Notes |
|---|---|---|---|---|---|---|
| **boon** (`pnxenopoulos/boon`) | Rust core, Python bindings (PyO3), CLI | MIT | 0.19.0, 2026-10-21 | High-level Deadlock datasets, plus raw events/entities in the Rust crate | **Yes** — Python 0.19.0, clean | Deadlock-only. 24 ready-made tables. Tracks patches explicitly (separate versions before/after the 2026-09-29 update). Ships name/map catalogs (`boon-data`). |
| **deadem** (`Igor-Losev/deadem`) | JavaScript (Node, Deno, Bun, browser) | MIT | 5.1.0, 2026-11-27 | Low-level: every message, every entity field | **Yes** — `@deademx/deadlock` 5.1.0, clean | Also has a seekable `Player` and a demo `Cutter`. README states support up to build 6868 but it parsed this file without error. No Deadlock-specific derived data. |
| **source2-demo** (`Rupas1k/source2-demo`) | Rust | MIT or Apache-2.0 (dual) | 0.6.0, 2026-11-27 | Low-level, observer-macro API | No | On crates.io. Dota 2 / Deadlock / CS2. Can also rewrite demos. Compiles to WASM (its inspector runs in the browser). |
| **haste** (`blukai/haste`) | Rust | BSD-3-Clause | No releases; last commit 2026-10-22 | Low-level, performance-first | No | Not on crates.io (git dependency), needs `protoc`, README warns the API is unstable and uses a lot of `unsafe`. Claims ~0.7 s for a 31-minute match. |
| **DemoFile.Net** (`saul/demofile-net`) | C# | MIT | Last push 2026-11-16 | Strongly typed entities via generated schema | No | Most stars (187). Recent work is CS2-focused; Deadlock support depends on a regenerated static schema per game update. |

### Decision: boon

boon is the primary parser. Reasons, in order of weight:

1. **It already encodes the Deadlock-specific knowledge this tool needs.** Pause-aware match clock, objective health tracking, mid boss / rift / urn lifecycles, fog-of-war minimap state, ability cooldown changes and even a teamfight detector are implemented and documented with known limits. With a low-level parser we would re-derive all of that.
2. **Speed.** Each parse pass over the 615 MB sample took 3–4 s **[measured]**; deadem took 18–25 s for a full pass **[measured]**. Both are fine for a one-time preprocess, but fast passes make iterating on the scoring model much more pleasant.
3. **Python + Polars for tuning, Rust for shipping.** Interest scoring is the heart of the product and will be tuned by looking at data. The same parser is available as a Rust crate (`boon-deadlock`) for the shipped app.
4. **MIT**, active, Deadlock-only, and explicit about build compatibility.

Known costs of this choice:

- **The Python tables drop fields we need** (details in §3): guardians are missing from `objectives`, kill events lose bounty/first-blood/scorer, objective kills lose the killer, and rejuvenator event types are partly unlabelled. The Rust crate exposes raw events (`Parser::events`, `decode_event_payload`) and per-tick entity access (`run_to_end`), so these are reachable there — **[untested]**, read from the crate's public API, not compiled here.
- **Shipping needs Rust.** Not installed on the development machine yet.

**Fallback: deadem.** It is already proven on the sample for exactly the raw messages boon's Python API hides, and it would allow an all-TypeScript app. The extractor sits behind a versioned JSON contract (§7.2) so swapping the backend does not touch the rest of the tool. Switch if boon falls behind a game patch for long, or if its Rust raw API turns out to be insufficient.

Not chosen: **source2-demo** is the best low-level Rust option and the natural second fallback; **haste** is fast but unstable and unpublished; **DemoFile.Net** would pull the project into .NET with no offsetting benefit.

---

## 3. Parser findings on the sample

Reproduce with `spike/probe.py` (boon) and `spike/raw_messages.mjs` (deadem, raw messages).

### 3.1 Time stamps

All **[measured]**:

- The demo runs at **64 ticks/s**. Every event carries a **demo tick**, counted from the start of the recording.
- **Demo ticks keep counting through an in-match pause.** The sample has one pause: ticks 66,752–67,989 (1,237 ticks, 19.3 s).
- **Match clock** = (tick − `game_start_tick` − paused ticks so far) / 64. boon provides this as `tick_to_match_seconds` / `tick_to_match_clock`. In the sample `game_start_tick` is 2, so the recording starts at 0:00 with no draft or pre-game.
- **Engine game time**, used by cooldown fields and by some messages' `gametime`, is a third clock: (server tick − paused ticks) / 64, where server tick = demo tick + 7,668 in this file (constant to within one tick). Checked against a `BossKilled` message: tick 28,956 → `gametime` 572.25.
- Game over is tick 217,829 (56:24); the recording continues to 220,388.

The tool uses **demo ticks as its only internal time base**, because that is what the replay viewer seeks by. Match clock is display-only.

### 3.2 What can be extracted

| Data | Source | Sample count | Reliability | Notes |
|---|---|---|---|---|
| **Hero kills** | `HeroKilled` message → boon `kills` | 76 | **High.** Totals equal the scoreboard (76 kills, 76 deaths); per-player deaths match 12/12, kills 11/12. | The one mismatch is a kill whose attacker entity is not a hero pawn (boon reports attacker 0). The raw message has a separate `entindex_scorer` field that should resolve it **[inferred]**. |
| **Assists** | same message | 194 | High | List of assisting heroes per kill. |
| Kill bounty, first blood, killing ability | raw `HeroKilled`: `killfeed_gold`, `first_blood`, `killer_ability_id` | 76 | High, **raw only** | Not in boon's Python table. Bounty is a strong interest signal. |
| Kill streaks | raw `KillStreak`: `num_kills`, `streak_ended` | 104 | High, raw only | Gives "shutdown" moments directly. |
| **Kill position** | not in the kill message; join victim pawn state at the kill tick | 76/76 located | High | Exact-tick lookups are cheap (0.4 s for all kills). |
| **Damage events** | `Damage` message → boon `damage` | 96,612 total; 21,267 hero→hero | High | Amount, pre-mitigation amount, victim health after, hitgroup, crit, melee type, ability id, attacker/victim class. Positions via pawn state (raw message also has an `origin`). |
| **Player positions** | pawn entity state → boon `player_ticks` / `snapshots` | 2.4 M rows at every tick; 150,335 at 4 Hz | High | x/y/z plus view angles, for all 12 players, every tick. Use sampled snapshots: the full table is 766 MB in memory, the 4 Hz one 48 MB. |
| Health, alive/dead, respawn, level, in-combat timers | same | — | High | |
| **Souls / net worth** | controller state: `gold_net_worth`, `souls`, `spent_souls` | per tick | High | Team lead and swings are a simple aggregate. Largest 30 s swing in the sample: 29,630 at 49:05. |
| Soul gains by source | raw `CurrencyChanged`: `delta`, `currency_source`, `new_value` | 67,412 | High, raw only | Source enum not decoded yet. |
| **Ability use** | `ImportantAbilityUsed` → boon `abilities` | 3,135 (67 names) | **Medium.** | By Valve's own naming this is "important" uses, not every cast. Includes item actives. Names are internal ids and can mislead: `ability_punkgoat_ult` fires 131 times, the same count as Billy's slot-0 cooldown restarts, so it is almost certainly not his ultimate **[inferred]**. |
| **Ultimate casts** | derived: cooldown restarts on ability slot 6 (boon `ability_ticks`) | 213 raw restarts | **Medium, needs validation.** | No dedicated "ult cast" message exists. Cooldown-reduction effects rewrite the same fields and must be filtered out; charge-based ults differ. boon's `ultimate_cooldown_start/end` player columns look unreliable on this build (start is later than end) — do not use them. |
| **Objective damage** | `Damage` by victim class; `BossDamaged` message | guardian 1,639 · walker 947 · barracks boss 1,031 · shrine 452 · patron 925 · mid boss 2,519 | High | Class codes were mapped to entity classes with deadem: 1 hero, 4 trooper, 5 guardian, 6 neutral, 8 mid boss, 28 shrine, 29 walker, 30 barracks boss, 31 patron. |
| **Objective health over time** | entity state → boon `objectives` | 6,317 change rows | High **except guardians** | Walker, barracks, shrine, patron (with phase), mid boss. **Guardians are not in this table.** |
| **Objective kills** | raw `BossKilled`: killed entity + class, killer entity, team, position, gold | 34 = 6 guardians, 6 walkers, 12 barracks bosses, 4 shrines, 5 mid boss, 1 patron phase | High, **raw only** | This is the only place guardian kills and the *killer* of any objective appear. Killer can be a trooper. The final patron kill has no `BossKilled`; it is the `GameOver` message at tick 217,829. Guardian = `CNPC_TrooperBoss` is **[inferred]** from class name, count (6) and lane positions. |
| **Mid boss** | `MidBossSpawned`, `BossKilled`, health via `objectives` | 5 spawns, 5 kills | High | Fight start is visible earlier as damage to class 8. Next-spawn timer is in `world_ticks`. |
| **Rejuvenator** | raw `RejuvStatus` (41 messages, event types 4/5/6); per-player `has_rejuvenator` flag; 15 `CCitadelItemPickupRejuv` entities (3 per boss kill) | 15 type-4, 13 type-5, 13 type-6 | **Medium.** State is reliable; event semantics are not confirmed. | **[inferred]** type 4 = a player picks up one of three drops (seconds after the kill, carries the killing team and the picker's team, so steals are visible: one occurs at tick 166,095); types 5 and 6 = used / ended, from seconds to about three minutes later, lining up with `has_rejuvenator` turning off. boon labels type 6 as `picked_up` and 4/5 as `unknown`, which looks wrong for this build. |
| **Pauses** | game rules state → boon `world_ticks.is_paused`; raw `ChatEvent` | 1 pause | High | `ChatEvent` also gives who paused and the 3-2-1 unpause countdown. |
| Rift (koth) | boon `rift`; raw `TeamMsg` type 3 | 7 | High | Announce, activate and capture ticks, winner, lane, position. |
| Urn | boon `urn`; raw `TeamMsg` types 1–2 | 9 returns | High | Pickup, drop, return, carrier, delivery point. Slow table (about 20 s). |
| Respawns | raw `PlayerRespawned` | 84 | High, raw only | |
| Fog of war | boon `enemy_minimap_ticks` | not probed | — | Which enemies each team could see. Useful for "ambush" detection later. |
| Chat, pings, item purchases, flex slots, neutrals, troopers | boon tables | present | High | Not needed for v1. |
| Player input | `svc_UserCmds` | 2.6 M messages | not probed | Buttons and view angles exist in the file. |

### 3.3 Not in the demo, or not directly

- **No "fight" or "teamfight" event.** Fights must be derived by clustering damage and kills (§5).
- **No explicit ultimate-cast event** and no reliable one-row-per-cast ability log. See the two ability rows above.
- **No positions on kill or ability messages.** They come from joining entity state at the event tick.
- **No guardian data in boon's `objectives` table** (the data is in the file; this is a boon gap).
- **No hero, ability or item names** — ids only. Names, icons and map bounds come from an external catalog matched to the game version (boon uses `boon-data`, which it downloads on first lookup).
- **No draft or bans in this file.** boon documents that the `BannedHeroes` message is frequently absent; it is absent here, and the recording starts at 0:00.
- **No voice.** No voice-data messages appear in the file.
- **No wall-clock time for events.** Everything is ticks.
- **Nothing about the viewer's playback** — current position, speed, paused state and camera belong to the game client at viewing time, not to the file. This is the sync problem (§4).
- **Unknown:** whether in-match spectator or caster camera choices are recoverable (the file contains `CameraController` messages and observer pawns; not investigated).

---

## 4. Lookahead model and replay-clock sync

### 4.1 Lookahead

Because the whole replay is parsed before playback, "seeing the future" is just an index lookup. The interesting part is *when* to tell the observer.

- Every moment (§5) has a `start_tick` (first hostile contact), a `peak_tick` (the most important instant, e.g. first kill or objective death) and an `end_tick`.
- Its **cue tick** is `start_tick − preroll`, where preroll (default 3 s) is how early the camera should already be settled.
- A moment becomes an **upcoming card** when `cue_tick − now ≤ X × timescale × 64`. X is the horizon in *real* seconds, default 15, adjustable 5–60 by hotkey. Scaling by playback speed keeps the warning at X real seconds at 2× or 0.5×.
- The card counts down to the cue, then shows "LIVE" until `end_tick`, then drops off.
- After a seek, the upcoming list is rebuilt from the new position instantly.

### 4.2 The playback clock

The tool keeps its own model of where the viewer is:

```
tick(now) = anchor_tick + (now − anchor_time) × 64 × timescale      while playing
tick(now) = anchor_tick                                             while paused
```

An **anchor** is any moment the tool learns the true demo tick. Between anchors the clock free-runs. Anything that changes position or rate without the tool knowing (seek, pause, speed change, a hitch) makes it wrong until the next anchor, so the design goal is: anchors should be frequent, cheap and automatic, and the UI must show the age and source of the last one.

Demo ticks keep running through recorded match pauses, so a match pause needs no special handling in the clock.

### 4.3 Anchor sources

Ranked by preference. Only the last is known to work today.

1. **Console log tail [untested].** The engine binaries (client version 6895, 2026-12-01) contain the commands `demo_info` ("Print information about currently playing demo"), `demo_gototick`, `demo_pause`, `demo_resume`, `demo_togglepause`, `demo_timescale`, `demo_marktick`, `demo_gotomark` and `demoui`, a `-condebug` / `con_logfile` console log, and log lines such as `Demo paused at engine time %g, demo tick %d` and `Demo Skipping: skipping to demo tick %d …`. Plan: the user adds `-condebug` to launch options; the tool tails `game/citadel/console.log` and re-anchors on any line carrying a demo tick; the tool installs a small `.cfg` that makes the observer's pause/speed/seek keys also run `demo_info`. Result: every pause, seek and speed change re-anchors by itself.
2. **Tool-initiated seeks [untested].** For "jump to this moment", the tool writes `demo_gototick <tick>` into a cfg file and the observer presses one bound key that `exec`s it. The tool then knows the target tick exactly.
3. **Screen read of the match clock [untested, later].** Capture the HUD clock, OCR it, convert match clock → tick. Works with no game configuration; ambiguous only during a recorded pause.
4. **Manual anchor [works by construction].** The observer presses a global hotkey at a known instant (replay start, or types the clock shown on screen). Nudge keys shift ±0.25 s. The tool's own pause and speed hotkeys mirror what the observer does in game. This is the M3 baseline and the permanent fallback.

Ruled out: reading game memory (anti-cheat risk and a non-goal). A remote console (`-netconport`) would be ideal but no such string was found in the engine binaries, so it is assumed absent.

### 4.4 Sync status

Always visible: source of the last anchor, seconds since it, and a three-state indicator — **locked** (automatic anchor within the last 30 s), **free-running** (older, or manual), **lost** (a seek or rate change is suspected). Cards dim when sync is not locked.

---

## 5. Event model and interest scoring

Three layers: raw **events** → clustered **moments** → a ranked **schedule**.

### 5.1 Events

Flat, tick-stamped records, straight from the parser with positions joined in:

`kill`, `damage` (hero→hero only, aggregated to 0.25 s buckets per attacker/victim pair), `ability`, `ult_cast`, `objective_damage_start`, `objective_killed`, `midboss_spawn`, `midboss_killed`, `rejuv_pickup`, `rejuv_end`, `rift_announce`, `rift_captured`, `urn_pickup`, `urn_returned`, `pause_start`, `pause_end`, `streak_ended`, `respawn`, `game_over`.

Each has `tick`, `type`, `team`, actor and target hero ids where they apply, `x`/`y`, and type-specific fields (bounty, damage, health after, objective id).

### 5.2 Moments

A moment is what a card represents. Kinds:

- **Fight** — a cluster of hero-vs-hero damage and kills.
- **Pick** — a kill with at most three participants and a short lead-up.
- **Objective** — a push on, or the death of, a guardian, walker, shrine, barracks boss or patron.
- **Mid boss** — the boss attempt, the kill, and the rejuvenator pickups as one moment.
- **Rift / urn** — contested captures and returns.
- **Swing** — a large net-worth change in a short window with no single obvious cause.
- **Info** — pause, game over. Shown on the timeline, never ranked.

**Fight clustering.** Process hero→hero damage and kills in tick order. An event joins an active fight if it is within `R` map units of the fight's running centre and within `G` seconds of its last event; otherwise it starts a new one. Starting values: `R = 2,500`, `G = 6 s` — **[untested]**, to be tuned. Fights with fewer than two heroes per side and no kill are dropped. `start_tick` is the first damage (this is why damage matters: it gives the lead-up before the first kill), `peak_tick` is the first kill or, with no kills, the tick of maximum damage rate.

Baseline for comparison: boon's built-in detector with default settings found 181 clusters in the sample, 53 containing kills, covering 71 of 76 kills **[measured]**. That is far too many cards unranked, which is the case for scoring.

Events are then attached to moments: ult casts inside a fight's window and radius, objective damage near a fight (a fight under a walker is one moment, not two), rejuvenator pickups to their boss kill.

### 5.3 Interest score

Each moment gets a score from 0 to 100, plus the one or two reasons that contributed most, which are shown on the card ("4 kills · ends 9-streak · walker falls").

Starting formula — additive, every weight **[untested]**:

| Signal | Points | Source |
|---|---|---|
| Kills | 12 each, +10 per kill beyond the second by the same hero | `kill` |
| Participants | 3 per hero beyond four | damage |
| Fight intensity | up to 15, by hero damage relative to combined max health of participants | damage + player state |
| Bounty | up to 15, by total kill gold relative to average net worth | raw `HeroKilled` |
| Shutdown | 10 if a streak of five or more ends | raw `KillStreak` |
| First blood | 10 | raw `HeroKilled` |
| Ultimates | 4 each, max 16 | `ult_cast` |
| Objective falls | guardian 10, walker 20, shrine 20, barracks boss 15, patron phase 35, game-ending 50 | raw `BossKilled`, `GameOver` |
| Mid boss | 25 for the kill, +20 if the rejuvenator is picked up by the non-killing team | `BossKilled`, `RejuvStatus` |
| Net-worth swing | up to 20, by 30 s change in team lead relative to total net worth | player state |
| Close call | 6 per hero who drops below 10 % health and survives | player state |
| Rejuvenator in play | ×1.2 if either team holds it | player state |
| Game phase | ×0.8 before 10:00, ×1.2 after 30:00 | clock |

The point total is mapped to 0–100 with `100 × (1 − e^(−raw/80))` rather than clamped, so the largest fights still rank against each other (80 raw points ≈ 63, 160 ≈ 86).

The absolute numbers matter less than the ordering, and both will be tuned by watching the sample with the tool's ranking beside it. Weights are data (`ScoringConfig` in `crates/core`), not logic.

### 5.4 Scheduling: what to watch

- At most **three** upcoming cards are shown; the rest are counted ("+2 more").
- The top card is the **primary** recommendation. Overlapping moments are ordered by score.
- **Hysteresis:** once a primary moment is live it stays primary unless another moment's score exceeds it by 50 %, so the tool does not tell the observer to leave a fight for a marginally better one.
- **Chained moments:** if a higher-scored moment starts within 10 s of the current one ending, its card shows the travel hint early ("then: mid boss, 6 s").
- A moment below a floor score (default 20) never produces a card; it still appears as a tick on the timeline.
- The observer can **pin** a card (keeps it primary) or **dismiss** it.

---

## 6. Observer UI

One window, meant for a second monitor, with a compact always-on-top variant for single-monitor use. Dark, high-contrast, readable at a glance; team colours follow the game's.

### 6.1 Layout

```
┌──────────────────────────────────────────────────────────────┬──────────────┐
│  UPCOMING                                                    │   MINIMAP    │
│  ┌────────────────────────────────────────────────────────┐  │              │
│  │ ▶ in 0:11   FIGHT · 5v4 · mid lane            score 78 │  │  hero dots,  │
│  │   4 kills · ends 9-streak · walker falls               │  │  ghosts at   │
│  │   watch: Bebop [key 7]                                 │  │  +X s, fight │
│  └────────────────────────────────────────────────────────┘  │  rings,      │
│  ┌──────────────────────────┐ ┌──────────────────────────┐   │  objectives  │
│  │ in 0:19  PICK · yellow   │ │ in 0:41  MID BOSS        │   │              │
│  └──────────────────────────┘ └──────────────────────────┘   │              │
├──────────────────────────────────────────────────────────────┴──────────────┤
│ 31:42 ▸ 1.0×   sync: LOCKED (console, 4 s ago)        horizon 15 s          │
│ ▁▂▃▅▆▅▃▂▁▁▂▃▅▇▆▄▂  net-worth lead                                           │
│ ──┃──▮▮──┃┃───◆──▮▮▮▮──┃──▓▓──◆──┃──▮▮───  kills ┃ fights ▮ objectives ◆    │
│               ▲ playhead   ░░░ lookahead window         ▓ pause             │
└─────────────────────────────────────────────────────────────────────────────┘
```

### 6.2 Timeline

- Full match on one bar, with a zoomed strip (±2 minutes) above it.
- Kill ticks coloured by killing team; fight blocks with height by score; objective diamonds; mid boss and rejuvenator markers; rift and urn markers; recorded pauses hatched.
- Net-worth lead as an area graph behind the bar.
- Playhead, and the lookahead window shaded ahead of it.
- Click or hotkey to select a moment; "jump" prepares a seek to its cue tick (§4.3, item 2).

### 6.3 Upcoming cards

Each card shows: countdown to cue (or LIVE), kind, where (lane and nearest landmark), who (hero portraits by team), score, the top reasons, and a **camera suggestion** — the hero who makes the play and lives: scored by share of the fight's hero damage dealt, plus kills and assists, minus a penalty for dying that is larger the earlier the death (`FocusWeights` in `crates/core`). The first version used damage dealt plus taken, which picked a hero who dies in roughly 34 of the sample's 53 moments with kills; the current rule picks one in none of them, with the spectator key for that player if the mapping can be established (open question 5).

Spoiler level is a setting: *full* (default; outcomes shown), *hint* (kind and place only), for observers who prefer to react naturally.

### 6.4 Minimap

- Hero positions at the current playback tick, from the 4 Hz samples, interpolated.
- Optional ghosts showing each hero's position at +X seconds, so rotations are visible before they arrive.
- Rings on upcoming and live moments, sized by score.
- Objective state (alive, under attack, dead), mid boss and rift status.
- Map image and world bounds come from the catalog, not from the demo.

### 6.5 Hotkeys

Global, all rebindable, defaults chosen to avoid the game's own bindings:

| Action | Default |
|---|---|
| Anchor: "playback is at 0:00 now" / at the typed clock | `Ctrl+Alt+S` |
| Nudge clock −0.25 s / +0.25 s | `Ctrl+Alt+[` / `Ctrl+Alt+]` |
| Mirror pause / resume | `Ctrl+Alt+Space` |
| Mirror speed down / up | `Ctrl+Alt+-` / `Ctrl+Alt+=` |
| Prepare jump to primary moment / next / previous | `Ctrl+Alt+J` / `Ctrl+Alt+→` / `Ctrl+Alt+←` |
| Pin / dismiss primary card | `Ctrl+Alt+P` / `Ctrl+Alt+X` |
| Horizon shorter / longer | `Ctrl+Alt+,` / `Ctrl+Alt+.` |
| Toggle compact overlay | `Ctrl+Alt+O` |

The mirror keys are only needed while sync is manual; with console-log sync they are redundant.

---

## 7. Architecture and stack

### 7.1 Shape

```
 match.dem
    │
    ▼
┌───────────────┐   timeline.json (versioned, cached by file hash)
│   Extractor   │ ───────────────────────────────┐
│  (boon)       │                                │
└───────────────┘                                ▼
                                   ┌──────────────────────────┐
 console.log ─▶ sync adapters ───▶ │           Core           │
 hotkeys ─────▶ (log tail,         │  timeline index          │
 screen ──────▶  manual, OCR)      │  moment builder + scorer │
                                   │  playback clock          │
                                   │  scheduler               │
                                   └────────────┬─────────────┘
                                                │ state stream (30 Hz)
                                                ▼
                                   ┌──────────────────────────┐
                                   │   UI (timeline, cards,   │
                                   │   minimap, settings)     │
                                   └──────────────────────────┘
```

Four parts with hard boundaries:

1. **Extractor.** `.dem` in, `timeline.json` out. The only code that knows about a parser. Runs once per replay (target: under 30 s for an hour-long match), result cached next to the app's data.
2. **Core.** Loads a timeline, builds and scores moments, owns the playback clock and the schedule. Pure logic, no I/O beyond the sync adapters; fully testable offline.
3. **Sync adapters.** Each produces anchors `(tick, timescale, paused, source, time)`. Independent of each other; the clock takes the most recent trustworthy one.
4. **UI.** Renders the core's state stream. No logic of its own.

### 7.2 The timeline file

The contract between extractor and everything else. Versioned (`schema: 1`), JSON, compressed on disk.

```
meta        match id, build, tick rate, total ticks, game_start_tick, game_over_tick,
            winner, extractor name + version, catalog version
players     slot, hero id, team, name, lane          (steam ids optional, off by default)
pauses      [start_tick, end_tick]
events      [{tick, type, team, actor, target, x, y, …}]        sorted by tick
objectives  [{id, type, team, lane, x, y, health: [[tick, hp], …], killed_tick, killer}]
samples     4 Hz per player: tick, x, y, health, alive, net_worth        (columnar)
```

Moments and scores are **not** stored: they are recomputed by the core, so scoring can be retuned without re-parsing.

### 7.3 Stack

- **Extractor:** Rust, using the `boon-deadlock` crate, built as a library plus a small CLI (`dlobs-extract match.dem -o timeline.json`). The Python probe in `spike/` remains only as the parser evaluation.
- **App shell:** Tauri 2. Gives a small native binary, global hotkeys, always-on-top windows, file watching for the log tail, and lets the extractor link in directly.
- **Core:** Rust, in the Tauri backend.
- **UI:** TypeScript, no framework (Svelte was the original plan; the window turned out small enough not to need it); timeline and minimap drawn on canvas.
- **Scoring research:** Python + Polars notebooks against timeline files, outside the app.
- **Platform:** Windows first (where Deadlock runs natively). Nothing in the design is Windows-only except paths.

The alternative considered is Electron with deadem as the extractor: one language end to end and a parser already proven on the sample for raw messages, at the cost of a larger app, slower parsing, and rewriting boon's Deadlock-specific derivations. The timeline contract keeps that door open.

### 7.4 Testing

- **Golden timeline tests** on the sample: 76 kills, 194 assists, 34 objective kills (6 guardians, 6 walkers, 12 barracks bosses, 4 shrines, 5 mid boss, 1 patron phase), 7 rift captures, 9 urn returns, 1 pause of 1,237 ticks, game over at tick 217,829.
- **Scoreboard cross-check** built into the extractor: kill events per player must equal the final scoreboard counters, or the timeline is flagged.
- **Clock tests:** scripted anchor sequences (pause, 2×, seek) against expected ticks.
- A small set of replays from different game builds, added as patches land.

---

## 8. Licensing

- **This project: MIT.** Matches boon and deadem, and keeps it easy for others to reuse the extractor or the timeline format.
- **Dependencies:** boon — MIT. deadem — MIT. source2-demo — MIT or Apache-2.0. haste — BSD-3-Clause. DemoFile.Net — MIT. Tauri — MIT or Apache-2.0. Polars — MIT. No copyleft in the planned stack.
- **Valve protobuf definitions** are compiled into every parser above (boon ships them as `boon-proto`). We consume them through the parser and do not vendor them.
- **Game assets are Valve's.** Hero portraits, ability icons and the minimap image are not MIT and must not be committed to the repo. Load them from the user's own game install or fetch a catalog at first run, with attribution. The licence terms of `boon-data` need checking before depending on it (open question 8).
- **Replays contain personal data** — Steam IDs, player names, chat. The tool is local-only; timeline files omit Steam IDs and chat by default; sample replays are never committed (the repo's sample is 615 MB and stays untracked).
- **Disclaimer** in the README: not affiliated with or endorsed by Valve; Deadlock is a trademark of Valve Corporation.

---

## 9. Milestones

| # | Milestone | Outcome | Exit test |
|---|---|---|---|
| 0 | **Parser spike** — done | Parser chosen; extractable data known (§3) | `spike/probe.py` reproduces §3 numbers |
| 1 | **Sync spike** — still to do, and still the largest unknown | Know which anchor sources actually work in the replay viewer | In game: `-condebug` log is written during replay playback; `demo_info` prints the tick; a bound key can run it; `demo_gototick` from an exec'd cfg works |
| 2 | **Extractor v1** — superseded by 5 | `timeline.json` schema 1 from the Python extractor | Golden tests pass on the sample for everything boon's tables provide |
| 3 | **Moments and scoring** — built, untuned | Clustering, score, schedule as a library; static HTML report of a replay's ranked moments | Watching the sample, the top 20 moments are ones a human observer agrees with; no card for a non-event |
| 4 | **Observer MVP** — built; exit test not yet run | Tauri app: timeline, upcoming cards, manual sync, hotkeys | Observe the full sample using only the tool's cues and the manual anchor |
| 5 | **Rust extractor + raw fields** — done | Guardians, bounty, first blood, scorer, objective killer, rejuvenator events | Golden tests for raw-only counts; scoreboard cross-check 12/12 |
| 6 | **Automatic sync and jump** — log tail and clipboard jump written, untested in game | Console-log anchors; jump-to-moment | Clock stays within 0.25 s through pause, 2× and seeks without manual input |
| 7 | **Minimap and camera suggestions** — schematic minimap and suggested hero built; no ghosts | Live minimap with ghosts; suggested hero per card | — |
| 8 | **Release** | Installer, docs, catalog handling, tested across at least three game builds | — |
| Later | Screen-read sync; delayed-broadcast support; highlight list export; clip cutting (deadem and source2-demo can both write demos) | | |

---

## 10. Open questions

1. **Does console-based sync work in Deadlock's replay viewer?** Do `demo_info`, `-condebug` and key binds function during replay playback, and what exactly is printed? Everything in §4.3 items 1–2 depends on this. The commands exist in the binaries; none has been run.
2. **How does the observer currently control playback** — the replay UI's own controls, console commands, or both? This decides which keys the sync cfg has to wrap.
3. **Rejuvenator event semantics.** Confirm in the viewer what `RejuvStatus` types 4, 5 and 6 mean on the current build, and how the three-pickup rejuvenator distributes its buff.
4. **Ultimate casts.** Is "cooldown restart on slot 6" right for every hero, including charge-based and toggle ultimates? Needs a per-hero check against the viewer, or a better signal (modifier application, `AbilitiesChanged`).
5. **Spectator hotkeys.** How do player slots map to the spectator number keys, and is `spec_player` usable in replays? Needed for the "watch: hero [key]" hint.
6. **Does boon's Rust API expose everything the raw messages hold** (decoded `BossKilled`, `HeroKilled`, `RejuvStatus`, `KillStreak`, `CurrencyChanged`)? If not: contribute upstream, or use deadem / source2-demo for those fields. **Answered: yes.** `Parser::run_to_end_with_event_types_filtered` hands over raw user messages, and `boon-proto` decodes them; the extractor uses exactly this.
7. **Patch cadence.** How quickly does boon follow game updates, and what should the tool do with a replay newer than its parser — refuse, or try and flag?
8. **Catalog and assets.** Licence and stability of `boon-data`; whether to read names and images from the local game install instead.
9. **Guardian identification.** Confirm `CNPC_TrooperBoss` is the guardian and `CNPC_BarrackBoss` the base guardians, and how both map to lanes.
10. **Scoring ground truth.** Whose judgement tunes the weights? A handful of observers marking "should have been on camera" moments in a few replays would turn §5.3 from guesswork into something testable.
11. **Is one replay representative?** All measurements are from a single 57-minute 6v6 match on one build. Short games, stomps, other modes (Street Brawl) and older builds are untested.
12. **Delayed live broadcasts.** boon's README does not mention them; deadem and DemoFile.Net parse HTTP broadcasts. With a broadcast delay of a minute or more the same lookahead would work live. Worth a look after v1.
