// SPDX-License-Identifier: Apache-2.0
/**
 * What a seller reads about where their money goes (spec 017 FR-016, FR-031, FR-032; D2, D77).
 *
 * # Why this is a module and not markup
 *
 * FR-016 requires the product to distinguish several payout states, and markup with one sentence
 * — "The payout rail is not built yet, so nothing can be withdrawn today by anyone, on any rung" —
 * can express exactly ONE, and a false one: the rail underneath IS built.
 * `crates/api/src/lib.rs` mounts `GET /v1/my/payouts` and `POST /v1/my/payouts/onboard`, and
 * `crates/checkout/src/payouts.rs` creates the Express account and mints the hosted link.
 *
 * The consequence is not cosmetic. With no receiving position on file,
 * `crates/plugins/payments-stripe/src/rail.rs` answers a settled sale's transfer with
 * `RailError::Permanent { "no receiving position on file for account …" }`. So every payout fails
 * permanently for a seller who has not onboarded, and a seller can only onboard through a door the
 * product offers.
 *
 * # The one rule this file obeys
 *
 * `settings.tsx` states it for its own page and it is the same rule here: **the sentences that
 * describe a rule belong to whoever owns the rule.** `disabled_reason` and `requirements_due` are
 * the RAIL's words about the rail's own decision — a paraphrase would drift the day the rail
 * changes its mind, and the seller would be told something no longer true about their money. So
 * those are printed verbatim and this module never invents them.
 *
 * What this module DOES own is the part Ever Now owns: which of the states the seller is in, what to
 * call the thing they press next, and the promise in D2 that Ever Now is not holding the money.
 */

/** The four standings the rail reports, exactly as `GET /v1/my/payouts` sends `state`. */
export type PayoutState = "none" | "onboarding" | "restricted" | "enabled";

/** `GET /v1/my/payouts`, verbatim. Field names are the API's, so drift shows up as a type error. */
export type PayoutStanding = {
  readonly state: PayoutState;
  readonly payouts_enabled: boolean;
  readonly details_submitted: boolean;
  /** The rail's own list of what it still needs. Printed as given; never rewritten. */
  readonly requirements_due: readonly string[];
  /** The rail's own sentence for why money cannot move. Printed as given; never rewritten. */
  readonly disabled_reason: string | null;
  readonly tier: number;
  readonly guard_hours: number;
  /** D2, in the API's words: the rail holds the balance, in an account the seller owns. */
  readonly held_by: string;
};

/**
 * Why `GET /v1/my/payouts` gave no standing: its 401, 409 and 503, told apart.
 *
 * - `signed-out` (401): no live session.
 * - `no-handle` (409): earnings follow the seller's handle, and this account has none yet.
 * - `no-rail` (503): this deployment has no payout rail configured.
 */
export type PayoutUnread = "signed-out" | "no-handle" | "no-rail";

/** What the seller presses next, if anything. */
export type PayoutAction = {
  readonly label: string;
  /**
   * Which of the three is happening. All three POST the same route — the distinction is for the
   * reader, who is starting, returning to, or repairing something, and should be told which.
   */
  readonly kind: "start" | "resume" | "fix";
};

/** Everything the desk renders, decided once, here. */
export type PayoutDesk = {
  readonly headline: string;
  readonly detail: string;
  readonly action: PayoutAction | null;
  /** Whether money can actually reach the seller today. */
  readonly canReceive: boolean;
  /** The rail's outstanding requirements, for the desk to list. Never reworded. */
  readonly outstanding: readonly string[];
  /** A page on this site where the next step is taken, when it is not on this one. */
  readonly link?: { readonly href: string; readonly label: string };
  /** The page for somebody who came here for another purpose, and the sentence that says which. */
  readonly also?: { readonly text: string; readonly href: string; readonly label: string };
};

/**
 * How long after a sale settles the money moves, said as a duration rather than a number.
 *
 * `guard_hours` comes back from the wallet's ruled ladder (D91 — tier 0 for everyone at launch).
 * A seller reading "24" has to work out what it is 24 of; a seller reading "a day after" does not.
 * Stated here rather than in the markup so the e2e and unit tests assert the same sentence the
 * page shows.
 */
export function guardClause(hours: number): string {
  if (!Number.isFinite(hours) || hours <= 0) {
    return "as soon as the sale settles";
  }
  if (hours < 24) {
    return `${hours} ${hours === 1 ? "hour" : "hours"} after the sale settles`;
  }
  const days = Math.round(hours / 24);
  return `${days === 1 ? "a day" : `${days} days`} after the sale settles`;
}

/**
 * The desk, for a deployment with no payout rail configured at all.
 *
 * `GET /v1/my/payouts` answers 503 `this deployment has no payout rail` when `state.checkout` is
 * absent — a self-hosted install without a rail, or a local stack. That is a real and legitimate
 * configuration, so it gets a real sentence rather than an error box: nothing is broken, the
 * feature simply is not configured here, and no amount of clicking will change that.
 */
const NO_RAIL: PayoutDesk = {
  headline: "This deployment has no payout rail",
  detail:
    "Sales are recorded and your earnings are counted, but there is no rail configured here to " +
    "move money to you. Whoever runs this install has to connect one before payouts can happen.",
  action: null,
  canReceive: false,
  outstanding: [],
};

/**
 * The desk, for a signed-in account that has no handle yet.
 *
 * The rail is there; this account just has nothing to be paid as yet, because earnings follow the
 * seller's handle. Telling it the deployment has no rail would send it looking for a problem that
 * does not exist, so it is told the one step that is its own.
 */
const NO_HANDLE: PayoutDesk = {
  headline: "Claim your handle first",
  detail:
    "Payouts follow the seller at their handle, and this account has none yet. Claim one, and " +
    "this page is where you then choose where your money goes.",
  action: null,
  canReceive: false,
  outstanding: [],
  link: { href: "/dashboard?view=claim", label: "Claim a handle" },
  also: {
    text: "Setting up payouts for a workspace? That is done on the workspace's own page.",
    href: "/dashboard/workspace",
    label: "Open your workspace",
  },
};

/** The desk, for a reader with no live session. The page shows its own way in. */
const SIGNED_OUT: PayoutDesk = {
  headline: "Sign in to set up payouts",
  detail: "Where your money goes belongs to your account.",
  action: null,
  canReceive: false,
  outstanding: [],
  link: { href: "/login", label: "Sign in" },
};

/**
 * What the desk says, for every standing the API can report, and for each reason it gave none.
 *
 * `null` is read as `no-rail`, the reason that leaves nothing to do from this page.
 */
export function payoutDesk(standing: PayoutStanding | PayoutUnread | null): PayoutDesk {
  if (standing === "no-handle") return NO_HANDLE;
  if (standing === "signed-out") return SIGNED_OUT;
  if (!standing || standing === "no-rail") return NO_RAIL;

  const outstanding = standing.requirements_due.filter((item) => item.trim().length > 0);

  // ENABLED, and the rail agrees money can move. The only state where nothing is asked of anyone.
  if (standing.state === "enabled" && standing.payouts_enabled) {
    return {
      headline: "Your payouts are set up",
      detail: `${standing.held_by}. Money from a sale reaches you ${guardClause(standing.guard_hours)}.`,
      action: null,
      canReceive: true,
      outstanding,
    };
  }

  // ENABLED by state but NOT by `payouts_enabled`. The two disagreeing is exactly the case worth
  // rendering carefully: the account exists and finished onboarding, and the rail has still
  // stopped payouts — for a review, a dispute, an expiring document. Saying "you are set up"
  // here would be a lie the seller only discovers when the money does not arrive.
  if (standing.state === "enabled") {
    return {
      headline: "Payouts are paused on your account",
      detail:
        standing.disabled_reason ??
        "The rail has stopped payouts on your account and did not say why. Your earnings are " +
          "still counted and nothing is lost, but money will not move until this clears.",
      action: { label: "Check your payout details", kind: "fix" },
      canReceive: false,
      outstanding,
    };
  }

  // RESTRICTED — the rail wants something before it will send money. This is the state where the
  // rail's OWN list is the whole value of the page, so it is surfaced rather than summarised.
  if (standing.state === "restricted") {
    return {
      headline: "The payment rail needs something from you",
      detail:
        standing.disabled_reason ??
        "Your earnings are counted and nothing is lost. The rail needs more information before " +
          "it will send money on, and it will tell you exactly what when you continue.",
      action: { label: "Continue setting up payouts", kind: "fix" },
      canReceive: false,
      outstanding,
    };
  }

  // ONBOARDING — started, not finished. `details_submitted` splits this in two, and the split
  // matters: somebody who submitted everything is WAITING, and telling them to "finish" would
  // send them back through a form they have already completed.
  if (standing.state === "onboarding") {
    if (standing.details_submitted) {
      return {
        headline: "Your details are with the payment rail",
        detail:
          "You have given the rail everything it asked for and it is checking. Nothing is needed " +
          "from you right now. Your earnings keep being counted while it does.",
        action: { label: "Check your payout details", kind: "resume" },
        canReceive: false,
        outstanding,
      };
    }
    return {
      headline: "Your payout setup is unfinished",
      detail:
        "You started setting up where your money goes and did not finish. Your earnings are " +
        "still counted and nothing is lost, but nothing can be sent to you until this is done.",
      action: { label: "Finish setting up payouts", kind: "resume" },
      canReceive: false,
      outstanding,
    };
  }

  // NONE — never started. The default for every seller today, and the reason this page exists.
  return {
    headline: "You have not set up payouts yet",
    detail:
      "Your sales are recorded and your earnings are counted, but there is nowhere to send them " +
      "yet. Setting this up takes you to the payment rail's own secure form; no bank detail is " +
      "typed into Ever Now, and Ever Now never holds your money.",
    action: { label: "Set up payouts", kind: "start" },
    canReceive: false,
    outstanding,
  };
}

/**
 * Whether a seller with settled earnings is in a state where that money CANNOT reach them.
 *
 * The overview's own summary uses this to decide whether to raise the payout step above the rest
 * of the checklist. Earning with nowhere to be paid is the one incomplete-setup state that costs
 * the seller real money rather than just visibility, so it does not queue politely behind
 * "write your card".
 */
export function earningWithNowhereToGo(
  standing: PayoutStanding | PayoutUnread | null,
  earnedMinor: number,
): boolean {
  return earnedMinor > 0 && !payoutDesk(standing).canReceive;
}
