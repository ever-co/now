# Feature Specification: Rail dispatch — the money path reaches a payment rail

**Status**: the execution seam between the ledger and a payment rail, built and verified against
the in-memory fake rail: durable attempts, exact terminal compensation, crash and ambiguity
controls, persistent PARKED visibility and launch fail-closed guards. It closes the concrete
"ledgered but never dispatched" defect. It is **not** the live payment feature:
`specs/010-durable-payment-rail/` is the normative live-provider and reconciliation feature, and
holds the product, accounting and provider gates this narrower seam does not satisfy.

**Numbering**: this spec and `specs/008-mvp-verification-gates/` share the number 008; they are
different features.

**Input**: The payment contract's own documented pipeline (`crates/contracts/payments/src/lib.rs`
§"Where this sits in the money path" and its `MoneyCommand` lifecycle table); rulings **D30** (many
rails, one contract), **D66** (the platform entity is a runtime value stored on every entry),
**D67**; `docs/architecture/ledger-and-money-path.md` ("Money-path invariants"); and two
independent adversarial reviews that found the same
live defect from different directions.

## 1. The defect this closes

The contract has always described the pipeline as:

```text
plugin proposes MoneyCommand → apply() ledgers it + enqueues a job → job handler → dyn PaymentRail
```

**Only the first arrow existed.**

- `apply_money` (`crates/plugin-host/src/apply.rs`) posted the ledger entry and returned. It
  enqueued a job only when a *plugin* proposed an `Effect::Job` itself.
- `crates/worker/src/lib.rs` handled exactly two job kinds: `auction.close` and `escrow.release`.
- Nothing in `crates/api`, `crates/worker` or `crates/cli` ever constructed an
  `Arc<dyn PaymentRail>`. `AppState` held a `MoneyScope` and no rail.

**Live consequence.** A buyer displaced from a slot in the **capture** lane got a refund that was
booked in the ledger, recorded on the slot, and notified — and their card was credited **nothing**.
`refunds:pending` accumulated one full charge per displacement, permanently, with every check
green. The ledger was correct about what *should* have happened and no money moved.

## 2. What this feature is — and is not

The seam, end to end, against the **fake** rail only: apply enqueues, the worker dispatches, the
rail answers, the outcome posts back as a `MoneyCommand`, and terminal refusal reverses the exact
optimistic entries append-only. Stripe, verified webhook object inspection, protected receipts,
reconciliation, finance breaks, SCA/return and live checkout are explicitly **not** part of this.

## 3. Mechanics

### 3.1 Classification lives where forgetting is a compile error

`MoneyCommand::rail_op() -> RailOp` in **`ever-now-core`**, directly beneath `idempotency_key()`.

`MoneyCommand` is `#[non_exhaustive]`. Inside its own crate that attribute is inert, so the match is
exhaustive with **no wildcard** and a variant added tomorrow fails the build on that line. In
`plugin-host` the compiler *requires* a wildcard — `apply_money` already carries a forced one — so a
classification living there would let a future money variant fall silently through to "no rail
call". That is the defect being closed, rebuilt. **Placement is the mechanism.**

`RailOp::NoneBecause(&'static str)` makes "this one moves no money at a rail" cost a sentence, so it
cannot be confused with "nobody wrote the arm". The mapping is the contract's own lifecycle table:

| `MoneyCommand` | `RailOp` |
|---|---|
| `Hold` | `Authorize` |
| `ReleaseHold` | `Release` |
| `Capture` | `Capture` |
| `Refund` | `Refund` |
| `Transfer` | `Transfer` |
| `Payout` | `Payout` |
| `Settle` | `NoneBecause("pure ledger allocation; money moved at Capture")` |
| `RefundSettled` / `RefundFailed` | `NoneBecause("posted FROM a RailEvent, not toward one")` |

`RailOp` names no payments type, so it stays in T0 and `plugin-host` needs no new dependency.

**Not gated on `Capability::JobsEnqueue`.** `ranks` declares `[DbOwnSchema, MoneyPropose,
PublicPage]` and proposes `Capture`; `check_permitted` refuses the *whole* effect set on one missing
capability. Gating the host's own dispatch on `JobsEnqueue` would mean ranks could never capture.

### 3.2 Dispatch is born in the transaction that books the entry

`apply_money` binds the `EntryRecord` it was discarding, and for a rail-bound command enqueues
`money.rail` **in the caller's transaction** — the same rule as the outbox, for the same reason: a
dispatch that could exist without the entry justifying it would move money for a bid that rolled
back.

- **Dedupe key `rail-dispatch:{entry.ulid}`.** `post()` returns the *original* ULID when it
  recognises a replayed reference, so a retried apply computes the same key and the insert is a
  no-op. This is why no `EntryRecord.replayed` flag is needed — the entry's identity already carries
  the answer.
- **A rail-bound entry with no reference is refused.** `post()` claims idempotency only for entries
  carrying a reference; without one the ULID would be fresh per replay and one refund would be
  dispatched once per retry. Every mapping sets a reference today and nothing required it to.

### 3.3 The handler: three phases, no transaction across the network call

`crates/worker/src/rail.rs`.

1. **Own committed transaction.** Resolve the prerequisite where the operation needs one (a refund
   needs its capture; a release and a capture-from-hold need the hold) by looking the *Ever Now*
   reference up in `ever_now_rail_call`. Then write the movement as `in_flight` and **commit**. The
   record of an attempt must outlive the process making it, or a worker that dies mid-call is
   indistinguishable from one that never started.
2. **The call, with nothing held.** A rail call inside a transaction holds locks for the duration of
   somebody else's outage.
3. **One transaction**: the rail's answer, the outcome command if any, and `complete_job`.

**The rail-facing idempotency key is the entry ULID**, namespaced by rail. Not the caller's
reference: the ledger rules that a reference is caller-chosen opaque data and that echoing one hands
one caller's secret to a third party and every log sink behind it.

**Outcome mapping.** `authorize`/`capture`/`transfer`/`payout`/`release` success posts **no** new
command — the ledger booked it at apply time and a second entry would double it; only the `RailRef`
is recorded. A refund resolves in two steps because the money genuinely lands later:
`Pending` → nothing; `Settled` → `RefundSettled`; `Failed{reason}` → `RefundFailed`. **A rejected
refund is a successful call**, never a `RailError`.

### 3.4 Asynchronous answers

`RailOutcomes { pending(); acknowledge(events) }` is a **separate** trait, not a `PaymentRail`
supertrait, so a real rail (whose answers arrive by webhook) is not forced into an in-process
delivery shape. Reading is non-destructive; facts are acknowledged only after the ledger outcome
commits, so a failed application is redelivered. The fake implements it; Stripe will not.

⚠️ **Honest caveat, written at the code.** The contract says a `RailEvent` is "a hint to go and look,
never a fact to post". `PaymentRail` has no read-back method, so this pass takes the event kind as
the fact. That is a **fake-only** shortcut. `PaymentRail::inspect(&RailRef)` is the honest next step
and is a contract change deliberately not smuggled in here. The *amount and payer* are taken from
the stored originating command, never from the event.

### 3.5 Schema

`ever_now_job` gains `dedupe_key` (partial unique) and `parked_at`. **`ever_now_job_claimable` is recreated**
— it is a partial index, and adding `parked_at` to the claim predicate without rebuilding it would
leave poison jobs in the hot index for ever.

`ever_now_rail_call`, keyed `{entry_kind}|{plugin}:{reference}`:

- **Qualified by plugin** because an unqualified money reference is a defect this repository has
  already paid for — two plugins minting `{key}:capture` made the ledger answer one purchase with
  another's entries.
- **The `kind` half is not optional**: `money.hold` references an idempotency key while
  `money.hold_released` references a hold id, and only the kind separates them.
- Carries `plugin` and the verbatim `command` so the row is **self-sufficient for the webhook path**
  — a webhook arrives with the rail's handle and nothing else.

### 3.6 Composition root

`build_rail()`: only **both** `EVER_NOW_RAIL=fake` and `EVER_NOW_DEMO_MODE=1` select the in-memory rail.
An omitted rail, fake outside demo mode, or any provider not compiled into this worker refuses to
boot. A build must never run a deployment that believes it is charging cards and is not.
`payments-stripe` is **not linked** into the worker. The API gets no rail: it enqueues in-request
and never calls out. D77 is also enforced at composition: `EVER_NOW_REQUIRE_AUTH` defaults closed and
any explicit value other than `1` refuses API boot.

**Stated at the boot log**: `FakeRail` state is per-process memory, so a deployment on the fake must
run exactly **one** worker, and a restart forgets every capture — after which a refund answers
`Permanent "unknown capture"` and parks.

### 3.7 API and worker share one `MoneyScope` (D66)

Both processes read `MoneyScope::from_env` (`EVER_NOW_RAIL` and `EVER_NOW_PLATFORM_ENTITY`), and
the API injects the exact value it already validated rather than re-reading the environment
through state construction. Both values are stored on every ledger entry and hashed into it, so an
API that took a hard-coded scope (`MoneyScope::launch_defaults()` names `rail: "stripe"`) while the
worker read the environment would write entries that **disagree** about the merchant of record and
about which rail moved the money, in one chain, with nothing able to say afterwards which was true. The worker separately
pins that scope to the rail implementation it compiled. `MoneyScope` retains a fake test default,
but runtime selection cannot use it implicitly (§3.6).

## 4. Failure modes, as built

| Condition | Action |
|---|---|
| `RailError::Permanent` / `Declined` | Never retry. Record terminal state/`last_error`, append exact inverse postings for the immutable optimistic entries, and **park** the job. If compensation fails, commit terminal provider truth plus the repair error separately so re-presentation cannot call the provider again. |
| `RailError::Retryable` | Release on an exponential backoff (15s doubling, capped 10 min) under an attempt cap, same key. Then park. |
| Prerequisite `RailRef` absent | Retryable — the prerequisite's job is ahead in the queue — but under the **same** cap, or it is an infinite silent loop. Missing succeeded handles and cross-rail prerequisites park before the provider and reverse only this movement's optimistic entries. `waiting` stays distinct from `in_flight`. |
| Worker dies mid-call | The `in_flight` row was committed *before* the call, so the movement is visible rather than inferred. Reclaimed after 5 min; the same key replays the rail's original answer. |
| Call outlives the reclaim window | Two workers may call concurrently before the cap. The rail dedupes on the shared key and ledger idempotency makes a second outcome a replay. At exact attempt eight, an ambiguous `in_flight` call parks before attempt nine and is never auto-compensated. |
| Retry answered with a *different* `RailRef` | Two objects exist at the rail. Refuse to post, park, alert. |
| Guest payer | Refused loudly at dispatch, never coerced. Affects `authorize`/`capture`/`transfer`/`payout` only — `Refund` and `Release` carry no payer in the contract, so the buyer owed money back is never blocked. |
| Malformed job payload | Parks. It cannot become well-formed by waiting. |

## 5. Two invariants this seam enforces

1. **`by_rail_ref` refuses an ambiguous handle.** Two rails that each mint `fake_ref_4` would
   otherwise make a webhook resolve the **wrong movement**: a settlement posted discharging a
   refund that is still outstanding, while the refund it belongs to stays pending. Both books
   wrong, nothing failed. An ambiguous handle is an error, never a choice.
2. **The partial claim index is rebuilt with `parked_at`** (§3.5), so it does not retain every
   parked job for ever.

## 6. Tests — 21 rail integrations plus focused unit/contract controls

The serialized real-PostgreSQL rail suite currently passes **21/21** on isolated `ever_now_rail_v3`.
Focused suites cover fake-rail idempotency/handle isolation, plugin-host authority/ledger behavior,
API scope/auth composition and worker provider selection. Strict Clippy and Rustfmt pass with
`CARGO_INCREMENTAL=0` on a branch-specific target. High-value known-bad controls include:

- The replay test placed the same bid twice and **passed with the dedupe removed** — the auction's
  own replay guard returns the original response and applies *no effects*, so the second call never
  reached the dispatcher. Rewritten to drive `apply` directly, **twice concurrently on separate
  connections behind a barrier**, which is the only shape that tests a unique index rather than a
  lucky ordering.
- The parked-job control used `claim_job`, which on a shared queue returned somebody *else's* job,
  so its `id != job_id` assertion held regardless. Rewritten onto `claim_job_by_id`.
- A fee-policy mutation after booking proves terminal compensation reverses stored Capture/Settle
  legs rather than recomputing historic fees.
- A simulated crash after attempt eight proves no attempt nine and no automatic reversal of an
  ambiguous provider outcome.
- A deliberately damaged compensation identity proves terminal decline remains durable, PARKED
  and non-retryable even when the append-only repair itself needs an operator.
- A failed asynchronous fact application remains pending and is acknowledged only after the
  eventual ledger commit.

## 7. Decision reconciliation and remaining boundaries

These questions are settled and built, not open items:

- **D77 authentication:** every launch money/account action requires login. The retained
  `EVER_NOW_REQUIRE_AUTH` flag defaults closed and cannot be explicitly disabled.
- **Fake posture:** the in-memory provider is selected only by the two-part explicit demo posture;
  it is never the unnamed/default provider.
- **Terminal negative accounting:** declined/permanent movements reverse the exact immutable
  optimistic entries. Compensation failure parks visibly without erasing provider truth.
- **D95 PARKED semantics:** terminal or superseded work remains data-bearing and observably PARKED,
  never relabelled completed. Persistent counts are emitted at worker boot/change/interval.
- **Outbid copy:** the outbid notification never says "money was released";
  pending and settled remain distinct states.
- **D89 fixed-period MVP:** this seam introduces no per-minute settlement, unused-remainder credit
  or `pricing_mode` branch.

The following remain outside this narrow fake/demo seam and are owned by normative Feature 010:

1. selected live provider/entity/corridor approval, provider-hosted checkout/SCA/return and a
   compiled live adapter;
2. verified webhook receipt, signature/digest retention, exact-object provider inspection and pull
   reconciliation (events here are fake-only in-process hints);
3. the approved alternative refund/provider/staff/SLA path after a terminal failed card refund;
4. accounting/legal ownership for transfer versus payout, clawback, dispute/chargeback and
   unrecoverable loss;
5. operator UI/CLI and alert policy for PARKED work, including approved attempt/backoff values
   (the implemented 8 attempts and 15 s→10 min schedule remain provisional);
6. migrating `MoneyCommand` identity strings to typed `AccountId`/`RailRef` and adding durable
   source-allocation/break models; and
7. explicit re-refund operation/allocation semantics after `RefundFailed`.

Therefore this seam closes the missing-dispatch defect, but it must never be used
as evidence that live checkout, Stripe, webhook authority, reconciliation or the whole payment
feature is VERIFIED DONE.
