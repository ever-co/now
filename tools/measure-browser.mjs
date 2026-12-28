// SPDX-License-Identifier: Apache-2.0
/**
 * One Chrome per audit attempt, and none left running by any attempt, whichever way it ended.
 *
 * `tools/measure.mjs` launches a browser for every Lighthouse audit (42 of them in a full CI run)
 * and retries an attempt that threw. This file holds that part. It sits beside the measurement for
 * the same reason `measure-contention.mjs` does: the measurement needs a seeded stack, and this rule
 * needs neither, so `measure-browser.test.mjs` can drive it in seconds. Everything here takes its
 * launcher as an argument; `measure.mjs` passes the real `chrome-launcher`.
 *
 * 🛑 Why the reaping exists. `chromeLauncher.launch()` SPAWNS the browser and only then waits for
 * its DevTools port. When that wait gives up, `launch()` throws, and the browser it spawned keeps
 * running. The caller never got a handle, because `launch()` threw instead of returning one, so the
 * `finally` that kills a browser after an audit had nothing to kill. A browser nobody kills is a
 * live child process, and a live child process keeps node's event loop open. A CI run on
 * 2026-12-12 printed "measurement complete", reported one retried attempt, and then sat for three
 * hours. The only thing left running was that one Chrome, with its renderer, zygote and gpu
 * children; killing its PID let the job finish at once. chrome-launcher still holds such a
 * browser: a failed launch never reaches the code that drops it from chrome-launcher's own list,
 * so `killAll()` reaches the browser this file was never handed. `measure-browser.test.mjs` pins
 * that against the real chrome-launcher, so an upgrade that changes it fails a test instead of
 * hanging CI.
 */
import { setTimeout as delay } from "node:timers/promises";

/** How many times a cell's audit may be ATTEMPTED before the run gives up. */
export const AUDIT_ATTEMPTS = 3;

/**
 * How long `launch()` keeps polling a new browser's DevTools port before it throws: up to 51 TCP
 * connects to 127.0.0.1 (it gives up when the failures pass 50), 500 ms apart.
 *
 * These are chrome-launcher's own defaults. They are written down here so the poll is a number
 * this repository chose and a reader can see, not one a dependency update can change in silence.
 * A browser that misses this window is killed by `retryThrown` and launched again.
 *
 * It is a bound on the polls, NOT on wall-clock time. Each connect has no timeout of its own: one
 * that is refused (nothing listening yet) fails at once, but one that gets no answer at all waits
 * for the kernel's own connect timeout (about two minutes on Linux), which is the `ETIMEDOUT`
 * these launches have died with. A wall-clock deadline around `launch()` cannot be added safely
 * from outside: killing the browser mid-launch deletes its temp profile, chrome-launcher's poller
 * keeps going, and when it gives up it reads `chrome-err.log` from the deleted profile. That throw
 * rejects a promise nobody handles, inside chrome-launcher, and node raises an unhandled rejection
 * as an uncaught exception, which ends the run in `measure.mjs`'s handler. The
 * backstop for a launch that never returns is the CI job's own deadline.
 */
export const LAUNCH_WAIT = Object.freeze({ maxConnectionRetries: 50, connectionPollInterval: 500 });

/**
 * Kills every browser the launcher still holds and reports any it could not kill. Never throws.
 *
 * `killAll()` returns the kills that failed instead of throwing them. Each one is printed, because a
 * browser that could not be killed is the one that will hold the run open. None of them ends the
 * run here: the explicit `process.exit` at the end of `measure.mjs` is the backstop.
 */
export function reapBrowsers(launcher, warn = console.warn) {
  let errors;
  try {
    errors = launcher.killAll();
  } catch (error) {
    errors = [error];
  }
  for (const error of errors ?? []) {
    warn(`! a leftover chrome could not be killed: ${error?.message ?? error}`);
  }
}

/**
 * A fresh browser for `use`, killed when `use` settles, whichever way it settles.
 *
 * One Chrome per audit, launched and killed inside the loop. One long-lived instance for the whole
 * matrix is not reliable: its DevTools socket can die mid-run (ETIMEDOUT on /json/version) after a
 * handful of back-to-back audits — headless Chrome does not survive fourteen sequential Lighthouse
 * sessions reliably. A launch costs about a second; a wedged matrix costs the measurement.
 *
 * The `finally` below covers a throw from `use`. A throw from `launch()` itself never reaches it,
 * which is why `retryThrown` reaps after every throw.
 */
export async function withBrowser(launcher, chromeFlags, use) {
  // `handleSIGINT: false`, because `measure.mjs` owns Ctrl-C. Its SIGINT handler exits, and its
  // exit handler reaps every browser. chrome-launcher's own handler would do the same, but it adds
  // one listener per launch that failed and never removes it, so a run with more than ten failed
  // launches would print a MaxListenersExceeded warning.
  const chrome = await launcher.launch({ chromeFlags, handleSIGINT: false, ...LAUNCH_WAIT });
  try {
    return await use(chrome);
  } finally {
    // Chrome's cleanup can fail on Windows (EPERM on its temp profile); the browser is dead
    // either way and %TEMP% gets swept. A cleanup failure must not fail a passing audit.
    try {
      await chrome.kill();
    } catch (error) {
      console.warn(`! chrome cleanup failed and was ignored: ${error.message}`);
    }
  }
}

/**
 * An attempt that never got started is retried; an attempt that produced a bad score never is.
 *
 * `chromeLauncher.launch()` waits for the new browser to answer on its DevTools port, and on a
 * loaded machine that wait can time out before Chrome is listening. Sampling made this matter:
 * three runs per cell is three times the launches (42, not 14), and two consecutive full-matrix
 * runs died here — at audit 7 and audit 10 — with `ETIMEDOUT`. A gate that trips on Chrome failing
 * to boot tells you nothing about the page, and it would be a poor trade to have made the score
 * steadier by making the job crashier.
 *
 * The distinction this keeps is the one that matters: a thrown attempt observed NOTHING about the
 * page, so re-running it completes a sample rather than shopping for a better number. A low score
 * is a result, `attempt` returns it, and it is never retried. If the throw is real — the page
 * 500s, the URL is wrong — the attempts are exhausted and the original error still fails the run,
 * three times slower than a single attempt. That delay is the price of not failing on a flake, and
 * it is only paid on the way to an error.
 *
 * After EVERY throw, retried or final, the browsers the attempt left behind are killed before
 * anything else happens (see the note at the top of this file). The audits run one at a time, so
 * "every browser the launcher holds" is exactly the browser of the attempt that just threw.
 *
 * `onRetry(attempt, error)` is told about each retry, so a retry is never a silent one. The pause
 * before a retry is `backoffMs × attempt`: an immediate retry asks the same busy machine the same
 * question, and a box that cannot start Chrome this second usually can a few seconds later.
 */
export async function retryThrown(
  attempt,
  { launcher, attempts = AUDIT_ATTEMPTS, backoffMs = 2_000, sleep = delay, onRetry = () => {} },
) {
  for (let n = 1; ; n++) {
    try {
      return await attempt(n);
    } catch (error) {
      reapBrowsers(launcher);
      if (n >= attempts) throw error;
      onRetry(n, error);
      await sleep(backoffMs * n);
    }
  }
}
