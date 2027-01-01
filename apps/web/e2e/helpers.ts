// SPDX-License-Identifier: Apache-2.0
/**
 * Shared helpers for the e2e suite: the API client tests seed with, and the SQL escape hatch.
 *
 * SQL is used for exactly three things a test cannot reach through the product surface — flipping
 * a listing's `paused` flag (a setup shortcut, NOT a missing route: `PUT
 * /v1/sellers/{seller}/pause` exists and is session-guarded, so a test that used it would have to
 * mint a session for a fixture it does not otherwise need signed in), rewinding an auction's clock so the
 * worker's close job fires now instead of in an hour, and reclassifying a rank claim onto a past
 * UTC day so the archive has a closed board to serve (a claim is stamped where it lands, D74
 * 2.16 — there is no product path to yesterday, by design). Assertions prefer the API; SQL
 * assertions are reserved for facts the API deliberately does not expose (ledger rows,
 * idempotency claims).
 */

import AxeBuilder from "@axe-core/playwright";
import { type BrowserContext, expect, type Page, type TestInfo, test } from "@playwright/test";
import pg from "pg";
import { untilTheDayIsClear } from "./day";
import { E2E_API, E2E_DB, E2E_WEB } from "./global-setup";

/**
 * The dashboard's views. One panel is on screen at a time (the blocks are
 * separate mini-pages now, and the shell's sidebar switches between them), so a spec that wants
 * the wallet, the listing form or the boards form has to ASK for it — a bare `/dashboard` lands
 * on the overview and nothing else is in the DOM.
 *
 * Spelled here rather than imported from `~/dashboard/summary`: the e2e suite drives the built
 * site over HTTP and deliberately shares no module graph with it, so this is the same kind of
 * pinned duplicate as the API URLs above. A view that got renamed without this list would fail
 * loudly on the next line, where the panel it names does not appear.
 */
/**
 * The origin this stack is SERVED from, and therefore the origin every absolute URL the pages
 * emit must name.
 *
 * Taken from `global-setup` rather than written out, for the same reason the API URL is: the
 * suite runs against two stacks on two ports, and a literal here would assert about a host
 * nothing was serving.
 *
 * It is also, deliberately, NOT the resolver's unconfigured default. `site-origin.mjs` falls
 * back to `http://127.0.0.1:8991` and this stack listens on 8891, so a build that stopped reading
 * EVER_NOW_WEB_URL and fell back would fail every assertion below on a one-digit difference rather
 * than passing because the two happened to coincide.
 */
export const ORIGIN = E2E_WEB;

export type DashView =
  | "overview"
  | "sell"
  | "tags"
  | "profile"
  | "sales"
  | "wallet"
  | "purchases"
  | "bids"
  | "developers"
  | "claim";

/**
 * Open one of the dashboard's views, and wait until its panel is actually on screen.
 *
 * By URL rather than by clicking the sidebar, deliberately: a spec about the wallet should fail
 * when the wallet is broken, not when the rail is — `shell.spec.ts` and `dashboard.spec.ts` own
 * the sidebar itself, and every other spec here just needs to be looking at the right panel.
 *
 * The wait is the point. `page.goto` resolves on load, and asserting against a panel that has not
 * rendered is how a view switch turns into a flaky "element not found" somewhere further down.
 */
export async function gotoDashboard(page: Page, view: DashView = "overview"): Promise<void> {
  await page.goto(view === "overview" ? "/dashboard" : `/dashboard?view=${view}`);
  await page.waitForSelector(`#dash-${view}`, { state: "attached" });
}

/**
 * The API this suite talks to.
 *
 * Taken from `global-setup` rather than written out again. Two stacks now exist — the fake/demo one
 * on 8890 and the real-Stripe checkout one on 8892 — and a literal here would have quietly kept
 * every seeding helper pointed at the first while the browser drove the second, which fails as
 * "the product lost my listing" rather than as a wrong address.
 */
export const API = E2E_API;

/**
 * Whether the stack under test booted with the LAUNCH posture (`EVER_NOW_REQUIRE_AUTH=1`).
 *
 * Read from the same environment variable `global-setup` forwards to the API, rather than from a
 * Playwright project name, so a spec cannot disagree with the server about which rules are in
 * force. A project name is a label somebody maintains; this is the thing that actually decided the
 * behaviour being asserted.
 *
 * Use it ONLY where the product genuinely answers differently — a signed-out visitor may not bid
 * (ruled), so a spec proving the guest lane works must prove it is CLOSED here. Reaching for it to
 * paper over a fixture that forgot to authenticate would turn one suite into two half-tested ones.
 *
 * **Under D77, reading `=== "1"` is WRONG, not merely narrow.**
 * `require_auth_from_config` (`crates/api/src/lib.rs`) accepts `None | Some("1")` — both meaning
 * CLOSED — and refuses to boot on any other explicit value. So an ABSENT variable is the closed
 * posture too, and a running stack is always in the launch posture. Reading `=== "1"` would make
 * the suite believe an un-set job has an open guest lane, take the pre-launch branch, and assert a
 * guest bid succeeds against an API that (correctly) answers 401. This mirrors the Rust rule
 * exactly rather than restating half of it; the `!launchPosture` branches are unreachable while a
 * stack that could satisfy them cannot boot.
 */
export const launchPosture =
  process.env.EVER_NOW_REQUIRE_AUTH === undefined || process.env.EVER_NOW_REQUIRE_AUTH === "1";

/**
 * A unique seller per test run: timestamp + entropy, so reruns against a dirty DB never collide.
 *
 * # Why this refuses instead of returning something the API will reject
 *
 * Handles cap at 30 characters, and the suffix costs 16 of them, so a prefix over 14 silently
 * produces a handle no seller can claim. What the author then sees is a `422` from
 * `handles/claim`, several frames deep in `putListing` → `sellerSession` → `claimHandle`, naming
 * the handle RULES rather than the prefix — so it reads as "the API is wrong about my name"
 * instead of "your label is two characters too long".
 *
 * That cost me three separate debugging detours in one morning, which is two more than a rule this
 * mechanical deserves. It is caught here, where the prefix is written, and the message says the
 * budget and the overage.
 */
const HANDLE_MAX = 30;
/** `-` + base36 milliseconds (8) + `-` + 6 of entropy. Recomputed below rather than assumed. */
const SUFFIX_COST = 1 + Date.now().toString(36).length + 1 + 6;

export function uniqueHandle(prefix: string): string {
  const budget = HANDLE_MAX - SUFFIX_COST;
  if (prefix.length > budget) {
    throw new Error(
      `uniqueHandle("${prefix}") would build a ${prefix.length + SUFFIX_COST}-character handle, ` +
        `and handles cap at ${HANDLE_MAX}.\n` +
        `  The unique suffix costs ${SUFFIX_COST}, so a prefix may be at most ${budget} — this one ` +
        `is ${prefix.length - budget} over.\n` +
        "  Shorten the label. Left alone, this surfaces much later as a 422 from handles/claim " +
        "that blames the handle rules rather than the prefix.",
    );
  }
  const entropy = Math.random().toString(36).slice(2, 8);
  return `${prefix}-${Date.now().toString(36)}-${entropy}`;
}

/**
 * Mints a real session through the dev-mail door (`EVER_NOW_DEV_MAIL=1` on the e2e API): login
 * issues a `dev_token`, verify trades it for the session token. The token is a credential —
 * a cookie or an `x-ever-now-session` header is the only place it goes, never a log or an assert.
 */
export async function apiSession(email: string): Promise<string> {
  const login = await fetch(`${API}/v1/auth/login`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ email }),
  });
  if (!login.ok) throw new Error(`auth/login answered ${login.status}: ${await login.text()}`);
  const issued = (await login.json()) as { dev_token?: string };
  if (!issued.dev_token) {
    throw new Error(
      "auth/login returned no dev_token — is the e2e API running EVER_NOW_DEV_MAIL=1?",
    );
  }
  const verify = await fetch(`${API}/v1/auth/verify`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ token: issued.dev_token }),
  });
  if (!verify.ok) throw new Error(`auth/verify answered ${verify.status}: ${await verify.text()}`);
  const session = (await verify.json()) as { session_token?: string };
  if (!session.session_token) throw new Error("auth/verify returned no session_token");
  return session.session_token;
}

/**
 * A session for one identity, minted once per worker process.
 *
 * # Why the fixtures authenticate themselves
 *
 * Under the launch posture (`EVER_NOW_REQUIRE_AUTH=1`) every write endpoint refuses a credential-free
 * caller, and 32 of these 74 specs failed on exactly that — all of them 401s from SETUP, none from
 * the behaviour under test. The alternative was threading a token through 33 call sites, which
 * would have touched every spec to say something none of them are about: a test that seeds a
 * listing is not a test about who may seed one.
 *
 * So each helper authenticates as the party it represents — `putListing` as the seller whose
 * listing it is, `postBid` as the bidder — and no call site changes. That also keeps the guest
 * posture green, because presenting a valid session is correct in both: the gate decides whether a
 * credential is REQUIRED, never whether one is allowed.
 *
 * Cached because the login endpoint is now rate limited (five per address per fifteen minutes) and
 * because a fixture that re-authenticates on every call is measuring the auth path in every test
 * that does not mean to.
 */
const sessionsByIdentity = new Map<string, Promise<string>>();

export function sessionFor(identity: string): Promise<string> {
  const existing = sessionsByIdentity.get(identity);
  if (existing) return existing;
  // Stored as the PROMISE, not the resolved token: two concurrent callers for one identity must
  // share a single login rather than race to spend two of its five.
  const minted = apiSession(`${identity}@e2e.test`);
  sessionsByIdentity.set(identity, minted);
  return minted;
}

/**
 * The session that OWNS `handle`, claiming the name the first time it is asked for.
 *
 * Owning the handle is what the seller-scoped routes check, so a session alone is not enough:
 * `PUT /v1/sellers/{seller}/listing` refuses a signed-in caller who is not that seller.
 */
const claimedHandles = new Set<string>();

export async function sellerSession(handle: string): Promise<string> {
  const token = await sessionFor(handle);
  if (!claimedHandles.has(handle)) {
    // A handle already taken is not this helper’s problem to report. Either the spec claimed it
    // with its own session — in which case it should pass that token — or somebody else owns it,
    // and the operation below will say so with a 401 that names the actual failure. Raising the
    // claim’s 422 here would bury the real one under "that handle is taken".
    // ONLY "already taken" is swallowed, and only because the operation that follows will say
    // whether we own the name. Every other refusal is rethrown: a blanket catch here hid a handle
    // that was simply TOO LONG for the namespace rules, and the spec then failed several steps
    // later with "your account has no handle yet" — a true statement about a cause it could not
    // name. Silently continuing past a failed claim is the same swallow I keep taking out of
    // other people’s code.
    try {
      await claimHandle(token, handle);
    } catch (error) {
      if (!/taken/i.test(String(error))) throw error;
    }
    claimedHandles.add(handle);
  }
  return token;
}

/** One decision per test: a second claim never waits, or the wait itself would split the day. */
const daysSettled = new WeakMap<TestInfo, Promise<void>>();

/**
 * Keeps a test's claims and what it reads back on ONE UTC day.
 *
 * A claim ranks on the day it lands (D74 2.16) and today's board starts empty at midnight UTC, so
 * a test that claims at 23:59:58 and reads its rank at 00:00:03 finds nothing, and the page is
 * right. The first claim of a test therefore waits for the new day when the old one could end
 * within the test's own time limit; the limit is extended by the wait, so nothing runs with less.
 */
function onOneUtcDay(): Promise<void> {
  const info = test.info();
  let settled = daysSettled.get(info);
  if (!settled) {
    const wait = untilTheDayIsClear(Date.now(), info.timeout);
    if (wait > 0) info.setTimeout(info.timeout + wait);
    settled = wait > 0 ? new Promise((done) => setTimeout(done, wait)) : Promise.resolve();
    daysSettled.set(info, settled);
  }
  return settled;
}

/** Claims a root-namespace handle for the session — the API states the namespace rules. */
export async function claimHandle(token: string, handle: string): Promise<void> {
  await onOneUtcDay();
  const response = await fetch(`${API}/v1/handles/claim`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({ handle }),
  });
  if (!response.ok) {
    throw new Error(`handles/claim answered ${response.status}: ${await response.text()}`);
  }
}

/** One query, one connection — nothing to leak across Playwright's worker processes. */
export async function sql<Row extends pg.QueryResultRow = pg.QueryResultRow>(
  text: string,
  params: unknown[] = [],
): Promise<Row[]> {
  const client = new pg.Client({ connectionString: E2E_DB });
  await client.connect();
  try {
    const result = await client.query<Row>(text, params);
    return result.rows;
  } finally {
    await client.end();
  }
}

export async function putListing(
  handle: string,
  options: {
    blockMinutes?: number;
    floorMinor?: number;
    currency?: string;
    leadMinutes?: number;
    /**
     * Paid after work (D40): the settle is DEFERRED to the release gate rather than happening at
     * the sale. Off by default, which is the ordinary listing.
     *
     * It matters to more than the gate: `release_at` is written only on this lane, and several
     * rules read its presence as the discriminator — the buyer's pre-start cancellation refuses
     * the other lane outright, because cancelling there would have to reverse a seller credit
     * that already happened.
     */
    escrow?: boolean;
    /**
     * How the listing is sold (spec 037): `mode`, `list_price_minor`, `offers` and `billing_mode`,
     * sent together as the API requires. Absent, the listing is an auction, as it always was.
     */
    pricing?: {
      mode: "auction" | "fixed_price";
      list_price_minor?: number;
      offers?: { hours: number; discount_bps?: number }[];
      billing_mode?: string | null;
    };
  } = {},
  asSeller?: string,
): Promise<void> {
  // As the seller, because this route checks handle OWNERSHIP rather than merely a session.
  //
  // `asSeller` is for the specs that already run their own seller identity — they claimed the
  // handle with a session they hold, so a session this helper minted could never own it. Passing
  // the token they already have is the honest fix; the alternative was for the helper to guess,
  // and it would have guessed wrong exactly where a spec cares most about who is acting.
  const token = asSeller ?? (await sellerSession(handle));
  const response = await fetch(`${API}/v1/sellers/${encodeURIComponent(handle)}/listing`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      block_minutes: options.blockMinutes ?? 60,
      floor_minor: options.floorMinor ?? 6000,
      currency: options.currency ?? "USD",
      lead_minutes: options.leadMinutes ?? 0,
      escrow: options.escrow ?? false,
      ...options.pricing,
    }),
  });
  if (response.status !== 204) {
    throw new Error(`putListing(${handle}) answered ${response.status}: ${await response.text()}`);
  }
}

export async function getMarket(handle: string): Promise<Record<string, unknown>> {
  const response = await fetch(`${API}/v1/sellers/${encodeURIComponent(handle)}/market`);
  if (!response.ok) {
    throw new Error(`getMarket(${handle}) answered ${response.status}: ${await response.text()}`);
  }
  return (await response.json()) as Record<string, unknown>;
}

export async function postBid(
  handle: string,
  bid: { bidder: string; amountMinor: number; currency?: string; idempotencyKey: string },
): Promise<Record<string, unknown>> {
  // Deliberately CREDENTIAL-FREE: this is the guest-bid helper, and specs that want an account
  // bidder mint their own session (`notify.spec.ts` has `sessionBid` for exactly that). Making
  // this authenticate looked like a tidy way to fix a 401 and quietly deleted the distinction the
  // notification specs are ABOUT — a guest who cannot be mailed versus an account who can.
  //
  // So under the launch posture a guest bid 401s here, and that is the correct question rather
  // than a fixture defect: whether a signed-out visitor may bid is OPEN-QUESTIONS 13, not
  // something a test helper should answer by presenting a credential nobody asked it for.
  const response = await fetch(`${API}/v1/sellers/${encodeURIComponent(handle)}/bids`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      bidder: bid.bidder,
      amount_minor: bid.amountMinor,
      currency: bid.currency ?? "USD",
      idempotency_key: bid.idempotencyKey,
    }),
  });
  if (!response.ok) {
    throw new Error(`postBid(${handle}) answered ${response.status}: ${await response.text()}`);
  }
  return (await response.json()) as Record<string, unknown>;
}

/**
 * A bid placed by an ACCOUNT, which is what most specs actually want.
 *
 * Nearly every spec that calls `postBid` is not testing who may bid — it needs a sale or an open
 * auction so it can assert on a wallet, a board, an SSE patch or a close. Under the launch posture
 * a credential-free bid is refused (ruled: a signed-out visitor may not bid), so those setups need
 * an actor rather than a guest, and the actor has to be EXPLICIT: making `postBid` authenticate
 * itself would delete the guest/account distinction the notification specs exist to prove.
 *
 * `bidder` still travels in the body, as a real client would send it, and the server still ignores
 * it in favour of the session. Sending it keeps the request honest and keeps any failure from being
 * explained away as an empty field.
 */
export async function sessionBid(
  token: string,
  handle: string,
  bid: { amountMinor: number; currency?: string; idempotencyKey: string },
): Promise<Record<string, unknown>> {
  const response = await fetch(`${API}/v1/sellers/${encodeURIComponent(handle)}/bids`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      bidder: "ignored-by-the-session",
      amount_minor: bid.amountMinor,
      currency: bid.currency ?? "USD",
      idempotency_key: bid.idempotencyKey,
    }),
  });
  if (!response.ok) {
    throw new Error(`sessionBid(${handle}) answered ${response.status}: ${await response.text()}`);
  }
  return (await response.json()) as Record<string, unknown>;
}

export async function accountBid(
  handle: string,
  bid: { as: string; amountMinor: number; currency?: string; idempotencyKey: string },
): Promise<Record<string, unknown>> {
  // The identity is scoped to the SELLER, so `as: "rival"` means "this test’s rival" rather than
  // one shared account every test and every rerun logs into. That matters because login is rate
  // limited — five per address per fifteen minutes — and a
  // fixed string burns the allowance in four workers and two runs, then fails with a 429 that
  // looks nothing like the fixture defect it is. Handles are unique per test, so this is too.
  const token = await sessionFor(`${bid.as}-${handle}`);
  const response = await fetch(`${API}/v1/sellers/${encodeURIComponent(handle)}/bids`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      bidder: bid.as,
      amount_minor: bid.amountMinor,
      currency: bid.currency ?? "USD",
      idempotency_key: bid.idempotencyKey,
    }),
  });
  if (!response.ok) {
    throw new Error(`accountBid(${handle}) answered ${response.status}: ${await response.text()}`);
  }
  return (await response.json()) as Record<string, unknown>;
}

/**
 * The account id an `accountBid` books to, for a spec that asserts on WHO bought.
 *
 * Takes the same two inputs `accountBid` does, so a spec never has to know that the identity is
 * scoped by handle underneath. The alternatives are repeating that scoping rule at the call site
 * or comparing against the free-text `as` string — which the server IGNORES once a session decides
 * the bidder, so it never matches a bid from an authenticated fixture.
 */
export function bidderAccountId(as: string, handle: string): Promise<string> {
  return accountIdOf(`${as}-${handle}`);
}

/** The account id a session belongs to — what a sale books to once the session decides the bidder. */
export async function accountIdOf(identity: string): Promise<string> {
  const token = await sessionFor(identity);
  const response = await fetch(`${API}/v1/me`, { headers: { "x-ever-now-session": token } });
  if (!response.ok) {
    throw new Error(`/v1/me answered ${response.status}: ${await response.text()}`);
  }
  return ((await response.json()) as { id: string }).id;
}

/**
 * Signs the BROWSER in as `identity`, by pinning the session cookie the login flow would set.
 *
 * For specs that drive the page rather than the API. Under the launch posture an anonymous browser
 * is refused at the money path — correctly — so a spec about what the PAGE renders when the server
 * rejects a bid needs a buyer who is allowed to bid, or it tests the auth gate instead of the thing
 * it is named for.
 *
 * Returns the account id, because a signed-in buyer’s purchases key on it.
 *
 * `identity` MUST be unique per test — derive it from the handle. Login is rate limited at five per
 * address per fifteen minutes, so a fixed string fails with a 429 after a couple of runs, and a 429
 * in setup reads as a broken product rather than as a fixture reusing one mailbox.
 */
export async function signInBrowser(context: BrowserContext, identity: string): Promise<string> {
  const token = await sessionFor(identity);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);
  return accountIdOf(identity);
}

/** Ledger entries whose reference derives from one bid's idempotency key — the money trail. */
export async function ledgerEntriesForKey(key: string): Promise<number> {
  // The key sits in the MIDDLE of a reference, not at the front. A money reference is
  // `{plugin}:{space}:{caller key}:{purpose}` — qualified by plugin at the host boundary so two
  // plugins cannot collide, and by key space inside the plugin so a caller cannot mint a
  // reference the system also mints (a bidder keyed `close:{auction id}` could otherwise wedge
  // that auction's close permanently). Anchoring this match to the start silently found nothing
  // once those prefixes landed, which reads as "no money moved" — the exact false negative this
  // helper exists to rule out.
  const rows = await sql<{ n: number }>(
    "SELECT count(*)::int AS n FROM ledger_entry WHERE reference LIKE $1",
    [`%:${key}:%`],
  );
  // `count(*)` with no GROUP BY owes us exactly one row: a key that matched nothing answers `0`,
  // it does not answer an empty result set. So an empty result means the statement did not run
  // the way this helper believes it did — a connection that died mid-query, or a SELECT somebody
  // reshaped into a grouped one — and defaulting that to zero would report a broken query as "no
  // money moved", which is the same false negative the LIKE pattern above exists to rule out.
  const counted = rows[0];
  if (counted === undefined) {
    throw new Error(
      `ledgerEntriesForKey(${key}) got no row back from a count(*) query, which cannot happen ` +
        "while that statement actually executes.\n" +
        "  This is a broken query or a dead connection, NOT an absence of ledger entries — the " +
        "count for a key nothing matches is 0, and 0 arrives as a row.\n" +
        "  Reported as zero it would read as proof the money never moved.",
    );
  }
  return counted.n;
}

/**
 * Writes an identity card as the seller who owns the handle.
 *
 * Shared rather than spec-local because two surfaces now render the card — the profile page and
 * the tag board row — and a seeding helper that lives in one spec is a helper the other cannot
 * use without a second copy that will eventually disagree with it about the request shape.
 *
 * `links: []` is defaulted rather than required: `PUT /v1/my/profile` REPLACES the list, so a body
 * that omits it would silently clear whatever the seller had. Callers that mean "no links" get
 * that for free, and callers that mean "these links" say so.
 */
export async function putProfile(
  handle: string,
  body: {
    display_name?: string | null;
    bio?: string | null;
    kind?: string;
    /** Buyers served at once — an agent's or a team's (D56); a person's is always 1. */
    concurrency?: number;
    links?: { kind: string; url: string; label?: string | null }[];
  },
): Promise<void> {
  const token = await sellerSession(handle);
  const response = await fetch(`${API}/v1/my/profile`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({ links: [], ...body }),
  });
  if (!response.ok) {
    throw new Error(`my/profile answered ${response.status}: ${await response.text()}`);
  }
}

/** Claims rank on a tag's daily board — the smallest way to make a board exist. */
export async function postClaim(claim: {
  seller: string;
  tag: string;
  amountMinor: number;
  /** The board: `team` only for a seller declared a team (`putProfile` with `kind: "team"`). */
  market?: "human" | "agent" | "team";
  locale?: string;
}): Promise<Record<string, unknown>> {
  await onOneUtcDay();
  // As the seller making the claim — a rank claim spends that seller’s money.
  const token = await sellerSession(claim.seller);
  const response = await fetch(`${API}/v1/tags/${encodeURIComponent(claim.tag)}/claims`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      seller: claim.seller,
      amount_minor: claim.amountMinor,
      currency: "USD",
      market: claim.market ?? "human",
      locale: claim.locale ?? "",
      idempotency_key: `${claim.seller}:${claim.tag}:${Date.now().toString(36)}`,
    }),
  });
  if (!response.ok) {
    throw new Error(`claim on ${claim.tag} failed: ${response.status} ${await response.text()}`);
  }
  return (await response.json()) as Record<string, unknown>;
}

/**
 * Waits for a mail whose subject contains `wanted` to reach `address`, and returns every subject
 * that mailbox holds.
 *
 * Keyed on the SUBJECT rather than on a row count, because the mailbox is not empty to begin
 * with: signing the account in mails it a link, so "at least one row" is already true before the
 * sale happens and a count-based wait returns instantly with the wrong mail. That is exactly how
 * this helper first failed, and the count version would have gone on passing if the notification
 * lane had written nothing at all.
 */
export async function mailTo(address: string, wanted: string): Promise<string[]> {
  // Polled rather than slept: the pass runs on the worker's own loop, and a fixed sleep either
  // flakes under load or wastes the difference on every run.
  const deadline = Date.now() + 30_000;
  let subjects: string[] = [];
  while (Date.now() < deadline) {
    const rows = await sql<{ subject: string }>(
      "SELECT subject FROM mail_outbox WHERE to_email = $1 ORDER BY id",
      [address],
    );
    subjects = rows.map((row) => row.subject);
    if (subjects.some((subject) => subject.includes(wanted))) return subjects;
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  return subjects;
}

/**
 * The page as it stands has no WCAG 2.2 AA violation (D74 §2.18), wide and at a phone's width. Assert
 * that what is being scanned is on screen first: axe finds nothing wrong with what is not there.
 */
export async function expectAccessible(page: Page): Promise<void> {
  const before = page.viewportSize();
  for (const size of [
    { width: 1440, height: 900 },
    { width: 375, height: 812 },
  ]) {
    await page.setViewportSize(size);
    const results = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    const found = results.violations.map((rule) => `${rule.id}: ${rule.help}`);
    expect(found, `${page.url()} at ${size.width}px`).toEqual([]);
  }
  if (before) await page.setViewportSize(before);
}
