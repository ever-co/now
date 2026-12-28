#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * The contended-sample rule in `tools/measure-contention.mjs`, driven by a fake `cpu.stat`.
 *
 * No cgroup, no Chrome, no stack: every reading comes from a fake reader that maps a path to the
 * text a kernel would have written there, or throws as a missing file does. Each rule that retakes
 * is paired with a control that must NOT retake, because a rule that marks every sample contended
 * would pass every "it retakes" case here while doubling the job and proving nothing.
 *
 * Run: node --test tools/measure-contention.test.mjs (or `node tools/measure.mjs --self-test`,
 * which is what `tools/preflight.sh` calls).
 */

import assert from "node:assert/strict";
import test from "node:test";

import {
  CONTENDED_FLOOR_USEC,
  CPU_STAT_PATHS,
  MAX_RETAKES,
  parseCpuStat,
  takeUncontended,
  throttleDelta,
  throttleReader,
  waitForQuiet,
  wasContended,
} from "./measure-contention.mjs";

/**
 * A cgroup v2 `cpu.stat`, field for field as a CI job's container on the build nodes (kernel 6.8,
 * `cpu.max` 1200000 100000) shows it from inside.
 */
const v2 = (nrThrottled, throttledUsec) =>
  [
    "usage_usec 912345678",
    "user_usec 801234567",
    "system_usec 111111111",
    "core_sched.force_idle_usec 0",
    "nr_periods 48000",
    `nr_throttled ${nrThrottled}`,
    `throttled_usec ${throttledUsec}`,
    "nr_bursts 0",
    "burst_usec 0",
    "",
  ].join("\n");

/** A cgroup v1 `cpu.stat`: same counter, but the time is in nanoseconds. */
const v1 = (nrThrottled, throttledNs) =>
  `nr_periods 48000\nnr_throttled ${nrThrottled}\nthrottled_time ${throttledNs}\n`;

/** The v2 root cgroup, and any cgroup without the cpu controller: usage only, no throttling. */
const v2Root = "usage_usec 912345678\nuser_usec 801234567\nsystem_usec 111111111\n";

/** A fake filesystem: `files` maps path → text, or path → a list of texts served in turn. */
function fakeReader(files) {
  const served = new Map();
  const reads = [];
  const read = (path) => {
    reads.push(path);
    const entry = files[path];
    if (entry === undefined) {
      const error = new Error(`ENOENT: no such file or directory, open '${path}'`);
      error.code = "ENOENT";
      throw error;
    }
    if (!Array.isArray(entry)) return entry;
    const n = served.get(path) ?? 0;
    served.set(path, n + 1);
    return entry[Math.min(n, entry.length - 1)];
  };
  return { read, reads };
}

/** Before and after one sample through the real reader, as `measure.mjs` takes them. */
function measureOneSample(texts) {
  const fake = fakeReader({ [CPU_STAT_PATHS[0]]: texts });
  const reader = throttleReader(fake.read);
  // The locate step reads once; the sample's before and after are the next two readings.
  const before = reader.read();
  const after = reader.read();
  return throttleDelta(before, after);
}

// ── parsing ──────────────────────────────────────────────────────────────────

test("cgroup v2: nr_throttled and throttled_usec are read as they are", () => {
  assert.deepEqual(parseCpuStat(v2(17, 2_400_000)), { nrThrottled: 17, throttledUsec: 2_400_000 });
});

test("cgroup v1: throttled_time is nanoseconds and is converted to microseconds", () => {
  assert.deepEqual(parseCpuStat(v1(3, 45_678_901)), { nrThrottled: 3, throttledUsec: 45_678 });
});

test("a cpu.stat with no throttling fields is unknown, not zero (CONTROL)", () => {
  assert.equal(parseCpuStat(v2Root), null);
  assert.equal(parseCpuStat(""), null);
  assert.equal(parseCpuStat("nr_throttled 4\n"), null, "a count with no time is not a reading");
  assert.equal(parseCpuStat(undefined), null);
});

// ── finding the file ─────────────────────────────────────────────────────────

test("cgroup v2's unified file is preferred over the v1 mounts", () => {
  const fake = fakeReader({
    "/sys/fs/cgroup/cpu.stat": v2(0, 0),
    "/sys/fs/cgroup/cpu,cpuacct/cpu.stat": v1(0, 0),
  });
  assert.equal(throttleReader(fake.read)?.path, "/sys/fs/cgroup/cpu.stat");
});

test("v1 is used when v2 is absent, under either mount name", () => {
  const cpuacct = fakeReader({ "/sys/fs/cgroup/cpu,cpuacct/cpu.stat": v1(0, 0) });
  assert.equal(throttleReader(cpuacct.read)?.path, "/sys/fs/cgroup/cpu,cpuacct/cpu.stat");
  const cpu = fakeReader({ "/sys/fs/cgroup/cpu/cpu.stat": v1(0, 0) });
  assert.equal(throttleReader(cpu.read)?.path, "/sys/fs/cgroup/cpu/cpu.stat");
});

test("a v2 root cgroup falls through to the next path rather than reading as quiet", () => {
  const fake = fakeReader({
    "/sys/fs/cgroup/cpu.stat": v2Root,
    "/sys/fs/cgroup/cpu/cpu.stat": v1(0, 0),
  });
  assert.equal(throttleReader(fake.read)?.path, "/sys/fs/cgroup/cpu/cpu.stat");
});

test("no readable cpu.stat (Windows, macOS) means no reader: today's behaviour (CONTROL)", () => {
  const fake = fakeReader({});
  assert.equal(throttleReader(fake.read), null);
  assert.deepEqual(fake.reads, CPU_STAT_PATHS, "every path was tried, and nothing else");
  const rootOnly = fakeReader({ "/sys/fs/cgroup/cpu.stat": v2Root });
  assert.equal(throttleReader(rootOnly.read), null);
});

// ── the decision ─────────────────────────────────────────────────────────────

test("a sample on a quiet runner is not contended (CONTROL)", () => {
  const delta = measureOneSample([v2(40, 900_000), v2(40, 900_000), v2(40, 900_000)]);
  assert.deepEqual(delta, { nrThrottled: 0, throttledUsec: 0 });
  assert.equal(wasContended(delta), false);
});

test("the observed shape — throttled about 0.9 periods a second for a 20 s sample — is contended", () => {
  // 18 throttled periods; each held the busy run queues for part of a 100 ms period.
  const delta = measureOneSample([v2(40, 900_000), v2(40, 900_000), v2(58, 4_500_000)]);
  assert.deepEqual(delta, { nrThrottled: 18, throttledUsec: 3_600_000 });
  assert.equal(wasContended(delta), true);
});

test("the same throttling read from cgroup v1 is contended as well", () => {
  const fake = fakeReader({
    "/sys/fs/cgroup/cpu,cpuacct/cpu.stat": [v1(0, 0), v1(0, 0), v1(5, 80_000_000)],
  });
  const reader = throttleReader(fake.read);
  const delta = throttleDelta(reader.read(), reader.read());
  assert.deepEqual(delta, { nrThrottled: 5, throttledUsec: 80_000 });
  assert.equal(wasContended(delta), true);
});

test("the floor: just under it stands, at it is retaken", () => {
  assert.equal(CONTENDED_FLOOR_USEC, 10_000, "the floor is justified in the module; change both");
  assert.equal(wasContended({ nrThrottled: 1, throttledUsec: CONTENDED_FLOOR_USEC - 1 }), false);
  assert.equal(wasContended({ nrThrottled: 1, throttledUsec: CONTENDED_FLOOR_USEC }), true);
});

test("no throttled period is no contention, whatever the time field says", () => {
  assert.equal(wasContended({ nrThrottled: 0, throttledUsec: 50_000 }), false);
});

test("a reading lost mid-sample is unknown, and unknown is not contended (CONTROL)", () => {
  const fake = fakeReader({ "/sys/fs/cgroup/cpu.stat": [v2(0, 0), v2(0, 0), "garbage"] });
  const reader = throttleReader(fake.read);
  const delta = throttleDelta(reader.read(), reader.read());
  assert.equal(delta, null);
  assert.equal(wasContended(delta), false);
  assert.equal(wasContended(throttleDelta(null, { nrThrottled: 9, throttledUsec: 9e9 })), false);
});

test("counters that went backwards are not of one cgroup, so not contention", () => {
  const delta = throttleDelta(
    { nrThrottled: 50, throttledUsec: 5_000_000 },
    { nrThrottled: 2, throttledUsec: 7_000_000 },
  );
  assert.equal(delta, null);
  assert.equal(wasContended(delta), false);
});

// ── retake once ──────────────────────────────────────────────────────────────

/** A fake `take` that serves the given samples in order and counts the calls. */
function takes(...samples) {
  let calls = 0;
  const take = async () => samples[calls++];
  return { take, calls: () => calls };
}

test("an uncontended sample is used as it is, and never retaken (CONTROL)", async () => {
  const runs = takes({ perf: 71, contended: false }, { perf: 100, contended: false });
  let pauses = 0;
  const out = await takeUncontended(runs.take, {
    beforeRetake: async () => {
      pauses++;
    },
  });
  assert.deepEqual(out, {
    sample: { perf: 71, contended: false },
    replaced: null,
    overBudget: false,
  });
  assert.equal(runs.calls(), 1, "a low score on a quiet runner is a result, not a retake");
  assert.equal(pauses, 0);
});

test("a contended sample is replaced by one retake, and kept as the replaced one", async () => {
  const runs = takes({ perf: 67, contended: true }, { perf: 100, contended: false });
  const seen = [];
  const out = await takeUncontended(runs.take, {
    beforeRetake: async (first) => {
      seen.push(first.perf);
    },
  });
  assert.deepEqual(out, {
    sample: { perf: 100, contended: false },
    replaced: { perf: 67, contended: true },
    overBudget: false,
  });
  assert.equal(runs.calls(), 2);
  assert.deepEqual(seen, [67], "the caller is told about the contended sample before the retake");
});

test("a contended 100 is retaken too: the decision never looks at the score", async () => {
  const runs = takes({ perf: 100, contended: true }, { perf: 99, contended: false });
  const out = await takeUncontended(runs.take);
  assert.equal(out.sample.perf, 99);
  assert.equal(runs.calls(), 2);
});

test("the retake stands even when it was contended as well: ONCE, never a loop", async () => {
  const runs = takes(
    { perf: 67, contended: true },
    { perf: 85, contended: true },
    { perf: 100, contended: false },
  );
  const out = await takeUncontended(runs.take);
  assert.deepEqual(out.sample, { perf: 85, contended: true });
  assert.equal(runs.calls(), 2);
});

test("past the run's budget a contended sample stands, and says why", async () => {
  const runs = takes({ perf: 67, contended: true }, { perf: 100, contended: false });
  let pauses = 0;
  const out = await takeUncontended(runs.take, {
    mayRetake: () => false,
    beforeRetake: async () => {
      pauses++;
    },
  });
  assert.deepEqual(out, {
    sample: { perf: 67, contended: true },
    replaced: null,
    overBudget: true,
  });
  assert.equal(runs.calls(), 1);
  assert.equal(pauses, 0);
});

test("the budget is the one the module documents", () => {
  assert.equal(MAX_RETAKES, 8, "the budget is justified in the module; change both");
});

// ── waiting for quiet before a retake ────────────────────────────────────────

/** A reader serving cumulative readings in turn, and a sleep that only counts. */
function quietRig(...readings) {
  let n = 0;
  const reader = { read: () => readings[Math.min(n++, readings.length - 1)] };
  const slept = [];
  const sleep = async (ms) => {
    slept.push(ms);
  };
  return { reader, sleep, slept };
}
const at = (nrThrottled, throttledUsec) => ({ nrThrottled, throttledUsec });

test("a runner already quiet is waited on for one window only (CONTROL)", async () => {
  const rig = quietRig(at(10, 900_000), at(10, 900_000));
  const out = await waitForQuiet(rig.reader, { sleep: rig.sleep });
  assert.deepEqual(out, { waitedMs: 2_000, quiet: true });
  assert.deepEqual(rig.slept, [2_000]);
});

test("the wait lasts until a window passes with no throttled period", async () => {
  // Two windows still throttled (even a small one counts here), then a quiet one.
  const rig = quietRig(
    at(10, 900_000),
    at(14, 1_300_000),
    at(14, 1_300_000),
    at(15, 1_302_000),
    at(15, 1_302_000),
    at(15, 1_302_000),
  );
  const out = await waitForQuiet(rig.reader, { sleep: rig.sleep });
  assert.deepEqual(out, { waitedMs: 6_000, quiet: true });
});

test("the wait is bounded when the neighbour never stops", async () => {
  let n = 0;
  const reader = { read: () => at(n, n++ * 100_000) };
  const slept = [];
  const out = await waitForQuiet(reader, {
    sleep: async (ms) => {
      slept.push(ms);
    },
  });
  assert.deepEqual(out, { waitedMs: 20_000, quiet: false });
  assert.equal(slept.length, 10);
});

test("a reading lost while waiting ends the wait rather than spinning", async () => {
  const rig = quietRig(at(10, 900_000), null);
  const out = await waitForQuiet(rig.reader, { sleep: rig.sleep });
  assert.deepEqual(out, { waitedMs: 2_000, quiet: false });
});
