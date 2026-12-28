# The payment rail — `ever-now-payments-api` and its providers

> Rulings: **D30** (phased rail ladder, gateway behind a trait), **D66** (merchant of record is a
> variable), **D67** (`async-stripe` rc, pinned exact, only behind the trait). Design source:
> party neutrality in [ledger-and-money-path.md](ledger-and-money-path.md#money-path-invariants) is the reason the
> vocabulary is rail-neutral.

> **State.** Built: the webhook routes with signature verification, a delivery guard and a read-back
> at the rail (`crates/api/src/webhooks.rs` over `crates/plugins/payments-stripe/src/webhook.rs`);
> the worker's `money.rail` handler (`crates/worker/src/rail.rs`) with `worker::transfer` and
> `crates/checkout/src/voids.rs` beside it; the pull reconciler (`worker::sweep_pass`); the
> plugin's own schema for payers and payees; payee standing; and the `checkout against Stripe TEST`
> CI gate. Three providers implement the contract: `payments-stripe`, `payments-ever-pay` and
> `payments-fake`. Not built: D1's weekly parts on the capture lane, and `RailHold.expires_at` from
> Stripe's `capture_before` (see "Still not wired").

## The seam

```text
auction plugin ──proposes──> MoneyCommand           (vocabulary, crates/core/src/ports.rs)
plugin-host::apply ────────> ledger entry + job     (inside the caller's transaction)
worker job handler ──calls─> dyn PaymentRail        (crates/contracts/payments)
payments-stripe / payments-fake                     (crates/plugins/*, chosen at composition)
webhooks / reconciliation ─> RailEvent ─> MoneyCommand::{RefundSettled, RefundFailed}, …
```

The rail is **never called inside a database transaction** — `apply()` posts the ledger entry and
enqueues a job; the worker's handler owns the retry and posts the actual outcome back. The trait
is `Send + Sync` and object-safe: the composition root holds one `Arc<dyn PaymentRail>`, which is
what makes the provider a wiring decision (and, later on D30's ladder, a per-movement decision).

## The trait, and its mapping to the ledger vocabulary

Every method takes the request's `PlatformEntity`, an `IdempotencyKey`, and `Money` — never a
float, never a provider type. D30's neutrality test is the standing rule: *if the contract
mentions a provider's type, status value or fixed time window, it is wrong.*

| `MoneyCommand` | `PaymentRail` | Stripe implementation (`payments-stripe`) |
|---|---|---|
| `Hold` | `authorize` → `RailHold` | PaymentIntent, `capture_method=manual`, confirmed |
| `ReleaseHold` | `release` (idempotent) | PI cancel; already-cancelled is confirmed success |
| `Capture` | `capture` → `RailCapture` | PI capture, or automatic-capture PI outright |
| `Refund` | `refund` → `RailRefund` | Refund against the charge; may resolve later |
| `RefundSettled` / `RefundFailed` | — (posted from `RailEvent`) | webhook / reconciliation |
| `Settle` | — (pure ledger allocation; no rail call exists) | — |
| `Transfer` | `transfer` (source capture **required**) | Transfer with `source_transaction` |
| `Payout` | `payout` | Payout on the payee's connected account |

Three vocabulary rules carry the neutrality:

- **Opaque references.** A `RailRef` is `{rail, id}`; the core stores it, echoes it, compares it —
  never parses it. Both plugins refuse a reference minted by another rail, which turns a cross-rail
  replay into a named error instead of a silent second movement.
- **Rail-neutral identity.** Buyers/sellers are `AccountId`s inside `PayerRef`/`PayeeRef`; the
  rail maps them to its own objects (customer, connected account) in its own schema.
  `MoneyCommand` still carries `payer` and `payee` as plain strings; moving it onto these types
  makes the core's vocabulary rail-neutral throughout.
- **Scoped idempotency keys.** `IdempotencyKey::scoped(rail, key)` namespaces every key by rail,
  so a key from rail A replayed on rail B is a *different* key — not a double payment.

`RailError` is deliberately three-way — `Declined` (tell the payer), `Retryable` (same call, same
key, later), `Permanent` (stop; retrying reproduces it) — because those are the only three
reactions a job handler has. A refund the rail rejects is **not** an error: `RailRefund` carries
`RefundStatus::{Pending, Settled, Failed}`, matching the two-phase refund commands, so a rejected
refund never posts as though it succeeded.

## Per-entity configuration (D66)

More than one platform entity can be live at once; every request names its entity and the entity
selects the credentials block:

```json
{
  "default_entity": "<entity>",
  "entities": {
    "<entity>": {
      "secret_key_env": "EVER_NOW_STRIPE_SECRET_KEY_<ENTITY>",
      "statement_descriptor": "EVER NOW",
      "payers":  { "<account ulid>": { "customer": "cus_…", "payment_method": "pm_…" } },
      "payees":  { "<account ulid>": { "account": "acct_…" } }
    }
  }
}
```

- Config carries the **name** of the env var, never the secret; a pasted `sk_…` fails the boot
  and is never echoed. The statement descriptor defaults to **`EVER NOW`** — the brand, never the
  legal entity (D66 consequence 4) — and is sent as the card descriptor suffix on every charge.
- The `payers`/`payees` maps are deprecated by the plugin's own schema
  (`crates/plugins/payments-stripe/migrations/20260902130000_stripe_schema.sql`:
  `p_payments_stripe.customer` and `p_payments_stripe.payee`). A map is read only when the schema
  has no row for the account, and a boot warning names every account still in it.

## Webhook flow

`RailEvent` `{reference, kind, occurred_at, raw}` is the rail-neutral fact vocabulary:
`RefundSettled`, `RefundFailed`, `DisputeOpened/Closed`, `PayoutSettled/Failed`, `HoldExpired`,
`CaptureSettled`. A webhook is **a hint to go and look, never a fact to post** — the handler verifies the signature (`async-stripe-webhook`, same pin), re-reads the
object from the rail, and only then proposes the matching `MoneyCommand`; pull-based
reconciliation covers the webhooks that never arrive. The fake already emits `RailEvent`s
(`FakeRail::drain_events`), so the two-phase refund path is testable today.

**As built (D83 §3).** Four routes on the API — `POST /v1/webhooks/stripe`,
`/v1/webhooks/stripe/connect`, and the per-entity pair `/v1/webhooks/stripe/entity/{entity}` and
`…/{entity}/connect` (`crates/api/src/lib.rs`) — over
`crates/plugins/payments-stripe/src/webhook.rs`. Five properties are worth knowing before touching
it, each of them a decision rather than an accident:

- **The browser's return says nothing.** What mints an account and books a purchase is a verified
  notification from the rail, and even then only after the handler goes and **reads the payment at
  the rail**. A forged body cannot pass the signature; a replayed real body cannot pass the
  delivery guard; a body that names a payment whose status it lies about cannot pass the read-back.
- **Two endpoints, because there are two secrets.** Stripe signs platform events and
  connected-account events with different endpoint secrets, and a single route that tried each in
  turn would turn "wrong secret" into a silent success path — the exact bug shape a verifier exists
  to prevent. **The audience is part of the route**, and each route verifies with one secret only.
- **The body is capped at 256 KB.** The signature is over the raw bytes, so "verify first, then
  read" is not available here; the cap is what stops an unauthenticated route being made to buffer
  arbitrary memory.
- **Stripe must be pointed at the API origin, not the web one.** The web proxy whitelists request
  headers and would drop `Stripe-Signature`, so a mis-pointed endpoint fails loudly at verification
  rather than silently at parsing — the failure mode somebody notices.
- **A permanent engine refusal is an outcome, not an error.** `Invalid`, `NotFound` and
  `Forbidden` are classified as a refusal: the money is unwound and the rail gets `200`. Answering
  `500` would have the rail redeliver the same event for days against a refusal that can never
  become an acceptance. Storage failures, races and money-invariant violations are still errors.

**Pull reconciliation** covers the deliveries that never arrive: `worker::sweep_pass` runs on its
own 60-second clock inside the money loop, with a **per-row error boundary** and a `failed`
counter — `open_older_than` orders oldest first, so without the boundary one unreconcilable row
would be hit first on every pass and no later checkout would ever be reconciled.

## The fake, and what "tested seam" means

`payments-fake` is deterministic and I/O-free: amounts ending `999` decline, `998` fail the
refund, `997` fail retryably; replayed keys return the original outcome and move no new money;
capture/refund/transfer over-runs are refused. Both plugins provide the service **`payments`**
(`ever_now_payments_api::SERVICE_NAME`) and are proven against the same `dyn PaymentRail` contract.
The Stripe rail was verified against **real Stripe test mode**: authorize → capture → refund and
authorize → release → double-release (`crates/plugins/payments-stripe/tests/stripe_test_mode.rs`,
gated on `STRIPE_SECRET_TEST_KEY`, loud skip without it, live-mode keys refused).

That verification is a standing CI gate: the `checkout against Stripe TEST` job always runs,
names what it could not prove when the keys are absent, and `EVER_NOW_REQUIRE_STRIPE=1` makes that
absence fatal *inside the job* — because libtest swallows a passing test's stderr, a test that
returns early without a key is byte-identical to a real run. The job runs the Rust tests
(`authorize_capture_refund_and_release_against_stripe_test_mode` among them) and the checkout
Playwright specs under `check-e2e-run.mjs` — including `replay.spec.ts` ("one event delivered
twice books once"), `webhook-signature.spec.ts`, and `release-and-capture.spec.ts` ("outbid
releases the loser's card at Stripe; the close captures the winner's").

One property of the fake is easy to lose: **the fake's `release` cancels the intent it releases**,
and `inspect` then reads it back as cancelled, exactly as the real rail's `CancelPaymentIntent`
does. A fake that only marked `released` in its own bookkeeping and went on answering `Held` would
make a correct release and no release at all indistinguishable, on the one path where the money is
somebody else's, in the suite that runs everywhere. Re-check it first if the fake is ever extended.

## The worker's rail dispatcher

`crates/worker/src/rail.rs` is the `money.rail` job handler (`RAIL_JOB_KIND`,
`crates/plugin-host/src/apply.rs`). Without it a refund is booked in the ledger, recorded on the
slot and mailed about, **and the card is credited nothing**, while `refunds:pending` grows by one
full charge that nothing will ever clear.

**Three phases, and the boundaries are the design:**

1. **Its own committed transaction.** Resolve the prerequisite the operation needs (a refund needs
   its capture), write `ever_now_rail_call` as in-flight, and *commit* — the record of a movement about
   to be attempted must outlive the process attempting it, or a worker that dies mid-call leaves a
   state indistinguishable from one that never started.
2. **The network call with no transaction open.** A rail call inside a transaction holds locks for
   the duration of somebody else's outage.
3. **One transaction** for the rail's answer, the outcome command and the job's completion, under
   the same all-or-nothing rule as the rest of the worker.

Safety rests on **two independent idempotencies**, never one: the scoped `IdempotencyKey` at the
rail, and the job/claim rows here.

Two sibling handlers sit beside it, and each prevents a silent, permanent loss:

- **`worker::transfer`** for `payout.transfer`, which the auction engine schedules on every buy-now
  win, every auction close and every escrow release. A worker that parks job kinds it does not
  know would capture the buyer's card, credit `seller:{handle}` in the ledger, and never discharge
  the obligation.
- **`crates/checkout/src/voids.rs`** for `checkout.void`. It calls **`PaymentRail::release`**, not
  `CheckoutRail::void`: `void` refuses a HELD payment by contract, so the obvious implementation
  would have answered "released" while the money sat on the card. Its test asserts **the rail's**
  status, not our row's. The trap for any future job kind: `enqueue_job_once` dedupes on a
  unique key, so once a job has parked, a belt-and-braces re-queue is a permanent no-op, and
  adding a handler later does **not** drain the backlog without a human.

### Reconciling a parked sale capture (spec 033)

A capture parks when its outcome is lost — a retryable failure at the attempt cap, or a call
in flight at the cap whose answer never came back. Money may have moved, so nothing downstream
decides on it: the block's end, start, release and transfer jobs re-check it hourly. Nothing in
the product asks the provider again; a person does, then records the answer with

```
ever-now-admin parked-jobs                                   # find it: the job names the movement
ever-now-admin reconcile-capture '<movement key>' --succeeded '<provider reference>'
ever-now-admin reconcile-capture '<movement key>' --declined '<the provider's reason>'
```

The first run of either **writes nothing**: it prints the sale — slot, buyer, seller, charge,
gate, the reference already recorded, any refund stopped behind the capture, and (for a decline)
what a decline could not repair — and asks for the run to be repeated with
`--confirm <slot id>`. Check the printed sale is the one the provider answered about; a mistyped
movement key would otherwise reverse another buyer's capture. Then:

- `--succeeded` records the call `succeeded` with the provider's handle, completes the parked
  job, and makes the block's waiting start and end jobs due — the money landed late, so the end
  reopens the buyer's refusal window from that moment (escrow). The reference must be a
  capture's on that rail (`pi_…` or `ch_…` on Stripe) and must equal any handle already recorded;
  it is what later refunds and transfers name at the provider.
- `--declined` records the decline, reverses the capture's optimistic ledger entries from the
  parked job's own compensation set (the repair the dispatcher makes for a decline it hears
  itself), and makes the block's end job due, which voids and cancels the block. Where a decline
  cannot repair everything — the gate is already `released` (the seller's release-settle is
  booked), or a settle credited the seller outside the capture's compensation set (the capture
  lane's, booked at close) — it is refused unless `--force-partial`, which records the decline,
  repairs what it can and prints what is left as a WARNING; it then never says the block was
  voided when it was not. What is left is an incident for whoever owns the money path.

Both run in one transaction that locks the call, the slot and the parked job and moves the call out
of `parked` only where it still is: two people reconciling one capture at once cannot both write —
the second is refused. They refuse, writing nothing, for a movement that is not a parked sale
capture or whose job is not parked and unclaimed. **Never set `ever_now_rail_call.state` by hand:** a
hand-set `declined` leaves the optimistic entries standing and wakes nothing, and a hand-set
`succeeded` stamps no landing time.

#### Refunds stopped behind a parked capture

A refund names the capture it returns as its prerequisite, so a refund dispatched while that
capture was parked stopped too (a capture-lane outbid refund is the usual case). `reconcile-capture`
lists them, before and after a `--succeeded`:

- **waiting** — its job is still on the retry ladder: nothing to do; it resends at its next retry,
  now that the capture is recorded.
- **PARKED** — its job stopped at the attempt cap while the capture was unknown, and the dispatcher
  reversed the refund's optimistic ledger entries when it parked (unless its log says the outcome
  was ambiguous). It will not resend by itself, and reviving the job as it stands would move money
  the books no longer show. The refund is still owed: re-book it as a new movement; do not unpark the old
  job.

## Still not wired

- `RailHold.expires_at` from Stripe's per-card `capture_before`; `hold_until` refusal — the field is
  carried but no horizon is promised.
- **D1's weekly parts on the capture lane.** The schedule is *expressible* — `Transfer` names its
  `source_capture` precisely so *n* transfers can be posted against one capture — but nothing
  produces them, so a month capture producing parts that sum to net, with a refundable balance the
  buyer can see, is proven by nothing.
- **Express onboarding is proven only where the platform's Stripe account has signed up for
  Connect.** Without it `express_onboarding_against_stripe_test_mode` prints `SKIPPED`. Withdrawing
  on demand is not built; the dashboard's withdraw control is disabled and reads "Withdraw (not
  built yet)".

The composition root is `crates/checkout/src/compose.rs::Composed`: it hands out `deps` (what the
API mounts routes onto), `rail` (what the worker's dispatcher calls), `outcomes` (**every** source
of rail facts to drain — a `Vec`, because a real deployment has two: the durable inbox the API
writes verified notifications into, and the fake's in-process queue; draining both from one list
is what lets the demo and the deployment run the same resolver), `directory`, and `fake`. The
contract's event-source seam is `RailOutcomes::pending()` and `::acknowledge()` on `PaymentRail`,
plus `CheckoutRail::inspect` for the read-back; the reconciler drains the durable inbox rather than
polling a rail-side event list. Rail neutrality is tested:
`rail_dispatch.rs::the_rail_facing_key_is_namespaced_so_a_rail_switch_cannot_replay_a_movement` and
`::a_cross_rail_prerequisite_is_refused_instead_of_relabelled`.

