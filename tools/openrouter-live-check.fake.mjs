// SPDX-License-Identifier: Apache-2.0
// A fake OpenRouter for `tools/openrouter-live-check.test.mjs`. No network: it answers `fetch` calls
// in-process. It is a module of its own so a test can also preload it into a child process and see
// what the real entry point exits with, without a key and without a live call.
//
// It must NOT import `openrouter-live-check.mjs`: preloaded into a child whose entry point is that
// file, the import would start the entry point's `main()` before this fake had replaced `fetch`.

import assert from "node:assert/strict";

export const FAKE_KEY = "sk-or-v1-0123456789abcdef-fake-self-test-key";
export const FLASH = "deepseek/deepseek-v4.1-flash";
export const LUNA = "openai/gpt-5.6-luna";
export const SPEECH = Object.freeze(["openai/whisper-large-v3", "openai/whisper-large-v3-turbo"]);

export function makeWav(sampleRate, dataBytes) {
  const header = Buffer.alloc(44);
  header.write("RIFF", 0, "ascii");
  header.writeUInt32LE(36 + dataBytes, 4);
  header.write("WAVEfmt ", 8, "ascii");
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(sampleRate, 24);
  header.writeUInt32LE(sampleRate * 2, 28);
  header.writeUInt16LE(2, 32);
  header.writeUInt16LE(16, 34);
  header.write("data", 36, "ascii");
  header.writeUInt32LE(dataBytes, 40);
  return Buffer.concat([header, Buffer.alloc(dataBytes)]);
}

export function clock() {
  let t = Date.parse("2026-09-17T00:00:00Z");
  return () => {
    t += 250;
    return t;
  };
}

/** `price` is the completion price, or an object of pricing fields laid over the default prices. */
export function endpoint(model, provider, tag, extra = {}, price = "0.0000012") {
  return {
    name: `${provider} | ${model}-20260910`,
    model_id: model,
    provider_name: provider,
    tag,
    pricing:
      typeof price === "object"
        ? { prompt: "0.0000003", completion: "0.0000012", ...price }
        : { prompt: "0.0000003", completion: price },
    context_length: 1048576,
    max_completion_tokens: 131072,
    supported_parameters: ["max_tokens", "tools", "tool_choice"],
    status: 0,
    ...extra,
  };
}

export function catalogue(model, price) {
  if (model === FLASH) {
    return {
      data: {
        id: FLASH,
        endpoints: [
          endpoint(FLASH, "BaseTen", "baseten/fp8", {}, price),
          endpoint(FLASH, "BaseTen", "baseten/fp8", {}, price),
          endpoint(
            FLASH,
            "SiliconFlow",
            "siliconflow/fp8",
            { supported_parameters: ["max_tokens"] },
            price,
          ),
          endpoint(FLASH, "DeepSeek", "deepseek", {}, price),
        ],
      },
    };
  }
  return {
    data: {
      id: LUNA,
      endpoints: [
        endpoint(LUNA, "Azure", "azure", { supported_parameters: ["max_tokens"] }, price),
        endpoint(LUNA, "OpenAI", "openai", {}, price),
      ],
    },
  };
}

/** The zero-retention list: every Flash endpoint but DeepSeek's, Luna's Azure, and the speech models. */
export function zdrList({
  offListSpeechModel = null,
  price,
  dropSpeech = null,
  addFlashHost = null,
} = {}) {
  const flash = catalogue(FLASH, price).data.endpoints.filter(
    (e) => e.provider_name !== "DeepSeek",
  );
  if (addFlashHost) flash.push(endpoint(FLASH, addFlashHost, `${addFlashHost.toLowerCase()}/fp8`));
  const luna = catalogue(LUNA, price).data.endpoints.filter((e) => e.provider_name === "Azure");
  const speech = SPEECH.filter((model) => model !== offListSpeechModel && model !== dropSpeech).map(
    (model) => endpoint(model, "DeepInfra", "deepinfra"),
  );
  return [...flash, ...luna, ...speech];
}

const HOST_BY_TAG = Object.freeze({
  "baseten/fp8": "BaseTen",
  "siliconflow/fp8": "SiliconFlow",
  azure: "Azure",
});

/**
 * A fake OpenRouter with just enough behaviour to exercise every branch the run takes. By default: a
 * host per model that refuses tools, an in-stream 429 on Luna's first turn, one empty completion, a
 * tool call, a key whose usage moves by 0.50, and an account with plenty of credit. Every option is
 * plain data, so a child process can receive them as JSON.
 *
 * - `completionPrice`: every endpoint's completion price; `extraPricing`: pricing fields laid over
 *   every endpoint's default prices instead.
 * - `credits` / `creditsStatus`: what `GET /credits` answers.
 * - `flashHost` / `lunaHost`: the company an unpinned call names; `flashModel` the model it names.
 * - `lunaRateLimit`: which Luna calls answer 429 — "first-stream" (default), "none", "after-tool"
 *   (every call that carries a tool result), or "all".
 * - `lunaCallsTool`: Luna's first call of a turn returns a tool call.
 * - `flashAfterToolFails`: Flash's call after a tool result answers HTTP 400.
 * - `offListSpeechModel`: a speech model with a second endpoint, off the list, from the start.
 * - `speechGainsEndpoint`: `{ model, fromRead }` — that model's endpoint reads from the n-th on list
 *   a second endpoint, off the list.
 * - `zdrDropsSpeech`: `{ model, fromRead }` — list reads from the n-th on leave that model out.
 * - `zdrAddsFlashHost`: `{ provider, fromRead }` — list reads from the n-th on add that Flash company.
 * - `sttStatus` / `sttServedBy`: the transcription answer and the host `/generation` names.
 */
export function fakeOpenRouter({
  costPerCall = 0.00002,
  completionPrice,
  extraPricing,
  credits = { total_credits: 100, total_usage: 10 },
  creditsStatus = 200,
  flashHost = "BaseTen",
  lunaHost = "Azure",
  flashModel = FLASH,
  lunaRateLimit = "first-stream",
  lunaCallsTool = false,
  flashAfterToolFails = false,
  offListSpeechModel = null,
  speechGainsEndpoint = null,
  zdrDropsSpeech = null,
  zdrAddsFlashHost = null,
  sttStatus = 200,
  sttServedBy = "DeepInfra",
} = {}) {
  const price = extraPricing ?? completionPrice;
  const posts = [];
  const gets = [];
  let keyReads = 0;
  let zdrReads = 0;
  const speechReads = {};
  let lunaStreams = 0;
  let flashStreams = 0;
  const json = (body, status = 200, headers = {}) =>
    new Response(JSON.stringify(body), {
      status,
      headers: { "content-type": "application/json", ...headers },
    });
  const sse = (events) =>
    new Response(
      `${events.map((event) => `data: ${JSON.stringify(event)}\n\n`).join("")}data: [DONE]\n\n`,
      {
        status: 200,
        headers: { "content-type": "text/event-stream" },
      },
    );
  const usage = {
    prompt_tokens: 50,
    completion_tokens: 20,
    cost: costPerCall,
    completion_tokens_details: { reasoning_tokens: 12 },
  };
  const rateLimit = { code: 429, message: "rate-limited upstream" };
  const hasToolResult = (body) => body.messages.some((message) => message.role === "tool");

  async function fetch(url, init = {}) {
    const { pathname, search } = new URL(url);
    const path = pathname.replace(/^\/api\/v1/, "");
    const auth = init.headers?.Authorization ?? "";
    assert.equal(auth, `Bearer ${FAKE_KEY}`, "the key travels only in the Authorization header");
    assert.doesNotMatch(url, /sk-or/, "the key never travels in a URL");
    if (init.method !== "POST") {
      gets.push(path);
      if (path === "/key") {
        keyReads += 1;
        return json({ data: { label: FAKE_KEY.slice(0, 12), usage: keyReads === 1 ? 1 : 1.5 } });
      }
      if (path === "/credits") {
        return creditsStatus === 200
          ? json({ data: credits })
          : json({ error: { code: creditsStatus } }, creditsStatus);
      }
      if (path === "/endpoints/zdr") {
        zdrReads += 1;
        const from = (option) => (option && zdrReads >= option.fromRead ? option : null);
        return json({
          data: zdrList({
            offListSpeechModel,
            price,
            dropSpeech: from(zdrDropsSpeech)?.model ?? null,
            addFlashHost: from(zdrAddsFlashHost)?.provider ?? null,
          }),
        });
      }
      if (path === "/models" && search.includes("transcription")) {
        return json({ data: SPEECH.map((id) => ({ id })) });
      }
      if (path === `/models/${FLASH}/endpoints`) return json(catalogue(FLASH, price));
      if (path === `/models/${LUNA}/endpoints`) return json(catalogue(LUNA, price));
      const speech = SPEECH.find((id) => path === `/models/${id}/endpoints`);
      if (speech) {
        speechReads[speech] = (speechReads[speech] ?? 0) + 1;
        const gains =
          speechGainsEndpoint?.model === speech &&
          speechReads[speech] >= speechGainsEndpoint.fromRead;
        const extra =
          speech === offListSpeechModel || gains ? [endpoint(speech, "Groq", "groq")] : [];
        return json({
          data: { id: speech, endpoints: [endpoint(speech, "DeepInfra", "deepinfra"), ...extra] },
        });
      }
      if (path === "/generation") return json({ data: { provider_name: sttServedBy } });
      return json({ error: { code: 404 } }, 404);
    }
    const body = JSON.parse(init.body);
    posts.push({ path, body });
    if (path === "/audio/transcriptions") {
      if (sttStatus !== 200) {
        return json(
          { error: { code: sttStatus, message: "the request requires more balance" } },
          sttStatus,
        );
      }
      return json({ text: "synthetic", usage: { seconds: 2, cost: 0.000015 } }, 200, {
        "x-generation-id": "gen-fake",
      });
    }
    const pinned = body.provider.only?.[0];
    if (pinned && body.tools && (pinned === "siliconflow/fp8" || pinned === "azure")) {
      return json(
        { error: { code: 404, message: "No endpoints found that support tool use." } },
        404,
      );
    }
    const isLuna = body.model === LUNA;
    const host = pinned ? HOST_BY_TAG[pinned] : isLuna ? lunaHost : flashHost;
    const model = isLuna ? LUNA : flashModel;
    if (isLuna && body.stream) lunaStreams += 1;
    const limited =
      isLuna &&
      (lunaRateLimit === "all" ||
        (lunaRateLimit === "first-stream" && body.stream && lunaStreams === 1) ||
        (lunaRateLimit === "after-tool" && hasToolResult(body)));
    if (limited) {
      posts.at(-1).rateLimited = true;
      return body.stream
        ? sse([{ provider: host, model, choices: [], error: rateLimit }])
        : json({ error: rateLimit });
    }
    if (!body.stream) {
      const toolCall = body.tools
        ? [
            {
              id: "call_1",
              type: "function",
              function: { name: "search_sellers", arguments: "{}" },
            },
          ]
        : undefined;
      return json({
        provider: host,
        model,
        choices: [
          {
            finish_reason: toolCall ? "tool_calls" : "stop",
            message: { content: toolCall ? "" : "red", tool_calls: toolCall },
          },
        ],
        usage,
      });
    }
    const toolCallEvents = (name) => [
      {
        provider: host,
        model,
        choices: [
          {
            delta: {
              tool_calls: [
                { index: 0, id: "call_9", type: "function", function: { name, arguments: "{}" } },
              ],
            },
          },
        ],
      },
      { provider: host, model, choices: [{ delta: {}, finish_reason: "tool_calls" }], usage },
    ];
    if (isLuna) {
      if (lunaCallsTool && !hasToolResult(body)) return sse(toolCallEvents("get_my_profile"));
      return sse([
        { provider: host, model, choices: [{ delta: { content: "An answer." } }] },
        { provider: host, model, choices: [{ delta: {}, finish_reason: "stop" }], usage },
      ]);
    }
    if (flashAfterToolFails && hasToolResult(body)) {
      return json({ error: { code: 400, message: "Provider returned error" } }, 400);
    }
    flashStreams += 1;
    if (flashStreams === 1 || (flashAfterToolFails && !hasToolResult(body))) {
      return sse(toolCallEvents("get_my_profile"));
    }
    if (flashStreams === 3) {
      return sse([
        {
          provider: host,
          model,
          choices: [{ delta: { reasoning: "thinking" }, finish_reason: "length" }],
          usage,
        },
      ]);
    }
    return sse([
      { provider: host, model, choices: [{ delta: { reasoning: "hm" } }] },
      {
        provider: host,
        model,
        choices: [{ delta: { content: "Done." }, finish_reason: "stop" }],
        usage,
      },
    ]);
  }
  return { fetch, posts, gets };
}

/**
 * Replaces `fetch` in this process with the fake, configured from JSON, and reports each POST on
 * stderr so a parent process can count what would have been sent. Used as a preload.
 */
export function installFake(optionsJson) {
  const fake = fakeOpenRouter(JSON.parse(optionsJson || "{}"));
  globalThis.fetch = (url, init = {}) => {
    if (init.method === "POST") process.stderr.write(`FAKE-POST ${new URL(url).pathname}\n`);
    return fake.fetch(url, init);
  };
}
