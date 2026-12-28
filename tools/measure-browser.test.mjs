#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * The browser rule in `tools/measure-browser.mjs`: a launch that throws after spawning its browser
 * must leave no browser running, and the process must still exit on its own.
 *
 * Each case runs `measure-browser.fake.mjs` as its own process, because "does node exit?" can only
 * be asked of a whole process. The driver retries a launch that threw, finishes its audit loop,
 * prints `done`, and then has nothing left to do. Exiting on its own is the pass. Still running is
 * the failure.
 *
 * Every case that must exit is paired with a control that must NOT exit: the same driver with a
 * `killAll()` that kills nothing. If the control exited too, the case proved nothing, because a
 * browser left running would not hold the process open and the reaping would be untested. Each
 * control then kills its leftover browser by PID and checks that the driver exits, the remedy the
 * lead applied by hand in CI.
 *
 * Two launchers. `fake` models chrome-launcher and runs everywhere. `real` is chrome-launcher itself
 * over a stand-in browser (a shell script), so it pins the library behaviour the fix depends on: a
 * failed launch stays in chrome-launcher's own list, and `killAll()` reaches it. It needs `/bin/sh`
 * and process groups, so it is skipped on Windows; CI runs it on Linux.
 *
 * Run: node --test tools/measure-browser.test.mjs (or `node tools/measure.mjs --self-test`, which
 * is what `tools/preflight.sh` calls).
 */

import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";

const FAKE = join(import.meta.dirname, "measure-browser.fake.mjs");
/** How long a driver gets to print `done`, and then to exit: generous, for a loaded runner. */
const DONE_MS = 60_000;
const EXIT_MS = 15_000;
/** How long a control must stay up after `done` to count as held open. */
const HELD_MS = 1_500;

const isAlive = (pid) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error.code === "EPERM";
  }
};

const killQuietly = (pid) => {
  try {
    process.kill(pid, "SIGKILL");
  } catch {
    /* already gone */
  }
};

const readPids = (file) => {
  try {
    return readFileSync(file, "utf8").split("\n").filter(Boolean).map(Number);
  } catch {
    return [];
  }
};

/** Resolves true when `child` exits within `ms`, false when it is still running. */
const exitsWithin = (child, ms) =>
  new Promise((resolve) => {
    if (child.exitCode !== null || child.signalCode !== null) return resolve(true);
    const timer = setTimeout(() => resolve(false), ms);
    child.once("exit", () => {
      clearTimeout(timer);
      resolve(true);
    });
  });

/**
 * Starts the driver and waits for its `done` line. Resolves with the child, the parsed line, and a
 * `cleanup()` that kills the driver and every browser it recorded, for a case that fails midway.
 */
async function startDriver(args, pidFile, t) {
  const child = spawn(process.execPath, [FAKE, "drive", ...args], {
    stdio: ["ignore", "pipe", "pipe"],
  });
  const cleanup = () => {
    for (const pid of readPids(pidFile)) killQuietly(pid);
    killQuietly(child.pid);
  };
  t.after(cleanup);
  let stdout = "";
  let stderr = "";
  child.stderr.on("data", (chunk) => {
    stderr += chunk;
  });
  const done = await new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`no "done" from the driver in ${DONE_MS} ms; stderr:\n${stderr}`)),
      DONE_MS,
    );
    child.stdout.on("data", (chunk) => {
      stdout += chunk;
      // Complete lines only: the last piece may be half a line still on its way.
      const line = stdout
        .split("\n")
        .slice(0, -1)
        .find((l) => l.startsWith("{"));
      if (line) {
        clearTimeout(timer);
        resolve(JSON.parse(line));
      }
    });
    child.once("exit", (code) => {
      clearTimeout(timer);
      reject(new Error(`the driver exited ${code} before "done"; stderr:\n${stderr}`));
    });
  });
  return { child, done, stderr: () => stderr };
}

/** A POSIX shell word for `s`, whatever quotes or spaces it holds. */
const shellWord = (s) => `'${s.replaceAll("'", "'\\''")}'`;

/**
 * The stand-in browser for the real chrome-launcher: a shell script that runs the fake as one.
 *
 * chrome-launcher spawns it with no `error` listener, so a script the kernel refuses to execute
 * would crash the driver and read as a failed reap. A one-line probe runs first, so that case fails
 * here instead, and says what is wrong.
 */
function writeStandIn(dir) {
  const probe = join(dir, "probe");
  writeFileSync(probe, "#!/bin/sh\nexit 0\n", { mode: 0o755 });
  const ran = spawnSync(probe);
  if (ran.error || ran.status !== 0) {
    throw new Error(
      `cannot execute a script in ${dir} (${ran.error?.code ?? `exit ${ran.status}`}): is the ` +
        "temp directory mounted noexec? Point TMPDIR at one that allows execution.",
    );
  }
  const script = join(dir, "chrome");
  writeFileSync(
    script,
    [
      "#!/bin/sh",
      `dir=${shellWord(dir)}`,
      'n=$(( $(cat "$dir/launches" 2>/dev/null || echo 0) + 1 ))',
      'echo "$n" > "$dir/launches"',
      'echo "$$" >> "$dir/pids"',
      `exec ${shellWord(process.execPath)} ${shellWord(FAKE)} browser "$n" "$@"`,
      "",
    ].join("\n"),
    { mode: 0o755 },
  );
  return script;
}

/**
 * A scratch folder, removed after the test. Before removing it, the hook kills every browser PID
 * recorded in it. `t.after` hooks run in the order they were registered, and this one is
 * registered first, so it must not leave that job to a later hook that would find the folder gone.
 */
function scratch(t) {
  const dir = mkdtempSync(join(tmpdir(), "measure-browser-"));
  t.after(() => {
    for (const pid of readPids(join(dir, "pids"))) killQuietly(pid);
    rmSync(dir, { recursive: true, force: true });
  });
  return dir;
}

/** The case: one launch throws, the retry audits, every browser is dead, the driver exits. */
async function exitsWithNoBrowserLeft(t, kind) {
  const dir = scratch(t);
  const pidFile = join(dir, "pids");
  const args = kind === "real" ? [kind, pidFile, writeStandIn(dir)] : [kind, pidFile];
  const { child, done, stderr } = await startDriver(args, pidFile, t);

  assert.equal(
    done.result,
    "audited on attempt 2",
    `the retry must audit; got ${JSON.stringify(done)}`,
  );
  assert.equal(done.retried?.length, 1, "exactly one attempt threw and was retried");
  assert.ok(
    await exitsWithin(child, EXIT_MS),
    `the driver printed "done" and was still running ${EXIT_MS} ms later. A browser left by the ` +
      `failed launch is holding it open (PIDs ${readPids(pidFile).join(", ")}); stderr:\n${stderr()}`,
  );
  assert.equal(child.exitCode, 0, `the driver exited ${child.exitCode}; stderr:\n${stderr()}`);
  const pids = readPids(pidFile);
  assert.equal(pids.length, 2, `two launches, two browsers; recorded ${pids.join(", ")}`);
  assert.deepEqual(
    pids.filter(isAlive),
    [],
    "no browser outlives the driver: neither the failed launch's nor the audited one's",
  );
}

/** The control: the same, with a `killAll()` that kills nothing. It must be held open. */
async function heldOpenWithoutReaping(t, kind) {
  const dir = scratch(t);
  const pidFile = join(dir, "pids");
  const args =
    kind === "real"
      ? [`${kind}-no-reap`, pidFile, writeStandIn(dir)]
      : [`${kind}-no-reap`, pidFile];
  const { child, done, stderr } = await startDriver(args, pidFile, t);

  assert.equal(
    done.result,
    "audited on attempt 2",
    `the retry must audit; got ${JSON.stringify(done)}`,
  );
  assert.equal(
    await exitsWithin(child, HELD_MS),
    false,
    'the control exited after "done" even though the failed launch\'s browser was never killed, ' +
      "so a leftover browser does not hold this driver open and the real case proves nothing",
  );
  const orphans = readPids(pidFile).filter(isAlive);
  assert.equal(orphans.length, 1, `one browser, the failed launch's, is left; alive: ${orphans}`);
  // What unstuck CI by hand: kill that one browser by PID, and the process finishes at once.
  killQuietly(orphans[0]);
  assert.ok(
    await exitsWithin(child, EXIT_MS),
    `killing the orphan (PID ${orphans[0]}) did not let the driver exit; stderr:\n${stderr()}`,
  );
}

const posixOnly = process.platform === "win32" && "the stand-in browser is a /bin/sh script";

test("fake launcher: a launch that throws after spawning leaves no browser, and the process exits", (t) =>
  exitsWithNoBrowserLeft(t, "fake"));

test("fake launcher CONTROL: without the reaping, the failed launch's browser holds the process open", (t) =>
  heldOpenWithoutReaping(t, "fake"));

test(
  "real chrome-launcher: a launch that throws after spawning leaves no browser, and the process exits",
  { skip: posixOnly },
  (t) => exitsWithNoBrowserLeft(t, "real"),
);

test(
  "real chrome-launcher CONTROL: without killAll, the failed launch's browser holds the process open",
  { skip: posixOnly },
  (t) => heldOpenWithoutReaping(t, "real"),
);
