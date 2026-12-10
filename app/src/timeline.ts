// The match timeline: every moment as a bar, kills and objective deaths as marks,
// the playhead, and the window the cards are currently warning about.

import type { KillEvent, Moment, ObjectiveKilledEvent, ReplayView, Snapshot } from "./types";
import { KIND_COLORS, matchClock, matchSeconds, prepareCanvas, teamColor, tickAtMatchSeconds } from "./util";

const PAD = 12;
const LABELS = 16;
const MARKS = 14;

export class TimelineView {
  private replay: ReplayView | null = null;
  private kills: KillEvent[] = [];
  private objectiveKills: ObjectiveKilledEvent[] = [];
  private hoverX: number | null = null;

  constructor(
    private canvas: HTMLCanvasElement,
    private tooltip: HTMLElement,
    onSeek: (tick: number) => void,
  ) {
    canvas.addEventListener("mousemove", (event) => {
      this.hoverX = event.offsetX;
      this.showTooltip(event.offsetX);
    });
    canvas.addEventListener("mouseleave", () => {
      this.hoverX = null;
      this.tooltip.hidden = true;
    });
    canvas.addEventListener("click", (event) => {
      if (this.replay) onSeek(this.tickAt(event.offsetX));
    });
  }

  setReplay(replay: ReplayView) {
    this.replay = replay;
    const events = replay.timeline.events;
    this.kills = events.filter((e): e is KillEvent => e.type === "kill");
    this.objectiveKills = events.filter((e): e is ObjectiveKilledEvent => e.type === "objective_killed");
  }

  private get span(): number {
    return Math.max(1, this.canvas.clientWidth - PAD * 2);
  }

  private xAt(tick: number): number {
    return PAD + (tick / Math.max(1, this.replay!.timeline.meta.total_ticks)) * this.span;
  }

  private tickAt(x: number): number {
    const fraction = Math.min(1, Math.max(0, (x - PAD) / this.span));
    return Math.round(fraction * this.replay!.timeline.meta.total_ticks);
  }

  private momentAt(x: number): Moment | null {
    if (!this.replay) return null;
    let best: Moment | null = null;
    for (const moment of this.replay.moments) {
      if (x < this.xAt(moment.start_tick) - 3 || x > this.xAt(moment.end_tick) + 3) continue;
      if (!best || moment.score > best.score) best = moment;
    }
    return best;
  }

  private showTooltip(x: number) {
    if (!this.replay) return;
    const timeline = this.replay.timeline;
    const moment = this.momentAt(x);
    this.tooltip.textContent = moment
      ? `${matchClock(timeline, moment.start_tick)} · ${moment.title} · ${moment.place} · ${Math.round(moment.score)}`
      : `${matchClock(timeline, this.tickAt(x))} · click to move the tool's clock here`;
    this.tooltip.hidden = false;
    const width = this.tooltip.offsetWidth;
    const left = Math.min(Math.max(4, x - width / 2), this.canvas.clientWidth - width - 4);
    this.tooltip.style.left = `${left}px`;
  }

  draw(tick: number, snap: Snapshot | null) {
    const { ctx, height } = prepareCanvas(this.canvas);
    if (!this.replay) return;
    const timeline = this.replay.timeline;
    const rate = timeline.meta.tick_rate;
    const top = LABELS;
    const baseline = height - MARKS;
    const bodyHeight = baseline - top;

    // Track.
    ctx.fillStyle = "#161b24";
    ctx.fillRect(PAD, top, this.span, bodyHeight);

    // Match clock grid, every five minutes.
    ctx.font = "10px system-ui, sans-serif";
    ctx.textBaseline = "top";
    const lastSecond = matchSeconds(timeline, timeline.meta.total_ticks);
    for (let seconds = 0; seconds <= lastSecond; seconds += 300) {
      const x = this.xAt(tickAtMatchSeconds(timeline, seconds));
      ctx.fillStyle = "#2a3140";
      ctx.fillRect(Math.round(x), top, 1, bodyHeight);
      ctx.fillStyle = "#7c8698";
      ctx.textAlign = seconds === 0 ? "left" : "center";
      ctx.fillText(`${seconds / 60}:00`, x, 2);
    }

    // Recorded pauses: the demo tick keeps counting, the match clock does not.
    for (const [start, end] of timeline.pauses) {
      ctx.fillStyle = "rgba(124, 134, 152, 0.28)";
      ctx.fillRect(this.xAt(start), top, Math.max(2, this.xAt(end) - this.xAt(start)), bodyHeight);
    }

    // The stretch the cards are warning about.
    if (snap) {
      const ahead = (snap.preroll_seconds + snap.horizon_seconds * snap.timescale) * rate;
      ctx.fillStyle = "rgba(255, 255, 255, 0.07)";
      ctx.fillRect(this.xAt(tick), top, this.xAt(Math.min(tick + ahead, timeline.meta.total_ticks)) - this.xAt(tick), bodyHeight);
    }

    // Moments, tallest first so short ones stay visible in front.
    const floor = snap?.floor_score ?? 20;
    const shown = new Set(snap?.cards.map((card) => card.moment_id));
    const hovered = this.hoverX === null ? null : this.momentAt(this.hoverX);
    for (const moment of [...this.replay.moments].sort((a, b) => b.score - a.score)) {
      const x = this.xAt(moment.start_tick);
      const w = Math.max(3, this.xAt(moment.end_tick) - x);
      const barHeight = Math.max(3, (moment.score / 100) * (bodyHeight - 2));
      ctx.globalAlpha = moment.score < floor ? 0.3 : shown.has(moment.id) || moment === hovered ? 1 : 0.75;
      ctx.fillStyle = KIND_COLORS[moment.kind];
      ctx.fillRect(x, baseline - barHeight, w, barHeight);
      if (shown.has(moment.id) || moment === hovered) {
        ctx.globalAlpha = 1;
        ctx.strokeStyle = "#ffffff";
        ctx.lineWidth = 1;
        ctx.strokeRect(x + 0.5, baseline - barHeight + 0.5, w - 1, barHeight - 1);
      }
    }
    ctx.globalAlpha = 1;

    // Kills (coloured by the killer's team) and objective deaths (hollow squares).
    for (const kill of this.kills) {
      const victimTeam = timeline.players[kill.victim]?.team ?? 0;
      const killerTeam = kill.killer !== null ? timeline.players[kill.killer]?.team : victimTeam === 2 ? 3 : 2;
      ctx.fillStyle = teamColor(killerTeam ?? 0);
      ctx.fillRect(Math.round(this.xAt(kill.tick)), baseline + 3, 2, 7);
    }
    for (const event of this.objectiveKills) {
      const objective = timeline.objectives[event.objective];
      if (!objective) continue;
      ctx.strokeStyle = objective.kind === "mid_boss" ? KIND_COLORS.mid_boss : teamColor(objective.team);
      ctx.lineWidth = 1.5;
      ctx.strokeRect(Math.round(this.xAt(event.tick)) - 2.5, baseline + 3.5, 6, 6);
    }

    // Playhead.
    const x = Math.round(this.xAt(tick));
    ctx.fillStyle = "#ffffff";
    ctx.fillRect(x - 1, top - 4, 2, height - top + 4);
    ctx.beginPath();
    ctx.moveTo(x - 5, top - 5);
    ctx.lineTo(x + 5, top - 5);
    ctx.lineTo(x, top + 1);
    ctx.fill();
  }
}
