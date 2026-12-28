// SPDX-License-Identifier: Apache-2.0
/**
 * Boots the whole stack for the e2e suite: Rust API, Rust worker, and the production SSR server —
 * on their own ports, against the local dev Postgres.
 *
 * There are two such stacks, and [`bootStack`] boots either: the default fake/demo one on 8890/8891
 * ([`FAKE_STACK`], what `playwright.config.ts` runs), and the real-Stripe one on 8892/8893 that
 * `e2e/checkout/` needs. Everything except the ports, the database and the two processes' rail
 * configuration is deliberately shared, because the parts that are shared are the parts that were
 * expensive to learn.
 *
 * Deliberately NOT `webServer` entries: the three processes share env and ordering (the web
 * server needs the API's URL; the worker needs the same database), and a single setup function
 * states that dependency in one place. The returned function is the global teardown.
 *
 * The API applies its own migrations at boot, so a fresh database works and a dirty one is
 * upgraded — nothing here resets data. Tests never assume an empty database; each seeds its own
 * unique seller.
 */

import { type ChildProcess, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, openSync, readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WEB_DIR = path.resolve(HERE, "..");
const REPO = path.resolve(WEB_DIR, "..", "..");
const EXE = process.platform === "win32" ? ".exe" : "";
/**
 * Which cargo profile the suite boots.
 *
 * `debug` locally, because a developer running this twenty times an hour should not pay for an
 * optimised build. The launch-posture CI job sets `release`, because a job whose purpose is to say
 * the product is ready cannot say it about binaries the product will never ship.
 */
const PROFILE = process.env.EVER_NOW_E2E_PROFILE === "release" ? "release" : "debug";
const CARGO_PROFILE_ARGS = PROFILE === "release" ? ["--release"] : [];
// Cargo may be isolated per branch to prevent one worktree's artefacts from proving another.
// Resolve a relative override from the repository, matching Cargo's working-directory semantics.
const CARGO_TARGET = process.env.CARGO_TARGET_DIR
  ? path.resolve(REPO, process.env.CARGO_TARGET_DIR)
  : path.join(REPO, "target");

const API_BIN = path.join(CARGO_TARGET, PROFILE, `ever-now-api${EXE}`);
const WORKER_BIN = path.join(CARGO_TARGET, PROFILE, `ever-now-worker${EXE}`);

/**
 * The operator CLI, for the one assertion no HTTP surface can make.
 *
 * `ever-now-admin verify-ledger` walks every entry, recomputes every hash and re-checks that every
 * entry balances — the check that detects an alteration made AROUND the application rather than
 * through it. There is deliberately no route for it (it is an operator command, not a product
 * surface), so `money-path.spec.ts` spawns the binary.
 *
 * Exported from here rather than recomputed in the spec because the path depends on three things
 * this file already resolves and a spec should not have to know: the cargo profile the suite
 * booted, an overridden `CARGO_TARGET_DIR`, and the `.exe` suffix. A second copy would be correct
 * until the first time one of those moved, and the failure it produced would be a missing file
 * rather than a wrong answer — loud, but pointed at the wrong thing.
 *
 * `bootStack` already builds it (the corpus seed needs the same binary), so a spec that spawns it
 * is never the thing that compiles it.
 */
export const E2E_CLI = path.join(CARGO_TARGET, PROFILE, `ever-now-admin${EXE}`);

/**
 * Where the stack under test lives — read from the environment, defaulting to the ports and the
 * database this suite has always used.
 *
 * The defaults are the whole of the previous behaviour, byte for byte. The variables exist because
 * there is now a SECOND stack (`e2e/checkout/`, a real Stripe rail on 8892/8893), and the specs
 * reach the stack through `helpers.ts`, which reaches it through these. Pinning them in one place
 * is what stops a checkout spec from seeding a seller on one stack and asserting about it on the
 * other — a failure that would read as "the product lost my listing".
 *
 * Set by `playwright.checkout.config.ts` before anything else loads; the checkout fixture asserts
 * they actually arrived in the worker process, because an environment variable that did not
 * propagate produces exactly that cross-stack confusion and nothing else says so.
 */
export const E2E_API = process.env.E2E_API_URL ?? "http://127.0.0.1:8890";
export const E2E_WEB = process.env.E2E_WEB_URL ?? "http://127.0.0.1:8891";

/**
 * Where the wordmark leaves for, under test.
 *
 * `/home` 308s to whatever `EVER_NOW_HOME_URL` names, and on the live sites that is the company
 * apex — a DIFFERENT property, which this suite cannot reach. So the stack names one it can
 * assert on instead. `.invalid` is reserved by RFC 2606 and can never resolve, which is what
 * makes it safe: the test reads the `Location` header and never follows it, and a regression
 * that DID follow it fails loudly rather than fetching somebody real.
 *
 * It is set here rather than left unset because unset is exactly the state that hides the defect
 * this guards: with nothing configured, `resolveHome()` returning the fallback is correct, so
 * a suite that never sets the variable can never tell "reads the config" from "ignores it".
 */
export const E2E_HOME = "https://ever-now-home.e2e.invalid";
// Its OWN database, never the dev one: this stack runs a live dispatcher and worker, and a live
// service sharing a database with anything else (the browsing stack, `cargo test`) races it —
// outbox rows get marked dispatched and jobs get claimed under the other's feet.
/**
 * The database this suite runs against.
 *
 * The default serves a developer with the dev stack up. **In CI it is a refusal**, and that is
 * the point. The port is assigned at run time and written to `$GITHUB_ENV` by the first step of
 * the job, so an unset variable means that step did not run — and quietly falling back to the
 * old fixed port would connect to whatever happens to be on it, or to nothing, with the same
 * silence either way. On a developer's box that port IS the dev database, which is the race
 * this file already warns about above.
 */
function e2eDatabaseUrl(): string {
  const configured = process.env.E2E_DATABASE_URL;
  if (configured) return configured;
  if (process.env.CI) {
    throw new Error(
      "E2E_DATABASE_URL is not set. In CI the database port is assigned at run time and written " +
        "to $GITHUB_ENV by the job's first step; unset means that step did not run, and a fixed " +
        "fallback would silently target the wrong database.",
    );
  }
  return "postgres://ever_now:ever_now@localhost:55440/ever_now_e2e";
}

export const E2E_DB = e2eDatabaseUrl();
/**
 * Where the API keeps uploaded pictures for this run.
 *
 * Under `test-results/`, which is already the suite's scratch directory and already ignored, and
 * stamped with the process id so two runs on one machine cannot see each other's objects. The
 * alternative — one fixed directory — makes an avatar assertion satisfiable by a file a previous
 * run left behind, and that is a green with nothing under it.
 */
export const E2E_STORAGE =
  process.env.E2E_STORAGE_DIR ?? path.join(WEB_DIR, "test-results", `storage-${process.pid}`);

/**
 * Polls a URL until it answers, because "the process spawned" is not "the server listens".
 *
 * `owner` is the process that is supposed to be listening, and giving it to this function is what
 * separates "it is still starting" from "it refused to start". A boot refusal is a real state for
 * these binaries — the API exits when it is named a rail it cannot build, which is precisely what
 * a mistyped Stripe key does — and without this the symptom is sixty seconds of silence followed
 * by `fetch failed`, a message about the network that names nothing about the cause. The process
 * that died knows why, and it wrote it down; this reads it out.
 */
async function waitFor(
  url: string,
  expect: (r: Response) => boolean,
  what: string,
  owner?: { readonly child: ChildProcess; readonly logPath: string },
) {
  const deadline = Date.now() + 60_000;
  let lastError = "no response yet";
  while (Date.now() < deadline) {
    try {
      const response = await fetch(url, { signal: AbortSignal.timeout(2_000) });
      if (expect(response)) return;
      lastError = `status ${response.status}`;
    } catch (error) {
      lastError = String(error);
    }
    if (owner && owner.child.exitCode !== null) {
      const said = existsSync(owner.logPath)
        ? readFileSync(owner.logPath, "utf8").trim()
        : "(no log written)";
      throw new Error(
        `${what} exited with ${owner.child.exitCode} instead of listening on ${url} — it refused ` +
          `to boot rather than losing a race, so waiting longer would not have helped.\n  It ` +
          `said: ${said}`,
      );
    }
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`${what} (${url}) never came up: ${lastError}`);
}

/** True when something already answers on the URL — a leaked stack from a crashed run. */
async function alreadyListening(url: string): Promise<boolean> {
  try {
    await fetch(url, { signal: AbortSignal.timeout(1_000) });
    return true;
  } catch {
    return false;
  }
}

function run(command: string, args: string[], cwd: string, what: string) {
  // `shell: true` so pnpm/cargo resolve through PATH on Windows (.cmd shims).
  const result = spawnSync(command, args, { cwd, stdio: "inherit", shell: true });
  if (result.status !== 0) throw new Error(`${what} failed with status ${result.status}`);
}

/**
 * The newest modification time under a tree, or 0 when nothing is there.
 *
 * `enter` decides which subdirectories count. It exists because "every file under here" is the
 * wrong question for the Rust tree: a test file changing must not demand a rebuild that cannot
 * happen.
 */
function newestMtime(
  root: string,
  keep: (file: string) => boolean,
  enter: (dir: string) => boolean = () => true,
): number {
  if (!existsSync(root)) return 0;
  let newest = 0;
  for (const entry of readdirSync(root, { withFileTypes: true })) {
    if (entry.name === "node_modules" || entry.name.startsWith(".")) continue;
    const full = path.join(root, entry.name);
    if (entry.isDirectory()) {
      if (enter(entry.name)) newest = Math.max(newest, newestMtime(full, keep, enter));
    } else if (keep(entry.name)) {
      newest = Math.max(newest, statSync(full).mtimeMs);
    }
  }
  return newest;
}

/**
 * Refuse to run the suite against a WEB build older than the source it was built from.
 *
 * The build below is deliberately "only when missing", and that is the right trade — the web build
 * is minutes and a suite that rebuilds the world is a suite nobody runs twice. But it has a sharp
 * edge, and I walked straight onto it: a route added to `src/routes/` was never compiled, so eleven
 * assertions ran against the PREVIOUS build and reported the new page missing. Five minutes went
 * into debugging a route that was correct.
 *
 * That is the worse direction of the same failure this repository keeps finding. A stale build
 * gives false REDS on new work and, far worse, false GREENS on a fix — the suite passes because it
 * is still running the code from before the change, and the passing run is taken as proof of the
 * change. CI never sees this (it builds after a fresh checkout), so it is exactly the class of
 * defect that only ever appears on a developer's machine, where there is no second opinion.
 *
 * So: compare, and REFUSE rather than warn. A warning scrolls past in a suite that then prints
 * eighty green ticks, and the whole point is that green ticks are what this failure produces.
 */
function refuseStaleWebBuild() {
  const isSource = (name: string) => /\.(ts|tsx|js|mjs|jsx|css|json|html|svg)$/.test(name);
  const webSource = Math.max(
    newestMtime(path.join(WEB_DIR, "src"), isSource),
    newestMtime(path.join(WEB_DIR, "public"), () => true),
    existsSync(path.join(WEB_DIR, "serve.mjs"))
      ? statSync(path.join(WEB_DIR, "serve.mjs")).mtimeMs
      : 0,
  );
  const webBuilt = statSync(path.join(WEB_DIR, "dist", "server", "entry-server.js")).mtimeMs;
  if (webSource > webBuilt) {
    throw new Error(
      "The web build is OLDER than apps/web/src — this suite would test the previous build.\n" +
        "  A route or page you just changed would appear missing (a false red), and a fix you just\n" +
        "  made would appear to pass (a false green, which is the one that ships).\n" +
        "  Run: pnpm --filter @ever-now/web build",
    );
  }

  // The Rust side deliberately has NO mtime check. See `globalSetup` — cargo is asked instead.
}

/**
 * One stack's identity: where it listens, which database it owns, and what the two Rust processes
 * are configured with.
 *
 * It exists because there are now two — the fake/demo stack every existing spec runs against, and
 * the real-Stripe stack `e2e/checkout/` needs — and the difference between them is exactly these
 * fields. Everything else about booting a stack (build, staleness, seed, port checks, liveness) is
 * identical and must stay identical: a second copy of this file would drift, and the first thing
 * it would lose is the worker-liveness gate below, which is the one that took twenty minutes and
 * three unrelated red specs to learn the first time.
 */
export type StackPosture = {
  /** A short name for the log files, so two stacks never overwrite each other's. */
  readonly label: string;
  /** The API's origin, and the port it is told to bind. */
  readonly api: string;
  readonly apiPort: string;
  /** The SSR server's origin and port. */
  readonly web: string;
  readonly webPort: string;
  /** The database both Rust processes use. Never shared with another running stack. */
  readonly db: string;
  /** Extra environment for the API, on top of the shared dev-mail/bind/URL settings. */
  readonly apiEnv: Readonly<Record<string, string>>;
  /** The worker's rail configuration. Must name the same rail the API was given. */
  readonly workerEnv: Readonly<Record<string, string>>;
  /** The corpus plan, as `ever-now-admin seed` arguments. */
  readonly seed: readonly string[];
};

/**
 * The port an origin names, so where a process LISTENS and where the suite LOOKS are one fact.
 *
 * They were two: the origins came from `E2E_API_URL` / `E2E_WEB_URL` while the ports beside them
 * were the literals 8890 / 8891. Overriding the variables therefore moved the polling and left the
 * binding, and `bootStack` waited sixty seconds on a health endpoint nothing was ever going to
 * answer — a stack that "never came up" while the API was up the whole time, on the other port.
 */
function portOf(origin: string): string {
  const port = new URL(origin).port;
  if (port === "") throw new Error(`no port in ${origin} — the e2e stack needs an explicit one`);
  return port;
}

/**
 * Whether this run installs the demo checkout rail on the **API** as well as the worker.
 *
 * Off by default, so the default stack is byte-for-byte what it has always been. It exists
 * because the API has never been given a rail here, and that turns out to hide a whole class of
 * defect rather than merely leaving one untested: without a rail `/v1/checkout/terms` answers
 * `checkout: false`, every purchase control on the site renders its DIRECT door, and the two
 * doors a claim can lead to — `/claim` for a deployment that takes payment at a checkout, the
 * dashboard's sign-in wall for one that does not — collapse into the same address. A page that
 * hardcoded the wrong one was therefore indistinguishable from a page that computed the right
 * one, which is exactly how five seller surfaces came to answer 401 while the buyer's identical
 * form checked out (`e2e/seller-doors.spec.ts`).
 *
 * `EVER_NOW_RAIL=fake` + `EVER_NOW_DEMO_MODE=1` is the DEMO posture and needs no Stripe credentials:
 * `compose::build` composes the in-memory rail, and because it is the fake, `attach_checkout`
 * leaves `checkout_required` false — so the direct money lanes stay open and every spec that
 * seeds through them still works. That is the whole difference from `e2e/checkout/`, which needs
 * a real key precisely because it shuts those lanes.
 */
const ELEMENT_POSTURE = process.env.EVER_NOW_E2E_ELEMENT === "1";

/** The stack every existing spec runs against: the in-memory rail, in demo mode. */
export const FAKE_STACK: StackPosture = {
  label: "",
  api: E2E_API,
  apiPort: portOf(E2E_API),
  web: E2E_WEB,
  webPort: portOf(E2E_WEB),
  db: E2E_DB,
  apiEnv: ELEMENT_POSTURE ? { EVER_NOW_RAIL: "fake", EVER_NOW_DEMO_MODE: "1" } : {},
  // EVER_NOW_RAIL + EVER_NOW_DEMO_MODE are REQUIRED, not decoration: D77/spec 008 made `build_rail()`
  // refuse to boot on an implicit provider, so a worker given only a database exits immediately
  // with "the in-memory payment rail is demo-only and never an implicit money provider".
  //
  // That is exactly what it did here, and the shape of the failure is worth keeping: nothing in
  // the suite asserts the worker is alive, so a dead worker is not an error — it is an absence.
  // The auction never settles and the notification mails are never sent, so `worker-close` and
  // `notify` fail on a missing DOM node and a mail that never arrives, 15-20 seconds apart, in
  // BOTH postures — three symptoms that read like a flaky realtime layer and are one dead process.
  workerEnv: { EVER_NOW_RAIL: "fake", EVER_NOW_DEMO_MODE: "1" },
  seed: ["--profiles", "500", "--tags", "50", "--claims", "1000", "--bids", "2000"],
};

export default function globalSetup() {
  return bootStack(FAKE_STACK);
}

/**
 * Boots one stack and returns its teardown.
 *
 * # Errors
 * Refuses rather than warns whenever the run would test something other than what it claims: a
 * stale web build, an occupied port, a corpus that would not seed, a server that never listens, or
 * a worker that exited before the first spec.
 */
export async function bootStack(stack: StackPosture) {
  // Build artefacts only when missing. The web build is minutes; a suite that rebuilds the world
  // on every run is a suite nobody runs twice. Delete `dist/` (or the target binaries) to force.
  if (!existsSync(path.join(WEB_DIR, "dist", "server", "entry-server.js"))) {
    run("pnpm", ["run", "build"], WEB_DIR, "web build");
  }
  // ALWAYS, not "only when missing", and not behind an mtime comparison either.
  //
  // Cargo is the authority on whether these binaries are current, and it answers in about a second
  // when they are. Comparing source mtimes against binary mtimes is wrong in two ways for the same
  // underlying reason — mtime cannot express "which sources does THIS binary depend on". Editing a
  // test file would demand a rebuild cargo refuses to do, and editing an API-only crate leaves
  // `ever-now-worker` legitimately untouched and therefore permanently "stale", so the check would
  // refuse for ever with a remedy that cannot lift it.
  //
  // Asking cargo removes the heuristic and the deadlock together. The web build below keeps its
  // mtime check because it costs minutes rather than a second, which is the only reason a
  // heuristic is worth having there.
  run(
    "cargo",
    ["build", ...CARGO_PROFILE_ARGS, "-p", "ever-now-api", "-p", "ever-now-worker"],
    REPO,
    "cargo build",
  );

  // The web build exists now; whether it is CURRENT is a separate question, and an unasked one is
  // how a suite reports on code that is not the code you changed.
  refuseStaleWebBuild();

  // Seed the tiny corpus into the suite's OWN database. `ever_now_e2e` starts empty, and the board
  // pages render the corpus — a board test against a bare database would be asserting on the
  // empty state while believing it asserted on a board (that exact failure is how this line got
  // here). Tiny plan: ~1s, reset each run, deterministic.
  const CLI_BIN = path.join(CARGO_TARGET, PROFILE, `ever-now-admin${EXE}`);
  if (!existsSync(CLI_BIN)) {
    run(
      "cargo",
      ["build", ...CARGO_PROFILE_ARGS, "-p", "ever-now-admin"],
      REPO,
      "cargo build (cli)",
    );
  }
  const seeded = spawnSync(CLI_BIN, ["seed", ...stack.seed], {
    cwd: REPO,
    stdio: "inherit",
    env: { ...process.env, DATABASE_URL: stack.db },
  });
  if (seeded.status !== 0) throw new Error(`e2e corpus seed failed with status ${seeded.status}`);

  // BOTH ports must be free before anything spawns. A leaked web server from a crashed run is
  // the sneaky case: with the same config it would happily serve the suite, every test would
  // pass, and the suite would no longer be testing the stack it booted.
  for (const url of [`${stack.api}/healthz`, stack.web]) {
    if (await alreadyListening(url)) {
      throw new Error(
        `something already listens on ${url} — a previous e2e stack leaked. ` +
          "Kill the stray ever-now-api / ever-now-worker / serve.mjs processes and rerun.",
      );
    }
  }

  const logDir = path.join(WEB_DIR, "test-results");
  mkdirSync(logDir, { recursive: true });
  const log = (name: string) => openSync(path.join(logDir, `${stack.label}${name}`), "w");

  const children: ChildProcess[] = [];
  const start = (
    what: string,
    command: string,
    args: string[],
    cwd: string,
    env: Record<string, string>,
    logName: string,
  ) => {
    const fd = log(logName);
    const child = spawn(command, args, {
      cwd,
      env: { ...process.env, ...env },
      stdio: ["ignore", fd, fd],
    });
    child.on("exit", (code) => {
      // A server that dies mid-suite must be loud — otherwise every test fails with opaque
      // connection errors and the real cause is a log nobody opens.
      if (!stopping && code !== 0)
        console.error(`[e2e] ${what} exited with ${code}; see test-results/${logName}`);
    });
    children.push(child);
    return child;
  };
  let stopping = false;

  const api = start(
    "api",
    API_BIN,
    [],
    REPO,
    // The dev-mail door lets specs walk the REAL magic-link flow without SMTP.
    // EVER_NOW_BIND: the dev-mail door refuses to boot on a reachable address, because it hands out
    // raw magic-link tokens and reads any mailbox. This suite needs the door, so it binds loopback.
    // EVER_NOW_MODERATION_ALLOW_ALL: without an OPENROUTER_API_KEY the D85 screen holds EVERY
    // submission — correctly, fail-closed — so profile saves, handle claims and tag mints would
    // all 409 and this suite would assert the hold path and nothing else. The door installs a
    // screen that passes; the server refuses to boot with it set on a reachable address, exactly
    // like the dev-mail door above. `crates/api/tests/moderation_gate.rs` owns the held cases.
    {
      DATABASE_URL: stack.db,
      PORT: stack.apiPort,
      EVER_NOW_BIND: "127.0.0.1",
      EVER_NOW_DEV_MAIL: "1",
      EVER_NOW_MODERATION_ALLOW_ALL: "1",
      // The stack's OWN origin, not the fake stack's: the checkout stack lives on 8893, and an
      // API told the wrong web URL builds OAuth redirects and mail links back into the other one.
      EVER_NOW_WEB_URL: stack.web,
      // The return link in checkout-handoff.spec.ts requires an explicit origin.
      EVER_NOW_HANDOFF_RETURN_ORIGINS: "https://app.ever.tech",
      // The object store avatars live in. A directory per RUN, and within it one per STACK —
      // two runs sharing a directory would let a leftover picture from a previous run satisfy
      // an assertion about this one, which is a green that proves nothing, and two stacks
      // sharing one would do the same across postures. The API creates it if it is missing and
      // REFUSES TO BOOT if it cannot, so a broken storage directory shows up here, at setup,
      // rather than fifteen seconds later as an avatar spec timing out on a missing image.
      EVER_NOW_STORAGE_DIR: path.join(E2E_STORAGE, stack.label || "fake"),
      // Last, so a posture can override any of the shared settings above rather than fight them.
      ...stack.apiEnv,
    },
    "e2e-api.log",
  );
  // EVER_NOW_RAIL + EVER_NOW_DEMO_MODE are REQUIRED, not decoration: D77/spec 008 made `build_rail()`
  // refuse to boot on an implicit provider, so a worker given only a database exits immediately
  // with "the in-memory payment rail is demo-only and never an implicit money provider".
  //
  // That is exactly what it did here, and the shape of the failure is worth keeping: nothing in
  // the suite asserts the worker is alive, so a dead worker is not an error — it is an absence.
  // The auction never settles and the notification mails are never sent, so `worker-close` and
  // `notify` fail on a missing DOM node and a mail that never arrives, 15-20 seconds apart, in
  // BOTH postures — three symptoms that read like a flaky realtime layer and are one dead process.
  // `waitFor` covers the API and the web server because they listen; the worker listens on
  // nothing, so it had no equivalent and its exit went to a log nobody opened.
  const worker = start(
    "worker",
    WORKER_BIN,
    [],
    REPO,
    { DATABASE_URL: stack.db, ...stack.workerEnv },
    "e2e-worker.log",
  );
  // Node invoked by its own absolute path: no shell, so teardown's kill() reaches the real process.
  start(
    "web",
    process.execPath,
    [path.join(WEB_DIR, "serve.mjs")],
    WEB_DIR,
    // EVER_NOW_WEB_URL is where the SSR server thinks it lives, and every absolute URL it emits —
    // canonicals, JSON-LD, the sitemaps, robots.txt, /llms.txt, the og:image pointers — is built
    // from it (`site-origin.mjs`). Without it the stack would answer on 8891 while telling a
    // crawler the pages live on the loopback default, which is the defect this suite guards:
    // served-from and said-to-be-at must be the same host.
    // EVER_NOW_HOME_URL is the wordmark's destination (src/routes/home.ts). Set to a reserved,
    // unresolvable origin so the redirect can be asserted exactly rather than by exclusion.
    {
      PORT: stack.webPort,
      EVER_NOW_API_URL: stack.api,
      EVER_NOW_WEB_URL: stack.web,
      EVER_NOW_HOME_URL: E2E_HOME,
    },
    "e2e-web.log",
  );

  await waitFor(`${stack.api}/healthz`, (r) => r.ok, "ever-now-api", {
    child: api,
    logPath: path.join(logDir, `${stack.label}e2e-api.log`),
  });
  await waitFor(stack.web, (r) => r.status < 500, "web SSR server");
  // The web→API proxy is part of the surface under test (bids and SSE ride it) — prove it works
  // before any test runs, or a broken proxy fails six tests with six different symptoms. An
  // unknown seller through a WORKING proxy is the API's 404; a broken proxy answers 500 (fetch
  // failed) or 200 (the SSR 404 page — the silent-wrong-response bug serve.mjs documents).
  await waitFor(
    `${stack.web}/v1/sellers/e2e-proxy-probe/market`,
    (r) => r.status === 404,
    "web→API proxy",
  );

  // The worker gets a liveness gate too, and it needs a DIFFERENT shape from the two above.
  //
  // `waitFor` asks a port a question; the worker binds nothing, so there is no question to ask.
  // Without a gate, a worker which refused to boot looks exactly like a working one: every process
  // spawned, both URLs answer, setup returns green, and the absence only surfaces 15-20 seconds
  // later inside unrelated specs as a missing DOM node and a mail that never came. The suite could
  // not tell "the realtime layer is flaky" from "nothing is settling auctions at all", which is the
  // more dangerous reading precisely because it is quiet.
  //
  // A process that has already exited by the time the API and the web server are both answering
  // did not lose a race — it refused. So this asserts that negative, and prints the worker's own
  // words instead of leaving them in a log nobody opens.
  if (worker.exitCode !== null) {
    const logPath = path.join(logDir, `${stack.label}e2e-worker.log`);
    const said = existsSync(logPath) ? readFileSync(logPath, "utf8").trim() : "(no log written)";
    throw new Error(
      `the worker exited with ${worker.exitCode} before the suite started — nothing will settle ` +
        `auctions, close rounds, or send notification mail, and the specs that depend on it would ` +
        `fail as unexplained timeouts rather than as this.\n  It said: ${said}`,
    );
  }

  return async () => {
    stopping = true;
    for (const child of children) child.kill();
    // Give the processes a moment to release their ports so back-to-back runs never collide.
    await new Promise((r) => setTimeout(r, 500));
  };
}
