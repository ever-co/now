// SPDX-License-Identifier: Apache-2.0
/**
 * The app's frame, for a signed-in person: collapsing the sidebar, and Ever SI (open, close, whole
 * page, width, and the conversation itself). Loaded by the app shell only, never by a signed-out
 * page (`AppAssets` in `src/shell/app-side.tsx`).
 *
 * The frame's state is a set of words on `html[data-frame]`, stored under one key and restored
 * before paint by the script in `src/shell/theme.ts`; `theme.test.ts` pins the keys, the words and
 * the media queries here to the ones there. Listeners sit on the document, because the router can
 * redraw the sidebar and the page after this file has run.
 *
 * The conversation is kept in `sessionStorage` (this tab, until it closes) because most of the
 * market's pages are loaded rather than swapped in, and a chat that emptied itself on every link
 * would be useless beside a page. It is sent in the body of a POST and never in an address, so no
 * server log holds it (ruling D107).
 */
(() => {
  const d = document;
  const html = d.documentElement;
  const find = (selector) => d.querySelector(selector);
  const wide = (rem) => matchMedia(`(min-width: ${rem}em)`).matches;
  const desktop = () => wide(64);
  // What is kept, `null` when nothing is, and `undefined` when this browser keeps nothing (private
  // mode, a blocked origin): then the state holds for this page only.
  const store = (area, key, value) => {
    try {
      if (value === undefined) return area().getItem(key);
      if (value === null) area().removeItem(key);
      else area().setItem(key, value);
      return null;
    } catch (_) {
      return undefined;
    }
  };
  const local = () => localStorage;
  const tab = () => sessionStorage;

  // ── The frame's words ──────────────────────────────────────────────────────
  const words = () => new Set((html.dataset.frame || "").split(" ").filter(Boolean));
  const has = (word) => words().has(word);
  const frame = (off, on) => {
    const next = words();
    for (const word of off) next.delete(word);
    if (on) next.add(on);
    html.dataset.frame = [...next].join(" ");
    store(local, "ever-frame", html.dataset.frame);
    reflect();
  };

  // The script in the head reads the kept state only where there are columns. A window that was
  // narrow then and is wide now gets it here, before a press could write over what it never read.
  const widened = () => {
    if (!desktop() || html.dataset.frame !== undefined) return;
    html.dataset.frame = store(local, "ever-frame") || "";
    const width = Number(store(local, "ever-si-w"));
    if (width) size(width);
    reflect();
  };
  matchMedia("(min-width: 64em)").addEventListener("change", widened);

  // On a desktop Ever SI is a column whose state is remembered: open by itself where there is room
  // for it, until the person says otherwise. On a phone it is a sheet over the page, and it never
  // survives a navigation: it would cover the page the person just asked for.
  const setSi = (open, focus = true) => {
    html.removeAttribute("data-si-full");
    if (desktop()) frame(["si-open", "si-closed"], open ? "si-open" : "si-closed");
    else html.toggleAttribute("data-si-sheet", open);
    reflect();
    // Two controls open it, the tab on a desktop and the sidebar's row on a phone: the one on screen.
    const opener = () =>
      [...d.querySelectorAll("[data-si-open]")].find((one) => one.getClientRects().length > 0);
    if (focus) (open ? find("#si-text") : opener())?.focus();
  };

  const reflect = () => {
    for (const button of d.querySelectorAll("[data-side-toggle]")) {
      button.disabled = false;
      button.setAttribute("aria-expanded", String(!has("side-closed")));
    }
    // `button`: the state is an attribute of the same name on <html>, which is above everything.
    const full = String(html.hasAttribute("data-si-full"));
    find("button[data-si-full]")?.setAttribute("aria-pressed", full);
    const handle = find("[data-si-resize]");
    const width = find("#ever-si")?.getBoundingClientRect().width;
    if (handle && width) handle.setAttribute("aria-valuenow", String(Math.round(width)));
  };

  // ── The conversation ───────────────────────────────────────────────────────
  // A turn is `{ me: true, text }` or `{ text, links }`. Text is only ever set as text, and a
  // link only ever as a path on this site: an answer names sellers, whose names are theirs to type.
  //
  // It is kept with a mark of whose it is. Signing out empties it in this tab; another tab, or a
  // sign-in that simply ran out, leaves it behind, and the next person must not find it there.
  const owner = () => {
    let mark = 7;
    for (const char of find("#ever-si")?.dataset.of || "") {
      mark = (mark * 31 + char.codePointAt(0)) | 0;
    }
    return mark;
  };
  let memory = [];
  let forgetful = false;
  const turns = () => {
    const kept = store(tab, "ever-si-log");
    if (forgetful || kept === undefined) return memory;
    try {
      const log = JSON.parse(kept);
      return log.of === owner() && Array.isArray(log.turns) ? log.turns : [];
    } catch (_) {
      return [];
    }
  };
  const keep = (turn) => {
    memory = [...turns(), turn].slice(-40);
    const log = JSON.stringify({ of: owner(), turns: memory });
    forgetful = store(tab, "ever-si-log", log) === undefined;
  };
  // Counted, so that an answer still on its way does not open the conversation after this one.
  let chat = 0;
  const forget = () => {
    chat += 1;
    busy = false;
    memory = [];
    store(tab, "ever-si-log", null);
  };
  const el = (tag, cls, text) => {
    const node = d.createElement(tag);
    node.className = cls;
    if (text) node.textContent = text;
    return node;
  };
  const draw = (turn) => {
    const box = el("div", turn.me ? "si-turn si-me" : "si-turn");
    box.append(el("p", "si-text", turn.text));
    for (const link of turn.links || []) {
      if (!/^\/(?!\/)/.test(link.href)) continue;
      const a = el("a", "si-link");
      a.href = link.href;
      // The market's pages are loaded, not swapped in by the router: see `AppNavItem.reload`.
      a.rel = "external";
      a.append(el("span", "si-link-name", link.label));
      if (link.note) a.append(el("span", "si-link-note", link.note));
      box.append(a);
    }
    return box;
  };
  const show = () => {
    const log = find("[data-si-log]");
    if (!log) return;
    const all = turns();
    log.replaceChildren(...all.map(draw));
    if (busy) {
      const waiting = el("div", "si-turn si-wait");
      waiting.append(el("p", "si-text", "Looking"));
      log.append(waiting);
    }
    find("#ever-si").toggleAttribute("data-talking", all.length > 0);
    toEnd();
  };
  const toEnd = () => {
    const scroll = find("[data-si-scroll]");
    if (scroll) scroll.scrollTop = scroll.scrollHeight;
  };

  let busy = false;
  const send = async (text) => {
    if (busy || !text) return;
    busy = true;
    const mine = chat;
    keep({ me: true, text });
    show();
    let answer;
    try {
      const res = await fetch("/api/si", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ text }),
      });
      if (res.ok) answer = await res.json();
      else if (res.status === 401) {
        answer = {
          text: "Your sign-in has ended, so Ever SI cannot answer.",
          links: [{ label: "Sign in again", href: "/login" }],
        };
      }
    } catch (_) {
      // Offline: said below.
    }
    if (mine !== chat) return;
    keep(answer || { text: "That did not go through. Try again in a moment." });
    busy = false;
    show();
  };

  // ── Every press ────────────────────────────────────────────────────────────
  d.addEventListener("click", (event) => {
    const at = (selector) => event.target.closest?.(selector);
    if (at("[data-side-toggle]")) {
      frame(["side-closed"], has("side-closed") ? "" : "side-closed");
    } else if (at("[data-si-open]")) setSi(true);
    else if (at("[data-si-close]")) setSi(false);
    else if (at("button[data-si-full]")) {
      html.toggleAttribute("data-si-full");
      reflect();
    } else if (at("[data-si-new]")) {
      forget();
      show();
      find("#si-text")?.focus();
    } else if (at("[data-si-say]")) send(at("[data-si-say]").textContent.trim());
    // A menu closes behind the choice made in it: the router changes the page without a load.
    if (at("a")) at("[popover]")?.hidePopover();
    // Whoever follows a link of the sidebar asked for that page, so Ever SI stops covering it.
    if (at(".app-side a[href]") && html.hasAttribute("data-si-full")) {
      html.removeAttribute("data-si-full");
      reflect();
    }
  });
  d.addEventListener("submit", (event) => {
    // Whoever signs in next on this tab must not read what this person asked.
    if (event.target.matches?.("[data-sign-out]")) forget();
    if (!event.target.matches?.("[data-si-form]")) return;
    event.preventDefault();
    const field = find("#si-text");
    const text = field.value.trim();
    if (busy || !text) return;
    field.value = "";
    send(text);
  });
  d.addEventListener("keydown", (event) => {
    if (
      event.key === "Enter" &&
      !event.shiftKey &&
      !event.isComposing &&
      event.target.id === "si-text"
    ) {
      event.preventDefault();
      event.target.form.requestSubmit();
    }
    // As in `shell.js`: what is open over the frame is what Escape closes first.
    if (
      event.key === "Escape" &&
      !event.defaultPrevented &&
      !find(".ever-sw-panel[data-state='open'],:popover-open,[data-search]")
    ) {
      if (html.hasAttribute("data-si-full")) {
        html.removeAttribute("data-si-full");
        reflect();
      } else if (html.hasAttribute("data-si-sheet")) setSi(false);
    }
    const step = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
    if (step && event.target.matches?.("[data-si-resize]")) {
      event.preventDefault();
      size(find("#ever-si").offsetWidth + step * (event.shiftKey ? 64 : 16), true);
    }
  });

  // The app launcher opens under a resting mouse. As a drawer the sidebar slides in with the figure
  // right under the pointer that opened it, and the list would cover the menu the person asked for:
  // there it takes a press.
  d.addEventListener(
    "pointerenter",
    (event) => {
      if (html.hasAttribute("data-drawer") && event.target.closest?.("[data-launcher]")) {
        event.stopPropagation();
      }
    },
    true,
  );

  // ── Width ──────────────────────────────────────────────────────────────────
  const size = (px, done) => {
    const width = Math.round(Math.max(320, Math.min(640, innerWidth / 2, px)));
    html.style.setProperty("--si-w", `${width}px`);
    if (done) {
      store(local, "ever-si-w", String(width));
      reflect();
    }
  };
  d.addEventListener("pointerdown", (event) => {
    const handle = event.target.closest?.("[data-si-resize]");
    if (!handle || !desktop()) return;
    handle.setPointerCapture(event.pointerId);
    const left = find("#ever-si").getBoundingClientRect().left;
    const move = (e) => size(e.clientX - left);
    handle.addEventListener("pointermove", move);
    handle.addEventListener(
      "lostpointercapture",
      () => {
        handle.removeEventListener("pointermove", move);
        size(find("#ever-si").offsetWidth, true);
      },
      { once: true },
    );
  });

  // ── On arrival ─────────────────────────────────────────────────────────────
  // The server-rendered toggle cannot handle a click until this deferred script has run.
  html.setAttribute("data-app-ready", "");
  reflect();
  show();
  // The back button can bring this page out of the browser's memory, with a conversation on it that
  // has gone on, or ended, since.
  addEventListener("pageshow", (event) => event.persisted && show());
  // A question typed into a page's prompt before signing in (`ask.js`), at most an hour ago: an
  // older one belongs to a visit the person has forgotten.
  const asked = store(local, "ever-now-ask");
  if (asked) {
    store(local, "ever-now-ask", null);
    const [, at, text] = /^(\d+) ([\s\S]+)$/.exec(asked) || [];
    if (text && Date.now() - at < 36e5) {
      setSi(true, false);
      send(text.slice(0, 1000));
    }
  }
})();
