// Shapes sent by the Rust backend. Keep in step with crates/timeline, crates/core and src-tauri.

export interface Meta {
  match_id: number;
  map: string;
  build: number;
  tick_rate: number;
  total_ticks: number;
  game_start_tick: number;
  game_over_tick: number | null;
  winning_team: number | null;
}

export interface Player {
  name: string;
  hero_id: number;
  hero: string;
  /** 2 = Hidden King, 3 = Archmother. */
  team: number;
  lane: number;
}

export interface TimelineEvent {
  tick: number;
  type: string;
  [field: string]: unknown;
}

export interface KillEvent extends TimelineEvent {
  type: "kill";
  victim: number;
  killer: number | null;
  x: number;
  y: number;
}

export interface ObjectiveKilledEvent extends TimelineEvent {
  type: "objective_killed";
  objective: number;
}

export type ObjectiveKind = "guardian" | "walker" | "base_guardian" | "shrine" | "patron" | "mid_boss";

export interface Objective {
  kind: ObjectiveKind;
  team: number;
  lane: number;
  x: number;
  y: number;
  spawn_tick: number;
  killed_tick: number | null;
}

export interface PlayerSamples {
  x: number[];
  y: number[];
  health: number[];
  max_health: number[];
  alive: number[];
  rejuv: number[];
}

export interface Timeline {
  meta: Meta;
  players: Player[];
  pauses: [number, number][];
  events: TimelineEvent[];
  objectives: Objective[];
  samples: { interval: number; ticks: number[]; players: PlayerSamples[] };
}

export type MomentKind = "fight" | "pick" | "objective" | "mid_boss";

export interface Moment {
  id: number;
  kind: MomentKind;
  start_tick: number;
  peak_tick: number;
  end_tick: number;
  x: number;
  y: number;
  score: number;
  reasons: string[];
  title: string;
  place: string;
  participants: number[];
  kills: number;
  focus: number | null;
}

export interface Card {
  moment_id: number;
  state: "upcoming" | "live";
  seconds: number;
  primary: boolean;
  pinned: boolean;
}

export interface Snapshot {
  tick: number;
  paused: boolean;
  timescale: number;
  sync: "locked" | "free_running" | "lost";
  source: "none" | "manual" | "console_log" | "jump";
  anchor_age: number;
  horizon_seconds: number;
  preroll_seconds: number;
  floor_score: number;
  sync_seconds: number;
  cards: Card[];
  more: number;
  console_log: string | null;
}

export interface ReplayView {
  path: string;
  from_cache: boolean;
  timeline: Timeline;
  moments: Moment[];
}

export interface HotkeyInfo {
  keys: string;
  label: string;
  registered: boolean;
}

export interface Startup {
  path: string | null;
  at_seconds: number | null;
}

export type Action =
  | { type: "toggle_pause" }
  | { type: "nudge"; seconds: number }
  | { type: "set_speed"; speed: number }
  | { type: "sync_at"; seconds: number }
  | { type: "set_sync_clock"; seconds: number }
  | { type: "seek"; tick: number }
  | { type: "jump_to"; moment: number }
  | { type: "pin" }
  | { type: "dismiss" }
  | { type: "horizon"; delta: number };
