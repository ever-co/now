// SPDX-License-Identifier: Apache-2.0
/**
 * A purchase whose hours are used over weeks (spec 039): what its buyer reads of it, in words.
 *
 * The API counts minutes and decides what may go back; this turns its answer into sentences and never
 * works one out for itself. Who used how much of what they bought is private to the two of them, so
 * nothing here is on a public page.
 */

import { moneyMinor, slotRange, utcStamp } from "../market/view";

/** Whether the buyer can have the unused hours back, in the API's words. */
export type MoneyBack =
  | { readonly state: "available"; readonly until: string }
  | { readonly state: "asked"; readonly asked_at: string; readonly decided_by: string }
  /** `kept_until`: a day whose count is not final keeps its minutes until then. */
  | { readonly state: "returned"; readonly kept_until: string | null }
  | { readonly state: "unavailable"; readonly code: string; readonly why: string };

/** The hours of one purchase, as the buyer's list carries them. */
export type BoughtHours = {
  /** These hours are a trial: its fee stays paid, and hours nobody used expire. */
  readonly trial?: boolean;
  /** `void`: the payment was declined, so there was no sale. */
  readonly status: "active" | "frozen" | "refunded" | "expired" | "closed" | "void";
  readonly minutes_total: number;
  readonly used_minutes: number;
  readonly refunded_minutes: number;
  readonly remaining_minutes: number;
  readonly currency: string;
  readonly price_minor: number;
  readonly buyer_fee_minor: number;
  /** RFC3339, UTC. */
  readonly starts_at: string;
  /** RFC3339, UTC: the last instant an hour can be used. */
  readonly expires_at: string;
  readonly closed_at: string | null;
  /** What went back so far, its share of the buyer fee included. */
  readonly refunded_minor: number;
  readonly money_back: MoneyBack;
};

/** What was done on one day, once the day's count is final. */
export type UsageDay = {
  /** `YYYY-MM-DD`, in `billing_tz`. */
  readonly billing_day: string;
  readonly billing_tz: string;
  readonly minutes: number;
  /** The seller's own words, printed as text. */
  readonly work_summary: string | null;
};

/** `GET /v1/my/purchases/{slot_id}/usage`. */
export type PurchaseUsage = BoughtHours & {
  readonly slot_id: string;
  readonly seller: string;
  readonly days: readonly UsageDay[];
  readonly can_report: boolean;
};

/** The page of one purchase's hours. */
export function hoursHref(slot: string): string {
  return `/dashboard/hours?purchase=${encodeURIComponent(slot)}`;
}

/** "10 h", "2 h 6 min", "30 min": minutes as a person counts hours. */
export function hoursText(minutes: number): string {
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  if (hours === 0) return rest === 0 ? "0 h" : `${rest} min`;
  return rest === 0 ? `${hours} h` : `${hours} h ${rest} min`;
}

/** A booking in a list, with the hours of one that is used over weeks. */
type Booking = {
  readonly start_at: string;
  readonly end_at: string;
  readonly pool?: Pick<BoughtHours, "minutes_total" | "expires_at"> | null;
};

/** When a booking is: a block from its start to its end, or until when its hours can be used. */
export function whenText(booking: Booking): string {
  if (booking.pool) return `to use until ${utcStamp(booking.pool.expires_at)}`;
  return slotRange({ start: booking.start_at, end: booking.end_at });
}

/** The same for a line that does not say how long the booking is. */
export function bookedText(booking: Booking): string {
  if (!booking.pool) return whenText(booking);
  return `${hoursText(booking.pool.minutes_total)}, ${whenText(booking)}`;
}

/** One line of the ledger: a label and what it says. */
export type Fact = { readonly label: string; readonly value: string };

/** Bought, used, returned, left, and the last day, in that order; what did not happen is left out. */
export function hoursFacts(held: BoughtHours): readonly Fact[] {
  const facts: Fact[] = [
    { label: held.trial ? "Trial" : "Bought", value: hoursText(held.minutes_total) },
    { label: "Used", value: hoursText(held.used_minutes) },
  ];
  if (held.refunded_minutes > 0) {
    const money = moneyMinor(held.refunded_minor, held.currency);
    facts.push({ label: "Returned", value: `${hoursText(held.refunded_minutes)}, ${money}` });
  }
  const isOver = ["expired", "refunded", "void"].includes(held.status);
  if (!isOver || held.remaining_minutes > 0) {
    const left = hoursText(held.remaining_minutes);
    const label = held.status === "expired" ? "Not used" : "Left";
    facts.push({ label, value: left });
  }
  const isOpen = held.status === "active" || held.status === "frozen";
  if (isOpen) facts.push({ label: "Use by", value: utcStamp(held.expires_at) });
  return facts;
}

function hasBegun(held: BoughtHours, now: Date): boolean {
  return held.used_minutes > 0 || now.getTime() >= Date.parse(held.starts_at);
}

/** How a list names the state of these hours, and the sentence under it. */
export type HoursState = {
  readonly key: "booked" | "running" | "refused" | "stands" | "refunded" | "void";
  readonly label: string;
  readonly detail: string;
};

/** The hours of a trial (spec 040): nothing of them is paid out or returned as they are used. */
function trialState(held: BoughtHours, now: Date): HoursState {
  const total = hoursText(held.minutes_total);
  const left = hoursText(held.remaining_minutes);
  const lastDay = utcStamp(held.expires_at);
  switch (held.status) {
    case "refunded":
      return {
        key: "refunded",
        label: "Cancelled",
        detail: "The seller cancelled this trial before it started, and your fee was refunded.",
      };
    case "void":
      return {
        key: "void",
        label: "Not paid",
        detail:
          "Your payment for this trial was declined, so it was not booked. Nothing was charged.",
      };
    case "expired":
      return {
        key: "stands",
        label: "Ended",
        detail: `This trial could be used until ${lastDay}. ${left} of ${total} were not used and have expired.`,
      };
    case "closed":
      return { key: "stands", label: "Used up", detail: `All ${total} of this trial were used.` };
    default:
      return hasBegun(held, now)
        ? {
            key: "running",
            label: "In use",
            detail: `${left} of ${total} of this trial left, to use by ${lastDay}. Hours not used by then expire.`,
          }
        : {
            key: "booked",
            label: "Booked",
            detail: `Your trial is paid for: ${total}. They start ${utcStamp(held.starts_at)} and can be used until ${lastDay}.`,
          };
  }
}

/** What these hours are to the person who bought them. */
export function boughtState(held: BoughtHours, now: Date): HoursState {
  if (held.trial) return trialState(held, now);
  const total = hoursText(held.minutes_total);
  const left = hoursText(held.remaining_minutes);
  const lastDay = utcStamp(held.expires_at);
  switch (held.status) {
    case "frozen":
      return {
        key: "refused",
        label: "Refused",
        detail:
          "You told us the time was not given. No more hours are counted and the seller is paid nothing more while this is open, and we will be in touch about it.",
      };
    case "refunded":
      return {
        key: "refunded",
        label: "Returned",
        detail: `${hoursText(held.refunded_minutes)} of ${total} went back to you: ${moneyMinor(held.refunded_minor, held.currency)}, the fee's share included.`,
      };
    case "void":
      return {
        key: "void",
        label: "Not paid",
        detail:
          "Your payment for these hours was declined, so there was no sale. Nothing was charged.",
      };
    case "expired":
      return {
        key: "stands",
        label: "Expired",
        detail: `These hours could be used until ${lastDay}. What was not used, ${left} of ${total}, was paid to the seller.`,
      };
    case "closed":
      return { key: "stands", label: "Used up", detail: `All ${total} have been used.` };
    default:
      return hasBegun(held, now)
        ? {
            key: "running",
            label: "In use",
            detail: `${left} of ${total} left, to use by ${lastDay}. What is not used by then is paid to the seller.`,
          }
        : {
            key: "booked",
            label: "Booked",
            detail: `${total} are yours and paid for. They start ${utcStamp(held.starts_at)} and can be used until ${lastDay}.`,
          };
  }
}

/**
 * Whether these hours can still be called off for the whole payment: none used, none begun. A trial
 * is the seller's to call off, never its buyer's.
 */
export function canCallOff(held: BoughtHours, now: Date): boolean {
  if (held.trial) return false;
  const isUntouched = held.used_minutes === 0 && held.refunded_minutes === 0;
  return held.status === "active" && isUntouched && !hasBegun(held, now);
}

/** What the page says about the money-back, or `null` when there is nothing to add. */
export function moneyBackLine(held: BoughtHours): string | null {
  if (held.trial) {
    return held.status === "refunded" || held.status === "void"
      ? null
      : "The fee of a trial is not refundable, unless the seller cancels it before it starts.";
  }
  const answer = held.money_back;
  const left = hoursText(held.remaining_minutes);
  switch (answer.state) {
    case "available":
      return `You can have the hours you have not used back until ${utcStamp(answer.until)}: ${left} now, with their share of the fee. Hours already worked are not refunded.`;
    case "asked":
      return `You asked for your unused hours back on ${utcStamp(answer.asked_at)}. We are waiting for the seller's last report, and decide by ${utcStamp(answer.decided_by)} at the latest.`;
    case "returned":
      return answer.kept_until && held.remaining_minutes > 0
        ? `${left} of a day that is still being counted are kept until ${utcStamp(answer.kept_until)}. What that day does not use goes back to you too.`
        : null;
    default:
      return answer.code === "not_covered" ? `Nothing can go back: ${answer.why}.` : null;
  }
}
