#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * The assistant's two chat models, and the speech-to-text candidates, checked LIVE through OpenRouter.
 *
 * D104 names DeepSeek V4.1 Flash as the assistant's chat model and GPT-5.6 Luna as its one fallback,
 * and its binding constraint 7 says the check that both answer through zero-retention hosts has to be
 * a command somebody can re-run, not a sentence somebody wrote. D107 constraint 1 needs the same
 * check per model whenever the models or the routing change, and D109 constraint 1 needs it for the
 * transcription route. `crates/api/tests/live_openrouter.rs` cannot serve: it is bound to the
 * moderation screen's model and asserts screening verdicts.
 *
 * This records facts on the day it runs. It decides nothing: hosts and their order are
 * inputs still to be decided (D104 item 4), and nothing here approves that gate.
 *
 * # The key: never the moderation screen's
 *
 * `OPENROUTER_API_KEY` is the moderation screen's key in a deployment. A run that empties that
 * account makes every moderation screen fail, and under D85's strict hold every publication then
 * holds. So this tool reads its key from `OPENROUTER_LIVE_CHECK_API_KEY` only, refuses when that is
 * unset or is the same key as `OPENROUTER_API_KEY`, and refuses to spend unless the account's credit
 * covers the whole ceiling plus `BALANCE_FLOOR_USD`. Without a dedicated key, this does not run.
 *
 * ```text
 * export OPENROUTER_LIVE_CHECK_API_KEY=…   # a dedicated key, from a local git-ignored env file
 * EVER_NOW_OPENROUTER_LIVE=1 node tools/openrouter-live-check.mjs \
 *   [--prompts 20] [--max-usd 1] [--skip-probes] [--stt-audio synthetic.wav] [--out report.json]
 * node tools/openrouter-live-check.mjs --self-test    # no network, no key, runs in preflight
 * ```
 *
 * # What one run does, in order
 *
 * 1. Reads the key's own usage (`GET /key`), so the run's cost is a measured delta, not an estimate,
 *    and the account's credit (`GET /credits`). It stops here, before any paid call, unless that
 *    credit covers `--max-usd` plus `BALANCE_FLOOR_USD`, or when the credit cannot be read.
 * 2. Reads the catalogue, which costs nothing: every endpoint of both models, OpenRouter's
 *    zero-retention endpoint list, and every transcription model with its endpoints.
 * 3. Pins one call to each zero-retention host of each chat model with a tool-carrying request, and
 *    one with an image. A host that does not call the tool gets the same request without tools, so
 *    "refused the tools" and "was down" read differently. These calls are PINNED (`provider.only`
 *    and `allow_fallbacks: false`), so they show what each host does with tools and images. They do
 *    not show whether the unpinned router keeps a tool-carrying turn off a host that ignores tools
 *    (D104 constraint 5).
 * 4. Repeats the gateway's `verify_retention` call three times per model, with the same
 *    `max_tokens: 8` and `temperature: 0` (`crates/plugins/model-openrouter/src/lib.rs`), because
 *    D107 constraint 1 asks what that cap returns for a reasoning model.
 * 5. Sends the representative synthetic assistant turns, one at a time, streaming, with the tool
 *    catalogue attached, and follows a tool call with a synthetic tool result. It records time to
 *    first token, total time, reasoning and completion tokens, `finish_reason`, the served host and
 *    model, and the billed cost. These calls name no temperature: the assistant's is not ruled.
 * 6. With `--stt-audio`, transcribes that SYNTHETIC file once per candidate. The transcription API
 *    accepts no routing filters, so the zero-retention list is the only gate there is. Immediately
 *    before each call, the candidate's endpoints and the list are read again, and the audio goes out
 *    only when every endpoint is on that fresh list. The catalogue from step 2 is not trusted for
 *    this: it is minutes old by then, and the list has been seen to move within fourteen minutes.
 * 7. Reads the key's usage and the account's credit again.
 *
 * # What a run proves, and its exit code
 *
 * Every response that names a host is checked against that model's zero-retention list, read no more
 * than `ZDR_LIST_MAX_AGE_MS` before, and read again before a mismatch is believed (a company can join
 * the list mid-run). A response names its host by company, so this is the finest check a response
 * allows. Every response that names a model must name the pinned id. An error a provider returns
 * counts as served by that provider: the request reached it.
 *
 * - 0: proven. Each chat model answered at least once from a listed host under its pinned id, no
 *   response named an unlisted host or another model, every completion named both, no model's traffic
 *   was cut short, and (with `--stt-audio`) each candidate transcribed from a listed host.
 * - 1: an unexpected failure. 2: refused before any paid call (opt-in, CI, key or credit).
 * - 3: stopped at the spend ceiling.
 * - 4: a response named a host that is not on the model's zero-retention list, or a model other than
 *   the pinned id. The run stops at the first one, so nothing further goes out.
 * - 5: nothing broke, but the proof is incomplete: a model never answered from a listed host, a
 *   completion did not name its host or model, a model's traffic was stopped (see below), or a speech
 *   candidate was not transcribed.
 *
 * # What it refuses to do
 *
 * - Run without `EVER_NOW_OPENROUTER_LIVE=1`, or at all when `CI` or `GITHUB_ACTIONS` is set. It costs
 *   money, reaches third parties and shares an upstream with the moderation screen (D104
 *   constraint 4), so it is never part of CI or preflight. Preflight runs `--self-test` only.
 * - Use any key but `OPENROUTER_LIVE_CHECK_API_KEY`, or that one when it equals
 *   `OPENROUTER_API_KEY`. It cannot recognise the moderation key under another name when
 *   `OPENROUTER_API_KEY` is not in the environment; the credit floor below does not depend on that.
 * - Start paid calls when the account cannot absorb the whole ceiling and still keep
 *   `BALANCE_FLOOR_USD`, or when its credit cannot be read.
 * - Send a chat request without `provider.data_collection = "deny"` and `provider.zdr = true`, with
 *   `provider.require_parameters` (which makes Luna unroutable), or for any model id
 *   other than the two pinned ones — `~…-latest` aliases included. Every request passes
 *   `assertRetentionShape` on its way out, so this is enforced where the request is sent.
 * - Keep loading Luna's upstream while it is rate-limiting. Luna's only zero-retention host is Azure,
 *   which the moderation screen also reaches. After `rateLimitCap` 429s from Luna, counted on every
 *   call (probes, the call after a tool result, and every retry), no further Luna request is sent.
 * - Spend past `--max-usd` (default 1 USD). Before each call it prices the worst case — the whole
 *   prompt estimate at the dearest input rate (cache writes included), the whole output allowance,
 *   and any per-request or per-image price, at the most expensive zero-retention host the model can
 *   reach — and stops when that would cross the ceiling. A call that reports no cost is charged its
 *   worst case.
 * - Print or write a key. Every line and the report file pass through `redact`. An error that
 *   arrives inside a 200 answer keeps only its code, because an upstream message can quote the prompt
 *   back. A non-200 refusal keeps its message too, cut to 200 characters, because it names what the
 *   host refused and the request carried nothing but this file's synthetic prompts.
 */
import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { crc32, deflateSync } from "node:zlib";

export const OPT_IN_ENV = "EVER_NOW_OPENROUTER_LIVE";
/** The only variable this tool reads a key from. */
export const LIVE_KEY_ENV = "OPENROUTER_LIVE_CHECK_API_KEY";
/** The moderation screen's key on every environment. This tool refuses to run on it. */
export const MODERATION_KEY_ENV = "OPENROUTER_API_KEY";
export const API_BASE = "https://openrouter.ai/api/v1";

/**
 * The two ids D104 pins. Never an alias: an alias can change the model while the id stays put.
 * `rateLimitCap` is the number of 429s after which no further request for that model is sent. Luna
 * has one because its only zero-retention host, Azure, is the moderation screen's upstream too.
 */
export const CHAT_MODELS = Object.freeze([
  Object.freeze({ role: "primary", id: "deepseek/deepseek-v4.1-flash", rateLimitCap: null }),
  Object.freeze({ role: "fallback", id: "openai/gpt-5.6-luna", rateLimitCap: 5 }),
]);

/** The engineering candidates still under consideration. Not chosen. */
export const STT_CANDIDATES = Object.freeze([
  "openai/whisper-large-v3",
  "openai/whisper-large-v3-turbo",
]);

/** What the gateway sends on every call (D85 (b).2), and what every call here carries. */
export const RETENTION = Object.freeze({ data_collection: "deny", zdr: true });

export const DEFAULT_MAX_USD = 1;

/**
 * Credit a run must leave in the account beyond its own ceiling. An engineering default, not a
 * measured need: the account behind the moderation key has been seen with USD 0.196 left, and a
 * dedicated key on the same account still draws on that balance. It is also above the USD 0.50 of
 * balance OpenRouter demands before it accepts audio.
 */
export const BALANCE_FLOOR_USD = 5;

/** The oldest zero-retention list a served host may be judged against. */
export const ZDR_LIST_MAX_AGE_MS = 60_000;

export const EXIT = Object.freeze({
  done: 0,
  failed: 1,
  refused: 2,
  stopped: 3,
  breach: 4,
  unproven: 5,
});

/**
 * The reservation for one second of audio. The catalogue cannot price a transcription: its
 * `pricing.prompt` for one model differs by four orders of magnitude between hosts, so the figures
 * are not in one unit. USD 0.001 a second is 3.60 an hour, far above any listed speech rate, and the
 * real cost is read back from the response.
 */
export const STT_RESERVE_USD_PER_SECOND = 0.001;

/** Long enough to see a real tail, not to cut it: this measures latency, it does not police it. */
export const CALL_TIMEOUT_MS = 120_000;
const MAX_ATTEMPTS = 3;
const BACKOFF_MS = 15_000;
/** Turns in a row that failed, on either call, after which a model's turns stop. */
export const GIVE_UP_AFTER = 5;
const PROBE_MAX_TOKENS = 2048;
const TURN_MAX_TOKENS = 4096;

export const SYSTEM_PROMPT =
  "You are the assistant inside Ever Now, a marketplace where people sell their time. " +
  "Answer briefly and plainly. Use the tools to look things up; never invent sellers, prices " +
  "or bookings. You cannot change anything yourself: a change you prepare is shown to the user " +
  "as a preview, and nothing happens until they confirm it.";

export const TOOLS = Object.freeze([
  {
    type: "function",
    function: {
      name: "search_sellers",
      description: "Search public seller profiles by free text, tag and maximum hourly rate.",
      parameters: {
        type: "object",
        properties: {
          query: { type: "string" },
          tag: { type: "string" },
          max_rate_usd_per_hour: { type: "number" },
        },
        required: ["query"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "get_my_profile",
      description: "Read the signed-in user's own profile.",
      parameters: { type: "object", properties: {} },
    },
  },
  {
    type: "function",
    function: {
      name: "get_my_bookings",
      description: "List the signed-in user's bookings between two dates (YYYY-MM-DD).",
      parameters: {
        type: "object",
        properties: { from_date: { type: "string" }, to_date: { type: "string" } },
        required: ["from_date", "to_date"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "propose_profile_change",
      description:
        "Prepare a preview of a change to the user's profile. Nothing changes until they confirm.",
      parameters: {
        type: "object",
        properties: {
          field: { type: "string", enum: ["bio", "headline", "hourly_rate"] },
          new_value: { type: "string" },
        },
        required: ["field", "new_value"],
      },
    },
  },
]);

/** Synthetic, and written for this check. No prompt here came from a user. */
export const PROMPTS = Object.freeze([
  "How does bidding on an hour work here?",
  "Find me someone who can review a Rust pull request this week for under $80 an hour.",
  "Write a two-sentence bio for me: I repair road bikes in Lisbon and have done wheel builds for twenty years.",
  "What bookings do I have next Tuesday?",
  "Change my hourly rate to $45.",
  "What is the difference between buying an hour now and bidding on it?",
  "Can I get my money back if the seller does not show up?",
  "Suggest three tags for a Spanish tutor who focuses on business vocabulary.",
  "Is $12 for 15 minutes a sensible price for quick CV feedback?",
  "Show me my profile and tell me what is missing.",
  "Find a Figma designer for a two-hour landing page review.",
  "Translate my headline into French: 'Hands-on bicycle mechanic, twenty years of wheel builds'.",
  "Summarise in three bullet points how a seller gets paid.",
  "Who can help me prepare for a system design interview tomorrow?",
  "My buyer asked to move our session. What should I reply? Keep it short and friendly.",
  "Make my bio sound less formal: 'I provide professional consulting services in the domain of data engineering.'",
  "How do I list my time as an AI agent rather than as a person?",
  "What happens to my chat history if I delete a conversation?",
  "Find a guitar teacher for beginners, evenings only.",
  "Explain in one paragraph what claiming a rank means, as if I am new here.",
]);

const TOOL_PROBE_PROMPT =
  'Call the search_sellers tool with the query "bicycle repair". Do not reply in text.';
const IMAGE_PROBE_PROMPT = "What single colour fills this image? Answer with one word.";
const CEILING_PROBE_PROMPT = "Reply with the single word: ok";

const SYNTHETIC_TOOL_RESULTS = Object.freeze({
  search_sellers: {
    results: [
      { handle: "example-one", headline: "Synthetic seller for a live check", rate_usd_hour: 60 },
      { handle: "example-two", headline: "Second synthetic seller", rate_usd_hour: 75 },
    ],
  },
  get_my_profile: {
    handle: "example-user",
    headline: "Synthetic profile",
    bio: "",
    hourly_rate_usd: 40,
    tags: ["bicycles"],
  },
  get_my_bookings: { bookings: [] },
  propose_profile_change: { preview_id: "synthetic-preview", status: "awaiting_confirmation" },
});

// ── pure pieces (exported for the self-test) ────────────────────────────────────────────────────

/** Why this process must not run live, or `null` when it may. CI wins over an opt-in. */
export function refusal(env) {
  for (const name of ["CI", "GITHUB_ACTIONS"]) {
    if (env[name]) {
      return `refusing to run: ${name} is set. This check costs money and shares the moderation screen's upstream; it never runs in CI.`;
    }
  }
  if (env[OPT_IN_ENV] !== "1") {
    return `refusing to run: set ${OPT_IN_ENV}=1 to confirm a paid, live run against OpenRouter.`;
  }
  const key = env[LIVE_KEY_ENV]?.trim();
  if (!key) {
    return (
      `refusing to run: ${LIVE_KEY_ENV} is not set. It must hold a key made for this check, never ` +
      `the moderation screen's ${MODERATION_KEY_ENV}; never paste it.`
    );
  }
  if (key === env[MODERATION_KEY_ENV]?.trim()) {
    return (
      `refusing to run: ${LIVE_KEY_ENV} is the same key as ${MODERATION_KEY_ENV}, the moderation ` +
      "screen's key. Emptying its account holds every publication under D85. Use a dedicated key."
    );
  }
  return null;
}

/** Why a run must not start paid calls on this account balance, or `null` when it may. */
export function balanceRefusal(credit, maxUsd, floorUsd = BALANCE_FLOOR_USD) {
  if (!Number.isFinite(credit?.remainingUsd)) {
    const why = credit?.error ?? "GET /credits gave no numeric total_credits and total_usage";
    return `refusing to run: the account's remaining credit could not be read (${why}), so nothing shows this run cannot empty it.`;
  }
  const needed = maxUsd + floorUsd;
  if (credit.remainingUsd < needed) {
    return (
      `refusing to run: the account has ${usd(credit.remainingUsd)} of credit left and this run needs ` +
      `${usd(needed)} (--max-usd ${maxUsd} plus a ${usd(floorUsd)} floor). The floor is kept for ` +
      "whatever else the account pays for, such as the moderation screen."
    );
  }
  return null;
}

/** Removes every known secret and anything shaped like an OpenRouter key. */
export function redact(text, secrets = []) {
  let out = String(text);
  for (const secret of secrets) {
    if (typeof secret === "string" && secret.length >= 8)
      out = out.split(secret).join("<redacted>");
  }
  return out.replace(/sk-or-[A-Za-z0-9_-]+/g, "<redacted>");
}

/** One chat request body. The retention fields are not optional and cannot be overridden. */
export function chatBody({ model, messages, maxTokens, tools, stream = false, only, temperature }) {
  const provider = { ...RETENTION };
  if (only) {
    provider.only = [only];
    provider.allow_fallbacks = false;
  }
  const body = { model, messages, max_tokens: maxTokens, provider };
  if (temperature !== undefined) body.temperature = temperature;
  if (tools) body.tools = tools;
  if (stream) body.stream = true;
  return body;
}

/** The gateway's `verify_retention` call: `max_tokens: 8`, `temperature: 0`, the retention filters. */
export function ceilingProbeBody(model) {
  return chatBody({
    model,
    messages: [{ role: "user", content: CEILING_PROBE_PROMPT }],
    maxTokens: 8,
    temperature: 0,
  });
}

/** Throws unless the body is one this check is allowed to send. */
export function assertRetentionShape(body) {
  const problems = [];
  if (!CHAT_MODELS.some((model) => model.id === body?.model)) {
    problems.push(`model "${body?.model}" is not one of the ids D104 pins`);
  }
  const provider = body?.provider ?? {};
  if (provider.data_collection !== "deny") problems.push('provider.data_collection is not "deny"');
  if (provider.zdr !== true) problems.push("provider.zdr is not true");
  if (Object.hasOwn(provider, "require_parameters")) {
    problems.push("provider.require_parameters is present (it makes the model unroutable)");
  }
  if (problems.length > 0) throw new Error(`refusing to send: ${problems.join("; ")}`);
}

/** Per-token input prices. A cache write is billed above the prompt rate on some hosts. */
const INPUT_PRICES = new Set(["prompt", "input_cache_read", "input_cache_write"]);
/** Per-token output prices. */
const OUTPUT_PRICES = new Set(["completion", "internal_reasoning"]);
/** Fields of a pricing tier that are not prices. */
const NOT_PRICES = new Set([
  "discount",
  "overrides",
  "min_prompt_tokens",
  "utc_start",
  "utc_end",
  "utc_days",
]);

/**
 * The highest price of each kind across endpoints, overrides included: per input token (cache writes
 * included), per output token (internal reasoning included), per request and per image. A field that
 * is none of these is named in `unpricedFields`, so a new billable field shows up instead of being
 * silently priced at zero.
 */
export function priceCeiling(endpoints) {
  const out = { prompt: 0, completion: 0, request: 0, image: 0 };
  const unpriced = new Set();
  const price = (value) => {
    const n = Number(value);
    return Number.isFinite(n) && n >= 0 ? n : 0;
  };
  for (const endpoint of endpoints) {
    for (const tier of [endpoint.pricing ?? {}, ...(endpoint.pricing?.overrides ?? [])]) {
      for (const [field, value] of Object.entries(tier)) {
        if (INPUT_PRICES.has(field)) out.prompt = Math.max(out.prompt, price(value));
        else if (OUTPUT_PRICES.has(field)) out.completion = Math.max(out.completion, price(value));
        else if (field === "request") out.request = Math.max(out.request, price(value));
        else if (field === "image") out.image = Math.max(out.image, price(value));
        else if (!NOT_PRICES.has(field)) unpriced.add(field);
      }
    }
  }
  return { ...out, unpricedFields: [...unpriced].sort() };
}

/** A deliberately generous token estimate: half a token per character, plus a margin. */
export function estimateTokens(value) {
  return Math.ceil(JSON.stringify(value).length / 2) + 64;
}

export class BudgetError extends Error {}

/** A response named a host off the model's zero-retention list, or a model other than the pinned id. */
export class BreachError extends Error {}

/** What a call is charged: its billed cost, or its worst case when none was reported. */
export function chargeFor(actualUsd, worstUsd) {
  const reported = Number.isFinite(actualUsd) && actualUsd >= 0;
  return { charged: reported ? actualUsd : worstUsd, reported };
}

/** The spend ceiling, checked before each call and again after it is billed. */
export class Budget {
  constructor(maxUsd) {
    if (!(Number.isFinite(maxUsd) && maxUsd > 0)) throw new BudgetError("the ceiling must be > 0");
    this.maxUsd = maxUsd;
    this.spentUsd = 0;
    this.calls = 0;
  }

  admit(worstUsd, what) {
    if (!(Number.isFinite(worstUsd) && worstUsd > 0)) {
      throw new BudgetError(`stopping before ${what}: its worst case could not be priced`);
    }
    if (this.spentUsd + worstUsd > this.maxUsd) {
      throw new BudgetError(
        `stopping before ${what}: ${usd(this.spentUsd)} spent + ${usd(worstUsd)} worst case ` +
          `would pass the ${usd(this.maxUsd)} ceiling`,
      );
    }
  }

  /** Charges the billed cost, or the worst case when none was reported. */
  settle(actualUsd, worstUsd) {
    const { charged, reported } = chargeFor(actualUsd, worstUsd);
    this.spentUsd += charged;
    this.calls += 1;
    if (this.spentUsd > this.maxUsd) {
      throw new BudgetError(
        `stopping: ${usd(this.spentUsd)} spent has passed the ${usd(this.maxUsd)} ceiling`,
      );
    }
    return { charged, reported };
  }
}

/** Nearest-rank percentile. `null` for no data rather than a number that looks measured. */
export function percentile(values, p) {
  const sorted = values.filter((v) => Number.isFinite(v)).sort((a, b) => a - b);
  if (sorted.length === 0) return null;
  const rank = Math.min(sorted.length, Math.max(1, Math.ceil((p / 100) * sorted.length)));
  return sorted[rank - 1];
}

/**
 * The outcome of one attempt. An empty completion is a FAILED attempt, never an answer (D104
 * constraint 2): a reasoning model that spends its whole allowance thinking returns `""`. A reply a
 * content filter ended, or one cut off at the output limit, is not an answer either.
 */
export function classify(attempt) {
  if (attempt.transportError) return attempt.transportError;
  if (attempt.httpStatus !== 200) return "http_error";
  if (attempt.error) return "upstream_error";
  if (attempt.finishReason === "content_filter") return "content_filter";
  const cutOff = attempt.finishReason === "length";
  if (attempt.toolCalls?.length > 0) return cutOff ? "truncated" : "tool_calls";
  if (!attempt.content?.trim()) return "empty";
  return cutOff ? "truncated" : "answer";
}

/** Whether an attempt failed for a reason a later attempt might not meet. */
export function isRetryable(attempt) {
  const kind = classify(attempt);
  if (kind === "timeout" || kind === "transport") return true;
  const code = kind === "http_error" ? attempt.httpStatus : Number(attempt.error?.code);
  return (kind === "http_error" || kind === "upstream_error") && (code === 429 || code >= 500);
}

/** A rate limit, whether it came as an HTTP status or inside a 200 answer or stream. */
export function isRateLimit(attempt) {
  return attempt.httpStatus === 429 || Number(attempt.error?.code) === 429;
}

/** Folds one server-sent-events line into a streaming attempt. */
export function applySseLine(state, line, elapsedMs) {
  if (!line.startsWith("data:")) return;
  const data = line.slice(5).trim();
  if (data === "" || data === "[DONE]") return;
  let event;
  try {
    event = JSON.parse(data);
  } catch {
    return;
  }
  state.provider ??= event.provider ?? errorProvider(event.error);
  state.servedModel ??= event.model ?? null;
  if (event.error) state.error = errorCode(event.error);
  for (const choice of event.choices ?? []) {
    const delta = choice.delta ?? {};
    const content = typeof delta.content === "string" ? delta.content : "";
    const reasoning = typeof delta.reasoning === "string" ? delta.reasoning : "";
    const calls = Array.isArray(delta.tool_calls) ? delta.tool_calls : [];
    if (state.firstTokenMs === null && (content || reasoning || calls.length > 0)) {
      state.firstTokenMs = elapsedMs;
    }
    state.content += content;
    state.reasoningChars += reasoning.length;
    mergeToolCalls(state.toolCalls, calls);
    if (choice.finish_reason) state.finishReason = choice.finish_reason;
  }
  if (event.usage) state.usage = event.usage;
}

function mergeToolCalls(into, fragments) {
  for (const fragment of fragments) {
    const index = Number.isInteger(fragment.index) ? fragment.index : into.length;
    into[index] ??= { id: null, type: "function", function: { name: "", arguments: "" } };
    const call = into[index];
    if (fragment.id) call.id = fragment.id;
    if (fragment.function?.name) call.function.name += fragment.function.name;
    if (fragment.function?.arguments) call.function.arguments += fragment.function.arguments;
  }
}

function errorCode(error) {
  return { code: error?.code ?? null, type: error?.metadata?.error_type ?? null };
}

/**
 * The host an error came from. OpenRouter names it in a provider error's metadata, and a provider
 * that refused the request still received it. Only the name is kept: `metadata.raw` can quote the
 * prompt back.
 */
export function errorProvider(error) {
  const name = error?.metadata?.provider_name;
  return typeof name === "string" && name.trim() !== "" ? name : null;
}

/** A solid-colour PNG, built here so the image probe carries nothing but a colour. */
export function solidPng(size, [red, green, blue]) {
  const stride = size * 3 + 1;
  const raw = Buffer.alloc(stride * size);
  for (let y = 0; y < size; y += 1) {
    for (let x = 0; x < size; x += 1) {
      raw.set([red, green, blue], y * stride + 1 + x * 3);
    }
  }
  const chunk = (type, data) => {
    const length = Buffer.alloc(4);
    length.writeUInt32BE(data.length);
    const typed = Buffer.concat([Buffer.from(type, "ascii"), data]);
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(crc32(typed));
    return Buffer.concat([length, typed, crc]);
  };
  const header = Buffer.alloc(13);
  header.writeUInt32BE(size, 0);
  header.writeUInt32BE(size, 4);
  header.set([8, 2, 0, 0, 0], 8);
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk("IHDR", header),
    chunk("IDAT", deflateSync(raw)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

/** Seconds of audio in a PCM WAV file, or `null` when it is not one this can read. */
export function wavSeconds(bytes) {
  if (bytes.length < 12 || bytes.toString("ascii", 0, 4) !== "RIFF") return null;
  let byteRate = null;
  for (let offset = 12; offset + 8 <= bytes.length; ) {
    const id = bytes.toString("ascii", offset, offset + 4);
    const size = bytes.readUInt32LE(offset + 4);
    if (id === "fmt " && offset + 16 <= bytes.length) byteRate = bytes.readUInt32LE(offset + 16);
    if (id === "data") return byteRate ? size / byteRate : null;
    offset += 8 + size + (size % 2);
  }
  return null;
}

/** Whether the zero-retention list holds this exact endpoint. */
function onZdrList(endpoint, zdrList) {
  return zdrList.some(
    (entry) =>
      entry.model_id === endpoint.model_id &&
      entry.name === endpoint.name &&
      entry.tag === endpoint.tag,
  );
}

/**
 * Whether a company is on a model's zero-retention list. A response names its host by company, not
 * by endpoint, so this is the finest check a served attempt allows.
 */
export function companyOnZdrList(zdrList, modelId, provider) {
  return zdrList.some((entry) => entry.model_id === modelId && entry.provider_name === provider);
}

/** Whether a model has endpoints and every one of them is on the zero-retention list. */
export function everyEndpointZdr(endpoints, zdrList) {
  return endpoints.length > 0 && endpoints.every((endpoint) => onZdrList(endpoint, zdrList));
}

/** The catalogue facts for one model, with each endpoint marked on or off the zero-retention list. */
export function summariseEndpoints(modelId, endpointsResponse, zdrList) {
  const endpoints = endpointsResponse?.data?.endpoints ?? [];
  const perMillion = (value) => (value == null ? null : Number(value) * 1e6);
  const rows = endpoints.map((endpoint) => ({
    provider: endpoint.provider_name,
    tag: endpoint.tag,
    zdr: onZdrList(endpoint, zdrList),
    quantization: endpoint.quantization,
    promptPerM: perMillion(endpoint.pricing?.prompt),
    completionPerM: perMillion(endpoint.pricing?.completion),
    cacheReadPerM: perMillion(endpoint.pricing?.input_cache_read),
    cacheWritePerM: perMillion(endpoint.pricing?.input_cache_write),
    discount: endpoint.pricing?.discount ?? null,
    overrides: endpoint.pricing?.overrides ?? [],
    // Every pricing field as listed, so a field this summary does not name is still in the report.
    pricing: endpoint.pricing ?? null,
    contextLength: endpoint.context_length,
    maxCompletionTokens: endpoint.max_completion_tokens,
    maxPromptTokens: endpoint.max_prompt_tokens,
    listsTools: (endpoint.supported_parameters ?? []).includes("tools"),
    toolChoice: endpoint.supports_tool_choice ?? null,
    supportedParameters: endpoint.supported_parameters ?? [],
    status: endpoint.status,
    uptime1d: endpoint.uptime_last_1d ?? null,
    uptime30m: endpoint.uptime_last_30m ?? null,
    latencyP50Ms30m: endpoint.latency_last_30m?.p50 ?? null,
  }));
  const zdrEntries = zdrList.filter((entry) => entry.model_id === modelId);
  return {
    model: modelId,
    architecture: endpointsResponse?.data?.architecture ?? null,
    endpoints: rows,
    zdrEndpointCount: zdrEntries.length,
    zdrCompanies: [...new Set(zdrEntries.map((entry) => entry.provider_name))].sort(),
    zdrTags: [...new Set(zdrEntries.map((entry) => entry.tag))],
    priceCeiling: priceCeiling(zdrEntries),
  };
}

/** A 200 that carried a completion of any kind: a host produced it, so it must say which. */
const COMPLETED = new Set(["answer", "tool_calls", "empty", "truncated", "content_filter"]);
const ANSWERED = new Set(["answer", "tool_calls"]);

function chatAttemptsOf(report, modelId) {
  return [
    ...report.probes.filter((probe) => probe.model === modelId).flatMap((probe) => probe.attempts),
    ...report.ceilingProbes
      .filter((probe) => probe.model === modelId)
      .flatMap((probe) => probe.attempts),
    ...report.turns
      .filter((turn) => turn.model === modelId)
      .flatMap((turn) => turn.steps.flatMap((step) => step.attempts)),
  ];
}

/** What a finished run proves, per chat model and per speech candidate. */
export function verdict(report) {
  const models = {};
  for (const model of CHAT_MODELS) {
    const attempts = chatAttemptsOf(report, model.id);
    const offListHosts = attempts
      .filter((attempt) => attempt.hostOnZdrList === false)
      .map((attempt) => ({ at: attempt.at, provider: attempt.provider }));
    const otherModels = attempts
      .filter((attempt) => attempt.servedModelMatches === false)
      .map((attempt) => ({ at: attempt.at, servedModel: attempt.servedModel }));
    const unattributed = attempts.filter(
      (attempt) =>
        COMPLETED.has(attempt.outcome) && (attempt.provider == null || attempt.servedModel == null),
    ).length;
    const answeredFromListedHost = attempts.filter(
      (attempt) =>
        ANSWERED.has(attempt.outcome) &&
        attempt.hostOnZdrList === true &&
        attempt.servedModelMatches === true,
    ).length;
    const cutShort = report.abandoned
      .filter((entry) => entry.model === model.id)
      .map((entry) => entry.reason);
    models[model.id] = {
      attempts: attempts.length,
      answeredFromListedHost,
      offListHosts,
      otherModels,
      unattributed,
      cutShort,
      proven:
        answeredFromListedHost > 0 &&
        offListHosts.length === 0 &&
        otherModels.length === 0 &&
        unattributed === 0 &&
        cutShort.length === 0,
    };
  }
  const stt = {};
  if (report.sttRequested) {
    for (const model of STT_CANDIDATES) {
      const entry = report.stt.find((row) => row.model === model);
      const sent = Boolean(entry) && !entry.skipped;
      stt[model] = {
        sent,
        offListHost: entry?.hostOnZdrList === false ? entry.provider : null,
        proven:
          sent &&
          entry.httpStatus === 200 &&
          typeof entry.transcript === "string" &&
          entry.hostOnZdrList === true,
      };
    }
  }
  const breach =
    Boolean(report.breach) ||
    Object.values(models).some((m) => m.offListHosts.length > 0 || m.otherModels.length > 0) ||
    Object.values(stt).some((s) => s.offListHost != null);
  const proven =
    !breach &&
    !report.refused &&
    !report.failed &&
    !report.stopped &&
    Object.values(models).every((m) => m.proven) &&
    Object.values(stt).every((s) => s.proven);
  return { models, stt, breach, proven };
}

/** The process exit code for a finished run. A breach outranks every other outcome. */
export function exitCodeFor(report) {
  if (report.refused) return EXIT.refused;
  if (report.breach || report.verdict?.breach) return EXIT.breach;
  if (report.failed) return EXIT.failed;
  if (report.stopped) return EXIT.stopped;
  if (!report.verdict?.proven) return EXIT.unproven;
  return EXIT.done;
}

const usd = (value) => `$${Number(value).toFixed(6)}`;

// ── the live run ────────────────────────────────────────────────────────────────────────────────

function context({ env, fetchImpl, now, sleep, log }) {
  const key = env[LIVE_KEY_ENV].trim();
  const secrets = [key, env[MODERATION_KEY_ENV], env.OPENROUTER_MANAGEMENT_KEY].filter(Boolean);
  const headers = { Authorization: `Bearer ${key}`, "Content-Type": "application/json" };
  if (env.OPENROUTER_HTTP_REFERER) headers["HTTP-Referer"] = env.OPENROUTER_HTTP_REFERER;
  if (env.OPENROUTER_X_TITLE) headers["X-Title"] = env.OPENROUTER_X_TITLE;
  return {
    base: env.OPENROUTER_BASE_URL?.replace(/\/+$/, "") || API_BASE,
    fetch: fetchImpl,
    headers,
    now,
    sleep,
    secrets,
    log: (line) => log(redact(line, secrets)),
  };
}

async function getJson(ctx, path) {
  const response = await ctx.fetch(`${ctx.base}${path}`, {
    headers: ctx.headers,
    signal: AbortSignal.timeout(CALL_TIMEOUT_MS),
  });
  if (!response.ok) throw new Error(`GET ${path} answered ${response.status}`);
  return response.json();
}

async function keyUsage(ctx) {
  const body = await getJson(ctx, "/key");
  const data = body?.data ?? {};
  // The label is left behind on purpose: OpenRouter shows part of the key in it.
  return {
    at: new Date(ctx.now()).toISOString(),
    usage: data.usage ?? null,
    usageDaily: data.usage_daily ?? null,
    limit: data.limit ?? null,
    limitRemaining: data.limit_remaining ?? null,
  };
}

/** The account's credit. Never throws: a credit that cannot be read is a reason to refuse. */
async function accountCredit(ctx) {
  const at = new Date(ctx.now()).toISOString();
  try {
    const data = (await getJson(ctx, "/credits"))?.data ?? {};
    const total = data.total_credits;
    const used = data.total_usage;
    if (!(Number.isFinite(total) && Number.isFinite(used))) {
      return { at, error: "GET /credits gave no numeric total_credits and total_usage" };
    }
    return { at, totalUsd: total, usedUsd: used, remainingUsd: total - used };
  } catch (error) {
    return { at, error: redact(error?.message ?? String(error), ctx.secrets) };
  }
}

/** Reads the zero-retention list and remembers when, so nothing is judged on old news. */
async function readZdrList(ctx, state, why) {
  const body = await getJson(ctx, "/endpoints/zdr");
  if (!Array.isArray(body?.data)) throw new Error("GET /endpoints/zdr answered without a list");
  state.zdr = { list: body.data, readAt: ctx.now() };
  state.zdrReads.push({
    at: new Date(state.zdr.readAt).toISOString(),
    entries: body.data.length,
    why,
  });
  return body.data;
}

/**
 * Whether the host a response named is on that model's zero-retention list: `null` when no host was
 * named. A mismatch is read again before it is believed, because a company can join the list after
 * the last read and be routed at once.
 */
async function hostOnZdrList(ctx, state, modelId, provider) {
  if (provider == null) return null;
  if (ctx.now() - state.zdr.readAt > ZDR_LIST_MAX_AGE_MS) {
    await readZdrList(ctx, state, "served-host check: the last read was over a minute old");
  }
  if (companyOnZdrList(state.zdr.list, modelId, provider)) return true;
  await readZdrList(ctx, state, `served-host check: ${provider} was not on the last read`);
  return companyOnZdrList(state.zdr.list, modelId, provider);
}

/** One chat call, streaming or not, reduced to what the report keeps. */
async function chatAttempt(ctx, body) {
  assertRetentionShape(body);
  const started = ctx.now();
  const attempt = {
    at: new Date(started).toISOString(),
    httpStatus: null,
    transportError: null,
    error: null,
    provider: null,
    servedModel: null,
    firstTokenMs: null,
    totalMs: null,
    content: "",
    reasoningChars: 0,
    toolCalls: [],
    finishReason: null,
    usage: null,
  };
  let response;
  try {
    response = await ctx.fetch(`${ctx.base}/chat/completions`, {
      method: "POST",
      headers: ctx.headers,
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(CALL_TIMEOUT_MS),
    });
    attempt.httpStatus = response.status;
    if (response.status !== 200) {
      const parsed = safeJson(await response.text());
      attempt.error = errorCode(parsed?.error);
      attempt.provider = errorProvider(parsed?.error);
      // A routing refusal names the missing capability, and it is the fact a tool probe exists
      // to find. It carries no prompt text; it is still cut short and redacted.
      attempt.refusal = redact(parsed?.error?.message ?? "", ctx.secrets).slice(0, 200);
    } else if (body.stream) {
      const decoder = new TextDecoder();
      let buffer = "";
      for await (const bytes of response.body) {
        buffer += decoder.decode(bytes, { stream: true });
        for (let index = buffer.indexOf("\n"); index >= 0; index = buffer.indexOf("\n")) {
          applySseLine(attempt, buffer.slice(0, index).trim(), ctx.now() - started);
          buffer = buffer.slice(index + 1);
        }
      }
      applySseLine(attempt, buffer.trim(), ctx.now() - started);
    } else {
      const parsed = safeJson(await response.text()) ?? {};
      if (parsed.error) attempt.error = errorCode(parsed.error);
      attempt.provider = parsed.provider ?? errorProvider(parsed.error);
      attempt.servedModel = parsed.model ?? null;
      const choice = parsed.choices?.[0];
      attempt.content = choice?.message?.content ?? "";
      attempt.reasoningChars = (choice?.message?.reasoning ?? "").length;
      attempt.toolCalls = choice?.message?.tool_calls ?? [];
      attempt.finishReason = choice?.finish_reason ?? null;
      attempt.usage = parsed.usage ?? null;
    }
  } catch (error) {
    attempt.transportError = error?.name === "TimeoutError" ? "timeout" : "transport";
  }
  attempt.totalMs = ctx.now() - started;
  attempt.outcome = classify(attempt);
  return attempt;
}

function safeJson(text) {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

/** What the report keeps of an attempt: numbers and classes, not the model's words. */
function record(attempt, extra = {}) {
  const usage = attempt.usage ?? {};
  return {
    ...extra,
    at: attempt.at,
    outcome: attempt.outcome,
    httpStatus: attempt.httpStatus,
    errorCode: attempt.error?.code ?? null,
    errorType: attempt.error?.type ?? null,
    refusal: attempt.refusal || undefined,
    provider: attempt.provider,
    servedModel: attempt.servedModel,
    finishReason: attempt.finishReason,
    firstTokenMs: attempt.firstTokenMs,
    totalMs: attempt.totalMs,
    promptTokens: usage.prompt_tokens ?? null,
    completionTokens: usage.completion_tokens ?? null,
    reasoningTokens: usage.completion_tokens_details?.reasoning_tokens ?? null,
    costUsd: usage.cost ?? null,
    upstreamCostUsd: usage.cost_details?.upstream_inference_cost ?? null,
    contentChars: attempt.content.length,
    reasoningChars: attempt.reasoningChars,
    toolCalled: attempt.toolCalls.map((call) => call.function?.name).filter(Boolean),
  };
}

/** Settles a billed call and hands back an overshoot instead of throwing it, so a breach outranks it. */
function settleCatching(budget, actualUsd, worstUsd) {
  try {
    budget.settle(actualUsd, worstUsd);
    return null;
  } catch (error) {
    if (error instanceof BudgetError) return error;
    throw error;
  }
}

/** Stops a model's traffic, once, and says why in the report. */
function cutShort(ctx, state, modelId, reason) {
  if (state.halted[modelId]) return;
  state.halted[modelId] = reason;
  state.abandoned.push({ model: modelId, at: new Date(ctx.now()).toISOString(), reason });
  ctx.log(`  ${modelId}: ${reason}`);
}

/** Counts a rate limit against the model's cap, and stops the model's traffic when it is reached. */
function countRateLimit(ctx, state, modelId) {
  state.rateLimits[modelId] = (state.rateLimits[modelId] ?? 0) + 1;
  const cap = CHAT_MODELS.find((model) => model.id === modelId)?.rateLimitCap;
  if (cap != null && state.rateLimits[modelId] >= cap) {
    cutShort(
      ctx,
      state,
      modelId,
      `${cap} rate limits (429) counted on every call, retries included; no further request for ` +
        "this model is sent, because its upstream is the moderation screen's (D104 constraint 4)",
    );
  }
}

function listMark(onList) {
  if (onList === true) return " (zero-retention list: yes)";
  if (onList === false) return " (zero-retention list: NO)";
  return "";
}

/**
 * Sends a call under the budget, retrying a rate limit or an upstream failure with backoff. Each
 * attempt goes into `into` as soon as it returns, so a stop thrown after it still leaves it in the
 * report. Returns the last attempt, or `null` when none was sent because the model's traffic stopped.
 */
async function guardedCall(ctx, state, body, what, { into, extraTokens = 0, images = 0 }) {
  const ceiling = state.ceilings[body.model];
  const worst =
    (estimateTokens(body.messages) + estimateTokens(body.tools ?? []) + extraTokens) *
      ceiling.prompt +
    body.max_tokens * ceiling.completion +
    ceiling.request +
    images * ceiling.image;
  let last = null;
  for (let n = 1; n <= MAX_ATTEMPTS; n += 1) {
    if (state.halted[body.model]) return last;
    state.budget.admit(worst, what);
    const attempt = await chatAttempt(ctx, body);
    last = attempt;
    const { charged, reported } = chargeFor(attempt.usage?.cost, worst);
    const entry = record(attempt, {
      attemptNo: n,
      worstCaseUsd: worst,
      chargedUsd: charged,
      costReported: reported,
      reservationUndershot: charged > worst,
    });
    into.push(entry);
    const overshoot = settleCatching(state.budget, attempt.usage?.cost, worst);
    entry.hostOnZdrList = await hostOnZdrList(ctx, state, body.model, attempt.provider);
    entry.servedModelMatches =
      attempt.servedModel == null ? null : attempt.servedModel === body.model;
    ctx.log(
      `  ${what} #${n}: ${attempt.outcome}${attempt.error?.code ? ` (${attempt.error.code})` : ""} ` +
        `via ${attempt.provider ?? "-"}${listMark(entry.hostOnZdrList)} in ${attempt.totalMs} ms, ${usd(charged)}`,
    );
    if (entry.hostOnZdrList === false) {
      throw new BreachError(
        `stopping after ${what} #${n}: ${attempt.provider} served ${body.model} and is not on its zero-retention list`,
      );
    }
    if (entry.servedModelMatches === false) {
      throw new BreachError(
        `stopping after ${what} #${n}: the response named model ${attempt.servedModel}, not the pinned ${body.model}`,
      );
    }
    if (overshoot) throw overshoot;
    if (isRateLimit(attempt)) countRateLimit(ctx, state, body.model);
    if (state.halted[body.model]) return attempt;
    if (!isRetryable(attempt) || n === MAX_ATTEMPTS) return attempt;
    await ctx.sleep(BACKOFF_MS * n);
  }
  return last;
}

async function endpointProbes(ctx, state, report) {
  const image = `data:image/png;base64,${solidPng(64, [220, 20, 20]).toString("base64")}`;
  for (const model of CHAT_MODELS) {
    for (const tag of report.catalogue.chat[model.id].zdrTags) {
      if (state.halted[model.id]) break;
      const system = { role: "system", content: SYSTEM_PROMPT };
      const toolBody = chatBody({
        model: model.id,
        messages: [system, { role: "user", content: TOOL_PROBE_PROMPT }],
        maxTokens: PROBE_MAX_TOKENS,
        tools: TOOLS,
        only: tag,
      });
      const toolProbe = { kind: "tools", model: model.id, pinnedTag: tag, attempts: [] };
      report.probes.push(toolProbe);
      const tools = await guardedCall(ctx, state, toolBody, `${model.role} ${tag} tools`, {
        into: toolProbe.attempts,
      });
      if (tools?.outcome !== "tool_calls" && !state.halted[model.id]) {
        const control = chatBody({
          model: model.id,
          messages: [system, { role: "user", content: CEILING_PROBE_PROMPT }],
          maxTokens: PROBE_MAX_TOKENS,
          only: tag,
        });
        const controlProbe = {
          kind: "no-tools-control",
          model: model.id,
          pinnedTag: tag,
          attempts: [],
        };
        report.probes.push(controlProbe);
        await guardedCall(ctx, state, control, `${model.role} ${tag} no-tools`, {
          into: controlProbe.attempts,
        });
      }
      if (state.halted[model.id]) break;
      const imageBody = chatBody({
        model: model.id,
        messages: [
          {
            role: "user",
            content: [
              { type: "text", text: IMAGE_PROBE_PROMPT },
              { type: "image_url", image_url: { url: image } },
            ],
          },
        ],
        maxTokens: PROBE_MAX_TOKENS,
        only: tag,
      });
      const imageProbe = {
        kind: "image",
        model: model.id,
        pinnedTag: tag,
        answer: null,
        attempts: [],
      };
      report.probes.push(imageProbe);
      const seen = await guardedCall(ctx, state, imageBody, `${model.role} ${tag} image`, {
        into: imageProbe.attempts,
        extraTokens: 2000,
        images: 1,
      });
      imageProbe.answer = seen?.content.trim().slice(0, 40) ?? null;
    }
  }
}

async function ceilingProbes(ctx, state, report) {
  for (const model of CHAT_MODELS) {
    for (let n = 1; n <= 3; n += 1) {
      if (state.halted[model.id]) break;
      const probe = { model: model.id, maxTokens: 8, temperature: 0, attempts: [] };
      report.ceilingProbes.push(probe);
      await guardedCall(
        ctx,
        state,
        ceilingProbeBody(model.id),
        `${model.role} max_tokens=8 #${n}`,
        {
          into: probe.attempts,
        },
      );
    }
  }
}

async function representativeTurns(ctx, state, report, count) {
  for (const model of CHAT_MODELS) {
    let failedInARow = 0;
    for (const [index, prompt] of PROMPTS.slice(0, count).entries()) {
      if (state.halted[model.id]) break;
      if (failedInARow >= GIVE_UP_AFTER) {
        cutShort(
          ctx,
          state,
          model.id,
          `${GIVE_UP_AFTER} turns in a row failed, on the first call or the call after a tool result (stopped before prompt ${index + 1})`,
        );
        break;
      }
      const messages = [
        { role: "system", content: SYSTEM_PROMPT },
        { role: "user", content: prompt },
      ];
      const turn = { model: model.id, prompt: index + 1, steps: [] };
      report.turns.push(turn);
      const firstStep = { step: 1, attempts: [] };
      turn.steps.push(firstStep);
      const done = await guardedCall(
        ctx,
        state,
        chatBody({
          model: model.id,
          messages,
          maxTokens: TURN_MAX_TOKENS,
          tools: TOOLS,
          stream: true,
        }),
        `${model.role} turn ${index + 1}`,
        { into: firstStep.attempts },
      );
      if (!done || !ANSWERED.has(done.outcome)) {
        failedInARow += 1;
        continue;
      }
      if (done.outcome !== "tool_calls") {
        failedInARow = 0;
        continue;
      }
      if (state.halted[model.id]) break;
      const calls = done.toolCalls.map((call, n) => ({ ...call, id: call.id ?? `call_${n}` }));
      const followUp = [
        ...messages,
        { role: "assistant", content: done.content || null, tool_calls: calls },
        ...calls.map((call) => ({
          role: "tool",
          tool_call_id: call.id,
          content: JSON.stringify(SYNTHETIC_TOOL_RESULTS[call.function.name] ?? { ok: true }),
        })),
      ];
      const secondStep = { step: 2, attempts: [] };
      turn.steps.push(secondStep);
      const after = await guardedCall(
        ctx,
        state,
        chatBody({
          model: model.id,
          messages: followUp,
          maxTokens: TURN_MAX_TOKENS,
          tools: TOOLS,
          stream: true,
        }),
        `${model.role} turn ${index + 1} after tool`,
        { into: secondStep.attempts },
      );
      failedInARow = after && ANSWERED.has(after.outcome) ? 0 : failedInARow + 1;
    }
  }
}

/**
 * The transcription gate, read immediately before the call it guards. The API takes no routing
 * filter, so the only protection is that every endpoint the model has right now is on the
 * zero-retention list right now. The catalogue read at the start of the run is not used.
 */
async function sttGate(ctx, state, model) {
  const endpoints = (await getJson(ctx, `/models/${model}/endpoints`))?.data?.endpoints ?? [];
  const endpointsReadAt = new Date(ctx.now()).toISOString();
  const zdrList = await readZdrList(ctx, state, `transcription gate for ${model}`);
  return {
    endpointsReadAt,
    zdrReadAt: new Date(state.zdr.readAt).toISOString(),
    endpoints: endpoints.map((endpoint) => ({
      provider: endpoint.provider_name,
      tag: endpoint.tag,
      zdr: onZdrList(endpoint, zdrList),
    })),
    everyEndpointZdr: everyEndpointZdr(endpoints, zdrList),
  };
}

async function sttChecks(ctx, state, report, audioPath) {
  const bytes = readFileSync(audioPath);
  const format = extname(audioPath).slice(1).toLowerCase();
  const seconds = format === "wav" ? wavSeconds(bytes) : null;
  if (!seconds) {
    report.stt.push({
      skipped: `cannot read the duration of ${format || "this"} audio; use a PCM WAV`,
    });
    return;
  }
  for (const model of STT_CANDIDATES) {
    const gate = await sttGate(ctx, state, model);
    if (!gate.everyEndpointZdr) {
      // A model with even one host off the list could send the audio there. Nothing is sent.
      report.stt.push({
        model,
        gate,
        skipped: "not every endpoint was on the zero-retention list when read just before the call",
      });
      continue;
    }
    const worst = seconds * STT_RESERVE_USD_PER_SECOND;
    state.budget.admit(worst, `${model} transcription`);
    const started = ctx.now();
    const entry = { model, gate, at: new Date(started).toISOString(), audioSeconds: seconds };
    report.stt.push(entry);
    let cost = null;
    try {
      const response = await ctx.fetch(`${ctx.base}/audio/transcriptions`, {
        method: "POST",
        headers: ctx.headers,
        body: JSON.stringify({ model, input_audio: { data: bytes.toString("base64"), format } }),
        signal: AbortSignal.timeout(CALL_TIMEOUT_MS),
      });
      entry.httpStatus = response.status;
      const parsed = safeJson(await response.text()) ?? {};
      entry.totalMs = ctx.now() - started;
      entry.errorCode = parsed.error?.code ?? null;
      entry.transcript = typeof parsed.text === "string" ? parsed.text.slice(0, 200) : null;
      entry.billedSeconds = parsed.usage?.seconds ?? null;
      cost = parsed.usage?.cost ?? null;
      entry.costUsd = cost;
      entry.usdPerSecond = cost != null && seconds ? cost / seconds : null;
      entry.provider = errorProvider(parsed.error);
      const generation = response.headers.get("x-generation-id");
      if (generation) entry.provider = (await servedBy(ctx, generation)) ?? entry.provider;
    } catch (error) {
      entry.transportError = error?.name === "TimeoutError" ? "timeout" : "transport";
      entry.totalMs = ctx.now() - started;
    }
    const { charged, reported } = chargeFor(cost, worst);
    Object.assign(entry, { worstCaseUsd: worst, chargedUsd: charged, costReported: reported });
    const overshoot = settleCatching(state.budget, cost, worst);
    entry.hostOnZdrList = await hostOnZdrList(ctx, state, model, entry.provider ?? null);
    ctx.log(
      `  ${model}: ${entry.httpStatus ?? entry.transportError} via ${entry.provider ?? "-"}` +
        `${listMark(entry.hostOnZdrList)}, ${usd(charged)}`,
    );
    if (entry.hostOnZdrList === false) {
      throw new BreachError(
        `stopping after ${model} transcription: ${entry.provider} served it and is not on its zero-retention list`,
      );
    }
    if (overshoot) throw overshoot;
  }
}

/** The host that served a generation. The record can lag the response by a moment. */
async function servedBy(ctx, generationId) {
  for (let n = 0; n < 4; n += 1) {
    const response = await ctx.fetch(
      `${ctx.base}/generation?id=${encodeURIComponent(generationId)}`,
      {
        headers: ctx.headers,
        signal: AbortSignal.timeout(CALL_TIMEOUT_MS),
      },
    );
    if (response.ok) {
      const body = safeJson(await response.text());
      return body?.data?.provider_name ?? null;
    }
    await ctx.sleep(2000);
  }
  return null;
}

/**
 * Every transcription model as the catalogue lists it at the start of the run. These are dated facts
 * for the report; the gate in front of each transcription call reads its own (`sttGate`).
 */
async function sttCatalogue(ctx, zdrList) {
  const listing = await getJson(ctx, "/models?output_modalities=transcription");
  const out = [];
  for (const model of listing?.data ?? []) {
    const endpoints = (await getJson(ctx, `/models/${model.id}/endpoints`))?.data?.endpoints ?? [];
    const rows = endpoints.map((endpoint) => ({
      provider: endpoint.provider_name,
      tag: endpoint.tag,
      zdr: onZdrList(endpoint, zdrList),
      // Recorded as listed. For speech models the field is not in one unit across hosts.
      listedPrompt: endpoint.pricing?.prompt ?? null,
      listedCompletion: endpoint.pricing?.completion ?? null,
      pricing: endpoint.pricing ?? null,
      uptime1d: endpoint.uptime_last_1d ?? null,
      sttLatencyP50Ms: endpoint.perf_last_30m_by_workload?.stt?.latency?.p50 ?? null,
    }));
    out.push({
      model: model.id,
      candidate: STT_CANDIDATES.includes(model.id),
      endpoints: rows,
      everyEndpointZdr: everyEndpointZdr(endpoints, zdrList),
    });
  }
  return out;
}

/** Everything one run measured. Exported so the self-test can drive it against a fake server. */
export async function runLive({ env, fetchImpl, now = Date.now, sleep, log, options }) {
  const ctx = context({
    env,
    fetchImpl,
    now,
    sleep: sleep ?? ((ms) => new Promise((done) => setTimeout(done, ms))),
    log,
  });
  const report = {
    tool: "tools/openrouter-live-check.mjs",
    startedAt: new Date(now()).toISOString(),
    keyVariable: LIVE_KEY_ENV,
    retention: RETENTION,
    maxUsd: options.maxUsd,
    balanceFloorUsd: BALANCE_FLOOR_USD,
    models: CHAT_MODELS,
    promptsPerModel: options.prompts,
    sttRequested: Boolean(options.sttAudio),
    keyUsage: {},
    credits: {},
    catalogue: { chat: {}, stt: [], zdrReads: [] },
    probes: [],
    ceilingProbes: [],
    turns: [],
    abandoned: [],
    rateLimits: {},
    stt: [],
    refused: null,
    breach: null,
    stopped: null,
    failed: null,
  };
  const state = {
    budget: new Budget(options.maxUsd),
    ceilings: {},
    zdr: null,
    zdrReads: report.catalogue.zdrReads,
    abandoned: report.abandoned,
    rateLimits: report.rateLimits,
    halted: {},
  };
  report.keyUsage.before = await keyUsage(ctx);
  ctx.log(`key usage before: ${report.keyUsage.before.usage}`);
  report.credits.before = await accountCredit(ctx);
  ctx.log(`account credit left before: ${report.credits.before.remainingUsd ?? "unreadable"}`);
  report.refused = balanceRefusal(report.credits.before, options.maxUsd);
  if (report.refused) {
    ctx.log(report.refused);
  } else {
    const zdrList = await readZdrList(ctx, state, "catalogue");
    report.catalogue.zdrListSize = zdrList.length;
    for (const model of CHAT_MODELS) {
      const facts = summariseEndpoints(
        model.id,
        await getJson(ctx, `/models/${model.id}/endpoints`),
        zdrList,
      );
      report.catalogue.chat[model.id] = facts;
      state.ceilings[model.id] = facts.priceCeiling;
      ctx.log(
        `${model.id}: ${facts.zdrEndpointCount} zero-retention endpoints, ${facts.zdrCompanies.length} companies` +
          (facts.priceCeiling.unpricedFields.length > 0
            ? `; pricing fields the ceiling does not price: ${facts.priceCeiling.unpricedFields.join(", ")}`
            : ""),
      );
    }
    report.catalogue.stt = await sttCatalogue(ctx, zdrList);
    try {
      for (const model of CHAT_MODELS) {
        if (report.catalogue.chat[model.id].zdrEndpointCount === 0) {
          throw new BudgetError(`${model.id} has no zero-retention endpoint; nothing is sent`);
        }
      }
      if (!options.skipProbes) await endpointProbes(ctx, state, report);
      await ceilingProbes(ctx, state, report);
      await representativeTurns(ctx, state, report, options.prompts);
      if (options.sttAudio) await sttChecks(ctx, state, report, options.sttAudio);
    } catch (error) {
      // Whatever the reason, the run ends here — but it has already spent money, so the key's usage
      // and the account's credit are still read back and the report still written. A defect must
      // not cost the measurement of its cost.
      if (error instanceof BreachError) report.breach = error.message;
      else if (error instanceof BudgetError) report.stopped = error.message;
      else report.failed = redact(`${error?.name}: ${error?.message}`, ctx.secrets);
      ctx.log(report.breach ?? report.stopped ?? report.failed);
    }
    report.keyUsage.after = await keyUsage(ctx);
    report.credits.after = await accountCredit(ctx);
  }
  const { before, after } = report.credits;
  report.spend = {
    summedFromResponsesUsd: state.budget.spentUsd,
    paidCalls: state.budget.calls,
    keyUsageDeltaUsd:
      report.keyUsage.after?.usage != null && report.keyUsage.before.usage != null
        ? report.keyUsage.after.usage - report.keyUsage.before.usage
        : null,
    // Account-wide: anything else on the account that spent during the run is in this figure too.
    accountUsageDeltaUsd:
      Number.isFinite(after?.usedUsd) && Number.isFinite(before?.usedUsd)
        ? after.usedUsd - before.usedUsd
        : null,
  };
  report.finishedAt = new Date(now()).toISOString();
  report.summary = summarise(report);
  report.verdict = verdict(report);
  return report;
}

/** Per-model distributions over every turn attempt that produced an answer or a tool call. */
export function summarise(report) {
  const out = {};
  for (const model of CHAT_MODELS) {
    const steps = report.turns
      .filter((turn) => turn.model === model.id)
      .flatMap((turn) => turn.steps.map((step) => ({ step: step.step, attempts: step.attempts })));
    const attempts = steps.flatMap((step) => step.attempts);
    const good = attempts.filter((a) => ANSWERED.has(a.outcome));
    const pick = (list, field) => list.map((a) => a[field]);
    const dist = (values) => ({
      p50: percentile(values, 50),
      p95: percentile(values, 95),
      max: percentile(values, 100),
      n: values.filter(Number.isFinite).length,
    });
    const count = (values) =>
      values.reduce((acc, value) => {
        acc[value ?? "null"] = (acc[value ?? "null"] ?? 0) + 1;
        return acc;
      }, {});
    out[model.id] = {
      attempts: attempts.length,
      outcomes: count(pick(attempts, "outcome")),
      errorCodes: count(
        pick(
          attempts.filter((a) => a.errorCode != null),
          "errorCode",
        ),
      ),
      servedBy: count(pick(good, "provider")),
      finishReasons: count(pick(good, "finishReason")),
      firstTokenMs: dist(pick(good, "firstTokenMs")),
      totalMs: dist(pick(good, "totalMs")),
      completionTokens: dist(pick(good, "completionTokens")),
      reasoningTokens: dist(pick(good, "reasoningTokens")),
      costUsd: dist(pick(good, "costUsd")),
      reservationUndershot: attempts.filter((a) => a.reservationUndershot).length,
    };
  }
  return out;
}

// ── entry point ─────────────────────────────────────────────────────────────────────────────────

export function parseArgs(argv) {
  const options = { prompts: PROMPTS.length, maxUsd: DEFAULT_MAX_USD, skipProbes: false };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--prompts") options.prompts = Number(argv[++i]);
    else if (arg === "--max-usd") options.maxUsd = Number(argv[++i]);
    else if (arg === "--out") options.out = argv[++i];
    else if (arg === "--stt-audio") options.sttAudio = argv[++i];
    else if (arg === "--skip-probes") options.skipProbes = true;
    else throw new Error(`unknown argument: ${arg}`);
  }
  if (
    !(
      Number.isInteger(options.prompts) &&
      options.prompts >= 0 &&
      options.prompts <= PROMPTS.length
    )
  ) {
    throw new Error(`--prompts must be a whole number from 0 to ${PROMPTS.length}`);
  }
  if (!(Number.isFinite(options.maxUsd) && options.maxUsd > 0)) {
    throw new Error("--max-usd must be a positive number");
  }
  return options;
}

async function main() {
  if (process.argv.includes("--self-test")) {
    const suite = join(import.meta.dirname, "openrouter-live-check.test.mjs");
    const run = spawnSync(process.execPath, ["--test", suite], { stdio: "inherit" });
    process.exit(run.status ?? 1);
  }
  const refused = refusal(process.env);
  if (refused) {
    process.stderr.write(`${refused}\n`);
    process.exit(EXIT.refused);
  }
  const options = parseArgs(process.argv.slice(2));
  const report = await runLive({
    env: process.env,
    fetchImpl: globalThis.fetch,
    log: (line) => process.stdout.write(`${line}\n`),
    options,
  });
  const { env } = process;
  const secrets = [env[LIVE_KEY_ENV], env[MODERATION_KEY_ENV], env.OPENROUTER_MANAGEMENT_KEY];
  const out =
    options.out ??
    join(tmpdir(), `openrouter-live-check-${report.startedAt.replace(/[:.]/g, "-")}.json`);
  writeFileSync(out, `${redact(JSON.stringify(report, null, 2), secrets)}\n`);
  const brief = {
    spend: report.spend,
    refused: report.refused,
    breach: report.breach,
    stopped: report.stopped,
    failed: report.failed,
    abandoned: report.abandoned,
    verdict: report.verdict,
    summary: report.summary,
  };
  process.stdout.write(`${redact(JSON.stringify(brief, null, 2), secrets)}\n`);
  process.stdout.write(`report: ${out}\n`);
  process.exitCode = exitCodeFor(report);
}

const invokedDirectly =
  process.argv[1] !== undefined &&
  resolve(process.argv[1]).toLowerCase() === fileURLToPath(import.meta.url).toLowerCase();
if (invokedDirectly) await main();
