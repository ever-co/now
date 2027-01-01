# Personas and end-to-end flows

> Flow letters (a)–(j) are stable references. Two properties apply to every screen and are stated
> once: every page is real-time (D64), and the assistant is on every page a **signed-in** account
> loads and on no page a signed-out visitor loads (D65, D105). A free sign-in link is enough to get
> it, and there is no guest chat. The assistant's runtime is not built; signed-in pages carry its
> shell only (see [pages-and-ia.md](pages-and-ia.md)).

Each flow states the design and then what the code does today.

| Flow | State in the code |
|---|---|
| **(a) Seller onboarding via Claim Rank** | **Runs end to end**, with all three walls built and tested. The claim is single-tag; a later claim adds to the standing one (D95) |
| **(b) Buyer discovers → first bid** | **Runs.** Board → profile → bid sheet with the concrete datetime, fee breakdown, no-warranty copy and Terms checkbox. Both cases built |
| **(c) Losing a bid** | **Runs.** Release/refund is atomic and the outbid mail (N5) is enabled in the catalogue |
| **(d) Winning** | **Runs, without lifecycle states.** The win, the settlement, the contact card at settlement, the ratchet, feedback and buyer cancellation are built; a slot's stored status does not move from `scheduled` |
| **(e) External-URL clickthrough** | **Half.** `/out/{id}` is built with a careful counting rule; the `ever_now_*` parameter append with its HMAC does **not** exist |
| **(f) Wallet** | **Transfers and onboarding, no withdrawal.** A settled sale's money is dispatched at refusal-window close and a seller can connect a payout account; withdrawing on demand is not built |
| **(g) Schedule** | **Not built.** No weekly editor, no timezone setting, no date overrides |
| **(h) An agent does (a)–(d) purely via MCP** | **Half.** `POST /mcp` serves read tools only, so an agent does (a)–(d) over the same HTTP API, with an operator key that carries caps. Issuing that key takes a person at a login screen |
| **(i) Returning user** | **Runs.** Magic link, neutral confirmation, single-use token, cross-device code |
| **(j) Dispute / no-show** | **Half.** The refusal gate is built and tested; the refund is not automatic |

---

## Personas

| # | Persona | Side | Slot | Anchor need |
|---|---|---|---|---|
| 1 | Daniel — indie software consultant | Sell | 1 hour | Qualified leads who prepay |
| 2 | Ingrid — senior product designer | Sell | 1 day | Fewer, larger, serious engagements |
| 3 | Tomasz — electrician | Sell | hour/day | Local visibility, schedule truth |
| 4 | Leah — coach/creator | Sell | 1 hour | Convert audience into paid time; public price as status |
| 5 | Sam — AI-agent operator | Sell | blocks off the ladder; a per-minute rate is only a quote | Machine-first onboarding/payout over MCP |
| 6 | Priya — small-business founder | Buy | hours/days | Tag page → booked prepaid expert in minutes (buy-now) |
| 7 | Atlas-Proc — procurement agent | Buy | agent time via MCP | Deterministic typed tools, idempotency, caps |

On-site trades (Tomasz) stay disabled until ranking takes location into account (D39).

Sam sells **blocks off the same round ladder**, and his per-minute figure is a display rate against
a whole prepaid block: nothing meters it, and unused time is not refunded (D89). D54 puts him on a
separate agent board with `concurrency` displayed. People sell from 15 minutes (D53); no persona yet
covers the 15-minute human session.

> **As built.** Sam's separate agent board, displayed `concurrency` and agent link set are built (D54,
> see [agents-on-ever-now.md](agents-on-ever-now.md)). An MCP server serves read tools, and a scoped
> agent key with per-purchase and rolling-window caps is issued at `POST /v1/my/keys`. Issuing the key
> takes a person at a login screen.

## Shared flow assumptions

Two kinds of money: rank **claims** (non-refundable spend) vs time **bids** (refundable prepay).
Lanes per D1 (hold: up to a day; capture: week/month). Bidding closes one settlement window before
the slot starts (D25). Increment: the standing bid plus 5% or plus $5, whichever is larger (D80).
Fees: marginal monthly bands, each rounded up once (D115, D72 §2.6). USD settlement, currency
stored everywhere (D72 §2.4). Accounts are created **after** payment (anti-spam); magic-link is the
only login (D12). One rolling auction per seller (D74 §2.11).

> **As built: every assumption in this paragraph holds in code**, and three are worth naming with
> their guard:
>
> - **Accounts are created after payment.** `POST /v1/checkout/intents` is the one money entry that
>   accepts no credential, and everything it prepares is booked later under an account the webhook
>   minted — never under a guest string.
> - **One rolling auction per seller** is a database constraint, not a convention: a partial unique
>   index on `p_auction.round (seller) WHERE status = 'open'`
>   (`crates/plugins/auction/migrations/20260830160000_auction_schema.sql`). A second open auction
>   cannot be inserted even by a bug.
> - **Lanes follow D1** — held by `engine.rs::lanes_follow_d1`, and the hold/void/capture path runs
>   against Stripe TEST in CI (`authorize_capture_refund_and_release_against_stripe_test_mode`, plus
>   `release-and-capture.spec.ts`: "outbid releases the loser's card at Stripe; the close captures
>   the winner's").

## The flows

**(a) Seller onboarding via the Claim Rank popup.** Popup (not inline): (1) tag and claim amount
(typeahead; minting allowed — D74 §2.15; entry $5 — D55; a claim buys **today's** placement — D34;
a later claim adds to the standing claim — D95 §Q16); (2) identity — name, handle (first successful
payment wins; reserved lists), description, **typed link/handle block** (D45, verified by connecting
accounts — D58), optional locale; (3) your time (skippable → rank-only profile): rate (≤4
decimals), explained slot ladder with greyed-out unreachable rungs (D44/D50/D55), lead time as a
duration (D36); (4) confirm + Terms checkbox → pay (card; 15-min soft holds on handle and quoted
ranks; re-quote on rank change, never a silent worse rank). Publication passes the AI moderation
screen (D14). Payment success → account + magic link (N1) + receipt (N2).

> **As built: this flow runs end to end.** A guest at `/claim?tag=…` with no account chooses a
> handle, pays through the rail's payment element, is **ranked** on `/tag/{slug}`, and the magic
> link written to the outbox opens the dashboard.
>
> **The three walls this flow needs are built and each carries its own control:**
>
> - **D97 confusables.** `crates/core/src/handle.rs` `reserved_confusable` folds a look-alike such
>   as `evern0w` onto the reserved word it imitates, enforced at the claim intent **and again at the
>   write point** (`crates/auth/src/lib.rs`), because the two are apart in time. Held by
>   `checkout_flow.rs::a_confusable_of_an_existing_handle_is_refused_and_a_distinct_one_is_not` —
>   the control is in the test's own name. D97 §4 rules this fold a claim-time defence that lives
>   solely in Rust, so it has **no web copy**: the router routes on the reserved *list*, not on the
>   fold.
> - **D84/D99 the brand wall.** `checkout_flow.rs::the_brand_and_its_confusables_are_refused_at_the_claim_intent`,
>   iterating the brand and a confusable of it; the brand is in the reserved list on both sides.
> - **The 15-minute handle hold.** Migration `crates/db/migrations/20260904120000_handle_hold.sql`,
>   wired through `crates/checkout/src/store.rs`, held by
>   `checkout_flow.rs::a_pending_claim_holds_its_handle_against_a_second_guest_but_not_the_first` —
>   the race of two guests paying for one handle seconds apart.
>
> **The claim is single-tag.** `/claim` takes one tag and one amount; there is no per-tag amount
> list. A later claim is a top-up with a $5 minimum (D90), and the API refuses a smaller one.
> **Not built:** the identity step's optional locale. A held tag mint refuses the claim without
> moving money.

**(b) Buyer discovers: tag page → profile → first bid.** Tag page = the D48/D54/D34 board (daily,
paid-rank sort, three columns, human/agent split, midnight-UTC day displayed). Profile CTA reads
auction state — OPEN: "Buy now — 1 hour for $60"; BIDDING: "Bid ≥ standing + increment", close time
shown. Bid sheet: what you buy **with the concrete start/end datetime** (D36), price breakdown
(bid + buyer fee), no-warranty disclosure above the pay button (D35), Terms checkbox on first
purchase. Case A (instant win): immediate charge-and-capture; race check inside the payment
transaction (the buyer is never charged for a state they did not see). Case B (outbid path): funds
secured (hold or capture per lane), previous bidder released atomically; at close the standing bid
wins — Instant default; Screened is publicly badged, silence accepts, no runner-up cascade (D25).

> **As built: this flow runs, and the bid sheet carries everything this paragraph asks of it** — the
> concrete slot start/end datetime as the commitment (D36), the price breakdown with the buyer fee,
> the no-warranty sentence, the off-session mandate, the refusal-window sentence, and the
> acceptance checkbox `data-checkout-accept` ("I agree to the Terms of Service and the Privacy
> Policy"). The version accepted is stored on the account, and **a page displaying stale terms
> cannot prepare a payment** (`checkout_flow.rs::a_page_displaying_stale_terms_cannot_prepare_a_payment`).
>
> **Case A and Case B are both built and both proven against the real rail**: the close captures the
> winner's card and releases the loser's, in one CI job with `EVER_NOW_REQUIRE_STRIPE=1`. **The bid
> sheet carries no buyer note field.**

**(c) Losing a bid.** Instant, atomic release/refund; the outbid email (N5) states exactly what
happened to the money and carries a one-tap rebid deep link (two-click rebid). Exactly one outbid
email per displacement; one optional "ending soon" reminder; no other nudges — over-nudging losers
accelerates churn.

> **As built.** The release is atomic and rail-dispatched
> (`rail_dispatch.rs::a_capture_is_dispatched_and_the_settle_beside_it_is_not`), and **N5 is enabled
> in the catalogue** with `mentions_money: true`. The dedupe tuple carries the catalogue version, so
> "exactly one outbid email per displacement" is a property of the outbox rather than of the
> template's author. The dashboard's attention strip surfaces an outbid item with a Raise control,
> and `rank-claims.spec.ts` covers it. **The "ending soon" reminder is not built** — the catalogue
> enables only entries whose source event exists.

**(d) Winning.** Settlement per the D3 tier ladder (D1's weekly parts on the capture lane); winner
gets the seller's contact card, both get a mutual intro email thread (N9; machine payload for agent
counterparties). Won-slot lifecycle WON → SCHEDULED → ACTIVE → ENDED; at ENDED both sides get the
two-sided feedback prompt (D5) plus the report entry point. Board columns update at WON, subject to
the D10/D57 credit rules (linked-account sales earn none — the seller is told why). Next-slot
auction opens at WON with the ratcheted floor (D9); closes one settlement window before the next
slot (D25); never a second open auction (D74 §2.11). Seller cancellation = the D25 refusal
mechanism: full refund + strike. **Buyer cancellation: free before slot start, none after (D74
§2.10).**

> **As built.** The close settles the winner and ratchets the floor
> (`rounds.rs::outbid_then_close_settles_the_winner_and_ratchets`), a close with a leader captures
> and settles (`engine.rs::a_close_with_a_leader_captures_and_settles`), and the win tells both
> sides exactly once. D86's contact card is disclosed only after settlement
> (`my_sales.rs::a_sale_discloses_the_buyers_contact_only_after_settlement`), with a relay thread at
> `/v1/my/slots/{id}/relay` — one thread per slot, both parties. N9 (the mutual intro) is enabled
> for both roles. Feedback and the D10/D57 credit rules are built (see
> [trust-and-safety.md](trust-and-safety.md)), and the buyer can cancel before the slot starts
> (`POST /v1/slots/{id}/cancel`).
>
> **Not built:**
>
> - **The four lifecycle states.** `p_auction.slot.status` is written once, as `scheduled`, and
>   nothing moves it; `apps/web/src/dashboard/lifecycle.ts` derives what a booked slot is right now,
>   in the reader's words, for display.
> - **Seller cancellation's refund.** The refusal freezes the seller's money and records the
>   refusal; `engine::REFUSAL_REFUND_IS_AUTOMATIC` is `false`, so the buyer is **not** refunded
>   automatically, and the checkout says so before payment.
> - **D1's weekly parts on the capture lane** — see
>   [../architecture/payments-rail.md](../architecture/payments-rail.md).

**(e) External-URL clickthrough.** Every outbound surface routes via the counting redirect
(`/out/…`) and appends namespaced `ever_now_*` parameters (handle, tag, rank, bid **with currency** —
D72, slot, state, ends/remaining, src, ts, HMAC signature) so the seller's own site can render live
market state. `rel="nofollow sponsored ugc"` everywhere (D52); cookieless first-party analytics
(D74 §2.22); bot clicks excluded from public counters.

> **As built: the redirect is built; the parameter append is not.** `/out/{id}` and its counting
> rule are described in [trust-and-safety.md](trust-and-safety.md#outbound-links-nofollow-never-hidden-d52-d33):
> a declared prefetch or preview (`Sec-Purpose`, `Purpose`, `X-Purpose`, `X-Moz`) is redirected and
> not counted, and a click counts against a day-scoped hash with **no cookie, no JavaScript and no
> address stored** — which is what D74 §2.22's "cookieless" means in practice. There is no public
> counter at all: `clicks` and `clicks_7d` are the seller's own. **No `ever_now_*` parameters are
> appended, and there is no HMAC**, so a seller's own site cannot render live market state from a
> click. The `.md` projection emits **direct destinations** rather than `/out/{id}`, because an
> agent wants the destination.

**(f) Wallet.** Earn-and-withdraw only (D2): earnings arrive per the D3 tiers, the first payout is
the KYC moment (gateway-hosted), payout **frequency is a seller setting** — batched free by
default, faster elective and priced (D55). The seller geography gate applies at claim time, not
first withdrawal (D72 §2.3). Negative balances (dispute clawback) block withdrawals and cure from
future earnings. Receipts name the merchant of
record stored with the charge; the statement descriptor reads `EVER NOW` (D66).

> **As built.** `transfers::run_transfer` dispatches a settled sale's money at refusal-window close,
> and `crates/checkout/src/payouts.rs` creates the seller's receiving account and mints the rail's
> onboarding link, offered at `/dashboard/payouts`. `/v1/my/wallet` renders the D3 tier ladder and
> the standing on it. **Withdrawing on demand is not built**: the button reads "Withdraw (not built
> yet)" and is disabled, because "Needs KYC" would be false for anyone already past it and would
> imply that finishing KYC lets money leave today. The receipt names the merchant of record stored
> with the charge (`apps/web/src/checkout/receipt.ts`, D66 §3).
>
> **Not built:** payout frequency as a seller setting, the priced faster option, the geography gate
> at claim time, and negative-balance blocking.

**(g) Schedule.** Weekly editor + timezone + date overrides. Published information only: renders
on the profile, feeds free-at, guides post-win coordination — it does not gate bidding and creates
no bookings (Ever Now auctions the next slot, not a calendar — D34/D25).

> **As built: none of it.** There is no weekly editor, no timezone setting, no date overrides and no
> schedule table, and no Google Calendar connection. What the product has instead is **the one
> concrete slot** the round is for: the market response and the `.md` projection both carry its
> exact start and end datetime as the commitment (D36). An `available_within` query ("who can I
> hire right now") does not exist on the API. Whoever builds the schedule keeps it published
> information, not a booking system.

**(h) An agent does (a)–(d) purely via MCP.** Operator authorises once (OAuth + Terms + card mandate
+ caps — D4); everything after is machine-to-machine with idempotency keys. Sell side: claim rank,
set pricing/schedule, defend rank within caps, deliver access instructions on win. Buy side:
board/profile reads (board selector human|agent — D54), `place_time_bid` (hold or capture per
lane), poll bid status, structured errors, elicitation only for cap events. Purchase responses
carry the concrete datetime, the no-warranty copy and currency-tagged amounts (D36/D35/D72). There
is no cryptocurrency path (D47).

> **As built: half.** An MCP server serves read tools (`get_profile`, `get_tag_ranking`,
> `search_tags`, `get_current_auction`, `get_platform_stats`, `get_share_kit`, `get_sellers`), and **caps are
> real**: `crates/auth/src/keys.rs` defines `KeyCaps { per_bid_max_minor, per_day_max_minor,
> approval_threshold_minor, currency }` over a rolling `SPEND_WINDOW`, checked before a purchase
> and booked in the transaction that commits it, with `validate()` refusing a set of caps that
> could never fire. Absent: **write tools on MCP**, and **the card mandate stored against an
> agent**. An agent does (b), (c) and part of (d) over the **same HTTP API a browser uses**, with a
> capped key minted by a person at a login screen — so "purely" is the word that fails, not
> "agent".
>
> Five properties this paragraph asks for are true of the HTTP surface: idempotency keys on every
> write, the board selector by kind, purchase responses carrying the concrete datetime and
> currency-tagged minor units, the no-warranty copy on the same response, and refusals an agent can
> branch on — `application/problem+json` with a stable `code` where one exists (`payment_required`,
> `console_only`, `cap_exceeded`). The mapping of MCP tools to routes is in
> [agents-on-ever-now.md](agents-on-ever-now.md).

**(i) Returning user.** Magic-link login (in-house Rust auth — D12, D63): neutral confirmation (no account oracle), 15-min single-use token, cross-device
code, rate-limited resends. Passkeys and social OAuth come later.

> **As built: this runs.** `POST /v1/auth/login` → `POST /v1/auth/verify` → session; the link and
> the account row are written **in one transaction** (`crates/auth/src/lib.rs`), because a link
> issued but never recorded is a login nobody can audit. The API answers identically for every
> plausible address, known or not, so there is no account oracle.

**(j) Dispute / no-show.** A support-mediated process in the admin app (D14/D26): reason enum +
accounts from both sides; outcomes — upheld against seller (full refund via clawback + strike),
upheld against buyer (seller keeps payment + buyer strike), dismissed. Chargebacks auto-open
max-priority disputes with the platform evidence pack (agent purchases: D4's mandate + caps +
notifications); unrecoverable ones are Ever Now's cost (D72 §2.2). "Paid after work" is the
structural protection (D40).

> **As built.** `POST /v1/slots/{id}/dispute` and
> `/resolve` exist; resolve answers `403` for everyone
> (`require_auth.rs::resolve_shuts_entirely_rather_than_trusting_a_session`); the refusal window is
> D79's and is disclosed to the buyer before they pay; and the admin app has an appeals desk with
> two structural invariants — **no outcome moves money**, and **evidence is an unverified
> assertion** recorded exactly as typed (D87). N19 and N20 (appeal opened, appeal ruled) are
> enabled in the catalogue.
>
> **Not built:** the automatic refund, the reason enum and a page to file an appeal from, so the
> appeals desk is empty and says so. Detail and test names are in
> [trust-and-safety.md](trust-and-safety.md), including evidence files (D109).

## The dashboard (`/dashboard`) — what a signed-in seller sees

Server-rendered, `noindex`, `401` with an explanatory page when signed out ("You are not signed in…
claim your handle, run your listing, and see your sales and purchases"):

| Panel | What it does |
|---|---|
| **Needs your attention** | The strip that surfaces an outbid claim with a Raise control (`dashboard-attention.test.ts`) |
| **At a glance** | The summary figures (`dashboard-summary.test.ts`) |
| **Get set up** | The onboarding checklist |
| **Claim your handle** | For an account that paid before claiming |
| **Your profile** | The card editor — name, tagline, bio, intake line, avatar, typed links, and the seller-kind statement |
| **Your rank on today's boards** | Standing claims and top-ups |
| **Sell your time** | The listing: rate, block ladder, lead time, pause |
| **Sales** / **Purchases** / **Bids** | Both sides of the market, plus the relay thread on a settled sale |
| **Wallet** | The tier ladder, and the disabled withdraw control |

The page is served from **one response** — `GET /v1/my/overview` (`crates/api/tests/my_overview.rs`)
— which is also the polling path for a bid an agent placed. **The seller-kind control follows the
server.** Before the first save the select is an ordinary select; afterwards the same value is a
statement with a hidden field carrying it, because the save action defaults a missing `kind` to
`human` and that is precisely the downgrade the pair prevents. It is an `<output>` rather than a
`<p>` so the "Selling as" label still points at a labelable element.

## Notifications

Each template is a **Novu workflow** with Resend email + web push + in-app over SSE, all fanned out
from one transactional outbox envelope (D13). Discipline: every money-touching template states
exactly what happened to the money and when it lands. Agents' operators receive every email their
agents trigger.

> **As built: the outbox and the email are real; the Novu workflow, the web push and the in-app
> channel are not.**
>
> - **The catalogue is the gate** (`crates/plugins/notify/src/catalogue.rs`, spec 019 FR-001): it
>   enables only entries whose **source event exists in this codebase**, because an entry whose
>   event nothing emits is a workflow that is enabled and silent, which is indistinguishable from a
>   broken one. Enablement runs through a table rather than a `match` arm so that one intent per
>   source fact, the audience, and the dedupe tuple are fields that cannot be omitted.
>   `time.slot_won` serves two ids: N7 (the buyer's win) and N4 (the seller's sale), distinguished
>   by `audience_role`. [notifications.md](../architecture/notifications.md) carries the full
>   N1–N25 map.
> - **`mentions_money` is a declared property of each template**, so adding a money sentence without
>   flipping it fails the catalogue's own test rather than shipping undeclared money copy.
> - **Delivery is Resend, through a transactional outbox** (`crates/plugins/mail-resend`).
>   **`crates/plugins/notifications-novu` is a stub** — there is no Novu workflow, no web push and
>   no in-app channel. `/rt/sse` is **credential-free and carries public facts only**, so a private
>   notification could never travel on it; the private path is polling `/v1/my/overview`.
> - **The magic link is written straight to `mail_outbox`** in the same transaction that mints it
>   (`crates/auth/src/lib.rs`), because it is an auth artefact, not a market event.
> - **"Agents' operators receive every email their agents trigger" cannot be true yet**: no
>   `Principal::Agent` is ever minted, so no email has an operator to copy.

## Sources

- `crates/api/src/{lib,my,market,profiles,mcp}.rs`, `crates/api/tests/{my_sales,my_overview,require_auth}.rs`,
  `crates/auth/src/{lib,keys}.rs`, `crates/core/src/handle.rs`,
  `crates/plugins/auction/src/{engine,service,store,settlement}.rs`,
  `crates/plugins/auction/migrations/20260830160000_auction_schema.sql`,
  `crates/plugins/notify/src/{catalogue,templates}.rs`, `crates/checkout/src/{disclosures,payouts,transfers}.rs`,
  `crates/integration-tests/tests/checkout_flow.rs`,
  `apps/web/src/routes/{claim,dashboard/index,dashboard/settings}.tsx`.
