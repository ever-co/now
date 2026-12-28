// SPDX-License-Identifier: Apache-2.0
import type { APIEvent } from "@solidjs/start/server";
import { lookUp, type SearchResults } from "~/server/search";
import { currentAccount } from "~/server/session";
import { answerOf, SI_MAX_CHARS, termsOf, topicOf } from "~/si/answer";
import { siteOrigin } from "~/site-origin";

/**
 * `POST /api/si`: one question to Ever SI, `{"text": "..."}` in, `{"text", "links"}` out.
 *
 * A POST with the words in its body, never a GET: an address is written into access logs, and
 * nothing a person asks Ever SI may be (ruling D107). For the same reason no branch here logs. The
 * few words it looks up go to this product's own API inside the cluster, which logs no addresses.
 *
 * Signed-in people only (ruling D105), and only from this site's own pages: the session cookie
 * rides on a same-site POST from any `*.ever.co` page, so the browser has to vouch for the origin,
 * the rule the server functions follow (`server-fn-guard.mjs`).
 */
const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" },
  });

function fromHere(request: Request): boolean {
  const site = request.headers.get("sec-fetch-site");
  if (site) return site === "same-origin";
  return request.headers.get("origin") === siteOrigin();
}

/** Room for the longest question however it is escaped, and for the JSON around it. */
const MAX_BYTES = SI_MAX_CHARS * 6 + 64;

/** The body as text, or `null` past the bound: read in pieces, so a flood is not held first. */
async function bounded(request: Request): Promise<string | null> {
  const reader = request.body?.getReader();
  if (!reader) return "";
  const decoder = new TextDecoder();
  let text = "";
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return text + decoder.decode();
    size += value.byteLength;
    if (size > MAX_BYTES) {
      await reader.cancel();
      return null;
    }
    text += decoder.decode(value, { stream: true });
  }
}

export async function POST({ request }: APIEvent) {
  if (!fromHere(request)) return json(403, { error: "Ever SI is only asked from this site." });
  if ((await currentAccount()) === null) return json(401, { error: "Sign in to use Ever SI." });

  let text: unknown;
  try {
    text = (JSON.parse((await bounded(request)) ?? "null") as { text?: unknown } | null)?.text;
  } catch {
    text = undefined;
  }
  if (typeof text !== "string" || text.trim() === "" || text.length > SI_MAX_CHARS) {
    return json(422, { error: `Send a question of 1 to ${SI_MAX_CHARS} characters.` });
  }

  // A question with a page of its own needs no lookup.
  const terms = topicOf(text) ? [] : termsOf(text);
  const outcomes = await Promise.all(terms.map((term) => lookUp(term, 6)));
  const results: SearchResults[] = [];
  for (const outcome of outcomes) if (outcome.state === "results") results.push(outcome.results);
  const down = outcomes.length > 0 && outcomes.every((outcome) => outcome.state === "unavailable");
  return json(200, answerOf(text, down ? null : results));
}
