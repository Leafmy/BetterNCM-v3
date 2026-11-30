// NetEase adapter. The ONLY file that knows NetEase-internal names (spec 5.2).
// Does not know the protocol or WebSocket. Publishes window.__ohmyTaskbar.ncm.
(function () {
  "use strict";

  // ---- §5.2 names: everything the adapter depends on lives here ----
  const NAMES = {
    // finding the store: BFS over the React fiber tree under #root
    rootSelector: "#root",
    fiberRoot: "_reactRootContainer",            // root[fiberRoot]._internalRoot.current
    fiberRootInner: "_internalRoot",
    fiberCurrent: "current",
    storeProp: "store",                          // fiber.memoizedProps.store.getState
    fiberSearchLimit: 5000,
    // state.playing
    playing: "playing",
    playingStatePlaying: 2,                      // playingState === 2 means playing
    fPlayingState: "playingState",
    fTrackId: "resourceTrackId",
    fTitle: "resourceName",
    fArtists: "resourceArtists",
    fArtistName: "name",                         // resourceArtists[].name
    fCover: "resourceCoverUrl",
    fDuration: "resourceDuration",               // seconds
    fResourceType: "resourceType",
    likeableResourceType: "track",               // only this type has a likeTracksMap entry (podcast "voice" does not)
    fCurPlaying: "curPlaying",
    fCurTrack: "track",                          // curPlaying.track is the `resource` setLike expects (confirmed live)
    // state["async:lyric"]
    lyric: "async:lyric",
    // NetEase fills this state only while a lyric view is showing (desktop lyric, vinyl page, mini mode,
    // pet) unless the fetch is forced; we never show any of those, so we force it (confirmed live).
    actFetchLyric: "async:lyric/fetchLyric",
    fetchLyricPayload: { force: true },
    fLyricLines: "lyricLines",
    fLyricTime: "time",                          // seconds
    fLyricText: "lyric",
    fLyricTrackId: "resourceTrackId",
    // state["async:hostResource"]
    hostResource: "async:hostResource",
    fLikeMap: "likeTracksMap",                   // [trackId] -> boolean
    // progress
    nativeCmder: "legacyNativeCmder",            // window.legacyNativeCmder
    fRegister: "appendRegisterCall",
    fUnregister: "removeRegisterCall",
    progressEvent: "PlayProgress",
    progressChannel: "audioplayer",              // cb(playId, sec, bufferedRatio) ~every 30ms
    // actions
    actMiniPlayer: "playing/onMiniPlayerAction", // payload {actionType, from}
    miniActionPlay: "play",
    miniActionPause: "pause",
    miniActionPrev: "prev",
    miniActionNext: "next",
    miniFrom: "miniPlayer",
    actSeek: "playing/setPlayingPosition",       // payload {duration: sec}
    actSetLike: "async:hostResource/setLike",    // payload {isLike, resourceType, resource, from}
    setLikeFrom: "sysTray",                      // `from` the system tray menu's like passes (enum value confirmed in app chunk)
    actShowMain: "app/activeWindow",
    // native bridge: window.channel.call(method, callback, args). The title-bar button, the tray menu and the
    // mini_max hotkey all end in this call for the mini player, whichever dispatch they came through (confirmed live).
    bridge: "channel",
    fBridgeCall: "call",
    bridgeArgsIndex: 2,
    bridgeShowMethod: "winhelper.setNativeWindowShow",
    bridgeMiniWindow: "mini_player",             // args = [window, show, ...]
    actUpdate: "app/onUpdate",                   // the saga puts isMiniMode:true right after the swallowed call
    notMiniPayload: { isMiniMode: false },
  };
  const VERIFY_MS = 2000;      // §5.2 command-effect verification window
  const SEEK_TOLERANCE_SEC = 2;

  /** @typedef {{title:string,artists:string[],coverUrl:string,durationSec:number,canLike:boolean}} TrackData  canLike is decided once, in read() */
  /** @typedef {{t:number,text:string}} LyricLine */
  /** @typedef {{op:"toggle"|"prev"|"next"|"like"|"showMain"}|{op:"seek",posSec:number}} Cmd */
  /** @typedef {{ok:boolean,failed:string[]}} AdapterStatus */

  let store = null;

  function findStore() {
    const root = document.querySelector(NAMES.rootSelector);
    const container = root && root[NAMES.fiberRoot];
    const start = container && container[NAMES.fiberRootInner] && container[NAMES.fiberRootInner][NAMES.fiberCurrent];
    const queue = [start];
    for (let n = 0; queue.length && n < NAMES.fiberSearchLimit; n++) {
      const fiber = queue.shift();
      if (!fiber) continue;
      const s = fiber.memoizedProps && fiber.memoizedProps[NAMES.storeProp];
      if (s && typeof s.getState === "function") return s;
      queue.push(fiber.child, fiber.sibling);
    }
    return null;
  }

  /**
   * Find the store and run the self-check over every name above (also reported as hello.adapter).
   * May be called again until it reports ok (the host can inject before #root mounts);
   * a failed call leaves nothing installed.
   * @returns {AdapterStatus}
   */
  function init() {
    const failed = [];
    const found = findStore();
    if (!found) return { ok: false, failed: ["store"] };
    store = found;
    if (typeof store.dispatch !== "function") failed.push("store.dispatch");
    const st = store.getState();
    const p = st[NAMES.playing];
    if (!p) failed.push("state." + NAMES.playing);
    else {
      for (const f of [NAMES.fPlayingState, NAMES.fTrackId, NAMES.fTitle, NAMES.fArtists, NAMES.fCover,
                       NAMES.fDuration, NAMES.fResourceType, NAMES.fCurPlaying]) {
        if (!(f in p)) failed.push(NAMES.playing + "." + f);
      }
    }
    const ly = st[NAMES.lyric];
    if (!ly) failed.push("state." + NAMES.lyric);
    else for (const f of [NAMES.fLyricLines, NAMES.fLyricTrackId]) {
      if (!(f in ly)) failed.push(NAMES.lyric + "." + f);
    }
    const hr = st[NAMES.hostResource];
    if (!hr || !hr[NAMES.fLikeMap]) failed.push(NAMES.hostResource + "." + NAMES.fLikeMap);
    const cmder = window[NAMES.nativeCmder];
    for (const f of [NAMES.fRegister, NAMES.fUnregister]) {
      if (!cmder || typeof cmder[f] !== "function") failed.push(NAMES.nativeCmder + "." + f);
    }
    const bridge = window[NAMES.bridge];
    const call = bridge && Object.getOwnPropertyDescriptor(bridge, NAMES.fBridgeCall);
    if (!call || !call.configurable || typeof bridge[NAMES.fBridgeCall] !== "function") {
      failed.push(NAMES.bridge + "." + NAMES.fBridgeCall);
    }
    return { ok: failed.length === 0, failed };
  }

  /**
   * The one reader of the store. `src` is the lyric line array when state["async:lyric"] belongs to the
   * current track, else null (its identity changes whenever the client rewrites the lines, offset included).
   * canLike (resourceType likeable) is decided here.
   */
  function read() {
    const st = store.getState();
    const p = st[NAMES.playing];
    const playing = p[NAMES.fPlayingState] === NAMES.playingStatePlaying;
    const id = p[NAMES.fTrackId];
    if (!id) return { track: null, src: null, playing, liked: false };
    const canLike = p[NAMES.fResourceType] === NAMES.likeableResourceType;
    const ly = st[NAMES.lyric];
    return {
      track: {
        title: p[NAMES.fTitle],
        artists: (p[NAMES.fArtists] || []).map((a) => a[NAMES.fArtistName]),
        coverUrl: p[NAMES.fCover],
        durationSec: p[NAMES.fDuration],
        canLike,
      },
      src: ly && String(ly[NAMES.fLyricTrackId]) === String(id) ? ly[NAMES.fLyricLines] : null,
      playing,
      liked: canLike && !!st[NAMES.hostResource][NAMES.fLikeMap][id],
    };
  }

  /**
   * Current state read live from the store; nothing cached.
   * lyrics are the lines only when state["async:lyric"] belongs to the current track, otherwise [];
   * the client already folds the user's offset into the times, and lines without a finite time are dropped.
   * @returns {{track: TrackData|null, lyrics: LyricLine[], playing: boolean, liked: boolean}}
   */
  function snapshot() {
    const { track, src, playing, liked } = read();
    const lyrics = src
      ? src.filter((l) => Number.isFinite(l[NAMES.fLyricTime])).map((l) => ({ t: l[NAMES.fLyricTime], text: l[NAMES.fLyricText] }))
      : [];
    return { track, lyrics, playing, liked };
  }

  /**
   * Subscribe to store changes (diffing track/lyrics/status). Returns the unsubscribe.
   * A change of the lyric source (including its reset to null when the track changes) is reported as
   * "lyrics" before "track", so consumers never reset lyrics themselves.
   * @param {(kind: "track"|"lyrics"|"status") => void} cb
   * @returns {() => void}
   */
  function onChange(cb) {
    const keys = () => {
      const r = read();
      return { track: JSON.stringify(r.track), src: r.src, status: r.playing + "|" + r.liked, hasTrack: !!r.track };
    };
    // NetEase only fetches lyrics while a lyric view is up; ask for them ourselves.
    const fetchLyric = () =>
      setTimeout(() => store.dispatch({ type: NAMES.actFetchLyric, payload: NAMES.fetchLyricPayload }), 0);
    let prev = keys();
    if (prev.hasTrack && !prev.src) fetchLyric();
    return store.subscribe(() => {
      const cur = keys();
      const was = prev;
      prev = cur;
      // no lyrics for the current track: new track, or the source was overwritten (a late response of an older song)
      if (cur.hasTrack && !cur.src && (cur.track !== was.track || was.src)) fetchLyric();
      if (cur.src !== was.src) cb("lyrics");
      if (cur.track !== was.track) cb("track");
      if (cur.status !== was.status) cb("status");
    });
  }

  /**
   * Subscribe to the native progress callback. Returns the unsubscribe (removeRegisterCall).
   * @param {(posSec: number) => void} cb
   * @returns {() => void}
   */
  function onProgress(cb) {
    const cmder = window[NAMES.nativeCmder];
    const fn = (playId, sec) => cb(sec);
    cmder[NAMES.fRegister](NAMES.progressEvent, NAMES.progressChannel, fn);
    return () => cmder[NAMES.fUnregister](NAMES.progressEvent, NAMES.progressChannel, fn);
  }

  /**
   * Watch `listen` events until `changed(...args)` is true or VERIFY_MS passes; on timeout report the
   * command as ineffective. Call it BEFORE dispatching, so a synchronous effect is not missed.
   * @returns {() => void} cancel
   */
  function verify(op, listen, changed, onDegraded) {
    let off = () => {};
    let timer = 0;
    const cancel = () => { off(); clearTimeout(timer); };
    off = listen((...args) => {
      try { if (changed(...args)) cancel(); } catch (e) { console.error("[OhmyTaskbar] verify failed", e); }
    });
    timer = setTimeout(() => {
      cancel();
      console.error("[OhmyTaskbar] command had no effect:", op);
      onDegraded({ ok: false, failed: [op] });
    }, VERIFY_MS);
    return cancel;
  }

  /**
   * Dispatch the command, verifying the effect on the first store change that shows it (seek: the next
   * onProgress position near the target). Verification ends itself within VERIFY_MS; no cleanup needed by
   * the caller. like is ignored when snapshot().track.canLike is false; showMain is not verified.
   * @param {Cmd} cmd
   * @param {(status: AdapterStatus) => void} onDegraded  called with ok:false when the command threw or had no effect
   * @returns {void}
   */
  function exec(cmd, onDegraded) {
    const before = snapshot();
    const act = (type, payload) => store.dispatch({ type, payload });
    const mini = (actionType) => act(NAMES.actMiniPlayer, { actionType, from: NAMES.miniFrom });
    const onStore = (op, changed) => verify(op, (f) => store.subscribe(f), changed, onDegraded);
    let cancel = () => {};
    try {
      switch (cmd.op) {
        case "toggle":
          cancel = onStore(cmd.op, () => snapshot().playing !== before.playing);
          return mini(before.playing ? NAMES.miniActionPause : NAMES.miniActionPlay);
        case "prev":
        case "next": {
          // a new state.playing object is what a track switch (or any other playback change) produces
          const ref = store.getState()[NAMES.playing];
          cancel = onStore(cmd.op, () => store.getState()[NAMES.playing] !== ref);
          return mini(cmd.op === "prev" ? NAMES.miniActionPrev : NAMES.miniActionNext);
        }
        case "like": {
          if (!before.track || !before.track.canLike) return;
          const p = store.getState()[NAMES.playing];
          cancel = onStore(cmd.op, () => snapshot().liked !== before.liked);
          return act(NAMES.actSetLike, {
            isLike: !before.liked,
            resourceType: p[NAMES.fResourceType],
            resource: p[NAMES.fCurPlaying][NAMES.fCurTrack],
            from: NAMES.setLikeFrom,
          });
        }
        case "seek":
          // A paused player emits no progress callbacks, so there is nothing to verify against.
          if (before.playing) {
            cancel = verify(cmd.op, onProgress, (pos) => Math.abs(pos - cmd.posSec) <= SEEK_TOLERANCE_SEC, onDegraded);
          }
          return act(NAMES.actSeek, { duration: cmd.posSec });
        case "showMain":
          return act(NAMES.actShowMain, {});
      }
    } catch (e) {
      cancel();
      console.error("[OhmyTaskbar] exec failed", cmd.op, e);
      onDegraded({ ok: false, failed: [cmd.op] });
    }
  }

  /**
   * Swallow the native call that opens the mini player (window.channel.call of setNativeWindowShow with
   * "mini_player" shown); every other call passes through. The saga that made the call goes on to mark
   * isMiniMode true, so that flag is reset on the next turn (app/activeWindow keys off it).
   *
   * `call` is an accessor because other plugins capture the older `call` and restore it later, and
   * BetterNCM re-wraps it every second: each assignment gets one of our layers (unless it is one already).
   * The undo makes the layers pass-through and puts back what lies under the top one.
   * @returns {() => void}
   */
  function interceptMiniMode() {
    const bridge = window[NAMES.bridge];
    let active = true;
    const own = new WeakSet();
    const layer = (below) => {
      const f = function (method, ...rest) {
        const args = rest[NAMES.bridgeArgsIndex - 1];
        if (active && method === NAMES.bridgeShowMethod && Array.isArray(args)
            && args[0] === NAMES.bridgeMiniWindow && args[1] === true) {
          setTimeout(() => store.dispatch({ type: NAMES.actUpdate, payload: NAMES.notMiniPayload }), 0);
          return undefined;
        }
        return below.call(this, method, ...rest);
      };
      own.add(f);
      return f;
    };
    let under = bridge[NAMES.fBridgeCall];
    let top = layer(under);
    Object.defineProperty(bridge, NAMES.fBridgeCall, {
      configurable: true,
      enumerable: true,
      get: () => top,
      set(f) {
        under = f;
        top = own.has(f) ? f : layer(f);
      },
    });
    return () => {
      active = false;
      Object.defineProperty(bridge, NAMES.fBridgeCall, { configurable: true, enumerable: true, writable: true, value: under });
    };
  }

  const ns = (window.__ohmyTaskbar = window.__ohmyTaskbar || {});
  ns.ncm = { init, snapshot, onChange, onProgress, exec, interceptMiniMode };
})();
