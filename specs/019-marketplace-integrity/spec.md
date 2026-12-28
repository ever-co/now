# Feature 019 — Notifications, moderation, staff operations and marketplace integrity

**Status:** Draft specification — reconciled against rulings D77–D100: gate 5 is ruled (D97 §1, D99 §1, D82, D88); gate 4 is ruled except retention (D87/D82/D85, retention with counsel); gate 3 is partly ruled (D85 — strict hold, Luna via OpenRouter, tiered SLA); gate 6's thresholds are deliberately unset (D78 §5, D96 §4) while the rolling-window length is unruled; gates 1, 2, 7, 8 and 9 remain unruled. D85 and D96 §4/D97 §2 amendment notes sit beside FR-018, FR-023 and FR-046

**D109:** dispute evidence files from buyers and sellers are allowed and are purged 180 days after resolution. FR-027, FR-030 and gate 4 state the rules. Storage, sealing, admission and purge of every uploaded file are specified once, in Feature 027 (Draft, awaiting approval).

**Primary owner:** Feature 019

**Roadmap phases:** MVP Phase 1, with explicit Phase 2/3 catalogue entries that remain disabled

**Product surfaces:** notification workers/providers, `now-admin.ever.co`, public report entry points,
private user delivery history, risk/integrity projections, and honest public counters

**Does not own:** source money, fulfilment, identity, action authority, public profile, realtime or
webhook state machines

## 1. Outcome

Every message, moderation decision, integrity exclusion and public counter must be explainable from a
durable source fact. A provider response, an AI verdict, a staff click or an analytics event may never
stand in for the domain transition it describes.

This feature delivers four bounded products through the existing monorepo:

1. a versioned N1–N25 notification catalogue and durable logical-delivery pipeline;
2. AI-first pre-publication moderation plus report/case/evidence workflows;
3. capability-scoped staff queues on the isolated `now-admin.ever.co` origin;
4. reversible marketplace-integrity decisions and honest analytics/counter projections.

## 2. Ownership and dependency boundaries

| Concern | Owner | Feature 019 responsibility |
|---|---|---|
| Session, login and principal | 007 | require a current principal; never create another staff/login bit |
| Auction/rank/tag/profile/slot facts | 003/006/009/018 | consume immutable versioned facts and request canonical actions only |
| Money, refund, payout and reconciliation truth | 010 | render/notify exact states; never infer success from a request or ledger reservation |
| Action classification, scopes, approval and audit admission | 011 | consume generated action/scope registry for every staff mutation |
| Refusal, appeal, seller evidence, fulfilment and feedback | 015 | provide queue/delivery/risk views; never move its money or rewrite its terminal state |
| Dashboard preferences and user views | 017 | own taxonomy/delivery evidence; expose bounded projections and preference commands |
| Public profile/share/click facts | 018 | consume public fact versions and attribution events only |
| Realtime transport | 004 | share the source outbox; use independent consumer markers and watermarks |
| Public webhook delivery | 020 | publish eligible events; do not share delivery attempts or endpoint state |

Feature 019 owns notification-intent and delivery-attempt records, moderation cases and decisions,
staff queue projections/leases, evidence-access decisions, risk observations/decisions, integrity-credit
adjustments, analytics definitions and correction records. It owns no shadow copy of source domain state.

## 3. Binding law consumed

- D10 makes wash-trade controls and credit expungement product requirements.
- D13 selects hosted Novu with Resend email, Novu web push, and the shared transactional outbox.
- D14 requires AI-first moderation: pass publishes; fail/unsure enters manual review with rationale.
- D21/D70 require plugin-owned behavior/migrations under one ordered host runner.
- D26 moves admin to `now-admin.ever.co`, with a separate API/router/origin and capability separation.
- D57 pays linked-account sales normally but grants no board/review credit and permits logged appeal.
- D74 permits wash-trade correction of frozen public archives, retains fees, and requires cookieless
  first-party analytics without a consent banner.
- D76 keeps appeal outcomes from moving money.
- D78 makes refusal free but counted, allows seller evidence, exposes the rate to authorized staff,
  and starts with no automatic suspension because its threshold is unset.
- D82 forbids an `is_staff` boolean or staff role tier. Holding at least one named capability grant is
  the only staff predicate; scope administration is implied by no other capability.

Where a threshold, category, retention period, legal basis, preference override or step-up policy is
unruled, this package records an approval gate and implements no permissive default.

## 4. Confirmed implementation snapshot

The repository has useful but partial substrate:

- `ever_now_outbox` and per-topic sequence primitives;
- a `p_notify.done` consumer marker and transactional fan-out for `time.slot_won` and displaced
  `auction.bid_leading` events;
- `mail_outbox` rows produced in the same transaction as that marker;
- tested concurrent notify passes and drain diagnostics;
- empty notifier, Novu, moderation-AI, moderation-policy and risk contracts/plugins;
- a two-line admin placeholder whose “same domain, behind staff auth” comment contradicts D26/D82;
- a `Principal::Staff` enum variant that cannot express D82 capability grants;
- live public stats calculated from product tables, but no governed analytics definition/correction
  registry and no integrity-credit engine.

The existing notify marker proves that an event was transformed into local mail data. It does not prove
Novu acceptance, Resend acceptance, recipient delivery, bounce reconciliation or presentation in an
in-app inbox. The two current templates are not completion of the 25-entry catalogue.

## 5. User stories

### US1 — Receive the right transactional message once logically (P1)

As a buyer, seller or accountable operator, I receive the required message for a committed domain fact,
with exact money/slot truth and a safe action link, even when workers or providers retry.

Acceptance scenarios:

1. Two workers consume the same source event concurrently; one notification intent per catalogue entry,
   audience and source-event version exists, while append-only attempts record every dispatch outcome.
2. A provider times out after accepting a request; the intent becomes `delivery_ambiguous`, is reconciled
   by provider idempotency/status evidence, and never fabricates delivered or blindly sends a new logical
   message.
3. A refund requested/reserved/pending message never says “refunded”; only the Feature 010 terminal
   provider-plus-ledger-applied fact enables returned-money copy.
4. An agent action notifies the accountable operator. An agent-facing machine state remains owned by its
   action/webhook surfaces and is not treated as email delivery.
5. A poison template/data item reaches bounded DLQ state with operator-visible diagnosis and can be
   replayed under the same logical key after correction.

### US2 — Control preferences without suppressing obligations (P1)

As an account owner, I can understand channel/locale preferences while mandatory transactional and legal
messages follow the ruled catalogue rather than a generic unsubscribe switch.

Acceptance scenarios:

1. Each catalogue entry declares urgency, legal basis, mutable channels and required channels; an unset
   decision disables the preference control rather than guessing.
2. Unsubscribe, bounce and complaint facts reconcile to the exact address/channel/provider version.
3. A critical message may use only catalogue-authorized exception channels and records why preference was
   overridden; marketing treatment is never inferred from “transactional”.
4. Unsupported locale rendering uses the ruled fallback and records the selected template/locale version.
5. Provider degradation appears in the dashboard/staff view with last evidence time; source domain work
   continues because notification delivery is never on the money transaction path.

### US3 — Publish clean content and hold uncertain content (P1)

As a marketplace participant, my submission is screened consistently before publication and I can see a
private, non-oracular status while uncertain content receives human review.

Acceptance scenarios:

1. One immutable submission version is normalized, hashed and screened once per moderation-policy/model/
   prompt version; replay returns the existing decision.
2. `pass` permits the owning feature's compare-and-set publish command. `fail` and `unsure` create a held
   case; neither publishes by timeout, retry, caller body or staff identity alone.
3. Model timeout, malformed output, unavailable provider or policy-version mismatch becomes `unsure`, not
   pass. The submission stays held.
4. Public status/body/timing does not reveal model rationale, case assignment, reporter identity or other
   private evidence.
5. A later content edit creates a new immutable version and new decision; approval of an old version cannot
   publish the edited bytes.

### US4 — Report and resolve harmful or false content with least privilege (P1)

As a user or authorized reviewer, I can report a public object, follow its coarse status and apply only a
remedy my current capability permits.

Acceptance scenarios:

1. A report freezes the exact public-object/version reference, reason category and safe evidence hashes;
   duplicate reports aggregate without losing independent reporters or leaking their identities.
2. Cases due for D14's 24-hour takedown objective are visibly ordered by deadline and severity without
   silently auto-removing content under an unruled threshold.
3. Queue assignment uses expiring compare-and-set leases. A stale reviewer cannot decide after reassignment.
4. Admission revalidates session, current scope grant, case version, separation-of-duties rules and remedy
   capability in the same transaction as the immutable decision/audit event.
5. Removing one typed link, holding one submission, geo-blocking a public version and suspending an account
   are distinct remedies; no umbrella “moderator” action implies all four.

### US5 — Review refusal evidence without moving money (P1)

As a specifically authorized reviewer, I can inspect D78 seller evidence and record a reasoned appeal/risk
decision without reversing D76's refund.

Acceptance scenarios:

1. Evidence access requires the generated “review seller evidence” semantic capability, is audited, uses a
   short-lived no-store view, and exposes no reusable storage URL.
2. The appeal decision requires the separate “rule on an escrow appeal” capability and does not imply
   “issue a refund”.
3. Either appeal outcome leaves Feature 015 `release_state=refunded`; a money mutation in the transaction or
   emitted effects fails the action.
4. The per-buyer refusal rate is calculated over the versioned rolling-window policy. With D78's threshold
   unset, every result is observe-only and no automatic suspension command exists.
5. Evidence retention remains explicit `policy_pending`; cleanup cannot promise or execute a guessed period.

### US6 — Preserve honest board credit and correct false public history (P1)

As a seller or viewer, I see sales/rank/credit facts that exclude linked or proven wash trades while real
money truth and the correction audit remain intact.

Acceptance scenarios:

1. Shared payment instrument, verified identity or accountable operator are the only D57 linkage classes;
   same IP or company e-mail domain alone cannot exclude credit.
2. A linked sale follows normal payment/fee/fulfilment state but contributes zero hours, earned amount,
   distinct-buyer or review credit. The seller receives the ruled reason and appeal path.
3. One buyer contributes at most 50% of a seller's counted board hours, using a deterministic exact-integer
   allocation with explicit tie handling and correction provenance.
4. A proven wash trade creates reversible integrity adjustments that remove public credit everywhere,
   including current renderings of frozen archives, without erasing source money/audit facts; fees remain.
5. An upheld false-positive appeal restores only eligible credit through a compensating adjustment and
   regenerates affected projections from the same definition version.

### US7 — Operate isolated staff queues without cross-capability leakage (P1)

As a scope holder, I see only the queues/fields/actions allowed by my current grants on an independently
secured admin origin.

Acceptance scenarios:

1. `now-admin.ever.co` has its own cookie namespace, CORS/CSP/CSRF policy, router, robots deny and build graph;
   the public web application imports no admin module or asset.
2. There is no `is_staff`, `staff` role, role tier or `Principal::Staff` shortcut. A principal holds zero or
   more current scope grants; zero grants means no admin access.
3. “Review moderation”, “review seller evidence”, “rule on appeal”, “issue refund”, “read ledger”, “suspend
   account”, “promote payout tier”, and “grant/revoke scopes” remain separately admitted semantics.
4. Revocation races with a decision; the transaction either observes the current grant and writes the
   action/audit together or writes neither.
5. Grant administration cannot self-grant, imply itself from another scope, or disappear from the audit.

### US8 — Publish honest counters and analytics evidence (P1)

As a viewer or operator, I can understand what a number means, its freshness and its corrections, and fake
or insider activity never silently becomes product proof.

Acceptance scenarios:

1. Every counter has a versioned definition: source fact, subject, window, distinctness/cardinality,
   bot/insider policy, integrity-credit policy, correction semantics, retention and public precision.
2. Public figures derive from committed product facts or a reproducible projection of them, never client
   beacons, staged fixtures, provider “acceptance”, seeded fake activity or an analytics SaaS total.
3. Analytics remain cookieless and first party; no cross-site identifier, fingerprint or consent-banner-
   triggering client library is introduced.
4. A correction is monotonic and auditable: readers receive definition version, `as_of`, source watermark
   and correction watermark; a stale projection labels itself stale rather than showing “live”.
5. A mutation control that injects fake sale/click/notification data must fail protected acceptance.

## 6. Functional requirements

### Catalogue and delivery

- **FR-001:** A machine-readable N1–N25 catalogue MUST be the only way to enable a notification workflow.
- **FR-002:** Every entry MUST name source event/type/version, audience resolver, phase/status, urgency,
  legal basis, channels, preference policy, template/locale version, dedupe tuple, retry/ambiguity policy,
  data classification, deep-link action and retention policy.
- **FR-003:** MVP enablement MUST cover N1–N15 excluding D2-deferred N12, N17–N22 and N25. N16/N23/N24 and
  N12 remain represented but disabled until their owning prerequisites/rulings are satisfied.
- **FR-004:** One logical intent MUST be unique by `(catalogue_version, entry_id, source_event_id,
  source_event_version, audience_subject, audience_role)`; a content/template retry is not a new intent.
- **FR-005:** Source event, intent, rendered artifact and provider attempt MUST be separate append-only facts.
- **FR-006:** Provider acceptance MUST NOT equal recipient delivery. Accepted, delivered, bounced,
  complained, unsubscribed, rejected, ambiguous and unknown MUST remain distinct.
- **FR-007:** Attempts MUST use one deterministic provider idempotency identity per logical intent/channel;
  timeout-after-accept enters reconcile before redispatch.
- **FR-008:** Retry MUST be bounded by catalogue policy with persisted DB-time eligibility, leases, attempt
  number and terminal/DLQ reason; process restarts and clock skew MUST NOT reset the budget.
- **FR-009:** Replay from DLQ MUST retain intent identity and history, record operator/action authority and
  create a new attempt only when policy permits.
- **FR-010:** Domain writers MUST commit their fact/outbox event without a synchronous Novu/Resend call.
- **FR-011:** Audience resolution MUST use canonical accounts/operators at dispatch and MUST NOT trust
  event-provided raw e-mail addresses except a purpose-specific Feature 007 login delivery contract.
- **FR-012:** Deep links MUST be same-origin allowlisted, purpose-bound and non-secret in provider logs;
  bearer/magic-link authority remains owned by Feature 007.
- **FR-013:** Money copy MUST be generated from exhaustive owner-state tuples and include amount/currency,
  platform entity/receipt reference and truthful arrival/ambiguity language.
- **FR-014:** Bounce/complaint/unsubscribe/provider webhook reconciliation MUST authenticate the provider
  event, dedupe it and update only channel-delivery evidence/preferences it owns.
- **FR-015:** Notification user/staff reads MUST be bounded, private/no-store, stable-cursor paginated and
  redact recipients/provider ids according to current authority.

### Moderation, reports and cases

- **FR-016:** Every moderated submission MUST have immutable subject/type/id/version/content digest and
  owner-command reference; free-form caller identity or mutable URL is insufficient.
- **FR-017:** AI screening MUST be deterministic for policy/model/prompt/schema version and persist input
  digest, verdict, bounded rationale/category codes, timing, provider evidence digest and failure class.
- **FR-018:** Only schema-valid `pass` may authorize the owning compare-and-set publish operation.
  `fail`, `unsure`, timeout, malformed output and provider/policy failure MUST hold publication.
  - **Confirmed by D85 (a)**: strict hold is product law — `fail` or `unsure` holds until a human decides; a screening error is a fail-closed hold plus alert. D85 (b) fixes the screener as GPT-5.6 Luna via OpenRouter (a data path that must be inventoried as a subprocessor).
- **FR-019:** A moderation decision MUST NOT publish content directly; it issues one typed decision consumed
  transactionally by the owning feature after version revalidation.
- **FR-020:** Reports MUST freeze subject version, reporter account where present, category and evidence
  digests; public anonymous reporting policy remains approval-gated and disabled until ruled.
- **FR-021:** Duplicate/related reports MAY aggregate into one case while every report/audit source remains.
- **FR-022:** Cases MUST have explicit state/version, severity, deadline, assignment lease, required
  capabilities, separation rule, decision and appeal references.
- **FR-023:** Queue order MUST be deterministic by due/severity/created/id and expose overdue state; D14's
  takedown objective MUST NOT become an unruled automatic takedown.
  - **Amendment (D85 c)**: the takedown SLA is tiered — 24 hours for manifestly illegal content, best effort otherwise (AUP §8.4); the categories are AUP §3.1–§3.10 and the embargo list is AUP §3.9.
- **FR-024:** Every decision MUST revalidate current grant, session, case/subject version, assignment lease
  and separation rule in the same transaction as decision and audit event.
- **FR-025:** Remedies MUST be typed and owner-routed: approve/reject held version, remove link, geo-block
  version, suspend account, request evidence, record appeal/risk decision. Unknown remedies fail closed.
- **FR-026:** Public case status MUST be coarse and non-oracular; reporter, rationale, model/provider,
  assignment, evidence and security signals are private.
- **FR-027:** Evidence files (D109) MUST have encrypted storage, access audit and no reusable object URL,
  and are never rendered inline unadmitted. The machinery is **proposed to live in Feature 027's single
  uploads plugin**, not in a separate `p_integrity.evidence_object` store (PROPOSAL, awaiting approval).
  No scanner exists and choosing one is an open question (D109 constraint 3); until it is ruled, only
  disarmed images are admitted and every other kind is refused, so no "quarantine then scan" path runs.
  Content digests are cleared at purge (Feature 027 FR-029).
- **FR-028:** Seller-evidence access and appeal ruling MUST consume distinct D82 semantic capabilities.
- **FR-029:** Appeal outcomes MUST NOT emit refund/reversal/payout/ledger effects and MUST assert Feature 015
  remains `release_state=refunded`.
- **FR-030:** Appeal text, links and the appeal record MUST remain `policy_pending` until legal ruling (D78
  §6 interim rule); no cleanup duration or user promise may be invented for them. Evidence files are
  purged 180 days after the dispute is resolved (D109 item 6), with a retention hold that a user's own
  delete or account deletion does not lift (reading). **OPEN:** which event is "resolution" and what
  happens on an appeal nobody decides; until answered, no file has a purge date. Counsel still reviews the
  180 days.

### Capability-scoped admin

- **FR-031:** Admin MUST deploy only on `now-admin.ever.co`, use a distinct router/API/cookie/CORS/CSP/CSRF
  boundary and be absent from public application imports/routes/bundles/sitemaps.
- **FR-032:** No boolean/role-tier staff predicate is permitted. Admin access is derived from at least one
  current, unexpired, unrevoked Feature 011 scope grant.
- **FR-033:** Each admin endpoint MUST declare one exact action and required semantic scope from the
  generated Feature 011 registry; it MUST NOT accept a scope/action id chosen by the request.
- **FR-034:** Queue rows/fields MUST be projected per scope and data class; holding one scope MUST NOT reveal
  another queue, ledger detail or evidence object.
- **FR-035:** Scope grant/revoke MUST be implied by no other capability, prevent self-escalation and produce
  immutable actor/scope/target/before/after/reason audit.
- **FR-036:** Current session/grant and case/account locks MUST have one global order shared with revocation;
  stale cached grants are never sufficient for mutation.
- **FR-037:** Every admin mutation MUST use Feature 011 idempotency/fingerprint/retry classes and record the
  exact scope grant version relied on.
- **FR-038:** Admin reads and HTML MUST be private/no-store, noindex/robots-denied, redacted by default and
  safe under back/forward cache and shared proxy probes.

### Integrity, risk and credit

- **FR-039:** Risk observations, decisions and remedies MUST be separate versioned facts. An observation or
  model score alone never blocks, suspends, expunges or moves money.
- **FR-040:** D57 linkage MUST be limited to shared payment instrument, verified identity or accountable
  operator evidence; IP/domain/device may be observations but cannot alone create the D57 exclusion.
- **FR-041:** Linked-account sales MUST preserve canonical money/fee/fulfilment facts and receive zero board
  hours, earned amount, distinct-buyer and feedback credit with a visible reason/appeal path.
- **FR-042:** Counted board hours MUST enforce one buyer at no more than 50% per seller/window using exact
  integer/rational arithmetic and deterministic residual/tie rules documented by the definition version.
- **FR-043:** Board credit MUST require distinct payment fingerprints under D10 without storing/displaying
  raw instruments or reusable provider identifiers.
- **FR-044:** Proven wash trade MUST create compensating integrity adjustments that remove eligible public
  credit from every current/frozen-archive projection while retaining original source/audit/money/fees.
- **FR-045:** False-positive appeal restoration MUST be another compensating adjustment; no history row is
  overwritten and recalculation is reproducible.
- **FR-046:** D78 refusal rate MUST declare numerator/denominator/window/version and count all refusals.
  With threshold unset, the only permitted automatic effect is an observe-only risk input.
  - **Amendment (D96 §4; D97 §2)**: a SELLER-side refusal rate must also be declared — refusals against that seller's settled sales, net of upheld appeals, with its own window and denominator — as the input to automatic one-tier payout demotion; like D78's threshold it ships unset with the rate visible only.
- **FR-047:** Suspension, moderation, evidence review, appeal ruling, refund, payout-tier promotion and
  scope administration MUST remain distinct actions/capabilities.
- **FR-048:** Every risk policy/threshold/config change MUST be versioned and apply prospectively unless a
  separately authorized recomputation records its scope and correction watermark.

### Analytics and counters

- **FR-049:** A versioned analytics dictionary MUST own each event/counter name, source fact/version,
  dimensions, distinctness, bot/insider/integrity policy, correction, retention and visibility.
- **FR-050:** Public counters MUST derive from committed product data or a reproducible projection with
  source/correction watermarks; provider metrics and client beacons are not source truth.
- **FR-051:** Seeded/synthetic/test/staff/Ever Now-operated activity MUST be explicitly classed and
  excluded from public proof metrics according to the definition; missing classification fails closed.
- **FR-052:** Analytics collection MUST be first-party and cookieless with no cross-site fingerprint,
  third-party analytics script or client identifier added by this feature.
- **FR-053:** Every counter response MUST include definition version, `as_of`, source watermark, correction
  watermark and degradation/staleness state.
- **FR-054:** Corrections MUST invalidate dependent public/profile/archive/cache/OG projections through
  owner events without using Feature 019 as a shadow public serializer.
- **FR-055:** High-cardinality internal dimensions MUST be allowlisted, bounded/hashed where appropriate,
  access-controlled and prohibited from public labels or unbounded metrics labels.

### Performance, evidence and operations

- **FR-056:** Workers MUST use bounded batches, `SKIP LOCKED` plus unique claims where appropriate, DB-time
  leases, stable indexes and fair partitioning so one tenant/topic/poison item cannot starve others.
- **FR-057:** Protected acceptance MUST load at least 100,000 notification intents, attempts, cases, reports,
  risk observations and analytics facts, with skew/hot-key and duplicate/reorder storms declared.
- **FR-058:** Evidence MUST name exact candidate SHA, corpus seed/version/digest/counts, config/catalogue/
  policy/scope registry digests, provider environment and terminal results; missing/skipped/pending fails.
- **FR-059:** Provider acceptance MUST pair a protected real Novu+Resend synthetic-recipient delivery/
  bounce control with deterministic outage/ambiguity tests; no real user address is used.
- **FR-060:** Moderation acceptance MUST include clean pass, fail and provider/malformed-output unsure lanes,
  a staff browser journey on the isolated origin and mutation controls proving fail-open is impossible.
- **FR-061:** Integrity acceptance MUST prove linked sale pays normally but earns zero credit, one-buyer cap,
  frozen-archive expungement/restoration and no fee reversal against the same source facts.
- **FR-062:** Analytics acceptance MUST inject synthetic/insider/fake facts and fail if any protected public
  counter changes; every executed browser/test ID and actor posture must match a reviewed manifest.
- **FR-063:** Runbooks MUST cover provider ambiguity, DLQ poison items, compromised template/policy,
  evidence malware/quarantine, stuck case leases, wrong integrity decision and counter correction/rollback.
- **FR-064:** Launch readiness MUST fail on stale reciprocal Feature 004/007/010/011/015/017/018/020
  contracts, unresolved required approval gates, admin/public bundle crossover or nonterminal protected CI.

## 7. Non-functional requirements

- All storage changes are additive, plugin-owned and applied by the ordered migration runner.
- No secret, raw evidence, mailbox bearer, provider credential or payment instrument enters logs,
  analytics dimensions, browser URLs, public events or uploaded CI artifacts.
- Private/admin endpoints are bounded and no-store; public report/status endpoints resist enumeration.
- Accessibility includes keyboard-only queue operation, screen-reader state/deadline announcements,
  200% zoom, 320 CSS-pixel layout and non-color-only severity/decision cues.
- Notification domain effects continue during provider outages; moderation publication remains fail-closed.
- Existing public performance gates remain unchanged. Admin code must add zero bytes to public bundles.

## 8. Success criteria

- **SC-001:** All 25 catalogue entries validate; exactly 21 are MVP-enabled under current law and every
  disabled entry names a prerequisite rather than silently disappearing.
- **SC-002:** A 10,000-event duplicate/reorder/concurrent storm produces one logical intent per expected
  audience and no missing or duplicate logical notification.
- **SC-003:** Timeout-after-provider-accept never fabricates delivery or creates a second logical intent;
  reconcile reaches an evidenced terminal/ambiguous state within the persisted retry budget.
- **SC-004:** Real protected Novu+Resend evidence reaches the operator-controlled synthetic inbox and reconciles
  one logical transaction/attempt; missing credentials or skipped result fails acceptance.
- **SC-005:** Clean/fail/unsure moderation versions route pass/publish, hold and hold respectively, and a
  stale-version approval never publishes edited content.
- **SC-006:** All admin routes and assets are absent from public bundles/routes, and every staff decision
  fails after relevant grant revocation without an audit/action split.
- **SC-007:** Evidence access, appeal ruling, refund, suspension, ledger read, tier promotion and scope
  administration each reject every other capability in the cross-product matrix.
- **SC-008:** D78 appeal decisions leave refunded money immutable; with threshold unset, 100% of refusal
  risk outputs are observe-only and zero automatic suspension effects exist.
- **SC-009:** Linked-account sale tests prove payment/fees complete, board/review credit is zero, reason is
  visible and appeal restoration changes only compensating credit projections.
- **SC-010:** Proven wash-trade correction disappears from current and frozen-archive public projections
  while source money/fees/audit remain and the original/correction watermarks are reproducible.
- **SC-011:** Every public counter matches recomputation from source facts at the recorded definition and
  correction versions; synthetic/insider mutation changes no protected number.
- **SC-012:** The declared 100k-each skewed corpus meets recorded query/worker/API/browser budgets with no
  unbounded scan, starvation, missing case or false pass.
- **SC-013:** Normal and launch-auth browser manifests have exactly one terminal passed result per expected
  ID/actor/posture, zero skipped/flaky/retry/root errors and protected admin/mobile/accessibility journeys.
- **SC-014:** Exact-SHA terminal CI validates schemas, migration catalogue, generated reciprocal registries,
  contracts, provider evidence and runbooks; no evidence is accepted by absence.

## 9. Approval gates

The following are explicit launch blockers, not invitations to choose defaults in code:

1. legal basis, retention and mandatory/mutable channel for each notification catalogue entry;
   - **Still open — not ruled** (D13 fixes hosted Novu/Resend only).
2. locale fallback, quiet hours/digest policy, transactional unsubscribe/complaint treatment;
   - **Still open — not ruled**.
3. moderation categories, policy/model thresholds, reporter eligibility and appeal deadlines;
   - **Partially resolved by D85 and D14**: categories = AUP §3; strict hold (`fail`/`unsure` → human); GPT-5.6 Luna via OpenRouter; screening error = fail-closed hold + alert; tiered takedown SLA (24 h manifestly illegal, best effort otherwise). **Still open — not ruled**: reporter eligibility and appeal deadlines.
4. evidence type/size/retention rules and authorized human review process;
   - **Resolved except retention by D87, D82, D85 (b).5 and D109**: evidence is links plus free text, URL-as-given with submission time, and evidence files from buyers and sellers; all are always unverified and never enter screening (D85 (b).5; D109's engineering default for buyer files); review is the distinct `staff.seller_evidence.review` scope. File retention is ruled: purged 180 days after resolution; other retention rides with counsel (D81). **Still open**: what "resolution" means, the scanner, and where buyer evidence goes in. Type and size limits are Feature 027 proposals (images only, 5 MB, 10 per appeal).
5. staff session hardening/step-up and separation-of-duties pairs;
   - **Resolved by D97 §1, D99 §1, D82 and D88**: any scope-holding account needs a TOTP second factor plus a shorter session TTL, enrolled before any scope takes effect, with recovery codes hashed, shown once and kept off-system; the grant-scope is implied by none; appeal ruling ≠ refund ≠ evidence review; handle release ≠ account suspend.
6. refusal rolling-window length and automatic-suspension threshold (D78 starts unset);
   - **Threshold deliberately unset (D78 §5; D96 §4)** — both the buyer-side suspension threshold and the new seller-side automatic-demotion threshold ship unset, rates visible only, until there is traffic. **Still open — not ruled**: the rolling-window length itself.
7. risk/wash-trade thresholds beyond D10/D57's ruled deterministic exclusions;
   - **Still open — not ruled**.
8. analytics definition/retention/public precision and insider/bot classification governance.
   - **Still open — not ruled** (D74 §2.22 posture only: cookieless, no banner).
9. hosted Novu plan/event availability for authenticated message-delivery webhooks; official documentation
   currently places outbound webhooks on Team/Enterprise plans.
   - **Still open — not ruled** — a vendor/operational fact, not a ruling.

## 10. Out of scope

- Feature 020 public webhook endpoint lifecycle and SDKs.
- Feature 021 assistant safety, model conversations and voice.
- Feature 022 calendar/referral notifications until their source features ship.
- Autonomous money decisions, unruled moderation thresholds or a generic “AI risk score”.
- Reversing D76 refunds after appeal.
- Marketing automation, SMS, third-party analytics scripts or a new notification microservice.
- Treating provider dashboards, logs or acceptance responses as Ever Now domain truth.
