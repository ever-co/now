// SPDX-License-Identifier: Apache-2.0
// The self-test for `tools/openrouter-live-check.mjs`. No network and no key: every case either
// calls a pure function or drives the whole run against a fake OpenRouter
// (`openrouter-live-check.fake.mjs`), and the fake is the only `fetch` any case gets. `preflight.sh`
// runs this through `--self-test`; the live check itself never runs there.
//
// Each guard is paired with a control, because a guard that refuses everything also passes a test
// that only checks refusals.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";

import {
  catalogue,
  clock,
  endpoint,
  FAKE_KEY,
  FLASH,
  fakeOpenRouter,
  LUNA,
  makeWav,
  SPEECH,
  zdrList,
} from "./openrouter-live-check.fake.mjs";
import {
  applySseLine,
  assertRetentionShape,
  BALANCE_FLOOR_USD,
  Budget,
  BudgetError,
  balanceRefusal,
  CHAT_MODELS,
  ceilingProbeBody,
  chatBody,
  classify,
  EXIT,
  exitCodeFor,
  GIVE_UP_AFTER,
  isRateLimit,
  isRetryable,
  LIVE_KEY_ENV,
  MODERATION_KEY_ENV,
  OPT_IN_ENV,
  PROMPTS,
  percentile,
  priceCeiling,
  RETENTION,
  redact,
  refusal,
  runLive,
  STT_CANDIDATES,
  solidPng,
  summariseEndpoints,
  verdict,
  wavSeconds,
} from "./openrouter-live-check.mjs";

const SCRIPT = join(import.meta.dirname, "openrouter-live-check.mjs");
const FAKE = join(import.meta.dirname, "openrouter-live-check.fake.mjs");
const GATEWAY = join(
  import.meta.dirname,
  "..",
  "crates",
  "plugins",
  "model-openrouter",
  "src",
  "lib.rs",
);
const MODERATION_KEY = "sk-or-v1-moderation-9876543210-fake-self-test-key";
const LUNA_CAP = CHAT_MODELS.find((model) => model.id === LUNA).rateLimitCap;

test("the fake names the same models the tool pins (or every run below tests other ids)", () => {
  assert.deepEqual(
    CHAT_MODELS.map((model) => model.id),
    [FLASH, LUNA],
  );
  assert.deepEqual([...STT_CANDIDATES], [...SPEECH]);
});

// ── the guard in front of every live run ────────────────────────────────────────────────────────

const LIVE = { [LIVE_KEY_ENV]: FAKE_KEY, [OPT_IN_ENV]: "1" };

test("refuses without the explicit opt-in, and allows the same env with it (control)", () => {
  const env = { [LIVE_KEY_ENV]: FAKE_KEY };
  assert.match(refusal(env), new RegExp(OPT_IN_ENV));
  assert.match(refusal({ ...env, [OPT_IN_ENV]: "true" }), new RegExp(OPT_IN_ENV));
  assert.equal(refusal({ ...env, [OPT_IN_ENV]: "1" }), null);
});

test("refuses in CI even when opted in", () => {
  assert.match(refusal({ ...LIVE, CI: "true" }), /CI is set/);
  assert.match(refusal({ ...LIVE, GITHUB_ACTIONS: "true" }), /GITHUB_ACTIONS is set/);
});

test("reads only the dedicated key: the moderation key alone is refused, not borrowed", () => {
  assert.match(refusal({ [OPT_IN_ENV]: "1" }), new RegExp(LIVE_KEY_ENV));
  assert.match(refusal({ [OPT_IN_ENV]: "1", [LIVE_KEY_ENV]: "  " }), new RegExp(LIVE_KEY_ENV));
  assert.match(
    refusal({ [OPT_IN_ENV]: "1", [MODERATION_KEY_ENV]: MODERATION_KEY }),
    new RegExp(LIVE_KEY_ENV),
  );
});

test("refuses the moderation key under the dedicated name; a different key passes (control)", () => {
  const both = { [OPT_IN_ENV]: "1", [MODERATION_KEY_ENV]: MODERATION_KEY };
  assert.match(refusal({ ...both, [LIVE_KEY_ENV]: MODERATION_KEY }), /same key/);
  assert.match(refusal({ ...both, [LIVE_KEY_ENV]: ` ${MODERATION_KEY}\n` }), /same key/);
  assert.equal(refusal({ ...both, [LIVE_KEY_ENV]: FAKE_KEY }), null);
});

test("refuses a balance that cannot absorb the ceiling plus the floor, or cannot be read", () => {
  assert.match(balanceRefusal({ error: "GET /credits answered 403" }, 1), /could not be read/);
  assert.match(balanceRefusal({ remainingUsd: Number.NaN }, 1), /could not be read/);
  assert.match(balanceRefusal({ remainingUsd: 0.196 }, 1), /refusing to run: the account has/);
  assert.match(balanceRefusal({ remainingUsd: 1 + BALANCE_FLOOR_USD - 0.01 }, 1), /floor/);
  // Control: exactly enough is enough.
  assert.equal(balanceRefusal({ remainingUsd: 1 + BALANCE_FLOOR_USD }, 1), null);
});

// The process-level proof: the entry point exits before anything can reach the network. A preload
// replaces `fetch` with a tripwire that exits 99, so a refusal that came after a request would be
// seen, not assumed. The control runs the tripwire itself and requires it to fire. The base URL is
// pinned to a closed local port as well, so a preload that failed to load still reaches nothing.
const TRIPWIRE = `data:text/javascript,globalThis.fetch=()=>{process.stdout.write("NETWORK");process.exit(99)}`;
const NOWHERE = "http://127.0.0.1:9";

function runScript(env, args = [], preload = TRIPWIRE) {
  const drop = ["CI", "GITHUB_ACTIONS", OPT_IN_ENV, LIVE_KEY_ENV, MODERATION_KEY_ENV];
  const clean = Object.fromEntries(
    Object.entries(process.env).filter(([name]) => !drop.includes(name)),
  );
  return spawnSync(process.execPath, ["--import", preload, SCRIPT, ...args], {
    env: { ...clean, OPENROUTER_BASE_URL: NOWHERE, ...env },
    encoding: "utf8",
  });
}

test("the entry point refuses with exit 2 and sends nothing: no opt-in, CI, no key, the moderation key", () => {
  for (const env of [
    { [LIVE_KEY_ENV]: FAKE_KEY },
    { ...LIVE, CI: "true" },
    { [OPT_IN_ENV]: "1", [MODERATION_KEY_ENV]: MODERATION_KEY },
    { ...LIVE, [LIVE_KEY_ENV]: MODERATION_KEY, [MODERATION_KEY_ENV]: MODERATION_KEY },
  ]) {
    const run = runScript(env);
    assert.equal(run.status, EXIT.refused, `expected a refusal, got ${run.status}: ${run.stderr}`);
    assert.doesNotMatch(run.stdout, /NETWORK/);
    assert.doesNotMatch(`${run.stdout}${run.stderr}`, /0123456789abcdef|9876543210/);
  }
});

test("control: the tripwire does fire when the run is allowed to start", () => {
  const run = runScript({ ...LIVE, [MODERATION_KEY_ENV]: MODERATION_KEY });
  assert.equal(
    run.status,
    99,
    "the tripwire must catch the first request, or the test above proves nothing",
  );
  assert.match(run.stdout, /NETWORK/);
});

// ── what every request carries ──────────────────────────────────────────────────────────────────

test("every body carries data_collection=deny and zdr=true, and never require_parameters", () => {
  for (const shape of [
    { model: FLASH, messages: [], maxTokens: 8 },
    { model: LUNA, messages: [], maxTokens: 8, tools: [], stream: true },
    { model: FLASH, messages: [], maxTokens: 8, only: "together" },
  ]) {
    const body = chatBody(shape);
    assert.equal(body.provider.data_collection, "deny");
    assert.equal(body.provider.zdr, true);
    assert.equal(Object.hasOwn(body.provider, "require_parameters"), false);
    assert.equal(Object.hasOwn(body, "temperature"), false, "no temperature unless asked for");
    assert.doesNotThrow(() => assertRetentionShape(body));
  }
  const pinned = chatBody({ model: FLASH, messages: [], maxTokens: 8, only: "siliconflow/fp8" });
  assert.deepEqual(pinned.provider.only, ["siliconflow/fp8"]);
  assert.equal(pinned.provider.allow_fallbacks, false);
});

test("assertRetentionShape refuses each forbidden shape", () => {
  const good = chatBody({ model: FLASH, messages: [], maxTokens: 8 });
  const planted = [
    [{ ...good, provider: { data_collection: "allow", zdr: true } }, /data_collection/],
    [{ ...good, provider: { data_collection: "deny" } }, /zdr/],
    [{ ...good, provider: { ...RETENTION, require_parameters: true } }, /require_parameters/],
    [{ ...good, provider: { ...RETENTION, require_parameters: false } }, /require_parameters/],
    [{ ...good, model: "~deepseek/deepseek-flash-latest" }, /not one of the ids/],
    [{ ...good, model: "openai/gpt-5.6-luna-pro" }, /not one of the ids/],
    [{ ...good, provider: undefined }, /data_collection/],
  ];
  for (const [body, why] of planted) assert.throws(() => assertRetentionShape(body), why);
});

test("the max_tokens=8 probe is the gateway's verify_retention body, temperature 0 included", () => {
  const source = readFileSync(GATEWAY, "utf8");
  const start = source.indexOf("pub async fn verify_retention");
  assert.ok(start >= 0, "verify_retention must exist, or this comparison is vacuous");
  const block = source.slice(start, source.indexOf("});", start));
  const field = (name) => block.match(new RegExp(`"${name}":\\s*([^,\\n]+)`))?.[1]?.trim();
  // Control: the parse found the gateway's values, not nothing.
  assert.equal(field("max_tokens"), "8");
  assert.equal(field("temperature"), "0");
  const body = ceilingProbeBody(FLASH);
  assert.equal(body.max_tokens, Number(field("max_tokens")));
  assert.equal(body.temperature, Number(field("temperature")));
  assert.equal(JSON.stringify(body.messages[0].content), field("content").replace(/\s*}.*$/, ""));
  assert.deepEqual(body.provider, { data_collection: "deny", zdr: true });
  assert.doesNotThrow(() => assertRetentionShape(body));
});

// ── secrets ─────────────────────────────────────────────────────────────────────────────────────

test("redact removes the key and anything key-shaped; other text is untouched (control)", () => {
  const leaked = `Authorization: Bearer ${FAKE_KEY} and sk-or-v1-somethingelse`;
  const out = redact(leaked, [FAKE_KEY]);
  assert.doesNotMatch(out, /sk-or/);
  assert.doesNotMatch(out, /0123456789abcdef/);
  const plain = "Morph served in 4627 ms";
  assert.equal(redact(plain, [FAKE_KEY]), plain);
});

// ── money ───────────────────────────────────────────────────────────────────────────────────────

test("the budget admits a call under the ceiling and refuses one over it", () => {
  const budget = new Budget(1);
  assert.doesNotThrow(() => budget.admit(0.4, "a call"));
  budget.settle(0.7, 0.4);
  assert.throws(() => budget.admit(0.31, "the next call"), BudgetError);
  assert.doesNotThrow(() => budget.admit(0.29, "a smaller call"));
});

test("a call that reports no cost is charged its worst case, and an overshoot stops the run", () => {
  const budget = new Budget(1);
  assert.deepEqual(budget.settle(undefined, 0.25), { charged: 0.25, reported: false });
  assert.deepEqual(budget.settle(0.1, 0.25), { charged: 0.1, reported: true });
  assert.throws(() => budget.settle(0.9, 0.2), BudgetError);
  assert.throws(() => new Budget(0), BudgetError);
  assert.throws(() => new Budget(1).admit(Number.NaN, "unpriced"), BudgetError);
});

test("the price ceiling includes overrides, internal reasoning and cache writes", () => {
  const endpoints = [
    { pricing: { prompt: "0.0000003", completion: "0.0000012" } },
    {
      pricing: {
        prompt: "0.0000002",
        completion: "0.0000012",
        overrides: [{ min_prompt_tokens: 272000, prompt: "0.0000004", completion: "0.0000018" }],
      },
    },
    { pricing: { prompt: "0.0000001", completion: "0.000001", internal_reasoning: "0.000002" } },
  ];
  const ceiling = priceCeiling(endpoints);
  assert.equal(ceiling.prompt, 0.0000004);
  assert.equal(ceiling.completion, 0.000002);
  assert.deepEqual(ceiling.unpricedFields, []);
  // Control: without the override and the reasoning price, the ceiling is the base prices.
  assert.equal(priceCeiling([endpoints[0]]).prompt, 0.0000003);
  assert.equal(priceCeiling([endpoints[0]]).completion, 0.0000012);

  // Luna's `azure/us` listing as observed: a cache write above the prompt rate, in an override.
  const azureUs = {
    pricing: {
      prompt: "0.00000022",
      completion: "0.00000132",
      input_cache_read: "0.000000022",
      overrides: [
        {
          min_prompt_tokens: 272000,
          prompt: "0.00000044",
          completion: "0.00000198",
          input_cache_read: "0.000000044",
          input_cache_write: "0.00000055",
        },
      ],
    },
  };
  assert.equal(priceCeiling([azureUs]).prompt, 0.00000055);
  assert.equal(priceCeiling([azureUs]).completion, 0.00000198);
});

test("the price ceiling carries per-request and per-image prices, and names fields it cannot price", () => {
  const ceiling = priceCeiling([
    { pricing: { prompt: "0.0000003", completion: "0.0000012", request: "0.001", image: "0.002" } },
    {
      pricing: { prompt: "0.0000003", completion: "0.0000012", web_search: "0.004", discount: 0.4 },
    },
  ]);
  assert.equal(ceiling.request, 0.001);
  assert.equal(ceiling.image, 0.002);
  assert.deepEqual(ceiling.unpricedFields, ["web_search"], "discount is not a price (control)");
});

// ── reading answers ─────────────────────────────────────────────────────────────────────────────

test("an empty, filtered or cut-off completion is a failed attempt, never an answer (D104 c2)", () => {
  const base = { httpStatus: 200, error: null, toolCalls: [], finishReason: "stop" };
  assert.equal(classify({ ...base, content: "" }), "empty");
  assert.equal(classify({ ...base, content: "  \n" }), "empty");
  assert.equal(classify({ ...base, content: "ok" }), "answer");
  assert.equal(classify({ ...base, content: "", toolCalls: [{ id: "c" }] }), "tool_calls");
  assert.equal(
    classify({ ...base, content: "187 chars", finishReason: "content_filter" }),
    "content_filter",
  );
  assert.equal(classify({ ...base, content: "half an answ", finishReason: "length" }), "truncated");
  assert.equal(
    classify({ ...base, content: "", toolCalls: [{ id: "c" }], finishReason: "length" }),
    "truncated",
  );
  assert.equal(classify({ ...base, content: "", finishReason: "length" }), "empty");
  assert.equal(classify({ ...base, content: "", error: { code: 429 } }), "upstream_error");
  assert.equal(classify({ ...base, httpStatus: 404, content: "" }), "http_error");
  assert.equal(classify({ ...base, transportError: "timeout", content: "" }), "timeout");
});

test("a rate limit or a 5xx is retried; a routing refusal and an answer are not", () => {
  const base = { httpStatus: 200, error: null, toolCalls: [], content: "" };
  assert.equal(isRetryable({ ...base, error: { code: 429 } }), true);
  assert.equal(isRetryable({ ...base, httpStatus: 503 }), true);
  assert.equal(isRetryable({ ...base, transportError: "timeout" }), true);
  assert.equal(isRetryable({ ...base, httpStatus: 404 }), false);
  assert.equal(isRetryable({ ...base, content: "ok" }), false);
  assert.equal(isRateLimit({ ...base, error: { code: 429 } }), true);
  assert.equal(isRateLimit({ ...base, httpStatus: 429 }), true);
  assert.equal(isRateLimit({ ...base, httpStatus: 503 }), false);
});

test("the stream reader keeps usage, tool-call fragments, the first-token time and an in-stream 429", () => {
  const state = {
    provider: null,
    servedModel: null,
    error: null,
    firstTokenMs: null,
    content: "",
    reasoningChars: 0,
    toolCalls: [],
    finishReason: null,
    usage: null,
  };
  const event = (body) => `data: ${JSON.stringify({ provider: "Morph", model: FLASH, ...body })}`;
  applySseLine(state, ": OPENROUTER PROCESSING", 5);
  applySseLine(state, event({ choices: [{ delta: { content: "", role: "assistant" } }] }), 10);
  assert.equal(state.firstTokenMs, null, "an empty delta is not a token");
  applySseLine(state, event({ choices: [{ delta: { content: "", reasoning: "We" } }] }), 40);
  applySseLine(
    state,
    event({
      choices: [
        {
          delta: {
            tool_calls: [
              {
                index: 0,
                id: "call_1",
                type: "function",
                function: { name: "search_sellers", arguments: '{"que' },
              },
            ],
          },
        },
      ],
    }),
    60,
  );
  applySseLine(
    state,
    event({
      choices: [{ delta: { tool_calls: [{ index: 0, function: { arguments: 'ry":"x"}' } }] } }],
    }),
    70,
  );
  applySseLine(
    state,
    event({
      choices: [{ delta: { content: "" }, finish_reason: "tool_calls" }],
      usage: { prompt_tokens: 37, completion_tokens: 30, cost: 0.00002 },
    }),
    90,
  );
  applySseLine(state, "data: [DONE]", 91);
  assert.equal(state.firstTokenMs, 40);
  assert.equal(state.reasoningChars, 2);
  assert.equal(state.toolCalls[0].function.name, "search_sellers");
  assert.equal(state.toolCalls[0].function.arguments, '{"query":"x"}');
  assert.equal(state.finishReason, "tool_calls");
  assert.equal(state.usage.cost, 0.00002);
  assert.equal(state.provider, "Morph");
  assert.equal(state.servedModel, FLASH);
  assert.equal(state.error, null);

  applySseLine(
    state,
    `data: ${JSON.stringify({ provider: "Azure", choices: [], error: { code: 429, message: "rate-limited upstream", metadata: { error_type: "rate_limit_exceeded" } } })}`,
    100,
  );
  assert.deepEqual(state.error, { code: 429, type: "rate_limit_exceeded" });

  // An error that names its provider only in metadata still says who received the request.
  const fresh = { ...state, provider: null, error: null };
  applySseLine(
    fresh,
    `data: ${JSON.stringify({ error: { code: 502, metadata: { provider_name: "Relace", raw: "prompt text" } } })}`,
    5,
  );
  assert.equal(fresh.provider, "Relace");
  assert.doesNotMatch(JSON.stringify(fresh), /prompt text/);
});

test("percentile is nearest-rank, and says nothing for no data", () => {
  const values = Array.from({ length: 20 }, (_, i) => i + 1);
  assert.equal(percentile(values, 50), 10);
  assert.equal(percentile(values, 95), 19);
  assert.equal(percentile(values, 100), 20);
  assert.equal(percentile([null, Number.NaN], 50), null);
});

test("the probe image is a real PNG and the WAV reader measures a synthetic file", () => {
  const png = solidPng(4, [255, 0, 0]);
  assert.deepEqual([...png.subarray(0, 8)], [137, 80, 78, 71, 13, 10, 26, 10]);
  assert.equal(png.readUInt32BE(16), 4);
  // 16 kHz, 16-bit mono is 32,000 bytes a second.
  assert.equal(wavSeconds(makeWav(16000, 64000)), 2);
  assert.equal(wavSeconds(Buffer.from("not audio at all")), null);
});

test("an endpoint counts as zero-retention only when the list holds that exact endpoint", () => {
  const facts = summariseEndpoints(FLASH, catalogue(FLASH), zdrList());
  assert.equal(facts.zdrEndpointCount, 3);
  assert.deepEqual(facts.zdrCompanies, ["BaseTen", "SiliconFlow"]);
  assert.deepEqual(facts.zdrTags, ["baseten/fp8", "siliconflow/fp8"]);
  const offList = facts.endpoints.find((row) => row.provider === "DeepSeek");
  assert.equal(offList.zdr, false);
  assert.equal(facts.endpoints.find((row) => row.provider === "SiliconFlow").listsTools, false);
  assert.deepEqual(offList.pricing, catalogue(FLASH).data.endpoints[3].pricing, "raw pricing kept");
});

// ── the whole run, against a fake OpenRouter ────────────────────────────────────────────────────

function run(fake, options, env = LIVE) {
  const lines = [];
  return runLive({
    env,
    fetchImpl: fake.fetch,
    now: clock(),
    sleep: async () => {},
    log: (line) => lines.push(line),
    options: { prompts: 3, maxUsd: 1, skipProbes: false, ...options },
  }).then((report) => Object.assign(report, { lines }));
}

test("a full run sends only retention-filtered bodies, never logs a key, settles its spend and proves both models", async () => {
  const fake = fakeOpenRouter();
  const report = await run(fake, {}, { ...LIVE, [MODERATION_KEY_ENV]: MODERATION_KEY });
  const chats = fake.posts.filter((post) => post.path === "/chat/completions");
  assert.ok(chats.length > 0, "the run must have sent chat calls, or the checks below are vacuous");
  for (const post of chats) {
    assert.equal(post.body.provider.data_collection, "deny");
    assert.equal(post.body.provider.zdr, true);
    assert.equal(Object.hasOwn(post.body.provider, "require_parameters"), false);
  }
  const eightTokens = chats.filter((post) => post.body.max_tokens === 8);
  assert.equal(eightTokens.length, 6);
  for (const post of eightTokens) assert.equal(post.body.temperature, 0);
  assert.equal(report.stopped, null);
  assert.equal(report.failed, null);
  assert.equal(report.breach, null);
  assert.ok(
    report.probes.some(
      (probe) => probe.kind === "no-tools-control" && probe.pinnedTag === "siliconflow/fp8",
    ),
  );
  assert.equal(
    report.probes.filter((probe) => probe.kind === "no-tools-control").length,
    2,
    "one per model's refusing host",
  );
  assert.equal(report.turns.length, 6);
  assert.ok(
    report.turns.some((turn) => turn.steps.length === 2),
    "a tool call is followed by a tool result",
  );
  const lunaFirst = report.turns.find((turn) => turn.model === LUNA).steps[0].attempts;
  assert.deepEqual(
    lunaFirst.map((attempt) => attempt.outcome),
    ["upstream_error", "answer"],
    "an in-stream 429 is recorded and retried",
  );
  assert.equal(
    report.summary[FLASH].outcomes.empty,
    1,
    "the empty completion is counted as a failure",
  );
  assert.ok(report.spend.summedFromResponsesUsd > 0);
  assert.ok(Math.abs(report.spend.keyUsageDeltaUsd - 0.5) < 1e-9);
  assert.equal(report.credits.before.remainingUsd, 90);
  // The control for every breach and cut-short test below: the same fake, every host on the list.
  assert.equal(report.verdict.proven, true);
  assert.ok(report.verdict.models[FLASH].answeredFromListedHost > 0);
  assert.ok(report.verdict.models[LUNA].answeredFromListedHost > 0);
  assert.equal(exitCodeFor(report), EXIT.done);
  const everything = `${report.lines.join("\n")}\n${JSON.stringify(report)}`;
  assert.doesNotMatch(everything, /0123456789abcdef|9876543210/);
  assert.doesNotMatch(everything, /sk-or/);
});

test("a balance that cannot absorb the ceiling plus the floor stops the run before any paid call", async () => {
  for (const [why, options] of [
    ["0.196 left", { credits: { total_credits: 530, total_usage: 529.804 } }],
    ["the credit cannot be read", { creditsStatus: 403 }],
  ]) {
    const fake = fakeOpenRouter(options);
    const report = await run(fake, {});
    assert.match(report.refused ?? "", /refusing to run/, why);
    assert.equal(fake.posts.length, 0, `${why}: nothing is sent`);
    assert.deepEqual(fake.gets, ["/key", "/credits"], `${why}: not even the catalogue is read`);
    assert.equal(exitCodeFor(report), EXIT.refused, why);
  }
  // Control: ceiling plus floor, exactly, is let through.
  const fake = fakeOpenRouter({
    credits: { total_credits: 1 + BALANCE_FLOOR_USD, total_usage: 0 },
  });
  const report = await run(fake, { maxUsd: 1 });
  assert.equal(report.refused, null);
  assert.ok(fake.posts.length > 0);
});

test("the spend ceiling stops a run before the call that would cross it", async () => {
  // Each 8-token ceiling probe is priced at just over 0.16 worst case and billed 0.15: three fit
  // under 0.50 (0.45 spent), and the fourth is refused before it is sent.
  const fake = fakeOpenRouter({ costPerCall: 0.15, completionPrice: "0.02" });
  const report = await run(fake, { prompts: 20, maxUsd: 0.5, skipProbes: true });
  assert.match(report.stopped ?? "", /stopping before .* ceiling/);
  assert.equal(fake.posts.length, 3, "the call that would cross the ceiling is never sent");
  assert.ok(
    Math.abs(report.spend.summedFromResponsesUsd - 0.45) < 1e-9,
    `spent ${report.spend.summedFromResponsesUsd}`,
  );
  assert.equal(exitCodeFor(report), EXIT.stopped);
  // Control: the same run under a ceiling it cannot reach finishes.
  const roomy = await run(fakeOpenRouter({ costPerCall: 0.0001 }), {
    prompts: 2,
    maxUsd: 0.5,
    skipProbes: true,
  });
  assert.equal(roomy.stopped, null);
});

test("each reservation includes the ceiling's per-request price, and its per-image price for an image", async () => {
  const fake = fakeOpenRouter({ extraPricing: { request: "0.01", image: "0.2" } });
  const report = await run(fake, { prompts: 0, maxUsd: 50 });
  const worst = (kind) =>
    report.probes.find((probe) => probe.kind === kind && probe.model === FLASH).attempts[0]
      .worstCaseUsd;
  assert.ok(
    worst("tools") > 0.01 && worst("tools") < 0.2,
    `tools probe reserved ${worst("tools")}`,
  );
  assert.ok(worst("image") > 0.21, `image probe reserved ${worst("image")}`);
  // Control: without those prices neither reservation carries them.
  const plain = await run(fakeOpenRouter(), { prompts: 0, maxUsd: 50 });
  const image = plain.probes.find((probe) => probe.kind === "image").attempts[0].worstCaseUsd;
  assert.ok(image < 0.01, `image probe reserved ${image}`);
});

// ── the served host and model: a run that measures things must also be able to fail ─────────────

test("a host that is not on the model's zero-retention list stops the run with a breach", async () => {
  const fake = fakeOpenRouter({ flashHost: "DeepSeek" });
  const report = await run(fake, { skipProbes: true });
  assert.match(report.breach ?? "", /DeepSeek served deepseek\/deepseek-v4\.1-flash/);
  assert.equal(fake.posts.length, 1, "nothing goes out after the breach");
  assert.equal(report.ceilingProbes[0].attempts[0].hostOnZdrList, false, "the breach is recorded");
  assert.equal(report.verdict.breach, true);
  assert.equal(exitCodeFor(report), EXIT.breach);

  const luna = await run(fakeOpenRouter({ lunaHost: "OpenAI" }), { skipProbes: true });
  assert.match(luna.breach ?? "", /OpenAI served openai\/gpt-5\.6-luna/);
  assert.equal(exitCodeFor(luna), EXIT.breach);
});

test("a response naming a model other than the pinned id stops the run with a breach", async () => {
  const fake = fakeOpenRouter({ flashModel: "deepseek/deepseek-v4.1-flash-preview" });
  const report = await run(fake, { skipProbes: true });
  assert.match(report.breach ?? "", /named model deepseek\/deepseek-v4\.1-flash-preview/);
  assert.equal(fake.posts.length, 1);
  assert.equal(exitCodeFor(report), EXIT.breach);
});

test("a company that joins the list mid-run is read again before it is called a breach", async () => {
  const joined = await run(
    fakeOpenRouter({ flashHost: "Krea", zdrAddsFlashHost: { provider: "Krea", fromRead: 2 } }),
    {
      skipProbes: true,
    },
  );
  assert.equal(joined.breach, null, joined.breach);
  assert.ok(joined.catalogue.zdrReads.length >= 2, "the mismatch triggered a fresh read");
  // Control: a company that never joins is a breach.
  const never = await run(fakeOpenRouter({ flashHost: "Krea" }), { skipProbes: true });
  assert.match(never.breach ?? "", /Krea served/);
});

test("the verdict is incomplete without an answer, a named host and model, or with traffic cut short", () => {
  const attempt = (extra) => ({
    at: "t",
    outcome: "answer",
    provider: "Azure",
    servedModel: LUNA,
    hostOnZdrList: true,
    servedModelMatches: true,
    ...extra,
  });
  const report = (lunaAttempts, abandoned = []) => ({
    probes: [],
    ceilingProbes: [
      { model: FLASH, attempts: [attempt({ provider: "BaseTen", servedModel: FLASH })] },
      { model: LUNA, attempts: lunaAttempts },
    ],
    turns: [],
    abandoned,
    stt: [],
  });
  const good = report([attempt()]);
  assert.equal(verdict(good).proven, true, "control");
  assert.equal(exitCodeFor({ ...good, verdict: verdict(good) }), EXIT.done, "control");
  for (const [why, bad] of [
    ["no answer", report([attempt({ outcome: "upstream_error" })])],
    ["an empty answer only", report([attempt({ outcome: "empty" })])],
    ["no host named", report([attempt(), attempt({ provider: null, hostOnZdrList: null })])],
    [
      "no model named",
      report([attempt(), attempt({ servedModel: null, servedModelMatches: null })]),
    ],
    ["cut short", report([attempt()], [{ model: LUNA, reason: "429s" }])],
  ]) {
    const v = verdict(bad);
    assert.equal(v.proven, false, why);
    assert.equal(v.breach, false, why);
    assert.equal(exitCodeFor({ ...bad, verdict: v }), EXIT.unproven, why);
  }
});

// ── Luna's upstream is the moderation screen's: rate limits stop Luna traffic ────────────────────

test(`Luna's 429s are counted on every call, retries and the call after a tool result included, and stop all Luna traffic at ${LUNA_CAP}`, async () => {
  // Luna's first call of each turn returns a tool call; every call after a tool result answers 429.
  // Each turn therefore adds up to three 429s, all of them on the second call.
  const fake = fakeOpenRouter({ lunaRateLimit: "after-tool", lunaCallsTool: true });
  const report = await run(fake, { prompts: 20, skipProbes: true });
  const lunaPosts = fake.posts.filter((post) => post.body.model === LUNA);
  const limited = lunaPosts.filter((post) => post.body.messages.some((m) => m.role === "tool"));
  assert.equal(limited.length, LUNA_CAP, "exactly the cap of 429-answered calls went out");
  assert.equal(report.rateLimits[LUNA], LUNA_CAP);
  assert.ok(lunaPosts.length < 20, `Luna traffic stopped (${lunaPosts.length} calls)`);
  const cut = report.abandoned.find((entry) => entry.model === LUNA);
  assert.match(cut?.reason ?? "", /429/);
  assert.equal(report.turns.filter((turn) => turn.model === FLASH).length, 20, "Flash is not cut");
  assert.equal(exitCodeFor(report), EXIT.unproven);
  // Control: the same fake without the rate limits runs every Luna turn.
  const calm = fakeOpenRouter({ lunaRateLimit: "none", lunaCallsTool: true });
  const whole = await run(calm, { prompts: 20, skipProbes: true });
  assert.equal(whole.turns.filter((turn) => turn.model === LUNA).length, 20);
  assert.equal(whole.abandoned.length, 0);
});

test("probes and max_tokens=8 calls count toward Luna's cap too", async () => {
  const fake = fakeOpenRouter({ lunaRateLimit: "all" });
  const report = await run(fake, { prompts: 20 });
  const lunaPosts = fake.posts.filter((post) => post.body.model === LUNA);
  assert.equal(lunaPosts.filter((post) => post.rateLimited).length, LUNA_CAP);
  assert.equal(lunaPosts.at(-1).rateLimited, true, "no Luna call goes out after the cap-th 429");
  assert.equal(report.turns.filter((turn) => turn.model === LUNA).length, 0);
  assert.equal(report.verdict.models[LUNA].proven, false);
});

test(`turns that fail on the call after a tool result count toward the ${GIVE_UP_AFTER}-in-a-row give-up`, async () => {
  const fake = fakeOpenRouter({ flashAfterToolFails: true, lunaRateLimit: "none" });
  const report = await run(fake, { prompts: 20, skipProbes: true });
  const flashTurns = report.turns.filter((turn) => turn.model === FLASH);
  assert.equal(flashTurns.length, GIVE_UP_AFTER, "Flash stops after that many failed turns");
  assert.match(
    report.abandoned.find((entry) => entry.model === FLASH)?.reason ?? "",
    /turns in a row failed/,
  );
  // Control: Luna, whose turns succeed, runs all twenty.
  assert.equal(report.turns.filter((turn) => turn.model === LUNA).length, 20);
});

// ── speech-to-text: the gate is read immediately before each call ───────────────────────────────

function withAudio(body) {
  const dir = mkdtempSync(join(tmpdir(), "openrouter-live-check-"));
  const audio = join(dir, "synthetic.wav");
  writeFileSync(audio, makeWav(16000, 64000));
  return body(audio).finally(() => rmSync(dir, { recursive: true, force: true }));
}

const transcribed = (fake) =>
  fake.posts.filter((post) => post.path === "/audio/transcriptions").map((post) => post.body.model);

test("audio goes only to a speech model whose every endpoint is zero-retention", () =>
  withAudio(async (audio) => {
    const fake = fakeOpenRouter({ offListSpeechModel: STT_CANDIDATES[1] });
    const report = await run(fake, { prompts: 0, skipProbes: true, sttAudio: audio });
    assert.deepEqual(
      transcribed(fake),
      [STT_CANDIDATES[0]],
      "the all-ZDR candidate is sent (control); the other is not",
    );
    assert.match(
      report.stt.find((entry) => entry.model === STT_CANDIDATES[1]).skipped,
      /zero-retention/,
    );
    const measured = report.stt.find((entry) => entry.model === STT_CANDIDATES[0]);
    assert.equal(measured.audioSeconds, 2);
    assert.equal(measured.provider, "DeepInfra");
    assert.equal(measured.hostOnZdrList, true);
    assert.ok(Math.abs(measured.usdPerSecond - 0.0000075) < 1e-12);
    assert.equal(report.verdict.stt[STT_CANDIDATES[1]].proven, false);
    assert.equal(exitCodeFor(report), EXIT.unproven, "a candidate left untested is not a proof");
  }));

test("a zero-retention list that drops a candidate after the catalogue read keeps its audio home", () =>
  withAudio(async (audio) => {
    const model = STT_CANDIDATES[0];
    const fake = fakeOpenRouter({ zdrDropsSpeech: { model, fromRead: 2 } });
    const report = await run(fake, { prompts: 1, skipProbes: true, sttAudio: audio });
    const atStart = report.catalogue.stt.find((entry) => entry.model === model);
    assert.equal(atStart.everyEndpointZdr, true, "the catalogue read still said yes");
    assert.deepEqual(transcribed(fake), [STT_CANDIDATES[1]], "only the untouched candidate");
    const entry = report.stt.find((row) => row.model === model);
    assert.match(entry.skipped ?? "", /just before the call/);
    assert.equal(entry.gate.everyEndpointZdr, false);
    // Control: with the list unchanged, both candidates are sent and the run is proven.
    const steady = fakeOpenRouter();
    const whole = await run(steady, { prompts: 1, skipProbes: true, sttAudio: audio });
    assert.deepEqual(transcribed(steady), [...STT_CANDIDATES]);
    assert.equal(exitCodeFor(whole), EXIT.done);
  }));

test("a candidate that gains an off-list endpoint after the catalogue read keeps its audio home", () =>
  withAudio(async (audio) => {
    const model = STT_CANDIDATES[1];
    const fake = fakeOpenRouter({ speechGainsEndpoint: { model, fromRead: 2 } });
    const report = await run(fake, { prompts: 0, skipProbes: true, sttAudio: audio });
    assert.equal(
      report.catalogue.stt.find((entry) => entry.model === model).everyEndpointZdr,
      true,
    );
    assert.deepEqual(transcribed(fake), [STT_CANDIDATES[0]]);
    assert.equal(
      report.stt
        .find((row) => row.model === model)
        .gate.endpoints.some((e) => e.provider === "Groq"),
      true,
    );
  }));

test("a transcription served by a host off the list is a breach", () =>
  withAudio(async (audio) => {
    const fake = fakeOpenRouter({ sttServedBy: "Groq" });
    const report = await run(fake, { prompts: 0, skipProbes: true, sttAudio: audio });
    assert.match(report.breach ?? "", /openai\/whisper-large-v3 transcription: Groq served it/);
    assert.deepEqual(transcribed(fake), [STT_CANDIDATES[0]], "the run stops at the first one");
    assert.equal(exitCodeFor(report), EXIT.breach);
  }));

// ── the entry point's exit codes, end to end, against the fake in a child process ───────────────

function runAgainstFake(fakeOptions, args) {
  const preload = `data:text/javascript,${encodeURIComponent(
    `import { installFake } from ${JSON.stringify(pathToFileURL(FAKE).href)}; installFake(process.env.FAKE_OPENROUTER);`,
  )}`;
  const dir = mkdtempSync(join(tmpdir(), "openrouter-live-check-"));
  try {
    const out = join(dir, "report.json");
    const audio = join(dir, "synthetic.wav");
    writeFileSync(audio, makeWav(16000, 64000));
    const child = runScript(
      {
        ...LIVE,
        [MODERATION_KEY_ENV]: MODERATION_KEY,
        FAKE_OPENROUTER: JSON.stringify(fakeOptions),
      },
      [...args.map((arg) => (arg === "<audio>" ? audio : arg)), "--out", out],
      preload,
    );
    const report = JSON.parse(readFileSync(out, "utf8"));
    const posts = child.stderr.split("\n").filter((line) => line.startsWith("FAKE-POST")).length;
    return { child, report, posts };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("the entry point exits 0 proven, 2 on low credit, 3 at the ceiling, 4 on a breach, 5 unproven", () => {
  const quiet = { lunaRateLimit: "none" };
  const base = ["--prompts", "1", "--skip-probes"];
  const cases = [
    ["proven", quiet, base, EXIT.done],
    [
      "low credit",
      { ...quiet, credits: { total_credits: 530, total_usage: 529.804 } },
      base,
      EXIT.refused,
    ],
    [
      "ceiling",
      { ...quiet, costPerCall: 0.15, completionPrice: "0.02" },
      [...base, "--max-usd", "0.5"],
      EXIT.stopped,
    ],
    ["off-list host", { ...quiet, flashHost: "DeepSeek" }, base, EXIT.breach],
    [
      "audio refused for balance",
      { ...quiet, sttStatus: 402 },
      [...base, "--stt-audio", "<audio>"],
      EXIT.unproven,
    ],
  ];
  for (const [why, options, args, expected] of cases) {
    const { child, report, posts } = runAgainstFake(options, args);
    assert.equal(child.status, expected, `${why}: exit ${child.status}\n${child.stderr}`);
    assert.doesNotMatch(`${child.stdout}${child.stderr}`, /0123456789abcdef|9876543210|sk-or/);
    if (expected === EXIT.refused) assert.equal(posts, 0, `${why}: nothing sent`);
    if (expected === EXIT.breach) assert.equal(posts, 1, `${why}: nothing sent after the breach`);
    if (expected === EXIT.done) assert.equal(report.verdict.proven, true, why);
  }
});

test("the prompt set is the twenty synthetic prompts the measurement note reports on", () => {
  assert.equal(PROMPTS.length, 20);
  assert.equal(new Set(PROMPTS).size, 20);
});

test("the fixtures' speech endpoint is the shape the gate compares", () => {
  const listed = zdrList().find((entry) => entry.model_id === STT_CANDIDATES[0]);
  assert.deepEqual(listed, endpoint(STT_CANDIDATES[0], "DeepInfra", "deepinfra"));
});
