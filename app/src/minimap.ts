// A schematic minimap drawn from replay data only: objectives, hero positions, and
// rings where the carded moments will happen. No game art is used.

import type { Moment, Objective, ReplayView, Snapshot } from "./types";
import { KIND_COLORS, heroAbbreviation, prepareCanvas, teamColor } from "./util";

/** A position jump this large between samples is a respawn or teleport, not movement. */
const TELEPORT_UNITS = 2500;

export class MinimapView {
  private replay: ReplayView | null = null;
  private extent = 11000;
  /** Rotate 180° so either team can be at the bottom. */
  flipped = false;

  constructor(private canvas: HTMLCanvasElement) {}

  setReplay(replay: ReplayView) {
    this.replay = replay;
    let extent = 1000;
    for (const objective of replay.timeline.objectives) {
      extent = Math.max(extent, Math.abs(objective.x), Math.abs(objective.y));
    }
    for (const samples of replay.timeline.samples.players) {
      for (let i = 0; i < samples.x.length; i += 40) {
        extent = Math.max(extent, Math.abs(samples.x[i]), Math.abs(samples.y[i]));
      }
    }
    this.extent = extent * 1.06;
  }

  /** Interpolated position and state of one player at a tick. */
  private playerAt(index: number, tick: number) {
    const samples = this.replay!.timeline.samples;
    const columns = samples.players[index];
    const count = samples.ticks.length;
    if (!columns || count === 0) return null;
    const exact = (tick - samples.ticks[0]) / samples.interval;
    const i = Math.min(count - 1, Math.max(0, Math.floor(exact)));
    const j = Math.min(count - 1, i + 1);
    let t = Math.min(1, Math.max(0, exact - i));
    const dx = columns.x[j] - columns.x[i];
    const dy = columns.y[j] - columns.y[i];
    if (Math.hypot(dx, dy) > TELEPORT_UNITS) t = 0;
    return {
      x: columns.x[i] + dx * t,
      y: columns.y[i] + dy * t,
      alive: columns.alive[i] === 1,
      health: columns.max_health[i] > 0 ? columns.health[i] / columns.max_health[i] : 0,
      rejuv: columns.rejuv[i] === 1,
    };
  }

  draw(tick: number, snap: Snapshot | null, now: number) {
    const { ctx, width, height } = prepareCanvas(this.canvas);
    if (!this.replay) return;
    const timeline = this.replay.timeline;
    const size = Math.min(width, height);
    const originX = (width - size) / 2;
    const originY = (height - size) / 2;
    const scale = size / (this.extent * 2);
    const sign = this.flipped ? -1 : 1;
    // World +y is drawn up.
    const sx = (x: number) => originX + size / 2 + sign * x * scale;
    const sy = (y: number) => originY + size / 2 - sign * y * scale;

    ctx.fillStyle = "#11151c";
    ctx.beginPath();
    ctx.roundRect(originX, originY, size, size, 10);
    ctx.fill();

    this.drawLanes(ctx, sx, sy);
    for (const objective of timeline.objectives) this.drawObjective(ctx, objective, tick, sx, sy);

    // Where the carded moments will happen.
    const cards = snap?.cards ?? [];
    for (const card of [...cards].reverse()) {
      const moment = this.replay.moments[card.moment_id];
      if (moment) this.drawMomentRing(ctx, moment, card.primary, card.state === "live", card.seconds, sx, sy, scale, now, tick);
    }

    // Heroes.
    const primary = cards.find((card) => card.primary);
    const focus = primary ? this.replay.moments[primary.moment_id]?.focus : null;
    ctx.font = "600 9px system-ui, sans-serif";
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    timeline.players.forEach((player, index) => {
      const state = this.playerAt(index, tick);
      if (!state) return;
      const x = sx(state.x);
      const y = sy(state.y);
      const color = teamColor(player.team);
      if (!state.alive) {
        ctx.strokeStyle = color;
        ctx.globalAlpha = 0.35;
        ctx.lineWidth = 1.5;
        ctx.beginPath();
        ctx.moveTo(x - 4, y - 4);
        ctx.lineTo(x + 4, y + 4);
        ctx.moveTo(x + 4, y - 4);
        ctx.lineTo(x - 4, y + 4);
        ctx.stroke();
        ctx.globalAlpha = 1;
        return;
      }
      ctx.fillStyle = color;
      ctx.beginPath();
      ctx.arc(x, y, 9, 0, Math.PI * 2);
      ctx.fill();
      if (state.rejuv || index === focus) {
        ctx.strokeStyle = state.rejuv ? KIND_COLORS.mid_boss : "#ffffff";
        ctx.lineWidth = 2;
        ctx.beginPath();
        ctx.arc(x, y, 11.5, 0, Math.PI * 2);
        ctx.stroke();
      }
      // Health as a dark wedge eaten out of the dot.
      if (state.health < 0.98) {
        ctx.fillStyle = "rgba(10, 12, 16, 0.55)";
        ctx.beginPath();
        ctx.moveTo(x, y);
        ctx.arc(x, y, 9, -Math.PI / 2, -Math.PI / 2 + Math.PI * 2 * (1 - state.health));
        ctx.fill();
      }
      ctx.fillStyle = "#0b0e13";
      ctx.fillText(heroAbbreviation(player.hero), x, y + 0.5);
    });
  }

  /** Faint lines through each lane's objectives, to give the dots some geography. */
  private drawLanes(ctx: CanvasRenderingContext2D, sx: (x: number) => number, sy: (y: number) => number) {
    const lanes = new Map<number, Objective[]>();
    for (const objective of this.replay!.timeline.objectives) {
      if (objective.kind !== "guardian" && objective.kind !== "walker") continue;
      const lane = lanes.get(objective.lane) ?? [];
      lane.push(objective);
      lanes.set(objective.lane, lane);
    }
    ctx.strokeStyle = "#222a37";
    ctx.lineWidth = 10;
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    for (const lane of lanes.values()) {
      if (lane.length < 2) continue;
      lane.sort((a, b) => a.y - b.y);
      ctx.beginPath();
      lane.forEach((objective, i) => {
        if (i === 0) ctx.moveTo(sx(objective.x), sy(objective.y));
        else ctx.lineTo(sx(objective.x), sy(objective.y));
      });
      ctx.stroke();
    }
  }

  private drawObjective(
    ctx: CanvasRenderingContext2D,
    objective: Objective,
    tick: number,
    sx: (x: number) => number,
    sy: (y: number) => number,
  ) {
    if (tick < objective.spawn_tick) return;
    const dead = objective.killed_tick !== null && tick >= objective.killed_tick;
    if (dead && objective.kind === "mid_boss") return;
    const x = sx(objective.x);
    const y = sy(objective.y);
    const radius = { guardian: 5, walker: 7, base_guardian: 4, shrine: 4, patron: 9, mid_boss: 8 }[objective.kind];
    ctx.globalAlpha = dead ? 0.25 : 0.9;
    ctx.strokeStyle = objective.kind === "mid_boss" ? KIND_COLORS.mid_boss : teamColor(objective.team);
    ctx.fillStyle = ctx.strokeStyle;
    ctx.lineWidth = 2;
    ctx.beginPath();
    if (objective.kind === "patron" || objective.kind === "mid_boss") {
      ctx.moveTo(x, y - radius);
      ctx.lineTo(x + radius, y);
      ctx.lineTo(x, y + radius);
      ctx.lineTo(x - radius, y);
      ctx.closePath();
    } else {
      ctx.rect(x - radius, y - radius, radius * 2, radius * 2);
    }
    if (dead) ctx.stroke();
    else ctx.fill();
    ctx.globalAlpha = 1;
  }

  private drawMomentRing(
    ctx: CanvasRenderingContext2D,
    moment: Moment,
    primary: boolean,
    live: boolean,
    seconds: number,
    sx: (x: number) => number,
    sy: (y: number) => number,
    scale: number,
    now: number,
    tick: number,
  ) {
    const x = sx(moment.x);
    const y = sy(moment.y);
    const color = KIND_COLORS[moment.kind];
    const base = Math.max(16, 1300 * scale);
    const pulse = primary ? 1 + 0.12 * Math.sin(now / 220) : 1;
    ctx.fillStyle = color;
    ctx.globalAlpha = live ? 0.22 : 0.12;
    ctx.beginPath();
    ctx.arc(x, y, base * pulse, 0, Math.PI * 2);
    ctx.fill();
    ctx.globalAlpha = primary ? 1 : 0.6;
    ctx.strokeStyle = color;
    ctx.lineWidth = primary ? 3 : 1.5;
    ctx.setLineDash(live ? [] : [6, 5]);
    ctx.beginPath();
    ctx.arc(x, y, base * pulse, 0, Math.PI * 2);
    ctx.stroke();
    ctx.setLineDash([]);

    // Who is on their way there.
    if (primary && !live) {
      ctx.lineWidth = 1;
      ctx.globalAlpha = 0.45;
      for (const index of moment.participants) {
        const state = this.playerAt(index, tick);
        if (!state?.alive) continue;
        ctx.strokeStyle = teamColor(this.replay!.timeline.players[index]?.team ?? 0);
        ctx.beginPath();
        ctx.moveTo(sx(state.x), sy(state.y));
        ctx.lineTo(x, y);
        ctx.stroke();
      }
    }
    ctx.globalAlpha = 1;
    ctx.font = "700 11px system-ui, sans-serif";
    ctx.textAlign = "center";
    ctx.textBaseline = "bottom";
    ctx.fillStyle = "#ffffff";
    ctx.fillText(live ? "LIVE" : `${Math.ceil(seconds)}s`, x, y - base * pulse - 3);
  }
}
