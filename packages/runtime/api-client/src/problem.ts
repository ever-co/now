// SPDX-License-Identifier: Apache-2.0
/**
 * A refusal from the Ever Now API: the RFC 9457 `application/problem+json` body every 4xx and 5xx
 * carries (`crates/api/src/problem.rs`).
 *
 * **Branch on `code`, never on `detail`.** `code` is present when the refusal has a stable machine
 * token — `payment_required`, `console_only`, `cap_exceeded` — and absent when it has none; `detail`
 * is the sentence written for a person, and the API may reword it.
 */
export class EverNowProblem extends Error {
  /** The HTTP status. */
  readonly status: number;
  /** The problem type. `about:blank` today: the API does not mint problem type URIs yet. */
  readonly type: string;
  /** The status's standard title. */
  readonly title: string;
  /** The API's own sentence, when it gave one. */
  readonly detail: string | undefined;
  /** The stable machine token, when the refusal has one. */
  readonly code: string | undefined;
  /** The body as received: the decoded object, or the raw text when it was not JSON. */
  readonly body: unknown;

  constructor(
    status: number,
    fields: {
      readonly type?: string | undefined;
      readonly title?: string | undefined;
      readonly detail?: string | undefined;
      readonly code?: string | undefined;
      readonly body?: unknown;
    } = {},
  ) {
    super(fields.detail ?? fields.title ?? `HTTP ${status}`);
    this.name = "EverNowProblem";
    this.status = status;
    this.type = fields.type ?? "about:blank";
    this.title = fields.title ?? `HTTP ${status}`;
    this.detail = fields.detail;
    this.code = fields.code;
    this.body = fields.body;
  }
}

/** Whether `error` is a refusal from the API, as opposed to a network or programming failure. */
export function isProblem(error: unknown): error is EverNowProblem {
  return error instanceof EverNowProblem;
}

/**
 * The problem a non-2xx response describes.
 *
 * A body that is not a problem object — a proxy's HTML page, an empty 502 — still becomes a
 * `EverNowProblem` with the status, and the text kept in `detail` and `body`, so a caller has one
 * type to catch rather than a problem, a `SyntaxError` and a string.
 */
export async function problemFrom(response: Response): Promise<EverNowProblem> {
  const text = await response.text().catch(() => "");
  if (/json/.test(response.headers.get("content-type") ?? "") && text !== "") {
    try {
      const body: unknown = JSON.parse(text);
      if (body !== null && typeof body === "object") {
        const record = body as Record<string, unknown>;
        const field = (key: string) =>
          typeof record[key] === "string" ? (record[key] as string) : undefined;
        return new EverNowProblem(response.status, {
          type: field("type"),
          title: field("title"),
          detail: field("detail"),
          code: field("code"),
          body,
        });
      }
    } catch {
      // Not JSON after all: fall through and keep the text.
    }
  }
  return new EverNowProblem(response.status, {
    title: response.statusText || undefined,
    detail: text || undefined,
    body: text,
  });
}
