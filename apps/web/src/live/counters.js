// SPDX-License-Identifier: Apache-2.0
/**
 * The live counter strip — `/about`'s four site-wide totals, kept current after paint (ruling D64).
 *
 * ## Why this is a second file rather than a second branch inside the patcher
 *
 * Spec 001 NFR-1 gives the live layer **2 KB gzipped**, on the grounds that a patcher growing
 * toward the runtime it replaced has failed its own premise. That budget is per artefact because
 * it is really a budget per VISITOR: what matters is the bytes a reader downloads to make the page
 * they asked for live, not the total a repository ships.
 *
 * Boards and this strip are disjoint surfaces. `/` and `/tag/{slug}` render boards and never a
 * strip; `/about` renders a strip and never a board. Carrying both in one file therefore charged
 * every reader for a feature their page cannot show — and once the front page gained two boards, a
 * claim widget and a feed, the union came to 2327 B and blew the budget outright.
 *
 * Splitting along the seam the page structure already draws honours NFR-1 instead of amending it:
 * each page now downloads LESS than it did before, not more. The alternative on the table was
 * raising the number, which `tools/build-live.mjs` correctly calls a spec change rather than a
 * nudge.
 *
 * Two small helpers (`formatMoney`, `staleness`) are duplicated from `patcher.js` rather than
 * shared through a third module. That is deliberate: a shared chunk costs module plumbing and a
 * second network round trip on both pages to save a few dozen gzipped bytes in each. Measure
 * before undoing it — `build-live.mjs` prints both sizes on every build.
 *
 * ## The rule this file exists to keep
 *
 * **The stream is the TRIGGER and the API is the SOURCE.** Nothing on the public wire holds a
 * marketplace-wide aggregate — every event is scoped to one seller or one board — so this file
 * never computes a total. A board event means "something changed"; `/v1/stats`, the same endpoint
 * that rendered the strip, says what it changed to. Every figure on the page is one the database
 * produced.
 */
(() => {
  const strip = document.querySelector("[data-live-counters]");
  // No strip is no work. This file is only ever served to a page that has one, but a page that
  // does not must still be inert rather than throwing on load.
  if (!strip || typeof EventSource === "undefined") return;

  // The strip is the whole live surface here, so it declares the topics itself.
  const topics = strip.getAttribute("data-live-topics");
  if (!topics) return;

  // ── Money ──────────────────────────────────────────────────────────────────
  // Minor units in, string out. The integer never becomes a float: `9950` formats as "$99.50" by
  // splitting the digits, not by dividing. A cent lost to binary rounding on a public total is a
  // cent somebody will eventually notice and not be able to explain.
  const formatMoney = (minor) => {
    const negative = minor < 0;
    let digits = String(Math.abs(minor));
    while (digits.length < 3) digits = "0" + digits;
    const whole = digits.slice(0, -2);
    const cents = digits.slice(-2);
    const grouped = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
    return (negative ? "-$" : "$") + grouped + "." + cents;
  };

  // ── Staleness ──────────────────────────────────────────────────────────────
  // The strip is stale when the aggregate behind it could not be read — which happens over a
  // perfectly healthy stream, and is why this is a property of the surface rather than of the tab.
  const staleness = (element) => {
    let note = null;
    return {
      is: () => element.hasAttribute("data-stale-since"),
      live: () => {
        element.removeAttribute("data-stale-since");
        // The note goes with the flag. Leaving "Live updates paused" standing over numbers that
        // are once again live is the same lie as a frozen counter, pointed the other way.
        if (note) {
          note.parentNode.removeChild(note);
          note = null;
        }
      },
      stale: () => {
        if (element.hasAttribute("data-stale-since")) return;
        // The time recorded is when the values were last known good — not "now", which would keep
        // looking fresh as the page ages.
        const at = new Date();
        element.setAttribute("data-stale-since", at.toISOString());

        // Say it. An earlier version signalled staleness by dimming, which lowered contrast
        // exactly when the stream was down — an accessibility regression dressed as a visual cue.
        note = document.createElement("p");
        note.className = "stale-note";
        note.setAttribute("role", "status");
        note.textContent =
          // UTC, 24-hour, like every other stamp on the site (D36). The stale note printed the
          // reader's local 12-hour clock ("as of 09:26 PM") on a page whose kicker, boards and
          // slot windows are all UTC — two clocks in one viewport, and the one that moved was
          // the one saying how old the numbers are.
          "Live updates paused, showing values as of " + at.toISOString().slice(11, 16) + " UTC";
        element.parentNode.insertBefore(note, element);
      },
    };
  };

  const stripStale = staleness(strip);

  // ── Refresh ────────────────────────────────────────────────────────────────
  //
  // The throttle is not a nicety. D64's cost model is per VIEWER, so without a floor one busy
  // minute on the boards turns every open `/about` tab into four aggregate queries a second. The
  // first event refreshes immediately — somebody watching a claim land should see it — and the
  // rest collapse into a single trailing refresh per window. It is the same bargain the server's
  // 250 ms flush strikes, one hop further out.
  const REFRESH_MS = 2000;
  let refreshTimer = 0;
  let lastRefresh = 0;
  // Set by `sys.stale` (the server cannot vouch for this connection); cleared by the next connection
  // or by `sys.resync`, which is the server saying it can vouch again.
  // A `/v1/stats` read that resolves after it — the re-read a reconnect schedules — writes its
  // figures but does not call the strip live: the numbers may be current, the stream is not.
  let held = false;

  /**
   * One figure, written the way the server wrote it.
   *
   * This is the client half of `src/counter-strip.ts`, and the tests pin the two equal for a table
   * of values — a counter that changes shape the first time it updates is a defect nobody sees at
   * render time. Seconds are divided here because hours are a display unit; **money is not**, and
   * goes through `formatMoney`, which never leaves the integers.
   */
  const writeCounter = (format, value) => {
    if (format === "money") return formatMoney(value);
    if (format === "hours") {
      return (value / 3600).toLocaleString("en-US", {
        minimumFractionDigits: 1,
        maximumFractionDigits: 1,
      });
    }
    return value.toLocaleString("en-US");
  };

  /**
   * Writes one `/v1/stats` payload into the counters that already exist.
   *
   * The value is written into `data-raw` as well as the text, exactly like a board row's
   * `data-amount`: one integer that machines read, one string that people read, and no need to
   * parse a formatted number back out of a text node.
   */
  const writeCounters = (data) => {
    // `formatMoney` writes dollars — it splits digit strings and carries no currency table, which
    // is most of why this file is small. A payload in any other currency is one it cannot render,
    // so the strip keeps the server's figures and says they are as of a moment ago. Guessing a
    // symbol would be the one thing worse than an old number: a wrong one.
    if (data.currency !== "USD" || strip.getAttribute("data-currency") !== "USD") {
      stripStale.stale();
      return;
    }
    const cells = strip.querySelectorAll("[data-counter]");
    for (let i = 0; i < cells.length; i++) {
      const cell = cells[i];
      const value = data[cell.getAttribute("data-counter")];
      // A key the payload does not carry leaves its counter alone. A field renamed on the wire
      // must show up as a number that stops moving, never as "undefined" rendered at a reader.
      if (typeof value !== "number") continue;
      cell.setAttribute("data-raw", String(value));
      cell.textContent = writeCounter(cell.getAttribute("data-format"), value);
    }
    if (!held) stripStale.live();
  };

  const refresh = () => {
    fetch("/v1/stats", { headers: { accept: "application/json" } })
      .then((response) => (response.ok ? response.json() : null))
      .then((data) => {
        // A refusal is not a reason to keep showing figures as though they were current: the
        // stream may be perfectly healthy while the aggregate the strip needs is unavailable.
        if (data) writeCounters(data);
        else stripStale.stale();
      })
      .catch(() => stripStale.stale());
  };

  const scheduleRefresh = () => {
    if (refreshTimer) return;
    refreshTimer = setTimeout(
      () => {
        refreshTimer = 0;
        lastRefresh = Date.now();
        refresh();
      },
      // `lastRefresh` starts at 0, so the first event waits zero and lands immediately.
      Math.max(0, REFRESH_MS - (Date.now() - lastRefresh)),
    );
  };

  // ── Connection ─────────────────────────────────────────────────────────────
  const source = new EventSource("/rt/sse?topics=" + encodeURIComponent(topics));

  source.addEventListener("open", () => {
    // A RECONNECT means the page missed whatever happened while the stream was down, and the strip
    // cannot patch its way across a gap it never saw — so it re-reads the totals. The first
    // connect is not a reconnect: those figures are the ones the server rendered a moment ago, and
    // refreshing them would be a second aggregate query on every single page view. The staleness
    // flag is what tells the two apart, which is why it is read before it is cleared.
    if (stripStale.is()) scheduleRefresh();
    held = false;
    stripStale.live();
  });

  source.addEventListener("rank.claimed", () => {
    // The payload is deliberately not read. A board event is a TRIGGER here and nothing more; the
    // figures come from `/v1/stats` or they do not change.
    scheduleRefresh();
    stripStale.live();
  });

  // The server says this stream fell behind — a gap, a lag, or a reconnect it cannot replay — and
  // that it can vouch for it again. The page cannot be patched back into truth from frames, but
  // the strip never was: every figure it shows is a key of `/v1/stats`, written whole by
  // `writeCounters`. So a re-read is a complete refresh of everything here, and no resync needs a
  // reload — which, on a page with nothing else live, every reconnect (the ingress's idle timeout,
  // a pod roll) would otherwise cost. Labelled until the read lands; at once rather than throttled, since
  // the server already spreads resyncs and sends one per stream.
  source.addEventListener("sys.resync", () => {
    held = false;
    stripStale.stale();
    clearTimeout(refreshTimer);
    refreshTimer = 0;
    lastRefresh = Date.now();
    refresh();
  });

  source.addEventListener("error", () => stripStale.stale());
  // The server cannot vouch for this stream yet: labelled, not reloaded; `sys.resync` follows.
  source.addEventListener("sys.stale", () => {
    held = true;
    stripStale.stale();
  });

  // Exposed for tests, which drive real DOM through the real code path rather than asserting on
  // internals. Nothing in the app reads this.
  window.__everNowCounters = {
    formatMoney: formatMoney,
    writeCounter: writeCounter,
    refresh: refresh,
    isStale: () => stripStale.is(),
  };
})();
