// SPDX-License-Identifier: Apache-2.0
/**
 * Trial applications, as the dashboard words them (spec 040 FR-019, FR-020).
 *
 * The API decides every state and every deadline. This file says what one means to the person
 * reading it: the applicant, or the seller they applied to. `now` is a parameter, so a test holds
 * the clock.
 */
import { moneyMinor, utcStamp } from "../market/view";
import { type BoughtHours, hoursText as minutesText } from "../pools/hours";

/** Where an application stands, as the API spells it. */
export type TrialStatus =
  | "applied"
  | "approved"
  | "declined"
  | "paid"
  | "started"
  | "ended"
  | "cancelled"
  | "expired";

/** An application as its two readers get it. The applicant's account id is never in it (D86). */
export type TrialApplication = {
  readonly id: string;
  readonly seller: string;
  readonly status: TrialStatus;
  readonly work_email: string;
  readonly company_key: string;
  /** The address is at a free mail provider, so it names no company. */
  readonly free_mail: boolean;
  readonly company: string | null;
  readonly website: string | null;
  readonly repo_urls: readonly string[];
  readonly tools: readonly string[];
  readonly what_they_want_to_do: string;
  readonly requested_members: readonly string[] | null;
  readonly hours: number;
  /** For how many days from its start the hours can be used, once approved; `null` for one block. */
  readonly valid_days?: number | null;
  /** What was used of a paid trial's hours; the applicant is also told what can go back. */
  readonly pool?: TrialHours | null;
  /** RFC3339, UTC: the start the applicant was shown. */
  readonly proposed_start: string | null;
  /** RFC3339, UTC: the start since the approval. */
  readonly scheduled_start: string | null;
  readonly start_basis: "queue" | "operator_slot" | null;
  /** Frozen by the approval. */
  readonly fee: { readonly amount_minor: number; readonly currency: string } | null;
  readonly decide_by: string;
  readonly pay_by: string | null;
  readonly decline_reason: string | null;
  readonly created_at: string;
};

type TrialHours = Omit<BoughtHours, "money_back"> &
  Partial<Pick<BoughtHours, "money_back">> & { readonly slot_id: string };

/** What a seller's trial is, before anybody applies (`GET /v1/sellers/{seller}/trial`). */
export type TrialTerms = {
  readonly seller: string;
  readonly hours: number;
  /** For how many days from its start the hours can be used; `null` for one block. */
  readonly valid_days?: number | null;
  readonly fee: { readonly amount_minor: number; readonly currency: string };
  readonly decide_within_days: number;
  readonly pay_within_hours: number;
  readonly starts_at: string | null;
  readonly start_basis: "queue" | "operator_slot";
  readonly paused: boolean;
  /** What the seller asks a buyer to bring, from their card. */
  readonly intake: string | null;
};

/** The trial a listing offers, as the market and the overview state it. */
export type TrialOffer = {
  readonly offered: true;
  readonly hours: number;
  readonly fee_minor: number;
  readonly currency: string;
};

/** One application in words: a short state and the sentence under it. */
export type TrialWords = {
  readonly key: TrialStatus;
  readonly label: string;
  readonly detail: string;
};

/** "1 hour", "4 hours". */
export function hoursText(hours: number): string {
  return hours === 1 ? "1 hour" : `${hours} hours`;
}

/** What a trial is, in the words of the seller's page and of its Markdown twin. */
export function offerText(trial: TrialOffer): string {
  return `${hoursText(trial.hours)} for a ${moneyMinor(trial.fee_minor, trial.currency)} fee, if they approve it`;
}

/** "4 hours", and until when they can be used where they are no single block. */
export function lengthText(terms: Pick<TrialTerms, "hours" | "valid_days">): string {
  const hours = hoursText(terms.hours);
  if (!terms.valid_days) return hours;
  return `${hours}, to use within ${terms.valid_days} days of the start. Hours not used by then expire.`;
}

const DAY = 24 * 60 * 60 * 1000;

/** The last instant a trial's hours can be used, or `null` for one block or an unknown start. */
function lastInstant(application: TrialApplication): string | null {
  const starts = Date.parse(application.scheduled_start ?? "");
  if (!application.valid_days || Number.isNaN(starts)) return null;
  return new Date(starts + application.valid_days * DAY).toISOString();
}

/** What follows the start of a trial whose hours are used over time, or nothing for one block. */
function thenText(application: TrialApplication, whose: string): string {
  const { hours, valid_days } = application;
  if (!valid_days) return "";
  return ` ${whose} ${hoursText(hours)} can be used for ${valid_days} days from then.`;
}

/** Where a running trial stands: how much of it is left, or how long the one block lasts. */
function runningText(application: TrialApplication, now: string): string {
  const { hours, pool } = application;
  const last = lastInstant(application);
  const started = `It started ${utcStamp(application.scheduled_start ?? "")}`;
  if (last === null) return `${started} and lasts ${hoursText(hours)}.`;
  const until = `until ${utcStamp(last)}. Hours not used by then expire.`;
  if (!pool) return `${started}. ${now} ${hoursText(hours)} can be used ${until}`;
  const left = minutesText(pool.remaining_minutes);
  return `${left} of ${minutesText(pool.minutes_total)} left, to use ${until}`;
}

function past(instant: string | null, now: Date): boolean {
  return instant !== null && Date.parse(instant) <= now.getTime();
}

function hasHoursLeft({ pool }: TrialApplication, now: Date): boolean {
  if (!pool || past(pool.expires_at, now)) return false;
  return pool.status === "active" && pool.remaining_minutes > 0;
}

/**
 * Where the application stands now. A deadline that has passed is over at once, although the job
 * that writes `expired` runs a moment later. A trial whose hours were all used is `ended`; when its
 * seller corrects a day down, the hours that come back can be used again.
 */
export function standing(application: TrialApplication, now: Date): TrialStatus {
  const { status } = application;
  if (status === "applied" && past(application.decide_by, now)) return "expired";
  if (status === "approved" && past(application.pay_by, now)) return "expired";
  if (status === "ended" && hasHoursLeft(application, now)) return "started";
  return status;
}

/** Whether the applicant can pay for it now. */
export function canPay(application: TrialApplication, now: Date): boolean {
  return standing(application, now) === "approved";
}

/** Whether the seller can still answer it. */
export function canDecide(application: TrialApplication, now: Date): boolean {
  return standing(application, now) === "applied";
}

/** Whether the seller can still call it off: it is paid, has not started and none of it was used. */
export function canCancel(application: TrialApplication, now: Date): boolean {
  if (application.pool && application.pool.used_minutes > 0) return false;
  return application.status === "paid" && !past(application.scheduled_start, now);
}

function feeText(application: TrialApplication): string {
  const { fee } = application;
  return fee === null ? "fee" : `${moneyMinor(fee.amount_minor, fee.currency)} fee`;
}

/**
 * When it starts. In an operator window the start is held by the approval; behind a queue it is
 * worked out again when the fee is paid, and saying otherwise would promise an hour.
 */
export function startText(application: TrialApplication): string {
  const at = application.scheduled_start ?? application.proposed_start;
  if (at === null) return "It has no start yet.";
  const settled = application.status !== "applied" && application.status !== "approved";
  if (settled || application.start_basis === "operator_slot") return `It starts ${utcStamp(at)}.`;
  return `It would start ${utcStamp(at)}. The exact start is set when the fee is paid.`;
}

/** What the applicant had of a trial that is over. */
function hadText(application: TrialApplication): string {
  const { hours, pool, seller } = application;
  if (!pool) return `You had ${hoursText(hours)} with ${seller}.`;
  const used = minutesText(pool.used_minutes);
  return `You used ${used} of ${minutesText(pool.minutes_total)} with ${seller}.`;
}

/** What the applicant reads. */
export function applicantWords(application: TrialApplication, now: Date): TrialWords {
  const { seller } = application;
  const key = standing(application, now);
  switch (key) {
    case "applied":
      return {
        key,
        label: "Waiting for an answer",
        detail: `${seller} answers by ${utcStamp(application.decide_by)}. Nothing is charged unless they approve it and you pay.`,
      };
    case "approved":
      return {
        key,
        label: "Approved",
        detail: `Pay the ${feeText(application)} by ${utcStamp(application.pay_by ?? "")} to book it. ${startText(application)}${thenText(application, "Your")}`,
      };
    case "declined":
      return {
        key,
        label: "Declined",
        detail: application.decline_reason
          ? `${seller} wrote: "${application.decline_reason}" Nothing was charged.`
          : "Nothing was charged.",
      };
    case "paid":
      return {
        key,
        label: "Booked",
        detail: `${startText(application)}${thenText(application, "Your")} Your ${feeText(application)} is paid.`,
      };
    case "started":
      return {
        key,
        label: "Running",
        detail: runningText(application, "Your"),
      };
    case "ended":
      return {
        key,
        label: "Ended",
        detail: `${hadText(application)} A company gets one trial with each seller.`,
      };
    case "cancelled":
      return {
        key,
        label: "Cancelled",
        detail: `${seller} cancelled it before it started, so your ${feeText(application)} is refunded.`,
      };
    case "expired":
      return {
        key,
        label: "Expired",
        detail:
          application.pay_by === null
            ? `${seller} did not answer in time. Nothing was charged.`
            : "It was not paid in time. Nothing was charged.",
      };
  }
}

/** Who applied, in the seller's list: the company they named, or what their address says. */
export function applicantName(application: TrialApplication): string {
  return application.company ?? application.company_key;
}

/** What the seller reads. */
export function sellerWords(application: TrialApplication, now: Date): TrialWords {
  const key = standing(application, now);
  switch (key) {
    case "applied":
      return {
        key,
        label: "Waiting for you",
        detail: `Answer by ${utcStamp(application.decide_by)}. After that it expires and nothing is charged.`,
      };
    case "approved":
      return {
        key,
        label: "Approved, not paid yet",
        detail: `They have until ${utcStamp(application.pay_by ?? "")} to pay the ${feeText(application)}. ${startText(application)}${thenText(application, "Its")}`,
      };
    case "declined":
      return {
        key,
        label: "Declined",
        detail: application.decline_reason
          ? `You wrote: "${application.decline_reason}"`
          : "You gave no reason.",
      };
    case "paid":
      return {
        key,
        label: "Booked",
        detail: `${startText(application)}${thenText(application, "Its")} The ${feeText(application)} is paid, and all of it is yours.`,
      };
    case "started":
      return {
        key,
        label: "Running",
        detail: runningText(application, "Its"),
      };
    case "ended":
      return {
        key,
        label: "Ended",
        detail: application.valid_days
          ? `Its ${hoursText(application.hours)} were used or have expired.`
          : `It lasted ${hoursText(application.hours)}.`,
      };
    case "cancelled":
      return {
        key,
        label: "Cancelled",
        detail: `You cancelled it before it started. The ${feeText(application)} is refunded to them.`,
      };
    case "expired":
      return {
        key,
        label: "Expired",
        detail:
          application.pay_by === null
            ? "It was not answered in time. Nothing was charged."
            : "It was not paid in time. Nothing was charged.",
      };
  }
}

/** The names of the request form's fields, for the page that draws it and the action that reads it. */
export const TRIAL_FIELDS = {
  seller: "seller",
  company: "company",
  website: "website",
  repos: "repos",
  tools: "tools",
  wants: "wants",
  member: "member",
} as const;

/** The API's own limits (`crates/plugins/trials`), so a browser says them before a refusal does. */
export const TRIAL_LIMITS = {
  company: 120,
  wants: 2000,
  repos: 5,
  tools: 10,
  reason: 500,
} as const;

/** The body of `POST /v1/sellers/{seller}/trial-applications`. */
export type TrialAnswers = {
  readonly company?: string;
  readonly website?: string;
  readonly repo_urls: readonly string[];
  readonly tools: readonly string[];
  readonly what_they_want_to_do: string;
  readonly requested_members?: readonly string[];
};

/** `acme.io` is what people type; the API takes a whole address. */
function withScheme(address: string): string {
  return /^[a-z][a-z0-9+.-]*:/i.test(address) ? address : `https://${address}`;
}

function pieces(text: string, separator: RegExp): string[] {
  return text
    .split(separator)
    .map((piece) => piece.trim())
    .filter((piece) => piece !== "");
}

/** Reads the request form. The API judges the answers; this only takes the boxes apart. */
export function answersFrom(form: Pick<FormData, "get" | "getAll">): TrialAnswers {
  const text = (name: string) => String(form.get(name) ?? "").trim();
  const company = text(TRIAL_FIELDS.company);
  const website = text(TRIAL_FIELDS.website);
  const members = form.getAll(TRIAL_FIELDS.member).map(String);
  return {
    ...(company ? { company } : {}),
    ...(website ? { website: withScheme(website) } : {}),
    repo_urls: pieces(text(TRIAL_FIELDS.repos), /[\s,]+/).map(withScheme),
    tools: pieces(text(TRIAL_FIELDS.tools), /[\n,]+/),
    what_they_want_to_do: text(TRIAL_FIELDS.wants),
    ...(members.length > 0 ? { requested_members: members } : {}),
  };
}

/** The lengths a listing may offer, in hours (D124: up to four). */
export const TRIAL_HOURS = [1, 2, 3, 4] as const;

/** The listing form's trial fields. */
export const TRIAL_OFFER_FIELDS = {
  /** Sent by the form that draws the fields, so a form without them leaves the trial as it is. */
  editor: "trial_editor",
  offered: "trial_offered",
  hours: "trial_hours",
} as const;

/** The trial half of a listing's body, or nothing when the form did not draw it. */
export function trialOfferFrom(form: Pick<FormData, "get">): {
  readonly trial_offered?: boolean;
  readonly trial_hours?: number;
} {
  if (form.get(TRIAL_OFFER_FIELDS.editor) !== "1") return {};
  if (form.get(TRIAL_OFFER_FIELDS.offered) !== "on") return { trial_offered: false };
  const hours = Number.parseInt(String(form.get(TRIAL_OFFER_FIELDS.hours) ?? ""), 10);
  return { trial_offered: true, trial_hours: hours };
}

/** Where a visitor applies for a seller's trial. */
export function requestHref(seller: string): string {
  return `/dashboard/trial?seller=${encodeURIComponent(seller)}`;
}

/** Where an approved applicant pays. */
export function payHref(application: string): string {
  return `/pay/trial?application=${encodeURIComponent(application)}`;
}
