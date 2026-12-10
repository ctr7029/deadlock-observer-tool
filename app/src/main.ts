// The observer window. The Rust backend owns the replay, clock and scheduler; this
// file polls it, draws, and sends actions back.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { LogicalSize, getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";

import { MinimapView } from "./minimap";
import { TimelineView } from "./timeline";
import type { Action, Card, HotkeyInfo, Moment, ReplayView, Snapshot, Startup } from "./types";
import { KIND_COLORS, formatClock, h, matchClock, matchSeconds, parseClock, teamColor } from "./util";

const POLL_MS = 100;
const COMPACT_SIZE = new LogicalSize(400, 430);

function $<T extends HTMLElement>(id: string): T {
  return document.getElementById(id) as T;
}

let replay: ReplayView | null = null;
let snap: Snapshot | null = null;
let snapAt = 0;
let onTop = false;
let compact = false;
let sizeBeforeCompact: LogicalSize | null = null;
let currentRow: HTMLElement | null = null;

const minimap = new MinimapView($<HTMLCanvasElement>("minimap"));
const timelineView = new TimelineView($<HTMLCanvasElement>("timeline"), $("tooltip"), (tick) => act({ type: "seek", tick }));
const cardElements = new Map<number, HTMLElement>();
const rowElements: HTMLElement[] = [];

/** The backend's tick, carried forward to now so drawing is smooth between polls. */
function liveTick(): number {
  if (!snap || !replay) return 0;
  if (snap.paused) return snap.tick;
  const elapsed = (performance.now() - snapAt) / 1000;
  const tick = snap.tick + elapsed * replay.timeline.meta.tick_rate * snap.timescale;
  return Math.min(tick, replay.timeline.meta.total_ticks);
}

let toastTimer = 0;
function toast(message: string) {
  const el = $("toast");
  el.textContent = message;
  el.hidden = false;
  window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => (el.hidden = true), 4500);
}

async function act(action: Action) {
  const message = await invoke<string | null>("act", { action });
  if (message) toast(message);
  await poll();
}

async function poll() {
  const next = await invoke<Snapshot | null>("poll");
  if (!next) return;
  snap = next;
  snapAt = performance.now();
  render();
}

// ---------------------------------------------------------------- loading

async function openPath(path: string) {
  const status = $("status");
  $("empty").hidden = false;
  status.textContent = `Reading ${path} …`;
  try {
    replay = await invoke<ReplayView>("open_replay", { path });
  } catch (error) {
    status.textContent = `Could not open it: ${error}`;
    if (replay) $("empty").hidden = true;
    return;
  }
  $("empty").hidden = true;
  const { meta, players } = replay.timeline;
  const length = formatClock(matchSeconds(replay.timeline, meta.game_over_tick ?? meta.total_ticks));
  const worthy = replay.moments.filter((moment) => moment.score >= 20).length;
  $("match").textContent = `Match ${meta.match_id} · ${players.length} players · ${length} · ${worthy} moments`;
  minimap.setReplay(replay);
  timelineView.setReplay(replay);
  cardElements.clear();
  $("cards").replaceChildren();
  buildMomentList();
  await poll();
  toast(replay.from_cache ? "Loaded from cache. Sync to the replay to start." : "Replay parsed. Sync to the replay to start.");
}

async function chooseReplay() {
  const picked = await open({
    multiple: false,
    title: "Open a Deadlock replay",
    filters: [{ name: "Deadlock replay or timeline", extensions: ["dem", "json"] }],
  });
  if (typeof picked === "string") await openPath(picked);
}

// ---------------------------------------------------------------- cards

function chips(moment: Moment): HTMLElement[] {
  const players = replay!.timeline.players;
  return [...moment.participants]
    .sort((a, b) => (players[a]?.team ?? 0) - (players[b]?.team ?? 0))
    .map((index) => {
      const chip = h("span", { class: "chip", title: players[index]?.name ?? "" }, players[index]?.hero ?? "?");
      chip.style.background = teamColor(players[index]?.team ?? 0);
      return chip;
    });
}

function createCard(moment: Moment): HTMLElement {
  const focus = moment.focus !== null ? replay!.timeline.players[moment.focus] : undefined;
  const pin = h("button", { class: "primary-only", "data-role": "pin", title: "Keep this card primary (Ctrl+Alt+P)" }, "Pin");
  const dismiss = h("button", { class: "primary-only", title: "Hide this moment (Ctrl+Alt+X)" }, "Dismiss");
  const jump = h("button", { title: "Move the tool here and copy the console command" }, "Jump");
  pin.addEventListener("click", () => act({ type: "pin" }));
  dismiss.addEventListener("click", () => act({ type: "dismiss" }));
  jump.addEventListener("click", () => act({ type: "jump_to", moment: moment.id }));

  const card = h(
    "div",
    { class: "card" },
    h("div", { class: "count" }, h("b", { "data-role": "count" }), h("small", { "data-role": "unit" })),
    h("div", { class: "title" }, moment.title, h("span", {}, `${moment.place} · ${matchClock(replay!.timeline, moment.start_tick)}`)),
    h("div", { class: "score", title: "Interest score, 0 to 100" }, String(Math.round(moment.score))),
    h("div", { class: "reasons" }, moment.reasons.join(" · ")),
    h(
      "div",
      { class: "bottom" },
      focus && h("span", { class: "watch" }, `Watch ${focus.hero}`),
      ...chips(moment),
      h("span", { class: "actions" }, pin, dismiss, jump),
    ),
  );
  card.style.setProperty("--kind", KIND_COLORS[moment.kind]);
  return card;
}

function updateCard(el: HTMLElement, card: Card) {
  el.classList.toggle("primary", card.primary);
  el.classList.toggle("live", card.state === "live");
  const count = el.querySelector<HTMLElement>('[data-role="count"]')!;
  const unit = el.querySelector<HTMLElement>('[data-role="unit"]')!;
  if (card.state === "live") {
    count.textContent = formatClock(card.seconds);
    unit.textContent = "LIVE";
  } else {
    const seconds = Math.ceil(card.seconds);
    count.textContent = seconds > 0 ? String(seconds) : "now";
    unit.textContent = seconds > 0 ? "SECONDS" : "BE THERE";
  }
  const pin = el.querySelector<HTMLElement>('[data-role="pin"]')!;
  pin.textContent = card.pinned ? "Unpin" : "Pin";
  pin.classList.toggle("on", card.pinned);
}

function renderCards() {
  if (!replay || !snap) return;
  const container = $("cards");
  const wanted = new Set(snap.cards.map((card) => card.moment_id));
  for (const [id, el] of cardElements) {
    if (!wanted.has(id)) {
      el.remove();
      cardElements.delete(id);
    }
  }
  snap.cards.forEach((card, position) => {
    const moment = replay!.moments[card.moment_id];
    if (!moment) return;
    let el = cardElements.get(card.moment_id);
    if (!el) {
      el = createCard(moment);
      cardElements.set(card.moment_id, el);
    }
    if (container.children[position] !== el) container.insertBefore(el, container.children[position] ?? null);
    updateCard(el, card);
  });

  const next = $("next");
  if (snap.more > 0) {
    next.textContent = `+${snap.more} more at the same time`;
  } else if (snap.cards.length === 0) {
    const tick = snap.tick;
    const upcoming = replay.moments.find((moment) => moment.score >= snap!.floor_score && moment.start_tick > tick);
    if (upcoming) {
      const wait = (upcoming.start_tick - tick) / replay.timeline.meta.tick_rate / snap.timescale;
      next.textContent = `Quiet. Next: ${upcoming.title} at ${upcoming.place}, ${matchClock(replay.timeline, upcoming.start_tick)} (in ${formatClock(wait)}).`;
    } else {
      next.textContent = "Nothing more above the score floor in this replay.";
    }
  } else {
    next.textContent = "";
  }
}

// ---------------------------------------------------------------- moment list

function buildMomentList() {
  const list = $("moments");
  rowElements.length = 0;
  currentRow = null;
  for (const moment of replay!.moments) {
    const row = h(
      "div",
      { class: moment.score < 20 ? "row minor" : "row", title: moment.reasons.join(" · ") },
      h("span", { class: "when" }, matchClock(replay!.timeline, moment.start_tick)),
      h("span", { class: "what" }, `${moment.title} · ${moment.place}`),
      h("span", { class: "points" }, String(Math.round(moment.score))),
    );
    row.style.setProperty("--kind", KIND_COLORS[moment.kind]);
    row.addEventListener("click", () => act({ type: "jump_to", moment: moment.id }));
    rowElements.push(row);
  }
  list.replaceChildren(...rowElements);
}

function renderMomentList() {
  if (!replay || !snap) return;
  const tick = snap.tick;
  let current: HTMLElement | null = null;
  replay.moments.forEach((moment, index) => {
    const row = rowElements[index];
    if (!row) return;
    const live = tick >= moment.start_tick && tick <= moment.end_tick;
    row.classList.toggle("past", tick > moment.end_tick);
    row.classList.toggle("current", live);
    if (live && !current) current = row;
  });
  if (current && current !== currentRow) {
    (current as HTMLElement).scrollIntoView({ block: "nearest" });
  }
  currentRow = current;
}

// ---------------------------------------------------------------- header

const SYNC_LABELS: Record<Snapshot["sync"], string> = {
  locked: "locked",
  free_running: "free-running",
  lost: "not synced",
};

function render() {
  if (!replay || !snap) return;
  $("clock").textContent = matchClock(replay.timeline, snap.tick);
  const sync = $("sync");
  sync.className = `pill ${snap.sync}`;
  const age = snap.sync === "lost" ? "" : ` · ${formatClock(snap.anchor_age)}`;
  sync.textContent = `${SYNC_LABELS[snap.sync]}${age}`;
  sync.title =
    snap.sync === "lost"
      ? "Type the replay's match clock and press Sync"
      : `Last anchor: ${snap.source.replace("_", " ")}, ${formatClock(snap.anchor_age)} ago. Re-sync if the cards feel early or late.`;
  $("pause").textContent = snap.paused ? "Play" : "Pause";
  $("pause").classList.toggle("on", snap.paused);
  const speed = $<HTMLSelectElement>("speed");
  if (document.activeElement !== speed) speed.value = String(snap.timescale);
  $("horizon").textContent = `${snap.horizon_seconds} s ahead`;
  $("consolepath").textContent = snap.console_log ? `Following ${snap.console_log}` : "";
  $("consolelog").textContent = snap.console_log ? "Stop following" : "Follow console.log…";
  renderCards();
  renderMomentList();
}

function frame() {
  if (replay) {
    const tick = liveTick();
    timelineView.draw(tick, snap);
    if (!compact) minimap.draw(tick, snap, performance.now());
  }
  requestAnimationFrame(frame);
}

// ---------------------------------------------------------------- window modes

async function setOnTop(value: boolean) {
  onTop = value;
  await getCurrentWindow().setAlwaysOnTop(value);
  $("ontop").classList.toggle("on", value);
}

async function setCompact(value: boolean) {
  const appWindow = getCurrentWindow();
  compact = value;
  document.body.classList.toggle("compact", value);
  $("compact").classList.toggle("on", value);
  if (value) {
    const size = await appWindow.innerSize();
    const scale = await appWindow.scaleFactor();
    sizeBeforeCompact = new LogicalSize(size.width / scale, size.height / scale);
    await appWindow.setSize(COMPACT_SIZE);
    await setOnTop(true);
  } else if (sizeBeforeCompact) {
    await appWindow.setSize(sizeBeforeCompact);
  }
}

// ---------------------------------------------------------------- wiring

function syncClockSeconds(): number | null {
  const input = $<HTMLInputElement>("syncclock");
  const seconds = parseClock(input.value);
  input.style.borderColor = seconds === null ? "var(--accent)" : "";
  return seconds;
}

async function showHelp() {
  const hotkeys = await invoke<HotkeyInfo[]>("hotkeys");
  $("hotkeys").replaceChildren(
    ...hotkeys.map((hotkey) =>
      h(
        "tr",
        {},
        h("td", {}, h("kbd", {}, hotkey.keys)),
        h("td", {}, hotkey.label),
        h("td", { class: hotkey.registered ? "" : "unavailable" }, hotkey.registered ? "" : "in use by another app"),
      ),
    ),
  );
  $<HTMLDialogElement>("helpdialog").showModal();
}

async function toggleConsoleLog() {
  let path: string | null = null;
  if (!snap?.console_log) {
    const picked = await open({ multiple: false, title: "Deadlock's console.log", filters: [{ name: "Log", extensions: ["log"] }] });
    if (typeof picked !== "string") return;
    path = picked;
  }
  try {
    await invoke("set_console_log", { path });
  } catch (error) {
    toast(`Could not follow that file: ${error}`);
  }
  await poll();
}

function wire() {
  $("open").addEventListener("click", chooseReplay);
  $("pause").addEventListener("click", () => act({ type: "toggle_pause" }));
  $("speed").addEventListener("change", (event) => act({ type: "set_speed", speed: Number((event.target as HTMLSelectElement).value) }));
  $("ontop").addEventListener("click", () => setOnTop(!onTop));
  $("compact").addEventListener("click", () => setCompact(!compact));
  $("help").addEventListener("click", showHelp);
  $("consolelog").addEventListener("click", toggleConsoleLog);
  $("flip").addEventListener("click", () => (minimap.flipped = !minimap.flipped));

  $("syncnow").addEventListener("click", () => {
    const seconds = syncClockSeconds();
    if (seconds !== null) act({ type: "sync_at", seconds });
  });
  // Keep the backend's sync clock current so the global hotkey uses what is typed.
  $("syncclock").addEventListener("input", () => {
    const seconds = syncClockSeconds();
    if (seconds !== null) act({ type: "set_sync_clock", seconds });
  });
  $("syncclock").addEventListener("keydown", (event) => {
    if (event.key === "Enter") $("syncnow").click();
  });
  for (const button of document.querySelectorAll<HTMLElement>("[data-nudge]")) {
    button.addEventListener("click", () => act({ type: "nudge", seconds: Number(button.dataset.nudge) }));
  }
  for (const button of document.querySelectorAll<HTMLElement>("[data-horizon]")) {
    button.addEventListener("click", () => act({ type: "horizon", delta: Number(button.dataset.horizon) }));
  }

  // Space mirrors pause while the tool itself has focus.
  window.addEventListener("keydown", (event) => {
    const typing = event.target instanceof HTMLInputElement || event.target instanceof HTMLSelectElement;
    if (event.code === "Space" && !typing && replay) {
      event.preventDefault();
      act({ type: "toggle_pause" });
    }
  });
  window.addEventListener("contextmenu", (event) => event.preventDefault());
}

async function start() {
  wire();
  await listen<string>("toast", (event) => {
    toast(event.payload);
    void poll();
  });
  await listen("toggle-compact", () => setCompact(!compact));
  await listen("toggle-on-top", () => setOnTop(!onTop));
  await getCurrentWebview().onDragDropEvent((event) => {
    const empty = $("empty");
    if (event.payload.type === "over" || event.payload.type === "enter") empty.classList.add("dragging");
    else empty.classList.remove("dragging");
    if (event.payload.type === "drop" && event.payload.paths[0]) void openPath(event.payload.paths[0]);
  });
  window.setInterval(() => void poll(), POLL_MS);
  requestAnimationFrame(frame);

  const startup = await invoke<Startup>("startup");
  if (startup.path) {
    await openPath(startup.path);
    if (replay && startup.at_seconds !== null) {
      $<HTMLInputElement>("syncclock").value = formatClock(startup.at_seconds);
      await act({ type: "sync_at", seconds: startup.at_seconds });
    }
  }
}

void start();
