// SPDX-License-Identifier: Apache-2.0
import { For, Show, Suspense } from "solid-js";

import { EverNowWordmark } from "~/shell/ever-logo";
import { Chevron, DiscordGlyph, GitHubGlyph, ThemeGlyph, UsFlag } from "~/shell/glyphs";
import { Icon } from "~/shell/icons";
import { Launcher } from "~/shell/launcher";
import { DISCORD, GITHUB } from "~/shell/links";
import { headerItems, initialOf, signInHref, tabsOf, tocOf } from "~/shell/nav";

export type Who = { readonly email: string; readonly handle: string | null };

/**
 * The website's top: the "in public" strip, the bar and, on the pages that have one, the row under
 * it. The frame every Ever website has (ruling D128): no side column on any page.
 *
 * Everything here works with no script. The menus open on hover and on focus, the drawer on
 * `:target`, search is a link to `/search`; `shell.js` and `search-boot.js` only make them better.
 */
export function SiteHeader(props: {
  readonly path: string;
  readonly search: string;
  /** Who is signed in. Read inside `<Suspense>` only, so the bar never waits for it. */
  readonly who: () => Who | null | undefined;
}) {
  const items = () => headerItems(props.path, props.search);
  const signIn = () => signInHref(props.path, props.search);
  return (
    <>
      <p class="site-strip">
        <span class="site-strip-dot" aria-hidden="true" />
        <span>
          We're building Ever Now in public.
          <span class="site-strip-more">
            {" "}
            Some things may be incomplete, missing, or broken while we keep improving it.
          </span>
        </span>
      </p>
      <header class="site-head" id="site-head">
        <div class="site-bar">
          {/*
            The logo, drawn like every Ever product's (docs/brand/ever-logo-lockup.md): the figure,
            8px, "ever®" and the product word. Two controls, as on every Ever site: the FIGURE opens
            the list of Ever's other products, the WORDMARK leads to this product's front page.
          */}
          <div class="lockup">
            <Launcher place="site" />
            <a class="brand-word" href="/" aria-label="Ever Now home">
              <EverNowWordmark />
            </a>
          </div>
          <nav class="site-menu" aria-label="Sections">
            <For each={items()}>
              {(item) => (
                <div class="navitem">
                  <a
                    class="nav-flat"
                    href={item.href}
                    aria-current={item.current ? "page" : undefined}
                  >
                    {item.label}
                    <Show when={item.menu.length > 0}>
                      <Chevron />
                    </Show>
                  </a>
                  <Show when={item.menu.length > 0}>
                    <div class="dropdown">
                      <For each={item.menu}>
                        {(row) => (
                          <a
                            class="menu-row"
                            href={row.href}
                            aria-current={row.current ? "page" : undefined}
                          >
                            {row.label}
                          </a>
                        )}
                      </For>
                    </div>
                  </Show>
                </div>
              )}
            </For>
          </nav>
          <div class="nav-right">
            <a class="nav-icon" href="/search" aria-label="Search" data-search-open>
              <Icon name="search" size={18} />
            </a>
            <a
              class="nav-icon wide-only"
              href={GITHUB}
              aria-label="Ever Now on GitHub"
              rel="noopener noreferrer"
              target="_blank"
            >
              <GitHubGlyph />
            </a>
            <a
              class="nav-icon wide-only"
              href={DISCORD}
              aria-label="Ever on Discord"
              rel="noopener noreferrer"
              target="_blank"
            >
              <DiscordGlyph />
            </a>
            <ThemeToggle />
            <div class="navitem lang wide-only">
              <button type="button" class="nav-flat lang-btn" aria-label="Select language">
                <UsFlag /> <Chevron />
              </button>
              <div class="dropdown dropdown-end">
                <a class="menu-row" href="/" aria-current="true">
                  <UsFlag /> English
                </a>
                <div class="menu-row menu-row-soon">
                  Español <span class="dd-soon">Soon</span>
                </div>
                <div class="menu-row menu-row-soon">
                  Deutsch <span class="dd-soon">Soon</span>
                </div>
              </div>
            </div>
            {/*
              The reserved session slot. Only this part of the bar waits for the session: a
              signed-out visitor's first byte already carries "Sign in".
            */}
            <div class="site-session">
              <Suspense fallback={<SignIn href={signIn()} />}>
                <Show when={props.who()} fallback={<SignIn href={signIn()} />}>
                  {(who) => (
                    <a
                      class="pill pill-line who"
                      href="/dashboard"
                      rel="external"
                      aria-label={`Dashboard, signed in as ${who().email}`}
                    >
                      <span
                        class="avatar"
                        aria-hidden="true"
                        data-initial={initialOf(who().email)}
                      />
                      <span class="who-word">Dashboard</span>
                    </a>
                  )}
                </Show>
              </Suspense>
            </div>
            <a class="pill getstarted" href="/start">
              Get Started
            </a>
            <a
              class="nav-icon bar-btn"
              href="#site-drawer"
              data-drawer-toggle
              aria-label="Menu"
              aria-controls="site-drawer"
              aria-expanded="false"
            >
              <Icon name="menu" />
            </a>
          </div>
        </div>
        {/*
          The phone's menu, and the page's one navigation called "Site": every page the header's
          menus lead to, since a phone has no hover to open them with.
        */}
        <div class="site-drawer" id="site-drawer">
          <nav class="site-nav" aria-label="Site">
            <For each={items()}>
              {(item) => (
                <div class="drawer-part">
                  <a
                    class="drawer-head"
                    href={item.href}
                    aria-current={item.current ? "page" : undefined}
                  >
                    {item.label}
                  </a>
                  <For each={item.menu}>
                    {(row) => (
                      <a href={row.href} aria-current={row.current ? "page" : undefined}>
                        {row.label}
                      </a>
                    )}
                  </For>
                </div>
              )}
            </For>
          </nav>
          <div class="drawer-links">
            {/* A phone's bar has no room for it, so it is here. */}
            <Suspense fallback={<a href={signIn()}>Sign in</a>}>
              <Show when={!props.who()}>
                <a href={signIn()}>Sign in</a>
              </Show>
            </Suspense>
            <a href={GITHUB} rel="noopener">
              <GitHubGlyph /> GitHub
            </a>
            <a href={DISCORD} rel="noopener">
              <DiscordGlyph /> Discord
            </a>
            <ThemeToggle words />
            <span class="drawer-lang">
              <UsFlag /> English
            </span>
          </div>
          <a class="drawer-close" href="#site-head" data-drawer-close>
            Close menu
          </a>
        </div>
      </header>
      <PageRow path={props.path} search={props.search} />
    </>
  );
}

function SignIn(props: { readonly href: string }) {
  return (
    <a class="pill pill-line session-in" href={props.href}>
      Sign in
    </a>
  );
}

/** Dark or light, on both shells. Hidden without a script: a control that does nothing is worse. */
export function ThemeToggle(props: { readonly words?: boolean }) {
  return (
    <button
      type="button"
      class={props.words ? "theme-toggle drawer-theme" : "nav-icon theme-toggle"}
      data-theme-toggle
      aria-pressed="false"
      aria-label={
        props.words ? "Theme: switch between dark and light" : "Switch between dark and light"
      }
      title="Switch between dark and light"
    >
      <ThemeGlyph />
      {props.words ? "Theme" : null}
    </button>
  );
}

/**
 * The row under the bar: the pages beside this one, and the sections of this one. It is what the
 * left column used to carry (ruling 3's table of contents included), given the page's width back.
 * It stays in view while a long document scrolls, and is not there on a page that has neither.
 *
 * `<details>` and links, so it is complete without a script; `toc.js` marks the section being read
 * and closes the list after a choice.
 */
function PageRow(props: { readonly path: string; readonly search: string }) {
  const tabs = () => tabsOf(props.path, props.search);
  const toc = () => tocOf(props.path);
  return (
    <Show when={tabs().length > 0 || toc().length > 0}>
      <div class="page-row">
        <div class="page-row-in">
          <Show when={tabs().length > 0}>
            <nav class="page-tabs" aria-label="In this section">
              <For each={tabs()}>
                {(tab) => (
                  <a href={tab.href} aria-current={tab.current ? "page" : undefined}>
                    {tab.label}
                  </a>
                )}
              </For>
            </nav>
          </Show>
          <Show when={toc().length > 0}>
            <details class="page-toc">
              <summary>
                On this page
                <Chevron />
              </summary>
              <nav class="page-toc-list" aria-label="On this page">
                <For each={toc()}>
                  {(item) => (
                    <a href={item.href} data-toc>
                      {item.label}
                    </a>
                  )}
                </For>
              </nav>
            </details>
          </Show>
        </div>
      </div>
    </Show>
  );
}
