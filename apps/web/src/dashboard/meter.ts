// SPDX-License-Identifier: Apache-2.0
/**
 * The live meter (Ever Pay spec 008 US3): what a running slot has earned, ticking.
 *
 * On the Ever Pay rail a running slot is an Ever Pay flow, and Ever Pay never streams ticks: it
 * hands out a **sync** — what is settled through an instant, the exact rate, and the instant the
 * engine will stop — and the page computes the rest locally. This module is
 * that arithmetic and nothing else, so it can be held to Ever Pay's own shared test vectors
 * (`meter.vectors.json`, a subset of Ever Pay's `contracts/vectors/ticker.json`):
 *
 *     t           = min(client_now + skew, stops_at)
 *     earned_nano = settled × 10⁹ + residue_nano + rate × max(0, t − settled_through)
 *     display     = floor(earned_nano / 10⁹) minor units, labelled "earned"
 *
 * **Exact.** Every quantity is a `BigInt` — nanominor and nanoseconds overflow a double within an
 * hour of a $120/h flow — and the division rounds DOWN: the meter never shows a cent the ledger
 * has not accrued. **Clamped** at `stops_at`, so a page whose sync is stale never ticks past money
 * the engine will not book. Nothing ticks unless the state is `accruing`.
 *
 * It names no sum of its own: no fee, no net, no percentage — the number is Ever Pay's.
 */

/** Ever Pay's sync — the meter's only input. */
export type Sync = {
  readonly flow: string;
  /** Decimal major units settled through `settled_through`, e.g. "29.06". */
  readonly settled: string;
  /** The sub-minor remainder at `settled_through`, in nanominor. */
  readonly residue_nano: string | number;
  /** Nanominor per `den` nanoseconds, reduced. */
  readonly rate: { readonly num: string; readonly den: string };
  readonly currency: string;
  /** `accruing` | `paused` | `closed`. */
  readonly state: string;
  /** RFC 3339 with nanoseconds. */
  readonly settled_through: string;
  readonly stops_at: string | null;
  readonly server_now: string;
};

const NANO = 1_000_000_000n;

/** An RFC 3339 instant (nanosecond precision kept) as nanoseconds since the epoch. */
export function instantNs(text: string): bigint {
  const match = /^(.*T\d{2}:\d{2}:\d{2})(?:\.(\d{1,9}))?(Z|[+-]\d{2}:\d{2})$/.exec(text.trim());
  if (!match) throw new Error(`not an RFC 3339 instant: ${text}`);
  const [, whole = "", fraction = "", zone = ""] = match;
  const ms = Date.parse(`${whole}${zone}`);
  if (Number.isNaN(ms)) throw new Error(`not an RFC 3339 instant: ${text}`);
  return BigInt(ms) * 1_000_000n + BigInt(fraction.padEnd(9, "0"));
}

/** A decimal money string ("29.06") as minor units, for a two-decimal currency. */
export function decimalMinor(text: string): bigint {
  const match = /^(-?)(\d+)(?:\.(\d{1,2}))?$/.exec(text.trim());
  if (!match) throw new Error(`not a money amount: ${text}`);
  const [, sign = "", whole = "0", cents = ""] = match;
  const minor = BigInt(whole) * 100n + BigInt(cents.padEnd(2, "0"));
  return sign === "-" ? -minor : minor;
}

/**
 * What has been earned at the client's `nowNs`, in nanominor, exactly as Ever Pay computes it. `skewNs` is
 * `server_now − (the client's clock when the sync arrived)`, applied once.
 */
export function earnedNano(sync: Sync, nowNs: bigint, skewNs = 0n): bigint {
  const base = decimalMinor(sync.settled) * NANO + BigInt(sync.residue_nano);
  if (sync.state !== "accruing") return base;
  let t = nowNs + skewNs;
  if (sync.stops_at) {
    const stops = instantNs(sync.stops_at);
    if (t > stops) t = stops;
  }
  const elapsed = t - instantNs(sync.settled_through);
  if (elapsed <= 0n) return base;
  return base + (BigInt(sync.rate.num) * elapsed) / BigInt(sync.rate.den);
}

/** The displayed amount: whole minor units, rounded down — never up. */
export function displayMinor(earned: bigint): bigint {
  return earned / NANO;
}

/** Minor units as "$1,234.56" — split as digits, never divided as a float. */
export function formatMinor(minor: bigint, currency = "USD"): string {
  const negative = minor < 0n;
  const digits = (negative ? -minor : minor).toString().padStart(3, "0");
  const whole = digits.slice(0, -2).replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  const symbol = CURRENCY_SYMBOLS[currency] ?? `${currency} `;
  return `${negative ? "-" : ""}${symbol}${whole}.${digits.slice(-2)}`;
}

/** The two-decimal currencies the meter knows a symbol for; any other is written by its code. */
const CURRENCY_SYMBOLS: Readonly<Record<string, string>> = { USD: "$", EUR: "€", GBP: "£" };

/** An exact fraction, as the meter route sends it: `{num, den}` as decimal strings. */
export type Scale = { readonly num: string; readonly den: string };

/**
 * `earned` scaled to one side of the sale, exactly and rounded down: the seller's share net of
 * the seller fee, or the buyer's spend with the buyer fee. No scale is the identity.
 */
export function scaled(earned: bigint, scale: Scale | null | undefined): bigint {
  if (!scale) return earned;
  const den = BigInt(scale.den);
  return den > 0n ? (earned * BigInt(scale.num)) / den : earned;
}

/** The clock skew to apply once, from a sync and the client's clock when it arrived. */
export function skewOf(sync: Sync, receivedAtNs: bigint): bigint {
  return instantNs(sync.server_now) - receivedAtNs;
}

/** The client's clock, in nanoseconds (millisecond resolution, which is all a page needs). */
export function clientNowNs(): bigint {
  return BigInt(Date.now()) * 1_000_000n;
}

/** Whether a slot's window contains `now` — the only time a meter is worth showing. */
export function slotIsRunning(slot: { start_at: string; end_at: string }, now: Date): boolean {
  const start = Date.parse(slot.start_at);
  const end = Date.parse(slot.end_at);
  const at = now.getTime();
  return Number.isFinite(start) && Number.isFinite(end) && start <= at && at < end;
}
