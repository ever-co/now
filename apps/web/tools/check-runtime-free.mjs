#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Asserts that a runtime-free route really omits the framework — in the served HTML.
 *
 * The unit tests prove the predicate is right. They cannot prove the shell *calls* it: a correct
 * predicate nobody consults passes every unit test while the page ships 30 KB anyway. So this
 * fetches real responses and reads the `<script src>` list, which is the only place the guarantee
 * is actually observable.
 *
 * ## Why it fetches two URLs
 *
 * Asserting an absence needs a known-dirty control, or it passes for the wrong reason — a typo in
 * the URL, a 500, an empty body and "no runtime found" all look identical. So every run also
 * fetches a route that is *not* classified runtime-free and requires the runtime to be present
 * there. If the control ever stops finding it, this check is measuring nothing and says so.
 *
 * Usage: node tools/check-runtime-free.mjs http://127.0.0.1:3000 [/tag/some-claimed-tag]
 */
const base = (process.argv[2] ?? "http://127.0.0.1:3000").replace(/\/$/, "");

/**
 * A route the classification says may omit the runtime.
 *
 * The default is the measured corpus's tag (`tools/measure.mjs` seeds `tag-000000` … through
 * `tag-001999`), which is what CI runs against. It is overridable because the two checks below
 * the absence one — "loads the live patcher", "is server-rendered" — need the board to HAVE
 * ROWS, and a tag nobody has claimed today is a 404 with none. Against a smaller corpus the
 * hard-coded name made this script fail for the corpus's reason rather than the build's, which
 * is a check reporting on the wrong thing. Pass a claimed tag and it reports on the build.
 */
const RUNTIME_FREE = process.argv[3] ?? "/tag/tag-000000";
/** A route it does not — the control. Unlisted paths hydrate by default, so a 404 qualifies. */
const HYDRATING = "/__not-a-route__";

/** Matches the SolidStart client entry and the framework chunks it pulls in. */
const RUNTIME = /<script[^>]+src="([^"]*(?:entry-client|_build\/assets\/(?:client|web))[^"]*)"/gi;

const red = (s) => `\x1b[31m${s}\x1b[0m`;
const green = (s) => `\x1b[32m${s}\x1b[0m`;

async function fetchHtml(path) {
  const response = await fetch(`${base}${path}`, { headers: { Accept: "text/html" } });
  const body = await response.text();
  if (!body) throw new Error(`${path} returned an empty body (status ${response.status})`);
  return { status: response.status, body };
}

function runtimeScripts(html) {
  return [...html.matchAll(RUNTIME)].map((match) => match[1]);
}

const failures = [];

// ── The control runs FIRST, deliberately ─────────────────────────────────────
// If the runtime cannot be found even where it must be, nothing below this line means anything,
// and reporting that is more useful than reporting a pass.
const control = await fetchHtml(HYDRATING);
const controlScripts = runtimeScripts(control.body);
if (controlScripts.length === 0) {
  failures.push(
    `CONTROL FAILED: ${HYDRATING} contains no framework runtime either.\n` +
      "  This check cannot detect its absence, so its pass would be meaningless.\n" +
      "  Either the route now omits the runtime (a classification bug) or the pattern this\n" +
      "  script matches on has changed with the build output.",
  );
} else {
  console.log(
    `${green("✓")} control: ${HYDRATING} ships the runtime (${controlScripts.length} script(s))`,
  );
}

// ── The claim ────────────────────────────────────────────────────────────────
const page = await fetchHtml(RUNTIME_FREE);
const pageScripts = runtimeScripts(page.body);
if (pageScripts.length > 0) {
  failures.push(
    `${RUNTIME_FREE} still ships the framework runtime:\n` +
      pageScripts.map((s) => `    ${s}`).join("\n"),
  );
} else {
  console.log(`${green("✓")} ${RUNTIME_FREE} ships no framework runtime`);
}

// Live, but not hydrated. Removing the runtime must not remove the live update with it — that
// would trade a product requirement (D64) for a score, which is not a win.
if (!page.body.includes("/live.js")) {
  failures.push(
    `${RUNTIME_FREE} does not load the live patcher.\n` +
      "  Every page is live (D64). A runtime-free page that is also a dead page has removed a\n" +
      "  requirement, not an overhead.",
  );
} else {
  console.log(`${green("✓")} ${RUNTIME_FREE} still loads the live patcher`);
}

// And it must still be readable without JavaScript at all.
if (!page.body.includes("data-handle=")) {
  failures.push(`${RUNTIME_FREE} has no server-rendered rows — the SSR guarantee has regressed.`);
} else {
  console.log(`${green("✓")} ${RUNTIME_FREE} is server-rendered`);
}

if (failures.length > 0) {
  console.error(`\n${red("✗ runtime-free check failed")}`);
  for (const failure of failures) console.error(`  ${failure}`);
  process.exit(1);
}
console.log(green("\n✓ runtime-free check passed"));
