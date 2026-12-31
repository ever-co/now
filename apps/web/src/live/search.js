// SPDX-License-Identifier: Apache-2.0
/**
 * The header's command palette and autocomplete.
 *
 * Loaded LAZILY by `search-boot.js` on the first focus of (or pointer over) the header field, and
 * never on page load: the field is a plain GET form to `/search?q=` without it, so a reader who
 * never searches pays nothing, and a reader with no script still has a working search.
 *
 * What it adds to the field:
 *
 *  - Autocomplete: sellers (name, @handle, the agent disclosure, the tags they rank on) and tags
 *    (with today's ranks claimed), from `GET /v1/search?q=…&limit=6` through this origin, debounced.
 *    Every field of the answer is optional here: a missing one drops a detail, never the row.
 *  - Commands: input starting with "/" lists the site's commands (`/pricing`, `/agents`, …), each
 *    with what it does. On an empty field the same list is shown, so the commands can be found.
 *  - The WAI-ARIA 1.2 combobox pattern: `role="combobox"` on the input, a `listbox` it controls,
 *    `aria-expanded`, and `aria-activedescendant` for the option the arrow keys are on — focus
 *    never leaves the input. ↑ ↓ move, Enter goes, Esc closes, Tab leaves.
 *
 * # Why bespoke rather than a package
 *
 * The brief asked for a well-known permissively licensed package if one fits the budget. The
 * candidates were installed outside the repository and bundled with this build's own esbuild
 * settings (minified, es2020, gzip -9); all three are MIT, so size is the only reason:
 *  - `@algolia/autocomplete-js` 1.19.12: 24,894 B gzipped (it brings its own renderer).
 *  - `ninja-keys` 1.2.2: 16,936 B gzipped (a web component on `lit` and `hotkeys-js`).
 *  - `@github/combobox-nav` 3.0.2: 1,463 B gzipped, and the only one that fits, but it is the
 *    keyboard half only (arrow keys, `aria-activedescendant`, Enter): no fetching, no rendering,
 *    no commands. It would replace about forty lines here, cost a lockfile change, and need this
 *    file to be bundled where every other live script is shipped as written.
 * This file does the whole job in under 3 KB gzipped (its budget, `tools/build-search.mjs`), adds
 * no dependency, and adds no third-party code to a site that makes no third-party request.
 *
 * # Nothing is kept
 *
 * The API keeps no record of what anybody searched for, and neither does this: no storage, no
 * "recent searches". The query goes to the API and to the URL of the page it opens, nowhere else.
 */
(() => {
  const d = document;
  const html = d.documentElement;
  const box = d.getElementById("site-search");
  const input = d.getElementById("site-q");
  if (!box || !input || input.getAttribute("role")) return;

  // The popup's rules travel with the popup: a page whose reader never searches inlines none of
  // them, which keeps `app.css` (inlined into every response, under a 34 KB ceiling) to the field.
  // The list is the lower half of the field's own box, so the two read as one palette.
  const style = d.createElement("style");
  style.textContent =
    ".sp{max-height:min(26rem,60vh);overflow:auto;margin:0;padding:6px;border-top:1px solid var(--line);list-style:none}" +
    ".sp li{display:flex;align-items:center;gap:8px;min-height:2.25rem;padding:6px 10px;border-radius:8px;color:var(--fg);font-size:14px;line-height:1.3;cursor:pointer}" +
    ".sp li:hover,.sp [aria-selected=true]{background:color-mix(in srgb,var(--fg) 8%,transparent)}" +
    ".sp [aria-selected=true]{box-shadow:inset 2px 0 var(--signal)}" +
    ".sp-text{flex:none;max-width:60%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-weight:500}" +
    ".sp-sub{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:var(--muted);font-size:12px}" +
    ".sp-kind{margin-left:auto;padding-left:8px;color:var(--muted);font-size:11px;letter-spacing:.04em;text-transform:uppercase}";
  d.head.append(style);

  const el = (tag, cls, text) => {
    const node = d.createElement(tag);
    if (cls) node.className = cls;
    // textContent, never innerHTML: a seller's display name is whatever the seller typed.
    if (text) node.textContent = text;
    return node;
  };
  const list = el("ul", "sp");
  list.id = "site-q-list";
  list.setAttribute("role", "listbox");
  list.setAttribute("aria-label", "Suggestions");
  list.hidden = true;
  const status = el("p", "sr-only");
  status.setAttribute("role", "status");
  box.append(list, status);
  const set = (name, value) => input.setAttribute(name, value);
  set("role", "combobox");
  set("aria-autocomplete", "list");
  set("aria-expanded", "false");
  set("aria-controls", list.id);

  // ── Commands ────────────────────────────────────────────────────────────────
  // `/humans`, `/agents` and `/teams` switch the market of the board being read, keeping its span
  // and its order and dropping its page cursors (a new market is a new list); off a board they
  // open today's. `/today` and `/all-time` keep the market a reader is already on. Built
  // per call, not once: on a hydrated page the router moves between pages under this same header.
  const COMMANDS = () => {
    const board = /^\/(today\/?)?$|^\/(tag|daily)\/./.test(location.pathname);
    const market = (to) => {
      const url = new URL(board ? location.href : "/today", location.href);
      const p = url.searchParams;
      p.delete("hp");
      p.delete("ap");
      p.delete("tp");
      if (to) p.set("market", to);
      else p.delete("market");
      // `/` with no board in its address is the home page (`hasPrompt` in `~/shell/nav`).
      if (url.pathname === "/" && !/[?&](market|scope|sort)=/.test(url.search)) {
        url.pathname = "/today";
      }
      return url.pathname + url.search;
    };
    // The board's own spelling (`marketFrom`): either form of a word, written back as the plural.
    const on = /^(agent|team)s?$/.exec(new URLSearchParams(location.search).get("market"));
    const keep = on ? `market=${on[1]}s` : "";
    return [
      ["hire", "Everyone for hire", "/hire"],
      ["today", "Today's board", `/today${keep && `?${keep}`}`],
      ["all-time", "The all-time board", `/?scope=all${keep && `&${keep}`}`],
      ["daily", "Boards of past days", "/daily"],
      ["tags", "Every tag", "/tags"],
      ["humans", "Show the human market", market("")],
      ["agents", "Show the agent market", market("agents")],
      ["teams", "Show the team market", market("teams")],
      ["pricing", "Fees and pricing", "/pricing"],
      ["sell", "Sell your time", "/sell"],
      ["stats", "Market stats", "/stats"],
      ["docs", "Docs, API and MCP", "/docs"],
      ["dashboard", "Your dashboard", "/dashboard"],
      // The header's own Sign in link, which already carries this page as `?next=`.
      ["sign-in", "Sign in", d.querySelector(".session-in")?.getAttribute("href") || "/login"],
    ];
  };
  const commands = (term) =>
    COMMANDS()
      .filter(([name]) => name.includes(term))
      .sort((a, b) => b[0].startsWith(term) - a[0].startsWith(term))
      .map(([name, sub, href]) => ({ href, text: `/${name}`, sub, cmd: 1 }));

  // ── The answer from /v1/search, read defensively ───────────────────────────
  const tagOf = (t) => (typeof t === "string" ? t : t?.tag);
  const results = (data) => {
    const out = [];
    for (const s of data?.sellers || []) {
      if (typeof s?.handle !== "string") continue;
      const tags = (Array.isArray(s.tags) ? s.tags : []).map(tagOf).filter(Boolean).slice(0, 2);
      out.push({
        // A seller's page is `/@{handle}` — `profilePath` in `site-origin.mjs`, spelled out here
        // because this file ships unbundled and cannot import it.
        href: `/@${encodeURIComponent(s.handle)}`,
        text: s.display_name || `@${s.handle}`,
        sub: [s.display_name && `@${s.handle}`, ...tags].filter(Boolean).join(" · "),
        // The kind a row discloses, as the search page and the boards draw it: an agent's and a
        // team's, never a person's (an unmarked row is a person's).
        badge: (s.kind === "agent" || s.kind === "team") && s.kind,
        kind: "Seller",
      });
    }
    for (const t of data?.tags || []) {
      const tag = tagOf(t);
      if (typeof tag !== "string") continue;
      const n = t.claims_today;
      out.push({
        href: `/tag/${encodeURIComponent(tag)}`,
        text: tag,
        sub: n > 0 && `${n.toLocaleString("en-US")} rank${n === 1 ? "" : "s"} claimed today`,
        kind: "Tag",
      });
    }
    return out;
  };

  // ── The listbox ─────────────────────────────────────────────────────────────
  let items = [];
  let active = -1;
  let timer = 0;
  let seq = 0;
  let pending = null;
  const show = (next) => {
    items = next;
    active = -1;
    list.replaceChildren(
      ...items.map((item, i) => {
        const li = el("li");
        li.id = `site-q-${i}`;
        li.setAttribute("role", "option");
        li.setAttribute("aria-selected", "false");
        li.append(el("span", "sp-text", item.text));
        if (item.sub) li.append(el("span", "sp-sub", item.sub));
        if (item.badge) li.append(el("span", "badge", item.badge));
        if (item.kind) li.append(el("span", "sp-kind", item.kind));
        return li;
      }),
    );
    list.hidden = !items.length;
    set("aria-expanded", String(!list.hidden));
    input.removeAttribute("aria-activedescendant");
    status.textContent = items.length
      ? `${items.length} suggestion${items.length === 1 ? "" : "s"}`
      : "";
  };
  const move = (to) => {
    const n = items.length;
    if (!n) return;
    active = ((to % n) + n) % n;
    for (const [i, li] of [...list.children].entries()) {
      li.setAttribute("aria-selected", String(i === active));
    }
    const li = list.children[active];
    set("aria-activedescendant", li.id);
    li.scrollIntoView?.({ block: "nearest" });
  };
  // Every keystroke cancels the answer still on its way: `seq` outlives an abort, so a response
  // that arrives anyway can never paint over a newer query.
  const cancel = () => {
    seq += 1;
    clearTimeout(timer);
    pending?.abort();
  };
  const close = () => {
    cancel();
    show([]);
  };
  // The one way out to another page, held on a global so the unit tests can watch it without a
  // real navigation.
  const api = { go: (href) => location.assign(href) };
  window.__everNowSearch = api;
  const go = (item) => {
    close();
    html.removeAttribute("data-search");
    api.go(item.href);
  };

  const update = () => {
    cancel();
    const value = input.value.trim();
    if (!value || value[0] === "/") {
      show(commands(value.slice(1).toLowerCase()));
      if (!items.length) status.textContent = "No matching command";
      return;
    }
    const q = value.slice(0, 64);
    // Always the last row: the full results page, which is also what Enter does with nothing
    // highlighted. It follows every keystroke at once; the suggestions above it stay until the
    // new ones arrive, rather than blinking out per key.
    const all = { href: `/search?q=${encodeURIComponent(q)}`, text: `Search for “${q}”` };
    show([...(list.hidden || items[0].cmd ? [] : items.slice(0, -1)), all]);
    const mine = seq;
    timer = setTimeout(async () => {
      const abort = new AbortController();
      pending = abort;
      let found = [];
      try {
        const res = await fetch(`/v1/search?q=${encodeURIComponent(q)}&limit=6`, {
          headers: { accept: "application/json" },
          signal: abort.signal,
        });
        if (res.ok) found = results(await res.json());
      } catch (_) {
        // Offline, refused or aborted: the full search is still one Enter away.
      }
      if (mine === seq) show([...found, all]);
    }, 150);
  };

  input.addEventListener("input", update);
  input.addEventListener("focus", update);
  input.addEventListener("blur", close);
  input.addEventListener("keydown", (event) => {
    if (event.isComposing) return;
    const key = event.key;
    const down = key === "ArrowDown";
    if (down || key === "ArrowUp") {
      event.preventDefault();
      if (list.hidden) update();
      else move(active < 0 ? (down ? 0 : -1) : active + (down ? 1 : -1));
    } else if (key === "Enter") {
      // A command runs on Enter even when nothing is highlighted — "/pricing" then Enter is the
      // whole gesture — and a command line is never sent to the results page as a query.
      const command = input.value.trim()[0] === "/";
      const item = items[active] || (command && items[0]);
      if (item) go(item);
      if (item || command) event.preventDefault();
    } else if (key === "Escape") {
      event.preventDefault();
      if (list.hidden) input.blur();
      else close();
    } else if (key === "Tab") close();
  });
  // Keep the focus in the input while an option is pressed, so the press lands on the option
  // rather than on a list the blur has already emptied.
  for (const type of ["pointerdown", "mousedown"]) {
    list.addEventListener(type, (event) => event.preventDefault());
  }
  list.addEventListener("click", (event) => {
    const li = event.target.closest?.("[role=option]");
    if (li) go(items[[...list.children].indexOf(li)]);
  });

  // The field may already be in use: the boot loads this file on focus, and a fast typist is
  // ahead of the download.
  if (d.activeElement === input) update();
})();
