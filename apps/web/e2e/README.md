# End-to-end suite — real Chromium, real stack, real money path

## Two postures, two configs

There are two stacks, and they are not two settings of one suite.

| | `playwright.config.ts` | `playwright.checkout.config.ts` |
|---|---|---|
| rail | `fake` + `EVER_NOW_DEMO_MODE=1` | **real Stripe, TEST mode** |
| direct money lanes | open | **shut** (`402`) — the launch posture |
| ports / database | 8890 / 8891, `ever_now_e2e` | 8892 / 8893, `ever_now_e2e_checkout` |
| tests | everything except `e2e/checkout/` | `e2e/checkout/` |
| report | `test-results/report.json` | `test-results/checkout-report.json` |
| needs credentials | no | `STRIPE_SECRET_TEST_KEY`, `STRIPE_PUBLISHABLE_TEST_KEY` |

Playwright's `globalSetup` is a config-level option, so two postures with different stacks cannot
share one config. They share `bootStack()` in `global-setup.ts` instead — the build check, the
staleness refusal, the port checks and the worker-liveness gate exist once.

**The existing specs cannot run in the checkout posture**, and that is by design rather than an
oversight: nearly all of them seed themselves by POSTing `/v1/sellers/{s}/bids` or
`/v1/tags/{t}/claims`, and under a real rail both answer `402` (a purchase must be paid for).
`EVER_NOW_E2E_SCOPE=all` points the checkout config at the whole of `e2e/` so that claim can be a
measured number rather than a sentence; it is a measurement, not a gate.

## How to run

```sh
cd apps/web
pnpm run e2e            # = pnpm exec playwright test   (the fake/demo posture)
```

The checkout posture needs Stripe test-mode keys in the environment; they are never written into
this repository. Keep them in a local, git-ignored file (`.env.*` is ignored), for example
`.env.stripe-test` with `STRIPE_SECRET_KEY` and `STRIPE_PUBLISHABLE_KEY`:

```sh
set -a; . ./.env.stripe-test; set +a
pnpm --filter @ever-now/web exec playwright test --config playwright.checkout.config.ts
```

Without them it skips **loudly and by name** — every spec, and what each one would have proved —
rather than quietly reporting a small green run. `tools/check-e2e-run.mjs` refuses a report
containing any skip, so point it at the checkout report only on a run that had the keys:

```sh
node tools/check-e2e-run.mjs \
  --report apps/web/test-results/checkout-report.json \
  --manifest apps/web/test-results/checkout-manifest.json
```

Prerequisites: the dev Postgres (`docker compose` container `ever-now-dev-pg`,
`postgres://ever_now:ever_now@localhost:55440/ever_now` — override with `E2E_DATABASE_URL`), plus one-time
`pnpm install` and `npx playwright install chromium`.

`e2e/global-setup.ts` boots a private stack on its own ports — `ever-now-api` on **8890**, a
`ever-now-worker`, and the production SSR server (`serve.mjs`) on **8891** — and tears all three down
afterwards. It builds the web app only if `dist/` is missing and the Rust binaries only if
`target/debug/ever-now-{api,worker}` are missing; delete either to force a rebuild. **The binaries
must match the code you mean to test** — after changing `crates/`, run
`cargo build -p ever-now-api -p ever-now-worker` yourself (the suite cannot tell a stale binary from a
fresh one, and a stale one fails tests in ways that look like product bugs). If setup refuses to
start because a port is taken, a previous run leaked — kill the stray
`ever-now-api` / `ever-now-worker` / `serve.mjs` processes.

Every test seeds its own seller (`PUT /v1/sellers/{h}/listing`) under a timestamped unique
handle, so the suite is rerunnable forever against a dirty database and tests run in parallel.
Nothing sleeps; everything polls with timeouts. A full run is ~6 s after boot.

## What is covered

| Spec | Holds |
|---|---|
| `buy-now.spec.ts` | US1/D36: the exact slot datetime renders **before** the purchase control (document order asserted); buy-now wins instantly; the confirmation carries the same concrete datetimes and the fee-inclusive charge; the market flips to `auction` with the floor ratcheted (D9). |
| `live-patch.spec.ts` | US2/D64: two browser contexts on one seller; a bid in A patches B's leader and server-computed minimum-next-bid **in place** over SSE — node identity pinned via an ElementHandle, no-reload pinned via a window marker; B bids exactly the minimum it was shown; A updates live. |
| `idempotent-retry.spec.ts` | FR-4: the first POST **reaches the server** but the client never hears the answer (`route.fetch()` then `route.abort()`); the page's retry re-sends the **same** idempotency key (both request bodies captured); afterwards exactly one `money.hold` ledger entry, one bid row, one claim. |
| `rejection.spec.ts` | Rejection honesty: below-floor on an idle seller is a clean `rejected` with zero side effects (ledger/slot/claim absences each checked); and through the real page, a stale buy-now click after a rival's ratchet renders the server's reason with no money moved — with the rival's ledger trail as the known-good control for the absence query. |
| `d36-datetime.spec.ts` | D36 with controls: on a sellable page the button and the datetime both exist (proving the selectors find them) and are siblings with the commitment first; a paused seller (D43) renders a working page with **neither** — the absence case on a real page. |
| `worker-close.spec.ts` | US3: rewinds the round's `scheduled_close` and the close job's `run_at` by SQL, then everything downstream is real — worker claim, settle, ledger, outbox, SSE; the page shows the refresh **notice** (never an auto-reload); clicking it reveals the next round at the ratcheted floor; round statuses and the winner's slot asserted in the database. |
| `home-and-daily.spec.ts` | D48/D74 2.16: the front page IS today's board, server-rendered and market-segmented; all four `/daily/{date}` outcomes — invalid, empty, **frozen** (a rewound claim's day renders its row, money, closure note and own canonical, with no live wiring and the front page as the control), and today's URL deferring to `/` rather than redirecting. |
| `money-path.spec.ts` | Row 26: one purchase asserted at four surfaces — the charge quoted before the click, the confirmation after it, the seller's wallet, and the ledger's four postings summing to zero — plus $60.03, the smallest bid where round-up and round-to-nearest disagree on both sides at once, and the auction lane settling to the same arithmetic as the buy-now lane. The whole book is then re-hashed by `ever-now-admin verify-ledger`. |
| `won-slot.spec.ts` | Row 22: a won slot walked Booked → Happening now → the buyer's open window → Stands, read from BOTH sides, with the refusal gate appearing and disappearing against a row proved to have rendered. Settlement hands the seller their buyer's address (polled through the panel, never a clock) and opens the relay — asserted as a switch with exactly one side on — and that address is proved absent from the buyer's panel and from the public page. |
| `floor-reset.spec.ts` | Row 38: `PUT /v1/sellers/{seller}/floor`, which had no test and has no UI. A reset is pending, cannot re-price an open round, and at the close is clamped to `max(reset, winning bid)`; a reset ABOVE the sale price is the control that proves resets land at all; a lapse applies one in full, and the page then quotes floor + buyer fee. A reset under the $5 minimum sale (D55) or in another currency is 422 and stores nothing, with $5.00 accepted as the control. |
| `outbid-rebid.spec.ts` | Row 21: the money-state line is the rail's — the ledger's release is asserted before any copy is read, the rail call is driven to `succeeded`, and only then is the sentence pinned. 🛑 Mail and page are the same FUNCTION, not the same STRING: they are produced at different instants. Then the two-click rebid as a journey, with the leading row (no rebid) beside the outbid row (one) as the control. |
| `payout-tiers.spec.ts` | Row 48: D3's ladder as money. Tier 0 holds a credit for 72 hours and tier 1 for 24 — the promise changes even where the figure cannot — and a promotion to tier 2 frees the SAME credit with no new sale, while `earned` and `balance` are unmoved and the withdraw control stays dead. |
| `cancellation.spec.ts` | Row 40: both edges of D79's refusal window, each asserted twice — what the API answers and what the page offers. Too early is 409 with the row untouched, and the same slot accepts once aged; past the close is 409 with a live sale beside it as the control; and `refusal_closes_at` matches the computed instant to the millisecond on both sides of the eight-hour threshold. |
| `claim-flow.spec.ts` | Row 18: the namespace walls at the door a person walks through. A free name is a 404 sales page and a claimed one is a seller's page; `dashboard` and its look-alike `da5hboard` are refused; an existing `nora-hale-…` blocks `n0ra-ha1e-…` and the refusal names it. Every refusal is followed by a claim differing only in the name, which must succeed. |
| `pay-return.spec.ts` | Row 6: the page whose URL a stranger controls completely. A forged return — invented id, made-up token, `redirect_status=succeeded` — is watched across several poll ticks and may never say a payment happened, never write the note, and never navigate away; the status assertion is the control that the page IS acting on the link. Plus `noindex` on all three payment routes. |
| `counters.spec.ts` | Row 72: every request across seven page classes and a real seller page goes to this site's own origin, compared for EQUALITY rather than against a deny-list. Since the ruling that all three Ever Now sites carry one, the cookie bar is asserted to be a NOTICE and not a consent wall — present on a first visit, one acknowledging control and no fake Accept/Reject, not a modal, linking to `/cookies`, and staying dismissed across a navigation and a reload, with a fresh context as the known-good control for that absence. |
| `sub-floor-listing.spec.ts` | Row 45: D47's fallback as a buyer meets it. A seller with no listing keeps card, rank, tag and links (through `/out/{id}`), says so honestly, and offers no market, no submit, no charge line, no slot datetime, no `$` figure and no JSON-LD `offers` — with a listed seller in the same run carrying every one of them. |
| `no-warranty-copy.spec.ts` | Row 75: D35's two disclosures, asserted differently because they have different jobs. §B — the full warning — is above the money button in document order on BOTH lanes, naming the real block and the real seller, and byte-identical between them; §C — the one-liner under the rate — survives on a paused seller who has no purchase control at all, where §B correctly does not. A sellable page carrying both is the control that neither zero was vacuous. |
| `profile-hire.spec.ts` | Spec 038 FR-010: an operated agent, an automated agent, a team wearing the Operated badge and a person, each read with JavaScript off. "Hire" links to the buy block and opens nothing (the paused automated agent's is text with the panel's reason, the control); the Operated badge's sentence and the Automated one naming its provider, none on the person, and the same bytes in the `.md` twin; "Operated by" and "Profile on {host}" both through `/out/{id}`, each click moving its own count, with the person's website staying an ordinary pill. |

### `e2e/checkout/` — the Stripe posture

Every one of these drives **real Stripe test mode**: real PaymentIntents, real cards in Stripe's
own iframe, real cancels and captures, and webhook bodies signed the way Stripe signs them.

| Spec | Holds |
|---|---|
| `posture.spec.ts` | The preconditions the rest depend on, each with a control: a rail is installed and `terms` says so; a signed-out direct bid is `401` (D77's gate runs first) while an authenticated one is `402` and the same seller's market still reads `200`; the mode is `test` on the response **and** on the row, and the client secret is a real `pi_…_secret_…`. |
| `webhook-signature.spec.ts` | The control the whole folder rests on. A body signed with the wrong secret, one altered after signing, one timestamped outside the tolerance, and one with no signature at all are each `400` and move nothing — then the *same* body correctly signed is accepted and books. Plus: the platform secret does not open the payee endpoint. |
| `element-bid.spec.ts` | D83 §3 end to end. Element mode in the markup; the sheet refuses to prepare without an address; the server's figures and all five disclosures verbatim; a real card driving a real PI to `requires_capture` **while nothing is booked** (no account, no bid, checkout `pending`); the signed delivery minting the account and placing the bid; the leader patching live over SSE; one payment leg under the checkout's key; the worker **adopting** that PI rather than authorising a second; zero CSP violations *with a control that shows the collector fires*; and the emailed sign-in link reaching the account the bid booked to. |
| `claim-and-activation.spec.ts` | The capture lane, which emits a different Stripe event than the bid's: a rank claim through the Element reaches `succeeded`, mints the seller's account and lands on the public board; D93's fixed $5 activation mints an account with **no** handle and **no** board row, `/pay/return` never renders the account ULID (D86) though the API hands it to the token holder, and a second activation is `409`. |
| `release-and-capture.spec.ts` | What happens **at Stripe**, not in our books: an outbid buyer's PaymentIntent goes `requires_capture → canceled` while the winner's is asserted unchanged; the rewound close captures the winner's to `succeeded` with a charge while the loser's is asserted still `canceled`. The release is looked up by *payer*, because a release deliberately records no rail reference. |
| `hosted-fallback.spec.ts` | D83's fallback triggered at the network (`js.stripe.com` aborted): the status names the trigger, the pay control stays disabled, one checkout row moves to `surface=hosted` with a `cs_` reference, the element's PaymentIntent is **voided at Stripe**, and the hosted page answers `200`. Plus: a checkout whose element payment already went through is refused `409` and its PI is untouched. |
| `replay.spec.ts` | Three guards, removed one at a time. The same event id → `replay`, nothing twice; a *different* event about the same payment → past the delivery guard, stopped by the checkout's state; then both guards deleted by hand so the booking path runs again in full — and the auction engine's bid key (`p_auction.bid_claim`, the checkout's own idempotency key) answers with its recorded response and no effects, so it stays at one leg, counted rather than read off a balance (repo rule 2.2). That path never reaches `ledger_idempotency`; it is proved alone in `crates/ledger/tests/integrity.rs` and `crates/integration-tests/tests/rail_dispatch.rs`. A genuinely different purchase moves the same counter, so every "unchanged" is a claim about a number that can change. |

SQL (`pg` devDependency) is the escape hatch for exactly three things the product surface cannot
do: rewinding the auction clock, reclassifying a rank claim onto a past UTC day (claims are
stamped where they land — D74 2.16 — so no sequence of product calls produces a *closed* board to
render), and asserting facts the API deliberately hides (ledger entries, idempotency claims,
round/slot rows).

⚖️ **Pausing a listing is not on this list.** It has an API route: `PUT /v1/sellers/{seller}/pause`
is on the router (`crates/api/src/lib.rs:518` → `market::set_paused`), D43's control on the
dashboard drives it, and `d36-datetime.spec.ts` already exercises a paused seller's page as its
absence case. A spec that still reaches for SQL to pause a listing is using the escape hatch where
the product surface would do — which is the one thing this section exists to prevent.

## Deliberately not covered

- **The renderer's no-slot branch** (malformed upstream ⇒ no purchase control): unreachable
  through a real API, unit-held with its control in `market-view.test.ts` from fixtures.
- **Soft-close extensions and the hard cap** — timing-shaped engine behaviour, held by the
  auction crate's Rust tests; e2e asserts only that close/cap render.
- **Auction lapse** (`auction.lapsed`), pending-floor resets, non-USD currencies, the capture
  lane (week/month blocks) — engine/store territory, no browser behaviour of their own yet.
- **Multi-worker contention, `vite dev`, cross-browser** — the suite runs one worker process per
  service, the production server only, Chromium only.
- **Auth** — none exists yet; `bidder` is caller-supplied by design at this stage.
