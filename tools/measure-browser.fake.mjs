// SPDX-License-Identifier: Apache-2.0
/**
 * A process that uses `tools/measure-browser.mjs` the way `tools/measure.mjs` does, for
 * `measure-browser.test.mjs`. No Lighthouse and no stack. The "browsers" are stand-in processes
 * that never exit on their own, as a real one does not.
 *
 *   node tools/measure-browser.fake.mjs drive <launcher> <pid file> [<stand-in browser>]
 *
 * <launcher>:
 *   fake          chrome-launcher's shape: every launch spawns a browser and adds it to a list that
 *                 only a returned `kill()` or `killAll()` removes it from. The FIRST launch spawns
 *                 its browser and then throws, as chrome-launcher does when the DevTools port never
 *                 answers.
 *   fake-no-reap  the same, with a `killAll()` that kills nothing: the control.
 *   real          the real chrome-launcher, over <stand-in browser>, a script that runs this file
 *                 as `browser`: the first launch never opens its DevTools port, later ones do.
 *   real-no-reap  the same, with chrome-launcher's `killAll()` replaced by one that kills nothing.
 *
 * Every browser PID goes into <pid file>, one per line. When the audit loop is over the driver
 * prints one JSON line with `done: true`, then ENDS ON ITS OWN, with no `process.exit`. Whether
 * this process exits is what the test asks.
 *
 *   node tools/measure-browser.fake.mjs browser <launch number> <chrome flags…>
 *
 * The stand-in browser: it listens on the `--remote-debugging-port` it was given unless it is the
 * first launch, and never exits on its own.
 */
import { spawn } from "node:child_process";
import { appendFileSync } from "node:fs";
import { createServer } from "node:net";

const [role, ...rest] = process.argv.slice(2);

if (role === "browser") {
  const [launch, ...flags] = rest;
  const port = flags.find((f) => f.startsWith("--remote-debugging-port="))?.split("=")[1];
  if (launch !== "1" && port) createServer().listen(Number(port), "127.0.0.1");
  setInterval(() => {}, 60_000);
} else if (role === "drive") {
  await drive(...rest);
} else {
  console.error(`unknown role ${role}: expected "drive" or "browser"`);
  process.exitCode = 2;
}

function fakeLauncher(pidFile, { reaps }) {
  const held = new Set();
  let launches = 0;
  return {
    async launch() {
      launches++;
      const browser = spawn(process.execPath, ["-e", "setInterval(() => {}, 60_000)"], {
        stdio: "ignore",
      });
      appendFileSync(pidFile, `${browser.pid}\n`);
      held.add(browser);
      if (launches === 1) {
        throw new Error("connect ETIMEDOUT 127.0.0.1 (planted: the first launch never answered)");
      }
      return {
        port: 0,
        kill: () => {
          held.delete(browser);
          browser.kill("SIGKILL");
        },
      };
    },
    killAll() {
      if (!reaps) return [];
      for (const browser of held) {
        browser.kill("SIGKILL");
        held.delete(browser);
      }
      return [];
    },
  };
}

async function realLauncher({ reaps }, standIn) {
  const chromeLauncher = await import("chrome-launcher");
  let launches = 0;
  return {
    // Not `LAUNCH_WAIT`'s 25 seconds. The first launch is meant to fail, so it gets 2 s. Every
    // later launch is meant to answer, so it gets 30 s to boot sh and node on a loaded runner: a
    // short window there would fail a second launch for no reason and miscount the retries.
    launch: (options) => {
      launches++;
      return chromeLauncher.launch({
        ...options,
        chromePath: standIn,
        maxConnectionRetries: launches === 1 ? 20 : 300,
        connectionPollInterval: 100,
      });
    },
    killAll: reaps ? chromeLauncher.killAll : () => [],
  };
}

async function drive(kind, pidFile, standIn) {
  const { retryThrown, withBrowser } = await import("./measure-browser.mjs");
  const reaps = !kind.endsWith("-no-reap");
  const launcher = kind.startsWith("real")
    ? await realLauncher({ reaps }, standIn)
    : fakeLauncher(pidFile, { reaps });
  const outcome = {};
  try {
    outcome.result = await retryThrown(
      (attempt) => withBrowser(launcher, [], async () => `audited on attempt ${attempt}`),
      {
        launcher,
        sleep: async () => {},
        onRetry: (attempt, error) => {
          outcome.retried = [...(outcome.retried ?? []), `${attempt}: ${error.message}`];
        },
      },
    );
  } catch (error) {
    outcome.threw = error.message;
  }
  console.log(JSON.stringify({ done: true, ...outcome }));
}
