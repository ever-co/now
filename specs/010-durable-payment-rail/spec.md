# Feature Specification: Durable payment-rail execution and reconciliation

**Status**: Draft — reconciled against rulings D77–D100: OQ-PR-08, -10, -13, -14 and -15 are ruled (D95 §Q17; D25/D35; D92+D97 §2+D89; D92; D89); OQ-PR-01, -03, -05, -07, -09, -11 and -12 are partly ruled with the residual named in the table; OQ-PR-02, -04 and -06 remain unruled (OQ-PR-04 rides with counsel under D81). Live-money implementation still requires the named residuals plus approval. D92's letter collides with the D1/D15 intra-block week/month tranche schedule; the reading used in US5 scenario 5, the US5 Independent Test, FR-067 and SC-024 (one release per block at window close + tier guard) is flagged at FR-067 as a **D15 ↔ D92 collision**, not a ruling. **D110, Draft awaiting approval**: agent genesis is specified in the section "Agent genesis under D110" (requirements GEN-FR-01..25, approval gates OQ-GEN-01..07, tasks GEN-T01..12) and designed in `docs/architecture/agent-genesis.md`; T110/T112 point at the genesis tasks. D110's "Left open" items are gates, not defaults, and the D98 §2 ceiling is recorded as open (OQ-GEN-05).

**Input**: The decision log through D74 as mapped by authority range in `traceability.md` (including D1,
D2, D3, D4, D8.3, D13, D14, D21, D23–D26, D30, D32, D35, D36, D50, D53, D55, D66–D68, D70, D72 and D74);
Constitution VIII; the money-path defect audit; the payment contract/fake/Stripe plugins; the existing
ledger and worker paths; MVP verification Draft 008.

## Problem statement

Ever Now has a provider-neutral `PaymentRail` trait and two implementations, but no production-shaped
path calls that trait from durable application work. Today a money command can post a final-looking
ledger entry inside the domain transaction while the corresponding provider call is absent. The
worker handles auction close and escrow release only; webhook verification, provider re-read,
operation reconciliation and balance reconciliation are still stubs.

That gap makes several apparently green statements unsafe:

1. an internal `money.captured`, `money.transferred` or `money.paid_out` entry is not proof that a
   provider moved money;
2. a timeout after a provider accepts a request has no durable operation from which to resume;
3. a signed webhook cannot be applied safely and a missing webhook cannot be recovered;
4. current transfer/payout and refund mappings do not distinguish platform, connected-account and
   external-bank positions well enough to reconcile each movement once;
5. retryable, permanent, declined and ambiguous outcomes all fall into the generic job retry path,
   which can retry poison work forever.

This feature creates the durable money-operation spine between domain intent, external provider
truth, ledger facts and user-visible status. It does not choose unresolved payout policy, tax
markets or refund-exception policy, and it does not make the browser or a webhook authoritative.

## Authority and terminology

- The decision log controls product and money policy. Research recommendations remain
  recommendations until approved.
- **Operation** means one immutable requested provider action, bound to one rail, platform entity,
  provider idempotency identity and server-derived domain-effect type/subject/generation. Money
  movements also bind currency and amount; hosted instrument/payee setup is explicitly non-money.
- **Provider-confirmed** means a successful rail response or a provider re-read of the exact object;
  a query parameter, browser return, unverified webhook body or internal ledger row is not enough.
- **Ledger fact** means an entry posted from a provider-confirmed outcome or a purely internal
  allocation such as `Settle`; it never asserts an external movement merely because one was queued.
- **Break** means a provider/object/balance fact that cannot be reconciled automatically and needs
  an authorized human decision. A break is never hidden by retrying or force-success.

## Owner and accounting clarifications required

| ID | Decision required before the named boundary | Current recommendation, not a ruling | Ruling status |
|---|---|---|---|
| **OQ-PR-01** | Exact D3 tier thresholds, guard durations, payout-frequency choices/minimums and non-USD minimum-sale values; blocks payout scheduling/UI, not the generic executor. D55 already rules both the USD minimum sale and the separate rank-entry price at $5, D3 rules elective Instant Payout at seller-paid 1.5%, and D32 says ordinary gateway/payout/refund costs are absorbed by Ever Now rather than itemized. | Configure versioned remaining values; default new sellers to slot end + 72 h and free ordinary batching until a ruling replaces them. Do not treat the ruled USD/rank-entry floors or Instant Payout fee as open. | **Partially resolved by D91 and D92**: every tier's guard is measured from the D79 refusal-window close, never from slot end — tier 0 (Express KYC) window close + 48–72 h; tier 1 (Stripe Identity, Ever Now-funded after the first SETTLED sale) + 0–24 h; tier 2 (5 clean settled sales, no disputes, 30-day-old account) + 0; Instant Payouts are FREE to the seller at launch and Ever Now absorbs the 1.5% as configuration (amends D3); D50's short-block tier-2 exclusion is moot. D72 §2.3–2.5/D55: USD only, gateway self-serve seller regions. The "slot end + 72 h" default in the recommendation is superseded by window-close + guard. **Still open — not ruled**: ordinary payout batching frequency/minimums and non-USD minimum-sale values. **Pointer note**: D72 §2.5's own basis — "held to slot end + 48–72 h" — is itself amended by D92 to window close + 48–72 h. For the non-USD minimum sale the SHAPE is ruled (D72 §2.4 as amended: a per-currency lookup, none populated at launch) while the VALUES stay open, which is what "still open" above means. |
| **OQ-PR-02** | Exact staff authority, selected bank-push rail/provider and corridor, provider-hosted buyer-beneficiary/destination collection and verification, consent, two-person execution controls, retry/recovery and support SLA when a capture-lane card refund reaches terminal `failed`; blocks approval and live capture-lane launch. D1 already rules that the buyer remains owed and an idempotent alternative/bank-push refund is required. | Keep the alternative-refund-due liability open, create a finance break and require a separately authorized linked bank-push operation; never restore seller/Ever Now earnings merely because the card refund failed. The selected adapter path and protected real-provider journey must be added to T099/T100/T127 before T018 approval. | **Still open — not ruled**: D1 stands; D72 §2.2 makes chargebacks Ever Now P&L; no ruling selects the bank-push rail, corridor or two-person control. |
| **OQ-PR-03** | Launch market/entity/currency/tax allowlist plus recorded provider approval/capability for Stripe marketplace platform-balance holding, funds segregation/non-spendability, scheduled week/month tranches, late card refunds and the OQ-PR-02 alternative-refund corridor; blocks capture-lane live authorization. | Ever Technologies LTD + USD, per-entity `EVER NOW` statement descriptor and the six MVP presets are ruled. If Stripe does not approve a required MVP long-slot behavior, D1 requires a separately specified and verified licensed-holder rail; provider neutrality or fake-rail evidence alone cannot satisfy launch. D15/D19/D53 explicitly defer year and forbid 010 from scaffolding it. | **Partially resolved by D66, D72 §2.3–2.4 and D77**: Ever Technologies LTD, USD, Connect Express only. **Still open — not ruled**: recorded Stripe approval/capability evidence for the listed behaviors (an external provider fact). |
| **OQ-PR-04** | Whether signed raw provider notifications are retained, encrypted, and for how long; blocks production retention configuration. | Persist a payload digest and allowlisted facts by default; retain encrypted raw bytes only for an approved short incident/audit window. | **With counsel under D81** — **Still open — not ruled**. |
| **OQ-PR-05** | Accounting/legal-ownership classification of platform balance, connected seller balance and external-bank payout plus historical-report effects. | Do not presume the connected balance is an Ever Now asset. If transfer gives the seller legal ownership, discharge/reclassify the payable at transfer and track connected→bank payout as seller-owned memorandum/status; if not, prove the alternative. In either model, never discharge the entitlement twice. | **Partially resolved by D77 / D2**: the connected seller balance is not an Ever Now asset (no stored value). **Still open — not ruled**: the formal discharge/reclassification entry (accounting). |
| **OQ-PR-06** | Required real-provider acceptance cadence and protected environment. | Deterministic fake/contract tests on every PR; real Stripe test-mode journey nightly and before release, with a missing key reported as not run/failing required acceptance. | **Still open — not ruled**. |
| **OQ-PR-07** | Approval of R6 staff capabilities for reconciliation/break UI. | Build read-only sanitized reports first; require `finance_reconcile` for retry/reconcile actions and separate two-person authority for manual compensation. | **Partially resolved by D82, D26 §3, D97 §1 and D99 §1**: staff authority is capability scopes, never a staff boolean; ledger read, refund issue and evidence review are distinct scopes implied by none; every use is audited on `now-admin.ever.co`; a scope-holding account requires a TOTP second factor plus a shorter session TTL with recovery codes kept off-system. **Still open — not ruled**: exact scope identifiers and any two-person authority (delegated to Feature 011 OWN-01). |
| **OQ-PR-08** | Confirm that all pre-feature provider-looking ledger history is simulated/pre-launch and may be classified unresolved rather than reconstructed as external truth. | Additive migration; never fabricate provider references or rewrite history from inference. Any real movement requires provider export reconciliation first. | **Resolved by D95 §Q17**: keep every row; refused/parked jobs stay terminal and observable; provider truth is never reconstructed from inference. |
| **OQ-PR-09** | Whether a pending hosted/SCA action reserves rank/auction position and how to compensate provider success after the quote/race is no longer admissible. | Do not reserve rank/leadership; revalidate on verified return and create an immediate linked refund if provider money moved but domain finalization lost. Domain specs own the final ruling. | **Partially resolved by D83**: the provider webhook is the sole payment authority and `/pay/return` is required but never mints success. **Still open — not ruled**: whether a pending SCA action reserves rank/auction position (domain spec). D83 §2 additionally requires that BOTH surfaces — the primary in-page Payment Element and the hosted-Checkout fallback — converge on the same PaymentIntent and the same idempotency handling, with the fallback's trigger conditions defined and exercised in tests, not merely reachable; see the D83 notes beside US2, scenario 8 and FR-077. |
| **OQ-PR-10** | **Resolved by D25/D35**: upheld seller refusal/no-show/non-delivery returns the complete buyer charge, including Ever Now's fee. | This is product law, not an open question. OQ-PR-13 owns the remaining accounting/clawback implementation decision. | Resolved (D25/D35). |
| **OQ-PR-11** | Real-money launch boundary for guest-owned history and unavailable staff authority. | Require authenticated principals before provider state and fail real-provider enablement if guest open money/cases or missing required staff capabilities exist. | **Partially resolved by the payment-creates-the-account ruling (it has no D-number) and D82**: every future charge ends with an account and staff authority is capability scopes. **Still open — not ruled**: disposition of legacy guest-owned money state (same residual as Feature 007 GATE-003). |
| **OQ-PR-12** | Exact agent-cap accounting: amount (bid vs buyer total), authorization reservation, capture/day attribution, release/refund treatment, day boundary and approval expiry; blocks operator-funded agent buying. | Reserve the full buyer total before provider work; keep authorization reservations atomic across an operator's keys; use an explicit UTC period; do not let refunds replenish abuse/velocity caps without a separate approved rule. | **Partially resolved by D93 (c), D96 §2 and D98 §2**: per-Bid and per-day caps are mandatory with NO defaults (the form may suggest, never pre-fill); no agent credential is issued until they are set; the ceiling an Operator may choose scales with what its payment method has cleared; the human-approval threshold stays optional. **Still open — not ruled**: amount basis (bid vs buyer total), reservation timing, period calendar/day boundary, refund replenishment and approval expiry (Feature 011 OWN-02/OWN-03). **D110 answers where the caps are typed, and nothing else in this row**: at the genesis checkout when the paying browser fills both, otherwise in the signed-in console, never from the agent; see "Agent genesis under D110". The ceiling's values, including for a method with no cleared history, stay open (OQ-GEN-05). |
| **OQ-PR-13** | Exact post-settlement refund/clawback allocation and legal authority across seller earned/available, transferred, paid-out, future-earnings recovery and unrecoverable loss; blocks live no-show/dispute refunds. | Refund the buyer in full independently; reverse unpaid allocation/transfer where verified; use a signed-ToS seller receivable/future offset only if approved; record unrecoverable value as Ever Now loss. | **Resolved by D92, D97 §2, D89 and D72 §2.2**: no release happens before the refusal window closes at any tier, so there is no clawback path, reserve or receivable to build; appeals never move money; exactly two refund shapes exist and both are total (losing bid; refused slot); chargebacks are Ever Now P&L. |
| **OQ-PR-14** | D3 Tier 2 may transfer at win while D74 lets a buyer cancel free until slot start. Decide whether eligible transfer waits until cancellation closes or which verified reversal/receivable/Ever Now-loss authority funds that full refund; blocks Tier 2 pre-start transfer. | Prefer delaying transfer eligibility until the free-cancellation window closes. If approved policy preserves transfer-at-win, prove cancel↔transfer/payout races and the approved recovery/loss path without making buyer reimbursement depend on seller recovery. | **Resolved by D92**: "transfer at win" is withdrawn from the product (it cannot coexist with D76); tier 2's reward is a guard-free release once the refusal window closes. The recommendation to delay eligibility is subsumed — nothing pays before the buyer's right to refuse ends, so no cancel↔transfer race exists. **Residual flagged**: D92 names tier guards and "transfer at win", not the D1/D15 intra-block tranche schedule (week → payout at week end; month → weekly tranches) that US5 scenario 5, FR-067 and SC-024 restate. Read with D79 (the window is anchored at the block's `end_at`) and D89 (the block is the unit), D92's letter — *no release may happen before the refusal window closes at any tier* — forbids any tranche before window close; the FR-067 amendment records this as an open D15 ↔ D92 collision rather than a ruling. |
| **OQ-PR-15** | D53's prose says per-minute metered settlement enters MVP, while its binding consequence marks metered settlement `[SOON]`. Decide the phase and exact capture/settle/unused-remainder/refund semantics before any per-minute money claim. | Verify 15m/30m as fixed whole-period prepaid blocks for MVP until resolved. Usage timers may run, but they do not alter the captured amount or imply an unused-time credit; label per-minute monetary settlement not implemented. | **Resolved by D89**: there is NO metered settlement at MVP — the block is the unit of sale, there is no `pricing_mode`, 100% no refund for unused time; D53 §2 is withdrawn and metered settlement returns to [NORTH-STAR]; the 5% fee is computed once on the captured winning bid. "Whole-period prepaid" is now law, not an interim posture. |

The Draft may refine contracts and deterministic fake-rail proof before these answers. No live
provider enablement, payout scheduler or finance mutation UI may be called complete while its
blocking clarification is open.

## Plugin and action surfaces

- `crates/contracts/payments` remains the rail-neutral contract; no provider type or status crosses it.
- `crates/plugins/payments-stripe` and `crates/plugins/payments-fake` remain mutually exclusive T4
  providers of the `payments` service. Stripe owns its opaque bindings, notification route,
  provider event/object cursor and provider-specific migrations through declared plugin capabilities.
- Core action/operation, ledger, audit/outbox and generic break records belong to the un-overridable
  action/money primitives in `crates/{core,db,ledger,plugin-host}`. They depend on the T1 contract,
  never on a provider plugin. Provider observations enter only through that contract.
- Rank, auction, wallet and seller-activation plugins propose closed domain continuations through
  the one action layer; no plugin imports a provider or another plugin.
- Human web, public REST, embedded assistant and MCP are adapters over those same closed actions.
  Stripe notifications are intentionally provider-only; finance tools are intentionally staff-
  capability-only; cap, mandate, key, instrument and payout-destination changes are intentionally
  operator-web-console-only. These are reviewed exceptions, not missing parity.

## User Scenarios & Testing

### User Story 1 - A money-backed action survives every crash boundary (Priority: P1)

An authenticated buyer or seller starts an action that needs a hold, capture, release, refund,
transfer or payout. Ever Now durably records one immutable operation before any network call. The API
may attempt it immediately after commit; the worker can finish it if the API dies.

**Acceptance Scenarios**:

1. **Given** a new valid request, **when** the operation transaction commits, **then** one operation,
   one dispatchable job and its domain continuation exist, while no external-success ledger fact or
   final domain state exists yet.
2. **Given** a crash before the provider call, after provider success/before local commit, or after
   local commit/before the response, **then** retry/reconciliation converges to the same operation,
   provider object, ledger facts, domain result, outbox facts and response.
3. **Given** 32 concurrent identical requests, **then** exactly one provider idempotency key and one
   domain outcome exist. All callers receive the same operation/result.
4. **Given** the same caller key with one changed rail-relevant or domain-relevant input, **then**
   the request is rejected as a conflict before any provider call, ledger entry, domain change, job
   or event.
5. **Given** a retryable provider error, **then** the exact operation and provider key retry with
   bounded backoff. A declined or permanent error becomes terminal and is not retried forever.
6. **Given** 32 different caller keys concurrently request the same single-shot domain effect and
   generation, **then** the server-derived effect guard creates/calls/applies exactly one operation;
   equivalent requests discover it, incompatible requests conflict, and a legitimate later domain
   generation remains possible.
7. **Given** a confirmed hold, **then** the rail returns and Ever Now persists its authoritative
   `capture_before`. Capture/auction close re-inspects and uses database time; after that boundary no
   capture call is made and provider release/cancel truth wins.
8. **Given** the authoritative `capture_before` is earlier than scheduled close plus the configured
   safety guard, **then** Ever Now refuses admission or releases the hold before accepting the bid; it
   never accepts an authorization that cannot survive until the ruled close.
9. **Given** a seller configures lead time greater than the purchasable slot duration under D36,
   **then** profile save/listing admission refuses it. A valid lead may advance to the seller's first
   available working moment, but the frozen concrete slot start/end still appears before purchase;
   neither rule is used as a substitute for the independent close-plus-guard authorization check.

**Independent Test**: Run the real-PostgreSQL 32-way same-key and distinct-key races plus every
crash injection and hold-boundary mutation with only the operation worker and fake rail enabled;
one operation/effect must converge and every late/unsafe authorization must make zero capture calls.

### User Story 2 - Customer action and browser return never forge payment success (Priority: P1)

A provider may require hosted checkout, 3DS/SCA, card setup or seller onboarding. The browser can
leave Ever Now and return to a private operation-status page, but the return URL only resumes a provider
re-read; it cannot mark anything paid.

**Checkout surface (D83)**: Stripe's in-page **Payment Element is the primary
surface**; hosted Stripe Checkout is retained as the **fallback** for cases the
Element cannot serve (D83 §2: the fallback's triggers must be defined — at minimum an Element load
failure, a payment method the Element cannot present, and an explicit recovery link — and **both surfaces
converge on the same PaymentIntent and the same idempotency handling, with the fallback exercised in
tests, not merely reachable**). The return rule in this story applies to both surfaces: `/pay/return` is
required regardless (D83 §4 — several payment methods redirect even inside an Element integration), and
the **provider webhook, never the browser's return, is the authority that a charge succeeded** (D83 §3 —
a buyer who closes the tab after paying still gets the account/result). Agent buyers can complete
neither surface (D83 §5); their path is the off-session mandate of D93/FR-069.

**Acceptance Scenarios**:

1. **Given** an `action_required` provider result, **then** only the owning principal receives the
   short-lived provider-hosted action; public/cache/log/event surfaces receive no URL secret.
2. **Given** a forged `success=1`, replayed return, abandoned tab or off-site return target,
   **then** the operation remains non-successful until the server re-reads provider truth.
3. **Given** provider success while the browser never returns, **then** webhook/reconciliation still
   completes the operation and the owner later sees the exact result.
4. **Given** an expired action, wrong principal or operation bound to another entity/rail,
   **then** the request fails with no cross-account or cross-provider disclosure.

**Independent Test**: With only the action/status routes and deterministic provider running, forge
return parameters, replay/expire the owner action and switch principals/entities; only provider
re-read may advance state and every private success/error response must be `no-store`.

### User Story 3 - Webhooks and polling converge on the same verified fact (Priority: P1)

The provider sends duplicate, delayed and out-of-order notifications, and may omit one. Ever Now
verifies raw bytes with the per-entity secret, durably records the receipt and then re-reads the
provider object. A scheduled pull reconciler covers missing delivery.

**Acceptance Scenarios**:

1. **Given** a valid signed notification, **then** Ever Now durably stores its provider event identity,
   payload digest and allowed metadata before acknowledging it, and schedules one object re-read.
2. **Given** an invalid signature, stale signature, wrong entity, oversized body or malformed
   object identity, **then** no receipt/job/domain/ledger effect is accepted.
3. **Given** duplicate or out-of-order valid events, **then** provider re-read applies the current
   state once; event order cannot move an operation backwards.
4. **Given** no webhook, **then** operation and event-cursor reconciliation finds the provider state
   and calls the same result-application command used by the webhook path.
5. **Given** a known-dirty provider/ledger balance difference, **then** the balance run fails and
   opens a break; a blended total cannot hide equal-and-opposite per-position differences.

**Independent Test**: Replay duplicate, reordered, missing and pre-binding notifications against the
canonical `{platform_entity}` route, delete optional raw bytes, and run pull reconciliation; one
receipt/inspection/result must converge while invalid or conflicting digests create zero money.

### User Story 4 - Refunds, seller transfers and payouts remain truthful (Priority: P1)

A buyer or seller can distinguish requested, provider-pending, settled and failed money. Finance
can reconcile the platform balance, seller connected position and external-bank movement without
double-counting or declaring funds gone early.

**Acceptance Scenarios**:

1. **Given** a refund request the provider accepts as pending, **then** the buyer obligation is
   visibly `refund_pending`, one capture-budget allocation becomes reserved/provisional and the UI
   does not say refunded. Provider available, pending/outbound and reserved positions follow only
   the authoritative balance transaction; status alone never asserts that the rail asset stayed put
   or moved.
2. **Given** refund settlement, **then** the pending obligation and budget allocation settle once.
   A provider-held asset falls only for a new verified balance fact not already posted at initiation.
   **Given** terminal card-refund failure, its allocation is atomically released/replaced by the
   alternative-refund reservation; only provider asset actually returned by the provider is restored,
   and the buyer liability, seller/fee reversals and one break remain until bank push settles.
3. **Given** a transfer from the platform position to a seller connected position, **then** the
   platform asset falls and the OQ-PR-05-approved ownership/discharge entry is applied exactly once;
   no implementation may silently assume the connected position is an Ever Now asset.
4. **Given** a payout request, settlement or failure, **then** the provider movement and reservation
   status are recorded distinctly. Under seller-owned connected balance they are memorandum/status
   only; under an approved Ever Now-controlled model they use its approved reserve/discharge entries.
   Neither path can restore or discharge the same seller entitlement twice.
5. **Given** a provider that collapses transfer and payout into one movement, **then** it may return
   both verified facts, but the same two conceptual transitions and ledger invariants still hold.
6. **Given** pending/failed refunds, provisional/won/withdrawn/reversed disputes and chargebacks race
   for one capture, **then** reserved/provisional/settled/released/reversed allocations under one lock
   prevent duplicate buyer reimbursement while releasing capacity only on verified failure/reversal.
   Provider principal and fee observations remain separate. If the provider debits principal twice,
   both facts remain, one explicit receivable/loss break opens, and no duplicate credit is fabricated.
7. **Given** ordinary gateway, payout or refund cost, **then** Ever Now absorbs it without a buyer/seller
   line item. **Given** an elected Instant Payout, **then** it is free to the seller at launch and Ever
   Now absorbs the 1.5% provider cost as versioned configuration, not a constant (D91 c); the payout is
   separately disclosed/posting-safe and never confused with an ordinary payout cost.
8. **Given** five-cent increments and the ruled 5% buyer/10% seller commissions, **then** bid and
   reclaim totals use ceiling rounding on both buyer and seller sides; floor/bankers mutations fail.
9. **Given** a D74 free cancellation before slot start, **then** the buyer is reimbursed in full. No
   tier transfers before the refusal window closes (D92), so the race to prove is pre-start free
   cancellation versus window-close release, and buyer reimbursement never depends on seller recovery.
10. **Given** an authenticated human seller needs provider onboarding and a first payout, **then**
    the browser receives only the provider-hosted onboarding action, provider re-read establishes
    safe payee standing, eligible source allocations fund one payout request, and browser status
    follows provider/reconciliation truth through pending/settled/failed without bank data in Ever Now.

**Independent Test**: Run worked $105 paths, pending balance-position changes, card-failure→bank-push,
refund↔dispute orderings and double-debit observations using exact source allocations; provider,
buyer, seller, fee, receivable and loss positions must balance for every ordering.

### User Story 5 - Rail and merchant-entity changes never rewrite history (Priority: P1)

An operation chooses a rail and platform entity once. Retries, refunds, disputes, transfers and
receipts use the historical binding even after configuration changes or a future entity migration.

**Acceptance Scenarios**:

1. **Given** a retry after routing/config changes, **then** it uses the operation's original rail,
   entity, currency and provider key; it never silently selects another rail.
2. **Given** a historical charge under Ever Technologies LTD after Ever Co. LTD becomes default,
   **then** refunds, disputes, reconciliation and receipts still use the original entity account.
3. **Given** a reference from rail A in a rail B request, **then** the operation is refused before
   the call and no compensating charge is attempted.
4. **Given** provider credentials cannot be resolved, **then** boot/operation fails safely without
   printing the value or falling back to another entity.
5. **Given** an entity/provider is retired while historical operations, refunds, disputes, payouts,
   receipts or reconciliation cursors remain nonterminal, **then** it becomes `disabled_for_new` and
   drain-only: new routing stops but historical credentials, notification/inspection and recovery
   surfaces remain. Full withdrawal is allowed only after a proved clean install/no retained
   obligation, or is refused with an explicit break/approved loss disposition.

**Independent Test**: Change the default entity and disable its provider while an old refund and
dispute are open; new actions must refuse/reroute per policy while both old cases still receive,
inspect, reconcile and settle through their immutable historical binding.

### User Story 6 - Finance can operate breaks without inventing money facts (Priority: P2)

An authorized finance operator sees stale operations, failed refunds/payouts, provider-versus-ledger
differences and retry exhaustion with sanitized evidence and an audit trail.

**Acceptance Scenarios**:

1. **Given** an ordinary user, support-only user or wrong capability, **then** finance reports and
   mutations are unavailable without revealing whether a provider object exists.
2. **Given** a retryable break, **then** an authorized retry reuses the original operation/key and
   records actor/rationale. There is no `mark_success` or arbitrary ledger-post endpoint.
3. **Given** a compensating refund/reversal is approved, **then** it is a new linked operation with
   its own idempotency/fingerprint and audit record, never an edit of the original fact.
4. **Given** a reconciliation rerun, **then** the raw inputs, counts, differences and resolution
   link are reproducible for the exact rail/entity/cursor interval.

**Independent Test**: Run finance reads and authorized retry/compensation against seeded breaks with
ordinary/support/finance/two-person principals; no role may forge success, all responses/errors are
sanitized `no-store`, and the exact actor/rationale/linked operation is reproducible.

### User Story 7 - An agent spends only inside its operator's mandate (Priority: P1)

An AI agent buys rank or time through the same action layer as a human, but the authenticated human
or entity operator remains the legal buyer and funds the purchase with a provider-hosted saved-card
mandate. The agent key can never widen its own authority.

**Acceptance Scenarios**:

1. **Given** a valid operator mandate and an agent request within per-bid/per-day caps, **when** the
   action commits, **then** operation identity records the accountable operator, delegated agent/key,
   tool/action call, cap snapshot and approval reference, and exactly one operator notification is
   delivered through the ruled operator channel with its full bid log durably available.
2. **Given** a bid over a cap or approval threshold without a matching unexpired approval, **then**
   every UI/REST/MCP/assistant adapter returns the same structured refusal and creates no operation,
   provider call, ledger fact or spend reservation.
3. **Given** 32 concurrent bids across several keys for one operator, **then** atomic reservations
   keep aggregate authorized spend within the cap; exact replay consumes/reserves once and terminal
   release/decline/refund follows the approved OQ-PR-12 accounting rule.
4. **Given** an agent key tries to change caps, approval policy, payment instrument, mandate or payout
   destination, **then** the action is absent/forbidden; those authority-widening changes remain the
   authenticated operator's web-console action.
5. **Given** the same admissible purchase through UI, public REST, embedded assistant or MCP, **then**
   all four invoke one domain action/operation service and return equivalent money, slot, safe state,
   idempotency, error semantics and the version/source of D35/D50's canonical quality/no-warranty
   disclosure; no adapter contains a separate charge path or omits the binding buyer disclosure.
6. **Given** an operator saves a card for agent use, **then** provider-hosted SetupIntent/MIT consent
   runs as a durable non-money provider operation, authoritative re-read creates only an opaque
   instrument/mandate binding, and forged/expired/wrong-operator returns create zero bindings.
7. **Given** a request above the approval threshold, **then** it returns `approval_required` before
   provider work; operator approval binds the frozen quote/fingerprint and expiry, after which an
   exact continuation proceeds once. A revoked mandate or provider SCA instead returns
   `operator_action_required`; routine within-cap bids do not invent a human gate.
8. **Given** unauthenticated MCP agent-seller genesis, **then** Draft 009's activation action returns
   `payment_required` plus an operator-only hosted checkout and one-time claim token; provider re-read
   precedes token redemption/API-key issuance, and replay/wrong-agent/expiry cannot create a seller.
   - **Checkout and account (D83; D93 (a))**: the operator-only checkout is the D83 surface — Payment
     Element primary, hosted Checkout fallback, both converging on one PaymentIntent and one idempotency
     handling — and the Operator's first on-session purchase (or the $5 Account Activation SKU when
     there is nothing to buy) creates the account, saves the card and captures the off-session mandate
     in one act (D93 a). The provider re-read that precedes token redemption is the webhook authority
     of D83 §3.
   - **Genesis caps (D110, Draft)**: the genesis checkout carries two
     optional, empty limit fields, a per-Bid and a per-day maximum. Both typed by the paying browser:
     once the provider confirms the charge, the claim token redeems once for a key carrying exactly
     those limits. Both empty: the payment still creates the account, and redemption is refused with
     the token intact until a signed-in Operator sets both limits in the console. No key exists before
     both limits are typed (D96 §2), and no limit is ever taken from the agent's call, the checkout URL,
     the claim token, the redeem call or the status read (D110 constraint 1). Replay/wrong-agent/expiry
     cannot create a seller, and a genesis key activates an Operator, not a seller: the paid rank claim
     activates a seller (spec 009 FR-002). Requirements GEN-FR-01..25, gates OQ-GEN-01..07
     and the design in `docs/architecture/agent-genesis.md` govern the build; T110 and T112 point there.
9. **Given** a seller needs first-payout onboarding, **then** payee onboarding is a durable non-money
   provider operation; MCP/API expose safe standing/status while the hosted action URL is delivered
   only to the authenticated operator, never the agent key.
10. **Given** an operator-funded agent buyer starts an MCP bid, **then** any approval/SCA handoff goes
    to the authenticated operator web console; provider re-read resumes the exact frozen action,
    one bid/slot result applies, and the agent/operator receive safe result plus delivered operator
    notification/full bid log. No transport may substitute another quote, operation or charge path.

**Independent Test**: Use one frozen quote/mandate across UI, REST, assistant and MCP, including cap,
approval, disclosure and notification controls; each adapter must share one operation/result, and a
missing delivered notice, full bid log or disclosure version fails the journey.

### User Story 8 - A self-hoster can prove the rail without accidental live money (Priority: P1)

A self-hoster starts the documented app + PostgreSQL composition with an explicitly configured
simulated rail, completes a rank and time purchase through the real API/worker/result path, and sees
simulation provenance everywhere. Enabling a live provider is a separate fail-closed act.

**Acceptance Scenarios**:

1. **Given** the canonical self-host compose configuration with explicit simulated mode, **when** a
   rank purchase and time bid complete, **then** API, worker, operation, ledger, browser and evidence
   converge in one PostgreSQL target and are visibly labelled simulated.
2. **Given** live mode with a missing/invalid entity, secret reference, notification route or required
   worker, **then** boot/money readiness fails safely and never falls back to the fake rail.
3. **Given** a clean install with no retained Stripe obligation, **then** fully disabling the plugin
   withdraws its new-action service, notification route and schedules together while the no-provider
   core still boots. **Given** retained history, disable enters drain-only mode and keeps the minimum
   historical notification/inspection/reconciliation surface until obligations close.
4. **Given** plain `docker compose up` with no Stripe and no explicit demo mode, **then** app +
   PostgreSQL boot and non-money features are healthy while money capability reports disabled;
   no fake transaction or external provider call is available by accident.
5. **Given** hour/day/week/month slots, **then** hour/day use authorization holds only when the
   admission guard can cover close; each week/month block captures at close and releases ONCE, at its
   D79 window close plus the seller's tier guard. A mid-period no-show refunds the whole captured charge
   and never invents a runner-up. Year is not an MVP preset and no year path/schema/scaffolding is
   introduced under D15/D19/D53.
   - **D15 ↔ D92 collision (see FR-067)**: D1/D15's intra-block tranche schedule (week → payout at
     week end + guard; month → weekly tranches) would release during the block, before its refusal
     window has even opened, which D92 forbids at every tier. The single release per block is the
     reconciliation's reading of D92's letter, NOT a ruling; preserving intra-block tranches would need
     a new ruling.
6. **Given** buyer cancellation before slot start, **then** it is free and releases/refunds exactly
   once; at/after start it is refused. Seller refusal/no-show returns the complete buyer charge with
   no runner-up. An initial USD rank claim below D55's separate $5 entry price is refused before
   provider work, and a rank re-claim charges ONLY the increment (D95 §Q16 and D90; D74 §2.12 is
   overruled on its letter), with a $5 minimum top-up held in a `top_up_minor` field separate from the
   $5 `entry_minor`.
7. **Given** a human buys a 15- or 30-minute sub-hour prepaid block under D50/D53, **then** the
   fixed whole-period purchase captures once, a usage timer may consume only that block, a below-
   15-minute duration or USD block below D55's $5 minimum sale is unavailable/refused before provider
   work, and no hourly hold/tranche or per-minute money/unused-remainder behavior exists at MVP: the
   block is the unit (D89, which closes OQ-PR-15).

**Independent Test**: From a clean compose machine, execute all six MVP presets (15m, 30m, hour,
day, week, month) plus D74 cancellation, seller-refusal/no-show and rank-reclaim journeys through API,
worker, browser and reconciliation;
verify exactly ONE release per week/month block at window close + tier guard and ZERO intra-block
tranches (the D15 ↔ D92 reading, see FR-067), a full-charge refund on a mid-period refusal/no-show, no
runner-up and explicit simulated/live provenance.

### Edge Cases

- A provider accepts a call but the TCP response is lost; retrying the exact request/key must
  recover the same object rather than create a second one.
- The worker lease expires while the first worker is still slow; the provider key and compare-and-
  set result application must keep the second worker harmless.
- A webhook arrives before the API stores the provider reference, after a terminal state, or for an
  object created outside Ever Now; the durable receipt retains the minimum protected opaque event/object
  reference needed to re-read it, because a digest alone cannot retrieve provider truth.
- The provider returns a different amount, currency, entity/account or source capture than the
  immutable operation requested.
- A hold expires before capture, a release races capture, or a refund/transfer exceeds the verified
  source amount.
- A provider says `pending` for days; repeated polling must not create unbounded jobs/events.
- A payout settles and later reverses/fails; the model must reopen the seller obligation rather
  than append a second unrelated payout.
- A platform entity is disabled while historical disputes/refunds remain open.
- A pending refund changes provider available/pending/reserved balance before terminal status.
- A card refund fails after seller/fee reversals and must continue as an alternative bank-push debt.
- Refund and dispute observations race or the provider debits both against one capture.
- An authorization's authoritative deadline cannot cover scheduled close plus safety guard.
- Buyer cancellation races slot start; seller refusal/no-show races capture/first tranche.
- A rank reclaim races the old ownership row but must charge the whole new quote, never a delta.
- Notification cursors paginate, repeat the last item, skip delivery or move clocks backwards.
- Currency has the same minor amount but a different code; equality and fingerprints include both.
- Seed/test operations carry explicit simulated provenance and cannot be mistaken for live-provider
  evidence.
- Concurrent agent keys share one operator cap reservation and cannot each spend the full daily cap.
- Different idempotency keys race one single-shot domain generation; caller keys cannot bypass the
  server-derived effect guard, while a later valid bid/reclaim generation must not be blocked.
- UI, REST, MCP and assistant adapters disagree on amount, fee, slot, refusal, idempotency or binding
  disclosure behavior.

## Requirements

### Functional Requirements

- **FR-001**: Every provider-affecting operation MUST be committed durably before its first network
  call; no provider call may execute inside a database transaction.
- **FR-002**: Operation creation MUST atomically persist the immutable request, domain continuation
  reference and dispatch intent; rollback MUST leave none of them.
- **FR-003**: The canonical request fingerprint MUST be versioned and include operation kind,
  actor principal, accountable/legal/funding principal, delegated credential+version, mandate/cap/
  approval policy+version, caller scope, server effect type/subject/generation, domain subject, rail,
  platform entity, amount+currency, payer/payee, source references, provider action parameters,
  frozen displayed bid/fees/net, exact slot start/end and
  relevant legal/quote/policy versions.
- **FR-004**: Exact replay MUST return the original operation/result. Reuse of a key with a different
  FR-003 fingerprint MUST return a stable conflict with zero new effects.
- **FR-005**: The provider idempotency key MUST be derived deterministically from the immutable
  operation identity, scoped by rail and version, and reused byte-for-byte on every attempt.
- **FR-006**: Rail, platform entity, currency and source-provider references MUST bind at operation
  creation and MUST NOT be rerouted during retry, recovery or compensation.
- **FR-007**: Operation execution, provider outcome and domain-application/compensation state MUST be
  orthogonal compare-and-set dimensions with kind-specific validation. Each dimension is monotonic;
  duplicate/out-of-order facts are harmless and provider success cannot be overwritten by a domain break.
- **FR-008**: Execution leases MUST be bounded and reclaimable after worker death. Concurrent workers
  MUST NOT create a second provider operation or apply a result twice.
- **FR-009**: Provider outcomes MUST distinguish action-required, provider-pending, succeeded,
  declined, retryable, permanent and ambiguous/unknown. Generic string matching MUST NOT drive
  retries.
- **FR-010**: Retryable/ambiguous work MUST retry only the exact call/key with capped exponential
  backoff, jitter and an alert threshold. Declined/permanent work MUST become terminal; poison work
  MUST enter an operational break rather than retry forever.
- **FR-011**: After provider confirmation, one result-application transaction MUST record the
  provider outcome and its original external ledger fact, then either commit the admissible domain
  continuation + application state + outbox/audit or atomically record domain inadmissibility,
  preserved provider success, break and linked compensation intent. Domain failure MUST NOT suppress
  or relabel a real provider capture/refund/transfer.
- **FR-012**: A browser redirect/query/client message MUST NOT confirm money. Browser return and
  webhook paths MUST cause a server-side provider re-read or exact idempotent call.
- **FR-013**: Action URLs/client secrets MUST be owner-scoped, short-lived, no-store and excluded
  from logs, public events, analytics, traces, HTML caching and evidence artifacts.
- **FR-014**: Provider notification endpoints MUST verify the signature over the exact raw body
  using the configured rail+entity secret before parsing or acknowledging acceptance.
- **FR-015**: A verified notification MUST be deduplicated by provider event identity and durably
  recorded before 2xx acknowledgement. Valid irrelevant events MAY be recorded/ignored explicitly.
- **FR-016**: Notifications MUST be treated as hints. The result applied to Ever Now MUST come from a
  provider re-read/inspection of the exact object and comparison to the immutable operation.
- **FR-017**: Pull reconciliation MUST cover missed notifications, stalled/ambiguous operations and
  provider events, with durable per-rail+entity cursors and overlap-safe deduplication.
- **FR-018**: Balance reconciliation MUST compare provider and ledger by rail, entity, currency and
  position; no blended total may hide per-position differences.
- **FR-019**: Any provider/object mismatch in amount, currency, entity, owner, source reference or
  cumulative limit MUST stop automatic application and open a break.
- **FR-020**: External-success ledger facts MUST be posted only from provider-confirmed outcomes.
  Pure internal `Settle` MAY post without a provider call only after its source capture is confirmed.
- **FR-021**: The ledger model MUST distinguish platform-held assets, seller claims, provider
  connected-balance positions, external-bank payout status and provider-pending refunds/fees/
  reserves so transfer and payout cannot discharge one seller entitlement twice. OQ-PR-05 MUST
  classify each connected position on-balance or off-balance/memorandum before implementation.
- **FR-022**: A confirmed transfer MUST reduce the platform provider asset and reflect the approved
  legal ownership change. If the connected balance is seller-owned, transfer discharges/reclassifies
  the seller payable and the connected balance is memorandum/status; if it remains an Ever Now-controlled
  asset, the liability remains until the approved discharge event. Payout MUST NOT discharge it again.
- **FR-023**: Refund initiation, settlement and failure MUST be distinct. Customer status MUST NOT
  infer provider position movement. Every provider balance fact MUST post once at its actual observed
  transition; settlement MUST reduce a provider position only when it supplies a new verified fact
  not already posted at initiation. Failure MUST keep/restore the buyer reimbursement obligation,
  atomically transfer/release its budget reservation as approved and create the exception.
- **FR-024**: Payout request, settlement and failure/reversal MUST be distinct and must allocate to
  exact eligible transfer/earning sources. Under seller-owned connected balance, payout is a
  provider-status/memorandum movement to the seller's bank, not a second Ever Now liability discharge;
  under an approved Ever Now-controlled model, request/settlement/failure use the separately approved
  reserve/discharge entries. No model may pay or discharge the same entitlement twice.
- **FR-025**: Hold, release and capture MUST use verified provider references/amounts. Capture from a
  hold MUST consume it exactly once; release/capture races MUST converge on provider truth.
- **FR-026**: Provider-returned references and statuses MUST remain opaque outside the owning rail
  adapter. The core contract MUST contain no provider type, status literal, id prefix or fixed
  provider time window, with a known-dirty CI control.
- **FR-027**: The rail contract MUST support provider inspection/reconciliation, payee standing and
  customer action without accepting card, bank or identity-document data into Ever Now APIs.
- **FR-028**: D2 remains binding: Ever Now MUST NOT expose a buyer top-up/stored-value balance. Seller
  wallet status is a projection of provider/ledger positions, not an Ever Now-funded withdrawable float.
- **FR-029**: Every operation/attempt/receipt/reconciliation/break MUST carry safe audit facts,
  timestamps and trace correlation while excluding secrets, full provider payloads, instrument
  details and unapproved PII.
- **FR-030**: Every private public/owner/finance success and error response, including shared
  401/404/409/429/503 and reconciliation 200/202 responses, MUST be authenticated as applicable,
  owner/capability-scoped and `Cache-Control: no-store`. Stable RFC 7807 bodies MUST use a closed
  schema with only explicit safe fields/extensions such as correlation and public code; arbitrary
  properties, provider object ids, internal reasons and another principal's existence are forbidden.
- **FR-031**: Finance mutations MUST require the approved capability and actor/rationale audit.
  There MUST be no force-success, arbitrary provider-reference attachment or arbitrary ledger-post
  endpoint.
- **FR-032**: The deterministic fake rail MUST implement every state/outcome/reconciliation seam and
  label all evidence simulated. It MUST support lost-response, action-required, pending, mismatch,
  duplicate, out-of-order and balance-break controls.
- **FR-033**: Real-provider acceptance MUST use provider test mode, provider-signed notification
  delivery and the actual worker/reconciler. A missing credential MUST be reported as missing
  evidence, never a successful provider test.
- **FR-034**: Migration MUST be additive and append-only, preserve old rows/routes/contracts and
  classify unprovable legacy provider-looking state as unresolved/simulated. It MUST NOT invent
  provider references, outcomes or historical entities.
- **FR-035**: Existing `PaymentRail` implementations and provider-neutral callers MUST migrate
  through a versioned compatibility interval; no current route/job/contract may be removed.
- **FR-036**: Queue/operation observability MUST expose counts and oldest age by state, attempt
  latency, retry exhaustion, webhook lag, reconciliation cursor lag and breaks by rail/entity,
  without high-cardinality provider ids or user identifiers.
- **FR-037**: Configured retry, webhook age/body, pending-operation age and reconciliation cadence
  limits MUST be versioned and tested; this Draft does not invent unruled product payout values.
- **FR-038**: Critical domain consumers (rank purchase, hold-lane bid, capture-lane bid/buy-now,
  outbid release/refund, close, tranche transfer and payout) MUST consume the same operation service,
  not bespoke provider calls or final-looking ledger shortcuts.
- **FR-039**: A compensating action MUST be a new linked operation with its own fingerprint/key and
  provider confirmation; history is immutable and no failed/succeeded operation is edited into its
  opposite economic meaning.
- **FR-040**: Feature evidence MUST prove exact replay/conflict, 32-way races, every crash boundary,
  provider-outcome matrices, webhook/reconciliation convergence, per-position accounting, migration,
  privacy controls, real provider test mode and fail-closed CI at the levels required by Draft 008.
- **FR-041**: Every user-action, terminal, failure and reversal transition MUST emit exactly one
  safe idempotent outbox fact with operation/domain id, amount+currency, mechanism and accountable
  principal reference; it MUST NOT carry provider secrets or raw payloads.
- **FR-042**: Dispute/chargeback observations MUST freeze affected future transfers/payouts, re-read
  provider truth, attempt only authorized linked reversal/compensation and record unrecoverable loss
  as Ever Now P&L per D72 rather than as seller paid or buyer refunded.
- **FR-043**: A winner's capture decline/permanent failure MUST leave the sale unsold under D25; the
  executor MUST NOT invent a runner-up cascade after other bidders' commitments were released.
- **FR-044**: Missing/invalid live-rail configuration MUST fail money actions closed. The fake rail
  MUST require explicit test/demo mode and MUST never be an automatic production fallback.
- **FR-045**: Launch result application MUST use one database target/transaction for operation,
  domain, ledger, audit and outbox. Differing domain/ledger connection targets MUST refuse boot
  until a separately specified atomic split-write protocol exists (D68).
- **FR-046**: Refunding a source charge MUST NOT imply that any related seller transfer was reversed.
  The operation graph MUST retain exact transfer allocations; each approved full/partial transfer
  reversal or other recovery MUST be a new linked provider-confirmed operation. Buyer refund truth
  remains independent if seller recovery fails, and the unrecovered amount becomes an explicit break
  and approved Ever Now loss rather than a fabricated seller balance.
- **FR-047**: Payment providers MUST remain plugins that provide the rail-neutral `payments` service.
  The Stripe plugin MUST declare every required privileged/route/job/schedule/schema capability,
  register its notification and reconciliation surfaces through the plugin host, own its provider-
  specific migrations, and implement explicit `enabled|disabled_for_new|draining|fully_disabled`
  lifecycle. New-action surfaces withdraw atomically on disable, while historical notification,
  inspection and reconciliation remain drain-only until every bound obligation closes; full
  withdrawal is permitted only for a proved clean install/zero retained obligations. Core operation/
  action/ledger primitives MUST NOT import provider code or create a plugin-sibling dependency.
- **FR-048**: Each domain money action and owner-safe status/resume action MUST have one action-layer
  implementation shared by web UI, public REST, embedded assistant and MCP adapters under D8.3.
  Money writes MUST carry idempotency, minor-unit amount+currency, fee, accountable principal and
  canonical D35/D50 quality/no-warranty disclosure version/source; purchase results in UI, REST,
  assistant and MCP MUST expose that same safe binding;
  provider notifications remain adapter-only, finance actions remain capability-only, and authority-
  widening spend/instrument/destination changes remain deliberately operator-console-only.
- **FR-049**: Operator-funded agent purchases under D4 MUST bind an explicit provider-hosted mandate,
  accountable operator/legal/funding buyer, actor agent, delegated agent/key+version, per-bid/per-period caps and optional approval
  to the operation fingerprint/audit. Cap check plus reservation MUST be atomic across all operator
  keys before provider work; an agent MUST NOT widen caps, approvals, instruments or destinations;
  every attempted money action MUST durably record the complete bid log and deliver the approved
  operator notification exactly once through the ruled channel. Queuing alone is not delivery proof.
- **FR-050**: The canonical self-host app + PostgreSQL composition MUST complete rank and time-operation
  journeys in an explicitly configured simulated mode with visible provenance and no external service
  dependency. Live-provider selection MUST be opt-in and fail closed on incomplete entity/secret/
  notification/worker configuration; it MUST never silently substitute the fake rail. With neither
  live nor explicit demo mode, the app MUST boot with money capability disabled rather than select a rail.
- **FR-051**: A verified notification receipt MUST retain, behind the provider plugin's protected
  boundary, the minimum opaque provider event/object reference required for authoritative retrieval
  even when the notification precedes operation binding. A keyed digest remains the dedupe/index fact,
  not the retrieval reference. Re-read MUST bind only after every immutable field matches; otherwise
  the receipt opens one break without amount-only/customer-only guessing.
- **FR-052**: Durable provider operations MUST also represent non-money `setup_instrument` and
  `onboard_payee` actions. Amount/currency are absent only for an explicitly non-money kind. Hosted
  collection and authoritative inspection create opaque versioned instrument/mandate or payee-
  standing bindings; no SetupIntent/onboarding success is inferred from browser return.
- **FR-053**: Notification dedupe MUST use a keyed event-id digest plus payload digest and the exact
  rail/entity/secret-config version. The minimum encrypted/otherwise protected event/object locator
  needed for retrieval is retained independently of optional raw payload retention. Reuse of one
  event id with a different digest MUST open a security break; an unmatched/out-of-band object MUST
  retain its locator and open one orphan break rather than be silently ignored.
- **FR-054**: Each adapter MUST expose whether exact creation retry is safe and the provider's
  configured idempotency/retrieval horizon. Recovery MUST inspect the known event/object/key first.
  Once safe exact-create recovery can no longer be proven, Ever Now MUST open a break and MUST NOT issue
  a fresh create call that could duplicate money.
- **FR-055**: Source allocation MUST be many-to-many and immutable: one refund, transfer, transfer
  reversal or batched payout may allocate exact minor-unit amounts across multiple capture,
  settlement, earning, transfer or payout operations. Per-source cumulative use and the allocation
  total MUST be constrained in one currency and reconciled without FIFO inference.
- **FR-056**: Position-aware accounting MUST include seller-earned→seller-available eligibility,
  full/partial refunds before and after settlement/transfer/payout, processor/refund/payout fees,
  provider reserves/adjustments, dispute/chargeback receivables and unrecoverable Ever Now loss. A full
  $105 no-show refund MUST reverse the exact $90 seller allocation and $15 Ever Now fee while recording
  verified transfer reversal, seller receivable/future offset or Ever Now loss according to OQ-PR-13.
- **FR-057**: Provider-initiated payout reversal, dispute, chargeback, reserve or adjustment MUST be
  an append-only `ProviderObservation`, not a forged authenticated request. Applying one verified
  observation MUST link the original provider object/operation, update the position ledger/domain/
  break/outbox exactly once, and create a new `PaymentOperation` only for an authorized response.
- **FR-058**: Public and operational projections MUST derive a safe combined status from the
  orthogonal states while retaining all three in protected truth. `provider_outcome=succeeded` plus
  `application_state=inadmissible|compensation_pending` MUST display money moved / compensation
  pending, never generic failure or success; reconciliation and evidence report both dimensions.
- **FR-059**: An authorization outcome MUST carry the provider-authoritative `capture_before` when
  the rail supports delayed capture; the exact value, observation time and source object MUST persist
  with the hold. Capture and auction close MUST re-read provider status when the deadline is unknown,
  near or crossed and MUST use database time. After expiry/cancel/release they MUST issue no capture,
  apply provider truth once and leave the sale unsold or enter the ruled compensation path. Fixed
  card-network windows or API-job timing MUST NOT substitute for the authoritative value.
- **FR-060**: Caller idempotency MUST be reinforced by a server-derived immutable
  `(effect_type, domain_subject, domain_generation)` uniqueness guard allocated while locking the
  aggregate. Different caller keys for one single-shot effect MUST discover the compatible existing
  operation or conflict before provider work; they MUST NOT create two charges/holds/claims/slots.
  A later legitimate bid, reclaim or replacement MUST use a new server-issued generation and remain
  possible; clients cannot choose or increment it.
- **FR-061**: Terminal card-refund failure MUST keep an `alternative_refund_due` buyer liability and
  the original seller/Ever Now allocation reversal. Only a provider-verified returned asset may be
  restored. D1's alternative/bank-push reimbursement MUST be a separately authorized, linked,
  idempotent `alternative_refund` operation with its own cross-rail source allocation and immutable
  provider-verified beneficiary/destination binding. Beneficiary collection MUST be provider-hosted;
  wrong, changed, replayed or unverified beneficiary/destination data MUST fail before a bank push,
  and failure MUST NOT recreate seller earnings. The concrete live adapter remains blocked by
  OQ-PR-02/OQ-PR-03 and cannot be satisfied by fake-rail evidence.
- **FR-062**: Every capture MUST own one locked reimbursement budget with versioned allocations for
  card refund, dispute, chargeback and alternative refund in `reserved|provisional|settled|released|
  reversed` states. Active principal MUST NOT exceed the captured buyer total; failure/reversal must
  release or atomically replace only its allocation, including failed-card→alternative-refund.
  Provider principal debit/reversal and fee observations are separate. Verified double principal
  debit persists and opens an exact provider receivable/Ever Now-loss break, never duplicate buyer credit.
- **FR-063**: Pending refund and payout accounting MUST derive provider available, pending/outbound,
  reserved and adjustment positions from authoritative provider balance transactions/observations,
  not from customer-facing status. The UI may remain `refund_pending` while verified asset positions
  move; reconciliation MUST retain both truths.
- **FR-064**: D74 buyer cancellation MUST be free strictly before database-authoritative slot start
  and refused at/after start. D25/D74 seller refusal/no-show/non-delivery MUST return the complete
  buyer charge, leave the sale unsold and MUST NOT cascade to a runner-up. No pre-start transfer or
  payout exists at any tier: every release follows the refusal-window close plus the tier guard (D92),
  so buyer reimbursement never depends on seller recovery.
- **FR-065**: An initial USD rank claim MUST enforce D55's separate $5 rank-entry policy before
  provider work. Rank re-claims are ADDITIVE (D95 §Q16 and D90; D74 §2.12 is overruled on its
  letter): a re-claim quotes and charges only the increment over the seller's standing, with a $5
  minimum top-up held in a `top_up_minor` field that stays separate from the $5 `entry_minor` so the
  two can later diverge. Reclaim, old-owner and distinct-key races MUST use a new server-issued domain
  generation and converge to one result.
- **FR-066**: D32 ordinary gateway, standard payout and refund costs MUST be absorbed by Ever Now and
  MUST NOT appear as buyer/seller line items. D3 elective Instant Payout MUST be separately selected
  and disclosed, and is FREE to the seller at launch: Ever Now absorbs the 1.5% provider cost as
  versioned configuration (D91 c). D72 minor-unit calculations MUST use ceiling rounding on both buyer
  and seller commission sides; floor/bankers substitution MUST fail.
  - **Platform charge (D93 (a))**: the $5 Account Activation SKU is a PLATFORM
    charge outside this requirement's marketplace arithmetic — it has no seller leg, so the 5%/10%
    commissions do not apply (a marketplace fee on Ever Now's own SKU would post to a `seller:` ledger account
    that does not exist), neither D50's `rate × slot` floor nor D55's $5 minimum sale governs it, it is
    non-refundable and says so at checkout, and the ledger treats it as platform revenue, never as a
    brokered sale. Its Stripe per-charge cost is absorbed like any other ordinary gateway cost.
- **FR-067**: The rail workflow MUST cover hour/day/week/month slots. Hour/day use holds only
  when the authoritative authorization window covers close plus guard. Every tier guard is measured
  from the applicable D79 refusal-window close, not from slot or period end (tier 0 +48–72 h, tier 1
  +0–24 h, tier 2 +0), and tier 2 is available at every block size (D92; D50's short-block exclusion
  does not apply). Each week/month block captures at auction close (the D1/D15 capture lane) and
  releases ONCE, at its D79 window close plus the seller's tier guard. Mid-period no-show/refusal MUST
  refund the whole captured charge without runner-up, because nothing is disbursed before window
  close. D15/D19/D53 make year Phase 4/non-MVP; this feature MUST NOT add year schema, enum, route,
  task or fake-provider scaffolding without later explicit approval.
  - **D15 ↔ D92 collision (open)**: D1/D15's tranche schedule (week → payout at week end; month →
    weekly tranches) would pay during the block, before its refusal window has even opened — up to a
    month early, not the "up to 24 hours" D92 names for slot-end guards. D92 rules that *no release may
    happen before the refusal window closes at any tier*; D79 opens that window at the block's `end_at`
    (24 h for any block of 8 h or longer); D89 makes the block the unit of sale. 🛑 D92 does not name
    D1/D15's tranche schedule, so the single release per block is the reconciliation's reading of
    D92's letter and NOT a ruling. Preserving intra-block tranches would require a new ruling; until
    one exists no tranche may pay before window close. OQ-PR-03's "scheduled week/month tranches"
    Stripe-approval item shrinks accordingly (the longest platform-held horizon is one block plus its
    window and guard).
- **FR-068**: Hold-lane admission MUST compare provider-authoritative `capture_before` with scheduled
  close plus a versioned safety guard using database time. An absent/insufficient window MUST refuse
  admission or release/cancel the hold and create no admitted bid; close/capture/release races MUST
  never issue a capture after the boundary. Separately, D36's configured `max_lead_time` MUST be no
  greater than the purchasable slot duration and MUST be validated at profile save/listing admission.
  Working availability may move the actual start to the first available moment, but every purchase
  surface MUST freeze and disclose the resulting concrete slot start/end before provider work.
- **FR-069**: D4 operator-funded agent actions MUST produce an immediately delivered operator
  notification and durably queryable complete bid log containing safe quote, slot, actor, accountable
  operator, mandate/cap/approval versions and outcome. Outbox enqueue is necessary but insufficient;
  delivery receipt/failure and retry/exhaustion MUST be evidenced without leaking provider data.
- **FR-070**: Each provider platform-entity configuration MUST bind the D66 marketplace disclosure
  and `EVER NOW` statement descriptor (or provider-required normalized rendering proven equivalent).
  Creation/inspection MUST compare the configured entity/descriptor; mismatch fails closed and opens
  one break rather than silently using a provider default.
- **FR-071**: Provider/entity retirement MUST be reversible and obligation-aware. `disabled_for_new`
  MUST stop routing new actions while preserving historical credentials, webhook receipt, inspection,
  reconciliation and authorized compensation. Full disable MUST be refused until a durable zero-open-
  obligation proof exists or an explicit approved broken/loss disposition is recorded.
- **FR-072**: The notification acknowledgement contract MUST use canonical route parameter
  `platform_entity` and distinguish request acknowledgement (`accepted|duplicate`) from persisted
  receipt processing lifecycle (`accepted|ignored|inspection_queued|applied|failed`). The API schema,
  data model, tasks and tests MUST use different names and define the mapping explicitly.
- **FR-073**: The canonical D35/D50 quality/no-warranty disclosure version/source MUST be frozen into
  every purchase fingerprint and returned by UI, REST, assistant and MCP purchase/bid/buy results.
  A missing, stale or divergent adapter disclosure MUST refuse the purchase or fail parity evidence;
  an API/MCP buyer may not be treated as having received copy shown only in a browser page.
- **FR-074**: D68's launch transaction MUST resolve exactly `DATABASE_URL` and
  `LEDGER_DATABASE_URL`, canonicalize their targets and use one pool/transaction only when equal;
  unequal targets MUST refuse before operation/provider work until a separately approved split-write
  protocol exists. Additive migrations MUST create the ledger-owned PostgreSQL schema/role/grants,
  keep application access least-privilege and prove that direct unauthorized ledger writes fail.
- **FR-075**: D50/D53 sub-hour human time MUST support at least the ruled 15-minute minimum and a
  30-minute fixed whole-period prepaid block as a distinct capture-once journey. Below-minimum sales
  (including D55's ruled $5 USD minimum) and below-15-minute human durations MUST be unavailable/
  refuse before provider work; sub-hour blocks MUST NOT be modeled as hour/day authorization
  holds or week/month transfer tranches. The owning time-meter spec remains authoritative for
  consumption, while this rail owns exact capture/refund/idempotency evidence.
- **FR-076**: Under D89 (which resolves OQ-PR-15), all MVP evidence and UI/API copy MUST label
  15m/30m money as whole-period prepaid and per-minute metered settlement as [NORTH-STAR], not
  implemented. Usage timing MUST NOT change captured/settled amount or create an unused-remainder
  credit, and no `pricing_mode` exists at MVP. Copy MUST state that the block is what was bought and
  unused time is not refunded (D89 c.4 checkout disclosure).
- **FR-077**: Operator-funded agent-buyer verification MUST be one cross-transport journey: MCP
  bid/buy request → optional approval/SCA `operator_action_required` → authenticated operator web
  completion → authoritative provider re-read → exact bid/slot/domain result → safe MCP result plus
  delivered notification/full bid log. Every hop MUST retain one fingerprint/operation/quote and
  actor/accountable/funding identities; integration/contract fragments alone are insufficient.
  - **Operator completion (D83 §5; D93 (a))**: the "authenticated operator web completion" hop is a
    D83 surface — Payment Element primary, hosted Checkout fallback, one PaymentIntent, webhook
    authority — performed by the human Operator. An agent can complete neither surface (D83 §5), which
    is why the routine within-cap agent purchase runs off-session against the mandate captured at the
    Operator's first purchase (D93 a) and only the approval/SCA exception routes through this hop; the
    fallback path of that hop is exercised in tests, not merely reachable (D83 §2).
- **FR-078**: Human seller verification MUST include browser-hosted payee onboarding and first payout:
  authenticated seller/operator action → provider-hosted collection → authoritative standing re-read
  → exact eligible source allocations → payout pending/settled/failed reconciliation. Ever Now MUST accept
  no bank/identity data, and provider test/contract fragments alone are insufficient E2E proof.
- **FR-079** (saved card): On a rail whose card form lives on its own page (Ever Pay), a
  SIGNED-IN buyer whose payer already holds an active saved card MUST be able to pay with it without
  a card page. The card's mandate, taken when it was saved, already covers later sales ("on behalf of
  the people I pay through it"). The checkout is prepared against that card and is NOT a commitment
  until the buyer presses Pay on the sheet with the terms agreed. That press is
  `POST /v1/checkout/intents/{id}/confirm`, which needs the checkout's read token AND the session of
  the checkout's own account; it then books exactly as the sweep's read-back would, on the rail's
  answer. The sheet names the card and MUST keep "Use another card" (the card page, through the
  hosted move). A signed-out checkout MUST NOT pay with a saved card: an address typed at checkout is
  no proof of who is paying. A returning buyer therefore does not save a new card with every purchase,
  which keeps them inside the rail's own limits.

### Key Entities

- **PaymentOperation**: Immutable requested provider action, server-derived domain-effect identity,
  authoritative authorization boundary and three orthogonal lifecycle states.
- **OperationAttempt**: One leased exact call/re-read with classified outcome and sanitized timing.
- **DomainContinuation**: Typed reference to the domain transition that may apply after provider
  confirmation; never executable from client input alone.
- **ProviderObjectBinding**: Opaque rail reference bound to one operation/entity/currency/amount.
- **ProviderNotificationReceipt**: Verified event identity, digest and enqueue state.
- **ProviderObservation**: Verified provider-initiated fact that may require a linked ledger/domain
  adjustment, break or separately authorized compensating operation.
- **OperationSourceAllocation**: Exact many-to-many minor-unit attribution between a child movement
  and its verified source operations.
- **ReconciliationCursor/Run**: Durable event/object/balance scan position and reproducible result.
- **PaymentBreak**: Unreconciled mismatch, exhausted ambiguity or terminal exception requiring
  authorized action.
- **InstrumentBinding/PayeeStanding**: Opaque provider-side payer/payee readiness; no card/bank data.
- **LedgerPosition**: Rail/entity/currency/position-specific asset or liability used for exact
  provider balance comparison.

## Success Criteria

### Measurable Outcomes

- **SC-001**: 32 concurrent identical requests create one operation, one provider key/object, one
  terminal domain result and the exact expected ledger/job/outbox/audit cardinalities; 32 conflicting
  requests create no extra effects.
- **SC-002**: A deterministic crash matrix before/after operation commit, provider call, response,
  result transaction and API response converges to the same terminal state with zero duplicated or
  missing money.
- **SC-003**: Every fake provider outcome (action required, pending, settled, declined, retryable,
  permanent, lost response, mismatch and reversal) reaches the specified state with no poison retry
  loop and a passing known-bad control.
- **SC-004**: Duplicate/out-of-order/missing notifications and pull reconciliation produce one
  verified result; deleting one notification still converges, while a planted provider mismatch
  opens exactly one break and fails reconciliation.
- **SC-005**: For hold→capture→settle→transfer→payout and capture→refund paths, every ledger entry
  balances, provider/ledger positions reconcile to the cent, seller/buyer obligations end at the
  mathematically correct values and no external transition posts early.
- **SC-006**: Privacy controls find zero secret/full payload/instrument/provider-id leaks across logs,
  HTML, JSON, RFC 7807, SSE, metrics, traces and retained evidence. An action URL appears only in the
  exact authenticated owner's private no-store action response while valid; planted controls prove it
  is absent from every other response, cache and artifact.
- **SC-007**: The protected real Stripe test-mode lane completes SetupIntent/MIT plus real 3DS/SCA
  action/re-read, payee onboarding/standing, authorize/capture/release/refund, signed notification/
  re-read, Connect transfer and payout-status reconciliation on the exact release artifact;
  unconfigured credentials or any skipped sub-journey cannot produce a green provider claim.
- **SC-008**: Empty and previous-release migration/rerun delete zero records, preserve every
  existing route/contract, fabricate zero provider facts and generate an explicit unresolved report.
- **SC-009**: Exact-SHA evidence maps all FRs to positive, negative and known-bad controls; any
  skipped/cancelled/timed-out/missing provider, DB, browser, migration or reconciliation lane keeps
  `VERIFIED DONE` false.
- **SC-010**: Plugin-host tests prove Stripe declares/uses only the required capabilities, registers
  notification/reconciliation surfaces through the host, owns provider migrations, has no forbidden
  dependency, stops new-action surfaces on disable and preserves only required historical drain
  surfaces until zero obligations; clean full-disable withdraws all surfaces. A missing declaration,
  stranded obligation or dirty full withdrawal fails boot/tests.
- **SC-011**: Across 32 concurrent purchases from multiple agent keys, the operator's reserved plus
  consumed spend never exceeds the approved cap, replays count once, above-threshold actions make
  zero provider calls, and every attempt has one mandate/cap/approval audit plus notification outcome.
- **SC-012**: Contract tests invoke every rank, time-operation and owner-safe payment status/resume
  action through UI, REST, MCP and assistant adapters and prove equivalent amount+currency, fees,
  slot times, safe states, idempotent results and structured refusals; a deliberately divergent or
  unregistered adapter/action pair makes the aggregate fail.
- **SC-013**: From a clean machine, the canonical self-host composition starts app + PostgreSQL and
  completes simulated rank and time purchases through API, worker, browser and reconciliation with
  visible simulated provenance; live mode with any required provider input removed fails closed.
- **SC-014**: SetupIntent/mandate, approval-required continuation, revoked-mandate/SCA, agent-seller
  genesis and payee-onboarding journeys preserve actor versus legal buyer, expose hosted action only
  to the operator, and create exact binding/operation/key/notification/audit cardinalities under replay.
- **SC-015**: Worked $105 refunds before settlement, from seller earned/available, after one/all
  scheduled weekly-month transfers and after payout reconcile buyer refund, $90 seller allocation, $15 fee, provider fees/
  reserves/adjustments and any receivable/loss exactly; mutating any allocation/position fails.
- **SC-016**: A notification received before operation binding can be inspected from its protected
  locator after raw bytes are unavailable and converges once; event-id/digest conflict, orphan object
  and expired safe-create horizon each open exactly one reproducible break with no create retry.
- **SC-017**: Provider-initiated payout reversal/dispute/chargeback/reserve observations apply once
  without an authenticated actor, preserve the source fact, and require a separately authorized new
  operation for any reversal/refund/compensation response.
- **SC-018**: In a provider-success-after-quote/auction-race test, the original provider fact and
  balanced ledger recognition persist once, the desired domain transition remains unapplied, one
  break + linked refund/compensation intent commits, and public status says money moved/compensation
  pending; replay cannot hide success, apply the stale domain change or duplicate compensation.
- **SC-019**: Fake and protected Stripe lanes persist the inspected authorization `capture_before`;
  captures before the boundary succeed once, while at/after expiry and release/capture/close races
  perform zero late capture calls, converge on the provider's canceled/released truth and create no
  winner/slot. Mutating code to use a fixed duration or worker schedule makes the aggregate fail.
- **SC-020**: In a real-PostgreSQL 32-way race using 32 distinct caller keys against one single-shot
  domain generation, exactly one operation/provider call/domain result exists; incompatible requests
  conflict with zero extra effects, and a server-issued next generation subsequently succeeds once.
- **SC-021**: A terminal card-refund failure leaves one alternative-refund-due liability, zero
  restored seller/fee allocations and one break; an authorized linked bank-push retry settles once
  under replay/lost response. Wrong/replayed beneficiary, destination swap, unauthorized/manual
  duplicate and cross-rail-source mismatch create no movement; protected evidence uses the exact
  OQ-PR-02-selected provider adapter, not only the fake rail.
- **SC-022**: Pending-refund provider balance movements and refund↔dispute orderings (pending refund
  then dispute, dispute then refund, settled refund then late dispute) plus failed refund→alternative
  refund, dispute reversal→later refund and partial provisional dispute transitions use one locked
  reversible capture budget. Early-debit and settlement-debit provider fixtures each post once; a
  planted double principal debit preserves both facts and produces one exact receivable/loss break,
  while a planted provider fee never consumes customer principal capacity.
- **SC-023**: D74 browser/API journeys prove cancellation is free only before slot start, seller
  refusal/no-show refunds the complete charge with no runner-up, initial USD rank entry below $5
  refuses before money, and a rank re-claim charges only the increment, with a $5 minimum top-up
  (D95 §Q16). No release happens before window close (D92), so pre-start cancellation never races a
  transfer or payout, and every journey balances exactly.
- **SC-024**: The six MVP preset journeys (15m, 30m, hour, day, week, month) prove capture-once
  sub-hour blocks, authoritative hold admission, one release per week/month block at window close +
  tier guard, zero intra-block tranches, and a full-charge refund on a mid-period refusal/no-show (the
  D15 ↔ D92 reading, see FR-067). A static scan finds zero newly introduced year path/scaffolding.
- **SC-025**: Holds whose `capture_before` cannot cover scheduled close plus the configured guard are
  refused/released before admission; boundary and close/capture/release races issue zero late capture
  calls. D36 over-cap lead configuration or missing concrete start/end disclosure also refuses before
  money; deliberately removing either independent guard fails evidence.
- **SC-026**: Every operator-funded agent action has one complete durable bid log and either one
  delivered operator notification receipt or an explicit retry/exhaustion failure. A queued-only,
  missing-channel or truncated-log mutation fails the agent-buying gate.
- **SC-027**: Worked cent examples prove D72 ceiling rounding on buyer and seller sides, Ever Now absorbs
  ordinary gateway/payout/refund costs, an elective Instant Payout charges the seller nothing while
  Ever Now absorbs the 1.5% (D91 c), and every entity-created object uses the configured `EVER NOW`
  descriptor. Floor, bankers, itemized ordinary cost, seller-charged 1.5% or provider-default
  descriptor mutations fail.
- **SC-028**: During provider/entity retirement, new actions stop while an old refund, dispute,
  notification and reconciliation cursor finish through drain-only historical bindings. Full
  withdrawal with any open obligation fails; a clean install withdraws every declared surface.
- **SC-029**: Contract/browser tests inspect every private finance/owner success and shared error
  response and find `Cache-Control: no-store`; RFC 7807 rejects arbitrary properties and planted
  provider ids/internal errors/PII. Canonical notification acknowledgement and persisted receipt
  lifecycle remain type-distinct and the `{platform_entity}` route is used everywhere.
- **SC-030**: UI, REST, assistant and MCP return the same frozen D35/D50 disclosure version/source,
  and exact `DATABASE_URL`/`LEDGER_DATABASE_URL` tests prove one atomic pool when targets canonicalize
  equal, fail-before-work when unequal, and denied direct writes through the least-privilege role.
- **SC-031**: Fifteen- and thirty-minute prepaid-block journeys capture once, run the fixed-block timer and
  refund/reconcile through the same operation spine; a below-15-minute request makes zero provider
  calls, a USD block below $5 makes zero provider calls, and mutations that substitute hourly holds
  or recurring tranches fail evidence.
- **SC-032**: Fifteen-/thirty-minute UI/API/evidence say whole-period prepaid and never per-minute
  settled (D89); usage-timer variation does not change the charged amount, and a planted
  metered/unused-credit claim fails the release aggregate at MVP without qualification.
- **SC-033**: A release-artifact MCP agent-buyer bid crosses approval and forced-SCA operator-web
  handoff, provider re-read and exact slot/bid result with one operation/quote/charge, one delivered
  notice and one complete log; replay/wrong operator/changed quote and alternate-charge mutations fail.
- **SC-034**: A release-artifact human-seller browser journey completes hosted onboarding/standing and
  first payout pending→settled plus failure recovery/reconciliation with exact source allocations and
  zero bank/identity data in Ever Now/logs/evidence; a provider-only test cannot satisfy the criterion.

## Agent genesis under D110 (Draft, awaiting approval)

This section refines User Story 7 scenario 8. It is additive: no FR, SC, OQ-PR or task above is
renumbered, and where another sentence disagrees with it about genesis, this section and D110 win. The
design, state machine, threat model and requirement-to-test table are in
[`docs/architecture/agent-genesis.md`](../../docs/architecture/agent-genesis.md). Nothing here is built.

### Authority

| Ruling | What it settles here |
|---|---|
| D110 | Where the caps are typed: optional empty fields at the genesis checkout; both filled redeems once paid; both empty waits for the signed-in console; both paths ship and are tested; the limits come only from the paying browser or the console |
| D96 §2 | No key before a per-Bid and a per-day maximum are typed; no defaults; suggest, never pre-fill |
| D98 §2 | The maximum an Operator may choose scales with what the method has cleared (a ceiling, not a default); values open |
| D93 (a), (b) | The $5 Activation SKU creates the account, saves the card and records the mandate; the cleared method is the check |
| D83 §2, §3, §5 | Element primary with an exercised fallback; the webhook is the authority; an agent can complete neither surface |

The console-only rule for spend controls and key management and spec 022
`security.md` line 18 (non-consuming GET, same-origin POST for a claim token) are the design inputs.

### Approval gates for genesis

Each gate is open. **None of them is built as a default**; the posture column says what the build does
instead. Every genesis route and page sits behind one deployment switch, off by default, and is not
offered to payers on any deployment until OQ-GEN-01, OQ-GEN-02, OQ-GEN-03, OQ-GEN-05 and OQ-GEN-07 are
ruled, GEN-T12 is built, and this section is approved.

| ID | Decision required | Source | Posture until ruled |
|---|---|---|---|
| **OQ-GEN-01** | Whether the hosted Checkout fallback carries the limit fields, or a fallback payer always takes the two-step path | D110 "Left open" 1 | No genesis fallback behaviour is built, and the existing fallback route refuses a genesis checkout with `409` before any rail call (GEN-FR-04), because it needs no session or binding and hands out a rail URL anyone can pay, so it would let the preparer choose limits someone else pays for; refusing offers no fallback, which is neither option; GEN-FR-23 is blocked |
| **OQ-GEN-02** | Whether a half-filled or invalid pair is refused before charging, or charged and routed to the console | D110 "Left open" 2 | No build is neutral: once prepare accepts limits, a prepare given one limit or an invalid pair either refuses before the rail or goes ahead without caps, and each is one of the two options. The ruled part is built in the domain (GEN-FR-07: never stored as caps, no key, token intact); GEN-T03 and GEN-T05, which make prepare and the page accept limits, may be built to green but are held unmerged until this is ruled |
| **OQ-GEN-03** | How long an unredeemed claim waits before it expires, paid or unpaid | D110 "Left open" 4 (paid); the open question as first raised (any unredeemed claim token); spec 009 OQ-SA-04 (unpaid activation lifetime) is open | No expiry for any claim and no `expired` state; the token survives and the Operator may decline a paid claim; not a ruling that a claim waits forever; GEN-FR-21 is blocked |
| **OQ-GEN-04** | Whether checkout offers the optional approval threshold | D110 "Left open" 3 | No checkout field; the threshold stays settable in the console as today; not a ruling |
| **OQ-GEN-05** | The D98 §2 ceiling, including for a payment method with no cleared history (D93 (c)'s cold-start figures were never confirmed) | D110 "Left open" 5; D98 §2 | **Open.** When ruled, built once in the shared validation (D110 constraint 5); GEN-FR-24 is blocked, and because the one-step path would otherwise issue a day-one key with any limits, which D98 §2 rules out, genesis is not offered to payers until GEN-T12 is built |
| **OQ-GEN-06** | A genesis link opened by an Operator whose account is already active: (a) refuse and point to Developers, (b) attach in Developers with typed limits and no charge, (c) require a new account | An open question | Fail closed (GEN-FR-14) with the refusals prepare already makes before the rail: `409` sign in for a signed-out address that has an account, `409 already activated` for a signed-in activated account; nothing is charged, the claim stays `bound`, no key; only a race between two checkouts reaches the booking, which refunds in full |
| **OQ-GEN-07** | D64 for `/activate/agent` and the Developers genesis panel: approve the credentialed private-lane design, or grant the interim re-read exception | D64; design doc §8 | Neither surface is offered to payers until one is approved; GEN-FR-22 is blocked |

### Genesis requirements

- **GEN-FR-01**: A credential-free `POST /v1/genesis` MUST mint one claim with an agent-authored label of
  1–60 characters and return the claim token once plus a checkout link; it MUST touch no rail, create no
  account, be limited per origin, and refuse any cap field with `422` and zero rows. Proof: GEN-T02.
- **GEN-FR-02**: The claim token (POST body only), the single-use handoff code (URL fragment only) and the
  binding cookie (`HttpOnly; Secure; SameSite=Strict`) MUST be stored only as hashes and MUST NOT
  substitute for one another; any of them in another's place gets the neutral `404`, and a claim-token
  bearer on a `/v1` route gets `401` with a redeem hint. Proof: GEN-T01, GEN-T02.
- **GEN-FR-03**: A GET of the checkout link MUST consume nothing; only the page's same-origin POST MAY
  spend the handoff code, once; a second opener MUST be told not to pay; the web proxy MUST forward the
  binding only same-origin and drop a client-supplied binding header. Proof: GEN-T01, GEN-T05, GEN-T09.
- **GEN-FR-04**: Exactly two writers MAY set a claim's caps: the bound browser inside its own activation
  checkout submission, and a signed-in console session (a key gets `403 console_only` before the body).
  The create call, the link, the claim token, redeem, status, `/pay/return` and the webhook payload
  MUST NOT set, pre-fill or change caps (D110 constraint 1). The hosted fallback route,
  `POST /v1/checkout/sessions`, needs no session or binding and hands out a rail URL anyone can pay, so
  until OQ-GEN-01 is ruled it MUST refuse a checkout with a genesis claim attached with `409` before any
  rail call, leaving the checkout `pending` on the element surface, while a plain activation still falls
  back. Proof: GEN-T02, GEN-T03.
- **GEN-FR-05**: Cap values placed on the checkout URL, its query string or its fragment MUST have no
  effect, and the test proving it MUST have a control that goes red when a view reads limits from the
  URL (D110 constraint 6). Proof: GEN-T03, GEN-T05, GEN-T09.
- **GEN-FR-06**: The checkout's limit inputs MUST start empty with no `value`, refuse browser autofill,
  and carry any suggestion only in prose (D96 §2; D110 constraint 2). Proof: GEN-T05.
- **GEN-FR-07**: Caps from both writers MUST pass the one `KeyCaps::validate`; a half-filled or invalid
  pair MUST never be stored as caps, MUST issue no key and MUST NOT spend the token, and an empty field
  MUST never become a default (D96 §2; D110 constraints 2, 4, 5). What happens to the payment is
  OQ-GEN-02, and the work that makes prepare and the page accept limits (GEN-T03, GEN-T05) is held
  unmerged until it is ruled. Proof: GEN-T01.
- **GEN-FR-08**: A claim MUST become paid only inside the booking of its activation checkout on a
  provider-confirmed payment (the verified webhook or the sweep's read-back, D83 §3), with the caps frozen
  on the checkout that was actually paid; a browser return MUST never ready a claim. Proof: GEN-T03, GEN-T09.
- **GEN-FR-09**: Filled path: with both caps typed, a paid claim MUST be `ready`, and redeem MUST return
  `201` once with a key carrying exactly those caps (D110 item 2). Proof: GEN-T02, GEN-T03, GEN-T09.
- **GEN-FR-10**: Skipped path: with both caps empty, payment MUST activate the account and leave the claim
  `awaiting_caps` with no key; redeem MUST answer `409 caps_required` naming the console with the token
  intact; after console caps the same token MUST redeem (D110 item 3, constraint 4). Proof: GEN-T01,
  GEN-T03, GEN-T09.
- **GEN-FR-11**: Redeem MUST lock the claim and issue the key in the same transaction; 32 concurrent
  redeems MUST mint exactly one key. Proof: GEN-T01.
- **GEN-FR-12**: After a claim is paid, and again after it is redeemed, a redelivery of the same provider
  event, a distinct event for the same payment, and the sweep's read-back MUST change nothing: the
  claim's state and `paid_at` stay as they were, a second redeem answers `410`, and exactly one `api_key`
  row exists for the claim. Claim states MUST never move backwards. Because the delivery guard on the
  event id and the booking's `AlreadyBooked` answer stop such a replay before claim code runs, the claim's
  own guard MUST also be proven directly, with a red control showing that the transition without it
  re-readies a redeemed claim and lets a second redeem mint a second key. Proof: GEN-T01, GEN-T03.
- **GEN-FR-13**: Engineering default: a genesis claim MUST attach only to a `kind = activation` checkout
  (a bid or rank-claim checkout naming one is refused before the rail); its ledger legs MUST equal a plain
  activation's, and non-genesis request fingerprints MUST stay byte-identical. Proof: GEN-T03.
- **GEN-FR-14**: Pending OQ-GEN-06, a genesis checkout MUST keep prepare's existing refusals before the
  rail and charge nothing: a signed-out address that already has an account gets `409` sign in, and a
  signed-in account that is already activated gets `409 already activated`. A refused prepare MUST write
  nothing to the claim, which stays `bound`. Only a race between two checkouts prepared before either
  books reaches the booking (`account-exists` signed out, `already-activated` signed in); it MUST refund in
  full through the existing `refuse_prepaid` path, MUST NOT mark the claim paid, and issues no key.
  Proof: GEN-T03.
- **GEN-FR-15**: A redeemed key MUST be an ordinary operator key (listed, revocable, unable to re-cap
  itself) and MUST still receive `402 payment_required` on the direct lanes under a real rail until
  off-session purchases exist (D83 §5); no surface may say it can buy. Proof: GEN-T02.
- **GEN-FR-16**: The status read MUST take the claim token in the body, answer only the state and the next
  step, carry no account id, email or payment fact (D86), and answer unknown or foreign claims with a
  constant `404`. Proof: GEN-T02.
- **GEN-FR-17**: The console MUST list the signed-in account's paid claims awaiting limits with empty
  inputs, set both caps, and decline, all session-only. Proof: GEN-T02, GEN-T06.
- **GEN-FR-18**: Engineering default: a successful redeem MUST queue exactly one operator notice in the
  same transaction (label, key prefix, caps, which writer set them, revoke link), never the raw key or
  token; a failed redeem queues nothing. Proof: GEN-T07.
- **GEN-FR-19**: The agent's label MUST render escaped and quoted under a fixed server-authored warning.
  Proof: GEN-T05.
- **GEN-FR-20**: MCP genesis tools MUST call the REST handlers and carry no limit field in any schema.
  Proof: GEN-T08.
- **GEN-FR-21**: No claim, paid or unpaid, expires, and the claim schema has no `expired` state, until
  OQ-GEN-03 rules how long an unredeemed claim waits; the checkout sweep's `EXPIRE_AFTER` closes an unpaid
  checkout, never a claim. Once ruled, claims MUST expire exactly under that ruling. Blocked on
  OQ-GEN-03. Proof: GEN-T01.
- **GEN-FR-22**: `/activate/agent` and the Developers genesis panel MUST reflect state changes they did not
  cause under the D64 design OQ-GEN-07 approves, and label stale state with its time. Blocked on
  OQ-GEN-07. Proof: GEN-T10.
- **GEN-FR-23**: The hosted fallback of a genesis checkout MUST converge on the same checkout row and claim
  under whatever OQ-GEN-01 rules. Blocked on OQ-GEN-01. Proof: GEN-T09.
- **GEN-FR-24**: The D98 §2 ceiling MUST bind both writers identically once OQ-GEN-05 is ruled. Blocked on
  OQ-GEN-05. Proof: GEN-T12.
- **GEN-FR-25**: After the checkout-caps change deploys, a live Stripe TEST activation on dev MUST still
  book with unchanged ledger legs, and with the switch on for dev a skipped-path genesis activation MUST
  reach `awaiting_caps` with no key. Proof: GEN-T04.

### Genesis success criteria (D110 constraint 6)

- **SC-GEN-01**: Filled checkout: the token redeems once the payment is confirmed, and the key carries the
  typed limits (GEN-FR-09).
- **SC-GEN-02**: Skipped checkout: redeem is refused and the token stays intact; after the Operator sets
  the limits in the console, redeem succeeds (GEN-FR-10).
- **SC-GEN-03**: Cap values supplied by the agent, through its create call or the checkout URL, have no
  effect, and the test has a control that shows it can go red (GEN-FR-04, GEN-FR-05).

## Assumptions and scope boundaries

- This feature owns durable execution, provider truth, operation status, reconciliation and correct
  rail-position accounting. Auction/rank pricing and seller-activation policy remain in their own
  specs and consume this service.
- MCP/assistant/auth/plugin-host/self-host foundations remain shared roadmap dependencies, but their
  absence cannot be hidden: the money path is not MVP-complete until the parity, agent-cap and clean-
  machine journeys in this feature pass through the shared action layer.
- Stripe Connect is P1. No P2 rail or crypto/x402 movement is implemented here; the contract stays
  capable of a second rail and proves neutrality through the fake.
- Tax calculation, invoice/credit-note generation, chargeback evidence operations and D3 threshold
  values are dependencies/adjacent features, not silently invented here.
- Card, bank and identity-document collection stays provider-hosted. Ever Now stores only opaque
  bindings and safe provider facts.
- The Draft-008 stack is the planning baseline. An idempotency correction outside this tree does not
  close 010; implementation must pin and reverify the exact clean landed base it builds on.
