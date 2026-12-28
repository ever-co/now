// SPDX-License-Identifier: Apache-2.0
/**
 * Turning the API's refusal back into the sentence it was written as.
 *
 * ## Why this exists
 *
 * `signedCall` surfaces refusals VERBATIM *because the API writes its errors for people* — the
 * handle namespace rules, the $5 minimum-sale floor (D55), the gate's "the slot has not ended
 * yet". That intent is right. The bytes, though, are wrapped.
 *
 * `problem::problem_json` is an axum layer over the WHOLE router, so every 4xx/5xx text body
 * arrives wrapped:
 *
 *     {"code":"invalid","detail":"invalid: the slot has not ended yet …","status":409,
 *      "title":"Conflict","type":"about:blank","x-ever-now-problem-types":false}
 *
 * A client that does `await response.text()` and renders the result shows the reader the
 * document above, in a red box, under the button they had just pressed.
 *
 * The sentence is never lost — the layer keeps `detail` exactly as it was and lifts the leading
 * token into `code` — so this module UNWRAPS rather than paraphrases. There is still exactly one
 * copy of that wording and it is the API's, which is the whole reason the verbatim rule exists.
 *
 * It lives in its own file so it can be unit-tested: `my.ts` reaches the session, the API base
 * and `~/dashboard/feedback`, and none of that is needed to decide what a refusal says.
 */

/**
 * What to say when the API refuses and says NOTHING.
 *
 * The fallback was `the API answered 502` — an HTTP status code, in a red box, on a page where
 * somebody has just pressed a button about their own money. It is a truthful sentence written for
 * the wrong reader: it tells an engineer everything and tells the person who pressed the button
 * neither what happened nor what to do next.
 *
 * The status stays in the sentence, because a support conversation goes faster with it and hiding
 * it would be a second failure. It just stops being the whole message. A 5xx is safe to retry —
 * this helper is only ever reached when the API refused WITHOUT a body, which means nothing it
 * would have told us to fix was said, so the honest advice is the same advice either way.
 */
export function silentFailure(status: number): string {
  if (status >= 500) {
    return `something went wrong on our side (error ${status}). Nothing was changed, so it is safe to try again`;
  }
  return `we could not do that (error ${status}). Reload the page and try again, and tell us if it keeps happening`;
}

/**
 * The refusal sentence, from whatever shape the API sent it in.
 *
 * Three shapes, three answers:
 *
 * - **a problem document with a `detail`** → the sentence, with the `code: ` prefix removed.
 *   That prefix is `EverNowError`'s `Display` (`invalid: `, `not found: `, `forbidden: ` —
 *   `crates/core/src/error.rs`), and `code` already carries the same token, so printing it too
 *   would say it twice. Printing it at all shows a reader an enum variant.
 * - **anything that is not a problem document** → returned untouched. A refusal that did not go
 *   through the layer must read exactly as it did before — which is also what stops this from
 *   mangling a plain sentence that happens to contain a brace.
 * - **nothing usable** — an empty body, or a document with no `detail` → `silentFailure`.
 *   Rendering `{"status":400,"title":"Bad Request"}` would be the original defect in miniature.
 */
export function refusalText(body: string, status: number): string {
  const raw = body.trim();
  if (!raw) return silentFailure(status);

  let document: unknown;
  try {
    document = JSON.parse(raw);
  } catch {
    // 🔑 FAILING to parse is how a SENTENCE is recognised. English does not parse as JSON, so
    // this branch is the verbatim rule, intact: a refusal that never went through the layer
    // reads exactly as it did before. It also covers a truncated body — showing it is no worse
    // than before, and throwing here would take down the handler reporting the refusal.
    return raw;
  }
  // Parsed, so it is machine output rather than prose. Only an object can carry a `detail`:
  // `null`, an array or a bare number is not a sentence, and rendering one puts the word "null"
  // in front of somebody who has just pressed a button about their own money.
  if (typeof document !== "object" || document === null || Array.isArray(document)) {
    return silentFailure(status);
  }

  const { code, detail } = document as { code?: unknown; detail?: unknown };
  if (typeof detail !== "string" || !detail.trim()) return silentFailure(status);

  const sentence = detail.trim();
  const prefix = typeof code === "string" && code ? `${code}: ` : "";
  return prefix && sentence.startsWith(prefix) ? sentence.slice(prefix.length) : sentence;
}
