// SPDX-License-Identifier: Apache-2.0
import "@ever-co/ui/app-switcher/settings.css";

import { Meta, Title } from "@solidjs/meta";
import { createAsync, query, type RouteDefinition } from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { createSignal, For, onCleanup, onMount, Show } from "solid-js";

import { resolveTheme, THEME_KEY, type ThemeChoice, themeChoice } from "~/shell/theme";

import "./dashboard.css";
import "./preferences.css";

/**
 * `/dashboard/preferences`: how Ever Now looks to this person, on this browser. Two things every
 * Ever app lets a person set (ruling D128): the theme, and the app launcher, meaning which of
 * Ever's apps it lists, in what order, and where it sits (the sidebar, the top bar, or a rail of
 * its own at the left edge).
 *
 * Nothing here is sent anywhere. Both live in this browser's storage and are applied before the
 * next page paints (`~/shell/theme`). The launcher's settings are the shared package's own block,
 * so they read and behave as they do in every other Ever app; it is fetched by this page alone.
 */

const loadSignedIn = query(async (): Promise<boolean> => {
  "use server";
  const { currentAccount } = await import("~/server/session");
  return (await currentAccount()) !== null;
}, "preferences-session");

export const route = { preload: () => loadSignedIn() } satisfies RouteDefinition;

const THEMES: readonly { readonly value: ThemeChoice; readonly label: string }[] = [
  { value: "dark", label: "Dark" },
  { value: "light", label: "Light" },
  { value: "system", label: "Same as this device" },
];

export default function PreferencesPage() {
  const signedIn = createAsync(() => loadSignedIn(), { deferStream: true });
  return (
    <main class="dash preferences">
      <Title>Preferences · Ever Now</Title>
      <Meta name="robots" content="noindex, nofollow" />
      <h1>Preferences</h1>
      <Show
        when={signedIn()}
        fallback={
          <section class="dash-panel">
            {/* The status every dashboard page answers a signed-out reader with. */}
            <HttpStatusCode code={401} />
            <h2>Sign in first</h2>
            <p class="dash-note">
              Preferences belong to the app you see when you are signed in.{" "}
              <a href="/login?next=/dashboard/preferences">Sign in</a>.
            </p>
          </section>
        }
      >
        <p class="dash-sub">Kept in this browser. Other devices keep their own.</p>
        <ThemePanel />
        <LauncherPanel />
      </Show>
    </main>
  );
}

function ThemePanel() {
  // Dark on the server and on the first client render, then what this browser holds: storage is
  // not readable while the page is hydrating, and guessing would make the two disagree.
  const [choice, setChoice] = createSignal<ThemeChoice>("dark");
  onMount(() => {
    try {
      setChoice(themeChoice(localStorage.getItem(THEME_KEY)));
    } catch {
      // Storage is blocked: dark is what the page shows, so dark is the truth.
    }
  });
  const choose = (next: ThemeChoice) => {
    setChoice(next);
    const prefersDark = matchMedia("(prefers-color-scheme: dark)").matches;
    document.documentElement.setAttribute("data-theme", resolveTheme(next, prefersDark));
    try {
      localStorage.setItem(THEME_KEY, next);
    } catch {
      // It holds for this page and is not kept.
    }
  };
  return (
    <section class="dash-panel" aria-labelledby="theme-title">
      <h2 id="theme-title">Theme</h2>
      <div class="theme-choices" role="radiogroup" aria-labelledby="theme-title">
        <For each={THEMES}>
          {(theme) => (
            <label class="theme-choice">
              <input
                type="radio"
                name="theme"
                value={theme.value}
                checked={choice() === theme.value}
                onChange={() => choose(theme.value)}
              />
              {theme.label}
            </label>
          )}
        </For>
      </div>
    </section>
  );
}

function LauncherPanel() {
  let host!: HTMLDivElement;
  onMount(() => {
    let dispose: (() => void) | undefined;
    let gone = false;
    onCleanup(() => {
      gone = true;
      dispose?.();
    });
    void Promise.all([
      import("@ever-co/ui/app-switcher"),
      import("@ever-co/ui/app-switcher/dom"),
      import("@ever-co/ui/catalog"),
    ]).then(([{ createPrefsSession }, { mountSettings }, { EVER_APPS }]) => {
      if (gone) return;
      const session = createPrefsSession();
      const options = () => ({
        apps: EVER_APPS,
        current: "now",
        prefs: session.snapshot().prefs,
        status: session.snapshot().status,
        placements: ["sidebar", "header", "rail"] as const,
        parts: ["placement", "list", "reset"] as const,
        // `switcher.js` holds a set of its own: told, it reads this one and moves the launcher.
        onChange: (change: Parameters<typeof session.update>[0]) => {
          void session.update(change).then(() => dispatchEvent(new Event("ever-launcher")));
        },
        onReset: () => {
          void session.reset().then(() => dispatchEvent(new Event("ever-launcher")));
        },
      });
      const handle = mountSettings(host, options());
      const stop = session.subscribe(() => handle.update(options()));
      void session.load();
      dispose = () => {
        stop();
        session.dispose();
        handle.destroy();
      };
    });
  });
  return (
    <section class="dash-panel" aria-labelledby="launcher-title">
      <h2 id="launcher-title">Ever apps</h2>
      <p class="dash-note">The turning Ever figure opens this list, on every page of Ever Now.</p>
      <div class="launcher-settings" ref={host} />
    </section>
  );
}
