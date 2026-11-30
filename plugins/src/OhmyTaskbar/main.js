// Wiring only: ncm events -> link messages, link cmds -> ncm.exec, progress throttle (~4Hz).
// Depends on ncm and link through window.__ohmyTaskbar; touches no store/channel/WebSocket directly.
(function () {
  "use strict";

  const ns = window.__ohmyTaskbar;
  const { ncm, link } = ns; // captured now: an old instance keeps its own modules after a reload

  const WS_URL = "ws://127.0.0.1:27631";
  const PROTO = 1;
  const PROGRESS_INTERVAL_MS = 230; // the progress throttle lives here (timestamp-based, no timer)
  const INIT_RETRY_MS = 500;
  const INIT_GIVE_UP_MS = 10000;    // host may inject before #root mounts

  /**
   * The single composer of track/lyrics/status messages, from ncm.snapshot().
   * @param {"track"|"lyrics"|"status"} kind
   * @returns {object|null}  null for "track" when there is no track yet
   */
  function message(kind) {
    const s = ncm.snapshot();
    if (kind === "track") return s.track && { type: "track", ...s.track, liked: s.liked, playing: s.playing };
    if (kind === "lyrics") return { type: "lyrics", lines: s.lyrics };
    return { type: "status", playing: s.playing, liked: s.liked };
  }

  /**
   * Build one instance. Registered on ns first; every undo is pushed onto `undos` as soon as
   * it exists, so a throw midway still leaves dispose able to undo what was done.
   */
  function start() {
    const undos = [];
    ns.instance = {
      dispose() {
        for (const undo of undos.splice(0).reverse()) {
          try { undo(); } catch (e) { console.error("[OhmyTaskbar] undo failed", e); }
        }
      },
    };

    let status = ncm.init();

    function wire() {
      // the one sender of snapshot-derived messages: onOpen's full state and every onChange
      const push = (kind) => {
        const m = message(kind);
        if (m) conn.send(m);
      };
      const conn = link.connect(WS_URL, {
        onOpen() {
          conn.send({ type: "hello", proto: PROTO, adapter: status });
          if (!status.ok) return;
          push("track");
          push("lyrics");
        },
        // not ok: drop incoming commands
        onCmd(c) {
          if (status.ok) ncm.exec(c, (a) => conn.send({ type: "adapter", ...a }));
        },
      });
      undos.push(() => conn.close());
      if (!status.ok) return; // connect + hello only: no intercept/onChange/onProgress

      undos.push(ncm.interceptMiniMode());
      undos.push(ncm.onChange(push));
      let last = 0;
      undos.push(ncm.onProgress((pos) => {
        const now = performance.now();
        if (now - last < PROGRESS_INTERVAL_MS) return;
        last = now;
        conn.send({ type: "progress", posSec: pos });
      }));
    }

    if (status.ok) return wire();
    let waited = 0;
    const retry = setInterval(() => {
      status = ncm.init();
      waited += INIT_RETRY_MS;
      if (status.ok || waited >= INIT_GIVE_UP_MS) {
        clearInterval(retry);
        wire();
      }
    }, INIT_RETRY_MS);
    undos.push(() => clearInterval(retry));
  }

  // Idempotent init (Review Focus 3): a new instance disposes the old one first.
  if (ns.instance) ns.instance.dispose();
  start();
})();
