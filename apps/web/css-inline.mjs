// SPDX-License-Identifier: Apache-2.0
/**
 * The rule AND the rewrite that decide whether a built stylesheet is inlined into every HTML
 * response.
 *
 * It lives in its own module because it has **two** callers that must never disagree:
 *
 *  - `serve.mjs`, which applies it at request time, and
 *  - `tools/check-css-inline.mjs`, which applies it at build time and fails the push.
 *
 * A checker holding its own copy of the ceiling is a checker that can pass while the server
 * silently declines to inline — which is exactly the failure this file exists to make
 * impossible. The number is written once, here.
 *
 * ## Why the MATCHER lives here too, and not as a regex in `serve.mjs`
 *
 * Gating the ceiling does not gate the rewrite. A `serve.mjs` that finds its stylesheets with
 *
 * ```js
 * /<link href="(\/_build\/assets\/[^"]+\.css)" rel="stylesheet"[^>]*>/g
 * ```
 *
 * which demands `href` **before** `rel`, double quotes, and one exact asset directory. Every one
 * of those is a property of today's bundler output, not of HTML: `<link rel="stylesheet"
 * href="…">` is the more common spelling, and the attribute order in a Vite build is an
 * implementation detail that has no reason to hold across an upgrade. When it stops holding, the
 * regex matches nothing, every page silently returns to a render-blocking request — and **both
 * gates stay green**, because the size gate only ever looked at the size of a file on disk.
 *
 * That is the same site-wide silent regression stray dev-toolbar CSS causes (below), reached by a
 * different road: the size gate proves the *precondition* (the sheet is small enough to inline),
 * never the *outcome* (the response actually inlined it). So the rewrite is a named, tested
 * function here, the parse is attribute-order- and quote-agnostic, and `ssr-check.mjs` asserts the
 * outcome on the real served bytes.
 *
 * ## Why there is a ceiling at all
 *
 * Inlining buys one thing: it deletes a render-blocking round trip before first paint. On a
 * simulated mobile connection that round trip is worth more than the bytes it saves. But the
 * trade inverts: the stylesheet is
 * copied into EVERY HTML response, uncached, so a large enough sheet costs more in repeated
 * document bytes than the single request it removes.
 *
 * ## Why it needs a gate
 *
 * The threshold is easy to cross by accident. SolidStart's dev-toolbar CSS is imported as a
 * module side effect behind a dead `import.meta.env.DEV` branch; left in, ~17 KB of
 * `[data-start-*]` rules reach the production sheet, take it to ~48 KB, and **every page
 * silently goes back to a render-blocking `<link>`** — with no error, no warning and no failing
 * check; only a Lighthouse trace shows it. `dropDevToolbarCss` in `vite.config.ts` removes that
 * cause; it does not stop the next one.
 *
 * So: the server says out loud when it declines, and `check-css-inline.mjs` refuses the push.
 * Both ask this module.
 */

/**
 * The ceiling, in BYTES of UTF-8 — not in JavaScript string length.
 *
 * `readFileSync(f, "utf8").length` counts UTF-16 code units, and what actually goes into the
 * response is UTF-8 bytes. Today's sheet is pure ASCII so the two agree exactly; one
 * `content: "→"` rule and they stop agreeing, in the direction that judges an over-budget sheet
 * to be under budget. Measuring the thing that is actually spent costs one function call.
 *
 * ## 34 KB rather than 32 KB, with the measurement that justifies it
 *
 * Three shell elements — the sidebar's own collapse row, the big footer lockup and the cookie
 * notice — are SHELL, on every page, so none of them can be split into a route stylesheet. They
 * take the main sheet from **32,759 B to 33,717 B**. Without them a 32 KB ceiling has **nine
 * bytes** of headroom, so this is not a sheet that grew carelessly; it is a sheet with no room for
 * the next feature of any size.
 *
 * The alternative to raising it is not "a smaller sheet". It is `serve.mjs` declining to inline,
 * which puts a render-blocking `<link>` in front of first paint on **every page on the site** —
 * the exact regression this module exists to make visible.
 *
 * What the extra bytes actually cost, measured on the built asset rather than reasoned about:
 *
 * | | raw | gzip -9 | brotli |
 * |---|---|---|---|
 * | before | 32,759 B | 7,296 B | 6,561 B |
 * | after | 33,717 B | 7,477 B | 6,725 B |
 * | delta | +958 B | **+181 B** | +164 B |
 *
 * BOTH rows are measured, and measured the same way: `pnpm --filter @ever-now/web build`, then
 * the emitted `entry-client-*.css` read off disk. "Before" is that build without the three
 * elements' rules in `apps/web/src/app.css`; nothing else touches the inlined sheet, so the delta
 * is theirs alone.
 *
 * Measured with the notice's phone z-index and its three-line copy in place. A measurement table
 * that no longer describes the artefact is the same defect as a comment that no longer describes
 * the code.
 *
 * So the repeated-document cost this ceiling exists to bound rises by ~181 B per HTML response
 * over the wire, against a saved round trip before first paint. On a simulated mobile connection
 * that round trip is worth far more than 181 B, which is the trade the module doc above describes
 * — it has not inverted at this size.
 *
 * 34 KB rather than a round 40: this leaves 1,099 B of headroom, which is deliberately not much.
 * The next feature that does not fit should **split page-only rules into a route stylesheet**
 * (`checkout.css`, `tags.css`, `dashboard.css` are the pattern) rather than raise this again.
 * There is no easy split left to take today — `app.css` contains **zero** top-level rule blocks
 * whose selectors are all `.dash-*`, and the `.board-*`, `.claim-*` and `.market-*` families it
 * does hold are each used by two routes with two different route sheets, so moving them means
 * duplicating them or inventing a third shared sheet. That is a refactor with its own risk (an
 * unstyled page is silent), not a byte trim.
 *
 * ## The app frame's rules are not in the entry sheet, and the ceiling did not move
 *
 * D105 gives Ever SI to signed-in accounts only and rules that a signed-out page carries none of its
 * weight, stylesheet bytes included; D128 says the same of the whole app frame. So the sidebar, the
 * panel and the page's bar are in `src/shell/app-shell.css`, which only a signed-in page of the app
 * is given (see `src/app.tsx`). That is the split the paragraph above could not find: not a route
 * family, but an audience. `tools/check-css-inline.mjs` prints every sheet's size and headroom.
 *
 * It also refuses any selector that reaches for the frame in every sheet but the frame's own, on the
 * source and on the build. A page may say how IT looks inside the app, in one form
 * (`app-shell-selectors.mjs`).
 */
export const CSS_INLINE_MAX_BYTES = 34 * 1024;

/**
 * How many bytes this stylesheet would add to every HTML response.
 *
 * @param {string} css
 * @returns {number}
 */
export function cssBytes(css) {
  return Buffer.byteLength(css, "utf8");
}

/**
 * Whether a stylesheet of this size is inlined, and the sentence to say when it is not.
 *
 * Returns `{ inline, bytes, reason }`. `reason` is `null` when it fits — a caller that prints
 * it unconditionally would be printing "everything is fine" on every asset of every build.
 *
 * @param {string} css
 * @param {string} label how to name this sheet to a human — a filename, usually
 */
export function inlineDecision(css, label) {
  const bytes = cssBytes(css);
  if (bytes <= CSS_INLINE_MAX_BYTES) return { inline: true, bytes, reason: null };
  return {
    inline: false,
    bytes,
    reason:
      `${label} is ${bytes} B, over the ${CSS_INLINE_MAX_BYTES} B inline ceiling by ` +
      `${bytes - CSS_INLINE_MAX_BYTES} B, so it stays a render-blocking <link> on every page ` +
      `that loads it. Split page-only rules into a route stylesheet (see checkout.css, ` +
      `tags.css, dashboard.css) or raise CSS_INLINE_MAX_BYTES in apps/web/css-inline.mjs with ` +
      `a measurement that justifies it.`,
  };
}

/** Every `<link …>` in a document, whole tags, in source order. */
const LINK_TAG = /<link\b[^>]*>/gi;

/**
 * One attribute of one tag — `"…"`, `'…'` and bare `…` all spelled the same way out here.
 *
 * @param {string} tag
 * @param {string} name
 * @returns {string | null} the value, or `null` when the attribute is absent
 */
function attr(tag, name) {
  const match = new RegExp(`\\b${name}\\s*=\\s*("([^"]*)"|'([^']*)'|([^\\s"'\`=<>]+))`, "i").exec(
    tag,
  );
  if (!match) return null;
  return match[2] ?? match[3] ?? match[4] ?? "";
}

/** Is this tag a `rel="stylesheet"` link? `rel` is a space-separated token set, case-insensitive. */
function isStylesheet(tag) {
  const rel = attr(tag, "rel");
  // `=== true` rather than a bare optional chain: without it a missing `rel` answers `undefined`,
  // and this predicate is documented — and used by `renderBlockingStylesheets` — as a boolean.
  return rel?.trim().toLowerCase().split(/\s+/).includes("stylesheet") === true;
}

/**
 * Does this stylesheet block the first paint?
 *
 * `media="print"` (and any other non-matching query) does not — the browser fetches it at low
 * priority and paints without it. Only a sheet that applies to the screen is worth inlining, and
 * only one of those is a finding when it survives.
 */
function isRenderBlocking(tag) {
  const media = (attr(tag, "media") ?? "all").trim().toLowerCase();
  return attr(tag, "disabled") === null && (media === "" || media === "all" || media === "screen");
}

/**
 * The stylesheet links a document still has to fetch before it can paint.
 *
 * This is the OUTCOME half of the CSS story, and the half no other gate looks at. Applied to the
 * bytes a real request returned, an empty list is the only proof that inlining actually happened —
 * the size of the file on disk proves only that it *could* have.
 *
 * @param {string} html
 * @returns {string[]} the `href` of each render-blocking stylesheet, in source order
 */
export function renderBlockingStylesheets(html) {
  return (html.match(LINK_TAG) ?? [])
    .filter((tag) => isStylesheet(tag) && isRenderBlocking(tag))
    .map((tag) => attr(tag, "href") ?? "");
}

/**
 * Replace every same-origin `<link rel="stylesheet">` with the stylesheet itself.
 *
 * `load(href)` returns the CSS to inline, or `null` to leave the tag alone — which is how the
 * ceiling gets enforced (`serve.mjs` passes a loader that applies `inlineDecision` and says so out
 * loud when it declines) and how a missing file stays harmless.
 *
 * Deliberate properties, each of which a regex over the markup gets wrong or right only by luck:
 *
 * - **Attribute order and quoting do not matter.** `href` first, `rel` first, single quotes, extra
 *   attributes, `<LINK REL=STYLESHEET>` — all the same link.
 * - **The asset directory does not matter.** Any same-origin path is a candidate; `load` decides.
 *   Pinning `/_build/assets/` in a pattern is how a bundler upgrade turns inlining off in silence.
 * - **Cross-origin sheets are left alone.** An `https://…` href is somebody's deliberate external
 *   dependency, not a build asset this server can read off disk.
 * - **`media` is preserved.** Inlining `media="print"` as a bare `<style>` would apply a print
 *   sheet to the screen — a rewrite that changes what the page looks like is not an optimisation.
 *
 * @param {string} html
 * @param {(href: string) => string | null} load
 * @returns {{ html: string, inlined: string[], left: string[] }}
 */
export function inlineStylesheets(html, load) {
  const inlined = [];
  const left = [];
  const out = html.replace(LINK_TAG, (tag) => {
    if (!isStylesheet(tag)) return tag;
    const href = attr(tag, "href");
    // Same-origin only: a path, not a URL and not a protocol-relative `//host/…`.
    if (href === null || !href.startsWith("/") || href.startsWith("//")) {
      if (isRenderBlocking(tag)) left.push(href ?? "");
      return tag;
    }
    const css = load(href);
    if (css === null) {
      if (isRenderBlocking(tag)) left.push(href);
      return tag;
    }
    inlined.push(href);
    const media = attr(tag, "media");
    return media === null || media.trim() === "" || media.trim().toLowerCase() === "all"
      ? `<style>${css}</style>`
      : `<style media="${media}">${css}</style>`;
  });
  return { html: out, inlined, left };
}
