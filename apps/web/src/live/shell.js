// SPDX-License-Identifier: Apache-2.0
/**
 * The frame's client behaviour on EVERY page: the theme control, the menu drawer, and fetching the
 * app launcher. What only a signed-in person has (the sidebar, Ever SI) is in `app-shell.js`.
 *
 * Its budget is 1 KB gzipped, enforced by `tools/build-live.mjs`. That number is the point: this
 * file exists so that no page needs the framework runtime to have a working frame. Every state it
 * writes goes to an attribute on `<html>` that the stylesheet already selects on, and the
 * pre-paint script in `src/shell/theme.ts` restores the stored ones before first paint, so nothing
 * this file does can ever move the page (D64: CLS stays 0).
 *
 * Every listener is on the document, never on a control: on a hydrated page the router can replace
 * the whole frame (the website's by the app's, after a sign-in), and a listener bound to a button
 * that has gone is a dead button on the screen.
 *
 * The storage key is spelled here AND in `src/shell/theme.ts`; `theme.test.ts` pins the two equal.
 */
(() => {
  const d = document;
  const html = d.documentElement;
  const all = (selector) => d.querySelectorAll(selector);

  // ── The theme ──────────────────────────────────────────────────────────────
  // The server writes `data-theme="dark"` (Feature 025: dark is the ground state) and the
  // pre-paint script puts the stored choice over it, so the attribute is always the truth. Said
  // back on LOAD as well, because the server had to guess `aria-pressed`.
  const dark = () => html.getAttribute("data-theme") !== "light";
  const say = () => {
    for (const button of all("[data-theme-toggle]")) button.setAttribute("aria-pressed", dark());
  };
  say();

  // ── The drawer ─────────────────────────────────────────────────────────────
  // The toggle is a link to `#site-drawer`, which opens on `:target` with no script at all; here
  // the press is taken over so the address does not change, the state is announced, and the focus
  // goes where a keyboard user expects it.
  const drawer = (open, focus = true) => {
    if (open) html.setAttribute("data-drawer", "open");
    else html.removeAttribute("data-drawer");
    for (const toggle of all("[data-drawer-toggle]")) toggle.setAttribute("aria-expanded", open);
    const to = open ? "#site-drawer a,#site-drawer button" : "[data-drawer-toggle]";
    if (focus) d.querySelector(to)?.focus();
  };
  const isOpen = () => html.hasAttribute("data-drawer");

  // ── The app launcher ───────────────────────────────────────────────────────
  // The figure is in the page's own HTML; the list it opens is 25 KB nobody needs before they
  // reach for it, and its stylesheet restyles the whole page. So it is fetched at the first sign of
  // a person (a pointer, a wheel, a key) and not on arrival: the first-visit hint plays from there.
  // A press that comes before the list does is kept, and made again once the list is there. Only the
  // rail is needed at once, because it is on the screen already.
  let asked = false;
  let ready = false;
  let pressed;
  const launcher = () => {
    if (asked) return;
    asked = true;
    const add = (tag, properties) => d.head.append(Object.assign(d.createElement(tag), properties));
    const opens = () => {
      ready = true;
      pressed?.querySelector("button")?.click();
    };
    // The script after the sheet, so that the list never opens unstyled.
    const script = () => add("script", { src: "/switcher.js", onload: opens });
    add("link", { rel: "stylesheet", href: "/switcher.css", onload: script, onerror: script });
  };
  // `click` too: a screen reader presses with no pointer and no key before it.
  for (const sign of ["pointerdown", "wheel", "keydown", "click"]) {
    addEventListener(sign, launcher, { once: true, passive: true });
  }
  // A browser can report a move, a scroll or a focus by itself while it lays the page out, with
  // nobody there. So a move counts from the second place on, and the other two not at all.
  let place;
  const moved = (event) => {
    const here = `${event.clientX} ${event.clientY}`;
    if (place && place !== here) {
      removeEventListener("pointermove", moved);
      launcher();
    }
    place = here;
  };
  addEventListener("pointermove", moved, { passive: true });
  if (/launcher-rail/.test(html.dataset.frame)) launcher();

  d.addEventListener("click", (event) => {
    const at = (selector) => event.target.closest?.(selector);
    if (!ready) pressed = at("[data-launcher]");
    if (at("[data-theme-toggle]")) {
      const next = dark() ? "light" : "dark";
      html.setAttribute("data-theme", next);
      say();
      try {
        localStorage.setItem("ever-theme", next);
      } catch (_) {
        // Private mode: the choice still applies to this page, it does not survive it.
      }
    } else if (at("[data-drawer-toggle]")) {
      event.preventDefault();
      drawer(!isOpen());
    } else if (at("[data-drawer-close]")) {
      event.preventDefault();
      drawer(false);
    } else if (isOpen() && at("#site-drawer :is(a[href],[data-si-open])")) {
      // What was chosen in it is what comes next: a page, or Ever SI, which takes the focus itself.
      drawer(false, !at("[data-si-open]"));
    }
  });
  // Escape closes the topmost thing: a list, a menu or the search over the drawer goes first, by its own hand.
  const over = () =>
    d.querySelector(".ever-sw-panel[data-state='open'],:popover-open,[data-search]");
  d.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || !isOpen() || event.defaultPrevented || over()) return;
    event.preventDefault();
    drawer(false);
  });
})();
