// SPDX-License-Identifier: Apache-2.0
/**
 * Types for `./profile-markdown.mjs`.
 *
 * The projection itself is plain JavaScript because `serve.mjs` — plain Node, no build step —
 * imports it at runtime and cannot import TypeScript. This file is what lets the TEST import the
 * very same module the server runs, rather than a re-implementation of it: a parity test that
 * checked a second copy of the projection would prove nothing about the bytes an agent fetches.
 */

import type { Profile } from "./src/profile/view";
import type { Market } from "./src/server/market";

/** A block duration for a reader: "1-hour block", "1-day block (8 working hours)". */
export function blockLabel(nanos: string | number): string;

/**
 * The whole lead-time clause: "starts immediately", "starts within 15 minutes of the sale".
 *
 * Transcribed from `src/profile/view.ts` and held against it by the parity test. The sentence used
 * to be built by appending " of the sale" to the phrase unconditionally, which made the zero case —
 * the default — read "starts immediately of the sale".
 */
export function leadClause(nanos: string | number): string;

/** An interval of waiting: "within 15 minutes", "within 1 day", "immediately". */
export function leadPhrase(nanos: string | number): string;

/** Delivered time: "45m" under the hour, "14h" over it, an em dash for none. */
export function timeSold(seconds: number): string;

/** The markdown twin of `now.ever.co/{handle}` — both halves independently optional. */
export function profileMarkdown(input: {
  readonly handle: string;
  readonly market: Market | null;
  readonly profile: Profile | null;
}): string;
