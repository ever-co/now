// SPDX-License-Identifier: Apache-2.0
/**
 * Keeps `/hire` and a provider's page live (spec 050 FR-007, spec 046 FR-012, D64): when a seller on
 * the page changes a price, pauses or starts selling, its row says so.
 *
 * The stream is the trigger and the server is the source. An event names the seller that changed;
 * the row's new markup is read from `/api/hire-rows`, written by the renderer that wrote the page,
 * so this file holds no copy of how a price reads. Only that part of the row is written: a row never
 * moves, appears or leaves under a reader, and the order is the one the page came with.
 */
(() => {
  const root = document.querySelector("[data-hire], [data-provider-live]");
  const topics = root?.getAttribute("data-live-topics");
  if (!topics || typeof EventSource === "undefined") return;

  const rows = new Map();
  for (const row of root.querySelectorAll("[data-seller]")) {
    rows.set(row.getAttribute("data-seller"), row);
  }

  // ── What the page says about itself ────────────────────────────────────────
  let note = null;
  const markLive = () => {
    if (!note) return;
    note.remove();
    note = null;
  };
  const markStale = () => {
    if (note) return;
    note = document.createElement("p");
    note.className = "stale-note";
    note.setAttribute("role", "status");
    // UTC, 24-hour, like every other stamp on the site (D36).
    note.textContent = `Live updates paused, showing values as of ${new Date().toISOString().slice(11, 16)} UTC`;
    root.prepend(note);
  };

  // ── Reading a row again ────────────────────────────────────────────────────
  const write = (row, html) => {
    const cell = row.querySelector(".provider-seller-buy");
    if (!cell || typeof html !== "string") return;
    const held = cell.contains(document.activeElement);
    cell.innerHTML = html;
    // The keyboard stays on the row: on its button, or on the seller's name when there is none.
    if (held) (cell.querySelector("a") ?? row.querySelector("a"))?.focus();
  };

  // Every reader of the page hears the same event at the same moment, so each waits its own short
  // while, and a burst of changes is one read. One read at a time: of two, the older answer could
  // arrive last. A failed read is asked again, not forgotten.
  const RETRY_MS = 15_000;
  // The most sellers `/api/hire-rows` answers for at once. A longer list is read in turns.
  const MAX_ROWS = 32;
  const waiting = new Set();
  let timer = 0;
  let isReading = false;
  let isBroken = false;
  const schedule = (delay = 200 + Math.random() * 1000) => {
    if (waiting.size && !timer && !isReading) timer = setTimeout(read, delay);
  };
  const reread = (handles) => {
    for (const handle of handles) if (rows.has(handle)) waiting.add(handle);
    schedule();
  };
  const read = () => {
    timer = 0;
    isReading = true;
    const handles = [...waiting].slice(0, MAX_ROWS);
    for (const handle of handles) waiting.delete(handle);
    fetch(`/api/hire-rows?handles=${handles.join(",")}`)
      .then((response) => (response.ok ? response.json() : Promise.reject(response.status)))
      .then((cells) => {
        isReading = false;
        for (const handle of handles) write(rows.get(handle), cells[handle]);
        if (!isBroken && !waiting.size) markLive();
        schedule();
      })
      .catch(() => {
        isReading = false;
        markStale();
        for (const handle of handles) waiting.add(handle);
        schedule(RETRY_MS);
      });
  };

  // ── Connection ─────────────────────────────────────────────────────────────
  const source = new EventSource(`/rt/sse?topics=${encodeURIComponent(topics)}`);
  source.addEventListener("listing.updated", (message) => {
    try {
      reread([JSON.parse(message.data).seller]);
    } catch {
      /* A malformed frame is dropped, never rendered. */
    }
  });
  // The stream came back, or can be vouched for again: whatever happened in between was missed, so
  // every row is read, and the note stays until they are. A first connection has nothing to catch up.
  const recovered = () => {
    isBroken = false;
    if (note) reread(rows.keys());
  };
  const broke = () => {
    isBroken = true;
    markStale();
    // Every row is read once the stream is back, so nothing is read before.
    clearTimeout(timer);
    timer = 0;
  };
  source.addEventListener("open", recovered);
  source.addEventListener("sys.resync", () => {
    markStale();
    recovered();
  });
  source.addEventListener("error", broke);
  source.addEventListener("sys.stale", broke);
})();
