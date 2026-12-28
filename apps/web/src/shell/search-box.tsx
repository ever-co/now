// SPDX-License-Identifier: Apache-2.0
import { Icon } from "~/shell/icons";

/**
 * Search, for both shells: one field over the page, opened by the search icon, by the sidebar's
 * search row, by "/" and by Ctrl/Cmd+K. `search-boot.js` opens it, `search.js` adds the
 * suggestions and the commands. With no script it is never opened: the icons are links to
 * `/search`, which has the same field on the page.
 */
export function SearchBox() {
  return (
    <>
      <search class="site-search" id="site-search" aria-label="Search Ever Now">
        <form class="site-search-form" action="/search" method="get">
          <Icon name="search" size={18} />
          <label class="sr-only" for="site-q">
            Search sellers and tags, or type / for commands
          </label>
          <input
            id="site-q"
            class="site-q"
            name="q"
            type="search"
            placeholder="Search sellers and tags, or type / for commands"
            autocomplete="off"
            spellcheck="false"
            maxlength="64"
            enterkeyhint="search"
          />
          <button
            type="button"
            class="site-search-close"
            data-search-close
            aria-label="Close search"
          >
            <Icon name="close" size={16} />
          </button>
        </form>
      </search>
      <script src="/search-boot.js" defer />
    </>
  );
}
