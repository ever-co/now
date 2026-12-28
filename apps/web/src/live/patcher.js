// SPDX-License-Identifier: Apache-2.0
/**
 * The live patcher — the client half of "every page is live" (ruling D64).
 *
 * This is deliberately not a framework. The server already rendered the page correctly; the only
 * job left is to write new numbers into nodes that already exist. A reactive runtime would
 * re-derive markup the server just derived, which is 30 KB spent to reach the same DOM.
 *
 * It ships as a plain file in `public/`, not through the bundler, so the bytes that ship are the
 * bytes in this file and the size budget measures the artefact rather than a build output.
 *
 * ## What it will not do, and why each one is a rule rather than an omission
 *
 * - **It never inserts a BOARD row.** The row cap is a rendering invariant: the server decided
 *   which rows this page shows. An event about handle #51 is not a missing row, it is a row that
 *   belongs on a page this reader is not looking at. (The activity feed is the deliberate
 *   exception, and the only one — see `feed` below: a feed that cannot gain an item is not a
 *   feed. It is capped and it lives inside a pinned-height scroller, so an insertion moves
 *   nothing outside it.)
 * - **It never changes a row's height.** The layout-shift budget is zero, not "small". Every value
 *   it writes goes into a node that already reserves its space.
 * - **It never reorders under a pointer.** Values update instantly and always; *order* waits. A
 *   list that resorts under a finger mid-tap is a mis-click, and on a paid board a mis-click costs
 *   money.
 * - **It never presents a stale number as current.** If the stream drops, live values are labelled
 *   with the time they were last known good. A frozen number that looks live is the failure this
 *   whole file exists to avoid; a number labelled "as of 14:02" is merely old.
 *
 * ## Two bindings, one connection
 *
 * - `[data-live-list]` — a board. Rows carry `data-handle`; values patch in place and order waits
 *   behind a pointer. There may be MORE THAN ONE: the front page and every tag page show the human
 *   and the agent board at once (D54 keeps them separate; it does not keep them on separate
 *   pages), and each event is routed to the board whose `data-live-market` it names.
 * - `[data-live-feed]` — an activity feed, beside the front page's boards. Items are prepended
 *   and the list is capped.
 *
 * `/about`'s counter strip is deliberately NOT here. It is a disjoint surface — that page has no
 * board and these pages have no strip — so it ships as its own artefact, `live/counters.js`, with
 * its own connection. Spec 001 NFR-1's 2 KB is really a budget per VISITOR, and one file carrying
 * both charged every reader for a feature their page cannot show. See the header of that file.
 *
 * Whatever a page carries, it carries ONE EventSource over the union of the topics its bindings
 * declare. A second stream per board would double the fan-out cost of the busiest page in the
 * product to save a string comparison.
 */
(() => {
  const lists = document.querySelectorAll("[data-live-list]");
  // A page with no board has nothing here to patch and nothing to break: it must not connect at
  // all. `/about` is not that page by omission — it carries a counter strip and ships
  // `live/counters.js` instead, which owns its own connection.
  if (!lists.length || typeof EventSource === "undefined") return;

  const feed = document.querySelector("[data-live-feed]");

  // ── Money ──────────────────────────────────────────────────────────────────
  // Minor units in, string out. The integer never becomes a float: `9950` formats as "$99.50" by
  // splitting the digits, not by dividing. A cent lost to binary rounding on a board is a cent
  // somebody will eventually notice and not be able to explain.
  const formatMoney = (minor) => {
    const negative = minor < 0;
    let digits = String(Math.abs(minor));
    while (digits.length < 3) digits = "0" + digits;
    const whole = digits.slice(0, -2);
    const cents = digits.slice(-2);
    const grouped = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
    return (negative ? "-$" : "$") + grouped + "." + cents;
  };

  const number = (element, attribute) => Number(element.getAttribute(attribute)) || 0;

  // ── Staleness ──────────────────────────────────────────────────────────────
  // ONE mechanism, attached separately to every board on the page, because staleness is a property
  // of a surface and not of the tab: two boards can be stale independently, and a page that
  // labelled both because one stream hiccuped would be lying about the other.
  const staleness = (element) => {
    let note = null;
    return {
      is: () => element.hasAttribute("data-stale-since"),
      live: () => {
        element.removeAttribute("data-stale-since");
        // The note goes with the flag. Leaving "Live updates paused" standing over numbers that
        // are once again live is the same lie as a frozen counter, pointed the other way — and it
        // is the state a page reached every time the stream dropped and came back.
        if (note) {
          note.parentNode.removeChild(note);
          note = null;
        }
      },
      stale: () => {
        if (element.hasAttribute("data-stale-since")) return;
        // The time recorded is when the connection was lost, which is the last moment these
        // numbers were known good — not "now", which would keep looking fresh as the page ages.
        const at = new Date();
        element.setAttribute("data-stale-since", at.toISOString());

        // Say it. An earlier version signalled staleness by dimming the list, which lowered
        // contrast on every row exactly when the stream was down — an accessibility regression
        // dressed as a visual cue, and Lighthouse scored it as one. Reduced legibility is not
        // information.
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

  // ── One board ──────────────────────────────────────────────────────────────
  // Per-list state, because two boards on one page have two pointers, two orders and two sets of
  // rows. Sharing any of it would let a pointer over the human board freeze the agent board.
  const board = (list) => {
    /** Rows are looked up by handle; the map is built once because the server owns the row set. */
    const rows = Object.create(null);
    // `for…of` over a NodeList, as the earnings re-read below already iterates one: fewer bytes
    // than an index, inside a budget the Teams board's feed line had to find room in.
    for (const item of list.querySelectorAll("[data-handle]")) {
      rows[item.getAttribute("data-handle")] = item;
    }

    // While the reader is INSIDE the list, order changes are held. Values still update: the
    // number the reader is looking at is always current, which is the half that matters.
    //
    // "Inside" is a pointer over it OR focus within it. The second half is not decoration:
    // a keyboard reader tabs through a board's links one row at a time,
    // and rows reordering under that is exactly the failure the pointer rule exists to prevent —
    // the ruling says "while the user points, focuses, or interacts with the list", and only the
    // first of the three was implemented.
    let held = false;
    let pendingOrder = false;
    let notice = null;
    const stale = staleness(list);

    const amountOf = (row) => {
      const cell = row.querySelector("[data-amount]");
      return cell ? number(cell, "data-amount") : 0;
    };
    // The rank the page's first row holds, less one: page 2 of a paged board starts at #11, and
    // renumbering it from #1 would print ranks nobody holds (D114).
    const base = number(list, "data-rank-base");
    // A list ordered by another column — D56's time-sold and earned views — keeps the server's
    // order: the amount is not what it is sorted by, so a new amount is not a new order, and
    // re-sorting it by amount would put it in an order its own control says it is not in.
    const keep = list.hasAttribute("data-live-keep-order");

    const applyOrder = () => {
      pendingOrder = false;
      if (notice) {
        notice.parentNode.removeChild(notice);
        notice = null;
      }
      // Sort by the amount already written into each row, so ordering and display can never
      // disagree — there is one number, not a display copy and a sort copy.
      const current = [];
      for (const handle in rows) current.push(rows[handle]);
      current.sort((a, b) => amountOf(b) - amountOf(a));
      for (let j = 0; j < current.length; j++) {
        list.appendChild(current[j]);
        const rank = current[j].querySelector("[data-rank]");
        if (rank) rank.textContent = "#" + (j + 1 + base);
      }
    };

    const showOrderNotice = () => {
      if (notice) return;
      notice = document.createElement("button");
      notice.type = "button";
      notice.className = "order-notice";
      notice.textContent = "New order available";
      notice.addEventListener("click", applyOrder);
      // Appended INSIDE the positioned wrapper, not inserted above the list.
      //
      // Inserting it before the list would push every row down — a layout shift caused by the very
      // affordance that exists to stop things moving. `.order-notice` is absolutely positioned over
      // the top of the list by the stylesheet, so it displaces nothing. (No layout engine runs in
      // the unit tests, so the zero-shift claim is verified by `tools/measure.mjs`, not here.)
      list.parentNode.appendChild(notice);
    };

    const hold = () => {
      held = true;
    };
    // `focusout` fires on every hop BETWEEN two rows, so a naive handler would release the hold
    // and reorder the list in the middle of the tab it is meant to defer — worse than not
    // deferring at all, because it fires precisely while the reader is moving. `relatedTarget` is
    // where focus is GOING: still inside the list means it never left.
    const release = (event) => {
      if (event?.relatedTarget && list.contains(event.relatedTarget)) return;
      held = false;
      if (pendingOrder) applyOrder();
    };
    list.addEventListener("pointerenter", hold);
    list.addEventListener("pointerleave", release);
    list.addEventListener("focusin", hold);
    list.addEventListener("focusout", release);

    return {
      market: list.getAttribute("data-live-market"),
      topics: list.getAttribute("data-live-topics"),
      applyOrder: applyOrder,
      markLive: stale.live,
      markStale: stale.stale,
      isStale: stale.is,
      hasPendingOrder: () => pendingOrder,
      patch: (payload, amount) => {
        const row = rows[payload.seller || payload.handle];
        // Unknown handle: nothing is inserted. See the header — this is an invariant, not a gap.
        if (!row) return false;
        if (typeof amount === "number") {
          const cell = row.querySelector("[data-amount]");
          if (cell) {
            cell.setAttribute("data-amount", String(amount));
            cell.textContent = formatMoney(amount);
          }
          // An earner who claims has paid now: the row moves into the paid section, and its
          // badge says so (D114). On a tag board every row is already paid, and a row with no
          // basis at all is left without one.
          if (row.hasAttribute("data-basis")) row.setAttribute("data-basis", "paid");
          // The amount decides the order, so a changed amount is what makes order stale — on a
          // list that is ordered by it (see `keep`).
          if (!keep) {
            if (held) {
              pendingOrder = true;
              showOrderNotice();
            } else {
              applyOrder();
            }
          }
        }
        return true;
      },
    };
  };

  const boards = [];
  const topics = [];
  for (const list of lists) {
    const made = board(list);
    boards.push(made);
    if (made.topics && topics.indexOf(made.topics) === -1) topics.push(made.topics);
  }
  if (!topics.length) return;

  // D114's "earned today" counters. Earnings move when a sale settles, which the board topics
  // never carry, so the page also listens to the market-agnostic `earnings` signal and RE-READS the
  // counted total: the partition behind it is the server's, never something this file can add up.
  const earned = document.querySelectorAll("[data-counter=earned]");
  if (earned.length) topics.push("earnings");

  const eachBoard = (method) => {
    for (const one of boards) one[method]();
  };

  // The connection is one, so what it says about freshness is said to every board it feeds — each
  // of which then keeps its own flag and its own note (see `staleness`). Two boards can be stale
  // independently for the same reason.
  const markLive = () => eachBoard("markLive");
  const markStale = () => eachBoard("markStale");

  // ── Relative time ──────────────────────────────────────────────────────────
  // The server renders absolute UTC ("14:02 UTC") because a relative label baked into cached HTML
  // starts ageing the instant it is written. The browser has the live clock, so it — and only it —
  // renders "4 min ago", and re-renders on a timer so an open tab never drifts into a lie.
  const ago = (iso) => {
    const seconds = (Date.now() - Date.parse(iso)) / 1000;
    // NaN (unparseable) and negative (clock skew) both fail this test, and both must leave the
    // server's absolute label alone rather than print "in -3 min".
    if (!(seconds >= 0)) return null;
    if (seconds < 60) return "just now";
    if (seconds < 3600) return Math.floor(seconds / 60) + " min ago";
    if (seconds < 86400) return Math.floor(seconds / 3600) + " h ago";
    return Math.floor(seconds / 86400) + " d ago";
  };

  // `[data-ago]` is the OPT-IN, and it is the whole contract with the server: a `<time>` wearing
  // it is one whose text may be replaced by a duration. The rank-history labels on board rows
  // carry two moments and only one of them is re-timed — "claimed 14:02 UTC" becomes "2 h ago",
  // while "ranked 3 Sep" is a DATE and is left exactly alone, because a date does not age. A
  // selector that took every `time[datetime]` on the page would rewrite that one into "2 d ago"
  // and lose the fact the label exists to state.
  //
  // The word before the stamp ("claimed", "@maria has paid") lives OUTSIDE the element, so this
  // replaces the moment and never the sentence around it.
  const retime = () => {
    const stamps = document.querySelectorAll("time[data-ago]");
    for (let i = 0; i < stamps.length; i++) {
      const said = ago(stamps[i].getAttribute("datetime"));
      if (said) stamps[i].textContent = said;
    }
  };

  // ── The feed ───────────────────────────────────────────────────────────────
  // Built with DOM calls, never innerHTML: every value here came off the wire, and a handle or a
  // tag is a string somebody else chose. `append` with a string makes a TEXT node, never markup —
  // the same guarantee `createTextNode` gave, in the bytes this file's budget has left.
  const addFeedItem = (payload, amount) => {
    if (!feed) return;
    const item = document.createElement("li");
    item.className = "activity-item";
    item.setAttribute("data-feed-kind", "rank.claimed");

    // The board the claim was paid onto, when it is not the Humans board. The wire carries only
    // the ranks plugin's three words (`human`, `agent`, `team`), so anything but `human` names one
    // of the other two.
    const board = payload.market !== "human" && payload.market;
    // A team's claim reads as a team's — "Team stack-smiths has paid for rank in rust" — exactly as
    // the server writes the item (spec 032 US2.4).
    if (board === "team") item.append("Team ");

    const who = document.createElement("a");
    who.className = "handle";
    // Always a path: the leading slash means a hostile handle cannot become a scheme. A seller's
    // page is `/@{handle}`, encoded as one segment exactly as `profilePath` in `site-origin.mjs`
    // writes it (this file ships unbundled and cannot import it).
    who.href = "/@" + encodeURIComponent(payload.seller);
    who.textContent = payload.seller;

    const what = document.createElement("span");
    what.className = "activity-what";
    // The tag is a LINK, exactly as the server renders it. It was a text node here, so a row that
    // arrived over the stream lost the click-through to the board it names — and grew one back on
    // the next reload. A live row that is a lesser row than the one the server would have written
    // is the drift this whole file exists to avoid. It links to the board the claim is ON
    // (`?market=agents`, `?market=teams`), because the bare tag URL is the Humans board.
    const where = document.createElement("a");
    where.href =
      "/tag/" + encodeURIComponent(payload.tag) + (board ? "?market=" + board + "s" : "");
    where.textContent = payload.tag;
    // The same sentence the server renders — "has paid", because the number beside it is the
    // seller's standing for the day, not the payment that just landed.
    what.append(" has paid for rank in ", where, " ");

    const paid = document.createElement("span");
    paid.className = "activity-amount";
    paid.setAttribute("data-feed-minor", String(amount));
    paid.textContent = formatMoney(amount);

    const at = document.createElement("time");
    at.className = "activity-at";
    const now = new Date();
    at.setAttribute("datetime", now.toISOString());
    // The server's own form, "19 Oct 14:02 UTC", and no `data-ago`: a feed row states its day
    // and is never re-timed. `toUTCString` spells the month in English on every engine.
    at.textContent =
      now.toUTCString().slice(5, 11).replace(/^0/, "") +
      " " +
      now.toISOString().slice(11, 16) +
      " UTC";

    item.append(who, what, paid, " ", at);

    feed.insertBefore(item, feed.firstChild);
    // Capped, so an open tab on a busy day cannot grow an unbounded list of nodes.
    const cap = number(feed, "data-live-cap") || 10;
    while (feed.children.length > cap) feed.removeChild(feed.lastChild);
  };

  // ── The per-board counters ─────────────────────────────────────────────────
  // Each pair belongs to ONE board and is maintained only by that board's topic — which is why
  // the publisher sends the delta and the is-this-a-new-row flag: a running total cannot be
  // recovered from a standing, and a claim count must not move when a top-up updates a row.
  //
  // These are NOT the `/about` strip, which now lives in `live/counters.js`, and the two must
  // never be collapsed into one mechanism however alike the words "counter" make them sound. This
  // pair is per board, arrives as a delta on an event about that board, and is therefore something
  // the client can add up correctly. The strip is site-wide, and for exactly the opposite reason
  // it is re-read from the API rather than accumulated — see the long note in that file.
  const bumpCounters = (market, payload) => {
    const group = document.querySelector('[data-counters="' + market + '"]');
    if (!group) return;
    const claims = group.querySelector('[data-counter="claims"]');
    if (claims && payload.first_claim === true) {
      const next = number(claims, "data-count") + 1;
      claims.setAttribute("data-count", String(next));
      claims.textContent = next.toLocaleString("en-US");
    }
    const paid = group.querySelector('[data-counter="paid"]');
    if (paid && typeof payload.amount_minor === "number") {
      const next = number(paid, "data-minor") + payload.amount_minor;
      paid.setAttribute("data-minor", String(next));
      paid.textContent = formatMoney(next);
    }
  };

  // ── Patching ───────────────────────────────────────────────────────────────
  // The wire event is `rank.claimed` as the ranks plugin publishes it: `seller` names the row
  // and `total_today_minor` is the seller's standing for the day — the number the board sorts
  // by. The patcher takes the DOMAIN payload verbatim rather than a prettified projection,
  // because two shapes for one fact is how a renamed field silently freezes a board.
  // (`handle`/`amountMinor` are still accepted: `window.__everNowLive.patch` is called directly by
  // tests and tools that speak the row vocabulary.)
  const patch = (payload) => {
    const amount =
      typeof payload.total_today_minor === "number"
        ? payload.total_today_minor
        : payload.amountMinor;

    let hit = false;
    for (let i = 0; i < boards.length; i++) {
      // A board that declares a market takes only that market's events (D54: never mixed) — on
      // the front page and on a tag page alike, where one handle can stand on both boards. A
      // board without one (a test that mounts a bare list) takes them all, which is what it
      // means for a page to show a single, already-scoped board.
      if (boards[i].market && payload.market && boards[i].market !== payload.market) continue;
      if (boards[i].patch(payload, amount)) hit = true;
    }

    // The feed and the counters record the EVENT, not the row, so they run whether or not the
    // seller is one of the 25 the page renders: "somebody just claimed" is true either way, and
    // a feed that only showed the top 25 would be a leaderboard with timestamps.
    if (payload.seller && payload.tag) {
      addFeedItem(payload, amount);
      bumpCounters(payload.market, payload);
    }
    return hit;
  };

  // ── Connection ─────────────────────────────────────────────────────────────
  const source = new EventSource("/rt/sse?topics=" + encodeURIComponent(topics.join(",")));

  source.addEventListener("open", markLive);

  source.addEventListener("rank.claimed", (message) => {
    try {
      patch(JSON.parse(message.data));
      markLive();
    } catch (_) {
      /* A malformed frame is dropped, never rendered. */
    }
  });

  // A burst of settlements is one re-read per counter, two seconds after the last of them.
  let reread;
  source.addEventListener("earnings.settled", () => {
    clearTimeout(reread);
    reread = setTimeout(() => {
      for (const cell of earned) {
        // The market is the counter group's own (`data-counters`): a `data-market` attribute on
        // the page would read, to every probe that tells a seller's market by it, as one.
        const group = cell.closest("[data-counters]");
        fetch("/v1/boards/today?per_page=1&market=" + group.getAttribute("data-counters"))
          .then((response) => response.json())
          .then((board) => {
            const totals = board.totals;
            cell.setAttribute("data-minor", String(totals.earned_minor));
            cell.textContent = formatMoney(totals.earned_minor);
            // The time-sold tile moves with the same settlement, so it is re-read with earned, in
            // the rows' format (`timeSold` in board-format.ts): minutes under an hour, else hours.
            // Nothing sold keeps the server's "0h", and an API that sends no total leaves it be.
            const sold = group.querySelector("[data-counter=sold]");
            const seconds = totals.seconds_sold;
            if (sold && seconds > 0) {
              sold.textContent =
                seconds < 3600
                  ? Math.round(seconds / 60) + "m"
                  : Math.round(seconds / 3600).toLocaleString("en-US") + "h";
            }
          })
          .catch(() => {});
      }
    }, 2000);
  });

  // The server told us we fell behind, so the page cannot be patched back into truth from here.
  // Re-fetching is the honest response; until it happens the values are labelled as of now.
  source.addEventListener("sys.resync", () => {
    markStale();
    location.reload();
  });

  source.addEventListener("error", markStale);
  // The server cannot vouch for this stream yet (its listener is being replaced): labelled, not
  // reloaded — a reload would land on the same state. `sys.resync` follows once it can.
  source.addEventListener("sys.stale", markStale);

  retime();
  // A minute is the resolution of the labels themselves, so nothing can be more than a minute
  // wrong. Not gated on the feed: a tag board has no feed and still carries a re-timeable
  // "claimed" on every row. On a page with neither, the tick is one `querySelectorAll` that
  // matches nothing, once a minute.
  setInterval(retime, 60_000);

  // Exposed for tests, which drive real DOM through the real code path rather than asserting on
  // internals. Nothing in the app reads this.
  window.__everNowLive = {
    patch: patch,
    formatMoney: formatMoney,
    applyOrder: () => eachBoard("applyOrder"),
    retime: retime,
    ago: ago,
    isStale: () => boards.some((one) => one.isStale()),
    hasPendingOrder: () => boards.some((one) => one.hasPendingOrder()),
  };
})();
