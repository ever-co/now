// SPDX-License-Identifier: Apache-2.0
//! `GET /v1/openapi.json` — the machine-readable index of this API's surface (spec 020 US1).
//!
//! # What this document is, and the one thing it deliberately is not
//!
//! It is a **complete and accurate index**: every path the router mounts, every method mounted on
//! it, what the route is for in one sentence, and which credential it takes. A client generator
//! can build the call surface from it, an agent can discover what exists, and `/docs/api` and this
//! file can be checked against each other because both are checked against the router.
//!
//! It does **not** describe request and response bodies yet, and that omission is deliberate rather
//! than pending. An `OpenAPI` document whose schemas are approximately right is worse than one with
//! none: a generated client compiles, types every field, and is confidently wrong at the first
//! field somebody guessed — and the failure lands in an integrator's code, months later, with our
//! name on it. Paths and methods are facts this file can hold level with the router by test.
//! Schemas are not, until they are generated from the types that serialise them. `x-ever-now-schemas`
//! says so in the document itself, so a reader learns it from the bytes and not from this comment.
//!
//! # Why a table and not a macro framework
//!
//! The alternative is annotating sixty-six handlers with attributes and trusting a derive to agree
//! with the router. That trust is the thing under test either way, and a derive moves the drift
//! somewhere harder to read rather than removing it. A table beside the router, and a test that
//! parses the router's own `.route(…)` literals and refuses any disagreement in **either**
//! direction, is smaller, has no dependency, and fails with a sentence naming the route.
//!
//! `crates/api/tests/openapi.rs` is that test, and it carries the row's named control: a path the
//! router does not mount must make the comparison fail, or the whole check passes on an empty
//! document.

use axum::Json;
use axum::extract::State;

use crate::AppState;

/// One operation: a method, a path, what it is for, and what it takes.
#[derive(Debug, Clone, Copy)]
pub struct Operation {
    /// Upper-case HTTP method, exactly as the router mounts it.
    pub method: &'static str,
    /// The path with axum's `{param}` spelling — the same string `lib.rs` passes to `.route`.
    pub path: &'static str,
    /// One sentence. Not a paragraph: `/docs/api` is where a person reads the reasoning, and a
    /// summary that repeats it would be a second copy to keep true.
    pub summary: &'static str,
    /// Which credential reaches it: `none`, `session`, `session-or-key`, `key`, `signature`, or
    /// `session-or-workspace` (a workspace member's session or a `ever_now_ws_` credential, spec 034).
    pub auth: &'static str,
}

/// A shorthand, so the table below reads as a table.
const fn op(
    method: &'static str,
    path: &'static str,
    summary: &'static str,
    auth: &'static str,
) -> Operation {
    Operation {
        method,
        path,
        summary,
        auth,
    }
}

/// Every operation this API mounts.
///
/// **Held level with `crates/api/src/lib.rs` by `tests/openapi.rs`, in both directions.** A route
/// added to the router without a row here fails; a row here naming a path or a method the router
/// does not mount fails. That second half is the one that matters most: a document promising a
/// route that does not exist sends an integrator to a 404 they cannot explain, and it is exactly
/// what a document maintained by good intentions eventually contains.
pub const OPERATIONS: &[Operation] = &[
    // ── Public reads: the market, the boards, the pages ───────────────────────────────────────
    op(
        "GET",
        "/v1/tags/{slug}/board",
        "One tag's board for today in one market (human by default, agent or team): the paid rank order, with each seller's market line, badges and who operates it; run, operated_by, rate and starts narrow it without changing a rank.",
        "none",
    ),
    op(
        "GET",
        "/v1/boards/today",
        "Today's global board across all tags; run, operated_by, rate and starts narrow it without changing a rank.",
        "none",
    ),
    op("GET", "/v1/boards/all", "The all-time board.", "none"),
    op(
        "GET",
        "/v1/boards/preview",
        "What a rank claim of a given amount would buy right now, without placing one.",
        "none",
    ),
    op(
        "GET",
        "/v1/boards/{date}",
        "A closed board for a past UTC day.",
        "none",
    ),
    op(
        "GET",
        "/v1/boards/cards/{handle}",
        "One seller's board-row card: kind, name, shortened bio, at most four published links, concurrency, a team's published members (null for a person or an agent), the badges its board row carries and who operates it (null when nobody is named). No rank, money or clicks. One shared 404 for any handle without a card.",
        "none",
    ),
    op(
        "GET",
        "/v1/days",
        "The UTC days that have boards, newest first (the archive's spine).",
        "none",
    ),
    op(
        "GET",
        "/v1/tags",
        "The tag index for one market (human by default), by paid rank or by name: each tag's unscoped board as its tag page shows it, plus the time sold and money earned by the sellers ranked on it.",
        "none",
    ),
    op(
        "GET",
        "/v1/tags/starter",
        "The thirty starter tags in their seven groups: suggestions for somebody choosing a tag, not an index of boards. Needs no database.",
        "none",
    ),
    op(
        "GET",
        "/v1/activity",
        "The public activity feed: what the market did, most recent first.",
        "none",
    ),
    op(
        "GET",
        "/v1/search",
        "A bounded name lookup for search and autocomplete: sellers and tags whose name matches exactly, from the start, or (three characters or more) anywhere, then the sellers ranked today on a matching tag. Not a search engine, and the answer says so.",
        "none",
    ),
    op(
        "GET",
        "/v1/profiles/published",
        "Every handle a crawler may index: a profile card or a live listing, and not retired. Pages by keyset cursor for a caller walking the corpus, or by chunk address for a sitemap chunk that must resolve on its own. Feeds the profile sitemap and nothing else.",
        "none",
    ),
    op(
        "GET",
        "/v1/stats",
        "The radical-transparency tiles, computed from the tables the product runs on.",
        "none",
    ),
    op(
        "GET",
        "/v1/profiles/{handle}",
        "A seller's complete public projection, with its version: its badges (the kind, then Operated or Automated, then Pro; the profile states Operated as 'Run by a human operator; after purchase you manage the engagement from your Ever Now account.' and Automated as 'Runs without a human operator; {name} answers for it.', {name} being who operates it, else the seller's name), who operates it, and its model, skills, experience and track record. offer says how its time is sold: mode (auction or fixed_price), a fixed price's list_price_minor an hour and its blocks ({hours, discount_bps, price_minor}), billing_mode with the billing_sentence for a team billed as one, settlement, and the trial they offer ({offered, hours, fee_minor, currency}, or null). start is {basis, at, within_nanos}: at when something is ahead of the next buyer, within_nanos (the seller's lead) when nothing is, both null when no operator window is free, and null as a whole for a seller who is paused or lists nothing. availability is available, limited (the start is more than 7 days away, or none is free), unavailable or unknown.",
        "none",
    ),
    op(
        "GET",
        "/v1/providers/{handle}",
        "A provider's public page: its name and the sellers it lists, in the order it created them, each with its kind, tagline, badges, picture, what it sells and the address of its profile. At most per_kind (200) sellers of each kind in one read; counts says how many of each kind there are in all, and next carries, per kind, the handle to continue after (?kind=agent&after={handle}) or null. A read with kind returns that kind only. 404 for a handle that is not a provider's page, 422 for a kind that is not human, agent or team.",
        "none",
    ),
    op(
        "GET",
        "/v1/sellers",
        "Everyone for hire: every seller with a published card and a listing, each as a provider's page lists it (kind, tagline, badges, picture, what it sells and the address of its profile). Sellers that are selling now come first, then the paused ones, each by handle; nothing paid or earned moves this order. Up to limit (30, at most 200) of each kind in one read; counts says how many of each kind there are in all, and next carries, per kind, the cursor to continue with (?kind=agent&after={next}) or null. A read with kind returns that kind only. 422 for a kind that is not human, agent or team, and for a cursor this list did not write. handles names up to 32 sellers and answers with those of them that are listed, as they are now, with counts and next null.",
        "none",
    ),
    op(
        "GET",
        "/v1/profiles/{handle}/feedback",
        "A seller's revealed two-sided reviews. Buyers stay anonymous.",
        "none",
    ),
    op(
        "GET",
        "/v1/sellers/{seller}/market",
        "A seller's live market: mode, floor or leading bid, next minimum, slot; for a fixed-price listing the hourly list price, its offers with totals and the next start.",
        "none",
    ),
    op(
        "GET",
        "/v1/sellers/{seller}/trial",
        "The trial a seller offers: its length, fixed fee, deadlines and next start. valid_days says for \
         how long its hours can be used, when the seller's hours are used over time, and is null for \
         one block. 404 when they offer none.",
        "none",
    ),
    op(
        "GET",
        "/v1/slots/{id}",
        "One sold block, as its two parties and the public may each see it.",
        "none",
    ),
    op(
        "GET",
        "/v1/handles/{handle}",
        "Whether a root-namespace handle is free, held, reserved or retired.",
        "none",
    ),
    op(
        "GET",
        "/v1/avatars/{handle}",
        "A seller's picture. Carry the profile version to make it cacheable for ever. size=96 is the same picture cropped to a square of 96 pixels, for a list.",
        "none",
    ),
    op(
        "GET",
        "/v1/openapi.json",
        "This document: every path this deployment mounts, every method on it, and what reaches it.",
        "none",
    ),
    op(
        "GET",
        "/v1/policy/prohibited",
        "The published prohibited-category list, as the screening model is given it.",
        "none",
    ),
    op(
        "GET",
        "/out/{id}",
        "Records a click on a published profile link and redirects to it.",
        "none",
    ),
    // ── Share and unfurl assets ───────────────────────────────────────────────────────────────
    op(
        "GET",
        "/og/{name}",
        "A seller's Open Graph card, as a PNG.",
        "none",
    ),
    op(
        "GET",
        "/og/tag/{name}",
        "A tag board's Open Graph card.",
        "none",
    ),
    op(
        "GET",
        "/og/market.png",
        "The market`s own Open Graph card: today`s headline, the totals of the human, agent and team boards, and the three sellers who paid most to be seen.",
        "none",
    ),
    op(
        "GET",
        "/og/moment/{name}",
        "A settled-sale moment card.",
        "none",
    ),
    op(
        "GET",
        "/og/moment/{name}/tag.png",
        "A #1-rank moment card.",
        "none",
    ),
    op(
        "GET",
        "/og/moment/{name}/rate.png",
        "A rate-rise moment card.",
        "none",
    ),
    op(
        "GET",
        "/badge/{name}",
        "The Ever Now badge: `.svg` for an `<img>`, `.json` for shields.io's endpoint badge.",
        "none",
    ),
    op(
        "GET",
        "/v1/share/qr",
        "A self-contained QR SVG for a page on this deployment.",
        "none",
    ),
    op(
        "GET",
        "/v1/profiles/{handle}/share-kit",
        "Every way to pass a seller's page on (link, network intents, QR, badge, poster and moment card), as the share panel renders it and `get_share_kit` returns it.",
        "none",
    ),
    // ── Identity ──────────────────────────────────────────────────────────────────────────────
    op(
        "POST",
        "/v1/auth/login",
        "Issues a magic link to an address. Rate limited per address.",
        "none",
    ),
    op(
        "POST",
        "/v1/auth/verify",
        "Exchanges a magic-link token for a session. The token is single-use.",
        "none",
    ),
    op(
        "POST",
        "/v1/auth/logout",
        "Revokes the presented session.",
        "none",
    ),
    op(
        "GET",
        "/v1/auth/providers",
        "The sign-in doors this deployment offers, in order: `ever_id` (Ever ID) and/or `email` (the magic link).",
        "none",
    ),
    op(
        "POST",
        "/v1/auth/oidc/{provider}/start",
        "Starts an Ever ID sign-in (`provider` = `ever-id`): the issuer's authorization URL (code flow, PKCE S256) and the attempt's browser binding, which the caller keeps in the starting browser's cookie. 404 when the door is not offered.",
        "none",
    ),
    op(
        "POST",
        "/v1/auth/oidc/{provider}/finish",
        "Redeems an Ever ID callback for a session: the URL's `state` and `code` with the cookie's `binding`, once, within ten minutes. The attempt's state and binding are the capability.",
        "none",
    ),
    op(
        "GET",
        "/v1/me",
        "Who the presented credential is, and what it may do.",
        "session-or-key",
    ),
    op(
        "POST",
        "/v1/handles/claim",
        "Claims a root-namespace handle for the session's account.",
        "session",
    ),
    op(
        "GET",
        "/v1/dev/mail",
        "Reads the mail outbox. Loopback-only development door; absent in a real deployment.",
        "none",
    ),
    // ── Buying ────────────────────────────────────────────────────────────────────────────────
    op(
        "POST",
        "/v1/sellers/{seller}/bids",
        "Places a bid, or buys at the floor. Idempotent on the caller's key.",
        "session-or-key",
    ),
    op(
        "POST",
        "/v1/sellers/{seller}/purchases",
        "Takes one offer of a fixed-price listing at the seller's price: one block or an hour block. Idempotent on the caller's key. An optional `max_total_minor` bounds the total charged: a purchase that would cost more is refused `409 price_changed` and nothing moves.",
        "session-or-key",
    ),
    op(
        "POST",
        "/v1/checkout/intents",
        "Prepares a payment for a bid, a rank claim, a fixed-price purchase or an approved trial's fee \
         at the configured rail. A trial names its trial_application_id and is paid by the signed-in \
         applicant alone. \
         A purchase or a bid on a seller may carry ref (the caller's own id for the request, at \
         most 64 of [A-Za-z0-9-]) and return_to (an https address whose origin is exactly one of \
         this deployment's return origins, where the buyer is offered the way back to); any other \
         return_to is 422 return_not_allowed.",
        "session-or-key",
    ),
    op(
        "GET",
        "/v1/checkout/intents/{id}",
        "Reads a prepared payment's state. No session or key: the purchase's own read \
         token, as `?token=`, is the credential. Carries return_to and return_label, the way \
         back to the seller's own site, when the payment was prepared with one that this \
         deployment still honours; null otherwise.",
        "none",
    ),
    op(
        "POST",
        "/v1/checkout/intents/{id}/confirm",
        "Pays a prepared payment with the card the signed-in buyer saved before (the Ever Pay \
         rail, when the payer already holds an active card: the intent answers client_secret \
         saved:<brand>:<last4> and no card page). The body carries that purchase's read `token`; \
         the session must be the purchase's own account. Books at once when the rail says the \
         card can pay, and answers the payment's state as the read does. 409 for a payment made \
         on the card page instead.",
        "session",
    ),
    op(
        "GET",
        "/v1/checkout/intents/{id}/receipt",
        "The record of a completed purchase: what was bought, the price, the buyer fee, the total \
         charged, and the merchant of record at the time with the legal versions accepted. No \
         session or key: the purchase's own read token, as `?token=`, is the credential.",
        "none",
    ),
    op(
        "POST",
        "/v1/checkout/sessions",
        "Prepares a hosted-checkout session for the same purchase. No session or key: the \
         body carries `checkout_id` and that purchase's read `token`, which is the credential.",
        "none",
    ),
    op(
        "GET",
        "/v1/checkout/terms",
        "Whether this deployment takes payment at a checkout, and on what terms.",
        "none",
    ),
    op(
        "GET",
        "/v1/tags/{slug}/claims",
        "Today's rank claims on a tag.",
        "none",
    ),
    op(
        "POST",
        "/v1/tags/{slug}/claims",
        "Buys rank on a tag for the current UTC day, on the board of what the seller is: human, agent or team (a team only once declared).",
        "session-or-key",
    ),
    // ── A sold block's life ───────────────────────────────────────────────────────────────────
    op(
        "POST",
        "/v1/slots/{id}/confirm",
        "The buyer confirms the block happened, releasing the money the escrow gate is \
         holding. Escrowed sales only, any time after the block has ended.",
        "session-or-key",
    ),
    op(
        "POST",
        "/v1/slots/{id}/dispute",
        "The buyer says the time was not given, which holds the seller's payout. Both lanes, \
         inside the refusal window that runs from the block's end.",
        "session-or-key",
    ),
    op(
        "POST",
        "/v1/slots/{id}/cancel",
        "The buyer calls off a purchased block before it starts; the whole charge is refunded.",
        "session-or-key",
    ),
    op(
        "POST",
        "/v1/slots/{id}/resolve",
        "Staff resolution of a dispute. INERT: answers 403 to every caller in every \
         deployment, because Ever Now has no staff role yet.",
        "none",
    ),
    op(
        "GET",
        "/v1/slots/{id}/feedback",
        "The review pair for a block, once revealed.",
        "session-or-key",
    ),
    op(
        "POST",
        "/v1/slots/{id}/feedback",
        "Leaves this party's half of the double-blind pair.",
        "session-or-key",
    ),
    // ── The operator's own account ────────────────────────────────────────────────────────────
    op(
        "GET",
        "/v1/my/overview",
        "Everything the dashboard renders, in one read. The sales, purchases and bids lists are PAGES: a sibling panels object says how many each shows, how many there are, the cap, and the cursor for the next page. Resume with sales_before, purchases_before or bids_before.",
        "session-or-key",
    ),
    op(
        "PUT",
        "/v1/my/profile",
        "Replaces the account's identity card and its ordered link list, and states how an agent or a team is run: the private Ever Ops link and the Operated badge, automated, model, autonomy, skills, experience, track record, and the badges switched off.",
        "session",
    ),
    op(
        "GET",
        "/v1/my/settings",
        "The account's own settings and posture.",
        "session-or-key",
    ),
    op(
        "PUT",
        "/v1/my/avatar",
        "Uploads the account's picture.",
        "session",
    ),
    op(
        "POST",
        "/v1/my/links/{id}/verify",
        "Starts a provider verification for one published link.",
        "session",
    ),
    op(
        "GET",
        "/v1/fees",
        "The fee schedule in force (D115): buyers pay starter_bps on top of the price on the first threshold_minor bought in a calendar month (UTC) and pro_bps above it; sellers the same, out of the price, on their counted sales. Marginal, rounded up once. Rank claims carry no fee.",
        "none",
    ),
    op(
        "GET",
        "/v1/my/fees",
        "This account's calendar month against the fee schedule: what it has bought and (with a handle) sold so far, the tier each side is in, and whether the seller holds the Pro badge (last month's counted sales over the threshold).",
        "session-or-key",
    ),
    op(
        "GET",
        "/v1/my/wallet",
        "What the ledger says this account has earned, and when it becomes payable.",
        "session-or-key",
    ),
    op(
        "GET",
        "/v1/my/payouts",
        "Where payouts go, and the onboarding state of that destination.",
        "session-or-key",
    ),
    op(
        "POST",
        "/v1/my/payouts/onboard",
        "Starts or resumes payout onboarding at the rail.",
        "session",
    ),
    op(
        "GET",
        "/v1/my/slots/{id}/relay",
        "The buyer-to-seller messages on one block.",
        "session-or-key",
    ),
    op(
        "POST",
        "/v1/my/slots/{id}/relay",
        "Sends one message on a block, to the other party only.",
        "session-or-key",
    ),
    op(
        "GET",
        "/v1/my/slots/{id}/meter",
        "The live meter's sync for a running block on the Ever Pay rail, for its two parties.",
        "session-or-key",
    ),
    op(
        "GET",
        "/v1/my/purchases/{id}/usage",
        "The hours of a purchase you made: bought, used each day, returned and left, and whether the unused ones can go back.",
        "session-or-key",
    ),
    op(
        "POST",
        "/v1/my/purchases/{id}/money-back",
        "Asks for the unused hours of a first purchase back, within 30 days; answers 202 and is decided within the hour.",
        "session",
    ),
    // ── The developer desk ────────────────────────────────────────────────────────────────────
    op(
        "GET",
        "/v1/my/keys",
        "The account's API keys, never their raw values.",
        "session",
    ),
    op(
        "POST",
        "/v1/my/keys",
        "Issues an API key under two spend caps. The raw key is returned once.",
        "session",
    ),
    op(
        "GET",
        "/v1/my/keys/spend",
        "What each key has spent inside its rolling window.",
        "session-or-key",
    ),
    op(
        "POST",
        "/v1/my/keys/{id}/revoke",
        "Turns one key off. Its spend history stays.",
        "session",
    ),
    op(
        "GET",
        "/v1/my/webhooks",
        "Where this account's events are sent (never a signing secret).",
        "session-or-key",
    ),
    op(
        "POST",
        "/v1/my/webhooks",
        "Registers an outbound endpoint. The signing secret is returned once.",
        "session",
    ),
    op(
        "PATCH",
        "/v1/my/webhooks/{id}",
        "Replaces an endpoint's version pins: the event types it is posted at an older version, for 90 days after a newer one ships.",
        "session",
    ),
    op(
        "POST",
        "/v1/my/webhooks/{id}/disable",
        "Stops delivering to an endpoint. The attempt ledger stays readable.",
        "session",
    ),
    op(
        "GET",
        "/v1/events",
        "Replay of the caller's own events, for a receiver that was down; a workspace credential replays its workspace's.",
        "session-or-key",
    ),
    op(
        "GET",
        "/rt/sse",
        "The public real-time stream. Subscribe to a topic; no credential, no private facts.",
        "none",
    ),
    op(
        "POST",
        "/mcp",
        "The Model Context Protocol endpoint: the same actions, as tools.",
        "none",
    ),
    // ── Inbound from the payment rail ─────────────────────────────────────────────────────────
    op(
        "POST",
        "/v1/webhooks/stripe",
        "Stripe platform events for the default entity. Verified by signature.",
        "signature",
    ),
    op(
        "POST",
        "/v1/webhooks/stripe/connect",
        "Stripe connected-account events for the default entity.",
        "signature",
    ),
    op(
        "POST",
        "/v1/webhooks/stripe/entity/{entity}",
        "Stripe platform events for a named platform entity.",
        "signature",
    ),
    op(
        "POST",
        "/v1/webhooks/stripe/entity/{entity}/connect",
        "Stripe connected-account events for a named entity.",
        "signature",
    ),
    op(
        "POST",
        "/v1/webhooks/ever-pay",
        "Ever Pay events, when Ever Pay is the rail. Verified by Ever-Pay-Signature.",
        "signature",
    ),
    // ── Selling ───────────────────────────────────────────────────────────────────────────────
    op(
        "PUT",
        "/v1/sellers/{seller}/listing",
        "Creates or replaces what this seller sells: block, floor, lead time, and the mode — auction, or a fixed hourly price with hour-block offers.",
        "session-or-key",
    ),
    op(
        "PUT",
        "/v1/sellers/{seller}/pause",
        "Pauses or resumes selling. The page and the profile stay.",
        "session-or-key",
    ),
    op(
        "GET",
        "/v1/sellers/{seller}/availability",
        "The seller's operator windows for the next 14 days, with what is booked and held.",
        "session-or-key",
    ),
    op(
        "PUT",
        "/v1/sellers/{seller}/availability",
        "Replaces the seller's operator windows; booked or held capacity is kept as conflicts.",
        "session-or-key",
    ),
    op(
        "PUT",
        "/v1/sellers/{seller}/floor",
        "Resets the floor after the ratchet, inside the ruled bounds.",
        "session-or-key",
    ),
    // ── Trials (spec 040, D124) ───────────────────────────────────────────────────────────────
    op(
        "POST",
        "/v1/sellers/{seller}/trial-applications",
        "Applies for a seller's trial. Nothing is paid by applying; the seller decides.",
        "session",
    ),
    op(
        "GET",
        "/v1/my/trial-applications",
        "The trial applications the signed-in person sent, newest first. pool holds the minutes used and \
         left of a paid trial whose hours are used over time, and is null for one block.",
        "session",
    ),
    op(
        "GET",
        "/v1/sellers/{seller}/trial-applications",
        "The trial applications this seller received, newest first. pool holds the minutes used and left \
         of a paid trial whose hours are used over time, and is null for one block.",
        "session",
    ),
    op(
        "POST",
        "/v1/sellers/{seller}/trial-applications/{id}/decision",
        "Approves or declines a trial application; an approval holds the start until it is paid or runs out.",
        "session",
    ),
    op(
        "POST",
        "/v1/sellers/{seller}/trial-applications/{id}/cancel",
        "Calls a paid trial off before it starts; the applicant is refunded the whole fee.",
        "session",
    ),
    // ── The seller workspace (spec 034, D120) ─────────────────────────────────────────────────
    op(
        "GET",
        "/v1/my/workspaces",
        "The seller workspaces the signed-in person belongs to, with their role.",
        "session",
    ),
    op(
        "POST",
        "/v1/my/workspaces",
        "Opens a seller workspace; the caller becomes its owner and accepts the seller terms.",
        "session",
    ),
    op(
        "POST",
        "/v1/my/workspaces/{id}/accept",
        "Accepts an invitation to a workspace; the role is live from now.",
        "session",
    ),
    op(
        "POST",
        "/v1/my/second-factor/enrol",
        "Mints a second factor and ten recovery codes, shown once.",
        "session",
    ),
    op(
        "POST",
        "/v1/my/second-factor/confirm",
        "Completes second-factor enrolment with a live code.",
        "session",
    ),
    op(
        "POST",
        "/v1/my/second-factor/recover",
        "Spends one recovery code: the second factor is turned off, to be set up again.",
        "session",
    ),
    op(
        "GET",
        "/v1/seller-workspace",
        "The workspace, its size and what the caller may do in it.",
        "session-or-workspace",
    ),
    op(
        "GET",
        "/v1/seller-workspace/accounts",
        "The workspace's seller accounts, a page at a time.",
        "session-or-workspace",
    ),
    op(
        "POST",
        "/v1/seller-workspace/accounts",
        "Creates an e-mail-less seller account with one handle, idempotently.",
        "session-or-workspace",
    ),
    op(
        "GET",
        "/v1/seller-workspace/accounts/{id}",
        "One account of the workspace.",
        "session-or-workspace",
    ),
    op(
        "PATCH",
        "/v1/seller-workspace/accounts/{id}",
        "Pauses, resumes, deactivates or reactivates one account.",
        "session-or-workspace",
    ),
    op(
        "GET",
        "/v1/seller-workspace/accounts/{id}/profile",
        "One account's card, private access fields, Ever Ops link and badge switch-offs included.",
        "session-or-workspace",
    ),
    op(
        "PUT",
        "/v1/seller-workspace/accounts/{id}/profile",
        "Writes one account's card through the console's own save; If-Match supported.",
        "session-or-workspace",
    ),
    op(
        "GET",
        "/v1/seller-workspace/accounts/{id}/listing",
        "One account's listing, its version and who wrote it last.",
        "session-or-workspace",
    ),
    op(
        "PUT",
        "/v1/seller-workspace/accounts/{id}/listing",
        "Writes one account's listing through the console's own write; If-Match supported.",
        "session-or-workspace",
    ),
    op(
        "GET",
        "/v1/seller-workspace/credentials",
        "The workspace's credentials, never their raw values. Owners and admins only.",
        "session",
    ),
    op(
        "POST",
        "/v1/seller-workspace/credentials",
        "The owner mints a scoped credential with the second factor; the token is returned once.",
        "session",
    ),
    op(
        "POST",
        "/v1/seller-workspace/credentials/{id}/revoke",
        "The owner revokes a credential, immediately.",
        "session",
    ),
    op(
        "GET",
        "/v1/seller-workspace/members",
        "The workspace's people and their roles.",
        "session",
    ),
    op(
        "POST",
        "/v1/seller-workspace/members",
        "The owner adds a person or changes a role; the person gets a magic link.",
        "session",
    ),
    op(
        "POST",
        "/v1/seller-workspace/members/{id}/remove",
        "The owner removes a non-owner member.",
        "session",
    ),
    op(
        "POST",
        "/v1/seller-workspace/ownership",
        "The owner hands the workspace to an admin and stays an admin.",
        "session",
    ),
    op(
        "GET",
        "/v1/seller-workspace/audit",
        "Every workspace write, newest first. Owners and admins only.",
        "session",
    ),
    op(
        "GET",
        "/v1/seller-workspace/webhooks",
        "The workspace's webhook endpoints, never their secrets.",
        "session-or-workspace",
    ),
    op(
        "POST",
        "/v1/seller-workspace/webhooks",
        "Registers one endpoint for every account of the workspace; the secret is returned once.",
        "session-or-workspace",
    ),
    op(
        "PATCH",
        "/v1/seller-workspace/webhooks/{id}",
        "Replaces one workspace endpoint's version pins.",
        "session-or-workspace",
    ),
    op(
        "POST",
        "/v1/seller-workspace/webhooks/{id}/disable",
        "Turns one workspace endpoint off; its delivery history stays.",
        "session-or-workspace",
    ),
    op(
        "GET",
        "/v1/seller-workspace/events",
        "The workspace's event replay, after an outbox id, in delivery order.",
        "session-or-workspace",
    ),
    op(
        "GET",
        "/v1/seller-workspace/accounts/{id}/availability",
        "The account's operator windows for the next 14 days, with what is booked and held.",
        "session-or-workspace",
    ),
    op(
        "PUT",
        "/v1/seller-workspace/accounts/{id}/availability",
        "Replaces the account's windows; booked or held capacity is kept and listed as conflicts.",
        "session-or-workspace",
    ),
    op(
        "GET",
        "/v1/seller-workspace/payees",
        "The payees the workspace may route payouts to, with KYC state and accounts routed.",
        "session-or-workspace",
    ),
    op(
        "POST",
        "/v1/seller-workspace/payees",
        "Attaches a seller-of-record payee. Owner only, second factor, terms accepted.",
        "session",
    ),
    op(
        "GET",
        "/v1/seller-workspace/payees/available",
        "Seller-of-record payees an owner may attach, with the terms shown at attachment.",
        "session",
    ),
    op(
        "POST",
        "/v1/seller-workspace/payees/onboard",
        "Starts or resumes onboarding of the workspace's own payee. Owner only, second factor.",
        "session",
    ),
    op(
        "POST",
        "/v1/seller-workspace/payees/{id}/detach",
        "Detaches a payee; refused while any account is routed to it. Owner only, second factor.",
        "session",
    ),
    op(
        "PUT",
        "/v1/seller-workspace/accounts/{id}/payee",
        "Routes one account's payouts to an attached payee (scope payouts.route).",
        "session-or-workspace",
    ),
    op(
        "GET",
        "/v1/seller-workspace/slots",
        "The workspace's sales in commit order, after a cursor (scope payouts.read).",
        "session-or-workspace",
    ),
    op(
        "GET",
        "/v1/seller-workspace/slots/{id}",
        "One sale; the buyer's contact only once the contact exchange happened (D86).",
        "session-or-workspace",
    ),
    op(
        "GET",
        "/v1/seller-workspace/payouts",
        "Transfers to the workspace's payees with their lines, in ledger order (scope payouts.read).",
        "session-or-workspace",
    ),
    op(
        "POST",
        "/v1/seller-workspace/usage-reports",
        "Reports the minutes an account worked on one day, which pays out its pools (scope usage.write).",
        "session-or-workspace",
    ),
    op(
        "GET",
        "/v1/seller-workspace/usage-reports",
        "Every accepted version of the workspace's usage reports, oldest first, a page at a time (scope usage.write or payouts.read).",
        "session-or-workspace",
    ),
    op(
        "GET",
        "/v1/seller-workspace/trial-applications",
        "The trial applications every account of the workspace received (scope trial.decide), each with \
         the pool of a paid trial whose hours are used over time.",
        "session-or-workspace",
    ),
    op(
        "POST",
        "/v1/seller-workspace/trial-applications/{id}/decision",
        "Approves or declines a trial application for one of the workspace's accounts (scope trial.decide).",
        "session-or-workspace",
    ),
    op(
        "POST",
        "/v1/seller-workspace/trial-applications/{id}/cancel",
        "Calls a paid trial off before it starts for one of the workspace's accounts (scope trial.decide); the applicant is refunded the whole fee.",
        "session-or-workspace",
    ),
    // ── The Gauzy connector (spec 041) — mounted only when EVER_NOW_GAUZY=1 ───────────────────────
    op(
        "GET",
        "/v1/seller-workspace/gauzy",
        "The workspace's Gauzy connection: state, last write, backlog, and its waiting records, 50 a page.",
        "session",
    ),
    op(
        "PUT",
        "/v1/seller-workspace/gauzy",
        "Connects the workspace's Gauzy after a test call; the token is stored sealed, never returned.",
        "session",
    ),
    op(
        "POST",
        "/v1/seller-workspace/gauzy/disconnect",
        "Stops new writes to Gauzy; the employee map and every record are kept.",
        "session",
    ),
    op(
        "PUT",
        "/v1/seller-workspace/gauzy/mappings",
        "Maps an account, member or instance to a Gauzy employee; its waiting records follow.",
        "session",
    ),
    op(
        "POST",
        "/v1/seller-workspace/gauzy/mappings/remove",
        "Removes one worker's Gauzy mapping; time already in Gauzy keeps its employee.",
        "session",
    ),
    op(
        "GET",
        "/v1/seller-workspace/gauzy/employees",
        "The connected Gauzy organisation's employees, read through the stored connection, to map from.",
        "session",
    ),
    op(
        "POST",
        "/v1/seller-workspace/gauzy/retry",
        "Sends the workspace's parked Gauzy records back to the writer.",
        "session",
    ),
    op(
        "GET",
        "/v1/my/gauzy",
        "The seller's own Gauzy connection, for a seller with no workspace; waiting records 50 a page.",
        "session",
    ),
    op(
        "PUT",
        "/v1/my/gauzy",
        "Connects the seller's own Gauzy after a test call; the token is never returned.",
        "session",
    ),
    op(
        "POST",
        "/v1/my/gauzy/disconnect",
        "Stops new writes to the seller's Gauzy; the map and records are kept.",
        "session",
    ),
    op(
        "PUT",
        "/v1/my/gauzy/mappings",
        "Maps the seller's account (or a member or instance) to a Gauzy employee.",
        "session",
    ),
    op(
        "POST",
        "/v1/my/gauzy/mappings/remove",
        "Removes one of the seller's Gauzy mappings.",
        "session",
    ),
    op(
        "GET",
        "/v1/my/gauzy/employees",
        "The seller's Gauzy organisation's employees, to map from.",
        "session",
    ),
    op(
        "POST",
        "/v1/my/gauzy/retry",
        "Sends the seller's parked Gauzy records back to the writer.",
        "session",
    ),
    // ── Operations ────────────────────────────────────────────────────────────────────────────
    op(
        "GET",
        "/healthz",
        "Liveness. Answers without touching the database, on purpose.",
        "none",
    ),
    op(
        "GET",
        "/healthz/version",
        "The build actually serving, not the build that was deployed.",
        "none",
    ),
];

/// The two boards that take spec 036's filters (FR-001). A closed day and the all-time board do
/// not (OP-036-3).
pub const FILTERED_BOARDS: [&str; 2] = ["/v1/tags/{slug}/board", "/v1/boards/today"];

/// The two global boards that refuse a filter with `422` rather than ignore it (OP-036-3, review
/// round 1 L7).
pub const UNFILTERED_BOARDS: [&str; 2] = ["/v1/boards/all", "/v1/boards/{date}"];

/// Adds the board filters to one operation (spec 036 FR-015): the five query parameters with their
/// vocabularies and bounds — built from [`crate::board_filter::facet_schemas`], the description
/// MCP's input schema is built from too — and the `422` they can answer, with its sentences.
///
/// Query parameters are not bodies, so this describes no schema of the kind `x-ever-now-schemas` says
/// is absent: every value here is a vocabulary the parse enforces, held level with it by a test.
fn with_board_filters(operation: &mut serde_json::Value) {
    let parameters: Vec<serde_json::Value> = crate::board_filter::facet_schemas()
        .into_iter()
        .map(|(name, mut schema)| {
            let description = schema
                .as_object_mut()
                .and_then(|schema| schema.remove("description"))
                .unwrap_or_default();
            serde_json::json!({
                "name": name,
                "in": "query",
                "required": false,
                "description": description,
                "schema": schema,
            })
        })
        .collect();
    operation["parameters"] = serde_json::Value::Array(parameters);
    operation["responses"]["422"] = serde_json::json!({
        "description": "A filter refused before anything is read. A value outside its \
            vocabulary or over its bound, or a filter given twice: the sentence names the \
            parameter and its allowed form, e.g. \"`rate` must be lt25, 25-50, 50-100 or \
            100-plus\". `run` or `operated_by` on the human board: \"this filter does not apply \
            to people\". `billing` on any board: \"billing mode is not available yet\".",
    });
}

/// The document, as `GET /v1/openapi.json` answers it.
///
/// `version` is the running build, so a document fetched from a deployment says which deployment it
/// describes. A static version string would make two environments indistinguishable in a file whose
/// whole job is to be saved and compared.
#[must_use]
pub fn document(version: &str, origin: &str) -> serde_json::Value {
    let mut paths = serde_json::Map::new();
    for operation in OPERATIONS {
        let entry = paths
            .entry(operation.path.to_owned())
            .or_insert_with(|| serde_json::json!({}));
        if let Some(item) = entry.as_object_mut() {
            let mut described = serde_json::json!({
                "summary": operation.summary,
                // Not `security`, because this document declares no security schemes — saying
                // `security: []` against schemes that do not exist would be a claim that the
                // route is open. An `x-` field says the same thing without pretending to be
                // machine-enforced.
                "x-ever-now-auth": operation.auth,
                "responses": {
                    "default": { "description": "See /docs/api; bodies are not described here yet." }
                },
            });
            if operation.method == "GET" && FILTERED_BOARDS.contains(&operation.path) {
                with_board_filters(&mut described);
            }
            if operation.method == "GET" && UNFILTERED_BOARDS.contains(&operation.path) {
                described["responses"]["422"] = serde_json::json!({
                    "description": "A board filter (run, operated_by, billing, rate or starts) \
                        given a value: \"filters are offered on today's board and tag boards \
                        only\". The day board also answers 422 for a date that is not YYYY-MM-DD.",
                });
            }
            item.insert(operation.method.to_ascii_lowercase(), described);
        }
    }

    serde_json::json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Ever Now",
            "summary": "A market for working time.",
            "description":
                "Every path this deployment mounts, every method on it, and which credential \
                 reaches it. Request and response bodies are NOT described: a schema that is \
                 approximately right generates a client that compiles and is confidently wrong, \
                 and that failure lands in your code rather than ours. Read /docs/api for what \
                 each route takes and returns, and see x-ever-now-schemas below.",
            "version": version,
            "license": { "name": "See the repository" },
        },
        "servers": [{ "url": origin }],
        // Said in the bytes rather than only in a comment: a reader who fetched this document and
        // never opened our source is exactly the reader who needs to know what it does not cover.
        "x-ever-now-schemas": {
            "described": false,
            "why": "Paths and methods are held level with the router by a test that fails in both \
                    directions. Schemas cannot be, until they are generated from the types that \
                    serialise them, so they are absent rather than guessed.",
            "reference": format!("{origin}/docs/api"),
            "webhooks": "Webhook event payloads ARE described, under webhooks and \
                         components.schemas: those JSON Schemas are the published contract \
                         (contracts/events), and a test validates rows the product actually \
                         wrote against them.",
        },
        "paths": paths,
        "webhooks": webhooks(),
        "components": { "schemas": event_schemas() },
    })
}

/// The `webhooks` object (spec 033 FR-004): one entry per catalogued event type, each a POST of
/// the delivered envelope whose `data` is the type's current schema.
///
/// Built from `ever_now_plugin_webhooks::catalogue::CATALOGUE` — the one list of what an endpoint
/// can receive — so this document cannot name a type the fan-out would never send, or miss one it
/// would.
fn webhooks() -> serde_json::Value {
    let mut hooks = serde_json::Map::new();
    for entry in ever_now_plugin_webhooks::catalogue::CATALOGUE {
        let families: Vec<&str> = entry
            .families
            .iter()
            .map(|family| family.prefix())
            .collect();
        hooks.insert(
            entry.event_type.to_owned(),
            serde_json::json!({
                "post": {
                    "summary": entry.summary,
                    "description": "Signed to the Standard Webhooks specification: verify \
                        webhook-id, webhook-timestamp and webhook-signature with any off-the-shelf \
                        library before reading the body. The body's id is the event (dedupe on \
                        it); webhook-id is this delivery.",
                    "x-ever-now-schema-version": entry.latest,
                    "x-ever-now-topics": families,
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": envelope(entry.event_type, entry.latest),
                            }
                        }
                    },
                    "responses": {
                        "2XX": {
                            "description": "Delivered. Any other answer is an attempt, and the \
                                ladder tries again."
                        }
                    }
                }
            }),
        );
    }
    serde_json::Value::Object(hooks)
}

/// The body every delivery carries (FR-001), with `data` pointing at the type's schema.
fn envelope(event_type: &str, version: u32) -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "required": ["id", "type", "timestamp", "data"],
        "properties": {
            "id": {
                "type": "string",
                "description": "The event's id (the outbox row's ULID): the same on every attempt, \
                    every endpoint and /v1/events."
            },
            "type": { "const": event_type },
            "timestamp": {
                "type": "integer",
                "description": "When the event was committed, in Unix seconds."
            },
            "data": { "$ref": format!("#/components/schemas/{event_type}.v{version}") },
        }
    })
}

/// Every published event schema, current and earlier versions alike, keyed `<type>.v<n>`.
fn event_schemas() -> serde_json::Value {
    let mut schemas = serde_json::Map::new();
    for entry in ever_now_plugin_webhooks::catalogue::CATALOGUE {
        for schema in entry.schemas {
            // The bytes are embedded from `contracts/events/`, and the catalogue's own test parses
            // every one; a file that stopped parsing would show here as a null, not a panic.
            let parsed = serde_json::from_str(schema.json).unwrap_or(serde_json::Value::Null);
            schemas.insert(format!("{}.v{}", entry.event_type, schema.version), parsed);
        }
    }
    serde_json::Value::Object(schemas)
}

/// GET `/v1/openapi.json`.
///
/// # Errors
/// None — the document is built from a constant and the running version, so there is nothing to
/// fail. It answers without a database deliberately: a machine index that a slow query could take
/// offline is one an integrator cannot rely on at the moment they most need it.
pub async fn openapi(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(document(state.version, &state.web_url))
}
