// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only dashboard data: the signed-in surface's one overview fetch and its mutations.
 *
 * Talks to the Rust API rather than to Postgres, like every module beside it — the API owns the
 * queries and the session check. This module is a typed fetch that carries a credential; nothing
 * more.
 *
 * ## The session contract (pinned; mirrors the login flow's `~/server/session.ts`)
 *
 * The browser holds the raw session token in the HttpOnly cookie `ever_now_session`, set on the WEB
 * origin by the login flow. Server-side calls to the API forward it as the `x-ever-now-session`
 * header — the API's second credential shape (`crates/api/src/auth.rs::presented_token`). This
 * module deliberately does NOT import `~/server/session`: that file is being built in a parallel
 * change and a mid-flight import is a collision; the two lines above are the shared contract,
 * restated here so a drift is a visible diff on both sides.
 *
 * The token never leaves the server: nothing below returns it, renders it, logs it, or embeds it
 * in an error message.
 *
 * Wire shapes are snake_case because that is the contract of `/v1/my/*` (same stance as
 * `market.ts`): the types below are the contract transcribed, not invented, and where the
 * contract has a gap the gap is noted at the use site rather than papered over.
 */

import { getCookie } from "@solidjs/start/http";
import { weightNotice } from "~/dashboard/feedback";
import type { MemberBody } from "~/dashboard/members";
import type { EverOpsLink, OperatedBody } from "~/dashboard/operated";
import type { PanelCursors, PanelPage } from "~/dashboard/panels";
import type { BoughtHours } from "~/pools/hours";
import type { OwnedTeamMember } from "~/profile/members";
import type { OperatedBy, TrackRecordEntry } from "~/profile/operated";
import type { TrialOffer } from "~/trials/application";

import type { AnyMarket } from "./market";
// `silentFailure` is not imported here: every site that needs it goes through `refusalText`,
// which owns that fallback. The function is exported from `./refusal-text`, where it is
// unit-tested beside the unwrapping.
import { refusalText } from "./refusal-text";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/**
 * The raw session token from the request's cookie, or `undefined` when there is none.
 *
 * `getCookie` is SolidStart v2's h3 wrapper: called without an event it resolves the CURRENT
 * request event internally, so this works identically during SSR queries and server-function
 * (action) POSTs — the two places this module runs.
 */
function sessionToken(): string | undefined {
  return getCookie("ever_now_session") || undefined;
}

/** The account behind the session, exactly as `/v1/my/overview` sends it. */
export type Account = {
  readonly id: string;
  readonly email: string;
  /** `null` until the account claims a seller handle (D12). */
  readonly handle: string | null;
};

/**
 * The seller's own market state — the same `market_state` JSON the public page renders, plus the
 * `escrow` flag the public `Market` type does not carry (the dashboard is the surface that edits
 * it). Known gaps, noted rather than papered over: the auction-mode view has no `block_nanos`,
 * and no mode echoes `lead_minutes` back — the edit form states both defaults at the use site.
 */
export type ListingView = AnyMarket & {
  readonly escrow: boolean;
  /** The trial they offer (spec 040); absent when they offer none. */
  readonly trial?: TrialOffer;
};

/**
 * The buyer's contact details, as their SELLER may see them — and only after settlement (D86).
 *
 * The account id is deliberately not a field here. D86 consequence 1 rules that showing an
 * internal identifier to a user is a leak "whatever else is displayed beside it", so the API
 * projects sales into a shape that HAS no buyer id (`sale_json` in `crates/api/src/my.rs`) and
 * this type mirrors that absence rather than accepting-and-ignoring it.
 */
export type BuyerContact = {
  readonly email: string;
  /**
   * `null` for the common case: the schema leaves `handle` NULL until an account first lists,
   * because a buyer needs no handle. D86 consequence 6 requires this to render as a real state
   * — never an empty link, and above all never a fallback to the ULID.
   */
  readonly handle: string | null;
};

/**
 * 🔒 What an agent seller's operator configured for the buyer of a settled slot.
 *
 * Every field is optional in the sense that matters — an operator may write only notes, or only
 * an endpoint — so `configured` is sent rather than derived from three nulls. A surface that
 * had to test three absences is a surface that will one day render an empty block instead of
 * the sentence a buyer with nothing to go on deserves.
 */
export type SellerAccess = {
  /** Where the buyer reaches the seller. An http(s) URL. */
  readonly endpoint: string | null;
  /** The documentation for that endpoint. An http(s) URL. */
  readonly docs_url: string | null;
  /** Free-text instructions, one paragraph. */
  readonly notes: string | null;
  /** Whether the operator set ANY of the three. `false` is a real, renderable state. */
  readonly configured: boolean;
};

/**
 * The same record as a BUYER receives it, with the seller's declared kind attached.
 *
 * The kind is on the purchase row and not on the owner's own card because only the buyer needs
 * it, and only to tell a MEANINGFUL absence from an irrelevant one: an agent that published no
 * endpoint has sold something its buyer cannot use, while a human who published none has a relay
 * and a face, which is the whole handover. Without it the row would either nag on every human
 * purchase or stay silent on the agent purchase that needed it.
 *
 * A separate type rather than an optional field on {@link SellerAccess}, so the owner's editor
 * cannot read a species the payload it gets does not carry.
 */
export type PurchaseSellerAccess = SellerAccess & {
  readonly seller_kind: string;
};

/**
 * One slot as the dashboard lists it — either side's view (`SlotSummary` in
 * `crates/plugins/auction/src/store.rs`, snake_case on the wire).
 *
 * # There is no `buyer` field, and that is the point
 *
 * There is not: the API sends it to nobody (D86 consequence 1), so the sales table renders no
 * `data-buyer` attribute; what a seller gets instead is `buyer_contact`,
 * and only once `settled` is true. Typing a field the wire does not carry would put the leak
 * back the first time somebody reached for the "obvious" identifier.
 */
export type SlotSummary = {
  readonly id: string;
  readonly seller: string;
  /** Minor units. Money crosses the wire as an integer, never a float. */
  readonly amount_minor: number;
  /** What was actually captured (bid + buyer fee), when the money moved. */
  readonly charged_minor: number | null;
  readonly currency: string;
  /** RFC3339, UTC. */
  readonly start_at: string;
  /** RFC3339, UTC. */
  readonly end_at: string;
  readonly status: string;
  /** The escrow gate: "none" | "pending" | "released" | "disputed" | "refunded" | "void" (never paid for). */
  readonly release_state: string;
  /** RFC3339 — when silence releases a pending escrow (D40.1). */
  readonly release_at: string | null;
  /**
   * RFC3339 — when the buyer's right to REFUSE this sale closes (D79), computed by the API.
   *
   * On every sale, not only the escrowed ones: escrow decides whether the seller is paid before
   * or after the buyer answers, never whether the buyer may answer at all (D92). So this is
   * present where `release_at` is `null`, which is the ordinary purchase.
   *
   * 🛑 It is NOT `release_at` under another name even where both exist. `release_at` is when
   * silence PAYS; this is when the right to refuse ENDS. They are the same instant on the escrow
   * lane and that coincidence is exactly how a page ends up reading the wrong one.
   *
   * The window's length is a ruling — 2 hours under an 8-hour block, 24 at or above — so the page
   * never computes it. `null` only when the row's own timestamps did not parse server-side, and
   * it renders as no refusal control rather than one the API would answer 409 to.
   */
  readonly refusal_closes_at?: string | null;
  /**
   * The server-authored release question (D40) — "Did {handle} give you the time you bought?",
   * never "were you satisfied?". `/v1/my/overview` carries it on the buyer's own purchases; it is
   * typed optional because the seller's sale rows do not (the question is addressed to the buyer)
   * and because a row cached from before the field existed has none.
   */
  readonly release_question?: string;
  /**
   * D25's settlement window has passed and the contact exchange has happened.
   *
   * One stored fact (`p_auction.slot.contact_exchanged_at`), read by every surface that gates on
   * settlement: the address disclosure and the relay both. Two definitions would eventually
   * disagree, and the direction they would disagree in is a channel to a stranger about a
   * payment that never happened.
   *
   * 🛑 Not to be confused with the REFUSAL window (D79), which is on the other side of the slot
   * and carries nearly the same numbers. D86 records that as a naming constraint: never "the
   * window".
   */
  readonly settled: boolean;
  /** RFC3339 — when the exchange happened. `null` before it. */
  readonly settled_at: string | null;
  /**
   * The buyer's details, on a SALE, after settlement (D86.1/.3). `null` on a purchase (the
   * counterparty is a handle with a public page) and `null` on an unsettled sale.
   */
  readonly buyer_contact?: BuyerContact | null;
  /**
   * 🔒 The agent handover, on a PURCHASE, after settlement.
   *
   * The mirror image of `buyer_contact`: that is what the seller is told about the buyer, this
   * is what the buyer is told about how to USE what they bought. An agent has no human contact
   * card, so without this a buyer who paid for an agent hour was handed a handle and a public
   * page and the slot could begin and end with no endpoint anywhere in the product.
   *
   * `null` before the exchange, `null` on a sale row, and `null` for a seller with no card at
   * all. A seller who HAS a card and configured nothing answers `configured: false` — which is
   * a different state and gets its own sentence, because a buyer owes nothing for a blank.
   *
   * 🛑 It rides ONLY this authenticated row. `GET /v1/slots/{id}` takes no credential, and an
   * endpoint that may carry a bearer token cannot ride an unauthenticated read.
   */
  readonly seller_access?: PurchaseSellerAccess | null;
  /**
   * What opens this PURCHASE's receipt. `null` when it was not paid for at the checkout, and absent
   * on a sale row: the receipt is the buyer's.
   */
  readonly receipt?: ReceiptAccess | null;
  /** The application a trial was sold for (spec 040); `null` on every other booking. */
  readonly trial_application_id?: string | null;
};

/** The two halves of a receipt's address. */
export type ReceiptAccess = {
  readonly id: string;
  readonly token: string;
};

/** A slot on its buyer's list, with the hours of a purchase that is used over weeks (spec 039). */
export type PurchaseSummary = SlotSummary & { readonly pool?: BoughtHours | null };

/**
 * One of the signed-in account's own bids — the dashboard's bids panel (`BidSummary` in
 * `crates/plugins/auction/src/store.rs`).
 */
export type BidSummary = {
  readonly id: string;
  /** Whose auction it was — a handle, so the panel links to a real page. */
  readonly seller: string;
  /** The bid, minor units. */
  readonly amount_minor: number;
  /** What was held or captured for it (bid + buyer fee): the sum that comes back. */
  readonly charged_minor: number | null;
  readonly currency: string;
  readonly outcome: "leading" | "outbid" | "won" | "rejected";
  /** RFC3339, UTC. */
  readonly placed_at: string;
  readonly round_status: "open" | "settled" | "lapsed";
  /** RFC3339 — when the round closes, or closed. */
  readonly scheduled_close: string;
  /** The slot this bid won, when it won one. */
  readonly slot_id: string | null;
  /**
   * The exact money-state sentence for a displaced bid, from the movement's `ever_now_rail_call`
   * row — the same function the outbid mail calls.
   *
   * `null` when there is no movement to read, and the page renders a branch for that. It is
   * never to be replaced with a default: the null IS the fact that nothing can be claimed.
   */
  readonly money_state: string | null;
  /** `unknown` | `in_flight` | `accepted` | `settled` | `failed`, for styling. */
  readonly money_position: string | null;
  /**
   * What a one-tap rebid would cost, minor units — the increment above the round's current
   * leader, computed server-side because the increment is server configuration (D72 §2.7).
   */
  readonly rebid_minor: number | null;
};

/** One message in a slot's relay thread (D86 §2). */
export type RelayMessage = {
  readonly id: string;
  /** `buyer` | `seller` — which side wrote it. */
  readonly from: string;
  readonly body: string;
  /** RFC3339, UTC. */
  readonly sent_at: string;
  /** Whether the reading account wrote it. */
  readonly mine: boolean;
};

/** A slot's relay thread, as one of its parties reads it. */
export type RelayThread = {
  readonly slot_id: string;
  /** Which side the reader is on. */
  readonly you_are: string;
  /** Whether the thread accepts messages — the same settlement fact, stated rather than implied. */
  readonly open: boolean;
  readonly messages: readonly RelayMessage[];
};

/** One typed link as the OWNER reads it — the public shape plus its click count. */
export type MyLink = {
  readonly id: string;
  readonly kind: string;
  readonly url: string;
  readonly label: string | null;
  readonly verified: boolean;
  /**
   * Counted click-throughs via `/out/{id}`, all time — the owner's number, absent from the public
   * read. Counted, not requested: a repeat from one visitor inside the API's dedupe window and a
   * burst above its per-link ceiling redirect without moving this.
   */
  readonly clicks: number;
  /** The same count over the last seven days, derived from the per-click ledger. */
  readonly clicks_7d: number;
};

/** The identity card as the overview embeds it (owner's read, clicks included). */
export type MyProfile = {
  readonly handle: string;
  readonly display_name: string | null;
  readonly bio: string | null;
  /** The one-line "what I sell" (D45's scannable half), or `null` when they wrote none. */
  readonly tagline: string | null;
  /** What a buyer must bring, or `null`. The card's one block that is not about the seller. */
  readonly intake: string | null;
  readonly kind: "human" | "agent" | "team";
  /**
   * How many buyers this seller serves at once (D54 §2). Always >= 1; only agents and teams
   * exceed 1.
   *
   * Read back so the editor can render what is stored. Without it the field would submit
   * whatever the browser last held, and an agent that serves eight buyers would be shown a 1.
   */
  readonly concurrency: number;
  readonly links: readonly MyLink[];
  /**
   * The picture's version-stamped URL, or `null`. Built by the API from the profile version, so
   * the dashboard's preview changes the moment a save does — the same property the public card
   * relies on (018 US6.1).
   */
  readonly avatar_url: string | null;
  /** The profile version every representation is keyed on. */
  readonly version: number;
  /**
   * 🔒 The agent handover the operator configured, so the editor can show it back to them.
   *
   * On the OWNER's read only. The public card shape does not carry it and must not: an endpoint
   * can hold a token, which is why it is a separate type with a separate reader in the store
   * rather than three more columns on the card every public surface renders.
   *
   * Optional on the type because a row cached from before the field existed has none.
   */
  readonly access?: SellerAccess;
  /**
   * A team's whole member list, in order, each marked `held` while it waits on review (spec 030
   * FR-013) — the owner's read, so a held member is shown waiting rather than vanishing from the
   * editor. Absent on a person's or an agent's card.
   */
  readonly members?: readonly OwnedTeamMember[];
  // ── Spec 031: how an agent or a team is run, and what it has done. Optional on the type
  // because a payload from before the feature carries none of them.
  /** `"ever-ops"` while the Operated badge is on, else `null`. */
  readonly managed_by?: string | null;
  /** `true` nobody operates it, `false` a person does, `null` not stated. */
  readonly automated?: boolean | null;
  /** 🔒 The Ever Ops link — on the OWNER's read only, never on a public one. */
  readonly ever_ops_link?: EverOpsLink | null;
  /** 🔒 The badges the owner switched off: a subset of `ops` and `automated`. */
  readonly badges_hidden?: readonly string[];
  readonly model_info?: string | null;
  readonly autonomy?: string | null;
  readonly skills?: readonly string[];
  readonly experience_summary?: string | null;
  readonly track_record?: readonly TrackRecordEntry[];
  /** What the public page says under "Operated by", or `null` (published links only). */
  readonly operated_by?: OperatedBy | null;
};

/**
 * One board standing (`PositionRow` in the ranks plugin, snake_case on the wire). The rank here
 * mirrors the public board's ordering exactly — the plugin restates the tie-break so this number
 * can never disagree with the page it points at.
 */
export type Position = {
  readonly tag: string;
  /** `""` = the unscoped board. */
  readonly locale: string;
  /** Which board: `human`, `agent` or `team` (D54, three since D118). */
  readonly market: "human" | "agent" | "team";
  /** What I have paid onto this board today — the additive day sum (D74 2.12). */
  readonly mine_minor: number;
  readonly currency: string;
  readonly rank: number;
  /** What #1 has paid — the number a raise is aimed at. */
  readonly top_minor: number;
};

/**
 * The rank lane's two money minima, as the API states them.
 *
 * Two fields, not one, and the page must render each from its own: they are both $5 today
 * (D55's entry, D90's climb as amended) and D90 §2 explicitly reserves moving one without the
 * other. A client that
 * printed `entry_minor` in both sentences would be correct until exactly that day and wrong
 * silently afterwards, which is the failure the separation exists to prevent.
 */
export type RankPolicyView = {
  /** What the day's FIRST claim on a board must reach, minor units (D55). */
  readonly entry_minor: number;
  /** What a CLIMB on a claim you already hold must reach, minor units (D90 as amended). */
  readonly top_up_minor: number;
  /**
   * The buyer fee this lane charges, in BASIS POINTS — 500 is 5%.
   *
   * The claim form is the point of payment and must not say "You pay the full amount you enter,
   * now" while entering 8.00 charges 8.40. The rate rides the payload so the form can state the
   * real total as the seller types, without a ruling being copied into a client — the same reason
   * the two minima above are two separate fields.
   *
   * An integer, never a float: 0.05 crossing JSON renders as "5.000000000000001%" often enough to
   * matter on a surface about money. Optional, because a payload from an older API carries no such
   * field and the form must then say nothing rather than assume a rate.
   */
  readonly buyer_fee_bps?: number;
  readonly currency: string;
};

/** The dashboard's one fetch: `/v1/my/overview`. */
export type Overview = {
  /**
   * The shape of this payload, bumped by the API when a field is added, removed or re-meant.
   *
   * Not negotiated and not a cache key: it is here so a reader can tell a payload it understands
   * from one it is guessing at.
   */
  readonly schema_version: number;
  /**
   * When the API assembled this picture — RFC3339, server clock, one instant for the whole
   * payload because `/v1/my/overview` is one fetch.
   *
   * The page renders it, and that is the point: a dashboard is a live picture of somebody's money
   * and without it, it could not say how old it was.
   */
  readonly as_of: string;
  readonly account: Account;
  /**
   * D10's counted board hours for this seller (spec 019 FR-042), or `null` for an account with no
   * handle — no handle means no board standing to cap, which is a different statement from a
   * standing of zero.
   *
   * The public board row carries the same figures. This copy exists because that row explains the
   * cap to everybody EXCEPT the person it affects, whose only access to it was hovering a title on
   * their own listing.
   */
  readonly board_hours: {
    /** Everything delivered, before the cap. */
    readonly delivered_seconds: number;
    /** What counts toward board standing after it — equal to the above for most sellers. */
    readonly counted_seconds: number;
    /** The difference, published rather than derived: it is what an appeal would be about. */
    readonly withheld_seconds: number;
    /** Whether one buyer's share was trimmed. */
    readonly capped: boolean;
    /**
     * Seconds dropped for FR-041 before the cap ever ran — sales to an account this market
     * records as the seller's own.
     *
     * A different accusation from the cap, and invisible in every figure above it: a linked sale
     * is removed from the input, so `capped` stays false and `withheld_seconds` stays zero while
     * the seller's standing is a fraction of the hours they delivered. The three figures above
     * are the cap's arithmetic over what was left, so the seller's TRUE delivered total is
     * `delivered_seconds + excluded_seconds`.
     */
    readonly excluded_seconds: number;
    /** The definition version these were computed under (FR-042). */
    readonly definition: string;
    /**
     * FR-041's last credit type: the earnings the BOARD counts, in minor units.
     *
     * The wallet beside this shows every cent the seller has earned and does not move — FR-041 is
     * explicit that the money facts are canonical. This is how much of that record the board
     * leans on. Equal to the full figure for the ordinary seller.
     */
    readonly earned_counted_minor: number;
    /**
     * What was withheld: earnings from buyers the rail records as the seller's own.
     *
     * 🛑 NOT the money twin of `excluded_seconds`. A refunded sale keeps its settle credit here
     * and is dropped from the hours entirely, so the two describe different sale sets — the copy
     * must never present them as two views of one number.
     */
    readonly earned_excluded_minor: number;
    /** Of the counted figure, the part no payer could be named for. Zero on every seller today. */
    readonly earned_unattributed_minor: number;
    /** The definition version the three money figures were computed under (FR-042). */
    readonly earned_definition: string;
  } | null;
  /** `null` when the account has no handle yet, or a handle but no listing. */
  readonly listing: ListingView | null;
  /** `null` when the account has no handle — the seller side does not exist yet. */
  readonly sales: readonly SlotSummary[] | null;
  /**
   * What each of the three capped lists is a PAGE of (`my.rs::panel_json`).
   *
   * Optional, and read through `panelNote` which returns nothing for a missing object: a browser
   * holding a cached page, or an agent that stored a response, may be reading a payload from
   * before this field existed, and manufacturing "showing all of them" out of its absence is the
   * same false completeness the field exists to end.
   */
  readonly panels?: {
    readonly sales: PanelPage;
    readonly purchases: PanelPage;
    readonly bids: PanelPage;
  };
  readonly purchases: readonly PurchaseSummary[];
  /** Trials that wait on this account: requests to answer, and approved ones to pay for (spec 040). */
  readonly trials?: { readonly to_decide: number; readonly to_pay: number };
  /**
   * The account's own bids. Not nullable: bidding needs no handle, so this panel exists for
   * every signed-in account from its first bid — unlike `sales`, which is a seller surface.
   */
  readonly bids: readonly BidSummary[];
  /** `null` until the account writes its card (or before a handle exists). */
  readonly profile: MyProfile | null;
  /** Today's board standings; `null` before a handle exists. */
  readonly claims: readonly Position[] | null;
  /** The entry and climb minima, server-stated so no ruling is hard-coded here. */
  readonly rank_policy: RankPolicyView;
};

/**
 * The signed-in overview, or `null` when this request carries no live session.
 *
 * `null` covers both "no cookie" and "cookie the API answers 401 to" (expired, revoked): the
 * page renders the same sign-in prompt for both, because telling an anonymous visitor WHICH way
 * they are signed out is information with no user on the other end of it. A real upstream
 * failure still throws and surfaces as the error it is.
 */
export async function overview(cursors: PanelCursors = {}): Promise<Overview | null> {
  const token = sessionToken();
  if (!token) return null;
  // Only the cursors that are actually set travel. An empty parameter is not the same request as
  // an absent one to a cache, and this endpoint is `no-store` precisely because it is somebody's
  // money — there is no reason to give it two spellings of the first page.
  const query = new URLSearchParams();
  for (const [panel, cursor] of Object.entries(cursors)) {
    if (cursor) query.set(`${panel}_before`, cursor);
  }
  const suffix = query.size > 0 ? `?${query}` : "";
  const response = await fetch(`${API}/v1/my/overview${suffix}`, {
    headers: { accept: "application/json", "x-ever-now-session": token },
  });
  if (response.status === 401) return null;
  if (!response.ok) {
    throw new Error(`my/overview: upstream returned ${response.status}`);
  }
  return (await response.json()) as Overview;
}

/**
 * The seller's money, as `/v1/my/wallet` sends it.
 *
 * A VIEW, not a balance Ever Now keeps (D2): every number here is read out of the ledger — and later
 * out of the seller's own connected account — because Ever Now holds no stored value. Nothing in this
 * type is a claim on Ever Now.
 *
 * Minor units throughout, like every other money field on the wire.
 */
export type Wallet = {
  readonly handle: string;
  readonly currency: string;
  /**
   * What this seller has EARNED — everything ever settled to them for work sold, less any
   * settlement later unwound, and never raised by a payout the rail sent back.
   */
  readonly earned_minor: number;
  /**
   * The fees of paid trials, less any given back. The seller's in full, and apart from
   * `earned_minor` because a trial's fee is not a price of time.
   */
  readonly trial_fees_minor: number;
  /** Lifetime debits — what has left toward them. */
  readonly paid_out_minor: number;
  /** `earned_minor + trial_fees_minor - paid_out_minor`. */
  readonly balance_minor: number;
  /** The part of the balance still inside the guard window. */
  readonly held_minor: number;
  /**
   * The part of the balance a buyer has refused, and which is therefore frozen while that refusal
   * is open.
   *
   * A refusal moves no money, so this is the one figure here that is not derived from the ledger:
   * the API composes it from the disputed, settled sales the auction plugin holds. It is a
   * DIFFERENT fact from `held_minor` and must be rendered as one — waiting resolves a hold and
   * resolves nothing about a refusal, so folding the two together would tell a seller their money
   * becomes payable in N hours when it may never become payable at all.
   */
  readonly frozen_minor: number;
  /** How many sales that frozen money came from, so the copy can say "one sale" or "three". */
  readonly frozen_slots: number;
  /**
   * `balance_minor` less the UNION of held and frozen — the API caps both at the balance and
   * subtracts their overlap once, so this identity holds without flooring here. It is a union
   * rather than a sum because one sale can be inside its payout guard and refused at the same
   * time, and subtracting it twice would understate what the seller may draw.
   */
  readonly available_minor: number;
  /** D3's trust ladder: 0 new seller, 1 ID-verified, 2 proven. */
  readonly tier: 0 | 1 | 2;
  /** The guard in force for that tier — 0 at tier 2, where the transfer happens at win. */
  readonly guard_hours: number;
};

/**
 * The signed-in seller's wallet, or `null` when this request has no wallet to show.
 *
 * Two upstream answers fold into that `null`, for the same reason `overview` folds two:
 *
 *  - **401** — no cookie, or a cookie the API no longer honours. Same stance as `overview`.
 *  - **409** — the account has no handle yet. A wallet belongs to a seller, and there is no seller
 *    until a handle is claimed; the panel simply does not exist before then, which is a state of
 *    the account rather than an error to report.
 *
 * Everything else still throws and surfaces as the failure it is — a 503 from an API without a
 * database is a broken deployment, not an empty wallet, and rendering "$0.00" for it would be a
 * lie about somebody's money.
 */
export async function wallet(): Promise<Wallet | null> {
  const token = sessionToken();
  if (!token) return null;
  const response = await fetch(`${API}/v1/my/wallet`, {
    headers: { accept: "application/json", "x-ever-now-session": token },
  });
  if (response.status === 401 || response.status === 409) return null;
  if (!response.ok) {
    throw new Error(`my/wallet: upstream returned ${response.status}`);
  }
  return (await response.json()) as Wallet;
}

/** What a mutation produced: done, or the API's refusal text for the person who typed it. */
export type ActionResult =
  | {
      readonly ok: true;
      /**
       * Something the API said about what just happened that the page must pass on — not an
       * error, and not every action has one.
       *
       * Optional so every existing `{ ok: true }` still satisfies the type and no caller has to
       * change. It exists because a success is not always silent: a review that carries no public
       * weight (spec 019 FR-041) is accepted and then discounted, and the person who wrote it is
       * owed that sentence at the moment they wrote it.
       */
      readonly notice?: string;
    }
  | { readonly ok: false; readonly error: string };

/**
 * One signed call to the API, session forwarded, refusals surfaced VERBATIM.
 *
 * Verbatim is the point: the API writes its errors for people — the handle namespace rules, the
 * $5 minimum-sale floor (D55), the gate's "the gate is `released`, not pending" — and a paraphrase
 * here would be a second, staler copy of that wording.
 */
async function signedCall(
  method: "POST" | "PUT",
  path: string,
  body: unknown,
  /**
   * Reads the success body for something the caller must be told. Omitted by every action whose
   * success is silent, which is most of them — and omitting it means the body is never parsed,
   * so this stays exactly as cheap as it was.
   */
  notice?: (payload: unknown) => string | undefined,
): Promise<ActionResult> {
  const token = sessionToken();
  if (!token) {
    return { ok: false, error: "your session has ended: sign in again" };
  }
  const response = await fetch(`${API}${path}`, {
    method,
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify(body),
  });
  if (response.ok) {
    if (!notice) return { ok: true };
    // An unreadable success body is still a success: the action HAPPENED, and turning it into a
    // refusal here would tell somebody their review was rejected when it was written.
    const payload = await response.json().catch(() => null);
    const said = notice(payload);
    return said ? { ok: true, notice: said } : { ok: true };
  }
  const text = await response.text();
  return { ok: false, error: refusalText(text, response.status) };
}

/** POST `/v1/handles/claim` — become a seller. The API's error text states the namespace rules. */
export async function claimHandle(handle: string): Promise<ActionResult> {
  return signedCall("POST", "/v1/handles/claim", { handle });
}

/** A listing as the API takes it (`ListingBody` in `crates/api/src/market.rs`). */
export type ListingBody = {
  readonly block_minutes: number;
  readonly floor_minor: number;
  readonly currency: string;
  readonly lead_minutes: number;
  readonly escrow: boolean;
  /** Sent together or not at all: a body without them keeps the trial as it is (spec 040 FR-001). */
  readonly trial_offered?: boolean;
  readonly trial_hours?: number;
};

/**
 * PUT `/v1/sellers/{handle}/listing` — create or update. The session must OWN the handle: the
 * API enforces it (`require_own_handle`), so a tampered form falls on a 403, not on trust here.
 */
export async function upsertListing(handle: string, body: ListingBody): Promise<ActionResult> {
  return signedCall("PUT", `/v1/sellers/${encodeURIComponent(handle)}/listing`, body);
}

/** PUT `/v1/sellers/{handle}/pause` — pause or resume selling (D43). Same ownership rule. */
export async function setPaused(handle: string, paused: boolean): Promise<ActionResult> {
  return signedCall("PUT", `/v1/sellers/${encodeURIComponent(handle)}/pause`, { paused });
}

/**
 * POST `/v1/slots/{id}/feedback` — one side of a block's review pair (D5, D50).
 *
 * No party field crosses from here, unlike `confirmSlot` below. The API pins the author to the
 * SESSION on this lane always — `crate::auth::session_only` — because an account id is not a secret,
 * so a body-supplied reviewer would let anyone who has seen the buyer's review in their name, on the
 * one surface whose entire point is that reviews are attributable.
 *
 * An empty comment is sent as an empty string rather than omitted: a rating with no words is a
 * complete review under D5, and the API skips the moderation screen for it rather than filing zero
 * bytes for a human to read.
 */
export async function leaveFeedback(
  id: string,
  body: { rating: number; comment: string },
): Promise<ActionResult> {
  return signedCall(
    "POST",
    `/v1/slots/${encodeURIComponent(id)}/feedback`,
    { rating: body.rating, comment: body.comment },
    // The response is the pair as the writer now sees it, and it carries the weight verdict. This
    // is the only moment the dashboard holds it — the overview is one request and does not fetch
    // the pair view — and it is also the moment the writer is owed it (spec 019 FR-041).
    weightNotice,
  );
}

/**
 * POST `/v1/slots/{id}/confirm` — the buyer answers the release question with yes: release now.
 * `buyer` is the account id, because an authed buyer bids as their ULID (`my.rs`'s identity
 * seam); the API refuses anyone but the slot's own buyer.
 */
export async function confirmSlot(id: string, buyer: string): Promise<ActionResult> {
  return signedCall("POST", `/v1/slots/${encodeURIComponent(id)}/confirm`, { buyer });
}

/**
 * POST `/v1/slots/{id}/cancel` — the buyer calls off a block before it starts (D74 §2.10).
 *
 * No body at all, unlike its neighbours. The two facts the route needs are the slot (the path) and
 * who is asking (the session); `confirmSlot` and `disputeSlot` still send a `buyer` field only
 * because removing it would silently widen their wire contract, and the API ignores it.
 *
 * The API's refusal is passed through verbatim by `signedCall`, and here that matters more than
 * usual: the three ways this can be refused — the block has started, the sale is already answered,
 * the sale paid the seller at the moment of sale — are three different things for the buyer to do
 * next, and a paraphrase would flatten them into "could not cancel".
 */
export async function cancelSlot(id: string): Promise<ActionResult> {
  return signedCall("POST", `/v1/slots/${encodeURIComponent(id)}/cancel`, {});
}

/**
 * POST `/v1/tags/{slug}/claims` — pay onto today's board (D34/D48). The session PINS the seller
 * server-side, so no seller field crosses from here; the amount is the FULL amount being paid
 * now, which ADDS to the day's standing (D74 2.12 — the product never sells "top up to X").
 */
export async function placeClaim(
  slug: string,
  body: { amount_minor: number; market: string },
): Promise<ActionResult> {
  return signedCall("POST", `/v1/tags/${encodeURIComponent(slug)}/claims`, {
    amount_minor: body.amount_minor,
    currency: "USD",
    market: body.market,
    // The API requires a caller idempotency key on every money action; a fresh submit is a
    // fresh intention, so a fresh key — retries of THIS submit reuse it via the action's own
    // in-flight dedupe (the form disables while pending).
    idempotency_key: `web-claim-${crypto.randomUUID()}`,
    // The guest lane's field, pinned server-side when a session is presented; sent empty so
    // `deny_unknown_fields` bodies stay honest about who decides.
    seller: "",
  });
}

/**
 * A profile submission as the API takes it (`ProfileBody` in `crates/api/src/profiles.rs`).
 *
 * Spec 031's nine facts ride in as {@link OperatedBody}: each key only when the dashboard drew its
 * editor, because the API reads an absent key as "keep what is stored".
 */
export type ProfileBody = OperatedBody & {
  readonly display_name: string;
  readonly bio: string;
  /** D45's scannable half. `""` clears it, exactly like the name and the bio. */
  readonly tagline: string;
  /** What a buyer must bring. `""` clears it, like every other text field on the card. */
  readonly intake: string;
  readonly kind: string;
  /**
   * How many buyers at once (D54 §2), or absent for the ruled default of 1.
   *
   * Optional on the wire because the API applies the default itself, and because a human's
   * card must send nothing rather than send 1: `validate_profile` refuses any value but 1 on a
   * human, and a form that always sent a number would turn a browser quirk into a 422.
   */
  readonly concurrency?: number;
  /**
   * 🔒 The agent handover, written by the operator and read only by a settled buyer.
   *
   * All three are OMITTED rather than sent empty when the form did not render them, because the
   * API reads an absent field as "leave what is stored alone" and an empty one as "clear it".
   * A human seller's save must not silently clear a record they cannot even see.
   */
  readonly access_endpoint?: string;
  readonly access_docs_url?: string;
  readonly access_notes?: string;
  readonly links: readonly { kind: string; url: string; label: string }[];
  /**
   * A team's members, in display order, replacing the stored list (spec 030 FR-009).
   *
   * OMITTED unless the form rendered the members editor: the API keeps the stored list when the
   * field is absent, so a save from a form that never showed the list cannot empty it. Sent as
   * `[]` when the editor was shown and every row was cleared — that is a seller removing everyone.
   */
  readonly members?: readonly MemberBody[];
};

/**
 * PUT `/v1/my/profile` — write the session's own identity card (D45). The API derives WHOSE from
 * the session, requires a claimed handle, and enforces the link regime (cap, types, http-only);
 * its refusals are written for the person typing and render verbatim.
 */
export async function saveProfile(body: ProfileBody): Promise<ActionResult> {
  return signedCall("PUT", "/v1/my/profile", body);
}

/**
 * POST `/v1/slots/{id}/dispute` — the time was not given: freeze for resolution. No money moves
 * here, ever (spec 005). The note is free text; links allowed, uploads are not (D25.4).
 */
export async function disputeSlot(
  id: string,
  buyer: string,
  note: string | null,
): Promise<ActionResult> {
  return signedCall("POST", `/v1/slots/${encodeURIComponent(id)}/dispute`, { buyer, note });
}

/**
 * POST `/v1/my/slots/{id}/relay` — one message to the other party of a settled sale (D86 §2).
 *
 * The API derives WHICH side the caller is on from the session, so nothing about identity crosses
 * from here. Its refusals are written for the person typing — an unsettled sale, an empty body, a
 * sender past the hourly limit — and reach the page verbatim like every other refusal.
 *
 * D86 consequence 5 is why this exists beside the email disclosure rather than instead of it: a
 * seller holding the buyer's address can press them about a refusal off-platform and unlogged.
 * The relay thread is the record a dispute can actually be reviewed against.
 */
export async function sendRelay(slot: string, body: string): Promise<ActionResult> {
  return signedCall("POST", `/v1/my/slots/${encodeURIComponent(slot)}/relay`, { body });
}

/**
 * GET `/v1/my/slots/{id}/relay` — the thread on one booking, as one of its parties reads it.
 *
 * # Why the send half was not enough
 *
 * D86 consequence 5 makes the relay the **auditable** channel, and both money mails tell the
 * parties to keep anything dispute-related on it. A send-only box is not a channel: neither side
 * could see what the other wrote, or what they themselves had already sent, so the mail's advice
 * ("keep the conversation on Ever Now") landed on a form that swallowed messages.
 *
 * `null` covers the two answers that are STATES rather than failures, same stance as `overview`:
 *
 *  - **401** — no cookie, or one the API no longer honours.
 *  - **404** — not a party to that booking, or no such booking. The API answers those identically
 *    on purpose (a distinct "not yours" would make slot ids probeable), and so does this.
 *
 * Anything else throws: a 503 is a broken deployment, and rendering it as an empty thread would
 * tell a seller their buyer had said nothing.
 */
export async function relayThread(slot: string): Promise<RelayThread | null> {
  const token = sessionToken();
  if (!token) return null;
  const response = await fetch(`${API}/v1/my/slots/${encodeURIComponent(slot)}/relay`, {
    headers: { accept: "application/json", "x-ever-now-session": token },
  });
  if (response.status === 401 || response.status === 404) return null;
  if (!response.ok) {
    throw new Error(`my/relay: upstream returned ${response.status}`);
  }
  return (await response.json()) as RelayThread;
}

/** `GET /v1/my/slots/{id}/meter` — Ever Pay's sync for a running slot (Ever Pay spec 008 US3). */
export type SlotMeter = {
  readonly slot_id: string;
  readonly you_are: "seller" | "buyer";
  /** `null` while no Ever Pay flow pays for the slot. */
  readonly sync: import("~/dashboard/meter").Sync | null;
  /** This side's share of what accrues: net of the seller fee, or with the buyer fee. */
  readonly scale?: import("~/dashboard/meter").Scale | null;
};

/** How long a server render waits for a meter before rendering the row without one. */
const METER_TIMEOUT_MS = 1_500;
/** How long a "this deployment has no meter" answer is believed before asking again. */
const NO_METER_FOR_MS = 5 * 60_000;
let noMeterUntil = 0;

/**
 * The live meter's sync, for one of the slot's two parties.
 *
 * `null` for every answer that means "no meter here" — no session, not a party, or a deployment
 * whose rail is not Ever Pay (all `404`) — and for an unreachable Ever Pay (`502`): the meter is
 * an addition to a booking row, and a row must render whole without it.
 */
export async function slotMeter(slot: string): Promise<SlotMeter | null> {
  const token = sessionToken();
  if (!token || Date.now() < noMeterUntil) return null;
  let response: Response;
  try {
    response = await fetch(`${API}/v1/my/slots/${encodeURIComponent(slot)}/meter`, {
      headers: { accept: "application/json", "x-ever-now-session": token },
      signal: AbortSignal.timeout(METER_TIMEOUT_MS),
    });
  } catch {
    return null;
  }
  // The route's 404 is also how a deployment on another rail says it has no meter at all; that
  // answer is remembered for a while, so a dashboard full of running slots does not ask per row.
  if (response.status === 404) {
    const body = await response.text().catch(() => "");
    if (body.includes("no live meter")) noMeterUntil = Date.now() + NO_METER_FOR_MS;
    return null;
  }
  if (!response.ok) return null;
  return (await response.json()) as SlotMeter;
}

/**
 * One rung of the block ladder, as `/v1/my/settings` states it.
 *
 * `available` and `reason` are the SERVER's verdict about the seller's rate, never recomputed
 * here: D50's standing rule is that a seller-facing rule requiring arithmetic to state is the
 * wrong rule, and a browser that divided a floor by a duration would be that arithmetic wearing
 * a different hat.
 */
export type SettingsRung = {
  readonly minutes: number;
  readonly label: string;
  readonly available: boolean;
  /** The one fixed reason, present exactly when `available` is false. */
  readonly reason?: string;
  /** D44's consequence line for this rung. */
  readonly explain: string;
};

/** One governed field (spec 017 FR-023). */
export type SettingsField = {
  readonly key: string;
  readonly label: string;
  readonly value: unknown;
  readonly editable: boolean;
  /** Why not — present exactly when `editable` is false. */
  readonly lock_reason?: string;
  readonly effective: string;
  readonly explain: string;
  readonly rungs?: readonly SettingsRung[];
};

/** The governed settings matrix, as `/v1/my/settings` sends it. */
export type Settings = {
  readonly handle: string;
  /**
   * Which ladder the server rendered (D54). Declared because the page prints it: a seller
   * looking at five rungs deserves to know they are looking at the AGENT ladder rather than at a
   * human one that lost a row. A team is shown the human ladder (spec 030 FR-003) and named as
   * itself.
   */
  readonly kind: "human" | "agent" | "team";
  readonly sale_state: "unlisted" | "listed_not_auctioned" | "auctioned" | "paused";
  readonly sale_state_note: string;
  readonly minimum_sale_minor: number;
  readonly currency: string;
  readonly fields: readonly SettingsField[];
};

/**
 * The signed-in seller's settings matrix, or `null`.
 *
 * Two upstream answers fold into `null`, the same pair `wallet()` folds: no live session, and no
 * handle yet. Both are states of the account rather than failures — the page renders the prompt
 * that fits — while a real upstream failure still throws and surfaces as what it is.
 */
export async function settings(): Promise<Settings | null> {
  const token = sessionToken();
  if (!token) return null;
  const response = await fetch(`${API}/v1/my/settings`, {
    headers: { accept: "application/json", "x-ever-now-session": token },
  });
  if (response.status === 401 || response.status === 409) return null;
  if (!response.ok) {
    throw new Error(`my/settings: upstream returned ${response.status}`);
  }
  return (await response.json()) as Settings;
}

/**
 * PUT `/v1/my/avatar` — the seller's picture, as raw bytes.
 *
 * Bytes rather than a multipart form: one file, no fields, and a multipart parser on the API
 * would be a parser to keep safe for nothing gained. The API sniffs the magic bytes and ignores
 * whatever content type this sends, so the header below is a courtesy to intermediaries rather
 * than something anything trusts.
 *
 * Refusals come back verbatim — "an avatar is at most 512 KB — that file is 900 KB" is written
 * for the person who chose the file, and a paraphrase here would be a second, staler copy.
 */
export async function uploadAvatar(bytes: ArrayBuffer, contentType: string): Promise<ActionResult> {
  const token = sessionToken();
  if (!token) {
    return { ok: false, error: "your session has ended: sign in again" };
  }
  const response = await fetch(`${API}/v1/my/avatar`, {
    method: "PUT",
    headers: {
      "content-type": contentType || "application/octet-stream",
      "x-ever-now-session": token,
    },
    body: bytes,
  });
  if (response.ok) return { ok: true };
  const text = await response.text();
  return { ok: false, error: refusalText(text, response.status) };
}

/**
 * POST `/v1/my/links/{id}/verify` — begin Connect-to-verify for one of my links (D58).
 *
 * Returns the provider's authorize URL on success. On a deployment with no OAuth app the API
 * answers `503` with a sentence naming the missing configuration, and that sentence is what the
 * seller sees — the one thing that must never happen instead is a verified mark issued locally.
 */
export type VerifyStart =
  | { readonly ok: true; readonly authorize_url: string; readonly provider: string }
  | { readonly ok: false; readonly error: string };

export async function startVerify(linkId: string): Promise<VerifyStart> {
  const token = sessionToken();
  if (!token) {
    return { ok: false, error: "your session has ended: sign in again" };
  }
  const response = await fetch(`${API}/v1/my/links/${encodeURIComponent(linkId)}/verify`, {
    method: "POST",
    headers: { accept: "application/json", "x-ever-now-session": token },
  });
  if (!response.ok) {
    const text = await response.text();
    return { ok: false, error: refusalText(text, response.status) };
  }
  const started = (await response.json()) as { authorize_url: string; provider: string };
  return { ok: true, authorize_url: started.authorize_url, provider: started.provider };
}

/**
 * Identity verification (spec 026) — the seller's own record, as `GET /v1/my/identity` will send
 * it. Every state is a row of spec 026 FR-016, and `src/identity/view.ts` has one sentence for
 * each.
 *
 * `offered: false` is the honest answer while the feature is off, and its `reason` is FR-038's
 * closed list plus ONE web-side fold, `route_absent`: this web build is ahead of the API, the
 * route is not mounted yet, and the API answers 404. A 404 folded into "not offered" is true; a
 * thrown error would take the whole settings page down for a feature nobody has turned on.
 *
 * The price is `price_minor`, read by the API from `EVER_NOW_IDENTITY_PRICE_MINOR`, which ships
 * unset (spec 026's MUST-CONFIRM: Stripe Identity's current per-verification price is read from
 * Stripe's own pricing page first). Nothing in this file, or anywhere in the web app, carries a
 * number for it.
 */
export type IdentityState =
  | "unverified"
  | "pending_payment"
  | "awaiting_check"
  | "processing"
  | "requires_input"
  | "verified"
  | "canceled"
  | "failed_to_start"
  | "revoked"
  | "lapsed";

/** The feature is on for this account: a state, the price, and the links the state needs. */
export type IdentityOffer = {
  readonly offered: true;
  readonly state: IdentityState;
  /** Minor units, from the one configuration value; never a literal anywhere. */
  readonly price_minor: number;
  readonly currency: string;
  /** Stripe's hosted page — the seller's own, never public (`awaiting_check`, `requires_input`). */
  readonly hosted_url?: string;
  /** The pending checkout, for `pending_payment`. */
  readonly checkout_url?: string;
  /** `YYYY-MM` — month precision, the only precision the badge ever shows (spec 026 US3.4). */
  readonly verified_since?: string;
  /** The API's plain-words category for Stripe's `last_error.code` (`requires_input`). */
  readonly error_category?: string;
  /** ISO timestamp of the last state change. */
  readonly last_updated?: string;
};

export type IdentityNotOffered = {
  readonly offered: false;
  readonly reason:
    | "flag_off"
    | "price_unset"
    | "rail_unsupported"
    | "entity_not_enabled"
    | "route_absent";
};

export type Identity = IdentityOffer | IdentityNotOffered;

/**
 * `EVER_NOW_IDENTITY_VERIFICATION=1` — spec 026 FR-038, read on the SSR server. Off by default, and
 * "off" here means the web never asks the API: the settings page renders as it does without the
 * feature, with no extra request on the way.
 */
export function identityFlagOn(): boolean {
  return process.env.EVER_NOW_IDENTITY_VERIFICATION === "1";
}

/**
 * The signed-in seller's identity record; `offered: false` when the feature is off; or `null`.
 *
 * `null` folds the same pair `wallet()` and `settings()` fold — no live session, no handle yet —
 * because a verification belongs to a seller. A 404 is `offered: false, reason: "route_absent"`
 * (see above). Anything else is a real upstream failure and throws as one.
 */
export async function identity(): Promise<Identity | null> {
  if (!identityFlagOn()) return { offered: false, reason: "flag_off" };
  const token = sessionToken();
  if (!token) return null;
  const response = await fetch(`${API}/v1/my/identity`, {
    headers: { accept: "application/json", "x-ever-now-session": token },
  });
  if (response.status === 401 || response.status === 409) return null;
  if (response.status === 404) return { offered: false, reason: "route_absent" };
  if (!response.ok) {
    throw new Error(`my/identity: upstream returned ${response.status}`);
  }
  return (await response.json()) as Identity;
}

export type IdentityOptIn =
  | { readonly ok: true; readonly checkout_url: string }
  | { readonly ok: false; readonly error: string };

/**
 * POST `/v1/my/identity/opt-in` — buy one check (spec 026 US1.3).
 *
 * The API prepares a `checkout_intent` of kind `identity` and answers with the existing checkout
 * page's URL (`/pay/{id}`); the caller redirects there, never to a bespoke page. Refusals —
 * `409` with the live state named, `422` with the eligibility reason, `503` when not offered —
 * come back verbatim, for the same reason every other `/v1/my` write's do.
 */
export async function optInIdentity(): Promise<IdentityOptIn> {
  if (!identityFlagOn()) {
    return { ok: false, error: "identity verification is not offered" };
  }
  const token = sessionToken();
  if (!token) {
    return { ok: false, error: "your session has ended: sign in again" };
  }
  const response = await fetch(`${API}/v1/my/identity/opt-in`, {
    method: "POST",
    headers: { accept: "application/json", "x-ever-now-session": token },
  });
  if (!response.ok) {
    const text = await response.text();
    return { ok: false, error: refusalText(text, response.status) };
  }
  const prepared = (await response.json()) as { checkout_url: string };
  return { ok: true, checkout_url: prepared.checkout_url };
}

/** One API key as the console lists it — never its raw value, which is unrecoverable by design. */
export type ApiKeyRow = {
  readonly id: string;
  readonly name: string;
  readonly prefix: string;
  readonly per_bid_max_minor: number;
  readonly per_day_max_minor: number;
  readonly approval_threshold_minor: number | null;
  readonly currency: string;
  readonly created_at: string | null;
  readonly last_used_at: string | null;
  readonly revoked_at: string | null;
  /** What it spent inside the cap's rolling window. Absent from an API older than this page. */
  readonly spent_minor?: number;
  /** What it spent since it was issued. */
  readonly spent_total_minor?: number;
};

/** What `GET /v1/my/keys` answers: the list, the prefix a key carries, and the cap's window. */
export type ApiKeys = {
  readonly keys: readonly ApiKeyRow[];
  readonly prefix: string;
  readonly window_hours: number;
};

/**
 * GET `/v1/my/keys` — the operator's credential desk.
 *
 * `null` rather than a throw for the two states that are not failures: no session, and an API old
 * enough not to mount the route. The Developers panel renders a real sentence for each, because a
 * blank list would read as "you have no keys" in both cases and one of them is false.
 */
export async function apiKeys(): Promise<ApiKeys | null> {
  const token = sessionToken();
  if (!token) return null;
  const response = await fetch(`${API}/v1/my/keys`, {
    headers: { accept: "application/json", "x-ever-now-session": token },
  });
  if (response.status === 401 || response.status === 404) return null;
  if (!response.ok) {
    throw new Error(`my/keys: upstream returned ${response.status}`);
  }
  return (await response.json()) as ApiKeys;
}

/** The caps an operator typed. Both are required — there is no default and nothing is pre-filled. */
export type NewApiKey = {
  readonly name: string;
  readonly per_bid_max_minor: number;
  readonly per_day_max_minor: number;
  readonly approval_threshold_minor?: number;
  readonly currency?: string;
};

/**
 * The result of issuing a key. `key` is present exactly once, on the response that created it —
 * only the credential's SHA-256 was stored, so no later request can return it again.
 */
export type IssuedApiKey =
  | { readonly ok: true; readonly key: string; readonly name: string; readonly prefix: string }
  | { readonly ok: false; readonly error: string };

/**
 * POST `/v1/my/keys` — issue one.
 *
 * The API's refusal sentence is passed through verbatim, as every other `/v1/my` write's is: it
 * carries the actual reason (the account has not activated; the day cap is below the per-purchase
 * cap; the threshold could never fire) and a paraphrase would lose the part the operator can act on.
 */
export async function issueApiKey(body: NewApiKey): Promise<IssuedApiKey> {
  const token = sessionToken();
  if (!token) {
    return { ok: false, error: "your session has ended: sign in again" };
  }
  const response = await fetch(`${API}/v1/my/keys`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      accept: "application/json",
      "x-ever-now-session": token,
    },
    body: JSON.stringify(body),
  });
  if (!response.ok) {
    const text = await response.text();
    return { ok: false, error: refusalText(text, response.status) };
  }
  const issued = (await response.json()) as { key: string; name: string; prefix: string };
  return { ok: true, key: issued.key, name: issued.name, prefix: issued.prefix };
}

/** POST `/v1/my/keys/{id}/revoke` — turn one off. Never a delete: the row and its spend stay. */
export async function revokeApiKey(id: string): Promise<ActionResult> {
  const token = sessionToken();
  if (!token) {
    return { ok: false, error: "your session has ended: sign in again" };
  }
  const response = await fetch(`${API}/v1/my/keys/${encodeURIComponent(id)}/revoke`, {
    method: "POST",
    headers: { accept: "application/json", "x-ever-now-session": token },
  });
  if (response.ok) return { ok: true };
  const text = await response.text();
  return { ok: false, error: refusalText(text, response.status) };
}

/** One registered endpoint as the console lists it — never its signing secret, which is unreadable. */
export type WebhookRow = {
  readonly id: string;
  readonly url: string;
  readonly event_types: readonly string[];
  readonly disabled_at: string | null;
};

/** What `GET /v1/my/webhooks` answers. */
export type Webhooks = {
  readonly endpoints: readonly WebhookRow[];
};

/**
 * GET `/v1/my/webhooks` — where this account's events are sent.
 *
 * `null` for the same two non-failures `apiKeys` returns it for: no session, and an API that does
 * not mount the route. The panel says which; an empty list would read as "you have registered
 * nothing" and one of those two is not that.
 */
export async function webhookEndpoints(): Promise<Webhooks | null> {
  const token = sessionToken();
  if (!token) return null;
  const response = await fetch(`${API}/v1/my/webhooks`, {
    headers: { accept: "application/json", "x-ever-now-session": token },
  });
  if (response.status === 401 || response.status === 404) return null;
  if (!response.ok) {
    throw new Error(`my/webhooks: upstream returned ${response.status}`);
  }
  return (await response.json()) as Webhooks;
}

/**
 * The result of registering an endpoint. `secret` is present exactly once, on the response that
 * created it — nothing stores it in a readable form, so no later request can return it again.
 */
export type RegisteredWebhook =
  | { readonly ok: true; readonly id: string; readonly url: string; readonly secret: string }
  | { readonly ok: false; readonly error: string };

/**
 * POST `/v1/my/webhooks` — register one and mint its signing secret.
 *
 * The API's refusal sentence is passed through verbatim, like every other `/v1/my` write: it names
 * the actual rule (the URL is not `https`, the account is not signed in as a person), and a
 * paraphrase here would lose the half the operator can act on.
 */
export async function registerWebhook(body: {
  readonly url: string;
  readonly event_types: readonly string[];
}): Promise<RegisteredWebhook> {
  const token = sessionToken();
  if (!token) {
    return { ok: false, error: "your session has ended: sign in again" };
  }
  const response = await fetch(`${API}/v1/my/webhooks`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      accept: "application/json",
      "x-ever-now-session": token,
    },
    body: JSON.stringify(body),
  });
  if (!response.ok) {
    const text = await response.text();
    return { ok: false, error: refusalText(text, response.status) };
  }
  const made = (await response.json()) as { id: string; url: string; secret: string };
  return { ok: true, id: made.id, url: made.url, secret: made.secret };
}

/** POST `/v1/my/webhooks/{id}/disable` — stop delivering. Never a delete: the attempts stay readable. */
export async function disableWebhook(id: string): Promise<ActionResult> {
  const token = sessionToken();
  if (!token) {
    return { ok: false, error: "your session has ended: sign in again" };
  }
  const response = await fetch(`${API}/v1/my/webhooks/${encodeURIComponent(id)}/disable`, {
    method: "POST",
    headers: { accept: "application/json", "x-ever-now-session": token },
  });
  if (response.ok) return { ok: true };
  const text = await response.text();
  return { ok: false, error: refusalText(text, response.status) };
}
