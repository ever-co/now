// SPDX-License-Identifier: Apache-2.0
/**
 * Was a Lighthouse sample taken while the machine had paused this job?
 *
 * `tools/measure.mjs` gates on the median of three samples per cell, which absorbs ONE contended
 * run and not two. One CI run failed on stats (mobile) at 100/67/85
 * — TBT 29 ms, 7860 ms, 516 ms — while every other cell scored 100 three times. The runner's
 * metrics give the reason: the job's container (CPU limit 12) was CFS-throttled at about 0.9
 * periods a second (of 10) in exactly the minute those two samples ran, and at about zero in every
 * other minute. The page did not change between run 1 and run 2; the machine stopped running it.
 *
 * The kernel already counts that pause for the job's own cgroup, in `cpu.stat`. Reading it before
 * and after each sample turns "the runner was busy" from a guess into an observation, so a paused
 * sample can be taken once more instead of deciding the cell. Everything here is pure or takes its
 * reader as an argument, so `measure-contention.test.mjs` drives it with a fake `cpu.stat` and no
 * machine; `measure.mjs` holds the I/O.
 */
import { readFileSync } from "node:fs";

/**
 * The least throttled time, in microseconds, that marks a sample as contended: 10 ms.
 *
 * Why this number. A mobile cell fails the gate by a TBT of 200 ms (that scores 0.9, which costs 3
 * of the 30 points TBT carries: 97 < 98), and the pages sit at 0-35 ms, so about 170 ms of added
 * blocking time is enough. The mobile run multiplies observed main-thread task time by 4, so about
 * 40 ms of pause on Chrome's main thread can do that on its own. `throttled_usec` is summed over
 * every run queue the kernel held, so a pause of X ms on any one thread shows up as at least X ms
 * here. A floor of 10 ms — a quarter of that pause — therefore retakes every sample in which a
 * pause big enough to trip the gate could have happened, with room to spare, and a delta below it
 * proves no thread was held for even 10 ms.
 *
 * Why not zero. The rule should name a pause that can move a score, not any throttle the kernel
 * recorded. Why the exact value barely matters: a quiet runner reads 0 (no throttled period at
 * all), and a contended one reads hundreds of milliseconds to seconds — at 0.9 throttled periods a
 * second, each holding the busy run queues for up to the rest of a 100 ms period, a sample of
 * twenty-odd seconds collects far more than 10 ms. Erring low costs one more Lighthouse run, once
 * per sample at most.
 */
export const CONTENDED_FLOOR_USEC = 10_000;

/**
 * Where the job's own cgroup keeps its CPU accounting, in the order tried.
 *
 * cgroup v2 first (one unified file; inside a container with its own cgroup namespace, which is
 * the containerd default on v2, it is the container's cgroup). Then the two names cgroup v1 mounts
 * its cpu controller under.
 */
export const CPU_STAT_PATHS = [
  "/sys/fs/cgroup/cpu.stat",
  "/sys/fs/cgroup/cpu,cpuacct/cpu.stat",
  "/sys/fs/cgroup/cpu/cpu.stat",
];

/**
 * `{ nrThrottled, throttledUsec }` out of a `cpu.stat`, or null when it carries no throttling.
 *
 * v2 reports `throttled_usec`; v1 reports `throttled_time` in NANOseconds, converted here so the
 * floor means the same thing on both. A file without these fields — the v2 root cgroup, or a cgroup
 * whose cpu controller is not enabled — is null rather than zeros: zeros would read as "measured and
 * quiet" when nothing was measured.
 */
export function parseCpuStat(text) {
  if (typeof text !== "string") return null;
  const fields = new Map();
  for (const line of text.split("\n")) {
    const [key, value] = line.trim().split(/\s+/);
    if (key && value !== undefined && /^\d+$/.test(value)) fields.set(key, Number(value));
  }
  const nrThrottled = fields.get("nr_throttled");
  if (nrThrottled === undefined) return null;
  if (fields.has("throttled_usec")) {
    return { nrThrottled, throttledUsec: fields.get("throttled_usec") };
  }
  if (fields.has("throttled_time")) {
    return { nrThrottled, throttledUsec: Math.floor(fields.get("throttled_time") / 1000) };
  }
  return null;
}

const readText = (path) => readFileSync(path, "utf8");

/**
 * A reader for the first `cpu.stat` that parses, or null when none does.
 *
 * Null is the Windows and macOS answer (no such file) and the answer for a cgroup with no throttling
 * fields, and the caller treats it as "cannot tell", which is today's behaviour: nothing is retaken.
 * The path is fixed once found, so a before and an after are always readings of the same file.
 */
export function throttleReader(readFile = readText, paths = CPU_STAT_PATHS) {
  for (const path of paths) {
    let reading;
    try {
      reading = parseCpuStat(readFile(path));
    } catch {
      continue;
    }
    if (!reading) continue;
    return {
      path,
      read() {
        try {
          return parseCpuStat(readFile(path));
        } catch {
          return null;
        }
      },
    };
  }
  return null;
}

/**
 * How much throttling happened between two readings, or null when it cannot be told.
 *
 * A counter that went BACKWARDS is null too: these only ever grow, so a smaller number means the
 * two readings are not of the same cgroup, and a delta between unrelated counters is not a fact.
 */
export function throttleDelta(before, after) {
  if (!before || !after) return null;
  const nrThrottled = after.nrThrottled - before.nrThrottled;
  const throttledUsec = after.throttledUsec - before.throttledUsec;
  if (nrThrottled < 0 || throttledUsec < 0) return null;
  return { nrThrottled, throttledUsec };
}

/**
 * The decision: the job was throttled during the sample, by at least the floor.
 *
 * Read from the kernel's counters only, never from the score. A sample is retaken because the
 * machine paused it, not because it came out low — a contended 100 is retaken as well, and a slow
 * sample on a quiet machine stands. That is the line between completing a sample and shopping for a
 * better number. Unknown (null) is not contended.
 */
export function wasContended(delta) {
  if (!delta) return false;
  return delta.nrThrottled > 0 && delta.throttledUsec >= CONTENDED_FLOOR_USEC;
}

/**
 * The most samples one measurement retakes: 8.
 *
 * The job is already long — a full run takes about 56 minutes, 37 of them seeding — and a runner
 * throttled for the whole matrix would otherwise add a retake, and a wait, to every one of 66
 * samples. Eight covers a typical burst (two consecutive samples) several times over, and costs
 * at most about five minutes: 8 × (a 20 s wait for quiet + a 10-20 s sample). Past it, a contended
 * sample stands in the median, and the report says so.
 */
export const MAX_RETAKES = 8;

/**
 * Takes a sample, and takes it ONCE more when the first was contended and the budget allows.
 *
 * `take` resolves to a sample carrying `contended`. The retake stands whatever it shows, contended
 * included: a second retake would let a busy runner stretch the job without bound, and a bounded
 * job that sometimes still fails is the honest trade. `mayRetake` says whether the run's budget
 * has room; `beforeRetake` runs between the two, for the caller's report and pause. Resolves to the
 * sample the median uses, the one it replaced (or null), and whether a retake was refused for want
 * of budget.
 */
export async function takeUncontended(
  take,
  { mayRetake = () => true, beforeRetake = async () => {} } = {},
) {
  const first = await take();
  if (!first.contended) return { sample: first, replaced: null, overBudget: false };
  if (!mayRetake()) return { sample: first, replaced: null, overBudget: true };
  await beforeRetake(first);
  return { sample: await take(), replaced: first, overBudget: false };
}

/**
 * Waits until the job goes one short window without a throttled period, or until `maxMs`.
 *
 * A retake straight into the burst that spoiled the first sample is barely a retake: a typical
 * burst covers two consecutive samples, about 35 seconds. So the retake waits for a quiet
 * window — 2 s with no throttled period at all, a stricter test than the floor, because what is
 * wanted is the neighbour gone rather than merely small — and gives up after 20 s, so the wait is
 * bounded whatever the neighbour does. An unreadable window ends the wait: there is nothing to
 * wait FOR. Resolves to how long it waited and whether it found quiet.
 */
export async function waitForQuiet(reader, { sleep, windowMs = 2_000, maxMs = 20_000 }) {
  let waitedMs = 0;
  while (waitedMs < maxMs) {
    const before = reader.read();
    await sleep(windowMs);
    waitedMs += windowMs;
    const delta = throttleDelta(before, reader.read());
    if (!delta) return { waitedMs, quiet: false };
    if (delta.nrThrottled === 0) return { waitedMs, quiet: true };
  }
  return { waitedMs, quiet: false };
}
