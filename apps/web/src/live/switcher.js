// SPDX-License-Identifier: Apache-2.0
/**
 * The Ever app launcher's behaviour: `@ever-co/ui`'s own, mounted on the button the server drew
 * (`~/shell/launcher`). Fetched by `shell.js` at the first sign of a person on the page;
 * bundled by `tools/build-switcher.mjs` with the shared catalog, so the list, its order and its
 * words are the ones every Ever site and app shows.
 *
 * On the website it leads to the other products' sites and plays the shared first-visit hint; in
 * the app it leads to the other apps, honours what the person hid, pinned and moved, and sits
 * where they put it: in the sidebar, in the top bar, or as a rail of its own at the left edge
 * (Preferences). The place is also a word on `html[data-frame]`, so the next page is laid out for
 * it before it paints.
 */
import { createPrefsSession } from "@ever-co/ui/app-switcher";
import { mountRail, mountSwitcher } from "@ever-co/ui/app-switcher/dom";
import { EVER_APPS } from "@ever-co/ui/catalog";

const html = document.documentElement;
const host = location.hostname;
const environment = host.startsWith("now-stage.")
  ? "stage"
  : host === "now.ever.co"
    ? "prod"
    : "dev";
const SETTINGS = "/dashboard/preferences";
const base = { apps: EVER_APPS, current: "now", environment };

const mounted = new Map();
let session;

const appOptions = () => ({
  ...base,
  settingsHref: SETTINGS,
  prefs: session.snapshot().prefs,
});

/** The stored place, written where the stylesheet and the next page's first paint read it. */
const settle = () => {
  const { placement } = session.snapshot().prefs;
  const words = (html.dataset.frame || "").split(" ").filter((w) => w && !/^launcher-/.test(w));
  if (placement === "header" || placement === "rail") words.push(`launcher-${placement}`);
  const next = words.join(" ");
  if (next === (html.dataset.frame || "") || !matchMedia("(min-width: 64em)").matches) return;
  html.dataset.frame = next;
  try {
    localStorage.setItem("ever-frame", next);
  } catch (_) {
    // Not kept, and still right on this page.
  }
};

const refresh = () => {
  if (session) settle();
  for (const [node, handle] of mounted) {
    if (node.isConnected) continue;
    handle.destroy();
    mounted.delete(node);
  }
  for (const node of document.querySelectorAll("[data-launcher]")) {
    const place = node.dataset.launcher;
    const site = place === "site";
    if (!site) startSession();
    const options = site
      ? { ...base, context: "site", introDeferWhile: ".cookie-notice" }
      : { ...appOptions(), context: "app" };
    if (mounted.has(node)) {
      if (!site) mounted.get(node).update(options);
    } else mounted.set(node, mountSwitcher(node, { ...options, idPrefix: `ever-sw-${place}` }));
  }
  const rail = document.querySelector("[data-launcher-rail]");
  if (rail && /launcher-rail/.test(html.dataset.frame)) {
    if (mounted.has(rail)) mounted.get(rail).update(appOptions());
    else mounted.set(rail, mountRail(rail, appOptions()));
  }
};

function startSession() {
  if (session) return;
  // One set per browser, kept in this browser: Ever Now has no place on its server for it yet.
  session = createPrefsSession();
  session.subscribe(() => refresh());
  session.load();
}

refresh();
// The preferences page changes the set in place, and the router can swap the whole frame: both
// say so with this event or by putting an unmounted launcher under the pointer.
addEventListener("ever-launcher", () => {
  // A new session rather than a second `load()`: without a server behind it, a session of
  // @ever-co/ui 0.2.3 answers every later `load()` with what the first one read.
  session?.dispose();
  session = undefined;
  startSession();
  refresh();
});
for (const type of ["pointerover", "focusin"]) {
  document.addEventListener(type, (event) => {
    const node = event.target.closest?.("[data-launcher]");
    if (node && !mounted.has(node)) refresh();
  });
}
