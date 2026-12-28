// SPDX-License-Identifier: Apache-2.0
/**
 * The app's door onto `../handle-pages.mjs`: the `/@{handle}` address form and the
 * `EVER_NOW_BARE_HANDLE_PAGES` switch. A re-export rather than a copy, for the reason
 * `./site-origin.ts` gives — `serve.mjs` reads the same module at runtime, and the route and the
 * server must not be able to disagree about which address is a page.
 */

export {
  BARE_PAGES_VAR,
  barePagesOn,
  caseFold,
  markdownHandle,
  pageAddress,
  pageHandleIn,
  parseBarePages,
} from "../handle-pages.mjs";
