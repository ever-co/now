// SPDX-License-Identifier: Apache-2.0
/**
 * Turning the API's refusal back into the sentence it was written as — the desk's copy.
 *
 * # Why this is a second copy
 *
 * `apps/web/src/server/refusal-text.ts` is the same function, and the duplication is deliberate
 * rather than an oversight. `apps/admin` shares no code with `apps/web` today by design: its own
 * stylesheet ("hand-written, on the same tokens"), its own session cookie, its own entry-server,
 * and `@ever-now/ui` — the package that would hold shared pieces — does not exist yet.
 * Reaching across `apps/` for forty lines would be the first exception to that, and it would be a
 * structural decision taken by accident on a bug fix.
 *
 * So the repo's own idiom is used instead, the one `my.ts` states for the session contract:
 * restated here so a drift is a visible diff on both sides. If these two ever disagree, the diff
 * says so.
 *
 * # What it is for
 *
 * `problem::problem_json` is an axum layer over the WHOLE router, so every 4xx/5xx text body
 * arrives wrapped in RFC 9457. A desk that does `await response.text()` and renders the result
 * shows a staff refusal — "you do not hold that capability", "a rejection must carry a
 * reason" — to the operator as:
 *
 *     {"code":"forbidden","detail":"forbidden: you do not hold that capability","status":403,
 *      "title":"Forbidden","type":"about:blank","x-ever-now-problem-types":false}
 *
 * The sentence is never lost. The layer keeps `detail` exactly as it was and lifts the leading
 * token into `code`, so this UNWRAPS rather than paraphrases — the API's wording stays the only
 * copy of itself, which is the whole reason `staff.ts` passes refusals through verbatim.
 */

/**
 * What to say when the API refuses and says NOTHING.
 *
 * The status stays in the sentence, because a support conversation goes faster with it. It just
 * stops being the whole message.
 */
export function silentFailure(status: number): string {
  if (status >= 500) {
    return `Something went wrong on the API's side (error ${status}) — nothing was changed.`;
  }
  return `The API refused that (error ${status}) and said nothing about why.`;
}

/**
 * The refusal sentence, from whatever shape the API sent it in.
 *
 * Three shapes, three answers:
 *
 * - **a problem document with a `detail`** → the sentence, with the `code: ` prefix removed. That
 *   prefix is `EverNowError`'s `Display` (`invalid: `, `not found: `, `forbidden: ` —
 *   `crates/core/src/error.rs`), and `code` already carries the same token.
 * - **anything that is not a problem document** → returned untouched. A refusal that did not go
 *   through the layer must read exactly as it did before.
 * - **nothing usable** — an empty body, or a document with no `detail` → {@link silentFailure}.
 */
export function refusalText(body: string, status: number): string {
  const raw = body.trim();
  if (!raw) return silentFailure(status);

  let document: unknown;
  try {
    document = JSON.parse(raw);
  } catch {
    // 🔑 FAILING to parse is how a SENTENCE is recognised. English does not parse as JSON, so this
    // branch is the verbatim rule, intact — and it also covers a truncated body, where showing it
    // is no worse than before and throwing would take down the handler reporting the refusal.
    return raw;
  }
  // Parsed, so it is machine output rather than prose. Only an object can carry a `detail`:
  // `null`, an array or a bare number is not a sentence.
  if (typeof document !== "object" || document === null || Array.isArray(document)) {
    return silentFailure(status);
  }

  const { code, detail } = document as { code?: unknown; detail?: unknown };
  if (typeof detail !== "string" || !detail.trim()) return silentFailure(status);

  const sentence = detail.trim();
  const prefix = typeof code === "string" && code ? `${code}: ` : "";
  return prefix && sentence.startsWith(prefix) ? sentence.slice(prefix.length) : sentence;
}
