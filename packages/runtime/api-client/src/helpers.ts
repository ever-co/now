// SPDX-License-Identifier: Apache-2.0
import type { EverNowClient } from "./client.ts";

/**
 * A fresh idempotency key for a write.
 *
 * Every bid, rank claim and checkout takes one in its body (`idempotency_key`, at most 128
 * characters). Keep it: if the call fails in a way that leaves you unsure whether it landed, send
 * the SAME key again and the API answers with the original outcome instead of charging twice. This
 * client never retries on your behalf (spec 020 FR-054), so the key is yours to hold.
 */
export function idempotencyKey(): string {
  return crypto.randomUUID();
}

/** One event from the replay, as `GET /v1/events` lists it. */
export type ReplayedEvent = {
  /** The event id — also the cursor. Ids are ULIDs, so their order is the delivery order. */
  readonly id: string;
  /** The event type, e.g. `bid.outbid`. */
  readonly type: string;
  /** When the event was committed, in Unix seconds — the same `timestamp` its delivery carries. */
  readonly timestamp?: number;
  /** The event's own fields, the same `data` a webhook delivery carries. */
  readonly data: unknown;
};

export type ReplayOptions = {
  /** Start after this event id. Absent starts at the oldest event the API still keeps. */
  readonly after?: string;
  /** Events per page. Kept the same on every page; the API caps it. */
  readonly limit?: number;
  readonly signal?: AbortSignal;
};

/**
 * Every event the caller's credential may read, oldest first, walking `GET /v1/events` a page at a
 * time from `after`.
 *
 * The recovery path after a receiver was down longer than the webhook retry ladder lasts. It
 * follows the API's own `next_after` cursor rather than building one from the last element, keeps
 * `limit` on every page (spec 020 FR-055), and stops at the first empty page. A cursor that does not
 * move is an error rather than a loop: a page that hands back the cursor it was given would
 * otherwise be read for ever.
 */
export async function* replayEvents(
  client: EverNowClient,
  options: ReplayOptions = {},
): AsyncGenerator<ReplayedEvent, void, undefined> {
  let after = options.after;
  for (;;) {
    const page = readPage(
      await client.request("GET /v1/events", {
        query: { after, limit: options.limit },
        ...(options.signal ? { signal: options.signal } : {}),
      }),
    );
    if (page.events.length === 0) return;
    yield* page.events;
    if (page.next === null) return;
    if (page.next === after) {
      throw new Error(`GET /v1/events returned the cursor it was given (${after}); stopping`);
    }
    after = page.next;
  }
}

function readPage(page: unknown): { events: ReplayedEvent[]; next: string | null } {
  const record = page as { readonly events?: unknown; readonly next_after?: unknown } | null;
  if (record === null || typeof record !== "object" || !Array.isArray(record.events)) {
    throw new TypeError("GET /v1/events did not answer with a replay page");
  }
  const events = record.events.map((item: unknown): ReplayedEvent => {
    const event = item as {
      readonly id?: unknown;
      readonly type?: unknown;
      readonly timestamp?: unknown;
      readonly data?: unknown;
    };
    if (typeof event?.id !== "string" || typeof event.type !== "string") {
      throw new TypeError("a replayed event has no id or type");
    }
    const replayed = { id: event.id, type: event.type, data: event.data };
    return typeof event.timestamp === "number"
      ? { ...replayed, timestamp: event.timestamp }
      : replayed;
  });
  return { events, next: typeof record.next_after === "string" ? record.next_after : null };
}
