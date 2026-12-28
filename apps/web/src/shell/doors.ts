// SPDX-License-Identifier: Apache-2.0
import { isRuntimeFree } from "../routes-runtime";
import { isAppRoute } from "./nav";

/**
 * Whether going from one page to another must be a real page load rather than the router's swap.
 *
 * Two kinds of page cannot be swapped in. A runtime-free page is worked by plain scripts, and a
 * `<script>` the router creates never runs, so its prompt, its live board and its claim widget would
 * be drawings of themselves. And the two frames, the website and the app, are each worked by their
 * own script and styles, sent with the page that has them.
 *
 * What is left to the router is what it is for: moving inside the dashboard, and between the few
 * hydrated pages of the website.
 */
export function loadsAfresh(from: string, to: string): boolean {
  return isRuntimeFree(to) || isAppRoute(from) !== isAppRoute(to);
}
