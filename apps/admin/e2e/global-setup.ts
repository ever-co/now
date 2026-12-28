// SPDX-License-Identifier: Apache-2.0
/**
 * Boots the staff stack for the admin e2e suite: the Rust API and the production SSR server, on
 * their own ports (API 8894, admin 8895), against their own database.
 *
 * Same shape as `apps/web/e2e/global-setup.ts` and the same reasoning behind each choice; the
 * differences are the ones this desk needs.
 *
 * # `EVER_NOW_TOTP_KEY` is not optional here
 *
 * Without it the API does not mount `/v1/staff` at all — every staff path answers `404`, which is
 * the deliberate closed door for a deployment that cannot verify a second factor. A suite booted
 * without the key would report "the desk is broken" for every test, so the key is set here and its
 * absence is checked below rather than discovered as forty identical failures.
 *
 * # No worker, deliberately
 *
 * Nothing on this desk depends on deferred work: there is no auction to settle and no mail to
 * send from this desk. Booting a worker would add a process nothing asserts is alive, and a dead
 * one costs every test its timeout instead of failing once.
 *
 * # Its OWN database
 *
 * `ever_now_admin_e2e`, never the dev database and never `ever_now_test`. This stack runs a live outbox
 * dispatcher, and a live service sharing a database with `cargo test` races it.
 */

import { type ChildProcess, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, openSync, readdirSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ADMIN_DIR = path.resolve(HERE, "..");
const REPO = path.resolve(ADMIN_DIR, "..", "..");
const EXE = process.platform === "win32" ? ".exe" : "";
const PROFILE = process.env.EVER_NOW_E2E_PROFILE === "release" ? "release" : "debug";
const CARGO_PROFILE_ARGS = PROFILE === "release" ? ["--release"] : [];
const CARGO_TARGET = process.env.CARGO_TARGET_DIR
  ? path.resolve(REPO, process.env.CARGO_TARGET_DIR)
  : path.join(REPO, "target");
const API_BIN = path.join(CARGO_TARGET, PROFILE, `ever-now-api${EXE}`);

export const E2E_API = "http://127.0.0.1:8894";
export const E2E_ADMIN = "http://127.0.0.1:8895";
/**
 * The database this run uses.
 *
 * The default serves a developer with the dev stack up. **In CI it is a refusal**, and that is
 * the point. The port is assigned at run time and written to `$GITHUB_ENV` by the first step of
 * the job, so an unset variable means that step did not run — and quietly falling back to the
 * old fixed port would connect to whatever happens to be on it, or to nothing, with the same
 * silence either way. On a developer's box that port IS the dev database.
 */
function adminDatabaseUrl(): string {
  const configured = process.env.E2E_ADMIN_DATABASE_URL;
  if (configured) return configured;
  if (process.env.CI) {
    throw new Error(
      "E2E_ADMIN_DATABASE_URL is not set. In CI the database port is assigned at run time and written " +
        "to $GITHUB_ENV by the job's first step; unset means that step did not run, and a fixed " +
        "fallback would silently target the wrong database.",
    );
  }
  return "postgres://ever_now:ever_now@localhost:55440/ever_now_admin_e2e";
}

export const E2E_DB = adminDatabaseUrl();
/**
 * A fixed 32-byte key, base64. Fixed rather than random so a failing run is reproducible from the
 * test name alone — the seed it encrypts is per-account and per-run regardless, and this key never
 * leaves a developer's machine or CI's ephemeral database.
 */
export const E2E_TOTP_KEY = Buffer.alloc(32, 7).toString("base64");

async function waitFor(url: string, expect: (r: Response) => boolean, what: string) {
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
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`${what} (${url}) never came up: ${lastError}`);
}

/** True when something already answers — a leaked stack from a crashed run. */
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

function newestMtime(root: string, keep: (file: string) => boolean): number {
  if (!existsSync(root)) return 0;
  let newest = 0;
  for (const entry of readdirSync(root, { withFileTypes: true })) {
    if (entry.name === "node_modules" || entry.name.startsWith(".")) continue;
    const full = path.join(root, entry.name);
    if (entry.isDirectory()) newest = Math.max(newest, newestMtime(full, keep));
    else if (keep(entry.name)) newest = Math.max(newest, statSync(full).mtimeMs);
  }
  return newest;
}

/**
 * Refuse to run against a build older than the source it came from.
 *
 * The same trap `apps/web` records, and it is worth restating because the failure is silent in the
 * dangerous direction: a stale build gives false REDS on new work and false GREENS on a fix — the
 * suite passes because it is still running the code from before the change, and the passing run is
 * taken as proof of the change. Refuse rather than warn: a warning scrolls past a screen of green
 * ticks, and green ticks are precisely what this failure produces.
 */
function refuseStaleBuild() {
  const isSource = (name: string) => /\.(ts|tsx|js|mjs|jsx|css|json|html|svg)$/.test(name);
  const source = Math.max(
    newestMtime(path.join(ADMIN_DIR, "src"), isSource),
    newestMtime(path.join(ADMIN_DIR, "public"), () => true),
    existsSync(path.join(ADMIN_DIR, "serve.mjs"))
      ? statSync(path.join(ADMIN_DIR, "serve.mjs")).mtimeMs
      : 0,
  );
  const built = statSync(path.join(ADMIN_DIR, "dist", "server", "entry-server.js")).mtimeMs;
  if (source > built) {
    throw new Error(
      "The admin build is OLDER than apps/admin/src — this suite would test the previous build.\n" +
        "  Run: pnpm --filter @ever-now/admin build",
    );
  }
}

/**
 * Drops and recreates the suite's database before anything boots.
 *
 * Not tidiness. Several assertions here are about an EMPTY queue — "no appeals, and none can
 * exist yet", "nothing is held" — and those are the assertions that carry D76's and D85's
 * meaning. Against a database that survived the previous run they would pass on the first run
 * and fail on the second, or worse, pass on a queue that is empty for the wrong reason. A fresh
 * database makes an empty queue a fact.
 *
 * It also cannot be done any other way: `p_moderation.appeal` and `p_moderation.submission`
 * refuse DELETE by trigger, deliberately, so there is no truncate to reach for. The API applies
 * its own migrations at boot, so a brand-new database is all this needs to leave behind.
 */
async function recreateDatabase() {
  const target = new URL(E2E_DB);
  const name = target.pathname.slice(1);
  const maintenance = new URL(E2E_DB);
  maintenance.pathname = "/ever_now";
  const { Client } = await import("pg");
  const client = new Client({ connectionString: maintenance.toString() });
  await client.connect();
  try {
    // Terminate anything still attached from a crashed run, or the DROP blocks for ever.
    await client.query(
      "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = $1 AND pid <> pg_backend_pid()",
      [name],
    );
    await client.query(`DROP DATABASE IF EXISTS "${name}"`);
    await client.query(`CREATE DATABASE "${name}" OWNER ${target.username}`);
  } finally {
    await client.end();
  }
}

export default async function globalSetup() {
  if (!existsSync(path.join(ADMIN_DIR, "dist", "server", "entry-server.js"))) {
    run("pnpm", ["run", "build"], ADMIN_DIR, "admin build");
  }
  // ALWAYS: cargo is the authority on whether the binary is current and answers in about a second
  // when it is. An mtime heuristic cannot express "which sources does THIS binary depend on".
  run("cargo", ["build", ...CARGO_PROFILE_ARGS, "-p", "ever-now-api"], REPO, "cargo build");
  await recreateDatabase();
  refuseStaleBuild();

  for (const url of [`${E2E_API}/healthz`, `${E2E_ADMIN}/healthz`]) {
    if (await alreadyListening(url)) {
      throw new Error(
        `something already listens on ${url} — a previous e2e stack leaked. ` +
          "Kill the stray ever-now-api / serve.mjs processes and rerun.",
      );
    }
  }

  const logDir = path.join(ADMIN_DIR, "test-results");
  mkdirSync(logDir, { recursive: true });
  const children: ChildProcess[] = [];
  let stopping = false;
  const start = (
    what: string,
    command: string,
    args: string[],
    cwd: string,
    env: Record<string, string>,
    logName: string,
  ) => {
    const fd = openSync(path.join(logDir, logName), "w");
    const child = spawn(command, args, {
      cwd,
      env: { ...process.env, ...env },
      stdio: ["ignore", fd, fd],
    });
    child.on("exit", (code) => {
      if (!stopping && code !== 0)
        console.error(`[e2e] ${what} exited with ${code}; see test-results/${logName}`);
    });
    children.push(child);
  };

  start(
    "api",
    API_BIN,
    [],
    REPO,
    {
      DATABASE_URL: E2E_DB,
      PORT: "8894",
      // The dev-mail door lets the specs walk the REAL magic-link flow without SMTP. It refuses to
      // boot on a reachable address, because it hands out raw tokens and reads any mailbox — so
      // the bind is loopback, deliberately and explicitly.
      EVER_NOW_BIND: "127.0.0.1",
      EVER_NOW_DEV_MAIL: "1",
      // Without it the whole staff router stays unmounted and every path here answers 404.
      EVER_NOW_TOTP_KEY: E2E_TOTP_KEY,
      EVER_NOW_ADMIN_URL: E2E_ADMIN,
      EVER_NOW_WEB_URL: "http://127.0.0.1:8891",
    },
    "e2e-api.log",
  );
  // Node by its absolute path: no shell, so teardown's kill() reaches the real process.
  start(
    "admin",
    process.execPath,
    [path.join(ADMIN_DIR, "serve.mjs")],
    ADMIN_DIR,
    { PORT: "8895", EVER_NOW_API_URL: E2E_API },
    "e2e-admin.log",
  );

  await waitFor(`${E2E_API}/healthz`, (r) => r.ok, "ever-now-api");
  await waitFor(`${E2E_ADMIN}/healthz`, (r) => r.ok, "admin SSR server");
  // The staff router must actually be mounted. Without this the suite would run forty tests that
  // all fail with "not found", and the cause — one missing environment variable — would be
  // reconstructed from the logs rather than stated.
  const probe = await fetch(`${E2E_API}/v1/staff/me`);
  if (probe.status === 404) {
    throw new Error(
      "/v1/staff is not mounted: the API booted without a usable EVER_NOW_TOTP_KEY, so every page on " +
        "this desk would 404. Nothing here can be tested until it is set.",
    );
  }

  return async () => {
    stopping = true;
    for (const child of children) child.kill();
  };
}
