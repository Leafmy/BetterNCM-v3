// WebSocket client: connect, reconnect with backoff, JSON framing.
// Does not know NetEase internals or message semantics. Publishes window.__ohmyTaskbar.link.
(function () {
  "use strict";

  const BACKOFF_START_MS = 1000;
  const BACKOFF_MAX_MS = 10000;

  /**
   * Connect and keep reconnecting (1s doubling to 10s, reset on open) until close().
   * send() drops silently while not open and after close(). close() cancels the pending
   * reconnect timer and closes the socket.
   * @param {string} url
   * @param {{onOpen: () => void, onCmd: (c: object) => void}} handlers
   * @returns {{send: (m: object) => void, close: () => void}}
   */
  function connect(url, handlers) {
    let ws = null;
    let timer = null;
    let delay = BACKOFF_START_MS;

    function open() {
      const sock = new WebSocket(url);
      ws = sock;
      sock.onopen = () => {
        if (ws !== sock) return;
        delay = BACKOFF_START_MS;
        handlers.onOpen();
      };
      sock.onmessage = (e) => {
        const m = JSON.parse(e.data); // the widget only sends JSON
        if (m.type === "cmd") handlers.onCmd(m);
      };
      sock.onclose = () => {
        if (ws !== sock) return;
        ws = null;
        timer = setTimeout(open, delay);
        delay = Math.min(delay * 2, BACKOFF_MAX_MS);
      };
    }

    open();
    return {
      send(m) {
        if (ws && ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(m));
      },
      close() {
        clearTimeout(timer);
        const sock = ws;
        ws = null;
        if (sock) sock.close();
      },
    };
  }

  const ns = (window.__ohmyTaskbar = window.__ohmyTaskbar || {});
  ns.link = { connect };
})();
