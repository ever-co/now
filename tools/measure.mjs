#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * The performance measurement, end to end — every page class, both form factors, at scale.
 *
 * Two modes:
 *
 *   node tools/measure.mjs                    # self-contained: seed, boot, measure, tear down
 *   node tools/measure.mjs --tiny             # quick check; the output says so, loudly
 *   node tools/measure.mjs --attach           # measure an ALREADY-RUNNING stack (dev: 8990/8991)
 *   node tools/measure.mjs --attach --mobile-only   # halve the matrix when iterating
 *
 * Sampling: MEASURE_RUNS=N audits every cell N times and applies the gate to the MEDIAN of each
 * score and metric. The default is 1 — while iterating you want one run and a fast answer. CI sets
 * 3, because the runner pool is shared and Lighthouse's 4x mobile CPU throttling turns a busy
 * neighbour into a failing score on the one page with real main-thread work: home (mobile) alone
 * can score 73 or 84, TBT 1806 ms or 661 ms, while every other cell scores 100 with 0 ms TBT and
 * the identical web tree scores 100 when the pool is quiet. The threshold stays and nothing is
 * retried away: the median simply stops one contended run from being the whole answer. Every
 * sample is printed and stored either way, so a reader can always see the spread the median came
 * from.
 *
 * A median of three absorbs one contended run, not two: stats (mobile) can score 100/67/85 in a
 * minute the job's container is being CPU-throttled, and 100 in every other cell. So each sample
 * is also bracketed by the job's own cgroup `cpu.stat`, and a sample the kernel paused this job
 * during is marked contended and taken ONCE more
 * (`tools/measure-contention.mjs` holds the rule, its floor, and a budget of retakes per run). The
 * decision reads the kernel's counters, never the score; the contended sample is printed and kept
 * in latest.json beside its retake. Where there is no `cpu.stat` (Windows, macOS) nothing is
 * retaken.
 *
 * Two harness rules sit beside the median: a thrown audit is retried (AUDIT_ATTEMPTS, in
 * `tools/measure-browser.mjs`, which also kills any browser the thrown attempt left running) and a
 * Lighthouse temp-profile cleanup crash is swallowed (the uncaughtException handler). Both are
 * about the HARNESS failing to
 * observe the page, never about what it observed — a low score is a result and is never retried.
 *
 * Ports: MEASURE_API_PORT / MEASURE_WEB_PORT override the defaults, so a measurement can run
 * beside a dev stack rather than fighting it for 8990/8991.
 *
 * Self-contained mode seeds BOTH corpora as its first step — the synthetic `seed_*` tables AND
 * the real-entity market corpus (`seed-market`), because the boards read real claims now and a
 * measurement against an unclaimed database would be a number about an empty product. Seeding
 * first closes a trap that has caught us twice: `cargo test` runs the scale test, which reseeds
 * tiny, and any measurement taken afterwards describes a database nobody intended.
 *
 * Attach mode trusts nothing about the running stack except what it can verify: it reads
 * `/v1/stats` and prints the corpus it ACTUALLY measured against, and it refuses to run when the
 * corpus is below scale (D24: a green number from a small database survives to launch day).
 *
 * The page set is derived from the live API — the busiest tag, the top-ranked seller — rather
 * than hard-coded fixtures, so the measurement follows the data. Every page must clear the
 * constitution's gate: performance ≥ 98, accessibility = 100, on mobile AND desktop.
 */
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { cpus, freemem, loadavg, platform, totalmem } from "node:os";
import { dirname, join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { AUDIT_ATTEMPTS, reapBrowsers, retryThrown, withBrowser } from "./measure-browser.mjs";
import {
  CONTENDED_FLOOR_USEC,
  MAX_RETAKES,
  takeUncontended,
  throttleDelta,
  throttleReader,
  waitForQuiet,
  wasContended,
} from "./measure-contention.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const TINY = process.argv.includes("--tiny");
const ATTACH = process.argv.includes("--attach");
const MOBILE_ONLY = process.argv.includes("--mobile-only");
/**
 * The database this run uses.
 *
 * The default serves a developer with the dev stack up. **In CI it is a refusal**, and that is
 * the point. The port is assigned at run time and written to `$GITHUB_ENV` by the first step of
 * the job, so an unset variable means that step did not run — and quietly falling back to the
 * old fixed port would connect to whatever happens to be on it, or to nothing, with the same
 * silence either way. On a developer's box that port IS the dev database.
 */
function measureDatabaseUrl() {
  const configured = process.env.DATABASE_URL;
  if (configured) return configured;
  if (process.env.CI) {
    throw new Error(
      "DATABASE_URL is not set. In CI the database port is assigned at run time and written " +
        "to $GITHUB_ENV by the job's first step; unset means that step did not run, and a fixed " +
        "fallback would silently target the wrong database.",
    );
  }
  return "postgres://ever_now:ever_now@localhost:55440/ever_now";
}

const DB = measureDatabaseUrl();
const API_PORT = Number(process.env.MEASURE_API_PORT ?? (ATTACH ? 8990 : 8080));
const WEB_PORT = Number(process.env.MEASURE_WEB_PORT ?? (ATTACH ? 8991 : 3000));
const API_BASE = `http://127.0.0.1:${API_PORT}`;
const WEB_BASE = `http://127.0.0.1:${WEB_PORT}`;

const log = (msg) => console.log(`\x1b[36m▸\x1b[0m ${msg}`);
const fail = (msg) => {
  console.error(`\x1b[31m✗ ${msg}\x1b[0m`);
  process.exit(1);
};

/**
 * Is the corpus stamped for a day the API has already left behind?
 *
 * `days[0]` is the newest day any claim carries (`SELECT DISTINCT day … ORDER BY day DESC`, in the
 * ranks plugin) and `scope` is the day the API is serving right now. Both are ISO `YYYY-MM-DD`,
 * fixed width and zero padded, so a string compare IS a date compare.
 *
 * Deliberately NOT `/v1/stats.claims_today`: that counts `WHERE day = CURRENT_DATE`, the Postgres
 * SESSION's date, and nothing pins that session's zone. Two clocks would make this predicate answer
 * a question nobody asked. One clock, one comparison.
 *
 * `<` rather than `!==`, so a corpus seeded AHEAD of today (a fixture) and an empty database are not
 * reported as rollovers — those are different problems with different remedies.
 */
function corpusIsBehind({ scope, days }) {
  if (typeof scope !== "string" || !Array.isArray(days) || days.length === 0) return false;
  if (typeof days[0] !== "string") return false;
  return days[0] < scope;
}

// Exercised with no database, no stack and no clock — and wired into `tools/preflight.sh`, because
// an unwired self-test is a guard nobody has ever seen fire. Before section 1 for the same reason:
// this branch must never seed anything.
if (process.argv.includes("--self-test")) {
  const cases = [
    {
      name: "a corpus whose newest day is the day the API serves is not a rollover (CONTROL)",
      input: { scope: "2026-09-16", days: ["2026-09-16", "2026-09-15"] },
      want: false,
    },
    {
      name: "a corpus one day behind the API's day is a rollover",
      input: { scope: "2026-09-16", days: ["2026-09-15"] },
      want: true,
    },
    {
      name: "a corpus with no claims at all is not a rollover",
      input: { scope: "2026-09-16", days: [] },
      want: false,
    },
    {
      name: "a corpus AHEAD of the API's day is not a rollover",
      input: { scope: "2026-09-16", days: ["2026-09-17"] },
      want: false,
    },
    {
      name: "a missing scope is not a rollover",
      input: { scope: undefined, days: ["2026-09-15"] },
      want: false,
    },
    {
      name: "a malformed day list is not a rollover",
      input: { scope: "2026-09-16", days: [17] },
      want: false,
    },
  ];
  let failed = 0;
  for (const c of cases) {
    const got = corpusIsBehind(c.input);
    if (got === c.want) {
      console.log(`  ok  ${c.name}`);
    } else {
      failed += 1;
      console.error(`FAIL  ${c.name} — wanted ${c.want}, got ${got}`);
    }
  }
  console.log(`measure self-test: ${cases.length - failed} ok, ${failed} failed`);
  // The contended-sample rule and the browser rule live beside this file with their own fakes, and
  // run from this same flag so preflight needs no new step to see them fire.
  const suites = spawnSync(
    process.execPath,
    [
      "--test",
      join(ROOT, "tools", "measure-contention.test.mjs"),
      join(ROOT, "tools", "measure-browser.test.mjs"),
    ],
    { stdio: "inherit" },
  );
  process.exit(failed === 0 && suites.status === 0 ? 0 : 1);
}

/** How many Lighthouse runs make up one cell. See the sampling note at the top of this file. */
const RUNS = (() => {
  const raw = process.env.MEASURE_RUNS;
  if (raw === undefined || raw.trim() === "") return 1;
  const n = Number(raw);
  // A typo here must not silently become "1 run" — that is the failure this sampling exists to
  // stop, wearing a different hat.
  if (!Number.isInteger(n) || n < 1) fail(`MEASURE_RUNS must be a positive integer, not ${raw}`);
  return n;
})();

/**
 * The median of the usable samples — not the mean.
 *
 * One contended run drags a mean of three by a third and a median not at all, which is the whole
 * reason to sample. Values the audit could not produce (NaN) are ignored rather than poisoning the
 * sort; a cell with nothing usable stays NaN, exactly as a single such run did before.
 *
 * Sample an ODD number. At an even N the median is the MEAN of the two middle samples, which
 * protects against almost nothing: median([73, 100]) is 86.5, rounds to 87, and still fails the
 * gate — the exact failure this exists to stop. CI uses 3; halving it to 2 to save runner time
 * would quietly restore the original problem.
 */
function median(values) {
  const usable = values.filter((v) => Number.isFinite(v)).sort((a, b) => a - b);
  if (usable.length === 0) return Number.NaN;
  const mid = usable.length >> 1;
  return usable.length % 2 === 1 ? usable[mid] : (usable[mid - 1] + usable[mid]) / 2;
}

/**
 * What the machine was doing while these numbers were taken.
 *
 * Every failure this sampling was added for was contention rather than code, and a result that
 * cannot say how loaded its runner was leaves the next reader guessing. Windows has no load
 * average — `os.loadavg()` returns zeros there — and a printed `0.00 0.00 0.00` would read as an
 * idle machine instead of as "not measured", so this says which of the two it is.
 */
const runnerLoad = () => ({
  platform: platform(),
  cpus: cpus().length,
  loadavg: platform() === "win32" ? null : loadavg(),
  freeMemMb: Math.round(freemem() / 1024 / 1024),
  totalMemMb: Math.round(totalmem() / 1024 / 1024),
});
const describeLoad = (l) =>
  `${l.cpus} cpus · ` +
  `${l.loadavg ? `load ${l.loadavg.map((n) => n.toFixed(2)).join(" ")}` : "load n/a (windows)"} · ` +
  `${l.freeMemMb} MB free of ${l.totalMemMb} MB`;

/** Waits for a URL to answer, or gives up with a reason rather than hanging. */
async function waitFor(url, what, attempts = 40) {
  for (let i = 0; i < attempts; i++) {
    try {
      const res = await fetch(url);
      if (res.ok) return;
    } catch {
      /* not up yet */
    }
    await sleep(500);
  }
  fail(`${what} never became ready at ${url}`);
}

/**
 * One sentence explaining a day rollover, or null when that is not what happened.
 *
 * `/v1/days` first and `/v1/boards/today` second, deliberately: a crossing landing BETWEEN the two
 * reads then shows up as `days[0] < scope` and is reported, where the other order would swallow it.
 * Any failure to read either endpoint returns null, so a genuinely broken API stays reported as a
 * broken API rather than being explained away as a date problem.
 *
 * It leads with the OBSERVATION and only then the remedy: the demo seeder documents a state where
 * nothing is dated today on purpose, and a reader there must see what was measured before they see
 * advice that does not apply to them.
 */
async function rolloverNote() {
  try {
    const days = await (await fetch(`${API_BASE}/v1/days`)).json();
    const board = await (await fetch(`${API_BASE}/v1/boards/today`)).json();
    if (!corpusIsBehind({ scope: board.scope, days: days.days })) return null;
    return (
      `the corpus's newest board day is ${days.days[0]} and the API now serves ${board.scope} — ` +
      "this run seeded before midnight UTC and measured after it. Every board read is keyed on the " +
      "UTC day, so today's board is empty on a corpus that is otherwise complete: the tree is fine. " +
      `Re-running this job seeds for ${board.scope}.`
    );
  } catch {
    return null;
  }
}

/** Fails with `what`, prefixed by the rollover sentence when a rollover is what happened. */
async function failMaybeRollover(what) {
  const note = await rolloverNote();
  if (note) fail(`${note}\n  (this surfaced as: ${what})`);
  fail(what);
}

/** The day the API serves right now, or null. Recorded in latest.json; nothing is gated on it. */
async function currentScope() {
  try {
    const board = await (await fetch(`${API_BASE}/v1/boards/today`)).json();
    return board.scope ?? null;
  } catch {
    return null;
  }
}

const children = [];
function start(command, args, options) {
  // No shell. With `shell: true` the child is the shell, and killing it on Windows leaves the
  // actual server orphaned — holding its port and its binary, so the next `cargo build` fails
  // with "Access is denied" a long way from the cause. This leaked a process before it was fixed.
  const child = spawn(command, args, { stdio: "ignore", shell: false, ...options });
  children.push(child);
  return child;
}

function stopAll() {
  for (const child of children) {
    if (child.exitCode !== null || child.signalCode !== null) continue;
    try {
      if (process.platform === "win32" && child.pid) {
        execFileSync("taskkill", ["/pid", String(child.pid), "/T", "/F"], { stdio: "ignore" });
      } else {
        child.kill("SIGTERM");
      }
    } catch {
      /* already gone, which is the outcome we wanted */
    }
  }
  children.length = 0;
}
process.on("exit", stopAll);
process.on("SIGINT", () => process.exit(130));

// ── 1. A stack to measure ────────────────────────────────────────────────────
let corpus;
if (ATTACH) {
  log(`attaching to the running stack at ${WEB_BASE} (API ${API_BASE})`);
  await waitFor(`${API_BASE}/healthz`, "the API");
  await waitFor(WEB_BASE, "the web server");
} else {
  log(`seeding the ${TINY ? "TINY" : "FULL"} corpora (first step, deliberately)`);
  const plan = TINY
    ? ["--profiles", "500", "--tags", "50", "--claims", "1000", "--bids", "2000"]
    : [];
  const seedOut = execFileSync(join(ROOT, "target", "debug", "ever-now-admin"), ["seed", ...plan], {
    encoding: "utf8",
    env: { ...process.env, DATABASE_URL: DB },
  });
  console.log(`  ${seedOut.trim().split("\n").pop()}`);
  // The REAL corpus: the boards read p_ranks/p_auction/ledger now. Idempotent by identity, so
  // rerunning is cheap after the first time.
  const marketPlan = TINY
    ? [
        "--sellers",
        "500",
        "--tags",
        "50",
        "--sold-slots",
        "300",
        "--claims",
        "1500",
        "--open-auctions",
        "20",
        "--days",
        "10",
      ]
    : [];
  const marketOut = execFileSync(
    join(ROOT, "target", "debug", "ever-now-admin"),
    ["seed-market", ...marketPlan],
    { encoding: "utf8", env: { ...process.env, DATABASE_URL: DB } },
  );
  console.log(`  ${marketOut.trim().split("\n").pop()}`);

  log("starting the API");
  start(join(ROOT, "target", "debug", "ever-now-api"), [], {
    env: { ...process.env, PORT: String(API_PORT), DATABASE_URL: DB },
  });
  await waitFor(`${API_BASE}/healthz`, "the API");

  log("starting the web server (production build)");
  start("node", ["serve.mjs"], {
    cwd: join(ROOT, "apps", "web"),
    env: { ...process.env, PORT: String(WEB_PORT), EVER_NOW_API_URL: API_BASE },
  });
  await waitFor(WEB_BASE, "the web server");
}

// The corpus this measurement is ABOUT, read from the stack itself — self-describing either way.
{
  const stats = await (await fetch(`${API_BASE}/v1/stats`)).json();
  corpus =
    `${stats.sellers} sellers, ${stats.slots_delivered} delivered slots, ` +
    `${stats.claims_today} claims today across ${stats.tags_today} tags`;
  log(`corpus: ${corpus}`);
  if (!TINY && stats.sellers < 100_000) {
    fail(
      `the corpus holds ${stats.sellers} sellers — below the 100k the gate is defined at (D24). ` +
        "Run seed-market (or pass --tiny and read the output as a smoke check, not a measurement).",
    );
  }
}

// ── 2. The page set, derived from the live data ──────────────────────────────
// The day-bearing endpoints are read FIRST, and that order is deliberate rather than a tidy-up:
// when a run seeds on one UTC day and measures on the next, the tag read below is the line that
// dies, and the diagnosis needs the corpus's newest day and the API's current day, neither of
// which would otherwise have been fetched yet at that point.
const days = await (await fetch(`${API_BASE}/v1/days`)).json();
const board = await (await fetch(`${API_BASE}/v1/boards/today`)).json();
const seededScope = board.scope;
const tags = await (await fetch(`${API_BASE}/v1/tags?limit=1`)).json();
const busiestTag = tags.tags[0]?.tag;
if (!busiestTag) await failMaybeRollover("no tags have claims today — nothing to measure");
const topSeller = board.entries[0]?.seller;
if (!topSeller) await failMaybeRollover("today's board is empty — nothing to measure");
const closedDay = days.days.find((d) => d !== board.scope) ?? days.days[0];

/**
 * Every public page class; `rows` marks the ones the SSR contract check applies to.
 *
 * 🛑 `home` first and `tag-board` second is load-bearing, not cosmetic. If the UTC day turns
 * mid-matrix both of those boards empty, and an emptied tag board 404s — the API answers NOT_FOUND
 * for a day with no rows and the route renders that status — which Lighthouse refuses to score. So
 * the run dies within a few audits of home instead of quietly scoring empty pages, which a page
 * with less on it scores HIGHER. Sorting this list would open that window; this is the trip-wire.
 */
const PAGES = [
  { name: "home", path: "/", rows: true },
  { name: "tag-board", path: `/tag/${busiestTag}`, rows: true },
  { name: "profile", path: `/${topSeller}`, rows: false },
  { name: "tags-index", path: "/tags", rows: false },
  { name: "daily-archive", path: `/daily/${closedDay}`, rows: true },
  { name: "stats", path: "/stats", rows: false },
  { name: "about", path: "/about", rows: false },
  { name: "hire", path: "/hire", rows: false },
  // Feature 025: the marketing pages the header names, runtime-free, no rows.
  { name: "sell", path: "/sell", rows: false },
  { name: "pricing", path: "/pricing", rows: false },
  { name: "manifesto", path: "/manifesto", rows: false },
  { name: "start", path: "/start", rows: false },
];

// ── 3. The SSR contract, before any score ────────────────────────────────────
// A Lighthouse score on a page that is empty without JavaScript would be a number about the
// wrong thing. Board-shaped pages must carry their rows in the raw HTML.
//
// Board-shaped pages get the whole contract; every OTHER page still gets the CSS half. Inlining
// is a property of the server, not of a route — when the rewrite in `serve.mjs` stops matching it
// stops matching everywhere — so checking it on two of seven pages would leave the site-wide case
// to be noticed by a human reading a trace.
log("checking the SSR contract (board pages) and the CSS outcome (every page)");
for (const page of PAGES) {
  const args = [join(ROOT, "apps", "web", "ssr-check.mjs"), `${WEB_BASE}${page.path}`];
  if (!page.rows) args.push("--css-only");
  console.log(`  ${page.name} ${page.rows ? "" : "(css only) "}${page.path}`);
  try {
    execFileSync("node", args, { stdio: "inherit" });
  } catch {
    // A rollover between the page set and this loop empties home's board, and this check requires
    // ten rows — so without the note the run dies accusing the web renderer of an SSR regression,
    // which is the most expensive wrong diagnosis this failure can produce.
    await failMaybeRollover(
      `the SSR contract is broken on ${page.path} — fix that before reading any score`,
    );
  }
}

// ── 4. Lighthouse: every page, both form factors, MEASURE_RUNS samples each ──
const { default: lighthouse } = await import("lighthouse");
const { default: desktopConfig } = await import("lighthouse/core/config/desktop-config.js");
const chromeLauncher = await import("chrome-launcher");

// Every exit that runs exit handlers (a refusal through `fail`, an uncaught error, Ctrl-C through
// the SIGINT handler above, the end of the report) takes every browser chrome-launcher still holds
// with it. Exit handlers must be synchronous, and `killAll()` is. A signal this script does not
// handle, such as SIGTERM, skips them; in CI that only happens when the pod is torn down anyway.
process.on("exit", () => reapBrowsers(chromeLauncher));

/** One audit in its own Chrome, launched and killed inside the loop (see `withBrowser`). */
function auditOnce(url, factor) {
  return withBrowser(
    chromeLauncher,
    ["--headless=new", "--no-sandbox", "--disable-gpu"],
    (chrome) =>
      lighthouse(
        url,
        { port: chrome.port, output: "json", logLevel: "error" },
        factor === "desktop" ? desktopConfig : undefined,
      ),
  );
}

/**
 * The same cleanup failure again, on the path a `try/catch` cannot reach.
 *
 * `auditOnce` awaits `chrome.kill()` and swallows the EPERM it can throw — that is the comment
 * directly above. But chrome-launcher removes its temp profile a SECOND time, from the browser
 * process's own exit handler, which fires outside the awaited call, and a throw from there is an
 * uncaught exception no `try/catch` in this file sees. It has killed two runs in two different
 * shapes: one at audit 9 of 21 (`EPERM … rm \\?\E:\temp\lighthouse.12345`), and one on the
 * fourteenth of fourteen audits, after every number had been produced and before any of them was
 * written down.
 *
 * ONE handler, deliberately, carrying the union of the two guards those two crashes needed. Node
 * runs EVERY registered `uncaughtException` listener, so a second handler cannot narrow a first:
 * if one swallows an error and the other still calls `process.exit(1)`, the run dies anyway and
 * the narrower guard is the one that decides. Registering a second listener beside this one would
 * therefore quietly undo it — so both observed shapes are matched here instead: a removal of the
 * profile directory itself (any suffix), and an `EPERM` removal of anything under a numbered
 * `lighthouse.<pid>` profile.
 *
 * Narrow on purpose past that point: ONLY a filesystem `rm` under a Lighthouse temp profile is
 * ignored, and it is REPORTED when it happens. Every other uncaught error still ends the run,
 * because an unexplained crash in the middle of a measurement is precisely what must never be
 * silent — a measurement that hides its own failures is worse than no measurement. `%TEMP%` gets
 * swept; a wedged matrix does not.
 */
process.on("uncaughtException", (error) => {
  const path = String(error?.path ?? "");
  const isTempCleanup =
    error?.syscall === "rm" &&
    (/lighthouse\.[^\\/]+$/.test(path) ||
      (error?.code === "EPERM" && /lighthouse\.\d+/.test(path)));
  if (!isTempCleanup) {
    console.error(error);
    process.exit(1);
  }
  console.warn(`! chrome temp-profile cleanup failed and was ignored: ${error.code} ${path}`);
});

/** Attempts that threw and were retried — reported, so a retry is never a silent one. */
let retriedAudits = 0;

/**
 * The job's own cgroup CPU accounting, or null where this machine has none.
 *
 * Found once, so every before and after is a reading of the same file. Null on Windows and macOS,
 * and wherever the cgroup carries no throttling counters: then no sample is ever marked contended
 * and the matrix runs with no contention marking at all.
 */
const cpuStat = throttleReader();
/** Samples taken while the job was throttled, and taken once more — reported like retries. */
let retakenSamples = 0;

/**
 * An audit that never got started is retried; an audit that produced a bad score never is.
 *
 * The rule, and why a thrown attempt may be retried while a low score may not, is `retryThrown`
 * in `tools/measure-browser.mjs`. So is what happens to the browser of an attempt that threw: it
 * is killed before the retry, because a browser left running keeps this process from ever exiting.
 *
 * It does not cover every way Chrome can die: an already-connected DevTools socket that drops
 * raises an uncaught `ErrorEvent` outside this promise chain (seen once, same evening), which no
 * try/catch here can see. That one still kills the run.
 *
 * Resolves to the result and the throttling the job's cgroup saw during the attempt that produced
 * it (null where that cannot be read). Each ATTEMPT is bracketed rather than the whole call: a
 * thrown attempt and its backoff are not part of the sample, and a pause during them paused
 * nothing that is scored.
 */
function audit(url, factor) {
  return retryThrown(
    async () => {
      const before = cpuStat?.read() ?? null;
      const result = await auditOnce(url, factor);
      return { result, throttle: throttleDelta(before, cpuStat?.read() ?? null) };
    },
    {
      launcher: chromeLauncher,
      sleep,
      onRetry: (attempt, error) => {
        retriedAudits++;
        console.warn(
          `! audit attempt ${attempt}/${AUDIT_ATTEMPTS} of ${url} (${factor}) threw before ` +
            `producing a result and is being retried: ${error.message}`,
        );
      },
    },
  );
}

/**
 * The CSS selector of the element that painted the LCP, out of whichever audit this Lighthouse
 * carries it in.
 *
 * D65's control — "the largest paint is canvas content, never the assistant" — is only a control
 * if it can fail. Lighthouse 13 no longer emits the `largest-contentful-paint-element` audit, and
 * reading it through an optional chain would turn the absence into a `null` in every cell of the
 * record. So: try the insight this Lighthouse actually publishes, fall back to the older audit for
 * an older Lighthouse, and THROW when neither exists rather than recording a blank that reads like
 * a measurement.
 */
function lcpElement(audits) {
  const insight = audits["lcp-breakdown-insight"];
  if (insight) {
    const node = insight.details?.items?.find((item) => item.type === "node");
    return node?.selector ?? null;
  }
  const legacy = audits["largest-contentful-paint-element"];
  if (legacy) return legacy.details?.items?.[0]?.items?.[0]?.node?.selector ?? null;
  throw new Error(
    "no LCP-element audit in this Lighthouse (looked for lcp-breakdown-insight and " +
      "largest-contentful-paint-element) — D65's element control cannot be recorded",
  );
}

/** One Lighthouse run, reduced to the numbers the gate and the report are about. */
function readSample(lhr) {
  const { categories, audits } = lhr;
  return {
    scores: Object.fromEntries(
      Object.entries(categories).map(([key, c]) => [key, Math.round((c.score ?? 0) * 100)]),
    ),
    lcpMs: Math.round(audits["largest-contentful-paint"]?.numericValue ?? Number.NaN),
    tbtMs: Math.round(audits["total-blocking-time"]?.numericValue ?? Number.NaN),
    cls: audits["cumulative-layout-shift"]?.numericValue ?? Number.NaN,
    // The two halves of a mobile score, kept apart so a red cell says which one moved it.
    //
    // FCP and LCP are SIMULATED from the network graph, the document's wire bytes first: Lantern
    // prices them in 150 ms slow-start steps, so they move when the page's bytes cross a line, and
    // `documentBytes` is the number that says whether they did. Speed Index and TBT are taken
    // from the audit machine's own clock — Lantern's Speed Index is 1.4 × the OBSERVED one, TBT
    // is observed task time × 4 — so they move with the runner's load, and `benchmarkIndex`
    // (Lighthouse's own CPU probe, taken at the start of each run) is the number that says how
    // busy it was. Before these were recorded, a 97 could be read either way.
    fcpMs: Math.round(audits["first-contentful-paint"]?.numericValue ?? Number.NaN),
    siMs: Math.round(audits["speed-index"]?.numericValue ?? Number.NaN),
    documentBytes:
      audits["network-requests"]?.details?.items?.find((r) => r.resourceType === "Document")
        ?.transferSize ?? Number.NaN,
    benchmarkIndex: Math.round(lhr.environment?.benchmarkIndex ?? Number.NaN),
    // WHICH element painted the LCP, not only when. D65 requires the largest paint to be canvas
    // content and never the assistant's shell — a score can be 100 while measuring the wrong
    // element, so the element is recorded beside the number, per SAMPLE as well as per cell.
    //
    // Read out of `lcp-breakdown-insight`, NOT `largest-contentful-paint-element`: that audit does
    // not exist in the installed Lighthouse (13.x replaced the element audits with insights), so
    // the optional chaining that once stood here swallowed the absence and wrote `null` into all
    // fourteen cells. A control that silently records nothing is worse than no control — it looks
    // like a check and is a blank. `lcpElement()` throws when the audit goes missing again, so the
    // next rename fails loudly instead of quietly.
    lcpElement: lcpElement(audits),
    failing: Object.values(audits)
      .filter((a) => a.score !== null && a.score < 1 && a.scoreDisplayMode !== "informative")
      .map((a) => ({ id: a.id, score: a.score }))
      .sort((a, b) => a.score - b.score)
      .slice(0, 8),
  };
}

/**
 * One sample of one cell: the audit, reduced, with the throttling it was taken under.
 *
 * `throttle` is `{ nrThrottled, throttledUsec }` during the audit, or null where the cgroup cannot
 * be read; `contended` is the decision `measure-contention.mjs` makes from it, and from nothing else.
 */
async function takeSample(url, factor) {
  let audited;
  try {
    audited = await audit(url, factor);
  } catch (error) {
    // Bracketing the CALL rather than the retry loop covers all of `audit`'s attempts and
    // their backoff: after a rollover `/tag/<busiestTag>` 404s, Lighthouse rejects a 4xx
    // document, every attempt throws, and the run would otherwise point at the page.
    const note = await rolloverNote();
    if (note) {
      fail(`${note}\n  (this surfaced as: ${error.message} — auditing ${url} (${factor}))`);
    }
    throw error;
  }
  if (!audited.result) fail(`Lighthouse returned nothing for ${url} (${factor})`);
  return {
    ...readSample(audited.result.lhr),
    throttle: audited.throttle,
    contended: wasContended(audited.throttle),
  };
}

const describeThrottle = (t) =>
  `${t.nrThrottled} throttled period(s), ${(t.throttledUsec / 1000).toFixed(1)} ms held`;

const matrix = [];
const offenders = [];
const loadBefore = runnerLoad();
{
  const factors = MOBILE_ONLY ? ["mobile"] : ["mobile", "desktop"];
  if (RUNS > 1) {
    log(
      `sampling ${RUNS} runs per cell — the gate is applied to the MEDIAN of each score and ` +
        "metric, and every sample is printed below and stored in latest.json",
    );
  }
  // Said once either way, so a run where the guard could not see the cgroup is never mistaken for
  // a run where it saw a quiet one.
  log(
    cpuStat
      ? `contention guard: reading ${cpuStat.path} around every sample — a sample the job was ` +
          `throttled during (≥ ${CONTENDED_FLOOR_USEC / 1000} ms) is taken once more`
      : "contention guard: off — no cgroup cpu.stat with throttling counters on this machine",
  );
  for (const page of PAGES) {
    for (const factor of factors) {
      const url = `${WEB_BASE}${page.path}`;
      const samples = [];
      // The samples a retake replaced, with the run they belonged to. Kept, not dropped: the median
      // no longer uses them, and the reader must still be able to see what they were.
      const contended = [];
      for (let run = 1; run <= RUNS; run++) {
        const label = `${page.name} (${factor})${RUNS > 1 ? ` — run ${run}/${RUNS}` : ""}`;
        log(`lighthouse: ${label}`);
        const { sample, replaced, overBudget } = await takeUncontended(
          () => takeSample(url, factor),
          {
            mayRetake: () => retakenSamples < MAX_RETAKES,
            beforeRetake: async (first) => {
              retakenSamples++;
              console.warn(
                `! ${label}: the job was CPU-throttled during this sample ` +
                  `(${describeThrottle(first.throttle)}; performance ${first.scores.performance}, ` +
                  `TBT ${first.tbtMs}ms) — it is kept as contended and taken once more`,
              );
              // For the reason `audit` pauses before a retry: whatever ate the quota is usually
              // still at it this second, and a retake straight into it is barely a retake.
              const { waitedMs, quiet } = await waitForQuiet(cpuStat, { sleep });
              if (!quiet) {
                console.warn(
                  `! ${label}: no 2 s window without throttling in ${waitedMs / 1000}s — ` +
                    "retaking anyway",
                );
              }
            },
          },
        );
        if (overBudget) {
          console.warn(
            `! ${label}: the job was CPU-throttled during this sample ` +
              `(${describeThrottle(sample.throttle)}), but this run's ${MAX_RETAKES} retakes are ` +
              "spent — it stands, marked contended",
          );
        }
        if (replaced) {
          contended.push({ run, ...replaced });
          if (sample.contended) {
            console.warn(
              `! ${label}: the retake was throttled too (${describeThrottle(sample.throttle)}) ` +
                "— it stands, because a sample is retaken once and never more",
            );
          }
        }
        samples.push(sample);
      }
      // Every category the runs actually produced rather than a hard-coded list: Lighthouse adds
      // categories between versions (13.x added agentic-browsing) and a fixed list would quietly
      // stop reporting a new one.
      const categoryKeys = [...new Set(samples.flatMap((s) => Object.keys(s.scores)))];
      const scores = Object.fromEntries(
        categoryKeys.map((key) => [key, Math.round(median(samples.map((s) => s.scores[key])))]),
      );
      // `failing` describes ONE run — the one whose performance is the median — rather than a blend
      // of several, so the audit ids next to a score are ids that were really seen together. With
      // an even N the lower of the two middle runs wins, which is the pessimistic half.
      const representative = [...samples].sort(
        (a, b) => a.scores.performance - b.scores.performance,
      )[(samples.length - 1) >> 1];
      const entry = {
        page: page.name,
        path: page.path,
        factor,
        runs: samples.length,
        scores,
        lcpMs: Math.round(median(samples.map((s) => s.lcpMs))),
        tbtMs: Math.round(median(samples.map((s) => s.tbtMs))),
        cls: median(samples.map((s) => s.cls)),
        // The element comes from the representative run, not from a blend: a CSS selector has no
        // median. D65's control is therefore a selector some run really painted, and each run's
        // own element stays in `samples` beside it — so a cell whose LCP element CHANGED between
        // runs can still be seen, rather than being averaged into a single reassuring string.
        lcpElement: representative.lcpElement,
        failing: representative.failing,
        samples,
        contended,
      };
      matrix.push(entry);
      // The constitution's gate, per page per factor: performance ≥ 98, accessibility 100. The
      // thresholds apply to the median.
      const spread = (pick) => (RUNS > 1 ? ` (samples ${samples.map(pick).join("/")})` : "");
      if (scores.performance < 98) {
        offenders.push(
          `${page.name}/${factor}: performance ${scores.performance}` +
            spread((s) => s.scores.performance),
        );
      }
      if (scores.accessibility < 100) {
        offenders.push(
          `${page.name}/${factor}: accessibility ${scores.accessibility}` +
            spread((s) => s.scores.accessibility),
        );
      }
    }
  }
}
const loadAfter = runnerLoad();

// ── 5. Report ────────────────────────────────────────────────────────────────
console.log("\n\x1b[1mScores (performance · accessibility · best-practices · seo)\x1b[0m");
for (const entry of matrix) {
  const s = entry.scores;
  const colour = s.performance >= 98 ? "\x1b[32m" : "\x1b[31m";
  console.log(
    `  ${colour}${String(s.performance).padStart(3)}\x1b[0m·${s.accessibility}·${s["best-practices"]}·${s.seo}` +
      `  LCP ${String(entry.lcpMs).padStart(5)}ms  TBT ${String(entry.tbtMs).padStart(4)}ms  CLS ${entry.cls.toFixed(3)}` +
      `  ${entry.page} (${entry.factor})` +
      (entry.lcpElement ? `  LCP element: ${entry.lcpElement}` : ""),
  );
  // Never only the median. A cell that passes 100/100/73 passes for a different reason than one
  // that passes 100/100/100, and the next person to read this needs to be able to tell them apart.
  if (entry.samples.length > 1) {
    const each = (pick) => entry.samples.map(pick).join(" ");
    console.log(
      `\x1b[2m      ${entry.samples.length} samples · perf ${each((s) => s.scores.performance)}` +
        ` · a11y ${each((s) => s.scores.accessibility)}` +
        ` · TBT ${each((s) => `${s.tbtMs}ms`)}` +
        ` · LCP ${each((s) => `${s.lcpMs}ms`)}\x1b[0m`,
    );
  }
  // Per sample, a single run included: what the simulation priced (FCP, from the document's wire
  // bytes) beside what the runner's own clock contributed (Speed Index, and the CPU probe).
  const all = (pick) => entry.samples.map(pick).join(" ");
  console.log(
    `\x1b[2m      document ${all((s) => `${s.documentBytes}B`)}` +
      ` · FCP ${all((s) => `${s.fcpMs}ms`)}` +
      ` · SI ${all((s) => `${s.siMs}ms`)}` +
      ` · benchmarkIndex ${all((s) => s.benchmarkIndex)}\x1b[0m`,
  );
  // The samples above are the ones the median used. What they replaced stays on screen: a retake
  // is only honest if the reader can see the run it stood in for.
  for (const c of entry.contended) {
    console.log(
      `\x1b[33m      run ${c.run} retaken — contended (${describeThrottle(c.throttle)})` +
        ` · perf ${c.scores.performance} · TBT ${c.tbtMs}ms\x1b[0m`,
    );
  }
}
console.log(`\n\x1b[2mcorpus: ${corpus}\x1b[0m`);
// The load the numbers above were taken under. Three of these measurements have already been
// decided by the runner rather than by the code; a result that cannot say so is a result nobody
// can explain afterwards.
console.log(`\x1b[2mrunner before: ${describeLoad(loadBefore)}\x1b[0m`);
console.log(`\x1b[2mrunner after:  ${describeLoad(loadAfter)}\x1b[0m`);
// Said out loud rather than left in the scrollback: a retry nobody can see is indistinguishable
// from a run where Chrome behaved, and the difference is exactly what a flaky box looks like.
if (retriedAudits > 0) {
  console.log(
    `\x1b[33m! ${retriedAudits} audit attempt(s) threw before producing a result and were ` +
      "retried — see AUDIT_ATTEMPTS\x1b[0m",
  );
}
// The same for a retake, which is the same kind of event: the harness could not take a fair sample
// the first time, and said so instead of letting the paused one decide the cell.
if (retakenSamples > 0) {
  console.log(
    `\x1b[33m! ${retakenSamples} sample(s) were taken while the job was CPU-throttled and were ` +
      "taken once more — see CONTENDED_FLOOR_USEC in tools/measure-contention.mjs\x1b[0m",
  );
}
// And the contended samples the medians still used — a retake throttled too, or one past the
// budget — because a cell decided by a paused sample must be readable as exactly that.
const contendedKept = matrix.flatMap((e) => e.samples).filter((s) => s.contended).length;
if (contendedKept > 0) {
  console.log(
    `\x1b[33m! ${contendedKept} sample(s) the medians used were themselves taken while the job ` +
      `was CPU-throttled (a retake throttled too, or past the budget of ${MAX_RETAKES}) — they ` +
      "are marked `contended` in latest.json\x1b[0m",
  );
}

const out = join(ROOT, "docs", "measurements", "latest.json");
writeFileSync(
  out,
  `${JSON.stringify(
    {
      measuredAt: new Date().toISOString(),
      mode: ATTACH ? "attach" : "self",
      corpus,
      runs: RUNS,
      // Which half of the matrix this file actually covers. Without it a `--mobile-only` run is
      // indistinguishable from a full one to anything reading the artefact instead of the log.
      formFactors: MOBILE_ONLY ? ["mobile"] : ["mobile", "desktop"],
      runner: { before: loadBefore, after: loadAfter },
      retriedAudits,
      // Which cgroup file the contention guard read (null: it could not, and nothing was retaken),
      // its floor and budget, and how many samples it retook. Each retaken sample is in its cell's
      // `contended`; every sample carries its own `throttle` and `contended`.
      contentionGuard: cpuStat
        ? { cpuStat: cpuStat.path, floorUsec: CONTENDED_FLOOR_USEC, maxRetakes: MAX_RETAKES }
        : null,
      retakenSamples,
      // The day the API served when the page set was chosen, and when the matrix finished. Two
      // unequal strings say this run measured across a midnight boundary — the one window the
      // gate itself cannot see, because the cells audited after it score well either way.
      apiDayAtPageSet: seededScope,
      apiDayAtEnd: await currentScope(),
      matrix,
    },
    null,
    2,
  )}\n`,
);
// This artefact is COMMITTED, so it has to satisfy the repo formatter like any other file, and
// `JSON.stringify(…, 2)` does not: biome collapses a short array onto one line, so the moment a
// field like `formFactors` was added, every measurement run left the tree failing `biome check .`
// — a red preflight caused by the tool whose output you were trying to commit. Formatting it here
// keeps that from being the next person's problem. A missing formatter is a warning, not a failed
// measurement: the numbers are already on disk and are what the run was for.
//
// Run biome's own JS shim under this node rather than `pnpm exec biome`: a `pnpm` on PATH needs
// `shell: true` on Windows, which node deprecates (DEP0190) and which would print a warning at
// the end of every measurement.
try {
  execFileSync(
    process.execPath,
    [join(ROOT, "node_modules", "@biomejs", "biome", "bin", "biome"), "format", "--write", out],
    { cwd: ROOT, stdio: "pipe" },
  );
} catch (error) {
  console.log(
    `\x1b[33m! could not run the formatter over ${out} (${error.message.split("\n")[0]}) — ` +
      "commit it only after `pnpm exec biome format --write`, or the push will fail on it\x1b[0m",
  );
}
console.log(`written to ${out}`);

if (offenders.length > 0) {
  // The refusal is unchanged — the note is PREFIXED, never substituted. The only way this failure
  // costs a day is by being read as a performance regression when a day simply turned.
  const note = await rolloverNote();
  fail(`${note ? `${note}\n\n` : ""}below the gate:\n  ${offenders.join("\n  ")}`);
}
stopAll();
// Say what was actually measured, not what a full run would have measured. `--mobile-only` exists
// to halve the matrix while iterating, and this line must not claim "both form factors"
// unconditionally — or a half run signs off the half it never opened, which is the same shape as
// a checker reporting green for a build it never read.
const covered = MOBILE_ONLY
  ? "on mobile — DESKTOP WAS NOT MEASURED (--mobile-only)"
  : "on both form factors";
console.log(
  `\n\x1b[32m✓ measurement complete — every page clears the gate ${covered}` +
    `${RUNS > 1 ? ` (median of ${RUNS} runs)` : ""}\x1b[0m`,
);
// The report is written and the verdict printed, so the run is over: say so, rather than wait for
// node to notice that nothing is left. Anything still holding the event loop open here (a browser,
// a socket, a timer) would otherwise turn a green measurement into a job that never ends. The `exit` handler still
// reaps any browser. The stack got its signal from `stopAll()` above, and node no longer waits for
// it to finish exiting, which is how the `fail` path has always ended.
process.exit(0);
