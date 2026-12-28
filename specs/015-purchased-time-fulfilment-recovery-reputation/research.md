# Research: Purchased-Time Fulfilment, Recovery, and Reputation

## Method and Evidence Order

Evidence was read in this order: decision log including D76–D79, D87, and D89; the roadmap; research and
legal drafts; derived product/architecture docs; Features 002–005 and available draft packages
009–012; current code/migrations/tests. Rulings supersede research. Legal drafts are observational
only: they contain placeholders, stale numeric policies, and counsel questions.

Feature packages 003/004/005 exist on `origin/main`. Draft Feature 009, 010, and 011 packages were
available in their isolated worktrees under `specs/`; Feature 012 was available under its required
`specs/` location. No Feature 014 Spec Kit package was present; its current code/worktree was
examined only for dependency direction. Filesystem location does not make any concurrent draft an
approved contract.

## Confirmed Product Decisions

| Source | Confirmed consequence for Feature 015 |
|---|---|
| D16, D35, D40 | The purchased object is time. Proof and the release gate ask only whether time occurred; never quality, satisfaction, outcome, task, or deliverable. |
| D25 | Seller refusal is cancellation, buyer is refunded, seller takes an approved strike; no runner-up cascade. |
| D74 2.10 | Buyer cancellation is free before slot start and unavailable after; database boundary equality must be explicit. |
| D76 | `end_at` opens response eligibility; timely buyer refusal auto-refunds with no staff; silence past the window releases; seller has 72 hours to appeal; neither appeal outcome moves money. |
| D77 | Stripe Connect Express is the sole live outward-money rail. Facilitated remains built and permanently refuses every outward call with a non-retryable error naming the mode; no legal package or flag enables it. |
| D78 | Refusal is a full-charge refund including buyer fee and free to the buyer; each refusal is counted in a rolling completed-purchase rate, staff-visible and a risk input. Seller appeal evidence is allowed. Suspension threshold starts unset/no auto-suspend; D82 later settles staff authority with exact grants while evidence retention remains counsel-controlled; appeal never moves money. |
| D79 | Refusal window is 2h below an 8h block and 24h at/above 8h; a 12h block gets 24h. Shape stays configured/versioned and exact window must appear at checkout under Feature 012 copy authority. |
| D82 | Staff authority is settled by named capability grants, not a staff boolean/role. Evidence read and appeal ruling are separate from one another and from refund authority; every use is audited. |
| D87 | Appeal evidence includes private free text plus links. Preserve each URL as given and the submission timestamp, label it unverified, and build no linked-content fetch/proxy/preview, blob storage, scanning, or verification machinery. Dispute evidence files are allowed under D109 and enter through Feature 027. |
| D109 | Uploads are allowed on four surfaces, including dispute evidence files from buyers and sellers. Evidence files are purged 180 days after resolution and a user's own delete does not remove them earlier (reading). Every surface gets private storage, virus scanning and type/size limits as engineering defaults; the scanner must meet the licence rule. Resolution, the buyer evidence flow and the scanner are open. Storage and purge are specified in Feature 027. |
| D89 | The purchased block is the sale unit. Unused time is never refunded; no partial refund, `pricing_mode`, or MVP metered settlement exists. Per-minute settlement is North Star only. |
| D5 | One mutual review pair per paid billing block, transaction-gated and double-blind, displayed on both profiles. |
| D10/D57 | Linked-party sales still move money but earn no review/board weight; linkage is narrow and appealable. |
| D3/D72 | Payout timing and recovery depend on provider truth and unresolved tier constants; money is amount+currency. |
| D13/D64 | Notifications and live projections are outbox-driven; writes do not ride SSE/WS. |
| D4/D41/D51/D54 | Agents may participate, but accountable operator and concurrent seller subject remain distinct. |
| D66 | Platform entity is historical data, not current-config inference. |
| Feature 012 GATE-006 | Feature 012 must supply the exact applicable/published/accepted Connect Express package before launch. D77 supersedes any reading that a legal package could enable facilitated outward movement. |

## Current Implementation Findings

### Useful substrate

- `p_auction.slot` stores buyer, seller, amount/currency, `start_at`, `end_at`, and a coarse
  `scheduled|running|done|moved` status.
- Feature 005 added coarse `release_state`, capture ref, charge amount, release deadline, dispute
  note/timestamps, an indexed due job, engine effects, HTTP routes, and a row lock.
- The ledger is append-only/balanced/idempotent and has two-phase refund vocabulary.
- The payment contract and deterministic fake distinguish refund pending/settled/failed, but current
  application wiring lacks the complete durable provider executor/reconciler specified by Feature 010.
- The worker already leases jobs with `SKIP LOCKED`; outbox facts are the live/notification seam.
- `feedback` and `risk` plugins are empty scaffolds. No review/reputation schema, routes, tools, or
  projections exist.

### Launch-critical gaps

- `lock_slot` does not select `start_at`/`end_at`; confirm and dispute do not check `end_at`.
- `crates/api/src/slots.rs` accepts a body-supplied buyer on the guest lane and dispatches route-specific
  plugin logic directly. That is preserved only as a failing migration control; it cannot be the Feature
  015 contract after Feature 011. Neither that body identity nor a mailbox/acquisition/payment/action
  continuation may authorize a post-purchase refusal; settlement account proof is not a session.
- Current dispute freezes money in `disputed` and requires unrestricted-style resolution semantics;
  that conflicts with controlling D76.
- Current status values have no append-only transition history, generation, cancellation,
  reschedule, access coordination, proof, partial/no-show classification, appeal, or recovery case.
- A ledger `Settle`/`Refund` intent is not provider success. The durable executor, webhooks,
  reconciliation, alternative-refund liability, and provider/domain/ledger break views are Feature 010.
- The escrow change present in the code
  inspection emits a `MoneyCommand::Refund` and stores
  `release_state='refunded'`, but no observed Feature 015 path dispatches `PaymentRail::refund`; copy can
  therefore imply movement from a ledger-shaped request. `p_auction.slot(capture_ref)` also lacks the
  required uniqueness proof, `ResolveBody.upheld` overloads decision polarity, and no escrow-specific
  notification delivery evidence exists. Delayed close also passes `auction.scheduled_close` into
  `slot_commitment`, so `end_at` and the response deadline can already be elapsed at provider-confirmed
  sale; legacy appeal timing can be shown after closure, appeal mail can target the wrong party and claim
  receipt early, and normal release/staff resolution can notify nobody. Each is a retained red migration
  control, not accepted truth. Only the existing serialized close/concurrency invariant is reusable.
- Public/private slot authorization is incomplete; existing code and tests have relied on unsafe
  anonymous slot reads. Feature 015 must consume Feature 011 ownership and concealment.
- Current seller statistics count `status='done'`; nothing reliably produces or verifies that state.
- Legal/refund drafts remain non-authoritative. D79 now owns the 2h/24h window, D76 owns the 72h
  appeal, and D78 deliberately leaves the automatic-suspension threshold unset.

## Architecture Approaches Considered

### Reciprocal Feature 011 handler boundary

Feature 011 owns dispatch, current authority, idempotency, audit, and the caller transaction; Feature 015
owns every post-win decision. The reciprocal contract is
`PostWinActionHandlerPort.handlePurchasedTimeAction`: exact purchased-time-action v1 input, caller-owned
open transaction, opaque already-held lock token, no nested commit/transaction/earlier lock acquisition,
and no network/provider I/O. The closed result contains only outcome code, decision id/version, ordered
immutable domain-event ids, and an optional Feature 010 payment-command id with exact `provider_outcome`
and `application_state`. Until both schema digests match, every binding returns
`feature_dependency_unavailable`; neither side may add a shadow writer.

### A. Extend `p_auction.slot` with more mutable columns

Rejected as the target. It is expedient but mixes scheduling, proof, money, appeal, and reviews into
one row; loses transition history; makes reschedules overwrite contractual facts; and increases the
chance that a current-state flag is mistaken for provider truth. Existing columns remain compatibility
projections during migration.

### B. A new standalone fulfilment service

Rejected. It violates self-host simplicity, adds distributed transactions, and has no need: current
Postgres/outbox/job/plugin boundaries can provide isolation and recovery. No new service was approved.

### C. Append-only plugin facts plus constrained projections (selected)

Selected. One purchased-time aggregate references the auction win; immutable generations preserve
schedule; append-only facts preserve lifecycle/proof/classification/appeal/review history; small
 projections serve current reads. Feature 011 owns dispatch/frozen authority, Feature 010 owns external
money and protected provider locators, and Feature 012 owns legal proof plus legal-change/successor
authority. The host transaction owns domain+ledger+outbox atomicity after a verified provider fact. This
respects plugin independence and makes rollback additive.

The final Feature 007/011 browser continuation seam is consumed, not copied: a purpose/path-separated
HttpOnly `ever-now-continuation-authority-v1` cookie authorizes a clean private status `GET` and an empty
same-origin resume `POST`. A raw 64-hex token plus request-binding-grant request body is a drift
failure. Neither continuation shape is legal-buyer authority for Feature 015 post-purchase actions.

## State and Concurrency Decision

Use orthogonal state rather than one combinatorial enum:

- schedule/lifecycle: current generation and derived eligibility;
- fulfilment: evidence/classification, possibly unresolved;
- economic decision: no decision, refusal-refund, silence/confirmed release, cancellation remedy;
- payment: Feature 010's independent internal `execution_state`/`provider_outcome_state`, API
  `state`/`provider_outcome`, `application_state`, and durable continuation (never collapsed into a Feature 015 state);
- appeal: absent/open/awaiting-staff/under-review/non-money outcome/expired, never a refund freeze;
- review: eligibility/draft/reveal/moderation/linkage weight.

One aggregate decision lock protects mutually exclusive economic branches. Single-shot effect identity
is `(purchased_time_id, generation, effect_class)` with server-issued generations. Idempotency also
binds the Feature 011-frozen canonical request/authority, Feature 012 authority, and Feature 010
correlations, so different requests cannot reuse keys. No public body may submit those frozen facts.
Database time is sampled after lock acquisition. Jobs and user actions call the same dispatcher.

## Fulfilment Proof Decision

Proof is an attestation that time/presence/access occurred, not a quality assessment.

Allowed contract categories are deliberately narrow: authenticated party attendance/availability
attestation, access-instruction delivery/acknowledgement, platform session/metre heartbeat, an approved
external time-occurrence attestation (not a payment-provider locator), and correction/disposition. Every fact is sourced and
may conflict. Elapsed time alone is eligibility, not proof. Uploaded work product, task descriptions,
deliverables, recordings/transcripts, and satisfaction are excluded.

Evidence sufficiency, clock tolerance, and monetary/reputation consequence remain OWN015-006. Partial
intervals can be represented, but D89 permanently forbids percentage allocation, unused-time refund,
and partial refund for MVP; OWN015-003 is retired rather than awaiting a formula.

## Cancellation and Reschedule Decision

Buyer cancellation uses strict `db_now < start_at`; seller cancellation/refusal initiates buyer
reimbursement. Buyer reimbursement never waits for seller clawback. A reschedule is a proposal and
bilateral acceptance producing a new immutable generation. Before that commit, Feature 012 alone
classifies the proposed legal change and returns the controlling package/manifest, receipt, and successor
snapshot. Feature 015 stores those returned refs and never generates a legal package or substitutes the
currently published one. Exact expiry/count/remedy is OWN015-004.

## Post-Slot Economic Decision

The one ruled decision table is:

| Time/actor | Allowed result |
|---|---|
| Before `end_at` | No post-slot answer/effect |
| `end_at <= db_now < D79 deadline`, legal buyer refuses | Immediate full-charge-including-fee Feature 010 `refund` sourced to the capture; count once; no staff/freeze |
| `db_now >= deadline`, no timely refusal | Release/settlement continuation exactly once |
| `refund_decision_at <= db_now < refund_decision_at + 72h`, legal seller contests | Staff appeal record; refund is unaffected |
| Open seller appeal | Append private free text and URL-as-given/timestamp link assertions, always unverified; no money effect |

“Immediate refund” means immediately initiate the approved durable provider refund; user-visible
`refunded` waits for authenticated provider confirmation plus Feature 010 application/ledger truth.
The deadline is exactly `end_at + 2h` below an eight-hour purchased duration and `end_at + 24h` at or
above eight hours, including 12-hour blocks. Checkout must state the exact selected window through
Feature 012 copy and finalization must bind the same policy digest. Confirmation-inside-window is
not independently ruled; it remains OWN015-001-gated rather than copied from current behavior.

The D78 appeal-evidence lane is separate from fulfilment evidence. D87 narrows it to private free text
and links: the server preserves every URL exactly as given plus submission time and presents it only
as the seller's unverified assertion. It never fetches, proxies, previews, uploads, stores, scans, hashes,
or verifies linked content. The URL/text record is append-only; until counsel decides, it is retained
for the dispute record lifetime with no separate purge promise. Under D109, files may be attached
through Feature 027 and are purged 180 days after resolution; text and links keep the interim rule. Counting and risk ingestion can build
now. D82 settles staff authority: evidence/rate read requires `staff.seller_evidence.review`; appeal ruling requires
`staff.escrow_appeal.rule` and also the evidence grant when the immutable decision context includes seller
evidence. Neither implies `staff.refund.issue`. Surfaces fail closed until Feature 011 implements those exact
grants/manifests. The suspension threshold is nullable and initially unset, so no automatic suspension runs.

Purchase finalization has a separate time invariant but not yet an approved shift policy. Under the aggregate
lock, sample `finalized_at` from PostgreSQL after the provider-confirmed fact is bound and compare it with the
concrete promised interval. Automatically using `max(source_start_at, finalized_at)` would silently change
D36's promise, so it is only one proposal, not a ruling. OWN015-008 must select: (A) shift only after exact
buyer/seller consent, notification, and Feature 012-returned authority; (B) fail and use an approved Feature
010 compensation/recovery path; or (C) a precisely bounded automatic shift with approved threshold,
disclosure, and legal authority. Until then, late finalization fails closed. Any completed generation must
have `end_at > finalized_at` and response deadline `> end_at`; before/at/after and delayed-close tests prevent
the response gate from opening or expiring at sale.

## Recovery and Provider/Ledger Truth

Consume Feature 010's owning shape without reproducing it:

1. commit immutable operation/continuation plus domain intent/job/outbox;
2. call/inspect provider after commit using the stable provider key;
3. apply authenticated provider fact, domain projection, balanced ledger, audit, and outbox atomically.

No transaction spans network I/O. The evidence ladder is explicit: domain decision recorded, Feature 010
operation requested, provider attempt dispatched, authenticated/re-read provider fact confirmed, then
domain/ledger application recorded. No earlier rung supports “money moved” copy. Webhooks are authenticated hints followed by provider re-read;
poll reconciliation covers absence/reordering. Ambiguity is a state, not a retryable generic error.
Breaks preserve both sides of a mismatch. Notification failure is independent of economic completion.
Feature 015 recovery views use at most one top-level payment operation id, exact safe state dimensions, and a boolean
that protected provider evidence exists. Provider object/reference/locator ids, raw provider responses,
and signatures stay in Feature 010. Expected/observed/resolution fields cannot repeat a second
operation identity. Recovery closure is a strict server-authored union backed by an
applied Feature 010 fact/compensation, a verified non-money action, or a verified no-mutation result.

## Reputation Decision

Review eligibility is keyed to one provider-confirmed paid purchased block, not minutes used. D89
forbids `pricing_mode`, metered settlement, proportional allocation, and unused-time refunds at MVP.
Two private submissions reveal together or under OWN015-005's deadline. A hidden review is never
included in assistant context, notifications, counters, or timing-distinct response bodies.

Narrow linkage inputs follow D57: shared payment instrument, verified identity, or operator account.
Same IP, device, or company domain may be risk evidence but is not conclusive. A linked sale pays
normally and has zero weight. Linkage correction is append-only and recomputes projections. D10
expungement changes public credit/frozen archives without deleting source facts.

Anti-retaliation beyond double-blind reveal, anti-sybil thresholds, rate limits, sanctions, strike
visibility, review scale, reply/edit rules, and weights remain approval gates. The spec does not import
another platform's double-blind review constants or draft legal numbers.

## Privacy and Legal Decision

Feature 012's exact package/manifest/receipt and purchased-time legal snapshot are mandatory correlations;
its immutable legal-change classification is mandatory for a successor generation. Connect Express
applicability/publication/acceptance authority is also imported. D77 separately makes facilitated
outward movement a permanent refusal; it is not an product/counsel gate that can drift open.
Proof, access/contact, hidden reviews, linkage, and appeal URL/text records are private, purpose-separated,
and exported only under approved access. Logs/metrics contain safe IDs/classes, not content.

Retention cannot be one blanket number: transaction/ledger, legal consent, access, fulfilment proof,
review source, moderation, linkage, and appeal each need purpose/jurisdiction/access/hold/destruction
rules from COUNSEL015-002. D78/D87's interim appeal URL/text treatment is dispute-record lifetime with
no separate purge promise until counsel decides. Evidence files (D109) are held sealed by Feature 027 and
purged 180 days after resolution. Legal drafts remain non-publishable
and cannot authorize active config.

## Accessibility and Surface Parity

The Feature 011 action manifests and frozen dispatch context drive web, REST, assistant, MCP, worker, and
admin within their declared surface allowlists. There is no generic remote action selector. HTML forms/server actions provide
the core no-JS path. Live updates are projections only. State is expressed in text, not color; all
deadlines use exact UTC plus localized display; countdowns are supplemental. Focus moves to outcome or
error; pending provider states announce status without trapping focus. Reduced-motion applies to live
timeline/reveal changes.

## Scale and Verification Decision

High-cardinality relations each get 100,000+ deterministic rows, not one aggregate corpus claim.
Distribution includes due-time clusters, skewed sellers/buyers, partial/conflicting proof, duplicate
operations, provider ambiguity, appeals, hidden/revealed/linked reviews, poison jobs, and historic
generations. Tests use real Postgres with controlled clocks/barriers, process kills, rolling replicas,
and statement/provider fault points. The protected real-provider lane executes a known-good Connect
Express capture-to-refund/provider/application/ledger/replay chain and a paired facilitated permanent-
refusal control. It has mutation controls, requires the Express legal gate and credentials, and fails—
never skips or remains pending—when selected. Report
plans and p50/p95/p99 rather than inventing thresholds.

## Rollout and Rollback Decision

Use additive expand/observe/enable:

1. add tables/constraints/read compatibility;
2. classify legacy rows as proved/unresolved without fabricating provider or fulfilment truth;
3. shadow decision/projection and compare without provider dispatch;
4. enable private lifecycle/access, then reschedule/cancel, then post-slot money, then reviews;
5. enable public aggregates only after linkage/moderation/recompute proof.

Rollback disables new action versions, job kinds, templates, and projections independently. It never
deletes facts or stops provider reconciliation for already-started obligations. Historic verification
and forward recovery remain operable from the newer worker/CLI even if public reads revert.

## Unresolved Items That Block Live Enablement

- OWN015-001 through OWN015-008 as narrowed by D76–D79; D79 values and D78 counting are not open.
- COUNSEL015-001 through COUNSEL015-003 and the corresponding Feature 012 signed packages.
- Feature 010 OQ-PR-02/03/05/07/13/14 where refund, seller recovery, finance authority, or pre-start
  transfer is involved.
- Feature 011 staff/action/delegation approval gates and Feature 009 seller/operator eligibility.
- Feature 012 GATE-006 exact Connect Express package/applicability plus remaining payout-launch controls. D77
  permanently refuses facilitated outward dispatch regardless of artifact.
- Measured baseline and approved SLOs; the spec supplies tests and reports, not arbitrary targets.
