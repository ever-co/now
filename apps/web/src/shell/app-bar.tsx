// SPDX-License-Identifier: Apache-2.0
import { isServer } from "solid-js/web";
import { Icon } from "~/shell/icons";
import { Launcher } from "~/shell/launcher";
import { appTitle } from "~/shell/nav";
import { ThemeToggle } from "~/shell/site-header";

/**
 * The bar over the app's page: what this page is on the left, what helps with it on the right. On
 * a phone it also carries the menu button, since the sidebar is a drawer there.
 */
export function AppBar(props: { readonly path: string; readonly search: string }) {
  return (
    <header class="app-bar" id="site-head">
      <a
        class="nav-icon phone-only"
        href="#site-drawer"
        data-drawer-toggle
        aria-label="Menu"
        aria-controls="site-drawer"
        aria-expanded="false"
      >
        <Icon name="menu" />
      </a>
      <button
        type="button"
        class="nav-icon desk-only"
        data-side-toggle
        disabled={isServer || !document.documentElement.hasAttribute("data-app-ready")}
        aria-controls="site-drawer"
        aria-expanded="true"
        aria-label="Collapse or expand the sidebar"
        title="Collapse or expand the sidebar"
      >
        <Icon name="panel" size={18} />
      </button>
      {/* Drawn only where the person put it here (Preferences); see app-shell.css. */}
      <Launcher place="header" />
      <p class="app-title">{appTitle(props.path, props.search)}</p>
      <div class="app-bar-end">
        <a
          class="nav-icon phone-only"
          href="/search"
          rel="external"
          aria-label="Search"
          data-search-open
        >
          <Icon name="search" size={18} />
        </a>
        <a class="nav-icon" href="/docs" rel="external" aria-label="Help" title="Help">
          <Icon name="help" size={18} />
        </a>
        <ThemeToggle />
      </div>
    </header>
  );
}
