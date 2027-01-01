// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";
import {
  action,
  createAsync,
  query,
  type RouteDefinition,
  useLocation,
  useSubmission,
} from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { createSignal, ErrorBoundary, For, Match, Show, Switch } from "solid-js";
import { marketFrom, tagBoardHref } from "~/board-format";
import { receiptPath } from "~/checkout/receipt";
import { ContactAddress } from "~/contact-address";
import { type AttentionItem, attentionItems } from "~/dashboard/attention";
import { bidViews } from "~/dashboard/bids";
import {
  CANCEL_HOURS_NOTE,
  CANCEL_LABEL,
  CANCEL_NOTE,
  cancelState,
} from "~/dashboard/cancellation";
import { feedbackClosesAt, feedbackState } from "~/dashboard/feedback";
import { keyUsage } from "~/dashboard/key-usage";
import { awaitsSettlement, purchaseState, type SlotState, saleState } from "~/dashboard/lifecycle";
import {
  BILLING_CHOICES,
  fixedFloorMinor,
  listingDraft,
  MODE_CHOICES,
  PRICING_FIELDS,
  parsePricing,
} from "~/dashboard/listing";
import {
  MEMBER_FIELDS,
  memberRowCount,
  membersFromForm,
  OPERATED_CHOICES,
} from "~/dashboard/members";
import { slotIsRunning } from "~/dashboard/meter";
import {
  AUTONOMY_CHOICES,
  LINK_KIND_CHOICES,
  MAX_EXPERIENCE,
  MAX_INSTANCE_URL,
  MAX_MODEL_INFO,
  MAX_REF,
  MAX_SKILLS,
  MAX_TRACK_RECORD,
  OPERATED_FIELDS,
  operatedFromForm,
  opsToggle,
  providerWarning,
  RUN_CHOICES,
  trackRowCount,
} from "~/dashboard/operated";
import {
  type PanelCursors,
  type PanelName,
  type PanelPage,
  panelHref,
  panelNote,
  trialRequestsHref,
} from "~/dashboard/panels";
import { gateOffer, refusalDeadlineAhead, refusalState } from "~/dashboard/refusal";
import { relayAuthor } from "~/dashboard/relay";
import { SlotMeter } from "~/dashboard/slot-meter";
import {
  type ActivityRow,
  type ChecklistStep,
  counterpartyHref,
  counterpartyName,
  type DashView,
  onboardingSteps,
  pauseControl,
  recentActivity,
  resolveView,
  type StatTile,
  setupIntro,
  statTiles,
  unknownView,
  viewHref,
  viewNeedsHandle,
} from "~/dashboard/summary";
import { isFixedPrice } from "~/market/fixed";
import { moneyMinor, slotRange, utcStamp } from "~/market/view";
import { chargedMinor, minorToDollars, parseDollarsToMinor } from "~/money-input";
import { hoursHref } from "~/pools/hours";
import { KIND_BADGE, parseKind } from "~/profile/kind";
import { MAX_MEMBERS } from "~/profile/members";
import { DEFAULT_NEXT, safeNext } from "~/safe-next";
import type { FixedPriceMarket } from "~/server/market";
import type {
  ActionResult,
  BidSummary,
  IssuedApiKey,
  ListingView,
  MyLink,
  MyProfile,
  Overview,
  Position,
  PurchaseSummary,
  RankPolicyView,
  RegisteredWebhook,
  SlotSummary,
  Wallet,
} from "~/server/my";
import "./dashboard.css";

import "../profile.css";
// The figure tile — the big number and its label — shared with `/stats` and `/about`. It is not
// in `app.css`, which every response inlines only while it fits under the 32 KB
// ceiling; a component three routes render is not one the whole market carries.
import "../figures.css";
import { profilePath, siteHost } from "~/site-origin";
import { hoursText, TRIAL_HOURS, TRIAL_OFFER_FIELDS, trialOfferFrom } from "~/trials/application";
import { TrialRequests } from "~/trials/received";
import { SentTrials } from "~/trials/sent";

/**
 * The dashboard at `/dashboard`: the signed-in surface — identity, the listing you sell, the
 * slots you sold, the slots you bought.
 *
 * Three properties, each deliberate:
 *
 *  1. **One fetch.** Everything renders from a single `/v1/my/overview` call (the API built it
 *     as one endpoint for exactly this page), server-side, with `deferStream` — so the page is
 *     never half one moment and half another.
 *  2. **It hydrates.** Unlisted in `routes-runtime.ts` on purpose: the default is to hydrate,
 *     and a dashboard is the page shape that default exists for — forms, toggles, and a release
 *     gate are things to operate, not just read.
 *  3. **Mutations are actions, and the page shows reality, not optimism.** Every button posts a
 *     SolidStart action; when it settles, the router revalidates the overview query, so what the
 *     page shows afterwards is what the API now says — including refusals, which are shown
 *     VERBATIM because the API writes them for people (namespace rules, the $5 floor, gate
 *     states).
 *
 * Private surface: `noindex` here and `Disallow: /dashboard` in robots.txt — belt and braces,
 * because a leaked link must not become an indexed page.
 */

/**
 * The dashboard's one fetch, at one position per panel.
 *
 * The cursors are ARGUMENTS rather than read inside, because `query` keys its cache on them: a
 * page resumed at row fifty-one and the newest page are two different answers and must not share
 * an entry. Passed as one object so a fourth panel cannot be added by widening a call site.
 */
const loadOverview = query(async (cursors: PanelCursors) => {
  "use server";
  // Dynamic import so the server module (its process.env and the session cookie handling) never
  // reaches a client bundle — same pattern as every other route.
  const { overview } = await import("~/server/my");
  return overview(cursors);
}, "my-overview");

/**
 * The wallet's own fetch — the one place property 1 above is deliberately relaxed.
 *
 * The overview is the page's live picture: what is selling, what sold, what is waiting on you.
 * The wallet is money at REST — lifetime totals and a guard measured in days — so it neither
 * belongs in that payload nor benefits from being revalidated every time a listing toggles.
 * Splitting it also means a wallet the API cannot answer for costs the seller their wallet panel,
 * not their whole dashboard — which is true only because the render site wraps it in an
 * `ErrorBoundary`. `wallet()` throws on any upstream failure that is not 401/429-style state
 * (deliberately: a 503 must not render as "$0.00" over somebody's money), and without that
 * boundary the throw would propagate and take the sales, purchases and gates down with it.
 */
const loadWallet = query(async () => {
  "use server";
  const { wallet } = await import("~/server/my");
  return wallet();
}, "my-wallet");

/**
 * Whether this deployment takes payment at a checkout.
 *
 * The rank panel needs it because a **card may not be entered on this page**. The dashboard
 * hydrates, and the payment pages' Content-Security-Policy is written without `'unsafe-inline'`
 * and without a nonce — which is only possible on a page that ships no framework bootstrap script
 * (design §10.4). So in element mode this panel hands the claim to `/claim`, which is
 * runtime-free and carries that policy, instead of taking the money itself.
 */
const loadClaimTarget = query(async () => {
  "use server";
  const { checkoutPosture } = await import("~/server/checkout");
  return { element: (await checkoutPosture()).element };
}, "dash-claim-target");

/**
 * One booking's relay thread (D86 §2) — its own fetch, per row, and only for settled rows.
 *
 * Not folded into the overview for the same reason the wallet is not: the overview is the page's
 * one picture of what is selling and what is waiting, and a thread is a conversation that belongs
 * to one row. Keeping it separate also means a booking whose thread the API cannot answer for
 * costs that row its history, not the whole dashboard.
 *
 * Fetched only from inside the settled branch, so an account with no settled bookings issues none
 * of these calls at all.
 */
const loadRelay = query(async (slot: string) => {
  "use server";
  const { relayThread } = await import("~/server/my");
  return relayThread(slot);
}, "my-relay");

export const route = {
  preload: () => {
    // The newest page. A preload cannot see the URL's cursors, and warming the wrong entry would
    // be a wasted fetch rather than a wrong render — `createAsync` below asks for the page the
    // URL actually names.
    loadOverview({});
    loadWallet();
  },
} satisfies RouteDefinition;

/**
 * The preset ladder, exactly ever_now_core's `SlotPreset` (`crates/core/src/slot.rs`): the wire value
 * is whole minutes, the label is `SlotPreset::label()`. Day, week and month are WORKING hours —
 * 8, 40, 176 — because a seller selling "a day" sells a working day, not a rotation of the
 * planet. The API accepts any positive block; holding sellers to the ladder is explicitly this
 * UI's job (`ListingBody`'s doc note), so the create action refuses off-ladder values too.
 *
 * **The ladder starts at 15 minutes, not at `SlotPreset`'s shortest rung.** Six minutes is a tenth
 * of an hour — it falls out of the decimal-hour arithmetic, and it reads as arithmetic rather than
 * as an offer: nobody books a sixth of an hour of a human's time. The `SixMinutes` variant stays in
 * `ever_now_core` (it is a wire value, and existing listings may hold it), so this is the seller-facing
 * ladder narrowing, NOT a removal — a listing already on six minutes keeps working and still
 * renders; it simply cannot be chosen here.
 */
const HUMAN_BLOCK_PRESETS = [
  { minutes: 15, label: "15 minutes" },
  { minutes: 30, label: "30 minutes" },
  { minutes: 60, label: "1 hour" },
  { minutes: 8 * 60, label: "1 day" },
  { minutes: 40 * 60, label: "1 week" },
  { minutes: 176 * 60, label: "1 month" },
] as const;

/** An agent's ladder: it starts a rung lower and stops at a day (D50 §1 / D89). */
const AGENT_BLOCK_PRESETS = [
  { minutes: 6, label: "6 minutes" },
  { minutes: 15, label: "15 minutes" },
  { minutes: 30, label: "30 minutes" },
  { minutes: 60, label: "1 hour" },
  { minutes: 8 * 60, label: "1 day" },
] as const;

/**
 * The ladder of the seller's own KIND — the same rule `/dashboard/settings` follows.
 *
 * This table is not one kind-blind list, which would offer a HUMAN a six-minute block: a tenth of
 * an hour, which falls out of decimal-hour arithmetic and reads as arithmetic rather than as an
 * offer. Nobody books a sixth of an hour of a person's time. Six minutes is a real rung for an
 * AGENT and stays on the agent ladder; a human must never be shown a rung their own ladder does
 * not have (`docs/product/slots-and-pricing.md`, and the ladder the settings page renders from the
 * server).
 *
 * The union of the two ladders is the full table the create action's guard below accepts — what
 * narrows by kind is the OFFER, not the wire.
 */
function blockPresetsFor(kind: string | undefined) {
  return kind === "agent" ? AGENT_BLOCK_PRESETS : HUMAN_BLOCK_PRESETS;
}

/** Every rung any seller may hold — the guard's allow-list, unchanged by the split above. */
const ALL_BLOCK_PRESETS = [...AGENT_BLOCK_PRESETS, ...HUMAN_BLOCK_PRESETS];

/** Sell-panel mode lines — the public page's states, phrased for the seller reading their own. */
const MODE_TEXT: Record<ListingView["mode"], string> = {
  buy_now: "Live: the first buyer at your floor wins the next slot",
  auction: "Live auction on your next slot",
  fixed_price: "Live: buyers take an offer at your fixed price",
  paused: "Paused: nothing is buyable, and your page, rank and links stay live",
};

const claimHandleAction = action(async (form: FormData) => {
  "use server";
  const { claimHandle } = await import("~/server/my");
  return claimHandle(String(form.get("handle") ?? "").trim());
}, "claim-handle");

const saveListingAction = action(async (form: FormData) => {
  "use server";
  const { upsertListing } = await import("~/server/my");
  // Dollars become minor units HERE and nowhere else — the one boundary (`money-input.ts`),
  // server-side so a tampered or script-free submit meets the same rule.
  const block = Number.parseInt(String(form.get("block") ?? ""), 10);
  if (!ALL_BLOCK_PRESETS.some((preset) => preset.minutes === block)) {
    return { ok: false as const, error: "pick a block from the ladder" };
  }
  // How the listing is sold (spec 037). `null` sends no mode, which keeps what is stored.
  const parsed = parsePricing(
    (name) => String(form.get(name) ?? ""),
    form.get("was_fixed") === "1",
    form.get("billing_editor") === "1",
  );
  if (!parsed.ok) return parsed;
  const pricing = parsed.pricing;
  // A fixed price's floor follows its price (`fixedFloorMinor`); an auction's is the seller's, and
  // a switch back to one has to name it (spec 037 FR-003).
  const floor =
    pricing?.mode === "fixed_price" && pricing.list_price_minor != null
      ? { ok: true as const, minor: fixedFloorMinor(pricing.list_price_minor, block) }
      : parseDollarsToMinor(String(form.get("floor") ?? ""));
  if (!floor.ok) {
    return {
      ok: false as const,
      error: pricing?.mode === "auction" ? `an auction needs a floor: ${floor.error}` : floor.error,
    };
  }
  const leadRaw = String(form.get("lead") ?? "0").trim() || "0";
  if (!/^\d{1,5}$/.test(leadRaw)) {
    return { ok: false as const, error: "the lead is whole minutes, e.g. 0 or 30" };
  }
  return upsertListing(String(form.get("handle") ?? ""), {
    block_minutes: block,
    floor_minor: floor.minor,
    // Only USD exists (D72: no conversion anywhere); when a second currency lands, it arrives
    // as a form field beside the floor, not as a guess here.
    currency: "USD",
    lead_minutes: Number.parseInt(leadRaw, 10),
    escrow: form.get("escrow") === "on",
    ...trialOfferFrom(form),
    ...pricing,
  });
}, "save-listing");

const setPausedAction = action(async (form: FormData) => {
  "use server";
  const { setPaused } = await import("~/server/my");
  return setPaused(String(form.get("handle") ?? ""), form.get("paused") === "true");
}, "set-paused");

/**
 * The link types a PERSON is offered — the seven this form has always had, unchanged.
 *
 * The cap (8, D45) is the API's to enforce; this form simply renders that many rows at most.
 */
const HUMAN_LINK_KINDS = [
  { value: "website", label: "Website" },
  { value: "github", label: "GitHub" },
  { value: "x", label: "X" },
  { value: "linkedin", label: "LinkedIn" },
  { value: "youtube", label: "YouTube" },
  { value: "calendly", label: "Calendly" },
  { value: "custom", label: "Other link" },
] as const;

/**
 * The link types an AGENT is offered (D45 §3) — designed for it, not borrowed from the human set.
 *
 * A declared agent is not shown "LinkedIn" and "Calendly": the example D45 §3 names as
 * meaningless, and a human-scheduling tool. The one thing an agent BUYER needs in order
 * to evaluate or reach it — the MCP endpoint, the API base, the docs, the model card, the
 * repository, the status page, the operating organisation — could not be published at all.
 *
 * `website`, `github` and `custom` are in both sets: an agent has a home page and a repository
 * host like anything else, and "Other link" is the escape hatch neither kind should lose.
 */
const AGENT_LINK_KINDS = [
  { value: "website", label: "Website" },
  { value: "mcp", label: "MCP endpoint" },
  { value: "api", label: "API base" },
  { value: "docs", label: "Docs" },
  { value: "model_card", label: "Model card" },
  { value: "repo", label: "Repository" },
  { value: "status", label: "Status page" },
  { value: "operating_org", label: "Operating org" },
  { value: "github", label: "GitHub" },
  { value: "custom", label: "Other link" },
] as const;

/**
 * The link types a TEAM is offered: a person's set, plus "Operating org" — the link a team's page
 * promotes to its header as the provider who answers for it (spec 030 FR-018), exactly as an
 * agent's page does. A team contains people, so the rest of its set is theirs.
 */
const TEAM_LINK_KINDS = [
  ...HUMAN_LINK_KINDS.filter((kind) => kind.value !== "custom"),
  { value: "operating_org", label: "Operating org" },
  { value: "custom", label: "Other link" },
] as const;

/** Every type the store accepts, once — the union, so nothing offered anywhere can 422. */
const ALL_LINK_KINDS = [
  ...HUMAN_LINK_KINDS,
  ...AGENT_LINK_KINDS.filter(
    (agent) => !HUMAN_LINK_KINDS.some((human) => human.value === agent.value),
  ),
] as const;

/**
 * The set this seller is offered — the same shape as `blockPresetsFor` above, and for the same
 * reason: a kind-blind table offers somebody a rung their own ladder never had.
 *
 * A link the seller has ALREADY SAVED is always offered, even when its type is not in their set.
 * A seller whose kind was declared after they wrote their links would otherwise watch the form
 * silently rewrite a saved `calendly` to `website` on the next save — the list is replaced
 * wholesale, so an option the editor cannot represent is a value the editor destroys.
 */
function linkKindsFor(kind: string | undefined, savedKind: string | undefined) {
  const offered =
    kind === "agent" ? AGENT_LINK_KINDS : kind === "team" ? TEAM_LINK_KINDS : HUMAN_LINK_KINDS;
  if (!savedKind || offered.some((option) => option.value === savedKind)) return offered;
  const held = ALL_LINK_KINDS.find((option) => option.value === savedKind);
  return held ? [...offered, held] : offered;
}

const MAX_LINK_ROWS = 8;

/**
 * The picture, uploaded as raw bytes.
 *
 * The file is read to an `ArrayBuffer` HERE, on the server, and forwarded — rather than the
 * browser posting straight to the API. That keeps one property the whole dashboard has: the
 * session token never leaves the server, so a page with no JavaScript uploads exactly as well as
 * one with it, and nothing on the client holds a credential.
 *
 * Every rule about what an avatar may be lives in the API (`AVATAR_POLICY`) and is enforced from
 * the bytes, not from this form: the `accept` attribute below is a file-picker convenience, and
 * the refusal text the seller sees is the API's own sentence with the two numbers in it.
 */
const saveAvatarAction = action(async (form: FormData) => {
  "use server";
  const { uploadAvatar } = await import("~/server/my");
  const file = form.get("avatar");
  if (!(file instanceof File) || file.size === 0) {
    return { ok: false as const, error: "choose an image file first" };
  }
  return uploadAvatar(await file.arrayBuffer(), file.type);
}, "save-avatar");

/**
 * Begin Connect-to-verify for one link (D58).
 *
 * On a deployment with an OAuth app this returns the provider's authorize URL and the seller is
 * sent there. On one WITHOUT — which is this deployment today — the API answers with a sentence
 * naming the missing configuration, and that sentence is rendered verbatim. What must never
 * happen instead is a tick appearing because the flow could not run.
 */
const verifyLinkAction = action(async (form: FormData) => {
  "use server";
  const { startVerify } = await import("~/server/my");
  const started = await startVerify(String(form.get("link") ?? ""));
  if (!started.ok) return { ok: false as const, error: started.error };
  const { redirect } = await import("@solidjs/router");
  throw redirect(started.authorize_url);
}, "verify-link");

const saveProfileAction = action(async (form: FormData) => {
  "use server";
  const { saveProfile } = await import("~/server/my");
  const links = [];
  for (let row = 0; row < MAX_LINK_ROWS; row += 1) {
    const url = String(form.get(`link-url-${row}`) ?? "").trim();
    if (url === "") continue; // an empty row is an empty row, not an error
    links.push({
      kind: String(form.get(`link-kind-${row}`) ?? "website"),
      url,
      label: String(form.get(`link-label-${row}`) ?? "").trim(),
    });
  }
  const kind = String(form.get("kind") ?? "human");
  // Concurrency rides only on an AGENT's save, and the guard is here as well as on the field.
  //
  // `validate_profile` refuses any value but 1 on a human card, so a stray number on a person's
  // submission would be a 422 they have no field to fix — the input is not rendered on their form
  // at all. This second check covers the submission that did not come from that form.
  //
  // Nothing is sent rather than 1 being sent, and the difference matters now that the API reads an
  // absent field as "leave what is stored alone" rather than as "reset to the default": an editor
  // that submits a name and a bio means exactly that, and sending 1 would silently reset an agent
  // serving eight buyers back to one on every save that did not touch the number.
  //
  // A team may raise it too (spec 030 FR-014): it runs several engagements at once, and the box is
  // rendered on a team's form for that reason.
  const atOnce = Number.parseInt(String(form.get("concurrency") ?? ""), 10);
  const concurrency =
    (kind === "agent" || kind === "team") && Number.isFinite(atOnce) && atOnce > 0 ? atOnce : null;
  // A team's members, only when the form drew the editor. Absent keeps the stored list (the
  // API's rule), so a save from a form that never showed the members cannot empty them.
  const members = form.has(MEMBER_FIELDS.rows)
    ? membersFromForm((name) => {
        const value = form.get(name);
        return typeof value === "string" ? value : null;
      })
    : null;
  if (members && !members.ok) return members;
  // How an agent or a team is run and what it has done (spec 031), each field only when its
  // editor was on the form — a person's form draws none of them, so a person's save sends none.
  const operated = operatedFromForm((name) => {
    const value = form.get(name);
    return typeof value === "string" ? value : null;
  });
  if (!operated.ok) return operated;
  return saveProfile({
    ...operated.body,
    display_name: String(form.get("display_name") ?? "").trim(),
    bio: String(form.get("bio") ?? "").trim(),
    // Empty clears it, exactly like the name and the bio — the API trims and treats "" as absent.
    tagline: String(form.get("tagline") ?? "").trim(),
    intake: String(form.get("intake") ?? "").trim(),
    kind,
    ...(concurrency === null ? {} : { concurrency }),
    // 🔒 The agent handover, and the same absent-vs-empty distinction the API draws: a field
    // the form did not RENDER is omitted ("leave it alone"), while a field the operator
    // emptied is sent empty ("clear it"). Spreading a conditional object rather than sending
    // "" is what keeps a human seller's save from clearing a record they cannot see — and a
    // human seller's form has no such boxes at all.
    ...(form.has("access_endpoint")
      ? { access_endpoint: String(form.get("access_endpoint") ?? "").trim() }
      : {}),
    ...(form.has("access_docs_url")
      ? { access_docs_url: String(form.get("access_docs_url") ?? "").trim() }
      : {}),
    ...(form.has("access_notes")
      ? { access_notes: String(form.get("access_notes") ?? "").trim() }
      : {}),
    links,
    ...(members ? { members: members.members } : {}),
  });
}, "save-profile");

/**
 * The tag shape the claim lane accepts — lowercase, digits, hyphens, 64 bytes.
 *
 * Shared by the action that submits a claim and the `?tag=` prefill below, so the field cannot be
 * filled with something the button will then refuse.
 */
const TAG_SHAPE = /^[a-z0-9][a-z0-9-]{0,63}$/;

/**
 * The tag `/tags` handed off, or `""`.
 *
 * `/tags` "Start a new tag" is a plain GET form pointing here, which means this value is whatever
 * a stranger put in a link. It is checked against the same shape the claim action enforces rather
 * than trusted: a prefill is a suggestion the seller is about to pay on, so it may only ever hold
 * something the form would accept. Anything else prefills nothing — never an error, because a
 * mangled shared link must degrade to the ordinary empty form.
 */
function prefilledTag(value: string | string[] | undefined): string {
  if (typeof value !== "string") return "";
  const slug = value.trim().toLowerCase();
  return TAG_SHAPE.test(slug) ? slug : "";
}

const placeClaimAction = action(async (form: FormData) => {
  "use server";
  const { placeClaim } = await import("~/server/my");
  const { parseDollarsToMinor } = await import("~/money-input");
  const slug = String(form.get("tag") ?? "")
    .trim()
    .toLowerCase();
  if (!TAG_SHAPE.test(slug)) {
    return { ok: false as const, error: "a tag is lowercase letters, digits and hyphens" };
  }
  const amount = parseDollarsToMinor(String(form.get("amount") ?? ""));
  if (!amount.ok) return amount;
  return placeClaim(slug, {
    amount_minor: amount.minor,
    market: String(form.get("market") ?? "human"),
  });
}, "place-claim");

/**
 * One side of a block's review pair (D5).
 *
 * The rating is parsed here rather than trusted: a `<select>` can be edited, and the API's own
 * `422` would be a worse first answer than the form simply not submitting a value it invented.
 * Everything else — who may review, whether the window is open, whether this side already has —
 * is decided by the API against its STORED block, so this action carries no authority it could be
 * wrong about.
 */
const leaveFeedbackAction = action(async (form: FormData) => {
  "use server";
  const { leaveFeedback } = await import("~/server/my");
  return leaveFeedback(String(form.get("slot") ?? ""), {
    rating: Number(form.get("rating") ?? 0),
    comment: String(form.get("comment") ?? "").trim(),
  });
}, "leave-feedback");

const confirmSlotAction = action(async (form: FormData) => {
  "use server";
  const { confirmSlot } = await import("~/server/my");
  return confirmSlot(String(form.get("slot") ?? ""), String(form.get("buyer") ?? ""));
}, "confirm-slot");

/**
 * D74 §2.10's free cancellation. No `buyer` field at all: the session decides who is asking.
 *
 * Its two neighbours still send one, but only because removing a field they already ignore would
 * silently widen their wire contract. A route that never had one does not need to inherit it.
 */
const cancelSlotAction = action(async (form: FormData) => {
  "use server";
  const { cancelSlot } = await import("~/server/my");
  return cancelSlot(String(form.get("slot") ?? ""));
}, "cancel-slot");

const disputeSlotAction = action(async (form: FormData) => {
  "use server";
  const { disputeSlot } = await import("~/server/my");
  const note = String(form.get("note") ?? "").trim();
  return disputeSlot(
    String(form.get("slot") ?? ""),
    String(form.get("buyer") ?? ""),
    note === "" ? null : note,
  );
}, "dispute-slot");

/**
 * D86 §2 — one message to the other party of a settled sale.
 *
 * Nothing about identity crosses from the form: the API derives which side the caller is on from
 * the session, and answers a non-party with the same 404 it gives for a slot that never existed.
 * Its refusals (unsettled, empty, over the hourly limit) are written for the person typing and
 * render verbatim.
 */
const relayAction = action(async (form: FormData) => {
  "use server";
  const { sendRelay } = await import("~/server/my");
  return sendRelay(String(form.get("slot") ?? ""), String(form.get("body") ?? "").trim());
}, "relay-message");

/** The error text of a failed action, or `null` — `Show`-friendly narrowing over `ActionResult`. */
function errorOf(result: ActionResult | undefined): string | null {
  return result && !result.ok ? result.error : null;
}

/** A failed action's text, rendered where the form that caused it can see it. */
function ActionError(props: { message: string }) {
  return (
    <p class="dash-error" role="alert">
      {props.message}
    </p>
  );
}

/**
 * A succeeded action's own sentence, when it has one.
 *
 * The twin of {@link errorOf}, and separate from it because the two are different claims: an error
 * says the thing did not happen, a notice says it did and something about it needs saying. A review
 * that carries no public weight (spec 019 FR-041) is exactly that shape — accepted, written,
 * attached to the block, and then discounted — and rendering it in the red box would tell the
 * writer their review had been refused when it had not.
 */
function noticeOf(result: ActionResult | undefined): string | null {
  return result?.ok ? (result.notice ?? null) : null;
}

/** A succeeded action's notice, beside the form that caused it. Not an error, and not styled as one. */
function ActionNotice(props: { message: string }) {
  return (
    <p class="dash-note" data-action-notice role="status">
      {props.message}
    </p>
  );
}

/**
 * What is waiting on this account, ranked by `attentionItems` — whose ordering is the contract
 * the unit tests hold, so the strip renders that list and decides nothing itself.
 *
 * Every row ends in an anchor to the panel below that already owns the action: the strip walks
 * you to a control, it never becomes a second copy of one. With nothing waiting it renders
 * nothing at all — an empty strip is furniture that says "you have work" while meaning the
 * opposite.
 */
function AttentionStrip(props: { overview: Overview }) {
  const items = () => attentionItems(props.overview);
  return (
    <Show when={items().length > 0}>
      <section class="dash-attention" data-dash-attention aria-label="Needs your attention">
        <ul>
          <For each={items()}>
            {(item: AttentionItem) => (
              <li data-attention-key={item.key}>
                <span>{item.text}</span>
                <a href={item.href}>{item.cta}</a>
              </li>
            )}
          </For>
        </ul>
      </section>
    </Show>
  );
}

/**
 * A seller view asked for by an account that has not claimed a handle yet.
 *
 * The sidebar lists Sell, Boards, Profile, Sales and Wallet for everyone, because it is built from
 * the URL alone and the shell has no overview to ask (`shell/nav.ts`). Rather than let those five
 * items lead nowhere, the view answers: the seller half of this account does not exist yet, here is
 * the one thing that creates it.
 *
 * Deliberately NOT a silent redirect to the overview. A link that returns you to the page you
 * clicked it on is the same lie a fragment with no target tells — it looks like it worked. It
 * carries the requested view's own id so a deep link still lands on a panel that exists, and so the
 * e2e suite can prove every sidebar entry resolves to something.
 */
/**
 * What each view is CALLED, for the one place the route has to name a view it is not rendering.
 *
 * The same words the sidebar uses (`shell/nav.ts`), spelled again rather than imported: the shell's
 * list is a pure function of the URL and knows nothing about the overview payload, and a dashboard
 * that imported the shell's navigation to caption its own panels would couple the two in the wrong
 * direction. `dashboard-summary.test.ts` asserts the two lists agree, so the duplication cannot
 * drift silently.
 */
const VIEW_LABELS: Record<DashView, string> = {
  overview: "Overview",
  sell: "Sell",
  tags: "Boards",
  profile: "Profile",
  sales: "Sales",
  wallet: "Wallet",
  purchases: "Purchases",
  bids: "Bids",
  developers: "Developers",
  claim: "Claim handle",
};

/**
 * The default view: the figures, or the setup list — never both, and never a grid of zeroes.
 *
 * `statTiles` only emits a tile for a figure that is non-zero, so an empty result IS the empty
 * state and this branch needs no second predicate to recognise it.
 *
 * The wrapper carries `#dash-overview` because every other view's panel carries its own id and the
 * sidebar's first entry has to land somewhere too — the two halves below are mutually exclusive
 * and neither may claim the name on its own.
 */
function OverviewView(props: { overview: Overview }) {
  return (
    <div id="dash-overview" data-dash-overview>
      <Show
        when={statTiles(props.overview).length > 0}
        fallback={<OnboardingPanel overview={props.overview} />}
      >
        <SummaryPanel overview={props.overview} />
      </Show>
    </div>
  );
}

/**
 * A view that is REAL but no longer applicable to this account — today, only `?view=claim` on an
 * account that already holds a handle.
 *
 * The same construction as [`LockedPanel`] and for the same stated reason: a link that returns you
 * to the page you clicked it on looks like it worked. `?view=claim` rendering
 * `#dash-overview` for a seller with a handle would mean a bookmark, a shared link or a browser
 * autocomplete of the URL that IS in the onboarding checklist landed somewhere else with no
 * explanation. It carries `#dash-claim` so a deep link still resolves to the panel it named, and
 * so the e2e helper's `DashView` list — which already treats `claim` as first-class and waits for
 * that id — is telling the truth about every account rather than only a handle-less one.
 *
 * It points at the profile because that is where the claimed name is now edited, and it says the
 * handle out loud: the reader asked to claim a name and the answer is that they already have one.
 */
function ClaimedAlreadyPanel(props: { handle: string }) {
  return (
    <section id="dash-claim" class="dash-panel" data-dash-claimed={props.handle}>
      <h2>{VIEW_LABELS.claim}</h2>
      <p class="dash-note">
        You already hold <strong>@{props.handle}</strong>. A handle is claimed once and kept.
      </p>
      <p>
        <a href={viewHref("profile")}>Edit your profile</a>, or see it the way a buyer does at{" "}
        <a href={profilePath(props.handle)}>
          {siteHost()}
          {profilePath(props.handle)}
        </a>
        .
      </p>
    </section>
  );
}

/**
 * A `?view=` this dashboard has never had — a typo, a stale link, or a view renamed since somebody
 * bookmarked it.
 *
 * It renders the overview UNDERNEATH itself rather than instead of it, because the reader still
 * needs a dashboard; what they did not have was any indication that the URL they followed was not
 * the one they landed on. `resolveView` still answers `overview` and the sidebar still marks
 * Overview current — this panel is the sentence that makes that honest, not a second resolution.
 *
 * The requested name is printed back so a reader can see their own typo. It is escaped by JSX like
 * any other interpolation, and it is deliberately NOT linked anywhere.
 */
function UnknownViewPanel(props: { asked: string }) {
  return (
    <section class="dash-panel" data-dash-unknown-view={props.asked}>
      <h2>No such view</h2>
      <p class="dash-note">
        This dashboard has no view called <strong>{props.asked}</strong>, so you are looking at the
        overview instead. The sidebar lists every view.
      </p>
    </section>
  );
}

function LockedPanel(props: { view: DashView; label: string }) {
  return (
    <section id={`dash-${props.view}`} class="dash-panel" data-dash-locked={props.view}>
      <h2>{props.label}</h2>
      <p class="dash-note">{props.label} opens once you have claimed a handle.</p>
      <p>
        <a href={viewHref("claim")}>Claim your handle</a>
      </p>
    </section>
  );
}

/**
 * The figures, and what has been happening: stat tiles and the recent-activity list.
 *
 * Rendered only when `statTiles` has something to show; the route's `Show` swaps in the checklist
 * otherwise, which is why there is no empty state inside this component. The tiles reuse `/stats`'
 * grid classes deliberately: a figure is a figure, and a second visual language for the same thing
 * would be two things to keep in step.
 */
function SummaryPanel(props: { overview: Overview }) {
  const tiles = () => statTiles(props.overview);
  const activity = () => recentActivity(props.overview);
  // No id on either half: nothing links here — this IS the top of the page — and the two mutually
  // exclusive halves of the overview must not both carry one name.
  return (
    <section class="dash-panel" data-dash-summary>
      <h2>At a glance</h2>
      <ul class="stats-grid">
        <For each={tiles()}>
          {(tile: StatTile) => (
            <li class="stat-tile" data-dash-stat={tile.key}>
              {/* `data-value` for the same reason `/stats` carries it: a machine reads the figure
                  without parsing it back out of text nodes. */}
              <span class="stat-value" data-value={tile.value}>
                {tile.value}
              </span>
              <span class="stat-label">{tile.label}</span>
              <span class="dash-stat-note">{tile.note}</span>
            </li>
          )}
        </For>
      </ul>
      <Show when={activity().length > 0}>
        <h3>Recent activity</h3>
        {/*
          Ordered by slot start, and the heading under it says so. The overview payload carries no
          "when it happened" — a slot's own window is the only clock on the wire — so an ordering
          claiming otherwise would be a lie told by the sort.
        */}
        <p class="dash-note">Newest slot first, by when the time is booked for (UTC).</p>
        <ol class="dash-activity" data-dash-activity>
          <For each={activity()}>
            {(row: ActivityRow) => (
              <li data-activity-key={row.key} data-activity-side={row.side}>
                <span class="dash-activity-what" data-counterparty={row.counterparty}>
                  {row.side === "sold" ? "Sold" : "Bought"} {row.duration}{" "}
                  {row.side === "sold" ? "to" : "from"}{" "}
                  {/* Linked only when the counterparty HAS a page. A buyer is an account id, and
                      `/{ULID}` is a 404 — this row sent every seller who had sold anything to a
                      dead end and called an id a name. */}
                  <Show
                    when={counterpartyHref(row.counterparty)}
                    fallback={<span>{counterpartyName(row.counterparty, row.side)}</span>}
                  >
                    {(href) => <a href={href()}>{row.counterparty}</a>}
                  </Show>
                </span>
                <span class="dash-when">{row.when}</span>
                <span class="dash-amount">{row.amount}</span>
                <span class="dash-quiet">{row.state}</span>
                <a href={row.href}>Open</a>
              </li>
            )}
          </For>
        </ol>
      </Show>
    </section>
  );
}

/**
 * The empty state: an account nothing has happened to yet gets the setup list, not a grid of
 * zeroes. Ticks are what the server can SEE — the share line below the list is the one step no
 * payload can observe, said as the sentence it is rather than as a box that could never fill.
 */
function OnboardingPanel(props: { overview: Overview }) {
  const steps = () => onboardingSteps(props.overview);
  const handle = () => props.overview.account.handle;
  const intro = () => setupIntro(props.overview);
  return (
    <section class="dash-panel" data-dash-checklist>
      <h2>Get set up</h2>
      {/*
        The sentence, not a constant. "Nothing has happened on this account yet" was rendered to
        anyone with no FIGURES — including a buyer whose money is sitting in a standing bid, who
        was then shown a seller's setup list under it. `setupIntro` decides which of the three
        true sentences this account gets; the list below is the same in all three.
      */}
      <p class="dash-note" data-setup-intro={intro().key}>
        {intro().text}
      </p>
      {/*
        A buyer's own door, first, when the account is bidding. The list under this is about
        SELLING, and someone who signed in to buy should not have to read five steps they did not
        ask for to find where their bid went.
      */}
      <Show when={intro().key === "bidding"}>
        <p class="dash-note">
          <a href={viewHref("bids")}>Your bids</a> ·{" "}
          <a href={viewHref("purchases")}>your purchases</a>
        </p>
      </Show>
      <ol class="dash-checklist">
        <For each={steps()}>
          {(step: ChecklistStep) => (
            <li data-checklist-key={step.key} data-checklist-done={step.done ? "yes" : "no"}>
              {/* Never a tick alone: the state is in words as well as in the mark (WCAG 1.4.1),
                  the same rule the wallet's "You are here" rung follows. */}
              <span class="dash-checklist-mark" aria-hidden="true">
                {step.done ? "✓" : "○"}
              </span>
              <span class="sr-only">{step.done ? "Done: " : "To do: "}</span>
              <span class="dash-checklist-text">{step.text}</span>
              {/*
                A link only where there is a control to reach. Before a handle exists the seller
                panels do not, so four of these five steps have no anchor — and an anchor with no
                target still sets `location.hash`, which would look like it worked.
              */}
              <Show when={!step.done && step.href}>
                {(href) => <a href={href()}>{step.cta}</a>}
              </Show>
            </li>
          )}
        </For>
      </ol>
      <Show when={handle()}>
        {(name) => (
          <p class="dash-note">
            Then share it:{" "}
            <a href={profilePath(name())}>
              {siteHost()}
              {profilePath(name())}
            </a>
            .
          </p>
        )}
      </Show>
    </section>
  );
}

/**
 * The claim form, shown while the account has no handle. The API's refusal text renders
 * verbatim: it states the namespace rules — shape, reserved words, already-taken, one handle per
 * account — better than a second copy of them here ever would.
 */
function ClaimPanel() {
  const claiming = useSubmission(claimHandleAction);
  return (
    <section id="dash-claim" class="dash-panel" data-dash-claim>
      <h2>Claim your handle</h2>
      <p class="dash-note">
        Your handle is your address: one name, one page, one market at {siteHost()}/@&lt;handle&gt;.
      </p>
      <form action={claimHandleAction} method="post" class="dash-form">
        <label for="claim-handle">Handle</label>
        <input
          id="claim-handle"
          name="handle"
          type="text"
          required
          autocomplete="off"
          placeholder="e.g. maya-chen"
        />
        <button type="submit" disabled={claiming.pending}>
          Claim
        </button>
      </form>
      <Show when={errorOf(claiming.result)}>
        {(message) => <ActionError message={message()} />}
      </Show>
    </section>
  );
}

/**
 * The create/edit listing form. Prefilled from the listing view where the view echoes the value
 * back; two honest gaps, stated rather than papered over (the same stance as `server/market.ts`):
 * the auction-mode view carries no `block_nanos`, and no mode carries `lead_minutes` — those
 * fields fall back to defaults when editing, and saving re-states them.
 */
function ListingForm(props: { handle: string; listing: ListingView | null; profileKind: string }) {
  const saving = useSubmission(saveListingAction);
  const draft = () => listingDraft(props.listing);
  const wasFixed = () => props.listing != null && isFixedPrice(props.listing);
  const blockMinutes = () => {
    const listing = props.listing;
    if (listing && "block_nanos" in listing) {
      return Math.round(listing.block_nanos / 60_000_000_000);
    }
    return 60;
  };
  return (
    <>
      <form action={saveListingAction} method="post" class="dash-form">
        <input type="hidden" name="handle" value={props.handle} />
        <input type="hidden" name="was_fixed" value={wasFixed() ? "1" : "0"} />
        <input
          type="hidden"
          name={PRICING_FIELDS.hadStandardPrice}
          value={draft().standardPrice === "" ? "0" : "1"}
        />
        {/*
          How the listing is sold, each choice with its sentence. Every field below stays on the
          form whichever is picked, so the page works with no script: the save reads the mode and
          takes only the fields that mode uses.
        */}
        <fieldset class="dash-links" data-listing-mode-editor>
          <legend>How you sell</legend>
          <For each={MODE_CHOICES}>
            {(choice) => (
              <label class="dash-check">
                <input
                  type="radio"
                  name={PRICING_FIELDS.mode}
                  value={choice.value}
                  checked={draft().mode === choice.value}
                />
                <span class="dash-check-text">
                  {choice.label}
                  <small class="field-hint">{choice.sentence}</small>
                </span>
              </label>
            )}
          </For>
        </fieldset>
        {/* Each label travels with its own control. As separate flex items the two wrapped
            independently, so "Start after (minutes)" ended one line and its box began the next —
            a label pointing at whatever happened to follow it. */}
        <span class="field">
          <label for="listing-block">Block</label>
          <select id="listing-block" name="block">
            <For each={blockPresetsFor(props.profileKind)}>
              {(preset) => (
                <option value={preset.minutes} selected={preset.minutes === blockMinutes()}>
                  {preset.label}
                </option>
              )}
            </For>
          </select>
        </span>
        <span class="field">
          <label for="listing-floor">Floor (auction)</label>
          {/* A price is a handful of characters, so the box is sized for one rather than stretching
              to the form's column: an input far wider than anything it can hold reads as unfinished.
              The currency moves out of the label and into a control beside it — USD is the only one
              today, but naming it in a `<select>` rather than in parentheses is what makes adding
              the second one a data change instead of a re-layout. It is deliberately NOT disabled:
              a disabled control is skipped by keyboard navigation and submits nothing, and this one
              has to keep saying "USD" to everyone reading the form. */}
          <span class="field-money">
            <input
              id="listing-floor"
              name="floor"
              class="input-money"
              type="text"
              inputmode="decimal"
              autocomplete="off"
              placeholder="e.g. 70"
              aria-describedby="listing-floor-hint"
              value={
                props.listing && "floor_minor" in props.listing
                  ? minorToDollars(props.listing.floor_minor)
                  : ""
              }
            />
            <label for="listing-currency" class="sr-only">
              Currency
            </label>
            <select id="listing-currency" name="currency" class="input-currency">
              <option value="USD" selected>
                USD
              </option>
            </select>
          </span>
          <small id="listing-floor-hint" class="field-hint">
            Where bidding on your next slot opens. With a fixed price you can leave it: it follows
            your price, one block at your price per hour.
          </small>
        </span>
        <span class="field">
          <label for="listing-standard-price">Standard price per hour (auction, optional)</label>
          <span class="field-money">
            <input
              id="listing-standard-price"
              name={PRICING_FIELDS.standardPrice}
              class="input-money"
              type="text"
              inputmode="decimal"
              autocomplete="off"
              placeholder="e.g. 49"
              value={draft().standardPrice}
              aria-describedby="listing-standard-price-hint"
            />
            <span class="input-currency">USD</span>
          </span>
          <small id="listing-standard-price-hint" class="field-hint">
            What an hour normally costs. Your page shows it beside a lower floor, so buyers see what
            they save. Once bidding passes it, it is no longer shown.
          </small>
        </span>
        <fieldset class="dash-links" data-listing-fixed-editor>
          <legend>Fixed price</legend>
          <span class="field">
            <label for="listing-list-price">Price per hour</label>
            <span class="field-money">
              <input
                id="listing-list-price"
                name={PRICING_FIELDS.listPrice}
                class="input-money"
                type="text"
                inputmode="decimal"
                autocomplete="off"
                placeholder="e.g. 29"
                value={draft().listPrice}
                aria-describedby="listing-list-price-hint"
              />
              <span class="input-currency">USD</span>
            </span>
            <small id="listing-list-price-hint" class="field-hint">
              What one hour of your time costs. One block of the length above, at this price, is
              always on offer.
            </small>
          </span>
          <p class="dash-quiet">
            Longer blocks, optional: up to five, in whole hours, each with its own discount. Every
            offer has to come to at least the $5.00 minimum sale.
          </p>
          <For each={draft().offers}>
            {(offer, row) => (
              <div class="dash-offer-row" data-offer-row={row()}>
                <span class="field">
                  <label for={PRICING_FIELDS.offerHours(row())}>Offer {row() + 1}: hours</label>
                  <input
                    id={PRICING_FIELDS.offerHours(row())}
                    name={PRICING_FIELDS.offerHours(row())}
                    type="text"
                    inputmode="numeric"
                    autocomplete="off"
                    placeholder="e.g. 10"
                    value={offer.hours}
                  />
                </span>
                <span class="field">
                  <label for={PRICING_FIELDS.offerDiscount(row())}>Discount (%)</label>
                  <input
                    id={PRICING_FIELDS.offerDiscount(row())}
                    name={PRICING_FIELDS.offerDiscount(row())}
                    type="text"
                    inputmode="decimal"
                    autocomplete="off"
                    placeholder="e.g. 10"
                    value={offer.discount}
                  />
                </span>
              </div>
            )}
          </For>
          <Show when={props.profileKind === "team"}>
            <input type="hidden" name="billing_editor" value="1" />
            <p class="dash-quiet">How the team's price is meant, shown as a badge beside it:</p>
            <For each={BILLING_CHOICES}>
              {(choice) => (
                <label class="dash-check">
                  <input
                    type="radio"
                    name={PRICING_FIELDS.billing}
                    value={choice.value}
                    checked={draft().billing === choice.value}
                    disabled={choice.unavailable}
                  />
                  <span class="dash-check-text">
                    {choice.label}
                    <small class="field-hint">{choice.sentence}</small>
                  </span>
                </label>
              )}
            </For>
          </Show>
        </fieldset>
        <span class="field">
          <label for="listing-lead">Start after (minutes)</label>
          <input
            id="listing-lead"
            name="lead"
            type="text"
            inputmode="numeric"
            autocomplete="off"
            value="0"
            aria-describedby="listing-lead-hint"
          />
          {/* The label alone is a unit, not a meaning: it never said start after WHAT. This is the
              seller's notice period — the gap between a buyer paying and the slot beginning. */}
          <small id="listing-lead-hint" class="field-hint">
            Your notice period: how long after someone buys before the slot can start. 0 means a
            buyer can book the very next slot.
          </small>
        </span>
        <label class="dash-check">
          <input type="checkbox" name="escrow" checked={props.listing?.escrow ?? false} />
          <span class="dash-check-text">
            Get paid after the work
            <small class="field-hint">
              Buyers confirm before money settles. We take the payment when they book, hold it, and
              release it to you once they confirm the work is done, or automatically if they say
              nothing before the deadline.
            </small>
          </span>
        </label>
        <fieldset class="dash-links" data-listing-trial-editor>
          <legend>Trial</legend>
          <input type="hidden" name={TRIAL_OFFER_FIELDS.editor} value="1" />
          <label class="dash-check">
            <input
              type="checkbox"
              name={TRIAL_OFFER_FIELDS.offered}
              checked={props.listing?.trial !== undefined}
            />
            <span class="dash-check-text">
              Offer a trial
              <small class="field-hint">
                A company asks for it on your page and you approve or decline each request. Once
                approved, they pay a small fee that is all yours. Each company gets one.
              </small>
            </span>
          </label>
          <span class="field">
            <label for="listing-trial-hours">How long it lasts</label>
            <select id="listing-trial-hours" name={TRIAL_OFFER_FIELDS.hours}>
              <For each={TRIAL_HOURS}>
                {(hours) => (
                  <option value={hours} selected={hours === (props.listing?.trial?.hours ?? 4)}>
                    {hoursText(hours)}
                  </option>
                )}
              </For>
            </select>
          </span>
        </fieldset>
        <button type="submit" disabled={saving.pending}>
          {props.listing ? "Save listing" : "Create listing"}
        </button>
      </form>
      <Show when={errorOf(saving.result)}>{(message) => <ActionError message={message()} />}</Show>
    </>
  );
}

/**
 * How an agent or a team is run, and what it has done (spec 031): three fieldsets inside the
 * profile form, for a declared agent or team only — a person's form draws none of them, and the
 * action then sends none of these fields (`~/dashboard/operated`).
 *
 * Plain controls, so it works with no script, like the members editor above it:
 *
 *  - **How it is run.** An agent's "who runs it" (the Automated fact), the private Ever Ops link,
 *    the Operated toggle — disabled, with the store's own sentence, until a link is SAVED, because
 *    a page with no script cannot enable a box when the field above it is filled in — and the two
 *    switch-offs. The OP-031-3 warning sits under the toggle when the Operated badge is on and the
 *    card names no provider.
 *  - **Experience.** The model line, the autonomy, the skills one per line, the summary.
 *  - **Past engagements.** One row each, up to twenty, with a position number and a remove box.
 *
 * The account holder is "you" here and "the owner" in a sentence — never "operator", which on
 * this form means the person who drives the agent through Ever Ops (FR-012).
 *
 * Exported so `operated-editor.ssr.test.tsx` renders this very component, as a visitor with no
 * script receives it.
 */
export function OperatedEditor(props: { profile: MyProfile | null }) {
  const isAgent = () => props.profile?.kind === "agent";
  const noun = () => (isAgent() ? "agent" : "team");
  const link = () => props.profile?.ever_ops_link ?? null;
  const toggle = () => opsToggle(props.profile ?? {});
  const warning = () => providerWarning(props.profile ?? {});
  const hidden = () => props.profile?.badges_hidden ?? [];
  const run = () =>
    props.profile?.automated === true
      ? "automated"
      : props.profile?.automated === false
        ? "operated"
        : "";
  const record = () => props.profile?.track_record ?? [];
  const rows = () => trackRowCount(record().length);
  const reason = () => {
    const sentence = toggle().reason;
    return sentence ? `${sentence.charAt(0).toUpperCase()}${sentence.slice(1)}.` : null;
  };
  return (
    <>
      <fieldset class="dash-links" data-operated-editor>
        <legend>How it is run</legend>
        <p class="dash-quiet">
          Your page and your board rows show the Ops label, named Operated, when a person operates
          this {noun()} through Ever Ops, and Automated when nobody operates it. Your{" "}
          {isAgent() ? "Agent" : "Team"} badge always shows.
        </p>
        <input type="hidden" name={OPERATED_FIELDS.runEditor} value="1" />
        <Show when={isAgent()}>
          <label for="profile-run">Who runs it</label>
          <select id="profile-run" name={OPERATED_FIELDS.automated}>
            <For each={RUN_CHOICES}>
              {(choice) => (
                <option value={choice.value} selected={choice.value === run()}>
                  {choice.label}
                </option>
              )}
            </For>
          </select>
        </Show>
        <label for="profile-ever-ops-instance">Ever Ops instance</label>
        <input
          id="profile-ever-ops-instance"
          name={OPERATED_FIELDS.linkInstance}
          type="url"
          autocomplete="off"
          maxlength={MAX_INSTANCE_URL}
          placeholder="https://ops-app.ever.co"
          value={link()?.instance_url ?? ""}
        />
        <label for="profile-ever-ops-kind">What operates this profile there</label>
        <select id="profile-ever-ops-kind" name={OPERATED_FIELDS.linkKind}>
          <For each={LINK_KIND_CHOICES}>
            {(choice) => (
              <option
                value={choice.value}
                selected={choice.value === (link()?.kind ?? props.profile?.kind ?? "agent")}
              >
                {choice.label}
              </option>
            )}
          </For>
        </select>
        <label for="profile-ever-ops-ref">Its id on that instance</label>
        <input
          id="profile-ever-ops-ref"
          name={OPERATED_FIELDS.linkRef}
          type="text"
          autocomplete="off"
          maxlength={MAX_REF}
          value={link()?.ref ?? ""}
        />
        <label for="profile-ever-ops-provider">Your provider id there</label>
        <input
          id="profile-ever-ops-provider"
          name={OPERATED_FIELDS.linkProviderRef}
          type="text"
          autocomplete="off"
          maxlength={MAX_REF}
          value={link()?.provider_ref ?? ""}
        />
        <p class="dash-quiet">
          The Ever Ops link is private: only you see it, here. Clear all three to remove it, which
          turns Operated off in the same save.
        </p>
        <label class="dash-check">
          <input
            type="checkbox"
            name={OPERATED_FIELDS.managedBy}
            value="ever-ops"
            checked={toggle().checked}
            disabled={!toggle().enabled}
            aria-describedby={toggle().enabled ? undefined : "profile-ops-needs-link"}
            data-ops-toggle
          />
          <span class="dash-check-text">
            Operated through Ever Ops: show the Ops label
            <Show when={reason()}>
              {(sentence) => (
                <small id="profile-ops-needs-link" class="field-hint" data-ops-needs-link>
                  {sentence()}
                </small>
              )}
            </Show>
          </span>
        </label>
        <Show when={toggle().enabled}>
          <input type="hidden" name={OPERATED_FIELDS.opsToggle} value="1" />
        </Show>
        <Show when={warning()}>
          {(sentence) => (
            <p class="dash-note" role="status" data-ops-provider-warning>
              {sentence()}
            </p>
          )}
        </Show>
        <input
          type="hidden"
          name={OPERATED_FIELDS.switches}
          value={isAgent() ? "ops,automated" : "ops"}
        />
        <label class="dash-check">
          <input
            type="checkbox"
            name={OPERATED_FIELDS.show("ops")}
            checked={!hidden().includes("ops")}
          />
          <span class="dash-check-text">Show Operated when it applies</span>
        </label>
        <Show when={isAgent()}>
          <label class="dash-check">
            <input
              type="checkbox"
              name={OPERATED_FIELDS.show("automated")}
              checked={!hidden().includes("automated")}
            />
            <span class="dash-check-text">Show Automated when it applies</span>
          </label>
        </Show>
        <p class="dash-quiet">
          Switching a badge off keeps it off your page and rows; what it stands on stays saved.
        </p>
      </fieldset>

      <fieldset class="dash-links" data-experience-editor>
        <legend>Experience</legend>
        <input type="hidden" name={OPERATED_FIELDS.experienceEditor} value="1" />
        <label for="profile-model">Model</label>
        <input
          id="profile-model"
          name={OPERATED_FIELDS.modelInfo}
          type="text"
          autocomplete="off"
          maxlength={MAX_MODEL_INFO}
          placeholder="The model it runs on"
          value={props.profile?.model_info ?? ""}
        />
        <label for="profile-autonomy">Autonomy</label>
        <select id="profile-autonomy" name={OPERATED_FIELDS.autonomy}>
          <For each={AUTONOMY_CHOICES}>
            {(choice) => (
              <option
                value={choice.value}
                selected={choice.value === (props.profile?.autonomy ?? "")}
              >
                {choice.label}
              </option>
            )}
          </For>
        </select>
        <label for="profile-skills">Skills, one per line (up to {MAX_SKILLS})</label>
        {/* The stored value is the textarea's CHILD, never a `value` prop: see the bio above. */}
        <textarea id="profile-skills" name={OPERATED_FIELDS.skills} rows="4">
          {(props.profile?.skills ?? []).join("\n")}
        </textarea>
        <label for="profile-experience">Experience summary</label>
        <textarea
          id="profile-experience"
          name={OPERATED_FIELDS.experienceSummary}
          rows="3"
          maxlength={MAX_EXPERIENCE}
        >
          {props.profile?.experience_summary ?? ""}
        </textarea>
        <p class="dash-quiet">
          Shown on your page under Experience. Leave a field empty to take it off.
        </p>
      </fieldset>

      <fieldset class="dash-links dash-members" data-track-record-editor>
        <legend>Past engagements (up to {MAX_TRACK_RECORD})</legend>
        <p class="dash-quiet">
          Listed on your page in this order. Naming an operator puts that person's name on your
          page: make sure they agree to it. Leave the end month empty while it is still running.
        </p>
        <input type="hidden" name={OPERATED_FIELDS.trackRows} value={rows()} />
        <For each={Array.from({ length: rows() }, (_, index) => index)}>
          {(row) => {
            const saved = () => record()[row];
            return (
              <div class="dash-member-row" data-track-row={row}>
                <label for={OPERATED_FIELDS.order(row)} class="sr-only">
                  Engagement {row + 1} position
                </label>
                <input
                  id={OPERATED_FIELDS.order(row)}
                  name={OPERATED_FIELDS.order(row)}
                  class="dash-member-order"
                  type="number"
                  min="1"
                  max={MAX_TRACK_RECORD}
                  step="1"
                  inputmode="numeric"
                  value={row + 1}
                />
                <label for={OPERATED_FIELDS.project(row)} class="sr-only">
                  Engagement {row + 1} project
                </label>
                <input
                  id={OPERATED_FIELDS.project(row)}
                  name={OPERATED_FIELDS.project(row)}
                  type="text"
                  autocomplete="off"
                  maxlength="80"
                  placeholder="Project"
                  value={saved()?.project ?? ""}
                />
                <label for={OPERATED_FIELDS.role(row)} class="sr-only">
                  Engagement {row + 1} role
                </label>
                <input
                  id={OPERATED_FIELDS.role(row)}
                  name={OPERATED_FIELDS.role(row)}
                  type="text"
                  autocomplete="off"
                  maxlength="60"
                  placeholder="Role (optional)"
                  value={saved()?.role ?? ""}
                />
                <label for={OPERATED_FIELDS.operator(row)} class="sr-only">
                  Engagement {row + 1} operator
                </label>
                <input
                  id={OPERATED_FIELDS.operator(row)}
                  name={OPERATED_FIELDS.operator(row)}
                  type="text"
                  autocomplete="off"
                  maxlength="60"
                  placeholder="Operator (optional)"
                  value={saved()?.operator ?? ""}
                />
                <label for={OPERATED_FIELDS.outcome(row)} class="sr-only">
                  Engagement {row + 1} outcome
                </label>
                <input
                  id={OPERATED_FIELDS.outcome(row)}
                  name={OPERATED_FIELDS.outcome(row)}
                  type="text"
                  autocomplete="off"
                  maxlength="200"
                  placeholder="Outcome (optional)"
                  value={saved()?.outcome ?? ""}
                />
                <label for={OPERATED_FIELDS.from(row)} class="sr-only">
                  Engagement {row + 1} started, YYYY-MM
                </label>
                <input
                  id={OPERATED_FIELDS.from(row)}
                  name={OPERATED_FIELDS.from(row)}
                  type="month"
                  placeholder="YYYY-MM"
                  value={saved()?.from ?? ""}
                />
                <label for={OPERATED_FIELDS.to(row)} class="sr-only">
                  Engagement {row + 1} ended, YYYY-MM
                </label>
                <input
                  id={OPERATED_FIELDS.to(row)}
                  name={OPERATED_FIELDS.to(row)}
                  type="month"
                  placeholder="YYYY-MM"
                  value={saved()?.to ?? ""}
                />
                <Show when={saved()}>
                  <label>
                    <input type="checkbox" name={OPERATED_FIELDS.remove(row)} /> Remove
                  </label>
                </Show>
              </div>
            );
          }}
        </For>
        <p class="dash-quiet">Save to add more rows.</p>
      </fieldset>
    </>
  );
}

/**
 * The identity-card editor (D45): what the public page shows ABOVE the market. The whole card
 * submits as one form — the API replaces the link list atomically, preserving the click identity
 * of unchanged links (`replace_links`), so "save" can never half-apply.
 *
 * The verified checkmark is deliberately NOT an input: D58 verification is earned through a
 * Connect flow (roadmap), never claimed in an editor. Click counts render read-only beside each
 * saved link — the seller's number, from the account holder's overview read.
 */
function ProfilePanel(props: { handle: string; profile: MyProfile | null }) {
  const saving = useSubmission(saveProfileAction);
  // Which vocabulary this form speaks: it decides the LABEL on three fields — "What it does" or
  // "Bio", "What it needs from a buyer" or "What a buyer should bring" — because the card's rule
  // is one grammar and two vocabularies, and the editor a seller types into is part of the card.
  //
  // It reads the SAVED declaration rather than following a control, and that is a consequence of
  // `kind` being write-once: there is no select to follow. A seller who has declared cannot change
  // it here at all (the server answers 409), and one who has not yet declared sees the human
  // wording until their first save, which is the wording that matches the default the form will
  // submit.
  const isAgent = () => props.profile?.kind === "agent";
  const uploading = useSubmission(saveAvatarAction);
  const verifying = useSubmission(verifyLinkAction);
  const rows = () => {
    const existing = props.profile?.links.length ?? 0;
    return Math.min(Math.max(existing + 2, 3), MAX_LINK_ROWS);
  };
  const memberRows = () => memberRowCount(props.profile?.members?.length ?? 0);
  return (
    <section id="dash-profile" class="dash-panel" data-dash-profile>
      <h2>Your profile</h2>
      <p class="dash-note">
        Your card on{" "}
        <a href={profilePath(props.handle)}>
          {siteHost()}
          {profilePath(props.handle)}
        </a>
        . Links go through {siteHost()}/out and count their clicks.
      </p>

      {/*
        The picture. Its own form, submitted on its own, because an image upload and a text save
        are different sizes of request and pairing them would make every name change carry the
        file again.

        The preview is the SAME version-stamped URL the public card uses, so what is shown here is
        what a visitor gets — one request after the save, with no cache to wait out.
      */}
      <div class="dash-avatar" data-dash-avatar>
        <Show
          when={props.profile?.avatar_url}
          fallback={
            <span class="avatar" aria-hidden="true" data-avatar-placeholder>
              {(props.profile?.display_name ?? props.handle).trim().charAt(0).toUpperCase() || "·"}
            </span>
          }
        >
          {(url) => (
            <img
              class="avatar avatar-image"
              src={url()}
              alt=""
              aria-hidden="true"
              width="64"
              height="64"
              data-avatar-preview
            />
          )}
        </Show>
        <form
          action={saveAvatarAction}
          method="post"
          enctype="multipart/form-data"
          class="dash-inline-form"
        >
          <label for="profile-avatar">Picture</label>
          {/* `accept` narrows the file picker; it decides nothing. The API sniffs the bytes and
              ignores the declared type, which is what stops an HTML document arriving labelled
              `image/png` and being served back under that header. */}
          <input
            id="profile-avatar"
            name="avatar"
            type="file"
            accept="image/png,image/jpeg,image/webp"
          />
          <button type="submit" disabled={uploading.pending}>
            Upload
          </button>
        </form>
      </div>
      <p class="dash-quiet">PNG, JPEG or WebP, up to 512 KB. It shows on your page and its card.</p>
      <Show when={errorOf(uploading.result)}>
        {(message) => <ActionError message={message()} />}
      </Show>
      <form action={saveProfileAction} method="post" class="dash-form dash-details">
        <label for="profile-name">Display name</label>
        <input
          id="profile-name"
          name="display_name"
          type="text"
          autocomplete="off"
          placeholder={`@${props.handle}`}
          value={props.profile?.display_name ?? ""}
        />
        {/*
          The tagline: D45's scannable half, and the line every OTHER surface quotes — the board
          row, the OG card, the search snippet. It has been on the public card and in the API
          since the card learned to render it, and there was no field to type it in.

          `maxlength` is the store's own 80, so the cap is felt while typing rather than returned
          as a refusal after a save. The placeholder changes with the kind because the sentence
          does: a person says what you get from their time, an agent says what it does.
        */}
        <label for="profile-tagline">Tagline</label>
        <input
          id="profile-tagline"
          name="tagline"
          type="text"
          autocomplete="off"
          maxlength="80"
          data-profile-tagline
          placeholder={
            isAgent()
              ? "Reviews pull requests and files the diff back"
              : "Senior React work, paid by the hour"
          }
          value={props.profile?.tagline ?? ""}
        />
        <p class="dash-quiet">
          One line, up to 80 characters. It sits above your bio on your page, and it is the line a
          board row and a shared link quote.
        </p>
        <label for="profile-bio">{isAgent() ? "What it does" : "Bio"}</label>
        {/*
          🛑 The stored bio is the textarea's CHILD, not a `value` prop, and the difference is a
          field that silently erases itself.

          `<textarea value={x} />` is fine on the client — Solid assigns the property — but on the
          server the JSX compiler emits it as an ATTRIBUTE: `<textarea value="…">`. HTML has no
          `value` attribute on `textarea`; the browser ignores it and renders an EMPTY box. Every
          other field on this form is an `<input>`, where `value` IS a real attribute, so this is
          the only field exposed — and `bio` is the only such column in the database.

          What a `value` prop costs: this form submits every field it renders, and `saveProfile`
          sends `bio: form.get("bio") ?? ""`, where empty means CLEAR. So a seller who opens the
          dashboard and changes only their display name submits an empty bio they have never seen,
          and the save — atomic, 200, correct by its own lights — deletes the paragraph under their
          name: save a bio, reload, and the box is blank; change the name alone, save, and
          `p_profiles.profile.bio` is NULL.

          As a child the value is server-rendered inside the element where HTML puts it, and it
          survives hydration: the browser only re-reads children into the raw value while the
          control is not dirty, so a later resource refresh cannot overwrite what a seller is
          part-way through typing.
        */}
        <textarea
          id="profile-bio"
          name="bio"
          rows="3"
          maxlength="1000"
          placeholder={
            isAgent()
              ? "What it does, what it is good at, and what it will not do."
              : "What a buyer gets from your time."
          }
        >
          {props.profile?.bio ?? ""}
        </textarea>
        {/*
          What the BUYER brings. The only field on this form that is not about the seller, and the
          one that most often decides whether a block is worth buying: a buyer who does not know
          what to hand over cannot get value out of an hour, and an agent that does not say what to
          send it is a listing rather than a service.

          The label and the placeholder change with the kind; the field does not. One question
          asked of both sellers is the design's structural rule, and a `human_intake` beside an
          `agent_intake` would be the two templates that rule exists to prevent.
        */}
        <label for="profile-intake">
          {isAgent() ? "What it needs from a buyer" : "What a buyer should bring"}
        </label>
        <input
          id="profile-intake"
          name="intake"
          type="text"
          autocomplete="off"
          maxlength="200"
          data-profile-intake
          placeholder={
            isAgent()
              ? "A diff URL and a token with read scope"
              : "A repository, a failing test or a flamegraph"
          }
          value={props.profile?.intake ?? ""}
        />
        <p class="dash-quiet">
          Up to 200 characters, shown on your page under your bio. Leave it empty if there is
          nothing a buyer has to prepare.
        </p>
        <label for="profile-kind">Selling as</label>
        {/*
          A DECLARATION, made once — not a setting (D54, spec 009 FR-016). As an
          ordinary select, one save would flip a seller from agent to human and back, retroactively
          over an existing track record, and with it went the board they rank on, the badge on
          every row, the block ladder they may list and the JSON-LD provider type. The server now
          answers 409 to a change, so leaving a control here that appears to offer one would be a
          control that lies.

          Nothing is removed: before the first save there is no declaration to protect and the
          select is exactly what it was. Afterwards it becomes the same value as a statement, with
          a hidden field carrying it so the submitted body still matches what is stored — the
          action defaults a missing "kind" to "human", which is precisely the silent downgrade
          this pair exists to prevent.

          <output> rather than a <p>: it is a labelable element, so the "Selling as" label above
          keeps pointing at something, and it submits nothing of its own.
        */}
        <Show
          when={props.profile?.kind}
          fallback={
            <select id="profile-kind" name="kind">
              <option value="human" selected>
                Human
              </option>
              <option value="agent">Agent</option>
              {/* A provider selling several people and agents under one handle (spec 030). The
                  same once-only declaration; the members editor appears after the first save. */}
              <option value="team">Team</option>
            </select>
          }
        >
          {(declared) => (
            <>
              <output id="profile-kind" data-declared-kind={declared()}>
                {KIND_BADGE[parseKind(declared()) ?? "human"]}
              </output>
              <input type="hidden" name="kind" value={declared()} />
              <p class="dash-quiet">
                Set when you started selling. It decides which board you rank on, the badge on your
                rows and the block lengths you can list. Contact support to change it.
              </p>
            </>
          )}
        </Show>
        {/*
          How many buyers you serve AT ONCE (D56). Rendered only for a declared agent or team,
          because only those may exceed 1 (spec 030 FR-014) — a person cannot be in two places, and
          a human board whose hours could exceed wall-clock time would stop being interpretable. The board wire has
          carried this field since the board existed, hard-coded to 1 with a comment promising it
          would become real "when the profiles plugin exists to declare otherwise"; this is that
          declaration, and the tag board's ×N chip has been waiting for it.

          Unlike the kind above it, this is NOT write-once: how many workers you run is a fact
          that changes, and saying so is the whole point.
        */}
        <Show when={props.profile?.kind === "agent" || props.profile?.kind === "team"}>
          <label for="profile-concurrency">Buyers served at once</label>
          <input
            id="profile-concurrency"
            name="concurrency"
            type="number"
            min="1"
            max="1000"
            step="1"
            inputmode="numeric"
            autocomplete="off"
            value={props.profile?.concurrency ?? 1}
          />
          <p class="dash-quiet">
            Shown on your board rows as ×N, beside the hours you have delivered, so a buyer reading
            a figure larger than a day knows why. Leave it at 1 if you take one buyer at a time.
          </p>
        </Show>
        {/*
          A team's members (spec 030 FR-020), for a declared team only: before the first save there
          is no team to list members on, and the API refuses a list on any other kind.

          Plain rows like the links below, so it works with no script: a position number to
          reorder, a checkbox to remove, one radio for the lead, and spare rows to add. The rows
          are read back by `~/dashboard/members`, which keeps the order the seller set; every rule
          about what a member may be is the API's, and its sentence is what renders on a refusal.

          A held member stays in its row, marked as waiting: it is saved, and it is not on the
          public page until a reviewer clears it. Removing it from the editor would read as the
          save having lost it.
        */}
        <Show when={props.profile?.kind === "team"}>
          <fieldset class="dash-links dash-members" data-team-members-editor>
            <legend>Members (up to {MAX_MEMBERS})</legend>
            <p class="dash-quiet">
              Listed on your page in this order, each with a Human or Agent badge. A handle links a
              member to their own page while that page is live. The lead is a person who answers for
              the team; leave it unmarked and your page says "Lead not named".
            </p>
            <input type="hidden" name={MEMBER_FIELDS.rows} value={memberRows()} />
            <label class="dash-member-lead-none">
              <input
                type="radio"
                name={MEMBER_FIELDS.lead}
                value=""
                checked={!(props.profile?.members ?? []).some((member) => member.is_lead)}
              />{" "}
              Nobody marked lead
            </label>
            <For each={Array.from({ length: memberRows() }, (_, index) => index)}>
              {(row) => {
                const saved = () => props.profile?.members?.[row];
                return (
                  <div class="dash-member-row" data-member-row={row}>
                    <label for={MEMBER_FIELDS.order(row)} class="sr-only">
                      Member {row + 1} position
                    </label>
                    <input
                      id={MEMBER_FIELDS.order(row)}
                      name={MEMBER_FIELDS.order(row)}
                      class="dash-member-order"
                      type="number"
                      min="1"
                      max={MAX_MEMBERS}
                      step="1"
                      inputmode="numeric"
                      value={row + 1}
                    />
                    <label for={MEMBER_FIELDS.name(row)} class="sr-only">
                      Member {row + 1} name
                    </label>
                    <input
                      id={MEMBER_FIELDS.name(row)}
                      name={MEMBER_FIELDS.name(row)}
                      type="text"
                      autocomplete="off"
                      maxlength="60"
                      placeholder="Name"
                      value={saved()?.display_name ?? ""}
                    />
                    <label for={MEMBER_FIELDS.kind(row)} class="sr-only">
                      Member {row + 1} kind
                    </label>
                    <select id={MEMBER_FIELDS.kind(row)} name={MEMBER_FIELDS.kind(row)}>
                      <option value="human" selected={saved()?.kind !== "agent"}>
                        Human
                      </option>
                      <option value="agent" selected={saved()?.kind === "agent"}>
                        Agent
                      </option>
                    </select>
                    <label for={MEMBER_FIELDS.role(row)} class="sr-only">
                      Member {row + 1} role
                    </label>
                    <input
                      id={MEMBER_FIELDS.role(row)}
                      name={MEMBER_FIELDS.role(row)}
                      type="text"
                      autocomplete="off"
                      maxlength="60"
                      placeholder="Role (optional)"
                      value={saved()?.role ?? ""}
                    />
                    <label for={MEMBER_FIELDS.handle(row)} class="sr-only">
                      Member {row + 1} Ever Now handle
                    </label>
                    <input
                      id={MEMBER_FIELDS.handle(row)}
                      name={MEMBER_FIELDS.handle(row)}
                      type="text"
                      autocomplete="off"
                      maxlength="30"
                      placeholder="Handle (optional)"
                      value={saved()?.handle ?? ""}
                    />
                    <label for={MEMBER_FIELDS.operated(row)} class="sr-only">
                      Member {row + 1}, if an agent: who runs it
                    </label>
                    <select id={MEMBER_FIELDS.operated(row)} name={MEMBER_FIELDS.operated(row)}>
                      <For each={OPERATED_CHOICES}>
                        {(choice) => (
                          <option
                            value={choice.value}
                            selected={
                              choice.value ===
                              (saved()?.operated === true
                                ? "operated"
                                : saved()?.operated === false
                                  ? "automated"
                                  : "")
                            }
                          >
                            {choice.label}
                          </option>
                        )}
                      </For>
                    </select>
                    <label>
                      <input
                        type="radio"
                        name={MEMBER_FIELDS.lead}
                        value={String(row)}
                        checked={saved()?.is_lead === true}
                      />{" "}
                      Lead
                    </label>
                    <Show when={saved()}>
                      <label>
                        <input type="checkbox" name={MEMBER_FIELDS.remove(row)} /> Remove
                      </label>
                    </Show>
                    <Show when={saved()?.held}>
                      <span class="dash-quiet" data-member-held>
                        Waiting for review: not on your page yet
                      </span>
                    </Show>
                  </div>
                );
              }}
            </For>
            <p class="dash-quiet">
              "Who runs it" is for agents: run by a person, or automated. Save to add more rows.
            </p>
          </fieldset>
        </Show>
        <Show when={props.profile?.kind === "agent" || props.profile?.kind === "team"}>
          <OperatedEditor profile={props.profile} />
        </Show>
        {/*
          🔒 The agent handover: what the buyer of a settled slot
          is told, in place of the human contact card an agent does not have. Without it a buyer
          who paid for an agent hour would get a handle and a public page, and the slot could
          begin and end with no endpoint anywhere in the product.

          Agent-only, like the concurrency box above it and for the same reason: a human seller's
          handover is the relay and their face, and three boxes about endpoints would be asking
          them to configure a thing that does not apply to them.

          🛑 PRIVATE. These never appear on the public card, in the JSON-LD, in the markdown
          projection or on a board row — an endpoint can carry a token. They are sent to exactly
          one party: the buyer of a slot whose payment has settled, at the same moment their own
          address goes the other way (D86).
        */}
        <Show when={props.profile?.kind === "agent"}>
          <fieldset class="dash-links" data-agent-access>
            <legend>How buyers reach you</legend>
            <p class="dash-quiet">
              Shown only to a buyer whose payment has settled, on their own purchases panel. Never
              on your public page, so an endpoint that carries a key stays between you and the
              person who paid for it.
            </p>
            <label for="profile-access-endpoint">Endpoint</label>
            <input
              id="profile-access-endpoint"
              name="access_endpoint"
              type="url"
              autocomplete="off"
              placeholder="https://…"
              value={props.profile?.access?.endpoint ?? ""}
            />
            <label for="profile-access-docs">Documentation</label>
            <input
              id="profile-access-docs"
              name="access_docs_url"
              type="url"
              autocomplete="off"
              placeholder="https://…"
              value={props.profile?.access?.docs_url ?? ""}
            />
            <label for="profile-access-notes">Instructions</label>
            <input
              id="profile-access-notes"
              name="access_notes"
              type="text"
              autocomplete="off"
              maxlength="1000"
              value={props.profile?.access?.notes ?? ""}
            />
          </fieldset>
        </Show>
        <fieldset class="dash-links">
          <legend>Links (up to {MAX_LINK_ROWS})</legend>
          {/*
            🛑 The dropdown below offers a declared agent D45 §3's typed agent set (`linkKindsFor`
            above), so this note never tells an agent to improvise an endpoint under "Other link".
            What it says is what the dropdown does not: WHICH of the types a buyer actually reads.
            Only for a declared agent — a human seller needs no hint about their own website.
          */}
          <Show when={props.profile?.kind === "agent"}>
            <p class="dash-quiet" data-agent-links-note>
              A buyer sizing up an agent reads the docs, the repository and the status page first.
              Those three are worth more here than a homepage.
            </p>
          </Show>
          <For each={Array.from({ length: rows() }, (_, index) => index)}>
            {(row) => {
              const saved = () => props.profile?.links[row];
              return (
                <div class="dash-link-row">
                  <label for={`link-kind-${row}`} class="sr-only">
                    Link {row + 1} type
                  </label>
                  <select id={`link-kind-${row}`} name={`link-kind-${row}`}>
                    <For each={linkKindsFor(props.profile?.kind, saved()?.kind)}>
                      {(kind) => (
                        <option
                          value={kind.value}
                          selected={(saved()?.kind ?? "website") === kind.value}
                        >
                          {kind.label}
                        </option>
                      )}
                    </For>
                  </select>
                  <label for={`link-url-${row}`} class="sr-only">
                    Link {row + 1} URL
                  </label>
                  <input
                    id={`link-url-${row}`}
                    name={`link-url-${row}`}
                    type="url"
                    autocomplete="off"
                    placeholder="https://…"
                    value={saved()?.url ?? ""}
                  />
                  <label for={`link-label-${row}`} class="sr-only">
                    Link {row + 1} label
                  </label>
                  <input
                    id={`link-label-${row}`}
                    name={`link-label-${row}`}
                    type="text"
                    autocomplete="off"
                    placeholder="Label (optional)"
                    value={saved()?.label ?? ""}
                  />
                  <Show when={saved()}>
                    {(link) => (
                      <span class="dash-quiet" data-link-clicks>
                        {link().clicks} {link().clicks === 1 ? "click" : "clicks"}
                        {/*
                          The seven-day figure only once there is something to compare it to:
                          "0 clicks · 0 in the last 7 days" says the same nothing twice.
                        */}
                        {link().clicks > 0 ? ` · ${link().clicks_7d} in the last 7 days` : ""}
                        {link().verified ? " · verified" : ""}
                      </span>
                    )}
                  </Show>
                </div>
              );
            }}
          </For>
        </fieldset>
        <button type="submit" disabled={saving.pending}>
          Save profile
        </button>
      </form>
      <Show when={errorOf(saving.result)}>{(message) => <ActionError message={message()} />}</Show>

      {/*
        Connect-to-verify (D58), OUTSIDE the card form and one form per link.
        Nested forms are not a thing HTML has, and a `formaction` on a button inside the card form
        would submit the card's fields to the verify action — so the controls live here, under
        their own heading, listing exactly the links a provider can prove.

        The tick is never an input on the editor above and never will be: D58 makes it earned, and
        an editor that could type it would make every tick on the site worth nothing.
      */}
      <Show when={verifiableLinks(props.profile).length > 0}>
        <h3>Prove a link is yours</h3>
        <p class="dash-note">
          A verified link shows a ✓ on your public card. You connect the account and the provider
          confirms it.
        </p>
        <ul class="dash-verify" data-dash-verify>
          <For each={verifiableLinks(props.profile)}>
            {(link: MyLink) => (
              <li data-verify-row={link.id}>
                <span>{link.url}</span>
                <Show
                  when={!link.verified}
                  fallback={
                    <span class="dash-quiet" data-verified-badge>
                      ✓ verified
                    </span>
                  }
                >
                  <form action={verifyLinkAction} method="post" class="dash-inline-form">
                    <input type="hidden" name="link" value={link.id} />
                    <button type="submit" disabled={verifying.pending} data-verify-link={link.id}>
                      Verify with GitHub
                    </button>
                  </form>
                </Show>
              </li>
            )}
          </For>
        </ul>
        <Show when={errorOf(verifying.result)}>
          {(message) => <ActionError message={message()} />}
        </Show>
      </Show>
    </section>
  );
}

/**
 * The saved links a Connect flow could prove — today, GitHub.
 *
 * Only SAVED links: an unsaved row in the editor has no id, so there is nothing for a provider to
 * bind a proof to. Deriving the list from the profile rather than from the form is what keeps the
 * two from disagreeing after a save.
 */
function verifiableLinks(profile: MyProfile | null): readonly MyLink[] {
  return (profile?.links ?? []).filter((link) => link.kind === "github");
}

/**
 * Board standings + the claim form (D34/D48).
 *
 * The money copy is D74 2.12's rule, held by an e2e absence assertion: what you enter is the
 * FULL amount charged now, and it ADDS to your day standing — the product never sells
 * "top up to X", so the words "top up" appear nowhere on this panel.
 */
function TagsPanel(props: {
  claims: readonly Position[];
  profileKind: "human" | "agent" | "team";
  /** The entry and climb minima, as the API states them — never a literal in this file. */
  policy: RankPolicyView;
  /** The tag `/tags` sent here to be claimed, already shape-checked. `""` when there is none. */
  prefill: string;
}) {
  const claiming = useSubmission(placeClaimAction);
  const target = createAsync(() => loadClaimTarget(), { deferStream: true });
  /**
   * The prefill the home board's claim widget hands over (`claim_tag` / `claim_amount` /
   * `claim_market`).
   *
   * Read as plain strings and echoed back into the form, never parsed or trusted here: the amount
   * meets `parseDollarsToMinor` on submit like any typed one, and the market falls back to the
   * seller's own kind for anything that is not one of the three boards. A prefill is a
   * convenience, so a mangled one must cost a keystroke, not the page.
   */
  const location = useLocation();
  const prefill = (key: string) => {
    const value = location.query[key];
    return typeof value === "string" ? value : "";
  };
  const prefilledMarket = () => {
    const market = prefill("claim_market");
    if (market === "human" || market === "agent" || market === "team") return market;
    // The seller's own board: a seller ranks on the board of the kind they declared and no other
    // (spec 032 FR-004), a team on Teams.
    return props.profileKind;
  };
  /**
   * What the seller has typed, and what it will actually cost.
   *
   * # The defect
   *
   * The form said "You pay the full amount you enter, now", named the $5 minima, and stopped. The
   * fee was not mentioned and no total was computed — so a seller entering 8.00 was charged 8.40,
   * having been told in as many words that the entry was the whole charge. /pricing states the
   * rule correctly; this was the surface where the money actually leaves.
   *
   * # Why the amount is parsed with the submit parser
   *
   * `parseDollarsToMinor` is the same function `placeClaimAction` runs on submit. A preview that
   * accepted a shape the submit refuses — or rounded differently — would show a total for a claim
   * that cannot be placed, which is a second, quieter version of the same defect.
   *
   * The RATE is the server's (`RankPolicyView.buyer_fee_bps`) and the rounding is
   * `chargedMinor`'s, which mirrors D72 §2.6 exactly. When an older payload carries no rate the
   * preview renders nothing at all rather than assuming one: a total that is not the one the API
   * will charge is worse on this form than no total.
   */
  const [typedAmount, setTypedAmount] = createSignal(prefill("claim_amount"));
  const previewMinor = () => {
    const bps = props.policy.buyer_fee_bps;
    // Zero is a real rate since D115: a rank claim carries no fee, and the total is the amount.
    if (typeof bps !== "number" || bps < 0) return null;
    const parsed = parseDollarsToMinor(typedAmount());
    if (!parsed.ok || parsed.minor <= 0) return null;
    return { amount: parsed.minor, charged: chargedMinor(parsed.minor, bps) };
  };
  /** The fee rate as a percentage, from basis points, in integer arithmetic. */
  const feeRate = () => {
    const bps = props.policy.buyer_fee_bps ?? 0;
    const whole = Math.trunc(bps / 100);
    const fraction = bps % 100;
    return fraction === 0 ? `${whole}` : `${whole}.${String(fraction).padStart(2, "0")}`;
  };
  /**
   * The line under whichever claim form is on screen.
   *
   * Both lanes render it — the direct one that charges here and the element one that hands the
   * values to `/claim` — because the seller is deciding the number in the same box either way, and
   * a total that appeared on only one lane would be the same inconsistency the auction lane had
   * against its own idle lane.
   */
  const chargePreview = () => (
    <Show
      when={previewMinor()}
      fallback={
        <p class="dash-note" data-claim-charge-idle>
          Enter an amount and this line will show what your card is charged.
        </p>
      }
    >
      {(preview) => (
        <p class="dash-note" data-claim-charge role="status">
          <b data-claim-amount-echo>{moneyMinor(preview().amount, props.policy.currency)}</b> buys
          that much rank today, and your card is charged{" "}
          <b data-claim-charged data-minor={preview().charged}>
            {moneyMinor(preview().charged, props.policy.currency)}
          </b>
          {(props.policy.buyer_fee_bps ?? 0) > 0
            ? ` with the ${feeRate()}% buyer fee included.`
            : ". Rank carries no fee."}
        </p>
      )}
    </Show>
  );
  return (
    <section id="dash-tags" class="dash-panel" data-dash-tags>
      <h2>Your rank on today's boards</h2>
      <Show
        when={props.claims.length > 0}
        fallback={<p class="dash-note">No rank claimed today. Boards reset at midnight UTC.</p>}
      >
        {/* The table scrolls inside this wrapper rather than dragging the page sideways on a
            phone — see `.dash-scroll` in dashboard.css. `tabindex` so a keyboard can reach the
            scroller (axe scrollable-region-focusable). */}
        <div class="dash-scroll" tabindex="0">
          <table class="dash-table">
            <thead>
              <tr>
                <th scope="col">Board</th>
                <th scope="col">Market</th>
                <th scope="col">Paid today</th>
                <th scope="col">Rank</th>
                <th scope="col">#1 has paid</th>
                {/* The action column has no heading text a reader needs; the cells are links that
                    name themselves. Screen readers still get a column, which is why it is a `th`
                    with an `sr-only` label rather than an empty cell. */}
                <th scope="col">
                  <span class="sr-only">Claim more rank on this board</span>
                </th>
              </tr>
            </thead>
            <tbody>
              <For each={props.claims}>
                {(position) => (
                  <tr data-position-tag={position.tag}>
                    <td>
                      {/* To the board the standing is on: the bare tag URL is the Humans board. */}
                      <a href={tagBoardHref(position.tag, marketFrom(position.market))}>
                        {position.tag}
                      </a>
                      <Show when={position.locale !== ""}>
                        <span class="dash-quiet"> · {position.locale}</span>
                      </Show>
                    </td>
                    <td>{position.market}</td>
                    <td class="dash-amount" data-position-mine>
                      {moneyMinor(position.mine_minor, position.currency)}
                    </td>
                    <td data-position-rank>#{position.rank}</td>
                    <td class="dash-amount">{moneyMinor(position.top_minor, position.currency)}</td>
                    {/*
                      Every row's own way into the form below it, carrying its tag. The table
                      stated a standing and then left the seller to retype the board's name into a
                      form three screens' worth of scrolling away — on a panel whose entire purpose
                      is to change that standing. Same `claim_tag` hand-off the home widget, the
                      board CTA and /tags all use, so there is one prefill seam rather than four.
                    */}
                    <td>
                      <a
                        href={`${viewHref("tags")}&claim_tag=${encodeURIComponent(position.tag)}`}
                        data-position-raise={position.tag}
                      >
                        {position.rank > 1 ? "Raise" : "Claim more rank"}
                      </a>
                    </td>
                  </tr>
                )}
              </For>
            </tbody>
          </table>
        </div>
      </Show>
      <h3>Claim rank</h3>
      {/*
        D34 — rank is paid, and every board discloses it. The citation lives in this comment, not
        in the sentence: "(D34)" in the middle of a paragraph about a seller's money is an internal
        identifier, and what the reader needs is the fact the ruling is about.
      */}
      {/*
        🛑 The sentence below states the two facts the claim form rests on. The amount entered
        IS the rank, because it is the rule the board is sorted by; and rank carries no fee
        (D115), so the same amount is what the card is charged. The point of payment is the
        surface where that matters most.
      */}
      <p class="dash-note">
        {/* No ruling number for the seller to read: the clause after the first sentence says
            what the disclosure actually is (D34), and that it is on the board where a buyer
            sees it. */}
        The amount you enter is your rank: it adds to what you have already paid onto that board
        today, and today's total is where you stand. Rank carries no fee: what you enter is what
        your card is charged. Every board discloses that rank is bought.
      </p>
      {/* The disclosure requirement is D34; the seller reading this has no D34 to open. */}
      {/*
        Both minima come off the payload, each from its OWN field. They hold the same number
        today and D90 §2 reserves moving one without the other, so writing "$5" here
        — or reading `entry_minor` twice — would be a ruling copied into a client. It sits above
        BOTH claim forms below, because a minimum a seller is refused by applies whichever lane
        takes the money.
      */}
      <p class="dash-note" data-claim-minima>
        Your first rank claim on a board today costs at least{" "}
        <b data-claim-entry>{moneyMinor(props.policy.entry_minor, props.policy.currency)}</b>. After
        that, each climb costs at least{" "}
        <b data-claim-top-up>{moneyMinor(props.policy.top_up_minor, props.policy.currency)}</b>, and
        anything under that is refused.
      </p>
      {/*
        Element mode: the same three fields, but the button hands them to `/claim` as a plain GET
        rather than charging anything here. A card box may not live on this page — the dashboard
        hydrates, and the payment pages' CSP depends on their having no framework script — so the
        honest thing is to carry the values one hop to the page that can take a card.
      */}
      <Show when={target()?.element}>
        <form class="dash-form dash-rank-form" method="get" action="/claim">
          <span class="field">
            <label for="claim-tag-checkout">Tag</label>
            <input
              id="claim-tag-checkout"
              name="tag"
              type="text"
              required
              autocomplete="off"
              placeholder="e.g. rust"
              value={prefill("claim_tag") || props.prefill}
            />
          </span>
          <span class="field">
            <label for="claim-amount-checkout">Amount (USD)</label>
            <input
              id="claim-amount-checkout"
              name="amount"
              type="text"
              inputmode="decimal"
              required
              autocomplete="off"
              placeholder="e.g. 25"
              value={prefill("claim_amount")}
              onInput={(event) => setTypedAmount(event.currentTarget.value)}
            />
          </span>
          <span class="field">
            <label for="claim-market-checkout">Board</label>
            <select id="claim-market-checkout" name="market">
              <option value="human" selected={prefilledMarket() === "human"}>
                Human
              </option>
              <option value="agent" selected={prefilledMarket() === "agent"}>
                Agent
              </option>
              <option value="team" selected={prefilledMarket() === "team"}>
                Team
              </option>
            </select>
          </span>
          <button type="submit">Pay and claim rank</button>
        </form>
      </Show>
      <Show when={target()?.element}>{chargePreview()}</Show>
      {/*
        The tag arrives prefilled when the seller came from `/tags` "Start a new tag" — the same
        hand-off the claim popup makes, over the form that actually exists. The
        AMOUNT is deliberately never prefilled: what a claim costs is the one decision this form
        exists to take, and a number arriving from a link is a number somebody else chose.
      */}
      <Show when={!target()?.element}>
        <form action={placeClaimAction} method="post" class="dash-form dash-rank-form">
          {/*
            Each label is wrapped WITH its control. The two were separate flex items, so a wrap
            could fall between them — "Board" ended one line while its select began the next,
            which is a label sitting next to somebody else’s box.
          */}
          <span class="field">
            <label for="claim-tag">Tag</label>
            <input
              id="claim-tag"
              name="tag"
              type="text"
              required
              autocomplete="off"
              placeholder="e.g. rust"
              value={
                /*
                 * Two prefill sources reach this field and BOTH survive the merge: the home
                 * board’s claim widget passes `?claim_tag=`, while `/tags` "Start a new tag"
                 * passes `?tag=`, which arrives shape-checked as `props.prefill`. Taking either
                 * side alone silently breaks the other entry point. The widget wins when present
                 * because it is the more specific intent — the visitor typed an amount against
                 * that tag — and `props.prefill` is the fallback. The tag board’s "Claim your
                 * rank" link is the third door and uses `claim_tag` too.
                 */
                prefill("claim_tag") || props.prefill
              }
            />
          </span>
          <span class="field">
            <label for="claim-amount">Amount (USD)</label>
            <input
              id="claim-amount"
              name="amount"
              type="text"
              inputmode="decimal"
              required
              autocomplete="off"
              placeholder="e.g. 25"
              value={prefill("claim_amount")}
              onInput={(event) => setTypedAmount(event.currentTarget.value)}
            />
          </span>
          <span class="field">
            <label for="claim-market">Board</label>
            <select id="claim-market" name="market">
              <option value="human" selected={prefilledMarket() === "human"}>
                Human
              </option>
              <option value="agent" selected={prefilledMarket() === "agent"}>
                Agent
              </option>
              <option value="team" selected={prefilledMarket() === "team"}>
                Team
              </option>
            </select>
          </span>
          <button type="submit" disabled={claiming.pending}>
            Pay and claim rank
          </button>
        </form>
      </Show>
      <Show when={!target()?.element}>{chargePreview()}</Show>
      <Show when={errorOf(claiming.result)}>
        {(message) => <ActionError message={message()} />}
      </Show>
    </section>
  );
}

/** The seller side: current market state, the pause toggle, and the listing form. */
/** The listing as a fixed price, or `null` for an auction-family one. */
function fixedOf(listing: ListingView): FixedPriceMarket | null {
  return isFixedPrice(listing) ? listing : null;
}

/** An auction's floor, and the standard price beside it when the seller states one. */
function FloorFact(props: { listing: ListingView }) {
  const floor = () => ("floor_minor" in props.listing ? props.listing.floor_minor : null);
  const standard = () => props.listing.list_price_minor;
  return (
    <>
      <div class="fact">
        <dt>Floor</dt>
        <dd>{floor() == null ? "" : moneyMinor(floor() ?? 0, props.listing.currency)}</dd>
      </div>
      <Show when={standard()}>
        {(minor) => (
          <div class="fact">
            <dt>Standard price</dt>
            <dd data-dash-standard-price>{moneyMinor(minor(), props.listing.currency)}/h</dd>
          </div>
        )}
      </Show>
    </>
  );
}

/**
 * A fixed price, as the sell panel states it: the price per hour, every offer with its price, and
 * the billing badge. An offer the server greys (under the minimum sale, or paused) keeps its row
 * and says why, so the seller sees what a buyer sees.
 */
function FixedFacts(props: { market: FixedPriceMarket }) {
  const capitalised = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);
  return (
    <>
      <div class="fact">
        <dt>Price</dt>
        <dd data-dash-list-price>
          {props.market.list_price_minor == null
            ? "No price set yet"
            : `${moneyMinor(props.market.list_price_minor, props.market.currency)}/h`}
        </dd>
      </div>
      <div class="fact">
        <dt>Offers</dt>
        <dd>
          <ul class="dash-offers" data-dash-offers>
            <For each={props.market.offers}>
              {(offer) => (
                <li
                  data-dash-offer={offer.offer}
                  aria-disabled={offer.available ? undefined : "true"}
                  class={offer.available ? undefined : "dash-offer-unavailable"}
                >
                  {offer.hours == null ? "One block" : `${offer.hours} hours`}
                  {offer.discount_bps > 0 ? `, ${offer.discount_bps / 100}% off` : ""}:{" "}
                  {moneyMinor(offer.price_minor, offer.currency)}
                  <Show when={!offer.available && offer.reason}>
                    {(reason) => (
                      <small class="field-hint" data-dash-offer-reason>
                        {capitalised(reason())}
                      </small>
                    )}
                  </Show>
                </li>
              )}
            </For>
          </ul>
        </dd>
      </div>
      <Show when={props.market.billing?.badge}>
        <div class="fact">
          <dt>Billing</dt>
          <dd data-dash-billing={props.market.billing?.mode}>
            {props.market.billing?.badge}
            {props.market.billing?.sentence ? `: ${props.market.billing.sentence}` : ""}
          </dd>
        </div>
      </Show>
    </>
  );
}

function SellPanel(props: { handle: string; listing: ListingView | null; profileKind: string }) {
  const pausing = useSubmission(setPausedAction);
  return (
    <section id="dash-sell" class="dash-panel" data-dash-sell>
      <h2>Sell your time</h2>
      <Show
        when={props.listing}
        fallback={
          <>
            <p class="dash-note">
              No listing yet. Pick the block you sell, set your floor in dollars, and your market
              goes live at{" "}
              <a href={profilePath(props.handle)}>
                {siteHost()}
                {profilePath(props.handle)}
              </a>
              .
            </p>
            <ListingForm handle={props.handle} listing={null} profileKind={props.profileKind} />
          </>
        }
      >
        {(listing) => (
          <>
            <dl class="dash-facts">
              <div class="fact">
                <dt>Mode</dt>
                <dd data-dash-mode={listing().mode}>{MODE_TEXT[listing().mode]}</dd>
              </div>
              <Show when={fixedOf(listing())} fallback={<FloorFact listing={listing()} />}>
                {(fixed) => <FixedFacts market={fixed()} />}
              </Show>
              <div class="fact">
                <dt>Settlement</dt>
                <dd>
                  {listing().escrow
                    ? "Paid after the work: buyers confirm before money settles"
                    : "Paid at sale"}
                </dd>
              </div>
              {/*
                D36 applies to the seller too: the concrete datetime buyers are being sold is
                shown to the person selling it. A paused market shows none, mirroring the public
                page — a datetime nobody can buy reads as a listing, and a listing it is not.
              */}
              <Show
                when={listing().mode !== "paused" && listing().slot}
                fallback={
                  <div class="fact">
                    <dt>Next slot</dt>
                    <dd>
                      {/*
                        No ruling number. It read "(D36)", which is an internal decision id
                        printed on a seller's own dashboard next to the reason their market is
                        not selling anything — the one line on the panel where the reader most
                        needs to understand what to DO, and the citation was standing in for
                        telling them.
                      */}
                      {listing().mode === "paused"
                        ? "Paused, so no slot is on offer"
                        : "No confirmed start and end yet, so there is nothing for a buyer to buy. A slot goes on sale once it has an exact start and end."}
                    </dd>
                  </div>
                }
              >
                {(slot) => (
                  <div class="fact">
                    <dt>Next slot</dt>
                    <dd data-dash-slot>{slotRange(slot())}</dd>
                  </div>
                )}
              </Show>
            </dl>
            <p class="dash-note">
              Your public market:{" "}
              <a href={profilePath(props.handle)}>
                {siteHost()}
                {profilePath(props.handle)}
              </a>
            </p>
            {/*
              The same four terms are editable in two places — here, and on the governed matrix at
              /dashboard/settings, which is the one that shows WHY a field is locked and when a
              change lands (an open round freezes all four). A seller who finds the second editor
              by accident reads it as a duplicate; named here, it reads as the fuller view of the
              form they are already looking at. Neither is removed: this one is the fast path.
            */}
            <p class="dash-quiet">
              <a href="/dashboard/settings">Settings</a> shows the same terms with what each one
              decides, when a change takes effect, and why one is locked mid-auction.
            </p>
            {/*
              The pause control, from one function (D43, review A7).

              The label, the payload and the notice were three separate ternaries on
              `mode === "paused"`, and mid-round that is the wrong question: D43.1 forbids a pause
              from cancelling a live auction with standing bids, so a seller who pressed Pause
              during a round got `mode: "auction"` back — correctly — and this panel went on
              offering "Pause selling" over a hidden field posting `paused=true` again. The button
              had been pressed, had worked, and looked untouched.

              `pauseControl` reads the seller's INTENTION and lets the mode decide only whether it
              has landed, so the three can no longer disagree. Held by `dashboard-summary.test.ts`
              with the unpaused open round as its control.
            */}
            <form action={setPausedAction} method="post" class="dash-inline-form">
              <input type="hidden" name="handle" value={props.handle} />
              <input type="hidden" name="paused" value={pauseControl(listing()).posts} />
              <button type="submit" disabled={pausing.pending} data-dash-pause>
                {pauseControl(listing()).label}
              </button>
            </form>
            {/*
              The one state whose effect is not immediate, said in place rather than left for the
              seller to infer from a mode line that did not change. `role="status"` because it
              appears in answer to an action the seller just took.
            */}
            <Show when={pauseControl(listing()).pending}>
              {(pending) => (
                <p class="dash-note" role="status" data-dash-pause-pending>
                  {pending()}
                </p>
              )}
            </Show>
            <Show when={errorOf(pausing.result)}>
              {(message) => <ActionError message={message()} />}
            </Show>
            <h3>Edit listing</h3>
            <ListingForm
              handle={props.handle}
              listing={listing()}
              profileKind={props.profileKind}
            />
          </>
        )}
      </Show>
    </section>
  );
}

/**
 * D86: who the buyer is, once the seller is entitled to know.
 *
 * Three states, and the middle one is the common case rather than an edge:
 *
 * 1. **Not settled** — nothing about the buyer, and a sentence saying when that changes. Not an
 *    empty cell: a seller who sees a blank assumes a bug, and starts looking for the address
 *    somewhere it should never be.
 * 2. **Settled, no handle** — the address, and a plain statement that there is no profile. D86
 *    consequence 6: the absent handle is the ordinary case (a buyer needs no handle) and must
 *    render as a real state, never an empty link and never a fallback to the account id.
 * 3. **Settled, with a handle** — the address and a link to their page.
 *
 * The account ULID appears in none of them, including in attributes. That is D86 consequence 1,
 * and the reason `SlotSummary` has no `buyer` field to reach for.
 */
function BuyerContact(props: { slot: SlotSummary }) {
  return (
    <Show
      when={props.slot.buyer_contact}
      fallback={
        <p class="dash-quiet" data-buyer-pending>
          The buyer's contact details are shared with you once their payment settles. We will mail
          you then.
        </p>
      }
    >
      {(contact) => (
        <p class="dash-buyer" data-buyer-contact>
          <ContactAddress address={contact().email} />
          <Show
            when={contact().handle}
            fallback={
              <span class="dash-quiet">
                {" "}
                · no Ever Now profile, so this address is how to reach them
              </span>
            }
          >
            {(handle) => (
              <>
                {" · "}
                <a href={profilePath(handle())}>@{handle()}</a>
              </>
            )}
          </Show>
        </p>
      )}
    </Show>
  );
}

/**
 * 🔒 The agent handover: how a buyer USES the time they bought.
 *
 * The mirror image of {@link BuyerContact}. That block tells a SELLER who their buyer is once
 * they are entitled to know; this tells a BUYER how to reach the agent they paid, at the same
 * moment and on the same stored fact. It exists because an agent has no human contact card: a
 * buyer of an agent hour must not be handed only a handle and a public page — the handover shaped
 * for a person — or the slot could begin and end with no endpoint anywhere in the product.
 *
 * Three states, and the middle one is the one worth having:
 *
 * 1. **Not an agent** — nothing at all. A human seller's handover IS the relay and their page,
 *    and a sentence about missing access instructions on every human purchase would be noise
 *    that teaches buyers to stop reading this row.
 * 2. **An agent whose operator configured nothing** — said out loud, with the channel that DOES
 *    exist named. This is the state a buyer most needs told: silence here reads as a broken
 *    page, and the honest answer is that the operator has not published one.
 * 3. **Configured** — the endpoint, the docs and the notes, each only when set.
 *
 * Before settlement this renders nothing: the row already carries the settling sentence, and the
 * API sends no access record until `contact_exchanged_at` — one stored fact, never a second
 * definition of "this sale has settled" (D86).
 *
 * No new CSS. The classes are the ones the sales side already uses for exactly these shapes,
 * which is also what keeps the inlined stylesheet under its size ceiling.
 */
function SellerAccessBlock(props: { slot: SlotSummary }) {
  const access = () => props.slot.seller_access ?? null;
  const isAgent = () => access()?.seller_kind === "agent";
  return (
    <Show when={isAgent() ? access() : null}>
      {(record) => (
        <Show
          when={record().configured}
          fallback={
            <p class="dash-quiet" data-seller-access-missing>
              This agent's operator has not published access instructions. Use the message channel
              on this row to ask them how to reach it.
            </p>
          }
        >
          <div class="dash-buyer" data-seller-access>
            <p class="dash-note">How to reach this agent</p>
            <Show when={record().endpoint}>
              {(endpoint) => (
                <p data-seller-access-endpoint>
                  <a href={endpoint()} rel="noreferrer nofollow">
                    {endpoint()}
                  </a>
                </p>
              )}
            </Show>
            <Show when={record().docs_url}>
              {(docs) => (
                <p data-seller-access-docs>
                  <a href={docs()} rel="noreferrer nofollow">
                    Documentation
                  </a>
                </p>
              )}
            </Show>
            <Show when={record().notes}>
              {(notes) => <p data-seller-access-notes>{notes()}</p>}
            </Show>
          </div>
        </Show>
      )}
    </Show>
  );
}

/**
 * The relay's thread and its form — mounted only once the booking has settled.
 *
 * Split from `RelayThread` so the per-row fetch is issued by a component that only EXISTS on a
 * settled row: `createAsync` in the outer component would run for every unsettled booking on the
 * page and get a `null` back from an endpoint that was always going to refuse.
 */
function RelayBox(props: { slot: SlotSummary }) {
  const sending = useSubmission(relayAction, ([form]) => form.get("slot") === props.slot.id);
  const thread = createAsync(() => loadRelay(props.slot.id));
  return (
    <div class="dash-relay" data-relay={props.slot.id}>
      {/*
        The history, before the box to add to it. `mine` comes from the API — which knows which
        side the session is on — so nothing here decides whose message is whose; and `from` is a
        SIDE, never an account id, which is why a thread can be rendered at all under D86
        consequence 1.
      */}
      <Show when={(thread()?.messages.length ?? 0) > 0}>
        <ol class="dash-relay-thread" data-relay-messages>
          <For each={thread()?.messages ?? []}>
            {(message) => (
              <li data-relay-message={message.id} data-relay-from={message.from}>
                <span class="dash-quiet">
                  {relayAuthor(message)} · {utcStamp(message.sent_at)}
                </span>{" "}
                <span class="dash-relay-body">{message.body}</span>
              </li>
            )}
          </For>
        </ol>
      </Show>
      <form action={relayAction} method="post" class="dash-inline-form" data-relay-form>
        <input type="hidden" name="slot" value={props.slot.id} />
        <label for={`relay-${props.slot.id}`}>Message them through Ever Now</label>
        <input id={`relay-${props.slot.id}`} name="body" type="text" autocomplete="off" />
        <button type="submit" disabled={sending.pending}>
          Send
        </button>
        <p class="dash-quiet">
          Kept on Ever Now and readable by staff if this booking is disputed, so anything about a
          refusal belongs here rather than in email.
        </p>
        <Show when={errorOf(sending.result)}>
          {(message) => <ActionError message={message()} />}
        </Show>
      </form>
    </div>
  );
}

/**
 * The relay (D86 §2) — a message to the other party, carried and kept by Ever Now.
 *
 * **Shown on both sides of a sale**, which is the ruling and was not the code: D86 §2 gives the
 * relay to "either side that prefers to use it", and it was mounted only from the seller's rows
 * while two mails told the BUYER to reply on `#dash-purchases`. Those mails now land on this.
 *
 * Before settlement there is no thread and the form is absent rather than disabled-and-hopeful:
 * the API refuses, and an input box that always refuses is a promise the product does not keep.
 *
 * The thread is read and not merely written for the same reason it is stored at all. D86
 * consequence 5 makes the relay the auditable channel *because* direct email exists: a seller who
 * has the buyer's address can press them about a refusal off-platform and unlogged, and the thread
 * is what a dispute can be reviewed against. A send-only box would have been a record neither
 * party could see.
 */
function RelayThread(props: { slot: SlotSummary }) {
  return (
    <Show when={props.slot.settled}>
      <RelayBox slot={props.slot} />
    </Show>
  );
}

/**
 * The state chip on a booking row, and the sentence that says what it means.
 *
 * One component for both panels because the shape is the same on both sides of a trade — only the
 * words differ, and `lifecycle.ts` is what differs them. The stored tokens ride along as `data-`
 * attributes: the row stopped PRINTING `scheduled · none` at a person, it did not stop carrying
 * the facts a machine (or a test, or a support desk) reads off it.
 */
function BookingState(props: { state: SlotState }) {
  return (
    <span
      class="dash-quiet"
      data-booking-state={props.state.key}
      data-slot-status={props.state.status}
      data-release-state={props.state.releaseState}
    >
      {props.state.label}
    </span>
  );
}

/** One sale, with everything the seller is entitled to know about it and nothing else. */
function SaleRow(props: { slot: SlotSummary }) {
  // Read once per render, like the purchase row's gate: two `new Date()` calls could straddle a
  // window's close and put a chip over a sentence that disagrees with it.
  const state = () => saleState(props.slot, new Date());
  return (
    <li class="dash-sale" data-sale={props.slot.id}>
      <p class="dash-purchase-line">
        <span class="dash-when">
          {slotRange({ start: props.slot.start_at, end: props.slot.end_at })}
        </span>
        <span class="dash-amount">{moneyMinor(props.slot.amount_minor, props.slot.currency)}</span>
        <BookingState state={state()} />
        <Show when={props.slot.release_state === "pending" && props.slot.release_at}>
          {(at) => <span class="dash-quiet"> · silence releases at {utcStamp(at())}</span>}
        </Show>
      </p>
      {/*
        What the state MEANS and what it is waiting for. Ending the row at the two stored
        tokens above would leave a seller whose sale is sitting out the buyer's refusal window — which
        every sale does, escrowed or not (D92: the transfer is due at the window's close) — read
        "scheduled · none" and had no way to learn why nothing had moved.
      */}
      <p class="dash-note" data-sale-detail>
        {state().detail}
      </p>
      {/*
        The live meter (Ever Pay spec 008 US3): while the slot runs, what it has earned so far,
        ticking from Ever Pay's own sync. The seller's headline; nothing renders without a meter.
      */}
      <Show when={slotIsRunning(props.slot, new Date())}>
        <SlotMeter slot={props.slot.id} side="seller" />
      </Show>
      {/*
        The number above is the SALE, not the payout: Ever Now's seller fee comes out of it, so the
        figure a seller sees here and the figure their wallet shows are different numbers about the
        same sale. The fee percentage is deliberately not repeated here — /pricing owns it, and a
        second copy in a row is a rate that can drift. What this line owes the reader is the
        direction and where the answer lives.
      */}
      <p class="dash-quiet" data-sale-net>
        {/* A trial's fee is passed on whole (D124), so the sentence about our fee would be false. */}
        {props.slot.trial_application_id
          ? "This is the trial's fee. All of it is yours, and "
          : "This is the sale price. Ever Now's seller fee comes out of it, and "}
        <a href={viewHref("wallet")}>your wallet</a> shows what you earned and when it becomes
        payable.
      </p>
      <BuyerContact slot={props.slot} />
      <RelayThread slot={props.slot} />
      {/*
        The seller half of D5. Two-sided means two sides: a review regime the buyer can write and
        the seller cannot is a rating system, and the ruling chose the double-blind two-sided
        model precisely to avoid one. The counterparty is named as "your buyer" rather than by handle — the buyer is
        an account, and D86 keeps their identity off the seller pages that do not need it.
      */}
      <FeedbackBlock slot={props.slot} counterparty="your buyer" />
    </li>
  );
}

/**
 * Sales — the seller's sold slots. A pending escrow names its silence deadline (D40.1): "the
 * money settles then unless the buyer objects" is a fact the seller plans around, not plumbing
 * to hide.
 *
 * A list rather than a table: every row carries a contact block and a relay
 * form, which are blocks rather than cells, and a table that grew a form per row would be a
 * layout fighting its content.
 */
/**
 * The line a capped panel puts under its heading — and nothing at all when it is showing
 * everything.
 *
 * Above the list rather than below it, because a reader who has scrolled fifty rows has already
 * formed a belief about how many there are; the correction has to arrive before the rows do. It
 * is `data-panel-ceiling` so an e2e can find it without matching prose.
 */
function PanelCeiling(props: {
  panel: PanelPage | undefined;
  noun: string;
  view: PanelName;
  resumed: boolean;
}) {
  const note = () => panelNote(props.panel, props.noun);
  const next = () => props.panel?.next ?? null;
  // Nothing at all on a panel that is showing everything from its newest row: a line that is
  // always there is a line nobody reads, and this one has to be noticed when it is true.
  const anything = () => note() !== null || next() !== null || props.resumed;
  return (
    <Show when={anything()}>
      <p class="dash-note" data-panel-ceiling>
        {note()}{" "}
        <Show when={next()}>
          {(cursor) => (
            <a href={panelHref(props.view, cursor())} data-panel-older>
              Show older
            </a>
          )}
        </Show>
        {/*
          The way back, and it is not optional. A "show older" with no companion is a corridor: a
          seller three pages into their own sales has no control on the page that returns them to
          the newest, and the browser's back button is not a product. It appears only once a cursor
          is in play, so the first page carries no control that would do nothing.

          A page-by-page BACK would need a stack of cursors in the URL; "newest" is the honest
          single-step version and says which step it takes.
        */}
        <Show when={props.resumed}>
          {" "}
          <a href={panelHref(props.view, null)} data-panel-newest>
            Back to newest
          </a>
        </Show>
      </p>
    </Show>
  );
}

function SalesPanel(props: {
  sales: readonly SlotSummary[];
  panel: PanelPage | undefined;
  resumed: boolean;
}) {
  return (
    <section id="dash-sales" class="dash-panel" data-dash-sales>
      <h2>Sales</h2>
      <PanelCeiling panel={props.panel} noun="sale" view="sales" resumed={props.resumed} />
      <Show
        when={props.sales.length > 0}
        fallback={
          // An empty state with the two doors out of it, rather than a sentence that only
          // restates the emptiness. Nothing has sold for one of exactly two reasons — there is no
          // listing, or nobody has found the page — and this panel cannot tell which, so it names
          // both and links to the panel that fixes each. "Your sales land here" was true and
          // useless: it told a seller with no listing to wait.
          <>
            <p class="dash-note">
              Nothing sold yet. A sale needs two things: a live listing, and a buyer who found your
              page.
            </p>
            <p class="dash-note">
              <a href={viewHref("sell")}>Check your listing</a> is live and priced, then{" "}
              <a href={viewHref("tags")}>claim rank on a board</a>: paid rank is how buyers find
              you.
            </p>
          </>
        }
      >
        {/*
          What the panel is a list OF, said above it, because a seller arrives here asking one
          question — where is my money — and the answer is a property of the whole list rather
          than of any row: nothing pays before the buyer's window to refuse has closed.
        */}
        {/*
          "Newest first" would be a lie told by the sort. The API orders these by `start_at DESC`,
          so a slot booked for next month sits above one happening this afternoon — the ordering is
          by WHEN THE TIME IS FOR, which is not when the sale happened. The overview's activity
          list already says it this way, and for the same reason.
        */}
        <p class="dash-note">
          Latest slot first, by when the time is booked for (UTC). Every sale waits out the buyer's
          window to tell us the time was not given before it becomes payable; each row says where it
          is in that.
        </p>
        <ul class="dash-purchases">
          <For each={props.sales}>{(slot) => <SaleRow slot={slot} />}</For>
        </ul>
      </Show>
    </section>
  );
}

/**
 * D3's payout ladder, in the order it is climbed: what each rung REQUIRES and what it buys. A
 * seller reading a delay is really asking "what would make this shorter?", and the answer is a
 * rung, not a support ticket.
 *
 * The hours here are the ruled ladder. The seller's OWN rung renders `guard_hours` from the wire
 * instead, so this list can never contradict the held line above it.
 *
 * The middle rung is a promise in the FUTURE tense, on purpose. The ID check is opt-in and paid
 * for by the seller who asks (a ruling amending D91(a)'s Ever Now-funded check; spec 026), and none of it is built: no opt-in exists, no charge is set, and
 * no badge renders anywhere. A rung that read as a control the seller could reach today would be
 * the same defect as a withdraw button over a rail that does not exist.
 */
const PAYOUT_TIERS = [
  {
    name: "New seller",
    requires: "Stripe Express KYC, the baseline every seller passes before any payout at all.",
    hours: 72,
  },
  {
    name: "ID verified",
    requires:
      "A Stripe Identity document check on top of KYC. Optional, not offered yet, and paid for by the seller who opts in, at a price shown first. A verified seller will carry an “ID verified” badge on their public page.",
    hours: 24,
  },
  {
    name: "Proven",
    requires: "A run of clean sales, no disputes, and an account old enough to have a record.",
    hours: 0,
  },
] as const;

/**
 * The guard in force, in words. Zero is its own sentence rather than "0 hours": a seller on the
 * top rung is not waiting a duration of nothing — they are not waiting.
 */
function guardText(hours: number): string {
  if (hours <= 0) return "transfers at win, with no guard to wait out";
  // "after it settles", not "after the settlement batch": the guard is measured from each
  // settlement today, and payout batching is the thing it will be applied to once payouts exist.
  // Naming a mechanism the code does not have is how a page starts lying about money.
  return `becomes payable ${hours} ${hours === 1 ? "hour" : "hours"} after it settles`;
}

/**
 * What a freeze is, in one clause beside the figure — never a duration.
 *
 * `guardText` above answers "when does this become payable"; this one must NOT, because nobody
 * knows: a refusal is resolved by a decision, not by waiting. Naming the number of sales is the
 * useful half, since it tells the seller how many rows in Sales to go and look at.
 */
function frozenText(sales: number): string {
  const count = sales === 1 ? "one sale" : `${sales} sales`;
  return `${count} a buyer says did not happen; not payable until that is decided`;
}

/** Where this seller stands, and what the rung above asks for. */
function ladderStanding(tier: Wallet["tier"]): string {
  const mine = PAYOUT_TIERS[tier];
  const next = PAYOUT_TIERS[tier + 1];
  if (!next) return `You are on ${mine.name}, the top rung. There is nothing above it.`;
  return `You are on ${mine.name}. Next up is ${next.name}: ${next.requires}`;
}

/**
 * The wallet (D2/D3/D50): what you have earned, what is payable, and what the wait is for.
 *
 * Three things this panel must never imply, each of which is a ruling:
 *
 *  1. **Ever Now is not holding your money (D2).** There is no Ever Now-held balance at all — this is a
 *     view over the ledger, and later over the seller's own connected account. The panel says so
 *     twice: once about the numbers, once beside the withdraw control, which is where a reader
 *     would otherwise assume a pot exists to draw from.
 *  2. **The withdraw button cannot pay you today.** Withdrawing on demand is not built (FR-033),
 *     and under D2 there is no Ever Now-held pot for it to draw from in the first place. So the
 *     control ships disabled, saying what it needs, with the reason beneath it — an enabled button
 *     that apologised afterwards would be the dishonest version of this.
 *
 *     What the reason beneath it must NOT say is "the payout rail is not built": the rail itself
 *     creates the receiving account, and `transfers::run_transfer` dispatches a settled sale
 *     without anyone pressing anything. The seller's door onto it is `/dashboard/payouts`, and a
 *     panel that called the whole rail absent would send a seller away from the five minutes of
 *     setup their money is waiting on.
 *  3. **The hold is on the BATCH, not the slot (D50).** A guard measured against a 6-minute block
 *     would be absurd, and tier 2's transfer-at-win being off the table for very short blocks is a
 *     rate-limit and cost fact, not a judgement about the seller. Both are said in those terms.
 */
/**
 * `GET /v1/my/keys` — the operator's own credentials.
 *
 * `null` covers two states that are not failures (no session, and an API that does not mount the
 * route), and the panel says so rather than rendering an empty list that would read as "you have no
 * keys" in both cases.
 */
const loadApiKeys = query(async () => {
  "use server";
  const { apiKeys } = await import("~/server/my");
  return apiKeys();
}, "my-api-keys");

/**
 * Issue one API key.
 *
 * The caps arrive as DOLLARS from the form and go to the API as minor units, exactly like every
 * other money field on this page. An unparseable field is sent as `0`, which the API refuses with
 * the sentence naming the rule — rather than being coerced here into a number the operator did not
 * type. Coercing would be the failure this whole surface exists to prevent: a cap the operator did
 * not choose is not a cap they set.
 */
const issueKeyAction = action(async (form: FormData) => {
  "use server";
  const { issueApiKey } = await import("~/server/my");
  const perBid = parseDollarsToMinor(String(form.get("per_bid_max") ?? ""));
  const perDay = parseDollarsToMinor(String(form.get("per_day_max") ?? ""));
  // A cap that did not parse is refused HERE, with the parser's own sentence about what was
  // expected. Sending a zero instead would be refused by the API too, but with a message about
  // caps rather than about the number the operator typed — and "0 is not a cap" is the wrong
  // lesson for somebody who typed `$5.001`.
  if (!perBid.ok) return { ok: false as const, error: `Per-purchase limit: ${perBid.error}` };
  if (!perDay.ok) return { ok: false as const, error: `Daily limit: ${perDay.error}` };
  const typed = String(form.get("approval_threshold") ?? "").trim();
  const threshold = typed === "" ? null : parseDollarsToMinor(typed);
  if (threshold && !threshold.ok) {
    return { ok: false as const, error: `Ask-me-first line: ${threshold.error}` };
  }
  return issueApiKey({
    name: String(form.get("name") ?? "").trim(),
    per_bid_max_minor: perBid.minor,
    per_day_max_minor: perDay.minor,
    // Absent rather than zero when the optional field is empty: an operator who left it blank
    // asked for no such line, and zero would be a threshold of nothing (which the API refuses).
    ...(threshold?.ok ? { approval_threshold_minor: threshold.minor } : {}),
  });
}, "issue-api-key");

/** Revoke one. Never a delete — the row and its spend history stay on the list. */
const revokeKeyAction = action(async (form: FormData) => {
  "use server";
  const { revokeApiKey } = await import("~/server/my");
  return revokeApiKey(String(form.get("id") ?? ""));
}, "revoke-api-key");

/**
 * `GET /v1/my/webhooks` — where this account's events are sent.
 *
 * `null` covers the same two non-failures the key list's does, and the desk below says which.
 */
const loadWebhooks = query(async () => {
  "use server";
  const { webhookEndpoints } = await import("~/server/my");
  return webhookEndpoints();
}, "my-webhooks");

/**
 * Register an endpoint.
 *
 * The types field is split on commas here rather than sent as one string, because the API takes a
 * list and "a, b" as a single type would be accepted, stored, and then match nothing — a filter
 * that silently receives nothing is the exact failure an empty filter was designed to avoid.
 * An empty field sends an empty list, which the API reads as EVERY type.
 */
const registerWebhookAction = action(async (form: FormData) => {
  "use server";
  const { registerWebhook } = await import("~/server/my");
  const types = String(form.get("event_types") ?? "")
    .split(",")
    .map((type) => type.trim())
    .filter((type) => type !== "");
  return registerWebhook({ url: String(form.get("url") ?? "").trim(), event_types: types });
}, "register-webhook");

/** Turn one off. Never a delete — every attempt made to it stays readable. */
const disableWebhookAction = action(async (form: FormData) => {
  "use server";
  const { disableWebhook } = await import("~/server/my");
  return disableWebhook(String(form.get("id") ?? ""));
}, "disable-webhook");

/** The failed half of a registration, or `undefined` — same narrowing shape as the key desk's. */
function failedWebhook(result: RegisteredWebhook): { readonly error: string } | undefined {
  return result.ok ? undefined : result;
}

/** The successful half — the one moment the signing secret exists outside the server. */
function mintedWebhook(
  result: RegisteredWebhook,
): { readonly url: string; readonly secret: string } | undefined {
  return result.ok ? result : undefined;
}

/**
 * The webhook desk, inside Developers because it is the same audience and the same promise.
 *
 * ## Why an operator wants this rather than polling
 *
 * A sale happens when a buyer decides, not when your script next looks. Polling `/v1/my/overview`
 * every minute is a minute of latency and a request a minute forever; a webhook is the event, once,
 * when it happens — and `GET /v1/events` is there for the hour your receiver was down.
 *
 * ## The secret is shown once, and the page says so before it is minted
 *
 * Nothing stores it in a readable form, so this response is the only sight of it. Saying that
 * AFTER the fact would be an apology; it is said in the form's own prose, beside the button, where
 * somebody about to click can still decide to have their clipboard ready.
 *
 * ## Why the types field is empty by default and that is not laziness
 *
 * An empty filter means EVERY type. The cautious-looking default — a filter listing what exists
 * today — is the one that goes quiet: the day an event type is added, an endpoint that enumerated
 * the old list stops hearing about the new thing and looks, from the operator's side, exactly like
 * a broken integration. So the default receives everything and the field narrows it.
 */
function WebhooksDesk() {
  const data = createAsync(() => loadWebhooks(), { deferStream: true });
  const registered = useSubmission(registerWebhookAction);
  const disabled = useSubmission(disableWebhookAction);
  return (
    <div data-dash-webhooks>
      <h3>Webhooks</h3>
      <p class="dash-note">
        We post your account's events (a sale, a bid that took the lead, a refund) to a URL you own,
        as they happen. Every delivery is signed to the{" "}
        <a href="https://www.standardwebhooks.com/" rel="noreferrer">
          Standard Webhooks
        </a>{" "}
        specification, so any off-the-shelf library verifies it.
      </p>

      <Show
        when={data()}
        fallback={
          <p class="dash-note" data-webhooks-unavailable>
            Your endpoints could not be read just now. Nothing has changed about where your events
            are going: this panel could not list them.
          </p>
        }
      >
        {(hooks) => (
          <>
            <Show when={registered.result}>
              {(result) => (
                <Switch>
                  <Match when={failedWebhook(result())}>
                    {(failure) => (
                      <p class="dash-error" role="alert">
                        {failure().error}
                      </p>
                    )}
                  </Match>
                  <Match when={mintedWebhook(result())}>
                    {(made) => (
                      <div class="dash-callout" data-webhook-minted>
                        <p>
                          Registered <code>{made().url}</code>. Its signing secret:
                        </p>
                        <p>
                          <code data-webhook-secret>{made().secret}</code>
                        </p>
                        <p class="dash-note">
                          This is the only time it is shown, and nobody can read it back, us
                          included. If you lose it, disable this endpoint and register another.
                        </p>
                      </div>
                    )}
                  </Match>
                </Switch>
              )}
            </Show>

            <form action={registerWebhookAction} method="post" class="dash-form dash-details">
              <label for="webhook-url">Where to send them</label>
              <input
                id="webhook-url"
                name="url"
                type="url"
                required
                placeholder="https://example.com/hooks/ever_now"
              />
              <p class="dash-note">
                An <code>https</code> address. Plain <code>http</code> is refused: the signature
                proves who sent a payload, it does not hide it from anybody watching the wire.
              </p>

              <label for="webhook-types">Which events (optional)</label>
              <input
                id="webhook-types"
                name="event_types"
                type="text"
                placeholder="time.slot_won, money.refund_settled"
              />
              <p class="dash-note">
                Comma-separated. Leave it empty to receive every type, including ones added later.
              </p>

              <button type="submit">Register endpoint</button>
              <p class="dash-note">
                The signing secret appears once, on the next screen. Have somewhere to put it.
              </p>
            </form>

            <Show
              when={hooks().endpoints.length > 0}
              fallback={
                <p class="dash-note" data-webhooks-empty>
                  No endpoints yet. Nothing is being sent anywhere.
                </p>
              }
            >
              <ul class="dash-list" data-webhook-list>
                <For each={hooks().endpoints}>
                  {(endpoint) => (
                    <li
                      data-webhook-row
                      data-webhook-disabled={endpoint.disabled_at ? "yes" : "no"}
                    >
                      <p>
                        <code>{endpoint.url}</code>
                        <Show when={endpoint.disabled_at}>
                          {" "}
                          <span data-webhook-state>disabled</span>
                        </Show>
                      </p>
                      <p class="dash-note">
                        {endpoint.event_types.length === 0
                          ? "Every event type"
                          : endpoint.event_types.join(", ")}
                      </p>
                      <Show when={!endpoint.disabled_at}>
                        <form action={disableWebhookAction} method="post" class="dash-inline-form">
                          <input type="hidden" name="id" value={endpoint.id} />
                          <button type="submit">Disable</button>
                        </form>
                      </Show>
                    </li>
                  )}
                </For>
              </ul>
              <p class="dash-note">
                A disabled endpoint stays on this list. We disable one ourselves after it refuses
                five deliveries in a row (eight attempts each, the last a day apart).
              </p>
            </Show>
            <Show when={disabled.result?.ok === false}>
              <p class="dash-error" role="alert">
                {disabled.result?.ok === false ? disabled.result.error : ""}
              </p>
            </Show>
          </>
        )}
      </Show>
    </div>
  );
}

/**
 * The failed half of an issue result, or `undefined`.
 *
 * Solid's `Show` hands its child the whole union rather than a narrowed branch, so a `.error`
 * read straight off the accessor does not compile. One predicate per branch keeps the narrowing
 * where TypeScript can see it and keeps the markup free of ternaries that repeat the check.
 */
function failedIssue(result: IssuedApiKey): { readonly error: string } | undefined {
  return result.ok ? undefined : result;
}

/** The successful half — the one moment the raw credential exists outside the server. */
function mintedKey(result: IssuedApiKey): { readonly key: string } | undefined {
  return result.ok ? result : undefined;
}
/**
 * The Developers panel — where an operator issues the credential their agent acts under.
 *
 * ## Why this surface exists at all, and why only here
 *
 * A key is deliberately NARROWER than the session that issued it. It can read this account, place
 * bids, buy rank and pay at the checkout, all inside two limits; it cannot change the profile, the
 * seller declaration, the picture, the handle, where payouts go, or any key — those answer
 * `403 console_only` to a credential and are reachable only by a signed-in person. This panel is the
 * "signed-in person" half of that arrangement. Putting the same controls on the API would dissolve
 * the guarantee, which is exactly why they are not there.
 *
 * ## Why nothing in the cap fields is pre-filled
 *
 * The ruling is explicit that a form "may suggest values; it may not pre-fill them into a
 * submittable state" — a pre-filled field somebody tabs past is a default wearing a costume, and the
 * operator would never have decided anything. So both cap inputs ship EMPTY with `required`, and the
 * suggestion is prose beside them that a person reads and types. The API refuses a missing cap
 * independently of this form, so the discipline survives a client that ignores the page entirely.
 */
function DevelopersPanel() {
  const data = createAsync(() => loadApiKeys(), { deferStream: true });
  const issued = useSubmission(issueKeyAction);
  const revoked = useSubmission(revokeKeyAction);
  return (
    <section id="dash-developers" class="dash-panel" data-dash-developers>
      <h2>Developers</h2>
      <p class="dash-note">
        An agent acts under a key you issue here, not under your sign-in. A key can read this
        account and buy inside the two limits you set. It cannot change your profile, your picture,
        your handle, where your payouts go, or any key (its own included).
      </p>

      <Show
        when={data()}
        fallback={
          <p class="dash-note" data-keys-unavailable>
            Your keys could not be read just now. Nothing has changed about the ones you hold: this
            panel could not list them.
          </p>
        }
      >
        {(keys) => (
          <>
            <h3>Issue a key</h3>
            <p class="dash-note">
              Both limits are required. Somewhere to start: a per-purchase limit around what you
              would let the agent spend without asking, and a daily limit a few times that.
            </p>
            <form action={issueKeyAction} method="post" class="dash-form dash-details">
              <label for="key-name">Name</label>
              <input
                id="key-name"
                name="name"
                type="text"
                maxlength="60"
                required
                placeholder="atlas-prod"
              />

              <label for="key-per-bid">Most one purchase may be</label>
              <input
                id="key-per-bid"
                name="per_bid_max"
                type="text"
                inputmode="decimal"
                required
                aria-describedby="key-per-bid-note"
              />
              <p id="key-per-bid-note" class="dash-note">
                In dollars. A single bid or rank claim above this is refused, and the agent is told
                which limit stopped it.
              </p>

              <label for="key-per-day">Most it may spend in a day</label>
              <input
                id="key-per-day"
                name="per_day_max"
                type="text"
                inputmode="decimal"
                required
                aria-describedby="key-per-day-note"
              />
              <p id="key-per-day-note" class="dash-note">
                In dollars, over a rolling {keys().window_hours} hours rather than a calendar day.
                It must be at least the per-purchase limit.
              </p>

              <label for="key-threshold">Ask me first above (optional)</label>
              <input
                id="key-threshold"
                name="approval_threshold"
                type="text"
                inputmode="decimal"
                aria-describedby="key-threshold-note"
              />
              <p id="key-threshold-note" class="dash-note">
                In dollars, and never more than the per-purchase limit. Above this line the key is
                refused and you make that purchase yourself, signed in. Leave it empty for no such
                line.
              </p>

              <button type="submit">Issue key</button>
            </form>

            <Show when={issued.result}>
              {(result) => (
                <Switch>
                  <Match when={failedIssue(result())}>
                    <p class="dash-error" role="alert" data-key-error>
                      {failedIssue(result())?.error ?? ""}
                    </p>
                  </Match>
                  <Match when={mintedKey(result())}>
                    {/*
                      The one moment this value exists outside the server. Only its SHA-256 was
                      stored, so nothing can show it again — which is why the copy says so here,
                      rather than leaving somebody to discover it by reloading the page.
                    */}
                    <div class="dash-callout" data-key-issued>
                      <h4>Copy this now: it is shown once</h4>
                      <p>
                        <code data-issued-key>{mintedKey(result())?.key ?? ""}</code>
                      </p>
                      <p class="dash-note">
                        Ever Now stored only a hash of it, so this page cannot show it to you again
                        and neither can any other. If you lose it, revoke the key and issue another.
                        Give it to your agent as <code>Authorization: Bearer {keys().prefix}…</code>
                      </p>
                    </div>
                  </Match>
                </Switch>
              )}
            </Show>

            <h3>Your keys</h3>
            <Show
              when={keys().keys.length > 0}
              fallback={
                <p class="dash-note" data-keys-empty>
                  No keys yet. A key can be issued once your account is activated by its first
                  purchase, which proves a person and a payment method stand behind the agent.
                </p>
              }
            >
              <ul class="dash-list" data-key-list>
                <For each={keys().keys}>
                  {(key) => (
                    <li data-key-row data-key-revoked={key.revoked_at ? "yes" : "no"}>
                      <p>
                        <strong>{key.name}</strong> <code>{key.prefix}…</code>
                        <Show when={key.revoked_at}>
                          {" "}
                          <span data-key-state>revoked</span>
                        </Show>
                      </p>
                      <p class="dash-note">
                        Up to {minorToDollars(key.per_bid_max_minor)} {key.currency} per purchase,{" "}
                        {minorToDollars(key.per_day_max_minor)} {key.currency} per day
                        <Show when={key.approval_threshold_minor}>
                          {(threshold) => <> · asks you above {minorToDollars(threshold())}</>}
                        </Show>
                        {" · "}
                        {key.last_used_at
                          ? `last used ${utcStamp(key.last_used_at)}`
                          : "never used"}
                      </p>
                      <Show when={keyUsage(key, keys().window_hours)}>
                        {(usage) => (
                          <p class="dash-note" data-key-usage>
                            {usage()}
                          </p>
                        )}
                      </Show>
                      <Show when={!key.revoked_at}>
                        <form action={revokeKeyAction} method="post" class="dash-inline-form">
                          <input type="hidden" name="id" value={key.id} />
                          <button type="submit">Revoke</button>
                        </form>
                      </Show>
                    </li>
                  )}
                </For>
              </ul>
              <p class="dash-note">
                A bid or a purchase counts from the moment the key makes it, also when it is outbid
                or never paid. A revoked key stays on this list with everything it spent.
              </p>
            </Show>
            <Show when={revoked.result?.ok === false}>
              <p class="dash-error" role="alert">
                {revoked.result?.ok === false ? revoked.result.error : ""}
              </p>
            </Show>
          </>
        )}
      </Show>

      {/*
        Outside the keys `Show`, deliberately. The two desks fail independently — an API that
        cannot list your keys can still list your endpoints — and nesting this inside that
        fallback would make one unreadable list hide the other entirely, which reads as "webhooks
        do not exist here" rather than "your keys could not be read".
      */}
      <WebhooksDesk />
    </section>
  );
}

function WalletPanel() {
  // `deferStream` for the same reason the page uses it: whether this panel exists is decided
  // before the response streams, never patched in after.
  const data = createAsync(() => loadWallet(), { deferStream: true });
  return (
    <Show when={data()}>
      {(wallet) => (
        <section id="dash-wallet" class="dash-panel" data-dash-wallet>
          <h2>Wallet</h2>
          <p class="dash-note">
            What you have earned selling time, and when it becomes payable. Ever Now holds no money
            on your behalf: this is a view of what you are owed, not a balance to spend.
          </p>
          {/*
            A wallet that has never been paid into is four `$0.00`s and a ladder — the grid of
            zeroes `statTiles` refuses to render on the overview, for the same reason: zero is not
            a fact about you, it is the absence of one. Said once, at the top, so the figures below
            read as the shape of the thing rather than as a report on your money. The ladder stays:
            what the wait WILL be is the one useful thing this panel can tell a seller with no
            sales yet.
          */}
          <Show when={wallet().earned_minor === 0 && wallet().trial_fees_minor === 0}>
            <p class="dash-note" data-wallet-empty>
              Nothing has been earned on this handle yet, so every figure below is zero. Your first
              sale starts in <a href={viewHref("sales")}>your sales</a>.
            </p>
          </Show>
          <dl class="dash-facts">
            <div class="fact">
              <dt>Earned (lifetime)</dt>
              <dd class="dash-amount" data-wallet-earned>
                {moneyMinor(wallet().earned_minor, wallet().currency)}
              </dd>
            </div>
            {/*
              Apart from Earned, because a trial's fee is not a price of time and takes no part in
              the boards. Shown only when there is one: most sellers never offer a trial.
            */}
            <Show when={wallet().trial_fees_minor > 0}>
              <div class="fact">
                <dt>Trial fees</dt>
                <dd data-wallet-trial-fees>
                  <span class="dash-amount">
                    {moneyMinor(wallet().trial_fees_minor, wallet().currency)}
                  </span>
                  <span class="dash-quiet">
                    {" "}
                    · nothing taken out, and the wait starts with the trial
                  </span>
                </dd>
              </div>
            </Show>
            <div class="fact">
              <dt>Available now</dt>
              <dd class="dash-amount" data-wallet-available>
                {moneyMinor(wallet().available_minor, wallet().currency)}
              </dd>
            </div>
            <div class="fact">
              <dt>Held</dt>
              <dd data-wallet-held>
                <span class="dash-amount">
                  {moneyMinor(wallet().held_minor, wallet().currency)}
                </span>
                <span class="dash-quiet"> · {guardText(wallet().guard_hours)}</span>
              </dd>
            </div>
            {/*
              🔑 The frozen figure, so the two parties are told the same thing about the same
              money.

              When a buyer refuses a sale, the buyer's Purchases panel reads "The seller is not
              paid while this is open" and the seller's own Sales row reads "This sale is not paid
              out while that is open" — and that row sends the seller HERE for the payable date.
              Without this line the panel would say "Earned $58.50 · Held $58.50 — becomes
              payable 72 hours after it settles", because every figure on it is derived from the
              ledger and a refusal deliberately moves no money.

              It is its own line rather than folded into Held, because the two resolve differently
              and the difference is the whole point: a hold runs out on a clock, and a refusal runs
              out when somebody decides. Folded into Held, the refused money would move into
              "Available now" after 72 hours, on the panel a seller reads to find out what they
              can draw.

              Shown only when it is non-zero, like Paid out: a permanent "$0.00 frozen" line would
              teach every seller with no dispute to read this panel as a place where money gets
              frozen.
            */}
            <Show when={wallet().frozen_minor > 0}>
              <div class="fact">
                <dt>Frozen by a refusal</dt>
                <dd data-wallet-frozen>
                  <span class="dash-amount">
                    {moneyMinor(wallet().frozen_minor, wallet().currency)}
                  </span>
                  <span class="dash-quiet"> · {frozenText(wallet().frozen_slots)}</span>
                </dd>
              </div>
            </Show>
            {/*
              Shown only once money has actually left AND STAYED GONE, because a permanent
              "$0.00 paid out" line reads as a promise the rail cannot keep yet. Once it is
              non-zero it must be here: without it, Earned minus Available has no visible
              explanation and the difference looks like money the page lost.

              "Stayed gone" is the API's word, not this page's. A transfer the rail declined is
              reversed, and the pair nets to nothing in `paid_out_minor` — so this row no longer
              appears for a seller whose payout bounced, which would tell somebody who
              had received nothing that they had been paid.
            */}
            <Show when={wallet().paid_out_minor > 0}>
              <div class="fact">
                <dt>Paid out</dt>
                <dd class="dash-amount" data-wallet-paid-out>
                  {moneyMinor(wallet().paid_out_minor, wallet().currency)}
                </dd>
              </div>
            </Show>
          </dl>
          {/*
            How the figures relate — the question the panel provoked and never answered.
            A seller whose Available is smaller than their Earned had no way to see why, and once
            Paid out is non-zero the gap has two causes at once. The identity is the API's, stated
            on `WalletView` and enforced there (`held_minor` and `frozen_minor` are each capped at
            the balance and their overlap subtracted once, so `available = balance − (held ∪
            frozen)` holds exactly); this line quotes it rather than recomputing it, and
            `balance_minor` is read off the wire like every other figure.

            The sentence NAMES the freeze when there is one. A reconciliation that said "that
            splits in two" beside three figures would be the panel failing to add up in front of
            the person whose money it is.
          */}
          <p class="dash-note" data-wallet-reconciliation>
            {wallet().trial_fees_minor > 0
              ? "Earned and trial fees, less paid out, leave"
              : "Earned less paid out leaves"}{" "}
            <b data-wallet-balance>{moneyMinor(wallet().balance_minor, wallet().currency)}</b> still
            owed to you.{" "}
            <Show
              when={wallet().frozen_minor > 0}
              fallback={
                <>
                  That splits in two: what is past its wait is available, the rest is held. Nothing
                  goes missing between the figures.
                </>
              }
            >
              Of that, <b>{moneyMinor(wallet().frozen_minor, wallet().currency)}</b> is frozen while
              a buyer's refusal is open: it is not available, and it stays here until the refusal is
              decided. The rest splits as usual: what is past its wait is available, and what is not
              is held.
            </Show>
          </p>
          {/* D50 — the guard is on the batch, not the slot. The ruling's identifier is not in
              the sentence below, on the panel where a seller is working out when they get paid. */}
          <p class="dash-note">
            The wait attaches to the settled money rather than to any one slot: a 72-hour hold
            measured against a 6-minute block would be absurd, so the guard runs from when money
            settled and will be applied to the payout batch it goes out in.
          </p>
          {/* D50 is the ladder that makes a 6-minute block a real rung, and so makes the
              slot-relative version of this hold absurd. The seller cannot open D50. */}
          <h3>Payout speed</h3>
          <ol class="dash-ladder dash-wallet-tiers" data-wallet-ladder>
            <For each={PAYOUT_TIERS}>
              {(rung, index) => {
                const mine = () => index() === wallet().tier;
                return (
                  <li data-wallet-tier={index()} aria-current={mine() ? "step" : undefined}>
                    <strong>{rung.name}</strong>
                    {/* Never colour alone: the rung you are on says so in words (WCAG 1.4.1). */}
                    <Show when={mine()}>
                      <span class="dash-tier-now">You are here</span>
                    </Show>
                    <span class="dash-quiet">
                      {" "}
                      {rung.requires} Money {guardText(mine() ? wallet().guard_hours : rung.hours)}.
                    </span>
                    {/*
                      D50, in the terms the ruling demands: a transfer per win is a rate-limit and
                      per-transfer cost problem, so short blocks stay batched. Said here so it can
                      never read as a verdict on the seller.
                    */}
                    <Show when={rung.hours === 0}>
                      <span class="dash-quiet">
                        {" "}
                        Transfer at win is not offered on very short blocks: one transfer per sale
                        runs into the payment network's rate limits and its per-transfer cost, so
                        short blocks stay batched. That is plumbing, not a judgement about you.
                      </span>
                    </Show>
                  </li>
                );
              }}
            </For>
          </ol>
          <p class="dash-note" data-wallet-next>
            {ladderStanding(wallet().tier)}
          </p>
          <h3>Withdraw</h3>
          {/*
            The label names the REAL reason it is dead: the rail does not exist. "Needs KYC" would
            be false for anyone already on rung 2 or 3 — they passed it — and worse, it would imply
            that finishing KYC lets money leave today, which is exactly what D2 forbids this page
            from suggesting.
          */}
          <button type="button" class="dash-withdraw" disabled data-wallet-withdraw>
            Withdraw (not built yet)
          </button>
          {/*
            This paragraph does not open "The payout rail is not built yet". That is not
            true: `crates/checkout/src/payouts.rs` creates the receiving account and mints the
            rail's onboarding link, and `transfers::run_transfer` dispatches a settled sale's
            money at refusal-window close. What a transfer needs is the seller's half: a
            destination, connected through the door below. Without one, every transfer comes back
            `no receiving position on file` and parks.

            Two facts are kept apart here. Withdrawing ON DEMAND is not built (FR-033, and the
            button above says so). Where the money goes is built, and is the one that blocks every
            payout until it is done.
          */}
          <p class="dash-note">
            Withdrawing on demand is not built yet. Instead, once you have told the payment rail
            where to send it, a settled sale moves to your own bank automatically through Stripe
            Express, which is also where identity verification happens. Ever Now holds no balance
            for you, so there is nothing here to cash out.
          </p>
          <p class="dash-note">
            <a href="/dashboard/payouts" data-wallet-payouts>
              Set up where your money goes
            </a>
            . Until a destination is connected there is nowhere to send a settled sale, and the
            transfer is refused rather than held.
          </p>
        </section>
      )}
    </Show>
  );
}

/**
 * One purchased slot. While the buyer's answer is still owed, this row IS the gate (spec 005):
 * the question — verbatim from the API when the payload carries it, otherwise the ruled wording
 * exactly, because D40 names "are you satisfied?" as the drift to prevent: the question is
 * whether the time was GIVEN, never whether it was good — then the controls. After either action
 * the overview revalidates, so the row shows what the gate now IS, not what the click hoped.
 *
 * # Which controls, and why not always both
 *
 * This row does not render on `release_state === "pending"` alone, which would show it only on
 * an ESCROWED purchase — the seller's opt-in, which defaults off and which 53 of 60 seeded slots do
 * not have. The ordinary buyer was told at checkout that they could refuse, and then shown no way
 * to. `refusalState` decides now (`~/dashboard/refusal`), and the two states differ:
 *
 * - `pending` — the gate is holding the seller's settle. **Confirm and Dispute.**
 * - `open` — a settled sale inside D79's window. **Dispute alone:** "confirm" on this lane would
 *   only mean paying the seller early, and there is nothing to pay early because the settle
 *   happened at the sale. `confirm_release` is escrow-only for that reason and answers `409`
 *   here, so rendering the button would be offering a control that cannot work.
 */
/**
 * Two-sided post-slot feedback, on whichever row the reader is looking at (D5, D50).
 *
 * # Why one component serves both parties
 *
 * D5 gives the two sides the same window, the same scale and the same blind. `refusal.ts` next
 * door exists because one condition got written twice and was wrong in both copies; this is the
 * same shape of control and it gets one copy from the start. The row it sits in supplies the noun
 * — "this seller" or "this buyer" — and nothing else differs.
 *
 * # What it says before it can be used, and why that is the point
 *
 * A block that has not ended shows the sentence and no form. The alternative — rendering nothing
 * until the window opens — is how a promised control becomes invisible: the seller reads about
 * two-sided feedback on /sell, finds no trace of it on their own dashboard, and concludes it does
 * not exist. It does; it is not their turn yet, and the row says so.
 *
 * # The blind is stated, not implied
 *
 * "Neither of you sees the other's review until you have both written one" is on the form, because
 * a reviewer who does not know that writes a different review — the whole reason D5 chose this
 * model is that a visible-first review is a threat and the answer to it is a reply.
 *
 * # What this page does NOT decide
 *
 * Whether this side has already reviewed, and whether the pair has revealed. Both live on
 * `GET /v1/slots/{id}/feedback`, which the dashboard's single-request overview does not carry —
 * so a second submission is answered by the API with a message the reviewer reads, rather than
 * pre-empted by a form this page hides on a guess. That is the honest trade at this size: the
 * control always works, and the refusal is legible.
 */
function FeedbackBlock(props: { slot: PurchaseSummary; counterparty: string }) {
  const submitting = useSubmission(
    leaveFeedbackAction,
    ([form]) => form.get("slot") === props.slot.id,
  );
  const state = () => feedbackState(props.slot, new Date());
  const closes = () => feedbackClosesAt(props.slot);
  return (
    <div class="dash-feedback" data-feedback={state()}>
      <Show when={state() === "early"}>
        <p class="dash-quiet" data-feedback-early>
          {props.slot.pool ? "When your hours have ended" : "When this block is over"} you and{" "}
          {props.counterparty} can review each other. Neither of you sees the other's review until
          you have both written one.
        </p>
      </Show>
      <Show when={state() === "open"}>
        <form action={leaveFeedbackAction} method="post" class="dash-inline-form">
          <input type="hidden" name="slot" value={props.slot.id} />
          <p class="dash-note" data-feedback-blind>
            Review {props.counterparty}. Neither of you sees the other's review until you have both
            written one, or until the window closes.
          </p>
          <Show when={closes()}>
            {(at) => (
              <p class="dash-quiet" data-feedback-closes>
                Open until {utcStamp(at())}.
              </p>
            )}
          </Show>
          <label for={`feedback-rating-${props.slot.id}`}>Rating, 1 to 5</label>
          <select id={`feedback-rating-${props.slot.id}`} name="rating" required>
            <For each={[5, 4, 3, 2, 1]}>
              {(score) => <option value={String(score)}>{score}</option>}
            </For>
          </select>
          <label for={`feedback-comment-${props.slot.id}`}>What happened? (optional)</label>
          <input
            id={`feedback-comment-${props.slot.id}`}
            name="comment"
            type="text"
            autocomplete="off"
          />
          <button type="submit" disabled={submitting.pending}>
            Leave review
          </button>
        </form>
        <Show when={errorOf(submitting.result)}>
          {(message) => <ActionError message={message()} />}
        </Show>
      </Show>
      {/*
        OUTSIDE the "open" branch, deliberately. The API's verdict on a review already written is
        not a property of whether the form is still there — the window can close between the
        submission and the next render, and the sentence explaining that a review carries no
        public weight (FR-041) must not vanish with the control that produced it.
      */}
      <Show when={noticeOf(submitting.result)}>
        {(message) => <ActionNotice message={message()} />}
      </Show>
    </div>
  );
}

function PurchaseRow(props: { accountId: string; slot: PurchaseSummary }) {
  const confirming = useSubmission(
    confirmSlotAction,
    ([form]) => form.get("slot") === props.slot.id,
  );
  // Scoped to THIS row, like its neighbours: an unscoped submission would put one row's
  // refusal under every purchase on the page.
  const cancelling = useSubmission(
    cancelSlotAction,
    ([form]) => form.get("slot") === props.slot.id,
  );
  const disputing = useSubmission(
    disputeSlotAction,
    ([form]) => form.get("slot") === props.slot.id,
  );
  // Read once per render rather than per branch: two `new Date()` calls could straddle the close
  // and render a question with no control under it.
  // Two reads, because there are two rules. `gate()` is the one-token summary and feeds the
  // `data-gate` attribute; `offer()` is what each CONTROL is gated on. Inferring two controls
  // from one token is the defect this row carried at both ends of D79's window.
  const gate = () => refusalState(props.slot, new Date());
  const offer = () => gateOffer(props.slot, new Date());
  const state = () => purchaseState(props.slot, new Date());
  return (
    // Keyed like a sale row: the slot id is the only stable handle a test — or a link — has on one
    // purchase, and the buyer's own bookings are not a disclosure to the buyer.
    <li class="dash-purchase" data-purchase={props.slot.id}>
      <p class="dash-purchase-line">
        <a href={profilePath(props.slot.seller)}>{props.slot.seller}</a>
        <span class="dash-when">
          {slotRange({ start: props.slot.start_at, end: props.slot.end_at })}
        </span>
        <span class="dash-amount">{moneyMinor(props.slot.amount_minor, props.slot.currency)}</span>
        {/*
          What actually left the card, beside what was bid. `charged_minor` is the captured sum —
          bid plus the 5% buyer fee — and it has been on the wire since the row existed while the
          panel rendered only `amount_minor`. So a buyer who paid $27.30 read "$26.00" here and
          could not reconcile this page against their statement. Shown only when the two differ,
          because "$26.00 · you paid $26.00" says one thing twice; `null` (a purchase recorded
          before the charge was) renders neither, rather than a zero.
        */}
        <Show
          when={
            props.slot.charged_minor !== null &&
            props.slot.charged_minor !== props.slot.amount_minor
          }
        >
          <span class="dash-quiet" data-purchase-charged={props.slot.charged_minor ?? undefined}>
            you paid {moneyMinor(props.slot.charged_minor ?? 0, props.slot.currency)} with the buyer
            fee
          </span>
        </Show>
        <BookingState state={state()} />
        <Show when={props.slot.receipt}>
          {(receipt) => (
            <a href={receiptPath(receipt())} data-purchase-receipt>
              Receipt
            </a>
          )}
        </Show>
      </p>
      {/* The live meter, summarised on the buyer's side (Ever Pay spec 008 US3). */}
      <Show when={!props.slot.pool && slotIsRunning(props.slot, new Date())}>
        <SlotMeter slot={props.slot.id} side="buyer" />
      </Show>
      {/*
        The state in a sentence, on every row — including two that the raw tokens cannot tell
        apart: a slot that has not started yet and one whose refusal window has closed both carry
        "scheduled · none".
      */}
      <p class="dash-note" data-purchase-detail>
        {state().detail}
        <Show when={props.slot.pool && props.slot.release_state !== "void"}>
          {" "}
          <a href={hoursHref(props.slot.id)}>See each day's hours</a>
        </Show>
      </p>
      {/*
        The message channel opens at settlement, and before then the buyer sees no relay box at
        all. Saying so is the buyer's half of `BuyerContact`'s pending sentence on the sales side —
        without it, a buyer looking for a way to reach the seller they just paid finds an absence
        and reads it as a broken page.
      */}
      <Show when={awaitsSettlement(props.slot)}>
        <p class="dash-quiet" data-purchase-settling>
          Your payment is still settling. The message channel to this seller opens on this row when
          it does.
        </p>
      </Show>
      {/*
        The settled counterpart of the sentence above, and the buyer's half of what D86 gives the
        seller: once the exchange has happened, an agent's buyer is told how to USE what they
        bought. It sits above the gate deliberately — the gate asks whether the seller gave you the
        time, and a buyer cannot answer that question until they have been told how to take it.
      */}
      <SellerAccessBlock slot={props.slot} />
      {/*
        D74 §2.10's free cancellation, and it sits ABOVE the refusal gate because the two can never
        both be offered: this one closes strictly before `start_at` and the gate opens at `end_at`.
        Without it, a buyer holding a block they no longer want has one exit: sit it out and then
        REFUSE the sale. That puts
        a refusal on the seller's record for something the ruling calls free and no-fault, and the
        seller only learns their hour was never wanted at `end_at`.

        `cancelState` decides whether to offer it, and fails closed on every uncertainty — an
        unreadable date, an answered gate, or the settle-at-sale lane, where cancelling would need
        a credit reversal that is not built and the API refuses in those words. A control that
        answers 409 at the moment somebody needs it is worse than no control.
      */}
      <Show when={cancelState(props.slot, new Date()) === "open"}>
        <div class="dash-cancel" data-purchase-cancel>
          <form action={cancelSlotAction} method="post" class="dash-inline-form">
            <input type="hidden" name="slot" value={props.slot.id} />
            <button type="submit" disabled={cancelling.pending}>
              {cancelling.pending ? "Cancelling…" : CANCEL_LABEL}
            </button>
          </form>
          <p class="dash-quiet">{props.slot.pool ? CANCEL_HOURS_NOTE : CANCEL_NOTE}</p>
          {/*
            The API's refusal, verbatim. Its three shapes — the block has started, the sale is
            already answered, the sale paid the seller at the moment of sale — are three different
            things for the buyer to do next, and a paraphrase would flatten them into "could not
            cancel". The most likely one to be seen is the first: this page's clock is a courtesy
            and the API's is the authority.
          */}
          <Show when={errorOf(cancelling.result)}>
            {(why) => (
              <p class="dash-error" role="alert" data-purchase-cancel-error>
                {why()}
              </p>
            )}
          </Show>
        </div>
      </Show>
      <Show when={gate() !== "closed"}>
        <div class="dash-gate" data-gate={gate()}>
          <p class="dash-question">
            {props.slot.release_question ??
              `Did ${props.slot.seller} give you the time you bought?`}
          </p>
          {/*
            A deadline the reader can still act before — so it goes when the deadline does.
            Left ungated it went on saying "if you do nothing, silence releases the money at
            18:00" to somebody reading at 19:00, beside a Dispute button that had already
            stopped being offered. `refusalDeadlineAhead` and not the control predicate: the
            two differ before the slot ends, which is where the seller's booked row lives.
          */}
          <Show when={refusalDeadlineAhead(props.slot, new Date()) && props.slot.release_at}>
            {(at) => (
              <p class="dash-quiet">
                If you do nothing, silence releases the money at {utcStamp(at())}.
              </p>
            )}
          </Show>
          {/*
            The other lane's version of the same sentence. It may not say "releases the money":
            this sale settled when it was made, so what silence does here is let the payout to the
            seller go ahead — the transfer the refusal freezes. Saying more than the rail does is
            the failure this repository names; saying nothing at all would leave the buyer with a
            control and no deadline, when the deadline is the whole of D79.
          */}
          {/*
            Was gated on `gate() === "open"`, which is the ORDINARY lane only — so the escrowed
            buyer, the one whose money is actually being held, was the one never told when their
            right to refuse ends. It belongs to the Dispute control, which exists on both lanes.
          */}
          <Show when={offer().dispute === null && props.slot.refusal_closes_at}>
            {(at) => (
              <p class="dash-quiet">
                You have until {utcStamp(at())} to tell us. After that the sale stands and the
                seller is paid.
              </p>
            )}
          </Show>
          {/* `confirm_release` has no closing edge, so this outlives the Dispute beside it. */}
          <Show when={offer().confirm === null}>
            <form action={confirmSlotAction} method="post" class="dash-inline-form">
              <input type="hidden" name="slot" value={props.slot.id} />
              <input type="hidden" name="buyer" value={props.accountId} />
              <button type="submit" disabled={confirming.pending}>
                Confirm
              </button>
            </form>
          </Show>
          {/*
            🔑 Gated. Rendering this form whenever the gate box
            did would offer it forever on an escrowed row — and past the close
            `service::dispute_release` answers 409 "the window to tell us the time was not given
            closed at …". A dead control that fails in a red box is worse than no control.
          */}
          <Show when={offer().dispute === null}>
            <form action={disputeSlotAction} method="post" class="dash-inline-form">
              <input type="hidden" name="slot" value={props.slot.id} />
              <input type="hidden" name="buyer" value={props.accountId} />
              <label for={`dispute-note-${props.slot.id}`}>What happened? (links allowed)</label>
              <input
                id={`dispute-note-${props.slot.id}`}
                name="note"
                type="text"
                autocomplete="off"
              />
              <button type="submit" disabled={disputing.pending}>
                Dispute
              </button>
            </form>
          </Show>
          <Show when={errorOf(confirming.result)}>
            {(message) => <ActionError message={message()} />}
          </Show>
          <Show when={errorOf(disputing.result)}>
            {(message) => <ActionError message={message()} />}
          </Show>
        </div>
      </Show>
      {/*
        D86 §2 gives the relay to EITHER side. It lived only on the seller's rows while the
        settlement mail told the buyer "you can message them through Ever Now" and pointed at this
        panel, and the relay mail told them to reply here — two mails naming a control that was
        not on the page. Outside the `release_state === "pending"` branch above, because a thread
        belongs to the booking rather than to its release gate: it opens at settlement and stays
        readable after the gate has closed, which is when a refusal is argued about.
      */}
      <RelayThread slot={props.slot} />
      {/*
        Below the relay deliberately: the thread is how a booking is settled between two people,
        and the review is what is said about it afterwards. A review box above an unread message
        would be asking for a verdict before the conversation.
      */}
      <FeedbackBlock slot={props.slot} counterparty={props.slot.seller} />
    </li>
  );
}

function PurchasesPanel(props: {
  accountId: string;
  purchases: readonly PurchaseSummary[];
  panel: PanelPage | undefined;
  resumed: boolean;
}) {
  return (
    <section id="dash-purchases" class="dash-panel" data-dash-purchases>
      <h2>Purchases</h2>
      <PanelCeiling panel={props.panel} noun="purchase" view="purchases" resumed={props.resumed} />
      <Show
        when={props.purchases.length > 0}
        fallback={
          // The identity seam, said where a buyer will look for a missing purchase: signed-in
          // purchases key on the account id; guest purchases made before signing in are not
          // claimed retroactively (my.rs — linking needs proof of possession, not a guess).
          <>
            <p class="dash-note">
              Nothing bought on this account yet. Purchases made as a guest before signing in are
              not linked to it.
            </p>
            {/* A door, not just an absence: the boards are where a buyer starts, and an empty
                panel that names no next step is a dead end on the one view a buyer opens first. */}
            <p class="dash-note">
              <a href="/today">Today's board</a> ranks sellers by what they have paid for their
              place; <a href="/tags">the tag pages</a> narrow it to a subject.
            </p>
          </>
        }
      >
        {/*
          The promise the checkout made, restated where the purchases are — because this is the
          panel the buyer comes to when it matters. The window's LENGTH is deliberately not named:
          it is 2 hours under an 8-hour block and 24 at or above it, and each row carries its own
          close time from the API rather than a rule this page would be re-deriving.
        */}
        <p class="dash-note" data-purchases-promise>
          Latest slot first, by when the time is booked for (UTC). If a seller does not give you the
          time you bought, tell us before that purchase's window closes and they are not paid. Each
          row shows its own deadline.
        </p>
        <ul class="dash-purchases">
          <For each={props.purchases}>
            {(slot) => <PurchaseRow accountId={props.accountId} slot={slot} />}
          </For>
        </ul>
      </Show>
    </section>
  );
}

/**
 * Bids — the account's own bidding history, and the panel that says where an outbid bid's money
 * is.
 *
 * # The money sentence is quoted, never composed
 *
 * `view.moneyState` arrives already worded from the API, which produced it from the movement's
 * `ever_now_rail_call` row — the same function the outbid mail calls, so the two surfaces cannot
 * disagree. This panel renders it verbatim or renders the null branch. It has no third option and
 * must never grow one: the null IS the fact that nothing can yet be claimed, and replacing it
 * with something reassuring would be inventing the one thing the lane exists not to invent.
 *
 * # One tap, and it is a link rather than a button
 *
 * A rebid is a payment, and a payment belongs to the checkout on the seller's own page — the
 * page that holds the live minimum and the bid sheet. The link carries the figure the API says
 * would retake the lead (the increment is server configuration, D72 §2.7), so the buyer arrives
 * with the amount filled in and one control left to press. A button here that posted an intent
 * would be a second checkout, on a page with no live price.
 */
function BidsPanel(props: {
  bids: readonly BidSummary[];
  panel: PanelPage | undefined;
  resumed: boolean;
}) {
  const views = () => bidViews(props.bids);
  return (
    <section id="dash-bids" class="dash-panel" data-dash-bids>
      <h2>Bids</h2>
      <PanelCeiling panel={props.panel} noun="bid" view="bids" resumed={props.resumed} />
      <Show
        when={views().length > 0}
        fallback={
          <>
            <p class="dash-note">No bids yet. The auctions you bid on land here.</p>
            {/* Where a bid comes from, for the reader who has never placed one: a seller's own
                page is the only place a bid can be made, and the boards are how you find one. */}
            <p class="dash-note">
              Bids are placed on a seller's own page. <a href="/today">Today's board</a> lists who
              is selling and what their time is going for.
            </p>
          </>
        }
      >
        {/*
          What this panel is for, in one line. A bidder's question is never "what did I bid" — it
          is "where is my money", and this panel is the only one that answers it.
        */}
        {/* Bids ARE ordered by when they happened (`placed_at DESC`, in the API and again in
            `bidViews`), unlike the two slot panels — so "most recent" is the true word here and
            the sentence may say it plainly. */}
        <p class="dash-note">
          Most recent bid first. A bid holds or takes your money while it is leading; when it is
          displaced the line under it says what happened to that money.
        </p>
        <ul class="dash-purchases">
          <For each={views()}>
            {(view) => (
              <li class="dash-bid" data-bid={view.key} data-bid-state={view.state}>
                <p class="dash-purchase-line">
                  <a href={view.href}>{view.seller}</a>
                  <span class="dash-amount">{view.amount}</span>
                  {/*
                    What was held or captured for the bid — the sum that comes back if it loses.
                    `bidViews` has computed this since it was written and no surface rendered it,
                    so a bidder read the bid and their statement read the bid plus the 5% fee. Only
                    when it differs from the bid, and never a zero: `null` is a bid recorded before
                    the charge was, which is a real state rather than "nothing was charged".
                  */}
                  {/*
                    🛑 `when` must evaluate to the STRING, not to a comparison. `view.charged &&
                    view.charged !== view.amount` is a boolean, and Solid hands the callback an
                    accessor to whatever `when` produced — so `charged()` was `true`, booleans
                    render as nothing, and the row printed " charged with the buyer fee" with no
                    sum in front of it. On the one panel whose job is to reconcile a bid against a
                    card statement. Found by `e2e/outbid-rebid.spec.ts`, which asserted the $73.50
                    this line had been promising and never printed.
                  */}
                  <Show when={view.charged !== view.amount ? view.charged : null}>
                    {(charged) => (
                      <span class="dash-quiet" data-bid-charged>
                        {charged()} charged with the buyer fee
                      </span>
                    )}
                  </Show>
                  <span class="dash-quiet">{view.stateLabel}</span>
                  <span class="dash-when">{utcStamp(view.placedAt)}</span>
                </p>
                {/*
                  The money-state line, verbatim from the API. Present only when a rail fact
                  backs it; the fallback states the absence rather than filling it, because a
                  displaced bidder reading nothing at all would assume.
                */}
                <Show
                  when={view.moneyState}
                  fallback={
                    <Show when={view.state === "outbid"}>
                      <p class="dash-quiet" data-money-unknown>
                        We cannot show where the money for this bid stands. Nothing further is owed
                        on it by you.
                      </p>
                    </Show>
                  }
                >
                  {(line) => (
                    <p
                      class="dash-money-state"
                      data-money-state
                      data-money-position={view.moneyPosition ?? "unknown"}
                    >
                      {line()}
                    </p>
                  )}
                </Show>
                {/*
                  A won bid is the only row that becomes something the buyer must ACT on — it is a
                  purchase with a refusal window running on it — and it was the only row with
                  nowhere to go. The link is to the view, not to an anchor: purchase rows are keyed
                  by `data-purchase`, not by `id`, so a fragment would set `location.hash` against
                  nothing and look like it worked.
                */}
                <Show when={view.wonSlot}>
                  <p class="dash-quiet">
                    <a href={viewHref("purchases")} data-bid-won-slot={view.wonSlot ?? undefined}>
                      This bid won: open it in Purchases
                    </a>
                  </p>
                </Show>
                <Show when={view.rebid}>
                  {(rebid) => (
                    <p class="dash-rebid">
                      {/*
                        🛑 `rel="external"` is load-bearing, not decoration. The router intercepts
                        same-origin anchors and renders the destination client-side; the market
                        page's island script then runs, prefills the amount — and the framework's
                        own render restores the Place bid button's `disabled`, which the script had
                        already removed. The bidder lands on the page with the figure filled in and
                        a dead button, so the "one tap and one press" this link promises is one tap
                        and nothing. `rel="external"` opts this one link out of interception, which
                        makes it a real navigation and arms the form exactly as arriving from the
                        outbid mail already does. Found by `e2e/outbid-rebid.spec.ts`.
                      */}
                      <a
                        class="dash-rebid-link"
                        data-rebid
                        data-rebid-minor={rebid().minor}
                        rel="external"
                        href={`${profilePath(rebid().seller)}?bid=${minorToDollars(rebid().minor)}`}
                      >
                        Bid {rebid().display} to retake the lead
                      </a>
                    </p>
                  )}
                </Show>
              </li>
            )}
          </For>
        </ul>
      </Show>
      {/*
        This panel states sums of money and WHAT HAPPENED TO THEM — the only dashboard panel that
        states Ever Now's money TERMS (where money is, what is owed, what comes back) rather than quoting
        what a booking cost — which is why D81's draft-review banner stood here, in the words the
        legal pages and every money mail carried. D101 lifted that banner
        (routes/tos.tsx's header says so; e2e/notify-d86.spec.ts asserts its absence
        here). The line it drew is still the one `templates.rs` draws between a template that may
        name a sum and one that may say where the sum now is, and it is why `Entry::mentions_money`
        stays a catalogue field rather than a reviewer's memory.
      */}
    </section>
  );
}

/**
 * One search parameter as a single string, or `undefined`.
 *
 * `location.query` hands back an array when a parameter appears twice, and a cursor that arrived
 * as `["a","b"]` must not be stringified into `"a,b"` and sent upstream as a position. Two
 * cursors for one panel is a malformed request; the honest reading is the first one.
 */
function oneParam(value: string | string[] | undefined): string | undefined {
  return Array.isArray(value) ? value[0] : value;
}

export default function Dashboard() {
  const location = useLocation();
  // Where each panel resumes, read off the URL — which is the state (pages-and-ia.md principle 2),
  // so a paged panel is a link somebody can send and the back button works on it.
  const cursors = (): PanelCursors => ({
    sales: oneParam(location.query.sales_before),
    purchases: oneParam(location.query.purchases_before),
    bids: oneParam(location.query.bids_before),
  });
  // `deferStream` for the same reason the boards use it: the page (and its 401, below) must be
  // decided before the response streams, not patched in after.
  const data = createAsync(() => loadOverview(cursors()), { deferStream: true });
  // Sign in and come BACK — carrying the query, which is the whole point here: the home board's
  // claim widget hands this page a prefilled claim, and a sign-in that dropped it would make the
  // visitor retype the amount they had already decided on. Through `safeNext`, the same allowlist
  // that will consume it, so this can never mint a destination the login flow would refuse.
  const signInHref = () => {
    const next = safeNext(`${location.pathname}${location.search}`);
    return next === DEFAULT_NEXT ? "/login" : `/login?next=${encodeURIComponent(next)}`;
  };
  // Which panel this URL is asking for. A derived accessor, not a signal: the URL is the state
  // (pages-and-ia.md principle 2 — "every meaningful state has a URL"), so there is nothing here
  // to keep in step with it, the back button works, and a view is a link somebody can send.
  // Either spelling of "here is a tag to claim" opens the boards view: `?tag=` from /sell/tags,
  // `?claim_tag=` from the home widget, the board CTA, /claim and /sell. `??` and not `||` —
  // an empty string is still the parameter being present, and `resolveView` decides what an
  // empty one means rather than this line silently falling through to the other name.
  const view = () =>
    resolveView(location.query.view, location.query.tag ?? location.query.claim_tag);

  return (
    <main class="dash">
      <Meta name="robots" content="noindex" />
      {/*
        No session → an honest 401 with a door, not a broken page and not a redirect: a redirect
        would turn every expired session into a surprise navigation, while this states what the
        page is and how to get in. `overview()` folds "no cookie" and "dead cookie" into the same
        null on purpose — the distinction is information with no user on the other end of it.
      */}
      <Show when={data() === null}>
        <HttpStatusCode code={401} />
        <Title>Sign in · Ever Now</Title>
        <h1>Your dashboard</h1>
        <p>
          You are not signed in. The dashboard is where you claim your handle, run your listing, and
          see your sales and purchases.
        </p>
        <p>
          <a href={signInHref()}>Sign in</a>
        </p>
      </Show>
      <Show when={data()}>
        {(ov) => (
          <>
            <Title>Dashboard · Ever Now</Title>
            <header class="dash-head">
              <h1>Dashboard</h1>
              <p class="dash-sub" data-dash-email>
                {ov().account.email}
              </p>
              <Show when={ov().account.handle}>
                {(handle) => (
                  <p class="dash-sub">
                    Selling as <a href={profilePath(handle())}>@{handle()}</a>
                  </p>
                )}
              </Show>
              {/*
                When this picture was taken, in the server's own words.

                Every other number on this page is a fact about somebody's money, and without this
                the page would give a reader no way to tell a fresh render from one their browser had
                been holding — which matters most on exactly the panels that move: an open round,
                a refusal window, a balance inside its payout guard.

                `utcStamp` and not a local-time conversion, for the same reason every deadline on
                this page is UTC: the server states the instant and the page states the zone it
                stated it in. A time silently rebased to the reader's clock is a time two readers
                of the same screenshot disagree about.
              */}
              <p class="dash-sub dash-asof" data-as-of={ov().as_of}>
                As of {utcStamp(ov().as_of)}
              </p>
            </header>
            {/*
              The attention strip stays ABOVE the view and outside it: it is a summary of the
              whole account, every row of it walks you to a different view, and a to-do list that
              only appeared on the page you were already looking at would be a to-do list nobody
              sees. It renders nothing when nothing is waiting.
            */}
            <AttentionStrip overview={ov()} />
            {/*
              ONE view, chosen by `?view=` (the blocks are mini-pages now,
              and the shell's sidebar switches between them). `resolveView` reads the URL alone,
              so the server picks the panel before the first byte and the sidebar marks the same
              item current from the same query — no flash, and nothing to reconcile after paint.

              The `Switch` is exhaustive over `DASH_VIEWS` and its fallback is the overview, so
              there is no URL that renders a dashboard with an empty canvas.
            */}
            {/*
              Named views: a `?view=` this dashboard does not have gets a sentence rather than a
              silent substitution. The overview still renders beneath it — the reader needs a
              dashboard — but the URL they followed is no longer answered by a page that neither
              shows what was asked for nor says it did not.
            */}
            <Show when={unknownView(location.query.view)}>
              {(asked) => <UnknownViewPanel asked={asked()} />}
            </Show>
            <Switch fallback={<OverviewView overview={ov()} />}>
              <Match when={view() === "claim" && !ov().account.handle}>
                <ClaimPanel />
              </Match>
              {/*
                The same view once the handle exists. It must not fall through to the overview
                just because the arm above is the only one that names `claim` — or the one URL the
                onboarding checklist teaches a seller would stop resolving the moment they followed
                it. `LockedPanel`'s reasoning, one state further on: the panel that says why.
              */}
              <Match when={view() === "claim" && ov().account.handle}>
                <ClaimedAlreadyPanel handle={ov().account.handle ?? ""} />
              </Match>
              {/*
                The five seller views, gated once rather than five times. Before a handle exists
                the seller half of the payload does not (my.rs), so the panel says so and points
                at the claim form — see `LockedPanel` for why that is not a redirect.
              */}
              <Match when={viewNeedsHandle(view()) && !ov().account.handle}>
                <LockedPanel view={view()} label={VIEW_LABELS[view()]} />
              </Match>
              <Match when={view() === "sell"}>
                <SellPanel
                  handle={ov().account.handle ?? ""}
                  listing={ov().listing}
                  profileKind={ov().profile?.kind ?? "human"}
                />
              </Match>
              <Match when={view() === "tags"}>
                <TagsPanel
                  claims={ov().claims ?? []}
                  profileKind={ov().profile?.kind ?? "human"}
                  policy={ov().rank_policy}
                  prefill={prefilledTag(location.query.tag)}
                />
              </Match>
              <Match when={view() === "profile"}>
                <ProfilePanel handle={ov().account.handle ?? ""} profile={ov().profile} />
              </Match>
              {/*
                `?? []` rather than a `Show` on `sales`, and the difference now matters: `sales` is
                nullable on the wire, and a `Show` that failed would have rendered NOTHING — which
                was invisible when this was one panel among nine and is a blank page now that it is
                the whole canvas. The panel already says "Nothing sold yet" for an empty list, so
                the empty array is the honest reading of "no sales to show".
              */}
              <Match when={view() === "sales"}>
                <Show when={ov().account.handle}>
                  {(handle) => (
                    <TrialRequests
                      desk={{ kind: "seller", id: handle() }}
                      offered={ov().listing?.trial !== undefined}
                      canWrite
                      before={oneParam(location.query.trials_before)}
                      pageHref={trialRequestsHref}
                    />
                  )}
                </Show>
                <SalesPanel
                  sales={ov().sales ?? []}
                  panel={ov().panels?.sales}
                  resumed={cursors().sales !== undefined}
                />
              </Match>
              <Match when={view() === "wallet"}>
                {/*
                  The wallet is the one panel allowed to fail alone: it is a separate fetch, and a
                  seller whose escrow gate is waiting must still be able to answer it when the
                  wallet endpoint is down. The fallback states the outage rather than showing
                  zeroes, because a zero here is a claim about money.
                */}
                <ErrorBoundary
                  fallback={
                    <section id="dash-wallet" class="dash-panel" data-dash-wallet>
                      <h2>Wallet</h2>
                      <p class="dash-error" role="alert">
                        Your wallet could not be loaded just now. Nothing is wrong with your money:
                        this panel could not read it. The rest of your dashboard is unaffected.
                      </p>
                    </section>
                  }
                >
                  <WalletPanel />
                </ErrorBoundary>
              </Match>
              <Match when={view() === "purchases"}>
                <SentTrials />
                <PurchasesPanel
                  accountId={ov().account.id}
                  purchases={ov().purchases}
                  panel={ov().panels?.purchases}
                  resumed={cursors().purchases !== undefined}
                />
              </Match>
              {/*
                Bids sits outside the handle gate: bidding needs no handle, so this view exists
                for every signed-in account from its first bid — and says so before that.
              */}
              <Match when={view() === "bids"}>
                <BidsPanel
                  bids={ov().bids}
                  panel={ov().panels?.bids}
                  resumed={cursors().bids !== undefined}
                />
              </Match>
              {/*
                Developers sits outside the handle gate for the same reason Bids does, and more
                sharply: an operator issues a key so their agent can BUY, and buying needs no
                handle. Gating it would hide the door from the person it exists for.
              */}
              <Match when={view() === "developers"}>
                <DevelopersPanel />
              </Match>
            </Switch>
          </>
        )}
      </Show>
    </main>
  );
}
