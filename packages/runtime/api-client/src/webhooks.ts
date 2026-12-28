// SPDX-License-Identifier: Apache-2.0
/**
 * Verifying an Ever Now webhook delivery: Standard Webhooks, checked with the Web Crypto API.
 *
 * The API signs `{webhook-id}.{webhook-timestamp}.{raw body}` with HMAC-SHA256, keyed by the bytes
 * after the secret's `whsec_` prefix, and sends `webhook-signature: v1,<base64>`
 * (`crates/plugins/webhooks/src/sign.rs`). This is the receiving half, with no dependency: every
 * runtime that has `fetch` also has `crypto.subtle`.
 *
 * Both halves are tested against one file, `contracts/developer/sdk-conformance.json`, whose first
 * vector is the standard's own worked example — so the signer and this verifier are held to the
 * same bytes rather than each to its own reading of the specification.
 */

/** How far a delivery's timestamp may be from this clock, each way, before it counts as a replay. */
export const WEBHOOK_TOLERANCE_SECONDS = 300;

/** Why a delivery was refused. */
export type WebhookFailure =
  | "missing_header"
  | "bad_secret"
  | "stale_timestamp"
  | "bad_signature"
  | "bad_payload";

/** A delivery that did not verify. `reason` is the member to branch on. */
export class WebhookVerificationError extends Error {
  readonly reason: WebhookFailure;

  constructor(reason: WebhookFailure, message: string) {
    super(message);
    this.name = "WebhookVerificationError";
    this.reason = reason;
  }
}

/** A verified delivery. */
export type WebhookEvent = {
  /**
   * The delivery's id — the `webhook-id` header, which the signature binds. One per endpoint per
   * event, kept across retries; {@link WebhookEvent.eventId} is the better key to dedupe on.
   */
  readonly id: string;
  /**
   * The EVENT's id — the body's `id`: the same on every retry, on every endpoint that receives it
   * and on the `GET /v1/events` item that replays it. Dedupe on this and a fact is acted on once
   * however it arrives. Absent only on a body sent before events carried one.
   */
  readonly eventId?: string;
  /** The event type, e.g. `bid.outbid`. */
  readonly type: string;
  /** Whole seconds, from the signed header. */
  readonly timestamp: number;
  /** The event's own fields. */
  readonly data: unknown;
};

/** A `Headers`, or a plain object such as Node's `IncomingHttpHeaders`. */
export type HeaderSource =
  | Headers
  | Readonly<Record<string, string | readonly string[] | undefined>>;

export type VerifyWebhookInput = {
  /** The endpoint's signing secret, `whsec_…`, as shown once when the endpoint was registered. */
  readonly secret: string;
  /** The request's headers; `webhook-id`, `webhook-timestamp` and `webhook-signature` are read. */
  readonly headers: HeaderSource;
  /** The body EXACTLY as received. A body parsed and re-serialised is a different string. */
  readonly payload: string;
  /** The current time in whole seconds. Defaults to this machine's clock. */
  readonly now?: number;
  /** Defaults to {@link WEBHOOK_TOLERANCE_SECONDS}. */
  readonly toleranceSeconds?: number;
};

/**
 * The delivery, verified — or a `WebhookVerificationError` saying why not.
 *
 * Order matters and is deliberate: headers, then the clock, then the signature, and only then the
 * JSON. Nothing from the body is trusted, or even parsed, before the signature has matched.
 */
export async function verifyWebhook(input: VerifyWebhookInput): Promise<WebhookEvent> {
  const id = header(input.headers, "webhook-id");
  const stamp = header(input.headers, "webhook-timestamp");
  const signatures = header(input.headers, "webhook-signature");
  if (!id || !stamp || !signatures) {
    throw new WebhookVerificationError(
      "missing_header",
      "an Ever Now delivery carries webhook-id, webhook-timestamp and webhook-signature",
    );
  }
  if (!/^\d+$/.test(stamp)) {
    throw new WebhookVerificationError("stale_timestamp", "webhook-timestamp is not whole seconds");
  }
  const timestamp = Number(stamp);
  const now = input.now ?? Math.floor(Date.now() / 1000);
  const tolerance = input.toleranceSeconds ?? WEBHOOK_TOLERANCE_SECONDS;
  if (Math.abs(now - timestamp) > tolerance) {
    throw new WebhookVerificationError(
      "stale_timestamp",
      `the delivery is ${Math.abs(now - timestamp)} s from this clock; at most ${tolerance} s is accepted`,
    );
  }

  // The header value exactly as received goes into the signed content — the same digits the
  // sender formatted, not a number re-formatted here.
  const expected = await hmacBase64(secretBytes(input.secret), `${id}.${stamp}.${input.payload}`);
  const offered = signatures
    .split(" ")
    .filter((entry) => entry.startsWith("v1,"))
    .map((entry) => entry.slice("v1,".length));
  if (!offered.some((candidate) => constantTimeEqual(candidate, expected))) {
    throw new WebhookVerificationError(
      "bad_signature",
      "no v1 signature matches this secret and body",
    );
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(input.payload);
  } catch {
    throw new WebhookVerificationError("bad_payload", "the signed body is not JSON");
  }
  const body = parsed as {
    readonly id?: unknown;
    readonly type?: unknown;
    readonly data?: unknown;
  } | null;
  if (body === null || typeof body !== "object" || typeof body.type !== "string") {
    throw new WebhookVerificationError("bad_payload", "the signed body has no event type");
  }
  const event = { id, type: body.type, timestamp, data: body.data };
  return typeof body.id === "string" ? { ...event, eventId: body.id } : event;
}

function header(source: HeaderSource, name: string): string | undefined {
  if (typeof (source as Headers).get === "function") {
    return (source as Headers).get(name) ?? undefined;
  }
  const record = source as Readonly<Record<string, string | readonly string[] | undefined>>;
  const key = Object.keys(record).find((candidate) => candidate.toLowerCase() === name);
  const value = key === undefined ? undefined : record[key];
  if (value === undefined) return undefined;
  return typeof value === "string" ? value : value.join(" ");
}

function secretBytes(secret: string): Uint8Array<ArrayBuffer> {
  // The prefix is stripped, not hashed: a verifier keyed by the prefixed STRING disagrees with
  // every other Standard Webhooks library, silently.
  if (!secret.startsWith("whsec_")) {
    throw new WebhookVerificationError(
      "bad_secret",
      "an Ever Now webhook secret starts with whsec_",
    );
  }
  let binary: string;
  try {
    binary = atob(secret.slice("whsec_".length));
  } catch {
    throw new WebhookVerificationError(
      "bad_secret",
      "the part of the secret after whsec_ is not base64",
    );
  }
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index++) bytes[index] = binary.charCodeAt(index);
  return bytes;
}

async function hmacBase64(key: Uint8Array<ArrayBuffer>, content: string): Promise<string> {
  const cryptoKey = await crypto.subtle.importKey(
    "raw",
    key,
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"],
  );
  const mac = new Uint8Array(
    await crypto.subtle.sign("HMAC", cryptoKey, new TextEncoder().encode(content)),
  );
  let binary = "";
  for (const byte of mac) binary += String.fromCharCode(byte);
  return btoa(binary);
}

/** Compares two strings in time that depends on their length, not on where they first differ. */
function constantTimeEqual(left: string, right: string): boolean {
  const length = Math.max(left.length, right.length);
  let difference = left.length ^ right.length;
  for (let index = 0; index < length; index++) {
    difference |= (left.charCodeAt(index) || 0) ^ (right.charCodeAt(index) || 0);
  }
  return difference === 0;
}
