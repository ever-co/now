// SPDX-License-Identifier: Apache-2.0
/** What the two shell specs share: how a response is read for the app frame (ruling D128). */
import { appSelectorsIn } from "../app-shell-selectors.mjs";

/**
 * Every trace of the app frame a response carries, read off its RAW HTML, one sentence each.
 *
 * It reads the response rather than the DOM because two of the things a signed-out page must not
 * have are not DOM facts at all: the frame's stylesheet is inlined into a `<style>`, and a sheet that
 * shipped as a `<link>` instead would be a request no locator can see. A sentence per trace, rather
 * than a count, so a red run says what came back. What a rule of the frame is, `app-shell-selectors.mjs`
 * defines for this gate, the build gate and the CSSOM gate alike.
 */
export function frameTracesIn(html: string): string[] {
  const traces: string[] = [];
  if (/<aside\b[^>]*\baria-label="Ever SI"/.test(html)) traces.push("the Ever SI landmark");
  if (/\bid="si-text"/.test(html)) traces.push("Ever SI's input");
  if (/\bdata-si-open\b/.test(html)) traces.push("a control that opens Ever SI");
  if (/\bclass="app-side"/.test(html)) traces.push("the sidebar");
  if (/\bsrc="\/app-shell\.js"/.test(html)) traces.push("the app's script");
  const rules = new Set(frameStyles(html).flatMap((css) => appSelectorsIn(css)));
  if (rules.size > 0) {
    traces.push(`${rules.size} selector(s) of the app in the inlined CSS, e.g. ${[...rules][0]}`);
  }
  if (/<link\b[^>]*\bhref="[^"]*\/app-shell-[^"]*\.css"/.test(html)) {
    traces.push("a <link> to the app's stylesheet");
  }
  return traces;
}

/** The inlined `<style>` blocks in this HTML that carry the app frame's rules. */
export function frameStyles(html: string): string[] {
  return [...html.matchAll(/<style\b[^>]*>([\s\S]*?)<\/style>/g)]
    .map((match) => match[1] ?? "")
    .filter((css) => appSelectorsIn(css).length > 0);
}
