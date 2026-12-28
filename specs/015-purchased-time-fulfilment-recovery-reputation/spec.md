# Feature Specification: Purchased-Time Fulfilment, Recovery, and Reputation

**Status**: Draft — reconciled against rulings D77–D100: FEATURE012-GATE-006 (D77) and FEATURE010-Q13 (D91/D92) are ruled, OWN015-003 stays retired by D89; OWN015-002/-006/-007 are partly ruled with thresholds deliberately unset (D78 §5, D96 §4); OWN015-001/-004/-005/-008 remain unruled; COUNSEL gates and FEATURE012-Q4 ride with counsel under D81. D91/D92/D96 §4/D97 §2 amendment notes sit beside the confirmed-facts list, FR016 and FR045
**D109**: dispute evidence files from buyers and sellers are allowed, and evidence **files** (only) are purged 180 days after resolution. Storage, sealing, admission and purge are specified once, in Feature 027 (`specs/027-uploads-media-storage/`), which is a Draft awaiting approval; nothing here is built. Seller appeal evidence files are specified first; buyer evidence files are **blocked** because no buyer evidence step or no-show claim flow exists (D76; OWN015-002). What "resolution" means for the 180 days, including appeals never decided, is **OPEN**.
**Input**: Roadmap purchased-time lifecycle and trust rows; rulings D3, D5, D10, D13, D16,
D25, D35, D40, D57, D64, D72, D74, D76–D79, D82, D87, D89; Features 002–005,
009–012; current auction, worker, payment, ledger, outbox, notification, feedback, and risk code.

## Scope and Authority

This feature owns what happens after a time purchase has a durable provider-confirmed win: the
immutable purchased-time lifecycle, access coordination, proof that time happened, cancellation,
reschedule, missed/no-show/partial delivery classification, the ruled post-slot release/refund/
appeal path, recovery from external and process failures, and transaction-gated reputation.

### Confirmed facts and rulings

- Ever Now sells time, not tasks, deliverables, quality, satisfaction, or outcomes (D16/D35/D40).
- A seller cancellation/refusal refunds the buyer and costs the seller a strike; a buyer may cancel
  free strictly before the slot starts and not at/after it (D25/D74).
- `end_at` is the post-slot eligibility boundary. Buyer silence past the applicable window
  auto-releases; an in-window buyer refusal initiates an immediate auto-refund without staff; a
  seller contest after that refund opens a 72-hour staff appeal. Neither appeal outcome moves money
  (D76).
- The refusal window is two hours after `end_at` for blocks shorter than eight hours and 24 hours for
  blocks at least eight hours long. A 12-hour block therefore has a 24-hour window. The selected
  value remains a versioned configuration snapshot and must be stated at checkout through the
  Feature 012 legal-copy path (D79).
- Refusal returns the full charge including the buyer fee and costs the buyer nothing. Every timely
  refusal contributes to a per-buyer rolling rate over completed purchases. Staff may view that rate
  and the risk plugin may consume it, but the suspension threshold starts unset and no automatic
  suspension may occur. A seller may submit private free text, links and evidence files to its appeal
  (D87; D109 item 4, under which D78 §3's "attach evidence" means files as well as links); Ever Now
  records each URL exactly as given with its submission timestamp and always labels it unverified, and
  never fetches, proxies, stores, scans, previews or verifies linked content. An uploaded file is the
  submitter's unverified assertion (D109 constraint 8), admitted, sealed and purged by Feature 027.
  Buyer evidence files stay blocked until a buyer evidence step or no-show claim flow is ruled. This
  evidence may inform staff/risk assessment but never money (D76, D97 §2). D82 settles staff authority with distinct capability
  grants: evidence read uses `staff.seller_evidence.review`, appeal ruling uses
  `staff.escrow_appeal.rule`, and evidence-consuming rulings require both; none implies refund authority.
  Staff surfaces remain unavailable only until the Feature 011 registry/grants implement that contract. The
  retained URL/free-text notice and policy remain blocked by counsel (D78/D87).
  - **Amendment (D96 §4; D97 §2)**: a SELLER-side refusal rate (refusals against settled sales, net of upheld appeals — distinct from the per-buyer rate above) drives automatic one-tier payout demotion, threshold unset at launch with the rate visible only; re-promotion is re-earned on D91's criteria counted after the demotion. An upheld appeal still moves no money.
- The purchased block is the unit of sale. Unused minutes never reduce the winning charge, there is
  no `pricing_mode`, and no partial refund or metered-settlement path may be enabled at MVP. Genuine
  per-minute settlement remains North Star work (D89).
- Stripe Connect Express is the only live outward-money rail. The facilitated implementation remains
  built but every outward-money call permanently refuses with an error that names the facilitated
  mode; D2's no-stored-value posture remains unchanged. Connect Express first-withdrawal KYC remains
  separately gated by the payout-launch controls (D77).
  - **Amendment (D91; D92)**: the payout-launch controls are closed — see FEATURE010-Q13 in the gates table; no tier releases money before the refusal window closes, so no seller clawback path exists.
- Two parties may review one another only after one paid billing block; reveal is double-blind or at
  a deadline; linked-party transactions earn no review or board weight (D5/D10/D57).
- External provider truth precedes any ledger fact claiming external movement; money operations,
  retries, webhooks, and reconciliation are Feature 010 responsibilities.
- Every page is live but money and trust writes remain idempotent HTTPS/action-dispatch requests;
  committed outbox facts drive live projections and notifications (D13/D64, Features 004/011).
- Feature 012 binds the exact legal package/receipt and post-slot disclosures accepted for a
  purchase and is the sole authority for legal-change classification and any successor package,
  receipt, or snapshot. Feature 011 binds acting principal, legal parties, delegation, caps,
  approvals, and staff capabilities.

### Proposed implementation, not a product ruling

- Add a fulfilment/reputation plugin pair behind core contracts and the shared action dispatcher;
  plugins propose effects and never call one another, the ledger, or a provider.
- Preserve immutable scheduled-window generations. A reschedule creates a successor generation and
  explicit bilateral acceptance rather than rewriting history.
- Store privacy-minimized typed proof and append-only lifecycle/reputation facts. Appeal evidence is
  private free text plus URL-as-given/timestamp records and, as a proposal awaiting approval with
  Feature 027, Feature 027 upload ids held **by value**; this feature adds no file table, no blob
  column and no storage or scanning adapter of its own, and there is no separate appeal-evidence plugin.
- Run due transitions through leased, restart-safe jobs that share aggregate locks with user actions.

### Open questions

| Gate | Required ruling; no active default is authorized | Ruling status |
|---|---|---|
| **OWN015-001** | Whether an explicit buyer confirmation action exists inside the ruled D79 refusal window and, if so, its exact consequence. D79 closes the refusal-window values. | **Still open — not ruled**: D76 c.1 and D79 describe silence-release and refusal only; no ruling adds or excludes an explicit buyer confirmation inside the window. |
| **OWN015-002** | Exact cancellation/no-show/partial-delivery/reschedule/review consequences, seller-strike visibility, and the future refusal-rate suspension threshold. D78 closes refusal cost, counting, staff visibility, risk input, and the initial unset/no-auto-suspension state. | **Partially resolved by D25, D74 §2.10, D78, D89, D96 §4 and D97 §2**: a seller cancellation/refusal costs a strike; buyer cancellation is free strictly before start; no partial refund exists; a seller-side refusal rate (net of upheld appeals) drives automatic one-tier payout demotion once a threshold is set. **Thresholds deliberately unset** (buyer suspension D78 §5; seller demotion D96 §4). **Still open — not ruled**: no-show/partial-delivery taxonomy, reschedule consequences, seller-strike visibility. |
| **OWN015-003 — retired by D89** | Closed, not an enablement gate: the block is the sale unit, unused time is never refunded, and no partial allocation formula may be introduced at MVP. | Retired by D89 — unchanged. |
| **OWN015-004** | Reschedule offer expiry, proposer limits, maximum moves, and whether a seller-proposed move gives the buyer a free exit beyond existing law. | **Still open — not ruled**. |
| **OWN015-005** | Review scale/fields, editability, reveal deadline, response rights, display timing, weighting, and moderation/appeal policy. | **Still open — not ruled**: D5/D10/D57 remain the only review law (transaction-gated, double-blind, linked-party exclusion). |
| **OWN015-006** | Which fulfilment proofs are sufficient for humans and agents and which missing/contradictory proofs may affect money or reputation. | **Partially resolved by D87 and D109**: proofs are links plus free text, recorded as given with submission time, and evidence files from buyers and sellers (D109 item 4); all are always unverified (D109 constraint 8) and never money-affecting. **Still open — not ruled**: which proofs are sufficient and which contradictions may affect reputation. |
| **OWN015-007** | Staff appeal non-money outcome taxonomy, decision capabilities, and any two-person control. D76/D78 forbid either appeal outcome from moving money; changing that requires a new ruling outside this gate. | **Partially resolved by D82, D97 §1–2 and D96 §4**: evidence read and appeal ruling are distinct capability scopes; scope holders need TOTP plus a shorter TTL; no outcome moves money; an upheld appeal is excluded from the seller's demotion rate. **Still open — not ruled**: the non-money outcome taxonomy and any two-person control. |
| **OWN015-008** | Late-finalization treatment for a concrete promised slot: (A) shift only after exact buyer/seller consent plus Feature 012 authority and notification, (B) fail and use an approved Feature 010 compensation/recovery path, or (C) allow an explicitly bounded automatic shift with exact threshold, disclosure, and legal authority. Until selected, late finalization fails closed. | **Still open — not ruled**. |
| **COUNSEL015-001** | Market/entity-specific cancellation, withdrawal, automatic refund/release, appeal, statutory-right, and disclosure text; interaction with Feature 012 packages. | **With counsel under D81** — substance: D79 window values, D89 no-unused-time refund, D93 non-refundable Activation SKU, D86 email disclosure. |
| **COUNSEL015-002** | Evidence classes, lawful bases, access, disclosure, retention, legal hold, erasure/pseudonymization, cross-border storage, and data-subject response. | **With counsel under D81** — substance: link and free-text evidence (D87) plus uploaded evidence files, which may contain call recordings and third-party personal data, with the ruled 180-day purge for files (D109 items 6 and 8; Privacy Policy counsel items 4 and 14); D78 §6 retention as a Privacy Policy sentence, which appeal text, links and the record keep as their interim rule; D85 moderation data path. |
| **COUNSEL015-003** | Seller clawback/receivable/future-offset authority, review/strike publication, defamation/fairness process, minors/age rules, and operator liability. | **With counsel under D81** — substance narrowed by D92 (no release before the refusal window closes, so no clawback/receivable/future-offset is needed) and D72 §2.2 (chargebacks are Ever Now P&L); review/strike publication, minors and operator liability remain counsel items. |
| **FEATURE012-GATE-006** | Imported blocking gate: Feature 012 must return the exact applicable, published, accepted legal package for the Connect Express rail before its outward-money lane launches. D77 permanently refuses facilitated outward calls; FEATURE012-GATE-006 cannot enable that mode. | **Resolved by D77** — unchanged. |
| **FEATURE012-Q4** | Imported blocking legal-publication/copy/privacy gate for the exact D79 checkout wording and appeal-evidence notice/retention. D79's window logic is ruled, but a paid launch cannot omit its checkout disclosure. | **With counsel under D81**: the checkout disclosure set is now D79 (window) + D86 (email) + D89 (no refund for unused time) + D93 (Activation SKU non-refundable); wording is counsel's. |
| **FEATURE011-D82-DEP** | Implementation dependency, not an open approval gate: Feature 011 must publish current grants/manifests for `appeal.staff_read@1` → `staff.seller_evidence.review` and `appeal.review@1` → unconditional `staff.escrow_appeal.rule` plus conditional `feature015_decision_context_includes_seller_evidence` → `staff.seller_evidence.review`. No boolean/role shortcut or refund scope is accepted. | Dependency — unchanged. |
| **FEATURE010-Q13** | Imported Connect Express commercial/KYC/test-readiness gate, including first-withdrawal account posture. D77 fixes the rail but does not close the payout-launch controls. | **Resolved by D91 and D92**: Express KYC is the tier-0 baseline; Ever Now funds the Stripe Identity check after the first SETTLED sale (tier 1); tier 2 is 5 clean settled sales, no disputes, 30-day-old account; Instant Payouts are free to the seller (Ever Now absorbs 1.5%); every guard is measured from refusal-window close (tier 0 +48–72 h, tier 1 +0–24 h, tier 2 +0) and "transfer at win" is withdrawn. |

No live route, worker, staff action, reputation weight, rail dispatch, or seed fixture may supply a
numeric value or policy consequence for an unresolved gate. Development must fail closed or run in
an explicit non-money shadow mode. A legal package for Connect Express cannot authorize the
facilitated mode, and the permanent D77 refusal is tested independently of configuration.

## User Scenarios and Testing

### User Story 1 — Both parties know the purchased window and how to meet (Priority: P1)

After provider-confirmed purchase finalization, buyer and seller receive one private, authoritative
slot view containing the immutable start/end, timezone rendering, counterparty access status, legal
disclosures, money status, and next allowed actions. Agents receive the same facts structurally.

**Independent Test**: Finalize one purchased block and verify browser, REST, assistant, and MCP views
resolve the same lifecycle generation and private fields while anonymous/cross-party reads cannot.

**Acceptance Scenarios**:

1. **Given** a provider-confirmed win, **when** finalization commits, **then** the slot, initial
   lifecycle fact, legal snapshot, money correlation, intro/access notification intents, and outbox
   facts commit together exactly once.
2. **Given** a future slot, **when** either party views it, **then** server-authored UTC instants and
   local display are unambiguous and the view never implies that the work or quality is guaranteed.
3. **Given** private access/contact data, **when** an unrelated principal or public stream requests
   it, **then** existence and content remain concealed while safe public reputation facts stay public.
4. **Given** a delegated agent, **when** it reads or acknowledges access, **then** the record names
   the actor, accountable operator, legal party, credential version, and authority decision.
5. **Given** auction close/finalization runs after the concrete promised start, **when** the provider-confirmed
   purchase fact is applied, **then** finalization fails closed until OWN015-008 selects consented shift,
   fail/compensate, or a bounded approved automatic shift; no path silently changes D36's promised datetime,
   and no completed generation may open with an elapsed `end_at` or response deadline.

### User Story 2 — Cancellation and reschedule preserve the purchased promise (Priority: P1)

Buyer and seller can cancel under ruled boundaries; either can propose a reschedule, but no move is
effective without the required counterparty authority and a new immutable generation.

**Independent Test**: Race cancellation, reschedule acceptance, slot start, provider work, and a
stale link against real Postgres; one allowed outcome survives and all money/provider effects match it.

**Acceptance Scenarios**:

1. **Given** database time is strictly before `start_at`, **when** the buyer cancels, **then** the
   approved full-refund operation is requested once; at or after `start_at`, the same action refuses
   without provider/domain/ledger side effects.
2. **Given** the seller cancels/refuses, **when** the action commits, **then** the buyer refund is
   initiated independently of seller recovery and only approved strike/reputation consequences apply.
3. **Given** a reschedule proposal, **when** the other legal party accepts under current authority,
   **then** a successor generation becomes current and both parties are notified; the original
   start/end, evidence, consent, and audit facts remain immutable.
4. **Given** a stale proposal, concurrent cancellation, revoked delegation, or now-ineligible legal
   package, **when** acceptance arrives, **then** it cannot move the slot or money.

### User Story 3 — The system records whether time happened without judging quality (Priority: P1)

During and after the purchased window, the system accepts typed, source-attributed evidence that the
time occurred. It never asks what work was performed, evaluates quality, or fabricates a conclusion
from mere elapsed time.

**Independent Test**: Exercise full attendance, buyer no-show, seller no-show, interrupted/partial
time, conflicting attestations, and agent heartbeat evidence without task/deliverable fields.

**Acceptance Scenarios**:

1. **Given** the slot reaches its boundaries, **when** due jobs run, **then** lifecycle eligibility
   advances by authoritative database time but elapsed time alone is not proof of fulfilment.
2. **Given** authenticated meter/heartbeat evidence, **when** it is submitted, **then** signature,
   sequence, subject, slot generation, timestamp bounds, and replay identity are verified.
3. **Given** human attendance/access attestations, **when** stored, **then** they are typed facts about
   presence/availability only; free text cannot become a hidden task brief or quality verdict.
4. **Given** partial or contradictory evidence, **when** classification is requested, **then** the
   system records `unresolved` or an approved class and performs no unapproved proportional refund,
   strike, or reputation penalty.

### User Story 4 — Post-slot money resolves automatically and exactly once (Priority: P1)

At `end_at` the buyer may answer only the ruled question: whether the purchased time was given. A
timely refusal initiates the approved refund immediately; silence at the deadline releases. The
seller may appeal only after the refund is durable.

**Independent Test**: With deterministic barriers, race refusal, confirmation, deadline release,
duplicate jobs, process restarts, provider callbacks, and seller appeal; prove one terminal economic
decision and provider/ledger truth through every crash point.

**Acceptance Scenarios**:

1. **Given** database time is before stored `end_at`, **when** confirm/refuse is attempted, **then**
   the request returns an eligibility problem and creates no decision or money operation.
2. **Given** `end_at <= db_now < response_deadline`, **when** the legal buyer refuses, **then** one
   refund operation is durably requested without staff and the slot never enters a frozen dispute.
3. **Given** no valid refusal and `db_now >= response_deadline`, **when** any worker claims the due
   action, **then** one release/settlement continuation wins and all duplicates are no-ops/replays.
4. **Given** buyer refusal and deadline release race, **then** one aggregate lock and immutable
   decision key make exactly one branch valid; provider and ledger cannot show both.
5. **Given** refund provider state is pending/ambiguous/failed, **then** UI and reputation remain
   truthful, reconciliation resumes the same operation, and `refunded` is not claimed early.
6. **Given** a seller contest after the refund decision, **then** one staff appeal may open without
   delaying, cancelling, mutating, or secretly reversing the buyer refund.
7. **Given** an anonymous/guest request, body-supplied buyer, mailbox or acquisition/payment/action
   continuation, receipt, or settlement-created account proof, **when** post-purchase refusal is attempted,
   **then** no source is treated as authority; only a current Feature 011 credential resolution bound to
   the immutable legal buyer may authorize the action.
8. **Given** a block shorter than eight hours or at least eight hours, **when** the immutable deadline
   is computed, **then** it is exactly `end_at + 2h` or `end_at + 24h` respectively, including 8h and
   12h boundary examples, and the same exact window was disclosed at checkout.
9. **Given** a timely buyer refusal, **when** the decision commits, **then** the full charge including
   buyer fee is reserved for one Feature 010 `refund` sourced to the capture, the refusal contributes
   once to the rolling completed-purchase rate, and no staff decision blocks dispatch.
10. **Given** the seller contests within 72 hours, **when** evidence is submitted, **then** the appeal
    reports an append-only status and unverified URL/text receipt without changing the refund; staff
    evidence read/ruling is available only through D82's exact current Feature 011 capability grants.

### User Story 5 — Failures recover without a second external effect (Priority: P1)

Operators can see whether access, lifecycle, refund, release, payout, notification, or review work is
pending, ambiguous, failed, or reconciled, and workers can safely continue it after restart.

**Independent Test**: Inject failure before/after each durable statement and provider call, kill API
and workers, reorder callbacks, roll replicas, and verify convergence under the same operation keys.

**Acceptance Scenarios**:

1. **Given** crash-before-call, success-before-local-commit, lost response, duplicate webhook, or
   missing webhook, **then** the same Feature 010 operation/provider key is inspected and never cloned.
2. **Given** a refund or release cannot be reconciled, **when** retry policy is exhausted or evidence
   conflicts, **then** a finance break opens; no guessed success, compensating money, or silent discard occurs.
3. **Given** notification delivery fails, **then** lifecycle/money remains committed and delivery
   retries by notification intent id; direct delivery is never inside the product transaction.
4. **Given** rollback to the prior binary, **then** new facts remain readable/ignored safely and no
   migration deletes, rewrites, or fabricates historical outcomes.

### User Story 6 — Reputation is transaction-gated, double-blind, and manipulation-aware (Priority: P1)

After an eligible completed paid billing block, each legal party may submit one review of the other.
Reviews remain concealed until mutual submission or the approved reveal deadline; linked parties
receive no weight; moderation and appeals preserve the original record.

**Independent Test**: Attempt drive-by, duplicate, early, retaliatory, linked-party, self-operated
agent, collusive, and concurrently revealed reviews against 100,000+ qualifying records.

**Acceptance Scenarios**:

1. **Given** an eligible paid billing block, **when** buyer and seller submit, **then** at most one
   review per direction exists and neither can see the other's content before reveal.
2. **Given** only one review by the approved deadline, **when** the reveal job runs, **then** that
   review follows the approved reveal policy and the silent party cannot retroactively retaliate.
3. **Given** linked payment instrument, verified identity, or operator relationship, **when** the
   transaction completes, **then** money remains unaffected but review/board weight is zero with an
   explainable, appealable reason; IP or company domain alone is never sufficient linkage.
4. **Given** moderation, removal, appeal, or wash-trade expungement, **then** public projections change
   by append-only disposition facts while historic review bytes and authority evidence remain auditable.
5. **Given** an agent participant, **then** the review displays the reviewed seller/buyer subject
   according to approved copy while audit preserves the accountable operator and actual initiator.

## Edge Cases

- `start_at`/`end_at` equality, leap seconds/timezone/DST display, database clock movement, delayed auction
  close after the source `scheduled_close`, and a reschedule accepted at the old boundary.
- Buyer cancellation and seller cancellation racing one another, slot start, provider transfer,
  payout, no-show report, account deletion, or moderation suspension.
- Slot proof arrives duplicated, out of order, with sequence gaps, for a superseded generation, from
  a revoked credential, outside clock tolerance, or after retention expiry.
- Partial delivery is one missing interval, multiple gaps, early end, intermittent agent heartbeat,
  or incompatible party accounts; no arithmetic policy is inferred.
- Refusal arrives exactly at `end_at`, immediately before/at/after the response deadline, while the
  job lease is held, or after a provider refund succeeded but local application was lost.
- Appeal arrives before refund request, while refund is pending, after refund settlement, twice, or
  from an agent lacking seller-contest scope.
- Review submit and reveal race; one party edits/retracts; linkage is discovered after reveal;
  moderation redacts content while aggregate counters update; a review author is erased/renamed.
- One provider reports success and later reversal; provider debits twice; seller payout already left;
  card refund fails; Feature 010 alternative-refund and break paths remain authoritative.
- More than 100,000 due slots/reviews/evidence rows, midnight spikes, 32+ workers, replica loss,
  poison rows, and repeated lease expiry must not starve older work or exceed ledger capacity.

## Functional Requirements

### Boundaries and immutable purchased-time facts

- **FR001**: The system MUST implement fulfilment and reputation as plugins behind core contracts; no plugin may depend on another plugin or call a provider, ledger, or notification adapter directly.
- **FR002**: Every web, REST, assistant, MCP, worker, and admin mutation MUST execute through Feature 011's typed dispatcher with fixed action/version and its server-resolved, transaction-frozen principal, subject, legal parties, accountable operator, credential/delegation/capability, Feature 012 authority, idempotency, and correlation context. No generic caller-selected action endpoint exists, and no adapter or request body may supply or override that context. For every post-purchase party action, body identity, anonymous/guest state, mailbox possession, receipt/account proof, and identity/payment/action continuation tokens are inputs at most and MUST NOT authorize; the dispatcher MUST resolve a current human session, API credential, or delegated credential to the immutable legal party.
- **FR003**: Purchased-time finalization MUST consume a provider-confirmed Feature 010 fact with a unique capture/operation binding and the exact Feature 012 purchase snapshot/package/manifest/receipt authority, then atomically create the slot generation, lifecycle origin fact, immutable correlations, audit, notification intents, and transactional outbox facts. Migration MUST enforce a unique non-null legacy `p_auction.slot(capture_ref)` before it can authorize finalization. Payment settlement may create the account and proof under Features 007/010/012 but MUST NOT mint a browser session; a newly created account may act only after Feature 007's still-live explicit magic-link verification mints a current session.
- **FR004**: One purchased block MUST have a stable `purchased_time_id`; scheduled changes MUST create monotonically numbered immutable generations rather than update prior start/end facts.
- **FR005**: Each generation MUST store server-authored UTC source and effective `start_at`/`end_at`, duration, provider-confirmed finalization database time, seller/buyer identities, seller subject, accountable operators where applicable, market, currency, purchase/operation references, and controlling policy versions. The system MUST NOT silently replace the concrete D36-promised datetime with `max(source_start_at, finalized_at)`. When `finalized_at > source_start_at`, OWN015-008 MUST select exactly one signed treatment: consented shift preserving duration with Feature 012-returned authority and notification; fail plus approved Feature 010 compensation/recovery; or an explicitly bounded, disclosed, legally authorized automatic shift. Until then, late finalization fails closed.
- **FR006**: `end_at` MUST be the post-slot response eligibility boundary. The immutable response-policy snapshot MUST apply D79 exactly: two hours after `end_at` when purchased duration is less than eight hours and 24 hours after `end_at` when duration is at least eight hours. The snapshot and exact human-readable window MUST be bound at checkout through Feature 012 authority, never derived from current configuration, a currently published package, client time, or finalization time. A completed generation MUST have `end_at > finalized_at` and `response_deadline > end_at`; missing/inconsistent authority, copy, or an already-open/expired interval fails closed and enters the selected late-finalization recovery treatment rather than publishing the slot.
- **FR007**: Every boundary decision MUST lock the aggregate, sample database time after the lock, and define equality explicitly: finalization compares that post-lock time to the promised source window and applies only the signed OWN015-008 treatment; buyer pre-start cancellation is allowed only while `db_now < start_at`; response begins at `end_at`; silence release is eligible at `db_now >= response_deadline`.
- **FR008**: Public projections MUST exclude buyer identity, private contact/access, proof, legal receipt, provider references, raw linkage, appeal evidence, moderation evidence, and private review drafts.
- **FR009**: Authorized browser, REST, assistant, and MCP reads MUST derive from one contract and return the same lifecycle generation, allowed actions, money status, policy refs, evidence summaries, and truthful as-of metadata. `allowed_actions` and displayed deadlines MUST be recomputed from post-lock authoritative state/time and MUST omit expired refusal, confirmation, or appeal actions rather than emit a stale action/deadline after closure.
- **FR010**: Anonymous/cross-party reads and error precedence MUST not provide a purchased-slot, review-author, operator, linkage, or appeal existence oracle.

### Access, lifecycle, cancellation, and reschedule

- **FR011**: The system MUST represent lifecycle with append-only facts and a constrained projection covering at least scheduled, active-eligible, ended-eligible, moved, cancelled-by-buyer, cancelled-by-seller, and recovery-attention without conflating lifecycle with money state.
- **FR012**: Time passing MAY make a transition eligible but MUST NOT alone prove attendance, fulfilment, provider settlement, review eligibility, or quality.
- **FR013**: Private access/contact instructions MUST be purpose-limited to the purchased block, encrypted or referenced through approved storage, access-logged, change-versioned, and visible only to authorized parties/operators.
  - **Amendment (D86)**: "private access/contact instructions" includes the ruled exchange — the buyer's e-mail is revealed to the seller at settlement (the D25 pre-slot window, not at release), a basic Ever Now relay exists for either side and is the auditable channel that dispute-related contact should be steered to (D86 c.5), and the buyer's handle is shown when present (absent handle = a real state, D86 c.6). The disclosure is stated at checkout before payment (D86 c.2) and the raw account ULID is never user-visible (D86 c.1).
- **FR014**: Access acknowledgement and delivery status MUST be separate from proof that the seller attended or gave time.
- **FR015**: Buyer cancellation MUST request the approved full-refund operation exactly once only while post-lock DB time is before the current generation's `start_at`; at/after start it MUST make no provider/domain/ledger/outbox effect beyond safe audit.
- **FR016**: Seller cancellation/refusal MUST initiate the approved buyer reimbursement independently of seller recovery and record only the strike/reputation consequence approved under OWN015-002/COUNSEL015-003.
  - **Amendment (D96 §4)**: beyond the strike, a seller's refused-slot rate feeds automatic one-tier payout demotion once a threshold is configured; the threshold ships unset (no automatic demotion, rate visible only).
- **FR017**: Cancellation, provider transfer/payout, account deletion, moderation removal, and slot start races MUST serialize to one economically valid outcome without making buyer reimbursement depend on clawback success.
- **FR018**: A reschedule proposal MUST bind original generation, proposed start/end, Feature 011-frozen proposer legal party/actor/authority, reason code, policy version, expiry gate, and idempotency fingerprint; the public request MUST NOT accept those authority fields.
- **FR019**: A reschedule MUST become effective only after required counterparty acceptance and Feature 012 has durably classified the legal change. Feature 015 MUST consume Feature 012's returned classification, controlling package/manifest, receipt, and successor snapshot; it MUST NOT generate a package or substitute the current package. Acceptance then creates one successor generation, preserves the prior generation/disclosures, and atomically replaces due-job eligibility.
- **FR020**: Stale, expired, superseded, unauthorized, self-approved agent, or post-cancellation reschedule actions MUST fail with no slot or money change.
- **FR021**: Every effective cancellation or reschedule MUST enqueue server-authored notifications to both legal parties and accountable operators, with old/new times and money consequence but no sensitive proof.

### Fulfilment evidence and classification

- **FR022**: Evidence MUST describe whether time/access/presence occurred; schemas and UI MUST reject task briefs, deliverable definitions, satisfaction/quality ratings in the fulfilment gate, and uploaded work product.
- **FR023**: Every stored evidence item MUST bind purchased time/generation, evidence kind/schema version, source principal/subject/operator, capture time, claimed interval, idempotency, integrity digest, privacy class, and policy version; Feature 011 and the server derive the source/provenance and counsel-approved retention fields, and callers cannot submit them.
- **FR024**: Agent/meter evidence MUST verify approved signatures/credentials, monotonic sequence, bounded timestamp rules, slot/generation subject, replay identity, and source revocation state without treating a heartbeat as proof of useful work.
- **FR025**: Human attestations MUST be authenticated, typed, separately attributable, and incapable of overwriting counterparty or machine evidence.
- **FR026**: Contradictory, incomplete, late, missing, or partial evidence MUST remain visible as such and MUST NOT trigger an invented refund, release, strike, review weight, or quality conclusion.
- **FR027**: Full attendance, buyer no-show, seller no-show, partial delivery, bilateral cancellation, and unresolved MUST be distinct classifications whose sufficiency and consequence are versioned behind OWN015-002/003/006.
- **FR028**: The system MUST preserve interval-level occurrence evidence without deriving a money fraction. D89 permanently closes OWN015-003 for MVP: partial use or partial delivery never prorates the winning charge, never creates a partial refund, and never changes that the purchased block is the sale unit.
- **FR029**: A buyer no-show MUST not penalize the seller or create a refund merely because buyer access/attendance evidence is absent; exact consequence remains governed by approved policy.
- **FR030**: A seller no-show/refusal remedy MUST remain non-delivery-only and MUST never become dissatisfaction, revision, outcome, or quality adjudication.
- **FR031**: Evidence access, export, correction annotation, retention, legal hold, pseudonymization, and destruction MUST follow COUNSEL015-002; no production retention number may be inferred from drafts.
  - **Note (D109)**: the 180-day purge of dispute evidence files is a ruling, not a draft number (D109 item 6); counsel still reviews it (item 8). It does not apply to FR022–FR030 fulfilment evidence, and no other period is inferred from it.

### Post-slot release, refund, appeal, and provider truth

- **FR032**: The buyer confirmation/refusal control MUST be unavailable before `end_at` and ask only whether the purchased time was given using the approved Feature 012 versioned copy.
- **FR033**: A valid legal-buyer refusal received when `end_at <= db_now < response_deadline` MUST atomically create one immutable `buyer_refusal_refund` decision and one Feature 010 operation of kind `refund`, correlated through its immutable `primary_source_operation_id` and exact source allocation to the purchase capture, for the full charge including buyer fee and with no fee/forfeiture to the buyer. It proceeds without staff consultation. Validity requires a current Feature 011 credential resolution to the stored legal buyer; a request-body buyer or any acquisition/payment/action continuation MUST fail before eligibility or existence disclosure and create no effect.
- **FR034**: The normal refusal path MUST NOT create or preserve a frozen/manual-dispute state; any compatibility `disputed` value MUST migrate/reconcile under an explicit safe plan.
- **FR035**: When `db_now >= response_deadline` and no timely refusal won the lock, a due internal action MUST atomically create one `silence_release` decision and the appropriate internal settle/external transfer continuation.
- **FR036**: Buyer confirmation MAY select release only inside the response window if approved; its exact availability/consequence MUST remain disabled until OWN015-001/002 rather than inferred from current code.
- **FR037**: Refusal, confirmation, silence release, cancellation, no-show remedy, refund callbacks, and payout scheduling MUST share single-shot aggregate/economic-effect keys so mutually exclusive branches cannot both commit.
- **FR038**: Every provider effect MUST use Feature 010's durable operation, exact operation kind and primary-source correlation, stable provider idempotency key, verified provider fact, source allocation, reimbursement budget, webhook re-read, pull reconciliation, and break workflow. Connect Express outward dispatch additionally requires Feature 012's exact applicable/published/accepted legal-package authority for that rail plus all payout-launch gates. The facilitated implementation MUST permanently refuse every outward-money call before provider I/O with the non-retryable safe code `facilitated_outward_money_permanently_refused`; no flag, Feature 012 package, caller, worker, or staff capability may bypass D77.
- **FR039**: Feature 015 MUST project, without owning or collapsing, Feature 010's orthogonal internal `execution_state`/API `state`, internal `provider_outcome_state`/API `provider_outcome`, `application_state`, and durable `continuation_id`. Decision recorded, operation requested, first provider dispatch attempted, provider fact confirmed, and application recorded MUST have separate evidence; human copy MUST never say money moved, refunded, paid, or released from a recorded/requested/dispatched state alone.
- **FR040**: The ledger MUST post each verified external fact once with rail, platform entity, currency, operation/fact version, source capture, legal/purchased-time correlations, and balanced append-only entries; internal settle MUST not masquerade as a provider movement.
- **FR041**: Provider terminal refund failure MUST preserve the buyer obligation and use only Feature 010's approved alternative-refund path; it MUST not restore seller earnings or close the case by inference.
- **FR042**: Seller recovery, transfer reversal, future offset, receivable, or Ever Now loss MUST be separate from buyer reimbursement and disabled where Feature 010/COUNSEL015-003 authority is unresolved.
- **FR043**: Seller contest MUST be accepted only after the buyer-refusal refund decision is durable and while `db_now < refund_decision_at + 72h`; it MUST create one append-only staff appeal and cannot delay, cancel, mutate, or reverse the refund. Equality at the 72-hour boundary is expired. The server MUST not publish `appeal_until` or an allowed appeal after closure/expiry.
- **FR044**: D82 settles staff authority with exact Feature 011 capability grants, never a staff boolean/role shortcut. `appeal.staff_read@1` MUST require only current `staff.seller_evidence.review`; `appeal.review@1` MUST require unconditional `staff.escrow_appeal.rule`, plus current `staff.seller_evidence.review` iff Feature 015's immutable `feature015_decision_context_includes_seller_evidence` is true. Every attempted and successful grant resolution/read/rule is admin-only and durably audited with principal, action/version, resource target, grant id/version, decision-context digest, outcome, and database time. Neither capability implies `staff.refund.issue`. Review uses the closed discriminated decision (`appeal_rejected|appeal_upheld_non_money|risk_review_required`), never legacy `upheld`, and no outcome may create, dispatch, compensate, reverse, or apply a Feature 010 money operation.
- **FR045**: Every timely refusal MUST count exactly once in a per-buyer rolling rate whose denominator is completed purchases in the same versioned window. The rate and its basis/as-of time are staff-visible and an input to the risk plugin. The suspension threshold MUST be nullable/unset initially; an unset threshold MUST make automatic suspension impossible. No other refusal, appeal, no-show, strike, or velocity sanction may be inferred under OWN015-002.
  - **Amendment (D96 §4; D97 §2)**: a separate seller-side rate MUST also exist — refusals against that seller's settled sales, net of upheld appeals, with its own window and denominator — as the input to automatic one-tier payout demotion; like this buyer-side threshold it starts unset and an unset threshold makes demotion impossible.

### Recovery, notification, and observability

- **FR046**: Every external or due transition MUST use a Feature 010 payment operation or Feature 011 durable continuation as applicable, with canonical request fingerprint, stable generation/effect key, next-attempt time, bounded lease, attempt history, and safe result. Feature 015 owns only its lifecycle/economic decision reference and MUST NOT reproduce either owning state machine.
- **FR047**: Workers MUST claim work with database leases and `FOR UPDATE SKIP LOCKED`, recover expired leases, avoid holding database transactions over network I/O, and preserve fairness across old/new and poison work.
- **FR048**: Crash-before-call, success-before-local-commit, commit-before-response, callback-before-binding, duplicate/reordered callback, missing callback, and process/replica restart MUST converge by inspection/reconciliation to one provider/domain/ledger/outbox result.
- **FR049**: Permanent, declined, retryable, ambiguous, and break-required outcomes MUST be distinct; retries MUST be bounded/configured and MUST never convert uncertainty to success.
- **FR050**: A finance/operations recovery response MUST use one top-level Feature 010 `payment_operation_id` (nullable for non-money cases), never repeat or conflict with that identity in expected/observed/resolution fields, and show only sanitized correlations, exact Feature 010 execution/provider-outcome/application dimensions, expected vs domain/ledger state, age, bounded attempts/diagnostics, next action, and authorization needed. List responses MUST be cursor-bounded to at most 100 rows with `as_of` and opaque `next_cursor`. Provider object/reference/locator/fact ids, secrets, raw evidence, contact data, and payloads remain protected Feature 010 evidence only.
- **FR051**: Every lifecycle, money, review, and appeal transition—including `escrow.refusal_recorded`, `escrow.refund_requested`, `escrow.refund_provider_confirmed`, `escrow.refund_applied`, `escrow.release_requested`, `escrow.release_provider_confirmed`, `escrow.release_applied`, `escrow.appeal_opened`, `escrow.appeal_evidence_attached`, `escrow.appeal_decided`, normal silence release, and compatibility staff resolution—MUST originate the applicable transactional outbox notification intents. Delivery providers run only after commit and retry by notification-intent id. Intent recorded, queued, provider accepted, delivered, bounced/failed, and exhausted are distinct append-only evidence; queued/accepted is never delivered and no transition may omit delivery evidence.
- **FR052**: Notifications MUST state exact purchased window, action/outcome, truthful decision/request/dispatch/provider-confirmed/application money stage, next step/deadline policy, and support/appeal path, and MUST reach accountable operators for agent activity. Audience MUST be server-derived from immutable legal parties and event type—not body identity; an appeal outcome MUST reach the appealing legal seller, and buyer-facing copy MUST never say a requested refund reached the buyer before verified provider confirmation/application. No escrow copy may say money moved before verified provider confirmation.
- **FR053**: Notification preference policy MUST not suppress approved critical money, security, cancellation, access-change, refusal/refund, or appeal notices; exact critical classification remains versioned.
- **FR054**: Metrics/traces/audit MUST correlate purchased time, generation, action, payment operation, a privacy-safe provider-evidence-available marker, ledger entry, outbox, notification, review, and appeal using safe identifiers and MUST exclude provider object/reference/locator ids, raw contact/evidence/review drafts, legal receipt bytes, and secrets.
- **FR055**: Alerts MUST cover overdue lifecycle jobs, lease churn, operation ambiguity age, provider/domain/ledger breaks, refund/release conflicts, stuck notification intents, reveal backlog, linkage/reputation recompute lag, and poison rows without inventing policy thresholds.

### Reputation, reviews, manipulation, and parity

- **FR056**: Review eligibility MUST require the two legal parties to one provider-confirmed paid billing block and an approved completion/economic state; drive-by, pre-slot, unpaid, cancelled, reversed, and wrong-party review writes MUST fail.
- **FR057**: One purchased billing block MUST permit at most one review in each direction, regardless of minutes used, reschedules, retries, aliases, surfaces, or credential rotation.
- **FR058**: A review submission MUST bind author legal party/actor/operator, subject, purchased block, direction, slot tag snapshot, schema/policy versions, canonical content digest, idempotency, and moderation state.
- **FR059**: Reviews MUST remain mutually concealed until both are submitted or an OWN015-005-approved deadline/outcome occurs; no response, notification preview, API field, assistant context, or timing side channel may reveal hidden content.
- **FR060**: Review edits/retractions, seller responses, reveal timing, rating dimensions, text limits, aggregate weighting, and display order MUST remain unavailable until OWN015-005 approves them.
- **FR061**: Linkage based on shared payment instrument, verified identity, or operator relationship MUST yield zero review/board weight without changing money; IP, device, or company domain alone MUST NOT conclusively link parties.
- **FR062**: Linkage decisions MUST be versioned, explainable to affected parties, appealable, and reversible by append-only correction; restoring credit MUST be auditable and recompute projections idempotently.
- **FR063**: Proven wash-trade disposition MUST expunge public/aggregate credit including frozen archives while retaining fees only under approved D10/D74 legal authority; original facts MUST remain auditable.
- **FR064**: Anti-retaliation protection MUST include double-blind storage/reveal and authorization boundaries; additional thresholds, cooling periods, sanctions, or suppression MUST remain behind OWN015-002/005.
- **FR065**: Moderation MUST treat review content as user content under approved policy, preserve original/digest/disposition evidence, and distinguish content removal from transaction, money, and fulfilment truth.
- **FR066**: Public aggregates MUST expose their basis/as-of time, exclude zero-weight/reversed/cancelled outcomes according to approved rules, update through idempotent projections, and degrade honestly when live streams are unavailable.
- **FR067**: Browser, REST, assistant, MCP, worker, and admin MUST use the same Feature 011 action manifests and stable reason codes for their permitted access, cancel, reschedule, evidence, post-slot response, appeal, recovery, and review operations; the OpenAPI overlay MUST enumerate every owned public/admin operation with a closed submit schema, and no surface adapter may widen authority or semantics. Feature 015 MUST publish reciprocal `PostWinActionHandlerPort.handlePurchasedTimeAction` using exact purchased-time-action v1 input, the caller-owned open transaction plus opaque lock token, no nested commit/transaction/earlier lock/network I/O, and the closed result schema containing only decision/event and optional exact Feature 010 command references. Absence or digest drift returns `feature_dependency_unavailable`; Feature 011 MUST NOT implement a shadow lifecycle writer.
- **FR068**: Assistant prose or conversation history MUST never become evidence, consent, review, cancellation, refund, appeal, or authority; money/appeal/review writes require explicit typed actions and any Feature 011 approval.
- **FR069**: Agent credentials MUST not self-widen, self-approve, review on both sides of one operator-linked transaction for weight, or exercise buyer/seller rights without the exact delegated scope/target/cap/legal package.
- **FR070**: Every interactive surface MUST satisfy WCAG 2.2 AA, keyboard/focus/error/status semantics, screen-reader labels, 200%/400% zoom/reflow, no color-only state, timezone clarity, reduced motion, and no-JS/server fallback for core actions.

### Scale, rollout, rollback, and historical verification

- **FR071**: Deterministic seed tooling MUST create at least 100,000 qualifying rows for each high-cardinality lifecycle, evidence, operation, notification, review, linkage, appeal, audit, and projection relation, including boundary/race/failure distributions.
- **FR072**: Real-Postgres tests MUST cover query plans, lock contention, heap/index growth, memory, job fairness, replica/restart behavior, ledger serialization, and p50/p95/p99 latency/throughput at the deterministic scale; target numbers require measured baselines/approval.
- **FR073**: Concurrency and fault tests MUST use deterministic barriers and statement/provider fault injection for same/different actions, all boundary equalities, duplicate keys, mutually exclusive terminal decisions, provider ambiguity, callback reorder, worker loss, review reveal, linkage recompute, and rolling replica changes.
- **FR074**: Rollout MUST be additive and staged: migrate/read-compatible facts, enforce a unique legacy capture binding, backfill a deterministic legacy classification without fabricated truth, shadow lifecycle decisions with provider dispatch disabled, reconcile history, canary selected non-money paths, then separately enable Connect Express money and reputation lanes after all gates and rollback rehearsal pass. The facilitated implementation stays built and permanently refusing; it has no launch canary or approval path under D77.
- **FR075**: Rollback MUST disable new dispatch/jobs/projections without deleting facts, preserve provider reconciliation and buyer obligations, keep old readers safe, permit forward recovery, and provide an offline verifier that reconstructs historic lifecycle, authority, legal package, provider, ledger, notification, review, linkage, and appeal chains with deterministic reason codes.
- **FR076**: Feature 011 action registration MUST classify `purchased_time.finalize`, `slot.start_eligible`, `slot.end_eligible`, and `slot.release_due` as worker-only/internal-capability actions; `appeal.review` and `recovery.resolve` as admin-only/staff-capability actions; and party cancel, reschedule, evidence, refusal, appeal, appeal-evidence, and review writes by their exact legal-buyer/legal-seller role. Schema and conformance tests MUST reject anonymous principals, wrong credential/surface/role, external invocation of worker/admin actions, and continuation-derived post-purchase authority.
- **FR077**: A legal seller MAY submit bounded private free text, HTTP(S) links and evidence files (D109 item 4) to its open 72-hour appeal through `appeal.evidence_submit@1`. The server MUST freeze Feature 011 provenance, preserve every URL exactly as given with the server submission timestamp, mark the entire assertion and every link `unverified`, store an integrity digest/privacy class, append rather than overwrite, and return only a receipt/status summary. Proposal, awaiting approval with Feature 027: a submission MAY carry `upload_ids`, opaque ids of files the same seller uploaded to the same open appeal through Feature 027 from a console session; the stored record keeps each id with its admitted kind and byte length, by value, marked `unverified`. The request and stored record MUST reject any client-supplied storage key, bucket, URL, presigned URL, base64 or encrypted body, media envelope, fetched metadata or scan claim (`contracts/examples/appeal-evidence-invalid-upload.json`). Ever Now MUST NOT fetch, proxy, preview, store, scan, hash, or verify linked content. If an authorized surface makes a link clickable, it MUST use safe external-link isolation with no referrer and must never embed the target. Evidence MUST NOT itself change refund, release, ledger, or provider state.
  - **Note (D109)**: the same file rules extend to buyers only once a buyer evidence step or no-show claim flow is ruled; none exists.
- **FR078**: Appeal evidence access and retention MUST follow COUNSEL015-002. Until that gate closes, evidence MUST remain private to the submitting seller and accounts authorized by a D82 capability, and free text, links and the appeal record MUST be retained for the life of the dispute record with no independent purge deadline (D109 amends D78 §6; an open question). Each submission accepts at most 65,536 text characters and 32 links, and one appeal accepts at most 100 append-only submissions; the 101st or a concurrently losing 101st write MUST fail with stable `appeal_evidence_limit_reached` and no partial record. Evidence/rate reads require current `staff.seller_evidence.review`; appeal ruling requires current `staff.escrow_appeal.rule` and conditionally the evidence grant exactly as FR044 states. Capture, counting, and risk ingestion do not depend on a staff grant.
  - **Note (D109)**: evidence files, from either party, are purged automatically 180 days after the dispute is resolved (D109 item 6), and a user's own delete, account deletion included, does not remove a file before that date (reading, same item). Every evidence file therefore carries a retention hold until its purge date (Feature 027 FR-020, FR-021). **OPEN**: which event is "resolution" (proposal: the staff ruling time) and when an appeal nobody decides is purged; until the answers, no file has a purge date and the file route does not mount. Proposal: at most 10 evidence files per appeal, images only at launch, 5 MB each; an eleventh file, including one from a concurrent write that loses the race, fails with `appeal_evidence_file_limit_reached` and no partial record.
- **FR079**: The checkout contract MUST expose the exact D79 window text and immutable `response_window_seconds`/policy version before payment authorization. Feature 015 finalization MUST verify that the settled purchase snapshot contains the same selected branch; mismatch opens recovery and creates no slot.
- **FR080**: Seller and staff appeal reads MUST expose one append-only status (`open|awaiting_staff_authority|under_review|appeal_rejected|appeal_upheld_non_money|risk_review_required|expired`) with truthful `as_of`, `appeal_until`, evidence-receipt count, and decision time. Seller reads MUST expose receipts only and omit buyer refusal-rate data and private evidence bytes. A successful staff read under current `staff.seller_evidence.review` MUST return the actual stored private free text and URL-as-given/server-timestamp pairs, all marked `unverified`, with `Cache-Control: private, no-store`; it MUST expose no fetched, embedded, or previewed target content. Public and cross-party reads remain non-oracular.
  - **Amendment (D109)**: seller reads MAY also show a file-receipt count; staff reads under current `staff.seller_evidence.review` MAY also return each evidence file through Feature 027's audited, `private, no-store` read, labelled an unverified seller assertion. A session holding only `staff.escrow_appeal.rule` learns nothing about files, including their count (D82). Linked targets are still never fetched, embedded or previewed.
- **FR081**: The protected real-rail acceptance lane MUST execute a known-good Connect Express capture-to-refund chain from the immutable source capture through `PaymentRail::refund`, provider confirmation, Feature 010 application/ledger posting, webhook loss/replay, and exact idempotent replay. A paired facilitated-mode test MUST attempt the same outward call and receive `facilitated_outward_money_permanently_refused` with zero provider request/ledger/outbox money-moved evidence. Missing credentials, selected lane, legal authority, fixture cleanup, or any skipped/pending test MUST fail the lane.
- **FR082**: A refund decision is only `recorded` until its Feature 010 operation exists, `requested` when durably created, `dispatched` only after an owning attempt record, `provider_confirmed` only after authenticated re-read provider success, and `applied` only after Feature 010 application plus balanced ledger fact. APIs, notifications, audit, and UI MUST preserve those stages and may use `refunded`/money-moved copy only at provider-confirmed-and-applied truth.

## Success Criteria

- **SC001**: Controlled-clock tests immediately before/at/after `start_at`, `end_at`, and response deadline produce only the ruled eligible outcomes with zero early external/domain/ledger effects.
- **SC002**: Thirty-two concurrent refusal/release/cancel/reschedule/provider/review races converge to one valid terminal aggregate/economic effect and exact replays return the stored result.
- **SC003**: Every external money status displayed to users is reconstructible from one Feature 010 operation's exact execution state, provider outcome, application state, continuation, verified provider fact, and balanced idempotent ledger application; no collapsed Feature 015 status or ambiguous state reads as success.
- **SC004**: Crash/fault tests at every pre-call/post-call/pre-commit/post-commit boundary recover without a duplicate provider operation, slot generation, refund/release, ledger entry, outbox fact, appeal, or review.
- **SC005**: Full/no-show/partial/conflicting proof tests store only time/access/presence facts and no task, deliverable, satisfaction, quality, or unapproved money conclusion.
- **SC006**: Buyer reimbursement completes independently of seller recovery in every cancellation/refusal/no-show path approved for launch, with failure retaining a visible buyer obligation and recovery continuation.
- **SC007**: Seller contest creates one appeal only after refund decision, never delays/reverses refund, and every staff review outcome creates zero money operations under D76/D78.
- **SC008**: Review tests prove transaction gating, one pair per billing block, double-blind concealment, approved reveal, no side-channel disclosure, zero linked-party weight, and append-only correction.
- **SC009**: Public/private authorization tests expose no contact, evidence, review draft, linkage, operator, legal receipt, provider, or appeal data to anonymous/wrong-party callers or public streams.
- **SC010**: Browser, REST, assistant, MCP, worker, and admin golden fixtures use the same Feature 011 dispatch manifests, frozen authority/legal context, permitted action versions, Feature 010 money fields, stable problems, and idempotent outcomes; external surfaces cannot invoke worker/admin-only actions.
- **SC011**: WCAG 2.2 AA and manual keyboard/screen-reader/zoom/timezone/reduced-motion/no-JS journeys pass for every lifecycle, money, appeal, and review state.
- **SC012**: Notification failure/retry tests deliver each critical intent at least once while templates/consumers deduplicate by intent and lifecycle/money commits never depend on delivery.
- **SC013**: A deterministic 100,000+ row corpus per qualifying relation completes lifecycle due sweeps, reconciliation reads, private timelines, public aggregates, review reveal/linkage recompute, and historic verification without sequential scans on current-state paths.
- **SC014**: Load tests report p50/p95/p99, throughput, lock/lease contention, database/worker memory, ledger bottleneck, and recovery backlog under normal, midnight, deadline, restart, and rolling-replica cases; no unmeasured performance claim passes.
- **SC015**: Migration tests pass empty, prior-release, mixed-binary, interrupted backfill, rerun, rollback-read, and forward-recovery fixtures without deletion or fabricated provider/fulfilment/reputation truth.
- **SC016**: Secret/privacy scans find no raw contact/access, task content, evidence blob, hidden review, payment instrument, provider payload/signature, legal receipt export, or credential in logs, metrics, fixtures, contracts, or public events.
- **SC017**: No active configuration, fixture, code path, or documentation implements an unruled exact window, strike/suspension, review weight/deadline, evidence sufficiency, appeal remedy, or abuse threshold. D89 is stronger than a gate: no configuration or future artifact may activate a partial-refund formula, unused-time refund, `pricing_mode`, or metered settlement in MVP.
- **SC018**: Rollout and rollback rehearsals prove each action and the Connect Express lane can be disabled independently while provider reconciliation, pending buyer obligations, historic reads, appeal evidence, and offline verification remain available; the protected facilitated control always returns `facilitated_outward_money_permanently_refused` before provider I/O, independent of credentials or legal packages.
- **SC019**: D79 boundary tests prove 7h59m59s uses two hours, exactly 8h and 12h use 24 hours, equality at each response deadline releases, and checkout/finalization policy digests match.
- **SC020**: Every timely refusal produces exactly one full-charge-including-fee `refund` linked to the capture, one rolling-rate numerator update, zero staff wait, and zero early “refunded” copy across crash/replay cases.
- **SC021**: Appeal tests prove the 72-hour open boundary; private free-text/link submission; exact URL-as-given and submission-time preservation; always-unverified rendering; acceptance of server-issued Feature 027 `upload_ids` and rejection of client-supplied storage locators, URLs, base64 or encrypted bodies and media envelopes; zero linked-content network/storage/scanning calls; D82 evidence-read/rule/conditional-grant separation with no refund-scope inheritance; counsel-controlled URL/text retention; seller-safe receipts; and zero money operation for every decision.
  - **Note (D109)**: a file past its purge date is gone while an in-period control file on the same appeal is still readable (Feature 027 SC-001); account deletion does not remove an in-period evidence file (SC-003).
- **SC022**: Protected rail evidence proves one real Connect Express refund reaches provider-confirmed/application-applied/ledger-balanced truth and one facilitated outward attempt permanently refuses before provider I/O; neither lane may skip or remain pending.
- **SC023**: Action-contract mutation fixtures reject every wrong principal, legal role, credential, surface, and internal/staff external invocation for all Feature 015 action classes.
- **SC024**: Recovery contract tests reject multiple payment-operation identities, provider locators, mixed resolution variants, unbounded pages/diagnostics, and show at most 100 sanitized rows with stable opaque cursor/as-of behavior.

## Dependencies and Ownership

- **Feature 002** owns balanced money vocabulary, refund phases, currencies, entity, rail, and ledger idempotency.
- **Feature 003** owns win/slot commitment and auction generation source; Feature 015 owns post-win lifecycle.
- **Feature 004** owns private/public realtime transport and outbox fan-out; no money action rides a stream.
- **Feature 005** does not govern refusal: where it freezes refusal or permits pre-`end_at` response,
  this feature's rules apply, and compatible release data must be migrated, not treated as current policy.
- **Feature 007** owns account/session/canonical mailbox; Feature 009 owns authoritative seller/operator identity.
- **Feature 010** owns durable provider execution, verified facts, reimbursement budgets, ledger truth,
  reconciliation, alternative refund, recovery breaks, protected provider locators, orthogonal operation/
  provider-outcome/application states, continuations, and payout/transfer accounting.
- **Feature 011** owns the dispatcher, legal parties, delegation/caps/approval, idempotency/continuations,
  frozen authority context, surface restrictions, and D82 capability grants. Feature 015 publishes the
  reciprocal `PostWinActionHandlerPort.handlePurchasedTimeAction` callable/result contract, immutable
  evidence-context predicate, and plugin action contributions; it exposes no
  generic action executor and accepts no client actor/legal-party/authority fields. Where a pre-purchase
  flow needs continuation, Feature 015 consumes the final Feature 007/011 purpose/path-separated HttpOnly
  continuation-authority cookie, private status `GET`, and empty same-origin resume `POST`; it MUST NOT
  reproduce a raw token/request-binding-grant body and that continuation never authorizes a post-purchase action.
- **Feature 012** owns immutable legal package/consent receipt, applicability, D79 checkout copy,
  post-slot disclosures, legal-change classification, successor package/receipt/snapshot authority,
  Connect Express legal applicability, and historic verification correlations. Feature 015 stores only
  returned immutable references and treats a stale Feature 012 facilitated-launch interpretation as a
  blocking drift failure because D77 permanently forbids that outward mode.
- **Feature 014** may consume only public, privacy-safe committed aggregate facts; it must not derive
  fulfilment/reputation from live current rows or expose private lifecycle data.

## Out of Scope

- Judging work quality, satisfaction, outcome, deliverables, revisions, task scope, or professional competence.
- Inventing confirmation/review windows, strikes, sanctions, weights, evidence
  sufficiency, the unset refusal-rate suspension threshold, payout timing, or seller clawback authority.
- Provider-specific types in core/domain contracts, a new external service, an upload surface of its own,
  general chat/calendar/video, crypto rails, `pricing_mode`, unused-time/partial refunds, per-minute
  money settlement, or year slots. D89 keeps per-minute settlement North Star only.
  - **Note (D109)**: dispute evidence files enter through Feature 027 and are referenced here by id.
- Live legal publication, real-provider enablement, or staff financial compensation before Feature
  010/012 and the named gates are approved.

## Assumptions

- PostgreSQL is the source of authoritative transaction time and concurrency; tests use real PostgreSQL.
- Current `scheduled|running|done|moved` and `none|pending|released|disputed|refunded` columns are legacy
  projections, not sufficient audit models; migrations are additive and preserve them during compatibility.
- Exact Feature 009–011 package paths may be normalized before implementation; Feature 015 consumes
  their contracts, not their draft filesystem location.
- All legal drafts inspected are unapproved placeholders; no wording or numeric value in them is an
  implementation authorization.
