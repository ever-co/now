// SPDX-License-Identifier: Apache-2.0
import { createAsync, query } from "@solidjs/router";
import { For, type JSX, Show, Suspense } from "solid-js";
import { getRequestEvent, isServer, useAssets } from "solid-js/web";

import type { WorkspaceSummary } from "~/dashboard/workspace";
import { Icon, type IconName } from "~/shell/icons";
import { Launcher } from "~/shell/launcher";
import { appNav, initialOf } from "~/shell/nav";
import type { Who } from "~/shell/site-header";
import { profilePath } from "~/site-origin";

import sheet from "./app-shell.css?url";

/**
 * The app's sidebar, for a signed-in person: the one every Ever app has (ruling D128). From the
 * top: the app launcher and the switcher between the person's own account and their workspaces;
 * search and the "+" menu; the pages; the person.
 *
 * Its three menus are native popovers, opened by `popovertarget`, so they work before any script
 * has arrived and close on Escape and on a press outside by the browser's own rules. On a phone
 * the whole sidebar is the drawer the top bar's menu button opens (`#site-drawer`).
 */

/** The workspaces the person belongs to. Asked for only inside the app, and only when signed in. */
const shellWorkspaces = query(async (): Promise<readonly WorkspaceSummary[]> => {
  "use server";
  const { myWorkspaces } = await import("~/server/workspace");
  return (await myWorkspaces())?.workspaces ?? [];
}, "shell-workspaces");

/** The requests that have already put the app's stylesheet in their document head. */
const sheetSent = new WeakSet<object>();

/**
 * The app shell's stylesheet and script, which only a signed-in page carries (D105's rule about
 * the assistant's weight, kept for the whole app frame). Part of the document, once per request
 * however often the tree renders; the browser never adds them, because the app never appears
 * without a page load (`~/shell/doors`).
 */
function AppAssets() {
  if (isServer) {
    const event = getRequestEvent();
    if (event && !sheetSent.has(event)) {
      sheetSent.add(event);
      useAssets(() => <link href={sheet} rel="stylesheet" />);
    }
  }
  return <script src="/app-shell.js" defer />;
}

export function AppSide(props: {
  readonly path: string;
  readonly search: string;
  readonly who: Who;
  /** The sign-out form's action, owned by the root (`app.tsx`). */
  readonly signOut: JSX.FormHTMLAttributes<HTMLFormElement>["action"];
}) {
  const workspaces = createAsync(() => shellWorkspaces(), { deferStream: true });
  const name = () => (props.who.handle ? `@${props.who.handle}` : props.who.email.split("@")[0]);
  // The workspace being looked at is in the address, like every other state (`?w=`, spec 034).
  const current = () => {
    if (!props.path.startsWith("/dashboard/workspace")) return undefined;
    const id = new URLSearchParams(props.search).get("w");
    const all = workspaces() ?? [];
    return all.find((workspace) => workspace.id === id) ?? all[0];
  };
  return (
    <>
      <AppAssets />
      {/* Filled by `switcher.js` when the person keeps the launcher in a rail of its own. */}
      <div class="app-rail" data-launcher-rail />
      <div class="app-side" id="site-drawer">
        <div class="side-head">
          <Launcher place="sidebar" />
          <button type="button" class="side-tile" popovertarget="side-accounts">
            <Suspense fallback={<TileFace name={name()} note="Your account" />}>
              <Show when={current()} fallback={<TileFace name={name()} note="Your account" />}>
                {(workspace) => <TileFace name={workspace().name} note="Workspace" />}
              </Show>
            </Suspense>
            <span class="sr-only">Switch account or workspace</span>
            <Icon name="updown" size={16} />
          </button>
          <div class="side-pop side-pop-top" id="side-accounts" popover="auto">
            <p class="side-pop-title">Your account</p>
            <PopRow href="/dashboard" icon="user" on={current() === undefined}>
              {name()}
            </PopRow>
            <Suspense>
              <Show when={(workspaces() ?? []).length > 0}>
                <p class="side-pop-title">Workspaces</p>
                <For each={workspaces()}>
                  {(workspace) => (
                    <PopRow
                      href={`/dashboard/workspace?w=${encodeURIComponent(workspace.id)}`}
                      icon="workspace"
                      on={current()?.id === workspace.id}
                    >
                      {workspace.name}
                    </PopRow>
                  )}
                </For>
              </Show>
            </Suspense>
            <hr />
            <PopRow href="/dashboard/workspace" icon="plus">
              Manage workspaces
            </PopRow>
          </div>
        </div>

        <div class="side-tools">
          <a class="side-search" href="/search" rel="external" data-search-open>
            <Icon name="search" size={16} />
            <span class="side-label">Search</span>
            <span class="side-label side-key" aria-hidden="true">
              Ctrl K
            </span>
          </a>
          <button type="button" class="side-new" popovertarget="side-create" aria-label="Create">
            <Icon name="plus" size={18} />
          </button>
          <div class="side-pop side-pop-tools" id="side-create" popover="auto">
            <PopRow href="/dashboard?view=sell" icon="sell">
              Sell a block of time
            </PopRow>
            <PopRow href="/dashboard?view=tags" icon="boards">
              Claim a rank
            </PopRow>
            <PopRow href="/sell#new-tag" icon="tags" reload>
              Start a new tag
            </PopRow>
          </div>
        </div>

        {/*
          Phones only: on a desktop the panel's own tab opens it. A button and not a link, because
          the panel is on this page.
        */}
        <button type="button" class="side-row side-si" data-si-open>
          <Icon name="si" />
          Ever SI
        </button>

        <nav class="side-nav" aria-label="Site">
          <For each={appNav(props.path, props.search)}>
            {(group) => (
              <div class="side-group">
                <Show when={group.title}>
                  <p class="side-title">{group.title}</p>
                </Show>
                <For each={group.items}>
                  {(item) => (
                    <a
                      class="side-row"
                      href={item.href}
                      title={item.label}
                      aria-current={item.current ? "page" : undefined}
                      // A page with no framework runtime is loaded, never swapped in: its own
                      // scripts run only on a page load (`AppNavItem.reload`).
                      rel={item.reload ? "external" : undefined}
                    >
                      <Icon name={item.icon} />
                      <span class="side-label">{item.label}</span>
                    </a>
                  )}
                </For>
              </div>
            )}
          </For>
        </nav>

        <div class="side-foot">
          <button type="button" class="side-tile" popovertarget="side-person">
            <span class="avatar" aria-hidden="true">
              {initialOf(props.who.email)}
            </span>
            <span class="side-tile-text side-label">
              <span class="side-tile-name">{name()}</span>
              <span class="side-tile-note">{props.who.email}</span>
            </span>
            <span class="sr-only">Your menu</span>
            <Icon name="updown" size={16} />
          </button>
          <div class="side-pop side-pop-foot" id="side-person" popover="auto">
            <p class="side-pop-title">{props.who.email}</p>
            <Show when={props.who.handle}>
              {(handle) => (
                <PopRow href={profilePath(handle())} icon="profile" reload>
                  Your page
                </PopRow>
              )}
            </Show>
            <PopRow href="/dashboard/settings" icon="settings">
              Settings
            </PopRow>
            <PopRow href="/dashboard/preferences" icon="preferences">
              Preferences
            </PopRow>
            <PopRow href="/docs" icon="help" reload>
              Help
            </PopRow>
            <hr />
            <form method="post" action={props.signOut} data-sign-out>
              <button type="submit" class="side-row">
                <Icon name="signout" />
                Sign out
              </button>
            </form>
          </div>
        </div>
        <a class="drawer-close" href="#site-head" data-drawer-close>
          Close menu
        </a>
      </div>
      <div class="drawer-backdrop" data-drawer-close />
    </>
  );
}

function TileFace(props: { readonly name: string | undefined; readonly note: string }) {
  return (
    <>
      <span class="side-tile-mark" aria-hidden="true">
        {(props.name ?? "").replace("@", "").charAt(0).toUpperCase()}
      </span>
      <span class="side-tile-text side-label">
        <span class="side-tile-name">{props.name}</span>
        <span class="side-tile-note">{props.note}</span>
      </span>
    </>
  );
}

function PopRow(props: {
  readonly href: string;
  readonly icon: IconName;
  readonly on?: boolean;
  readonly reload?: boolean;
  readonly children: JSX.Element;
}) {
  return (
    <a class="side-row" href={props.href} rel={props.reload ? "external" : undefined}>
      <Icon name={props.icon} />
      <span class="side-row-text">{props.children}</span>
      <Show when={props.on}>
        <Icon name="check" size={16} />
        <span class="sr-only">(current)</span>
      </Show>
    </a>
  );
}
