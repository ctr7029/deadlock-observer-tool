import type { MomentKind, Timeline } from "./types";

export const TEAM_COLORS: Record<number, string> = { 2: "#f0b23c", 3: "#6aa3ff" };
export const NEUTRAL_COLOR = "#9aa3b2";

export const KIND_COLORS: Record<MomentKind, string> = {
  fight: "#f0604a",
  pick: "#f09a3c",
  objective: "#3cc6a8",
  mid_boss: "#b07cf0",
};

export function teamColor(team: number): string {
  return TEAM_COLORS[team] ?? NEUTRAL_COLOR;
}

function pausedTicksBefore(timeline: Timeline, tick: number): number {
  let total = 0;
  for (const [start, end] of timeline.pauses) total += Math.max(0, Math.min(tick, end) - start);
  return total;
}

/** Seconds on the in-game match clock at a demo tick. Mirrors `Timeline::match_seconds`. */
export function matchSeconds(timeline: Timeline, tick: number): number {
  const start = timeline.meta.game_start_tick;
  const paused = pausedTicksBefore(timeline, tick) - pausedTicksBefore(timeline, start);
  return (tick - start - paused) / timeline.meta.tick_rate;
}

/** Mirrors `Timeline::tick_at_match_seconds`. */
export function tickAtMatchSeconds(timeline: Timeline, seconds: number): number {
  const start = timeline.meta.game_start_tick;
  let tick = start + Math.round(seconds * timeline.meta.tick_rate);
  for (const [pauseStart, pauseEnd] of [...timeline.pauses].sort((a, b) => a[0] - b[0])) {
    if (pauseStart >= start && pauseStart < tick) tick += pauseEnd - pauseStart;
  }
  return Math.max(0, Math.min(tick, timeline.meta.total_ticks));
}

export function formatClock(seconds: number): string {
  const sign = seconds < 0 ? "-" : "";
  const total = Math.floor(Math.abs(seconds));
  return `${sign}${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
}

export function matchClock(timeline: Timeline, tick: number): string {
  return formatClock(matchSeconds(timeline, tick));
}

/** "26:40" or "1600" to seconds; null if it is not a clock. */
export function parseClock(text: string): number | null {
  const parts = text.trim().split(":");
  if (parts.length === 0 || parts.length > 3) return null;
  let seconds = 0;
  for (const part of parts) {
    if (!/^\d+(\.\d+)?$/.test(part.trim())) return null;
    seconds = seconds * 60 + Number(part);
  }
  return seconds;
}

/** Short label for a hero dot: "NH" for Nurse Harrow, "Bil" for Billy. */
export function heroAbbreviation(hero: string): string {
  const words = hero.replace(/^The /, "").split(/[\s&]+/).filter(Boolean);
  if (words.length > 1) return words.map((word) => word[0]).join("").slice(0, 3).toUpperCase();
  return (words[0] ?? "?").slice(0, 3);
}

type Child = Node | string | null | undefined | false;

/** Create an element. Text always goes in as text, never as HTML: replay data is untrusted. */
export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  attrs: Record<string, string> = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  for (const [name, value] of Object.entries(attrs)) {
    if (name === "class") el.className = value;
    else el.setAttribute(name, value);
  }
  for (const child of children) {
    if (child === null || child === undefined || child === false) continue;
    el.append(child);
  }
  return el;
}

/** Size a canvas for the display's pixel ratio and return a context scaled to CSS pixels. */
export function prepareCanvas(canvas: HTMLCanvasElement): { ctx: CanvasRenderingContext2D; width: number; height: number } {
  const ratio = window.devicePixelRatio || 1;
  const width = canvas.clientWidth;
  const height = canvas.clientHeight;
  if (canvas.width !== Math.round(width * ratio) || canvas.height !== Math.round(height * ratio)) {
    canvas.width = Math.round(width * ratio);
    canvas.height = Math.round(height * ratio);
  }
  const ctx = canvas.getContext("2d")!;
  ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
  ctx.clearRect(0, 0, width, height);
  return { ctx, width, height };
}
