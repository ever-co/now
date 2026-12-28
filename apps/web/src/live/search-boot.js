// SPDX-License-Identifier: Apache-2.0
/**
 * Search's bootstrap: the only part of the search that loads with a page.
 *
 * The search icon and the sidebar's search row are links to `/search`, so search works with no
 * script at all and on every runtime-free page. What a script adds is one field over the page with
 * suggestions and commands (`search.js`, beside this file), and that file must NOT be on the
 * page-load path: the front page is gated at mobile Lighthouse >= 98 on document bytes and
 * main-thread work, and a reader who never searches must pay for none of it.
 *
 * So this file does three small things and nothing else:
 *
 *  1. Every `[data-search-open]`, "/" (outside a text field) and Ctrl+K / Cmd+K open the field
 *     (`html[data-search="open"]`) and focus it.
 *  2. It closes it again: Escape, the close button, or the focus leaving the box.
 *  3. On the first sign of interest it injects `search.js`. A pointer over an opener is earlier
 *     than its press by a few hundred milliseconds, which is usually the whole of the download.
 *
 * Listeners are on the document: the router can replace the frame an opener sits in. The budget is
 * `tools/build-search.mjs`'s.
 */
(() => {
  const d = document;
  const html = d.documentElement;
  const input = d.getElementById("site-q");
  const box = d.getElementById("site-search");
  if (!input || !box) return;
  // Asked for once; a script inserted this way is async by default.
  let asked = false;
  const load = () => {
    if (asked) return;
    asked = true;
    d.head.append(Object.assign(d.createElement("script"), { src: "/search.js" }));
  };
  let from = null;
  const open = (event) => {
    event.preventDefault();
    from = d.activeElement;
    html.setAttribute("data-search", "open");
    load();
    input.focus();
    input.select();
  };
  const shut = () => html.removeAttribute("data-search");
  const opener = (event) => event.target.closest?.("[data-search-open]");
  d.addEventListener("pointerover", (event) => opener(event) && load());
  d.addEventListener("click", (event) => {
    // A press with a modifier is a request for a new tab, and the opener is a link to give it one.
    if (opener(event) && !event.ctrlKey && !event.metaKey && !event.shiftKey) open(event);
    else if (event.target.closest?.("[data-search-close]")) {
      shut();
      from?.focus?.();
    }
  });
  // Leaving the BOX closes it: a tap outside, or Tab past its last control. The box rather than the
  // input, so Tab onto the close button does not hide the button the focus is moving to.
  box.addEventListener("focusout", (event) => {
    if (!box.contains(event.relatedTarget)) shut();
  });
  // The close button acts on its click, not on the press that would first blur the field away.
  box.addEventListener("pointerdown", (event) => {
    if (event.target !== input) event.preventDefault();
  });
  d.addEventListener("keydown", (event) => {
    const key = event.key;
    const chord = event.ctrlKey || event.metaKey;
    // "/" only outside anything a reader types into; Ctrl/Cmd+K from anywhere.
    const typing = event.target.closest?.("input,textarea,select,[contenteditable]");
    if ((key === "/" && !typing && !chord && !event.altKey) || (chord && /^k$/i.test(key))) {
      open(event);
    } else if (key === "Escape" && html.hasAttribute("data-search") && !event.defaultPrevented) {
      // Taken: `shell.js` and `app-shell.js` have an Escape of their own, for what is under this.
      event.preventDefault();
      shut();
      from?.focus?.();
    }
  });
})();
