// Render, position interpolation, hover state machine, command sending (spec 5.1, 5.5, 5.6).
// Does not know NetEase internals; talks to Rust only through the commands/events below.
import { pick } from "./lyrics.js";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (sel) => document.querySelector(sel);
const card = $(".w");
const [tpos, tdur] = document.querySelectorAll(".time");
const NOTICE_MS = 5000;           // how long "command had no effect" replaces the lyric line

const LEAVE_DELAY_MS = 150;       // spec 5.5
const COLLAPSE_PROP = "height";   // transitionend filter: one property name
const COLLAPSE_FALLBACK_MS = 600; // transitionend that never fires (> 0.34s transition)

// ---------------------------------------------------------------------------
// Module state. UI owns: interpolated position, hover mode (spec 5.5).
// ---------------------------------------------------------------------------
const ui = {
  presence: { type: "hidden" },   // {type:"hidden"|"notConnected"|"live", fit?:"full"|"coverOnly"}; governs connect/disconnect
  adapter: null,                  // hello.adapter {ok, failed}; ok=false => "incompatible" until the next hello
  notice: null,                   // {text, until} transient "没有生效" line; checked against `until` in tick
  track: null,                    // Track fields; null = live before the first track
  lyrics: [],                     // [{t,text}] of the current track
  anchor: { posSec: 0, at: 0, playing: false },  // interpolation anchor, written only by rebase(); `playing` is stored only here
  dragPos: null,                  // number while dragging the bar (seconds), else null
  timer: 0,                       // the one timer: leave delay (150 ms -> LEAVE) or collapse fallback (-> DONE)
};

// ---------------------------------------------------------------------------
// Hover state machine. Region is changed only by Rust on set_mode; UI never resizes anything.
// ---------------------------------------------------------------------------
const S = { COLLAPSED: "collapsed", EXPANDING: "expanding", EXPANDED: "expanded", COLLAPSING: "collapsing" };
const E = { ENTER: "enter", LEAVE: "leave", READY: "ready", DONE: "done", RESET: "reset" };

// state -> event -> [next state, effect]. Missing entry = ignored (this is how stale async results are dropped).
const TABLE = {
  [S.COLLAPSED]:  { [E.ENTER]: [S.EXPANDING, "expand"] },
  [S.EXPANDING]:  { [E.READY]: [S.EXPANDED, "show"], [E.LEAVE]: [S.COLLAPSED, "reset"] },
  [S.EXPANDED]:   { [E.LEAVE]: [S.COLLAPSING, "hide"] },
  [S.COLLAPSING]: { [E.ENTER]: [S.EXPANDED, "show"], [E.DONE]: [S.COLLAPSED, "reset"] },
};
const RESET_ROW = [S.COLLAPSED, "reset"];   // any state

let state = S.COLLAPSED;

const effects = {
  // set_mode("expanded") must resolve before anything outside the corner is shown; then one frame, then READY.
  expand() {
    invoke("set_mode", { mode: "expanded" })
      .then(() => requestAnimationFrame(() => dispatch(E.READY)))
      .catch((err) => { console.error("set_mode expanded", err); dispatch(E.RESET); });  // Rust stored the mode before applying
  },
  show() { card.classList.add("open"); },
  hide() {
    card.classList.remove("open");
    ui.timer = setTimeout(() => dispatch(E.DONE), COLLAPSE_FALLBACK_MS);  // fallback if transitionend never fires
  },
  reset() {
    clearTimeout(ui.timer);
    ui.dragPos = null;
    card.classList.remove("open");
    invoke("set_mode", { mode: "collapsed" }).catch((err) => console.error("set_mode collapsed", err));  // stays collapsed
  },
};

function dispatch(event) {
  const row = event === E.RESET ? RESET_ROW : TABLE[state][event];
  if (!row) return;
  state = row[0];
  effects[row[1]]();
}

// ---------------------------------------------------------------------------
// Status: the single decision of what the card is showing.
// ---------------------------------------------------------------------------
function status() {   // "live" | "incompat" | "notConnected"
  if (ui.presence.type === "notConnected") return "notConnected";
  return ui.adapter && !ui.adapter.ok ? "incompat" : "live";
}

// ---------------------------------------------------------------------------
// Position interpolation (spec 5.6, only here). rebase() is the one writer of the anchor.
// ---------------------------------------------------------------------------
function rebase(posSec, playing) { ui.anchor = { posSec, at: performance.now(), playing }; }
function currentPos(now) {   // anchor + elapsed while playing; frozen when not playing
  const a = ui.anchor;
  return a.playing ? a.posSec + (now - a.at) / 1000 : a.posSec;
}

// ---------------------------------------------------------------------------
// Rendering (no state of its own; reads `ui`).
// ---------------------------------------------------------------------------
const body = document.body;
const fmt = (sec) => `${Math.floor(sec / 60)}:${String(Math.floor(sec % 60)).padStart(2, "0")}`;

function renderChrome() {   // body classes, cover, like button, duration label
  const st = status();
  body.classList.toggle("fit-cover", ui.presence.fit === "coverOnly");
  body.classList.toggle("st-incompat", st === "incompat");
  body.classList.toggle("st-notconnected", st === "notConnected");
  body.classList.toggle("paused", !ui.anchor.playing);
  body.classList.toggle("no-like", !!ui.track && !ui.track.canLike);
  $("#b-like").classList.toggle("liked", !!ui.track && ui.track.liked);
  const url = ui.track ? ui.track.coverUrl : "";
  const cover = $(".cover");
  if (url) { if (cover.getAttribute("src") !== url) cover.src = url; } else cover.removeAttribute("src");
  tdur.textContent = fmt(ui.track ? ui.track.durationSec : 0);
}

// The one writer of the lyric/next/meta lines (run every frame by tick). Skips when nothing it depends on changed.
let lastTextKey = "";
function renderText() {
  const st = status();
  const open = card.classList.contains("open");
  const t = ui.track;
  const meta = t ? `${t.title} · ${t.artists.join(" / ")}` : "";
  let lyric, next = "";
  if (st === "notConnected") {
    lyric = "未连接"; next = "请用 BetterNCM 启动网易云";
  } else if (st === "incompat") {
    const failed = ui.adapter.failed;
    lyric = "不兼容"; next = failed.length ? `失败项：${failed.join("、")}` : "适配层失效";
  } else if (ui.notice && performance.now() < ui.notice.until) {
    lyric = ui.notice.text;
  } else if (!t) {
    lyric = "等待播放";
  } else if (ui.lyrics.length === 0) {
    lyric = open ? "暂无歌词" : t.title;
  } else {
    const p = pick(ui.lyrics, currentPos(performance.now()));
    lyric = p.current ?? t.title;
    next = p.next ?? "";
  }
  const key = [open, ui.presence.fit, lyric, next, meta].join("|");
  if (key === lastTextKey) return;
  lastTextKey = key;
  const el = $(".lyric");
  el.textContent = lyric; $(".next").textContent = next; $(".meta").textContent = meta;
  // marquee (spec 6): collapsed only, when the line does not fit; measured without the previous animation
  el.classList.remove("scroll");
  const over = el.scrollWidth - el.clientWidth;
  el.classList.toggle("scroll", !open && over > 0);
  if (over > 0) { el.style.setProperty("--over", `${-over}px`); el.style.animationDuration = `${2 + over / 20}s`; }
}

function renderProgress() {   // --p on .bar and time labels, from dragPos or the interpolated position
  const dur = ui.track ? ui.track.durationSec : 0;
  const pos = Math.min(dur, ui.dragPos ?? currentPos(performance.now()));
  $(".bar").style.setProperty("--p", dur ? pos / dur : 0);
  tpos.textContent = fmt(pos);
}

function renderTheme(light) {
  body.classList.toggle("light", light);
}

function tick() {
  renderProgress();
  renderText();
  requestAnimationFrame(tick);
}

// ---------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------
function send(cmd) {
  return invoke("send_cmd", { cmd }).catch((err) => console.error("send_cmd", cmd.op, err));
}

function armLeave() { clearTimeout(ui.timer); ui.timer = setTimeout(() => dispatch(E.LEAVE), LEAVE_DELAY_MS); }

function wireHover() {
  document.addEventListener("contextmenu", (e) => e.preventDefault());
  card.addEventListener("mouseenter", () => { clearTimeout(ui.timer); dispatch(E.ENTER); });
  card.addEventListener("mouseleave", () => { if (ui.dragPos === null) armLeave(); });   // drag holds the card open
  card.addEventListener("transitionend", (e) => {
    if (e.target === card && e.propertyName === COLLAPSE_PROP) dispatch(E.DONE);
  });
}

function wireButtons() {
  for (const b of card.querySelectorAll("[data-op]")) b.addEventListener("click", () => send({ op: b.dataset.op }));
}

function wireBarDrag() {
  const bar = $(".bar");
  const posOf = (e) => {   // pointer x on the bar -> seconds
    const r = bar.getBoundingClientRect();
    return Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)) * (ui.track ? ui.track.durationSec : 0);
  };
  bar.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || !ui.track) return;
    bar.setPointerCapture(e.pointerId);
    ui.dragPos = posOf(e);
    bar.classList.add("drag");
  });
  bar.addEventListener("pointermove", (e) => { if (ui.dragPos !== null) ui.dragPos = posOf(e); });
  bar.addEventListener("pointerup", () => {   // the only place a seek is sent
    if (ui.dragPos === null) return;
    send({ op: "seek", posSec: ui.dragPos });
    rebase(ui.dragPos, ui.anchor.playing);    // paused: stays where it was dropped
  });
  bar.addEventListener("lostpointercapture", () => {   // ends the drag however it ended
    bar.classList.remove("drag");
    if (ui.dragPos === null) return;
    ui.dragPos = null;
    if (!card.matches(":hover")) armLeave();
  });
}

// ---------------------------------------------------------------------------
// Events from Rust. Listeners are registered before get_snapshot (which re-emits presence, theme).
// ---------------------------------------------------------------------------
function clearPlayback() {
  ui.track = null; ui.lyrics = []; ui.notice = null; ui.dragPos = null; rebase(0, false);
}

function onPluginMsg(m) {
  switch (m.type) {
    case "hello":   // the single reset of per-connection data
      ui.adapter = m.adapter; clearPlayback(); break;
    case "track":
      ui.track = m; ui.dragPos = null; rebase(0, m.playing); break;
    case "lyrics":   // the plugin sends the reset itself when the lyric source changes
      ui.lyrics = m.lines; break;
    case "progress":
      rebase(m.posSec, ui.anchor.playing); break;
    case "status":   // the plugin signals pause only this way (and by track.playing)
      rebase(currentPos(performance.now()), m.playing);
      if (ui.track) ui.track.liked = m.liked;
      break;
    case "adapter":   // a command had no effect: a transient notice
      ui.notice = { text: `没有生效：${m.failed.join("、")}`, until: performance.now() + NOTICE_MS };
      break;
  }
  renderChrome();
}

// Playback data belongs to a live link: drop it when the card says "未连接". Hidden (a fullscreen
// game) keeps it; the plugin's messages keep arriving meanwhile.
function onPresence(p) {
  ui.presence = p;
  if (p.type === "notConnected") clearPlayback();
  renderChrome();   // fit or status may have changed
  if (p.type === "hidden") dispatch(E.RESET);
}

async function start() {
  wireHover();
  wireButtons();
  wireBarDrag();
  await Promise.all([
    listen("plugin-msg", (e) => onPluginMsg(e.payload)),
    listen("presence", (e) => onPresence(e.payload)),
    listen("theme", (e) => renderTheme(e.payload.light)),
  ]);
  dispatch(E.RESET);   // on load: set_mode("collapsed"), state machine to collapsed
  const snap = await invoke("get_snapshot");
  // in wire order through the same handler
  if (snap.hello) onPluginMsg({ type: "hello", ...snap.hello });
  if (snap.track) onPluginMsg({ type: "track", ...snap.track });
  if (snap.lyrics) onPluginMsg({ type: "lyrics", ...snap.lyrics });
  if (snap.track && snap.lastProgress) onPluginMsg({ type: "progress", ...snap.lastProgress });
  requestAnimationFrame(tick);
}

start();
